// SPDX-License-Identifier: MIT
//! Camera socket V2: read-only, connection-local arena for the connection's negotiated tightly packed NV12 wire geometry.
//! Pixels are never written while a descriptor referring to their slot is in flight.
//! The socket carries descriptors and exact releases, not pixel bytes.
use std::io::{self, IoSlice};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd, RawFd};
use std::sync::atomic::{fence, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use xh_core::fd::FixedArenaMap;

#[cfg(test)]
pub(super) const REQUEST: u8 = 5; // original Wide UHD60-only opt-in
pub(super) const DYNAMIC_REQUEST: u8 = 7; // independent, legacy-ignored startup option
pub(super) const RETIRED_COMPANION_REQUEST: u8 = 8; // compatibility: old atomic PRIVATE UHD60 START, primary V2 only
pub(super) const PHOTO_REQUEST: u8 = 12; // after marker 7 within a non-fixed atomic Photo start
pub(super) const STRICT_REQUEST: u8 = 15; // atomic marker7 peer supports all NV12 still/preview leases
pub(super) const OFFER: u8 = 4; // SCM_RIGHTS on tag byte only
pub(super) const FRAME: u8 = 5;
pub(super) const HIGHRES_OFFER: u8 = 16;
pub(super) const HIGHRES_STILL: u8 = 17;
pub(super) const STILL: u8 = 6; // identical lease body; immutable still header determines the payload extent
pub(super) const READY: u8 = 0x26;
pub(super) const RELEASE: u8 = 0x27;
#[cfg(test)]
pub(super) const UHD_SLOT_BYTES: usize = onecamera::proto::PRIVATE_UHD_BYTES;
const MAX_SLOT_BYTES: usize = 4096 * 3072 * 3 / 2;

/// Use the fixed wire header's dimensions, not a HAL hint or a handset resolution table.
/// Either orientation is valid; an out-of-envelope strict NV12 session is refused.
pub(super) fn slot_bytes((w, h): (u32, u32)) -> Option<usize> {
    if w < 2 || h < 2 || (w | h) & 1 != 0 || w.max(h) > 4096 || w.min(h) > 3072 {
        return None;
    }
    Some(w as usize * h as usize * 3 / 2)
}

pub(super) fn highres_bytes((w, h): (u32, u32)) -> Option<usize> {
    onecamera::msg::highres_photo_size_bit((w, h)).map(|_| w as usize * h as usize * 3 / 2)
}

pub(super) const SLOTS: usize = 4;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Token {
    pub epoch: u64,
    pub sequence: u64,
    pub slot: u32,
}

#[derive(Clone, Copy)]
struct Lease {
    token: Token,
    since: Instant,
    announced: bool,
}

pub(super) struct Arena {
    map: FixedArenaMap,
    slot_bytes: usize,
    count: usize,
    readonly: OwnedFd,
    epoch: u64,
    next_sequence: u64,
    offered_at: Instant,
    ready: bool,
    leases: [Option<Lease>; SLOTS],
    pub sent: u64,
    pub peak_inflight: usize,
    pub lease_hold: super::StageTiming,
}

impl Arena {
    pub fn create(slot_bytes: usize) -> io::Result<Self> {
        if !(6..=MAX_SLOT_BYTES).contains(&slot_bytes) || !slot_bytes.is_multiple_of(6) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "camera v2 slot geometry"));
        }
        Self::create_inner(slot_bytes, SLOTS)
    }

    pub fn create_highres(slot_bytes: usize) -> io::Result<Self> {
        if !onecamera::msg::HIGHRES_PHOTO_SIZES.into_iter().any(|s| highres_bytes(s) == Some(slot_bytes)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "highres camera slot geometry"));
        }
        Self::create_inner(slot_bytes, 1)
    }

    fn create_inner(slot_bytes: usize, count: usize) -> io::Result<Self> {
        let (map, readonly) = FixedArenaMap::create(c"oneios-camera-v2", slot_bytes * count)?;
        static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);
        let epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
        if epoch == 0 {
            return Err(io::Error::other("camera v2 epoch exhausted"));
        }
        Ok(Self {
            map,
            slot_bytes,
            count,
            readonly,
            epoch,
            next_sequence: 1,
            offered_at: Instant::now(),
            ready: false,
            leases: [None; SLOTS],
            sent: 0,
            peak_inflight: 0,
            lease_hold: super::StageTiming::default(),
        })
    }

    /// Only the first byte of the offer carries SCM_RIGHTS; do not attach a descriptor twice if payload is partial.
    pub fn send_tag(&self, fd: RawFd) -> io::Result<usize> {
        // SAFETY: caller's live socket; ownership is not transferred.
        let sock = unsafe { BorrowedFd::borrow_raw(fd) };
        xh_core::fd::send_with_fds(
            sock,
            &[IoSlice::new(&[self.offer_tag()])],
            &[self.readonly.as_fd()],
            libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
        )
    }

    pub fn append_offer(&self, prefix: &mut Vec<u8>) {
        prefix.push(self.offer_tag());
        prefix.extend_from_slice(&self.epoch.to_le_bytes());
        prefix.extend_from_slice(&(self.slot_bytes as u32).to_le_bytes());
        prefix.extend_from_slice(&(self.count as u32).to_le_bytes());
    }

    fn offer_tag(&self) -> u8 {
        if self.count == 1 {
            HIGHRES_OFFER
        } else {
            OFFER
        }
    }
    pub fn matches_epoch(&self, epoch: u64) -> bool {
        self.epoch == epoch
    }

    pub fn confirm(&mut self, epoch: u64) -> Result<(), ()> {
        if epoch != self.epoch || self.ready {
            return Err(());
        }
        self.ready = true;
        Ok(())
    }

    pub fn needs_peer_control(&self) -> bool {
        !self.ready || self.leases.iter().any(Option::is_some)
    }
    pub fn active(&self) -> bool {
        self.ready
    }

    /// Neither a timeout nor a lens change reclaims outstanding slots; timeout terminates the stream.
    pub fn timeout(&self, limit: Duration, now: Instant) -> Option<Duration> {
        let started = if !self.ready {
            Some(self.offered_at)
        } else {
            self.leases.iter().flatten().map(|lease| lease.since).min()
        };
        started.map(|since| limit.saturating_sub(now.saturating_duration_since(since)))
    }

    pub fn free(&self) -> Option<usize> {
        if !self.active() {
            return None;
        }
        self.leases[..self.count].iter().position(Option::is_none)
    }

    /// Slot must remain unpublished while helper ring read writes into it.
    pub fn writable(&mut self, slot: usize) -> Option<&mut [u8]> {
        if !self.active() || slot >= self.count || self.leases[slot].is_some() {
            return None;
        }
        // SAFETY: valid mapped range, unleased slot, exclusive &mut self. No guest can read a live descriptor for it.
        Some(unsafe { std::slice::from_raw_parts_mut(self.map.as_ptr().add(slot * self.slot_bytes), self.slot_bytes) })
    }

    pub fn publish(&mut self, slot: usize, ts: u64, still: bool, prefix: &mut Vec<u8>) -> Result<Token, ()> {
        if !self.active()
            || slot >= self.count
            || self.leases[slot].is_some()
            || (self.count == 1 && !still)
            || ts == 0
            || ts > i64::MAX as u64
        {
            return Err(());
        }
        let token = Token { epoch: self.epoch, sequence: self.next_sequence, slot: slot as u32 };
        self.next_sequence = self.next_sequence.checked_add(1).ok_or(())?;
        // Publish completed pixel writes before the socket can tell guest to read.
        fence(Ordering::Release);
        self.leases[slot] = Some(Lease { token, since: Instant::now(), announced: false });
        self.peak_inflight = self.peak_inflight.max(self.leases.iter().flatten().count());
        prefix.push(if self.count == 1 {
            HIGHRES_STILL
        } else if still {
            STILL
        } else {
            FRAME
        });
        prefix.extend_from_slice(&token.epoch.to_le_bytes());
        prefix.extend_from_slice(&token.sequence.to_le_bytes());
        prefix.extend_from_slice(&token.slot.to_le_bytes());
        prefix.extend_from_slice(&ts.to_le_bytes());
        Ok(token)
    }

    // Publication enters the lease map before sendmsg; it is not releasable until the complete descriptor drained.
    pub fn announced(&mut self, token: Token) -> Result<(), ()> {
        let lease = self.leases.get_mut(token.slot as usize).and_then(Option::as_mut).ok_or(())?;
        if lease.token != token || lease.announced {
            return Err(());
        }
        lease.announced = true;
        self.sent += 1;
        Ok(())
    }

    pub fn release(&mut self, token: Token) -> Result<(), ()> {
        let slot = self.leases.get_mut(token.slot as usize).ok_or(())?;
        let lease = slot.filter(|lease| lease.token == token && lease.announced).ok_or(())?;
        let age = lease.since.elapsed();
        fence(Ordering::Acquire);
        *slot = None;
        self.lease_hold.note(age);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    #[test]
    fn shared_slot_uses_valid_negotiated_geometry_and_rejects_unbounded_values() {
        for (w, h) in [
            (2, 2),
            (640, 480),
            (1280, 720),
            (1920, 1080),
            (1080, 1920),
            (3840, 2160),
            (2160, 3840),
            (4000, 3000),
            (3072, 4096),
            (4096, 3072),
        ] {
            assert_eq!(slot_bytes((w, h)), Some((w * h * 3 / 2) as usize));
        }
        for dims in [
            (0, 0),
            (0, 1080),
            (1920, 0),
            (2, 1),
            (1279, 720),
            (1280, 719),
            (1921, 1080),
            (4098, 2),
            (4098, 3072),
            (3072, 4098),
            (4096, 3074),
            (3200, 3200),
            (u32::MAX, 16),
            (u32::MAX - 1, u32::MAX - 1),
        ] {
            assert!(slot_bytes(dims).is_none());
        }
        for bytes in [0, 5, 7, MAX_SLOT_BYTES + 6, usize::MAX] {
            assert!(Arena::create(bytes).is_err());
        }
    }

    #[test]
    fn highres_arena_has_only_one_still_lease_and_a_distinct_epoch() {
        let mut preview = Arena::create(slot_bytes((1440, 1080)).unwrap()).unwrap();
        preview.confirm(preview.epoch).unwrap();
        for dims in [(5712, 4284), (8160, 6120)] {
            let bytes = highres_bytes(dims).unwrap();
            assert!(Arena::create(bytes).is_err());
            let mut a = Arena::create_highres(bytes).unwrap();
            assert_ne!(preview.epoch, a.epoch);
            assert!(a.confirm(preview.epoch).is_err());
            let mut offer = Vec::new();
            a.append_offer(&mut offer);
            assert_eq!(offer[0], HIGHRES_OFFER);
            assert_eq!(&offer[9..13], &(bytes as u32).to_le_bytes());
            assert_eq!(&offer[13..17], &1u32.to_le_bytes());
            a.confirm(a.epoch).unwrap();
            assert!(a.writable(1).is_none());
            assert_eq!(a.writable(0).unwrap().len(), bytes);
            assert!(a.publish(0, 1, false, &mut Vec::new()).is_err());
            let mut wire = Vec::new();
            let token = a.publish(0, 1, true, &mut wire).unwrap();
            assert_eq!(wire[0], HIGHRES_STILL);
            assert!(a.free().is_none());
            assert!(a.release(token).is_err());
            assert!(preview.release(token).is_err());
            a.announced(token).unwrap();
            a.release(token).unwrap();
            assert!(a.release(token).is_err());
            assert_eq!(a.free(), Some(0));
        }
        assert!(highres_bytes((u32::MAX, u32::MAX)).is_none());
    }

    #[test]
    fn no_overwrite_until_exact_release() {
        let mut a = Arena::create(UHD_SLOT_BYTES).unwrap();
        assert!(a.free().is_none());
        assert!(a.confirm(a.epoch + 1).is_err());
        a.confirm(a.epoch).unwrap();
        assert!(a.confirm(a.epoch).is_err());
        let mut tokens = Vec::new();
        for i in 0..SLOTS {
            assert_eq!(a.free(), Some(i));
            a.writable(i).unwrap()[0] = i as u8;
            tokens.push(a.publish(i, 42 + i as u64, false, &mut Vec::new()).unwrap());
            assert!(a.writable(i).is_none());
            assert!(a.release(tokens[i]).is_err(), "cannot release a partial descriptor");
            a.announced(tokens[i]).unwrap();
        }
        assert!(a.free().is_none());
        assert!(a.release(Token { sequence: 0, ..tokens[0] }).is_err());
        assert!(a.release(Token { sequence: 99, ..tokens[0] }).is_err());
        assert!(a.release(Token { slot: 99, ..tokens[0] }).is_err());
        assert!(a.release(Token { epoch: a.epoch + 1, ..tokens[0] }).is_err());
        assert!(a.timeout(Duration::ZERO, Instant::now()).unwrap().is_zero());
        a.release(tokens[0]).unwrap();
        assert_eq!(a.free(), Some(0));
        let new = a.publish(0, 100, false, &mut Vec::new()).unwrap();
        assert!(new.sequence > tokens[3].sequence);
        assert!(a.release(tokens[0]).is_err());
        a.announced(new).unwrap();
        a.release(tokens[1]).unwrap();
        a.next_sequence = u64::MAX;
        assert!(a.publish(1, 101, false, &mut Vec::new()).is_err());
        assert_eq!(a.free(), Some(1), "failed wrap must not take a lease");
    }

    #[test]
    fn descriptor_is_read_only_and_shared_with_live_writer() {
        let (host, guest) = UnixStream::pair().unwrap();
        let mut a = Arena::create(UHD_SLOT_BYTES).unwrap();
        let mut packet = Vec::new();
        a.append_offer(&mut packet);
        assert_eq!(packet.len(), 17);
        assert_eq!(a.send_tag(host.as_raw_fd()).unwrap(), 1);
        let mut tag = [0];
        let rx = xh_core::fd::recv_with_fds(guest.as_fd(), &mut tag, 1, 0).unwrap();
        assert_eq!(tag[0], OFFER);
        assert_eq!(rx.length, 1);
        assert!(!rx.truncated);
        assert_eq!(rx.fds.len(), 1);
        let fd = rx.fds[0].as_raw_fd();
        // SAFETY: rx.fds owns this live descriptor; F_GETFL requires no third argument.
        assert_eq!(unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_ACCMODE, libc::O_RDONLY);
        // SAFETY: the same live descriptor supports F_GET_SEALS with no third argument.
        assert!(xh_core::fd::fixed_arena_seals_valid(unsafe { libc::fcntl(fd, libc::F_GET_SEALS) }));
        let bytes = UHD_SLOT_BYTES * SLOTS;
        // SAFETY: bytes is the verified arena size; the test asks the kernel to reject
        // a writable mapping of a read-only fd and never dereferences this result.
        let write = unsafe { libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_WRITE, libc::MAP_SHARED, fd, 0) };
        assert_eq!(write, libc::MAP_FAILED);
        // SAFETY: the fd is live and backs bytes of arena storage; mmap reports
        // failure separately and the test owns any resulting read-only mapping.
        let read = unsafe { libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_READ, libc::MAP_SHARED, fd, 0) };
        assert_ne!(read, libc::MAP_FAILED);
        a.confirm(a.epoch).unwrap();
        a.writable(2).unwrap()[0] = 99;
        let token = a.publish(2, 100, false, &mut Vec::new()).unwrap();
        // SAFETY: the read-only mapping succeeded, slot 2 is in bounds, and no
        // writer can alter its published bytes until the corresponding lease is released.
        assert_eq!(unsafe { *read.cast::<u8>().add(UHD_SLOT_BYTES * 2) }, 99);
        let mut next = Arena::create(UHD_SLOT_BYTES).unwrap();
        next.confirm(next.epoch).unwrap();
        assert!(next.release(token).is_err());
        drop(a);
        // SAFETY: the guest mapping stays live after dropping the host mapping;
        // the new arena is a distinct inode and cannot overwrite the old slot.
        assert_eq!(unsafe { *read.cast::<u8>().add(UHD_SLOT_BYTES * 2) }, 99);
        // SAFETY: this is our entire live mapping; it has no further readers.
        unsafe { libc::munmap(read, bytes) };
    }
}
