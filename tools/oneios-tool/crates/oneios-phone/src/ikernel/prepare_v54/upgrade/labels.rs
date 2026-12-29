//! Populate Android's own restorecon cache while One UI is up. A failure elsewhere
//! in init's recursive /data pass can prevent it from saving even this subtree's
//! digest. Never manufacture security.sehash or force a walk past a matching one.
use super::{directory, find_old_slots, old::no_mounts, regular, source_build, stopped};
use crate::adb::STAGE;
use anyhow::{ensure, Context, Result};
use oneios_common::progress::TaskProgress;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Called under the stage lock after a verified V54 install, update or repair.
/// Contexts are path-specific, so wait for publication at the final name.
/// The optimization must never turn a successful installation into a failed one.
pub(in crate::ikernel::prepare_v54) fn refresh_labels(stage: &Path) {
    if !cfg!(target_os = "android") || stage != Path::new(STAGE) {
        return;
    }
    if let Err(err) = refresh_roots(stage, 0, |root| restore(root, Path::new("/system/bin/restorecon"), cached)) {
        eprintln!("iKernel: skipping Android label cache: {err:#}");
    }
}

fn refresh_roots(stage: &Path, owner: u32, mut restore: impl FnMut(&Path) -> Result<()>) -> Result<()> {
    let base = directory(stage)?;
    ensure!(base.uid() == owner && base.mode() & 0o022 == 0, "unsafe stage");
    stopped(stage)?;
    no_mounts(stage)?;
    let mut apply = |root: &Path| -> Result<()> {
        let meta = directory(root)?;
        ensure!(meta.uid() == owner && meta.mode() & 0o022 == 0 && meta.dev() == base.dev(), "unsafe root");
        regular(&root.join(".system-volume"))?;
        regular(&root.join("private/var/.data-volume"))?;
        println!("iKernel: checking Android SELinux labels for {}", root.display());
        let progress = TaskProgress::new("Check Android labels on the iKernel root");
        progress.set(0);
        match restore(root) {
            Ok(()) => {
                progress.finish();
                println!("iKernel: Android restorecon cache present for {}", root.display());
            }
            Err(err) => {
                progress.fail("Android label cache unavailable");
                eprintln!("iKernel: Android boot may still scan {}: {err:#}", root.display());
            }
        }
        Ok(())
    };
    apply(&stage.join("ikernel-root"))?;
    // A retained rollback copy can be just as large as the active installation.
    for slot in find_old_slots(stage)? {
        let Ok(meta) = directory(&slot) else { continue };
        if meta.uid() != owner || meta.mode() & 0o077 != 0 || meta.dev() != base.dev() {
            continue;
        }
        let root = slot.join("root");
        if source_build(stage, &root).is_ok() {
            if let Err(err) = apply(&root) {
                eprintln!("iKernel: skipping Android label cache for {}: {err:#}", root.display());
            }
        }
    }
    Ok(())
}

fn restore(root: &Path, tool: &Path, cached: impl FnOnce(&File) -> bool) -> Result<()> {
    let dir = File::open(root)?;
    // Keep guest filenames out of the switch log. Android does a physical,
    // single-filesystem traversal and decides whether its saved digest matches.
    let status = Command::new(tool)
        .arg("-R")
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("running Android restorecon")?;
    ensure!(status.success(), "restorecon failed ({status})");
    // libselinux can report a failed setxattr only to logcat and return success.
    ensure!(cached(&dir), "no security.sehash after restorecon");
    Ok(())
}

#[cfg(any(target_os = "android", target_os = "linux"))]
fn cached(dir: &File) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is held open and a zero-size query needs no output buffer.
    let len = unsafe { libc::fgetxattr(dir.as_raw_fd(), c"security.sehash".as_ptr(), std::ptr::null_mut(), 0) };
    len == 20
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn cached(_: &File) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ikernel::prepare_v54::{guest, tests::fixture, PROFILE_24C69_TOML, TREE_24C69_SHA, TREE_24C69_SIZE};
    use std::fs;
    use std::os::unix::fs::{symlink, DirBuilderExt, PermissionsExt};

    fn install(root: &Path) {
        fs::create_dir_all(root.join("private/var")).unwrap();
        fs::set_permissions(root, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join(".system-volume"), b"").unwrap();
        fs::write(root.join("private/var/.data-volume"), b"").unwrap();
    }

    #[test]
    fn only_the_published_root_and_verified_private_copies_are_labeled() {
        let (stage, _guard) = fixture();
        let active = stage.join("ikernel-root");
        let slot = stage.join(".v54-24C69");
        let copy = slot.join("root");
        fs::DirBuilder::new().mode(0o700).create(&slot).unwrap();
        install(&active);
        install(&copy);
        let tree = copy.join(guest::TREE);
        fs::create_dir_all(tree.parent().unwrap()).unwrap();
        fs::write(&tree, b"fixture").unwrap();
        let (size, hash) = oneios_common::sha256_file(&tree).unwrap();
        fs::create_dir_all(copy.join("System/Library/CoreServices")).unwrap();
        fs::write(
            copy.join("System/Library/CoreServices/SystemVersion.plist"),
            r#"<plist version="1.0"><dict><key>ProductBuildVersion</key><string>24C69</string></dict></plist>"#,
        )
        .unwrap();
        let firmware = slot.join("firmware");
        fs::DirBuilder::new().mode(0o700).create(&firmware).unwrap();
        let profile = std::str::from_utf8(PROFILE_24C69_TOML)
            .unwrap()
            .replace(&TREE_24C69_SIZE.to_string(), &size.to_string())
            .replace(TREE_24C69_SHA, &hash);
        fs::write(firmware.join("profile.toml"), profile).unwrap();
        install(&stage.join("custom"));
        install(&stage.join(".ikernel-prepare/root"));
        symlink(&slot, stage.join(".v54-99X2")).unwrap();
        let run = || {
            let mut calls = Vec::new();
            refresh_roots(&stage, stage.metadata().unwrap().uid(), |root| {
                calls.push(root.to_owned());
                // A cache failure must neither fail preparation nor suppress the other tree.
                anyhow::bail!("unavailable")
            })
            .unwrap();
            calls
        };
        assert_eq!(run(), [active.clone(), copy]);
        fs::write(tree, b"unverified").unwrap();
        assert_eq!(run(), [active]);
    }

    #[test]
    fn redirected_incomplete_or_writable_roots_and_uncertain_sessions_are_untouched() {
        let (stage, _guard) = fixture();
        let owner = stage.metadata().unwrap().uid();
        let root = stage.join("ikernel-root");
        let outside = stage.join("custom");
        let refused = || assert!(refresh_roots(&stage, owner, |_| panic!("unsafe restorecon")).is_err());
        install(&outside);
        symlink(&outside, &root).unwrap();
        refused();
        fs::remove_file(&root).unwrap();
        fs::create_dir(&root).unwrap();
        refused();
        install(&root);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o775)).unwrap();
        refused();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir(stage.join("session")).unwrap();
        symlink(root.join(".system-volume"), stage.join("session/xnuhost.pid")).unwrap();
        refused();
    }

    #[test]
    fn android_checks_the_digest_and_command_success_alone_is_insufficient() {
        let (stage, _guard) = fixture();
        let root = stage.join("ikernel-root");
        install(&root);
        let tool = stage.join("restorecon");
        fs::write(
            &tool,
            r#"#!/bin/sh
[ "$#" = 2 ] && [ "$1" = -R ] && [ "$2" = "${0%/*}/ikernel-root" ] || exit 2
"#,
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        restore(&root, &tool, |dir| dir.metadata().unwrap().ino() == root.metadata().unwrap().ino()).unwrap();
        assert!(restore(&root, &tool, cached).unwrap_err().to_string().contains("security.sehash"));
        fs::write(&tool, "#!/bin/sh\nexit 1\n").unwrap();
        assert!(restore(&root, &tool, |_| true).is_err());
        fs::remove_file(&tool).unwrap();
        assert!(restore(&root, &tool, |_| true).is_err());
    }
}
