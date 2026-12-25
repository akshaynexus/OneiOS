// SPDX-License-Identifier: Apache-2.0
//! `build gunyah host-mods` and `hugepage`: the host's kernel modules, for GKI 6.6 (the Galaxy S25), 6.1 and 6.12.
//!
//! Ported from Cris's build-host-mods.sh and build-gh-hugepage.sh (crisazas/OneOS 732c97e, Apache-2.0). The modules
//! build straight from the pinned Ylarod Android DDK archives (https://cnb.cool/Ylarod/ddk-prebuilts) in
//! out/gunyah/ddk: the same kernel tree and Clang the pinned ddk-min images carried, without Docker. On an arm64
//! host (an on-phone Linux environment) the native Clang builds the same GKI trees. Outputs:
//!   out/gunyah/host/mods/{gunyah-host-share,gh-unmovable,udmabuf}-gki-<branch>.ko   (the session script insmods them)
//!   out/gunyah/host/mods/gunyah-kvcalloc-gki-6.1.ko   (guest RAM above 2 GiB on 6.1)
//!   out/gunyah/host/ksu/gh-hugepage-reserve/   the KernelSU module of the guest's 2 MiB page pool (the 6.6 build, and
//!     the others as gh_hugepage_reserve-gki-<branch>.ko)
//!     (`oneios_gunyah.sh --install-ksu-module` installs it to /data/adb/modules/gh-hugepage-reserve)

use super::{checked, copy, need, patch_files, pin, sha256_file, worker_tool, Ctx, Result, DDKS};
use oneios_common::job;
use serde_json::Value;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// One host module: its kernel branch, its folder in gunyah_host_mod, its source and the module name the session
/// script loads. 6.1 has the downstream `gh_*` driver, so its share module is another source; 6.6 and 6.12 have the
/// upstream one. The other two sources are the same for every branch (gunyah_host_mod's build.sh).
pub(crate) const HOST_MODULES: [(&str, &str, &str, &str); 10] = [
    ("6.6", "gunyah_host_share/GKI6.6", "gunyah_share_mod.c", "gunyah-host-share-gki-6.6"),
    ("6.6", "gh_unmovable/GKI6.6", "gh_unmovable.c", "gh-unmovable-gki-6.6"),
    ("6.6", "udmabuf", "udmabuf.c", "udmabuf-gki-6.6"),
    ("6.1", "gunyah_host_share/GKI6.1", "gunyah_share_mod.c", "gunyah-host-share-gki-6.1"),
    ("6.1", "gunyah_kvcalloc/GKI6.1", "gunyah_kvcalloc_mod.c", "gunyah-kvcalloc-gki-6.1"),
    ("6.1", "gh_unmovable/GKI6.6", "gh_unmovable.c", "gh-unmovable-gki-6.1"),
    ("6.1", "udmabuf", "udmabuf.c", "udmabuf-gki-6.1"),
    ("6.12", "gunyah_host_share/GKI6.6", "gunyah_share_mod.c", "gunyah-host-share-gki-6.12"),
    ("6.12", "gh_unmovable/GKI6.6", "gh_unmovable.c", "gh-unmovable-gki-6.12"),
    ("6.12", "udmabuf", "udmabuf.c", "udmabuf-gki-6.12"),
];

/// The DDK LFS batch endpoint (Ylarod/ddk-prebuilts, the prebuilts submodule of Ylarod/ddk).
const DDK_LFS_BATCH: &str = "https://cnb.cool/Ylarod/ddk-lfs.git/info/lfs/objects/batch";

/// Settings for gh-hugepage-reserve: 768 MiB kept for Android, 1 GiB active pool + 3 GiB CMA reservoir,
/// movable->CMA hook enabled, and early-boot acquire passes so KernelSU reserves hugepages before One UI fragments RAM.
const HUGEPAGE_SETTINGS: &str = "\
pool_want=512
pool_want_with_cma=2048
cma_reservoir_floor_mb=1536
cma_movable_lever=hook
system_reserve_mb=768
boot_acquire=3
boot_acquire_runs=3
boot_acquire_wait=25
";

/// Debian bookworm arm64 development packages for a static aarch64 kapi_check built with the host's
/// aarch64-linux-gnu-gcc. They are the same source packages Cris's Debian arm64 container installed. A .deb is
/// content-addressed by its SHA-256 from the bookworm Packages index.
struct Deb {
    file: &'static str,
    url: &'static str,
    sha256: &'static str,
}

const KAPI_DEBS: [Deb; 6] = [
    Deb {
        file: "libbpf-dev_1.1.2-0+deb12u1_arm64.deb",
        url: "https://deb.debian.org/debian/pool/main/libb/libbpf/libbpf-dev_1.1.2-0+deb12u1_arm64.deb",
        sha256: "969bbddd6e39ba0bedc404a51c7800c134ee8fdcecc8a93b4513a73fde32f149",
    },
    Deb {
        file: "libc6-dev_2.36-9+deb12u14_arm64.deb",
        url: "https://deb.debian.org/debian/pool/main/g/glibc/libc6-dev_2.36-9+deb12u14_arm64.deb",
        sha256: "8bc395bf2ee9939f1a6ae395f974cffdcf541d98f99adfe89ce7e4bef36d159e",
    },
    Deb {
        file: "libelf-dev_0.188-2.1_arm64.deb",
        url: "https://deb.debian.org/debian/pool/main/e/elfutils/libelf-dev_0.188-2.1_arm64.deb",
        sha256: "fe16ede10e1b80a2f882f0e83c52695e77280c61eebe7106f016d4025e82399b",
    },
    Deb {
        file: "libzstd-dev_1.5.4+dfsg2-5_arm64.deb",
        url: "https://deb.debian.org/debian/pool/main/libz/libzstd/libzstd-dev_1.5.4+dfsg2-5_arm64.deb",
        sha256: "3e734e9e8ff0fca4c213bf6e3367541e63e6ea847d30e0a3dfe229c7c101acb1",
    },
    Deb {
        file: "zlib1g-dev_1.2.13.dfsg-1_arm64.deb",
        url: "https://deb.debian.org/debian/pool/main/z/zlib/zlib1g-dev_1.2.13.dfsg-1_arm64.deb",
        sha256: "afb60f0bae432f2f0edfe2d674e99c1a13a147c9aa2b52f2f23e3df19ece76f5",
    },
    Deb {
        file: "linux-libc-dev_6.1.176-1_arm64.deb",
        url: "https://deb.debian.org/debian/pool/main/l/linux/linux-libc-dev_6.1.176-1_arm64.deb",
        sha256: "eeca5ec13bed7206f8171fab9a48e84119dcc20cc79557f104628447a524ad10",
    },
];

/// The upstream gh-hugepage-reserve v12 release's kapi_check, used only when no local aarch64 C toolchain can
/// build the helper from source (an Android phone with no cross libc). Its SHA-256 pins the archive and the member.
const KAPI_RELEASE_URL: &str =
    "https://github.com/Droid-VM/gh-hugepage-reserve/releases/download/v12/gh-hugepage-reserve-v12.zip";
const KAPI_RELEASE_SHA256: &str = "a629584f1b9ccfb97e28a18c1cbafbed899da74d1ff5cb588620019a6651eb6a";
const KAPI_RELEASE_MEMBER_SHA256: &str = "35a026a4bf32258807cbd11fe701e3ec560d6a97a7dcbf3fbae36d8012c56358";

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(30)).timeout_read(Duration::from_secs(120)).build()
}

/// Posts one download request to the DDK LFS batch API and returns the download URL and its headers.
fn lfs_download_url(agent: &ureq::Agent, oid: &str, size: u64) -> Result<(String, Vec<(String, String)>)> {
    let body = serde_json::json!({
        "operation": "download",
        "transfers": ["basic"],
        "objects": [{"oid": oid, "size": size}],
    })
    .to_string();
    let answer = agent
        .post(DDK_LFS_BATCH)
        .set("Accept", "application/vnd.git-lfs+json")
        .set("Content-Type", "application/vnd.git-lfs+json")
        .send_string(&body)
        .map_err(|e| format!("DDK LFS batch {oid}: {e}"))?;
    let doc: Value = serde_json::from_reader(answer.into_reader()).map_err(|e| format!("DDK LFS batch answer: {e}"))?;
    let object = &doc["objects"][0];
    let action = &object["actions"]["download"];
    let href = action["href"].as_str().ok_or_else(|| {
        let error = object["error"]["message"].as_str().unwrap_or("no download action");
        format!("DDK LFS object {oid}: {error}")
    })?;
    let headers = action["header"]
        .as_object()
        .map(|map| map.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned()))).collect())
        .unwrap_or_default();
    Ok((href.to_owned(), headers))
}

/// Downloads a pinned archive (or package) to DEST unless a file with the expected SHA-256 is already there.
/// The bytes go to a private part and are renamed only after the size and digest match.
fn download(
    agent: &ureq::Agent,
    url: &str,
    headers: &[(String, String)],
    sha256: &str,
    size: Option<u64>,
    dest: &Path,
    what: &str,
) -> Result<()> {
    if let Ok(meta) = fs::metadata(dest) {
        if meta.is_file() && size.is_none_or(|s| meta.len() == s) && sha256_file(dest)? == sha256 {
            return Ok(());
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let part = dest.with_extension(format!("partial.{}", std::process::id()));
    let mut last = String::new();
    for attempt in 1..=3u32 {
        let _ = fs::remove_file(&part);
        let result = (|| -> Result<()> {
            let mut request = agent.get(url);
            for (name, value) in headers {
                request = request.set(name, value);
            }
            let response = request.call().map_err(|e| format!("{url}: {e}"))?;
            if response.status() != 200 {
                return Err(format!("{url}: HTTP {}", response.status()));
            }
            let declared = size.or_else(|| response.header("Content-Length").and_then(|s| s.parse().ok()));
            let progress = declared.map(|total| job::Progress::new(&format!("download {what}"), "bytes", total));
            let mut reader = response.into_reader();
            let mut out = File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
            let mut bytes = 0u64;
            let mut buffer = vec![0u8; 1 << 20];
            loop {
                let n = reader.read(&mut buffer).map_err(|e| format!("read {url}: {e}"))?;
                if n == 0 {
                    break;
                }
                bytes += n as u64;
                if size.is_some_and(|s| bytes > s) || bytes > 4u64 << 30 {
                    return Err(format!("{what}: download is larger than expected"));
                }
                out.write_all(&buffer[..n]).map_err(|e| format!("write {}: {e}", part.display()))?;
                if let Some(p) = &progress {
                    p.add(n as u64);
                }
            }
            out.sync_all().map_err(|e| format!("{}: {e}", part.display()))?;
            drop(out);
            if let Some(expected) = size {
                if bytes != expected {
                    return Err(format!("{what}: downloaded {bytes} bytes, expected {expected}"));
                }
            }
            if let Some(p) = progress {
                p.finish();
            }
            let got = sha256_file(&part)?;
            if got != sha256 {
                return Err(format!("{what}: SHA-256 {got}, expected {sha256}"));
            }
            fs::rename(&part, dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            Ok(())
        })();
        match result {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = fs::remove_file(&part);
                last = e;
                if attempt == 3 {
                    break;
                }
            }
        }
    }
    Err(last)
}

fn fetch_lfs(agent: &ureq::Agent, oid: &str, size: u64, dest: &Path, what: &str) -> Result<()> {
    if let Ok(meta) = fs::metadata(dest) {
        if meta.is_file() && meta.len() == size && sha256_file(dest)? == oid {
            return Ok(());
        }
    }
    job::step(&format!("DDK LFS {what}"));
    let (url, headers) = lfs_download_url(agent, oid, size)?;
    download(agent, &url, &headers, oid, Some(size), dest, what)
}

/// Extracts a .tar.zst archive into an existing directory without the zstd program: ruzstd decodes the stream and
/// tar unpacks it.
fn extract_tar_zst(archive: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let file = File::open(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    let decoder = ruzstd::decoding::StreamingDecoder::new(std::io::BufReader::new(file))
        .map_err(|e| format!("{}: {e}", archive.display()))?;
    let mut tar = tar::Archive::new(decoder);
    tar.unpack(dest).map_err(|e| format!("unpack {}: {e}", archive.display()))
}

/// A directory lock on the DDK cache so parallel `host` workers never extract the same archive twice.
struct CacheLock(File);

impl CacheLock {
    fn take(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(".lock");
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(format!("lock {}: {}", path.display(), std::io::Error::last_os_error()));
        }
        Ok(Self(file))
    }
}

impl Drop for CacheLock {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

/// The DDK tree of one kernel branch: its kernel build directory and, on an x86_64 host, its Clang bin directory.
pub(crate) struct DdkTree {
    pub(crate) kdir: PathBuf,
    pub(crate) clang_bin: Option<PathBuf>,
}

fn is_host_x86_64() -> bool {
    std::env::consts::ARCH == "x86_64"
}

fn rewrite_symlink(path: &Path, src_root: &Path, kdir_root: &Path, clang_root: Option<&Path>) -> Result<()> {
    let target = fs::read_link(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = target.to_string_lossy();
    let mut new = None;
    if let Some(rest) = text.strip_prefix("/opt/ddk/src/") {
        let mut mapped = src_root.parent().unwrap_or(src_root).join(rest);
        if rest == src_root.file_name().and_then(|n| n.to_str()).unwrap_or("") {
            mapped = src_root.to_path_buf();
        }
        new = Some(mapped);
    } else if text.starts_with("/opt/ddk/kdir/") {
        let rest = text.strip_prefix("/opt/ddk/kdir/").unwrap_or("");
        let mut mapped = kdir_root.parent().unwrap_or(kdir_root).join(rest);
        if rest == kdir_root.file_name().and_then(|n| n.to_str()).unwrap_or("") {
            mapped = kdir_root.to_path_buf();
        }
        new = Some(mapped);
    } else if let Some(root) = clang_root {
        if let Some(rest) = text.strip_prefix("/opt/ddk/clang/") {
            new = Some(root.parent().unwrap_or(root).join(rest));
        }
    }
    if let Some(new) = new {
        if new != target {
            let _ = fs::remove_file(path);
            std::os::unix::fs::symlink(&new, path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

fn rewrite_symlinks(dir: &Path, src_root: &Path, kdir_root: &Path, clang_root: Option<&Path>) -> Result<()> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(now) = stack.pop() {
        let entries = fs::read_dir(&now).map_err(|e| format!("{}: {e}", now.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
            if kind.is_symlink() {
                rewrite_symlink(&path, src_root, kdir_root, clang_root)?;
            } else if kind.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(())
}

/// Relocates a freshly extracted DDK kdir from its build-time /opt/ddk prefix to OUT. The Makefile includes
/// /opt/ddk/src/<kmi>/Makefile and `source` names that tree; all other build outputs are already in kdir.
fn relocate(kdir_root: &Path, src_root: &Path, clang_root: Option<&Path>, kmi: &str) -> Result<()> {
    let makefile = kdir_root.join("Makefile");
    let text = fs::read_to_string(&makefile).map_err(|e| format!("{}: {e}", makefile.display()))?;
    let mut text = text.replace(&format!("/opt/ddk/src/{kmi}"), &src_root.to_string_lossy());
    text = text.replace(&format!("/opt/ddk/kdir/{kmi}"), &kdir_root.to_string_lossy());
    if let Some(clang) = clang_root {
        let name = clang.file_name().unwrap_or_default().to_string_lossy();
        text = text.replace(&format!("/opt/ddk/clang/{name}"), &clang.to_string_lossy());
    }
    fs::write(&makefile, text).map_err(|e| format!("{}: {e}", makefile.display()))?;
    let source = kdir_root.join("source");
    let _ = fs::remove_file(&source);
    std::os::unix::fs::symlink(src_root, &source).map_err(|e| format!("{}: {e}", source.display()))?;
    // Kbuild checks this recorded source path while reading .config; the archive was prepared under /opt/ddk.
    let auto_conf = kdir_root.join("include/config/auto.conf.cmd");
    if let Ok(text) = fs::read_to_string(&auto_conf) {
        let mut text = text.replace(&format!("/opt/ddk/src/{kmi}"), &src_root.to_string_lossy());
        text = text.replace(&format!("/opt/ddk/kdir/{kmi}"), &kdir_root.to_string_lossy());
        if let Some(clang) = clang_root {
            let name = clang.file_name().unwrap_or_default().to_string_lossy();
            text = text.replace(&format!("/opt/ddk/clang/{name}"), &clang.to_string_lossy());
        }
        fs::write(&auto_conf, text).map_err(|e| format!("{}: {e}", auto_conf.display()))?;
    }
    rewrite_symlinks(kdir_root, src_root, kdir_root, clang_root)?;
    if src_root != kdir_root {
        rewrite_symlinks(src_root, src_root, kdir_root, clang_root)?;
    }
    Ok(())
}

/// Linux Kbuild cannot handle whitespace in its source or object paths (the kernel Makefile rejects it after
/// resolving symlinks), so the Gunyah output folder must not have any.
fn make_safe_base(real: &Path) -> Result<PathBuf> {
    let real = std::path::absolute(real).map_err(|e| format!("{}: {e}", real.display()))?;
    if real.to_string_lossy().chars().any(char::is_whitespace) {
        return Err(format!(
            "Gunyah kernel module builds cannot use a path with whitespace ({}); move the checkout or set ONEIOS_GUNYAH_OUT to a path without spaces",
            real.display()
        ));
    }
    Ok(real)
}

/// Makes the pinned DDK archives of one branch available in out/gunyah/ddk and returns its located tree. The
/// extraction is cached by the three archive hashes; no Docker daemon or root is involved.
pub(crate) fn ddk_tree(ctx: &Ctx, ddk: &super::Ddk) -> Result<DdkTree> {
    let real_base = ctx.out.join("ddk");
    let archives = real_base.join("archives");
    fs::create_dir_all(&archives).map_err(|e| format!("{}: {e}", archives.display()))?;
    let _lock = CacheLock::take(&real_base)?;
    let base = make_safe_base(&real_base)?;
    let native = !is_host_x86_64();
    let marker = real_base.join(format!("{}.ready", ddk.kmi));
    let stamp = format!(
        "kdir {}\nsrc {}\nclang {}\nnative {native}\npath {}\n",
        ddk.kdir_oid,
        ddk.src_oid,
        if native { "native" } else { ddk.clang_oid },
        base.display()
    );
    let ddk_dir = base.join(&ddk.kmi);
    let src_root = ddk_dir.join("src").join(ddk.kmi);
    let kdir_root = ddk_dir.join("kdir").join(ddk.kmi);
    let clang_root = (!native).then(|| ddk_dir.join("clang").join(ddk.clang));
    let ready = fs::read_to_string(&marker).ok().as_deref() == Some(stamp.as_str())
        && src_root.join("Makefile").is_file()
        && kdir_root.join("Makefile").is_file()
        && kdir_root.join("source").exists()
        && (native || clang_root.as_ref().is_some_and(|c| c.join("bin/clang").is_file()));
    if !ready {
        let _ = fs::remove_file(&marker);
        if ddk_dir.exists() {
            fs::remove_dir_all(&ddk_dir).map_err(|e| format!("{}: {e}", ddk_dir.display()))?;
        }
        let agent = agent();
        let kdir_archive = archives.join(format!("kdir-{}.tar.zst", ddk.kmi));
        let src_archive = archives.join(format!("src-{}.tar.zst", ddk.kmi));
        fetch_lfs(&agent, ddk.kdir_oid, ddk.kdir_size, &kdir_archive, &format!("kdir {}", ddk.kmi))?;
        fetch_lfs(&agent, ddk.src_oid, ddk.src_size, &src_archive, &format!("src {}", ddk.kmi))?;
        job::step(&format!("extract DDK {} kernel tree", ddk.kmi));
        extract_tar_zst(&src_archive, &ddk_dir.join("src"))?;
        extract_tar_zst(&kdir_archive, &ddk_dir.join("kdir"))?;
        if !native {
            let clang_archive = archives.join(format!("{}.tar.zst", ddk.clang));
            fetch_lfs(&agent, ddk.clang_oid, ddk.clang_size, &clang_archive, &format!("{}", ddk.clang))?;
            job::step(&format!("extract DDK {}", ddk.clang));
            extract_tar_zst(&clang_archive, &ddk_dir.join("clang"))?;
        }
        for (path, what) in [(&src_root, "source tree"), (&kdir_root, "build tree")] {
            if !path.is_dir() {
                return Err(format!("DDK {} archive has no {what} at {}", ddk.kmi, path.display()));
            }
        }
        relocate(&kdir_root, &src_root, clang_root.as_deref(), ddk.kmi)?;
        fs::write(&marker, stamp).map_err(|e| format!("{}: {e}", marker.display()))?;
    }
    let clang_bin = match clang_root {
        Some(root) => {
            let bin = root.join("bin");
            if !bin.join("clang").is_file() {
                return Err(format!("DDK {} has no Clang at {}", ddk.kmi, bin.display()));
            }
            Some(bin)
        }
        None => None,
    };
    if native {
        // The phone and an arm64 Linux host run their own Clang; Kbuild always targets aarch64-linux-gnu for
        // ARCH=arm64, so Termux's Android Clang compiles the same GKI tree.
        for tool in
            ["clang", "ld.lld", "llvm-ar", "llvm-nm", "llvm-objcopy", "llvm-objdump", "llvm-readelf", "llvm-strip"]
        {
            worker_tool(tool).ok_or_else(|| {
                format!("DDK {} on this arm64 host needs `{tool}` in PATH (install Clang/LLVM; on Termux: pkg install clang llvm)", ddk.kmi)
            })?;
        }
    }
    Ok(DdkTree { kdir: kdir_root, clang_bin })
}

/// The PATH for a DDK build: the DDK Clang first on x86_64, else the host's PATH (already includes the Termux
/// prefix through `worker_tool`/`main`'s PATH when present).
fn ddk_path(clang_bin: Option<&Path>) -> OsString {
    let mut dirs: Vec<PathBuf> = clang_bin.map(|p| vec![p.to_path_buf()]).unwrap_or_default();
    for dir in super::tool_dirs() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

fn tool_in(clang_bin: Option<&Path>, name: &str) -> Option<PathBuf> {
    if let Some(bin) = clang_bin {
        let path = bin.join(name);
        if oneios_ios::is_executable(&path) {
            return Some(path);
        }
    }
    worker_tool(name)
}

/// Extra Kbuild arguments: without pahole, disable module BTF so Kbuild skips the pahole step.
fn btf_make_args(pahole: bool) -> &'static [&'static str] {
    if pahole {
        &[]
    } else {
        &["CONFIG_DEBUG_INFO_BTF_MODULES="]
    }
}

/// Runs `make -C KDIR M=BUILD ARCH=arm64 LLVM=1 LLVM_IAS=1 modules`, then strips the .ko with the same LLVM.
fn build_module(
    ctx: &Ctx,
    ddk: &super::Ddk,
    tree: &DdkTree,
    build_dir: &Path,
    module: &str,
    log_name: &str,
    label: &str,
) -> Result<PathBuf> {
    let make = worker_tool("make")
        .ok_or_else(|| format!("{label}: make is missing (install make; on Termux: pkg install make)"))?;
    let path = ddk_path(tree.clang_bin.as_deref());
    // Kbuild splits M= on whitespace, so use the same space-free alias for a build folder under a checkout path
    // with whitespace (the alias symlink points at out/, so the files and outputs are the same).
    let out_alias = make_safe_base(&ctx.out)?;
    let rel = build_dir.strip_prefix(&ctx.out).map_err(|_| {
        format!(
            "{}: module build folder is outside {} (use build_work under gunyah out)",
            build_dir.display(),
            ctx.out.display()
        )
    })?;
    let m_dir = out_alias.join(rel);
    if m_dir.to_string_lossy().chars().any(char::is_whitespace) {
        return Err(format!("module build folder {} contains whitespace", m_dir.display()));
    }
    // The pinned DDK .config enables CONFIG_DEBUG_INFO_BTF_MODULES, whose modfinal step runs `pahole`; the old
    // Docker images shipped it, ordinary hosts may not (GitHub's ubuntu-24.04 runner does not). Without pahole
    // Kbuild can still link the module, just without module BTF; pass the config override so it skips that step.
    let btf = worker_tool("pahole").is_some();
    let mut command = Command::new(&make);
    command
        .arg("-C")
        .arg(&tree.kdir)
        .arg(format!("M={}", m_dir.display()))
        .args(["ARCH=arm64", "LLVM=1", "LLVM_IAS=1", "modules"])
        .args(btf_make_args(btf));
    let command = command.arg(format!("-j{}", ctx.jobs)).env("PATH", &path).env("JOBS", ctx.jobs.to_string());
    job::step(label);
    crate::build_ikernel::logged(command, &ctx.log(log_name), label, |_| {})?;
    let ko = m_dir.join(format!("{module}.ko"));
    need(&ko, "the DDK build")?;
    let strip =
        tool_in(tree.clang_bin.as_deref(), "llvm-strip").ok_or_else(|| format!("{label}: llvm-strip is missing"))?;
    checked(Command::new(&strip).arg("-d").arg(&ko), &format!("llvm-strip {module}"))?;
    let _ = ddk;
    Ok(ko)
}

pub(crate) fn host_mods(ctx: &Ctx) -> Result<()> {
    let src = ctx.out.join("src/gunyah_host_mod");
    super::fetch(&pin("gunyah_host_mod"), &src, &ctx.log("fetch-gunyah_host_mod"))?;
    super::git(&src, &["checkout", "-q", "--", "."])?;
    for file in patch_files(&ctx.root, &["host-mods"])? {
        let path = file.to_string_lossy().into_owned();
        super::git(&src, &["apply", &path])?;
    }
    let out = ctx.host().join("mods");
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let work = ctx.work("host-mods");
    for (gki, dir, source, module) in HOST_MODULES {
        let ddk = DDKS.iter().find(|d| d.gki == gki).ok_or_else(|| format!("no DDK for GKI {gki}"))?;
        let tree = ddk_tree(ctx, ddk)?;
        let from = src.join(dir);
        let build = work.join(module);
        if build.exists() {
            fs::remove_dir_all(&build).map_err(|e| format!("{}: {e}", build.display()))?;
        }
        fs::create_dir_all(&build).map_err(|e| format!("{}: {e}", build.display()))?;
        copy(&from.join(source), &build.join(format!("{module}.c")))?;
        if let Ok(entries) = fs::read_dir(&from) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("h") {
                    if let Some(name) = path.file_name() {
                        copy(&path, &build.join(name))?;
                    }
                }
            }
        }
        fs::write(build.join("Makefile"), format!("obj-m += {module}.o\n"))
            .map_err(|e| format!("{}: {e}", build.join("Makefile").display()))?;
        let label = format!("{module}.ko ({} DDK)", ddk.kmi);
        let ko = build_module(ctx, ddk, &tree, &build, module, module, &label)?;
        copy(&ko, &out.join(format!("{module}.ko")))?;
    }
    let mut sums = String::new();
    for (_, _, _, module) in HOST_MODULES {
        let name = format!("{module}.ko");
        sums.push_str(&format!("{}  {name}\n", sha256_file(&out.join(&name))?));
    }
    fs::write(out.join("SHA256SUMS"), sums).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("host-mods: {}", out.display());
    Ok(())
}

/// Copies every file of FROM into TO (the module's package/module folder), folders included.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            copy_tree(&path, &target)?;
        } else {
            copy(&path, &target)?;
        }
    }
    Ok(())
}

/// Downloads and extracts the Debian arm64 dev packages into out/gunyah/ddk/arm64 when the host cross compiler
/// builds kapi_check. Nothing is needed with a native aarch64 compiler or the pinned upstream release fallback.
fn ensure_kapi_sysroot(ctx: &Ctx) -> Result<PathBuf> {
    let base = ctx.out.join("ddk");
    let _lock = CacheLock::take(&base)?;
    let root = base.join("arm64-sysroot");
    let marker = root.join(".ready");
    let mut stamp = String::new();
    for deb in &KAPI_DEBS {
        stamp.push_str(deb.sha256);
        stamp.push('\n');
    }
    if fs::read_to_string(&marker).ok().as_deref() != Some(stamp.as_str())
        || !root.join("usr/include/linux/btf.h").is_file()
        || !root.join("usr/lib/aarch64-linux-gnu/libbpf.a").is_file()
    {
        let _ = fs::remove_file(&marker);
        if root.exists() {
            fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        }
        fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let agent = agent();
        let debs = base.join("debs");
        for deb in &KAPI_DEBS {
            let path = debs.join(deb.file);
            download(&agent, deb.url, &[], deb.sha256, None, &path, deb.file)?;
            extract_deb(&path, &root)?;
        }
        fs::write(&marker, &stamp).map_err(|e| format!("{}: {e}", marker.display()))?;
    }
    Ok(root)
}

/// Reads the ar container of a Debian package and unpacks its data.tar.xz (or data.tar.zst) member.
fn extract_deb(deb: &Path, root: &Path) -> Result<()> {
    let data = fs::read(deb).map_err(|e| format!("{}: {e}", deb.display()))?;
    if !data.starts_with(b"!<arch>\n") {
        return Err(format!("{}: not a Debian ar archive", deb.display()));
    }
    let mut offset = 8usize;
    let mut payload: Option<(Vec<u8>, &'static str)> = None;
    while offset + 60 <= data.len() {
        let header = &data[offset..offset + 60];
        let name = String::from_utf8_lossy(&header[..16]).trim_end().trim_end_matches('/').to_owned();
        let size = String::from_utf8_lossy(&header[48..58])
            .trim()
            .parse::<usize>()
            .map_err(|e| format!("{}: bad ar size ({e})", deb.display()))?;
        offset += 60;
        if offset + size > data.len() {
            return Err(format!("{}: truncated ar member {name}", deb.display()));
        }
        let member = &data[offset..offset + size];
        if name == "data.tar.xz" {
            payload = Some((member.to_vec(), "xz"));
        } else if name == "data.tar.zst" {
            payload = Some((member.to_vec(), "zstd"));
        }
        offset += size + (size & 1);
    }
    let (bytes, kind) = payload.ok_or_else(|| format!("{}: no data.tar.$compression member", deb.display()))?;
    match kind {
        "xz" => {
            let xz = worker_tool("xz").unwrap_or_else(|| PathBuf::from("xz"));
            let mut child = Command::new(&xz)
                .arg("-dc")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("{}: xz: {e} (install xz-utils)", deb.display()))?;
            let mut stdin = child.stdin.take().ok_or("xz stdin")?;
            let writer = std::thread::spawn(move || stdin.write_all(&bytes));
            let stdout = child.stdout.take().ok_or("xz stdout")?;
            let mut tar = tar::Archive::new(stdout);
            let unpacked = tar.unpack(root).map_err(|e| format!("unpack {}: {e}", deb.display()));
            drop(tar);
            let wrote = writer.join().map_err(|_| format!("{}: xz input writer panicked", deb.display()))?;
            let status = child.wait().map_err(|e| format!("{}: xz wait: {e}", deb.display()))?;
            unpacked?;
            wrote.map_err(|e| format!("{}: xz input: {e}", deb.display()))?;
            if !status.success() {
                return Err(format!("{}: xz failed ({status})", deb.display()));
            }
            Ok(())
        }
        _ => {
            let mut decoder = ruzstd::decoding::StreamingDecoder::new(std::io::Cursor::new(bytes))
                .map_err(|e| format!("{}: zstd: {e}", deb.display()))?;
            let mut tar = tar::Archive::new(&mut decoder);
            tar.unpack(root).map_err(|e| format!("unpack {}: {e}", deb.display()))
        }
    }
}

/// Compiles kapi_check from abi/kapi_check.c, static aarch64, or uses the pinned upstream release member when this
/// host has no usable compiler.
fn build_kapi_check(ctx: &Ctx, src: &Path, work: &Path) -> Result<Option<PathBuf>> {
    let source = src.join("abi/kapi_check.c");
    if !source.is_file() {
        return Ok(None);
    }
    let head = src.join("abi/kapi_abi.gen.h");
    if !head.is_file() {
        return Err(format!("{}: abi/kapi_abi.gen.h is missing", src.display()));
    }
    let out = work.join("kapi_check");
    let _ = fs::remove_file(&out);
    let mut failures = Vec::new();
    if cfg!(target_arch = "x86_64") && cfg!(target_os = "linux") {
        if let Some(cc) = worker_tool("aarch64-linux-gnu-gcc") {
            match ensure_kapi_sysroot(ctx).and_then(|sysroot| {
                let root = sysroot.to_str().ok_or("sysroot is not UTF-8")?;
                job::step("kapi_check (aarch64 static)");
                crate::build_ikernel::logged(
                    Command::new(&cc)
                        .args(["-O2", "-Wall", "-static", "--sysroot", root])
                        .arg(format!("-I{}", sysroot.join("usr/include").display()))
                        .arg(format!("-I{}", sysroot.join("usr/include/aarch64-linux-gnu").display()))
                        .arg(format!("-L{}", sysroot.join("usr/lib/aarch64-linux-gnu").display()))
                        .arg(format!("-I{}", src.join("abi").display()))
                        .arg(&source)
                        .args(["-lbpf", "-lelf", "-lz", "-lzstd", "-o"])
                        .arg(&out),
                    &ctx.log("kapi_check"),
                    "kapi_check (aarch64 static)",
                    |_| {},
                )?;
                need(&out, "the kapi_check build")?;
                Ok(())
            }) {
                Ok(()) => {
                    strip_out(ctx, &out)?;
                    return Ok(Some(out));
                }
                Err(e) => failures.push(e),
            }
        } else {
            failures.push("aarch64-linux-gnu-gcc is not installed".into());
        }
    } else if cfg!(target_arch = "aarch64") && !cfg!(target_os = "android") {
        if let Some(cc) = worker_tool("cc").or_else(|| worker_tool("gcc")) {
            let result = (|| -> Result<()> {
                job::step("kapi_check (aarch64 static)");
                crate::build_ikernel::logged(
                    Command::new(&cc)
                        .args(["-O2", "-Wall", "-static"])
                        .arg(format!("-I{}", src.join("abi").display()))
                        .arg(&source)
                        .args(["-lbpf", "-lelf", "-lz", "-lzstd", "-o"])
                        .arg(&out),
                    &ctx.log("kapi_check"),
                    "kapi_check (aarch64 static)",
                    |_| {},
                )?;
                need(&out, "the kapi_check build")?;
                strip_out(ctx, &out)?;
                Ok(())
            })();
            match result {
                Ok(()) => return Ok(Some(out)),
                Err(e) => failures.push(e),
            }
        }
    }
    // No usable compiler: the pinned upstream release member (the same commit's kapi_check) is a static aarch64 ELF
    // and load.sh fail-opens if it is absent, so a refused download only loses the ABI preflight.
    match fetch_kapi_release(ctx).and_then(|zip| unpack_kapi_release(&zip, &out)) {
        Ok(()) => {
            strip_out(ctx, &out)?;
            Ok(Some(out))
        }
        Err(error) => {
            let why = if failures.is_empty() { String::new() } else { format!(" ({})", failures.join("; ")) };
            eprintln!("kapi_check: building from source was not possible{why}: {error}");
            Ok(None)
        }
    }
}

fn strip_out(ctx: &Ctx, out: &Path) -> Result<()> {
    let strip = worker_tool("llvm-strip").or_else(|| worker_tool("strip"));
    if let Some(strip) = strip {
        let _ = crate::build_ikernel::logged(
            Command::new(&strip).arg("--strip-all").arg(out),
            &ctx.log("kapi_check"),
            "strip kapi_check",
            |_| {},
        );
    }
    let mut perms = fs::metadata(out).map_err(|e| format!("{}: {e}", out.display()))?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(out, perms).map_err(|e| format!("{}: {e}", out.display()))
}

fn fetch_kapi_release(ctx: &Ctx) -> Result<PathBuf> {
    let dir = ctx.out.join("ddk/kapi-release");
    let zip = dir.join("gh-hugepage-reserve-v12.zip");
    let agent = agent();
    download(&agent, KAPI_RELEASE_URL, &[], KAPI_RELEASE_SHA256, None, &zip, "kapi_check release")?;
    Ok(zip)
}

fn unpack_kapi_release(zip: &Path, out: &Path) -> Result<()> {
    let unzip = worker_tool("unzip")
        .ok_or_else(|| "unzip is missing (install unzip; on Termux: pkg install unzip)".to_owned())?;
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let status = Command::new(&unzip)
        .arg("-qq")
        .arg("-p")
        .arg(zip)
        .arg("kapi_check")
        .stdout(Stdio::from(File::create(out).map_err(|e| format!("{}: {e}", out.display()))?))
        .status()
        .map_err(|e| format!("unzip: {e}"))?;
    if !status.success() {
        return Err(format!("{}: unzip failed ({status})", zip.display()));
    }
    let got = sha256_file(out)?;
    if got != KAPI_RELEASE_MEMBER_SHA256 {
        let _ = fs::remove_file(out);
        return Err(format!("upstream kapi_check has SHA-256 {got}, expected {KAPI_RELEASE_MEMBER_SHA256}"));
    }
    Ok(())
}

pub(crate) fn hugepage(ctx: &Ctx) -> Result<()> {
    let src = ctx.out.join("src/gh-hugepage-reserve");
    super::fetch(&pin("gh-hugepage-reserve"), &src, &ctx.log("fetch-gh-hugepage-reserve"))?;
    let abi = src.join("abi");
    if abi.join("gen_kapi.awk").is_file() && abi.join("kapi_abi.tsv").is_file() {
        let awk = worker_tool("awk").or_else(|| worker_tool("gawk")).ok_or("hugepage: awk is missing")?;
        let header = File::create(abi.join("kapi_abi.gen.h")).map_err(|e| format!("{}: {e}", abi.display()))?;
        checked(
            Command::new(&awk).arg("-f").arg(abi.join("gen_kapi.awk")).arg(abi.join("kapi_abi.tsv")).stdout(header),
            "gen_kapi.awk",
        )?;
    }
    let work = ctx.work("gh-hugepage-reserve");
    let ko_dir = work.join("ko");
    fs::create_dir_all(&ko_dir).map_err(|e| format!("{}: {e}", ko_dir.display()))?;
    for ddk in &DDKS {
        let tree = ddk_tree(ctx, ddk)?;
        let build = work.join("build").join(&ddk.kmi);
        if build.exists() {
            fs::remove_dir_all(&build).map_err(|e| format!("{}: {e}", build.display()))?;
        }
        fs::create_dir_all(&build).map_err(|e| format!("{}: {e}", build.display()))?;
        if src.join("parts").is_dir() {
            copy_tree(&src.join("parts"), &build.join("parts"))?;
        }
        if abi.is_dir() {
            copy_tree(&abi, &build.join("abi"))?;
        }
        copy(&src.join("gh_hugepage_reserve.c"), &build.join("gh_hugepage_reserve.c"))?;
        fs::write(
            build.join("Makefile"),
            "obj-m += gh_hugepage_reserve.o\nccflags-y += -Wno-missing-prototypes -Wno-unused-function\n",
        )
        .map_err(|e| format!("{}: {e}", build.join("Makefile").display()))?;
        let label = format!("gh_hugepage_reserve.ko for {}", ddk.gki);
        let ko = build_module(
            ctx,
            ddk,
            &tree,
            &build,
            "gh_hugepage_reserve",
            &format!("gh-hugepage-reserve-{}", ddk.gki),
            &label,
        )?;
        copy(&ko, &ko_dir.join(format!("{}.ko", ddk.kmi)))?;
        need(&ko_dir.join(format!("{}.ko", ddk.kmi)), "the DDK build")?;
    }
    if let Some(kapi) = build_kapi_check(ctx, &src, &work)? {
        let dest = work.join("kapi_check");
        if kapi != dest {
            copy(&kapi, &dest)?;
        }
    }
    let module = ctx.host().join("ksu/gh-hugepage-reserve");
    let _ = fs::remove_dir_all(&module);
    fs::create_dir_all(&module).map_err(|e| format!("{}: {e}", module.display()))?;
    copy_tree(&src.join("package/module"), &module)?;
    copy(&src.join("package/module.prop"), &module.join("module.prop"))?;
    for ddk in &DDKS {
        // load.sh loads gh_hugepage_reserve.ko: the 6.6 build, unless the session script installs another branch's.
        let name = match ddk.gki {
            "6.6" => "gh_hugepage_reserve.ko".to_string(),
            gki => format!("gh_hugepage_reserve-gki-{gki}.ko"),
        };
        copy(&ko_dir.join(format!("{}.ko", ddk.kmi)), &module.join(name))?;
    }
    if work.join("kapi_check").is_file() {
        copy(&work.join("kapi_check"), &module.join("kapi_check"))?;
    }
    fs::write(module.join("settings.prop"), HUGEPAGE_SETTINGS).map_err(|e| format!("{}: {e}", module.display()))?;
    println!("hugepage: {}", module.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_gunyah::DDKS;

    #[test]
    fn the_session_script_loads_these_modules() {
        let script = include_str!("../../../../../../runtime/scripts/oneios_gunyah.sh");
        for (gki, _, _, module) in HOST_MODULES {
            let name = module.strip_suffix(gki).expect("a module is named after its branch");
            assert!(script.contains(&format!("mods/{name}${{GKI}}.ko")), "{module}");
        }
        for ddk in &DDKS {
            assert!(script.contains(&format!("{}.*) echo {} ;;", ddk.gki, ddk.gki)), "{}", ddk.gki);
            for name in ["gunyah-host-share", "gh-unmovable", "udmabuf"] {
                let module = format!("{name}-gki-{}", ddk.gki);
                assert!(HOST_MODULES.iter().any(|(_, _, _, m)| *m == module), "{module}");
            }
        }
        // Every built module is packed, and nothing else is.
        let packed: Vec<_> =
            crate::build_package::GUNYAH_HOST_FILES.iter().filter(|n| n.starts_with("mods/")).collect();
        assert_eq!(packed.len(), HOST_MODULES.len());
        for name in packed {
            assert!(HOST_MODULES.iter().any(|(_, _, _, m)| *name == format!("mods/{m}.ko")), "{name}");
        }
    }

    #[test]
    fn hugepage_settings_enable_early_boot_acquire_and_cma_lever() {
        for required in [
            "pool_want=512\n",
            "pool_want_with_cma=2048\n",
            "cma_reservoir_floor_mb=1536\n",
            "cma_movable_lever=hook\n",
            "system_reserve_mb=768\n",
            "boot_acquire=3\n",
            "boot_acquire_runs=3\n",
            "boot_acquire_wait=25\n",
        ] {
            assert!(HUGEPAGE_SETTINGS.contains(required), "missing {required:?} in HUGEPAGE_SETTINGS");
        }
    }

    #[test]
    fn the_ddk_pins_are_sha256_content_hashes_and_sizes() {
        for ddk in &DDKS {
            for (oid, size) in
                [(ddk.kdir_oid, ddk.kdir_size), (ddk.src_oid, ddk.src_size), (ddk.clang_oid, ddk.clang_size)]
            {
                assert_eq!(oid.len(), 64, "{}", ddk.kmi);
                assert!(oid.bytes().all(|b| b.is_ascii_hexdigit()), "{}", ddk.kmi);
                assert!(size > 1_000_000, "{}", ddk.kmi);
            }
            assert!(ddk.kmi.starts_with("android"));
            assert!(ddk.clang.starts_with("clang-r"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for deb in &KAPI_DEBS {
            assert_eq!(deb.sha256.len(), 64, "{}", deb.file);
            assert!(seen.insert(deb.file), "duplicate {}", deb.file);
        }
        assert!(KAPI_RELEASE_SHA256.len() == 64 && KAPI_RELEASE_MEMBER_SHA256.len() == 64);
    }

    #[test]
    fn a_ddk_tree_relocates_its_makefile_and_source_link() {
        let dir = std::env::temp_dir().join(format!("oneios-ddk-relocate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let src = dir.join("src/android15-6.6");
        let kdir = dir.join("kdir/android15-6.6");
        let clang = dir.join("clang/clang-r510928");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&kdir).unwrap();
        fs::create_dir_all(&clang).unwrap();
        fs::write(src.join("Makefile"), "# kernel\n").unwrap();
        fs::write(kdir.join("Makefile"), "include /opt/ddk/src/android15-6.6/Makefile\n").unwrap();
        fs::create_dir_all(kdir.join("include/config")).unwrap();
        fs::write(kdir.join("include/config/auto.conf.cmd"), "ifneq \"$(srctree)\" \"/opt/ddk/src/android15-6.6\"\n")
            .unwrap();
        std::os::unix::fs::symlink("/opt/ddk/src/android15-6.6", kdir.join("source")).unwrap();
        relocate(&kdir, &src, Some(&clang), "android15-6.6").unwrap();
        let text = fs::read_to_string(kdir.join("Makefile")).unwrap();
        assert!(text.contains(&src.display().to_string()));
        assert!(!text.contains("/opt/ddk"));
        let auto = fs::read_to_string(kdir.join("include/config/auto.conf.cmd")).unwrap();
        assert!(auto.contains(&src.display().to_string()));
        assert!(!auto.contains("/opt/ddk"));
        assert_eq!(fs::read_link(kdir.join("source")).unwrap(), src);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_checkout_path_with_a_space_is_refused_for_kbuild() {
        let real = std::env::temp_dir().join(format!("oneios ddk space {}", std::process::id()));
        let _ = fs::remove_dir_all(&real);
        fs::create_dir_all(&real).unwrap();
        let error = make_safe_base(&real).unwrap_err();
        assert!(error.contains("whitespace") && error.contains("ONEIOS_GUNYAH_OUT"), "{error}");
        fs::remove_dir_all(&real).unwrap();
        let plain = std::env::temp_dir().join(format!("oneios-ddk-plain-{}", std::process::id()));
        assert_eq!(make_safe_base(&plain).unwrap(), std::path::absolute(&plain).unwrap());
    }

    #[test]
    fn no_docker_is_needed_for_the_modules() {
        let source = include_str!("modules.rs");
        assert!(!source.contains("Command::new(\"docker\")"));
        assert!(!source.contains("std::env::var_os(\"DOCKER\")"));
        assert!(source.contains("ruzstd"));
    }

    #[test]
    fn module_btf_is_skipped_when_pahole_is_missing() {
        assert_eq!(btf_make_args(true), &[] as &[&str]);
        assert_eq!(btf_make_args(false), &["CONFIG_DEBUG_INFO_BTF_MODULES="]);
    }
}
