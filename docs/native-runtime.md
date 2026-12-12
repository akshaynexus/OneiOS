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

## First bridge to reuse

Start with Qualcomm motion when the platform supports it. The existing
`runtime/bridges/sensors` collection is independent of XNU; the current
`xnuhost` delivery into virtio input is not. Put the adapter on the driver
service side and use a private, bounded transport with one producer per feed.
Test units, pause and resume, and backpressure. Leave Android's sensor provider
available for data the SSC bridge does not supply; never treat a raw sample as
fused orientation or confuse the sensor clock with the host monotonic clock.
The first boot gate still comes before granting any new hardware access.

## Supervisor wire boundary

`runtime/native/bridge` is a OneiOS-owned prototype library, not a build of
GPL runtime code. Wire version 1 uses a fixed eight-byte frame: `ONRT`,
little-endian protocol version, message byte, and a zero reserved byte.
The engine sends Hello then Ready; the host can request Stop after readiness,
and the engine can report Stopped. Unknown, malformed and out-of-order
messages fail closed. No message opens a file, grants device access, or
signals any process. The eventual supervisor owns the private stream,
startup deadlines, cancellation, and cleanup regardless of the engine's
report. Its endpoint is not wired into switching or any release yet.
The Unix control wrapper applies one absolute deadline per startup or stop
exchange, including partial frames. Failure closes the control channel; a
Stopped reply does not remove the supervisor's duty to reap the child.

## Validation status

The draft records a verified upstream pin and has nine isolated Rust
protocol tests covering encoding, ordering, malformed input, deadlines, socket shutdown and EOF. It does not change the hosted
runtime, app, or release entry points. The Rust ikernel, phone boot, driver
parity, performance and recovery are not yet implemented or validated here.

## Maintainer handoff

The experimental memory and display crates under `runtime/native/` are
preserved prototypes, intentionally outside the runtime workspace. The memory
crate calculates and checks proposed cgroup limits without touching live
cgroups. The display crate validates packed linear buffer descriptors and
tracks pending and active ownership without DRM calls. Both need behavioral
tests before integration, and neither changes the hosted runtime.

The motion path now exposes raw SSC samples and a bounded, nonblocking
handoff queue. Its native provider and wire codec are not implemented.
The separate GPL draft provides offline loading, synthetic mapping tests,
and early Mach IPC code. It does not launch iOS. The next gate is a
protected Android ARM64 runner and a verified `launchd` boot on 24A446;
see the linked drafts for the validation results and remaining parity work.
