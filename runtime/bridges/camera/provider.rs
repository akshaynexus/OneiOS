// SPDX-License-Identifier: MIT
//! The camera provider's memory while no camera is open (2026-12-11; README.md "The provider's memory between
//! cameras"). Samsung's camera provider keeps what each open allocates: at the next session's start it held 1,335-2,011
//! MiB of swap after two or three opens (zm89-zm106, xnuhost's `a camera provider held more than 64 MiB of swap`), and
//! at zm99's lowest MemAvailable it had 790 MiB of anonymous memory in RAM and 691 MiB in swap. The kernel swaps those
//! pages only once the host is already short (the valve, iOS's RAM unlocked in zm104), so they cost the session's
//! lowest MemAvailable. When the camera has been closed for `ONEIOS_CAMERA_PROVIDER_PAGEOUT` seconds the helper asks
//! the kernel to page out the provider's private anonymous memory (`process_madvise(MADV_PAGEOUT)`): zram keeps about a
//! third of it, the rest goes back to the host until the next open faults back what it uses. Nothing runs while a
//! camera is open, so a lens switch or a photograph never waits for it. Off (0 or unset) by default; the S25 Ultra's
//! host row sets it.
use std::time::Duration;

/// How long the helper waits at its start for a camera provider the device declares but has not registered yet (one
/// xnuhost has just restarted: `host-provider-swap-max`). xnuhost waits for the helper's camera list this long and 3 s
/// more after such a restart, so the device tree never goes without the cameras while the provider comes back.
pub const PROVIDER_WAIT: Duration = Duration::from_secs(15);

/// `ONEIOS_CAMERA_PROVIDER_PAGEOUT=S`: seconds after a close (0 or unset: off; at most an hour).
pub fn pageout_idle() -> Option<Duration> {
    let s: u64 = std::env::var("ONEIOS_CAMERA_PROVIDER_PAGEOUT").ok()?.trim().parse().ok()?;
    (1..=3600).contains(&s).then(|| Duration::from_secs(s))
}

/// A camera provider's command line (xnuhost's `hostmem::is_camera_provider`, the same rule).
pub fn is_camera_provider(cmdline: &str) -> bool {
    let program = cmdline.split('\0').next().unwrap_or("");
    let base = program.rsplit('/').next().unwrap_or(program);
    base.contains("camera.provider")
}

/// The private anonymous ranges of a `/proc/PID/maps` text that MADV_PAGEOUT may take: no file behind them (inode 0)
/// and private, the heap and named anonymous memory (`[anon:...]`, scudo's among them) included; never the stack, the
/// vDSO's pages, or a device's or a dma-buf's mapping (those have an inode).
pub fn anon_ranges(maps: &str) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for line in maps.lines() {
        let mut f = line.split_whitespace();
        let (Some(range), Some(perms), Some(_), Some(_), Some(inode)) =
            (f.next(), f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let path = f.next().unwrap_or("");
        if inode != "0" || !perms.ends_with('p') {
            continue;
        }
        if !(path.is_empty() || path == "[heap]" || path.starts_with("[anon:")) {
            continue;
        }
        let Some((a, b)) = range.split_once('-') else { continue };
        let (Ok(a), Ok(b)) = (u64::from_str_radix(a, 16), u64::from_str_radix(b, 16)) else { continue };
        if b > a {
            out.push((a, b - a));
        }
    }
    out
}

/// RssAnon and VmSwap of a `/proc/PID/status` text, bytes.
pub fn anon_and_swap(status: &str) -> Option<(u64, u64)> {
    let kb = |key: &str| {
        status.lines().find_map(|l| l.strip_prefix(key)?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok())
    };
    Some((kb("RssAnon:")? << 10, kb("VmSwap:")? << 10))
}

/// The camera providers running now.
pub fn providers() -> Vec<i32> {
    let Ok(dir) = std::fs::read_dir("/proc") else { return Vec::new() };
    dir.flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<i32>().ok())
        .filter(|&pid| {
            std::fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|c| is_camera_provider(&String::from_utf8_lossy(&c)))
        })
        .collect()
}

/// The providers' memory in one line part: `pid P anon A MiB swap S MiB, ...` (empty: none found).
pub fn memory_text() -> String {
    providers()
        .iter()
        .filter_map(|&pid| {
            let (anon, swap) = anon_and_swap(&std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?)?;
            Some(format!("pid {pid} anon {} MiB swap {} MiB", anon >> 20, swap >> 20))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

const SYS_PIDFD_OPEN: libc::c_long = 434; // asm-generic and x86_64 alike
const SYS_PROCESS_MADVISE: libc::c_long = 440;
const MADV_PAGEOUT: libc::c_long = 21;
/// iovecs per process_madvise call (UIO_MAXIOV is 1024)
const IOV_CHUNK: usize = 512;

/// Pages out `ranges` of process `pid` (process_madvise(MADV_PAGEOUT)); the bytes the kernel took the advice for, or
/// the errno of the first call that failed with nothing done.
pub fn page_out(pid: i32, ranges: &[(u64, u64)]) -> Result<u64, i32> {
    // SAFETY: pidfd_open(2) on a pid; the descriptor is closed below.
    let fd = unsafe { libc::syscall(SYS_PIDFD_OPEN, pid, 0) } as i32;
    if fd < 0 {
        return Err(xh_core::sys::errno());
    }
    let mut done = 0u64;
    let mut err = 0;
    for chunk in ranges.chunks(IOV_CHUNK) {
        let iov: Vec<libc::iovec> =
            chunk.iter().map(|&(a, n)| libc::iovec { iov_base: a as *mut libc::c_void, iov_len: n as usize }).collect();
        // SAFETY: process_madvise(2) reads the iovec array (live for the call); the ranges are the target's, never
        // dereferenced here.
        let r = unsafe { libc::syscall(SYS_PROCESS_MADVISE, fd, iov.as_ptr(), iov.len(), MADV_PAGEOUT, 0) };
        if r < 0 {
            // a range unmapped since the read (EINVAL/ENOMEM) stops this chunk only
            err = xh_core::sys::errno();
            continue;
        }
        done += r as u64;
    }
    // SAFETY: the descriptor opened above.
    unsafe { libc::close(fd) };
    if done == 0 && err != 0 {
        Err(err)
    } else {
        Ok(done)
    }
}

/// The page-out of every provider, `idle` after the close, as one line (the helper logs it).
pub fn page_out_line(idle: Duration) -> String {
    let started = std::time::Instant::now();
    let mut parts = Vec::new();
    for pid in providers() {
        let status = |pid: i32| anon_and_swap(&std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?);
        let before = status(pid);
        let ranges = std::fs::read_to_string(format!("/proc/{pid}/maps")).map(|m| anon_ranges(&m)).unwrap_or_default();
        let r = page_out(pid, &ranges);
        let after = status(pid);
        parts.push(match (r, before, after) {
            (Ok(n), Some((a0, s0)), Some((a1, s1))) => format!(
                "pid {pid}: {} ranges, {} MiB advised; anon {} -> {} MiB, swap {} -> {} MiB",
                ranges.len(),
                n >> 20,
                a0 >> 20,
                a1 >> 20,
                s0 >> 20,
                s1 >> 20
            ),
            (Ok(n), _, _) => format!("pid {pid}: {} ranges, {} MiB advised", ranges.len(), n >> 20),
            (Err(e), _, _) => format!("pid {pid}: refused: {}", crate::util::strerror(e)),
        });
    }
    if parts.is_empty() {
        parts.push("no camera provider found".to_string());
    }
    format!(
        "provider: no camera open for {} s: its memory paged out ({}) in {} ms (ONEIOS_CAMERA_PROVIDER_PAGEOUT={}; 0: off)",
        idle.as_secs(),
        parts.join("; "),
        started.elapsed().as_millis(),
        idle.as_secs()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_providers_anonymous_ranges() {
        let maps = "\
5c00000000-5c00021000 r--p 00000000 fe:0f 1234   /vendor/bin/hw/vendor.samsung.hardware.camera.provider-service_64
5c00100000-5c00200000 rw-p 00000000 00:00 0      [heap]
7000000000-7000400000 rw-p 00000000 00:00 0      [anon:scudo:primary]
7000400000-7000500000 rw-p 00000000 00:00 0
7000500000-7000600000 rw-s 00000000 00:01 77     /dmabuf:qcom,system
7000600000-7000700000 rw-s 00000000 00:00 0      /dev/kgsl-3d0
7000700000-7000701000 rw-s 00000000 00:05 9      /memfd:jit (deleted)
7ff0000000-7ff0100000 rw-p 00000000 00:00 0      [stack]
7ff0200000-7ff0201000 r-xp 00000000 00:00 0      [vdso]
garbage
";
        assert_eq!(anon_ranges(maps), [(0x5c00100000, 0x100000), (0x7000000000, 0x400000), (0x7000400000, 0x100000)]);
        assert!(anon_ranges("").is_empty());
    }

    #[test]
    fn status_and_names() {
        let s = "Name:\tprovider-servic\nVmRSS:\t  900000 kB\nRssAnon:\t  808960 kB\nVmSwap:\t  707584 kB\n";
        assert_eq!(anon_and_swap(s), Some((790 << 20, 691 << 20)));
        assert_eq!(anon_and_swap("RssAnon:\t1 kB\n"), None);
        assert!(is_camera_provider("/vendor/bin/hw/vendor.samsung.hardware.camera.provider-service_64\0"));
        assert!(!is_camera_provider("cameraserver\0"));
    }
}
