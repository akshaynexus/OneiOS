# iKernel implementation and ownership

[Native iKernel runtime](native-runtime.md)

- [Dyld image information](#dyld-image-information)
- [Goal and licensing decision](#goal-and-licensing-decision)
- [Timer and message costs](#timer-and-message-costs)
- [Code ownership after cutover](#code-ownership-after-cutover)

## Dyld image information

On exec, iKernel records the address and size of dyld's `__all_image_info`
section. `TASK_DYLD_INFO` returns this task's anchor and the 64-bit format.
When dyld enters the shared cache, `PROC_INFO_CALL_SET_DYLD_IMAGES` replaces
the disk anchor with the live in-cache anchor once. Fork inherits the anchor
until the child executes a new image. Clients such as Sentry can then read
the live image information during startup.

On V54, guest updates restore the seven parked wallpaper apps for Settings.
See [wallpaper testing and IOSurface ownership](port-handoff/wallpaper-guest.md)
for the memory-pressure report and verification steps.

## Goal and licensing decision

The target is a Rust implementation of ikernel as the primary iOS runtime.
It replaces the hosted Apple XNU execution core; it does not replace working
OneiOS drivers or the One UI recovery path. During migration, the existing
hosted build remains unchanged. It is removed only after the replacement is
phone-validated with the required hardware features and safe return.

The original [Rust port baseline](https://github.com/tiann/iDroid/tree/23408440acd7d2b1155d2ba399cb14f0999a1724)
predates the [current guest build pin](https://github.com/tiann/iDroid/tree/1a7bdada05131e92e64c99215f5cbeb6381c6528).
The GPL-3.0-or-later submodule, C++ reference and guest builder use `1a7bdada`.
The [per-commit ledger](port-handoff/idroid-1a7bdada.md) records native ports and differences.
The [native GPU stack](port-handoff/gpu-patches.md) now uses that same revision for its lock, manifests, headers and Vulkan shim.
The [December 20 reference update](https://github.com/tiann/iDroid/compare/ab9709aa20dbaf95ee869b212f636d0078855cc0...60710777dd401b5d7846961d7ba6aebc6b7b0851)
ports the applicable upstream kernel, GPU host, host bridge, DNS bridge, and `fwprep` changes to OneiOS. Its [port notes](port-handoff/idroid-225b97ce.md)
list every change and the few macOS-only or superseded items not taken.
The [December 18 reference update](https://github.com/tiann/iDroid/compare/c554e1d05e7e70794c91dd455c6fee82175e46c1...ab9709aa20dbaf95ee869b212f636d0078855cc0)
follows the [December 16 update](https://github.com/tiann/iDroid/compare/c5efe1f58703263a01c37bf9b2a7309d6f10f957...c554e1d05e7e70794c91dd455c6fee82175e46c1).
It also ports eight upstream C++ syscall fixes to the Rust kernel. The
[port notes](port-handoff/idroid-ab9709aa.md) list them and the fixes not ported.
The Rust kernel remains separately maintained.
The upstream C++ runtime provides a comparison target. A Rust
translation or other derivative of that implementation belongs in a
separately licensed GPL project and runs as an independent executable.
The MIT OneiOS tree contains its own driver code, supervision, and the bridge
protocol; it does not link iDroid or the derivative into an MIT executable.
A submodule or a process boundary alone does not settle distribution terms.
Before distributing a combined build, verify the licensing arrangement and
provide the applicable corresponding source, notices, and build materials.

The [reference checkout](references.md#native-runtime-reference-pin) is optional.
Normal builds can fetch the pinned commits directly. The C++ comparison binary
stays out of the runtime package.

## Timer and message costs

RunningBoard uses `MEMORYSTATUS_CMD_CONVERT_MEMLIMIT_MB` when applications
change state. Following [XNU's memory-limit query](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_memorystatus.c#L8148-L8174),
iKernel returns positive limits in MiB and resolves nonpositive limits
to the same default used by task memory reporting. Exited or missing tasks
return `ESRCH`. This leaves live memory pressure, the return reserve and
jetsam unchanged. On SM-S928B, 24C69 logged 88 conversion errors in the
ten seconds starting at 07:51:00 UTC during app switching.

On the native phone runtime, `MEMORYSTATUS_CMD_SET_PRIORITY_PROPERTIES`
updates the process's reclaim priority. Only guest root or a caller with
`com.apple.private.memorystatus` can set it. A pressure sample still selects
the same eligible processes and uses the same budget. Within each tier,
lower bands go first, with the task role as a fallback until the first
update. See [lock-screen reclaim under pressure](port-handoff/wallpaper-guest.md#lock-screen-reclaim-under-pressure).

On 24B156, BackBoard asks IOSurfaceRoot for each surface's transaction
list while preparing frames. Selector 58 now returns an empty list for
valid local mappings because iKernel has no transaction producers. Invalid
requests still fail. See the [guest log counts and host tests](port-handoff/iosurface-transaction-query.md).

The native kqueue timer thread tracks armed deadlines in a bitmap under
the existing event lock. It skips unrelated knotes, walks full words in
slot order and retains disabled timers so they accumulate missed ticks.
One-shot expiry, deletion and child reset clear membership. Mach message
bodies of 1–24 bytes now use space inside the same 128-byte arena class,
avoiding a second allocation and free. The layout is private to a fresh
iKernel session. Neither change requires an image rebuild.

The framebuffer swap resolver can encounter a release flag of `0x1`.
The IPC object and port-type lookups reject impossible name encodings
before locking the shared arena. Valid port names still take the normal
rights and dead-name checks.

Mach and kqueue timer helpers publish their next wake under the timer lock. A rearm at the same or a later deadline avoids a redundant futex wake. Earlier deadlines still wake the worker, and already-expired waits go directly to expiry processing.

Run the isolated deadline selection comparison on the host with
`cargo test --release --locked --manifest-path runtime/ikernel/Cargo.toml timer_scan_bench -- --ignored --nocapture`.
The median of seven 50,000-iteration batches on x86-64 with four future
timers in 256 occupied slots went from 174.8 to 10.3 ns per scan.
With all 256 timers armed it went from 339.8 to 194.1 ns. This excludes
registration, thread wakeups and delivery. The workload is synthetic.

A follow-up thermal and CPU/GPU efficiency pass ([ikernel-thermal-efficiency.md](port-handoff/ikernel-thermal-efficiency.md),
host-tested only) sharded `shm` into 16 per-size-class locks with `MADV_REMOVE` tail
reclaim for `>= 64 KiB` blocks, replaced raw spinlocks and `sched_yield()` loops with
futex locks, eliminated redundant `lstat()` and `/proc/self/maps` walks, ported O(1)
`kevent`/`ipc`/`sysctl` hot paths and upstream QoS/jetsam/GPU-host (`rvg-compile-*`
`nice +4`, ADPF `#4390`, `DisplayPace` `#4240`, O(1) display events `#3107`) updates,
demand-gated `PowerMode::On` SSC sensors, fixed `kgsl_boost` 20 Hz PMIC reads and
`scanout_link`/`strips` leaks, enabled Turnip disk shader cache across all devices,
honored `clocks-top=oneui` in `ikernel` mode where configured, pruned 15 crash-loop
and Apple Intelligence daemons (`p1-2-v32`), and time-weighted `soc_avg_c` in
`oneios-log`.

## Code ownership after cutover

| Component | Owner |
|---|---|
| iOS process loading, Darwin ABI, Mach services, VM and threads | The separate Rust ikernel |
| Device-specific Android HAL and hardware access | Existing Rust code in `runtime/bridges/` and the hardware-facing pieces extracted from `xnuhost` |
| Session supervision, thermal guards and recovery to One UI | OneiOS, preserving `oneos/interface.md` |
| GPU command processing and display | Default: Metal2Vulkan + Reims (`reims-graphics.bundle` + `ikernel-gpuhost`, `ikernel-gpu-engine=reims`); opt-in on Adreno 740/750 (SM8550/SM8650): `UniXNU/NativeMetal` direct KGSL `0x4147` backend inside `ikernel` (`ikernel-gpu-engine=nativemetal`, falls back to `reims` when unsupported or absent; host-tested only) |

The driver service must not depend on a running XNU, guest vCPUs, or hosted
guest memory. Start with small, typed control messages and explicit resource
ownership. Keep privileged handles in the hardware service. Pass only
necessary bounded data or explicitly authorized buffer handles, not an arbitrary
syscall, device ioctl, or address-space proxy. Keep large buffers off the
control channel and preserve their lifetime through fence completion.
