// SPDX-License-Identifier: MIT
//! Host tests of the camera bridge's processes and device (test_camera.c's test_helper and test_device): the real
//! helper process (built for the host: the test back end) through xnuhost's end of it ([`onecamera::link`]), and the
//! `oneios,camera` virtio device on xh-core's transport against a guest of plain memory. No phone, no Android, no
//! Apple files. (The ring, conversion, PNG, metadata and core tests are the library's own unit tests.)
use onecamera::core::is_test_picture;
use onecamera::link::{Camera, Event};
use onecamera::pod::Pod;
use onecamera::proto::*;
use onecamera::ring::ReadError;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use xh_core::mmio::MmioDevice;
use xh_core::virtio::testing::{self, Driver, GuestRam, RING_BYTES};

const HELPER: &str = env!("CARGO_BIN_EXE_oneios-camera");

fn nap(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// The bridge's events, counted: frames, states, the last state's status.
#[derive(Default)]
struct Events {
    seen: Mutex<(u32, u32, i32)>,
    changed: Condvar,
}

impl Events {
    fn listen(camera: &Camera) -> Arc<Events> {
        let events = Arc::new(Events::default());
        let e = Arc::clone(&events);
        camera.listen(Some(Arc::new(move |event| {
            let mut seen = e.seen.lock().unwrap();
            match event {
                Event::Frame => seen.0 += 1,
                Event::State(status) => {
                    seen.1 += 1;
                    seen.2 = status;
                }
            }
            e.changed.notify_all();
        })));
        events
    }

    /// Waits (5 s at most) until `count` state events came; the last one's status.
    fn state(&self, count: u32) -> Option<i32> {
        let seen = self.seen.lock().unwrap();
        let (seen, _) = self.changed.wait_timeout_while(seen, Duration::from_secs(5), |s| s.1 < count).unwrap();
        (seen.1 >= count).then_some(seen.2)
    }

    fn frames(&self) -> u32 {
        self.seen.lock().unwrap().0
    }

    fn states(&self) -> u32 {
        self.seen.lock().unwrap().1
    }
}

/// Reads frames until `f` is the newest (5 s at most).
fn next_frame(camera: &Camera, f: &mut OcFrame, picture: &mut [u8]) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if camera.frame(f, picture).is_ok() {
            return true;
        }
        nap(1);
    }
    false
}

#[test]
fn helper_process() {
    let mut picture = vec![0u8; OC_FRAME_BYTES_MAX as usize];
    let mut f = OcFrame::default();
    assert!(Camera::helper("/nonexistent/oneios-camera", Some("test")).is_none());
    let camera = Camera::helper(HELPER, Some("test")).expect("the helper starts");
    let events = Events::listen(&camera);
    let list = camera.list(OC_MAX_CAMERAS as usize, Duration::from_secs(5));
    assert_eq!(list.len(), 5);
    assert!(list[0].role == OC_ROLE_WIDE && list[1].role == OC_ROLE_FRONT && list[1].facing == OC_FACING_FRONT as u32);
    assert!(list[2].role == OC_ROLE_ULTRAWIDE && list[3].role == OC_ROLE_TELE3 && list[4].role == OC_ROLE_TELE5);
    assert!(list[0].max_width == 1920 && list[0].max_height == 1080 && list[0].max_fps == 60);
    assert_eq!(camera.frame(&mut f, &mut picture), Err(ReadError::Again));
    // Start: the state event, then frames with their notes.
    assert_eq!(camera.start(OC_ROLE_ULTRAWIDE, 640, 480, 60), Ok(()));
    assert_eq!(events.state(1), Some(0));
    let (mut got, mut good, mut sequence) = (0, 0, 0);
    for _ in 0..4000 {
        if got == 20 {
            break;
        }
        if camera.frame(&mut f, &mut picture).is_err() {
            nap(1);
            continue;
        }
        got += 1;
        if f.sequence > sequence
            && f.width == 640
            && f.height == 480
            && f.role == OC_ROLE_ULTRAWIDE
            && f.fps == 60
            && is_test_picture(&f, &picture)
        {
            good += 1;
        }
        sequence = f.sequence;
    }
    assert_eq!((got, good), (20, 20));
    assert!(events.frames() >= 20);
    // Too small a buffer, or nothing new: never a short copy.
    assert!(camera.frame(&mut f, &mut picture[..10]).is_err());
    // Stop: its state event, and no more frames.
    assert_eq!(camera.stop(), Ok(()));
    assert_eq!(events.state(2), Some(0));
    while camera.frame(&mut f, &mut picture).is_ok() {
        sequence = f.sequence;
    }
    nap(80);
    assert_eq!(camera.frame(&mut f, &mut picture), Err(ReadError::Again));
    // A camera that is not there: the error comes as a state event.
    assert_eq!(camera.start(OC_ROLE_OTHER, 640, 480, 30), Ok(()));
    assert_eq!(events.state(3), Some(libc::ENODEV));
    // A start after a stop does not hand out the old run's last frame.
    assert_eq!(camera.start(OC_ROLE_WIDE, 320, 240, 30), Ok(()));
    assert_eq!(events.state(4), Some(0));
    assert!(next_frame(&camera, &mut f, &mut picture));
    assert!(f.sequence > sequence && f.width == 320 && f.role == OC_ROLE_WIDE);
    drop(camera); // with the camera running: the helper stops it and exits

    // A helper that dies: the bridge says so and stays usable (no frames).
    let camera = Camera::helper(HELPER, Some("test")).expect("the helper starts");
    let events = Events::listen(&camera);
    assert_eq!(camera.list(OC_MAX_CAMERAS as usize, Duration::from_secs(5)).len(), 5);
    let states = events.states();
    // SAFETY: kill(2) of our own child.
    assert_eq!(unsafe { libc::kill(camera.pid(), libc::SIGKILL) }, 0);
    assert_eq!(events.state(states + 1), Some(libc::EPIPE));
    assert_eq!(camera.start(OC_ROLE_WIDE, 320, 240, 30), Err(libc::EPIPE));
    assert_eq!(camera.frame(&mut f, &mut picture), Err(ReadError::Again));
}

// ---- the virtio device against a guest of plain memory ----------------------------------------------------------
const QN: u16 = 16;

struct Guest {
    driver: Driver,
    _rings: GuestRam,
    io: GuestRam, // request at 0, reply at 0x100
}

impl Guest {
    fn command(&mut self, request: &OcRequest) -> (Option<u32>, OcReply) {
        self.io.write(0, request.as_bytes());
        self.io.fill(0x100, 0xee, std::mem::size_of::<OcReply>());
        let parts = [(self.io.pa(0), 32, false), (self.io.pa(0x100), std::mem::size_of::<OcReply>() as u32, true)];
        self.driver.post(OC_QUEUE_CONTROL, &parts);
        let len = self.driver.reap(OC_QUEUE_CONTROL).map(|(_, len)| len);
        (len, OcReply::read_from(&self.io.read(0x100, std::mem::size_of::<OcReply>())))
    }

    fn post_frame(&mut self, pa: u64, len: u32) {
        self.driver.post(OC_QUEUE_FRAME, &[(pa, len, true)]);
    }

    /// The next frame buffer the device returned (5 s at most): its guest address and length.
    fn wait_frame(&mut self) -> Option<(u64, u32)> {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Some((id, len)) = self.driver.reap(OC_QUEUE_FRAME) {
                return Some((self.driver.desc_addr(OC_QUEUE_FRAME, id % u32::from(QN)), len));
            }
            nap(1);
        }
        None
    }
}

fn frame_at(pa: u64) -> OcFrame {
    let mut f = OcFrame::default();
    // SAFETY: a guest buffer of this test's (identity RAM), at least 64 bytes.
    unsafe { std::ptr::copy_nonoverlapping(pa as *const u8, f.as_bytes_mut().as_mut_ptr(), 64) };
    f
}

fn bytes_at(pa: u64, len: usize) -> &'static [u8] {
    // SAFETY: a guest buffer of this test's (identity RAM) that lives to the end of the test.
    unsafe { std::slice::from_raw_parts(pa as *const u8, len) }
}

#[test]
fn virtio_device() {
    testing::install();
    let camera = Arc::new(Camera::helper(HELPER, Some("test")).expect("the helper starts"));
    assert!(onecamera::virtio_camera::create(0x0a00_0000, 40, None).is_none());
    assert_eq!(camera.list(OC_MAX_CAMERAS as usize, Duration::from_secs(5)).len(), 5);
    let dev = onecamera::virtio_camera::create(0x0a00_0000, 40, Some(Arc::clone(&camera))).expect("the device");
    assert_eq!(dev.mmio_read(0x08, 4), u64::from(OC_VIRTIO_DEVICE_ID));
    assert_eq!(dev.mmio_read(0x100, 4), u64::from(OC_PROTO_VERSION));
    // ONEIOS_CAMERA_FRAME unset: this host delivers 1920x1080 at most, and says so
    assert_eq!(dev.mmio_read(0x100 + u64::from(OC_CONFIG_FRAME_BYTES), 4), u64::from(OC_FRAME_BYTES_LEGACY));
    assert_eq!(dev.mmio_read(0x108, 4), 0);
    let rings = GuestRam::new(2 * RING_BYTES as usize);
    let driver = Driver::up(dev.clone() as Arc<dyn MmioDevice>, 0, 2, QN, rings.pa(0)).expect("the guest's driver");
    let mut g = Guest { driver, _rings: rings, io: GuestRam::new(0x1000) };
    let buffers = GuestRam::new(3 * OC_BUFFER_BYTES as usize + 0x1000);
    let buffer = |i: usize| buffers.pa(i * OC_BUFFER_BYTES as usize);
    let small = buffers.pa(3 * OC_BUFFER_BYTES as usize);

    let (len, reply) = g.command(&OcRequest { code: OC_CMD_INFO, ..Default::default() });
    assert!(len == Some(8 + 5 * 32) && reply.status == 0 && reply.count == 5);
    assert!(reply.cameras[1].role == OC_ROLE_FRONT && reply.cameras[4].role == OC_ROLE_TELE5);
    assert_eq!(reply.cameras[0].max_width, 1920);
    let (len, reply) = g.command(&OcRequest { code: 99, ..Default::default() });
    assert!(len == Some(8) && reply.status == libc::ENOTSUP as u32);
    let start =
        |role, width, height, fps| OcRequest { code: OC_CMD_START, role, width, height, fps, ..Default::default() };
    let (len, reply) = g.command(&start(OC_ROLE_WIDE, OC_MAX_WIDTH + 2, 3000, 0));
    assert!(len == Some(8) && reply.status == libc::EINVAL as u32);

    // Start with three buffers posted: frames arrive in them, in order, each the test picture.
    for i in 0..3 {
        g.post_frame(buffer(i), OC_BUFFER_BYTES);
    }
    let (len, reply) = g.command(&start(OC_ROLE_TELE3, 1280, 720, 30));
    assert!(len == Some(8) && reply.status == 0);
    let (mut good, mut sequence) = (0, 0);
    for _ in 0..10 {
        let Some((pa, n)) = g.wait_frame() else { break };
        if n < OC_FRAME_DATA {
            break;
        }
        let f = frame_at(pa);
        let picture = bytes_at(pa + u64::from(OC_FRAME_DATA), f.bytes.min(OC_FRAME_BYTES_MAX) as usize);
        if f.magic == OC_FRAME_MAGIC
            && f.status == 0
            && f.sequence > sequence
            && f.width == 1280
            && f.height == 720
            && f.stride == 1280
            && f.format == OC_FMT_NV12
            && f.bytes == 1280 * 720 * 3 / 2
            && n == OC_FRAME_DATA + f.bytes
            && f.role == OC_ROLE_TELE3
            && f.fps == 30
            && f.timestamp_ns != 0
            && is_test_picture(&f, picture)
        {
            good += 1;
        }
        sequence = f.sequence;
        g.post_frame(pa, OC_BUFFER_BYTES); // the guest gives the buffer back
    }
    assert_eq!(good, 10);
    // A buffer too small for a picture comes back with the error, not a cut picture.
    for _ in 0..3 {
        g.wait_frame();
    }
    buffers.fill(3 * OC_BUFFER_BYTES as usize, 0, 100);
    g.post_frame(small, 100);
    assert_eq!(g.wait_frame().map(|w| w.1), Some(OC_FRAME_DATA));
    let f = frame_at(small);
    assert!(f.magic == OC_FRAME_MAGIC && f.status == libc::EMSGSIZE as u32 && f.bytes == 0);
    assert_eq!(bytes_at(small + 64, 1)[0], 0);
    // Stop: buffers posted afterwards stay with the device.
    let (len, reply) = g.command(&OcRequest { code: OC_CMD_STOP, ..Default::default() });
    assert!(len == Some(8) && reply.status == 0);
    nap(150);
    while g.driver.reap(OC_QUEUE_FRAME).is_some() {}
    g.post_frame(buffer(0), OC_BUFFER_BYTES);
    nap(150);
    assert!(g.driver.reap(OC_QUEUE_FRAME).is_none());
    // A camera that is not there: the posted buffer comes back with the errno.
    let (len, reply) = g.command(&start(OC_ROLE_OTHER, 640, 480, 0));
    assert!(len == Some(8) && reply.status == 0);
    assert_eq!(g.wait_frame().map(|w| w.1), Some(OC_FRAME_DATA));
    let f = frame_at(buffer(0));
    assert!(f.status == libc::ENODEV as u32 && f.bytes == 0);
    // Switching cameras directly without an intermediate stop yields only the new camera's frames.
    g.post_frame(buffer(1), OC_BUFFER_BYTES);
    let (len, reply) = g.command(&start(OC_ROLE_FRONT, 640, 480, 60));
    assert!(len == Some(8) && reply.status == 0);
    let (pa, n) = g.wait_frame().expect("front frame arrives");
    assert!(n > OC_FRAME_DATA);
    assert_eq!(frame_at(pa).role, OC_ROLE_FRONT);
    g.post_frame(buffer(1), OC_BUFFER_BYTES);
    let (len, reply) = g.command(&start(OC_ROLE_WIDE, 640, 480, 60));
    assert!(len == Some(8) && reply.status == 0);
    let (pa, n) = g.wait_frame().expect("wide frame arrives after camera switch");
    assert!(n > OC_FRAME_DATA);
    assert_eq!(frame_at(pa).role, OC_ROLE_WIDE);
    // Torch control over Queue 0 (on, off, and reset cleanup).
    let (len, reply) =
        g.command(&OcRequest { code: OC_CMD_TORCH, role: OC_ROLE_WIDE, width: 750, ..Default::default() });
    assert!(len == Some(8) && reply.status == 0);
    let (len, reply) = g.command(&OcRequest { code: OC_CMD_TORCH, role: 0, width: 0, ..Default::default() });
    assert!(len == Some(8) && reply.status == 0);
    // Zoom over Queue 0: a ratio x1000 for the running camera (role 0) or a role, whether or not it streams; outside
    // 100..=100000 or a value that is not a role: EINVAL. The wide stream keeps running (no restart).
    for (role, ratio, status) in [
        (0, 3000, 0),
        (OC_ROLE_WIDE, 600, 0),
        (OC_ROLE_TELE5, 5000, 0),
        (OC_ROLE_WIDE, 99, libc::EINVAL),
        (OC_ROLE_WIDE, 100_001, libc::EINVAL),
        (OC_ROLE_OTHER + 1, 1000, libc::EINVAL),
    ] {
        let (len, reply) = g.command(&OcRequest { code: OC_CMD_ZOOM, role, width: ratio, ..Default::default() });
        assert!(len == Some(8) && reply.status == status as u32, "zoom {role} {ratio}: {}", reply.status);
    }
    g.post_frame(buffer(1), OC_BUFFER_BYTES);
    let (pa, n) = g.wait_frame().expect("wide frames go on after the zoom");
    assert!(n > OC_FRAME_DATA && frame_at(pa).role == OC_ROLE_WIDE);
    // A buffer posted while a frame made with none posted waits in the ring is filled at the post (the device's kick,
    // 2026-12-11), not at the helper's next frame: it is back before the post returns.
    nap(100);
    g.post_frame(buffer(2), OC_BUFFER_BYTES);
    let (id, n) = g.driver.reap(OC_QUEUE_FRAME).expect("the waiting frame goes into the buffer at its post");
    let pa = g.driver.desc_addr(OC_QUEUE_FRAME, id % u32::from(QN));
    assert!(n > OC_FRAME_DATA && frame_at(pa).role == OC_ROLE_WIDE && frame_at(pa).status == 0);
    // A guest that resets the device with the camera on: the camera is stopped.
    g.driver.write(0x70, 0);
    nap(150);
    let mut none = OcFrame::default();
    let mut picture = vec![0u8; OC_FRAME_BYTES_MAX as usize];
    while camera.frame(&mut none, &mut picture).is_ok() {}
    nap(100);
    assert_eq!(camera.frame(&mut none, &mut picture), Err(ReadError::Again));
    camera.close(); // the device keeps its Arc; the helper goes with its socket
}

/// Closes the helpers when dropped (a test's end, or its panic): their frames go into guest buffers of the test.
struct CloseOnDrop(Arc<Camera>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Two cameras at once (2026-12-12, a multi-camera session: OC_CMD_START2): the stream's wide camera and the second
/// camera's front one, each from its own helper process, through the one frame queue, each frame with its role and a
/// sequence of its own; STOP2 leaves the stream running; START2 is refused with the switch off, without a stream, for
/// another pair and beside a stream too fast for it.
#[test]
fn second_camera() {
    testing::install();
    let camera = Arc::new(Camera::helper(HELPER, Some("test")).expect("the helper starts"));
    assert_eq!(camera.list(OC_MAX_CAMERAS as usize, Duration::from_secs(5)).len(), 5);
    let start2 =
        |role, width, height, fps| OcRequest { code: OC_CMD_START2, role, width, height, fps, ..Default::default() };
    let start =
        |role, width, height, fps| OcRequest { code: OC_CMD_START, role, width, height, fps, ..Default::default() };

    // The switch off (every phone but the S25 Ultra): ENOTSUP, whatever runs.
    {
        let off = onecamera::virtio_camera::create_with(0x0a10_0000, 41, Some(Arc::clone(&camera)), false)
            .expect("the device");
        let rings = GuestRam::new(2 * RING_BYTES as usize);
        let driver = Driver::up(off.clone() as Arc<dyn MmioDevice>, 0, 2, QN, rings.pa(0)).expect("the driver");
        let mut g = Guest { driver, _rings: rings, io: GuestRam::new(0x1000) };
        let (len, reply) = g.command(&start2(OC_ROLE_FRONT, 640, 480, 30));
        assert!(len == Some(8) && reply.status == libc::ENOTSUP as u32, "{}", reply.status);
        assert!(camera.second_if_any().is_none(), "no second helper is started with the switch off");
    }

    let dev = onecamera::virtio_camera::create_with(0x0a20_0000, 42, Some(Arc::clone(&camera)), true).expect("on");
    let rings = GuestRam::new(2 * RING_BYTES as usize);
    let driver = Driver::up(dev.clone() as Arc<dyn MmioDevice>, 0, 2, QN, rings.pa(0)).expect("the guest's driver");
    let mut g = Guest { driver, _rings: rings, io: GuestRam::new(0x1000) };
    let status = |g: &mut Guest, r: &OcRequest| {
        let (len, reply) = g.command(r);
        assert_eq!(len, Some(8));
        reply.status as i32
    };
    // No stream: EAGAIN. Another pair, or sizes beyond the transport's: EINVAL.
    assert_eq!(status(&mut g, &start2(OC_ROLE_FRONT, 640, 480, 30)), libc::EAGAIN);
    assert_eq!(status(&mut g, &start2(OC_ROLE_ULTRAWIDE, 640, 480, 30)), libc::EINVAL);
    assert_eq!(status(&mut g, &start2(OC_ROLE_FRONT, OC_MAX_WIDTH + 2, 480, 30)), libc::EINVAL);
    assert_eq!(status(&mut g, &start(OC_ROLE_TELE3, 640, 480, 30)), 0);
    assert_eq!(status(&mut g, &start2(OC_ROLE_FRONT, 640, 480, 30)), libc::EINVAL, "only beside the wide camera");
    // Beside a stream faster than OC_SECOND_FPS: EBUSY.
    assert_eq!(status(&mut g, &start(OC_ROLE_WIDE, 640, 480, 60)), 0);
    assert_eq!(status(&mut g, &start2(OC_ROLE_FRONT, 640, 480, 30)), libc::EBUSY);
    assert!(camera.second_if_any().is_none());

    // The wide stream and the front camera beside it.
    let buffers = GuestRam::new(4 * OC_BUFFER_BYTES as usize);
    let buffer = |i: usize| buffers.pa(i * OC_BUFFER_BYTES as usize);
    // the helpers stop writing into the guest buffers before they go, also when an assertion fails
    let _closed = CloseOnDrop(Arc::clone(&camera));
    for i in 0..4 {
        g.post_frame(buffer(i), OC_BUFFER_BYTES);
    }
    assert_eq!(status(&mut g, &start(OC_ROLE_WIDE, 640, 480, 30)), 0);
    assert_eq!(status(&mut g, &start2(OC_ROLE_FRONT, 320, 240, 0)), 0);
    let second = camera.second_if_any().expect("the second camera's helper");
    assert_ne!(second.pid(), camera.pid());
    let (mut wide, mut front, mut order) = ((0, 0u64), (0, 0u64), Vec::new());
    for _ in 0..400 {
        if wide.0 >= 8 && front.0 >= 8 {
            break;
        }
        let Some((pa, n)) = g.wait_frame() else { break };
        let f = frame_at(pa);
        assert!(f.magic == OC_FRAME_MAGIC && f.status == 0 && n > OC_FRAME_DATA, "status {}", f.status);
        let picture = bytes_at(pa + u64::from(OC_FRAME_DATA), f.bytes.min(OC_FRAME_BYTES_MAX) as usize);
        assert!(is_test_picture(&f, picture));
        if f.role == OC_ROLE_WIDE && f.fps == 60 && wide.0 == 0 {
            // the 60 fps run's last frame, made before the helper took the restart (a race of any restart)
            g.post_frame(pa, OC_BUFFER_BYTES);
            continue;
        }
        let lane = match f.role {
            OC_ROLE_WIDE => {
                assert!(f.width == 640 && f.height == 480 && f.fps == 30);
                &mut wide
            }
            OC_ROLE_FRONT => {
                assert!(f.width == 320 && f.height == 240 && f.fps == 30, "the second camera at 0 fps asks 30");
                &mut front
            }
            role => panic!("a frame of role {role}"),
        };
        assert!(f.sequence > lane.1, "each camera's sequence goes up: {} after {}", f.sequence, lane.1);
        *lane = (lane.0 + 1, f.sequence);
        order.push(f.role);
        g.post_frame(pa, OC_BUFFER_BYTES);
    }
    assert!(wide.0 >= 8 && front.0 >= 8, "frames of both cameras: {} wide, {} front", wide.0, front.0);
    assert!(order.windows(2).any(|w| w[0] != w[1]), "interleaved: {order:?}");
    assert!(dev.lock().second_counts().0 >= 8);
    // A zoom of the front camera goes to the second camera's helper; the stream goes on.
    let zoom = OcRequest { code: OC_CMD_ZOOM, role: OC_ROLE_FRONT, width: 2000, ..Default::default() };
    assert_eq!(status(&mut g, &zoom), 0);

    // STOP2: the stream goes on, alone; STOP2 again: 0.
    assert_eq!(status(&mut g, &OcRequest { code: OC_CMD_STOP2, ..Default::default() }), 0);
    assert_eq!(dev.lock().second_counts(), (0, 0));
    for _ in 0..4 {
        let Some((pa, _)) = g.wait_frame() else { break };
        g.post_frame(pa, OC_BUFFER_BYTES);
    }
    for _ in 0..10 {
        let (pa, n) = g.wait_frame().expect("the stream goes on after STOP2");
        assert!(n > OC_FRAME_DATA && frame_at(pa).role == OC_ROLE_WIDE && frame_at(pa).status == 0);
        g.post_frame(pa, OC_BUFFER_BYTES);
    }
    assert_eq!(status(&mut g, &OcRequest { code: OC_CMD_STOP2, ..Default::default() }), 0);

    // START2 again: the same helper; a START of another role stops the second camera.
    assert_eq!(status(&mut g, &start2(OC_ROLE_FRONT, 640, 480, 30)), 0);
    assert_eq!(camera.second_if_any().map(|s| s.pid()), Some(second.pid()));
    assert_eq!(status(&mut g, &start(OC_ROLE_ULTRAWIDE, 640, 480, 30)), 0);
    assert_eq!(dev.lock().second_counts(), (0, 0));
    assert_eq!(status(&mut g, &start2(OC_ROLE_FRONT, 640, 480, 30)), libc::EINVAL);
    drop(second);
    camera.close(); // the second camera's helper first, then the stream's
    assert!(camera.second_if_any().is_none());
}
