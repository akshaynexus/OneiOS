# Native runtime validation records

[Native iKernel runtime](native-runtime.md)

- [Earlier standalone `runtime/native/` crates](#earlier-standalone-runtimenative-crates)
- [Validation status](#validation-status)
- [Maintainer handoff](#maintainer-handoff)
- [December 13 baseline](#december-13-baseline)
- [What ikernel uses on the S24 Ultra](#what-ikernel-uses-on-the-s24-ultra)

## Earlier standalone `runtime/native/` crates

`runtime/native/bridge` (`ONRT` wire v1), `runtime/native/memory`, and `runtime/native/display` remain in the tree as
the earlier standalone protocol/policy crates written before `xnuhost --mode ikernel` was wired directly into `xnuhost`.

## Validation status

- `xnuhost --mode ikernel` host tests (`cargo test -p xnuhost --lib ikernel`, 53 tests; `scanout`, 10 tests; `config`,
  57 tests): codecs, settings/command line, CPU affinity, realtime limits/throttling, child supervision/subreaper/teardown,
  strip pool, panel link, touch/keys, motion sensors, unixlink inotify+flock, battery/torch/audio/volume/haptics/camera/KGSL
  boost adapters, and zero-copy scanout link (`HELLO`/`READY`, `BUFFER`/`FRAME`/`RELEASED`, `FORGET`, mailbox on `EBUSY`,
  Qualcomm `input_fence` / `XB24` import, protocol errors, reconnect, `socketpair` + `SCM_RIGHTS`).
- `ikernel-gpuhost` (48 tests: 44 lib + 4 bin), `ikernel` (host unit suite), `oneios-fwprep` (78 tests), and
  `oneios-phone` (106 tests) all pass; `cargo fmt --all --check` passes on `runtime/` and `tools/oneios-tool/`.
- **Phone-verified on Galaxy S24 Ultra (`SM-S928B`, Adreno 750) — Boots #12-#14 (2026-12-13, iOS 27.2.1 `24B156`, `iPhone18,2` / `V54AP`):**
  - `xnuhost --mode ikernel` boots `launchd`, `backboardd`, `SpringBoard`, and user apps (`Camera`, `MapKit`, `WebKit`,
    widgets, posters) end-to-end on Turnip Vulkan (`reims-vgpu` + `metal2vulkan` + `DisplayLinks.inc`) with zero-copy
    KMS scanout (`input_fence` acquire fences + opaque `XB24` primary FB, fixing the top-of-screen flashing artifact),
    `0 ms` p50/mean GPU completion delivery latency, `0` dropped frames, `0` CPU `IDFB` fallbacks, ~3.7 ms GPU frame time,
    ~30.3% of 1 core total session CPU, and 31-34 C case temperature.
  - Native audio (`iDroidAudio.driver` over AAudio MMAP exclusive, `IDVL` volume), Taptic haptics (`haptic.sock` ->
    CS40L26A LRA `/dev/input/event5`), touch, motion sensors, and safe return to One UI (`Enforcing` restored) verified live.
  - Remaining work before cutover: Wi-Fi / Cellular / DNS takeover uplink (`dev.idroid.dns` in `launchd.plist`), universal
    Android camera provider (`V54` `AVCaptureSession.plist` path in `ISP.mediacapture`), Bluetooth / AirDrop / S Pen /
    thermal bridge parity, and lifting the 53-59 FPS release-fence/3-buffer ceiling to 120 FPS.
- **Boot #22 on Galaxy S24 Ultra (`SM-S928B`, 2026-12-14, iOS 27.2.1 `24B156`, app versionCode 302)** used the
  [integrated native runtime](https://github.com/akshaynexus/OneiOS/commit/8f6154f2) with a temporary
  `ikernel-realtime=0` override. The first content frame arrived 11 seconds after xnuhost started. The
  `cycle` command held the session for 20 seconds and restored One UI in place with SELinux enforcing
  70 seconds after return was requested. Phone status then reported `session: none`. The override was removed.
  - KMS set 1440×3120 at 120 Hz. The first Vulkan frame arrived through DMA-BUF scanout with acquire and
    release fences. The startup sample delivered 65 frames in 1.02 seconds with zero drops and zero waits
    for release. This run did not measure sustained animation FPS, app launch latency, or input latency.
  - The runtime reported eight CPUs, uncapped CPU and GPU policy, and on-demand RAM with no session
    memory cap, no locking, and a 1792 MiB return reserve. The device lacked a cgroup swap control.
    Takeover set system swappiness to zero and restored 130 on return. The 30-second host sample recorded
    zero swap-out, 26.4 °C case and 44.4 °C SoC. CPU7 averaged 1318 of 3398 MHz at 20% utilization over
    that startup sample.
  - Camera controls and lenses, lock-screen clock, and Safari playback were outside this boot test.
    The codec bridge advertised H.264 and HEVC encode and an empty decode list.
  - The same candidate passed 205 ikernel, 194 xnuhost native bridge, and 15 brightness host tests.
    Android runtime packaging passed 15 dynamic ELF and 12 static binary checks.
  - A longer hands-on run displayed the Apple logo after the first-frame marker. Scanout completed 91 flips
    with zero drops or busy commits. The last GPU snapshot showed drained BackBoard and SpringBoard queues.
    CommCenter repeatedly dereferenced a null PDP helper before its first QMUX call. The link between that
    crash and the screen stall remains unverified. One UI returned in place with SELinux enforcing.
- **Boot #23 on the same S24 Ultra** changed only the iKernel executable, with the
  [AppleIPAppender startup fix](https://github.com/akshaynexus/OneiOS/commit/9e268b6b). The PDP helper
  opened its user client and the modem bridge logged a guest connection after `PowerOnModem`. The first
  87 seconds from xnuhost startup contained zero CommCenter faults. Scanout continued past the previous
  91-flip stall. The complete capture contains two consecutive 10-second windows with 1,201 flips
  each and no recorded drops. During the first, a periodic reading showed 70.2 °C SoC, 44.3 °C case,
  and 415% host CPU across eight cores. Other parts of the session reached 97.7 °C SoC and 46.3 °C
  case, and several present calls exceeded 50 ms without a KMS drop in the same samples. The updated
  executable passed 206 iKernel host tests and built
  for Android ARM64. The owner confirmed the iOS screen, the Lock Screen clock, and telemetry in the
  OneiOS app. Hands-on testing also showed display flashes, a lock-button crash in SpringBoard and
  backboardd, a cellular error, and a rear-camera regression.
- This test predates the current [engine selection rules](architecture.md#engine-selection).

Boot 23 exercised the native Bluetooth controller with BLE advertisements, speaker PCM, haptic
effects, gyroscope readings and both landscape orientations. Native Wi-Fi association and DHCP
were also recorded in Boot 21. The Boot 23 S Pen reader and digitizer registered, with no sample
in the capture. Bluetooth audio, pen pressure/hover on the updated build, and iPhone AirDrop
transfers remain unverified. Native AWDL has host-tested Apple80211 control, an IO80211 AirLink
event ring and a separate IPv6 link-local packet path over Wonder. See [native AWDL](hardware.md#native-ikernel-awdl).

iKernel translates terminal settings through Linux's `termios2` ioctls so Darwin applications
can retain separate input and output baud rates across supported libc versions.

The native VideoToolbox bridge accepts packed BGRA compositor frames for 8-bit streaming encode.
It converts the visible area to video-range NV12 on the existing parallel workers and locks the
surface only when the worker needs pixels. A host H.264 round trip verifies the NV12 input and
guest reply. AirPlay mirroring still needs a compatible receiver test.

On decode, iKernel copies the luma and chroma planes into the guest IOSurface
in a single dispatch to its persistent workers. Each tightly packed strip
uses a bulk copy. Padded rows retain their original stride. The host tests
cover odd heights, gaps between planes and rejection of overlapping planes.

### iDroid backports

The [second pass](port-handoff/idroid-next.md) covers kqueue teardown, socket
readiness, VM and memory accounting, Mach semaphore and process exit ordering,
workgroup sizes, one-time initialization, IOSurface values and GPU transport.
Run `oneios-tool phone ikernel backportcheck` with the takeover root stopped.

The [December 20 update](port-handoff/idroid-225b97ce.md) moves the reference to `60710777`.
It ports 30 kernel changes, rebases the GPU patches and keeps the speaker at 16-bit PCM.
The [December 18 update](port-handoff/idroid-ab9709aa.md) moved it to `ab9709aa`, with eight
kernel fixes. Neither ran on a phone yet.

The [December 15 review](port-handoff/idroid-c5efe1f5.md) covers the update to
`c5efe1f5`, the named-semaphore and Mach handle fixes verified on the S24 Ultra,
and the original queue, memory and scheduling findings. See also the
[guest helper changes](port-handoff/idroid-guest-c5efe1f5.md).

The [December 14 review](port-handoff/idroid-60c27551.md) covers 215 upstream commits
through `73f15079`, including the earlier baseline-to-pin range. Selected Rust changes
cover Mach thread identity, IOKit registration, CoreVideo row alignment and
[socket and semaphore lifetimes](port-handoff/safari-boot47.md).

Boot 48 on SM-S928B reached the first 1440×3120 Vulkan flip with a release fence
and reported a 256-byte CoreVideo default. It included the semaphore fix.
The later event-right and workqueue identity changes have host coverage only.
See the [rear preview failure](userland.md#v54-rear-camera-on-boot-48) and
[Wi-Fi and peer discovery notes](airdrop.md).

The native runtime carries selected changes from
[the upstream comparison through 72f59f75](https://github.com/tiann/iDroid/compare/3bf37771725bf09e4e95c1e4a2e5e5575ac6e889...72f59f7502cefc6462147c0cd76b5abd9d09c43e).
These include the wallpaper asset policy (#1048), negative DNS answers (#1051), linear lossless
surfaces (#1050), Metal threadgroup limits (#1132), frame thread selection (#1176), early GPU
context release (#1188), padded texture synchronization (#1194), ten-bit YCbCr surface rendering
(#1310), recording event listeners (#1326), and the socket unit and static host-info portions of
#1362. The newer changes passed
host tests or Android builds and still need on-phone validation. iDroid's Android
SurfaceFlinger pacing does not apply to the native KMS display path.

## Maintainer handoff

The memory and display crates under `runtime/native/` are standalone. The
memory crate computes cgroup limits, checks the no-swap policy,
and requests return when recovery headroom is lost. The display crate
distinguishes confirmed presentation from ignored completion events and
only retires a buffer after confirmed replacement. Live cgroup and DRM
integration remain open.

## December 13 baseline

The `runtime/ikernel`, `runtime/ikernel-gpuhost`, `runtime/xnuhost` (`--mode
ikernel`), `tools/oneios-tool/crates/oneios-fwprep`, and `app/` (`oneios`
branch) implementations were host-tested, cross-compiled for
`aarch64-linux-android` at upstream iDroid `3bf37771`, and phone-booted to
SpringBoard on **iOS 27.2.1 (`24B156`, `iPhone18,2`)** on the S24 Ultra
(`SM-S928B`).

The Rust port lives in `runtime/ikernel`, `runtime/ikernel-gpuhost`, and
`tools/oneios-tool/crates/oneios-fwprep` (GPL-3.0-or-later). See the
[December 15 review](port-handoff/idroid-c5efe1f5.md) for subsequent changes. MIT
`xnuhost` (`runtime/xnuhost/src/ikernel_host/`) owns the supervisor, uncapped
CPU/GPU/RAM resource handoff, bounded realtime policy, hardware adapters, and
zero-copy `@oneios-scanout` KMS receiver. The C++ reference remains available
via `oneios-tool build ikernel ref` for differential tests.

| Workstream | Current state | Next phone gate |
|---|---|---|
| `runtime/ikernel` | All 32 modules ported 1:1 from `3bf37771` plus native `IO80211Interface` Wi-Fi (`bsd_if`/`bsd_net`/`iokit`), iOS 27 Bluetooth Skywalk (`com.apple.uart.sk.bluetooth` + `os_channel` `510..=514`, `bt.rs`), `IOMobileFramebufferShim` type-5 120 Hz VSync (`iokit.rs`), `WakeBatch` coalescing (`ipc.rs`), and `uclamp` readback (`proc.rs`); 117/117 tests; phone-booted through Boot #17 on `iPhone18,2` (`24B156`) | Verify `backboardd` 24B156 VSync registration path, host-side `uclamp` (avoiding `EPERM`), and Bluetooth post-`0x1001` init |
| `runtime/ikernel-gpuhost` | Full 1:1 port of `gpu/host` + 6-buffer `@oneios-scanout` zero-copy DMA-BUF/UBWC sender + 15 patches (`mesa`, `metal2vulkan`, `reims-vgpu` `0003`-`0006` for KMS `120000 mHz` refresh, lock-free producer wakeup, compositor priority, and Mercury poster CB pacing) + non-Adreno Turnip fallback (`#279`); 55/55 tests; phone-verified Boot #17 (`reims: screen refresh=120000 mHz source=kms-ready`, `0 ms` p50 delivery, `0` drops, `0` EBUSY) | Sustained 110-120 FPS once `backboardd` VSync pacing activates |
| `xnuhost` bridge & switch | Supervisor, all 8 CPUs, 100% on-demand RAM, `session::guest_frame(true)` ready signaling (fixes 600 s watcher timeout), `prev(sde_output_fence)` 1-VBlank KMS release + dual-plane UBWC `TEST_ONLY` + lock/unlock blank retire guard, takeover Wi-Fi active nl80211 scan-first join (`0.92 s` on Boot #17, `TABLE_IKERNEL=208`, `tcp_tuned=yes`) + Cellular `rmnet_data*` failover, Bluetooth HAL 1.1 server + WCN785x diag-ACL filter, persistent Camera helper + Qualcomm sysfs `led:switch_N` torch (`#248`), S Pen, thermal/ALS, audio, CS40L26A haptics, KGSL 903 MHz boost, and 120 FPS rollback switches (`options.rs`/`run.rs`); 91/91 `ikernel` + 18/18 `scanout` tests; phone-verified Boot #17 | Wi-Fi throughput bench (300-400 Mbps) + live Camera & S Pen user validation |
| `oneios-fwprep` & `oneios-tool` | `oneios-fwprep` V54 camera/registry/data/cache/Wi-Fi/BT parity (81/81 tests); `oneios-phone` `ikernel update`, `sync-v54`, `diag`, `bench` (107/107 tests); `build_ikernel_gpu` (`DisplayLinks.inc` + `reims-vgpu` `0003`-`0006` patches, 101/101 tests) and `build_ikernel_guest` (dynamic V54 `ISP.mediacapture` + `iDroidAudio.driver`) | Package & release lane verification |
| Phone acceptance | Boot #17 live on **iOS 27.2.1 (`24B156`, `iPhone18,2`)** on S24 Ultra (`SM-S928B`): `guest ready: first frame` written, Wi-Fi connected in `0.92 s` (`KERALAVISON_TP`, `192.168.1.103/24`), `reims` `120000 mHz`, `29.3-30.4 C` case / `37.1-45.9 C` SoC, zero drops/EBUSY | Break `backboardd` guest 60 Hz pacing -> 110-120 FPS, finish BT post-`0x1001` init, matched hosted vs `ikernel` A/B |

The first phone milestone is a supervised `launchd` and SpringBoard boot on
**iOS 27.2.1 (`24B156`)**. Keep hosted XNU available through phone validation
and obtain the owner's approval before cutover.

## What ikernel uses on the S24 Ultra

This assessment follows the earlier iDroid `3bf37771` implementation and the
OneiOS takeover contract. iDroid's upstream tested firmware differs from our
target iPhone18,2 **iOS 27.2.1 (`24B156`)** image on SM-S928B (Adreno 750).
The comparisons below describe implementation paths.

| Resource | What the C++ reference does | What OneiOS must port or retain |
|---|---|---|
| CPU | `loader.cpp`, `proc.cpp` and `threads.cpp` run firmware code in Linux processes and threads. `trap.cpp` and `entry.S` dispatch Darwin calls. | Use Linux scheduling with all eight cores available in the session. Finish process creation, thread state, TLS, signal delivery, workqueues and call dispatch. Reuse OneiOS thermal and recovery policy. Measure CPU busy time, run-queue wait, clocks and syscall time at the same temperatures. |
| Memory | `vm.cpp`, `memobj.cpp` and `shm.cpp` use host mappings, shared file-backed pages and a memfd arena. The 8 GiB arena is virtual and commits pages on access. The 96 GiB guest ceiling is an address-space boundary. | Use native faults and shared cache pages, port guest VM semantics, and size the cgroup from current memory and ancestor limits. Keep the configured One UI reserve and zero-swap policy. Account for the GPU service and shared buffers, prefault and lock wired pages, and add jetsam before relying on memory pressure in a live session. |
| GPU | The iOS Metal bundle sends requests through `kernel/gpu.cpp` and `gpu_link.h` to a separate `gpu-host`. metal2vulkan runs Vulkan on the Android GPU. | Reuse the shipping Metal capabilities and evaluate the existing Vulkan backend on Adreno 750. Use the reference's GPU service as the initial comparison path. Treat per-process Turnip/KGSL as a follow-on design requiring driver, accounting and isolation validation. Measure GPU submissions, fence timing and memory use. |
| Display | `kernel/display_link.h` hands AHardwareBuffers to an Android layer with acquire and release fences. | Preserve the OneiOS DRM takeover. Export, import and test the actual IOSurface's format, pitch, modifier and fences. Retire buffers only after a confirmed replacement or disable. Keep the existing safe copy path available while measuring confirmed KMS flips and copy bytes. |
| Wi-Fi and other hardware | `bsd_net.cpp` uses Android sockets. `bsd_if.cpp` exposes `en0` from Android network data. The Android app supplies panel and device services via `hostlink.cpp`. | Port Darwin sockets, interface addresses, routing, DNS and poll semantics. Keep the existing Wi-Fi bridge for wifid control and AWDL. Reuse OneiOS hardware bridges and add the IOKit service contracts for the guest daemons. Validate every service against the existing phone baseline. |

OneOS starts its Android GSI in a private mount namespace, pivots to the
guest root, and execs the guest zygote on the running Samsung kernel.
The GSI gets Linux process scheduling and Linux memory directly. It uses
the vendor graphics driver through Android's existing hardware stack.
The GSI launch path has no guest RAM image or vCPUs.

In the recorded hosted session the phone reported 11,084 MiB of Linux
MemTotal. Xnuhost held 5,120 MiB after deducting the configured 2,048 MiB
recovery reserve and hosted runtime allowances. The native design removes
the hosted vCPU and guest-physical mapping overhead. It uses all eight
cores subject to existing thermal controls. Native iOS processes use Linux
mappings as the GSI does. The native session sets its no-swap policy through
the child cgroup and lets Linux allocate and reclaim pages normally.
Maximum mode permits the largest usable budget after measured host needs
and return headroom, without preallocating RAM or setting a protected
minimum. Live cgroup and guest VM integration remain open.

Retiring hosted XNU requires equivalent guest behavior as well as faster call
and memory paths. Boot the latest supported **iOS 27.2.1 (`24B156`)** image to
launchd and SpringBoard, compare daemon and app lifecycle behavior, validate
the hardware services and display, and verify return to One UI after both a
normal stop and an engine failure.
The final matched run measures sustained native-resolution KMS presentations,
touch-to-frame latency, app launch and close timing, swap, CPU and GPU time,
Wi-Fi throughput and thermal behavior before requesting a default change.

### Boot 35 display startup verification

On the S24 Ultra the first Chrono child logged `chronod startup: BackBoard swaps ready`
at 319894.127. No Chrono abort followed during the first lock and wake. The AOD
request lasted 38.998 seconds and the active display controller then measured 119.8 FPS.
The two locked samples had an unchanged frame retirement timestamp and zero new
frames. Physical self-refresh remains unmeasured.

### Native clock and child notifications (2026-12-15)

The 24 MHz guest clock scales 19.2 MHz counters by 5/4 and 38.4 MHz
counters by 5/8 with shifts and adds. The quotient remains rounded down
even across the high end of the 64-bit counter. Other counter frequencies
retain the general conversion. The host test compares both fast paths
with wide arithmetic at small values and near overflow.

On signal delivery and sigsuspend, the child-reap flags are read before
attempting a destructive exchange. A thread only claims a pending request
when the exchange succeeds. This avoids writing shared cache lines on the
common empty path. Child exit notification and waitpid semantics are unchanged.

### errno across host signals (2026-12-25)

The host signal handler (`idroid_signal_dispatch`) now puts the interrupted code's
`errno` back when it returns. System calls are emulated inside the SIGSYS handler,
and the handler's fault paths (`vm::write_held`, `memobj::on_remote_fault`) wait on
futexes that leave ETIMEDOUT or EAGAIN behind. A fault that landed between a host
`stat` and its `errno` read could turn a missing file's ENOENT into EAGAIN.
Safari's libc++ `std::filesystem` throws on that and aborts (#495, tracker report 79:
`posix_stat ... Resource temporarily unavailable` for a missing LinguisticData asset bundle).
`do_stat` also takes `errno` right after the host call, before the device
stand-ins make system calls of their own. Host tests: a SIGSEGV on a held write
keeps the caller's ENOENT (it read ETIMEDOUT without the fix), and `stat` of the
missing asset path answers ENOENT. Not yet phone-booted.

### Region lookups and Mach message storage (2026-12-15)

Memory objects and mach_vm_region now share a single reader for
/proc/self/maps. For a complete chunk, it checks the final mapping and
skips addresses below the query by binary search. Split records use
the original line assembly. Each lookup reads current mappings, including
changes of protection. The region call skips PROT_NONE reservations and
retains the logical copy-on-write permissions. On the Linux host, a
standalone optimized comparison near the end of 4,096 alternating
protection regions measured median 579 µs before and 285 µs after for
the memory-object lookup (nine pairs of 50 lookups). This is a synthetic
host measurement.

The 128-byte message block still fits up to 24 body bytes. A message
without descriptors and 25–128 body bytes now uses one 256-byte block.
One descriptor plus up to 64 body bytes (60 for a 16-byte wire descriptor)
also fits that block. This removes one or two trips through the shared
allocator on both send and retirement. For 25–48 bytes without descriptors
the single allocation uses 64 more bytes while queued. Out-of-line data
keeps its own allocation. Tests cover both successful receives and
too-small receive buffers across these boundaries.

The native framebuffer worker wakes on the transition from an empty
queue to pending work. It releases superseded surfaces outside the lock
and keeps retire signals until the selected swap finishes or times out.
The framebuffer report counts coalesced swaps per window, excluding
power-off flushes. Queue time measures dispatch to dequeue for the
selected swap. Present time measures the synchronous GPU host call.

On devices with the staged GPU driver, BackBoard on 24B156 can submit new
frames without a retire event while the worker is presenting an earlier
frame. Coalescing skips stale presents but leaves the GPU rendering them.
With `ikernel-swap-pacing=1` (default on every staged GPU device, including
SM-S928 and SM-F946; issue #444) the next SwapBegin waits when the queue
contains only unfenced surfaces. The worker wakes the producer at
dequeue, before it starts the next present. The wait releases the
queue lock. Normally the timeout is two refresh periods (16.67 ms at
120 Hz). With two or more pending or a previous GPU present longer
than two periods, repeated short timeouts would let the producer
overwrite a surface still in use. The timeout then allows three times
the previous present duration, bounded to 100–250 ms.
Two pending frames get the full 250 ms recovery window. These are
deadlines. A dequeue wakes the producer immediately, and a fast present
restores the normal timeout once the backlog clears. Power-off flushes and the
arrival of blank, unresolved or event-bearing records also wake the
producer. SwapEnd remains asynchronous. No refresh rate,
surface hold or fence changes. The per-window `SwapBegin` counters
record how many calls waited and how many timed out. See the
[device measurements](gpu.md#s24-ultra-swap-pacing).
