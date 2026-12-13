// SPDX-License-Identifier: MIT
//! The provider-HAL back end (backend_hal.c): android.hardware.camera.provider.ICameraProvider/internal/0 (AIDL, over
//! /dev/binder) called the way cameraserver calls it, the way a GSI's framework reaches Samsung's vendor half. It does
//! not go through cameraserver, so nothing of system_server is needed: this is the route for a session (README.md,
//! "Which route").
//!
//! libbinder_ndk carries the transactions (its C API); the parcels are written by hand here to the AIDL definitions
//! of hardware/interfaces/camera/{provider,device}/aidl (android15-release, interface versions 1 to 3; a later field
//! is behind each parcelable's size and is skipped). Layout rules of the NDK AIDL back end: a parcelable is int32 1
//! (not null), int32 size (counting itself), the fields; a union is int32 1, int32 tag, the value; an array is int32
//! count, the elements; a method is transaction FIRST_CALL_TRANSACTION + its place in the interface.
//!
//! One stream: YCbCr_420_888 at the asked size into gralloc buffers of our own (AHardwareBuffer), a request per free
//! buffer, the picture read with AHardwareBuffer_lockPlanes when the HAL returns it.
//!
//! The parcels' layouts are functions over a [`Parcel`] (AParcel on Android, `tests::Fake` on a host, where they are
//! tested); the binder calls and the buffers are Android's only (`ffi`).

use crate::convert::Yuv;
use crate::core::Exposure;
use crate::meta::CAM_TAG_LENS_FOCUS_DISTANCE;
use crate::meta::{find, set_f32, set_i32_one, set_i64, set_u8, set_u8_one, CAM_META_INT32, CAM_META_INT64};
use crate::meta::{find_many, vendor_entries, Entry, CAM_META_BYTE, CAM_META_FLOAT};
use crate::meta::{set_values, CAM_TAG_CROP_REGION, CAM_TAG_SETTINGS_OVERRIDE, SETTINGS_OVERRIDE_ZOOM};
use crate::meta::{AE_MODE_OFF, CAM_TAG_SENSOR_SENSITIVITY};
use crate::meta::{CAM_TAG_AE_MODE, CAM_TAG_SENSOR_EXPOSURE_TIME, CAM_TAG_SENSOR_FRAME_DURATION};
use crate::meta::{CAM_TAG_AE_STATE, CAM_TAG_AF_STATE, CAM_TAG_AWB_STATE, CAM_TAG_COLOR_CORRECTION_GAINS};
use crate::meta::{CAM_TAG_FLASH_MODE, CAM_TAG_ZOOM_RATIO, FLASH_MODE_OFF, FLASH_MODE_TORCH};
use crate::meta::{CAM_TAG_LENS_APERTURE, CAM_TAG_LENS_FOCAL_LENGTH, CAM_TAG_POST_RAW_SENSITIVITY_BOOST};
use crate::proto::OcFrameMeta;
use crate::proto::{OC_META_AE_STATE, OC_META_AF_STATE, OC_META_APERTURE, OC_META_AWB_STATE, OC_META_BOOST};
use crate::proto::{OC_META_CCT, OC_META_EXPOSURE, OC_META_FOCAL, OC_META_FRAME_DURATION, OC_META_GAINS};
use crate::proto::{OC_META_PHYSICAL, OC_META_ZOOM};
use crate::proto::{OC_META_SENSITIVITY, OC_META_SENSITIVITY_MAX};

#[cfg(any(target_os = "android", test))]
#[derive(Clone, Copy)]
enum CallFailure {
    Transport,
    Service { exception: i32, status: i32 },
}

#[cfg(any(target_os = "android", test))]
fn preview_configuration_refused(failure: CallFailure) -> bool {
    // AIDL EX_SERVICE_SPECIFIC with camera.common.Status ILLEGAL_ARGUMENT
    // or OPERATION_NOT_SUPPORTED. Transport, permission and busy errors
    // must not be turned into a mode retry.
    matches!(failure, CallFailure::Service { exception: -8, status: 1 | 4 })
}

pub const PROVIDER: &str = "android.hardware.camera.provider.ICameraProvider";
pub const DEVICE: &str = "android.hardware.camera.device.ICameraDevice";
pub const SESSION: &str = "android.hardware.camera.device.ICameraDeviceSession";
pub const CALLBACK: &str = "android.hardware.camera.device.ICameraDeviceCallback";
/// The AIDL hash of android.hardware.camera.device version 3 (aidl_api/.../3/.hash).
pub const DEVICE_V3_HASH: &str = "ac7c7f74993871015f73daff1ea0c7f4d4f85ca7";

pub const PROVIDER_GET_ID_LIST: u32 = 2;
pub const PROVIDER_GET_DEVICE: u32 = 3;
pub const DEVICE_GET_CHARACTERISTICS: u32 = 0;
pub const DEVICE_GET_PHYSICAL_CHARACTERISTICS: u32 = 1;
pub const DEVICE_OPEN: u32 = 4;
/// `ICameraDevice::setTorchMode(boolean on)` (verified from S24U `camx.device-impl.so` vtable).
pub const DEVICE_SET_TORCH_MODE: u32 = 6;
/// `ICameraDevice::turnOnTorchWithStrengthLevel(int torchStrength)` (AIDL v1+/Android 13+).
pub const DEVICE_TURN_ON_TORCH_STRENGTH: u32 = 7;
/// `ICameraDevice::getTorchStrengthLevel() -> int`.
pub const DEVICE_GET_TORCH_STRENGTH: u32 = 8;
pub const SESSION_CLOSE: u32 = 0;
pub const SESSION_CONFIGURE_STREAMS: u32 = 1;
pub const SESSION_DEFAULT_SETTINGS: u32 = 2;
pub const SESSION_FLUSH: u32 = 3;
pub const SESSION_REQUEST_QUEUE: u32 = 4;
pub const SESSION_RESULT_QUEUE: u32 = 5;
pub const SESSION_PROCESS_REQUEST: u32 = 7;
pub const CALLBACK_NOTIFY: u32 = 0;
pub const CALLBACK_RESULT: u32 = 1;
pub const CALLBACK_REQUEST_BUFFERS: u32 = 2;
pub const CALLBACK_RETURN_BUFFERS: u32 = 3;
/// What every AIDL interface answers.
pub const METHOD_INTERFACE_VERSION: u32 = 16_777_214;
pub const METHOD_INTERFACE_HASH: u32 = 16_777_213;
pub const FIRST_CALL_TRANSACTION: u32 = 1;
pub const FORMAT_YCBCR_420_888: i32 = 0x23;
pub const DATASPACE_JFIF: i32 = 0x08c2_0000;
/// HAL_PIXEL_FORMAT_IMPLEMENTATION_DEFINED (PRIVATE): the gralloc picks the layout from the usage.
pub const FORMAT_IMPLEMENTATION_DEFINED: i32 = 0x22;
/// HAL_DATASPACE_V0_BT709 (STANDARD_BT709 | TRANSFER_SMPTE_170M | RANGE_LIMITED): a video encoder's.
pub const DATASPACE_BT709: i32 = 0x10c1_0000;
/// BufferUsage::VIDEO_ENCODER (1 << 16).
const USAGE_VIDEO_ENCODER: i64 = 1 << 16;
/// StreamConfigurationMode::CONSTRAINED_HIGH_SPEED_MODE.
pub const OPERATION_MODE_CONSTRAINED_HIGH_SPEED: i32 = 1;
pub const MAX_BUFFERS: usize = 12;
const USAGE_CPU_READ_OFTEN: i64 = 3;
/// Android BufferUsage::CAMERA_OUTPUT / GRALLOC_USAGE_HW_CAMERA_WRITE (1 << 17).
pub const USAGE_CAMERA_OUTPUT: u64 = 1 << 17;

/// Resolves the AHardwareBuffer format from HalStream.overrideFormat (0 = no override -> YCbCr_420_888).
pub fn resolve_alloc_format(hal_format: i32) -> u32 {
    if hal_format > 0 {
        hal_format as u32
    } else {
        FORMAT_YCBCR_420_888 as u32
    }
}

/// Whether the active stream uses HAL buffer management (requestStreamBuffers): either the stream's
/// HalStream.enableHalBufferManager (AIDL v2+) or camera-wide HIDL_DEVICE_3_5.
pub fn resolve_hal_buffers(hal_stream_enabled: bool, camera_hidl_3_5: bool) -> bool {
    hal_stream_enabled || camera_hidl_3_5
}

/// `ICameraDevice::setTorchMode(boolean on)` parcel payload.
pub fn write_torch_mode(p: &mut impl Parcel, on: bool) {
    p.write_bool(on);
}

/// `ICameraDevice::turnOnTorchWithStrengthLevel(int32_t torchStrength)` parcel payload.
pub fn write_torch_strength(p: &mut impl Parcel, strength: i32) {
    p.write_i32(strength.max(1));
}

/// Scales a normalized torch level (`0..=1000` milli-units) into a Linux LED class `brightness` value
/// (`0` = off, `1..=max_brightness` = on).
pub fn sysfs_torch_brightness(level_milli: u32, max_brightness: u32) -> u32 {
    if level_milli == 0 || max_brightness == 0 {
        return 0;
    }
    let clamped = level_milli.min(1000);
    let scaled = ((u64::from(clamped) * u64::from(max_brightness) + 500) / 1000) as u32;
    scaled.clamp(1, max_brightness)
}

/// Linux LED class torch nodes (Qualcomm `pm8350c-flash-led` / S24 & S25 Ultra expose `led:torch_0` .. `led:torch_3`).
pub const SYSFS_TORCH_LEDS: [&str; 5] = [
    "/sys/class/leds/led:torch_0",
    "/sys/class/leds/led:torch_1",
    "/sys/class/leds/led:torch_2",
    "/sys/class/leds/led:torch_3",
    "/sys/class/leds/torch-light0",
];
/// Linux LED class torch switch nodes (Qualcomm flash LED drivers latch the torch enable via `led:switch_*`).
pub const SYSFS_TORCH_SWITCHES: [&str; 2] = ["/sys/class/leds/led:switch_0", "/sys/class/leds/led:switch_1"];
/// Samsung camera flash sysfs fallback (`0` = off, `1` = torch on).
pub const SYSFS_SAMSUNG_REAR_FLASH: &str = "/sys/class/camera/flash/rear_flash";

fn sysfs_path(root: &str, path: &str) -> String {
    if root.is_empty() || path.starts_with(root) {
        path.to_owned()
    } else {
        format!("{root}{path}")
    }
}

fn zero_if_nonzero(path: &str) -> bool {
    let nonzero = std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse::<u32>().ok()).is_some_and(|v| v > 0);
    nonzero && std::fs::write(path, "0\n").is_ok()
}

/// Emergency sysfs torch-off sweep under `root` (pass `""` on device, temp dir in unit tests): writes `"0\n"` to
/// `active_path` (if any) and zeroes any non-zero brightness in [`SYSFS_TORCH_SWITCHES`] and
/// [`SYSFS_SAMSUNG_REAR_FLASH`], and in [`SYSFS_TORCH_LEDS`] only on a phone with no switch node. On a Qualcomm flash
/// driver the switch lights the LED and `led:torch_N/brightness` holds the torch current One UI's camera HAL set (10
/// with the torch off on an SM-S938B): zeroing it left One UI's flashlight dead until a restart (issue #121,
/// 2026-12-08). Returns `true` if at least one node was written.
pub fn force_sysfs_torch_off_at(root: &str, active_path: Option<&str>) -> bool {
    let has_switch =
        SYSFS_TORCH_SWITCHES.iter().any(|dir| std::path::Path::new(&format!("{root}{dir}/brightness")).is_file());
    let mut wrote = false;
    if let Some(p) = active_path {
        let full = sysfs_path(root, p);
        if std::fs::write(&full, "0\n").is_ok() {
            wrote = true;
        }
    }
    for dir in SYSFS_TORCH_LEDS {
        let brightness = format!("{root}{dir}/brightness");
        if !has_switch && zero_if_nonzero(&brightness) {
            wrote = true;
        }
    }
    for dir in SYSFS_TORCH_SWITCHES {
        let brightness = format!("{root}{dir}/brightness");
        if zero_if_nonzero(&brightness) {
            wrote = true;
        }
    }
    let rear_flash = format!("{root}{SYSFS_SAMSUNG_REAR_FLASH}");
    if zero_if_nonzero(&rear_flash) {
        wrote = true;
    }
    wrote
}

/// Clear the fallback node we actually enabled. A successful write to some other node, or an
/// AIDL success, cannot close this independent path. Keep the path after an error so a later
/// OFF or teardown can try again.
#[cfg(any(target_os = "android", test))]
pub(crate) fn clear_tracked_torch_at(root: &str, active_path: &mut Option<String>) -> std::io::Result<()> {
    if let Some(path) = active_path {
        std::fs::write(sysfs_path(root, path), "0\n")?;
        *active_path = None;
    }
    Ok(())
}

/// Emergency sysfs torch-off sweep on the live filesystem (used when AIDL `setTorchMode(off)` fails or on cleanup).
pub fn force_sysfs_torch_off(active_path: Option<&str>) -> bool {
    force_sysfs_torch_off_at("", active_path)
}

/// Best-effort sysfs torch fallback when AIDL/NDK torch control is unavailable. Returns the sysfs path written
/// (`Some(path)`) so callers can always restore it to `0` on turn-off or exit.
pub fn set_sysfs_torch(level_milli: u32, active_path: Option<&str>) -> Option<String> {
    if level_milli == 0 {
        let _ = force_sysfs_torch_off(active_path);
        return None;
    }
    for dir in SYSFS_TORCH_LEDS {
        let brightness = format!("{dir}/brightness");
        let max_path = format!("{dir}/max_brightness");
        let max = std::fs::read_to_string(&max_path)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&m| m > 0)
            .unwrap_or(100);
        let val = sysfs_torch_brightness(level_milli, max);
        if std::fs::write(&brightness, format!("{val}\n")).is_ok() {
            return Some(brightness);
        }
    }
    if std::fs::write(SYSFS_SAMSUNG_REAR_FLASH, "1\n").is_ok() {
        return Some(SYSFS_SAMSUNG_REAR_FLASH.to_owned());
    }
    None
}

/// The parcel operations the layouts use (libbinder_ndk's AParcel_* of backend_hal.c). Reads give None on a failed
/// read; writes are not checked (as the C's).
pub trait Parcel {
    fn position(&mut self) -> i32;
    fn set_position(&mut self, at: i32) -> bool;
    fn write_i32(&mut self, v: i32);
    fn write_i64(&mut self, v: i64);
    fn write_bool(&mut self, v: bool);
    fn write_string(&mut self, s: &str);
    fn write_bytes(&mut self, b: &[u8]);
    fn write_i32_array(&mut self, a: &[i32]);
    fn write_fd(&mut self, fd: i32);
    fn read_i32(&mut self) -> Option<i32>;
    fn read_i64(&mut self) -> Option<i64>;
    fn read_bool(&mut self) -> Option<bool>;
    /// A string of at most 256 bytes; a null string is "".
    fn read_string(&mut self) -> Option<String>;
    fn read_bytes(&mut self) -> Option<Vec<u8>>;
    /// A file descriptor (ours to close), -1 for none.
    fn read_fd(&mut self) -> Option<i32>;
}

/// A gralloc buffer's handle as the HAL gets it (a NativeHandle: its descriptors and ints).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeHandle {
    pub fds: Vec<i32>,
    pub ints: Vec<i32>,
}

/// Starts a parcelable: int32 1, then its size, written by [`put_end`].
pub fn put_begin(p: &mut impl Parcel) -> i32 {
    p.write_i32(1);
    let start = p.position();
    p.write_i32(0);
    start
}

pub fn put_end(p: &mut impl Parcel, start: i32) {
    let end = p.position();
    p.set_position(start);
    p.write_i32(end - start);
    p.set_position(end);
}

/// Enters a parcelable: where it ends; None when it is null or broken.
pub fn get_begin(p: &mut impl Parcel) -> Option<i32> {
    if p.read_i32()? == 0 {
        return None;
    }
    let start = p.position();
    let size = p.read_i32()?;
    (4..=1 << 28).contains(&size).then_some(start + size)
}

pub fn skip_parcelable(p: &mut impl Parcel) -> bool {
    get_begin(p).is_some_and(|end| p.set_position(end))
}

/// CameraMetadata { byte[] metadata }.
pub fn put_metadata(p: &mut impl Parcel, data: &[u8]) {
    let s = put_begin(p);
    p.write_bytes(data);
    put_end(p, s);
}

pub fn get_metadata(p: &mut impl Parcel) -> Option<Vec<u8>> {
    let end = get_begin(p)?;
    let bytes = p.read_bytes()?;
    p.set_position(end).then_some(bytes)
}

/// NativeHandle { ParcelFileDescriptor[] fds, int[] ints }.
pub fn put_handle(p: &mut impl Parcel, h: Option<&NativeHandle>) {
    let s = put_begin(p);
    let empty = NativeHandle::default();
    let h = h.unwrap_or(&empty);
    p.write_i32(h.fds.len() as i32);
    for &fd in &h.fds {
        p.write_fd(fd);
    }
    p.write_i32_array(&h.ints);
    put_end(p, s);
}

/// StreamBuffer { streamId, bufferId, buffer, status OK, no acquire fence, no release fence }.
pub fn put_stream_buffer(p: &mut impl Parcel, stream: i32, id: i64, h: Option<&NativeHandle>) {
    let s = put_begin(p);
    p.write_i32(stream);
    p.write_i64(id);
    put_handle(p, h);
    p.write_i32(0); // BufferStatus.OK
    put_handle(p, None); // no acquire fence
    put_handle(p, None); // no release fence
    put_end(p, s);
}

/// configureStreams' StreamConfiguration: one YCbCr_420_888 output stream of width x height that the CPU reads,
/// optionally targeting `physical_camera_id` (empty string for a standalone or logical camera stream).
pub fn write_configuration_for(p: &mut impl Parcel, width: i32, height: i32, physical_camera_id: &str) {
    write_session_configuration(p, width, height, physical_camera_id, None, None);
}

/// The still stream's id (2026-12-10, a photograph beside the preview): the second output of a session.
pub const STILL_STREAM: i32 = 1;

/// One output Stream of `id`: YCbCr_420_888 the CPU reads, or (`video`) a high-speed session's video encoder output.
fn put_stream(p: &mut impl Parcel, id: i32, width: i32, height: i32, physical_camera_id: &str, video: bool) {
    let stream = put_begin(p); //   Stream
    p.write_i32(id); //     id
    p.write_i32(0); //     streamType OUTPUT
    p.write_i32(width);
    p.write_i32(height);
    if video {
        p.write_i32(FORMAT_IMPLEMENTATION_DEFINED);
        p.write_i64(USAGE_VIDEO_ENCODER | USAGE_CPU_READ_OFTEN); //     usage: the consumer's
        p.write_i32(DATASPACE_BT709);
    } else {
        p.write_i32(FORMAT_YCBCR_420_888);
        p.write_i64(USAGE_CPU_READ_OFTEN); //     usage: the consumer's
        p.write_i32(DATASPACE_JFIF);
    }
    p.write_i32(0); //     rotation 0
    p.write_string(physical_camera_id); //     physicalCameraId
    p.write_i32(0); //     bufferSize
    p.write_i32(-1); //     groupId: none
    p.write_i32_array(&[0]); //     sensorPixelModesUsed: DEFAULT
    p.write_i64(1); //     dynamicRangeProfile STANDARD
    p.write_i64(0); //     useCase DEFAULT
    p.write_i32(-1); //     colorSpace: unspecified
    put_end(p, stream);
}

/// The same for a constrained high-speed session (slow motion) when `high_speed` holds its session parameters (a
/// camera_metadata buffer with the AE target fps range, the request settings): operationMode
/// CONSTRAINED_HIGH_SPEED_MODE and the stream as a video encoder's (IMPLEMENTATION_DEFINED with VIDEO_ENCODER usage, as
/// cameraserver requires of such a session's outputs, plus CPU reads: the gralloc then gives linear YCbCr).
/// `still` (2026-12-10, an ordinary session only): a second YCbCr_420_888 output of that size, id [`STILL_STREAM`],
/// beside the stream, as Android's own camera configures its still capture output beside the preview.
pub fn write_session_configuration(
    p: &mut impl Parcel,
    width: i32,
    height: i32,
    physical_camera_id: &str,
    high_speed: Option<&[u8]>,
    still: Option<(i32, i32)>,
) {
    write_session_configuration_with(p, width, height, physical_camera_id, high_speed, still, None)
}

/// [`write_session_configuration`] with the session parameters of an ordinary session (`params`, 2026-12-11: Samsung's
/// `shootingMode` and `cameraClient` with `camera-zoom-style=samsung-client`; None: none, as before).
pub fn write_session_configuration_with(
    p: &mut impl Parcel,
    width: i32,
    height: i32,
    physical_camera_id: &str,
    high_speed: Option<&[u8]>,
    still: Option<(i32, i32)>,
    params: Option<&[u8]>,
) {
    let still = still.filter(|_| high_speed.is_none());
    let config = put_begin(p); // StreamConfiguration
    p.write_i32(if still.is_some() { 2 } else { 1 }); //   streams
    put_stream(p, 0, width, height, physical_camera_id, high_speed.is_some());
    if let Some((w, h)) = still {
        put_stream(p, STILL_STREAM, w, h, physical_camera_id, false);
    }
    match high_speed {
        Some(params) => {
            p.write_i32(OPERATION_MODE_CONSTRAINED_HIGH_SPEED); //   operationMode
            put_metadata(p, params); //   sessionParams: the AE target fps range
        }
        None => {
            p.write_i32(0); //   operationMode NORMAL_MODE
            put_metadata(p, params.unwrap_or(&[])); //   sessionParams: none, or Samsung's session values
        }
    }
    p.write_i32(0); //   streamConfigCounter
    p.write_bool(false); //   multiResolutionInputImage
    p.write_i64(0); //   logId
    put_end(p, config);
}

/// configureStreams' StreamConfiguration: one YCbCr_420_888 output stream of width x height that the CPU reads.
pub fn write_configuration(p: &mut impl Parcel, width: i32, height: i32) {
    write_configuration_for(p, width, height, "");
}

/// The output buffer of a request: the HAL's to ask for (HAL buffer management), or one of ours (id 1..; its handle
/// the first time it goes out).
#[derive(Clone, Copy, Debug)]
pub enum RequestBuffer<'a> {
    HalAsks,
    Ours { id: i64, handle: Option<&'a NativeHandle> },
}

/// processCaptureRequest's arguments: one CaptureRequest of `frame` with its settings (empty = as the request
/// before) and one output buffer, and no caches to remove.
pub fn write_request(p: &mut impl Parcel, frame: u32, settings: &[u8], buffer: RequestBuffer<'_>) {
    write_requests(p, &[(frame, settings, buffer)]);
}

/// The same for a request that also takes a picture of the still stream ([`STILL_STREAM`], 2026-12-10): two output
/// buffers, the stream's and the still's, as Android's camera sends a still capture beside its preview.
pub fn write_still_request(
    p: &mut impl Parcel,
    frame: u32,
    settings: &[u8],
    buffer: RequestBuffer<'_>,
    still: RequestBuffer<'_>,
) {
    p.write_i32(1); // requests
    write_request_outputs(p, frame, settings, &[(0, buffer), (STILL_STREAM, still)]);
    p.write_i32(0); // cachesToRemove: none
}

/// processCaptureRequest's arguments for a batch (a constrained high-speed session takes its requests fps/30 at a
/// time): each request's frame, settings (empty = as the request before) and output buffer; no caches to remove.
pub fn write_requests(p: &mut impl Parcel, requests: &[(u32, &[u8], RequestBuffer<'_>)]) {
    p.write_i32(requests.len() as i32); // requests
    for &(frame, settings, buffer) in requests {
        write_one_request(p, frame, settings, buffer);
    }
    p.write_i32(0); // cachesToRemove: none
}

fn write_one_request(p: &mut impl Parcel, frame: u32, settings: &[u8], buffer: RequestBuffer<'_>) {
    write_request_outputs(p, frame, settings, &[(0, buffer)]);
}

fn write_request_outputs(p: &mut impl Parcel, frame: u32, settings: &[u8], outputs: &[(i32, RequestBuffer<'_>)]) {
    let s = put_begin(p); // CaptureRequest
    p.write_i32(frame as i32);
    p.write_i64(0); //   fmqSettingsSize: the settings are here
    put_metadata(p, settings);
    put_stream_buffer(p, -1, 0, None); //   inputBuffer: none
    p.write_i32(0); //   inputWidth
    p.write_i32(0); //   inputHeight
    p.write_i32(outputs.len() as i32); //   outputBuffers
    for &(stream, buffer) in outputs {
        match buffer {
            RequestBuffer::HalAsks => put_stream_buffer(p, stream, 0, None), //   the HAL asks for it (requestStreamBuffers)
            RequestBuffer::Ours { id, handle } => put_stream_buffer(p, stream, id, handle),
        }
    }
    p.write_i32(0); //   physicalCameraSettings: none
    put_end(p, s);
}

/// Reads a NativeHandle that holds a fence and waits for it (at most a second).
fn wait_fence(p: &mut impl Parcel) {
    let Some(end) = get_begin(p) else { return };
    if let Some(count) = p.read_i32() {
        for _ in 0..count.clamp(0, 4) {
            let Some(fd) = p.read_fd() else { break };
            if fd >= 0 {
                let mut wait = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                // SAFETY: a pollfd of a descriptor the parcel gave us, closed right after.
                unsafe {
                    libc::poll(&mut wait, 1, 1000);
                    libc::close(fd);
                }
            }
        }
    }
    p.set_position(end);
}

/// A buffer the HAL gave back: its id (1.. are ours), the frame, whether it holds a picture of a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Returned {
    pub id: i64,
    pub frame: u32,
    pub picture: bool,
    pub result: bool,
}

/// One StreamBuffer of a result (`with_picture`) or of returnStreamBuffers, handed to `done`. False when the parcel
/// is broken.
fn take_stream_buffer(p: &mut impl Parcel, frame: u32, with_picture: bool, done: &mut impl FnMut(Returned)) -> bool {
    let Some(end) = get_begin(p) else { return false };
    let mut id = 0;
    let mut status = 1;
    let ok = (|| {
        p.read_i32()?; // streamId
        id = p.read_i64()?;
        skip_parcelable(p).then_some(())?;
        status = p.read_i32()?;
        skip_parcelable(p).then_some(())
    })()
    .is_some();
    if ok {
        wait_fence(p);
    }
    done(Returned { id, frame, picture: ok && with_picture && status == 0, result: with_picture });
    p.set_position(end)
}

/// A message of notify(): a shutter's time, or an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notify {
    /// ShutterMsg { frameNumber, timestamp, readoutTimestamp }
    Shutter { frame: u32, time: u64 },
    /// ErrorMsg { frameNumber, errorStreamId, errorCode }: 1 device, 2 request, 3 result, 4 buffer
    Error { frame: i32, code: i32 },
}

/// notify(NotifyMsg[]): the messages, as far as the parcel can be read.
pub fn read_notify(p: &mut impl Parcel) -> Vec<Notify> {
    let mut out = Vec::new();
    let Some(count) = p.read_i32() else { return out };
    for _ in 0..count.max(0) {
        let msg = (|| {
            if p.read_i32()? == 0 {
                return None;
            }
            let tag = p.read_i32()?;
            let end = get_begin(p)?;
            let frame = p.read_i32()?;
            let msg = match tag {
                1 => Some(Notify::Shutter { frame: frame as u32, time: p.read_i64()? as u64 }),
                0 => {
                    let _stream = p.read_i32();
                    let code = p.read_i32().unwrap_or(0);
                    Some(Notify::Error { frame, code })
                }
                _ => None,
            };
            Some((msg, end))
        })();
        let Some((msg, end)) = msg else { break };
        out.extend(msg);
        if !p.set_position(end) {
            break;
        }
    }
    out
}

/// processCaptureResult(CaptureResult[]): each result's output buffers, handed to `done` in order. With `want_meta`
/// (2026-12-10, the AE's values for an exposure bias), each result's frame, its `fmqResultSize` and its inline metadata
/// (empty: none inline) go to `meta` before its buffers; else the metadata is skipped unread.
pub fn read_results(
    p: &mut impl Parcel,
    want_meta: bool,
    meta: &mut impl FnMut(u32, i64, &[u8]),
    done: &mut impl FnMut(Returned),
) {
    let Some(count) = p.read_i32() else { return };
    for _ in 0..count.max(0) {
        let Some(end) = get_begin(p) else { return };
        // CaptureResult { frameNumber, fmqResultSize, result, outputBuffers, ... }
        let head = (|| {
            let frame = p.read_i32()?;
            let fmq = p.read_i64()?;
            if want_meta {
                let inline = get_metadata(p)?;
                meta(frame as u32, fmq, &inline);
            } else {
                skip_parcelable(p).then_some(())?;
            }
            Some((frame, p.read_i32()?))
        })();
        let Some((frame, buffers)) = head else { return };
        for _ in 0..buffers.max(0) {
            if !take_stream_buffer(p, frame as u32, true, done) {
                return;
            }
        }
        if !p.set_position(end) {
            return;
        }
    }
}

/// returnStreamBuffers(StreamBuffer[]): unused buffers coming back.
pub fn read_returned(p: &mut impl Parcel, done: &mut impl FnMut(Returned)) {
    if let Some(count) = p.read_i32() {
        for _ in 0..count.max(0) {
            if !take_stream_buffer(p, 0, false, done) {
                break;
            }
        }
    }
}

/// requestStreamBuffers(BufferRequest[]): (stream, buffers wanted), at most 4.
pub fn read_buffer_requests(p: &mut impl Parcel) -> Vec<(i32, i32)> {
    let count = p.read_i32().filter(|c| (0..=4).contains(c)).unwrap_or(0);
    let mut out = Vec::new();
    for _ in 0..count {
        let req = (|| {
            let end = get_begin(p)?;
            let r = (p.read_i32()?, p.read_i32()?);
            p.set_position(end).then_some(r)
        })();
        match req {
            Some(r) => out.push(r),
            None => break,
        }
    }
    out
}

/// One of our buffers as the HAL holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BufferState {
    /// with the HAL (in a request, or given to it)
    pub held: bool,
    /// its handle went out once: from then on the HAL knows it by its id
    pub sent: bool,
    /// the stream it belongs to: 0, or [`STILL_STREAM`]
    pub stream: i32,
}

/// requestStreamBuffers' answer (after the status header): BufferRequestStatus and StreamBufferRet[]. Every free
/// buffer of ours of the stream asked for may go out (marked held and sent); `handle(i)` is buffer i's handle. A stream
/// none of ours belongs to is STREAM_DISCONNECTED.
pub fn write_buffer_replies<'a>(
    out: &mut impl Parcel,
    requests: &[(i32, i32)],
    running: bool,
    buffers: &mut [BufferState],
    handle: impl Fn(usize) -> Option<&'a NativeHandle>,
) {
    let status_at = out.position();
    out.write_i32(0); // BufferRequestStatus, set below
    out.write_i32(requests.len() as i32);
    let mut all = true;
    for &(stream, wanted) in requests {
        let ret = put_begin(out); // StreamBufferRet { streamId, val }
        out.write_i32(stream);
        out.write_i32(1); // StreamBuffersVal: not null
        let have = buffers.iter().filter(|b| !b.held && b.stream == stream).count() as i32;
        let known = buffers.iter().any(|b| b.stream == stream);
        if !running || !known || have < wanted {
            out.write_i32(0); // tag error
            out.write_i32(if !running || !known { 3 } else { 1 }); // STREAM_DISCONNECTED : NO_BUFFER_AVAILABLE
            all = false;
        } else {
            out.write_i32(1); // tag buffers
            out.write_i32(wanted);
            let mut given = 0;
            for (i, b) in buffers.iter_mut().enumerate() {
                if given >= wanted {
                    break;
                }
                if b.held || b.stream != stream {
                    continue;
                }
                put_stream_buffer(out, stream, i as i64 + 1, if b.sent { None } else { handle(i) });
                (b.held, b.sent) = (true, true);
                given += 1;
            }
        }
        put_end(out, ret);
    }
    let end = out.position();
    out.set_position(status_at);
    out.write_i32(if all { 0 } else { 1 }); // OK : FAILED_PARTIAL
    out.set_position(end);
}

/// What configureStreams answered of the stream (HalStream).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HalStream {
    pub format: i32,
    pub producer: i64,
    pub consumer: i64,
    pub max_buffers: i32,
    pub hal_buffers: bool,
}

/// configureStreams' answer: HalStream[] { id, overrideFormat, producerUsage, consumerUsage, maxBuffers,
/// overrideDataSpace, physicalCameraId, supportOffline, enableHalBufferManager (version 2 on: read when the
/// parcelable has it) }. None when it is not one stream or cannot be read.
pub fn read_hal_stream(p: &mut impl Parcel) -> Option<HalStream> {
    match read_hal_streams(p)?.as_slice() {
        [(_, s)] => Some(*s),
        _ => None,
    }
}

/// The same for a session of several streams (2026-12-10, the still stream): each stream's id and answer, at most 4.
/// None when the answer cannot be read.
pub fn read_hal_streams(p: &mut impl Parcel) -> Option<Vec<(i32, HalStream)>> {
    let count = p.read_i32()?;
    if !(1..=4).contains(&count) {
        return None;
    }
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(read_one_hal_stream(p)?);
    }
    Some(out)
}

fn read_one_hal_stream(p: &mut impl Parcel) -> Option<(i32, HalStream)> {
    let end = get_begin(p)?;
    let id = p.read_i32()?;
    let mut s =
        HalStream { format: p.read_i32()?, producer: p.read_i64()?, consumer: p.read_i64()?, ..Default::default() };
    s.max_buffers = p.read_i32()?;
    let rest = (|| {
        p.read_i32()?; // overrideDataSpace
        p.read_string()?; // physicalCameraId
        p.read_bool()?; // supportOffline
        if p.position() < end {
            s.hal_buffers = p.read_bool().unwrap_or(false);
        }
        Some(())
    })();
    let _ = rest;
    p.set_position(end).then_some((id, s))
}

/// A camera's id from its provider name: "device@1.1/internal/0" -> "0" (what follows the last slash).
pub fn camera_id(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Standard AIDL `ICameraProvider` instance suffixes tried in order when VINTF does not list others.
/// `internal/0` stays first so Samsung / Qualcomm phones take the exact same first lookup.
pub const DEFAULT_PROVIDER_INSTANCES: [&str; 4] = ["internal/0", "legacy/0", "default", "external/0"];

fn push_unique_service(out: &mut Vec<String>, svc: String) {
    if !svc.is_empty() && !out.iter().any(|existing| existing == &svc) {
        out.push(svc);
    }
}

fn normalize_provider_service(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let prefix = format!("{PROVIDER}/");
    if trimmed.starts_with(&prefix) {
        trimmed.to_owned()
    } else if let Some(rest) = trimmed.strip_prefix("ICameraProvider/") {
        format!("{PROVIDER}/{rest}")
    } else {
        format!("{PROVIDER}/{trimmed}")
    }
}

/// Parses AIDL `android.hardware.camera.provider.ICameraProvider/*` instance names from one VINTF XML string.
fn parse_vintf_camera_providers(xml: &str) -> Vec<String> {
    let mut clean = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        clean.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        match after.find("-->") {
            Some(end) => rest = &after[end + 3..],
            None => break,
        }
    }
    clean.push_str(rest);

    let mut found = Vec::new();
    let mut slice = clean.as_str();
    while let Some(pos) = slice.find("<hal") {
        let after_name = &slice[pos + 4..];
        let Some(first) = after_name.as_bytes().first().copied() else { break };
        if !first.is_ascii_whitespace() && first != b'>' {
            slice = after_name;
            continue;
        }
        let Some(gt) = after_name.find('>') else { break };
        let attrs = &after_name[..gt];
        let body_start = &after_name[gt + 1..];
        let Some(end) = body_start.find("</hal>") else { break };
        let body = &body_start[..end];
        slice = &body_start[end + 6..];

        let is_aidl = attrs.contains("format=\"aidl\"") || attrs.contains("format='aidl'");
        if !is_aidl || !body.contains("android.hardware.camera.provider") {
            continue;
        }
        // <fqname>ICameraProvider/internal/0</fqname>
        let mut fq = body;
        while let Some(s) = fq.find("<fqname>") {
            let after = &fq[s + 8..];
            let Some(e) = after.find("</fqname>") else { break };
            let text = after[..e].trim();
            if text.starts_with("ICameraProvider/") || text.starts_with(&format!("{PROVIDER}/")) {
                push_unique_service(&mut found, normalize_provider_service(text));
            }
            fq = &after[e + 9..];
        }
        // <interface><name>ICameraProvider</name><instance>legacy/0</instance></interface>
        let mut iface = body;
        while let Some(s) = iface.find("<interface") {
            let Some(igt) = iface[s..].find('>') else { break };
            let after = &iface[s + igt + 1..];
            let Some(e) = after.find("</interface>") else { break };
            let block = &after[..e];
            iface = &after[e + 12..];
            if !block.contains("ICameraProvider") {
                continue;
            }
            let mut inst = block;
            while let Some(is) = inst.find("<instance>") {
                let iafter = &inst[is + 10..];
                let Some(ie) = iafter.find("</instance>") else { break };
                let name = iafter[..ie].trim();
                if !name.is_empty() {
                    push_unique_service(&mut found, normalize_provider_service(name));
                }
                inst = &iafter[ie + 11..];
            }
        }
    }
    found
}

/// Discovers candidate AIDL `ICameraProvider` service names for Project Treble devices:
/// 1. Explicit `env_override` (`ONEIOS_CAMERA_PROVIDER`), if set;
/// 2. `internal/0` first if declared in VINTF (or as first default), preserving S24 Ultra behavior;
/// 3. Remaining AIDL `ICameraProvider/*` instances declared in `/vendor/etc/vintf` and `/odm/etc/vintf` under `root`;
/// 4. Standard Treble fallbacks (`legacy/0`, `default`, `external/0`).
pub fn discover_provider_instances(root: &str, env_override: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(over) = env_override.filter(|s| !s.trim().is_empty()) {
        push_unique_service(&mut out, normalize_provider_service(over));
    }

    let mut vintf_found = Vec::new();
    let mut read_one = |path: &std::path::Path| {
        if let Ok(bytes) = xh_core::fs::read_bytes(path, 512 * 1024) {
            let text = String::from_utf8_lossy(&bytes);
            for svc in parse_vintf_camera_providers(&text) {
                push_unique_service(&mut vintf_found, svc);
            }
        }
    };
    for base in ["/vendor/etc/vintf", "/odm/etc/vintf"] {
        read_one(&std::path::PathBuf::from(format!("{root}{base}/manifest.xml")));
        let frag_dir = std::path::PathBuf::from(format!("{root}{base}/manifest"));
        if let Ok(entries) = std::fs::read_dir(&frag_dir) {
            let mut paths: Vec<std::path::PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xml")))
                .collect();
            paths.sort();
            for p in paths.into_iter().take(128) {
                read_one(&p);
            }
        }
    }

    // Prefer internal/0 first whenever VINTF declares it, or as the first default when VINTF is absent.
    let internal0 = format!("{PROVIDER}/internal/0");
    if vintf_found.iter().any(|s| s == &internal0) {
        push_unique_service(&mut out, internal0.clone());
    }
    for svc in vintf_found {
        push_unique_service(&mut out, svc);
    }
    for suffix in DEFAULT_PROVIDER_INSTANCES {
        push_unique_service(&mut out, format!("{PROVIDER}/{suffix}"));
    }
    out
}

// ---- the HAL's vendor tags ----------------------------------------------------------------------------------------
/// ICameraProvider.getVendorTags (AIDL method 1).
pub const PROVIDER_GET_VENDOR_TAGS: u32 = 1;

/// One vendor tag of the provider: its section, id, name and CameraMetadataType (0 BYTE, 1 INT32, 2 FLOAT, 3 INT64,
/// 4 DOUBLE, 5 RATIONAL; -1 when the parcel had none), and the size its parcelable declared (a lasting
/// tool: zm125 read no name and no known type for any of the 1339).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VendorTag {
    pub section: String,
    pub id: u32,
    pub name: String,
    pub ty: i32,
    pub bytes: i32,
}

/// getVendorTags' answer after its status: VendorTagSection[] { String sectionName; VendorTag[] tags }, VendorTag {
/// int tagId; String tagName; CameraMetadataType tagType }. What can be read (a broken element ends it). The id is an
/// int32: read as an int64 (up to post9) it took the name's length as its high half, the name then failed on its first
/// two UTF-16 characters as a length, and the type word was the next two (zm127: 0x812d0010 zoomRatio gave 7143535,
/// 0x006d006f "om", in a parcelable of 36 bytes: size, id, length, 9 characters and a nul, type).
pub fn read_vendor_tags(p: &mut impl Parcel) -> Vec<VendorTag> {
    let mut out = Vec::new();
    let Some(sections) = p.read_i32().filter(|n| (0..=4096).contains(n)) else { return out };
    for _ in 0..sections {
        let Some(end) = get_begin(p) else { break };
        let Some(section) = p.read_string() else { break };
        let count = p.read_i32().unwrap_or(0).clamp(0, 1 << 16);
        for _ in 0..count {
            let Some(tag_end) = get_begin(p) else { break };
            let bytes = tag_end - p.position() + 4;
            if let (Some(id), Some(name)) = (p.read_i32(), p.read_string()) {
                let ty = p.read_i32().unwrap_or(-1);
                out.push(VendorTag { section: section.clone(), id: id as u32, name, ty, bytes });
            }
            if !p.set_position(tag_end) {
                return out;
            }
        }
        if !p.set_position(end) {
            break;
        }
    }
    out
}

/// The words a vendor tag that may steer the logical camera's lens switch has in its section or name (2026-12-11:
/// zm111-zm115's ultra-wide came 587-650 ms after the zoom, the telephotos 204-301 ms; a setting of the HAL's own that
/// keeps a lens ready or switches sooner is looked for here).
const LENS_TAG_WORDS: [&str; 10] =
    ["zoom", "multi", "lens", "switch", "physical", "standby", "warm", "seamless", "transition", "dualcam"];

/// A CameraMetadataType's letter in the lines: b(yte) i(nt32) f(loat) l(ong, int64) d(ouble) r(ational), ? unknown.
fn type_letter(ty: i32) -> char {
    match ty {
        0 => 'b',
        1 => 'i',
        2 => 'f',
        3 => 'l',
        4 => 'd',
        5 => 'r',
        _ => '?',
    }
}

/// The sections (a vendor tag's id >> 16) whose section or tag names have a word of [`LENS_TAG_WORDS`]: the template's
/// entries of these are listed at each camera start ([`template_vendor_line`]).
pub fn lens_sections(tags: &[VendorTag]) -> Vec<u32> {
    let mut out: Vec<u32> = tags
        .iter()
        .filter(|t| {
            let text = format!("{}.{}", t.section, t.name).to_ascii_lowercase();
            LENS_TAG_WORDS.iter().any(|w| text.contains(w))
        })
        .map(|t| t.id >> 16)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The once-a-start lines of the provider's vendor tags: their count, then those whose section or name has a word of
/// [`LENS_TAG_WORDS`] (all of them with `all`), at most `per_line` to a line, each `section.name 0xID:t` (t:
/// [`type_letter`]). zm119's provider gave no tag names (`com.qti.chi.multicamerainfo. 0x80f10000`): the first line
/// says how many have none, and `oneios-tool phone camera tags` reads the names from cameraserver in One UI.
pub fn vendor_tag_lines(tags: &[VendorTag], all: bool, per_line: usize) -> Vec<String> {
    let picked: Vec<&VendorTag> = tags
        .iter()
        .filter(|t| {
            all || {
                let text = format!("{}.{}", t.section, t.name).to_ascii_lowercase();
                LENS_TAG_WORDS.iter().any(|w| text.contains(w))
            }
        })
        .collect();
    let unnamed = tags.iter().filter(|t| t.name.is_empty()).count();
    let mut lines = vec![format!(
        "hal: the provider's vendor tags: {} in {} sections{}; {} {} (camera-vendor-tags=all: every one)",
        tags.len(),
        {
            let mut s: Vec<&str> = tags.iter().map(|t| t.section.as_str()).collect();
            s.dedup();
            s.len()
        },
        if unnamed == 0 {
            String::new()
        } else {
            format!(", {unnamed} without a name in the provider's answer (`oneios-tool phone camera tags` names them)")
        } + &match tags.iter().find(|t| !(0..=5).contains(&t.ty)) {
            // zm125: all 1339 read with a type word outside 0-5: the first such tag's raw word and parcelable size
            Some(t) => format!(
                ", {} with a type word outside 0-5 (the first, {:#x}: {}, its parcelable {} bytes)",
                tags.iter().filter(|t| !(0..=5).contains(&t.ty)).count(),
                t.id,
                t.ty,
                t.bytes
            ),
            None => String::new(),
        },
        picked.len(),
        if all { "listed" } else { "of the lens switch's words listed" }
    )];
    for chunk in picked.chunks(per_line.max(1)) {
        let names: Vec<String> = chunk
            .iter()
            .map(|t| {
                let name = if t.name.is_empty() { "?" } else { t.name.as_str() };
                format!("{}.{} {:#x}:{}", t.section, name, t.id, type_letter(t.ty))
            })
            .collect();
        lines.push(format!("hal: vendor tags: {}", names.join(", ")));
    }
    lines
}

/// The template's entries of the sections `sections` ([`lens_sections`]), as `0xID=v[,v..]` (at most 4 values each;
/// a byte array of more is its length): the HAL's own default for a transition or multi-camera setting, before
/// [`put_vendor_sets`] changes any. None when it has none.
pub fn template_vendor_line(settings: &[u8], sections: &[u32]) -> Option<String> {
    let items: Vec<String> = crate::meta::vendor_entry_list(settings)
        .into_iter()
        .filter(|(tag, _)| sections.binary_search(&(tag >> 16)).is_ok())
        .map(|(tag, e)| format!("{tag:#x}={}", entry_text(&e)))
        .collect();
    (!items.is_empty()).then(|| items.join(" "))
}

fn entry_text(e: &Entry<'_>) -> String {
    let n = (e.count as usize).min(4);
    let more = if e.count as usize > n { ",.." } else { "" };
    let vals: Vec<String> = match e.ty {
        CAM_META_BYTE => e.data.iter().take(n).map(|b| b.to_string()).collect(),
        CAM_META_INT32 => (0..n).map(|i| e.i32_at(i).to_string()).collect(),
        CAM_META_FLOAT => (0..n).map(|i| e.f32_at(i).to_string()).collect(),
        CAM_META_INT64 => (0..n).map(|i| e.i64_at(i).to_string()).collect(),
        _ => vec![format!("{} bytes", e.data.len())],
    };
    format!("{}{more}", vals.join(","))
}

// ---- vendor settings from the session config (2026-12-11) ---------------------------------------------------------
/// One vendor tag the helper puts in every request: `camera-vendor-set=0xID:TYPE:VALUE[,...]` in the session config
/// (ONEIOS_CAMERA_VENDOR_SET in the helper's environment), TYPE `i` int32, `b` byte, `l` int64, `f` float. An A/B
/// switch for a setting of the HAL's own found with `oneios-tool phone camera watch` (what Samsung's Camera app sends
/// across a lens switch): a transition mode or a lens kept streaming, without a rebuild. Vendor tags only (0x80000000
/// and up); unset: none, as before.
#[derive(Clone, Debug, PartialEq)]
pub struct VendorSet {
    pub tag: u32,
    pub ty: u8,
    pub value: Vec<u8>,
}

/// Parses `camera-vendor-set=`'s list; Err names the first item that is not `0xID:TYPE:VALUE` of a vendor tag.
pub fn parse_vendor_sets(text: &str) -> Result<Vec<VendorSet>, String> {
    let mut out = Vec::new();
    for item in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let bad = || format!("`{item}` is not 0xID:i|b|l|f:VALUE of a vendor tag");
        let mut parts = item.splitn(3, ':');
        let (Some(id), Some(ty), Some(v)) = (parts.next(), parts.next(), parts.next()) else { return Err(bad()) };
        let tag = id
            .strip_prefix("0x")
            .or_else(|| id.strip_prefix("0X"))
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .filter(|&t| t >= 0x8000_0000)
            .ok_or_else(bad)?;
        let v = v.trim();
        let (ty, value) = match ty {
            "i" => (CAM_META_INT32, v.parse::<i32>().map_err(|_| bad())?.to_ne_bytes().to_vec()),
            "b" => (CAM_META_BYTE, vec![v.parse::<u8>().map_err(|_| bad())?]),
            "l" => (CAM_META_INT64, v.parse::<i64>().map_err(|_| bad())?.to_ne_bytes().to_vec()),
            "f" => (CAM_META_FLOAT, v.parse::<f32>().map_err(|_| bad())?.to_ne_bytes().to_vec()),
            _ => return Err(bad()),
        };
        out.push(VendorSet { tag, ty, value });
    }
    Ok(out)
}

/// The helper's vendor settings (ONEIOS_CAMERA_VENDOR_SET, read once): Err when the text does not parse (none is put).
pub fn vendor_sets() -> &'static Result<Vec<VendorSet>, String> {
    static SETS: std::sync::OnceLock<Result<Vec<VendorSet>, String>> = std::sync::OnceLock::new();
    SETS.get_or_init(|| parse_vendor_sets(&std::env::var("ONEIOS_CAMERA_VENDOR_SET").unwrap_or_default()))
}

/// Puts `sets` in `settings` (a request's or the stream's base settings): (put, refused). A tag the buffer has with
/// another type or count is refused, not changed.
pub fn put_vendor_sets(settings: &mut Vec<u8>, sets: &[VendorSet]) -> (usize, usize) {
    let mut put = 0;
    for s in sets {
        put += usize::from(crate::meta::set_one(settings, s.tag, s.ty, &s.value).is_ok());
    }
    (put, sets.len() - put)
}

/// The once-a-start text of the vendor settings: what was put, and a list that did not parse.
pub fn vendor_sets_text(sets: &Result<Vec<VendorSet>, String>, put: (usize, usize)) -> String {
    match sets {
        Ok(s) if s.is_empty() => "none (camera-vendor-set=0xID:i|b|l|f:VALUE,...)".to_owned(),
        Ok(s) => {
            let items: Vec<String> = s
                .iter()
                .map(|v| {
                    let e = Entry { data: &v.value, count: 1, ty: v.ty };
                    format!("{:#x}={}", v.tag, entry_text(&e))
                })
                .collect();
            format!(
                "{} in every request, {} refused by the template's type (camera-vendor-set=)",
                items.join(" "),
                put.1
            )
        }
        Err(e) => format!("none: camera-vendor-set= {e}"),
    }
}

// ---- a zoom change's path to the HAL (2026-12-11) -----------------------------------------------------------------
/// `ONEIOS_CAMERA_ZOOM_OVERRIDE=0` (the helper's environment): no `CONTROL_SETTINGS_OVERRIDE` ZOOM in a zoom change's
/// request. On (the default) where the camera offers it (`CONTROL_AVAILABLE_SETTINGS_OVERRIDES` has ZOOM): the HAL
/// applies the new ratio to the requests already in flight instead of after them, as cameraserver asks when an app
/// sets it.
pub fn zoom_override_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("ONEIOS_CAMERA_ZOOM_OVERRIDE").map_or(true, |v| v.trim() != "0"))
}

/// Puts `CONTROL_SETTINGS_OVERRIDE` in `settings`: ZOOM for a request that changes the zoom, OFF for the others (as
/// cameraserver sends ZOOM only with a change). False when the buffer takes no entry.
pub fn put_zoom_override(settings: &mut Vec<u8>, zoom: bool) -> bool {
    set_i32_one(settings, CAM_TAG_SETTINGS_OVERRIDE, if zoom { SETTINGS_OVERRIDE_ZOOM } else { 0 }).is_ok()
}

/// Whether `settings` ask ZOOM of `CONTROL_SETTINGS_OVERRIDE`.
pub fn asks_zoom_override(settings: &[u8]) -> bool {
    find(settings, CAM_TAG_SETTINGS_OVERRIDE)
        .is_ok_and(|e| e.ty == CAM_META_INT32 && e.count == 1 && e.i32_at(0) == SETTINGS_OVERRIDE_ZOOM)
}

/// `ONEIOS_CAMERA_ZOOM_RAMP=N` (2026-12-11, an A/B switch; 0 or unset: off): a zoom jump of 1.5x or more (a lens
/// button, 0.6x -> 4.3x) goes to the HAL as N requests whose ratios climb geometrically to the new one, as Samsung's
/// camera app moves through a lens's threshold, instead of in one request. A guess about Samsung's HAL: zm111-zm116's
/// HAL had no frame of the new lens for 207-330 ms after a jump.
pub fn zoom_ramp_steps() -> u32 {
    static N: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("ONEIOS_CAMERA_ZOOM_RAMP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0).min(30)
    })
}

/// A zoom ramp: the ratios of the requests from `from` to `to`, one a request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomRamp {
    from: f32,
    to: f32,
    steps: u32,
    done: u32,
}

impl ZoomRamp {
    /// The jump smallest a ramp takes (max / min of the two ratios).
    pub const JUMP: f32 = 1.5;

    /// A ramp of `steps` requests from `from` to `to`; None for fewer than 2 steps, a ratio not above 0 or a change
    /// under [`Self::JUMP`] (a pinch's small steps go as they come).
    pub fn new(from: f32, to: f32, steps: u32) -> Option<ZoomRamp> {
        let ok = steps >= 2 && from > 0.0 && to > 0.0 && from.is_finite() && to.is_finite();
        (ok && from.max(to) / from.min(to) >= Self::JUMP).then_some(ZoomRamp { from, to, steps, done: 0 })
    }

    /// The ratio after `done` of the ramp's requests: eased in and out (a half cosine over the ramp, in the log of the
    /// ratio, 2026-12-12), so the field of view starts and ends its change gently, as an iPhone's lens button does,
    /// instead of the same factor each frame from the first.
    fn at(&self, done: u32) -> f32 {
        let t = done as f32 / self.steps as f32;
        let eased = (1.0 - (std::f32::consts::PI * t).cos()) / 2.0;
        self.from * (self.to / self.from).powf(eased)
    }

    /// The next request's ratio (the last is `to` exactly); None once all are given.
    pub fn next_ratio(&mut self) -> Option<f32> {
        if self.done >= self.steps {
            return None;
        }
        self.done += 1;
        if self.done == self.steps {
            return Some(self.to);
        }
        Some(self.at(self.done))
    }

    /// The last ratio given back (its request went without it: an exposure bias took the request).
    pub fn back(&mut self) {
        self.done = self.done.saturating_sub(1);
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// The ratio of the last request given (`from` before the first): where a new ramp that cuts this one in starts.
    pub fn current(&self) -> f32 {
        if self.done >= self.steps {
            return self.to;
        }
        self.at(self.done)
    }
}

// ---- requests in flight -------------------------------------------------------------------------------------------
/// `ONEIOS_CAMERA_INFLIGHT=N` (the helper's environment, inherited from xnuhost's; 2026-12-11, an A/B switch): at most
/// N requests in flight instead of the HAL's own bound (its stream's max buffers). A zoom, torch or exposure change goes
/// with the next request sent, behind every request in flight: zm111-zm115's lens switches came 204-301 ms (the
/// telephotos) and 587-650 ms (the ultra-wide) after the zoom. Fewer in flight bring a change to the HAL sooner, at the
/// risk of frames the HAL could not fill in time (the `hal: 10 s: N pictures copied` rate says). None: not set or not a
/// number.
pub fn inflight_cap() -> Option<usize> {
    static CAP: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| std::env::var("ONEIOS_CAMERA_INFLIGHT").ok().and_then(|v| v.trim().parse().ok()))
}

/// The requests in flight at most: the HAL's bound `hal`, or `cap` (at least 2, never above the HAL's) for an ordinary
/// session; a constrained high-speed session keeps the HAL's (its batches need them).
pub fn inflight_for(hal: usize, high_speed: bool, cap: Option<usize>) -> usize {
    match cap {
        Some(c) if !high_speed && c > 0 => c.max(2).min(hal.max(1)),
        _ => hal.max(1),
    }
}

// ---- the request's settings ---------------------------------------------------------------------------------------
/// The zoom ratio a request gets for `ratio_milli` (x1000, 0 = none) on a camera whose `CONTROL_ZOOM_RATIO_RANGE` is
/// `range` ((0, 0): the camera has none): None when nothing is to be put in the request, else the ratio clamped to the
/// range.
pub fn zoom_ratio(ratio_milli: u32, range: (f32, f32)) -> Option<f32> {
    if ratio_milli == 0 || !(range.0 > 0.0 && range.1 >= range.0) {
        return None;
    }
    Some((ratio_milli as f32 / 1000.0).clamp(range.0, range.1))
}

/// What [`request_settings`] could put in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// the flash mode of the torch (the template has the entry)
    pub flash: bool,
    /// the zoom ratio
    pub zoom: bool,
}

/// The settings of the capture requests: `base` (the preview template with our frame rate), the torch's flash mode
/// (`Some(level)`: TORCH when above 0, else OFF, where the template has the entry; None: the template's own) and the
/// zoom ratio (None: the template's own; else `CONTROL_ZOOM_RATIO`, added when the template has none, as
/// cameraserver adds it). Torch and zoom changes both start from `base`, so neither undoes the other.
pub fn request_settings(base: &[u8], torch: Option<u32>, zoom: Option<f32>) -> (Vec<u8>, Settings) {
    request_settings_with(base, torch, zoom, None)
}

/// [`request_settings`] with the zoom put the way Samsung's Camera app puts it ([`put_samsung_zoom`]) when `lens` is
/// Some (`camera-zoom-style=samsung`), instead of `CONTROL_ZOOM_RATIO`.
pub fn request_settings_with(
    base: &[u8],
    torch: Option<u32>,
    zoom: Option<f32>,
    lens: Option<LensZoom<'_>>,
) -> (Vec<u8>, Settings) {
    let mut settings = base.to_vec();
    let mut done = Settings::default();
    if let Some(level) = torch {
        let mode = if level > 0 { FLASH_MODE_TORCH } else { FLASH_MODE_OFF };
        done.flash = set_u8(&mut settings, CAM_TAG_FLASH_MODE, &[mode]).is_ok();
    }
    if let Some(ratio) = zoom {
        done.zoom = match lens {
            Some(l) => put_samsung_zoom(&mut settings, l.samsung, ratio, l.transition),
            None => set_f32(&mut settings, CAM_TAG_ZOOM_RATIO, ratio).is_ok(),
        };
    }
    (settings, done)
}

// ---- Samsung's lens switch (2026-12-11) ---------------------------------------------------------------------------
// Read in Samsung's Camera (SamsungCamera.apk of S938BXXUCDZIF: MakerPublicKey, p8.n1.e, x8.p.n, te.o1.t) and in its
// log of zm122's lens taps (out/zm122-sam/logcat.txt): the app itself never sets `CONTROL_ZOOM_RATIO`. Each frame of
// its zoom animation (one every 16 ms) goes as `samsung.android.scaler.zoomRatio` with `android.scaler.cropRegion` (the
// active array cropped to 1/zoom, the whole array below 1x), which cameraserver hands the HAL as a control ratio of at
// least 1 and the whole array ([`put_samsung_zoom`]). A lens button first sets `samsung.android.control.
// zoomJumpTargetRatio` to the lens's ratio and `transientAction` 1, then ramps geometrically (1x -> 3x in 22 steps over
// 367 ms, 1x -> 0.6x in 9 over 143 ms), and 500 ms after the ramp's end sets both back to 0. The session parameters
// carry `shootingMode` 1 (AUTO) and `cameraClient` 0 (SAMSUNG_DEFAULT): the HAL's log then has `InitSATConfig()
// numPhysicalCameras(4) shootingMode(1) isSamsungCamera(1) cameraAllowedCnt(4) cameraClient(0)`. What the HAL does
// with them (its `[SAT_DBG]` lines): the jump target starts the target lens at the first request that carries it,
// while the zoom is still 1.00 (`A: [0:1:0:0]` -> `[0:1:1:0]`), and the preview moves to it only as the ramp crosses its
// threshold, so it never waits for a lens to start; a pinch starts the next lens before its threshold (the tele at
// 2.15x). Ours sent the new ratio in one request: the HAL started the lens then, and the preview waited 194-600 ms.

/// How the zoom goes to the HAL: `camera-zoom-style=` in the session config, ONEIOS_CAMERA_ZOOM_STYLE in the helper's
/// environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomStyle {
    /// `CONTROL_ZOOM_RATIO` (Android's API; the default, as before)
    Android,
    /// Samsung's Camera app's requests ([`put_samsung_zoom`]) and its ramp of a lens jump
    Samsung,
    /// [`ZoomStyle::Samsung`] and its session parameters: `shootingMode` 1, `cameraClient` 0
    SamsungClient,
}

impl ZoomStyle {
    pub fn parse(text: &str) -> ZoomStyle {
        match text.trim() {
            "samsung" => ZoomStyle::Samsung,
            "samsung-client" => ZoomStyle::SamsungClient,
            _ => ZoomStyle::Android,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ZoomStyle::Android => "android",
            ZoomStyle::Samsung => "samsung",
            ZoomStyle::SamsungClient => "samsung-client",
        }
    }
}

/// The helper's zoom style (ONEIOS_CAMERA_ZOOM_STYLE, read once).
pub fn zoom_style() -> ZoomStyle {
    static STYLE: std::sync::OnceLock<ZoomStyle> = std::sync::OnceLock::new();
    *STYLE.get_or_init(|| ZoomStyle::parse(&std::env::var("ONEIOS_CAMERA_ZOOM_STYLE").unwrap_or_default()))
}

/// The vendor tags of Samsung's lens switch on this HAL: (id, section, CameraMetadataType). The provider's list gives
/// them without names (zm119-zm122: `samsung.android.control. 0x81290026`), so each is checked by its id, section and
/// type: a HAL of another build that moved one gets the Android style.
pub const SAMSUNG_LENS_TAGS: [(u32, &str, i32); 7] = [
    (0x812d_0010, "samsung.android.scaler", 2),  // zoomRatio, float
    (0x8129_0026, "samsung.android.control", 2), // zoomJumpTargetRatio, float
    (0x8129_0025, "samsung.android.control", 1), // transientAction, int32
    (0x8129_005c, "samsung.android.control", 1), // lensDistortionCorrectionMode, int32
    (0x8129_000d, "samsung.android.control", 1), // shootingMode, int32 (a session key)
    (0x8129_005f, "samsung.android.control", 1), // cameraClient, int32 (a session key)
    (0x8129_001c, "samsung.android.control", 1), // adaptiveLensMode, int32 (the focus enhancer)
];

const SAMSUNG_ZOOM_RATIO: u32 = SAMSUNG_LENS_TAGS[0].0;
const SAMSUNG_JUMP_TARGET: u32 = SAMSUNG_LENS_TAGS[1].0;
const SAMSUNG_TRANSIENT_ACTION: u32 = SAMSUNG_LENS_TAGS[2].0;
const SAMSUNG_DISTORTION_CORRECTION: u32 = SAMSUNG_LENS_TAGS[3].0;
const SAMSUNG_SHOOTING_MODE: u32 = SAMSUNG_LENS_TAGS[4].0;
const SAMSUNG_CAMERA_CLIENT: u32 = SAMSUNG_LENS_TAGS[5].0;
const SAMSUNG_ADAPTIVE_LENS_MODE: u32 = SAMSUNG_LENS_TAGS[6].0;
/// `adaptiveLensMode` in each request of the Samsung style: 1, the focus enhancer on (the app's FOCUS_ENHANCER_MODE
/// setting, `te.u0.a`: 0 off, 1 on). Without the tag the HAL logs `[SAT_DBG_FB] Unsupport FocusEnhancer - Failed to get
/// adaptiveLensMode Vendor Tag.` for every frame (zm127: 5515 lines, 30 a second; zm122's session of Samsung's app: 0)
/// and leaves its close-up lens choice off. The app's default for the setting is not read from the APK: on is a guess.
pub const SAMSUNG_ADAPTIVE_LENS_ON: i32 = 1;
/// `shootingMode` of the app's photo mode (AutoPhotoMaker.getMakerShootingMode; the HAL: UNI_SHOOTING_MODE_AUTO).
pub const SAMSUNG_SHOOTING_MODE_AUTO: i32 = 1;
/// `cameraClient` CAMERA_CLIENT_SAMSUNG_DEFAULT (DeviceConfiguration$Parameters$CameraClient).
pub const SAMSUNG_CLIENT_DEFAULT: i32 = 0;
/// How long after a lens jump's ramp the app keeps its jump target and `transientAction` (zm122: 501-502 ms).
pub const SAMSUNG_TRANSITION_HOLD_MS: u64 = 500;

/// Whether the provider has every tag of [`SAMSUNG_LENS_TAGS`]: Ok with what it reports for the lens jump's three
/// (for the style's line), or the first one it lacks. Checked by id, which this HAL fixes (cameraserver's
/// `dumpsys media.camera`, zm122: `0x812d0010 (zoomRatio) with type 2 (float) defined in section
/// samsung.android.scaler`), and by type only where the type read is one: zm125's helper read every one of the 1339
/// tags without a name and with a type word outside 0-5, and refused the style for 0x812d0010 that cameraserver lists
/// as a float. A known type other than the one expected still refuses (a HAL of another build that reused the id).
pub fn samsung_lens_tags(tags: &[VendorTag]) -> Result<String, String> {
    let mut said = Vec::new();
    for (i, &(id, section, ty)) in SAMSUNG_LENS_TAGS.iter().enumerate() {
        let Some(t) = tags.iter().find(|t| t.id == id) else {
            return Err(format!("the provider has no tag {id:#x} ({section})"));
        };
        if (0..=5).contains(&t.ty) && t.ty != ty {
            return Err(format!(
                "the provider's tag {id:#x} is of type {}, not {}",
                type_letter(t.ty),
                type_letter(ty)
            ));
        }
        if i < 3 {
            said.push(format!(
                "{id:#x} {}.{} type word {} ({} expected), {} bytes",
                t.section,
                if t.name.is_empty() { "?" } else { &t.name },
                t.ty,
                type_letter(ty),
                t.bytes
            ));
        }
    }
    Ok(said.join(", "))
}

/// What the Samsung style needs of the camera: its active array (the crop region's frame).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SamsungZoom {
    pub active: [i32; 4],
}

/// The zoom of one request in the Samsung style: the camera, and the lens jump under way (its target ratio).
#[derive(Clone, Copy, Debug)]
pub struct LensZoom<'a> {
    pub samsung: &'a SamsungZoom,
    pub transition: Option<f32>,
}

/// Puts a zoom ratio in `settings` as the HAL gets it from Samsung's app: `samsung.android.scaler.zoomRatio` the ratio
/// itself (0.6 picks the ultra-wide), `CONTROL_ZOOM_RATIO` the ratio but not below 1 and the crop region the whole
/// active array (the app sends its crop region, cameraserver's ZoomRatioMapper turns it into these two: zm122's watch,
/// `android.control.zoomRatio: [1.68316829]` with `android.scaler.cropRegion: [1 1 4079 3059]` and
/// `samsung.android.scaler.zoomRatio: [1.68200004]`, the control ratio 1 below 1x), the ultra-wide's distortion
/// correction (1 below 1x), and a lens jump's target with `transientAction` 1 (0.0 and 0 without one). False when the
/// ratios could not be put.
pub fn put_samsung_zoom(settings: &mut Vec<u8>, z: &SamsungZoom, ratio: f32, transition: Option<f32>) -> bool {
    let ok = set_f32(settings, CAM_TAG_ZOOM_RATIO, ratio.max(1.0)).is_ok()
        && set_f32(settings, SAMSUNG_ZOOM_RATIO, ratio).is_ok();
    if z.active[2] > 0 && z.active[3] > 0 {
        let bytes: Vec<u8> = z.active.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let _ = set_values(settings, CAM_TAG_CROP_REGION, CAM_META_INT32, &bytes, 4);
    }
    let _ = set_i32_one(settings, SAMSUNG_DISTORTION_CORRECTION, i32::from(ratio < 1.0));
    let _ = set_i32_one(settings, SAMSUNG_ADAPTIVE_LENS_MODE, SAMSUNG_ADAPTIVE_LENS_ON);
    let _ = set_f32(settings, SAMSUNG_JUMP_TARGET, transition.unwrap_or(0.0));
    let _ = set_i32_one(settings, SAMSUNG_TRANSIENT_ACTION, i32::from(transition.is_some()));
    ok
}

/// Puts Samsung's app's session values in `settings` (`camera-zoom-style=samsung-client`; the session parameters are
/// these settings): `shootingMode` AUTO and `cameraClient` SAMSUNG_DEFAULT. False when one could not be put.
pub fn put_samsung_session(settings: &mut Vec<u8>) -> bool {
    set_i32_one(settings, SAMSUNG_SHOOTING_MODE, SAMSUNG_SHOOTING_MODE_AUTO).is_ok()
        && set_i32_one(settings, SAMSUNG_CAMERA_CLIENT, SAMSUNG_CLIENT_DEFAULT).is_ok()
}

// ---- Samsung's session extension (2026-12-12, camera-zoom-style=samsung-client) -----------------------------------
/// Samsung's extension of the device session: cameraserver (`AidlCamera3-Device`, statically linked in
/// /system/bin/cameraserver) takes it with `AIBinder_getExtension` on the `ICameraDeviceSession` the HAL's `open`
/// returns (`ISehCameraDeviceSession::fromBinder`), and Samsung's app's `setSamsungParameter` (scamera_sdk_util.jar)
/// reaches the HAL's `uni_set_parameters` through it (`CameraPerf: setParameters E/X`). Read from the S25 Ultra's
/// /system/lib64/vendor.samsung.hardware.camera.device-V1-ndk.so: one method, `setParameters(String)`, the first
/// transaction (`BpSehCameraDeviceSession::setParameters` transacts code 1).
pub const SEH_SESSION: &str = "vendor.samsung.hardware.camera.device.ISehCameraDeviceSession";
/// `ISehCameraDeviceSession::setParameters(in String params)` (FIRST_CALL_TRANSACTION + 0).
pub const SEH_SESSION_SET_PARAMETERS: u32 = 0;

/// The parameter line Samsung's Camera app sends a still session through [`SEH_SESSION`]: zm122's (2026-12-11,
/// Samsung's app on the S25 Ultra, `uni_set_parameters: set_parameters : ...`) twice, `first` after the open with
/// shooting mode 0 and then before configureStreams with `shooting_mode` 1 (the app's photo mode).
pub fn seh_session_parameters(first: bool, shooting_mode: u32) -> String {
    format!(
        "first-entrance={first};samsungcamera=true;factorytest=false;shootingmode={shooting_mode};recording-fps=0;\
         sw-vdis=false;video-beautyface=false;vtmode=0;operation_mode=none;ssm_shot_mode=0;recording_dr_mode=sdr;\
         sw-super_vdis=false;stream_type=0;"
    )
}

/// A lens jump in the Samsung style: its target goes with each of its requests, with `transientAction`, held
/// [`SAMSUNG_TRANSITION_HOLD_MS`] after the last. Without a ramp (a zoom out, [`samsung_ramp_steps`]) the first request
/// has the target ratio itself (runtime-post15 did that for every jump). The HAL starts the lenses the requested ratio needs, not the jump target's: zm132's 9.01x -> 1x ramp (6.25x, 4.33x,
/// 3.00x, ...) started the 3x at 6.25x and the wide only at 3.00x, made the 3x the master at 1.00x for two frames
/// (`[2313] [1.00] A: [0:1:1:0], M : 2`, the guest saw the 3x's picture at the 1x zoom), and the wide's sensor then
/// skipped 148.5 ms; every other ramp's target lens had started at its first request anyway. zm125's ratio set at once
/// switched in 211-289 ms. Some(target) for a change of [`ZoomRamp::JUMP`] or more; None for a pinch's small steps.
pub fn samsung_jump(from: f32, to: f32) -> Option<f32> {
    let ok = from > 0.0 && to > 0.0 && from.is_finite() && to.is_finite();
    (ok && from.max(to) / from.min(to) >= ZoomRamp::JUMP).then_some(to)
}

/// What the guest is shown through a lens jump is eased by the capture plug-in (2026-12-12, camera-lens22;
/// userland/camera `ocf_zoom_ease_step`): the field of view shown changes by at most [`SHOWN_STEP`] a frame, from rest
/// to that speed in [`SHOWN_ACCEL_FRAMES`] frames and back to rest at the end, and is never wider than the HAL's
/// picture. 1x -> 4.3x takes 19 frames (633 ms at 30 fps, 317 ms at 60, an iPhone's lens button), 1x -> 0.6x 8.
/// [`ShownEase`] is the same stepping, for the ramps' lengths and their tests.
pub const SHOWN_STEP: f64 = 1.09;
/// Frames from rest to [`SHOWN_STEP`] a frame (and back).
pub const SHOWN_ACCEL_FRAMES: u32 = 3;

/// The plug-in's ease (`ocf_zoom_ease_step`, the same arithmetic): the log of the zoom shown moves toward the zoom
/// asked at a speed that rises by a third of the largest step a frame and falls in time to stop there; never below
/// `floor` (the HAL's picture is no wider than that).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShownEase {
    x: f64,
    v: f64,
    on: bool,
}

impl ShownEase {
    /// One frame: what is shown, given the zoom `asked` (in the wide's) and the HAL picture's `floor`.
    pub fn step(&mut self, asked: f64, floor: f64) -> f64 {
        let c = SHOWN_STEP.ln();
        let a = c / f64::from(SHOWN_ACCEL_FRAMES);
        let goal = asked.max(floor).ln();
        if !self.on {
            *self = ShownEase { x: goal, v: 0.0, on: true };
            return goal.exp();
        }
        let d = goal - self.x;
        if d.abs() <= a && self.v.abs() <= a {
            self.x = goal;
            self.v = 0.0;
        } else {
            // the fastest speed that still stops at the goal, slowing by `a` a frame: v (v / a + 1) / 2 <= |d|
            let stop = ((1.0 + 8.0 * d.abs() / a).sqrt() - 1.0) * a / 2.0;
            let want = d.signum() * stop.min(c);
            self.v = want.clamp(self.v - a, self.v + a);
            let x = self.x + self.v;
            // past the goal (it came nearer): stop there
            self.x = if (self.v > 0.0 && x > goal) || (self.v < 0.0 && x < goal) { goal } else { x };
            if self.x == goal {
                self.v = 0.0;
            }
        }
        if floor > 0.0 && self.x < floor.ln() {
            self.v = (floor.ln() - self.x).min(c).max(0.0);
            self.x = floor.ln();
        }
        self.x.exp()
    }
}

/// The frames [`ShownEase`] takes from `from` to `to`, from rest.
pub fn shown_ease_frames(from: f32, to: f32) -> u32 {
    if !(from > 0.0 && to > 0.0 && from.is_finite() && to.is_finite()) {
        return 0;
    }
    let mut e = ShownEase::default();
    e.step(f64::from(from), 0.0);
    (1..=200).find(|_| (e.step(f64::from(to), 0.0) - f64::from(to)).abs() <= f64::from(to) * 1e-9).unwrap_or(200)
}

/// How many requests sooner than the plug-in's ease a zoom-in ramp reaches its ratio: the HAL's result shows a request's
/// ratio 6-8 frames after it (zm134's 0.6x -> 1x: the ramp's middle request at about frame 888, its frame 895), so
/// a ramp [`SAMSUNG_RAMP_LEAD`] requests shorter still shows a picture no narrower than the ease at every frame (it
/// must not be: the plug-in would have to follow it) and starts the cut that much sooner.
pub const SAMSUNG_RAMP_LEAD: u32 = 4;

/// The requests of a Samsung-style jump (2026-12-12, runtime-post19): 0 (the target ratio at the first request) for a
/// zoom out, a ramp of [`shown_ease_frames`] less [`SAMSUNG_RAMP_LEAD`] (at least 2) for a zoom in.
///
/// Zoom out: the old lens's crop cannot go wider than its own field, so a ramp only delays the cut until the ratio
/// passes the wider lens's threshold (zm134's 0.6x -> 1x ... and 4.3x -> 1x: 345-477 ms); at once, the HAL starts and
/// cuts to the wider lens as soon as it can (zm125, zm132: 211-289 ms) and the plug-in eases what is shown from the old
/// field to the new one on the new lens's frames (a digital zoom out, as an iPhone does). The jump past a lens
/// (9x -> 1x) has gone at once since runtime-post15: a ramp started the 3x at 6.25x and made it the master at 1.00x
/// (zm132).
///
/// Zoom in: the HAL's result is the field the plug-in can show at most (its picture is no wider), so the ramp keeps it
/// at or below the plug-in's ease while the target lens starts at the first request (the jump target): at once, the
/// old lens's crop would jump to the target (post15's 3x crop of the wide in one frame) or the result would jump at the
/// cut (zm134's 9x -> 1x: the 5x's frames said 9.01 until the wide's first said 1.00), and the plug-in would have to
/// show that jump. A zoom in past a lens (0.6x -> 4.3x) ramps as well, through the wide: a lens the HAL starts as the
/// ratio climbs past its threshold is ready at a ratio it can show.
pub fn samsung_ramp_steps(from: f32, to: f32) -> u32 {
    if to.partial_cmp(&from) != Some(std::cmp::Ordering::Greater) {
        return 0;
    }
    shown_ease_frames(from, to).saturating_sub(SAMSUNG_RAMP_LEAD).max(2)
}

/// The field of view the guest got through a zoom change, from each frame's own capture result (2026-12-12; a lasting
/// line): the HAL's applied zoom and active physical camera of each frame for [`SwitchWatch::WINDOW`] after the
/// change, then one line with the largest frame-to-frame step of the field of view, the steps back (against the
/// change's direction), and the lens changes with the step at each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SwitchWatch {
    asked: Option<(f32, f32, std::time::Instant)>,
    last: Option<(u32, u32, Option<u8>)>,
    frames: u32,
    first_zoom: u32,
    largest: (f32, u32),
    backs: u32,
    changes: Vec<(u32, u8, u8, f32)>,
}

impl SwitchWatch {
    /// How long after the change its frames are watched.
    pub const WINDOW: std::time::Duration = std::time::Duration::from_millis(1200);

    /// Nothing watched.
    pub const fn new() -> SwitchWatch {
        SwitchWatch {
            asked: None,
            last: None,
            frames: 0,
            first_zoom: 0,
            largest: (0.0, 0),
            backs: 0,
            changes: Vec::new(),
        }
    }

    /// A zoom change from `from` to `to` at `now`: the line of the one before if it was still watched.
    pub fn start(&mut self, from: f32, to: f32, now: std::time::Instant) -> Option<String> {
        let before = self.finish();
        *self = SwitchWatch { asked: Some((from, to, now)), ..SwitchWatch::new() };
        before
    }

    /// A frame of the stream with its own result's zoom (x1000) and physical camera, if it carried them: the line once
    /// the window is over.
    pub fn frame(
        &mut self,
        frame: u32,
        zoom_milli: Option<u32>,
        physical: Option<u8>,
        now: std::time::Instant,
    ) -> Option<String> {
        let (from, to, at) = self.asked?;
        if let Some(z) = zoom_milli.filter(|&z| z > 0) {
            if let Some((_, lz, lp)) = self.last {
                let step = z.max(lz) as f32 / z.min(lz) as f32;
                if step > self.largest.0 {
                    self.largest = (step, frame);
                }
                // against the change: a zoom in that widens, or a zoom out that narrows, by more than 0.5%
                if step > 1.005 && ((to > from) != (z > lz)) {
                    self.backs += 1;
                }
                if let (Some(a), Some(b)) = (lp, physical) {
                    if a != b && self.changes.len() < 4 {
                        self.changes.push((frame, a, b, step));
                    }
                }
            } else {
                self.first_zoom = z;
            }
            self.last = Some((frame, z, physical.or(self.last.and_then(|l| l.2))));
            self.frames += 1;
        }
        (now.duration_since(at) >= Self::WINDOW).then(|| self.finish()).flatten()
    }

    /// The line of the change watched (None when none is, or no frame carried a zoom), and the watch stops.
    pub fn finish(&mut self) -> Option<String> {
        let (from, to, _) = self.asked.take()?;
        let (_, last_zoom, _) = self.last?;
        let pct = |s: f32| (s - 1.0) * 100.0;
        let changes: Vec<String> = self
            .changes
            .iter()
            .map(|(f, a, b, s)| format!("frame {f} physical {a} -> {b} ({:.1}%)", pct(*s)))
            .collect();
        Some(format!(
            "hal: zoom {from:.2} -> {to:.2}: {} frames in {} ms, the result zoom {:.2} -> {:.2}; the largest \
             frame-to-frame step of the field of view {:.1}% (frame {}), {} steps back; lens changes: {}",
            self.frames,
            Self::WINDOW.as_millis(),
            self.first_zoom as f32 / 1000.0,
            last_zoom as f32 / 1000.0,
            pct(self.largest.0.max(1.0)),
            self.largest.1,
            self.backs,
            if changes.is_empty() { "none".to_owned() } else { changes.join(", ") }
        ))
    }
}

// ---- a start that keeps failing (2026-12-12, zm131) ---------------------------------------------------------------
/// The starts that failed in a row, and when the next may go to the HAL. zm131: after a failed session the HAL refused
/// every new one (`constructDefaultRequestSettings: exception -8, camera status 1`), and the guest asked again about
/// every 100 ms for the whole session: an open, a refusal and a flush ten times a second, three lines each. After a
/// failure the next start goes to the HAL only [`StartBackoff::delay`] later: a start asked sooner is held until then
/// (not answered at once, which would only make the guest ask faster). A start that works clears it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartBackoff {
    /// Failures in a row.
    pub failures: u32,
    /// No start goes to the HAL before this.
    pub until: Option<std::time::Instant>,
}

impl StartBackoff {
    /// The wait after `failures` in a row: none before the first, then 250 ms, doubled each time, at most 5 s (a
    /// start held that long also holds the guest's stop behind it).
    pub fn delay(failures: u32) -> std::time::Duration {
        if failures == 0 {
            return std::time::Duration::ZERO;
        }
        let ms = 250u64 << (failures - 1).min(7);
        std::time::Duration::from_millis(ms.min(5000))
    }

    /// Ok when a start may go to the HAL at `now`; otherwise how long is left.
    pub fn check(&self, now: std::time::Instant) -> Result<(), std::time::Duration> {
        match self.until {
            Some(t) if t > now => Err(t - now),
            _ => Ok(()),
        }
    }

    /// A start failed at `now`: the wait before the next.
    pub fn failed(&mut self, now: std::time::Instant) -> std::time::Duration {
        self.failures = self.failures.saturating_add(1);
        let wait = Self::delay(self.failures);
        self.until = Some(now + wait);
        wait
    }

    /// A start worked.
    pub fn succeeded(&mut self) {
        *self = Self::default();
    }
}

// ---- no cut to a lens that cannot serve the subject (2026-12-12, runtime-post23) ----------------------------------
// zm141's screen recording (a plant 25-30 cm away in a dark room): every cut to a telephoto shifted the scene (the
// parallax of a near subject: wide -> 3x 15% of the picture, 3x -> 5x 41%), softened it (the 3x focuses from 0.40 m,
// the 5x from 0.80 m) and darkened it (the 3x gets about a quarter of the wide's light). Samsung's own Camera app keeps
// the wide there (zm-sam2: the wide the master at 3.00x; zm122: the 3x only by 5x, the 5x only at 19.85x), as an iPhone
// keeps the wide with a digital crop when the subject is nearer than the telephoto's minimum focus or the light is low.
// The helper sent the guest's ratio and let the HAL cut at 3.3x and 5.7x. [`LensGuard`] caps the ratio the HAL is given
// just below a lens's cut while the frame's focus distance puts the subject nearer than that lens focuses, or its
// sensitivity says that lens would need more gain than [`LensGuard::ISO_LIMIT`]; the capture plug-in crops the rest
// from the frame's own zoom (lens_place, its picture placed larger). The cap goes once the condition has cleared for
// [`LensGuard::CLEAR_FRAMES`] frames (the HAL's eased zoom in then cuts). The lenses come from the host row
// (`ONEIOS_CAMERA_LENS_GUARD`, galaxy-s25-ultra: `3x:2.9:0.40:3.8,5x:4.9:0.80:4.0`; `camera-lens-guard=0` or an empty
// value: off, the rollback). iOS is not told: its lens button and the device it chose stay as they are, only the
// HAL's master camera differs.

/// A lens the HAL cuts to as the ratio rises: its name, the highest ratio that keeps the lens before it (just below
/// its cut), the nearest it focuses (metres) and how much less light it gets than the wide (a factor on the ISO).
#[derive(Clone, Debug, PartialEq)]
pub struct GuardLens {
    pub name: String,
    pub cap: f32,
    pub min_focus_m: f32,
    pub light: f32,
}

/// `NAME:CAP:MIN_FOCUS_M:LIGHT,...` in ascending caps (`ONEIOS_CAMERA_LENS_GUARD`); empty, `0` or a broken entry: none.
/// `LIGHT` 0: no light rule for that lens (kept out for a near subject only).
pub fn parse_guard_lenses(text: &str) -> Vec<GuardLens> {
    let text = text.trim();
    if text.is_empty() || text == "0" || text == "off" {
        return Vec::new();
    }
    let mut lenses = Vec::new();
    for item in text.split(',') {
        let f: Vec<&str> = item.trim().split(':').collect();
        let num = |i: usize| f.get(i).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0);
        // LIGHT 0: no light rule for that lens (it is kept out for a near subject only)
        let light = f.get(3).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
        match (f.len(), num(1), num(2), light) {
            (4, Some(cap), Some(min_focus_m), Some(light)) if !f[0].trim().is_empty() => {
                lenses.push(GuardLens { name: f[0].trim().to_owned(), cap, min_focus_m, light })
            }
            _ => return Vec::new(),
        }
    }
    if lenses.windows(2).any(|w| w[1].cap <= w[0].cap) {
        return Vec::new();
    }
    lenses
}

/// The helper's guarded lenses (ONEIOS_CAMERA_LENS_GUARD, read once).
pub fn guard_lenses() -> &'static [GuardLens] {
    static LENSES: std::sync::OnceLock<Vec<GuardLens>> = std::sync::OnceLock::new();
    LENSES.get_or_init(|| parse_guard_lenses(&std::env::var("ONEIOS_CAMERA_LENS_GUARD").unwrap_or_default()))
}

/// The subject's distance a result's focus distance gives (metres; None: not given, or focused at infinity).
pub fn result_focus_m(meta: &[u8]) -> Option<f32> {
    let e = find(meta, CAM_TAG_LENS_FOCUS_DISTANCE).ok().filter(|e| e.ty == CAM_META_FLOAT && e.count >= 1)?;
    let d = e.f32_at(0);
    (d.is_finite() && d > 0.05).then(|| 1.0 / d)
}

/// Why a lens is kept out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuardWhy {
    /// the subject at this distance (m), nearer than the lens focuses
    Near(f32),
    /// the frame's ISO, and the lens's own it would need
    Dark(u32, u32),
}

/// A change of the cap ([`LensGuard::frame`]): the lens now kept out (None: none), why, and the cap's ratio.
#[derive(Clone, Debug, PartialEq)]
pub struct GuardChange {
    pub blocked: Option<usize>,
    pub why: Option<GuardWhy>,
    pub cap: Option<f32>,
}

/// The cap on the ratio the HAL is given, frame by frame from each result's focus distance and sensitivity.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LensGuard {
    /// the lens kept out now (an index into the lenses: that one and the ones past it)
    blocked: Option<usize>,
    /// what the frames say, and for how many in a row
    seen: Option<usize>,
    seen_frames: u32,
    why: Option<GuardWhy>,
}

impl LensGuard {
    /// Frames in a row a lens must be unfit for before it is kept out (no flicker on one frame's focus search).
    pub const ENTER_FRAMES: u32 = 4;
    /// Frames in a row it must be fit again before it is let back (0.5 s at 30 fps).
    pub const CLEAR_FRAMES: u32 = 15;
    /// The highest ISO a lens is asked to work at (a guess from zm141: the wide at ISO 800-1250 there, the 3x a
    /// quarter of its light): above it the picture is noisier than the wide's crop.
    pub const ISO_LIMIT: f32 = 3200.0;
    /// A lens let back once the subject is this much farther than it focuses, or its ISO this much under the limit.
    pub const HYSTERESIS: f32 = 1.25;

    pub const fn new() -> LensGuard {
        LensGuard { blocked: None, seen: None, seen_frames: 0, why: None }
    }

    /// The ratio the HAL is given for `asked`: at most the cap of the lens kept out.
    pub fn capped(&self, lenses: &[GuardLens], asked: f32) -> f32 {
        match self.blocked.and_then(|i| lenses.get(i)) {
            Some(l) if asked > l.cap => l.cap,
            _ => asked,
        }
    }

    /// The first lens the frame cannot use: the HAL on lens `current` (0 the wide, i: lenses[i - 1]), the subject at
    /// `focus_m`, the frame at `iso`. A lens already kept out stays so until it is clearly fit (HYSTERESIS).
    fn unfit(
        &self,
        lenses: &[GuardLens],
        current: usize,
        focus_m: Option<f32>,
        iso: u32,
    ) -> (Option<usize>, Option<GuardWhy>) {
        let here = if current == 0 { 1.0 } else { lenses.get(current - 1).map_or(1.0, |l| l.light) };
        for (i, l) in lenses.iter().enumerate() {
            let kept = self.blocked.is_some_and(|b| i >= b);
            let (near, dark) = if kept {
                (l.min_focus_m * Self::HYSTERESIS, Self::ISO_LIMIT / Self::HYSTERESIS)
            } else {
                (l.min_focus_m, Self::ISO_LIMIT)
            };
            // a lens's own focus distance pins at its nearest: the subject is no farther than that
            let on_it = current == i + 1;
            if let Some(m) = focus_m.filter(|&m| m < near || (on_it && m <= l.min_focus_m * 1.05)) {
                return (Some(i), Some(GuardWhy::Near(m)));
            }
            let there = if here > 0.0 { iso as f32 * l.light / here } else { 0.0 };
            if iso > 0 && l.light > 0.0 && there > dark {
                return (Some(i), Some(GuardWhy::Dark(iso, there.round() as u32)));
            }
        }
        (None, None)
    }

    /// One frame's result: the HAL on lens `current`, the subject at `focus_m`, the frame at `iso` (0: not known).
    /// Some when the lens kept out changes.
    pub fn frame(
        &mut self,
        lenses: &[GuardLens],
        current: usize,
        focus_m: Option<f32>,
        iso: u32,
    ) -> Option<GuardChange> {
        if lenses.is_empty() {
            return None;
        }
        let (unfit, why) = self.unfit(lenses, current, focus_m, iso);
        if unfit != self.seen {
            (self.seen, self.seen_frames) = (unfit, 0);
        }
        self.seen_frames = self.seen_frames.saturating_add(1);
        if why.is_some() {
            self.why = why;
        }
        if unfit == self.blocked {
            return None;
        }
        // a lower lens kept out (nearer, darker) goes in sooner than one is let back
        let lower = match (unfit, self.blocked) {
            (Some(u), Some(b)) => u < b,
            (Some(_), None) => true,
            _ => false,
        };
        if self.seen_frames < if lower { Self::ENTER_FRAMES } else { Self::CLEAR_FRAMES } {
            return None;
        }
        self.blocked = unfit;
        Some(GuardChange {
            blocked: unfit,
            why: if unfit.is_some() { why } else { self.why },
            cap: unfit.and_then(|i| lenses.get(i)).map(|l| l.cap),
        })
    }

    /// The lens kept out now.
    pub fn blocked(&self) -> Option<usize> {
        self.blocked
    }

    /// What is kept out now, as a change would say it (the line of a capped zoom: [`guard_line`]).
    pub fn state(&self, lenses: &[GuardLens]) -> GuardChange {
        GuardChange {
            blocked: self.blocked,
            why: self.why,
            cap: self.blocked.and_then(|i| lenses.get(i)).map(|l| l.cap),
        }
    }

    /// The camera closed or restarted: nothing kept out.
    pub fn reset(&mut self) {
        *self = LensGuard::new();
    }
}

/// Whether a frame at the ratio `on` is read by the guard: not the ultra-wide's (below 1x). Its ISO is not the wide's
/// (f/1.9, and at its ceiling of 1510 in any room where the wide is over about 1200: zm166-zm171's lines gave "ISO
/// 1510 here" as the reason after a 0.6x), and the row has no light factor for it: read as the wide's it kept the 3x
/// out from a wide ISO of 674 instead of 842 after a visit to 0.5x. Its frames leave the guard as it is, so a 0.5x ->
/// 4x tap meets the verdict of the last wide frames.
pub fn guard_reads(on: f32) -> bool {
    on >= 0.995
}

/// The lens the HAL is on for a ratio it was given (0: the wide, i: lenses[i - 1]): past a lens's cap by 3%.
pub fn guard_current(lenses: &[GuardLens], ratio: f32) -> usize {
    lenses.iter().filter(|l| ratio > l.cap * 1.03).count()
}

/// The guard's one line at the helper's first camera open: what it keeps out and when, or that it is off.
pub fn guard_armed_line(lenses: &[GuardLens], setting: Option<&str>) -> String {
    if lenses.is_empty() {
        return match setting.map(str::trim) {
            None => "lens guard: off (ONEIOS_CAMERA_LENS_GUARD not set: the host row has none)".to_owned(),
            Some("" | "0") => "lens guard: off (ONEIOS_CAMERA_LENS_GUARD=0: camera-lens-guard=0)".to_owned(),
            Some(v) => format!(
                "lens guard: off (ONEIOS_CAMERA_LENS_GUARD={v:?} does not parse: NAME:CAP:MIN_FOCUS_M:LIGHT,...)"
            ),
        };
    }
    let each: Vec<String> = lenses
        .iter()
        .map(|l| {
            let light = if l.light > 0.0 {
                format!(" or it would need over ISO {:.0} ({:.1} times the wide's)", LensGuard::ISO_LIMIT, l.light)
            } else {
                " (in any light: LIGHT 0)".to_owned()
            };
            format!(
                "the {} (the HAL given at most {:.2}x) while the subject is nearer than {:.2} m{light}",
                l.name, l.cap, l.min_focus_m
            )
        })
        .collect();
    format!(
        "lens guard: keeps out {}; a capped zoom goes without Samsung's jump target; {} frames to keep a lens out, {} to \
         let it back (ONEIOS_CAMERA_LENS_GUARD; camera-lens-guard=0: off)",
        each.join(", "),
        LensGuard::ENTER_FRAMES,
        LensGuard::CLEAR_FRAMES
    )
}

/// The line of a change: `asked` the guest's ratio.
pub fn guard_line(lenses: &[GuardLens], change: &GuardChange, asked: f32) -> String {
    let name = |i: usize| {
        if i == 0 {
            "wide".to_owned()
        } else {
            lenses.get(i - 1).map_or("?".to_owned(), |l| l.name.clone())
        }
    };
    let why = |i: usize, w: Option<GuardWhy>| {
        let l = &lenses[i];
        match w {
            Some(GuardWhy::Near(m)) => {
                format!(
                    "subject at {m:.2} m ({:.2} D, the frame's focus distance), the {} focuses from {:.2} m",
                    1.0 / m,
                    l.name,
                    l.min_focus_m
                )
            }
            Some(GuardWhy::Dark(iso, there)) => {
                format!("ISO {iso} here, the {} would need {there} (over {:.0})", l.name, LensGuard::ISO_LIMIT)
            }
            None => "fit".to_owned(),
        }
    };
    match change.blocked {
        Some(i) => format!(
            "lens: kept the {} at {asked:.2}x (the HAL given {:.2}x, the rest cropped): {} (ONEIOS_CAMERA_LENS_GUARD; \
             camera-lens-guard=0: off)",
            name(i),
            asked.min(lenses[i].cap),
            why(i, change.why)
        ),
        None => format!(
            "lens: the HAL's lenses free again at {asked:.2}x (the last kept out: {})",
            match change.why {
                Some(GuardWhy::Near(m)) => format!("the subject was at {m:.2} m, {:.2} D", 1.0 / m),
                Some(GuardWhy::Dark(iso, _)) => format!("the frames were at ISO {iso}"),
                None => "-".to_owned(),
            }
        ),
    }
}

// ---- a frame's exposure (2026-12-10, Smart HDR's EV- frame) -------------------------------------------------------
/// The AE's values in a result's metadata: SENSOR_EXPOSURE_TIME, SENSOR_SENSITIVITY, SENSOR_FRAME_DURATION (0 when
/// the result has none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AeValues {
    pub exposure_ns: i64,
    pub iso: i32,
    pub frame_ns: i64,
}

/// The AE's values of a result's metadata: None without an exposure time and a sensitivity.
pub fn result_ae(meta: &[u8]) -> Option<AeValues> {
    let one = |tag, ty| find(meta, tag).ok().filter(|e| e.ty == ty && e.count >= 1);
    let exposure_ns = one(CAM_TAG_SENSOR_EXPOSURE_TIME, CAM_META_INT64)?.i64_at(0);
    let iso = one(CAM_TAG_SENSOR_SENSITIVITY, CAM_META_INT32)?.i32_at(0);
    let frame_ns = one(CAM_TAG_SENSOR_FRAME_DURATION, CAM_META_INT64).map_or(0, |e| e.i64_at(0));
    (exposure_ns > 0 && iso > 0).then_some(AeValues { exposure_ns, iso, frame_ns: frame_ns.max(0) })
}

/// The tags of a capture result the guest's frames carry ([`result_frame_meta`]), in the order of [`RESULT_TAG_NAMES`].
pub const RESULT_TAGS: [u32; 16] = [
    CAM_TAG_SENSOR_SENSITIVITY,
    CAM_TAG_POST_RAW_SENSITIVITY_BOOST,
    CAM_TAG_SENSOR_EXPOSURE_TIME,
    CAM_TAG_SENSOR_FRAME_DURATION,
    CAM_TAG_LENS_APERTURE,
    CAM_TAG_LENS_FOCAL_LENGTH,
    CAM_TAG_AE_STATE,
    CAM_TAG_AF_STATE,
    CAM_TAG_AWB_STATE,
    CAM_TAG_COLOR_CORRECTION_GAINS,
    CAM_TAG_SENSOR_INFO_SENSITIVITY_RANGE_RESULT,
    SAMSUNG_ZOOM_RATIO,
    CAM_TAG_ZOOM_RATIO,
    CAM_TAG_CROP_REGION,
    CAM_TAG_ACTIVE_PHYSICAL_ID,
    CAM_TAG_LENS_FOCUS_DISTANCE,
];
/// Their names in the `hal:` line.
pub const RESULT_TAG_NAMES: [&str; 16] = [
    "sensitivity",
    "boost",
    "exposure",
    "frame duration",
    "aperture",
    "focal length",
    "AE state",
    "AF state",
    "AWB state",
    "gains",
    "sensitivity range",
    "Samsung's zoom ratio",
    "zoom ratio",
    "crop region",
    "active physical camera",
    "focus distance",
];
/// The characteristic SENSOR_INFO_SENSITIVITY_RANGE, looked for in a result too (a HAL may repeat it there).
const CAM_TAG_SENSOR_INFO_SENSITIVITY_RANGE_RESULT: u32 = crate::meta::CAM_TAG_SENSITIVITY_RANGE;

/// A capture result's values for the guest's frame (2026-12-11, [`OcFrameMeta`]): those the result has, with their
/// `known` bits; `sensitivity_max` is the camera's (its characteristics; 0: not known). One pass over the result's
/// entries. No standard tag gives the colour temperature (CCT stays unknown). The zoom the frame shows and its physical
/// camera (2026-12-12, OC_META_ZOOM and OC_META_PHYSICAL): [`result_zoom_milli`] with `active_width` (the active
/// array's, 0: not known), the active physical id as a number.
pub fn result_frame_meta(meta: &[u8], sensitivity_max: i32, active_width: i32) -> OcFrameMeta {
    let mut m = OcFrameMeta::new();
    // the focus distance stays in the helper (result_focus_m: the lens guard), not in the guest's block
    let [sens, boost, exposure, frame, aperture, focal, ae, af, awb, gains, range, samsung_zoom, zoom, crop, physical, _] =
        find_many(meta, &RESULT_TAGS);
    fn one(e: Option<Entry<'_>>, ty: u8, n: u32) -> Option<Entry<'_>> {
        e.filter(|e| e.ty == ty && e.count >= n)
    }
    if let Some(v) = one(sens, CAM_META_INT32, 1).map(|e| e.i32_at(0)).filter(|&v| v > 0) {
        (m.sensitivity, m.known) = (v as u32, m.known | OC_META_SENSITIVITY);
    }
    if let Some(v) = one(boost, CAM_META_INT32, 1).map(|e| e.i32_at(0)).filter(|&v| v > 0) {
        (m.boost, m.known) = (v as u32, m.known | OC_META_BOOST);
    }
    if let Some(v) = one(exposure, CAM_META_INT64, 1).map(|e| e.i64_at(0)).filter(|&v| v > 0) {
        (m.exposure_ns, m.known) = (v as u64, m.known | OC_META_EXPOSURE);
    }
    if let Some(v) = one(frame, CAM_META_INT64, 1).map(|e| e.i64_at(0)).filter(|&v| v > 0) {
        (m.frame_ns, m.known) = (v as u64, m.known | OC_META_FRAME_DURATION);
    }
    let milli = |v: f32| (v.is_finite() && v > 0.0 && v < 4_000_000.0).then(|| (v * 1000.0).round() as u32);
    if let Some(v) = one(aperture, CAM_META_FLOAT, 1).and_then(|e| milli(e.f32_at(0))) {
        (m.aperture_milli, m.known) = (v, m.known | OC_META_APERTURE);
    }
    if let Some(v) = one(focal, CAM_META_FLOAT, 1).and_then(|e| milli(e.f32_at(0))) {
        (m.focal_um, m.known) = (v, m.known | OC_META_FOCAL);
    }
    if let Some(e) = one(ae, CAM_META_BYTE, 1).filter(|e| e.data[0] <= 5) {
        (m.ae_state, m.known) = (e.data[0], m.known | OC_META_AE_STATE);
    }
    if let Some(e) = one(af, CAM_META_BYTE, 1).filter(|e| e.data[0] <= 6) {
        (m.af_state, m.known) = (e.data[0], m.known | OC_META_AF_STATE);
    }
    if let Some(e) = one(awb, CAM_META_BYTE, 1).filter(|e| e.data[0] <= 3) {
        (m.awb_state, m.known) = (e.data[0], m.known | OC_META_AWB_STATE);
    }
    if let Some(e) = one(gains, CAM_META_FLOAT, 4) {
        let g: Option<Vec<u32>> = (0..4).map(|i| milli(e.f32_at(i))).collect();
        if let Some(g) = g {
            m.gains_milli.copy_from_slice(&g);
            m.known |= OC_META_GAINS;
        }
    }
    let max = one(range, CAM_META_INT32, 2).map_or(sensitivity_max, |e| e.i32_at(1));
    if max > 0 {
        (m.sensitivity_max, m.known) = (max as u32, m.known | OC_META_SENSITIVITY_MAX);
    }
    let ratio = |e: Option<Entry<'_>>| one(e, CAM_META_FLOAT, 1).map(|e| e.f32_at(0));
    let crop_width = one(crop, CAM_META_INT32, 4).map(|e| e.i32_at(2));
    if let Some(v) = result_zoom_milli(ratio(samsung_zoom), ratio(zoom), crop_width, active_width) {
        (m.zoom_milli, m.known) = (v, m.known | OC_META_ZOOM);
    }
    let id = one(physical, CAM_META_BYTE, 1).and_then(|e| e.data.split(|&b| b == 0).next());
    if let Some(v) =
        id.and_then(|s| std::str::from_utf8(s).ok()).and_then(|s| s.parse::<u32>().ok()).filter(|&v| v <= 254)
    {
        (m.physical, m.known) = (v, m.known | OC_META_PHYSICAL);
    }
    m
}

/// The zoom ratio a frame shows x 1000, from its capture result (2026-12-12: the plug-in assumed the ratio asked four
/// frames after it was sent, which a ramp of the Samsung style breaks): Samsung's own `samsung.android.scaler.zoomRatio`
/// result when there is one (the ratio as the HAL applied it: zm122's `RES:` values lag and smooth the `REQ:` ones, and
/// below 1x CONTROL_ZOOM_RATIO says 1), else CONTROL_ZOOM_RATIO (1 when not given) x the active array's width / the crop
/// region's. None without any of them, or a ratio outside 0.1-1000.
pub fn result_zoom_milli(
    samsung: Option<f32>,
    control: Option<f32>,
    crop_width: Option<i32>,
    active_width: i32,
) -> Option<u32> {
    let ok = |v: f32| v.is_finite() && (0.1..=1000.0).contains(&v);
    let crop = crop_width.filter(|&w| w > 0 && active_width > 0).map(|w| active_width as f32 / w as f32);
    let z = match (samsung.filter(|&v| ok(v)), control, crop) {
        (Some(s), _, _) => s,
        (None, None, None) => return None,
        (None, c, k) => c.unwrap_or(1.0) * k.unwrap_or(1.0),
    };
    ok(z).then(|| (z * 1000.0).round() as u32)
}

/// The capture results of the latest frames (2026-12-11): a frame's picture takes its own request's result, merged
/// from the partial results that came before it; one whose result has not come yet takes the newest result of a frame
/// at most [`RESULT_NEAR`] before it (the AE moves slowly: its values are those of the frame before).
#[derive(Debug)]
pub struct ResultMetas {
    by_frame: [(u32, OcFrameMeta); 64],
    newest: Option<u32>,
}

/// How many frames before a picture's own a result may be and still stand for it.
pub const RESULT_NEAR: u32 = 4;

impl ResultMetas {
    pub const fn new() -> Self {
        const NONE: (u32, OcFrameMeta) = (
            u32::MAX,
            OcFrameMeta {
                magic: 0,
                version: 0,
                bytes: 0,
                known: 0,
                sensitivity: 0,
                boost: 0,
                sensitivity_max: 0,
                exposure_ns: 0,
                frame_ns: 0,
                aperture_milli: 0,
                focal_um: 0,
                cct_k: 0,
                ae_state: 0,
                af_state: 0,
                awb_state: 0,
                reserved: 0,
                gains_milli: [0; 4],
                zoom_milli: 0,
                physical: 0,
            },
        );
        Self { by_frame: [NONE; 64], newest: None }
    }

    /// A (partial) result of `frame`: its values over those its earlier parts gave.
    pub fn put(&mut self, frame: u32, part: &OcFrameMeta) {
        let slot = &mut self.by_frame[(frame % 64) as usize];
        if slot.0 != frame {
            *slot = (frame, OcFrameMeta::new());
        }
        merge_meta(&mut slot.1, part);
        if self.newest.is_none_or(|n| (frame.wrapping_sub(n) as i32) > 0) {
            self.newest = Some(frame);
        }
    }

    /// The result for `frame`'s picture: its own, else the newest within [`RESULT_NEAR`] frames before it without its
    /// zoom and physical camera (those are the frame's own or not known: a ramp moves them each frame; None: none).
    pub fn get(&self, frame: u32) -> Option<OcFrameMeta> {
        let own = self.by_frame[(frame % 64) as usize];
        if own.0 == frame && own.1.known != 0 {
            return Some(own.1);
        }
        (1..=RESULT_NEAR).map(|d| frame.wrapping_sub(d)).find_map(|f| {
            let s = self.by_frame[(f % 64) as usize];
            let mut m = s.1;
            (m.known, m.zoom_milli, m.physical) = (m.known & !(OC_META_ZOOM | OC_META_PHYSICAL), 0, 0);
            (s.0 == f && m.known != 0).then_some(m)
        })
    }
}

impl Default for ResultMetas {
    fn default() -> Self {
        Self::new()
    }
}

/// `part`'s known values over `m`'s.
pub fn merge_meta(m: &mut OcFrameMeta, part: &OcFrameMeta) {
    let k = part.known;
    let take = |bit: u32| k & bit != 0;
    if take(OC_META_SENSITIVITY) {
        m.sensitivity = part.sensitivity;
    }
    if take(OC_META_BOOST) {
        m.boost = part.boost;
    }
    if take(OC_META_SENSITIVITY_MAX) {
        m.sensitivity_max = part.sensitivity_max;
    }
    if take(OC_META_EXPOSURE) {
        m.exposure_ns = part.exposure_ns;
    }
    if take(OC_META_FRAME_DURATION) {
        m.frame_ns = part.frame_ns;
    }
    if take(OC_META_APERTURE) {
        m.aperture_milli = part.aperture_milli;
    }
    if take(OC_META_FOCAL) {
        m.focal_um = part.focal_um;
    }
    if take(OC_META_CCT) {
        m.cct_k = part.cct_k;
    }
    if take(OC_META_AE_STATE) {
        m.ae_state = part.ae_state;
    }
    if take(OC_META_AF_STATE) {
        m.af_state = part.af_state;
    }
    if take(OC_META_AWB_STATE) {
        m.awb_state = part.awb_state;
    }
    if take(OC_META_GAINS) {
        m.gains_milli = part.gains_milli;
    }
    if take(OC_META_ZOOM) {
        m.zoom_milli = part.zoom_milli;
    }
    if take(OC_META_PHYSICAL) {
        m.physical = part.physical;
    }
    m.known |= k;
}

/// LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID (section 26, entry 2): the physical camera a logical camera's result came
/// from, a string.
pub const CAM_TAG_ACTIVE_PHYSICAL_ID: u32 = 0x001a_0002;

/// The physical camera of a logical camera's capture result (None: not a logical camera's, or no such entry).
pub fn active_physical_id(meta: &[u8]) -> Option<String> {
    let e = find(meta, CAM_TAG_ACTIVE_PHYSICAL_ID).ok().filter(|e| e.ty == CAM_META_BYTE)?;
    let id = e.data.split(|&b| b == 0).next()?;
    (!id.is_empty()).then(|| String::from_utf8_lossy(id).into_owned())
}

/// `hal: camera C frame F from physical camera TO (was FROM): G ms after frame F-1 by the sensor's timestamps, Z ms
/// after the zoom to R` (a part left out when not known).
pub fn lens_switch_text(
    camera: &str,
    from: &str,
    to: &str,
    frame: u32,
    gap_ns: Option<u64>,
    since_zoom: Option<(u128, f32)>,
) -> String {
    let gap = gap_ns.map_or(String::new(), |g| {
        format!(": {}.{} ms after frame {} by the sensor's timestamps", g / 1_000_000, g / 100_000 % 10, frame - 1)
    });
    let zoom = since_zoom.map_or(String::new(), |(ms, z)| format!(", {ms} ms after the zoom to {z:.2}"));
    format!("hal: camera {camera} frame {frame} from physical camera {to} (was {from}){gap}{zoom}")
}

/// Whether a sensor interval `gap_ns` after one of `before_ns` is a gap the HAL left (frames it did not make): over 50
/// ms and over 1.75 times the interval before (a low-light frame rate's steady 66 ms is not one).
pub fn sensor_gap(gap_ns: u64, before_ns: u64) -> bool {
    gap_ns > 50_000_000 && before_ns != 0 && gap_ns > before_ns.saturating_mul(7) / 4
}

/// `hal: camera C frame F: G ms after frame F-1 by the sensor's timestamps (the interval before I ms; physical camera
/// P), Z ms after the zoom to R`: a gap in the HAL's own frames (2026-12-11, a lasting tool). The plug-in's hub saw
/// 100-320 ms without a frame at zm120's and zm121's lens changes (its gap line: `the sensor's own 166.6 ms`), while
/// this helper's switch line had 33.3 ms at the change of active physical camera: this line says where, by the
/// sensor's times, the HAL's frames stop and how long after the zoom.
pub fn sensor_gap_text(
    camera: &str,
    physical: &str,
    frame: u32,
    gap_ns: u64,
    before_ns: u64,
    since_zoom: Option<(u128, f32)>,
) -> String {
    let ms = |ns: u64| format!("{}.{}", ns / 1_000_000, ns / 100_000 % 10);
    let zoom = since_zoom.map_or(String::new(), |(ms, z)| format!(", {ms} ms after the zoom to {z:.2}"));
    format!(
        "hal: camera {camera} frame {frame}: {} ms after frame {} by the sensor's timestamps (the interval before {} \
         ms; physical camera {physical}){zoom}",
        ms(gap_ns),
        frame.wrapping_sub(1),
        ms(before_ns)
    )
}

/// The `hal:` line of a stream's first inline result: the tags it has of [`RESULT_TAGS`], those it lacks, and its
/// vendor tags (not read: the colour temperature, if the HAL gives one, is among them).
pub fn result_tags_line(frame: u32, meta: &[u8]) -> String {
    let found = find_many(meta, &RESULT_TAGS);
    let (mut has, mut lacks) = (Vec::new(), Vec::new());
    for (e, name) in found.iter().zip(RESULT_TAG_NAMES) {
        if e.is_some() {
            has.push(name)
        } else {
            lacks.push(name)
        }
    }
    format!(
        "hal: frame {frame}'s capture result gives {} to the guest; lacks {}; {} vendor tags not read (CCT: none, no standard tag)",
        if has.is_empty() { "nothing".to_owned() } else { has.join(", ") },
        if lacks.is_empty() { "nothing".to_owned() } else { lacks.join(", ") },
        vendor_entries(meta)
    )
}

/// The exposure time `bias_milli` milli-EV from the AE's: x 2^(bias/1000), at least 1 us, at most the frame's duration
/// (a longer one would lower the frame rate).
pub fn biased_exposure_ns(ae: AeValues, bias_milli: i32) -> i64 {
    let t = ((ae.exposure_ns as f64) * 2f64.powf(f64::from(bias_milli) / 1000.0)).round() as i64;
    let t = t.max(1000);
    if ae.frame_ns > 0 {
        t.min(ae.frame_ns)
    } else {
        t
    }
}

/// The light's flicker periods an AE's exposure time is put on (2026-12-11, zm104): 10 ms (50 Hz mains, lamps at
/// 100 Hz), then 8.333 ms (60 Hz).
pub const FLICKER_PERIODS_NS: [i64; 2] = [10_000_000, 8_333_333];

/// The lowest sensitivity a biased request is given ([`biased_values`]): the S25 Ultra's sensors start at ISO 50.
pub const BIASED_ISO_FLOOR: i32 = 50;

/// The flicker period the AE's exposure time stands on: a whole number of periods (within 2%), at least one; None
/// when it stands on none (bright light: the AE is under a period, or no flicker to avoid).
pub fn flicker_period_ns(exposure_ns: i64) -> Option<i64> {
    FLICKER_PERIODS_NS.into_iter().find(|&p| {
        let n = (exposure_ns as f64 / p as f64).round();
        n >= 1.0 && ((exposure_ns as f64 - n * p as f64).abs() <= 0.02 * p as f64)
    })
}

/// Whether a negative bias keeps the AE's flicker grid (`ONEIOS_CAMERA_EVM_FLICKER=off`: the time alone, the
/// rollback). Read once.
fn evm_flicker_safe() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("ONEIOS_CAMERA_EVM_FLICKER").is_ok_and(|v| v.trim() == "off"))
}

/// The values of a request exposed at `bias_milli` (2026-12-11, zm104). The time [`biased_exposure_ns`] at the AE's
/// sensitivity, unless the bias is negative and the AE's time stands on a flicker period ([`flicker_period_ns`]):
/// then the time is the whole number of periods at or above it and the sensitivity is lowered by the rest, so the
/// frame takes the same light (time x ISO) without the lamps' bands. zm104: indoors at 30 ms ISO 1502, the EV- frame at
/// 7.5 ms was banded by the 100 Hz lamps and NRF refused the bracket (`FusionRemixStage` -73367 at :1924, its flicker
/// and grey-ghost test against the EV0 frames; the photograph -12780, the Camera app -11800); at 10 ms ISO 1127 it
/// is not. Kept on the time alone when the sensitivity would fall under [`BIASED_ISO_FLOOR`] (bright light), the bias is
/// not negative, or `ONEIOS_CAMERA_EVM_FLICKER=off`.
pub fn biased_values(ae: AeValues, bias_milli: i32) -> AeValues {
    biased_values_with(ae, bias_milli, evm_flicker_safe())
}

fn biased_values_with(ae: AeValues, bias_milli: i32, flicker_safe: bool) -> AeValues {
    let time = biased_exposure_ns(ae, bias_milli);
    let plain = AeValues { exposure_ns: time, ..ae };
    let Some(period) = flicker_period_ns(ae.exposure_ns).filter(|_| flicker_safe && bias_milli < 0) else {
        return plain;
    };
    if time % period == 0 {
        return plain;
    }
    let on_grid = time.div_euclid(period).saturating_add(1).saturating_mul(period);
    if on_grid > ae.exposure_ns || (ae.frame_ns > 0 && on_grid > ae.frame_ns) {
        return plain;
    }
    let iso = (f64::from(ae.iso) * time as f64 / on_grid as f64).round() as i32;
    if iso < BIASED_ISO_FLOOR {
        return plain;
    }
    AeValues { exposure_ns: on_grid, iso, ..ae }
}

/// The settings of a request exposed at `bias_milli`: `normal` (the stream's own settings) with the AE off and the
/// values [`biased_values`] (the AE's frame duration; the time alone changes, or on the lamps' flicker grid the time
/// and the sensitivity, so the frame differs from its neighbours by the bias alone). Also the values put in. None when
/// the settings are not camera_metadata.
pub fn exposure_settings(normal: &[u8], ae: AeValues, bias_milli: i32) -> Option<(Vec<u8>, AeValues)> {
    let manual = biased_values(ae, bias_milli);
    let mut s = normal.to_vec();
    set_u8_one(&mut s, CAM_TAG_AE_MODE, AE_MODE_OFF).ok()?;
    set_i64(&mut s, CAM_TAG_SENSOR_EXPOSURE_TIME, manual.exposure_ns).ok()?;
    set_i32_one(&mut s, CAM_TAG_SENSOR_SENSITIVITY, manual.iso).ok()?;
    if manual.frame_ns > 0 {
        set_i64(&mut s, CAM_TAG_SENSOR_FRAME_DURATION, manual.frame_ns).ok()?;
    }
    Some((s, manual))
}

/// The mean luma of a picture, from every 16th pixel of every 16th row (a 12 MP frame: 47000 samples).
pub fn luma_mean(p: &Yuv<'_>) -> u32 {
    let (mut sum, mut n) = (0u64, 0u64);
    for row in (0..p.height).step_by(16) {
        let line = &p.y[row * p.y_stride..row * p.y_stride + p.width];
        for &v in line.iter().step_by(16) {
            sum += u64::from(v);
            n += 1;
        }
    }
    sum.checked_div(n).unwrap_or(0) as u32
}

/// The luma at or above which a still's sample is one of its lamps ([`still_means`]).
pub const STILL_BRIGHT_Y: u8 = 64;

/// A still's means as the HAL gave it (2026-12-11, zm77 to zm79: the photograph's lamps are green, R and B equal and
/// G twice them, where the preview's are white): Y, Cb, Cr over every 2nd pixel of every 4th row, and over its bright
/// samples (Y at least [`STILL_BRIGHT_Y`], the lamps: 0.2% of the picture) their count, Cb and Cr. Against the
/// plug-in's line of the same frame it says whether the lamps' colour is lost before the guest or in its processing.
pub fn still_means(p: &Yuv<'_>) -> [u32; 6] {
    let (mut sum, mut n, mut bright) = ([0u64; 3], 0u64, [0u64; 3]);
    for row in (0..p.height).step_by(4) {
        let line = &p.y[row * p.y_stride..row * p.y_stride + p.width];
        let c = (row / 2) * p.c_stride;
        for (x, &y) in line.iter().enumerate().step_by(2) {
            let at = c + (x / 2) * p.c_step;
            let (cb, cr) = (u64::from(p.cb[at]), u64::from(p.cr[at]));
            sum = [sum[0] + u64::from(y), sum[1] + cb, sum[2] + cr];
            n += 1;
            if y >= STILL_BRIGHT_Y {
                bright = [bright[0] + 1, bright[1] + cb, bright[2] + cr];
            }
        }
    }
    let mean = |s: u64, n: u64| s.checked_div(n).unwrap_or(0) as u32;
    [
        mean(sum[0], n),
        mean(sum[1], n),
        mean(sum[2], n),
        bright[0] as u32,
        mean(bright[1], bright[0]),
        mean(bright[2], bright[0]),
    ]
}

/// A request sent exposed at a bias: its frame, the bias, the values it asked for and the AE's they came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Biased {
    pub frame: u32,
    pub bias_milli: i32,
    pub manual: AeValues,
    pub ae: AeValues,
}

/// What the next request carries ([`ExposurePlan::next_request`]).
#[derive(Debug, PartialEq, Eq)]
pub enum NextRequest {
    /// the stream's settings as they are (none pending: as the request before)
    As,
    /// the first biased request's settings
    Biased(Vec<u8>, Biased),
    /// a further biased request: the settings of the request before
    Repeat(Biased),
    /// the stream's own settings again, after the biased requests
    Restore(Vec<u8>),
    /// the bias asked for was dropped: no AE values came in time, or the settings are not camera_metadata
    Dropped { bias_milli: i32, waited: u32 },
}

/// How many requests an exposure bias waits for the AE's values of a result before it is dropped (one second at 30 fps).
pub const EXPOSURE_AE_WAIT: u32 = 30;
/// How far around a bias results are read and pictures measured, and how long a biased request is remembered.
pub const EXPOSURE_WINDOW: u32 = 64;

/// The exposure bias of a stream (2026-12-10, Smart HDR's EV- frame): what the guest asked for, the AE's values to
/// derive it from (results are read only while they are needed: until the first, and around an ask), the biased
/// requests in flight.
#[derive(Debug, Default)]
pub struct ExposurePlan {
    /// (bias, frames left, requests waited for the AE's values, settings sent)
    pending: Option<(i32, u32, u32, Option<Biased>)>,
    /// the AE's values of the latest result read and its frame (cleared at an ask: fresh ones are waited for)
    ae: Option<(u32, AeValues)>,
    /// biased requests whose pictures have not come back
    sent: Vec<Biased>,
    /// the frames of the biased requests of the window (their results are not the AE's, whenever they come)
    biased_frames: Vec<u32>,
    /// the next request goes with the stream's own settings again
    restore: bool,
    /// results are read and pictures measured up to this frame
    window_end: u32,
    /// the latest unbiased picture's mean luma and frame (measured in the window)
    luma: Option<(u32, u32)>,
}

impl ExposurePlan {
    /// No bias asked for, nothing measured (a stream's start).
    pub const fn new() -> Self {
        Self {
            pending: None,
            ae: None,
            sent: Vec::new(),
            biased_frames: Vec::new(),
            restore: false,
            window_end: 0,
            luma: None,
        }
    }

    /// The guest asks for `frames` frames at `bias_milli` from the next request (`next_frame`) on.
    pub fn ask(&mut self, bias_milli: i32, frames: u32, next_frame: u32) {
        self.pending = Some((bias_milli, frames.max(1), 0, None));
        self.ae = None;
        self.window_end = next_frame.wrapping_add(EXPOSURE_WINDOW);
    }

    /// Whether the results of `frame` are to be read (the AE's values wanted) and its picture measured.
    pub fn wants(&self, frame: u32) -> bool {
        self.ae.is_none() || self.pending.is_some() || (self.window_end.wrapping_sub(frame) as i32) > 0
    }

    /// Whether the picture of `frame` is measured (its luma, for the biased frame's proof line): around an ask only.
    pub fn measuring(&self, frame: u32) -> bool {
        self.pending.is_some() || (self.window_end.wrapping_sub(frame) as i32) > 0
    }

    /// A result's metadata: the AE's values, unless the frame is one of ours at a bias.
    pub fn result(&mut self, frame: u32, meta: &[u8]) {
        if self.biased_frames.contains(&frame) {
            return;
        }
        if let Some(ae) = result_ae(meta) {
            if self.ae.is_none_or(|(f, _)| (frame.wrapping_sub(f) as i32) >= 0) {
                self.ae = Some((frame, ae));
            }
        }
    }

    /// The settings of request `frame`: `normal` gives the stream's own (torch and zoom included).
    pub fn next_request(&mut self, frame: u32, normal: impl FnOnce() -> Vec<u8>) -> NextRequest {
        if let Some((bias, left, waited, started)) = self.pending {
            let next = match (started, self.ae) {
                (Some(first), _) => {
                    let b = Biased { frame, ..first };
                    (Some(NextRequest::Repeat(b)), b)
                }
                (None, Some((_, ae))) => match exposure_settings(&normal(), ae, bias) {
                    Some((settings, manual)) => {
                        let b = Biased { frame, bias_milli: bias, manual, ae };
                        (Some(NextRequest::Biased(settings, b)), b)
                    }
                    None => {
                        self.pending = None;
                        return NextRequest::Dropped { bias_milli: bias, waited };
                    }
                },
                (None, None) if waited + 1 >= EXPOSURE_AE_WAIT => {
                    self.pending = None;
                    return NextRequest::Dropped { bias_milli: bias, waited: waited + 1 };
                }
                // The request after a biased one goes back to the AE even when the next ask waits (a photograph's
                // stills one after the other, 2026-12-11): else the HAL would repeat the manual settings and their
                // results would pass for the AE's.
                (None, None) => {
                    self.pending = Some((bias, left, waited + 1, None));
                    if std::mem::take(&mut self.restore) {
                        return NextRequest::Restore(normal());
                    }
                    return NextRequest::As;
                }
            };
            let (request, b) = next;
            self.sent.retain(|s| (frame.wrapping_sub(s.frame) as i32) < EXPOSURE_WINDOW as i32);
            self.sent.push(b);
            self.biased_frames.retain(|&f| (frame.wrapping_sub(f) as i32) < EXPOSURE_WINDOW as i32);
            self.biased_frames.push(frame);
            self.pending = (left > 1).then_some((bias, left - 1, waited, Some(b)));
            self.restore = left <= 1;
            return request.unwrap_or(NextRequest::As);
        }
        if std::mem::take(&mut self.restore) {
            return NextRequest::Restore(normal());
        }
        NextRequest::As
    }

    /// A picture of `frame` came back: its exposure (the biased request's values; else the AE's latest, when they are of
    /// a frame near it), and the biased request it was.
    pub fn frame_done(&mut self, frame: u32) -> (Exposure, Option<Biased>) {
        if let Some(i) = self.sent.iter().position(|b| b.frame == frame) {
            let b = self.sent.swap_remove(i);
            let e = Exposure {
                time_ns: b.manual.exposure_ns as u64,
                iso: b.manual.iso as u32,
                bias_milli: b.bias_milli,
                meta: None,
            };
            return (e, Some(b));
        }
        (self.ae_exposure(frame), None)
    }

    /// The AE's latest values as a frame's exposure, when they are of a frame near `frame` (else not known).
    pub fn ae_exposure(&self, frame: u32) -> Exposure {
        match self.ae {
            Some((f, ae)) if frame.abs_diff(f) <= 16 => {
                Exposure { time_ns: ae.exposure_ns as u64, iso: ae.iso as u32, bias_milli: 0, meta: None }
            }
            _ => Exposure::default(),
        }
    }

    /// A measured picture's mean luma: an unbiased one is kept for the comparison; a biased one gives the proof line
    /// (its exposure against the AE's, its luma against the latest unbiased picture's).
    pub fn measured(&mut self, frame: u32, luma: u32, biased: Option<&Biased>) -> Option<String> {
        let Some(b) = biased else {
            self.luma = Some((frame, luma));
            return None;
        };
        let before = match self.luma {
            Some((f, l)) => format!("{l} of frame {f}"),
            None => "no unbiased frame measured".to_owned(),
        };
        let grid = match flicker_period_ns(b.ae.exposure_ns) {
            Some(p) if b.manual.iso != b.ae.iso => format!(" on the lamps' {:.3} ms flicker grid", p as f64 / 1e6),
            _ => String::new(),
        };
        Some(format!(
            "hal: frame {frame} exposed at {:+.2} EV: {:.3} ms ISO {}{grid} (the AE's {:.3} ms ISO {}), luma mean {luma} against {before}",
            f64::from(b.bias_milli) / 1000.0,
            b.manual.exposure_ns as f64 / 1e6,
            b.manual.iso,
            b.ae.exposure_ns as f64 / 1e6,
            b.ae.iso
        ))
    }
}

/// The pictures of the still stream the guest asked for (2026-12-10, a photograph beside the preview, as Android's own
/// camera takes one): asked ones in order, the one armed for the next request (its bias asked of the [`ExposurePlan`]
/// first), and those in flight by their request's frame. One is armed at a time, and only when a still buffer is free.
#[derive(Debug, Default)]
pub struct StillPlan {
    /// (bias, tag) asked, oldest first
    asks: std::collections::VecDeque<(i32, u32)>,
    /// the next still's (bias, tag): it goes with the first request whose settings carry its bias (at once at 0)
    armed: Option<(i32, u32)>,
    /// (frame, tag, the biased request's exposure) of the requests that carry a still
    inflight: Vec<(u32, u32, Option<Exposure>)>,
    /// A still at 0 EV goes manual too, at the AE's values (2026-12-11, zm77 to zm79: at night the HAL's manual frame at
    /// the AE's ISO and a quarter of its time came out twice as bright as its AE frames, so the EV- frame was brighter
    /// than the EV0 ones; taken the same way, the bracket's frames differ by their bias alone). false: under the AE
    /// (`ONEIOS_CAMERA_STILL_EV0=ae`, the rollback).
    pub manual_ev0: bool,
}

/// The most stills asked and not yet sent (an older ask is forgotten for a newer one past it).
pub const STILL_ASKS_MAX: usize = 8;

impl StillPlan {
    pub const fn new() -> Self {
        Self { asks: std::collections::VecDeque::new(), armed: None, inflight: Vec::new(), manual_ev0: true }
    }

    /// The guest asks for one still at `bias_milli` with `tag`.
    pub fn ask(&mut self, bias_milli: i32, tag: u32) {
        if self.asks.len() >= STILL_ASKS_MAX {
            self.asks.pop_front();
        }
        self.asks.push_back((bias_milli, tag));
    }

    /// Whether a still at `bias_milli` is a manual request the exposure plan makes (every one, unless EV0 stills stay
    /// under the AE: [`Self::manual_ev0`]).
    pub fn asks_exposure(&self, bias_milli: i32) -> bool {
        bias_milli != 0 || self.manual_ev0
    }

    /// A plan for a session: EV0 stills manual unless `ONEIOS_CAMERA_STILL_EV0=ae` (read at the open, not per request).
    pub fn for_session() -> Self {
        let ae = std::env::var("ONEIOS_CAMERA_STILL_EV0").is_ok_and(|v| v.trim() == "ae");
        Self { manual_ev0: !ae, ..Self::new() }
    }

    /// Before a request: when none is armed and a still buffer is free, the next still is armed and returned (its bias
    /// is then asked of the exposure plan for one frame when [`Self::asks_exposure`]).
    pub fn arm(&mut self, buffer_free: bool) -> Option<(i32, u32)> {
        if self.armed.is_some() || !buffer_free {
            return None;
        }
        self.armed = self.asks.pop_front();
        self.armed
    }

    /// Request `frame` goes out with `next`: the tag of the still it carries (a still the exposure plan makes with its
    /// request, or with the one after its exposure was dropped; a still at 0 EV under the AE with any request).
    pub fn attach(&mut self, frame: u32, next: &NextRequest) -> Option<u32> {
        let (bias, tag) = self.armed?;
        let exposure = match next {
            NextRequest::Biased(_, b) | NextRequest::Repeat(b) if self.asks_exposure(bias) && b.bias_milli == bias => {
                Some(Exposure {
                    time_ns: b.manual.exposure_ns as u64,
                    iso: b.manual.iso as u32,
                    bias_milli: b.bias_milli,
                    meta: None,
                })
            }
            NextRequest::Dropped { .. } => None,
            _ if !self.asks_exposure(bias) => None,
            _ => return None,
        };
        self.armed = None;
        self.inflight.retain(|&(f, _, _)| (frame.wrapping_sub(f) as i32) < EXPOSURE_WINDOW as i32);
        self.inflight.push((frame, tag, exposure));
        Some(tag)
    }

    /// The request of `frame` could not be sent: its still goes back to the front.
    pub fn unsent(&mut self, frame: u32) {
        if let Some(i) = self.inflight.iter().position(|&(f, _, _)| f == frame) {
            let (_, tag, e) = self.inflight.swap_remove(i);
            self.asks.push_front((e.map_or(0, |e| e.bias_milli), tag));
        }
    }

    /// The still of request `frame` came back: its tag and the biased request's exposure (None: the AE's).
    pub fn done(&mut self, frame: u32) -> Option<(u32, Option<Exposure>)> {
        let i = self.inflight.iter().position(|&(f, _, _)| f == frame)?;
        let (_, tag, e) = self.inflight.swap_remove(i);
        Some((tag, e))
    }

    /// Stills in flight.
    pub fn inflight(&self) -> usize {
        self.inflight.len()
    }
}

#[cfg(target_os = "android")]
pub use ffi::{restore_cameraserver, HalBackend};

#[cfg(target_os = "android")]
mod ffi;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn preview_retry_only_matches_explicit_hal_configuration_refusal() {
        for status in [1, 4] {
            assert!(preview_configuration_refused(CallFailure::Service { exception: -8, status }));
        }
        for status in [0, 2, 3, 5, 6] {
            assert!(!preview_configuration_refused(CallFailure::Service { exception: -8, status }));
        }
        for status in [1, 4] {
            assert!(!preview_configuration_refused(CallFailure::Service { exception: -1, status }));
        }
        assert!(!preview_configuration_refused(CallFailure::Transport));
    }

    /// A parcel of 4-byte words in memory: i32 one word, i64 two, a bool a word, a string or byte array its length
    /// and its bytes padded to a word, a descriptor a word.
    #[derive(Default)]
    pub struct Fake {
        pub data: Vec<u8>,
        pub at: usize,
    }

    impl Fake {
        fn put(&mut self, bytes: &[u8]) {
            let padded = bytes.len().div_ceil(4) * 4;
            if self.data.len() < self.at + padded {
                self.data.resize(self.at + padded, 0);
            }
            self.data[self.at..self.at + bytes.len()].copy_from_slice(bytes);
            self.at += padded;
        }
        fn take(&mut self, n: usize) -> Option<&[u8]> {
            let padded = n.div_ceil(4) * 4;
            if self.at + padded > self.data.len() {
                return None;
            }
            let at = self.at;
            self.at += padded;
            Some(&self.data[at..at + n])
        }
        /// Back to the start, for reading what was written.
        pub fn rewind(&mut self) -> &mut Self {
            self.at = 0;
            self
        }
    }

    impl Parcel for Fake {
        fn position(&mut self) -> i32 {
            self.at as i32
        }
        fn set_position(&mut self, at: i32) -> bool {
            if at < 0 || at as usize > self.data.len() {
                return false;
            }
            self.at = at as usize;
            true
        }
        fn write_i32(&mut self, v: i32) {
            self.put(&v.to_le_bytes())
        }
        fn write_i64(&mut self, v: i64) {
            self.put(&v.to_le_bytes())
        }
        fn write_bool(&mut self, v: bool) {
            self.write_i32(i32::from(v))
        }
        fn write_string(&mut self, s: &str) {
            self.write_i32(s.len() as i32);
            self.put(s.as_bytes())
        }
        fn write_bytes(&mut self, b: &[u8]) {
            self.write_i32(b.len() as i32);
            self.put(b)
        }
        fn write_i32_array(&mut self, a: &[i32]) {
            self.write_i32(a.len() as i32);
            for &v in a {
                self.write_i32(v);
            }
        }
        fn write_fd(&mut self, fd: i32) {
            self.write_i32(fd)
        }
        fn read_i32(&mut self) -> Option<i32> {
            self.take(4).map(|b| i32::from_le_bytes(b.try_into().unwrap()))
        }
        fn read_i64(&mut self) -> Option<i64> {
            self.take(8).map(|b| i64::from_le_bytes(b.try_into().unwrap()))
        }
        fn read_bool(&mut self) -> Option<bool> {
            self.read_i32().map(|v| v != 0)
        }
        fn read_string(&mut self) -> Option<String> {
            let n = self.read_i32()?;
            if n < 0 {
                return Some(String::new());
            }
            if n > 256 {
                return None;
            }
            self.take(n as usize).map(|b| String::from_utf8_lossy(b).into_owned())
        }
        fn read_bytes(&mut self) -> Option<Vec<u8>> {
            let n = usize::try_from(self.read_i32()?).ok()?;
            self.take(n).map(<[u8]>::to_vec)
        }
        fn read_fd(&mut self) -> Option<i32> {
            self.read_i32()
        }
    }

    #[test]
    fn parcelables_carry_their_size() {
        let mut p = Fake::default();
        let s = put_begin(&mut p);
        p.write_i64(7);
        put_end(&mut p, s);
        p.write_i32(99);
        p.rewind();
        let end = get_begin(&mut p).unwrap();
        assert_eq!(end, 4 + 4 + 8); // the size counts itself
        assert!(p.set_position(end));
        assert_eq!(p.read_i32(), Some(99));
        // null, and a size that is no size
        let mut p = Fake::default();
        p.write_i32(0);
        p.write_i32(1);
        p.write_i32(2);
        p.rewind();
        assert_eq!(get_begin(&mut p), None);
        assert_eq!(get_begin(&mut p), None);
    }

    #[test]
    fn the_configuration() {
        let mut p = Fake::default();
        write_configuration(&mut p, 1280, 720);
        p.rewind();
        let config_end = get_begin(&mut p).unwrap();
        assert_eq!(p.read_i32(), Some(1)); // one stream
        let stream_end = get_begin(&mut p).unwrap();
        let ints: Vec<_> = (0..5).map(|_| p.read_i32().unwrap()).collect();
        assert_eq!(ints, [0, 0, 1280, 720, 0x23]);
        assert_eq!(p.read_i64(), Some(3)); // CPU_READ_OFTEN
        assert_eq!(p.read_i32(), Some(DATASPACE_JFIF));
        assert!(p.set_position(stream_end));
        assert_eq!(p.read_i32(), Some(0)); // NORMAL_MODE
        assert_eq!(get_metadata(&mut p), Some(Vec::new()));
        assert_eq!((p.read_i32(), p.read_bool(), p.read_i64()), (Some(0), Some(false), Some(0)));
        assert_eq!(p.position(), config_end);
    }

    #[test]
    fn lens_guard() {
        use crate::meta::tests::Builder;
        // the galaxy-s25-ultra row's lenses; a broken or unordered value, `0` or nothing: none
        let lenses = parse_guard_lenses("3x:3.2:0.40:3.8,5x:5.5:0.80:4.0");
        assert_eq!(lenses.len(), 2);
        assert_eq!((lenses[0].name.as_str(), lenses[0].cap, lenses[1].min_focus_m), ("3x", 3.2, 0.8));
        for bad in ["", "0", "off", "3x:3.2:0.4", "3x:3.2:0.4:x", "5x:5.5:0.8:4,3x:3.2:0.4:3.8", ":3.2:0.4:3.8"] {
            assert!(parse_guard_lenses(bad).is_empty(), "{bad}");
        }
        // the subject's distance: 1 / the focus distance (diopters), none at infinity
        let focus = |d: f32| result_focus_m(&Builder::new().f32s(CAM_TAG_LENS_FOCUS_DISTANCE, &[d]).finish());
        assert!((focus(3.7).unwrap() - 0.27).abs() < 0.01);
        assert_eq!(focus(0.0), None);
        assert_eq!(result_focus_m(&Builder::new().i32s(CAM_TAG_SENSOR_SENSITIVITY, &[100]).finish()), None);
        assert_eq!((guard_current(&lenses, 1.0), guard_current(&lenses, 3.25), guard_current(&lenses, 4.3)), (0, 0, 1));
        assert_eq!(guard_current(&lenses, 9.0), 2);

        // zm141: the plant at 0.27 m, the wide at ISO 400: the 3x kept out after ENTER_FRAMES frames, 4.3x asked gets
        // the wide at 3.2x; a single frame's other distance changes nothing
        let mut g = LensGuard::new();
        assert_eq!(g.capped(&lenses, 4.3), 4.3);
        for _ in 1..LensGuard::ENTER_FRAMES {
            assert_eq!(g.frame(&lenses, 0, Some(0.27), 400), None);
        }
        let c = g.frame(&lenses, 0, Some(0.27), 400).unwrap();
        assert_eq!((c.blocked, c.cap, c.why), (Some(0), Some(3.2), Some(GuardWhy::Near(0.27))));
        assert_eq!((g.capped(&lenses, 4.3), g.capped(&lenses, 2.0), g.capped(&lenses, 9.0)), (3.2, 2.0, 3.2));
        let line = guard_line(&lenses, &c, 4.3);
        assert!(line.starts_with("lens: kept the wide at 4.30x (the HAL given 3.20x"), "{line}");
        assert!(
            line.contains("subject at 0.27 m (3.70 D, the frame's focus distance), the 3x focuses from 0.40 m"),
            "{line}"
        );
        // the state a capped zoom's line is said from (zm142: a lens button after the change said nothing)
        assert_eq!(g.state(&lenses), c);
        assert_eq!(guard_line(&lenses, &g.state(&lenses), 4.0), guard_line(&lenses, &c, 4.0));
        // the one line at the first open: armed, or off and why
        let armed = guard_armed_line(&lenses, Some("3x:3.2:0.40:3.8,5x:5.5:0.80:4.0"));
        assert!(armed.starts_with("lens guard: keeps out the 3x (the HAL given at most 3.20x) while the subject is nearer than 0.40 m or it would need over ISO 3200 (3.8 times the wide's), the 5x (the HAL given at most 5.50x)"), "{armed}");
        assert!(guard_armed_line(&[], None).starts_with("lens guard: off (ONEIOS_CAMERA_LENS_GUARD not set"));
        assert!(guard_armed_line(&[], Some("0")).contains("camera-lens-guard=0"));
        assert!(guard_armed_line(&[], Some("3x:2")).contains("does not parse"));
        assert_eq!(g.frame(&lenses, 0, Some(2.0), 400), None);
        // just past the 3x's nearest focus: still kept out (HYSTERESIS: 0.50 m)
        for _ in 0..40 {
            assert_eq!(g.frame(&lenses, 0, Some(0.45), 400), None);
        }
        // at 0.6 m the 3x serves, the 5x (0.80 m) not: after CLEAR_FRAMES the cap is the 5x's
        for _ in 1..LensGuard::CLEAR_FRAMES {
            assert_eq!(g.frame(&lenses, 0, Some(0.6), 400), None);
        }
        let c = g.frame(&lenses, 0, Some(0.6), 400).unwrap();
        assert_eq!((c.blocked, c.cap), (Some(1), Some(5.5)));
        assert!(guard_line(&lenses, &c, 9.0).starts_with("lens: kept the 3x at 9.00x (the HAL given 5.50x"));
        assert_eq!(g.capped(&lenses, 4.3), 4.3);
        // far away: all free again; the line names the last reason
        for _ in 1..LensGuard::CLEAR_FRAMES {
            assert_eq!(g.frame(&lenses, 1, Some(3.0), 400), None);
        }
        let c = g.frame(&lenses, 1, Some(3.0), 400).unwrap();
        assert_eq!((c.blocked, c.cap), (None, None));
        assert!(guard_line(&lenses, &c, 4.3).starts_with("lens: the HAL's lenses free again at 4.30x"));
        // on the 3x with its focus pinned at its nearest (the subject nearer than it can focus): the 3x kept out
        let mut g = LensGuard::new();
        for _ in 1..LensGuard::ENTER_FRAMES {
            assert_eq!(g.frame(&lenses, 1, Some(0.41), 400), None);
        }
        assert_eq!(g.frame(&lenses, 1, Some(0.41), 400).map(|c| c.blocked), Some(Some(0)));
        // dark: the wide at ISO 1000 (the 3x would need 3800): kept out without a focus distance; at ISO 400 free
        let mut g = LensGuard::new();
        let mut last = None;
        for _ in 0..LensGuard::ENTER_FRAMES {
            last = g.frame(&lenses, 0, None, 1000);
        }
        let c = last.unwrap();
        assert_eq!((c.blocked, c.why), (Some(0), Some(GuardWhy::Dark(1000, 3800))));
        assert!(guard_line(&lenses, &c, 4.3).contains("ISO 1000 here, the 3x would need 3800 (over 3200)"));
        // the ultra-wide's frames (below 1x) are not read: its ISO 1510 would keep the 3x out (5738 over 3200)
        assert!(!guard_reads(0.6) && !guard_reads(0.99) && guard_reads(1.0) && guard_reads(2.9) && guard_reads(8.6));
        // LIGHT 0 (zm143-zm171: the room at ISO 1700-3000 kept the telephotos out of every boot): no light rule, the
        // near rule stays; on the 5x at its ceiling (ISO 4922) nothing is kept out either
        let any = parse_guard_lenses("3x:2.9:0.40:0,5x:4.9:0.80:0");
        assert_eq!((any.len(), any[0].light, any[1].light), (2, 0.0, 0.0));
        assert!(parse_guard_lenses("3x:2.9:0.40:-1").is_empty());
        let mut g = LensGuard::new();
        for (current, iso) in [(0, 2968), (1, 2089), (2, 4922)] {
            for _ in 0..30 {
                assert_eq!(g.frame(&any, current, None, iso), None);
            }
        }
        assert_eq!(g.capped(&any, 8.6), 8.6);
        for _ in 1..LensGuard::ENTER_FRAMES {
            assert_eq!(g.frame(&any, 0, Some(0.27), 2968), None);
        }
        assert_eq!(
            g.frame(&any, 0, Some(0.27), 2968).map(|c| (c.blocked, c.why)),
            Some((Some(0), Some(GuardWhy::Near(0.27))))
        );
        let armed = guard_armed_line(&any, Some("3x:2.9:0.40:0,5x:4.9:0.80:0"));
        assert!(armed.contains("the 3x (the HAL given at most 2.90x) while the subject is nearer than 0.40 m (in any light: LIGHT 0), the 5x"), "{armed}");
        // one lens with the light rule, the other without: on the 5x (no factor of its own) the 3x is not judged dark
        let mixed = parse_guard_lenses("3x:2.9:0.40:3.8,5x:4.9:0.80:0");
        let mut g = LensGuard::new();
        for _ in 0..30 {
            assert_eq!(g.frame(&mixed, 2, None, 4922), None);
        }
        // no lenses (another phone, or camera-lens-guard=0): nothing capped, nothing said
        let mut g = LensGuard::new();
        for _ in 0..30 {
            assert_eq!(g.frame(&[], 0, Some(0.2), 6400), None);
        }
        assert_eq!(g.capped(&[], 4.3), 4.3);
    }

    #[test]
    fn zoom_ramps() {
        // a lens button's jump climbs geometrically and ends on the ratio asked
        let mut r = ZoomRamp::new(0.6, 4.3, 4).unwrap();
        let steps: Vec<f32> = std::iter::from_fn(|| r.next_ratio()).collect();
        assert_eq!(steps.len(), 4);
        assert!(steps.windows(2).all(|w| w[1] > w[0]), "{steps:?}");
        assert!((steps[1] - (0.6f32 * 4.3).sqrt()).abs() < 1e-3, "{steps:?}");
        assert_eq!(steps[3], 4.3);
        // down as well; a pinch's step, one step, or a bad ratio: none
        let mut down = ZoomRamp::new(3.0, 1.0, 2).unwrap();
        assert_eq!((down.next_ratio().map(|z| (z * 100.0).round()), down.next_ratio()), (Some(173.0), Some(1.0)));
        assert_eq!(ZoomRamp::new(1.0, 1.2, 8), None);
        assert_eq!(ZoomRamp::new(0.6, 4.3, 1), None);
        assert_eq!(ZoomRamp::new(0.0, 4.3, 8), None);
        // a ramp cut in by another starts the new one where the HAL is (zm127: 0.6x -> 6.09x then 4.30x)
        let mut cut = ZoomRamp::new(0.6, 6.0, 4).unwrap();
        assert_eq!(cut.current(), 0.6);
        cut.next_ratio();
        // eased: a quarter of the way is (1 - cos(pi/4)) / 2 of the log of the jump
        let quarter = (1.0 - (std::f32::consts::PI / 4.0).cos()) / 2.0;
        assert!((cut.current() - 0.6 * 10f32.powf(quarter)).abs() < 1e-3);
        cut.back();
        assert_eq!(cut.current(), 0.6);
    }

    #[test]
    fn zoom_override_entry() {
        let mut m = crate::meta::tests::Builder::new().i32s(CAM_TAG_SENSOR_SENSITIVITY, &[100]).finish();
        assert!(put_zoom_override(&mut m, true));
        assert_eq!(find(&m, CAM_TAG_SETTINGS_OVERRIDE).unwrap().i32_at(0), SETTINGS_OVERRIDE_ZOOM);
        assert!(put_zoom_override(&mut m, false));
        assert_eq!(find(&m, CAM_TAG_SETTINGS_OVERRIDE).unwrap().i32_at(0), 0);
    }

    #[test]
    fn vendor_tags() {
        let mut p = Fake::default();
        p.write_i32(2); // sections
        for (section, tags) in [
            ("samsung.android.control", &[(0x8000_0001i64, "multiAfMode")][..]),
            ("samsung.android.lens", &[(0x8001_0000, "zoomTransition"), (0x8001_0001, "info.focalLength")][..]),
        ] {
            let s = put_begin(&mut p);
            p.write_string(section);
            p.write_i32(tags.len() as i32);
            for &(id, name) in tags {
                let t = put_begin(&mut p);
                p.write_i32(id as i32);
                p.write_string(name);
                p.write_i32(1); // tagType INT32
                put_end(&mut p, t);
            }
            put_end(&mut p, s);
        }
        p.set_position(0);
        let tags = read_vendor_tags(&mut p);
        assert_eq!(tags.len(), 3);
        assert_eq!(
            tags[1],
            VendorTag {
                section: "samsung.android.lens".into(),
                id: 0x8001_0000,
                name: "zoomTransition".into(),
                ty: 1,
                bytes: 32, // the size, the id (an int32), the name (14 bytes and a length in this fake parcel), the type
            }
        );
        let lines = vendor_tag_lines(&tags, false, 8);
        assert!(lines[0].contains("3 in 2 sections; 3 of the lens switch's words listed"), "{lines:?}");
        assert!(lines[1].contains("samsung.android.lens.zoomTransition 0x80010000:i"), "{lines:?}");
        assert_eq!(vendor_tag_lines(&tags, true, 2).len(), 3);
        assert_eq!(lens_sections(&tags), vec![0x8000, 0x8001]);
        // zm119: a provider that gives no names says so and lists the ids
        let unnamed: Vec<VendorTag> = tags.iter().map(|t| VendorTag { name: String::new(), ..t.clone() }).collect();
        let lines = vendor_tag_lines(&unnamed, false, 8);
        assert!(lines[0].contains("3 without a name") && lines[1].contains("samsung.android.lens.? 0x80010000:i"));
    }

    #[test]
    fn vendor_settings_from_the_session_config() {
        use crate::meta::tests::Builder;
        let sets = parse_vendor_sets("0x810f0000:i:1, 0x80f10002:b:3,0x80f10003:f:1.5").unwrap();
        assert_eq!(sets.len(), 3);
        assert_eq!(sets[0], VendorSet { tag: 0x810f_0000, ty: CAM_META_INT32, value: 1i32.to_ne_bytes().to_vec() });
        assert_eq!(parse_vendor_sets("").unwrap(), vec![]);
        for bad in ["0x10034:i:1", "810f0000:i:1", "0x810f0000:x:1", "0x810f0000:b:300", "0x810f0000:i"] {
            assert!(parse_vendor_sets(bad).is_err(), "{bad}");
        }
        let mut settings = Builder::new().i32s(0x810f_0000, &[0]).finish();
        let put = put_vendor_sets(&mut settings, &sets);
        assert_eq!(put, (3, 0));
        assert_eq!(find(&settings, 0x810f_0000).unwrap().i32_at(0), 1);
        assert_eq!(template_vendor_line(&settings, &[0x80f1]).as_deref(), Some("0x80f10002=3 0x80f10003=1.5"));
        assert_eq!(template_vendor_line(&settings, &[0x8123]), None);
        let text = vendor_sets_text(&Ok(sets), put);
        assert!(text.starts_with("0x810f0000=1 0x80f10002=3 0x80f10003=1.5 in every request, 0 refused"), "{text}");
        // a tag the template has with another type is refused, not changed
        let mut settings = Builder::new().i32s(0x810f_0000, &[0]).finish();
        let wrong = parse_vendor_sets("0x810f0000:b:1").unwrap();
        assert_eq!(put_vendor_sets(&mut settings, &wrong), (0, 1));
    }

    #[test]
    fn requests_in_flight() {
        // the HAL's bound unless capped; a cap never goes above it nor under 2; high speed keeps the HAL's
        assert_eq!(inflight_for(7, false, None), 7);
        assert_eq!(inflight_for(7, false, Some(3)), 3);
        assert_eq!(inflight_for(7, false, Some(1)), 2);
        assert_eq!(inflight_for(7, false, Some(12)), 7);
        assert_eq!(inflight_for(7, false, Some(0)), 7);
        assert_eq!(inflight_for(8, true, Some(3)), 8);
        assert_eq!(inflight_for(0, false, None), 1);
    }

    #[test]
    fn the_lens_switch_line() {
        use crate::meta::tests::Builder;
        // a logical camera's result names its physical camera (S25 Ultra: logical 0 over 2, 0, 6, 7)
        let r =
            Builder::new().i32s(CAM_TAG_SENSOR_SENSITIVITY, &[100]).bytes(CAM_TAG_ACTIVE_PHYSICAL_ID, b"6\0").finish();
        assert_eq!(active_physical_id(&r).as_deref(), Some("6"));
        assert_eq!(active_physical_id(&Builder::new().i32s(CAM_TAG_SENSOR_SENSITIVITY, &[100]).finish()), None);
        assert_eq!(active_physical_id(&Builder::new().bytes(CAM_TAG_ACTIVE_PHYSICAL_ID, b"\0").finish()), None);
        assert_eq!(
            lens_switch_text("0", "2", "6", 412, Some(151_300_000), Some((180, 3.0))),
            "hal: camera 0 frame 412 from physical camera 6 (was 2): 151.3 ms after frame 411 by the sensor's \
             timestamps, 180 ms after the zoom to 3.00"
        );
        assert_eq!(
            lens_switch_text("0", "6", "2", 9, None, None),
            "hal: camera 0 frame 9 from physical camera 2 (was 6)"
        );
    }

    #[test]
    fn a_still_stream_beside_the_preview() {
        // 2026-12-10: two outputs, the still one id 1 at its own size, YCbCr the CPU reads
        let mut p = Fake::default();
        write_session_configuration(&mut p, 1920, 1440, "", None, Some((4080, 3060)));
        p.rewind();
        let config_end = get_begin(&mut p).unwrap();
        assert_eq!(p.read_i32(), Some(2));
        for (id, w, h) in [(0, 1920, 1440), (STILL_STREAM, 4080, 3060)] {
            let end = get_begin(&mut p).unwrap();
            let ints: Vec<_> = (0..5).map(|_| p.read_i32().unwrap()).collect();
            assert_eq!(ints, [id, 0, w, h, FORMAT_YCBCR_420_888]);
            assert!(p.set_position(end));
        }
        assert_eq!(p.read_i32(), Some(0)); // NORMAL_MODE
        assert_eq!(get_metadata(&mut p), Some(Vec::new()));
        p.read_i32();
        p.read_bool();
        p.read_i64();
        assert_eq!(p.position(), config_end);

        // a still request: the stream's buffer and the still's, the settings once
        let mut p = Fake::default();
        let ours = RequestBuffer::Ours { id: 2, handle: None };
        write_still_request(&mut p, 40, &[1, 2], ours, RequestBuffer::Ours { id: 9, handle: None });
        p.rewind();
        assert_eq!(p.read_i32(), Some(1));
        let end = get_begin(&mut p).unwrap();
        assert_eq!((p.read_i32(), p.read_i64()), (Some(40), Some(0)));
        assert_eq!(get_metadata(&mut p), Some(vec![1, 2]));
        assert!(skip_parcelable(&mut p)); // no input buffer
        assert_eq!((p.read_i32(), p.read_i32(), p.read_i32()), (Some(0), Some(0), Some(2)));
        for (stream, id) in [(0, 2), (STILL_STREAM, 9)] {
            let b = get_begin(&mut p).unwrap();
            assert_eq!((p.read_i32(), p.read_i64()), (Some(stream), Some(id)));
            assert!(p.set_position(b));
        }
        assert_eq!(p.read_i32(), Some(0)); // no physical settings
        assert!(p.set_position(end));
        assert_eq!(p.read_i32(), Some(0)); // no caches to remove

        // the HAL's own buffer management: the still stream gets only the still's buffers
        let mut buffers = [
            BufferState::default(),
            BufferState { stream: STILL_STREAM, ..Default::default() },
            BufferState { held: true, stream: STILL_STREAM, ..Default::default() },
        ];
        let mut out = Fake::default();
        write_buffer_replies(&mut out, &[(STILL_STREAM, 1), (5, 1)], true, &mut buffers, |_| None);
        assert!(!buffers[0].held && buffers[1].held);
        out.rewind();
        assert_eq!((out.read_i32(), out.read_i32()), (Some(1), Some(2))); // FAILED_PARTIAL: stream 5 is none of ours
        get_begin(&mut out).unwrap();
        assert_eq!(
            (out.read_i32(), out.read_i32(), out.read_i32(), out.read_i32()),
            (Some(1), Some(1), Some(1), Some(1))
        );
        get_begin(&mut out).unwrap();
        assert_eq!((out.read_i32(), out.read_i64()), (Some(STILL_STREAM), Some(2)));

        // configureStreams' answer for both
        let mut p = Fake::default();
        p.write_i32(2);
        for (id, max) in [(0, 6), (STILL_STREAM, 2)] {
            let s = put_begin(&mut p);
            p.write_i32(id);
            p.write_i32(0x23);
            p.write_i64(0);
            p.write_i64(3);
            p.write_i32(max);
            p.write_i32(0);
            p.write_string("");
            p.write_bool(false);
            p.write_bool(false);
            put_end(&mut p, s);
        }
        p.rewind();
        let streams = read_hal_streams(&mut p).unwrap();
        assert_eq!(streams.iter().map(|(id, s)| (*id, s.max_buffers)).collect::<Vec<_>>(), [(0, 6), (1, 2)]);
        p.rewind();
        assert!(read_hal_stream(&mut p).is_none()); // not one stream
    }

    #[test]
    fn a_high_speed_configuration_and_batch() {
        let mut p = Fake::default();
        write_session_configuration(&mut p, 1920, 1080, "", Some(&[7, 8, 9]), Some((4000, 3000)));
        p.rewind();
        let config_end = get_begin(&mut p).unwrap();
        assert_eq!(p.read_i32(), Some(1));
        let stream_end = get_begin(&mut p).unwrap();
        let ints: Vec<_> = (0..5).map(|_| p.read_i32().unwrap()).collect();
        assert_eq!(ints, [0, 0, 1920, 1080, FORMAT_IMPLEMENTATION_DEFINED]);
        assert_eq!(p.read_i64(), Some(USAGE_VIDEO_ENCODER | USAGE_CPU_READ_OFTEN));
        assert_eq!(p.read_i32(), Some(DATASPACE_BT709));
        assert!(p.set_position(stream_end));
        assert_eq!(p.read_i32(), Some(OPERATION_MODE_CONSTRAINED_HIGH_SPEED));
        assert_eq!(get_metadata(&mut p), Some(vec![7, 8, 9]));
        assert_eq!((p.read_i32(), p.read_bool(), p.read_i64()), (Some(0), Some(false), Some(0)));
        assert_eq!(p.position(), config_end);

        // a batch of four: four requests in one call, the settings with the first
        let mut p = Fake::default();
        let requests: Vec<(u32, &[u8], RequestBuffer<'_>)> = (0..4)
            .map(|i| {
                (
                    10 + i,
                    if i == 0 { &[1u8, 2][..] } else { &[][..] },
                    RequestBuffer::Ours { id: i64::from(i) + 1, handle: None },
                )
            })
            .collect();
        write_requests(&mut p, &requests);
        p.rewind();
        assert_eq!(p.read_i32(), Some(4));
        for i in 0..4 {
            let end = get_begin(&mut p).unwrap();
            assert_eq!((p.read_i32(), p.read_i64()), (Some(10 + i), Some(0)));
            assert_eq!(get_metadata(&mut p), Some(if i == 0 { vec![1, 2] } else { Vec::new() }));
            assert!(p.set_position(end));
        }
        assert_eq!(p.read_i32(), Some(0)); // no caches to remove
    }

    #[test]
    fn a_request() {
        let handle = NativeHandle { fds: vec![5, 6], ints: vec![1, 2, 3] };
        let mut p = Fake::default();
        write_request(&mut p, 9, &[1, 2, 3, 4, 5], RequestBuffer::Ours { id: 3, handle: Some(&handle) });
        p.rewind();
        assert_eq!(p.read_i32(), Some(1));
        let end = get_begin(&mut p).unwrap();
        assert_eq!((p.read_i32(), p.read_i64()), (Some(9), Some(0)));
        assert_eq!(get_metadata(&mut p), Some(vec![1, 2, 3, 4, 5]));
        assert!(skip_parcelable(&mut p)); // no input buffer
        assert_eq!((p.read_i32(), p.read_i32(), p.read_i32()), (Some(0), Some(0), Some(1)));
        // the output buffer: stream 0, id 3, its handle
        get_begin(&mut p).unwrap();
        assert_eq!((p.read_i32(), p.read_i64()), (Some(0), Some(3)));
        get_begin(&mut p).unwrap();
        assert_eq!((p.read_i32(), p.read_fd(), p.read_fd()), (Some(2), Some(5), Some(6)));
        assert_eq!((p.read_i32(), p.read_i32(), p.read_i32(), p.read_i32()), (Some(3), Some(1), Some(2), Some(3)));
        assert!(p.set_position(end));
        assert_eq!(p.read_i32(), Some(0)); // no caches to remove
    }

    /// A StreamBuffer as the HAL writes one back: stream 0, `id`, no handle, `status`, no fences.
    fn returned_buffer(p: &mut Fake, id: i64, status: i32) {
        let s = put_begin(p);
        p.write_i32(0);
        p.write_i64(id);
        put_handle(p, None);
        p.write_i32(status);
        put_handle(p, None);
        put_handle(p, None);
        put_end(p, s);
    }

    #[test]
    fn results_and_returns() {
        let mut p = Fake::default();
        p.write_i32(2); // two results
        for (frame, ids) in [(4, vec![(1, 0), (2, 1)]), (5, vec![(3, 0)])] {
            let s = put_begin(&mut p);
            p.write_i32(frame);
            p.write_i64(0);
            put_metadata(&mut p, &[0; 6]);
            p.write_i32(ids.len() as i32);
            for (id, status) in ids {
                returned_buffer(&mut p, id, status);
            }
            p.write_i32(77); // a later field, skipped by the size
            put_end(&mut p, s);
        }
        let mut got = Vec::new();
        read_results(p.rewind(), false, &mut |_, _, _| {}, &mut |r| got.push(r));
        let r = |id, frame, picture| Returned { id, frame, picture, result: true };
        assert_eq!(got, [r(1, 4, true), r(2, 4, false), r(3, 5, true)]);
        // The same with the metadata read: each result's frame, fmq size and bytes first, then the same buffers.
        let (mut got, mut metas) = (Vec::new(), Vec::new());
        read_results(p.rewind(), true, &mut |f, fmq, m| metas.push((f, fmq, m.to_vec())), &mut |r| got.push(r));
        assert_eq!(got, [r(1, 4, true), r(2, 4, false), r(3, 5, true)]);
        assert_eq!(metas, [(4, 0, vec![0; 6]), (5, 0, vec![0; 6])]);
        let mut p = Fake::default();
        p.write_i32(1);
        returned_buffer(&mut p, 2, 0);
        let mut got = Vec::new();
        read_returned(p.rewind(), &mut |r| got.push(r));
        assert_eq!(got, [Returned { id: 2, frame: 0, picture: false, result: false }]);
    }

    #[test]
    fn notify_messages() {
        let mut p = Fake::default();
        p.write_i32(3);
        // a shutter, an error, an unknown tag
        for (tag, fields) in [(1, vec![12i64]), (0, vec![]), (7, vec![])] {
            p.write_i32(1);
            p.write_i32(tag);
            let s = put_begin(&mut p);
            p.write_i32(12); // frame
            if tag == 1 {
                p.write_i64(fields[0] * 1000);
                p.write_i64(0);
            } else {
                p.write_i32(0);
                p.write_i32(1); // a device error
            }
            put_end(&mut p, s);
        }
        let got = read_notify(p.rewind());
        assert_eq!(got, [Notify::Shutter { frame: 12, time: 12000 }, Notify::Error { frame: 12, code: 1 }]);
    }

    #[test]
    fn buffers_asked_for() {
        let mut p = Fake::default();
        p.write_i32(2);
        for (stream, wanted) in [(0, 2), (1, 1)] {
            let s = put_begin(&mut p);
            p.write_i32(stream);
            p.write_i32(wanted);
            put_end(&mut p, s);
        }
        let requests = read_buffer_requests(p.rewind());
        assert_eq!(requests, [(0, 2), (1, 1)]);
        let handle = NativeHandle { fds: vec![9], ints: vec![] };
        let mut buffers = [
            BufferState { held: true, sent: true, ..Default::default() },
            BufferState::default(),
            BufferState { held: false, sent: true, ..Default::default() },
        ];
        let mut out = Fake::default();
        write_buffer_replies(&mut out, &requests, true, &mut buffers, |_| Some(&handle));
        assert!(buffers.iter().all(|b| b.held && b.sent));
        out.rewind();
        assert_eq!((out.read_i32(), out.read_i32()), (Some(1), Some(2))); // FAILED_PARTIAL, two answers
        get_begin(&mut out).unwrap();
        assert_eq!(
            (out.read_i32(), out.read_i32(), out.read_i32(), out.read_i32()),
            (Some(0), Some(1), Some(1), Some(2))
        );
        // buffer 2 (index 1) with its handle, buffer 3 known already
        get_begin(&mut out).unwrap();
        assert_eq!((out.read_i32(), out.read_i64()), (Some(0), Some(2)));
        get_begin(&mut out).unwrap();
        assert_eq!((out.read_i32(), out.read_fd()), (Some(1), Some(9)));
        // Not running: every answer is STREAM_DISCONNECTED.
        let mut out = Fake::default();
        write_buffer_replies(&mut out, &[(0, 1)], false, &mut [BufferState::default()], |_| None);
        out.rewind();
        out.read_i32();
        out.read_i32();
        get_begin(&mut out).unwrap();
        assert_eq!(
            (out.read_i32(), out.read_i32(), out.read_i32(), out.read_i32()),
            (Some(0), Some(1), Some(0), Some(3))
        );
    }

    #[test]
    fn the_hal_stream() {
        let hal_stream = |with_manager: bool| {
            let mut p = Fake::default();
            p.write_i32(1);
            let s = put_begin(&mut p);
            p.write_i32(0);
            p.write_i32(0x23);
            p.write_i64(0x100);
            p.write_i64(0x3);
            p.write_i32(6);
            p.write_i32(0);
            p.write_string("");
            p.write_bool(false);
            if with_manager {
                p.write_bool(true);
            }
            put_end(&mut p, s);
            p.rewind();
            read_hal_stream(&mut p).unwrap()
        };
        assert_eq!(
            hal_stream(false),
            HalStream { format: 0x23, producer: 0x100, consumer: 3, max_buffers: 6, hal_buffers: false }
        );
        assert!(hal_stream(true).hal_buffers);
        assert_eq!(resolve_alloc_format(0), FORMAT_YCBCR_420_888 as u32);
        assert_eq!(resolve_alloc_format(-1), FORMAT_YCBCR_420_888 as u32);
        assert_eq!(resolve_alloc_format(0x23), 0x23);
        assert!(!resolve_hal_buffers(false, false));
        assert!(resolve_hal_buffers(true, false));
        assert!(resolve_hal_buffers(false, true));
        assert_eq!(camera_id("device@1.1/internal/0"), "0");
        assert_eq!(camera_id("7"), "7");
    }

    #[test]
    fn treble_camera_provider_discovery() {
        let dir = std::env::temp_dir().join(format!("oneios-cam-vintf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.display().to_string();

        // No VINTF files -> standard defaults starting with internal/0 (S24 Ultra first hit unchanged).
        let defs = discover_provider_instances(&root, None);
        assert_eq!(
            defs,
            [
                "android.hardware.camera.provider.ICameraProvider/internal/0",
                "android.hardware.camera.provider.ICameraProvider/legacy/0",
                "android.hardware.camera.provider.ICameraProvider/default",
                "android.hardware.camera.provider.ICameraProvider/external/0",
            ]
        );

        // Vendor VINTF declaring custom MediaTek/GSI provider instance alongside legacy/0.
        let vintf_dir = dir.join("vendor/etc/vintf/manifest");
        std::fs::create_dir_all(&vintf_dir).unwrap();
        std::fs::write(
            vintf_dir.join("camera.xml"),
            "<manifest><hal format=\"aidl\"><name>android.hardware.camera.provider</name>\
             <fqname>ICameraProvider/legacy/0</fqname>\
             <interface><name>ICameraProvider</name><instance>mtk/0</instance></interface></hal></manifest>",
        )
        .unwrap();
        let found = discover_provider_instances(&root, None);
        assert_eq!(found[0], "android.hardware.camera.provider.ICameraProvider/legacy/0");
        assert_eq!(found[1], "android.hardware.camera.provider.ICameraProvider/mtk/0");
        assert!(found.contains(&"android.hardware.camera.provider.ICameraProvider/internal/0".to_owned()));

        // Explicit ONEIOS_CAMERA_PROVIDER override always comes first.
        let over = discover_provider_instances(&root, Some("vendor/1"));
        assert_eq!(over[0], "android.hardware.camera.provider.ICameraProvider/vendor/1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_capture_result_for_the_guest() {
        use crate::meta::tests::Builder;
        // a result as the HAL gives it (made up: the wide camera at ISO 100 x 125%, 1/60 s, f/1.7, 6.3 mm)
        let full = Builder::new()
            .i32s(CAM_TAG_SENSOR_SENSITIVITY, &[100])
            .i32s(CAM_TAG_POST_RAW_SENSITIVITY_BOOST, &[125])
            .i64s(CAM_TAG_SENSOR_EXPOSURE_TIME, &[16_666_667])
            .i64s(CAM_TAG_SENSOR_FRAME_DURATION, &[33_333_333])
            .f32s(CAM_TAG_LENS_APERTURE, &[1.7])
            .f32s(CAM_TAG_LENS_FOCAL_LENGTH, &[6.3])
            .bytes(CAM_TAG_AE_STATE, &[2])
            .bytes(CAM_TAG_AF_STATE, &[2])
            .bytes(CAM_TAG_AWB_STATE, &[2])
            .f32s(CAM_TAG_COLOR_CORRECTION_GAINS, &[2.01, 1.0, 1.0, 1.62])
            .bytes(0x8001_0000, &[7])
            .bytes(0x8002_0003, &[1, 2, 3, 4, 5])
            .finish();
        let m = result_frame_meta(&full, 3200, 4080);
        assert_eq!(m.known, 0x7ff, "all but the CCT");
        assert_eq!((m.sensitivity, m.boost, m.effective_iso(), m.sensitivity_max), (100, 125, 125, 3200));
        assert_eq!((m.exposure_ns, m.frame_ns, m.aperture_milli, m.focal_um), (16_666_667, 33_333_333, 1700, 6300));
        assert_eq!((m.ae_state, m.af_state, m.awb_state, m.cct_k), (2, 2, 2, 0));
        assert_eq!(m.gains_milli, [2010, 1000, 1000, 1620]);
        assert_eq!((m.magic, m.version, m.bytes), (crate::proto::OC_META_MAGIC, 2, 80));
        let line = result_tags_line(9, &full);
        assert!(line.contains("gives sensitivity, boost, exposure, frame duration, aperture, focal length, AE state"));
        assert!(
            line.contains("lacks sensitivity range, Samsung's zoom ratio, zoom ratio, crop region, active physical camera, focus distance; 2 vendor")
                && line.contains("(CCT: none"),
            "{line}"
        );
        // the zoom the frame shows and its physical camera (2026-12-12): Samsung's result first, else the control ratio x
        // the crop; an id that is no number of 0-254 is not known
        let zoomed = |b: &mut Builder| result_frame_meta(&b.finish(), 0, 4080);
        let z = zoomed(
            Builder::new()
                .f32s(SAMSUNG_ZOOM_RATIO, &[0.6])
                .f32s(CAM_TAG_ZOOM_RATIO, &[1.0])
                .bytes(CAM_TAG_ACTIVE_PHYSICAL_ID, b"2\0"),
        );
        assert_eq!((z.known, z.zoom_milli, z.physical), (OC_META_ZOOM | OC_META_PHYSICAL, 600, 2));
        let z =
            zoomed(Builder::new().f32s(CAM_TAG_ZOOM_RATIO, &[2.0]).i32s(CAM_TAG_CROP_REGION, &[510, 382, 2040, 1530]));
        assert_eq!((z.known, z.zoom_milli), (OC_META_ZOOM, 4000));
        let z = zoomed(
            Builder::new().i32s(CAM_TAG_CROP_REGION, &[0, 0, 4080, 3060]).bytes(CAM_TAG_ACTIVE_PHYSICAL_ID, b"cam7\0"),
        );
        assert_eq!((z.known, z.zoom_milli), (OC_META_ZOOM, 1000));
        assert_eq!(zoomed(Builder::new().bytes(CAM_TAG_ACTIVE_PHYSICAL_ID, b"300\0")).known, 0);
        assert_eq!(
            result_frame_meta(&Builder::new().i32s(CAM_TAG_CROP_REGION, &[0, 0, 1020, 765]).finish(), 0, 0).zoom_milli,
            0
        );
        assert_eq!(result_zoom_milli(Some(f32::NAN), Some(3.0), None, 0), Some(3000));
        assert_eq!(result_zoom_milli(None, None, None, 4080), None);
        // a partial result: what it has, the rest unknown; a range in it wins over the characteristics'; nonsense
        // (a state past Android's, a gain that is not a number, a sensitivity of 0) is not known
        let part = Builder::new()
            .bytes(CAM_TAG_AE_STATE, &[4])
            .bytes(CAM_TAG_AF_STATE, &[9])
            .i32s(CAM_TAG_SENSOR_SENSITIVITY, &[0])
            .f32s(CAM_TAG_COLOR_CORRECTION_GAINS, &[2.0, f32::NAN, 1.0, 1.5])
            .i32s(crate::meta::CAM_TAG_SENSITIVITY_RANGE, &[50, 6400])
            .finish();
        let p = result_frame_meta(&part, 3200, 4080);
        assert_eq!(p.known, OC_META_AE_STATE | OC_META_SENSITIVITY_MAX);
        assert_eq!((p.ae_state, p.sensitivity_max, p.effective_iso()), (4, 6400, 0));
        assert_eq!(result_frame_meta(&[0u8; 8], 0, 0).known, 0, "a broken buffer");
        assert_eq!(result_frame_meta(&part, 0, 0).sensitivity_max, 6400);
        // the frames' results: parts merged, a picture takes its own, else one at most RESULT_NEAR frames before
        let mut r = ResultMetas::new();
        assert_eq!(r.get(10), None);
        r.put(10, &m);
        r.put(10, &p);
        let got = r.get(10).unwrap();
        assert_eq!((got.ae_state, got.sensitivity, got.sensitivity_max, got.known), (4, 100, 6400, 0x7ff));
        assert_eq!(r.get(10 + RESULT_NEAR).map(|g| g.ae_state), Some(4));
        assert_eq!(r.get(11 + RESULT_NEAR), None);
        assert_eq!(r.get(9), None, "not one of a later frame");
        r.put(74, &p); // the same place as frame 10: frame 10's is gone
        assert_eq!(r.get(10), None);
        assert_eq!(r.get(74).map(|g| g.known), Some(p.known));
        // around the frame numbers' end
        r.put(u32::MAX, &m);
        assert_eq!(r.get(1).map(|g| g.sensitivity), Some(100));
        // a frame without its own result borrows the AE's values, not the zoom or the lens: those are its own or unknown
        let mut lens = m;
        (lens.known, lens.zoom_milli, lens.physical) = (m.known | OC_META_ZOOM | OC_META_PHYSICAL, 4300, 6);
        r.put(20, &lens);
        assert_eq!(r.get(20).map(|g| (g.zoom_milli, g.physical)), Some((4300, 6)));
        let next = r.get(21).unwrap();
        assert_eq!((next.known, next.zoom_milli, next.physical, next.sensitivity), (m.known, 0, 0, 100));
    }

    #[test]
    fn exposure_bias() {
        use crate::meta::tests::Builder;
        use crate::meta::{CAM_META_BYTE, CAM_TAG_AE_TARGET_FPS_RANGE};
        let ae = AeValues { exposure_ns: 8_000_000, iso: 125, frame_ns: 33_333_333 };
        let result = |a: AeValues| {
            Builder::new()
                .i64s(CAM_TAG_SENSOR_EXPOSURE_TIME, &[a.exposure_ns])
                .i64s(CAM_TAG_SENSOR_FRAME_DURATION, &[a.frame_ns])
                .i32s(CAM_TAG_SENSOR_SENSITIVITY, &[a.iso])
                .finish()
        };
        assert_eq!(result_ae(&result(ae)), Some(ae));
        assert_eq!(result_ae(&Builder::new().i32s(CAM_TAG_SENSOR_SENSITIVITY, &[100]).finish()), None);
        // -2 EV: a quarter of the time; +2 EV within the frame's duration; never under 1 us.
        assert_eq!(biased_exposure_ns(ae, -2000), 2_000_000);
        assert_eq!(biased_exposure_ns(ae, 1000), 16_000_000);
        assert_eq!(biased_exposure_ns(ae, 4000), 33_333_333);
        assert_eq!(biased_exposure_ns(AeValues { exposure_ns: 2000, ..ae }, -4000), 1000);
        let normal =
            Builder::new().i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[30, 30]).bytes(CAM_TAG_FLASH_MODE, &[0]).finish();
        let (s, manual) = exposure_settings(&normal, ae, -2000).unwrap();
        assert_eq!(manual, AeValues { exposure_ns: 2_000_000, ..ae });
        assert_eq!(find(&s, CAM_TAG_AE_MODE).map(|e| (e.ty, e.data[0])), Ok((CAM_META_BYTE, AE_MODE_OFF)));
        assert_eq!(result_ae(&s), Some(manual));
        assert!(find(&s, CAM_TAG_AE_TARGET_FPS_RANGE).is_ok_and(|e| e.i32_at(1) == 30));
        assert_eq!(exposure_settings(&[0u8; 10], ae, -2000), None);

        // The lamps' flicker grid (zm104): the AE at 30 ms stands on 10 ms (50 Hz), at 25 ms on 8.333 ms (60 Hz), at
        // 8 ms or 5 ms on none.
        assert_eq!(flicker_period_ns(29_994_000), Some(10_000_000));
        assert_eq!(flicker_period_ns(25_000_000), Some(8_333_333));
        assert_eq!(flicker_period_ns(8_000_000), None);
        assert_eq!(flicker_period_ns(4_995_000), None);
        let indoor = AeValues { exposure_ns: 29_994_000, iso: 1502, frame_ns: 33_333_333 };
        // -2 EV: 7.4985 ms of light, taken as 10 ms at ISO 1126 (the same time x ISO); the rollback keeps the time
        assert_eq!(biased_values_with(indoor, -2000, true), AeValues { exposure_ns: 10_000_000, iso: 1126, ..indoor });
        assert_eq!(biased_values_with(indoor, -2000, false), AeValues { exposure_ns: 7_498_500, ..indoor });
        // -1 EV: 15 ms -> 20 ms at three quarters of the ISO; -3 EV: 3.75 ms -> 10 ms at 0.375 of it
        assert_eq!(biased_values_with(indoor, -1000, true), AeValues { exposure_ns: 20_000_000, iso: 1126, ..indoor });
        assert_eq!(biased_values_with(indoor, -3000, true), AeValues { exposure_ns: 10_000_000, iso: 563, ..indoor });
        // 60 Hz: 25 ms -> 6.25 ms at -2 EV, on 8.333 ms
        let us = AeValues { exposure_ns: 25_000_000, iso: 800, frame_ns: 33_333_333 };
        assert_eq!(biased_values_with(us, -2000, true), AeValues { exposure_ns: 8_333_333, iso: 600, ..us });
        // under ISO 50 the time alone; a positive bias and an AE off the grid are untouched
        let low = AeValues { exposure_ns: 10_000_000, iso: 100, frame_ns: 33_333_333 };
        assert_eq!(biased_values_with(low, -2000, true), AeValues { exposure_ns: 2_500_000, ..low });
        assert_eq!(biased_values_with(indoor, 1000, true), AeValues { exposure_ns: 33_333_333, ..indoor });
        assert_eq!(biased_values_with(ae, -2000, true), AeValues { exposure_ns: 2_000_000, ..ae });

        // The plan: results read until the AE's values come; an ask waits for fresh ones, then one biased request, then
        // the stream's own settings again.
        let mut plan = ExposurePlan::default();
        assert!(plan.wants(0));
        plan.result(3, &result(ae));
        assert!(!plan.wants(10), "the AE's values are had: no result is read");
        assert_eq!(plan.next_request(10, || unreachable!()), NextRequest::As);
        plan.ask(-2000, 1, 11);
        assert!(plan.wants(11) && plan.wants(70));
        assert_eq!(plan.next_request(11, || unreachable!()), NextRequest::As, "no fresh AE values yet");
        plan.result(12, &result(AeValues { exposure_ns: 10_000_000, ..ae }));
        let NextRequest::Biased(s, b) = plan.next_request(12, || normal.clone()) else { panic!("biased") };
        assert_eq!(b.frame, 12);
        assert_eq!((b.bias_milli, b.manual.exposure_ns, b.ae.exposure_ns), (-2000, 2_500_000, 10_000_000));
        assert_eq!(result_ae(&s).map(|a| a.exposure_ns), Some(2_500_000));
        assert_eq!(plan.next_request(13, || normal.clone()), NextRequest::Restore(normal.clone()));
        assert_eq!(plan.next_request(14, || unreachable!()), NextRequest::As);
        // The biased frame's own result does not count as the AE's; its picture says the bias, the others the AE's.
        plan.result(12, &result(AeValues { exposure_ns: 2_500_000, ..ae }));
        plan.result(13, &result(AeValues { exposure_ns: 9_000_000, ..ae }));
        assert_eq!(plan.frame_done(11), (Exposure { time_ns: 9_000_000, iso: 125, bias_milli: 0, meta: None }, None));
        assert_eq!(plan.measured(11, 120, None), None);
        let (e, got) = plan.frame_done(12);
        assert_eq!(e, Exposure { time_ns: 2_500_000, iso: 125, bias_milli: -2000, meta: None });
        let line = plan.measured(12, 31, got.as_ref()).unwrap();
        assert!(line.contains("frame 12 exposed at -2.00 EV: 2.500 ms ISO 125 (the AE's 10.000 ms ISO 125)"), "{line}");
        assert!(line.ends_with("luma mean 31 against 120 of frame 11"), "{line}");
        assert_eq!(plan.frame_done(12).1, None, "once");
        plan.result(12, &result(AeValues { exposure_ns: 2_500_000, ..ae })); // a late result of the biased frame
        assert_eq!(plan.frame_done(14).0.time_ns, 9_000_000, "not taken for the AE's");
        assert_eq!(plan.frame_done(200), (Exposure::default(), None), "far from the AE's values: not known");
        assert!(plan.wants(70) && !plan.wants(80), "the window after the ask");

        // Three frames: the first request has the settings, the next two repeat them.
        plan.ask(-1000, 3, 100);
        plan.result(100, &result(ae));
        assert!(matches!(plan.next_request(100, || normal.clone()), NextRequest::Biased(..)));
        assert!(matches!(plan.next_request(101, || unreachable!()), NextRequest::Repeat(b) if b.frame == 101));
        assert!(matches!(plan.next_request(102, || unreachable!()), NextRequest::Repeat(b) if b.frame == 102));
        assert!(matches!(plan.next_request(103, || normal.clone()), NextRequest::Restore(_)));
        assert_eq!(plan.frame_done(102).0.bias_milli, -1000);
        // No AE values within EXPOSURE_AE_WAIT requests (results by FMQ): dropped, said once.
        plan.ask(-2000, 1, 200);
        for f in 0..EXPOSURE_AE_WAIT - 1 {
            assert_eq!(plan.next_request(200 + f, || unreachable!()), NextRequest::As);
        }
        assert_eq!(
            plan.next_request(300, || unreachable!()),
            NextRequest::Dropped { bias_milli: -2000, waited: EXPOSURE_AE_WAIT }
        );
        assert_eq!(plan.next_request(301, || unreachable!()), NextRequest::As);
    }

    /// A photograph's bracket (zm79: three stills at 0 EV, one at -2 EV) the way `submit` sends it: every still is a
    /// manual request at the AE's latest values, the -2 EV one at a quarter of their time and the same ISO, so the
    /// bracket's frames differ by the bias alone (2026-12-11). Under the AE (the rollback) a 0 EV still goes at once.
    #[test]
    fn still_bracket_exposure() {
        use crate::meta::tests::Builder;
        let night = AeValues { exposure_ns: 29_994_000, iso: 4085, frame_ns: 33_333_333 };
        let result = |a: AeValues| {
            Builder::new()
                .i64s(CAM_TAG_SENSOR_EXPOSURE_TIME, &[a.exposure_ns])
                .i64s(CAM_TAG_SENSOR_FRAME_DURATION, &[a.frame_ns])
                .i32s(CAM_TAG_SENSOR_SENSITIVITY, &[a.iso])
                .finish()
        };
        let normal = Builder::new().bytes(CAM_TAG_FLASH_MODE, &[0]).finish();
        let (mut exposure, mut stills) = (ExposurePlan::default(), StillPlan::new());
        assert!(stills.manual_ev0, "manual is the default");
        for (tag, bias) in [(1, 0), (2, 0), (3, 0), (4, -2000)] {
            stills.ask(bias, tag);
        }
        exposure.result(1, &result(night));
        let mut frame = 2;
        let mut taken = Vec::new();
        let mut kinds = String::new();
        while taken.len() < 4 && frame < 200 {
            // submit(): arm, ask the exposure plan, the request's settings, the still attached to it
            if let Some((bias, _)) = stills.arm(stills.inflight() == 0) {
                if stills.asks_exposure(bias) {
                    exposure.ask(bias, 1, frame);
                }
            }
            let next = exposure.next_request(frame, || normal.clone());
            kinds.push(match &next {
                NextRequest::Biased(..) => 'B',
                NextRequest::Restore(_) => 'R',
                _ => '-',
            });
            if let Some(tag) = stills.attach(frame, &next) {
                let NextRequest::Biased(s, _) = &next else { panic!("still {tag}: not a manual request: {next:?}") };
                assert_eq!(find(s, CAM_TAG_AE_MODE).unwrap().data, [AE_MODE_OFF]);
                let (done_tag, e) = stills.done(frame).unwrap();
                assert_eq!(done_tag, tag);
                assert_eq!(exposure.frame_done(frame).0, e.unwrap());
                taken.push((tag, e.unwrap(), result_ae(s).unwrap()));
            }
            exposure.result(frame, &result(night)); // the HAL's result of this frame (a manual one is not the AE's)
            frame += 1;
        }
        let ev0 = Exposure { time_ns: 29_994_000, iso: 4085, bias_milli: 0, meta: None };
        // -2 EV on the lamps' 10 ms grid (zm104): 7.4985 ms of light at ISO 4085 taken as 10 ms at ISO 3063
        let ev2 = Exposure { time_ns: 10_000_000, iso: 3063, bias_milli: -2000, meta: None };
        assert_eq!(taken.iter().map(|t| (t.0, t.1)).collect::<Vec<_>>(), [(1, ev0), (2, ev0), (3, ev0), (4, ev2)]);
        assert_eq!(taken[0].2, night, "EV0: the AE's own values, AE off");
        assert_eq!(
            taken[3].2,
            AeValues { exposure_ns: 10_000_000, iso: 3063, ..night },
            "EV-2: a quarter of the light, on the flicker grid"
        );
        // each manual request is followed by the AE again (a restore, whose result is the next still's AE values)
        assert_eq!(kinds, "-BRBRBRB");

        // the rollback (ONEIOS_CAMERA_STILL_EV0=ae): a 0 EV still with the next request, under the AE; -2 EV still manual
        let mut stills = StillPlan { manual_ev0: false, ..StillPlan::new() };
        stills.ask(0, 7);
        let (bias, _) = stills.arm(true).unwrap();
        assert!(!stills.asks_exposure(bias) && stills.asks_exposure(-2000));
        assert_eq!(stills.attach(300, &NextRequest::As), Some(7));
        assert_eq!(stills.done(300), Some((7, None)));
    }

    #[test]
    fn sensor_gaps() {
        let ms = |m: u64| m * 1_000_000;
        assert!(!sensor_gap(ms(33), ms(33)));
        assert!(!sensor_gap(ms(66), ms(66))); // a low-light rate
        assert!(sensor_gap(ms(166), ms(33)) && sensor_gap(ms(129), ms(66)));
        assert!(!sensor_gap(ms(100), ms(66)) && !sensor_gap(ms(200), 0));
        assert_eq!(
            sensor_gap_text("20", "56", 1551, 166_600_000, 33_300_000, Some((610, 0.6))),
            "hal: camera 20 frame 1551: 166.6 ms after frame 1550 by the sensor's timestamps (the interval before 33.3 \
             ms; physical camera 56), 610 ms after the zoom to 0.60"
        );
    }

    // zm122 (Samsung's app, the S25 Ultra's logcat): `uni_set_parameters: 524: set_parameters : ` and these lines.
    #[test]
    fn samsungs_session_parameters() {
        assert_eq!(
            seh_session_parameters(true, 0),
            "first-entrance=true;samsungcamera=true;factorytest=false;shootingmode=0;recording-fps=0;sw-vdis=false;\
             video-beautyface=false;vtmode=0;operation_mode=none;ssm_shot_mode=0;recording_dr_mode=sdr;\
             sw-super_vdis=false;stream_type=0;"
        );
        assert_eq!(
            seh_session_parameters(false, 1),
            "first-entrance=false;samsungcamera=true;factorytest=false;shootingmode=1;recording-fps=0;sw-vdis=false;\
             video-beautyface=false;vtmode=0;operation_mode=none;ssm_shot_mode=0;recording_dr_mode=sdr;\
             sw-super_vdis=false;stream_type=0;"
        );
        assert_eq!(SEH_SESSION, "vendor.samsung.hardware.camera.device.ISehCameraDeviceSession");
        assert_eq!(SEH_SESSION_SET_PARAMETERS, 0);
    }

    // 2026-12-12 (zm134, runtime-post19): the plug-in eases what is shown at most 9% a frame; a zoom out goes to the
    // HAL at once, a zoom in as a ramp that keeps the HAL's picture no narrower than the ease.
    #[test]
    fn samsung_jumps_follow_the_shown_ease() {
        // the ease's lengths: 1x -> 0.6x 8 frames, 1x -> 4.3x 19 (633 ms at 30 fps), 9x -> 1x 28
        let frames: Vec<u32> = [(1.0, 0.6), (0.6, 1.0), (1.0, 4.3), (4.3, 9.01), (9.01, 1.0), (1.0, 1.02)]
            .iter()
            .map(|&(a, b)| shown_ease_frames(a, b))
            .collect();
        assert_eq!(frames, [8, 8, 19, 11, 28, 1]);
        // every frame's step at most 9%, gentle at both ends
        let mut e = ShownEase::default();
        let mut z = vec![e.step(1.0, 0.0)];
        z.extend((0..20).map(|_| e.step(4.3, 0.0)));
        let steps: Vec<f64> = z.windows(2).map(|w| w[1] / w[0]).collect();
        assert!(steps.iter().all(|&s| (1.0..=SHOWN_STEP + 1e-9).contains(&s)), "{steps:?}");
        assert!(steps[0] < 1.03 && steps[18] < 1.03 && (z[20] - 4.3).abs() < 1e-9, "{steps:?}");
        // zm134's 9.01x -> 1x: the 5x's frames (9.28x shown, the hold's 3% more) until the wide's first at 1.00x
        let mut e = ShownEase::default();
        let mut z = vec![e.step(9.28, 9.28)];
        z.extend((0..7).map(|_| e.step(1.0, 9.28)));
        z.extend((0..40).map(|_| e.step(1.0, 1.0)));
        assert!(z.windows(2).all(|w| w[0] / w[1] <= SHOWN_STEP + 1e-9 && w[1] <= w[0]), "{z:?}");
        assert!((z[7] - 9.28).abs() < 1e-9 && z[8] < 9.28 && (z[47] - 1.0).abs() < 1e-9, "{z:?}");
        // a picture narrower than the ease forces it (counted by the plug-in): never shown wider than the HAL's
        let mut e = ShownEase::default();
        e.step(0.6, 0.0);
        assert!((e.step(1.0, 2.0) - 2.0).abs() < 1e-9);

        // the HAL: a zoom out at once (the target ratio in the first request), a zoom in 4 requests shorter
        for (a, b) in [(1.0, 0.6), (4.3, 1.0), (9.01, 1.0), (9.01, 4.3), (4.3, 4.0)] {
            assert_eq!(samsung_ramp_steps(a, b), 0, "{a} -> {b}");
        }
        assert_eq!(samsung_ramp_steps(0.6, 1.0), 4);
        assert_eq!(samsung_ramp_steps(1.0, 4.3), 15);
        assert_eq!(samsung_ramp_steps(1.0, 1.02), 2);
        // its result, 6 frames after each request (zm134: 6-8), is never narrower than the ease shows that frame
        for (a, b) in [(0.6, 1.0), (1.0, 3.0), (1.0, 4.3), (0.6, 4.3), (4.3, 9.01), (0.6, 10.0), (1.0, 1.6)] {
            let mut r = ZoomRamp::new(a, b, samsung_ramp_steps(a, b)).unwrap();
            let mut hal = vec![a; 7];
            hal.extend(std::iter::from_fn(|| r.next_ratio()));
            let mut e = ShownEase::default();
            e.step(f64::from(a), 0.0);
            for (i, &f) in hal.iter().enumerate().skip(1) {
                let shown = e.step(f64::from(b), 0.0);
                assert!(f64::from(f) <= shown * 1.0001, "{a} -> {b}: frame {i}: the HAL {f}, the ease {shown}");
            }
        }
    }

    #[test]
    fn a_zoom_change_watched_frame_by_frame() {
        use std::time::{Duration, Instant};
        let t = Instant::now();
        let mut w = SwitchWatch::default();
        assert_eq!(w.frame(1, Some(1000), Some(5), t), None); // nothing asked: nothing watched
        assert_eq!(w.start(1.0, 0.6, t), None);
        // the wide's crop cannot go below 1x; the ultra-wide comes at 0.63 (a 1.6% step), then a step back
        for (f, z, p) in [(10, 1000, 5), (11, 1000, 5), (12, 1000, 5), (13, 630, 2), (14, 600, 2), (15, 610, 2)] {
            assert_eq!(w.frame(f, Some(z), Some(p), t + Duration::from_millis(30 * f as u64)), None);
        }
        assert_eq!(w.frame(16, None, None, t + Duration::from_millis(500)), None); // a frame without its own result
        let line = w.frame(17, Some(600), Some(2), t + SwitchWatch::WINDOW).unwrap();
        assert!(
            line.starts_with("hal: zoom 1.00 -> 0.60: 7 frames in 1200 ms, the result zoom 1.00 -> 0.60;"),
            "{line}"
        );
        assert!(
            line.contains("largest frame-to-frame step of the field of view 58.7% (frame 13), 1 steps back"),
            "{line}"
        );
        assert!(line.contains("lens changes: frame 13 physical 5 -> 2 (58.7%)"), "{line}");
        assert_eq!(w.frame(18, Some(600), Some(2), t + SwitchWatch::WINDOW), None); // said once
                                                                                    // a new change says the one before
        w.start(1.0, 3.0, t);
        w.frame(1, Some(1000), Some(5), t);
        assert!(w.start(3.0, 1.0, t).unwrap().contains("1 frames"));
        assert_eq!(SwitchWatch::default().finish(), None);
    }

    // zm131: a refused session, then a refused start every ~100 ms all session.
    #[test]
    fn a_failing_start_backs_off() {
        use std::time::{Duration, Instant};
        let ms = Duration::from_millis;
        assert_eq!(StartBackoff::delay(0), Duration::ZERO);
        assert_eq!(StartBackoff::delay(1), ms(250));
        assert_eq!(StartBackoff::delay(2), ms(500));
        assert_eq!(StartBackoff::delay(5), ms(4000));
        assert_eq!(StartBackoff::delay(6), ms(5000));
        assert_eq!(StartBackoff::delay(40), ms(5000));
        let t = Instant::now();
        let mut b = StartBackoff::default();
        assert_eq!(b.check(t), Ok(()));
        assert_eq!(b.failed(t), ms(250));
        assert_eq!(b.check(t + ms(100)), Err(ms(150)));
        assert_eq!(b.check(t + ms(250)), Ok(()));
        assert_eq!(b.failed(t + ms(250)), ms(500));
        assert!(b.check(t + ms(700)).is_err());
        b.succeeded();
        assert_eq!(b, StartBackoff::default());
        assert_eq!(b.check(t), Ok(()));
    }

    #[test]
    fn samsung_lens_switch() {
        use crate::meta::tests::Builder;
        use crate::meta::{find, CAM_TAG_AE_TARGET_FPS_RANGE};
        assert_eq!(ZoomStyle::parse("samsung"), ZoomStyle::Samsung);
        assert_eq!(ZoomStyle::parse(" samsung-client\n"), ZoomStyle::SamsungClient);
        assert_eq!(ZoomStyle::parse(""), ZoomStyle::Android);
        assert_eq!(ZoomStyle::parse("android").name(), "android");
        // the provider's list: checked by id, section and type (names come empty from this HAL)
        let tag = |id: u32, section: &str, ty: i32| VendorTag {
            section: section.into(),
            id,
            ty,
            bytes: 24,
            ..Default::default()
        };
        let mut tags: Vec<VendorTag> = SAMSUNG_LENS_TAGS.iter().map(|&(id, s, ty)| tag(id, s, ty)).collect();
        let seen = samsung_lens_tags(&tags).unwrap();
        assert!(
            seen.starts_with("0x812d0010 samsung.android.scaler.? type word 2 (f expected), 24 bytes, 0x81290026"),
            "{seen}"
        );
        // zm125: every type word outside 0-5 (and no names): the ids decide
        let unread: Vec<VendorTag> = tags.iter().map(|t| VendorTag { ty: 0x4d2, ..t.clone() }).collect();
        assert!(samsung_lens_tags(&unread).is_ok());
        assert!(samsung_lens_tags(&unread[1..]).unwrap_err().contains("0x812d0010"));
        tags[1].ty = 1; // zoomJumpTargetRatio as an int32: another HAL build
        assert!(samsung_lens_tags(&tags).unwrap_err().contains("0x81290026"));
        assert!(samsung_lens_tags(&[]).is_err());
        // a lens jump goes at once with its target (zm132: a ramp through the 3x zone made the 3x master at 1x)
        assert_eq!(samsung_jump(9.01, 1.0), Some(1.0));
        assert_eq!(samsung_jump(1.0, 0.6), Some(0.6));
        assert_eq!(samsung_jump(1.0, 1.4), None);
        assert_eq!(samsung_jump(0.0, 3.0), None);
        assert_eq!(samsung_jump(1.0, f32::NAN), None);
        // a template with a control ratio and a crop region (the S25 Ultra's logical camera 20: 4080x3060)
        let base = Builder::new()
            .i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[30, 30])
            .f32s(CAM_TAG_ZOOM_RATIO, &[1.0])
            .i32s(CAM_TAG_CROP_REGION, &[0, 0, 100, 100])
            .finish();
        let z = SamsungZoom { active: [0, 0, 4080, 3060] };
        let f = |s: &[u8], t: u32| find(s, t).unwrap().f32_at(0);
        let i = |s: &[u8], t: u32| find(s, t).unwrap().i32_at(0);
        // a lens jump's first request: 1.21x of a ramp to 3x
        let (s, done) =
            request_settings_with(&base, None, Some(1.21), Some(LensZoom { samsung: &z, transition: Some(3.0) }));
        assert!(done.zoom);
        assert_eq!(
            (f(&s, CAM_TAG_ZOOM_RATIO), f(&s, SAMSUNG_ZOOM_RATIO), f(&s, SAMSUNG_JUMP_TARGET)),
            (1.21, 1.21, 3.0)
        );
        assert_eq!((i(&s, SAMSUNG_TRANSIENT_ACTION), i(&s, SAMSUNG_DISTORTION_CORRECTION)), (1, 0));
        assert_eq!(i(&s, SAMSUNG_ADAPTIVE_LENS_MODE), 1, "the focus enhancer on: no per-frame FocusEnhancer error");
        let crop = find(&s, CAM_TAG_CROP_REGION).unwrap();
        assert_eq!([crop.i32_at(0), crop.i32_at(1), crop.i32_at(2), crop.i32_at(3)], [0, 0, 4080, 3060]);
        // the ultra-wide: the control ratio stays 1, Samsung's carries 0.6; no jump: target 0.0 and transientAction 0
        let (s, _) = request_settings_with(&base, None, Some(0.6), Some(LensZoom { samsung: &z, transition: None }));
        assert_eq!((f(&s, CAM_TAG_ZOOM_RATIO), f(&s, SAMSUNG_ZOOM_RATIO), f(&s, SAMSUNG_JUMP_TARGET)), (1.0, 0.6, 0.0));
        assert_eq!((i(&s, SAMSUNG_TRANSIENT_ACTION), i(&s, SAMSUNG_DISTORTION_CORRECTION)), (0, 1));
        // the Android style is as before, and the base is untouched
        let (s, _) = request_settings_with(&base, None, Some(0.6), None);
        assert_eq!(f(&s, CAM_TAG_ZOOM_RATIO), 0.6);
        assert!(find(&s, SAMSUNG_ADAPTIVE_LENS_MODE).is_err());
        assert!(find(&s, SAMSUNG_ZOOM_RATIO).is_err());
        assert!(find(&base, SAMSUNG_ZOOM_RATIO).is_err());
        // the session values
        let mut s = base.clone();
        assert!(put_samsung_session(&mut s));
        assert_eq!((i(&s, SAMSUNG_SHOOTING_MODE), i(&s, SAMSUNG_CAMERA_CLIENT)), (1, 0));
        // an ordinary session's parameters go after its operation mode
        let mut p = Fake::default();
        write_session_configuration_with(&mut p, 1920, 1440, "", None, None, Some(&s));
        let mut q = Fake::default();
        write_session_configuration(&mut q, 1920, 1440, "", None, None);
        assert!(p.data.len() > q.data.len());
    }

    #[test]
    fn luma() {
        let y: Vec<u8> = (0..64 * 32).map(|i| if (i / 64) % 32 < 16 { 200 } else { 40 }).collect();
        let c = vec![128u8; 32 * 16];
        let p = Yuv { y: &y, cb: &c, cr: &c, y_stride: 64, c_stride: 32, c_step: 1, width: 64, height: 32 };
        assert_eq!(luma_mean(&p), 120); // rows 0 and 16 sampled: 200 and 40
        let p = Yuv { width: 0, height: 0, ..p };
        assert_eq!(luma_mean(&p), 0);

        // a still's means, as the plug-in's ocf_nv12_mean takes them (test_formats.c nv12_mean: the same picture, here
        // planar chroma): every 2nd pixel of every 4th row; a lamp of 16 bright samples, Cb 90 Cr 170
        let (w, h) = (96usize, 64usize);
        let mut y = vec![0u8; 128 * h];
        let (mut cb, mut cr) = (vec![100u8; 64 * h / 2], vec![150u8; 64 * h / 2]);
        for row in 0..h {
            y[row * 128..row * 128 + w].fill(if row < h / 2 { 20 } else { 60 });
        }
        let p = Yuv { y: &y, cb: &cb, cr: &cr, y_stride: 128, c_stride: 64, c_step: 1, width: w, height: h };
        let geometry = (p.y_stride, p.c_stride, p.c_step);
        assert_eq!(still_means(&p), [40, 100, 150, 0, 0, 0]);
        for row in 8..16 {
            y[row * 128..row * 128 + 16].fill(200);
        }
        for row in 4..8 {
            cb[row * 64..row * 64 + 8].fill(90);
            cr[row * 64..row * 64 + 8].fill(170);
        }
        let (y_stride, c_stride, c_step) = geometry;
        let p = Yuv { y: &y, cb: &cb, cr: &cr, y_stride, c_stride, c_step, width: w, height: h };
        let m = still_means(&p);
        assert_eq!(m[3..], [16, 90, 170]);
        assert_eq!(
            m[..3],
            [(16 * 200 + 368 * 20 + 384 * 60) / 768, (16 * 90 + 752 * 100) / 768, (16 * 170 + 752 * 150) / 768]
        );
    }

    #[test]
    fn zoom_in_the_request() {
        use crate::meta::tests::Builder;
        use crate::meta::{find, CAM_TAG_AE_TARGET_FPS_RANGE};
        // The ratio: none without a range or without a ratio; else clamped to the range (S25 Ultra logical rear camera
        // 0: 0.6x..100x).
        let range = (0.6, 100.0);
        assert_eq!(zoom_ratio(0, range), None);
        assert_eq!(zoom_ratio(3000, (0.0, 0.0)), None);
        assert_eq!(zoom_ratio(3000, (2.0, 1.0)), None);
        assert_eq!(zoom_ratio(3000, range), Some(3.0));
        assert_eq!(zoom_ratio(600, range), Some(0.6));
        assert_eq!(zoom_ratio(100, range), Some(0.6));
        assert_eq!(zoom_ratio(100_000, (1.0, 8.0)), Some(8.0));
        // A template with a flash mode and no zoom ratio: the zoom is added, the torch kept, the base untouched.
        let base = Builder::new().i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[30, 30]).bytes(CAM_TAG_FLASH_MODE, &[0]).finish();
        let (s, done) = request_settings(&base, Some(750), Some(5.0));
        assert_eq!(done, Settings { flash: true, zoom: true });
        assert_eq!(find(&s, CAM_TAG_FLASH_MODE).unwrap().data, [FLASH_MODE_TORCH]);
        assert_eq!(find(&s, CAM_TAG_ZOOM_RATIO).unwrap().f32_at(0), 5.0);
        assert!(find(&s, CAM_TAG_AE_TARGET_FPS_RANGE).is_ok_and(|e| e.i32_at(0) == 30));
        assert!(find(&base, CAM_TAG_ZOOM_RATIO).is_err());
        // The torch off with the zoom kept; None leaves the template's own.
        let (s, done) = request_settings(&base, Some(0), Some(3.0));
        assert_eq!(done, Settings { flash: true, zoom: true });
        assert_eq!(find(&s, CAM_TAG_FLASH_MODE).unwrap().data, [FLASH_MODE_OFF]);
        assert_eq!(find(&s, CAM_TAG_ZOOM_RATIO).unwrap().f32_at(0), 3.0);
        assert_eq!(request_settings(&base, None, None), (base.clone(), Settings::default()));
        // No flash mode entry: only the zoom.
        let bare = Builder::new().i32s(CAM_TAG_AE_TARGET_FPS_RANGE, &[30, 30]).finish();
        let (s, done) = request_settings(&bare, Some(500), Some(0.6));
        assert_eq!(done, Settings { flash: false, zoom: true });
        assert_eq!(find(&s, CAM_TAG_ZOOM_RATIO).unwrap().f32_at(0), 0.6);
    }

    #[test]
    fn torch_parcels_and_sysfs_scaling() {
        let mut p = Fake::default();
        write_torch_mode(&mut p, true);
        write_torch_mode(&mut p, false);
        write_torch_strength(&mut p, 4);
        write_torch_strength(&mut p, 0); // clamped to 1
        p.rewind();
        assert_eq!(p.read_bool(), Some(true));
        assert_eq!(p.read_bool(), Some(false));
        assert_eq!(p.read_i32(), Some(4));
        assert_eq!(p.read_i32(), Some(1));

        assert_eq!(sysfs_torch_brightness(0, 500), 0);
        assert_eq!(sysfs_torch_brightness(1, 500), 1);
        assert_eq!(sysfs_torch_brightness(500, 500), 250);
        assert_eq!(sysfs_torch_brightness(1000, 500), 500);
        assert_eq!(sysfs_torch_brightness(1500, 500), 500);
        assert_eq!(sysfs_torch_brightness(500, 0), 0);
    }

    #[test]
    fn write_configuration_for_physical_camera() {
        let mut p = Fake::default();
        write_configuration_for(&mut p, 1920, 1080, "58");
        p.rewind();
        let config_end = get_begin(&mut p).unwrap();
        assert_eq!(p.read_i32(), Some(1));
        let stream_end = get_begin(&mut p).unwrap();
        let ints: Vec<_> = (0..5).map(|_| p.read_i32().unwrap()).collect();
        assert_eq!(ints, [0, 0, 1920, 1080, FORMAT_YCBCR_420_888]);
        assert_eq!(p.read_i64(), Some(USAGE_CPU_READ_OFTEN));
        assert_eq!(p.read_i32(), Some(DATASPACE_JFIF));
        assert_eq!(p.read_i32(), Some(0)); // rotation
        assert_eq!(p.read_string().as_deref(), Some("58"));
        assert!(p.set_position(stream_end));
        assert_eq!(p.read_i32(), Some(0)); // NORMAL_MODE
        assert_eq!(get_metadata(&mut p), Some(Vec::new()));
        assert_eq!((p.read_i32(), p.read_bool(), p.read_i64()), (Some(0), Some(false), Some(0)));
        assert_eq!(p.position(), config_end);
    }

    #[test]
    fn physical_camera_ids() {
        use crate::meta::tests::Builder;
        use crate::meta::{CamInfo, CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS};

        let meta = Builder::new().bytes(CAM_TAG_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS, b"2\x005\x0052\x0058\x00").finish();
        assert_eq!(CamInfo::physical_ids(&meta[..]), vec!["2", "5", "52", "58"]);
    }

    #[test]
    fn a_failed_tracked_torch_off_keeps_the_path_for_retry() {
        let dir = std::env::temp_dir().join(format!("oneios-cam-tracked-torch-{}", std::process::id()));
        let path = "/sys/class/leds/custom/brightness";
        let write_path = dir.join(path.trim_start_matches('/'));
        let root = dir.to_str().unwrap();
        let mut active = Some(path.to_owned());

        // An unavailable control is not a successful OFF.
        assert!(clear_tracked_torch_at(root, &mut active).is_err());
        assert_eq!(active.as_deref(), Some(path));

        std::fs::create_dir_all(write_path.parent().unwrap()).unwrap();
        std::fs::write(&write_path, "18\n").unwrap();
        assert!(clear_tracked_torch_at(root, &mut active).is_ok());
        assert_eq!(std::fs::read_to_string(&write_path).unwrap(), "0\n");
        assert!(active.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn force_sysfs_torch_off_at_keeps_torch_current_beside_a_switch() {
        let dir = std::env::temp_dir().join(format!("oneios-cam-torch-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.display().to_string();

        let t0 = dir.join("sys/class/leds/led:torch_0/brightness");
        let t2 = dir.join("sys/class/leds/led:torch_2/brightness");
        let sw0 = dir.join("sys/class/leds/led:switch_0/brightness");
        let rear = dir.join("sys/class/camera/flash/rear_flash");
        let custom = dir.join("sys/class/leds/custom/brightness");
        for p in [&t0, &t2, &sw0, &rear, &custom] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        }
        std::fs::write(&t0, "150\n").unwrap();
        std::fs::write(&t2, "0\n").unwrap();
        std::fs::write(&sw0, "1\n").unwrap();
        std::fs::write(&rear, "1\n").unwrap();
        std::fs::write(&custom, "80\n").unwrap();

        // A switch node lights the LED: it and rear_flash go to 0, the torch current (One UI's 150) stays.
        assert!(force_sysfs_torch_off_at(&root, Some("/sys/class/leds/custom/brightness")));
        assert_eq!(std::fs::read_to_string(&t0).unwrap().trim(), "150");
        assert_eq!(std::fs::read_to_string(&t2).unwrap().trim(), "0");
        assert_eq!(std::fs::read_to_string(&sw0).unwrap().trim(), "0");
        assert_eq!(std::fs::read_to_string(&rear).unwrap().trim(), "0");
        assert_eq!(std::fs::read_to_string(&custom).unwrap().trim(), "0");

        // Second sweep with no active_path and all nodes already 0 does nothing and returns false.
        assert!(!force_sysfs_torch_off_at(&root, None));
        // No switch node: led:torch_N lights the LED itself and is zeroed.
        std::fs::remove_dir_all(dir.join("sys/class/leds/led:switch_0")).unwrap();
        assert!(force_sysfs_torch_off_at(&root, None));
        assert_eq!(std::fs::read_to_string(&t0).unwrap().trim(), "0");
        assert!(!force_sysfs_torch_off_at(&root, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
