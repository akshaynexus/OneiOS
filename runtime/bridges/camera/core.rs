// SPDX-License-Identifier: MIT
//! The camera helper's core: one back end, one running stream, its frames converted to NV12 straight into the ring.
//! Also the test back end (a moving picture without a camera).
use crate::cam_log;
use crate::convert::{centre_window, yuv_scale_to_nv12, yuv_to_nv12, Yuv};
use crate::meta::{assign_roles, CamInfo, CAM_MAX_LIST};
use crate::proto::{exposure_pack, OC_EXPOSURE_BIAS_MAX, OC_EXPOSURE_BIAS_MIN, OC_EXPOSURE_FRAMES_MAX};
use crate::proto::{still_format, OC_LEGACY_HEIGHT, OC_LEGACY_WIDTH, OC_STILL_TAG_MAX};
use crate::proto::{OcFrame, OcFrameMeta, Role, OC_FACING_BACK, OC_FACING_FRONT, OC_FMT_NV12, OC_FRAME_MAGIC};
use crate::proto::{OC_MAX_HEIGHT, OC_MAX_WIDTH, ONEIOS_CAMERA_ZOOM_MAX, ONEIOS_CAMERA_ZOOM_MIN};
use crate::ring::{RingWriter, CAM_RING_SLOTS, CAM_RING_STILL_SLOTS};
use crate::util::{monotonic_ns, sleep_until, strerror};
use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

/// How long a camera open may go unanswered before the helper says the camera service hangs.
const OPEN_WARN_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// A frame's exposure, as the back end knows it (2026-12-10, Smart HDR's EV- frame; [`OcFrame::reserved`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exposure {
    /// the exposure time in nanoseconds (0: not known)
    pub time_ns: u64,
    /// the sensor's sensitivity, ISO (0: not known)
    pub iso: u32,
    /// the bias the frame was asked at ([`Backend::set_exposure`]), milli-EV (0: the AE's own)
    pub bias_milli: i32,
    /// the frame's capture result as the HAL gave it (2026-12-11; None: a back end that reads none): it goes to the
    /// guest after the picture ([`crate::proto::OC_FRAME_META`])
    pub meta: Option<OcFrameMeta>,
}

impl Exposure {
    /// The frame header's words: `[0]` the time in microseconds, `[1]` [`exposure_pack`].
    pub fn words(&self) -> [u32; 2] {
        [(self.time_ns / 1000).min(u64::from(u32::MAX)) as u32, exposure_pack(self.iso, self.bias_milli)]
    }
}

/// Where a back end's pictures go: the core's stream.
pub trait FrameSink: Send + Sync {
    /// One picture of the stream and the sensor's time for it (a back end's thread).
    fn frame(&self, picture: &Yuv<'_>, timestamp_ns: u64);
    /// The same with the frame's exposure (a back end that knows it): the frame header carries it.
    fn frame_exposed(&self, picture: &Yuv<'_>, timestamp_ns: u64, _exposure: Exposure) {
        self.frame(picture, timestamp_ns);
    }
    /// The stream ended by itself, with this errno. Called on a back end's thread: it must not call stop().
    fn error(&self, errno: i32);
    /// A picture of the still stream ([`Backend::request_still`]) with the tag it was asked with: it goes to the ring's
    /// still lane, apart from the stream's frames. A sink without one drops it.
    fn still(&self, _picture: &Yuv<'_>, _timestamp_ns: u64, _exposure: Exposure, _tag: u32) {}
}

/// A way to the cameras (`cam_backend`).
pub trait Backend: Send {
    fn name(&self) -> &'static str;
    /// The cameras, at most `max` (an errno on failure).
    fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32>;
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
    /// Sets the camera's torch / flashlight level (`0` = off, `1..=1000` = brightness in milli-units).
    fn set_torch(&mut self, _camera: &CamInfo, _level_milli: u32) -> Result<(), i32> {
        Err(libc::ENOSYS)
    }
    /// Sets the zoom ratio x1000 of `camera` (0 = none: the camera's own). While `camera` streams: at once, without a
    /// restart; else for its next [`Backend::start`] (the core calls this before every start). A back end without a
    /// zoom ignores it.
    fn set_zoom(&mut self, _camera: &CamInfo, _ratio_milli: u32) -> Result<(), i32> {
        Ok(())
    }
    /// Exposes the next `frames` frames of the running `camera` at `bias_milli` milli-EV (the AE's exposure time x
    /// 2^(bias/1000) at the same ISO: Smart HDR's EV- frame), then the AE's own again; each such frame goes to the sink
    /// with its [`Exposure`]. ENOTSUP from a back end that cannot (the default).
    fn set_exposure(&mut self, _camera: &CamInfo, _bias_milli: i32, _frames: u32) -> Result<(), i32> {
        Err(libc::ENOTSUP)
    }
    /// Whether the back end opens constrained high-speed sessions (slow motion: 120, 240 fps), and the next
    /// [`Backend::start`]'s: `Some(batch)` = a high-speed session of `batch` requests at a time, None = an ordinary one.
    /// A back end without them keeps the default (false): the core then asks it only rates of an ordinary session.
    fn set_high_speed(&mut self, _batch: Option<i32>) -> bool {
        false
    }
    /// The next [`Backend::start`]'s still stream (2026-12-10, a photograph beside the preview): Some(size) = a second
    /// output of that size configured beside the stream, None = none. False from a back end without them (the default):
    /// the core then asks none.
    fn set_still(&mut self, _size: Option<(i32, i32)>) -> bool {
        false
    }
    /// The running stream's still stream, as the camera took it (None: none, or the camera refused it and the stream
    /// runs alone).
    fn still_size(&self) -> Option<(i32, i32)> {
        None
    }
    /// One picture of the still stream of the running `camera`, at `bias_milli` milli-EV (0: the AE's own), in a capture
    /// request with the stream: it goes to the sink's [`FrameSink::still`] with `tag`. ENOTSUP without a still stream.
    fn request_still(&mut self, _camera: &CamInfo, _bias_milli: i32, _tag: u32) -> Result<(), i32> {
        Err(libc::ENOTSUP)
    }
}

/// Whether the host takes the guest's still streams (`ONEIOS_CAMERA_STILL`, xnuhost's `camera-still=`; 0 = never: every
/// photograph is taken from the stream at the photograph's size, as before 2026-12-10). Only where the host gives
/// pictures above 1920x1080 ([`crate::meta::frame_limit`]: the Galaxy S25 Ultra's row, `camera-frame=max`): below it
/// a still would be no larger than the preview.
pub fn still_enabled(limit: (u32, u32)) -> bool {
    let on = std::env::var("ONEIOS_CAMERA_STILL").map_or(true, |v| v.trim() != "0");
    on && u64::from(limit.0) * u64::from(limit.1) > u64::from(OC_LEGACY_WIDTH) * u64::from(OC_LEGACY_HEIGHT)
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
        _ => None,
    }
}

#[cfg(target_os = "android")]
fn auto_backend() -> Box<dyn Backend> {
    // With One UI's framework running, cameraserver's own way (it keeps its book of who has the camera). In a
    // session cameraserver refuses every client (no permission service): the HAL.
    if system_server_running() {
        Box::new(crate::backend_ndk::NdkBackend::default())
    } else {
        Box::new(crate::backend_hal::HalBackend::default())
    }
}

#[cfg(not(target_os = "android"))]
fn auto_backend() -> Box<dyn Backend> {
    Box::new(TestBackend::default())
}

/// Whether One UI's framework runs: a process whose first argument is "system_server" (`cam_system_server_running`).
pub fn system_server_running() -> bool {
    let Ok(proc) = std::fs::read_dir("/proc") else { return false };
    proc.flatten().any(|e| {
        let name = e.file_name();
        let name = name.as_encoded_bytes();
        if !(b'1'..=b'9').contains(&name.first().copied().unwrap_or(0)) {
            return false;
        }
        let Ok(cmdline) = std::fs::read(e.path().join("cmdline")) else { return false };
        // C read it with fgets into 32 bytes and compared up to the first NUL.
        let first = &cmdline[..cmdline.len().min(31)];
        first.split(|&b| b == 0 || b == b'\n').next() == Some(b"system_server".as_slice())
    })
}

// ---- the stream --------------------------------------------------------------------------------------------------
/// What the core tells its owner: a frame was committed (its sequence), the stream ended (an errno).
pub type FrameNote = Box<dyn Fn(u64) + Send + Sync>;
pub type ErrorNote = Box<dyn Fn(i32) + Send + Sync>;

struct StreamState {
    ring: RingWriter,
    running: bool,
    role: Role,
    orientation: u32,
    fps: u32,
    /// of the newest frame; goes on over a stop and start
    sequence: u64,
    /// since the start
    frames: u64,
    /// sensor time of the first and the newest frame
    first_ns: u64,
    last_ns: u64,
    /// of the newest still (the still lane's own count)
    still_sequence: u64,
    /// the size the guest asked when the camera has not that size and the host scales ([`host_scale`]): each frame is
    /// the centre of the camera's picture at the guest's aspect, scaled to it; None: the camera's picture as it is
    out: Option<(usize, usize)>,
}

struct Stream {
    backend: &'static str,
    state: Mutex<StreamState>,
    /// one still written at a time (the still lane has one place); held across a still's conversion, which runs without
    /// `state` (2026-12-11): [`FrameSink::still`]
    still_gate: Mutex<()>,
    on_frame: Option<FrameNote>,
    on_error: Option<ErrorNote>,
}

impl Stream {
    fn lock(&self) -> MutexGuard<'_, StreamState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl FrameSink for Stream {
    fn frame(&self, picture: &Yuv<'_>, timestamp_ns: u64) {
        self.frame_exposed(picture, timestamp_ns, Exposure::default());
    }

    fn frame_exposed(&self, picture: &Yuv<'_>, timestamp_ns: u64, exposure: Exposure) {
        let sequence = {
            let mut s = self.lock();
            let (pw, ph) = (picture.width, picture.height);
            if !s.running || pw == 0 || ph == 0 || pw & 1 != 0 || ph & 1 != 0 {
                return;
            }
            // the asked size the host scales to (ONEIOS_CAMERA_SCALE=1), else the picture's own
            let (w, h) = s.out.filter(|&o| o != (pw, ph)).unwrap_or((pw, ph));
            let bytes = w * h * 3 / 2;
            if bytes > s.ring.slot_bytes() as usize {
                return;
            }
            let slot = s.ring.begin();
            if (w, h) == (pw, ph) {
                yuv_to_nv12(picture, s.ring.picture(slot), w);
            } else {
                yuv_scale_to_nv12(picture, centre_window(pw, ph, w, h), s.ring.picture(slot), w, h);
            }
            s.sequence += 1;
            let frame = OcFrame {
                magic: OC_FRAME_MAGIC,
                sequence: s.sequence,
                timestamp_ns,
                width: w as u32,
                height: h as u32,
                stride: w as u32,
                format: OC_FMT_NV12,
                bytes: bytes as u32,
                role: s.role as u32,
                orientation: s.orientation,
                fps: s.fps,
                reserved: exposure.words(),
                ..Default::default()
            };
            s.ring.commit_meta(slot, &frame, exposure.meta.as_ref());
            s.frames += 1;
            if s.frames == 1 {
                s.first_ns = timestamp_ns;
            }
            s.last_ns = timestamp_ns;
            s.sequence
        };
        if let Some(note) = &self.on_frame {
            note(sequence);
        }
    }

    /// A still goes into the still lane. Its picture (12 MP: 18 MiB of NV12) is converted without the stream's lock
    /// (2026-12-11, zm111-zm115: the preview's frames wait on that lock, and a photograph's four stills held it for the
    /// whole conversion each); `still_gate` keeps one still written at a time, the lane having one place.
    fn still(&self, picture: &Yuv<'_>, timestamp_ns: u64, exposure: Exposure, tag: u32) {
        let _gate = self.still_gate.lock().unwrap_or_else(PoisonError::into_inner);
        let (w, h) = (picture.width, picture.height);
        let bytes = w * h * 3 / 2;
        let (slot, place, room) = {
            let mut s = self.lock();
            if !s.running || w == 0 || h == 0 || w & 1 != 0 || h & 1 != 0 || bytes > s.ring.slot_bytes() as usize {
                cam_log!("{}: the still {tag} ({w}x{h}) does not fit the ring: dropped", self.backend);
                return;
            }
            let Some(slot) = s.ring.begin_still() else { return };
            let place = s.ring.picture(slot);
            (slot, place.as_mut_ptr(), place.len())
        };
        // SAFETY: the still lane's place `slot`, inside the ring's mapping, which lives as long as this stream (the ring
        // is made once, with the Core); its lock is odd (being written) and only a still writes it, under `still_gate`.
        yuv_to_nv12(picture, unsafe { std::slice::from_raw_parts_mut(place, room) }, w);
        let sequence = {
            let mut s = self.lock();
            s.still_sequence += 1;
            let frame = OcFrame {
                magic: OC_FRAME_MAGIC,
                sequence: s.still_sequence,
                timestamp_ns,
                width: w as u32,
                height: h as u32,
                stride: w as u32,
                format: still_format(OC_FMT_NV12, tag),
                bytes: bytes as u32,
                role: s.role as u32,
                orientation: s.orientation,
                fps: s.fps,
                reserved: exposure.words(),
                ..Default::default()
            };
            s.ring.commit_still_meta(slot, &frame, exposure.meta.as_ref());
            s.sequence
        };
        // xnuhost hears of it as of a frame: it hands a still on before the stream's newest
        if let Some(note) = &self.on_frame {
            note(sequence);
        }
    }

    fn error(&self, errno: i32) {
        cam_log!("{}: the stream ended: {}", self.backend, strerror(errno));
        if let Some(note) = &self.on_error {
            note(errno);
        }
    }
}

/// A back end writing into a ring (`cam_core`).
pub struct Core {
    backend: Box<dyn Backend>,
    stream: Arc<Stream>,
    cameras: Vec<CamInfo>,
    running: bool,
    camera: Option<usize>,
    width: i32,
    height: i32,
    fps: i32,
    torch_level: u32,
    torch_camera: Option<usize>,
    /// the zoom ratio x1000 asked for each role (index: `Role as usize`); 0 = none, the camera's own
    zoom: [u32; Role::ALL.len()],
    /// the largest picture it gives ([`crate::meta::frame_limit`]): a ring place holds one
    limit: (u32, u32),
    /// the running stream's still stream (None: none)
    still: Option<(i32, i32)>,
    /// what the running stream was opened with: a start that picks the same keeps it ([`Core::start_with_still`])
    session: Option<Session>,
    /// a stop held back until then ([`Core::stop_soon`]): the camera stays open for a start of the same session
    parked: Option<std::time::Instant>,
    /// scale to an asked size the camera lacks ([`host_scale`]), and the size the running stream's frames have
    scale: bool,
    delivered: (i32, i32),
}

/// How long a guest's stop is held back for a start of the same session ([`Core::stop_soon`]): the kernel's stop and
/// start of a restart come within a few milliseconds (zm95).
pub const STOP_HOLD: std::time::Duration = std::time::Duration::from_millis(500);

/// A running stream's camera, picture, rate and still stream as [`Core::start_with_still`] picked them (2026-12-11,
/// zm90-zm94): iOS's Photo to Video switch asked 2152x1540 after 2304x1650, the same 1920x1440 at 30 fps with the same
/// 4080x3060 still stream, and the camera was closed and opened again (the HAL's flush, about 0.5 s to the open's answer,
/// zm91's zoom 1.54 lost to the open's 1.00). A start that picks the same session now keeps the stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Session {
    index: usize,
    width: i32,
    height: i32,
    fps_lo: i32,
    fps_hi: i32,
    still: Option<(i32, i32)>,
}

/// `ONEIOS_CAMERA_RESTART=always` (the helper's environment, inherited from xnuhost's): every start closes and opens
/// the camera again, as before 2026-12-11 (the rollback of the session kept).
fn restart_always() -> bool {
    std::env::var("ONEIOS_CAMERA_RESTART").is_ok_and(|v| v.trim() == "always")
}

/// `ONEIOS_CAMERA_SCALE=1` (the helper's environment, inherited from xnuhost's; 2026-12-11, off by default,
/// docs/camera-redesign.md C2): a start asking a size the camera does not give gets its frames at that size, the centre
/// of the camera's picture at the asked aspect scaled to it in the same pass as the conversion (zm115: the plug-in's
/// hub scaled each 1920x1440 frame into its 2304x1650 pool itself, 3.6-9.4 ms a frame in the guest). Off: the camera's
/// nearest size as it is, as before.
pub fn host_scale() -> bool {
    std::env::var("ONEIOS_CAMERA_SCALE").is_ok_and(|v| v.trim() == "1")
}

/// The size a stream's frames are scaled to ([`host_scale`]): the asked `width` x `height` when it is not the camera's
/// `picked` size, both even, within `limit` and the guest's `room` (0: an older guest's) and not a high-speed
/// session's; else None (the picture as it is).
fn scale_target(
    asked: (i32, i32),
    picked: (i32, i32),
    high_speed: bool,
    limit: (u32, u32),
    room: u32,
) -> Option<(usize, usize)> {
    let (w, h) = asked;
    let fits = w >= 16 && h >= 16 && w % 2 == 0 && h % 2 == 0 && w as u32 <= limit.0 && h as u32 <= limit.1;
    let fits = fits && u64::from(w as u32) * u64::from(h as u32) * 3 / 2 <= u64::from(crate::proto::room(room));
    (fits && !high_speed && asked != picked).then_some((w as usize, h as usize))
}

/// The stream's frames at `asked` when [`scale_target`] says so (`scale`: [`host_scale`]), else as `picked`: the text
/// the start's line gets, and the size the frames have.
fn deliver_at(
    stream: &Stream,
    scale: bool,
    limit: (u32, u32),
    room: u32,
    asked: (i32, i32),
    picked: (i32, i32),
    high_speed: bool,
) -> (String, (i32, i32)) {
    let out = scale.then(|| scale_target(asked, picked, high_speed, limit, room)).flatten();
    stream.lock().out = out;
    match out {
        Some((w, h)) => {
            let (x, y, ww, wh) = centre_window(picked.0 as usize, picked.1 as usize, w, h);
            (
                format!(", scaled on the host to {w}x{h} from its centre {ww}x{wh} at {x},{y} (ONEIOS_CAMERA_SCALE=1)"),
                (w as i32, h as i32),
            )
        }
        None => (String::new(), picked),
    }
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
        Core::with_limit(backend, crate::meta::frame_limit(), on_frame, on_error)
    }

    /// The same with a picture limit of one's own (`ONEIOS_CAMERA_FRAME`'s: [`crate::meta::frame_limit_of`]), within
    /// the transport's. The ring's places are its size: 4 x 3.1 MB at 1920x1080, 4 x 18.9 MB at 4096x3072.
    pub fn with_limit(
        backend: Box<dyn Backend>,
        limit: (u32, u32),
        on_frame: Option<FrameNote>,
        on_error: Option<ErrorNote>,
    ) -> Result<Core, i32> {
        let limit = (limit.0.clamp(16, OC_MAX_WIDTH), limit.1.clamp(16, OC_MAX_HEIGHT));
        let ring = RingWriter::create_with_still(CAM_RING_SLOTS, CAM_RING_STILL_SLOTS, limit.0 * limit.1 * 3 / 2)
            .map_err(|e| errno_of(&e))?;
        let state = StreamState {
            ring,
            running: false,
            role: Role::None,
            orientation: 0,
            fps: 0,
            sequence: 0,
            frames: 0,
            first_ns: 0,
            last_ns: 0,
            still_sequence: 0,
            out: None,
        };
        let stream = Arc::new(Stream {
            backend: backend.name(),
            state: Mutex::new(state),
            still_gate: Mutex::new(()),
            on_frame,
            on_error,
        });
        Ok(Core {
            backend,
            stream,
            cameras: Vec::new(),
            running: false,
            camera: None,
            width: 0,
            height: 0,
            fps: 0,
            torch_level: 0,
            torch_camera: None,
            zoom: [0; Role::ALL.len()],
            limit,
            still: None,
            session: None,
            parked: None,
            scale: host_scale(),
            delivered: (0, 0),
        })
    }

    /// Lists the cameras and gives them their roles. The count, or the back end's errno.
    pub fn list(&mut self) -> Result<usize, i32> {
        let mut cameras = self.backend.list(CAM_MAX_LIST)?;
        cameras.truncate(CAM_MAX_LIST);
        assign_roles(&mut cameras);
        self.cameras = cameras;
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
        self.start_in(index, width, height, fps, 0)
    }

    /// The largest picture the core gives (and its ring holds).
    pub fn limit(&self) -> (u32, u32) {
        self.limit
    }

    /// [`Core::start`] for a reader whose frame buffers hold `room` picture bytes (0: no limit but the core's): the
    /// size and rate of [`CamInfo::pick_within`], the high-speed session when the rate needs one and the back end has
    /// it (else the ordinary session's top rate at that size).
    pub fn start_in(&mut self, index: usize, width: i32, height: i32, fps: i32, room: u32) -> Result<(), i32> {
        self.start_with_still(index, width, height, fps, room, (0, 0))
    }

    /// [`Core::start_in`] with a still stream (2026-12-10, a photograph beside the preview) for a photograph of `still`
    /// (0x0: none): the camera's size nearest it within the limit and the room ([`CamInfo::pick_size_within`]), when the
    /// host takes still streams ([`still_enabled`]), the stream is an ordinary session's, the still is larger than the
    /// stream and gives the stream's rate (else the stream alone, said once). [`Core::still_size`] is what the camera took.
    pub fn start_with_still(
        &mut self,
        index: usize,
        width: i32,
        height: i32,
        fps: i32,
        room: u32,
        still: (i32, i32),
    ) -> Result<(), i32> {
        let fps = if fps == 0 { 30 } else { fps };
        // The same camera, picture, rate and still stream as the running stream's (not a high-speed one): kept, no
        // close and open. The role's zoom is the running stream's already (set_zoom follows at once).
        if self.running && self.session.is_some_and(|s| s.index == index) && !restart_always() {
            let camera = &self.cameras[index];
            if let Some(pick) =
                camera.pick_within(width, height, fps, self.limit, room).filter(|p| p.high_speed.is_none())
            {
                let wanted = Session {
                    index,
                    width: pick.width,
                    height: pick.height,
                    fps_lo: pick.fps_lo,
                    fps_hi: pick.fps_hi,
                    still: self.pick_still(camera, still, &pick, room),
                };
                if self.session == Some(wanted) {
                    let scaled;
                    (scaled, self.delivered) = deliver_at(
                        &self.stream,
                        self.scale,
                        self.limit,
                        room,
                        (width, height),
                        (pick.width, pick.height),
                        false,
                    );
                    let still_said = match wanted.still {
                        Some((sw, sh)) => format!(" and the still stream {sw}x{sh}"),
                        None => String::new(),
                    };
                    self.stream.lock().running = true; // the frames go on into the ring (a held-back stop stopped them)
                    let held = match self.parked.take() {
                        Some(_) => " after the guest's stop, held back",
                        None => "",
                    };
                    cam_log!(
                        "camera {}: kept streaming {}x{} at {}-{} fps{still_said} for a start asking {width}x{height} at \
                         {fps}{held}{scaled}: the same session, not closed and opened again (ONEIOS_CAMERA_RESTART=always: \
                         it is)",
                        camera.id,
                        pick.width,
                        pick.height,
                        pick.fps_lo,
                        pick.fps_hi
                    );
                    return Ok(());
                }
            }
        }
        if self.running {
            self.stop();
        }
        let camera = self.cameras.get(index).ok_or(libc::ENODEV)?.clone();
        let Some(mut pick) = camera.pick_within(width, height, fps, self.limit, room) else {
            cam_log!("camera {} has no picture size within {}x{}", camera.id, self.limit.0, self.limit.1);
            return Err(libc::ENOENT);
        };
        if pick.high_speed.is_some() && !self.backend.set_high_speed(pick.high_speed) {
            let top = camera.size_max_fps(pick.width, pick.height).max(30);
            pick = camera.pick_within(width, height, fps.min(top), self.limit, room).unwrap_or(pick);
            pick.high_speed = None;
        }
        if pick.high_speed.is_none() {
            self.backend.set_high_speed(None);
        }
        let (w, h, lo, hi) = (pick.width, pick.height, pick.fps_lo, pick.fps_hi);
        let still_pick = self.pick_still(&camera, still, &pick, room);
        let asked_still = self.backend.set_still(still_pick) && still_pick.is_some();
        self.still = None;
        // The ratio asked for this role (or none) goes with the open: the stream begins at it.
        if let Err(e) = self.backend.set_zoom(&camera, self.zoom[camera.role as usize]) {
            cam_log!("camera {}: zoom {}/1000 not set: {}", camera.id, self.zoom[camera.role as usize], strerror(e));
        }
        // Set again once a start worked (none before: a failed start leaves no camera said).
        (self.camera, self.width, self.height, self.fps) = (None, 0, 0, 0);
        let mut scaled;
        (scaled, self.delivered) =
            deliver_at(&self.stream, self.scale, self.limit, room, (width, height), (w, h), pick.high_speed.is_some());
        {
            let mut s = self.stream.lock();
            (s.role, s.orientation, s.fps) = (camera.role, camera.orientation as u32, hi as u32);
            (s.frames, s.first_ns, s.last_ns) = (0, 0, 0);
            s.running = true;
        }
        self.running = true;
        let sink: Arc<dyn FrameSink> = self.stream.clone();
        // A camera service that never answers the open (S25 Ultra: Samsung's provider hung in its cDSP init) left the
        // helper silent with iOS saying only "no frame"; the watchdog says so once, and when the answer comes late.
        let (opened, watched) = std::sync::mpsc::channel::<()>();
        let (id, started) = (camera.id.clone(), std::time::Instant::now());
        let _ = std::thread::Builder::new().name("camera-open-watch".into()).spawn(move || {
            if watched.recv_timeout(OPEN_WARN_AFTER) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                cam_log!(
                    "camera {id}: the camera service has not answered the open for {} s (a hung HAL: on Samsung, \
                     `setprop ctl.restart sec-camera-provider` from One UI clears it)",
                    OPEN_WARN_AFTER.as_secs()
                );
            }
        });
        let name = self.backend.name();
        let attempt = self.backend.start(&camera, w, h, lo, hi, Arc::clone(&sink));
        // A refused stream configuration (EOPNOTSUPP): one smaller mode of the same lens and shape, never another lens.
        let (result, w, h) =
            match (attempt, if attempt == Err(libc::EOPNOTSUPP) { camera.fallback_size(w, h) } else { None }) {
                (Err(libc::EOPNOTSUPP), Some((smaller_w, smaller_h))) => {
                    cam_log!(
                        "{name}: camera {} refused {w}x{h}; retrying {smaller_w}x{smaller_h} on the same lens",
                        camera.id
                    );
                    let high_speed = pick.high_speed.is_some();
                    let smaller = (smaller_w, smaller_h);
                    (scaled, self.delivered) =
                        deliver_at(&self.stream, self.scale, self.limit, room, (width, height), smaller, high_speed);
                    (self.backend.start(&camera, smaller_w, smaller_h, lo, hi, sink), smaller_w, smaller_h)
                }
                (result, _) => (result, w, h),
            };
        let _ = opened.send(());
        if started.elapsed() >= OPEN_WARN_AFTER {
            cam_log!("camera {}: the open was answered after {} s", camera.id, started.elapsed().as_secs());
        }
        if let Err(e) = result {
            self.stream.lock().running = false;
            self.running = false;
            return Err(e);
        }
        (self.camera, self.width, self.height, self.fps) = (Some(index), w, h, hi);
        if asked_still {
            self.still = self.backend.still_size();
        }
        self.session = pick.high_speed.is_none().then_some(Session {
            index,
            width: w,
            height: h,
            fps_lo: lo,
            fps_hi: hi,
            still: still_pick,
        });
        let session = match pick.high_speed {
            Some(batch) => format!(", high-speed session, batches of {batch}"),
            None => String::new(),
        };
        cam_log!(
            "{name}: camera {} ({}) {w}x{h} at {lo}-{hi} fps{session} (asked {width}x{height} at {fps}, room {room}){scaled}",
            camera.id,
            camera.role.name()
        );
        Ok(())
    }

    /// The still stream for a photograph of `still` beside `pick` ([`Core::start_with_still`]): None, said why when one
    /// was asked.
    fn pick_still(
        &self,
        camera: &CamInfo,
        still: (i32, i32),
        pick: &crate::meta::Pick,
        room: u32,
    ) -> Option<(i32, i32)> {
        if still.0 <= 0 || still.1 <= 0 {
            return None;
        }
        let why = if !still_enabled(self.limit) {
            "the host takes none (camera-still=0, or frames of at most 1920x1080)".to_owned()
        } else if pick.high_speed.is_some() {
            "a high-speed session".to_owned()
        } else {
            let limit = (self.limit.0 as i32, self.limit.1 as i32);
            match camera.pick_size_within(still.0, still.1, limit, room) {
                Some((sw, sh)) if i64::from(sw) * i64::from(sh) <= i64::from(pick.width) * i64::from(pick.height) => {
                    format!("{sw}x{sh} is no larger than the stream")
                }
                Some((sw, sh)) if camera.size_max_fps(sw, sh) > 0 && camera.size_max_fps(sw, sh) < pick.fps_hi => {
                    format!("{sw}x{sh} gives {} fps, the stream {}", camera.size_max_fps(sw, sh), pick.fps_hi)
                }
                Some(size) => return Some(size),
                None => "no size".to_owned(),
            }
        };
        cam_log!("camera {}: no still stream for a {}x{} photograph: {why}", camera.id, still.0, still.1);
        None
    }

    /// The running stream's still stream (None: none: [`Core::request_still`] is ENOTSUP).
    pub fn still_size(&self) -> Option<(u32, u32)> {
        self.still.filter(|_| self.running()).map(|(w, h)| (w as u32, h as u32))
    }

    /// One picture of the still stream of the running camera of `role` (0 = the running one) at `bias_milli` milli-EV,
    /// with `tag` ([`Backend::request_still`]). EINVAL outside the protocol's range, EAGAIN without a running stream of
    /// that role, ENODEV for a value that is not a role, ENOTSUP without a still stream.
    pub fn request_still(&mut self, role: u32, bias_milli: i32, tag: u32) -> Result<(), i32> {
        if !(OC_EXPOSURE_BIAS_MIN..=OC_EXPOSURE_BIAS_MAX).contains(&bias_milli)
            || !(1..=OC_STILL_TAG_MAX).contains(&tag)
        {
            return Err(libc::EINVAL);
        }
        let wanted = match role {
            0 => None,
            _ => Some(Role::from_wire(role).ok_or(libc::ENODEV)?),
        };
        match self.camera.filter(|&i| self.running && wanted.is_none_or(|r| self.cameras[i].role == r)) {
            Some(_) if self.still.is_none() => Err(libc::ENOTSUP),
            Some(i) => {
                let camera = self.cameras[i].clone();
                self.backend.request_still(&camera, bias_milli, tag)
            }
            None => Err(libc::EAGAIN),
        }
    }

    /// Closes the camera (`cam_core_stop`); harmless when none runs.
    pub fn stop(&mut self) {
        self.still = None;
        self.session = None;
        self.parked = None;
        self.delivered = (0, 0);
        if !self.running {
            return;
        }
        self.backend.stop(); // returns when no frame callback runs any more
        self.stream.lock().running = false;
        self.running = false;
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

    fn default_torch_camera(&self) -> Option<usize> {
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

    /// Sets the zoom ratio x1000 of `role` (0 = the running, else the last camera, else the wide one); 0 forgets it
    /// (the camera's own). It is kept per role: a running stream of that role follows at once, without a restart (on
    /// a logical camera the HAL picks the lens itself), and the next start of that role begins there. EINVAL outside
    /// [`ONEIOS_CAMERA_ZOOM_MIN`]..=[`ONEIOS_CAMERA_ZOOM_MAX`], ENODEV for a value that is not a role.
    pub fn set_zoom(&mut self, role: u32, ratio_milli: u32) -> Result<(), i32> {
        if ratio_milli != 0 && !(ONEIOS_CAMERA_ZOOM_MIN..=ONEIOS_CAMERA_ZOOM_MAX).contains(&ratio_milli) {
            return Err(libc::EINVAL);
        }
        let role = match role {
            0 => self.camera().map_or(Role::Wide, |c| c.role),
            _ => Role::from_wire(role).ok_or(libc::ENODEV)?,
        };
        self.zoom[role as usize] = ratio_milli;
        match self.camera.filter(|&i| self.running && self.cameras[i].role == role) {
            Some(i) => {
                let camera = self.cameras[i].clone();
                self.backend.set_zoom(&camera, ratio_milli)
            }
            None => Ok(()),
        }
    }

    /// Exposes the next `frames` frames of the running camera of `role` (0 = the running one) at `bias_milli` milli-EV
    /// ([`Backend::set_exposure`]). EINVAL outside the protocol's range, EAGAIN without a running stream of that role,
    /// ENODEV for a value that is not a role, the back end's ENOTSUP.
    pub fn set_exposure(&mut self, role: u32, bias_milli: i32, frames: u32) -> Result<(), i32> {
        if !(OC_EXPOSURE_BIAS_MIN..=OC_EXPOSURE_BIAS_MAX).contains(&bias_milli)
            || !(1..=OC_EXPOSURE_FRAMES_MAX).contains(&frames)
        {
            return Err(libc::EINVAL);
        }
        let wanted = match role {
            0 => None,
            _ => Some(Role::from_wire(role).ok_or(libc::ENODEV)?),
        };
        match self.camera.filter(|&i| self.running && wanted.is_none_or(|r| self.cameras[i].role == r)) {
            Some(i) => {
                let camera = self.cameras[i].clone();
                self.backend.set_exposure(&camera, bias_milli, frames)
            }
            None => Err(libc::EAGAIN),
        }
    }

    /// Forgets every role's zoom ratio (a guest reset); a running stream goes back to its camera's own.
    pub fn forget_zoom(&mut self) {
        let had = self.camera.filter(|_| self.running).map(|i| self.zoom[self.cameras[i].role as usize]);
        self.zoom = [0; Role::ALL.len()];
        if let (Some(i), Some(ratio)) = (self.camera, had) {
            if ratio != 0 {
                let camera = self.cameras[i].clone();
                let _ = self.backend.set_zoom(&camera, 0);
            }
        }
    }

    /// The zoom ratio x1000 kept for `role` (0: none).
    pub fn zoom(&self, role: Role) -> u32 {
        self.zoom[role as usize]
    }

    /// A stream runs for the guest (not one whose stop is held back: [`Core::stop_soon`]).
    pub fn running(&self) -> bool {
        self.running && self.parked.is_none()
    }

    /// The camera is open: a stream runs, or its stop is held back.
    pub fn open(&self) -> bool {
        self.running
    }

    /// The guest's stop (2026-12-11, zm95). The kernel restarts a stream as a stop and a start at once
    /// (`drivers/camera/oneios_camera_dev.c` `ocd_next`), so zm95's Photo to Video switch still closed and opened the
    /// camera (the HAL's flush errors, `zoom 1.00 at the open`). A session's stop is held back for `hold`
    /// ([`STOP_HOLD`]): the camera stays open, [`Core::running`] says no, a start of the same session keeps it
    /// ([`Core::start_with_still`]), and [`Core::end_park`] closes it at [`Core::park_deadline`]. Without a session, with
    /// `ONEIOS_CAMERA_RESTART=always` or a zero `hold`: [`Core::stop`] at once.
    pub fn stop_soon(&mut self, hold: std::time::Duration) {
        if self.parked.is_some() {
            return;
        }
        if self.running && self.session.is_some() && !restart_always() && !hold.is_zero() {
            self.parked = Some(std::time::Instant::now() + hold);
            self.stream.lock().running = false; // no frame into the ring after the guest's stop
        } else {
            self.stop();
        }
    }

    /// Until when a held-back stop keeps the camera open (None: none held back).
    pub fn park_deadline(&self) -> Option<std::time::Instant> {
        self.parked
    }

    /// A held-back stop carried out (its time is up, or the camera must close); harmless when none is held back.
    pub fn end_park(&mut self) {
        if self.parked.is_some() {
            let id = self.camera.map(|i| self.cameras[i].id.clone()).unwrap_or_default();
            self.stop();
            cam_log!(
                "camera {id}: closed: no start of the same session within {} ms of the stop",
                STOP_HOLD.as_millis()
            );
        }
    }

    /// The running (or last) stream's camera.
    pub fn camera(&self) -> Option<&CamInfo> {
        self.camera.map(|i| &self.cameras[i])
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    /// The size the running stream's frames have: the camera's, or the asked one the host scales to ([`host_scale`]).
    pub fn delivered(&self) -> (i32, i32) {
        if self.delivered == (0, 0) {
            (self.width, self.height)
        } else {
            self.delivered
        }
    }

    /// [`host_scale`] for this core's next starts (tests; camctl).
    pub fn set_host_scale(&mut self, on: bool) {
        self.scale = on;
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
        if self.torch_level > 0 {
            let _ = self.set_torch(0, 0);
        }
        self.stop();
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
    /// the next start's still stream, and the stills asked of the running one (bias, tag): each comes with the next
    /// frame, a test picture of the still's size
    still: Option<(i32, i32)>,
    stills: Arc<Mutex<Vec<(i32, u32)>>>,
    torch_level: u32,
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
        let sizes = vec![(4000, 3000), (1920, 1080), (1440, 1080), (1280, 720), (640, 480), (320, 240)];
        Ok(LENSES
            .iter()
            .take(max)
            .map(|&(id, facing, focal_mm, physical_w, physical_h, orientation)| {
                let mut c = CamInfo {
                    facing,
                    orientation,
                    flash_available: facing == OC_FACING_BACK,
                    flash_max_level: if facing == OC_FACING_BACK { 5 } else { 0 },
                    flash_default_level: if facing == OC_FACING_BACK { 3 } else { 0 },
                    focal_mm,
                    physical_w,
                    physical_h,
                    pixel_w: 4000,
                    pixel_h: 3000,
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
        self.run.store(true, Ordering::Release);
        let run = Arc::clone(&self.run);
        let (still, stills) = (self.still, Arc::clone(&self.stills));
        stills.lock().unwrap_or_else(PoisonError::into_inner).clear();
        let thread = std::thread::Builder::new().name("camera-test".into()).spawn(move || {
            let luma = width * height;
            let mut planes = vec![0u8; luma * 3 / 2];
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
                let asked = std::mem::take(&mut *stills.lock().unwrap_or_else(PoisonError::into_inner));
                if let (Some((sw, sh)), false) = (still, asked.is_empty()) {
                    let (sw, sh) = (sw as usize, sh as usize);
                    let mut big = vec![0u8; sw * sh * 3 / 2];
                    let (y, chroma) = big.split_at_mut(sw * sh);
                    let (cb, cr) = chroma.split_at_mut(sw * sh / 4);
                    test_picture(y, cb, cr, sw, sh, n);
                    let (y, chroma) = big.split_at(sw * sh);
                    let (cb, cr) = chroma.split_at(sw * sh / 4);
                    let picture = Yuv { y, cb, cr, y_stride: sw, c_stride: sw / 2, c_step: 1, width: sw, height: sh };
                    for (bias_milli, tag) in asked {
                        sink.still(&picture, next, Exposure { bias_milli, ..Default::default() }, tag);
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
    }

    fn set_torch(&mut self, _camera: &CamInfo, level_milli: u32) -> Result<(), i32> {
        self.torch_level = level_milli.min(1000);
        Ok(())
    }

    fn set_still(&mut self, size: Option<(i32, i32)>) -> bool {
        self.still = size;
        true
    }

    fn still_size(&self) -> Option<(i32, i32)> {
        self.still
    }

    fn request_still(&mut self, _camera: &CamInfo, bias_milli: i32, tag: u32) -> Result<(), i32> {
        if self.still.is_none() || !self.run.load(Ordering::Acquire) {
            return Err(libc::ENOTSUP);
        }
        self.stills.lock().unwrap_or_else(PoisonError::into_inner).push((bias_milli, tag));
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
    use crate::proto::OC_FRAME_BYTES_MAX;
    use crate::ring::RingReader;
    use std::sync::atomic::AtomicU64;

    fn nap(ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    /// The test back end, with every set_zoom call written down: (camera id, ratio, whether a stream ran).
    struct Zooms {
        inner: TestBackend,
        running: bool,
        calls: Arc<Mutex<Vec<(String, u32, bool)>>>,
    }

    impl Backend for Zooms {
        fn name(&self) -> &'static str {
            "zooms"
        }
        fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
            self.inner.list(max)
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
            self.running = true;
            self.inner.start(camera, width, height, fps_lo, fps_hi, sink)
        }
        fn stop(&mut self) {
            self.running = false;
            self.inner.stop();
        }
        fn set_zoom(&mut self, camera: &CamInfo, ratio_milli: u32) -> Result<(), i32> {
            self.calls.lock().unwrap().push((camera.id.clone(), ratio_milli, self.running));
            Ok(())
        }
        fn set_still(&mut self, size: Option<(i32, i32)>) -> bool {
            self.inner.set_still(size)
        }
        fn still_size(&self) -> Option<(i32, i32)> {
            self.inner.still_size()
        }
    }

    #[test]
    fn exposure_to_the_running_camera() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend = Zooms { inner: TestBackend::default(), running: false, calls: Arc::clone(&calls) };
        let mut core = Core::with_backend(Box::new(backend), None, None).unwrap();
        assert_eq!(core.list(), Ok(5));
        // Nothing runs: EAGAIN; out of range: EINVAL; not a role: ENODEV.
        assert_eq!(core.set_exposure(0, -2000, 1), Err(libc::EAGAIN));
        assert!(core.start(core.find("wide").unwrap(), 640, 480, 30).is_ok());
        assert_eq!(core.set_exposure(0, -4001, 1), Err(libc::EINVAL));
        assert_eq!(core.set_exposure(0, -2000, 0), Err(libc::EINVAL));
        assert_eq!(core.set_exposure(0, -2000, 9), Err(libc::EINVAL));
        assert_eq!(core.set_exposure(7, -2000, 1), Err(libc::ENODEV));
        // Another role than the running one: EAGAIN; the running one (or 0): the back end's answer (the test
        // back end's: ENOTSUP, the default).
        assert_eq!(core.set_exposure(Role::Tele3 as u32, -2000, 1), Err(libc::EAGAIN));
        assert_eq!(core.set_exposure(0, -2000, 1), Err(libc::ENOTSUP));
        assert_eq!(core.set_exposure(Role::Wide as u32, -2000, 1), Err(libc::ENOTSUP));
        core.stop();
        // The header words of a frame's exposure.
        let e = Exposure { time_ns: 2_083_333, iso: 125, bias_milli: -2000, meta: None };
        assert_eq!(e.words(), [2083, crate::proto::exposure_pack(125, -2000)]);
        assert_eq!(Exposure::default().words(), [0, 0]);
    }

    #[test]
    fn zoom_kept_per_role() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend = Zooms { inner: TestBackend::default(), running: false, calls: Arc::clone(&calls) };
        let mut core = Core::with_backend(Box::new(backend), None, None).unwrap();
        assert_eq!(core.list(), Ok(5));
        let take = || std::mem::take(&mut *calls.lock().unwrap());
        // Out of range, not a role.
        assert_eq!(core.set_zoom(Role::Wide as u32, 99), Err(libc::EINVAL));
        assert_eq!(core.set_zoom(Role::Wide as u32, 100_001), Err(libc::EINVAL));
        assert_eq!(core.set_zoom(7, 1000), Err(libc::ENODEV));
        // Nothing runs: kept for the role (role 0 = the wide one before any start), no back end call.
        assert_eq!(core.set_zoom(0, 3000), Ok(()));
        assert_eq!(core.set_zoom(Role::Front as u32, 2000), Ok(()));
        assert!(core.zoom(Role::Wide) == 3000 && core.zoom(Role::Front) == 2000 && core.zoom(Role::Tele5) == 0);
        assert_eq!(take(), []);
        // A start of the wide camera begins at its ratio (given before the open).
        assert!(core.start(core.find("wide").unwrap(), 640, 480, 30).is_ok());
        assert_eq!(take(), [("0".to_owned(), 3000, false)]);
        // While it runs: its role (or role 0) at once; another role only kept.
        assert_eq!(core.set_zoom(0, 600), Ok(()));
        assert_eq!(core.set_zoom(Role::Wide as u32, 5000), Ok(()));
        assert_eq!(core.set_zoom(Role::Tele3 as u32, 1500), Ok(()));
        assert_eq!(take(), [("0".to_owned(), 600, true), ("0".to_owned(), 5000, true)]);
        // A restart (a size change) keeps the ratio; another camera has its own; a role never zoomed gets 0 (its own).
        assert!(core.start(core.find("wide").unwrap(), 1280, 720, 30).is_ok());
        assert!(core.start(core.find("front").unwrap(), 640, 480, 30).is_ok());
        assert!(core.start(core.find("tele5").unwrap(), 640, 480, 30).is_ok());
        assert_eq!(take(), [("0".to_owned(), 5000, false), ("1".to_owned(), 2000, false), ("4".to_owned(), 0, false)]);
        // Role 0 after a stop: the last camera's role.
        core.stop();
        assert_eq!(core.set_zoom(0, 1200), Ok(()));
        assert_eq!(core.zoom(Role::Tele5), 1200);
        assert_eq!(take(), []);
        // A guest reset forgets every ratio; a running zoomed stream goes back to its camera's own.
        assert!(core.start(core.find("wide").unwrap(), 640, 480, 30).is_ok());
        core.forget_zoom();
        assert!(Role::ALL.iter().all(|&r| core.zoom(r) == 0));
        assert_eq!(take(), [("0".to_owned(), 5000, false), ("0".to_owned(), 0, true)]);
        core.forget_zoom(); // nothing kept: no call
        assert_eq!(take(), []);
        core.stop();
    }

    #[test]
    fn core_limits_and_rooms() {
        let max = (OC_MAX_WIDTH, OC_MAX_HEIGHT);
        let mut core = Core::with_limit(Box::new(TestBackend::default()), max, None, None).unwrap();
        assert_eq!(core.limit(), max);
        assert_eq!(core.list(), Ok(5));
        assert_eq!(core.cameras()[0].to_wire_within(core.limit()).max_width, 4000);
        let wide = core.find("wide").unwrap();
        // 12 MP 4:3 within the transport
        assert!(core.start_in(wide, 4000, 3000, 30, 0).is_ok());
        assert!(core.width() == 4000 && core.height() == 3000);
        // an older guest's room: 1920x1080's bytes at most, the shape kept
        assert!(core.start_in(wide, 4000, 3000, 30, crate::proto::OC_FRAME_BYTES_LEGACY).is_ok());
        assert!(core.width() == 1440 && core.height() == 1080);
        // a rate above the test camera's: no high-speed back end, the ordinary top
        assert!(core.start_in(wide, 1920, 1080, 120, 0).is_ok());
        assert!(core.width() == 1920 && core.fps() == 60);
        core.stop();
        // the 1080p default keeps the old limit
        let core = Core::with_limit(Box::new(TestBackend::default()), (1920, 1080), None, None).unwrap();
        assert_eq!(core.limit(), (1920, 1080));
    }

    #[test]
    fn scaled_on_the_host() {
        // 2026-12-11 (C2): the hub's 2304x1650 pool asked of a camera that gives 1920x1440 and the like
        let max = (OC_MAX_WIDTH, OC_MAX_HEIGHT);
        assert_eq!(scale_target((2304, 1650), (1920, 1440), false, max, 0), None); // over an older guest's room
        assert_eq!(scale_target((2304, 1650), (1920, 1440), false, max, 18_874_432), Some((2304, 1650)));
        assert_eq!(scale_target((1920, 1440), (1920, 1440), false, max, 0), None); // the camera's own size
        assert_eq!(scale_target((2304, 1651), (1920, 1440), false, max, 18_874_432), None); // odd
        assert_eq!(scale_target((2304, 1650), (1920, 1080), true, max, 18_874_432), None); // high speed
        assert_eq!(scale_target((4352, 3264), (4000, 3000), false, max, u32::MAX), None); // over the limit

        let mut core = Core::with_limit(Box::new(TestBackend::default()), max, None, None).unwrap();
        assert_eq!(core.list(), Ok(5));
        let wide = core.find("wide").unwrap();
        let reader = RingReader::attach(core.ring_fd().unwrap()).unwrap();
        let mut picture = vec![0u8; OC_FRAME_BYTES_MAX as usize];
        let mut frame_of = |core: &Core| {
            let (mut f, mut last) = (OcFrame::default(), 0);
            let first = core.stats().sequence;
            for _ in 0..3000 {
                if reader.read(&mut last, &mut f, &mut picture).is_ok() && f.sequence > first {
                    return f;
                }
                nap(1);
            }
            panic!("no frame");
        };
        // off (the default): the camera's nearest size as it is
        core.set_host_scale(false);
        assert!(core.start_in(wide, 2300, 1650, 30, 18_874_432).is_ok());
        let (w, h) = (core.width(), core.height());
        assert!((w, h) != (2300, 1650) && core.delivered() == (w, h));
        assert_eq!((frame_of(&core).width as i32, frame_of(&core).height as i32), (w, h));
        // on: the asked size, in the start's reply and in every frame (the session kept: the same pick)
        core.set_host_scale(true);
        assert!(core.start_in(wide, 2300, 1650, 30, 18_874_432).is_ok());
        assert_eq!((core.width(), core.height(), core.delivered()), (w, h, (2300, 1650)));
        let f = frame_of(&core);
        assert_eq!((f.width, f.height, f.stride, f.bytes), (2300, 1650, 2300, 2300 * 1650 * 3 / 2));
        core.stop();
        assert_eq!(core.delivered(), (core.width(), core.height()));
    }

    #[test]
    fn the_same_session_kept() {
        // 2026-12-11, zm90-zm94: iOS's Photo to Video switch asked another preview size that picks the same picture,
        // rate and still stream: the stream goes on (no set_zoom before an open: no open), another pick opens again.
        let calls = Arc::new(Mutex::new(Vec::new()));
        let backend = Zooms { inner: TestBackend::default(), running: false, calls: Arc::clone(&calls) };
        let max = (OC_MAX_WIDTH, OC_MAX_HEIGHT);
        let mut core = Core::with_limit(Box::new(backend), max, None, None).unwrap();
        assert_eq!(core.list(), Ok(5));
        let take = || std::mem::take(&mut *calls.lock().unwrap());
        let (wide, front) = (core.find("wide").unwrap(), core.find("front").unwrap());
        assert!(core.start_with_still(wide, 1920, 1080, 30, 0, (4000, 3000)).is_ok());
        assert_eq!(take().len(), 1); // the open (its zoom before it)
        assert!(core.width() == 1920 && core.height() == 1080 && core.still_size() == Some((4000, 3000)));
        // 2152x1540 after 2304x1650 on the phone: here another ask nearest the same 1920x1080 at 30 with the same still
        assert!(core.start_with_still(wide, 1900, 1070, 30, 0, (4000, 3000)).is_ok());
        assert_eq!(take(), []);
        assert!(core.running() && core.width() == 1920 && core.still_size() == Some((4000, 3000)));
        // another picture, another still stream (none), another camera, a start after a stop: closed and opened again
        assert!(core.start_with_still(wide, 640, 480, 30, 0, (4000, 3000)).is_ok());
        assert_eq!(take().len(), 1);
        assert!(core.start_with_still(wide, 640, 480, 30, 0, (0, 0)).is_ok());
        assert_eq!(take().len(), 1);
        assert!(core.start_with_still(front, 640, 480, 30, 0, (0, 0)).is_ok());
        assert_eq!(take().len(), 1);
        core.stop();
        assert!(core.start_with_still(front, 640, 480, 30, 0, (0, 0)).is_ok());
        assert_eq!(take().len(), 1);
        core.stop();
        // zm95: the kernel's restart is a stop and a start: the stop held back, the start of the same session keeps it
        assert!(core.start_with_still(wide, 1920, 1080, 30, 0, (4000, 3000)).is_ok());
        assert_eq!(take().len(), 1);
        core.stop_soon(STOP_HOLD);
        assert!(core.open() && !core.running() && core.still_size().is_none() && core.park_deadline().is_some());
        assert!(core.start_with_still(wide, 1900, 1070, 30, 0, (4000, 3000)).is_ok());
        assert_eq!(take(), []);
        assert!(core.running() && core.park_deadline().is_none() && core.still_size() == Some((4000, 3000)));
        // a held-back stop followed by another session: closed and opened
        core.stop_soon(STOP_HOLD);
        assert!(core.start_with_still(wide, 640, 480, 30, 0, (4000, 3000)).is_ok());
        assert_eq!(take().len(), 1);
        assert!(core.running() && core.park_deadline().is_none());
        // a held-back stop whose time is up: closed; end_park after that changes nothing
        core.stop_soon(STOP_HOLD);
        core.end_park();
        assert!(!core.open() && !core.running() && core.park_deadline().is_none());
        core.end_park();
        // a zero hold, or no stream: a plain stop
        assert!(core.start_with_still(wide, 640, 480, 30, 0, (0, 0)).is_ok());
        assert_eq!(take().len(), 1);
        core.stop_soon(std::time::Duration::ZERO);
        assert!(!core.open() && core.park_deadline().is_none());
        core.stop_soon(STOP_HOLD);
        assert!(!core.open() && core.park_deadline().is_none());
    }

    #[test]
    fn a_still_beside_the_stream() {
        // 2026-12-10: the photograph from a second stream, the stream going on at its own size.
        let max = (OC_MAX_WIDTH, OC_MAX_HEIGHT);
        let mut core = Core::with_limit(Box::new(TestBackend::default()), max, None, None).unwrap();
        assert_eq!(core.list(), Ok(5));
        let wide = core.find("wide").unwrap();
        let reader = RingReader::attach(core.ring_fd().unwrap()).unwrap();
        assert_eq!(reader.still_slots(), CAM_RING_STILL_SLOTS);
        // no still asked: none, and a still is ENOTSUP
        assert!(core.start_in(wide, 640, 480, 30, 0).is_ok());
        assert!(core.still_size().is_none());
        assert_eq!(core.request_still(0, 0, 1), Err(libc::ENOTSUP));
        // a 12 MP photograph beside a 640x480 stream
        assert!(core.start_with_still(wide, 640, 480, 30, 0, (4000, 3000)).is_ok());
        assert!(core.width() == 640 && core.still_size() == Some((4000, 3000)));
        assert_eq!(core.request_still(0, -2000, 0), Err(libc::EINVAL));
        assert_eq!(core.request_still(0, -5000, 1), Err(libc::EINVAL));
        assert_eq!(core.request_still(Role::Tele3 as u32, -2000, 1), Err(libc::EAGAIN));
        let mut last = reader.newest();
        let mut last_still = 0;
        assert!(!reader.has_new_still(last_still));
        assert_eq!(core.request_still(0, -2000, 7), Ok(()));
        let mut picture = vec![0u8; OC_FRAME_BYTES_MAX as usize];
        let mut f = OcFrame::default();
        let mut still = None;
        for _ in 0..3000 {
            if reader.read_still(&mut last_still, &mut f, &mut picture).is_ok() {
                still = Some(f);
                break;
            }
            nap(1);
        }
        let s = still.expect("no still came");
        assert!(s.width == 4000 && s.height == 3000 && crate::proto::frame_still_tag(s.format) == 7);
        assert_eq!(crate::proto::exposure_unpack(s.reserved[1]).1, -2000);
        assert!(is_test_picture(&OcFrame { format: OC_FMT_NV12, ..s }, &picture));
        // the stream's frames go on at their size, apart from the still
        for _ in 0..3000 {
            if reader.read(&mut last, &mut f, &mut picture).is_ok() {
                break;
            }
            nap(1);
        }
        assert!(f.width == 640 && f.format == OC_FMT_NV12);
        // a 640x480 photograph is no larger than the stream: none
        assert!(core.start_with_still(wide, 1920, 1080, 30, 0, (640, 480)).is_ok());
        assert!(core.still_size().is_none());
        core.stop();
        assert!(core.still_size().is_none());
        // frames of at most 1920x1080 (the S24 Ultra's default): no still stream
        let mut small = Core::with_limit(Box::new(TestBackend::default()), (1920, 1080), None, None).unwrap();
        assert_eq!(small.list(), Ok(5));
        assert!(small.start_with_still(wide, 640, 480, 30, 0, (4000, 3000)).is_ok());
        assert!(small.still_size().is_none());
        assert!(!still_enabled((1920, 1080)) && still_enabled(max));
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
        type Attempt = (String, i32, i32, i32, i32);
        struct Refusing {
            attempts: Arc<Mutex<Vec<Attempt>>>,
            first: i32,
            second: Result<(), i32>,
        }
        impl Backend for Refusing {
            fn name(&self) -> &'static str {
                "refusing"
            }
            fn list(&mut self, max: usize) -> Result<Vec<CamInfo>, i32> {
                TestBackend::default().list(max)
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
                attempts.push((c.id.clone(), w, h, lo, hi));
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
            let backend = Refusing { attempts: Arc::clone(&attempts), first, second };
            let mut core = Core::with_backend(Box::new(backend), None, None).unwrap();
            core.list().unwrap();
            assert_eq!(core.start(core.find("front").unwrap(), 1920, 1080, 30), expected);
            let original = ("1".into(), 1920, 1080, 30, 30);
            let fallback = ("1".into(), 1280, 720, 30, 30);
            assert_eq!(
                *attempts.lock().unwrap(),
                if second_attempt { vec![original, fallback] } else { vec![original] }
            );
            assert_eq!(core.running(), expected.is_ok());
            assert_eq!((core.width(), core.height()), if expected.is_ok() { (1280, 720) } else { (0, 0) });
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
        assert_eq!(core.find("3"), Some(3));
        assert!(core.find("9").is_none() && core.find("id:x").is_none() && core.find("").is_none());
        let reader = RingReader::attach(core.ring_fd().unwrap()).unwrap();
        assert!(core.start(core.find("wide").unwrap(), 1280, 720, 60).is_ok());
        assert!(core.width() == 1280 && core.height() == 720 && core.fps() == 60);
        let mut picture = vec![0u8; OC_FRAME_BYTES_MAX as usize];
        let (mut f, mut before) = (OcFrame::default(), OcFrame::default());
        let mut last = 0;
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
        // Another camera, a size it does not have: the smallest of its shape that is not smaller; the numbering goes on. What the ring holds from
        // before the start is passed over, as xnuhost's end does.
        last = reader.newest();
        assert!(core.start(core.find("front").unwrap(), 1000, 750, 30).is_ok());
        assert!(core.width() == 1440 && core.height() == 1080 && core.fps() == 30);
        for _ in 0..3000 {
            if reader.read(&mut last, &mut f, &mut picture).is_ok() {
                break;
            }
            nap(1);
        }
        assert!(f.sequence > stopped && f.width == 1440 && f.height == 1080);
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
}
