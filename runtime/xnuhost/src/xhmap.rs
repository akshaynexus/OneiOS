//! oneios_xhmap (runtime/xhmap/README.md, docs/booter.md 2.2 "The VMAs themselves"): every map XNU gives a task was
//! an mmap of one 16 KiB page of the RAM memfd in the task's process, about one VMA each, ~8,000 per task and about
//! 950 MiB of slab for a session's tasks. With the kernel module, a task's whole iOS range is one VMA of
//! /proc/oneios_xhmap and the maps, unmaps and protects are ioctls that write its page table entries (the stub's
//! mem_op). `xhmap=auto` (the S25 Ultra row) loads the module at the start and binds the RAM memfd to it; whatever
//! stops it, the session maps as before and one line says why. The return (oneios_return.sh) unloads the module.
//! With xhmap=auto (not xhmap=tasks) xnuhost's own kernel range is one VMA of the module as well: kernel_map and
//! kernel_unmap (mem.rs) write its page table entries instead of an mmap each (kernel_range, range; 2026-12-11).

use crate::config::Config;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};
use xh_core::logi;
use xnuhost_abi::{xhmap_arg, xhmap_cmd, XH_BIND, XH_MAP, XH_MAX_PAGES, XH_STATS, XH_STAT_NAMES, XH_ZAP};

/// The bound /proc/oneios_xhmap, or -1.
static FD: AtomicI32 = AtomicI32::new(-1);
/// The RAM memfd's size in bytes when it was bound: the module's page array is that long for the session.
static BOUND: AtomicU64 = AtomicU64::new(0);
/// xhmap=auto (not tasks): the kernel's own range may be a VMA of the module too (kernel_range).
static KERNEL: AtomicBool = AtomicBool::new(false);

const PROC: &str = "/proc/oneios_xhmap";

/// Whether the session maps through oneios_xhmap.
pub fn active() -> bool {
    FD.load(Relaxed) >= 0
}

/// Why it stays off with this config, or None: the module holds each page it maps until the session ends, so the
/// memfd's pages must never be given back (ram-giveback=0); non-pac-emu reads tasks with process_vm_readv, which
/// cannot read the module's VMA.
pub fn refused(xhmap: bool, ram_giveback: bool, non_pac_emu: bool) -> Option<&'static str> {
    if !xhmap {
        Some("xhmap=off")
    } else if ram_giveback {
        Some("ram-giveback=1: the module holds each page it maps until the session ends")
    } else if non_pac_emu {
        Some("non-pac-emu reads tasks' memory with process_vm_readv, which the module's VMA does not allow")
    } else {
        None
    }
}

/// The module's file, bound to the RAM memfd `ram_fd`, or -1; one log line either way (none with xhmap=off).
pub fn setup(c: &Config, ram_fd: i32) -> i32 {
    if let Some(why) = refused(c.xhmap, c.ram_giveback, crate::arm64_emu::is_active()) {
        if c.xhmap {
            logi!("xhmap: off ({why}); each map is an mmap, as before");
        }
        return -1;
    }
    if c.ram_heap {
        // ram-heap=1 (the Galaxy A55): the RAM is many dma-bufs, not the one memfd the module binds to.
        logi!("xhmap: off (ram-heap=1: the RAM is dma-buf chunks, not one memfd); each map is an mmap, as before");
        return -1;
    }
    match bind(c, ram_fd) {
        Ok((fd, how)) => {
            FD.store(fd, Relaxed);
            BOUND.store(file_size(ram_fd), Relaxed);
            KERNEL.store(c.xhmap_kernel, Relaxed);
            logi!(
                "xhmap: on: oneios_xhmap {how}, the guest RAM memfd bound to {PROC}: one VMA per task for its maps \
                 (rollback: xhmap=off)"
            );
            fd
        }
        Err(why) => {
            logi!("xhmap: off ({why}); each map is an mmap, as before");
            -1
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn bind(c: &Config, ram_fd: i32) -> Result<(i32, String), String> {
    use std::ffi::CString;
    let errno = || std::io::Error::last_os_error();
    let mut how = "already loaded".to_owned();
    if !std::path::Path::new(PROC).exists() {
        let ko = format!("{}/lib/oneios_xhmap.ko", c.runtime.trim_end_matches('/'));
        let path = CString::new(ko.clone()).map_err(|_| "a NUL in the runtime path".to_owned())?;
        // SAFETY: a path we own, read-only.
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(format!("{ko}: {}", errno()));
        }
        // SAFETY: finit_module(fd, "", 0) on the module file just opened.
        let r = unsafe { libc::syscall(libc::SYS_finit_module, fd, c"".as_ptr(), 0) };
        let e = errno();
        // SAFETY: our descriptor.
        unsafe { libc::close(fd) };
        if r != 0 && e.raw_os_error() != Some(libc::EEXIST) {
            return Err(format!("loading {ko}: {e}"));
        }
        how = format!("loaded from {ko}");
    }
    // SAFETY: a constant path.
    let fd = unsafe { libc::open(c"/proc/oneios_xhmap".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(format!("{PROC}: {}", errno()));
    }
    // SAFETY: the module's bind: the memfd's number in the argument, nothing read or written in our memory.
    if unsafe { libc::ioctl(fd, xhmap_cmd(XH_BIND, 0, 0) as _, ram_fd as libc::c_ulong) } != 0 {
        let e = errno();
        // SAFETY: our descriptor.
        unsafe { libc::close(fd) };
        return Err(format!("binding the RAM memfd: {e}"));
    }
    Ok((fd, how))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn bind(_: &Config, _: i32) -> Result<(i32, String), String> {
    Err("not a Linux host".into())
}

/// The size of a file in bytes, 0 if fstat fails.
fn file_size(fd: i32) -> u64 {
    // SAFETY: fstat into a local struct.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: as above, on a descriptor of ours.
    if unsafe { libc::fstat(fd, &mut st) } == 0 {
        st.st_size as u64
    } else {
        0
    }
}

/// Whether the kernel's own range [kva, kva + size) can be one VMA of the module (mem::kva), and why not:
/// None with xhmap off (its own line said so). The module's VA field is 27 bits of 4 KiB pages (below 2^39), its page
/// array is the memfd's size at the bind (a RAM grown since then has pages it cannot map).
pub fn kernel_range(ram_fd: i32, kva: u64, size: u64) -> Option<Result<i32, String>> {
    let fd = FD.load(Relaxed);
    if fd < 0 {
        return None;
    }
    Some(
        kernel_range_check(
            KERNEL.load(Relaxed),
            xh_core::sys::page_size(),
            kva.saturating_add(size),
            BOUND.load(Relaxed),
            file_size(ram_fd),
        )
        .map(|()| fd),
    )
}

fn kernel_range_check(kernel: bool, page: u64, end: u64, bound: u64, now: u64) -> Result<(), String> {
    if !kernel {
        Err("xhmap=tasks".into())
    } else if page != 4096 {
        Err(format!("host pages of {page} bytes"))
    } else if end > 1 << 39 {
        Err(format!("the range ends at 0x{end:x}, past the module's 2^39"))
    } else if bound != now {
        Err(format!("the RAM memfd grew from {} to {} MiB after the bind", bound >> 20, now >> 20))
    } else {
        Ok(())
    }
}

/// A map (prot != 0) or an unmap (prot 0) of [va, va + size) of a VMA of the module in this process, memfd offset
/// `offset`: the entries cleared, then each 4 KiB page put in (XH_MAP), or only cleared (XH_ZAP). 0 or -errno.
pub fn range(fd: i32, prot: u32, va: u64, size: u64, offset: u64) -> i64 {
    let op = if prot & 7 != 0 { XH_MAP } else { XH_ZAP };
    let mut at = 0;
    while at < size {
        let pages = ((size - at) >> 12).clamp(1, XH_MAX_PAGES);
        // SAFETY: the module's ioctl: every argument is in its two registers, no memory of ours is read or written.
        let r = unsafe { libc::ioctl(fd, xhmap_cmd(op, prot & 7, pages) as _, xhmap_arg(va + at, offset + at)) };
        if r != 0 {
            return -(xh_core::sys::errno() as i64);
        }
        at += pages << 12;
    }
    0
}

/// The module's counters (XH_STAT_NAMES), None when it is off.
pub fn stats() -> Option<[i64; 5]> {
    let fd = FD.load(Relaxed);
    if fd < 0 {
        return None;
    }
    let mut out = [0i64; 5];
    for (i, v) in out.iter_mut().enumerate() {
        // SAFETY: XH_STATS returns one counter; no memory of ours is touched.
        *v = unsafe { libc::ioctl(fd, xhmap_cmd(XH_STATS, 0, 0) as _, i as libc::c_ulong) } as i64;
    }
    Some(out)
}

/// The lasting line, with the tasks' 60 s line: "xhmap: pages held 1403904 (5484 MiB), maps 812345, zaps 90123,
/// VMAs 214, failed 0".
pub fn stats_text(s: &[i64; 5]) -> String {
    let mut line = format!("xhmap: {} {} ({} MiB)", XH_STAT_NAMES[0], s[0], (s[0] * 4096) >> 20);
    for (name, v) in XH_STAT_NAMES.iter().zip(s).skip(1) {
        line.push_str(&format!(", {name} {v}"));
    }
    line
}

/// process_vm_readv or process_vm_writev of a task's memory; with oneios_xhmap, where those cannot go (EFAULT: the
/// module's VMA has no struct page for get_user_pages), /proc/PID/mem, which reads it through the module's access.
///
/// # Safety
/// `buffer` must be valid for `size` bytes (written when `write` is false, read when it is true).
pub unsafe fn task_rw(pid: i32, va: u64, buffer: *mut libc::c_void, size: usize, write: bool) -> isize {
    let local = libc::iovec { iov_base: buffer, iov_len: size };
    let remote = libc::iovec { iov_base: va as usize as *mut libc::c_void, iov_len: size };
    // SAFETY: the caller's buffer of `size` bytes; the remote side is checked by the kernel (EFAULT).
    let n = unsafe {
        if write {
            libc::process_vm_writev(pid, &local, 1, &remote, 1, 0)
        } else {
            libc::process_vm_readv(pid, &local, 1, &remote, 1, 0)
        }
    };
    if n >= 0 || !active() || std::io::Error::last_os_error().raw_os_error() != Some(libc::EFAULT) {
        return n;
    }
    let Ok(path) = std::ffi::CString::new(format!("/proc/{pid}/mem")) else { return -1 };
    // SAFETY: a path of ours.
    let fd = unsafe { libc::open(path.as_ptr(), if write { libc::O_RDWR } else { libc::O_RDONLY } | libc::O_CLOEXEC) };
    if fd < 0 {
        return -1;
    }
    // SAFETY: as above, at the task's address as the file's offset.
    let n = unsafe {
        if write {
            libc::pwrite(fd, buffer, size, va as libc::off_t)
        } else {
            libc::pread(fd, buffer, size, va as libc::off_t)
        }
    };
    // SAFETY: our descriptor.
    unsafe { libc::close(fd) };
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_it_stays_off() {
        assert_eq!(refused(false, false, false), Some("xhmap=off"));
        assert!(refused(true, true, false).unwrap().starts_with("ram-giveback=1"));
        assert!(refused(true, false, true).unwrap().starts_with("non-pac-emu"));
        assert_eq!(refused(true, false, false), None);
    }

    #[test]
    fn the_kernel_range() {
        assert_eq!(kernel_range_check(true, 4096, 0x3c_0000_0000, 6 << 30, 6 << 30), Ok(()));
        assert_eq!(kernel_range_check(false, 4096, 0x3c_0000_0000, 6 << 30, 6 << 30), Err("xhmap=tasks".into()));
        assert!(kernel_range_check(true, 16384, 0x3c_0000_0000, 1, 1).unwrap_err().contains("16384"));
        assert!(kernel_range_check(true, 4096, 0x80_0000_1000, 1, 1).unwrap_err().contains("2^39"));
        assert_eq!(
            kernel_range_check(true, 4096, 0x3c_0000_0000, 6 << 30, 7 << 30),
            Err("the RAM memfd grew from 6144 to 7168 MiB after the bind".into())
        );
    }

    #[test]
    fn the_stats_line() {
        assert_eq!(
            stats_text(&[1_403_904, 812_345, 90_123, 214, 0]),
            "xhmap: pages held 1403904 (5484 MiB), maps 812345, zaps 90123, VMAs 214, failed 0"
        );
    }
}
