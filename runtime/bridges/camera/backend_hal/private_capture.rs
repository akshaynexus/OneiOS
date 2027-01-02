// SPDX-License-Identifier: MIT
//! Direct Android camera HAL: explicit dual-output probe and opt-in live logical video.
//! The unbound logical rear group is resolved from this provider's calibrated physical edges.
//! The standalone front never borrows one of those edges. No camera app identity or vendor op mode.
use super::*;
use crate::core::PackedWrite;
use crate::proto::Role;
use private_telemetry::{ShutterTelemetry, SHUTTER_BUCKETS_US};
use private_video::{Allocation, SplitMode, PREVIEW_STREAM, RECORD_STREAM};
use split_tracker::{LivePts, PtsDecision, SubmitCompletion, SubmitLifecycle, Tracker, MAX_MANAGED_PENDING};
use std::sync::mpsc;
use std::time::Instant;
use xh_core::time::StageTiming;

// The production path is a dedicated oneios-camera child process, not the boot/runtime process.
// A vendor transaction or GPU driver call cannot safely be cancelled from another Rust thread. On
// expiry terminate ONLY this opted-in helper; its fd closes, the host revokes the stream and the
// process's buffers, binder references and EGL context are reclaimed before a future helper opens.
pub(super) const LIVE_START_TIMEOUT: Duration = Duration::from_millis(7_500);
pub(super) const LIVE_STOP_TIMEOUT: Duration = Duration::from_millis(1_800);
const LIVE_FIRST_PAIR_TIMEOUT: Duration = Duration::from_secs(4);

pub(super) fn terminate_live_helper() -> ! {
    // The callers below are reached only after the dedicated-helper gate. No destructors that
    // could acquire a lock held by an unresponsive vendor/GL thread may run on timeout.
    // SAFETY: the arm site restricts this to the opted-in camera subprocess; _exit takes only an exit code.
    unsafe { libc::_exit(124) }
}

pub(super) struct LiveDeadline {
    done: Option<mpsc::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}
impl LiveDeadline {
    pub(super) fn arm(phase: &str, limit: Duration) -> Result<Self, i32> {
        debug_assert!(dedicated_helper());
        cam_log!("hal: PRIVATE live phase={phase} hard_deadline_ms={}", limit.as_millis());
        let (done, rx) = mpsc::channel::<()>();
        let deadline = Instant::now() + limit;
        let worker = std::thread::Builder::new()
            .name("private-hal-deadline".into())
            .spawn(move || {
                if matches!(
                    rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    terminate_live_helper();
                }
            })
            .map_err(|_| libc::EAGAIN)?;
        Ok(Self { done: Some(done), worker: Some(worker) })
    }
}
impl Drop for LiveDeadline {
    fn drop(&mut self) {
        drop(self.done.take()); // disconnect wakes the deadline worker promptly
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Independent heartbeat catches a stuck GPU/vendor call after start as well. It never locks the
/// camera state and is cancelled before stop's own hard deadline; no live watchdog survives close.
pub(super) struct LiveProgress {
    quit: Arc<AtomicBool>,
    pulses: Arc<AtomicUsize>,
    worker: Option<JoinHandle<()>>,
}
impl LiveProgress {
    pub(super) fn start() -> Result<Self, i32> {
        let quit = Arc::new(AtomicBool::new(false));
        let pulses = Arc::new(AtomicUsize::new(0));
        let (stop, progress) = (Arc::clone(&quit), Arc::clone(&pulses));
        let worker = std::thread::Builder::new()
            .name("private-hal-progress".into())
            .spawn(move || {
                let (mut seen, mut updated) = (0, Instant::now());
                while !stop.load(Ordering::Acquire) {
                    let n = progress.load(Ordering::Relaxed);
                    if n != seen {
                        seen = n;
                        updated = Instant::now();
                    }
                    if updated.elapsed() >= Duration::from_secs(5) && !stop.load(Ordering::Acquire) {
                        terminate_live_helper();
                    }
                    std::thread::park_timeout(Duration::from_millis(200));
                }
            })
            .map_err(|_| libc::EAGAIN)?;
        Ok(Self { quit, pulses, worker: Some(worker) })
    }
    pub(super) fn pulses(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.pulses)
    }
}
impl Drop for LiveProgress {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}
fn dedicated_helper() -> bool {
    std::env::current_exe().ok().is_some_and(|p| p.file_name().is_some_and(|n| n == "oneios-camera"))
}

pub(super) struct Target {
    id: String,
    pub(super) member: Option<String>,
    pub(super) zoom: Option<f32>,
}
/// Observational counters and timings only; no grants, evidence or admission state.
#[derive(Default)]
struct SplitStats {
    loan_requests: u32,
    returned_buffers: u32,
    record_reads: u32,
    preview_reads: u32,
    preview_released_unread: u32,
    preview_timing: StageTiming,
    readback_timing: StageTiming,
    publish_timing: StageTiming,
    submit_timing: StageTiming,
    room_wait_timing: StageTiming,
    shutter_telemetry: ShutterTelemetry,
    credits_at_submit: [u64; MAX_MANAGED_PENDING + 1],
    issue_to_shutter: StageTiming,
    issue_to_pair: StageTiming,
    loan_reader_wait: StageTiming,
    pending_cap_waits: u64,
    other_room_waits: u64,
    loan_grants: u32,
    loan_shortages: u32,
    peak_hal_loans: [usize; 2],
    peak_reader_held: [usize; 2],
    stop_preflush_rejected: u32,
    direct_ring_reads: u32,
}

pub(super) struct Split {
    tracker: Tracker,
    live: bool,
    direct_packed: bool,
    progress: Option<Arc<AtomicUsize>>,
    pts: LivePts,
    managed: [bool; 2],
    max_buffers: [i32; 2],
    gpu_ready: bool,
    dataspace: i32,
    pub(super) failed: bool,
    stats: SplitStats,
    submit_lifecycle: SubmitLifecycle,
    accepted_requests: u32,
}
impl Split {
    pub(super) fn note_shutter(&mut self, frame: u32, stamp: u64) {
        self.stats.shutter_telemetry.observe(frame, stamp);
        if stamp == 0 {
            return;
        }
        if let Some(age) = self.tracker.first_shutter_latency(frame) {
            self.stats.issue_to_shutter.note(age);
        }
    }
    pub(super) fn extended_drain(&self) -> bool {
        self.tracker.managed_pending_limit() == Some(MAX_MANAGED_PENDING) && self.tracker.peak_pending() > 8
    }
    pub(super) fn request_stop_preflush(&mut self) -> bool {
        let widened = self.extended_drain();
        self.submit_lifecycle.request_stop_preflush(widened)
    }
    pub(super) fn log_timings(&self) {
        let stats = &self.stats;
        // Durations are CPU-observed stage elapsed times, not isolated sensor or GPU counters.
        // A successful whole-session standalone diagnostic still verifies every preview sample.
        cam_log!("hal: PRIVATE stages live={} accepted={} preview_sampled={} preview_released_unread={} record_read={} direct_ring_reads={} stale_sensor_pts={} preview_lock_read_unlock_calls_avg_max_us={:?} gpu_readback_calls_avg_max_us={:?} sink_publish_calls_avg_max_us={:?} submit_rpc_calls_avg_max_us={:?} room_wait_calls_avg_max_us={:?} managed_pending_limit={:?} peak_pending_requests={}",
            self.live, self.accepted_requests, stats.preview_reads, stats.preview_released_unread,
            stats.record_reads, stats.direct_ring_reads, self.pts.rejected(), stats.preview_timing.summary(),
            stats.readback_timing.summary(), stats.publish_timing.summary(), stats.submit_timing.summary(), stats.room_wait_timing.summary(), self.tracker.managed_pending_limit(), self.tracker.peak_pending());
        let shutters = &stats.shutter_telemetry;
        cam_log!("hal: PRIVATE shutter seen={} contiguous_count_avg_max_us={:?} out_of_order_or_duplicate={} skipped_on_arrival={} nonmonotonic={}",
            shutters.seen, shutters.summary(), shutters.out_of_order, shutters.skipped, shutters.nonmonotonic);
        cam_log!("hal: PRIVATE shutter histogram={:?} bounds_us={SHUTTER_BUCKETS_US:?}", shutters.histogram);
        cam_log!(
            "hal: PRIVATE pending managed_limit={:?} peak_pending_requests={} credits_before_submit_histogram_0_to_{MAX_MANAGED_PENDING}={:?}",
            self.tracker.managed_pending_limit(),
            self.tracker.peak_pending(),
            stats.credits_at_submit
        );
        cam_log!(
            "hal: PRIVATE pending pending_cap_wait_calls={} other_room_wait_calls={} issue_observed_to_shutter_calls_avg_max_us={:?} issue_observed_to_both_outputs_calls_avg_max_us={:?} preflush_submit_not_accepted={}",
            stats.pending_cap_waits,
            stats.other_room_waits,
            stats.issue_to_shutter.summary(),
            stats.issue_to_pair.summary(),
            stats.stop_preflush_rejected
        );
        cam_log!(
            "hal: PRIVATE loans complete_calls={} shortage_calls={} peak_hal_loans_preview_record={:?} peak_reader_held_at_loan_preview_record={:?} reader_wait_calls_avg_max_us={:?}",
            stats.loan_grants,
            stats.loan_shortages,
            stats.peak_hal_loans,
            stats.peak_reader_held,
            stats.loan_reader_wait.summary()
        );
    }
}
impl HalBackend {
    pub(super) fn private_mode(&self) -> Option<SplitMode> {
        self.private_probe.map(|(_, mode)| mode).or(self.private_live)
    }
    pub(super) fn private_live_enabled(&self) -> bool {
        !self.probe_only
            && !self.inventory_only
            && dedicated_helper()
            && property(c"ro.product.model").starts_with("SM-S948")
            && std::env::var_os("ONEIOS_CAMERA_PRIVATE_VIDEO").is_some_and(|v| v == "1")
    }
    fn private_candidate(&self, listed: &CamInfo, w: i32, h: i32, fps: i32) -> Option<LogicalVideoGroup> {
        let mode = SplitMode::new(w, h, fps)?;
        let (parent, members) = self.logical_groups.candidate_where(listed, |p| mode.advertised(p))?;
        let eligible = self.logical_groups.diagnostic_candidates(|p| mode.advertised(p));
        // This experimental live route has no configured parent-ID override. A single actual
        // complete eligible graph must match the Wide identity anchor; never choose by order.
        if eligible.len() != 1 || eligible[0].0.id != parent.id {
            return None;
        }
        Some(LogicalVideoGroup { parent, members, initial_zoom_milli: 1000, private_video: true })
    }
    /// Metadata-only capability to attempt the exact PRIVATE tuple, not measured capture/encoded proof.
    /// Call only on the inventory backend, after enumeration of this provider's calibrated graph.
    pub(crate) fn private_video_inventory(
        &self,
        listed: &CamInfo,
        w: i32,
        h: i32,
        fps: i32,
    ) -> Result<Option<LogicalVideoGroup>, &'static str> {
        if !self.inventory_only || !property(c"ro.product.model").starts_with("SM-S948") {
            return Ok(None);
        }
        let Some(group) = self.private_candidate(listed, w, h, fps) else { return Ok(None) };
        if fps == 24 {
            // New normal 24 profile rows require a positive settings-aware
            // query on the already-enumerated parent. This does not open a
            // device session, allocate buffers or begin capture. Use the
            // actual device metadata header (including its vendor ID) with
            // only the standard exact FPS session key.
            let device =
                self.devices.iter().find(|(id, _)| *id == group.parent.id).ok_or("missing PRIVATE inventory parent")?.1
                    as *mut AIBinder;
            let version = call(device, METHOD_INTERFACE_VERSION, "PRIVATE inventory device version", |_| {})
                .and_then(|r| AParcelRef(r.0 .0).read_i32())
                .ok_or("PRIVATE inventory device version query failed")?;
            if version < 3 {
                return Ok(None);
            }
            let meta = call(device, DEVICE_GET_CHARACTERISTICS, "PRIVATE inventory characteristics", |_| {})
                .and_then(|r| get_metadata(&mut AParcelRef(r.0 .0)))
                .ok_or("PRIVATE inventory characteristics query failed")?;
            let config =
                SplitMode::new(w, h, fps).ok_or("invalid PRIVATE inventory tuple")?.config(&group.parent, &meta, 1)?;
            // A successful false reply is definitive; a missing or malformed
            // reply is inconclusive and must not be cached as unsupported.
            let supported =
                call(device, DEVICE_STREAM_COMBINATION_WITH_SETTINGS, "PRIVATE inventory exact normal 24 query", |p| {
                    config.write(p)
                })
                .and_then(|r| AParcelRef(r.0 .0).read_bool())
                .ok_or("PRIVATE inventory exact normal 24 query failed")?;
            if !supported {
                cam_log!("hal: PRIVATE inventory exact {w}x{h}@24 query not accepted");
                return Ok(None);
            }
        }
        Ok(Some(group))
    }
    pub(super) fn private_live_candidate(
        &self,
        listed: &CamInfo,
        w: i32,
        h: i32,
        fps: i32,
    ) -> Option<LogicalVideoGroup> {
        self.private_live_enabled().then_some(())?;
        self.private_candidate(listed, w, h, fps)
    }
    /// Standalone explicit probe: no cameraserver takeover, ordinary services or sensor stand-ins.
    pub(crate) fn for_private_video_probe(mut self, role: Role, width: i32, height: i32, fps: i32) -> Option<Self> {
        let mode = SplitMode::new(width, height, fps)?;
        if !property(c"ro.product.model").starts_with("SM-S948")
            || self.ready
            || !matches!(role, Role::Wide | Role::Ultrawide | Role::Tele3 | Role::Tele5 | Role::Front)
        {
            return None;
        }
        self.private_probe = Some((role, mode));
        self.probe_only = true;
        self.fixed_video = true;
        Some(self)
    }
    /// A capture sample is not a successful diagnostic until both workers and the HAL have closed.
    /// Kept separate from Backend::stop() so legacy production stop keeps its existing semantics.
    pub(crate) fn stop_private_video_probe(&mut self) -> Result<(), String> {
        if self.private_probe.is_none() {
            return Err("not a PRIVATE diagnostic".into());
        }
        self.stop();
        self.private_stop.unwrap_or(Err("PRIVATE capture did not reach audited stop")).map_err(String::from)
    }
    /// Meaningful as observed identity only after verify_private_video succeeds for the returned frames.
    pub(crate) fn private_video_member(&self) -> Option<&str> {
        self.private_target.as_ref()?.member.as_deref()
    }
    pub(crate) fn private_video_target(
        &mut self,
        cameras: &[CamInfo],
        selected_parent: Option<&str>,
    ) -> Option<CamInfo> {
        let (role, mode) = self.private_probe?;
        self.private_target = None;
        let mut list = cameras.to_vec();
        crate::meta::assign_roles(&mut list);
        let (camera, member, zoom) = if role == Role::Front {
            if selected_parent.is_some() {
                return None;
            }
            let front = list.iter().find(|c| {
                c.role == Role::Front && c.natural_role() == Role::Front && c.parent.is_empty() && mode.advertised(c)
            })?;
            let member = match probe::route(front, false, &self.probe_members)? {
                probe::Route::Direct => None,
                probe::Route::Logical(id) => Some(id),
                probe::Route::Bound => return None,
            };
            (front.clone(), member, None)
        } else {
            let candidates = self.logical_groups.diagnostic_candidates(|_| true);
            let eligible = candidates.iter().filter(|(parent, _)| mode.advertised(parent)).count();
            let enumerated = cameras
                .iter()
                .filter(|c| c.parent.is_empty() && c.logical && c.facing == crate::proto::OC_FACING_BACK)
                .map(|c| &c.id)
                .collect::<Vec<_>>();
            cam_log!("hal: PRIVATE candidate count={} calibrated_count={} enumerated_rear_logical={enumerated:?} requested_parent={selected_parent:?} requested_role={role:?} (static metadata, not proven capture)", eligible,candidates.len());
            for (parent, members) in &candidates {
                cam_log!(
                    "hal: PRIVATE candidate parent={:?} exact_static_tuple={} calibrated_members={members:?}",
                    parent.id,
                    mode.advertised(parent)
                );
            }
            let (parent, members) = match selected_parent {
                Some(id) => self.logical_groups.diagnostic_candidate(id, |parent| mode.advertised(parent)),
                None => list
                    .iter()
                    .find(|c| c.role == Role::Wide)
                    .and_then(|wide| self.logical_groups.candidate_where(wide, |parent| mode.advertised(parent))),
            }?;
            let member = members.iter().find(|(_, r)| *r == role)?.0.clone();
            let zoom = match role {
                Role::Ultrawide => 0.6,
                Role::Wide => 1.,
                Role::Tele3 => 3.,
                Role::Tele5 => 5.,
                _ => return None,
            };
            (parent, Some(member), Some(zoom))
        };
        cam_log!("hal: PRIVATE probe role={role:?} opened_device={:?} expected_active_physical={member:?} zoom_request={zoom:?}",camera.id);
        self.private_target = Some(Target { id: camera.id.clone(), member, zoom });
        Some(camera)
    }
    pub(super) fn valid_private_start(&self, camera: &CamInfo, w: i32, h: i32, fps: [i32; 2]) -> bool {
        self.private_probe.is_some_and(|(_, mode)| mode.record_size() == (w, h) && fps == [mode.fps(); 2])
            && self.private_target.as_ref().is_some_and(|t| t.id == camera.id)
            && camera.parent.is_empty()
            && self.probe_only
            && self.fixed_video
            && self.pending_group.is_none()
            && self.still_wanted.is_none()
            && !self.raw_wanted
    }
    pub(super) fn configure_private(
        &mut self,
        session: *mut AIBinder,
        device: *mut AIBinder,
        camera: &CamInfo,
        session_version: i32,
    ) -> Result<(), OpenErr> {
        let mode = self.private_mode().ok_or_else(|| OpenErr::step("PRIVATE mode missing"))?;
        let version = call(device, METHOD_INTERFACE_VERSION, "PRIVATE device version", |_| {})
            .and_then(|r| AParcelRef(r.0 .0).read_i32())
            .unwrap_or(0);
        if version < 3 {
            return Err(OpenErr::step("PRIVATE requires settings-aware query"));
        }
        self.stream_config_counter =
            self.stream_config_counter.checked_add(1).ok_or_else(|| OpenErr::step("configuration counter overflow"))?;
        let cfg = mode.config(camera, &stream().base_settings, self.stream_config_counter).map_err(OpenErr::step)?;
        let supported = call(
            device,
            DEVICE_STREAM_COMBINATION_WITH_SETTINGS,
            "PRIVATE isStreamCombinationWithSettingsSupported",
            |p| cfg.write(p),
        )
        .and_then(|r| AParcelRef(r.0 .0).read_bool());
        if supported != Some(true) {
            return Err(OpenErr::step("PRIVATE exact split combination not accepted"));
        }
        let v2 = self.session_configurable.iter().any(|id| id == &camera.id);
        if v2 && session_version < 3 {
            return Err(OpenErr::step("PRIVATE HAL declares SESSION_CONFIGURABLE without configureStreamsV2"));
        }
        let method = if v2 { SESSION_CONFIGURE_STREAMS_V2 } else { SESSION_CONFIGURE_STREAMS };
        let reply = call(session, method, "PRIVATE configureStreams", |p| cfg.write(p))
            .ok_or_else(|| OpenErr::step("PRIVATE configureStreams"))?;
        self.streams_configured = true; // even if the reply fails validation, flush & close this configured session
        let ret = private_video::read_reply(&mut AParcelRef(reply.0 .0), v2)
            .ok_or_else(|| OpenErr::step("malformed PRIVATE configure reply"))?;
        let [preview, record] =
            cfg.allocations(&ret).ok_or_else(|| OpenErr::step("unsupported PRIVATE allocation/usage"))?;
        let managed = [
            resolve_hal_buffers(ret.preview.hal_buffers, camera.hal_buffers),
            resolve_hal_buffers(ret.record.hal_buffers, camera.hal_buffers),
        ];
        let mut tracker = Tracker::new(preview.pool_len, record.pool_len, mode.fps())
            .ok_or_else(|| OpenErr::step("PRIVATE buffer pool limits"))?;
        let direct_packed = mode.live_packed(self.private_live.is_some());
        let live_60 = mode.live_60(self.private_live.is_some());
        let managed_pending_limit = if live_60 {
            tracker.enable_managed_window(managed, camera.modes.pipeline_max_depth);
            tracker.extend_managed_window([ret.preview.max_buffers, ret.record.max_buffers])
        } else {
            None
        };
        alloc_pool(preview, record)?;
        let mut st = stream();
        st.split = Some(Split {
            tracker,
            live: self.private_live.is_some(),
            direct_packed,
            progress: None,
            pts: LivePts::default(),
            managed,
            max_buffers: [ret.preview.max_buffers, ret.record.max_buffers],
            gpu_ready: false,
            dataspace: ret.record_dataspace,
            failed: false,
            stats: SplitStats::default(),
            submit_lifecycle: SubmitLifecycle::default(),
            accepted_requests: 0,
        });
        cam_log!("hal: PRIVATE config device={:?} device_v={version} session_v={session_version} configure_v2={v2} size={:?} fps={} preview(id=0 format={:#x} usage={:#x} ds={:#x} hal_max={} local_pool={}) record(id=2 format={:#x} usage={:#x} ds={:#x} hal_max={} local_pool={}) managed={managed:?} exact_query=true unbound=true both_targets_every_request=true pipeline_depth={:?} managed_pending_limit={managed_pending_limit:?}",camera.id,mode.record_size(),mode.fps(),preview.format,preview.usage,ret.preview_dataspace,ret.preview.max_buffers,preview.pool_len,record.format,record.usage,ret.record_dataspace,ret.record.max_buffers,record.pool_len,camera.modes.pipeline_max_depth);
        Ok(())
    }
    /// START must not acknowledge a merely accepted configuration: wait for a correlated real
    /// record image delivered to its sink, matching preview, SHUTTER, and actual member metadata.
    pub(super) fn await_live_start(&mut self) -> Result<(), i32> {
        let until = Instant::now() + LIVE_FIRST_PAIR_TIMEOUT;
        let mut st = stream();
        loop {
            let s = st.split.as_ref().filter(|s| s.live && !s.failed && st.running).ok_or(libc::EIO)?;
            if let Some((frame, stamp)) = s.tracker.first_live_frame().filter(|(frame, _)| s.accepted_requests > *frame)
            {
                let monitor = LiveProgress::start()?;
                let split = st.split.as_mut().unwrap();
                if split.tracker.confirm_live_start(split.accepted_requests) != Some((frame, stamp)) {
                    return Err(libc::EPROTO);
                }
                split.progress = Some(monitor.pulses());
                self.private_progress = Some(monitor);
                cam_log!("hal: PRIVATE live first paired sink frame={frame} sensor_ns={stamp}; actual member present; experimental capture only");
                return Ok(());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                cam_log!("hal: PRIVATE live start failed: no matched record/preview/actual member within deadline");
                return Err(libc::ETIMEDOUT);
            }
            st = WAKE.wait_timeout(st, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
    /// Reject both accidental lens substitution and successful capture of pixels from only one lane.
    pub(crate) fn verify_private_video(stamps: &[u64], deadline: Instant) -> Result<(u64, u64), String> {
        Self::verify_probe(stamps, deadline)?;
        let until = deadline.min(Instant::now() + Duration::from_millis(150));
        let mut st = stream();
        loop {
            let split = st.split.as_ref().filter(|s| st.running && !s.failed).ok_or("PRIVATE session failed")?;
            match split.tracker.evidence(stamps)? {
                Some(counts) => return Ok(counts),
                None if Instant::now() < until => {
                    st = WAKE
                        .wait_timeout(st, until.saturating_duration_since(Instant::now()))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => return Err("missing PRIVATE readback or preview for the same sample window".into()),
            }
        }
    }
}

/// No fallback allocation and no CPU-read usage injected into opaque recording buffers.
fn alloc_pool(preview: Allocation, record: Allocation) -> Result<(), OpenErr> {
    struct Pool(Vec<Buffer>);
    impl Drop for Pool {
        fn drop(&mut self) {
            for b in self.0.drain(..) {
                // SAFETY: unsent allocations owned only by this scope.
                unsafe {
                    AHardwareBuffer_release(b.buffer);
                }
            }
        }
    }
    let mut pool = Pool(Vec::with_capacity(preview.pool_len + record.pool_len));
    for (spec, id) in [(preview, PREVIEW_STREAM), (record, RECORD_STREAM)] {
        let desc = HardwareBufferDesc {
            width: spec.width,
            height: spec.height,
            layers: 1,
            format: spec.format,
            usage: spec.usage,
            stride: 0,
            rfu0: 0,
            rfu1: 0,
        };
        for _ in 0..spec.pool_len {
            let mut buffer = null_mut();
            // SAFETY: initialized input and valid output, ownership transfers to Pool immediately.
            if unsafe { AHardwareBuffer_allocate(&desc, &mut buffer) } != 0 || buffer.is_null() {
                return Err(OpenErr::step("PRIVATE exact gralloc allocation"));
            }
            pool.0.push(Buffer { buffer, state: BufferState { stream: id, ..Default::default() } });
            let mut actual = std::mem::MaybeUninit::<HardwareBufferDesc>::uninit();
            // SAFETY: live buffer, describes all fields.
            let actual = unsafe {
                AHardwareBuffer_describe(buffer, actual.as_mut_ptr());
                actual.assume_init()
            };
            if actual.width != spec.width
                || actual.height != spec.height
                || actual.layers != 1
                || actual.format != spec.format
                || actual.usage & spec.usage != spec.usage
                || actual.usage & (1 << 14) != 0
                || (id == RECORD_STREAM && actual.usage & 0xff != 0)
                || handle_of(buffer).is_none()
            {
                return Err(OpenErr::step("PRIVATE gralloc contract mismatch"));
            }
        }
    }
    stream().buffers = std::mem::take(&mut pool.0);
    Ok(())
}

pub(super) fn fail(mut st: MutexGuard<'_, Stream>, why: &'static str, err: i32) {
    if st.split.as_ref().is_none_or(|s| s.failed) {
        return;
    }
    st.split.as_mut().unwrap().failed = true;
    st.submitting = false;
    WAKE.notify_all();
    // Raw notify context is logged at the callback (HAL codes are not POSIX errno).
    let split = st.split.as_ref().unwrap();
    cam_log!("hal: PRIVATE probe aborted: {why} ({err}); next_frame={} accepted={} loans={} returned={} preview_reads={} record_reads={} pool={:?}; slots held until flush/close", st.next_frame, split.accepted_requests, split.stats.loan_requests, split.stats.returned_buffers, split.stats.preview_reads, split.stats.record_reads, pool_counts(&st));
    stream_error(st, err.saturating_abs().max(1));
}

/// The HAL may request buffers itself on one, both, or neither stream. Apply the same bounded ownership
/// ledger used by application-supplied buffers. Never loan a CPU/GPU-owned slot.
pub(super) fn allow_loan(st: &Stream, req: &[(i32, i32)]) -> bool {
    let Some(s) = st.split.as_ref() else { return true };
    !s.failed
        && valid_private_requests(req)
        && req.iter().all(|&(stream, _)| match stream {
            PREVIEW_STREAM => s.managed[0],
            RECORD_STREAM => s.managed[1],
            _ => false,
        })
}
/// [pool length, free, consumer-owned] for preview and record, without exposing handles/FDs.
pub(super) fn pool_counts(st: &Stream) -> [[usize; 3]; 2] {
    let mut rows = [[0; 3]; 2];
    for (index, b) in st.buffers.iter().enumerate() {
        let lane = match b.state.stream {
            PREVIEW_STREAM => 0,
            RECORD_STREAM => 1,
            _ => continue,
        };
        rows[lane][0] += 1;
        rows[lane][1] += usize::from(!b.state.held);
        rows[lane][2] += usize::from(st.split.as_ref().is_some_and(|s| s.tracker.reading(index)));
    }
    rows
}

/// Managed AIDL quotas use outstanding HAL loans only; returned but CPU/GPU-owned slots are
/// unavailable locally but do not count against the provider's negotiated maxBuffers.
pub(super) fn managed_limits(st: &Stream) -> Vec<(i32, i32, i32)> {
    let Some(s) = st.split.as_ref() else { return Vec::new() };
    let counts = pool_counts(st);
    [PREVIEW_STREAM, RECORD_STREAM]
        .into_iter()
        .enumerate()
        .filter_map(|(i, id)| {
            let [len, free, reading] = counts[i];
            s.managed[i].then_some((id, s.max_buffers[i], len.saturating_sub(free + reading) as i32))
        })
        .collect()
}

/// A transient shortage caused only by returned buffers held by our independent readers can recover.
/// A record slot may still await a SHUTTER callback, so wait only a short absolute time, release the
/// stream lock during the wait, and never wait for HAL-owned slots. The standalone probe retains
/// its independent 20s process watchdog on synchronous vendor IPC/GL calls.
pub(super) fn await_loan_room(mut st: MutexGuard<'static, Stream>, req: &[(i32, i32)]) -> MutexGuard<'static, Stream> {
    if st.split.is_none() {
        return st;
    }
    let deadline = Instant::now() + Duration::from_millis(30);
    while st.running && allow_loan(&st, req) {
        let counts = pool_counts(&st);
        let mut waiting = false;
        for &(stream, n) in req {
            let i = usize::from(stream == RECORD_STREAM);
            let [len, free, reading] = counts[i];
            let n = n as usize; // allow_loan already validated the request
            let hal_max = st.split.as_ref().unwrap().max_buffers[i] as usize;
            if n > free && n <= free + reading && n <= hal_max.saturating_sub(len.saturating_sub(free + reading)) {
                waiting = true;
            }
        }
        let time = deadline.saturating_duration_since(Instant::now());
        if !waiting || time.is_zero() {
            break;
        }
        let start = Instant::now();
        st = WAKE.wait_timeout(st, time).unwrap_or_else(PoisonError::into_inner).0;
        if let Some(s) = st.split.as_mut() {
            s.stats.loan_reader_wait.note(start.elapsed());
        }
    }
    st
}

/// First eight requests and any response shortage are enough to locate prefetch errors without a flood.
pub(super) fn note_loans(st: &mut Stream, req: &[(i32, i32)], states: &[BufferState], running: bool, status: i32) {
    let Some(s) = st.split.as_mut() else { return };
    s.stats.loan_requests = s.stats.loan_requests.saturating_add(1);
    let seq = s.stats.loan_requests;
    let given = req
        .iter()
        .map(|&(id, _)| {
            let count = st
                .buffers
                .iter()
                .zip(states)
                .filter(|(before, after)| before.state.stream == id && !before.state.held && after.held)
                .count();
            (id, count)
        })
        .collect::<Vec<_>>();
    let complete = running && req.iter().zip(&given).all(|(&(_, n), &(_, count))| n > 0 && n as usize == count);
    if running {
        if complete {
            s.stats.loan_grants = s.stats.loan_grants.saturating_add(1);
        } else {
            s.stats.loan_shortages = s.stats.loan_shortages.saturating_add(1);
        }
        // The callback has serialized its granted states, but no ledger loan
        // has been installed yet. New held slots are necessarily HAL-owned;
        // previously returned slots retain their independent consumer owner.
        let mut hal = [0usize; 2];
        let mut reading = [0usize; 2];
        for (index, state) in states.iter().enumerate().filter(|(_, b)| b.held) {
            let lane = usize::from(state.stream == RECORD_STREAM);
            if s.tracker.reading(index) {
                reading[lane] += 1;
            } else {
                hal[lane] += 1;
            }
        }
        for lane in 0..2 {
            s.stats.peak_hal_loans[lane] = s.stats.peak_hal_loans[lane].max(hal[lane]);
            s.stats.peak_reader_held[lane] = s.stats.peak_reader_held[lane].max(reading[lane]);
        }
    }
    if seq <= 8 || (!complete && st.running) {
        cam_log!("hal: PRIVATE loan seq={seq} request={req:?} granted={given:?} complete={complete} aidl_status={status} request_active={running} next_frame={} pool_len_free_reading={:?}", st.next_frame, pool_counts(st));
    }
}

pub(super) fn note_meta(
    st: &Stream,
    stage: &str,
    frame: u32,
    physical: Option<&str>,
    partial: Option<u32>,
    bytes: &[u8],
) {
    if st.split.is_none() || frame >= 8 || physical.is_some() {
        return;
    }
    // Selected scalar standard keys only. Do not print template contents or arbitrary vendor metadata.
    let active = active_physical_id(bytes).ok().filter(|id| id.len() <= 31);
    let zoom = meta_find(bytes, TAG_CONTROL_ZOOM_RATIO)
        .ok()
        .filter(|e| e.ty == crate::meta::CAM_META_FLOAT && e.count == 1)
        .map(|e| e.f32_at(0));
    let fps = meta_find(bytes, CAM_TAG_AE_TARGET_FPS_RANGE)
        .ok()
        .filter(|e| e.ty == crate::meta::CAM_META_INT32 && e.count == 2)
        .map(|e| [e.i32_at(0), e.i32_at(1)]);
    let crop = meta_find(bytes, TAG_SCALER_CROP_REGION)
        .ok()
        .filter(|e| e.ty == crate::meta::CAM_META_INT32 && e.count == 4)
        .map(|e| std::array::from_fn::<_, 4, _>(|i| e.i32_at(i)));
    let intent = meta_find(bytes, TAG_CONTROL_CAPTURE_INTENT)
        .ok()
        .filter(|e| e.ty == CAM_META_BYTE && e.count == 1)
        .map(|e| e.data[0]);
    let stab = crate::meta::find_unique(bytes, 0x10011)
        .ok()
        .filter(|e| e.ty == CAM_META_BYTE && e.count == 1)
        .map(|e| e.data[0]);
    cam_log!(
        "hal: PRIVATE {stage} frame={frame} bytes={} active_member={active:?} zoom={zoom:?} ae_fps={fps:?} crop={crop:?} intent={intent:?} partial={partial:?} video_stab={stab:?}",
        bytes.len()
    );
}

/// Validate before serializing any buffer handle: an inconsistent ledger must not return
/// a successful binder transaction containing a handle currently sampled by GL.
pub(super) fn valid_pool(st: &Stream, handles: &[Option<NativeHandle>]) -> bool {
    let Some(s) = st.split.as_ref() else {
        return true;
    };
    st.buffers.len() == handles.len()
        && st
            .buffers
            .iter()
            .zip(handles)
            .enumerate()
            .all(|(i, (b, h))| s.tracker.idle(i) != b.state.held && (b.state.sent || h.is_some()))
}
pub(super) fn managed_loans(st: &mut Stream, new: &[BufferState]) -> bool {
    let Some(s) = st.split.as_mut() else { return true };
    st.buffers
        .iter()
        .zip(new)
        .enumerate()
        .all(|(i, (old, new))| old.state.held || !new.held || s.tracker.loan(i, new.stream, None))
}

/// CPU consumer is ONLY the negotiated flexible YUV preview stream; private AHBs can never reach this call.
fn sample_preview(buffer: *mut AHardwareBuffer) -> bool {
    let mut planes = std::mem::MaybeUninit::<HardwareBufferPlanes>::zeroed();
    // SAFETY: release fence signalled; tracker grants exclusive CPU read until successful unlock.
    if unsafe {
        AHardwareBuffer_lockPlanes(
            buffer,
            AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN,
            -1,
            std::ptr::null(),
            planes.as_mut_ptr(),
        )
    } != 0
    {
        return false;
    }
    // SAFETY: lock populated three planes or the plane count test rejects them.
    let planes = unsafe { planes.assume_init() };
    let ok = planes.count == 3
        && planes.planes[..3].iter().all(|p| !p.data.is_null() && p.row_stride > 0 && p.pixel_stride > 0);
    if ok {
        for p in &planes.planes[..3] {
            // SAFETY: each returned nonempty YUV plane at this nonzero geometry contains at least its first sample.
            std::hint::black_box(unsafe { *p.data });
        }
    }
    // SAFETY: synchronous unlock (NULL = no fence returned to caller); only this CPU holds the lock.
    let unlocked = unsafe { AHardwareBuffer_unlock(buffer, null_mut()) } == 0;
    ok && unlocked
}

pub(super) fn returned(mut st: MutexGuard<'static, Stream>, r: Returned) {
    if !st.running || st.split.as_ref().is_none_or(|s| s.failed) {
        return;
    }
    let s = st.split.as_mut().unwrap();
    s.stats.returned_buffers = s.stats.returned_buffers.saturating_add(1);
    if s.stats.returned_buffers <= 16 || !r.fence_ready || (r.result && !r.picture) {
        cam_log!(
            "hal: PRIVATE buffer returned frame={} stream={} id={} result={} picture={} fence_ready={}",
            r.frame,
            r.stream,
            r.id,
            r.result,
            r.picture,
            r.fence_ready
        );
    }
    let Some(i) = usize::try_from(r.id).ok().and_then(|n| n.checked_sub(1)).filter(|&n| n < st.buffers.len()) else {
        cam_log!("hal: PRIVATE invalid returned buffer {r:?}");
        return fail(st, "invalid buffer ID", libc::EPROTO);
    };
    if !r.fence_ready || !st.buffers[i].state.held || st.buffers[i].state.stream != r.stream {
        cam_log!("hal: PRIVATE invalid returned lease {r:?}");
        return fail(st, "unsignalled release fence or invalid stream lease", libc::EPROTO);
    }
    if !r.result {
        if !st.split.as_mut().unwrap().tracker.unused(i, r.stream) {
            return fail(st, "invalid unused buffer return", libc::EPROTO);
        }
        st.buffers[i].state.held = false;
        WAKE.notify_all();
        return;
    }
    if !r.picture || !st.split.as_mut().unwrap().tracker.returned(r.frame, r.stream, i) {
        cam_log!("hal: PRIVATE failed returned output {r:?}");
        return fail(st, "failed, duplicate or unissued output", libc::EPROTO);
    }
    if let Some(age) = st.split.as_mut().unwrap().tracker.paired_return_latency(r.frame) {
        st.split.as_mut().unwrap().stats.issue_to_pair.note(age);
    }
    let buffer = st.buffers[i].buffer;
    if r.stream == PREVIEW_STREAM {
        // The result above proves an exact successful buffer return and a ready release fence.
        // Only the GPU record lane feeds the live Camera.app socket, so after first-pair START
        // we can safely recycle this unused YUV preview without mapping any pixels. Standalone
        // diagnostics never confirm live START and still sample every preview buffer.
        if !st.split.as_ref().unwrap().tracker.preview_sample_required() {
            let split = st.split.as_mut().unwrap();
            if !split.tracker.release_live_preview(r.frame, i) {
                return fail(st, "invalid unsampled live preview release", libc::EPROTO);
            }
            split.stats.preview_released_unread = split.stats.preview_released_unread.saturating_add(1);
            st.buffers[i].state.held = false;
            WAKE.notify_all();
            return;
        }
        st.copying += 1;
        drop(st);
        let start = Instant::now();
        let ok = sample_preview(buffer);
        let elapsed = start.elapsed();
        st = stream();
        st.copying -= 1;
        if let Some(split) = st.split.as_mut() {
            split.stats.preview_timing.note(elapsed);
        }
        WAKE.notify_all();
        if !ok || !st.split.as_mut().is_some_and(|s| s.tracker.read(r.frame, r.stream, i, 0)) {
            cam_log!("hal: PRIVATE preview failure frame={} id={}", r.frame, r.id);
            return fail(st, "independent YUV preview read failed", libc::EIO);
        }
        st.buffers[i].state.held = false;
        let s = st.split.as_mut().unwrap();
        s.stats.preview_reads = s.stats.preview_reads.saturating_add(1);
    } else {
        let job = CopyJob {
            highres: false,
            frame: r.frame,
            buffer: buffer as usize,
            index: i,
            width: st.width,
            height: st.height,
            sink: st.sink.clone(),
            time: 0,
            still: None,
            feedback: st.ae.preview_feedback(&st.caps),
            raw: None,
            zoom_milli: 0,
        };
        if st.video_join.submit(r.frame, job, Instant::now()).is_err() {
            return fail(st, "bounded PRIVATE PTS queue full", libc::ENOBUFS);
        }
    }
    WAKE.notify_all();
}

fn complete_readback(st: &mut Stream, job: &CopyJob, stamp: u64, bytes: usize) -> Result<(), &'static str> {
    let s = st.split.as_mut().ok_or("PRIVATE split state absent")?;
    if !s.tracker.read(job.frame, RECORD_STREAM, job.index, stamp) {
        return Err("record returned without its matching lease or PTS");
    }
    if s.live && !s.pts.commit(stamp) {
        return Err("PRIVATE live sensor timestamp changed while reading");
    }
    s.stats.record_reads = s.stats.record_reads.saturating_add(1);
    if s.stats.record_reads <= 8 {
        cam_log!("hal: PRIVATE readback frame={} sensor_time={stamp} bytes={bytes}", job.frame);
    }
    st.buffers[job.index].state.held = false;
    WAKE.notify_all();
    Ok(())
}

pub(super) fn publish() {
    let (w, h, ds) = {
        let st = stream();
        (st.width, st.height, st.split.as_ref().unwrap().dataspace)
    };
    // Only this dedicated worker creates, uses and drops the EGL context.
    let mut reader = match private_gpu::PrivateReader::new(w as u32, h as u32, ds) {
        Ok(reader) => reader,
        Err(err) => return fail(stream(), "unable to create PRIVATE GPU reader for negotiated dataspace", err),
    };
    // One bounded CPU staging buffer, never a map of the PRIVATE camera buffer.
    cam_log!("hal: PRIVATE GPU reader initialized size={w}x{h} dataspace={ds:#x}");
    let len = w * h * 3 / 2;
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(len).is_err() {
        return fail(stream(), "PRIVATE readback scratch allocation failed", libc::ENOMEM);
    }
    bytes.resize(len, 0u8);
    let mut st = stream();
    if !st.running || st.split.as_ref().is_none_or(|s| s.failed) {
        return;
    }
    st.split.as_mut().unwrap().gpu_ready = true;
    WAKE.notify_all();
    while st.running && st.split.as_ref().is_some_and(|s| !s.failed) {
        let Stream { video_join, logical_frames, .. } = &mut *st;
        let next =
            video_join.poll_with_evidence(Instant::now(), |f| logical_frames.as_ref().is_none_or(|l| l.reported(f)));
        match next {
            shutter_join::Poll::Ready(job, stamp) => {
                let s = st.split.as_mut().unwrap();
                if s.live {
                    let decision = s.pts.inspect(stamp);
                    if decision != PtsDecision::Accept {
                        let previous = s.pts.last();
                        let streak = s.pts.streak();
                        if !s.tracker.discard_stale_record(job.frame, job.index) {
                            return fail(st, "invalid stale PRIVATE record lease", libc::EPROTO);
                        }
                        // The callback already verified its real returned buffer and release fence.
                        // No GPU read or synthetic timestamp; free precisely this unused record.
                        st.buffers[job.index].state.held = false;
                        WAKE.notify_all();
                        cam_log!("hal: PRIVATE stale sensor timestamp frame={} sensor_time={stamp} previous={previous} consecutive={streak}", job.frame);
                        if decision == PtsDecision::Fail {
                            return fail(st, "persistent non-monotonic PRIVATE sensor timestamp", libc::EPROTO);
                        }
                        continue;
                    }
                }
                // Exact live UHD30/60 and FHD60 use the packed path; diagnostics and
                // FHD30 retain staging. An unsupported sink must not call the packed producer.
                let direct = s.direct_packed;
                st.copying += 1;
                drop(st);
                let mut actual = None;
                let mut gpu_elapsed = None;
                let mut complete = false;
                let mut why = "PRIVATE sink rejected direct frame";
                let mut produce = |out: &mut [u8]| {
                    if gpu_elapsed.is_some() {
                        why = "PRIVATE sink invoked producer more than once";
                        return Err(libc::EPROTO);
                    }
                    let start = Instant::now();
                    // SAFETY: the result fence completed and the tracker keeps the AHB
                    // exclusively consumer-owned until this synchronous readback completes.
                    // The destination is a caller-owned packed slice, valid for this call.
                    let read = unsafe { reader.read_nv12(job.buffer as *mut AHardwareBuffer, out) };
                    let elapsed = start.elapsed();
                    gpu_elapsed = Some(elapsed);
                    let mut st = stream();
                    if let Some(s) = st.split.as_mut() {
                        s.stats.readback_timing.note(elapsed);
                    }
                    if let Err(err) = read {
                        why = "failed to import/read negotiated PRIVATE AHB";
                        cam_log!(
                            "hal: PRIVATE GPU failure frame={} id={} sensor_time={stamp}",
                            job.frame,
                            job.index + 1
                        );
                        return Err(err);
                    }
                    if !st.running || st.split.as_ref().is_none_or(|s| s.failed) {
                        return Err(libc::ECANCELED);
                    }
                    if !st.split.as_ref().unwrap().tracker.can_read(job.frame, RECORD_STREAM, job.index, stamp) {
                        why = "record returned without its matching lease or PTS";
                        return Err(libc::EPROTO);
                    }
                    let (role, zoom) =
                        st.logical_frames.as_ref().map_or((None, 0), |l| (l.role(job.frame), l.zoom_milli(job.frame)));
                    actual = role;
                    let mut feedback = job.feedback;
                    if let Some(role) = actual {
                        feedback |= (role as u32) << 12;
                        if Some(role) != st.last_reported_role {
                            st.last_reported_role = Some(role);
                            cam_log!("hal: PRIVATE logical member returned frame={} sensor_ns={stamp} parent={:?} actual_role={role:?}", job.frame, st.active_id);
                        }
                    }
                    // The destination is caller-owned packed CPU pixels: the
                    // synchronous readback is finished and the ring publication
                    // does not refer to the AHB afterward.
                    // Return its physical lease immediately, including on the
                    // direct-ring route. The exact frame/PTS read evidence stays
                    // in Tracker; publication is recorded only after the sink
                    // commits. `copying` remains held over the whole operation
                    // so STOP/CLOSE cannot outlive the producer or sink.
                    if let Err(reason) = complete_readback(&mut st, &job, stamp, out.len()) {
                        why = reason;
                        return Err(libc::EPROTO);
                    }
                    complete = true;
                    Ok((feedback, zoom))
                };
                let write_started = Instant::now();
                let direct_result = if direct {
                    job.sink.as_ref().map_or(Ok(PackedWrite::Unsupported), |sink| {
                        sink.write_packed_nv12_with_zoom((w, h), stamp, &mut produce)
                    })
                } else {
                    Ok(PackedWrite::Unsupported)
                };
                let was_direct = matches!(direct_result, Ok(PackedWrite::Committed));
                let direct_elapsed = write_started.elapsed();
                let (outcome, publish_elapsed) = match direct_result {
                    Ok(PackedWrite::Committed) => {
                        (Ok(true), direct_elapsed.saturating_sub(gpu_elapsed.unwrap_or_default()))
                    }
                    Ok(PackedWrite::Unsupported) => match produce(&mut bytes) {
                        Ok((feedback, zoom_milli)) => {
                            let (y, uv) = bytes.split_at(w * h);
                            let img = Yuv {
                                y,
                                cb: &uv[..uv.len() - 1],
                                cr: &uv[1..],
                                y_stride: w,
                                c_stride: w,
                                c_step: 2,
                                width: w,
                                height: h,
                            };
                            let start = Instant::now();
                            if let Some(sink) = job.sink.as_ref() {
                                sink.frame_with_zoom(&img, stamp, feedback, zoom_milli);
                            }
                            (Ok(job.sink.is_some()), start.elapsed())
                        }
                        Err(err) => (Err(err), Duration::ZERO),
                    },
                    Err(err) => (Err(err), Duration::ZERO),
                };
                st = stream();
                st.copying -= 1;
                WAKE.notify_all();
                if !st.running || st.split.as_ref().is_none_or(|s| s.failed) {
                    return;
                }
                match outcome {
                    Err(err) => return fail(st, why, err),
                    Ok(published) => {
                        if !complete {
                            return fail(st, "PRIVATE sink did not complete the record readback", libc::EPROTO);
                        }
                        // The physical slot may already belong to a later
                        // capture. Never inspect or release it again here.
                        let s = st.split.as_mut().unwrap();
                        if was_direct {
                            s.stats.direct_ring_reads = s.stats.direct_ring_reads.saturating_add(1);
                        }
                        if published {
                            // Direct producer elapsed excludes GL readback; includes ring
                            // reservation, real member lookup, ownership and publication.
                            s.stats.publish_timing.note(publish_elapsed);
                            if s.live && !s.tracker.published(job.frame, stamp, actual.is_some()) {
                                return fail(st, "PRIVATE live sink publication lost frame identity", libc::EPROTO);
                            }
                            if let Some(progress) = &s.progress {
                                progress.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        WAKE.notify_all();
                    }
                }
            }
            shutter_join::Poll::Expired(_) => {
                return fail(st, "PRIVATE result missing matching sensor SHUTTER", libc::ETIMEDOUT);
            }
            shutter_join::Poll::Wait(Some(t)) => {
                st = WAKE.wait_timeout(st, t).unwrap_or_else(PoisonError::into_inner).0
            }
            shutter_join::Poll::Wait(None) => st = WAKE.wait(st).unwrap_or_else(PoisonError::into_inner),
        }
    }
}
struct Loan {
    idx: usize,
    handle: Option<NativeHandle>,
}
fn request(loan: &Option<Loan>) -> RequestBuffer<'_> {
    match loan {
        None => RequestBuffer::HalAsks,
        Some(l) => RequestBuffer::Ours { id: l.idx as i64 + 1, handle: l.handle.as_ref() },
    }
}
pub(super) fn submit_split() {
    let mut st = stream();
    while st.submitting {
        let frame = st.next_frame;
        let s = st.split.as_ref().unwrap();
        if s.failed {
            return;
        }
        // Context/shader construction and scratch allocation can be expensive. Do not put any
        // frame in flight until the only record consumer is initialized successfully.
        if !s.gpu_ready {
            st = WAKE.wait(st).unwrap_or_else(PoisonError::into_inner);
            continue;
        }
        let managed = s.managed;
        let streams = [PREVIEW_STREAM, RECORD_STREAM];
        let pos = streams.map(|stream| st.buffers.iter().position(|b| b.state.stream == stream && !b.state.held));
        let tracker_room = s.tracker.room();
        let pool_wait = (0..2).any(|i| !managed[i] && pos[i].is_none());
        if !tracker_room || pool_wait {
            // Diagnostic caller has an independent process wall deadline including firmware hangs.
            let pending_cap = !tracker_room && s.tracker.managed_pending_limit().is_some();
            let start = Instant::now();
            st = WAKE.wait(st).unwrap_or_else(PoisonError::into_inner);
            if let Some(s) = st.split.as_mut() {
                s.stats.room_wait_timing.note(start.elapsed());
                if pending_cap {
                    s.stats.pending_cap_waits = s.stats.pending_cap_waits.saturating_add(1);
                } else {
                    s.stats.other_room_waits = s.stats.other_room_waits.saturating_add(1);
                }
            }
            continue;
        }
        let Some(next) = frame.checked_add(1) else { return fail(st, "request sequence exhausted", libc::EOVERFLOW) };
        let mut loans = [None, None];
        let split = st.split.as_mut().unwrap();
        // Actual room immediately before an issued request, not notifications
        // or waiting time. A no-batch policy can still quantify the opportunity.
        let credits = split.tracker.managed_credits();
        if !split.tracker.issue(frame) {
            return fail(st, "invalid issued frame", libc::EPROTO);
        }
        if let Some(credits) = credits {
            split.stats.credits_at_submit[credits] = split.stats.credits_at_submit[credits].saturating_add(1);
        }
        for i in 0..2 {
            if managed[i] {
                continue;
            }
            let idx = pos[i].unwrap();
            let handle = if st.buffers[idx].state.sent {
                None
            } else {
                let Some(handle) = handle_of(st.buffers[idx].buffer) else {
                    return fail(st, "missing gralloc handle", libc::EIO);
                };
                Some(handle)
            };
            if !st.split.as_mut().unwrap().tracker.loan(idx, streams[i], Some(frame)) {
                return fail(st, "double-issued buffer", libc::EPROTO);
            }
            st.buffers[idx].state.held = true;
            st.buffers[idx].state.sent = true; // reply may race callbacks; abort entire session if submission is ambiguous
            loans[i] = Some(Loan { idx, handle });
        }
        st.next_frame = next;
        let settings = std::mem::take(&mut st.settings);
        st.queue_af_idle_reset(&settings);
        if frame < 8 {
            if !settings.is_empty() {
                note_meta(&st, "request-metadata", frame, None, None, &settings);
            }
            let ids = loans.each_ref().map(|loan| loan.as_ref().map_or(0, |l| l.idx + 1));
            cam_log!("hal: PRIVATE submit frame={frame} targets={streams:?} buffered_ids={ids:?} settings_bytes={} pool={:?}", settings.len(), pool_counts(&st));
        }
        let session = st.session;
        // Register this sole committed invocation before releasing STREAM.
        // Stop may FLUSH concurrently after closing submissions; the final
        // ordinary FLUSH after join still covers a call starting in the race.
        st.split.as_mut().unwrap().submit_lifecycle.begin();
        drop(st);
        let start = Instant::now();
        let reply = call(session, SESSION_PROCESS_REQUEST, "PRIVATE capture request", |p| {
            private_video::write_request(p, frame, &settings, request(&loans[0]), request(&loans[1]))
        });
        let elapsed = start.elapsed();
        st = stream();
        if let Some(s) = st.split.as_mut() {
            s.stats.submit_timing.note(elapsed);
        }
        let accepted = reply.is_some_and(|r| accepted_single_request(&mut AParcelRef(r.0 .0)));
        let stopping = !st.running && !st.submitting;
        let s = st.split.as_mut().unwrap();
        match s.submit_lifecycle.finish(accepted, stopping) {
            SubmitCompletion::Accepted => (),
            SubmitCompletion::StoppedByPreflush => {
                // A deliberately canceled/failed stop RPC is not a live
                // picture, accepted request, or reusable lease. No reissue:
                // authoritative final FLUSH/CLOSE still runs after this join.
                s.stats.stop_preflush_rejected = s.stats.stop_preflush_rejected.saturating_add(1);
                WAKE.notify_all();
                return;
            }
            SubmitCompletion::Rejected => {
                cam_log!("hal: PRIVATE submit rejected frame={frame} targets={streams:?}");
                return fail(st, "HAL did not accept exactly one PRIVATE request", libc::EIO);
            }
        }
        s.accepted_requests = s.accepted_requests.saturating_add(1);
        WAKE.notify_all(); // START also requires the real request's accepted count
        if frame < 8 {
            cam_log!("hal: PRIVATE submit accepted frame={frame}");
        }
    }
}
