// SPDX-License-Identifier: MIT
//! The helper's own copy of the guest's frame (B,G,R,X), and the hash of each tile: the picture the layer is to show,
//! which every post fills its buffer from. [`Snapshot::update`] reads each guest row once into `row`, hashes the
//! tiles from that stable copy, and copies a tile into `pixels` only when its hash differs. The hash therefore always
//! describes the bytes copied into the snapshot. Wide frames use up to 24 horizontal tiles (60 pixels at the S24
//! Ultra's 1440-pixel width); small frames keep the original four-tile layout. A tile's hash covers B,G,R, not X.
//! `full`: every pixel is the newest picture's (the first update or put of the whole frame makes it so).
use super::direct::{Direct, Walk};
use super::pool;
use super::protocol::FrameRef;
use super::{Rect, FORMAT_BGRX};
use crate::sys::{Errno, Result};
use xh_core::bytes::le;

pub const TILES: u32 = 4;
const WIDE_TILES: u32 = 24;
const WIDE_WIDTH: u32 = 256;
/// One row in this many is checked against the snapshot when xnuhost says a frame is the one before it again.
pub const SAME_CHECK: u32 = 16;
/// Consecutive heavy normal scans (`rows_changed >= height / 2`) required to enter motion-bypass mode.
pub(super) const MOTION_HEAVY_TRIGGER: u32 = 2;
/// Frames to bypass tile hashing once full-screen motion is detected, before running 1 normal hashed verification frame.
pub(super) const MOTION_BYPASS_FRAMES: u32 = 8;

/// Per-frame byte accounting for actual direct reads, not just the rectangle a producer supplied.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ScanStats {
    pub reported_bytes: u64,
    pub scanned_bytes: u64,
    pub snapshot_bytes: u64,
    pub equal_rows: u64,
    /// xnuhost said the frame is the one before it again, and the rows checked agreed: nothing more read
    pub same: u64,
    /// xnuhost said so, but a row checked differed: read whole after all
    pub same_differed: u64,
    /// frame copied whole via motion-bypass fast path (no per-tile memcmp/hashing)
    pub motion_bypass: u64,
}

pub struct Snapshot {
    pixels: Vec<u8>,
    row: Vec<u8>,
    hash: Vec<u64>,
    pub stride: usize,
    pub width: u32,
    pub height: u32,
    pub tile: u32,
    tiles_x: u32,
    pub full: bool,
    /// the seq of the last direct frame read whole into the snapshot (0: none, or xnuhost's pixels put over it since)
    last_seq: u64,
    /// consecutive heavy normal scans (`rows_changed >= height / 2`) while `full`
    consecutive_heavy: u32,
    /// remaining frames to run in motion-bypass mode before running a normal hashed scan
    motion_bypass_left: u32,
}

/// A zeroed vector of n items, or ENOMEM (the snapshot is 18 MB at 1440x3120: no memory is a case the helper handles).
fn zeroed<T: Copy + Default>(n: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| Errno(libc::ENOMEM))?;
    v.resize(n, T::default());
    Ok(v)
}

impl Snapshot {
    /// ENOMEM for a size of 0 or no memory.
    pub fn new(width: u32, height: u32) -> Result<Snapshot> {
        if width == 0 || height == 0 {
            return Err(Errno(libc::ENOMEM));
        }
        let stride = width as usize * 4;
        let tile = if width >= WIDE_WIDTH { width.div_ceil(WIDE_TILES) } else { width.div_ceil(TILES) };
        let tiles_x = width.div_ceil(tile);
        Ok(Snapshot {
            pixels: zeroed(height as usize * stride)?,
            row: zeroed(stride)?,
            hash: zeroed(height as usize * tiles_x as usize)?,
            stride,
            width,
            height,
            tile,
            tiles_x,
            full: false,
            last_seq: 0,
            consecutive_heavy: 0,
            motion_bypass_left: 0,
        })
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    #[cfg(test)]
    pub(super) fn hashes(&self) -> &[u64] {
        &self.hash
    }

    /// Reads each complete row of the pending direct frame once, then hashes and copies its changed tiles from the
    /// row scratch. Returns the bounding rectangle of changed tiles (empty: the snapshot already holds the frame) and
    /// an error of Direct::copy_direct's kind. Rows completed before a fault are in the snapshot; the incomplete row
    /// is ignored.
    #[cfg(test)]
    pub(super) fn update(&mut self, d: &Direct) -> (Rect, Result<()>) {
        let (r, result, _) = self.scan(d);
        (r, result)
    }

    #[cfg(test)]
    pub(super) fn scan_single_threaded(&mut self, d: &Direct) -> (Rect, Result<()>, ScanStats) {
        self.scan_impl(d, false)
    }

    pub(super) fn scan(&mut self, d: &Direct) -> (Rect, Result<()>, ScanStats) {
        self.scan_impl(d, true)
    }

    fn scan_impl(&mut self, d: &Direct, allow_parallel: bool) -> (Rect, Result<()>, ScanStats) {
        let mut stats = ScanStats::default();
        match self.same_as_before(d, &mut stats) {
            Ok(true) => {
                self.consecutive_heavy = 0;
                self.motion_bypass_left = 0;
                return (Rect::EMPTY, Ok(()), stats);
            }
            Ok(false) => {}
            Err(e) => {
                self.last_seq = 0;
                self.consecutive_heavy = 0;
                self.motion_bypass_left = 0;
                return (Rect::EMPTY, Err(e), stats);
            }
        }
        let mut k = match d.walk() {
            Ok(k) => k,
            Err(e) => {
                self.consecutive_heavy = 0;
                self.motion_bypass_left = 0;
                return (Rect::EMPTY, Err(e), stats);
            }
        };
        let width = k.s.width.min(self.width);
        let height = k.s.height.min(self.height);
        let mut reported = k.s.changed();
        if reported.clip(width, height) {
            stats.reported_bytes = u64::from(reported.w) * u64::from(reported.h) * 4;
        }

        // display-strips=on (xnuhost's OPTION_STRIPS): the row strips and the motion bypass; off, the one-thread scan.
        let strips_on = pool::enabled();
        let was_full = self.full;
        let use_bypass =
            strips_on && was_full && self.motion_bypass_left > 0 && width == self.width && height == self.height;

        let pool = if strips_on && allow_parallel && height >= pool::PARALLEL_MIN_ROWS {
            Some(pool::strip_pool())
        } else {
            None
        };
        let (changed, mut result, rows_changed) =
            if let Some(pool) = pool.filter(|p| p.workers() > 1 && height as usize >= p.workers()) {
                struct ScanStrip<'a> {
                    y0: u32,
                    y1: u32,
                    pixels: &'a mut [u8],
                    hash: &'a mut [u64],
                    walk: Walk<'a>,
                    changed: Rect,
                    result: Result<()>,
                    stats: ScanStats,
                    rows_changed: u32,
                }
                let n = pool.workers();
                let stride = self.stride;
                let tile = self.tile;
                let tiles_x = self.tiles_x;
                let full = self.full;
                let mut strips = Vec::with_capacity(n);
                let mut pixels_rem = &mut self.pixels[..height as usize * stride];
                let mut hash_rem = &mut self.hash[..height as usize * tiles_x as usize];
                for i in 0..n {
                    let y0 = (i as u32 * height) / n as u32;
                    let y1 = ((i as u32 + 1) * height) / n as u32;
                    let rows = (y1 - y0) as usize;
                    let (p_slice, p_tail) = pixels_rem.split_at_mut(rows * stride);
                    pixels_rem = p_tail;
                    let (h_slice, h_tail) = hash_rem.split_at_mut(rows * tiles_x as usize);
                    hash_rem = h_tail;
                    strips.push(ScanStrip {
                        y0,
                        y1,
                        pixels: p_slice,
                        hash: h_slice,
                        walk: k,
                        changed: Rect::EMPTY,
                        result: Ok(()),
                        stats: ScanStats::default(),
                        rows_changed: 0,
                    });
                }
                pool.for_each_mut(&mut strips, |strip| {
                    let mut scratch = Vec::new();
                    let (ch, res, st, rows_ch) = if use_bypass {
                        scan_rows_bypass(
                            &mut strip.walk,
                            strip.y0,
                            strip.y1,
                            width,
                            stride,
                            tiles_x,
                            strip.pixels,
                            strip.hash,
                            &mut scratch,
                        )
                    } else {
                        scan_rows(
                            &mut strip.walk,
                            strip.y0,
                            strip.y1,
                            width,
                            stride,
                            tile,
                            tiles_x,
                            full,
                            strip.pixels,
                            strip.hash,
                            &mut scratch,
                        )
                    };
                    strip.changed = ch;
                    strip.result = res;
                    strip.stats = st;
                    strip.rows_changed = rows_ch;
                });
                let mut merged_changed = Rect::EMPTY;
                let mut merged_result = Ok(());
                let mut merged_rows_changed = 0u32;
                for strip in &strips {
                    merged_changed.union(&strip.changed);
                    stats.scanned_bytes += strip.stats.scanned_bytes;
                    stats.snapshot_bytes += strip.stats.snapshot_bytes;
                    stats.equal_rows += strip.stats.equal_rows;
                    merged_rows_changed += strip.rows_changed;
                    if merged_result.is_ok() && strip.result.is_err() {
                        merged_result = strip.result;
                    }
                }
                (merged_changed, merged_result, merged_rows_changed)
            } else {
                let (ch, res, st, rows_ch) = if use_bypass {
                    scan_rows_bypass(
                        &mut k,
                        0,
                        height,
                        width,
                        self.stride,
                        self.tiles_x,
                        &mut self.pixels[..height as usize * self.stride],
                        &mut self.hash[..height as usize * self.tiles_x as usize],
                        &mut self.row,
                    )
                } else {
                    scan_rows(
                        &mut k,
                        0,
                        height,
                        width,
                        self.stride,
                        self.tile,
                        self.tiles_x,
                        self.full,
                        &mut self.pixels[..height as usize * self.stride],
                        &mut self.hash[..height as usize * self.tiles_x as usize],
                        &mut self.row,
                    )
                };
                stats.scanned_bytes += st.scanned_bytes;
                stats.snapshot_bytes += st.snapshot_bytes;
                stats.equal_rows += st.equal_rows;
                (ch, res, rows_ch)
            };

        if result.is_ok() && d.is_stale(k.s.seq) {
            result = Err(Errno(libc::ESTALE));
        }

        // Whole only when the guest's frame covers the snapshot: a smaller frame leaves the rest unknown.
        if result.is_ok() && !self.full {
            self.full = width == self.width && height == self.height;
        }
        self.last_seq = match &result {
            Ok(()) if self.full && width == self.width && height == self.height => k.s.seq,
            _ => 0,
        };
        if result.is_ok() {
            if use_bypass {
                stats.motion_bypass = 1;
                self.motion_bypass_left = self.motion_bypass_left.saturating_sub(1);
            } else if strips_on && was_full && width == self.width && height == self.height {
                if rows_changed > 0 && rows_changed.saturating_mul(2) >= height {
                    self.consecutive_heavy = self.consecutive_heavy.saturating_add(1);
                    if self.consecutive_heavy >= MOTION_HEAVY_TRIGGER {
                        self.motion_bypass_left = MOTION_BYPASS_FRAMES;
                    }
                } else {
                    self.consecutive_heavy = 0;
                    self.motion_bypass_left = 0;
                }
            } else {
                self.consecutive_heavy = 0;
                self.motion_bypass_left = 0;
            }
        } else {
            self.consecutive_heavy = 0;
            self.motion_bypass_left = 0;
        }
        (changed, result, stats)
    }

    /// xnuhost's own pixels (the memfd, B,G,R,X) over rectangle r of the snapshot; those tiles' hashes are dropped, so
    /// the next direct frame copies them again. EINVAL for another format.
    pub fn put(&mut self, f: &FrameRef<'_>, mut r: Rect) -> Result<()> {
        if f.pixels.is_empty() || f.format != FORMAT_BGRX {
            return Err(Errno(libc::EINVAL));
        }
        if !r.clip(self.width.min(f.width), self.height.min(f.height)) {
            return Ok(());
        }
        let bytes = r.w as usize * 4;
        for row in r.y..r.y + r.h {
            let to = row as usize * self.stride + r.x as usize * 4;
            let from = row as usize * f.stride as usize + r.x as usize * 4;
            self.pixels[to..to + bytes].copy_from_slice(&f.pixels[from..from + bytes]);
            let last = ((r.x + r.w - 1) / self.tile).min(self.tiles_x - 1);
            for t in r.x / self.tile..=last {
                self.hash[row as usize * self.tiles_x as usize + t as usize] = 0;
            }
        }
        if r == Rect::whole(self.width, self.height) {
            self.full = true;
        }
        self.last_seq = 0; // the snapshot is no longer the last direct frame as read
        self.consecutive_heavy = 0;
        self.motion_bypass_left = 0;
        Ok(())
    }

    /// xnuhost's `same` (2026-12-12): the frame is the one of seq - 1 again, the same guest buffer and no GPU submission
    /// between the two flushes. Trusted only right after that frame was read whole into this snapshot (no frame
    /// between, nothing of xnuhost's put over it, the same size), and checked: one row in [`SAME_CHECK`], a different
    /// one each frame, is compared with the snapshot, so a change the GPU-submission rule did not see (a CPU write) is
    /// found at once if it spans that many rows and within [`SAME_CHECK`] such frames otherwise. Ok(true): the
    /// snapshot holds the frame, nothing more to read; Ok(false): read it whole. A frame the camera's or any app's
    /// redraws made was costing a whole read of 12-18 MB against the snapshot (2.1-3.4 ms on the S24 Ultra), at 30-80%
    /// of the frames xnuhost sent.
    fn same_as_before(&mut self, d: &Direct, stats: &mut ScanStats) -> Result<bool> {
        let mut k = d.walk()?;
        if k.s.same == 0
            || !self.full
            || self.last_seq == 0
            || k.s.seq != self.last_seq.wrapping_add(1)
            || k.s.width != self.width
            || k.s.height != self.height
        {
            return Ok(false);
        }
        let row_bytes = self.width as usize * 4;
        let mut row = (k.s.seq % SAME_CHECK as u64) as u32;
        while row < self.height {
            let at = row as usize * self.stride;
            let equal = match k.row_view(row, 0, row_bytes)? {
                Some(view) => view == &self.pixels[at..at + row_bytes],
                None => {
                    let scratch = &mut self.row[..row_bytes];
                    k.row_into(row, 0, scratch)?;
                    *scratch == self.pixels[at..at + row_bytes]
                }
            };
            stats.scanned_bytes += row_bytes as u64;
            if !equal {
                stats.same_differed += 1;
                return Ok(false);
            }
            row += SAME_CHECK;
        }
        stats.same += 1;
        self.last_seq = k.s.seq;
        Ok(true)
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_rows(
    k: &mut Walk<'_>,
    y0: u32,
    y1: u32,
    width: u32,
    stride: usize,
    tile: u32,
    tiles_x: u32,
    full: bool,
    pixels: &mut [u8],
    hash: &mut [u64],
    row_scratch: &mut Vec<u8>,
) -> (Rect, Result<()>, ScanStats, u32) {
    let row_bytes = width as usize * 4;
    let (mut x0, mut x1, mut ry0, mut ry1) = (u32::MAX, 0u32, u32::MAX, 0u32);
    let mut stats = ScanStats::default();
    let mut result = Ok(());
    let mut rows_changed = 0u32;
    'rows: for row in y0..y1 {
        let local_row = (row - y0) as usize;
        // Fast path: view the row directly in guest RAM without copying 18 MiB/frame into `row_scratch`, falling back
        // to `row_into` only when a row crosses a non-contiguous segment boundary. Do not publish a partial row if a
        // segment is invalid.
        let read: &[u8] = match k.row_view(row, 0, row_bytes) {
            Ok(Some(view)) => view,
            Ok(None) => {
                if row_scratch.len() < row_bytes {
                    row_scratch.resize(row_bytes, 0);
                }
                let scratch = &mut row_scratch[..row_bytes];
                if let Err(e) = k.row_into(row, 0, scratch) {
                    result = Err(e);
                    break 'rows;
                }
                &*scratch
            }
            Err(e) => {
                result = Err(e);
                break 'rows;
            }
        };
        stats.scanned_bytes += row_bytes as u64;
        let row_start = local_row * stride;
        // A producer's damage is not a reliable bound: newer direct slots can supersede unseen ones.
        // A byte-for-byte match against a complete snapshot is an exact no-op independent of the
        // reported rectangle, and avoids hashing every tile of a static row. A different X byte only
        // makes us take the original path, whose hashes deliberately ignore X.
        if full && read == &pixels[row_start..row_start + row_bytes] {
            stats.equal_rows += 1;
            continue;
        }
        let hash_row = local_row * tiles_x as usize;
        let mut row_changed = false;
        for t in 0..tiles_x {
            let x = t * tile;
            let w = if x >= width { 0 } else { (width - x).min(tile) };
            if w == 0 {
                continue;
            }
            let at = x as usize * 4;
            let tile_bytes = &read[at..at + w as usize * 4];
            let slot = &mut hash[hash_row + t as usize];
            let to = row_start + at;
            let dst = &mut pixels[to..to + tile_bytes.len()];
            // A tile with a hash holds exactly the bytes that hash describes, so equal bytes are an unchanged
            // tile: one compare (memcmp) instead of hashing the guest's tile. A tile that differs is copied and
            // hashed once from the snapshot's stable copy (before 2026-12-12: hashed from guest RAM, then again
            // after the copy); a hash still equal means only X bytes changed, nothing to show.
            if *slot != 0 && tile_bytes == &*dst {
                continue;
            }
            dst.copy_from_slice(tile_bytes);
            stats.snapshot_bytes += tile_bytes.len() as u64;
            let h = hash_tile(dst, w);
            if *slot == h {
                continue;
            }
            *slot = h;
            row_changed = true;
            x0 = x0.min(x);
            x1 = x1.max(x + w);
            ry0 = ry0.min(row);
            ry1 = row + 1;
        }
        if row_changed {
            rows_changed += 1;
        }
    }
    let changed = if ry0 != u32::MAX { Rect::new(x0, ry0, x1 - x0, ry1 - ry0) } else { Rect::EMPTY };
    (changed, result, stats, rows_changed)
}

/// Motion-bypass fast path: copies each whole row in one contiguous SIMD memcpy and zeroes its tile hashes (so the next
/// normal hashed verification frame recomputes them if a row later changes), skipping all per-tile memcmp and scalar
/// `hash_tile` work during sustained full-screen scrolling/animation.
#[allow(clippy::too_many_arguments)]
fn scan_rows_bypass(
    k: &mut Walk<'_>,
    y0: u32,
    y1: u32,
    width: u32,
    stride: usize,
    tiles_x: u32,
    pixels: &mut [u8],
    hash: &mut [u64],
    row_scratch: &mut Vec<u8>,
) -> (Rect, Result<()>, ScanStats, u32) {
    let row_bytes = width as usize * 4;
    let (mut ry0, mut ry1) = (u32::MAX, 0u32);
    let mut stats = ScanStats::default();
    let mut result = Ok(());
    let mut rows_changed = 0u32;
    for row in y0..y1 {
        let local_row = (row - y0) as usize;
        let row_start = local_row * stride;
        let dst_row = &mut pixels[row_start..row_start + row_bytes];
        match k.row_view(row, 0, row_bytes) {
            Ok(Some(view)) => dst_row.copy_from_slice(view),
            Ok(None) => {
                if row_scratch.len() < row_bytes {
                    row_scratch.resize(row_bytes, 0);
                }
                let scratch = &mut row_scratch[..row_bytes];
                if let Err(e) = k.row_into(row, 0, scratch) {
                    result = Err(e);
                    break;
                }
                dst_row.copy_from_slice(scratch);
            }
            Err(e) => {
                result = Err(e);
                break;
            }
        }
        let hash_row = local_row * tiles_x as usize;
        hash[hash_row..hash_row + tiles_x as usize].fill(0);
        stats.scanned_bytes += row_bytes as u64;
        stats.snapshot_bytes += row_bytes as u64;
        ry0 = ry0.min(row);
        ry1 = row + 1;
        rows_changed += 1;
    }
    let changed = if ry0 != u32::MAX { Rect::new(0, ry0, width, ry1 - ry0) } else { Rect::EMPTY };
    (changed, result, stats, rows_changed)
}

/// Four lanes of two pixels each (one 64-bit word, the X bytes masked off), a rotate and a multiply a step: the four
/// chains run side by side, and the rotate brings every bit of a change into the low bits the next multiply spreads
/// up (a multiply alone only carries a change upwards: two pixels' high bytes could then cancel in 16 bits).
#[inline]
fn hash_step(lane: u64, w: u64) -> u64 {
    let lane = lane.wrapping_add((w & 0x00ff_ffff_00ff_ffff).wrapping_add(1));
    lane.rotate_left(23).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// The hash of a tile of `pixels` B,G,R,X pixels at the start of p. Never 0 (0: no hash, a tile xnuhost drew or not
/// read yet).
pub fn hash_tile(p: &[u8], pixels: u32) -> u64 {
    let (mut a, mut b, mut c, mut e) = (1u64, 2u64, 3u64, 4u64);
    let pixels = pixels as usize;
    let mut i = 0;
    while i + 8 <= pixels {
        let at = i * 4;
        a = hash_step(a, le::u64(p, at));
        b = hash_step(b, le::u64(p, at + 8));
        c = hash_step(c, le::u64(p, at + 16));
        e = hash_step(e, le::u64(p, at + 24));
        i += 8;
    }
    while i + 2 <= pixels {
        a = hash_step(a, le::u64(p, i * 4));
        i += 2;
    }
    if i < pixels {
        b = hash_step(b, le::u32(p, i * 4) as u64);
    }
    let mut h = a ^ b.wrapping_mul(3) ^ c.wrapping_mul(5) ^ e.wrapping_mul(7) ^ ((pixels as u64) << 48);
    h ^= h >> 31;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 29;
    h | 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{self, Map};
    use crate::xhd::direct::{Seg, Slot};
    use crate::xhd::protocol::{drain_direct, memfd, FrameRef, Kind, Message};
    use std::hint::black_box;
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};

    #[test]
    fn row_view_zero_copy_and_non_contiguous_fallback() {
        const W: u32 = 16;
        const H: u32 = 4;
        const STRIDE: usize = W as usize * 4; // 64 bytes/row
        const RAM: usize = 4096;
        const SLOT_BYTES: usize = 4096;

        let ram_fd = memfd("test-rv-ram", RAM).unwrap();
        let tab_fd = memfd("test-rv-tab", SLOT_BYTES).unwrap();
        let mut ram_map = Map::new(ram_fd.as_fd(), RAM, true).unwrap();
        let mut tab_map = Map::new(tab_fd.as_fd(), SLOT_BYTES, true).unwrap();

        // Populate two non-contiguous regions in RAM:
        // seg 0: [0..96) (row 0 = 0..64 fits in 1 seg; row 1 = 64..128 crosses non-contiguous seg 0 -> seg 1)
        // seg 1: [512..672) (160 bytes: second half of row 1 + row 2 + row 3)
        for i in 0..RAM {
            ram_map.bytes_mut()[i] = ((i * 7 + 3) & 0xff) as u8;
        }
        let slot = Slot {
            seq: 1,
            offset: 0,
            stride: STRIDE as u32,
            width: W,
            height: H,
            nsegs: 2,
            x: 0,
            y: 0,
            w: W,
            h: H,
            format: 1,
            same: 0,
        };
        tab_map.bytes_mut()[..Slot::BYTES].copy_from_slice(&slot.encode());
        let segs = [Seg { offset: 0, length: 96 }, Seg { offset: 512, length: 160 }];
        for (i, seg) in segs.iter().enumerate() {
            let at = Slot::BYTES + i * Seg::BYTES;
            tab_map.bytes_mut()[at..at + Seg::BYTES].copy_from_slice(&seg.encode());
        }

        let (x, helper) = sys::seqpacket_pair().unwrap();
        Message::new(Kind::Memory, RAM as u32, 0, 1, SLOT_BYTES as u32)
            .send(x.as_fd(), &[ram_fd.as_fd(), tab_fd.as_fd()], 0)
            .unwrap();
        Message::new(Kind::Frame, 0, 1, 0, 0).send(x.as_fd(), &[], 0).unwrap();

        let mut direct = Direct::new();
        let mut damage = Rect::EMPTY;
        assert!(drain_direct(helper.as_fd(), W, H, &mut damage, Some(&mut direct)));

        let mut walk = direct.walk().unwrap();
        // Row 0 fits inside seg 0 -> Some zero-copy view.
        assert_eq!(walk.row_view(0, 0, STRIDE).unwrap().unwrap(), &ram_map.bytes()[0..64]);
        // Row 1 crosses non-contiguous seg 0 -> seg 1 -> None (fallback required).
        assert!(walk.row_view(1, 0, STRIDE).unwrap().is_none());
        // Row 2 fits inside seg 1 -> Some zero-copy view at 512 + 32..512 + 96.
        assert_eq!(walk.row_view(2, 0, STRIDE).unwrap().unwrap(), &ram_map.bytes()[544..608]);

        // Verify Snapshot::update matches Direct::copy_direct byte-for-byte.
        let mut snap = Snapshot::new(W, H).unwrap();
        let (r, res) = snap.update(&direct);
        assert!(res.is_ok() && r == Rect::whole(W, H));
        let mut expected = vec![0u8; H as usize * STRIDE];
        direct.copy_direct(&mut expected, STRIDE, W, H, false, None).unwrap();
        assert_eq!(snap.pixels(), &expected);
        // Both contiguous and non-contiguous equal rows avoid tile hashing, not source validation.
        let (r2, res2, stats) = snap.scan(&direct);
        assert!(res2.is_ok() && r2.is_empty());
        assert_eq!((stats.equal_rows, stats.scanned_bytes, stats.snapshot_bytes), (4, 256, 0));

        // A lying/stale tiny producer hint cannot hide a disjoint real mutation in the later segment.
        let tiny = Slot { w: 1, h: 1, ..slot };
        tab_map.bytes_mut()[..Slot::BYTES].copy_from_slice(&tiny.encode());
        ram_map.bytes_mut()[544 + 4 * 12] ^= 0xfe;
        let (r3, res3, stats) = snap.scan(&direct);
        assert!(res3.is_ok());
        assert_eq!(r3, Rect::new(12, 2, 4, 1));
        assert_eq!(
            (stats.equal_rows, stats.reported_bytes, stats.scanned_bytes, stats.snapshot_bytes),
            (3, 4, 256, 16)
        );
        direct.copy_direct(&mut expected, STRIDE, W, H, false, Some(Rect::whole(W, H))).unwrap();
        assert_eq!(snap.pixels(), &expected);
    }

    /// xnuhost's `same` (2026-12-12): trusted only for the frame right after one read whole, checked one row in
    /// SAME_CHECK (a different row each frame), and never after xnuhost's own pixels were put over the snapshot.
    #[test]
    fn same_frame_is_checked_not_read() {
        const W: u32 = 16;
        const H: u32 = 40;
        const STRIDE: usize = W as usize * 4;
        const RAM: usize = 4096 * 4;
        const SLOT_BYTES: usize = 4096;
        let ram_fd = memfd("test-same-ram", RAM).unwrap();
        let tab_fd = memfd("test-same-tab", SLOT_BYTES).unwrap();
        let mut ram_map = Map::new(ram_fd.as_fd(), RAM, true).unwrap();
        let mut tab_map = Map::new(tab_fd.as_fd(), SLOT_BYTES, true).unwrap();
        for i in 0..RAM {
            ram_map.bytes_mut()[i] = ((i * 13 + 5) & 0xff) as u8;
        }
        let (x, helper) = sys::seqpacket_pair().unwrap();
        Message::new(Kind::Memory, RAM as u32, 0, 1, SLOT_BYTES as u32)
            .send(x.as_fd(), &[ram_fd.as_fd(), tab_fd.as_fd()], 0)
            .unwrap();
        let mut direct = Direct::new();
        let frame = |seq: u64, same: u32, tab: &mut Map, direct: &mut Direct| {
            let slot = Slot {
                seq,
                offset: 0,
                stride: STRIDE as u32,
                width: W,
                height: H,
                nsegs: 1,
                x: 0,
                y: 0,
                w: W,
                h: H,
                format: 1,
                same,
            };
            tab.bytes_mut()[..Slot::BYTES].copy_from_slice(&slot.encode());
            let seg = Seg { offset: 0, length: (STRIDE * H as usize) as u64 };
            tab.bytes_mut()[Slot::BYTES..Slot::BYTES + Seg::BYTES].copy_from_slice(&seg.encode());
            Message::new(Kind::Frame, 0, seq as u32, (seq >> 32) as u32, 0).send(x.as_fd(), &[], 0).unwrap();
            let mut damage = Rect::EMPTY;
            assert!(drain_direct(helper.as_fd(), W, H, &mut damage, Some(direct)));
        };
        let mut snap = Snapshot::new(W, H).unwrap();
        // The first frame says "same" but nothing was read before it: read whole.
        frame(1, 1, &mut tab_map, &mut direct);
        let (r, res, stats) = snap.scan(&direct);
        assert!(res.is_ok() && r == Rect::whole(W, H) && stats.same == 0);
        // The next one, the same again: rows 2, 18, 34 checked (seq 2), nothing more read.
        frame(2, 1, &mut tab_map, &mut direct);
        let (r, res, stats) = snap.scan(&direct);
        assert!(res.is_ok() && r.is_empty());
        assert_eq!((stats.same, stats.same_differed, stats.scanned_bytes), (1, 0, 3 * STRIDE as u64));
        // A CPU write xnuhost did not see, in a row frame 3 checks (3, 19, 35): found, read whole.
        ram_map.bytes_mut()[19 * STRIDE + 8] ^= 0x40;
        frame(3, 1, &mut tab_map, &mut direct);
        let (r, res, stats) = snap.scan(&direct);
        assert!(res.is_ok() && r == Rect::new(0, 19, 4, 1));
        assert_eq!((stats.same, stats.same_differed), (0, 1));
        // A write in a row frame 4 does not check (row 7; it checks 4, 20, 36): taken as the same; frame 5 is read
        // whole as it does not say "same", and finds it.
        ram_map.bytes_mut()[7 * STRIDE] ^= 0x40;
        frame(4, 1, &mut tab_map, &mut direct);
        let (r, _, stats) = snap.scan(&direct);
        assert!(r.is_empty() && stats.same == 1);
        frame(5, 0, &mut tab_map, &mut direct);
        let (r, _, stats) = snap.scan(&direct);
        assert!(r == Rect::new(0, 7, 4, 1) && stats.same == 0);
        // A frame skipped (seq 7 after 5): its "same" is about 6, which was never read.
        frame(7, 1, &mut tab_map, &mut direct);
        let (_, _, stats) = snap.scan(&direct);
        assert_eq!((stats.same, stats.scanned_bytes), (0, H as u64 * STRIDE as u64));
        // xnuhost's own pixels put over the snapshot: the next "same" is not trusted.
        let mem = vec![0u8; STRIDE * H as usize];
        let f = FrameRef { pixels: &mem, stride: STRIDE as u32, width: W, height: H, format: FORMAT_BGRX };
        snap.put(&f, Rect::new(0, 0, W, 1)).unwrap();
        frame(8, 1, &mut tab_map, &mut direct);
        let (r, _, stats) = snap.scan(&direct);
        assert!(stats.same == 0 && r == Rect::new(0, 0, W, 1));
        let mut expected = vec![0u8; H as usize * STRIDE];
        direct.copy_direct(&mut expected, STRIDE, W, H, false, Some(Rect::whole(W, H))).unwrap();
        assert_eq!(snap.pixels(), &expected);
    }

    #[test]
    fn parallel_scan_matches_single_threaded() {
        super::pool::set_enabled_for_test(true);
        const W: u32 = 300;
        const H: u32 = 131; // >= PARALLEL_MIN_ROWS (64) and not a multiple of 4
        const STRIDE: usize = W as usize * 4;
        const FRAME_BYTES: usize = STRIDE * H as usize;
        const SLOT_BYTES: usize = 64 << 10;

        for non_contiguous in [false, true] {
            // For non-contiguous segments, use odd segment lengths separated by gaps in RAM so rows across all
            // four horizontal strips cross non-contiguous boundaries and exercise the `row_into` fallback.
            let seg_len: usize = if non_contiguous { STRIDE * 3 / 2 + 12 } else { 16 << 10 };
            let gap: usize = if non_contiguous { 256 } else { 0 };
            let nsegs = FRAME_BYTES.div_ceil(seg_len);
            let ram_bytes = nsegs * (seg_len + gap) + 4096;

            let ram_fd = memfd("test-par-ram", ram_bytes).unwrap();
            let tab_fd = memfd("test-par-tab", SLOT_BYTES).unwrap();
            let mut ram_map = Map::new(ram_fd.as_fd(), ram_bytes, true).unwrap();
            let mut tab_map = Map::new(tab_fd.as_fd(), SLOT_BYTES, true).unwrap();

            for (i, b) in ram_map.bytes_mut().iter_mut().enumerate() {
                *b = ((i.wrapping_mul(31).wrapping_add(17)) & 0xff) as u8;
            }

            let mut segs = Vec::with_capacity(nsegs);
            let mut rem = FRAME_BYTES;
            for i in 0..nsegs {
                let len = seg_len.min(rem);
                rem -= len;
                let off = i * (seg_len + gap);
                segs.push(Seg { offset: off as u64, length: len as u64 });
            }

            let write_slot = |tab: &mut Map, seq: u64, x: u32, y: u32, w: u32, h: u32| {
                let slot = Slot {
                    seq,
                    offset: 0,
                    stride: STRIDE as u32,
                    width: W,
                    height: H,
                    nsegs: segs.len() as u32,
                    x,
                    y,
                    w,
                    h,
                    format: 1,
                    same: 0,
                };
                tab.bytes_mut()[..Slot::BYTES].copy_from_slice(&slot.encode());
                for (i, seg) in segs.iter().enumerate() {
                    let at = Slot::BYTES + i * Seg::BYTES;
                    tab.bytes_mut()[at..at + Seg::BYTES].copy_from_slice(&seg.encode());
                }
            };

            // Helper to map a logical frame byte offset to its physical offset in `ram_map`.
            let phys_offset = |logical: usize| -> usize {
                let mut pos = logical;
                for seg in &segs {
                    let len = seg.length as usize;
                    if pos < len {
                        return seg.offset as usize + pos;
                    }
                    pos -= len;
                }
                panic!("logical offset out of range");
            };

            write_slot(&mut tab_map, 1, 0, 0, W, H);
            let (x, helper) = sys::seqpacket_pair().unwrap();
            Message::new(Kind::Memory, ram_bytes as u32, 0, 1, SLOT_BYTES as u32)
                .send(x.as_fd(), &[ram_fd.as_fd(), tab_fd.as_fd()], 0)
                .unwrap();
            Message::new(Kind::Frame, 0, 1, 0, 0).send(x.as_fd(), &[], 0).unwrap();

            let mut direct = Direct::new();
            let mut damage = Rect::EMPTY;
            assert!(drain_direct(helper.as_fd(), W, H, &mut damage, Some(&mut direct)));

            let mut snap_par = Snapshot::new(W, H).unwrap();
            let mut snap_seq = Snapshot::new(W, H).unwrap();

            // 1. Full-frame initial scan.
            let (r_par, res_par, st_par) = snap_par.scan(&direct);
            let (r_seq, res_seq, st_seq) = snap_seq.scan_single_threaded(&direct);
            assert_eq!(res_par, Ok(()));
            assert_eq!(res_par, res_seq);
            assert_eq!(r_par, Rect::whole(W, H));
            assert_eq!(r_par, r_seq);
            assert_eq!(st_par, st_seq);
            assert_eq!(snap_par.pixels(), snap_seq.pixels());
            assert_eq!(snap_par.hashes(), snap_seq.hashes());
            assert!(snap_par.full && snap_seq.full);

            // 2. Unchanged frame.
            let (r_par, res_par, st_par) = snap_par.scan(&direct);
            let (r_seq, res_seq, st_seq) = snap_seq.scan_single_threaded(&direct);
            assert_eq!(res_par, Ok(()));
            assert_eq!(res_par, res_seq);
            assert_eq!(r_par, Rect::EMPTY);
            assert_eq!(r_par, r_seq);
            assert_eq!(st_par, st_seq);
            assert_eq!(st_par.equal_rows, H as u64);
            assert_eq!(snap_par.pixels(), snap_seq.pixels());
            assert_eq!(snap_par.hashes(), snap_seq.hashes());

            // 3. Partial-dirty across multiple strips, boundary rows, non-contiguous crossing row, and X-only byte.
            let mutations: &[(u32, u32, usize, u8)] = &[
                (5, 20, 0, 0x55),    // strip 0, B channel
                (32, 100, 1, 0x33),  // strip 0/1 boundary, G channel
                (33, 150, 2, 0x77),  // strip 1, R channel
                (67, 40, 3, 0xff),   // strip 2, X channel only (hash unchanged, rect unaffected)
                (129, 290, 0, 0xaa), // strip 3, near end
            ];
            for &(row, px, ch, xor) in mutations {
                let off = phys_offset(row as usize * STRIDE + px as usize * 4 + ch);
                ram_map.bytes_mut()[off] ^= xor;
            }
            write_slot(&mut tab_map, 2, 10, 10, 4, 4);
            Message::new(Kind::Frame, 0, 2, 0, 0).send(x.as_fd(), &[], 0).unwrap();
            assert!(drain_direct(helper.as_fd(), W, H, &mut damage, Some(&mut direct)));

            let (r_par, res_par, st_par) = snap_par.scan(&direct);
            let (r_seq, res_seq, st_seq) = snap_seq.scan_single_threaded(&direct);
            assert_eq!(res_par, Ok(()));
            assert_eq!(res_par, res_seq);
            assert_eq!(r_par, r_seq);
            assert!(!r_par.is_empty());
            assert_eq!(st_par, st_seq);
            assert_eq!(snap_par.pixels(), snap_seq.pixels());
            assert_eq!(snap_par.hashes(), snap_seq.hashes());

            // 4. Stale slot rejected with ESTALE.
            write_slot(&mut tab_map, 99, 0, 0, W, H);
            let (r_stale, res_stale, _) = snap_par.scan(&direct);
            assert_eq!(r_stale, Rect::EMPTY);
            assert_eq!(res_stale, Err(Errno(libc::ESTALE)));
        }
    }

    #[test]
    fn motion_bypass_activates_copies_identically_and_exits_cleanly() {
        super::pool::set_enabled_for_test(true);
        const W: u32 = 300;
        const H: u32 = 132; // >= PARALLEL_MIN_ROWS (64)
        const STRIDE: usize = W as usize * 4;
        const FRAME_BYTES: usize = STRIDE * H as usize;
        const SLOT_BYTES: usize = 64 << 10;

        for non_contiguous in [false, true] {
            let seg_len: usize = if non_contiguous { STRIDE * 3 / 2 + 12 } else { 16 << 10 };
            let gap: usize = if non_contiguous { 256 } else { 0 };
            let nsegs = FRAME_BYTES.div_ceil(seg_len);
            let ram_bytes = nsegs * (seg_len + gap) + 4096;

            let ram_fd = memfd("test-mb-ram", ram_bytes).unwrap();
            let tab_fd = memfd("test-mb-tab", SLOT_BYTES).unwrap();
            let mut ram_map = Map::new(ram_fd.as_fd(), ram_bytes, true).unwrap();
            let mut tab_map = Map::new(tab_fd.as_fd(), SLOT_BYTES, true).unwrap();

            for (i, b) in ram_map.bytes_mut().iter_mut().enumerate() {
                *b = ((i.wrapping_mul(19).wrapping_add(7)) & 0xff) as u8;
            }

            let mut segs = Vec::with_capacity(nsegs);
            let mut rem = FRAME_BYTES;
            for i in 0..nsegs {
                let len = seg_len.min(rem);
                rem -= len;
                let off = i * (seg_len + gap);
                segs.push(Seg { offset: off as u64, length: len as u64 });
            }

            let phys_offset = |logical: usize| -> usize {
                let mut pos = logical;
                for seg in &segs {
                    let len = seg.length as usize;
                    if pos < len {
                        return seg.offset as usize + pos;
                    }
                    pos -= len;
                }
                panic!("logical offset out of range");
            };

            let (x, helper) = sys::seqpacket_pair().unwrap();
            Message::new(Kind::Memory, ram_bytes as u32, 0, 1, SLOT_BYTES as u32)
                .send(x.as_fd(), &[ram_fd.as_fd(), tab_fd.as_fd()], 0)
                .unwrap();

            let mut direct = Direct::new();
            let send_frame = |tab: &mut Map, direct: &mut Direct, seq: u64, same: u32| {
                let slot = Slot {
                    seq,
                    offset: 0,
                    stride: STRIDE as u32,
                    width: W,
                    height: H,
                    nsegs: segs.len() as u32,
                    x: 0,
                    y: 0,
                    w: W,
                    h: H,
                    format: 1,
                    same,
                };
                tab.bytes_mut()[..Slot::BYTES].copy_from_slice(&slot.encode());
                for (i, seg) in segs.iter().enumerate() {
                    let at = Slot::BYTES + i * Seg::BYTES;
                    tab.bytes_mut()[at..at + Seg::BYTES].copy_from_slice(&seg.encode());
                }
                Message::new(Kind::Frame, 0, seq as u32, (seq >> 32) as u32, 0).send(x.as_fd(), &[], 0).unwrap();
                let mut damage = Rect::EMPTY;
                assert!(drain_direct(helper.as_fd(), W, H, &mut damage, Some(direct)));
            };

            let mutate_rows = |ram: &mut [u8], rows: std::ops::Range<u32>, delta: u8| {
                for row in rows {
                    // Touch first pixel's B channel in the row (guaranteed visible BGR change).
                    let off = phys_offset(row as usize * STRIDE);
                    ram[off] = ram[off].wrapping_add(delta);
                }
            };

            let mut snap = Snapshot::new(W, H).unwrap();
            let mut expected = vec![0u8; FRAME_BYTES];
            let mut seq = 1u64;

            // Frame 1: initial prime (!full) does not count as a motion frame.
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r, Rect::whole(W, H));
            assert_eq!(st.motion_bypass, 0);
            assert!(snap.full);

            // Frame 2: 1st heavy frame (>= H/2 rows) -> still normal hashed scan.
            seq += 1;
            mutate_rows(ram_map.bytes_mut(), 0..H, 1);
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r.h, H);
            assert_eq!(st.motion_bypass, 0);

            // Frame 3: 2nd consecutive heavy frame -> normal scan completes and arms motion bypass.
            seq += 1;
            mutate_rows(ram_map.bytes_mut(), 0..H, 2);
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r.h, H);
            assert_eq!(st.motion_bypass, 0);

            // Frames 4..4+MOTION_BYPASS_FRAMES: motion bypass active, byte-for-byte identical copy, hashes zeroed.
            for step in 0..MOTION_BYPASS_FRAMES {
                seq += 1;
                mutate_rows(ram_map.bytes_mut(), 0..H, (step as u8).wrapping_add(3));
                send_frame(&mut tab_map, &mut direct, seq, 0);
                let (r, res, st) = snap.scan(&direct);
                assert_eq!(res, Ok(()));
                assert_eq!(r, Rect::whole(W, H));
                assert_eq!(st.motion_bypass, 1);
                assert_eq!(st.scanned_bytes, FRAME_BYTES as u64);
                assert_eq!(st.snapshot_bytes, FRAME_BYTES as u64);
                assert!(snap.hashes().iter().all(|&h| h == 0));
                direct.copy_direct(&mut expected, STRIDE, W, H, false, Some(Rect::whole(W, H))).unwrap();
                assert_eq!(snap.pixels(), &expected);
            }

            // Verification frame while STILL scrolling: normal hashed scan runs and re-arms bypass.
            seq += 1;
            mutate_rows(ram_map.bytes_mut(), 0..H, 11);
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r.h, H);
            assert_eq!(st.motion_bypass, 0);
            direct.copy_direct(&mut expected, STRIDE, W, H, false, Some(Rect::whole(W, H))).unwrap();
            assert_eq!(snap.pixels(), &expected);

            // Next frame is in motion bypass again (re-armed).
            seq += 1;
            mutate_rows(ram_map.bytes_mut(), 0..H, 12);
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r, Rect::whole(W, H));
            assert_eq!(st.motion_bypass, 1);

            // Burn remaining bypass frames, then go STILL.
            for step in 1..MOTION_BYPASS_FRAMES {
                seq += 1;
                mutate_rows(ram_map.bytes_mut(), 0..H, (step as u8).wrapping_add(13));
                send_frame(&mut tab_map, &mut direct, seq, 0);
                let (_, res, st) = snap.scan(&direct);
                assert_eq!(res, Ok(()));
                assert_eq!(st.motion_bypass, 1);
            }

            // Screen is now STILL: verification frame immediately exits motion bypass and returns Rect::EMPTY!
            seq += 1;
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r, Rect::EMPTY);
            assert_eq!(st.motion_bypass, 0);
            assert_eq!(st.equal_rows, H as u64);

            // Subsequent still frame also returns Rect::EMPTY without bypass.
            seq += 1;
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r, Rect::EMPTY);
            assert_eq!(st.motion_bypass, 0);
            assert_eq!(st.equal_rows, H as u64);

            // Partial single-row mutation after exiting bypass: detected accurately and repopulates row hashes.
            seq += 1;
            let row = 42u32;
            let off = phys_offset(row as usize * STRIDE + 4 * 5);
            ram_map.bytes_mut()[off] ^= 0x55;
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r.y, row);
            assert_eq!(r.h, 1);
            assert_eq!(st.motion_bypass, 0);

            // Second single-tile mutation on that same row now has valid hashes -> only that tile is dirty.
            seq += 1;
            let px = snap.tile * 3 + 2;
            let off = phys_offset(row as usize * STRIDE + px as usize * 4);
            ram_map.bytes_mut()[off] ^= 0xaa;
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r, Rect::new(snap.tile * 3, row, snap.tile, 1));
            assert_eq!(st.motion_bypass, 0);

            // `same_as_before == Ok(true)` and `put()` both reset consecutive_heavy / motion_bypass_left.
            for _ in 0..MOTION_HEAVY_TRIGGER {
                seq += 1;
                mutate_rows(ram_map.bytes_mut(), 0..H, 1);
                send_frame(&mut tab_map, &mut direct, seq, 0);
                let (_, res, _) = snap.scan(&direct);
                assert_eq!(res, Ok(()));
            }
            // Armed now; a `same=1` unchanged frame must clear bypass.
            seq += 1;
            send_frame(&mut tab_map, &mut direct, seq, 1);
            let (r, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(r, Rect::EMPTY);
            assert_eq!(st.same, 1);
            assert_eq!(st.motion_bypass, 0);
            // Next heavy frame should NOT be in bypass since `same` reset it.
            seq += 1;
            mutate_rows(ram_map.bytes_mut(), 0..H, 1);
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (_, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(st.motion_bypass, 0);

            // Re-arm and verify `put()` clears bypass.
            seq += 1;
            mutate_rows(ram_map.bytes_mut(), 0..H, 1);
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (_, res, _) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            let mem = vec![0u8; FRAME_BYTES];
            let f = FrameRef { pixels: &mem, stride: STRIDE as u32, width: W, height: H, format: FORMAT_BGRX };
            snap.put(&f, Rect::new(0, 0, W, 1)).unwrap();
            seq += 1;
            mutate_rows(ram_map.bytes_mut(), 0..H, 1);
            send_frame(&mut tab_map, &mut direct, seq, 0);
            let (_, res, st) = snap.scan(&direct);
            assert_eq!(res, Ok(()));
            assert_eq!(st.motion_bypass, 0);

            // display-strips off (every host row but the S25 Ultra's): sustained full-screen motion never enters the
            // bypass and every frame keeps its exact per-tile hashes, the scan of before 2026-12-12.
            super::pool::set_enabled_for_test(false);
            for step in 0..(MOTION_HEAVY_TRIGGER + MOTION_BYPASS_FRAMES + 2) {
                seq += 1;
                mutate_rows(ram_map.bytes_mut(), 0..H, (step as u8).wrapping_add(40));
                send_frame(&mut tab_map, &mut direct, seq, 0);
                let (r, res, st) = snap.scan(&direct);
                assert_eq!(res, Ok(()));
                assert_eq!(r.h, H);
                assert_eq!(st.motion_bypass, 0);
                assert!(snap.hashes().iter().any(|&h| h != 0));
            }
            super::pool::set_enabled_for_test(true);
        }
    }

    #[test]
    #[ignore]
    fn bench_snapshot_update_1440x3120() {
        const W: u32 = 1440;
        const H: u32 = 3120;
        const STRIDE: usize = W as usize * 4;
        const FRAME_BYTES: usize = STRIDE * H as usize;
        const RAM: usize = 18 << 20;
        const SEG_LEN: usize = 16 << 10; // realistic 16 KiB guest pages
        const NSEGS: usize = FRAME_BYTES.div_ceil(SEG_LEN);
        const SLOTS: usize = 2;
        const SLOT_BYTES: usize = 32 << 10;
        const FRAMES: usize = 30;
        const CHANGED_ROWS: usize = (H as usize) / 20; // 5% of rows (156 rows)

        const { assert!(FRAME_BYTES <= RAM) };
        const { assert!(Slot::BYTES + NSEGS * Seg::BYTES <= SLOT_BYTES) };

        let ram_fd = memfd("bench-snap-ram", RAM).unwrap();
        let tab_fd = memfd("bench-snap-tab", SLOTS * SLOT_BYTES).unwrap();
        let mut ram_map = Map::new(ram_fd.as_fd(), RAM, true).unwrap();
        let mut tab_map = Map::new(tab_fd.as_fd(), SLOTS * SLOT_BYTES, true).unwrap();

        // Populate synthetic 18 MiB BGRX frame deterministically.
        for (i, b) in ram_map.bytes_mut()[..FRAME_BYTES].iter_mut().enumerate() {
            *b = ((i as u32).wrapping_mul(2654435761) >> 24) as u8;
        }

        // Write slot 0 + 16 KiB segment table.
        let slot = Slot {
            seq: 1,
            offset: 0,
            stride: STRIDE as u32,
            width: W,
            height: H,
            nsegs: NSEGS as u32,
            x: 0,
            y: 0,
            w: W,
            h: H,
            format: 1,
            same: 0,
        };
        tab_map.bytes_mut()[..Slot::BYTES].copy_from_slice(&slot.encode());
        for i in 0..NSEGS {
            let off = i * SEG_LEN;
            let len = SEG_LEN.min(RAM - off);
            let seg = Seg { offset: off as u64, length: len as u64 };
            let at = Slot::BYTES + i * Seg::BYTES;
            tab_map.bytes_mut()[at..at + Seg::BYTES].copy_from_slice(&seg.encode());
        }

        let (x, helper) = sys::seqpacket_pair().unwrap();
        let mem_msg = Message::new(Kind::Memory, RAM as u32, 0, SLOTS as u32, SLOT_BYTES as u32);
        let frame_msg = Message::new(Kind::Frame, 0, 1, 0, 0);
        mem_msg.send(x.as_fd(), &[ram_fd.as_fd(), tab_fd.as_fd()], 0).unwrap();
        frame_msg.send(x.as_fd(), &[], 0).unwrap();

        let mut direct = Direct::new();
        let mut damage = Rect::EMPTY;
        assert!(drain_direct(helper.as_fd(), W, H, &mut damage, Some(&mut direct)));

        let mut snap = Snapshot::new(W, H).unwrap();
        let tile_bytes = snap.tile as usize * 4;
        let tiles_x = snap.tiles_x as usize;

        // Prime 1 full frame.
        let (r0, e0) = snap.update(&direct);
        assert!(e0.is_ok() && snap.full && r0 == Rect::whole(W, H));

        let mutate_5pct = |ram: &mut [u8], step: usize| {
            for r in 0..CHANGED_ROWS {
                let row = (step * CHANGED_ROWS + r) % H as usize;
                let row_off = row * STRIDE;
                for t in 0..tiles_x {
                    // Flip a B byte in every tile of this row so the whole row is dirty.
                    ram[row_off + t * tile_bytes] ^= 0x5a;
                }
            }
        };

        // Warmup (2 frames)
        for w in 0..2 {
            mutate_5pct(ram_map.bytes_mut(), w);
            let (rect, res) = snap.update(black_box(&direct));
            assert!(res.is_ok() && !rect.is_empty());
            black_box(rect);
        }

        // Timed: 30 frames with 5% rows changed each frame.
        let mut total = Duration::ZERO;
        let mut changed_rows_sum = 0u64;
        for f in 0..FRAMES {
            mutate_5pct(ram_map.bytes_mut(), f + 2);
            let t0 = Instant::now();
            let (rect, res) = snap.update(black_box(&direct));
            total += t0.elapsed();
            assert!(res.is_ok() && !rect.is_empty());
            changed_rows_sum += u64::from(rect.h);
            black_box(rect);
        }
        black_box(changed_rows_sum);

        let ms = total.as_secs_f64() * 1e3;
        let ms_per_frame = ms / FRAMES as f64;
        let mb_s = (FRAMES * FRAME_BYTES) as f64 / total.as_secs_f64() / 1e6;
        println!(
            "BENCH bench_snapshot_update_1440x3120: {FRAMES} frames (1440x3120, 5% dirty) in {ms:.2} ms \
             ({ms_per_frame:.2} ms/frame, {mb_s:.1} MB/s)"
        );
    }
    /// The camera preview's frame (zm137, 2026-12-12): iOS's 1179x2556, 60% of the rows changed in every pixel.
    #[test]
    #[ignore]
    fn bench_snapshot_update_camera_1179x2556() {
        const W: u32 = 1179;
        const H: u32 = 2556;
        const STRIDE: usize = W as usize * 4;
        const FRAME_BYTES: usize = STRIDE * H as usize;
        const RAM: usize = 18 << 20;
        const SEG_LEN: usize = 16 << 10; // realistic 16 KiB guest pages
        const NSEGS: usize = FRAME_BYTES.div_ceil(SEG_LEN);
        const SLOTS: usize = 2;
        const SLOT_BYTES: usize = 32 << 10;
        const FRAMES: usize = 30;
        const CHANGED_ROWS: usize = (H as usize) * 6 / 10; // the preview: 60% of the rows, every pixel

        const { assert!(FRAME_BYTES <= RAM) };
        const { assert!(Slot::BYTES + NSEGS * Seg::BYTES <= SLOT_BYTES) };

        let ram_fd = memfd("bench-snap-ram", RAM).unwrap();
        let tab_fd = memfd("bench-snap-tab", SLOTS * SLOT_BYTES).unwrap();
        let mut ram_map = Map::new(ram_fd.as_fd(), RAM, true).unwrap();
        let mut tab_map = Map::new(tab_fd.as_fd(), SLOTS * SLOT_BYTES, true).unwrap();

        // Populate synthetic 18 MiB BGRX frame deterministically.
        for (i, b) in ram_map.bytes_mut()[..FRAME_BYTES].iter_mut().enumerate() {
            *b = ((i as u32).wrapping_mul(2654435761) >> 24) as u8;
        }

        // Write slot 0 + 16 KiB segment table.
        let slot = Slot {
            seq: 1,
            offset: 0,
            stride: STRIDE as u32,
            width: W,
            height: H,
            nsegs: NSEGS as u32,
            x: 0,
            y: 0,
            w: W,
            h: H,
            format: 1,
            same: 0,
        };
        tab_map.bytes_mut()[..Slot::BYTES].copy_from_slice(&slot.encode());
        for i in 0..NSEGS {
            let off = i * SEG_LEN;
            let len = SEG_LEN.min(RAM - off);
            let seg = Seg { offset: off as u64, length: len as u64 };
            let at = Slot::BYTES + i * Seg::BYTES;
            tab_map.bytes_mut()[at..at + Seg::BYTES].copy_from_slice(&seg.encode());
        }

        let (x, helper) = sys::seqpacket_pair().unwrap();
        let mem_msg = Message::new(Kind::Memory, RAM as u32, 0, SLOTS as u32, SLOT_BYTES as u32);
        let frame_msg = Message::new(Kind::Frame, 0, 1, 0, 0);
        mem_msg.send(x.as_fd(), &[ram_fd.as_fd(), tab_fd.as_fd()], 0).unwrap();
        frame_msg.send(x.as_fd(), &[], 0).unwrap();

        let mut direct = Direct::new();
        let mut damage = Rect::EMPTY;
        assert!(drain_direct(helper.as_fd(), W, H, &mut damage, Some(&mut direct)));

        let mut snap = Snapshot::new(W, H).unwrap();

        // Prime 1 full frame.
        let (r0, e0) = snap.update(&direct);
        assert!(e0.is_ok() && snap.full && r0 == Rect::whole(W, H));

        let mutate = |ram: &mut [u8], step: usize| {
            for r in 0..CHANGED_ROWS {
                let row = H as usize / 5 + r;
                let row_off = row * STRIDE;
                // every B,G,R byte of the row changes (the camera's picture)
                for (i, b) in ram[row_off..row_off + STRIDE].iter_mut().enumerate() {
                    if i % 4 != 3 {
                        *b = b.wrapping_add(1 + (step as u8 & 7));
                    }
                }
            }
        };

        // Warmup (2 frames)
        for w in 0..2 {
            mutate(ram_map.bytes_mut(), w);
            let (rect, res) = snap.update(black_box(&direct));
            assert!(res.is_ok() && !rect.is_empty());
            black_box(rect);
        }

        // Timed: 30 frames with 5% rows changed each frame.
        let mut total = Duration::ZERO;
        let mut changed_rows_sum = 0u64;
        for f in 0..FRAMES {
            mutate(ram_map.bytes_mut(), f + 2);
            let t0 = Instant::now();
            let (rect, res) = snap.update(black_box(&direct));
            total += t0.elapsed();
            assert!(res.is_ok() && !rect.is_empty());
            changed_rows_sum += u64::from(rect.h);
            black_box(rect);
        }
        black_box(changed_rows_sum);

        let ms = total.as_secs_f64() * 1e3;
        let ms_per_frame = ms / FRAMES as f64;
        let mb_s = (FRAMES * FRAME_BYTES) as f64 / total.as_secs_f64() / 1e6;
        println!(
            "BENCH bench_snapshot_update_camera_1179x2556: {FRAMES} frames (1179x2556, 60% of the rows, every pixel) in {ms:.2} ms \
             ({ms_per_frame:.2} ms/frame, {mb_s:.1} MB/s)"
        );
    }
}
