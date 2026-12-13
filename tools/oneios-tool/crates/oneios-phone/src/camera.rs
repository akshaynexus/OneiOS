//! `oneios-tool phone camera`: what One UI's own camera stack says, read through cameraserver beside One UI (2026-12-11,
//! a lasting tool for the lens switch's lag: zm111-zm119's telephotos came 194-290 ms after a zoom, the ultra-wide about
//! 600 ms, and the S25 Ultra's HAL offers no CONTROL_SETTINGS_OVERRIDE ZOOM).
//!
//! - `tags`: the camera provider's vendor tags with their names, from `dumpsys media.camera` (the HAL's getVendorTags
//!   gave our helper the sections and ids without names in zm119), those of the lens switch's words unless `--all`.
//! - `watch`: cameraserver's tag monitor (`cmd media.camera watch`) over the lens switch's tags for N seconds while
//!   the owner zooms across the lenses in Samsung's Camera app: which requests (REQ) and results (RES) carry which
//!   values, i.e. what Samsung's own app sets during a zoom. The ids it names go to `camera-vendor-set=` for an A/B.
//!
//! Run in One UI, not during a session (the session's helper talks to the provider itself, and cameraserver is
//! stopped then). Read only: the monitor is stopped and cleared at the end, nothing else is changed.

use crate::adb::Adb;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;

/// The words a vendor tag that may steer the lens switch has in its section or name (the helper's LENS_TAG_WORDS).
const LENS_WORDS: [&str; 10] =
    ["zoom", "multi", "lens", "switch", "physical", "standby", "warm", "seamless", "transition", "dualcam"];

/// The standard tags every watch follows: the zoom, the lens the logical camera streams, its crop.
const STANDARD: [&str; 4] = [
    "android.control.zoomRatio",
    "android.logicalMultiCamera.activePhysicalId",
    "android.scaler.cropRegion",
    "android.control.settingsOverride",
];

/// The most tags one watch follows (cameraserver keeps a bounded ring of events: fewer tags, more frames kept).
const MAX_TAGS: usize = 64;

/// One vendor tag as cameraserver's dump names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VendorTag {
    pub id: u32,
    pub name: String,
    pub ty: String,
    pub section: String,
}

impl VendorTag {
    /// `section.name`, as the tag monitor takes it.
    pub fn full(&self) -> String {
        format!("{}.{}", self.section, self.name)
    }

    fn lens(&self) -> bool {
        let t = self.full().to_ascii_lowercase();
        LENS_WORDS.iter().any(|w| t.contains(w))
    }
}

/// The vendor tags of `dumpsys media.camera`: its lines `0x810f0000 (transitionMode) with type 1 (int32) defined in
/// section com.qti.chi.transitionMode` (VendorTagDescriptor::dumpDescriptor), each id once, in id order.
pub fn parse_vendor_tags(dump: &str) -> Vec<VendorTag> {
    let mut out: BTreeMap<u32, VendorTag> = BTreeMap::new();
    for line in dump.lines().map(str::trim) {
        let Some(rest) = line.strip_prefix("0x") else { continue };
        let Some((hex, rest)) = rest.split_once(" (") else { continue };
        let Ok(id) = u32::from_str_radix(hex, 16) else { continue };
        let Some((name, rest)) = rest.split_once(") with type ") else { continue };
        let Some((ty, section)) = rest.split_once(" defined in section ") else { continue };
        let ty = ty.split_once('(').map_or(ty, |(_, t)| t.trim_end_matches(')')).trim().to_owned();
        out.entry(id).or_insert(VendorTag { id, name: name.to_owned(), ty, section: section.trim().to_owned() });
    }
    out.into_values().collect()
}

fn dump(adb: &Adb) -> Result<String> {
    adb.need_root()?;
    let out = adb.root_ok("dumpsys media.camera 2>&1\n", "dumpsys media.camera")?;
    if !out.contains("Camera module") && !out.contains("Vendor tags") && !out.contains("vendor tag") {
        bail!(
            "cameraserver did not answer (a session running? `phone camera` reads One UI's cameraserver): {}",
            out.trim()
        );
    }
    Ok(out)
}

fn save(path: &Option<String>, text: &str) -> Result<()> {
    if let Some(p) = path {
        std::fs::write(p, text).with_context(|| format!("cannot write {p}"))?;
        println!("saved: {p}");
    }
    Ok(())
}

/// `phone camera tags`: the vendor tags with names, those of the lens switch's words unless `all`, or those with `grep`.
pub fn tags(adb: &Adb, all: bool, grep: Option<&str>, save_to: &Option<String>) -> Result<()> {
    let out = dump(adb)?;
    save(save_to, &out)?;
    let tags = parse_vendor_tags(&out);
    if tags.is_empty() {
        bail!("the dump names no vendor tags (`dumpsys media.camera` has no `0x... (name) with type` lines)");
    }
    let grep = grep.map(str::to_ascii_lowercase);
    let picked: Vec<&VendorTag> = tags
        .iter()
        .filter(|t| match &grep {
            Some(g) => t.full().to_ascii_lowercase().contains(g.as_str()),
            None => all || t.lens(),
        })
        .collect();
    println!("{} vendor tags; {} listed", tags.len(), picked.len());
    for t in picked {
        println!("{:#010x} {:<8} {}", t.id, t.ty, t.full());
    }
    Ok(())
}

/// The vendor tags of Samsung's lens switch a default watch follows first, where the provider has them (zm122: the
/// default list of the lens switch's words, in id order, ended at 64 before `samsung.android.scaler.zoomRatio` and
/// `runningPhysicalId`).
const PREFERRED: [&str; 16] = [
    "samsung.android.scaler.zoomRatio",
    "samsung.android.control.zoomJumpTargetRatio",
    "samsung.android.control.transientAction",
    "samsung.android.control.runningPhysicalId",
    "samsung.android.control.runningSubPhysicalId",
    "samsung.android.control.lensDistortionCorrectionMode",
    "samsung.android.control.shootingMode",
    "samsung.android.control.cameraClient",
    "samsung.android.control.zoomLockState",
    "samsung.android.scaler.cropRegion",
    "samsung.android.scaler.digitalZoomRatio",
    "samsung.android.scaler.originalControlZoomRatio",
    "com.qti.chi.transitionMode.TransitionMode",
    "com.qti.chi.multicamerainfo.MultiCameraIds",
    "org.quic.camera.inSensorZoom.InSensorZoomState",
    "org.quic.camera.inSensorZoom.SensorSwitched",
];

/// The tags a watch follows: `given` (comma separated `section.name`), else the standard ones, Samsung's lens switch's
/// ([`PREFERRED`], those the provider has) and the other vendor tags of the lens switch's words, [`MAX_TAGS`] at most.
pub fn watch_tags(given: Option<&str>, vendor: &[VendorTag]) -> Vec<String> {
    let mut out: Vec<String> = match given {
        Some(g) => g.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect(),
        None => STANDARD
            .iter()
            .map(|s| s.to_string())
            .chain(PREFERRED.iter().filter(|p| vendor.iter().any(|t| t.full() == **p)).map(|s| s.to_string()))
            .chain(vendor.iter().filter(|t| t.lens()).map(VendorTag::full))
            .collect(),
    };
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|t| seen.insert(t.clone()));
    out.truncate(MAX_TAGS);
    out
}

/// What the watch saw of one tag: events from requests and results, and the values in the order first seen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub requests: usize,
    pub results: usize,
    pub values: Vec<String>,
}

/// The most values kept a tag (a zoom ratio changes every frame of a pinch).
const MAX_VALUES: usize = 8;

/// Reads `cmd media.camera watch dump`: each event line names one tag followed by `: ` and its value; `REQ` or `RES`
/// in the line says whether a request or a result carried it (TagMonitor's lines).
pub fn parse_watch(dump: &str, tags: &[String]) -> BTreeMap<String, Seen> {
    let mut out: BTreeMap<String, Seen> = BTreeMap::new();
    for line in dump.lines() {
        // the longest name that is in the line: a.b.c before a.b
        let Some(tag) = tags.iter().filter(|t| line.contains(&format!("{t}:"))).max_by_key(|t| t.len()) else {
            continue;
        };
        let at = line.find(&format!("{tag}:")).unwrap_or(0) + tag.len() + 1;
        let value = line[at..].trim().to_owned();
        let seen = out.entry(tag.clone()).or_default();
        if line.contains("REQ") {
            seen.requests += 1;
        } else {
            seen.results += 1;
        }
        if !seen.values.contains(&value) && seen.values.len() < MAX_VALUES {
            seen.values.push(value);
        }
    }
    out
}

/// The phone's script of a watch: start, the window, the dump, stop and clear (whatever happened).
fn watch_script(tags: &[String], seconds: u64) -> String {
    let list = tags.join(",");
    format!(
        "cmd media.camera watch start -m {list} 2>&1 || exit 3\n\
         sleep {seconds}\n\
         cmd media.camera watch dump 2>&1\n\
         cmd media.camera watch stop >/dev/null 2>&1\n\
         cmd media.camera watch clear >/dev/null 2>&1\n\
         exit 0\n"
    )
}

/// `phone camera watch`: the tag monitor over `seconds` while the owner zooms across the lenses in Samsung's Camera app.
pub fn watch(adb: &Adb, tags: Option<&str>, seconds: u64, save_to: &Option<String>) -> Result<()> {
    let vendor = if tags.is_none() { parse_vendor_tags(&dump(adb)?) } else { Vec::new() };
    let list = watch_tags(tags, &vendor);
    if list.iter().any(|t| !t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))) {
        bail!("a tag name has a character other than letters, digits, '.', '_' or '-': {}", list.join(","));
    }
    println!(
        "watching {} tags for {seconds} s: open Samsung's Camera app now and zoom across the lenses (0.6x, 1x, 3x, 5x and \
         back), with the lens buttons and with a pinch",
        list.len()
    );
    let out = adb.root_ok(&watch_script(&list, seconds), "cmd media.camera watch")?;
    save(save_to, &out)?;
    let seen = parse_watch(&out, &list);
    if seen.is_empty() {
        println!("no event of these tags (was the Camera app open and zoomed in the window?); the dump's last lines:");
        for l in out.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev() {
            println!("  {l}");
        }
        return Ok(());
    }
    let by_name: BTreeMap<String, u32> = vendor.iter().map(|t| (t.full(), t.id)).collect();
    for (tag, s) in &seen {
        let id = by_name.get(tag).map_or(String::new(), |id| format!(" {id:#010x}"));
        println!("{tag}{id}: {} in requests, {} in results; values {}", s.requests, s.results, s.values.join(" | "));
    }
    println!("a vendor tag the app sends in its requests goes to camera-vendor-set=0xID:i|b|l|f:VALUE for an A/B");
    Ok(())
}

/// The log lines of the HAL's multi-camera policy `phone camera sat` reads (2026-12-11, zm122): the session values it
/// got (`[HAL][SESSION]`), its SAT set-up (`InitSATConfig() ... isSamsungCamera(1) cameraAllowedCnt(4)
/// cameraClient(0)`), each change of the lenses it streams (`[SAT_DBG] [frame] [zoom] A: [uw:w:t3:t5], M : master`),
/// Samsung's Camera app's lens taps and jump targets, and (2026-12-12, the cut's shift in zm141) the HAL's own
/// alignment of the lenses: `ARC_SAT` and `ARC_CTL` (its spatial alignment and transition control), `MCXCore` (the
/// multi-camera core) and `WarperGPU` (the warp it puts on the picture).
pub const SAT_PATTERNS: [&str; 9] = [
    "SAT_DBG",
    "InitSATConfig",
    "[HAL][SESSION]",
    "zoomJumpTargetRatio), value",
    "onZoomSelect",
    "ARC_SAT",
    "ARC_CTL",
    "MCXCore",
    "WarperGPU",
];

/// The lines of `log` that [`SAT_PATTERNS`] name, each with the pattern's index.
pub fn sat_lines(log: &str) -> Vec<(usize, &str)> {
    log.lines().filter_map(|l| SAT_PATTERNS.iter().position(|p| l.contains(p)).map(|i| (i, l.trim_end()))).collect()
}

/// What `phone camera sat` prints of [`sat_lines`]: the last 60 lines of every pattern but `MCXCore`, then each of
/// `MCXCore`'s distinct messages once with its count and its last time (2026-12-12, zm142: its 11050 lines, one
/// every 33 ms, were all of the last 60, and the 16 `ARC_SAT` and 10 `ARC_CTL` lines were counted but not shown).
pub fn sat_shown(lines: &[(usize, &str)]) -> Vec<String> {
    let mcx = SAT_PATTERNS.iter().position(|p| *p == "MCXCore").unwrap_or(usize::MAX);
    let rest: Vec<&str> = lines.iter().filter(|(k, _)| *k != mcx).map(|(_, l)| *l).collect();
    let mut out: Vec<String> = rest[rest.len().saturating_sub(60)..].iter().map(|l| l.to_string()).collect();
    // MCXCore's: the message from the tag on, in the order first seen
    let mut seen: Vec<(&str, usize, &str)> = Vec::new();
    for (_, l) in lines.iter().filter(|(k, _)| *k == mcx) {
        let msg = l.find("MCXCore").map_or(*l, |i| &l[i..]);
        let time = l.get(..18).unwrap_or("");
        match seen.iter_mut().find(|(m, _, _)| *m == msg) {
            Some(e) => (e.1, e.2) = (e.1 + 1, time),
            None => seen.push((msg, 1, time)),
        }
    }
    if !seen.is_empty() {
        out.push(format!("MCXCore: {} distinct messages (each once, its count and last time):", seen.len()));
        out.extend(seen.iter().take(30).map(|(m, n, t)| format!("  {n} x, last {t}: {m}")));
    }
    out
}

/// `phone camera sat`: the HAL's lens-switch lines in logcat (all buffers), after a lens switch in Samsung's Camera
/// app or in a session: which lenses stream at each zoom, and whether the HAL took the session as Samsung's camera's.
pub fn sat(adb: &Adb, save_to: &Option<String>) -> Result<()> {
    let grep = SAT_PATTERNS.iter().map(|p| p.replace('[', "\\[").replace(']', "\\]")).collect::<Vec<_>>().join("|");
    let out = adb.root_ok(&format!("logcat -b all -d 2>&1 | grep -E '{grep}'\nexit 0\n"), "logcat")?;
    save(save_to, &out)?;
    let lines = sat_lines(&out);
    let count = |i: usize| lines.iter().filter(|(k, _)| *k == i).count();
    println!(
        "{} lines: SAT lens changes {}, SAT set-ups {}, session values {}, the app's jump targets {}, lens taps {}, \
         ARC_SAT {}, ARC_CTL {}, MCXCore {}, WarperGPU {}",
        lines.len(),
        count(0),
        count(1),
        count(2),
        count(3),
        count(4),
        count(5),
        count(6),
        count(7),
        count(8)
    );
    for l in sat_shown(&lines) {
        println!("{}", l.chars().take(240).collect::<String>());
    }
    if lines.is_empty() {
        println!("none: the log has no line of the HAL's multi-camera policy (was a camera open since the log began?)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "\
== Vendor tags: ==
Dumping vendor tag descriptors for vendor with id 3854507339
  Dumping configured vendor tag descriptors: 3 entries
    0x810f0000 (transitionMode) with type 1 (int32) defined in section com.qti.chi.transitionMode
    0x80f10000 (MultiCameraIds) with type 1 (int32) defined in section com.qti.chi.multicamerainfo
    0x80010000 (aeMode) with type 0 (byte) defined in section samsung.android.control
    0x810f0000 (transitionMode) with type 1 (int32) defined in section com.qti.chi.transitionMode
";

    #[test]
    fn vendor_tags_from_the_dump() {
        let t = parse_vendor_tags(DUMP);
        assert_eq!(t.len(), 3);
        assert_eq!(
            t[2],
            VendorTag {
                id: 0x810f_0000,
                name: "transitionMode".into(),
                ty: "int32".into(),
                section: "com.qti.chi.transitionMode".into()
            }
        );
        assert_eq!(t[0].full(), "samsung.android.control.aeMode");
        let list = watch_tags(None, &t);
        assert_eq!(list.len(), STANDARD.len() + 2);
        assert!(list.contains(&"com.qti.chi.multicamerainfo.MultiCameraIds".to_string()));
        assert_eq!(watch_tags(Some("a.b, c.d,"), &t), vec!["a.b".to_string(), "c.d".to_string()]);
    }

    #[test]
    fn sat_log_lines() {
        let log = "12-11 22:56:15.521  6726  6726 I ZoomCommandReceiver: onZoomSelect : commandId=BACK_CAMERA_ZOOM_TELE\n\
12-11 22:56:15.543 27000 7 I CHI     : [SAT_DBG] [426] [1.00] A: [0:1:1:0], M : 1\n\
12-11 22:55:49.385 27000 1 I Unihal  : Print: 238: [HAL][SESSION] 009/016 [0x8129005F] cameraClient[1](INT32) : 0\n\
12-11 22:55:49.509 27000 7 I ChiX    : InitSATConfig() #InitParam# isSamsungCamera(1) cameraClient(0)\n\
12-11 22:56:15.521  6726 7 I MakerPublicSettings: set : key = CaptureRequest.Key(samsung.android.control.zoomJumpTargetRatio), value = 3.0\n\
12-11 22:56:15.610 27000 7 I CHI     : ARC_SAT shift (12, -4)\n\
12-11 22:56:15.611 27000 7 I CHI     : ARC_CTL state 2\n\
12-11 22:56:15.612 27000 7 I CHI     : MCXCore master 2\n\
12-11 22:56:15.613 27000 7 I CHI     : WarperGPU grid 33x25\n\
12-11 22:56:15.600  6726 7 I Other: nothing\n";
        let l = sat_lines(log);
        assert_eq!(l.iter().map(|(k, _)| *k).collect::<Vec<_>>(), vec![4, 0, 2, 1, 3, 5, 6, 7, 8]);
        assert!(l[1].1.ends_with("M : 1"));
        // MCXCore's every-frame lines once each, the other patterns' lines all shown (zm142)
        let mut many = log.to_string();
        for _ in 0..100 {
            many.push_str("12-12 04:51:14.529  9209  9562 E ChiX    : [ERROR][MCXCore] chimcxmflpolicy.cpp:574 Failed to get adaptiveLensMode VendorTag\n");
        }
        let l = sat_lines(&many);
        let shown = sat_shown(&l);
        assert_eq!(shown.len(), 8 + 1 + 2);
        assert!(shown.iter().any(|s| s.contains("ARC_SAT shift")) && shown.iter().any(|s| s.contains("ARC_CTL state")));
        assert_eq!(shown[8], "MCXCore: 2 distinct messages (each once, its count and last time):");
        assert!(
            shown[10].starts_with("  100 x, last 12-12 04:51:14.529: MCXCore] chimcxmflpolicy.cpp:574"),
            "{}",
            shown[10]
        );
    }

    #[test]
    fn watch_events() {
        let tags =
            vec!["android.control.zoomRatio".to_string(), "com.qti.chi.transitionMode.transitionMode".to_string()];
        let dump = "\
Client: com.sec.android.app.camera
  f100:123ns: 0: REQ: android.control.zoomRatio: [1.0 ]
  f100:123ns: 0: RES: android.control.zoomRatio: [1.0 ]
  f101:456ns: 0: REQ: android.control.zoomRatio: [3.0 ]
  f101:456ns: 0: REQ: com.qti.chi.transitionMode.transitionMode: [1 ]
";
        let s = parse_watch(dump, &tags);
        assert_eq!(
            s["android.control.zoomRatio"],
            Seen { requests: 2, results: 1, values: vec!["[1.0 ]".into(), "[3.0 ]".into()] }
        );
        assert_eq!(s["com.qti.chi.transitionMode.transitionMode"].requests, 1);
        assert!(
            watch_script(&tags, 20).starts_with("cmd media.camera watch start -m android.control.zoomRatio,com.qti")
        );
    }
}
