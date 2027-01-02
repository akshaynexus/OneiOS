// SPDX-License-Identifier: MIT
//! Normal-mode PRIVATE video + independent YUV preview for the direct provider route.
//! No private manufacturer tags, no constrained-high-speed or CPU mapping of PRIVATE.
//! Tuple preflight and a positive v3 query are not proof of delivered video/cadence.
use super::{
    get_begin, only_fps_session_params, put_begin, put_end, put_metadata, put_output_stream, write_request_outputs,
    HalStream, Parcel, RequestBuffer, DATASPACE_JFIF, FORMAT_YCBCR_420_888, USAGE_CPU_READ_OFTEN,
};
use crate::meta::{CamInfo, CAM_TAG_AE_TARGET_FPS_RANGE, FORMAT_IMPLEMENTATION_DEFINED, STREAM_USE_CASE_VIDEO_RECORD};

pub const PREVIEW_STREAM: i32 = 0;
// Stream 1 belongs to the existing dedicated still path.
pub const RECORD_STREAM: i32 = 2;
pub const PREVIEW_SIZE: (i32, i32) = (1920, 1080);
const GPU_SAMPLED_IMAGE: i64 = 1 << 8;
const PROTECTED_CONTENT: u64 = 1 << 14;
const CPU_READ_WRITE_MASK: u64 = 0xff;
const STREAM_USE_CASE_PREVIEW: i64 = 1;
// Diagnostic only: eight local buffers per lane, independent HAL limits, and
// the GPU import cache retains at most eight RECORD allocations. A HAL can
// negotiate a much larger upper bound, which is not an allocation mandate.
const MAX_LOCAL_BUFFERS: usize = 8;

// An empty or truncated byte array is not a device template. Use integer capacities
// from the standard camera_metadata_t header (not the size of a Rust structure).
fn valid_envelope(bytes: &[u8]) -> bool {
    if bytes.len() < 48 {
        return false;
    }
    let word = |i| u32::from_ne_bytes(bytes[i..i + 4].try_into().expect("header length checked")) as usize;
    let (size, version, entries, capacity, start, data, data_capacity, data_start) =
        (word(0), word(4), word(12), word(16), word(20), word(24), word(28), word(32));
    version != 0
        && size <= bytes.len()
        && start >= 48
        && start <= data_start
        && data_start <= size
        && entries <= capacity
        && capacity <= (data_start - start) / 16
        && data <= data_capacity
        && data_capacity <= size - data_start
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitMode {
    width: i32,
    height: i32,
    fps: i32,
}

impl SplitMode {
    pub const fn new(width: i32, height: i32, fps: i32) -> Option<Self> {
        if matches!((width, height), PREVIEW_SIZE | (3840, 2160)) && matches!(fps, 24 | 30 | 60) {
            Some(Self { width, height, fps })
        } else {
            None
        }
    }

    pub fn record_size(self) -> (i32, i32) {
        (self.width, self.height)
    }

    pub fn fps(self) -> i32 {
        self.fps
    }

    /// Live UHD30 and both 60 FPS modes produce packed NV12; normal24, FHD30 and diagnostics retain staging.
    #[cfg(any(target_os = "android", test))]
    pub(super) fn live_packed(self, live: bool) -> bool {
        live && (self.fps() == 60 || (self.fps() == 30 && self.record_size() == (3840, 2160)))
    }

    /// Both measured S26 Ultra live 60 FPS lanes negotiate the same 8/8 managed pools.
    #[cfg(any(target_os = "android", test))]
    pub(super) fn live_60(self, live: bool) -> bool {
        self.live_packed(live) && self.fps() == 60
    }

    /// Static per-parent candidate filter only. The exact mixed session must still
    /// pass a live v3 query, configure, and independent plane/cadence checks.
    pub fn advertised(self, camera: &CamInfo) -> bool {
        self.check_advertised(camera).is_ok()
    }

    fn check_advertised(self, camera: &CamInfo) -> Result<(), &'static str> {
        let modes = &camera.modes;
        let fps_tag = CAM_TAG_AE_TARGET_FPS_RANGE as i32;
        if !camera.fps.contains(&(self.fps, self.fps))
            || !modes.session_keys.contains(&fps_tag)
            || !modes.request_keys.contains(&fps_tag)
        {
            return Err("exact fixed FPS session and request not advertised");
        }
        if !modes.outputs.contains(&(FORMAT_YCBCR_420_888, PREVIEW_SIZE.0, PREVIEW_SIZE.1)) {
            return Err("independent FHD YUV preview output not advertised");
        }
        if !modes.outputs.contains(&(FORMAT_IMPLEMENTATION_DEFINED, self.width, self.height)) {
            return Err("exact PRIVATE recording geometry not advertised");
        }
        if self.fps == 24 {
            // The existing 30/60 qualification remains unchanged. For the new
            // normal 24 lane, both exact configured outputs must also have
            // unambiguous normal minimum durations compatible with 24Hz.
            let index = |size: (i32, i32)| {
                crate::proto::FIXED_VIDEO_SIZES.iter().position(|&(w, h)| (w as i32, h as i32) == size)
            };
            let valid = |ns: Option<i64>| ns.is_some_and(|n| n > 0 && n <= 1_000_000_000u64.div_ceil(24) as i64);
            if !index(PREVIEW_SIZE).is_some_and(|i| valid(modes.logical_yuv_min_ns[i]))
                || !index(self.record_size()).is_some_and(|i| valid(modes.logical_private_min_ns[i]))
            {
                return Err("24 FPS split output minimum duration not advertised");
            }
        }
        Ok(())
    }

    /// The ACTUAL opened device's unbound characteristics and a metadata envelope
    /// from that device. Third-party/vendor use cases are never synthesized.
    pub fn config(self, camera: &CamInfo, template: &[u8], counter: i32) -> Result<SplitConfig, &'static str> {
        if counter < 1 {
            return Err("invalid stream configuration counter");
        }
        self.check_advertised(camera)?;
        if !valid_envelope(template) {
            return Err("invalid camera metadata envelope");
        }
        let params = only_fps_session_params(template, self.fps).ok_or("invalid camera metadata envelope")?;
        let use_cases = if [STREAM_USE_CASE_PREVIEW, STREAM_USE_CASE_VIDEO_RECORD]
            .iter()
            .all(|usage| camera.modes.stream_use_cases.contains(usage))
        {
            [STREAM_USE_CASE_PREVIEW, STREAM_USE_CASE_VIDEO_RECORD]
        } else {
            [0, 0] // DEFAULT for both. Never mix a vendor use case and a guessed use case.
        };
        Ok(SplitConfig { mode: self, params, counter, use_cases })
    }
}

#[derive(Debug)]
pub struct SplitConfig {
    mode: SplitMode,
    params: Vec<u8>,
    counter: i32,
    use_cases: [i64; 2],
}

impl SplitConfig {
    /// The caller must use this same object for both the v3 query and configure.
    pub fn write(&self, p: &mut impl Parcel) {
        let start = put_begin(p);
        p.write_i32(2);
        put_output_stream(
            p,
            PREVIEW_STREAM,
            PREVIEW_SIZE,
            "",
            DATASPACE_JFIF,
            (FORMAT_YCBCR_420_888, USAGE_CPU_READ_OFTEN),
            self.use_cases[0],
        );
        put_output_stream(
            p,
            RECORD_STREAM,
            self.mode.record_size(),
            "",
            DATASPACE_JFIF,
            (FORMAT_IMPLEMENTATION_DEFINED, GPU_SAMPLED_IMAGE),
            self.use_cases[1],
        );
        p.write_i32(0); // NORMAL, not the distinct constrained-high-speed session
        put_metadata(p, &self.params);
        p.write_i32(self.counter);
        p.write_bool(false);
        p.write_i64(0);
        put_end(p, start);
    }

    /// Allocate with HAL-returned producer requirements plus the actual sink's usage.
    /// A zero/unknown format never silently becomes YUV, and even a YUV override on
    /// the record side is still consumed by the opaque path, not CPU-read.
    pub fn allocations(&self, reply: &SplitReply) -> Option<[Allocation; 2]> {
        let alloc = |s: HalStream, size: (i32, i32), sink: i64, record: bool| {
            // AIDL output stream: nonzero producerUsage, zero consumerUsage. maxBuffers
            // is an upper bound on simultaneously outstanding buffers, not a pool mandate.
            if s.format <= 0 || s.max_buffers <= 0 || s.consumer != 0 || s.producer == 0 {
                return None;
            }
            let usage = (s.producer | sink) as u64;
            if usage & PROTECTED_CONTENT != 0 || (record && usage & CPU_READ_WRITE_MASK != 0) {
                return None;
            }
            Some(Allocation {
                width: size.0 as u32,
                height: size.1 as u32,
                format: s.format as u32,
                usage,
                pool_len: (s.max_buffers as usize).min(MAX_LOCAL_BUFFERS),
            })
        };
        // Unlike PRIVATE, flexible YUV is not allowed to override the requested
        // format or dataspace. A mismatch would mislabel the preview's color.
        (reply.preview.format == FORMAT_YCBCR_420_888 && reply.preview_dataspace == DATASPACE_JFIF).then_some(())?;
        Some([
            alloc(reply.preview, PREVIEW_SIZE, USAGE_CPU_READ_OFTEN, false)?,
            alloc(reply.record, self.mode.record_size(), GPU_SAMPLED_IMAGE, true)?,
        ])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub usage: u64,
    pub pool_len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitReply {
    pub preview: HalStream,
    pub record: HalStream,
    pub preview_dataspace: i32,
    pub record_dataspace: i32,
}

/// V1 returns a HalStream array, V2 encloses the same array in ConfigureStreamsRet.
/// Require exactly the two requested unbound outputs, even on V1: no one-stream or
/// duplicate-ID acceptance and no borrowing absent fields from the following record.
pub fn read_reply(p: &mut impl Parcel, v2: bool) -> Option<SplitReply> {
    let wrapper_end = if v2 { Some(get_begin(p)?) } else { None };
    (p.read_i32()? == 2).then_some(())?;
    let mut rows = [None, None];
    for _ in 0..2 {
        let end = get_begin(p)?;
        (wrapper_end.is_none_or(|outer| end <= outer)).then_some(())?;
        let idx = match p.read_i32()? {
            PREVIEW_STREAM => 0,
            RECORD_STREAM => 1,
            _ => return None,
        };
        if rows[idx].is_some() {
            return None;
        }
        let mut row = HalStream {
            format: p.read_i32()?,
            producer: p.read_i64()?,
            consumer: p.read_i64()?,
            max_buffers: p.read_i32()?,
            ..Default::default()
        };
        let dataspace = p.read_i32()?;
        (p.position() < end && p.read_nullable_string()?.as_deref() == Some("")).then_some(())?;
        (p.position() < end).then_some(())?;
        p.read_bool()?; // supportOffline
        if p.position() < end {
            row.hal_buffers = p.read_bool()?;
        } else if v2 {
            return None; // per-stream buffer ownership is required for a session-configurable V2 device
        }
        (p.position() <= end && p.set_position(end)).then_some(())?;
        rows[idx] = Some((row, dataspace));
    }
    if let Some(end) = wrapper_end {
        (p.position() <= end && p.set_position(end)).then_some(())?;
    }
    let [(preview, preview_dataspace), (record, record_dataspace)] = [rows[0]?, rows[1]?];
    Some(SplitReply { preview, record, preview_dataspace, record_dataspace })
}

/// One preview and one GPU-sampled recording buffer on every split capture.
pub fn write_request(
    p: &mut impl Parcel,
    frame: u32,
    settings: &[u8],
    preview: RequestBuffer<'_>,
    record: RequestBuffer<'_>,
) {
    p.write_i32(1);
    write_request_outputs(p, frame, settings, &[(PREVIEW_STREAM, preview), (RECORD_STREAM, record)]);
    p.write_i32(0); // cachesToRemove
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend_hal::{
        get_metadata, put_handle, skip_parcelable,
        tests::{result_buffer_prefix, Fake},
        NativeHandle,
    };
    use crate::meta::{find, CameraModes, CAM_META_INT32};

    fn camera() -> CamInfo {
        let tag = CAM_TAG_AE_TARGET_FPS_RANGE as i32;
        CamInfo {
            fps: vec![(15, 60), (30, 30), (60, 60)],
            modes: CameraModes {
                outputs: vec![(0x22, 1920, 1080), (0x22, 3840, 2160), (0x23, 1920, 1080)],
                session_keys: vec![tag],
                request_keys: vec![tag],
                stream_use_cases: vec![0, 1, 3],
                ..Default::default()
            },
            ..Default::default()
        }
    }
    fn template() -> Vec<u8> {
        let mut t = vec![0; 48];
        for (o, v) in [(0, 48_u32), (4, 1), (20, 48), (32, 48)] {
            t[o..o + 4].copy_from_slice(&v.to_ne_bytes());
        }
        t[40..].copy_from_slice(&55u64.to_ne_bytes());
        super::super::patch_camera_metadata(&t, &[super::super::MetaOverride::i32_val(0x123, 77)]).unwrap()
    }
    fn mode() -> SplitMode {
        SplitMode::new(3840, 2160, 60).unwrap()
    }
    fn config() -> SplitConfig {
        mode().config(&camera(), &template(), 5).unwrap()
    }
    #[test]
    fn accepts_four_normal_modes_and_packs_live_60_without_widening_30fps() {
        let device = camera();
        let params = template();
        for (w, h, fps, packed, extra) in [
            (1920, 1080, 30, false, false),
            (1920, 1080, 60, true, true),
            (3840, 2160, 30, true, false),
            (3840, 2160, 60, true, true),
        ] {
            let mode = SplitMode::new(w, h, fps).unwrap();
            assert_eq!(mode.live_packed(true), packed);
            assert_eq!(mode.live_60(true), extra);
            assert!(!mode.live_packed(false));
            assert!(!mode.live_60(false));
            assert_eq!(mode.record_size(), (w, h));
            assert_eq!(mode.fps(), fps);
            let config = mode.config(&device, &params, 1).unwrap();
            let rate = find(&config.params, CAM_TAG_AE_TARGET_FPS_RANGE).unwrap();
            assert_eq!((rate.i32_at(0), rate.i32_at(1)), (fps, fps));
        }
        for (w, h, fps) in
            [(1920, 1080, 25), (1920, 1080, 120), (3840, 2160, 120), (1280, 720, 24), (1280, 720, 30), (2160, 3840, 60)]
        {
            assert!(SplitMode::new(w, h, fps).is_none());
        }
        for i in 0..5 {
            let mut c = camera();
            match i {
                0 => c.fps.retain(|f| f.0 != f.1),
                1 => c.modes.outputs.retain(|x| x.0 != 0x22),
                2 => c.modes.outputs.retain(|x| x.0 != 0x23),
                3 => c.modes.session_keys.clear(),
                _ => c.modes.request_keys.clear(),
            }
            assert!(!mode().advertised(&c), "case {i}");
            assert!(mode().config(&c, &template(), 1).is_err(), "case {i}");
        }
        for malformed in [vec![0; 47], vec![0; 48], vec![255; 100]] {
            assert!(mode().config(&camera(), &malformed, 1).is_err());
        }
        let mut c = camera();
        c.modes.stream_use_cases = vec![0, 1, 0x1001];
        assert_eq!(mode().config(&c, &template(), 1).unwrap().use_cases, [0, 0]);
        assert!(mode().config(&camera(), &template(), 0).is_err());
    }

    #[test]
    fn normal_24_requires_exact_parent_range_and_both_split_durations() {
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let mode = SplitMode::new(w, h, 24).unwrap();
            assert!(!mode.live_packed(true) && !mode.live_60(true));
            let mut c = camera();
            assert!(!mode.advertised(&c)); // 24 not in actual AE range
            c.fps.push((24, 24));
            c.modes.logical_yuv_min_ns[1] = Some(16_666_666);
            c.modes.logical_private_min_ns = [None, Some(16_666_666), Some(33_333_333)];
            let cfg = mode.config(&c, &template(), 1).unwrap();
            let rate = find(&cfg.params, CAM_TAG_AE_TARGET_FPS_RANGE).unwrap();
            assert_eq!((rate.i32_at(0), rate.i32_at(1)), (24, 24));
            let mut slow = c.clone();
            slow.modes.logical_yuv_min_ns[1] = Some(43_000_000);
            assert!(!mode.advertised(&slow));
            let mut unknown = c.clone();
            unknown.modes.logical_private_min_ns = [None; 3];
            assert!(!mode.advertised(&unknown));
            c.fps.retain(|&(lo, hi)| (lo, hi) != (24, 24));
            c.fps.push((15, 24));
            assert!(!mode.advertised(&c)); // variable ceiling isn't exact
        }
    }

    #[test]
    fn writes_one_exact_query_and_configure_tuple_without_an_encoder_surface_claim() {
        let c = config();
        let mut p = Fake::default();
        c.write(&mut p);
        let mut q = Fake::default();
        c.write(&mut q);
        assert_eq!(q.data, p.data);
        p.rewind();
        let outer = get_begin(&mut p).unwrap();
        assert_eq!(p.read_i32(), Some(2));
        for (id, width, height, format, usage, use_case) in [
            (PREVIEW_STREAM, 1920, 1080, 0x23, USAGE_CPU_READ_OFTEN, 1),
            (RECORD_STREAM, 3840, 2160, 0x22, GPU_SAMPLED_IMAGE, 3),
        ] {
            super::super::tests::assert_output_stream(&mut p, (id, width, height, format), usage, "", use_case);
        }
        assert_eq!(p.read_i32(), Some(0)); // NORMAL
        let m = get_metadata(&mut p).unwrap();
        let fps = find(&m, CAM_TAG_AE_TARGET_FPS_RANGE).unwrap();
        assert_eq!((fps.ty, fps.count, fps.i32_at(0), fps.i32_at(1)), (CAM_META_INT32, 2, 60, 60));
        assert!(find(&m, 0x123).is_err());
        assert_eq!(&m[40..48], &55u64.to_ne_bytes());
        assert_eq!(p.read_i32(), Some(5));
        assert_eq!(p.read_bool(), Some(false));
        assert_eq!(p.read_i64(), Some(0));
        assert_eq!(p.position(), outer);
        assert_eq!(p.at, p.data.len());
    }

    fn row(p: &mut Fake, id: i32, member: Option<&str>, send_owner: bool) {
        let r = put_begin(p);
        p.write_i32(id);
        p.write_i32(if id == PREVIEW_STREAM { FORMAT_YCBCR_420_888 } else { 0x71110099 });
        p.write_i64(1 << 17);
        p.write_i64(0);
        p.write_i32(if id == RECORD_STREAM { 48 } else { 2 });
        p.write_i32(if id == PREVIEW_STREAM { DATASPACE_JFIF } else { 0x104 });
        if let Some(member) = member {
            p.write_string(member)
        } else {
            p.write_i32(-1)
        }
        p.write_bool(false);
        if send_owner {
            p.write_bool(true);
        }
        put_end(p, r);
    }
    fn reply(v2: bool, ids: [i32; 2], member: Option<&str>, missing_owner: Option<i32>) -> Fake {
        let mut p = Fake::default();
        let outside = v2.then(|| put_begin(&mut p));
        p.write_i32(2);
        for id in ids {
            row(&mut p, id, member, missing_owner != Some(id));
        }
        if let Some(outside) = outside {
            p.write_i32(77);
            put_end(&mut p, outside);
        }
        p
    }
    #[test]
    fn session_configurable_reply_requires_explicit_ownership_on_each_stream() {
        for missing in [PREVIEW_STREAM, RECORD_STREAM] {
            for v2 in [false, true] {
                let mut p = reply(v2, [PREVIEW_STREAM, RECORD_STREAM], Some(""), Some(missing));
                assert_eq!(read_reply(p.rewind(), v2).is_some(), !v2);
            }
        }
    }
    #[test]
    fn parses_negotiated_hal_format_usage_and_dataspace_without_a_yuv_fallback() {
        let cfg = config();
        for v2 in [true, false] {
            for ids in [[0, 2], [2, 0]] {
                let mut p = reply(v2, ids, Some(""), None);
                let mut r = read_reply(p.rewind(), v2).unwrap();
                assert_eq!(p.at, p.data.len());
                assert_eq!((r.preview_dataspace, r.record_dataspace), (DATASPACE_JFIF, 0x104));
                let [a, b] = cfg.allocations(&r).unwrap();
                assert_eq!((a.width, a.height, a.format, a.usage, a.pool_len), (1920, 1080, 0x23, 0x20003, 2));
                assert_eq!((b.width, b.height, b.format, b.usage, b.pool_len), (3840, 2160, 0x71110099, 0x20100, 8));
                assert!(r.record.hal_buffers);
                r.record.format = 0;
                assert!(cfg.allocations(&r).is_none());
            }
            for ids in [[0, 0], [2, 2], [1, 0], [2, 3]] {
                assert!(read_reply(reply(v2, ids, Some(""), None).rewind(), v2).is_none());
            }
            for invalid in [Some("physical"), None] {
                assert!(read_reply(reply(v2, [2, 0], invalid, None).rewind(), v2).is_none());
            }
            let mut p = reply(v2, [2, 0], Some(""), None);
            let count_off = if v2 { 8 } else { 0 };
            p.data[count_off..count_off + 4].copy_from_slice(&1i32.to_le_bytes());
            assert!(read_reply(p.rewind(), v2).is_none());
            let mut p = reply(v2, [2, 0], Some(""), None);
            // Shorten the first child so physicalCameraId actually belongs outside it.
            let size_off = count_off + 8;
            p.data[size_off..size_off + 4].copy_from_slice(&36i32.to_le_bytes());
            assert!(read_reply(p.rewind(), v2).is_none());
        }
        let mut p = reply(true, [2, 0], Some(""), None);
        p.data[4..8].copy_from_slice(&16i32.to_le_bytes()); // parent shorter than first child
        assert!(read_reply(p.rewind(), true).is_none());
        let r = read_reply(reply(false, [0, 2], Some(""), None).rewind(), false).unwrap();
        for i in 0..7 {
            let mut bad = r;
            match i {
                0 => bad.preview.format = FORMAT_IMPLEMENTATION_DEFINED,
                1 => bad.record.producer = 0,
                2 => bad.record.producer |= 0x30,
                3 => bad.record.producer |= PROTECTED_CONTENT as i64,
                4 => bad.record.consumer = GPU_SAMPLED_IMAGE,
                5 => bad.preview.producer |= PROTECTED_CONTENT as i64,
                _ => bad.preview_dataspace = 0x104,
            }
            assert!(cfg.allocations(&bad).is_none(), "case {i}");
        }
    }
    #[test]
    fn allocation_never_exceeds_actual_per_stream_max_or_diagnostic_pool_cap() {
        let cfg = config();
        let mut r = read_reply(reply(true, [0, 2], Some(""), None).rewind(), true).unwrap();
        for (preview_max, record_max, preview_len, record_len) in
            [(1, 2, 1, 2), (7, 5, 7, 5), (8, 8, 8, 8), (44, 48, 8, 8), (i32::MAX, i32::MAX, 8, 8)]
        {
            r.preview.max_buffers = preview_max;
            r.record.max_buffers = record_max;
            let [p, rec] = cfg.allocations(&r).unwrap();
            assert_eq!((p.pool_len, rec.pool_len), (preview_len, record_len));
        }
        r.record.max_buffers = 0;
        assert!(cfg.allocations(&r).is_none());
    }

    #[test]
    fn process_capture_requests_target_distinct_outputs_and_hal_returned_fence_is_required() {
        let mut p = Fake::default();
        let input = |id| RequestBuffer::Ours { id, handle: None };
        write_request(&mut p, 7, &[10], input(13), input(16));
        p.rewind();
        assert_eq!(p.read_i32(), Some(1));
        let end = get_begin(&mut p).unwrap();
        assert_eq!(p.read_i32(), Some(7));
        assert_eq!(p.read_i64(), Some(0));
        assert_eq!(get_metadata(&mut p), Some(vec![10]));
        assert!(skip_parcelable(&mut p));
        assert_eq!([p.read_i32(), p.read_i32(), p.read_i32()], [Some(0), Some(0), Some(2)]);
        for (stream, id) in [(PREVIEW_STREAM, 13), (RECORD_STREAM, 16)] {
            let b = get_begin(&mut p).unwrap();
            assert_eq!((p.read_i32(), p.read_i64()), (Some(stream), Some(id)));
            assert!(p.set_position(b));
        }
        assert_eq!(p.read_i32(), Some(0));
        assert_eq!(p.position(), end);
        assert_eq!(p.read_i32(), Some(0));
        // Missing/truncated fence or an unexpected ints payload is never a completed buffer.
        for bad in [0, 1, 2, 3] {
            let mut p = Fake::default();
            let s = result_buffer_prefix(&mut p, RECORD_STREAM, 9, 0, None);
            match bad {
                0 => {}
                1 => p.write_i32(0),
                2 => put_handle(&mut p, Some(&NativeHandle { fds: vec![], ints: vec![0] })),
                _ => put_handle(&mut p, Some(&NativeHandle { fds: vec![-1], ints: vec![] })),
            }
            put_end(&mut p, s);
            let mut got = None;
            assert!(super::super::take_stream_buffer::<true>(p.rewind(), 10, true, &mut |r| got = Some(r)));
            let ret = got.unwrap();
            assert_eq!((ret.id, ret.stream, ret.frame), (9, RECORD_STREAM, 10));
            assert!(!ret.fence_ready && !ret.picture);
        }
    }
    #[test]
    fn explicit_non_sync_descriptors_cannot_establish_buffer_ownership() {
        use std::io::Write;
        use std::os::fd::IntoRawFd;
        // A readable, ordinary descriptor is not a sync_file. Also test a hung-up
        // descriptor and one that stays unsignalled all the way to the deadline.
        for case in 0..3 {
            let (r, mut w) = std::io::pipe().unwrap();
            if case == 0 {
                w.write_all(&[1]).unwrap();
            }
            let keep_writer = (case != 1).then_some(w);
            let mut p = Fake::default();
            let start = result_buffer_prefix(&mut p, RECORD_STREAM, 21, 0, None);
            put_handle(&mut p, Some(&NativeHandle { fds: vec![r.into_raw_fd()], ints: vec![] }));
            put_end(&mut p, start);
            let mut got = None;
            assert!(super::super::take_stream_buffer::<true>(p.rewind(), 25, true, &mut |r| got = Some(r)));
            let got = got.unwrap();
            assert!(!got.fence_ready && !got.picture);
            drop(keep_writer);
        }
    }
    /// A producer may return a buffer without a picture after shutdown. Even this
    /// callback must participate in ownership quarantine, not just capture results.
    #[test]
    fn private_result_and_unused_return_strict_entries_do_not_change_legacy_semantics() {
        use crate::backend_hal::{put_metadata, read_results, read_returned, read_returned_strict, read_split_results};
        for returned in [false, true] {
            for complete_fence in [false, true] {
                let mut p = Fake::default();
                p.write_i32(1);
                let parent = (!returned).then(|| {
                    let s = put_begin(&mut p);
                    p.write_i32(15);
                    p.write_i64(0);
                    put_metadata(&mut p, &[]);
                    p.write_i32(1);
                    s
                });
                let child = result_buffer_prefix(&mut p, RECORD_STREAM, 21, 0, None);
                if complete_fence {
                    put_handle(&mut p, None);
                }
                put_end(&mut p, child);
                if let Some(parent) = parent {
                    put_end(&mut p, parent);
                }
                for strict in [false, true] {
                    let mut got = Vec::new();
                    match (returned, strict) {
                        (false, true) => {
                            assert!(read_split_results(
                                p.rewind(),
                                &mut |_, _, _, _, _| {},
                                &mut |r| got.push(r),
                                false,
                            ));
                        }
                        (false, false) => read_results(p.rewind(), &mut |r| got.push(r)),
                        (true, true) => {
                            assert!(read_returned_strict(p.rewind(), &mut |r| got.push(r)));
                        }
                        (true, false) => read_returned(p.rewind(), &mut |r| got.push(r)),
                    }
                    assert_eq!(got.len(), 1);
                    assert_eq!(got[0].fence_ready, strict && complete_fence);
                    assert_eq!(got[0].picture, !returned && (!strict || complete_fence));
                }
            }
        }
    }
}
