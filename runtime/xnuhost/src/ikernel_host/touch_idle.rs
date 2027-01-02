// SPDX-License-Identifier: MIT
//! On-demand physical input check. No new input reader, periodic timer or coordinates on the wire.
#[path = "../../../abi/camera_idle_endpoint.rs"]
mod endpoint;

use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use xh_core::evdev::{self, codes::ABS_MT_TRACKING_ID};

pub(super) struct Service {
    listener: UnixListener,
    path: PathBuf,
    since: Instant,
}

impl Service {
    pub fn new(parent: &Path) -> Option<Self> {
        let path = endpoint::Supervisor::identify(std::process::id() as i32)?.endpoint(parent);
        let listener = UnixListener::bind(&path).ok()?;
        let service = Self { listener, path, since: Instant::now() };
        std::fs::set_permissions(&service.path, std::fs::Permissions::from_mode(0o600)).ok()?;
        service.listener.set_nonblocking(true).ok()?;
        Some(service)
    }

    pub fn fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }

    /// Any event (including overrun, resync and lifted contacts) restarts the full quiet interval.
    pub fn activity(&mut self) {
        self.since = Instant::now();
    }

    pub fn answer_one(&mut self, native: Option<(RawFd, usize)>) {
        let Ok((peer, _)) = self.listener.accept() else { return };
        if !endpoint::same_uid_peer(peer.as_raw_fd(), None) {
            return;
        }
        let quiet = native.is_some_and(|(fd, slots)| {
            let idle = idle_snapshot(
                self.since.elapsed(),
                slots,
                || evdev::mt_slots(fd, ABS_MT_TRACKING_ID),
                || {
                    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                    // SAFETY: one valid descriptor, no wait. Any queued input, HUP, ERR, NVAL, EINTR vetoes exit.
                    unsafe { libc::poll(&mut p, 1, 0) == 0 }
                },
            );
            if self.since.elapsed() >= Duration::from_secs(60) && !idle {
                self.activity();
            }
            idle
        });
        let byte = u8::from(quiet);
        // SAFETY: one-byte reply on this fresh connection only. Never block the evdev worker.
        unsafe { libc::send(peer.as_raw_fd(), (&raw const byte).cast(), 1, libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) };
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // Per-supervisor pid/birthtime socket; no prior session is unlinked on bind.
        let _ = std::fs::remove_file(&self.path);
    }
}

fn idle_snapshot(
    elapsed: Duration,
    slots: usize,
    read: impl FnOnce() -> Option<[i32; 16]>,
    drained: impl FnOnce() -> bool,
) -> bool {
    elapsed >= Duration::from_secs(60)
        && (1..=16).contains(&slots)
        && read().is_some_and(|ids| ids[..slots].iter().all(|&v| v == -1))
        && drained()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;

    #[test]
    fn physical_idle_requires_whole_interval_all_hardware_slots_and_empty_queue() {
        let ok = || Some([-1; 16]);
        assert!(!idle_snapshot(Duration::from_millis(59999), 16, ok, || true));
        assert!(idle_snapshot(Duration::from_secs(60), 10, ok, || true));
        let mut held = [-1; 16];
        held[9] = 42; // includes contacts beyond the guest HID queue's five fingers
        assert!(!idle_snapshot(Duration::from_secs(62), 10, || Some(held), || true));
        for slots in [0, 17] {
            assert!(!idle_snapshot(Duration::from_secs(65), slots, ok, || true));
        }
        assert!(!idle_snapshot(Duration::from_secs(65), 10, || None, || true));
        assert!(!idle_snapshot(Duration::from_secs(65), 10, ok, || false));
    }

    #[test]
    fn private_probe_does_not_cache_a_result_or_survive_reader_shutdown() {
        let dir = std::env::temp_dir().join(format!("oneios-ci-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut service = Service::new(&dir).unwrap();
        let path = service.path.clone();
        let mut peer = UnixStream::connect(&path).unwrap();
        assert!(endpoint::same_uid_peer(peer.as_raw_fd(), Some(std::process::id() as i32)));
        assert!(!endpoint::same_uid_peer(peer.as_raw_fd(), Some(-1)));
        service.answer_one(None);
        let mut b = [9];
        peer.read_exact(&mut b).unwrap();
        assert_eq!(b, [0]);
        drop(service);
        assert!(UnixStream::connect(path).is_err());
        std::fs::remove_dir(dir).unwrap();
    }
}
