// SPDX-License-Identifier: MIT
//! bin/oneios-camera: the camera helper process. xnuhost is a static binary and the camera needs Android's shared
//! libraries (libcamera2ndk, libbinder_ndk, libnativewindow), so, like oneios-audio, a small dynamic executable does
//! it: it opens the camera xnuhost asks for and puts each frame, as NV12 with its time, into a memfd ring that
//! xnuhost maps.
//!
//! ```text
//!   oneios-camera FD [BACKEND [second]]   FD: a SOCK_SEQPACKET to xnuhost (crate::msg)
//!                                         BACKEND: auto (default), ndk, hal, test; or $ONEIOS_CAMERA_BACKEND
//!                                         second: the second camera of a multi-camera session (link.rs
//!                                         `Camera::second`, 2026-12-12): no provider page-out, a STOP closes the
//!                                         camera at once, the end leaves the torch and cameraserver to the first
//!                                         helper
//! ```
//!
//! It starts and ends with the session: it exits when its socket closes or on SIGTERM, and it dies with xnuhost
//! (PR_SET_PDEATHSIG). It reads no input device, asks for no realtime scheduling, touches nothing under /sys, and
//! holds the camera only between START and STOP (and up to 500 ms after a STOP, for a restart's START of the same
//! session: `Core::stop_soon`). Between messages it sleeps in poll(2): a message, a stream that
//! ended by itself (an eventfd the back end's thread writes) or a signal wakes it (the C woke every 200 ms to look).
use crate::cam_log;
use crate::core::{Core, STOP_HOLD};
use crate::msg::{self, Kind, Msg, ZOOM_ALL_ROLES};
use crate::pod::Pod;
use crate::proto::{OcCamera, Role, OC_MAX_CAMERAS};
use crate::ring::CAM_RING_VERSION;
use crate::util::{atoi, set_verbose, strerror};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;

static QUIT: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    QUIT.store(true, Ordering::Relaxed);
}

/// SIGTERM, SIGINT and SIGHUP end the loop (no SA_RESTART: poll returns EINTR); SIGPIPE is ignored.
fn signals() {
    // SAFETY: an async-signal-safe handler (one atomic store); a zeroed sigaction with only the handler set.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

/// The stream's end, from a back end's thread to the main loop: the errno and an eventfd that wakes poll.
struct Ended {
    error: AtomicI32,
    wake: OwnedFd,
}

impl Ended {
    fn new() -> std::io::Result<Ended> {
        // SAFETY: a plain eventfd(2) call; the result is checked.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a fresh descriptor that nothing else owns.
        Ok(Ended { error: AtomicI32::new(0), wake: unsafe { OwnedFd::from_raw_fd(fd) } })
    }

    fn set(&self, error: i32) {
        self.error.store(if error != 0 { error } else { libc::EIO }, Ordering::Release);
        let one = 1u64.to_ne_bytes();
        // SAFETY: an 8-byte write to our eventfd.
        unsafe { libc::write(self.wake.as_raw_fd(), one.as_ptr().cast(), 8) };
    }

    fn take(&self) -> i32 {
        let mut count = [0u8; 8];
        // SAFETY: an 8-byte read from our non-blocking eventfd (EAGAIN when nothing is there).
        unsafe { libc::read(self.wake.as_raw_fd(), count.as_mut_ptr().cast(), 8) };
        self.error.swap(0, Ordering::AcqRel)
    }
}

fn send_state(channel: BorrowedFd<'_>, core: &Core, status: i32) {
    let state = Msg {
        status: status as u32,
        a: u32::from(core.running()),
        // the frames' size: the camera's, or the asked one the host scales to (ONEIOS_CAMERA_SCALE=1)
        b: core.delivered().0 as u32,
        c: core.delivered().1 as u32,
        d: core.fps() as u32,
        // the still stream (2026-12-10): xnuhost answers the guest's STILL by it
        seq: core.still_size().map_or(0, |(w, h)| u64::from(w) << 32 | u64::from(h)),
        ..Msg::new(Kind::State)
    };
    let _ = msg::send(channel, &state, &[], None);
}

/// The helper's main: its exit code.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: oneios-camera FD [auto|ndk|hal|test]   (started by xnuhost; camctl tries it by hand)");
        return 2;
    }
    let fd = atoi(&args[1]);
    // SAFETY: the descriptor xnuhost (or camctl) gave this process as its socket; it lives as long as the process.
    let channel = unsafe { BorrowedFd::borrow_raw(fd) };
    let env_backend = std::env::var("ONEIOS_CAMERA_BACKEND").ok();
    let backend = args.get(2).cloned().or(env_backend);
    // the second camera of a multi-camera session (2026-12-12): the first helper owns the provider's page-out, the
    // torch and cameraserver; this one only runs its camera
    let second = args.get(3).is_some_and(|a| a == "second");
    if let Ok(v) = std::env::var("ONEIOS_CAMERA_VERBOSE") {
        set_verbose(if atoi(&v) > 1 { 2 } else { 1 }); // 2: every callback and frame
    }
    // SAFETY: plain prctl(2): this process gets SIGTERM when xnuhost ends.
    unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) };
    signals();

    let ended = match Ended::new() {
        Ok(e) => Arc::new(e),
        Err(e) => {
            cam_log!("no wake descriptor: {}", xh_core::sys::error_text(&e));
            return 1;
        }
    };
    let on_frame = Box::new(move |sequence: u64| {
        // A frame is in the ring. A full socket drops the note, not the frame: the reader takes the newest.
        // SAFETY: as `channel` above.
        let channel = unsafe { BorrowedFd::borrow_raw(fd) };
        let _ = msg::send(channel, &Msg { seq: sequence, ..Msg::new(Kind::Frame) }, &[], None);
    });
    let stream_end = Arc::clone(&ended);
    let on_error = Box::new(move |error: i32| stream_end.set(error));
    let mut core = match Core::new(backend.as_deref(), Some(on_frame), Some(on_error)) {
        Ok(core) => core,
        Err(e) => {
            cam_log!("no frame ring: {}", strerror(e));
            return 1;
        }
    };
    match core.list() {
        Ok(n) => cam_log!("{}: {n} cameras", core.backend_name()),
        Err(e) => cam_log!("{}: no cameras: {}", core.backend_name(), strerror(e)),
    }
    if second {
        cam_log!("second: this helper runs the second camera of a multi-camera session");
    } else {
        // Each camera's real list (sizes and their top rates, AE ranges, high-speed configurations), once a session: what
        // a recording mode can get, against what iOS asks in the START lines.
        for c in core.cameras() {
            cam_log!("camera {} ({}) modes: {}", c.id, c.role.name(), c.modes_text(core.limit()));
        }
    }

    let ring = core.ring_fd();
    let hello = Msg { a: CAM_RING_VERSION, ..Msg::new(Kind::Hello) };
    let sent = match &ring {
        Ok(ring) => msg::send(channel, &hello, &[], Some(ring.as_fd())),
        Err(e) => Err(crate::core::errno_of(e)),
    };
    drop(ring);
    if let Err(e) = sent {
        cam_log!("no xnuhost on descriptor {fd}: {}", strerror(e));
        return 1;
    }
    // One camera per role goes to the guest; the cameras without a role stay the helper's.
    let list: Vec<OcCamera> = core
        .cameras()
        .iter()
        .filter(|c| c.role != Role::Other && c.role != Role::None)
        .take(OC_MAX_CAMERAS as usize)
        .map(|c| c.to_wire_within(core.limit()))
        .collect();
    let payload: Vec<u8> = list.iter().flat_map(|c| c.as_bytes().to_vec()).collect();
    let _ = msg::send(channel, &Msg { a: list.len() as u32, ..Msg::new(Kind::Cameras) }, &payload, None);

    // The provider's memory while no camera is open (provider.rs): paged out `idle` after a close, once.
    // (Not in the second camera's helper: paging the provider out while the other camera streams would stall it.)
    let pageout_idle = if second { None } else { crate::provider::pageout_idle() };
    let mut pageout_at: Option<std::time::Instant> = None;
    let mut was_open = false;
    while !QUIT.load(Ordering::Relaxed) {
        // an open or a close since the last look (the previous message's, a held-back stop's end, a stream's own end)
        if core.open() != was_open {
            was_open = core.open();
            pageout_at = pageout_idle.filter(|_| !was_open).map(|d| std::time::Instant::now() + d);
            let mem = crate::provider::memory_text();
            if !mem.is_empty() {
                cam_log!("provider: the camera {}: {mem}", if was_open { "opened" } else { "closed" });
            }
        }
        let mut wait = [
            libc::pollfd { fd, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: ended.wake.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // a held-back stop (Core::stop_soon) waits at most until its time, then closes the camera; the provider's
        // page-out at its time
        let next = match (core.park_deadline(), pageout_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let timeout = next.map_or(-1, |at| {
            at.saturating_duration_since(std::time::Instant::now()).as_millis().min(i32::MAX as u128) as i32 + 1
        });
        // SAFETY: two valid pollfd entries.
        let ready = unsafe { libc::poll(wait.as_mut_ptr(), 2, timeout) };
        let poll_errno = xh_core::sys::errno();
        let error = ended.take();
        if error != 0 && core.open() {
            let told = core.running(); // a held-back stop: xnuhost was told of the stop already
            core.stop();
            if told {
                send_state(channel, &core, error);
            }
        }
        if core.park_deadline().is_some_and(|at| std::time::Instant::now() >= at) {
            core.end_park();
        }
        if let (Some(at), Some(idle)) = (pageout_at, pageout_idle) {
            if !core.open() && std::time::Instant::now() >= at {
                pageout_at = None;
                // on a thread of its own: compressing a GiB into zram takes a second or two, and a start must not wait
                let _ = std::thread::Builder::new()
                    .name("camera-pageout".into())
                    .spawn(move || cam_log!("{}", crate::provider::page_out_line(idle)));
            }
        }
        if ready < 0 && poll_errno != libc::EINTR {
            break;
        }
        if ready <= 0 || wait[0].revents == 0 {
            continue;
        }
        let mut message = Msg::default();
        // SAFETY: recv(2) into a live buffer of the message's size.
        let got = unsafe {
            libc::recv(fd, message.as_bytes_mut().as_mut_ptr().cast(), std::mem::size_of::<Msg>(), libc::MSG_DONTWAIT)
        };
        let recv_errno = xh_core::sys::errno();
        if got == 0 || (got < 0 && recv_errno != libc::EAGAIN && recv_errno != libc::EINTR) {
            break; // xnuhost is gone
        }
        if got < std::mem::size_of::<Msg>() as isize {
            continue;
        }
        match Kind::from_wire(message.kind) {
            Some(Kind::Start) => {
                let rc = match core.by_role(message.a) {
                    Some(i) => {
                        let still = ((message.status >> 16) as i32, (message.status & 0xffff) as i32);
                        let (w, h, fps, room) =
                            (message.b as i32, message.c as i32, message.d as i32, message.seq as u32);
                        core.start_with_still(i, w, h, fps, room, still)
                    }
                    None => Err(libc::ENODEV),
                };
                send_state(channel, &core, rc.err().unwrap_or(0));
            }
            Some(Kind::Stop) => {
                if second {
                    core.stop(); // the first helper may open this camera next
                } else {
                    core.stop_soon(STOP_HOLD); // a restart's start may keep the session (zm95)
                }
                send_state(channel, &core, 0);
            }
            Some(Kind::Torch) => {
                core.end_park(); // the torch is set on a camera that stays open
                if let Err(e) = core.set_torch(message.a, message.b) {
                    cam_log!("torch role {} level {}: {}", message.a, message.b, strerror(e));
                }
            }
            Some(Kind::Zoom) => {
                if message.a == ZOOM_ALL_ROLES {
                    core.forget_zoom();
                } else if let Err(e) = core.set_zoom(message.a, message.b) {
                    cam_log!("zoom role {} ratio {}/1000: {}", message.a, message.b, strerror(e));
                }
            }
            Some(Kind::Exposure) => {
                if let Err(e) = core.set_exposure(message.a, message.b as i32, message.c) {
                    cam_log!(
                        "exposure role {} bias {} milli-EV for {} frames: {}",
                        message.a,
                        message.b as i32,
                        message.c,
                        strerror(e)
                    );
                }
            }
            Some(Kind::Still) => {
                if let Err(e) = core.request_still(message.a, message.b as i32, message.c) {
                    cam_log!(
                        "still role {} bias {} milli-EV tag {}: {}",
                        message.a,
                        message.b as i32,
                        message.c,
                        strerror(e)
                    );
                }
            }
            _ => {}
        }
    }
    let (was_running, started) = (core.running(), std::time::Instant::now());
    if second {
        // the second camera's helper: only its camera; the torch and cameraserver are the first helper's
        core.stop();
        if was_running {
            cam_log!("the camera is closed ({} ms): the end", started.elapsed().as_millis());
        }
        return 0;
    }
    // closes the camera (the HAL keeps nothing of ours), then the torch off: an OFF in a capture request would only be
    // queued for a request that never goes (Core::shutdown); never leave the flashlight on when returning to One UI
    if let Err(e) = core.shutdown() {
        cam_log!("torch off after stopping capture: {}", strerror(e));
    }
    if was_running {
        cam_log!("the camera is closed ({} ms): the end", started.elapsed().as_millis());
    }
    #[cfg(target_os = "android")]
    crate::backend_hal::restore_cameraserver();
    0
}
