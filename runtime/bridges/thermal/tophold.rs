// SPDX-License-Identifier: MIT
//! clocks-top-hold (2026-12-13): the switch's lift of Samsung's one CPU ceiling, held for the session.
//!
//! Samsung's cpufreq_limit (drivers/cpufreq/cpufreq_limit.c) has one ceiling for every cluster,
//! `/sys/devices/system/cpu/cpufreq_limit/cpufreq_max_limit`, held as a frequency QoS request of its own. With
//! clocks-top=hardware the switch (oneios_switch.sh clocks_tops) writes -1 there, but behind the back of Samsung's
//! HyPer HAL (vendor.samsung.hardware.hyper-service, /vendor/etc/hyper/config_*.json "CPUMaxFreq"). HyPer keeps
//! running in a session and still serves Samsung's camera HAL: the camera HAL's adaptive-perf boosts take a 1 s HyPer
//! lock ("AcquireHyperVIntOverLimit": OverLimit, CPUMaxFreq and CPUMinFreq, TIMEOUT 1000). When that lock ends, HyPer
//! writes the ceiling it knew from before the switch back (SSRM's, One UI's: 1689600 on the S25 Ultra, which is
//! 1785600 on the six P cores and 1689600 on the prime pair). spam3 (2026-12-13) ran its whole session after the first
//! camera boost under that ceiling with the battery at 29-34 C, and the return wrote it "back" as One UI's.
//!
//! This puts the switch's value back when the node reads exactly One UI's saved value again. That value is the
//! second column of the switch's `control/base/clocks` line for the node; the switch's value is the third column.
//! No other value is touched: an active HyPer lock (the camera's own 1 s ceiling), any value HyPer computes
//! from a live request, and every kernel guard are left as they are. Those guards are the thermal zones' cooling
//! devices, LMh, and thermal-engine, which act on the policies' own QoS requests and not on this node. xnuhost's
//! own thermal step is not touched either. With clocks-top=oneui the switch keeps One UI's value, the two columns
//! agree, and there is nothing to hold.

use std::fmt;

/// Samsung's one ceiling for every cluster.
pub const NODE: &str = "/sys/devices/system/cpu/cpufreq_limit/cpufreq_max_limit";

/// The node to hold, One UI's value (the one put back when it reads again) and the switch's value for the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopHold {
    /// One UI's value at the switch (never -1: no ceiling then, nothing to undo).
    pub oneui: i64,
    /// The switch's value for the session (-1: released).
    pub session: i64,
    /// Times the session's value was written back.
    pub held: u32,
    /// Times the write failed.
    pub failed: u32,
}

/// What one check did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    /// The node reads something else than One UI's value (or cannot be read): nothing to do.
    Nothing,
    /// It read One UI's value and the session's was written back.
    PutBack,
    /// It read One UI's value and the write failed (the error).
    Failed(String),
}

impl TopHold {
    /// From the switch's `control/base/clocks` (one "node One-UI's-value switch's-value" a line): Some when the switch
    /// moved the node away from a ceiling One UI had.
    pub fn from_clocks(text: &str) -> Option<TopHold> {
        text.lines().find_map(|line| {
            let mut w = line.split_whitespace();
            if w.next()? != NODE {
                return None;
            }
            let oneui: i64 = w.next()?.parse().ok()?;
            let session: i64 = w.next()?.parse().ok()?;
            (oneui > 0 && oneui != session).then_some(TopHold { oneui, session, held: 0, failed: 0 })
        })
    }

    /// One check: reads the node under `root` ("" on the phone) and, when it reads One UI's value, writes the
    /// session's. One small read (and a write only when it was put back): cheap enough for every 5 s step.
    pub fn check(&mut self, root: &str) -> Held {
        let path = format!("{root}{NODE}");
        let now = std::fs::read_to_string(&path).ok().and_then(|t| t.trim().parse::<i64>().ok());
        if now != Some(self.oneui) {
            return Held::Nothing;
        }
        match std::fs::write(&path, format!("{}\n", self.session)) {
            Ok(()) => {
                self.held += 1;
                Held::PutBack
            }
            Err(e) => {
                self.failed += 1;
                Held::Failed(e.to_string())
            }
        }
    }
}

impl fmt::Display for TopHold {
    /// The open line's words.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Samsung's cpufreq_max_limit held at the switch's {}: written again whenever it reads One UI's {} (HyPer's restore)",
            self.session, self.oneui
        )
    }
}
