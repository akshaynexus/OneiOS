// SPDX-License-Identifier: MIT
//! The stall watch (2026-12-12; docs/booter.md 2.6f): a vCPU's thread, or the iOS thread it runs, that the host does
//! not run although it was woken, signalled or released.
//!
//! cpu-pin keeps a vCPU and the iOS thread it runs on one host CPU, so their hand-off is a switch on one core. The
//! price: when the host gives that core to something else, neither can go to an idle core. zm130-zm133 (S25 Ultra, the
//! Camera): an iOS thread released and signalled took 232.9 ms to run (`perf: down`, `kick`), a vCPU saw a trap 131.5
//! to 232.7 ms after the thread made it (`up`), the guest's own `wake:` line had 305 ms, while the camera HAL's
//! threads and xnuhost's other threads ran through it and the host was two thirds busy. To iOS it is a frame handed
//! out 236-321 ms late, the audio thread woken 219-306 ms late.
//!
//! One thread (`xnuhost-stall`, on any core, normal priority) looks at each vCPU every few ms. It reads only words the
//! hand-off already writes, plus four stamps of its own (a wake of the idle vCPU, a signal to its thread, the idle
//! wait's deadline, the release), so a vCPU that is on time costs no system call. A wait over the limit is a stall:
//!   - with `cpu-pin-escape-ms=N` (N > 0) and the waiting thread runnable, the vCPU leaves its core until RETURN_GRACE_MS after the stall (HOLD_MS at most): its
//!     thread, and through it the iOS threads it releases, may run on the other cores of its kind (`escape_mask`:
//!     without its own, so Linux moves a queued thread at once); a thread found asleep although its wake was sent is
//!     woken again; a thread blocked in the host's kernel is named with its system call, and left;
//!   - one line a stall: which vCPU and core, what waited and how long, the thread's state, what the core did in the
//!     40 ms after the watch saw it (/proc/stat), who was runnable there (a look at /proc's threads, at most once in
//!     5 s, on a SCHED_IDLE thread of its own), the thread's own CPU time and run-delay (schedstat) and the host's pressure (PSI);
//!   - every 10 s: how late the vCPUs took their timers and the interrupts other vCPUs sent them.

use crate::perf::Hist;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// cpu-pin-escape-ms: the wait after which a vCPU leaves its pinned core (0: never; the waits are reported).
static ESCAPE_MS: AtomicU32 = AtomicU32::new(0);
/// How long a vCPU stays off its core at most, ms.
pub const HOLD_MS: u32 = 500;
/// A vCPU moved off its core goes back this long after the stall that moved it is over (at most [`HOLD_MS`] after the
/// move), ms. Off its core its hand-offs cross cores (docs/booter.md 2.6b: the host's irq time 12-25 % -> 98 %, the
/// render server's system calls 3-8 times as long), so it stays off only while its core does not run it (2026-12-12).
pub const RETURN_GRACE_MS: u32 = 50;

/// When a vCPU moved off its core goes back (counter ticks; `until` 0: it is on its core): [`RETURN_GRACE_MS`] after
/// the stall's end at `end`, never later than the hold's end `until`.
pub fn return_at(until: u64, end: u64, grace: u64) -> u64 {
    if until == 0 {
        0
    } else {
        until.min(end.saturating_add(grace)).max(1)
    }
}
/// With no escape asked the watch only reports: waits over this, ms.
pub const REPORT_ONLY_MS: u32 = 40;

/// The session's cpu-pin-escape-ms (before [`start`]).
pub fn set_escape(ms: u32) {
    ESCAPE_MS.store(ms, Relaxed);
}

/// What the watch reads of one vCPU (counter ticks; 0 = not set).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct View {
    pub started: bool,
    /// in cpu::idle
    pub idle: bool,
    /// its interrupt line is up
    pub irq_pending: bool,
    /// another thread raised the idle vCPU's line and woke its futex
    pub idle_wake_at: u64,
    /// another thread signalled the vCPU's thread (its line rose while it ran kernel or host code)
    pub sig_sent_at: u64,
    /// the idle wait ends for the timer at the latest then
    pub idle_until: u64,
    /// the host timer's time (0 once its signal was taken)
    pub timer_host_at: u64,
    /// task.rs: not 0 while the vCPU waits for an iOS thread it released; bit 0: that thread was kicked
    pub run_word: u64,
    pub released_at: u64,
    pub kicked_at: u64,
    /// the stub's stamps on the thread's trap page: woken for a release, entered for a trap
    pub woken_at: u64,
    pub entered_at: u64,
    /// the trap is posted (to_host is XS_HOST_TRAPPED)
    pub trapped: bool,
}

/// What waited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// idle, woken for an interrupt of another vCPU or a device
    IdleWake,
    /// idle past its timer's deadline
    IdleTimer,
    /// in kernel or host code, signalled for an interrupt
    Signal,
    /// its host timer's signal, not taken
    Timer,
    /// the iOS thread it released, not started
    Down,
    /// the iOS thread it runs, signalled for the vCPU's interrupt, not back
    Kick,
    /// the iOS thread's trap, not seen
    Up,
}

pub const KINDS: [Kind; 7] =
    [Kind::IdleWake, Kind::IdleTimer, Kind::Signal, Kind::Timer, Kind::Down, Kind::Kick, Kind::Up];

impl Kind {
    /// Whether the thread that waits is the iOS thread (else the vCPU's own).
    pub const fn ios_thread(self) -> bool {
        matches!(self, Kind::Down | Kind::Kick)
    }

    pub const fn text(self) -> &'static str {
        match self {
            Kind::IdleWake => "idle and woken for an interrupt, its thread did not run",
            Kind::IdleTimer => "idle past its timer's deadline, its thread did not run",
            Kind::Signal => "in kernel or host code, its thread did not take an interrupt's signal",
            Kind::Timer => "its thread did not take the host timer's signal",
            Kind::Down => "the iOS thread it released did not start",
            Kind::Kick => "the iOS thread it runs did not answer the interrupt's signal",
            Kind::Up => "its thread did not see the iOS thread's trap",
        }
    }

    pub const fn short(self) -> &'static str {
        match self {
            Kind::IdleWake => "idle wake",
            Kind::IdleTimer => "idle timer",
            Kind::Signal => "signal",
            Kind::Timer => "timer",
            Kind::Down => "release",
            Kind::Kick => "kick",
            Kind::Up => "trap",
        }
    }
}

/// The wait of vCPU `v` at `now` that is over `limit` ticks, and since when it waits.
pub fn check(v: &View, now: u64, limit: u64) -> Option<(Kind, u64)> {
    let over = |since: u64| since != 0 && now > since && now - since > limit;
    if !v.started {
        return None;
    }
    if v.idle {
        if v.irq_pending && over(v.idle_wake_at) {
            return Some((Kind::IdleWake, v.idle_wake_at));
        }
        return over(v.idle_until).then_some((Kind::IdleTimer, v.idle_until));
    }
    if v.run_word != 0 {
        if v.trapped && v.entered_at >= v.released_at {
            return over(v.entered_at).then_some((Kind::Up, v.entered_at));
        }
        if v.woken_at < v.released_at {
            return over(v.released_at).then_some((Kind::Down, v.released_at));
        }
        if v.run_word & 1 != 0 && v.kicked_at >= v.released_at && over(v.kicked_at) {
            return Some((Kind::Kick, v.kicked_at));
        }
    } else if over(v.sig_sent_at) {
        return Some((Kind::Signal, v.sig_sent_at));
    }
    over(v.timer_host_at).then_some((Kind::Timer, v.timer_host_at))
}

/// Where a vCPU pinned to the one core `pin` goes while it is off it: the other cores of `wide` (its kind's mask),
/// without its own, so that `sched_setaffinity` moves a thread queued there at once. `pin` itself when it is not one
/// core or `wide` has no other: nothing to escape to.
pub const fn escape_mask(pin: u64, wide: u64) -> u64 {
    let other = wide & !pin;
    if pin.count_ones() != 1 || other == 0 {
        pin
    } else {
        other
    }
}

/// /proc/PID/task/TID/stat: the name, the state letter, the CPU it last ran on, its policy and realtime priority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadStat {
    pub comm: String,
    pub state: char,
    pub cpu: i32,
    pub policy: u32,
    pub rt_priority: u32,
}

pub fn parse_thread_stat(text: &str) -> Option<ThreadStat> {
    let (open, close) = (text.find('(')?, text.rfind(')')?);
    let comm = text.get(open + 1..close)?.to_owned();
    // after the name: field 3 (the state) is the first; processor is field 39, rt_priority 40, policy 41
    let f: Vec<&str> = text[close + 1..].split_whitespace().collect();
    Some(ThreadStat {
        comm,
        state: f.first()?.chars().next()?,
        cpu: f.get(36)?.parse().ok()?,
        rt_priority: f.get(37)?.parse().ok()?,
        policy: f.get(38)?.parse().ok()?,
    })
}

/// "FIFO 50", "RR 1", "" for a normal thread.
pub fn policy_text(policy: u32, rt_priority: u32) -> String {
    match policy {
        1 => format!("FIFO {rt_priority}"),
        2 => format!("RR {rt_priority}"),
        6 => "deadline".to_owned(),
        _ => String::new(),
    }
}

/// schedstat: (ns on a CPU, ns runnable and waiting for one).
pub fn parse_schedstat(text: &str) -> (u64, u64) {
    let mut f = text.split_whitespace().map(|f| f.parse().unwrap_or(0));
    (f.next().unwrap_or(0), f.next().unwrap_or(0))
}

/// /proc/PID/task/TID/syscall of a thread that is not runnable: "in system call 215 (munmap)", or "not in a system
/// call" (blocked in a fault). None for a running thread or no text.
pub fn syscall_text(text: &str) -> Option<String> {
    let first = text.split_whitespace().next()?;
    if first == "-1" {
        return Some("not in a system call".to_owned());
    }
    let nr: u32 = first.parse().ok()?;
    // AArch64's numbers: the calls a vCPU's thread, a stub's thread or a bridge blocks in
    let name = match nr {
        22 => "epoll_pwait",
        29 => "ioctl",
        56 => "openat",
        57 => "close",
        63 => "read",
        64 => "write",
        67 => "pread64",
        68 => "pwrite64",
        73 => "ppoll",
        82 => "fsync",
        98 => "futex",
        101 => "nanosleep",
        115 => "clock_nanosleep",
        122 => "sched_setaffinity",
        131 => "tgkill",
        211 => "sendmsg",
        212 => "recvmsg",
        215 => "munmap",
        216 => "mremap",
        222 => "mmap",
        226 => "mprotect",
        228 => "mlock",
        233 => "madvise",
        274 => "sched_setattr",
        284 => "mlock2",
        _ => "",
    };
    Some(if name.is_empty() { format!("in system call {nr}") } else { format!("in system call {nr} ({name})") })
}

/// One CPU's line of /proc/stat, in clock ticks: user (with nice), system, irq (with softirq), idle (with iowait).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub user: u64,
    pub system: u64,
    pub irq: u64,
    pub idle: u64,
}

pub fn parse_cpu_times(stat: &str, cpu: u32) -> Option<CpuTimes> {
    let name = format!("cpu{cpu}");
    let line = stat.lines().find(|l| l.split_whitespace().next() == Some(&name))?;
    let f: Vec<u64> = line.split_whitespace().skip(1).map(|f| f.parse().unwrap_or(0)).collect();
    let at = |i: usize| f.get(i).copied().unwrap_or(0);
    Some(CpuTimes { user: at(0) + at(1), system: at(2), irq: at(5) + at(6), idle: at(3) + at(4) })
}

impl CpuTimes {
    /// "92% busy (user 80%, system 10%, irq 2%)" between two readings; None when no tick passed.
    pub fn busy_text(&self, then: &CpuTimes) -> Option<String> {
        let d = |a: u64, b: u64| a.saturating_sub(b);
        let (u, s, q, i) =
            (d(self.user, then.user), d(self.system, then.system), d(self.irq, then.irq), d(self.idle, then.idle));
        let all = u + s + q + i;
        (all != 0).then(|| {
            let pct = |n: u64| (n * 100 + all / 2) / all;
            format!("{}% busy (user {}%, system {}%, irq {}%)", pct(u + s + q), pct(u), pct(s), pct(q))
        })
    }
}

/// The `total=` (microseconds stalled since boot) of a /proc/pressure file's `some` or `full` line.
pub fn parse_psi(text: &str, kind: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.split_whitespace().next() == Some(kind))?;
    line.split_whitespace().find_map(|f| f.strip_prefix("total=")).and_then(|v| v.parse().ok())
}

/// What the watch did about a stall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// off its core, to these host CPUs
    Yes(u64),
    /// off its core already (an earlier stall's hold)
    Already(u64),
    /// the thread slept although its wake was sent: woken again
    Woken,
    /// the thread was runnable and had a CPU: busy, not waiting for its core
    Running,
    /// the thread was not runnable (its state letter): another core would not run it either
    NotRunnable(char),
    /// cpu-pin-escape-ms=0
    Off,
    /// no single core to leave (its mask)
    NoPin(u64),
}

/// One stall, as its line says it.
#[derive(Debug, Clone)]
pub struct Report {
    pub vcpu: usize,
    /// the host CPU the vCPU is pinned to, or the waiting thread's last (-1: unknown)
    pub host_cpu: i32,
    pub kind: Kind,
    /// how long the wait was when the watch saw it over the limit, and in all
    pub seen_ms: f64,
    pub ms: f64,
    /// the iOS thread (Down, Kick)
    pub pid: i32,
    pub tid: u32,
    pub state: Option<ThreadStat>,
    pub moved: Moved,
    pub escape_ms: u32,
    /// a thread that was not runnable: what it was in (syscall_text)
    pub call: Option<String>,
    pub core: Option<String>,
    /// how long the core was watched for `core`, from the moment the watch saw the stall, ms
    pub core_ms: f64,
    /// who was runnable on the core ("" = not looked at)
    pub there: String,
    /// the waiting thread's own time on a CPU and runnable without one, ms, during the stall
    pub ran_ms: Option<(f64, f64)>,
    /// PSI totals' growth, ms: cpu some, memory some, memory full, io some
    pub psi_ms: Option<[f64; 4]>,
}

pub fn stall_line(r: &Report) -> String {
    let mut s = format!("stall: vCPU {}", r.vcpu);
    if r.host_cpu >= 0 {
        s += &format!(" (host CPU {})", r.host_cpu);
    }
    s += &format!(": {} for {:.1} ms", r.kind.text(), r.ms);
    let who = if r.kind.ios_thread() { format!("pid {} tid {}", r.pid, r.tid) } else { "the vCPU's".to_owned() };
    match &r.state {
        Some(t) => s += &format!(" (thread {who}: state {}, last on host CPU {})", t.state, t.cpu),
        None => s += &format!(" (thread {who})"),
    }
    s += &match r.moved {
        Moved::Yes(mask) => format!(
            "; moved off its core to host CPUs {mask:#x} {:.1} ms into the wait (cpu-pin-escape-ms={}), back on it {RETURN_GRACE_MS} ms after the stall (at most {HOLD_MS} ms)",
            r.seen_ms, r.escape_ms
        ),
        Moved::Already(mask) => format!("; off its core already (host CPUs {mask:#x})"),
        Moved::Woken => format!("; it slept although its wake was sent: woken again {:.1} ms into the wait", r.seen_ms),
        Moved::Running => {
            "; not moved: the thread had a CPU and ran (busy in host or kernel code, not waiting for its core)".to_owned()
        }
        Moved::NotRunnable(c) => format!(
            "; not moved: the thread was not runnable (state {c}{}), a core is not what it waits for",
            r.call.as_ref().map_or(String::new(), |c| format!(", {c}"))
        ),
        Moved::Off => "; not moved (cpu-pin-escape-ms=0)".to_owned(),
        Moved::NoPin(mask) => format!("; not moved: no one core to leave (host CPUs {mask:#x})"),
    };
    if let Some(core) = &r.core {
        s += &format!("; host CPU {} in the {:.0} ms from then: {core}", r.host_cpu, r.core_ms);
    }
    if !r.there.is_empty() {
        s += &format!("; runnable there: {}", r.there);
    }
    if let Some((ran, waited)) = r.ran_ms {
        s += &format!("; to the stall's end the thread had a CPU for {ran:.1} ms and waited for one {waited:.1} ms");
    }
    if let Some([cpu, mem, full, io]) = r.psi_ms {
        s += &format!("; PSI: cpu +{cpu:.0} ms, memory +{mem:.0} ms (full +{full:.0}), io +{io:.0} ms");
    }
    s
}

/// The 10 s line's part for one lateness histogram: "N: p50 a p99 b max c us; over 2 ms x, 10 ms y, 50 ms z".
pub fn late_text(h: &Hist) -> String {
    if h.n == 0 {
        return "none".to_owned();
    }
    let us = |ns: u64| ns as f64 / 1000.0;
    format!(
        "{}: p50 {:.0} p99 {:.0} max {:.0} us; over 2 ms {}, 10 ms {}, 50 ms {}",
        h.n,
        us(h.quantile(0.5)),
        us(h.quantile(0.99)),
        us(h.max_ns),
        h.over(2_000_000),
        h.over(10_000_000),
        h.over(50_000_000)
    )
}

/// The 10 s line's numbers.
pub struct Summary<'a> {
    pub limit_ms: u32,
    pub stalls: u32,
    pub longest_ms: f64,
    /// "release 2, timer 1"
    pub kinds: String,
    /// stalls past the lines of this 10 s
    pub unsaid: u32,
    pub moved: u32,
    pub woken: u32,
    /// vCPUs off their core now
    pub off_now: u32,
    pub timers: &'a Hist,
    pub wakes: &'a Hist,
}

pub fn summary_line(s: &Summary) -> String {
    let mut t = format!("stall: 10 s: {} waits over {} ms", s.stalls, s.limit_ms);
    if s.stalls != 0 {
        t += &format!(" (longest {:.1} ms; {})", s.longest_ms, s.kinds);
    }
    if s.unsaid != 0 {
        t += &format!(", {} of them without a line", s.unsaid);
    }
    t += &format!(", {} moved off their core", s.moved);
    if s.woken != 0 {
        t += &format!(", {} woken again", s.woken);
    }
    t += &format!(
        ", {} vCPUs off it now; timers taken late by: {}; interrupts sent by other threads taken late by: {}",
        s.off_now,
        late_text(s.timers),
        late_text(s.wakes)
    );
    t
}

#[cfg(all(xh_machine, not(test)))]
mod machine {
    use super::*;
    use crate::cpu::{self, MAX_CPUS};
    use crate::{session, task};
    use std::sync::atomic::Ordering::AcqRel;
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant};

    /// The look at /proc's threads ([`runnable_on`]) on a thread of its own at SCHED_IDLE (2026-12-13). It ran in the
    /// watch's loop: up to [`SCAN_BUDGET`] (25 ms) of reading /proc on a normal-priority thread, on whichever core it
    /// was, while the loop saw no stall end and moved no vCPU. 61 of ig5's and perf2's 67 stall lines that carry `the look
    /// stopped at 25 ms` are 38-45 ms long (the limit, the look and the loop's next pass; without it mostly 10-25 ms),
    /// their thread with 0.0-0.3 ms on a CPU, and the vCPU kept off its core 50 ms past that late end. Now the loop
    /// asks ([`ask_look`]) and goes on; the look runs only where a core is otherwise idle; the line waits for it at most
    /// [`LOOK_WAIT_MS`] and says when it is not done.
    struct Look {
        /// the look asked for: its number, the host CPU, the threads not to name
        want: Option<(u64, i32, (i32, u32))>,
        /// the last look done: its number, its text
        done: Option<(u64, String)>,
    }
    static LOOK: Mutex<Look> = Mutex::new(Look { want: None, done: None });
    static LOOK_CV: Condvar = Condvar::new();
    /// How long a stall's line waits for its look, from the moment the stall was seen, ms.
    const LOOK_WAIT_MS: u32 = 250;

    fn look_state() -> std::sync::MutexGuard<'static, Look> {
        LOOK.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn ask_look(id: u64, cpu: i32, not: (i32, u32)) {
        look_state().want = Some((id, cpu, not));
        LOOK_CV.notify_one();
    }

    /// The text of look `id` when it is done (taken), else None.
    fn take_look(id: u64) -> Option<String> {
        let mut g = look_state();
        match g.done.take() {
            Some((done, text)) if done == id => Some(text),
            other => {
                g.done = other;
                None
            }
        }
    }

    fn look_done(id: u64) -> bool {
        look_state().done.as_ref().is_some_and(|(done, _)| *done == id)
    }

    /// The looking thread: SCHED_IDLE (below every nice level: it never takes a core from a vCPU, an iOS thread or
    /// One UI), any host CPU, until the session stops.
    fn looker() {
        let all = u64::MAX;
        // SAFETY: sched_setaffinity of this thread with a mask of 8 bytes; Linux takes the CPUs of it that it has.
        unsafe { libc::syscall(libc::SYS_sched_setaffinity, 0, 8usize, &all as *const u64) };
        let param = libc::sched_param { sched_priority: 0 };
        // SAFETY: this thread (0) to SCHED_IDLE, priority 0, a valid sched_param.
        if unsafe { libc::sched_setscheduler(0, libc::SCHED_IDLE, &param) } != 0 {
            logi!(
                "stall: the look's thread is not SCHED_IDLE ({}): it runs at normal priority",
                std::io::Error::last_os_error()
            );
        }
        loop {
            let (id, cpu, not) = {
                let mut g = look_state();
                loop {
                    if session::stopping() {
                        return;
                    }
                    if let Some(w) = g.want.take() {
                        break w;
                    }
                    g = LOOK_CV.wait_timeout(g, Duration::from_secs(1)).map_or_else(|p| p.into_inner().0, |r| r.0);
                }
            };
            let text = runnable_on(cpu, not);
            look_state().done = Some((id, text));
        }
    }
    use xh_core::logi;

    /// How long the core is watched (its /proc/stat times) from the moment a stall is seen, ms: its line waits for it.
    const CORE_MS: u32 = 40;
    /// Stall lines in one 10 s; the rest are counted in the 10 s line.
    const LINES: u32 = 8;
    /// The look at /proc's threads: at most once in this long, and no longer than this.
    const SCAN_EVERY: Duration = Duration::from_secs(5);
    const SCAN_BUDGET: Duration = Duration::from_millis(25);

    /// A stall the watch has seen and not yet said: what it read at its start.
    struct Open {
        kind: Kind,
        since: u64,
        seen: u64,
        pid: i32,
        tid: u32,
        host_cpu: i32,
        state: Option<ThreadStat>,
        moved: Moved,
        call: Option<String>,
        times: Option<CpuTimes>,
        sched: Option<(u64, u64)>,
        psi: Option<[u64; 4]>,
        /// the look at the core's runnable threads asked for this stall ([`ask_look`])
        look: Option<u64>,
        /// over: its length (ms), the thread's CPU time and wait, PSI's growth
        end: Option<StallEnd>,
    }
    type StallEnd = (f64, Option<(f64, f64)>, Option<[f64; 4]>);

    fn read(path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    /// /proc's directory of the thread that waits: the iOS thread's, or the vCPU's own.
    fn thread_dir(kind: Kind, vtid: i32, pid: i32, tid: u32) -> String {
        if kind.ios_thread() {
            format!("/proc/{pid}/task/{tid}")
        } else {
            format!("/proc/self/task/{vtid}")
        }
    }

    fn psi() -> Option<[u64; 4]> {
        let (cpu, mem, io) = (read("/proc/pressure/cpu")?, read("/proc/pressure/memory")?, read("/proc/pressure/io")?);
        Some([
            parse_psi(&cpu, "some")?,
            parse_psi(&mem, "some")?,
            parse_psi(&mem, "full").unwrap_or(0),
            parse_psi(&io, "some")?,
        ])
    }

    /// The host's threads that are runnable (or running) on host CPU `cpu` now, realtime ones first: names, at most
    /// six. A look at every thread's stat, stopped at SCAN_BUDGET.
    fn runnable_on(cpu: i32, not: (i32, u32)) -> String {
        let began = Instant::now();
        let mut found: Vec<(bool, String)> = Vec::new();
        let mut cut = false;
        let Ok(procs) = std::fs::read_dir("/proc") else { return String::new() };
        'all: for p in procs.flatten() {
            let name = p.file_name();
            let Some(pid) = name.to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
            let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else { continue };
            for t in tasks.flatten() {
                if began.elapsed() > SCAN_BUDGET {
                    cut = true;
                    break 'all;
                }
                let tname = t.file_name();
                let Some(tid) = tname.to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
                if tid == not.1 || tid as i32 == not.0 {
                    continue;
                }
                let Some(st) = read(&format!("/proc/{pid}/task/{tid}/stat")).and_then(|s| parse_thread_stat(&s)) else {
                    continue;
                };
                if st.state == 'R' && st.cpu == cpu {
                    let class = policy_text(st.policy, st.rt_priority);
                    let sep = if class.is_empty() { "" } else { ", " };
                    found.push((!class.is_empty(), format!("{} (pid {pid} tid {tid}{sep}{class})", st.comm)));
                }
            }
        }
        found.sort_by_key(|(rt, _)| !rt);
        let more = found.len().saturating_sub(6);
        let mut text = found.into_iter().take(6).map(|(_, t)| t).collect::<Vec<_>>().join(", ");
        if text.is_empty() {
            text = "none".to_owned();
        }
        if more != 0 {
            text += &format!(" and {more} more");
        }
        if cut {
            text += " (the look stopped at 25 ms)";
        }
        text
    }

    /// A look of half a millisecond at a thread found runnable: None when it had a CPU (busy, in host or kernel code:
    /// its CPU time, which Linux brings up to date at each read of schedstat, grew by half of that), else its state
    /// letter at the look's end. zm188/zm189: 51 of 110 moves off a core left the stall 25 ms and more, the thread
    /// with no CPU time and no run-queue wait to the stall's end: it was not waiting for a core (a letter other than R
    /// here), and another core does not run it sooner.
    fn look(dir: &str) -> Option<char> {
        let ran = || read(&format!("{dir}/schedstat")).map(|s| parse_schedstat(&s).0);
        let before = ran();
        std::thread::sleep(Duration::from_micros(500));
        if before.zip(ran()).is_some_and(|(a, b)| b.saturating_sub(a) >= 250_000) {
            return None;
        }
        Some(read(&format!("{dir}/stat")).and_then(|s| parse_thread_stat(&s)).map_or('R', |s| s.state))
    }

    /// vCPU `vcpu`'s host CPUs changed (off its core, or back): its own thread now; the iOS thread it waits for by
    /// that thread (task.rs, thread_run's wait, which the poke wakes), the others at their next release.
    fn place(vcpu: usize) {
        task::PLACE_EPOCH.fetch_add(1, AcqRel);
        let v = cpu::vcpu(vcpu);
        let tid = v.tid.load(Relaxed);
        if let (Some(hook), true) = (cpu::place_hook(), tid > 0) {
            hook(tid, vcpu);
        }
        if v.run_word.load(Relaxed) != 0 {
            cpu::poke(vcpu);
        }
    }

    fn main(escape_ms: u32) {
        // On any host CPU: the thread that made this one may be on one core, and the watch must run when a core does
        // not. Normal priority, no realtime class (oneos/interface.md).
        let all = u64::MAX;
        // SAFETY: sched_setaffinity of this thread with a mask of 8 bytes; Linux takes the CPUs of it that it has.
        unsafe { libc::syscall(libc::SYS_sched_setaffinity, 0, 8usize, &all as *const u64) };
        let hz = match crate::hostcalls::info().timebase_hz {
            0 => cpu::counter_hz(),
            hz => hz,
        };
        let limit_ms = if escape_ms != 0 { escape_ms } else { REPORT_ONLY_MS };
        let (limit, hold) = (u64::from(limit_ms) * hz / 1000, u64::from(HOLD_MS) * hz / 1000);
        let grace = u64::from(RETURN_GRACE_MS) * hz / 1000;
        let period = Duration::from_micros(u64::from(limit_ms) * 500);
        let core_watch = u64::from(CORE_MS) * hz / 1000;
        let ms = |ticks: u64| crate::perf::ticks_ns(ticks) as f64 / 1e6;
        let mut open: [Option<Open>; MAX_CPUS] = [const { None }; MAX_CPUS];
        let mut last_scan: Option<Instant> = None;
        let mut looks = 0u64;
        let look_wait = u64::from(LOOK_WAIT_MS) * hz / 1000;
        // the 10 s line
        let mut line_at = Instant::now();
        let (mut stalls, mut moved, mut woken, mut longest, mut said) = ([0u32; KINDS.len()], 0u32, 0u32, 0f64, 0u32);
        let mut late: [[Hist; 4]; MAX_CPUS] = std::array::from_fn(|_| Default::default());
        loop {
            std::thread::sleep(period);
            if session::stopping() {
                return;
            }
            for (i, v) in cpu::vcpus().iter().enumerate() {
                let now = cpu::counter();
                let (view, pid, tid) = task::stall_view(v);
                let verdict = check(&view, now, limit);
                let vtid = v.tid.load(Relaxed);
                // The stall that was open is over (or it is another wait now): its numbers.
                if let Some(o) = open[i].as_mut().filter(|o| o.end.is_none() && verdict != Some((o.kind, o.since))) {
                    let dir = thread_dir(o.kind, vtid, o.pid, o.tid);
                    let ran_ms = o.sched.zip(read(&format!("{dir}/schedstat")).map(|s| parse_schedstat(&s))).map(
                        |((run0, wait0), (run, wait))| {
                            (run.saturating_sub(run0) as f64 / 1e6, wait.saturating_sub(wait0) as f64 / 1e6)
                        },
                    );
                    let psi_ms = o
                        .psi
                        .zip(psi())
                        .map(|(a, b)| std::array::from_fn(|k| b[k].saturating_sub(a[k]) as f64 / 1000.0));
                    o.end = Some((ms(now.saturating_sub(o.since)), ran_ms, psi_ms));
                    // Off its core for this stall (or an earlier one's hold): back RETURN_GRACE_MS after its end, not
                    // at the end of the whole hold.
                    if matches!(o.moved, Moved::Yes(_) | Moved::Already(_)) {
                        let until = v.escape_until.load(Relaxed);
                        v.escape_until.store(return_at(until, now, grace), Relaxed);
                    }
                }
                // Its line, once the core has been watched for CORE_MS from the moment the stall was seen (a stall
                // the escape cut short is over before the core's times have moved), or at once for the next stall.
                if open[i].as_ref().is_some_and(|o| {
                    o.end.is_some()
                        && (verdict.is_some()
                            || (now.saturating_sub(o.seen) >= core_watch
                                && o.look.is_none_or(|id| look_done(id) || now.saturating_sub(o.seen) >= look_wait)))
                }) {
                    let o = open[i].take().expect("checked");
                    let (stall_ms, ran_ms, psi_ms) = o.end.expect("checked");
                    let core = o.times.zip(read("/proc/stat")).and_then(|(then, stat)| {
                        parse_cpu_times(&stat, o.host_cpu as u32).and_then(|t| t.busy_text(&then))
                    });
                    let r = Report {
                        vcpu: i,
                        host_cpu: o.host_cpu,
                        kind: o.kind,
                        seen_ms: ms(o.seen.saturating_sub(o.since)),
                        ms: stall_ms,
                        pid: o.pid,
                        tid: o.tid,
                        state: o.state,
                        moved: o.moved,
                        escape_ms,
                        call: o.call,
                        core,
                        core_ms: ms(now.saturating_sub(o.seen)),
                        there: match o.look {
                            None => String::new(),
                            Some(id) => take_look(id)
                                .unwrap_or_else(|| "not looked at yet (the look runs at SCHED_IDLE)".to_owned()),
                        },
                        ran_ms,
                        psi_ms,
                    };
                    stalls[KINDS.iter().position(|k| *k == r.kind).unwrap_or(0)] += 1;
                    longest = longest.max(r.ms);
                    if said < LINES {
                        said += 1;
                        logi!("{}", stall_line(&r));
                    }
                }
                let escaped = v.escape_until.load(Relaxed);
                if let (Some((kind, since)), true) = (verdict, open[i].is_none()) {
                    // A new stall: who waits, in what state, and the way out.
                    let dir = thread_dir(kind, vtid, pid, tid);
                    let state = read(&format!("{dir}/stat")).and_then(|s| parse_thread_stat(&s));
                    let pin = cpu::place_mask_for(i);
                    let letter = state.as_ref().map_or('R', |s| s.state);
                    let mut call = None;
                    let how =
                        if letter == 'S' && escape_ms != 0 && matches!(kind, Kind::IdleWake | Kind::Up | Kind::Down) {
                            // Asleep with its wake sent (the line up, the trap posted, the release made): the wake again.
                            match kind {
                                Kind::IdleWake => cpu::wake_idle(i),
                                Kind::Up => cpu::poke(i),
                                _ => {
                                    task::stall_wake_released(v, since);
                                }
                            }
                            woken += 1;
                            Moved::Woken
                        } else if letter != 'R' {
                            call = read(&format!("{dir}/syscall")).and_then(|s| syscall_text(&s));
                            Moved::NotRunnable(letter)
                        } else {
                            match look(&dir) {
                                None => Moved::Running,
                                // Asleep or blocked by the look's end: no core is what it waits for (not moved).
                                Some(after) if after != 'R' => {
                                    call = read(&format!("{dir}/syscall")).and_then(|s| syscall_text(&s));
                                    Moved::NotRunnable(after)
                                }
                                Some(_) if escaped != 0 => Moved::Already(pin),
                                Some(_) if pin.count_ones() != 1 => Moved::NoPin(pin),
                                Some(_) if escape_ms == 0 => Moved::Off,
                                Some(_) => {
                                    v.escape_until.store(now + hold, Relaxed);
                                    let to = cpu::place_mask_for(i);
                                    if to == pin {
                                        v.escape_until.store(0, Relaxed);
                                        Moved::NoPin(pin)
                                    } else {
                                        place(i);
                                        moved += 1;
                                        Moved::Yes(to)
                                    }
                                }
                            }
                        };
                    let host_cpu = if pin.count_ones() == 1 && escaped == 0 {
                        pin.trailing_zeros() as i32
                    } else {
                        state.as_ref().map_or(-1, |s| s.cpu)
                    };
                    // After the way out: what the line needs at the stall's end, and who has the core.
                    let times = (host_cpu >= 0)
                        .then(|| read("/proc/stat").and_then(|s| parse_cpu_times(&s, host_cpu as u32)))
                        .flatten();
                    // Who else has the core: asked of the looking thread, said in the line when it is done.
                    let look = (host_cpu >= 0 && last_scan.is_none_or(|t| t.elapsed() >= SCAN_EVERY)).then(|| {
                        last_scan = Some(Instant::now());
                        looks += 1;
                        ask_look(looks, host_cpu, (vtid, tid));
                        looks
                    });
                    open[i] = Some(Open {
                        kind,
                        since,
                        seen: now,
                        pid,
                        tid,
                        host_cpu,
                        state,
                        moved: how,
                        call,
                        times,
                        sched: read(&format!("{dir}/schedstat")).map(|s| parse_schedstat(&s)),
                        psi: psi(),
                        look,
                        end: None,
                    });
                } else if escaped != 0 && now >= escaped && open[i].is_none() {
                    // The hold is over: back on its core (the iOS threads follow at their next release).
                    v.escape_until.store(0, Relaxed);
                    place(i);
                }
            }
            if line_at.elapsed() >= Duration::from_secs(10) {
                line_at = Instant::now();
                let (mut timers, mut wakes) = (Hist::default(), Hist::default());
                let mut off = 0;
                for (i, v) in cpu::vcpus().iter().enumerate() {
                    for (k, was) in late[i].iter_mut().enumerate() {
                        let h = v.late[k].snapshot();
                        let sum =
                            if k == cpu::LATE_TIMER || k == cpu::LATE_IDLE_TIMER { &mut timers } else { &mut wakes };
                        sum.merge(&h.since(was));
                        *was = h;
                    }
                    off += u32::from(v.escape_until.load(Relaxed) != 0);
                }
                let n: u32 = stalls.iter().sum();
                let kinds: Vec<String> = KINDS
                    .iter()
                    .zip(&stalls)
                    .filter(|(_, n)| **n != 0)
                    .map(|(k, n)| format!("{} {n}", k.short()))
                    .collect();
                if n != 0 || timers.n != 0 || wakes.n != 0 {
                    logi!(
                        "{}",
                        summary_line(&Summary {
                            limit_ms,
                            stalls: n,
                            longest_ms: longest,
                            kinds: kinds.join(", "),
                            unsaid: n.saturating_sub(said),
                            moved,
                            woken,
                            off_now: off,
                            timers: &timers,
                            wakes: &wakes,
                        })
                    );
                }
                (stalls, moved, woken, longest, said) = ([0; KINDS.len()], 0, 0, 0.0, 0);
            }
        }
    }

    /// Starts the watch (once), after the first vCPU: with the session's cpu-pin-escape-ms ([`set_escape`]).
    pub fn start() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let escape_ms = ESCAPE_MS.load(Relaxed);
            let made = std::thread::Builder::new().name("xnuhost-stall".into()).spawn(move || main(escape_ms));
            if made.is_err() {
                xh_core::loge!("stall: no thread: no stall lines and no escape from a core");
                return;
            }
            if std::thread::Builder::new().name("xnuhost-look".into()).spawn(looker).is_err() {
                xh_core::loge!("stall: no looking thread: the stall lines name no runnable threads");
            }
            if escape_ms != 0 {
                logi!(
                    "stall: a vCPU whose thread, or the iOS thread it runs, has waited {escape_ms} ms for its one host \
                     core runs on the other cores of its kind until {RETURN_GRACE_MS} ms after the stall, at most {HOLD_MS} ms (cpu-pin-escape-ms={escape_ms}; 0: off); a \
                     line a stall, and every 10 s how late timers and interrupts were taken"
                );
            } else {
                logi!(
                    "stall: waits over {REPORT_ONLY_MS} ms of a vCPU's thread or of the iOS thread it runs are reported, \
                     and the vCPU stays on its core (cpu-pin-escape-ms=0); every 10 s how late timers and interrupts \
                     were taken"
                );
            }
        });
    }
}

#[cfg(all(xh_machine, not(test)))]
pub use machine::start;

/// No machine here: nothing to watch.
#[cfg(any(not(xh_machine), test))]
pub fn start() {}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 24_000; // ticks at 24 MHz

    #[test]
    fn waits_by_state() {
        let limit = 8 * MS;
        let now = 1000 * MS;
        let v = View { started: true, ..View::default() };
        // on time: nothing, in any state
        assert_eq!(check(&v, now, limit), None);
        assert_eq!(check(&View { started: false, sig_sent_at: 1, ..v }, now, limit), None);
        // idle: woken for an interrupt and still idle; the stamp alone (the line already taken) is not a wait
        let idle = View { idle: true, irq_pending: true, idle_wake_at: now - 9 * MS, ..v };
        assert_eq!(check(&idle, now, limit), Some((Kind::IdleWake, now - 9 * MS)));
        assert_eq!(check(&View { irq_pending: false, ..idle }, now, limit), None);
        assert_eq!(check(&View { idle_wake_at: now - 7 * MS, ..idle }, now, limit), None);
        // idle past the timer's deadline; a deadline to come is no wait; a host timer left armed in idle is not read
        let t = View { idle: true, idle_until: now - 20 * MS, timer_host_at: now - 20 * MS, ..v };
        assert_eq!(check(&t, now, limit), Some((Kind::IdleTimer, now - 20 * MS)));
        assert_eq!(check(&View { idle_until: now + 5 * MS, ..t }, now, limit), None);
        assert_eq!(check(&View { idle_until: 0, ..t }, now, limit), None);
        // kernel or host code: a signal not taken, the host timer's signal not taken
        let k = View { sig_sent_at: now - 30 * MS, ..v };
        assert_eq!(check(&k, now, limit), Some((Kind::Signal, now - 30 * MS)));
        let k = View { timer_host_at: now - 12 * MS, ..v };
        assert_eq!(check(&k, now, limit), Some((Kind::Timer, now - 12 * MS)));
        assert_eq!(check(&View { timer_host_at: now + MS, ..v }, now, limit), None);
        // a released thread: not started (its last wake is the release before), started and running, kicked and not
        // back, trapped and not seen; while it runs the vCPU's own timer signal still counts
        let r = View { run_word: 6, released_at: now - 100 * MS, woken_at: now - 300 * MS, ..v };
        assert_eq!(check(&r, now, limit), Some((Kind::Down, now - 100 * MS)));
        let run = View { woken_at: now - 100 * MS + 10, ..r };
        assert_eq!(check(&run, now, limit), None);
        let kicked = View { run_word: 7, kicked_at: now - 50 * MS, ..run };
        assert_eq!(check(&kicked, now, limit), Some((Kind::Kick, now - 50 * MS)));
        assert_eq!(check(&View { kicked_at: now - 400 * MS, ..kicked }, now, limit), None); // an older release's kick
        let up = View { trapped: true, entered_at: now - 9 * MS, ..kicked };
        assert_eq!(check(&up, now, limit), Some((Kind::Up, now - 9 * MS)));
        assert_eq!(check(&View { entered_at: now - MS, ..up }, now, limit), None);
        // posted by the trap before this release (the word not yet cleared by the stub): the release's own state
        assert_eq!(check(&View { entered_at: now - 500 * MS, ..up }, now, limit), Some((Kind::Kick, now - 50 * MS)));
        let timer = View { timer_host_at: now - 40 * MS, ..run };
        assert_eq!(check(&timer, now, limit), Some((Kind::Timer, now - 40 * MS)));
        // a signal stamp is not read during a release (the raiser kicks the iOS thread then)
        assert_eq!(check(&View { sig_sent_at: now - 90 * MS, ..run }, now, limit), None);
        assert!(KINDS.iter().all(|k| !k.text().is_empty() && !k.short().is_empty()));
        assert!(Kind::Down.ios_thread() && Kind::Kick.ios_thread() && !Kind::Up.ios_thread());
    }

    /// A vCPU moved off its core goes back RETURN_GRACE_MS after the stall ends, never later than the hold; one on its
    /// core stays so (2026-12-12; before, 500 ms off its core for every move).
    #[test]
    fn a_moved_vcpu_goes_back_soon_after_the_stall() {
        let (ms, move_at) = (1_000u64, 10_000_000u64);
        let until = move_at + u64::from(HOLD_MS) * ms;
        let grace = u64::from(RETURN_GRACE_MS) * ms;
        // over 30 ms after the move: back 80 ms after the move, not 500
        assert_eq!(return_at(until, move_at + 30 * ms, grace), move_at + 80 * ms);
        // a stall longer than the hold: the hold's end
        assert_eq!(return_at(until, move_at + 490 * ms, grace), until);
        // a later stall in the hold never lengthens it
        let early = return_at(until, move_at + 10 * ms, grace);
        assert_eq!(return_at(early, move_at + 200 * ms, grace), early);
        // not off its core: nothing to do
        assert_eq!(return_at(0, move_at, grace), 0);
    }

    #[test]
    fn escape_masks() {
        // the S25 Ultra: vCPU 2 on host CPU 0 of 0xff; vCPU 0 on host CPU 6
        assert_eq!(escape_mask(0x01, 0xff), 0xfe);
        assert_eq!(escape_mask(0x40, 0xff), 0xbf);
        // the S24 Ultra's E vCPUs: the other E core; one core of a kind, or no pin: nothing to leave
        assert_eq!(escape_mask(0x1, 0x3), 0x2);
        assert_eq!(escape_mask(0x80, 0x80), 0x80);
        assert_eq!(escape_mask(0xfc, 0xfc), 0xfc);
        assert_eq!(escape_mask(0, 0xff), 0);
    }

    #[test]
    fn proc_texts() {
        let stat = "4242 (kworker/u17:3 (x)) R 2 0 0 0 -1 69238880 0 0 0 0 5 310 0 0 -51 0 1 0 2140 0 0 \
                    18446744073709551615 0 0 0 0 0 0 0 2147483647 0 0 0 0 17 3 50 1 0 0 0 0 0 0 0 0 0 0 0\n";
        let t = parse_thread_stat(stat).unwrap();
        assert_eq!(t, ThreadStat { comm: "kworker/u17:3 (x)".into(), state: 'R', cpu: 3, policy: 1, rt_priority: 50 });
        assert_eq!(policy_text(t.policy, t.rt_priority), "FIFO 50");
        assert_eq!(
            (policy_text(0, 0), policy_text(2, 1), policy_text(6, 0)),
            ("".into(), "RR 1".into(), "deadline".into())
        );
        assert_eq!(parse_thread_stat("1 (a) S 1 2"), None);
        assert_eq!(parse_thread_stat(""), None);
        assert_eq!(parse_schedstat("123456789 98765 42\n"), (123456789, 98765));
        assert_eq!(parse_schedstat(""), (0, 0));
        let proc_stat =
            "cpu  10 0 10 100 0 0 0 0 0 0\ncpu0 1 1 2 50 5 3 4 0 0 0\ncpu1 100 0 20 60 0 10 10 0 0 0\nintr 5 1\n";
        let a = parse_cpu_times(proc_stat, 1).unwrap();
        assert_eq!(a, CpuTimes { user: 100, system: 20, irq: 20, idle: 60 });
        assert_eq!(parse_cpu_times(proc_stat, 0).unwrap(), CpuTimes { user: 2, system: 2, irq: 7, idle: 55 });
        assert_eq!(parse_cpu_times(proc_stat, 7), None);
        let b = CpuTimes { user: 180, system: 30, irq: 30, idle: 60 };
        assert_eq!(b.busy_text(&a).unwrap(), "100% busy (user 80%, system 10%, irq 10%)");
        assert_eq!(a.busy_text(&a), None);
        let psi =
            "some avg10=1.20 avg60=0.50 avg300=0.10 total=123456\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=789\n";
        assert_eq!(
            (parse_psi(psi, "some"), parse_psi(psi, "full"), parse_psi("", "some")),
            (Some(123456), Some(789), None)
        );
    }

    #[test]
    fn lines() {
        let mut r = Report {
            vcpu: 3,
            host_cpu: 1,
            kind: Kind::Down,
            seen_ms: 9.5,
            ms: 11.2,
            pid: 4000,
            tid: 4012,
            state: Some(ThreadStat { comm: "xnuhost-tasks".into(), state: 'R', cpu: 1, policy: 0, rt_priority: 0 }),
            moved: Moved::Yes(0xfd),
            escape_ms: 8,
            call: None,
            core: Some("100% busy (user 90%, system 8%, irq 2%)".into()),
            core_ms: 41.7,
            there: "provider@2.7-se (pid 900 tid 950), irq/300-cam (pid 301 tid 301, FIFO 50)".into(),
            ran_ms: Some((0.4, 10.6)),
            psi_ms: Some([9.0, 0.0, 0.0, 1.0]),
        };
        assert_eq!(
            stall_line(&r),
            "stall: vCPU 3 (host CPU 1): the iOS thread it released did not start for 11.2 ms (thread pid 4000 tid 4012: \
             state R, last on host CPU 1); moved off its core to host CPUs 0xfd 9.5 ms into the wait \
             (cpu-pin-escape-ms=8), back on it 50 ms after the stall (at most 500 ms); host CPU 1 in the 42 ms from then: 100% busy (user 90%, \
             system 8%, irq 2%); runnable there: provider@2.7-se (pid 900 tid 950), irq/300-cam (pid 301 tid 301, FIFO \
             50); to the stall's end the thread had a CPU for 0.4 ms and waited for one 10.6 ms; PSI: cpu +9 ms, memory \
             +0 ms (full +0), io +1 ms"
        );
        r = Report {
            kind: Kind::Timer,
            moved: Moved::NotRunnable('D'),
            state: None,
            core: None,
            there: String::new(),
            ran_ms: None,
            psi_ms: None,
            host_cpu: -1,
            ms: 233.0,
            ..r
        };
        assert_eq!(
            stall_line(&r),
            "stall: vCPU 3: its thread did not take the host timer's signal for 233.0 ms (thread the vCPU's); not moved: \
             the thread was not runnable (state D), a core is not what it waits for"
        );
        r.call = syscall_text("215 0x0 0x7000000 0x0 0x0 0x0 0x0 0x7ff 0x7ff\n");
        assert!(stall_line(&r).contains("(state D, in system call 215 (munmap)), a core is"));
        assert_eq!(syscall_text("-1 0x7ff 0x7ff\n").as_deref(), Some("not in a system call"));
        assert_eq!(syscall_text("999 0 0\n").as_deref(), Some("in system call 999"));
        assert_eq!((syscall_text("running\n"), syscall_text("")), (None, None));
        for (m, text) in [
            (Moved::Off, "; not moved (cpu-pin-escape-ms=0)"),
            (Moved::NoPin(0xfc), "; not moved: no one core to leave (host CPUs 0xfc)"),
            (Moved::Already(0xfe), "; off its core already (host CPUs 0xfe)"),
            (Moved::Woken, "; it slept although its wake was sent: woken again 9.5 ms into the wait"),
            (
                Moved::Running,
                "; not moved: the thread had a CPU and ran (busy in host or kernel code, not waiting for its core)",
            ),
        ] {
            assert!(stall_line(&Report { moved: m, ..r.clone() }).ends_with(text));
        }
        let mut h = Hist::default();
        assert_eq!(late_text(&h), "none");
        for ns in [20_000, 30_000, 40_000, 3_000_000, 60_000_000] {
            h.add(ns);
        }
        assert_eq!(late_text(&h), "5: p50 41 p99 60000 max 60000 us; over 2 ms 2, 10 ms 1, 50 ms 1");
        let none = Hist::default();
        let mut s = Summary {
            limit_ms: 8,
            stalls: 3,
            longest_ms: 12.4,
            kinds: "release 2, timer 1".into(),
            unsaid: 0,
            moved: 2,
            woken: 0,
            off_now: 1,
            timers: &h,
            wakes: &none,
        };
        assert_eq!(
            summary_line(&s),
            "stall: 10 s: 3 waits over 8 ms (longest 12.4 ms; release 2, timer 1), 2 moved off their core, 1 vCPUs off it \
             now; timers taken late by: 5: p50 41 p99 60000 max 60000 us; over 2 ms 2, 10 ms 1, 50 ms 1; interrupts sent \
             by other threads taken late by: none"
        );
        s = Summary { stalls: 0, moved: 0, off_now: 0, unsaid: 0, woken: 1, ..s };
        assert!(summary_line(&s)
            .starts_with("stall: 10 s: 0 waits over 8 ms, 0 moved off their core, 1 woken again, 0 vCPUs"));
        s = Summary { stalls: 12, unsaid: 4, ..s };
        assert!(summary_line(&s).contains("), 4 of them without a line, 0 moved"));
    }
}
