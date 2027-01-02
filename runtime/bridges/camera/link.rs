// SPDX-License-Identifier: MIT
//! xnuhost's end of the camera helper (bin/oneios-camera, [`crate::helper`]): starts it, takes the frame ring's
//! descriptor and the camera list from it, and reads frames out of the ring (C: link.c, `br_camera_*` of
//! include/bridges/camera.h). Static and libc only, like the rest of the bridges.
use crate::msg::{self, Kind, Msg};
use crate::pod::Pod;
use crate::proto::{OcCamera, OcFrame, OC_MAX_CAMERAS};
use crate::ring::{ReadError, RingReader, CAM_RING_VERSION};
use crate::spawn::{reap_graceful, spawn_camera_with_fd3};
use crate::util::strerror;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use xh_core::{loge, logi};

/// What the bridge says, on its own thread (`BR_CAMERA_FRAME`, `BR_CAMERA_STATE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A frame is ready.
    Frame,
    /// A still frame is ready in the ring's still lane, carrying its request `tag`.
    StillFrame(u32),
    /// The stream's state changed: 0 = running or stopped as asked, else the errno it ended with (EPIPE: the helper
    /// is gone).
    State(i32),
}

pub type Listener = Arc<dyn Fn(Event) + Send + Sync>;

struct State {
    /// once the helper's hello came
    ring: Option<RingReader>,
    listed: bool,
    running: bool,
    gone: bool,
    width: u32,
    height: u32,
    fps: u32,
    still_width: u32,
    still_height: u32,
    cameras: Vec<OcCamera>,
    fixed_video_map: Option<u64>,
    logical_video_modes: u16,
    logical_photo: Option<msg::PhotoGeometry>,
    highres_photo: u32,
    logical_highres_photo: bool,
    photo_requested: Option<msg::PhotoGeometry>,
    photo_running: bool,
    logical_video_v2_modes: u16,
    private_video_modes: u16,
    fixed_video: bool,
    fixed_overruns: u64,
    torch_steps: u32,
    torch_seq: u64,
    torch_reply: Option<i32>,
    torch_pending: bool,
    // Invalidate even an in-flight level when capture takes over the LED.
    torch_strength: Option<u32>,
    /// the newest frame read
    last: u64,
    /// the newest still frame read
    last_still: u64,
    listener: Option<Listener>,
}

struct Shared {
    socket: OwnedFd,
    state: Mutex<State>,
    /// listed or gone became true ([`Camera::list`] waits on it)
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn event(&self, event: Event) {
        let listener = self.lock().listener.clone();
        if let Some(f) = listener {
            f(event);
        }
    }

    fn send(&self, message: &Msg) -> Result<(), i32> {
        // Never block a vCPU on a helper that is behind.
        // SAFETY: send(2) of a live buffer on our socket.
        let sent = unsafe {
            libc::send(
                self.socket.as_raw_fd(),
                message.as_bytes().as_ptr().cast(),
                message.as_bytes().len(),
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        };
        if sent < 0 {
            Err(xh_core::sys::errno())
        } else {
            Ok(())
        }
    }

    /// Serialize invalidation with the actual socket write. The flashlight worker can
    /// otherwise cache a new step between clearing the previous step and sending Start.
    fn send_capture_change(&self, message: &Msg) -> Result<(), i32> {
        let mut state = self.lock();
        self.send(message)?;
        if matches!(Kind::from_wire(message.kind), Some(Kind::Start | Kind::StartLogicalPhoto | Kind::Stop)) {
            state.photo_requested = (message.kind == Kind::StartLogicalPhoto as u32)
                .then(|| msg::unpack_dims(message.status).map(|still| ((message.b, message.c), still)))
                .flatten();
            state.photo_running = false;
        }
        state.torch_strength = None;
        Ok(())
    }

    /// The receive loop: the ring, the list, the states and frame notes, until the helper ends or the socket is shut.
    fn receive(&self) {
        let mut packet = [0u8; std::mem::size_of::<Msg>() + OC_MAX_CAMERAS as usize * std::mem::size_of::<OcCamera>()];
        loop {
            let (got, passed) = match msg::recv(self.socket.as_fd(), &mut packet) {
                Ok((0, _)) | Err(_) => break, // the helper ended, or close() shut the socket
                Ok(r) => r,
            };
            if got < std::mem::size_of::<Msg>() {
                continue; // `passed` is closed with it
            }
            let message = Msg::read_from(&packet[..got]);
            match Kind::from_wire(message.kind) {
                Some(Kind::Hello) => {
                    let ring = match passed {
                        Some(fd) if message.a == CAM_RING_VERSION => {
                            RingReader::attach(fd).map_err(|e| crate::core::errno_of(&e))
                        }
                        _ => Err(libc::EPROTO),
                    };
                    match ring {
                        Ok(ring) => self.lock().ring = Some(ring),
                        Err(e) => loge!("camera: the helper's frame ring is not usable: {}", strerror(e)),
                    }
                }
                Some(Kind::LogicalVideo) => {
                    let mut state = self.lock();
                    if !state.listed && got == std::mem::size_of::<Msg>() && passed.is_none() {
                        if let Some(pair) = msg::logical_photo_offer(&message) {
                            state.logical_photo = Some(pair);
                        }
                        if let Some(mask) = msg::highres_photo_offer(&message) {
                            state.highres_photo |= mask;
                        }
                        state.logical_highres_photo |= msg::logical_highres_photo_offer(&message);
                        let modes = msg::logical_video_mode_map(&message);
                        state.logical_video_modes |= modes;
                        state.private_video_modes |= msg::private_video_mode_map(&message);
                        if message.status == msg::LOGICAL_VIDEO_CAP_V2 {
                            state.logical_video_v2_modes |= modes;
                        }
                    }
                }
                Some(Kind::Cameras) => {
                    let have = (got - std::mem::size_of::<Msg>()) / std::mem::size_of::<OcCamera>();
                    let count = (message.a as usize).min(have);
                    let list = &packet[std::mem::size_of::<Msg>()..];
                    let mut state = self.lock();
                    state.cameras = (0..count).map(|i| OcCamera::read_from(&list[i * 32..i * 32 + 32])).collect();
                    state.fixed_video_map = (message.c == crate::proto::FIXED_VIDEO_MAP_V1).then_some(message.seq);
                    let rear_roles = state.cameras.iter().fold(0u8, |mask, camera| {
                        mask | (1u8.checked_shl(camera.role).unwrap_or(0) & msg::LOGICAL_VIDEO_REAR_ROLES)
                    });
                    if rear_roles != msg::LOGICAL_VIDEO_REAR_ROLES {
                        state.logical_photo = None;
                        state.highres_photo = 0;
                        state.logical_highres_photo = false;
                    }
                    let offered_private_modes = state.private_video_modes;
                    if state.fixed_video_map.is_none() || rear_roles != msg::LOGICAL_VIDEO_REAR_ROLES {
                        state.logical_video_modes = 0;
                        state.logical_video_v2_modes = 0;
                        state.private_video_modes = 0;
                    }
                    state.listed = true;
                    state.torch_steps = message.b;
                    let admitted_private_modes = state.private_video_modes;
                    self.changed.notify_all();
                    drop(state);
                    if offered_private_modes != 0 {
                        logi!("camera: LPV1 static offered={offered_private_modes:#05x} admitted={admitted_private_modes:#05x} (not measured capture)");
                    }
                    logi!("camera: the helper has {count} cameras");
                }
                Some(Kind::State) => {
                    let is_running = message.status == 0 && message.a != 0;
                    let still = is_running.then(|| msg::unpack_dims(message.seq as u32)).flatten();
                    {
                        let mut st = self.lock();
                        st.running = is_running;
                        st.photo_running = is_running
                            && st.photo_requested.is_some()
                            && message.a == msg::LOGICAL_PHOTO_CAP_V1
                            && message.d == 30
                            && still.is_some_and(|s| st.photo_requested == Some(((message.b, message.c), s)));
                        if st.photo_running {
                            // No grouped still is requested before the started session is acknowledged.
                            // Discard any old physical still published while this start was queued.
                            if let Some(head) = st.ring.as_ref().map(RingReader::newest_still) {
                                st.last_still = head;
                            }
                        }
                        if is_running {
                            if st.photo_running || (st.fixed_video && st.fixed_video_map.is_some()) {
                                if let Some(head) = st.ring.as_ref().map(RingReader::newest) {
                                    // Reconstruct low 32 bits relative to the latest publication, including wrap.
                                    let age = (head as u32).wrapping_sub((message.seq >> 32) as u32);
                                    if let Some(floor) = head.checked_sub(u64::from(age)) {
                                        st.last = st.last.max(floor);
                                    }
                                }
                            }
                            (st.width, st.height, st.fps) = (message.b, message.c, message.d);
                            (st.still_width, st.still_height) = still.unwrap_or((0, 0));
                        } else {
                            (st.width, st.height, st.fps, st.still_width, st.still_height) = (0, 0, 0, 0, 0);
                        }
                    }
                    if message.status != 0 {
                        loge!("camera: the helper's stream ended: {}", strerror(message.status as i32));
                    } else if message.a != 0 {
                        if let Some((sw, sh)) = still {
                            logi!("camera: on: {}x{} at {} fps (still {}x{})", message.b, message.c, message.d, sw, sh);
                        } else {
                            logi!("camera: on: {}x{} at {} fps", message.b, message.c, message.d);
                        }
                    }
                    self.event(Event::State(message.status as i32));
                }
                Some(Kind::Torch) => {
                    let mut state = self.lock();
                    if state.torch_pending && message.seq == state.torch_seq {
                        state.torch_reply = Some(message.status as i32);
                        self.changed.notify_all();
                    }
                }
                Some(Kind::Frame) => self.event(Event::Frame),
                Some(Kind::StillFrame) => self.event(Event::StillFrame(message.a)),
                _ => {}
            }
        }
        let mut state = self.lock();
        state.running = false;
        state.gone = true;
        state.logical_video_modes = 0;
        state.logical_video_v2_modes = 0;
        state.private_video_modes = 0;
        state.listed = true;
        self.changed.notify_all();
        drop(state);
        self.event(Event::State(libc::EPIPE));
    }
}

/// The camera bridge as xnuhost uses it (`br_camera`): the helper process and its frame ring.
pub struct Camera {
    shared: Arc<Shared>,
    pid: libc::pid_t,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Camera {
    /// Starts the helper at `path` with `backend` (None = auto; `br_camera_helper`). Returns at once: the helper's
    /// camera list arrives later. None (with a log line) when it cannot be started.
    pub fn helper(path: &str, backend: Option<&str>) -> Option<Camera> {
        Self::helper_with_private_video(path, backend, false)
    }
    /// A per-session option for the iKernel camera server only; never the default.
    pub fn helper_with_private_video(path: &str, backend: Option<&str>, private_video: bool) -> Option<Camera> {
        let (ours, theirs) = match xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC) {
            Ok(pair) => pair,
            Err(e) => {
                loge!("camera: off: socketpair: {}", xh_core::sys::error_text(&e));
                return None;
            }
        };
        // The helper's end is its descriptor 3.
        let args: Vec<&str> = std::iter::once("3").chain(backend).collect();
        let spawned = spawn_camera_with_fd3(path, &args, theirs.as_fd(), private_video);
        drop(theirs);
        let pid = match spawned {
            Ok(pid) => pid,
            Err(e) => {
                loge!("camera: off: {path}: {}", strerror(e));
                return None;
            }
        };
        let Some(camera) = Camera::from_socket(ours, pid) else {
            reap_graceful(pid, Duration::from_millis(200), Duration::from_millis(200));
            return None;
        };
        logi!("camera: helper {path} (pid {pid})");
        Some(camera)
    }

    /// Attaches a camera link to an already-connected `SOCK_SEQPACKET` descriptor (`pid == 0` when in-process /
    /// caller-owned). Used by [`Camera::helper`] and host tests.
    pub fn from_socket(ours: OwnedFd, pid: libc::pid_t) -> Option<Camera> {
        let state = State {
            ring: None,
            listed: false,
            running: false,
            gone: false,
            width: 0,
            height: 0,
            fps: 0,
            still_width: 0,
            still_height: 0,
            cameras: Vec::new(),
            fixed_video_map: None,
            logical_video_modes: 0,
            logical_photo: None,
            highres_photo: 0,
            logical_highres_photo: false,
            photo_requested: None,
            photo_running: false,
            logical_video_v2_modes: 0,
            private_video_modes: 0,
            fixed_video: false,
            fixed_overruns: 0,
            torch_steps: 0,
            torch_seq: 0,
            torch_reply: None,
            torch_pending: false,
            torch_strength: None,
            last: 0,
            last_still: 0,
            listener: None,
        };
        let shared = Arc::new(Shared { socket: ours, state: Mutex::new(state), changed: Condvar::new() });
        let receiver = Arc::clone(&shared);
        let thread = std::thread::Builder::new().name("camera-link".into()).spawn(move || receiver.receive());
        let Ok(thread) = thread else {
            loge!("camera: off: no thread for the helper");
            return None;
        };
        Some(Camera { shared, pid, thread: Mutex::new(Some(thread)) })
    }

    /// The helper's process id.
    pub fn pid(&self) -> libc::pid_t {
        self.pid
    }

    /// True while the helper last reported an active capture stream (`Kind::State` with `status == 0` and `a != 0`).
    pub fn is_running(&self) -> bool {
        self.shared.lock().running
    }

    /// Negotiated `(width, height, fps)` of the active capture stream, or `(0, 0, 0)` when idle.
    pub fn active_mode(&self) -> (u32, u32, u32) {
        let st = self.shared.lock();
        (st.width, st.height, st.fps)
    }

    /// Negotiated `(width, height)` of the active stream's dedicated still output, or `None` when preview-only.
    pub fn still_mode(&self) -> Option<(u32, u32)> {
        let st = self.shared.lock();
        (st.running && st.still_width > 0 && st.still_height > 0).then_some((st.still_width, st.still_height))
    }

    /// Capacity in bytes of each still-lane slot in the attached ring (or `OC_FRAME_BYTES_MAX` before attach).
    pub fn still_slot_bytes(&self) -> u32 {
        self.shared.lock().ring.as_ref().map_or(crate::proto::OC_FRAME_BYTES_MAX, RingReader::still_slot_bytes)
    }

    /// True once the helper's control socket has ended (`EPIPE` / closed).
    pub fn is_gone(&self) -> bool {
        self.shared.lock().gone
    }

    /// Who hears of frames and state changes (`br_camera_listen`); None: nobody.
    pub fn listen(&self, listener: Option<Listener>) {
        self.shared.lock().listener = listener;
    }

    /// The cameras the helper found, one per role (`br_camera_list`), at most `max`: waits up to `wait` for the
    /// helper's list, asleep on the receive thread's signal (xnuhost waits here once, before it builds the device
    /// tree, and wakes the moment the list comes). Empty when none came.
    pub fn list(&self, max: usize, wait: Duration) -> Vec<OcCamera> {
        let deadline = Instant::now() + wait;
        let mut state = self.shared.lock();
        while !state.listed {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self.shared.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        if !state.listed {
            return Vec::new();
        }
        state.cameras.iter().take(max).copied().collect()
    }

    /// Preflight a standard mode before disrupting a working lens. None means unknown (old helper,
    /// no list yet, or not a standard tuple), not a successful probe or an encoded cadence claim.
    pub fn supports_fixed_mode(&self, role: u32, width: u32, height: u32, fps: u32) -> Option<bool> {
        let bit = crate::proto::fixed_video_mode_bit(role, width, height, fps)?;
        self.shared.lock().fixed_video_map.map(|map| map & bit != 0)
    }

    /// Asks the helper to open a camera (`br_camera_start`). It does not wait: the result is an [`Event::State`].
    pub fn start(&self, role: u32, width: u32, height: u32, fps: u32) -> Result<(), i32> {
        self.start_with_still(role, width, height, fps, None)
    }

    /// Asks the helper to open a camera with an optional dedicated still capture output stream (`still`: target `(w, h)`).
    pub fn start_with_still(
        &self,
        role: u32,
        width: u32,
        height: u32,
        fps: u32,
        still: Option<(u32, u32)>,
    ) -> Result<(), i32> {
        self.start_with_raw_still(role, width, height, fps, still, false)
    }

    /// Request sensor data only if the reader accepts calibrated RAW16 as well as NV12.
    pub fn start_with_raw_still(
        &self,
        role: u32,
        width: u32,
        height: u32,
        fps: u32,
        still: Option<(u32, u32)>,
        raw: bool,
    ) -> Result<(), i32> {
        self.start_with_raw_still_and_fps(role, width, height, fps, still, raw, false)
    }

    /// Starts the helper and optionally requires the requested FPS to be an advertised fixed HAL rate.
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_raw_still_and_fps(
        &self,
        role: u32,
        width: u32,
        height: u32,
        fps: u32,
        still: Option<(u32, u32)>,
        raw: bool,
        require_fixed_fps: bool,
    ) -> Result<(), i32> {
        self.start_capture(role, width, height, fps, still, raw, require_fixed_fps, false, None)
    }

    /// An older helper may understand fixed AE without supporting the strict Video contract.
    pub fn start_fixed_video(&self, role: u32, width: u32, height: u32, fps: u32) -> Result<(), i32> {
        if self.supports_fixed_mode(role, width, height, fps) != Some(true) {
            return Err(libc::ENOTSUP);
        }
        self.start_capture(role, width, height, fps, None, false, true, true, None)
    }

    /// Static permission to try this native unbound pair, not an active session.
    pub fn logical_photo_geometry(&self) -> Option<msg::PhotoGeometry> {
        let state = self.shared.lock();
        (state.listed && !state.gone).then_some(state.logical_photo).flatten()
    }
    pub fn supports_highres_photo(&self, still: (u32, u32)) -> bool {
        let Some(bit) = msg::highres_photo_size_bit(still) else { return false };
        let st = self.shared.lock();
        st.listed
            && !st.gone
            && (if bit == 1 { st.logical_highres_photo } else { st.highres_photo & bit != 0 })
            && st
                .ring
                .as_ref()
                .is_some_and(|r| r.still_slot_bytes() >= still.0 * still.1 * 3 / 2 && r.has_applied_zoom_support())
    }
    pub fn start_logical_photo_at(
        &self,
        preview: (u32, u32),
        still: (u32, u32),
        fps: u32,
        zoom_milli: u32,
    ) -> Result<(), i32> {
        if fps != 30
            || (self.logical_photo_geometry() != Some((preview, still))
                && !(preview == msg::HIGHRES_PHOTO_PREVIEW
                    && msg::highres_photo_zoom_allowed(still, zoom_milli)
                    && self.supports_highres_photo(still)))
        {
            return Err(libc::ENOTSUP);
        }
        if !(600..=5000).contains(&zoom_milli) {
            return Err(libc::ERANGE);
        }
        self.send_start(
            Msg {
                a: crate::proto::OC_ROLE_WIDE,
                b: preview.0,
                c: preview.1,
                d: fps,
                status: msg::pack_dims(still.0, still.1),
                seq: u64::from(zoom_milli),
                ..Msg::new(Kind::StartLogicalPhoto)
            },
            false,
        )
    }

    /// Read-only preflight: never retire a working stream based on an LGV1-only
    /// offer if the replacement requests non-neutral global framing.
    pub fn supports_logical_video_at(&self, mode: (u32, u32, u32), zoom_milli: u32, private: bool) -> bool {
        self.logical_start_status(mode, zoom_milli, private).is_ok()
    }

    fn logical_start_status(
        &self,
        (width, height, fps): (u32, u32, u32),
        zoom_milli: u32,
        private: bool,
    ) -> Result<u32, i32> {
        if !(600..=5000).contains(&zoom_milli) {
            return Err(libc::EINVAL);
        }
        let bit = msg::logical_video_mode_bit(width, height, fps).ok_or(libc::ENOTSUP)?;
        let state = self.shared.lock();
        if !state.listed || state.gone {
            return Err(libc::ENOTSUP);
        }
        if private {
            return if state.private_video_modes & bit != 0 { Ok(zoom_milli) } else { Err(libc::ENOTSUP) };
        }
        if state.logical_video_modes & bit == 0 {
            Err(libc::ENOTSUP)
        } else if state.logical_video_v2_modes & bit != 0 {
            Ok(zoom_milli)
        } else if zoom_milli == 1000 {
            Ok(0)
        } else {
            Err(libc::ENOTSUP)
        }
    }

    /// LGV2 can set initial global zoom before the first HAL request. LGV1 receives
    /// its original zero status at 1x only; no silent wrong framing on a legacy helper.
    pub fn start_logical_video_at(&self, mode: (u32, u32, u32), zoom_milli: u32, private: bool) -> Result<(), i32> {
        let intent = (self.logical_start_status(mode, zoom_milli, private)?, private);
        let (w, h, fps) = mode;
        self.start_capture(crate::proto::OC_ROLE_WIDE, w, h, fps, None, false, true, true, Some(intent))
    }

    #[allow(clippy::too_many_arguments)]
    fn start_capture(
        &self,
        role: u32,
        width: u32,
        height: u32,
        fps: u32,
        still: Option<(u32, u32)>,
        raw: bool,
        require_fixed_fps: bool,
        exact_video: bool,
        logical_zoom: Option<(u32, bool)>,
    ) -> Result<(), i32> {
        let still_packed = still.map_or(0, |(w, h)| msg::pack_dims(w, h));
        self.send_start(
            Msg {
                status: logical_zoom.map_or(still_packed, |(zoom, _)| zoom),
                seq: (u64::from(raw && still.is_some()) * msg::START_FLAG_RAW_STILL)
                    | if require_fixed_fps { msg::START_FLAG_FIXED_FPS } else { 0 }
                    | if exact_video { msg::START_FLAG_EXACT_VIDEO } else { 0 }
                    | if logical_zoom.is_some() { msg::START_FLAG_LOGICAL_VIDEO } else { 0 }
                    | if logical_zoom.is_some_and(|(_, private)| private) { msg::START_FLAG_PRIVATE_VIDEO } else { 0 },
                a: role,
                b: width,
                c: height,
                d: fps,
                ..Msg::new(Kind::Start)
            },
            exact_video,
        )
    }
    fn send_start(&self, message: Msg, exact_video: bool) -> Result<(), i32> {
        let gone = {
            let mut state = self.shared.lock();
            state.fixed_video = exact_video;
            state.fixed_overruns = 0;
            // What is in the ring now is from before this start.
            if let Some((newest, newest_still)) = state.ring.as_ref().map(|r| (r.newest(), r.newest_still())) {
                state.last = newest;
                state.last_still = newest_still;
            }
            state.gone
        };
        if gone {
            return Err(libc::EPIPE);
        }
        self.shared.send_capture_change(&message)
    }

    /// Requests a still capture on the active stream's dedicated still output (`tag` identifies completion).
    pub fn request_still(&self, role: u32, bias_milli: i32, tag: u32) -> Result<(), i32> {
        self.shared.send(&Msg { a: role, b: bias_milli as u32, c: tag, ..Msg::new(Kind::Still) })
    }

    /// Asks the helper to close the camera (`br_camera_stop`); the result is an [`Event::State`].
    pub fn stop(&self) -> Result<(), i32> {
        self.shared.send_capture_change(&Msg::new(Kind::Stop))
    }

    /// Asks the helper to set the rear camera torch / flashlight level (`0` = off, `1..=1000` = on).
    pub fn set_torch(&self, role: u32, level_milli: u32) -> Result<(), i32> {
        self.shared.send_capture_change(&Msg { a: role, b: level_milli.min(1000), ..Msg::new(Kind::Torch) })
    }

    /// Reported by the helper with the camera list. Zero means no rear role or an old helper.
    pub fn torch_steps(&self) -> u32 {
        self.shared.lock().torch_steps
    }

    /// For the dedicated flashlight worker only. Capture and virtio callers keep using the
    /// nonblocking set_torch. Return false when iOS animated within the same hardware step.
    pub fn set_rear_torch(&self, milli: u32, wait: Duration) -> Result<bool, i32> {
        let mut st = self.shared.lock();
        if st.gone {
            return Err(libc::EPIPE);
        }
        if st.torch_pending {
            return Err(libc::EBUSY);
        }
        let strength = crate::meta::torch_strength_level(milli, st.torch_steps as i32) as u32;
        if st.torch_steps != 0 && strength != 0 && st.torch_strength == Some(strength) {
            return Ok(false);
        }
        st.torch_seq = st.torch_seq.wrapping_add(1).max(1);
        let seq = if st.torch_steps == 0 { 0 } else { st.torch_seq };
        self.shared.send(&Msg { seq, b: milli.min(1000), ..Msg::new(Kind::Torch) })?;
        if seq == 0 {
            // Older helpers have no acknowledgement. Preserve their original transport.
            return Ok(true);
        }
        st.torch_pending = true;
        st.torch_reply = None;
        st.torch_strength = Some(strength);
        let (mut st, _) = self
            .shared
            .changed
            .wait_timeout_while(st, wait, |s| !s.gone && s.torch_reply.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        st.torch_pending = false;
        let error = if st.gone { libc::EPIPE } else { st.torch_reply.take().unwrap_or(libc::ETIMEDOUT) };
        if error != 0 {
            st.torch_strength = None;
            return Err(error);
        }
        Ok(true)
    }

    /// Sends a live capture control override (AF, AE, exposure bias, ISO, duration, zoom, flash) to the helper.
    pub fn set_control(&self, control: crate::msg::CameraControl) -> Result<(), i32> {
        self.shared.send(&control.to_msg())
    }

    /// True when the ring holds an unread frame matching `role` (discarding stale frames from a prior camera).
    pub fn has_new_for_role(&self, role: u32) -> bool {
        let mut state = self.shared.lock();
        let state = &mut *state;
        match &state.ring {
            Some(ring) => ring.has_new_for_role(&mut state.last, role),
            None => false,
        }
    }

    /// Copies the newest frame not read yet: its header to `frame`, the picture to `dst` (`br_camera_frame`).
    /// [`ReadError::Again`] when there is none (or no ring yet).
    pub fn frame(&self, frame: &mut OcFrame, dst: &mut [u8]) -> Result<(), ReadError> {
        let mut state = self.shared.lock();
        let state = &mut *state;
        match &state.ring {
            Some(ring) => ring.read(&mut state.last, frame, dst),
            None => Err(ReadError::Again),
        }
    }

    /// Capability of this helper's ring, not proof that every frame reports a ratio.
    pub fn has_applied_zoom_support(&self) -> bool {
        self.shared.lock().ring.as_ref().is_some_and(RingReader::has_applied_zoom_support)
    }

    /// True when a fixed recording can try another read without waiting for a fresh camera notification.
    /// Stops busy rearming once the existing ring backlog has drained.
    pub fn has_pending_video(&self) -> bool {
        let st = self.shared.lock();
        st.running && st.fixed_video && st.ring.as_ref().is_some_and(|r| r.newest() > st.last)
    }

    /// Published helper-ring samples lost before the reader consumed them in the current fixed start.
    /// Does not count sensor, HAL, guest, or encoder losses.
    pub fn fixed_video_overruns(&self) -> u64 {
        self.shared.lock().fixed_overruns
    }

    /// Preview reads latest; fixed video consumes the oldest retained matching sample without allocating a queue.
    pub fn frame_for_role(&self, role: u32, frame: &mut OcFrame, dst: &mut [u8]) -> Result<(), ReadError> {
        self.frame_for_role_with_zoom(role, frame, dst).map(|_| ())
    }

    /// Read pixels, header and exact applied logical zoom from one seqlock snapshot.
    /// Zero means no reported zoom for this *frame* (e.g. an older helper).
    pub fn frame_for_role_with_zoom(&self, role: u32, frame: &mut OcFrame, dst: &mut [u8]) -> Result<u32, ReadError> {
        let mut state = self.shared.lock();
        let state = &mut *state;
        match &state.ring {
            Some(ring) if state.fixed_video => {
                let before = state.last;
                let result = ring.read_next_for_role_with_zoom(&mut state.last, Some(role), frame, dst);
                if state.last > before {
                    state.fixed_overruns += state.last - before - 1;
                }
                result
            }
            Some(ring) => ring.read_for_role_with_zoom(&mut state.last, Some(role), frame, dst),
            None => Err(ReadError::Again),
        }
    }

    /// LPH1 alone returns the *actual member of this tagged still*, not the Wide preview anchor.
    pub fn logical_photo_running(&self) -> bool {
        let st = self.shared.lock();
        st.photo_running && st.running && !st.gone
    }

    pub fn logical_photo_still(&self, tag: u32, frame: &mut OcFrame, dst: &mut [u8]) -> Result<(), ReadError> {
        self.logical_photo_still_with_zoom(tag, frame, dst).map(|_| ())
    }

    pub fn logical_photo_still_with_zoom(
        &self,
        tag: u32,
        frame: &mut OcFrame,
        dst: &mut [u8],
    ) -> Result<u32, ReadError> {
        let mut st = self.shared.lock();
        let st = &mut *st;
        if !st.photo_running || !st.running || st.gone || tag == 0 {
            return Err(ReadError::Again);
        }
        let mut cursor = st.last_still;
        let zoom =
            st.ring.as_ref().ok_or(ReadError::Again)?.read_still_for_role_with_zoom(&mut cursor, None, frame, dst)?;
        if frame.still_tag() != tag {
            return Err(ReadError::Again);
        }
        if frame.timestamp_ns == 0
            || (frame.width, frame.height) != (st.still_width, st.still_height)
            || frame.format != crate::proto::OC_FMT_NV12
            || frame.stride != frame.width
            || frame.bytes != frame.width * frame.height * 3 / 2
            || (1_u8.checked_shl(frame.role).unwrap_or(0) & msg::LOGICAL_VIDEO_REAR_ROLES) == 0
            || (msg::highres_photo_size_bit((st.still_width, st.still_height)).is_some()
                && !msg::highres_photo_frame_allowed((st.still_width, st.still_height), frame.role, zoom, true))
        {
            return Err(ReadError::Corrupt);
        }
        st.last_still = cursor;
        Ok(zoom)
    }

    /// Copies the newest unread still frame from the ring's still lane whose role matches `role`.
    pub fn still_frame_for_role(&self, role: u32, frame: &mut OcFrame, dst: &mut [u8]) -> Result<(), ReadError> {
        let mut state = self.shared.lock();
        let state = &mut *state;
        match &state.ring {
            Some(ring) => ring.read_still_for_role(&mut state.last_still, Some(role), frame, dst),
            None => Err(ReadError::Again),
        }
    }
}

impl Camera {
    /// Closes the camera and ends the helper (`br_camera_close`; again: nothing). Does not wait for the helper longer
    /// than it takes to close its socket. After it the bridge has no frames, and a start is EPIPE.
    pub fn close(&self) {
        let Some(thread) = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
        self.listen(None);
        // SAFETY: shutdown(2) of our own socket: the helper sees the end, closes the camera and exits.
        unsafe { libc::shutdown(self.shared.socket.as_raw_fd(), libc::SHUT_RDWR) };
        let _ = thread.join();
        self.shared.lock().ring = None;
        // Wait up to 3 s for a clean HAL flush + close + torch-off exit (PR #291 cam9: killing mid-close wedges
        // Samsung's vendor camera provider on the next open), then escalate SIGTERM -> SIGKILL and reap.
        if self.pid > 0 {
            reap_graceful(self.pid, Duration::from_secs(3), Duration::from_millis(500));
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod capture_intent_tests {
    use super::*;
    use crate::pod::Pod;
    use crate::proto::{fixed_video_mode_bit, FIXED_VIDEO_MAP_V1, OC_ROLE_WIDE};

    fn offered_modes(map: u32, mask: u64) -> (Camera, std::os::fd::OwnedFd, OcCamera) {
        let (client, peer) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).unwrap();
        // Start is sent synchronously. Never let a missing request hang either test.
        xh_core::fd::set_nonblocking(peer.as_fd(), true).unwrap();
        let camera = Camera::from_socket(client, 0).unwrap();
        let optic = OcCamera { role: OC_ROLE_WIDE, ..OcCamera::default() };
        msg::send(peer.as_fd(), &Msg { a: 1, c: map, seq: mask, ..Msg::new(Kind::Cameras) }, optic.as_bytes(), None)
            .unwrap();
        assert_eq!(camera.list(1, Duration::from_secs(2)), vec![optic]);
        (camera, peer, optic)
    }

    #[test]
    fn profiled_video_sends_exact_supported_rate_and_never_falls_back_to_30() {
        // Model a normal-session camera with 1080p24/30/60 and 4K30, but not normal 120.
        let modes = [(1920, 1080, 24), (1920, 1080, 30), (1920, 1080, 60), (3840, 2160, 30)];
        let mask =
            modes.iter().fold(0, |bits, &(w, h, fps)| bits | fixed_video_mode_bit(OC_ROLE_WIDE, w, h, fps).unwrap());
        let (camera, peer, optic) = offered_modes(FIXED_VIDEO_MAP_V1, mask);

        for (w, h, fps) in modes {
            camera.start_fixed_video(optic.role, w, h, fps).unwrap();
            let mut start = Msg::default();
            let (len, _) = msg::recv(peer.as_fd(), start.as_bytes_mut()).unwrap();
            assert_eq!(len, std::mem::size_of::<Msg>());
            assert_eq!(Kind::from_wire(start.kind), Some(Kind::Start));
            assert_eq!((start.a, start.b, start.c, start.d), (optic.role, w, h, fps));
            assert_eq!(start.seq, msg::START_FLAG_FIXED_FPS | msg::START_FLAG_EXACT_VIDEO);
        }
        // 60 at 1080p must not leak into 4K, nor may 120 silently start any lower rate.
        for (w, h, fps) in [(1920, 1080, 120), (3840, 2160, 60)] {
            assert_eq!(camera.start_fixed_video(optic.role, w, h, fps), Err(libc::ENOTSUP));
            let mut packet = Msg::default();
            assert_eq!(
                msg::recv(peer.as_fd(), packet.as_bytes_mut()).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }

    #[test]
    fn old_helper_keeps_fixed_ae_photo_and_cannot_accept_a_profiled_video() {
        for supports_v2 in [false, true] {
            let bit = fixed_video_mode_bit(OC_ROLE_WIDE, 1920, 1080, 30).unwrap();
            let (map, mask) = if supports_v2 { (FIXED_VIDEO_MAP_V1, bit) } else { (0, 0) };
            let (camera, peer, _) = offered_modes(map, mask);
            if !supports_v2 {
                assert_eq!(camera.start_fixed_video(OC_ROLE_WIDE, 1920, 1080, 30), Err(libc::ENOTSUP));
            }
            camera.start_with_raw_still_and_fps(OC_ROLE_WIDE, 1440, 1080, 30, Some((4000, 3000)), false, true).unwrap();
            let mut start = Msg::default();
            msg::recv(peer.as_fd(), start.as_bytes_mut()).unwrap();
            assert_eq!(Kind::from_wire(start.kind), Some(Kind::Start));
            assert_eq!(start.seq, msg::START_FLAG_FIXED_FPS);
            assert_eq!(msg::unpack_dims(start.status), Some((4000, 3000)));
            assert!(!camera.shared.lock().fixed_video);
            if supports_v2 {
                camera.start_fixed_video(OC_ROLE_WIDE, 1920, 1080, 30).unwrap();
                msg::recv(peer.as_fd(), start.as_bytes_mut()).unwrap();
                assert_eq!(start.seq, msg::START_FLAG_FIXED_FPS | msg::START_FLAG_EXACT_VIDEO);
                assert_eq!(msg::unpack_dims(start.status), None);
                assert!(camera.shared.lock().fixed_video);
            }
            drop(peer);
            camera.close();
        }
    }
}
