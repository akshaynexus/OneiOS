//! `oneios-tool phone pull-photo OUT_DIR [--path GUEST_PATH]`: one file (or folder) of iOS's Data store, by default the
//! newest photograph of the Camera roll with its Live Photo movie, without copying the store (2026-12-11: zm73's green
//! photograph had to be pulled by hand to tell a bad fusion output from a bad encode). The runtime's own oneios-tool
//! on the phone lists the store's DCIM folders (`image apfs-ls`, our APFS reader: no mount) and copies the files out
//! (`image apfs-copy`) into STAGE/work/pull-photo; only those files cross adb, and they are removed from the phone after.
//!
//! Works beside an open session: the store is then being written, and `--newest` reads its newest checkpoint that
//! passes the reader's checks; a photograph saved in the last seconds may not be in it yet.

use crate::adb::{Adb, STAGE};
use anyhow::{bail, Context, Result};
use std::io::Write;
use std::path::Path;

/// Where iOS's Camera roll is in the Data volume.
pub const DCIM: &str = "/mobile/Media/DCIM";
/// The files of a photograph that count as its picture (the movie of a Live Photo comes with it).
const PICTURES: [&str; 5] = ["HEIC", "JPG", "DNG", "PNG", "HEIF"];

/// One line of `image apfs-ls`: `MODE UID GID SIZE NAME` (MODE octal: 04xxxx a folder, 10xxxx a file).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub folder: bool,
    pub size: u64,
    pub name: String,
}

/// The entries of an `apfs-ls` listing; the reader's own lines (`IMAGE: volume ...`) are not entries.
pub fn parse_listing(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (mode, _, _, size) = (f.next()?, f.next()?, f.next()?, f.next()?);
            let name = f.collect::<Vec<_>>().join(" ");
            if mode.len() != 6 || !mode.bytes().all(|b| b.is_ascii_digit()) || name.is_empty() {
                return None;
            }
            Some(Entry { folder: mode.starts_with("04"), size: size.parse().ok()?, name })
        })
        .collect()
}

/// The Camera roll's newest folder: the highest-numbered `NNNAPPLE` (iOS's DCF folders, 100APPLE first).
pub fn newest_folder(entries: &[Entry]) -> Option<&str> {
    entries
        .iter()
        .filter(|e| {
            e.folder
                && e.name.len() == 8
                && e.name.ends_with("APPLE")
                && e.name[..3].bytes().all(|b| b.is_ascii_digit())
        })
        .map(|e| e.name.as_str())
        .max()
}

/// The newest photograph's files in a DCIM folder: every file of the highest-numbered stem (`IMG_0043`) that has a
/// picture (HEIC, JPG, ...), so a Live Photo brings its MOV; a movie alone is not a photograph.
pub fn newest_photo(entries: &[Entry]) -> Vec<&Entry> {
    let stem = |n: &str| n.rsplit_once('.').map(|(s, _)| s.to_string());
    let ext = |n: &str| n.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase()).unwrap_or_default();
    let Some(best) = entries
        .iter()
        .filter(|e| !e.folder && PICTURES.contains(&ext(&e.name).as_str()))
        .filter_map(|e| stem(&e.name))
        .max()
    else {
        return Vec::new();
    };
    entries.iter().filter(|e| !e.folder && stem(&e.name).as_deref() == Some(best.as_str())).collect()
}

/// A guest path safe to hand the phone's shell: absolute, no quote, no `..`.
pub fn plain_guest_path(path: &str) -> Result<()> {
    if !path.starts_with('/') || path.split('/').any(|p| p == "..") || path.contains(['\'', '"', '\\', '`', '$', '\n'])
    {
        bail!("--path {path:?}: an absolute path in the Data volume (e.g. {DCIM}/100APPLE/IMG_0043.HEIC), no quotes");
    }
    Ok(())
}

pub fn pull_photo(adb: &Adb, out_dir: &str, path: Option<&str>, keep: bool) -> Result<()> {
    adb.need_root()?;
    if adb.session_open().unwrap_or(false) {
        eprintln!("pull-photo: a session is open: the store is being written; the newest checkpoint that passes the checks is read");
    }
    let tool = format!("{STAGE}/runtime/bin/oneios-tool");
    let store = format!("{STAGE}/data/data.img");
    let work = format!("{STAGE}/work/pull-photo");
    let ls = |dir: &str| -> Result<Vec<Entry>> {
        let said = adb.root_ok(
            &format!(
                "[ -x {tool} ] || {{ echo 'no {tool}: stage a runtime first (oneios-tool phone stage runtime DIR)'; exit 3; }}\n\
                 [ -f {store} ] || {{ echo 'no {store}: no session has made a Data store yet'; exit 3; }}\n\
                 {tool} image apfs-ls {store} '{dir}' --newest 2>/dev/null\n"
            ),
            "listing the Data store on the phone",
        )?;
        Ok(parse_listing(&said))
    };
    // What to copy: the path asked, or the newest photograph's files.
    let sources: Vec<String> = match path {
        Some(p) => {
            plain_guest_path(p)?;
            vec![p.to_string()]
        }
        None => {
            let top = ls(DCIM)?;
            let Some(folder) = newest_folder(&top) else {
                bail!("pull-photo: no NNNAPPLE folder in {DCIM}: no photograph yet")
            };
            let dir = format!("{DCIM}/{folder}");
            let entries = ls(&dir)?;
            let files = newest_photo(&entries);
            if files.is_empty() {
                bail!("pull-photo: no photograph (HEIC, JPG, DNG, PNG) in {dir}");
            }
            for f in &files {
                println!("pull-photo: {dir}/{} ({} bytes)", f.name, f.size);
            }
            files.iter().map(|f| format!("{dir}/{}", f.name)).collect()
        }
    };
    std::fs::create_dir_all(out_dir).with_context(|| out_dir.to_string())?;
    for src in &sources {
        let name = Path::new(src).file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
        let on_phone = format!("{work}/{name}");
        adb.root_ok(
            &format!(
                "set -e\nmkdir -p {work}\nrm -rf '{on_phone}'\n{tool} image apfs-copy {store} '{src}' '{on_phone}' --newest >/dev/null\n"
            ),
            &format!("copying {src} out of the Data store on the phone"),
        )?;
        let to = Path::new(out_dir).join(&name);
        let mut child = adb.exec_out(&adb.root_cmd(&format!("cat '{on_phone}'")))?;
        let mut from = child.stdout.take().expect("piped");
        let mut file = std::fs::File::create(&to).with_context(|| to.display().to_string())?;
        let bytes = std::io::copy(&mut from, &mut file).with_context(|| format!("pulling {on_phone}"))?;
        file.flush()?;
        let status = child.wait().context("waiting for adb")?;
        if !status.success() {
            bail!("adb exec-out cat {on_phone} ended with {status} (a folder: pull its files with --path each)");
        }
        println!("pull-photo: {} ({bytes} bytes, from {src})", to.display());
    }
    if !keep {
        let _ = adb.root(&format!("rm -rf {work}\n"));
    } else {
        println!("pull-photo: kept on the phone: {work}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DCIM_LS: &str = "040755   501   501            0 .MISC\n\
        040755   501   501            0 100APPLE\n\
        040755   501   501            0 101APPLE\n\
        /data/local/tmp/oneios/data/data.img: volume 2 (Data) is read at checkpoint xid 45781 (superblock at block 6)\n";
    const FOLDER_LS: &str = "100644   501   501     76733233 IMG_0041.MOV\n\
        100644   501   501       615897 IMG_0042.MOV\n\
        100644   501   501      2318316 IMG_0043.HEIC\n\
        100644   501   501       512458 IMG_0043.MOV\n\
        100644   501   501     85434711 IMG_0044.MOV\n";

    #[test]
    fn the_newest_photograph_and_its_movie() {
        let top = parse_listing(DCIM_LS);
        assert_eq!(top.len(), 3);
        assert_eq!(newest_folder(&top), Some("101APPLE"));
        let files = parse_listing(FOLDER_LS);
        assert_eq!(files[2], Entry { folder: false, size: 2318316, name: "IMG_0043.HEIC".into() });
        // IMG_0044 is a movie alone: the newest photograph is IMG_0043, with its Live Photo movie
        let names: Vec<&str> = newest_photo(&files).iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["IMG_0043.HEIC", "IMG_0043.MOV"]);
        assert!(newest_photo(&parse_listing("100644 501 501 9 IMG_0001.MOV\n")).is_empty());
        assert_eq!(newest_folder(&parse_listing("040755 501 501 0 .MISC\n")), None);
    }

    #[test]
    fn guest_paths_are_plain() {
        assert!(plain_guest_path("/mobile/Media/DCIM/100APPLE/IMG_0043.HEIC").is_ok());
        assert!(plain_guest_path("mobile/x").is_err());
        assert!(plain_guest_path("/mobile/../etc").is_err());
        assert!(plain_guest_path("/mobile/a'b").is_err());
    }
}
