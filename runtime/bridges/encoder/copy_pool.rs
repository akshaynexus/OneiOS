// SPDX-License-Identifier: MIT
//! Bounded persistent row-copy workers for native HD/UHD NV12 input. No
//! worker outlives the synchronous borrow of its source/destination frame.
use crate::backend_ndk::Layout;
use std::ops::Range;
use xh_core::strips::Strips;

fn checked_bytes(layout: Layout) -> Option<(usize, usize, usize)> {
    if layout.input_bytes != 1 || layout.codec_bytes != 1 {
        return None;
    }
    let (src, dst) = layout.checked_byte_counts()?;
    let height = layout.coded_height as usize;
    Some((src, dst, height.checked_add(height / 2)?))
}

#[derive(Clone, Copy)]
struct Frame {
    src: *const u8,
    dst: *mut u8,
    layout: Layout,
}

// SAFETY: Strips::run waits for every borrowed job, even on unwind. Jobs
// read only the source and write disjoint destination row bands.
unsafe impl Sync for Frame {}

impl Frame {
    fn run(&self, Range { start, end }: Range<usize>) {
        let Frame { src, dst, layout: g } = *self;
        let (w, h, cw, ch, stride, slice) = (
            g.width as usize,
            g.height as usize,
            g.coded_width as usize,
            g.coded_height as usize,
            g.stride as usize,
            g.slice_height as usize,
        );
        // SAFETY: copy() checked src/dst extents and even nonzero dimensions,
        // stride/slice cover the coded frame. Each job confines writes to its
        // exclusive row band. Padding and the inter-plane gap are not written.
        unsafe {
            if g.tightly_packed() {
                let bytes = (end - start) * w;
                std::ptr::copy_nonoverlapping(src.add(start * w), dst.add(start * w), bytes);
                return;
            }
            for r in start..end {
                if r < ch {
                    let s = src.add(r.min(h - 1) * w);
                    let d = dst.add(r * stride);
                    std::ptr::copy_nonoverlapping(s, d, w);
                    if cw > w {
                        std::ptr::write_bytes(d.add(w), *s.add(w - 1), cw - w);
                    }
                } else {
                    let r = r - ch;
                    let s = src.add(w * h + r.min(h / 2 - 1) * w);
                    let d = dst.add(stride * (slice + r));
                    std::ptr::copy_nonoverlapping(s, d, w);
                    for x in (w..cw).step_by(2) {
                        *d.add(x) = *s.add(w - 2);
                        *d.add(x + 1) = *s.add(w - 1);
                    }
                }
            }
        }
    }
}

pub(crate) fn new(name: &str) -> Strips {
    let multicore = std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
    Strips::new(name, usize::from(multicore))
}

pub(crate) fn copy(pool: &Strips, src: &[u8], dst: &mut [u8], layout: Layout) -> bool {
    let Some((src_bytes, dst_bytes, rows)) = checked_bytes(layout) else { return false };
    if src.len() < src_bytes || dst.len() < dst_bytes {
        return false;
    }
    let frame = Frame { src: src.as_ptr(), dst: dst.as_mut_ptr(), layout };
    pool.run(rows, &|r| frame.run(r));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_odd_row_bands_and_padded_planes_identically() {
        for (w, h, cw, ch, stride, slice) in [
            (2, 2, 4, 4, 8, 6),
            (10, 6, 10, 6, 10, 6),
            (10, 6, 12, 8, 16, 10),
            (3840, 2160, 3840, 2160, 3840, 2160),
            (3840, 2160, 3840, 2176, 4096, 2192),
            (3840, 2160, 3904, 2176, 4096, 2192),
        ] {
            let layout = Layout::new(1, 1, w, h, cw, ch).with_rows(stride, slice);
            let (src_size, dst_size, _) = checked_bytes(layout).unwrap();
            let pool = Strips::new("test-copy", 1);
            let mut src: Vec<_> = (0..src_size + 7).map(|i| (i.wrapping_mul(37) % 251) as u8).collect();
            let mut expected = vec![0x64; dst_size + 17];
            let mut actual = expected.clone();
            for i in 0..3 {
                src[i] ^= 0xff;
                assert!(layout.place(&src, &mut expected));
                assert!(copy(&pool, &src, &mut actual, layout));
                assert_eq!(actual, expected);
            }
            assert!(!copy(&pool, &src[..src_size - 1], &mut actual, layout));
            assert!(!copy(&pool, &src, &mut actual[..dst_size - 1], layout));
            for bad in [Layout { stride: cw - 1, ..layout }, Layout { slice_height: ch - 1, ..layout }] {
                assert!(!copy(&pool, &src, &mut actual, bad));
                assert!(!bad.place(&src, &mut actual));
            }
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn single_thread_fallback_copies_complete_frame() {
        let pool = Strips::new("test-copy", 0);
        let layout = Layout::new(1, 1, 16, 8, 16, 8);
        let (n, _, _) = checked_bytes(layout).unwrap();
        let src: Vec<u8> = (0..n as u8).collect();
        let mut dst = vec![0; n];
        for _ in 0..2 {
            assert!(copy(&pool, &src, &mut dst, layout));
            assert_eq!(src, dst);
            dst.fill(0);
        }
    }
}
