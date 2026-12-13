// SPDX-License-Identifier: MIT
//! The guest's two camera headers, mirrored (they stay C for the kernel's driver; tests/headers.rs checks every
//! constant, size and offset against them):
//!
//! - `drivers/camera/oneios_camera_proto.h`: the `oneios,camera` virtio-mmio device between xnuhost and the guest
//!   driver. Queue 0 (control): one chain per command, a readable [`OcRequest`], then a writable [`OcReply`]; the host
//!   answers at once. Queue 1 (frames): the guest posts writable buffers of [`OC_BUFFER_BYTES`]; the host fills one
//!   per frame, an [`OcFrame`] and then `bytes` of picture at [`OC_FRAME_DATA`]. A buffer with `bytes == 0` and
//!   `status != 0` says the camera stopped with that errno; `bytes == 0` and `status == 0` carries nothing (the
//!   guest posts it again). All little-endian.
//! - `drivers/camera/oneios_camera_abi.h`: `/dev/oneios-camera`, what the guest's capture plug-in reads (the layout
//!   of iOSPlus10's /dev/negronicam and HakiOS's /dev/hakios-camera: a 120-byte `NCFRAME1` header, a 24-byte command).
//!   The host never speaks it; it is mirrored so that the Rust side has every camera layout in one place.
use crate::pod::Pod;

pub const OC_VIRTIO_DEVICE_ID: u32 = 0x4f43; // not a registered VirtIO id; the guest matches the node, not the id
pub const OC_PROTO_VERSION: u32 = 1;
pub const OC_QUEUE_CONTROL: u32 = 0;
pub const OC_QUEUE_FRAME: u32 = 1;

/// The largest picture the transport carries (NV12: 12 bits a pixel): 3840x2160 and the 4:3 12 MP frames.
pub const OC_MAX_WIDTH: u32 = 4096;
pub const OC_MAX_HEIGHT: u32 = 3072;
/// The picture's offset in a frame buffer.
pub const OC_FRAME_DATA: u32 = 64;
pub const OC_FRAME_BYTES_MAX: u32 = OC_MAX_WIDTH * OC_MAX_HEIGHT * 3 / 2;
pub const OC_BUFFER_BYTES: u32 = OC_FRAME_DATA + OC_FRAME_BYTES_MAX;
/// What either end assumes of an older other end: frames of at most 1920x1080 (the limit until 2026-12-10).
pub const OC_LEGACY_WIDTH: u32 = 1920;
pub const OC_LEGACY_HEIGHT: u32 = 1080;
pub const OC_FRAME_BYTES_LEGACY: u32 = OC_LEGACY_WIDTH * OC_LEGACY_HEIGHT * 3 / 2;
pub const OC_MAX_CAMERAS: u32 = 8;
/// The device's config space: the protocol version at 0, the largest picture in bytes the host delivers at 4 (0 from an
/// older host: [`OC_FRAME_BYTES_LEGACY`]).
pub const OC_CONFIG_VERSION: u32 = 0;
pub const OC_CONFIG_FRAME_BYTES: u32 = 4;

/// The picture bytes a room value stands for (`oc_room`): 0 (an older end) is the legacy room; never above
/// [`OC_FRAME_BYTES_MAX`].
pub fn room(room: u32) -> u32 {
    match room {
        0 => OC_FRAME_BYTES_LEGACY,
        r => r.min(OC_FRAME_BYTES_MAX),
    }
}

/// `oc_fit`: `width` x `height` made to fit a box and an NV12 picture of at most `room` bytes: unchanged when it fits,
/// else the same shape scaled down (in 1/1024 steps), each side even and at least 16. The box is [`OC_MAX_WIDTH`] x
/// [`OC_MAX_HEIGHT`], and 1920x1080 for a room of at most [`OC_FRAME_BYTES_LEGACY`] (an older host refuses more).
pub fn fit(width: u32, height: u32, room: u32) -> (u32, u32) {
    let legacy = room <= OC_FRAME_BYTES_LEGACY;
    let box_w = u64::from(if legacy { OC_LEGACY_WIDTH } else { OC_MAX_WIDTH });
    let box_h = u64::from(if legacy { OC_LEGACY_HEIGHT } else { OC_MAX_HEIGHT });
    let (w, h, room) = (u64::from(width), u64::from(height), u64::from(room));
    if w < 16 || h < 16 {
        return (width, height);
    }
    if w <= box_w && h <= box_h && w * h * 3 / 2 <= room {
        return (width, height);
    }
    let scale = 1024u64.min(box_w * 1024 / w).min(box_h * 1024 / h);
    let size = |s: u64| ((w * s / 1024) & !1, (h * s / 1024) & !1);
    let (mut lo, mut hi) = (0u64, scale);
    while lo < hi {
        let s = (lo + hi).div_ceil(2);
        let (sw, sh) = size(s);
        if sw * sh * 3 / 2 <= room {
            lo = s;
        } else {
            hi = s - 1;
        }
    }
    let (sw, sh) = size(lo);
    (sw.max(16) as u32, sh.max(16) as u32)
}

/// Which camera (`OC_ROLE_*`). The S24 Ultra's five: S5KHP2 wide, S5K3LU front, IMX564 ultra-wide, IMX754 3x,
/// IMX854 5x.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    #[default]
    None = 0,
    Wide = 1,
    Front = 2,
    Ultrawide = 3,
    Tele3 = 4,
    Tele5 = 5,
    Other = 6,
}

impl Role {
    pub const ALL: [Role; 7] =
        [Role::None, Role::Wide, Role::Front, Role::Ultrawide, Role::Tele3, Role::Tele5, Role::Other];

    /// The role of a wire value; `None` for one that is not a role.
    pub fn from_wire(value: u32) -> Option<Role> {
        Role::ALL.get(value as usize).copied()
    }

    /// The name camctl and the logs use (`cam_role_name`): "none", "wide", ... "other".
    pub fn name(self) -> &'static str {
        ["none", "wide", "front", "ultrawide", "tele3", "tele5", "other"][self as usize]
    }

    /// The name of a wire value: a value that is not a role is "other", as `cam_role_name`.
    pub fn name_of(value: u32) -> &'static str {
        Role::from_wire(value).unwrap_or(Role::Other).name()
    }

    /// A role by its name (`cam_role_from_name`): only the five cameras' names; "none", "other" and anything else
    /// are [`Role::None`].
    pub fn from_name(name: &str) -> Role {
        Role::ALL[1..6].iter().copied().find(|r| r.name() == name).unwrap_or(Role::None)
    }
}

pub const OC_ROLE_NONE: u32 = Role::None as u32;
pub const OC_ROLE_WIDE: u32 = Role::Wide as u32;
pub const OC_ROLE_FRONT: u32 = Role::Front as u32;
pub const OC_ROLE_ULTRAWIDE: u32 = Role::Ultrawide as u32;
pub const OC_ROLE_TELE3: u32 = Role::Tele3 as u32;
pub const OC_ROLE_TELE5: u32 = Role::Tele5 as u32;
pub const OC_ROLE_OTHER: u32 = Role::Other as u32;

/// Y plane, then interleaved CbCr at half size; rows `stride` apart.
pub const OC_FMT_NV12: u32 = 1;
/// `OcFrame::format` (2026-12-10, the photograph from a second stream): the low 8 bits the format; [`OC_FRAME_STILL`] on
/// a picture of the still stream that [`OC_CMD_STILL`] asked for, its tag in the high 16 bits ([`still_format`]).
pub const OC_FMT_MASK: u32 = 0xff;
pub const OC_FRAME_STILL: u32 = 0x100;
pub const OC_STILL_TAG_MAX: u32 = 0xffff;
/// `OcFrame::format` (2026-12-11, the frame's capture result): an [`OcFrameMeta`] follows the picture at
/// [`frame_meta_offset`], inside the used length. Written only where the guest's buffer has room for it; an older guest
/// tests only the low 8 bits and [`OC_FRAME_STILL`]. A guest posts its buffers [`OC_FRAME_META_ROOM`] bytes longer than
/// its picture room.
pub const OC_FRAME_META: u32 = 0x200;
pub const OC_FRAME_META_ROOM: u32 = 128;
/// "OCM1"
pub const OC_META_MAGIC: u32 = 0x314d_434f;
pub const OC_META_VERSION: u32 = 2;
pub const OC_META_BYTES_V1: u32 = 72;
/// Version 2 (2026-12-12): [`OcFrameMeta::zoom_milli`] and [`OcFrameMeta::physical`] at the end.
pub const OC_META_BYTES_V2: u32 = 80;
/// [`OcFrameMeta::known`]: the values the HAL's capture result gave for the frame.
pub const OC_META_SENSITIVITY: u32 = 0x001;
pub const OC_META_BOOST: u32 = 0x002;
pub const OC_META_SENSITIVITY_MAX: u32 = 0x004;
pub const OC_META_EXPOSURE: u32 = 0x008;
pub const OC_META_FRAME_DURATION: u32 = 0x010;
pub const OC_META_APERTURE: u32 = 0x020;
pub const OC_META_FOCAL: u32 = 0x040;
pub const OC_META_AE_STATE: u32 = 0x080;
pub const OC_META_AF_STATE: u32 = 0x100;
pub const OC_META_AWB_STATE: u32 = 0x200;
pub const OC_META_GAINS: u32 = 0x400;
pub const OC_META_CCT: u32 = 0x800;
/// The zoom ratio the frame shows (v2): the HAL's `samsung.android.scaler.zoomRatio` result, else CONTROL_ZOOM_RATIO x
/// the active array's width / SCALER_CROP_REGION's.
pub const OC_META_ZOOM: u32 = 0x1000;
/// The physical camera the frame came from (v2): LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID as a number.
pub const OC_META_PHYSICAL: u32 = 0x2000;

/// Where a frame's [`OcFrameMeta`] begins in its buffer (`oc_frame_meta_offset`): after the picture, 8-aligned.
pub fn frame_meta_offset(bytes: u32) -> u32 {
    OC_FRAME_DATA + bytes.next_multiple_of(8)
}
pub const OC_FACING_FRONT: i32 = 0;
pub const OC_FACING_BACK: i32 = 1;
pub const OC_FACING_EXTERNAL: i32 = 2;

pub const OC_CMD_INFO: u32 = 1;
pub const OC_CMD_START: u32 = 2;
pub const OC_CMD_STOP: u32 = 3;
/// Torch / flashlight control: `role` (0 = default rear wide), `width` = level in 0..=1000 milli-units (0 = off).
pub const OC_CMD_TORCH: u32 = 4;
/// Zoom: `role` (0 = the running, else the last camera), `width` = ratio x1000 ([`ONEIOS_CAMERA_ZOOM_MIN`]..=
/// [`ONEIOS_CAMERA_ZOOM_MAX`], 1000 = 1x). The host keeps it per role, applies it to a running stream of that role at
/// once and to its next start, clamped to the camera's `CONTROL_ZOOM_RATIO_RANGE`.
pub const OC_CMD_ZOOM: u32 = 5;
/// Exposure (2026-12-10, Smart HDR's EV- frame): `role` as the zoom's, `width` = the bias in milli-EV as an i32
/// ([`OC_EXPOSURE_BIAS_MIN`]..=[`OC_EXPOSURE_BIAS_MAX`]), `height` = frames (1..=[`OC_EXPOSURE_FRAMES_MAX`]). The running
/// stream of that role takes its next `height` frames at the bias (the AE's exposure x 2^(bias/1000), the same ISO);
/// each says it in [`OcFrame::reserved`] ([`exposure_pack`]). ENOTSUP from a camera that cannot, EAGAIN without a
/// stream of the role.
pub const OC_CMD_EXPOSURE: u32 = 6;
pub const OC_EXPOSURE_BIAS_MIN: i32 = -4000;
pub const OC_EXPOSURE_BIAS_MAX: i32 = 4000;
/// Still (2026-12-10, a photograph beside the preview): `role` as the zoom's, `width` = the bias in milli-EV as an i32
/// (as [`OC_CMD_EXPOSURE`]'s, 0 = the AE's own), `height` = a tag (1..=[`OC_STILL_TAG_MAX`]). The running stream of that
/// role, started with a still stream ([`OcRequest::still_width`]), takes one picture on it at the bias, in one capture
/// request with the stream; it comes as a frame of its own ([`still_format`]), delivered before the stream's frames.
/// ENOTSUP without a still stream, EAGAIN without a stream of the role.
pub const OC_CMD_STILL: u32 = 7;
pub const OC_EXPOSURE_FRAMES_MAX: u32 = 8;
/// START2 / STOP2 (2026-12-12, two cameras at once: a multi-camera session): a second camera beside the stream START
/// started, which goes on untouched. START2: `role` (only [`OC_ROLE_FRONT`] beside a stream of [`OC_ROLE_WIDE`]: the
/// pair the phone's HAL runs at once), `width`, `height`, `fps` and `room` as START's; no still stream; capped by
/// [`second_cap`]. Its frames come on queue 1 between the stream's, each with its camera in [`OcFrame::role`] and a
/// sequence of its own. 0 = asked; ENOTSUP from a host or phone without it; EAGAIN with no stream running; EINVAL for
/// another pair; EBUSY while the stream is too large or fast for one beside it ([`second_beside`]). A second camera
/// that fails or stops by itself is only said in the host's log: the stream is never ended for it. STOP2 stops it (0
/// also when none runs).
pub const OC_CMD_START2: u32 = 8;
pub const OC_CMD_STOP2: u32 = 9;
pub const OC_SECOND_WIDTH: u32 = 1920;
pub const OC_SECOND_HEIGHT: u32 = 1440;
pub const OC_SECOND_FPS: u32 = 30;
pub const OC_SECOND_BESIDE_WIDTH: u32 = 2560;
pub const OC_SECOND_BESIDE_HEIGHT: u32 = 1440;

/// `oc_second_cap`: the second camera's size, rate and room: fps at most [`OC_SECOND_FPS`] (0: that), the picture
/// within the pixels of [`OC_SECOND_WIDTH`] x [`OC_SECOND_HEIGHT`] and the guest's room, the same shape scaled down
/// ([`fit`]). Returns `(width, height, fps, room)`, the room being what the camera is started with.
pub fn second_cap(width: u32, height: u32, fps: u32, room: u32) -> (u32, u32, u32, u32) {
    let cap = OC_SECOND_WIDTH * OC_SECOND_HEIGHT * 3 / 2;
    let room = self::room(room).min(cap);
    let fps = if fps == 0 || fps > OC_SECOND_FPS { OC_SECOND_FPS } else { fps };
    let (width, height) = fit(width, height, room);
    (width, height, fps, room)
}

/// `oc_second_beside`: whether a second camera may run beside a stream of `width` x `height` at `fps` (EBUSY
/// otherwise).
pub fn second_beside(width: u32, height: u32, fps: u32) -> bool {
    u64::from(width) * u64::from(height) <= u64::from(OC_SECOND_BESIDE_WIDTH) * u64::from(OC_SECOND_BESIDE_HEIGHT)
        && fps <= OC_SECOND_FPS
}

/// A still's format word (`oc_still_format`): `format` with [`OC_FRAME_STILL`] and `tag` (cut to 16 bits).
pub fn still_format(format: u32, tag: u32) -> u32 {
    (format & OC_FMT_MASK) | OC_FRAME_STILL | (tag & OC_STILL_TAG_MAX) << 16
}

/// The tag of a frame's format word (`oc_frame_still_tag`): 0 for a frame of the stream.
pub fn frame_still_tag(format: u32) -> u32 {
    if format & OC_FRAME_STILL != 0 {
        (format >> 16) & OC_STILL_TAG_MAX
    } else {
        0
    }
}

/// `OcFrame::reserved[1]` (`oc_exposure_pack`): the frame's ISO (low 16 bits, 0 = not known) and the bias it was asked
/// at (milli-EV as an i16 in the high 16 bits, 0 = the AE's own), each clamped.
pub fn exposure_pack(iso: u32, bias_milli: i32) -> u32 {
    let bias = bias_milli.clamp(OC_EXPOSURE_BIAS_MIN, OC_EXPOSURE_BIAS_MAX) as i16 as u16 as u32;
    iso.min(0xffff) | bias << 16
}

/// The ISO and the bias of an [`exposure_pack`] word.
pub fn exposure_unpack(packed: u32) -> (u32, i32) {
    (packed & 0xffff, (packed >> 16) as u16 as i16 as i32)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OcRequest {
    /// `OC_CMD_*`
    pub code: u32,
    /// START / TORCH / ZOOM: `OC_ROLE_*`
    pub role: u32,
    /// START: the picture asked for (the nearest the camera has is used); TORCH: the level; ZOOM: the ratio x1000
    pub width: u32,
    pub height: u32,
    /// START: 0 = 30
    pub fps: u32,
    /// START, INFO: the picture bytes a guest frame buffer holds (0: an older guest, [`OC_FRAME_BYTES_LEGACY`]; [`room`])
    pub room: u32,
    /// START: the photograph's size, for a still stream beside the stream (0: none); else 0
    pub still_width: u32,
    pub still_height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OcCamera {
    pub role: u32,
    pub facing: u32,
    /// degrees the sensor is turned from the phone's upright position
    pub orientation: u32,
    /// the largest picture it gives within the transport's limit and the guest's room
    pub max_width: u32,
    pub max_height: u32,
    /// the highest rate it gives at any size (high-speed video included)
    pub max_fps: u32,
    /// focal length in micrometres
    pub focal_um: u32,
    /// 35 mm equivalent focal length, 0 = not known
    pub equiv35_mm: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OcReply {
    /// 0, or an errno
    pub status: u32,
    /// INFO: cameras that follow
    pub count: u32,
    pub cameras: [OcCamera; OC_MAX_CAMERAS as usize],
}

/// "OCF1"
pub const OC_FRAME_MAGIC: u32 = 0x3146_434f;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OcFrame {
    pub magic: u32,
    /// 0, or the errno the camera stopped with (then bytes is 0)
    pub status: u32,
    /// rises by one a frame the camera made (a gap = frames the guest missed); never 0
    pub sequence: u64,
    /// the sensor's time for the frame (host CLOCK_BOOTTIME or MONOTONIC)
    pub timestamp_ns: u64,
    pub width: u32,
    pub height: u32,
    /// bytes from one row to the next, both planes
    pub stride: u32,
    /// OC_FMT_NV12 ([`still_format`] on a still)
    pub format: u32,
    /// stride * height * 3 / 2
    pub bytes: u32,
    pub role: u32,
    pub orientation: u32,
    /// what the camera was asked for
    pub fps: u32,
    /// the frame's exposure (0, 0: not known): `[0]` the exposure time in microseconds, `[1]` [`exposure_pack`]
    pub reserved: [u32; 2],
}

/// The frame's capture result after its picture ([`OC_FRAME_META`], `struct oc_frame_meta`). The states are Android's
/// values (CONTROL_AE_STATE, CONTROL_AF_STATE, CONTROL_AWB_STATE). A value without its bit in `known` is 0.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OcFrameMeta {
    /// [`OC_META_MAGIC`]
    pub magic: u32,
    /// [`OC_META_VERSION`]
    pub version: u16,
    /// this block's size as written (>= [`OC_META_BYTES_V1`])
    pub bytes: u16,
    /// `OC_META_*`
    pub known: u32,
    /// ISO, the sensor's gain
    pub sensitivity: u32,
    /// the ISP's gain after it, x100 (100 = none): the picture's ISO is sensitivity x boost / 100
    pub boost: u32,
    /// the camera's highest sensitivity
    pub sensitivity_max: u32,
    pub exposure_ns: u64,
    /// the frame's duration (the longest exposure at its rate)
    pub frame_ns: u64,
    /// f-number x 1000
    pub aperture_milli: u32,
    /// focal length in micrometres
    pub focal_um: u32,
    /// colour temperature in kelvin
    pub cct_k: u32,
    pub ae_state: u8,
    pub af_state: u8,
    pub awb_state: u8,
    pub reserved: u8,
    /// white balance gains R, G even, G odd, B, x 1000
    pub gains_milli: [u32; 4],
    /// v2: the zoom ratio of the frame's field x 1000 ([`OC_META_ZOOM`])
    pub zoom_milli: u32,
    /// v2: the physical camera's id ([`OC_META_PHYSICAL`])
    pub physical: u32,
}

impl OcFrameMeta {
    /// An empty block (nothing known) with its magic, version and size.
    pub fn new() -> OcFrameMeta {
        OcFrameMeta {
            magic: OC_META_MAGIC,
            version: OC_META_VERSION as u16,
            bytes: OC_META_BYTES_V2 as u16,
            ..Default::default()
        }
    }

    /// The picture's ISO: the sensitivity times the boost (when known) / 100; 0 when the sensitivity is not known.
    pub fn effective_iso(&self) -> u32 {
        if self.known & OC_META_SENSITIVITY == 0 {
            return 0;
        }
        let boost = if self.known & OC_META_BOOST != 0 && self.boost > 0 { u64::from(self.boost) } else { 100 };
        (u64::from(self.sensitivity) * boost / 100).min(u64::from(u32::MAX)) as u32
    }
}

// SAFETY: repr(C), u32/u64 fields only, laid out without padding (the static asserts below and tests/headers.rs).
unsafe impl Pod for OcRequest {}
// SAFETY: repr(C), u8/u16/u32/u64 fields laid out without padding (the static assert below and tests/headers.rs).
unsafe impl Pod for OcFrameMeta {}
// SAFETY: as above.
unsafe impl Pod for OcCamera {}
// SAFETY: as above.
unsafe impl Pod for OcReply {}
// SAFETY: as above.
unsafe impl Pod for OcFrame {}

const _: () = assert!(
    std::mem::size_of::<OcRequest>() == 32
        && std::mem::size_of::<OcFrame>() == OC_FRAME_DATA as usize
        && std::mem::size_of::<OcReply>() == 8 + 32 * OC_MAX_CAMERAS as usize
        && std::mem::size_of::<OcFrameMeta>() == OC_META_BYTES_V2 as usize
        && OC_META_BYTES_V2 + 8 <= OC_FRAME_META_ROOM,
    "wire layout"
);

// ---- /dev/oneios-camera (oneios_camera_abi.h) ---------------------------------------------------------------------
pub const ONEIOS_CAMERA_DEVICE: &str = "/dev/oneios-camera";
pub const ONEIOS_CAMERA_MAGIC: &[u8; 8] = b"NCFRAME1";
pub const ONEIOS_CAMERA_RAW10: u32 = 1;
pub const ONEIOS_CAMERA_NV12: u32 = 2;
pub const ONEIOS_CAMERA_NO_FOCUS: u32 = 0xffff_ffff;
// The values of OC_ROLE_*: 1 is the rear main camera, as in NCFRAME1.
pub const ONEIOS_CAMERA_WIDE: u32 = 1;
pub const ONEIOS_CAMERA_FRONT: u32 = 2;
pub const ONEIOS_CAMERA_ULTRAWIDE: u32 = 3;
pub const ONEIOS_CAMERA_TELE3: u32 = 4;
pub const ONEIOS_CAMERA_TELE5: u32 = 5;
// The commands: KEEP, FOCUS and MODE are ignored; SENSOR picks a camera; FORMAT the size and rate; EXPOSURE (`a` =
// role, `b` = bias in milli-EV as an i32, `c` = frames) goes to the host as [`OC_CMD_EXPOSURE`].
pub const ONEIOS_CAMERA_EXPOSURE: u32 = 1;
pub const ONEIOS_CAMERA_EXPOSURE_MIN: i32 = -4000;
pub const ONEIOS_CAMERA_EXPOSURE_MAX: u32 = 4000;
pub const ONEIOS_CAMERA_EXPOSURE_FRAMES_MAX: u32 = 8;
pub const ONEIOS_CAMERA_KEEP: u32 = 2;
pub const ONEIOS_CAMERA_SENSOR: u32 = 3;
pub const ONEIOS_CAMERA_FOCUS: u32 = 4;
pub const ONEIOS_CAMERA_MODE: u32 = 5;
pub const ONEIOS_CAMERA_FORMAT: u32 = 6;
/// Torch / flashlight command: `a` = role (0 = rear wide), `b` = level in 0..=1000 milli-units (0 = off).
pub const ONEIOS_CAMERA_TORCH: u32 = 7;
/// Zoom command: `a` = role (0 = the selected camera), `b` = ratio x1000 in [`ONEIOS_CAMERA_ZOOM_MIN`]..=
/// [`ONEIOS_CAMERA_ZOOM_MAX`] (1000 = 1x).
pub const ONEIOS_CAMERA_ZOOM: u32 = 8;
pub const ONEIOS_CAMERA_ZOOM_MIN: u32 = 100;
pub const ONEIOS_CAMERA_ZOOM_MAX: u32 = 100_000;
/// Still command (2026-12-10): `a` = role (0 = the selected camera), `b` = bias in milli-EV as an i32, `c` = tag; goes
/// to the host as [`OC_CMD_STILL`]. FORMAT's `d` (width << 16 | height) is the photograph's size for the still stream.
pub const ONEIOS_CAMERA_STILL: u32 = 9;
/// The header's `still` of a still: this flag and its tag.
pub const ONEIOS_CAMERA_STILL_FRAME: u32 = 0x8000_0000;
pub const ONEIOS_CAMERA_STILL_TAG_MAX: u32 = 0xffff;
/// Capture result command (2026-12-11): `a` = the block's version wanted (0 = none). From then on each header is
/// [`ONEIOS_CAMERA_HEADER_META_BYTES`] long: the 120 bytes, then [`OneiosCameraMeta`], then the picture. An older
/// kernel refuses it (EINVAL).
pub const ONEIOS_CAMERA_META: u32 = 10;
/// Second camera command (2026-12-12, a multi-camera session): `a` = the second camera ([`ONEIOS_CAMERA_FRONT`]; 0: stop
/// it), `b` = width, `c` = height, `d` = frames a second (0: 30); goes to the host as [`OC_CMD_START2`] / [`OC_CMD_STOP2`].
pub const ONEIOS_CAMERA_SECOND: u32 = 11;
pub const ONEIOS_CAMERA_META_VERSION: u32 = 1;
/// "NCM1"
pub const ONEIOS_CAMERA_META_MAGIC: u32 = 0x314d_434e;
pub const ONEIOS_CAMERA_HEADER_META_BYTES: u32 = 192;
/// [`OneiosCameraMeta::known`]: the same bits as the wire's `OC_META_*`.
pub const ONEIOS_CAMERA_META_SENSITIVITY: u32 = OC_META_SENSITIVITY;
pub const ONEIOS_CAMERA_META_BOOST: u32 = OC_META_BOOST;
pub const ONEIOS_CAMERA_META_SENSITIVITY_MAX: u32 = OC_META_SENSITIVITY_MAX;
pub const ONEIOS_CAMERA_META_EXPOSURE: u32 = OC_META_EXPOSURE;
pub const ONEIOS_CAMERA_META_FRAME_DURATION: u32 = OC_META_FRAME_DURATION;
pub const ONEIOS_CAMERA_META_APERTURE: u32 = OC_META_APERTURE;
pub const ONEIOS_CAMERA_META_FOCAL: u32 = OC_META_FOCAL;
pub const ONEIOS_CAMERA_META_AE_STATE: u32 = OC_META_AE_STATE;
pub const ONEIOS_CAMERA_META_AF_STATE: u32 = OC_META_AF_STATE;
pub const ONEIOS_CAMERA_META_AWB_STATE: u32 = OC_META_AWB_STATE;
pub const ONEIOS_CAMERA_META_GAINS: u32 = OC_META_GAINS;
pub const ONEIOS_CAMERA_META_CCT: u32 = OC_META_CCT;
pub const ONEIOS_CAMERA_META_ZOOM: u32 = OC_META_ZOOM;
pub const ONEIOS_CAMERA_META_PHYSICAL: u32 = OC_META_PHYSICAL;
pub const ONEIOS_CAMERA_META_ALL: u32 = 0x3fff;
/// The camera's states, Android's values (CONTROL_AE_STATE, CONTROL_AF_STATE, CONTROL_AWB_STATE).
pub const ONEIOS_CAMERA_AE_INACTIVE: u8 = 0;
pub const ONEIOS_CAMERA_AE_SEARCHING: u8 = 1;
pub const ONEIOS_CAMERA_AE_CONVERGED: u8 = 2;
pub const ONEIOS_CAMERA_AE_LOCKED: u8 = 3;
pub const ONEIOS_CAMERA_AE_FLASH_REQUIRED: u8 = 4;
pub const ONEIOS_CAMERA_AE_PRECAPTURE: u8 = 5;
pub const ONEIOS_CAMERA_AF_INACTIVE: u8 = 0;
pub const ONEIOS_CAMERA_AF_PASSIVE_SCAN: u8 = 1;
pub const ONEIOS_CAMERA_AF_PASSIVE_FOCUSED: u8 = 2;
pub const ONEIOS_CAMERA_AF_ACTIVE_SCAN: u8 = 3;
pub const ONEIOS_CAMERA_AF_FOCUSED_LOCKED: u8 = 4;
pub const ONEIOS_CAMERA_AF_NOT_FOCUSED_LOCKED: u8 = 5;
pub const ONEIOS_CAMERA_AF_PASSIVE_UNFOCUSED: u8 = 6;
pub const ONEIOS_CAMERA_AWB_INACTIVE: u8 = 0;
pub const ONEIOS_CAMERA_AWB_SEARCHING: u8 = 1;
pub const ONEIOS_CAMERA_AWB_CONVERGED: u8 = 2;
pub const ONEIOS_CAMERA_AWB_LOCKED: u8 = 3;

/// The frame's capture result a reader gets after the header ([`ONEIOS_CAMERA_META`]).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OneiosCameraMeta {
    pub magic: u32,
    pub known: u32,
    pub sensitivity: u32,
    pub boost: u32,
    pub sensitivity_max: u32,
    pub aperture_milli: u32,
    pub exposure_ns: u64,
    pub frame_ns: u64,
    pub focal_um: u32,
    pub cct_k: u32,
    pub ae_state: u8,
    pub af_state: u8,
    pub awb_state: u8,
    /// [`ONEIOS_CAMERA_META_PHYSICAL`]: the physical camera's id, 0-254 (was `reserved`)
    pub physical: u8,
    pub gains_milli: [u32; 4],
    /// [`ONEIOS_CAMERA_META_ZOOM`]: the zoom ratio the frame shows x 1000 (was `reserved2`)
    pub zoom_milli: u32,
}

/// The 120-byte frame header `read()` gives (NCFRAME1), then the picture.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OneiosCameraFrame {
    pub magic: [u8; 8],
    pub header_bytes: u32,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
    pub orientation: u32,
    pub facing: u32,
    pub sequence: u64,
    pub time: u64,
    pub exposure_lines: u32,
    pub line_ns: u32,
    pub gain: u32,
    pub gain_unity: u32,
    pub gain_max: u32,
    pub fps: u32,
    pub host_time_lo: u32,
    pub host_time_hi: u32,
    pub margin: u32,
    pub sensor: u32,
    pub focus: u32,
    pub mode: u32,
    /// (focus_min) 0, or [`ONEIOS_CAMERA_STILL_FRAME`] | the tag of a still
    pub still: u32,
    pub focus_max: u32,
    pub sensor_w: u32,
    pub sensor_h: u32,
}

/// One `write()`: a command and its arguments.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OneiosCameraCommand {
    pub command: u32,
    /// of what follows this structure (0)
    pub bytes: u32,
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub d: u32,
}

const _: () = assert!(std::mem::size_of::<OneiosCameraFrame>() == 120, "the frame header is 120 bytes (NCFRAME1)");
const _: () = assert!(std::mem::size_of::<OneiosCameraCommand>() == 24, "the command is 24 bytes (NCFRAME1)");
const _: () = assert!(
    std::mem::size_of::<OneiosCameraMeta>() + 120 == ONEIOS_CAMERA_HEADER_META_BYTES as usize,
    "the capture result block is 72 bytes"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles() {
        assert_eq!(Role::from_name("tele5"), Role::Tele5);
        assert_eq!(Role::from_name("other"), Role::None);
        assert_eq!(Role::from_name("none"), Role::None);
        assert_eq!(Role::Ultrawide.name(), "ultrawide");
        assert_eq!(Role::name_of(99), "other");
        assert_eq!(Role::from_wire(6), Some(Role::Other));
        assert_eq!(Role::from_wire(7), None);
    }

    #[test]
    fn exposure_words() {
        assert_eq!(exposure_unpack(exposure_pack(125, -2000)), (125, -2000));
        assert_eq!(exposure_unpack(exposure_pack(70_000, -9000)), (0xffff, OC_EXPOSURE_BIAS_MIN));
        assert_eq!(exposure_unpack(exposure_pack(0, 1500)), (0, 1500));
        assert_eq!(exposure_pack(0, 0), 0);
    }

    #[test]
    fn fit_and_room() {
        assert_eq!(room(0), OC_FRAME_BYTES_LEGACY);
        assert_eq!(room(u32::MAX), OC_FRAME_BYTES_MAX);
        assert_eq!(room(1000), 1000);
        // fits: unchanged
        assert_eq!(fit(3840, 2160, OC_FRAME_BYTES_MAX), (3840, 2160));
        assert_eq!(fit(4080, 3060, OC_FRAME_BYTES_MAX), (4080, 3060));
        assert_eq!(fit(1920, 1080, OC_FRAME_BYTES_LEGACY), (1920, 1080));
        // an older guest's room: the same shape, scaled down, within the room
        assert_eq!(fit(3840, 2160, OC_FRAME_BYTES_LEGACY), (1920, 1080));
        let (w, h) = fit(4032, 3024, OC_FRAME_BYTES_LEGACY);
        assert!(w <= 1920 && h <= 1080, "the legacy box: {w}x{h}");
        assert!(w * h * 3 / 2 <= OC_FRAME_BYTES_LEGACY && (f64::from(w) / f64::from(h) - 4.0 / 3.0).abs() < 0.01);
        // above the transport's box: scaled into it
        let (w, h) = fit(8160, 6120, u32::MAX);
        assert!(w <= OC_MAX_WIDTH && h <= OC_MAX_HEIGHT && w >= 4000, "{w}x{h}");
        // nonsense is left for the caller to refuse
        assert_eq!(fit(8, 4000, 100), (8, 4000));
    }

    #[test]
    fn the_capture_result_block() {
        // after the picture, 8-aligned; within the room a guest posts beyond its picture room
        assert_eq!(frame_meta_offset(2970), OC_FRAME_DATA + 2976);
        assert_eq!(frame_meta_offset(4080 * 3060 * 3 / 2), OC_FRAME_DATA + 18_727_200);
        assert!(frame_meta_offset(OC_FRAME_BYTES_MAX) + OC_META_BYTES_V2 <= OC_BUFFER_BYTES + OC_FRAME_META_ROOM);
        let mut m = OcFrameMeta::new();
        assert_eq!((m.magic, m.version, m.bytes, m.known), (OC_META_MAGIC, 2, 80, 0));
        assert_eq!(m.effective_iso(), 0);
        (m.sensitivity, m.boost, m.known) = (100, 125, OC_META_SENSITIVITY);
        assert_eq!(m.effective_iso(), 100, "the boost only with its bit");
        m.known |= OC_META_BOOST;
        assert_eq!(m.effective_iso(), 125);
        m.boost = 0;
        assert_eq!(m.effective_iso(), 100, "a boost of 0 is none");
        let b = m.as_bytes();
        assert_eq!(&b[0..4], b"OCM1");
        assert_eq!(OcFrameMeta::read_from(b), m);
        // the flag stays clear of the format and the still's tag
        let f = still_format(OC_FMT_NV12, 0xffff) | OC_FRAME_META;
        assert_eq!((f & OC_FMT_MASK, frame_still_tag(f)), (OC_FMT_NV12, 0xffff));
        assert_eq!(frame_still_tag(OC_FMT_NV12 | OC_FRAME_META), 0);
    }

    #[test]
    fn the_second_camera() {
        // within the pixels of 1920x1440 and the guest's room, at most 30 fps
        assert_eq!(second_cap(1920, 1080, 30, OC_FRAME_BYTES_MAX), (1920, 1080, 30, 1920 * 1440 * 3 / 2));
        assert_eq!(second_cap(1280, 720, 0, 0), (1280, 720, 30, OC_FRAME_BYTES_LEGACY));
        assert_eq!(second_cap(640, 480, 60, 0).2, 30);
        assert_eq!(second_cap(640, 480, 24, 0).2, 24);
        let (w, h, _, room) = second_cap(4032, 3024, 30, OC_FRAME_BYTES_MAX);
        assert!(w * h * 3 / 2 <= room && room == 1920 * 1440 * 3 / 2, "{w}x{h}");
        assert!((f64::from(w) / f64::from(h) - 4.0 / 3.0).abs() < 0.01);
        // a smaller guest room wins
        assert_eq!(second_cap(1920, 1440, 30, 1000).3, 1000);
        // beside a stream of at most 2560x1440 at 30 fps
        assert!(second_beside(1920, 1080, 30) && second_beside(2560, 1440, 30) && second_beside(1440, 2560, 24));
        assert!(!second_beside(3840, 2160, 30) && !second_beside(1920, 1080, 60));
    }

    #[test]
    fn bytes() {
        let f = OcFrame { magic: OC_FRAME_MAGIC, sequence: 7, ..Default::default() };
        let b = f.as_bytes();
        assert_eq!(&b[0..4], b"OCF1");
        assert_eq!(OcFrame::read_from(b), f);
        assert_eq!(OcFrame::read_from(&b[..4]).magic, OC_FRAME_MAGIC);
        assert_eq!(OcFrame::read_from(&b[..4]).sequence, 0);
    }
}
