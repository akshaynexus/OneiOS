// SPDX-License-Identifier: MIT
//! Direct frames: the helper copies the guest's scanout from guest RAM itself (xnuhost's "memory" and "frame"
//! messages, runtime/xnuhost/src/display.rs).
use super::protocol::Message;
use super::Rect;
use crate::sys::{self, Errno, Map, Result};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use xh_core::bytes::le;

/// A slot of the direct table, as xnuhost writes it (struct xhd_slot, 64 bytes): the frame `seq`, rows of `stride`
/// bytes from byte `offset` of the segments (the guest's pages as offsets into the RAM memfd, in the scanout's order),
/// `width` x `height`, the rectangle x, y, w, h changed, format 1 (B,G,R,X/A). seq is written last. The slot's
/// `nsegs` segments ([`Seg`]) follow it in the table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub seq: u64,
    pub offset: u64,
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    pub nsegs: u32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub format: u32,
}

impl Slot {
    pub const BYTES: usize = 64;
    /// The byte offset of seq in a slot (written last, with release, by xnuhost).
    pub const SEQ_OFFSET: usize = 0;

    pub fn decode(b: &[u8]) -> Slot {
        Slot {
            seq: le::u64(b, 0),
            offset: le::u64(b, 8),
            stride: le::u32(b, 16),
            width: le::u32(b, 20),
            height: le::u32(b, 24),
            nsegs: le::u32(b, 28),
            x: le::u32(b, 32),
            y: le::u32(b, 36),
            w: le::u32(b, 40),
            h: le::u32(b, 44),
            format: le::u32(b, 48),
        }
    }

    /// The slot's 64 bytes (the padding zero).
    pub fn encode(&self) -> [u8; Slot::BYTES] {
        let mut out = [0u8; Slot::BYTES];
        out[0..8].copy_from_slice(&self.seq.to_le_bytes());
        out[8..16].copy_from_slice(&self.offset.to_le_bytes());
        let words = [self.stride, self.width, self.height, self.nsegs, self.x, self.y, self.w, self.h, self.format];
        for (i, v) in words.into_iter().enumerate() {
            out[16 + i * 4..20 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }

    pub(super) fn changed(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
}

/// A segment of a slot: `length` bytes at `offset` of the RAM memfd (struct xhd_seg, 16 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seg {
    pub offset: u64,
    pub length: u64,
}

impl Seg {
    pub const BYTES: usize = 16;

    pub fn decode(b: &[u8]) -> Seg {
        Seg { offset: le::u64(b, 0), length: le::u64(b, 8) }
    }

    pub fn encode(&self) -> [u8; Seg::BYTES] {
        let mut out = [0u8; Seg::BYTES];
        out[..8].copy_from_slice(&self.offset.to_le_bytes());
        out[8..].copy_from_slice(&self.length.to_le_bytes());
        out
    }
}

/// The newest frame xnuhost sent: that slot, that seq, and its `sent` (0: not known).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingFrame {
    pub slot: u32,
    pub seq: u64,
    pub sent_us: u32,
}

/// Guest RAM, either one memfd or a contiguous virtual mapping of the A55's separate dma-bufs.
enum RamMap {
    Single(Map),
    Chunked(ChunkedRam),
}

impl RamMap {
    fn len(&self) -> usize {
        match self { Self::Single(m) => m.len(), Self::Chunked(m) => m.len }
    }
    fn is_ready(&self) -> bool {
        match self { Self::Single(_) => true, Self::Chunked(m) => m.is_ready() }
    }
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Single(m) => m.bytes(),
            Self::Chunked(m) => {
                assert!(m.is_ready(), "a chunked RAM map before its last chunk");
                // SAFETY: ChunkedRam reserves the full range and only marks it ready after every page-aligned chunk
                // has been mapped read-only. The mapping lives until ChunkedRam is dropped.
                unsafe { std::slice::from_raw_parts(m.ptr.cast::<u8>(), m.len) }
            }
        }
    }
}

/// A reserved contiguous RAM view filled in order from the chunk descriptors sent by xnuhost.
struct ChunkedRam {
    ptr: *mut libc::c_void,
    len: usize,
    chunk_size: u64,
    expected: u32,
    next: u32,
    fds: Vec<OwnedFd>,
}

impl ChunkedRam {
    fn pending(len: usize) -> Self {
        Self { ptr: std::ptr::null_mut(), len, chunk_size: 0, expected: 0, next: 0, fds: Vec::new() }
    }

    fn is_ready(&self) -> bool { self.ptr != std::ptr::null_mut() && self.expected != 0 && self.next == self.expected }

    fn add_batch(&mut self, start: u32, chunk_size: u32, fds: Vec<OwnedFd>) -> bool {
        const MAX_CHUNKS: u32 = 1024;
        if fds.is_empty() || fds.len() > sys::MAX_FDS || start != self.next || chunk_size == 0 || chunk_size > (64 << 20) {
            return false;
        }
        // Determine and reserve the virtual range on the first batch. The last DMA-BUF may be shorter than a chunk.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page <= 0 || self.len == 0 || self.len as u64 % page as u64 != 0 || u64::from(chunk_size) % page as u64 != 0 {
            return false;
        }
        if self.chunk_size == 0 {
            let count = (self.len as u64).div_ceil(u64::from(chunk_size));
            if count == 0 || count > u64::from(MAX_CHUNKS) { return false; }
            // SAFETY: reserve a new address range; MAP_FIXED below only replaces exact subranges of this reservation.
            let p = unsafe { libc::mmap(std::ptr::null_mut(), self.len, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
            if p == libc::MAP_FAILED { return false; }
            self.ptr = p;
            self.chunk_size = u64::from(chunk_size);
            self.expected = count as u32;
        } else if self.chunk_size != u64::from(chunk_size) {
            return false;
        }
        let count = fds.len() as u32;
        if start.checked_add(count).is_none_or(|end| end > self.expected) { return false; }
        for (offset, fd) in fds.iter().enumerate() {
            let index = start + offset as u32;
            let at = u64::from(index) * self.chunk_size;
            let bytes = (self.len as u64 - at).min(self.chunk_size);
            if bytes == 0 || bytes % page as u64 != 0 { return false; }
            let Ok(bytes_usize) = usize::try_from(bytes) else { return false };
            let target = unsafe { self.ptr.cast::<u8>().add(at as usize) };
            // SAFETY: the chunk lies inside the reserved RAM range; the dma-buf starts at offset zero and is read-only.
            let mapped = unsafe { libc::mmap(target.cast(), bytes_usize, libc::PROT_READ, libc::MAP_SHARED | libc::MAP_FIXED, fd.as_raw_fd(), 0) };
            if mapped == libc::MAP_FAILED || mapped != target.cast() { return false; }
        }
        self.next += count;
        self.fds.extend(fds);
        true
    }
}

impl Drop for ChunkedRam {
    fn drop(&mut self) {
        if self.ptr != std::ptr::null_mut() {
            // SAFETY: the whole reserved range belongs to this value, including every mapped chunk.
            unsafe { libc::munmap(self.ptr, self.len) };
        }
    }
}

// SAFETY: the address range and its owned descriptors are process memory with no thread affinity.
unsafe impl Send for ChunkedRam {}
unsafe impl Sync for ChunkedRam {}

/// Guest RAM and the table, mapped read-only. `_fds` retains the memfd/table descriptors for the mapping lifetime.
struct Memory {
    ram: RamMap,
    table: Map,
    slots: u32,
    slot_bytes: u32,
    _fds: Vec<OwnedFd>,
}

/// The helper's end of direct frames: the maps (none until xnuhost's "memory") and the pending frame.
#[derive(Default)]
pub struct Direct {
    memory: Option<Memory>,
    /// A frame came: the newest.
    pub pending: Option<PendingFrame>,
    /// xnuhost's options (OPTION_*), 0 until an "options" message says otherwise.
    pub options: u32,
}

impl Direct {
    pub fn new() -> Direct {
        Direct::default()
    }

    /// Whether xnuhost's "memory" came and was mapped.
    pub fn is_mapped(&self) -> bool {
        self.memory.as_ref().is_some_and(|m| m.ram.is_ready())
    }

    pub fn ram_size(&self) -> u64 {
        self.memory.as_ref().map_or(0, |m| m.ram.len() as u64)
    }

    pub fn slots(&self) -> u32 {
        self.memory.as_ref().map_or(0, |m| m.slots)
    }

    /// XHDM with two descriptors is the original single-memfd path (kept for old xnuhost builds). With one descriptor,
    /// XHDM carries the table and the following XHDC packets supply the guest RAM's DMA-BUF chunks.
    pub(crate) fn take_memory(&mut self, m: &Message, fds: Vec<OwnedFd>) {
        let ram = Message::wide(m.a, m.b);
        let (slots, slot_bytes) = (m.c, m.d);
        if !matches!(fds.len(), 1 | 2) || slots == 0 || slots > 64
            || (slot_bytes as usize) < Slot::BYTES || slot_bytes > 64 << 20 || slot_bytes % 8 != 0 || ram == 0
        { self.memory = None; self.pending = None; return; }
        let table_index = if fds.len() == 2 { 1 } else { 0 };
        let Ok((table_file, _)) = sys::file_size(fds[table_index].as_fd()) else {
            self.memory = None;
            self.pending = None;
            return;
        };
        let table_bytes = u64::from(slots) * u64::from(slot_bytes);
        if table_bytes > table_file as u64 { self.memory = None; self.pending = None; return; }
        let Ok(table_len) = usize::try_from(table_bytes) else { self.memory = None; self.pending = None; return; };
        let Ok(table) = Map::new(fds[table_index].as_fd(), table_len, false) else { self.memory = None; self.pending = None; return; };
        let ram_map = if fds.len() == 2 {
            let Ok((ram_file, _)) = sys::file_size(fds[0].as_fd()) else { self.memory = None; self.pending = None; return; };
            if ram > ram_file as u64 { self.memory = None; self.pending = None; return; }
            let Ok(ram_len) = usize::try_from(ram) else { self.memory = None; self.pending = None; return; };
            let Ok(map) = Map::new(fds[0].as_fd(), ram_len, false) else { self.memory = None; self.pending = None; return; };
            RamMap::Single(map)
        } else {
            let Ok(ram_len) = usize::try_from(ram) else { self.memory = None; self.pending = None; return; };
            RamMap::Chunked(ChunkedRam::pending(ram_len))
        };
        self.memory = Some(Memory { ram: ram_map, table, slots, slot_bytes, _fds: fds });
        self.pending = None;
    }

    /// XHDC supplies up to four DMA-BUF descriptors for one contiguous run of the guest's RAM file.
    pub(crate) fn take_memory_chunks(&mut self, m: &Message, fds: Vec<OwnedFd>) {
        let result = m.d == 0 && m.b as usize == fds.len() && self.memory.as_mut().is_some_and(|memory| match &mut memory.ram {
            RamMap::Chunked(ram) => ram.add_batch(m.a, m.c, fds),
            RamMap::Single(_) => false,
        });
        if !result { self.memory = None; self.pending = None; }
    }

    /// xnuhost's "frame": the newest frame wins (an older seq, or a slot past the table, changes nothing).
    pub(crate) fn offer(&mut self, slot: u32, seq: u64, sent_us: u32) {
        if self.memory.as_ref().is_some_and(|m| m.ram.is_ready() && slot < m.slots) && self.pending.is_none_or(|p| seq > p.seq) {
            self.pending = Some(PendingFrame { slot, seq, sent_us });
        }
    }

    /// The rows of the pending frame's slot.
    pub(crate) fn walk(&self) -> Result<Walk<'_>> {
        let (Some(mem), Some(p)) = (&self.memory, self.pending) else { return Err(Errno(libc::EINVAL)) };
        if p.slot >= mem.slots || !mem.ram.is_ready() {
            return Err(Errno(libc::EINVAL));
        }
        let table = mem.table.bytes();
        let base = p.slot as usize * mem.slot_bytes as usize;
        let s = Slot::decode(&table[base..base + Slot::BYTES]);
        // SAFETY: base is a multiple of slot_bytes (a multiple of 8) in a page-aligned map, so the seq word is aligned;
        // xnuhost writes it with a release store, read here with acquire.
        let seq =
            unsafe { &*(mem.table.as_ptr().add(base + Slot::SEQ_OFFSET) as *const AtomicU64) }.load(Ordering::Acquire);
        if seq != p.seq || s.seq != p.seq {
            return Err(Errno(libc::ESTALE)); // reused already
        }
        let max_segs = (mem.slot_bytes as usize - Slot::BYTES) / Seg::BYTES;
        if s.format != 1
            || s.width == 0
            || s.height == 0
            || (s.stride as u64) < s.width as u64 * 4
            || s.nsegs as usize > max_segs
        {
            return Err(Errno(libc::EINVAL));
        }
        Ok(Walk { ram: mem.ram.bytes(), segs: &table[base + Slot::BYTES..], s, at: 0, start: 0 })
    }

    /// Copy a rectangle of the pending frame (`only`, or None: the slot's changed rectangle; clipped to the frame and
    /// to dst_width x dst_height) from guest RAM into a B,G,R,X/A buffer (swap: R,G,B,X, alpha 0xff). The rectangle
    /// copied, or the error: a slot that changed (ESTALE) or does not fit RAM (EINVAL) copies nothing more.
    pub fn copy_direct(
        &self,
        dst: &mut [u8],
        dst_stride: usize,
        dst_width: u32,
        dst_height: u32,
        swap: bool,
        only: Option<Rect>,
    ) -> Result<Rect> {
        let mut k = self.walk()?;
        let mut r = only.unwrap_or_else(|| k.s.changed());
        if !r.clip(k.s.width, k.s.height) || !r.clip(dst_width, dst_height) {
            return Ok(Rect::EMPTY);
        }
        for row in r.y..r.y + r.h {
            let to = &mut dst[row as usize * dst_stride + r.x as usize * 4..][..r.w as usize * 4];
            k.row_into(row, r.x, to)?;
            if swap {
                super::swap_bgrx_in_place(to);
            }
        }
        Ok(r)
    }
}

/// A cursor over a slot's segments, for rows that only go forward.
pub(crate) struct Walk<'a> {
    ram: &'a [u8],
    segs: &'a [u8],
    pub(crate) s: Slot,
    at: u32,
    start: u64,
}

impl<'a> Walk<'a> {
    fn seg(&self, i: u32) -> Seg {
        Seg::decode(&self.segs[i as usize * Seg::BYTES..][..Seg::BYTES])
    }

    /// Zero-copy view `&'a [u8]` of `len` bytes starting at `(row, x)` when they lie inside a single segment (or
    /// physically contiguous segments) of guest RAM; `Ok(None)` when the row crosses a non-contiguous segment
    /// boundary (caller falls back to [`Self::row_into`]); `Err(EINVAL)` when out of range.
    pub(crate) fn row_view(&mut self, row: u32, x: u32, len: usize) -> Result<Option<&'a [u8]>> {
        let invalid = Errno(libc::EINVAL);
        let want = (row as u64)
            .checked_mul(self.s.stride as u64)
            .and_then(|v| v.checked_add(self.s.offset))
            .and_then(|v| v.checked_add(x as u64 * 4))
            .ok_or(invalid)?;
        while self.at < self.s.nsegs {
            let end = self.start.checked_add(self.seg(self.at).length).ok_or(invalid)?;
            if want < end {
                break;
            }
            self.start = end;
            self.at += 1;
        }
        if self.at >= self.s.nsegs {
            return Err(invalid);
        }
        let g = self.seg(self.at);
        let ram_size = self.ram.len() as u64;
        if g.offset > ram_size || g.length > ram_size - g.offset || want < self.start {
            return Err(invalid);
        }
        let inside = want - self.start;
        let from = (g.offset + inside) as usize;
        let mut avail = g.length - inside;
        if avail >= len as u64 {
            return Ok(Some(&self.ram[from..from + len]));
        }
        // Also allow zero-copy across consecutive segments that are physically contiguous in guest RAM.
        let mut i = self.at + 1;
        let mut expected_off = g.offset + g.length;
        while avail < len as u64 {
            if i >= self.s.nsegs {
                return Err(invalid);
            }
            let ng = self.seg(i);
            if ng.offset > ram_size || ng.length > ram_size - ng.offset {
                return Err(invalid);
            }
            if ng.offset != expected_off {
                return Ok(None);
            }
            avail += ng.length;
            expected_off += ng.length;
            i += 1;
        }
        Ok(Some(&self.ram[from..from + len]))
    }

    /// Pixels [x, x + to.len() / 4) of a row into `to`, in order. EINVAL when the row reaches past the segments or a
    /// segment past RAM. (Sums that would wrap are refused as well: the C let them wrap.)
    pub(crate) fn row_into(&mut self, row: u32, x: u32, to: &mut [u8]) -> Result<()> {
        let invalid = Errno(libc::EINVAL);
        let want = (row as u64)
            .checked_mul(self.s.stride as u64)
            .and_then(|v| v.checked_add(self.s.offset))
            .and_then(|v| v.checked_add(x as u64 * 4))
            .ok_or(invalid)?;
        while self.at < self.s.nsegs {
            let end = self.start.checked_add(self.seg(self.at).length).ok_or(invalid)?;
            if want < end {
                break;
            }
            self.start = end;
            self.at += 1;
        }
        let ram_size = self.ram.len() as u64;
        let (mut i, mut i_start, mut pos, mut done) = (self.at, self.start, want, 0usize);
        while done < to.len() {
            if i >= self.s.nsegs {
                return Err(invalid);
            }
            let g = self.seg(i);
            if g.offset > ram_size || g.length > ram_size - g.offset || pos < i_start {
                return Err(invalid);
            }
            let inside = (pos - i_start).min(g.length);
            let n = ((g.length - inside) as usize).min(to.len() - done);
            let from = (g.offset + inside) as usize;
            to[done..done + n].copy_from_slice(&self.ram[from..from + n]);
            done += n;
            pos += n as u64;
            if done < to.len() {
                i_start = i_start.checked_add(g.length).ok_or(invalid)?;
                i += 1;
            }
        }
        Ok(())
    }
}
