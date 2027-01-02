//! Apply the matching guest side of an installed runtime once, before takeover.
//! Keep signed files and launchd's DNS-SD ownership together. Only touch the
//! known V54 default root or a verified upgrade candidate.

use super::super::{
    airplay_clock_default, camera_lens_map, current_cellular_host, pin_bundle_in_icon_state,
    sync_native_cellular_for_host, CameraLenses, CellularHost, AIRPLAY_PREFS, AUTH_HELPERS, CAMERA_PREFS,
    ONEIOS_APP_BUNDLE_ID,
};
use super::{check_bundle, optional, regular, upgrade, TREE_24C69_SHA, TREE_24C69_SIZE, TREE_SHA};
use anyhow::{ensure, Context, Result};
use oneios_fwprep::camera_inventory::{merge_video_probe_record, private_video_receipt};
use oneios_fwprep::{camera, launchd};
use oneios_package::pack;
use std::fs::{self, DirBuilder, Permissions};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(in crate::ikernel) const STAMP: &str = "System/Library/Caches/idroid/oneios-guest.sha256";
// Profile generation also depends on fwprep, even when the runtime and CameraUI shim bytes are unchanged.
const S26_ZOOM_PROFILE: &str = ":s26-zoom-v17=";
const PREVIOUS_S26_ZOOM_PROFILES: [&str; 14] = [
    ":s26-zoom-v3=",
    ":s26-zoom-v4=",
    ":s26-zoom-v5=",
    ":s26-zoom-v6=",
    ":s26-zoom-v7=",
    ":s26-zoom-v8=",
    ":s26-zoom-v9=",
    ":s26-zoom-v10=",
    ":s26-zoom-v11=",
    ":s26-zoom-v12=",
    ":s26-zoom-v13=",
    ":s26-zoom-v14=",
    ":s26-zoom-v15=",
    ":s26-zoom-v16=",
];
const CAMERA_PHOTO_HIRES_STAMP: &str = ":camera-photo-hires=v2=";
const CAMERA_PHOTO_CANONICAL_PROVIDER: &[u8] = b"oneios-camera-photo-canonical-v1";
const CAMERA_PHOTO_NATIVE48_PROVIDER: &[u8] = b"oneios-camera-photo-native48-v2";
const CAMERA_PROVIDER: &str = "System/Library/MediaCapture/ISP.mediacapture";
const CAMERA_STRICT_HOST: &[u8] = b"S26U requires strict shared NV12 startup";
const CAMERA_STRICT_PROVIDER: &[u8] = b"oneios-camera-strict-nv12-start-v1";
pub(in crate::ikernel) const PREVIOUS_PRIVATE_VIDEO_STAMP: &str = ":camera-private-video=v1";
pub(in crate::ikernel) const CAMERA_PRIVATE_VIDEO_STAMP: &str = ":camera-private-video=v2";
const CAMERA_STANDBY_PROFILE_KEY: &[u8] = b"iDroidStandbyVideoModes";
const CAMERA_VIDEO_PROBE_STAMP: &str = ":camera-uhd-probe=v3";
const LEGACY_CAMERA_VIDEO_PROBE_STAMPS: [&str; 3] =
    [":camera-uhd-probe=v1", ":camera-uhd-probe=v2", ":camera-uhd-probe=v4"];
const CAMERA_HAL_VIDEO_PROBE_MARKER: &[u8] = b"oneios-camera-hal-video-probe-v2";
const CAMERA_UHD60_ROLES: [&str; 5] = ["wide", "ultrawide", "tele3", "tele5", "front"];
// Old v7 suffix only: never written by this runtime.
const CAMERA_FHD25_ALIAS_STAMP: &str = ":camera-fhd25-alias=v1";
const ZOOM_V27_MARKER: &[u8] = b"oneios-camera-ui-v27-v1";
const UHD60_VETO_MARKER: &[u8] = b"oneios-camera-uhd60-v1";
const NORMAL_MOVIE_30_60_MARKER: &[u8] = b"oneios-camera-normal-movie-rates-v1";
const STOCK_MOVIE_PICKER_MARKER: &[u8] = b"oneios-camera-stock-movie-picker-v1";
const PRIVATE24_UI_MARKER: &[u8] = b"oneios-camera-ui-private24-v1";
const MOVIE_MODES_MARKER: &[u8] = b"oneios-camera-movie-modes-v1";
const MOVIE_PICKER_MARKER: &[u8] = b"oneios-camera-pal-picker-v1";
const SYSTEM_VERSION: &str = "System/Library/CoreServices/SystemVersion.plist";
pub(in crate::ikernel) const CAMERA_PENDING: &str = ":camera-pending";
pub(super) const TREE: &str = "System/Library/Caches/idroid/DeviceTree";
const LAUNCHD: &str = "System/Library/xpc/launchd.plist";
const UICACHE: &str = "/var/jb/usr/bin/uicache";
const UICACHE_JOB: &str = "/System/Library/LaunchDaemons/com.oneios.uicache.plist";
const PWDB_JOB: &str = "/System/Library/LaunchDaemons/com.oneios.pwdb.plist";
const PWDB_SCRIPT: &str = include_str!("pwdb.sh");
const STOCK: &str = "System/Library/xpc/launchd.plist.orig";
const DISABLED: &str = "private/var/db/com.apple.xpc.launchd/disabled.plist";
const CAM: &str = "System/Library/PrivateFrameworks/CMCapture.framework/V54/AVCaptureSession.plist";
const CAM_ORIG: &str =
    "System/Library/PrivateFrameworks/CMCapture.framework/V54/AVCaptureSession.plist.idroid-original";
const REGISTRY: &str = "System/Library/Caches/idroid/registry.bin";
const SMS_RECORD_STORE: &str = oneios_fwprep::data::NATIVE_CELLULAR_MIGRATION_PREFS;
const ICON_STATES: [&str; 2] = [
    "private/var/mobile/Library/SpringBoard/IconState.plist",
    "private/var/mobile/Library/SpringBoard/DesiredIconState.plist",
];

pub(super) fn v54(stage: &Path, root: &Path) -> Result<bool> {
    let dt = root.join(TREE);
    if optional(&dt)?.is_none() {
        return Ok(false);
    }
    let size = regular(&dt)?;
    if size > 4 * 1024 * 1024 {
        return Ok(false);
    }
    let hash = oneios_common::sha256_file(&dt)?.1;
    if size == 68_474 && hash == TREE_SHA && oneios_fwprep::install::root_build(root).is_ok_and(|b| b == "24B156") {
        return Ok(true);
    }
    if size == TREE_24C69_SIZE
        && hash == TREE_24C69_SHA
        && oneios_fwprep::install::root_build(root).is_ok_and(|b| b == "24C69")
    {
        return Ok(true);
    }
    upgrade::matches_tree(stage, root, size, &hash)
}

const NATIVEMETAL_PUBLISH: &str = "System/Library/Extensions/NativeAdrenoMetal.publish";
const LEGACY_CELL_DATA: &str = "usr/libexec/ikernel-cell-data";

#[derive(Clone, Copy, PartialEq, Eq)]
enum InstalledGuest {
    Stale,
    CameraProfileStale,
    CameraPending,
    Current,
}

impl InstalledGuest {
    fn ready(self, after_this_prepare: bool) -> bool {
        self == Self::Current || (self == Self::CameraPending && after_this_prepare)
    }
}

pub(super) struct Payload {
    files: Vec<(PathBuf, String, u32)>,
    stamp: String,
    manifest_hash: String,
    camera_zoom: bool,
    camera_standby: bool,
    camera_strict: bool,
    cellular_host: CellularHost,
    pub(super) native_cellular: bool,
    jailbreak: bool,
    nativemetal: bool,
    synthesized_sums: bool,
}

fn uicache_enabled(root: &Path, jailbreak: bool) -> Result<bool> {
    let tool = root.join(format!("private{UICACHE}"));
    Ok(jailbreak
        && optional(&tool)?
            .is_some_and(|m| m.is_file() && m.mode() & 0o111 != 0 && tool.canonicalize().is_ok_and(|p| p == tool)))
}

// Setup can change the launchd job without changing the runtime manifest.
fn stamp_jailbreak(stamp: &mut String, root: &Path, config: &str) -> Result<bool> {
    let marker = root.join("private/var/jb/.oneios_jb_enabled");
    let jailbreak = super::super::session_flag(config, "ikernel-jailbreak", marker.is_file())?;
    if jailbreak {
        stamp.push_str(":pwdb");
    }
    if uicache_enabled(root, jailbreak)? {
        stamp.push_str(":uicache");
    }
    Ok(jailbreak)
}

fn configure_bootstrap_jobs(cache: &Path, enabled: bool, uicache_enabled: bool) -> Result<()> {
    use oneios_fwprep::plistx::{b, dict, marshal_binary, s, strs, unmarshal};
    let mut doc = unmarshal(&fs::read(cache)?).map_err(|e| anyhow::anyhow!("reading launchd.plist: {e}"))?;
    let jobs = doc
        .as_dictionary_mut()
        .and_then(|d| d.get_mut("LaunchDaemons"))
        .and_then(|v| v.as_dictionary_mut())
        .context("missing LaunchDaemons")?;
    let uicache = dict([
        ("Label", s("com.oneios.uicache")),
        ("ProgramArguments", strs(&[UICACHE, "-a"])),
        ("UserName", s("mobile")),
        ("RunAtLoad", b(true)),
        ("ProcessType", s("Background")),
        ("StandardErrorPath", s("/private/var/tmp/oneios-uicache.log")),
        ("StandardOutPath", s("/private/var/tmp/oneios-uicache.log")),
    ]);
    let pwdb = dict([
        ("Label", s("com.oneios.pwdb")),
        ("ProgramArguments", strs(&["/var/jb/bin/sh", "-c", PWDB_SCRIPT])),
        ("UserName", s("root")),
        ("RunAtLoad", b(true)),
    ]);
    for (path, label, job) in [(UICACHE_JOB, "com.oneios.uicache", uicache), (PWDB_JOB, "com.oneios.pwdb", pwdb)] {
        let owned = jobs
            .get(path)
            .is_some_and(|v| v.as_dictionary().and_then(|d| d.get("Label")).and_then(|v| v.as_string()) == Some(label));
        if enabled && (path != UICACHE_JOB || uicache_enabled) {
            ensure!(!jobs.contains_key(path) || owned, "conflicting {label} launchd job");
            jobs.insert(path.into(), job);
        } else if owned {
            jobs.remove(path);
        }
    }
    fs::write(cache, marshal_binary(&doc).map_err(|e| anyhow::anyhow!("writing launchd.plist: {e}"))?)?;
    Ok(())
}

/// Locate the mandatory verified UniXNU/NativeMetal bundle in the staged runtime matching `os_build`
/// (rejecting missing bundles or legacy `metal2vulkan` bundles so Reims and NativeMetal are both
/// always staged and never conflated).
fn require_nativemetal_bundle(runtime: &Path, os_build: &str) -> Result<PathBuf> {
    let guest_root = runtime.join("lib/guest");
    let candidates = [
        (
            guest_root.join(os_build).join("NativeAdrenoMetal.bundle"),
            guest_root.join(os_build).join("NativeAdrenoMetal.build.json"),
        ),
        (guest_root.join("NativeAdrenoMetal.bundle"), guest_root.join("NativeAdrenoMetal.build.json")),
    ];
    for (bundle, record) in candidates {
        if optional(&bundle)?.is_none() || optional(&record)?.is_none() {
            continue;
        }
        let target_path = bundle.join("oneios-target");
        let bin_path = bundle.join("NativeAdrenoMetal");
        let plist_path = bundle.join("Info.plist");
        if optional(&target_path)?.is_none() || optional(&bin_path)?.is_none() || optional(&plist_path)?.is_none() {
            continue;
        }
        regular(&record)?;
        regular(&target_path)?;
        regular(&bin_path)?;
        regular(&plist_path)?;
        let target = fs::read_to_string(&target_path)?;
        let target_build = target.trim().split_once(' ').map(|(_, b)| b).unwrap_or("");
        if target_build != os_build {
            continue;
        }
        let rec_bytes = fs::read(&record)?;
        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&rec_bytes) else {
            continue;
        };
        let sources = json.get("sources").and_then(|s| s.as_object());
        let is_unixnu =
            sources.is_some_and(|m| m.contains_key("UniXNU-NativeMetal") && !m.contains_key("metal2vulkan"));
        if is_unixnu {
            return Ok(bundle);
        }
    }
    anyhow::bail!(
        "UniXNU/NativeMetal bundle for {os_build} is missing or invalid in runtime. Update the OneiOS runtime"
    )
}

/// Compute the `runtime.sha256` manifest text (`<sha256>  <rel>\n`, sorted) for every regular
/// file inside `runtime_dir`. Refuses symlinks at `runtime_dir` or anywhere within it.
pub fn compute_runtime_sha256(runtime_dir: &Path) -> Result<String> {
    let meta = runtime_dir.symlink_metadata().with_context(|| runtime_dir.display().to_string())?;
    ensure!(meta.is_dir(), "expected a runtime directory at {}", runtime_dir.display());
    let canonical = runtime_dir.canonicalize().with_context(|| runtime_dir.display().to_string())?;
    fn walk(top: &Path, rel: &str, out: &mut Vec<String>) -> Result<()> {
        let here = if rel.is_empty() { top.to_path_buf() } else { top.join(rel) };
        for entry in fs::read_dir(&here).with_context(|| here.display().to_string())? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|n| anyhow::anyhow!("{}: non-UTF-8 runtime entry {n:?}", here.display()))?;
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let kind = entry.file_type()?;
            ensure!(!kind.is_symlink(), "refusing symlink in staged runtime: {path}");
            if kind.is_dir() {
                walk(top, &path, out)?;
            } else if kind.is_file() {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut rels = Vec::new();
    walk(&canonical, "", &mut rels)?;
    rels.sort();
    ensure!(!rels.is_empty(), "staged runtime directory {} is empty", runtime_dir.display());
    let mut sums = String::new();
    for rel in rels {
        let hash = oneios_common::sha256_file(canonical.join(&rel))?.1;
        sums.push_str(&format!("{hash}  {rel}\n"));
    }
    Ok(sums)
}

/// Compute and atomically write `runtime.sha256` (mode 0600) for `runtime_dir` to `sha_path`.
/// Used by `phone ikernel stage`, `phone gsi stage`, and Treble runtime staging so `prepare-v54`
/// always has a verified manifest beside `runtime/`. Returns the written manifest text.
pub fn write_runtime_sha256(runtime_dir: &Path, sha_path: &Path) -> Result<String> {
    let sums = compute_runtime_sha256(runtime_dir)?;
    let parent = sha_path.parent().context("runtime.sha256 path has no parent")?;
    ensure!(parent.symlink_metadata()?.is_dir(), "expected a directory at {}", parent.display());
    if let Some(m) = optional(sha_path)? {
        ensure!(m.is_file(), "refusing non-regular file at {}", sha_path.display());
    }
    oneios_fwprep::util::write_file_atomic(sha_path, sums.as_bytes()).map_err(|e| anyhow::anyhow!("{e}"))?;
    fs::set_permissions(sha_path, Permissions::from_mode(0o600))?;
    Ok(sums)
}

fn native_cellular_stamp(mut stamp: String, enabled: bool) -> String {
    if enabled {
        stamp.push_str(":native-cell");
    }
    stamp
}

fn verify_runtime_file(sums: &str, file: &str, path: &Path) -> Result<()> {
    let hash = oneios_common::sha256_file(path)?.1;
    let mut entries = sums.lines().filter_map(|line| {
        let mut fields = line.split_ascii_whitespace();
        let digest = fields.next()?;
        (fields.next() == Some(file) && fields.next().is_none()).then_some(digest)
    });
    ensure!(entries.next() == Some(hash.as_str()) && entries.next().is_none(), "unverified runtime file {file}");
    Ok(())
}

// A verified V54 root still has to identify itself as iOS: the Darwin build prefix
// alone does not select a userland ABI. Never treat an unknown version as the latest.
fn guest_is_ios27(root: &Path, expected_build: &str) -> Result<bool> {
    use oneios_fwprep::plistx::{str_field, unmarshal};
    let sv = root.join(SYSTEM_VERSION);
    ensure!(regular(&sv)? <= 1024 * 1024, "oversized guest SystemVersion.plist");
    let info = unmarshal(&fs::read(sv)?).map_err(|e| anyhow::anyhow!("{e}"))?;
    ensure!(str_field(&info, "ProductBuildVersion") == expected_build, "guest build changed during preparation");
    let os = str_field(&info, "ProductName");
    let version = str_field(&info, "ProductVersion");
    let mut tail = version.split('.');
    if !matches!(os.as_str(), "iPhone OS" | "iOS") || tail.next() != Some("27") {
        return Ok(false);
    }
    Ok(tail.enumerate().all(|(index, p)| {
        index < 2 && !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok()
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StagedCameraUi {
    Absent,
    Legacy,
    V27(u8),
}

fn staged_camera_ui(runtime: &Path, sums: &str) -> Result<StagedCameraUi> {
    let rel = format!("{}/{}", pack::IKERNEL_GUEST, pack::IKERNEL_CAMERA_ZOOM);
    let path = runtime.join(&rel);
    let declared = sums.lines().any(|line| line.split_ascii_whitespace().nth(1) == Some(rel.as_str()));
    if !declared {
        // An older valid kit has no member. Ignore an orphan from a previous
        // unpack rather than loading it or making unrelated camera/boot fail.
        return Ok(StagedCameraUi::Absent);
    }
    ensure!(regular(&path).context("incomplete staged Camera UI kit")? > 0, "empty staged Camera UI library");
    verify_runtime_file(sums, &rel, &path).context("staged Camera UI integrity")?;
    // The stock adapter no longer contains code/markers for the retired
    // PAL/rate vetoes. Attest its own contract + the iOS 27 zoom ABI.
    if !binary_has_marker(fs::File::open(&path)?, ZOOM_V27_MARKER)? {
        return Ok(StagedCameraUi::Legacy);
    }
    if binary_has_marker(fs::File::open(&path)?, STOCK_MOVIE_PICKER_MARKER)? {
        return Ok(StagedCameraUi::V27(6));
    }
    // Older revisions were cumulative. A partial marker chain must not
    // upgrade an old binary merely because the preparation tool is newer.
    let mut revision = 1;
    for marker in [MOVIE_PICKER_MARKER, UHD60_VETO_MARKER, MOVIE_MODES_MARKER, NORMAL_MOVIE_30_60_MARKER] {
        if !binary_has_marker(fs::File::open(&path)?, marker)? {
            break;
        }
        revision += 1;
    }
    Ok(StagedCameraUi::V27(revision))
}

// Updating an Android helper, runtime.json or a boot add-on does not change
// the installed System tree. Keep the installer itself in the key because it
// generates launchd, registry and preference updates, and camctl supplies the
// lens inventory. The full manifest still guards changes during preparation.
fn guest_stamp(
    runtime: &Path,
    files: &[(PathBuf, String, u32)],
    sums: &str,
    model: &str,
    build: &str,
) -> Result<String> {
    let mut inputs = std::collections::BTreeSet::new();
    for (source, _, _) in files {
        inputs.insert(source.strip_prefix(runtime)?.to_str().context("guest file name")?);
    }
    let mut entries = Vec::new();
    for line in sums.lines() {
        let mut fields = line.split_ascii_whitespace();
        let (Some(hash), Some(path), None) = (fields.next(), fields.next(), fields.next()) else {
            // Keep the conservative whole-manifest behavior for nonstandard manifests.
            return Ok(oneios_common::sha256_hex(sums.as_bytes()));
        };
        if inputs.contains(path) || matches!(path, "bin/oneios-tool" | "bin/camctl") {
            entries.push((path, hash));
        }
    }
    entries.sort_unstable();
    let mut key = format!("v54\n{model}\n{build}\n");
    for (path, hash) in entries {
        key.push_str(&format!("{hash}  {path}\n"));
    }
    Ok(oneios_common::sha256_hex(key.as_bytes()))
}

impl Payload {
    /// Package checks before the target firmware has been extracted. Do not use this
    /// payload's stamp for an installed root; bind selection to the verified target below.
    pub(super) fn preflight(stage: &Path, config: &str, model: &str, build: &str) -> Result<Self> {
        Self::load_for_host(stage, config, model, build, None, current_cellular_host())
    }

    pub(super) fn for_root(stage: &Path, config: &str, model: &str, build: &str, root: &Path) -> Result<Self> {
        Self::load_for_host(stage, config, model, build, Some(root), current_cellular_host())
    }

    fn load_for_host(
        stage: &Path,
        config: &str,
        model: &str,
        os_build: &str,
        root: Option<&Path>,
        cellular_host: CellularHost,
    ) -> Result<Self> {
        let runtime = stage.join("runtime");
        let bundle = check_bundle(stage)?;
        let native_cellular = sync_native_cellular_for_host(config, cellular_host)?;
        let manifest = stage.join("runtime.sha256");
        let (sums, synthesized_sums) = if optional(&manifest)?.is_some() {
            regular(&manifest)?;
            (fs::read_to_string(&manifest)?, false)
        } else {
            // Treble / GSI stages may omit the packaged manifest. Preserve upstream's
            // deterministic runtime identity, but do not qualify an optional Camera UI
            // binary from its own bytes or from an orphan in that staging directory.
            (compute_runtime_sha256(&runtime)?, true)
        };
        let s26 = model.starts_with("SM-S948");
        // Strict NV12 is a host requirement, independent of optional Camera UI,
        // standby and high-resolution capability discovery.
        let host = runtime.join("bin/xnuhost");
        let camera_strict = if s26 && optional(&host)?.is_some() {
            regular(&host)?;
            binary_has_marker(fs::File::open(&host)?, CAMERA_STRICT_HOST)?
        } else {
            false
        };
        if camera_strict {
            verify_runtime_file(&sums, "bin/xnuhost", &host).context("staged strict NV12 host integrity")?;
            let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
            let provider = runtime.join(&rel);
            regular(&provider).context("strict NV12 requires the matching guest ISP; update the runtime")?;
            ensure!(
                binary_has_marker(fs::File::open(&provider)?, CAMERA_STRICT_PROVIDER)?,
                "S26U strict NV12 requires a matching guest ISP; rebuild the complete runtime"
            );
            verify_runtime_file(&sums, &rel, &provider).context("staged strict NV12 guest ISP integrity")?;
        }
        let qualified = s26 && root.map(|r| guest_is_ios27(r, os_build)).transpose()?.unwrap_or(false);
        let staged = if !synthesized_sums && s26 && (qualified || root.is_none()) {
            staged_camera_ui(&runtime, &sums)?
        } else {
            StagedCameraUi::Absent
        };
        // Only the *old binary* is build-specific. A tagged 27.x-aware library
        // validates the guest CameraUI interface and profile before changing any UI.
        let camera_zoom = qualified
            && match staged {
                StagedCameraUi::Absent => false,
                StagedCameraUi::Legacy => os_build == "24B156",
                StagedCameraUi::V27(_) => true,
            };
        // A tool-only refresh may otherwise publish standby rows against an old
        // ISP. Verify both the staged matching provider and, on profile-only
        // refresh, its installed counterpart before enabling the new contract.
        let camera_standby = if qualified && !synthesized_sums {
            let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
            let provider = runtime.join(&rel);
            regular(&provider).context("camera provider required for V54 preparation")?;
            let compatible =
                binary_has_marker(fs::File::open(&provider)?, camera::CAMERA_STANDBY_VIDEO_MARKER.as_bytes())?;
            if compatible {
                verify_runtime_file(&sums, &rel, &provider).context("staged ISP standby capability integrity")?;
            }
            compatible
        } else {
            false
        };
        let mut files = Vec::new();
        for (rel, mode) in pack::ikernel_guest_files_in(&runtime.join(pack::IKERNEL_GUEST)) {
            if rel == pack::IKERNEL_CAMERA_ZOOM && !camera_zoom {
                continue;
            }
            let dest = pack::ikernel_guest_destination(rel);
            files.push((runtime.join(pack::IKERNEL_GUEST).join(rel), dest.to_owned(), mode));
        }
        for name in ["Info.plist", "reims-graphics", "wire-version-3"] {
            let mode = if name == "reims-graphics" { 0o755 } else { 0o644 };
            files.push((bundle.join(name), format!("System/Library/Extensions/reims-graphics.bundle/{name}"), mode));
        }
        let nm = require_nativemetal_bundle(&runtime, os_build)?;
        let nativemetal = true;
        files.push((
            nm.join("Info.plist"),
            "System/Library/Extensions/NativeAdrenoMetal.bundle/Info.plist".to_owned(),
            0o644,
        ));
        files.push((
            nm.join("NativeAdrenoMetal"),
            "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal".to_owned(),
            0o755,
        ));
        let manifest_hash = oneios_common::sha256_hex(sums.as_bytes());
        let mut stamp = guest_stamp(&runtime, &files, &sums, model, os_build)?;
        // Invalidate cam3 profiles once: cam4 adds per-route formats/controls and processed photo output.
        stamp.push_str(if std::env::var("ONEIOS_IKERNEL_MIC").as_deref() == Ok("0") { ":cam4-muted" } else { ":cam4" });
        if nativemetal {
            stamp.push_str(":nm");
        }
        if model.starts_with("SM-S948") {
            // fwprep generates the profile on device: a tool-only upgrade can retain the runtime manifest.
            stamp.push_str(S26_ZOOM_PROFILE);
            stamp.push_str(os_build);
            // Includes the tool's selection policy, not just the package digest: a
            // previous tool could certify the same manifest after removing the dylib.
            match (qualified, staged, camera_zoom) {
                (true, StagedCameraUi::V27(revision), true) => stamp.push_str(&format!(":camera-ui=v27.{revision}")),
                (true, StagedCameraUi::Legacy, true) => stamp.push_str(":camera-ui=legacy"),
                (true, _, false) => stamp.push_str(":camera-ui=unavailable"),
                _ => stamp.push_str(":camera-ui=off"),
            }
        }
        stamp = native_cellular_stamp(stamp, native_cellular);
        if !super::super::session_flag(config, "ikernel-home-grid", true)? {
            stamp.push_str(":stock-grid");
        }
        if cellular_host == CellularHost::S25Ultra {
            // Migrate old roots once and refresh when the effective setting changes.
            stamp.push_str(if native_cellular { ":s25-cell-on" } else { ":s25-cell-off" });
        }
        if let Some(probe_stamp) = camera_probe_policy(model, config, &runtime.join("bin/camctl"))?.stamp() {
            stamp.push_str(probe_stamp);
        }
        if camera_standby && private_video_requested(model, config)? {
            let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
            let provider = runtime.join(&rel);
            let camctl = runtime.join("bin/camctl");
            if private_video_markers(&provider, &camctl)? {
                verify_runtime_file(&sums, &rel, &provider).context("staged ISP PRIVATE capability integrity")?;
                verify_runtime_file(&sums, "bin/camctl", &camctl)
                    .context("staged camctl PRIVATE capability integrity")?;
                stamp.push_str(CAMERA_PRIVATE_VIDEO_STAMP);
            } else {
                eprintln!(
                    "iKernel: experimental PRIVATE camera requires a matching capable guest and camctl; normal Video unchanged"
                );
            }
        }
        if model.starts_with("SM-S948") {
            if let Some(peer_digest) = photo_hires_peer_digest(&runtime, &sums)? {
                stamp.push_str(CAMERA_PHOTO_HIRES_STAMP);
                stamp.push_str(&peer_digest);
            }
        }
        for (src, _, _) in &files {
            let size = regular(src).context("incomplete iKernel guest kit. Update the runtime")?;
            ensure!(size > 0 || src.ends_with("wire-version-3"), "empty guest file {}", src.display());
        }
        let jailbreak = stamp_jailbreak(&mut stamp, &stage.join("ikernel-root"), config)?;
        Ok(Self {
            files,
            stamp,
            manifest_hash,
            camera_zoom,
            camera_standby,
            camera_strict,
            cellular_host,
            native_cellular,
            jailbreak,
            nativemetal,
            synthesized_sums,
        })
    }

    pub(super) fn sync_cellular_overrides(&self, root: &Path) -> Result<()> {
        if matches!(
            self.cellular_host,
            CellularHost::S25Ultra | CellularHost::S26Ultra | CellularHost::S26UltraUnsupported
        ) {
            parent_dirs(root, DISABLED)?;
            launchd::sync_cellular_overrides(root, self.native_cellular)
                .map_err(|e| anyhow::anyhow!("native cellular overrides: {e}"))?;
        }
        Ok(())
    }

    fn runtime_sums(&self, stage: &Path) -> Result<String> {
        let path = stage.join("runtime.sha256");
        let sums = if optional(&path)?.is_some() {
            regular(&path)?;
            fs::read_to_string(path)?
        } else if self.synthesized_sums {
            compute_runtime_sha256(&stage.join("runtime"))?
        } else {
            regular(&path)?;
            unreachable!()
        };
        ensure!(
            self.manifest_hash == oneios_common::sha256_hex(sums.as_bytes()),
            "runtime changed during iOS preparation. Try again"
        );
        Ok(sums)
    }

    pub(super) fn native_cellular_enabled(&self) -> bool {
        self.native_cellular
    }

    fn has_companion(&self) -> bool {
        self.files.iter().any(|(_, rel, _)| Path::new(rel).starts_with(pack::IKERNEL_APP))
    }

    /// OneOS upgrades always need the bundled app, even from a guest that
    /// predates it. Check the package identities before fetching any firmware.
    pub(super) fn require_companion(&self, stage: &Path) -> Result<()> {
        ensure!(self.has_companion(), "OneiOS.app is missing. Update the OneiOS runtime before upgrading iOS");
        let sums = self.runtime_sums(stage)?;
        let guest = stage.join("runtime").join(pack::IKERNEL_GUEST);
        for (name, _) in pack::IKERNEL_APP_FILES {
            let src = guest.join(name);
            regular(&src).context("incomplete OneiOS.app. Update the OneiOS runtime")?;
            verify_runtime_file(&sums, &format!("{}/{name}", pack::IKERNEL_GUEST), &src)?;
        }
        pack::check_ikernel_guest(&guest).map_err(|e| match e {
            pack::Stop::Failed(s) | pack::Stop::Refused(s) => anyhow::anyhow!(s),
        })
    }

    // Legacy host-assisted upgrades may use an older kit only if there is
    // no installed companion that the new System volume would leave behind.
    pub(super) fn check_upgrade_kit(&self, stage: &Path, old: &Path) -> Result<()> {
        if self.has_companion() || optional(&old.join(pack::IKERNEL_APP))?.is_some() {
            self.require_companion(stage)?;
        }
        Ok(())
    }

    /// install() checked the signed bundle in the private update directory.
    /// Re-read the final System copy against that same manifest before publication.
    pub(super) fn verify_migrated_companion(&self, stage: &Path, old: &Path, root: &Path) -> Result<()> {
        self.verify_optional_dylib_copy(stage, root, pack::IKERNEL_PASSCODE)?;
        self.verify_optional_dylib_copy(stage, root, pack::IKERNEL_FACE_ID)?;
        self.verify_optional_dylib_copy(stage, root, pack::IKERNEL_FACE_UNLOCK)?;
        if !self.has_companion() {
            self.check_upgrade_kit(stage, old)?;
            return self.verify_optional_dylib_copy(stage, root, pack::IKERNEL_CAMERA_ZOOM);
        }
        let sums = self.runtime_sums(stage)?;
        let app = root.join(pack::IKERNEL_APP);
        upgrade::directory(&app)?;
        ensure!(fs::read_dir(&app)?.count() == pack::IKERNEL_APP_FILES.len(), "unexpected OneiOS.app members");
        for (name, mode) in pack::IKERNEL_APP_FILES {
            let target = root.join(pack::ikernel_guest_destination(name));
            regular(&target).context("incomplete migrated OneiOS.app")?;
            let meta = target.symlink_metadata()?;
            ensure!(meta.nlink() == 1 && meta.mode() & 0o7777 == mode, "unexpected migrated OneiOS.app metadata");
            verify_runtime_file(&sums, &format!("{}/{name}", pack::IKERNEL_GUEST), &target)
                .context("migrated OneiOS.app differs from the verified runtime")?;
        }
        self.verify_optional_dylib_copy(stage, root, pack::IKERNEL_CAMERA_ZOOM)
    }

    fn verify_optional_dylib_copy(&self, stage: &Path, root: &Path, path: &str) -> Result<()> {
        let target = root.join(path);
        let payload = self.files.iter().find(|(_, rel, _)| rel == path);
        let installed = optional(&target)?;
        ensure!(installed.is_some() == payload.is_some(), "migrated {path} presence differs from the payload");
        let (Some(installed), Some((source, _, mode))) = (installed, payload) else { return Ok(()) };
        ensure!(
            installed.is_file()
                && installed.len() == regular(source)?
                && installed.permissions().mode() & 0o777 == *mode,
            "migrated {path} metadata differs from the verified runtime"
        );
        let sums = self.runtime_sums(stage)?;
        let relative = source.strip_prefix(stage.join("runtime"))?.to_str().context("guest file name")?;
        verify_runtime_file(&sums, relative, &target)?;
        Ok(())
    }

    fn absent_auth_helpers(&self) -> impl Iterator<Item = &'static str> + '_ {
        AUTH_HELPERS.into_iter().filter(|path| !self.files.iter().any(|(_, rel, _)| rel == path))
    }

    pub(super) fn current(&self, root: &Path) -> Result<bool> {
        // The switch re-execs with this flag after one prepare. A transient HAL failure must
        // neither block that takeover nor certify an old camera profile for the next switch.
        Ok(self.installed_guest(root)?.ready(std::env::var("ONEIOS_NATIVE_PREPARED").as_deref() == Ok("1")))
    }

    fn installed_guest(&self, root: &Path) -> Result<InstalledGuest> {
        if self.stamp.contains(S26_ZOOM_PROFILE) && root.join(CAM).try_exists()? {
            // This transaction installs only V54. An identity-selected profile
            // on another board must not bypass its strict camera checks.
            // A missing V54 file may still be recovered from its saved original.
            let active = camera::camera_profile_path(root);
            ensure!(
                active == root.join(CAM),
                "S26 camera profile selection differs from the prepared V54 profile: {}",
                active.display()
            );
        }
        let stamp = root.join(STAMP);
        if optional(&stamp)?.is_none() {
            return Ok(InstalledGuest::Stale);
        }
        regular(&stamp)?;
        let actual = fs::read_to_string(stamp)?;
        let mut state = if actual == self.stamp {
            InstalledGuest::Current
        } else if self.stamp.contains(S26_ZOOM_PROFILE)
            && actual.strip_suffix(CAMERA_PENDING) == Some(self.stamp.as_str())
        {
            InstalledGuest::CameraPending
        } else if self.stamp.contains(S26_ZOOM_PROFILE) && same_camera_release(&actual, &self.stamp) {
            // Exact previous policy, with all package/build/UI fields unchanged. Still validate
            // guest files below; this must not authorize takeover before the new profile prepares.
            InstalledGuest::CameraProfileStale
        } else {
            return Ok(InstalledGuest::Stale);
        };
        // A restored System tree can retain the stamp without the companion.
        // Legacy kits have no app members, so leave their manual installs alone.
        for (src, rel, mode) in &self.files {
            if Path::new(rel).starts_with(pack::IKERNEL_APP)
                || rel == pack::IKERNEL_CAMERA_ZOOM
                || ((self.camera_strict || self.camera_standby || self.stamp.contains(CAMERA_PHOTO_HIRES_STAMP))
                    && rel == CAMERA_PROVIDER)
                || rel == pack::IKERNEL_VPN_AUTH
                || rel == pack::IKERNEL_BOOT_GUARD
                || rel == pack::IKERNEL_PASSCODE
                || rel == pack::IKERNEL_FACE_ID
                || rel == pack::IKERNEL_FACE_UNLOCK
                || rel == pack::IKERNEL_INSTALLER
                || rel == pack::IKERNEL_STATUS_BAR
                || rel == "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"
            {
                let Some(installed) = optional(&root.join(rel))? else { return Ok(InstalledGuest::Stale) };
                if !installed.is_file()
                    || installed.len() != regular(src)?
                    || installed.permissions().mode() & 0o777 != *mode
                    || oneios_common::sha256_file(root.join(rel))?.1 != oneios_common::sha256_file(src)?.1
                {
                    return Ok(InstalledGuest::Stale);
                }
            }
        }
        // A manual ISP replacement does not necessarily change the runtime
        // stamp. If a standby profile is still present, do not certify an old
        // installed provider that cannot interpret it. Compatible manual
        // updates may remain until the next actual runtime refresh.
        if !self.camera_standby && self.stamp.contains(S26_ZOOM_PROFILE) {
            let profile = root.join(CAM);
            if optional(&profile)?.is_some() {
                regular(&profile)?;
                if binary_has_marker(fs::File::open(profile)?, CAMERA_STANDBY_PROFILE_KEY)? {
                    let provider = root.join(CAMERA_PROVIDER);
                    if optional(&provider)?.is_none() {
                        return Ok(InstalledGuest::Stale);
                    }
                    regular(&provider)?;
                    if !binary_has_marker(fs::File::open(provider)?, camera::CAMERA_STANDBY_VIDEO_MARKER.as_bytes())? {
                        return Ok(InstalledGuest::Stale);
                    }
                }
            }
        }
        if self.stamp.contains(S26_ZOOM_PROFILE) {
            let profile = root.join(CAM);
            let bytes = if optional(&profile)?.is_some() {
                regular(&profile)?;
                fs::read(profile)?
            } else {
                Vec::new()
            };
            // Do not trust an exact current stamp after a System restore/manual
            // profile replacement. Legacy PAL/HFR declarations also forbid a
            // pending takeover on the second native prepare check.
            if matches!(state, InstalledGuest::Current | InstalledGuest::CameraPending)
                && (!camera::s26_movie_profile_current(&bytes, self.stamp.contains(CAMERA_PRIVATE_VIDEO_STAMP))
                    || !camera::s26_photo_profile_current(&bytes, self.stamp.contains(CAMERA_PHOTO_HIRES_STAMP)))
            {
                state = InstalledGuest::CameraProfileStale;
            }
            // The profile-only transaction must target the installed provider,
            // not a manually replaced or missing one. For a pending takeover,
            // recheck this even on the second native prepare check.
            if matches!(state, InstalledGuest::CameraPending | InstalledGuest::CameraProfileStale)
                && !self.matching_installed_camera_provider(root)?
            {
                return Ok(InstalledGuest::Stale);
            }
        }
        if self.nativemetal && optional(&root.join(NATIVEMETAL_PUBLISH))?.is_none() {
            return Ok(InstalledGuest::Stale);
        }
        if !self.camera_zoom && optional(&root.join(pack::IKERNEL_CAMERA_ZOOM))?.is_some() {
            return Ok(InstalledGuest::Stale);
        }
        for path in self.absent_auth_helpers() {
            if optional(&root.join(path))?.is_some() {
                return Ok(InstalledGuest::Stale);
            }
        }
        if optional(&root.join(LEGACY_CELL_DATA))?.is_some() {
            return Ok(InstalledGuest::Stale);
        }
        if matches!(self.cellular_host, CellularHost::S26Ultra | CellularHost::S26UltraUnsupported)
            && !oneios_fwprep::cache::v54_native_cellular_dual_sim_patch_is_current(root, self.native_cellular)?
        {
            return Ok(InstalledGuest::Stale);
        }
        Ok(state)
    }

    fn matching_installed_camera_provider(&self, root: &Path) -> Result<bool> {
        let Some((source, rel, mode)) = self.files.iter().find(|(_, rel, _)| rel == CAMERA_PROVIDER) else {
            return Ok(false);
        };
        let path = root.join(rel);
        let Some(installed) = optional(&path)? else { return Ok(false) };
        Ok(installed.is_file()
            && installed.len() == regular(source)?
            && installed.permissions().mode() & 0o777 == *mode
            && oneios_common::sha256_file(&path)?.1 == oneios_common::sha256_file(source)?.1)
    }

    pub(super) fn install(&self, stage: &Path, root: &Path, config: &str) -> Result<()> {
        ensure!(v54(stage, root)?, "unexpected iKernel DeviceTree");
        if self.stamp.contains(":camera-ui=unavailable") {
            eprintln!("iKernel: optional Camera UI compatibility unavailable in this runtime; retaining stock lens UI");
        } else if self.stamp.contains(":camera-ui=v27.1") {
            eprintln!("iKernel: staged S26 Ultra camera adapter; normal movie picker follows the qualified runtime capabilities");
        }
        let base = stage.join(".ikernel-guest-update");
        DirBuilder::new().mode(0o700).create(&base).context("check for an interrupted .ikernel-guest-update")?;
        let cleanup = oneios_common::job::temp(&base);
        let tmp = base.join("new");
        fs::create_dir(&tmp)?;
        let sums = self.runtime_sums(stage)?;
        let mut updates = Vec::new();
        if matches!(self.installed_guest(root)?, InstalledGuest::CameraPending | InstalledGuest::CameraProfileStale) {
            // The exact release and its required files were validated above. Refresh only the camera
            // transaction, once, without restaging binaries, touching launchd, or resetting preferences.
            self.stage_camera_result(root, &tmp, &mut updates, true, prepare_camera(stage, root, &tmp, config, self))?;
            return publish(cleanup, root, &updates, &[]);
        }
        for (source, rel, mode) in &self.files {
            let file = source.strip_prefix(stage.join("runtime"))?.to_str().context("guest file name")?;
            let target = tmp.join(rel);
            fs::create_dir_all(target.parent().unwrap())?;
            fs::copy(source, &target)?;
            verify_runtime_file(&sums, file, &target)?;
            updates.push((rel.as_str(), *mode));
        }
        pack::check_ikernel_guest_destination(&tmp).map_err(|e| match e {
            pack::Stop::Failed(s) | pack::Stop::Refused(s) => anyhow::anyhow!(s),
        })?;
        // Prepare the same stock job migration as sync-v54, without rewriting
        // system-wide preferences or resetting user launchctl overrides.
        for rel in [LAUNCHD, STOCK, DISABLED, CAMERA_PREFS, AIRPLAY_PREFS, REGISTRY] {
            let path = tmp.join(rel);
            fs::create_dir_all(path.parent().unwrap())?;
            if optional(&root.join(rel))?.is_some() {
                regular(&root.join(rel))?;
                fs::copy(root.join(rel), path)?;
            }
        }
        ensure!(tmp.join(LAUNCHD).is_file(), "missing native launchd cache");
        launchd::restore_pruned_jobs(&tmp, self.native_cellular).map_err(|e| anyhow::anyhow!("{e}"))?;
        self.sync_cellular_overrides(&tmp)?;
        if self.native_cellular {
            let build = oneios_fwprep::install::root_build(root).map_err(|e| anyhow::anyhow!("{e}"))?;
            let sms = root.join(SMS_RECORD_STORE);
            let existing = if optional(&sms)?.is_some() {
                regular(&sms)?;
                Some(fs::read(&sms)?)
            } else {
                None
            };
            if let Some(bytes) = oneios_fwprep::data::preference_default(
                existing.as_deref(),
                oneios_fwprep::data::NATIVE_CELLULAR_MIGRATION_KEY,
                oneios_fwprep::plistx::s(&build),
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?
            {
                let target = tmp.join(SMS_RECORD_STORE);
                fs::create_dir_all(target.parent().unwrap())?;
                fs::write(target, bytes)?;
                updates.push((SMS_RECORD_STORE, 0o600));
            }
        }
        launchd::ensure_own_jobs(&tmp).map_err(|e| anyhow::anyhow!("{e}"))?;
        configure_bootstrap_jobs(&tmp.join(LAUNCHD), self.jailbreak, uicache_enabled(root, self.jailbreak)?)?;
        let grid = tmp.join(pack::IKERNEL_ISLAND);
        let model = if grid.is_file() && super::super::session_flag(config, "ikernel-home-grid", true)? {
            Some(android_model()?)
        } else {
            None
        };
        let job = tmp.join(LAUNCHD);
        let change = super::super::IslandInstall::Home {
            model: model.as_deref(),
            installed: optional(&root.join(pack::IKERNEL_ISLAND))?.is_some(),
        };
        let layout = super::super::configure_island(&fs::read(&job)?, change)?;
        if layout.is_none() || !model.as_deref().is_some_and(super::super::home_grid_model) {
            updates.retain(|(path, _)| *path != pack::IKERNEL_ISLAND);
        }
        if let Some(bytes) = layout {
            fs::write(job, bytes)?;
        }
        launchd::validate_native_dns(&tmp.join(LAUNCHD)).map_err(|e| anyhow::anyhow!("{e}"))?;
        if tmp.join(DISABLED).is_file() {
            updates.push((DISABLED, 0o644));
        }
        let airplay = tmp.join(AIRPLAY_PREFS);
        let prior = if airplay.exists() { Some(fs::read(&airplay)?) } else { None };
        if let Some(bytes) = airplay_clock_default(prior.as_deref()).map_err(|e| anyhow::anyhow!("{e}"))? {
            fs::write(airplay, bytes)?;
            updates.push((AIRPLAY_PREFS, 0o600));
        }
        camera::default_camera_encoding(&tmp).map_err(|e| anyhow::anyhow!("{e}"))?;
        let model = android_model()?;
        if model.starts_with("SM-S948") {
            camera::disable_s26_smart_framing(&tmp).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        updates.push((CAMERA_PREFS, 0o600));
        camera::publish_camera_services(&tmp.join(REGISTRY)).map_err(|e| anyhow::anyhow!("{e}"))?;
        updates.push((REGISTRY, 0o644));
        updates.push((LAUNCHD, 0o644));
        if self.nativemetal {
            let marker = tmp.join(NATIVEMETAL_PUBLISH);
            fs::create_dir_all(marker.parent().unwrap())?;
            fs::write(&marker, b"1\n")?;
            updates.push((NATIVEMETAL_PUBLISH, 0o644));
        }
        // Complete the camera transaction before companion registration or
        // wallpaper restoration can change the installed guest/Data. On an S26
        // Ultra kit refresh, never publish new binaries against a failed profile.
        let mut camera_updates = Vec::new();
        self.stage_camera_result(
            root,
            &tmp,
            &mut camera_updates,
            false,
            prepare_camera(stage, root, &tmp, config, self),
        )?;
        updates.extend(companion_registration(root, &tmp, root, &tmp)?);
        // The release marker remains the last published file.
        updates.extend(camera_updates);
        oneios_fwprep::data::restore_wallpapers(root)?;
        // Remove obsolete members in the same rollback-capable transaction as the new stamp.
        let mut removals = vec![LEGACY_CELL_DATA];
        removals.extend(self.absent_auth_helpers());
        if !self.camera_zoom {
            removals.push(pack::IKERNEL_CAMERA_ZOOM);
        }
        publish(cleanup, root, &updates, &removals)?;
        if matches!(self.cellular_host, CellularHost::S26Ultra | CellularHost::S26UltraUnsupported) {
            let supported = oneios_fwprep::cache::sync_v54_native_cellular_dual_sim_patch(root, self.native_cellular)
                .map_err(|e| anyhow::anyhow!("native dual-SIM capability: {e}"))?;
            if self.native_cellular && !supported {
                eprintln!("iKernel: native cellular dual-SIM adaptation unsupported; continuing without cache patch");
            }
        }
        oneios_fwprep::data::seed_screen_recording(root);
        Ok(())
    }

    // Publish the profile (and any saved original) before its release marker in the
    // same rollback-capable transaction; never publish partial HAL output on failure.
    fn stage_camera_result(
        &self,
        root: &Path,
        tmp: &Path,
        updates: &mut Vec<(&str, u32)>,
        profile_only_refresh: bool,
        prepared: Result<PreparedCamera>,
    ) -> Result<()> {
        let mut stamp = self.stamp.clone();
        match prepared {
            Ok(outcome) => {
                if outcome == PreparedCamera::RetryPrivate {
                    stamp.push_str(CAMERA_PENDING);
                }
                if tmp.join(CAM_ORIG).is_file() {
                    updates.push((CAM_ORIG, 0o644));
                }
                updates.push((CAM, 0o644));
            }
            Err(e) => {
                // Downgrading to an ISP without the standby contract while
                // retaining that contract's old profile would be unsafe. Abort
                // the whole publish; leave the previous working kit in place.
                let current_profile = root.join(CAM);
                if !self.camera_standby && optional(&current_profile)?.is_some() {
                    regular(&current_profile)?;
                    ensure!(
                        !binary_has_marker(fs::File::open(&current_profile)?, CAMERA_STANDBY_PROFILE_KEY)?,
                        "camera profile refresh failed ({e}); refusing to replace standby-capable ISP with an incompatible provider"
                    );
                }
                if self.stamp.contains(S26_ZOOM_PROFILE) {
                    // A full kit change must not restage the ISP (or its peers)
                    // without its new profile. Only an already verified
                    // profile-only refresh may keep the current exact contract.
                    ensure!(
                        profile_only_refresh
                            && self.matching_installed_camera_provider(root)?
                            && optional(&current_profile)?.is_some(),
                        "camera profile refresh failed ({e}); leaving the previous guest kit untouched"
                    );
                    regular(&current_profile)?;
                    let previous = fs::read(&current_profile)?;
                    ensure!(
                        camera::s26_movie_profile_current(
                            &previous, self.stamp.contains(CAMERA_PRIVATE_VIDEO_STAMP)
                        ) && camera::s26_photo_profile_current(&previous, false),
                        "camera profile refresh failed ({e}); refusing to retain an incompatible or unqualified camera profile"
                    );
                    stamp.push_str(CAMERA_PENDING);
                }
                eprintln!("iKernel: retaining current camera profile ({e})");
            }
        }
        fs::create_dir_all(tmp.join(STAMP).parent().unwrap())?;
        fs::write(tmp.join(STAMP), stamp)?;
        updates.push((STAMP, 0o600));
        Ok(())
    }
}

// The system and Data directories are different during a firmware migration.
// Invalidate only on a bundle change. A user can move or hide the app after
// installation, so never pin it again on a later runtime refresh.
fn companion_registration(
    previous: &Path,
    candidate: &Path,
    data: &Path,
    tmp: &Path,
) -> Result<Vec<(&'static str, u32)>> {
    let mut updates = Vec::new();
    if optional(&candidate.join(pack::IKERNEL_APP))?.is_none() {
        return Ok(updates);
    }
    let mut changed = false;
    for (rel, _) in pack::IKERNEL_APP_FILES {
        let path = pack::ikernel_guest_destination(rel);
        let old = previous.join(path);
        let new = candidate.join(path);
        if optional(&old)?.is_none()
            || regular(&old)? != regular(&new)?
            || oneios_common::sha256_file(old)?.1 != oneios_common::sha256_file(new)?.1
        {
            changed = true;
            break;
        }
    }
    if !changed {
        return Ok(updates);
    }
    oneios_fwprep::data::invalidate_app_registration(data)?;
    if optional(&previous.join(pack::IKERNEL_APP).join("OneiOS"))?.is_some() {
        return Ok(updates);
    }
    for rel in ICON_STATES {
        let src = data.join(rel);
        if optional(&src)?.is_none() {
            continue;
        }
        if regular(&src)? > 4 * 1024 * 1024 {
            continue;
        }
        let raw = fs::read(src)?;
        let Ok(pinned) = pin_bundle_in_icon_state(&raw, ONEIOS_APP_BUNDLE_ID) else { continue };
        if pinned != raw {
            let dst = tmp.join(rel);
            fs::create_dir_all(dst.parent().unwrap())?;
            fs::write(dst, pinned)?;
            updates.push((rel, 0o644));
        }
    }
    Ok(updates)
}

/// The candidate's initial Data volume was replaced after guest installation.
/// Only the private migration copy may be changed. The outer preparation
/// guard discards this entire candidate on failure.
pub(super) fn register_migrated_companion(old: &Path, root: &Path, work: &Path) -> Result<()> {
    let updates = companion_registration(old, root, root, &work.join("new"))?;
    publish_files(work, root, &updates, &mut Vec::new())
}

fn publish(cleanup: oneios_common::job::Temp, root: &Path, updates: &[(&str, u32)], removals: &[&str]) -> Result<()> {
    let base = cleanup.path();
    let mut applied = Vec::new();
    let result = remove_files(base, root, removals, &mut applied)
        .and_then(|()| publish_files(base, root, updates, &mut applied));
    if let Err(error) = result {
        for (dst, old) in applied.into_iter().rev() {
            let rollback = if let Some(src) = old { fs::rename(src, dst) } else { fs::remove_file(dst) };
            if let Err(e) = rollback {
                let base = base.to_owned();
                cleanup.keep();
                return Err(error.context(format!("rollback failed ({e}). Saved prior files in {}", base.display())));
            }
        }
        return Err(error);
    }
    Ok(())
}

pub(super) fn android_model() -> Result<String> {
    for prop_name in ["ro.product.model", "ro.product.vendor.model", "ro.product.odm.model", "ro.product.device"] {
        match Command::new("/system/bin/getprop").arg(prop_name).output() {
            Ok(prop) if prop.status.success() => {
                let model = std::str::from_utf8(&prop.stdout)?.trim();
                if !model.is_empty() {
                    return Ok(model.to_owned());
                }
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if let Ok(model) = std::env::var("ONEIOS_HOST_MODEL") {
                    let trimmed = model.trim();
                    if !trimmed.is_empty() {
                        return Ok(trimmed.to_owned());
                    }
                }
                return Ok("treble-gsi".to_owned());
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok("treble-gsi".to_owned())
}

const CAMERA_CONTROL_CAPS_MARKER: &[u8] = b"oneios-camera-control-caps-v1";

/// Detect the optional camctl wire extension without opening a camera, invoking
/// another inventory, or treating a failed HAL enumeration as a legacy binary.
fn camera_control_caps_arg(binary: impl Read) -> std::io::Result<Option<&'static str>> {
    Ok(binary_has_marker(binary, CAMERA_CONTROL_CAPS_MARKER)?.then_some("--control-caps"))
}

fn binary_has_marker(mut binary: impl Read, marker: &[u8]) -> std::io::Result<bool> {
    let mut buf = [0; 16 * 1024];
    debug_assert!(!marker.is_empty() && marker.len() < buf.len());
    let mut prefix = 0;
    loop {
        let n = match binary.read(&mut buf[prefix..]) {
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if n == 0 {
            return Ok(false);
        }
        let end = prefix + n;
        if buf[..end].windows(marker.len()).any(|s| s == marker) {
            return Ok(true);
        }
        // A marker can cross a read boundary, including one just before EOF.
        prefix = (marker.len() - 1).min(end);
        buf.copy_within(end - prefix..end, 0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CameraProbePolicy {
    Disabled,
    EnumerationOnly,
    Native,
}

impl CameraProbePolicy {
    fn stamp(self) -> Option<&'static str> {
        match self {
            Self::Disabled => None,
            Self::EnumerationOnly | Self::Native => Some(CAMERA_VIDEO_PROBE_STAMP),
        }
    }
}

fn camera_probe_policy(model: &str, config: &str, camctl: &Path) -> Result<CameraProbePolicy> {
    if !super::super::session_flag(config, "ikernel-camera-video-probe", false)? || !model.starts_with("SM-S948") {
        return Ok(CameraProbePolicy::Disabled);
    }
    // A missing, special or linked binary cannot attest its native HAL capabilities.
    if regular(camctl).is_err() {
        return Ok(CameraProbePolicy::EnumerationOnly);
    }
    let native = fs::File::open(camctl).and_then(|file| binary_has_marker(file, CAMERA_HAL_VIDEO_PROBE_MARKER));
    Ok(if native.unwrap_or(false) { CameraProbePolicy::Native } else { CameraProbePolicy::EnumerationOnly })
}

fn same_camera_release(actual: &str, expected: &str) -> bool {
    fn strip_profile_options(stamp: &str) -> &str {
        let stamp = stamp
            .rsplit_once(CAMERA_PHOTO_HIRES_STAMP)
            .or_else(|| stamp.rsplit_once(":camera-photo-hires=v1="))
            .filter(|(_, digest)| digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()))
            .map_or(stamp, |(base, _)| base);
        let stamp = stamp.strip_suffix(CAMERA_FHD25_ALIAS_STAMP).unwrap_or(stamp);
        let stamp = stamp
            .strip_suffix(CAMERA_PRIVATE_VIDEO_STAMP)
            .or_else(|| stamp.strip_suffix(PREVIOUS_PRIVATE_VIDEO_STAMP))
            .unwrap_or(stamp);
        stamp
            .strip_suffix(CAMERA_VIDEO_PROBE_STAMP)
            .or_else(|| LEGACY_CAMERA_VIDEO_PROBE_STAMPS.into_iter().find_map(|old| stamp.strip_suffix(old)))
            .unwrap_or(stamp)
    }
    // Only the old PRIVATE stamp on the *same* release can be resumed from a
    // pending manual update. Older zoom schemas and unrelated pending states
    // must still take the full preparation path.
    if let Some(previous) = actual.strip_suffix(CAMERA_PENDING) {
        return expected.contains(CAMERA_PRIVATE_VIDEO_STAMP)
            && previous == expected.replacen(CAMERA_PRIVATE_VIDEO_STAMP, PREVIOUS_PRIVATE_VIDEO_STAMP, 1);
    }
    if actual.ends_with(":uicache") != expected.ends_with(":uicache") {
        return false;
    }
    let actual = strip_profile_options(actual.strip_suffix(":uicache").unwrap_or(actual));
    let expected = strip_profile_options(expected.strip_suffix(":uicache").unwrap_or(expected));
    actual == expected || PREVIOUS_S26_ZOOM_PROFILES.iter().any(|old| actual == expected.replace(S26_ZOOM_PROFILE, old))
}

fn private_video_requested(model: &str, config: &str) -> Result<bool> {
    Ok(super::super::session_flag(config, "ikernel-camera-private-video", true)? && model.starts_with("SM-S948"))
}

fn private_video_markers(provider: &Path, camctl: &Path) -> Result<bool> {
    if regular(provider).is_err() || regular(camctl).is_err() {
        return Ok(false);
    }
    let marker = camera::CAMERA_PRIVATE_VIDEO_MARKER.as_bytes();
    Ok(binary_has_marker(fs::File::open(provider)?, marker)? && binary_has_marker(fs::File::open(camctl)?, marker)?)
}

// All four staged peers must speak this exact protocol. Include their
// digests in the profile stamp so a helper-only update triggers a fresh query.
fn photo_hires_peer_digest(runtime: &Path, sums: &str) -> Result<Option<String>> {
    let provider = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
    let peers = [provider.as_str(), "bin/camctl", "bin/oneios-camera", "bin/xnuhost"];
    let marker = camera::CAMERA_PHOTO_HIRES_MARKER.as_bytes();
    for rel in peers {
        let path = runtime.join(rel);
        if regular(&path).is_err() || !binary_has_marker(fs::File::open(path)?, marker)? {
            return Ok(None);
        }
    }
    // Earlier providers understood the wire protocol but still depended on
    // the retired duplicate Photo24 Fig row; never generate this profile for them.
    ensure!(
        binary_has_marker(fs::File::open(runtime.join(&provider))?, CAMERA_PHOTO_CANONICAL_PROVIDER)?,
        "staged ISP lacks canonical Photo support; rebuild the matching iKernel guest kit before takeover"
    );
    ensure!(
        binary_has_marker(fs::File::open(runtime.join(&provider))?, CAMERA_PHOTO_NATIVE48_PROVIDER)?,
        "staged ISP lacks native 48MP support; rebuild the matching iKernel guest kit before takeover"
    );
    let mut verified = String::new();
    for rel in peers {
        verify_runtime_file(sums, rel, &runtime.join(rel)).context("staged Photo high-resolution peer integrity")?;
        // Each of these manifest entries has just been checked for uniqueness
        // and exact file digest. Avoid reading large binary files a second time.
        let line = sums.lines().find(|line| line.split_ascii_whitespace().nth(1) == Some(rel)).unwrap();
        verified.push_str(line);
        verified.push('\n');
    }
    // An Android/vendor OTA can change camera support while every OneiOS
    // binary stays identical. Force a new receipt on that device build.
    #[cfg(target_os = "android")]
    for property in ["ro.build.fingerprint", "ro.vendor.build.fingerprint"] {
        let Ok(output) = Command::new("/system/bin/getprop").arg(property).output() else { return Ok(None) };
        if !output.status.success() || !append_photo_build_property(&mut verified, property, &output.stdout) {
            return Ok(None);
        }
    }
    Ok(Some(oneios_common::sha256_hex(verified.as_bytes())))
}

#[cfg(any(target_os = "android", test))]
fn append_photo_build_property(verified: &mut String, property: &str, bytes: &[u8]) -> bool {
    let Ok(value) = std::str::from_utf8(bytes) else { return false };
    let value = value.trim();
    if value.is_empty() || value.contains(char::is_whitespace) {
        return false;
    }
    verified.push_str(property);
    verified.push('=');
    verified.push_str(value);
    verified.push('\n');
    true
}

// No IDs inferred from marketing geometry, aliases, failed queries, or cached
// inventory. The helper will independently requalify the same parent at Start.
fn photo_hires_receipt(output: &str) -> Option<u8> {
    match output.trim() {
        "oneios-camera-photo-hires-v2 result=none" => Some(0),
        "oneios-camera-photo-hires-v2 parent_hex=30 members_hex=32,35,36,37 sizes=5712x4284" => Some(1),
        "oneios-camera-photo-hires-v2 parent_hex=30 members_hex=32,35,36,37 sizes=8160x6120" => Some(2),
        "oneios-camera-photo-hires-v2 parent_hex=30 members_hex=32,35,36,37 sizes=5712x4284,8160x6120" => Some(3),
        _ => None,
    }
}

fn query_photo_hires(camctl: &Path) -> Option<u8> {
    let output = Command::new("/system/bin/toybox")
        .args(["timeout", "-k", "1", "12"])
        .arg(camctl)
        .args(["--backend", "hal", "query-photo-hires-v2"])
        .output()
        .ok()?;
    output.status.success().then_some(())?;
    photo_hires_receipt(std::str::from_utf8(&output.stdout).ok()?)
}

fn private_discovery_result(output: &std::process::Output) -> Option<u8> {
    output.status.success().then_some(())?;
    private_video_receipt(std::str::from_utf8(&output.stdout).ok()?)
}

// Merge only typed receipts for the same current parent. A failed/malformed
// optional 24 query can never erase the independently discovered 30/60 modes.
fn merge_private24_receipt(base: &str, extra: &str) -> Option<u8> {
    let old = private_video_receipt(base)?;
    let new = private_video_receipt(extra)?;
    if old & !0xf != 0 || new & 0xf != 0 {
        return None;
    }
    if old == 0 || new == 0 {
        return Some(old | new);
    }
    private_video_receipt(&format!("{}\n{}", base.trim(), extra.trim()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreparedCamera {
    Complete,
    RetryPrivate,
}

fn discover_private_video(
    normal24: bool,
    mut query: impl FnMut(&str) -> std::io::Result<std::process::Output>,
) -> (u8, PreparedCamera) {
    use PreparedCamera::{Complete, RetryPrivate};
    let Ok(base) = query("query-private-video") else { return (0, RetryPrivate) };
    let Some(mask) = private_discovery_result(&base).filter(|mask| mask & !0xf == 0) else {
        return (0, RetryPrivate);
    };
    if !normal24 {
        return (mask, Complete);
    }
    let extended = query("query-private-video24").ok().filter(|o| o.status.success()).and_then(|o| {
        merge_private24_receipt(std::str::from_utf8(&base.stdout).ok()?, std::str::from_utf8(&o.stdout).ok()?)
    });
    match extended {
        Some(mask) => (mask, Complete),
        None => {
            eprintln!("iKernel: exact PRIVATE normal24 query inconclusive; retaining 30/60 receipt and retrying on next prepare");
            (mask, RetryPrivate)
        }
    }
}

fn query_private_video(camctl: &Path, normal24: bool) -> (u8, PreparedCamera) {
    discover_private_video(normal24, |command| {
        Command::new("/system/bin/toybox")
            .args(["timeout", "-k", "1", "12"])
            .arg(camctl)
            .args(["--backend", "hal", command])
            .output()
    })
}

fn stage_discovered_camera(
    (mask, outcome): (u8, PreparedCamera),
    stage: impl FnOnce(u8) -> Result<()>,
) -> Result<PreparedCamera> {
    // An inconclusive query may still stage independently validated modes;
    // leave camera-pending so the next prepare can refresh the receipt.
    stage(mask)?;
    Ok(outcome)
}

fn prepare_camera(stage: &Path, root: &Path, tmp: &Path, config: &str, payload: &Payload) -> Result<PreparedCamera> {
    let private_video_capable = payload.stamp.contains(CAMERA_PRIVATE_VIDEO_STAMP);
    let product = android_model()?;
    let model = product.as_str();
    let camctl = stage.join("runtime/bin/camctl");
    regular(&camctl)?;
    let control_caps_arg = camera_control_caps_arg(fs::File::open(&camctl)?).context("checking camctl capabilities")?;
    let inventory = Command::new("/system/bin/toybox")
        .args(["timeout", "-k", "1", "12"])
        .arg(&camctl)
        .args(control_caps_arg)
        .args(["--backend", "hal", "inventory"])
        .output()?;
    ensure!(inventory.status.success(), "camera HAL inventory unavailable");
    let mut records = std::str::from_utf8(&inventory.stdout)?.to_owned();
    // Keep diagnostics distinct from the strict inventory contract; do not print full HAL stderr.
    for line in String::from_utf8_lossy(&inventory.stderr).lines() {
        if line.starts_with("oneios-camera-uhd60-diagnostic ") {
            eprintln!("{line}");
        }
    }
    let probe_policy = camera_probe_policy(model, config, &camctl)?;
    match probe_policy {
        CameraProbePolicy::Native => {
            // Validate the untouched enumeration before opening any role.
            oneios_fwprep::camera_inventory::parse_inventory(&records)
                .map_err(|e| anyhow::anyhow!("invalid HAL camera inventory: {e}"))?;
            // At most five serial native attempts while the guest is stopped.
            records = measure_uhd60_roles(records, |role| {
                let probe = run_uhd60_probe(stage, Path::new("/system/bin/toybox"), &camctl, control_caps_arg, role)?;
                // Preserve the measured reason for a rejected mode without
                // forwarding complete HAL metadata or changing the inventory.
                for line in
                    String::from_utf8_lossy(&probe.stderr).lines().chain(String::from_utf8_lossy(&probe.stdout).lines())
                {
                    if line.starts_with("probe-video:")
                        || line.starts_with("oneios-camera: hal: UHD60 config policy")
                        || line.starts_with("oneios-camera: hal: configured cam")
                        || line.starts_with("oneios-camera: hal: probe refused")
                        || line.starts_with("oneios-camera: hal: UHD60 CPU YUV configuration refused")
                    {
                        eprintln!("iKernel: UHD60 {role}: {line}");
                    }
                }
                ensure!(probe.status.success(), "HAL video probe unavailable (status {})", probe.status);
                Ok(std::str::from_utf8(&probe.stdout)?.to_owned())
            });
        }
        CameraProbePolicy::EnumerationOnly => {
            // Do not use an old NDK-only probe as native HAL evidence.
            eprintln!("iKernel: camctl lacks verified HAL video probing, retaining enumerated video capability only");
        }
        CameraProbePolicy::Disabled => {}
    }
    let driver = stage.join("runtime").join(pack::IKERNEL_GUEST).join(super::super::CAMERA_AUDIO_DRIVER);
    let microphone = std::env::var("ONEIOS_IKERNEL_MIC").as_deref() != Ok("0")
        && fs::read(driver).is_ok_and(|bytes| super::super::driver_has_microphone(&bytes));
    let private_video = if private_video_capable && private_video_requested(model, config)? {
        let provider = stage.join("runtime").join(pack::IKERNEL_GUEST).join(CAMERA_PROVIDER);
        let adapter24 = payload.camera_zoom
            && fs::File::open(stage.join("runtime").join(pack::IKERNEL_GUEST).join(pack::IKERNEL_CAMERA_ZOOM))
                .ok()
                .is_some_and(|file| binary_has_marker(file, PRIVATE24_UI_MARKER).unwrap_or(false));
        let normal24 = adapter24
            && binary_has_marker(fs::File::open(provider)?, camera::CAMERA_PRIVATE_VIDEO_24_MARKER.as_bytes())?;
        query_private_video(&camctl, normal24)
    } else {
        (0, PreparedCamera::Complete)
    };
    if private_video_capable {
        eprintln!(
            "iKernel: experimental unbound PRIVATE rear-group discovery = {private_video:?} (metadata/query only, not cadence or encoder measurement)"
        );
    }
    let photo_hires = if model.starts_with("SM-S948") && payload.stamp.contains(CAMERA_PHOTO_HIRES_STAMP) {
        let sizes = query_photo_hires(&camctl);
        eprintln!("iKernel: exact logical rear Photo processed geometry query = {sizes:?}");
        sizes
    } else {
        Some(0)
    };
    let prepared = stage_discovered_camera(private_video, |mask| {
        stage_camera_profile_with_photo_hires(
            root,
            tmp,
            model,
            &records,
            microphone,
            payload.camera_standby,
            (mask, photo_hires.unwrap_or(0)),
        )
    })?;
    Ok(if photo_hires.is_none() { PreparedCamera::RetryPrivate } else { prepared })
}

fn run_uhd60_probe(
    stage: &Path,
    toybox: &Path,
    camctl: &Path,
    control_caps_arg: Option<&str>,
    role: &str,
) -> Result<std::process::Output> {
    // Recheck before every device open. Android's toybox provides timeout, not an sh applet.
    upgrade::stopped(stage).context("cannot confirm native iOS is stopped before probing camera")?;
    Command::new(toybox)
        .args(["timeout", "-k", "1", "17"])
        .arg(camctl)
        .args(control_caps_arg)
        .args(["--backend", "hal", "--camera", role, "--size", "3840x2160", "--fps", "60", "probe-video"])
        .output()
        .context("launching the timed camera HAL probe")
}

#[cfg(test)]
fn stage_camera_profile(
    root: &Path,
    tmp: &Path,
    model: &str,
    records: &str,
    microphone: bool,
    camera_standby: bool,
) -> Result<()> {
    stage_camera_profile_with_private(root, tmp, model, records, microphone, camera_standby, 0)
}

#[cfg(test)]
fn stage_camera_profile_with_private(
    root: &Path,
    tmp: &Path,
    model: &str,
    records: &str,
    microphone: bool,
    camera_standby: bool,
    private_video: u8,
) -> Result<()> {
    stage_camera_profile_with_photo_hires(root, tmp, model, records, microphone, camera_standby, (private_video, 0))
}

fn stage_camera_profile_with_photo_hires(
    root: &Path,
    tmp: &Path,
    model: &str,
    records: &str,
    microphone: bool,
    camera_standby: bool,
    capabilities: (u8, u8),
) -> Result<()> {
    let (private_video, photo_hires) = capabilities;
    let lenses = camera_lens_map(model, CameraLenses::Auto, Some(records))?;
    let saved = optional(&root.join(CAM_ORIG))?.is_some();
    let source = root.join(if saved { CAM_ORIG } else { CAM });
    regular(&source)?;
    let original = fs::read(source)?;
    let input = camera::CameraMicrophone::idroid_pcm(microphone);
    let patched = camera::configure_camera_profile_with_photo_hires(
        &original,
        &lenses,
        model,
        input,
        camera_standby,
        private_video,
        photo_hires,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    ensure!(
        !model.starts_with("SM-S948")
            || (camera::s26_movie_profile_current(&patched, private_video != 0)
                && camera::s26_photo_profile_current(&patched, photo_hires != 0)),
        "S26 camera profile has an invalid camera declaration"
    );
    fs::create_dir_all(tmp.join(CAM).parent().unwrap())?;
    if !saved {
        fs::write(tmp.join(CAM_ORIG), original)?;
    }
    fs::write(tmp.join(CAM), patched)?;
    Ok(())
}

// Attempt each present physical role exactly once, never trade one role's
// measurement for another's. A malformed/failed probe is local to that role;
// independently enumerated 24/30/60 tuples survive unchanged.
fn measure_uhd60_roles(mut records: String, mut probe: impl FnMut(&str) -> Result<String>) -> String {
    for role in CAMERA_UHD60_ROLES {
        if !records
            .lines()
            .any(|line| line.split_ascii_whitespace().any(|word| word.strip_prefix("role=") == Some(role)))
        {
            continue;
        }
        match probe(role).and_then(|measured| merge_video_probe_record(&records, &measured, role).map_err(Into::into)) {
            Ok(merged) => {
                records = merged;
                eprintln!("iKernel: verified native HAL UHD60 capture for {role} (not an encoder measurement)");
            }
            Err(e) => {
                eprintln!("iKernel: UHD60 probe did not qualify {role}, keeping enumerated modes ({e})");
            }
        }
    }
    records
}

// Only constant relative names enter here. Never create through a guest link.
fn parent_dirs(root: &Path, rel: &str) -> Result<()> {
    let mut path = root.to_path_buf();
    for name in Path::new(rel).parent().unwrap().components() {
        path.push(name);
        if let Some(meta) = optional(&path)? {
            ensure!(meta.is_dir(), "expected a directory at {}", path.display());
        } else {
            fs::create_dir(&path)?;
            fs::set_permissions(&path, Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

fn publish_files(
    base: &Path,
    root: &Path,
    updates: &[(&str, u32)],
    applied: &mut Vec<(PathBuf, Option<PathBuf>)>,
) -> Result<()> {
    for &(rel, mode) in updates {
        parent_dirs(root, rel)?;
        let src = base.join("new").join(rel);
        let dst = root.join(rel);
        let old = if optional(&dst)?.is_some() {
            regular(&dst)?;
            let bytes = fs::read(&src)?;
            let preserve_mobile =
                matches!(rel, CAMERA_PREFS | AIRPLAY_PREFS | SMS_RECORD_STORE) || ICON_STATES.contains(&rel);
            if fs::read(&dst)? == bytes && (preserve_mobile || fs::metadata(&dst)?.permissions().mode() & 0o777 == mode)
            {
                continue;
            }
            if preserve_mobile {
                // Preserve mobile ownership and Darwin uid/mode xattrs as in sync-v54.
                let mut cp = Command::new("cp");
                cp.arg("-p");
                if !cfg!(target_os = "macos") {
                    cp.arg("--preserve=xattr");
                }
                let status = cp.arg(&dst).arg(&src).status()?;
                ensure!(status.success(), "could not preserve the original {rel} metadata");
                fs::write(&src, bytes)?;
            } else {
                fs::set_permissions(&src, Permissions::from_mode(mode))?;
            }
            let backup = base.join("old").join(rel);
            fs::create_dir_all(backup.parent().unwrap())?;
            fs::hard_link(&dst, &backup)?;
            Some(backup)
        } else {
            fs::set_permissions(&src, Permissions::from_mode(mode))?;
            None
        };
        fs::rename(&src, &dst)?;
        applied.push((dst, old));
    }
    Ok(())
}

fn remove_files(
    base: &Path,
    root: &Path,
    removals: &[&str],
    applied: &mut Vec<(PathBuf, Option<PathBuf>)>,
) -> Result<()> {
    for &rel in removals {
        let dst = root.join(rel);
        let metadata = match fs::symlink_metadata(&dst) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        parent_dirs(root, rel)?;
        ensure!(metadata.file_type().is_file(), "expected a regular file at {}", dst.display());
        regular(&dst)?;
        let backup = base.join("old").join(rel);
        fs::create_dir_all(backup.parent().unwrap())?;
        fs::hard_link(&dst, &backup)?;
        fs::remove_file(&dst)?;
        applied.push((dst, Some(backup)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn installing_after_a_stock_boot_refreshes_the_registration_job_and_off_removes_it() {
        let (stage, _guard) = super::super::tests::fixture();
        let root = stage.join("ikernel-root");
        fs::create_dir(&root).unwrap();
        let state = |config| {
            let mut stamp = "runtime".to_owned();
            let on = stamp_jailbreak(&mut stamp, &root, config).unwrap();
            (on, stamp)
        };
        assert_eq!(state(""), (false, "runtime".into()));
        member(&root, "private/var/jb/.oneios_jb_enabled", b"1");
        assert_eq!(state(""), (true, "runtime:pwdb".into()));
        let rel = "private/var/jb/usr/bin/uicache";
        member(&root, rel, b"tool");
        fs::set_permissions(root.join(rel), Permissions::from_mode(0o755)).unwrap();
        assert_eq!(state(""), (true, "runtime:pwdb:uicache".into()));
        assert_eq!(state("ikernel-jailbreak=0"), (false, "runtime".into()));
        fs::remove_file(root.join(rel)).unwrap();
        symlink("/bin/sh", root.join(rel)).unwrap();
        assert_eq!(state("ikernel-jailbreak=1"), (true, "runtime:pwdb".into()));
    }

    #[test]
    fn native_cellular_stamp_refreshes_existing_root_on_both_toggles() {
        let (stage, _guard) = super::super::tests::fixture();
        let root = stage.join("root");
        fs::create_dir(&root).unwrap();
        let disabled = native_cellular_stamp("runtime".into(), false);
        let enabled = native_cellular_stamp("runtime".into(), true);
        let payload = |stamp: String, native_cellular| Payload {
            files: Vec::new(),
            stamp,
            camera_zoom: false,
            camera_standby: false,
            camera_strict: false,
            cellular_host: CellularHost::Other,
            native_cellular,
            jailbreak: false,
            nativemetal: false,
            manifest_hash: String::new(),
            synthesized_sums: false,
        };
        member(&root, STAMP, disabled.as_bytes());
        assert!(!payload(enabled.clone(), true).current(&root).unwrap());
        fs::write(root.join(STAMP), &enabled).unwrap();
        assert!(payload(enabled, true).current(&root).unwrap());
        assert!(!payload(disabled, false).current(&root).unwrap());
    }

    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn bootstrap_jobs_install_and_remove_password_database_job() {
        use oneios_fwprep::plistx::{dict, marshal_binary, unmarshal};
        let (stage, _guard) = super::super::tests::fixture();
        let cache = stage.join("launchd.plist");
        fs::write(&cache, marshal_binary(&dict([("LaunchDaemons", dict([]))])).unwrap()).unwrap();
        configure_bootstrap_jobs(&cache, true, true).unwrap();
        let doc = unmarshal(&fs::read(&cache).unwrap()).unwrap();
        let jobs = doc.as_dictionary().unwrap()["LaunchDaemons"].as_dictionary().unwrap();
        assert!(jobs.contains_key(UICACHE_JOB));
        let job = jobs[PWDB_JOB].as_dictionary().unwrap();
        assert_eq!(job["UserName"].as_string(), Some("root"));
        configure_bootstrap_jobs(&cache, false, false).unwrap();
        let doc = unmarshal(&fs::read(&cache).unwrap()).unwrap();
        let jobs = doc.as_dictionary().unwrap()["LaunchDaemons"].as_dictionary().unwrap();
        assert!(!jobs.contains_key(UICACHE_JOB) && !jobs.contains_key(PWDB_JOB));
    }

    fn setup_work(stage: &Path) -> oneios_common::job::Temp {
        let base = stage.join("work");
        fs::create_dir_all(base.join("new")).unwrap();
        oneios_common::job::temp(base)
    }

    fn member(root: &Path, rel: &str, bytes: &[u8]) {
        parent_dirs(root, rel).unwrap();
        fs::write(root.join(rel), bytes).unwrap();
    }

    fn exec_member(root: &Path, rel: &str, bytes: &[u8]) {
        member(root, rel, bytes);
        fs::set_permissions(root.join(rel), Permissions::from_mode(0o755)).unwrap();
    }

    fn install_metal(root: &Path) {
        exec_member(root, "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal", b"macho");
        member(root, NATIVEMETAL_PUBLISH, b"1\n");
    }

    fn companion(root: &Path) {
        for (name, _) in pack::IKERNEL_APP_FILES {
            member(root, pack::ikernel_guest_destination(name), b"guest");
        }
    }

    fn legacy_kit(stage: &Path) -> PathBuf {
        let guest = stage.join("runtime").join(pack::IKERNEL_GUEST);
        fs::create_dir_all(&guest).unwrap();
        for (name, _) in pack::ikernel_guest_files() {
            member(&guest, name, b"guest");
        }
        for name in ["Info.plist", "reims-graphics", "wire-version-3"] {
            member(stage, &format!("runtime/lib/guest/reims-graphics.bundle/{name}"), b"guest");
        }
        for (dir, build) in [
            ("runtime/lib/guest", "24B156"),
            ("runtime/lib/guest/24C69", "24C69"),
            ("runtime/lib/guest/24A1", "24A1"),
            ("runtime/lib/guest/99Z99", "99Z99"),
        ] {
            member(stage, &format!("{dir}/NativeAdrenoMetal.bundle/Info.plist"), b"plist");
            member(stage, &format!("{dir}/NativeAdrenoMetal.bundle/NativeAdrenoMetal"), b"macho");
            member(
                stage,
                &format!("{dir}/NativeAdrenoMetal.bundle/oneios-target"),
                format!("iPhone18,2 {build}\n").as_bytes(),
            );
            member(
                stage,
                &format!("{dir}/NativeAdrenoMetal.build.json"),
                br#"{"sources":{"UniXNU-NativeMetal":"24d15979","mesa-unixnu":"85fda3b3"}}"#,
            );
        }
        fs::write(stage.join("runtime.sha256"), b"test").unwrap();
        guest
    }

    const INVENTORY: &str = "oneios-camera-v1 role=wide id_hex=30 parent_hex=- facing=back logical=1 orientation=90 still_w=4080 still_h=3060 min_focus_d=10 equiv35_mm=22 pixel_um=2.4 focal_mm=6.3 aperture=1.7 videoModes=- fpsRanges=-\noneios-camera-v1 role=front id_hex=31 parent_hex=- facing=front logical=0 orientation=270 still_w=4000 still_h=3000 min_focus_d=5 equiv35_mm=25 pixel_um=1.12 focal_mm=3.25 aperture=2.2 videoModes=- fpsRanges=-\n";

    const STOCK_PROFILE: &[u8] = br#"<plist version="1.0"><dict><key>AVCaptureDevices</key><array>
        <dict><key>uniqueName</key><string>Back Camera</string></dict>
        <dict><key>uniqueName</key><string>Front Camera</string></dict>
        </array></dict></plist>"#;

    fn valid_profile() -> Vec<u8> {
        let lenses = camera_lens_map("SM-S948B", CameraLenses::Auto, Some(INVENTORY)).unwrap();
        camera::configure_camera_profile_with_standby_video(
            STOCK_PROFILE,
            &lenses,
            "SM-S948B",
            camera::CameraMicrophone::Disabled,
            false,
        )
        .unwrap()
    }

    #[test]
    fn camera_pcm_profile_refreshes_saved_and_fresh_roots() {
        use oneios_fwprep::plistx::unmarshal;
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        member(&guest, pack::IKERNEL_CAMERA_ZOOM, b"camera zoom shim");
        let stock = br#"<plist version="1.0"><dict><key>AVCaptureDevices</key><array>
            <dict><key>uniqueName</key><string>Back Camera</string></dict>
            <dict><key>uniqueName</key><string>Front Camera</string></dict>
            <dict><key>uniqueName</key><string>Microphone</string>
            <key>cinematicAudioCaptureSupported</key><true/>
            <key>stereoAudioCaptureSupported</key><true/></dict></array></dict></plist>"#;
        let root = stage.join("root");
        fs::create_dir(&root).unwrap();
        member(&root, CAM, stock);
        let fresh = stage.join("fresh");
        stage_camera_profile(&root, &fresh, "SM-S948B", INVENTORY, true, false).unwrap();
        assert_eq!(fs::read(fresh.join(CAM_ORIG)).unwrap(), stock);
        let output = fs::read(fresh.join(CAM)).unwrap();
        let profile = unmarshal(&output).unwrap().into_dictionary().unwrap();
        let mic = profile["AVCaptureDevices"].as_array().unwrap()[2].as_dictionary().unwrap();
        assert_eq!(mic["cinematicAudioCaptureSupported"].as_boolean(), Some(false));
        assert_eq!(mic["stereoAudioCaptureSupported"].as_boolean(), Some(true));

        // Old roots can have a reduced profile with no microphone. Start from the saved stock file.
        member(&root, CAM_ORIG, stock);
        member(&root, CAM, b"previous profile");
        for build in ["24B156", "24C69"] {
            let payload = Payload::preflight(&stage, "", "SM-S928B", build).unwrap();
            assert!(payload.stamp.contains(":cam4"));
            assert!(payload.nativemetal && payload.stamp.contains(":nm"));
            member(&root, "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal", b"macho");
            fs::set_permissions(
                root.join("System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"),
                Permissions::from_mode(0o755),
            )
            .unwrap();
            member(&root, NATIVEMETAL_PUBLISH, b"1\n");
            member(&root, STAMP, payload.stamp.replace(":cam4", ":cam3").as_bytes());
            assert!(!payload.current(&root).unwrap());
            member(&root, STAMP, payload.stamp.as_bytes());
            assert!(payload.current(&root).unwrap());
        }
        let updated = stage.join("updated");
        stage_camera_profile(&root, &updated, "SM-S948B", INVENTORY, true, false).unwrap();
        assert_eq!(fs::read(updated.join(CAM)).unwrap(), output);
        assert!(!updated.join(CAM_ORIG).exists());
    }

    #[test]
    fn camera_photo_hires_requires_all_current_manifest_peers() {
        let (stage, _guard) = super::super::tests::fixture();
        let runtime = stage.join("runtime");
        let provider = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
        let peers = [provider.as_str(), "bin/camctl", "bin/oneios-camera", "bin/xnuhost"];
        let marker = camera::CAMERA_PHOTO_HIRES_MARKER.as_bytes();
        for rel in &peers[..3] {
            member(&runtime, rel, marker);
        }
        attest(&stage, &peers[..3]);
        let sums = || fs::read_to_string(stage.join("runtime.sha256")).unwrap();
        assert!(photo_hires_peer_digest(&runtime, &sums()).unwrap().is_none());
        member(&runtime, peers[3], marker);
        attest(&stage, &peers);
        assert!(photo_hires_peer_digest(&runtime, &sums()).unwrap_err().to_string().contains("rebuild"));
        let canonical = [marker, CAMERA_PHOTO_CANONICAL_PROVIDER].concat();
        member(&runtime, &provider, &canonical);
        attest(&stage, &peers);
        assert!(photo_hires_peer_digest(&runtime, &sums()).unwrap_err().to_string().contains("native 48MP"));
        // An old signed provider advertised both sizes in the 24MP row. Its
        // valid manifest does not establish compatibility with the new graph.
        let legacy48 = [marker, CAMERA_PHOTO_CANONICAL_PROVIDER, b"oneios-camera-photo-native48-v1"].concat();
        member(&runtime, &provider, &legacy48);
        attest(&stage, &peers);
        assert!(photo_hires_peer_digest(&runtime, &sums()).unwrap_err().to_string().contains("native 48MP"));
        let native48 = [marker, CAMERA_PHOTO_CANONICAL_PROVIDER, CAMERA_PHOTO_NATIVE48_PROVIDER].concat();
        member(&runtime, &provider, &native48);
        assert!(photo_hires_peer_digest(&runtime, &sums()).is_err());
        attest(&stage, &peers);
        let before = photo_hires_peer_digest(&runtime, &sums()).unwrap().unwrap();
        member(&runtime, peers[2], format!("{} updated", camera::CAMERA_PHOTO_HIRES_MARKER).as_bytes());
        assert!(photo_hires_peer_digest(&runtime, &sums()).is_err());
        attest(&stage, &peers);
        let after = photo_hires_peer_digest(&runtime, &sums()).unwrap().unwrap();
        assert_ne!(before, after);
        let mut build_a = after.clone();
        let mut build_b = after.clone();
        assert!(append_photo_build_property(&mut build_a, "ro.vendor.build.fingerprint", b"vendor/a\n"));
        assert!(append_photo_build_property(&mut build_b, "ro.vendor.build.fingerprint", b"vendor/b\n"));
        assert_ne!(oneios_common::sha256_hex(build_a.as_bytes()), oneios_common::sha256_hex(build_b.as_bytes()));
        assert!(!append_photo_build_property(&mut build_a, "ro.vendor.build.fingerprint", b"\n"));
        assert!(!append_photo_build_property(&mut build_a, "ro.vendor.build.fingerprint", b"invalid build"));

        assert!(same_camera_release(
            &format!("kit{CAMERA_PHOTO_HIRES_STAMP}{before}"),
            &format!("kit{CAMERA_PHOTO_HIRES_STAMP}{after}")
        ));
    }

    #[test]
    fn camera_photo_hires_requires_exact_current_receipt() {
        let both = "oneios-camera-photo-hires-v2 parent_hex=30 members_hex=32,35,36,37 sizes=5712x4284,8160x6120";
        assert_eq!(photo_hires_receipt(both), Some(3));
        assert_eq!(photo_hires_receipt(&both.replace(",8160x6120", "")), Some(1));
        assert_eq!(photo_hires_receipt(&both.replace("5712x4284,", "")), Some(2));
        assert_eq!(photo_hires_receipt("oneios-camera-photo-hires-v2 result=none"), Some(0));
        for invalid in [
            both.replace("oneios-camera-photo-hires-v2", "oneios-camera-photo-hires-v1"),
            both.replace("parent_hex=30", "parent_hex=3230"),
            both.replace("members_hex=32,35,36,37", "members_hex=32,35,36"),
            both.replace("8160x6120", "8064x6048"),
            format!("{both}\n{both}"),
            both.replace("5712x4284,8160x6120", "8160x6120,5712x4284"),
        ] {
            assert_eq!(photo_hires_receipt(&invalid), None);
        }
    }

    #[test]
    fn camera_private_video_uses_exact_static_receipt_never_measurement_or_hardcoded_parent() {
        assert_eq!(private_video_receipt(""), None);
        assert_eq!(private_video_receipt("oneios-camera-private-video-v1 result=none"), Some(0));
        let valid = "oneios-camera-private-video-v1 parent_hex=30 roles=3a mode=3840x2160@60 eligibility=static";
        assert_eq!(private_video_receipt(valid), Some(8));
        assert_eq!(private_video_receipt(&valid.replace("parent_hex=30", "parent_hex=3230")), Some(8));
        let receipt_modes = camera::private_video_receipt_modes();
        let all = receipt_modes
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let row = valid.replace("3840x2160@60", m.as_str());
                if i < 4 {
                    row
                } else {
                    row.replace("eligibility=static", "eligibility=query")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(private_video_receipt(&all), Some(63));
        let fhd24 = valid.replace("3840x2160@60", "1920x1080@24").replace("eligibility=static", "eligibility=query");
        let uhd24 = valid.replace("3840x2160@60", "3840x2160@24").replace("eligibility=static", "eligibility=query");
        assert_eq!(private_video_receipt(&fhd24), Some(16));
        assert_eq!(private_video_receipt(&uhd24), Some(32));
        assert_eq!(private_video_receipt(&fhd24.replace("eligibility=query", "eligibility=static")), None);
        assert_eq!(merge_private24_receipt(valid, &fhd24), Some(24));
        assert_eq!(merge_private24_receipt(valid, &fhd24.replace("parent_hex=30", "parent_hex=31")), None);
        assert_eq!(merge_private24_receipt(valid, "oneios-camera-private-video-v1 result=none"), Some(8));
        assert_eq!(merge_private24_receipt("oneios-camera-private-video-v1 result=none", &fhd24), Some(16));
        let subset = valid.replace("3840x2160@60", "1920x1080@30");
        assert_eq!(private_video_receipt(&subset), Some(1));
        assert_eq!(private_video_receipt(&format!("{valid}\n{subset}")), Some(9));
        assert_eq!(
            private_video_receipt(&format!("{valid}\n{}", subset.replace("parent_hex=30", "parent_hex=31"))),
            None
        );
        for bad in [
            valid.replace("eligibility=static", "eligibility=measured"),
            valid.replace("parent_hex=30", "parent_hex=00"),
            valid.replace("parent_hex=30", "parent_hex=FF"),
            valid.replace("parent_hex=30", "parent_hex=3"),
            valid.replace("roles=3a", "roles=02"),
            valid.replace("mode=3840x2160@60", "mode=1920x1080@120"),
            valid.replace("mode=3840x2160@60", "mode=1920x1080@25"),
            format!("{valid} extra=1"),
            format!("{valid}\n{valid}"),
        ] {
            assert_eq!(private_video_receipt(&bad), None, "{bad}");
        }
        assert!(private_video_requested("SM-S948B", "ikernel-camera-private-video=1\n").unwrap());
        assert!(!private_video_requested("SM-S928B", "ikernel-camera-private-video=1\n").unwrap());
        assert!(private_video_requested("SM-S948B", "").unwrap());
        assert!(!private_video_requested("SM-S928B", "").unwrap());
        assert!(!private_video_requested("SM-S948B", "ikernel-camera-private-video=0\n").unwrap());
        assert!(!private_video_requested(
            "SM-S948B",
            "ikernel-camera-private-video=1\nikernel-camera-private-video=0\n"
        )
        .unwrap());
        let base = format!("digest{S26_ZOOM_PROFILE}24C69{CAMERA_VIDEO_PROBE_STAMP}");
        let enabled = format!("{base}{CAMERA_PRIVATE_VIDEO_STAMP}");
        assert!(same_camera_release(
            &enabled.replace(CAMERA_PRIVATE_VIDEO_STAMP, PREVIOUS_PRIVATE_VIDEO_STAMP),
            &enabled
        ));
        assert!(same_camera_release(
            &format!("{}{CAMERA_PENDING}", enabled.replace(CAMERA_PRIVATE_VIDEO_STAMP, PREVIOUS_PRIVATE_VIDEO_STAMP)),
            &enabled
        ));
        let old_probe = enabled.replace(CAMERA_VIDEO_PROBE_STAMP, ":camera-uhd-probe=v4");
        assert!(same_camera_release(&old_probe, &enabled));
        for private in [CAMERA_PRIVATE_VIDEO_STAMP, PREVIOUS_PRIVATE_VIDEO_STAMP] {
            let pending = format!("{}{CAMERA_PENDING}", old_probe.replace(CAMERA_PRIVATE_VIDEO_STAMP, private));
            assert!(!same_camera_release(&pending, &enabled));
        }
        assert!(same_camera_release(&enabled, &base));
        assert!(same_camera_release(&base, &enabled));
        assert!(same_camera_release(&format!("{base}:uicache"), &format!("{enabled}:uicache")));
        assert!(!same_camera_release(&base, &format!("{enabled}:uicache")));
        assert!(!same_camera_release(&enabled, &base.replace("24C69", "24B156")));
    }

    #[test]
    fn camera_private_timeout_then_success_retries_on_the_same_release() {
        use std::os::unix::process::ExitStatusExt;
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("ikernel-root");
        system_version(&root, "iPhone OS", "27.3", "24C69");
        let marker = camera::CAMERA_PRIVATE_VIDEO_MARKER;
        let provider = [camera::CAMERA_STANDBY_VIDEO_MARKER, marker].join(" ");
        member(&guest, CAMERA_PROVIDER, provider.as_bytes());
        member(&stage, "runtime/bin/camctl", marker.as_bytes());
        attest(&stage, &[&format!("{}/{CAMERA_PROVIDER}", pack::IKERNEL_GUEST), "bin/camctl"]);
        let config = "";
        let payload = Payload::for_root(&stage, config, "SM-S948B", "24C69", &root).unwrap();
        assert!(payload.stamp.contains(CAMERA_PRIVATE_VIDEO_STAMP));
        let release = payload.stamp.clone();
        let explicit = Payload::for_root(&stage, "ikernel-camera-private-video=1", "SM-S948B", "24C69", &root).unwrap();
        assert_eq!(explicit.stamp, release);
        install_metal(&root);
        exec_member(&root, CAMERA_PROVIDER, provider.as_bytes());
        use oneios_fwprep::plistx::{dict, marshal_binary, s, strs};
        let mut devices = strs(&[]);
        devices.as_array_mut().unwrap().extend(
            ["Back Camera", "Front Camera", "Back Ultra Wide Camera", "Back Telephoto Camera", "Back Triple Camera"]
                .into_iter()
                .map(|name| dict([("uniqueName", s(name))])),
        );
        let stock = marshal_binary(&dict([("AVCaptureDevices", devices)])).unwrap();
        member(&root, CAM, &stock);
        let mut inventory = INVENTORY.to_owned();
        for (role, id, parent, equivalent) in
            [("ultrawide", "32", "-", 14), ("tele3", "36", "30", 61), ("tele5", "37", "30", 113)]
        {
            inventory.push_str(&format!("oneios-camera-v1 role={role} id_hex={id} parent_hex={parent} facing=back logical=0 orientation=90 still_w=4000 still_h=3000 min_focus_d=5 equiv35_mm={equivalent} pixel_um=1.4 focal_mm=8 aperture=2.4 videoModes=- fpsRanges=-\n"));
        }
        let manual_sync = |with_provider: bool, expect_ok: bool| {
            use crate::ikernel::{update_script, UpdateItem, PUSH};
            let upload = stage.join("upload");
            fs::create_dir(&upload).unwrap();
            let normal = camera::configure_camera_profile_with_standby_video(
                &stock,
                &camera_lens_map("SM-S948B", CameraLenses::Auto, Some(&inventory)).unwrap(),
                "SM-S948B",
                camera::CameraMicrophone::idroid_pcm(true),
                true,
            )
            .unwrap();
            assert!(camera::s26_movie_profile_current(&normal, false));
            let mut items = Vec::new();
            let mut add = |rel: &str, mode: &'static str, bytes: &[u8]| {
                let local = upload.join(format!("f{}", items.len()));
                fs::write(&local, bytes).unwrap();
                items.push(UpdateItem {
                    local,
                    rel: rel.into(),
                    mode,
                    in_root: true,
                    sha256: oneios_common::sha256_hex(bytes),
                });
            };
            if with_provider {
                add(CAMERA_PROVIDER, "0755", provider.as_bytes());
            }
            add(CAM, "0644", &normal);
            let script = update_script(&items, &[])
                .replace(&format!("{PUSH}-upd"), "$PWD/upload")
                .replace("/data/local/tmp/oneios", "$PWD");
            let output = Command::new("sh")
                .current_dir(&stage)
                .args([
                    "-c",
                    &format!(
                "getprop() {{ echo SM-S948B; }}\npidof() {{ return 1; }}\nchown() {{ :; }}\nsync() {{ :; }}\n{script}"
            ),
                ])
                .output()
                .unwrap();
            if !expect_ok {
                assert!(!output.status.success());
                assert!(String::from_utf8_lossy(&output.stdout).contains("@@REFUSED another V54 preparation"));
                fs::remove_dir_all(&upload).unwrap();
                return;
            }
            assert!(output.status.success(), "{output:?}");
            assert_eq!(fs::read(root.join(CAM)).unwrap(), normal);
        };
        let valid = format!("{marker} parent_hex=30 roles=3a mode=3840x2160@60 eligibility=static");
        let run = |code: i32, response: &str, extra: Option<(i32, &str)>, expected_mask: u8, retry: bool| {
            let payload = Payload::for_root(&stage, config, "SM-S948B", "24C69", &root).unwrap();
            assert_eq!(payload.stamp, release);
            let work = setup_work(&stage);
            let tmp = work.path().join("new");
            let receipt = discover_private_video(extra.is_some(), |command| {
                let (code, response) = match command {
                    "query-private-video" => (code, response),
                    "query-private-video24" => extra.unwrap(),
                    _ => unreachable!(),
                };
                Ok(std::process::Output {
                    status: std::process::ExitStatus::from_raw(code << 8),
                    stdout: response.as_bytes().to_vec(),
                    stderr: Vec::new(),
                })
            });
            let outcome = stage_discovered_camera(receipt, |mask| {
                assert_eq!(mask, expected_mask);
                stage_camera_profile_with_private(&root, &tmp, "SM-S948B", &inventory, true, true, mask)
            });
            let mut changes = Vec::new();
            payload.stage_camera_result(&root, &tmp, &mut changes, true, outcome).unwrap();
            publish(work, &root, &changes, &[]).unwrap();
            let profile = oneios_fwprep::plistx::unmarshal(&fs::read(root.join(CAM)).unwrap()).unwrap();
            let declared = profile.as_dictionary().unwrap().get(camera::CAMERA_PRIVATE_VIDEO_KEY);
            let expected = match expected_mask {
                0 => None,
                8 => Some(strs(&["2160p60"])),
                24 => Some(strs(&["2160p60", "1080p24"])),
                _ => unreachable!(),
            };
            assert_eq!(declared, expected.as_ref());
            let state = payload.installed_guest(&root).unwrap();
            assert!(state.ready(true), "a completed ordinary profile may be used immediately");
            assert_eq!(state.ready(false), !retry);
            assert_eq!(fs::read_to_string(root.join(STAMP)).unwrap().ends_with(CAMERA_PENDING), retry);
        };
        run(124, &valid, None, 0, true); // Ignore even plausible stdout after a timeout.
        run(0, "malformed", None, 0, true);
        let fhd24 = valid.replace("3840x2160@60", "1920x1080@24").replace("eligibility=static", "eligibility=query");
        run(0, &valid, Some((124, &fhd24)), 8, true); // 30/60 receipt survives extended timeout
        run(0, &valid, Some((0, "malformed")), 8, true);
        run(0, &valid, Some((0, &fhd24.replace("parent_hex=30", "parent_hex=31"))), 8, true);
        run(0, &valid, Some((0, &fhd24)), 24, false); // valid query on next prepare
        run(0, &valid, Some((0, "oneios-camera-private-video-v1 result=none")), 8, false); // definitive rejection
        run(0, &valid, None, 8, false);
        assert!(!camera::s26_movie_profile_current(&fs::read(root.join(CAM)).unwrap(), false));
        let stage_lock = fs::File::open(&stage).unwrap();
        stage_lock.try_lock().unwrap(); // same inode and primitive as prepare-v54
        let qualified = fs::read(root.join(CAM)).unwrap();
        manual_sync(true, false);
        assert_eq!(fs::read(root.join(CAM)).unwrap(), qualified);
        assert_eq!(fs::read_to_string(root.join(STAMP)).unwrap(), release);
        drop(stage_lock);
        manual_sync(true, true); // camera-only: even a matching ISP entails an ordinary profile write
        manual_sync(false, true); // a full sync can replace the profile without an explicit provider
        assert_eq!(fs::read_to_string(root.join(STAMP)).unwrap(), format!("{release}{CAMERA_PENDING}"));
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraPending);
        run(0, &valid, None, 8, false);
        assert!(!camera::s26_movie_profile_current(&fs::read(root.join(CAM)).unwrap(), false));
        run(0, &format!("{marker} result=none"), None, 0, false);
        let disabled = Payload::for_root(&stage, "ikernel-camera-private-video=0", "SM-S948B", "24C69", &root).unwrap();
        assert!(!disabled.stamp.contains(CAMERA_PRIVATE_VIDEO_STAMP));
        member(&root, STAMP, disabled.stamp.as_bytes());
        manual_sync(true, true);
        assert_eq!(fs::read_to_string(root.join(STAMP)).unwrap(), disabled.stamp);
        assert!(disabled.installed_guest(&root).unwrap() == InstalledGuest::Current);
        // An existing ordinary-only profile on the same kit must refresh now
        // that the key is absent; explicit off was respected while present.
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        run(0, &valid, None, 8, false);
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Current);
    }

    #[test]
    fn camera_control_caps_extension_is_opt_in_in_one_inventory_and_matching_probe() {
        assert_eq!(camera_control_caps_arg(&b"old camctl: oneios-camera-v1"[..]).unwrap(), None);
        let mut binary = vec![0; 16 * 1024 - 4];
        binary.extend_from_slice(CAMERA_CONTROL_CAPS_MARKER);
        assert_eq!(camera_control_caps_arg(&binary[..]).unwrap(), Some("--control-caps"));
        binary.pop();
        assert_eq!(camera_control_caps_arg(&binary[..]).unwrap(), None);
        struct Broken;
        impl std::io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("reading staged camctl"))
            }
        }
        assert!(camera_control_caps_arg(Broken).is_err());
        assert!(
            super::super::super::CAMERA_INVENTORY.contains(std::str::from_utf8(CAMERA_CONTROL_CAPS_MARKER).unwrap())
        );
        assert!(super::super::super::CAMERA_INVENTORY.contains("set -- --control-caps"));
    }

    #[test]
    fn camera_probe_policy_requires_opt_in_s26u_and_native_camctl_marker() {
        let (stage, _guard) = super::super::tests::fixture();
        let camctl = stage.join("camctl");
        let enabled = "ikernel-camera-video-probe=1\n";
        let disabled = "ikernel-camera-video-probe=0\n";
        assert_eq!(camera_probe_policy("SM-S948B", enabled, &camctl).unwrap(), CameraProbePolicy::EnumerationOnly);
        fs::write(&camctl, b"older-tool").unwrap();
        assert_eq!(camera_probe_policy("SM-S948B", enabled, &camctl).unwrap(), CameraProbePolicy::EnumerationOnly);
        fs::write(&camctl, CAMERA_HAL_VIDEO_PROBE_MARKER).unwrap();
        let policy = camera_probe_policy("SM-S948B", enabled, &camctl).unwrap();
        assert_eq!(policy, CameraProbePolicy::Native);
        assert_eq!(policy.stamp(), Some(CAMERA_VIDEO_PROBE_STAMP));
        assert_eq!(camera_probe_policy("SM-S948B", disabled, &camctl).unwrap(), CameraProbePolicy::Disabled);
        assert_eq!(camera_probe_policy("SM-S948B", "", &camctl).unwrap(), CameraProbePolicy::Disabled);
        let linked_camctl = stage.join("linked-camctl");
        std::os::unix::fs::symlink(&camctl, &linked_camctl).unwrap();
        assert_eq!(
            camera_probe_policy("SM-S948B", enabled, &linked_camctl).unwrap(),
            CameraProbePolicy::EnumerationOnly
        );
        for model in ["SM-S942B", "SM-S947B", "SM-S928B", "treble-gsi"] {
            assert_eq!(camera_probe_policy(model, enabled, &camctl).unwrap(), CameraProbePolicy::Disabled);
        }
    }

    #[test]
    fn camera_probe_launcher_uses_timeout_directly_and_never_opens_an_unverified_stage() {
        let (stage, _guard) = super::super::tests::fixture();
        let toybox = stage.join("toybox");
        fs::write(
            &toybox,
            br#"#!/bin/sh
[ "$1" = timeout ] && [ "$2" = -k ] && [ "$3" = 1 ] && [ "$4" = 17 ] || exit 64
shift 4
exec "$@"
"#,
        )
        .unwrap();
        let camctl = stage.join("camctl with spaces");
        fs::write(&camctl, b"#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
        for file in [&toybox, &camctl] {
            fs::set_permissions(file, Permissions::from_mode(0o700)).unwrap();
        }
        for caps in [None, Some("--control-caps")] {
            let output = run_uhd60_probe(&stage, &toybox, &camctl, caps, "tele5").unwrap();
            assert!(output.status.success());
            let expected = caps
                .into_iter()
                .chain(["--backend", "hal", "--camera", "tele5", "--size", "3840x2160", "--fps", "60", "probe-video"])
                .collect::<Vec<_>>();
            assert_eq!(std::str::from_utf8(&output.stdout).unwrap().lines().collect::<Vec<_>>(), expected);
        }
        // Malformed PID-file state must fail closed, before trying to start toybox or the camera.
        fs::create_dir_all(stage.join("session/xnuhost.pid")).unwrap();
        assert!(run_uhd60_probe(&stage, &toybox, &camctl, None, "wide").unwrap_err().to_string().contains("stopped"));
    }

    const UHD_RECORD_FIELDS: &str = r#"videoModes=[{"width":3840,"height":2160,"minFrameDurationNs":33333333}] fpsRanges=[{"min":30,"max":30},{"min":60,"max":60}]"#;

    fn uhd_probe_record(line: &str) -> String {
        let timestamps = (1u64..=120).map(|frame| (frame * 16_666_666).to_string()).collect::<Vec<_>>().join(",");
        format!(
            r#"{line} measuredVideoModes=[{{"cadencePolicy":"hal-uhd60-v2","fixedRequest":true,"requestedWidth":3840,"requestedHeight":2160,"width":3840,"height":2160,"fps":60,"frameTimestampsNs":[{timestamps}],"missedFrames":0}}]"#
        )
    }

    fn uhd_probe_inventory() -> String {
        INVENTORY.replace("videoModes=- fpsRanges=-", UHD_RECORD_FIELDS)
    }

    #[test]
    fn camera_probe_replaces_only_matching_hal_role_evidence() {
        let inventory = uhd_probe_inventory();
        let wide = inventory.lines().next().unwrap();
        let probe = uhd_probe_record(wide);
        let merged = merge_video_probe_record(&inventory, &probe, "wide").unwrap();
        assert!(merged.contains("role=wide"));
        assert!(merged.contains("measuredVideoModes="));
        assert_eq!(merged.lines().nth(1), inventory.lines().nth(1));
        assert!(merge_video_probe_record(&inventory, &probe, "tele3").is_err());
        for (from, to) in [
            ("id_hex=30", "id_hex=32"),
            ("hal-uhd60-v2", "hal-uhd60-v1"),
            (r#""cadencePolicy":"hal-uhd60-v2","#, ""),
            (r#""fixedRequest":true"#, r#""fixedRequest":false"#),
            (r#""missedFrames":0"#, r#""missedFrames":1"#),
            (r#""fps":60"#, r#""fps":30"#),
            (r#""requestedWidth":3840"#, r#""requestedWidth":1920"#),
            (r#""frameTimestampsNs":[16666666,"#, r#""frameTimestampsNs":[0,"#),
        ] {
            assert!(merge_video_probe_record(&inventory, &probe.replace(from, to), "wide").is_err(), "{from} -> {to}");
        }
        let caps = r#" controlCaps={"autoFocus":true,"manualFocus":false,"manualExposure":false}"#;
        let extended = inventory.replacen('\n', &format!("{caps}\n"), 1);
        assert!(merge_video_probe_record(&extended, &format!("{probe}{caps}"), "wide").is_ok());
        assert!(merge_video_probe_record(&extended, &probe, "wide").is_err());
        let no_native = inventory.replace(UHD_RECORD_FIELDS, "videoModes=- fpsRanges=-");
        assert!(
            merge_video_probe_record(&no_native, &uhd_probe_record(no_native.lines().next().unwrap()), "wide").is_err()
        );
    }

    #[test]
    fn camera_probes_all_present_roles_and_preserves_independent_failures() {
        let mut inventory = uhd_probe_inventory();
        let base = inventory.lines().next().unwrap().to_owned();
        let ultra = base.replace(
            "role=wide id_hex=30 parent_hex=- facing=back logical=1",
            "role=ultrawide id_hex=32 parent_hex=- facing=back logical=0",
        );
        let tele3 = base
            .replace(
                "role=wide id_hex=30 parent_hex=- facing=back logical=1",
                "role=tele3 id_hex=36 parent_hex=30 facing=back logical=0",
            )
            .replace("\"width\":3840,\"height\":2160", "\"width\":3648,\"height\":2052");
        let tele5 = base.replace(
            "role=wide id_hex=30 parent_hex=- facing=back logical=1",
            "role=tele5 id_hex=37 parent_hex=30 facing=back logical=0",
        );
        inventory.push_str(&format!("{ultra}\n{tele3}\n{tele5}\n"));
        let mut attempts = Vec::new();
        let result = measure_uhd60_roles(inventory.clone(), |role| {
            attempts.push(role.to_owned());
            let line = inventory
                .lines()
                .find(|line| line.split_ascii_whitespace().any(|word| word.strip_prefix("role=") == Some(role)))
                .unwrap();
            match role {
                "ultrawide" => Err(anyhow::anyhow!("busy HAL")),
                "front" => Ok(uhd_probe_record(line).replace("\"missedFrames\":0", "\"missedFrames\":1")),
                // Tele3 has no native UHD raster: even a purported measured tuple must be refused.
                _ => Ok(uhd_probe_record(line)),
            }
        });
        assert_eq!(attempts, CAMERA_UHD60_ROLES);
        for (base, output) in inventory.lines().zip(result.lines()) {
            if base.contains("role=wide ") || base.contains("role=tele5 ") {
                assert_eq!(output, uhd_probe_record(base));
            } else {
                assert_eq!(output, base);
            }
        }
        let lenses = oneios_fwprep::camera_inventory::parse_inventory(&result).unwrap();
        assert_eq!(lenses["Back Camera"].measured_video_modes.len(), 1);
        assert!(lenses["Front Camera"].measured_video_modes.is_empty());
        let oneios_fwprep::camera::TelephotoRoute::Shared { five } = &lenses["Back Telephoto Camera"].telephoto else {
            panic!("missing tele5 route");
        };
        assert!(lenses["Back Telephoto Camera"].measured_video_modes.is_empty());
        assert_eq!(five.measured_video_modes.len(), 1);
        let mut partial_roles = Vec::new();
        assert_eq!(
            measure_uhd60_roles(uhd_probe_inventory(), |role| {
                partial_roles.push(role.to_owned());
                Err(anyhow::anyhow!("no measurement"))
            },),
            uhd_probe_inventory()
        );
        assert_eq!(partial_roles, ["wide", "front"]);
    }

    fn check_restored_helper(name: &str, model: &str) {
        for build in ["24B156", "24C69"] {
            let (stage, _guard) = super::super::tests::fixture();
            let guest = legacy_kit(&stage);
            let legacy = Payload::preflight(&stage, "", model, build).unwrap();
            member(&guest, name, b"current");
            let payload = Payload::preflight(&stage, "", model, build).unwrap();
            let root = stage.join("restored");
            fs::create_dir(&root).unwrap();
            member(&root, STAMP, payload.stamp.as_bytes());
            member(&root, NATIVEMETAL_PUBLISH, b"1\n");
            for (src, rel, mode) in &legacy.files {
                member(&root, rel, &fs::read(src).unwrap());
                fs::set_permissions(root.join(rel), Permissions::from_mode(*mode)).unwrap();
            }
            assert!(legacy.current(&root).unwrap());
            assert!(!payload.current(&root).unwrap());
            member(&root, name, b"oldcode");
            let helper = root.join(name);
            fs::set_permissions(&helper, Permissions::from_mode(0o755)).unwrap();
            assert!(!payload.current(&root).unwrap());
            fs::write(&helper, b"current").unwrap();
            fs::set_permissions(&helper, Permissions::from_mode(0o644)).unwrap();
            assert!(!payload.current(&root).unwrap());
            fs::set_permissions(&helper, Permissions::from_mode(0o755)).unwrap();
            assert!(payload.current(&root).unwrap());
            if AUTH_HELPERS.contains(&name) {
                assert!(!legacy.current(&root).unwrap(), "a restored {name} must be removed from a stock kit");
            }
        }
    }

    #[test]
    fn restored_root_with_current_stamp_still_needs_the_matching_vpn_helper() {
        check_restored_helper(pack::IKERNEL_VPN_AUTH, "SM-S928B");
    }

    #[test]
    fn restored_root_with_current_stamp_still_needs_the_matching_boot_guard() {
        check_restored_helper(pack::IKERNEL_BOOT_GUARD, "SM-S731B");
        check_restored_helper(pack::IKERNEL_STATUS_BAR, "SM-A550");
        check_restored_helper(pack::IKERNEL_INSTALLER, "SM-S928B");
    }

    #[test]
    fn restored_root_with_current_stamp_still_needs_the_matching_auth_helpers() {
        for name in AUTH_HELPERS {
            check_restored_helper(name, "SM-S928B");
        }
    }

    #[test]
    fn s26_prepare_refuses_a_different_identity_selected_camera_profile() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.3", "24C69");
        let s26 = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        let other = Payload::preflight(&stage, "", "SM-S928B", "24C69").unwrap();
        let identity = "System/Library/Caches/idroid/identity";
        install_metal(&root);
        exec_member(&root, CAMERA_PROVIDER, &fs::read(guest.join(CAMERA_PROVIDER)).unwrap());
        member(&root, STAMP, s26.stamp.as_bytes());
        let profile = valid_profile();
        member(&root, CAM, &profile);
        member(&root, &CAM.replace("/V54/", "/V68/"), STOCK_PROFILE);
        assert!(s26.current(&root).unwrap());
        for selector in [b"target_type=V68\n".as_slice(), b"board=v68ap\n"] {
            member(&root, identity, selector);
            assert!(s26.current(&root).unwrap_err().to_string().contains("profile selection differs"));
            assert!(!other.current(&root).unwrap());
            assert_eq!(fs::read(root.join(CAM)).unwrap(), profile);
            assert_eq!(fs::read(root.join(identity)).unwrap(), selector);
        }
        // An ordinary V54 identity can still use the current profile.
        member(&root, identity, b"target_type=V54AP\n");
        assert!(s26.current(&root).unwrap());
        fs::remove_file(root.join(identity)).unwrap();
        assert!(s26.current(&root).unwrap());
        fs::remove_file(root.join(CAM)).unwrap();
        assert!(!s26.current(&root).unwrap(), "a missing V54 profile remains repairable");
    }

    #[test]
    fn s26_zoom_refresh_retries_only_the_profile_after_a_busy_hal() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        member(&guest, pack::IKERNEL_CAMERA_ZOOM, b"camera zoom shim");
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.2.1", "24B156");
        attest_zoom(&stage);
        let payload = Payload::for_root(&stage, "", "SM-S948B", "24B156", &root).unwrap();
        let unaffected = Payload::preflight(&stage, "", "SM-S928B", "24B156").unwrap();
        assert!(!unaffected.stamp.contains(S26_ZOOM_PROFILE));
        assert!(payload.stamp.contains(S26_ZOOM_PROFILE));
        install_metal(&root);
        member(&root, CAM, &valid_profile());
        member(&root, CAM_ORIG, b"saved stock");
        let shim = pack::IKERNEL_CAMERA_ZOOM;
        exec_member(&root, shim, b"camera zoom shim");
        exec_member(&root, CAMERA_PROVIDER, b"guest");
        // Same runtime digest, pre-zoom fwprep. Also stale after this switch's prepare gate.
        member(&root, STAMP, unaffected.stamp.as_bytes());
        assert!(!payload.installed_guest(&root).unwrap().ready(true));

        let work = setup_work(&stage);
        let tmp = work.path().join("new");
        member(&tmp, CAM, b"incomplete");
        member(&tmp, CAM_ORIG, b"incomplete original");
        let mut changes = Vec::new();
        assert!(payload
            .stage_camera_result(&root, &tmp, &mut changes, false, Err(anyhow::anyhow!("busy HAL")))
            .is_err());
        assert!(changes.is_empty() && !tmp.join(STAMP).exists());
        // A profile-only migration from a compatible earlier stamp may defer a
        // failed HAL refresh, but only if the installed profile/provider match.
        member(&root, STAMP, payload.stamp.replace(S26_ZOOM_PROFILE, ":s26-zoom-v7=").as_bytes());
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&root, CAM, b"<plist version=\"1.0\"><dict/></plist>");
        assert!(payload
            .stage_camera_result(&root, &tmp, &mut changes, true, Err(anyhow::anyhow!("busy HAL")))
            .is_err());
        assert!(changes.is_empty() && !tmp.join(STAMP).exists());
        member(&root, CAM, &valid_profile());
        member(&root, CAMERA_PROVIDER, b"different provider");
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        assert!(payload
            .stage_camera_result(&root, &tmp, &mut changes, true, Err(anyhow::anyhow!("busy HAL")))
            .is_err());
        assert!(changes.is_empty() && !tmp.join(STAMP).exists());
        member(&root, CAMERA_PROVIDER, b"guest");
        payload.stage_camera_result(&root, &tmp, &mut changes, true, Err(anyhow::anyhow!("busy HAL"))).unwrap();
        assert_eq!(changes, [(STAMP, 0o600)]);
        publish(work, &root, &changes, &[]).unwrap();
        assert_eq!(fs::read(root.join(CAM)).unwrap(), valid_profile());
        assert_eq!(fs::read(root.join(CAM_ORIG)).unwrap(), b"saved stock");
        let pending = payload.installed_guest(&root).unwrap();
        assert!(pending == InstalledGuest::CameraPending);
        assert!(pending.ready(true), "do not refuse the same takeover on the second --check");
        assert!(!pending.ready(false), "retry on the next invocation");
        let pending_stamp = fs::read_to_string(root.join(STAMP)).unwrap();
        let next = stage.join("next-root");
        system_version(&next, "iPhone OS", "27.3", "24C69");
        let next_build = Payload::for_root(&stage, "", "SM-S948B", "24C69", &next).unwrap();
        assert!(next_build.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        assert_ne!(next_build.stamp, payload.stamp);
        member(&root, STAMP, format!("other-release{CAMERA_PENDING}").as_bytes());
        assert!(!payload.installed_guest(&root).unwrap().ready(true));
        member(&root, STAMP, pending_stamp.as_bytes());
        member(&root, CAM, STOCK_PROFILE);
        assert!(
            !payload.installed_guest(&root).unwrap().ready(true),
            "pending cannot certify a restored stock profile"
        );
        member(&root, CAM, &valid_profile());
        member(&root, CAMERA_PROVIDER, b"changed");
        assert!(!payload.installed_guest(&root).unwrap().ready(true), "pending cannot certify a replaced provider");
        member(&root, CAMERA_PROVIDER, b"guest");
        member(&root, shim, b"bad zoom payload");
        assert!(!payload.installed_guest(&root).unwrap().ready(true), "pending must not waive guest checks");
        member(&root, shim, b"camera zoom shim");

        let retry = setup_work(&stage);
        let tmp = retry.path().join("new");
        member(&tmp, CAM, &valid_profile());
        let mut changes = Vec::new();
        payload.stage_camera_result(&root, &tmp, &mut changes, true, Ok(PreparedCamera::Complete)).unwrap();
        assert_eq!(changes, [(CAM, 0o644), (STAMP, 0o600)]);
        publish(retry, &root, &changes, &[]).unwrap();
        assert!(payload.installed_guest(&root).unwrap().ready(false));
        assert_eq!(fs::read(root.join(CAM)).unwrap(), valid_profile());
        assert_eq!(fs::read(root.join(CAM_ORIG)).unwrap(), b"saved stock");
        assert_eq!(fs::read_to_string(root.join(STAMP)).unwrap(), payload.stamp);
        assert!(payload.stamp.contains(S26_ZOOM_PROFILE));
    }

    fn system_version(root: &Path, platform: &str, version: &str, build: &str) {
        use oneios_fwprep::plistx::{dict, marshal_xml, s};
        fs::create_dir_all(root).unwrap();
        member(
            root,
            SYSTEM_VERSION,
            &marshal_xml(&dict([
                ("ProductName", s(platform)),
                ("ProductVersion", s(version)),
                ("ProductBuildVersion", s(build)),
            ]))
            .unwrap(),
        );
    }

    #[test]
    fn retired_fhd25_config_and_v7_profile_migrate_without_replacing_data() {
        use oneios_fwprep::plistx::{b, marshal_binary, unmarshal};
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.3", "24C69");
        // New ISP has no PAL marker. An existing flag must not block preflight.
        let provider = camera::CAMERA_STANDBY_VIDEO_MARKER.as_bytes();
        member(&guest, CAMERA_PROVIDER, provider);
        let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
        attest(&stage, &[&rel]);
        let config = "ikernel-camera-fhd25-alias=1\n";
        let payload = Payload::for_root(&stage, config, "SM-S948B", "24C69", &root).unwrap();
        let disabled = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert_eq!(payload.stamp, disabled.stamp);
        assert!(!payload.stamp.ends_with(CAMERA_FHD25_ALIAS_STAMP));
        assert!(Payload::preflight(&stage, config, "SM-S948B", "24C69").is_ok());
        install_metal(&root);
        exec_member(&root, CAMERA_PROVIDER, provider);
        member(&root, CAM_ORIG, STOCK_PROFILE);
        member(&root, "private/var/mobile/keep", b"unchanged");
        let mut prior = unmarshal(&valid_profile()).unwrap();
        let first =
            &mut prior.as_dictionary_mut().unwrap().get_mut("AVCaptureDevices").unwrap().as_array_mut().unwrap()[0];
        first.as_dictionary_mut().unwrap().insert(camera::CAMERA_FHD25_ALIAS_KEY.into(), b(true));
        let prior = marshal_binary(&prior).unwrap();
        member(&root, CAM, &prior);
        for stamp in [
            format!("{}{}", payload.stamp.replace(S26_ZOOM_PROFILE, ":s26-zoom-v7="), CAMERA_FHD25_ALIAS_STAMP),
            payload.stamp.clone(),
            format!("{}{}", payload.stamp, CAMERA_PENDING),
        ] {
            member(&root, STAMP, stamp.as_bytes());
            assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        }
        let work = setup_work(&stage);
        let tmp = work.path().join("new");
        let mut changes = Vec::new();
        assert!(payload
            .stage_camera_result(&root, &tmp, &mut changes, true, Err(anyhow::anyhow!("busy HAL")))
            .is_err());
        assert!(changes.is_empty() && !tmp.join(STAMP).exists());
        stage_camera_profile(&root, &tmp, "SM-S948B", INVENTORY, false, true).unwrap();
        payload.stage_camera_result(&root, &tmp, &mut changes, true, Ok(PreparedCamera::Complete)).unwrap();
        assert_eq!(changes, [(CAM, 0o644), (STAMP, 0o600)]);
        publish(work, &root, &changes, &[]).unwrap();
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Current);
        assert_eq!(fs::read(root.join(CAM_ORIG)).unwrap(), STOCK_PROFILE);
        assert_eq!(fs::read(root.join("private/var/mobile/keep")).unwrap(), b"unchanged");
        // Current stamp with restored stock or absent profile must not certify it.
        member(&root, CAM, STOCK_PROFILE);
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        fs::remove_file(root.join(CAM)).unwrap();
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&root, CAMERA_PROVIDER, b"old incompatible");
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Stale);
    }

    #[test]
    fn strict_camera_requires_matching_provider_and_physical_profile() {
        use oneios_fwprep::plistx::{b, marshal_binary, unmarshal};
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.3", "24C69");
        let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
        member(&stage, "runtime/bin/xnuhost", CAMERA_STRICT_HOST);
        attest(&stage, &["bin/xnuhost", &rel]);
        let preflight = |model| Payload::preflight(&stage, "", model, "24C69");
        assert!(preflight("SM-S948B").err().unwrap().to_string().contains("matching guest ISP"));
        assert!(preflight("SM-S928B").is_ok(), "other models retain their protocol");
        member(&guest, CAMERA_PROVIDER, CAMERA_STRICT_PROVIDER);
        assert!(preflight("SM-S948B").is_err(), "marker alone cannot attest a changed ISP");
        attest(&stage, &["bin/xnuhost", &rel]);
        let payload = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(payload.camera_strict && !payload.camera_standby);
        assert!(!payload.stamp.contains(CAMERA_PHOTO_HIRES_STAMP));
        install_metal(&root);
        member(&root, STAMP, payload.stamp.as_bytes());
        let profile = valid_profile();
        member(&root, CAM, &profile);
        exec_member(&root, CAMERA_PROVIDER, CAMERA_STRICT_PROVIDER);
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Current);
        // A restored or hand-edited profile can otherwise keep a valid stamp
        // and movie inventory while sending a legacy start on either port.
        for index in 0..2 {
            for marker in [None, Some(b(false))] {
                let mut stale = unmarshal(&profile).unwrap();
                let device = &mut stale
                    .as_dictionary_mut()
                    .unwrap()
                    .get_mut("AVCaptureDevices")
                    .unwrap()
                    .as_array_mut()
                    .unwrap()[index];
                let device = device.as_dictionary_mut().unwrap();
                device.remove("iDroidSeparateVideoTransport");
                if let Some(marker) = marker {
                    device.insert("iDroidSeparateVideoTransport".into(), marker);
                }
                member(&root, CAM, &marshal_binary(&stale).unwrap());
                assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
                let mut changes = Vec::new();
                assert!(payload
                    .stage_camera_result(
                        &root,
                        &stage.join("tmp"),
                        &mut changes,
                        true,
                        Err(anyhow::anyhow!("busy HAL"))
                    )
                    .is_err());
                assert!(changes.is_empty());
            }
        }
        member(&root, CAM, &profile);
        let mut old = CAMERA_STRICT_PROVIDER.to_vec();
        old[0] ^= 1;
        exec_member(&root, CAMERA_PROVIDER, &old);
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Stale);
    }

    // Attest only the stated files, never silently include a deliberately orphaned kit member.
    fn attest(stage: &Path, paths: &[&str]) {
        let mut sums = String::new();
        for rel in paths {
            let digest = oneios_common::sha256_file(stage.join("runtime").join(rel)).unwrap().1;
            sums.push_str(&format!("{digest}  {rel}\n"));
        }
        fs::write(stage.join("runtime.sha256"), sums).unwrap();
    }

    fn attest_zoom(stage: &Path) {
        attest(stage, &[&format!("{}/{}", pack::IKERNEL_GUEST, pack::IKERNEL_CAMERA_ZOOM)]);
    }

    #[test]
    fn standby_profile_requires_verified_matching_provider_and_safe_downgrade() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.3", "24C69");
        let provider = camera::CAMERA_STANDBY_VIDEO_MARKER.as_bytes();
        member(&guest, CAMERA_PROVIDER, provider);
        let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
        attest(&stage, &[&rel]);
        let payload = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(payload.camera_standby);
        assert!(!Payload::for_root(&stage, "", "SM-S928B", "24C69", &root).unwrap().camera_standby);
        install_metal(&root);
        let old_stamp = payload.stamp.replace(S26_ZOOM_PROFILE, ":s26-zoom-v5=");
        member(&root, STAMP, old_stamp.as_bytes());
        exec_member(&root, CAMERA_PROVIDER, b"legacy provider");
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        member(&root, CAMERA_PROVIDER, provider);
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&root, STAMP, payload.stamp.as_bytes());
        member(&root, CAM, &valid_profile());
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Current);
        // Exercise the command users actually use, not a hand-edited fixture string.
        let config_path = stage.join("xnuhost.conf");
        #[derive(clap::Parser)]
        struct Conf {
            #[command(subcommand)]
            command: oneios_conf::Command,
        }
        let set_probe = |value: &str| {
            use clap::Parser;
            let pair = format!("ikernel-camera-video-probe={value}");
            let cli = Conf::try_parse_from(["conf", "set", config_path.to_str().unwrap(), &pair]).unwrap();
            oneios_conf::main(cli.command)
        };
        assert_eq!(set_probe("1"), 0);
        assert_eq!(set_probe("2"), 1);
        let config = fs::read_to_string(&config_path).unwrap();
        member(&stage, "runtime/bin/camctl", CAMERA_HAL_VIDEO_PROBE_MARKER);
        let probe = Payload::for_root(&stage, &config, "SM-S948B", "24C69", &root).unwrap();
        assert!(probe.stamp.ends_with(CAMERA_VIDEO_PROBE_STAMP));
        for old in LEGACY_CAMERA_VIDEO_PROBE_STAMPS {
            let old_probe_stamp = probe.stamp.replace(CAMERA_VIDEO_PROBE_STAMP, old);
            member(&root, STAMP, old_probe_stamp.as_bytes());
            assert!(probe.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
            assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
            member(&root, STAMP, format!("{old_probe_stamp}{CAMERA_PENDING}").as_bytes());
            assert!(probe.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        }
        member(&root, STAMP, probe.stamp.as_bytes());
        assert!(probe.installed_guest(&root).unwrap() == InstalledGuest::Current);
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&guest, CAMERA_PROVIDER, &[provider, b"corrupt"].concat());
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).is_err());

        member(&guest, CAMERA_PROVIDER, b"old");
        attest(&stage, &[&rel]);
        let old = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(!old.camera_standby);
        let tmp = stage.join("camera-downgrade");
        fs::create_dir(&tmp).unwrap();
        let mut standby_profile = oneios_fwprep::plistx::unmarshal(&valid_profile()).unwrap();
        standby_profile
            .as_dictionary_mut()
            .unwrap()
            .insert("iDroidStandbyVideoModes".into(), oneios_fwprep::plistx::dict([]));
        member(&root, CAM, &oneios_fwprep::plistx::marshal_binary(&standby_profile).unwrap());
        member(&root, STAMP, old.stamp.as_bytes());
        member(&root, CAMERA_PROVIDER, b"legacy");
        assert!(old.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        member(&root, CAMERA_PROVIDER, provider);
        assert!(old.installed_guest(&root).unwrap() == InstalledGuest::Current, "compatible manual override");
        let mut changes = Vec::new();
        assert!(old.stage_camera_result(&root, &tmp, &mut changes, true, Err(anyhow::anyhow!("busy HAL"))).is_err());
        assert!(changes.is_empty());
        assert_eq!(fs::read(root.join(CAMERA_PROVIDER)).unwrap(), provider);
        assert!(!tmp.join(STAMP).exists());
        // The earlier payload still points to the staged path, which now has
        // the downgrade bytes. Do not certify that mixed kit either.
        assert!(payload
            .stage_camera_result(&root, &tmp, &mut changes, true, Err(anyhow::anyhow!("busy HAL")))
            .is_err());
        assert!(changes.is_empty() && !tmp.join(STAMP).exists());
        // Restore the matching staged kit before exercising profile-only retry.
        member(&guest, CAMERA_PROVIDER, provider);
        attest(&stage, &[&rel]);
        let payload = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        member(&root, STAMP, payload.stamp.as_bytes());
        // A compatible, matching provider can keep the old exact profile pending.
        payload.stage_camera_result(&root, &tmp, &mut changes, true, Err(anyhow::anyhow!("busy HAL"))).unwrap();
        assert_eq!(changes, [(STAMP, 0o600)]);
        assert!(fs::read_to_string(tmp.join(STAMP)).unwrap().ends_with(CAMERA_PENDING));
    }

    #[test]
    fn camera_ui_requires_real_ios27_system_version_and_verified_s26_kit() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("root");
        let shim = pack::IKERNEL_CAMERA_ZOOM;
        let mut binary = vec![0; 16 * 1024 - 5];
        binary.extend_from_slice(ZOOM_V27_MARKER);
        member(&guest, shim, &binary);
        attest_zoom(&stage);
        for (build, version) in [("24A1", "27"), ("24A1", "27.0"), ("24C69", "27.3"), ("99Z99", "27.99.1")] {
            system_version(&root, "iPhone OS", version, build);
            let selected = Payload::for_root(&stage, "", "SM-S948B", build, &root).unwrap();
            assert!(
                selected.camera_zoom
                    && selected.stamp.contains(":camera-ui=v27.1")
                    && selected.files.iter().any(|(_, rel, _)| rel == shim)
            );
            assert!(!Payload::for_root(&stage, "", "SM-S928B", build, &root).unwrap().camera_zoom);
            assert!(!Payload::preflight(&stage, "", "SM-S948B", build).unwrap().camera_zoom);
        }
        // An older attested shim still handles zoom, but never claim the PAL feature from the host tool alone.
        binary.extend_from_slice(MOVIE_PICKER_MARKER);
        member(&guest, shim, &binary);
        attest_zoom(&stage);
        system_version(&root, "iPhone OS", "27.3", "24C69");
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap().stamp.contains(":camera-ui=v27.2"));
        // An orphan movie-mode marker without the earlier UHD60 hooks does
        // not promote an otherwise valid PAL kit.
        let mut incomplete = binary.clone();
        incomplete.extend_from_slice(MOVIE_MODES_MARKER);
        member(&guest, shim, &incomplete);
        attest_zoom(&stage);
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap().stamp.contains(":camera-ui=v27.2"));
        for (marker, stamp) in [
            (UHD60_VETO_MARKER, ":camera-ui=v27.3"),
            (MOVIE_MODES_MARKER, ":camera-ui=v27.4"),
            (NORMAL_MOVIE_30_60_MARKER, ":camera-ui=v27.5"),
        ] {
            binary.extend_from_slice(marker);
            member(&guest, shim, &binary);
            // Even a known marker cannot promote a payload before its manifest attestation.
            assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).is_err(), "{stamp}");
            attest_zoom(&stage);
            assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap().stamp.contains(stamp));
        }
        // The new shim has no negative hooks or predecessor markers.
        member(&guest, shim, STOCK_MOVIE_PICKER_MARKER);
        attest_zoom(&stage);
        assert!(
            staged_camera_ui(&stage.join("runtime"), &fs::read_to_string(stage.join("runtime.sha256")).unwrap())
                .unwrap()
                == StagedCameraUi::Legacy
        );
        binary = [ZOOM_V27_MARKER, STOCK_MOVIE_PICKER_MARKER].concat();
        member(&guest, shim, &binary);
        attest_zoom(&stage);
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap().stamp.contains(":camera-ui=v27.6"));
        assert!(!Payload::for_root(&stage, "", "SM-S942B", "24C69", &root).unwrap().camera_zoom);
        for (platform, version) in [
            ("macOS", "27.3"),
            ("", "27"),
            ("iPhone OS", "26.9"),
            ("iPhone OS", "28.0"),
            ("iOS", "27future"),
            ("iOS", "27."),
            ("iPhone OS", "27.3a"),
            ("iPhone OS", "27.3.1.4"),
            ("iPhone OS", ""),
            ("iPhone OS", "270"),
        ] {
            system_version(&root, platform, version, "24C69");
            assert!(
                !Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap().camera_zoom,
                "{platform}/{version}"
            );
        }
        system_version(&root, "iPhone OS", "27.3", "24C69");
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24B156", &root).is_err());
        let selected = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        install_metal(&root);
        member(&root, STAMP, selected.stamp.as_bytes());
        assert!(!selected.current(&root).unwrap(), "stamp without shim is stale");
        exec_member(&root, shim, &binary);
        member(&root, CAM, &valid_profile());
        exec_member(&root, CAMERA_PROVIDER, b"guest");
        assert!(selected.current(&root).unwrap());
        // All installed files and the current profile match. An older adapter
        // policy stamp alone must require the full verified shim installation.
        for old in [":camera-ui=v27.2", ":camera-ui=v27.3", ":camera-ui=v27.4", ":camera-ui=v27.5"] {
            member(&root, STAMP, selected.stamp.replace(":camera-ui=v27.6", old).as_bytes());
            assert!(selected.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        }
        member(&root, STAMP, selected.stamp.as_bytes());
        // Same build, same runtime, same shim bytes: a tool-only upgrade must
        // still regenerate the prior profile, including its nested capabilities.
        for old in [":s26-zoom-v1=", ":s26-zoom-v2="] {
            let old_profile = selected.stamp.replace(S26_ZOOM_PROFILE, old);
            member(&root, STAMP, old_profile.as_bytes());
            assert!(selected.installed_guest(&root).unwrap() == InstalledGuest::Stale, "{old} needs full preparation");
        }
        assert!(selected.stamp.contains(S26_ZOOM_PROFILE));
        for old in PREVIOUS_S26_ZOOM_PROFILES {
            member(&root, STAMP, selected.stamp.replace(S26_ZOOM_PROFILE, old).as_bytes());
            let state = selected.installed_guest(&root).unwrap();
            assert!(state == InstalledGuest::CameraProfileStale);
            assert!(!state.ready(false) && !state.ready(true));
        }
        let previous_profile = selected.stamp.replace(S26_ZOOM_PROFILE, ":s26-zoom-v4=");
        member(&root, STAMP, format!("{previous_profile}{CAMERA_PENDING}").as_bytes());
        assert!(selected.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        member(&root, STAMP, format!("{previous_profile}:different-release").as_bytes());
        assert!(selected.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        member(&root, STAMP, selected.stamp.as_bytes());
        binary[0] = 0xff;
        member(&root, shim, &binary);
        assert!(!selected.current(&root).unwrap(), "same-size wrong shim is stale");
        member(&root, STAMP, previous_profile.as_bytes());
        assert!(
            selected.installed_guest(&root).unwrap() == InstalledGuest::Stale,
            "old profile match must not waive guest checks"
        );
        member(&guest, shim, &binary);
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).is_err(), "corrupt declared file");
        fs::remove_file(guest.join(shim)).unwrap();
        assert!(Payload::preflight(&stage, "", "SM-S948B", "24C69").is_err(), "missing declared file");
        assert!(!Payload::for_root(&stage, "", "SM-S928B", "24C69", &root).unwrap().camera_zoom);
    }

    #[test]
    fn legacy_kit_does_not_block_boot_or_stamp_a_newer_guest_as_zoom_capable() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.3", "24C69");
        let off = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(!off.camera_zoom && off.stamp.contains(":camera-ui=unavailable"));
        member(&guest, pack::IKERNEL_CAMERA_ZOOM, b"legacy binary");
        let orphan = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(!orphan.camera_zoom && orphan.stamp.contains(":camera-ui=unavailable"));
        attest_zoom(&stage);
        let old = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(!old.camera_zoom && !old.files.iter().any(|(_, rel, _)| rel == pack::IKERNEL_CAMERA_ZOOM));
        system_version(&root, "iPhone OS", "27.2.1", "24B156");
        let legacy = Payload::for_root(&stage, "", "SM-S948B", "24B156", &root).unwrap();
        assert!(legacy.camera_zoom && legacy.stamp.contains(":camera-ui=legacy"));
        fs::remove_file(stage.join("runtime.sha256")).unwrap();
        let synthesized = Payload::for_root(&stage, "", "SM-S948B", "24B156", &root).unwrap();
        assert!(synthesized.synthesized_sums && !synthesized.camera_zoom);
        assert!(synthesized.stamp.contains(":camera-ui=unavailable"));
    }

    #[test]
    fn removing_old_zoom_rolls_back_with_guest_updates() {
        let (stage, _guard) = super::super::tests::fixture();
        let root = stage.join("root");
        fs::create_dir(&root).unwrap();
        let shim = pack::IKERNEL_CAMERA_ZOOM;
        member(&root, shim, b"old UI");
        let work = setup_work(&stage);
        assert!(publish(work, &root, &[(STAMP, 0o600)], &[LEGACY_CELL_DATA, shim]).is_err()); // missing staged stamp
        assert_eq!(fs::read(root.join(shim)).unwrap(), b"old UI");
        let work = setup_work(&stage);
        member(&work.path().join("new"), STAMP, b"off");
        publish(work, &root, &[(STAMP, 0o600)], &[LEGACY_CELL_DATA, shim]).unwrap();
        assert!(!root.join(shim).exists());
        assert_eq!(fs::read(root.join(STAMP)).unwrap(), b"off");
    }

    #[test]
    fn nativemetal_bundle_is_mandatory_and_must_be_verified_unixnu_matching_build() {
        let (stage, _guard) = super::super::tests::fixture();
        legacy_kit(&stage);

        // Verified UniXNU-NativeMetal bundle for 24B156 is staged alongside reims-graphics.bundle.
        let matched = Payload::preflight(&stage, "", "SM-S928B", "24B156").unwrap();
        assert!(matched.nativemetal);
        assert!(matched.stamp.contains(":nm"));
        assert!(matched
            .files
            .iter()
            .any(|(_, rel, mode)| rel == "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"
                && *mode == 0o755));

        // Missing build target is refused.
        assert!(Payload::preflight(&stage, "", "SM-S928B", "24A446").is_err());

        // Legacy metal2vulkan NativeAdrenoMetal.bundle is refused (never installed as NativeMetal).
        member(
            &stage,
            "runtime/lib/guest/NativeAdrenoMetal.build.json",
            br#"{"sources":{"metal2vulkan":"abc","NativeMetal":"def"}}"#,
        );
        assert!(Payload::preflight(&stage, "", "SM-S928B", "24B156").is_err());

        // Missing NativeAdrenoMetal.bundle altogether is refused.
        fs::remove_dir_all(stage.join("runtime/lib/guest/NativeAdrenoMetal.bundle")).unwrap();
        assert!(Payload::preflight(&stage, "", "SM-S928B", "24B156").is_err());
    }

    #[test]
    fn companion_upgrade_refuses_legacy_kit_if_app_would_be_lost() {
        let (stage, _guard) = super::super::tests::fixture();
        let old = stage.join("old");
        fs::create_dir(&old).unwrap();
        let guest = legacy_kit(&stage);
        let payload = Payload::preflight(&stage, "", "SM-S928B", "24B156").unwrap();
        assert!(payload.require_companion(&stage).is_err());
        payload.check_upgrade_kit(&stage, &old).unwrap();
        companion(&old);
        assert!(payload.check_upgrade_kit(&stage, &old).is_err());
        assert!(payload.verify_migrated_companion(&stage, &old, &stage.join("new")).is_err());
        member(&guest, "Applications/OneiOS.app/OneiOS", b"incomplete");
        assert!(Payload::preflight(&stage, "", "SM-S928B", "24B156").is_err());
        assert_eq!(fs::read(old.join("Applications/OneiOS.app/OneiOS")).unwrap(), b"guest");
    }

    #[test]
    fn companion_publication_requires_all_four_verified_members_and_original_runtime() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let old = stage.join("old");
        let root = stage.join("new");
        fs::create_dir(&root).unwrap();
        let mut sums = String::new();
        for (rel, mode) in pack::IKERNEL_APP_FILES {
            let dest = pack::ikernel_guest_destination(rel);
            member(&guest, rel, rel.as_bytes());
            member(&root, dest, rel.as_bytes());
            fs::set_permissions(root.join(dest), Permissions::from_mode(mode)).unwrap();
            let hash = oneios_common::sha256_hex(rel.as_bytes());
            sums.push_str(&format!("{hash}  {}/{rel}\n", pack::IKERNEL_GUEST));
        }
        fs::write(stage.join("runtime.sha256"), &sums).unwrap();
        let payload = Payload::preflight(&stage, "", "SM-S928B", "24B156").unwrap();
        // A matching digest alone cannot make this fake executable a signed app.
        assert!(payload.require_companion(&stage).is_err());
        let check = || payload.verify_migrated_companion(&stage, &old, &root);
        check().unwrap();
        for (rel, mode) in pack::IKERNEL_APP_FILES {
            let file = root.join(pack::ikernel_guest_destination(rel));
            fs::write(&file, vec![0; rel.len()]).unwrap();
            assert!(check().is_err(), "same-size change accepted for {rel}");
            fs::write(&file, rel.as_bytes()).unwrap();
            fs::set_permissions(&file, Permissions::from_mode(mode ^ 0o111)).unwrap();
            assert!(check().is_err());
            fs::set_permissions(&file, Permissions::from_mode(mode)).unwrap();
        }
        check().unwrap();
        fs::write(stage.join("runtime.sha256"), format!("{sums}\n")).unwrap();
        assert!(check().unwrap_err().to_string().contains("runtime changed"));
    }

    #[test]
    fn companion_uses_transport_names_for_checksums_and_uikit_names_on_disk() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let legacy = Payload::preflight(&stage, "", "SM-S928B", "24B156").unwrap();
        for (rel, _) in pack::IKERNEL_APP_FILES {
            member(&guest, rel, b"guest");
        }
        let payload = Payload::preflight(&stage, "", "SM-S928B", "24B156").unwrap();
        assert_eq!(payload.files.len(), legacy.files.len() + 4);
        let root = stage.join("root");
        fs::create_dir(&root).unwrap();
        member(&root, STAMP, payload.stamp.as_bytes());
        install_metal(&root);
        assert!(legacy.current(&root).unwrap());
        assert!(!payload.current(&root).unwrap());
        for (rel, mode) in pack::IKERNEL_APP_FILES {
            let dest = pack::ikernel_guest_destination(rel);
            member(&root, dest, b"guest");
            fs::set_permissions(root.join(dest), Permissions::from_mode(mode)).unwrap();
        }
        assert!(payload.current(&root).unwrap());
        fs::remove_file(root.join("Applications/OneiOS.app/AppIcon60x60@3x.png")).unwrap();
        assert!(!payload.current(&root).unwrap());
        for scale in [2, 3] {
            let src = guest.join(format!("Applications/OneiOS.app/AppIcon60x60-{scale}x.png"));
            let dst = format!("Applications/OneiOS.app/AppIcon60x60@{scale}x.png");
            assert!(payload.files.contains(&(src, dst, 0o644)));
        }
    }

    const LS: &str =
        "private/var/mobile/Containers/Data/InternalDaemon/ls/Library/Caches/com.apple.LaunchServices-1.csstore";

    #[test]
    fn companion_migration_registers_only_the_new_copy_and_keeps_mobile_metadata() {
        use oneios_fwprep::plistx::{dict, marshal_binary, strs};
        let (stage, _guard) = super::super::tests::fixture();
        let work = setup_work(&stage);
        let old = stage.join("old");
        let root = work.path().join("root");
        let mut pages = strs(&[]);
        pages.as_array_mut().unwrap().push(strs(&["com.apple.Preferences"]));
        let raw = marshal_binary(&dict([("iconLists", pages)])).unwrap();
        for dir in [&old, &root] {
            fs::create_dir(dir).unwrap();
            member(dir, LS, b"old");
            for rel in ICON_STATES {
                member(dir, rel, &raw);
                fs::set_permissions(dir.join(rel), Permissions::from_mode(0o640)).unwrap();
            }
        }
        companion(&root);
        register_migrated_companion(&old, &root, work.path()).unwrap();
        assert!(old.join(LS).is_file());
        assert!(!root.join(LS).exists());
        let pinned = pin_bundle_in_icon_state(&raw, ONEIOS_APP_BUNDLE_ID).unwrap();
        assert_ne!(pinned, raw);
        for rel in ICON_STATES {
            assert_eq!(fs::read(old.join(rel)).unwrap(), raw);
            assert_eq!(fs::read(root.join(rel)).unwrap(), pinned);
            assert_eq!(fs::metadata(root.join(rel)).unwrap().permissions().mode() & 0o777, 0o640);
        }
    }

    #[test]
    fn companion_refresh_respects_hidden_icons_and_only_invalidates_changed_bundles() {
        let (stage, _guard) = super::super::tests::fixture();
        let work = setup_work(&stage);
        let tmp = work.path().join("new");
        let root = stage.join("root");
        fs::create_dir(&root).unwrap();
        member(&root, LS, b"old");
        member(&root, ICON_STATES[0], br#"<plist><dict><key>iconLists</key><array><array/></array></dict></plist>"#);
        companion(&root);
        assert!(companion_registration(&root, &tmp, &root, &tmp).unwrap().is_empty());
        assert!(root.join(LS).is_file());
        companion(&tmp);
        assert!(companion_registration(&root, &tmp, &root, &tmp).unwrap().is_empty());
        assert!(root.join(LS).is_file());
        member(&tmp, "Applications/OneiOS.app/OneiOS", b"newer");
        assert!(companion_registration(&root, &tmp, &root, &tmp).unwrap().is_empty());
        assert!(!root.join(LS).exists());
        assert!(!tmp.join(ICON_STATES[0]).exists());
    }

    #[test]
    fn s26_cellular_refresh_uses_qualified_default_without_user_flag() {
        let (stage, _guard) = super::super::tests::fixture();
        legacy_kit(&stage);
        let load = |conf, host| Payload::load_for_host(&stage, conf, "SM-S948B", "24C69", None, host).unwrap();
        let default = load("", CellularHost::S26Ultra);
        let explicit = load("s26-cellular=1", CellularHost::S26Ultra);
        let off = load("s26-cellular=0", CellularHost::S26Ultra);
        let master_off = load("native-cellular=0", CellularHost::S26Ultra);
        let other = load("", CellularHost::Other);
        let unsupported = load("native-cellular=1", CellularHost::S26UltraUnsupported);
        assert!(default.native_cellular && explicit.native_cellular);
        assert_eq!(default.stamp, explicit.stamp);
        assert!(
            !off.native_cellular
                && !master_off.native_cellular
                && !other.native_cellular
                && !unsupported.native_cellular
        );
        assert_ne!(default.stamp, off.stamp);
        assert_eq!(off.stamp, master_off.stamp);
    }

    #[test]
    fn s25_cellular_refresh_migrates_disabled_data_and_tracks_effective_setting() {
        use oneios_fwprep::plistx::{b, dict, marshal_binary, unmarshal};
        let (stage, _guard) = super::super::tests::fixture();
        legacy_kit(&stage);
        let root = stage.join("root");
        fs::create_dir(&root).unwrap();
        let load = |conf, host| Payload::load_for_host(&stage, conf, "SM-S938B", "24C69", None, host).unwrap();
        let other = load("", CellularHost::Other);
        let default = load("", CellularHost::S25Ultra);
        let off = load("native-cellular=0", CellularHost::S25Ultra);
        assert!(default.native_cellular && !off.native_cellular && !other.native_cellular);
        assert_eq!(default.stamp, load("native-cellular=1", CellularHost::S25Ultra).stamp);
        assert_ne!(other.stamp, default.stamp);
        assert_ne!(default.stamp, off.stamp);
        let saved = dict([("com.apple.CommCenter", b(true)), ("com.example.unrelated", b(true))]);
        member(&root, DISABLED, &marshal_binary(&saved).unwrap());
        let flags = || unmarshal(&fs::read(root.join(DISABLED)).unwrap()).unwrap();
        other.sync_cellular_overrides(&root).unwrap();
        assert_eq!(flags(), saved);
        default.sync_cellular_overrides(&root).unwrap();
        assert_eq!(flags(), dict([("com.example.unrelated", b(true))]));
        off.sync_cellular_overrides(&root).unwrap();
        assert_eq!(flags().as_dictionary().unwrap()["com.apple.CommCenter"], b(true));
    }

    #[test]
    fn existing_guest_migration_removes_only_obsolete_cell_data_helper() {
        let (stage, _guard) = super::super::tests::fixture();
        let work = setup_work(&stage);
        let root = stage.join("ikernel-root");
        fs::create_dir(&root).unwrap();
        member(&root, LEGACY_CELL_DATA, b"obsolete helper");
        member(&root, "usr/libexec/idroid-dns", b"unrelated helper");
        let payload = Payload {
            files: Vec::new(),
            stamp: "current-runtime".into(),
            camera_zoom: false,
            camera_standby: false,
            camera_strict: false,
            cellular_host: CellularHost::Other,
            native_cellular: false,
            jailbreak: false,
            nativemetal: false,
            manifest_hash: String::new(),
            synthesized_sums: false,
        };
        member(&root, STAMP, payload.stamp.as_bytes());
        assert!(!payload.current(&root).unwrap());

        publish(work, &root, &[], &[LEGACY_CELL_DATA]).unwrap();

        assert!(!root.join(LEGACY_CELL_DATA).exists());
        assert!(payload.current(&root).unwrap());
        assert_eq!(fs::read(root.join("usr/libexec/idroid-dns")).unwrap(), b"unrelated helper");
        let repeat = setup_work(&stage);
        publish(repeat, &root, &[], &[LEGACY_CELL_DATA]).unwrap();
    }

    #[test]
    fn late_failure_restores_prior_files_and_does_not_publish_version() {
        let (stage, _guard) = super::super::tests::fixture();
        let work = setup_work(&stage);
        let tmp = work.path().join("new");
        let root = stage.join("ikernel-root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("existing"), b"old").unwrap();
        fs::write(tmp.join("existing"), b"new").unwrap();
        fs::write(tmp.join("helper"), b"new").unwrap();
        member(&root, "usr/libexec/ikernel-cell-data", b"obsolete helper");
        symlink(&stage, root.join("escape")).unwrap();
        assert!(publish(
            work,
            &root,
            &[("existing", 0o755), ("helper", 0o755), ("escape/file", 0o644), (STAMP, 0o600)],
            &["usr/libexec/ikernel-cell-data"]
        )
        .is_err());
        assert_eq!(fs::read(root.join("usr/libexec/ikernel-cell-data")).unwrap(), b"obsolete helper");
        assert_eq!(fs::read(root.join("existing")).unwrap(), b"old");
        assert!(!root.join("helper").exists());
        assert!(!root.join(STAMP).exists());
        assert!(!stage.join("file").exists());
    }

    #[test]
    fn release_marker_is_written_last_and_explicit_preferences_survive_updates() {
        let (stage, _guard) = super::super::tests::fixture();
        let work = setup_work(&stage);
        let tmp = work.path().join("new");
        let root = stage.join("ikernel-root");
        fs::create_dir(&root).unwrap();
        parent_dirs(&root, AIRPLAY_PREFS).unwrap();
        fs::write(root.join(AIRPLAY_PREFS), b"old").unwrap();
        fs::set_permissions(root.join(AIRPLAY_PREFS), Permissions::from_mode(0o640)).unwrap();
        parent_dirs(&tmp, AIRPLAY_PREFS).unwrap();
        parent_dirs(&tmp, STAMP).unwrap();
        fs::write(tmp.join(AIRPLAY_PREFS), b"merged").unwrap();
        fs::write(tmp.join(STAMP), b"installed").unwrap();
        let mut payload = Payload {
            files: Vec::new(),
            stamp: "installed".into(),
            camera_zoom: false,
            camera_standby: false,
            camera_strict: false,
            cellular_host: CellularHost::Other,
            native_cellular: false,
            jailbreak: false,
            nativemetal: false,
            manifest_hash: String::new(),
            synthesized_sums: false,
        };
        assert!(!payload.current(&root).unwrap());
        publish(work, &root, &[(AIRPLAY_PREFS, 0o600), (STAMP, 0o600)], &[]).unwrap();
        assert_eq!(fs::read(root.join(AIRPLAY_PREFS)).unwrap(), b"merged");
        assert_eq!(fs::metadata(root.join(AIRPLAY_PREFS)).unwrap().permissions().mode() & 0o777, 0o640);
        assert!(payload.current(&root).unwrap());
        payload.stamp = "upgrade".into();
        assert!(!payload.current(&root).unwrap());
    }

    #[test]
    fn only_installed_guest_inputs_invalidate_the_guest_but_all_manifest_changes_abort_an_install() {
        let (stage, _guard) = super::super::tests::fixture();
        legacy_kit(&stage);
        let runtime = stage.join("runtime");
        let load = || {
            write_runtime_sha256(&runtime, &stage.join("runtime.sha256")).unwrap();
            Payload::preflight(&stage, "", "SM-S928B", "24C69").unwrap()
        };
        let original = load();
        for path in ["runtime.json", "kernel/24C69/gpuaddon", "bin/xnuhost", "bin/ikernel"] {
            member(&runtime, path, b"new");
            assert_eq!(load().stamp, original.stamp);
            assert!(original.runtime_sums(&stage).unwrap_err().to_string().contains("runtime changed"));
        }
        let mut before = original.stamp;
        for path in [
            "bin/oneios-tool",
            "bin/camctl",
            "lib/guest/reims-graphics.bundle/reims-graphics",
            "lib/guest/24C69/NativeAdrenoMetal.bundle/NativeAdrenoMetal",
        ] {
            member(&runtime, path, b"new");
            let after = load().stamp;
            assert_ne!(before, after, "{path}");
            before = after;
        }
    }

    #[test]
    fn write_runtime_sha256_and_absent_sums_fallback_work_cleanly_for_treble() {
        let (stage, _guard) = super::super::tests::fixture();
        let _guest = legacy_kit(&stage);
        let sums_path = stage.join("runtime.sha256");
        fs::remove_file(&sums_path).unwrap();

        // Without runtime.sha256 (Treble / GSI stage), Payload::load synthesizes a deterministic
        // manifest over stage/runtime/ without modifying disk and still detects mid-run tampering.
        let payload = Payload::preflight(&stage, "", "Pixel 9 Pro", "24C69").unwrap();
        assert!(payload.synthesized_sums);
        assert!(!sums_path.exists());
        let sums = payload.runtime_sums(&stage).unwrap();
        assert!(sums.contains("  lib/guest/reims-graphics.bundle/reims-graphics\n"));

        // Modifying a runtime file after load is caught even without runtime.sha256 on disk.
        let bundle_bin = stage.join("runtime/lib/guest/reims-graphics.bundle/reims-graphics");
        let saved = fs::read(&bundle_bin).unwrap();
        fs::write(&bundle_bin, b"tampered").unwrap();
        assert!(payload.runtime_sums(&stage).unwrap_err().to_string().contains("runtime changed"));
        fs::write(&bundle_bin, &saved).unwrap();

        // write_runtime_sha256 produces the exact same manifest at mode 0600.
        let written = write_runtime_sha256(&stage.join("runtime"), &sums_path).unwrap();
        assert_eq!(written, sums);
        assert_eq!(fs::metadata(&sums_path).unwrap().permissions().mode() & 0o777, 0o600);
        let from_file = Payload::preflight(&stage, "", "Pixel 9 Pro", "24C69").unwrap();
        assert!(!from_file.synthesized_sums);
        assert_eq!(from_file.stamp, payload.stamp);

        // Symlinks inside runtime/ are rejected.
        symlink(stage.join("runtime/bin/ikernel"), stage.join("runtime/bad-link")).unwrap();
        assert!(compute_runtime_sha256(&stage.join("runtime")).unwrap_err().to_string().contains("symlink"));
    }
}
