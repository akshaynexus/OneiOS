// SPDX-License-Identifier: GPL-3.0-or-later
//! No host fd is handed to the guest. Only the exact Camera executable can ask for the boolean,
//! and the existing cameracaptured-only stream device is unchanged.
#[path = "../../abi/camera_idle_endpoint.rs"]
mod endpoint;

use endpoint::Supervisor;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static SESSION: OnceLock<(Supervisor, PathBuf)> = OnceLock::new();
const PROBE_LIMIT: Duration = Duration::from_millis(12);

/// The runtime directly launches iKernel. Capture the supervisor's boot identity *before* guest forks.
pub fn init(configured_root: &std::ffi::CStr) {
    let Some(owner) = Supervisor::identify(unsafe { libc::getppid() }) else { return };
    let configured = Path::new(std::ffi::OsStr::from_bytes(configured_root.to_bytes()));
    if let Some(dir) = configured_parent(configured) {
        let _ = SESSION.set((owner, owner.endpoint(&dir)));
    }
}

fn configured_parent(configured: &Path) -> Option<PathBuf> {
    // xnuhost binds beside the configured root, not beside the target of a final root symlink.
    let dir = configured.parent()?;
    if dir.as_os_str().is_empty() {
        return None;
    } // xnuhost disables the endpoint for an empty root_parent
    dir.canonicalize().ok()
}

pub(super) fn read_for(exe: &[u8]) -> Option<bool> {
    crate::proc::is_camera_app(exe).then(|| SESSION.get().is_some_and(|(owner, path)| query(owner.pid, path)))
}

fn query(owner: i32, path: &Path) -> bool {
    let start = Instant::now();
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: fixed-size local sockaddr; owner-checked AF_UNIX in the host's private session directory.
    let mut address: libc::sockaddr_un = unsafe { zeroed() };
    if bytes.is_empty() || bytes.len() >= address.sun_path.len() || bytes.contains(&0) {
        return false;
    }
    address.sun_family = libc::AF_UNIX as _;
    for (c, b) in address.sun_path.iter_mut().zip(bytes) {
        *c = *b as _;
    }
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0) };
    if raw < 0 {
        return false;
    }
    // SAFETY: socket() returned an owned fd; never forward it to the application.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    if unsafe { libc::connect(fd.as_raw_fd(), (&raw const address).cast(), size_of::<libc::sockaddr_un>() as _) } != 0
        || !endpoint::same_uid_peer(raw, Some(owner))
    {
        return false;
    }
    let mut fds = libc::pollfd { fd: raw, events: libc::POLLIN, revents: 0 };
    let remaining = PROBE_LIMIT.saturating_sub(start.elapsed()).as_millis() as i32;
    if remaining == 0 || unsafe { libc::poll(&mut fds, 1, remaining) } != 1 || fds.revents & libc::POLLIN == 0 {
        return false;
    }
    let mut byte = 0u8;
    // A new connection per probe; no earlier session/attempt's success can be reused after a stall.
    unsafe {
        libc::recv(raw, (&raw mut byte).cast(), 1, libc::MSG_DONTWAIT) == 1
            && byte == 1
            && start.elapsed() < PROBE_LIMIT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    #[test]
    fn configured_parent_matches_host_across_final_and_parent_symlinks() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("oneios-guest-ci-alias-{}", std::process::id()));
        let base = dir.join("stage");
        let volume = dir.join("volumes/guest");
        let parent_alias = dir.join("stage-alias");
        let configured = parent_alias.join("root");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&volume).unwrap();
        symlink(&base, &parent_alias).unwrap();
        symlink(&volume, base.join("root")).unwrap();
        let host_dir = configured.parent().unwrap().canonicalize().unwrap();
        assert_eq!(configured_parent(&configured).as_ref(), Some(&host_dir));
        assert_ne!(configured.canonicalize().unwrap().parent(), Some(host_dir.as_path()));
        assert_eq!(configured_parent(Path::new("root")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exact_camera_only_no_success_on_missing_input() {
        for path in [b"/tmp/Camera".as_slice(), b"/Applications/Fake.app/Camera", b"/usr/libexec/cameracaptured"] {
            assert_eq!(read_for(path), None);
        }
        assert_eq!(read_for(b"/System/Cryptexes/OS/Applications/Camera.app/Camera"), Some(false));
        assert!(!query(1, Path::new("/no/such/touch-reader.sock")));
    }

    #[test]
    fn physical_probe_accepts_only_a_prompt_one_from_this_supervisor() {
        let owner = std::process::id() as i32;
        let path = std::env::temp_dir().join(format!("oneios-guest-probe-{owner}.sock"));
        let socket = UnixListener::bind(&path).unwrap();
        let (started, ready) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            started.send(()).unwrap();
            for value in [2, 0, 1] {
                let (mut peer, _) = socket.accept().unwrap();
                let _ = peer.write_all(&[value]);
            }
            let _ = socket.accept().unwrap(); // wrong peer: no read
            let (mut late, _) = socket.accept().unwrap();
            std::thread::sleep(Duration::from_millis(35));
            let _ = late.write_all(&[1]);
        });
        ready.recv().unwrap(); // the positive probe has a 12 ms deadline
        for (peer, idle) in [(owner, false), (owner, false), (owner, true), (owner + 1, false), (owner, false)] {
            assert_eq!(query(peer, &path), idle);
        }
        server.join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
