// SPDX-License-Identifier: MIT
//! "oneios,camera": the virtio-mmio device that hands the camera helper's frames to the guest driver (drivers/camera,
//! protocol in [`crate::proto`]). Queue 0 takes the guest's commands and answers them at once; queue 1 holds the frame
//! buffers the guest posted: each frame is copied once, from the helper's ring into the guest's buffer, on the
//! bridge's thread. Device tree: /arm-io/camera, compatible "oneios,camera", one window and SPI, as the bridge
//! channel.
use crate::link::{Camera, Event};
use crate::msg::ZOOM_ALL_ROLES;
use crate::pod::Pod;
use crate::proto::{self, *};
use crate::ring::ReadError;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use xh_core::logi;
use xh_core::virtio::{Device, Info, Viov, Virtio};

/// When the guest last changed a camera's zoom (CLOCK_MONOTONIC us, 0: never) and how many times so far (2026-12-11,
/// zm97): a lens switch or a step of the zoom dial. xnuhost's `frame: camera zoom` line measures the display around them
/// (frame_path.rs), the owner's bar being a switch with no display frame late.
pub static ZOOM_AT_US: AtomicU64 = AtomicU64::new(0);
pub static ZOOMS: AtomicU64 = AtomicU64::new(0);

/// A camera's delivery counts: the stream's, and the second camera's of a multi-camera session.
#[derive(Default)]
struct Counts {
    /// handed to the guest
    frames: u64,
    /// made while the guest had no buffer posted
    dropped: u64,
    /// handed out at the guest's post of a buffer ([`CameraDevice::kick`]): a frame (or a still) the helper made while
    /// no buffer was posted, which before waited for the helper's next frame
    at_post: u64,
    /// the copy found the place written again four times over: the guest got an empty buffer
    torn: u64,
    /// the 10 s rate line (`rate_line`): when it began and the counts then
    rate_since: Option<std::time::Instant>,
    rate_at: (u64, u64, u64, u64),
}

/// Whose frame: the stream START started, or the second camera START2 started beside it (2026-12-12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Stream,
    Second,
}

/// The second camera of a multi-camera session (OC_CMD_START2, 2026-12-12): run by the second camera's helper
/// ([`Camera::second`]), its frames between the stream's.
#[derive(Default)]
struct Second {
    role: u32,
    fps: u32,
    counts: Counts,
}

#[derive(Default)]
struct State {
    /// of the stream the guest asked for
    role: u32,
    fps: u32,
    started: bool,
    /// the size START asked (the second camera's EBUSY check before the helper says what it delivers)
    asked: (u32, u32),
    stream: Counts,
    /// the stills the guest asked (OC_CMD_STILL): the last one's tag and when, for the line of its delivery
    still_asked: Option<(u32, std::time::Instant)>,
    /// the second camera, while it runs
    second: Option<Second>,
}

impl State {
    fn counts(&mut self, lane: Lane) -> Option<&mut Counts> {
        match lane {
            Lane::Stream => Some(&mut self.stream),
            Lane::Second => self.second.as_mut().map(|s| &mut s.counts),
        }
    }
}

/// The device model (`cam_state`).
pub struct CameraDevice {
    camera: Arc<Camera>,
    state: RefCell<State>,
    /// a second camera beside the stream (OC_CMD_START2): `ONEIOS_CAMERA_SECOND=1` ([`second_enabled`])
    second_on: bool,
}

pub type CameraVirtio = Virtio<CameraDevice>;

/// Writes a frame's header into the guest's buffer (its picture is there already) and returns the length used: with
/// [`OC_FRAME_META`], the capture result after the picture at [`proto::frame_meta_offset`] when the buffer has room for
/// it (a new guest posts [`OC_FRAME_META_ROOM`] bytes more than its picture room), else the flag is taken off.
fn put_frame(part: &Viov, frame: &mut OcFrame, meta: &OcFrameMeta) -> u32 {
    let at = place_meta(frame, part.len());
    part.write_at(0, frame.as_bytes());
    match at {
        Some(at) => {
            let (block, n) = meta_for_room(meta, part.len() - at);
            part.write_at(at as usize, &block.as_bytes()[..n as usize]);
            at + n
        }
        None => OC_FRAME_DATA + frame.bytes,
    }
}

/// The capture result as it fits `room` bytes ([`place_meta`] leaves at least [`OC_META_BYTES_V1`]): whole, or version
/// 1's part with its size and without the bits of the fields cut off (a buffer posted with less than
/// [`OC_FRAME_META_ROOM`] beyond its picture). The bytes to write.
fn meta_for_room(meta: &OcFrameMeta, room: u32) -> (OcFrameMeta, u32) {
    let whole = (meta.bytes as u32).clamp(OC_META_BYTES_V1, OC_META_BYTES_V2);
    if room >= whole {
        return (*meta, whole);
    }
    let mut v1 = *meta;
    v1.bytes = OC_META_BYTES_V1 as u16;
    v1.known &= !(proto::OC_META_ZOOM | proto::OC_META_PHYSICAL);
    (v1, OC_META_BYTES_V1)
}

/// Where a frame's capture result goes in a buffer of `room` bytes (None: it has none, or no room: the flag is taken
/// off).
fn place_meta(frame: &mut OcFrame, room: u32) -> Option<u32> {
    if frame.format & OC_FRAME_META == 0 {
        return None;
    }
    let at = proto::frame_meta_offset(frame.bytes);
    if u64::from(at) + u64::from(OC_META_BYTES_V1) <= u64::from(room) {
        return Some(at);
    }
    frame.format &= !OC_FRAME_META;
    None
}

impl CameraDevice {
    /// A still the helper made (OC_CMD_STILL, 2026-12-10) into a posted frame buffer, before the stream's frames: false
    /// when there is none, or no buffer is posted (it stays in the ring's still lane for the next frame's turn).
    fn deliver_still(&self, dev: &CameraVirtio) -> bool {
        if !self.camera.has_new_still() {
            return false;
        }
        let mut iov = [Viov::EMPTY; 4];
        let Some((head, n)) = dev.pop(OC_QUEUE_FRAME, &mut iov) else {
            return false;
        };
        let (role, fps) = {
            let s = self.state.borrow();
            (s.role, s.fps)
        };
        let empty = OcFrame { magic: OC_FRAME_MAGIC, role, fps, ..Default::default() };
        let mut frame = empty;
        let mut written = 0;
        let part = &iov[0];
        if n > 0 && part.writable() && part.len() >= OC_FRAME_DATA {
            // SAFETY: as in deliver.
            let picture = unsafe { &mut part.as_mut_slice()[OC_FRAME_DATA as usize..] };
            let mut meta = OcFrameMeta::default();
            match self.camera.still_frame(&mut frame, &mut meta, picture) {
                Ok(()) => {
                    let asked = self.state.borrow_mut().still_asked.take();
                    let tag = proto::frame_still_tag(frame.format);
                    let after = match asked {
                        Some((t, when)) if t == tag => format!(", {} ms after the ask", when.elapsed().as_millis()),
                        _ => String::new(),
                    };
                    let (iso, bias) = proto::exposure_unpack(frame.reserved[1]);
                    logi!(
                        "camera: still {tag} to the guest: {}x{} at {bias} milli-EV, exposure {} us, ISO {iso}, {}{after}",
                        frame.width,
                        frame.height,
                        frame.reserved[0],
                        if frame.format & OC_FRAME_META != 0 { "a capture result from the HAL" } else { "no capture result from the HAL" }
                    );
                }
                Err(e) => {
                    logi!("camera: a still could not be copied: {}", crate::util::strerror(e.errno()));
                    frame = empty;
                }
            }
            written = put_frame(part, &mut frame, &meta);
        }
        dev.push(OC_QUEUE_FRAME, head, written);
        true
    }

    /// Completes one posted frame buffer: with the newest frame, or (status != 0) with only a header.
    fn deliver(&self, dev: &CameraVirtio, status: i32) {
        self.deliver_from(dev, status, false);
    }

    /// [`CameraDevice::deliver`]; `at_post`: called at the guest's post of a buffer ([`CameraDevice::kick`]), where a
    /// frame that finds no buffer is not one the helper made while none was posted (it was counted then) and what goes
    /// out is counted as handed out at the post.
    fn deliver_from(&self, dev: &CameraVirtio, status: i32, at_post: bool) {
        if status == 0 && self.deliver_still(dev) && at_post {
            self.state.borrow_mut().stream.at_post += 1;
        }
        self.deliver_lane(dev, Lane::Stream, status, at_post);
    }

    /// The helper, role and rate of a lane (None: no second camera runs).
    fn lane(&self, lane: Lane) -> Option<(Arc<Camera>, u32, u32)> {
        let s = self.state.borrow();
        match lane {
            Lane::Stream => Some((Arc::clone(&self.camera), s.role, s.fps)),
            Lane::Second => {
                let second = s.second.as_ref()?;
                Some((self.camera.second_if_any()?, second.role, second.fps))
            }
        }
    }

    fn count(&self, lane: Lane, f: impl FnOnce(&mut Counts)) {
        if let Some(c) = self.state.borrow_mut().counts(lane) {
            f(c);
        }
    }

    /// One posted frame buffer completed with the lane's newest frame (or, status != 0, the stream's end: only a
    /// header). The stream's and the second camera's frames go the same way, each counted on its own.
    fn deliver_lane(&self, dev: &CameraVirtio, lane: Lane, status: i32, at_post: bool) {
        let Some((camera, role, fps)) = self.lane(lane) else { return };
        if status == 0 && !camera.has_new_for_role(role) {
            return; // nothing new for the active camera: keep the guest's buffer
        }
        let mut iov = [Viov::EMPTY; 4];
        let Some((head, n)) = dev.pop(OC_QUEUE_FRAME, &mut iov) else {
            if status == 0 && !at_post {
                self.count(lane, |c| c.dropped += 1);
            }
            return;
        };
        if at_post {
            self.count(lane, |c| c.at_post += 1);
        }
        let empty = OcFrame { magic: OC_FRAME_MAGIC, role, fps, ..Default::default() };
        let mut frame = OcFrame { status: status as u32, ..empty };
        let mut written = 0;
        let mut meta = OcFrameMeta::default();
        let part = &iov[0];
        if n > 0 && part.writable() && part.len() >= OC_FRAME_DATA {
            if status == 0 {
                // SAFETY: a writable part of a chain this device holds: the guest keeps off it until it is pushed.
                let picture = unsafe { &mut part.as_mut_slice()[OC_FRAME_DATA as usize..] };
                match camera.frame_for_role(role, &mut frame, &mut meta, picture) {
                    // Written again during the copy, four times over. The transport has no way to put a chain back:
                    // the guest gets it empty and posts it again.
                    Err(ReadError::Again) => {
                        frame = empty;
                        self.count(lane, |c| c.torn += 1);
                    }
                    Err(e) => frame = OcFrame { status: e.errno() as u32, ..empty },
                    Ok(()) => self.count(lane, |c| c.frames += 1),
                }
            }
            written = put_frame(part, &mut frame, &meta);
        }
        dev.push(OC_QUEUE_FRAME, head, written);
        self.rate_line(lane);
    }

    /// Every 10 s of a stream, a lasting line (2026-12-10, zm26-zm28: about one frame a second reached the guest's
    /// camera while the HAL made 30): frames handed to the guest, frames made while it had no buffer posted (it is
    /// slow to give them back), and copies torn by the helper writing the place again (the guest got an empty buffer).
    /// The second camera has a line of its own.
    fn rate_line(&self, lane: Lane) {
        let mut s = self.state.borrow_mut();
        let role = match lane {
            Lane::Stream => s.role,
            Lane::Second => s.second.as_ref().map_or(0, |second| second.role),
        };
        let Some(c) = s.counts(lane) else { return };
        let now = std::time::Instant::now();
        let Some(since) = c.rate_since else {
            (c.rate_since, c.rate_at) = (Some(now), (c.frames, c.dropped, c.torn, c.at_post));
            return;
        };
        let span = now.duration_since(since).as_secs_f64();
        if span < 10.0 {
            return;
        }
        let (frames, dropped, torn, at_post) =
            (c.frames - c.rate_at.0, c.dropped - c.rate_at.1, c.torn - c.rate_at.2, c.at_post - c.rate_at.3);
        (c.rate_since, c.rate_at) = (Some(now), (c.frames, c.dropped, c.torn, c.at_post));
        drop(s);
        if lane == Lane::Second {
            logi!(
                "camera: 10 s (role {role}, the second camera): {frames} frames to the guest ({:.1} fps), {dropped} \
                 made while it had no buffer posted, {at_post} of them handed out at its next post, {torn} torn copies",
                frames as f64 / span
            );
            return;
        }
        let post = if post_deliver() { "" } else { " (ONEIOS_CAMERA_POST_DELIVER=0)" };
        logi!(
            "camera: 10 s (role {role}): {frames} frames to the guest ({:.1} fps), {dropped} made while it had no \
             buffer posted, {at_post} of them handed out at its next post{post}, {torn} torn copies",
            frames as f64 / span
        );
    }

    /// The bridge's events, on its thread.
    fn on_event(&self, dev: &CameraVirtio, event: Event) {
        let started = self.state.borrow().started;
        match event {
            Event::Frame if started => self.deliver(dev, 0),
            Event::State(status) if status != 0 => {
                // the stream ended by itself
                if started {
                    self.deliver(dev, status);
                }
                self.state.borrow_mut().started = false;
            }
            _ => {}
        }
    }

    /// The second camera's helper's events, on its thread: its frames into posted buffers as the stream's; its end is
    /// never handed to the guest as an error frame (the guest's driver would take it for the stream's end): it is said
    /// here and the second camera is marked stopped.
    fn on_second_event(&self, dev: &CameraVirtio, event: Event) {
        let Some(role) = self.state.borrow().second.as_ref().map(|s| s.role) else { return };
        match event {
            Event::Frame => self.deliver_lane(dev, Lane::Second, 0, false),
            Event::State(status) if status != 0 => {
                logi!("camera: second camera (role {role}) ended: {}", crate::util::strerror(status));
                self.state.borrow_mut().second = None;
            }
            _ => {}
        }
    }

    /// Stops the second camera if one runs (STOP2, a START of another role than the wide camera, a reset).
    fn stop_second(&self, why: &str) {
        let Some(second) = self.state.borrow_mut().second.take() else { return };
        if let Some(sibling) = self.camera.second_if_any() {
            let _ = sibling.stop();
        }
        logi!("camera: second camera (role {}) stopped: {why}", second.role);
    }

    /// OC_CMD_START2 (2026-12-12): the second camera beside the running stream; the reply's status.
    fn start_second(&self, request: &OcRequest, size: usize) -> i32 {
        if !self.second_on {
            return libc::ENOTSUP;
        }
        if size < std::mem::size_of::<OcRequest>()
            || request.role != OC_ROLE_FRONT
            || request.width > OC_MAX_WIDTH
            || request.height > OC_MAX_HEIGHT
        {
            return libc::EINVAL;
        }
        let (started, role, asked, fps) = {
            let s = self.state.borrow();
            (s.started, s.role, s.asked, s.fps)
        };
        if !started {
            return libc::EAGAIN;
        }
        if role != OC_ROLE_WIDE {
            return libc::EINVAL;
        }
        // by what the first helper said it delivers; before it said so, by what START asked
        let (bw, bh, bfps) = self.camera.delivering().unwrap_or((asked.0, asked.1, fps));
        if !proto::second_beside(bw, bh, bfps) {
            logi!(
                "camera: second camera: role {} refused (EBUSY): the stream of role {role} is {bw}x{bh} at {bfps} fps",
                request.role
            );
            return libc::EBUSY;
        }
        let (w, h, f, room) = proto::second_cap(request.width, request.height, request.fps, request.room);
        let Some(sibling) = self.camera.second() else { return libc::EIO };
        if let Err(e) = sibling.start_in(request.role, w, h, f, room) {
            logi!("camera: second camera: role {} could not be asked: {}", request.role, crate::util::strerror(e));
            return e;
        }
        logi!(
            "camera: second camera: role {} asked {}x{} at {} fps (capped to {w}x{h} at {f}), beside role {role} at \
             {bw}x{bh} at {bfps} fps",
            request.role,
            request.width,
            request.height,
            request.fps
        );
        let mut s = self.state.borrow_mut();
        match s.second.as_mut() {
            Some(second) if second.role == request.role => second.fps = f,
            _ => s.second = Some(Second { role: request.role, fps: f, counts: Counts::default() }),
        }
        0
    }

    /// The helper a ZOOM or EXPOSURE of `role` goes to: the second camera's for its role, else the stream's.
    fn helper_for(&self, role: u32) -> Arc<Camera> {
        let second = self.state.borrow().second.as_ref().is_some_and(|s| s.role == role && role != 0);
        second.then(|| self.camera.second_if_any()).flatten().unwrap_or_else(|| Arc::clone(&self.camera))
    }

    fn command(&self, request: &OcRequest, size: usize, room: usize) -> (OcReply, usize) {
        let mut reply = OcReply::default();
        let mut written = 8;
        match request.code {
            OC_CMD_INFO => {
                // The helper lists the cameras when it starts; the guest's first question may come before it has.
                let mut list = self.camera.list(OC_MAX_CAMERAS as usize, Duration::ZERO);
                while !list.is_empty() && 8 + list.len() * std::mem::size_of::<OcCamera>() > room {
                    list.pop();
                }
                // An older guest (room 0) holds 1920x1080 at most: it is told of no larger size (oc_fit's shape).
                let guest_room = proto::room(request.room);
                for c in &mut list {
                    (c.max_width, c.max_height) = proto::fit(c.max_width, c.max_height, guest_room);
                }
                reply.count = list.len() as u32;
                reply.cameras[..list.len()].copy_from_slice(&list);
                written = 8 + list.len() * std::mem::size_of::<OcCamera>();
            }
            OC_CMD_START => {
                if size < std::mem::size_of::<OcRequest>()
                    || request.width > OC_MAX_WIDTH
                    || request.height > OC_MAX_HEIGHT
                {
                    reply.status = libc::EINVAL as u32;
                } else {
                    // the second camera runs beside the wide camera only: another camera's stream stops it first (the
                    // first helper may open the camera the second one holds)
                    if request.role != OC_ROLE_WIDE && self.state.borrow().second.is_some() {
                        self.stop_second(&format!("the stream changed to role {}", request.role));
                    }
                    let fps = if request.fps != 0 { request.fps } else { 30 };
                    // the helper picks no picture larger than the guest's frame buffers (an older guest's: 1920x1080)
                    let guest_room = proto::room(request.room);
                    // a still stream beside it for the guest's photograph (0x0 from an older guest: none)
                    let still = (request.still_width.min(OC_MAX_WIDTH), request.still_height.min(OC_MAX_HEIGHT));
                    let rc = self.camera.start_with_still(
                        request.role,
                        request.width,
                        request.height,
                        fps,
                        guest_room,
                        still,
                    );
                    reply.status = rc.err().unwrap_or(0) as u32;
                    let mut s = self.state.borrow_mut();
                    (s.role, s.fps, s.started) = (request.role, fps, reply.status == 0);
                    s.asked = (request.width, request.height);
                    s.stream.rate_since = None;
                }
            }
            OC_CMD_STOP => {
                self.state.borrow_mut().started = false;
                reply.status = self.camera.stop().err().unwrap_or(0) as u32;
            }
            OC_CMD_START2 => reply.status = self.start_second(request, size) as u32,
            OC_CMD_STOP2 => {
                self.stop_second("STOP2");
                reply.status = 0;
            }
            OC_CMD_TORCH => {
                let level = request.width.min(1000);
                reply.status = self.camera.set_torch(request.role, level).err().unwrap_or(0) as u32;
            }
            OC_CMD_ZOOM => {
                let ratio = request.width;
                reply.status = if (ONEIOS_CAMERA_ZOOM_MIN..=ONEIOS_CAMERA_ZOOM_MAX).contains(&ratio)
                    && request.role <= OC_ROLE_OTHER
                {
                    self.helper_for(request.role).set_zoom(request.role, ratio).err().unwrap_or(0) as u32
                } else {
                    libc::EINVAL as u32
                };
                if reply.status == 0 {
                    ZOOMS.fetch_add(1, Ordering::Relaxed);
                    ZOOM_AT_US.store(crate::util::monotonic_ns() / 1000, Ordering::Relaxed);
                }
            }
            OC_CMD_EXPOSURE => {
                let bias = request.width as i32;
                reply.status = if (OC_EXPOSURE_BIAS_MIN..=OC_EXPOSURE_BIAS_MAX).contains(&bias)
                    && (1..=OC_EXPOSURE_FRAMES_MAX).contains(&request.height)
                    && request.role <= OC_ROLE_OTHER
                {
                    self.helper_for(request.role).set_exposure(request.role, bias, request.height).err().unwrap_or(0)
                        as u32
                } else {
                    libc::EINVAL as u32
                };
            }
            OC_CMD_STILL => {
                let bias = request.width as i32;
                reply.status = if (OC_EXPOSURE_BIAS_MIN..=OC_EXPOSURE_BIAS_MAX).contains(&bias)
                    && (1..=OC_STILL_TAG_MAX).contains(&request.height)
                    && request.role <= OC_ROLE_OTHER
                {
                    let rc = self.camera.request_still(request.role, bias, request.height);
                    if rc.is_ok() {
                        self.state.borrow_mut().still_asked = Some((request.height, std::time::Instant::now()));
                    }
                    rc.err().unwrap_or(0) as u32
                } else {
                    libc::EINVAL as u32
                };
            }
            _ => reply.status = libc::ENOTSUP as u32,
        }
        (reply, written)
    }

    /// Frames handed to the guest, and frames made while it had no buffer posted.
    pub fn counts(&self) -> (u64, u64) {
        let s = self.state.borrow();
        (s.stream.frames, s.stream.dropped)
    }

    /// The second camera's frames handed to the guest, and those made while it had no buffer posted (0, 0: none
    /// runs).
    pub fn second_counts(&self) -> (u64, u64) {
        let s = self.state.borrow();
        s.second.as_ref().map_or((0, 0), |second| (second.counts.frames, second.counts.dropped))
    }
}

/// `ONEIOS_CAMERA_POST_DELIVER=0` (xnuhost's environment): a buffer the guest posts waits for the helper's next frame,
/// as before 2026-12-11. Default on: see [`CameraDevice::kick`].
fn post_deliver() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("ONEIOS_CAMERA_POST_DELIVER").map_or(true, |v| v.trim() != "0"))
}

impl Device for CameraDevice {
    /// The guest posted frame buffers (2026-12-11, zm111-zm115: 10-122 frames in 10 s were made while the guest had no
    /// buffer posted, and the hub's gaps were spent in its reads, `a gap of 257 ms ... (the sensor's own 100.0 ms) 255
    /// ms in the reads`). The frame the helper made while none was posted waited in the ring for the helper's next
    /// one, up to a frame time (33 ms) later, and was then passed over. Now the newest frame not handed out yet (and a
    /// still waiting in the still lane) goes into the buffer at once: the guest's poll, which posts its older buffers
    /// back, finds it in the same pass. Nothing new: nothing is done (one look at the ring's newest sequence).
    fn kick(&self, dev: &CameraVirtio, queue: u32) {
        if queue != OC_QUEUE_FRAME || !post_deliver() {
            return;
        }
        let (started, second) = {
            let s = self.state.borrow();
            (s.started, s.second.is_some())
        };
        // the stream first, then the second camera (2026-12-12)
        if started {
            self.deliver_from(dev, 0, true);
        }
        if second {
            self.deliver_lane(dev, Lane::Second, 0, true);
        }
    }

    fn handle(&self, _dev: &CameraVirtio, queue: u32, _head: u16, iov: &[Viov]) -> Option<u32> {
        if queue != OC_QUEUE_CONTROL {
            return Some(0);
        }
        let mut request = [0u8; std::mem::size_of::<OcRequest>()];
        let mut size = 0;
        let mut out: Option<&Viov> = None;
        for part in iov {
            if part.writable() {
                out = out.or(Some(part));
                continue;
            }
            size += part.read_at(0, &mut request[size..]);
        }
        let out = match out {
            Some(out) if out.len() >= 8 && size >= 4 => out,
            _ => return Some(0),
        };
        let (reply, written) = self.command(&OcRequest::read_from(&request), size, out.len() as usize);
        out.write_at(0, &reply.as_bytes()[..written]);
        Some(written as u32)
    }

    fn config_read(&self, _dev: &CameraVirtio, offset: u32, _size: u32) -> u32 {
        match offset {
            OC_CONFIG_VERSION => OC_PROTO_VERSION,
            // the largest picture this host delivers: the guest sizes its frame buffers from it
            OC_CONFIG_FRAME_BYTES => crate::meta::frame_limit_bytes().clamp(OC_FRAME_BYTES_LEGACY, OC_FRAME_BYTES_MAX),
            _ => 0,
        }
    }

    fn reset(&self, _dev: &CameraVirtio) {
        self.stop_second("the guest reset the device");
        if let Some(sibling) = self.camera.second_if_any() {
            let _ = sibling.set_zoom(ZOOM_ALL_ROLES, 0);
        }
        let mut s = self.state.borrow_mut();
        let _ = self.camera.set_torch(0, 0); // never leave the flashlight on across a guest reset
        let _ = self.camera.set_zoom(ZOOM_ALL_ROLES, 0); // a new guest starts at each camera's own zoom
        if s.started {
            let _ = self.camera.stop(); // a guest that restarts leaves no camera open
        }
        s.started = false;
    }
}

/// Whether this host runs a second camera beside the stream (OC_CMD_START2, 2026-12-12): `ONEIOS_CAMERA_SECOND=1` in
/// xnuhost's environment (the galaxy-s25-ultra host row's word, xnuhost's `camera-second=`); anything else or unset:
/// off (START2 is ENOTSUP), so every other phone stays as it is.
pub fn second_enabled() -> bool {
    std::env::var("ONEIOS_CAMERA_SECOND").is_ok_and(|v| v.trim() == "1")
}

/// The device on xnuhost's transport (`br_camera_create`), at `base` with interrupt `spi`, fed by `camera`. None
/// without a camera bridge, or when its window cannot be had. The second camera's switch is read here, once
/// ([`second_enabled`]).
pub fn create(base: u64, spi: u32, camera: Option<Arc<Camera>>) -> Option<Arc<CameraVirtio>> {
    create_with(base, spi, camera, second_enabled())
}

/// [`create`] with the second camera's switch given (`second`: OC_CMD_START2 is taken).
pub fn create_with(base: u64, spi: u32, camera: Option<Arc<Camera>>, second: bool) -> Option<Arc<CameraVirtio>> {
    let camera = camera?;
    let info = Info { device_id: OC_VIRTIO_DEVICE_ID, features: 0, nqueues: 2, manual: 1 << OC_QUEUE_FRAME };
    let device = CameraDevice { camera: Arc::clone(&camera), state: RefCell::new(State::default()), second_on: second };
    let dev = Virtio::create(base, spi, info, device, "camera").ok()?;
    // Weak: the bridge's listener must not keep the device alive (the device holds the bridge).
    let weak: Weak<CameraVirtio> = Arc::downgrade(&dev);
    camera.listen(Some(Arc::new(move |event| {
        if let Some(dev) = weak.upgrade() {
            let guard = dev.lock();
            guard.on_event(&dev, event);
        }
    })));
    // the second camera's helper, whenever it is started (Camera::second)
    let weak: Weak<CameraVirtio> = Arc::downgrade(&dev);
    camera.listen_second(Some(Arc::new(move |event| {
        if let Some(dev) = weak.upgrade() {
            let guard = dev.lock();
            guard.on_second_event(&dev, event);
        }
    })));
    Some(dev)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_capture_result_only_where_it_fits() {
        let f =
            OcFrame { magic: OC_FRAME_MAGIC, bytes: 2970, format: OC_FMT_NV12 | OC_FRAME_META, ..Default::default() };
        let at = OC_FRAME_DATA + 2976;
        // a new guest's buffer (the picture room and OC_FRAME_META_ROOM): after the picture, 8-aligned
        let mut g = f;
        assert_eq!(place_meta(&mut g, OC_FRAME_DATA + 2970 + OC_FRAME_META_ROOM), Some(at));
        assert!(g.format & OC_FRAME_META != 0);
        assert_eq!(place_meta(&mut g, at + OC_META_BYTES_V1), Some(at));
        // version 2's zoom and physical camera go whole where they fit, else version 1's part without their bits
        let mut m = OcFrameMeta::new();
        (m.known, m.zoom_milli, m.physical, m.sensitivity) =
            (OC_META_ZOOM | OC_META_PHYSICAL | OC_META_SENSITIVITY, 4300, 6, 100);
        assert_eq!(meta_for_room(&m, OC_FRAME_META_ROOM), (m, OC_META_BYTES_V2));
        let (v1, n) = meta_for_room(&m, OC_META_BYTES_V2 - 1);
        assert_eq!((n, v1.bytes, v1.known, v1.sensitivity), (OC_META_BYTES_V1, 72, OC_META_SENSITIVITY, 100));
        let old = OcFrameMeta { bytes: OC_META_BYTES_V1 as u16, ..m }; // an older helper's block through the ring
        assert_eq!(meta_for_room(&old, OC_FRAME_META_ROOM).1, OC_META_BYTES_V1);
        // an older guest's buffer of the picture's size: no block, no flag
        let mut g = f;
        assert_eq!(place_meta(&mut g, at + OC_META_BYTES_V1 - 1), None);
        assert_eq!(g.format, OC_FMT_NV12);
        // none from the helper
        let mut g = OcFrame { format: OC_FMT_NV12, ..f };
        assert_eq!(place_meta(&mut g, OC_BUFFER_BYTES + OC_FRAME_META_ROOM), None);
        // a still keeps its tag
        let mut g = OcFrame { format: still_format(OC_FMT_NV12, 9) | OC_FRAME_META, ..f };
        assert_eq!(place_meta(&mut g, 4), None);
        assert_eq!((frame_still_tag(g.format), g.format & OC_FRAME_META), (9, 0));
    }
}
