// SPDX-License-Identifier: MIT
//! Two outputs may arrive in either order and in different CaptureResults. Bind both to the issued frame,
//! keep every buffer unavailable until its own consumer is done, and audit only the requested sample window.
use std::time::{Duration, Instant};

// Only the already enabled, fully managed UHD60 session with both eight-buffer
// local pools and valid depth gets four additional bufferless request credits.
pub(super) const MAX_MANAGED_PENDING: usize = 12;
// ShutterJoin and FrameRoles both keep 64 exact-frame entries. A stalled active
// lease must never be aged out of either in the widened window.
const LIVE_HISTORY: u32 = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Owner {
    Idle,
    Hal(Option<u32>),
    Reading(u32),
}
#[derive(Clone, Copy, Default)]
struct Evidence {
    frame: Option<u32>,
    pts: u64,
    preview: bool,
    published_with_member: Option<bool>,
    issued_at: Option<Instant>,
    shutter_observed: bool,
    both_returns_observed: bool,
}
struct Pending {
    frame: u32,
    mask: u8,
}
/// Live sensor timestamps must remain strictly increasing. A single delayed or
/// duplicated sample may be dropped, but a persistent reset must fail closed.
#[derive(Default)]
pub(super) struct LivePts {
    last: u64,
    consecutive_rejected: u32,
    rejected: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PtsDecision {
    Accept,
    Drop,
    Fail,
}
impl LivePts {
    pub fn inspect(&mut self, stamp: u64) -> PtsDecision {
        if stamp > self.last {
            return PtsDecision::Accept;
        }
        self.consecutive_rejected = self.consecutive_rejected.saturating_add(1);
        self.rejected = self.rejected.saturating_add(1);
        // One complete local in-flight window of bad timestamps is enough:
        // do not let a provider clock reset indefinitely starve live Camera.app.
        if self.consecutive_rejected >= 8 {
            PtsDecision::Fail
        } else {
            PtsDecision::Drop
        }
    }

    pub fn commit(&mut self, stamp: u64) -> bool {
        if stamp <= self.last {
            return false;
        }
        self.last = stamp;
        self.consecutive_rejected = 0;
        true
    }
    pub fn last(&self) -> u64 {
        self.last
    }
    pub fn rejected(&self) -> u64 {
        self.rejected
    }
    pub fn streak(&self) -> u32 {
        self.consecutive_rejected
    }
}

/// State of the one existing synchronous submit RPC. The widened route may
/// need a concurrent AIDL FLUSH to break vendor-controlled backpressure at
/// stop. This state grants no additional request/loan credit.
#[derive(Default)]
pub(super) struct SubmitLifecycle {
    in_flight: bool,
    preflush_requested: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SubmitCompletion {
    Accepted,
    Rejected,
    StoppedByPreflush,
}
impl SubmitLifecycle {
    pub fn begin(&mut self) {
        debug_assert!(!self.in_flight);
        self.in_flight = true;
    }
    /// AIDL explicitly permits FLUSH concurrently with processCaptureRequest.
    /// The caller has already closed submission and will still perform the
    /// ordinary final FLUSH/CLOSE after joining the sole submitter.
    pub fn request_stop_preflush(&mut self, widened: bool) -> bool {
        if widened && self.in_flight {
            self.preflush_requested = true;
            true
        } else {
            false
        }
    }
    pub fn finish(&mut self, accepted: bool, stopping: bool) -> SubmitCompletion {
        debug_assert!(self.in_flight);
        self.in_flight = false;
        let preflush_requested = std::mem::take(&mut self.preflush_requested);
        if accepted {
            SubmitCompletion::Accepted
        } else if stopping && preflush_requested {
            SubmitCompletion::StoppedByPreflush
        } else {
            SubmitCompletion::Rejected
        }
    }
}

pub(super) struct Tracker {
    preview_count: usize,
    fps: i32,
    slots: Vec<Owner>,
    frames: Vec<Pending>,
    recent: [Evidence; 256],
    live_start_proven: bool,
    managed_pending_limit: Option<usize>,
    peak_pending: usize,
}
impl Tracker {
    pub fn new(preview: usize, record: usize, fps: i32) -> Option<Self> {
        (matches!(fps, 24 | 30 | 60) && (1..=8).contains(&preview) && (1..=8).contains(&record)).then(|| Self {
            preview_count: preview,
            fps,
            slots: vec![Owner::Idle; preview + record],
            frames: Vec::with_capacity(preview + record),
            recent: [Evidence::default(); 256],
            live_start_proven: false,
            managed_pending_limit: None,
            peak_pending: 0,
        })
    }
    /// For the opt-in 60 FPS live route *only*, independently limit the number of submitted
    /// captures awaiting outputs when both streams negotiate HAL buffer management. AIDL
    /// maxBuffers limits simultaneously HAL-owned buffers, not the number of queued requests
    /// without buffers. The existing per-stream loan ledger still bounds physical allocation.
    ///
    /// The camera's pipelineMaxDepth characteristic counts processing stages between
    /// exposure and availability, not the queued requests awaiting exposure. HAL buffer
    /// management explicitly removes the framework's maxBuffers-based submit throttle
    /// and requires the provider to backpressure processCaptureRequest instead:
    /// https://source.android.com/docs/core/camera/buffer-management-api
    /// https://android.googlesource.com/platform/system/media/+/master/camera/docs/metadata_definitions.xml
    ///
    /// First retain the established empty-pool pending window (at most 8)
    /// for all previously qualified routes. A later narrow opt-in may widen
    /// it for the measured 8/8 live 60 FPS paths; neither queue size nor actual
    /// 60 FPS is an advertised capability.
    pub fn enable_managed_window(&mut self, managed: [bool; 2], depth: Option<u8>) -> Option<usize> {
        if managed != [true; 2] || self.peak_pending != 0 || self.slots.iter().any(|o| *o != Owner::Idle) {
            return None;
        }
        let baseline = self.preview_count.min(self.slots.len() - self.preview_count).min(8);
        if baseline < 2 || depth.is_none_or(|d| usize::from(d) < baseline) {
            return None;
        }
        self.managed_pending_limit = Some(baseline);
        self.managed_pending_limit
    }
    /// Refine the existing live 60 FPS managed window only for the measured
    /// negotiated 8/8 maxBuffers shape, not a larger HAL max clamped locally.
    pub fn extend_managed_window(&mut self, negotiated: [i32; 2]) -> Option<usize> {
        if self.fps == 60
            && negotiated == [8, 8]
            && self.managed_pending_limit == Some(8)
            && self.peak_pending == 0
            && self.slots.iter().all(|o| *o == Owner::Idle)
        {
            self.managed_pending_limit = Some(MAX_MANAGED_PENDING);
        }
        self.managed_pending_limit
    }

    pub fn managed_pending_limit(&self) -> Option<usize> {
        self.managed_pending_limit
    }

    /// Observation only: vacant pending-request slots, independent of buffer loans.
    pub fn managed_credits(&self) -> Option<usize> {
        self.managed_pending_limit.map(|limit| limit.saturating_sub(self.frames.len()))
    }

    pub fn peak_pending(&self) -> usize {
        self.peak_pending
    }

    /// Unreturned targets plus unfinished consumers must fit the actual pool on each lane.
    /// Submit the unchanged pair of outputs on every request, and retain buffers until their
    /// CPU/GPU reader has finished. HAL prefetch loans do not themselves represent extra captures.
    pub fn room(&self) -> bool {
        if let Some(limit) = self.managed_pending_limit {
            // Both outputs must be returned before advancing this count. Consumers may
            // still own their returned slots; the actual loan allocator will not reuse them.
            return self.frames.len() < limit;
        }
        let (preview, record) = self.slots.split_at(self.preview_count);
        let room = |bit: u8, slots: &[Owner]| {
            self.frames.iter().filter(|p| p.mask & bit != 0).count()
                + slots.iter().filter(|o| matches!(o, Owner::Reading(_))).count()
                < slots.len()
        };
        room(2, record) && room(1, preview)
    }
    pub fn issue(&mut self, frame: u32) -> bool {
        if !self.room() || self.frames.iter().any(|p| p.frame == frame) {
            return false;
        }
        let ledger_slot = frame as usize % self.recent.len();
        if self.managed_pending_limit.is_some() {
            // Neither a ledger wrap nor the shorter logical/SHUTTER history in
            // widened mode may erase an outstanding callback or consumer.
            let widened = self.managed_pending_limit == Some(MAX_MANAGED_PENDING);
            let conflicts = |old: u32| {
                old as usize % self.recent.len() == ledger_slot
                    || (widened && frame.checked_sub(old).is_none_or(|age| age >= LIVE_HISTORY))
            };
            if self.frames.iter().any(|p| conflicts(p.frame))
                || self.slots.iter().any(|o| matches!(o, Owner::Reading(old) if conflicts(*old)))
            {
                return false;
            }
        }
        self.frames.push(Pending { frame, mask: 3 });
        self.peak_pending = self.peak_pending.max(self.frames.len());
        self.recent[ledger_slot] = Evidence {
            frame: Some(frame),
            issued_at: self.managed_pending_limit.map(|_| Instant::now()),
            ..Default::default()
        };
        true
    }
    /// CPU-observed delay from issue to first exact-frame SHUTTER callback.
    /// Missing, duplicate, or stale notifications never manufacture a sample.
    pub fn first_shutter_latency(&mut self, frame: u32) -> Option<Duration> {
        let e = &mut self.recent[frame as usize % 256];
        if e.frame != Some(frame) || e.shutter_observed {
            return None;
        }
        let issued = e.issued_at?;
        e.shutter_observed = true;
        Some(issued.elapsed())
    }
    /// Only after both successfully validated output callbacks have retired
    /// the request. This does not imply a completed CPU/GPU consumer.
    pub fn paired_return_latency(&mut self, frame: u32) -> Option<Duration> {
        if self.frames.iter().any(|p| p.frame == frame) {
            return None;
        }
        let e = &mut self.recent[frame as usize % 256];
        if e.frame != Some(frame) || e.both_returns_observed {
            return None;
        }
        let issued = e.issued_at?;
        e.both_returns_observed = true;
        Some(issued.elapsed())
    }
    fn tag(&self, index: usize) -> Option<i32> {
        (index < self.slots.len()).then_some(if index < self.preview_count { 0 } else { 2 })
    }
    pub fn idle(&self, index: usize) -> bool {
        self.slots.get(index) == Some(&Owner::Idle)
    }
    pub fn reading(&self, index: usize) -> bool {
        matches!(self.slots.get(index), Some(Owner::Reading(_)))
    }
    pub fn loan(&mut self, index: usize, stream: i32, frame: Option<u32>) -> bool {
        if self.tag(index) != Some(stream) || self.slots[index] != Owner::Idle {
            return false;
        }
        self.slots[index] = Owner::Hal(frame);
        true
    }
    pub fn unused(&mut self, index: usize, stream: i32) -> bool {
        if self.tag(index) != Some(stream) || self.slots[index] != Owner::Hal(None) {
            return false;
        }
        self.slots[index] = Owner::Idle;
        true
    }
    pub fn returned(&mut self, frame: u32, stream: i32, index: usize) -> bool {
        if self.tag(index) != Some(stream) || !matches!(self.slots[index],Owner::Hal(f) if f.is_none()||f==Some(frame))
        {
            return false;
        }
        let Some(p) = self.frames.iter().position(|p| p.frame == frame) else { return false };
        let bit = if stream == 0 { 1 } else { 2 };
        if self.frames[p].mask & bit == 0 {
            return false;
        }
        self.frames[p].mask &= !bit;
        if self.frames[p].mask == 0 {
            self.frames.swap_remove(p);
        }
        self.slots[index] = Owner::Reading(frame);
        true
    }
    fn owns_return(&self, frame: u32, stream: i32, index: usize) -> bool {
        self.tag(index) == Some(stream)
            && self.slots[index] == Owner::Reading(frame)
            && self.recent[frame as usize % 256].frame == Some(frame)
    }

    pub fn can_read(&self, frame: u32, stream: i32, index: usize, time: u64) -> bool {
        self.owns_return(frame, stream, index) && (stream != 2 || time != 0)
    }

    pub fn read(&mut self, frame: u32, stream: i32, index: usize, time: u64) -> bool {
        if !self.can_read(frame, stream, index, time) {
            return false;
        }
        let slot = &mut self.recent[frame as usize % 256];
        if stream == 0 {
            slot.preview = true;
        } else {
            slot.pts = time;
        }
        self.slots[index] = Owner::Idle;
        true
    }
    /// A live preview is not delivered to the guest (only the recording NV12 lane is). Once
    /// START has been proven by a *sampled* paired frame, later successful preview outputs
    /// can be released without CPU mapping, after the caller verifies the result/release fence.
    /// Do not mark these as sampled: dedicated diagnostics and first-frame proof use real reads.
    pub fn release_live_preview(&mut self, frame: u32, index: usize) -> bool {
        self.live_start_proven && self.release_unread(frame, 0, index)
    }

    /// Drop a successful, fence-ready returned record with a stale PTS without
    /// mapping, publishing, or marking it as read evidence. Caller is live-only.
    pub fn discard_stale_record(&mut self, frame: u32, index: usize) -> bool {
        self.release_unread(frame, 2, index)
    }

    fn release_unread(&mut self, frame: u32, stream: i32, index: usize) -> bool {
        if !self.owns_return(frame, stream, index) {
            return false;
        }
        self.slots[index] = Owner::Idle;
        true
    }

    pub fn preview_sample_required(&self) -> bool {
        !self.live_start_proven
    }

    /// Explicitly finish the live START proof; only after request acceptance. This changes
    /// preview handling for this tracker instance, not for standalone diagnostic sessions.
    pub fn confirm_live_start(&mut self, accepted_requests: u32) -> Option<(u32, u64)> {
        let paired = self.first_live_frame().filter(|(frame, _)| accepted_requests > *frame)?;
        self.live_start_proven = true;
        Some(paired)
    }

    /// Live start may acknowledge only after the same frame has reached the actual sink with
    /// real SHUTTER and independently observed member feedback; its separate preview must also
    /// have been successfully sampled. A preview finishing after the record is valid evidence.
    pub fn published(&mut self, frame: u32, pts: u64, member_known: bool) -> bool {
        let slot = &mut self.recent[frame as usize % 256];
        if pts == 0 || slot.frame != Some(frame) || slot.pts != pts || slot.published_with_member.is_some() {
            return false;
        }
        slot.published_with_member = Some(member_known);
        true
    }
    pub fn first_live_frame(&self) -> Option<(u32, u64)> {
        self.recent
            .iter()
            .filter_map(|e| {
                if e.preview && e.published_with_member == Some(true) && e.pts != 0 {
                    Some((e.frame?, e.pts))
                } else {
                    None
                }
            })
            .min_by_key(|(frame, _)| *frame)
    }

    pub fn evidence(&self, times: &[u64]) -> Result<Option<(u64, u64)>, &'static str> {
        if !(60..=120).contains(&times.len()) || times.contains(&0) {
            return Err("invalid record PTS range");
        }
        let mut candidates = self.recent.iter().filter(|e| e.pts == times[0]);
        let Some(first) = candidates.next().and_then(|e| e.frame) else { return Ok(None) };
        if candidates.next().is_some() {
            return Err("ambiguous first PRIVATE record PTS");
        }
        let mut previews = 0;
        for (i, &t) in times.iter().enumerate() {
            let frame = first.checked_add(i as u32).ok_or("wrapped PRIVATE frame")?;
            let e = self.recent[frame as usize % 256];
            if e.frame != Some(frame) || e.pts != t {
                return Err("PRIVATE readback not correlated to consecutive capture frames");
            }
            if !e.preview {
                return Ok(None);
            }
            previews += 1;
        }
        Ok(Some((previews, times.len() as u64)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn issue_pair(t: &mut Tracker, frame: u32, preview: usize, record: usize) {
        assert!(t.issue(frame), "issue {frame}");
        assert!(t.loan(preview, 0, None), "preview {frame}");
        assert!(t.loan(record, 2, None), "record {frame}");
    }

    #[test]
    fn live_pts_drops_reordered_and_duplicate_stamps_but_never_rewrites_them() {
        let mut pts = LivePts::default();
        assert_eq!(pts.inspect(100), PtsDecision::Accept);
        assert!(pts.commit(100));
        for stale in [90, 100, 0] {
            assert_eq!(pts.inspect(stale), PtsDecision::Drop);
            assert_eq!(pts.last(), 100);
            assert!(!pts.commit(stale));
        }
        assert_eq!(pts.rejected(), 3);
        assert_eq!(pts.inspect(110), PtsDecision::Accept);
        assert!(pts.commit(110));
        assert_eq!(pts.streak(), 0);
        // Persistent reset fails rather than producing empty or fabricated output.
        for _ in 0..7 {
            assert_eq!(pts.inspect(1), PtsDecision::Drop);
        }
        assert_eq!(pts.inspect(2), PtsDecision::Fail);
        assert_eq!(pts.last(), 110);
    }

    #[test]
    fn stale_record_is_recycled_without_read_evidence_or_wrong_slot_release() {
        let mut t = Tracker::new(1, 1, 60).unwrap();
        issue_pair(&mut t, 1, 0, 1);
        assert!(!t.discard_stale_record(1, 1)); // HAL still owns
        assert!(t.returned(1, 2, 1));
        assert!(t.returned(1, 0, 0));
        assert!(!t.discard_stale_record(0, 1)); // wrong frame
        assert!(!t.discard_stale_record(1, 0)); // wrong stream
        assert!(t.read(1, 0, 0, 0));
        assert!(t.discard_stale_record(1, 1));
        assert!(t.idle(1));
        assert!(!t.discard_stale_record(1, 1));
        assert!(!t.published(1, 100, true));
        assert_eq!(t.first_live_frame(), None);
        assert!(t.issue(2));
        assert!(t.loan(1, 2, None)); // same slot can carry a later real frame
    }

    #[test]
    fn no_reuse_or_double_release_with_independent_callbacks() {
        let mut t = Tracker::new(1, 1, 60).unwrap();
        assert!(t.issue(0));
        assert!(t.loan(0, 0, None));
        assert!(t.loan(1, 2, Some(0)));
        assert!(!t.returned(1, 2, 1));
        assert!(t.returned(0, 2, 1));
        assert!(!t.room());
        assert!(!t.unused(1, 2));
        assert!(!t.idle(1));
        assert!(!t.loan(1, 2, None));
        assert!(!t.returned(0, 2, 1));
        assert!(t.returned(0, 0, 0));
        assert!(!t.room());
        assert!(!t.read(0, 2, 0, 42));
        assert!(t.read(0, 2, 1, 42));
        assert!(t.read(0, 0, 0, 0));
        assert!(t.idle(1));
        assert!(!t.idle(100));
        assert!(t.issue(1));
        assert!(t.loan(1, 2, None));
        assert!(t.unused(1, 2));
    }
    #[test]
    fn completed_readback_can_release_physical_slot_before_exact_sink_publication() {
        let mut t = Tracker::new(1, 1, 60).unwrap();
        // A successful readback creates frame/PTS evidence, not a sink
        // publication. The reader has finished with the physical buffer.
        issue_pair(&mut t, 0, 0, 1);
        assert!(t.returned(0, 0, 0));
        assert!(t.returned(0, 2, 1));
        assert!(t.read(0, 0, 0, 0));
        assert!(t.read(0, 2, 1, 10));
        assert!(t.idle(1));
        assert_eq!(t.first_live_frame(), None);
        assert_eq!(t.confirm_live_start(1), None);

        // The HAL can request the same gralloc slot for a later capture
        // before the earlier CPU-packed ring reservation finishes. It may
        // even return that new capture while the original sink is publishing.
        issue_pair(&mut t, 1, 0, 1);
        assert!(t.returned(1, 2, 1));
        assert!(t.reading(1));
        assert!(!t.can_read(0, 2, 1, 10));
        assert!(!t.read(0, 2, 1, 10)); // stale second release cannot recycle the new owner
        assert!(!t.published(1, 10, true)); // no substitute frame or PTS
        assert!(!t.published(0, 20, true));
        assert!(t.published(0, 10, true)); // exact earlier independent CPU copy
        assert!(!t.published(0, 10, true)); // exactly one sink publication
        assert!(t.reading(1));
        assert!(t.can_read(1, 2, 1, 20));
        assert_eq!(t.confirm_live_start(1), Some((0, 10)));

        // Completing the next real readback still requires its own sink
        // receipt, with no coupling to the earlier publication's slot.
        assert!(t.returned(1, 0, 0));
        assert!(t.release_live_preview(1, 0));
        assert!(t.read(1, 2, 1, 20));
        assert!(t.idle(1));
        assert!(t.published(1, 20, true));
    }

    #[test]
    fn preview_returns_must_match_the_record_window_even_after_out_of_order_results() {
        for fps in [24, 30, 60] {
            let mut t = Tracker::new(2, 2, fps).unwrap();
            let mut stamps = Vec::new();
            for f in 7..=126 {
                let pts = f as u64 * 123;
                stamps.push(pts);
                assert!(t.issue(f));
                assert!(t.loan(2, 2, None));
                assert!(t.loan(0, 0, Some(f)));
                assert!(t.returned(f, 0, 0));
                if f < 126 {
                    assert!(t.preview_sample_required());
                    assert!(!t.release_live_preview(f, 0));
                    assert!(t.read(f, 0, 0, 0));
                }
                assert!(t.returned(f, 2, 2));
                assert!(t.read(f, 2, 2, pts));
            }
            assert_eq!(t.evidence(&stamps), Ok(None));
            assert!(t.read(126, 0, 0, 0));
            assert_eq!(t.evidence(&stamps), Ok(Some((120, 120))));
            stamps.swap(17, 18);
            assert!(t.evidence(&stamps).is_err());
        }
    }
    #[test]
    fn every_repeating_request_targets_both_and_larger_pool_still_bounded() {
        let mut t = Tracker::new(8, 6, 60).unwrap();
        for frame in 0..6u32 {
            issue_pair(&mut t, frame, frame as usize, 8 + frame as usize);
            assert!(t.returned(frame, 0, frame as usize));
            assert!(t.read(frame, 0, frame as usize, 0));
            assert!(t.returned(frame, 2, 8 + frame as usize));
        }
        assert!(!t.room());
        assert!(t.reading(11));
        assert!(t.read(3, 2, 11, 100));
        assert!(!t.reading(11));
        assert!(t.issue(6));
        assert!(!t.issue(7));
    }
    #[test]
    fn managed_request_credit_is_separate_from_exclusive_buffer_ownership() {
        let mut t = Tracker::new(8, 8, 60).unwrap();
        assert_eq!(t.enable_managed_window([true, true], Some(8)), Some(8));
        for frame in 0..8u32 {
            assert!(t.issue(frame));
        }
        assert_eq!(t.peak_pending(), 8);
        assert!(!t.room());
        assert!(!t.issue(8));
        assert!(t.loan(0, 0, None));
        assert!(t.loan(8, 2, None));
        // Unused HAL buffer and partial paired result cannot retire their request.
        assert!(t.unused(0, 0));
        assert!(!t.room());
        assert!(t.loan(0, 0, None));
        assert!(t.returned(0, 0, 0));
        assert!(!t.room());
        assert!(t.returned(0, 2, 8));
        // Both results are returned, but their exclusive readers still own both slots.
        assert!(t.reading(0));
        assert!(t.reading(8));
        assert!(t.room());
        assert!(t.issue(8));
        assert!(!t.room());
        assert!(!t.loan(0, 0, None));
        assert!(!t.loan(8, 2, None));
        assert!(!t.returned(8, 2, 8));
        assert!(t.read(0, 0, 0, 0));
        assert!(t.read(0, 2, 8, 42));
        assert!(t.loan(0, 0, None));
        assert!(t.loan(8, 2, None));
        assert!(t.returned(8, 2, 8));
        assert!(t.returned(8, 0, 0));
        assert!(t.issue(9));
        assert_eq!(t.peak_pending(), 8);
    }

    #[test]
    fn widened_requests_do_not_expand_physical_loans_or_release_readers() {
        for (first, second) in [((0, 0), (2, 8)), ((2, 8), (0, 0))] {
            let mut t = Tracker::new(8, 8, 60).unwrap();
            assert_eq!(t.managed_credits(), None);
            assert_eq!(t.enable_managed_window([true; 2], Some(8)), Some(8));
            assert_eq!(t.extend_managed_window([8, 8]), Some(MAX_MANAGED_PENDING));
            for frame in 0..MAX_MANAGED_PENDING as u32 {
                assert_eq!(t.managed_credits(), Some(MAX_MANAGED_PENDING - frame as usize));
                assert!(t.issue(frame));
            }
            assert_eq!(t.managed_credits(), Some(0));
            assert!(!t.room());
            assert!(!t.issue(12));
            for slot in 0..8 {
                assert!(t.loan(slot, 0, None));
                assert!(t.loan(slot + 8, 2, None));
            }
            assert!(!t.loan(8, 0, None));
            assert!(!t.loan(16, 2, None));
            assert!(!t.loan(7, 0, None));
            assert!(!t.loan(15, 2, None));
            assert!(t.first_shutter_latency(0).is_some());
            assert!(t.first_shutter_latency(0).is_none());
            assert!(t.first_shutter_latency(12).is_none());
            assert!(t.paired_return_latency(0).is_none());
            assert!(t.returned(0, first.0, first.1));
            assert!(t.paired_return_latency(0).is_none());
            assert_eq!(t.managed_credits(), Some(0));
            assert!(t.returned(0, second.0, second.1));
            assert_eq!(t.managed_credits(), Some(1));
            assert!(t.room());
            assert!(t.paired_return_latency(0).is_some());
            assert!(t.paired_return_latency(0).is_none());
            assert!(t.issue(12));
            assert!(!t.loan(0, 0, None)); // CPU preview still owns
            assert!(!t.loan(8, 2, None)); // GPU record still owns
            assert!(t.read(0, 0, 0, 0));
            assert!(t.read(0, 2, 8, 42));
            assert!(t.loan(0, 0, None));
            assert!(t.loan(8, 2, None));
            assert_eq!(t.peak_pending(), 12);
            // Session teardown can discard every outstanding credit without
            // carrying old lease identities into a fresh configured stream.
            drop(t);
            let mut fresh = Tracker::new(8, 8, 60).unwrap();
            assert_eq!(fresh.enable_managed_window([true; 2], Some(8)), Some(8));
            assert_eq!(fresh.extend_managed_window([8, 8]), Some(MAX_MANAGED_PENDING));
            assert_eq!(fresh.managed_credits(), Some(12));
            assert!(fresh.first_shutter_latency(0).is_none());
            assert!(!fresh.returned(0, 0, 0));
        }
    }

    #[test]
    fn concurrent_preflush_only_marks_a_widened_inflight_submit_and_never_fakes_acceptance() {
        let mut state = SubmitLifecycle::default();
        assert!(!state.request_stop_preflush(true)); // no call outstanding
        state.begin();
        assert!(!state.request_stop_preflush(false)); // old route/fallback
        assert_eq!(state.finish(false, true), SubmitCompletion::Rejected);
        state.begin();
        assert!(state.request_stop_preflush(true));
        assert_eq!(state.finish(false, true), SubmitCompletion::StoppedByPreflush);
        assert!(!state.request_stop_preflush(true));
        let mut state = SubmitLifecycle::default();
        state.begin();
        assert!(state.request_stop_preflush(true));
        assert_eq!(state.finish(true, true), SubmitCompletion::Accepted); // real late success
        assert!(!state.request_stop_preflush(true));
        let mut state = SubmitLifecycle::default();
        state.begin();
        assert!(state.request_stop_preflush(true));
        assert_eq!(state.finish(false, false), SubmitCompletion::Rejected); // live errors remain real
    }

    #[test]
    fn managed_windows_cannot_age_active_identity_out_of_frame_history() {
        // Widened sessions bound outstanding identity to the 64-frame history;
        // the baseline window still guards the 256-entry ledger against wrap.
        for (pool, history) in [(8, 64u32), (3, 256)] {
            let mut t = Tracker::new(pool, pool, 60).unwrap();
            assert_eq!(t.enable_managed_window([true; 2], Some(8)), Some(pool));
            if pool == 8 {
                assert_eq!(t.extend_managed_window([8, 8]), Some(MAX_MANAGED_PENDING));
            }
            assert!(t.issue(0));
            assert!(t.loan(0, 0, None));
            assert!(t.returned(0, 0, 0)); // slow preview reader, record pending
            for frame in 1..history {
                issue_pair(&mut t, frame, 1, pool + 1);
                assert!(t.returned(frame, 0, 1));
                assert!(t.returned(frame, 2, pool + 1));
                assert!(t.read(frame, 0, 1, 0));
                assert!(t.read(frame, 2, pool + 1, u64::from(frame)));
            }
            assert!(t.room()); // credits alone are insufficient
            assert!(!t.issue(history));
            assert!(t.loan(pool, 2, None));
            assert!(t.returned(0, 2, pool));
            assert!(t.paired_return_latency(0).is_some());
            assert!(t.read(0, 2, pool, 42));
            assert!(!t.issue(history)); // until the independent preview reader finishes
            assert!(t.read(0, 0, 0, 0));
            assert!(t.issue(history));
            assert!(!t.returned(0, 0, 0));
        }
    }

    #[test]
    fn managed_window_falls_back_for_unconfirmed_lanes_or_depth() {
        for (managed, depth) in [
            ([false, true], Some(8)),
            ([true, false], Some(8)),
            ([false, false], Some(8)),
            ([true, true], None),
            ([true, true], Some(0)),
            ([true, true], Some(7)),
        ] {
            let mut t = Tracker::new(8, 8, 60).unwrap();
            assert_eq!(t.enable_managed_window(managed, depth), None);
            for frame in 0..8u32 {
                assert!(t.issue(frame));
            }
            assert!(t.loan(0, 0, None));
            assert!(t.loan(8, 2, None));
            assert!(t.returned(0, 0, 0));
            assert!(t.returned(0, 2, 8));
            assert!(!t.room()); // original policy counts unfinished readers
            assert!(!t.issue(8));
        }
        for (fps, pool, depth, limit) in [(30, 8, 8, 8), (60, 6, 255, 6)] {
            let mut t = Tracker::new(8, pool, fps).unwrap();
            assert_eq!(t.enable_managed_window([true; 2], Some(depth)), Some(limit));
            assert_eq!(t.managed_pending_limit(), Some(limit));
            assert_eq!(t.extend_managed_window([8, 8]), Some(limit));
            for frame in 0..limit as u32 {
                assert!(t.issue(frame));
            }
            assert!(!t.room());
        }
        let mut t = Tracker::new(8, 8, 60).unwrap();
        assert_eq!(t.enable_managed_window([true; 2], Some(8)), Some(8));
        for negotiated in [[10, 8], [8, 10]] {
            assert_eq!(t.extend_managed_window(negotiated), Some(8)); // locally clamped
        }
        assert!(t.issue(0));
        assert_eq!(t.extend_managed_window([8, 8]), Some(8)); // no midstream widening
        let mut t = Tracker::new(1, 1, 60).unwrap();
        assert_eq!(t.enable_managed_window([true; 2], Some(8)), None);
        let mut t = Tracker::new(2, 2, 60).unwrap();
        assert!(t.issue(0));
        assert_eq!(t.enable_managed_window([true; 2], Some(8)), None);
    }

    #[test]
    fn live_start_is_not_acknowledged_by_metadata_or_only_one_buffer() {
        let mut t = Tracker::new(1, 1, 60).unwrap();
        issue_pair(&mut t, 0, 0, 1);
        assert!(t.returned(0, 2, 1));
        assert!(t.read(0, 2, 1, 10));
        assert!(!t.published(1, 10, true));
        assert!(!t.published(0, 11, true));
        assert!(t.published(0, 10, false)); // no matching physical member in this frame
        assert!(!t.published(0, 10, true)); // cannot retrospectively claim evidence for the same readback
        assert!(t.returned(0, 0, 0));
        assert!(t.read(0, 0, 0, 0));
        assert_eq!(t.first_live_frame(), None);
        issue_pair(&mut t, 1, 0, 1);
        assert!(t.returned(1, 2, 1));
        assert!(t.read(1, 2, 1, 20));
        assert!(t.published(1, 20, true));
        assert_eq!(t.first_live_frame(), None); // record sink alone insufficient
        assert!(t.returned(1, 0, 0));
        assert_eq!(t.first_live_frame(), None); // unconsumed preview insufficient
        assert!(t.read(1, 0, 0, 0));
        assert_eq!(t.first_live_frame(), Some((1, 20)));
    }
    #[test]
    fn live_ledger_wraps_without_reusing_a_stale_member_or_preview() {
        let mut t = Tracker::new(2, 2, 60).unwrap();
        let mut times = Vec::new();
        for frame in 0..600u32 {
            let pts = u64::from(frame) + 1;
            times.push(pts);
            issue_pair(&mut t, frame, 0, 2);
            // Record may be returned before preview, but both must match this frame number.
            assert!(t.returned(frame, 2, 2));
            assert!(t.read(frame, 2, 2, pts));
            assert!(t.published(frame, pts, matches!(frame, 0 | 512)));
            assert!(t.returned(frame, 0, 0));
            assert!(t.read(frame, 0, 0, 0));
            if frame == 256 {
                assert_eq!(t.first_live_frame(), None); // frame0 was overwritten; no actual role later yet
                assert!(!t.published(0, 1, true));
            }
        }
        assert_eq!(t.first_live_frame(), Some((512, 513)));
        assert_eq!(t.evidence(&times[480..]), Ok(Some((120, 120))));
    }
    #[test]
    fn live_preview_release_only_after_an_accepted_sampled_pair() {
        let mut t = Tracker::new(1, 1, 60).unwrap();
        assert!(t.preview_sample_required());
        issue_pair(&mut t, 0, 0, 1);
        assert!(t.returned(0, 0, 0));
        assert!(!t.release_live_preview(0, 0));
        assert!(!t.idle(0));
        assert!(t.returned(0, 2, 1));
        assert!(t.read(0, 2, 1, 42));
        assert!(t.published(0, 42, true));
        assert_eq!(t.confirm_live_start(1), None); // no CPU sample yet
        assert!(t.read(0, 0, 0, 0));
        assert_eq!(t.confirm_live_start(0), None); // request not accepted yet
        assert!(t.preview_sample_required());
        assert_eq!(t.confirm_live_start(1), Some((0, 42)));
        assert!(!t.preview_sample_required());

        issue_pair(&mut t, 1, 0, 1);
        assert!(!t.release_live_preview(1, 0)); // still HAL-owned
        assert!(t.returned(1, 0, 0));
        assert!(!t.release_live_preview(0, 0)); // stale frame
        assert!(t.returned(1, 2, 1));
        assert!(!t.release_live_preview(1, 1)); // recording slot never released here
        assert!(t.release_live_preview(1, 0));
        assert!(!t.release_live_preview(1, 0)); // duplicate
        assert!(!t.read(1, 0, 0, 0)); // never mark unread pixels as sampled
        assert!(!t.recent[1].preview);
        assert!(t.read(1, 2, 1, 43));
        assert!(t.published(1, 43, true));
    }

    #[test]
    fn long_live_stream_does_not_cpu_sample_unused_preview_or_invent_diagnostic_evidence() {
        let mut t = Tracker::new(1, 1, 60).unwrap();
        let (mut samples, mut released, mut record_times) = (0, 0, Vec::new());
        for frame in 0..600u32 {
            let pts = u64::from(frame) + 1;
            record_times.push(pts);
            issue_pair(&mut t, frame, 0, 1);
            assert!(t.returned(frame, 2, 1));
            assert!(t.read(frame, 2, 1, pts));
            assert!(t.published(frame, pts, true));
            assert!(t.returned(frame, 0, 0));
            if t.preview_sample_required() {
                assert!(t.read(frame, 0, 0, 0));
                samples += 1;
                assert_eq!(t.confirm_live_start(frame + 1), Some((frame, pts)));
            } else {
                assert!(t.release_live_preview(frame, 0));
                released += 1;
            }
            assert!(t.idle(0));
            assert!(t.idle(1));
        }
        assert_eq!((samples, released), (1, 599));
        assert_eq!(t.evidence(&record_times[480..]), Ok(None));
    }

    #[test]
    fn reject_unissued_duplicate_return_and_over_cap() {
        for args in [(0, 1, 30), (1, 9, 60), (1, 0, 60), (2, 2, 25), (2, 2, 120)] {
            assert!(Tracker::new(args.0, args.1, args.2).is_none());
        }
        let mut t = Tracker::new(1, 1, 60).unwrap();
        assert!(t.loan(0, 0, None));
        assert!(!t.returned(1, 0, 0));
        assert!(t.issue(1));
        assert!(!t.issue(1));
        assert!(t.returned(1, 0, 0)); // odd frames also carry preview
        assert!(!t.returned(1, 0, 0));
        assert!(!t.unused(0, 0));
        assert!(t.read(1, 0, 0, 0));
        assert!(t.loan(0, 0, None));
        assert!(t.unused(0, 0));
        assert!(!t.unused(0, 0));
        assert!(!t.loan(0, 2, Some(1)));
    }
}
