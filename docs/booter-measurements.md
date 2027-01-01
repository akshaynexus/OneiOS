# Hosted XNU benchmarks and early boot evidence

[Boot guide](booter.md) · [Engine selection](architecture.md#engine-selection) · [Runtime settings](switches.md)

These results describe specific builds and test environments. The original C executable
was replaced by the [Rust host](../runtime/RUST.md). The early test limitations and
unfinished milestones below record the state at the time. For current support, see
[device results](../README.md#devices). Only run QEMU boots if explicitly requested.

[Trap costs](#26a-the-cost-of-the-trap-path-perf-2026-11-12) · [CPU placement](#26b-cpu-placement-the-topology-ios-sees-and-the-parallel-test-2026-11-15) · [Overhead](#26c-before-and-after-fix-host-overhead-2026-11-15-and-the-phone-test) · [Mach RPC](#26d-a-mach-rpc-round-trip-and-the-interrupt-path-fix-mach-rpc-2026-11-15) · [Clocks](#26e-clocks-and-clamps-who-asks-the-host-for-its-top-clock-cpu-clocks-2026-11-23) · [Tests](#6-tests-and-what-they-prove) · [Limitations](#7-known-weaknesses) · [Early milestones](#8-what-is-missing-before-launchd-backboardd-and-springboard)

## Performance measurements

### 2.6a The cost of the trap path (perf, 2026-11-12)

One trip of an iOS thread through the kernel is: the trap in the task process (seccomp's SIGSYS, or SIGSEGV for a
fault), the stub's handler copies the registers to the trap page and hands them to the vCPU thread (**up**), the kernel
works (**kernel**), then `thread_run` hands the registers back and the handler returns into user code (**down**). A
fault adds the map (`task_map`); an interrupt of a running thread adds the kick (a signal to it). Each hand-off is a
store of a word in the shared trap page and, when the other side sleeps, a futex wake.

**What changed.**

- **`cpu-pin` (default 1).** With the CPU plan (the bridges on: the phone), each vCPU thread is on one host CPU of its
  plan's mask (the rank-th of its kind: on the S24 Ultra vCPU *i* on CPU *i*), and the iOS thread it runs and the task's
  service thread, when that vCPU gives it an order, go on the same CPU. A hand-off is then a switch on one core. Across
  cores it is a wake-up of another CPU (an IPI, the way out of idle) each way. The thermal step's masks still apply: a
  narrowed mask gives the vCPUs of a kind its CPUs in turn. `cpu-pin=0` is the old placement (any core of the kind).
  `cpu-pin=2` also pins with no plan, vCPU *i* on CPU *i* (for `check-arm64.sh bench`).
  Three CPU placement overrides (enabled via host-table environment defaults, or explicitly via `xnuhost.conf` / env):
  `ONEIOS_CPU_FAST_FIRST=1` (or `cpu-fast-first=1` in `xnuhost.conf`) orders P vCPUs fastest host core first
  (`CpuPlan::make_ordered`, putting the lowest/busiest P vCPUs on the prime cores), `ONEIOS_CPU_PIN_CORE_CTL=1`
  (or `cpu-pin-core-ctl=1` in `xnuhost.conf`) keeps 1:1 core pins even when Qualcomm `core_ctl` isolation is present,
  and `ONEIOS_CPU_ALL_P=1` disables lending slow P cores as E vCPUs on all-P Oryon SoCs (`CpuPlan::make_with`, no-op
  where real E cores exist). Since 2026-12-06, `ONEIOS_CPU_FAST_FIRST=1` + `ONEIOS_CPU_PIN_CORE_CTL=1` are enabled by
  default on `galaxy-s24-ultra` (A/B-proved in Boot11 on SM-S928B: first frame `79 s` → `44 s` (−44%), host IRQ CPU
  `47–64%` → `12–25%`, active scroll `45–49 fps` with `p50 10.5 ms`, touch read avg `48–86 µs`, Wi-Fi ring-full drops
  `4` → `0`) and all matching asymmetric-prime Qualcomm flagship rows (`galaxy-s23`, `galaxy-s25`, `galaxy-s25-plus`,
  `galaxy-s25-ultra`, `galaxy-s26`, `galaxy-s26-ultra`), while `galaxy-s26-exynos` enables `ONEIOS_CPU_FAST_FIRST=1`
  (no Qualcomm `core_ctl` on Exynos), and `galaxy-s25-ultra` also keeps `ONEIOS_CPU_ALL_P=1`. Explicit opt-out via
  `cpu-fast-first=0` / `cpu-pin-core-ctl=0` or `ONEIOS_CPU_FAST_FIRST=0` / `ONEIOS_CPU_PIN_CORE_CTL=0` overrides the
  device default cleanly.
  When the host refuses a vCPU's placement mask (Qualcomm `core_ctl` has isolated that core: `EINVAL`), the vCPU
  is placed on its cluster's whole mask instead: `cpu: vCPU N on host CPUs 0x..: ... -> placed on the cluster mask
  0x.. instead`, and if that is refused too, on the CPUs of every vCPU of the plan (`... placed on the plan's CPUs
  0x.. instead`). Each vCPU thread logs it; for the iOS threads (`tid != 0`) only the first one does (not confirmed
  on the phone).
- **Wakes only for a sleeper.** Each side says when it sleeps (`host_sleeping`, `task_sleeping` in the trap page) and
  the other side issues `FUTEX_WAKE` only then (`runtime/abi/src/stub.rs` has the rule and its barriers).
- **`map-defer` (default 1).** `task_map` puts the map in the task's queue (up to 256) and returns. The queue goes with
  the next release of one of the task's threads: that thread carries out the maps in the stub's handler before it runs
  (`XS_OPS_OFF` in its slot) while xnuhost holds the task's order lock, or it goes at the head of the task's next order
  (unmap, protect, clone), whichever is first. So a map is in place before any thread of the task runs again and before
  any later unmap or protect of the task, which is what the kernel's TLB rule needs (`hosted_pmap.h`). `task_read` and
  `task_write` send the queue first. The queue has its own lock: a `task_map` never waits for a release whose thread
  is carrying out earlier maps (on the phone that made the kernel's fills wait about 100 us each, with the task's TLB
  lock held). A failed deferred map is logged (`tasks: pid N: a deferred map ... failed`); the
  toucher faults again and the kernel fills again. `map-defer=0` orders each map (and each unmap) as before.
  Since 2026-11-29 (ported from `YMGPwcca/OneiOS` `5b764230`; host-tested in `xnuhost-abi` and `xnuhost::task::tests`,
  not yet booted on a phone): `XsOp::queue_join` deduplicates contained map subsets in both directions (`op ⊆ self` and
  `self ⊆ op`), `thread_run` re-reads `to_host` right after retiring an `XS_HOST_OPS_ACK` batch (`refresh_after_ack`) so
  a trap published during retirement avoids a spurious `tgkill` or `FUTEX_WAIT` `EAGAIN`, `thread_run` defers loading
  `tp->tid` (`Acquire`) until `th.uclamp != want`, `task::unmap` skips redundant `SeqCst` `npending` stores when joined
  to an existing entry, and `Placed.epoch` / `Thread.epoch` are widened from `u8` to `u32` so 256 thermal steps never
  alias an earlier placement (`needs_place`).
- **Deferred unmaps (with `map-defer`, 2026-11-12).** `task_unmap` is the kernel's TLB flush: when it returns, no thread
  of the task may use the old mapping. A task none of whose threads is released (`task.running`: released by
  `thread_run` and not yet back, counted under the queue's lock in the same hold that takes the queue) cannot use it
  either, so its unmap goes into the same queue, after the maps queued before it, and returns (`XS_OP_UNMAP`: the stub
  carries out `munmap` in the queue's order). A task with a running thread, or a full queue, gets an order at once (the
  order takes the queue first). The count takes no lock on a release (that cost every trip two lock pairs): a release
  adds 1 and then reads the queue, an unmap adds itself to the queue and then reads the count (and takes itself back to
  be ordered if a thread is counted), all sequentially consistent, so one of the two always sees the other. Whoever takes queued unmaps (a release that carries the queue, or an order) holds the
  task's order lock until they are done and marks them out (`task.unmaps_out`); until then no other thread of the task
  is released (it waits for that lock) and `task_read`/`task_write` wait too (a read through a flushed mapping would see
  a page that may be someone else's by now; it must fail, so the kernel fills it). A batch of maps only marks nothing:
  the other releases still go at once. The test kernel checks it on two vCPUs: thread B released on vCPU 1 while thread A
  (or an order) on vCPU 0 carries 128 maps and the unmap, 200 rounds; both threads' loads fault every time. Without the
  `unmaps_out` wait (the first draft, `a97687f`) 40-60 of 200 rounds saw the old page.
- **Spins (`spin-host`, `spin-task`, microseconds, default unset -> bounded adaptive multi-core spin; explicit `0` disables).**
  On a 1-core pinned vCPU (`cpu-pin=1` without `core_ctl`), the vCPU and iOS thread share one core so spinning wastes the
  spin every time and stays `0 us`. When a vCPU runs on a multi-core cluster mask (`mask.count_ones() > 1`, e.g. S24
  Ultra's 6 P-cores under Qualcomm `core_ctl`) and `spin-host`/`spin-task` are unset, each side spins up to `16 us`
  (`ADAPTIVE_SPIN_US`) only while the previous turn was a hot fault/syscall burst (`<= 100 us`, `ADAPTIVE_SPIN_HOT_US`),
  staying `0 us` on idle or long compute turns (2026-12-03, host-tested only). In the same change, `task.rs` + `cpu.rs`
  coalesce redundant `sched_setaffinity` calls when moving between vCPUs sharing the same affinity mask, quantize
  `uclamp.min` to 64-unit buckets, skip initial `sched_setattr` for fresh default (`0..1024`) threads, and apply 2 ms
  downward hysteresis on active vCPU `own_uclamp` (`idle()` still clears to `0` immediately).
- **The kick (direct since 2026-11-23, fix-fps-scheduler-migration).** A vCPU that waits in `thread_run` for the iOS
  thread it released sleeps in the hand-off's futex on that thread's core (`cpu-pin`). When another thread raised its
  interrupt line (an IPI, a device), `cpu::line` (the C's `xh_cpu_line`) signalled the vCPU's thread (`SIG_KICK`): that thread had to be woken
  and scheduled on the busy core, ahead of the iOS thread it shares the core with, only to send the iOS thread the kick
  (`tgkill`, `KICK_SIGNAL`); the iOS thread's handler then handed the trap back. On the phone (2026-11-23 03:28, every
  vCPU busy after hosted 0089) that was 24,419 kicks in 30 s, mean 136 us, p99 3.7 ms (the `kick` line). Now the raiser
  kicks the iOS thread itself (`src/task.rs` `kick`, the C's `task.c` `xh_tasks_kick`): `thread_run` publishes the
  released thread (pid, tid: `Vcpu::run_pid`, `run_tid`) and a word `Vcpu::run_word` = release number << 1 before the release, and whoever sets the word's bit 0 first (a raiser, by
  compare-and-swap, or the vCPU's own loop for its timer) sends the one kick of that release; the vCPU's thread is not
  woken until the thread's trap comes back. The release numbers are never reused, so a raiser whose word changed under
  it (the thread came back, another was released) sends nothing and signals the vCPU as before. A kick that lands
  after its thread came back waits in the stub's handler (it blocks every signal) and is a spurious interrupt trap at
  that thread's next release, which the kernel takes as an interrupt with nothing pending. A refused `tgkill` puts the
  bit back and falls back to the vCPU's signal. The `perf:   queue:` line says how many raises kicked directly (`N
  signalled or woken (M of them by a kick of the iOS thread they wait for, sent by the raiser)`), and the `kick` line
  now runs from the raiser's kick.
  Tested (build laptop, 2026-11-23): `runtime/host-tests.sh` (xnuhost tests 14296 checks, 0 failed; check-arm64's test
  kernel `all passed`, its `test_xcall` 20 of 20 SGIs taken by a vCPU whose thread spins in user code). An A/B of
  `test_xcall` under qemu-aarch64, old kick (main `44d9c49`) against the direct one, alternated, 3 runs each on a
  laptop with a load of 14-22 from other jobs: mean 115/104, 591/539, 1617/275 us, slowest 444/337, 2262/3251,
  4954/1489 us. qemu's times and that load make it a check that nothing got slower, not a measurement of the phone;
  the phone's is the `kick` line (mean 136 us, p99 3.7 ms before).
  The Rust port (branch rust-runtime, 2026-11-23: `task::kick`, `cpu::line_with`, the `KicksDirect` and `KicksAgain`
  counts of `src/perf.rs`, the same line texts): `runtime/xnuhost/check-arm64.sh smoke check` with the static Rust
  xnuhost under qemu-aarch64 on the build laptop, all three boots passed; `test_xcall` (`testkernel/src/tasks.rs`)
  `taken 0x14 of 20, slowest (us) 0x156, mean (us) 0x6f` (342 us, 111 us), and the boot's `perf:   queue:` line
  `23 signalled or woken (20 of them by a kick of the iOS thread they wait for, sent by the raiser)`. Not run on the
  phone.

**Measured** with the C tree's `make bench-arm64` (today `runtime/xnuhost/check-arm64.sh bench`; the test kernel's loops on vCPU 0, one iOS thread; native arm64 Linux 6.18 in the
Mac's container, an M4 with 8 CPUs; the counter is 24 MHz, so a tick is 42 ns). Means, p50 in brackets, 40,000 null
calls, 10,000 faults, 4,000 interrupts; two runs each, the same within 5%:

| Trip | Before (`cpu-pin=0 map-defer=0`) | After (`cpu-pin=2 map-defer=1`) |
|---|---|---|
| null system call, kernel to kernel | 17.0 us (15.7-16.9) | 1.9-2.0 us (1.9) |
| of it: svc to the kernel / the release to user code | 8.5 / 8.5 us | 1.0 / 1.0 us |
| page fault filled by `task_map`, as user code sees it | 36.0-36.6 us (36.1) | 4.3-4.5 us (3.8-3.9) |
| `task_map` host call | 17.0 us | 0.01 us (the map rides on the release: 1.9 us there) |
| `task_unmap` (an order to the service thread) | 17.8-18.1 us | 3.0-3.1 us |
| timer interrupt of a running thread, deadline to the kernel | 31.4-39.9 us (31.2) | 5.8-7.0 us (2.6) |

On one shared core (`taskset -c 0`, old code) the null call was 3.2 us at p50 without a spin and 42 us with a 20 us
spin on each side; with each thread on its own core a 20 us spin gave 1.8 us. So the cost was the wake of another core,
and on the phone, where two vCPUs and their iOS threads share the two E cores, a spin would cost what it saves. Not
measured on the phone; the hand-off across cores there may be cheaper or dearer than in this VM.

**Deferred unmaps, measured on the x86_64 PC** (2026-11-12, the C xnuhost, `make bench-arm64` of its Makefile, today `check-arm64.sh bench`, `BENCH_SET="--set
cpu-pin=2"`, the Android binary under qemu-aarch64 11.1.3 on 4 host CPUs; qemu's counter is 1 GHz and its times are
qemu's, about ten times the container's: compare these with each other only). Three runs each, before (`main`
`43df9dd`) and after, alternated; mean (p50); 20,000 null calls, 5,000 faults, 2,000 interrupts:

| Trip | Before | After |
|---|---|---|
| null system call, kernel to kernel | 18.8-19.2 us (18.0-19.0) | 19.2-19.6 us (19.0) |
| page fault filled by `task_map`, as user code sees it | 35.1-35.3 us (34.0) | 34.1-34.7 us (32.0-36.0) |
| `task_map` host call | 0.94-1.10 us (0.98) | 0.94-1.11 us (0.98) |
| `task_unmap` host call | 17.0-17.9 us (14.0): an order | 1.0-1.2 us (0.98): queued; 5,505 queued, 1 ordered |
| timer interrupt of a running thread | 66.4-71.3 us (26.0-27.0) | 68.4-70.1 us (26.0-27.0) |

So a fault, its fill and the later unmap of the page cost about 53 us of the vCPU's time before and 36 us after: the
unmap's round trip to the service thread is gone and the `munmap` rides on the next release with the maps (the fault
row, which includes that release, did not grow). The other rows did not move beyond the runs' spread. A first version
that counted `task.running` under the queue's lock (two more lock pairs per release) cost every null call about 1 us
here (p50 21.0 us); the lock-free count does not. On the phone (15:35 boot) the pageout's unmaps were 1.47 million
round trips per 30 s (about 1.5 vCPUs); how many of them this queues depends on how many of those tasks were running
then: not measured yet (the `perf:` line's `task_unmap N queued, M ordered`).

**The stub's register copy, and the Rust xnuhost against the C** (2026-11-23, branch `rust-runtime`, the x86_64 laptop
(i9-12900H), qemu-aarch64, the C tree's test image, `check-arm64.sh ab`: the two binaries in turn
on the same six P cores, means over the rounds). The Rust port was reported 7% slower on the null call (10.96 against
11.75 us); pinned and alternated it was not (6 rounds each, load 1-2.6): null call C 9.86, Rust 9.77 us; svc to the
kernel 4.84 / 4.80; release to user code 4.95 / 4.90; page fault 14.5 / 14.8; every other line within the 3% that
rounds of one binary move. Unpinned single runs move 10-30% with the cores qemu lands on (P or E) and the load, which
is where the 7% came from. What both spent most of a half on was the stub: its handler copied x0-x30, V0-V31, fpsr,
fpcr and the esr between the signal frame and the trap page **one volatile byte at a time** (the C `stub.c`'s `copy`, kept
by the port so that no memcpy call appears in the blob), about 1.5 KiB per trap and some 9000 instructions. The
Rust stub now copies by 8-byte words when both ends are aligned (all of these are): pinned, 6 rounds (load 6-12),
null call C 9.95 us, Rust before 10.63, Rust after **6.48 us**; svc to the kernel 4.88 / 5.22 / **3.14**; release to
user code 5.00 / 5.34 / **3.28**; xnuhost's `up` step 3.27 / 3.39 / **1.93** us; page fault 14.7 / 15.6 / **11.1**; timer
interrupt 12.9 / 15.8 / **11.0**; rpc mode 2 (one vCPU) 19.5 / 18.3 / **12.2**. On the phone the same loop was about
1500 bytes a trap at roughly a byte a cycle each way. The C stub kept the byte copy until it was deleted with the rest
of the C runtime (2026-11-23). Since 2026-11-29 (`xnuhost_abi::copy_state`, ported from `YMGPwcca/OneiOS` `7a239ff7`
and `e6457490`; host-tested across boundary sizes and `PROT_NONE` guard pages, not yet booted on a phone), aligned
register blocks (`x0..x30`, `v0..v31`) copy in 32-byte chunks with four scalar ARM64 registers (`ldp`/`stp`, no SIMD
registers and no `memcpy` symbol) plus 8-, 4-, and 1-byte tails.

**On the phone, Rust against C** (2026-11-23, S24 Ultra; the same kernel.kc `988c2a7b...` and image set; C: runtime
0.1.16, xnuhost `e2c013ab...`, session of 03:28; Rust: xnuhost `58a378e2...` from `rust-runtime` `00c174d`, staged with
`phone stage runtime-asis` over 0.1.16, session of 13:03). One boot each, so the numbers move with the boot's own
order of work. First frame with content after xnuhost's start: C 51.9 s, Rust 50.1 s. The `perf:` windows 2-5 (the
busy part of the boot; mean / p50 in us, the p50 is the histogram's bucket):

| Window | task traps/s C / Rust | `up` C / Rust | `down` C / Rust | kernel: syscall C / Rust | kernel: fault C / Rust |
| --- | --- | --- | --- | --- | --- |
| 2 | 56,644 / 59,802 | 7.39/6.14 / 7.37/5.12 | 8.53/7.17 / 8.43/6.14 | 66.4/12.3 / 60.9/12.3 | 46.5/3.6 / 32.4/3.6 |
| 3 | 87,085 / 81,814 | 7.43/6.14 / 7.70/6.14 | 8.50/7.17 / 8.95/7.17 | 51.3/14.3 / 52.5/14.3 | 23.0/4.1 / 23.6/5.1 |
| 4 | 69,787 / 71,963 | 8.59/7.17 / 8.87/6.14 | 9.99/8.19 / 10.28/8.19 | 51.0/14.3 / 53.6/14.3 | 29.4/5.1 / 27.4/5.1 |
| 5 | 48,847 / 65,049 | 9.31/7.17 / 8.42/7.17 | 10.29/8.19 / 10.06/8.19 | 58.5/16.4 / 51.5/16.4 | 24.7/6.1 / 21.1/5.1 |

So on the phone the Rust xnuhost is level with the C: the hand-off steps are within 5% either way, the kernel's own
work the same. The word copy's gain under qemu (`up` 3.39 to 1.93 us) does not show here: a phone hand-off is about
7-9 us, most of it the futex sleep and wake-up of the other side (the `futex sleeps` counts of the same lines), not the
copy.

**On the phone** (combined boot of 2026-11-12 12:30, kernel.kc 1e297354, runtime 0.1.10-dev; `cpu-pin=1`, vCPU *i*
on CPU *i*; 30 s windows during the boot): 17,000-22,600 task traps a second, two to three faults for each system
call. Each hand-off took 10-12 us at p50 (up and down alike), ten times the container's: the cores were slow then (the
cap and the governor) and most hand-offs slept in a futex. The kernel's work after a trap: 41 us at p50 for a system
call (mean 115-130 us), 12-20 us for a fault (mean 60 us); a deferred map carried by a release took 50-70 us from the
release to done (the task's `mmap` of one page), an unmap order 29-32 us. So the kernel's own work and the number of
faults are now the larger costs, not the hand-off (the kernel side: `kernel/patches/oneios-hosted/README.md`,
"0040-0044").

**The report.** Each vCPU counts its traps by kind and keeps histograms (4 buckets a power of two) of each step
(`src/perf.rs`). The main thread prints them every `perf-log` seconds (default 30, `--set perf-log=0` only at the stop
and on SIGQUIT), for that period; at the stop and on SIGQUIT since the start:

```text
perf: 30.0 s: N task traps (R/s): syscall .., fault .., interrupt .., other ..; futex sleeps: vCPU .., iOS thread .. (of .. hand-offs each way); futex wakes .. + ..; task_map .. carried by a release, .. ordered; task_unmap .. queued, .. ordered; timer_set .. (.. to the host timer)
perf:   up (trap->vCPU)    n ... mean ... p50 ... p90 ... p99 ... max ... us      the handler's copy and the hand-off
perf:   down (vCPU->task)  ...                                                     the release to the handler's wake
perf:   kernel: syscall    ...      the kernel's work after a trap of that kind, to this vCPU's next thread_run, idle out
perf:   kernel: fault / interrupt / other, order: map / unmap / protect / clone, maps by release, kick
perf: cpuN: C% of a core; of its wall time K% kernel, U% an iOS thread's turn, I% idle; T traps/s; last on host CPU H; waited for a host CPU W% (runnable, not running); trap counts: syscall S, fault F, interrupt Q, other O
```

"An iOS thread's turn" is the time `thread_run` waited (the thread's own code plus both hand-offs); "kernel" is the rest
of the vCPU's wall time outside `cpu_idle`; "C% of a core" is the vCPU thread's CPU time (Linux's clock of that thread). "Waited for a host CPU" (since 2026-11-23) is its
run-queue wait from `/proc/self/task/TID/schedstat` (one file read per vCPU per report): the part of "kernel" that is
the host's CPUs being busy with other work, not the guest kernel's own. In the session of 2026-11-23 20:23 the vCPUs
showed 94% kernel at 44% of a core with nothing to say where the other half went; `oneios-tool log perf` has it as
`host_wait%`.
The kernel's side of the same trips (which system calls, the fills, the TLB lock) is the hosted kernel's
`oneios-perf:` report (patch 0041, `kernel/patches/oneios-hosted/README.md`).

**Host overhead, 2026-11-15 (fix-host-overhead).** From the phone session of main 3233fed (30 s windows): 1,021,984 user
stays, 684,514 system calls, 330,746 faults, 331,008 user maps and 414,758 user unmaps (each an mmap or munmap of one
page in the task's process), and the host at 482 % of 800 with 212 % in Linux's own code. What changed in xnuhost:

- **The deferred queue joins entries** (`queue_join` of `runtime/abi/src/stub.rs`, `stub_abi.h`'s `xs_queue_join` in the C; unit-tested there, `queue_joins` and `queue_join_contained_map_exhaustive`): adjacent VA/file maps with the same protection extend the last map in either direction (ascending or descending, overflow-checked; descending and contained-subset dedup ported 2026-11-29 from `YMGPwcca/OneiOS` `72a54f6b`/`45e51953`, host-tested, not yet booted); a contained subset map with identical protection and backing offset is dropped without changing the larger pending map; adjacent or overlapping unmaps become
  one; an unmap followed by a map of the same range is the map alone (`MAP_FIXED` replaces the old page in one step: the
  pattern of a fault that changes an entry, the flush then the refill); a map followed by an unmap of the same range is
  the unmap alone; the same range mapped twice keeps the later map. Only the last entry is looked at (one compare per
  call). An unmap joined into the last entry that has to be taken back (a thread of the task was counted running) puts the
  entry back as it was and is ordered, as before. The `perf:   queue:` line counts the joins (one host call less each).
- **Maps are populated** (`MAP_POPULATE`, `XS_MAP_POPULATE`): the stub's maps of the RAM memfd, in the release and in an
  order, and the kernel's `kernel_map` fill the page tables in the same call, so the faulting instruction's retry does
  not take a second, Linux, fault on the page it was just given.
- **The GIC tells only the CPU a change concerns** (`gic.rs` `update_cpu`): an ack, an EOI of an SGI or PPI, an SGI, a
  PPI or SPI level change recompute that CPU's line (an SPI's: its target's), not all eight under the one lock. Changes of
  the distributor, an enable, the priority mask still recompute every line.
- **A line that is up is not signalled again** (`cpu.rs` `line`): every GIC change used to send each other vCPU
  whose line was up a `tgkill` (or a futex wake), even when the line had been up for a while (a vCPU running with
  interrupts masked got a signal per interrupt step anywhere). The CPU takes a pending line when it unmasks, when a host
  call returns, and in `thread_run` and `cpu_idle` before they wait, and only it lowers its line, by recomputing under the
  GIC's lock after the raiser's change, so a raise skipped is never lost. `perf:   queue:` counts the raises signalled and
  those skipped.
- **The uclamp reaches iOS's own code** (`task.rs` `thread_run`, `cpu.rs`): the guest's frequency request
  (DroidVMCpufreq's `SET_PERF`, `cpu::Cpufreq` of `runtime/bridges/cpu`) and drm2kgsl's animation boost used to set `uclamp.min` on the vCPU thread
  only, which waits while the iOS thread runs on its task's own Linux thread: the host's governor never saw a request for
  the core where the work ran. Now each release gives the iOS thread its vCPU's clamp (one `sched_setattr` per change,
  none otherwise; SCHED_OTHER stays SCHED_OTHER, nice is kept). The kernel's hint (`hostcall.h` `perf_hint`, hosted 0075:
  the thread's performance-control class) gives a UI, user-initiated or realtime thread its floor and a background or
  utility one no floor and no ceiling of ours (a ceiling, `uclamp.max` 512, stood here until 2026-11-16; it also slowed
  chronod's widget extensions, newtodo's decision list). drm2kgsl's own clamp looked for threads named
  `crosvm_vcpu*` and logged `vCPU uclamp.min 1024: 0 of 0 threads`; its patch 0008 calls xnuhost's
  `drm2kgsl_vcpu_uclamp` instead. Since 2026-11-23 (section 2.6e) that only stores the value, which reaches the frame's
  threads at their release (`cpu::release_floor`), and a vCPU thread's own clamp is xnuhost's alone: the released
  thread's floor at each release, 0 at the guest's idle, the guest's request at its `SET_PERF`.
- **The same timer deadline again is not a host call** (`cpu.rs` `timer_set`): a future deadline equal to the
  armed one leaves the host timer as it is (`perf: ... timer_set N (M to the host timer)`: N - M saved; the PC's baseline
  boot made 4.8 million timer sets in 2,400 s, every one a `timer_settime`). Since 2026-11-29 `ticks_to_ns` (`cpu.rs`,
  ported from `YMGPwcca/OneiOS` `45e51953`) also uses an exact `ticks * 625 / 12` fast path at 19.2 MHz (bit-identical
  to the fallback; host-tested in `cpu::tests::ticks`), and `Virtio::raise` (`runtime/core/src/virtio.rs`, ported from
  `Clysmic590/OneIOS-s25plus` `6103eb5a`) asserts the SPI line only when `isr` transitions `0 -> non-zero` (host-tested
  in `virtio::tests::raise_calls_set_spi_only_on_isr_zero_to_nonzero`).
- **Each vCPU is described as the core it runs on** (`runtime/bridges/cpu`, section 2.6b).
- **The `perf: cpuN:` line ends with `last on host CPU N`** (`/proc/self/task/TID/stat`, a named file per vCPU).

Before and after are in section 2.6b and `kernel/patches/oneios-hosted/README.md` ("0075"). What the phone shows: the
`perf:   queue:` line (joins, uclamps given, raises skipped), `perf: task_map ... task_unmap ...` against the kernel's
`oneios-perf:   pmap: user maps N, unmaps M` (fewer host calls than pmap operations), and `thermal: 30 s: host CPU ...
sys ...` (the host's share in Linux).

### 2.6b CPU placement, the topology iOS sees, and the parallel test (2026-11-15)

**The topology.** `runtime/bridges/cpu` reads, per CPU by name (`/sys/devices/system/cpu/cpuN/...`, N = 0..15, never a
directory walk): `cpu_capacity`, `cpufreq/cpuinfo_max_freq`, `cpuinfo_min_freq`, `related_cpus` (the frequency domain),
`scaling_available_frequencies`, `scaling_boost_frequencies` (new), `scaling_max_freq` (new: a cap someone wrote, logged
and never written), `regs/identification/midr_el1` (the core) and the caches. xnuhost logs at start one line per host
CPU (`cpu: host CPU 7: Cortex-X4 (part 0xd82), P, frequency domain of CPU 7, capacity 1024, 480000-3398400 kHz (top as a
boost frequency)`), one per vCPU (`cpu: vCPU 7 (P) is described to iOS as host CPU 7: ...`), and the cpuset it runs in
with its CPUs and the `cpufreq/boost` switch (`cpu: xnuhost's cpuset /..., CPUs allowed 0-7; cpufreq boost 1`).

- **What iOS 27's kernel reads** (xnu-12377, `osfmk/arm64/machine_routines.c` `ml_parse_cpu_topology`): each `/cpus/cpuN`
  node's `cluster-type` (`E`, `M` or `P`), `reg`, `l2-cache-size`, `l3-cache-size`. The cluster of a CPU comes from
  `MPIDR_CLUSTER_ID(reg)` only when the SoC config has `HAS_CLUSTER`; the hosted kernel is built on UniXNU's BCM2837
  config (no `HAS_CLUSTER`, no `HAS_MCORE`), where the cluster is `cluster-type == P`: exactly two clusters, E and P,
  whatever the tree says. `hw.nperflevels` is 2 (droidvm-amp.patch: `perflevel0` P, `perflevel1` E). The Edge scheduler
  and DroidVMCpufreq's thread-group preferences (UI, above-UI and realtime classes on the P cluster) place the threads.
  So three levels (X4, A720, A520) cannot be told to this kernel by the tree alone: that needs a kernel built with
  per-cluster ids and `M` cores (not done; a guess that the Edge scheduler would take three cluster types on this config).
- **The SM8650's four kinds** (cpu0-1 A520 2.27 GHz, cpu2-4 A720 3.15 GHz, cpu5-6 A720 2.96 GHz, cpu7 X4 3.39 GHz on the
  S24 Ultra; read at run time, not coded): E = the A520s (the lowest capacity), P = the A720s and the X4. The 2.96 GHz
  A720s are P on purpose: each is about twice an A520's work at the same clock, and as E they would take iOS's background
  work while UI work queued on four P cores. They are the P cluster's slowest cores: cpu-pin puts vCPU 5-6 there, and
  with the hint below a UI thread there still asks the host for its top clock.
- **Each vCPU is described as its own core** (`CpuPlan::make`, `runtime/bridges/cpu/topology.rs`): cpu-pin puts the rank-th vCPU of a kind on the
  rank-th CPU of the kind's mask, in CPU order (vCPU *i* on CPU *i* on the S24 Ultra), and the vCPU's clock table,
  capacity and caches are now that core's. Before, every P vCPU was described as the fastest core of its kind (six X4s),
  and a frequency request of a vCPU on an A720 was sized against the X4's table.
- **The X4's top**: the guest's `DroidVMCpufreq: ... 480000-3052800 kHz (cpu7)` on the phone was the table of
  `scaling_available_frequencies`, which leaves out boost frequencies (Linux lists `CPUFREQ_BOOST_FREQ` entries in
  `scaling_boost_frequencies`; Qualcomm's cpufreq-hw marks the X4's 3.39 GHz that way [inference: not seen on this
  phone's files yet]). The boost frequencies are now in the vCPU's table and its top. Whether Linux lets the core reach
  them depends on `cpufreq/boost`, which xnuhost logs and never writes; `oneios-tool phone cpu` shows it, each domain's
  `scaling_max_freq` and governor (a cap left by One UI's side would show there as `CAPPED`).

**Priorities.** iOS's QoS reaches the host in two ways, both without realtime policies: the guest scheduler puts a
thread on an E or P vCPU (the Edge scheduler with DroidVMCpufreq's preferences), and cpu-pin keeps the vCPU, and the
iOS thread it runs, on its core; and the clamp of section 2.6a: the kernel's `perf_hint` (hosted 0075) says the class of
the thread a vCPU is about to run, and the release gives that Linux thread `uclamp.min` 1024 for realtime, UI and
above-UI, 768 for user-initiated, the vCPU's own request for default (drm2kgsl's animation clamp on top of any of
these that is not 0: section 2.6e), and 0 with no ceiling for utility, background and darwin-background threads (RunningBoard's background and suspended roles clamp an app's threads to
background QoS; the `uclamp.max` 512 that stood here until 2026-11-16 also slowed chronod's widget extensions, #57, and
is gone: newtodo's decision list). The same word is readable by host code on the vCPU
(the GPU path: the current vCPU's `perf_hint`, `Vcpu::current()` in `src/cpu.rs`, for fix-gpu-perf's per-context priority).
The E cluster is DroidVMCpufreq's preferred cluster of every class but UI, above-UI and realtime, and XNU's Edge edges
let nothing move from E to P: until hosted `0085` (2026-11-22) the `perf: cpuN:` lines showed vCPU 0-1 0% idle and
vCPU 2-7 85-99% idle in every period, the X4 (vCPU 7) the most idle. `0085` opens the E -> P edges (migration and steal;
weight 0 to default, 64 utility, 1000 background, us of scheduling latency): on the phone the same lines should show
vCPU 2-7 busy while vCPU 0-1 are, and the kernel's `oneios-edge:` line. It needs hosted `0089` (2026-11-23): on this board
nothing called `ml_cpu_init_completed`, so the scheduler's completion step (and 0085 at its end) never ran; 0089 calls it
once the last vCPU is booted (`oneios-smp:` lines). With the completion step XNU's own rules ran too: an E vCPU
going idle sent a rebalance IPI to the P vCPU running a spilled thread, and a P vCPU preempted it when the E cluster's
load was 0, so threads went back and forth on most dispatches (2026-11-23 03:28: `release:` 70,200 moves and `kick`
24,419 in 30 s, against 14,824 and 931 before 0089). Hosted `0091` keeps a thread that prefers E on the P vCPU it
spilled to until it blocks or its quantum ends (`oneios-edge-pullback=1` is XNU's way; the kernel's `oneios-perf:
0091:` line counts what it kept and the scheduler's IPIs by reason, to idle and to busy vCPUs).

**The cpuset.** A thread in Android's `background` or `system-background` cpuset may use only the A520s, whatever
`sched_setaffinity` asks: cpu-pin cannot work there. xnuhost logs its cpuset and allowed CPUs at start. From the fork's
`switcher/assets/oneios_switch.sh` (branch `oneios`, read 2026-11-15): `--inner` moves the shell that execs xnuhost into
the v2 cgroup `oneios_session` only; the v1 cpuset (`/dev/cpuset`) is changed only for the watcher and the key readers
(`out_of_the_way`: the cpuset's root, every core). So xnuhost keeps the v1 cpuset of the root shell the app started
[inference: top-app's or foreground's when the switch is tapped from the front app; never read on the phone yet]. If the
`cpu: xnuhost's cpuset` line or `phone cpu` shows a cpuset of fewer CPUs, the fix belongs in the fork's `--inner` (a
cpuset with `/dev/cpuset/cpus`, as its cgroup move), not in xnuhost, which never leaves its cgroup: not done in this
change.

**The parallel test** (`runtime/xnuhost/check-arm64.sh parallel`, the C Makefile's `parallel-arm64` until 2026-11-23; the test kernel's `testkernel-parallel[=SCALE]`, 8
vCPUs): N threads of one task, one per vCPU, each the same user-mode work (100 rounds of a 100,000-iteration loop and a
system call), all at once, for N = 1, 2, 4 and 8; the wall time and the speed-up against one thread
(`PARALLEL 8 threads: 555 ms, speed-up 3.67 (ideal 8)`). With nothing in xnuhost's path serialising the vCPUs it stays
near N while the host has a core per thread. `PAR_SET="--set cpu-pin=2"` pins vCPU *i* and its thread on host CPU *i*.
On the 4-CPU PC under qemu-aarch64 only up to 4 can show (the results are in section 2.6c). What it does not show: XNU's
own scheduler and locks (the test kernel has none); a PC boot of iOS can show those only with qemu's 4 cores and its
times.

### 2.6c Before and after (fix-host-overhead, 2026-11-15), and the phone test

**The PC** (x86_64, 4 CPUs, qemu-aarch64 user mode, so times are qemu's, about ten times the phone's, and the box ran other
agents' kernel builds and boots throughout: load 5-20). Two boots of iOS with 8 vCPUs, `--ram 4G`, a fresh Data store
each, 2,400 s each (`timeout`, exit 124 both): before = main 1b5fb9f (xnuhost and kernel.kc 4fb7be43), after = this branch
(kernel.kc 0b1dad07, hosted 0075 without the two GPU-path functions added after the boot; the final kernel.kc bffa13ad
was built and prelinked, not booted). Totals of all 30 s windows (`oneios-perf:` and `perf:`):

| | before | after |
|---|---|---|
| SpringBoard started (s after xnuhost's start) | 872 | 349 |
| user stays / system calls / faults | 1,679,239 / 612,881 / 985,102 | 4,348,990 / 1,948,793 / 2,224,827 |
| vCPU threads' CPU (`perf: cpuN`, core-seconds) | 4,021 | 3,687 |
| the same per user stay | 2.39 ms | 0.85 ms |
| pmap user maps + unmaps | 1,763,898 | 4,419,042 |
| of them joined in the queue (one host call less each) | - | 1,421,798 (32 %) |
| raises of another vCPU's line / signalled / skipped (already up) | not counted (all signalled) | 1,426,233 / 806,462 / 619,771 (43 % saved) |
| timer sets / to `timer_settime` | 4,822,253 / 4,822,253 | 6,090,227 / 5,898,001 (3 % saved) |
| fill time per attempt (`filled from the tables` us / faults) | 398 us | 54 us (14,628 fills switched out, not timed) |
| kernel entries made again unchanged (no host map) | - | 0 |

What this shows and what it does not: the counts (joins, skipped raises and timer calls, the fills' honest time) are
properties of the code and carry over to the phone. The times and the boot's progress do not compare cleanly: the before
boot ran while the box was loaded about twice as much, so the 2.6 times as many stays in the same 2,400 s, SpringBoard 523
s earlier and a third of the vCPU time per stay are partly the box. The unchanged-entry skip never fired here: the PC's
kernel maps are new entries (a different cause than the guess in hosted 0075's README; the skip stays, cheap, for the
phone to say). `oneios-cpu` lines are not printed on the PC (the GPU archive's report runs with 3D only); the window's
bound is the host test's (`test_cpu_window`, now `cpu_window` in `src/cpu.rs`). uclamp: 0 on the PC (no CPU plan without the bridges).

**`make bench-arm64 BENCH_SET="--set cpu-pin=2"`** (the C xnuhost; today `check-arm64.sh bench`) on the same PC, alternated, two rounds each (p50, us): null system call
19.0/19.0 before, 19.0/20.0 after; a fault filled by `task_map` 38.0/37.0 before, 38.0/37.0 after; timer interrupt of a
running thread 29.0/28.0 before, 28.0/27.0 after (the means fell, 21.6-20.1 against 20.4-65.0 for the null call, but the
box's load moved them more than the code did). The single-thread trip did not change, as expected: the fixes are in
what runs between trips (queue, GIC, timers) and in what several vCPUs share.

**The parallel test** (`parallel-arm64`, the C xnuhost, 8 vCPUs, scale 3, after the warm-up round; same box and load): 8 threads took
357-573 ms after and 418-474 ms before against 92-270 ms for one thread: speed-ups 2.2-4.4 (after) and 1.6-5.2 (before)
of an ideal 8, where the PC has 4 cores and other agents' jobs on them. The 2-thread and 4-thread runs are within the
same spread. So on this box nothing shows a serialisation in xnuhost's path (8 threads never took 8 times one thread),
and the PC cannot show more than its 4 cores; the phone's run (below) is the measurement that counts.

**The phone test (for the Mac; one session before, on main, and one after, on this branch, the same image set).**

1. Before the switch and in the session: `oneios-tool phone cpu > cpu-before.txt` (then `cpu-after.txt`). Read: the X4's
   top and boost (`cpu7 Cortex-X4 ... top ... boost ...`), any `CAPPED` domain, `cpufreq boost`, xnuhost's cpuset and
   `allowed` CPUs (all 8 is right; `0-1` means the vCPUs cannot reach the big cores), one `xnu-cpuN` thread on each CPU.
2. The parallel test on the phone's own cores, no session open: push the static xnuhost and the test image that `runtime/xnuhost/check-arm64.sh parallel` builds (`runtime/target/machine-static/aarch64-linux-android/release/xnuhost`
   and the folder `runtime/target/machine-check/testimage`) to a scratch folder (`/data/local/tmp/par`), and run there as root the command line
   of the script's `parallel` boot with `--set cpu-pin=2` (and once without): `PARALLEL N threads: ... speed-up` for 1,
   2, 4, 8. Right: near N up to 8 (the A520s are slower, so 8 lands
   between 6 and 8 by their share).
3. Idle lock screen 2 minutes, then Settings scrolled for 60 s, then a text field typed into for 60 s (the keyboard), each
   with `oneios-tool phone cpu --trace 30 --out scroll.pftrace` during the scroll. From `xnuhost.log` per 30 s window:
   - `perf: ... task_map N carried by a release, ... task_unmap N queued, M ordered` and `perf:   queue: J ... joined`:
     J is the host calls saved; the kernel's `oneios-perf:   pmap: user maps, unmaps` against xnuhost's counts;
   - `perf:   queue: ... raises ... K already up (no signal)`: tgkills saved;
   - `perf:   queue: uclamp: U given to iOS threads` (not 0 in a session), and `phone cpu`'s iOS threads by uclamp.min
     (1024 on the P cores while scrolling, 0 for the background);
   - the kernel's `oneios-perf:   0075: fills switched out N ...; kernel entries made again unchanged M`, and the fill time
     per fill in the first `oneios-perf:` line (it should now be a few us, not 230);
   - `thermal: 30 s: host CPU ...% of 800 (sys ...%, user ...%) ... xnuhost ...%`: the same work with less `sys`;
   - `oneios-cpu: 10 s: ... (all N%)`: N never above 800;
   - `display: ... flushes` and the frame times of `oneios-gpu-report` while scrolling and typing.
4. The trace (`ui.perfetto.dev`): `oneios-tool phone cpu --trace 30 --out scroll.pftrace` captures, on demand,
   host switches, wake sources, actual task migrations, clocks and idle residency in a bounded 32 MiB ring where the
   host kernel exposes the events. Compare wake-to-run delay for vCPU and guest threads across identical scroll
   actions. A migration event indicates movement on the host; a runtime affinity request is not proof of movement.
   The per-vCPU syscall/fault/interrupt/other numbers are interval totals from existing counters, not IPC by sender.
   Logs from the trace can contain process names; keep them private unless you review them for sharing.


### 2.6d A Mach RPC round trip, and the interrupt path (fix-mach-rpc, 2026-11-15)

**What a round trip is under xnuhost.** A synchronous XPC message (`_xpc_connection_send_message_with_reply_sync`) is one
`mach_msg2` trap that sends and then receives the reply. XNU's `ipc_mqueue_post` makes the server's thread, blocked in its
own receive, runnable with `thread_go`; `thread_setrun` puts it on an idle processor and sends that CPU an IPI
(`sched_ipi_perform` -> `cpu_signal_internal`); the client then blocks in its receive and its vCPU idles. XNU never hands
the CPU straight to the receiver for Mach messages (only semaphores and eventlinks use `thread_handoff`). So one round trip
is: the client's user stay (svc, up hand-off), the kernel's send, an IPI, the server's vCPU woken from `cpu_idle` (a futex
wake of its thread), the interrupt taken there, the switch to the server thread and its release (down hand-off); the
server's work; then the same back. Two user stays (four hand-offs), two IPIs, two wakes of an idle vCPU, two interrupts.

**Where it spent its time that was ours.** The hosted kernel drove the interrupt controller through ArmCpu
(`external/Droid-VM-UniXNU/drivers/ArmCpu/ArmCpu.cpp`): `signalCPU` -> `spiIpiSend` is a store to GICD_ISPENDR (with
`armcpu-spi-ipi=1`), and `ArmCpu::interrupt` takes each interrupt with `mrs ICC_IAR1_EL1`, a store to GICD_ICPENDR (for an
IPI SPI), `msr ICC_EOIR1_EL1`, and `mrs ICC_IAR1_EL1` again to see 1023. At EL0 each is a trapped instruction: a SIGSEGV or
SIGILL on the vCPU's thread, xh-core's MMIO emulation or `sysreg::emulate` under the GIC's lock (a distributor store
recomputes all eight CPUs' lines, `gic.rs`: the distributor's store -> `update()`), and the signal return. Five signals per IPI, ten per
round trip, and three per timer interrupt. A PC boot (fix-host-overhead's `run-fpr/off`, 2,400 s) emulated `ICC_IAR1_EL1`
2,293,015 times and `ICC_EOIR1_EL1` 1,171,059 times: more than every other trapped instruction together.

**The fix (hosted 0081 and xnuhost's `irq_take`).** The kernel sends IPIs with the `ipi` host call (SGI 0, which ArmCpu also
takes as an IPI) and takes the timer and IPIs with a new host call, `irq_take` (`hostcall.h`, appended: it acknowledges only
the timer, an SGI or an IPI SPI; a device's interrupt comes back with `XH_INTID_UNTAKEN` and stays pending, for ArmCpu's own
path), then `irq_eoi`: function calls instead of signals. `oneios-fast-irq=0` is the old path, `=2` the two in turn by `oneios-perf` period. The lasting lines it adds to
each `oneios-perf:` period (kernel/patches/oneios-hosted/README.md, "0081"):

```text
oneios-perf:   rpc: N Mach RPCs (mach_msg send + receive), round trip mean X us, max Y us; under 100 us A, 100 us-1 ms B, 1-10 ms C, over 10 ms D (R per s)
oneios-perf:   wake: N threads woken by an IPI: made runnable -> IPI sent S us, -> interrupt taken T us, -> running U us (means), W us in all (max M us); other dispatches O, mean wait Q us
oneios-perf:   0081: interrupts by host call N (timer T, IPI I; X us a dispatch), by ArmCpu's trapped registers D (Y us a dispatch); IPIs sent by host call H, by ArmCpu A (oneios-fast-irq=1)
oneios-perf:   syscalls: N back to their own thread, X us each (the call's own kernel work); M blocked, Y us each to the vCPU's next user entry or idle (the switch, the next thread's way back)
```

The `rpc:` round trip includes the server's own work (a slow wifid shows as a long tail, not as a slow trap path); `wake:`
splits the wait of a thread an IPI woke at the IPI; `syscalls:` splits 0041's per-call mean (which runs to the vCPU's next user
entry) into calls that came back to their own thread and calls that blocked. xnuhost's `perf:   release:` line (new) counts
the `sched_setaffinity` calls that put an iOS thread with another vCPU's core and the host's work in `thread_run` before
each release (placement, uclamp, the deferred queue): time the `down` line does not include.

**The bench** (`runtime/xnuhost/check-arm64.sh rpc`, the C Makefile's `rpc-arm64` when these numbers were taken; the test kernel's `testkernel-rpc`, docs/building.md section 4): a client
task's thread on vCPU 0 and a server task's on vCPU 1 trade a request and a reply as above, 4,000 round trips per mode:
mode 0 = ArmCpu's trapped registers and GICD stores, mode 1 = the host calls of 0081, mode 2 = both threads on one vCPU, no
IPI (the floor: what a direct hand-off of the CPU would cost). On the x86_64 PC under qemu-aarch64 (times are qemu's, about
ten times the phone's; the box had a load of 30-42 from other agents' builds and boots throughout), two rounds, us:

| | round trip p50 | mean | IPI sent -> the idle vCPU out of `cpu_idle`, p50 | 4,000 round trips |
|---|---|---|---|---|
| mode 0, ArmCpu's way (before) | 485 / 672 | 2,167 / 1,742 | 21.0 / 21.0 | 8.7 / 7.0 s |
| mode 1, host calls (0081) | 184 / 144 | 1,323 / 1,210 | 7.9 / 7.9 | 5.3 / 4.9 s |
| mode 2, one vCPU, no IPI | 52 / 52 | 485 / 569 | - | 2.0 / 2.3 s |

xnuhost's stop report for mode 0: `emulated: insn 0xd538cc08 16000 times` (ICC_IAR1_EL1) and `0xd518cc28 8000 times`
(ICC_EOIR1_EL1) for 8,000 interrupts, plus the 8,000 GICD_ISPENDR and 8,000 GICD_ICPENDR stores; mode 1: none. Both modes:
one futex sleep per hand-off on each side (`futex sleeps: vCPU ~7,900, iOS thread ~8,000 of 8,001 hand-offs`), the host's
work before each release 1.2-2.0 us. So on this box the host calls take the round trip's p50 to about a third, and what is
left over the floor is the two wakes of an idle vCPU (a futex wake of a sleeping thread on another core, and its way out).

**What one system call costs, and where** (the C xnuhost's `make bench-arm64`, today `check-arm64.sh bench`; the same PC and load, p50): the null system call 24.0 us
kernel to kernel, of it svc -> the kernel has the trap 11.0 us (seccomp's or, under qemu, the marked instruction's signal,
the stub's register copy, the store and the vCPU's futex wake) and the release -> user code 12.0 us (the store, the futex
wake of the iOS thread, its way out of the futex and the signal return); each side sleeps in a futex every time (`futex
sleeps` = hand-offs). The phone's 36-37 us per call in `oneios-perf:` is not this: it is the kernel's own time after the
trap up to the vCPU's next user entry (0041), which for a call that blocks includes the switch and the next thread's way
back; the new `syscalls:` line says how much of it is which. On the phone (2026-11-12) each hand-off was 10-12 us at p50
(2.6a). Not measured on the phone yet: the same bench there (the command lines of 2.6c step 2 with `testkernel-rpc
testkernel-rpc-mode=0|1|2`).

### 2.6e Clocks and clamps: who asks the host for its top clock (cpu-clocks, 2026-11-23)

**What the session of 2026-11-23 20:23 showed** (`out/session-logs/2026-11-23-mac-s2023/xnuhost.log`, runtime 0.1.19):
every vCPU 34-58% of a core with 0-17% idle and 2,200-19,700 traps/s in the busy periods; `thermal: 30 s: host CPU`
637-760% of 800 (xnuhost about 400% of it, the iOS tasks' own processes the rest); the SoC at 92-98 C in 14 of 21
periods. drm2kgsl logged `vCPU uclamp.min 1024: given to the VMM (8 vCPU threads, ...)` 41 s into the session and held
it for 470 of the session's 651 s (the GPU's level never came down: `docs/gpu.md` 2.2). That clamp went:
- on all eight vCPU threads directly (`drm2kgsl_vcpu_uclamp`), the E vCPUs' and the idle ones' too. A vCPU thread's
  clamp counts whenever it runs, and an idle vCPU runs at each timer and IPI: every core was asked for its top clock
  through every animation, for the guest kernel's own work as much as for the frame's;
- through the release to every iOS thread that was not background or utility: the busiest processes of `oneios-cpu`
  (lsd, PerfPowerServices, chronod, CommCenter) are default-class daemons, and they ran with 1024;
- and it fought the guest's own request on the same thread: the cpufreq device set the vCPU thread's clamp at each
  `SET_PERF`, drm2kgsl at each animation's start and end; the last one won. DroidVMCpufreq also keeps its request while
  a vCPU idles, so a vCPU that last ran a UI thread kept 1024 for every wake of its idle loop.

**The fix** (`src/cpu.rs`, `src/task.rs`, `src/session/bridges.rs`; `runtime/bridges/cpu` `Cpufreq::with_apply`):
xnuhost alone sets a vCPU thread's clamp, on that thread, to the floor of the work it does now (`cpu::own_uclamp`, one
`sched_setattr` per change):
- at each release (`thread_run`): the released thread's floor, `cpu::release_floor(hint, request, boost)`, given to the
  iOS thread and to the vCPU thread with it (the kernel's work after that thread's trap is done for it);
- at the guest's idle (`cpu_idle`): 0. What wakes an idle vCPU is the kernel's own short work;
- at the guest's `SET_PERF`: its value (the device records the request and hands it to xnuhost; it no longer sets a
  clamp itself).

`release_floor`: no hint (a kernel before 0075): the request or the boost, the higher (as before); utility, background,
darwin-background: 0 and no ceiling; otherwise the class's floor (realtime, UI, above-UI 1024, user-initiated 768) or the
vCPU's request, the higher, raised to drm2kgsl's boost only when that is not 0. So the boost reaches the frame's threads
(their class, or an interactive group's default-class thread, for which DroidVMCpufreq asks the vCPU's top) and nothing
else; a daemon's default-class thread on a vCPU nobody asked for gets 0. `drm2kgsl_vcpu_uclamp` now only stores the value
(it returns the started vCPUs: its log line still says `8 vCPU threads`). Host-tested: `cpu::tests::release_floor` (each
class, with and without the boost and a request) and the bridges' `cpu` test (the device hands each change of a request
to the VMM once). `thread_run` and `cpu_idle` are aarch64 code: `runtime/host-tests.sh` builds and lints them and its
boot part runs them (the test kernel under qemu-aarch64, without uclamp).

What it does not change: a UI or realtime thread keeps 1024 while it runs, an interactive group's default thread the
guest's request; no ceiling anywhere (the owner's rule; #57). Not covered: a kernel thread of the guest (no release) runs
at the clamp of the last thread its vCPU released until the vCPU idles, releases another thread or gets a request (the
guest does not tell the host when it switches to a kernel thread).

**The topology** (which work runs where): two clusters as section 2.6b says, E = the A520s (vCPU 0-1), P = the A720s
and the X4 (vCPU 2-7; the X4 is vCPU 7). Inside the P cluster XNU's Edge scheduler picks by idle state and the thread's
last CPU (`choose_processor`, `osfmk/kern/sched_prim.c`), the lowest idle CPU first when the thread has no last CPU
there; a CLPC can keep work off a core with `sched_perfcontrol_edge_cpu_rotation_bitmasks_set` (its migration mask),
which DroidVMCpufreq does not call. In the 20:23 session the X4's vCPU had the most traps (15,000-19,700/s against
2,900-10,400 on the A720s) at the same share of a core: the busiest UI thread lived there, where it should run. With
the E vCPUs 0-7% idle in every busy period, background work spills to the P vCPUs through 0085's edges; after this fix it
runs there with no floor. Whether light work should also be kept off the X4 (the migration mask) waits for the `perf:
qos:` line below: not done here.

**The governor**: One UI's power HAL is gone in a session, so the policy's governor (WALT on the S24 Ultra,
`docs/hardware.md`) alone picks the clocks, from the load and the clamps above. xnuhost writes none of its tunables; it
now logs them at the start, read only from named files: `cpu: policyN: governor walt; up_rate_limit_us ...,
down_rate_limit_us ..., ...` (those that exist of `rate_limit_us`, `up_rate_limit_us`, `down_rate_limit_us`,
`hispeed_load`, `hispeed_freq`, `target_loads`, `pl`, `boost`, `rtg_boost_freq`, `adaptive_high_freq`) and `cpu: WALT
sched_boost N`. No tunable is changed: the measured cause of the top clocks is the clamps, and a tunable written blind
would also need the fork's return to put it back. If the next session's clocks line still shows a P policy at its top
while its busy share is low, the tunables line says what to change, and the fork's `clocks_save` / `clocks_tops` would
carry it (as they carry `scaling_max_freq`).

**Lasting lines** (cheap, in every session):
- `perf: qos: the iOS threads' turns, % of each vCPU's wall time (realtime/UI/default/background): cpu0 E 0/2/10/40,
  ...`: the time `thread_run` waited, by the kernel's class of the released thread (`perf_hint`; one add per release);
- `perf:   queue: ... uclamp: U given to iOS threads, V to vCPU threads (their own: 0 at each guest idle)`;
- `perf:   release: N affinity requests (sched_setaffinity hook), M targeting a different E/P core class` (a
  hand-off that crossed clusters);
- `thermal: 30 s clocks: policy0 (cpu0-1) busy 40%, mean 1478 of 2265 MHz, at the top 33%, under half 33%; ...`: each
  cpufreq policy's busy share (its CPUs' ticks in `/proc/stat`) and frequency residency over the period
  (`policyN/stats/time_in_state`, `related_cpus`, `cpuinfo_max_freq`; named files, policy0..15;
  `runtime/bridges/thermal/clocks.rs`). `oneios-tool log cpu` makes tables of the qos and clocks lines.

**What to compare on the phone** (the 20:23 session against the next one, the same use): `thermal: 30 s` (host CPU, the
SoC), the clocks line's `at the top` and `mean` of policy2, policy5 and policy7 against their `busy`, `perf: cpuN` (% of
a core), the `uclamp:` counts (V a few thousand a period at most: each is one `sched_setattr` of a few microseconds), and
`perf: qos:` (background on cpu0-1, UI and realtime on cpu2-7). The UI must not get slower: the `gpu:` frame times and
the `display:` lines as before. Not measured on the phone yet.

## 4. What was ported from where

| Source (commit) | Licence | What | Where |
| --- | --- | --- | --- |
| [DarwinBoot](https://github.com/UniXNU/DarwinBoot) `8544957`: `DarwinBoot.c`, `BootArgs.h`, `PackedRamdisk.h`, `Test/make-fixtures.py` | BSD-2-Clause-Patent | Mach-O and fileset parser, `boot_args`, trust-cache and packed-RAM-disk checks, placement order, the fixture shape | `runtime/loader/src/macho.rs`, `boot.rs`, `fixture.rs` (their heads keep the notice) |
| [UniXNU-droidvm](https://github.com/Droid-VM/UniXNU-droidvm) `f9121cd`: `ipados27/scripts/make-droidvm-adt.py` | BSD-2-Clause-Patent | the device tree that boots iPadOS 27.0.1: nodes, properties and the reasons recorded for them | `runtime/loader/src/machine.rs` |
| [ArmDTPlatform](https://github.com/UniXNU/ArmDTPlatform) `e8bd8d5`, [ArmCpu](https://github.com/UniXNU/ArmCpu) `1604083` | BSD-2-Clause-Patent | not copied: their requirements define the machine. The tree has what `configure()` demands; the GIC registers ArmCpu reads and writes, timer INTID 27, SGIs and PSCI `CPU_ON` are what `gic.rs`, `sysreg.rs` and `cpu.rs` implement | `runtime/xnuhost/src/gic.rs`, `sysreg.rs`, `cpu.rs` |
| [VirtioMmioBlock](https://github.com/UniXNU/VirtioMmioBlock) `4e1013e` | BSD-2-Clause-Patent | not copied: the register sequence of `NativeVirtioBlock::configureQueue` is the device model's test (in the test kernel and the unit tests) | `runtime/core/src/virtio.rs`, `src/virtio_blk.rs` |
| [RamBlock](https://github.com/UniXNU/RamBlock) `60a54ce` | BSD-2-Clause-Patent | the role (seed + persistent store), done with a sparse file; `DBRDISK1` packed RAM disks are accepted by the loader | `src/blk.rs`, `runtime/loader/src/boot.rs` |
| iOSPlus10 `b2ffcac`: `external/slop/shim/loader.c`, `external/slop/tools/adt.py`, `docs/ios26-port-status.md` section 7 | no licence file in slop: nothing copied | the 608-byte `boot_args` layout; the ADT dump tool's behaviour (`xnuloader-inspect adt`); the one-global-key-set PAC model | `runtime/loader/src/boot.rs`, `runtime/loader/src/bin/xnuloader-inspect.rs`, section 2.6 |
| gVisor systrap, User-Mode Linux skas | design only | the stub, trap pages, service thread | `runtime/xnuhost/stub/`, `src/task.rs` |

Not used, and why: iOSPlus10's `BOARD=` shim and boot-image flow, its `mkadt.py`/`adt-extra.py` and its
platform patches target a bootloader hand-off and SoC hardware that do not exist under a process.
Darling's darlingserver was cloned and not ported: its libsystem_kernel calls the server, iOS's issues `svc`.
XnuPrelink and VerifiedRoot are the kernel's and the image set's. vphone-android's `vphone-native`,
`reims-vgpu` and `metal2vulkan`, and Droid-VM's macOS-DroidVM were not read for this work.

## 5. Changes to the plan's design (`docs/plan.md` sections 4-6)

1. **xnuhost presents the DroidVM board, not a new set of host drivers.** The plan listed HostBlock,
   HostDisplay, HostHid as new kexts. Instead xnuhost emulates the virtio-mmio devices, GICv3, PL011 and PSCI
   that UniXNU's and UniXNU-droidvm's drivers already drive, in-process. Fewer new guest drivers; the fast
   path (`mmio_read/write` host calls) can come later.
2. **Physical = host virtual.** The plan had a memfd offset behind a pmap. With the window's address as its
   physical address, MMU-off start code and DMA addresses work unchanged.
3. **Unchanged privileged instructions are emulated** (SIGILL), so the port of XNU can be gradual and
   Apple's kexts need rewriting only where it is hot. The plan had a census and a rewrite as a gate.
4. **A service thread per task** carries out map orders. The plan had the faulting thread do it; the pmap
   also changes maps of threads that are not faulting.
5. **A factory process** forks tasks, not xnuhost itself (which has threads and gigabytes mapped).
6. **Interrupted kernel contexts live on the kernel stack and return through `rt_sigreturn`**: needed so the
   kernel can switch threads inside an interrupt.
7. **Its own program in `runtime/`, not in `android/vphone-native`.** Written in C first; rewritten in Rust on
   2026-11-23 (branch `rust-runtime`, one C file to one Rust module, behaviour and log lines kept;
   [runtime/RUST.md](../runtime/RUST.md)).
8. **GPU.** The plan's "forward KGSL calls" is dropped: Droid-VM measured the KGSL proxy at half the speed
   and retired it. The proven path on this SoC is virtio-gpu's DRM native context served by drm2kgsl
   (`docs/references.md`); see section 8.

## 6. Tests and what they prove

The Rust runtime (2026-11-23, branch `rust-runtime`; every C test was ported with its cases and expectations):

| Test | Where it runs | Result |
| --- | --- | --- |
| `cd runtime && cargo test -p xnuloader` (`runtime/loader/tests/loader.rs`) | PC | every case of the C `test_loader.c` (193 checks) in 11 tests, plus the Makefile's `xnuloader-inspect` checks and a `mkkernel` run, pass; against the C loader on two refused kernelcaches the output and exit codes were byte-identical |
| `cd runtime && cargo test -p xnuhost` (unit tests beside each module: `src/*/tests.rs`, `#[cfg(test)]`) | PC (x86_64; `cpu.rs` and `task.rs` with their stand-ins) | 73 pass (commit `8c56fa5`); the 3D renderer's stand-in-KGSL scenarios need `external/virglrenderer` and the memory ones `/dev/udmabuf` |
| `cd runtime && cargo test -p xnuhost-abi` (`runtime/abi/tests/headers.rs`) | PC | the Rust mirrors of `hostcall.h`, `free_report.h`, `free_report_runs.h` agree with the C headers (every constant, size and offset), and the kernel's copies are the same files |
| `runtime/xnuhost/check-arm64.sh smoke check` | the static Android xnuhost under `qemu-aarch64` (natively on arm64 Linux) | `smoke`: the vCPU machinery alone passes; `check`: the Rust test kernel's five boots pass (`TESTKERNEL: all passed` with 3 vCPUs and 256 MiB, `ram=auto` 1024 MiB held, the restart loop's exit 3 after 9 starts, a SIGUSR1 from outside in `testkernel-hold`: the `xnuhost !! fatal signal 10 (SIGUSR1)` line and status 138, not SIGABRT, which qemu-aarch64 11 takes itself; and the task trim with `task-trim-idle=1` and `testkernel-trim`: after 4 s idle the task faults at its pc and then at its data page, filled it reads the page as the kernel left it, and xnuhost says `tasks: trim: the first`) |
| `runtime/xnuhost/check-arm64.sh ab` | the same, two binaries pinned and alternated | the Rust xnuhost level with the C on every BENCH line before the stub's word copy, faster after (section 2.6a) |
| `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check` | PC; clippy also for `aarch64-linux-android` | clean |
| the phone | - | **not run yet** with the Rust runtime |

`runtime/host-tests.sh` runs these checks with the rest of the runtime ([building.md](building.md) section 4).
The Android Clippy pass keeps the explicit `const` initializers for image reads, refault tracking,
encoder warm-up and network batching. Rust 1.100 expands them into functions on Android and reports
`missing_const_for_thread_local` on the macro itself. Only those five declarations on Android
allow this lint. The host still checks them.

The C runtime's record, kept for its numbers:

| Test | Where it runs | Result (2026-11-10, the C runtime) |
| --- | --- | --- |
| `runtime/loader`: `make test` | PC, ASan/UBSan | 150 checks pass: Mach-O and fileset parsing with DarwinBoot's rejected variants, the tree round trip and malformed trees, the board's tree, sidecars, placement in both `boot_args` layouts, hosted and firmware |
| `runtime/xnuhost`: `test_xnuhost` | PC, ASan/UBSan | 149 checks pass: instruction decoding, MMIO emulation, the GIC by registers and by calls, system registers and PSCI, virtio block/GPU/input driven as a guest driver does, the seccomp filter run in a BPF interpreter, configuration, the Data store |
| `make check-arm64` | the Android binary under `qemu-aarch64` | the test kernel's checks pass (98 on 2026-11-14, with `test_jit_icache`) |
| cross-build | NDK 28.2, `aarch64-linux-android30`, `-Wall -Wextra -Werror` | clean |

The test kernel (`runtime/xnuhost/testkernel`, a no_std Rust program for `aarch64-unknown-none` built by `testkernel/build.sh`; `tests/testkernel.c` until 2026-11-23, every check ported in its order and with its text) is our own freestanding program wrapped as a Mach-O (by the loader's `mkkernel`) linked at
`0xfffffff007004000`. xnuhost loads it by the real path (parse, place, device tree, `boot_args`, enter on
vCPU 0) and it checks: `boot_args` and the tree; the emulated registers; the timer waking `cpu_idle`; five
timer interrupts taken inside a running computation with integer and floating-point state intact; the timer
by `CNTV_*`; a second CPU by `cpu_start` with an SGI back; a third by PSCI `CPU_ON` (entered with the vector and its `xh_cpu`); a RAM page mapped into the kernel's address space; the GIC and a virtio
disk by trapped loads and stores, with a sector read through a virtqueue; `text_fixup`, `ram_discard` (a page, a run of
pages and its neighbours, the refusals, a page a task maps, a page whose unmap is queued: 0058); and a
task: a mapped code page, a fault on an unmapped page, the kernel mapping it, the store retried and visible
in the kernel's view, a breakpoint, a looping thread preempted by the timer; the deferred maps and unmaps (in the
queue's order, more unmaps than the queue holds, and two threads of one task released on vCPUs 0 and 1 while one of
them, or an order, carries a queued unmap: 200 rounds, 2026-11-12; under qemu on the PC, 5 runs in a row passed); and
WebKit's JIT (`test_jit`, 2026-11-12): one physical page mapped `task_map` as read-write-execute (MAP_JIT's W+X
reservation) at one address and read-execute at a second (the W^X alias WebKit uses when the host has no APRR/SPRR
fast permissions, which standard Arm cores do not), a thread writing an instruction sequence through the read-write
alias, the i-cache maintenance an Arm JIT must do, and a branch to the read-execute alias: the page runs as it was
written (the two aliases share the physical page, so a store through one is fetched through the other), and the
store is also in the kernel's own view of the page. This proves the host layer carries WebKit's separated-W^X-heaps
JIT; the `msr sprr_uperm_el0` per-thread path is never taken, since the kernel leaves the commpage's fast-permissions
byte zero. (Under qemu-user the host has no SELinux, so whether the phone's kernel permits a W+X mapping of the RAM
memfd for a task is **not** covered here; see section 7.) And JSC's i-cache flush (`test_jit_icache`, 2026-11-14):
code written through the RW alias of a MAP_JIT page, then `dc cvau` + `dsb ish` + `ic ivau` + `dsb ish` + `isb` on
the **RX** alias and a branch to it, once with the RX alias mapped first (no fault) and once with it never touched,
so that its first access is the `dc cvau`: a fault there must come as a read (`XH_PROT_READ`, ISS.CM in the ESR),
after which the test kernel maps the page read-execute, as the kernel does, and the code runs. **What qemu cannot
show:** qemu-user (11.1.3) runs `dc cvau`, `dc civac` and `ic ivau` as no-ops that never fault, even on an unmapped
or `PROT_NONE` page (checked with a probe on 2026-11-14), so under `check-arm64.sh check` the never-touched alias's
first fault is the branch (the test prints a `NOTE`) and the cache maintenance fault path runs only on arm64
hardware (the phone, or `check-arm64` on an arm64 Linux host, which runs the binary without qemu). The decision
itself (an ESR with CM is a read, whatever WnR says) is checked on the host by `fault_access_of_syndromes` in
`runtime/abi/src/stub.rs` (the C `test_xnuhost`'s `test_fault_access`) with the hardware's syndromes, and on the kernel's side by `hosted_selftest=1` (0071).

**Outside the original QEMU test coverage**: qemu-user has no seccomp and no `process_vm_writev`, so the `svc #0x80` trap and
`task_read/write` have run nowhere (the test prints SKIP). The filter's logic is tested in the interpreter
only. The KMS back end, evdev reader and uid drop have never run. These early QEMU results do not establish S24 Ultra behavior.

One experiment with the kernel agent's build (`out/kernel/current/xnu.macho`, the unchanged EL1 kernel):
xnuhost loads it and enters `_start`; under qemu it runs `_start_first_cpu`, builds its bootstrap page
tables and passes its MMU switch (the register writes are shadowed), then faults on its first access to a
link-time high address (`0xfffffff00719c028`). That is where the hosted layer has to begin.

## 7. Known weaknesses

- A task that jumps into the stub's `svc` with chosen registers can `mmap` any offset of the RAM (its memfd, or
  a `ram-heap` dma-buf chunk): a guest kernel compromise by guest code (not a host one beyond what the uid allows).
  `--set task-uid=N` drops tasks to another uid; default is xnuhost's own, because the drop is untested.
- **W+X of the RAM memfd on the phone is unverified.** The JIT page a `used_for_jit` entry describes is mapped
  `task_map` with `XH_PROT_READ | XH_PROT_WRITE | XH_PROT_EXEC` (the stub `mmap`s `PROT_READ|WRITE|EXEC` of the RAM
  memfd). xnuhost's own RAM mapping is W+X and works, and `test_jit` passes under qemu-user, but qemu-user has no
  SELinux; One UI's kernel under KernelSU may refuse a write+execute mapping of a shared file for a task process. If
  it does, the fill fails and `task.rs` logs `tasks: pid N: a deferred map (va 0x..., prot 7) failed`; that is the
  first line to read when WebKit's content process cannot run its JIT on the phone.
- Trap cost is a signal plus two hand-offs per system call or fault: measured in section 2.6a on the Mac's container,
  not yet on the phone.
- `task_map` rides on the next release (section 2.6a); `task_unmap` and `task_protect` are one round trip to the
  service thread each.
- The GIC model ignores priorities; the shadow registers ignore meaning.
- A stop does not ask the guest to shut down.

## 8. What is missing before launchd, backboardd and SpringBoard

In order. 1-3 are the kernel agent's with this ABI; the rest are split as noted.

1. **The hosted machine layer in XNU** (`kernel/`): a low link address or working slide below 2^39; start
   code that takes `x1`/`x2` and skips the MMU; a pmap on `task_map/unmap/protect`; the return to user as a
   `thread_run` loop feeding `sleh_synchronous`; interrupt masking on `cpu->irq_masked`; `current_thread()`
   from `TPIDR_EL0`; copyio; context switch; CPU start. Nothing of it exists. **This is the bulk of the work.**
2. **A kernel collection**: the prelink with the iPhone18,2 kexts, with `TPIDR_EL1` reads rewritten.
3. **Guest drivers for this board** linked in: virtio block (for the three images and the Data store),
   input, the 2D display under IOMobileFramebufferLegacy; UniXNU-droidvm's are for the iPad kernelcache.
   (Block and the display are in: `kernel/patches/oneios-hosted/storage`, `display`.)
4. **First run on the phone** of everything in section 6 that qemu cannot run: `--selftest`, the test kernel
   with seccomp, trap cost. Then fix what breaks.
5. **launchd**: verified root over the block devices, the Data volume made by the guest on first start from
   the tar seed, trust caches (`trust/*.trustcache` are IM4P; the loader's sidecar takes DarwinBoot's
   envelope: a conversion at image build or in xnuhost), the shared region, `text_fixup` wired into the
   kernel's page-in.
6. **backboardd**: the display helper (root SurfaceControl layer reading `display.sock`), HID digitizer
   from virtio-input, AppleKeyStoreState and SoftwareAES in the kernel.
7. **SpringBoard**: Metal. virtio-gpu 3D: the DRM native context (capset 6) with drm2kgsl on
   `/dev/kgsl-3d0` in-process, blob resources over the RAM memfd through `/dev/udmabuf` (several udmabufs for a
   blob past 64 MiB or 1024 runs of pages, the phone's limits; `docs/gpu.md` section 2), per-ring fences; each KGSL
   import's IO coherence read back and logged (`gpu: KGSL imports ...`, drm2kgsl patch 0007, `docs/gpu.md` 2.4);
   host KGSL stability/coherency fixes (2026-11-28, host-tested, not yet booted on the phone): `virtio_gpu.rs` routes
   ctx-0 `CMD_RESOURCE_UNREF` of slow-lane or slow-attached blobs onto the slow lane when slow work is pending so
   unrefs cannot overtake queued `CMD_SUBMIT_3D` / `CMD_CTX_DETACH_RESOURCE` (while fast-only `backboardd` unrefs stay
   on the fast lane), and `teardown()` destroys contexts before unreffing blobs; `gpu3d_kgsl.rs` rolls back
   `fg_pending` and pending ring entries when `submit_fence` fails; drm2kgsl patch `0012` imports cross-context and
   display dmabufs (`attach_resource` and `attach_chunks`) with `kgsl_guest_memflags(true, size)` (`KGSL_MEMFLAGS_IOCOHERENT`),
   explicitly calls `IOCTL_KGSL_DRAWCTXT_DESTROY` for every live queue before unbinding the VBO slice and freeing GPU
   objects in `kgsl_renderer_destroy` (and skips redundant per-object unbinds once the slice unbind succeeds), releases
   the vCPU uclamp boost refcount (`kgsl_vcpu_animating(-1)`) when `oneios_lowest` clears `constraint_on`, clears the
   cached `oneios_low_queue` slot on `DRM_MSM_SUBMITQUEUE_CLOSE` before KGSL reuses the drawctxt id, and drops parked
   guest dma-buf fds immediately on early `get_blob` failures; patch `0014` drops `vCPU uclamp.min` immediately on
   idle / step-down; patch `0015` (host-tested, not yet phone-booted) adds 3-tier `drm2kgsl_renderer_set_tier(0/1/2)`
   with One UI-matched `uclamp.min` (`0 / 384 / 640`, overrideable via `DRM2KGSL_VCPU_UCLAMP_MIN`) and per-context
   `KGSL_PROP_L3_PWR_CONSTRAINT` (`0x22`, `KGSL_CONSTRAINT_L3_PWRLEVEL` level `1` on Mid & Top,
   `KGSL_CONSTRAINT_L3_NONE` on Governor), paired with `gpu3d_kgsl`'s hardware-agnostic ~63% `min_pwrlevel`
   interactive floor (e.g. S24 Ultra index `7` = `629 MHz`, saved at open and restored on Governor / display-off /
   `quiesce()`), `input.rs` touch-down pre-boost + KGSL `touch_wake` + 500 ms touch hysteresis, and a zero-polling
   `xh-gpu-mid` idle watchdog; Track B (2026-12-03, host-tested, not yet phone-booted): `virtio_gpu.rs` adds ARM64
   `dsb oshst` write-combining store barriers on all KMS dumb-buffer copy workers (`xh-drm-copy` + `xh-drm-cp1..3` +
   single-threaded paths) before `DRM_IOCTL_MODE_ATOMIC`, wakes fast-lane `backboardd` as soon as its specific missing
   `res_id` is registered (instead of draining every unrelated slow-lane `create_blob` in flight), and `policy.rs`
   bounds `mid_x16` around hardware `mid_hw_x16` (`<= 2.5x` on S24 Ultra, with fast `MID_DECAY_DELAY = 16` recovery) so
   Mid-tier outliers cannot pin steady `2.5 ms` frames at `Top (1000 MHz)`;
   guest side UniXNU-droidvm's `DroidVMVirtioGpu3D.cpp` and the Metal plugin. (In since: `src/virtio_gpu.rs` serves 2D and 3D, the renderer is `src/gpu3d_kgsl.rs` on drm2kgsl, [gpu.md](gpu.md).)
8. Then: the bridges' first run on the phone (network, sound, haptics, Bluetooth are wired and untested),
   battery, a guest-initiated shutdown on `SIGTERM`, the uid drop and trap batching.
