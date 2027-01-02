// SPDX-License-Identifier: MIT
//! Private, session-specific Camera idle endpoint. PID alone is not a session identity.
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Supervisor {
    pub pid: i32,
    ticks: u64,
}

impl Supervisor {
    pub fn identify(pid: i32) -> Option<Self> {
        if pid <= 1 {
            return None;
        }
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // comm may contain spaces and parentheses. After its last ')' the first word is field 3.
        let ticks = stat.rsplit_once(')')?.1.split_ascii_whitespace().nth(19)?.parse::<u64>().ok()?;
        (ticks != 0).then_some(Self { pid, ticks })
    }

    pub fn endpoint(self, parent: &Path) -> PathBuf {
        parent.join(format!("ci-{:x}-{:x}.sock", self.pid, self.ticks))
    }
}

pub fn same_uid_peer(fd: RawFd, pid: Option<i32>) -> bool {
    // SAFETY: the stack object and its size are valid for the whole getsockopt.
    unsafe {
        let mut cred: libc::ucred = std::mem::zeroed();
        let mut len = std::mem::size_of_val(&cred) as libc::socklen_t;
        libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) == 0
            && len as usize == std::mem::size_of_val(&cred)
            && cred.uid == libc::getuid()
            && cred.pid > 0
            && pid.is_none_or(|expected| cred.pid == expected)
    }
}
