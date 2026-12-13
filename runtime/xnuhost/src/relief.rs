// SPDX-License-Identifier: MIT
//! The host's relief before the valve (2026-12-13, docs/booter.md 2.2 "The relief before the valve"). With the guest's
//! RAM locked, the valve (ramfix.rs, `ram-unlock-below`) unlocks it for the rest of the session once the host's
//! MemAvailable falls under its level; from there the host swaps iOS's pages (perf2: the valve opened at 253 MiB during
//! an Instagram story camera, and 115-147 MiB of iOS's RAM stayed swapped through the stress after it, with swap-ins in
//! the frames' stalls). The owner's rules: iOS's RAM is never swapped; Android may be stripped at will; the way back must
//! always work. So under `ram-relief-below` (0: off; the S25 Ultra's host row sets it) xnuhost first takes from Android,
//! on a thread of its own (never the main loop's), at most once in [`RELIEF_GAP_S`] seconds:
//! 1. the caches: `drop_caches` 3 (the page cache and every shrinker's pools: the dma-buf heaps' and KGSL's page pools,
//!    which MemAvailable does not count; perf2's shortages had 233 MiB in the heaps' pools) and each zram device's
//!    compact, as the takeover's start does (oneios_switch.sh `takeover-reclaim`);
//! 2. while MemAvailable is still under the level: the anonymous memory of the host's other processes paged out to zram
//!    (`process_madvise(MADV_PAGEOUT)`, nothing ended: a process pages back what it uses), never xnuhost's, its tasks',
//!    the display helper's, OneOS's watcher's, the camera provider's (the camera helper pages it out after a close),
//!    surfaceflinger's, the composer's or allocator's, the audio services', init's or adbd's.
//!
//! The valve stays as the last resort under its own, lower level. One line says each step and what it gave:
//! `memory: relief: host MemAvailable A MiB under ram-relief-below R MiB (the guest's RAM stays locked; the valve
//! at U MiB): caches dropped and zram compacted on N, A -> B MiB; paged out P MiB of anonymous RSS to zram from K
//! processes (name M MiB, ...; RssAnon before and after: zram keeps them compressed, so MemAvailable gains only part),
//! -> C MiB; T ms`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use xh_core::logi;

/// The relief at most once in this many seconds (what it frees takes a few seconds to be counted again, and the host
/// refills its caches as it reads).
pub const RELIEF_GAP_S: u64 = 30;
/// A process with less anonymous memory in RAM than this is left as it is (the page-out's cost per process is the walk
/// of its maps).
pub const PAGEOUT_MIN: u64 = 4 << 20;

static RUNNING: AtomicBool = AtomicBool::new(false);
/// mono s of the last start, plus 1 (0: never)
static LAST: AtomicU64 = AtomicU64::new(0);

/// Whether the relief starts now: on (`below` != 0), under the level, none running, and the last one RELIEF_GAP_S ago.
pub fn due(now: u64, last: Option<u64>, running: bool, available: u64, below: u64) -> bool {
    below != 0 && available < below && !running && last.is_none_or(|l| now >= l + RELIEF_GAP_S)
}

/// A process the page-out leaves alone, by its command line (NULs between the arguments), its pid and xnuhost's own.
/// Kernel threads have an empty command line.
pub fn exempt(cmdline: &str, pid: i32, own: i32) -> bool {
    if pid == own || pid <= 1 || cmdline.is_empty() {
        return true;
    }
    let program = cmdline.split('\0').next().unwrap_or("");
    let base = program.rsplit('/').next().unwrap_or(program);
    // the app_process of the display helper names its class in an argument, not the program
    let whole = cmdline.replace('\0', " ");
    const KEEP: &[&str] = &[
        "xnuhost",
        "OneiOS",
        "oneios",
        "oneos",
        "OneOS",
        "camera.provider",
        "surfaceflinger",
        "composer",
        "allocator",
        "audio",
        "adbd",
        "lmkd",
        "ueventd",
        "servicemanager",
    ];
    KEEP.iter().any(|k| base.contains(k) || whole.contains(k))
}

/// The relief's line, from what each step did.
#[allow(clippy::too_many_arguments)]
pub fn line(
    first: u64,
    below: u64,
    valve: u64,
    zram: usize,
    dropped: Option<u64>,
    paged: Option<(u64, usize, &str, u64)>,
    ms: u64,
) -> String {
    let mut s = format!(
        "memory: relief: host MemAvailable {} MiB under ram-relief-below {} MiB (the guest's RAM stays locked; the valve at {} MiB): ",
        first >> 20,
        below >> 20,
        valve >> 20
    );
    match dropped {
        Some(after) => {
            s += &format!("caches dropped and zram compacted on {zram}, {} -> {} MiB", first >> 20, after >> 20)
        }
        None => s += "caches not dropped (drop_caches not written)",
    }
    match paged {
        Some((bytes, count, top, after)) => {
            s += &format!(
                "; paged out {} MiB of anonymous RSS to zram from {count} processes ({top}), -> {} MiB",
                bytes >> 20,
                after >> 20
            )
        }
        None => s += "; no page-out (over the level again)",
    }
    s + &format!("; {ms} ms")
}

/// Starts the relief on a thread of its own when [`due`]; `meminfo` is where MemAvailable is read.
pub fn tick(now: u64, available: u64, below: u64, valve: u64, meminfo: &str) {
    let last = LAST.load(Relaxed).checked_sub(1);
    if !due(now, last, RUNNING.load(Relaxed), available, below) {
        return;
    }
    RUNNING.store(true, Relaxed);
    LAST.store(now + 1, Relaxed);
    let meminfo = meminfo.to_owned();
    let spawned = std::thread::Builder::new().name("xh-relief".into()).spawn(move || {
        let text = run(available, below, valve, &meminfo);
        logi!("{text}");
        RUNNING.store(false, Relaxed);
    });
    if spawned.is_err() {
        RUNNING.store(false, Relaxed);
    }
}

fn available_now(meminfo: &str) -> u64 {
    crate::config::meminfo(meminfo).map_or(0, |(_, a)| a)
}

fn run(first: u64, below: u64, valve: u64, meminfo: &str) -> String {
    let t0 = Instant::now();
    let dropped = std::fs::write("/proc/sys/vm/drop_caches", "3\n").is_ok();
    let mut zram = 0;
    if let Ok(dir) = std::fs::read_dir("/sys/block") {
        for e in dir.flatten() {
            if e.file_name().to_string_lossy().starts_with("zram")
                && std::fs::write(e.path().join("compact"), "1").is_ok()
            {
                zram += 1;
            }
        }
    }
    let after = available_now(meminfo);
    let paged = (after < below).then(|| {
        let (bytes, mut each) = page_out_others();
        each.sort_by_key(|e| std::cmp::Reverse(e.1));
        let top = each.iter().take(5).map(|(n, b)| format!("{n} {} MiB", b >> 20)).collect::<Vec<_>>().join(", ");
        (bytes, each.len(), top, available_now(meminfo))
    });
    line(
        first,
        below,
        valve,
        zram,
        dropped.then_some(after),
        paged.as_ref().map(|(b, n, t, a)| (*b, *n, t.as_str(), *a)),
        t0.elapsed().as_millis() as u64,
    )
}

/// Pages out the anonymous memory of every host process not [`exempt`] with PAGEOUT_MIN or more of it in RAM: the
/// anonymous RSS that left RAM (to zram), in all and (name, bytes) for each.
fn page_out_others() -> (u64, Vec<(String, u64)>) {
    use onecamera::provider::{anon_and_swap, anon_ranges, page_out};
    let own = std::process::id() as i32;
    let Ok(dir) = std::fs::read_dir("/proc") else { return (0, Vec::new()) };
    let mut total = 0;
    let mut each = Vec::new();
    for e in dir.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() else { continue };
        let Ok(cmd) = std::fs::read(format!("/proc/{pid}/cmdline")) else { continue };
        let cmd = String::from_utf8_lossy(&cmd).trim_end_matches('\0').to_owned();
        if exempt(&cmd, pid, own) {
            continue;
        }
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else { continue };
        if status.lines().any(|l| l.starts_with("Tgid:") && l.split_whitespace().nth(1) != Some(&pid.to_string())) {
            continue; // a thread's entry
        }
        let Some((anon, _)) = anon_and_swap(&status).filter(|&(anon, _)| anon >= PAGEOUT_MIN) else { continue };
        let Ok(maps) = std::fs::read_to_string(format!("/proc/{pid}/maps")) else { continue };
        // all1 (2026-12-13): page_out answers the bytes of the ranges advised (logd's 2047 MiB of reserved heap), not what
        // left RAM: the line counts the anonymous RSS that went (RssAnon before and after).
        if page_out(pid, &anon_ranges(&maps)).is_ok() {
            let after = std::fs::read_to_string(format!("/proc/{pid}/status"))
                .ok()
                .and_then(|s| anon_and_swap(&s))
                .map_or(anon, |(a, _)| a);
            let moved = anon.saturating_sub(after);
            let name = cmd.split('\0').next().unwrap_or("").rsplit('/').next().unwrap_or("").to_owned();
            total += moved;
            each.push((name, moved));
        }
    }
    (total, each)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: u64 = 1 << 20;

    #[test]
    fn due_only_under_the_level_once_in_the_gap() {
        assert!(!due(100, None, false, 900 * M, 0)); // off
        assert!(!due(100, None, false, 900 * M, 768 * M)); // over the level
        assert!(due(100, None, false, 700 * M, 768 * M));
        assert!(!due(100, None, true, 700 * M, 768 * M)); // one running
        assert!(!due(100, Some(80), false, 700 * M, 768 * M)); // 20 s ago
        assert!(due(110, Some(80), false, 700 * M, 768 * M)); // 30 s ago
    }

    #[test]
    fn our_processes_and_the_way_back_are_exempt() {
        let own = 4000;
        assert!(exempt("/data/local/tmp/oneios/bin/xnuhost\0--config\0x", 4001, own));
        assert!(exempt("anything", own, own));
        assert!(exempt("", 77, own)); // a kernel thread
        assert!(exempt("/system/bin/init\0second_stage", 1, own));
        assert!(exempt("app_process\0/system/bin\0com.oneios.display.OneiOSDisplay", 5000, own));
        assert!(exempt("/vendor/bin/hw/vendor.samsung.hardware.camera.provider-service_64", 5001, own));
        assert!(exempt("/system/bin/surfaceflinger", 5002, own));
        assert!(exempt("/vendor/bin/hw/android.hardware.graphics.composer3-service", 5003, own));
        assert!(exempt("/vendor/bin/hw/android.hardware.graphics.allocator-V2-service", 5003, own));
        assert!(exempt("/vendor/bin/hw/audiohalservice.qti", 5004, own));
        assert!(exempt("/apex/com.android.adbd/bin/adbd\0--root_seclabel=u:r:su:s0", 5005, own));
        assert!(!exempt("/system/bin/mediametrics", 5006, own));
        assert!(!exempt("/vendor/bin/hw/vendor.qti.hardware.perf2-hal-service", 5007, own));
    }

    #[test]
    fn the_line_says_each_step() {
        let l = line(700 * M, 768 * M, 128 * M, 1, Some(900 * M), None, 42);
        assert_eq!(
            l,
            "memory: relief: host MemAvailable 700 MiB under ram-relief-below 768 MiB (the guest's RAM stays locked; the valve at 128 MiB): caches dropped and zram compacted on 1, 700 -> 900 MiB; no page-out (over the level again); 42 ms"
        );
        let l =
            line(500 * M, 768 * M, 128 * M, 1, Some(600 * M), Some((180 * M, 6, "mediametrics 40 MiB", 720 * M)), 310);
        assert!(
            l.contains("500 -> 600 MiB; paged out 180 MiB of anonymous RSS to zram from 6 processes (mediametrics 40 MiB), -> 720 MiB; 310 ms"),
            "{l}"
        );
    }
}
