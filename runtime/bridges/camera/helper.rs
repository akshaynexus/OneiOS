// SPDX-License-Identifier: MIT
//! bin/oneios-camera: the camera helper process. xnuhost is a static binary and the camera needs Android's shared
//! libraries (libcamera2ndk, libbinder_ndk, libnativewindow), so, like oneios-audio, a small dynamic executable does
//! it: it opens the camera xnuhost asks for and puts each frame, as NV12 with its time, into a memfd ring that
//! xnuhost maps.
//!
//! ```text
//!   oneios-camera FD [BACKEND]     FD: a SOCK_SEQPACKET to xnuhost (crate::msg)
//!                                  BACKEND: auto (default), ndk, hal, test; or $ONEIOS_CAMERA_BACKEND
//!   oneios-camera --sensor-stand-in PID
//!                                  the session's ISensorManager/default stand-in (a helper starts it where
//!                                  libIRTA.so needs a gyroscope); it ends with xnuhost PID
//! ```
//!
//! It starts and ends with the session: it exits when its socket closes or on SIGTERM, and it dies with xnuhost
//! (PR_SET_PDEATHSIG). It reads no input device, asks for no realtime scheduling, touches nothing under /sys, and
//! holds the camera only between START and STOP. Between messages it sleeps in poll(2): a message, a stream that
//! ended by itself (an eventfd the back end's thread writes) or a signal wakes it (the C woke every 200 ms to look).
use crate::cam_log;
use crate::core::Core;
use crate::msg::{self, Kind, Msg};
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

fn send_state(channel: BorrowedFd<'_>, core: &Core, status: i32) -> bool {
    let still_packed = core.still_size().map_or(0, |(w, h)| msg::pack_dims(w as u32, h as u32));
    // FVM1: upper half carries the last sequence *before* this stream. The host
    // discards old in-flight publications even when restarting the very same role.
    let stats = core.stats();
    let start_floor = stats.sequence.saturating_sub(stats.frames);
    let state = Msg {
        status: status as u32,
        a: if status == 0 && core.logical_photo_running() {
            msg::LOGICAL_PHOTO_CAP_V1
        } else {
            u32::from(core.running())
        },
        b: core.width() as u32,
        c: core.height() as u32,
        d: core.fps() as u32,
        seq: (start_floor << 32) | u64::from(still_packed),
        ..Msg::new(Kind::State)
    };
    msg::send(channel, &state, &[], None).is_ok()
}

fn terminal_photo24_still_error(error: i32) -> bool {
    // An in-flight shutter or not-yet-ready preview is not a broken 24MP graph.
    matches!(error, libc::EIO | libc::ENOSYS)
}

#[cfg(test)]
#[test]
fn busy_photo24_shutter_is_not_a_terminal_graph_failure() {
    for error in [libc::EBUSY, libc::EAGAIN, libc::EINVAL] {
        assert!(!terminal_photo24_still_error(error));
    }
    assert!(terminal_photo24_still_error(libc::EIO));
    assert!(terminal_photo24_still_error(libc::ENOSYS));
}

/// The helper's main: its exit code.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    // The session's sensor service (the gyroscope that libIRTA needs), started by a helper: backend_hal::ffi.
    if args.get(1).map(String::as_str) == Some("--sensor-stand-in") {
        return crate::backend_hal::sensor_stand_in_main(args.get(2).map_or(0, |pid| atoi(pid)));
    }
    if args.len() < 2 {
        eprintln!("usage: oneios-camera FD [auto|ndk|hal|test]   (started by xnuhost; camctl tries it by hand)");
        return 2;
    }
    let fd = atoi(&args[1]);
    // SAFETY: the descriptor xnuhost (or camctl) gave this process as its socket; it lives as long as the process.
    let channel = unsafe { BorrowedFd::borrow_raw(fd) };
    let env_backend = std::env::var("ONEIOS_CAMERA_BACKEND").ok();
    let backend = args.get(2).cloned().or(env_backend);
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
    core.set_on_still(Some(Box::new(move |sequence: u64, tag: u32| {
        // SAFETY: as `channel` above.
        let channel = unsafe { BorrowedFd::borrow_raw(fd) };
        let _ = msg::send(channel, &Msg { a: tag, seq: sequence, ..Msg::new(Kind::StillFrame) }, &[], None);
    })));
    match core.list() {
        Ok(n) => {
            cam_log!("{}: {n} cameras", core.backend_name());
            if core.backend_name() != "test" {
                for c in core.cameras().iter().filter(|c| c.role != Role::Other && c.role != Role::None) {
                    if let Some(lines) = c.inventory_log_lines() {
                        for line in lines {
                            cam_log!("{line}");
                        }
                    }
                    let max_still = c.pick_still_size(0, 0);
                    let max_prev = c.pick_size(crate::proto::OC_MAX_WIDTH as i32, crate::proto::OC_MAX_HEIGHT as i32);
                    cam_log!(
                        "{}: role {} id={} parent='{}' equiv={:.0}mm active={}x{}@({},{}) ae={}/{}[{}..{}] max_reg=({},{}) min_fd={:?} zoom={:?} prev={:?} still={:?}",
                        core.backend_name(),
                        c.role.name(),
                        c.id,
                        c.parent,
                        c.equiv35,
                        c.active_array[2],
                        c.active_array[3],
                        c.active_array[0],
                        c.active_array[1],
                        c.ae_comp_step.0,
                        c.ae_comp_step.1,
                        c.ae_comp_range[0],
                        c.ae_comp_range[1],
                        c.max_ae_regions,
                        c.max_af_regions,
                        c.min_focus_distance,
                        c.zoom_range,
                        max_prev,
                        max_still
                    );
                }
            }
        }
        Err(e) => cam_log!("{}: no cameras: {}", core.backend_name(), strerror(e)),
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
    let mut fixed_video_map = 0;
    let list: Vec<OcCamera> = core
        .cameras()
        .iter()
        .filter(|c| c.role != Role::Other && c.role != Role::None)
        .take(OC_MAX_CAMERAS as usize)
        .map(|c| {
            fixed_video_map |= c.fixed_video_map();
            c.to_wire()
        })
        .collect();
    let payload: Vec<u8> = list.iter().flat_map(|c| c.as_bytes().to_vec()).collect();
    let steps = core.default_torch_camera().map_or(0, |i| core.cameras()[i].flash_max_level.max(1) as u32);
    // Each mode is checked against the actual calibrated parent, not inferred from a maximum width or FPS.
    // Send LGV2 first, then LGV1 (only if UHD30 qualifies), before Cameras releases the host's list wait.
    // An old host ignores LGV2 and still receives its original exact UHD30 advertisement last.
    let mut logical_modes = 0u16;
    let mut private_modes = 0u16;
    if let Some(i) = core.by_role(Role::Wide as u32) {
        if let Some(geometry) = core.logical_photo_geometry(i) {
            let _ = msg::send(channel, &msg::logical_photo_capability(geometry), &[], None);
        }
        let highres = core.highres_photo_modes(i);
        if let Some(capability) = msg::highres_photo_capability(highres) {
            cam_log!("oneios-camera-photo-hires-v1 LPH2 exact qualified mask={:#x}", capability.c);
            let _ = msg::send(channel, &capability, &[], None);
        }
        if highres & 1 != 0 {
            cam_log!("oneios-camera-photo-hires-v2 LPH3 calibrated logical 24MP");
            let _ = msg::send(channel, &msg::logical_highres_photo_capability(), &[], None);
        }
        for (w, h) in crate::proto::FIXED_VIDEO_SIZES {
            for fps in crate::proto::FIXED_VIDEO_RATES {
                if core.logical_video_roles(i, w as i32, h as i32, fps as i32) == msg::LOGICAL_VIDEO_REAR_ROLES {
                    logical_modes |= msg::logical_video_mode_bit(w, h, fps).unwrap_or(0);
                }
                if core.private_logical_video_roles(i, w as i32, h as i32, fps as i32) == msg::LOGICAL_VIDEO_REAR_ROLES
                {
                    private_modes |= msg::logical_video_mode_bit(w, h, fps).unwrap_or(0);
                }
            }
        }
    }
    if std::env::var_os("ONEIOS_CAMERA_PRIVATE_VIDEO").as_deref() == Some(std::ffi::OsStr::new("1")) {
        cam_log!("LPV1 static eligible PRIVATE mode mask={private_modes:#05x} (not measured capture)");
    }
    // An old LPV1 host rejects a mask containing an unknown bit as a
    // whole. Keep the original 30/60 subset separately before the new
    // 24 bits, which current hosts merge from the second receipt.
    let normal24 = msg::logical_video_mode_bit(1920, 1080, 24).unwrap_or(0)
        | msg::logical_video_mode_bit(3840, 2160, 24).unwrap_or(0);
    if private_modes & normal24 != 0 {
        if let Some(legacy) = msg::private_video_capability(private_modes & !normal24) {
            let _ = msg::send(channel, &legacy, &[], None);
        }
    }
    if let Some(capability) = msg::private_video_capability(private_modes) {
        let _ = msg::send(channel, &capability, &[], None);
    }
    if let Some(capability) = msg::logical_video_capability_v2(logical_modes) {
        let _ = msg::send(channel, &capability, &[], None);
    }
    let (w, h, fps) = msg::LOGICAL_VIDEO_MODE;
    if msg::logical_video_mode_bit(w, h, fps).is_some_and(|bit| logical_modes & bit != 0) {
        if let Some(capability) = msg::logical_video_capability(u32::from(msg::LOGICAL_VIDEO_REAR_ROLES)) {
            let _ = msg::send(channel, &capability, &[], None);
        }
    }
    let _ = msg::send(
        channel,
        &Msg {
            a: list.len() as u32,
            b: steps,
            c: crate::proto::FIXED_VIDEO_MAP_V1,
            seq: fixed_video_map,
            ..Msg::new(Kind::Cameras)
        },
        &payload,
        None,
    );

    let mut logical_active = false;
    while !QUIT.load(Ordering::Relaxed) {
        let mut wait = [
            libc::pollfd { fd, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: ended.wake.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: two valid pollfd entries.
        let ready = unsafe { libc::poll(wait.as_mut_ptr(), 2, -1) };
        let poll_errno = xh_core::sys::errno();
        let error = ended.take();
        if error != 0 && core.running() {
            logical_active = false;
            core.stop();
            send_state(channel, &core, error);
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
            Some(Kind::StartLogicalPhoto) => {
                let rc = (|| {
                    if message.a != Role::Wide as u32 {
                        return Err(libc::EINVAL);
                    }
                    let index = core.by_role(message.a).ok_or(libc::ENODEV)?;
                    let still = msg::unpack_dims(message.status).ok_or(libc::EINVAL)?;
                    let zoom = u32::try_from(message.seq).map_err(|_| libc::EINVAL)?;
                    core.start_logical_photo_at(index, ((message.b, message.c), still), message.d, zoom)
                })();
                logical_active = rc.is_ok();
                send_state(channel, &core, rc.err().unwrap_or(0));
            }
            Some(Kind::Start) => {
                let still = msg::unpack_dims(message.status).map(|(w, h)| (w as i32, h as i32));
                let fixed = message.seq & msg::START_FLAG_FIXED_FPS != 0;
                let raw = message.seq & msg::START_FLAG_RAW_STILL != 0;
                let exact = message.seq & msg::START_FLAG_EXACT_VIDEO != 0;
                let logical = message.seq & msg::START_FLAG_LOGICAL_VIDEO != 0;
                let private = message.seq & msg::START_FLAG_PRIVATE_VIDEO != 0;
                let rc = match core.by_role(message.a) {
                    Some(_) if message.seq & !msg::START_FLAGS_SUPPORTED != 0 => Err(libc::EINVAL),
                    Some(_) if private && (!logical || !(600..=5000).contains(&message.status)) => Err(libc::EINVAL),
                    Some(_)
                        if logical
                            && (message.seq
                                != (msg::START_FLAG_LOGICAL_VIDEO
                                    | msg::START_FLAG_EXACT_VIDEO
                                    | msg::START_FLAG_FIXED_FPS
                                    | if private { msg::START_FLAG_PRIVATE_VIDEO } else { 0 })
                                || (message.status != 0 && !(600..=5000).contains(&message.status))
                                || message.a != Role::Wide as u32
                                || msg::logical_video_mode_bit(message.b, message.c, message.d).is_none_or(
                                    |bit| (if private { private_modes } else { logical_modes }) & bit == 0,
                                )) =>
                    {
                        Err(libc::EINVAL)
                    }
                    Some(i) if logical => {
                        let (w, h, fps) = (message.b as i32, message.c as i32, message.d as i32);
                        if private {
                            core.start_private_logical_video_at(i, w, h, fps, message.status)
                        } else if message.status == 0 {
                            core.start_logical_video(i, w, h, fps)
                        } else {
                            core.start_logical_video_at(i, w, h, fps, message.status)
                        }
                    }
                    Some(_) if exact && (!fixed || raw || still.is_some()) => Err(libc::EINVAL),
                    Some(i) if exact => core.start_fixed_video(i, message.b as i32, message.c as i32, message.d as i32),
                    Some(i) => core.start_with_raw_still_and_fps(
                        i,
                        message.b as i32,
                        message.c as i32,
                        message.d as i32,
                        still,
                        raw,
                        fixed,
                    ),
                    None => Err(libc::ENODEV),
                };
                logical_active = logical && rc.is_ok();
                send_state(channel, &core, rc.err().unwrap_or(0));
            }
            Some(Kind::Stop) => {
                logical_active = false;
                core.stop();
                send_state(channel, &core, 0);
            }
            Some(Kind::Torch) => {
                let result = core.set_torch(message.a, message.b);
                if let Err(e) = result {
                    cam_log!("torch role {} level {}: {}", message.a, message.b, strerror(e));
                }
                if message.seq != 0 {
                    let reply = Msg { status: result.err().unwrap_or(0) as u32, ..message };
                    let _ = msg::send(channel, &reply, &[], None);
                }
            }
            Some(Kind::Control) => {
                if let Some(ctrl) = crate::msg::CameraControl::from_msg(&message) {
                    if let Err(e) = core.set_control(ctrl) {
                        cam_log!("control {:?}: {}", ctrl, strerror(e));
                        if logical_active && matches!(ctrl, crate::msg::CameraControl::ZoomRatio(_)) {
                            // A host send confirms enqueue only. Stop the logical lane if the HAL
                            // cannot apply its global crop; the guest must not keep displaying
                            // a new FoV on the old zoom. A full socket must not hide revocation.
                            logical_active = false;
                            core.stop();
                            if !send_state(channel, &core, e) {
                                break;
                            }
                        }
                    }
                }
            }
            Some(Kind::Still) => {
                let photo24 = core.logical_photo_running() && core.still_size() == Some((5712, 4284));
                if let Err(e) = core.request_still(message.b as i32, message.c) {
                    cam_log!("still tag {} bias {}mEV: {}", message.c, message.b as i32, strerror(e));
                    if photo24 && terminal_photo24_still_error(e) {
                        // A terminal default-24 shutter failure belongs to the failed session.
                        // Never replay it at 12MP; the peer may negotiate a fresh
                        // geometry only after the strict HAL stop has completed.
                        logical_active = false;
                        core.stop();
                        if !send_state(channel, &core, e) {
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Err(e) = core.shutdown() {
        cam_log!("torch off after stopping capture: {}", strerror(e));
    }
    crate::backend_hal::restore_cameraserver();
    0
}
