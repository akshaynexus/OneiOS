// SPDX-License-Identifier: MIT
//! Bounded, observational telemetry for one split PRIVATE session. No timings
//! participate in admission, fence validation, metadata or shutter decisions.
use std::time::Duration;
use xh_core::time::StageTiming;
pub(super) const SHUTTER_BUCKETS_US: [u64; 8] = [8_500, 16_000, 17_000, 20_000, 25_000, 34_000, 50_000, 100_000];

fn bucket<const N: usize>(elapsed_ns: u64, bounds_us: &[u64; N]) -> usize {
    bounds_us.iter().position(|&bound| elapsed_ns <= bound * 1_000).unwrap_or(N)
}

/// Sensor-time distribution independent of result arrival, GPU, sink and movie
/// encoder. Use only strictly positive intervals between consecutive observed
/// frame numbers; report gaps/reorder separately instead of normalizing them.
#[derive(Default)]
pub(super) struct ShutterTelemetry {
    last: Option<(u32, u64)>,
    pub seen: u64,
    pub out_of_order: u64,
    pub skipped: u64,
    pub nonmonotonic: u64,
    timing: StageTiming,
    pub histogram: [u64; 9],
}
impl ShutterTelemetry {
    pub(super) fn observe(&mut self, frame: u32, stamp: u64) {
        self.seen = self.seen.saturating_add(1);
        if let Some((prior_frame, prior_stamp)) = self.last {
            if frame <= prior_frame {
                self.out_of_order = self.out_of_order.saturating_add(1);
                return;
            }
            if frame - prior_frame != 1 {
                self.skipped = self.skipped.saturating_add(u64::from(frame - prior_frame - 1));
            } else if stamp <= prior_stamp {
                self.nonmonotonic = self.nonmonotonic.saturating_add(1);
            } else {
                let elapsed = stamp - prior_stamp;
                self.timing.note(Duration::from_nanos(elapsed));
                let bin = bucket(elapsed, &SHUTTER_BUCKETS_US);
                self.histogram[bin] = self.histogram[bin].saturating_add(1);
            }
        }
        self.last = Some((frame, stamp));
    }
    pub(super) fn summary(&self) -> [u64; 3] {
        self.timing.summary()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shutter_gaps_do_not_fabricate_samples_for_reorder_missing_or_bad_stamp() {
        let mut s = ShutterTelemetry::default();
        s.observe(5, 1_000_000_000);
        s.observe(6, 1_016_666_667);
        s.observe(6, 1_017_000_000); // duplicate
        s.observe(8, 1_066_666_667); // missing 7, gap not a sample
        s.observe(7, 1_033_333_334); // late
        s.observe(9, 1_100_000_000);
        s.observe(10, 1_100_000_000); // repeated PTS
        s.observe(11, 1_220_000_000);
        assert_eq!(s.seen, 8);
        assert_eq!(s.out_of_order, 2);
        assert_eq!(s.skipped, 1);
        assert_eq!(s.nonmonotonic, 1);
        assert_eq!(s.summary(), [3, 56_666, 120_000]);
        assert_eq!(s.histogram, [0, 0, 1, 0, 0, 1, 0, 0, 1]);
    }
}
