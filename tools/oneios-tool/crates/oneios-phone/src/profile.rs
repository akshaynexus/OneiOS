//! `oneios-tool phone profile [--pid PID] [--seconds N] [--hz F] [--top N] [--raw] [--from FILE]`: where one iOS task's
//! host CPU goes, during a session (S25 Ultra 120 Hz work, 2026-12-09). Each iOS task is a host process (`xnuhost-tasks`)
//! whose threads run iOS code natively and trap into xnuhost for every system call and fault; `simpleperf` (Android's
//! own profiler, in /system/bin) samples that process from the host side, so it sees both halves:
//! - the host kernel: the trap's cost (seccomp, the signal delivered to the stub and its sigreturn, the futex hand-off to
//!   the vCPU thread, mmap and munmap of the task's memory), by inclusive share of the samples;
//! - the iOS code: the sampled addresses, which `oneios-tool sym` names (the stub's own region, 0x7e00000000 and up, is
//!   counted apart).
//!
//! Without `--pid`, the busiest `xnuhost-tasks` process over one second is taken (the guest's `oneios-cpu` line says
//! which iOS process is busy; match it by thread count, printed here). The record uses frame-pointer call graphs (`-g`,
//! DWARF unwinding, takes minutes to post-process on the phone) and its data file is removed after the report. The
//! command takes the record's seconds plus a few for the reports; it waits for them, no polling.

use crate::adb::{Adb, STAGE};
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;

/// The record's data file on the phone, removed after the report.
pub const DATA: &str = "/data/local/tmp/oneios-profile.data";
/// The dso simpleperf names for iOS code that a task maps through xnuhost's /proc/oneios_xhmap (zm127, 2026-12-11:
/// 89.5% of backboardd's samples, counted as "other" before); its offsets are the iOS addresses themselves.
const XHMAP_DSO: &str = "/proc/oneios_xhmap";
/// The stub region's address range (runtime/xnuhost task.rs's first candidate, abi XS_REGION_SIZE).
const STUB: (u64, u64) = (0x7e_0000_0000, 0x7e_4000_0000);

pub struct Options {
    pub pid: Option<u32>,
    pub name: Option<String>,
    pub seconds: u64,
    pub hz: u32,
    pub top: usize,
    pub raw: bool,
    pub from: Option<String>,
}

/// Two readings, one second apart, of every `xnuhost-tasks` process's /proc/PID/stat (named files only).
pub fn pick_script() -> String {
    let mut s = String::new();
    s += "pids=$(ps -A -o PID=,NAME= | awk '$2==\"[xnuhost-tasks]\" || $2==\"xnuhost-tasks\"{print $1}')\n";
    s += "[ -n \"$pids\" ] || { echo '@none'; exit 0; }\n";
    s += "f=; for p in $pids; do f=\"$f /proc/$p/stat\"; done\n";
    s += "echo @snap 1; cat $f 2>/dev/null\n";
    s += "sleep 1\n";
    s += "echo @snap 2; cat $f 2>/dev/null\n";
    s
}

/// The span of a by-name match: the guest's `oneios-cpu` line is a 10 s window.
pub const NAME_SPAN_S: u64 = 10;

/// Two readings of every task process `NAME_SPAN_S` apart, then the guest's last `oneios-cpu` lines from xnuhost's
/// log (the session's or the treble one): the task processes carry no iOS name (their comm is xnuhost-tasks), so a
/// name is matched by CPU over the same span. Named files only, as `pick_script`.
pub fn name_script() -> String {
    let mut s = pick_script().replace("sleep 1\n", &format!("sleep {NAME_SPAN_S}\n"));
    s += "echo @cpu\n";
    s += &format!(
        "for f in {STAGE}/logs/xnuhost.log {STAGE}/session/xnuhost.log; do [ -f $f ] && tail -c 400000 $f | tr -d '\\000' \
         | grep 'oneios-cpu: 10 s:' | tail -2; done\n"
    );
    s
}

/// The guest's processes of an `oneios-cpu: 10 s:` line: (name, iOS pid, % of a core), busiest first.
pub fn guest_cpu(line: &str) -> Vec<(String, u32, u32)> {
    let Some((_, rest)) = line.split_once("oneios-cpu: 10 s:") else { return Vec::new() };
    let rest = rest.split(" (all ").next().unwrap_or(rest);
    let mut v: Vec<(String, u32, u32)> = rest
        .split(',')
        .filter_map(|p| {
            let p = p.trim();
            let (name, tail) = p.rsplit_once('[')?;
            let (pid, pct) = tail.split_once(']')?;
            Some((name.to_string(), pid.parse().ok()?, pct.trim().trim_end_matches('%').parse().ok()?))
        })
        .collect();
    v.sort_by(|a, b| b.2.cmp(&a.2));
    v
}

/// The task process of iOS process `name`: the host task processes and the guest's processes of the same span, each by
/// CPU, matched by rank. Returns the pid and the table that says how close the match is.
pub fn match_name(out: &str, name: &str) -> Result<(u32, String)> {
    let mut snaps: [BTreeMap<u32, u64>; 2] = Default::default();
    let mut at = None;
    let mut cpu_lines = Vec::new();
    for line in out.lines() {
        if let Some(n) = line.strip_prefix("@snap ") {
            at = n.trim().parse::<usize>().ok().map(|n| n.saturating_sub(1).min(1));
            continue;
        }
        if line == "@cpu" {
            at = None;
            continue;
        }
        if line.contains("oneios-cpu: 10 s:") {
            cpu_lines.push(line.to_string());
            continue;
        }
        let (Some(i), Some(close)) = (at, line.rfind(')')) else { continue };
        let pid = line.split_whitespace().next().and_then(|p| p.parse::<u32>().ok());
        let rest: Vec<&str> = line[close + 1..].split_whitespace().collect();
        let field = |n: usize| rest.get(n - 3).and_then(|v| v.parse::<u64>().ok());
        if let (Some(pid), Some(u), Some(s)) = (pid, field(14), field(15)) {
            snaps[i].insert(pid, u + s);
        }
    }
    let Some(line) = cpu_lines.last() else {
        bail!("no oneios-cpu line in xnuhost's log: is a session running (and the guest's CPU lines on)?")
    };
    let guest = guest_cpu(line);
    // clock ticks (100 a second) over the span: % of a core
    let mut host: Vec<(u32, u64)> = snaps[1]
        .iter()
        .filter_map(|(pid, t)| snaps[0].get(pid).map(|b| (*pid, t.saturating_sub(*b) * 100 / (NAME_SPAN_S * 100))))
        .collect();
    host.sort_by(|a, b| b.1.cmp(&a.1));
    let Some(rank) = guest.iter().position(|(n, ..)| n == name) else {
        bail!(
            "{name} is not among the guest's busy processes of the last oneios-cpu line ({}): give --pid",
            guest.iter().map(|(n, _, p)| format!("{n} {p}%")).collect::<Vec<_>>().join(", ")
        )
    };
    let Some(&(pid, _)) = host.get(rank) else { bail!("fewer task processes than the guest's busy ones") };
    let mut table = String::from("guest (oneios-cpu, 10 s)  <->  task process (host, the same rank over 10 s)\n");
    for (i, (n, ios, pct)) in guest.iter().enumerate().take(6) {
        let h = host.get(i).map_or("-".to_string(), |(p, c)| format!("pid {p} {c}%"));
        let mark = if i == rank { "  <- profiled" } else { "" };
        table += &format!("  {n}[{ios}] {pct}%  <->  {h}{mark}\n");
    }
    Ok((pid, table))
}

/// The task process that used the most CPU between the two readings: (pid, ticks, threads).
pub fn busiest(out: &str) -> Option<(u32, u64, u64)> {
    let mut snaps: [BTreeMap<u32, (u64, u64)>; 2] = Default::default();
    let mut at = None;
    for line in out.lines() {
        if let Some(n) = line.strip_prefix("@snap ") {
            at = n.trim().parse::<usize>().ok().map(|n| n.saturating_sub(1).min(1));
            continue;
        }
        let (Some(i), Some(close)) = (at, line.rfind(')')) else { continue };
        let pid = line.split_whitespace().next().and_then(|p| p.parse::<u32>().ok());
        // after "pid (comm)": field 3 is the state; utime and stime are fields 14 and 15, threads 20
        let rest: Vec<&str> = line[close + 1..].split_whitespace().collect();
        let field = |n: usize| rest.get(n - 3).and_then(|v| v.parse::<u64>().ok());
        if let (Some(pid), Some(u), Some(s), Some(t)) = (pid, field(14), field(15), field(20)) {
            snaps[i].insert(pid, (u + s, t));
        }
    }
    snaps[1]
        .iter()
        .filter_map(|(pid, (ticks, threads))| {
            snaps[0].get(pid).map(|(before, _)| (*pid, ticks.saturating_sub(*before), *threads))
        })
        .max_by_key(|(_, ticks, _)| *ticks)
}

/// The record and its reports, each section begun by `@NAME`.
pub fn record_script(pid: u32, seconds: u64, hz: u32) -> String {
    let mut s = String::new();
    s += "command -v simpleperf >/dev/null || { echo '@error no simpleperf on this phone'; exit 0; }\n";
    s += &format!("[ -e /proc/{pid}/stat ] || {{ echo '@error no process {pid}'; exit 0; }}\n");
    s += &format!("echo \"@threads $(grep '^Threads:' /proc/{pid}/status | cut -f2)\"\n");
    s += &format!("rm -f {DATA}\n");
    s += &format!(
        "echo \"@record $(simpleperf record -p {pid} -f {hz} --call-graph fp --duration {seconds} -o {DATA} 2>&1 | grep -E 'Samples recorded|rror' | tail -1)\"\n"
    );
    s += "echo @dso\n";
    s += &format!("simpleperf report -i {DATA} --sort dso 2>/dev/null\n");
    s += "echo @symbols\n";
    s += &format!("simpleperf report -i {DATA} --children --sort symbol 2>/dev/null\n");
    s += &format!("rm -f {DATA}\n");
    s += "echo @end\n";
    s
}

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub threads: Option<u64>,
    pub record: String,
    pub error: Option<String>,
    /// (share %, dso)
    pub dso: Vec<(f64, String)>,
    /// (children %, self %, kernel symbol)
    pub kernel: Vec<(f64, f64, String)>,
    /// (self %, address) of the iOS code (dso "unknown" or /proc/oneios_xhmap): sampled PCs
    pub user: Vec<(f64, u64)>,
    /// (children %, address) of iOS code seen only in call chains: return addresses as simpleperf gives them (2 short)
    pub user_calls: Vec<(f64, u64)>,
}

fn percents(line: &str, n: usize) -> Option<(Vec<f64>, String)> {
    let mut rest = line.trim_start();
    let mut values = Vec::new();
    for _ in 0..n {
        let (head, tail) = rest.split_once('%')?;
        values.push(head.trim().parse::<f64>().ok()?);
        rest = tail.trim_start();
    }
    (!rest.is_empty()).then(|| (values, rest.trim().to_string()))
}

pub fn parse(out: &str) -> Report {
    let mut r = Report::default();
    let mut section = "";
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix('@') {
            let (name, value) = rest.split_once(' ').unwrap_or((rest, ""));
            match name {
                "threads" => r.threads = value.trim().parse().ok(),
                "record" => r.record = value.trim().to_string(),
                "error" => r.error = Some(value.trim().to_string()),
                "dso" => section = "dso",
                "symbols" => section = "symbols",
                _ => section = "",
            }
            continue;
        }
        match section {
            "dso" => {
                if let Some((v, name)) = percents(line, 1) {
                    r.dso.push((v[0], name));
                }
            }
            "symbols" => {
                let Some((v, name)) = percents(line, 2) else { continue };
                let bare = name.trim_start_matches('*');
                let address = ["unknown[+", "oneios_xhmap[+"]
                    .iter()
                    .find_map(|p| bare.strip_prefix(p))
                    .and_then(|a| a.strip_suffix(']'))
                    .and_then(|a| u64::from_str_radix(a, 16).ok());
                match address {
                    Some(a) if v[1] > 0.0 => r.user.push((v[1], a)),
                    Some(a) => r.user_calls.push((v[0], a)),
                    None if !bare.starts_with("unknown") && !bare.starts_with("oneios_xhmap[") => {
                        r.kernel.push((v[0], v[1], name))
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }
    r.user.sort_by(|a, b| b.0.total_cmp(&a.0));
    r.user_calls.sort_by(|a, b| b.0.total_cmp(&a.0));
    r
}

/// The trap path's parts, by the inclusive share of a kernel function that only that part calls.
const PARTS: [(&str, &str); 8] = [
    ("system calls (all)", "el0_svc"),
    ("  futex (the hand-off to and from the vCPU)", "do_futex"),
    ("    of which waking a thread", "futex_wake"),
    ("  seccomp's filter (each trapped call)", "__secure_computing"),
    ("  signal return (the stub's sigreturn)", "__arm64_sys_rt_sigreturn"),
    ("  mmap and munmap (the task's memory)", "vm_mmap_pgoff"),
    ("signal delivery to the stub", "do_notify_resume"),
    ("page faults", "do_mem_abort"),
];

pub fn render(pid: u32, picked: Option<(u64, u64)>, r: &Report, top: usize) -> String {
    let mut s = String::new();
    s += &format!("task process {pid}");
    if let Some(t) = r.threads {
        s += &format!(", {t} threads");
    }
    if let Some((ticks, _)) = picked {
        s += &format!(" (the busiest xnuhost-tasks process: {ticks}% of a core over 1 s)");
    }
    s += &format!("\nrecord: {}\n", if r.record.is_empty() { "?" } else { &r.record });
    let share = |dso: &str| r.dso.iter().filter(|(_, d)| d == dso).map(|(v, _)| v).sum::<f64>();
    let (kernel, user) = (share("[kernel.kallsyms]"), share("unknown") + share(XHMAP_DSO));
    let stub: f64 = r.user.iter().filter(|(_, a)| (STUB.0..STUB.1).contains(a)).map(|(v, _)| v).sum();
    s += &format!(
        "host kernel {kernel:.1}%, iOS code {user:.1}% (the trap stub {stub:.1}%), other {:.1}%\n",
        (100.0 - kernel - user).max(0.0)
    );
    s += "the trap path (inclusive share of the samples):\n";
    for (label, symbol) in PARTS {
        let v = r.kernel.iter().find(|(_, _, n)| n == symbol).map_or(0.0, |k| k.0);
        s += &format!("  {label:<48} {v:5.1}%  ({symbol})\n");
    }
    s += &format!("kernel functions by self share (top {top}):\n");
    let mut by_self: Vec<_> = r.kernel.iter().filter(|k| k.1 > 0.0).collect();
    by_self.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (_, own, name) in by_self.iter().take(top) {
        s += &format!("  {own:5.2}%  {name}\n");
    }
    s += &format!("iOS addresses by self share (top {top}; name them: oneios-tool sym --slide SLIDE ADDR...):\n");
    for (v, a) in r.user.iter().take(top) {
        let note = if (STUB.0..STUB.1).contains(a) { "  (the trap stub)" } else { "" };
        s += &format!("  {v:5.2}%  0x{a:x}{note}\n");
    }
    if !r.user_calls.is_empty() {
        s += &format!("iOS call-chain addresses by inclusive share (top {top}; each 2 short of its return address):\n");
        for (v, a) in r.user_calls.iter().take(top) {
            s += &format!("  {v:5.2}%  0x{a:x}\n");
        }
    }
    s
}

pub fn profile(adb: Option<&Adb>, o: &Options) -> Result<()> {
    let (pid, picked, out) = match (&o.from, adb) {
        (Some(file), _) => {
            let out = std::fs::read_to_string(file).with_context(|| format!("cannot read {file}"))?;
            (o.pid.unwrap_or(0), None, out)
        }
        (None, Some(adb)) => {
            adb.need_root()?;
            let (pid, picked) = match (o.pid, &o.name) {
                (Some(pid), _) => (pid, None),
                (None, Some(name)) => {
                    eprintln!("profile: matching {name} to its task process over {NAME_SPAN_S} s");
                    let r = adb.root_ok(&name_script(), "reading the task processes and the guest's CPU line")?;
                    if r.contains("@none") {
                        bail!("no xnuhost-tasks process: is a session running? (oneios-tool phone status)");
                    }
                    let (pid, table) = match_name(&r, name)?;
                    eprint!("{table}");
                    (pid, None)
                }
                (None, None) => {
                    let r = adb.root_ok(&pick_script(), "reading the task processes")?;
                    if r.contains("@none") {
                        bail!("no xnuhost-tasks process: is a session running? (oneios-tool phone status)");
                    }
                    let Some((pid, ticks, threads)) = busiest(&r) else { bail!("no task process could be read") };
                    (pid, Some((ticks, threads)))
                }
            };
            eprintln!("profile: sampling task process {pid} for {} s at {} Hz", o.seconds, o.hz);
            let r = adb.root(&record_script(pid, o.seconds, o.hz))?;
            if !r.out.contains("@end") && !r.out.contains("@error") {
                bail!("the profile failed on the phone (status {}): {}", r.status, r.err.trim());
            }
            (pid, picked, r.out)
        }
        (None, None) => bail!("no phone"),
    };
    if o.raw {
        print!("{out}");
        return Ok(());
    }
    let r = parse(&out);
    if let Some(e) = &r.error {
        bail!("{e}");
    }
    print!("{}", render(pid, picked, &r, o.top));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busiest_takes_the_largest_cpu_delta() {
        let out = "@snap 1\n10 (xnuhost-tasks) S 1 1 0 0 -1 0 0 0 0 0 100 50 0 0 20 0 7 0\n11 (xnuhost-tasks) S 1 1 0 0 -1 0 0 0 0 0 10 5 0 0 20 0 25 0\n@snap 2\n10 (xnuhost-tasks) S 1 1 0 0 -1 0 0 0 0 0 110 55 0 0 20 0 7 0\n11 (xnuhost-tasks) S 1 1 0 0 -1 0 0 0 0 0 70 25 0 0 20 0 25 0\n";
        assert_eq!(busiest(out), Some((11, 80, 25)));
        assert_eq!(busiest("@none\n"), None);
    }

    #[test]
    fn parses_and_renders_a_report() {
        let out = "@threads 25\n@record simpleperf I cmd_record.cpp:965] Samples recorded: 4,186. Samples lost: 0.\n@dso\nCmdline: x\nOverhead  Shared Object\n53.82%    unknown\n45.78%    [kernel.kallsyms]\n@symbols\nChildren  Self  Symbol\n45.66%    0.00%   el0t_64_sync\n39.25%    0.00%   el0_svc\n18.83%    18.80%  _raw_spin_unlock_irqrestore\n18.12%    0.02%   do_futex\n17.24%    0.23%   futex_wake\n0.98%     0.98%   unknown[+7e0000240c]\n0.67%     0.67%   unknown[+19ef5e058]\n@end\n";
        let r = parse(out);
        assert_eq!(r.threads, Some(25));
        assert_eq!(r.dso.len(), 2);
        assert_eq!(r.user, vec![(0.98, 0x7e0000240c), (0.67, 0x19ef5e058)]);
        assert_eq!(r.kernel.len(), 5);
        let text = render(21056, None, &r, 5);
        assert!(text.contains("host kernel 45.8%, iOS code 53.8% (the trap stub 1.0%)"), "{text}");
        assert!(text.contains("of which waking a thread"));
        assert!(text.contains(" 18.80%  _raw_spin_unlock_irqrestore"));
        assert!(text.contains("0x7e0000240c  (the trap stub)"));
    }

    #[test]
    fn ios_code_through_the_xhmap_is_ios_code() {
        // zm127's backboardd record (2026-12-11): the task's code is mapped through /proc/oneios_xhmap
        let out = "@threads 26\n@dso\nOverhead  Shared Object\n89.02%    /proc/oneios_xhmap\n10.18%    [kernel.kallsyms]\n0.28%     unknown\n@symbols\nChildren  Self  Symbol\n88.75%    0.00%  oneios_xhmap[+19a48301a]\n9.90%     0.00%  el0t_64_sync\n4.44%     4.44%  _raw_spin_unlock_irqrestore\n1.64%     1.64%  oneios_xhmap[+19a48d4e4]\n0.03%     0.03%  unknown[+7e000032f4]\n@end\n";
        let r = parse(out);
        assert_eq!(r.user, vec![(1.64, 0x19a48d4e4), (0.03, 0x7e000032f4)]);
        assert_eq!(r.user_calls, vec![(88.75, 0x19a48301a)]);
        assert_eq!(r.kernel.len(), 2);
        let text = render(16804, None, &r, 5);
        assert!(text.contains("host kernel 10.2%, iOS code 89.3%"), "{text}");
        assert!(text.contains(" 88.75%  0x19a48301a"), "{text}");
    }

    #[test]
    fn the_pick_matches_ps_name_of_a_task_process() {
        // ps -A -o NAME= shows a task process as [xnuhost-tasks] (S25 Ultra, 2026-12-09); its comm is xnuhost
        assert!(pick_script().contains("$2==\"[xnuhost-tasks]\""));
    }

    #[test]
    fn a_name_is_matched_to_the_task_process_of_the_same_rank() {
        // zm127's line (the guest) and three task processes over 10 s (stat fields: utime 14, stime 15)
        let stat =
            |pid: u32, ticks: u64| format!("{pid} (xnuhost-tasks) S 1 1 0 0 -1 0 0 0 0 0 {ticks} 0 0 0 20 0 26 0");
        let out = format!(
            "@snap 1\n{}\n{}\n{}\n@snap 2\n{}\n{}\n{}\n@cpu\n[ 23420.495] guest     oneios-cpu: 10 s: backboardd[62] 75%, cameracaptured[60] 37%, cloudd[193] 33%, searchd[432] 14% (all 207%)\n",
            stat(16804, 1000),
            stat(16809, 500),
            stat(28348, 100),
            stat(16804, 1780),
            stat(16809, 880),
            stat(28348, 410)
        );
        let (pid, table) = match_name(&out, "backboardd").unwrap();
        assert_eq!(pid, 16804);
        assert!(table.contains("backboardd[62] 75%  <->  pid 16804 78%  <- profiled"), "{table}");
        assert_eq!(match_name(&out, "cameracaptured").unwrap().0, 16809);
        assert!(match_name(&out, "SpringBoard").is_err());
        assert!(match_name("@snap 1\n@snap 2\n@cpu\n", "backboardd").is_err());
        assert!(name_script().contains("sleep 10\n") && name_script().contains("oneios-cpu: 10 s:"));
    }

    #[test]
    fn the_record_uses_frame_pointers_and_removes_its_data() {
        let s = record_script(42, 6, 2000);
        assert!(s.contains("--call-graph fp") && !s.contains(" -g "));
        assert!(s.contains("-p 42 -f 2000") && s.contains("--duration 6"));
        assert_eq!(s.matches(&format!("rm -f {DATA}")).count(), 2);
    }
}
