//! `oneios-tool ios prep-ipa`: inspect a decrypted `.ipa` on the host, verify `cryptid == 0` on
//! every kept Mach-O (optionally stripping encrypted `.appex` plugins), ad-hoc re-sign every
//! Mach-O with `ldid` preserving embedded entitlements, repack a clean `.ipa`, and write its
//! `.cdhashes` list (for `owner-trust.json` or `kern.oneios_trust_load`).

use anyhow::{anyhow, bail, Context, Result};
use oneios_tweaks::macho;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const MH_MAGIC_64: u32 = 0xFEED_FACF;
const FAT_MAGIC: u32 = 0xCAFE_BABE;
const FAT_MAGIC_64: u32 = 0xCAFE_BABF;
const CPU_TYPE_ARM64: u32 = 0x0100_000C;
const LC_ENCRYPTION_INFO_64: u32 = 0x2C;

pub struct Options {
    pub ipa: PathBuf,
    pub out: PathBuf,
    pub strip_encrypted_plugins: bool,
    pub no_sign: bool,
}

#[derive(Debug, Clone)]
struct MachoEntry {
    /// Path relative to the `.app` root (e.g. `Instagram`, `Frameworks/Foo.framework/Foo`).
    rel_path: String,
    abs_path: PathBuf,
    max_cryptid: u32,
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()))
}

fn be64(d: &[u8], at: usize) -> Option<u64> {
    d.get(at..at + 8).map(|b| u64::from_be_bytes(b.try_into().unwrap()))
}

fn slice_max_cryptid(slice: &[u8]) -> Result<u32> {
    if slice.len() < 32 {
        bail!("truncated Mach-O 64 header");
    }
    if le32(slice, 0) != Some(MH_MAGIC_64) {
        return Ok(0);
    }
    let ncmds = le32(slice, 16).unwrap_or(0) as usize;
    let sizeofcmds = le32(slice, 20).unwrap_or(0) as usize;
    let end = 32usize.saturating_add(sizeofcmds).min(slice.len());
    let mut pos = 32usize;
    let mut max_cid = 0u32;
    for _ in 0..ncmds {
        if pos + 8 > end {
            break;
        }
        let cmd = le32(slice, pos).unwrap_or(0);
        let cmdsize = le32(slice, pos + 4).unwrap_or(0) as usize;
        if cmdsize < 8 || pos + cmdsize > end {
            break;
        }
        if cmd == LC_ENCRYPTION_INFO_64 && cmdsize >= 24 {
            let cryptid = le32(slice, pos + 16).unwrap_or(0);
            if cryptid > max_cid {
                max_cid = cryptid;
            }
        }
        pos += cmdsize;
    }
    Ok(max_cid)
}

/// Inspect a Mach-O buffer (thin arm64 or FAT32/FAT64) and return the maximum `cryptid` across
/// its arm64 slices (0 when unencrypted or no `LC_ENCRYPTION_INFO_64` command is present).
pub fn max_cryptid_of_bytes(data: &[u8]) -> Result<Option<u32>> {
    if !macho::is_macho(data) {
        return Ok(None);
    }
    let le = le32(data, 0).unwrap_or(0);
    let be = be32(data, 0).unwrap_or(0);
    if le == MH_MAGIC_64 {
        return Ok(Some(slice_max_cryptid(data)?));
    }
    if be == FAT_MAGIC {
        let count = be32(data, 4).unwrap_or(0) as usize;
        if count == 0 || count > 32 || 8 + count * 20 > data.len() {
            bail!("invalid FAT32 header");
        }
        let mut max_cid = 0u32;
        for i in 0..count {
            let base = 8 + i * 20;
            let cpu = be32(data, base).unwrap_or(0);
            let off = be32(data, base + 8).unwrap_or(0) as usize;
            let size = be32(data, base + 12).unwrap_or(0) as usize;
            if cpu == CPU_TYPE_ARM64 && off + size <= data.len() {
                max_cid = max_cid.max(slice_max_cryptid(&data[off..off + size])?);
            }
        }
        return Ok(Some(max_cid));
    }
    if be == FAT_MAGIC_64 {
        let count = be32(data, 4).unwrap_or(0) as usize;
        if count == 0 || count > 32 || 8 + count * 32 > data.len() {
            bail!("invalid FAT64 header");
        }
        let mut max_cid = 0u32;
        for i in 0..count {
            let base = 8 + i * 32;
            let cpu = be32(data, base).unwrap_or(0);
            let off = be64(data, base + 8).unwrap_or(0) as usize;
            let size = be64(data, base + 16).unwrap_or(0) as usize;
            if cpu == CPU_TYPE_ARM64 && off + size <= data.len() {
                max_cid = max_cid.max(slice_max_cryptid(&data[off..off + size])?);
            }
        }
        return Ok(Some(max_cid));
    }
    Ok(None)
}

fn find_ldid() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("LDID").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
    }
    if let Ok(paths) = std::env::var("PATH") {
        for dir in std::env::split_paths(&paths) {
            for name in ["ldid", "ldid2"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let local = PathBuf::from(home).join(".local/bin/ldid");
        if local.is_file() {
            return Ok(local);
        }
    }
    bail!("ldid not found on PATH (or ~/.local/bin/ldid); install Procursus ldid or pass --no-sign")
}

fn is_safe_archive_path(entry: &str) -> bool {
    let p = Path::new(entry);
    !p.is_absolute()
        && !p.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
}

fn verify_zip_entries_safe(ipa: &Path) -> Result<()> {
    let out = Command::new("unzip").args(["-Z1"]).arg(ipa).output().context("list IPA entries with unzip -Z1")?;
    if !out.status.success() {
        bail!("unzip -Z1 failed for {}: {}", ipa.display(), String::from_utf8_lossy(&out.stderr));
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if !line.is_empty() && !is_safe_archive_path(line) {
            bail!("unsafe path in IPA archive: {line}");
        }
    }
    Ok(())
}

fn collect_machos(app_dir: &Path, cur: &Path, out: &mut Vec<MachoEntry>) -> Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(cur)
        .with_context(|| format!("read {}", cur.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for path in entries {
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_machos(app_dir, &path, out)?;
        } else if meta.is_file() && meta.len() >= 32 {
            // Read the first 4 bytes first to avoid loading large assets into memory.
            use std::io::Read;
            let mut magic = [0u8; 4];
            if fs::File::open(&path).and_then(|mut f| f.read_exact(&mut magic)).is_err() {
                continue;
            }
            if !macho::is_macho(&magic) {
                continue;
            }
            let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
            if let Some(max_cryptid) = max_cryptid_of_bytes(&bytes)? {
                let rel = path.strip_prefix(app_dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
                out.push(MachoEntry { rel_path: rel, abs_path: path, max_cryptid });
            }
        }
    }
    Ok(())
}

/// If `rel_path` is inside `PlugIns/<Name>.appex/...` or `Extensions/<Name>.appex/...` (iOS 18+
/// ExtensionKit app extensions such as LockedCameraCapture), return that `.appex` directory.
fn enclosing_plugin_dir(rel_path: &str) -> Option<String> {
    for prefix in ["PlugIns/", "Extensions/"] {
        if let Some(rest) = rel_path.strip_prefix(prefix) {
            if let Some(plugin) = rest.split('/').next() {
                if plugin.ends_with(".appex") {
                    return Some(format!("{prefix}{plugin}"));
                }
            }
        }
    }
    None
}

fn read_info_plist_strings(app_dir: &Path) -> (Option<String>, Option<String>, Option<String>) {
    let path = app_dir.join("Info.plist");
    let Ok(val) = plist::Value::from_file(&path) else {
        return (None, None, None);
    };
    let Some(dict) = val.as_dictionary() else {
        return (None, None, None);
    };
    let get = |k: &str| dict.get(k).and_then(|v| v.as_string()).map(str::to_owned);
    (get("CFBundleIdentifier"), get("CFBundleExecutable"), get("CFBundleShortVersionString"))
}

/// Keys that make `installd` refuse a bundle on a device whose ProductType is not listed.
/// App Store-thinned IPAs (what a decrypt dump of one device yields) carry `UISupportedDevices`
/// naming only that device's variant group (e.g. `iPhone10,1 … iPhone14,6` for the 2x small
/// phones); the OneiOS guest reports `iPhone18,2`, so `installd` fails the install with
/// `MIInstallerErrorDomain` 86 and leaves only the placeholder icon ("Unable to Install").
const DEVICE_RESTRICTION_KEYS: &[&str] = &["UISupportedDevices"];

/// Remove [`DEVICE_RESTRICTION_KEYS`] from every bundle `Info.plist` under `app_dir` (the app
/// itself, its `.appex` extensions and frameworks), keeping each plist's binary/XML format.
/// Must run before signing: the signature's Info.plist slot hashes the file as it is on disk.
/// Returns the `.app`-relative paths of the plists that changed.
fn strip_device_restrictions(app_dir: &Path) -> Result<Vec<String>> {
    fn walk(root: &Path, dir: &Path, changed: &mut Vec<String>) -> Result<()> {
        for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
            let entry = entry?;
            let ft = entry.file_type()?;
            let path = entry.path();
            if ft.is_dir() {
                walk(root, &path, changed)?;
            } else if ft.is_file() && entry.file_name() == "Info.plist" {
                let raw = fs::read(&path)?;
                let Ok(mut val) = plist::Value::from_reader(std::io::Cursor::new(&raw)) else {
                    continue;
                };
                let Some(dict) = val.as_dictionary_mut() else { continue };
                let mut removed = false;
                for key in DEVICE_RESTRICTION_KEYS {
                    removed |= dict.remove(key).is_some();
                }
                if !removed {
                    continue;
                }
                if raw.starts_with(b"bplist") { val.to_file_binary(&path) } else { val.to_file_xml(&path) }
                    .with_context(|| format!("rewrite {}", path.display()))?;
                changed.push(path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned());
            }
        }
        Ok(())
    }
    let mut changed = Vec::new();
    walk(app_dir, app_dir, &mut changed)?;
    changed.sort();
    Ok(changed)
}

/// The code-signing identifier a re-signed Mach-O must keep. `installd` refuses an app whose
/// main executable's identifier is not its `CFBundleIdentifier` (`MIInstallerErrorDomain` 77,
/// "Code signing identifier (Telegram) does not match bundle identifier (ph.telegra.Telegraph)"),
/// and `ldid -S` alone resets it to the file name. So: a bundle's `CFBundleExecutable` (app,
/// `.appex`, framework) takes that bundle's `CFBundleIdentifier`; any other Mach-O keeps the
/// identifier its current signature carries; `None` lets `ldid` choose.
fn signing_identifier(binary: &Path) -> Option<String> {
    let name = binary.file_name()?.to_str()?;
    if let Some(dict) = binary
        .parent()
        .and_then(|dir| plist::Value::from_file(dir.join("Info.plist")).ok())
        .and_then(|v| v.into_dictionary())
    {
        let exec = dict.get("CFBundleExecutable").and_then(|v| v.as_string());
        let id = dict.get("CFBundleIdentifier").and_then(|v| v.as_string());
        if let (Some(exec), Some(id)) = (exec, id) {
            if exec == name && !id.is_empty() {
                return Some(id.to_owned());
            }
        }
    }
    let bytes = fs::read(binary).ok()?;
    macho::describe(&bytes).ok()?.into_iter().map(|s| s.identifier).find(|id| !id.is_empty())
}

fn sign_with_ldid(ldid: &Path, binary: &Path, ident: Option<&str>) -> Result<()> {
    // Check whether the binary already carries embedded entitlements so we preserve them.
    let ent_out = Command::new(ldid)
        .arg("-e")
        .arg(binary)
        .output()
        .with_context(|| format!("read entitlements with {}", ldid.display()))?;
    let has_ent = ent_out.status.success() && !ent_out.stdout.is_empty();
    let mut cmd = Command::new(ldid);
    cmd.args(["-Cadhoc", "-Hsha256"]);
    if let Some(ident) = ident {
        cmd.arg(format!("-I{ident}"));
    }
    if has_ent {
        let tmp_ent = binary.with_extension("oneios-ent.plist");
        fs::write(&tmp_ent, &ent_out.stdout)?;
        cmd.arg(format!("-S{}", tmp_ent.display())).arg(binary);
        let status = cmd.status().with_context(|| format!("run {} on {}", ldid.display(), binary.display()))?;
        let _ = fs::remove_file(&tmp_ent);
        if !status.success() {
            bail!("ldid failed signing {} (status {status})", binary.display());
        }
    } else {
        let status = cmd
            .arg("-S")
            .arg(binary)
            .status()
            .with_context(|| format!("run {} on {}", ldid.display(), binary.display()))?;
        if !status.success() {
            bail!("ldid failed signing {} (status {status})", binary.display());
        }
    }
    Ok(())
}

pub fn run(opts: &Options) -> Result<i32> {
    if !opts.ipa.is_file() {
        bail!("IPA not found: {}", opts.ipa.display());
    }
    verify_zip_entries_safe(&opts.ipa)?;
    fs::create_dir_all(&opts.out).with_context(|| format!("create {}", opts.out.display()))?;

    let stem = opts.ipa.file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or("app");
    let stage = opts.out.join(format!("{stem}.stage"));
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(&stage)?;

    let unpack = Command::new("unzip")
        .args(["-q", "-o"])
        .arg(&opts.ipa)
        .arg("-d")
        .arg(&stage)
        .status()
        .context("unpack IPA with unzip")?;
    if !unpack.success() {
        bail!("unzip failed for {}", opts.ipa.display());
    }

    let payload = stage.join("Payload");
    if !payload.is_dir() {
        bail!("IPA missing Payload/ directory: {}", opts.ipa.display());
    }
    let mut apps: Vec<PathBuf> = fs::read_dir(&payload)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir() && p.extension().and_then(|e| e.to_str()) == Some("app"))
        .collect();
    apps.sort();
    let app_dir = apps.pop().ok_or_else(|| anyhow!("no Payload/*.app directory inside {}", opts.ipa.display()))?;
    let app_name = app_dir.file_name().unwrap().to_string_lossy().into_owned();
    let (bundle_id, main_exec, short_ver) = read_info_plist_strings(&app_dir);

    let mut machos = Vec::new();
    collect_machos(&app_dir, &app_dir, &mut machos)?;
    if machos.is_empty() {
        bail!("no Mach-O binaries found inside {}", app_dir.display());
    }

    let mut encrypted_plugins = BTreeSet::new();
    let mut encrypted_required = Vec::new();
    for m in &machos {
        if m.max_cryptid != 0 {
            if let Some(plugin_dir) = enclosing_plugin_dir(&m.rel_path) {
                encrypted_plugins.insert(plugin_dir);
            } else {
                encrypted_required.push(format!("{} (cryptid={})", m.rel_path, m.max_cryptid));
            }
        }
    }
    if !encrypted_required.is_empty() {
        bail!(
            "cannot prepare IPA: required binaries are still FairPlay-encrypted ({}); supply a decrypted IPA",
            encrypted_required.join(", ")
        );
    }

    let mut stripped_plugins = Vec::new();
    if !encrypted_plugins.is_empty() {
        if !opts.strip_encrypted_plugins {
            bail!(
                "IPA contains FairPlay-encrypted app extension(s): {}; pass --strip-encrypted-plugins to remove them",
                encrypted_plugins.into_iter().collect::<Vec<_>>().join(", ")
            );
        }
        for plugin in encrypted_plugins {
            let full = app_dir.join(&plugin);
            if full.exists() {
                fs::remove_dir_all(&full).with_context(|| format!("remove encrypted plugin {}", full.display()))?;
                println!("prep-ipa: stripped encrypted plugin {app_name}/{plugin} (cryptid!=0)");
                stripped_plugins.push(plugin);
            }
        }
        machos.clear();
        collect_machos(&app_dir, &app_dir, &mut machos)?;
    }

    let unrestricted_plists = strip_device_restrictions(&app_dir)?;
    for p in &unrestricted_plists {
        println!("prep-ipa: removed UISupportedDevices from {app_name}/{p} (thinned build, else installd error 86)");
    }

    // Order Mach-Os bottom-up: deepest nested binaries first, main bundle executable last.
    machos.sort_by(|a, b| {
        let da = a.rel_path.matches('/').count();
        let db = b.rel_path.matches('/').count();
        db.cmp(&da).then_with(|| a.rel_path.cmp(&b.rel_path))
    });

    if !opts.no_sign {
        let ldid = find_ldid()?;
        for m in &machos {
            let ident = signing_identifier(&m.abs_path);
            sign_with_ldid(&ldid, &m.abs_path, ident.as_deref())?;
        }
    }

    let mut cdhash_lines = Vec::new();
    let mut signed_records = Vec::new();
    for m in &machos {
        let bytes = fs::read(&m.abs_path)?;
        let slices = macho::describe(&bytes).map_err(|e| anyhow!("describe signed Mach-O {}: {e}", m.rel_path))?;
        for s in slices {
            cdhash_lines.push(format!("{} {app_name}/{}", s.cdhash, m.rel_path));
            signed_records.push(json!({
                "path": format!("{app_name}/{}", m.rel_path),
                "cdhash": s.cdhash,
                "arch": s.arch,
                "identifier": s.identifier,
                "page_size": s.page_size,
                "adhoc": s.adhoc,
            }));
        }
    }

    let out_ipa = opts.out.join(format!("{stem}-prepared.ipa"));
    if out_ipa.exists() {
        fs::remove_file(&out_ipa)?;
    }
    let out_ipa_abs = fs::canonicalize(&opts.out)?.join(format!("{stem}-prepared.ipa"));
    let pack = Command::new("zip")
        .args(["-q", "-r", "-y"])
        .arg(&out_ipa_abs)
        .arg(".")
        .current_dir(&stage)
        .status()
        .context("repack prepared IPA with zip")?;
    if !pack.success() {
        bail!("zip failed creating {}", out_ipa_abs.display());
    }
    fs::remove_dir_all(&stage)?;

    let out_cdhashes = opts.out.join(format!("{stem}-prepared.cdhashes"));
    fs::write(&out_cdhashes, format!("{}\n", cdhash_lines.join("\n")))?;

    let report = json!({
        "source_ipa": opts.ipa.display().to_string(),
        "prepared_ipa": out_ipa.display().to_string(),
        "cdhashes_file": out_cdhashes.display().to_string(),
        "app_name": app_name,
        "bundle_id": bundle_id,
        "executable": main_exec,
        "version": short_ver,
        "stripped_plugins": stripped_plugins,
        "unrestricted_plists": unrestricted_plists,
        "macho_count": machos.len(),
        "slices": signed_records,
    });
    let out_json = opts.out.join(format!("{stem}-prepared.json"));
    fs::write(&out_json, serde_json::to_string_pretty(&report)? + "\n")?;

    println!(
        "prep-ipa: ready {} ({}, {} Mach-Os, {} CDHashes, {} stripped plugins)",
        out_ipa.display(),
        bundle_id.as_deref().unwrap_or(&app_name),
        machos.len(),
        cdhash_lines.len(),
        stripped_plugins.len()
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_arm64_macho(cryptid: u32) -> Vec<u8> {
        let mut buf = vec![0u8; 32 + 24];
        // mach_header_64
        buf[0..4].copy_from_slice(&MH_MAGIC_64.to_le_bytes());
        buf[4..8].copy_from_slice(&CPU_TYPE_ARM64.to_le_bytes());
        buf[16..20].copy_from_slice(&1u32.to_le_bytes()); // ncmds = 1
        buf[20..24].copy_from_slice(&24u32.to_le_bytes()); // sizeofcmds = 24
                                                           // LC_ENCRYPTION_INFO_64
        buf[32..36].copy_from_slice(&LC_ENCRYPTION_INFO_64.to_le_bytes());
        buf[36..40].copy_from_slice(&24u32.to_le_bytes());
        buf[40..44].copy_from_slice(&4096u32.to_le_bytes()); // cryptoff
        buf[44..48].copy_from_slice(&4096u32.to_le_bytes()); // cryptsize
        buf[48..52].copy_from_slice(&cryptid.to_le_bytes());
        buf
    }

    #[test]
    fn detects_encrypted_and_decrypted_arm64_machos() {
        let plain = synthetic_arm64_macho(0);
        assert_eq!(max_cryptid_of_bytes(&plain).unwrap(), Some(0));
        let enc = synthetic_arm64_macho(1);
        assert_eq!(max_cryptid_of_bytes(&enc).unwrap(), Some(1));
        assert_eq!(max_cryptid_of_bytes(b"not a macho file").unwrap(), None);
    }

    #[test]
    fn identifies_enclosing_plugin_directories_only() {
        assert_eq!(enclosing_plugin_dir("PlugIns/Widget.appex/Widget").as_deref(), Some("PlugIns/Widget.appex"));
        assert_eq!(enclosing_plugin_dir("Extensions/Camera.appex/Camera").as_deref(), Some("Extensions/Camera.appex"));
        assert_eq!(enclosing_plugin_dir("Instagram"), None);
        assert_eq!(enclosing_plugin_dir("Frameworks/Foo.framework/Foo"), None);
    }

    #[test]
    fn strips_ui_supported_devices_keeping_plist_format() {
        let root = std::env::temp_dir().join(format!("oneios-prep-ipa-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let app = root.join("Telegram.app");
        let ext = app.join("PlugIns/Share.appex");
        fs::create_dir_all(&ext).unwrap();

        let mut d = plist::Dictionary::new();
        d.insert("CFBundleIdentifier".into(), "ph.telegra.Telegraph".into());
        d.insert("UISupportedDevices".into(), plist::Value::Array(vec!["iPhone10,1".into(), "iPhone14,6".into()]));
        plist::Value::Dictionary(d.clone()).to_file_binary(app.join("Info.plist")).unwrap();
        plist::Value::Dictionary(d).to_file_xml(ext.join("Info.plist")).unwrap();
        let mut clean = plist::Dictionary::new();
        clean.insert("CFBundleIdentifier".into(), "x.y".into());
        fs::create_dir_all(app.join("Frameworks/X.framework")).unwrap();
        plist::Value::Dictionary(clean).to_file_xml(app.join("Frameworks/X.framework/Info.plist")).unwrap();

        let changed = strip_device_restrictions(&app).unwrap();
        assert_eq!(changed, vec!["Info.plist".to_string(), "PlugIns/Share.appex/Info.plist".to_string()]);
        assert!(fs::read(app.join("Info.plist")).unwrap().starts_with(b"bplist"));
        assert!(!fs::read(ext.join("Info.plist")).unwrap().starts_with(b"bplist"));
        for p in [app.join("Info.plist"), ext.join("Info.plist")] {
            let v = plist::Value::from_file(&p).unwrap();
            let d = v.as_dictionary().unwrap();
            assert!(d.get("UISupportedDevices").is_none());
            assert_eq!(d.get("CFBundleIdentifier").and_then(|v| v.as_string()), Some("ph.telegra.Telegraph"));
        }
        assert!(strip_device_restrictions(&app).unwrap().is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn bundle_executables_take_their_bundle_identifier() {
        let root = std::env::temp_dir().join(format!("oneios-prep-ident-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let app = root.join("Telegram.app");
        let ext = app.join("PlugIns/Share.appex");
        fs::create_dir_all(&ext).unwrap();
        for (dir, exec, id) in
            [(&app, "Telegram", "ph.telegra.Telegraph"), (&ext, "Share", "ph.telegra.Telegraph.Share")]
        {
            let mut d = plist::Dictionary::new();
            d.insert("CFBundleExecutable".into(), exec.into());
            d.insert("CFBundleIdentifier".into(), id.into());
            plist::Value::Dictionary(d).to_file_binary(dir.join("Info.plist")).unwrap();
            fs::write(dir.join(exec), b"x").unwrap();
        }
        fs::write(app.join("libloose.dylib"), b"not signed").unwrap();
        assert_eq!(signing_identifier(&app.join("Telegram")).as_deref(), Some("ph.telegra.Telegraph"));
        assert_eq!(signing_identifier(&ext.join("Share")).as_deref(), Some("ph.telegra.Telegraph.Share"));
        assert_eq!(signing_identifier(&app.join("libloose.dylib")), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rejects_zip_path_traversal() {
        assert!(is_safe_archive_path("Payload/Instagram.app/Info.plist"));
        assert!(!is_safe_archive_path("../evil.dylib"));
        assert!(!is_safe_archive_path("/etc/passwd"));
        assert!(!is_safe_archive_path("Payload/../../escape"));
    }
}
