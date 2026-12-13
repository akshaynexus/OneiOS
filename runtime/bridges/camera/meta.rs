// SPDX-License-Identifier: MIT
//! Android's camera_metadata buffer, read without libcamera_metadata (not an NDK library), and what the helper
//! derives from a camera's characteristics: which of the phone's cameras it is, the picture sizes and frame rates it
//! gives.
//!
//! Layout (AOSP system/media/camera/src/camera_metadata.c, stable since Android 5): a 48-byte header { size, version,
//! flags, entry_count, entry_capacity, entries_start, data_count, data_capacity, data_start, padding, vendor_id
//! (u64) }, then 16-byte entries { tag, count, offset-or-4-bytes, type, 3 reserved }: values of at most 4 bytes are
//! in the entry, the others at data_start + offset.
use crate::proto::{
    OcCamera, Role, OC_FACING_BACK, OC_FACING_EXTERNAL, OC_FACING_FRONT, OC_LEGACY_HEIGHT, OC_LEGACY_WIDTH,
};
use crate::proto::{OC_MAX_HEIGHT, OC_MAX_WIDTH};
use xh_core::bytes::ne;

pub const CAM_META_BYTE: u8 = 0;
pub const CAM_META_INT32: u8 = 1;
pub const CAM_META_FLOAT: u8 = 2;
pub const CAM_META_INT64: u8 = 3;
pub const CAM_META_DOUBLE: u8 = 4;
pub const CAM_META_RATIONAL: u8 = 5;

pub const CAM_TAG_AE_TARGET_FPS_RANGE: u32 = 0x10005;
pub const CAM_TAG_AE_AVAILABLE_FPS_RANGES: u32 = 0x10014;
/// ANDROID_CONTROL_ZOOM_RATIO_RANGE (characteristics, float[2]: min, max) and ANDROID_CONTROL_ZOOM_RATIO (request,
/// float).
pub const CAM_TAG_ZOOM_RATIO_RANGE: u32 = 0x1002e;
pub const CAM_TAG_ZOOM_RATIO: u32 = 0x1002f;
/// ANDROID_CONTROL_SETTINGS_OVERRIDE (request, int32: 0 OFF, 1 ZOOM; HAL 3.9, Android 14) and
/// ANDROID_CONTROL_AVAILABLE_SETTINGS_OVERRIDES (characteristics, int32[]): with ZOOM, the HAL applies a request's zoom
/// to the requests already in flight (CameraMetadataTag.aidl: SETTINGS_OVERRIDE = 65588).
pub const CAM_TAG_SETTINGS_OVERRIDE: u32 = 0x10034;
pub const CAM_TAG_AVAILABLE_SETTINGS_OVERRIDES: u32 = 0x10035;
/// SETTINGS_OVERRIDE's ZOOM.
pub const SETTINGS_OVERRIDE_ZOOM: i32 = 1;
/// CONTROL_AE_EXPOSURE_COMPENSATION (i32), CONTROL_AE_MODE (byte: [`AE_MODE_OFF`], 1 = on)
pub const CAM_TAG_AE_EXPOSURE_COMPENSATION: u32 = 0x10001;
pub const CAM_TAG_AE_MODE: u32 = 0x10003;
/// SENSOR_EXPOSURE_TIME (i64 ns), SENSOR_FRAME_DURATION (i64 ns), SENSOR_SENSITIVITY (i32, ISO)
pub const CAM_TAG_SENSOR_EXPOSURE_TIME: u32 = 0xe0000;
pub const CAM_TAG_SENSOR_FRAME_DURATION: u32 = 0xe0001;
pub const CAM_TAG_SENSOR_SENSITIVITY: u32 = 0xe0002;
/// A capture result's other values the guest's frames carry (2026-12-11, [`crate::proto::OcFrameMeta`]):
/// COLOR_CORRECTION_GAINS (float[4]: R, G even, G odd, B), CONTROL_AE_STATE, CONTROL_AF_STATE, CONTROL_AWB_STATE
/// (bytes), CONTROL_POST_RAW_SENSITIVITY_BOOST (i32, x100), LENS_APERTURE (float, f-number), LENS_FOCAL_LENGTH (float,
/// mm); the characteristic SENSOR_INFO_SENSITIVITY_RANGE (i32[2]).
pub const CAM_TAG_COLOR_CORRECTION_GAINS: u32 = 0x2;
pub const CAM_TAG_AE_STATE: u32 = 0x1001f;
pub const CAM_TAG_AF_STATE: u32 = 0x10020;
pub const CAM_TAG_AWB_STATE: u32 = 0x10022;
pub const CAM_TAG_POST_RAW_SENSITIVITY_BOOST: u32 = 0x10028;
pub const CAM_TAG_LENS_APERTURE: u32 = 0x80000;
pub const CAM_TAG_LENS_FOCAL_LENGTH: u32 = 0x80002;
/// LENS_FOCUS_DISTANCE: where the lens focuses, in diopters (1 / metres; 0: infinity), float
pub const CAM_TAG_LENS_FOCUS_DISTANCE: u32 = 0x80003;
pub const CAM_TAG_SENSITIVITY_RANGE: u32 = 0xf0001;
/// `SENSOR_INFO_ACTIVE_ARRAY_SIZE`: (left, top, width, height) of the pixels a picture comes from.
pub const CAM_TAG_ACTIVE_ARRAY_SIZE: u32 = 0xf0000;
/// `SCALER_CROP_REGION`: (left, top, width, height) of the active array a request's picture shows.
pub const CAM_TAG_CROP_REGION: u32 = 0xd0000;
/// The first vendor section: tags at or above it are the HAL's own (named only by its vendor tag list, which the helper
/// does not read).
pub const CAM_TAG_VENDOR_START: u32 = 0x8000_0000;
pub const CAM_TAG_FLASH_MODE: u32 = 0x40002;
pub const CAM_TAG_FLASH_INFO_AVAILABLE: u32 = 0x50000;
pub const CAM_TAG_FLASH_INFO_STRENGTH_MAXIMUM_LEVEL: u32 = 0x50002;
pub const CAM_TAG_FLASH_INFO_STRENGTH_DEFAULT_LEVEL: u32 = 0x50003;
pub const CAM_TAG_LENS_FACING: u32 = 0x80005;
pub const CAM_TAG_FOCAL_LENGTHS: u32 = 0x90002;
pub const CAM_TAG_CAPABILITIES: u32 = 0xc000c;
pub const CAM_TAG_STREAM_CONFIGURATIONS: u32 = 0xd000a;
/// ANDROID_SCALER_AVAILABLE_MIN_FRAME_DURATIONS (int64[4n]: format, width, height, the shortest frame time in ns).
pub const CAM_TAG_MIN_FRAME_DURATIONS: u32 = 0xd000b;
/// ANDROID_CONTROL_AVAILABLE_HIGH_SPEED_VIDEO_CONFIGURATIONS (int32[5n]: width, height, fps min, fps max, batch size
/// max): the sizes and rates of a constrained high-speed session (slow motion, 120 and 240 fps).
pub const CAM_TAG_HIGH_SPEED_VIDEO_CONFIGURATIONS: u32 = 0x10023;
pub const CAM_TAG_SENSOR_ORIENTATION: u32 = 0xe000e;
pub const CAM_TAG_PHYSICAL_SIZE: u32 = 0xf0005;
pub const CAM_TAG_PIXEL_ARRAY_SIZE: u32 = 0xf0006;
pub const CAM_TAG_BUFFER_MANAGEMENT: u32 = 0x150002;
pub const CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS: u32 = 0x1a0000;

pub const FLASH_MODE_OFF: u8 = 0;
pub const FLASH_MODE_SINGLE: u8 = 1;
pub const FLASH_MODE_TORCH: u8 = 2;
/// CONTROL_AE_MODE_OFF: the request's own SENSOR_EXPOSURE_TIME and SENSOR_SENSITIVITY
pub const AE_MODE_OFF: u8 = 0;

/// REQUEST_AVAILABLE_CAPABILITIES_LOGICAL_MULTI_CAMERA
pub const CAPABILITY_LOGICAL_MULTI_CAMERA: u8 = 11;
/// REQUEST_AVAILABLE_CAPABILITIES_CONSTRAINED_HIGH_SPEED_VIDEO
pub const CAPABILITY_CONSTRAINED_HIGH_SPEED_VIDEO: u8 = 9;
/// ANDROID_INFO_SUPPORTED_BUFFER_MANAGEMENT_VERSION_HIDL_DEVICE_3_5 (all streams HAL-managed).
/// Value 1 (SESSION_CONFIGURABLE, AIDL v2+) defers to per-stream `HalStream.enableHalBufferManager`.
pub const BUFFER_MANAGEMENT_HIDL_3_5: u8 = 0;
/// HAL_PIXEL_FORMAT_YCbCr_420_888 (AIMAGE_FORMAT_YUV_420_888)
pub const FORMAT_YUV_420_888: i32 = 0x23;

pub const CAM_MAX_SIZES: usize = 96;
pub const CAM_MAX_LIST: usize = 32;
pub const CAM_MAX_FPS: usize = 32;
/// A camera's id and parent are kept to 31 bytes, as C's `char id[32]`.
const ID_MAX: usize = 31;

const TYPE_SIZE: [u64; 6] = [1, 4, 4, 8, 8, 8];

/// Why an entry could not be had (`-EINVAL`, `-ENOENT`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetaError {
    /// The buffer is broken (or a value is not what it should be).
    Invalid,
    /// No entry of that tag.
    NotFound,
}

impl MetaError {
    pub fn errno(self) -> i32 {
        match self {
            MetaError::Invalid => libc::EINVAL,
            MetaError::NotFound => libc::ENOENT,
        }
    }
}

/// One entry: its values' bytes, how many values and their type.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub data: &'a [u8],
    pub count: u32,
    pub ty: u8,
}

impl Entry<'_> {
    fn word(&self, i: usize) -> [u8; 4] {
        self.data[i * 4..i * 4 + 4].try_into().unwrap()
    }
    pub fn i32_at(&self, i: usize) -> i32 {
        i32::from_ne_bytes(self.word(i))
    }
    pub fn f32_at(&self, i: usize) -> f32 {
        f32::from_ne_bytes(self.word(i))
    }
    pub fn i64_at(&self, i: usize) -> i64 {
        i64::from_ne_bytes(self.data[i * 8..i * 8 + 8].try_into().unwrap())
    }
    /// The entry when it is of type `ty` with at least `min` values.
    fn of(self, ty: u8, min: u32) -> Option<Self> {
        (self.ty == ty && self.count >= min).then_some(self)
    }
}

/// The entry of `tag`: (entry's offset, its values' offset, count, type).
fn locate(buffer: &[u8], tag: u32) -> Result<(usize, usize, u32, u8), MetaError> {
    let (entries_start, entries, data_start, data_count) = bounds(buffer)?;
    for i in 0..entries {
        let at = entries_start + i * 16;
        if ne::u32(buffer, at) != tag {
            continue;
        }
        let n = ne::u32(buffer, at + 4);
        let ty = buffer[at + 12];
        if ty > CAM_META_RATIONAL {
            return Err(MetaError::Invalid);
        }
        let bytes = u64::from(n) * TYPE_SIZE[ty as usize];
        let mut values = at + 8;
        if bytes > 4 {
            let offset = ne::u32(buffer, at + 8) as u64;
            if offset > data_count as u64 || bytes > data_count as u64 - offset {
                return Err(MetaError::Invalid);
            }
            values = data_start + offset as usize;
        }
        return Ok((at, values, n, ty));
    }
    Err(MetaError::NotFound)
}

fn value_bytes(count: u32, ty: u8) -> usize {
    count as usize * TYPE_SIZE[ty as usize] as usize
}

/// The entry of `tag` (`cam_meta_find`).
pub fn find(buffer: &[u8], tag: u32) -> Result<Entry<'_>, MetaError> {
    let (_, values, count, ty) = locate(buffer, tag)?;
    Ok(Entry { data: &buffer[values..values + value_bytes(count, ty)], count, ty })
}

/// The entries of `tags`, found in one pass over the buffer's entries (a capture result of 70 to 150 KB has hundreds:
/// [`find`] for each would read them all again). None for a tag without an entry, or a broken buffer.
pub fn find_many<'a, const N: usize>(buffer: &'a [u8], tags: &[u32; N]) -> [Option<Entry<'a>>; N] {
    let mut out = [None; N];
    let Ok((entries_start, entries, data_start, data_count)) = bounds(buffer) else { return out };
    for i in 0..entries {
        let at = entries_start + i * 16;
        let tag = ne::u32(buffer, at);
        let Some(k) = tags.iter().position(|&t| t == tag) else { continue };
        if out[k].is_some() {
            continue;
        }
        let (n, ty) = (ne::u32(buffer, at + 4), buffer[at + 12]);
        if ty > CAM_META_RATIONAL {
            continue;
        }
        let bytes = u64::from(n) * TYPE_SIZE[ty as usize];
        let mut values = at + 8;
        if bytes > 4 {
            let offset = u64::from(ne::u32(buffer, at + 8));
            if offset > data_count as u64 || bytes > data_count as u64 - offset {
                continue;
            }
            values = data_start + offset as usize;
        }
        out[k] = Some(Entry { data: &buffer[values..values + bytes as usize], count: n, ty });
    }
    out
}

/// How many entries of the buffer are vendor tags ([`CAM_TAG_VENDOR_START`] and up); 0 for a broken buffer.
pub fn vendor_entries(buffer: &[u8]) -> usize {
    let Ok((entries_start, entries, _, _)) = bounds(buffer) else { return 0 };
    (0..entries).filter(|i| ne::u32(buffer, entries_start + i * 16) >= CAM_TAG_VENDOR_START).count()
}

/// The buffer's vendor-tag entries ([`CAM_TAG_VENDOR_START`] and up) with their tags, in the buffer's order; none for a
/// broken buffer or a broken entry (2026-12-11: what a template or a result holds of the lens switch's sections).
pub fn vendor_entry_list(buffer: &[u8]) -> Vec<(u32, Entry<'_>)> {
    let mut out = Vec::new();
    let Ok((entries_start, entries, data_start, data_count)) = bounds(buffer) else { return out };
    for i in 0..entries {
        let at = entries_start + i * 16;
        let tag = ne::u32(buffer, at);
        let (n, ty) = (ne::u32(buffer, at + 4), buffer[at + 12]);
        if tag < CAM_TAG_VENDOR_START || ty > CAM_META_RATIONAL {
            continue;
        }
        let bytes = u64::from(n) * TYPE_SIZE[ty as usize];
        let mut values = at + 8;
        if bytes > 4 {
            let offset = u64::from(ne::u32(buffer, at + 8));
            if offset > data_count as u64 || bytes > data_count as u64 - offset {
                continue;
            }
            values = data_start + offset as usize;
        }
        out.push((tag, Entry { data: &buffer[values..values + bytes as usize], count: n, ty }));
    }
    out
}

/// The header's checked bounds: (entries' start, entries, data's start, data's bytes).
fn bounds(buffer: &[u8]) -> Result<(usize, usize, usize, usize), MetaError> {
    if buffer.len() < 48 {
        return Err(MetaError::Invalid);
    }
    let total = ne::u32(buffer, 0) as usize;
    let entries = ne::u32(buffer, 12) as usize;
    let entries_start = ne::u32(buffer, 20) as usize;
    let data_count = ne::u32(buffer, 24) as usize;
    let data_start = ne::u32(buffer, 32) as usize;
    if total > buffer.len()
        || entries_start > total
        || entries as u64 * 16 > (total - entries_start) as u64
        || data_start > total
        || data_count > total - data_start
    {
        return Err(MetaError::Invalid);
    }
    Ok((entries_start, entries, data_start, data_count))
}

/// Overwrites an int32 entry's values in place, the same count (`cam_meta_set_i32`).
pub fn set_i32(buffer: &mut [u8], tag: u32, values: &[i32]) -> Result<(), MetaError> {
    let (_, data, have, ty) = locate(buffer, tag)?;
    if ty != CAM_META_INT32 || have as usize != values.len() {
        return Err(MetaError::Invalid);
    }
    for (i, v) in values.iter().enumerate() {
        buffer[data + i * 4..data + i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
    }
    Ok(())
}

/// Overwrites a byte entry's values in place, the same count (e.g. `CAM_TAG_FLASH_MODE`).
pub fn set_u8(buffer: &mut [u8], tag: u32, values: &[u8]) -> Result<(), MetaError> {
    let (_, data, have, ty) = locate(buffer, tag)?;
    if ty != CAM_META_BYTE || have as usize != values.len() {
        return Err(MetaError::Invalid);
    }
    buffer[data..data + values.len()].copy_from_slice(values);
    Ok(())
}

/// Header flag FLAG_SORTED: the entries are in tag order (libcamera_metadata then searches them by bisection).
const FLAG_SORTED: u32 = 1;

/// Sets a float entry of one value (e.g. `CAM_TAG_ZOOM_RATIO`): [`set_one`].
pub fn set_f32(buffer: &mut Vec<u8>, tag: u32, value: f32) -> Result<(), MetaError> {
    set_one(buffer, tag, CAM_META_FLOAT, &value.to_ne_bytes())
}

/// Sets an int64 entry of one value (e.g. `CAM_TAG_SENSOR_EXPOSURE_TIME`): [`set_one`].
pub fn set_i64(buffer: &mut Vec<u8>, tag: u32, value: i64) -> Result<(), MetaError> {
    set_one(buffer, tag, CAM_META_INT64, &value.to_ne_bytes())
}

/// Sets an int32 entry of one value, added when missing (e.g. `CAM_TAG_SENSOR_SENSITIVITY`): [`set_one`].
pub fn set_i32_one(buffer: &mut Vec<u8>, tag: u32, value: i32) -> Result<(), MetaError> {
    set_one(buffer, tag, CAM_META_INT32, &value.to_ne_bytes())
}

/// Sets a byte entry of one value, added when missing (e.g. `CAM_TAG_AE_MODE`): [`set_one`].
pub fn set_u8_one(buffer: &mut Vec<u8>, tag: u32, value: u8) -> Result<(), MetaError> {
    set_one(buffer, tag, CAM_META_BYTE, &[value])
}

/// Sets an entry of one value of type `ty` (`value`: its bytes). An entry of `tag` is overwritten in place (it must be
/// one value of that type); without one, an entry is added where a sorted buffer keeps its order, its value inline (at
/// most 4 bytes) or at the end of the data part, at an offset aligned to 8 as libcamera_metadata puts it. A buffer with
/// no room for one more entry grows by one entry's 16 bytes: the data part moves up (its offsets count from
/// `data_start`, so no value moves within it) and the header's capacity, data start and size follow; one with no room
/// in its data part grows at its end by what the value needs. What `validate_camera_metadata_structure` checks still
/// holds (the entries end before the data, the data before the end).
pub fn set_one(buffer: &mut Vec<u8>, tag: u32, ty: u8, value: &[u8]) -> Result<(), MetaError> {
    set_values(buffer, tag, ty, value, 1)
}

/// [`set_one`] for an entry of `n` values (`value`: their bytes, e.g. `SCALER_CROP_REGION`'s four int32): an entry
/// of `tag` must have that type and count to be overwritten in place.
pub fn set_values(buffer: &mut Vec<u8>, tag: u32, ty: u8, value: &[u8], n: u32) -> Result<(), MetaError> {
    if ty > CAM_META_RATIONAL || n == 0 || value.len() as u64 != TYPE_SIZE[ty as usize] * u64::from(n) {
        return Err(MetaError::Invalid);
    }
    match locate(buffer, tag) {
        Ok((_, data, have, had)) => {
            if had != ty || have != n {
                return Err(MetaError::Invalid);
            }
            buffer[data..data + value.len()].copy_from_slice(value);
            return Ok(());
        }
        Err(MetaError::Invalid) => return Err(MetaError::Invalid),
        Err(MetaError::NotFound) => {}
    }
    // locate() checked the header against the buffer: size, entries and data within it.
    let total = ne::u32(buffer, 0) as usize;
    let flags = ne::u32(buffer, 8);
    let count = ne::u32(buffer, 12) as usize;
    let capacity = ne::u32(buffer, 16) as usize;
    let entries_start = ne::u32(buffer, 20) as usize;
    let data_count = ne::u32(buffer, 24) as usize;
    let data_capacity = ne::u32(buffer, 28) as usize;
    let mut data_start = ne::u32(buffer, 32) as usize;
    let mut total = total;
    if capacity < count
        || entries_start + capacity * 16 > data_start
        || total > buffer.len()
        || data_count > data_capacity
    {
        return Err(MetaError::Invalid);
    }
    let put = |buffer: &mut Vec<u8>, at: usize, v: u32| buffer[at..at + 4].copy_from_slice(&v.to_ne_bytes());
    buffer.truncate(total);
    if count == capacity {
        let room = entries_start + capacity * 16;
        buffer.splice(room..room, [0u8; 16]);
        total += 16;
        data_start += 16;
        put(buffer, 0, total as u32);
        put(buffer, 16, (capacity + 1) as u32);
        put(buffer, 32, data_start as u32);
    }
    // A value of more than 4 bytes: at the data part's end, the part grown when it has no room.
    let mut inline = [0u8; 4];
    if value.len() <= 4 {
        inline[..value.len()].copy_from_slice(value);
    } else {
        let offset = data_count.next_multiple_of(8);
        let end = offset + value.len().next_multiple_of(8);
        // the data part's room: its capacity, within the buffer
        let room = data_capacity.min(total - data_start);
        if end > room {
            let at = data_start + room;
            buffer.splice(at..at, std::iter::repeat_n(0u8, end - room));
            total += end - room;
            put(buffer, 0, total as u32);
            put(buffer, 28, data_capacity.max(end) as u32);
        }
        buffer[data_start + offset..data_start + offset + value.len()].copy_from_slice(value);
        put(buffer, 24, end as u32);
        inline = (offset as u32).to_ne_bytes();
    }
    // Where the entry goes: after every entry of a lower tag when sorted, else at the end.
    let at = if flags & FLAG_SORTED != 0 {
        (0..count).find(|&i| ne::u32(buffer, entries_start + i * 16) > tag).unwrap_or(count)
    } else {
        count
    };
    let start = entries_start + at * 16;
    buffer.copy_within(start..entries_start + count * 16, start + 16);
    let mut entry = [0u8; 16];
    entry[0..4].copy_from_slice(&tag.to_ne_bytes());
    entry[4..8].copy_from_slice(&n.to_ne_bytes());
    entry[8..12].copy_from_slice(&inline);
    entry[12] = ty;
    buffer[start..start + 16].copy_from_slice(&entry);
    put(buffer, 12, (count + 1) as u32);
    Ok(())
}

/// Maps a normalized torch brightness (`0..=1000` milli-units) to Android's discrete torch strength
/// (`0` = off, `1..=max_level` = on, rounding up from 1 so any non-zero level turns the LED on).
pub fn torch_strength_level(level_milli: u32, max_level: i32) -> i32 {
    if level_milli == 0 {
        return 0;
    }
    let max = max_level.max(1);
    let clamped = level_milli.min(1000);
    let scaled = ((u64::from(clamped) * max as u64 + 500) / 1000) as i32;
    scaled.clamp(1, max)
}

/// One constrained high-speed video configuration (`ANDROID_CONTROL_AVAILABLE_HIGH_SPEED_VIDEO_CONFIGURATIONS`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HighSpeed {
    pub width: i32,
    pub height: i32,
    pub fps_min: i32,
    pub fps_max: i32,
    /// the most requests of one batch (fps_max / 30 for a fixed range)
    pub batch: i32,
}

/// What the stream of a request will be ([`CamInfo::pick`]): a size the camera has, its frame-rate range, and for a
/// rate the ordinary session cannot give at that size, the high-speed session's batch size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pick {
    pub width: i32,
    pub height: i32,
    pub fps_lo: i32,
    pub fps_hi: i32,
    /// Some(batch): a constrained high-speed session, `batch` requests at a time
    pub high_speed: Option<i32>,
}

/// The largest picture the host gives the guest (`ONEIOS_CAMERA_FRAME`, set by xnuhost's `camera-frame=` and the phone's
/// row): `1080p` (or unset: 1920x1080, the transport's size until 2026-12-10), `4k` (3840x2160), `max` (the transport's
/// 4096x3072: 3840x2160 video and the 4:3 12 MP frames), or `WxH` (within the transport, sides of at least 16, made
/// even). Another value is the default.
pub fn frame_limit_of(value: Option<&str>) -> (u32, u32) {
    frame_limit_parse(value.unwrap_or("")).unwrap_or((OC_LEGACY_WIDTH, OC_LEGACY_HEIGHT))
}

/// [`frame_limit_of`]'s values (an empty one is 1080p); None for another (`camera-frame=` refuses it).
pub fn frame_limit_parse(value: &str) -> Option<(u32, u32)> {
    match value.trim() {
        "" | "1080p" => Some((OC_LEGACY_WIDTH, OC_LEGACY_HEIGHT)),
        "max" => Some((OC_MAX_WIDTH, OC_MAX_HEIGHT)),
        "4k" => Some((3840, 2160)),
        text => text
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .filter(|&(w, h)| (16..=OC_MAX_WIDTH).contains(&w) && (16..=OC_MAX_HEIGHT).contains(&h))
            .map(|(w, h)| (w & !1, h & !1)),
    }
}

/// [`frame_limit_of`] the environment's `ONEIOS_CAMERA_FRAME`, read once per process (xnuhost and the helper it starts
/// see the same).
pub fn frame_limit() -> (u32, u32) {
    static LIMIT: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| frame_limit_of(std::env::var("ONEIOS_CAMERA_FRAME").ok().as_deref()))
}

/// The NV12 bytes of the largest picture of [`frame_limit`]: the ring's place size, and what the guest is told
/// (`OC_CONFIG_FRAME_BYTES`).
pub fn frame_limit_bytes() -> u32 {
    let (w, h) = frame_limit();
    w * h * 3 / 2
}

/// `width` x `height` grown in one side to the shape of `shape` (the other side kept): the smallest picture of that shape
/// with the one asked inside it. A side of 0 or less: `shape` itself.
fn cover_in_shape(width: i32, height: i32, shape: (i32, i32)) -> (i32, i32) {
    let (sw, sh) = (i64::from(shape.0), i64::from(shape.1));
    let (w, h) = (i64::from(width), i64::from(height));
    if w <= 0 || h <= 0 || sw <= 0 || sh <= 0 {
        return shape;
    }
    if w * sh >= h * sw {
        (width, ((w * sh + sw - 1) / sw).min(i64::from(i32::MAX)) as i32)
    } else {
        (((h * sw + sh - 1) / sh).min(i64::from(i32::MAX)) as i32, height)
    }
}

/// Whether `w` x `h` has the shape of `width` x `height`, to 1% (a size scaled to fit a room is a pixel or two off).
fn same_shape(w: i32, h: i32, width: i32, height: i32) -> bool {
    let (a, b) = (i64::from(w) * i64::from(height), i64::from(h) * i64::from(width));
    (a - b).abs() * 100 <= a.max(b)
}

/// What the helper knows of one camera (`cam_info`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CamInfo {
    /// the camera's id for its back end
    pub id: String,
    /// "" or, for a physical camera that is not listed by itself, the logical camera it is opened through
    pub parent: String,
    pub role: Role,
    pub facing: i32,
    pub orientation: i32,
    pub logical: bool,
    pub hal_buffers: bool,
    pub flash_available: bool,
    pub flash_max_level: i32,
    pub flash_default_level: i32,
    pub focal_mm: f32,
    pub physical_w: f32,
    pub physical_h: f32,
    pub equiv35: f32,
    pub pixel_w: i32,
    pub pixel_h: i32,
    /// YUV_420_888 outputs (at most [`CAM_MAX_SIZES`])
    pub sizes: Vec<(i32, i32)>,
    /// fps ranges, (lo, hi) (at most [`CAM_MAX_FPS`])
    pub fps: Vec<(i32, i32)>,
    /// the shortest frame time of each YUV_420_888 output size, (width, height, ns) (at most [`CAM_MAX_SIZES`])
    pub durations: Vec<(i32, i32, i64)>,
    /// constrained high-speed video configurations (at most [`CAM_MAX_SIZES`]); empty unless the camera has the
    /// CONSTRAINED_HIGH_SPEED_VIDEO capability
    pub high_speed: Vec<HighSpeed>,
    /// `CONTROL_ZOOM_RATIO_RANGE` (min, max); (0, 0) when the camera has none (then no zoom ratio is put in a request)
    pub zoom_range: (f32, f32),
    /// `CONTROL_AVAILABLE_SETTINGS_OVERRIDES` has ZOOM: a request's zoom can overtake the requests in flight
    pub zoom_override: bool,
    /// `SENSOR_INFO_SENSITIVITY_RANGE`'s upper end (ISO); 0 when the camera has none
    pub sensitivity_max: i32,
    /// `SENSOR_INFO_ACTIVE_ARRAY_SIZE` (left, top, width, height); zero when the camera has none
    pub active_array: [i32; 4],
}

fn short(text: &str) -> String {
    crate::util::truncate(text, ID_MAX).to_owned()
}

/// A camera's characteristics, from wherever they come (the HAL's metadata buffer, the NDK's ACameraMetadata): the
/// entry of a tag, if there is one.
pub trait Characteristics {
    fn entry(&self, tag: u32) -> Option<Entry<'_>>;
}

impl Characteristics for [u8] {
    fn entry(&self, tag: u32) -> Option<Entry<'_>> {
        find(self, tag).ok()
    }
}

impl CamInfo {
    /// A camera of `id` (and `parent`, "" for none): only the names, the facing external.
    pub fn named(id: &str, parent: &str) -> CamInfo {
        CamInfo { id: short(id), parent: short(parent), facing: OC_FACING_EXTERNAL, ..Default::default() }
    }

    /// Physical camera IDs backing a logical multi-camera (`ANDROID_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS`:
    /// NUL-separated UTF-8 camera IDs).
    pub fn physical_ids(meta: &(impl Characteristics + ?Sized)) -> Vec<String> {
        let Some(e) = meta.entry(CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS).and_then(|e| e.of(CAM_META_BYTE, 1)) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for part in e.data.split(|&b| b == 0) {
            if part.is_empty() {
                continue;
            }
            let id = short(&String::from_utf8_lossy(part));
            if !id.is_empty() && !ids.iter().any(|existing| existing == &id) {
                ids.push(id);
            }
        }
        ids
    }

    /// The fields from a camera's characteristics (`cam_info_from_meta`, and backend_ndk.c's `fill_info`), then
    /// [`CamInfo::finish`]. The id and parent stay.
    pub fn read(&mut self, meta: &(impl Characteristics + ?Sized)) {
        self.facing = OC_FACING_EXTERNAL;
        if let Some(e) = meta.entry(CAM_TAG_LENS_FACING).and_then(|e| e.of(CAM_META_BYTE, 1)) {
            self.facing = i32::from(e.data[0]);
        }
        if let Some(e) = meta.entry(CAM_TAG_SENSOR_ORIENTATION).and_then(|e| e.of(CAM_META_INT32, 1)) {
            self.orientation = e.i32_at(0);
        }
        if let Some(e) = meta.entry(CAM_TAG_FOCAL_LENGTHS).and_then(|e| e.of(CAM_META_FLOAT, 1)) {
            self.focal_mm = e.f32_at(0);
        }
        if let Some(e) = meta.entry(CAM_TAG_PHYSICAL_SIZE).and_then(|e| e.of(CAM_META_FLOAT, 2)) {
            (self.physical_w, self.physical_h) = (e.f32_at(0), e.f32_at(1));
        }
        if let Some(e) = meta.entry(CAM_TAG_PIXEL_ARRAY_SIZE).and_then(|e| e.of(CAM_META_INT32, 2)) {
            (self.pixel_w, self.pixel_h) = (e.i32_at(0), e.i32_at(1));
        }
        if let Some(e) = meta.entry(CAM_TAG_CAPABILITIES).and_then(|e| e.of(CAM_META_BYTE, 0)) {
            if e.data.contains(&CAPABILITY_LOGICAL_MULTI_CAMERA) {
                self.logical = true;
            }
        }
        // The HAL asks for its buffers itself (requestStreamBuffers) for all streams only when this says
        // HIDL_DEVICE_3_5 (0). For SESSION_CONFIGURABLE (1, AIDL v2+), HalStream.enableHalBufferManager decides.
        self.hal_buffers = meta
            .entry(CAM_TAG_BUFFER_MANAGEMENT)
            .and_then(|e| e.of(CAM_META_BYTE, 1))
            .is_some_and(|e| e.data[0] == BUFFER_MANAGEMENT_HIDL_3_5);
        self.flash_available = meta
            .entry(CAM_TAG_FLASH_INFO_AVAILABLE)
            .and_then(|e| e.of(CAM_META_BYTE, 1))
            .is_some_and(|e| e.data[0] != 0);
        self.flash_max_level = meta
            .entry(CAM_TAG_FLASH_INFO_STRENGTH_MAXIMUM_LEVEL)
            .and_then(|e| e.of(CAM_META_INT32, 1))
            .map(|e| e.i32_at(0).max(1))
            .unwrap_or(if self.flash_available { 1 } else { 0 });
        self.flash_default_level = meta
            .entry(CAM_TAG_FLASH_INFO_STRENGTH_DEFAULT_LEVEL)
            .and_then(|e| e.of(CAM_META_INT32, 1))
            .map(|e| e.i32_at(0).clamp(1, self.flash_max_level.max(1)))
            .unwrap_or(if self.flash_available { 1 } else { 0 });
        self.sizes.clear();
        if let Some(e) = meta.entry(CAM_TAG_STREAM_CONFIGURATIONS).and_then(|e| e.of(CAM_META_INT32, 0)) {
            let n = e.count as usize;
            let mut i = 0;
            while i + 3 < n && self.sizes.len() < CAM_MAX_SIZES {
                if e.i32_at(i) == FORMAT_YUV_420_888 && e.i32_at(i + 3) == 0 {
                    self.sizes.push((e.i32_at(i + 1), e.i32_at(i + 2))); // YCbCr_420_888, output
                }
                i += 4;
            }
        }
        self.zoom_range = meta
            .entry(CAM_TAG_ZOOM_RATIO_RANGE)
            .and_then(|e| e.of(CAM_META_FLOAT, 2))
            .map(|e| (e.f32_at(0), e.f32_at(1)))
            .filter(|&(lo, hi)| lo > 0.0 && hi >= lo && hi.is_finite())
            .unwrap_or((0.0, 0.0));
        self.zoom_override = meta
            .entry(CAM_TAG_AVAILABLE_SETTINGS_OVERRIDES)
            .and_then(|e| e.of(CAM_META_INT32, 0))
            .is_some_and(|e| (0..e.count as usize).any(|i| e.i32_at(i) == SETTINGS_OVERRIDE_ZOOM));
        self.sensitivity_max = meta
            .entry(CAM_TAG_SENSITIVITY_RANGE)
            .and_then(|e| e.of(CAM_META_INT32, 2))
            .map_or(0, |e| e.i32_at(1).max(0));
        self.active_array = meta
            .entry(CAM_TAG_ACTIVE_ARRAY_SIZE)
            .and_then(|e| e.of(CAM_META_INT32, 4))
            .map(|e| [e.i32_at(0), e.i32_at(1), e.i32_at(2), e.i32_at(3)])
            .filter(|a| a[2] > 0 && a[3] > 0)
            .unwrap_or_default();
        self.fps.clear();
        if let Some(e) = meta.entry(CAM_TAG_AE_AVAILABLE_FPS_RANGES).and_then(|e| e.of(CAM_META_INT32, 0)) {
            let n = e.count as usize;
            let mut i = 0;
            while i + 1 < n && self.fps.len() < CAM_MAX_FPS {
                self.fps.push((e.i32_at(i), e.i32_at(i + 1)));
                i += 2;
            }
        }
        self.durations.clear();
        if let Some(e) = meta.entry(CAM_TAG_MIN_FRAME_DURATIONS).and_then(|e| e.of(CAM_META_INT64, 0)) {
            let n = e.count as usize;
            let mut i = 0;
            while i + 3 < n && self.durations.len() < CAM_MAX_SIZES {
                if e.i64_at(i) == i64::from(FORMAT_YUV_420_888) && e.i64_at(i + 3) > 0 {
                    self.durations.push((e.i64_at(i + 1) as i32, e.i64_at(i + 2) as i32, e.i64_at(i + 3)));
                }
                i += 4;
            }
        }
        self.high_speed.clear();
        let high_speed_capable = meta
            .entry(CAM_TAG_CAPABILITIES)
            .and_then(|e| e.of(CAM_META_BYTE, 0))
            .is_some_and(|e| e.data.contains(&CAPABILITY_CONSTRAINED_HIGH_SPEED_VIDEO));
        if let Some(e) = meta.entry(CAM_TAG_HIGH_SPEED_VIDEO_CONFIGURATIONS).and_then(|e| e.of(CAM_META_INT32, 0)) {
            let n = e.count as usize;
            let mut i = 0;
            while high_speed_capable && i + 4 < n && self.high_speed.len() < CAM_MAX_SIZES {
                let c = HighSpeed {
                    width: e.i32_at(i),
                    height: e.i32_at(i + 1),
                    fps_min: e.i32_at(i + 2),
                    fps_max: e.i32_at(i + 3),
                    batch: e.i32_at(i + 4),
                };
                if c.width > 0 && c.height > 0 && c.fps_max >= c.fps_min && c.fps_max > 0 {
                    self.high_speed.push(c);
                }
                i += 5;
            }
        }
        self.finish();
    }

    /// The 35 mm equivalent from the focal length and the sensor's size (`cam_info_finish`): the full frame's
    /// diagonal (43.27 mm) over the sensor's.
    pub fn finish(&mut self) {
        let diagonal = (self.physical_w * self.physical_w + self.physical_h * self.physical_h).sqrt();
        self.equiv35 = if self.focal_mm > 0.0 && diagonal > 0.0 { self.focal_mm * 43.27 / diagonal } else { 0.0 };
    }

    /// The S24 Ultra's rear lenses are 13, 24, 67 and 111 mm equivalent. The limits sit between them.
    fn natural_role(&self) -> Role {
        match self.facing {
            OC_FACING_FRONT => return Role::Front,
            OC_FACING_BACK => {}
            _ => return Role::Other,
        }
        match self.equiv35 {
            e if e <= 0.0 => Role::Wide, // not said: the main camera
            e if e < 18.0 => Role::Ultrawide,
            e if e < 45.0 => Role::Wide,
            e if e < 90.0 => Role::Tele3,
            _ => Role::Tele5,
        }
    }

    /// The picture size to use for a request (`cam_pick_size`) within [`frame_limit`]: see
    /// [`CamInfo::pick_size_within`].
    pub fn pick_size(&self, width: i32, height: i32) -> Option<(i32, i32)> {
        let (w, h) = frame_limit();
        self.pick_size_within(width, height, (w as i32, h as i32), 0)
    }

    /// The picture size for a request among the sizes within `limit` (and, `room` not 0, of at most `room` NV12 bytes:
    /// the guest's frame buffer): the same size if the camera has it; else, among the sizes of the same shape (to 1%),
    /// the smallest that is not smaller (the plug-in scales it down: a 4032x3024 photo from 4080x3060), unless that one
    /// has more than twice the pixels asked and a smaller one has at least two thirds of them (then that one: the ISP
    /// scales the picture to about the size asked, in hardware, instead of the plug-in scaling one 2-3 times larger on
    /// the CPU), else the largest that is smaller. A shape the camera does not have (a photo format's 1.4:1 preview) is
    /// asked in the shape of its largest size, the whole field of view, with the size asked inside it (2304x1650 is
    /// 2304x1728 of a 4:3 camera: 1920x1440 of the S25 Ultra's list; before 2026-12-10 the largest size, 4080x3060).
    pub fn pick_size_within(&self, width: i32, height: i32, limit: (i32, i32), room: u32) -> Option<(i32, i32)> {
        let area = |(w, h): (i32, i32)| i64::from(w) * i64::from(h);
        let usable = |&(w, h): &(i32, i32)| {
            w > 0
                && h > 0
                && w <= limit.0
                && h <= limit.1
                && w & 1 == 0
                && h & 1 == 0
                && (room == 0 || area((w, h)) * 3 / 2 <= i64::from(room))
        };
        let sizes: Vec<(i32, i32)> = self.sizes.iter().copied().filter(usable).collect();
        if sizes.contains(&(width, height)) {
            return Some((width, height));
        }
        // the largest by area (the first of equals, as the camera lists them)
        let largest = sizes.iter().copied().fold(None, |b: Option<(i32, i32)>, s| match b {
            Some(b) if area(b) >= area(s) => Some(b),
            _ => Some(s),
        })?;
        let (tw, th) = if width > 0 && height > 0 && sizes.iter().any(|&(w, h)| same_shape(w, h, width, height)) {
            (width, height)
        } else {
            cover_in_shape(width, height, largest)
        };
        let same = || sizes.iter().copied().filter(|&(w, h)| same_shape(w, h, tw, th));
        let above = same().filter(|&(w, h)| w >= tw && h >= th).fold(None, |b: Option<(i32, i32)>, s| match b {
            Some(b) if b.0 <= s.0 => Some(b),
            _ => Some(s),
        });
        let below = same().filter(|&(w, h)| !(w >= tw && h >= th)).fold(None, |b: Option<(i32, i32)>, s| match b {
            Some(b) if b.0 >= s.0 => Some(b),
            _ => Some(s),
        });
        let target = area((tw, th));
        match (above, below) {
            (Some(a), Some(b)) if area(a) > 2 * target && area(b) * 3 >= 2 * target => Some(b),
            (Some(a), _) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => Some(largest),
        }
    }

    /// The highest rate of an ordinary session at `w` x `h`: from the size's shortest frame time, else (a camera that
    /// lists none) the top of its fps ranges; 0 when it lists neither.
    pub fn size_max_fps(&self, w: i32, h: i32) -> i32 {
        let top = self.fps.iter().map(|r| r.1).filter(|&hi| hi > 0).max().unwrap_or(0);
        match self.durations.iter().find(|d| d.0 == w && d.1 == h) {
            Some(&(_, _, ns)) if ns > 0 => {
                let fps = ((1_000_000_000 + ns / 2) / ns) as i32;
                if top > 0 {
                    fps.min(top)
                } else {
                    fps
                }
            }
            _ => top,
        }
    }

    /// One cheaper mode for the same lens and aspect ratio if the HAL refuses
    /// the first advertised mode. Never silently switch lenses or crop the preview.
    pub(crate) fn fallback_size(&self, width: i32, height: i32) -> Option<(i32, i32)> {
        self.sizes
            .iter()
            .copied()
            .filter(|&(w, h)| {
                w > 0
                    && h > 0
                    && w < width
                    && h < height
                    && w & 1 == 0
                    && h & 1 == 0
                    && i64::from(w) * i64::from(height) == i64::from(h) * i64::from(width)
            })
            .max_by_key(|&(w, _)| w)
    }

    /// The frame-rate range for `fps` (`cam_pick_fps`): a fixed range at the rate is best; then the nearest top rate,
    /// the narrower range first. None when the camera lists none.
    pub fn pick_fps(&self, fps: i32) -> Option<(i32, i32)> {
        Self::nearest_range(self.fps.iter().copied(), fps)
    }

    fn nearest_range(ranges: impl Iterator<Item = (i32, i32)>, fps: i32) -> Option<(i32, i32)> {
        let cost = |&(lo, hi): &(i32, i32)| (hi - fps).abs() * 100 + (hi - lo);
        // The first of the cheapest, as C's strict `<`.
        ranges.reduce(|best, r| if cost(&r) < cost(&best) { r } else { best })
    }

    /// The stream for a request of `width` x `height` at `fps` (0 = 30) within [`frame_limit`] and `room` (0: none):
    /// [`CamInfo::pick_size`]'s size and the fps range nearest `fps` that this size gives in an ordinary session (its
    /// shortest frame time bounds it). A rate above that (slow motion: 120, 240) is taken from the camera's
    /// high-speed configurations when one gives it: at the size asked, else the largest of the same shape that is
    /// not larger; a fixed range (fps, fps) is preferred, as a recording asks. None when the camera has no size.
    pub fn pick(&self, width: i32, height: i32, fps: i32, room: u32) -> Option<Pick> {
        self.pick_within(width, height, fps, frame_limit(), room)
    }

    /// [`CamInfo::pick`] within `limit` instead of [`frame_limit`].
    pub fn pick_within(&self, width: i32, height: i32, fps: i32, limit: (u32, u32), room: u32) -> Option<Pick> {
        let fps = if fps <= 0 { 30 } else { fps };
        let limit = (limit.0 as i32, limit.1 as i32);
        let (w, h) = self.pick_size_within(width, height, limit, room)?;
        let size_top = self.size_max_fps(w, h);
        if size_top > 0 && fps > size_top {
            let fits = |c: &&HighSpeed| {
                c.width <= limit.0
                    && c.height <= limit.1
                    && (room == 0 || i64::from(c.width) * i64::from(c.height) * 3 / 2 <= i64::from(room))
                    && c.width <= width.max(w)
                    && c.height <= height.max(h)
                    && same_shape(c.width, c.height, width, height)
                    && c.fps_min <= fps
                    && c.fps_max >= fps
            };
            // the largest size that gives the rate; at it, the fixed range first, else the narrowest
            let size = self.high_speed.iter().filter(fits).map(|c| (c.width, c.height)).max_by_key(|&(a, b)| a * b);
            if let Some((hw, hh)) = size {
                let at_size = || self.high_speed.iter().filter(|c| c.width == hw && c.height == hh);
                let ranges = at_size().filter(|c| c.fps_min <= fps && c.fps_max >= fps).map(|c| (c.fps_min, c.fps_max));
                let (lo, hi) = ranges.min_by_key(|&(lo, hi)| (hi != fps || lo != fps, hi - lo)).unwrap_or((fps, fps));
                let batch = at_size().filter(|c| c.fps_max == hi).map(|c| c.batch).max().unwrap_or(hi / 30).max(1);
                return Some(Pick { width: hw, height: hh, fps_lo: lo, fps_hi: hi, high_speed: Some(batch) });
            }
        }
        // An ordinary session: the ranges that this size can give, nearest the rate asked.
        let want = if size_top > 0 { fps.min(size_top) } else { fps };
        let usable = self.fps.iter().copied().filter(|&(_, hi)| size_top <= 0 || hi <= size_top);
        let (lo, hi) = Self::nearest_range(usable, want).or_else(|| self.pick_fps(want)).unwrap_or((want, want));
        Some(Pick { width: w, height: h, fps_lo: lo, fps_hi: hi, high_speed: None })
    }

    /// The camera's real list, one line (the helper says it at its start for each camera): its sizes within the
    /// transport with each one's highest rate, marked `*` where above `limit` (the host's cap); its fps ranges; its high-speed
    /// configurations (size@min-max/batch).
    pub fn modes_text(&self, limit: (u32, u32)) -> String {
        let (lw, lh) = limit;
        let mut sizes: Vec<(i32, i32)> = self.sizes.clone();
        sizes.sort_by_key(|&(w, h)| std::cmp::Reverse(i64::from(w) * i64::from(h)));
        sizes.dedup();
        let sizes: Vec<String> = sizes
            .iter()
            .map(|&(w, h)| {
                let over = w > lw as i32 || h > lh as i32;
                format!("{w}x{h}@{}{}", self.size_max_fps(w, h), if over { "*" } else { "" })
            })
            .collect();
        let fps: Vec<String> = self.fps.iter().map(|(lo, hi)| format!("{lo}-{hi}")).collect();
        let high: Vec<String> = self
            .high_speed
            .iter()
            .map(|c| format!("{}x{}@{}-{}/{}", c.width, c.height, c.fps_min, c.fps_max, c.batch))
            .collect();
        format!(
            "YUV {}; fps {}; high speed {}; limit {lw}x{lh}",
            if sizes.is_empty() { "none".to_owned() } else { sizes.join(" ") },
            if fps.is_empty() { "none".to_owned() } else { fps.join(" ") },
            if high.is_empty() { "none".to_owned() } else { high.join(" ") }
        )
    }

    /// What the guest is told of the camera (`cam_info_to_wire`): its largest size within [`frame_limit`], its top
    /// rate at any size (high-speed included).
    pub fn to_wire(&self) -> OcCamera {
        self.to_wire_within(frame_limit())
    }

    /// [`CamInfo::to_wire`] within `limit`.
    pub fn to_wire_within(&self, limit: (u32, u32)) -> OcCamera {
        let (lw, lh) = limit;
        let (w, h) = self.pick_size_within(lw as i32, lh as i32, (lw as i32, lh as i32), 0).unwrap_or((0, 0));
        let top = self.fps.iter().map(|r| r.1).filter(|&hi| hi > 0).max().unwrap_or(0);
        let fast = self
            .high_speed
            .iter()
            .filter(|c| c.width <= lw as i32 && c.height <= lh as i32)
            .map(|c| c.fps_max)
            .max()
            .unwrap_or(0);
        let top = top.max(fast);
        OcCamera {
            role: self.role as u32,
            facing: self.facing as u32,
            orientation: self.orientation as u32,
            max_width: w as u32,
            max_height: h as u32,
            max_fps: if top != 0 { top as u32 } else { 30 },
            focal_um: (self.focal_mm * 1000.0 + 0.5) as u32,
            equiv35_mm: (self.equiv35 + 0.5) as u32,
        }
    }
}

/// One camera per role, the others [`Role::Other`] (`cam_assign_roles`). The first camera of each kind in the list's
/// order has the role (Android lists the main rear and front cameras first); a plain camera is preferred to a logical
/// one made of several, and both to a physical camera that is only reached through its logical camera (a physical
/// stream).
pub fn assign_roles(list: &mut [CamInfo]) {
    let mut taken = [false; Role::Other as usize + 1];
    for pass in 0..3 {
        for camera in list.iter_mut() {
            let kind = if !camera.parent.is_empty() {
                2
            } else if camera.logical {
                1
            } else {
                0
            };
            if kind != pass {
                continue;
            }
            let mut role = camera.natural_role();
            if role != Role::Other && taken[role as usize] {
                role = Role::Other;
            }
            taken[role as usize] = true;
            camera.role = role;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::proto::OC_FRAME_BYTES_LEGACY;

    /// A camera_metadata buffer of the entries added: 16 entries at most, data after them.
    pub struct Builder {
        pub buffer: Vec<u8>,
        entries: u32,
        data: u32,
    }

    impl Builder {
        pub fn new() -> Builder {
            Builder { buffer: vec![0; 2048], entries: 0, data: 0 }
        }

        pub fn add(&mut self, tag: u32, ty: u8, count: u32, values: &[u8]) -> &mut Self {
            let bytes = count as usize * TYPE_SIZE[ty as usize] as usize;
            let entry = 48 + self.entries as usize * 16;
            self.buffer[entry..entry + 4].copy_from_slice(&tag.to_ne_bytes());
            self.buffer[entry + 4..entry + 8].copy_from_slice(&count.to_ne_bytes());
            self.buffer[entry + 12] = ty;
            if bytes <= 4 {
                self.buffer[entry + 8..entry + 8 + bytes].copy_from_slice(&values[..bytes]);
            } else {
                self.buffer[entry + 8..entry + 12].copy_from_slice(&self.data.to_ne_bytes());
                let at = 48 + 16 * 16 + self.data as usize;
                self.buffer[at..at + bytes].copy_from_slice(&values[..bytes]);
                self.data += (bytes as u32 + 7) & !7;
            }
            self.entries += 1;
            self
        }

        pub fn i32s(&mut self, tag: u32, values: &[i32]) -> &mut Self {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
            self.add(tag, CAM_META_INT32, values.len() as u32, &bytes)
        }

        pub fn f32s(&mut self, tag: u32, values: &[f32]) -> &mut Self {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
            self.add(tag, CAM_META_FLOAT, values.len() as u32, &bytes)
        }

        pub fn i64s(&mut self, tag: u32, values: &[i64]) -> &mut Self {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
            self.add(tag, CAM_META_INT64, values.len() as u32, &bytes)
        }

        pub fn bytes(&mut self, tag: u32, values: &[u8]) -> &mut Self {
            self.add(tag, CAM_META_BYTE, values.len() as u32, values)
        }

        /// The header written; the buffer cut to its size.
        pub fn finish(&mut self) -> Vec<u8> {
            let total = 48 + 16 * 16 + self.data;
            let header = [total, 1, 0, self.entries, 16, 48, self.data, 1024, 48 + 16 * 16, 0, 0, 0];
            for (i, v) in header.iter().enumerate() {
                self.buffer[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
            }
            self.buffer[..total as usize].to_vec()
        }
    }

    /// The wide camera's characteristics, as the C test's.
    pub fn wide_meta() -> Vec<u8> {
        let streams = [
            0x21, 4000, 3000, 0, 0x23, 4000, 3000, 0, 0x23, 1920, 1080, 0, 0x23, 1280, 720, 0, 0x23, 1920, 1080, 1,
            0x22, 640, 480, 0, 0x23, 640, 480, 0, 0x23, 1440, 1080, 0,
        ];
        Builder::new()
            .bytes(CAM_TAG_LENS_FACING, &[1])
            .i32s(CAM_TAG_SENSOR_ORIENTATION, &[90])
            .f32s(CAM_TAG_FOCAL_LENGTHS, &[6.3])
            .f32s(CAM_TAG_PHYSICAL_SIZE, &[9.83, 7.37])
            .i32s(CAM_TAG_PIXEL_ARRAY_SIZE, &[16320, 12240])
            .bytes(CAM_TAG_CAPABILITIES, &[0, 11, 3])
            .i32s(CAM_TAG_STREAM_CONFIGURATIONS, &streams)
            .i32s(CAM_TAG_AE_AVAILABLE_FPS_RANGES, &[15, 30, 30, 30, 60, 60, 7, 24])
            .i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[15, 30])
            .bytes(CAM_TAG_BUFFER_MANAGEMENT, &[0])
            .finish()
    }

    #[test]
    fn entries() {
        let m = wide_meta();
        let e = find(&m, CAM_TAG_LENS_FACING).unwrap();
        assert!(e.count == 1 && e.ty == CAM_META_BYTE && e.data[0] == 1);
        let e = find(&m, CAM_TAG_PIXEL_ARRAY_SIZE).unwrap();
        assert!(e.count == 2 && e.i32_at(0) == 16320 && e.i32_at(1) == 12240);
        assert_eq!(find(&m, 0x12345).unwrap_err(), MetaError::NotFound);
    }

    #[test]
    fn many_entries_in_one_pass() {
        let m = Builder::new()
            .i32s(CAM_TAG_SENSITIVITY_RANGE, &[50, 3200])
            .bytes(CAM_TAG_LENS_FACING, &[1])
            .bytes(0x8000_0001, &[1])
            .f32s(0x8001_0002, &[1.0, 2.0])
            .finish();
        let [range, facing, none] = find_many(&m, &[CAM_TAG_SENSITIVITY_RANGE, CAM_TAG_LENS_FACING, 0x12345]);
        assert!(range.is_some_and(|e| e.count == 2 && e.i32_at(1) == 3200));
        assert!(facing.is_some_and(|e| e.data == [1]) && none.is_none());
        assert_eq!(vendor_entries(&m), 2);
        assert!(find_many(&[0u8; 20], &[1]).iter().all(Option::is_none) && vendor_entries(&[]) == 0);
        let mut info = CamInfo::default();
        info.read(&m[..]);
        assert_eq!(info.sensitivity_max, 3200);
        info.read(&wide_meta()[..]);
        assert_eq!(info.sensitivity_max, 0, "none in the characteristics");
    }

    #[test]
    fn info_and_choices() {
        let m = wide_meta();
        let mut info = CamInfo::default();
        info.read(&m[..]);
        assert!(info.facing == OC_FACING_BACK && info.orientation == 90 && info.logical && info.hal_buffers);
        assert_eq!(info.pixel_w, 16320);
        assert!(info.equiv35 > 21.0 && info.equiv35 < 24.0);
        assert!(info.sizes.len() == 5 && info.sizes[0].0 == 4000 && info.sizes[4].0 == 1440);
        assert!(info.fps.len() == 4 && info.fps[2].1 == 60);
        assert_eq!(info.pick_size(1280, 720), Some((1280, 720)));
        assert_eq!(info.pick_size(1600, 900), Some((1920, 1080))); // the same shape, the smallest not smaller
        assert_eq!(info.pick_size(800, 800), Some((1920, 1080))); // no such shape: the largest that fits
        assert_eq!(info.pick_size(4000, 3000), Some((1440, 1080))); // never above the host's limit (1080p unset)
        assert_eq!(info.fallback_size(1920, 1080), Some((1280, 720)));
        assert_eq!(info.fallback_size(1280, 720), None); // don't substitute a 4:3 mode
        assert_eq!(info.pick_fps(30), Some((30, 30)));
        assert_eq!(info.pick_fps(60), Some((60, 60)));
        assert_eq!(info.pick_fps(25).map(|r| r.1), Some(24));
        info.role = Role::Wide;
        let wire = info.to_wire();
        assert!(wire.role == Role::Wide as u32 && wire.max_width == 1920 && wire.max_height == 1080);
        assert!(wire.max_fps == 60 && wire.focal_um == 6300 && wire.orientation == 90);
        assert_eq!(CamInfo::default().pick_fps(30), None);
        assert_eq!(CamInfo::default().pick_size(640, 480), None);
    }

    /// An S25 Ultra-like wide camera: 4K and 12 MP 4:3 YUV outputs, 60 fps at 4K, high-speed 120 at 4K and 240 at
    /// 1080p.
    fn video_meta(high_speed_capable: bool) -> Vec<u8> {
        let streams = [
            0x23, 4080, 3060, 0, 0x23, 3840, 2160, 0, 0x23, 1920, 1080, 0, 0x23, 1280, 720, 0, 0x23, 1440, 1080, 0,
            0x23, 8160, 6120, 0,
        ];
        let ns = |fps: i64| 1_000_000_000 / fps;
        let durations = [
            0x23,
            4080,
            3060,
            ns(30),
            0x23,
            3840,
            2160,
            ns(60),
            0x23,
            1920,
            1080,
            ns(60),
            0x23,
            1280,
            720,
            ns(60),
            0x21,
            1920,
            1080,
            ns(240),
            0x23,
            8160,
            6120,
            ns(10),
        ];
        let high = [3840, 2160, 120, 120, 4, 1920, 1080, 30, 120, 4, 1920, 1080, 120, 120, 4, 1920, 1080, 240, 240, 8];
        let caps: &[u8] = if high_speed_capable { &[0, 9] } else { &[0] };
        Builder::new()
            .bytes(CAM_TAG_LENS_FACING, &[1])
            .bytes(CAM_TAG_CAPABILITIES, caps)
            .i32s(CAM_TAG_STREAM_CONFIGURATIONS, &streams)
            .i64s(CAM_TAG_MIN_FRAME_DURATIONS, &durations)
            .i32s(CAM_TAG_HIGH_SPEED_VIDEO_CONFIGURATIONS, &high)
            .i32s(CAM_TAG_AE_AVAILABLE_FPS_RANGES, &[15, 30, 24, 24, 30, 30, 60, 60])
            .finish()
    }

    #[test]
    fn frame_limits() {
        assert_eq!(frame_limit_of(None), (1920, 1080));
        assert_eq!(frame_limit_of(Some("1080p")), (1920, 1080));
        assert_eq!(frame_limit_of(Some("max")), (OC_MAX_WIDTH, OC_MAX_HEIGHT));
        assert_eq!(frame_limit_of(Some("4k")), (3840, 2160));
        assert_eq!(frame_limit_of(Some(" 4080x3060 ")), (4080, 3060));
        assert_eq!(frame_limit_of(Some("8160x6120")), (1920, 1080)); // beyond the transport: the default
        assert_eq!(frame_limit_of(Some("junk")), (1920, 1080));
    }

    /// The S25 Ultra wide camera's YUV list (zm31's `modes:` line): the hub's preview ask of a photo format (its
    /// 2304x1650 PrimaryScaler) is given at 1920x1440, the ISP's scaling; the photograph's ask at 4080x3060.
    #[test]
    fn preview_sizes_at_the_isp() {
        let info = CamInfo {
            sizes: vec![
                (4080, 3060),
                (4032, 3024),
                (4000, 3000),
                (3648, 2736),
                (4000, 2252),
                (2992, 2992),
                (3840, 2160),
                (3648, 2052),
                (2736, 2736),
                (2560, 1440),
                (1920, 1440),
                (2400, 1080),
                (1920, 1080),
                (1440, 1080),
                (1280, 720),
                (960, 720),
                (640, 480),
            ],
            ..CamInfo::default()
        };
        let max = (OC_MAX_WIDTH as i32, OC_MAX_HEIGHT as i32);
        let pick = |w, h| info.pick_size_within(w, h, max, 0).unwrap();
        assert_eq!(pick(2304, 1650), (1920, 1440)); // 2304x1728 of 4:3: 3648x2736 is 2.5 times it, 1920x1440 0.69
        assert_eq!(pick(4080, 2920), (4080, 3060)); // the photograph (the hub's full ask within the camera)
        assert_eq!(pick(4096, 2932), (4080, 3060)); // an older plug-in's ask: as before
        assert_eq!(pick(4032, 3024), (4032, 3024));
        assert_eq!(pick(1920, 1080), (1920, 1080)); // a video preview: exact, the plug-in copies it
        assert_eq!(pick(3840, 2160), (3840, 2160));
        assert_eq!(pick(2304, 1296), (2560, 1440)); // 16:9 above, not twice as large
        assert_eq!(pick(1600, 1200), (1920, 1440));
        assert_eq!(pick(3000, 2250), (3648, 2736));
        assert_eq!(pick(800, 800), (2736, 2736)); // a square: the smallest square, none smaller to take instead
        assert_eq!(cover_in_shape(2304, 1650, (4080, 3060)), (2304, 1728));
        assert_eq!(cover_in_shape(1000, 1000, (1920, 1080)), (1778, 1000));
        assert_eq!(cover_in_shape(0, 10, (4, 3)), (4, 3));
    }

    #[test]
    fn video_modes() {
        let mut info = CamInfo::default();
        info.read(&video_meta(true)[..]);
        assert_eq!(info.durations.len(), 5, "the YUV ones only");
        assert_eq!(info.high_speed.len(), 4);
        let max = (OC_MAX_WIDTH, OC_MAX_HEIGHT);
        let legacy = (OC_LEGACY_WIDTH, OC_LEGACY_HEIGHT);
        assert_eq!(info.size_max_fps(3840, 2160), 60);
        assert_eq!(info.size_max_fps(4080, 3060), 30);
        let p = |w, h, fps, limit, room| info.pick_within(w, h, fps, limit, room).unwrap();
        // 4K at 30 and 60 in an ordinary session
        assert_eq!(
            p(3840, 2160, 30, max, 0),
            Pick { width: 3840, height: 2160, fps_lo: 30, fps_hi: 30, high_speed: None }
        );
        assert_eq!(
            p(3840, 2160, 60, max, 0),
            Pick { width: 3840, height: 2160, fps_lo: 60, fps_hi: 60, high_speed: None }
        );
        assert_eq!(p(3840, 2160, 24, max, 0).fps_hi, 24);
        // the 12 MP 4:3 frame: at most its own 30
        assert_eq!(
            p(4032, 3024, 60, max, 0),
            Pick { width: 4080, height: 3060, fps_lo: 30, fps_hi: 30, high_speed: None }
        );
        // slow motion: the high-speed session, fixed range, its batch
        assert_eq!(
            p(1920, 1080, 120, max, 0),
            Pick { width: 1920, height: 1080, fps_lo: 120, fps_hi: 120, high_speed: Some(4) }
        );
        assert_eq!(
            p(1920, 1080, 240, max, 0),
            Pick { width: 1920, height: 1080, fps_lo: 240, fps_hi: 240, high_speed: Some(8) }
        );
        assert_eq!(
            p(3840, 2160, 120, max, 0),
            Pick { width: 3840, height: 2160, fps_lo: 120, fps_hi: 120, high_speed: Some(4) }
        );
        // 4K120 asked of a 1080p host: 1080p120
        assert_eq!(
            p(3840, 2160, 120, legacy, 0),
            Pick { width: 1920, height: 1080, fps_lo: 120, fps_hi: 120, high_speed: Some(4) }
        );
        // an older guest's room keeps the picture within 1920x1080's bytes
        let q = p(3840, 2160, 30, max, OC_FRAME_BYTES_LEGACY);
        assert_eq!((q.width, q.height), (1920, 1080));
        // a rate no session gives: the ordinary session's top
        assert_eq!(p(1920, 1080, 480, max, 0).high_speed, None);
        // the wire: the largest within the limit, the top rate with high speed
        let w = info.to_wire_within(max);
        assert!(w.max_width == 4080 && w.max_height == 3060 && w.max_fps == 240, "{w:?}");
        let w = info.to_wire_within(legacy);
        assert!(w.max_width == 1920 && w.max_height == 1080 && w.max_fps == 240, "{w:?}");
        let text = info.modes_text(max);
        assert!(
            text.contains("3840x2160@60") && text.contains("8160x6120@10*") && text.contains("1920x1080@240-240/8"),
            "{text}"
        );
        // without the capability, no high-speed list
        let mut plain = CamInfo::default();
        plain.read(&video_meta(false)[..]);
        assert!(plain.high_speed.is_empty());
        assert_eq!(plain.pick_within(1920, 1080, 120, max, 0).unwrap().fps_hi, 60);
    }

    #[test]
    fn buffer_management_versions() {
        let hidl35 = Builder::new().bytes(CAM_TAG_BUFFER_MANAGEMENT, &[BUFFER_MANAGEMENT_HIDL_3_5]).finish();
        let mut info = CamInfo::default();
        info.read(&hidl35[..]);
        assert!(info.hal_buffers, "HIDL_DEVICE_3_5 (0) enables HAL buffer management for all streams");

        // AIDL v2 SESSION_CONFIGURABLE (1) defers to HalStream.enableHalBufferManager from configureStreams().
        let session_cfg = Builder::new().bytes(CAM_TAG_BUFFER_MANAGEMENT, &[1]).finish();
        info.read(&session_cfg[..]);
        assert!(!info.hal_buffers, "SESSION_CONFIGURABLE (1) must not force hal_buffers without HalStream flag");

        let absent = Builder::new().bytes(CAM_TAG_LENS_FACING, &[1]).finish();
        info.read(&absent[..]);
        assert!(!info.hal_buffers);
    }

    #[test]
    fn set_in_place() {
        let mut m = wide_meta();
        assert_eq!(set_i32(&mut m, CAM_TAG_AE_TARGET_FPS_RANGE, &[30, 30]), Ok(()));
        let e = find(&m, CAM_TAG_AE_TARGET_FPS_RANGE).unwrap();
        assert!(e.i32_at(0) == 30 && e.i32_at(1) == 30);
        assert_eq!(set_i32(&mut m, CAM_TAG_AE_TARGET_FPS_RANGE, &[30]), Err(MetaError::Invalid));
        assert_eq!(set_i32(&mut m, CAM_TAG_LENS_FACING, &[30]), Err(MetaError::Invalid));
        assert_eq!(set_i32(&mut m, 0x999, &[30, 30]), Err(MetaError::NotFound));
        let mut fm = Builder::new().bytes(CAM_TAG_FLASH_MODE, &[FLASH_MODE_OFF]).finish();
        assert_eq!(set_u8(&mut fm, CAM_TAG_FLASH_MODE, &[FLASH_MODE_TORCH]), Ok(()));
        assert_eq!(find(&fm, CAM_TAG_FLASH_MODE).unwrap().data, [FLASH_MODE_TORCH]);
        assert_eq!(set_u8(&mut fm, CAM_TAG_FLASH_MODE, &[0, 1]), Err(MetaError::Invalid));
        assert_eq!(set_u8(&mut m, CAM_TAG_AE_TARGET_FPS_RANGE, &[0]), Err(MetaError::Invalid));
        assert_eq!(set_u8(&mut fm, 0x999, &[0]), Err(MetaError::NotFound));
    }

    /// The buffer of `b` packed as a HAL's template comes: no spare entry or data room, the entries sorted.
    fn packed(b: &[u8]) -> Vec<u8> {
        let count = ne::u32(b, 12) as usize;
        let data_count = ne::u32(b, 24) as usize;
        let (entries, data) = (48 + count * 16, ne::u32(b, 32) as usize);
        let mut out = vec![0u8; entries + data_count];
        out[48..entries].copy_from_slice(&b[48..entries]);
        out[entries..].copy_from_slice(&b[data..data + data_count]);
        let header = [out.len() as u32, 1, FLAG_SORTED, count as u32, count as u32, 48, data_count as u32];
        for (i, v) in header.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
        }
        out[28..32].copy_from_slice(&(data_count as u32).to_ne_bytes());
        out[32..36].copy_from_slice(&(entries as u32).to_ne_bytes());
        out
    }

    #[test]
    fn set_float() {
        // An entry there: overwritten in place.
        let mut m = Builder::new().f32s(CAM_TAG_ZOOM_RATIO, &[1.0]).finish();
        let len = m.len();
        assert_eq!(set_f32(&mut m, CAM_TAG_ZOOM_RATIO, 3.0), Ok(()));
        assert!(m.len() == len && find(&m, CAM_TAG_ZOOM_RATIO).unwrap().f32_at(0) == 3.0);
        // Room for one more entry: added, nothing else moves.
        let mut m =
            Builder::new().i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[15, 30]).bytes(CAM_TAG_FLASH_MODE, &[2]).finish();
        let len = m.len();
        assert_eq!(set_f32(&mut m, CAM_TAG_ZOOM_RATIO, 0.6), Ok(()));
        assert_eq!(m.len(), len);
        assert_eq!(find(&m, CAM_TAG_ZOOM_RATIO).map(|e| (e.count, e.ty, e.f32_at(0))), Ok((1, CAM_META_FLOAT, 0.6)));
        assert!(find(&m, CAM_TAG_AE_TARGET_FPS_RANGE).is_ok_and(|e| e.i32_at(0) == 15 && e.i32_at(1) == 30));
        assert_eq!(find(&m, CAM_TAG_FLASH_MODE).unwrap().data, [2]);
        // A template without a spare entry (as a HAL makes it), sorted: it grows by one entry, which goes in tag order;
        // the values in the data part (the fps range) stay where their offsets say.
        let mut m = packed(
            &Builder::new()
                .i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[24, 60])
                .bytes(CAM_TAG_FLASH_MODE, &[0])
                .i32s(CAM_TAG_SENSOR_ORIENTATION, &[90])
                .finish(),
        );
        let (len, data_start) = (m.len(), ne::u32(&m, 32));
        assert_eq!(set_f32(&mut m, CAM_TAG_ZOOM_RATIO, 5.0), Ok(()));
        assert_eq!(m.len(), len + 16);
        assert_eq!(ne::u32(&m, 0) as usize, m.len()); // size
        assert_eq!((ne::u32(&m, 12), ne::u32(&m, 16)), (4, 4)); // count, capacity
        assert_eq!(ne::u32(&m, 32), data_start + 16); // data_start
        let tags: Vec<u32> = (0..4).map(|i| ne::u32(&m, 48 + i * 16)).collect();
        assert_eq!(
            tags,
            [CAM_TAG_AE_TARGET_FPS_RANGE, CAM_TAG_ZOOM_RATIO, CAM_TAG_FLASH_MODE, CAM_TAG_SENSOR_ORIENTATION]
        );
        assert!(find(&m, CAM_TAG_AE_TARGET_FPS_RANGE).is_ok_and(|e| e.i32_at(0) == 24 && e.i32_at(1) == 60));
        assert_eq!(find(&m, CAM_TAG_ZOOM_RATIO).unwrap().f32_at(0), 5.0);
        assert_eq!(find(&m, CAM_TAG_FLASH_MODE).unwrap().data, [0]);
        assert_eq!(find(&m, CAM_TAG_SENSOR_ORIENTATION).unwrap().i32_at(0), 90);
        // Again: in place now, no growth; and the other setters still work on the grown buffer.
        assert_eq!(set_f32(&mut m, CAM_TAG_ZOOM_RATIO, 1.0), Ok(()));
        assert_eq!(m.len(), len + 16);
        assert_eq!(set_i32(&mut m, CAM_TAG_AE_TARGET_FPS_RANGE, &[30, 30]), Ok(()));
        assert_eq!(set_u8(&mut m, CAM_TAG_FLASH_MODE, &[FLASH_MODE_TORCH]), Ok(()));
        assert_eq!(find(&m, CAM_TAG_ZOOM_RATIO).unwrap().f32_at(0), 1.0);
        // An entry of that tag of another kind, a broken buffer: refused, the buffer unchanged.
        let mut m = Builder::new().i32s(CAM_TAG_ZOOM_RATIO, &[1]).finish();
        let before = m.clone();
        assert_eq!(set_f32(&mut m, CAM_TAG_ZOOM_RATIO, 2.0), Err(MetaError::Invalid));
        assert_eq!(m, before);
        let mut broken = vec![0u8; 20];
        assert_eq!(set_f32(&mut broken, CAM_TAG_ZOOM_RATIO, 2.0), Err(MetaError::Invalid));
    }

    #[test]
    fn set_manual_exposure() {
        // A packed, sorted template (no spare entry, no spare data): the manual exposure's four entries are added, the
        // two int64 values at the data part's end (offsets aligned to 8), the others inline; the old values stay put.
        let mut m = packed(
            &Builder::new()
                .i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[24, 60])
                .bytes(CAM_TAG_FLASH_MODE, &[0])
                .i64s(CAM_TAG_SENSOR_ORIENTATION, &[7])
                .finish(),
        );
        assert_eq!(set_u8_one(&mut m, CAM_TAG_AE_MODE, AE_MODE_OFF), Ok(()));
        assert_eq!(set_i64(&mut m, CAM_TAG_SENSOR_EXPOSURE_TIME, 2_083_333), Ok(()));
        assert_eq!(set_i64(&mut m, CAM_TAG_SENSOR_FRAME_DURATION, 33_333_333), Ok(()));
        assert_eq!(set_i32_one(&mut m, CAM_TAG_SENSOR_SENSITIVITY, 125), Ok(()));
        assert_eq!(ne::u32(&m, 0) as usize, m.len());
        assert_eq!((ne::u32(&m, 12), ne::u32(&m, 16)), (7, 7));
        let (data_count, data_capacity, data_start) = (ne::u32(&m, 24), ne::u32(&m, 28), ne::u32(&m, 32));
        assert!(data_count == 32 && data_capacity == 32 && (data_start + data_capacity) as usize == m.len());
        assert!(find(&m, CAM_TAG_AE_TARGET_FPS_RANGE).is_ok_and(|e| e.i32_at(0) == 24 && e.i32_at(1) == 60));
        assert_eq!(find(&m, CAM_TAG_SENSOR_ORIENTATION).unwrap().i64_at(0), 7);
        assert_eq!(find(&m, CAM_TAG_AE_MODE).map(|e| (e.ty, e.data[0])), Ok((CAM_META_BYTE, AE_MODE_OFF)));
        assert_eq!(find(&m, CAM_TAG_SENSOR_EXPOSURE_TIME).unwrap().i64_at(0), 2_083_333);
        assert_eq!(find(&m, CAM_TAG_SENSOR_FRAME_DURATION).unwrap().i64_at(0), 33_333_333);
        assert_eq!(find(&m, CAM_TAG_SENSOR_SENSITIVITY).unwrap().i32_at(0), 125);
        let tags: Vec<u32> = (0..7).map(|i| ne::u32(&m, 48 + i * 16)).collect();
        assert!(tags.windows(2).all(|w| w[0] < w[1]), "sorted: {tags:x?}");
        // Again: in place, no growth.
        let len = m.len();
        assert_eq!(set_i64(&mut m, CAM_TAG_SENSOR_EXPOSURE_TIME, 8_333_333), Ok(()));
        assert_eq!(set_u8_one(&mut m, CAM_TAG_AE_MODE, 1), Ok(()));
        assert!(m.len() == len && find(&m, CAM_TAG_SENSOR_EXPOSURE_TIME).unwrap().i64_at(0) == 8_333_333);
        // A value of the wrong size or type: refused.
        assert_eq!(set_one(&mut m, CAM_TAG_AE_MODE, CAM_META_INT64, &[0; 4]), Err(MetaError::Invalid));
        assert_eq!(set_i32_one(&mut m, CAM_TAG_SENSOR_EXPOSURE_TIME, 1), Err(MetaError::Invalid));
        // The test builder's buffer (a data capacity past its end): the value goes at the end of what is there.
        let mut m = Builder::new().bytes(CAM_TAG_FLASH_MODE, &[0]).finish();
        assert_eq!(set_i64(&mut m, CAM_TAG_SENSOR_EXPOSURE_TIME, 5), Ok(()));
        assert_eq!(find(&m, CAM_TAG_SENSOR_EXPOSURE_TIME).unwrap().i64_at(0), 5);
        assert_eq!(find(&m, CAM_TAG_FLASH_MODE).unwrap().data, [0]);
    }

    #[test]
    fn zoom_override_offered() {
        let mut info = CamInfo::default();
        info.read(&Builder::new().i32s(CAM_TAG_AVAILABLE_SETTINGS_OVERRIDES, &[0, 1]).finish()[..]);
        assert!(info.zoom_override);
        info.read(&Builder::new().i32s(CAM_TAG_AVAILABLE_SETTINGS_OVERRIDES, &[0]).finish()[..]);
        assert!(!info.zoom_override);
        info.read(&Builder::new().f32s(CAM_TAG_ZOOM_RATIO_RANGE, &[0.6, 100.0]).finish()[..]);
        assert!(!info.zoom_override);
    }

    #[test]
    fn zoom_range() {
        let m = Builder::new().f32s(CAM_TAG_ZOOM_RATIO_RANGE, &[0.6, 100.0]).finish();
        let mut info = CamInfo::default();
        info.read(&m[..]);
        assert_eq!(info.zoom_range, (0.6, 100.0));
        for bad in [[0.0, 10.0], [2.0, 1.0], [1.0, f32::INFINITY], [f32::NAN, 2.0]] {
            info.read(&Builder::new().f32s(CAM_TAG_ZOOM_RATIO_RANGE, &bad).finish()[..]);
            assert_eq!(info.zoom_range, (0.0, 0.0), "{bad:?}");
        }
        info.read(&Builder::new().f32s(CAM_TAG_ZOOM_RATIO_RANGE, &[1.0]).finish()[..]);
        assert_eq!(info.zoom_range, (0.0, 0.0));
    }

    #[test]
    fn flash_characteristics_and_strength() {
        let m = Builder::new()
            .bytes(CAM_TAG_FLASH_INFO_AVAILABLE, &[1])
            .i32s(CAM_TAG_FLASH_INFO_STRENGTH_MAXIMUM_LEVEL, &[5])
            .i32s(CAM_TAG_FLASH_INFO_STRENGTH_DEFAULT_LEVEL, &[3])
            .finish();
        let mut info = CamInfo::default();
        info.read(&m[..]);
        assert!(info.flash_available && info.flash_max_level == 5 && info.flash_default_level == 3);
        assert_eq!(torch_strength_level(0, 5), 0);
        assert_eq!(torch_strength_level(1, 5), 1);
        assert_eq!(torch_strength_level(200, 5), 1);
        assert_eq!(torch_strength_level(600, 5), 3);
        assert_eq!(torch_strength_level(1000, 5), 5);
        assert_eq!(torch_strength_level(2000, 5), 5);
        assert_eq!(torch_strength_level(500, 1), 1);
    }

    #[test]
    fn logical_physical_ids() {
        let m = Builder::new().bytes(CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, b"2\x005\x0052\x0058\x00").finish();
        assert_eq!(CamInfo::physical_ids(&m[..]), vec!["2", "5", "52", "58"]);
        let dup = Builder::new().bytes(CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, b"\x002\x00\x005\x002\x00").finish();
        assert_eq!(CamInfo::physical_ids(&dup[..]), vec!["2", "5"]);
        let absent = Builder::new().bytes(CAM_TAG_LENS_FACING, &[1]).finish();
        assert!(CamInfo::physical_ids(&absent[..]).is_empty());
        let wrong_ty = Builder::new().i32s(CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, &[1, 2]).finish();
        assert!(CamInfo::physical_ids(&wrong_ty[..]).is_empty());
    }

    #[test]
    fn broken_buffers() {
        // Every truncation, and offsets and counts out of range: refused, not read past.
        let m = wide_meta();
        for cut in (0..m.len()).step_by(3) {
            assert_eq!(find(&m[..cut], CAM_TAG_STREAM_CONFIGURATIONS).unwrap_err(), MetaError::Invalid, "cut {cut}");
        }
        let huge = 0x7fff_ffffu32.to_ne_bytes();
        let broken = |at: usize, bytes: &[u8]| {
            let mut b = m.clone();
            b[at..at + bytes.len()].copy_from_slice(bytes);
            b
        };
        let stream_entry = 48 + 6 * 16;
        assert_eq!(
            find(&broken(stream_entry + 8, &huge), CAM_TAG_STREAM_CONFIGURATIONS).unwrap_err(),
            MetaError::Invalid
        );
        assert_eq!(
            find(&broken(stream_entry + 4, &huge), CAM_TAG_STREAM_CONFIGURATIONS).unwrap_err(),
            MetaError::Invalid
        );
        assert_eq!(find(&broken(12, &huge), CAM_TAG_LENS_FACING).unwrap_err(), MetaError::Invalid);
        assert_eq!(find(&broken(48 + 12, &[9]), CAM_TAG_LENS_FACING).unwrap_err(), MetaError::Invalid);
    }

    fn lens(id: &str, parent: &str, facing: i32, logical: bool, focal: f32, pw: f32, ph: f32) -> CamInfo {
        let mut c = CamInfo::named(id, parent);
        (c.facing, c.logical, c.focal_mm, c.physical_w, c.physical_h) = (facing, logical, focal, pw, ph);
        c.finish();
        c
    }

    #[test]
    fn roles() {
        use Role::*;
        // The S24 Ultra's lenses, a second wide one, a logical camera listed first, an external one.
        let (b, f) = (OC_FACING_BACK, OC_FACING_FRONT);
        let cases = [
            (lens("", "", b, true, 6.3, 9.83, 7.37), Other),
            (lens("", "", b, false, 6.3, 9.83, 7.37), Wide),
            (lens("", "", f, false, 3.3, 4.5, 3.4), Front),
            (lens("", "", b, false, 2.2, 5.9, 4.4), Ultrawide),
            (lens("", "", b, false, 7.9, 4.1, 3.1), Tele3),
            (lens("", "", b, false, 18.6, 5.8, 4.35), Tele5),
            (lens("", "", b, false, 6.3, 9.83, 7.37), Other),
            (lens("", "", OC_FACING_EXTERNAL, false, 4.0, 5.0, 4.0), Other),
        ];
        let mut list: Vec<CamInfo> = cases.iter().map(|c| c.0.clone()).collect();
        assign_roles(&mut list);
        assert_eq!(list.iter().map(|c| c.role).collect::<Vec<_>>(), cases.iter().map(|c| c.1).collect::<Vec<_>>());
        // Only a logical rear camera: it is the wide one.
        let mut list = vec![CamInfo { facing: b, logical: true, ..Default::default() }];
        assign_roles(&mut list);
        assert_eq!(list[0].role, Wide);
        // The phone's list by cameraserver (2026-11-11): logical 0, front 1, ultra-wide 2, a second front 3; then
        // logical 0's physical cameras that are not listed themselves, in any order (a wide one too). The listed
        // logical camera stays the wide one; the telephotos come from its physical cameras.
        let phone = [
            (lens("0", "", b, true, 6.3, 9.83, 7.37), Wide),
            (lens("1", "", f, false, 3.3, 4.5, 3.4), Front),
            (lens("2", "", b, false, 2.2, 5.9, 4.4), Ultrawide),
            (lens("3", "", f, false, 3.3, 3.8, 2.9), Other),
            (lens("58", "0", b, false, 18.6, 5.8, 4.35), Tele5),
            (lens("5", "0", b, false, 6.3, 9.83, 7.37), Other),
            (lens("52", "0", b, false, 7.9, 4.1, 3.1), Tele3),
        ];
        let mut list: Vec<CamInfo> = phone.iter().map(|c| c.0.clone()).collect();
        assign_roles(&mut list);
        assert_eq!(list.iter().map(|c| c.role).collect::<Vec<_>>(), phone.iter().map(|c| c.1).collect::<Vec<_>>());
    }
}
