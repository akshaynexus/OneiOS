//! Install the staged release's boot add-on and refresh an existing SAPD kit from local public files.
use crate::adb::{Adb, STAGE};
use anyhow::{ensure, Context, Result};
use std::path::Path;

const FILES: [&str; 10] = [
    "NOTICE",
    "lib/libhakios-mescal.dylib",
    "lib/libhakios-store.dylib",
    "lib/liboneios-activation.dylib",
    "lib/liboneios-appleid.dylib",
    "lib/liboneios-fairplay.dylib",
    "lib/liboneios-location.dylib",
    "oneios-init",
    "oneios-oslog",
    "sapd-ios",
];

fn inventory(dir: &Path) -> Result<Vec<String>> {
    for folder in [dir.to_owned(), dir.join("lib")] {
        ensure!(folder.symlink_metadata()?.is_dir(), "not a kit directory: {}", folder.display());
    }
    FILES
        .iter()
        .map(|name| {
            let path = dir.join(name);
            let meta = path.symlink_metadata().with_context(|| format!("missing {}", path.display()))?;
            ensure!(meta.is_file() && (1..=64 * 1024 * 1024).contains(&meta.len()), "invalid kit file {name}");
            Ok(oneios_common::sha256_hex(&std::fs::read(path)?))
        })
        .collect()
}

const REFRESH: &str = r#"
set -eu
cd -P "$stage"
[ "$(pwd -P)" = "$stage" ] && [ -d sapd-kit ] && [ ! -L sapd-kit ] && [ -d sapd-kit/lib ] && [ ! -L sapd-kit/lib ] || exit 1
umask 077
kit=$(mktemp -d "$stage/sapd-refresh.XXXXXX")
trap 'rm -rf "$kit"' EXIT
assets=sapd-home/Library/Caches/ipatool/sap/apple-assets-v2
[ "$(realpath "sapd-kit/$assets")" = "$stage/sapd-kit/$assets" ] || exit 1
mkdir -p "$kit/lib" "$kit/$assets"
[ ! -f sapd-kit/oneios-ipa ] || cp sapd-kit/oneios-ipa "$kit/oneios-ipa"
[ ! -f sapd-kit/disable-sapd ] || : > "$kit/disable-sapd"
for f in CommerceKit CommerceCore CoreFP CoreFP.icxs; do
    src="sapd-kit/$assets/$f"
    [ -f "$src" ] && [ ! -L "$src" ] || exit 1
    cp "$src" "$kit/$assets/$f"
done
"#;

fn action(tmp: &str, sums: &[String], ipa: Option<&str>) -> String {
    assert_eq!(sums.len(), FILES.len());
    let mut script = format!("stage={STAGE}\n{REFRESH}");
    for (i, (path, hash)) in FILES.iter().zip(sums).enumerate() {
        let mode = if *path == "NOTICE" { "0644" } else { "0755" };
        script += &format!(
            "[ ! -d sapd-kit/{path} ] || exit 1\ncp {tmp}/{i} \"$kit/{path}\"\nchmod {mode} \"$kit/{path}\"\n\
             echo \"{hash}  $kit/{path}\" | sha256sum -c -\n"
        );
    }
    if let Some(hash) = ipa {
        // A replacement installer: the existing one in the kit was copied above, this one takes its place.
        script += &format!(
            "cp {tmp}/ipa \"$kit/oneios-ipa\"\nchmod 0755 \"$kit/oneios-ipa\"\necho \"{hash}  $kit/oneios-ipa\" | sha256sum -c -\n"
        );
    }
    // Use the same verified image, trust and manifest updates as the OneOS app.
    script += "sh bin/oneios_root.sh addon-merge replace </dev/null\n";
    script += "sh bin/oneios_root.sh sapd-place \"$kit\" </dev/null\n";
    for path in FILES {
        script += &format!("mv -f \"$kit/{path}\" sapd-kit/{path}\n");
    }
    if ipa.is_some() {
        script += "mv -f \"$kit/oneios-ipa\" sapd-kit/oneios-ipa\n";
    }
    script
}

const ASSETS: &str = "sapd-home/Library/Caches/ipatool/sap/apple-assets-v2";
const ASSET_FILES: [&str; 4] = ["CommerceKit", "CommerceCore", "CoreFP", "CoreFP.icxs"];

/// The script of a first install: builds the kit folder from the pushed files (`tmp/0..`, then the four assets, then the
/// optional installer), checks every digest, merges the runtime's add-on, places the SAPD add-on and only then keeps
/// the kit as `sapd-kit/`. Refuses when `sapd-kit/` already exists (that is `refresh-addons`).
fn install_action(tmp: &str, sums: &[String], asset_sums: &[String], ipa: Option<&str>, disable_sapd: bool) -> String {
    assert_eq!(sums.len(), FILES.len());
    assert_eq!(asset_sums.len(), ASSET_FILES.len());
    let mut script = format!(
        "stage={STAGE}\nset -eu\ncd -P \"$stage\"\n[ \"$(pwd -P)\" = \"$stage\" ] && [ ! -e sapd-kit ] || exit 1\numask 077\n\
         kit=$(mktemp -d \"$stage/sapd-install.XXXXXX\")\ntrap 'rm -rf \"$kit\"' EXIT\n\
         mkdir -p \"$kit/lib\" \"$kit/{ASSETS}\"\n"
    );
    for (i, (path, hash)) in FILES.iter().zip(sums).enumerate() {
        let mode = if *path == "NOTICE" { "0644" } else { "0755" };
        script += &format!(
            "cp {tmp}/{i} \"$kit/{path}\"\nchmod {mode} \"$kit/{path}\"\necho \"{hash}  $kit/{path}\" | sha256sum -c -\n"
        );
    }
    for (i, (name, hash)) in ASSET_FILES.iter().zip(asset_sums).enumerate() {
        let dest = format!("$kit/{ASSETS}/{name}");
        script +=
            &format!("cp {tmp}/a{i} \"{dest}\"\nchmod 0644 \"{dest}\"\necho \"{hash}  {dest}\" | sha256sum -c -\n");
    }
    if let Some(hash) = ipa {
        script += &format!("cp {tmp}/ipa \"$kit/oneios-ipa\"\nchmod 0755 \"$kit/oneios-ipa\"\necho \"{hash}  $kit/oneios-ipa\" | sha256sum -c -\n");
    }
    if disable_sapd {
        script += ": > \"$kit/disable-sapd\"\n";
    }
    script += "sh bin/oneios_root.sh addon-merge replace </dev/null\n";
    script += "sh bin/oneios_root.sh sapd-place \"$kit\" </dev/null\n";
    script += &format!("mkdir -p sapd-kit/lib \"sapd-kit/{ASSETS}\"\n");
    for path in FILES {
        script += &format!("mv -f \"$kit/{path}\" sapd-kit/{path}\n");
    }
    for name in ASSET_FILES {
        script += &format!("mv -f \"$kit/{ASSETS}/{name}\" \"sapd-kit/{ASSETS}/{name}\"\n");
    }
    if ipa.is_some() {
        script += "mv -f \"$kit/oneios-ipa\" sapd-kit/oneios-ipa\n";
    }
    if disable_sapd {
        script += "mv -f \"$kit/disable-sapd\" sapd-kit/disable-sapd\n";
    }
    script
}

/// `phone install-addons --kit DIR [--ipa FILE] [--disable-sapd]`: the first placing of the SAPD kit (and the on-device
/// IPA installer) from a kit fetched on the PC, with iOS stopped. Only the stage under /data/local/tmp/oneios is written
/// (sapd-kit/, then image/'s add-on, owner trust and manifest through the app's own root verbs, which check them).
pub(crate) fn install(adb: &Adb, dir: &str, ipa: Option<&str>, disable_sapd: bool) -> Result<()> {
    let root = Path::new(dir);
    let sums = inventory(root)?;
    let mut asset_sums = Vec::new();
    for name in ASSET_FILES {
        let path = root.join(ASSETS).join(name);
        let meta = path.symlink_metadata().with_context(|| format!("missing {}", path.display()))?;
        ensure!(meta.is_file() && (1..=64 * 1024 * 1024).contains(&meta.len()), "invalid asset {name}");
        asset_sums.push(oneios_common::sha256_hex(&std::fs::read(path)?));
    }
    let ipa_sum = match ipa {
        Some(path) => {
            let meta = Path::new(path).symlink_metadata().with_context(|| format!("missing {path}"))?;
            ensure!(meta.is_file() && (1..=16 * 1024 * 1024).contains(&meta.len()), "invalid installer {path}");
            Some(oneios_common::sha256_hex(&std::fs::read(path)?))
        }
        None => None,
    };
    adb.need_root()?;
    adb.refuse_in_session()?;
    crate::phone::image_check(adb)?;
    const PREFIX: &str = "/data/local/tmp/oneios-sapd.";
    let temp = adb.shell(&format!("mktemp -d {PREFIX}XXXXXX"))?;
    let tmp = temp.out.trim();
    ensure!(
        temp.ok()
            && tmp.strip_prefix(PREFIX).is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric())),
        "cannot create an adb transfer directory"
    );
    let result = (|| -> Result<String> {
        for (i, path) in FILES.iter().enumerate() {
            adb.push(&format!("{dir}/{path}"), &format!("{tmp}/{i}"))?;
        }
        for (i, name) in ASSET_FILES.iter().enumerate() {
            adb.push(&format!("{dir}/{ASSETS}/{name}"), &format!("{tmp}/a{i}"))?;
        }
        if let Some(path) = ipa {
            adb.push(path, &format!("{tmp}/ipa"))?;
        }
        adb.root_ok(
            &install_action(tmp, &sums, &asset_sums, ipa_sum.as_deref(), disable_sapd),
            "placing the SAPD kit and the IPA installer",
        )
    })();
    let cleanup = adb.shell(&format!("rm -rf {tmp}"));
    print!("{}", result?);
    ensure!(cleanup?.ok(), "remove the transfer files in {tmp}");
    let n = crate::phone::image_check(adb)?;
    println!("image: manifest.json agrees with all {n} files");
    Ok(())
}

pub(crate) fn refresh(adb: &Adb, dir: &str, ipa: Option<&str>) -> Result<()> {
    let root = Path::new(dir);
    let sums = inventory(root)?;
    let ipa_sum = match ipa {
        Some(path) => {
            let meta = Path::new(path).symlink_metadata().with_context(|| format!("missing {path}"))?;
            ensure!(meta.is_file() && (1..=16 * 1024 * 1024).contains(&meta.len()), "invalid installer {path}");
            Some(oneios_common::sha256_hex(&std::fs::read(path)?))
        }
        None => None,
    };
    adb.need_root()?;
    adb.refuse_in_session()?;
    crate::phone::image_check(adb)?;
    const PREFIX: &str = "/data/local/tmp/oneios-sapd.";
    let temp = adb.shell(&format!("mktemp -d {PREFIX}XXXXXX"))?;
    let tmp = temp.out.trim();
    ensure!(
        temp.ok()
            && tmp.strip_prefix(PREFIX).is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric())),
        "cannot create an adb transfer directory"
    );
    let result = (|| -> Result<String> {
        for (i, path) in FILES.iter().enumerate() {
            adb.push(&format!("{dir}/{path}"), &format!("{tmp}/{i}"))?;
        }
        if let Some(path) = ipa {
            adb.push(path, &format!("{tmp}/ipa"))?;
        }
        adb.root_ok(&action(tmp, &sums, ipa_sum.as_deref()), "refreshing runtime and SAPD add-ons")
    })();
    let cleanup = adb.shell(&format!("rm -rf {tmp}"));
    print!("{}", result?);
    ensure!(cleanup?.ok(), "remove the transfer files in {tmp}");
    let n = crate::phone::image_check(adb)?;
    println!("image: manifest.json agrees with all {n} files");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::process::Command;

    #[test]
    fn refresh_only_stages_public_files_and_preserves_private_materials() {
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!("oneios-kit-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let _cleanup = oneios_common::job::temp(&base);
        let assets = base.join("sapd-kit/sapd-home/Library/Caches/ipatool/sap/apple-assets-v2");
        fs::create_dir_all(&assets).unwrap();
        for name in ["CommerceKit", "CommerceCore", "CoreFP", "CoreFP.icxs"] {
            fs::write(assets.join(name), "private").unwrap();
        }
        for dir in ["lib", "bin", "sapd-kit/lib", "transfer"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        fs::write(
            base.join("bin/oneios_root.sh"),
            "echo \"$1\" >> actions\nif [ \"$1\" = sapd-place ]; then test -s \"$2/sapd-ios\"; fi\n",
        )
        .unwrap();
        for (i, name) in FILES.iter().enumerate() {
            fs::write(base.join(name), name).unwrap();
            fs::write(base.join(format!("transfer/{i}")), name).unwrap();
            fs::write(base.join("sapd-kit").join(name), "old").unwrap();
        }
        let script = action("transfer", &inventory(&base).unwrap(), None).replace(STAGE, base.to_str().unwrap());
        let run = || Command::new("sh").args(["-c", &script]).output().unwrap();
        fs::write(base.join("transfer/0"), "corrupted").unwrap();
        assert!(!run().status.success());
        assert!(!base.join("actions").exists());
        fs::write(base.join("transfer/0"), FILES[0]).unwrap();
        let out = run();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read_to_string(base.join("actions")).unwrap(), "addon-merge\nsapd-place\n");
        assert_eq!(inventory(&base).unwrap(), inventory(&base.join("sapd-kit")).unwrap());
        assert_eq!(fs::read_to_string(assets.join("CommerceKit")).unwrap(), "private");
        fs::remove_file(base.join("NOTICE")).unwrap();
        symlink("sapd-ios", base.join("NOTICE")).unwrap();
        assert!(inventory(&base).is_err());
    }

    #[test]
    fn install_builds_the_kit_before_it_places_and_keeps_it_afterwards() {
        let base = std::env::temp_dir().canonicalize().unwrap().join(format!("oneios-inst-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let _cleanup = oneios_common::job::temp(&base);
        fs::create_dir_all(base.join("bin")).unwrap();
        fs::create_dir_all(base.join("transfer")).unwrap();
        // the app's root verb: the kit it is given must hold the files, the assets, the installer and the marker
        fs::write(
            base.join("bin/oneios_root.sh"),
            "echo \"$1\" >> actions\nif [ \"$1\" = sapd-place ]; then test -s \"$2/sapd-ios\" && test -s \"$2/oneios-ipa\" \
             && test -f \"$2/disable-sapd\" && test -s \"$2/sapd-home/Library/Caches/ipatool/sap/apple-assets-v2/CoreFP\"; fi\n",
        )
        .unwrap();
        let sums: Vec<String> = FILES
            .iter()
            .enumerate()
            .map(|(i, name)| {
                fs::write(base.join(format!("transfer/{i}")), name).unwrap();
                oneios_common::sha256_hex(name.as_bytes())
            })
            .collect();
        let asset_sums: Vec<String> = ASSET_FILES
            .iter()
            .enumerate()
            .map(|(i, name)| {
                fs::write(base.join(format!("transfer/a{i}")), name).unwrap();
                oneios_common::sha256_hex(name.as_bytes())
            })
            .collect();
        fs::write(base.join("transfer/ipa"), "ipa").unwrap();
        let ipa = oneios_common::sha256_hex(b"ipa");
        let script =
            install_action("transfer", &sums, &asset_sums, Some(&ipa), true).replace(STAGE, base.to_str().unwrap());
        let run = || Command::new("sh").args(["-c", &script]).output().unwrap();
        let out = run();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read_to_string(base.join("actions")).unwrap(), "addon-merge\nsapd-place\n");
        for kept in
            ["sapd-kit/sapd-ios", "sapd-kit/oneios-ipa", "sapd-kit/disable-sapd", "sapd-kit/lib/libhakios-mescal.dylib"]
        {
            assert!(base.join(kept).is_file(), "{kept}");
        }
        assert!(base.join(format!("sapd-kit/{ASSETS}/CoreFP")).is_file());
        // a second run is refused (that is refresh-addons) and places nothing more
        assert!(!run().status.success());
        assert_eq!(fs::read_to_string(base.join("actions")).unwrap(), "addon-merge\nsapd-place\n");
        // a digest that does not match stops before any placing
        let bad = install_action("transfer", &sums, &asset_sums, Some("0".repeat(64).as_str()), false)
            .replace(STAGE, base.to_str().unwrap());
        fs::remove_dir_all(base.join("sapd-kit")).unwrap();
        fs::remove_file(base.join("actions")).unwrap();
        assert!(!Command::new("sh").args(["-c", &bad]).output().unwrap().status.success());
        assert!(!base.join("actions").exists());
    }
}
