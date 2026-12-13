// SPDX-License-Identifier: MIT
//! xnuhost's end of the camera helper (bin/oneios-camera, [`crate::helper`]): starts it, takes the frame ring's
//! descriptor and the camera list from it, and reads frames out of the ring (C: link.c, `br_camera_*` of
//! include/bridges/camera.h). Static and libc only, like the rest of the bridges.
use crate::msg::{self, Kind, Msg};
use crate::pod::Pod;
use crate::proto::{OcCamera, OcFrame, OcFrameMeta, OC_MAX_CAMERAS};
use crate::ring::{ReadError, RingReader, CAM_RING_VERSION};
use crate::spawn::{reap_within, spawn_with_fd3};
use crate::util::strerror;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the end of a session waits for the camera helper to close the camera (a close takes under a second).
const HELPER_CLOSE_WAIT: Duration = Duration::from_millis(3000);
use xh_core::{loge, logi};

/// What the bridge says, on its own thread (`BR_CAMERA_FRAME`, `BR_CAMERA_STATE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A frame is ready.
    Frame,
    /// The stream's state changed: 0 = running or stopped as asked, else the errno it ended with (EPIPE: the helper
    /// is gone).
    State(i32),
}

pub type Listener = Arc<dyn Fn(Event) + Send + Sync>;

struct State {
    /// once the helper's hello came
    ring: Option<RingReader>,
    listed: bool,
    gone: bool,
    cameras: Vec<OcCamera>,
    /// the newest frame read
    last: u64,
    /// the newest still read (the ring's still lane), the running stream's still stream as the helper said it (None:
    /// none), and whether the helper said the stream runs since the last start
    last_still: u64,
    still: Option<(u32, u32)>,
    running: bool,
    /// what the helper said the running stream delivers (the State's b, c, d: width, height, fps); None: not running
    delivering: Option<(u32, u32, u32)>,
    listener: Option<Listener>,
}

struct Shared {
    socket: OwnedFd,
    /// the second camera's helper ([`Camera::second`]): its lines say so
    second: bool,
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
                Some(Kind::Cameras) => {
                    let have = (got - std::mem::size_of::<Msg>()) / std::mem::size_of::<OcCamera>();
                    let count = (message.a as usize).min(have);
                    let list = &packet[std::mem::size_of::<Msg>()..];
                    let mut state = self.lock();
                    state.cameras = (0..count).map(|i| OcCamera::read_from(&list[i * 32..i * 32 + 32])).collect();
                    state.listed = true;
                    self.changed.notify_all();
                    drop(state);
                    let whose = if self.second { "the second camera's helper" } else { "the helper" };
                    logi!("camera: {whose} has {count} cameras");
                }
                Some(Kind::State) => {
                    {
                        let mut state = self.lock();
                        state.running = message.status == 0 && message.a != 0;
                        state.still = (state.running && message.seq != 0)
                            .then_some(((message.seq >> 32) as u32, message.seq as u32));
                        state.delivering = state.running.then_some((message.b, message.c, message.d));
                    }
                    if message.status != 0 && self.second {
                        // the device says it, with the second camera's role (virtio_camera.rs)
                    } else if message.status != 0 {
                        loge!("camera: the helper's stream ended: {}", strerror(message.status as i32));
                    } else if message.a != 0 {
                        let still = match message.seq {
                            0 => String::new(),
                            s => format!(", a still stream of {}x{} beside it", s >> 32, s as u32),
                        };
                        let on = if self.second { "second camera on" } else { "on" };
                        logi!("camera: {on}: {}x{} at {} fps{still}", message.b, message.c, message.d);
                    }
                    self.event(Event::State(message.status as i32));
                }
                Some(Kind::Frame) => self.event(Event::Frame),
                _ => {}
            }
        }
        let mut state = self.lock();
        state.gone = true;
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
    /// how the helper was started: a second camera's helper is started the same way ([`Camera::second`])
    path: String,
    backend: Option<String>,
    /// the second camera's helper, once asked (2026-12-12, a multi-camera session), and who hears of its frames
    sibling: Mutex<Option<Arc<Camera>>>,
    sibling_listener: Mutex<Option<Listener>>,
}

impl Camera {
    /// Starts the helper at `path` with `backend` (None = auto; `br_camera_helper`). Returns at once: the helper's
    /// camera list arrives later. None (with a log line) when it cannot be started.
    pub fn helper(path: &str, backend: Option<&str>) -> Option<Camera> {
        Camera::spawn(path, backend, false)
    }

    /// [`Camera::helper`]; `second`: the second camera's helper (its arguments `3 BACKEND second`, BACKEND being
    /// `backend`, else `$ONEIOS_CAMERA_BACKEND` as the first helper reads it, else `auto`).
    fn spawn(path: &str, backend: Option<&str>, second: bool) -> Option<Camera> {
        let (ours, theirs) = match xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC) {
            Ok(pair) => pair,
            Err(e) => {
                loge!("camera: off: socketpair: {}", xh_core::sys::error_text(&e));
                return None;
            }
        };
        // The helper's end is its descriptor 3.
        let env_backend = second.then(|| std::env::var("ONEIOS_CAMERA_BACKEND").ok()).flatten();
        let args: Vec<&str> = if second {
            vec!["3", backend.or(env_backend.as_deref()).unwrap_or("auto"), "second"]
        } else {
            std::iter::once("3").chain(backend).collect()
        };
        let spawned = spawn_with_fd3(path, &args, theirs.as_fd());
        drop(theirs);
        let pid = match spawned {
            Ok(pid) => pid,
            Err(e) if second => {
                loge!("camera: the second camera's helper {path}: {}", strerror(e));
                return None;
            }
            Err(e) => {
                loge!("camera: off: {path}: {}", strerror(e));
                return None;
            }
        };
        let state = State {
            ring: None,
            listed: false,
            gone: false,
            cameras: Vec::new(),
            last: 0,
            last_still: 0,
            still: None,
            running: false,
            delivering: None,
            listener: None,
        };
        let shared = Arc::new(Shared { socket: ours, second, state: Mutex::new(state), changed: Condvar::new() });
        let receiver = Arc::clone(&shared);
        let thread = std::thread::Builder::new().name("camera-link".into()).spawn(move || receiver.receive());
        let Ok(thread) = thread else {
            loge!("camera: off: no thread for the helper");
            return None; // the helper exits when its socket closes
        };
        if second {
            logi!("camera: the second camera's helper {path} (pid {pid})");
        } else {
            logi!("camera: helper {path} (pid {pid})");
        }
        Some(Camera {
            shared,
            pid,
            thread: Mutex::new(Some(thread)),
            path: path.to_owned(),
            backend: backend.map(str::to_owned),
            sibling: Mutex::new(None),
            sibling_listener: Mutex::new(None),
        })
    }

    /// The second camera's helper (2026-12-12, two cameras at once: a multi-camera session): a second process of the
    /// same helper with its own ring, started at the first ask (posix_spawn: nothing waits for it) and kept; later asks
    /// get the same one, and one whose helper is gone is started again (one line). None (said) when it cannot be
    /// started. Its frames and states go to [`Camera::listen_second`]'s listener.
    pub fn second(&self) -> Option<Arc<Camera>> {
        let mut sibling = self.sibling.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(s) = sibling.as_ref() {
            if !s.gone() {
                return Some(Arc::clone(s));
            }
            logi!("camera: the second camera's helper (pid {}) had ended: it is started again", s.pid);
            let old = sibling.take();
            // its socket is shut and the process gone: the join and the reap are quick, but never on a vCPU
            let _ = std::thread::Builder::new().name("camera-reap".into()).spawn(move || drop(old));
        }
        let new = Arc::new(Camera::spawn(&self.path, self.backend.as_deref(), true)?);
        new.listen(self.sibling_listener.lock().unwrap_or_else(PoisonError::into_inner).clone());
        *sibling = Some(Arc::clone(&new));
        Some(new)
    }

    /// The second camera's helper if one was started ([`Camera::second`]), without starting one.
    pub fn second_if_any(&self) -> Option<Arc<Camera>> {
        self.sibling.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Who hears of the second camera's frames and states ([`Camera::second`]), now and for each start of its helper.
    pub fn listen_second(&self, listener: Option<Listener>) {
        *self.sibling_listener.lock().unwrap_or_else(PoisonError::into_inner) = listener.clone();
        if let Some(s) = self.second_if_any() {
            s.listen(listener);
        }
    }

    /// The helper is gone (its socket ended).
    pub fn gone(&self) -> bool {
        self.shared.lock().gone
    }

    /// What the helper said the running stream delivers: width, height and fps (None: it has not said it runs since
    /// the last start).
    pub fn delivering(&self) -> Option<(u32, u32, u32)> {
        self.shared.lock().delivering
    }

    /// The helper's process id.
    pub fn pid(&self) -> libc::pid_t {
        self.pid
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

    /// Asks the helper to open a camera (`br_camera_start`). It does not wait: the result is an [`Event::State`].
    pub fn start(&self, role: u32, width: u32, height: u32, fps: u32) -> Result<(), i32> {
        self.start_in(role, width, height, fps, 0)
    }

    /// [`Camera::start`] for a guest whose frame buffers hold `room` picture bytes (0: no limit but the helper's): the
    /// helper never picks a larger picture.
    pub fn start_in(&self, role: u32, width: u32, height: u32, fps: u32, room: u32) -> Result<(), i32> {
        self.start_with_still(role, width, height, fps, room, (0, 0))
    }

    /// [`Camera::start_in`] with a still stream for a photograph of `still` (0x0: none; 2026-12-10,
    /// [`crate::proto::OcRequest::still_width`]): the helper says in its state whether the camera took one.
    pub fn start_with_still(
        &self,
        role: u32,
        width: u32,
        height: u32,
        fps: u32,
        room: u32,
        still: (u32, u32),
    ) -> Result<(), i32> {
        let gone = {
            let mut state = self.shared.lock();
            let state = &mut *state;
            // What is in the ring now is from before this start: the stream's frames and a still alike.
            if let Some(ring) = &state.ring {
                state.last = ring.newest();
                state.last_still = ring.newest_still();
            }
            (state.running, state.still, state.delivering) = (false, None, None);
            state.gone
        };
        if gone {
            return Err(libc::EPIPE);
        }
        let still = (still.0.min(0xffff) << 16) | still.1.min(0xffff);
        self.shared.send(&Msg {
            a: role,
            b: width,
            c: height,
            d: fps,
            seq: u64::from(room),
            status: still,
            ..Msg::new(Kind::Start)
        })
    }

    /// Asks the helper to close the camera (`br_camera_stop`); the result is an [`Event::State`].
    pub fn stop(&self) -> Result<(), i32> {
        self.shared.send(&Msg::new(Kind::Stop))
    }

    /// Asks the helper to set the rear camera torch / flashlight level (`0` = off, `1..=1000` = on).
    pub fn set_torch(&self, role: u32, level_milli: u32) -> Result<(), i32> {
        self.shared.send(&Msg { a: role, b: level_milli.min(1000), ..Msg::new(Kind::Torch) })
    }

    /// Asks the helper for a zoom ratio x1000 on `role` (0 = the running, else the last camera;
    /// [`crate::msg::ZOOM_ALL_ROLES`] = every role); 0 forgets it. The helper keeps it per role: a running stream of
    /// that role follows at once, without a restart, and the next start of it begins there.
    pub fn set_zoom(&self, role: u32, ratio_milli: u32) -> Result<(), i32> {
        self.shared.send(&Msg { a: role, b: ratio_milli, ..Msg::new(Kind::Zoom) })
    }

    /// Asks the helper to expose the next `frames` frames of the running camera of `role` (0 = the running one) at
    /// `bias_milli` milli-EV ([`crate::proto::OC_CMD_EXPOSURE`]): sent, not waited for (the frames say what they got).
    pub fn set_exposure(&self, role: u32, bias_milli: i32, frames: u32) -> Result<(), i32> {
        self.shared.send(&Msg { a: role, b: bias_milli as u32, c: frames, ..Msg::new(Kind::Exposure) })
    }

    /// Asks the helper for one picture of the running stream's still stream at `bias_milli` milli-EV, with `tag`
    /// ([`crate::proto::OC_CMD_STILL`]): sent, not waited for (the still comes as [`Camera::still_frame`]). EAGAIN
    /// before the helper said the stream runs, ENOTSUP when it said it has no still stream.
    pub fn request_still(&self, role: u32, bias_milli: i32, tag: u32) -> Result<(), i32> {
        {
            let state = self.shared.lock();
            if state.gone {
                return Err(libc::EPIPE);
            }
            if !state.running {
                return Err(libc::EAGAIN);
            }
            if state.still.is_none() {
                return Err(libc::ENOTSUP);
            }
        }
        self.shared.send(&Msg { a: role, b: bias_milli as u32, c: tag, ..Msg::new(Kind::Still) })
    }

    /// The running stream's still stream as the helper said it (None: none).
    pub fn still_size(&self) -> Option<(u32, u32)> {
        self.shared.lock().still
    }

    /// True when the ring's still lane holds a still not read yet.
    pub fn has_new_still(&self) -> bool {
        let state = self.shared.lock();
        state.ring.as_ref().is_some_and(|ring| ring.has_new_still(state.last_still))
    }

    /// Copies the still not read yet: its header to `frame`, the picture to `dst`. [`ReadError::Again`] when none.
    /// Its capture result goes to `meta` when the header has [`crate::proto::OC_FRAME_META`].
    pub fn still_frame(&self, frame: &mut OcFrame, meta: &mut OcFrameMeta, dst: &mut [u8]) -> Result<(), ReadError> {
        let mut state = self.shared.lock();
        let state = &mut *state;
        match &state.ring {
            Some(ring) => ring.read_still_meta(&mut state.last_still, frame, meta, dst),
            None => Err(ReadError::Again),
        }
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

    /// Copies the newest unread frame whose role matches `role`, discarding stale frames from another camera.
    /// Its capture result goes to `meta` when the header has [`crate::proto::OC_FRAME_META`].
    pub fn frame_for_role(
        &self,
        role: u32,
        frame: &mut OcFrame,
        meta: &mut OcFrameMeta,
        dst: &mut [u8],
    ) -> Result<(), ReadError> {
        let mut state = self.shared.lock();
        let state = &mut *state;
        match &state.ring {
            Some(ring) => ring.read_for_role_meta(&mut state.last, Some(role), frame, meta, dst),
            None => Err(ReadError::Again),
        }
    }
}

impl Camera {
    /// Closes the camera and ends the helper (`br_camera_close`; again: nothing): the second camera's helper first,
    /// the same way. Waits up to HELPER_CLOSE_WAIT for each helper to close its camera and end. After it the bridge has
    /// no frames, and a start is EPIPE.
    pub fn close(&self) {
        let sibling = self.sibling.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(sibling) = sibling {
            sibling.close();
        }
        let Some(thread) = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
        self.listen(None);
        // SAFETY: shutdown(2) of our own socket: the helper sees the end, closes the camera and exits.
        unsafe { libc::shutdown(self.shared.socket.as_raw_fd(), libc::SHUT_RDWR) };
        let _ = thread.join();
        self.shared.lock().ring = None;
        // The helper closes the camera (flush, then the session's close) and exits. It used to be left to it while
        // xnuhost exited, and the session's cgroup ended it inside the HAL's close: Samsung's provider then hung in its
        // next open (S25 Ultra, 2026-12-10). It is given up to HELPER_CLOSE_WAIT, a wait on its pidfd.
        let which = if self.shared.second { "the second camera's helper" } else { "the camera helper" };
        match reap_within(self.pid, HELPER_CLOSE_WAIT) {
            Some(took) => crate::cam_log!("{which} closed the camera and ended in {} ms", took.as_millis()),
            None => crate::cam_log!(
                "{which} had not ended {} ms after the end of its socket: the camera may not be closed",
                HELPER_CLOSE_WAIT.as_millis()
            ),
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.close();
    }
}
