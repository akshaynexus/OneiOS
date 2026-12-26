//! `phone ipa-queue FILE.ipa`: leave an unencrypted IPA in the guest's `ipa-inbox` for the on-device installer
//! (`oneios-ipa watch --inbox`, userland/store) with iOS stopped or running. The same contract as the companion's
//! `IpaQueue`: a copy to `NAME.ipa.part`, renamed to `NAME.ipa` when complete. Only the stage is written.
use crate::adb::{Adb, STAGE};
use anyhow::{ensure, Context, Result};
use std::io::Read;
use std::path::Path;

const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// A file name the inbox accepts: ASCII letters, digits, `.`, `_`, `-`; ends in `.ipa`; no leading dot; at most 96 chars.
pub(crate) fn safe_name(original: &str) -> String {
    let base = original.rsplit(['/', '\\']).next().unwrap_or(original);
    let base = base.strip_suffix(".ipa").or_else(|| base.strip_suffix(".IPA")).unwrap_or(base);
    let mut clean: String =
        base.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect();
    clean = clean.trim_start_matches(['.', '_']).to_owned();
    if clean.is_empty() {
        clean = "app".into();
    }
    clean.truncate(92);
    format!("{clean}.ipa")
}

fn script(tmp: &str, name: &str) -> String {
    let inbox = format!("{STAGE}/ikernel-root/private/var/oneios/ipa-inbox");
    format!(
        "set -eu\numask 077\n[ -d {STAGE}/ikernel-root/private/var ] || exit 3\nmkdir -p {inbox}\n\
         cp {tmp}/{name} {inbox}/{name}.part\nmv {inbox}/{name}.part {inbox}/{name}\necho queued {name}\n"
    )
}

/// What is waiting and what the installer has filed (names, sizes, the result files' text). Read only.
pub(crate) fn list(adb: &Adb) -> Result<()> {
    adb.need_root()?;
    let inbox = format!("{STAGE}/ikernel-root/private/var/oneios/ipa-inbox");
    let script = format!(
        "cd {inbox} 2>/dev/null || {{ echo 'no inbox yet'; exit 0; }}\nls -l . done failed 2>&1 | head -40\n\
         for f in done/*.json failed/*.json; do [ -f \"$f\" ] && {{ echo \"== $f\"; head -c 600 \"$f\"; echo; }}; done; true\n"
    );
    print!("{}", adb.root_ok(&script, "listing the inbox")?);
    Ok(())
}

pub(crate) fn run(adb: &Adb, file: &Path) -> Result<()> {
    let meta = file.symlink_metadata().with_context(|| format!("missing {}", file.display()))?;
    ensure!(meta.is_file() && (1..=MAX_BYTES).contains(&meta.len()), "not a usable IPA file: {}", file.display());
    let mut magic = [0u8; 4];
    std::fs::File::open(file)?.read_exact(&mut magic).context("cannot read the file")?;
    ensure!(&magic == b"PK\x03\x04", "{} is not a zip archive (an IPA starts with PK)", file.display());
    let name = safe_name(&file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    adb.need_root()?;
    const PREFIX: &str = "/data/local/tmp/oneios-ipa.";
    let temp = adb.shell(&format!("mktemp -d {PREFIX}XXXXXX"))?;
    let tmp = temp.out.trim();
    ensure!(
        temp.ok()
            && tmp.strip_prefix(PREFIX).is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric())),
        "cannot create an adb transfer directory"
    );
    // An IPA whose seal misses files would fail installd's check (0xe8008017): queue a resealed copy.
    let sealed = std::fs::read(file).ok().and_then(|raw| match crate::ipa_seal::reseal(&raw) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("note: not resealing {}: {e:#}", file.display());
            None
        }
    });
    let local = match &sealed {
        Some((bytes, added)) => {
            let path = std::env::temp_dir().join(format!("oneios-resealed-{}-{name}", std::process::id()));
            std::fs::write(&path, bytes).context("writing the resealed IPA")?;
            println!("sealed {} file(s) the IPA's CodeResources left out: {}", added.len(), added.join(", "));
            path
        }
        None => file.to_path_buf(),
    };
    let result = (|| -> Result<String> {
        adb.push(&local.to_string_lossy(), &format!("{tmp}/{name}"))?;
        adb.root_ok(&script(tmp, &name), "queueing the IPA")
    })();
    if sealed.is_some() {
        let _ = std::fs::remove_file(&local);
    }
    let cleanup = adb.shell(&format!("rm -rf {tmp}"));
    print!("{}", result?);
    ensure!(cleanup?.ok(), "remove the transfer files in {tmp}");
    println!("the installer takes it from the inbox (a result file lands in done/ or failed/ beside it)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_inbox_contract() {
        assert_eq!(safe_name("/x/Feather.ipa"), "Feather.ipa");
        assert_eq!(safe_name("My App (1).IPA"), "My_App__1_.ipa");
        assert_eq!(safe_name("..hidden"), "hidden.ipa");
        assert_eq!(safe_name(".ipa"), "app.ipa");
        assert!(safe_name(&"a".repeat(200)).len() <= 96);
    }

    #[test]
    fn the_script_copies_then_renames() {
        let s = script("/data/local/tmp/oneios-ipa.abcdef", "A.ipa");
        let cp = s.find("cp ").unwrap();
        let mv = s.find("mv ").unwrap();
        assert!(cp < mv && s.contains("A.ipa.part"));
        assert!(!s.contains("rm "));
    }
}
