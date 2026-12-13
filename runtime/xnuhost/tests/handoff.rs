//! rt-trap3 (2026-12-13): the trap hand-off between two processes, as xnuhost's vCPU thread and an iOS thread's stub
//! do it (task.rs `thread_run`, stub `await_word`/`post`): a word in a shared page, a "sleeping" flag, and a wake only
//! when the other side said it sleeps. The wake is a futex (what runs) or a byte on a pipe (Linux's pipe write wakes
//! its reader with WF_SYNC, a hint that the waker is about to sleep), so the two can be compared on a host.
//!
//! `cargo test -p xnuhost --test handoff` runs a short quiet ping-pong of each (the protocol works, no lost wake).
//! `cargo test -p xnuhost --test handoff -- --ignored --nocapture` prints both legs' p50/p90/p99/mean under CPU hogs
//! (other processes spinning on the cores, as One UI and other vCPUs' iOS threads do on the phone), with the two sides
//! on one core (thread-mask=pin) and on two (the vCPU pinned, its iOS thread elsewhere: thread-mask=cluster).
//! It runs on any Linux host; it is a stand-in, the phone's scheduler (6.6 GKI with WALT) is not the host's.
#![cfg(target_os = "linux")]

use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering::*};

#[repr(C)]
struct Page {
    to_task: AtomicU32,
    to_host: AtomicU32,
    host_sleeping: AtomicU32,
    task_sleeping: AtomicU32,
    t_enter: AtomicU64,
    t_woken: AtomicU64,
}

#[derive(Clone, Copy, PartialEq)]
enum Wake {
    Futex,
    Pipe,
}

fn now() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// Waits for `w` to be non-zero: says it sleeps, looks once more, then sleeps (futex or a read of the pipe).
fn wait(how: Wake, w: &AtomicU32, sleeping: &AtomicU32, rfd: i32) {
    if w.load(Acquire) != 0 {
        return;
    }
    sleeping.store(1, Relaxed);
    fence(SeqCst);
    while w.load(Acquire) == 0 {
        match how {
            // SAFETY: a futex wait on a word of the shared page.
            Wake::Futex => unsafe {
                libc::syscall(libc::SYS_futex, w.as_ptr(), libc::FUTEX_WAIT, 0u32, 0usize, 0usize, 0u32);
            },
            Wake::Pipe => {
                let mut b = [0u8; 16];
                // SAFETY: reads into ours; a stale byte (a wake the other side sent after this side saw the word) is
                // taken here too and costs one more look.
                unsafe { libc::read(rfd, b.as_mut_ptr().cast(), b.len()) };
            }
        }
    }
    sleeping.store(0, Relaxed);
}

/// Stores the word, then wakes the other side only if it said it sleeps.
fn post(how: Wake, w: &AtomicU32, sleeping: &AtomicU32, wfd: i32) {
    w.store(1, Release);
    fence(SeqCst);
    if sleeping.load(Relaxed) != 0 {
        match how {
            // SAFETY: a futex wake on a word of the shared page.
            Wake::Futex => unsafe {
                libc::syscall(libc::SYS_futex, w.as_ptr(), libc::FUTEX_WAKE, 1u32, 0usize, 0usize, 0u32);
            },
            // SAFETY: one byte from ours.
            Wake::Pipe => unsafe {
                libc::write(wfd, b"x".as_ptr().cast(), 1);
            },
        }
    }
}

fn pin(cpu: Option<usize>) {
    if let Some(cpu) = cpu {
        // SAFETY: a zeroed set with one CPU in it, for this thread.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_SET(cpu, &mut set);
            libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
        }
    }
}

/// Spins for `ns` (the guest code between two traps, the kernel's work on a trap).
fn work(ns: u64) {
    let began = now();
    while now() - began < ns {
        std::hint::spin_loop();
    }
}

struct Legs {
    up: Vec<u64>,
    down: Vec<u64>,
}

/// `rounds` round trips between this process (the vCPU) and a forked one (the stub), with `hogs` spinning processes
/// pinned alternately to `host_cpu` and `task_cpu` (none pinned when the sides are not).
fn ping_pong(how: Wake, rounds: usize, hogs: usize, host_cpu: Option<usize>, task_cpu: Option<usize>) -> Legs {
    // SAFETY: a fresh shared anonymous page, zeroed by the kernel; pipes with close-on-exec.
    let (page, up, down) = unsafe {
        let p = libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        assert_ne!(p, libc::MAP_FAILED);
        let (mut up, mut down) = ([0i32; 2], [0i32; 2]);
        assert_eq!(libc::pipe2(up.as_mut_ptr(), libc::O_CLOEXEC), 0);
        assert_eq!(libc::pipe2(down.as_mut_ptr(), libc::O_CLOEXEC), 0);
        (&*(p as *const Page), up, down)
    };
    let mut kids = Vec::new();
    for i in 0..hogs {
        // SAFETY: the child only spins and is killed.
        let k = unsafe { libc::fork() };
        if k == 0 {
            pin(if i % 2 == 0 { host_cpu } else { task_cpu });
            loop {
                std::hint::black_box(now());
            }
        }
        kids.push(k);
    }
    // SAFETY: the child uses only the shared page, the pipes, the clock and system calls, then _exit.
    let child = unsafe { libc::fork() };
    if child == 0 {
        pin(task_cpu);
        for _ in 0..rounds {
            wait(how, &page.to_task, &page.task_sleeping, down[0]);
            page.t_woken.store(now(), Relaxed);
            page.to_task.store(0, Relaxed);
            work(3_000);
            page.t_enter.store(now(), Relaxed);
            post(how, &page.to_host, &page.host_sleeping, up[1]);
        }
        // SAFETY: leaves the forked child without running the test harness's exit.
        unsafe { libc::_exit(0) };
    }
    pin(host_cpu);
    let mut legs = Legs { up: Vec::with_capacity(rounds), down: Vec::with_capacity(rounds) };
    for _ in 0..rounds {
        page.to_host.store(0, Relaxed);
        let released = now();
        post(how, &page.to_task, &page.task_sleeping, down[1]);
        wait(how, &page.to_host, &page.host_sleeping, up[0]);
        let seen = now();
        legs.down.push(page.t_woken.load(Relaxed).saturating_sub(released));
        legs.up.push(seen.saturating_sub(page.t_enter.load(Relaxed)));
        work(2_000);
    }
    // SAFETY: our own children; the page and the pipes are ours.
    unsafe {
        for k in kids {
            libc::kill(k, libc::SIGKILL);
            libc::waitpid(k, std::ptr::null_mut(), 0);
        }
        let mut status = 0;
        libc::waitpid(child, &mut status, 0);
        assert_eq!(status, 0);
        libc::munmap(page as *const Page as *mut libc::c_void, 4096);
        for fd in up.into_iter().chain(down) {
            libc::close(fd);
        }
    }
    legs
}

/// (p50, p90, p99, mean) in us.
fn quantiles(v: &mut [u64]) -> (f64, f64, f64, f64) {
    v.sort_unstable();
    let at = |q: f64| v[((v.len() as f64 * q) as usize).min(v.len() - 1)] as f64 / 1e3;
    (at(0.5), at(0.9), at(0.99), v.iter().sum::<u64>() as f64 / v.len() as f64 / 1e3)
}

fn line(how: Wake, hogs: usize, host: Option<usize>, task: Option<usize>) -> String {
    let mut legs = ping_pong(how, 10_000, hogs, host, task);
    let (u, d) = (quantiles(&mut legs.up), quantiles(&mut legs.down));
    format!(
        "{:5} hogs {hogs:2} cpus {host:?}/{task:?}: up p50 {:.1} p90 {:.1} p99 {:.1} mean {:.1} us | down p50 {:.1} p90 \
         {:.1} p99 {:.1} mean {:.1} us",
        if how == Wake::Futex { "futex" } else { "pipe" },
        u.0,
        u.1,
        u.2,
        u.3,
        d.0,
        d.1,
        d.2,
        d.3
    )
}

#[test]
fn handoff_works_both_ways() {
    for how in [Wake::Futex, Wake::Pipe] {
        let mut legs = ping_pong(how, 2_000, 0, None, None);
        let (u, d) = (quantiles(&mut legs.up), quantiles(&mut legs.down));
        // a lost wake would hang (the test's timeout); a quiet host hands off in microseconds, not milliseconds
        assert!(u.0 < 5_000.0 && d.0 < 5_000.0, "p50 up {} down {} us", u.0, d.0);
    }
}

#[test]
#[ignore = "a measurement: spins CPU hogs for about 10 s; run with --ignored --nocapture"]
fn handoff_under_load() {
    // SAFETY: a plain query.
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) }.max(1) as usize;
    let (a, b) = (Some(n.min(3) - 1), Some(n.min(4) - 1));
    for how in [Wake::Futex, Wake::Pipe] {
        println!("{}", line(how, 0, None, None));
        println!("{}", line(how, n, None, None));
        println!("{}", line(how, 4, a, a));
        println!("{}", line(how, 4, a, b));
    }
}
