//! `phone ipa-queue`: seals the files an IPA's `_CodeSignature/CodeResources` leaves out.
//!
//! installd checks a bundle's resources against its CodeResources and refuses it with 0xe8008017 ("a signed resource has
//! been added, modified, or deleted") for a file the seal does not list and its `rules2` do not omit. Many IPAs that
//! are meant to be re-signed (Feather: `server.pem`, `server.crt`, `commonName.txt`) carry such files, and the
//! on-device signer (`oneios-ipa`, a prebuilt release asset) only refreshes the hashes of entries that are already
//! there. This adds the missing entries (v1 `files` and v2 `files2`, `optional` as the matching rule says) before the
//! file is queued, so the signer and installd then see a bundle that agrees with its seal. Nothing else is touched.
use anyhow::{Context, Result};
use plist::{Dictionary, Value};
use regex::Regex;
use sha1::{Digest as _, Sha1};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeSet;
use std::io::{Cursor, Read, Write};

/// Reads `ipa` and returns a rewritten archive when a bundle's seal misses files, with the names added.
/// `None` when every seal is complete (or no bundle has one): the IPA is then queued as it is.
pub(crate) fn reseal(ipa: &[u8]) -> Result<Option<(Vec<u8>, Vec<String>)>> {
    let mut zin = zip::ZipArchive::new(Cursor::new(ipa)).context("not a readable zip")?;
    let names: Vec<String> = (0..zin.len()).filter_map(|i| zin.name_for_index(i).map(str::to_owned)).collect();
    let roots: Vec<String> = names
        .iter()
        .filter_map(|n| n.strip_suffix("_CodeSignature/CodeResources"))
        .filter(|r| r.is_empty() || r.ends_with('/'))
        .map(str::to_owned)
        .collect();
    let mut replaced: Vec<(String, Vec<u8>)> = Vec::new();
    let mut added = Vec::new();
    for root in &roots {
        let mut raw = Vec::new();
        zin.by_name(&format!("{root}_CodeSignature/CodeResources"))?.read_to_end(&mut raw)?;
        let Ok(Value::Dictionary(mut cr)) = Value::from_reader(Cursor::new(&raw)) else { continue };
        let exe = main_executable(&mut zin, root);
        let mut changed = false;
        let mut candidates = Vec::new();
        for (i, n) in names.iter().enumerate() {
            let Some(rel) = n.strip_prefix(root.as_str()) else { continue };
            if rel.is_empty() || rel.ends_with('/') || rel.starts_with("_CodeSignature/") || Some(rel) == exe.as_deref()
            {
                continue;
            }
            // Files of a nested bundle are sealed by its own CodeResources, and the outer one names the bundle.
            if roots.iter().any(|r| r != root && r.starts_with(root.as_str()) && n.starts_with(r.as_str())) {
                continue;
            }
            candidates.push((i, rel.to_owned()));
        }
        let rules2 = rules(&cr, "rules2");
        let rules1 = rules(&cr, "rules");
        for (i, rel) in candidates {
            let listed2 = cr.get("files2").and_then(Value::as_dictionary).is_some_and(|d| d.contains_key(&rel));
            if listed2 {
                continue;
            }
            let Some(rule2) = pick(&rules2, &rel) else { continue };
            if rule2.omit {
                continue;
            }
            let mut file = zin.by_index(i)?;
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            let link = file.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000);
            drop(file);
            let (seal2, seal1) = if link {
                let mut d = Dictionary::new();
                d.insert("symlink".into(), Value::String(String::from_utf8_lossy(&data).into_owned()));
                (d.clone(), Value::Dictionary(d))
            } else {
                let h1 = Value::Data(Sha1::digest(&data).to_vec());
                let mut d2 = Dictionary::new();
                d2.insert("hash".into(), h1.clone());
                d2.insert("hash2".into(), Value::Data(Sha256::digest(&data).to_vec()));
                if rule2.optional {
                    d2.insert("optional".into(), Value::Boolean(true));
                }
                let v1 = match pick(&rules1, &rel) {
                    Some(r) if r.optional => {
                        let mut d = Dictionary::new();
                        d.insert("hash".into(), h1);
                        d.insert("optional".into(), Value::Boolean(true));
                        Value::Dictionary(d)
                    }
                    _ => h1,
                };
                (d2, v1)
            };
            put(&mut cr, "files2", &rel, Value::Dictionary(seal2));
            if !pick(&rules1, &rel).is_some_and(|r| r.omit) {
                put(&mut cr, "files", &rel, seal1);
            }
            added.push(format!("{root}{rel}"));
            changed = true;
        }
        if changed {
            let mut out = Vec::new();
            Value::Dictionary(cr).to_writer_xml(&mut out).context("serializing CodeResources")?;
            replaced.push((format!("{root}_CodeSignature/CodeResources"), out));
        }
    }
    if replaced.is_empty() {
        return Ok(None);
    }
    let swap: BTreeSet<&str> = replaced.iter().map(|(n, _)| n.as_str()).collect();
    let mut zout = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zin.len() {
        let file = zin.by_index_raw(i)?;
        let name = file.name().to_owned();
        if let Some((_, body)) = replaced.iter().find(|(n, _)| *n == name).filter(|_| swap.contains(name.as_str())) {
            let mode = file.unix_mode().unwrap_or(0o644);
            zout.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .unix_permissions(mode & 0o7777),
            )?;
            zout.write_all(body)?;
        } else {
            zout.raw_copy_file(file)?;
        }
    }
    Ok(Some((zout.finish()?.into_inner(), added)))
}

struct Rule {
    re: Regex,
    weight: f64,
    omit: bool,
    optional: bool,
}

fn rules(cr: &Dictionary, key: &str) -> Vec<Rule> {
    let Some(d) = cr.get(key).and_then(Value::as_dictionary) else { return Vec::new() };
    d.iter()
        .filter_map(|(pat, v)| {
            let re = Regex::new(pat).ok()?;
            let (mut weight, mut omit, mut optional) = (1.0, false, false);
            match v {
                Value::Boolean(b) => optional = !b, // v1 rules: true = required, false = optional
                Value::Dictionary(d) => {
                    weight = d
                        .get("weight")
                        .and_then(|w| w.as_real().or(w.as_signed_integer().map(|i| i as f64)))
                        .unwrap_or(1.0);
                    omit = d.get("omit").and_then(Value::as_boolean).unwrap_or(false);
                    optional = d.get("optional").and_then(Value::as_boolean).unwrap_or(false);
                }
                _ => {}
            }
            Some(Rule { re, weight, omit, optional })
        })
        .collect()
}

/// The matching rule with the highest weight; at equal weight an omitting rule wins, which is why the stock
/// `^Info\.plist$` (weight 20, omit) beats `^.*` (weight 20).
fn pick<'a>(rules: &'a [Rule], rel: &str) -> Option<&'a Rule> {
    let mut best: Option<&Rule> = None;
    for r in rules.iter().filter(|r| r.re.is_match(rel)) {
        if best.is_none_or(|b| r.weight > b.weight || (r.weight == b.weight && r.omit && !b.omit)) {
            best = Some(r);
        }
    }
    best
}

fn put(cr: &mut Dictionary, table: &str, rel: &str, v: Value) {
    if !cr.contains_key(table) {
        cr.insert(table.into(), Value::Dictionary(Dictionary::new()));
    }
    if let Some(Value::Dictionary(d)) = cr.get_mut(table) {
        d.insert(rel.into(), v);
    }
}

/// CFBundleExecutable of the bundle at `root`, whose binary is covered by the code directory and not by CodeResources.
fn main_executable(zin: &mut zip::ZipArchive<Cursor<&[u8]>>, root: &str) -> Option<String> {
    let mut raw = Vec::new();
    zin.by_name(&format!("{root}Info.plist")).ok()?.read_to_end(&mut raw).ok()?;
    let v = Value::from_reader(Cursor::new(raw)).ok()?;
    v.as_dictionary()?.get("CFBundleExecutable")?.as_string().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, b) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default().unix_permissions(0o755)).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn resources(listed: &[&str]) -> Vec<u8> {
        let mut files2 = Dictionary::new();
        for n in listed {
            let mut d = Dictionary::new();
            d.insert("hash2".into(), Value::Data(vec![0; 32]));
            files2.insert((*n).into(), Value::Dictionary(d));
        }
        let mut rules2 = Dictionary::new();
        for (p, w, omit) in [("^.*", 20.0, false), ("^Info\\.plist$", 20.0, true), ("^PkgInfo$", 20.0, true)] {
            let mut d = Dictionary::new();
            d.insert("weight".into(), Value::Real(w));
            if omit {
                d.insert("omit".into(), Value::Boolean(true));
            }
            rules2.insert(p.into(), Value::Dictionary(d));
        }
        let mut cr = Dictionary::new();
        cr.insert("files2".into(), Value::Dictionary(files2));
        cr.insert("rules2".into(), Value::Dictionary(rules2));
        let mut out = Vec::new();
        Value::Dictionary(cr).to_writer_xml(&mut out).unwrap();
        out
    }

    const INFO: &[u8] = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>T</string></dict></plist>";

    #[test]
    fn a_complete_seal_is_left_alone() {
        let cr = resources(&["a.txt"]);
        let ipa = zip_of(&[
            ("Payload/T.app/Info.plist", INFO),
            ("Payload/T.app/T", b"x"),
            ("Payload/T.app/a.txt", b"a"),
            ("Payload/T.app/_CodeSignature/CodeResources", &cr),
        ]);
        assert!(reseal(&ipa).unwrap().is_none());
    }

    #[test]
    fn missing_files_are_sealed_and_omitted_ones_are_not() {
        let cr = resources(&["a.txt"]);
        let ipa = zip_of(&[
            ("Payload/T.app/Info.plist", INFO),
            ("Payload/T.app/T", b"x"),
            ("Payload/T.app/a.txt", b"a"),
            ("Payload/T.app/server.pem", b"pem"),
            ("Payload/T.app/PkgInfo", b"APPL"),
            ("Payload/T.app/_CodeSignature/CodeResources", &cr),
        ]);
        let (out, added) = reseal(&ipa).unwrap().unwrap();
        assert_eq!(added, vec!["Payload/T.app/server.pem".to_string()]);
        let mut z = zip::ZipArchive::new(Cursor::new(out)).unwrap();
        assert_eq!(z.len(), 6);
        let mut raw = Vec::new();
        z.by_name("Payload/T.app/_CodeSignature/CodeResources").unwrap().read_to_end(&mut raw).unwrap();
        let cr = Value::from_reader(Cursor::new(raw)).unwrap();
        let files2 = cr.as_dictionary().unwrap().get("files2").unwrap().as_dictionary().unwrap();
        assert!(files2.contains_key("a.txt") && files2.contains_key("server.pem"));
        assert!(!files2.contains_key("PkgInfo") && !files2.contains_key("Info.plist") && !files2.contains_key("T"));
        let sealed = files2
            .get("server.pem")
            .unwrap()
            .as_dictionary()
            .unwrap()
            .get("hash2")
            .unwrap()
            .as_data()
            .unwrap()
            .to_vec();
        assert_eq!(sealed, Sha256::digest(b"pem").to_vec());
        let mut body = Vec::new();
        z.by_name("Payload/T.app/server.pem").unwrap().read_to_end(&mut body).unwrap();
        assert_eq!(body, b"pem");
    }
}
