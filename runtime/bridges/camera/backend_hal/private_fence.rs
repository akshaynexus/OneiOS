// SPDX-License-Identifier: MIT
//! Release ownership gate for the optional split PRIVATE session. Linux poll
//! wakes when a dma_fence is signalled, including error completion. Readable
//! pipes/eventfds can also report POLLIN. Only sync_file's successful fence
//! status can establish that the producer finished using this buffer.
use std::os::fd::{AsRawFd, BorrowedFd};
use std::time::{Duration, Instant};

// Defined by the Linux/Android UAPI linux/sync_file.h. Header-only request:
// num_fences=0 and sync_fence_info=0 request the aggregate status and count.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[derive(Default)]
#[repr(C)]
struct SyncFileInfo {
    name: [u8; 32],
    status: i32,
    flags: u32,
    num_fences: u32,
    pad: u32,
    sync_fence_info: u64,
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn successful_status(ioctl_result: i32, status: i32, fences: u32) -> bool {
    ioctl_result == 0 && status == 1 && fences > 0
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn completed(fd: BorrowedFd<'_>) -> bool {
    const SYNC_IOC_FILE_INFO: libc::Ioctl = libc::_IOWR::<SyncFileInfo>(b'>' as u32, 4);
    const _: () = assert!(std::mem::size_of::<SyncFileInfo>() == 56);
    let mut info = SyncFileInfo::default();
    // SAFETY: fd is borrowed from a live, owned descriptor; the kernel reads
    // and writes this verified C header and receives no nested user pointer.
    let rc = unsafe { libc::ioctl(fd.as_raw_fd(), SYNC_IOC_FILE_INFO, std::ptr::from_mut(&mut info)) };
    successful_status(rc, info.status, info.num_fences)
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn completed(_fd: BorrowedFd<'_>) -> bool {
    false
}

fn wait_with(fd: BorrowedFd<'_>, timeout: Duration, check_completed: impl FnOnce(BorrowedFd<'_>) -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let remain = deadline.saturating_duration_since(Instant::now());
        if remain.is_zero() {
            return false;
        }
        let mut wait = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let millis = remain.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
        // SAFETY: one valid pollfd borrowing the descriptor for this poll only.
        let rc = unsafe { libc::poll(&mut wait, 1, millis) };
        if rc >= 0 {
            return rc == 1
                && wait.revents & libc::POLLIN != 0
                && wait.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) == 0
                && Instant::now() < deadline
                && check_completed(fd)
                && Instant::now() < deadline;
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return false;
        }
    }
}

pub(super) fn wait(fd: BorrowedFd<'_>) -> bool {
    wait_with(fd, Duration::from_secs(1), completed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::Write;
    use std::os::fd::AsFd;

    #[test]
    fn readable_fd_requires_a_successful_sync_file_status() {
        let (r, mut w) = std::io::pipe().unwrap();
        w.write_all(&[1]).unwrap();
        // Exercise the real poll and inject only the ioctl completion status.
        // ENOTTY/otherwise failed ioctl, pending, and error-signalled all fail.
        for (rc, status, count, expected) in [
            (0, 1, 1, true),
            (0, 1, 3, true),
            (0, -libc::EIO, 1, false),
            (0, 0, 1, false),
            (0, 1, 0, false),
            (-1, 1, 1, false),
        ] {
            let queried = Cell::new(false);
            assert_eq!(
                wait_with(r.as_fd(), Duration::from_secs(1), |fd| {
                    assert_eq!(fd.as_raw_fd(), r.as_raw_fd());
                    queried.set(true);
                    successful_status(rc, status, count)
                }),
                expected
            );
            assert!(queried.get());
        }
        // The real ioctl rejects the readable non-sync FD despite the positive poll.
        assert!(!wait(r.as_fd()));
    }

    #[test]
    fn timeout_and_hangup_never_consult_success_status() {
        let (r, w) = std::io::pipe().unwrap();
        let start = Instant::now();
        let never = |_: BorrowedFd<'_>| panic!("ioctl may only follow a successful poll");
        assert!(!wait_with(r.as_fd(), Duration::from_millis(5), never));
        assert!(start.elapsed() >= Duration::from_millis(5));
        drop(w);
        assert!(!wait_with(r.as_fd(), Duration::from_secs(1), never));
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn uapi_sync_file_header_layout() {
        assert_eq!(std::mem::offset_of!(SyncFileInfo, status), 32);
        assert_eq!(std::mem::offset_of!(SyncFileInfo, flags), 36);
        assert_eq!(std::mem::offset_of!(SyncFileInfo, num_fences), 40);
        assert_eq!(std::mem::offset_of!(SyncFileInfo, pad), 44);
        assert_eq!(std::mem::offset_of!(SyncFileInfo, sync_fence_info), 48);
        assert_eq!(std::mem::size_of::<SyncFileInfo>(), 56);
    }
}
