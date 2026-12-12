# Native iOS runtime: Rust ikernel

## Goal and licensing decision

The target is a Rust implementation of ikernel as the primary iOS runtime.
It replaces the hosted Apple XNU execution core; it does not replace working
OneiOS drivers or the One UI recovery path. During migration, the existing
hosted build remains unchanged. It is removed only after the replacement is
phone-validated with the required hardware features and safe return.

The [iDroid source pin](https://github.com/tiann/iDroid/tree/23408440acd7d2b1155d2ba399cb14f0999a1724)
is maintained as a GPL-3.0 submodule, not vendored source. The upstream C++
runtime is a reference and comparison target, not the deliverable. The
[Rust port fork](https://github.com/akshaynexus/ikernel-oneios) starts at the
same source pin. Move the gitlink to a fork revision only once its Rust
implementation and tests are available. A Rust
translation or other derivative of that implementation belongs in a
separately licensed GPL project and runs as an independent executable.
The MIT OneiOS tree contains its own driver code, supervision, and the bridge
protocol; it does not link iDroid or the derivative into an MIT executable.
A submodule or a process boundary alone does not settle distribution terms.
Before distributing a combined build, verify the licensing arrangement and
provide the applicable corresponding source, notices, and build materials.

The reference checkout is explicit: `git submodule update --init --checkout -- external/ikernel-oneios`.
Ordinary hosted builds do not need it. This change does not build, install,
boot, or ship the submodule, or change the default runtime.

## Code ownership after cutover

| Component | Owner |
|---|---|
| iOS process loading, Darwin ABI, Mach services, VM and threads | The separate Rust ikernel |
| Device-specific Android HAL and hardware access | Existing Rust code in `runtime/bridges/` and the hardware-facing pieces extracted from `xnuhost` |
| Session supervision, thermal guards and recovery to One UI | OneiOS, preserving `oneos/interface.md` |
| GPU command processing and display | Reuse Metal/Turnip and OneiOS's hardware path where compatible; verify ownership and synchronization before enabling direct scanout |

The driver service must not depend on a running XNU, guest vCPUs, or hosted
guest memory. Start with small, typed control messages and explicit resource
ownership. Keep privileged handles in the hardware service. Pass only
necessary bounded data or explicitly authorized buffer handles, not an arbitrary
syscall, device ioctl, or address-space proxy. Keep large buffers off the
control channel and preserve their lifetime through fence completion.

## First deliverable and cutover gates

1. Pin the upstream source and record this boundary. This commit is that
   step; there is no native launch command yet.
2. Give the Rust runtime a supervised, fail-closed startup with a versioned
   bridge handshake, then boot the authorized 24A446 image to `launchd` on
   the designated S24 Ultra. No capability or existing security policy is
   silently disabled to make a boot succeed. Use OneiOS's Rust CLI for build
   and staging once there is a real executable to build.
3. Reuse bridges individually. Prove readiness, guest failure cleanup, fixed
   memory without swap, and the existing return to One UI before adding the
   next hardware capability. Validate permission and resource boundaries
   before giving the native backend access to real devices.
4. Compare hosted and Rust runs on the same hardware, image, resolution,
   refresh rate, workload, charging state, and matched temperatures. Count
   confirmed KMS flips, input response, app open and close timings, case and
   SoC temperatures, and resource pressure. Use the supplied 120 FPS and
   Wi-Fi targets as acceptance goals, not promises. Prove safe return both
   normally and after a runtime failure. Remove the hosted execution core
   only after the native runtime meets the cutover criteria; retain the
   hardware support code. Do not flip an existing device profile untested.

## Existing phone baseline

These are confirmed KMS presentations in the S24 Ultra app-cycle workload.
The percentile columns are the worst reported windows, not global percentiles.

| Run | KMS FPS | Worst-window p95 / p99 | Case / SoC peak |
|---|---:|---:|---:|
| ab-perf7-1 | 31.99 | 100.7 / 183.1 ms | 48.6 / 95.3 °C |
| ab-perf7-2 | 32.09 | 117.4 / 199.8 ms | 50.1 / 97.0 °C |
| ab-perf9-1 | 32.90 | 117.4 / 199.7 ms | 47.2 / 94.6 °C |

The `versions:` lines identify OneiOS 0.1.83 and iOS **27.2.1
(24B156)** in all three logs. They are historical references, not a matched
baseline for a native test using **27.0.1 (24A446)**. The draft #274 public A/B
(25.29 and 29.60 FPS) is a different pair with different starting temperatures.
Measure the hosted path on 24A446 under matched conditions before comparing it
with the native boot. No staged image or benchmark threshold changes follow
from these historical numbers.

## Graphics first and the motion bridge

After a confined launchd boot, prioritize backboardd and SpringBoard with
GPU-accelerated composition, touch and display presentation. Compare the
existing Metal capabilities on Adreno 750 and target sustained confirmed
presentations at native 1440×3120 and 120 Hz. Record intervals against the
8.33 ms refresh period, missed refreshes, and the p95 and p99 frame times
during sustained motion. A compositor flush or panel mode alone cannot
establish graphical parity. Bring up other hardware services after this path.

The Qualcomm motion adapter owns the SSC source and drains one latest
sample per channel over a private stream. The GPL engine has a matching
snapshot client. Each frame preserves the physical units and the clock
domain. The host sensor worker stays independent of protocol I/O, and
hosted XNU continues to use its virtio input adapter.

## Supervisor wire boundary

`runtime/native/bridge` owns the OneiOS lifecycle protocol.
Wire version 1 uses a fixed eight-byte frame: `ONRT`,
little-endian protocol version, message byte, and a zero reserved byte.
The engine sends Hello then Ready; the host can request Stop after readiness,
and the engine can report Stopped. Unknown, malformed and out-of-order
messages fail closed. No message opens a file, grants device access, or
signals any process. The Linux and Android supervisor owns the child and
passes a private duplex stream as its file descriptor 0. Startup uses one
deadline and can be cancelled. Shutdown requires both Stopped and successful
child exit by the same deadline. Failure closes the stream, terminates the
child and reaps it. Session namespace setup and descendant cleanup remain
with the OneiOS switch integration.

## Validation status

The upstream gitlink remains the pinned C++ reference. There are 18 host
tests for the lifecycle and child supervisor, three for motion transport,
nine for memory admission and pressure, and three for display layout and
buffer retirement. Android ARM64 compile checks passed. The app and release entry points still
use hosted XNU. Native phone boot, driver parity, performance and recovery
are unverified.

## Maintainer handoff

The memory and display crates under `runtime/native/` are standalone. The
memory crate computes cgroup limits, checks the no-swap policy,
and requests return when recovery headroom is lost. The display crate
distinguishes confirmed presentation from ignored completion events and
only retires a buffer after confirmed replacement. Live cgroup and DRM
integration remain open.

The motion provider and wire format are host-tested. Connection ownership
in the session launcher and iOS-visible motion services remain open.
The separate GPL draft provides offline loading, synthetic mapping tests,
and early Mach IPC code. It does not launch iOS. The next gate is a
protected Android ARM64 runner and a verified `launchd` boot on 24A446;
see the linked drafts for the validation results and remaining parity work.

## Implementation order after takeover

The port lives in the GPL fork's `rust/ikernel`. Its shared ARM64 register ABI
is the contract for the Mach and BSD handlers. Keep the tested loader and Mach
IPC crates as inputs to that work. OneiOS owns the supervisor, the memory
budget, the hardware adapters and the switch. The C++ reference remains
available for differential tests.

| Workstream | Current handoff | Next integration gate |
|---|---|---|
| Guest startup | Checked Mach-O and dyld plans, synthetic mapping tests, commpage payloads, and ARM64 register ABI | Confined Android ARM64 loader with live mappings, shared cache, signature and policy enforcement, then the first `launchd` on 24A446 |
| Mach and BSD | Message layouts, process-local port rights, bounded inline FIFO delivery, and a memfd arena tested between processes | Move queues and port objects into the arena, add cross-process notification, rights transfer and MIG, then implement BSD, VM, threads, signals and kevent for the daemons that launchd starts |
| Supervisor and memory | Direct-child supervision and maximum-capacity no-swap admission | Attach the bootstrap before guest allocation, preserve the measured return reserve, reap descendants and add live jetsam |
| IOKit and hardware | Existing hosted bridges and native raw-motion samples | Publish services over a bounded interface that leaves Android file descriptors with their owning bridge. Start with motion, then verify touch, pen, audio, Wi-Fi, Bluetooth, camera, cellular, haptics, sensors, battery, brightness, thermal, AWDL, keystore and encoder |
| GPU and display | Existing Metal backend and tested native frame ownership model | Carry frame and fence lifetime across the native boundary. Test direct 1440×3120 scanout at 120 Hz using confirmed KMS completions and account for copied bytes |
| Phone acceptance | Historical 24B156 app benchmark | Matched hosted/native 24A446 runs on SM-S928B. Measure launches, frame pacing, case and SoC temperatures, Wi-Fi throughput and a normal and failed guest's return to One UI |

The first phone milestone is a supervised, confined `launchd` process on the
specified image. A successful plan, build, or lifecycle handshake is a host
milestone. Keep hosted XNU available through phone validation and obtain the
owner's approval before cutover.

## What ikernel can use on the S24 Ultra

This assessment follows the pinned iDroid implementation and the OneiOS
takeover contract. iDroid's tested firmware and its listed GPU tests are
different from the target iPhone18,2 24A446 image and the SM-S928B's Adreno 750.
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

Retiring xnuhost requires equivalent guest behavior as well as faster call
and memory paths. Boot the same 24A446 image to launchd, compare daemon and
app lifecycle behavior, validate the hardware services and display, and
verify return to One UI after both a normal stop and an engine failure.
The final matched run measures sustained native-resolution KMS presentations,
touch-to-frame latency, app launch and close timing, swap, CPU and GPU time,
Wi-Fi throughput and thermal behavior before requesting a default change.
