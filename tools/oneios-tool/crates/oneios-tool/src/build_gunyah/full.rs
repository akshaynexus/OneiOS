// SPDX-License-Identifier: Apache-2.0
//! `build gunyah full`: the whole Galaxy S25 Gunyah build for one iOS build in one command.
//!
//! That is docs/gunyah.md section 9's manual order, with no step left to remember:
//!   setup (tools and pinned sources), guest GPU add-on (when the iOS toolchain is complete), kernel inputs and the
//!   image set (`build image --vm-backend gunyah --no-kernel`), the verified root (policies), the native-EL1 kernel
//!   with Cris's overlay and its native prelink (kernel.kc), the EFI loaders, the native kernel seed for the phone's
//!   own guest preparation when a GPU boot add-on is available, the host pieces (crosvm, edk2, host modules, hugepage
//!   module from the pinned DDK archives without Docker), the ADT/trust cache, the boot disk and the Android runtime
//!   package (with the Gunyah guest setup kit when it was built). `stage` in the same command pushes the images and
//!   disk to the phone after it.
//!
//! Every step keeps its own cache and checks its own inputs; rerunning full reuses the verified image set and the
//! downloaded sources. Settings: `--no-guest`, `--no-package`, `--no-fairplay`, `--no-sapd`, `--package-version`.

use super::{
    build_independent, execute, firmware, ios_build, policies, seed, setup, tool_path, worker_tool, Component, Ctx,
    IosBuild, Result,
};
use oneios_common::job;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The steps in execution order, for the summary and the tests.
pub(crate) const STAGES: &[&str] = &[
    "setup",
    "guest",
    "image",
    "kernel-inputs",
    "policies",
    "native-kernel",
    "prelink",
    "loaders",
    "kernel-seed",
    "host",
    "adt",
    "disk",
    "package",
];

fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| format!("path is not UTF-8: {}", path.display()))
}

fn profile_path(ctx: &Ctx, ios: &IosBuild) -> PathBuf {
    ctx.root.join("profiles").join(ios.ipsw_profile.replace("iPhone18-2", "iPhone18,2"))
}

fn default_addon(ctx: &Ctx) -> PathBuf {
    ctx.root.join("out").join(format!("guest-{}", ctx.build)).join("kernel.kc.gpuaddon")
}

/// Where the local FairPlay/CoreFP materials are, when they are present. Like image build's default.
fn fairplay_dir(ctx: &Ctx) -> Option<PathBuf> {
    if ctx.full.no_fairplay {
        return None;
    }
    if let Some(dir) = std::env::var_os("COREFP_SRC").filter(|value| !value.is_empty()) {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    for candidate in [ctx.root.join("inputs/corefp"), ctx.root.join("out/corefp")] {
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

/// Whether the iOS user-space toolchain (SDK, ld64, stubs) is whole enough to build the GPU boot add-on.
fn ios_toolchain_ready(ctx: &Ctx) -> bool {
    let Some(bash) = worker_tool("bash") else {
        eprintln!("full: guest add-on skipped: bash is missing");
        return false;
    };
    let script = ctx.root.join("scripts/setup/ios-toolchain.sh");
    if !script.is_file() {
        eprintln!("full: guest add-on skipped: {} is missing", script.display());
        return false;
    }
    match Command::new(bash).arg(&script).current_dir(&ctx.root).env("PATH", tool_path()).output() {
        Ok(output) if output.status.success() => true,
        Ok(output) => {
            let text =
                format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
            let line = text
                .lines()
                .rev()
                .find(|line| line.starts_with("ios toolchain:"))
                .unwrap_or("iOS toolchain incomplete");
            eprintln!("full: guest add-on skipped: {line}");
            eprintln!("full: build it later after installing the iOS SDK/ld64/stubs (docs/building.md section 9), or pass --no-guest");
            false
        }
        Err(error) => {
            eprintln!("full: guest add-on skipped: could not run ios-toolchain.sh: {error}");
            false
        }
    }
}

/// Builds the GPU boot add-on into ctx.addon when requested. Returns whether a GPU bundle/plugin was built (the
/// image set can then use it) and whether an add-on file is available for ADT and disk.
fn build_guest(ctx: &Ctx, toolchain_ready: bool) -> Result<(bool, bool)> {
    let addon_default = default_addon(ctx);
    if ctx.full.no_guest {
        let ready = ctx.addon.is_file();
        if !ready && ctx.addon != addon_default {
            eprintln!(
                "full: --no-guest given and {} is missing; the disk will have no GPU add-on",
                ctx.addon.display()
            );
        }
        return Ok((false, ready));
    }
    if ctx.addon != addon_default && ctx.addon.is_file() {
        println!("full: using the given GPU boot add-on {}", ctx.addon.display());
        return Ok((false, true));
    }
    if !toolchain_ready {
        return Ok((false, ctx.addon.is_file()));
    }
    let out = ctx.root.join("out").join(format!("guest-{}", ctx.build));
    let mut args = vec![
        "all".to_string(),
        "--build".to_string(),
        ctx.build.clone(),
        "--out".to_string(),
        out.to_string_lossy().into_owned(),
    ];
    if fairplay_dir(ctx).is_none() {
        args.push("--no-fairplay".into());
    }
    if ctx.full.no_sapd {
        args.push("--no-sapd".into());
    }
    job::step("GPU boot add-on");
    let status = crate::build_guest::run(&ctx.root, &args);
    if status != 0 {
        return Err(format!("build guest all failed (exit {status})"));
    }
    let built = out.join("kernel.kc.gpuaddon");
    if !built.is_file() {
        return Err(format!("build guest all did not make {}", built.display()));
    }
    if built != ctx.addon {
        super::copy(&built, &ctx.addon)?;
        let name = ctx.addon.file_name().unwrap_or_default().to_string_lossy();
        let sidecar = ctx.addon.with_file_name(format!("{name}.cdhashes"));
        let hashes = built.with_file_name("kernel.kc.gpuaddon.cdhashes");
        if hashes.is_file() {
            super::copy(&hashes, &sidecar)?;
        }
    }
    Ok((true, ctx.addon.is_file()))
}

fn image_ready(ctx: &Ctx, ios: &IosBuild) -> Result<bool> {
    let manifest = ctx.images.join("manifest.json");
    if !manifest.is_file() {
        return Ok(false);
    }
    let doc: Value = serde_json::from_slice(&fs::read(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?)
        .map_err(|e| format!("{}: {e}", manifest.display()))?;
    if doc["build"].as_str() != Some(ios.id) {
        return Err(format!(
            "{} already holds an image set for {}, not {}; choose another --images or remove it",
            ctx.images.display(),
            doc["build"].as_str().unwrap_or("unknown"),
            ios.id
        ));
    }
    job::step("verify existing image set");
    match oneios_image::verify_set(text(&ctx.images)?, false) {
        Ok(said) => {
            println!("full: reusing verified image set {} ({said})", ctx.images.display());
            Ok(true)
        }
        Err(error) => Err(format!(
            "existing image set {} failed verification: {error}; remove it or pass another --images folder",
            ctx.images.display()
        )),
    }
}

fn build_image(ctx: &Ctx, ios: &IosBuild, guest_built: bool) -> Result<()> {
    if image_ready(ctx, ios)? {
        return Ok(());
    }
    if ctx.images.exists() {
        let non_empty =
            ctx.images.is_dir() && fs::read_dir(&ctx.images).is_ok_and(|mut entries| entries.next().is_some());
        if non_empty {
            return Err(format!(
                "{} is not a verified image set; remove it or choose another --images folder",
                ctx.images.display()
            ));
        }
    }
    let exe = std::env::current_exe().map_err(|e| format!("locate oneios-tool: {e}"))?;
    let profile = profile_path(ctx, ios);
    super::need(&profile, "the repository's IPSW profile")?;
    let mut args: Vec<String> = vec![
        "build".into(),
        "image".into(),
        profile.to_string_lossy().into_owned(),
        "--repo".into(),
        ctx.root.to_string_lossy().into_owned(),
        "--vm-backend".into(),
        "gunyah".into(),
        "--no-kernel".into(),
        "--out".into(),
        ctx.images.to_string_lossy().into_owned(),
    ];
    let bundle = ctx.root.join("out").join(format!("guest-{}", ctx.build)).join("NativeAdrenoMetal.bundle");
    let camera = ctx.root.join("out").join(format!("guest-{}", ctx.build)).join("camera");
    let mut allow_no_metal = true;
    if guest_built && bundle.is_dir() {
        args.extend(["--metal-plugin".into(), bundle.to_string_lossy().into_owned()]);
        if camera.is_dir() {
            args.extend(["--camera-plugin".into(), camera.to_string_lossy().into_owned()]);
        } else {
            args.push("--no-camera".into());
        }
        allow_no_metal = false;
    } else if bundle.is_dir() {
        args.extend(["--metal-plugin".into(), bundle.to_string_lossy().into_owned()]);
        if camera.is_dir() {
            args.extend(["--camera-plugin".into(), camera.to_string_lossy().into_owned()]);
        }
        allow_no_metal = false;
    } else {
        args.push("--no-camera".into());
    }
    let helpers = ctx.root.join("out/userland/helpers");
    if helpers.is_dir() {
        args.extend(["--helpers".into(), helpers.to_string_lossy().into_owned()]);
    }
    if let Some(dir) = fairplay_dir(ctx) {
        args.extend(["--patch-fairplay".into(), dir.to_string_lossy().into_owned()]);
    } else {
        args.push("--no-fairplay".into());
    }
    let sapd = ctx.root.join("out/sapd");
    if !ctx.full.no_sapd && sapd.is_dir() {
        args.extend(["--patch-sapd".into(), sapd.to_string_lossy().into_owned()]);
    } else {
        args.push("--no-sapd".into());
    }
    job::step("image set");
    let mut command = Command::new(exe);
    command.args(&args).current_dir(&ctx.root).env("PATH", tool_path()).env("JOBS", ctx.jobs.to_string());
    if allow_no_metal {
        command.env("ONEIOS_ALLOW_NO_METAL", "1");
    }
    let status = command.status().map_err(|e| format!("build image: {e}"))?;
    if !status.success() {
        return Err(format!("build image failed ({status})"));
    }
    super::need(&ctx.images.join("manifest.json"), "the image build")?;
    Ok(())
}

fn kernel_inputs(ctx: &Ctx, ios: &IosBuild) -> Result<()> {
    let profile = profile_path(ctx, ios);
    let pin_path = ctx.root.join("kernel/unixnu/profiles/os").join(ios.os_profile).join("profile.toml");
    let pin = oneios_prelink::build::pinned(text(&pin_path)?).map_err(|e| format!("{e:#}"))?;
    job::step("kernel inputs");
    crate::build_kernel::prepare_inputs(&ctx.root, &ctx.build, text(&profile)?, &pin, ctx.jobs)?;
    super::need(&ctx.root.join("out/kernel-inputs").join(&ctx.build).join("devicetree.bin"), "kernel inputs")?;
    Ok(())
}

fn check_kernel_record(xnu: &Path, ios: &IosBuild) -> Result<()> {
    let record = xnu.with_file_name("xnu.macho.build.json");
    let doc: Value = serde_json::from_slice(&fs::read(&record).map_err(|e| format!("{}: {e}", record.display()))?)
        .map_err(|e| format!("{}: {e}", record.display()))?;
    if doc["profile"] != ios.os_profile || doc["defconfig"] != "oneios_defconfig" || doc["config"]["XNU_HOSTED"] == "y"
    {
        return Err(format!("{} is not a native-EL1 {} oneios_defconfig build", record.display(), ios.id));
    }
    if let Some(expected) = doc["sha256"].as_str() {
        let got = super::sha256_file(xnu)?;
        if got != expected {
            return Err(format!("{} is not {} (SHA-256 {got})", xnu.display(), expected));
        }
    }
    Ok(())
}

fn native_kernel(ctx: &Ctx, ios: &IosBuild) -> Result<PathBuf> {
    let work = ctx.work("native-kernel");
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let target = work.join("native");
    let anchor = ctx.verified_root().join("RootAnchor.c");
    super::need(&anchor, "oneios-tool build gunyah policies writes RootAnchor.c first")?;
    let bash = worker_tool("bash").ok_or("native kernel build: bash is missing")?;
    let exe = std::env::current_exe().map_err(|e| format!("locate oneios-tool: {e}"))?;
    job::step(&format!("native Gunyah kernel for iOS {} ({})", ios.version, ios.id));
    crate::build_ikernel::logged(
        Command::new(&bash)
            .arg(ctx.root.join("kernel/build-native-vm.sh"))
            .current_dir(&ctx.root)
            .env("KERNEL_OUT", &target)
            .env("KERNEL_DEFCONFIG", "oneios_defconfig")
            .env("ONEIOS_OS_PROFILE", ios.os_profile)
            .env("ONEIOS_TOOL", &exe)
            .env("GUNYAH_OVERLAY", "1")
            .env("ONEIOS_GUNYAH_ANCHOR", &anchor)
            .env("JOBS", ctx.jobs.to_string())
            .env("PATH", tool_path()),
        &ctx.log(&format!("native-kernel-{}", ios.id)),
        "native Gunyah kernel",
        |_| {},
    )?;
    let xnu = target.join("current/xnu.macho");
    super::need(&xnu, "kernel/build-native-vm.sh's output")?;
    check_kernel_record(&xnu, ios)?;
    Ok(xnu)
}

fn prelink_native(ctx: &Ctx, ios: &IosBuild, xnu: &Path) -> Result<()> {
    let work = ctx.work("native-kernel");
    let kb = work.join("kb");
    let _ = fs::remove_dir_all(&kb);
    fs::create_dir_all(&kb).map_err(|e| format!("{}: {e}", kb.display()))?;
    for (name, source) in oneios_phone::kb::sources(&ctx.root, ios.id).map_err(|e| format!("{e:#}"))? {
        let dest = kb.join(&name);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        if name == "pairs.json" {
            let text = fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?;
            fs::write(&dest, seed::native_pairs(&text)).map_err(|e| format!("{}: {e}", dest.display()))?;
        } else {
            super::copy(&source, &dest)?;
        }
    }
    let cache = ctx.root.join("out/kernel-inputs").join(&ctx.build).join("kernelcache.macho");
    super::need(&cache, "kernel inputs")?;
    if ctx.kernel_kc.file_name() != Some(std::ffi::OsStr::new("kernel.kc")) {
        return Err(format!("--kernel-kc must be named kernel.kc (got {})", ctx.kernel_kc.display()));
    }
    let out = ctx.kernel_kc.parent().ok_or("--kernel-kc has no parent folder")?.to_path_buf();
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut more = Vec::new();
    for name in ["lead.json", "user.json"] {
        let path = kb.join(name);
        if path.is_file() {
            more.push(text(&path)?.to_owned());
        }
    }
    job::step("native kernel prelink");
    let args = oneios_prelink::build::Args {
        kernel: text(xnu)?.to_owned(),
        kernelcache: text(&cache)?.to_owned(),
        profile: text(&kb.join("profile.toml"))?.to_owned(),
        reviewed: text(&kb.join("reviewed.json"))?.to_owned(),
        more_reviewed: more,
        pairs: text(&kb.join("pairs.json"))?.to_owned(),
        stubs: text(&kb.join("stubs.json"))?.to_owned(),
        xnuprelink: text(&kb.join("match"))?.to_owned(),
        reference: None,
        out: text(&out)?.to_owned(),
        repo: Some(text(&ctx.root)?.to_owned()),
        no_git: false,
        oneios_commit: None,
        xnuprelink_commit: None,
        remove_work: true,
        native: true,
    };
    let built = oneios_prelink::build::build(&args).map_err(|e| format!("prelink Gunyah kernel: {e:#}"))?;
    println!("prelink: {} ({} bytes, sha256 {}...)", ctx.kernel_kc.display(), built.bytes, &built.sha256[..16]);
    super::need(&ctx.kernel_kc, "the native prelink")?;
    Ok(())
}

/// A host directory that already has every file `build package --with-gunyah` packs, for example built on a PC
/// and copied to a phone. GUNYAH_HOST_DIR names it; full then skips the host build.
fn prebuilt_host(_ctx: &Ctx) -> Result<Option<PathBuf>> {
    let Some(dir) = std::env::var_os("GUNYAH_HOST_DIR").map(PathBuf::from).filter(|dir| !dir.as_os_str().is_empty())
    else {
        return Ok(None);
    };
    let missing: Vec<&str> =
        crate::build_package::GUNYAH_HOST_FILES.iter().copied().filter(|name| !dir.join(name).is_file()).collect();
    if missing.is_empty() {
        println!("full: using the prebuilt host directory {} (GUNYAH_HOST_DIR)", dir.display());
        Ok(Some(dir))
    } else {
        Err(format!(
            "GUNYAH_HOST_DIR={} is incomplete (missing {}); build it with `build gunyah host` or unset GUNYAH_HOST_DIR",
            dir.display(),
            missing.join(", ")
        ))
    }
}

fn build_host(ctx: &Ctx) -> Result<()> {
    if prebuilt_host(ctx)?.is_some() {
        return Ok(());
    }
    if ctx.jobs > 1 {
        build_independent(ctx, &["crosvm", "edk2", "host-mods", "hugepage"])
    } else {
        for component in [Component::Crosvm, Component::Edk2, Component::HostMods, Component::Hugepage] {
            execute(ctx, component)?;
        }
        Ok(())
    }
}

/// `--reuse-kernel`: an existing native kernel.kc and its prelink build record, checked against each other and the
/// iOS build. Lets a phone without a native XNU cross-toolchain reuse a kernel prelinked on a PC.
fn reusable_kernel(ctx: &Ctx, ios: &IosBuild) -> Result<Option<PathBuf>> {
    if !ctx.full.reuse_kernel {
        return Ok(None);
    }
    if !ctx.kernel_kc.is_file() {
        return Err(format!("--reuse-kernel: {} is missing", ctx.kernel_kc.display()));
    }
    let record_path = ctx.kernel_kc.with_file_name("kernel.kc.build.json");
    let record: Value = serde_json::from_slice(
        &fs::read(&record_path).map_err(|e| format!("--reuse-kernel: {}: {e}", record_path.display()))?,
    )
    .map_err(|e| format!("--reuse-kernel: {}: {e}", record_path.display()))?;
    let want = record["sha256"].as_str().ok_or("--reuse-kernel: kernel.kc.build.json has no sha256")?;
    let got = super::sha256_file(&ctx.kernel_kc)?;
    if got != want {
        return Err(format!(
            "--reuse-kernel: {} has SHA-256 {got}, its build record says {want}",
            ctx.kernel_kc.display()
        ));
    }
    let profile = ctx.root.join("kernel/unixnu/profiles/os").join(ios.os_profile).join("profile.toml");
    let pin = oneios_prelink::build::pinned(text(&profile)?).map_err(|e| format!("{e:#}"))?;
    let cache_sha = record["inputs"]["kernelcache"]["sha256"].as_str().unwrap_or("");
    if cache_sha != pin {
        return Err(format!(
            "--reuse-kernel: its build record was made against kernelcache {cache_sha}, iOS {} ({}) pins {pin}",
            ios.version, ios.id
        ));
    }
    let kernel = record["inputs"]["kernel"]["path"].as_str().unwrap_or("");
    if !kernel.is_empty() {
        let name = Path::new(kernel).file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name != "xnu.macho" {
            return Err(format!("--reuse-kernel: the build record names kernel {kernel}, expected a native xnu.macho"));
        }
    }
    // The record's kernel path is checked against a native build only when xnu.macho is still beside it; the prelink
    // record itself carries no profile, so look for the native build record when available.
    for candidate in [
        ctx.kernel_kc.with_file_name("xnu.macho.build.json"),
        ctx.work("native-kernel").join("native/current/xnu.macho.build.json"),
    ] {
        if candidate.is_file() {
            let doc: Value =
                serde_json::from_slice(&fs::read(&candidate).map_err(|e| format!("{}: {e}", candidate.display()))?)
                    .map_err(|e| format!("{}: {e}", candidate.display()))?;
            if doc["profile"] != ios.os_profile || doc["config"]["XNU_HOSTED"] == "y" {
                return Err(format!("--reuse-kernel: {} is not the native {} kernel", candidate.display(), ios.id));
            }
        }
    }
    println!("full: reusing the native kernel {}", ctx.kernel_kc.display());
    Ok(Some(ctx.kernel_kc.clone()))
}

/// Copies the GPU boot add-on and its CDHash list into `out/gunyah/addon/<build>/`, the layout
/// `build package --with-gunyah` takes as `GUNYAH_ADDON_DIR`. Returns the directory when the pair is there; None
/// when there is no add-on (the caller then leaves the guest setup kit out of the runtime package).
fn stage_guest_addon(ctx: &Ctx, ios: &IosBuild) -> Result<Option<PathBuf>> {
    if !ctx.addon.is_file() {
        return Ok(None);
    }
    let name = ctx.addon.file_name().unwrap_or_default().to_string_lossy();
    let hashes = ctx.addon.with_file_name(format!("{name}.cdhashes"));
    if !hashes.is_file() {
        return Err(format!("the GPU boot add-on needs its CDHash list beside it: {} is missing", hashes.display()));
    }
    let dir = ctx.out.join("addon").join(ios.id);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    super::copy(&ctx.addon, &dir.join("gpuaddon"))?;
    super::copy(&hashes, &dir.join("gpuaddon.cdhashes"))?;
    Ok(Some(ctx.out.join("addon")))
}

/// Builds the native kernel seed the OneOS app uses to prepare the guest on the phone (`build gunyah prepare`).
/// Needs the loaders already built and a GPU boot add-on for this iOS build; without the add-on the runtime package
/// stays without the guest kit (the phone cannot make a boot disk without its Metal/compat plug-ins).
fn build_guest_kit(ctx: &Ctx, ios: &'static IosBuild) -> Result<bool> {
    if !ctx.out.join("loaders/manifest.json").is_file() {
        return Err("Gunyah guest kit needs the EFI loaders built first".into());
    }
    if stage_guest_addon(ctx, ios)?.is_none() {
        println!(
            "full: Gunyah guest kit skipped: no GPU boot add-on at {} (build one with `build guest` or pass --addon)",
            ctx.addon.display()
        );
        return Ok(false);
    }
    job::step(&format!("Gunyah guest kit for iOS {} ({})", ios.version, ios.id));
    seed::build_seeds(ctx, &[ios])?;
    Ok(true)
}

fn build_package(ctx: &Ctx, guest_kit: bool) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| format!("locate oneios-tool: {e}"))?;
    job::step("runtime package");
    let host = std::env::var_os("GUNYAH_HOST_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| ctx.host());
    let mut command = Command::new(exe);
    command
        .current_dir(&ctx.root)
        .args(["build", "package", "--with-gunyah", &ctx.full.package_version])
        .env("PATH", tool_path())
        .env("GUNYAH_HOST_DIR", host)
        .env("JOBS", ctx.jobs.to_string());
    if guest_kit {
        // The app's root script checks the kit manifests beside a boot add-on and the release kernel pair it
        // validates the runtime with before running `prepare`. The native seed kernel is the recorded, distributable
        // template for this build; its build record and the add-on pair satisfy that check without a hosted kernel.
        command
            .env("KERNEL_DIR", ctx.out.join("kernel-seed").join(&ctx.build))
            .env("ONEIOS_GPUADDON", &ctx.addon)
            .env("GUNYAH_LOADERS_DIR", ctx.out.join("loaders"))
            .env("GUNYAH_KERNEL_SEED_DIR", ctx.out.join("kernel-seed"))
            .env("GUNYAH_ADDON_DIR", ctx.out.join("addon"));
    }
    let status = command.status().map_err(|e| format!("build package: {e}"))?;
    if !status.success() {
        return Err(format!("build package --with-gunyah failed ({status})"));
    }
    Ok(())
}

pub(crate) fn run(ctx: &Ctx) -> Result<()> {
    let ios = ios_build(&ctx.build).ok_or_else(|| format!("no Gunyah build profile for {}", ctx.build))?;
    println!("full: building Gunyah for iOS {} ({})", ios.version, ios.id);
    let _ = STAGES;
    let reused_kernel = reusable_kernel(ctx, ios)?;
    setup::prepare(ctx, false, true)?;
    // The iOS user-space toolchain is optional: without it full builds no GPU add-on (and does not fetch the large
    // GPU reference repositories), while the rest of the guest still builds.
    let guest_ready = !ctx.full.no_guest && ios_toolchain_ready(ctx);
    if guest_ready {
        setup::prepare_guest_refs(ctx)?;
    }
    let (guest_built, addon_ready) = build_guest(ctx, guest_ready)?;
    build_image(ctx, ios, guest_built)?;
    kernel_inputs(ctx, ios)?;
    policies::build(ctx)?;
    if reused_kernel.is_none() {
        let xnu = native_kernel(ctx, ios)?;
        prelink_native(ctx, ios, &xnu)?;
    }
    firmware::loaders(ctx)?;
    let guest_kit = if ctx.full.no_package {
        false
    } else if addon_ready {
        build_guest_kit(ctx, ios)?
    } else {
        println!(
            "full: Gunyah guest kit skipped: no GPU boot add-on at {} (build one with `build guest` or pass --addon)",
            ctx.addon.display()
        );
        false
    };
    build_host(ctx)?;
    execute(ctx, Component::Adt)?;
    firmware::disk(ctx)?;
    if !ctx.full.no_package {
        build_package(ctx, guest_kit)?;
    } else {
        println!("full: runtime package skipped (--no-package)");
    }
    println!("full: done");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_full_pipeline_puts_policies_before_the_native_kernel_and_disk_last() {
        let pos = |name: &str| STAGES.iter().position(|stage| *stage == name).unwrap();
        assert!(pos("setup") < pos("guest"));
        assert!(pos("image") < pos("policies"));
        assert!(pos("policies") < pos("native-kernel"));
        assert!(pos("native-kernel") < pos("prelink"));
        assert!(pos("prelink") < pos("disk"));
        assert!(pos("adt") < pos("disk"));
        assert!(pos("loaders") < pos("kernel-seed"));
        assert!(pos("kernel-seed") < pos("package"));
        assert!(pos("host") < pos("package"));
        assert_eq!(*STAGES.last().unwrap(), "package");
    }

    #[test]
    fn the_guest_kit_addon_is_copied_under_its_build_or_skipped_without_a_pair() {
        let root = std::env::temp_dir().join(format!("oneios-full-kit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let ios = ios_build("24A446").unwrap();
        let mut ctx = Ctx {
            root: root.clone(),
            out: root.join("out/gunyah"),
            build: "24A446".into(),
            seeds: vec![ios],
            images: root.join("images"),
            kernel_kc: root.join("kernel.kc"),
            addon: root.join("kernel.kc.gpuaddon"),
            serial: None,
            data_gb: 16,
            force: false,
            jobs: 1,
            local_stage: false,
            full: super::super::FullOptions::default(),
        };
        assert_eq!(stage_guest_addon(&ctx, ios).unwrap(), None);
        fs::create_dir_all(&root).unwrap();
        fs::write(&ctx.addon, b"NGPUADD2").unwrap();
        assert!(stage_guest_addon(&ctx, ios).unwrap_err().contains("CDHash list"));
        fs::write(ctx.addon.with_file_name("kernel.kc.gpuaddon.cdhashes"), "a".repeat(40)).unwrap();
        let dir = stage_guest_addon(&ctx, ios).unwrap().unwrap();
        assert_eq!(dir, ctx.out.join("addon"));
        assert!(dir.join("24A446/gpuaddon").is_file());
        assert!(dir.join("24A446/gpuaddon.cdhashes").is_file());
        ctx.addon = root.join("missing");
        assert_eq!(stage_guest_addon(&ctx, ios).unwrap(), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn image_and_addon_defaults_are_the_section_9_paths() {
        let root = Path::new("/repo");
        let ctx = Ctx {
            root: root.to_path_buf(),
            out: root.join("out/gunyah"),
            build: "24A446".into(),
            seeds: Vec::new(),
            images: root.join("out/image-gunyah/24A446"),
            kernel_kc: root.join("out/kernel-native-vm/24A446/kernel.kc"),
            addon: root.join("out/guest-24A446/kernel.kc.gpuaddon"),
            serial: None,
            data_gb: 16,
            force: false,
            jobs: 1,
            local_stage: false,
            full: super::super::FullOptions::default(),
        };
        assert_eq!(default_addon(&ctx), ctx.addon);
        assert_eq!(ctx.kernel_kc.parent().unwrap(), root.join("out/kernel-native-vm/24A446"));
    }

    #[test]
    fn a_reused_kernel_must_match_its_build_record_and_be_native() {
        let root = std::env::temp_dir().join(format!("oneios-full-reuse-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let kc = root.join("kernel.kc");
        fs::write(&kc, b"native collection").unwrap();
        let sha = super::super::sha256_file(&kc).unwrap();
        let profile = root.join("kernel/unixnu/profiles/os/ios-27.0.1-24A446/profile.toml");
        fs::create_dir_all(profile.parent().unwrap()).unwrap();
        fs::write(&profile, "[kernel.prelink]\nkernelcache_sha256 = \"abc\"\n").unwrap();
        fs::write(
            root.join("kernel.kc.build.json"),
            serde_json::json!({"sha256": sha, "inputs": {"kernel": {"path": "/x/xnu.macho"}, "kernelcache": {"sha256": "abc"}}}).to_string(),
        )
        .unwrap();
        let ios = ios_build("24A446").unwrap();
        let ctx = Ctx {
            root: root.clone(),
            out: root.join("out/gunyah"),
            build: "24A446".into(),
            seeds: Vec::new(),
            images: root.join("images"),
            kernel_kc: kc.clone(),
            addon: root.join("addon"),
            serial: None,
            data_gb: 16,
            force: false,
            jobs: 1,
            local_stage: false,
            full: super::super::FullOptions { reuse_kernel: true, ..Default::default() },
        };
        assert_eq!(reusable_kernel(&ctx, ios).unwrap(), Some(kc.clone()));
        let mut ctx = ctx;
        fs::write(&kc, b"changed").unwrap();
        assert!(reusable_kernel(&ctx, ios).unwrap_err().contains("build record says"));
        fs::write(&kc, b"native collection").unwrap();
        fs::write(
            root.join("xnu.macho.build.json"),
            serde_json::json!({"profile": "ios-27.0.1-24A446", "config": {"XNU_HOSTED": "y"}}).to_string(),
        )
        .unwrap();
        assert!(reusable_kernel(&ctx, ios).unwrap_err().contains("not the native"));
        ctx.full.reuse_kernel = false;
        assert_eq!(reusable_kernel(&ctx, ios).unwrap(), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fairplay_is_only_reported_when_opted_out_or_absent() {
        let root = std::env::temp_dir().join(format!("oneios-full-fairplay-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut ctx = Ctx {
            root: root.clone(),
            out: root.join("out/gunyah"),
            build: "24A446".into(),
            seeds: Vec::new(),
            images: root.join("images"),
            kernel_kc: root.join("kernel.kc"),
            addon: root.join("addon"),
            serial: None,
            data_gb: 16,
            force: false,
            jobs: 1,
            local_stage: false,
            full: super::super::FullOptions::default(),
        };
        ctx.full.no_fairplay = true;
        assert!(fairplay_dir(&ctx).is_none());
        ctx.full.no_fairplay = false;
        assert!(fairplay_dir(&ctx).is_none());
        fs::create_dir_all(root.join("inputs/corefp")).unwrap();
        assert_eq!(fairplay_dir(&ctx).unwrap(), root.join("inputs/corefp"));
        fs::remove_dir_all(&root).unwrap();
    }
}
