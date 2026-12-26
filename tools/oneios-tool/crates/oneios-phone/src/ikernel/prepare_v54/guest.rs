//! Apply the matching guest side of an installed runtime once, before takeover.
//! Keep signed files and launchd's DNS-SD ownership together. Only touch the
//! known V54 default root or a verified upgrade candidate.

use super::super::{
    airplay_clock_default, camera_lens_map, pin_bundle_in_icon_state, CameraLenses, AIRPLAY_PREFS, CAMERA_PREFS,
    ONEIOS_APP_BUNDLE_ID,
};
use super::{check_bundle, optional, regular, upgrade, TREE_24C69_SHA, TREE_24C69_SIZE, TREE_SHA};
use anyhow::{ensure, Context, Result};
use oneios_fwprep::{camera, launchd};
use oneios_package::pack;
use std::fs::{self, DirBuilder, Permissions};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const STAMP: &str = "System/Library/Caches/idroid/oneios-guest.sha256";
// Profile generation also depends on fwprep, even when the runtime and CameraUI shim bytes are unchanged.
const S26_ZOOM_PROFILE: &str = ":s26-zoom-v7=";
const PREVIOUS_S26_ZOOM_PROFILES: [&str; 4] = [":s26-zoom-v3=", ":s26-zoom-v4=", ":s26-zoom-v5=", ":s26-zoom-v6="];
const CAMERA_PROVIDER: &str = "System/Library/MediaCapture/ISP.mediacapture";
const CAMERA_STANDBY_PROFILE_KEY: &[u8] = b"iDroidStandbyVideoModes";
const CAMERA_VIDEO_PROBE_STAMP: &str = ":camera-uhd-probe=v1";
const CAMERA_FHD25_ALIAS_STAMP: &str = ":camera-fhd25-alias=v1";
const CAMERA_FHD25_ALIAS_CONFIG: &str = "ikernel-camera-fhd25-alias";
const ZOOM_V27_MARKER: &[u8] = b"oneios-camera-ui-v27-v1";
const SYSTEM_VERSION: &str = "System/Library/CoreServices/SystemVersion.plist";
const CAMERA_PENDING: &str = ":camera-pending";
pub(super) const TREE: &str = "System/Library/Caches/idroid/DeviceTree";
const LAUNCHD: &str = "System/Library/xpc/launchd.plist";
const UICACHE: &str = "/var/jb/usr/bin/uicache";
const UICACHE_JOB: &str = "/System/Library/LaunchDaemons/com.oneios.uicache.plist";
const STOCK: &str = "System/Library/xpc/launchd.plist.orig";
const DISABLED: &str = "private/var/db/com.apple.xpc.launchd/disabled.plist";
const CAM: &str = "System/Library/PrivateFrameworks/CMCapture.framework/V54/AVCaptureSession.plist";
const CAM_ORIG: &str =
    "System/Library/PrivateFrameworks/CMCapture.framework/V54/AVCaptureSession.plist.idroid-original";
const REGISTRY: &str = "System/Library/Caches/idroid/registry.bin";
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
    camera_zoom: bool,
    camera_standby: bool,
    camera_fhd25_alias: bool,
    native_cellular_dual_sim_patch: Option<bool>,
    jailbreak: bool,
    nativemetal: bool,
    synthesized_sums: bool,
}

fn configure_uicache(cache: &Path, enabled: bool) -> Result<()> {
    use oneios_fwprep::plistx::{b, dict, marshal_binary, s, strs, unmarshal};
    let mut doc = unmarshal(&fs::read(cache)?).map_err(|e| anyhow::anyhow!("reading launchd.plist: {e}"))?;
    let jobs = doc
        .as_dictionary_mut()
        .and_then(|d| d.get_mut("LaunchDaemons"))
        .and_then(|v| v.as_dictionary_mut())
        .context("missing LaunchDaemons")?;
    let job = dict([
        ("Label", s("com.oneios.uicache")),
        ("ProgramArguments", strs(&[UICACHE, "-a"])),
        ("UserName", s("mobile")),
        ("RunAtLoad", b(true)),
        ("ProcessType", s("Background")),
        ("StandardErrorPath", s("/private/var/tmp/oneios-uicache.log")),
        ("StandardOutPath", s("/private/var/tmp/oneios-uicache.log")),
    ]);
    if enabled {
        if jobs.get(UICACHE_JOB) == Some(&job) {
            return Ok(());
        }
        ensure!(
            !jobs.contains_key(UICACHE_JOB)
                || jobs
                    .get(UICACHE_JOB)
                    .and_then(|v| v.as_dictionary())
                    .and_then(|d| d.get("Label"))
                    .and_then(|v| v.as_string())
                    == Some("com.oneios.uicache"),
            "conflicting com.oneios.uicache launchd job"
        );
        jobs.insert(UICACHE_JOB.into(), job);
    } else if jobs.get(UICACHE_JOB).is_some_and(|v| {
        v.as_dictionary().and_then(|d| d.get("Label")).and_then(|v| v.as_string()) == Some("com.oneios.uicache")
    }) {
        jobs.remove(UICACHE_JOB);
    } else {
        return Ok(());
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
    V27,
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
    Ok(if binary_has_marker(fs::File::open(path)?, ZOOM_V27_MARKER)? {
        StagedCameraUi::V27
    } else {
        StagedCameraUi::Legacy
    })
}

impl Payload {
    /// Package checks before the target firmware has been extracted. Do not use this
    /// payload's stamp for an installed root; bind selection to the verified target below.
    pub(super) fn preflight(stage: &Path, config: &str, model: &str, build: &str) -> Result<Self> {
        Self::load(stage, config, model, build, None)
    }

    pub(super) fn for_root(stage: &Path, config: &str, model: &str, build: &str, root: &Path) -> Result<Self> {
        Self::load(stage, config, model, build, Some(root))
    }

    fn load(stage: &Path, config: &str, model: &str, os_build: &str, root: Option<&Path>) -> Result<Self> {
        let runtime = stage.join("runtime");
        let bundle = check_bundle(stage)?;
        let s26_ultra_host = super::super::current_s26_ultra_host_match();
        let native_cellular = super::super::sync_native_cellular_for_host(config, s26_ultra_host)?;
        let native_cellular_dual_sim_patch = s26_ultra_host.then_some(native_cellular);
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
        let qualified = s26 && root.map(|r| guest_is_ios27(r, os_build)).transpose()?.unwrap_or(false);
        let staged = if !synthesized_sums && s26 && (qualified || root.is_none()) {
            staged_camera_ui(&runtime, &sums)?
        } else {
            StagedCameraUi::Absent
        };
        // Only the *old binary* is build-specific. A tagged 27.x-aware library
        // validates the guest CameraUI interface and profile before changing any UI.
        let camera_zoom =
            qualified && (staged == StagedCameraUi::V27 || (staged == StagedCameraUi::Legacy && os_build == "24B156"));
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
        let want_fhd25_alias = s26 && super::super::session_flag(config, CAMERA_FHD25_ALIAS_CONFIG, false)?;
        if want_fhd25_alias {
            // Preflight has not yet extracted the root. Check the declared provider
            // now, and require the actual iOS 27 root once it is available.
            ensure!(root.is_none() || qualified, "FHD25 alias requires an iOS 27.x guest");
            ensure!(!synthesized_sums, "FHD25 alias requires a packaged runtime manifest");
            let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
            let provider = runtime.join(&rel);
            regular(&provider).context("FHD25 alias requires the matching ISP provider")?;
            verify_runtime_file(&sums, &rel, &provider).context("FHD25 alias staged ISP integrity")?;
            ensure!(
                binary_has_marker(fs::File::open(provider)?, camera::CAMERA_FHD25_ALIAS_MARKER.as_bytes())?,
                "FHD25 alias requires a compatible ISP provider"
            );
        }
        let camera_fhd25_alias = want_fhd25_alias && qualified;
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
        let mut stamp = oneios_common::sha256_hex(sums.as_bytes());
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
            stamp.push_str(match (qualified, staged, camera_zoom) {
                (true, StagedCameraUi::V27, true) => ":camera-ui=v27.1",
                (true, StagedCameraUi::Legacy, true) => ":camera-ui=legacy",
                (true, _, false) => ":camera-ui=unavailable",
                _ => ":camera-ui=off",
            });
        }
        if !super::super::session_flag(config, "ikernel-home-grid", true)? {
            stamp.push_str(":stock-grid");
        }
        if s26 && super::super::session_flag(config, "ikernel-camera-video-probe", false)? {
            stamp.push_str(CAMERA_VIDEO_PROBE_STAMP);
        }
        if camera_fhd25_alias {
            stamp.push_str(CAMERA_FHD25_ALIAS_STAMP);
        }
        for (src, _, _) in &files {
            let size = regular(src).context("incomplete iKernel guest kit. Update the runtime")?;
            ensure!(size > 0 || src.ends_with("wire-version-3"), "empty guest file {}", src.display());
        }
        let marker = stage.join("ikernel-root/private/var/jb/.oneios_jb_enabled");
        let jailbreak = super::super::session_flag(config, "ikernel-jailbreak", marker.is_file())?;
        Ok(Self {
            files,
            stamp,
            camera_zoom,
            camera_standby,
            camera_fhd25_alias,
            native_cellular_dual_sim_patch,
            jailbreak,
            nativemetal,
            synthesized_sums,
        })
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
            self.stamp.split(':').next() == Some(oneios_common::sha256_hex(sums.as_bytes()).as_str()),
            "runtime changed during iOS preparation. Try again"
        );
        Ok(sums)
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
        if !self.has_companion() {
            self.check_upgrade_kit(stage, old)?;
            return self.verify_camera_zoom_copy(stage, root);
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
        self.verify_camera_zoom_copy(stage, root)
    }

    fn verify_camera_zoom_copy(&self, stage: &Path, root: &Path) -> Result<()> {
        let target = root.join(pack::IKERNEL_CAMERA_ZOOM);
        let Some(installed) = optional(&target)? else {
            ensure!(!self.camera_zoom, "migrated SM-S948 root is missing the Camera zoom shim");
            return Ok(());
        };
        ensure!(self.camera_zoom, "unsupported model's migrated root contains the Camera zoom shim");
        let (source, _, mode) = self
            .files
            .iter()
            .find(|(_, rel, _)| rel == pack::IKERNEL_CAMERA_ZOOM)
            .context("Camera zoom shim absent from prepared V54 payload")?;
        ensure!(
            installed.is_file()
                && installed.len() == regular(source)?
                && installed.permissions().mode() & 0o777 == *mode,
            "migrated Camera zoom shim metadata differs from the verified runtime"
        );
        let sums = self.runtime_sums(stage)?;
        let relative = source.strip_prefix(stage.join("runtime"))?.to_str().context("guest file name")?;
        verify_runtime_file(&sums, relative, &target)?;
        Ok(())
    }

    pub(super) fn current(&self, root: &Path) -> Result<bool> {
        // The switch re-execs with this flag after one prepare. A transient HAL failure must
        // neither block that takeover nor certify an old camera profile for the next switch.
        Ok(self.installed_guest(root)?.ready(std::env::var("ONEIOS_NATIVE_PREPARED").as_deref() == Ok("1")))
    }

    fn installed_guest(&self, root: &Path) -> Result<InstalledGuest> {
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
                || ((self.camera_standby || self.camera_fhd25_alias) && rel == CAMERA_PROVIDER)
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
        // Explicitly turning the experimental alias off must remove its profile
        // metadata even if a manual profile installation left the current stamp.
        if !self.camera_fhd25_alias && self.stamp.contains(S26_ZOOM_PROFILE) {
            let profile = root.join(CAM);
            if optional(&profile)?.is_some() {
                regular(&profile)?;
                if binary_has_marker(fs::File::open(profile)?, camera::CAMERA_FHD25_ALIAS_KEY.as_bytes())? {
                    let provider = root.join(CAMERA_PROVIDER);
                    if optional(&provider)?.is_none() {
                        return Ok(InstalledGuest::Stale);
                    }
                    regular(&provider)?;
                    if !binary_has_marker(fs::File::open(provider)?, camera::CAMERA_FHD25_ALIAS_MARKER.as_bytes())? {
                        return Ok(InstalledGuest::Stale);
                    }
                    state = InstalledGuest::CameraProfileStale;
                }
            }
        }
        if self.nativemetal && optional(&root.join(NATIVEMETAL_PUBLISH))?.is_none() {
            return Ok(InstalledGuest::Stale);
        }
        if !self.camera_zoom && optional(&root.join(pack::IKERNEL_CAMERA_ZOOM))?.is_some() {
            return Ok(InstalledGuest::Stale);
        }
        if optional(&root.join(LEGACY_CELL_DATA))?.is_some() {
            return Ok(InstalledGuest::Stale);
        }
        if let Some(enabled) = self.native_cellular_dual_sim_patch {
            if !oneios_fwprep::cache::v54_native_cellular_dual_sim_patch_is_current(root, enabled)? {
                return Ok(InstalledGuest::Stale);
            }
        }
        Ok(state)
    }

    pub(super) fn install(&self, stage: &Path, root: &Path, config: &str) -> Result<()> {
        ensure!(v54(stage, root)?, "unexpected iKernel DeviceTree");
        if self.stamp.contains(":camera-ui=unavailable") {
            eprintln!("iKernel: optional Camera UI compatibility unavailable in this runtime; retaining stock lens UI");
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
            self.stage_camera_result(
                root,
                &tmp,
                &mut updates,
                prepare_camera(stage, root, &tmp, config, self.camera_standby, self.camera_fhd25_alias),
            )?;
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
        let native_cellular =
            super::super::sync_native_cellular_for_host(config, super::super::current_s26_ultra_host_match())?;
        launchd::restore_pruned_jobs(&tmp, native_cellular).map_err(|e| anyhow::anyhow!("{e}"))?;
        launchd::ensure_own_jobs(&tmp).map_err(|e| anyhow::anyhow!("{e}"))?;
        let uicache = root.join(format!("private{UICACHE}"));
        let uicache_enabled = self.jailbreak
            && optional(&uicache)?.is_some_and(|m| {
                m.is_file() && m.mode() & 0o111 != 0 && uicache.canonicalize().is_ok_and(|p| p == uicache)
            });
        configure_uicache(&tmp.join(LAUNCHD), uicache_enabled)?;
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
        updates.extend(companion_registration(root, &tmp, root, &tmp)?);
        self.stage_camera_result(
            root,
            &tmp,
            &mut updates,
            prepare_camera(stage, root, &tmp, config, self.camera_standby, self.camera_fhd25_alias),
        )?;

        oneios_fwprep::data::restore_wallpapers(root)?;
        // Remove obsolete members in the same rollback-capable transaction as the new stamp.
        let removals: &[&str] =
            if self.camera_zoom { &[LEGACY_CELL_DATA] } else { &[LEGACY_CELL_DATA, pack::IKERNEL_CAMERA_ZOOM] };
        publish(cleanup, root, &updates, removals)?;
        if let Some(enabled) = self.native_cellular_dual_sim_patch {
            let supported = oneios_fwprep::cache::sync_v54_native_cellular_dual_sim_patch(root, enabled)
                .map_err(|e| anyhow::anyhow!("native dual-SIM capability: {e}"))?;
            if enabled && !supported {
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
        prepared: Result<()>,
    ) -> Result<()> {
        let mut stamp = self.stamp.clone();
        match prepared {
            Ok(()) => {
                if tmp.join(CAM_ORIG).is_file() {
                    updates.push((CAM_ORIG, 0o644));
                }
                updates.push((CAM, 0o644));
            }
            Err(e) => {
                // An explicit experimental request is not satisfied by booting
                // a previous profile without the alias. Abort before publishing.
                ensure!(!self.camera_fhd25_alias, "FHD25 alias profile preparation failed: {e}");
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
                if !self.camera_fhd25_alias && optional(&current_profile)?.is_some() {
                    regular(&current_profile)?;
                    ensure!(
                        !binary_has_marker(
                            fs::File::open(&current_profile)?,
                            camera::CAMERA_FHD25_ALIAS_KEY.as_bytes()
                        )?,
                        "camera profile refresh failed ({e}); refusing to retain the disabled FHD25 alias"
                    );
                }
                eprintln!("iKernel: retaining current camera profile ({e})");
                if stamp.contains(S26_ZOOM_PROFILE) {
                    stamp.push_str(CAMERA_PENDING);
                }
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

fn same_camera_release(actual: &str, expected: &str) -> bool {
    fn strip_profile_options(stamp: &str) -> &str {
        let stamp = stamp.strip_suffix(CAMERA_FHD25_ALIAS_STAMP).unwrap_or(stamp);
        stamp.strip_suffix(CAMERA_VIDEO_PROBE_STAMP).unwrap_or(stamp)
    }
    let actual = strip_profile_options(actual);
    let expected = strip_profile_options(expected);
    actual == expected || PREVIOUS_S26_ZOOM_PROFILES.iter().any(|old| actual == expected.replace(S26_ZOOM_PROFILE, old))
}

fn prepare_camera(
    stage: &Path,
    root: &Path,
    tmp: &Path,
    config: &str,
    camera_standby: bool,
    camera_fhd25_alias: bool,
) -> Result<()> {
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
    if super::super::session_flag(config, "ikernel-camera-video-probe", false)? && model.starts_with("SM-S948") {
        let probe_result = (|| -> Result<String> {
            let probe = Command::new("/system/bin/toybox")
                .args([
                    "sh",
                    "-c",
                    "if pidof xnuhost ikernel >/dev/null 2>&1; then exit 2; fi; exec timeout -k 1 17 \"$@\"",
                    "oneios-camera-probe",
                ])
                .arg(&camctl)
                .args(control_caps_arg)
                .args(["--backend", "ndk", "--camera", "wide", "--size", "3840x2160", "--fps", "60", "probe-video"])
                .output()?;
            ensure!(probe.status.success(), "4K60 wide-camera probe unavailable");
            let probe_record = std::str::from_utf8(&probe.stdout)?;
            merge_video_probe_record(&records, probe_record, "wide")
        })();
        match probe_result {
            Ok(merged) => records = merged,
            // The bounded optional probe must not block independently
            // enumerated 4K24/30 or FHD modes. No probe evidence is emitted.
            Err(e) => {
                eprintln!("iKernel: 4K60 measurement unavailable, retaining enumerated video capability only ({e})")
            }
        }
    }
    let driver = stage.join("runtime").join(pack::IKERNEL_GUEST).join(super::super::CAMERA_AUDIO_DRIVER);
    let microphone = std::env::var("ONEIOS_IKERNEL_MIC").as_deref() != Ok("0")
        && fs::read(driver).is_ok_and(|bytes| super::super::driver_has_microphone(&bytes));
    stage_camera_profile(root, tmp, model, &records, microphone, camera_standby, camera_fhd25_alias)
}

fn stage_camera_profile(
    root: &Path,
    tmp: &Path,
    model: &str,
    records: &str,
    microphone: bool,
    camera_standby: bool,
    camera_fhd25_alias: bool,
) -> Result<()> {
    let lenses = camera_lens_map(model, CameraLenses::Auto, Some(records))?;
    let saved = optional(&root.join(CAM_ORIG))?.is_some();
    let source = root.join(if saved { CAM_ORIG } else { CAM });
    regular(&source)?;
    let original = fs::read(source)?;
    let input = camera::CameraMicrophone::idroid_pcm(microphone);
    let patched = camera::configure_camera_profile_with_video_contracts(
        &original,
        &lenses,
        model,
        input,
        camera_standby,
        camera_fhd25_alias,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    ensure!(
        !camera_fhd25_alias || binary_has_marker(&patched[..], camera::CAMERA_FHD25_ALIAS_KEY.as_bytes())?,
        "FHD25 alias was requested but no genuine 1080p24 route is available"
    );
    fs::create_dir_all(tmp.join(CAM).parent().unwrap())?;
    if !saved {
        fs::write(tmp.join(CAM_ORIG), original)?;
    }
    fs::write(tmp.join(CAM), patched)?;
    Ok(())
}

fn merge_video_probe_record(inventory: &str, probe: &str, role: &str) -> Result<String> {
    fn fields(record: &str) -> Result<std::collections::HashMap<&str, &str>> {
        let mut words = record.split_ascii_whitespace();
        ensure!(words.next() == Some("oneios-camera-v1"), "invalid camera probe record");
        let mut fields = std::collections::HashMap::new();
        for word in words {
            let (key, value) = word.split_once('=').context("invalid camera probe field")?;
            ensure!(
                !key.is_empty() && !value.is_empty() && fields.insert(key, value).is_none(),
                "duplicate or empty camera probe field"
            );
        }
        Ok(fields)
    }

    let probe = probe.trim();
    ensure!(!probe.contains('\n'), "camera probe returned multiple records");
    let probed_fields = fields(probe)?;
    ensure!(probed_fields.get("role") == Some(&role), "camera probe returned an unexpected role");
    ensure!(probed_fields.contains_key("measuredVideoModes"), "camera probe omitted measured modes");

    let mut result = String::with_capacity(inventory.len() + probe.len());
    let mut matched = false;
    for line in inventory.lines() {
        let current_fields = fields(line)?;
        if current_fields.get("role") == Some(&role) {
            ensure!(!matched, "HAL inventory contains a duplicate camera role");
            matched = true;
            let mut expected = current_fields.clone();
            let mut actual = probed_fields.clone();
            expected.remove("measuredVideoModes");
            actual.remove("measuredVideoModes");
            ensure!(actual == expected, "camera probe identity differs from HAL inventory");
            let modes = probed_fields["measuredVideoModes"];
            result.push_str(
                line.split_ascii_whitespace()
                    .filter(|word| !word.starts_with("measuredVideoModes="))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .as_str(),
            );
            result.push_str(" measuredVideoModes=");
            result.push_str(modes);
            result.push('\n');
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }
    ensure!(matched, "HAL inventory has no requested camera role");
    Ok(result)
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
            let preserve_mobile = matches!(rel, CAMERA_PREFS | AIRPLAY_PREFS) || ICON_STATES.contains(&rel);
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
    use super::*;
    use std::os::unix::fs::symlink;

    fn setup_work(stage: &Path) -> oneios_common::job::Temp {
        let base = stage.join("work");
        fs::create_dir_all(base.join("new")).unwrap();
        oneios_common::job::temp(base)
    }

    fn member(root: &Path, rel: &str, bytes: &[u8]) {
        parent_dirs(root, rel).unwrap();
        fs::write(root.join(rel), bytes).unwrap();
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
        stage_camera_profile(&root, &fresh, "SM-S948B", INVENTORY, true, false, false).unwrap();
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
        stage_camera_profile(&root, &updated, "SM-S948B", INVENTORY, true, false, false).unwrap();
        assert_eq!(fs::read(updated.join(CAM)).unwrap(), output);
        assert!(!updated.join(CAM_ORIG).exists());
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
    fn camera_probe_replaces_only_matching_hal_role_evidence() {
        let inventory = INVENTORY;
        let probe = "oneios-camera-v1 role=wide id_hex=30 parent_hex=- facing=back logical=1 orientation=90 still_w=4080 still_h=3060 min_focus_d=10 equiv35_mm=22 pixel_um=2.4 focal_mm=6.3 aperture=1.7 videoModes=- fpsRanges=- measuredVideoModes=[{\"requestedWidth\":3840,\"requestedHeight\":2160,\"width\":3840,\"height\":2160,\"fps\":60,\"frameTimestampsNs\":[1,2],\"missedFrames\":0}]";
        let merged = merge_video_probe_record(inventory, probe, "wide").unwrap();
        assert!(merged.contains("role=wide"));
        assert!(merged.contains("measuredVideoModes="));
        assert!(merged.contains("role=front"));
        assert!(merge_video_probe_record(inventory, &probe.replace("id_hex=30", "id_hex=32"), "wide").is_err());
        assert!(merge_video_probe_record(inventory, probe, "tele3").is_err());
        let caps = r#" controlCaps={"autoFocus":true,"manualFocus":false,"manualExposure":false}"#;
        let extended = inventory.replacen('\n', &format!("{caps}\n"), 1);
        assert!(merge_video_probe_record(&extended, &format!("{probe}{caps}"), "wide").is_ok());
        assert!(merge_video_probe_record(&extended, probe, "wide").is_err());
    }

    #[test]
    fn s26_zoom_refresh_retries_only_the_profile_after_a_busy_hal() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        member(&guest, pack::IKERNEL_CAMERA_ZOOM, b"camera zoom shim");
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.2.1", "24B156");
        attest_zoom(&stage, &guest);
        let payload = Payload::for_root(&stage, "", "SM-S948B", "24B156", &root).unwrap();
        let unaffected = Payload::preflight(&stage, "", "SM-S928B", "24B156").unwrap();
        assert!(!unaffected.stamp.contains(S26_ZOOM_PROFILE));
        assert!(payload.stamp.contains(S26_ZOOM_PROFILE));
        member(&root, "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal", b"macho");
        fs::set_permissions(
            root.join("System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"),
            Permissions::from_mode(0o755),
        )
        .unwrap();
        member(&root, NATIVEMETAL_PUBLISH, b"1\n");
        member(&root, CAM, b"previous good profile");
        member(&root, CAM_ORIG, b"saved stock");
        let shim = pack::IKERNEL_CAMERA_ZOOM;
        member(&root, shim, b"camera zoom shim");
        fs::set_permissions(root.join(shim), Permissions::from_mode(0o755)).unwrap();
        // Same runtime digest, pre-zoom fwprep. Also stale after this switch's prepare gate.
        member(&root, STAMP, unaffected.stamp.as_bytes());
        assert!(!payload.installed_guest(&root).unwrap().ready(true));

        let work = setup_work(&stage);
        let tmp = work.path().join("new");
        member(&tmp, CAM, b"incomplete");
        member(&tmp, CAM_ORIG, b"incomplete original");
        let mut changes = Vec::new();
        payload.stage_camera_result(&root, &tmp, &mut changes, Err(anyhow::anyhow!("busy HAL"))).unwrap();
        assert_eq!(changes, [(STAMP, 0o600)]);
        publish(work, &root, &changes, &[]).unwrap();
        assert_eq!(fs::read(root.join(CAM)).unwrap(), b"previous good profile");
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
        member(&root, shim, b"bad zoom payload");
        assert!(!payload.installed_guest(&root).unwrap().ready(true), "pending must not waive guest checks");
        member(&root, shim, b"camera zoom shim");

        let retry = setup_work(&stage);
        let tmp = retry.path().join("new");
        member(&tmp, CAM, b"new verified profile");
        let mut changes = Vec::new();
        payload.stage_camera_result(&root, &tmp, &mut changes, Ok(())).unwrap();
        assert_eq!(changes, [(CAM, 0o644), (STAMP, 0o600)]);
        publish(retry, &root, &changes, &[]).unwrap();
        assert!(payload.installed_guest(&root).unwrap().ready(false));
        assert_eq!(fs::read(root.join(CAM)).unwrap(), b"new verified profile");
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
    fn fhd25_alias_is_opt_in_attested_and_migrates_v6_in_place() {
        let (stage, _guard) = super::super::tests::fixture();
        let guest = legacy_kit(&stage);
        let root = stage.join("root");
        system_version(&root, "iPhone OS", "27.3", "24C69");
        let provider =
            [camera::CAMERA_STANDBY_VIDEO_MARKER.as_bytes(), camera::CAMERA_FHD25_ALIAS_MARKER.as_bytes()].concat();
        member(&guest, CAMERA_PROVIDER, &provider);
        let rel = format!("{}/{}", pack::IKERNEL_GUEST, CAMERA_PROVIDER);
        let digest = oneios_common::sha256_file(guest.join(CAMERA_PROVIDER)).unwrap().1;
        fs::write(stage.join("runtime.sha256"), format!("{digest}  {rel}\n")).unwrap();
        let config = "ikernel-camera-fhd25-alias=1\n";
        let disabled = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(!disabled.camera_fhd25_alias);
        let enabled = Payload::for_root(&stage, config, "SM-S948B", "24C69", &root).unwrap();
        assert!(enabled.camera_fhd25_alias && enabled.camera_standby);
        assert!(enabled.stamp.ends_with(CAMERA_FHD25_ALIAS_STAMP));
        assert!(!Payload::for_root(&stage, config, "SM-S928B", "24C69", &root).unwrap().camera_fhd25_alias);
        assert!(Payload::preflight(&stage, config, "SM-S948B", "24C69").is_ok());
        member(&root, "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal", b"macho");
        fs::set_permissions(
            root.join("System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"),
            Permissions::from_mode(0o755),
        )
        .unwrap();
        member(&root, NATIVEMETAL_PUBLISH, b"1\n");
        member(&root, CAMERA_PROVIDER, &provider);
        fs::set_permissions(root.join(CAMERA_PROVIDER), Permissions::from_mode(0o755)).unwrap();
        let old = disabled.stamp.replace(S26_ZOOM_PROFILE, ":s26-zoom-v6=");
        member(&root, STAMP, old.as_bytes());
        assert!(enabled.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        let both = Payload::for_root(
            &stage,
            "ikernel-camera-fhd25-alias=1\nikernel-camera-video-probe=1\n",
            "SM-S948B",
            "24C69",
            &root,
        )
        .unwrap();
        assert!(both.stamp.ends_with(&format!("{CAMERA_VIDEO_PROBE_STAMP}{CAMERA_FHD25_ALIAS_STAMP}")));
        assert!(both.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&root, STAMP, enabled.stamp.as_bytes());
        assert!(disabled.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&root, STAMP, disabled.stamp.as_bytes());
        member(&root, CAM, camera::CAMERA_FHD25_ALIAS_KEY.as_bytes());
        assert!(disabled.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        let tmp = stage.join("alias-disabled");
        fs::create_dir(&tmp).unwrap();
        let mut changes = Vec::new();
        assert!(disabled.stage_camera_result(&root, &tmp, &mut changes, Err(anyhow::anyhow!("busy HAL"))).is_err());
        assert!(changes.is_empty() && !tmp.join(STAMP).exists());
        assert!(enabled.stage_camera_result(&root, &tmp, &mut changes, Err(anyhow::anyhow!("busy HAL"))).is_err());
        assert!(changes.is_empty() && !tmp.join(STAMP).exists());
        member(&root, CAMERA_PROVIDER, b"old incompatible");
        assert!(enabled.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        member(&guest, CAMERA_PROVIDER, b"corrupt");
        assert!(Payload::for_root(&stage, config, "SM-S948B", "24C69", &root).is_err());
        let old_digest = oneios_common::sha256_file(guest.join(CAMERA_PROVIDER)).unwrap().1;
        fs::write(stage.join("runtime.sha256"), format!("{old_digest}  {rel}\n")).unwrap();
        assert!(Payload::for_root(&stage, config, "SM-S948B", "24C69", &root).is_err());
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).is_ok());
        member(&guest, CAMERA_PROVIDER, &provider);
        fs::write(stage.join("runtime.sha256"), format!("{digest}  {rel}\n")).unwrap();
        system_version(&root, "iPhone OS", "26.7", "24C69");
        assert!(Payload::for_root(&stage, config, "SM-S948B", "24C69", &root).is_err());
    }

    fn attest_zoom(stage: &Path, guest: &Path) {
        let path = guest.join(pack::IKERNEL_CAMERA_ZOOM);
        let digest = oneios_common::sha256_file(&path).unwrap().1;
        fs::write(
            stage.join("runtime.sha256"),
            format!("{digest}  {}/{}\n", pack::IKERNEL_GUEST, pack::IKERNEL_CAMERA_ZOOM),
        )
        .unwrap();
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
        let digest = oneios_common::sha256_file(guest.join(CAMERA_PROVIDER)).unwrap().1;
        fs::write(stage.join("runtime.sha256"), format!("{digest}  {rel}\n")).unwrap();
        let payload = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(payload.camera_standby);
        assert!(!Payload::for_root(&stage, "", "SM-S928B", "24C69", &root).unwrap().camera_standby);
        member(&root, "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal", b"macho");
        fs::set_permissions(
            root.join("System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"),
            Permissions::from_mode(0o755),
        )
        .unwrap();
        member(&root, NATIVEMETAL_PUBLISH, b"1\n");
        let old_stamp = payload.stamp.replace(S26_ZOOM_PROFILE, ":s26-zoom-v5=");
        member(&root, STAMP, old_stamp.as_bytes());
        member(&root, CAMERA_PROVIDER, b"legacy provider");
        fs::set_permissions(root.join(CAMERA_PROVIDER), Permissions::from_mode(0o755)).unwrap();
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        member(&root, CAMERA_PROVIDER, provider);
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&root, STAMP, payload.stamp.as_bytes());
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::Current);
        let probe = Payload::for_root(&stage, "ikernel-camera-video-probe=1\n", "SM-S948B", "24C69", &root).unwrap();
        assert!(probe.stamp.ends_with(CAMERA_VIDEO_PROBE_STAMP));
        assert!(probe.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&root, STAMP, probe.stamp.as_bytes());
        assert!(payload.installed_guest(&root).unwrap() == InstalledGuest::CameraProfileStale);
        member(&guest, CAMERA_PROVIDER, &[provider, b"corrupt"].concat());
        assert!(Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).is_err());

        member(&guest, CAMERA_PROVIDER, b"old");
        let old_digest = oneios_common::sha256_file(guest.join(CAMERA_PROVIDER)).unwrap().1;
        fs::write(stage.join("runtime.sha256"), format!("{old_digest}  {rel}\n")).unwrap();
        let old = Payload::for_root(&stage, "", "SM-S948B", "24C69", &root).unwrap();
        assert!(!old.camera_standby);
        let tmp = stage.join("camera-downgrade");
        fs::create_dir(&tmp).unwrap();
        member(&root, CAM, CAMERA_STANDBY_PROFILE_KEY);
        member(&root, STAMP, old.stamp.as_bytes());
        member(&root, CAMERA_PROVIDER, b"legacy");
        assert!(old.installed_guest(&root).unwrap() == InstalledGuest::Stale);
        member(&root, CAMERA_PROVIDER, provider);
        assert!(old.installed_guest(&root).unwrap() == InstalledGuest::Current, "compatible manual override");
        let mut changes = Vec::new();
        assert!(old.stage_camera_result(&root, &tmp, &mut changes, Err(anyhow::anyhow!("busy HAL"))).is_err());
        assert!(changes.is_empty());
        assert_eq!(fs::read(root.join(CAMERA_PROVIDER)).unwrap(), provider);
        assert!(!tmp.join(STAMP).exists());
        // A compatible provider can keep the old profile pending.
        payload.stage_camera_result(&root, &tmp, &mut changes, Err(anyhow::anyhow!("busy HAL"))).unwrap();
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
        attest_zoom(&stage, &guest);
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
        member(&root, "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal", b"macho");
        fs::set_permissions(
            root.join("System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"),
            Permissions::from_mode(0o755),
        )
        .unwrap();
        member(&root, NATIVEMETAL_PUBLISH, b"1\n");
        let previous = selected.stamp.replace(":camera-ui=v27.1", "");
        member(&root, STAMP, previous.as_bytes());
        assert!(!selected.current(&root).unwrap());
        member(&root, STAMP, selected.stamp.as_bytes());
        assert!(!selected.current(&root).unwrap(), "stamp without shim is stale");
        member(&root, shim, &binary);
        fs::set_permissions(root.join(shim), Permissions::from_mode(0o755)).unwrap();
        assert!(selected.current(&root).unwrap());
        // Same build, same runtime, same shim bytes: a tool-only upgrade must
        // still regenerate the prior profile, including its nested capabilities.
        for old in [":s26-zoom-v1=", ":s26-zoom-v2="] {
            let old_profile = selected.stamp.replace(S26_ZOOM_PROFILE, old);
            member(&root, STAMP, old_profile.as_bytes());
            assert!(selected.installed_guest(&root).unwrap() == InstalledGuest::Stale, "{old} needs full preparation");
        }
        assert!(selected.stamp.contains(":s26-zoom-v7="));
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
        attest_zoom(&stage, &guest);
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
        member(&root, "System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal", b"macho");
        fs::set_permissions(
            root.join("System/Library/Extensions/NativeAdrenoMetal.bundle/NativeAdrenoMetal"),
            Permissions::from_mode(0o755),
        )
        .unwrap();
        member(&root, NATIVEMETAL_PUBLISH, b"1\n");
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
            camera_fhd25_alias: false,
            native_cellular_dual_sim_patch: None,
            jailbreak: false,
            nativemetal: false,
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
            camera_fhd25_alias: false,
            native_cellular_dual_sim_patch: None,
            jailbreak: false,
            nativemetal: false,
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
