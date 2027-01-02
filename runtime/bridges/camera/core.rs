// SPDX-License-Identifier: MIT
//! The camera helper's core: one back end, one running stream, its frames converted to NV12 straight into the ring.
//! Also the test back end (a moving picture without a camera).
use crate::cam_log;
use crate::convert::{yuv_to_nv12, Yuv};
use crate::meta::{assign_roles, CamInfo, CAM_MAX_LIST, CAM_STILL_MAX_HEIGHT, CAM_STILL_MAX_WIDTH};
use crate::msg::{CameraControl, ControlState};
#[cfg(test)]
use crate::proto::OC_FRAME_BYTES_MAX;
use crate::proto::{OcFrame, Role, OC_FACING_BACK, OC_FACING_FRONT, OC_FMT_NV12, OC_FRAME_MAGIC};
use crate::proto::{
    CAM_HELPER_PREVIEW_BYTES_MAX, CAM_HELPER_PREVIEW_MAX_HEIGHT, CAM_HELPER_PREVIEW_MAX_WIDTH, OC_MAX_HEIGHT,
    OC_MAX_WIDTH,
};
use crate::proto::{OC_FMT_RAW16, OC_RAW_HEADER_BYTES, OC_RAW_STILL_BYTES_MAX};
use crate::ring::{RingWriter, CAM_RING_SLOTS, CAM_RING_STILL_SLOTS};
use crate::util::{monotonic_ns, sleep_until, strerror};
use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

/// Optional direct packed producer path. Unsupported sinks must not invoke the producer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackedWrite {
    Unsupported,
    Committed,
}

/// The producer synchronously fills the exact packed NV12 slice and returns this
/// frame's correlated control/member feedback. Failure must never publish pixels.
pub type PackedProducer<'a> = dyn FnMut(&mut [u8]) -> Result<u32, i32> + 'a;
/// Packed frames with optional exact applied zoom, atomically committed with their feedback.
pub type PackedZoomProducer<'a> = dyn FnMut(&mut [u8]) -> Result<(u32, u32), i32> + 'a;

/// Where a back end's pictures go: the core's stream.
pub trait FrameSink: Send + Sync {
    /// One picture of the stream and the sensor's time for it (a back end's thread).
    fn frame(&self, picture: &Yuv<'_>, timestamp_ns: u64);
    fn frame_with_feedback(&self, picture: &Yuv<'_>, timestamp_ns: u64, _feedback: u32) {
        self.frame(picture, timestamp_ns);
    }
    fn frame_with_zoom(&self, picture: &Yuv<'_>, timestamp_ns: u64, feedback: u32, _zoom_milli: u32) {
        self.frame_with_feedback(picture, timestamp_ns, feedback);
    }
    /// Allow a backend which already produces packed NV12 to write the next ring
    /// slot directly. Only the normal fixed-video Core sink implements this; test/diagnostic
    /// sinks keep their staging-buffer path.
    fn write_packed_nv12(
        &self,
        _size: (usize, usize),
        _timestamp_ns: u64,
        _produce: &mut PackedProducer<'_>,
    ) -> Result<PackedWrite, i32> {
        Ok(PackedWrite::Unsupported)
    }
    fn write_packed_nv12_with_zoom(
        &self,
        size: (usize, usize),
        timestamp_ns: u64,
        produce: &mut PackedZoomProducer<'_>,
    ) -> Result<PackedWrite, i32> {
        self.write_packed_nv12(size, timestamp_ns, &mut |pixels| produce(pixels).map(|(feedback, _)| feedback))
    }
    /// One full-resolution still capture picture from the dedicated still output stream, tagged with `tag`.
    fn still(&self, _picture: &Yuv<'_>, _timestamp_ns: u64, _bias_milli: i32, _tag: u32) {}
    /// Actual member from this capture result, zero on an ordinary physical session.
    fn still_with_member(&self, picture: &Yuv<'_>, timestamp_ns: u64, bias: i32, tag: u32, _member: u32) {
        self.still(picture, timestamp_ns, bias, tag);
    }
    fn still_with_zoom(
        &self,
        picture: &Yuv<'_>,
        timestamp_ns: u64,
        bias: i32,
        tag: u32,
        member: u32,
        _zoom_milli: u32,
    ) {
        self.still_with_member(picture, timestamp_ns, bias, tag, member);
    }
    /// A calibrated native Bayer still, separate from the processed preview.
    #[allow(clippy::too_many_arguments)]
    fn raw_still(
        &self,
        _samples: &[u8],
        _stride_bytes: usize,
        _width: usize,
        _height: usize,
        _metadata: &[u8],
        _timestamp_ns: u64,
        _bias_milli: i32,
        _tag: u32,
    ) {
    }
    /// The stream ended by itself, with this errno. Called on a back end's thread: it must not call stop().
    fn error(&self, errno: i32);
}

/// One provider-owned unbound parent and its calibrated members. The parent carries the
/// exact recording tuple. A physical member need not advertise that tuple as a *bound* stream.
#[derive(Clone)]
pub struct LogicalVideoGroup {
    pub parent: CamInfo,
    pub members: Vec<(String, Role)>,
    /// Global UI ratio (1000=1×), not a claim about the active sensor. Applies before first request.
    pub initial_zoom_milli: u32,
    /// Experimental PRIVATE + YUV preview route, returned only by an explicitly enabled backend.
    /// Indicates exact session eligibility, not proof that any member sustained the chosen cadence.
    pub private_video: bool,
}

impl LogicalVideoGroup {
    pub(crate) fn supports_exact_mode(&self, w: i32, h: i32, fps: i32) -> bool {
        if self.private_video {
            crate::backend_hal::private_video::SplitMode::new(w, h, fps)
                .is_some_and(|mode| mode.advertised(&self.parent))
        } else {
            self.parent.logical_fixed_video_request(w, h, fps)
        }
    }

    pub(crate) fn initial_zoom(&self) -> Option<f32> {
        let zoom = self.initial_zoom_milli as f32 / 1000.;
        let (min, max) = self.parent.zoom_range?;
        ((600..=5000).contains(&self.initial_zoom_milli)
            && min.is_finite()
            && max.is_finite()
            && min > 0.
            && (min..=max).contains(&zoom))
        .then_some(zoom)
    }

    pub(crate) fn valid_mask(&self) -> Option<u8> {
        if self.parent.role != Role::Wide
            || !self.parent.logical
            || self.parent.facing != OC_FACING_BACK
            || self.parent.id.is_empty()
            || !self.parent.parent.is_empty()
            || self.members.len() != 4
        {
            return None;
        }
        let mut bits = 0;
        for (i, (id, r)) in self.members.iter().enumerate() {
            if !matches!(r, Role::Wide | Role::Ultrawide | Role::Tele3 | Role::Tele5)
                || id.is_empty()
                || id.len() >= 128
                || id.contains('\0')
                || *id == self.parent.id
                || self.members[..i].iter().any(|(old, _)| old == id)
                || bits & (1 << *r as u8) != 0
            {
                return None;
            }
            bits |= 1 << *r as u8;
        }
        Some(bits)
    }
}

/// A way to the cameras (`cam_backend`).
pub trait Backend: Send {
    fn name(&self) -> &'static str;
    /// The cameras, at most `max` (an errno on failure).
    fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32>;
    /// Select a backend-local camera before negotiating sizes and controls. Only a fallback
    /// backend may choose a second route after an open failed.
    fn select_for_start(&mut self, listed: &CamInfo, previous_error: Option<i32>) -> Result<CamInfo, i32> {
        match previous_error {
            None => Ok(listed.clone()),
            Some(err) => Err(err),
        }
    }
    /// Returns an independently verified logical route, never a physical device substituted by role.
    fn logical_video_group(&self, _listed: &CamInfo, _w: i32, _h: i32, _fps: i32) -> Option<LogicalVideoGroup> {
        None
    }
    /// A separately qualified native preview + processed still on the same parent, never inferred from Video.
    fn logical_photo_group(&self, _listed: &CamInfo) -> Option<LogicalVideoGroup> {
        None
    }
    /// Explicit S26 Ultra capacity and individually queried high-resolution photo pairs.
    fn highres_photo_capacity(&self) -> bool {
        false
    }
    fn highres_photo_group(&self, _listed: &CamInfo, _size: (u32, u32)) -> Option<LogicalVideoGroup> {
        None
    }
    /// Experimental LGV2-only logical route. Default deny: no global format map or CPU-YUV
    /// recording predicate is sufficient to authorize opening a PRIVATE session.
    fn private_logical_video_group(&self, _listed: &CamInfo, _w: i32, _h: i32, _fps: i32) -> Option<LogicalVideoGroup> {
        None
    }
    /// Selects the explicitly requested logical lane for this call to start only.
    fn arm_logical_group(&mut self, _group: Option<LogicalVideoGroup>) {}
    /// Opens `camera` and streams `width` x `height` at `fps_lo`-`fps_hi` into `sink`.
    /// A failed start must leave no active capture. EOPNOTSUPP means the stream
    /// configuration was refused and one smaller, same-lens mode can be tried.
    fn start(
        &mut self,
        camera: &CamInfo,
        width: i32,
        height: i32,
        fps_lo: i32,
        fps_hi: i32,
        sink: Arc<dyn FrameSink>,
    ) -> Result<(), i32>;
    /// Closes the camera; returns when no frame callback runs any more.
    fn stop(&mut self);
    /// Exact recording/probe contract for the next start. Best-effort preview leaves this off.
    fn set_fixed_video(&mut self, _enabled: bool) {}
    /// Requests an optional second YUV still output stream (`None` = preview-only) for the next `start`.
    fn set_still(&mut self, _size: Option<(i32, i32)>) {}
    fn set_raw_still(&mut self, _enabled: bool) {}
    /// Negotiated still output stream dimensions for the active stream (`None` when preview-only).
    fn still_size(&self) -> Option<(i32, i32)> {
        None
    }
    /// Triggers a still capture on the active stream's dedicated still output (`ENOSYS` when unsupported).
    fn request_still(&mut self, _bias_milli: i32, _tag: u32) -> Result<(), i32> {
        Err(libc::ENOSYS)
    }
    /// Sets the camera's torch / flashlight level (`0` = off, `1..=1000` = brightness in milli-units).
    fn set_torch(&mut self, _camera: &CamInfo, _level_milli: u32) -> Result<(), i32> {
        Err(libc::ENOSYS)
    }
    /// Applies a live capture control override (AF, AE, exposure bias, ISO, duration, zoom, flash).
    fn set_control(&mut self, _control: CameraControl) -> Result<(), i32> {
        Err(libc::ENOSYS)
    }
}

/// The back end of a name (`cam_core_init`): "auto" or none (the NDK while system_server runs, else the provider
/// HAL; on a host the test back end), "ndk", "hal", "test". None for another name.
pub fn backend_by_name(name: Option<&str>) -> Option<Box<dyn Backend>> {
    match name.unwrap_or("auto") {
        "auto" => Some(auto_backend()),
        "test" => Some(Box::new(TestBackend::default())),
        #[cfg(target_os = "android")]
        "ndk" => Some(Box::new(crate::backend_ndk::NdkBackend::default())),
        #[cfg(target_os = "android")]
        "hal" => Some(Box::new(crate::backend_hal::HalBackend::default())),
        // The provider over HIDL, for vendor images without the AIDL one.
        "hidl" => Some(Box::new(crate::backend_hidl::HidlBackend::default())),
        _ => None,
    }
}

/// Tries a primary backend first and falls back transparently to a secondary backend whenever the primary cannot
/// enumerate cameras (e.g. HIDL-only Android device with no AIDL `ICameraProvider`, or `cameraserver` stopped) or
/// refuses access (`EACCES`/`EPERM`/`ENOENT`/`ENOSYS`/`ENODEV`). Preserves exact primary behavior on devices where
/// the primary succeeds (e.g. S24 Ultra takeover -> AIDL HAL `internal/0`).
pub struct FallbackBackend {
    primary: Box<dyn Backend>,
    secondary: Box<dyn Backend>,
    allow_secondary: Box<dyn Fn() -> bool + Send>,
    use_secondary: bool,
    secondary_opened: bool,
    secondary_cameras: Vec<CamInfo>,
    fixed_video: bool,
}

impl FallbackBackend {
    pub fn new(primary: Box<dyn Backend>, secondary: Box<dyn Backend>) -> Self {
        Self::with_gate(primary, secondary, Box::new(|| true))
    }

    pub fn with_gate(
        primary: Box<dyn Backend>,
        secondary: Box<dyn Backend>,
        allow_secondary: Box<dyn Fn() -> bool + Send>,
    ) -> Self {
        Self {
            primary,
            secondary,
            allow_secondary,
            use_secondary: false,
            secondary_opened: false,
            secondary_cameras: Vec::new(),
            fixed_video: false,
        }
    }

    fn should_fallback_on_start(errno: i32) -> bool {
        matches!(errno, libc::EACCES | libc::EPERM | libc::ENOENT | libc::ENOSYS | libc::ENODEV)
    }

    fn match_secondary(&self, camera: &CamInfo) -> Option<CamInfo> {
        self.secondary_cameras
            .iter()
            .find(|c| {
                c.facing == camera.facing
                    && c.role == camera.role
                    && ((!self.fixed_video && !matches!(camera.role, Role::None | Role::Other))
                        || (c.id == camera.id && c.parent == camera.parent))
            })
            .cloned()
    }
}

impl Backend for FallbackBackend {
    fn name(&self) -> &'static str {
        if self.use_secondary {
            self.secondary.name()
        } else {
            self.primary.name()
        }
    }

    fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
        self.secondary_cameras.clear();
        self.secondary_opened = false;
        match self.primary.list(max) {
            Ok(cams) if !cams.is_empty() => {
                self.use_secondary = false;
                Ok(cams)
            }
            primary_res => {
                let reason = match &primary_res {
                    Ok(_) => "0 cameras".to_owned(),
                    Err(e) => strerror(*e),
                };
                if !(self.allow_secondary)() {
                    cam_log!(
                        "{}: unavailable ({reason}); skipping {} fallback (secondary service not running)",
                        self.primary.name(),
                        self.secondary.name()
                    );
                    self.use_secondary = false;
                    return primary_res;
                }
                cam_log!("{}: unavailable ({reason}); trying {} fallback", self.primary.name(), self.secondary.name());
                match self.secondary.list(max) {
                    Ok(cams) if !cams.is_empty() => {
                        self.use_secondary = true;
                        Ok(cams)
                    }
                    Ok(empty) => {
                        self.use_secondary = false;
                        primary_res.or(Ok(empty))
                    }
                    Err(sec_err) => {
                        cam_log!("{}: fallback failed: {}", self.secondary.name(), strerror(sec_err));
                        self.use_secondary = false;
                        primary_res
                    }
                }
            }
        }
    }

    fn select_for_start(&mut self, listed: &CamInfo, previous_error: Option<i32>) -> Result<CamInfo, i32> {
        if let Some(err) = previous_error {
            if self.use_secondary || !Self::should_fallback_on_start(err) || !(self.allow_secondary)() {
                return Err(err);
            }
            if self.secondary_cameras.is_empty() {
                self.secondary_cameras = enumerate(&mut *self.secondary).map_err(|_| err)?;
            }
            let target = self.match_secondary(listed).ok_or(err)?;
            cam_log!(
                "{}: start failed ({}); trying {} fallback for {}",
                self.primary.name(),
                strerror(err),
                self.secondary.name(),
                target.role.name()
            );
            self.use_secondary = true;
            self.secondary_opened = false;
            return Ok(target);
        }
        // If enumeration itself failed over, `listed` is already a secondary ID. After an
        // open-time failover the guest still selects roles from the original list.
        if self.use_secondary && !self.secondary_cameras.is_empty() {
            if self.secondary_opened && (self.allow_secondary)() {
                if let Some(target) = self.match_secondary(listed) {
                    return Ok(target);
                }
            }
            // The fallback failed, became unavailable, or lacks this lens. Try the primary.
            self.use_secondary = false;
        }
        Ok(listed.clone())
    }

    fn logical_video_group(&self, listed: &CamInfo, w: i32, h: i32, fps: i32) -> Option<LogicalVideoGroup> {
        if self.use_secondary {
            self.secondary.logical_video_group(listed, w, h, fps)
        } else {
            self.primary.logical_video_group(listed, w, h, fps)
        }
    }

    fn logical_photo_group(&self, listed: &CamInfo) -> Option<LogicalVideoGroup> {
        if self.use_secondary {
            self.secondary.logical_photo_group(listed)
        } else {
            self.primary.logical_photo_group(listed)
        }
    }

    fn highres_photo_capacity(&self) -> bool {
        self.primary.highres_photo_capacity() || self.secondary.highres_photo_capacity()
    }

    fn highres_photo_group(&self, listed: &CamInfo, size: (u32, u32)) -> Option<LogicalVideoGroup> {
        if self.use_secondary {
            self.secondary.highres_photo_group(listed, size)
        } else {
            self.primary.highres_photo_group(listed, size)
        }
    }

    fn private_logical_video_group(&self, listed: &CamInfo, w: i32, h: i32, fps: i32) -> Option<LogicalVideoGroup> {
        if self.use_secondary {
            self.secondary.private_logical_video_group(listed, w, h, fps)
        } else {
            self.primary.private_logical_video_group(listed, w, h, fps)
        }
    }

    fn arm_logical_group(&mut self, group: Option<LogicalVideoGroup>) {
        if self.use_secondary {
            self.secondary.arm_logical_group(group);
        } else {
            self.primary.arm_logical_group(group);
        }
    }

    fn start(
        &mut self,
        camera: &CamInfo,
        width: i32,
        height: i32,
        fps_lo: i32,
        fps_hi: i32,
        sink: Arc<dyn FrameSink>,
    ) -> Result<(), i32> {
        if self.use_secondary {
            let result = self.secondary.start(camera, width, height, fps_lo, fps_hi, sink);
            self.secondary_opened = result.is_ok();
            result
        } else {
            self.primary.start(camera, width, height, fps_lo, fps_hi, sink)
        }
    }

    fn stop(&mut self) {
        if self.use_secondary {
            self.secondary.stop();
        } else {
            self.primary.stop();
        }
    }

    fn set_fixed_video(&mut self, enabled: bool) {
        self.fixed_video = enabled;
        self.primary.set_fixed_video(enabled);
        self.secondary.set_fixed_video(enabled);
    }

    fn set_still(&mut self, size: Option<(i32, i32)>) {
        self.primary.set_still(size);
        self.secondary.set_still(size);
    }

    fn set_raw_still(&mut self, enabled: bool) {
        self.primary.set_raw_still(enabled);
        self.secondary.set_raw_still(enabled);
    }

    fn still_size(&self) -> Option<(i32, i32)> {
        if self.use_secondary {
            self.secondary.still_size()
        } else {
            self.primary.still_size()
        }
    }

    fn request_still(&mut self, bias_milli: i32, tag: u32) -> Result<(), i32> {
        if self.use_secondary {
            self.secondary.request_still(bias_milli, tag)
        } else {
            self.primary.request_still(bias_milli, tag)
        }
    }

    fn set_torch(&mut self, camera: &CamInfo, level_milli: u32) -> Result<(), i32> {
        if self.use_secondary {
            // A torch can use another rear flash even when it cannot supply the requested lens.
            let target = self
                .match_secondary(camera)
                .or_else(|| {
                    self.secondary_cameras.iter().find(|c| c.facing == camera.facing && c.flash_available).cloned()
                })
                .unwrap_or_else(|| camera.clone());
            self.secondary.set_torch(&target, level_milli)
        } else {
            self.primary.set_torch(camera, level_milli)
        }
    }

    fn set_control(&mut self, control: CameraControl) -> Result<(), i32> {
        if self.use_secondary {
            self.secondary.set_control(control)
        } else {
            self.primary.set_control(control)
        }
    }
}

#[cfg(target_os = "android")]
fn auto_backend() -> Box<dyn Backend> {
    auto_with_hal(hal_then_hidl(crate::backend_hal::HalBackend::default()))
}

/// The provider HAL: the AIDL `ICameraProvider`, else (a HIDL-only vendor image such as the Galaxy S22 Ultra's)
/// the HIDL one.
#[cfg(target_os = "android")]
fn hal_then_hidl(aidl: crate::backend_hal::HalBackend) -> Box<dyn Backend> {
    Box::new(FallbackBackend::new(Box::new(aidl), Box::new(crate::backend_hidl::HidlBackend::default())))
}

#[cfg(target_os = "android")]
fn auto_with_hal(hal: Box<dyn Backend>) -> Box<dyn Backend> {
    // With Android's framework running, prefer Camera2 NDK (cameraserver tracks clients and works on both AIDL
    // and HIDL devices) and fall back to direct AIDL ICameraProvider HAL if cameraserver denies access.
    // In a takeover session (system_server stopped), prefer direct AIDL HAL and fall back to NDK if the device
    // exposes only a HIDL camera provider while cameraserver is still up.
    if system_server_running() {
        Box::new(FallbackBackend::new(Box::new(crate::backend_ndk::NdkBackend::default()), hal))
    } else {
        // In takeover mode, only fall back from AIDL HAL to Camera2 NDK if cameraserver is actually running
        // (e.g. a HIDL-only device where cameraserver stayed up); never stall on a stopped cameraserver.
        Box::new(FallbackBackend::with_gate(
            hal,
            Box::new(crate::backend_ndk::NdkBackend::default()),
            Box::new(cameraserver_running),
        ))
    }
}

#[cfg(not(target_os = "android"))]
fn auto_backend() -> Box<dyn Backend> {
    Box::new(TestBackend::default())
}

fn enumerate(backend: &mut dyn Backend) -> Result<Vec<CamInfo>, i32> {
    let mut cameras = backend.list(CAM_MAX_LIST)?;
    cameras.truncate(CAM_MAX_LIST);
    assign_roles(&mut cameras);
    Ok(cameras)
}

/// Enumerate without attaching a streaming core, allocating a ring, claiming provider
/// callbacks, changing Android service state or owning a torch.
pub(crate) fn inventory(name: &str) -> Result<Vec<CamInfo>, i32> {
    let mut backend: Box<dyn Backend> = match name {
        #[cfg(target_os = "android")]
        "auto" => auto_with_hal(hal_then_hidl(crate::backend_hal::HalBackend::default().for_inventory())),
        #[cfg(target_os = "android")]
        // The provider HAL, AIDL first and, on a HIDL-only vendor image (Galaxy S22 Ultra), the HIDL provider: `sync-v54`
        // enumerates with `--backend hal` and must not need the AIDL service.
        "hal" => hal_then_hidl(crate::backend_hal::HalBackend::default().for_inventory()),
        "hidl" => Box::new(crate::backend_hidl::HidlBackend::default()),
        // A host's default backend is synthetic. Require explicit opt-in for test records.
        "test" | "ndk" => backend_by_name(Some(name)).ok_or(libc::ENODEV)?,
        _ => return Err(libc::ENODEV),
    };
    enumerate(&mut *backend)
}

pub(crate) fn process_cmdline_matches(cmdline: &[u8], expected: &[u8]) -> bool {
    let first = &cmdline[..cmdline.len().min(256)];
    let Some(arg0) = first.split(|&b| b == 0 || b == b'\n').next() else {
        return false;
    };
    arg0 == expected || arg0.rsplit(|&b| b == b'/').next() == Some(expected)
}

fn process_running(expected: &[u8]) -> bool {
    let Ok(proc) = std::fs::read_dir("/proc") else { return false };
    proc.flatten().any(|e| {
        let name = e.file_name();
        let name = name.as_encoded_bytes();
        if !(b'1'..=b'9').contains(&name.first().copied().unwrap_or(0)) {
            return false;
        }
        let Ok(cmdline) = std::fs::read(e.path().join("cmdline")) else { return false };
        process_cmdline_matches(&cmdline, expected)
    })
}

/// What the `permission_checker` stub answers for a transaction of `IPermissionChecker` (AIDL order: checkPermission = 1,
/// finishDataDelivery = 2, checkOp = 3): `Some(true)` an int result follows the status header, `Some(false)` the status
/// header only, `None` an unknown transaction. Every question is answered "granted" (PERMISSION_GRANTED = 0).
pub fn permission_stub_reply(code: u32) -> Option<bool> {
    match code {
        1 | 3 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

/// Whether One UI's framework runs: a process whose first argument is "system_server" (`cam_system_server_running`).
pub fn system_server_running() -> bool {
    process_running(b"system_server")
}

/// Whether Android's `cameraserver` daemon is running (stopped in takeover mode on S24 Ultra).
pub fn cameraserver_running() -> bool {
    process_running(b"cameraserver")
}

// ---- the stream --------------------------------------------------------------------------------------------------
/// What the core tells its owner: a frame was committed (its sequence), a still was committed (`sequence, tag`),
/// or the stream ended (an errno).
pub type FrameNote = Box<dyn Fn(u64) + Send + Sync>;
pub type StillNote = Box<dyn Fn(u64, u32) + Send + Sync>;
pub type ErrorNote = Box<dyn Fn(i32) + Send + Sync>;

struct StreamState {
    ring: RingWriter,
    running: bool,
    role: Role,
    orientation: u32,
    fps: u32,
    /// of the newest frame; goes on over a stop and start
    sequence: u64,
    /// of the newest still frame; goes on over a stop and start
    still_sequence: u64,
    fixed_geometry: Option<(usize, usize)>,
    highres_still: Option<(usize, usize)>,
    video_rejected: u64,
    /// since the start
    frames: u64,
    /// sensor time of the first and the newest frame
    first_ns: u64,
    last_ns: u64,
}

impl StreamState {
    fn preview_header(&self, (w, h): (usize, usize), bytes: usize, timestamp_ns: u64, sequence: u64) -> OcFrame {
        OcFrame {
            magic: OC_FRAME_MAGIC,
            sequence,
            timestamp_ns,
            width: w as u32,
            height: h as u32,
            stride: w as u32,
            format: OC_FMT_NV12,
            bytes: bytes as u32,
            role: self.role as u32,
            orientation: self.orientation,
            fps: self.fps,
            ..Default::default()
        }
    }

    fn preview_committed(&mut self, frame: &OcFrame) -> bool {
        self.sequence = frame.sequence;
        self.frames += 1;
        let first = self.frames == 1;
        if first {
            self.first_ns = frame.timestamp_ns;
        }
        self.last_ns = frame.timestamp_ns;
        first
    }
}

struct Stream {
    backend: &'static str,
    state: Mutex<StreamState>,
    on_frame: Option<FrameNote>,
    on_still: Mutex<Option<StillNote>>,
    on_error: Option<ErrorNote>,
}

impl Stream {
    fn lock(&self) -> MutexGuard<'_, StreamState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note_preview(&self, frame: &OcFrame, first: bool) {
        if first && self.backend != "test" {
            cam_log!(
                "{}: first frame {}x{} (seq {}, ts={})",
                self.backend,
                frame.width,
                frame.height,
                frame.sequence,
                frame.timestamp_ns
            );
            let _ = io::Write::flush(&mut io::stderr());
        }
        if let Some(note) = &self.on_frame {
            note(frame.sequence);
        }
    }
}

impl FrameSink for Stream {
    fn frame(&self, picture: &Yuv<'_>, timestamp_ns: u64) {
        self.frame_with_feedback(picture, timestamp_ns, 0);
    }

    fn frame_with_feedback(&self, picture: &Yuv<'_>, timestamp_ns: u64, feedback: u32) {
        self.frame_with_zoom(picture, timestamp_ns, feedback, 0)
    }

    fn frame_with_zoom(&self, picture: &Yuv<'_>, timestamp_ns: u64, feedback: u32, zoom_milli: u32) {
        let (frame, first) = {
            let mut s = self.lock();
            let (w, h) = (picture.width, picture.height);
            if s.running
                && s.fixed_geometry.is_some_and(|wh| wh != (w, h) || timestamp_ns == 0 || timestamp_ns <= s.last_ns)
            {
                s.video_rejected += 1;
                return;
            }
            if !s.running || w == 0 || h == 0 || w & 1 != 0 || h & 1 != 0 {
                return;
            }
            let Some(bytes) = w.checked_mul(h).and_then(|n| n.checked_mul(3)).map(|n| n / 2) else {
                return;
            };
            if bytes > s.ring.slot_bytes() as usize {
                return;
            }
            let slot = s.ring.begin();
            yuv_to_nv12(picture, s.ring.picture(slot), w);
            s.sequence += 1;
            let mut frame = s.preview_header((w, h), bytes, timestamp_ns, s.sequence);
            frame.reserved[1] = feedback;
            s.ring.commit_with_zoom(slot, &frame, zoom_milli);
            (frame, s.preview_committed(&frame))
        };
        self.note_preview(&frame, first);
    }

    fn write_packed_nv12(
        &self,
        size: (usize, usize),
        timestamp_ns: u64,
        produce: &mut PackedProducer<'_>,
    ) -> Result<PackedWrite, i32> {
        self.write_packed_nv12_with_zoom(size, timestamp_ns, &mut |pixels| {
            produce(pixels).map(|feedback| (feedback, 0))
        })
    }
    fn write_packed_nv12_with_zoom(
        &self,
        (w, h): (usize, usize),
        timestamp_ns: u64,
        produce: &mut PackedZoomProducer<'_>,
    ) -> Result<PackedWrite, i32> {
        let (frame, first) = {
            let mut s = self.lock();
            if !s.running {
                return Err(libc::ECANCELED);
            }
            if s.fixed_geometry != Some((w, h)) || timestamp_ns == 0 || timestamp_ns <= s.last_ns {
                s.video_rejected += 1;
                return Err(libc::EPROTO);
            }
            if w == 0 || h == 0 || w & 1 != 0 || h & 1 != 0 {
                return Err(libc::EINVAL);
            }
            let bytes = w.checked_mul(h).and_then(|n| n.checked_mul(3)).map(|n| n / 2).ok_or(libc::EOVERFLOW)?;
            if bytes > s.ring.slot_bytes() as usize {
                return Err(libc::EMSGSIZE);
            }
            let sequence = s.sequence.checked_add(1).ok_or(libc::EOVERFLOW)?;
            let mut frame = s.preview_header((w, h), bytes, timestamp_ns, sequence);
            // Hold the Core stream mutex through the synchronous producer, so neither
            // stop/restart nor another writer can publish into this reservation.
            let mut reservation = s.ring.reserve_preview();
            let (feedback, zoom_milli) = produce(&mut reservation.pixels()[..bytes])?;
            frame.reserved[1] = feedback;
            reservation.commit(&frame, zoom_milli);
            (frame, s.preview_committed(&frame))
        };
        self.note_preview(&frame, first);
        Ok(PackedWrite::Committed)
    }

    fn still(&self, picture: &Yuv<'_>, timestamp_ns: u64, bias_milli: i32, tag: u32) {
        self.still_with_member(picture, timestamp_ns, bias_milli, tag, 0);
    }
    fn still_with_member(&self, picture: &Yuv<'_>, timestamp_ns: u64, bias_milli: i32, tag: u32, member: u32) {
        self.still_with_zoom(picture, timestamp_ns, bias_milli, tag, member, 0)
    }

    fn still_with_zoom(
        &self,
        picture: &Yuv<'_>,
        timestamp_ns: u64,
        bias_milli: i32,
        tag: u32,
        member: u32,
        zoom_milli: u32,
    ) {
        self.publish_still(
            (picture.width, picture.height),
            timestamp_ns,
            bias_milli,
            tag,
            (OC_FMT_NV12, member, zoom_milli),
            |dst| yuv_to_nv12(picture, dst, picture.width),
        );
    }

    fn raw_still(
        &self,
        samples: &[u8],
        stride_bytes: usize,
        width: usize,
        height: usize,
        metadata: &[u8],
        timestamp_ns: u64,
        bias_milli: i32,
        tag: u32,
    ) {
        if metadata.len() != OC_RAW_HEADER_BYTES
            || !metadata.starts_with(b"RAW1")
            || width > CAM_STILL_MAX_WIDTH as usize
            || height > CAM_STILL_MAX_HEIGHT as usize
            || stride_bytes < width * 2
            || stride_bytes.saturating_mul(height.saturating_sub(1)).saturating_add(width * 2) > samples.len()
        {
            return;
        }
        self.publish_still((width, height), timestamp_ns, bias_milli, tag, (OC_FMT_RAW16, 0, 0), |dst| {
            let (header, raw) = dst.split_at_mut(OC_RAW_HEADER_BYTES);
            header.copy_from_slice(metadata);
            let row = width * 2;
            let rows = height.div_ceil(4);
            std::thread::scope(|scope| {
                for (i, strip) in raw.chunks_mut(rows * row).enumerate() {
                    scope.spawn(move || {
                        for (j, line) in strip.chunks_exact_mut(row).enumerate() {
                            let start = (i * rows + j) * stride_bytes;
                            line.copy_from_slice(&samples[start..start + row]);
                        }
                    });
                }
            });
        });
    }

    fn error(&self, errno: i32) {
        cam_log!("{}: the stream ended: {}", self.backend, strerror(errno));
        if let Some(note) = &self.on_error {
            note(errno);
        }
    }
}

impl Stream {
    fn publish_still(
        &self,
        (w, h): (usize, usize),
        timestamp_ns: u64,
        bias_milli: i32,
        tag: u32,
        (format, member, zoom_milli): (u32, u32, u32),
        write: impl FnOnce(&mut [u8]),
    ) {
        let (sequence, w, h) = {
            let mut s = self.lock();
            if !s.running
                || w == 0
                || h == 0
                || w & 1 != 0
                || h & 1 != 0
                || match s.highres_still {
                    Some(size) => {
                        size != (w, h)
                            || format != OC_FMT_NV12
                            || !crate::msg::highres_photo_frame_allowed((w as u32, h as u32), member, zoom_milli, true)
                            || timestamp_ns == 0
                            || tag == 0
                    }
                    None => w > CAM_STILL_MAX_WIDTH as usize || h > CAM_STILL_MAX_HEIGHT as usize,
                }
            {
                return;
            }
            let raw = format == OC_FMT_RAW16;
            let bytes = if raw { OC_RAW_HEADER_BYTES + w * h * 2 } else { w * h * 3 / 2 };
            if bytes > s.ring.still_slot_bytes() as usize {
                return;
            }
            let Some(slot) = s.ring.begin_still() else {
                return;
            };
            write(&mut s.ring.picture(slot)[..bytes]);
            s.still_sequence += 1;
            let mut frame = OcFrame {
                magic: OC_FRAME_MAGIC,
                sequence: s.still_sequence,
                timestamp_ns,
                width: w as u32,
                height: h as u32,
                stride: if raw { w as u32 * 2 } else { w as u32 },
                format,
                bytes: bytes as u32,
                role: if member == 0 { s.role as u32 } else { member },
                orientation: s.orientation,
                fps: s.fps,
                ..Default::default()
            };
            frame.set_still_tag(tag);
            frame.set_exposure_bias_milli(bias_milli);
            s.ring.commit_still_with_zoom(slot, &frame, zoom_milli);
            (s.still_sequence, w, h)
        };
        if self.backend != "test" {
            cam_log!(
                "{}: still {w}x{h} (seq {sequence}, tag={tag}, bias={bias_milli}mEV, format={format})",
                self.backend
            );
            let _ = io::Write::flush(&mut io::stderr());
        }
        let guard = self.on_still.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(note) = guard.as_ref() {
            note(sequence, tag);
        }
    }
}

/// A back end writing into a ring (`cam_core`).
pub struct Core {
    backend: Box<dyn Backend>,
    stream: Arc<Stream>,
    cameras: Vec<CamInfo>,
    running: bool,
    logical_active: bool,
    camera: Option<CamInfo>,
    width: i32,
    height: i32,
    fps: i32,
    torch_level: u32,
    torch_camera: Option<usize>,
    controls: ControlState,
}

/// What a stream has done since its start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub sequence: u64,
    pub frames: u64,
    pub first_ns: u64,
    pub last_ns: u64,
}

impl Core {
    /// The back end of `backend` (see [`backend_by_name`]; EINVAL for another name) and the frame ring
    /// (`cam_core_init`, without the list: [`Core::list`]). `on_frame` runs after each commit, `on_error` when the
    /// stream ended by itself; both on a back end's thread.
    pub fn new(backend: Option<&str>, on_frame: Option<FrameNote>, on_error: Option<ErrorNote>) -> Result<Core, i32> {
        let backend = backend_by_name(backend).ok_or(libc::EINVAL)?;
        Core::with_backend(backend, on_frame, on_error)
    }

    /// The same with a back end of one's own.
    pub fn with_backend(
        backend: Box<dyn Backend>,
        on_frame: Option<FrameNote>,
        on_error: Option<ErrorNote>,
    ) -> Result<Core, i32> {
        let still_bytes = if backend.highres_photo_capacity() {
            crate::msg::HIGHRES_PHOTO_MAX_BYTES
        } else {
            OC_RAW_STILL_BYTES_MAX as u32
        };
        let ring = RingWriter::create_with_still_bytes(
            CAM_RING_SLOTS,
            CAM_RING_STILL_SLOTS,
            CAM_HELPER_PREVIEW_BYTES_MAX,
            still_bytes,
        )
        .map_err(|e| errno_of(&e))?;
        let state = StreamState {
            ring,
            running: false,
            role: Role::None,
            orientation: 0,
            fps: 0,
            sequence: 0,
            still_sequence: 0,
            fixed_geometry: None,
            highres_still: None,
            video_rejected: 0,
            frames: 0,
            first_ns: 0,
            last_ns: 0,
        };
        let stream = Arc::new(Stream {
            backend: backend.name(),
            state: Mutex::new(state),
            on_frame,
            on_still: Mutex::new(None),
            on_error,
        });
        Ok(Core {
            backend,
            stream,
            cameras: Vec::new(),
            running: false,
            logical_active: false,
            camera: None,
            width: 0,
            height: 0,
            fps: 0,
            torch_level: 0,
            torch_camera: None,
            controls: ControlState::default(),
        })
    }

    /// Registers a notification callback invoked when a still capture frame is committed to the ring's still lane.
    pub fn set_on_still(&self, note: Option<StillNote>) {
        *self.stream.on_still.lock().unwrap_or_else(PoisonError::into_inner) = note;
    }

    /// Lists the cameras and gives them their roles. The count, or the back end's errno.
    pub fn list(&mut self) -> Result<usize, i32> {
        self.cameras = enumerate(&mut *self.backend)?;
        Ok(self.cameras.len())
    }

    pub fn backend_name(&self) -> &'static str {
        self.backend.name()
    }

    pub fn cameras(&self) -> &[CamInfo] {
        &self.cameras
    }

    /// A copy of the ring's descriptor (for xnuhost, or a reader of one's own).
    pub fn ring_fd(&self) -> io::Result<OwnedFd> {
        self.stream.lock().ring.fd().try_clone_to_owned()
    }

    /// A camera by a role name, "id:<id>" or an index in the list (`cam_core_find`).
    pub fn find(&self, which: &str) -> Option<usize> {
        if let Some(id) = which.strip_prefix("id:") {
            return self.cameras.iter().position(|c| c.id == id);
        }
        let role = Role::from_name(which);
        if role != Role::None {
            return self.cameras.iter().position(|c| c.role == role);
        }
        let index: usize = which.parse().ok()?;
        (index < self.cameras.len()).then_some(index)
    }

    /// The first camera of `role`.
    pub fn by_role(&self, role: u32) -> Option<usize> {
        self.cameras.iter().position(|c| c.role as u32 == role)
    }

    /// Starts camera `index` at the size and rate nearest what is asked (`cam_core_start`); fps 0 is 30.
    pub fn start(&mut self, index: usize, width: i32, height: i32, fps: i32) -> Result<(), i32> {
        self.start_with_still(index, width, height, fps, None)
    }

    /// Starts camera `index` with an optional dedicated still capture output stream (`still`: target `(w, h)`).
    /// When the backend accepts a still stream, [`Core::still_size`] reports its negotiated dimensions; if the HAL
    /// refuses the second stream, the backend falls back cleanly to preview-only (`still_size() == None`).
    pub fn start_with_still(
        &mut self,
        index: usize,
        width: i32,
        height: i32,
        fps: i32,
        still: Option<(i32, i32)>,
    ) -> Result<(), i32> {
        self.start_with_raw_still(index, width, height, fps, still, false)
    }

    pub fn start_with_raw_still(
        &mut self,
        index: usize,
        width: i32,
        height: i32,
        fps: i32,
        still: Option<(i32, i32)>,
        raw: bool,
    ) -> Result<(), i32> {
        self.start_with_raw_still_and_fps(index, width, height, fps, still, raw, false)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_with_raw_still_and_fps(
        &mut self,
        index: usize,
        width: i32,
        height: i32,
        fps: i32,
        still: Option<(i32, i32)>,
        raw: bool,
        require_fixed_fps: bool,
    ) -> Result<(), i32> {
        self.start_capture(index, width, height, fps, still, raw, require_fixed_fps, false)
    }

    fn negotiated_logical_group(
        &self,
        index: usize,
        w: i32,
        h: i32,
        fps: i32,
        private: bool,
    ) -> Option<LogicalVideoGroup> {
        let listed = self.cameras.get(index)?;
        // The listed Wide is an identity anchor, not a requirement that each physical member
        // advertises this tuple as an independently bound output.
        if listed.role != Role::Wide {
            return None;
        }
        let group = if private {
            self.backend.private_logical_video_group(listed, w, h, fps)
        } else {
            self.backend.logical_video_group(listed, w, h, fps)
        }?;
        group.valid_mask()?;
        (group.private_video == private && group.supports_exact_mode(w, h, fps)).then_some(group)
    }

    fn photo_group(&self, index: usize) -> Option<LogicalVideoGroup> {
        let listed = self.cameras.get(index)?;
        (listed.role == Role::Wide).then_some(())?;
        let group = self.backend.logical_photo_group(listed)?;
        group.valid_mask()?;
        (!group.private_video).then_some(group)
    }
    pub(crate) fn logical_photo_geometry(&self, index: usize) -> Option<crate::msg::PhotoGeometry> {
        self.photo_group(index)?.parent.logical_photo_geometry()
    }
    pub(crate) fn highres_photo_modes(&self, index: usize) -> u32 {
        let Some(listed) = self.cameras.get(index).filter(|c| c.role == Role::Wide) else { return 0 };
        if self.stream.lock().ring.still_slot_bytes() < crate::msg::HIGHRES_PHOTO_MAX_BYTES {
            return 0;
        }
        crate::msg::HIGHRES_PHOTO_SIZES.iter().enumerate().fold(0, |mask, (i, &size)| {
            if self.backend.highres_photo_group(listed, size).is_some() {
                mask | (1 << i)
            } else {
                mask
            }
        })
    }

    pub(crate) fn start_logical_photo_at(
        &mut self,
        index: usize,
        pair: crate::msg::PhotoGeometry,
        fps: u32,
        zoom_milli: u32,
    ) -> Result<(), i32> {
        if fps != 30 {
            return Err(libc::ENOTSUP);
        }
        let ((w, h), (sw, sh)) = pair;
        let group = if crate::msg::highres_photo_size_bit((sw, sh)).is_some() {
            if !crate::msg::highres_photo_zoom_allowed((sw, sh), zoom_milli)
                || (w, h) != crate::msg::HIGHRES_PHOTO_PREVIEW
                || self.stream.lock().ring.still_slot_bytes() < crate::msg::HIGHRES_PHOTO_MAX_BYTES
            {
                return Err(libc::ENOTSUP);
            }
            let listed = self.cameras.get(index).filter(|c| c.role == Role::Wide).ok_or(libc::ENOTSUP)?;
            self.backend
                .highres_photo_group(listed, (sw, sh))
                .filter(|g| !g.private_video && g.valid_mask().is_some())
                .ok_or(libc::ENOTSUP)?
        } else {
            let group = self.photo_group(index).ok_or(libc::ENOTSUP)?;
            if group.parent.logical_photo_geometry() != Some(pair) {
                return Err(libc::ENOTSUP);
            }
            group
        };
        self.start_group(group, w as i32, h as i32, 30, Some((sw as i32, sh as i32)), zoom_milli)
    }

    /// Original YUV-only logical route.
    pub fn logical_video_roles(&self, index: usize, w: i32, h: i32, fps: i32) -> u8 {
        self.negotiated_logical_group(index, w, h, fps, false).map_or(0, |_| crate::msg::LOGICAL_VIDEO_REAR_ROLES)
    }

    /// Explicit LPV1 eligible PRIVATE logical mode. This is permission to try, not measured cadence.
    pub fn private_logical_video_roles(&self, index: usize, w: i32, h: i32, fps: i32) -> u8 {
        self.negotiated_logical_group(index, w, h, fps, true).map_or(0, |_| crate::msg::LOGICAL_VIDEO_REAR_ROLES)
    }

    /// An explicit capability-negotiated recording request. Do not call the physical
    /// fallback inside this operation: success is specifically an unbound parent stream.
    pub fn start_logical_video(&mut self, index: usize, w: i32, h: i32, fps: i32) -> Result<(), i32> {
        self.start_logical_video_internal(index, w, h, fps, 1000, false)
    }

    pub fn start_logical_video_at(
        &mut self,
        index: usize,
        w: i32,
        h: i32,
        fps: i32,
        zoom_milli: u32,
    ) -> Result<(), i32> {
        self.start_logical_video_internal(index, w, h, fps, zoom_milli, false)
    }

    pub fn start_private_logical_video_at(
        &mut self,
        index: usize,
        w: i32,
        h: i32,
        fps: i32,
        zoom_milli: u32,
    ) -> Result<(), i32> {
        self.start_logical_video_internal(index, w, h, fps, zoom_milli, true)
    }

    fn start_logical_video_internal(
        &mut self,
        index: usize,
        w: i32,
        h: i32,
        fps: i32,
        zoom_milli: u32,
        private: bool,
    ) -> Result<(), i32> {
        let group = self.negotiated_logical_group(index, w, h, fps, private).ok_or(libc::ENOTSUP)?;
        self.start_group(group, w, h, fps, None, zoom_milli)
    }

    fn start_group(
        &mut self,
        mut group: LogicalVideoGroup,
        w: i32,
        h: i32,
        fps: i32,
        still: Option<(i32, i32)>,
        zoom_milli: u32,
    ) -> Result<(), i32> {
        group.initial_zoom_milli = zoom_milli;
        // Reject before stopping an existing stream. Do not clamp, select a bound lens, or submit
        // a transient Wide (1×) request before the requested framing is applied.
        let zoom = group.initial_zoom().ok_or(libc::ERANGE)?;
        if self.running {
            self.stop();
        }
        let video = still.is_none();
        self.backend.set_fixed_video(video);
        self.backend.set_raw_still(false);
        let parent = group.parent.clone();
        let private_video = group.private_video;
        self.backend.arm_logical_group(Some(group));
        let result = self.open_camera(parent, w, h, fps, still, video, video, private_video, !video);
        self.backend.arm_logical_group(None);
        if result.is_ok() {
            self.logical_active = true;
            self.controls.zoom_ratio = Some(zoom);
        }
        result
    }

    pub fn start_fixed_video(&mut self, index: usize, width: i32, height: i32, fps: i32) -> Result<(), i32> {
        self.start_capture(index, width, height, fps, None, false, true, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_capture(
        &mut self,
        index: usize,
        width: i32,
        height: i32,
        fps: i32,
        still: Option<(i32, i32)>,
        raw: bool,
        require_fixed_fps: bool,
        exact_video: bool,
    ) -> Result<(), i32> {
        if self.running {
            self.stop();
        }
        self.backend.set_fixed_video(exact_video);
        self.backend.set_raw_still(raw && still.is_some());
        let fps = if fps == 0 { 30 } else { fps };
        let camera = self.backend.select_for_start(self.cameras.get(index).ok_or(libc::ENODEV)?, None)?;
        if let Err(err) =
            self.open_camera(camera, width, height, fps, still, require_fixed_fps, exact_video, false, false)
        {
            let alternate = self.backend.select_for_start(&self.cameras[index], Some(err))?;
            return self.open_camera(
                alternate,
                width,
                height,
                fps,
                still,
                require_fixed_fps,
                exact_video,
                false,
                false,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn open_camera(
        &mut self,
        camera: CamInfo,
        width: i32,
        height: i32,
        fps: i32,
        still: Option<(i32, i32)>,
        require_fixed_fps: bool,
        exact_video: bool,
        private_video: bool,
        logical_photo: bool,
    ) -> Result<(), i32> {
        (self.camera, self.width, self.height, self.fps) = (None, 0, 0, 0);
        let (max_width, max_height) = if width > OC_MAX_WIDTH as i32 || height > OC_MAX_HEIGHT as i32 {
            (CAM_HELPER_PREVIEW_MAX_WIDTH, CAM_HELPER_PREVIEW_MAX_HEIGHT)
        } else {
            (OC_MAX_WIDTH, OC_MAX_HEIGHT)
        };
        let mode = (width, height);
        let exact_high_resolution = width > OC_MAX_WIDTH as i32;
        // This exact PRIVATE geometry is not necessarily in the CPU YUV size list.
        // Only the armed, explicitly admitted grouped lane may bypass that list.
        if private_video
            && (!exact_video
                || still.is_some()
                || !require_fixed_fps
                || !crate::backend_hal::private_video::SplitMode::new(width, height, fps)
                    .is_some_and(|mode| mode.advertised(&camera)))
        {
            return Err(libc::ENOTSUP);
        }
        if exact_video && !private_video && !camera.normal_fixed_request(width, height, fps) {
            cam_log!("camera {} does not offer exact normal YUV {width}x{height} at [{fps},{fps}]", camera.id);
            return Err(libc::ENOTSUP);
        }
        let exact_size = exact_video || exact_high_resolution || logical_photo;
        let picked = if exact_size {
            (private_video || camera.sizes.contains(&mode)).then_some(mode)
        } else {
            camera.pick_size_within(width, height, max_width as i32, max_height as i32)
        };
        let Some((w, h)) = picked else {
            cam_log!("camera {} does not advertise requested picture size {}x{}", camera.id, width, height);
            return Err(libc::ENOTSUP);
        };
        let highres_still = logical_photo
            && still.is_some_and(|(w, h)| crate::msg::highres_photo_size_bit((w as u32, h as u32)).is_some());
        let still_picked =
            if highres_still { still } else { still.and_then(|(sw, sh)| camera.pick_still_size(sw, sh)) };
        if logical_photo && (still.is_none() || still != still_picked) {
            return Err(libc::ENOTSUP);
        }
        self.backend.set_still(still_picked);
        let (lo, hi) = if require_fixed_fps {
            let Some(range) = camera.pick_fixed_fps(fps) else {
                return Err(libc::ENOTSUP);
            };
            range
        } else {
            camera.pick_fps(fps).unwrap_or((fps, fps))
        };
        {
            let mut s = self.stream.lock();
            (s.role, s.orientation, s.fps) = (camera.role, camera.orientation as u32, hi as u32);
            s.fixed_geometry = (exact_video || logical_photo).then_some((w as usize, h as usize));
            s.highres_still = if highres_still { still_picked.map(|(w, h)| (w as usize, h as usize)) } else { None };
            s.video_rejected = 0;
            (s.frames, s.first_ns, s.last_ns) = (0, 0, 0);
            s.running = true;
        }
        self.running = true;
        let sink: Arc<dyn FrameSink> = self.stream.clone();
        let name = self.backend.name();
        let attempt = self.backend.start(&camera, w, h, lo, hi, Arc::clone(&sink));
        let (attempt, w, h) = match (
            attempt,
            if attempt == Err(libc::EOPNOTSUPP) && !exact_size { camera.fallback_size(w, h) } else { None },
        ) {
            (Err(libc::EOPNOTSUPP), Some((smaller_w, smaller_h))) => {
                cam_log!(
                    "{name}: camera {} refused {w}x{h}; retrying {smaller_w}x{smaller_h} on the same lens",
                    camera.id
                );
                (self.backend.start(&camera, smaller_w, smaller_h, lo, hi, sink), smaller_w, smaller_h)
            }
            (result, _) => (result, w, h),
        };
        if let Err(e) = attempt {
            self.stream.lock().running = false;
            self.running = false;
            return Err(e);
        }
        if logical_photo && self.backend.still_size() != still {
            self.stop();
            return Err(libc::ENOTSUP);
        }
        (self.width, self.height, self.fps) = (w, h, hi);
        if let Some((sw, sh)) = self.backend.still_size() {
            cam_log!(
                "{name}: camera {} ({}) {w}x{h} at {lo}-{hi} fps (still {sw}x{sh})",
                camera.id,
                camera.role.name()
            );
        } else {
            cam_log!("{name}: camera {} ({}) {w}x{h} at {lo}-{hi} fps", camera.id, camera.role.name());
        }
        self.camera = Some(camera);
        let _ = io::Write::flush(&mut io::stderr());
        Ok(())
    }

    /// Negotiated still output stream dimensions for the active stream (`None` when preview-only).
    pub fn still_size(&self) -> Option<(i32, i32)> {
        self.running.then(|| self.backend.still_size()).flatten()
    }

    /// Requests a still capture on the active stream's dedicated still output (`tag` identifies completion).
    pub fn request_still(&mut self, bias_milli: i32, tag: u32) -> Result<(), i32> {
        if !self.running {
            return Err(libc::EAGAIN);
        }
        self.backend.request_still(bias_milli, tag)
    }

    /// Closes the camera (`cam_core_stop`); harmless when none runs.
    pub fn stop(&mut self) {
        self.logical_active = false;
        if !self.running {
            return;
        }
        self.backend.stop(); // returns when no frame callback runs any more
        {
            let mut s = self.stream.lock();
            s.running = false;
            if s.fixed_geometry.is_some() {
                cam_log!("camera: fixed {} published={} rejected_geometry_or_sensor_time={} first_sensor_ns={} last_sensor_ns={}",
                    s.role.name(),s.frames,s.video_rejected,s.first_ns,s.last_ns);
            }
        }
        self.running = false;
        self.controls = ControlState::default();
    }

    /// End capture before clearing the torch: an OFF via capture metadata only queues a change
    /// for the next request, which cannot reach the HAL when we stop capture immediately afterwards.
    pub fn shutdown(&mut self) -> Result<(), i32> {
        self.stop();
        self.set_torch(0, 0)
    }

    /// Sets the rear camera torch / flashlight level (`0` = off, `1..=1000` = brightness in milli-units).
    /// `role == 0` selects the default rear camera with flash (wide first, else any back camera).
    pub fn set_torch(&mut self, role: u32, level_milli: u32) -> Result<(), i32> {
        let level = level_milli.min(1000);
        let idx = if level == 0 {
            self.torch_camera
                .or_else(|| (role != 0).then(|| self.by_role(role)).flatten())
                .or_else(|| self.default_torch_camera())
        } else {
            (role != 0).then(|| self.by_role(role)).flatten().or_else(|| self.default_torch_camera())
        };
        let Some(index) = idx else {
            return if level == 0 { Ok(()) } else { Err(libc::ENODEV) };
        };
        let camera = self.cameras[index].clone();
        self.backend.set_torch(&camera, level)?;
        self.torch_level = level;
        self.torch_camera = if level > 0 { Some(index) } else { None };
        Ok(())
    }

    pub(crate) fn default_torch_camera(&self) -> Option<usize> {
        self.cameras
            .iter()
            .position(|c| c.role == Role::Wide && c.flash_available)
            .or_else(|| self.cameras.iter().position(|c| c.role == Role::Wide))
            .or_else(|| self.cameras.iter().position(|c| c.facing == OC_FACING_BACK && c.flash_available))
            .or_else(|| self.cameras.iter().position(|c| c.facing == OC_FACING_BACK))
    }

    pub fn torch_level(&self) -> u32 {
        self.torch_level
    }

    /// Applies a live capture control override (AF, AE, exposure bias, ISO, duration, zoom, flash).
    pub fn set_control(&mut self, control: CameraControl) -> Result<(), i32> {
        if self.logical_active {
            // Unlike best-effort legacy controls, a grouped logical request was checked exactly
            // by the backend. Never remember a failed logical zoom which Reset could resurrect.
            self.backend.set_control(control)?;
            let zoom = self.controls.zoom_ratio;
            self.controls.apply(control);
            if matches!(control, CameraControl::Reset) {
                self.controls.zoom_ratio = zoom;
            }
            return Ok(());
        }
        self.controls.apply(control);
        self.backend.set_control(control)
    }

    pub fn controls(&self) -> ControlState {
        self.controls
    }

    pub(crate) fn logical_photo_running(&self) -> bool {
        self.logical_active && self.still_size().is_some()
    }

    pub fn running(&self) -> bool {
        self.running
    }

    /// The running (or last) stream's camera.
    pub fn camera(&self) -> Option<&CamInfo> {
        self.camera.as_ref()
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn fps(&self) -> i32 {
        self.fps
    }

    pub fn stats(&self) -> StreamStats {
        let s = self.stream.lock();
        StreamStats { sequence: s.sequence, frames: s.frames, first_ns: s.first_ns, last_ns: s.last_ns }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.stop();
        if self.torch_level > 0 {
            let _ = self.set_torch(0, 0);
        }
    }
}

/// The errno of an io::Error (EIO when it has none).
pub fn errno_of(e: &io::Error) -> i32 {
    e.raw_os_error().unwrap_or(libc::EIO)
}

// ---- the test back end -------------------------------------------------------------------------------------------
/// Eight bars (white, yellow, cyan, green, magenta, red, blue, black) in Y, Cb, Cr.
const BARS: [[u8; 3]; 8] = [
    [235, 128, 128],
    [210, 16, 146],
    [170, 166, 16],
    [145, 54, 34],
    [106, 202, 222],
    [81, 90, 240],
    [41, 240, 110],
    [16, 128, 128],
];

/// The test back end's picture of frame `n` (`cam_test_picture`): colour bars with a white bar of 8 pixels that
/// moves 8 pixels a frame, planar: `y` width x height, `cb` and `cr` (width/2) x (height/2).
pub fn test_picture(y: &mut [u8], cb: &mut [u8], cr: &mut [u8], width: usize, height: usize, n: u64) {
    let marker = (n * 8 % width as u64) as usize;
    for row in 0..height {
        for x in 0..width {
            let bar = &BARS[x * 8 / width];
            let mark = x >= marker && x < marker + 8;
            y[row * width + x] = if mark { 255 } else { bar[0] };
            if row & 1 == 0 && x & 1 == 0 {
                let at = (row / 2) * (width / 2) + x / 2;
                cb[at] = if mark { 128 } else { bar[1] };
                cr[at] = if mark { 128 } else { bar[2] };
            }
        }
    }
}

/// Five made-up cameras with the S24 Ultra's lenses; the picture is [`test_picture`], so a reader can tell frames
/// apart and check their order.
#[derive(Default)]
pub struct TestBackend {
    run: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    torch_level: u32,
    controls: ControlState,
    still_wanted: Option<(i32, i32)>,
    still_active: Option<(i32, i32)>,
    pending_stills: Arc<Mutex<std::collections::VecDeque<(i32, u32)>>>,
}

impl Backend for TestBackend {
    fn name(&self) -> &'static str {
        "test"
    }

    fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
        // id, facing, focal length, sensor size, orientation
        const LENSES: [(&str, i32, f32, f32, f32, i32); 5] = [
            ("0", OC_FACING_BACK, 6.3, 9.83, 7.37, 90),
            ("1", OC_FACING_FRONT, 3.3, 4.5, 3.4, 270),
            ("2", OC_FACING_BACK, 2.2, 5.9, 4.4, 90),
            ("3", OC_FACING_BACK, 7.9, 4.1, 3.1, 90),
            ("4", OC_FACING_BACK, 18.6, 5.8, 4.35, 90),
        ];
        let sizes = vec![
            (4000, 3000),
            (3840, 2160),
            (1920, 1440),
            (1920, 1080),
            (1440, 1080),
            (1280, 720),
            (640, 480),
            (320, 240),
        ];
        Ok(LENSES
            .iter()
            .take(max)
            .map(|&(id, facing, focal_mm, physical_w, physical_h, orientation)| {
                let mut c = CamInfo {
                    facing,
                    orientation,
                    orientation_known: true,
                    flash_available: facing == OC_FACING_BACK,
                    flash_max_level: if facing == OC_FACING_BACK { 5 } else { 0 },
                    flash_default_level: if facing == OC_FACING_BACK { 3 } else { 0 },
                    focal_mm,
                    physical_w,
                    physical_h,
                    pixel_w: 4000,
                    pixel_h: 3000,
                    active_array: [0, 0, 4000, 3000],
                    ae_comp_range: [-20, 20],
                    ae_comp_step: (1, 10),
                    ae_lock_available: true,
                    max_ae_regions: 1,
                    max_af_regions: 1,
                    af_modes: vec![0, 1, 2, 3, 4],
                    min_focus_distance: Some(10.0),
                    zoom_range: Some((0.6, 100.0)),
                    iso_range: Some((50, 3200)),
                    exposure_time_range: Some((100_000, 30_000_000_000)),
                    sizes: sizes.clone(),
                    fps: vec![(15, 30), (30, 30), (60, 60)],
                    ..CamInfo::named(id, "")
                };
                c.finish();
                c
            })
            .collect())
    }

    fn start(
        &mut self,
        _camera: &CamInfo,
        width: i32,
        height: i32,
        _fps_lo: i32,
        fps_hi: i32,
        sink: Arc<dyn FrameSink>,
    ) -> Result<(), i32> {
        let (width, height) = (width as usize, height as usize);
        let fps = if fps_hi > 0 { fps_hi as u64 } else { 30 };
        let still_dims = self.still_wanted.map(|(w, h)| (w as usize, h as usize));
        self.still_active = self.still_wanted;
        self.pending_stills.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.run.store(true, Ordering::Release);
        let run = Arc::clone(&self.run);
        let pending_stills = Arc::clone(&self.pending_stills);
        let thread = std::thread::Builder::new().name("camera-test".into()).spawn(move || {
            let luma = width * height;
            let mut planes = vec![0u8; luma * 3 / 2];
            let mut still_planes = still_dims.map(|(sw, sh)| vec![0u8; sw * sh * 3 / 2]);
            let mut next = monotonic_ns();
            let mut n = 0u64;
            while run.load(Ordering::Acquire) {
                let (y, chroma) = planes.split_at_mut(luma);
                let (cb, cr) = chroma.split_at_mut(luma / 4);
                test_picture(y, cb, cr, width, height, n);
                let picture = Yuv {
                    y: &planes[..luma],
                    cb: &planes[luma..luma + luma / 4],
                    cr: &planes[luma + luma / 4..],
                    y_stride: width,
                    c_stride: width / 2,
                    c_step: 1,
                    width,
                    height,
                };
                sink.frame(&picture, next);
                if let (Some((sw, sh)), Some(sbuf)) = (still_dims, still_planes.as_mut()) {
                    let req = pending_stills.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
                    if let Some((bias_milli, tag)) = req {
                        let sluma = sw * sh;
                        let (sy, schroma) = sbuf.split_at_mut(sluma);
                        let (scb, scr) = schroma.split_at_mut(sluma / 4);
                        test_picture(sy, scb, scr, sw, sh, n.wrapping_add(u64::from(tag)));
                        let spicture = Yuv {
                            y: &sbuf[..sluma],
                            cb: &sbuf[sluma..sluma + sluma / 4],
                            cr: &sbuf[sluma + sluma / 4..],
                            y_stride: sw,
                            c_stride: sw / 2,
                            c_step: 1,
                            width: sw,
                            height: sh,
                        };
                        sink.still(&spicture, next, bias_milli, tag);
                    }
                }
                next += 1_000_000_000 / fps;
                sleep_until(next);
                n += 1;
            }
        });
        match thread {
            Ok(t) => {
                self.thread = Some(t);
                Ok(())
            }
            Err(_) => {
                self.still_active = None;
                self.run.store(false, Ordering::Release);
                Err(libc::EAGAIN)
            }
        }
    }

    fn stop(&mut self) {
        self.run.store(false, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.still_active = None;
        self.pending_stills.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    fn set_still(&mut self, size: Option<(i32, i32)>) {
        self.still_wanted = size;
    }

    fn still_size(&self) -> Option<(i32, i32)> {
        self.still_active
    }

    fn request_still(&mut self, bias_milli: i32, tag: u32) -> Result<(), i32> {
        if self.still_active.is_none() {
            return Err(libc::ENOSYS);
        }
        self.pending_stills.lock().unwrap_or_else(PoisonError::into_inner).push_back((bias_milli, tag));
        Ok(())
    }

    fn set_torch(&mut self, _camera: &CamInfo, level_milli: u32) -> Result<(), i32> {
        self.torch_level = level_milli.min(1000);
        Ok(())
    }

    fn set_control(&mut self, control: CameraControl) -> Result<(), i32> {
        self.controls.apply(control);
        Ok(())
    }
}

/// True when the picture is the test back end's for some frame number (its bar moves 8 pixels a frame): what
/// the tests check a frame with.
pub fn is_test_picture(f: &OcFrame, nv12: &[u8]) -> bool {
    let (w, h) = (f.width as usize, f.height as usize);
    let luma = w * h;
    let Some(marker) = nv12[..w].iter().position(|&v| v == 255) else { return false };
    if marker % 8 != 0 || f.bytes as usize != luma * 3 / 2 {
        return false;
    }
    let mut want = vec![0u8; luma * 3 / 2];
    let (y, chroma) = want.split_at_mut(luma);
    let (cb, cr) = chroma.split_at_mut(luma / 4);
    test_picture(y, cb, cr, w, h, marker as u64 / 8);
    nv12[..luma] == *y && (0..luma / 4).all(|i| nv12[luma + 2 * i] == cb[i] && nv12[luma + 2 * i + 1] == cr[i])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::RingReader;
    use std::sync::atomic::AtomicU64;

    fn nap(ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    #[test]
    fn shutdown_closes_capture_before_turning_the_torch_off() {
        struct CaptureTorch {
            running: bool,
        }
        impl Backend for CaptureTorch {
            fn name(&self) -> &'static str {
                "capture-torch"
            }
            fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
                TestBackend::default().list(max)
            }
            fn start(&mut self, _: &CamInfo, _: i32, _: i32, _: i32, _: i32, _: Arc<dyn FrameSink>) -> Result<(), i32> {
                self.running = true;
                Ok(())
            }
            fn stop(&mut self) {
                self.running = false;
            }
            fn set_torch(&mut self, _: &CamInfo, level: u32) -> Result<(), i32> {
                if self.running && level == 0 {
                    // The capture request path cannot guarantee an OFF before shutdown.
                    return Err(libc::EBUSY);
                }
                Ok(())
            }
        }

        let mut core = Core::with_backend(Box::new(CaptureTorch { running: false }), None, None).unwrap();
        core.list().unwrap();
        core.start(core.find("wide").unwrap(), 640, 480, 30).unwrap();
        core.set_torch(0, 1000).unwrap();
        assert_eq!(core.set_torch(0, 0), Err(libc::EBUSY));
        assert_eq!(core.shutdown(), Ok(()));
        assert_eq!(core.torch_level, 0);
    }

    #[test]
    fn unsupported_preview_mode_retries_one_smaller_same_lens_mode() {
        type Attempt = (String, i32, i32, i32, i32, bool);
        struct Refusing {
            attempts: Arc<Mutex<Vec<Attempt>>>,
            first: i32,
            second: Result<(), i32>,
            fixed: bool,
        }
        impl Backend for Refusing {
            fn name(&self) -> &'static str {
                "refusing"
            }
            fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
                TestBackend::default().list(max)
            }
            fn set_fixed_video(&mut self, on: bool) {
                self.fixed = on;
            }
            fn start(
                &mut self,
                c: &CamInfo,
                w: i32,
                h: i32,
                lo: i32,
                hi: i32,
                _: Arc<dyn FrameSink>,
            ) -> Result<(), i32> {
                let mut attempts = self.attempts.lock().unwrap();
                attempts.push((c.id.clone(), w, h, lo, hi, self.fixed));
                if attempts.len() == 1 {
                    Err(self.first)
                } else {
                    self.second
                }
            }
            fn stop(&mut self) {}
        }

        for (first, second, second_attempt, expected) in [
            (libc::EOPNOTSUPP, Ok(()), true, Ok(())),
            (libc::EOPNOTSUPP, Err(libc::EIO), true, Err(libc::EIO)),
            (libc::EACCES, Ok(()), false, Err(libc::EACCES)),
            (libc::EBUSY, Ok(()), false, Err(libc::EBUSY)),
        ] {
            let attempts = Arc::new(Mutex::new(Vec::new()));
            let backend = Refusing { attempts: Arc::clone(&attempts), first, second, fixed: false };
            let mut core = Core::with_backend(Box::new(backend), None, None).unwrap();
            core.list().unwrap();
            assert_eq!(core.start(core.find("front").unwrap(), 1920, 1080, 30), expected);
            let original = ("1".into(), 1920, 1080, 30, 30, false);
            let fallback = ("1".into(), 1280, 720, 30, 30, false);
            assert_eq!(
                *attempts.lock().unwrap(),
                if second_attempt { vec![original, fallback] } else { vec![original] }
            );
            assert_eq!(core.running(), expected.is_ok());
            assert_eq!((core.width(), core.height()), if expected.is_ok() { (1280, 720) } else { (0, 0) });
        }

        // Unlike preview, exact video must refuse an unsupported tuple without fallback.
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend =
            Refusing { attempts: Arc::clone(&calls), first: libc::EOPNOTSUPP, second: Err(libc::EIO), fixed: false };
        let mut core = Core::with_backend(Box::new(backend), None, None).unwrap();
        core.list().unwrap();
        let index = core.find("wide").unwrap();
        assert_eq!(core.start_fixed_video(index, 1440, 810, 30), Err(libc::ENOTSUP));
        assert_eq!(core.start_fixed_video(index, 1920, 1080, 120), Err(libc::ENOTSUP));
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(core.start_fixed_video(index, 1920, 1080, 60), Err(libc::EOPNOTSUPP));
        assert_eq!(*calls.lock().unwrap(), vec![(core.cameras()[index].id.clone(), 1920, 1080, 60, 60, true)]);
        assert!(!core.running());
    }

    #[test]
    fn legacy_fixed_ae_keeps_still_output_and_photo_geometry() {
        let mut c = Core::new(Some("test"), None, None).unwrap();
        c.list().unwrap();
        let i = c.by_role(crate::proto::OC_ROLE_WIDE).unwrap();
        c.start_with_raw_still_and_fps(i, 1440, 1080, 30, Some((4000, 3000)), false, true).unwrap();
        assert_eq!((c.width(), c.height(), c.fps()), (1440, 1080, 30));
        assert!(c.still_size().is_some());
        assert_eq!(c.stream.lock().fixed_geometry, None);
        c.stop();
        assert_eq!(
            c.start_with_raw_still_and_fps(i, 1440, 1080, 24, Some((4000, 3000)), false, true),
            Err(libc::ENOTSUP)
        );
    }

    #[test]
    fn fixed_video_does_not_publish_mislabeled_size_or_invent_timestamps() {
        let core = Core::new(Some("test"), None, None).unwrap();
        let picture =
            Yuv { y: &[0; 8], cb: &[128; 2], cr: &[128; 2], y_stride: 4, c_stride: 2, c_step: 1, width: 4, height: 2 };
        {
            let mut s = core.stream.lock();
            s.running = true;
            s.fixed_geometry = Some((4, 2));
        }
        core.stream.frame(&picture, 0);
        core.stream.frame(&picture, 100);
        core.stream.frame(&picture, 99);
        core.stream.frame(&Yuv { width: 2, ..picture }, 200);
        core.stream.frame(&picture, 300);
        let s = core.stream.lock();
        assert_eq!((s.frames, s.video_rejected, s.first_ns, s.last_ns), (2, 3, 100, 300));
    }

    #[test]
    fn oversized_backend_frame_is_rejected_without_overflow() {
        let core = Core::new(Some("test"), None, None).unwrap();
        let picture = Yuv {
            y: &[0; 8],
            cb: &[128; 2],
            cr: &[128; 2],
            y_stride: 4,
            c_stride: 2,
            c_step: 1,
            width: 1 << (usize::BITS - 1),
            height: 2,
        };
        core.stream.lock().running = true;
        core.stream.frame(&picture, 100);
        assert_eq!(core.stream.lock().frames, 0);
    }

    #[test]
    fn packed_sink_matches_staged_nv12_and_only_commits_successful_current_frames() {
        for (w, h, fps, stamp, feedback, partial) in [
            (4, 2, 30, 12, 0xc000, 3),
            (1920, 1080, 60, 16_666_666, (Role::Wide as u32) << 12 | 0x123, 4096),
            (3840, 2160, 30, 33_333_333, (Role::Wide as u32) << 12 | 0x123, 4096),
        ] {
            let notes = Arc::new(AtomicU64::new(0));
            let observed = Arc::clone(&notes);
            let ordinary = Core::new(Some("test"), None, None).unwrap();
            let packed =
                Core::new(Some("test"), Some(Box::new(move |seq| observed.store(seq, Ordering::Release))), None)
                    .unwrap();
            let sink = &packed.stream;
            for core in [&ordinary, &packed] {
                let mut s = core.stream.lock();
                s.running = true;
                s.fixed_geometry = Some((w, h));
                s.orientation = 90;
                s.role = Role::Wide;
                s.fps = fps;
            }
            let mut expected = vec![0; w * h * 3 / 2];
            if w == 4 {
                expected.copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7, 17, 235, 18, 234]);
            } else {
                let (y, uv) = expected.split_at_mut(w * h);
                for (i, b) in y.iter_mut().enumerate() {
                    *b = ((i % 251) + 2) as u8;
                }
                for (i, px) in uv.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    px[0] = (13 + i % 67) as u8;
                    px[1] = (232 - i % 53) as u8;
                }
            }
            let (y, uv) = expected.split_at(w * h);
            let picture = Yuv {
                y,
                cb: &uv[..uv.len() - 1],
                cr: &uv[1..],
                y_stride: w,
                c_stride: w,
                c_step: 2,
                width: w,
                height: h,
            };
            let legacy_reader = RingReader::attach(ordinary.ring_fd().unwrap()).unwrap();
            let reader = RingReader::attach(packed.ring_fd().unwrap()).unwrap();
            ordinary.stream.frame_with_zoom(&picture, stamp, feedback, 721);
            for (size, pts) in [((w, h), 0), ((2, 2), 10)] {
                assert_eq!(
                    sink.write_packed_nv12(size, pts, &mut |_| panic!("invalid producer ran")),
                    Err(libc::EPROTO)
                );
            }
            assert_eq!(
                sink.write_packed_nv12((w, h), stamp - 1, &mut |dst| {
                    assert_eq!(dst.len(), expected.len());
                    dst[..partial].fill(99);
                    Err(libc::EIO)
                }),
                Err(libc::EIO)
            );
            assert_eq!((reader.newest(), notes.load(Ordering::Acquire)), (0, 0));
            assert_eq!(
                sink.write_packed_nv12_with_zoom((w, h), stamp, &mut |dst| {
                    dst.copy_from_slice(&expected);
                    Ok((feedback, 721))
                }),
                Ok(PackedWrite::Committed)
            );
            assert_eq!((reader.newest(), notes.load(Ordering::Acquire)), (1, 1));
            let read = |ring: &RingReader, role| {
                let (mut last, mut frame, mut out) = (0, OcFrame::default(), vec![0; expected.len()]);
                assert_eq!(ring.read_next_for_role_with_zoom(&mut last, role, &mut frame, &mut out).unwrap(), 721);
                assert_eq!(last, 1);
                assert_eq!(out, expected);
                frame
            };
            let frame = read(&reader, Some(Role::Wide as u32));
            assert_eq!(frame, read(&legacy_reader, Some(Role::Wide as u32)));
            assert_eq!(frame, read(&reader, None));
            assert_eq!(
                (frame.fps, frame.orientation, frame.timestamp_ns, frame.still_tag(), frame.reserved[1]),
                (fps, 90, stamp, 0, feedback)
            );
            assert_eq!(sink.write_packed_nv12((w, h), stamp, &mut |_| panic!("duplicate PTS read")), Err(libc::EPROTO));
            sink.lock().running = false;
            assert_eq!(
                sink.write_packed_nv12((w, h), stamp + 1, &mut |_| panic!("stopped read")),
                Err(libc::ECANCELED)
            );
            assert_eq!((reader.newest(), notes.load(Ordering::Acquire)), (1, 1));
        }
    }

    #[test]
    fn raw_still_keeps_calibration_and_bayer_rows_out_of_preview() {
        let core = Core::new(Some("test"), None, None).unwrap();
        let reader = crate::ring::RingReader::attach(core.ring_fd().unwrap()).unwrap();
        let stream = &core.stream;
        stream.lock().running = true;
        let (width, height, stride) = (512, 258, 1088);
        let mut header = [0_u8; OC_RAW_HEADER_BYTES];
        header[..4].copy_from_slice(b"RAW1");
        header[8] = 255;
        let samples: Vec<_> = (0..height * stride).map(|i| (i % 251) as u8).collect();
        // Short buffer and truncated metadata must not publish a tag.
        stream.raw_still(&samples[..stride], stride, width, height, &header, 77, -100, 9);
        stream.raw_still(&samples, stride, width, height, &header[..64], 77, -100, 9);
        assert_eq!(reader.newest_still(), 0);
        stream.raw_still(&samples, stride, width, height, &header, 77, -100, 9);
        assert_eq!(reader.newest(), 0);
        let mut frame = OcFrame::default();
        let mut last = 0;
        assert_eq!(reader.read_still(&mut last, &mut frame, &mut []), Err(crate::ring::ReadError::TooBig));
        assert_eq!(last, 0);
        assert_eq!((frame.format, frame.timestamp_ns, frame.still_tag()), (OC_FMT_RAW16, 77, 9));
        assert_eq!(frame.bytes as usize, OC_RAW_HEADER_BYTES + width * height * 2);
        let mut output = vec![0; frame.bytes as usize];
        reader.read_still(&mut last, &mut frame, &mut output).unwrap();
        assert_eq!(&output[..OC_RAW_HEADER_BYTES], &header);
        for (row, data) in output[OC_RAW_HEADER_BYTES..].chunks_exact(width * 2).enumerate() {
            assert_eq!(data, &samples[row * stride..][..width * 2]);
        }
    }

    #[test]
    fn core_with_the_test_backend() {
        let notes = Arc::new(AtomicU64::new(0));
        let n = Arc::clone(&notes);
        assert_eq!(Core::new(Some("nonsense"), None, None).err(), Some(libc::EINVAL));
        let mut core = Core::new(Some("test"), Some(Box::new(move |s| n.store(s, Ordering::Release))), None).unwrap();
        assert_eq!(core.list(), Ok(5));
        assert_eq!(core.find("wide"), Some(0));
        assert_eq!(core.find("front"), Some(1));
        assert_eq!(core.find("ultrawide"), Some(2));
        assert_eq!(core.find("tele3"), Some(3));
        assert_eq!(core.find("tele5"), Some(4));
        assert_eq!(core.find("id:2"), Some(2));
        assert!(core.start(core.find("wide").unwrap(), 3840, 2160, 30).is_ok());
        assert_eq!((core.width(), core.height()), (3840, 2160));
        core.stop();
        let wide = core.find("wide").unwrap();
        assert_eq!(core.start(wide, 4096, 2160, 30), Err(libc::ENOTSUP));
        assert!(core.start(wide, 1280, 720, 24).is_ok()); // legacy variable ranges remain usable
        core.stop();
        assert_eq!(core.start_with_raw_still_and_fps(wide, 1280, 720, 24, None, false, true), Err(libc::ENOTSUP));
        assert_eq!(core.find("3"), Some(3));
        assert!(core.find("9").is_none() && core.find("id:x").is_none() && core.find("").is_none());
        let reader = RingReader::attach(core.ring_fd().unwrap()).unwrap();
        let mut last = reader.newest();
        assert!(core.start(core.find("wide").unwrap(), 1280, 720, 60).is_ok());
        assert!(core.width() == 1280 && core.height() == 720 && core.fps() == 60);
        let mut picture = vec![0u8; OC_FRAME_BYTES_MAX as usize];
        let (mut f, mut before) = (OcFrame::default(), OcFrame::default());
        let (mut got, mut in_order, mut pictures) = (0, 0, 0);
        for _ in 0..3000 {
            if got == 12 {
                break;
            }
            if reader.read(&mut last, &mut f, &mut picture).is_err() {
                nap(1);
                continue;
            }
            got += 1;
            if f.sequence > before.sequence && f.timestamp_ns > before.timestamp_ns {
                in_order += 1;
            }
            if f.width == 1280
                && f.height == 720
                && f.stride == 1280
                && f.format == OC_FMT_NV12
                && f.role == Role::Wide as u32
                && f.orientation == 90
                && f.fps == 60
                && is_test_picture(&f, &picture)
            {
                pictures += 1;
            }
            before = f;
        }
        assert_eq!((got, in_order, pictures), (12, 12, 12));
        // 60 frames a second by the frames' own times.
        let st = core.stats();
        assert!(st.frames >= 12 && st.last_ns > st.first_ns);
        let fps = (st.frames - 1) as f64 * 1e9 / (st.last_ns - st.first_ns) as f64;
        assert!(fps > 59.0 && fps < 61.0, "{fps}");
        core.stop();
        let stopped = core.stats().sequence;
        nap(60);
        assert_eq!(core.stats().sequence, stopped);
        assert_eq!(notes.load(Ordering::Acquire), stopped);
        // Another camera, a size it does not have: the nearest; the numbering goes on. What the ring holds from
        // before the start is passed over, as xnuhost's end does.
        last = reader.newest();
        assert!(core.start(core.find("front").unwrap(), 1000, 750, 30).is_ok());
        assert!(core.width() == 640 && core.height() == 480 && core.fps() == 30);
        for _ in 0..3000 {
            if reader.read(&mut last, &mut f, &mut picture).is_ok() {
                break;
            }
            nap(1);
        }
        assert!(f.sequence > stopped && f.width == 640 && f.height == 480);
        assert!(f.role == Role::Front as u32 && f.orientation == 270 && is_test_picture(&f, &picture));
        core.stop();
        core.stop(); // twice is harmless
        assert_eq!(core.torch_level(), 0);
        assert_eq!(core.set_torch(0, 750), Ok(()));
        assert_eq!(core.torch_level(), 750);
        assert_eq!(core.set_torch(Role::Wide as u32, 1500), Ok(()));
        assert_eq!(core.torch_level(), 1000);
        assert_eq!(core.set_torch(0, 0), Ok(()));
        assert_eq!(core.torch_level(), 0);
    }

    #[test]
    fn logical_exact_start_and_live_zoom_stay_on_one_parent_or_fail_closed() {
        #[derive(Default)]
        struct Observer {
            opens: Vec<String>,
            zooms: Vec<f32>,
            stops: usize,
            reject: bool,
            initial: Vec<(i32, i32, i32, i32, u32)>,
            private_offered: bool,
            private_started: bool,
            still: Option<(i32, i32)>,
            preview_only: bool,
        }
        struct GroupBackend(Arc<Mutex<Observer>>, Option<LogicalVideoGroup>);
        impl Backend for GroupBackend {
            fn name(&self) -> &'static str {
                "fixture"
            }
            fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
                TestBackend::default().list(max)
            }
            fn logical_video_group(&self, camera: &CamInfo, _w: i32, _h: i32, _fps: i32) -> Option<LogicalVideoGroup> {
                let mut parent = CamInfo { id: "logical-rear".into(), logical: true, ..camera.clone() };
                // Not combined with any bound member: only the unbound parent describes this stream.
                parent.fps.extend([(24, 24), (120, 120)]);
                parent.modes.outputs = crate::proto::FIXED_VIDEO_SIZES
                    .iter()
                    .map(|&(w, h)| (crate::meta::FORMAT_YUV_420_888, w as i32, h as i32))
                    .collect();
                parent.modes.request_keys = vec![crate::meta::CAM_TAG_AE_TARGET_FPS_RANGE as i32];
                parent.modes.logical_yuv_min_ns = [Some(8_333_334), Some(16_666_667), Some(16_666_667)];
                Some(LogicalVideoGroup {
                    parent,
                    initial_zoom_milli: 1000,
                    private_video: false,
                    members: vec![
                        ("w".into(), Role::Wide),
                        ("u".into(), Role::Ultrawide),
                        ("t".into(), Role::Tele3),
                        ("s".into(), Role::Tele5),
                    ],
                })
            }
            fn logical_photo_group(&self, camera: &CamInfo) -> Option<LogicalVideoGroup> {
                let mut g = self.logical_video_group(camera, 0, 0, 0)?;
                g.parent.sizes = vec![(1440, 1080), (1920, 1440), (4000, 3000), (4080, 3060)];
                Some(g)
            }
            fn highres_photo_capacity(&self) -> bool {
                true
            }
            fn highres_photo_group(&self, camera: &CamInfo, size: (u32, u32)) -> Option<LogicalVideoGroup> {
                crate::msg::highres_photo_size_bit(size)?;
                if camera.role != Role::Wide {
                    return None;
                }
                self.logical_photo_group(camera)
            }
            fn set_still(&mut self, still: Option<(i32, i32)>) {
                self.0.lock().unwrap().still = still;
            }
            fn still_size(&self) -> Option<(i32, i32)> {
                let o = self.0.lock().unwrap();
                (!o.preview_only).then_some(o.still).flatten()
            }
            fn private_logical_video_group(
                &self,
                camera: &CamInfo,
                w: i32,
                h: i32,
                fps: i32,
            ) -> Option<LogicalVideoGroup> {
                if !self.0.lock().unwrap().private_offered {
                    return None;
                }
                let mut group = self.logical_video_group(camera, w, h, fps)?;
                group.private_video = true;
                group.parent.sizes.retain(|&s| s != (3840, 2160));
                group.parent.modes.outputs.retain(|&(_, w, h)| (w, h) != (3840, 2160));
                group.parent.modes.outputs.push((crate::meta::FORMAT_IMPLEMENTATION_DEFINED, 3840, 2160));
                group.parent.modes.logical_private_min_ns[2] = Some(33_333_333);
                group.parent.modes.session_keys.push(crate::meta::CAM_TAG_AE_TARGET_FPS_RANGE as i32);
                Some(group)
            }
            fn arm_logical_group(&mut self, group: Option<LogicalVideoGroup>) {
                self.1 = group;
            }
            fn start(
                &mut self,
                c: &CamInfo,
                w: i32,
                h: i32,
                lo: i32,
                hi: i32,
                _sink: Arc<dyn FrameSink>,
            ) -> Result<(), i32> {
                assert_eq!(self.1.is_some(), c.id == "logical-rear");
                let mut s = self.0.lock().unwrap();
                if let Some(group) = &self.1 {
                    s.initial.push((w, h, lo, hi, group.initial_zoom_milli));
                    s.private_started = group.private_video;
                }
                s.opens.push(c.id.clone());
                if s.reject && self.1.is_some() {
                    Err(libc::EOPNOTSUPP)
                } else {
                    Ok(())
                }
            }
            fn stop(&mut self) {
                self.0.lock().unwrap().stops += 1;
            }
            fn set_control(&mut self, c: CameraControl) -> Result<(), i32> {
                if let CameraControl::ZoomRatio(z) = c {
                    if !(0.6..=100.0).contains(&z) {
                        return Err(libc::ERANGE);
                    }
                    self.0.lock().unwrap().zooms.push(z);
                }
                Ok(())
            }
        }
        let obs = Arc::new(Mutex::new(Observer::default()));
        let backend = FallbackBackend::new(Box::new(GroupBackend(obs.clone(), None)), Box::new(TestBackend::default()));
        let mut core = Core::with_backend(Box::new(backend), None, None).unwrap();
        core.list().unwrap();
        let wide = core.by_role(Role::Wide as u32).unwrap();
        let front = core.by_role(Role::Front as u32).unwrap();
        for (w, h) in [(1280, 720), (1920, 1080), (3840, 2160)] {
            for fps in [24, 30, 60, 120] {
                let supported = fps <= 60 && (w, h, fps) != (3840, 2160, 60);
                assert_eq!(
                    core.logical_video_roles(wide, w, h, fps),
                    if supported { 0x3a } else { 0 },
                    "{w}x{h}@{fps}"
                );
            }
        }
        assert_eq!(core.logical_video_roles(wide, 640, 480, 30), 0);
        assert_eq!(core.logical_video_roles(wide, 1920, 1080, 25), 0);
        assert_eq!(core.logical_video_roles(front, 3840, 2160, 30), 0);
        core.start_logical_video(wide, 3840, 2160, 30).unwrap();
        for z in [0.6, 1., 2.0, 3.0, 5.0, 2.7] {
            core.set_control(CameraControl::ZoomRatio(z)).unwrap();
        }
        assert_eq!(core.start_logical_video(front, 3840, 2160, 30), Err(libc::ENOTSUP));
        {
            let s = obs.lock().unwrap();
            assert_eq!(s.opens, ["logical-rear"]);
            assert_eq!(s.initial, [(3840, 2160, 30, 30, 1000)]);
            assert_eq!(s.zooms, [0.6, 1., 2., 3., 5., 2.7]);
            assert_eq!(s.stops, 0);
        }
        core.stop();
        obs.lock().unwrap().reject = true;
        assert_eq!(core.start_logical_video(wide, 3840, 2160, 30), Err(libc::EOPNOTSUPP));
        assert!(!core.running());
        assert_eq!(obs.lock().unwrap().opens, ["logical-rear", "logical-rear"]);
        // The caller explicitly requests the legacy physical fallback; no group was left armed.
        core.start_fixed_video(wide, 3840, 2160, 30).unwrap();
        assert_eq!(obs.lock().unwrap().opens.last().unwrap(), &core.cameras()[wide].id);
        obs.lock().unwrap().reject = false;
        for (w, h, fps, milli) in [(1280, 720, 24, 600), (1920, 1080, 60, 3000), (3840, 2160, 24, 5000)] {
            core.start_logical_video_at(wide, w, h, fps, milli).unwrap();
            assert_eq!(obs.lock().unwrap().initial.last(), Some(&(w, h, fps, fps, milli)));
            assert_eq!(core.controls().zoom_ratio, Some(milli as f32 / 1000.));
        }
        let attempts = obs.lock().unwrap().initial.len();
        for invalid in [0, 599, 5001, u32::MAX] {
            assert_eq!(core.start_logical_video_at(wide, 1920, 1080, 60, invalid), Err(libc::ERANGE));
        }
        assert!(core.running());
        assert_eq!(obs.lock().unwrap().initial.len(), attempts);
        core.set_control(CameraControl::ZoomRatio(3.7)).unwrap();
        core.set_control(CameraControl::AfTrigger(1)).unwrap();
        assert_eq!(core.set_control(CameraControl::ZoomRatio(0.5)), Err(libc::ERANGE));
        core.set_control(CameraControl::Reset).unwrap();
        assert_eq!(core.controls(), ControlState { zoom_ratio: Some(3.7), ..ControlState::default() });
        core.start_fixed_video(wide, 1920, 1080, 30).unwrap();
        core.set_control(CameraControl::ZoomRatio(3.7)).unwrap();
        core.set_control(CameraControl::Reset).unwrap();
        assert_eq!(core.controls(), ControlState::default());
        assert_eq!(core.start_private_logical_video_at(wide, 3840, 2160, 60, 1000), Err(libc::ENOTSUP));
        obs.lock().unwrap().private_offered = true;
        assert_eq!(core.logical_video_roles(wide, 3840, 2160, 60), 0);
        assert_eq!(core.private_logical_video_roles(wide, 3840, 2160, 60), 0x3a);
        assert_eq!(core.private_logical_video_roles(wide, 3840, 2160, 24), 0x3a);
        assert_eq!(core.private_logical_video_roles(wide, 3840, 2160, 120), 0);
        assert_eq!(core.private_logical_video_roles(wide, 1920, 1080, 60), 0); // not advertised PRIVATE
        assert_eq!(core.start_logical_video_at(wide, 3840, 2160, 60, 1000), Err(libc::ENOTSUP));
        core.start_logical_video_at(wide, 3840, 2160, 30, 3000).unwrap();
        assert!(!obs.lock().unwrap().private_started);
        core.start_private_logical_video_at(wide, 3840, 2160, 60, 5000).unwrap();
        assert!(obs.lock().unwrap().private_started);
        assert_eq!((core.width(), core.height(), core.fps()), (3840, 2160, 60));
        core.start_private_logical_video_at(wide, 3840, 2160, 24, 1000).unwrap();
        assert_eq!((core.width(), core.height(), core.fps()), (3840, 2160, 24));
        assert!(obs.lock().unwrap().private_started);
        obs.lock().unwrap().reject = true;
        let attempts = obs.lock().unwrap().opens.len();
        assert_eq!(core.start_private_logical_video_at(wide, 3840, 2160, 60, 1000), Err(libc::EOPNOTSUPP));
        assert_eq!(obs.lock().unwrap().opens.len(), attempts + 1);
        assert!(!core.running());
        let geometry = ((1440, 1080), (4000, 3000));
        assert_eq!(core.logical_photo_geometry(wide), Some(geometry));
        assert_eq!(core.logical_photo_geometry(front), None);
        assert_eq!(core.start_logical_photo_at(wide, (geometry.0, (4080, 3060)), 30, 1000), Err(libc::ENOTSUP));
        assert_eq!(core.start_logical_photo_at(wide, geometry, 60, 1000), Err(libc::ENOTSUP));
        let n = obs.lock().unwrap().opens.len();
        assert_eq!(core.start_logical_photo_at(wide, geometry, 30, 3000), Err(libc::EOPNOTSUPP));
        assert_eq!(obs.lock().unwrap().opens.len(), n + 1); // no lower-res or physical retry
        obs.lock().unwrap().reject = false;
        obs.lock().unwrap().preview_only = true;
        assert_eq!(core.start_logical_photo_at(wide, geometry, 30, 3000), Err(libc::ENOTSUP));
        assert!(!core.running());
        obs.lock().unwrap().preview_only = false;
        core.start_logical_photo_at(wide, geometry, 30, 3000).unwrap();
        for z in [0.6, 1., 3., 5., 1.] {
            core.set_control(CameraControl::ZoomRatio(z)).unwrap();
        }
        assert!(core.logical_photo_running());
        assert_eq!(core.still_size(), Some((4000, 3000)));
        assert_eq!(obs.lock().unwrap().opens[n..], ["logical-rear"; 3]);
        assert_eq!(core.highres_photo_modes(wide), crate::msg::HIGHRES_PHOTO_MASK);
        assert_eq!(core.highres_photo_modes(front), 0);
        assert_eq!(core.stream.lock().ring.still_slot_bytes(), crate::msg::HIGHRES_PHOTO_MAX_BYTES);
        for size in crate::msg::HIGHRES_PHOTO_SIZES {
            let pair = (crate::msg::HIGHRES_PHOTO_PREVIEW, size);
            let initial = if size == crate::msg::HIGHRES_PHOTO_SIZES[0] {
                3000
            } else {
                assert_eq!(core.start_logical_photo_at(wide, pair, 30, 3000), Err(libc::ENOTSUP));
                1000
            };
            assert_eq!(core.start_logical_photo_at(wide, pair, 30, 599), Err(libc::ENOTSUP));
            assert_eq!(core.start_logical_photo_at(wide, pair, 30, 5001), Err(libc::ENOTSUP));
            assert_eq!(core.start_logical_photo_at(wide, pair, 60, 1000), Err(libc::ENOTSUP));
            assert_eq!(core.start_logical_photo_at(front, pair, 30, 1000), Err(libc::ENOTSUP));
            core.start_logical_photo_at(wide, pair, 30, initial).unwrap();
            assert_eq!(obs.lock().unwrap().initial.last().unwrap().4, initial);
            assert_eq!(core.still_size(), Some((size.0 as i32, size.1 as i32)));
            assert!(core.logical_photo_running());
            let role = if size == crate::msg::HIGHRES_PHOTO_SIZES[0] { Role::Tele3 } else { Role::Wide };
            let (w, h) = (size.0 as usize, size.1 as usize);
            let y = vec![42; w * h];
            let uv = vec![128; w * h / 2];
            let picture = Yuv {
                width: w,
                height: h,
                y_stride: w,
                c_stride: w,
                c_step: 2,
                y: &y,
                cb: &uv[..uv.len() - 1],
                cr: &uv[1..],
            };
            let reader = RingReader::attach(core.ring_fd().unwrap()).unwrap();
            let mut last = reader.newest_still();
            let wrong_role = if role == Role::Wide { Role::Tele3 } else { Role::Front };
            core.stream.still_with_zoom(&picture, 123, 0, 7, wrong_role as u32, initial);
            core.stream.still_with_zoom(&picture, 123, 0, 7, role as u32, 0);
            if role == Role::Wide {
                // A valid default Photo24 frame must never be accepted by a fresh source50 session.
                let smaller = Yuv { width: 5712, height: 4284, ..picture };
                core.stream.still_with_zoom(&smaller, 123, 0, 7, role as u32, initial);
                core.stream.still_with_zoom(&picture, 123, 0, 7, role as u32, 3000);
            }
            assert_eq!(reader.newest_still(), last);
            core.stream.still_with_zoom(&picture, 123, 0, 7, role as u32, initial);
            let mut out = vec![0; w * h * 3 / 2];
            let mut frame = OcFrame::default();
            assert_eq!(
                reader.read_still_for_role_with_zoom(&mut last, Some(role as u32), &mut frame, &mut out),
                Ok(initial)
            );
            assert_eq!(
                (frame.width, frame.height, frame.bytes, frame.still_tag(), frame.timestamp_ns),
                (size.0, size.1, out.len() as u32, 7, 123)
            );
            assert_eq!((&out[..w * h], &out[w * h..]), (&y[..], &uv[..]));
            assert_eq!(reader.newest(), 0);
        }

        assert_eq!(obs.lock().unwrap().opens[n..], ["logical-rear"; 5]);
    }

    #[test]
    fn fallback_uses_its_own_physical_id_geometry_and_still_size_after_switch() {
        #[derive(Default)]
        struct Inventory {
            secondary: bool,
            opened: Arc<Mutex<Vec<(String, String)>>>,
            still: Option<(i32, i32)>,
        }
        impl Backend for Inventory {
            fn name(&self) -> &'static str {
                if self.secondary {
                    "secondary"
                } else {
                    "primary"
                }
            }
            fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
                let mut cameras = TestBackend::default().list(max)?;
                if self.secondary {
                    cameras.retain(|c| c.id != "4");
                    let tele = cameras.iter_mut().find(|c| c.id == "3").unwrap();
                    tele.id = "6".into();
                    tele.parent = "0".into();
                    tele.sizes = vec![(4080, 3060), (1440, 1080), (1280, 720)];
                    tele.fps = vec![(24, 24), (30, 30)];
                    tele.orientation = 270;
                }
                Ok(cameras)
            }
            fn start(&mut self, c: &CamInfo, _: i32, _: i32, _: i32, _: i32, _: Arc<dyn FrameSink>) -> Result<(), i32> {
                if !self.secondary {
                    return Err(libc::EACCES);
                }
                self.opened.lock().unwrap().push((c.id.clone(), c.parent.clone()));
                Ok(())
            }
            fn stop(&mut self) {}
            fn set_still(&mut self, size: Option<(i32, i32)>) {
                self.still = size;
            }
            fn still_size(&self) -> Option<(i32, i32)> {
                self.still
            }
        }
        let secondary = Inventory { secondary: true, ..Inventory::default() };
        let opened = Arc::clone(&secondary.opened);
        let fb = FallbackBackend::new(Box::new(Inventory::default()), Box::new(secondary));
        let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
        core.list().unwrap();
        let (wide, tele3, tele5) =
            (core.find("wide").unwrap(), core.find("tele3").unwrap(), core.find("tele5").unwrap());
        core.start(wide, 1920, 1080, 30).unwrap();
        core.start_with_still(tele3, 1920, 1080, 30, Some((4096, 3072))).unwrap();
        assert_eq!(opened.lock().unwrap().as_slice(), &[("0".into(), "".into()), ("6".into(), "0".into())]);
        assert_eq!(core.camera().unwrap().id, "6");
        assert_eq!((core.width(), core.height(), core.fps()), (1280, 720, 30));
        assert_eq!(core.stream.lock().orientation, 270);
        assert_eq!(core.still_size(), Some((4080, 3060)));
        // An unavailable lens must never resolve to a different rear sensor and report tele5.
        assert_eq!(core.start(tele5, 1920, 1080, 30), Err(libc::EACCES));
        // Strict capture cannot silently substitute a different ID by matching the role.
        assert_eq!(core.start_fixed_video(tele3, 1280, 720, 30), Err(libc::EACCES));
        assert_eq!(opened.lock().unwrap().len(), 2);
    }

    #[test]
    fn fallback_backend_handles_hal_or_ndk_unavailability() {
        struct StubBackend {
            name: &'static str,
            list_res: Result<usize, i32>,
            start_err: Option<i32>,
            started: Arc<AtomicBool>,
        }
        impl Backend for StubBackend {
            fn name(&self) -> &'static str {
                self.name
            }
            fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
                match self.list_res {
                    Ok(0) => Ok(Vec::new()),
                    Ok(n) => Ok(TestBackend::default().list(max.min(n)).unwrap()),
                    Err(e) => Err(e),
                }
            }
            fn start(&mut self, _: &CamInfo, _: i32, _: i32, _: i32, _: i32, _: Arc<dyn FrameSink>) -> Result<(), i32> {
                if let Some(e) = self.start_err {
                    return Err(e);
                }
                self.started.store(true, Ordering::Release);
                Ok(())
            }
            fn stop(&mut self) {
                self.started.store(false, Ordering::Release);
            }
        }

        // Case 1: Primary HAL returns ENOENT (e.g. HIDL-only device without AIDL ICameraProvider) -> NDK fallback.
        let p_started = Arc::new(AtomicBool::new(false));
        let s_started = Arc::new(AtomicBool::new(false));
        let fb = FallbackBackend::new(
            Box::new(StubBackend { name: "hal", list_res: Err(libc::ENOENT), start_err: None, started: p_started }),
            Box::new(StubBackend { name: "ndk", list_res: Ok(2), start_err: None, started: Arc::clone(&s_started) }),
        );
        let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
        assert_eq!(core.list(), Ok(2));
        assert_eq!(core.backend_name(), "ndk");
        assert_eq!(core.start(core.find("wide").unwrap(), 1280, 720, 30), Ok(()));
        assert!(s_started.load(Ordering::Acquire));
        core.stop();
        assert!(!s_started.load(Ordering::Acquire));

        // Case 2: Primary NDK lists cameras but start() returns EACCES (permission denied) -> HAL fallback.
        let p_started = Arc::new(AtomicBool::new(false));
        let s_started = Arc::new(AtomicBool::new(false));
        let fb = FallbackBackend::new(
            Box::new(StubBackend { name: "ndk", list_res: Ok(2), start_err: Some(libc::EACCES), started: p_started }),
            Box::new(StubBackend { name: "hal", list_res: Ok(2), start_err: None, started: Arc::clone(&s_started) }),
        );
        let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
        assert_eq!(core.list(), Ok(2));
        assert_eq!(core.backend_name(), "ndk");
        assert_eq!(core.start(core.find("front").unwrap(), 1280, 720, 30), Ok(()));
        assert_eq!(core.backend_name(), "hal");
        assert!(s_started.load(Ordering::Acquire));
        core.stop();

        // The secondary lists a wide and front only. A shared facing is no proof of a telephoto.
        let s_started = Arc::new(AtomicBool::new(false));
        let fb = FallbackBackend::new(
            Box::new(StubBackend {
                name: "ndk",
                list_res: Ok(5),
                start_err: Some(libc::EACCES),
                started: Arc::new(AtomicBool::new(false)),
            }),
            Box::new(StubBackend { name: "hal", list_res: Ok(2), start_err: None, started: Arc::clone(&s_started) }),
        );
        let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
        assert_eq!(core.list(), Ok(5));
        assert_eq!(core.start(core.find("tele5").unwrap(), 1920, 1080, 30), Err(libc::EACCES));
        assert!(!s_started.load(Ordering::Acquire));

        // A failed fallback must not take over future opens from the primary.
        let fb = FallbackBackend::new(
            Box::new(StubBackend {
                name: "ndk",
                list_res: Ok(2),
                start_err: Some(libc::EACCES),
                started: Arc::new(AtomicBool::new(false)),
            }),
            Box::new(StubBackend {
                name: "hal",
                list_res: Ok(2),
                start_err: Some(libc::EIO),
                started: Arc::new(AtomicBool::new(false)),
            }),
        );
        let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
        core.list().unwrap();
        assert_eq!(core.start(core.find("wide").unwrap(), 1920, 1080, 30), Err(libc::EIO));
        let front = core.find("front").unwrap();
        let selected = core.backend.select_for_start(&core.cameras[front], None).unwrap();
        assert_eq!(selected.role, Role::Front);
        assert_eq!(core.backend_name(), "ndk");

        // Case 3: Primary start() returns EOPNOTSUPP -> must NOT switch backends (stays on primary for mode retry).
        let p_started = Arc::new(AtomicBool::new(false));
        let s_started = Arc::new(AtomicBool::new(false));
        let fb = FallbackBackend::new(
            Box::new(StubBackend {
                name: "hal",
                list_res: Ok(2),
                start_err: Some(libc::EOPNOTSUPP),
                started: p_started,
            }),
            Box::new(StubBackend { name: "ndk", list_res: Ok(2), start_err: None, started: Arc::clone(&s_started) }),
        );
        let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
        assert_eq!(core.list(), Ok(2));
        assert_eq!(core.start(core.find("wide").unwrap(), 1280, 720, 30), Err(libc::EOPNOTSUPP));
        assert_eq!(core.backend_name(), "hal");
        assert!(!s_started.load(Ordering::Acquire));

        // Case 4: Gate disabled (e.g. takeover mode with cameraserver stopped): HAL failure on list() or start()
        // must NEVER touch the secondary NDK backend (avoids multi-second cameraserver hangs).
        let sec_touched = Arc::new(AtomicBool::new(false));
        struct PanicIfUsed {
            touched: Arc<AtomicBool>,
        }
        impl Backend for PanicIfUsed {
            fn name(&self) -> &'static str {
                "ndk"
            }
            fn list(&mut self, _: usize) -> Result<Vec<CamInfo>, i32> {
                self.touched.store(true, Ordering::Release);
                Err(libc::EIO)
            }
            fn start(&mut self, _: &CamInfo, _: i32, _: i32, _: i32, _: i32, _: Arc<dyn FrameSink>) -> Result<(), i32> {
                self.touched.store(true, Ordering::Release);
                Err(libc::EIO)
            }
            fn stop(&mut self) {}
        }
        // 4a: HAL unavailable on list() with cameraserver stopped -> skips NDK.
        let fb = FallbackBackend::with_gate(
            Box::new(StubBackend {
                name: "hal",
                list_res: Err(libc::ENOENT),
                start_err: None,
                started: Arc::new(AtomicBool::new(false)),
            }),
            Box::new(PanicIfUsed { touched: Arc::clone(&sec_touched) }),
            Box::new(|| false),
        );
        let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
        assert_eq!(core.list(), Err(libc::ENOENT));
        assert!(!sec_touched.load(Ordering::Acquire));

        // 4b: HAL enumerated cameras, start() fails with EIO or EACCES while cameraserver stopped -> skips NDK.
        for err in [libc::EIO, libc::EBUSY, libc::EACCES, libc::ENODEV] {
            let fb = FallbackBackend::with_gate(
                Box::new(StubBackend {
                    name: "hal",
                    list_res: Ok(2),
                    start_err: Some(err),
                    started: Arc::new(AtomicBool::new(false)),
                }),
                Box::new(PanicIfUsed { touched: Arc::clone(&sec_touched) }),
                Box::new(|| false),
            );
            let mut core = Core::with_backend(Box::new(fb), None, None).unwrap();
            assert_eq!(core.list(), Ok(2));
            assert_eq!(core.start(core.find("wide").unwrap(), 1280, 720, 30), Err(err));
            assert_eq!(core.backend_name(), "hal");
            assert!(!sec_touched.load(Ordering::Acquire));
        }

        // Case 5: process_cmdline_matches detects both bare and full-path argv[0].
        assert!(process_cmdline_matches(b"system_server\0", b"system_server"));
        assert!(process_cmdline_matches(b"/system/bin/cameraserver\0--foo\0", b"cameraserver"));
        assert!(process_cmdline_matches(b"cameraserver\0", b"cameraserver"));
        assert!(!process_cmdline_matches(b"/system/bin/cameraserver2\0", b"cameraserver"));
        assert!(!process_cmdline_matches(b"", b"cameraserver"));
    }
}

#[cfg(test)]
mod permission_stub_tests {
    use super::permission_stub_reply;

    #[test]
    fn permission_stub_answers_the_three_checker_calls_and_nothing_else() {
        assert_eq!(permission_stub_reply(1), Some(true)); // checkPermission: status + int
        assert_eq!(permission_stub_reply(3), Some(true)); // checkOp: status + int
        assert_eq!(permission_stub_reply(2), Some(false)); // finishDataDelivery: void
        assert_eq!(permission_stub_reply(0), None);
        assert_eq!(permission_stub_reply(4), None);
    }
}
