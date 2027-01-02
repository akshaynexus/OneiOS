// SPDX-License-Identifier: MIT
//! Optional helper-local input lane. The guest never maps this memory. One
//! exact 4K NV12 frame per slot; only a correlated release permits reuse.
use crate::backend::{StageTiming, DIRECT_RAW_CHUNK, NATIVE_UHD60_NV12_BYTES};
use crate::backend_ndk::Layout;
use crate::copy_pool;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{fence, Ordering};
use std::time::Instant;
use xh_core::fd::FixedArenaMap;
use xh_core::strips::Strips;

pub(crate) const FRAME_BYTES: usize = NATIVE_UHD60_NV12_BYTES;
pub(crate) const SLOTS: usize = 4;
const BYTES: usize = FRAME_BYTES * SLOTS;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub session: u32,
    pub slot: u32,
    pub sequence: u32,
}
struct Lease {
    token: Token,
    since: Instant,
}
// Reserved bytes are not a lease: the helper has never received a descriptor.
struct PartialInput {
    session: u32,
    slot: usize,
    filled: usize,
    prefix: usize,
    reads: u64,
}
pub(crate) struct Writer {
    map: FixedArenaMap,
    readonly: OwnedFd,
    next_sequence: u32,
    leases: [Option<Lease>; SLOTS],
    partial: Option<PartialInput>,
    copies: Strips,
    pub sent: u64,
    pub released: u64,
    pub peak: usize,
    pub copy: StageTiming,
    pub hold: StageTiming,
    pub direct_frames: u64,
    pub direct_prefix_bytes: u64,
    pub direct_reads: u64,
    pub direct_aborted: u64,
}
impl Writer {
    pub fn create() -> io::Result<Self> {
        let (map, readonly) = FixedArenaMap::create(c"oneios-encoder-raw-arena", BYTES)?;
        Ok(Self {
            map,
            readonly,
            next_sequence: 1,
            leases: std::array::from_fn(|_| None),
            partial: None,
            copies: copy_pool::new("oneios-encoder-raw"),
            sent: 0,
            released: 0,
            peak: 0,
            copy: StageTiming::default(),
            hold: StageTiming::default(),
            direct_frames: 0,
            direct_prefix_bytes: 0,
            direct_reads: 0,
            direct_aborted: 0,
        })
    }
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.readonly.as_fd()
    }
    pub fn has_free(&self) -> bool {
        self.partial.is_none() && self.leases.iter().any(Option::is_none)
    }
    pub fn all_released(&self) -> bool {
        self.partial.is_none() && self.leases.iter().all(Option::is_none)
    }
    pub fn reserve(&mut self, session: u32, frame_bytes: usize, prefix: &[u8]) -> bool {
        if session == 0
            || frame_bytes != FRAME_BYTES
            || prefix.len() > DIRECT_RAW_CHUNK
            || self.partial.is_some()
            || self.next_sequence.checked_add(1).is_none()
        {
            return false;
        }
        let Some(slot) = self.leases.iter().position(Option::is_none) else { return false };
        // SAFETY: this slot has no published lease; only the unique writer can
        // use it. The source prefix is borrowed for this synchronous copy.
        let out = unsafe { std::slice::from_raw_parts_mut(self.map.as_ptr().add(slot * FRAME_BYTES), prefix.len()) };
        out.copy_from_slice(prefix);
        self.partial = Some(PartialInput { session, slot, filled: prefix.len(), prefix: prefix.len(), reads: 0 });
        true
    }

    pub fn read_reserved(
        &mut self,
        session: u32,
        read: &mut dyn FnMut(&mut [u8]) -> io::Result<usize>,
    ) -> io::Result<usize> {
        let p = self
            .partial
            .as_mut()
            .filter(|p| p.session == session)
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))?;
        if p.filled >= FRAME_BYTES {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        let remaining = (FRAME_BYTES - p.filled).min(DIRECT_RAW_CHUNK);
        // SAFETY: the reserved slot has not been published to the helper and
        // the unique writer bounds every access to its unfilled suffix.
        let out = unsafe {
            std::slice::from_raw_parts_mut(self.map.as_ptr().add(p.slot * FRAME_BYTES + p.filled), remaining)
        };
        let n = read(out)?;
        if n > remaining {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "raw encoder read exceeded slot"));
        }
        p.filled += n;
        p.reads = p.reads.saturating_add(1);
        Ok(n)
    }

    pub fn finish_reserved(&mut self, session: u32) -> Result<Token, i32> {
        let p =
            self.partial.as_ref().filter(|p| p.session == session && p.filled == FRAME_BYTES).ok_or(libc::EINVAL)?;
        let (slot, prefix, reads) = (p.slot, p.prefix, p.reads);
        let token = self.publish(session, slot)?;
        self.partial = None;
        self.direct_frames = self.direct_frames.saturating_add(1);
        self.direct_prefix_bytes = self.direct_prefix_bytes.saturating_add(prefix as u64);
        self.direct_reads = self.direct_reads.saturating_add(reads);
        Ok(token)
    }

    pub fn abort_reserved(&mut self, session: u32) {
        if self.partial.as_ref().is_some_and(|p| p.session == session) {
            // No descriptor/sequence was published. The whole range must be
            // overwritten by a new complete input before any helper sees it.
            self.partial = None;
            self.direct_aborted = self.direct_aborted.saturating_add(1);
        }
    }

    fn publish(&mut self, session: u32, slot: usize) -> Result<Token, i32> {
        let sequence = self.next_sequence;
        self.next_sequence = sequence.checked_add(1).ok_or(libc::EOVERFLOW)?;
        let token = Token { session, slot: slot as u32, sequence };
        fence(Ordering::Release);
        self.leases[slot] = Some(Lease { token, since: Instant::now() });
        self.sent = self.sent.saturating_add(1);
        self.peak = self.peak.max(self.leases.iter().flatten().count());
        Ok(token)
    }

    pub fn stage(&mut self, session: u32, frame: &[u8]) -> Result<Token, i32> {
        if session == 0 || frame.len() != FRAME_BYTES {
            return Err(libc::EINVAL);
        }
        if self.partial.is_some() {
            return Err(libc::EBUSY);
        }
        let slot = self.leases.iter().position(Option::is_none).ok_or(libc::EAGAIN)?;
        self.next_sequence.checked_add(1).ok_or(libc::EOVERFLOW)?;
        let start = Instant::now();
        // SAFETY: fixed free slot, unique writer, and no helper read until the
        // descriptor is sent. Prior lease ended through the exact release token.
        let out = unsafe { std::slice::from_raw_parts_mut(self.map.as_ptr().add(slot * FRAME_BYTES), FRAME_BYTES) };
        // All destination bands finish before publishing the lease.
        if !copy_pool::copy(&self.copies, frame, out, Layout::new(1, 1, 3840, 2160, 3840, 2160)) {
            return Err(libc::EINVAL);
        }
        self.copy.note(start.elapsed());
        self.publish(session, slot)
    }
    pub fn release(&mut self, token: Token) -> bool {
        let Some(slot) = self.leases.get_mut(token.slot as usize) else { return false };
        let Some(lease) = slot.as_ref().filter(|l| l.token == token) else { return false };
        let held = lease.since.elapsed();
        fence(Ordering::Acquire);
        *slot = None;
        self.hold.note(held);
        self.released = self.released.saturating_add(1);
        true
    }
}
pub(crate) struct Reader {
    map: FixedArenaMap,
    last: u32,
}
impl Reader {
    pub fn attach(fd: OwnedFd) -> io::Result<Self> {
        Ok(Self { map: FixedArenaMap::attach(fd, BYTES)?, last: 0 })
    }
    pub fn frame(&mut self, token: Token) -> Option<&[u8]> {
        let slot = token.slot as usize;
        // There is one mutable HelperSession owner, so staging and socket
        // descriptors have the same order. Even a skipped sequence is invalid.
        if slot >= SLOTS || token.session == 0 || token.sequence != self.last.checked_add(1)? {
            return None;
        }
        self.last = token.sequence;
        fence(Ordering::Acquire);
        // SAFETY: validated read-only range; host holds lease until the helper
        // has synchronously consumed this exact slice and sends its release.
        Some(unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(slot * FRAME_BYTES), FRAME_BYTES) })
    }
}
pub(crate) fn release_fence() {
    fence(Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_lease_reuse_and_reader_rejects_stale() {
        let mut w = Writer::create().unwrap();
        let mut r = Reader::attach(w.fd().try_clone_to_owned().unwrap()).unwrap();
        let mut frame = vec![0x31; FRAME_BYTES];
        let tokens: Vec<_> = (0..SLOTS)
            .map(|i| {
                frame[0] = i as u8;
                w.stage(7, &frame).unwrap()
            })
            .collect();
        assert!(!w.has_free());
        assert_eq!(w.stage(7, &frame), Err(libc::EAGAIN));
        assert!(!w.release(Token { session: 8, ..tokens[0] }));
        assert!(!w.release(Token { sequence: 99, ..tokens[0] }));
        assert!(r.frame(tokens[1]).is_none()); // no skipped/reordered descriptor, even on another slot
        for (i, &t) in tokens.iter().enumerate() {
            let p = r.frame(t).unwrap();
            assert_eq!((p[0], p[FRAME_BYTES - 1]), (i as u8, 0x31));
            assert!(r.frame(t).is_none());
        }
        release_fence();
        assert!(w.release(tokens[0]));
        let t = w.stage(7, &frame).unwrap();
        assert_eq!(t.slot, tokens[0].slot);
        assert!(!w.release(tokens[0]));
        assert!(r.frame(t).is_some());
        assert!(w.release(t));
        assert_eq!(w.peak, SLOTS);
        for &t in &tokens[1..] {
            assert!(w.release(t));
        }
        assert!(w.all_released());
    }
    #[test]
    fn direct_partial_abort_and_exact_publication_do_not_reuse_leases_or_sequence() {
        let mut w = Writer::create().unwrap();
        let mut r = Reader::attach(w.fd().try_clone_to_owned().unwrap()).unwrap();
        let mut frame = vec![0x37; FRAME_BYTES];
        frame[18..22].copy_from_slice(b"OCDC");
        frame[FRAME_BYTES - 1] = 0xab;
        let read_chunks = |writer: &mut Writer, mut bytes: &[u8], limit: usize| {
            use std::io::Read;
            while !bytes.is_empty() {
                let n = writer
                    .read_reserved(11, &mut |to| {
                        assert!(to.len() <= DIRECT_RAW_CHUNK);
                        let n = to.len().min(limit);
                        bytes.read(&mut to[..n])
                    })
                    .unwrap();
                assert!(n > 0);
            }
        };
        for n in [0, 1, FRAME_BYTES - 1] {
            assert!(w.reserve(11, FRAME_BYTES, &[]));
            read_chunks(&mut w, &frame[..n], DIRECT_RAW_CHUNK);
            assert!(!w.has_free() && !w.all_released());
            assert_eq!(w.finish_reserved(11), Err(libc::EINVAL));
            assert_eq!(w.stage(11, &frame), Err(libc::EBUSY));
            assert!(!w.release(Token { session: 11, slot: 0, sequence: 1 }));
            w.abort_reserved(12);
            assert!(!w.all_released());
            w.abort_reserved(11);
            assert!(w.all_released());
            assert_eq!(w.sent, 0);
            assert_eq!(w.next_sequence, 1);
        }
        assert!(!w.reserve(11, FRAME_BYTES - 1, &[]));
        assert!(!w.reserve(11, FRAME_BYTES, &frame[..DIRECT_RAW_CHUNK + 1]));
        assert!(w.reserve(11, FRAME_BYTES, &frame[..7]));
        for (errno, kind) in [(libc::EAGAIN, io::ErrorKind::WouldBlock), (libc::EINTR, io::ErrorKind::Interrupted)] {
            assert_eq!(
                w.read_reserved(11, &mut |_| Err(io::Error::from_raw_os_error(errno))).unwrap_err().kind(),
                kind
            );
        }
        assert_eq!(w.read_reserved(11, &mut |to| Ok(to.len() + 1)).unwrap_err().kind(), io::ErrorKind::InvalidData);
        read_chunks(&mut w, &frame[7..], 31_007);
        let token = w.finish_reserved(11).unwrap();
        assert_eq!(token.sequence, 1);
        assert_eq!(r.frame(token).unwrap(), frame);
        assert!(w.release(token));
        let held: Vec<_> = (0..SLOTS).map(|_| w.stage(11, &frame).unwrap()).collect();
        assert!(!w.reserve(11, FRAME_BYTES, &[]));
        for token in held {
            assert!(r.frame(token).is_some());
            assert!(w.release(token));
        }
        assert_eq!(w.direct_frames, 1);
        assert_eq!(w.direct_prefix_bytes, 7);
        assert_eq!(w.direct_aborted, 3);
        assert!(w.all_released());
    }

    #[test]
    fn unsealed_descriptor_rejected() {
        let fd = xh_core::fd::memfd(c"bad-encoder-arena", libc::MFD_CLOEXEC).unwrap();
        assert!(Reader::attach(fd).is_err());
        let (small_map, fd) = FixedArenaMap::create(c"wrong-encoder-arena", 4096).unwrap();
        assert!(Reader::attach(fd).is_err());
        drop(small_map);
    }
}
