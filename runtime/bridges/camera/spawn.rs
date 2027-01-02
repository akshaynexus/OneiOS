// SPDX-License-Identifier: MIT
//! Starting a helper process with its end of a socket as descriptor 3 (the camera's and the encoder's helpers), with
//! posix_spawn as the C did: xnuhost holds gigabytes of locked guest RAM, and a fork would copy its page tables.
use std::ffi::{c_char, c_int, CString, OsString};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::time::{Duration, Instant};

extern "C" {
    static environ: *const *mut c_char;
    // bionic has them from API 28, glibc always; the libc crate declares them for glibc only.
    fn posix_spawn(
        pid: *mut libc::pid_t,
        path: *const c_char,
        actions: *const libc::c_void,
        attr: *const libc::c_void,
        argv: *const *mut c_char,
        envp: *const *mut c_char,
    ) -> c_int;
    fn posix_spawn_file_actions_init(actions: *mut libc::c_void) -> c_int;
    fn posix_spawn_file_actions_adddup2(actions: *mut libc::c_void, fd: c_int, to: c_int) -> c_int;
    fn posix_spawn_file_actions_destroy(actions: *mut libc::c_void) -> c_int;
    fn posix_spawnattr_init(attr: *mut libc::c_void) -> c_int;
    fn posix_spawnattr_setflags(attr: *mut libc::c_void, flags: libc::c_short) -> c_int;
    fn posix_spawnattr_setsigmask(attr: *mut libc::c_void, sigmask: *const libc::sigset_t) -> c_int;
    fn posix_spawnattr_destroy(attr: *mut libc::c_void) -> c_int;
}

/// POSIX_SPAWN_SETSIGMASK on both glibc and Android bionic (<spawn.h>).
const POSIX_SPAWN_SETSIGMASK: libc::c_short = 0x08;
const PRIVATE_VIDEO_ENV: &[u8] = b"ONEIOS_CAMERA_PRIVATE_VIDEO";
const PRIVATE_COMPANION_ENV: &[u8] = b"ONEIOS_CAMERA_PRIVATE_COMPANION";

fn camera_child_env(
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
    private_video: bool,
) -> Result<Vec<CString>, i32> {
    let mut child = Vec::new();
    for (name, value) in inherited {
        if name.as_bytes() == PRIVATE_VIDEO_ENV || name.as_bytes() == PRIVATE_COMPANION_ENV {
            continue; // discard stale values, including an externally inherited "1"
        }
        let mut pair = name.as_bytes().to_vec();
        pair.push(b'=');
        pair.extend_from_slice(value.as_bytes());
        child.push(CString::new(pair).map_err(|_| libc::EINVAL)?);
    }
    if private_video {
        child.push(CString::new([PRIVATE_VIDEO_ENV, b"=1"].concat()).map_err(|_| libc::EINVAL)?);
    }
    Ok(child)
}

/// Set this option only on the dedicated child. Do not mutate xnuhost's global environment.
/// All ordinary camera helper starts explicitly discard inherited opt-in values.
pub fn spawn_camera_with_fd3(
    path: &str,
    args: &[&str],
    fd: BorrowedFd<'_>,
    private_video: bool,
) -> Result<libc::pid_t, i32> {
    let env = camera_child_env(std::env::vars_os(), private_video)?;
    spawn_with_fd3_env(path, args, fd, Some(&env))
}

/// Starts `path` with `args` after argv[0] (= `path`), this process's environment, an empty signal mask (so helpers
/// like oneios-encoder / oneios-camera never inherit xnuhost's blocked vCPU real-time signals), and `fd` as its
/// descriptor 3 (dup2 clears close-on-exec on the copy; every other descriptor of ours is close-on-exec). Its pid, or
/// the errno posix_spawn gave (ENOENT for a program that is not there).
pub fn spawn_with_fd3(path: &str, args: &[&str], fd: BorrowedFd<'_>) -> Result<libc::pid_t, i32> {
    spawn_with_fd3_env(path, args, fd, None)
}

fn spawn_with_fd3_env(
    path: &str,
    args: &[&str],
    fd: BorrowedFd<'_>,
    env: Option<&[CString]>,
) -> Result<libc::pid_t, i32> {
    let einval = |_| libc::EINVAL;
    let path_c = CString::new(path).map_err(einval)?;
    let args_c = args.iter().map(|a| CString::new(*a)).collect::<Result<Vec<_>, _>>().map_err(einval)?;
    let mut argv: Vec<*mut c_char> = std::iter::once(&path_c).chain(&args_c).map(|a| a.as_ptr().cast_mut()).collect();
    argv.push(std::ptr::null_mut());
    let environment = env.map(|vars| {
        let mut ptrs: Vec<*mut c_char> = vars.iter().map(|v| v.as_ptr().cast_mut()).collect();
        ptrs.push(std::ptr::null_mut());
        ptrs
    });
    // posix_spawn_file_actions_t: 80 bytes in glibc, a pointer in bionic; this is room for either, aligned.
    let mut actions = [0u64; 16];
    let at = actions.as_mut_ptr().cast::<libc::c_void>();
    // posix_spawnattr_t: 336 bytes in glibc, a pointer in bionic; 48 u64s (384 bytes) holds either, aligned.
    let mut attr = [0u64; 48];
    let attr_p = attr.as_mut_ptr().cast::<libc::c_void>();
    let mut pid: libc::pid_t = 0;
    // SAFETY: the actions/attr objects live on the stack for the calls; argv and an explicit child environment are
    // NULL-terminated over live CStrings. Ordinary non-camera spawns retain the existing inherited-environ path.
    // Empty sigset unblocks all signals in the child.
    let rc = unsafe {
        let mut empty: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut empty);
        posix_spawn_file_actions_init(at);
        posix_spawn_file_actions_adddup2(at, fd.as_raw_fd(), 3);
        posix_spawnattr_init(attr_p);
        posix_spawnattr_setflags(attr_p, POSIX_SPAWN_SETSIGMASK);
        posix_spawnattr_setsigmask(attr_p, &empty);
        let child_env = match &environment {
            Some(vars) => vars.as_ptr(),
            None => environ,
        };
        let rc = posix_spawn(&mut pid, path_c.as_ptr(), at, attr_p, argv.as_ptr(), child_env);
        posix_spawnattr_destroy(attr_p);
        posix_spawn_file_actions_destroy(at);
        rc
    };
    if rc != 0 {
        return Err(rc);
    }
    Ok(pid)
}

/// Reaps `pid` if it has ended, without waiting (`waitpid(pid, NULL, WNOHANG)`).
pub fn reap_nowait(pid: libc::pid_t) {
    // SAFETY: a plain call on our own child.
    unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
}

fn try_reap(pid: libc::pid_t) -> bool {
    let mut status: libc::c_int = 0;
    loop {
        // SAFETY: non-blocking waitpid on our own child process.
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if r < 0 {
            let err = xh_core::sys::errno();
            if err == libc::EINTR {
                continue;
            }
            // ECHILD means it is already gone / reaped.
            return err == libc::ECHILD;
        }
        return r == pid;
    }
}

/// Linux `pidfd_open(2)` syscall number (universal 434 on x86_64 and aarch64 since Linux 5.3).
const SYS_PIDFD_OPEN: libc::c_long = 434;

/// Waits for child `pid` to exit cleanly via `pidfd_open(2)` + `poll(2)` (event-driven, zero polling),
/// escalating to `SIGTERM` after `graceful` and `SIGKILL` after `term_grace`, then reaps it with `waitpid(2)`
/// so Android camera HAL sessions and helper processes never leak.
pub fn reap_graceful(pid: libc::pid_t, graceful: Duration, term_grace: Duration) {
    if pid <= 0 || try_reap(pid) {
        return;
    }
    // SAFETY: pidfd_open(pid, 0) returns a fresh pollable fd for our un-reaped child or -1.
    let pfd = unsafe { libc::syscall(SYS_PIDFD_OPEN, pid, 0 as libc::c_uint) as libc::c_int };
    if pfd >= 0 {
        let wait_exit = |timeout: Duration| -> bool {
            let deadline = Instant::now() + timeout;
            loop {
                if try_reap(pid) {
                    return true;
                }
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    return try_reap(pid);
                }
                let mut fds = libc::pollfd { fd: pfd, events: libc::POLLIN, revents: 0 };
                let ms = rem.as_millis().clamp(1, i32::MAX as u128) as i32;
                // SAFETY: valid pollfd on our pidfd.
                let r = unsafe { libc::poll(&mut fds, 1, ms) };
                if r < 0 && xh_core::sys::errno() == libc::EINTR {
                    continue;
                }
                if r > 0 {
                    // pidfd signaled exit; reap immediately (blocking waitpid cannot hang once pidfd is readable).
                    let mut status: libc::c_int = 0;
                    // SAFETY: our own exited child process.
                    while unsafe { libc::waitpid(pid, &mut status, 0) } < 0 && xh_core::sys::errno() == libc::EINTR {}
                    return true;
                }
                return try_reap(pid);
            }
        };
        let exited = if wait_exit(graceful) {
            true
        } else {
            // SAFETY: our un-reaped child process.
            unsafe { libc::kill(pid, libc::SIGTERM) };
            wait_exit(term_grace)
        };
        if !exited {
            // SAFETY: wedged helper process; force-kill so HAL sessions cannot stay locked.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            let _ = wait_exit(Duration::from_secs(2));
        }
        // SAFETY: closes our pidfd.
        unsafe { libc::close(pfd) };
        let _ = try_reap(pid);
        return;
    }
    if try_reap(pid) {
        return;
    }
    // Fallback when pidfd_open is unavailable (kernel < 5.3 or restricted seccomp).
    // SAFETY: our un-reaped child process.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
        libc::kill(pid, libc::SIGKILL);
        let mut status: libc::c_int = 0;
        while libc::waitpid(pid, &mut status, 0) < 0 && xh_core::sys::errno() == libc::EINTR {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_child_opt_in_never_leaks_into_the_next_spawn() {
        let parent = || {
            [
                (OsString::from("PATH"), OsString::from("/bin:/usr/bin")),
                (OsString::from("ONEIOS_CAMERA_PRIVATE_VIDEO"), OsString::from("yes")),
                (OsString::from("ONEIOS_CAMERA_PRIVATE_COMPANION"), OsString::from("1")),
                (OsString::from("ONEIOS_CAMERA_PRIVATE_VIDEO_OTHER"), OsString::from("unchanged")),
            ]
        };
        let get =
            |video| camera_child_env(parent(), video).unwrap().into_iter().map(|s| s.into_bytes()).collect::<Vec<_>>();
        assert_eq!(
            get(false),
            [b"PATH=/bin:/usr/bin".to_vec(), b"ONEIOS_CAMERA_PRIVATE_VIDEO_OTHER=unchanged".to_vec()]
        );
        let mut expected = get(false);
        expected.push(b"ONEIOS_CAMERA_PRIVATE_VIDEO=1".to_vec());
        assert_eq!(get(true), expected);
        assert_eq!(get(false).len(), 2);
        assert_eq!(
            camera_child_env([(OsString::from("ONEIOS_CAMERA_PRIVATE_VIDEO"), OsString::from("1"))], false)
                .unwrap()
                .len(),
            0
        );
    }
    use std::os::fd::AsFd;

    #[test]
    fn scoped_child_environment_is_received_without_mutating_parent() {
        // Execute an ordinary host child, not a camera service. A simulated stale inherited
        // opt-in is discarded even after an enabled spawn in this same process.
        for (video, expected) in [(true, b"1,unset".as_slice()), (false, b"unset,unset")] {
            let env = camera_child_env(
                [
                    (OsString::from("ONEIOS_CAMERA_PRIVATE_VIDEO"), OsString::from("1")),
                    (OsString::from("ONEIOS_CAMERA_PRIVATE_COMPANION"), OsString::from("1")),
                ],
                video,
            )
            .unwrap();
            let (ours, theirs) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).unwrap();
            let pid = spawn_with_fd3_env(
                "/bin/sh",
                &["-c", "printf '%s,%s' \"${ONEIOS_CAMERA_PRIVATE_VIDEO-unset}\" \"${ONEIOS_CAMERA_PRIVATE_COMPANION-unset}\" >&3"],
                theirs.as_fd(),
                Some(&env),
            )
            .unwrap();
            drop(theirs);
            let mut p = libc::pollfd { fd: ours.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let mut buf = [0u8; 32];
            // SAFETY: live owned socket, bounded poll, writable fixed-length buffer; reap the
            // child before asserting so the test never leaks a process on a broken spawn.
            let read = unsafe {
                if libc::poll(&mut p, 1, 1000) > 0 && p.revents & libc::POLLIN != 0 {
                    libc::recv(ours.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT)
                } else {
                    -1
                }
            };
            reap_graceful(pid, Duration::from_millis(200), Duration::from_millis(200));
            assert_eq!(read, expected.len() as isize);
            assert_eq!(&buf[..read as usize], expected);
        }
    }

    #[test]
    fn reap_graceful_kills_and_reaps_wedged_child_ignoring_sigterm() {
        let (ours, theirs) = xh_core::fd::socket_pair(libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC).unwrap();
        // Spawn a child that traps SIGTERM and blocks reading fd 0/3 until SIGKILL arrives.
        let pid = spawn_with_fd3("/bin/sh", &["-c", "trap '' TERM; while read _; do :; done <&3"], theirs.as_fd())
            .expect("spawn /bin/sh");
        drop(theirs);
        // Keep `ours` open so fd 3 does not hit EOF; child ignores SIGTERM, so reap_graceful must escalate to SIGKILL.
        let _keep_open = ours;
        let start = Instant::now();
        reap_graceful(pid, Duration::from_millis(50), Duration::from_millis(50));
        // Must have completed well under 2 s and left no live or zombie child.
        assert!(start.elapsed() < Duration::from_secs(2));
        // SAFETY: kill(pid, 0) checks process existence.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(xh_core::sys::errno(), libc::ESRCH);
    }
}
