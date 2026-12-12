//! Own the engine process and its private lifecycle stream.
//!
//! The caller supplies a trusted executable. This layer owns exactly the direct
//! child. Session isolation and cleanup of its descendants belong to the
//! eventual namespace and cgroup supervisor.

use crate::{unix::Control, HostState};
use std::{
    io,
    net::Shutdown,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
    time::Instant,
};

const STARTING: u8 = 0;
const CANCELLED: u8 = 1;
const STARTUP_FINISHED: u8 = 2;

/// Interrupts a startup exchange from another thread. The process owner still
/// performs cleanup. Dropping this handle has no effect on startup.
pub struct StartupCancellation {
    stream: UnixStream,
    startup: Arc<AtomicU8>,
}

impl StartupCancellation {
    pub fn cancel(&self) -> io::Result<()> {
        if self.startup.compare_exchange(STARTING, CANCELLED, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            self.stream.shutdown(Shutdown::Both)?;
        }
        Ok(())
    }
}

/// Owns a native engine's direct child and control channel. Dropping the owner
/// closes the channel, then kills and reaps an engine that is still running.
pub struct Engine {
    child: OwnedChild,
    pidfd: OwnedFd,
    control: Control,
    startup: Arc<AtomicU8>,
}

impl Engine {
    /// Starts the trusted engine with one end of a private socketpair as its
    /// duplex file descriptor 0. The engine must reserve fd 0 for lifecycle
    /// frames. Its stdout and stderr are available for logs.
    ///
    /// Requires Linux pidfd support. If unavailable, startup fails and the
    /// newly spawned child is killed and reaped.
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        let (host, peer) = UnixStream::pair()?;
        let control = Control::new(host)?;
        let peer: OwnedFd = peer.into();
        command.stdin(Stdio::from(peer));
        let mut child = OwnedChild { child: command.spawn()?, status: None };
        // Child's end must close in the parent so that EOF reflects peer exit.
        drop(command);
        let pidfd = match open_pidfd(child.child.id()) {
            Ok(fd) => fd,
            Err(error) => return Err(with_cleanup(error, child.terminate())),
        };
        Ok(Self { child, pidfd, control, startup: Arc::new(AtomicU8::new(STARTING)) })
    }

    pub fn state(&self) -> HostState {
        self.control.state()
    }

    pub fn startup_cancellation(&self) -> io::Result<StartupCancellation> {
        if self.state() != HostState::AwaitHello {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "startup already attempted"));
        }
        Ok(StartupCancellation { stream: self.control.clone_stream()?, startup: self.startup.clone() })
    }

    /// Waits for Hello and Ready. Ready is a lifecycle message. It gives no
    /// assurance that the engine mapped or started the guest.
    pub fn wait_ready(&mut self, deadline: Instant) -> io::Result<()> {
        if self.state() != HostState::AwaitHello {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "startup already attempted"));
        }
        let result = self.control.wait_ready(deadline);
        let previous = self.startup.swap(STARTUP_FINISHED, Ordering::AcqRel);
        let result = if previous == CANCELLED {
            Err(io::Error::new(io::ErrorKind::Interrupted, "native runtime startup cancelled"))
        } else {
            result.and_then(|()| match self.child.try_wait()? {
                None => Ok(()),
                Some(status) => Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    format!("native runtime exited during startup: {status}"),
                )),
            })
        };
        result.map_err(|error| self.fail(error))
    }

    /// Immediately closes the protocol and kills and reaps the direct child.
    pub fn cancel(&mut self) -> io::Result<ExitStatus> {
        self.startup.store(STARTUP_FINISHED, Ordering::Release);
        self.control.abort();
        self.child.terminate()
    }

    /// Requests Stop and requires both Stopped and a successful process exit
    /// before the deadline. Any error forces cleanup.
    pub fn stop(&mut self, deadline: Instant) -> io::Result<ExitStatus> {
        if self.state() != HostState::Ready {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "native runtime is not ready"));
        }
        let result = self
            .control
            .stop(deadline)
            .and_then(|()| wait_for_exit(&self.pidfd, deadline))
            .and_then(|()| self.child.wait())
            .and_then(|status| {
                if status.success() {
                    Ok(status)
                } else {
                    Err(io::Error::other(format!("native runtime shutdown exited with {status}")))
                }
            });
        result.map_err(|error| self.fail(error))
    }

    fn fail(&mut self, error: io::Error) -> io::Error {
        with_cleanup(error, self.cancel())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.startup.store(STARTUP_FINISHED, Ordering::Release);
        if self.child.status.is_none() {
            self.control.abort();
        }
    }
}

fn with_cleanup(error: io::Error, cleanup: io::Result<ExitStatus>) -> io::Error {
    match cleanup {
        Ok(_) => error,
        Err(cleanup) => io::Error::new(error.kind(), format!("{error}; terminating/reaping native runtime: {cleanup}")),
    }
}

struct OwnedChild {
    child: Child,
    status: Option<ExitStatus>,
}

impl OwnedChild {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            self.status = self.child.try_wait()?;
        }
        Ok(self.status)
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait()?;
        self.status = Some(status);
        Ok(status)
    }

    fn terminate(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.try_wait()? {
            return Ok(status);
        }
        self.child.kill()?;
        self.wait()
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.status.is_none() {
            let _ = self.terminate();
        }
    }
}

#[allow(unsafe_code)]
fn open_pidfd(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: pid names our unreaped child. pidfd_open takes a PID and flags
    // by value and returns a new owned, close-on-exec file descriptor.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0u32) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful syscall returned a fresh descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) })
}

#[allow(unsafe_code)]
fn wait_for_exit(pidfd: &OwnedFd, deadline: Instant) -> io::Result<()> {
    let mut entry = libc::pollfd { fd: pidfd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "native runtime did not exit before shutdown deadline",
            ));
        }
        let milliseconds = remaining.as_nanos().div_ceil(1_000_000).min(libc::c_int::MAX as u128) as libc::c_int;
        // SAFETY: entry is one valid pollfd, and pidfd stays open for the call.
        let ready = unsafe { libc::poll(&mut entry, 1, milliseconds) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if ready == 0 || Instant::now() >= deadline {
            continue;
        }
        if entry.revents & libc::POLLIN != 0 {
            return Ok(());
        }
        return Err(io::Error::other(format!("unexpected native runtime pidfd event {:#x}", entry.revents)));
    }
}

#[cfg(test)]
mod tests;
