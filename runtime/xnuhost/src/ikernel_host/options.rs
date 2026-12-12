// SPDX-License-Identifier: MIT
//! The `ikernel-*` settings, the ikernel command line made from them, and the start line that says what iOS gets.
//!
//! The owner's rule for this mode (2026-12-12): iOS gets the whole phone, as OneOS's Android GSI does. No guest RAM
//! block, no `ram=`/`ram-percent=`/`memory.max`, no lock, no prefault, no task trim, no pressure valve; every CPU,
//! no cpuset, no uclamp ceiling, no `clocks-top`; no GPU level caps. [`Resources`] is what the session applies and
//! the `ikernel: cpus=...` line the phone run is checked by.

use std::collections::BTreeSet;

/// The panel link's default port (iDroid's).
pub const DEFAULT_PANEL_PORT: u16 = 27042;
/// The S24 Ultra's panel density (1440 x 3120 on 6.8 inches).
pub const DEFAULT_PPI: u32 = 505;
/// The first program: iOS's launchd.
pub const DEFAULT_PROGRAM: &str = "/sbin/launchd";
/// The GPU host's socket (abstract namespace) when one runs.
pub const GPU_SOCKET: &str = "@oneios-ikernel-gpu";

/// A refused `ikernel-*` setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// Not a key of ours.
    Unknown,
    /// Ours, with a value it does not take.
    Bad,
}

/// The `ikernel-*` keys of xnuhost.conf (docs/booter.md "ikernel mode").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    given: BTreeSet<&'static str>,
    /// ikernel-bin=PATH: the executable ("" = `<runtime>/bin/ikernel`)
    pub bin: String,
    /// ikernel-root=DIR: the firmware root iOS's files are read from ("" = `<image>/ikernel-root`)
    pub root: String,
    /// ikernel-scratch=DIR: POSIX shared memory and the link sockets ("" = `<data>/ikernel-scratch`)
    pub scratch: String,
    /// ikernel-program=PATH: the first program, a guest path
    pub program: String,
    /// ikernel-gpu-host=PATH|off|auto: the GPU host (auto = `<runtime>/bin/ikernel-gpuhost` when it is there)
    pub gpu_host: String,
    /// ikernel-panel-port=N: the panel link's TCP port on 127.0.0.1 (the audio link is N + 1)
    pub panel_port: u16,
    /// ikernel-ppi=N: the panel density iOS is told
    pub ppi: u32,
    /// ikernel-realtime=0|1 (1): the realtime band for the threads iOS marks realtime (realtime.rs)
    pub realtime: bool,
    /// ikernel-log=MASK: ikernel's own --log mask ("" none: it logs only its links and its faults)
    pub log: String,
}

const KEYS: &[&str] = &[
    "ikernel-bin",
    "ikernel-root",
    "ikernel-scratch",
    "ikernel-program",
    "ikernel-gpu-host",
    "ikernel-panel-port",
    "ikernel-ppi",
    "ikernel-realtime",
    "ikernel-log",
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            given: BTreeSet::new(),
            bin: String::new(),
            root: String::new(),
            scratch: String::new(),
            program: DEFAULT_PROGRAM.to_owned(),
            gpu_host: "auto".to_owned(),
            panel_port: DEFAULT_PANEL_PORT,
            ppi: DEFAULT_PPI,
            realtime: true,
            log: String::new(),
        }
    }
}

fn path(value: &str) -> Result<String, KeyError> {
    if value.len() >= 512 || value.contains('\n') {
        Err(KeyError::Bad)
    } else {
        Ok(value.to_owned())
    }
}

impl Settings {
    /// One `ikernel-*` KEY=VALUE.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), KeyError> {
        let Some(&known) = KEYS.iter().find(|k| **k == key) else { return Err(KeyError::Unknown) };
        match key {
            "ikernel-bin" => self.bin = path(value)?,
            "ikernel-root" => self.root = path(value)?,
            "ikernel-scratch" => self.scratch = path(value)?,
            "ikernel-program" => {
                if !value.starts_with('/') {
                    return Err(KeyError::Bad);
                }
                self.program = path(value)?;
            }
            "ikernel-gpu-host" => self.gpu_host = path(value)?,
            "ikernel-panel-port" => {
                // the audio link takes the next port
                self.panel_port = value.parse().ok().filter(|p| (1024..65535).contains(p)).ok_or(KeyError::Bad)?;
            }
            "ikernel-ppi" => self.ppi = value.parse().ok().filter(|p| (120..=1000).contains(p)).ok_or(KeyError::Bad)?,
            "ikernel-realtime" => {
                self.realtime = match value {
                    "1" | "yes" | "true" => true,
                    "0" | "no" | "false" => false,
                    _ => return Err(KeyError::Bad),
                }
            }
            "ikernel-log" => {
                if !value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b',') || value.len() > 128 {
                    return Err(KeyError::Bad);
                }
                self.log = value.to_owned();
            }
            _ => return Err(KeyError::Unknown),
        }
        self.given.insert(known);
        Ok(())
    }

    /// Takes each key `lower` gave that this one did not (the image set and the session config under the command
    /// line).
    pub fn merge_under(&mut self, lower: &Settings) {
        for &key in &lower.given {
            if self.given.contains(key) {
                continue;
            }
            match key {
                "ikernel-bin" => self.bin.clone_from(&lower.bin),
                "ikernel-root" => self.root.clone_from(&lower.root),
                "ikernel-scratch" => self.scratch.clone_from(&lower.scratch),
                "ikernel-program" => self.program.clone_from(&lower.program),
                "ikernel-gpu-host" => self.gpu_host.clone_from(&lower.gpu_host),
                "ikernel-panel-port" => self.panel_port = lower.panel_port,
                "ikernel-ppi" => self.ppi = lower.ppi,
                "ikernel-realtime" => self.realtime = lower.realtime,
                "ikernel-log" => self.log.clone_from(&lower.log),
                _ => continue,
            }
            self.given.insert(key);
        }
    }

    /// Fills the paths left empty from the runtime, image and data folders. `exists` says whether a file is there
    /// (the GPU host's auto).
    pub fn resolve(&mut self, runtime: &str, image: &str, data: &str, exists: &dyn Fn(&str) -> bool) {
        if self.bin.is_empty() {
            self.bin = format!("{runtime}/bin/ikernel");
        }
        if self.root.is_empty() {
            self.root = format!("{image}/ikernel-root");
        }
        if self.scratch.is_empty() {
            self.scratch = if data.is_empty() {
                "/data/local/tmp/oneios-ikernel".to_owned()
            } else {
                format!("{data}/ikernel-scratch")
            };
        }
        if self.gpu_host == "auto" {
            let p = format!("{runtime}/bin/ikernel-gpuhost");
            self.gpu_host = if exists(&p) { p } else { "off".to_owned() };
        }
    }

    pub fn gpu_host(&self) -> Option<&str> {
        (self.gpu_host != "off" && !self.gpu_host.is_empty() && self.gpu_host != "auto")
            .then_some(self.gpu_host.as_str())
    }

    pub fn battery_socket(&self) -> String {
        format!("{}/battery.sock", self.scratch)
    }

    pub fn torch_socket(&self) -> String {
        format!("{}/torch.sock", self.scratch)
    }

    /// Where ikernel serves the volume link: `volume.sock` beside the root.
    pub fn volume_socket(&self) -> String {
        let parent = std::path::Path::new(&self.root).parent().map_or_else(|| ".".into(), |p| p.display().to_string());
        format!("{parent}/volume.sock")
    }
}

/// The panel as xnuhost drives it: what ikernel tells iOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panel {
    pub width: u32,
    pub height: u32,
    pub hz: u32,
}

/// ikernel's command line (the C reference's options, which the Rust port keeps): no RAM size, no CPU set, no GPU
/// level; iOS's processes take what they use.
pub fn argv(s: &Settings, panel: Panel) -> Vec<String> {
    let mut a = vec![
        s.bin.clone(),
        "--root".into(),
        s.root.clone(),
        "--scratch".into(),
        s.scratch.clone(),
        "--panel-port".into(),
        s.panel_port.to_string(),
        "--panel".into(),
        format!("{}x{}@{}", panel.width, panel.height, s.ppi),
        "--refresh".into(),
        panel.hz.to_string(),
        "--battery-socket".into(),
        s.battery_socket(),
        "--torch-socket".into(),
        s.torch_socket(),
    ];
    if s.gpu_host().is_some() {
        a.push("--gpu".into());
        a.push(GPU_SOCKET.into());
    }
    if !s.log.is_empty() {
        a.push("--log".into());
        a.push(s.log.clone());
    }
    a.push(s.program.clone());
    a
}

/// What iOS gets in this mode, resolved from the config: the line `ikernel: cpus=8 ram=all gpu=uncapped ...` and the
/// facts the session acts on. Nothing here can cap: the fields say there is no cap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resources {
    /// Online CPUs, all of them iOS's (no cpuset, no affinity, no uclamp.max).
    pub cpus: usize,
    /// No guest RAM block: iOS's processes allocate like any Linux process.
    pub ram_block: Option<u64>,
    /// No memory.max of ours on the ikernel processes.
    pub memory_max: Option<u64>,
    /// No lock, no prefault, no task trim, no pressure valve.
    pub ram_lock: bool,
    /// No GPU level caps (gpu-down, budgets, devfreq limits) of ours.
    pub gpu_capped: bool,
    /// No `clocks-top` / CPU frequency ceilings of ours.
    pub cpu_freq_capped: bool,
    /// The OneOS return path's reserve, which the switch keeps (MiB; ram-session-reserve).
    pub return_reserve_mib: u64,
    pub realtime: bool,
}

impl Resources {
    pub fn of(s: &Settings, cpus: usize, return_reserve_bytes: u64) -> Resources {
        Resources {
            cpus,
            ram_block: None,
            memory_max: None,
            ram_lock: false,
            gpu_capped: false,
            cpu_freq_capped: false,
            return_reserve_mib: return_reserve_bytes >> 20,
            realtime: s.realtime,
        }
    }

    pub fn line(&self) -> String {
        format!(
            "ikernel: cpus={} ram=all gpu=uncapped cpufreq=uncapped memory.max=none lock=off return-reserve={}MiB realtime={}",
            self.cpus,
            self.return_reserve_mib,
            if self.realtime { "on" } else { "off" }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_values_and_merge() {
        let mut s = Settings::default();
        assert_eq!(s.set("ikernel-nope", "1"), Err(KeyError::Unknown));
        assert_eq!(s.set("ikernel-panel-port", "80"), Err(KeyError::Bad));
        assert_eq!(s.set("ikernel-panel-port", "65535"), Err(KeyError::Bad));
        assert_eq!(s.set("ikernel-program", "sbin/launchd"), Err(KeyError::Bad));
        assert_eq!(s.set("ikernel-realtime", "maybe"), Err(KeyError::Bad));
        assert_eq!(s.set("ikernel-log", "trap;rm"), Err(KeyError::Bad));
        assert_eq!(s, Settings::default(), "a refused value changes nothing");
        s.set("ikernel-panel-port", "28000").unwrap();
        s.set("ikernel-realtime", "0").unwrap();
        let mut lower = Settings::default();
        lower.set("ikernel-panel-port", "29000").unwrap();
        lower.set("ikernel-root", "/x/root").unwrap();
        s.merge_under(&lower);
        assert_eq!(s.panel_port, 28000, "the higher layer wins");
        assert_eq!(s.root, "/x/root", "the lower layer fills what the higher did not give");
        assert!(!s.realtime);
    }

    #[test]
    fn resolve_and_command_line() {
        let mut s = Settings::default();
        s.resolve("/rt", "/img", "/data", &|p| p == "/rt/bin/ikernel-gpuhost");
        assert_eq!(s.bin, "/rt/bin/ikernel");
        assert_eq!(s.root, "/img/ikernel-root");
        assert_eq!(s.scratch, "/data/ikernel-scratch");
        assert_eq!(s.gpu_host(), Some("/rt/bin/ikernel-gpuhost"));
        assert_eq!(s.volume_socket(), "/img/volume.sock");
        let a = argv(&s, Panel { width: 1440, height: 3120, hz: 120 });
        let line = a.join(" ");
        assert_eq!(
            line,
            "/rt/bin/ikernel --root /img/ikernel-root --scratch /data/ikernel-scratch --panel-port 27042 \
             --panel 1440x3120@505 --refresh 120 --battery-socket /data/ikernel-scratch/battery.sock \
             --torch-socket /data/ikernel-scratch/torch.sock --gpu @oneios-ikernel-gpu /sbin/launchd"
        );
        for cap in ["--ram", "--cpus", "--memory", "--gpu-level", "mlock", "taskset"] {
            assert!(!line.contains(cap), "no cap of ours on the command line: {cap}");
        }
        let mut off = Settings::default();
        off.resolve("/rt", "/img", "", &|_| false);
        assert_eq!(off.gpu_host(), None);
        assert!(!argv(&off, Panel { width: 1, height: 1, hz: 60 }).iter().any(|a| a == "--gpu"));
    }

    #[test]
    fn resources_never_cap() {
        let r = Resources::of(&Settings::default(), 8, 512 << 20);
        assert_eq!(r.cpus, 8);
        assert_eq!(
            (r.ram_block, r.memory_max, r.ram_lock, r.gpu_capped, r.cpu_freq_capped),
            (None, None, false, false, false)
        );
        assert_eq!(
            r.line(),
            "ikernel: cpus=8 ram=all gpu=uncapped cpufreq=uncapped memory.max=none lock=off return-reserve=512MiB realtime=on"
        );
    }
}
