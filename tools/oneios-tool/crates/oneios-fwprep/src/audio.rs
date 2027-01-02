// SPDX-License-Identifier: GPL-3.0-or-later

//! iPad 2-channel Float32 stereo speaker DSP passthrough (`audio.go`, iDroid #5623).
//!
//! Rewrites multi-driver iPad speaker DSP graphs under `Library/Audio/Tunings/*/VAD/`
//! into flat 2-channel stereo passthroughs, bypasses `AUVolumeTaper` double attenuation
//! alongside host volume scaling, and stamps `Library/Audio/Tunings/.idroid-stereo-speaker`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value};

use crate::identity::IDENTITY_FILE;
use crate::launchd::product_name;
use crate::plistx::{dict, marshal_binary, unmarshal};
use crate::registry::REGISTRY_DIR;
use crate::util::{
    chmod, errorf, mkdir_all, path_err, read_file, read_guest_meta_xattrs, remove_all, write_file_atomic,
    write_file_atomic_with_xattrs, Result,
};

pub const PAD_AUDIO_TUNINGS_DIR: &str = "Library/Audio/Tunings";
const PAD_AUDIO_STAGE_DIR: &str = "Library/Audio/.Tunings.idroid-stage";
const PAD_AUDIO_BACKUP_DIR: &str = "Library/Audio/.Tunings.idroid-backup";
pub const PAD_STEREO_AUDIO_STAMP: &str = "Library/Audio/Tunings/.idroid-stereo-speaker";
pub const PAD_STEREO_AUDIO_VERSION: &str = "stereo-1\n";

/// Reports whether `root` belongs to an iPad firmware (iPadOS reports ProductName `"iPhone OS"`,
/// so check `identity`'s `machine=` line).
pub fn is_pad_root(root: &Path) -> bool {
    if !matches!(product_name(root).as_str(), "" | "iPhone OS" | "iOS" | "iPadOS") {
        return false;
    }
    let Ok(raw) = read_file(root.join(REGISTRY_DIR).join(IDENTITY_FILE)) else {
        return false;
    };
    String::from_utf8_lossy(&raw)
        .lines()
        .find_map(|line| line.strip_prefix("machine="))
        .is_some_and(|model| model.starts_with("iPad"))
}

#[derive(Clone, Debug)]
struct PadSpeakerGraphSpec {
    in_channels: u64,
    vol_cmd: &'static str,
}

fn valid_tuning_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\'])
}

fn as_u64(v: &Value) -> Option<u64> {
    v.as_unsigned_integer().or_else(|| v.as_signed_integer().and_then(|n| u64::try_from(n).ok()))
}

fn check_no_symlink_chain(root: &Path, rel: &Path) -> Result<Option<fs::Metadata>> {
    let mut cur = root.to_path_buf();
    let mut last_meta = None;
    for comp in rel.components() {
        cur.push(comp);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(errorf!("unexpected symlink at {}", rel.display()));
                }
                last_meta = Some(meta);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(path_err("lstat", &cur)(err)),
        }
    }
    Ok(last_meta)
}

fn is_regular_no_symlink(root: &Path, rel: &Path) -> Result<bool> {
    Ok(check_no_symlink_chain(root, rel)?.is_some_and(|m| m.is_file()))
}

fn is_dir_no_symlink(root: &Path, rel: &Path) -> Result<bool> {
    Ok(check_no_symlink_chain(root, rel)?.is_some_and(|m| m.is_dir()))
}

fn passthrough_dsp_graph(name: &str, spec: &PadSpeakerGraphSpec) -> String {
    let mut b = format!("graphName {name}\n\nin in\nout out\n\n");
    if spec.in_channels == 4 {
        b.push_str("box InSplit split 1 4\n");
        b.push_str("box InJoin join 2 1\n");
    }
    b.push_str("box NFP nfnp 1 1 ; Non Finite Protection\n");
    let use_vugd = spec.vol_cmd == "vugd";
    if use_vugd {
        b.push_str("box AUVolume ( aufx voli appl ) 1 1\n\n");
    } else {
        b.push_str("box AUVolumeTaper ( aufx volt appl ) 1 1\n\n");
    }
    if spec.in_channels == 4 {
        b.push_str("format inputFormatFixedChannelCount4 ( 48000 4 )\n");
        b.push_str("format outputFormatFixedChannelCount1 ( 48000 1 )\n");
        b.push_str("format outputFormatFixedChannelCount2 ( 48000 2 )\n\n");
        b.push_str("wire ( in 0 ) ( InSplit 0 ) inputFormatFixedChannelCount4\n");
        b.push_str("wire ( InSplit 0 ) ( InJoin 0 ) outputFormatFixedChannelCount1\n");
        b.push_str("wire ( InSplit 1 ) ( InJoin 1 ) outputFormatFixedChannelCount1\n");
        b.push_str("wire ( InJoin 0 ) ( NFP 0 ) outputFormatFixedChannelCount2\n");
        if use_vugd {
            b.push_str("wire ( NFP 0 ) ( AUVolume 0 ) outputFormatFixedChannelCount2\n");
            b.push_str("wire ( AUVolume 0 ) ( out 0 ) outputFormatFixedChannelCount2\n\n");
        } else {
            b.push_str("wire ( NFP 0 ) ( AUVolumeTaper 0 ) outputFormatFixedChannelCount2\n");
            b.push_str("wire ( AUVolumeTaper 0 ) ( out 0 ) outputFormatFixedChannelCount2\n\n");
        }
    } else {
        b.push_str("format inputFormatFixedChannelCount2 ( 48000 2 )\n\n");
        b.push_str("wire ( in 0 ) ( NFP 0 ) inputFormatFixedChannelCount2\n");
        if use_vugd {
            b.push_str("wire ( NFP 0 ) ( AUVolume 0 ) inputFormatFixedChannelCount2\n");
            b.push_str("wire ( AUVolume 0 ) ( out 0 ) inputFormatFixedChannelCount2\n\n");
        } else {
            b.push_str("wire ( NFP 0 ) ( AUVolumeTaper 0 ) inputFormatFixedChannelCount2\n");
            b.push_str("wire ( AUVolumeTaper 0 ) ( out 0 ) inputFormatFixedChannelCount2\n\n");
        }
    }
    if use_vugd {
        b.push_str("param vugd 0\n");
        b.push_str("wireGraphParam vugd (AUVolume 1601402742 0 0)\n\n");
        b.push_str("property byvl\n");
        b.push_str("wireGraphProperty byvl (AUVolume 21 0 0)\n");
    } else {
        b.push_str("param vtvs 0\n");
        b.push_str("wireGraphParam vtvs (AUVolumeTaper 4 0 0)\n\n");
        b.push_str("property vtpc in\n");
        b.push_str("wireGraphProperty vtpc (AUVolumeTaper 1987342435 0 0)\n\n");
        b.push_str("property byvt\n");
        b.push_str("wireGraphProperty byvt (AUVolumeTaper 21 0 0)\n");
    }
    b
}

/// Zeroes `AUVolumeTaper`'s gain steps 1..=16 (1025..=1040) and loudness taper trims
/// (3072..=3076) in its big-endian CoreAudio parameter table while preserving mute step 0 (1024).
fn patch_volume_taper_data(raw: &[u8]) -> Vec<u8> {
    if raw.len() < 12 {
        return raw.to_vec();
    }
    let mut out = raw.to_vec();
    let count = u32::from_be_bytes(out[8..12].try_into().unwrap()) as usize;
    for i in 0..count {
        let Some(off) = 12usize.checked_add(i.saturating_mul(8)) else {
            break;
        };
        if off + 8 > out.len() {
            break;
        }
        let id = u32::from_be_bytes(out[off..off + 4].try_into().unwrap());
        if (1025..=1040).contains(&id) || (3072..=3076).contains(&id) {
            out[off + 4..off + 8].copy_from_slice(&0.0f32.to_bits().to_be_bytes());
        }
    }
    out
}

fn rewrite_speaker_austrip(raw: &[u8]) -> Result<Vec<u8>> {
    let mut doc = unmarshal(raw)?.into_dictionary().ok_or_else(|| errorf!("austrip is not a dictionary"))?;
    if let Some(strips) = doc.get_mut("strips").and_then(Value::as_array_mut) {
        for s in strips {
            let Some(strip) = s.as_dictionary_mut() else {
                continue;
            };
            let Some(effects) = strip.get_mut("effects").and_then(Value::as_array_mut) else {
                continue;
            };
            let mut kept = Vec::with_capacity(effects.len());
            for mut item in std::mem::take(effects) {
                let Some(eff) = item.as_dictionary_mut() else {
                    continue;
                };
                match eff.get("displayname").and_then(Value::as_string) {
                    Some("NFP") => kept.push(item),
                    Some("AUVolumeTaper") => {
                        eff.insert("bypass".into(), Value::Integer(1u64.into()));
                        if let Some(preset) = eff.get_mut("aupreset").and_then(Value::as_dictionary_mut) {
                            if let Some(data) = preset.get("data").and_then(Value::as_data).map(patch_volume_taper_data)
                            {
                                preset.insert("data".into(), Value::Data(data));
                            }
                        }
                        kept.push(item);
                    }
                    Some("AUVolume") => {
                        eff.insert("bypass".into(), Value::Integer(1u64.into()));
                        kept.push(item);
                    }
                    _ => {}
                }
            }
            *effects = kept;
        }
    }
    marshal_binary(&Value::Dictionary(doc))
}

struct PendingAudioWrite {
    rel: PathBuf,
    data: Vec<u8>,
    orig: Vec<u8>,
    mode: u32,
    xattrs: Vec<(String, Vec<u8>)>,
}

type GuestFileWithMeta = (Vec<u8>, u32, Vec<(String, Vec<u8>)>);

fn read_guest_file_with_meta(path: &Path) -> Result<GuestFileWithMeta> {
    let mut f = File::options().read(true).custom_flags(libc::O_NOFOLLOW).open(path).map_err(path_err("open", path))?;
    let info = f.metadata().map_err(path_err("stat", path))?;
    let xattrs = read_guest_meta_xattrs(f.as_raw_fd());
    let mut raw = Vec::new();
    f.read_to_end(&mut raw).map_err(path_err("read", path))?;
    Ok((raw, info.permissions().mode() & 0o777, xattrs))
}

fn set_dir_xattrs(dir: &Path, xattrs: &[(String, Vec<u8>)]) -> Result<()> {
    let cpath = CString::new(dir.as_os_str().as_encoded_bytes()).map_err(|_| errorf!("invalid path"))?;
    for (name, val) in xattrs {
        let Ok(cname) = CString::new(name.as_str()) else {
            continue;
        };
        #[cfg(target_os = "macos")]
        // SAFETY: `cpath` and `cname` are NUL-terminated; `val` is valid for reads.
        let rc = unsafe { libc::setxattr(cpath.as_ptr(), cname.as_ptr(), val.as_ptr().cast(), val.len(), 0, 0) };
        #[cfg(not(target_os = "macos"))]
        // SAFETY: `cpath` and `cname` are NUL-terminated; `val` is valid for reads.
        let rc = unsafe { libc::setxattr(cpath.as_ptr(), cname.as_ptr(), val.as_ptr().cast(), val.len(), 0) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            let raw = err.raw_os_error();
            if raw != Some(libc::ENOTSUP) && raw != Some(libc::EOPNOTSUPP) && raw != Some(libc::ENOSYS) {
                return Err(path_err("setxattr", dir)(err));
            }
        }
    }
    Ok(())
}

fn stage_tunings_dir(
    src_root: &Path,
    stage_path: &Path,
    rewrites: &BTreeMap<PathBuf, PendingAudioWrite>,
) -> Result<()> {
    remove_all(stage_path)?;
    fn walk(
        src_root: &Path,
        cur: &Path,
        stage_path: &Path,
        rewrites: &BTreeMap<PathBuf, PendingAudioWrite>,
    ) -> Result<()> {
        let rel = cur.strip_prefix(src_root).map_err(|_| errorf!("path outside tunings dir"))?;
        let meta = fs::symlink_metadata(cur).map_err(path_err("lstat", cur))?;
        if meta.file_type().is_symlink() {
            return Err(errorf!("unexpected symlink at {}/{}", PAD_AUDIO_TUNINGS_DIR, rel.display()));
        }
        let dst = if rel.as_os_str().is_empty() { stage_path.to_path_buf() } else { stage_path.join(rel) };
        if meta.is_dir() {
            let mode = meta.permissions().mode() & 0o777;
            let xattrs = File::open(cur).map(|f| read_guest_meta_xattrs(f.as_raw_fd())).unwrap_or_default();
            mkdir_all(&dst, mode)?;
            chmod(&dst, mode)?;
            set_dir_xattrs(&dst, &xattrs)?;
            let mut entries = Vec::new();
            for entry in fs::read_dir(cur).map_err(path_err("readdir", cur))? {
                entries.push(entry.map_err(path_err("readdir", cur))?.path());
            }
            entries.sort();
            for child in entries {
                walk(src_root, &child, stage_path, rewrites)?;
            }
            return Ok(());
        }
        if !meta.is_file() {
            return Ok(());
        }
        if let Some(w) = rewrites.get(rel) {
            write_file_atomic_with_xattrs(&dst, &w.data, w.mode, &w.xattrs)?;
        } else {
            let (raw, mode, xattrs) = read_guest_file_with_meta(cur)?;
            write_file_atomic_with_xattrs(&dst, &raw, mode, &xattrs)?;
        }
        Ok(())
    }

    let res = walk(src_root, src_root, stage_path, rewrites).and_then(|()| {
        let stamp_name = Path::new(PAD_STEREO_AUDIO_STAMP).file_name().unwrap();
        write_file_atomic(stage_path.join(stamp_name), PAD_STEREO_AUDIO_VERSION.as_bytes())
    });
    if res.is_err() {
        let _ = remove_all(stage_path);
    }
    res
}

fn restore_audio_backup(live_path: &Path, backup_path: &Path) -> Result<()> {
    fn walk(backup_root: &Path, cur: &Path, live_path: &Path) -> Result<()> {
        for entry in fs::read_dir(cur).map_err(path_err("readdir", cur))? {
            let entry = entry.map_err(path_err("readdir", cur))?;
            let path = entry.path();
            let ft = entry.file_type().map_err(path_err("lstat", &path))?;
            if ft.is_dir() {
                walk(backup_root, &path, live_path)?;
            } else if ft.is_file() {
                let rel = path.strip_prefix(backup_root).map_err(|_| errorf!("path outside backup dir"))?;
                let (raw, mode, xattrs) = read_guest_file_with_meta(&path)?;
                let dst = live_path.join(rel);
                if let Some(parent) = dst.parent() {
                    mkdir_all(parent, 0o755)?;
                }
                write_file_atomic_with_xattrs(&dst, &raw, mode, &xattrs)?;
            }
        }
        Ok(())
    }
    walk(backup_path, backup_path, live_path)?;
    remove_all(backup_path)
}

fn speaker_needs_downmix(cfg: &Dictionary) -> bool {
    let Some(bcc) = cfg.get("busChannelCounts").and_then(Value::as_array) else {
        return false;
    };
    bcc.iter().any(|raw_pair| {
        raw_pair.as_array().and_then(|pair| pair.get(1)).and_then(as_u64).is_some_and(|out_ch| out_ch > 2)
    })
}

fn exchange_dirs(a: &Path, b: &Path) -> io::Result<()> {
    let ca = CString::new(a.as_os_str().as_encoded_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let cb = CString::new(b.as_os_str().as_encoded_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        const RENAME_EXCHANGE: libc::c_uint = 2;
        // SAFETY: `ca` and `cb` are NUL-terminated paths; renameat2 atomically swaps two entries.
        let rc = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                ca.as_ptr(),
                libc::AT_FDCWD,
                cb.as_ptr(),
                RENAME_EXCHANGE,
            )
        };
        if rc != 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: `ca` and `cb` are NUL-terminated paths; renamex_np with RENAME_SWAP swaps two entries.
        let rc = unsafe { libc::renamex_np(ca.as_ptr(), cb.as_ptr(), libc::RENAME_SWAP) };
        if rc != 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        let _ = (ca, cb);
        Err(io::Error::from_raw_os_error(libc::ENOSYS))
    }
}

/// Rewrite iPad speaker DSP graphs under `Library/Audio/Tunings/*/VAD/` into 2-channel
/// stereo passthroughs while preserving `chainType` and avoiding double volume attenuation.
pub fn prepare_pad_speaker_audio(root: &Path) -> Result<()> {
    prepare_pad_speaker_audio_with(root, exchange_dirs)
}

fn prepare_pad_speaker_audio_with(root: &Path, exchange: impl FnOnce(&Path, &Path) -> io::Result<()>) -> Result<()> {
    if !is_pad_root(root) {
        return Ok(());
    }
    let live_path = root.join(PAD_AUDIO_TUNINGS_DIR);
    let stage_path = root.join(PAD_AUDIO_STAGE_DIR);
    let backup_path = root.join(PAD_AUDIO_BACKUP_DIR);
    let stamp_path = root.join(PAD_STEREO_AUDIO_STAMP);
    if read_file(&stamp_path).as_deref().ok() == Some(PAD_STEREO_AUDIO_VERSION.as_bytes()) {
        let _ = remove_all(&stage_path);
        let _ = remove_all(&backup_path);
        return Ok(());
    }
    let _ = remove_all(&stage_path);
    match fs::symlink_metadata(&backup_path) {
        Ok(_) => restore_audio_backup(&live_path, &backup_path)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(path_err("lstat", &backup_path)(err)),
    }

    if !is_dir_no_symlink(root, Path::new(PAD_AUDIO_TUNINGS_DIR))? {
        return Ok(());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&live_path).map_err(path_err("readdir", &live_path))? {
        entries.push(entry.map_err(path_err("readdir", &live_path))?);
    }
    entries.sort_by_key(|e| e.file_name());

    let empty_propstrip = marshal_binary(&dict([("Boxes", Value::Array(Vec::new()))]))?;
    let mut rewrites: BTreeMap<PathBuf, PendingAudioWrite> = BTreeMap::new();
    let mut converted_any = false;

    for entry in entries {
        let Some(board_name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !entry.file_type().map_err(path_err("lstat", entry.path()))?.is_dir() || !valid_tuning_name(&board_name) {
            continue;
        }
        let board_rel = Path::new(PAD_AUDIO_TUNINGS_DIR).join(&board_name);
        if !is_dir_no_symlink(root, &board_rel)? {
            continue;
        }
        let vad_rel = board_rel.join("VAD");
        if !is_dir_no_symlink(root, &vad_rel)? {
            continue;
        }
        let cfg_rel = vad_rel.join("graph_configurations.plist");
        if !is_regular_no_symlink(root, &cfg_rel)? {
            continue;
        }
        let (raw_cfg, cfg_mode, cfg_xattrs) = read_guest_file_with_meta(&root.join(&cfg_rel))?;
        let mut doc = unmarshal(&raw_cfg)
            .map_err(|e| e.wrap(cfg_rel.display()))?
            .into_dictionary()
            .ok_or_else(|| errorf!("{}: expected dictionary", cfg_rel.display()))?;
        let Some(configs) = doc.get_mut("Configurations").and_then(Value::as_dictionary_mut) else {
            continue;
        };

        let mut graphs: BTreeMap<String, PadSpeakerGraphSpec> = BTreeMap::new();
        let mut austrips: BTreeSet<String> = BTreeSet::new();
        let mut propstrips: BTreeSet<String> = BTreeSet::new();

        for (key, raw_entry) in configs.iter_mut() {
            if !key.starts_with("speaker_") {
                continue;
            }
            let Some(cfg) = raw_entry.as_dictionary_mut() else {
                continue;
            };
            let needs_downmix = speaker_needs_downmix(cfg);
            let graph_name = cfg.get("graph").and_then(Value::as_string).map(str::to_owned);
            let mut graph_ok = false;
            if let Some(ref gname) = graph_name {
                if valid_tuning_name(gname) {
                    let g_rel = vad_rel.join(format!("{gname}.dspg"));
                    graph_ok = is_regular_no_symlink(root, &g_rel)?;
                }
            }
            if !graph_ok {
                if needs_downmix {
                    // Never stamp the root if any board needing downmix lacks a convertible graph.
                    return Ok(());
                }
                continue;
            }
            let graph_name = graph_name.unwrap();
            let mut in_ch = 2u64;
            if let Some(bcc) = cfg.get_mut("busChannelCounts").and_then(Value::as_array_mut) {
                for (i, raw_pair) in bcc.iter_mut().enumerate() {
                    let Some(pair) = raw_pair.as_array_mut() else {
                        continue;
                    };
                    if pair.len() < 2 {
                        continue;
                    }
                    if i == 0 {
                        if let Some(parsed) = as_u64(&pair[0]) {
                            if parsed > 0 {
                                in_ch = parsed;
                            }
                        }
                    }
                    pair[1] = Value::Integer(2u64.into());
                }
            }
            if let Some(props) = cfg.get_mut("properties").and_then(Value::as_array_mut) {
                props.retain(|rp| {
                    rp.as_dictionary().and_then(|m| m.get("ID")).and_then(Value::as_string) != Some("iods")
                });
                if props.is_empty() {
                    cfg.remove("properties");
                }
            }
            let mut vol_cmd = "vtvs";
            if let Some(vcs) = cfg.get("volumeCommands").and_then(Value::as_array) {
                if vcs.iter().any(|v| v.as_string() == Some("vugd")) {
                    vol_cmd = "vugd";
                }
            }
            let replace = match graphs.get(&graph_name) {
                None => true,
                Some(prev) => prev.vol_cmd != "vugd" && vol_cmd == "vugd",
            };
            if replace {
                graphs.insert(graph_name, PadSpeakerGraphSpec { in_channels: in_ch, vol_cmd });
            }
            if let Some(a) = cfg.get("austrip").and_then(Value::as_string) {
                if valid_tuning_name(a) {
                    austrips.insert(a.to_string());
                }
            }
            if let Some(p) = cfg.get("propstrip").and_then(Value::as_string) {
                if valid_tuning_name(p) {
                    propstrips.insert(p.to_string());
                }
            }
        }
        if graphs.is_empty() {
            continue;
        }

        let sub_board = PathBuf::from(&board_name).join("VAD");
        for (g, spec) in &graphs {
            let g_rel = vad_rel.join(format!("{g}.dspg"));
            let (orig, mode, xattrs) = read_guest_file_with_meta(&root.join(&g_rel))?;
            let rel = sub_board.join(format!("{g}.dspg"));
            rewrites.insert(
                rel.clone(),
                PendingAudioWrite { rel, data: passthrough_dsp_graph(g, spec).into_bytes(), orig, mode, xattrs },
            );
        }
        for a in &austrips {
            let a_rel = vad_rel.join(format!("{a}.austrip"));
            if !is_regular_no_symlink(root, &a_rel)? {
                continue;
            }
            let (raw, mode, xattrs) = read_guest_file_with_meta(&root.join(&a_rel))?;
            let out = rewrite_speaker_austrip(&raw).map_err(|e| e.wrap(a_rel.display()))?;
            let rel = sub_board.join(format!("{a}.austrip"));
            rewrites.insert(rel.clone(), PendingAudioWrite { rel, data: out, orig: raw, mode, xattrs });
        }
        for p in &propstrips {
            let p_rel = vad_rel.join(format!("{p}.propstrip"));
            if !is_regular_no_symlink(root, &p_rel)? {
                continue;
            }
            let (orig, mode, xattrs) = read_guest_file_with_meta(&root.join(&p_rel))?;
            let rel = sub_board.join(format!("{p}.propstrip"));
            rewrites.insert(rel.clone(), PendingAudioWrite { rel, data: empty_propstrip.clone(), orig, mode, xattrs });
        }
        let out_cfg = marshal_binary(&Value::Dictionary(doc)).map_err(|e| e.wrap(cfg_rel.display()))?;
        let rel = sub_board.join("graph_configurations.plist");
        rewrites.insert(
            rel.clone(),
            PendingAudioWrite { rel, data: out_cfg, orig: raw_cfg, mode: cfg_mode, xattrs: cfg_xattrs },
        );
        converted_any = true;
    }

    if !converted_any || rewrites.is_empty() {
        return Ok(());
    }

    // Phase 2A: stage complete migrated tree + stamp and swap atomically.
    stage_tunings_dir(&live_path, &stage_path, &rewrites)?;
    match exchange(&stage_path, &live_path) {
        Ok(()) => {
            let _ = remove_all(&stage_path);
            return Ok(());
        }
        Err(err) => {
            let _ = remove_all(&stage_path);
            if !matches!(err.raw_os_error(), Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)) {
                return Err(path_err("renameat2", &live_path)(err));
            }
        }
    }

    // Phase 2B: fallback when atomic directory exchange is unsupported.
    remove_all(&backup_path)?;
    for w in rewrites.values() {
        let dst = backup_path.join(&w.rel);
        if let Some(parent) = dst.parent() {
            if let Err(err) = mkdir_all(parent, 0o755) {
                let _ = remove_all(&backup_path);
                return Err(err);
            }
        }
        if let Err(err) = write_file_atomic_with_xattrs(&dst, &w.orig, w.mode, &w.xattrs) {
            let _ = remove_all(&backup_path);
            return Err(err);
        }
    }
    for w in rewrites.values() {
        if let Err(err) = write_file_atomic_with_xattrs(live_path.join(&w.rel), &w.data, w.mode, &w.xattrs) {
            if let Err(rerr) = restore_audio_backup(&live_path, &backup_path) {
                return Err(errorf!("{err} (rollback failed: {rerr})"));
            }
            return Err(err);
        }
    }
    if let Err(err) = write_file_atomic(&stamp_path, PAD_STEREO_AUDIO_VERSION.as_bytes()) {
        if let Err(rerr) = restore_audio_backup(&live_path, &backup_path) {
            return Err(errorf!("{err} (rollback failed: {rerr})"));
        }
        return Err(err);
    }
    let _ = remove_all(&backup_path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plistx::{int, s, write_plist};
    use crate::util::testutil::TempDir;
    use crate::util::write_file;

    fn make_pad_root(tmp: &TempDir) {
        let id_dir = tmp.join(REGISTRY_DIR);
        mkdir_all(&id_dir, 0o755).unwrap();
        write_file(id_dir.join(IDENTITY_FILE), b"machine=iPad14,1\n", 0o644).unwrap();
        let sv = tmp.join("System/Library/CoreServices/SystemVersion.plist");
        mkdir_all(sv.parent().unwrap(), 0o755).unwrap();
        write_plist(&sv, &dict([("ProductName", s("iPhone OS"))])).unwrap();
    }

    fn make_taper_blob() -> Vec<u8> {
        let entries: &[(u32, f32)] = &[(1024, -120.0), (1025, -20.5), (1040, -1.0), (3072, -3.5), (4000, 1.5)];
        let mut out = Vec::new();
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for &(id, val) in entries {
            out.extend_from_slice(&id.to_be_bytes());
            out.extend_from_slice(&val.to_bits().to_be_bytes());
        }
        out
    }

    fn seed_board(root: &Path, with_dspg: bool) {
        let vad = root.join(PAD_AUDIO_TUNINGS_DIR).join("J310/VAD");
        mkdir_all(&vad, 0o755).unwrap();
        let cfg = dict([(
            "Configurations",
            dict([(
                "speaker_default",
                dict([
                    ("chainType", s("clhs")),
                    ("graph", s("spk_graph")),
                    ("austrip", s("spk_strip")),
                    ("propstrip", s("spk_props")),
                    ("busChannelCounts", Value::Array(vec![Value::Array(vec![int(4), int(8)])])),
                    ("properties", Value::Array(vec![dict([("ID", s("iods"))]), dict([("ID", s("keep"))])])),
                ]),
            )]),
        )]);
        write_plist(vad.join("graph_configurations.plist"), &cfg).unwrap();
        if with_dspg {
            write_file(vad.join("spk_graph.dspg"), b"graphName spk_graph\n8ch original\n", 0o644).unwrap();
        }
        let austrip = dict([(
            "strips",
            Value::Array(vec![dict([(
                "effects",
                Value::Array(vec![
                    dict([("displayname", s("NFP"))]),
                    dict([("displayname", s("CrossoverEQ"))]),
                    dict([
                        ("displayname", s("AUVolumeTaper")),
                        ("bypass", int(0)),
                        ("aupreset", dict([("data", Value::Data(make_taper_blob()))])),
                    ]),
                ]),
            )])]),
        )]);
        write_plist(vad.join("spk_strip.austrip"), &austrip).unwrap();
        write_plist(vad.join("spk_props.propstrip"), &dict([("Boxes", Value::Array(vec![s("old")]))])).unwrap();
    }

    #[test]
    fn rewrites_ipad_8ch_speaker_to_stereo_passthrough_and_stamps() {
        let tmp = TempDir::new();
        make_pad_root(&tmp);
        seed_board(tmp.path(), true);

        prepare_pad_speaker_audio(tmp.path()).unwrap();

        assert_eq!(read_file(tmp.join(PAD_STEREO_AUDIO_STAMP)).unwrap(), PAD_STEREO_AUDIO_VERSION.as_bytes());
        let vad = tmp.join(PAD_AUDIO_TUNINGS_DIR).join("J310/VAD");
        let cfg = unmarshal(&read_file(vad.join("graph_configurations.plist")).unwrap()).unwrap();
        let spk = cfg.as_dictionary().unwrap()["Configurations"].as_dictionary().unwrap()["speaker_default"]
            .as_dictionary()
            .unwrap();
        assert_eq!(spk["chainType"], s("clhs"));
        let bcc = spk["busChannelCounts"].as_array().unwrap()[0].as_array().unwrap();
        assert_eq!(as_u64(&bcc[1]), Some(2));
        let props = spk["properties"].as_array().unwrap();
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].as_dictionary().unwrap()["ID"], s("keep"));

        let dspg = String::from_utf8(read_file(vad.join("spk_graph.dspg")).unwrap()).unwrap();
        assert!(dspg.contains("box InSplit split 1 4"));
        assert!(dspg.contains("box AUVolumeTaper"));

        let strip = unmarshal(&read_file(vad.join("spk_strip.austrip")).unwrap()).unwrap();
        let effects = strip.as_dictionary().unwrap()["strips"].as_array().unwrap()[0].as_dictionary().unwrap()
            ["effects"]
            .as_array()
            .unwrap();
        assert_eq!(effects.len(), 2);
        let taper = effects[1].as_dictionary().unwrap();
        assert_eq!(as_u64(&taper["bypass"]), Some(1));
        let blob = taper["aupreset"].as_dictionary().unwrap()["data"].as_data().unwrap();
        let val_at = |idx: usize| {
            f32::from_bits(u32::from_be_bytes(blob[12 + idx * 8 + 4..12 + idx * 8 + 8].try_into().unwrap()))
        };
        assert_eq!(val_at(0), -120.0); // mute step 1024 preserved
        assert_eq!(val_at(1), 0.0); // step 1025 zeroed
        assert_eq!(val_at(2), 0.0); // step 1040 zeroed
        assert_eq!(val_at(3), 0.0); // trim 3072 zeroed
        assert_eq!(val_at(4), 1.5); // unrelated id 4000 preserved

        let propstrip = unmarshal(&read_file(vad.join("spk_props.propstrip")).unwrap()).unwrap();
        assert!(propstrip.as_dictionary().unwrap()["Boxes"].as_array().unwrap().is_empty());
    }

    #[test]
    fn leaves_root_unstamped_when_downmix_graph_missing_and_skips_phone() {
        let tmp = TempDir::new();
        make_pad_root(&tmp);
        seed_board(tmp.path(), false);
        prepare_pad_speaker_audio(tmp.path()).unwrap();
        assert!(!tmp.join(PAD_STEREO_AUDIO_STAMP).exists());

        // Non-iPad root is ignored.
        let phone = TempDir::new();
        seed_board(phone.path(), true);
        prepare_pad_speaker_audio(phone.path()).unwrap();
        assert!(!phone.join(PAD_STEREO_AUDIO_STAMP).exists());
    }

    #[test]
    fn fallback_without_rename_exchange_succeeds_and_cleans_backup() {
        let tmp = TempDir::new();
        make_pad_root(&tmp);
        seed_board(tmp.path(), true);

        prepare_pad_speaker_audio_with(tmp.path(), |_, _| Err(io::Error::from_raw_os_error(libc::ENOSYS))).unwrap();
        assert_eq!(read_file(tmp.join(PAD_STEREO_AUDIO_STAMP)).unwrap(), PAD_STEREO_AUDIO_VERSION.as_bytes());
        assert!(!tmp.join(PAD_AUDIO_BACKUP_DIR).exists());
    }
}
