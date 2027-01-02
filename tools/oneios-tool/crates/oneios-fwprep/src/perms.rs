// SPDX-License-Identifier: GPL-3.0-or-later

//! Offline guest ownership xattr and standard `/private/var` permission repair
//! (`perms.go`, iDroid #5431 and #5225).

use std::collections::HashMap;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;

use crate::flags::FlagSet;
use crate::util::{errorf, path_err, Error, Result};

pub const OWNER_XATTR_NAME: &str = "user.idroid.owner";
pub const MODE_XATTR_NAME: &str = "user.idroid.mode";

#[derive(Clone, Copy, Debug)]
pub struct VerifiedFileSpec {
    pub dir: &'static str,
    pub names: &'static [&'static str],
    pub user: &'static str,
    pub uid: u32,
    pub gid: u32,
    /// Also restore missing `user.idroid.owner` on `dir` itself.
    pub repair_dir_own: bool,
    /// Require host file mode == 0600 before restoring ownership.
    pub require_0600: bool,
}

/// The keychain database and its SQLite sidecars. Without an owner xattr they appear
/// root-owned to the guest: `securityd`'s `access(2)` fails, SQLite opens the shared
/// memory file read-only, and timed write locks keep failing with `EBADF`.
/// `fwprep job` restores these before a phone boot too.
pub const KEYCHAIN_OWNER_SPEC: VerifiedFileSpec = VerifiedFileSpec {
    dir: "private/var/Keychains",
    user: "_securityd",
    uid: 64,
    gid: 64,
    repair_dir_own: false,
    require_0600: true,
    names: &["keychain-2.db", "keychain-2.db-wal", "keychain-2.db-shm"],
};

/// Verified iOS/iPadOS daemon databases under `/private/var` whose missing `user.idroid.owner`
/// xattrs cause EACCES / SQLite shm deadlocks (`securityd` on `keychain-2.db-shm`, `trustd` on
/// TrustStore/valid/ocspcache/pinningrules). Only named files and directories are touched,
/// using symlink-safe `openat(O_NOFOLLOW | O_NONBLOCK)` + create-only `fsetxattr(XATTR_CREATE)`
/// so healthy root-owned files, explicit non-default owners, malformed xattrs, and guest mode
/// overrides are never overwritten.
pub const VERIFIED_OWNER_SPECS: &[VerifiedFileSpec] = &[
    KEYCHAIN_OWNER_SPEC,
    VerifiedFileSpec {
        dir: "private/var/Keychains/Analytics",
        user: "_securityd",
        uid: 64,
        gid: 64,
        repair_dir_own: true,
        require_0600: false,
        names: &[
            "localkeychain.db",
            "localkeychain.db-wal",
            "localkeychain.db-shm",
            "ckks_analytics.db",
            "ckks_analytics.db-wal",
            "ckks_analytics.db-shm",
            "trust_analytics.db",
            "trust_analytics.db-wal",
            "trust_analytics.db-shm",
            "networking_analytics.db",
            "networking_analytics.db-wal",
            "networking_analytics.db-shm",
        ],
    },
    VerifiedFileSpec {
        dir: "private/var/protected/trustd",
        user: "_trustd",
        uid: 282,
        gid: 282,
        repair_dir_own: true,
        require_0600: false,
        names: &[
            "valid.sqlite3",
            "valid.sqlite3-wal",
            "valid.sqlite3-shm",
            "pinningrules.sqlite3",
            "pinningrules.sqlite3-wal",
            "pinningrules.sqlite3-shm",
        ],
    },
    VerifiedFileSpec {
        dir: "private/var/protected/trustd/private",
        user: "_trustd",
        uid: 282,
        gid: 282,
        repair_dir_own: true,
        require_0600: false,
        names: &[
            "TrustStore.sqlite3",
            "TrustStore.sqlite3-wal",
            "TrustStore.sqlite3-shm",
            "ocspcache.sqlite3",
            "ocspcache.sqlite3-wal",
            "ocspcache.sqlite3-shm",
            "CTExceptions.plist",
            "CARevocation.plist",
            "TransparentConnectionPins.plist",
            "com.apple.security.exception_reset_counter.plist",
        ],
    },
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RepairResult {
    pub repaired: usize,
    pub skipped: usize,
}

pub fn repair_perms_cmd(args: &[String]) -> Result<()> {
    let mut fl = FlagSet::new("repair-perms");
    fl.string("root", "", "guest root directory");
    fl.parse(args)?;
    let root = fl.get_str("root");
    if root.is_empty() || fl.narg() != 0 {
        return Err(Error::Usage);
    }
    let res = repair_permissions(Path::new(&root))?;
    println!("repaired {} skipped {}", res.repaired, res.skipped);
    Ok(())
}

fn read_passwd_owners(root: &Path) -> HashMap<String, (u32, u32)> {
    let mut out = HashMap::new();
    for rel in ["private/etc/passwd", "etc/passwd"] {
        let Ok(file) = File::open(root.join(rel)) else {
            continue;
        };
        for line in BufReader::new(file).lines().map_while(std::result::Result::ok) {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split(':');
            let (Some(user), Some(_), Some(uid_s), Some(gid_s)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            let (Ok(uid), Ok(gid)) = (uid_s.parse::<i32>(), gid_s.parse::<i32>()) else {
                continue;
            };
            if uid < 0 || gid < 0 {
                continue;
            }
            out.insert(user.to_string(), (uid as u32, gid as u32));
        }
        if !out.is_empty() {
            return out;
        }
    }
    out
}

pub fn encode_owner_xattr(uid: u32, gid: u32) -> [u8; 8] {
    let mut b = [0u8; 8];
    b[0..4].copy_from_slice(&uid.to_le_bytes());
    b[4..8].copy_from_slice(&gid.to_le_bytes());
    b
}

fn is_xattr_missing(err: &io::Error) -> bool {
    #[cfg(target_os = "macos")]
    {
        err.raw_os_error() == Some(libc::ENOATTR)
    }
    #[cfg(not(target_os = "macos"))]
    {
        err.raw_os_error() == Some(libc::ENODATA)
    }
}

fn c_path(s: &str) -> io::Result<CString> {
    CString::new(s).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

fn open_dir_no_follow(root: &Path, rel: &str) -> io::Result<OwnedFd> {
    let root_c =
        CString::new(root.as_os_str().as_encoded_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: `root_c` is NUL-terminated; flags require a directory and O_CLOEXEC.
    let raw = unsafe { libc::open(root_c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a newly opened valid file descriptor.
    let mut cur = unsafe { OwnedFd::from_raw_fd(raw) };
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        let part_c = c_path(part)?;
        // SAFETY: `cur` is an open directory fd and `part_c` is NUL-terminated.
        let next = unsafe {
            libc::openat(
                cur.as_raw_fd(),
                part_c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0,
            )
        };
        if next < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `next` is a newly opened valid file descriptor.
        cur = unsafe { OwnedFd::from_raw_fd(next) };
    }
    Ok(cur)
}

fn fgetxattr_raw(fd: RawFd, name: &CString, buf: Option<&mut [u8]>) -> io::Result<usize> {
    let (ptr, len) = match buf {
        Some(b) => (b.as_mut_ptr().cast(), b.len()),
        None => (std::ptr::null_mut(), 0),
    };
    #[cfg(target_os = "macos")]
    // SAFETY: `fd` is open, `name` is NUL-terminated, and `(ptr, len)` is either null/0 or valid writable memory.
    let n = unsafe { libc::fgetxattr(fd, name.as_ptr(), ptr, len, 0, 0) };
    #[cfg(not(target_os = "macos"))]
    // SAFETY: `fd` is open, `name` is NUL-terminated, and `(ptr, len)` is either null/0 or valid writable memory.
    let n = unsafe { libc::fgetxattr(fd, name.as_ptr(), ptr, len) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n as usize)
    }
}

fn fsetxattr_create(fd: RawFd, name: &CString, val: &[u8]) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    // SAFETY: `fd` is open, `name` is NUL-terminated, and `val` is valid for reads.
    let rc = unsafe { libc::fsetxattr(fd, name.as_ptr(), val.as_ptr().cast(), val.len(), 0, libc::XATTR_CREATE) };
    #[cfg(not(target_os = "macos"))]
    // SAFETY: `fd` is open, `name` is NUL-terminated, and `val` is valid for reads.
    let rc = unsafe { libc::fsetxattr(fd, name.as_ptr(), val.as_ptr().cast(), val.len(), libc::XATTR_CREATE) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn has_any_xattr(fd: RawFd, attr: &str) -> io::Result<bool> {
    let cname = c_path(attr)?;
    match fgetxattr_raw(fd, &cname, None) {
        Ok(_) => Ok(true),
        Err(err) if is_xattr_missing(&err) => Ok(false),
        Err(err) => Err(err),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnerAction {
    Healthy,
    Repaired,
    Skipped,
}

/// Write `user.idroid.owner` with `XATTR_CREATE` only when neither `user.idroid.owner`
/// nor `user.idroid.mode` is already present on `fd`.
fn create_missing_owner(fd: RawFd, uid: u32, gid: u32) -> io::Result<OwnerAction> {
    if has_any_xattr(fd, MODE_XATTR_NAME)? {
        return Ok(OwnerAction::Skipped);
    }
    let want = encode_owner_xattr(uid, gid);
    let owner_c = c_path(OWNER_XATTR_NAME)?;
    let mut cur = [0u8; 16];
    match fgetxattr_raw(fd, &owner_c, Some(&mut cur)) {
        Ok(n) => {
            if n == want.len() && cur[..8] == want {
                return Ok(OwnerAction::Healthy);
            }
            return Ok(OwnerAction::Skipped);
        }
        Err(err) if err.raw_os_error() == Some(libc::ERANGE) => return Ok(OwnerAction::Skipped),
        Err(err) if !is_xattr_missing(&err) => return Err(err),
        Err(_) => {}
    }
    match fsetxattr_create(fd, &owner_c, &want) {
        Ok(()) => Ok(OwnerAction::Repaired),
        Err(err) if err.raw_os_error() == Some(libc::EEXIST) => Ok(OwnerAction::Skipped),
        Err(err) => Err(err),
    }
}

fn fstat_fd(fd: RawFd) -> io::Result<libc::stat> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is open and `st` is valid writable memory.
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(st)
    }
}

/// Restore missing `user.idroid.owner` xattrs of `specs`' files and directories,
/// continuing past individual entry errors and returning both the counts and any joined errors.
pub fn repair_owners(root: &Path, specs: &[VerifiedFileSpec]) -> (RepairResult, Option<Error>) {
    let passwd = read_passwd_owners(root);
    let mut res = RepairResult::default();
    let mut errs: Vec<String> = Vec::new();

    for spec in specs {
        let dir_fd = match open_dir_no_follow(root, spec.dir) {
            Ok(fd) => fd,
            Err(err) if matches!(err.raw_os_error(), Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR)) => continue,
            Err(err) => {
                errs.push(format!("{}: {}", spec.dir, crate::util::errno_text(&err)));
                continue;
            }
        };
        let (uid, gid) = passwd.get(spec.user).copied().unwrap_or((spec.uid, spec.gid));
        if spec.repair_dir_own {
            match create_missing_owner(dir_fd.as_raw_fd(), uid, gid) {
                Ok(OwnerAction::Repaired) => res.repaired += 1,
                Ok(OwnerAction::Skipped) => res.skipped += 1,
                Ok(OwnerAction::Healthy) => {}
                Err(err) => errs.push(format!("{}: {}", spec.dir, crate::util::errno_text(&err))),
            }
        }
        for &name in spec.names {
            let Ok(name_c) = c_path(name) else {
                continue;
            };
            // O_NONBLOCK ensures a FIFO at a target path returns immediately instead of
            // blocking before the S_IFREG check below.
            // SAFETY: `dir_fd` is open and `name_c` is NUL-terminated.
            let raw = unsafe {
                libc::openat(
                    dir_fd.as_raw_fd(),
                    name_c.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                    0,
                )
            };
            if raw < 0 {
                let err = io::Error::last_os_error();
                if matches!(err.raw_os_error(), Some(libc::ENOENT | libc::ELOOP | libc::ENXIO)) {
                    continue;
                }
                errs.push(format!("{}/{name}: {}", spec.dir, crate::util::errno_text(&err)));
                continue;
            }
            // SAFETY: `raw` is a newly opened valid descriptor.
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            let st = match fstat_fd(fd.as_raw_fd()) {
                Ok(st) => st,
                Err(err) => {
                    errs.push(format!("{}/{name}: fstat: {}", spec.dir, crate::util::errno_text(&err)));
                    continue;
                }
            };
            // Require singly linked regular files.
            if (st.st_mode & libc::S_IFMT) != libc::S_IFREG || st.st_nlink != 1 {
                res.skipped += 1;
                continue;
            }
            let perm = (st.st_mode as u32) & 0o777;
            if spec.require_0600 && perm != 0o600 {
                res.skipped += 1;
                continue;
            }
            match create_missing_owner(fd.as_raw_fd(), uid, gid) {
                Ok(OwnerAction::Repaired) => res.repaired += 1,
                Ok(OwnerAction::Skipped) => res.skipped += 1,
                Ok(OwnerAction::Healthy) => {}
                Err(err) => errs.push(format!("{}/{name}: {}", spec.dir, crate::util::errno_text(&err))),
            }
        }
    }

    let joined = if errs.is_empty() { None } else { Some(Error::Msg(errs.join("\n"))) };
    (res, joined)
}

/// Restore missing `user.idroid.owner` xattrs on verified Keychain and trustd database
/// files and ensure standard `/private/var/tmp` (`01777`) and `/private/var/keybags` (`0700`)
/// directory modes.
pub fn repair_permissions(root: &Path) -> Result<RepairResult> {
    let st = std::fs::metadata(root).map_err(path_err("stat", root)).map_err(|e| e.wrap("repair-perms"))?;
    if !st.is_dir() {
        return Err(errorf!("repair-perms: {} is not a directory", root.display()));
    }
    let (mut res, owner_err) = repair_owners(root, VERIFIED_OWNER_SPECS);
    let mut errs: Vec<String> = Vec::new();
    if let Some(err) = owner_err {
        errs.push(err.to_string());
    }
    for (rel, mode) in [("private/var/tmp", 0o1777u32), ("private/var/keybags", 0o700u32)] {
        let fd = match open_dir_no_follow(root, rel) {
            Ok(fd) => fd,
            Err(err) if matches!(err.raw_os_error(), Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR)) => continue,
            Err(err) => {
                errs.push(format!("{rel}: {}", crate::util::errno_text(&err)));
                continue;
            }
        };
        if let Ok(st) = fstat_fd(fd.as_raw_fd()) {
            if (st.st_mode & 0o7777) != mode as libc::mode_t {
                // SAFETY: `fd` is an open directory descriptor.
                if unsafe { libc::fchmod(fd.as_raw_fd(), mode as libc::mode_t) } != 0 {
                    errs.push(format!("{rel}: fchmod: {}", crate::util::errno_text(&io::Error::last_os_error())));
                } else {
                    res.repaired += 1;
                }
            }
        }
    }
    if !errs.is_empty() {
        return Err(Error::Msg(errs.join("\n")));
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::testutil::TempDir;
    use crate::util::{chmod, mkdir_all, write_file};
    use std::os::unix::fs::PermissionsExt;

    fn get_owner_xattr(path: &Path) -> Option<Vec<u8>> {
        let f = File::open(path).unwrap();
        let cname = c_path(OWNER_XATTR_NAME).unwrap();
        let mut buf = [0u8; 32];
        match fgetxattr_raw(f.as_raw_fd(), &cname, Some(&mut buf)) {
            Ok(n) => Some(buf[..n].to_vec()),
            Err(_) => None,
        }
    }

    fn set_xattr(path: &Path, name: &str, val: &[u8]) -> io::Result<()> {
        let f = File::open(path)?;
        let cname = c_path(name)?;
        #[cfg(target_os = "macos")]
        let rc = unsafe { libc::fsetxattr(f.as_raw_fd(), cname.as_ptr(), val.as_ptr().cast(), val.len(), 0, 0) };
        #[cfg(not(target_os = "macos"))]
        let rc = unsafe { libc::fsetxattr(f.as_raw_fd(), cname.as_ptr(), val.as_ptr().cast(), val.len(), 0) };
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn xattrs_supported(dir: &Path) -> bool {
        let probe = dir.join(".xattr-probe");
        write_file(&probe, b"x", 0o600).unwrap();
        let ok = set_xattr(&probe, "user.oneios.probe", b"1").is_ok();
        let _ = std::fs::remove_file(&probe);
        ok
    }

    #[test]
    fn repairs_missing_keychain_owners_and_preserves_conflicts_and_overrides() {
        let tmp = TempDir::new();
        if !xattrs_supported(tmp.path()) {
            return;
        }
        let root = tmp.path();
        mkdir_all(root.join("private/etc"), 0o755).unwrap();
        write_file(root.join("private/etc/passwd"), b"_securityd:*:64:64:Security:/var/empty:/usr/bin/false\n", 0o644)
            .unwrap();
        let kc = root.join("private/var/Keychains");
        mkdir_all(&kc, 0o755).unwrap();
        let db = kc.join("keychain-2.db");
        let wal = kc.join("keychain-2.db-wal");
        let shm = kc.join("keychain-2.db-shm");
        for p in [&db, &wal, &shm] {
            write_file(p, b"data", 0o600).unwrap();
            chmod(p, 0o600).unwrap();
        }
        let (res, err) = repair_owners(root, &[KEYCHAIN_OWNER_SPEC]);
        assert!(err.is_none(), "unexpected error: {err:?}");
        assert_eq!(res, RepairResult { repaired: 3, skipped: 0 });
        for p in [&db, &wal, &shm] {
            assert_eq!(get_owner_xattr(p).as_deref(), Some(encode_owner_xattr(64, 64).as_slice()));
        }
        // Second pass sees healthy owners: 0 repaired, 0 skipped.
        let (res2, err2) = repair_owners(root, &[KEYCHAIN_OWNER_SPEC]);
        assert!(err2.is_none());
        assert_eq!(res2, RepairResult { repaired: 0, skipped: 0 });

        // Malformed owner on db, conflicting owner on wal, mode override on shm: all skipped & untouched.
        set_xattr(&db, OWNER_XATTR_NAME, b"bad").unwrap();
        set_xattr(&wal, OWNER_XATTR_NAME, &encode_owner_xattr(501, 501)).unwrap();
        let shm2 = kc.join("keychain-2.db-shm");
        std::fs::remove_file(&shm2).unwrap();
        write_file(&shm2, b"data", 0o600).unwrap();
        chmod(&shm2, 0o600).unwrap();
        set_xattr(&shm2, MODE_XATTR_NAME, &0o640u32.to_le_bytes()).unwrap();

        let (res3, err3) = repair_owners(root, &[KEYCHAIN_OWNER_SPEC]);
        assert!(err3.is_none());
        assert_eq!(res3, RepairResult { repaired: 0, skipped: 3 });
        assert_eq!(get_owner_xattr(&db).as_deref(), Some(b"bad".as_slice()));
        assert_eq!(get_owner_xattr(&wal).as_deref(), Some(encode_owner_xattr(501, 501).as_slice()));
        assert_eq!(get_owner_xattr(&shm2), None);
    }

    #[test]
    fn skips_non_0600_hardlinks_symlinks_and_fifos_and_repairs_var_modes() {
        let tmp = TempDir::new();
        if !xattrs_supported(tmp.path()) {
            return;
        }
        let root = tmp.path();
        let kc = root.join("private/var/Keychains");
        mkdir_all(&kc, 0o755).unwrap();
        mkdir_all(root.join("private/var/tmp"), 0o755).unwrap();
        chmod(root.join("private/var/tmp"), 0o755).unwrap();
        mkdir_all(root.join("private/var/keybags"), 0o755).unwrap();
        chmod(root.join("private/var/keybags"), 0o755).unwrap();

        // Non-0600 file -> skipped
        let db = kc.join("keychain-2.db");
        write_file(&db, b"data", 0o644).unwrap();
        chmod(&db, 0o644).unwrap();
        // Hard-linked file -> skipped
        let wal = kc.join("keychain-2.db-wal");
        write_file(&wal, b"data", 0o600).unwrap();
        chmod(&wal, 0o600).unwrap();
        std::fs::hard_link(&wal, kc.join("wal-alias")).unwrap();
        // FIFO -> skipped without blocking
        let shm = kc.join("keychain-2.db-shm");
        let shm_c = CString::new(shm.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(shm_c.as_ptr(), 0o600) }, 0);

        let res = repair_permissions(root).unwrap();
        assert_eq!(res, RepairResult { repaired: 2, skipped: 3 });
        assert_eq!(get_owner_xattr(&db), None);
        assert_eq!(get_owner_xattr(&wal), None);
        assert_eq!(std::fs::metadata(root.join("private/var/tmp")).unwrap().permissions().mode() & 0o7777, 0o1777);
        assert_eq!(std::fs::metadata(root.join("private/var/keybags")).unwrap().permissions().mode() & 0o7777, 0o700);
    }
}
