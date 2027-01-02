// SPDX-License-Identifier: MIT
//! Layout and SDR color contract of the OPTIONAL camera PRIVATE -> 420f import.
//! This is the layout of *our output texture*, never an interpretation of a gralloc allocation.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Packed {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) tex_width: i32,
    pub(super) tex_height: i32,
    pub(super) bytes: usize,
}

impl Packed {
    pub(super) fn new(w: u32, h: u32) -> Option<Self> {
        if w < 4 || h < 2 || w % 4 != 0 || h % 2 != 0 || w.max(h) > 3840 || w.min(h) > 2160 {
            return None;
        }
        let (tex_width, tex_height) = (w / 4, h + h / 2);
        Some(Self {
            width: w as i32,
            height: h as i32,
            tex_width: tex_width as i32,
            tex_height: tex_height as i32,
            bytes: tex_width as usize * tex_height as usize * 4,
        })
    }

    pub(super) fn accepts(&self, w: u32, h: u32, layers: u32, usage: u64, dst: usize) -> bool {
        const SAMPLED: u64 = 1 << 8; // AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE
        const PROTECTED: u64 = 1 << 14; // AHARDWAREBUFFER_USAGE_PROTECTED_CONTENT
        w == self.width as u32
            && h == self.height as u32
            && layers == 1
            && usage & (PROTECTED | SAMPLED) == SAMPLED
            && dst == self.bytes
    }
}

/// Column-major affine conversion of sampled *normalized Y,Cb,Cr* to full-range BT.601 8-bit values,
/// stored normalized for quantization in an undithered RGBA8 renderbuffer. No RGB intermediate image.
/// Only ordinary SDR dataspaces with known transfer, matrix and range. In particular, UNKNOWN,
/// BT.2020/HDR and the mere fact that the camera asked for JFIF are not an observed output dataspace.
pub(super) fn color_matrix(space: i32) -> Option<[f32; 16]> {
    // Android DataSpace: legacy JFIF/BT.601 625/525/BT.709, plus modern STANDARD | TRANSFER | RANGE.
    const TRANSFER_SMPTE_170M: i32 = 3 << 22;
    const FULL: i32 = 1 << 27;
    const LIMITED: i32 = 2 << 27;
    let (is_709, limited) = match space {
        0x101 => (false, false),
        0x102 | 0x103 => (false, true),
        0x104 => (true, true),
        v => {
            let standard = (v >> 16) & 63;
            let range = v & (7 << 27);
            if !matches!(range, FULL | LIMITED)
                || !matches!(standard, 1 | 2 | 4)
                || v != ((standard << 16) | TRANSFER_SMPTE_170M | range)
            {
                return None;
            }
            (standard == 1, range == LIMITED)
        }
    };
    let mut matrix = [0.0; 16];
    let y_scale = if limited { 255.0 / 219.0 } else { 1.0 };
    let uv_scale = if limited { 255.0 / 224.0 } else { 1.0 };
    let (kr, kb) = if is_709 { (0.2126, 0.0722) } else { (0.299, 0.114) };
    let kg = 1.0 - kr - kb;
    // R'=Y'+dr*Cr, B'=Y'+db*Cb, G'=Y'-(Kr*dr*Cr+Kb*db*Cb)/Kg.
    // Destination luma = source luma + du*Cb + dv*Cr.
    let (dr, db) = (2.0 * (1.0 - kr), 2.0 * (1.0 - kb));
    let du = if is_709 { db * (0.114 - 0.587 * kb / kg) } else { 0.0 };
    let dv = if is_709 { dr * (0.299 - 0.587 * kr / kg) } else { 0.0 };
    matrix[0] = y_scale;
    matrix[4] = uv_scale * du;
    matrix[5] = uv_scale * (db - du) / (2.0 * (1.0 - 0.114));
    matrix[6] = -uv_scale * du / (2.0 * (1.0 - 0.299));
    matrix[8] = uv_scale * dv;
    matrix[9] = -uv_scale * dv / (2.0 * (1.0 - 0.114));
    matrix[10] = uv_scale * (dr - dv) / (2.0 * (1.0 - 0.299));
    let midpoint = 128.0 / 255.0;
    matrix[12] = (if limited { -16.0 / 219.0 } else { 0.0 }) - midpoint * (matrix[4] + matrix[8]);
    matrix[13] = midpoint * (1.0 - matrix[5] - matrix[9]);
    matrix[14] = midpoint * (1.0 - matrix[6] - matrix[10]);
    matrix[15] = 1.0;
    Some(matrix)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contiguous_420f_output_has_no_rgba_sized_staging_buffer() {
        let packed = Packed::new(3840, 2160).unwrap();
        assert_eq!((packed.tex_width, packed.tex_height, packed.bytes), (960, 3240, 12_441_600));
        assert_eq!(Packed::new(1920, 1080).unwrap().bytes, 3_110_400);
        for (w, h) in [(0, 0), (u32::MAX, 2), (1922, 1080), (3840, 2161), (4, 1)] {
            assert!(Packed::new(w, h).is_none());
        }
        assert!(packed.accepts(3840, 2160, 1, 0x2000010030300, packed.bytes));
        assert!(!packed.accepts(3840, 2160, 1, 0x4100, packed.bytes));
        assert!(!packed.accepts(3840, 2160, 1, 0x200, packed.bytes));
        assert!(!packed.accepts(3840, 2160, 2, 0x100, packed.bytes));
        assert!(!packed.accepts(1920, 1080, 1, 0x100, packed.bytes));
        assert!(!packed.accepts(3840, 2160, 1, 0x100, packed.bytes - 1));
    }
    fn transform(m: &[f32; 16], x: [u8; 3]) -> [u8; 3] {
        std::array::from_fn(|r| {
            (f32::from(x[0]) * m[r] + f32::from(x[1]) * m[4 + r] + f32::from(x[2]) * m[8 + r] + 255.0 * m[12 + r])
                .round()
                .clamp(0.0, 255.0) as u8
        })
    }
    #[test]
    fn color_interpretation_comes_from_accepted_sdr_dataspace_not_buffer_layout() {
        let jfif = color_matrix(146931712).unwrap();
        for y in 0..=255u8 {
            let sample = [y, 255 - y, y.wrapping_mul(37)];
            assert_eq!(transform(&jfif, sample), sample);
        }
        for rgba in [0x102, 0x103, 0x104, 281149440, 281280512, 281083904] {
            let m = color_matrix(rgba).unwrap();
            assert_eq!(transform(&m, [16, 128, 128]), [0, 128, 128]);
            assert_eq!(transform(&m, [235, 128, 128]), [255, 128, 128]);
        }
        // BT.709 limited red, green, blue -> approximate full-range 601 equivalents.
        let m = color_matrix(0x104).unwrap();
        for (p, expected) in
            [([63, 102, 240], [76u8, 85, 255]), ([173, 42, 26], [150, 44, 21]), ([32, 240, 118], [29, 255, 107])]
        {
            let actual = transform(&m, p);
            for i in 0..3 {
                assert!(actual[i].abs_diff(expected[i]) <= 1, "{p:?}: {actual:?}");
            }
        }
        for unhandled in [0, -1, 0x22, 163971072, 298188800, 147193856] {
            assert_eq!(color_matrix(unhandled), None);
        }
    }
}
