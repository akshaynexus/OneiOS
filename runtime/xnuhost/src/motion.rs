// SPDX-License-Identifier: MIT
//! The guest's motion device (sensors=auto|ssc, docs/booter.md "Sensors"): a virtio-input device "OneiOS motion
//! sensors" with INPUT_PROP_ACCELEROMETER, the device UniXNU-droidvm's DroidVMVirtioInput.c takes as motion sensors
//! (crosvm's `--input motion` on the iPadOS 27 board). The guest publishes it as an iPhone's SPU accelerometer,
//! gyroscope, device orientation and compass (kernel/patches/oneios-hosted/hid, oneios-motion=MASK).
//!
//! Axes: ABS_X/Y/Z the gravity vector, 256 per g; ABS_RX/RY/RZ the angular velocity, 16 per degree per second;
//! ABS_HAT0X/HAT0Y/HAT1X the magnetic field, 16 per microtesla (only with a magnetometer). The samples come from the
//! sensor hub (onebridges::sensors), one frame per accelerometer sample.

use std::sync::atomic::{AtomicU64, Ordering};

use onebridges::sensors::{self, Motion, MotionSent};
use xh_core::virtio::Virtio;

use crate::virtio_input::{self, Input, InputDev};

const EV_SYN: u16 = 0;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;
const INPUT_PROP_ACCELEROMETER: u8 = 1 << 6;
/// ABS_X..ABS_RZ, then ABS_HAT0X, ABS_HAT0Y, ABS_HAT1X: the order of sensors::axes().
pub const CODES: [u16; 9] = [0, 1, 2, 3, 4, 5, 0x10, 0x11, 0x12];
/// A frame is 10 events (9 axes, SYN_REPORT): more than this many waiting for the guest's buffers and the new frame is
/// dropped (counted on the hub's line), so the guest never gets a backlog of stale motion. 6 frames: 120 ms at 50 Hz.
pub const MAX_WAITING: u32 = 60;
/// Minimum interval between motion frames sent to the guest (20 ms = 50 Hz). On S24 Ultra (Batch 12), Samsung's SSC
/// sensor hub delivered 236 Hz (14,172 frames/min, 141,000 virtio-input events/min) onto the same shared virtio-input
/// IRQ & worker as the touchscreen, causing ~7,000 trapped ArmCpu interrupts per 30 s while iOS only emitted ~60 Hz
/// reports; capping at 50 Hz matches the guest's consumer rate and cuts ~80% of wasted motion IRQs.
pub const MIN_INTERVAL_NS: u64 = 20_000_000;

/// Monotonic rate limiter for host sensor-hub motion callbacks (`MIN_INTERVAL_NS` = 50 Hz): at most one frame a period
/// on average, on a grid of due times, and a frame up to a quarter period early still goes. A batched hub
/// (sensors-batch-ms) sends a report about every period, a little early or late each time: the old rule (at least a
/// whole period since the last frame) refused about every other one (zm133: 888 frames a minute at sensors-hz=20, 14.8
/// Hz, with 1595 refused and counted as "no buffers").
pub struct RateLimiter {
    min_interval_ns: u64,
    /// the next frame's due time (0: none yet)
    due_ns: AtomicU64,
}

impl RateLimiter {
    pub const fn new(min_interval_ns: u64) -> Self {
        Self { min_interval_ns, due_ns: AtomicU64::new(0) }
    }

    /// True if a frame at `now_ns` (monotonic ns, > 0) should be delivered; moves the due time when allowed.
    pub fn allow(&self, now_ns: u64) -> bool {
        let p = self.min_interval_ns;
        if p == 0 {
            return true;
        }
        let now = now_ns.max(1);
        let early = p / 4;
        let due = self.due_ns.load(Ordering::Relaxed);
        if due != 0 && now.saturating_add(early) < due {
            return false;
        }
        // the next slot one period after this one's; never closer than three quarters of a period to this frame, and a
        // frame a period or more late starts the grid again from itself
        let next = if due == 0 || now >= due.saturating_add(p) { now + p } else { (due + p).max(now + p - early) };
        self.due_ns.store(next, Ordering::Relaxed);
        true
    }

    /// Sends `m` at explicit monotonic timestamp `now_ns` when allowed by the rate limit and backlog bound.
    pub fn send_at(&self, dev: &Virtio<Input>, m: &Motion, now_ns: u64) -> bool {
        self.deliver_at(dev, m, now_ns) == MotionSent::Sent
    }

    /// What became of `m` at `now_ns`: paced (within the period), or sent, or refused for the guest's backlog.
    pub fn deliver_at(&self, dev: &Virtio<Input>, m: &Motion, now_ns: u64) -> MotionSent {
        if !self.allow(now_ns) {
            return MotionSent::Paced;
        }
        if send(dev, m) {
            MotionSent::Sent
        } else {
            MotionSent::Full
        }
    }

    /// As `deliver_at`, on the host monotonic clock.
    pub fn deliver(&self, dev: &Virtio<Input>, m: &Motion) -> MotionSent {
        self.deliver_at(dev, m, xh_core::time::monotonic_ns())
    }
}

/// Names the device and states its axes (before the guest reads its configuration).
pub fn guest_device(dev: &InputDev, mag: bool) {
    virtio_input::set_identity(dev, "OneiOS motion sensors", "xnuhost-motion", &[]);
    virtio_input::set_props(dev, INPUT_PROP_ACCELEROMETER);
    let (a, g, m) = (sensors::ACCEL_MAX, sensors::GYRO_MAX, sensors::MAG_MAX);
    // the resolutions as the kernel states them: units per g (none for g), per degree per second, per microtesla
    for (i, &code) in CODES.iter().enumerate() {
        let (max, res) = match i {
            0..=2 => (a, sensors::PER_G as i32),
            3..=5 => (g, sensors::PER_DEG_S as i32),
            _ if mag => (m, sensors::PER_UT as i32),
            _ => continue,
        };
        virtio_input::set_abs(dev, u32::from(code), -max, max, res);
    }
}

/// One frame to the guest; false (nothing sent) when the guest is behind.
pub fn send(dev: &Virtio<Input>, m: &Motion) -> bool {
    if virtio_input::backlog(dev) > MAX_WAITING {
        return false;
    }
    let v = sensors::axes(m);
    let n = if m.have_mag { 9 } else { 6 };
    for (&code, &value) in CODES.iter().zip(v.iter()).take(n) {
        virtio_input::event(dev, EV_ABS, code, value);
    }
    virtio_input::event(dev, EV_SYN, SYN_REPORT, 0);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_is_a_motion_device_and_frames_carry_the_axes() {
        let dev = virtio_input::create(0, 0).unwrap();
        guest_device(&dev, true);
        // its frames reach the backlog whole (no guest buffers here): 10 events each, until the guest is too far behind
        let m = Motion {
            accel: [0.0, 0.0, 9.80665],
            gyro: [0.0, 0.0, 0.0],
            mag: [1.0, 2.0, 3.0],
            have_gyro: true,
            have_mag: true,
        };
        let mut sent = 0;
        while send(&dev, &m) {
            sent += 1;
            assert!(sent < 100);
        }
        assert_eq!(sent, 7); // 0, 10, .., 60 waiting: the eighth is dropped
        assert_eq!(virtio_input::backlog(&dev), 70);
        // without a magnetometer a frame is 7 events
        let dev = virtio_input::create(0, 0).unwrap();
        guest_device(&dev, false);
        assert!(send(&dev, &Motion { have_mag: false, ..m }));
        assert_eq!(virtio_input::backlog(&dev), 7);
    }

    #[test]
    fn rate_limiter_caps_high_rate_hub_to_50hz() {
        let m = Motion {
            accel: [0.0, 0.0, 9.80665],
            gyro: [0.0, 0.0, 0.0],
            mag: [1.0, 2.0, 3.0],
            have_gyro: true,
            have_mag: true,
        };
        let limiter = RateLimiter::new(MIN_INTERVAL_NS); // 20 ms = 50 Hz
                                                         // 236 Hz samples (~4.237 ms apart) for 1 s: 50 frames (the grid), none closer than 15 ms
        let step_ns = 4_237_288u64;
        let (mut accepted, mut last, mut closest) = (0u32, 0u64, u64::MAX);
        for i in 0..236u64 {
            let t = 1_000_000_000 + i * step_ns;
            if limiter.allow(t) {
                if last != 0 {
                    closest = closest.min(t - last);
                }
                (accepted, last) = (accepted + 1, t);
            }
        }
        assert!((49..=51).contains(&accepted), "{accepted}");
        assert!(closest >= 15_000_000, "{closest}");
        // and the frames reach the device while the guest has room
        let dev = virtio_input::create(0, 0).unwrap();
        guest_device(&dev, true);
        let limiter = RateLimiter::new(MIN_INTERVAL_NS);
        assert_eq!(limiter.deliver_at(&dev, &m, 1_000_000_000), MotionSent::Sent);
        assert_eq!(limiter.deliver_at(&dev, &m, 1_004_000_000), MotionSent::Paced);
        assert_eq!(virtio_input::backlog(&dev), 10);
    }

    #[test]
    fn batched_reports_near_the_period_all_go() {
        // zm133: sensors-hz=20 (50 ms) and the hub's 50 ms batches, two reports a period, each a little early or late
        let limiter = RateLimiter::new(50_000_000);
        let mut accepted = 0;
        for i in 0..1200u64 {
            // reports every 25 ms with +-6 ms of jitter
            let jitter = [0i64, 6, -5, 3, -6, 2, 5, -2][(i % 8) as usize] * 1_000_000;
            let t = (1_000_000_000 + i as i64 * 25_000_000 + jitter) as u64;
            if limiter.allow(t) {
                accepted += 1;
            }
        }
        // 30 s at 20 Hz: 600 (the old rule took about 450, zm133's 14.8 Hz)
        assert!((595..=601).contains(&accepted), "{accepted}");
        // one report a period, late and early by turns: every one goes
        let limiter = RateLimiter::new(50_000_000);
        let all = (0..100u64).filter(|i| limiter.allow(1_000_000_000 + i * 50_000_000 + (i % 2) * 8_000_000)).count();
        assert_eq!(all, 100);
    }
}
