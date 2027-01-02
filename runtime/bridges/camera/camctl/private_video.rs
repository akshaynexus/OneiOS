// SPDX-License-Identifier: MIT
//! Explicit single-session experiment only. Never emit an inventory record and never
//! save a frame. This path does not start xnuhost, change services or open another lens.
use crate::proto::Role;

const COMMAND: &str = "probe-private-video";

// The existing provider inventory represents camera IDs as at most 31 bytes.
// Preserve exact spelling, do not interpret numeric IDs, and don't accept option-like text.
fn valid_parent_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 31 && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_graphic())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Request {
    role: Role,
    width: i32,
    height: i32,
    fps: i32,
}

impl Request {
    // Do not inherit capture defaults, atoi's partial numbers, --frames, files, a matrix,
    // physical device IDs or any fallback. One explicit lens, resolution and rate per process.
    fn parse(args: &[String]) -> Option<(Self, Option<&str>)> {
        let mut argv = args.iter().skip(1).map(String::as_str);
        let (mut command, mut hal, mut role, mut size, mut rate) = (false, false, None, None, None);
        let mut parent = None;
        while let Some(arg) = argv.next() {
            match arg {
                COMMAND if !command => command = true,
                "--backend" if !hal && argv.next()? == "hal" => hal = true,
                "--camera" if role.is_none() => match Role::from_name(argv.next()?) {
                    Role::None | Role::Other => return None,
                    r => role = Some(r),
                },
                "--logical-parent" if parent.is_none() => {
                    parent = Some(argv.next().filter(|s| valid_parent_id(s))?);
                }
                "--size" if size.is_none() => {
                    size = Some(match argv.next()? {
                        "1920x1080" => (1920, 1080),
                        "3840x2160" => (3840, 2160),
                        _ => return None,
                    })
                }
                "--fps" if rate.is_none() => {
                    rate = Some(match argv.next()? {
                        "24" => 24,
                        "30" => 30,
                        "60" => 60,
                        _ => return None,
                    })
                }
                _ => return None,
            }
        }
        let (width, height) = size?;
        let role = role?;
        (command && hal && (parent.is_none() || role != Role::Front))
            .then_some((Self { role, width, height, fps: rate? }, parent))
    }
    #[cfg(any(target_os = "android", test))]
    fn samples(self) -> usize {
        // Physical-ID/shutter evidence requires at least 60 distinct samples.
        (2 * self.fps as usize).max(60)
    }
}

#[cfg(any(target_os = "android", test))]
mod capture {
    use super::Request;
    use crate::camctl::{probe_stats, ProbeCadence, ProbeStats};
    use crate::convert::Yuv;
    use crate::core::FrameSink;
    use std::sync::{mpsc, Condvar, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    pub(super) const WARMUP: usize = 15;
    #[derive(Default)]
    struct Window {
        count: usize,
        last: u64,
        stamps: Vec<u64>,
        error: Option<String>,
    }
    pub(super) struct Sink {
        request: Request,
        window: Mutex<Window>,
        wake: Condvar,
    }
    impl Sink {
        pub(super) fn new(request: Request) -> Self {
            let window = Window { stamps: Vec::with_capacity(request.samples()), ..Window::default() };
            Self { request, window: Mutex::new(window), wake: Condvar::new() }
        }
        // Called for actual GPU-imported RECORD pixels, not the separate small preview.
        // Only retain sensor timestamps; the caller returns the image immediately to its owner.
        fn observe(&self, image: &Yuv<'_>, ns: u64) {
            let (width, height) = (image.width, image.height);
            let mut w = self.window.lock().unwrap_or_else(PoisonError::into_inner);
            if w.stamps.len() == self.request.samples() || w.error.is_some() {
                return;
            }
            if (width, height) != (self.request.width as usize, self.request.height as usize) {
                w.error = Some(format!("unexpected record geometry {width}x{height}"));
            } else if image.y_stride != width
                || image.c_stride != width
                || image.c_step != 2
                || image.y.len() != width * height
                || image.cb.len() != width * height / 2 - 1
                || image.cr.len() != image.cb.len()
                || !std::ptr::eq(image.cr.as_ptr(), image.cb.as_ptr().wrapping_add(1))
            {
                // The PRIVATE importer promises tightly packed NV12. No contents are saved;
                // a dark scene is fine, a geometry-only callback with empty planes is not.
                w.error = Some("PRIVATE importer did not deliver packed NV12 planes".into());
            } else if ns == 0 || ns <= w.last {
                w.error = Some("missing, repeated or decreasing record timestamp".into());
            } else {
                w.count += 1;
                w.last = ns;
                if w.count > WARMUP {
                    w.stamps.push(ns);
                }
            }
            if w.stamps.len() == self.request.samples() || w.error.is_some() {
                self.wake.notify_one();
            }
        }
        pub(super) fn wait(&self, until: Instant) -> Result<Vec<u64>, String> {
            let guard = self.window.lock().unwrap_or_else(PoisonError::into_inner);
            let (w, _) = self
                .wake
                .wait_timeout_while(guard, until.saturating_duration_since(Instant::now()), |w| {
                    w.stamps.len() < self.request.samples() && w.error.is_none()
                })
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(e) = &w.error {
                return Err(e.clone());
            }
            if w.stamps.len() != self.request.samples() {
                return Err(format!("timeout after {} record samples", w.stamps.len()));
            }
            Ok(w.stamps.clone())
        }
    }
    impl FrameSink for Sink {
        fn frame(&self, image: &Yuv<'_>, timestamp_ns: u64) {
            self.observe(image, timestamp_ns);
        }
        fn error(&self, errno: i32) {
            self.window
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .error
                .get_or_insert_with(|| format!("record stream failed: {errno}"));
            self.wake.notify_one();
        }
    }
    // The backend verifies SHUTTER, per-frame physical identity (logical rear), actual
    // preview pixels on each targeted preview request and successful record imports.
    pub(super) fn finish(req: Request, stamps: &[u64], preview_ok: u64, record_ok: u64) -> Result<ProbeStats, String> {
        let cadence = ProbeCadence::for_request("hal", req.width, req.height, req.fps);
        if stamps.len() != req.samples() || stamps.first() == Some(&0) || stamps.windows(2).any(|p| p[1] <= p[0]) {
            return Err("incomplete or non-monotonic record window".into());
        }
        if record_ok != stamps.len() as u64 || preview_ok != record_ok {
            return Err(format!(
                "incomplete matched window: record={record_ok}, preview={preview_ok}, samples={}",
                stamps.len()
            ));
        }
        let stats = probe_stats(stamps, req.fps);
        // A ±5% band would accept a 25Hz PAL stream. Require true
        // 24 cadence while retaining the same physical evidence checks.
        let valid = if req.fps == 24 {
            (23.52..=24.48).contains(&stats.fps) && stats.max_ms <= 62.5
        } else {
            cadence.valid(stamps, req.fps)
        };
        if !valid {
            return Err(format!(
                "requested {} FPS: captured {:.2} FPS, max interval {:.2} ms",
                req.fps, stats.fps, stats.max_ms
            ));
        }
        Ok(stats)
    }
    #[derive(Debug)]
    pub(super) enum WorkerError {
        Timeout,
        Unavailable(String),
    }
    /// A valid sample is not a successful run if its diagnostic session failed to stop cleanly.
    pub(super) fn after_stop<T>(sample: Result<T, String>, stopped: Result<(), String>) -> Result<T, String> {
        match (sample, stopped) {
            (sample, Ok(())) => sample,
            (Ok(_), Err(e)) => Err(format!("PRIVATE probe shutdown: {e}")),
            (Err(sample), Err(stop)) => Err(format!("{sample}; PRIVATE probe shutdown: {stop}")),
        }
    }
    // One worker, no automatic retry. The dedicated camctl executable exits without
    // running potentially wedged vendor/process finalizers if even close fails to return.
    pub(super) fn bounded<T: Send + 'static>(
        limit: Duration,
        run: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, WorkerError> {
        let deadline = Instant::now() + limit;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("private-video-probe".into())
            .spawn(move || {
                let _ = tx.send(run());
            })
            .map_err(|e| WorkerError::Unavailable(e.to_string()))?;
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => WorkerError::Timeout,
            mpsc::RecvTimeoutError::Disconnected => {
                WorkerError::Unavailable("PRIVATE probe worker terminated without a result".into())
            }
        })
    }
}

#[cfg(target_os = "android")]
fn one_session(req: Request, parent: Option<String>) -> Result<String, String> {
    use crate::backend_hal::HalBackend;
    use crate::core::Backend;
    use crate::meta::CAM_MAX_LIST;
    use capture::{finish, Sink, WARMUP};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let mut backend = HalBackend::default()
        .for_private_video_probe(req.role, req.width, req.height, req.fps)
        .ok_or("device or exact PRIVATE mode not supported")?;
    let cameras = backend.list(CAM_MAX_LIST).map_err(|e| format!("provider inventory: {e}"))?;
    let camera = backend
        .private_video_target(&cameras, parent.as_deref())
        .ok_or("no eligible exact route for requested camera/parent; see candidate list")?;
    let sink = Arc::new(Sink::new(req));
    let deadline = Instant::now() + Duration::from_secs(12);
    backend
        .start(&camera, req.width, req.height, req.fps, req.fps, sink.clone())
        .map_err(|e| format!("exact split session not started: {e}"))?;
    let result = (|| {
        let stamps = sink.wait(deadline)?;
        let (preview_ok, record_ok) = HalBackend::verify_private_video(&stamps, deadline)?;
        let stats = finish(req, &stamps, preview_ok, record_ok)?;
        // Only a successful per-frame audit can turn the selected member into an observation.
        // A direct front camera identifies the device we opened, not a logical active-ID tag.
        let (identity, active_member) = match backend.private_video_member() {
            Some(id) if !id.is_empty() => ("per_frame_active_id", crate::meta::id_hex(id)),
            None if req.role == Role::Front => ("standalone_front", "none".into()),
            _ => return Err("missing audited logical member identity".into()),
        };
        // The separate backend configure record contains both HAL stream IDs, negotiated
        // formats, usages and dataspaces. This sample is not evidence of encoded PTS.
        Ok(format!(
            concat!(
                "oneios-camera-hal-split-private-sample-v1 requested_role={} opened_id_hex={} ",
                "identity={} active_member_hex={} selected_parent_hex={} requested={}x{}@{} shutter_record_samples={} ",
                "shutter_record_fps={:.2} max_gap_ms={:.2} preview_buffers_verified={} ",
                "private_imports_verified={} warmup={} encoded_pts=unmeasured encoder_tested=0 ",
                "inventory_changed=0 diagnostic_only=1"
            ),
            req.role.name(),
            crate::meta::id_hex(&camera.id),
            identity,
            active_member,
            parent.as_deref().map_or_else(|| "default".into(), crate::meta::id_hex),
            req.width,
            req.height,
            req.fps,
            stamps.len(),
            stats.fps,
            stats.max_ms,
            preview_ok,
            record_ok,
            WARMUP,
        ))
    })();
    capture::after_stop(result, backend.stop_private_video_probe())
}

pub(super) fn try_run(args: &[String]) -> Option<i32> {
    let (req, parent) = Request::parse(args)?;
    #[cfg(not(target_os = "android"))]
    {
        let _ = (req, parent);
        eprintln!("{COMMAND}: Android S26 Ultra HAL required; no camera opened");
        Some(1)
    }
    #[cfg(target_os = "android")]
    {
        eprintln!("{COMMAND}: one exact request role={} logical_parent={parent:?} preview=1920x1080/YUV@capture_requests record={}x{}/PRIVATE@{} unbound=1 encoder_tested=0 timeout_exit=124 (no files)", req.role.name(),req.width,req.height,req.fps);
        let parent = parent.map(str::to_owned);
        Some(match capture::bounded(std::time::Duration::from_secs(20), move || one_session(req, parent)) {
            // Hard, process-local cutoff. Do not join a stalled binder/GPU callback; do not call
            // vendor destructors, libc atexit handlers, or take Rust's shared stderr lock here.
            // The marker above is written BEFORE starting the worker and documents exit 124.
            // SAFETY: this command runs in the dedicated camctl process; no firmware service is killed.
            Err(capture::WorkerError::Timeout) => unsafe { libc::_exit(124) },
            Ok(Ok(row)) => {
                println!("{row}");
                0
            }
            Ok(Err(e)) | Err(capture::WorkerError::Unavailable(e)) => {
                eprintln!("{COMMAND}: unverified: {e}; encoder_tested=0 inventory_changed=0");
                1
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::FrameSink;
    use std::time::{Duration, Instant};
    fn args(s: &str) -> Vec<String> {
        std::iter::once("camctl").chain(s.split_whitespace()).map(str::to_owned).collect()
    }
    const ROW: &str = "--backend hal --camera tele3 --size 3840x2160 --fps 60 probe-private-video";
    #[test]
    fn only_one_explicit_exact_normal_tuple() {
        for size in ["1920x1080", "3840x2160"] {
            for rate in ["24", "30", "60"] {
                for role in ["wide", "ultrawide", "tele3", "tele5", "front"] {
                    let line = args(&format!("{COMMAND} --camera {role} --fps {rate} --size {size} --backend hal"));
                    assert!(crate::camctl::options(&line).is_none());
                    let r = Request::parse(&line).unwrap().0;
                    assert_eq!(r.role.name(), role);
                    assert_eq!(r.width.to_string() + "x" + &r.height.to_string(), size);
                    assert_eq!(r.fps.to_string(), rate);
                }
            }
        }
        for (from, to) in [
            ("--backend hal", ""),
            ("--backend hal", "--backend auto"),
            ("--camera tele3", ""),
            ("--fps 60", ""),
            ("--size 3840x2160", ""),
            ("tele3", "id:52"),
            ("tele3", "back"),
            ("3840x2160", "3840x2160x"),
            ("3840x2160", "1280x720"),
            ("--fps 60", "--fps 60garbage"),
            ("--fps 60", "--fps 25"),
            ("--fps 60", "--fps 120"),
            ("--fps 60", "--fps 30 --fps 60"),
            ("--camera tele3", "--camera wide --camera tele3"),
            ("--backend hal", "--backend ndk --backend hal"),
            (COMMAND, "capture"),
        ] {
            assert!(Request::parse(&args(&ROW.replace(from, to))).is_none(), "{from} => {to}");
        }
        for extra in ["--frames 60", "--zoom 0", "--control-caps", "--all-modes", "--out a", "--nv12 a", "-v", COMMAND]
        {
            assert!(Request::parse(&args(&format!("{ROW} {extra}"))).is_none(), "{extra}");
        }
    }

    #[test]
    fn explicit_parent_is_a_rear_diagnostic_filter_not_a_camera_override() {
        for id in ["0", "20", "020", "group.camera-2"] {
            let line = args(&format!("{ROW} --logical-parent {id}"));
            assert!(crate::camctl::options(&line).is_none());
            let (r, parent) = Request::parse(&line).unwrap();
            assert_eq!(r.role, Role::Tele3);
            assert_eq!(parent, Some(id)); // no numeric reinterpretation of "020"
        }
        assert_eq!(Request::parse(&args(ROW)).unwrap().1, None);
        for line in [
            format!("{ROW} --logical-parent 20 --logical-parent 0"),
            format!("{ROW} --logical-parent"),
            format!("{ROW} --logical-parent --backend"),
            format!("{ROW} --logical-parent 12345678901234567890123456789012"),
            format!("{ROW} --logical-parent ạ"),
            format!("{} --logical-parent 20", ROW.replace("tele3", "front")),
            format!("{} --logical-parent 20", ROW.replace(COMMAND, "capture")),
            format!("{} --logical-parent 20", ROW.replace(COMMAND, "probe-video")),
        ] {
            let line = args(&line);
            assert!(Request::parse(&line).is_none(), "{line:?}");
            assert!(crate::camctl::options(&line).is_none(), "{line:?}");
        }
        assert!(!valid_parent_id(""));
        assert!(!valid_parent_id("an id"));
    }

    #[test]
    fn capture_only_window_never_fills_gaps_or_relabels_thirty_as_sixty() {
        let r = Request::parse(&args(ROW)).unwrap().0;
        let seq = |tick| (1..=r.samples() as u64).map(|i| i * tick).collect::<Vec<_>>();
        let stamps = seq(16_666_667);
        assert!(capture::finish(r, &stamps, 120, 120).is_ok());
        assert!(capture::finish(r, &seq(33_333_333), 120, 120).err().unwrap().contains("30.00 FPS"));
        for (p, n) in [(0, 120), (120, 119), (60, 120), (119, 120), (121, 120), (120, 121)] {
            assert!(capture::finish(r, &stamps, p, n).is_err());
        }
        assert!(capture::finish(r, &stamps[1..], 120, 120).is_err());
        let mut dup = stamps;
        dup[1] = dup[0];
        assert!(capture::finish(r, &dup, 120, 120).is_err());
        let r30 = Request::parse(&args(&ROW.replace("--fps 60", "--fps 30"))).unwrap().0;
        let stamps = (1..=60).map(|i| i * 33_333_333).collect::<Vec<_>>();
        assert!(capture::finish(r30, &stamps, 60, 60).is_ok());
        assert!(capture::finish(r30, &stamps, 30, 60).is_err());
        let r24 = Request::parse(&args(&ROW.replace("--fps 60", "--fps 24"))).unwrap().0;
        let exact = (1..=60).map(|i| i * 41_666_667).collect::<Vec<_>>();
        assert!(capture::finish(r24, &exact, 60, 60).is_ok());
        let alias = (1..=60).map(|i| i * 40_000_000).collect::<Vec<_>>();
        assert!(capture::finish(r24, &alias, 60, 60).is_err());
    }

    #[test]
    fn sink_rejects_wrong_record_geometry_bad_stamps_stream_errors_and_timeout() {
        let r = Request::parse(&args(ROW)).unwrap().0;
        let plane_bytes = r.width as usize * r.height as usize;
        let pixels = vec![0; plane_bytes * 3 / 2];
        let (y, uv) = pixels.split_at(plane_bytes);
        let fixture = |w| crate::convert::Yuv {
            y,
            cb: &uv[..uv.len() - 1],
            cr: &uv[1..],
            y_stride: w,
            c_stride: w,
            c_step: 2,
            width: w,
            height: r.height as usize,
        };
        let now = Instant::now();
        let sink = capture::Sink::new(r);
        assert!(sink.wait(now).unwrap_err().contains("timeout"));
        sink.frame(&fixture(1920), 1);
        assert!(sink.wait(now).unwrap_err().contains("geometry"));
        let broken = capture::Sink::new(r);
        broken.frame(&crate::convert::Yuv { cr: &[], ..fixture(3840) }, 1);
        assert!(broken.wait(now).unwrap_err().contains("planes"));
        for bad in [0, 7, 6] {
            let s = capture::Sink::new(r);
            s.frame(&fixture(3840), 7);
            s.frame(&fixture(3840), bad);
            assert!(s.wait(now).unwrap_err().contains("timestamp"));
        }
        let sink = capture::Sink::new(r);
        sink.error(libc::EPIPE);
        assert!(sink.wait(now).unwrap_err().contains("failed"));
        let sink = capture::Sink::new(r);
        for n in 1..=(r.samples() + capture::WARMUP + 10) {
            sink.frame(&fixture(3840), n as u64);
        }
        let stamps = sink.wait(now).unwrap();
        assert_eq!(stamps.len(), 120);
        assert_eq!((stamps[0], stamps[119]), (16, 135));
    }

    #[test]
    fn outer_deadline_bounds_stalled_worker_and_returns_completed_status() {
        let (release, held) = std::sync::mpsc::channel();
        assert!(matches!(capture::bounded(Duration::ZERO, move || held.recv()), Err(capture::WorkerError::Timeout)));
        release.send(()).unwrap();
        assert_eq!(capture::bounded(Duration::from_secs(3), || 42).unwrap(), 42);
        // If the Rust worker aborts without sending, this is not a successful capture.
        let failed: Result<(), _> = capture::bounded(Duration::from_secs(3), || panic!("fixture"));
        assert!(matches!(failed, Err(capture::WorkerError::Unavailable(message)) if message.contains("terminated")));
    }

    #[test]
    fn successful_pixels_cannot_hide_failed_session_close() {
        let good = || Ok("payload passed");
        let bad = || Err("capture error".to_string());
        let close_err = || Err("HAL close returned an error".to_string());
        assert_eq!(capture::after_stop(good(), Ok(())), good());
        assert_eq!(capture::after_stop::<&str>(bad(), Ok(())).unwrap_err(), "capture error");
        assert!(capture::after_stop(good(), close_err()).unwrap_err().contains("HAL close"));
        let combined = capture::after_stop::<&str>(bad(), close_err()).unwrap_err();
        assert!(combined.contains("capture error") && combined.contains("HAL close"));
    }
}
