// SPDX-License-Identifier: MIT
//! The monotonic clock (CLOCK_MONOTONIC), as the C runtime read it for its spans and timestamps.

/// A clock's time now (`clock_gettime`).
#[inline]
pub fn now(clock: libc::clockid_t) -> libc::timespec {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a valid timespec to fill; the clocks asked for (MONOTONIC, MONOTONIC_RAW, ...) always exist on Linux.
    unsafe { libc::clock_gettime(clock, &mut ts) };
    ts
}

/// Milliseconds of CLOCK_MONOTONIC.
#[inline]
pub fn monotonic_ms() -> u64 {
    let ts = now(libc::CLOCK_MONOTONIC);
    ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000
}

/// Microseconds of CLOCK_MONOTONIC.
#[inline]
pub fn monotonic_us() -> u64 {
    monotonic_ns() / 1000
}

/// Nanoseconds of CLOCK_MONOTONIC.
#[inline]
pub fn monotonic_ns() -> u64 {
    let ts = now(libc::CLOCK_MONOTONIC);
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// Seconds of `clock`, with the fraction (the C's `tv_sec + tv_nsec / 1e9`).
pub fn seconds(clock: libc::clockid_t) -> f64 {
    let ts = now(clock);
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

/// Seconds of CLOCK_MONOTONIC, with the fraction.
pub fn monotonic_s() -> f64 {
    seconds(libc::CLOCK_MONOTONIC)
}

/// Session-local aggregate: number of completed observations, mean and maximum wall-clock µs.
#[derive(Clone, Copy, Debug, Default)]
pub struct StageTiming {
    calls: u64,
    total_ns: u64,
    max_ns: u64,
}

impl StageTiming {
    pub fn note(&mut self, elapsed: std::time::Duration) {
        let ns = elapsed.as_nanos().min(u64::MAX as u128) as u64;
        self.calls = self.calls.saturating_add(1);
        self.total_ns = self.total_ns.saturating_add(ns);
        self.max_ns = self.max_ns.max(ns);
    }

    pub fn summary(self) -> [u64; 3] {
        [self.calls, self.total_ns.checked_div(self.calls).unwrap_or(0) / 1000, self.max_ns / 1000]
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn moves_forward() {
        let (a, b) = (super::monotonic_ns(), super::monotonic_ns());
        assert!(b >= a && super::monotonic_ms() >= a / 1_000_000 && super::monotonic_us() >= a / 1000);
        assert!(super::monotonic_s() >= a as f64 / 1e9);
    }
}
