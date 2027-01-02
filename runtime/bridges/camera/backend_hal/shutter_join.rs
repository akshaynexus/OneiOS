// SPDX-License-Identifier: MIT
//! Camera HAL AIDL allows a result buffer before its SHUTTER. Join in returned-buffer order;
//! do not manufacture an exposure time or pass a later frame around a pending predecessor.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_millis(250);
const STAMPS: usize = 64;
struct Buffer<T> {
    frame: u32,
    payload: T,
    until: Instant,
    metadata_until: Instant,
    stamp: Option<u64>,
}

pub(super) struct ShutterJoin<T> {
    // At most one payload per physical gralloc slot. No frame bytes are copied into the queue.
    pending: VecDeque<Buffer<T>>,
    stamps: [Option<(u32, u64)>; STAMPS],
}

pub(super) enum Evidence {
    Ready,
    MissingOptional,
    MissingPreview,
    MissingStill,
}

pub(super) enum Poll<T> {
    Ready(T, u64),
    Expired(T),
    Wait(Option<Duration>),
}
impl<T> ShutterJoin<T> {
    pub(super) const fn new() -> Self {
        Self { pending: VecDeque::new(), stamps: [None; STAMPS] }
    }

    pub(super) fn submit(&mut self, frame: u32, payload: T, now: Instant) -> Result<(), T> {
        if self.pending.len() >= super::MAX_BUFFERS {
            return Err(payload);
        }
        let stamp = self.stamps[frame as usize % STAMPS].filter(|(f, _)| *f == frame).map(|(_, t)| t);
        self.pending.push_back(Buffer {
            frame,
            payload,
            until: now + WAIT,
            metadata_until: now + Duration::from_millis(8),
            stamp,
        });
        Ok(())
    }

    pub(super) fn shutter(&mut self, frame: u32, timestamp: u64) {
        if timestamp == 0 {
            return;
        }
        self.stamps[frame as usize % STAMPS] = Some((frame, timestamp));
        for b in self.pending.iter_mut().filter(|b| b.frame == frame) {
            b.stamp = Some(timestamp);
        }
    }

    #[cfg(test)]
    pub(super) fn poll(&mut self, now: Instant) -> Poll<T> {
        self.poll_with_evidence(now, |_| true)
    }

    // Never wait an entire frame period for an optional result. Pixels with valid SHUTTER
    // timestamps remain usable even if this HAL omits or delays its physical member ID.
    pub(super) fn poll_with_evidence(&mut self, now: Instant, evidence: impl FnOnce(u32) -> bool) -> Poll<T> {
        self.poll_evidence(now, |frame, _| if evidence(frame) { Evidence::Ready } else { Evidence::MissingOptional })
    }

    // For a tagged logical Photo, ID and SHUTTER belong to the very same capture. Without
    // that evidence no pixels may be published under an assumed member or timestamp.
    pub(super) fn poll_evidence(&mut self, now: Instant, evidence: impl FnOnce(u32, &T) -> Evidence) -> Poll<T> {
        let Some(front) = self.pending.front() else { return Poll::Wait(None) };
        if let Some(stamp) = front.stamp {
            let missing = evidence(front.frame, &front.payload);
            if !matches!(missing, Evidence::Ready) {
                let end = if matches!(missing, Evidence::MissingStill) { front.until } else { front.metadata_until };
                if now < end {
                    return Poll::Wait(Some(end - now));
                }
                if !matches!(missing, Evidence::MissingOptional) {
                    return Poll::Expired(self.pending.pop_front().unwrap().payload);
                }
            }
            return Poll::Ready(self.pending.pop_front().unwrap().payload, stamp);
        }
        if now >= front.until {
            return Poll::Expired(self.pending.pop_front().unwrap().payload);
        }
        Poll::Wait(Some(front.until - now))
    }

    pub(super) fn reset(&mut self) -> impl Iterator<Item = T> + '_ {
        self.stamps.fill(None);
        self.pending.drain(..).map(|b| b.payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn either_callback_order_delivers_once_with_real_sensor_time() {
        let now = Instant::now();
        for result_first in [true, false] {
            let mut j = ShutterJoin::new();
            if result_first {
                j.submit(0, "pixels", now).unwrap();
                assert!(matches!(j.poll(now), Poll::Wait(Some(_))));
                j.shutter(0, 0);
                assert!(matches!(j.poll(now), Poll::Wait(Some(_))));
                j.shutter(0, 42);
            } else {
                j.shutter(0, 42);
                j.submit(0, "pixels", now).unwrap();
            }
            assert!(matches!(j.poll(now), Poll::Ready("pixels", 42)));
            assert!(matches!(j.poll(now), Poll::Wait(None)));
        }
    }
    #[test]
    fn no_reorder_while_earlier_stamp_is_missing_and_deadline_frees_slot() {
        let now = Instant::now();
        let mut j = ShutterJoin::new();
        j.submit(1, 'a', now).unwrap();
        j.submit(2, 'b', now).unwrap();
        j.shutter(2, 24);
        assert!(matches!(j.poll(now), Poll::Wait(Some(d)) if d == WAIT));
        assert!(matches!(j.poll(now + WAIT), Poll::Expired('a')));
        assert!(matches!(j.poll(now + WAIT), Poll::Ready('b', 24)));
        j.shutter(1, 12);
        assert!(matches!(j.poll(now), Poll::Wait(None)));
    }
    #[test]
    fn normal_out_of_order_notifications_keep_result_order() {
        let now = Instant::now();
        let mut j = ShutterJoin::new();
        j.submit(19, 19, now).unwrap();
        j.submit(20, 20, now).unwrap();
        j.shutter(20, 2_000);
        j.shutter(19, 1_000);
        assert!(matches!(j.poll(now), Poll::Ready(19, 1_000)));
        assert!(matches!(j.poll(now), Poll::Ready(20, 2_000)));
    }
    #[test]
    fn delayed_optional_evidence_is_bounded_and_not_an_invented_shutter() {
        let now = Instant::now();
        let mut j = ShutterJoin::new();
        j.submit(7, 'a', now).unwrap();
        j.shutter(7, 204);
        assert!(matches!(j.poll_with_evidence(now,|_|false),Poll::Wait(Some(d)) if d==Duration::from_millis(8)));
        assert!(matches!(j.poll_with_evidence(now + Duration::from_millis(8), |_| false), Poll::Ready('a', 204)));
        j.submit(8, 'b', now).unwrap();
        j.shutter(8, 240);
        assert!(matches!(j.poll_with_evidence(now, |f| f == 8), Poll::Ready('b', 240)));
        j.submit(9, 'c', now).unwrap();
        assert!(matches!(j.poll_with_evidence(now + WAIT, |_| true), Poll::Expired('c')));
    }
    #[test]
    fn photo_joins_both_outputs_to_the_same_shutter_and_requires_this_frames_member() {
        let now = Instant::now();
        let mut j = ShutterJoin::new();
        j.submit(3, "preview", now).unwrap();
        j.submit(3, "still", now).unwrap();
        j.shutter(3, 42);
        let missing =
            |_, output: &&str| if *output == "still" { Evidence::MissingStill } else { Evidence::MissingPreview };
        assert!(matches!(j.poll_evidence(now, missing), Poll::Wait(Some(_))));
        // Only the exact frame-number evidence releases both outputs.
        for output in ["preview", "still"] {
            assert!(matches!(j.poll_evidence(now,|f,_|if f==3 {Evidence::Ready}else{Evidence::MissingStill}),
                Poll::Ready(s,42) if s==output));
        }
        j.submit(4, "preview", now).unwrap();
        j.submit(5, "still", now).unwrap();
        j.submit(6, "next preview", now).unwrap();
        for frame in 4..=6 {
            j.shutter(frame, u64::from(frame) * 10);
        }
        let after_preview = now + Duration::from_millis(9);
        assert!(matches!(j.poll_evidence(after_preview, missing), Poll::Expired("preview")));
        assert!(matches!(j.poll_evidence(after_preview, missing), Poll::Wait(Some(_))));
        assert!(matches!(j.poll_evidence(now + WAIT, missing), Poll::Expired("still")));
        assert!(matches!(
            j.poll_evidence(now + WAIT, |f, _| if f == 6 { Evidence::Ready } else { Evidence::MissingPreview }),
            Poll::Ready("next preview", 60)
        ));
    }
    #[test]
    fn bounded_flush_releases_every_token_and_forgets_stamps_before_frame_zero_reuse() {
        let now = Instant::now();
        let mut j = ShutterJoin::new();
        j.shutter(0, 999);
        for i in 0..super::super::MAX_BUFFERS as u32 {
            j.submit(i, i, now).unwrap();
        }
        assert_eq!(j.submit(202, 202, now), Err(202));
        assert_eq!(j.reset().collect::<Vec<_>>(), (0..super::super::MAX_BUFFERS as u32).collect::<Vec<_>>());
        j.submit(0, 7, now).unwrap();
        assert!(matches!(j.poll(now), Poll::Wait(Some(_))));
        j.shutter(0, 420);
        assert!(matches!(j.poll(now), Poll::Ready(7, 420)));
    }
}
