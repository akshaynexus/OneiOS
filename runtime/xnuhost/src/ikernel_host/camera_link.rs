// SPDX-License-Identifier: MIT
//! Host camera stream link for `ikernel` (`<parent of ikernel-root>/camera.sock`, `SOCK_STREAM`).
//!
//! `ikernel`'s `/dev/idroid-camera-stream` (mode byte `5`, rear) and `/dev/idroid-camera-front-stream` (mode byte `7`,
//! front), opened by `cameracaptured` via `ISP.mediacapture`, connect here. On demand, this server spawns OneiOS's
//! `bin/oneios-camera` helper ([`onecamera::link::Camera`], which automatically selects Android AIDL `ICameraProvider`
//! HAL or Camera2 NDK with fallback), sends the 16-byte `[preview_w, preview_h, still_w, still_h]` LE header, and
//! streams NV12 frames (`[tag: u8 (0=preview, 1=still), ts_ns: u64 LE, Y, UV]`) on `Event::Frame` via `poll(2)` +
//! `eventfd` (zero polling loops).
//! Byte 3 opts into RAW16 stills. Tag 3 carries sensor dimensions and the original
//! Bayer samples, with the rotation for guest-side processing in the sensor metadata.
//!
//! Rotation matches Android `SENSOR_ORIENTATION` to iOS landscape-right (`(orientation + 270) % 360`):
//! - `0°` (standard rear `90°` mount) with `stride == width`: send the ring reader's snapshot without repacking.
//! - `90°` / `180°` (standard front `270°` mount) / `270°` (or row-padded `stride > width`): parallel multi-threaded
//!   row-strip packing/rotation on a persistent pool. Short writes retain the original buffer and a byte offset.

use std::collections::VecDeque;
use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::strips::Strips;
use onecamera::link::{Camera, Event};
use onecamera::meta::{CAM_STILL_MAX_HEIGHT, CAM_STILL_MAX_WIDTH};
use onecamera::msg::{CameraControl, ControlState, ManualFocus, MeteringRegion};
use onecamera::proto::{
    OcCamera, OcFrame, CAM_HELPER_PREVIEW_BYTES_MAX, OC_FACING_BACK, OC_FACING_FRONT, OC_FMT_RAW16, OC_FRAME_BYTES_MAX,
    OC_RAW_HEADER_BYTES, OC_RAW_STILL_BYTES_MAX, OC_ROLE_FRONT, OC_ROLE_TELE3, OC_ROLE_TELE5, OC_ROLE_ULTRAWIDE,
    OC_ROLE_WIDE,
};
#[cfg(test)]
use onecamera::proto::{OC_MAX_HEIGHT, OC_MAX_WIDTH};
use onecamera::ring::ReadError;
use oneencoder::backend::StageTiming;
use xh_core::{loge, logi};

mod shared_nv12;

pub const MODE_BACK: u8 = 5;
pub const MODE_FRONT: u8 = 7;
pub const MODE_ULTRAWIDE: u8 = 0x11;
pub const MODE_TELE3: u8 = 0x12;
pub const MODE_TELE5: u8 = 0x13;

pub const CMD_STILL: u8 = 1;
// A legacy server ignores this one-byte command. Only opted-in peers
// receive the tag 2 record before a preview whose sensor state changed.
const CMD_FEEDBACK: u8 = 2;
const CMD_RAW_STILL: u8 = 3;
/// For an exact physical role, OP_ZOOM is relative to that lens (1000 = uncropped native).
/// Older peers ignore this low, single-byte feature and continue using legacy focal compensation.
const CMD_NATIVE_LENS_ZOOM: u8 = 4;
/// End the profiled startup tuple. Normal guest writes the whole 4…6 block at once.
const CMD_OPTIONS_READY: u8 = 6;
/// Low optional byte inside 4…6 is ignored by older hosts; no extended logical
/// command may be sent until a matching exact frame commits the handshake.
const CMD_LOGICAL_GROUP: u8 = 9;
/// Optional initial zoom encoded entirely as ignored low bytes for older hosts.
const CMD_LOGICAL_GROUP_AT: u8 = 10;
/// Experimental LPV1 unbound PRIVATE session; explicit request, never implicit fallback.
const CMD_PRIVATE_GROUP_AT: u8 = 11;
/// Ordinary logical rear Photo: dedicated processed still plus continuous preview.
const CMD_PHOTO_GROUP_AT: u8 = 13;
// Optional atomic capability. Older parsers ignore 14 outside the seven zoom digits.
const CMD_APPLIED_ZOOM: u8 = 14;
const GROUP_DIGIT_BASE: u8 = 12; // seven base-4 digits for a 14-bit milli ratio
const GROUP_ZOOM_DIGITS: u8 = 7;
const TAG_LOGICAL_GROUP: u8 = 7;
const TAG_PRIVATE_GROUP: u8 = 8;
const TAG_PHOTO_GROUP: u8 = 11;
const TAG_STILL_ROLE: u8 = 12;
const TAG_APPLIED_ZOOM: u8 = 13; // one u32 milli ratio for the next image (0 = unknown)
const OP_GROUP_ZOOM: u8 = 0x28;
const OP_HIGHRES_PHOTO: u8 = 0x29;
// Terminal proof that this explicitly requested Photo24 route is unavailable.
// A new native 12MP graph/socket is required; no pixels or shutter are retried.
const PHOTO24_FAILURE_HEADER: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, b'P', b'2', b'4', b'F', 1, 0, 0, 0];
const PHOTO24_FAILURE_TAG: u8 = 18;

fn photo24_failure_eligible(error: i32) -> bool {
    matches!(error, libc::ENOTSUP | libc::EPROTO | libc::EIO | libc::ENOMEM | libc::ENOSYS)
}

fn send_photo24_failure(peer: RawFd, header_sent: bool) {
    let bytes: &[u8] = if header_sent { &[PHOTO24_FAILURE_TAG] } else { &PHOTO24_FAILURE_HEADER };
    // A terminal marker may be sent only when no other packet is pending.
    // A short/nonblocking send terminates without valid proof (no wire retry).
    // SAFETY: peer is a live socket descriptor; bytes outlives the nonblocking send.
    if unsafe { libc::send(peer, bytes.as_ptr().cast(), bytes.len(), libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT) }
        == bytes.len() as isize
    {
        logi!("ikernel: camera: verified Photo24 unavailable; new native 12MP graph required");
    }
}

fn highres_role_mask(size: (u32, u32)) -> u8 {
    if size == onecamera::msg::HIGHRES_PHOTO_SIZES[0] {
        LOGICAL_REAR_ROLES
    } else {
        1 << OC_ROLE_WIDE
    }
}

fn valid_highres_zoom(size: (u32, u32), zoom: u32, required: bool) -> bool {
    (!required && zoom == 0) || onecamera::msg::highres_photo_zoom_allowed(size, zoom)
}
const LOGICAL_REAR_ROLES: u8 =
    (1 << OC_ROLE_WIDE) | (1 << OC_ROLE_ULTRAWIDE) | (1 << OC_ROLE_TELE3) | (1 << OC_ROLE_TELE5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeStart {
    role: Option<u32>,
    size: Option<(u32, u32)>,
    fps: Option<u32>,
    raw: bool,
    shared_photo: bool,
    strict_nv12: bool,
    photo_group: bool,
    feedback: bool,
    applied_zoom: bool,
    logical: bool,
    private: bool,
    initial_group_zoom: Option<u32>,
    highres: Option<(u32, u32)>,
}
const START_OPTIONS_WINDOW: Duration = Duration::from_millis(40);
pub const OP_SELECT_ROLE: u8 = 0x10;
pub const OP_AF_MODE: u8 = 0x14;
pub const OP_AF_TRIGGER: u8 = 0x15;
pub const OP_AF_REGION: u8 = 0x16;
pub const OP_FOCUS_DISTANCE: u8 = 0x17;
pub const OP_AE_MODE: u8 = 0x18;
pub const OP_AE_LOCK: u8 = 0x19;
pub const OP_AE_BIAS: u8 = 0x1a;
pub const OP_AE_REGION: u8 = 0x1b;
pub const OP_ISO: u8 = 0x1c;
pub const OP_EXPOSURE_DURATION: u8 = 0x1d;
pub const OP_ZOOM: u8 = 0x1e;
pub const OP_FLASH_MODE: u8 = 0x1f;
pub const OP_TORCH_LEVEL: u8 = 0x20;
pub const OP_RESET_CONTROLS: u8 = 0x21;
/// Optional pre-start preview target resolution `[width: u32 LE, height: u32 LE]`.
pub const OP_SET_SIZE: u8 = 0x22;
pub const OP_FOCUS_POSITION: u8 = 0x23;
pub const OP_RAW_RENDERED: u8 = 0x24;
/// Optional pre-start requested frame rate `[fps: u32 LE]`.
pub const OP_SET_FPS: u8 = 0x25;

const MAX_CTRL_PAYLOAD: usize = 64;
const DEFAULT_W: u32 = 1920;
const DEFAULT_H: u32 = 1080;
const DEFAULT_FPS: u32 = 30;
const HEADER_LEN: usize = 9; // tag (1) + timestamp_ns (8)
const START_ACK_TIMEOUT_MS: i32 = 8_000;
const STOP_ACK_TIMEOUT_MS: i32 = 2_000;
/// Maximum time a peer may make zero forward progress reading a frame before closing `camera.sock`.
/// Software H.264 video recording (`H264SW.videocodec`) and QuickTime writer setup can stall the synchronous guest
/// `pump()` thread for several seconds; a short 2 s blocking `SO_SNDTIMEO` prematurely killed active recordings.
const WRITE_STALL_TIMEOUT_MS: i32 = 15_000;
const PEER_SNDBUF_BYTES: libc::c_int = 4 * 1024 * 1024;

/// Decoded command sent by `ISP.mediacapture` over `camera.sock`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GuestCommand {
    /// Legacy 1-byte still shutter trigger (`0x01`).
    Still,
    Feedback,
    RawStill,
    NativeStart(NativeStart),
    RawRendered(u8),
    SharedReady(u64),
    SharedRelease(u64, u64, u32),
    /// Multi-lens role selection (`OC_ROLE_*`).
    SelectRole(u32),
    /// Wide-relative group zoom in milli-units; independent of legacy lens-local OP_ZOOM.
    GroupZoom(u32),
    /// Live capture control (AF, AE, exposure bias, ISO, duration, zoom, flash, reset).
    Control(CameraControl),
    /// Torch brightness in milli-units (`0..=1000`).
    Torch(u32),
    /// Guest-requested preview stream resolution `(width, height)`.
    SetSize(u32, u32),
    /// Guest-requested preview frame rate in frames per second.
    SetFps(u32),
}

/// Stateful stream parser for mixed legacy 1-byte shutter (`0x01`) and extended length-prefixed
/// `[opcode >= 0x10, len <= 64, payload...]` camera control packets over `SOCK_STREAM`.
#[derive(Default)]
pub struct ControlStreamParser {
    opcode: Option<u8>,
    expected_len: Option<usize>,
    buf: Vec<u8>,
    native_start: Option<NativeStart>,
    native_shared_dynamic: bool,
    native_retired_companion: bool,
    group_zoom_digits: Option<(u8, u32)>,
    /// A trailing standalone FPS packet can be a stale Photo AE hint. The exact
    /// tuple owns the rate until another atomic Start on this socket.
    fixed_movie: bool,
}

impl ControlStreamParser {
    // iKernel sends the mode before open() returns in the guest. A warm helper
    // can be ready before the provider sends its first options. Bound the wait
    // from the selector, including helper setup, and keep Stop interruptible.
    fn initial_batch(&mut self, fd: RawFd, stop: RawFd, opened: Instant, out: &mut Vec<GuestCommand>) -> bool {
        let left = START_OPTIONS_WINDOW.saturating_sub(opened.elapsed());
        if !left.is_zero() {
            let mut fds = [
                libc::pollfd { fd, events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: stop, events: libc::POLLIN, revents: 0 },
            ];
            // SAFETY: two valid stack descriptors, with a single bounded wait.
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, left.as_millis() as i32) };
            if fds[1].revents != 0 || (rc < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted) {
                return false;
            }
        }
        self.read_complete_batch(fd, stop, out)
    }

    /// Never commit a prefix of a profiled start (e.g. UHD60 before the later tele selector).
    /// A guest can split the small packet across writes, but cannot hold the old camera indefinitely.
    fn read_complete_batch(&mut self, fd: RawFd, stop: RawFd, out: &mut Vec<GuestCommand>) -> bool {
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            if !self.read_batch(fd, out) {
                return false;
            }
            if self.native_start.is_none() {
                return true;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() || out.len() >= 64 {
                if self.native_start.as_ref().is_some_and(|start| start.private) {
                    loge!("ikernel: camera: incomplete PRIVATE startup options (deadline or command bound)");
                }
                return false;
            }
            let mut fds = [
                libc::pollfd { fd, events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: stop, events: libc::POLLIN, revents: 0 },
            ];
            // SAFETY: only the two live descriptors in this stack array are polled.
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, rem.as_millis().max(1) as i32) };
            if rc < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if rc <= 0 || fds[1].revents != 0 || fds[0].revents & libc::POLLIN == 0 {
                if self.native_start.as_ref().is_some_and(|start| start.private) && fds[1].revents == 0 {
                    loge!("ikernel: camera: PRIVATE startup tuple timed out or peer closed before OPTIONS_READY");
                }
                return false;
            }
        }
    }

    fn emit(&mut self, cmd: GuestCommand, out: &mut Vec<GuestCommand>) -> Result<(), ()> {
        if let Some(start) = self.native_start.as_mut() {
            match cmd {
                GuestCommand::SelectRole(role) if start.role.is_none() => start.role = Some(role),
                GuestCommand::SetSize(w, h) if start.size.is_none() => start.size = Some((w, h)),
                GuestCommand::SetFps(fps) if start.fps.is_none() => start.fps = Some(fps),
                GuestCommand::Feedback => start.feedback = true,
                GuestCommand::RawStill => start.raw = true,
                _ => return Err(()),
            }
        } else if matches!(cmd, GuestCommand::SetFps(120)) {
            return Err(());
        } else if self.fixed_movie && matches!(cmd, GuestCommand::SetFps(_)) {
            // Older providers may replay this just after OPTIONS_READY. Do not
            // demote Video to Legacy if coalesced, or terminate it if split.
            return Ok(());
        } else {
            // Collapse only adjacent zoom steps. Native starts, shutters and controls
            // are barriers and must retain their relative order in this read batch.
            if matches!(
                (&cmd, out.last()),
                (
                    GuestCommand::Control(CameraControl::ZoomRatio(_)),
                    Some(GuestCommand::Control(CameraControl::ZoomRatio(_)))
                ) | (GuestCommand::GroupZoom(_), Some(GuestCommand::GroupZoom(_)))
            ) {
                out.pop();
            }
            out.push(cmd);
        }
        Ok(())
    }

    // Each byte can finish at most one command. Leave excess bytes in the
    // level-triggered socket and retain only the current partial payload.
    fn read_batch(&mut self, fd: RawFd, out: &mut Vec<GuestCommand>) -> bool {
        const MAX_COMMANDS: usize = 64;
        let mut buf = [0u8; MAX_COMMANDS];
        let mut remaining = 4096usize;
        while remaining > 0 && out.len() < MAX_COMMANDS {
            let size = remaining.min(MAX_COMMANDS - out.len());
            // SAFETY: size never exceeds the writable buffer.
            let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), size, libc::MSG_DONTWAIT) };
            if n < 0 {
                return matches!(
                    io::Error::last_os_error().kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                );
            }
            if n == 0 {
                return false;
            }
            if self.feed(&buf[..n as usize], out).is_err() {
                // Never log packet contents or apply a prefix of an invalid startup/control packet.
                loge!("ikernel: camera: malformed startup/control packet; closing peer");
                return false;
            }
            remaining -= n as usize;
        }
        true
    }

    fn feed(&mut self, bytes: &[u8], out: &mut Vec<GuestCommand>) -> Result<(), ()> {
        for &b in bytes {
            if let Some((remaining, value)) = self.group_zoom_digits.take() {
                if !(GROUP_DIGIT_BASE..=15).contains(&b) {
                    if self.native_start.as_ref().is_some_and(|start| start.private) {
                        loge!("ikernel: camera: malformed PRIVATE initial zoom encoding");
                    }
                    return Err(());
                }
                let value = (value << 2) | u32::from(b - GROUP_DIGIT_BASE);
                if remaining == 1 {
                    if !(600..=5000).contains(&value) {
                        if self.native_start.as_ref().is_some_and(|start| start.private) {
                            loge!("ikernel: camera: PRIVATE initial zoom outside supported range");
                        }
                        return Err(());
                    }
                    self.native_start.as_mut().ok_or(())?.initial_group_zoom = Some(value);
                } else {
                    self.group_zoom_digits = Some((remaining - 1, value));
                }
                continue;
            }
            match (self.opcode, self.expected_len) {
                (None, _) => {
                    if b == CMD_STILL {
                        self.emit(GuestCommand::Still, out)?;
                    } else if b == CMD_FEEDBACK {
                        self.emit(GuestCommand::Feedback, out)?;
                    } else if b == CMD_RAW_STILL {
                        self.emit(GuestCommand::RawStill, out)?;
                    } else if b == CMD_NATIVE_LENS_ZOOM {
                        if self.native_start.replace(NativeStart::default()).is_some() {
                            return Err(());
                        }
                        self.native_shared_dynamic = false;
                        self.native_retired_companion = false;
                    } else if matches!(
                        b,
                        CMD_LOGICAL_GROUP | CMD_LOGICAL_GROUP_AT | CMD_PRIVATE_GROUP_AT | CMD_PHOTO_GROUP_AT
                    ) {
                        if let Some(start) = &mut self.native_start {
                            if start.logical {
                                if start.private || b == CMD_PRIVATE_GROUP_AT {
                                    loge!("ikernel: camera: duplicate PRIVATE/logical startup option");
                                }
                                return Err(());
                            }
                            start.logical = true;
                            start.private = b == CMD_PRIVATE_GROUP_AT;
                            start.photo_group = b == CMD_PHOTO_GROUP_AT;
                            if b != CMD_LOGICAL_GROUP {
                                self.group_zoom_digits = Some((GROUP_ZOOM_DIGITS, 0));
                            }
                        } else if matches!(b, CMD_PRIVATE_GROUP_AT | CMD_PHOTO_GROUP_AT) {
                            loge!("ikernel: camera: group option outside profiled startup");
                            return Err(());
                        }
                    } else if b == CMD_APPLIED_ZOOM {
                        if let Some(start) = &mut self.native_start {
                            if start.applied_zoom {
                                return Err(());
                            }
                            start.applied_zoom = true;
                        }
                    } else if b == shared_nv12::DYNAMIC_REQUEST {
                        self.native_shared_dynamic |= self.native_start.is_some();
                    } else if b == shared_nv12::STRICT_REQUEST {
                        let start = self.native_start.as_mut().ok_or(())?;
                        if !self.native_shared_dynamic || start.strict_nv12 {
                            return Err(());
                        }
                        start.strict_nv12 = true;
                    } else if b == shared_nv12::PHOTO_REQUEST {
                        let start = self.native_start.as_mut().ok_or(())?;
                        if !self.native_shared_dynamic || start.shared_photo {
                            return Err(());
                        }
                        start.shared_photo = true;
                    } else if b == shared_nv12::RETIRED_COMPANION_REQUEST {
                        // Marker8 is valid only once per atomic startup; never a live retrofit.
                        if self.native_start.is_none() || self.native_retired_companion {
                            return Err(());
                        }
                        self.native_retired_companion = true;
                    } else if b == CMD_OPTIONS_READY {
                        if let Some(start) = self.native_start.take() {
                            if self.native_retired_companion
                                && (!start.private
                                    || !start.logical
                                    || start.raw
                                    || !start.feedback
                                    || !self.native_shared_dynamic
                                    || start.size != Some((3840, 2160))
                                    || start.fps != Some(60))
                            {
                                return Err(());
                            }
                            if start.private
                                && (start.initial_group_zoom.is_none()
                                    || !start.feedback
                                    || start.raw
                                    || start.fps.is_none()
                                    || start.size.is_none())
                            {
                                // RAW capability was mistakenly sent with the previously composed
                                // experimental guest packet; it is not allowed on this video lane.
                                loge!(
                                    "ikernel: camera: rejected PRIVATE startup raw={} feedback={} zoom={} size={} fps={} (no HAL start)",
                                    start.raw, start.feedback, start.initial_group_zoom.is_some(),
                                    start.size.is_some(), start.fps.is_some()
                                );
                                return Err(());
                            }
                            if (start.shared_photo && (start.fps.is_some() || (start.logical && !start.photo_group)))
                                || (start.photo_group
                                    && (!start.shared_photo || !start.feedback || start.initial_group_zoom.is_none()))
                            {
                                return Err(());
                            }
                            if start.highres.is_some_and(|size| {
                                !(start.fps.is_none()
                                    && start.strict_nv12
                                    && start.shared_photo
                                    && start.photo_group
                                    && start.logical
                                    && start.feedback
                                    && start.applied_zoom
                                    && !start.raw
                                    && !start.private
                                    && start.role.is_some_and(|role| {
                                        highres_role_mask(size) & (1u8.checked_shl(role).unwrap_or(0)) != 0
                                    })
                                    && start.size.is_none_or(|size| size == onecamera::msg::HIGHRES_PHOTO_PREVIEW)
                                    && start
                                        .initial_group_zoom
                                        .is_some_and(|z| onecamera::msg::highres_photo_zoom_allowed(size, z)))
                            }) {
                                return Err(());
                            }
                            if start.applied_zoom && !(start.logical && start.feedback) {
                                return Err(());
                            }
                            if start.fps.is_some() && start.size.is_none() {
                                return Err(());
                            }
                            self.fixed_movie = start.fps.is_some();
                            out.push(GuestCommand::NativeStart(start));
                        }
                    } else if b >= 0x10 {
                        self.opcode = Some(b);
                        self.expected_len = None;
                        self.buf.clear();
                    }
                }
                (Some(op), None) => {
                    let len = b as usize;
                    if len > MAX_CTRL_PAYLOAD {
                        return Err(());
                    } else if len == 0 {
                        self.emit(decode_extended_command(op, &[]).ok_or(())?, out)?;
                        self.opcode = None;
                    } else {
                        self.expected_len = Some(len);
                    }
                }
                (Some(op), Some(len)) => {
                    self.buf.push(b);
                    if self.buf.len() >= len {
                        if op == OP_HIGHRES_PHOTO {
                            let start = self.native_start.as_mut().ok_or(())?;
                            let size = match self.buf.as_slice() {
                                [1] => onecamera::msg::HIGHRES_PHOTO_SIZES[0],
                                [2] => onecamera::msg::HIGHRES_PHOTO_SIZES[1],
                                _ => return Err(()),
                            };
                            if start.highres.replace(size).is_some() {
                                return Err(());
                            }
                        } else {
                            self.emit(decode_extended_command(op, &self.buf[..len]).ok_or(())?, out)?;
                        }
                        self.opcode = None;
                        self.expected_len = None;
                        self.buf.clear();
                    }
                }
            }
        }
        Ok(())
    }
}

fn read_i32_le(p: &[u8], off: usize) -> i32 {
    i32::from_le_bytes(p[off..off + 4].try_into().unwrap())
}

fn read_u32_le(p: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(p[off..off + 4].try_into().unwrap())
}

fn read_f32_le(p: &[u8], off: usize) -> f32 {
    f32::from_le_bytes(p[off..off + 4].try_into().unwrap())
}

fn read_i64_le(p: &[u8], off: usize) -> i64 {
    i64::from_le_bytes(p[off..off + 8].try_into().unwrap())
}

fn decode_region(p: &[u8]) -> Option<MeteringRegion> {
    if p.len() != 20 {
        return None;
    }
    Some(MeteringRegion {
        x0: read_i32_le(p, 0),
        y0: read_i32_le(p, 4),
        x1: read_i32_le(p, 8),
        y1: read_i32_le(p, 12),
        weight: read_i32_le(p, 16),
    })
}

fn decode_extended_command(opcode: u8, payload: &[u8]) -> Option<GuestCommand> {
    match opcode {
        shared_nv12::READY if payload.len() == 8 => Some(GuestCommand::SharedReady(read_i64_le(payload, 0) as u64)),
        shared_nv12::RELEASE if payload.len() == 20 => Some(GuestCommand::SharedRelease(
            read_i64_le(payload, 0) as u64,
            read_i64_le(payload, 8) as u64,
            read_u32_le(payload, 16),
        )),
        OP_GROUP_ZOOM if payload.len() == 4 => {
            let z = read_u32_le(payload, 0);
            (600..=5000).contains(&z).then_some(GuestCommand::GroupZoom(z))
        }
        OP_SELECT_ROLE if payload.len() == 1 => {
            let role = u32::from(payload[0]);
            matches!(role, OC_ROLE_WIDE | OC_ROLE_FRONT | OC_ROLE_ULTRAWIDE | OC_ROLE_TELE3 | OC_ROLE_TELE5)
                .then_some(GuestCommand::SelectRole(role))
        }
        OP_AF_MODE if payload.len() == 1 => Some(GuestCommand::Control(CameraControl::AfMode(payload[0]))),
        OP_AF_TRIGGER if payload.len() == 1 => Some(GuestCommand::Control(CameraControl::AfTrigger(payload[0]))),
        OP_AF_REGION => decode_region(payload).map(|r| GuestCommand::Control(CameraControl::AfRegion(r))),
        OP_FOCUS_DISTANCE if payload.len() == 4 => {
            Some(GuestCommand::Control(CameraControl::FocusDistance(read_f32_le(payload, 0))))
        }
        OP_FOCUS_POSITION if payload.len() == 4 => {
            let position = read_f32_le(payload, 0);
            (0.0..=1.0).contains(&position).then_some(GuestCommand::Control(CameraControl::FocusPosition(position)))
        }
        OP_AE_MODE if payload.len() == 1 => Some(GuestCommand::Control(CameraControl::AeMode(payload[0]))),
        OP_AE_LOCK if payload.len() == 1 => Some(GuestCommand::Control(CameraControl::AeLock(payload[0] != 0))),
        OP_AE_BIAS if payload.len() == 4 => {
            Some(GuestCommand::Control(CameraControl::AeBiasMilliEv(read_i32_le(payload, 0))))
        }
        OP_AE_REGION => decode_region(payload).map(|r| GuestCommand::Control(CameraControl::AeRegion(r))),
        OP_ISO if payload.len() == 4 => Some(GuestCommand::Control(CameraControl::Iso(read_i32_le(payload, 0)))),
        OP_EXPOSURE_DURATION if payload.len() == 8 => {
            Some(GuestCommand::Control(CameraControl::ExposureDurationNs(read_i64_le(payload, 0))))
        }
        OP_ZOOM if payload.len() == 4 => {
            let zoom_milli = read_u32_le(payload, 0);
            (zoom_milli > 0).then_some(GuestCommand::Control(CameraControl::ZoomRatio(zoom_milli as f32 / 1000.0)))
        }
        OP_FLASH_MODE if payload.len() == 1 => Some(GuestCommand::Control(CameraControl::FlashMode(payload[0]))),
        OP_TORCH_LEVEL if payload.len() == 4 => Some(GuestCommand::Torch(read_u32_le(payload, 0).min(1000))),
        OP_RESET_CONTROLS if payload.is_empty() => Some(GuestCommand::Control(CameraControl::Reset)),
        OP_RAW_RENDERED if payload.len() == 1 && payload[0] <= 4 => Some(GuestCommand::RawRendered(payload[0])),
        OP_SET_SIZE if payload.len() == 8 => {
            let w = read_u32_le(payload, 0);
            let h = read_u32_le(payload, 4);
            (w >= 320
                && h >= 240
                && w <= onecamera::proto::CAM_HELPER_PREVIEW_MAX_WIDTH
                && h <= onecamera::proto::CAM_HELPER_PREVIEW_MAX_HEIGHT
                && w & 1 == 0
                && h & 1 == 0)
                .then_some(GuestCommand::SetSize(w, h))
        }
        OP_SET_FPS if payload.len() == 4 => {
            let fps = read_u32_le(payload, 0);
            matches!(fps, 24 | 30 | 60 | 120).then_some(GuestCommand::SetFps(fps))
        }
        _ => None,
    }
}

fn bind_stream(path: &str) -> io::Result<OwnedFd> {
    let cpath = CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: sockaddr_un contains only an integer family and a byte array, both valid when zeroed.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let bytes = cpath.as_bytes_with_nul();
    if bytes.len() > addr.sun_path.len() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    for (d, &s) in addr.sun_path.iter_mut().zip(bytes.iter()) {
        *d = s as libc::c_char;
    }
    // SAFETY: unlinks stale socket path, binds AF_UNIX SOCK_STREAM listener.
    unsafe {
        let _ = libc::unlink(cpath.as_ptr());
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let owned = OwnedFd::from_raw_fd(fd);
        let len = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len()) as libc::socklen_t;
        if libc::bind(owned.as_raw_fd(), (&raw const addr).cast(), len) != 0 || libc::listen(owned.as_raw_fd(), 4) != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(owned)
    }
}

fn new_eventfd() -> io::Result<OwnedFd> {
    // SAFETY: creates a non-blocking, CLOEXEC eventfd.
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fresh descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn signal_eventfd(fd: RawFd) {
    let one: u64 = 1;
    // SAFETY: writes 8 bytes to our eventfd.
    unsafe { libc::write(fd, (&raw const one).cast(), 8) };
}

fn drain_eventfd(fd: RawFd) {
    let mut val: u64 = 0;
    // SAFETY: non-blocking 8-byte read from eventfd.
    unsafe { libc::read(fd, (&raw mut val).cast(), 8) };
}

fn set_send_buffer_size(fd: RawFd, bytes: libc::c_int) {
    // SAFETY: best-effort SO_SNDBUF increase so a 1920x1080 NV12 frame fits without stalling on the
    // default 212 KiB Linux AF_UNIX buffer.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&raw const bytes).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

fn monotonic_now_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime(CLOCK_MONOTONIC) fills ts.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) } == 0 && ts.tv_sec >= 0 && ts.tv_nsec >= 0 {
        (ts.tv_sec as u64).saturating_mul(1_000_000_000).saturating_add(ts.tv_nsec as u64).max(1)
    } else {
        1
    }
}

/// Ensures frame timestamps delivered to `ISP.mediacapture` / `BWQuickTimeMovieFileSinkNode` are non-zero and strictly
/// monotonic even across dynamic lens switches (`SelectRole`) or backend timestamp glitches.
pub fn monotonic_frame_ts(raw_ts_ns: u64, last_ts_ns: &mut u64) -> u64 {
    let ts = if raw_ts_ns > 0 { raw_ts_ns } else { monotonic_now_ns() };
    let clamped = if *last_ts_ns > 0 && ts <= *last_ts_ns { last_ts_ns.saturating_add(1) } else { ts };
    *last_ts_ns = clamped;
    clamped
}

fn same_uid(fd: RawFd) -> bool {
    // SAFETY: getsockopt(SO_PEERCRED) fills ucred.
    unsafe {
        let mut cred: libc::ucred = std::mem::zeroed();
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) == 0
            && cred.uid == libc::getuid()
    }
}

/// Non-blocking, framing-preserving stream transmitter for `camera.sock`.
///
/// Keep the current frame in its original buffer until the guest drains it. The
/// socket may stall in the middle of the dimensions, tag, timestamp, or pixels.
/// Only offsets change on a short write. The helper's ring coalesces new preview
/// frames while controls, camera switches and shutdown remain responsive.
struct StreamTx {
    feedback: bool,
    raw_still: bool,
    sending_raw: bool,
    pending_renders: u32,
    last_feedback: Option<(u32, u32)>,
    // Target refused by the host; deliver the result alongside the next actual frame.
    refused_physical: Option<u32>,
    /// Nonzero only after a negotiated, frame-proven logical Start.
    logical_roles: u8,
    logical_photo: bool,
    applied_zoom: bool,
    prefix: Vec<u8>,
    raw: Vec<u8>,
    packet: Vec<u8>,
    packed: bool,
    bytes: usize,
    off: usize,
    last_progress: Instant,
    shared: Option<shared_nv12::Arena>,
    shared_candidate: Option<usize>,
    highres: Option<(u32, u32)>,
    highres_arena: Option<shared_nv12::Arena>,
    highres_offer_pending: bool,
    shared_required: bool,
    shared_direct: bool,
    last_shared_route: Option<(u32, u32, u32, u32, bool)>,
    offer_tag_pending: bool,
    pending_shared_descriptor: Option<shared_nv12::Token>,
}

impl StreamTx {
    fn new() -> Self {
        Self {
            prefix: Vec::with_capacity(16 + 6 + HEADER_LEN),
            feedback: false,
            raw_still: false,
            sending_raw: false,
            pending_renders: 0,
            last_feedback: None,
            refused_physical: None,
            logical_roles: 0,
            logical_photo: false,
            applied_zoom: false,
            raw: vec![0; OC_FRAME_BYTES_MAX as usize],
            packet: Vec::new(),
            packed: false,
            bytes: 0,
            off: 0,
            last_progress: Instant::now(),
            shared: None,
            shared_candidate: None,
            highres: None,
            highres_arena: None,
            highres_offer_pending: false,
            shared_required: false,
            shared_direct: false,
            last_shared_route: None,
            offer_tag_pending: false,
            pending_shared_descriptor: None,
        }
    }

    fn is_busy(&self) -> bool {
        self.off < self.prefix.len() + self.bytes
    }

    fn raw_rendered(&mut self, status: u8) {
        if self.pending_renders != 0 {
            self.pending_renders -= 1;
            let result = match status {
                1 => "ok (vImage)",
                2 => "ok (software fallback)",
                3 => "ok (Apple CIRAWFilter)",
                4 => "ok (Apple CIImage DNG)",
                _ => "failed",
            };
            logi!("ikernel: camera: RAW16 guest render {}", result);
        }
    }

    fn remaining_ms(&self, stall_timeout_ms: i32) -> i32 {
        let limit = Duration::from_millis(stall_timeout_ms.max(1) as u64);
        limit.saturating_sub(self.last_progress.elapsed()).as_millis().clamp(0, i32::MAX as u128) as i32
    }

    fn timed_out(&self, stall_timeout_ms: i32) -> bool {
        self.is_busy() && self.last_progress.elapsed() >= Duration::from_millis(stall_timeout_ms.max(1) as u64)
    }

    fn shared_blocked(&self) -> bool {
        self.shared.as_ref().is_some_and(|arena| arena.free().is_none())
    }

    fn still_blocked(&self) -> bool {
        if self.highres.is_some() {
            self.highres_arena.as_ref().is_none_or(|a| a.free().is_none())
        } else {
            self.shared_blocked()
        }
    }
    fn highres_ready(&self) -> bool {
        self.highres.is_none() || self.highres_arena.as_ref().is_some_and(|a| a.active())
    }
    fn arena_for_epoch(&mut self, epoch: u64) -> Result<&mut shared_nv12::Arena, ()> {
        if self.highres_arena.as_ref().is_some_and(|a| a.matches_epoch(epoch)) {
            self.highres_arena.as_mut().ok_or(())
        } else {
            self.shared.as_mut().filter(|a| a.matches_epoch(epoch)).ok_or(())
        }
    }
    fn shared_timeout(&self, limit: Duration, now: Instant) -> Option<Duration> {
        [self.shared.as_ref(), self.highres_arena.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|a| a.timeout(limit, now))
            .min()
    }
    fn read_preview(&mut self, camera: &Camera, role: u32, frame: &mut OcFrame) -> Result<u32, ReadError> {
        match camera.frame_for_role_with_zoom(role, frame, &mut self.raw) {
            Err(ReadError::TooBig) => {
                let needed = frame.bytes as usize;
                if needed <= self.raw.len() || needed > CAM_HELPER_PREVIEW_BYTES_MAX as usize {
                    return Err(ReadError::Corrupt);
                }
                self.raw = vec![0; needed];
                camera.frame_for_role_with_zoom(role, frame, &mut self.raw)
            }
            result => result,
        }
    }

    fn read_still(&mut self, camera: &Camera, role: u32, tag: u32, frame: &mut OcFrame) -> Result<u32, ReadError> {
        // TooBig returns the verified header without consuming the slot. Retry once
        // with exactly the required bytes. Do not copy the previous preview on growth.
        let logical = self.logical_photo;
        let read = |frame: &mut OcFrame, dst: &mut [u8]| {
            if logical {
                camera.logical_photo_still_with_zoom(tag, frame, dst)
            } else {
                camera.still_frame_for_role(role, frame, dst).map(|()| 0)
            }
        };
        match read(frame, &mut self.raw) {
            Err(ReadError::TooBig) => {
                let needed = frame.bytes as usize;
                if needed <= self.raw.len() || needed > OC_RAW_STILL_BYTES_MAX {
                    return Err(ReadError::Corrupt);
                }
                self.raw = vec![0; needed];
                read(frame, &mut self.raw)
            }
            result => result,
        }
    }

    // Offer exactly once, after the first real frame fixes the wire geometry.
    fn offer_shared(&mut self, fd: RawFd, slot_bytes: usize) -> Result<(), ()> {
        let arena = shared_nv12::Arena::create(slot_bytes).map_err(|e| {
            loge!("ikernel: camera: required shared NV12 allocation failed ({})", e);
        })?;
        arena.append_offer(&mut self.prefix);
        self.shared = Some(arena);
        self.offer_tag_pending = true;
        self.last_progress = Instant::now();
        self.flush(fd)
    }

    fn offer_highres(&mut self, fd: RawFd) -> Result<(), ()> {
        let size = shared_nv12::highres_bytes(self.highres.ok_or(())?).ok_or(())?;
        let arena = shared_nv12::Arena::create_highres(size).map_err(|_| ())?;
        arena.append_offer(&mut self.prefix);
        self.highres_arena = Some(arena);
        self.highres_offer_pending = true;
        self.offer_tag_pending = true;
        self.last_progress = Instant::now();
        self.flush(fd)
    }
    fn confirm_shared(&mut self, epoch: u64) -> Result<(), ()> {
        if self.is_busy() {
            return Err(());
        }
        if epoch == 0 {
            loge!("ikernel: camera: guest declined required shared NV12");
            return Err(());
        }
        self.arena_for_epoch(epoch)?.confirm(epoch)?;
        logi!("ikernel: camera: shared NV12 V2 ready");
        Ok(())
    }

    fn shared_route_changed(&mut self) {
        // Wire geometry and leases survive a lens change.
        self.shared_direct = false;
        self.last_shared_route = None;
    }

    fn send_feedback(&mut self, frame: &OcFrame, zoom: u32) {
        if self.feedback {
            // Keep the ring role as the session identity. On a logical route
            // the physical lens is result metadata for THIS buffer, or unknown.
            let role = if self.logical_roles == 0 { frame.role } else { frame.logical_active_role().unwrap_or(0) };
            // Tagged feedback, not a new packet. Bits 12..15 of the physical
            // metadata are never 9..13 (logical result roles are 0..5).
            // Old guests use the focus/AE fields outside this nibble.
            let mut metadata = frame.reserved[1];
            if let Some(wanted) = self.refused_physical.take() {
                if self.logical_roles == 0 && (1..=5).contains(&wanted) && wanted != role {
                    metadata = (metadata & !0xf000) | ((8 | wanted) << 12);
                }
            }
            let current = (role, metadata);
            if self.logical_roles != 0 && self.last_feedback.is_none_or(|(old, _)| old != role) {
                logi!(
                    "ikernel: camera: logical active role={} frame={} timestamp_ns={} applied_zoom_milli={}",
                    role,
                    frame.sequence,
                    frame.timestamp_ns,
                    zoom
                );
            }
            if self.last_feedback != Some(current) {
                self.prefix.extend_from_slice(&[2, role as u8]);
                self.prefix.extend_from_slice(&current.1.to_le_bytes());
                self.last_feedback = Some(current);
            }
        }
    }

    // Emit the optional ring sideband only for the negotiated logical peer.
    // Attach it to this image, not the previous frame or the latest control request.
    fn image_metadata(&mut self, frame: &OcFrame, zoom: u32, still: bool) {
        if !still {
            self.send_feedback(frame, zoom);
        }
        if self.applied_zoom && self.logical_roles != 0 {
            self.prefix.push(TAG_APPLIED_ZOOM);
            let milli = if (600..=5000).contains(&zoom) { zoom } else { 0 };
            self.prefix.extend_from_slice(&milli.to_le_bytes());
        }
        if still && self.logical_photo {
            self.prefix.extend_from_slice(&[TAG_STILL_ROLE, frame.role as u8]);
        }
    }

    fn send_shared(
        &mut self,
        fd: RawFd,
        frame: &OcFrame,
        slot: usize,
        ts_ns: u64,
        still: bool,
        zoom: u32,
    ) -> Result<(), ()> {
        if let Some(size) = self.highres {
            let target = if still { size } else { onecamera::msg::HIGHRES_PHOTO_PREVIEW };
            if !valid_highres_zoom(size, zoom, still)
                || frame.orientation != 90
                || frame.status != 0
                || (frame.width, frame.height) != target
                || frame.stride != frame.width
                || (if still { shared_nv12::highres_bytes(target) } else { shared_nv12::slot_bytes(target) })
                    != Some(frame.bytes as usize)
                || self.check_logical_photo(frame, target, still).is_err()
            {
                return Err(());
            }
        }
        self.image_metadata(frame, zoom, still);
        let arena = if still && self.highres.is_some() { self.highres_arena.as_mut() } else { self.shared.as_mut() }
            .ok_or(())?;
        let token = arena.publish(slot, ts_ns, still, &mut self.prefix)?;
        self.pending_shared_descriptor = Some(token);
        let route = (frame.role, frame.width, frame.height, frame.fps, self.shared_direct);
        if still {
            logi!(
                "ikernel: camera: queued V2 still role={} source={}x{} epoch={} seq={}",
                frame.role,
                frame.width,
                frame.height,
                token.epoch,
                token.sequence
            );
        } else if self.last_shared_route != Some(route) {
            // Source FPS is requested/negotiated, not a delivered-frame measurement.
            logi!(
                "ikernel: camera: queued V2 preview role={} source={}x{}@{} path={} epoch={}",
                frame.role,
                frame.width,
                frame.height,
                frame.fps,
                if self.shared_direct { "packed" } else { "transformed" },
                token.epoch
            );
            self.last_shared_route = Some(route);
        }
        self.last_progress = Instant::now();
        self.flush(fd)
    }

    fn check_logical_photo(&self, frame: &OcFrame, target: (u32, u32), still: bool) -> Result<(), ()> {
        let role = if still && frame.still_tag() != 0 {
            Some(frame.role)
        } else if !still && frame.role == OC_ROLE_WIDE {
            frame.logical_active_role()
        } else {
            None
        };
        (role.is_some_and(|r| r < 8 && self.logical_roles & (1u8 << r) != 0)
            && frame.format == onecamera::proto::OC_FMT_NV12
            && rotated_dimensions(frame.width, frame.height, sensor_to_guest_rotation(frame.orientation)) == target)
            .then_some(())
            .ok_or(())
    }

    // An extended Photo arena can carry two immutable geometries. Never copy,
    // resize or consume a descriptor using the larger slot stride as pixel length.
    fn send_image(
        &mut self,
        fd: RawFd,
        frame: &OcFrame,
        tag: u8,
        ts_ns: u64,
        target: (u32, u32),
        zoom: u32,
    ) -> Result<(), ()> {
        let still = tag == 1;
        if self.logical_photo {
            if self.highres.is_some_and(|size| !valid_highres_zoom(size, zoom, still)) {
                return Err(());
            }
            self.check_logical_photo(frame, target, still)?;
        }
        if still && self.highres.is_some() {
            return Err(());
        }
        if !self.shared_required || frame.format == OC_FMT_RAW16 {
            return self.send_frame(fd, frame, tag, ts_ns, target, zoom);
        }
        if frame.format != onecamera::proto::OC_FMT_NV12 {
            return Err(());
        }
        let arena = self.shared.as_mut().ok_or(())?;
        let slot = arena.free().ok_or(())?;
        let len = shared_nv12::slot_bytes(target).ok_or(())?;
        let dst = arena.writable(slot).and_then(|buf| buf.get_mut(..len)).ok_or(())?;
        let src = self.raw.get(..frame.bytes as usize).ok_or(())?;
        let direct = direct_shared_layout(frame, target);
        if !still {
            self.shared_direct = direct;
        }
        if direct {
            dst.copy_from_slice(src);
        } else if !nv12_pixels_resized(
            tag,
            frame.width,
            frame.height,
            frame.stride,
            sensor_to_guest_rotation(frame.orientation),
            target.0,
            target.1,
            src,
            dst,
        ) {
            return Err(());
        }
        self.send_shared(fd, frame, slot, ts_ns, still, zoom)
    }

    fn send_frame(
        &mut self,
        fd: RawFd,
        frame: &OcFrame,
        tag: u8,
        ts_ns: u64,
        target: (u32, u32),
        zoom: u32,
    ) -> Result<(), ()> {
        if self.shared_required && frame.format != OC_FMT_RAW16 {
            return Err(());
        }
        // Unknown packed/10-bit formats are not NV12. Reject before touching the socket
        // prefix (including its optics feedback) or publishing mislabeled image data.
        if !matches!(frame.format, onecamera::proto::OC_FMT_NV12 | OC_FMT_RAW16) {
            return Err(());
        }
        let rotation = sensor_to_guest_rotation(frame.orientation);
        if frame.format == OC_FMT_RAW16 {
            // Do not rotate or resize Bayer data: that would change its CFA pattern.
            // The 16-byte connection header continues to describe the guest's NV12 outputs.
            if !self.raw_still
                || tag != 1
                || !(2..=CAM_STILL_MAX_WIDTH).contains(&frame.width)
                || !(2..=CAM_STILL_MAX_HEIGHT).contains(&frame.height)
                || frame.stride != frame.width * 2
                || frame.bytes as usize != OC_RAW_HEADER_BYTES + (frame.stride * frame.height) as usize
                || frame.bytes as usize > self.raw.len()
            {
                return Err(());
            }
            self.raw[124..128].copy_from_slice(&rotation.to_le_bytes());
            self.sending_raw = true;
            self.prefix.push(CMD_RAW_STILL);
            self.prefix.extend_from_slice(&ts_ns.to_le_bytes());
            self.prefix.extend_from_slice(&frame.width.to_le_bytes());
            self.prefix.extend_from_slice(&frame.height.to_le_bytes());
            self.packed = false;
            self.bytes = frame.bytes as usize;
            self.last_progress = Instant::now();
            return self.flush(fd);
        }
        let dims = rotated_dimensions(frame.width, frame.height, rotation);
        let used = (frame.bytes as usize).min(self.raw.len());
        let tight = frame.width as usize * frame.height as usize * 3 / 2;
        self.image_metadata(frame, zoom, tag == 1);
        if dims == target && rotation == 0 && frame.stride == frame.width && used >= tight && tight > 0 {
            self.prefix.push(tag);
            self.prefix.extend_from_slice(&ts_ns.to_le_bytes());
            self.packed = false;
            self.bytes = tight;
        } else if pack_nv12_rotated_resized(
            tag,
            ts_ns,
            frame.width,
            frame.height,
            frame.stride,
            rotation,
            target.0,
            target.1,
            &self.raw[..used],
            &mut self.packet,
        ) {
            self.packed = true;
            self.bytes = self.packet.len();
        } else {
            return Err(());
        }
        self.last_progress = Instant::now();
        self.flush(fd)
    }

    fn flush(&mut self, fd: RawFd) -> Result<(), ()> {
        while self.offer_tag_pending {
            match (if self.highres_offer_pending { self.highres_arena.as_ref() } else { self.shared.as_ref() })
                .ok_or(())?
                .send_tag(fd)
            {
                Ok(1) => {
                    self.off = 1;
                    self.offer_tag_pending = false;
                    self.highres_offer_pending = false;
                    self.last_progress = Instant::now();
                }
                Ok(_) => return Err(()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(_) => return Err(()),
            }
        }
        let data = if self.packed { &self.packet } else { &self.raw };
        while self.is_busy() {
            let first = &self.prefix[self.off.min(self.prefix.len())..];
            let second = &data[self.off.saturating_sub(self.prefix.len())..self.bytes];
            let mut iovs = [
                libc::iovec { iov_base: first.as_ptr().cast_mut().cast(), iov_len: first.len() },
                libc::iovec { iov_base: second.as_ptr().cast_mut().cast(), iov_len: second.len() },
            ];
            // SAFETY: a zeroed msghdr has no optional address or ancillary data.
            let mut hdr: libc::msghdr = unsafe { std::mem::zeroed() };
            hdr.msg_iov = iovs.as_mut_ptr();
            hdr.msg_iovlen = iovs.len() as _;
            // SAFETY: both slices stay live during the nonblocking send.
            let n = unsafe { libc::sendmsg(fd, &hdr, libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT) };
            if n < 0 {
                match io::Error::last_os_error().kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock => return Ok(()),
                    _ => return Err(()),
                }
            }
            if n == 0 {
                return Err(());
            }
            self.off += n as usize;
            self.last_progress = Instant::now();
        }
        if let Some(token) = self.pending_shared_descriptor.take() {
            self.arena_for_epoch(token.epoch)?.announced(token)?;
        }
        if std::mem::take(&mut self.sending_raw) {
            self.pending_renders = self.pending_renders.saturating_add(1);
        }
        self.prefix.clear();
        self.off = 0;
        self.bytes = 0;
        Ok(())
    }
}

/// Maps Android `SENSOR_ORIENTATION` (`0`, `90`, `180`, `270`) to the clockwise rotation needed to match iOS's
/// landscape-right camera sensor convention (identical to iDroid `CameraLink.java`: `(mount + 270) % 360`).
/// Standard rear (`90°`) -> `0°` (zero-copy); standard front (`270°`) -> `180°`.
pub fn sensor_to_guest_rotation(sensor_orientation: u32) -> u32 {
    let snapped = (sensor_orientation / 90 * 90) % 360;
    (snapped + 270) % 360
}

/// Output `(width, height)` after applying a clockwise `rotation` (`0`, `90`, `180`, `270`).
pub fn rotated_dimensions(width: u32, height: u32, rotation: u32) -> (u32, u32) {
    if rotation == 90 || rotation == 270 {
        (height, width)
    } else {
        (width, height)
    }
}

/// Selects the best camera role, target capture resolution, and initial sensor orientation for a requested
/// `OC_ROLE_*`. Falls back cleanly to wide/telephoto/facing match if the device lacks a secondary rear lens.
pub fn select_camera_for_role(primary_role: u32, cameras: &[OcCamera]) -> Option<(u32, u32, u32, u32)> {
    let wanted_facing = match primary_role {
        OC_ROLE_FRONT => OC_FACING_FRONT as u32,
        OC_ROLE_WIDE | OC_ROLE_ULTRAWIDE | OC_ROLE_TELE3 | OC_ROLE_TELE5 => OC_FACING_BACK as u32,
        _ => return None,
    };
    // Choose the closest wider field of view that can be cropped to the request.
    // A 5x camera cannot zoom out to 3x. Never start a missing or opposite-facing camera.
    let c = cameras
        .iter()
        .filter(|c| {
            c.facing == wanted_facing
                && matches!(
                    (c.role, c.facing as i32),
                    (OC_ROLE_FRONT, OC_FACING_FRONT)
                        | (OC_ROLE_WIDE | OC_ROLE_ULTRAWIDE | OC_ROLE_TELE3 | OC_ROLE_TELE5, OC_FACING_BACK)
                )
        })
        .min_by_key(|c| {
            let delta = nominal_zoom_tenths(primary_role) - nominal_zoom_tenths(c.role);
            (delta < 0, delta.abs())
        })?;
    let (w, h) = if c.max_width >= 2 && c.max_height >= 2 {
        (c.max_width.clamp(320, DEFAULT_W) & !1, c.max_height.clamp(240, DEFAULT_H) & !1)
    } else {
        (DEFAULT_W, DEFAULT_H)
    };
    Some((c.role, w, h, c.orientation))
}

/// Legacy unprofiled Photo may emulate a missing rear field of view with a crop.
/// Profiled Photo and fixed video are contracts for a specific physical route: neither the same-facing default nor a larger
/// lens's maximum dimensions are evidence that this role can supply the requested video.
fn select_stream_camera(requested: u32, cameras: &[OcCamera], exact_role: bool) -> Option<(u32, u32, u32, u32)> {
    select_camera_for_role(requested, cameras).filter(|(actual, ..)| !exact_role || requested == *actual)
}

/// V1 SET_FPS is a fixed-AE hint, including for Photo (whose 4:3 geometry and
/// full still output must survive). Only an atomic profiled Video start can
/// opt into the single video surface, exact output contract and FIFO delivery.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
enum RateRequest {
    #[default]
    Auto,
    Legacy(u32),
    Video(u32),
}
impl RateRequest {
    fn profiled(fps: Option<u32>) -> Self {
        fps.map_or(Self::Auto, Self::Video)
    }
    fn fps(self) -> Option<u32> {
        match self {
            Self::Auto => None,
            Self::Legacy(n) | Self::Video(n) => Some(n),
        }
    }
    fn video(self) -> Option<u32> {
        match self {
            Self::Video(n) => Some(n),
            _ => None,
        }
    }
    fn native_geometry(self, role: u32) -> bool {
        self.video().is_some() || (matches!(self, Self::Legacy(_)) && role == OC_ROLE_WIDE)
    }
    fn preview(self, is_s26: bool, raw: bool, role: u32, (w, h): (u32, u32)) -> (u32, u32, u32) {
        let (w, h) = camera_preview_request(is_s26, raw, self.native_geometry(role), w, h);
        (w, h, self.fps().unwrap_or_else(|| camera_preview_fps(is_s26, raw, role)))
    }

    #[allow(clippy::too_many_arguments)]
    fn start(
        self,
        camera: &Camera,
        role: u32,
        w: u32,
        h: u32,
        fps: u32,
        still: Option<(u32, u32)>,
        raw: bool,
    ) -> Result<(), i32> {
        match self {
            Self::Video(n) => camera.start_fixed_video(role, w, h, n),
            _ => camera.start_with_raw_still_and_fps(role, w, h, fps, still, raw, matches!(self, Self::Legacy(_))),
        }
    }
}

/// Preview-only video sessions do not reserve a simultaneous 12 MP Photo buffer.
/// A guest requesting a still during recording can take the ordinary video-frame fallback.
fn stream_still_request(role: u32, cameras: &[OcCamera], video_fps: Option<u32>) -> Option<(u32, u32)> {
    // Ask for the largest advertised still, not its wire dimensions: applying a
    // 4000x3000 cap can exclude a 4080x3060 sensor mode entirely.
    video_fps.is_none().then(|| select_still_size_for_role(role, cameras)).flatten()
}

/// The old peer did not publish a capability bitmap. It can still run legacy
/// Photo streams; without a bitmap we cannot preflight a fixed video contract.
fn can_start_video(
    session: &HelperSession,
    requested_role: u32,
    actual_role: u32,
    size: (u32, u32),
    fps: Option<u32>,
) -> bool {
    fps.is_none_or(|fps| {
        actual_role == requested_role
            && session.camera.supports_fixed_mode(actual_role, size.0, size.1, fps) == Some(true)
    })
}

// A trial is allowed only on the matched rear-group candidate, for this
// particular helper version, fixed tuple and initial wide-relative framing.
#[allow(clippy::too_many_arguments)]
fn eligible_logical_video(
    session: &HelperSession,
    is_s26: bool,
    requested: u32,
    actual: u32,
    size: (u32, u32),
    fps: Option<u32>,
    zoom: Option<u32>,
    private: bool,
) -> bool {
    is_s26
        && requested == actual
        && matches!(requested, OC_ROLE_WIDE | OC_ROLE_ULTRAWIDE | OC_ROLE_TELE3 | OC_ROLE_TELE5)
        && ((!private && actual == OC_ROLE_WIDE) || zoom.is_some())
        && fps.is_some_and(|rate| {
            session.camera.supports_logical_video_at((size.0, size.1, rate), zoom.unwrap_or(1000), private)
        })
}

/// The helper's frame.fps is the configured sensor rate, not measured throughput. Do not let a
/// stale frame, a HAL fallback or the photo resizer produce seemingly native fixed-video pixels.
fn fixed_frame_matches(frame: &OcFrame, role: u32, size: (u32, u32), fps: u32, wire_dims: Option<(u32, u32)>) -> bool {
    frame.role == role
        && frame.format == onecamera::proto::OC_FMT_NV12
        && (frame.width, frame.height, frame.fps) == (size.0, size.1, fps)
        && wire_dims.is_none_or(|wire| {
            rotated_dimensions(frame.width, frame.height, sensor_to_guest_rotation(frame.orientation)) == wire
        })
}

fn direct_shared_layout(frame: &OcFrame, target: (u32, u32)) -> bool {
    frame.status == 0
        && frame.format == onecamera::proto::OC_FMT_NV12
        && (frame.width, frame.height) == target
        && frame.stride == frame.width
        && sensor_to_guest_rotation(frame.orientation) == 0
        && shared_nv12::slot_bytes(target) == Some(frame.bytes as usize)
}

// The V54 provider sends a lens-relative ratio after OP_SELECT_ROLE. On phones with
// fewer lenses a role change can therefore need a new crop without a HAL restart.
fn nominal_zoom_tenths(role: u32) -> i32 {
    match role {
        OC_ROLE_ULTRAWIDE => 5,
        OC_ROLE_TELE3 => 30,
        OC_ROLE_TELE5 => 50,
        _ => 10,
    }
}

fn zoom_scale(requested: u32, actual: u32, cameras: &[OcCamera]) -> f32 {
    let equiv =
        |role| cameras.iter().find(|c| c.role == role && c.facing == OC_FACING_BACK as u32).map_or(0, |c| c.equiv35_mm);
    let base = match actual {
        OC_ROLE_ULTRAWIDE => {
            let (wide, ultra) = (equiv(OC_ROLE_WIDE), equiv(OC_ROLE_ULTRAWIDE));
            if wide > 0 && ultra > 0 {
                ultra as f32 / wide as f32
            } else {
                nominal_zoom_tenths(actual) as f32 / 10.0
            }
        }
        OC_ROLE_TELE3 | OC_ROLE_TELE5 => {
            onecamera::proto::Role::from_wire(actual).unwrap().tele_base_zoom(equiv(OC_ROLE_WIDE), equiv(actual))
        }
        _ => nominal_zoom_tenths(actual) as f32 / 10.0,
    };
    (nominal_zoom_tenths(requested) as f32 / 10.0) / base
}

fn stream_zoom_scale(native_zoom: bool, requested: u32, actual: u32, cameras: &[OcCamera]) -> f32 {
    if native_zoom && requested == actual {
        1.0
    } else {
        zoom_scale(requested, actual, cameras)
    }
}

fn routed_control(ctrl: CameraControl, ratio: f32) -> CameraControl {
    let CameraControl::ZoomRatio(z) = ctrl else { return ctrl };
    // Match ControlState's range before deduplicating, including on the
    // native wide lens. The backend additionally applies its own limits.
    CameraControl::ZoomRatio((z * ratio).clamp(0.5, 100.0))
}

/// Selects the target still capture dimensions `(width, height)` for `role`, targeting the full high-resolution
/// still lane (`CAM_STILL_MAX_WIDTH x CAM_STILL_MAX_HEIGHT`, 4096x3072) so `oneios-camera` picks the highest
/// HAL-advertised YUV_420_888 still size (e.g. 4000x3000 12 MP or 3840x2160 4K on S24 Ultra, with automatic
/// fallback down to 1920x1080 if a secondary lens refuses higher still sizes).
pub fn select_still_size_for_role(role: u32, cameras: &[OcCamera]) -> Option<(u32, u32)> {
    let _cam = cameras.iter().find(|c| c.role == role)?;
    Some((CAM_STILL_MAX_WIDTH, CAM_STILL_MAX_HEIGHT))
}

/// Keeps metering in normalized preview coordinates and undoes `rotation_cw` (`0`, `90`,
/// `180`, `270`), ensuring tap-to-focus and tap-to-expose on rotated sensors (e.g. 180° front camera) hit the
/// tapped point rather than the diagonally opposite corner.
pub fn orient_control(ctrl: CameraControl, rotation_cw: u32) -> CameraControl {
    match ctrl {
        CameraControl::AfRegion(r) => CameraControl::AfRegion(r.rotate_from_guest(rotation_cw)),
        CameraControl::AeRegion(r) => CameraControl::AeRegion(r.rotate_from_guest(rotation_cw)),
        other => other,
    }
}

/// Zoom animations can send the same rounded ratio on successive frames. Avoid
/// rebuilding an identical HAL request, but never swallow a trigger or a reset.
fn forward_control(camera: &Camera, controls: &mut ControlState, ctrl: CameraControl, rotation: u32) {
    if matches!(ctrl, CameraControl::ZoomRatio(z) if controls.zoom_ratio == Some(z)) {
        return;
    }
    if camera.set_control(orient_control(ctrl, rotation)).is_ok() {
        controls.apply(ctrl);
    }
}

/// Limit a logical zoom command to roughly 10% magnification per 30 Hz
/// preview (5% at 60 Hz). Advance from the last *issued* value, never from
/// delayed HAL results. Retargeting cannot overshoot or replay obsolete steps.
fn group_zoom_step(current: u32, target: u32, fps: u32) -> u32 {
    let step = (current * 3).div_ceil(fps.max(24)).max(1).min(current.abs_diff(target));
    if target >= current {
        current + step
    } else {
        current - step
    }
}

fn send_group_zoom(
    camera: &Camera,
    controls: &mut ControlState,
    target: Option<u32>,
    fps: Option<u32>,
) -> Result<(), i32> {
    let Some(target) = target else { return Ok(()) };
    let current = controls.zoom_ratio.ok_or(libc::EPROTO)?;
    let milli = fps.map_or(target, |fps| group_zoom_step((current * 1000.0).round() as u32, target, fps));
    let z = milli as f32 / 1000.0;
    if current != z {
        let ctrl = CameraControl::ZoomRatio(z);
        camera.set_control(ctrl)?;
        controls.apply(ctrl);
    }
    Ok(())
}

// At the 5x optical boundary the native button ramp can briefly send 5.0,
// 4.96..4.99, 5.0. A short, non-extending hold avoids switching Tele5 to
// Tele3 and back. A genuine stationary pinch inside the band is still applied
// at the deadline, and larger departures never enter the hold.
fn video_zoom_endpoint_hold(current: Option<f32>, target: u32, hold: Option<Instant>, now: Instant) -> Option<Instant> {
    if current == Some(5.0) && (4950..5000).contains(&target) {
        Some(hold.unwrap_or(now + Duration::from_millis(220)))
    } else {
        None
    }
}

/// Spend at most one Photo zoom step per successfully queued preview. An idle
/// preview leaves its credit available for the next native zoom command instead
/// of making that command wait for another frame.
#[derive(Default)]
struct PhotoZoomPacer {
    credit: Option<u32>,
    last_issued: Option<Instant>,
    immediate: bool,
}

impl PhotoZoomPacer {
    fn advance(
        &mut self,
        camera: &Camera,
        controls: &mut ControlState,
        target: Option<u32>,
        frame_fps: Option<u32>,
    ) -> Result<(), i32> {
        if let Some(fps) = frame_fps {
            self.credit = Some(fps);
        }
        let (Some(fps), Some(target)) = (self.credit, target) else { return Ok(()) };
        if controls.zoom_ratio == Some(target as f32 / 1000.0) {
            return Ok(());
        }
        // A command may arrive just before the next preview. Do not dispatch
        // two steps less than a nominal frame apart in that case; ordinary
        // frame-paced steps retain the existing cadence despite frame jitter.
        if !self.ready(fps, frame_fps.is_some(), Instant::now()) {
            return Ok(());
        }
        send_group_zoom(camera, controls, Some(target), Some(fps))?;
        self.credit = None;
        self.last_issued = Some(Instant::now());
        self.immediate = frame_fps.is_none();
        Ok(())
    }

    fn ready(&self, fps: u32, on_frame: bool, now: Instant) -> bool {
        (on_frame && !self.immediate)
            || self
                .last_issued
                .is_none_or(|t| now.duration_since(t) >= Duration::from_nanos(1_000_000_000 / u64::from(fps.max(24))))
    }
}

/// Post-preview zoom advance shared by the shared-arena and inline output paths:
/// logical-photo pacer when both flags are set, else group zoom unless a video
/// zoom hold is active. Returns true when the advance failed (caller breaks).
#[allow(clippy::too_many_arguments)] // explicit stream state, mirrors the call sites
fn frame_zoom_advance_failed(
    camera: &Camera,
    controls: &mut ControlState,
    pacer: &mut PhotoZoomPacer,
    logical_photo: bool,
    applied_zoom: bool,
    hold_active: bool,
    target: Option<u32>,
    fps: u32,
) -> bool {
    if logical_photo && applied_zoom {
        pacer.advance(camera, controls, target, Some(fps)).is_err()
    } else {
        !hold_active && send_group_zoom(camera, controls, target, Some(fps)).is_err()
    }
}

const MAX_PENDING_STILLS: usize = 16;

/// Enqueue a tagged dedicated still when negotiated; otherwise enqueue the
/// explicitly permitted preview fallback. True when either was accepted.
#[allow(clippy::too_many_arguments)] // explicit stream state, mirrors the former closure
fn enqueue_still(
    camera: &Camera,
    role: u32,
    negotiated: Option<(u32, u32)>,
    allow_fallback: bool,
    header_prev: (u32, u32),
    header_still: (u32, u32),
    next_tag: &mut u32,
    pending: &mut VecDeque<u32>,
    fallback: &mut u32,
) -> bool {
    if negotiated.is_some() {
        let tag = *next_tag;
        *next_tag = tag.wrapping_add(1).max(1);
        if camera.request_still(role, 0, tag).is_ok() {
            if pending.len() >= MAX_PENDING_STILLS {
                pending.pop_front();
            }
            pending.push_back(tag);
            return true;
        }
    }
    // Explicit preview fallback when no dedicated still stream was negotiated (or request_still failed and
    // still header dimensions match preview).
    if allow_fallback && (negotiated.is_none() || header_still == header_prev) {
        *fallback = fallback.saturating_add(1);
        return true;
    }
    false
}

/// Replays active user controls (AF mode/region, AE mode/lock/EV bias/region, ISO, duration, flash) onto the
/// newly selected lens after a live `SelectRole` switch so exposure bias / AE lock / AF settings persist across
/// 0.5x / 1x / 3x / 5x lens switches. Digital zoom is intentionally not carried across distinct optical lenses.
fn replay_controls_for_role(camera: &Camera, controls: &ControlState, rotation_cw: u32) {
    if let Some(m) = controls.af_mode.filter(|_| controls.manual_focus.is_none()) {
        let _ = camera.set_control(CameraControl::AfMode(m));
    }
    if let Some(r) = controls.af_region {
        let _ = camera.set_control(orient_control(CameraControl::AfRegion(r), rotation_cw));
    }
    // A new lens in AUTO/MACRO starts idle. Refocus the selected point once,
    // without relocking continuous AF or resurrecting a cancelled scan.
    if controls.af_trigger == 1 && matches!(controls.af_mode, Some(1 | 2)) && controls.manual_focus.is_none() {
        let _ = camera.set_control(CameraControl::AfTrigger(1));
    }
    if let Some(focus) = controls.manual_focus {
        let control = match focus {
            ManualFocus::Distance(distance) => CameraControl::FocusDistance(distance),
            ManualFocus::Position(position) => CameraControl::FocusPosition(position),
        };
        let _ = camera.set_control(control);
    }
    if let Some(m) = controls.ae_mode {
        let _ = camera.set_control(CameraControl::AeMode(m));
    }
    if let Some(locked) = controls.ae_lock {
        let _ = camera.set_control(CameraControl::AeLock(locked));
    }
    if let Some(ev) = controls.ae_bias_milli_ev {
        let _ = camera.set_control(CameraControl::AeBiasMilliEv(ev));
    }
    if let Some(r) = controls.ae_region {
        let _ = camera.set_control(orient_control(CameraControl::AeRegion(r), rotation_cw));
    }
    if let Some(iso) = controls.iso {
        let _ = camera.set_control(CameraControl::Iso(iso));
    }
    if let Some(ns) = controls.exposure_duration_ns {
        let _ = camera.set_control(CameraControl::ExposureDurationNs(ns));
    }
    if let Some(fm) = controls.flash_mode {
        let _ = camera.set_control(CameraControl::FlashMode(fm));
    }
}

/// An unobserved burst of lens selections needs only its last valid lens and
/// the zoom commands that follow it. A shutter or any other control is a
/// barrier: it must still see the lens selected before it.
fn coalesce_lens_bursts(commands: &mut Vec<GuestCommand>, can_select: impl Fn(u32) -> bool) {
    let mut start = 0;
    while start < commands.len() {
        // A later tuple can enable/disable a physical role. Never evaluate its
        // selectors with the current tuple's capability snapshot.
        if matches!(
            commands[start],
            GuestCommand::NativeStart(_) | GuestCommand::SetSize(_, _) | GuestCommand::SetFps(_)
        ) {
            break;
        }
        let mut end = start;
        let mut first_role = None;
        let mut last_role = None;
        while end < commands.len() {
            match commands[end] {
                GuestCommand::SelectRole(role) if can_select(role) => {
                    first_role.get_or_insert(end);
                    last_role = Some(end);
                }
                GuestCommand::Control(CameraControl::ZoomRatio(_)) => {}
                _ => break,
            }
            end += 1;
        }
        // A trailing zoom makes the final lens state explicit, even if it
        // is the same lens that was active before the burst.
        match (first_role, last_role) {
            (Some(first), Some(last)) if first != last && last + 1 < end => {
                commands.drain(start..last);
                end -= last - start;
            }
            _ => {}
        }
        start = if end == start { start + 1 } else { end };
    }
}

/// Selects the best camera role, target capture resolution, and initial sensor orientation for `mode`
/// (`MODE_BACK`, `MODE_FRONT`, `MODE_ULTRAWIDE`, `MODE_TELE3`, or `MODE_TELE5`). Falls back by lens facing if a
/// non-standard Android device assigned a different focal-length role to its rear camera.
pub fn select_camera(mode: u8, cameras: &[OcCamera]) -> Option<(u32, u32, u32, u32)> {
    select_camera_for_role(mode_role(mode)?, cameras)
}

// A shutter is an ordering barrier: keep it and all later commands queued
// until this replacement has supplied pixels or the previous lens is restored.
// In particular it must not acquire a deadline that precludes rollback.
fn dispatchable_command(cmds: &[GuestCommand], unproven_replacement: bool) -> bool {
    cmds.first().is_some_and(|cmd| !unproven_replacement || !matches!(cmd, GuestCommand::Still))
}

fn mode_role(mode: u8) -> Option<u32> {
    Some(match mode {
        MODE_BACK => OC_ROLE_WIDE,
        MODE_FRONT => OC_ROLE_FRONT,
        MODE_ULTRAWIDE => OC_ROLE_ULTRAWIDE,
        MODE_TELE3 => OC_ROLE_TELE3,
        MODE_TELE5 => OC_ROLE_TELE5,
        _ => return None,
    })
}

/// One pool for the camera server's lifetime. Reopening a lens must not leave a new
/// set of sleeping workers behind, or create fresh threads for each preview frame.
static CAMERA_STRIPS: LazyLock<Strips> = LazyLock::new(|| {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    Strips::for_cpus("xh-cam", cpus.max(2))
});

fn parallel_rows(dst: &mut [u8], rows: usize, row_bytes: usize, fill_strip: &(impl Fn(usize, &mut [u8]) + Sync)) {
    assert_eq!(rows.checked_mul(row_bytes), Some(dst.len()));
    let base = dst.as_mut_ptr() as usize;
    CAMERA_STRIPS.run(rows, &|range| {
        // SAFETY: run partitions the checked destination into disjoint row ranges
        // and joins every worker before the caller can reuse the packet.
        let strip = unsafe {
            std::slice::from_raw_parts_mut((base as *mut u8).add(range.start * row_bytes), range.len() * row_bytes)
        };
        fill_strip(range.start, strip);
    });
}

/// Packs and optionally rotates (`0`, `90`, `180`, `270` degrees clockwise) an NV12 frame (possibly row-padded with
/// `stride > width`) from source dimensions `(width, height)` into iDroid's tightly packed wire packet:
/// `[tag: u8, ts_ns: u64 LE, Y (out_w * out_h), UV (out_w * out_h / 2)]`.
/// Preserves Cb/Cr byte order in UV pairs under all rotations and executes multi-threaded row-strip transforms for
/// full frames.
pub fn pack_nv12_rotated(
    tag: u8,
    ts_ns: u64,
    (width, height): (u32, u32),
    stride: u32,
    rotation: u32,
    src: &[u8],
    out: &mut Vec<u8>,
) -> bool {
    if !valid_nv12_source(width, height, stride, src.len()) {
        return false;
    }
    let Some(dst) = nv12_packet_dest(out, tag, ts_ns, width, height) else { return false };
    nv12_pixels_rotated(width, height, stride, rotation, src, dst)
}

fn nv12_len(width: u32, height: u32) -> Option<usize> {
    if width < 2 || height < 2 || (width | height) & 1 != 0 {
        return None;
    }
    (width as usize).checked_mul(height as usize)?.checked_mul(3).map(|n| n / 2)
}

fn valid_nv12_source(w: u32, h: u32, stride: u32, bytes: usize) -> bool {
    nv12_len(w, h).is_some()
        && stride >= w
        && (stride as usize).checked_mul(h as usize + h as usize / 2).is_some_and(|n| n <= bytes)
}

fn nv12_packet_dest(out: &mut Vec<u8>, tag: u8, ts_ns: u64, w: u32, h: u32) -> Option<&mut [u8]> {
    let len = nv12_len(w, h)?.checked_add(HEADER_LEN)?;
    out.resize(len, 0);
    out[0] = tag;
    out[1..HEADER_LEN].copy_from_slice(&ts_ns.to_le_bytes());
    Some(&mut out[HEADER_LEN..])
}

fn nv12_pixels_rotated(width: u32, height: u32, stride: u32, rotation: u32, src: &[u8], dst: &mut [u8]) -> bool {
    if !valid_nv12_source(width, height, stride, src.len()) || nv12_len(width, height) != Some(dst.len()) {
        return false;
    }
    let (w, h, s) = (width as usize, height as usize, stride as usize);
    let rot = (rotation / 90 * 90) % 360;
    let (src_y, src_uv) = src.split_at(s * h);
    let cw = w / 2;
    let ch = h / 2;

    // The two planes have the same row pitch. Dispatch both together, including
    // the S24 Ultra's 180-degree front preview. UV is reversed in pairs.
    if rot == 0 || rot == 180 {
        parallel_rows(dst, h + ch, w, &|start, strip| {
            for (i, dst) in strip.chunks_exact_mut(w).enumerate() {
                let row = start + i;
                let sy = match (rot, row < h) {
                    (180, true) => h - 1 - row,
                    (180, false) => h + ch - 1 - (row - h),
                    _ => row,
                };
                let src_row = &src[sy * s..sy * s + w];
                if rot == 0 {
                    dst.copy_from_slice(src_row);
                } else if row < h {
                    for (d, &v) in dst.iter_mut().zip(src_row.iter().rev()) {
                        *d = v;
                    }
                } else {
                    for (d, &uv) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src_row.as_chunks::<2>().0.iter().rev()) {
                        *d = uv;
                    }
                }
            }
        });
        return true;
    }

    let (dst_y, dst_uv) = dst.split_at_mut(w * h);
    match rot {
        90 => {
            // 90 deg CW: out_w = h, out_h = w; dst(dx, dy) = src(dy, h - 1 - dx).
            parallel_rows(dst_y, w, h, &|start_dy, strip| {
                for (local_dy, dst_row) in strip.chunks_exact_mut(h).enumerate() {
                    let sx = start_dy + local_dy;
                    for (dx, d) in dst_row.iter_mut().enumerate() {
                        let sy = h - 1 - dx;
                        *d = src_y[sy * s + sx];
                    }
                }
            });
            // UV out has out_ch = cw rows of out_w = h bytes (ch UV pairs per row).
            parallel_rows(dst_uv, cw, h, &|start_dcy, strip| {
                for (local_dcy, dst_row) in strip.chunks_exact_mut(h).enumerate() {
                    let scx = start_dcy + local_dcy;
                    for (dcx, pair) in dst_row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        let scy = ch - 1 - dcx;
                        let off = scy * s + scx * 2;
                        pair[0] = src_uv[off];
                        pair[1] = src_uv[off + 1];
                    }
                }
            });
        }
        270 => {
            // 270 deg CW (90 deg CCW): out_w = h, out_h = w; dst(dx, dy) = src(w - 1 - dy, dx).
            parallel_rows(dst_y, w, h, &|start_dy, strip| {
                for (local_dy, dst_row) in strip.chunks_exact_mut(h).enumerate() {
                    let sx = w - 1 - (start_dy + local_dy);
                    for (dx, d) in dst_row.iter_mut().enumerate() {
                        *d = src_y[dx * s + sx];
                    }
                }
            });
            parallel_rows(dst_uv, cw, h, &|start_dcy, strip| {
                for (local_dcy, dst_row) in strip.chunks_exact_mut(h).enumerate() {
                    let scx = cw - 1 - (start_dcy + local_dcy);
                    for (dcx, pair) in dst_row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                        let off = dcx * s + scx * 2;
                        pair[0] = src_uv[off];
                        pair[1] = src_uv[off + 1];
                    }
                }
            });
        }
        _ => return false,
    }
    true
}

/// A live lens switch keeps the first lens's wire dimensions. Sample stills at
/// pixel centres with one scale on both axes, so a 16:9 preview fallback does
/// not stretch into a 4:3 photo. Rotate in the same pass. C is 1 for Y, 2 for UV.
fn resize_still_plane<const C: usize>(
    src: &[u8],
    stride: usize,
    rotated: (usize, usize),
    rotation: u32,
    dst: &mut [u8],
    dst_w: usize,
) {
    let (rw, rh) = rotated;
    let dst_h = dst.len() / (dst_w * C);
    let step = (((rw << 16) + dst_w / 2) / dst_w).min(((rh << 16) + dst_h / 2) / dst_h) as i64;
    // Split the source byte offset into independent column and row contributions.
    let (x_stride, y_stride) = if matches!(rotation, 90 | 270) { (stride, C) } else { (C, stride) };
    let axis = |i: usize, len: usize, extent: usize, pitch: usize, flip: bool| {
        let i = if flip { len - 1 - i } else { i };
        let max = ((extent - 1) as i64) << 16;
        let pos = ((max + (2 * i as i64 + 1 - len as i64) * step) / 2).clamp(0, max) as usize;
        let lo = pos >> 16;
        (lo * pitch, (lo + 1).min(extent - 1) * pitch, ((pos >> 8) & 255) as u32)
    };
    parallel_rows(dst, dst_h, dst_w * C, &|start, strip| {
        for (dy, row) in strip.chunks_exact_mut(dst_w * C).enumerate() {
            let (y0, y1, fy) = axis(start + dy, dst_h, rh, y_stride, matches!(rotation, 180 | 270));
            for (dx, pixel) in row.as_chunks_mut::<C>().0.iter_mut().enumerate() {
                let (x0, x1, fx) = axis(dx, dst_w, rw, x_stride, matches!(rotation, 90 | 180));
                for (channel, byte) in pixel.iter_mut().enumerate() {
                    let mix = |y| u32::from(src[y + x0 + channel]) * (256 - fx) + u32::from(src[y + x1 + channel]) * fx;
                    *byte = ((mix(y0) * (256 - fy) + mix(y1) * fy + 32768) >> 16) as u8;
                }
            }
        }
    });
}

/// Rotates (`0`, `90`, `180`, `270` deg CW) and scales an NV12 frame into exact `(dst_w, dst_h)` wire packet dimensions
/// using multi-threaded row strips (`parallel_rows`, never single-threaded). Used when a mid-stream `SelectRole` lens
/// switch negotiates a different still or preview size than the already-sent `camera.sock` header so photos are never
/// dropped and stream framing never drifts.
#[allow(clippy::too_many_arguments)]
pub fn pack_nv12_rotated_resized(
    tag: u8,
    ts_ns: u64,
    src_w: u32,
    src_h: u32,
    stride: u32,
    rotation: u32,
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    out: &mut Vec<u8>,
) -> bool {
    if !valid_nv12_source(src_w, src_h, stride, src.len()) {
        return false;
    }
    let Some(dst) = nv12_packet_dest(out, tag, ts_ns, dst_w, dst_h) else { return false };
    nv12_pixels_resized(tag, src_w, src_h, stride, rotation, dst_w, dst_h, src, dst)
}

#[allow(clippy::too_many_arguments)]
fn nv12_pixels_resized(
    tag: u8,
    src_w: u32,
    src_h: u32,
    stride: u32,
    rotation: u32,
    dst_w: u32,
    dst_h: u32,
    src: &[u8],
    dst: &mut [u8],
) -> bool {
    let rot = (rotation / 90 * 90) % 360;
    if !valid_nv12_source(src_w, src_h, stride, src.len()) || nv12_len(dst_w, dst_h) != Some(dst.len()) {
        return false;
    }
    if rotated_dimensions(src_w, src_h, rot) == (dst_w, dst_h) {
        return nv12_pixels_rotated(src_w, src_h, stride, rot, src, dst);
    }
    let (sw, sh, s) = (src_w as usize, src_h as usize, stride as usize);
    let (dw, dh) = (dst_w as usize, dst_h as usize);
    let src_ch = sh / 2;
    let (src_y, src_uv) = src.split_at(s * sh);
    let (rot_w, rot_h) = if rot == 90 || rot == 270 { (sh, sw) } else { (sw, sh) };
    let (rot_cw, rot_ch) = (rot_w / 2, rot_h / 2);
    let (dst_cw, dst_ch) = (dw / 2, dh / 2);
    let (dst_y, dst_uv) = dst.split_at_mut(dw * dh);
    if tag == 1 {
        resize_still_plane::<1>(src_y, s, (rot_w, rot_h), rot, dst_y, dw);
        resize_still_plane::<2>(src_uv, s, (rot_cw, rot_ch), rot, dst_uv, dst_cw);
        return true;
    }
    // Crop to the destination aspect ratio rather than stretching a preview
    // when the new lens uses a different HAL stream shape. Align to UV pairs.
    let (crop_w, crop_h) = if rot_w * dh > rot_h * dw {
        (((rot_h * dw / dh) & !1).max(2), rot_h)
    } else {
        (rot_w, ((rot_w * dh / dw) & !1).max(2))
    };
    let (crop_x, crop_y) = (((rot_w - crop_w) / 2) & !1, ((rot_h - crop_h) / 2) & !1);
    if rot == 0 && crop_w == dw && crop_h == dh {
        parallel_rows(dst_y, dh, dw, &|start, strip| {
            for (i, row) in strip.chunks_exact_mut(dw).enumerate() {
                let offset = (crop_y + start + i) * s + crop_x;
                row.copy_from_slice(&src_y[offset..offset + dw]);
            }
        });
        parallel_rows(dst_uv, dst_ch, dw, &|start, strip| {
            for (i, row) in strip.chunks_exact_mut(dw).enumerate() {
                let offset = (crop_y / 2 + start + i) * s + crop_x;
                row.copy_from_slice(&src_uv[offset..offset + dw]);
            }
        });
        return true;
    }
    let (src_cw_max, src_ch_max) = (sw / 2 - 1, src_ch - 1);
    parallel_rows(dst_y, dh, dw, &|start_dy, strip| {
        for (local_dy, dst_row) in strip.chunks_exact_mut(dw).enumerate() {
            let dy = start_dy + local_dy;
            let ry = crop_y + dy * crop_h / dh;
            for (dx, px) in dst_row.iter_mut().enumerate() {
                let rx = crop_x + dx * crop_w / dw;
                let (sx, sy) = match rot {
                    180 => (sw - 1 - rx, sh - 1 - ry),
                    90 => (ry, sh - 1 - rx),
                    270 => (sw - 1 - ry, rx),
                    _ => (rx, ry),
                };
                *px = src_y[sy * s + sx];
            }
        }
    });
    parallel_rows(dst_uv, dst_ch, dw, &|start_dcy, strip| {
        for (local_dcy, dst_row) in strip.chunks_exact_mut(dw).enumerate() {
            let dcy = start_dcy + local_dcy;
            let rcy = crop_y / 2 + dcy * (crop_h / 2) / dst_ch;
            for (dcx, pair) in dst_row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let rcx = crop_x / 2 + dcx * (crop_w / 2) / dst_cw;
                let (scx, scy) = match rot {
                    180 => (src_cw_max - rcx, src_ch_max - rcy),
                    90 => (rcy, src_ch_max - rcx),
                    270 => (src_cw_max - rcy, rcx),
                    _ => (rcx, rcy),
                };
                let off = scy * s + scx * 2;
                pair[0] = src_uv[off];
                pair[1] = src_uv[off + 1];
            }
        }
    });
    true
}

/// Packs an unrotated NV12 frame (possibly row-padded with `stride > width`) into iDroid's tightly packed wire packet:
/// `[tag: u8, ts_ns: u64 LE, Y (width*height), UV (width*height/2)]`.
pub fn pack_nv12_packet(
    tag: u8,
    ts_ns: u64,
    width: u32,
    height: u32,
    stride: u32,
    src: &[u8],
    out: &mut Vec<u8>,
) -> bool {
    pack_nv12_rotated(tag, ts_ns, (width, height), stride, 0, src, out)
}

type HelperFactory = Box<dyn Fn() -> Option<Camera> + Send + 'static>;

/// The flashlight and camera have separate guest sockets but must use one HAL client.
/// Only creation is serialized. No lock spans a Binder call, frame delivery or torch reply.
#[derive(Clone)]
pub(super) struct SharedCamera(Arc<Mutex<HelperSlot>>);

struct HelperSlot {
    factory: HelperFactory,
    camera: Option<Arc<Camera>>,
}

impl SharedCamera {
    pub(super) fn new(factory: HelperFactory) -> Self {
        Self(Arc::new(Mutex::new(HelperSlot { factory, camera: None })))
    }

    pub(super) fn from_path(path: String) -> Self {
        Self::new(Box::new(move || {
            std::path::Path::new(&path).is_file().then(|| Camera::helper(&path, None)).flatten()
        }))
    }

    pub(super) fn acquire(&self) -> Option<Arc<Camera>> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot.camera.as_ref().is_some_and(|cam| cam.is_gone()) {
            if let Some(old) = slot.camera.take() {
                old.close();
            }
        }
        if slot.camera.is_none() {
            slot.camera = (slot.factory)().map(Arc::new);
        }
        slot.camera.clone()
    }

    /// Closes and reaps `camera` while serializing against `acquire()` so a concurrent flashlight command cannot
    /// spawn a competing `oneios-camera` helper before the recycled process exits cleanly.
    fn recycle(&self, camera: &Arc<Camera>) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let matches = slot.camera.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, camera));
        camera.close();
        if matches {
            slot.camera = None;
        }
    }

    fn close(&self) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(camera) = slot.camera.take() {
            camera.close();
        }
    }
}

#[derive(Clone, Copy)]
struct ServerTimeouts {
    start_ack_ms: i32,
    stop_ack_ms: i32,
    write_stall_ms: i32,
}

impl Default for ServerTimeouts {
    fn default() -> Self {
        Self {
            start_ack_ms: START_ACK_TIMEOUT_MS,
            stop_ack_ms: STOP_ACK_TIMEOUT_MS,
            write_stall_ms: WRITE_STALL_TIMEOUT_MS,
        }
    }
}

/// Active `camera.sock` listener backed by `bin/oneios-camera`.
pub struct CameraServer {
    pub(super) helper: SharedCamera,
    path: String,
    stop: OwnedFd,
    stopped: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl CameraServer {
    pub fn start(path: String, helper_path: String, private_video: bool) -> Option<Self> {
        if !std::path::Path::new(&helper_path).is_file() {
            logi!("ikernel: camera: helper {} not present (camera.sock disabled)", helper_path);
            return None;
        }
        let helper_for_log = helper_path.clone();
        let factory: HelperFactory =
            Box::new(move || Camera::helper_with_private_video(&helper_path, None, private_video));
        let server = Self::start_with_factory(path.clone(), factory, ServerTimeouts::default())?;
        logi!(
            "ikernel: camera: listening on {} (helper {}, experimental PRIVATE video={})",
            path,
            helper_for_log,
            u8::from(private_video)
        );
        Some(server)
    }

    fn start_with_factory(path: String, factory: HelperFactory, timeouts: ServerTimeouts) -> Option<Self> {
        let listener = match bind_stream(&path) {
            Ok(fd) => fd,
            Err(e) => {
                loge!("ikernel: camera: cannot listen on {}: {}", path, e);
                return None;
            }
        };
        let stop = new_eventfd().ok()?;
        let Ok(stop_rx) = stop.try_clone() else { return None };
        let stopped = Arc::new(AtomicBool::new(false));
        let stopped_t = stopped.clone();
        let path_t = path.clone();
        let helper = SharedCamera::new(factory);
        let source = helper.clone();
        let thread = std::thread::Builder::new()
            .name("xh-ik-camera".into())
            .spawn(move || serve_loop(listener, stop_rx, stopped_t, source, timeouts, &path_t))
            .ok()?;
        Some(Self { helper, path, stop, stopped, thread: Some(thread) })
    }

    pub fn stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        signal_eventfd(self.stop.as_raw_fd());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // The torch may have warmed the helper without ever starting a capture stream.
        self.helper.close();
        if let Ok(cpath) = CString::new(self.path.as_str()) {
            // SAFETY: unlinks our socket path on shutdown.
            unsafe { libc::unlink(cpath.as_ptr()) };
        }
    }
}

impl Drop for CameraServer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct HelperSession {
    camera: Arc<Camera>,
    cameras: Vec<OcCamera>,
}

/// Like iDroid, accept and validate a replacement before disconnecting the
/// current lens. A connect alone (including a cancelled open) is not a switch.
struct Incoming {
    listener: OwnedFd,
    pending: Option<OwnedFd>,
    /// An automatic RAW start hung. Subsequent opens default to YUV.
    raw_hung: bool,
}

impl Incoming {
    fn accept(&mut self) {
        // SAFETY: nonblocking listener, no address requested.
        let fd = unsafe {
            libc::accept4(self.listener.as_raw_fd(), std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_CLOEXEC)
        };
        if fd >= 0 {
            // SAFETY: accept4 returned a fresh descriptor.
            let peer = unsafe { OwnedFd::from_raw_fd(fd) };
            if same_uid(fd) {
                self.pending = Some(peer);
            }
        }
    }

    fn valid_replacement(&mut self, events: i16, session: &HelperSession, is_s26: bool) -> bool {
        let Some(peer) = &self.pending else { return false };
        if events & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) == 0 {
            // A profiled client sends its complete startup options in one small write. When already
            // queued with the selector, inspect them before tearing down the working connection.
            // A legacy/bare selector does not encode a mode to preflight; HALs may not support
            // two simultaneous opens, so stop handoff remains necessary for those clients.
            let mut bytes = [0u8; 128];
            // SAFETY: leave both selector and options queued for stream_peer after Stop.
            let n = unsafe {
                libc::recv(
                    peer.as_raw_fd(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                    libc::MSG_PEEK | libc::MSG_DONTWAIT,
                )
            };
            if n > 0 && valid_mode(bytes[0]) {
                let data = &bytes[..n as usize];
                if data.get(1) != Some(&CMD_NATIVE_LENS_ZOOM) {
                    return true;
                }
                let mut commands = Vec::new();
                let mut replacement = ControlStreamParser::default();
                if replacement.feed(&data[1..], &mut commands).is_ok() {
                    if let Some(GuestCommand::NativeStart(opt)) = commands.first() {
                        if is_s26 && !opt.strict_nv12 {
                            self.pending = None;
                            return false;
                        }
                        let wanted = opt.role.unwrap_or(mode_role(data[0]).unwrap());
                        if select_stream_camera(wanted, &session.cameras, true).is_some_and(|(actual, w, h, _)| {
                            let size = opt.size.unwrap_or((w, h));
                            (!opt.private && can_start_video(session, wanted, actual, size, opt.fps))
                                || (opt.logical
                                    && opt.feedback
                                    && eligible_logical_video(
                                        session,
                                        is_s26,
                                        wanted,
                                        actual,
                                        size,
                                        opt.fps,
                                        opt.initial_group_zoom,
                                        opt.private,
                                    ))
                        }) {
                            return true;
                        }
                    }
                }
                logi!(
                    "ikernel: camera: keeping current connection: incoming profiled route is incomplete or unsupported"
                );
            }
            if n < 0
                && matches!(io::Error::last_os_error().kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock)
            {
                return false;
            }
        }
        self.pending = None;
        false
    }
}

fn valid_mode(mode: u8) -> bool {
    matches!(mode, MODE_BACK | MODE_FRONT | MODE_ULTRAWIDE | MODE_TELE3 | MODE_TELE5)
}

fn serve_loop(
    listener: OwnedFd,
    stop: OwnedFd,
    stopped: Arc<AtomicBool>,
    source: SharedCamera,
    timeouts: ServerTimeouts,
    path: &str,
) {
    // Keep a single persistent `oneios-camera` helper across connections (it holds a camera HAL session only between
    // START and STOP) so Back <-> Front switches never spawn competing helpers against Samsung's AIDL HAL. Any wedged
    // or crashed helper is killed and reaped immediately via `Camera::close()`.
    let mut helper: Option<HelperSession> = None;
    let mut incoming = Incoming { listener, pending: None, raw_hung: false };
    while !stopped.load(Ordering::Acquire) {
        if let Some(peer) = incoming.pending.take() {
            stream_peer(
                peer,
                &mut incoming,
                &stop,
                &stopped,
                &source,
                timeouts,
                &mut helper,
                #[cfg(test)]
                None,
            );
            continue;
        }
        let mut fds = [
            libc::pollfd { fd: incoming.listener.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: stop.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: blocks until a camera stream client connects or stop fires.
        let r = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if r <= 0 {
            continue;
        }
        if fds[1].revents != 0 || stopped.load(Ordering::Acquire) {
            break;
        }
        incoming.accept();
    }
    if let Some(h) = helper.take() {
        let _ = h.camera.stop();
        h.camera.close();
    }
    logi!("ikernel: camera: stopped ({})", path);
}

#[derive(Clone, Copy, Default)]
struct StateNotice {
    seq: u64,
    error: i32,
    /// Only actual helper State(error), never a synthetic timeout/validation failure.
    remote_error: bool,
}

struct StreamNotify {
    frame_ready: AtomicBool,
    still_ready: AtomicBool,
    // Counts Frame records and actual wake writes, separately from backlog rearming.
    private_frame_notes: AtomicU64,
    private_frame_wakes: AtomicU64,
    // Readers must not observe an error before the sequence of its State.
    state: Mutex<StateNotice>,
    wake_fd: OwnedFd,
}

impl StreamNotify {
    fn note_frame(&self, coalesce_private: bool) {
        if coalesce_private {
            self.private_frame_notes.fetch_add(1, Ordering::Relaxed);
            // A pending notification represents the ring, not a count of samples. While
            // the consumer is busy or all leases are held, its existing readiness is
            // enough. The true->false consume and this swap are one atomic handoff.
            if self.frame_ready.swap(true, Ordering::AcqRel) {
                return;
            }
            self.private_frame_wakes.fetch_add(1, Ordering::Relaxed);
        } else {
            self.frame_ready.store(true, Ordering::Release);
        }
        signal_eventfd(self.wake_fd.as_raw_fd());
    }

    fn record_state(&self, error: i32) {
        let mut state = self.state.lock().unwrap();
        state.seq += 1;
        if error != 0 {
            state.error = error;
            state.remote_error = true;
        }
    }

    fn state(&self) -> StateNotice {
        *self.state.lock().unwrap()
    }

    fn take_state(&self) -> StateNotice {
        let mut state = self.state.lock().unwrap();
        let notice = *state;
        state.error = 0;
        state.remote_error = false;
        notice
    }

    fn inject_error(&self, error: i32) {
        let mut state = self.state.lock().unwrap();
        if state.error == 0 {
            state.error = error;
        }
    }
}

fn read_mode_byte(peer: RawFd, stop: RawFd, stopped: &AtomicBool) -> Option<u8> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if stopped.load(Ordering::Acquire) {
            return None;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return None;
        }
        let mut pfd = [
            libc::pollfd { fd: peer, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: stop, events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: bounded poll waiting for 1-byte stream selector or stop.
        let r = unsafe { libc::poll(pfd.as_mut_ptr(), 2, rem.as_millis().clamp(1, i32::MAX as u128) as i32) };
        if r < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        if r == 0 || pfd[1].revents != 0 {
            return None;
        }
        let mut mode = 0u8;
        loop {
            // SAFETY: reads 1 byte from peer.
            let n = unsafe { libc::read(peer, (&raw mut mode).cast(), 1) };
            if n == 1 {
                return valid_mode(mode).then_some(mode);
            }
            if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
    }
}

fn peer_already_closed(peer: RawFd) -> bool {
    let mut pfd = libc::pollfd { fd: peer, events: libc::POLLIN | libc::POLLHUP, revents: 0 };
    // SAFETY: zero-timeout check for premature peer hangup before opening HAL.
    let r = unsafe { libc::poll(&mut pfd, 1, 0) };
    r > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0
}

fn wait_stop_ack(
    camera: &Camera,
    notify: &StreamNotify,
    stop: &OwnedFd,
    stopped: &AtomicBool,
    target_seq: u64,
    timeout_ms: i32,
) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(1) as u64);
    while !stopped.load(Ordering::Acquire) {
        if camera.is_gone() {
            return false;
        }
        if notify.state().seq >= target_seq && !camera.is_running() {
            return true;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            break;
        }
        let mut fds = [
            libc::pollfd { fd: notify.wake_fd.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: stop.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: bounded poll waiting for helper's Kind::State stop acknowledgement.
        let r = unsafe { libc::poll(fds.as_mut_ptr(), 2, rem.as_millis().clamp(1, i32::MAX as u128) as i32) };
        if r < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if r == 0 || fds[1].revents != 0 {
            break;
        }
        if fds[0].revents != 0 {
            drain_eventfd(notify.wake_fd.as_raw_fd());
        }
    }
    !camera.is_gone() && !camera.is_running() && notify.state().seq >= target_seq
}

fn close_helper(helper: &mut Option<HelperSession>, source: &SharedCamera) {
    if let Some(h) = helper.take() {
        h.camera.listen(None);
        source.recycle(&h.camera);
    }
}

/// The models whose stills are YUV unless `ONEIOS_CAMERA_RAW` asks for RAW16: the S26 Ultra, the Z Fold5, whose
/// HAL does not return from the rear camera's start with a RAW16 stream (#416), and the Galaxy S24 Exynos (SM-S921B),
/// whose front RAW16 stills came out very noisy (ISO 2918, 30 ms indoors, 2026-12-23 16:02) where its provider's
/// processed YUV stills of the same scene were clean (15:11).
const YUV_STILL_MODELS: [&str; 3] = ["SM-S948", "SM-F946", "SM-S921B"];

fn yuv_still_model(model: &str) -> bool {
    YUV_STILL_MODELS.iter().any(|m| model.starts_with(m))
}

// Only the documented values are overrides. In particular, a shell wrapper
// exporting an empty variable must not enable raw capture on the S26 Ultra
// or disable the automatic YUV retry for a different model.
fn camera_raw_override(setting: Option<&std::ffi::OsStr>) -> Option<bool> {
    match setting.and_then(std::ffi::OsStr::to_str) {
        Some("0") => Some(false),
        Some("1") => Some(true),
        _ => None,
    }
}

/// Only automatic RAW can fall back. The session latch bounds retries across all guest opens.
fn note_raw_hang(raw_still: bool, forced: bool, raw_hung: &mut bool) -> bool {
    if raw_still && !forced && !*raw_hung {
        *raw_hung = true;
        logi!("ikernel: camera: that start asked for RAW16 stills: YUV stills from now on in this session");
        return true;
    }
    false
}

/// S26 preview and still outputs share the 4:3 aspect ratio on the HAL side. A 16:9 preview makes the
/// telephoto HAL crop or zero the 4:3 still (3x looks digitally zoomed; 5x turns black). Use 1440x1080
/// for the HAL preview and let the guest stream crop it to its unchanged 16:9 wire shape.
fn camera_preview_request(is_s26: bool, raw_still: bool, fixed_rate: bool, width: u32, height: u32) -> (u32, u32) {
    // All fixed video formats describe the actual HAL stream. Only Photo needs the 4:3 workaround.
    if is_s26 && !fixed_rate && !raw_still && (width, height) == (1920, 1080) {
        (1440, 1080)
    } else {
        (width, height)
    }
}

fn camera_preview_fps(is_s26: bool, raw_still: bool, role: u32) -> u32 {
    if is_s26 && !raw_still && role == OC_ROLE_TELE5 {
        60
    } else {
        DEFAULT_FPS
    }
}

/// How long a started stream waits for its first preview frame: after this a frame that misses the
/// acknowledged mode is used anyway, and no frame at all recycles the helper.
const FIRST_FRAME_WAIT: Duration = Duration::from_millis(1500);

/// Whether the first preview frame may define the 16-byte header: an exact match with the
/// acknowledged mode, or any frame once the wait expired (the HAL may have negotiated a fallback).
fn header_mode_ready(expected: Option<(u32, u32, u32)>, frame: (u32, u32, u32), waited: Duration) -> bool {
    match expected {
        None => true,
        Some(expected) => expected == frame || waited >= FIRST_FRAME_WAIT,
    }
}

/// Time left before a started stream without a header gives up on the helper, if it has a deadline.
fn first_frame_remaining(deadline: Option<Instant>, now: Instant) -> Option<Duration> {
    deadline.map(|deadline| deadline.saturating_duration_since(now))
}

// A ready frame can be pinned behind a full V2 arena or partially written
// descriptor. Once its deadline is due, only output, peer control, or the
// independently bounded lease/write expiry can unblock it, not a 1ms poll.
fn first_frame_poll_ms(remaining: Option<Duration>, output_blocked: bool) -> i32 {
    match remaining {
        None => -1,
        Some(d) if d.is_zero() && output_blocked => -1,
        Some(d) => d.as_millis().clamp(1, i32::MAX as u128) as i32,
    }
}

/// A first preview frame kept for the header fallback, with its pixels copied out of the ring scratch
/// buffer: a later read can overwrite that buffer even when it is rejected.
struct HeaderCandidate {
    frame: OcFrame,
    zoom: u32,
    pixels: Vec<u8>,
}

impl HeaderCandidate {
    fn save(raw: &[u8], frame: OcFrame, zoom: u32) -> Self {
        Self { frame, zoom, pixels: raw[..frame.bytes as usize].to_vec() }
    }

    /// Puts the saved pixels back and returns their exact header and zoom sideband.
    fn restore(self, raw: &mut [u8]) -> (OcFrame, u32) {
        raw[..self.pixels.len()].copy_from_slice(&self.pixels);
        (self.frame, self.zoom)
    }
}

/// What the first-frame loop does after trying the queued preview read.
#[derive(Debug, PartialEq, Eq)]
enum FirstFrameChoice {
    /// The read produced a usable frame: it wins over any saved candidate.
    Fresh,
    /// The read failed or was invalid at the deadline: use the candidate from this start.
    Candidate,
    /// The read failed or was invalid at the deadline and nothing valid arrived: recycle the helper.
    Recycle,
    /// Keep waiting: the deadline has not expired yet.
    Wait,
}

fn first_frame_choice(read_valid: bool, has_candidate: bool, deadline_expired: bool) -> FirstFrameChoice {
    match (read_valid, has_candidate, deadline_expired) {
        (true, _, _) => FirstFrameChoice::Fresh,
        (false, true, true) => FirstFrameChoice::Candidate,
        (false, _, true) => FirstFrameChoice::Recycle,
        (false, _, false) => FirstFrameChoice::Wait,
    }
}

/// One UI's 12 MP stills on the SM-S948 are 4000x3000 (portrait 3000x4000) on every lens.
/// The 200 MP wide sensor and 3x telephoto advertise other 4:3 readouts in the HAL; the host
/// stream uniformly scales the 3x 3648x2736 output to this geometry without cropping.
const S26_STILL_WIDTH: u32 = 4000;
const S26_STILL_HEIGHT: u32 = 3000;

/// A working physical video route, saved until the first verified frame on its replacement.
struct PreviousVideoRoute {
    requested_role: u32,
    role: u32,
    rotation: u32,
    zoom_factor: f32,
    controls: ControlState,
}

struct PendingStreamStart {
    seq: u64,
    deadline: Instant,
    started: bool,
    still: Option<(u32, u32)>,
    still_tags: VecDeque<u32>,
    // Ignore frames from the superseded pre-header start until its requested mode arrives.
    header_mode: Option<(u32, u32, u32)>,
}

impl PendingStreamStart {
    fn clear_frames(&mut self, notify: &StreamNotify) {
        self.started = false;
        self.still = None;
        self.still_tags.clear();
        notify.frame_ready.store(false, Ordering::Release);
        notify.still_ready.store(false, Ordering::Release);
    }

    fn arm(&mut self, ack_ms: i32) {
        self.seq += 1;
        self.deadline = Instant::now() + Duration::from_millis(ack_ms.max(1) as u64);
    }
}

#[allow(clippy::too_many_arguments)]
fn restart_before_header(
    camera: &Camera,
    notify: &StreamNotify,
    role: u32,
    is_s26: bool,
    raw_still: bool,
    (req_w, req_h): (u32, u32),
    requested_fps: RateRequest,
    cameras: &[OcCamera],
    active_controls: &mut ControlState,
    rotation: u32,
    start_ack_ms: i32,
    state: &mut PendingStreamStart,
) -> Result<(), i32> {
    state.clear_frames(notify);

    let (preview_w, preview_h, preview_fps) = requested_fps.preview(is_s26, raw_still, role, (req_w, req_h));
    let still = stream_still_request(role, cameras, requested_fps.video());
    state.arm(start_ack_ms);
    requested_fps.start(camera, role, preview_w, preview_h, preview_fps, still, raw_still)?;
    state.header_mode = Some((preview_w, preview_h, preview_fps));
    // Start clears the HAL crop. Restore this lens's already calibrated ratio
    // before metering and the one-shot AF trigger use the new field of view.
    // Only cache it again if the nonblocking control write succeeded.
    if let Some(zoom) = active_controls.zoom_ratio.take() {
        forward_control(camera, active_controls, CameraControl::ZoomRatio(zoom), rotation);
    }
    replay_controls_for_role(camera, active_controls, rotation);
    Ok(())
}

fn camera_session<'a>(helper: &'a mut Option<HelperSession>, source: &SharedCamera) -> Option<&'a HelperSession> {
    if helper.as_ref().is_some_and(|h| h.camera.is_gone()) {
        logi!("ikernel: camera: previous helper exited; respawning");
        close_helper(helper, source);
    }
    if helper.is_none() {
        let Some(camera) = source.acquire() else {
            loge!("ikernel: camera: failed to start helper");
            return None;
        };
        let cameras = camera.list(8, Duration::from_secs(3));
        if camera.is_gone() {
            loge!("ikernel: camera: helper exited before listing cameras");
            source.recycle(&camera);
            return None;
        }
        if cameras.is_empty() {
            loge!("ikernel: camera: helper pid {} listed 0 cameras; recycling helper", camera.pid());
            source.recycle(&camera);
            return None;
        }
        *helper = Some(HelperSession { camera, cameras });
    }
    helper.as_ref()
}

fn listen_camera(session: &HelperSession, coalesce_private: bool) -> Option<Arc<StreamNotify>> {
    let Ok(wake_fd) = new_eventfd() else {
        return None;
    };
    let notify = Arc::new(StreamNotify {
        frame_ready: AtomicBool::new(false),
        still_ready: AtomicBool::new(false),
        private_frame_notes: AtomicU64::new(0),
        private_frame_wakes: AtomicU64::new(0),
        state: Mutex::new(StateNotice::default()),
        wake_fd,
    });
    let notify_cb = notify.clone();
    session.camera.listen(Some(Arc::new(move |ev| {
        match ev {
            Event::Frame => {
                notify_cb.note_frame(coalesce_private);
                return; // note_frame owns the Frame wake; State and Still remain unconditional.
            }
            Event::StillFrame(_) => notify_cb.still_ready.store(true, Ordering::Release),
            Event::State(code) => notify_cb.record_state(code),
        }
        signal_eventfd(notify_cb.wake_fd.as_raw_fd());
    })));
    Some(notify)
}

/// Per-connection transport evidence. Ring read includes copy/validation and is wall-clock,
/// while full wait measures unread readiness blocked by the bounded arena; neither is sensor FPS.
#[derive(Default)]
struct PrivateTransportStats {
    ring_read: StageTiming,
    full_since: Option<Instant>,
    full_periods: u64,
    full_wait: Duration,
    immediate_polls: u64,
    local_rearms: u64,
}

impl PrivateTransportStats {
    fn observe_full(&mut self, full_with_pending: bool, now: Instant) {
        if full_with_pending {
            if self.full_since.is_none() {
                self.full_since = Some(now);
                self.full_periods += 1;
            }
        } else if let Some(since) = self.full_since.take() {
            self.full_wait = self.full_wait.saturating_add(now.saturating_duration_since(since));
        }
    }

    fn report(&self, notify: &StreamNotify, arena: Option<&shared_nv12::Arena>) {
        let [reads, read_mean_us, read_max_us] = self.ring_read.summary();
        let (peak, [released, lease_mean_us, lease_max_us]) =
            arena.map_or((0, [0; 3]), |a| (a.peak_inflight, a.lease_hold.summary()));
        logi!(
            "ikernel: camera: PRIVATE transport frame_notes={} frame_wakes={} local_rearms={} immediate_polls={} ring_read_attempts={} ring_read_mean_us={} ring_read_max_us={} peak_leases={} releases={} lease_hold_mean_us={} lease_hold_max_us={} pending_full_periods={} pending_full_observed_ms={}",
            notify.private_frame_notes.load(Ordering::Relaxed),
            notify.private_frame_wakes.load(Ordering::Relaxed),
            self.local_rearms,self.immediate_polls,reads,read_mean_us,read_max_us,
            peak,released,lease_mean_us,lease_max_us,
            self.full_periods,self.full_wait.as_millis()
        );
    }
}

// The eighth argument is a test-only injection; production retains seven arguments.
#[cfg_attr(test, allow(clippy::too_many_arguments))]
fn stream_peer(
    peer: OwnedFd,
    incoming: &mut Incoming,
    stop: &OwnedFd,
    stopped: &AtomicBool,
    source: &SharedCamera,
    timeouts: ServerTimeouts,
    helper: &mut Option<HelperSession>,
    #[cfg(test)] model_for_test: Option<&str>,
) {
    set_send_buffer_size(peer.as_raw_fd(), PEER_SNDBUF_BYTES);
    // Read the 1-byte stream selector (5 = back, 7 = front).
    let Some(mode) = read_mode_byte(peer.as_raw_fd(), stop.as_raw_fd(), stopped) else {
        return;
    };
    let opened = Instant::now();
    // Native iKernel does not run the hosted session's host_env_apply. Detect the
    // physical model once and cache it; other devices keep RAW by default.
    static HOST_MODEL: LazyLock<Option<String>> =
        LazyLock::new(|| onebridges::hw::host_read("", "").ok().map(|facts| facts.model));
    let raw_override = camera_raw_override(std::env::var_os("ONEIOS_CAMERA_RAW").as_deref());
    let model = HOST_MODEL.as_deref();
    #[cfg(test)]
    let model = model_for_test.or(model);
    let yuv_default = model.is_some_and(yuv_still_model);
    let mut raw_allowed = raw_override.unwrap_or(!(yuv_default || incoming.raw_hung));
    let is_s26 = model.is_some_and(|model| model.starts_with("SM-S948"));

    let Some(mut session) = camera_session(helper, source) else { return };
    // Drain any immediately-queued extended control packets (e.g. OP_SELECT_ROLE for Ultrawide/Telephoto or initial
    // AF/AE/Zoom overrides sent right after open("/dev/idroid-camera-stream")) before opening the HAL stream.
    let mut parser = ControlStreamParser::default();
    let mut initial_cmds = Vec::new();
    if !parser.initial_batch(peer.as_raw_fd(), stop.as_raw_fd(), opened, &mut initial_cmds) {
        // A guest may close during a genuine switch. Detailed protocol rejection is
        // logged by the parser; this identifies a connection which never issued Start.
        logi!("ikernel: camera: mode {} closed before a complete startup request", mode);
        return;
    }
    if is_s26
        && !initial_cmds
            .iter()
            .find_map(|c| match c {
                GuestCommand::NativeStart(opt) => Some(opt.strict_nv12),
                _ => None,
            })
            .unwrap_or(false)
    {
        loge!("ikernel: camera: S26U requires strict shared NV12 startup");
        return;
    }
    let Some(mut requested_role) = mode_role(mode) else { return };
    let mut requested_size: Option<(u32, u32)> = None;
    let mut requested_fps = RateRequest::Auto;
    let mut initial_controls = Vec::new();
    let mut requested_torch: Option<u32> = None;
    let mut initial_stills = 0u32;
    let mut feedback = false;
    let mut applied_zoom = false;
    let mut native_zoom = false;
    let mut request_group = false;
    let mut request_private = false;
    let mut request_photo_group = false;
    let mut highres = None;
    let mut want_shared_photo = is_s26;
    let mut initial_group_zoom = None;
    let mut after_offer = Vec::new();
    let mut raw_still = false;
    for cmd in initial_cmds {
        // Options commit the start geometry, not the following physical
        // select/zoom commands. They may arrive in the same recv as the offer.
        // Preserve them across physical fallback, discard their physical
        // meaning only after the first-frame group ACK.
        if request_group {
            if matches!(cmd, GuestCommand::GroupZoom(_)) {
                return;
            } // no ACK yet
            after_offer.push(cmd);
            continue;
        }
        match cmd {
            GuestCommand::SelectRole(r) => {
                if requested_role != r {
                    initial_controls.retain(|c| !matches!(c, CameraControl::ZoomRatio(_)));
                }
                requested_role = r;
            }
            GuestCommand::SetSize(w, h) => requested_size = Some((w, h)),
            GuestCommand::SetFps(fps) => requested_fps = RateRequest::Legacy(fps),
            GuestCommand::Control(c) => initial_controls.push(c),
            GuestCommand::Torch(lvl) => requested_torch = Some(lvl),
            GuestCommand::Still => initial_stills = initial_stills.saturating_add(1),
            GuestCommand::Feedback => feedback = true,
            GuestCommand::NativeStart(opt) => {
                native_zoom = true;
                request_group = opt.logical && opt.feedback;
                request_private = opt.private;
                request_photo_group = opt.photo_group;
                highres = opt.highres;
                want_shared_photo = is_s26 || opt.shared_photo;
                initial_group_zoom = opt.initial_group_zoom;
                requested_role = opt.role.unwrap_or(mode_role(mode).unwrap());
                requested_size = opt.size;
                requested_fps = RateRequest::profiled(opt.fps);
                raw_still = opt.raw && raw_allowed;
                feedback |= opt.feedback;
                applied_zoom = opt.applied_zoom;
            }
            GuestCommand::RawStill => raw_still = raw_allowed,
            GuestCommand::RawRendered(_) => {} // No still delivered on this connection yet.
            GuestCommand::SharedReady(_) | GuestCommand::SharedRelease(_, _, _) | GuestCommand::GroupZoom(_) => return,
        }
    }
    let Some((mut role, mut req_w, mut req_h, default_orientation)) =
        select_stream_camera(requested_role, &session.cameras, native_zoom || requested_fps.video().is_some())
    else {
        return;
    };
    if let Some((sw, sh)) = requested_size {
        // OP_SET_SIZE was validated, bounded and aligned by the parser.
        (req_w, req_h) = (sw, sh);
    }
    // Distinguish the originally selected physical fallback from the logical
    // parent's session identity. Tele3 may lack an independent UHD YUV mode
    // even though the unbound parent legitimately negotiates that tuple.
    let physical_role = role;
    let physical_ok = can_start_video(session, requested_role, role, (req_w, req_h), requested_fps.video());
    // RAW capability in a native Photo packet is not a request to force RAW.
    // An old helper has no LPH1 pair; leave it on the exact requested physical role.
    let photo24_fallback = is_s26
        && highres == Some(onecamera::msg::HIGHRES_PHOTO_SIZES[0])
        && !raw_still
        && requested_role == role
        && highres_role_mask(onecamera::msg::HIGHRES_PHOTO_SIZES[0]) & (1u8.checked_shl(role).unwrap_or(0)) != 0
        && session.camera.logical_photo_geometry() == Some((onecamera::msg::HIGHRES_PHOTO_PREVIEW, (4000, 3000)));
    if highres.is_some_and(|size| {
        !is_s26
            || raw_still
            || requested_role != role
            || highres_role_mask(size) & (1u8.checked_shl(role).unwrap_or(0)) == 0
            || !session.camera.supports_highres_photo(size)
    }) {
        // No HAL Start has been issued. A legacy/unsupported Photo24 helper
        // may still have an exact ordinary logical group ready for a new graph.
        if photo24_fallback
            && !session.camera.is_gone()
            && !session.camera.is_running()
            && !stopped.load(Ordering::Acquire)
            && !peer_already_closed(peer.as_raw_fd())
        {
            send_photo24_failure(peer.as_raw_fd(), false);
        }
        return;
    }
    let photo_geometry = (request_photo_group
        && is_s26
        && !raw_still
        && requested_role == role
        && matches!(role, OC_ROLE_WIDE | OC_ROLE_ULTRAWIDE | OC_ROLE_TELE3 | OC_ROLE_TELE5))
    .then(|| {
        highres.map(|s| (onecamera::msg::HIGHRES_PHOTO_PREVIEW, s)).or_else(|| session.camera.logical_photo_geometry())
    })
    .flatten();
    let mut pending_group = if request_group
        && (photo_geometry.is_some()
            || eligible_logical_video(
                session,
                is_s26,
                requested_role,
                role,
                (req_w, req_h),
                requested_fps.video(),
                initial_group_zoom,
                request_private,
            )) {
        highres.map_or(LOGICAL_REAR_ROLES, highres_role_mask)
    } else {
        0
    };
    if let Some(size) = highres {
        if pending_group == 0 {
            return;
        }
        if size == onecamera::msg::HIGHRES_PHOTO_SIZES[0] {
            logi!(
                "ikernel: camera: oneios-camera-photo-hires-v2 requesting logical 24MP {}x{} initial zoom={:?}",
                size.0,
                size.1,
                initial_group_zoom
            );
        } else {
            logi!("ikernel: camera: oneios-camera-photo-hires-v1 requesting Wide 1x {}x{}", size.0, size.1);
        }
    }
    if request_private && pending_group == 0 {
        loge!(
            "ikernel: camera: rejected PRIVATE route role {} exact {}x{}@{:?} (LPV1/role/profile eligibility)",
            requested_role,
            req_w,
            req_h,
            requested_fps
        );
        return;
    }
    if pending_group == 0 && !physical_ok {
        loge!(
            "ikernel: camera: role {} does not advertise requested video {}x{}@{:?}",
            requested_role,
            req_w,
            req_h,
            requested_fps
        );
        return;
    }
    if peer_already_closed(peer.as_raw_fd()) {
        return;
    }

    let Some(mut notify) = listen_camera(session, request_private) else { return };
    let mut active_rotation = sensor_to_guest_rotation(default_orientation);
    let mut zoom_factor = stream_zoom_scale(native_zoom, requested_role, role, &session.cameras);
    // A lens-relative OP_ZOOM after a rejected selector belongs to that rejected
    // lens, not the currently visible one. Re-arm only on a supported selector.
    let mut rejected_selector = false;
    let mut previous_video: Option<PreviousVideoRoute> = None;
    // A successful Start acknowledgement is not a successful restoration.
    // Keep the old peer and its last displayed pixels until verified new pixels arrive.
    let mut restoring_video = false;
    let mut pending_video_zoom = None;
    let mut active_controls = ControlState::default();
    let still_req = stream_still_request(role, &session.cameras, requested_fps.video());
    let (preview_w, preview_h, preview_fps) = requested_fps.preview(is_s26, raw_still, role, (req_w, req_h));
    logi!(
        "ikernel: camera: mode {} -> starting role {} {}x{}@{} still={:?} (helper pid {}, logical={} private={})",
        mode,
        role,
        preview_w,
        preview_h,
        preview_fps,
        still_req,
        session.camera.pid(),
        pending_group != 0,
        request_private
    );
    // Prime the requested HAL zoom *before the first capture*, not with a
    // later control following the first visible buffer. Known only for LGV2;
    // the link will reject non-neutral zoom on an LGV1-only helper.
    let start_milli = initial_group_zoom.unwrap_or(1000);
    let group_started = pending_group != 0
        && match photo_geometry {
            Some((preview, still)) => session.camera.start_logical_photo_at(preview, still, DEFAULT_FPS, start_milli),
            None => {
                session.camera.start_logical_video_at((preview_w, preview_h, preview_fps), start_milli, request_private)
            }
        }
        .is_ok();
    if group_started {
        role = OC_ROLE_WIDE; // stable helper ring identity, never the reported physical sensor
    } else {
        pending_group = 0;
        if request_private || highres.is_some() || !physical_ok {
            logi!(
                "ikernel: camera: no exact physical fallback for role {} {}x{}@{}",
                requested_role,
                req_w,
                req_h,
                preview_fps
            );
            return;
        }
    }
    if let Err(e) = if group_started {
        Ok(())
    } else {
        requested_fps.start(&session.camera, role, preview_w, preview_h, preview_fps, still_req, raw_still)
    } {
        loge!("ikernel: camera: start role {} failed (errno {}); recycling helper", role, e);
        close_helper(helper, source);
        return;
    }
    // As with a live lens switch, queue controls behind Start so they reach
    // the selected backend even if opening it required a teardown and retry.
    // A pending logical Start already includes its initial HAL ratio. Defer
    // controls, including Reset, until commit so none can undo it before
    // the proven first frame. They are replayed in order on physical fallback.
    let mut deferred_controls = Vec::new();
    for ctrl in initial_controls {
        if group_started {
            deferred_controls.push(GuestCommand::Control(ctrl));
        } else {
            let ctrl = routed_control(ctrl, zoom_factor);
            forward_control(&session.camera, &mut active_controls, ctrl, active_rotation);
        }
    }
    if zoom_factor != 1.0 && active_controls.zoom_ratio.is_none() {
        let zoom = routed_control(CameraControl::ZoomRatio(1.0), zoom_factor);
        forward_control(&session.camera, &mut active_controls, zoom, active_rotation);
    }
    // Send after Start on the ordered helper socket so the HAL patches the active
    // capture request instead of engaging an idle torch lock before opening the lens.
    if let Some(lvl) = requested_torch {
        let _ = session.camera.set_torch(role, lvl);
    }

    // A late RAW opt-in only affects the next Start, not the one in flight.
    let mut started_raw = raw_still && still_req.is_some();
    let mut invalid_first_frame = false;
    let mut frame = OcFrame::default();
    let mut still_frame = OcFrame::default();
    let mut tx = StreamTx::new();
    tx.highres = highres;
    tx.shared_required = is_s26;
    let mut private_transport = PrivateTransportStats::default();
    tx.feedback = feedback;
    tx.raw_still = raw_still;
    let mut logical_target = None; // latest marker14 target
    let mut video_zoom_hold: Option<Instant> = None; // S26U logical 60fps movie endpoint debounce
    let mut photo_zoom = PhotoZoomPacer::default();
    let mut last_preview_ts_ns = 0u64;
    let mut last_still_ts_ns = 0u64;
    let mut header_sent = false;
    let mut header_prev_dims = (0u32, 0u32);
    let mut header_still_dims = (0u32, 0u32);
    let mut header_wait: Option<Instant> = None;
    let mut header_deadline: Option<Instant> = None;
    // A valid frame read from the stream that only missed the acknowledged mode. The deadline decides
    // whether it is used for the header instead of recycling the helper.
    let mut candidate_frame: Option<HeaderCandidate> = None;
    // Dynamic V2 offers precede images. Keep the proven first frame in tx.raw
    // until READY (or decline); don't re-read the ring or lose the first sample.
    let mut priming_frame = None;
    let mut recycle_helper = false;
    let mut deferred_stills = initial_stills;
    let mut fallback_still_pending = 0u32;
    // Uses the same sensor frame already in tx.raw after its video packet drains.
    // No extra pixel buffer. Shutter during recording must not consume a movie sample.
    let mut video_snapshot: Option<(OcFrame, u32)> = None;
    let mut next_still_tag = 1u32;
    let mut still_deadline: Option<Instant> = None;
    // A pending shutter owns the current lens until its tagged pixels are queued.
    // Match the existing conservative write-stall budget rather than spin forever.
    const STILL_WAIT: Duration = Duration::from_millis(WRITE_STALL_TIMEOUT_MS as u64);
    let mut stream_start = PendingStreamStart {
        seq: 1,
        deadline: Instant::now() + Duration::from_millis(timeouts.start_ack_ms.max(1) as u64),
        started: false,
        still: None,
        still_tags: VecDeque::new(),
        header_mode: None,
    };
    // Only one untagged helper Start may be outstanding. Buffer commands read while
    // opening; coalesce only compatible lens/zoom bursts and preserve all barriers.
    // Backpressure the peer once the bounded queue is full.
    let mut cmds = deferred_controls;
    cmds.extend(after_offer);
    let mut read_cmds = Vec::new();
    // At most one additional parser batch (64 commands) is read while below
    // this watermark. Keep parsing a fragmented NativeStart in its own batch.
    const DEFERRED_COMMAND_WATERMARK: usize = 64;

    while !stopped.load(Ordering::Acquire) {
        let now = Instant::now();
        // A committed logical movie owns an immutable tuple on this socket:
        // reconfiguration closes it, and pre-ACK/physical routes never debounce.
        let endpoint_video = is_s26
            && stream_start.started
            && header_sent
            && tx.logical_roles != 0
            && tx.applied_zoom
            && !tx.logical_photo
            && requested_fps.video() == Some(60);
        if !endpoint_video {
            video_zoom_hold = None;
        }
        if request_private {
            private_transport.observe_full(
                notify.frame_ready.load(Ordering::Acquire)
                    && tx.shared.as_ref().is_some_and(|a| a.active() && a.free().is_none()),
                now,
            );
        }
        let shared_remaining = tx.shared_timeout(Duration::from_millis(timeouts.write_stall_ms.max(1) as u64), now);
        if shared_remaining == Some(Duration::ZERO) {
            loge!("ikernel: camera: shared NV12 peer stalled; retiring connection without reusing leased slots");
            break;
        }
        // A completed frame may still be draining into the socket, but StreamTx
        // owns its pixels independently then. Do not reset its framing on Start.
        if stream_start.still_tags.is_empty()
            && fallback_still_pending == 0
            && video_snapshot.is_none()
            && !(want_shared_photo && tx.is_busy())
            && !(highres.is_some() && tx.highres_arena.as_ref().is_some_and(|a| a.active() && a.free().is_none()))
        {
            still_deadline = None;
        }
        if still_deadline.is_some_and(|deadline| now >= deadline) {
            loge!("ikernel: camera: role {} shutter timed out; closing stream instead of discarding it", role);
            recycle_helper = true;
            break;
        }
        let frame_remaining = first_frame_remaining(header_deadline, now);
        let start_timeout = !stream_start.started && now >= stream_start.deadline;
        // This deadline belongs to the current Start, not to the socket header.
        // In particular a rollback, or a post-header photo lens change, still needs pixels.
        let waiting_for_frame = header_deadline.is_some();
        let queued_ready = stream_start.started
            && priming_frame.is_none()
            && pending_group == 0
            && !restoring_video
            && still_deadline.is_none()
            && dispatchable_command(&cmds, previous_video.is_some());
        let frame_timeout = stream_start.started
            && waiting_for_frame
            // A strict full arena cannot inspect the pending route yet. Its
            // existing lease/write-stall timeout is the bound until release.
            && !(tx.shared_required && (tx.is_busy() || tx.shared_blocked()))
            && frame_remaining == Some(Duration::ZERO)
            && (invalid_first_frame || !notify.frame_ready.load(Ordering::Acquire))
            && candidate_frame.is_none();
        if frame_timeout && (previous_video.is_some() || pending_group != 0) {
            // A live lens can ACK without ever producing pixels. Keep the old connection
            // header and take the same bounded rollback path as a refused mode.
            header_deadline = None;
            notify.inject_error(libc::EPROTO);
            signal_eventfd(notify.wake_fd.as_raw_fd());
        } else if start_timeout || frame_timeout {
            if start_timeout {
                loge!(
                    "ikernel: camera: role {} start timed out after {} ms (helper pid {} wedged); recycling helper",
                    role,
                    timeouts.start_ack_ms,
                    session.camera.pid()
                );
            } else {
                loge!(
                    "ikernel: camera: role {} acknowledged the start but sent no usable preview frame in {} ms; recycling helper (helper pid {})",
                    role,
                    FIRST_FRAME_WAIT.as_millis(),
                    session.camera.pid()
                );
            }
            let retry_group = !request_private && highres.is_none() && pending_group != 0 && !header_sent;
            pending_group = 0;
            let retry = note_raw_hang(started_raw, raw_override == Some(true), &mut incoming.raw_hung) || retry_group;
            close_helper(helper, source);
            if !retry || header_sent || stopped.load(Ordering::Acquire) || peer_already_closed(peer.as_raw_fd()) {
                return;
            }
            // Keep the socket, partial command parser and requested options. A fresh
            // listener and sequence prevent a stale State or frame satisfying Start.
            let Some(fresh) = camera_session(helper, source) else { return };
            session = fresh;
            if retry_group {
                // The timed-out helper never proved a group. Do not turn its
                // Wide ring anchor into a fallback lens, even across respawn.
                if !can_start_video(session, requested_role, physical_role, (req_w, req_h), requested_fps.video()) {
                    return;
                }
                role = physical_role;
                active_rotation = sensor_to_guest_rotation(default_orientation);
                zoom_factor = stream_zoom_scale(native_zoom, requested_role, physical_role, &session.cameras);
            }
            if stopped.load(Ordering::Acquire) || peer_already_closed(peer.as_raw_fd()) {
                return;
            }
            let Some(listener) = listen_camera(session, false) else { return };
            notify = listener;
            raw_allowed = false;
            started_raw = false;
            invalid_first_frame = false;
            tx.raw_still = false;
            stream_start.seq = 0;
            header_deadline = None;
            header_wait = None;
            deferred_stills = deferred_stills
                .saturating_add(stream_start.still_tags.len() as u32)
                .saturating_add(fallback_still_pending)
                .min(MAX_PENDING_STILLS as u32);
            fallback_still_pending = 0;
            still_deadline = None;
            logi!("ikernel: camera: retrying physical role {} on the same connection", role);
            if let Err(e) = restart_before_header(
                &session.camera,
                &notify,
                role,
                is_s26,
                false,
                (req_w, req_h),
                requested_fps,
                &session.cameras,
                &mut active_controls,
                active_rotation,
                timeouts.start_ack_ms,
                &mut stream_start,
            ) {
                loge!("ikernel: camera: YUV retry failed (errno {}); recycling helper", e);
                close_helper(helper, source);
                return;
            }
            if let Some(lvl) = requested_torch {
                let _ = session.camera.set_torch(role, lvl);
            }
            continue;
        }
        let private_packed_ready = request_private
            && header_sent
            && stream_start.started
            && header_deadline.is_none()
            && stream_start.header_mode.is_none()
            && candidate_frame.is_none()
            && previous_video.is_none()
            && !restoring_video
            && fallback_still_pending == 0
            && !tx.is_busy()
            && tx.shared_direct
            && tx.shared.as_ref().is_some_and(|a| a.active() && a.free().is_some())
            && notify.frame_ready.load(Ordering::Acquire);
        if private_packed_ready {
            private_transport.immediate_polls += 1;
        }
        // Poll once even for a backlog sample so Stop, handoff, peer controls and
        // lease releases retain priority. A full arena or partial descriptor is
        // never an immediate poll reason (avoids a busy-spin under backpressure).
        let mut poll_timeout_ms = if queued_ready || private_packed_ready {
            0
        } else if !stream_start.started {
            stream_start.deadline.saturating_duration_since(now).as_millis().clamp(1, i32::MAX as u128) as i32
        } else {
            first_frame_poll_ms(frame_remaining, tx.is_busy() || tx.shared_blocked())
        };
        if tx.is_busy() {
            if tx.timed_out(timeouts.write_stall_ms) {
                loge!(
                    "ikernel: camera: role {} peer write stalled for {} ms; closing stream",
                    role,
                    timeouts.write_stall_ms
                );
                break;
            }
            let tx_rem = tx.remaining_ms(timeouts.write_stall_ms).max(1);
            poll_timeout_ms = if poll_timeout_ms < 0 { tx_rem } else { poll_timeout_ms.min(tx_rem) };
        }
        if let Some(rem) = shared_remaining {
            let rem = rem.as_millis().clamp(1, i32::MAX as u128) as i32;
            poll_timeout_ms = if poll_timeout_ms < 0 { rem } else { poll_timeout_ms.min(rem) };
        }
        if let Some(deadline) = still_deadline {
            let rem = deadline.saturating_duration_since(now).as_millis().clamp(1, i32::MAX as u128) as i32;
            poll_timeout_ms = if poll_timeout_ms < 0 { rem } else { poll_timeout_ms.min(rem) };
        }
        if let Some(deadline) = video_zoom_hold.filter(|_| still_deadline.is_none()) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let rem = if remaining.is_zero() { 0 } else { remaining.as_millis().max(1) as i32 };
            poll_timeout_ms = if poll_timeout_ms < 0 { rem } else { poll_timeout_ms.min(rem) };
        }
        // Lease releases must remain readable even if deferred control work is at its watermark.
        // A separate hard bound below closes an abusive peer instead of growing controls indefinitely.
        let read_peer = cmds.len() < DEFERRED_COMMAND_WATERMARK
            || tx.shared.as_ref().is_some_and(|arena| arena.needs_peer_control())
            || tx.highres_arena.as_ref().is_some_and(|arena| arena.needs_peer_control());
        let peer_events =
            libc::POLLHUP | if read_peer { libc::POLLIN } else { 0 } | if tx.is_busy() { libc::POLLOUT } else { 0 };
        let mut fds = [
            libc::pollfd { fd: peer.as_raw_fd(), events: peer_events, revents: 0 },
            libc::pollfd { fd: incoming.listener.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: stop.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: notify.wake_fd.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd {
                // A submitted Photo shutter owns its connection through the last wire byte, not just HAL capture.
                fd: incoming
                    .pending
                    .as_ref()
                    .filter(|_| !want_shared_photo || still_deadline.is_none())
                    .map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: blocks event-driven until frame arrival, socket drain, control command, camera switch, disconnect,
        // stop, or timeout.
        let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, poll_timeout_ms) };
        if r < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if r == 0 {
            if tx.timed_out(timeouts.write_stall_ms) {
                loge!(
                    "ikernel: camera: role {} peer write stalled for {} ms; closing stream",
                    role,
                    timeouts.write_stall_ms
                );
                break;
            }
            let first_frame_due = stream_start.started
                && waiting_for_frame
                && first_frame_remaining(header_deadline, Instant::now()) == Some(Duration::ZERO);
            if !queued_ready
                && !private_packed_ready
                && !(still_deadline.is_none() && video_zoom_hold.is_some_and(|deadline| Instant::now() >= deadline))
                && (!first_frame_due || (!notify.frame_ready.load(Ordering::Acquire) && candidate_frame.is_none()))
            {
                continue;
            }
        }
        if fds[2].revents != 0 || stopped.load(Ordering::Acquire) {
            break;
        }
        if fds[4].revents != 0 && incoming.valid_replacement(fds[4].revents, session, is_s26) {
            logi!("ikernel: camera: preempting role {} for incoming stream request", role);
            break;
        }
        if fds[1].revents & libc::POLLIN != 0 {
            incoming.accept();
        }
        if fds[0].revents != 0 || queued_ready {
            let mut peer_closed = (fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0;
            if fds[0].revents & libc::POLLIN != 0 {
                read_cmds.clear();
                if !parser.read_complete_batch(peer.as_raw_fd(), stop.as_raw_fd(), &mut read_cmds) {
                    break;
                }
                if matches!(cmds.last(), Some(GuestCommand::Control(CameraControl::ZoomRatio(_))))
                    && matches!(read_cmds.first(), Some(GuestCommand::Control(CameraControl::ZoomRatio(_))))
                    || tx.applied_zoom
                        && matches!(cmds.last(), Some(GuestCommand::GroupZoom(_)))
                        && matches!(read_cmds.first(), Some(GuestCommand::GroupZoom(_)))
                {
                    cmds.pop();
                }
                // Release shared slots before applying control barriers (including an in-flight Start).
                for cmd in read_cmds.drain(..) {
                    let was_blocked = tx.shared_required && tx.shared_blocked();
                    let ack = match cmd {
                        GuestCommand::SharedReady(epoch) => Some(tx.confirm_shared(epoch)),
                        GuestCommand::SharedRelease(epoch, sequence, slot) => Some(
                            tx.arena_for_epoch(epoch)
                                .and_then(|arena| arena.release(shared_nv12::Token { epoch, sequence, slot })),
                        ),
                        _ => None,
                    };
                    match ack {
                        None if cmds.len() < DEFERRED_COMMAND_WATERMARK * 2 => cmds.push(cmd),
                        None => {
                            peer_closed = true;
                            break;
                        }
                        Some(Ok(())) => {
                            if was_blocked
                                && header_sent
                                && stream_start.started
                                && header_deadline.is_some()
                                && !tx.shared_blocked()
                            {
                                // Only a full→free transition grants a fresh
                                // bounded proof window. The ring can return
                                // transient Again while its producer writes.
                                // Actual no-frame still fails after this window.
                                header_deadline = Some(Instant::now() + FIRST_FRAME_WAIT);
                                invalid_first_frame = false;
                                notify.frame_ready.store(true, Ordering::Release);
                            }
                        }
                        Some(Err(())) => {
                            peer_closed = true;
                            break;
                        }
                    }
                }
            }
            // Do not send a second Start until its predecessor's State has been
            // consumed. The helper socket protocol has no per-request State ID.
            // Also let a confirmed rollback complete before trying another lens.
            while !peer_closed
                && priming_frame.is_none()
                && pending_group == 0
                && stream_start.started
                && !restoring_video
                && still_deadline.is_none()
                && notify.state().error == 0
                && !session.camera.is_gone()
                && dispatchable_command(&cmds, previous_video.is_some())
            {
                coalesce_lens_bursts(&mut cmds, |wanted| {
                    select_stream_camera(wanted, &session.cameras, native_zoom || requested_fps.video().is_some())
                        .is_some_and(|(actual, w, h, orient)| {
                            let size = if header_sent { (req_w, req_h) } else { requested_size.unwrap_or((w, h)) };
                            can_start_video(session, wanted, actual, size, requested_fps.video())
                                && (!header_sent
                                    || requested_fps.video().is_none()
                                    || rotated_dimensions(size.0, size.1, sensor_to_guest_rotation(orient))
                                        == header_prev_dims)
                        })
                });
                let cmd = cmds.remove(0);
                if highres.is_some_and(|size| match &cmd {
                    GuestCommand::RawStill => true,
                    GuestCommand::SelectRole(wanted) => {
                        highres_role_mask(size) & (1u8.checked_shl(*wanted).unwrap_or(0)) == 0
                    }
                    _ => false,
                }) {
                    peer_closed = true;
                    break;
                }
                match cmd {
                    GuestCommand::GroupZoom(z) => {
                        if highres.is_some_and(|size| !valid_highres_zoom(size, z, true)) {
                            peer_closed = true;
                            break;
                        }
                        if tx.logical_roles == 0 {
                            peer_closed = true;
                            break;
                        }
                        if tx.applied_zoom {
                            logical_target = Some(z);
                            if endpoint_video {
                                video_zoom_hold = video_zoom_endpoint_hold(
                                    active_controls.zoom_ratio,
                                    z,
                                    video_zoom_hold,
                                    Instant::now(),
                                );
                            }
                        } else if send_group_zoom(&session.camera, &mut active_controls, Some(z), None).is_err() {
                            peer_closed = true;
                            break;
                        }
                    }
                    // Legacy controls can be in flight before the guest receives tag 7.
                    // They describe a *physical* route; never apply them to a logical parent.
                    GuestCommand::SelectRole(_) | GuestCommand::Control(CameraControl::ZoomRatio(_))
                        if tx.logical_roles != 0 || pending_group != 0 =>
                    {
                        continue;
                    }
                    // Older Photo graphs replay a standalone maximum-FPS AE hint.
                    // Keep the proven non-fixed logical session; this is not a movie Start.
                    GuestCommand::SetFps(_) if tx.logical_photo => continue,
                    GuestCommand::NativeStart(_) | GuestCommand::SetSize(_, _) | GuestCommand::SetFps(_)
                        if tx.logical_roles != 0 || pending_group != 0 =>
                    {
                        peer_closed = true;
                        break;
                    }
                    GuestCommand::Feedback => tx.feedback = true,
                    GuestCommand::SharedReady(_) | GuestCommand::SharedRelease(_, _, _) => {
                        peer_closed = true;
                        break;
                    }
                    GuestCommand::NativeStart(opt) => {
                        if highres.is_some() || opt.highres.is_some() {
                            peer_closed = true;
                            break;
                        }
                        // A late PRIVATE offer cannot safely retrofit an already started legacy
                        // session, and must not deliver legacy frames under a PRIVATE contract.
                        if opt.private || (is_s26 && !opt.strict_nv12) {
                            peer_closed = true;
                            break;
                        }
                        if header_sent {
                            tx.shared_route_changed();
                        }
                        // The options arrived after the legacy initial wait. Apply the entire
                        // tuple in one start, never test the new fps against the previous lens.
                        let wanted = opt.role.unwrap_or(mode_role(mode).unwrap());
                        let Some((actual, w, h, orientation)) = select_stream_camera(wanted, &session.cameras, true)
                        else {
                            peer_closed = true;
                            break;
                        };
                        let size = opt.size.unwrap_or((w, h));
                        if !can_start_video(session, wanted, actual, size, opt.fps)
                            || (header_sent
                                && (actual != role
                                    || size != (req_w, req_h)
                                    || RateRequest::profiled(opt.fps) != requested_fps))
                        {
                            loge!(
                                "ikernel: camera: cannot satisfy late startup tuple for role {} at {}x{}@{:?}",
                                wanted,
                                size.0,
                                size.1,
                                opt.fps
                            );
                            peer_closed = true;
                            break;
                        }
                        let raw = raw_allowed && opt.raw;
                        let restart = !header_sent
                            && (role != actual
                                || (req_w, req_h) != size
                                || requested_fps != RateRequest::profiled(opt.fps)
                                || started_raw != (raw && opt.fps.is_none()));
                        let factor = stream_zoom_scale(true, wanted, actual, &session.cameras);
                        if actual != role {
                            active_controls.zoom_ratio = None;
                        } else if let Some(previous) = active_controls.zoom_ratio {
                            active_controls.zoom_ratio = Some(previous / zoom_factor * factor);
                        }
                        native_zoom = true;
                        zoom_factor = factor;
                        requested_role = wanted;
                        role = actual;
                        (req_w, req_h) = size;
                        requested_size = opt.size;
                        requested_fps = RateRequest::profiled(opt.fps);
                        active_rotation = sensor_to_guest_rotation(orientation);
                        tx.raw_still = raw;
                        if !header_sent {
                            want_shared_photo = is_s26 || opt.shared_photo;
                        }
                        tx.feedback |= opt.feedback;
                        tx.refused_physical = None;
                        rejected_selector = false;
                        if restart {
                            candidate_frame = None;
                            invalid_first_frame = false;
                            started_raw = raw && requested_fps.video().is_none();
                            if let Err(e) = restart_before_header(
                                &session.camera,
                                &notify,
                                role,
                                is_s26,
                                raw,
                                size,
                                requested_fps,
                                &session.cameras,
                                &mut active_controls,
                                active_rotation,
                                timeouts.start_ack_ms,
                                &mut stream_start,
                            ) {
                                loge!("ikernel: camera: profiled start failed (errno {})", e);
                                recycle_helper = true;
                                peer_closed = true;
                                break;
                            }
                        } else if let Some(zoom) = active_controls.zoom_ratio {
                            let _ = session.camera.set_control(CameraControl::ZoomRatio(zoom));
                        }
                    }
                    // A late opt-in applies at the next lens open. Do not interrupt preview.
                    GuestCommand::RawStill => tx.raw_still = raw_allowed,
                    GuestCommand::RawRendered(status) => tx.raw_rendered(status),
                    GuestCommand::Still => {
                        // A shutter is a control barrier: finish the latest target before
                        // the existing HAL still settle, never wait on a stalled V2 lease.
                        if send_group_zoom(&session.camera, &mut active_controls, logical_target, None).is_err() {
                            peer_closed = true;
                            break;
                        }
                        // The shutter barrier owns this interval. A later zoom
                        // may not spend credit left by pre-shutter preview.
                        photo_zoom = PhotoZoomPacer::default();
                        video_zoom_hold = None;
                        if !enqueue_still(
                            &session.camera,
                            role,
                            stream_start.still,
                            !tx.logical_photo,
                            header_prev_dims,
                            header_still_dims,
                            &mut next_still_tag,
                            &mut stream_start.still_tags,
                            &mut fallback_still_pending,
                        ) {
                            loge!("ikernel: camera: role {} could not submit shutter; closing stream", role);
                            peer_closed = true;
                            recycle_helper = true;
                            break;
                        }
                        still_deadline = Some(Instant::now() + STILL_WAIT);
                    }
                    GuestCommand::Control(CameraControl::ZoomRatio(_)) if rejected_selector => continue,
                    GuestCommand::Control(CameraControl::ZoomRatio(z)) if previous_video.is_some() => {
                        // Do not apply a new lens's digital crop to the previous one while the
                        // HAL is deciding whether it can start that physical stream.
                        pending_video_zoom = Some(z);
                    }
                    GuestCommand::Control(CameraControl::Reset) if tx.logical_roles != 0 => {
                        // A generic control reset must not undo the group FoV
                        // while Fig still treats those frames as HAL-cropped.
                        let previous = active_controls.zoom_ratio;
                        if session.camera.set_control(CameraControl::Reset).is_err() {
                            peer_closed = true;
                            break;
                        }
                        active_controls.apply(CameraControl::Reset);
                        if let Some(z) = previous {
                            let zoom = CameraControl::ZoomRatio(z);
                            if session.camera.set_control(zoom).is_err() {
                                peer_closed = true;
                                break;
                            }
                            active_controls.apply(zoom);
                        }
                    }
                    GuestCommand::Control(ctrl) => {
                        let ctrl = routed_control(ctrl, zoom_factor);
                        forward_control(&session.camera, &mut active_controls, ctrl, active_rotation);
                        if zoom_factor != 1.0 && ctrl == CameraControl::Reset {
                            let zoom = routed_control(CameraControl::ZoomRatio(1.0), zoom_factor);
                            forward_control(&session.camera, &mut active_controls, zoom, active_rotation);
                        }
                    }
                    GuestCommand::SetSize(sw, sh) => {
                        // A late option can arrive while HAL is opening. Restart before
                        // committing the header so it cannot merely change bookkeeping.
                        if !header_sent && (sw, sh) != (req_w, req_h) {
                            if !can_start_video(session, requested_role, role, (sw, sh), requested_fps.video()) {
                                loge!(
                                    "ikernel: camera: late size {}x{} not supported for role {} @{:?}",
                                    sw,
                                    sh,
                                    role,
                                    requested_fps
                                );
                                peer_closed = true;
                                break;
                            }
                            requested_size = Some((sw, sh));
                            (req_w, req_h) = (sw, sh);
                            candidate_frame = None;
                            started_raw = tx.raw_still
                                && stream_still_request(role, &session.cameras, requested_fps.video()).is_some();
                            if let Err(e) = restart_before_header(
                                &session.camera,
                                &notify,
                                role,
                                is_s26,
                                tx.raw_still,
                                (req_w, req_h),
                                requested_fps,
                                &session.cameras,
                                &mut active_controls,
                                active_rotation,
                                timeouts.start_ack_ms,
                                &mut stream_start,
                            ) {
                                loge!("ikernel: camera: size restart failed (errno {}); recycling helper", e);
                                recycle_helper = true;
                                peer_closed = true;
                                break;
                            }
                        }
                    }
                    GuestCommand::SetFps(fps) => {
                        // Include whether the request is explicit: even an explicit 30 fps
                        // must replace the legacy variable-range/default selection.
                        if !header_sent && requested_fps != RateRequest::Legacy(fps) {
                            if native_zoom {
                                // Profiled capture modes are set atomically, never patched piecemeal.
                                peer_closed = true;
                                break;
                            }
                            requested_fps = RateRequest::Legacy(fps);
                            candidate_frame = None;
                            started_raw = tx.raw_still
                                && stream_still_request(role, &session.cameras, requested_fps.video()).is_some();
                            if let Err(e) = restart_before_header(
                                &session.camera,
                                &notify,
                                role,
                                is_s26,
                                tx.raw_still,
                                (req_w, req_h),
                                requested_fps,
                                &session.cameras,
                                &mut active_controls,
                                active_rotation,
                                timeouts.start_ack_ms,
                                &mut stream_start,
                            ) {
                                loge!("ikernel: camera: FPS restart failed (errno {}); recycling helper", e);
                                recycle_helper = true;
                                peer_closed = true;
                                break;
                            }
                        }
                    }
                    GuestCommand::Torch(lvl) => {
                        requested_torch = Some(lvl);
                        let _ = session.camera.set_torch(role, lvl);
                    }
                    GuestCommand::SelectRole(wanted_role) => {
                        tx.refused_physical = None; // This selector supersedes undelivered feedback.
                        if wanted_role == requested_role {
                            rejected_selector = false;
                            continue;
                        }
                        if let Some((new_role, new_w, new_h, new_orient)) = select_stream_camera(
                            wanted_role,
                            &session.cameras,
                            native_zoom || requested_fps.video().is_some(),
                        ) {
                            let target =
                                if header_sent { (req_w, req_h) } else { requested_size.unwrap_or((new_w, new_h)) };
                            if !can_start_video(session, wanted_role, new_role, target, requested_fps.video())
                                || (requested_fps.video().is_some()
                                    && header_sent
                                    && rotated_dimensions(target.0, target.1, sensor_to_guest_rotation(new_orient))
                                        != header_prev_dims)
                            {
                                logi!(
                                    "ikernel: camera: keeping role {}: role {} cannot supply current video mode",
                                    role,
                                    wanted_role
                                );
                                rejected_selector = true;
                                tx.refused_physical = Some(wanted_role);
                                tx.last_feedback = None;
                                continue;
                            }
                            rejected_selector = false;
                            if header_sent {
                                tx.shared_route_changed();
                            }
                            if requested_fps.video().is_some()
                                && new_role != role
                                && header_sent
                                && stream_start.started
                                && header_deadline.is_none()
                                && previous_video.is_none()
                            {
                                previous_video = Some(PreviousVideoRoute {
                                    requested_role,
                                    role,
                                    rotation: active_rotation,
                                    zoom_factor,
                                    controls: active_controls,
                                });
                            }
                            if wanted_role != requested_role {
                                pending_video_zoom = None;
                            }
                            requested_role = wanted_role;
                            let same_lens = new_role == role;
                            if new_role != role {
                                let new_rot = sensor_to_guest_rotation(new_orient);
                                let (target_w, target_h) = target;
                                // The wire header stays fixed for this connection. The sensor selection does
                                // not. Capping a 4080x3060 lens at the previous lens's 4000x3000 can make
                                // Camera3 choose a preview-sized source, then enlarge it to the wire dimensions.
                                let target_still =
                                    stream_still_request(new_role, &session.cameras, requested_fps.video());
                                let (preview_w, preview_h, preview_fps) =
                                    requested_fps.preview(is_s26, tx.raw_still, new_role, target);
                                logi!(
                                    "ikernel: camera: switching active role {} -> {} ({}x{}@{} still={:?})",
                                    role,
                                    new_role,
                                    preview_w,
                                    preview_h,
                                    preview_fps,
                                    target_still
                                );
                                role = new_role;
                                req_w = target_w;
                                req_h = target_h;
                                active_rotation = new_rot;
                                active_controls.zoom_ratio = None;
                                header_deadline = None;
                                candidate_frame = None;
                                invalid_first_frame = false;
                                stream_start.clear_frames(&notify);
                                if !header_sent {
                                    stream_start.header_mode = Some((preview_w, preview_h, preview_fps));
                                    header_wait = Some(Instant::now());
                                }
                                // The next queued selector waits for this Start acknowledgement.
                                stream_start.arm(timeouts.start_ack_ms);
                                started_raw = tx.raw_still && target_still.is_some();
                                if let Err(e) = requested_fps.start(
                                    &session.camera,
                                    role,
                                    preview_w,
                                    preview_h,
                                    preview_fps,
                                    target_still,
                                    tx.raw_still,
                                ) {
                                    loge!(
                                        "ikernel: camera: switch to role {} failed (errno {}); recycling helper",
                                        role,
                                        e
                                    );
                                    recycle_helper = true;
                                    peer_closed = true;
                                    break;
                                }
                                // Start stops the old lens and resets its controls before opening the new one.
                                replay_controls_for_role(&session.camera, &active_controls, active_rotation);
                            }
                            zoom_factor = stream_zoom_scale(native_zoom, requested_role, role, &session.cameras);
                            if same_lens || zoom_factor != 1.0 {
                                let zoom = routed_control(CameraControl::ZoomRatio(1.0), zoom_factor);
                                forward_control(&session.camera, &mut active_controls, zoom, active_rotation);
                            }
                        } else if native_zoom || requested_fps.video().is_some() {
                            logi!("ikernel: camera: keeping role {}: no physical role {}", role, wanted_role);
                            tx.refused_physical = Some(wanted_role);
                            rejected_selector = true;
                            tx.last_feedback = None;
                        }
                    }
                }
            }
            if peer_closed {
                break;
            }
            // Drain the native animation commands first: the newest target gets
            // the idle Photo frame's credit, never each intermediate update.
            if tx.logical_photo
                && tx.applied_zoom
                && still_deadline.is_none()
                && notify.state().error == 0
                && !session.camera.is_gone()
                && photo_zoom.advance(&session.camera, &mut active_controls, logical_target, None).is_err()
            {
                break;
            }
            if (fds[0].revents & libc::POLLOUT) != 0 && tx.is_busy() && tx.flush(peer.as_raw_fd()).is_err() {
                break;
            }
        }
        if fds[3].revents != 0 {
            drain_eventfd(notify.wake_fd.as_raw_fd());
        }
        // Single-flight Start prevents a late ordinary reply poisoning a newer
        // generation. EPIPE and asynchronous device errors still fail closed.
        let StateNotice { seq: state_seq, error: err, remote_error } = notify.take_state();
        // Highres is immutable and never dynamically restarted on this socket.
        // A real current Start refusal or the following stopped-state error
        // proves failed Photo24, but never replays a pending shutter or changes
        // the graph in place. Synthetic failures and unknown teardown fail closed.
        if photo24_fallback
            && remote_error
            && photo24_failure_eligible(err)
            && ((!stream_start.started && state_seq == stream_start.seq)
                || (stream_start.started && state_seq == stream_start.seq + 1))
            && !session.camera.is_running()
            && !session.camera.is_gone()
            && !tx.is_busy()
            && !stopped.load(Ordering::Acquire)
            && !peer_already_closed(peer.as_raw_fd())
        {
            session.camera.listen(None);
            send_photo24_failure(peer.as_raw_fd(), header_sent);
            return;
        }
        if state_seq > stream_start.seq {
            // More States than issued Starts means a duplicate or spontaneous
            // stream-end event. It cannot advance another capture generation.
            loge!(
                "ikernel: camera: unexpected State sequence {} (expected {}); recycling helper",
                state_seq,
                stream_start.seq
            );
            recycle_helper = true;
            break;
        }
        if err != 0 {
            tx.shared_route_changed();
            loge!("ikernel: camera: role {} stream error (errno {}, helper pid {})", role, err, session.camera.pid());
            // Static metadata cannot guarantee that the HAL accepts this particular capture
            // session. Reopen the last working video route once; don't resize a different
            // lens to hide the failure or loop forever on a persistent camera error.
            // NDK may also deliver EBUSY asynchronously. Without an ID that
            // distinguishes it from a Start failure, recycle the helper instead.
            // A candidate is not a promise: HAL can reject it, or deliver pixels
            // without current sensor identity. Retry the requested physical lens
            // once, only if it supports this exact mode, before any ACK or pixels.
            if pending_group != 0 && !header_sent && state_seq == stream_start.seq && !session.camera.is_gone() {
                pending_group = 0;
                if request_private || highres.is_some() || !physical_ok {
                    logi!(
                        "ikernel: camera: logical start failed, no exact physical fallback for role {}",
                        physical_role
                    );
                    recycle_helper = true;
                    break;
                }
                role = physical_role;
                active_rotation = sensor_to_guest_rotation(default_orientation);
                zoom_factor = stream_zoom_scale(native_zoom, requested_role, physical_role, &session.cameras);
                header_wait = None;
                header_deadline = None;
                candidate_frame = None;
                invalid_first_frame = false;
                if restart_before_header(
                    &session.camera,
                    &notify,
                    role,
                    is_s26,
                    raw_still,
                    (req_w, req_h),
                    requested_fps,
                    &session.cameras,
                    &mut active_controls,
                    active_rotation,
                    timeouts.start_ack_ms,
                    &mut stream_start,
                )
                .is_ok()
                {
                    logi!("ikernel: camera: logical route declined; restoring physical role {}", physical_role);
                    continue;
                }
                recycle_helper = true;
                break;
            }
            if matches!(err, libc::EINVAL | libc::ENOTSUP | libc::EPROTO)
                && !session.camera.is_gone()
                && state_seq == stream_start.seq
                && still_deadline.is_none()
            {
                if let (Some(previous), Some(fps)) = (previous_video.take(), requested_fps.video()) {
                    logi!("ikernel: camera: reverting refused video role {} to {}", role, previous.role);
                    tx.refused_physical = Some(requested_role);
                    requested_role = previous.requested_role;
                    role = previous.role;
                    active_rotation = previous.rotation;
                    active_controls = previous.controls;
                    zoom_factor = previous.zoom_factor;
                    rejected_selector = true;
                    pending_video_zoom = None;
                    restoring_video = true;
                    header_deadline = None;
                    invalid_first_frame = false;
                    stream_start.header_mode = None;
                    candidate_frame = None;
                    tx.last_feedback = None;
                    stream_start.clear_frames(&notify);
                    stream_start.arm(timeouts.start_ack_ms);
                    if session.camera.start_fixed_video(role, req_w, req_h, fps).is_err() {
                        recycle_helper = true;
                        break;
                    }
                    replay_controls_for_role(&session.camera, &active_controls, active_rotation);
                    if let Some(zoom) = active_controls.zoom_ratio {
                        let _ = session.camera.set_control(CameraControl::ZoomRatio(zoom));
                    }
                    continue;
                }
            }
            if matches!(err, libc::EPIPE | libc::EBUSY)
                || restoring_video
                || !stream_start.started
                || still_deadline.is_some()
            {
                recycle_helper = true;
            }
            break;
        }
        if !stream_start.started && session.camera.is_running() && state_seq == stream_start.seq {
            stream_start.started = true;
            invalid_first_frame = false;
            let acked = Instant::now();
            header_wait = Some(acked);
            header_deadline = Some(acked + FIRST_FRAME_WAIT);
            let (aw, ah, afps) = session.camera.active_mode();
            if requested_fps.video().is_some_and(|fps| (aw, ah, afps) != (req_w, req_h, fps)) {
                loge!(
                    "ikernel: camera: fixed video role {} requested {}x{}@{:?}, HAL acknowledged {}x{}@{}; refusing fallback",
                    role,
                    req_w,
                    req_h,
                    requested_fps,
                    aw,
                    ah,
                    afps
                );
                if previous_video.is_some() || pending_group != 0 {
                    notify.inject_error(libc::ENOTSUP);
                    signal_eventfd(notify.wake_fd.as_raw_fd());
                    continue;
                }
                break;
            }
            if stream_start.header_mode.is_some() {
                stream_start.header_mode = Some((aw, ah, afps));
            }
            stream_start.still = session.camera.still_mode();
            if pending_group != 0
                && photo_geometry.is_some_and(|(preview, still)| {
                    !session.camera.logical_photo_running() || (aw, ah) != preview || stream_start.still != Some(still)
                })
            {
                notify.inject_error(libc::ENOTSUP);
                signal_eventfd(notify.wake_fd.as_raw_fd());
                continue;
            }
            logi!(
                "ikernel: camera: role {} started ({}x{}@{}, still={:?}, helper pid {})",
                role,
                aw,
                ah,
                afps,
                stream_start.still,
                session.camera.pid()
            );
            if deferred_stills > 0 {
                cmds.splice(
                    0..0,
                    std::iter::repeat_n(GuestCommand::Still, deferred_stills.min(MAX_PENDING_STILLS as u32) as usize),
                );
                deferred_stills = 0;
            }
            // Late options and lens ramps that arrived while opening must be
            // processed before committing an obsolete header or showing an
            // intermediate lens. The next loop processes them without a wait.
            if pending_group == 0 && !restoring_video && dispatchable_command(&cmds, previous_video.is_some()) {
                continue;
            }
        }
        // Dispatch a persistent tiny departure even when no preview is available
        // (e.g. a full V2 arena). Stop, newer commands and shutter ran first.
        if endpoint_video
            && stream_start.started
            && still_deadline.is_none()
            && video_zoom_hold.is_some_and(|deadline| Instant::now() >= deadline)
        {
            if send_group_zoom(&session.camera, &mut active_controls, logical_target, None).is_err() {
                break;
            }
            video_zoom_hold = None;
        }
        // While a frame is still draining into `peer`, leave `notify.frame_ready` / `notify.still_ready` armed so
        // redundant preview frames coalesce in the ring (latest-frame-wins) and framing stays intact.
        if tx.is_busy() {
            continue;
        }
        if let Some(bytes) = tx.shared_candidate.take() {
            if tx.offer_shared(peer.as_raw_fd(), bytes).is_err() {
                break;
            }
        }
        if highres.is_some()
            && tx.shared.as_ref().is_some_and(|a| a.active())
            && tx.highres_arena.is_none()
            && tx.offer_highres(peer.as_raw_fd()).is_err()
        {
            break;
        }
        // Await confirmed V2/free lease before any image, including a saved
        // snapshot whose source must remain untouched in tx.raw.
        if tx.is_busy() || (header_sent && !tx.highres_ready()) || (highres.is_none() && tx.shared_blocked()) {
            continue;
        }
        if let Some((still, zoom)) = video_snapshot.take() {
            let ts = monotonic_frame_ts(still.timestamp_ns, &mut last_still_ts_ns);
            if tx.send_image(peer.as_raw_fd(), &still, 1, ts, header_still_dims, zoom).is_err() {
                break;
            }
            if tx.is_busy() {
                continue;
            }
        }
        // Deliver any completed dedicated still frame matched by request tag before preview frames.
        // With every slot held, preserve the completed still in its dedicated
        // ring and leave still_ready and its shutter tag armed until an exact RELEASE.
        if stream_start.started
            && header_sent
            && priming_frame.is_none()
            && !tx.still_blocked()
            && notify.still_ready.swap(false, Ordering::AcqRel)
        {
            let tag = stream_start.still_tags.front().copied().unwrap_or(0);
            if let Some(size) = highres {
                let Some(dst) = tx.highres_arena.as_mut().and_then(|a| a.writable(0)) else {
                    break;
                };
                match session.camera.logical_photo_still_with_zoom(tag, &mut still_frame, dst) {
                    Ok(zoom)
                        if valid_highres_zoom(size, zoom, true)
                            && still_frame.status == 0
                            && still_frame.still_tag() == tag
                            && tx.logical_roles & (1u8.checked_shl(still_frame.role).unwrap_or(0)) != 0
                            && still_frame.orientation == 90
                            && (still_frame.width, still_frame.height) == header_still_dims
                            && still_frame.bytes as usize == dst.len()
                            && still_frame.timestamp_ns > last_still_ts_ns =>
                    {
                        if stream_start.still_tags.pop_front() != Some(tag) {
                            break;
                        }
                        last_still_ts_ns = still_frame.timestamp_ns;
                        if tx.send_shared(peer.as_raw_fd(), &still_frame, 0, last_still_ts_ns, true, zoom).is_err() {
                            break;
                        }
                    }
                    Err(ReadError::Again) => (),
                    _ => {
                        recycle_helper = true;
                        break;
                    }
                }
            } else if let Some(zoom) = tx
                .read_still(&session.camera, role, tag, &mut still_frame)
                .ok()
                .filter(|_| still_frame.status == 0 && still_frame.bytes > 0)
            {
                let tag = still_frame.still_tag();
                let matched = if let Some(pos) = stream_start.still_tags.iter().position(|&t| t == tag) {
                    stream_start.still_tags.remove(pos);
                    true
                } else {
                    false
                };
                if matched {
                    let ts_ns = monotonic_frame_ts(still_frame.timestamp_ns, &mut last_still_ts_ns);
                    if tx.send_image(peer.as_raw_fd(), &still_frame, 1, ts_ns, header_still_dims, zoom).is_err() {
                        break;
                    }
                }
            }
            if tx.is_busy() {
                continue;
            }
        }
        let deadline_expired = first_frame_remaining(header_deadline, Instant::now()) == Some(Duration::ZERO);
        // A slot remains pinned until its exact descriptor has been consumed.
        // Do not dequeue and lose a preview just because the peer is busy.
        if header_sent && tx.shared_blocked() {
            // Strict NV12 snapshots and previews both wait for leases; do
            // not overwrite or fall back to inline when all slots are held.
            continue;
        }
        // Straight-through, tight frames can go from the ring to a leased slot
        // in one copy. For padded/rotated/resized sources use the same pixel
        // transform as V1, writing its result straight into the wire-sized slot.
        if header_sent
            && stream_start.started
            && header_deadline.is_none()
            && stream_start.header_mode.is_none()
            && candidate_frame.is_none()
            && priming_frame.is_none()
            && previous_video.is_none()
            && !restoring_video
            && fallback_still_pending == 0
            && tx.shared_direct
            && tx.shared.as_ref().is_some_and(|arena| arena.active())
        {
            let Some(slot) = tx.shared.as_ref().and_then(|arena| arena.free()) else {
                // Leave frame_ready armed until an exact lease release wakes the poll.
                continue;
            };
            if !notify.frame_ready.swap(false, Ordering::AcqRel) {
                continue;
            }
            let read_begin = request_private.then(Instant::now);
            let arena = tx.shared.as_mut().expect("active camera arena");
            let Some(len) = shared_nv12::slot_bytes(header_prev_dims) else { break };
            let Some(dst) = arena.writable(slot).and_then(|buf| buf.get_mut(..len)) else { break };
            let result = session.camera.frame_for_role_with_zoom(role, &mut frame, dst);
            if let Some(begin) = read_begin {
                private_transport.ring_read.note(begin.elapsed());
            }
            // A successful packed read can drain its retained backlog without a second
            // eventfd write. A racing/torn read waits for the producer's next note,
            // not a self-waking read loop. Layout change still wakes the slower path.
            if requested_fps.video().is_some() && result.is_ok() && session.camera.has_pending_video() {
                notify.frame_ready.store(true, Ordering::Release);
                if request_private && direct_shared_layout(&frame, header_prev_dims) {
                    private_transport.local_rearms += 1;
                } else {
                    signal_eventfd(notify.wake_fd.as_raw_fd());
                }
            }
            let zoom = match result {
                Err(ReadError::Again) => continue,
                Err(ReadError::TooBig) => {
                    // TooBig does not consume the ring frame. Retry into correctly
                    // sized scratch before packing; keep existing leases intact.
                    tx.shared_route_changed();
                    notify.frame_ready.store(true, Ordering::Release);
                    signal_eventfd(notify.wake_fd.as_raw_fd());
                    continue;
                }
                Err(ReadError::Corrupt) => break,
                Ok(_) if frame.status != 0 || frame.bytes == 0 || frame.format != onecamera::proto::OC_FMT_NV12 => {
                    continue;
                }
                Ok(zoom) => zoom,
            };
            if requested_fps
                .video()
                .is_some_and(|fps| !fixed_frame_matches(&frame, role, (req_w, req_h), fps, Some(header_prev_dims)))
            {
                loge!("ikernel: camera: invalid fixed video frame in shared NV12 V2");
                break;
            }
            let ts = monotonic_frame_ts(frame.timestamp_ns, &mut last_preview_ts_ns);
            if direct_shared_layout(&frame, header_prev_dims) {
                if tx.logical_photo && tx.check_logical_photo(&frame, header_prev_dims, false).is_err() {
                    break;
                }
                if tx.send_shared(peer.as_raw_fd(), &frame, slot, ts, false, zoom).is_err() {
                    break;
                }
            } else {
                // Layout changed after a previous direct frame. The unleased
                // slot holds input, so stage this one frame before transforming;
                // subsequent transformed frames are read straight into scratch.
                let bytes = frame.bytes as usize;
                if let Some(src) = tx.shared.as_mut().and_then(|arena| arena.writable(slot)) {
                    if bytes > src.len() {
                        break;
                    }
                    if tx.raw.len() < bytes {
                        tx.raw.resize(bytes, 0);
                    }
                    tx.raw[..bytes].copy_from_slice(&src[..bytes]);
                } else {
                    break;
                }
                tx.shared_route_changed();
                if tx.send_image(peer.as_raw_fd(), &frame, 0, ts, header_prev_dims, zoom).is_err() {
                    break;
                }
            }
            if still_deadline.is_none()
                && frame_zoom_advance_failed(
                    &session.camera,
                    &mut active_controls,
                    &mut photo_zoom,
                    tx.logical_photo,
                    tx.applied_zoom,
                    video_zoom_hold.is_some(),
                    logical_target,
                    frame.fps,
                )
            {
                break;
            }
            continue;
        }
        let zoom;
        if let Some(first) = priming_frame.take() {
            (frame, zoom) = first;
            // Earlier ring notifications may have been drained while awaiting
            // READY. Recheck queued frames/stills after publishing this one.
            signal_eventfd(notify.wake_fd.as_raw_fd());
        } else if notify.frame_ready.swap(false, Ordering::AcqRel) {
            if !stream_start.started {
                // Wait for Kind::State so negotiated still dimensions are known before emitting the header.
                notify.frame_ready.store(true, Ordering::Release);
                continue;
            }
            let read_zoom = tx
                .read_preview(&session.camera, role, &mut frame)
                .ok()
                .filter(|_| frame.status == 0 && frame.bytes > 0 && frame.format == onecamera::proto::OC_FMT_NV12);
            match first_frame_choice(read_zoom.is_some(), candidate_frame.is_some(), deadline_expired) {
                // A fresh frame wins: never replay a saved candidate afterwards.
                FirstFrameChoice::Fresh => {
                    zoom = read_zoom.unwrap();
                    candidate_frame = None;
                    if requested_fps.video().is_some() && session.camera.has_pending_video() {
                        notify.frame_ready.store(true, Ordering::Release);
                        signal_eventfd(notify.wake_fd.as_raw_fd());
                    }
                }
                FirstFrameChoice::Candidate => {
                    (frame, zoom) = candidate_frame.take().expect("saved candidate").restore(&mut tx.raw);
                }
                FirstFrameChoice::Recycle => {
                    invalid_first_frame = true;
                    continue;
                }
                FirstFrameChoice::Wait => continue,
            }
        } else if deadline_expired {
            match candidate_frame.take() {
                Some(candidate) => (frame, zoom) = candidate.restore(&mut tx.raw),
                None => continue,
            }
        } else {
            continue;
        }
        if let Some(fps) = requested_fps.video() {
            if !fixed_frame_matches(&frame, role, (req_w, req_h), fps, header_sent.then_some(header_prev_dims)) {
                // Ignore stale frames while waiting for the first valid frame. Never
                // use the legacy timeout fallback for fixed video. If the HAL
                // renegotiates an already published shape, fail closed.
                if header_deadline.is_none() || deadline_expired {
                    loge!(
                        "ikernel: camera: wrong fixed video frame for role {}: {}x{}@{}",
                        role,
                        frame.width,
                        frame.height,
                        frame.fps
                    );
                    if previous_video.is_some() || pending_group != 0 {
                        notify.inject_error(libc::EPROTO);
                        signal_eventfd(notify.wake_fd.as_raw_fd());
                        continue;
                    }
                    recycle_helper |= restoring_video;
                    break;
                }
                // Wait through old ring samples belonging to a superseded start.
                // If a deadline is due, the final invalid read triggers the normal
                // rollback/recycle path instead of extending the timeout.
                invalid_first_frame = deadline_expired;
                continue;
            }
        }
        // The replacement now supplied actual pixels satisfying the old connection header.
        if previous_video.take().is_some() {
            if let Some(z) = pending_video_zoom.take() {
                forward_control(
                    &session.camera,
                    &mut active_controls,
                    routed_control(CameraControl::ZoomRatio(z), zoom_factor),
                    active_rotation,
                );
            }
        }
        let first_ack_at = header_wait;
        if let Some(expected) = stream_start.header_mode {
            let waited = header_wait.map_or(Duration::ZERO, |t| t.elapsed());
            if !header_mode_ready(Some(expected), (frame.width, frame.height, frame.fps), waited) {
                candidate_frame = Some(HeaderCandidate::save(&tx.raw, frame, zoom));
                continue;
            }
            stream_start.header_mode = None;
        }
        if pending_group != 0
            && (frame.logical_active_role().is_none_or(|r| (pending_group & (1 << r)) == 0)
                || photo_geometry.is_some_and(|(preview, _)| {
                    frame.role != OC_ROLE_WIDE
                        || frame.format != onecamera::proto::OC_FMT_NV12
                        || (frame.width, frame.height) != preview
                })
                || highres.is_some_and(|size| {
                    !valid_highres_zoom(size, zoom, true) || zoom != start_milli || frame.orientation != 90
                }))
        {
            // The provider may deliver initial buffers before physical-result
            // metadata. Do not reset the original deadline or publish unknown as Wide.
            if deadline_expired {
                notify.inject_error(libc::EPROTO);
                signal_eventfd(notify.wake_fd.as_raw_fd());
            }
            invalid_first_frame = true;
            continue;
        }
        // A real usable frame, matching the current role and contract, is the
        // commit point for every Start. This includes restoring a previous lens.
        if header_deadline.is_some() {
            if let Some(acked) = first_ack_at {
                let issued = stream_start
                    .deadline
                    .checked_sub(Duration::from_millis(timeouts.start_ack_ms.max(1) as u64))
                    .unwrap_or(acked);
                logi!(
                    "ikernel: camera: role {} first usable frame {}x{}@{} start-to-frame={}ms ack-to-frame={}ms restoring={}",
                    role,
                    frame.width,
                    frame.height,
                    frame.fps,
                    issued.elapsed().as_millis(),
                    acked.elapsed().as_millis(),
                    restoring_video
                );
            }
        }
        header_wait = None;
        header_deadline = None;
        invalid_first_frame = false;
        restoring_video = false;
        if !header_sent {
            active_rotation = sensor_to_guest_rotation(frame.orientation);
            let (out_w, out_h) = if is_s26 && role == OC_ROLE_TELE5 && !started_raw && requested_fps.video().is_none() {
                rotated_dimensions(req_w, req_h, active_rotation)
            } else {
                rotated_dimensions(frame.width, frame.height, active_rotation)
            };
            tx.logical_photo = pending_group != 0 && photo_geometry.is_some();
            let (still_out_w, still_out_h) =
                if !tx.logical_photo && is_s26 && !tx.raw_still && stream_start.still.is_some() {
                    rotated_dimensions(S26_STILL_WIDTH, S26_STILL_HEIGHT, active_rotation)
                } else {
                    stream_start.still.map_or((out_w, out_h), |(sw, sh)| rotated_dimensions(sw, sh, active_rotation))
                };
            header_prev_dims = (out_w, out_h);
            header_still_dims = (still_out_w, still_out_h);
            let mut dims = [0u8; 16];
            dims[0..4].copy_from_slice(&out_w.to_le_bytes());
            dims[4..8].copy_from_slice(&out_h.to_le_bytes());
            dims[8..12].copy_from_slice(&still_out_w.to_le_bytes());
            dims[12..16].copy_from_slice(&still_out_h.to_le_bytes());
            // Send dimensions and first frame together, even if the first write is short.
            tx.prefix.extend_from_slice(&dims);
            if pending_group != 0 {
                // Ordered after dimensions, before metadata and pixels of the proven
                // frame. The ACK is scoped to this fd and its immutable video tuple.
                tx.logical_roles = pending_group;
                // A Marker14 guest talking to an older helper keeps the original
                // controls/feedback protocol. Never announce evidence it cannot provide.
                tx.applied_zoom = applied_zoom && session.camera.has_applied_zoom_support();
                active_controls.apply(CameraControl::ZoomRatio(start_milli as f32 / 1000.0));
                tx.prefix.extend_from_slice(&[
                    if tx.logical_photo {
                        TAG_PHOTO_GROUP
                    } else if request_private {
                        TAG_PRIVATE_GROUP
                    } else {
                        TAG_LOGICAL_GROUP
                    },
                    pending_group,
                    frame.logical_active_role().unwrap() as u8,
                ]);
                pending_group = 0;
                logi!(
                    "ikernel: camera: logical group committed private={} {}x{}@{} first actual role {:?}{} applied_zoom={}",
                    request_private,
                    frame.width,
                    frame.height,
                    frame.fps,
                    frame.logical_active_role(),
                    if tx.logical_photo { " photo=1" } else { "" },
                    tx.applied_zoom
                );
            }
            header_sent = true;
            header_deadline = None;
            candidate_frame = None;
            if tx.shared_required {
                let (Some(preview), Some(still)) = (
                    shared_nv12::slot_bytes(header_prev_dims),
                    if highres.is_some() {
                        shared_nv12::highres_bytes(header_still_dims)
                    } else {
                        shared_nv12::slot_bytes(header_still_dims)
                    },
                ) else {
                    loge!("ikernel: camera: strict shared NV12 geometry unsupported");
                    break;
                };
                tx.shared_candidate = Some(if highres.is_some() { preview } else { preview.max(still) });
                tx.shared_direct = direct_shared_layout(&frame, header_prev_dims);
            }
            if request_private {
                // Finish dimensions + distinct group ACK first. The next separate ancillary send
                // must begin at the arena offer tag; never make a V1 first-frame exception.
                if tx.shared_candidate.is_none() || tx.flush(peer.as_raw_fd()).is_err() {
                    break;
                }
                signal_eventfd(notify.wake_fd.as_raw_fd());
                continue;
            }
            logi!(
                "ikernel: camera: role {} streaming {}x{} NV12 (sensor {}°, rotate {}° -> preview {}x{}, still {}x{})",
                role,
                frame.width,
                frame.height,
                frame.orientation,
                active_rotation,
                out_w,
                out_h,
                still_out_w,
                still_out_h
            );
            if tx.shared_required && tx.shared_candidate.is_some() {
                // Like PRIVATE, send the dimensions/ACK separately before
                // SCM_RIGHTS; retain this preview until confirmed V2.
                priming_frame = Some((frame, zoom));
                if tx.flush(peer.as_raw_fd()).is_err() {
                    break;
                }
                signal_eventfd(notify.wake_fd.as_raw_fd());
                continue;
            }
        }
        let tag = if fallback_still_pending > 0 {
            fallback_still_pending -= 1;
            if requested_fps.video().is_some() {
                video_snapshot = Some((frame, zoom));
                signal_eventfd(notify.wake_fd.as_raw_fd());
                0u8
            } else {
                1u8
            }
        } else {
            0u8
        };
        let ts_ns = monotonic_frame_ts(
            frame.timestamp_ns,
            if tag == 1 { &mut last_still_ts_ns } else { &mut last_preview_ts_ns },
        );
        let target_dims = if tag == 1 { header_still_dims } else { header_prev_dims };
        let result = tx.send_image(peer.as_raw_fd(), &frame, tag, ts_ns, target_dims, zoom);
        if result.is_err() {
            break;
        }
        if tag == 0
            && still_deadline.is_none()
            && frame_zoom_advance_failed(
                &session.camera,
                &mut active_controls,
                &mut photo_zoom,
                tx.logical_photo,
                tx.applied_zoom,
                video_zoom_hold.is_some(),
                logical_target,
                frame.fps,
            )
        {
            break;
        }
    }

    if request_private {
        private_transport.observe_full(false, Instant::now());
        private_transport.report(&notify, tx.shared.as_ref());
    }
    if let Some(arena) = &tx.shared {
        logi!("ikernel: camera: final shared NV12 sent={} released={}", arena.sent, arena.lease_hold.summary()[0]);
    }
    if requested_fps.video().is_some() {
        logi!(
            "ikernel: camera: final fixed start role {}: {} overwritten unread helper-ring frame(s); not sensor or encoder drops",
            role,
            session.camera.fixed_video_overruns()
        );
    }
    // Stop Android camera capture and wait for helper's stop acknowledgement before reusing or closing so
    // HAL/NDK releases the device cleanly before a Back <-> Front switch or return to One UI. If the helper
    // is wedged (timed out on start or stop) or gone, kill and reap it immediately so HAL sessions never leak.
    if recycle_helper || session.camera.is_gone() {
        close_helper(helper, source);
        return;
    }
    let before_stop = notify.state().seq;
    // Account for any in-flight Kind::Start reply (initial or dynamic SelectRole switch) so a delayed Start ack
    // is never mistaken for Stop and never leaks into the next connection.
    let target_seq = before_stop.max(stream_start.seq) + 1;
    let stop_ok = session.camera.stop().is_ok()
        && wait_stop_ack(&session.camera, &notify, stop, stopped, target_seq, timeouts.stop_ack_ms);
    let pid = session.camera.pid();
    session.camera.listen(None);
    if !stop_ok {
        loge!("ikernel: camera: helper pid {} did not acknowledge stop cleanly; killing and reaping", pid);
        close_helper(helper, source);
    }
}

#[cfg(test)]
mod tests {
    include!("camera_link/logical_integration.rs");
    use super::*;
    use onecamera::proto::OC_ROLE_ULTRAWIDE;
    use std::os::fd::AsFd;
    use xh_core::fd::{poll_one, recv_with_fds};

    #[test]
    fn pack_nv12_strips_row_padding() {
        // 4x2 NV12 with stride 6 (Y: 2 rows of 6, UV: 1 row of 6).
        let mut src = vec![0u8; 6 * 2 + 6];
        src[0..4].copy_from_slice(&[1, 2, 3, 4]);
        src[6..10].copy_from_slice(&[5, 6, 7, 8]);
        src[12..16].copy_from_slice(&[9, 10, 11, 12]);
        let mut out = Vec::new();
        assert!(pack_nv12_packet(1, 0x1122_3344_5566_7788, 4, 2, 6, &src, &mut out));
        assert_eq!(out.len(), HEADER_LEN + 4 * 2 + 4);
        assert_eq!(out[0], 1);
        assert_eq!(u64::from_le_bytes(out[1..9].try_into().unwrap()), 0x1122_3344_5566_7788);
        assert_eq!(&out[9..], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    }

    #[test]
    fn sensor_rotation_matches_android_mounts() {
        assert_eq!(sensor_to_guest_rotation(90), 0); // standard rear -> zero-copy
        assert_eq!(sensor_to_guest_rotation(270), 180); // standard front -> 180 deg
        assert_eq!(sensor_to_guest_rotation(180), 90);
        assert_eq!(sensor_to_guest_rotation(0), 270);
        assert_eq!(rotated_dimensions(1280, 720, 0), (1280, 720));
        assert_eq!(rotated_dimensions(1280, 720, 180), (1280, 720));
        assert_eq!(rotated_dimensions(1280, 720, 90), (720, 1280));
        assert_eq!(rotated_dimensions(1280, 720, 270), (720, 1280));
    }

    #[test]
    fn pack_nv12_uhd_rotation_fits_wire_and_buffer_sizes() {
        let (w, h) = (3840u32, 2160u32);
        let src = vec![0u8; (w * h * 3 / 2) as usize];
        let mut out = Vec::new();
        assert!(pack_nv12_rotated(0, 1, (w, h), w, 90, &src, &mut out));
        assert_eq!(rotated_dimensions(w, h, 90), (2160, 3840));
        assert_eq!(out.len(), HEADER_LEN + src.len());
    }

    #[test]
    fn pack_nv12_rotated_180_preserves_uv_pairs() {
        // 4x2 NV12: Y rows [1,2,3,4], [5,6,7,8]; UV row [(10,20), (30,40)].
        let src = [1u8, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30, 40];
        let mut out = Vec::new();
        assert!(pack_nv12_rotated(0, 99, (4, 2), 4, 180, &src, &mut out));
        assert_eq!(out[0], 0);
        assert_eq!(u64::from_le_bytes(out[1..9].try_into().unwrap()), 99);
        // Y reversed: [8,7,6,5], [4,3,2,1]; UV pairs reversed without swapping U/V: [(30,40), (10,20)].
        assert_eq!(&out[9..], &[8, 7, 6, 5, 4, 3, 2, 1, 30, 40, 10, 20]);
    }

    #[test]
    fn pack_nv12_rotated_90_and_270_swap_dims_and_preserve_uv_pairs() {
        // 4x2 NV12 -> rotated 90 or 270 gives 2x4 NV12 (UV is 1 pair x 2 rows = 4 bytes).
        let src = [1u8, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30, 40];
        let mut out90 = Vec::new();
        assert!(pack_nv12_rotated(1, 7, (4, 2), 4, 90, &src, &mut out90));
        // 90 deg CW: dst(dx, dy) = src(dy, 1 - dx)
        // dy=0: [5, 1], dy=1: [6, 2], dy=2: [7, 3], dy=3: [8, 4]
        // UV: dcy=0 -> (10,20), dcy=1 -> (30,40)
        assert_eq!(&out90[9..], &[5, 1, 6, 2, 7, 3, 8, 4, 10, 20, 30, 40]);

        let mut out270 = Vec::new();
        assert!(pack_nv12_rotated(1, 7, (4, 2), 4, 270, &src, &mut out270));
        // 270 deg CW: dst(dx, dy) = src(3 - dy, dx)
        // dy=0: [4, 8], dy=1: [3, 7], dy=2: [2, 6], dy=3: [1, 5]
        // UV: dcy=0 -> (30,40), dcy=1 -> (10,20)
        assert_eq!(&out270[9..], &[4, 8, 3, 7, 2, 6, 1, 5, 30, 40, 10, 20]);
    }

    #[test]
    fn pack_nv12_parallel_strip_path_matches_expected_for_large_frame() {
        // 64x64 exercises the multi-threaded strip path (>= 32 rows) for both Y (64 rows) and UV (32 rows).
        let (w, h) = (64usize, 64usize);
        let mut src = vec![0u8; w * h * 3 / 2];
        for y in 0..h {
            for x in 0..w {
                src[y * w + x] = ((x + y * 3) & 0xff) as u8;
            }
        }
        for r in 0..h / 2 {
            for p in 0..w / 2 {
                let off = w * h + r * w + p * 2;
                src[off] = (r * 2 + p) as u8; // U
                src[off + 1] = (200u8).wrapping_sub((r + p) as u8); // V
            }
        }
        let mut out = Vec::new();
        assert!(pack_nv12_rotated(0, 1234, (w as u32, h as u32), w as u32, 180, &src, &mut out));
        assert_eq!(out.len(), HEADER_LEN + src.len());
        // Check corners of Y and UV after 180 deg rotation.
        assert_eq!(out[HEADER_LEN], src[(h - 1) * w + (w - 1)]);
        assert_eq!(out[HEADER_LEN + w * h - 1], src[0]);
        let uv_dst = &out[HEADER_LEN + w * h..];
        let last_uv = w * h + (h / 2 - 1) * w + (w / 2 - 1) * 2;
        assert_eq!(&uv_dst[0..2], &src[last_uv..last_uv + 2]);
        assert_eq!(&uv_dst[w * (h / 2) - 2..w * (h / 2)], &src[w * h..w * h + 2]);
    }

    #[test]
    fn select_camera_falls_back_by_facing_and_handles_zero_max_size() {
        let uw_only = [OcCamera {
            role: OC_ROLE_ULTRAWIDE,
            facing: OC_FACING_BACK as u32,
            orientation: 90,
            max_width: 1920,
            max_height: 1080,
            ..Default::default()
        }];
        assert_eq!(select_camera(MODE_BACK, &uw_only), Some((OC_ROLE_ULTRAWIDE, 1920, 1080, 90)));

        let front_zero =
            [OcCamera { role: OC_ROLE_FRONT, facing: OC_FACING_FRONT as u32, orientation: 270, ..Default::default() }];
        assert_eq!(select_camera(MODE_FRONT, &front_zero), Some((OC_ROLE_FRONT, 1920, 1080, 270)));

        assert_eq!(select_camera(99, &uw_only), None);
    }

    #[test]
    fn raw_startup_handles_guest_options_and_stop() {
        use std::io::Write;
        let (host, mut guest) = std::os::unix::net::UnixStream::pair().unwrap();
        let stop = new_eventfd().unwrap();
        let mut parser = ControlStreamParser::default();
        let mut commands = Vec::new();
        guest.write_all(&[CMD_RAW_STILL, CMD_FEEDBACK, OP_SELECT_ROLE, 1, 3, CMD_STILL]).unwrap();
        assert!(parser.initial_batch(host.as_raw_fd(), stop.as_raw_fd(), Instant::now(), &mut commands));
        assert_eq!(
            commands,
            [GuestCommand::RawStill, GuestCommand::Feedback, GuestCommand::SelectRole(3), GuestCommand::Still]
        );
        signal_eventfd(stop.as_raw_fd());
        assert!(!parser.initial_batch(host.as_raw_fd(), stop.as_raw_fd(), Instant::now(), &mut commands));
        commands.clear();
        parser.feed(&[OP_RAW_RENDERED, 1], &mut commands).unwrap();
        parser.feed(&[1, OP_RAW_RENDERED, 1, 0, OP_RAW_RENDERED, 1, 2], &mut commands).unwrap();
        assert_eq!(
            commands,
            [GuestCommand::RawRendered(1), GuestCommand::RawRendered(0), GuestCommand::RawRendered(2)]
        );
        parser.feed(&[OP_RAW_RENDERED, 1, 3, OP_RAW_RENDERED, 1, 4], &mut commands).unwrap();
        assert_eq!(&commands[3..], &[GuestCommand::RawRendered(3), GuestCommand::RawRendered(4)]);
        assert!(parser.feed(&[OP_RAW_RENDERED, 1, 5], &mut commands).is_err());
    }

    #[test]
    fn raw_camera_default_is_scoped_and_explicit_setting_wins() {
        use std::ffi::OsStr;
        assert_eq!(camera_raw_override(Some(OsStr::new("1"))), Some(true));
        assert_eq!(camera_raw_override(Some(OsStr::new("0"))), Some(false));
        for setting in [None, Some(OsStr::new("")), Some(OsStr::new("auto")), Some(OsStr::new("typo"))] {
            let value = camera_raw_override(setting);
            assert_eq!(value, None, "invalid or unset must inherit the model's default");
            assert!(!value.unwrap_or(!yuv_still_model("SM-S948B")));
            assert!(!value.unwrap_or(!yuv_still_model("SM-S921B")));
            assert!(value.unwrap_or(!yuv_still_model("SM-S928B")));
            let mut hung = false;
            assert!(note_raw_hang(true, value == Some(true), &mut hung));
        }
        assert!(yuv_still_model("SM-S948B") && yuv_still_model("SM-F946B") && yuv_still_model("SM-S921B"));
        assert!(!yuv_still_model("SM-S928B") && !yuv_still_model(""));
        let mut hung = false;
        assert!(!yuv_still_model("SM-S911U1"));
        assert!(!note_raw_hang(true, true, &mut hung), "forced RAW must stay enabled");
        assert!(!note_raw_hang(false, false, &mut hung));
        assert!(!hung, "a hang without RAW says nothing about RAW");
        assert!(note_raw_hang(true, false, &mut hung));
        assert!(!note_raw_hang(true, false, &mut hung));
        assert!(hung);
    }

    #[test]
    fn s26_tele5_keeps_legacy_60_fps_when_no_rate_was_requested() {
        assert_eq!(camera_preview_fps(true, false, OC_ROLE_TELE5), 60);
        assert_eq!(camera_preview_fps(true, false, OC_ROLE_WIDE), DEFAULT_FPS);
        assert_eq!(camera_preview_fps(true, true, OC_ROLE_TELE5), DEFAULT_FPS);
        assert_eq!(camera_preview_fps(false, false, OC_ROLE_TELE5), DEFAULT_FPS);
    }

    #[test]
    fn s26_stills_request_the_largest_advertised_size_for_every_lens() {
        let cam = |role, facing| OcCamera { role, facing: facing as u32, ..Default::default() };
        let cameras = [
            cam(OC_ROLE_WIDE, OC_FACING_BACK),
            cam(OC_ROLE_FRONT, OC_FACING_FRONT),
            cam(OC_ROLE_ULTRAWIDE, OC_FACING_BACK),
            cam(OC_ROLE_TELE3, OC_FACING_BACK),
            cam(OC_ROLE_TELE5, OC_FACING_BACK),
        ];
        for role in [OC_ROLE_WIDE, OC_ROLE_FRONT, OC_ROLE_ULTRAWIDE, OC_ROLE_TELE3, OC_ROLE_TELE5] {
            assert_eq!(stream_still_request(role, &cameras, None), Some((CAM_STILL_MAX_WIDTH, CAM_STILL_MAX_HEIGHT)));
            assert_eq!(select_still_size_for_role(role, &cameras), Some((CAM_STILL_MAX_WIDTH, CAM_STILL_MAX_HEIGHT)));
        }
        assert_eq!(stream_still_request(OC_ROLE_WIDE, &cameras, Some(30)), None);
        assert_eq!(stream_still_request(OC_ROLE_WIDE, &[], None), None);
    }

    #[test]
    fn still_resize_scales_four_by_three_without_cropping() {
        let mut src = vec![0u8; 8 * 6 * 3 / 2];
        for y in 0..6 {
            for x in 0..8 {
                src[y * 8 + x] = (y * 10 + x) as u8;
            }
        }
        src[8 * 6..].fill(128);
        let mut out = Vec::new();
        assert!(pack_nv12_rotated_resized(1, 7, 8, 6, 8, 0, 16, 12, &src, &mut out));
        assert_eq!(out.len(), HEADER_LEN + 16 * 12 * 3 / 2);
        assert_eq!(out[HEADER_LEN], 0);
        assert_eq!(out[HEADER_LEN + 16 * 12 - 1], 57);
    }

    #[test]
    fn s26_preview_uses_a_four_by_three_hal_preview_without_1920x1440() {
        assert_eq!(camera_preview_request(true, false, true, 1920, 1080), (1920, 1080));
        assert_eq!(camera_preview_request(true, false, false, 1920, 1080), (1440, 1080));
        assert_eq!(camera_preview_request(true, false, false, 1440, 1080), (1440, 1080));
        assert_eq!(camera_preview_request(true, true, false, 1920, 1080), (1920, 1080));
        assert_eq!(camera_preview_request(false, false, false, 1920, 1080), (1920, 1080));
        assert_eq!(camera_preview_fps(true, false, OC_ROLE_TELE5), 60);
        assert_eq!(camera_preview_fps(true, true, OC_ROLE_TELE5), DEFAULT_FPS);
        assert_eq!(camera_preview_fps(true, false, OC_ROLE_WIDE), DEFAULT_FPS);
        assert_eq!(camera_preview_fps(false, false, OC_ROLE_TELE5), DEFAULT_FPS);
    }

    #[test]
    fn resized_preview_crops_without_stretching_and_keeps_chroma_aligned() {
        let mut src = vec![0u8; 8 * 8 * 3 / 2];
        for y in 0..8 {
            src[y * 8..(y + 1) * 8].fill(y as u8);
        }
        for y in 0..4 {
            src[64 + y * 8..64 + (y + 1) * 8].fill(100 + y as u8);
        }
        let mut out = Vec::new();
        assert!(pack_nv12_rotated_resized(0, 1, 8, 8, 8, 0, 8, 4, &src, &mut out));
        assert!(out[HEADER_LEN..HEADER_LEN + 8].iter().all(|&v| v == 2));
        assert!(out[HEADER_LEN + 24..HEADER_LEN + 32].iter().all(|&v| v == 5));
        assert!(out[HEADER_LEN + 32..HEADER_LEN + 40].iter().all(|&v| v == 101));
        assert!(out[HEADER_LEN + 40..].iter().all(|&v| v == 102));

        for y in 0..8 {
            for x in 0..8 {
                src[y * 8 + x] = (y * 8 + x) as u8;
            }
        }
        for (rotation, first, last) in [(0, 16, 47), (90, 58, 5), (180, 47, 16), (270, 5, 58)] {
            assert!(pack_nv12_rotated_resized(0, 1, 8, 8, 8, rotation, 8, 4, &src, &mut out));
            assert_eq!(out[HEADER_LEN], first, "rotation {rotation}");
            assert_eq!(out[HEADER_LEN + 31], last, "rotation {rotation}");
        }
    }

    #[test]
    fn raw_still_requires_opt_in_and_preserves_sensor_order_and_framing() {
        use std::io::Read;
        let (fd, mut peer) = std::os::unix::net::UnixStream::pair().unwrap();
        let mut tx = StreamTx::new();
        tx.feedback = true;
        tx.shared_required = true; // S26U strictly shares NV12, not native RAW16.
        let frame = OcFrame {
            width: 4,
            height: 2,
            stride: 8,
            format: OC_FMT_RAW16,
            orientation: 270,
            bytes: (OC_RAW_HEADER_BYTES + 16) as u32,
            ..Default::default()
        };
        let timestamp = 0x0102_0304_0506_0708u64;
        let send = |tx: &mut StreamTx, frame: &OcFrame, tag| {
            tx.send_frame(fd.as_raw_fd(), frame, tag, timestamp, (4000, 3000), 0)
        };
        assert!(send(&mut tx, &frame, 1).is_err());
        tx.raw_still = true;
        assert!(send(&mut tx, &frame, 0).is_err());
        assert!(send(&mut tx, &OcFrame { stride: 10, ..frame }, 1).is_err());
        assert!(send(&mut tx, &OcFrame { bytes: frame.bytes - 1, ..frame }, 1).is_err());
        assert!(send(&mut tx, &OcFrame { width: u32::MAX, ..frame }, 1).is_err());
        assert!(!tx.is_busy());
        tx.raw[..124].fill(0x64);
        let samples = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        tx.raw[OC_RAW_HEADER_BYTES..frame.bytes as usize].copy_from_slice(&samples);
        send(&mut tx, &frame, 1).unwrap();
        assert_eq!(tx.pending_renders, 1);
        tx.raw_rendered(1);
        tx.raw_rendered(0);
        assert_eq!(tx.pending_renders, 0);
        assert!(tx.packet.is_empty());
        let mut bytes = [0; 17 + OC_RAW_HEADER_BYTES + 16];
        peer.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes[0], 3);
        assert_eq!(bytes[1..9], timestamp.to_le_bytes());
        assert_eq!(bytes[9..13], 4u32.to_le_bytes());
        assert_eq!(bytes[13..17], 2u32.to_le_bytes());
        assert_eq!(bytes[17..17 + 124], [0x64; 124]);
        assert_eq!(bytes[17 + 124..17 + 128], 180u32.to_le_bytes());
        assert_eq!(bytes[17 + 128..], samples);
        // On strict S26U, processed fallback must use the shared arena;
        // on an unchanged device the native inline NV12 still remains valid.
        let yuv = OcFrame { format: onecamera::proto::OC_FMT_NV12, stride: 4, bytes: 12, orientation: 90, ..frame };
        assert!(tx.send_frame(fd.as_raw_fd(), &yuv, 1, 9, (4, 2), 0).is_err());
        assert!(tx.send_frame(fd.as_raw_fd(), &yuv, 0, 9, (4, 2), 0).is_err());
        assert!(!tx.is_busy());
        tx.shared_required = false;
        tx.send_frame(fd.as_raw_fd(), &yuv, 1, 9, (4, 2), 0).unwrap();
        peer.read_exact(&mut bytes[..HEADER_LEN + 12]).unwrap();
        assert_eq!(bytes[0], 1);
        assert_eq!(bytes[1..9], 9u64.to_le_bytes());
    }

    #[test]
    fn preview_feedback_requires_opt_in_and_tracks_lens_changes() {
        use std::io::Read;
        let (fd, mut peer) = std::os::unix::net::UnixStream::pair().unwrap();
        let mut tx = StreamTx::new();
        let mut frame = OcFrame {
            width: 2,
            height: 2,
            stride: 2,
            bytes: 6,
            orientation: 90,
            role: 1,
            reserved: [0, 0xfe70_0f80],
            format: onecamera::proto::OC_FMT_NV12,
            ..Default::default()
        };
        let mut commands = vec![];
        ControlStreamParser::default().feed(&[CMD_FEEDBACK, CMD_STILL], &mut commands).unwrap();
        assert_eq!(commands, [GuestCommand::Feedback, GuestCommand::Still]);
        for (enabled, role, tag, record) in
            [(false, 1, 0, false), (true, 1, 0, true), (true, 1, 0, false), (true, 2, 1, false), (true, 2, 0, true)]
        {
            tx.feedback = enabled;
            frame.role = role;
            tx.send_frame(fd.as_raw_fd(), &frame, tag, 3, (2, 2), 0).unwrap();
            let mut bytes = [0; HEADER_LEN + 6];
            peer.read_exact(&mut bytes).unwrap();
            if record {
                assert_eq!(&bytes[..6], &[2, role as u8, 128, 15, 112, 254]);
                assert_eq!(bytes[6], tag);
                peer.read_exact(&mut bytes[..6]).unwrap();
            } else {
                assert_eq!(bytes[0], tag);
            }
        }
    }

    #[test]
    fn stream_tx_streams_zero_copy_and_drains_partial_writes() {
        use std::io::Read;
        let (tx_fd, mut rx_fd) = std::os::unix::net::UnixStream::pair().unwrap();
        set_send_buffer_size(tx_fd.as_raw_fd(), 64 * 1024);

        let mut tx = StreamTx::new();
        let mut hdr = [0u8; HEADER_LEN];
        hdr[0] = 1;
        hdr[1..HEADER_LEN].copy_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        let payload = [10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
        let mut frame = OcFrame {
            width: 4,
            height: 2,
            stride: 4,
            bytes: 12,
            orientation: 90,
            format: onecamera::proto::OC_FMT_NV12,
            ..Default::default()
        };
        tx.raw[..payload.len()].copy_from_slice(&payload);
        let timestamp = 0x0102_0304_0506_0708;
        tx.send_frame(tx_fd.as_raw_fd(), &frame, 1, timestamp, (4, 2), 0).unwrap();
        assert!(!tx.is_busy(), "small frame must finish without buffering");

        // A full preview is bigger than the default socket buffer. Only the
        // header and cursor are needed to continue from the original storage.
        let big_len = tx.raw.len();
        tx.raw.fill(0x5a);
        frame.width = OC_MAX_WIDTH;
        frame.stride = OC_MAX_WIDTH;
        frame.height = OC_MAX_HEIGHT;
        frame.bytes = big_len as u32;
        tx.send_frame(tx_fd.as_raw_fd(), &frame, 1, timestamp, (OC_MAX_WIDTH, OC_MAX_HEIGHT), 0).unwrap();
        assert!(tx.is_busy());
        assert!(tx.packet.is_empty());
        assert_eq!(tx.prefix.len(), HEADER_LEN);

        let reader = std::thread::spawn(move || {
            let mut first = vec![0u8; HEADER_LEN + payload.len()];
            rx_fd.read_exact(&mut first).unwrap();
            let mut second = vec![0u8; HEADER_LEN + big_len];
            rx_fd.read_exact(&mut second).unwrap();
            (first, second)
        });

        while tx.is_busy() {
            let mut pfd = libc::pollfd { fd: tx_fd.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
            // SAFETY: one writable pollfd referring to the live sender.
            assert!(unsafe { libc::poll(&mut pfd, 1, 2_000) } > 0);
            tx.flush(tx_fd.as_raw_fd()).unwrap();
        }
        drop(tx_fd);
        let (first, second) = reader.join().unwrap();
        assert_eq!(first[0], 1);
        assert_eq!(u64::from_le_bytes(first[1..9].try_into().unwrap()), 0x0102_0304_0506_0708);
        assert_eq!(&first[9..], &payload);
        assert_eq!(&second[..9], &hdr);
        assert!(second[9..].iter().all(|&b| b == 0x5a));
    }

    #[test]
    fn monotonic_frame_ts_never_regresses_or_returns_zero() {
        let mut last = 0u64;
        let t0 = monotonic_frame_ts(0, &mut last);
        assert!(t0 > 0);
        let t1 = monotonic_frame_ts(100, &mut last);
        assert!(t1 > t0, "regression below last timestamp must clamp forward");
        let t2 = monotonic_frame_ts(t1, &mut last);
        assert_eq!(t2, t1 + 1, "duplicate timestamp must increment by 1 ns");
        let t3 = monotonic_frame_ts(t2 + 33_333_333, &mut last);
        assert_eq!(t3, t2 + 33_333_333);
    }

    fn spawn_inproc_helper(
        hang_on_start: bool,
        spawns: Arc<AtomicU64>,
        live: Arc<AtomicU64>,
        joins: Arc<std::sync::Mutex<Vec<JoinHandle<()>>>>,
    ) -> Option<Camera> {
        spawn_inproc_helper_opts(hang_on_start, |_| true, spawns, live, joins, None, None, None)
    }

    type ControlLog = Arc<Mutex<Vec<(u32, CameraControl)>>>;
    type StartGate = Arc<(AtomicBool, AtomicBool)>; // (first Start received, release ACK)
    type TorchLog = Arc<Mutex<Vec<(u32, u32)>>>;

    fn spawn_inproc_helper_with_log(
        hang_on_start: bool,
        spawns: Arc<AtomicU64>,
        live: Arc<AtomicU64>,
        joins: Arc<std::sync::Mutex<Vec<JoinHandle<()>>>>,
        controls_log: Option<ControlLog>,
        torch_log: Option<TorchLog>,
    ) -> Option<Camera> {
        spawn_inproc_helper_opts(hang_on_start, |_| true, spawns, live, joins, controls_log, torch_log, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_inproc_helper_opts(
        hang_on_start: bool,
        allow_still: fn(u32) -> bool,
        spawns: Arc<AtomicU64>,
        live: Arc<AtomicU64>,
        joins: Arc<std::sync::Mutex<Vec<JoinHandle<()>>>>,
        controls_log: Option<ControlLog>,
        torch_log: Option<TorchLog>,
        frame_gate: Option<Arc<AtomicBool>>,
    ) -> Option<Camera> {
        spawn_inproc_helper_full(
            hang_on_start,
            allow_still,
            spawns,
            live,
            joins,
            controls_log,
            torch_log,
            frame_gate,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_inproc_helper_full(
        hang_on_start: bool,
        allow_still: fn(u32) -> bool,
        spawns: Arc<AtomicU64>,
        live: Arc<AtomicU64>,
        joins: Arc<std::sync::Mutex<Vec<JoinHandle<()>>>>,
        controls_log: Option<ControlLog>,
        torch_log: Option<TorchLog>,
        frame_gate: Option<Arc<AtomicBool>>,
        state_override: Option<(u32, u32, u32)>,
        raw_starts: Option<Arc<Mutex<Vec<bool>>>>,
    ) -> Option<Camera> {
        spawn_helper(
            joins,
            HelperOptions {
                hang_on_start,
                allow_still: Some(allow_still),
                spawns,
                live,
                controls_log,
                torch_log,
                frame_gate,
                state_override,
                raw_starts,
                ..Default::default()
            },
        )
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TestLensFault {
        Refuse(u32),
        Silent(u32),
    }

    #[derive(Clone, Default)]
    struct HelperOptions {
        hang_on_start: bool,
        allow_still: Option<fn(u32) -> bool>,
        spawns: Arc<AtomicU64>,
        live: Arc<AtomicU64>,
        controls_log: Option<ControlLog>,
        torch_log: Option<TorchLog>,
        frame_gate: Option<Arc<AtomicBool>>,
        state_override: Option<(u32, u32, u32)>,
        raw_starts: Option<Arc<Mutex<Vec<bool>>>>,
        fault: Option<TestLensFault>,
        first_start_gate: Option<StartGate>,
    }

    fn spawn_helper(joins: Arc<Mutex<Vec<JoinHandle<()>>>>, options: HelperOptions) -> Option<Camera> {
        let HelperOptions {
            hang_on_start,
            allow_still,
            spawns,
            live,
            controls_log,
            torch_log,
            frame_gate,
            state_override,
            raw_starts,
            fault,
            first_start_gate,
        } = options;
        let allow_still = allow_still.unwrap_or(|_| true);
        use onecamera::core::Core;
        use onecamera::msg::{self, Kind, Msg};
        use onecamera::pod::Pod;
        use onecamera::proto::{Role, OC_MAX_CAMERAS};
        use onecamera::ring::CAM_RING_VERSION;

        let (ours, theirs) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).ok()?;
        let camera = Camera::from_socket(ours, 0)?;
        spawns.fetch_add(1, Ordering::AcqRel);
        live.fetch_add(1, Ordering::AcqRel);
        let live_t = live.clone();
        let handle = std::thread::spawn(move || {
            let fd = theirs.as_raw_fd();
            let silent = Arc::new(AtomicBool::new(false));
            let silent_frame = silent.clone();
            let on_frame = Box::new(move |seq: u64| {
                if silent_frame.load(Ordering::Acquire)
                    || frame_gate.as_ref().is_some_and(|gate| !gate.load(Ordering::Acquire))
                {
                    return;
                }
                // SAFETY: `theirs` stays alive until this helper thread returns after Core::stop().
                let ch = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
                let _ = msg::send(ch, &Msg { seq, ..Msg::new(Kind::Frame) }, &[], None);
            });
            let mut core = Core::new(Some("test"), Some(on_frame), None).expect("test core");
            core.set_on_still(Some(Box::new(move |seq: u64, tag: u32| {
                // SAFETY: `theirs` stays alive until this helper thread returns after Core::stop().
                let ch = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
                let _ = msg::send(ch, &Msg { a: tag, seq, ..Msg::new(Kind::StillFrame) }, &[], None);
            })));
            core.list().expect("test list");
            let ring = core.ring_fd().expect("ring fd");
            msg::send(theirs.as_fd(), &Msg { a: CAM_RING_VERSION, ..Msg::new(Kind::Hello) }, &[], Some(ring.as_fd()))
                .expect("hello");
            drop(ring);
            let list: Vec<OcCamera> = core
                .cameras()
                .iter()
                .filter(|c| c.role != Role::Other && c.role != Role::None)
                .take(OC_MAX_CAMERAS as usize)
                .map(|c| c.to_wire())
                .collect();
            let payload: Vec<u8> = list.iter().flat_map(|c| c.as_bytes().to_vec()).collect();
            // Deliberately disjoint masks: wide can start UHD60; ultra cannot.
            // This is a transport fixture, not a claim about real camera hardware.
            let mut fixed = 0;
            for c in &list {
                for (w, h, fps) in [(1280, 720, 30), (1920, 1080, 30), (3840, 2160, 60)] {
                    if (w == 1920 || c.role == OC_ROLE_WIDE || (w == 1280 && c.role == OC_ROLE_FRONT))
                        && (fps != 60 || c.role == OC_ROLE_WIDE)
                    {
                        fixed |= onecamera::proto::fixed_video_mode_bit(c.role, w, h, fps).unwrap_or(0);
                    }
                }
            }
            msg::send(
                theirs.as_fd(),
                &Msg {
                    a: list.len() as u32,
                    c: onecamera::proto::FIXED_VIDEO_MAP_V1,
                    seq: fixed,
                    ..Msg::new(Kind::Cameras)
                },
                &payload,
                None,
            )
            .expect("cameras");

            while poll_one(theirs.as_fd(), libc::POLLIN, -1, false).is_ok() {
                let mut m = Msg::default();
                let Ok(packet) = recv_with_fds(theirs.as_fd(), m.as_bytes_mut(), 0, libc::MSG_DONTWAIT) else {
                    break;
                };
                if packet.length == 0 {
                    break;
                }
                match Kind::from_wire(m.kind) {
                    Some(Kind::Start) => {
                        if let Some(log) = &raw_starts {
                            log.lock().unwrap().push(m.seq & msg::START_FLAG_RAW_STILL != 0);
                        }
                        if hang_on_start {
                            // Simulate a helper wedged inside HalBackend::open until its socket closes.
                            while let Ok(events) = poll_one(theirs.as_fd(), libc::POLLIN, -1, false) {
                                if (events & (libc::POLLHUP | libc::POLLERR)) != 0 {
                                    break;
                                }
                                let mut drain = [0u8; 64];
                                let Ok(packet) = recv_with_fds(theirs.as_fd(), &mut drain, 0, libc::MSG_DONTWAIT)
                                else {
                                    break;
                                };
                                if packet.length == 0 {
                                    break;
                                }
                            }
                            break;
                        }
                        let still = if m.seq & msg::START_FLAG_EXACT_VIDEO != 0 {
                            assert!(msg::unpack_dims(m.status).is_none(), "fixed video is preview-only");
                            None
                        } else if allow_still(m.a) {
                            // Each physical lens negotiates against the full still lane.
                            // A 4000x3000 header from the previous lens must not constrain it.
                            assert_eq!(msg::unpack_dims(m.status), Some((CAM_STILL_MAX_WIDTH, CAM_STILL_MAX_HEIGHT)));
                            msg::unpack_dims(m.status).map(|(w, h)| (w as i32, h as i32))
                        } else {
                            None
                        };
                        let fixed = m.seq & msg::START_FLAG_EXACT_VIDEO != 0;
                        silent.store(fixed && fault == Some(TestLensFault::Silent(m.a)), Ordering::Release);
                        let rc = if fixed && fault == Some(TestLensFault::Refuse(m.a)) {
                            core.stop();
                            Err(libc::ENOTSUP)
                        } else {
                            match core.by_role(m.a) {
                                Some(i) if m.seq & msg::START_FLAG_EXACT_VIDEO != 0 => {
                                    assert_ne!(m.seq & msg::START_FLAG_FIXED_FPS, 0);
                                    core.start_fixed_video(i, m.b as i32, m.c as i32, m.d as i32)
                                }
                                Some(i) => core.start_with_still(i, m.b as i32, m.c as i32, m.d as i32, still),
                                None => Err(libc::ENODEV),
                            }
                        };
                        let still_packed = core.still_size().map_or(0, |(w, h)| msg::pack_dims(w as u32, h as u32));
                        let (b, c, d) =
                            state_override.unwrap_or((core.width() as u32, core.height() as u32, core.fps() as u32));
                        if let Some(gate) = first_start_gate.as_ref() {
                            if !gate.0.swap(true, Ordering::AcqRel) {
                                let deadline = Instant::now() + Duration::from_secs(2);
                                while !gate.1.load(Ordering::Acquire) && Instant::now() < deadline {
                                    std::thread::sleep(Duration::from_millis(1));
                                }
                            }
                        }
                        let stats = core.stats();
                        let st = Msg {
                            status: rc.err().unwrap_or(0) as u32,
                            a: u32::from(core.running()),
                            b,
                            c,
                            d,
                            seq: (stats.sequence.saturating_sub(stats.frames) << 32) | u64::from(still_packed),
                            ..Msg::new(Kind::State)
                        };
                        let _ = msg::send(theirs.as_fd(), &st, &[], None);
                    }
                    Some(Kind::Stop) => {
                        core.stop();
                        let st = Msg { status: 0, a: 0, ..Msg::new(Kind::State) };
                        let _ = msg::send(theirs.as_fd(), &st, &[], None);
                    }
                    Some(Kind::Control) => {
                        if let Some(ctrl) = onecamera::msg::CameraControl::from_msg(&m) {
                            let _ = core.set_control(ctrl);
                            if let Some(ref log) = controls_log {
                                log.lock().unwrap().push((core.camera().map_or(0, |c| c.role as u32), ctrl));
                            }
                        }
                    }
                    Some(Kind::Torch) => {
                        if let Some(ref log) = torch_log {
                            log.lock().unwrap().push((m.a, m.b));
                        }
                    }
                    Some(Kind::Still) => {
                        let _ = core.request_still(m.b as i32, m.c);
                    }
                    _ => {}
                }
            }
            core.stop();
            drop(theirs);
            live_t.fetch_sub(1, Ordering::AcqRel);
        });
        joins.lock().unwrap().push(handle);
        Some(camera)
    }

    #[test]
    fn header_mode_accepts_the_first_frame_after_the_wait() {
        let acked = Some((1920, 1440, 30));
        assert!(header_mode_ready(None, (640, 480, 24), Duration::ZERO));
        assert!(header_mode_ready(acked, (1920, 1440, 30), Duration::ZERO));
        assert!(!header_mode_ready(acked, (1440, 1080, 30), Duration::ZERO));
        assert!(header_mode_ready(acked, (1440, 1080, 30), FIRST_FRAME_WAIT));
    }

    #[test]
    fn first_frame_choice_prefers_fresh_frames_and_keeps_the_deadline() {
        assert_eq!(first_frame_choice(true, true, false), FirstFrameChoice::Fresh);
        assert_eq!(first_frame_choice(true, false, true), FirstFrameChoice::Fresh);
        assert_eq!(first_frame_choice(false, true, false), FirstFrameChoice::Wait);
        assert_eq!(first_frame_choice(false, true, true), FirstFrameChoice::Candidate);
        assert_eq!(first_frame_choice(false, false, true), FirstFrameChoice::Recycle);
    }

    #[test]
    fn header_candidate_keeps_its_pixels_across_a_later_read() {
        let frame = OcFrame { bytes: 4, ..OcFrame::default() };
        let mut raw = [1u8, 2, 3, 4, 5, 6];
        let candidate = HeaderCandidate::save(&raw, frame, 790);
        // A later read can fill the scratch buffer and still be rejected.
        raw.copy_from_slice(&[9; 6]);
        let (restored, zoom) = candidate.restore(&mut raw);
        assert_eq!((restored.bytes, zoom), (4, 790));
        assert_eq!(raw[..4], [1, 2, 3, 4]);
    }

    #[test]
    fn first_frame_deadline_counts_down_from_the_ack() {
        let now = Instant::now();
        assert_eq!(first_frame_remaining(None, now), None);
        assert_eq!(first_frame_remaining(Some(now + FIRST_FRAME_WAIT), now), Some(FIRST_FRAME_WAIT));
        assert_eq!(first_frame_remaining(Some(now - FIRST_FRAME_WAIT), now), Some(Duration::ZERO));
        // The caller still bounds this with lease/write expiry. A pinned ready
        // frame must not keep scheduling a real 1ms poll on its expired deadline.
        assert_eq!(first_frame_poll_ms(Some(Duration::ZERO), true), -1);
        assert_eq!(first_frame_poll_ms(Some(Duration::ZERO), false), 1);
        assert_eq!(first_frame_poll_ms(Some(Duration::from_millis(25)), true), 25);
    }

    #[test]
    fn preview_reader_reads_helper_only_1440p_frames() {
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let camera = spawn_inproc_helper_opts(false, |_| false, spawns, live, joins.clone(), None, None, None).unwrap();
        assert!(!camera.list(8, Duration::from_secs(2)).is_empty());
        let (send, recv) = std::sync::mpsc::channel();
        camera.listen(Some(Arc::new(move |event| {
            if matches!(event, Event::Frame) {
                let _ = send.send(());
            }
        })));
        camera.start(OC_ROLE_TELE5, 1920, 1440, 30).unwrap();
        let mut tx = StreamTx::new();
        let mut frame = OcFrame::default();
        let mut received = false;
        for _ in 0..30 {
            recv.recv_timeout(Duration::from_secs(5)).unwrap();
            if tx.read_preview(&camera, OC_ROLE_TELE5, &mut frame).is_ok() {
                received = true;
                break;
            }
        }
        assert!(received);
        assert_eq!((frame.width, frame.height), (1920, 1440));
        let expected_bytes = 1920 * 1440 * 3 / 2;
        assert_eq!(frame.bytes, expected_bytes);
        // The reader is preallocated for the largest frame the transport carries (4K NV12).
        assert_eq!(tx.raw.len(), OC_FRAME_BYTES_MAX as usize);
        camera.close();
        for thread in joins.lock().unwrap().drain(..) {
            thread.join().unwrap();
        }
    }

    fn connect_unix_client(path: &str) -> std::os::unix::net::UnixStream {
        let s = std::os::unix::net::UnixStream::connect(path).expect("connect camera.sock");
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        s
    }

    #[test]
    fn camera_server_handshake_streams_and_reuses_single_helper_across_back_and_front_switch() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-reuse.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f) = (spawns.clone(), live.clone(), joins.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || spawn_inproc_helper(false, spawns_f.clone(), live_f.clone(), joins_f.clone())),
            ServerTimeouts::default(),
        )
        .expect("start CameraServer");

        // 1. Back camera (mode 5): 16-byte header advertises 1920x1080 preview AND full 4000x3000 still dimensions.
        let mut back = connect_unix_client(&sock_path);
        back.write_all(&[MODE_BACK]).unwrap();
        let mut hdr = [0u8; 16];
        back.read_exact(&mut hdr).unwrap();
        let pw = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let ph = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let sw = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let sh = u32::from_le_bytes(hdr[12..16].try_into().unwrap());
        assert_eq!((pw, ph, sw, sh), (1920, 1080, 4000, 3000));

        let read_tagged_frame =
            |stream: &mut std::os::unix::net::UnixStream, pw: u32, ph: u32, sw: u32, sh: u32| -> (u8, u64, Vec<u8>) {
                let mut frame_hdr = [0u8; HEADER_LEN];
                stream.read_exact(&mut frame_hdr).unwrap();
                let tag = frame_hdr[0];
                let ts = u64::from_le_bytes(frame_hdr[1..HEADER_LEN].try_into().unwrap());
                let (fw, fh) = if tag == 1 { (sw, sh) } else { (pw, ph) };
                let mut payload = vec![0u8; (fw as usize) * (fh as usize) * 3 / 2];
                stream.read_exact(&mut payload).unwrap();
                (tag, ts, payload)
            };

        let (tag, ts, preview_payload) = read_tagged_frame(&mut back, pw, ph, sw, sh);
        assert_eq!(tag, 0); // preview tag
        assert_ne!(ts, 0);
        assert_eq!(preview_payload.len(), 1920 * 1080 * 3 / 2);

        back.write_all(&[1u8]).unwrap();
        let mut saw_still = false;
        for _ in 0..12 {
            let (tag, ts, payload) = read_tagged_frame(&mut back, pw, ph, sw, sh);
            if tag == 1 {
                assert_ne!(ts, 0);
                assert_eq!(payload.len(), 4000 * 3000 * 3 / 2, "still must carry negotiated 4000x3000 payload");
                let marker = payload[..4000].iter().position(|&v| v == 255);
                assert!(marker.is_some(), "still payload must be valid 4000x3000 NV12 test picture");
                saw_still = true;
                break;
            }
        }
        assert!(saw_still, "expected still frame with tag 1 and 4000x3000 payload after shutter byte");
        assert_eq!(spawns.load(Ordering::Acquire), 1);

        // An abandoned or invalid open must not interrupt an active rear preview.
        let mut invalid = connect_unix_client(&sock_path);
        invalid.write_all(&[0xff]).unwrap();
        match invalid.read(&mut [0]) {
            Ok(n) => assert_eq!(n, 0),
            Err(e) => assert_eq!(e.kind(), io::ErrorKind::ConnectionReset),
        }
        assert_eq!(read_tagged_frame(&mut back, pw, ph, sw, sh).0, 0);

        // 2. Front camera (mode 7) connects while back is still open: preempts back and REUSES the same helper.
        let mut front = connect_unix_client(&sock_path);
        front.write_all(&[MODE_FRONT]).unwrap();
        front.read_exact(&mut hdr).unwrap();
        let fw = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let fh = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let fsw = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let fsh = u32::from_le_bytes(hdr[12..16].try_into().unwrap());
        assert_eq!((fw, fh, fsw, fsh), (1920, 1080, 4000, 3000));
        let (ftag, _, _) = read_tagged_frame(&mut front, fw, fh, fsw, fsh);
        assert_eq!(ftag, 0);
        assert_eq!(spawns.load(Ordering::Acquire), 1, "Back <-> Front switch must reuse single persistent helper");

        // 3. Switch from the 180-degree front preview back to the rear on the same helper.
        let mut rear = connect_unix_client(&sock_path);
        rear.write_all(&[MODE_BACK]).unwrap();
        rear.read_exact(&mut hdr).unwrap();
        assert_eq!(read_tagged_frame(&mut rear, pw, ph, sw, sh).0, 0);
        assert_eq!(spawns.load(Ordering::Acquire), 1);
        drop(rear);
        drop(back);
        drop(front);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0, "zero leaked helpers after CameraServer::stop()");
    }

    #[test]
    fn raw_start_timeout_retries_once_on_the_same_socket_and_reaps_helpers() {
        use std::io::{Read, Write};
        for retry_hangs in [false, true] {
            let path = format!("/tmp/oneios-cam-{}-raw-{retry_hangs}.sock", std::process::id());
            let spawns = Arc::new(AtomicU64::new(0));
            let live = Arc::new(AtomicU64::new(0));
            let joins = Arc::new(Mutex::new(Vec::new()));
            let starts = Arc::new(Mutex::new(Vec::new()));
            let (count, active, threads, log) = (spawns.clone(), live.clone(), joins.clone(), starts.clone());
            let mut server = CameraServer::start_with_factory(
                path.clone(),
                Box::new(move || {
                    let first = count.load(Ordering::Acquire) == 0;
                    spawn_inproc_helper_full(
                        first || retry_hangs,
                        |_| true,
                        count.clone(),
                        active.clone(),
                        threads.clone(),
                        None,
                        None,
                        None,
                        None,
                        Some(log.clone()),
                    )
                }),
                ServerTimeouts { start_ack_ms: 250, ..ServerTimeouts::default() },
            )
            .unwrap();
            let mut client = connect_unix_client(&path);
            let mut options = vec![MODE_BACK, CMD_RAW_STILL];
            push_ext(&mut options, OP_SET_SIZE, &[1280u32.to_le_bytes(), 720u32.to_le_bytes()].concat());
            client.write_all(&options).unwrap();
            let mut header = [0u8; 16];
            if retry_hangs {
                assert_eq!(client.read(&mut header).unwrap(), 0);
            } else {
                client.read_exact(&mut header).unwrap();
                assert_eq!(&header[..8], &[1280u32.to_le_bytes(), 720u32.to_le_bytes()].concat());
                let mut frame = vec![0u8; HEADER_LEN + 1280 * 720 * 3 / 2];
                client.read_exact(&mut frame).unwrap();
                assert_eq!(frame[0], 0);
            }
            drop(client);
            server.stop();
            for thread in joins.lock().unwrap().drain(..) {
                thread.join().unwrap();
            }
            assert_eq!(*starts.lock().unwrap(), [true, false]);
            assert_eq!(spawns.load(Ordering::Acquire), 2);
            assert_eq!(live.load(Ordering::Acquire), 0);
        }
    }

    #[test]
    fn camera_server_kills_wedged_helper_on_start_timeout_and_recovers_on_next_open() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-wedge.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f) = (spawns.clone(), live.clone(), joins.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                // First helper wedges on Kind::Start (reproducing Boot #15 pid 929); second helper works normally.
                let is_first = spawns_f.load(Ordering::Acquire) == 0;
                spawn_inproc_helper(is_first, spawns_f.clone(), live_f.clone(), joins_f.clone())
            }),
            ServerTimeouts { start_ack_ms: 150, stop_ack_ms: 150, write_stall_ms: WRITE_STALL_TIMEOUT_MS },
        )
        .expect("start CameraServer");

        // First client hits wedged helper -> server times out start, closes/kills wedged helper, closes peer.
        let mut first = connect_unix_client(&sock_path);
        first.write_all(&[MODE_BACK]).unwrap();
        let mut hdr = [0u8; 16];
        assert!(first.read_exact(&mut hdr).is_err(), "wedged helper must fail cleanly after start timeout");
        drop(first);

        // Second client immediately spawns a fresh helper and streams frames cleanly.
        let mut second = connect_unix_client(&sock_path);
        second.write_all(&[MODE_BACK]).unwrap();
        second.read_exact(&mut hdr).unwrap();
        let pw = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let ph = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        assert_eq!((pw, ph), (1920, 1080));
        let mut pkt = vec![0u8; HEADER_LEN + (pw as usize) * (ph as usize) * 3 / 2];
        second.read_exact(&mut pkt).unwrap();
        assert_eq!(pkt[0], 0);
        assert_eq!(spawns.load(Ordering::Acquire), 2, "wedged helper must be replaced by a fresh one");

        drop(second);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0, "zero leaked helpers after wedged recovery + stop");
    }

    #[test]
    fn camera_server_recycles_helper_that_acks_but_sends_no_frames() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-noframe.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f) = (spawns.clone(), live.clone(), joins.clone());
        let gate = Arc::new(AtomicBool::new(false));

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                // The helper answers Start (Kind::State) but never publishes a frame.
                spawn_inproc_helper_opts(
                    false,
                    |_| false,
                    spawns_f.clone(),
                    live_f.clone(),
                    joins_f.clone(),
                    None,
                    None,
                    Some(gate.clone()),
                )
            }),
            ServerTimeouts { start_ack_ms: 150, stop_ack_ms: 150, write_stall_ms: WRITE_STALL_TIMEOUT_MS },
        )
        .expect("start CameraServer");

        let mut client = connect_unix_client(&sock_path);
        client.write_all(&[MODE_BACK]).unwrap();
        let mut hdr = [0u8; 16];
        let err = client.read_exact(&mut hdr).unwrap_err();
        assert!(
            !matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
            "an acknowledged start without frames must recycle the helper instead of waiting: {err}"
        );
        assert_eq!(spawns.load(Ordering::Acquire), 1);
        drop(client);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0, "no leaked helper");
    }

    #[test]
    fn camera_server_starts_preview_with_restart_frames_that_miss_the_acked_mode() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-restart-mode.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f) = (spawns.clone(), live.clone(), joins.clone());
        let gate = Arc::new(AtomicBool::new(false));
        let gate_f = gate.clone();

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                // The acknowledgement reports a mode the ring never carries, like a HAL fallback.
                spawn_inproc_helper_full(
                    false,
                    |_| false,
                    spawns_f.clone(),
                    live_f.clone(),
                    joins_f.clone(),
                    None,
                    None,
                    Some(gate_f.clone()),
                    Some((1280, 720, 30)),
                    None,
                )
            }),
            ServerTimeouts { start_ack_ms: 150, stop_ack_ms: 150, write_stall_ms: WRITE_STALL_TIMEOUT_MS },
        )
        .expect("start CameraServer");

        let mut client = connect_unix_client(&sock_path);
        client.write_all(&[MODE_BACK]).unwrap();
        // The size option arrives after the first Start: the stream restarts before the header.
        std::thread::sleep(Duration::from_millis(200));
        let mut opt = vec![OP_SET_SIZE, 8];
        opt.extend_from_slice(&1440u32.to_le_bytes());
        opt.extend_from_slice(&1080u32.to_le_bytes());
        client.write_all(&opt).unwrap();
        gate.store(true, Ordering::Release);

        let mut hdr = [0u8; 16];
        client.read_exact(&mut hdr).unwrap();
        let (pw, ph) =
            (u32::from_le_bytes(hdr[0..4].try_into().unwrap()), u32::from_le_bytes(hdr[4..8].try_into().unwrap()));
        // The frame's own dimensions, not the acknowledged 1280x720.
        assert_eq!((pw, ph), (1440, 1080));
        assert_eq!(spawns.load(Ordering::Acquire), 1, "the same helper keeps streaming");

        drop(client);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0, "no leaked helper");
    }

    #[test]
    fn camera_server_reopens_cleanly_after_stop_and_recycles_empty_list_helper() {
        use onecamera::msg::{self, Kind, Msg};
        use onecamera::ring::CAM_RING_VERSION;
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-reopen.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f) = (spawns.clone(), live.clone(), joins.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                // First helper lists 0 cameras (must be recycled); second helper serves Back -> Stop -> Front -> Back.
                if spawns_f.load(Ordering::Acquire) == 0 {
                    let (ours, theirs) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).ok()?;
                    let camera = Camera::from_socket(ours, 0)?;
                    spawns_f.fetch_add(1, Ordering::AcqRel);
                    live_f.fetch_add(1, Ordering::AcqRel);
                    let live_t = live_f.clone();
                    let handle = std::thread::spawn(move || {
                        let ring = onecamera::ring::RingWriter::create(4, OC_FRAME_BYTES_MAX).unwrap();
                        let rfd = ring.fd().try_clone_to_owned().unwrap();
                        let _ = msg::send(
                            theirs.as_fd(),
                            &Msg { a: CAM_RING_VERSION, ..Msg::new(Kind::Hello) },
                            &[],
                            Some(rfd.as_fd()),
                        );
                        let _ = msg::send(theirs.as_fd(), &Msg { a: 0, ..Msg::new(Kind::Cameras) }, &[], None);
                        let mut buf = [0u8; 32];
                        let _ = msg::recv(theirs.as_fd(), &mut buf);
                        drop(theirs);
                        live_t.fetch_sub(1, Ordering::AcqRel);
                    });
                    joins_f.lock().unwrap().push(handle);
                    return Some(camera);
                }
                spawn_inproc_helper(false, spawns_f.clone(), live_f.clone(), joins_f.clone())
            }),
            ServerTimeouts::default(),
        )
        .expect("start CameraServer");

        // Attempt 1 hits 0-camera helper -> closed cleanly and helper recycled.
        let mut empty_client = connect_unix_client(&sock_path);
        empty_client.write_all(&[MODE_BACK]).unwrap();
        let mut hdr = [0u8; 16];
        assert!(empty_client.read_exact(&mut hdr).is_err());
        drop(empty_client);

        // Attempt 2..4: Back -> clean Stop -> Front -> clean Stop -> Back, all reusing the second helper.
        for mode in [MODE_BACK, MODE_FRONT, MODE_BACK] {
            let mut client = connect_unix_client(&sock_path);
            client.write_all(&[mode]).unwrap();
            client.read_exact(&mut hdr).unwrap();
            let w = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
            let h = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
            assert_eq!((w, h), (1920, 1080));
            let mut pkt = vec![0u8; HEADER_LEN + (w as usize) * (h as usize) * 3 / 2];
            client.read_exact(&mut pkt).unwrap();
            assert_eq!(pkt[0], 0);
            drop(client);
        }
        assert_eq!(
            spawns.load(Ordering::Acquire),
            2,
            "empty helper recycled once; persistent helper reused across reopen"
        );

        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0);
    }

    fn push_ext(buf: &mut Vec<u8>, op: u8, payload: &[u8]) {
        buf.push(op);
        buf.push(payload.len() as u8);
        buf.extend_from_slice(payload);
    }

    fn profiled_start(role: u32, w: u32, h: u32, fps: u32) -> Vec<u8> {
        let mut cmd = vec![CMD_NATIVE_LENS_ZOOM];
        push_ext(&mut cmd, OP_SET_SIZE, &[w.to_le_bytes(), h.to_le_bytes()].concat());
        push_ext(&mut cmd, OP_SET_FPS, &fps.to_le_bytes());
        cmd.extend([CMD_RAW_STILL, CMD_FEEDBACK]);
        push_ext(&mut cmd, OP_SELECT_ROLE, &[role as u8]);
        cmd.push(CMD_OPTIONS_READY);
        cmd
    }

    #[test]
    fn profiled_start_is_atomic_across_fragmented_socket_reads() {
        let mut parser = ControlStreamParser::default();
        let mut commands = Vec::new();
        let bytes = profiled_start(OC_ROLE_TELE5, 3840, 2160, 120);
        for byte in &bytes[..bytes.len() - 1] {
            parser.feed(&[*byte], &mut commands).unwrap();
            assert!(commands.is_empty(), "never start wide with the tele-only tuple");
        }
        parser.feed(&[CMD_OPTIONS_READY], &mut commands).unwrap();
        assert_eq!(
            commands,
            [GuestCommand::NativeStart(NativeStart {
                role: Some(OC_ROLE_TELE5),
                size: Some((3840, 2160)),
                fps: Some(120),
                raw: true,
                shared_photo: false,
                strict_nv12: false,
                photo_group: false,
                feedback: true,
                applied_zoom: false,
                logical: false,
                private: false,
                initial_group_zoom: None,
                highres: None,
            })]
        );
        let mut malformed = ControlStreamParser::default();
        assert!(malformed.feed(&[CMD_NATIVE_LENS_ZOOM, CMD_STILL], &mut Vec::new()).is_err());
    }

    #[test]
    fn fixed_start_ignores_stale_photo_rate_regardless_of_packet_boundaries() {
        let mut wire = Vec::new();
        push_ext(&mut wire, OP_SET_FPS, &24u32.to_le_bytes()); // ordinary guest before native Start
        wire.extend(profiled_start(OC_ROLE_WIDE, 1920, 1080, 60));
        push_ext(&mut wire, OP_SET_FPS, &30u32.to_le_bytes());
        push_ext(&mut wire, OP_SET_SIZE, &[1280u32.to_le_bytes(), 720u32.to_le_bytes()].concat());
        wire.push(CMD_STILL);
        wire.extend(profiled_start(OC_ROLE_WIDE, 1920, 1080, 24)); // a complete new tuple wins
        wire.extend([CMD_NATIVE_LENS_ZOOM, CMD_OPTIONS_READY]); // native lens, no fixed Video tuple: Photo
        push_ext(&mut wire, OP_SET_FPS, &30u32.to_le_bytes());
        for split in 0..=wire.len() {
            let mut parser = ControlStreamParser::default();
            let mut a = Vec::new();
            let mut b = Vec::new(); // separate read/dispatch batches
            parser.feed(&wire[..split], &mut a).unwrap();
            parser.feed(&wire[split..], &mut b).unwrap();
            a.extend(b);
            // Legacy size and shutter still reach the normal dispatch path.
            let mut actual = a.into_iter();
            assert_eq!(actual.next(), Some(GuestCommand::SetFps(24)), "split {split}");
            let Some(GuestCommand::NativeStart(first)) = actual.next() else { panic!("missing first Start") };
            assert_eq!((first.size, first.fps), (Some((1920, 1080)), Some(60)));
            assert_eq!(actual.next(), Some(GuestCommand::SetSize(1280, 720)));
            assert_eq!(actual.next(), Some(GuestCommand::Still));
            let Some(GuestCommand::NativeStart(next)) = actual.next() else { panic!("missing replacement Start") };
            assert_eq!(next.fps, Some(24));
            let Some(GuestCommand::NativeStart(photo)) = actual.next() else { panic!("missing Photo Start") };
            assert_eq!(photo.fps, None);
            assert_eq!(actual.next(), Some(GuestCommand::SetFps(30)));
            assert_eq!(actual.next(), None);
        }

        // Standalone 120 was never a legal legacy AE hint; do not silently admit it.
        let mut invalid = profiled_start(OC_ROLE_WIDE, 1920, 1080, 60);
        push_ext(&mut invalid, OP_SET_FPS, &120u32.to_le_bytes());
        assert!(ControlStreamParser::default().feed(&invalid, &mut Vec::new()).is_err());
    }

    #[test]
    fn fixed_frames_must_be_native_pixels_not_upscaled_photo_or_stale_lens_frames() {
        let role = OC_ROLE_TELE5;
        let f = OcFrame {
            role,
            width: 1920,
            height: 1080,
            fps: 60,
            orientation: 90,
            format: onecamera::proto::OC_FMT_NV12,
            ..OcFrame::default()
        };
        let valid = |f: &OcFrame| fixed_frame_matches(f, role, (1920, 1080), 60, Some((1920, 1080)));
        assert!(valid(&f));
        assert!(!valid(&OcFrame { width: 1440, ..f })); // 4:3 tele photo work-around is not a 16:9 video
        assert!(!valid(&OcFrame { role: OC_ROLE_WIDE, ..f }));
        assert!(!valid(&OcFrame { fps: 30, ..f }));
        assert!(!valid(&OcFrame { orientation: 0, ..f })); // rotation would require resizing the existing wire
        assert!(!valid(&OcFrame { format: OC_FMT_RAW16, ..f }));
        let only_wide = [OcCamera { role: OC_ROLE_WIDE, facing: OC_FACING_BACK as u32, ..OcCamera::default() }];
        assert!(select_stream_camera(role, &only_wide, true).is_none());
        assert_eq!(select_stream_camera(role, &only_wide, false).unwrap().0, OC_ROLE_WIDE);
        let known_optics = [
            OcCamera { role: OC_ROLE_WIDE, facing: OC_FACING_BACK as u32, equiv35_mm: 25, ..OcCamera::default() },
            OcCamera { role, facing: OC_FACING_BACK as u32, equiv35_mm: 95, ..OcCamera::default() },
        ];
        assert_eq!(stream_zoom_scale(true, role, role, &known_optics), 1.0);
        assert!(stream_zoom_scale(false, role, role, &known_optics) > 1.25);
    }

    // Exercise the real protocol, parser, stream loop, ring and HAL fixture over connected
    // Unix sockets. No pathname listener, ambient Android device or global test socket needed.
    fn paired_stream_for_model(
        factory: HelperFactory,
        model: Option<&'static str>,
    ) -> (std::os::unix::net::UnixStream, JoinHandle<()>) {
        let (peer, client) = std::os::unix::net::UnixStream::pair().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        client.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        let worker = std::thread::spawn(move || {
            let source = SharedCamera::new(factory);
            let mut helper = None;
            let mut incoming = Incoming { listener: new_eventfd().unwrap(), pending: None, raw_hung: false };
            let stop = new_eventfd().unwrap();
            stream_peer(
                peer.into(),
                &mut incoming,
                &stop,
                &AtomicBool::new(false),
                &source,
                ServerTimeouts::default(),
                &mut helper,
                model,
            );
            close_helper(&mut helper, &source);
        });
        (client, worker)
    }

    struct TestWorkers(JoinHandle<()>, Arc<Mutex<Vec<JoinHandle<()>>>>);

    impl TestWorkers {
        fn finish(self, peer: std::os::unix::net::UnixStream) {
            drop(peer);
            self.0.join().unwrap();
            for h in self.1.lock().unwrap().drain(..) {
                h.join().unwrap();
            }
        }
    }

    fn paired_helper(
        model: Option<&'static str>,
        options: HelperOptions,
    ) -> (std::os::unix::net::UnixStream, TestWorkers) {
        let joins = Arc::new(Mutex::new(Vec::new()));
        let workers = joins.clone();
        let (peer, host) =
            paired_stream_for_model(Box::new(move || spawn_helper(workers.clone(), options.clone())), model);
        (peer, TestWorkers(host, joins))
    }

    fn wire_read<const N: usize>(peer: &mut impl std::io::Read) -> [u8; N] {
        let mut bytes = [0; N];
        peer.read_exact(&mut bytes).unwrap();
        bytes
    }

    fn wire_send(peer: &mut impl std::io::Write, opcode: u8, payload: &[u8]) {
        let mut wire = Vec::new();
        push_ext(&mut wire, opcode, payload);
        peer.write_all(&wire).unwrap();
    }

    fn fixed_movie(peer: &mut impl std::io::Write, role: u32, (w, h, fps): (u32, u32, u32)) {
        peer.write_all(&[vec![MODE_BACK], profiled_start(role, w, h, fps)].concat()).unwrap();
    }

    fn first_inline(peer: &mut impl std::io::Read, pixels: &mut [u8]) {
        assert_eq!(&wire_read::<6>(peer)[..2], &[2, OC_ROLE_WIDE as u8]);
        assert_eq!(wire_read::<1>(peer), [0]);
        peer.read_exact(pixels).unwrap();
    }

    fn preview_after_feedback(
        peer: &mut impl std::io::Read,
        pixels: &mut [u8],
        role: u32,
        timeout_secs: u64,
        mut feedback: impl FnMut([u8; 5]),
    ) {
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        let mut matched = false;
        loop {
            assert!(Instant::now() < deadline, "role {role} did not supply a video frame");
            match wire_read::<1>(peer) {
                [2] => {
                    let body = wire_read::<5>(peer);
                    feedback(body);
                    matched = body[0] == role as u8;
                }
                [0] => {
                    wire_read::<8>(peer);
                    peer.read_exact(pixels).unwrap();
                    if matched {
                        break;
                    }
                }
                tag => panic!("unexpected preview tag {tag:?}"),
            }
        }
    }

    #[test]
    fn shared_request_is_optional_and_never_changes_native_start_tuple() {
        let legacy = profiled_start(OC_ROLE_WIDE, 3840, 2160, 60);
        let mut opt = legacy.clone();
        opt.insert(opt.len() - 1, shared_nv12::REQUEST);
        let mut a = ControlStreamParser::default();
        let mut b = ControlStreamParser::default();
        let mut x = Vec::new();
        let mut y = Vec::new();
        a.feed(&legacy, &mut x).unwrap();
        for byte in &opt {
            b.feed(&[*byte], &mut y).unwrap();
        }
        assert_eq!(x, y);
        assert_eq!(y.len(), 1);
    }

    #[test]
    fn strict_nv12_marker_requires_atomic_dynamic_offer() {
        let mut wire = profiled_start(OC_ROLE_WIDE, 1920, 1080, 60);
        wire.splice(wire.len() - 1..wire.len() - 1, [shared_nv12::DYNAMIC_REQUEST, shared_nv12::STRICT_REQUEST]);
        let mut parser = ControlStreamParser::default();
        let mut out = Vec::new();
        for b in wire {
            parser.feed(&[b], &mut out).unwrap();
        }
        assert!(matches!(&out[..], [GuestCommand::NativeStart(NativeStart { strict_nv12: true, .. })]));
        for bad in [
            vec![shared_nv12::STRICT_REQUEST],
            vec![CMD_NATIVE_LENS_ZOOM, shared_nv12::STRICT_REQUEST, CMD_OPTIONS_READY],
            vec![
                CMD_NATIVE_LENS_ZOOM,
                shared_nv12::DYNAMIC_REQUEST,
                shared_nv12::STRICT_REQUEST,
                shared_nv12::STRICT_REQUEST,
                CMD_OPTIONS_READY,
            ],
        ] {
            out.clear();
            assert!(ControlStreamParser::default().feed(&bad, &mut out).is_err());
            assert!(out.is_empty());
        }
    }

    #[test]
    fn shared_controls_are_atomic_at_every_split_and_reject_bad_lengths() {
        let mut wire = Vec::new();
        push_ext(&mut wire, 0x26, &21u64.to_le_bytes());
        for (sequence, slot) in [(3u64, 0u32), (4, 1)] {
            let payload = [&21u64.to_le_bytes()[..], &sequence.to_le_bytes(), &slot.to_le_bytes()].concat();
            push_ext(&mut wire, 0x27, &payload);
        }
        let expected = [
            GuestCommand::SharedReady(21),
            GuestCommand::SharedRelease(21, 3, 0),
            GuestCommand::SharedRelease(21, 4, 1),
        ];
        assert_eq!(wire.len(), 54);
        for split in 0..=wire.len() {
            let mut parser = ControlStreamParser::default();
            let mut commands = Vec::new();
            parser.feed(&wire[..split], &mut commands).unwrap();
            assert_eq!(commands, expected[..[10, 32, 54].into_iter().filter(|&end| end <= split).count()]);
            parser.feed(&wire[split..], &mut commands).unwrap();
            assert_eq!(commands, expected);
        }
        for (op, len) in [(0x26, 7), (0x26, 9), (0x27, 19), (0x27, 21), (0x28, 1)] {
            let mut packet = vec![op, len];
            packet.resize(2 + usize::from(len), 0);
            let mut commands = Vec::new();
            assert!(ControlStreamParser::default().feed(&packet, &mut commands).is_err());
            assert!(commands.is_empty());
        }
    }

    #[test]
    fn shared_transport_real_host_peer_negotiates_and_rejects_stale_release() {
        use std::io::{Read, Write};
        use std::os::unix::fs::FileExt;
        for (markers, decline, disconnect) in [
            (&[][..], false, false),
            (&[shared_nv12::REQUEST][..], false, false),
            (&[shared_nv12::DYNAMIC_REQUEST][..], false, false),
            (&[shared_nv12::DYNAMIC_REQUEST, shared_nv12::STRICT_REQUEST][..], true, false),
            (&[shared_nv12::DYNAMIC_REQUEST, shared_nv12::STRICT_REQUEST][..], false, false),
            (&[shared_nv12::DYNAMIC_REQUEST, shared_nv12::STRICT_REQUEST][..], false, true),
        ] {
            let (mut client, server) = paired_helper(Some("SM-S948B"), HelperOptions::default());
            let mut start = vec![MODE_BACK];
            start.extend(profiled_start(OC_ROLE_WIDE, 3840, 2160, 60));
            start.splice(start.len() - 1..start.len() - 1, markers.iter().copied());
            client.write_all(&start).unwrap();
            if !markers.contains(&shared_nv12::STRICT_REQUEST) {
                assert_eq!(client.read(&mut [0; 1]).unwrap(), 0, "strict host must reject incomplete peer");
                server.finish(client);
                continue;
            }
            let header = wire_read::<16>(&mut client);
            assert_eq!(&header[..8], &[3840u32.to_le_bytes(), 2160u32.to_le_bytes()].concat());
            let mut tag = [0];
            let mut r = recv_with_fds(client.as_fd(), &mut tag, 1, 0).unwrap();
            assert!(!r.truncated);
            assert_eq!(tag, [shared_nv12::OFFER]);
            assert_eq!(r.fds.len(), 1);
            let arena = std::fs::File::from(r.fds.pop().unwrap());
            let offer = wire_read::<16>(&mut client);
            let epoch = u64::from_le_bytes(offer[..8].try_into().unwrap());
            assert_ne!(epoch, 0);
            assert_eq!(u32::from_le_bytes(offer[8..12].try_into().unwrap()) as usize, shared_nv12::UHD_SLOT_BYTES);
            assert_eq!(u32::from_le_bytes(offer[12..16].try_into().unwrap()), 4);
            assert_eq!(poll_one(client.as_fd(), libc::POLLIN, 60, false).unwrap(), 0);
            wire_send(&mut client, 0x26, &(if decline { 0u64 } else { epoch }).to_le_bytes());
            if decline {
                assert_eq!(client.read(&mut tag).unwrap(), 0, "READY0 must not fall back to V1");
                server.finish(client);
                continue;
            }
            let feedback = wire_read::<6>(&mut client);
            assert_eq!(&feedback[..2], &[2, OC_ROLE_WIDE as u8]);
            let mut leases: Vec<Vec<u8>> = Vec::new();
            for i in 0..if disconnect { 4 } else { 5 } {
                if i == 4 {
                    let mut release = Vec::new();
                    push_ext(&mut release, 0x27, &leases[0]);
                    // Full arena: neither a frame nor a changed byte until the complete RELEASE arrives.
                    let mut before = vec![0; 4 * shared_nv12::UHD_SLOT_BYTES];
                    arena.read_exact_at(&mut before, 0).unwrap();
                    client.write_all(&release[..11]).unwrap();
                    assert_eq!(poll_one(client.as_fd(), libc::POLLIN, 80, true).unwrap(), 0);
                    let mut after = vec![0; before.len()];
                    arena.read_exact_at(&mut after, 0).unwrap();
                    assert!(before == after, "partial RELEASE changed the pinned arena");
                    client.write_all(&release[11..]).unwrap();
                }
                client.read_exact(&mut tag).unwrap();
                assert_eq!(tag, [5]);
                let body = wire_read::<28>(&mut client);
                assert_eq!(&body[..8], &epoch.to_le_bytes());
                let slot = read_u32_le(&body, 16);
                let seq = u64::from_le_bytes(body[8..16].try_into().unwrap());
                assert_eq!(seq, (i + 1) as u64);
                assert_eq!(slot, (i % 4) as u32);
                assert!(read_i64_le(&body, 20) > 0);
                leases.push(body[..20].to_vec());
            }
            if !disconnect {
                wire_send(&mut client, 0x27, &leases[0]);
                assert_eq!(client.read(&mut tag).unwrap(), 0, "stale release must close the peer");
            } // Otherwise disconnect with all four slots leased; server.join must not hang.
            server.finish(client);
        }
    }

    // This enters the production host camera socket, which is connected to a
    // simulated five-lens helper. It is not a hardware FPS measurement.
    #[test]
    fn shared_dynamic_peer_keeps_epoch_and_leased_pixels_across_all_five_lenses() {
        use std::io::{Read, Write};
        use std::os::unix::fs::FileExt;

        let (mut peer, server) = paired_helper(Some("SM-S948B"), HelperOptions::default());
        let (w, h) = (1920u32, 1080u32);
        let n = (w * h * 3 / 2) as usize;
        let mut request = vec![MODE_BACK];
        request.extend(profiled_start(OC_ROLE_WIDE, w, h, 30));
        request
            .splice(request.len() - 1..request.len() - 1, [shared_nv12::DYNAMIC_REQUEST, shared_nv12::STRICT_REQUEST]);
        peer.write_all(&request).unwrap();
        let header = wire_read::<16>(&mut peer);
        assert_eq!((read_u32_le(&header, 0), read_u32_le(&header, 4)), (w, h));
        let mut feedback = [0; 6];
        let mut tag = [0];
        let mut rights = recv_with_fds(peer.as_fd(), &mut tag, 1, 0).unwrap();
        assert_eq!(tag, [shared_nv12::OFFER]);
        assert_eq!(rights.fds.len(), 1);
        let arena_file = std::fs::File::from(rights.fds.pop().unwrap());
        assert_eq!(arena_file.metadata().unwrap().len(), (n * shared_nv12::SLOTS) as u64);
        let offer = wire_read::<16>(&mut peer);
        assert_eq!(read_u32_le(&offer, 8), n as u32);
        wire_send(&mut peer, shared_nv12::READY, &offer[..8]);

        // First feedback/pixels arrive only after READY; the first sample
        // is already V2. Keep one Wide lease across every handoff.
        peer.read_exact(&mut feedback).unwrap();
        assert_eq!(&feedback[..2], &[2, OC_ROLE_WIDE as u8]);
        // Hold *all* the other slots on the first switch, including beyond its deadline.
        peer.read_exact(&mut tag).unwrap();
        assert_eq!(tag, [shared_nv12::FRAME]);
        let held = wire_read::<28>(&mut peer);
        let held_slot = read_u32_le(&held, 16);
        let mut held_pixels = vec![0; n];
        arena_file.read_exact_at(&mut held_pixels, u64::from(held_slot) * n as u64).unwrap();
        let mut releases = Vec::new();
        for _ in 1..shared_nv12::SLOTS {
            peer.read_exact(&mut tag).unwrap();
            assert_eq!(tag, [shared_nv12::FRAME]);
            let body = wire_read::<28>(&mut peer);
            push_ext(&mut releases, shared_nv12::RELEASE, &body[..20]);
        }
        let mut current = OC_ROLE_WIDE;
        for role in [OC_ROLE_ULTRAWIDE, OC_ROLE_TELE3, OC_ROLE_TELE5, OC_ROLE_FRONT, OC_ROLE_WIDE] {
            wire_send(&mut peer, OP_SELECT_ROLE, &[role as u8]);
            if role == OC_ROLE_ULTRAWIDE {
                std::thread::sleep(FIRST_FRAME_WAIT + Duration::from_millis(350));
                peer.write_all(&releases).unwrap();
            }
            let deadline = Instant::now() + Duration::from_secs(6);
            loop {
                assert!(Instant::now() < deadline, "no role {role} V2 frame");
                peer.read_exact(&mut tag).unwrap();
                if tag == [2] {
                    peer.read_exact(&mut feedback[1..]).unwrap();
                    current = u32::from(feedback[1]);
                    continue;
                }
                assert_eq!(tag, [shared_nv12::FRAME], "role {role} silently reverted to inline video");
                let body = wire_read::<28>(&mut peer);
                assert_eq!(&body[..8], &offer[..8]);
                assert_ne!(read_u32_le(&body, 16), held_slot);
                wire_send(&mut peer, shared_nv12::RELEASE, &body[..20]);
                if current == role {
                    break;
                }
            }
        }
        let mut after = vec![0; n];
        arena_file.read_exact_at(&mut after, u64::from(held_slot) * n as u64).unwrap();
        assert!(after == held_pixels, "old lens lease was corrupted");
        wire_send(&mut peer, shared_nv12::RELEASE, &held[..20]);
        server.finish(peer);
    }

    #[test]
    fn strict_photo_fallback_still_is_shared_and_other_device_remains_inline() {
        use std::io::{Read, Write};
        for model in ["SM-S948B", "SM-S928B"] {
            let (mut peer, server) =
                paired_helper(Some(model), HelperOptions { allow_still: Some(|_| false), ..Default::default() });
            let strict = model.starts_with("SM-S948");
            if strict {
                peer.write_all(&[
                    MODE_FRONT,
                    CMD_NATIVE_LENS_ZOOM,
                    shared_nv12::DYNAMIC_REQUEST,
                    shared_nv12::STRICT_REQUEST,
                    CMD_OPTIONS_READY,
                ])
                .unwrap();
            } else {
                peer.write_all(&[MODE_FRONT, shared_nv12::DYNAMIC_REQUEST]).unwrap();
            }
            let header = wire_read::<16>(&mut peer);
            let n = shared_nv12::slot_bytes((read_u32_le(&header, 0), read_u32_le(&header, 4))).unwrap();
            let mut tag = [0];
            let rights = recv_with_fds(peer.as_fd(), &mut tag, 1, 0).unwrap();
            if strict {
                assert_eq!(tag, [shared_nv12::OFFER]);
                assert_eq!(rights.fds.len(), 1);
                let offer = wire_read::<16>(&mut peer);
                assert_eq!(read_u32_le(&offer, 8), n as u32);
                wire_send(&mut peer, shared_nv12::READY, &offer[..8]);
                peer.write_all(&[CMD_STILL]).unwrap();
                let mut saw_still = false;
                for _ in 0..16 {
                    peer.read_exact(&mut tag).unwrap();
                    assert!(matches!(tag[0], shared_nv12::FRAME | shared_nv12::STILL), "never inline NV12");
                    let body = wire_read::<28>(&mut peer);
                    assert_eq!(&body[..8], &offer[..8]);
                    wire_send(&mut peer, shared_nv12::RELEASE, &body[..20]);
                    if tag == [shared_nv12::STILL] {
                        saw_still = true;
                    } else if saw_still {
                        break;
                    }
                }
                assert!(saw_still);
                assert_eq!(tag, [shared_nv12::FRAME]);
            } else {
                assert!(rights.fds.is_empty());
                assert_eq!(tag, [0], "other models stay on V1");
            }
            server.finish(peer);
        }
    }

    #[test]
    fn shared_dynamic_rotated_padded_and_resized_pixels_equal_v1_and_preserve_uv() {
        let src = [1, 2, 3, 4, 99, 99, 5, 6, 7, 8, 99, 99, 11, 12, 13, 14, 99, 99];
        let mut reference = Vec::new();
        for (rotation, w, h) in [(0, 4, 2), (180, 4, 2), (90, 2, 4), (270, 2, 4), (180, 2, 2)] {
            let mut out = vec![0; (w * h * 3 / 2) as usize];
            assert!(nv12_pixels_resized(0, 4, 2, 6, rotation, w, h, &src, &mut out));
            assert!(pack_nv12_rotated_resized(0, 4, 4, 2, 6, rotation, w, h, &src, &mut reference));
            assert_eq!(&out[..], &reference[HEADER_LEN..]);
            if rotation == 180 && w == 4 {
                assert_eq!(out, [8, 7, 6, 5, 4, 3, 2, 1, 13, 14, 11, 12]);
            }
            assert!(!nv12_pixels_resized(0, 4, 2, 6, rotation, w, h, &src[..14], &mut out));
        }
    }

    #[test]
    fn unknown_pixel_format_is_not_photo_nv12_and_sends_nothing() {
        use std::io::Read;
        let (txfd, mut rx) = std::os::unix::net::UnixStream::pair().unwrap();
        rx.set_nonblocking(true).unwrap();
        let mut tx = StreamTx::new();
        tx.feedback = true;
        let frame =
            OcFrame { width: 2, height: 2, bytes: 6, stride: 2, format: 77, orientation: 90, ..Default::default() };
        for tag in [0, 1] {
            assert!(tx.send_frame(txfd.as_raw_fd(), &frame, tag, 100, (2, 2), 0).is_err());
            assert!(tx.prefix.is_empty());
            assert!(matches!(rx.read(&mut [0]),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
        }
    }

    #[test]
    fn video_rejects_disjoint_switch_and_restores_runtime_refusal_without_wrong_zoom() {
        use std::io::{Read, Write};
        // 720p30 and UHD60 exist on wide, not ultra. FHD30 exists on both
        // lenses in static metadata but this HAL refuses to configure ultra.
        // Old stream must stay/recover even for a group-only UHD mode.
        for (name, w, h, fps, mode_fails_in_hal) in [
            ("unsupported", 1280u32, 720u32, 30, false),
            ("refused", 1920, 1080, 30, true),
            ("unsupported-uhd", 3840, 2160, 60, false),
        ] {
            let live = Arc::new(AtomicU64::new(0));

            let spawns = Arc::new(AtomicU64::new(0));

            let controls: ControlLog = Arc::new(Mutex::new(Vec::new()));

            let (mut client, server) = paired_helper(
                None,
                HelperOptions {
                    spawns: spawns.clone(),
                    live: live.clone(),
                    controls_log: Some(controls.clone()),
                    fault: mode_fails_in_hal.then_some(TestLensFault::Refuse(OC_ROLE_ULTRAWIDE)),
                    ..Default::default()
                },
            );
            fixed_movie(&mut client, OC_ROLE_WIDE, (w, h, fps));
            let hdr = wire_read::<16>(&mut client);
            assert_eq!(&hdr[..], &[w.to_le_bytes(), h.to_le_bytes(), w.to_le_bytes(), h.to_le_bytes()].concat());
            let mut frame = vec![0; (w as usize) * (h as usize) * 3 / 2 + 8];
            first_inline(&mut client, &mut frame);
            let mut tag = [0];
            let mut ctrl = Vec::new();
            push_ext(&mut ctrl, OP_SELECT_ROLE, &[OC_ROLE_ULTRAWIDE as u8]);
            push_ext(&mut ctrl, OP_ZOOM, &4_000u32.to_le_bytes());
            client.write_all(&ctrl).unwrap();
            // A denial re-announces the actual physical role. Reading a complete next frame
            // proves the peer stayed usable, not merely that the helper PID survived.
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                assert!(Instant::now() < deadline, "no retained/restored feedback on {name}");
                client.read_exact(&mut tag).unwrap();
                if tag == [2] {
                    let rest = wire_read::<5>(&mut client);
                    assert_eq!(rest[0], OC_ROLE_WIDE as u8);
                    let fields = u32::from_le_bytes(rest[1..].try_into().unwrap());
                    assert_eq!((fields >> 12) & 15, 8 | OC_ROLE_ULTRAWIDE, "explicit refusal: {name}");
                    client.read_exact(&mut tag).unwrap();
                    assert_eq!(tag, [0]);
                    client.read_exact(&mut frame).unwrap();
                    break;
                }
                assert_eq!(tag, [0]);
                client.read_exact(&mut frame).unwrap();
            }
            assert!(
                !controls
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(role, c)| *role == OC_ROLE_WIDE && *c == CameraControl::ZoomRatio(4.0)),
                "rejected lens-relative zoom must not crop the retained wide stream"
            );
            server.finish(client);
            assert_eq!(live.load(Ordering::Acquire), 0);
            assert_eq!(spawns.load(Ordering::Acquire), 1);
        }
    }

    #[test]
    fn private_readiness_coalesces_burst_wakes_and_rearms_after_consume() {
        let make = || StreamNotify {
            frame_ready: AtomicBool::new(false),
            still_ready: AtomicBool::new(false),
            private_frame_notes: AtomicU64::new(0),
            private_frame_wakes: AtomicU64::new(0),
            state: Mutex::new(StateNotice::default()),
            wake_fd: new_eventfd().unwrap(),
        };
        let take_wakes = |n: &StreamNotify| {
            let mut count = 0u64;
            // SAFETY: read a live 8-byte counter into a live u64.
            assert_eq!(unsafe { libc::read(n.wake_fd.as_raw_fd(), (&raw mut count).cast(), 8) }, 8);
            count
        };
        let private = make();
        let legacy = make();
        for _ in 0..64 {
            private.note_frame(true);
            legacy.note_frame(false);
        }
        assert_eq!(take_wakes(&legacy), 64);
        assert_eq!(take_wakes(&private), 1);
        assert_eq!(private.private_frame_notes.load(Ordering::Relaxed), 64);
        assert_eq!(private.private_frame_wakes.load(Ordering::Relaxed), 1);
        assert!(private.frame_ready.swap(false, Ordering::AcqRel));
        private.note_frame(true);
        assert_eq!(take_wakes(&private), 1);
        assert!(private.frame_ready.load(Ordering::Acquire));
    }

    #[test]
    fn state_notice_keeps_error_and_ack_sequence_atomic() {
        use std::sync::Barrier;
        let notify = Arc::new(StreamNotify {
            frame_ready: AtomicBool::new(false),
            still_ready: AtomicBool::new(false),
            private_frame_notes: AtomicU64::new(0),
            private_frame_wakes: AtomicU64::new(0),
            state: Mutex::new(StateNotice::default()),
            wake_fd: new_eventfd().unwrap(),
        });
        let gate = Arc::new(Barrier::new(2));
        let worker_gate = gate.clone();
        let writer = notify.clone();
        let thread = std::thread::spawn(move || {
            for _ in 0..300 {
                writer.record_state(libc::ENOTSUP);
                worker_gate.wait();
            }
        });
        for seq in 1..=300 {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                let state = notify.take_state();
                if state.error != 0 {
                    assert_eq!(state.error, libc::ENOTSUP);
                    assert!(state.remote_error);
                    assert_eq!(state.seq, seq, "an error must never precede its State sequence");
                    break;
                }
                assert!(Instant::now() < deadline, "missing State notification");
                std::thread::yield_now();
            }
            gate.wait();
        }
        thread.join().unwrap();
        assert_eq!(notify.state().seq, 300);
        notify.inject_error(libc::EPROTO);
        let synthetic = notify.take_state();
        assert_eq!(synthetic.error, libc::EPROTO);
        assert_eq!(synthetic.seq, 300);
        assert!(!synthetic.remote_error);
    }

    #[test]
    fn shutter_delivers_its_photo_before_a_queued_physical_lens_switch() {
        use std::io::{Read, Write};

        let (mut client, server) = paired_helper(None, HelperOptions::default());
        let mut req = vec![MODE_BACK];
        push_ext(&mut req, OP_SET_SIZE, &[1280u32.to_le_bytes(), 720u32.to_le_bytes()].concat());
        req.push(CMD_FEEDBACK);
        client.write_all(&req).unwrap();
        let header = wire_read::<16>(&mut client);
        let dims: Vec<u32> = header.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
        assert!(dims[2] > dims[0], "must negotiate a dedicated still");
        let mut preview = vec![0; dims[0] as usize * dims[1] as usize * 3 / 2 + 8];
        let mut still = vec![0; dims[2] as usize * dims[3] as usize * 3 / 2 + 8];
        first_inline(&mut client, &mut preview);
        let mut tag = [0];

        let mut commands = vec![CMD_STILL];
        push_ext(&mut commands, OP_SELECT_ROLE, &[OC_ROLE_TELE5 as u8]);
        client.write_all(&commands).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_photo = false;
        loop {
            assert!(Instant::now() < deadline, "missing shutter or lens transition");
            client.read_exact(&mut tag).unwrap();
            match tag[0] {
                0 => client.read_exact(&mut preview).unwrap(),
                1 => {
                    client.read_exact(&mut still).unwrap();
                    saw_photo = true;
                }
                2 => {
                    let rest = wire_read::<5>(&mut client);
                    if rest[0] == OC_ROLE_TELE5 as u8 {
                        assert!(saw_photo, "a physical Start overtook the outstanding shutter");
                        break;
                    }
                }
                other => panic!("unexpected camera tag {other}"),
            }
        }
        server.finish(client);
    }

    #[test]
    fn coalescing_never_validates_selectors_after_a_pending_layout_change() {
        use CameraControl::ZoomRatio;
        let barrier = GuestCommand::SetSize(3840, 2160);
        let lens_a = GuestCommand::SelectRole(OC_ROLE_TELE3);
        let lens_b = GuestCommand::SelectRole(OC_ROLE_WIDE);
        let mut cmds =
            vec![barrier, lens_a, GuestCommand::Control(ZoomRatio(1.0)), lens_b, GuestCommand::Control(ZoomRatio(1.0))];
        let old = cmds.clone();
        // Both advertised at the old resolution, but the requested new
        // resolution only supports Wide. Validate after consuming SetSize.
        coalesce_lens_bursts(&mut cmds, |_| true);
        assert_eq!(cmds, old, "future mode's selectors must not be prematurely collapsed");
        cmds.remove(0);
        let new = cmds.clone();
        coalesce_lens_bursts(&mut cmds, |role| role == OC_ROLE_WIDE);
        assert_eq!(cmds, new, "the now-invalid selector remains a barrier");
    }

    #[test]
    fn queued_selector_survives_refused_inflight_start_without_poisoning_the_next_role() {
        use std::io::{Read, Write};

        let live = Arc::new(AtomicU64::new(0));

        let (mut client, server) = paired_helper(
            None,
            HelperOptions {
                live: live.clone(),
                fault: Some(TestLensFault::Refuse(OC_ROLE_ULTRAWIDE)),
                ..Default::default()
            },
        );
        fixed_movie(&mut client, OC_ROLE_WIDE, (1920, 1080, 30));
        client.read_exact(&mut [0; 16]).unwrap();
        let mut frame = vec![0; 1920 * 1080 * 3 / 2 + 8];
        first_inline(&mut client, &mut frame);

        // Bare selectors are not a coalescible lens+zoom burst; the first must
        // actually be refused, without applying its error to the second Start.
        let mut switches = Vec::new();
        push_ext(&mut switches, OP_SELECT_ROLE, &[OC_ROLE_ULTRAWIDE as u8]);
        push_ext(&mut switches, OP_SELECT_ROLE, &[OC_ROLE_TELE5 as u8]);
        client.write_all(&switches).unwrap();
        preview_after_feedback(&mut client, &mut frame[8..], OC_ROLE_TELE5, 5, |rest| {
            assert_ne!(rest[0], OC_ROLE_ULTRAWIDE as u8, "refused lens must never be published");
        });
        server.finish(client);
        assert_eq!(live.load(Ordering::Acquire), 0);
    }

    #[test]
    fn late_profiled_tuple_before_ack_does_not_publish_the_old_header() {
        use std::io::Write;

        let gate = Arc::new((AtomicBool::new(false), AtomicBool::new(false)));

        let (mut client, server) =
            paired_helper(None, HelperOptions { first_start_gate: Some(gate.clone()), ..Default::default() });
        fixed_movie(&mut client, OC_ROLE_WIDE, (1280, 720, 30));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !gate.0.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "initial Start was not received");
            std::thread::sleep(Duration::from_millis(1));
        }
        client.write_all(&profiled_start(OC_ROLE_WIDE, 1920, 1080, 30)).unwrap();
        // Leave the first Start in flight long enough for the host's real parser
        // to queue the second tuple, with old camera frame events already waiting.
        std::thread::sleep(Duration::from_millis(100));
        gate.1.store(true, Ordering::Release);
        let header = wire_read::<16>(&mut client);
        assert_eq!(
            &header[..],
            &[1920u32.to_le_bytes(), 1080u32.to_le_bytes(), 1920u32.to_le_bytes(), 1080u32.to_le_bytes()].concat()
        );
        server.finish(client);
    }

    #[test]
    fn shutter_on_acknowledged_silent_lens_survives_rollback_and_pairs_once() {
        use std::io::{Read, Write};

        let starts = Arc::new(Mutex::new(Vec::new()));

        let (mut peer, server) = paired_helper(
            None,
            HelperOptions {
                raw_starts: Some(starts.clone()),
                fault: Some(TestLensFault::Silent(OC_ROLE_ULTRAWIDE)),
                ..Default::default()
            },
        );
        let (w, h) = (1920, 1080);
        let mut request = vec![MODE_BACK];
        request.extend(profiled_start(OC_ROLE_WIDE, w, h, 30));
        peer.write_all(&request).unwrap();
        wire_read::<16>(&mut peer);
        let mut feedback = [0; 6];
        peer.read_exact(&mut feedback).unwrap();
        assert_eq!(&feedback[..2], &[2, OC_ROLE_WIDE as u8]);
        let mut pixels = vec![0; (w * h * 3 / 2) as usize];
        let first = wire_read::<9>(&mut peer);
        assert_eq!(first[0], 0);
        peer.read_exact(&mut pixels).unwrap();

        let mut commands = Vec::new();
        push_ext(&mut commands, OP_SELECT_ROLE, &[OC_ROLE_ULTRAWIDE as u8]);
        commands.push(CMD_STILL);
        peer.write_all(&commands).unwrap();
        let mut last_movie = None;
        let mut stills = 0;
        let mut following = 0;
        let mut movie_pixels = vec![0; pixels.len()];
        let until = Instant::now() + Duration::from_secs(6);
        while following < 2 {
            assert!(Instant::now() < until, "shutter or movie not delivered after rollback");
            let mut tag = [0];
            peer.read_exact(&mut tag).unwrap();
            if tag == [2] {
                peer.read_exact(&mut feedback[1..]).unwrap();
                assert_eq!(feedback[1], OC_ROLE_WIDE as u8, "never publish the silent lens");
                continue;
            }
            let pts = wire_read::<8>(&mut peer);
            match tag[0] {
                0 => {
                    peer.read_exact(&mut movie_pixels).unwrap();
                    last_movie = Some(pts);
                    if stills > 0 {
                        following += 1;
                    }
                }
                1 => {
                    peer.read_exact(&mut pixels).unwrap();
                    assert_eq!(Some(pts), last_movie);
                    assert_eq!(pixels.as_slice(), movie_pixels.as_slice(), "snapshot must keep the movie sample");
                    stills += 1;
                    assert_eq!(stills, 1);
                }
                t => panic!("unexpected tag {t}"),
            }
        }
        assert_eq!(starts.lock().unwrap().len(), 3, "Wide → silent Ultra → restored Wide");
        server.finish(peer);
    }

    #[test]
    fn acknowledged_rollback_without_pixels_closes_the_peer_and_reaps_helper() {
        use std::io::Read;

        let gate = Arc::new(AtomicBool::new(true));

        let live = Arc::new(AtomicU64::new(0));

        let (mut client, server) = paired_helper(
            None,
            HelperOptions {
                live: live.clone(),
                frame_gate: Some(gate.clone()),
                fault: Some(TestLensFault::Refuse(OC_ROLE_ULTRAWIDE)),
                ..Default::default()
            },
        );
        fixed_movie(&mut client, OC_ROLE_WIDE, (1920, 1080, 30));
        client.read_exact(&mut [0; 16]).unwrap();
        let mut frame = vec![0; 1920 * 1080 * 3 / 2 + 8];
        first_inline(&mut client, &mut frame);

        // No further frame notifications, even after the helper ACKs restoring Wide.
        gate.store(false, Ordering::Release);
        wire_send(&mut client, OP_SELECT_ROLE, &[OC_ROLE_ULTRAWIDE as u8]);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "acknowledged but silent restoration wedged the peer");
            match client.read(&mut frame) {
                Ok(0) => break,
                Ok(_) => {} // drain real pixels which were sent before the selector
                Err(err) => panic!("restoration did not terminate the peer cleanly: {err}"),
            }
        }
        server.finish(client);
        assert_eq!(live.load(Ordering::Acquire), 0);
    }

    #[test]
    fn fixed_video_visits_each_physical_role_and_snapshot_keeps_the_movie_sample() {
        use std::io::{Read, Write};

        let (mut client, server) = paired_helper(None, HelperOptions::default());
        let (w, h) = (1920u32, 1080u32);
        let mut start = vec![MODE_BACK];
        start.extend(profiled_start(OC_ROLE_WIDE, w, h, 30));
        // An older guest may append its previous Photo hint to the atomic movie Start.
        push_ext(&mut start, OP_SET_FPS, &24u32.to_le_bytes());
        client.write_all(&start).unwrap();
        let header = wire_read::<16>(&mut client);
        assert_eq!(&header[..], &[w.to_le_bytes(), h.to_le_bytes(), w.to_le_bytes(), h.to_le_bytes()].concat());
        // A later hint packet cannot tear down the same already-streaming movie either.
        wire_send(&mut client, OP_SET_FPS, &24u32.to_le_bytes());
        let mut pixels = vec![0; w as usize * h as usize * 3 / 2];
        for (step, role) in
            [OC_ROLE_WIDE, OC_ROLE_ULTRAWIDE, OC_ROLE_TELE3, OC_ROLE_TELE5, OC_ROLE_FRONT].into_iter().enumerate()
        {
            if step != 0 {
                wire_send(&mut client, OP_SELECT_ROLE, &[role as u8]);
            }
            preview_after_feedback(&mut client, &mut pixels, role, 6, |_| {});
        }
        client.write_all(&[CMD_STILL]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut last_movie_pts = None;
        loop {
            assert!(Instant::now() < deadline, "snapshot not delivered");
            let mut tag = [0];
            client.read_exact(&mut tag).unwrap();
            if tag == [2] {
                wire_read::<5>(&mut client);
                continue;
            }
            let pts = wire_read::<8>(&mut client);
            client.read_exact(&mut pixels).unwrap();
            match tag[0] {
                0 => last_movie_pts = Some(pts),
                1 => {
                    assert_eq!(last_movie_pts, Some(pts));
                    break;
                }
                other => panic!("bad tag {other}"),
            }
        }
        server.finish(client);
    }

    #[test]
    fn legacy_photo_with_fixed_ae_hint_keeps_4_3_and_its_dedicated_still() {
        use std::io::Write;

        let (mut client, server) = paired_helper(None, HelperOptions::default());
        let mut req = vec![MODE_BACK];
        // A non-profiled guest may send equal Fig Min/Max FPS during Photo.
        // Its ordinary 4:3 preview isn't in the fixed-video capability bitmap.
        push_ext(&mut req, OP_SET_SIZE, &[1440u32.to_le_bytes(), 1080u32.to_le_bytes()].concat());
        push_ext(&mut req, OP_SET_FPS, &30u32.to_le_bytes());
        client.write_all(&req).unwrap();
        let hdr = wire_read::<16>(&mut client);
        let dims: Vec<u32> = hdr.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
        assert_eq!(&dims[..2], &[1440, 1080]);
        assert!(
            dims[2] > dims[0] && dims[3] > dims[1],
            "real dedicated still, not a snapshot of the smaller preview: {dims:?}"
        );
        server.finish(client);
    }

    #[test]
    fn fixed_start_refuses_false_hal_ack_without_sending_dimensions() {
        use std::io::Read;

        let (mut client, server) =
            paired_helper(None, HelperOptions { state_override: Some((640, 480, 24)), ..Default::default() });
        fixed_movie(&mut client, OC_ROLE_WIDE, (1280, 720, 30));
        let mut one = [0; 1];
        assert_eq!(client.read(&mut one).unwrap(), 0, "must not advertise the fallback as 720p30");
        server.finish(client);
    }

    #[test]
    fn set_size_and_fps_commands_preserve_requested_modes_without_truncation() {
        let high_frame_bytes = 3840u32 * 2160 * 3 / 2;
        assert!(high_frame_bytes <= CAM_HELPER_PREVIEW_BYTES_MAX);
        for (width, height) in [(1280u32, 720u32), (1920, 1080), (3840, 2160)] {
            for fps in [24u32, 30, 60] {
                let mut commands = Vec::new();
                push_ext(&mut commands, OP_SET_SIZE, &[width.to_le_bytes(), height.to_le_bytes()].concat());
                push_ext(&mut commands, OP_SET_FPS, &fps.to_le_bytes());
                let mut parser = ControlStreamParser::default();
                let mut parsed = Vec::new();
                for byte in commands {
                    parser.feed(&[byte], &mut parsed).unwrap();
                }
                assert_eq!(parsed, [GuestCommand::SetSize(width, height), GuestCommand::SetFps(fps)]);
            }
        }
        let mut unsupported_legacy = Vec::new();
        push_ext(&mut unsupported_legacy, OP_SET_FPS, &120u32.to_le_bytes());
        assert!(ControlStreamParser::default().feed(&unsupported_legacy, &mut Vec::new()).is_err());
        let odd_size = [3841u32.to_le_bytes(), 2160u32.to_le_bytes()].concat();
        assert!(decode_extended_command(OP_SET_SIZE, &odd_size).is_none());
        let too_tall = [3840u32.to_le_bytes(), 2162u32.to_le_bytes()].concat();
        assert!(decode_extended_command(OP_SET_SIZE, &too_tall).is_none());

        for fps in [24_u32, 30, 60, 120] {
            assert_eq!(decode_extended_command(OP_SET_FPS, &fps.to_le_bytes()), Some(GuestCommand::SetFps(fps)));
        }
        assert!(decode_extended_command(OP_SET_FPS, &25u32.to_le_bytes()).is_none());
    }

    fn group_start_prefix(marker: u8, milli: u32) -> Vec<u8> {
        let mut wire = vec![CMD_NATIVE_LENS_ZOOM, marker];
        for k in (0..GROUP_ZOOM_DIGITS).rev() {
            wire.push(GROUP_DIGIT_BASE + ((milli >> (k * 2)) & 3) as u8);
        }
        wire
    }

    #[test]
    fn photo_immediate_zoom_does_not_double_step_at_a_nearby_preview() {
        let t = Instant::now();
        let mut p = PhotoZoomPacer { credit: Some(30), last_issued: Some(t), immediate: true };
        assert!(!p.ready(30, true, t + Duration::from_millis(1)));
        assert!(!p.ready(30, false, t + Duration::from_millis(32)));
        assert!(p.ready(30, true, t + Duration::from_millis(34)));
        p.immediate = false;
        assert!(p.ready(30, true, t + Duration::from_millis(32)), "steady frame pacing stays unmodified");
        assert!(!p.ready(30, false, t + Duration::from_millis(32)));
    }

    #[test]
    fn s26_video_zoom_endpoint_debounce_is_bounded_and_latest_wins() {
        let now = Instant::now();
        let deadline = now + Duration::from_millis(220);
        for sequence in [&[4973, 4976][..], &[4961, 4966, 4973, 4979][..]] {
            let mut hold = None;
            for (i, &z) in sequence.iter().enumerate() {
                hold = video_zoom_endpoint_hold(Some(5.0), z, hold, now + Duration::from_millis(i as u64 * 30));
                assert_eq!(hold, Some(deadline), "later samples must not extend the initial hold");
            }
            assert_eq!(video_zoom_endpoint_hold(Some(5.0), 5000, hold, now + Duration::from_millis(205)), None);
            assert_eq!(video_zoom_endpoint_hold(Some(5.0), 4750, hold, now + Duration::from_millis(10)), None);
        }
        let hold = video_zoom_endpoint_hold(Some(5.0), 4980, None, now).unwrap();
        assert_eq!(hold, deadline);
        assert!(now + Duration::from_millis(219) < hold);
        assert!(now + Duration::from_millis(220) >= hold);
        assert_eq!(group_zoom_step(5000, 4980, 60), 4980);
        assert_eq!(video_zoom_endpoint_hold(Some(4.95), 4980, None, now), None); // approaching 5x
        assert_eq!(video_zoom_endpoint_hold(Some(5.0), 4949, Some(deadline), now), None);
        assert_eq!(video_zoom_endpoint_hold(Some(5.0), 4950, None, now), Some(deadline));
    }

    #[test]
    fn logical_zoom_step_is_bounded_monotonic_and_converges_after_retarget() {
        for fps in [24, 30, 60, 120] {
            for (initial, target) in [(600, 5000), (5000, 600), (1000, 600), (600, 1000), (1200, 1201)] {
                let mut cur = initial;
                let max_frames = fps * 2;
                let mut steps = 0;
                while cur != target {
                    let next = group_zoom_step(cur, target, fps);
                    assert!(next.abs_diff(target) < cur.abs_diff(target));
                    assert!((cur.min(target)..=cur.max(target)).contains(&next));
                    assert!(next.abs_diff(cur) <= ((cur * 3).div_ceil(fps)).max(1));
                    cur = next;
                    steps += 1;
                    assert!(steps <= max_frames);
                }
                let reversed = group_zoom_step(cur, initial, fps);
                assert!((initial.min(cur)..=initial.max(cur)).contains(&reversed));
            }
        }
    }

    #[test]
    fn applied_zoom_option_is_scoped_to_an_atomic_logical_feedback_start() {
        let mut wire = group_start_prefix(CMD_LOGICAL_GROUP_AT, 1000);
        wire.extend([CMD_FEEDBACK, CMD_APPLIED_ZOOM, CMD_OPTIONS_READY]);
        let mut out = Vec::new();
        let mut p = ControlStreamParser::default();
        for &b in &wire[..wire.len() - 1] {
            p.feed(&[b], &mut out).unwrap();
            assert!(out.is_empty());
        }
        p.feed(&[CMD_OPTIONS_READY], &mut out).unwrap();
        assert!(matches!(&out[..], [GuestCommand::NativeStart(NativeStart { applied_zoom: true, .. })]));
        for body in [
            [CMD_NATIVE_LENS_ZOOM, CMD_APPLIED_ZOOM, CMD_OPTIONS_READY],
            [CMD_NATIVE_LENS_ZOOM, CMD_APPLIED_ZOOM, CMD_APPLIED_ZOOM],
        ] {
            let mut out = Vec::new();
            assert!(ControlStreamParser::default().feed(&body, &mut out).is_err());
            assert!(out.is_empty());
        }
    }

    #[test]
    fn logical_initial_zoom_is_atomic_bounded_and_fragmentable() {
        for n in [600u32, 1000, 1375, 2488, 3000, 5000] {
            let mut wire = group_start_prefix(CMD_LOGICAL_GROUP_AT, n);
            wire.push(CMD_OPTIONS_READY);
            let mut p = ControlStreamParser::default();
            let mut out = Vec::new();
            for &b in &wire[..wire.len() - 1] {
                p.feed(&[b], &mut out).unwrap();
                assert!(out.is_empty());
            }
            p.feed(&[CMD_OPTIONS_READY], &mut out).unwrap();
            assert_eq!(
                out,
                [GuestCommand::NativeStart(NativeStart {
                    logical: true,
                    initial_group_zoom: Some(n),
                    ..Default::default()
                })]
            );
        }
        for body in [vec![12; 7], vec![15; 7], vec![12, 6], vec![12, OP_SELECT_ROLE]] {
            let mut wire = vec![CMD_NATIVE_LENS_ZOOM, CMD_LOGICAL_GROUP_AT];
            wire.extend(body);
            let mut out = Vec::new();
            assert!(ControlStreamParser::default().feed(&wire, &mut out).is_err());
            assert!(out.is_empty());
        }
    }

    #[test]
    fn exact_highres_selection_is_atomic_with_size_specific_zoom() {
        let mut bytes = group_start_prefix(CMD_PHOTO_GROUP_AT, 1000);
        bytes.extend([
            CMD_FEEDBACK,
            CMD_APPLIED_ZOOM,
            shared_nv12::DYNAMIC_REQUEST,
            shared_nv12::PHOTO_REQUEST,
            shared_nv12::STRICT_REQUEST,
        ]);
        push_ext(&mut bytes, OP_SELECT_ROLE, &[OC_ROLE_WIDE as u8]);
        push_ext(&mut bytes, OP_HIGHRES_PHOTO, &[1]);
        bytes.push(CMD_OPTIONS_READY);
        let mut parser = ControlStreamParser::default();
        let mut out = Vec::new();
        for b in bytes {
            parser.feed(&[b], &mut out).unwrap();
        }
        assert!(matches!(out.as_slice(), [GuestCommand::NativeStart(NativeStart { highres: Some((5712, 4284)), .. })]));
        assert!(ControlStreamParser::default().feed(&[OP_HIGHRES_PHOTO, 1, 1], &mut Vec::new()).is_err());
        for (code, role, zoom, accepted) in [
            (1, OC_ROLE_ULTRAWIDE, 600, true),
            (1, OC_ROLE_TELE3, 3000, true),
            (1, OC_ROLE_TELE5, 5000, true),
            (1, OC_ROLE_FRONT, 1000, false),
            (2, OC_ROLE_WIDE, 1000, true),
            (2, OC_ROLE_WIDE, 3000, false),
            (2, OC_ROLE_TELE3, 3000, false),
        ] {
            let mut bytes = group_start_prefix(CMD_PHOTO_GROUP_AT, zoom);
            bytes.extend([
                CMD_FEEDBACK,
                CMD_APPLIED_ZOOM,
                shared_nv12::DYNAMIC_REQUEST,
                shared_nv12::PHOTO_REQUEST,
                shared_nv12::STRICT_REQUEST,
            ]);
            push_ext(&mut bytes, OP_SELECT_ROLE, &[role as u8]);
            push_ext(&mut bytes, OP_HIGHRES_PHOTO, &[code]);
            bytes.push(CMD_OPTIONS_READY);
            assert_eq!(ControlStreamParser::default().feed(&bytes, &mut Vec::new()).is_ok(), accepted);
        }
    }

    #[test]
    fn strict_nv12_requires_confirmed_v2_and_refuses_v1_decline() {
        let mut tx = StreamTx::new();
        tx.shared_required = true;
        let frame = OcFrame {
            width: 2,
            height: 2,
            stride: 2,
            bytes: 6,
            format: onecamera::proto::OC_FMT_NV12,
            ..Default::default()
        };
        assert!(tx.offer_shared(-1, 5).is_err());
        assert!(tx.shared.is_none());
        for tag in [0, 1] {
            assert!(tx.send_image(-1, &frame, tag, 1, (2, 2), 0).is_err());
            assert!(tx.send_frame(-1, &frame, tag, 1, (2, 2), 0).is_err());
        }
        tx.shared = Some(shared_nv12::Arena::create(shared_nv12::slot_bytes((320, 240)).unwrap()).unwrap());
        assert!(tx.confirm_shared(0).is_err());
        assert!(!tx.shared.as_ref().unwrap().active());
        assert!(tx.shared_blocked());
    }

    #[test]
    fn private_guest_start_is_explicit_and_requires_complete_atomic_framing() {
        let n = 3000u32;
        let mut wire = group_start_prefix(CMD_PRIVATE_GROUP_AT, n);
        push_ext(&mut wire, OP_SET_SIZE, &[3840u32.to_le_bytes(), 2160u32.to_le_bytes()].concat());
        push_ext(&mut wire, OP_SET_FPS, &60u32.to_le_bytes());
        let mut incomplete = wire.clone();
        incomplete.push(CMD_OPTIONS_READY);
        assert!(ControlStreamParser::default().feed(&incomplete, &mut Vec::new()).is_err());
        // The regressed guest's ordinary helper appended RAW even when opting into PRIVATE.
        // Keep this invalid: do not salvage a malformed request as another camera lane.
        let mut with_raw = wire.clone();
        with_raw.extend([CMD_RAW_STILL, CMD_FEEDBACK, shared_nv12::DYNAMIC_REQUEST, CMD_OPTIONS_READY]);
        let mut commands = Vec::new();
        assert!(ControlStreamParser::default().feed(&with_raw, &mut commands).is_err());
        assert!(commands.is_empty());
        assert!(ControlStreamParser::default().feed(&[CMD_PRIVATE_GROUP_AT], &mut commands).is_err());
        wire.extend([CMD_FEEDBACK, CMD_OPTIONS_READY]);
        let mut actual = Vec::new();
        // Fragmented input cannot expose a physical prefix; only complete option11 becomes a private start.
        let mut p = ControlStreamParser::default();
        for b in wire {
            p.feed(&[b], &mut actual).unwrap();
        }
        assert_eq!(
            actual,
            [GuestCommand::NativeStart(NativeStart {
                size: Some((3840, 2160)),
                fps: Some(60),
                feedback: true,
                logical: true,
                private: true,
                initial_group_zoom: Some(n),
                ..Default::default()
            })]
        );
    }

    #[test]
    fn retired_companion_marker_is_valid_only_in_legacy_exact_atomic_private_uhd60_start() {
        let make = |w: u32, h: u32, fps: u32, private: bool, dynamic: bool, duplicate: bool| {
            let mut wire = group_start_prefix(if private { CMD_PRIVATE_GROUP_AT } else { CMD_LOGICAL_GROUP_AT }, 1000);
            push_ext(&mut wire, OP_SET_SIZE, &[w.to_le_bytes(), h.to_le_bytes()].concat());
            push_ext(&mut wire, OP_SET_FPS, &fps.to_le_bytes());
            wire.push(CMD_FEEDBACK);
            if dynamic {
                wire.push(shared_nv12::DYNAMIC_REQUEST);
            }
            wire.push(shared_nv12::RETIRED_COMPANION_REQUEST);
            if duplicate {
                wire.push(shared_nv12::RETIRED_COMPANION_REQUEST);
            }
            wire.push(CMD_OPTIONS_READY);
            wire
        };
        let valid = make(3840, 2160, 60, true, true, false);
        let mut parser = ControlStreamParser::default();
        let mut out = Vec::new();
        for &byte in &valid[..valid.len() - 1] {
            parser.feed(&[byte], &mut out).unwrap();
            assert!(out.is_empty());
        }
        parser.feed(&[CMD_OPTIONS_READY], &mut out).unwrap();
        assert!(matches!(&out[..], [GuestCommand::NativeStart(NativeStart { private: true, .. })]));
        for invalid in [
            make(3840, 2160, 60, true, false, false),
            make(3840, 2160, 60, true, true, true),
            make(3840, 2160, 30, true, true, false),
            make(1920, 1080, 60, true, true, false),
            make(3840, 2160, 60, false, true, false),
            vec![shared_nv12::RETIRED_COMPANION_REQUEST],
        ] {
            let mut out = Vec::new();
            assert!(ControlStreamParser::default().feed(&invalid, &mut out).is_err());
            assert!(out.is_empty());
        }
        // A previous transaction's dynamic marker is not this start's proof.
        out.clear();
        assert!(parser.feed(&make(3840, 2160, 60, true, false, false), &mut out).is_err());
        assert!(out.is_empty());
    }

    #[test]
    fn logical_video_offer_is_scoped_and_zoom_uses_its_own_wire_axis() {
        let mut p = ControlStreamParser::default();
        let mut cmds = Vec::new();
        for b in [
            CMD_LOGICAL_GROUP,
            CMD_NATIVE_LENS_ZOOM,
            CMD_LOGICAL_GROUP,
            CMD_OPTIONS_READY,
            CMD_NATIVE_LENS_ZOOM,
            CMD_OPTIONS_READY,
        ] {
            p.feed(&[b], &mut cmds).unwrap();
        }
        assert_eq!(
            cmds,
            [
                GuestCommand::NativeStart(NativeStart { logical: true, ..Default::default() }),
                GuestCommand::NativeStart(NativeStart::default())
            ]
        );
        let mut wire = Vec::new();
        for z in [600u32, 3125, 5000] {
            push_ext(&mut wire, OP_GROUP_ZOOM, &z.to_le_bytes());
        }
        p.feed(&wire, &mut cmds).unwrap();
        assert_eq!(cmds.len(), 3);
        assert_eq!(cmds[2], GuestCommand::GroupZoom(5000));
        for invalid in [0u32, 599, 5001, u32::MAX] {
            assert_eq!(decode_extended_command(OP_GROUP_ZOOM, &invalid.to_le_bytes()), None);
        }
        assert_eq!(
            decode_extended_command(OP_ZOOM, &3125u32.to_le_bytes()),
            Some(GuestCommand::Control(CameraControl::ZoomRatio(3.125)))
        );
    }

    #[test]
    fn control_stream_parser_handles_legacy_extended_fragmented() {
        let mut stream = Vec::new();
        stream.push(1u8); // legacy still
        push_ext(&mut stream, OP_SELECT_ROLE, &[OC_ROLE_ULTRAWIDE as u8]);
        push_ext(&mut stream, OP_SET_SIZE, &[3840u32.to_le_bytes(), 2160u32.to_le_bytes()].concat());
        push_ext(&mut stream, OP_SET_FPS, &60u32.to_le_bytes());
        push_ext(&mut stream, OP_AF_MODE, &[1]);
        push_ext(&mut stream, OP_AF_TRIGGER, &[1]);
        let mut reg = Vec::new();
        for v in [4000i32, 2000, 6000, 4000, 1000] {
            reg.extend_from_slice(&v.to_le_bytes());
        }
        push_ext(&mut stream, OP_AF_REGION, &reg);
        push_ext(&mut stream, OP_FOCUS_DISTANCE, &2.5f32.to_le_bytes());
        push_ext(&mut stream, OP_FOCUS_POSITION, &0.6f32.to_le_bytes());
        assert!(decode_extended_command(OP_FOCUS_POSITION, &f32::NAN.to_le_bytes()).is_none());
        assert!(decode_extended_command(OP_FOCUS_POSITION, &1.25f32.to_le_bytes()).is_none());
        push_ext(&mut stream, OP_AE_MODE, &[1]);
        push_ext(&mut stream, OP_AE_LOCK, &[1]);
        push_ext(&mut stream, OP_AE_BIAS, &(-1250i32).to_le_bytes());
        push_ext(&mut stream, OP_AE_REGION, &reg);
        push_ext(&mut stream, OP_ISO, &800i32.to_le_bytes());
        push_ext(&mut stream, OP_EXPOSURE_DURATION, &16_666_666i64.to_le_bytes());
        push_ext(&mut stream, OP_ZOOM, &3250u32.to_le_bytes());
        push_ext(&mut stream, OP_FLASH_MODE, &[2]);
        push_ext(&mut stream, OP_TORCH_LEVEL, &750u32.to_le_bytes());
        push_ext(&mut stream, OP_RESET_CONTROLS, &[]);
        stream.push(1u8); // trailing legacy still

        let region = MeteringRegion { x0: 4000, y0: 2000, x1: 6000, y1: 4000, weight: 1000 };
        let expected = vec![
            GuestCommand::Still,
            GuestCommand::SelectRole(OC_ROLE_ULTRAWIDE),
            GuestCommand::SetSize(3840, 2160),
            GuestCommand::SetFps(60),
            GuestCommand::Control(CameraControl::AfMode(1)),
            GuestCommand::Control(CameraControl::AfTrigger(1)),
            GuestCommand::Control(CameraControl::AfRegion(region)),
            GuestCommand::Control(CameraControl::FocusDistance(2.5)),
            GuestCommand::Control(CameraControl::FocusPosition(0.6)),
            GuestCommand::Control(CameraControl::AeMode(1)),
            GuestCommand::Control(CameraControl::AeLock(true)),
            GuestCommand::Control(CameraControl::AeBiasMilliEv(-1250)),
            GuestCommand::Control(CameraControl::AeRegion(region)),
            GuestCommand::Control(CameraControl::Iso(800)),
            GuestCommand::Control(CameraControl::ExposureDurationNs(16_666_666)),
            GuestCommand::Control(CameraControl::ZoomRatio(3.25)),
            GuestCommand::Control(CameraControl::FlashMode(2)),
            GuestCommand::Torch(750),
            GuestCommand::Control(CameraControl::Reset),
            GuestCommand::Still,
        ];

        // Coalesced delivery.
        let mut p1 = ControlStreamParser::default();
        let mut out1 = Vec::new();
        p1.feed(&stream, &mut out1).unwrap();
        assert_eq!(out1, expected);

        // Byte-by-byte fragmented delivery.
        let mut p2 = ControlStreamParser::default();
        let mut out2 = Vec::new();
        for &b in &stream {
            p2.feed(&[b], &mut out2).unwrap();
        }
        assert_eq!(out2, expected);
    }

    #[test]
    fn pending_zoom_ramps_keep_the_last_ratio_on_each_side_of_a_shutter_or_lens_change() {
        use CameraControl::ZoomRatio;
        let mut wire = Vec::new();
        push_ext(&mut wire, OP_ZOOM, &1250u32.to_le_bytes());
        push_ext(&mut wire, OP_ZOOM, &1500u32.to_le_bytes());
        wire.push(CMD_STILL);
        push_ext(&mut wire, OP_ZOOM, &2000u32.to_le_bytes());
        push_ext(&mut wire, OP_SELECT_ROLE, &[OC_ROLE_TELE3 as u8]);
        push_ext(&mut wire, OP_ZOOM, &1100u32.to_le_bytes());
        push_ext(&mut wire, OP_ZOOM, &1200u32.to_le_bytes());
        let mut parser = ControlStreamParser::default();
        let mut commands = Vec::new();
        for bytes in wire.chunks(5) {
            parser.feed(bytes, &mut commands).unwrap();
        }
        assert_eq!(
            commands,
            [
                GuestCommand::Control(ZoomRatio(1.5)),
                GuestCommand::Still,
                GuestCommand::Control(ZoomRatio(2.0)),
                GuestCommand::SelectRole(OC_ROLE_TELE3),
                GuestCommand::Control(ZoomRatio(1.2)),
            ]
        );
        assert_eq!(routed_control(ZoomRatio(120.0), 1.0), ZoomRatio(100.0));
        assert_eq!(routed_control(ZoomRatio(0.1), 1.0), ZoomRatio(0.5));
    }

    #[test]
    fn rapid_lens_bursts_keep_shutter_and_other_control_boundaries() {
        use CameraControl::ZoomRatio;
        let cam = |role| OcCamera { role, facing: OC_FACING_BACK as u32, ..Default::default() };
        let cameras = [cam(OC_ROLE_WIDE), cam(OC_ROLE_TELE3), cam(OC_ROLE_TELE5)];
        let mut commands = vec![
            GuestCommand::SelectRole(OC_ROLE_WIDE),
            GuestCommand::Control(ZoomRatio(2.0)),
            GuestCommand::SelectRole(OC_ROLE_TELE3),
            GuestCommand::Control(ZoomRatio(1.0)),
            GuestCommand::SelectRole(OC_ROLE_TELE5),
            GuestCommand::Control(ZoomRatio(1.6)),
            GuestCommand::Still,
            GuestCommand::SelectRole(OC_ROLE_TELE3),
            GuestCommand::Control(ZoomRatio(1.0)),
            GuestCommand::Control(CameraControl::AfTrigger(1)),
            GuestCommand::SelectRole(OC_ROLE_TELE5),
            GuestCommand::Control(ZoomRatio(2.0)),
        ];
        coalesce_lens_bursts(&mut commands, |role| select_camera_for_role(role, &cameras).is_some());
        assert_eq!(
            commands,
            [
                GuestCommand::SelectRole(OC_ROLE_TELE5),
                GuestCommand::Control(ZoomRatio(1.6)),
                GuestCommand::Still,
                GuestCommand::SelectRole(OC_ROLE_TELE3),
                GuestCommand::Control(ZoomRatio(1.0)),
                GuestCommand::Control(CameraControl::AfTrigger(1)),
                GuestCommand::SelectRole(OC_ROLE_TELE5),
                GuestCommand::Control(ZoomRatio(2.0)),
            ]
        );

        // An unavailable role is ignored by the normal command loop and must not
        // erase the valid lens and zoom updates that precede or follow it.
        let mut invalid = vec![
            GuestCommand::SelectRole(OC_ROLE_TELE3),
            GuestCommand::Control(ZoomRatio(1.5)),
            GuestCommand::SelectRole(255),
            GuestCommand::Control(ZoomRatio(2.0)),
            GuestCommand::SelectRole(OC_ROLE_TELE5),
        ];
        let unchanged = invalid.clone();
        coalesce_lens_bursts(&mut invalid, |role| select_camera_for_role(role, &cameras).is_some());
        assert_eq!(invalid, unchanged);

        // Without a final zoom, a round trip back to the active lens can
        // implicitly reset its prior zoom. Keep that legacy ordering intact.
        let mut no_final_zoom = vec![
            GuestCommand::SelectRole(OC_ROLE_TELE3),
            GuestCommand::Control(ZoomRatio(1.5)),
            GuestCommand::SelectRole(OC_ROLE_WIDE),
        ];
        let unchanged = no_final_zoom.clone();
        coalesce_lens_bursts(&mut no_final_zoom, |role| select_camera_for_role(role, &cameras).is_some());
        assert_eq!(no_final_zoom, unchanged);
    }

    #[test]
    fn malformed_controls_end_batch_without_interpreting_payload_as_shutters() {
        use std::io::Write;
        for len in [0, 2, 65, 255] {
            let (mut tx, rx) = std::os::unix::net::UnixStream::pair().unwrap();
            tx.write_all(&[OP_AF_MODE, len, 1, 1, 1]).unwrap();
            let mut cmds = Vec::new();
            assert!(!ControlStreamParser::default().read_batch(rx.as_raw_fd(), &mut cmds));
            assert!(cmds.is_empty());
        }
    }

    #[test]
    fn camera_server_stops_under_continuous_commands() {
        use std::io::{Read, Write};
        let path = format!("/tmp/oneios-cam-link-test-{}-flood.sock", std::process::id());
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let handles = joins.clone();
        let mut server = CameraServer::start_with_factory(
            path.clone(),
            Box::new(move || spawn_inproc_helper(false, Arc::default(), Arc::default(), handles.clone())),
            ServerTimeouts::default(),
        )
        .unwrap();
        let mut client = connect_unix_client(&path);
        client.write_all(&[MODE_BACK]).unwrap();
        client.read_exact(&mut [0; 16]).unwrap();
        let mut reader = client.try_clone().unwrap();
        let drain = std::thread::spawn(move || std::io::copy(&mut reader, &mut std::io::sink()));
        let (ready, started) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || {
            let batch = [CMD_STILL; 4096];
            client.write_all(&batch).unwrap();
            ready.send(()).unwrap();
            while client.write_all(&batch).is_ok() {}
        });
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        let start = Instant::now();
        server.stop();
        assert!(start.elapsed() < Duration::from_secs(1));
        writer.join().unwrap();
        let _ = drain.join().unwrap();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
    }

    #[test]
    fn select_camera_supports_multi_lens_and_fallbacks() {
        let cam = |role, facing, orient| OcCamera {
            role,
            facing: facing as u32,
            orientation: orient,
            max_width: 1920,
            max_height: 1080,
            ..Default::default()
        };
        let full = [
            cam(OC_ROLE_WIDE, OC_FACING_BACK, 90),
            cam(OC_ROLE_FRONT, OC_FACING_FRONT, 270),
            cam(OC_ROLE_ULTRAWIDE, OC_FACING_BACK, 90),
            cam(OC_ROLE_TELE3, OC_FACING_BACK, 90),
            cam(OC_ROLE_TELE5, OC_FACING_BACK, 90),
        ];
        assert_eq!(select_camera(MODE_BACK, &full).unwrap().0, OC_ROLE_WIDE);
        assert_eq!(select_camera(MODE_FRONT, &full).unwrap().0, OC_ROLE_FRONT);
        assert_eq!(select_camera(MODE_ULTRAWIDE, &full).unwrap().0, OC_ROLE_ULTRAWIDE);
        assert_eq!(select_camera(MODE_TELE3, &full).unwrap().0, OC_ROLE_TELE3);
        assert_eq!(select_camera(MODE_TELE5, &full).unwrap().0, OC_ROLE_TELE5);

        // Phone without ultrawide/telephoto falls back to Wide for secondary rear roles.
        let dual = [cam(OC_ROLE_WIDE, OC_FACING_BACK, 90), cam(OC_ROLE_FRONT, OC_FACING_FRONT, 270)];
        assert_eq!(select_camera(MODE_ULTRAWIDE, &dual).unwrap().0, OC_ROLE_WIDE);
        assert_eq!(select_camera(MODE_TELE3, &dual).unwrap().0, OC_ROLE_WIDE);
        assert_eq!(select_camera(MODE_TELE5, &dual).unwrap().0, OC_ROLE_WIDE);

        // Phone with Tele3 but no Tele5 falls back Tele5 -> Tele3.
        let with_tele3 = [cam(OC_ROLE_WIDE, OC_FACING_BACK, 90), cam(OC_ROLE_TELE3, OC_FACING_BACK, 90)];
        assert_eq!(select_camera_for_role(OC_ROLE_TELE5, &with_tele3).unwrap().0, OC_ROLE_TELE3);
        assert_eq!(select_camera(MODE_FRONT, &with_tele3), None);
        assert_eq!(select_camera(MODE_BACK, &dual[1..]), None);
        let with_tele5 = [cam(OC_ROLE_TELE5, OC_FACING_BACK, 90), cam(OC_ROLE_WIDE, OC_FACING_BACK, 90)];
        assert_eq!(select_camera(MODE_TELE3, &with_tele5).unwrap().0, OC_ROLE_WIDE);
    }

    #[test]
    fn missing_lens_preserves_zoom_across_the_role_boundary() {
        use CameraControl::ZoomRatio;
        let routed_control = |ctrl, requested, actual| routed_control(ctrl, zoom_scale(requested, actual, &[]));
        assert_eq!(routed_control(ZoomRatio(1.0), OC_ROLE_TELE5, OC_ROLE_TELE3), ZoomRatio(5.0 / 3.0));
        assert_eq!(routed_control(ZoomRatio(1.5), OC_ROLE_TELE3, OC_ROLE_WIDE), ZoomRatio(4.5));
        assert_eq!(routed_control(ZoomRatio(1.0), OC_ROLE_ULTRAWIDE, OC_ROLE_WIDE), ZoomRatio(0.5));
        assert_eq!(routed_control(ZoomRatio(1.0), OC_ROLE_WIDE, OC_ROLE_WIDE), ZoomRatio(1.0));
        assert_eq!(routed_control(ZoomRatio(1.585), OC_ROLE_FRONT, OC_ROLE_FRONT), ZoomRatio(1.585));
        assert_eq!(routed_control(CameraControl::AfMode(4), OC_ROLE_TELE5, OC_ROLE_WIDE), CameraControl::AfMode(4));
    }

    #[test]
    fn physical_ultrawide_zoom_uses_inventory_focal_ratio() {
        use CameraControl::ZoomRatio;
        let cam = |role, equiv35_mm| OcCamera { role, facing: OC_FACING_BACK as u32, equiv35_mm, ..Default::default() };
        let s26 = [cam(OC_ROLE_WIDE, 23), cam(OC_ROLE_ULTRAWIDE, 13)];

        let ratio = zoom_scale(OC_ROLE_ULTRAWIDE, OC_ROLE_ULTRAWIDE, &s26);
        assert!((ratio - (0.5 / (13.0 / 23.0))).abs() < 1e-6);
        let lens_zoom = routed_control(ZoomRatio(1.2), ratio);
        assert!(matches!(lens_zoom, ZoomRatio(z) if (z - (0.6 / (13.0 / 23.0))).abs() < 1e-6));
        assert_eq!(zoom_scale(OC_ROLE_ULTRAWIDE, OC_ROLE_ULTRAWIDE, &[]), 1.0);
    }

    #[test]
    fn physical_tele_crops_are_relative_to_the_reported_wide_lens() {
        let cam = |role, equiv35_mm| OcCamera { role, facing: OC_FACING_BACK as u32, equiv35_mm, ..Default::default() };
        let s24 = [cam(OC_ROLE_WIDE, 22), cam(OC_ROLE_TELE3, 61), cam(OC_ROLE_TELE5, 113)];
        assert_eq!(zoom_scale(OC_ROLE_TELE3, OC_ROLE_TELE3, &s24), 1.0);
        assert_eq!(zoom_scale(OC_ROLE_TELE5, OC_ROLE_TELE5, &s24), 1.0);
        let other = [cam(OC_ROLE_WIDE, 24), cam(OC_ROLE_TELE3, 48), cam(OC_ROLE_TELE5, 96)];
        assert_eq!(zoom_scale(OC_ROLE_TELE3, OC_ROLE_TELE3, &other), 1.5);
        assert_eq!(zoom_scale(OC_ROLE_TELE5, OC_ROLE_TELE5, &other), 1.25);
        assert_eq!(zoom_scale(OC_ROLE_TELE5, OC_ROLE_TELE3, &other), 2.5);
        let long = [cam(OC_ROLE_WIDE, 24), cam(OC_ROLE_TELE5, 144)];
        let factor = zoom_scale(OC_ROLE_TELE5, OC_ROLE_TELE5, &long);
        assert_eq!(routed_control(CameraControl::ZoomRatio(1.2), factor), CameraControl::ZoomRatio(1.0));
        assert_eq!(routed_control(CameraControl::ZoomRatio(1.5), factor), CameraControl::ZoomRatio(1.25));
    }

    #[test]
    fn camera_server_forwards_extended_controls_and_multi_lens_switches() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-controls.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let controls_log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let torch_log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f, ctrl_f, torch_f) =
            (spawns.clone(), live.clone(), joins.clone(), controls_log.clone(), torch_log.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                spawn_inproc_helper_with_log(
                    false,
                    spawns_f.clone(),
                    live_f.clone(),
                    joins_f.clone(),
                    Some(ctrl_f.clone()),
                    Some(torch_f.clone()),
                )
            }),
            ServerTimeouts::default(),
        )
        .expect("start CameraServer");

        let mut client = connect_unix_client(&sock_path);
        // Warming the flashlight enumerates cameras without opening a lens. Camera must
        // reuse this helper and its capture listener must receive only stream events.
        let flashlight = server.helper.acquire().unwrap();
        assert!(!flashlight.list(8, Duration::from_secs(2)).is_empty());
        assert!(!flashlight.is_running());
        flashlight.set_torch(0, 750).unwrap();
        flashlight.set_torch(0, 0).unwrap();
        // Send MODE_BACK followed immediately by OP_SELECT_ROLE(ULTRAWIDE) + initial controls + torch.
        let mut init = vec![MODE_BACK];
        push_ext(&mut init, OP_ZOOM, &1500u32.to_le_bytes());
        push_ext(&mut init, OP_SELECT_ROLE, &[OC_ROLE_ULTRAWIDE as u8]);
        push_ext(&mut init, OP_ZOOM, &2000u32.to_le_bytes());
        push_ext(&mut init, OP_ZOOM, &2000u32.to_le_bytes());
        push_ext(&mut init, OP_AF_MODE, &[1]);
        push_ext(&mut init, OP_TORCH_LEVEL, &500u32.to_le_bytes());
        client.write_all(&init).unwrap();

        let mut hdr = [0u8; 16];
        client.read_exact(&mut hdr).unwrap();
        let w = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let h = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let sw = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let sh = u32::from_le_bytes(hdr[12..16].try_into().unwrap());
        assert_eq!((w, h, sw, sh), (1920, 1080, 4000, 3000));
        let mut fh = [0u8; HEADER_LEN];
        client.read_exact(&mut fh).unwrap();
        assert_eq!(fh[0], 0);
        let mut prev_payload = vec![0u8; (w as usize) * (h as usize) * 3 / 2];
        client.read_exact(&mut prev_payload).unwrap();

        // A rapid intermediate Wide -> Tele3 switch must reach Tele3 directly.
        // The following shutter still has to capture on the final selected lens.
        let mut live_cmds = Vec::new();
        push_ext(&mut live_cmds, OP_ZOOM, &2000u32.to_le_bytes());
        push_ext(&mut live_cmds, OP_SELECT_ROLE, &[OC_ROLE_WIDE as u8]);
        push_ext(&mut live_cmds, OP_ZOOM, &1200u32.to_le_bytes());
        push_ext(&mut live_cmds, OP_SELECT_ROLE, &[OC_ROLE_TELE3 as u8]);
        push_ext(&mut live_cmds, OP_ZOOM, &2000u32.to_le_bytes());
        push_ext(&mut live_cmds, OP_AF_TRIGGER, &[1]);
        push_ext(&mut live_cmds, OP_AF_TRIGGER, &[1]);
        push_ext(&mut live_cmds, OP_ISO, &400i32.to_le_bytes());
        push_ext(&mut live_cmds, OP_FLASH_MODE, &[2]);
        push_ext(&mut live_cmds, OP_RESET_CONTROLS, &[]);
        live_cmds.push(1u8);
        client.write_all(&live_cmds).unwrap();

        let mut saw_still = false;
        for _ in 0..16 {
            client.read_exact(&mut fh).unwrap();
            let (fw, fht) = if fh[0] == 1 { (sw, sh) } else { (w, h) };
            let mut payload = vec![0u8; (fw as usize) * (fht as usize) * 3 / 2];
            client.read_exact(&mut payload).unwrap();
            if fh[0] == 1 {
                assert_eq!(payload.len(), 4000 * 3000 * 3 / 2);
                saw_still = true;
                break;
            }
        }
        assert!(saw_still, "still shutter must work alongside extended controls and lens switch");
        assert_eq!(spawns.load(Ordering::Acquire), 1, "controls and lens switch must reuse single helper");

        drop(client);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0);

        let controls = controls_log.lock().unwrap();
        let zooms: Vec<_> =
            controls.iter().copied().filter(|(_, ctrl)| matches!(ctrl, CameraControl::ZoomRatio(_))).collect();
        assert_eq!(
            zooms,
            [
                (OC_ROLE_ULTRAWIDE, CameraControl::ZoomRatio(22.0 / 13.0)),
                (OC_ROLE_TELE3, CameraControl::ZoomRatio(2.0))
            ]
        );
        let got_controls: Vec<_> = controls.iter().map(|&(_, ctrl)| ctrl).collect();
        assert_eq!(got_controls.iter().filter(|&&c| c == CameraControl::AfTrigger(1)).count(), 2);
        assert!(got_controls.contains(&CameraControl::AfMode(1)));
        assert!(got_controls.contains(&CameraControl::Iso(400)));
        assert!(got_controls.contains(&CameraControl::FlashMode(2)));
        assert!(got_controls.contains(&CameraControl::Reset));
        let got_torch = torch_log.lock().unwrap();
        assert_eq!(&*got_torch, &[(0, 750), (0, 0), (OC_ROLE_ULTRAWIDE, 500)]);
    }

    #[test]
    fn camera_server_explicit_preview_fallback_when_still_stream_refused() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-still-fallback.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f) = (spawns.clone(), live.clone(), joins.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                // Simulate a HAL that refused the second still stream (negotiated_still == None).
                spawn_inproc_helper_opts(
                    false,
                    |_| false,
                    spawns_f.clone(),
                    live_f.clone(),
                    joins_f.clone(),
                    None,
                    None,
                    None,
                )
            }),
            ServerTimeouts::default(),
        )
        .expect("start CameraServer");

        let mut client = connect_unix_client(&sock_path);
        client.write_all(&[MODE_BACK, CMD_RAW_STILL]).unwrap();
        let mut hdr = [0u8; 16];
        client.read_exact(&mut hdr).unwrap();
        let pw = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let ph = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let sw = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let sh = u32::from_le_bytes(hdr[12..16].try_into().unwrap());
        assert_eq!((pw, ph, sw, sh), (1920, 1080, 1920, 1080));

        let mut pkt = vec![0u8; HEADER_LEN + 1920 * 1080 * 3 / 2];
        client.read_exact(&mut pkt).unwrap();
        assert_eq!(pkt[0], 0);

        client.write_all(&[CMD_STILL]).unwrap();
        let mut saw_fallback_still = false;
        for _ in 0..8 {
            client.read_exact(&mut pkt).unwrap();
            if pkt[0] == 1 {
                saw_fallback_still = true;
                break;
            }
        }
        assert!(saw_fallback_still, "preview fallback must still deliver tag-1 frame when HAL refuses still stream");

        drop(client);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0);
    }

    #[test]
    fn camera_server_survives_video_encoder_backpressure_and_keeps_controls_responsive() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-backpressure.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let controls_log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f, ctrl_f) = (spawns.clone(), live.clone(), joins.clone(), controls_log.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                spawn_inproc_helper_with_log(
                    false,
                    spawns_f.clone(),
                    live_f.clone(),
                    joins_f.clone(),
                    Some(ctrl_f.clone()),
                    None,
                )
            }),
            ServerTimeouts { start_ack_ms: 5_000, stop_ack_ms: 2_000, write_stall_ms: 3_000 },
        )
        .expect("start CameraServer");

        let mut client = connect_unix_client(&sock_path);
        // Clamp client receive buffer so 1.38 MiB frames hit socket backpressure immediately when reads pause.
        let small_rcv: libc::c_int = 64 * 1024;
        // SAFETY: best-effort SO_RCVBUF on our open test socket.
        unsafe {
            libc::setsockopt(
                client.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&raw const small_rcv).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
        client.write_all(&[MODE_BACK]).unwrap();
        let mut hdr = [0u8; 16];
        client.read_exact(&mut hdr).unwrap();
        let pw = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let ph = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        assert_eq!((pw, ph), (1920, 1080));
        let frame_bytes = HEADER_LEN + (pw as usize) * (ph as usize) * 3 / 2;
        let mut pkt = vec![0u8; frame_bytes];
        client.read_exact(&mut pkt).unwrap();
        let first_ts = u64::from_le_bytes(pkt[1..HEADER_LEN].try_into().unwrap());
        assert_eq!(pkt[0], 0);

        // Pause guest reads while 30 fps frames fill the socket send buffer, simulating software H.264 encoder stalls.
        // Wait until the next frame has begun queueing on the socket, then verify controls still process immediately.
        let events = poll_one(client.as_fd(), libc::POLLIN, 2_000, false).unwrap();
        assert_ne!(events & libc::POLLIN, 0);
        let mut ctrl = Vec::new();
        push_ext(&mut ctrl, OP_ZOOM, &2500u32.to_le_bytes());
        client.write_all(&ctrl).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !controls_log.lock().unwrap().contains(&(OC_ROLE_WIDE, CameraControl::ZoomRatio(2.5))) {
            assert!(Instant::now() < deadline, "controls must stay responsive while frame writes are backpressured");
            std::thread::yield_now();
        }

        // Resume reading: stream must stay alive, wire framing intact, and timestamps strictly monotonic.
        let mut prev_ts = first_ts;
        for _ in 0..4 {
            client.read_exact(&mut pkt).unwrap();
            assert_eq!(pkt[0], 0);
            let ts = u64::from_le_bytes(pkt[1..HEADER_LEN].try_into().unwrap());
            assert!(ts > prev_ts, "timestamps must stay strictly monotonic across backpressure ({ts} <= {prev_ts})");
            prev_ts = ts;
        }

        drop(client);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0);
    }

    #[test]
    fn camera_server_closes_permanently_wedged_peer_after_write_stall_timeout() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-stall-timeout.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f) = (spawns.clone(), live.clone(), joins.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || spawn_inproc_helper(false, spawns_f.clone(), live_f.clone(), joins_f.clone())),
            ServerTimeouts { start_ack_ms: 5_000, stop_ack_ms: 2_000, write_stall_ms: 150 },
        )
        .expect("start CameraServer");

        let mut wedged = connect_unix_client(&sock_path);
        let small_rcv: libc::c_int = 64 * 1024;
        // SAFETY: small receive buffer ensures server hits WouldBlock and starts write_stall_ms timer.
        unsafe {
            libc::setsockopt(
                wedged.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_RCVBUF,
                (&raw const small_rcv).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
        wedged.write_all(&[MODE_BACK]).unwrap();
        let mut hdr = [0u8; 16];
        wedged.read_exact(&mut hdr).unwrap();

        // Wait on POLLHUP without reading or preempting: the server must close `wedged` on write_stall_ms alone.
        let events = poll_one(wedged.as_fd(), libc::POLLHUP, 3_000, false).unwrap();
        assert_ne!(events & libc::POLLHUP, 0, "server must close permanently wedged peer on write stall");

        // Next client connects cleanly and reuses the healthy persistent helper.
        let mut second = connect_unix_client(&sock_path);
        second.write_all(&[MODE_BACK]).unwrap();
        second.read_exact(&mut hdr).unwrap();
        assert_eq!(spawns.load(Ordering::Acquire), 1, "stalled peer teardown must reuse healthy helper");

        drop(wedged);
        drop(second);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0);
    }

    #[test]
    fn orient_control_flips_front_camera_180_and_preserves_rear() {
        let tap = MeteringRegion { x0: 1000, y0: 2000, x1: 3000, y1: 4000, weight: 1000 };
        assert_eq!(orient_control(CameraControl::AfRegion(tap), 0), CameraControl::AfRegion(tap));
        assert_eq!(
            orient_control(CameraControl::AfRegion(tap), 180),
            CameraControl::AfRegion(MeteringRegion { x0: 7000, y0: 6000, x1: 9000, y1: 8000, weight: 1000 })
        );
        assert_eq!(
            orient_control(CameraControl::AeRegion(tap), 90),
            CameraControl::AeRegion(MeteringRegion { x0: 2000, y0: 7000, x1: 4000, y1: 9000, weight: 1000 })
        );
        assert_eq!(
            orient_control(CameraControl::AeRegion(tap), 270),
            CameraControl::AeRegion(MeteringRegion { x0: 6000, y0: 1000, x1: 8000, y1: 3000, weight: 1000 })
        );
    }

    #[test]
    fn resized_photo_crops_to_aspect_and_interpolates_luma_and_chroma() {
        let mut out = Vec::new();
        // 4x2 with two padding bytes on each row. Centre-crop to 2x2 at unit scale.
        let src = [0, 20, 40, 60, 255, 255, 80, 100, 120, 140, 255, 255, 0, 200, 40, 120, 255, 255];
        for (rot, expected) in
            [(0, [20, 40, 100, 120]), (90, [100, 20, 120, 40]), (180, [120, 100, 40, 20]), (270, [40, 120, 20, 100])]
        {
            assert!(pack_nv12_rotated_resized(1, 1, 4, 2, 6, rot, 2, 2, &src, &mut out));
            assert_eq!(&out[HEADER_LEN..HEADER_LEN + 4], &expected);
            assert_eq!(&out[HEADER_LEN + 4..], &[20, 160]);
        }
        // 2x enlargement interpolates between samples rather than duplicating pairs.
        assert!(pack_nv12_rotated_resized(1, 1, 4, 2, 6, 0, 8, 4, &src, &mut out));
        assert_eq!(&out[HEADER_LEN..HEADER_LEN + 8], &[0, 5, 15, 25, 35, 45, 55, 60]);
        assert_eq!(&out[HEADER_LEN + 32..HEADER_LEN + 40], &[0, 200, 10, 180, 30, 140, 40, 120]);
    }

    #[test]
    fn pack_nv12_rotated_resized_scales_parallel_without_dropping() {
        let (sw, sh) = (64u32, 64u32);
        let (dw, dh) = (96u32, 72u32);
        let mut src = vec![0u8; (sw as usize) * (sh as usize) * 3 / 2];
        src[..(sw as usize) * (sh as usize)].fill(0x42);
        src[(sw as usize) * (sh as usize)..].as_chunks_mut::<2>().0.fill([0x55, 0xaa]);
        let mut out = Vec::new();
        assert!(pack_nv12_rotated_resized(1, 777, sw, sh, sw, 180, dw, dh, &src, &mut out));
        assert_eq!(out.len(), HEADER_LEN + (dw as usize) * (dh as usize) * 3 / 2);
        assert_eq!(out[0], 1);
        assert_eq!(u64::from_le_bytes(out[1..HEADER_LEN].try_into().unwrap()), 777);
        let y_end = HEADER_LEN + (dw as usize) * (dh as usize);
        assert!(out[HEADER_LEN..y_end].iter().all(|&v| v == 0x42));
        assert!(out[y_end..].as_chunks::<2>().0.iter().all(|&p| p == [0x55, 0xaa]));
    }

    #[test]
    fn late_size_and_fps_options_restart_before_committing_header() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-late-options.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let frame_gate = Arc::new(AtomicBool::new(false));
        let (spawns_f, live_f, joins_f, gate_f) = (spawns.clone(), live.clone(), joins.clone(), frame_gate.clone());
        let controls = ControlLog::default();
        let controls_f = controls.clone();

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                spawn_inproc_helper_opts(
                    false,
                    |_| true,
                    spawns_f.clone(),
                    live_f.clone(),
                    joins_f.clone(),
                    Some(controls_f.clone()),
                    None,
                    Some(gate_f.clone()),
                )
            }),
            ServerTimeouts::default(),
        )
        .expect("start CameraServer");
        let camera = server.helper.acquire().expect("start in-process helper");
        assert!(!camera.list(8, Duration::from_secs(2)).is_empty());

        let mut client = connect_unix_client(&sock_path);
        let mut initial = vec![MODE_BACK];
        push_ext(&mut initial, OP_ZOOM, &1625u32.to_le_bytes());
        push_ext(&mut initial, OP_AF_MODE, &[1]);
        push_ext(&mut initial, OP_AF_TRIGGER, &[1]);
        client.write_all(&initial).unwrap();

        let initial_deadline = Instant::now() + Duration::from_secs(3);
        while camera.active_mode() != (1920, 1080, 30) {
            assert!(Instant::now() < initial_deadline, "initial camera start must complete");
            std::thread::sleep(Duration::from_millis(1));
        }

        // Deliver the options in separate writes only after initial_batch and initial Start completed.
        let mut size_option = Vec::new();
        push_ext(&mut size_option, OP_SET_SIZE, &[3840u32.to_le_bytes(), 2160u32.to_le_bytes()].concat());
        client.write_all(&size_option).unwrap();

        let size_deadline = Instant::now() + Duration::from_secs(3);
        while camera.active_mode() != (3840, 2160, 30) {
            assert!(Instant::now() < size_deadline, "late size must restart capture before the header");
            std::thread::sleep(Duration::from_millis(1));
        }

        let mut fps_option = Vec::new();
        push_ext(&mut fps_option, OP_SET_FPS, &60u32.to_le_bytes());
        // Camera can echo the previous value after rebuilding the graph.
        push_ext(&mut fps_option, OP_ZOOM, &1625u32.to_le_bytes());
        client.write_all(&fps_option).unwrap();

        let requested_deadline = Instant::now() + Duration::from_secs(3);
        while camera.active_mode() != (3840, 2160, 60) {
            assert!(Instant::now() < requested_deadline, "late FPS must restart capture before the header");
            std::thread::sleep(Duration::from_millis(1));
        }
        frame_gate.store(true, Ordering::Release);

        let mut dimensions = [0u8; 16];
        client.read_exact(&mut dimensions).unwrap();
        assert_eq!(
            (
                u32::from_le_bytes(dimensions[..4].try_into().unwrap()),
                u32::from_le_bytes(dimensions[4..8].try_into().unwrap())
            ),
            (3840, 2160)
        );

        drop(client);
        server.stop();
        for thread in joins.lock().unwrap().drain(..) {
            thread.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0);
        let per_start = [
            (OC_ROLE_WIDE, CameraControl::ZoomRatio(1.625)),
            (OC_ROLE_WIDE, CameraControl::AfMode(1)),
            (OC_ROLE_WIDE, CameraControl::AfTrigger(1)),
        ];
        assert_eq!(*controls.lock().unwrap(), per_start.repeat(3));
    }

    #[test]
    fn camera_server_supports_set_size_and_replays_controls_across_lens_switches() {
        use std::io::{Read, Write};

        let sock_path = format!("/tmp/oneios-cam-link-test-{}-setsize-replay.sock", std::process::id());
        let spawns = Arc::new(AtomicU64::new(0));
        let live = Arc::new(AtomicU64::new(0));
        let joins = Arc::new(std::sync::Mutex::new(Vec::new()));
        let controls_log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (spawns_f, live_f, joins_f, ctrl_f) = (spawns.clone(), live.clone(), joins.clone(), controls_log.clone());

        let mut server = CameraServer::start_with_factory(
            sock_path.clone(),
            Box::new(move || {
                // Only the intermediate lens lacks a dedicated still output.
                spawn_inproc_helper_opts(
                    false,
                    |role| role != OC_ROLE_ULTRAWIDE,
                    spawns_f.clone(),
                    live_f.clone(),
                    joins_f.clone(),
                    Some(ctrl_f.clone()),
                    None,
                    None,
                )
            }),
            ServerTimeouts::default(),
        )
        .expect("start CameraServer");

        let mut client = connect_unix_client(&sock_path);
        let mut init = vec![MODE_BACK];
        let mut size_payload = [0u8; 8];
        size_payload[0..4].copy_from_slice(&1280u32.to_le_bytes());
        size_payload[4..8].copy_from_slice(&720u32.to_le_bytes());
        push_ext(&mut init, OP_SET_SIZE, &size_payload);
        push_ext(&mut init, OP_AE_BIAS, &1500i32.to_le_bytes());
        push_ext(&mut init, OP_AE_LOCK, &[1]);
        push_ext(&mut init, OP_FOCUS_POSITION, &0.6f32.to_le_bytes());
        client.write_all(&init).unwrap();

        let mut hdr = [0u8; 16];
        client.read_exact(&mut hdr).unwrap();
        let pw = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let ph = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let sw = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let sh = u32::from_le_bytes(hdr[12..16].try_into().unwrap());
        assert_eq!((pw, ph, sw, sh), (1280, 720, 4000, 3000));

        let mut pkt = vec![0u8; HEADER_LEN + 1280 * 720 * 3 / 2];
        client.read_exact(&mut pkt).unwrap();
        assert_eq!(pkt[0], 0);

        // Switch 1x -> 0.6x Ultrawide -> 5x Telephoto and confirm EV bias & AE lock replay onto the new lens.
        controls_log.lock().unwrap().clear();
        let mut sw_cmds = Vec::new();
        push_ext(&mut sw_cmds, OP_SELECT_ROLE, &[OC_ROLE_ULTRAWIDE as u8]);
        push_ext(&mut sw_cmds, OP_SELECT_ROLE, &[OC_ROLE_TELE5 as u8]);
        sw_cmds.push(CMD_STILL);
        client.write_all(&sw_cmds).unwrap();

        // The final lens must answer the shutter with its dedicated 12 MP
        // stream. A stale ultrawide Start ack would upscale a preview instead.
        let mut header = [0u8; HEADER_LEN];
        let mut photo = vec![0u8; sw as usize * sh as usize * 3 / 2];
        let mut saw_photo = false;
        for _ in 0..16 {
            client.read_exact(&mut header).unwrap();
            if header[0] == 1 {
                client.read_exact(&mut photo).unwrap();
                // The test camera stamps an eight-pixel marker at native resolution.
                assert_eq!(photo[..sw as usize].iter().filter(|&&y| y == 255).count(), 8);
                saw_photo = true;
                break;
            }
            client.read_exact(&mut pkt[HEADER_LEN..]).unwrap();
        }
        assert!(saw_photo, "missing shutter after overlapping Start requests");

        drop(client);
        server.stop();
        for h in joins.lock().unwrap().drain(..) {
            h.join().unwrap();
        }
        assert_eq!(live.load(Ordering::Acquire), 0);

        let replayed = controls_log.lock().unwrap();
        for role in [OC_ROLE_ULTRAWIDE, OC_ROLE_TELE5] {
            for ctrl in
                [CameraControl::AeBiasMilliEv(1500), CameraControl::AeLock(true), CameraControl::FocusPosition(0.6)]
            {
                assert!(replayed.contains(&(role, ctrl)), "{ctrl:?} missing on lens {role}: {replayed:?}");
            }
        }
    }
}
