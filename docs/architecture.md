# Architecture

OneiOS runs an iOS session on an Android device. The Android manager selects a runtime
and prepares the return path. The engine handles iOS system calls. The hardware backend
connects the guest to the phone. Diagnose those choices separately.

[Choose an engine](#engine-selection) · [Find a component](#the-parts) ·
[Follow a session](#a-session-step-by-step) · [Check a device](porting.md)

## Engine selection

The [session switch](../runtime/scripts/oneios_switch.sh) reads the app selection and
`xnuhost.conf`. Preserve explicit settings when testing an existing installation.

| Configuration | Engine |
| --- | --- |
| Automatic device profile | Requires iKernel and hardware Metal. An incompatible selection stops startup. |
| Explicit choice on a supported profile | Use the selected engine. Gunyah requires explicit selection. |
| No choice, image `20F66` or no executable `bin/ikernel` | Hosted XNU |
| Other profiles with an executable `bin/ikernel` and no choice | Native iKernel |

Hosted XNU routes guest calls to XNU running in a Linux process. Native iKernel translates
Darwin calls in Linux processes. Both use the [Rust host](../runtime/RUST.md) for session management.

## The parts

| Responsibility | Implementation | Read next |
| --- | --- | --- |
| Select a profile and prepare a session | Android manager and `runtime/scripts/` | [Session contract](../oneos/interface.md) |
| Supervise guest processes | `runtime/xnuhost/` | [Boot guide](booter.md) |
| Translate native system calls | `runtime/ikernel/` | [Native runtime](native-runtime.md) |
| Build and load hosted XNU | `kernel/`, `kernel/prelink/`, `runtime/loader/` | [Hosted kernel](../kernel/README.md) |
| Prepare guest files and services | `profiles/`, `userland/` | [Image format](image-format.md) and [guest services](userland.md) |
| Present frames | `runtime/ikernel-gpuhost/` or the hosted GPU path | [Graphics](gpu.md) and [display](../runtime/display/README.md) |
| Exchange input, audio and sensor data | `runtime/bridges/`, `drivers/` | [Hardware](hardware.md) |
| Connect cellular services | `runtime/bridges/baseband/` and native guest services | [Cellular](cellular.md) |
| Build and package artifacts | `tools/oneios-tool/` | [CLI](../tools/oneios-tool/README.md) and [releases](releases.md) |

## The runtime's code

The [Rust workspace](../runtime/RUST.md) contains the host, loader and bridges. The
[hosted machine model](booter-machine.md) supplies virtual CPUs, timers, interrupts and
virtio devices to XNU. Native iKernel instead uses [process supervision](native-supervision.md).

The native build comes from the selected root's SystemVersion. The hosted manifest
identifies the hosted image only. Check [storage and passcode state](native-storage.md)
for a native root. For app install policy see [optional setup](jailbreak.md) and the
[installer inbox](guest-apps.md#install-user-apps). External receiver input follows the
[CarPlay touch path](carplay.md#receiver-touch).

## The backend layer: samsung, treble and auto

Each hardware bridge has two forms of its Linux or Android side, chosen at start by the setting `hw-backend`
(`samsung`, the default, `treble`, or `auto`) and, per bridge, `hw-backend-<bridge>` (`docs/booter.md` 1,
[treble.md](treble.md)):

- **samsung**: today's paths on the Galaxy S24 Ultra (Samsung's nodes and device names), unchanged;
- **treble**: the vendor-neutral interfaces of any Treble/GSI phone: VINTF manifest discovery (`hw/treble.rs`), the
  stable AIDL HALs through servicemanager (health, thermal, vibrator, camera provider instances), evdev found by its
  capabilities, named-path backlight/LED/DRM/GPU/Wi-Fi probing, and multi-SoC thermal/power_supply classifiers;
- **auto**: resolves to `samsung` on known/Samsung hosts and `treble` on non-Samsung Project Treble / GSI devices
  (`hw::treble::resolve_auto_backend`); when unset, the default remains `samsung`.

The choice lives in one place, `onebridges::hw` (`runtime/bridges/hw/hw_backend.rs`, pure, `hw/treble.rs`, and
`hw/hw_log.rs`), which xnuhost's `config.rs` fills and its session (`session/bridges.rs`) hands to the bridges
(`hw::hw_configure`) before any opens. Each bridge asks it once at open (`hw::select`: one log line with the backend
and why) and builds its samsung or treble source behind the same API, so the bridge device, the drivers and iOS do not
know which one runs. A treble interface that is missing is one line (`hw::missing`); the bridge then stays off, or with
`hw-backend-fallback=1` uses its fallback form. Touch and the side keys have one lookup for both (evdev by capabilities,
never grabbed). The audit table of every path, and each bridge's status: [hardware.md](hardware.md) 7e; full Project
Treble / GSI design and capability probe (`bridgectl treble`): [treble.md](treble.md).

## The host device table: one tree, many phones

Which phone xnuhost runs on is found at its start, not built in: `runtime/bridges/hw/host_device.rs` reads the
properties `ro.product.model`, `ro.product.device`, `ro.board.platform`, `ro.soc.model`, `ro.soc.manufacturer` (and as
fallbacks soc0's `machine` and the device tree's `compatible`) and matches them against one compiled-in table of known
hosts: the Galaxy S24 Ultra (the home device, every `SM-S928*` model number: B, U, U1, W, N, 0; no defaults of its own:
today's behaviour), S25 Ultra, S25, S26 Ultra, A56 and
A55. An entry holds only settings that already exist as options (an xnuhost setting `config.rs` merges as a device
default, or an environment variable a bridge reads), and goes under every explicit setting: the command line > the
image set's `xnuhost.conf` > the table > the built-in default. `host-device=NAME` forces an entry, `host-device=none`
turns detection off. With a complete, unmatched Android model and codename, the runtime generates an untested
profile in memory for the session. It picks the vendor backend, reads the panel and GPU nodes and requires
iKernel, DRM and a hardware Metal device. Only incomplete identities reach the chipset fallback.
The trial creates no host row or Android ROM profile. xnuhost logs one `host: ...` line at its start (the
entry, the property that matched, each default taken or not); the bridges' ctl tools and `oneios-tool phone status`
use the same table (oneios-tool's copy, `crates/oneios-phone/src/host.rs`, is checked against the bridges' by a test). A new phone is a new table row plus its
record, never a fork: [hardware.md](hardware.md) 7h has the table, what is marked unverified per phone, and the tests.
The `takeover` flag records whether takeover was tested. The switch checks
`xnuhost --host-info` before it stops anything and warns for untested phones.

## Session mode and display ownership

`session-mode` controls Android resources and display ownership. `engine` controls how
guest calls execute. A hosted session and the hosted XNU engine are different choices.
Native iKernel uses takeover. Check the app selection and the active
[switch script](../runtime/scripts/oneios_switch.sh) for the device-specific path.
Both modes require recovery to remain available. See the [startup contract](../oneos/startup.md).

## Native session supervision

Native iPhone sessions reuse the owner's enabled [SAPD kit](sapd.md#native-ikernel).
The packaged CLI prepares its payload and a session copy of the launchd cache. xnuhost mounts
both read-only, launchd supervises the guest service, and iKernel selects the catalog clients.
The service and mounts share the lifetime of the native session.

Selecting `engine=ikernel` (or `xnuhost --mode ikernel`)
switches `xnuhost` into a session supervisor and MIT driver bridge for the separate GPL `ikernel` and `ikernel-gpuhost`
executables ([booter.md](booter.md) 2.10, [native-runtime.md](native-runtime.md)):

- **No XNU or RAM block:** no vCPUs, no virtio devices, no guest RAM allocation, no prefault or `mlock`, no `memory.max`,
  and no OneiOS CPU/GPU frequency caps. `xnuhost` widens its affinity to every online CPU before spawning children so
  iOS inherits all cores and allocates Linux RAM on demand, while the OneOS switch keeps `ram-session-reserve` for the
  way back.
- **Bounded realtime:** children receive `RLIMIT_RTPRIO=40`, `RLIMIT_RTTIME` (200 ms soft / 1 s hard), `RLIMIT_NICE=-8`,
  and drop `CAP_SYS_NICE`; Linux kernel RT throttling (`sched_rt_runtime_us`) is left enabled and never written. `xnuhost`'s
  main return-guard thread runs at `SCHED_FIFO` 50 (`SCHED_RESET_ON_FORK`) when granted so stop signals always preempt
  guest realtime threads (`ikernel-realtime=0` disables the RT band).
- **Hardware adapters:** `xnuhost` owns the DRM panel (`display::init`) and OneiOS hardware bridges: `IDFB` fallback
  frames converted in parallel on a persistent strip pool, `IDPW` panel power wired to `onebridges::brightness`, touch
  and side keys (evdev without `EVIOCGRAB`, power key wakes the touch IC), motion sensors (`onebridges::sensors`),
  battery (`onebridges::battery` -> `IDBT`), torch (`IDTR`/`IDTS` -> `bin/oneios-camera`), and audio/volume (`IDAU` +
  frame-aligned PCM -> `bin/oneios-audio`, scaled by `IDVL`).
- **Native camera:** V54 uses the Android lens inventory to populate the camera profile.
  The guest ISP keeps one active rear source while `xnuhost` switches physical cameras.
  The HAL helper reads inline and shared-queue capture results for focus, exposure and shutter timing.
  For a calibrated RAW16 still, the guest ISP presents unmodified Bayer data
  to [Core Image](userland.md#native-sensor-still-processing) in an in-memory DNG.
  Preview, stills, control requests and optional sensor feedback share
  [the native camera socket](booter.md#native-camera-stream-changes).
- **Zero-copy DMA-BUF scanout:** before starting `ikernel-gpuhost`, `xnuhost` listens on `@oneios-scanout`
  (`AF_UNIX`, `SOCK_SEQPACKET`, 64-byte packets + `SCM_RIGHTS`; [PROTOCOL.md](../runtime/ikernel-gpuhost/PROTOCOL.md)).
  Each gralloc buffer is imported once (`PRIME_FD_TO_HANDLE` + `ADDFB2` with modifier, cached by buffer id) and flipped
  via non-blocking atomic KMS carrying plane `IN_FENCE_FD` and CRTC/connector out-fence (`RELEASED` carries the
  replacing commit's out-fence). No pixel is read, written, or copied on the CPU.
- **Teardown:** `xnuhost` sets `PR_SET_CHILD_SUBREAPER` and `PR_SET_PDEATHSIG(SIGKILL)` on children; on stop or
  `launchd` exit it notifies `READY` without `SHOWING`, releases held scanout frames, restores the dumb framebuffer and
  destroys imported framebuffers, stops bridges, kills and reaps every descendant, and releases DRM master.

## A session, step by step

1. **Verify the installation.** A normal boot uses the selected runtime and guest data.
   [Staging](../oneos/staging.md) is a separate step for installation or an explicit update.
2. **Arm recovery.** The watcher, volume-key readers and wakelock start before Android services stop.
3. **Hand over the hardware.** The switch applies the selected session policy. The Linux
   kernel continues running. The [USB watcher](../oneos/recovery.md#6a-usb-and-adb-during-a-session)
   handles ADB while Android services are unavailable.
4. **Launch the guest.** The supervisor runs in a private mount namespace and cgroup.
   Hosted XNU loads `kernel.kc` into locked memory. Native sessions start the GPU host and
   iKernel. Verify launch, first frame and responsive input separately.
5. **Return to Android.** Hold both volume keys for three seconds or request a return.
   The supervisor shuts down and restores the display, framework and USB state.
   A failed recovery check can restart the phone. See [return checks](../oneos/recovery.md#6-stop-and-return).

## Hosted execution costs

On the S24 Ultra, guest instructions run on the phone's CPU. Hosted XNU incurs a round trip
for each trapped syscall or Mach call. The hosted kernel also adapts 16 KiB code signatures
to 4 KiB pages during startup. See the [measured costs](booter-measurements.md) before
comparing results from different engines.

## Platform limits

- The optional [native VM](gunyah.md) is a separate path for compatible hosts.

- Data protection relies on One UI's protection of the store file. The default software keystore has publicly
  derivable keys. The optional [KeyMint bridge](keystore-tee.md) lets Android's TEE wrap new keys and preserves
  software reads of legacy entries. Guest passcode behavior depends on the engine. See [native passcode state](native-storage.md#native-iphone-passcode-state).
- Not Apple's kernel binary: XNU is built from Apple's open source; only Apple's kexts and userland are Apple's,
  taken from the owner's own IPSW download and never redistributed.

## Native memory and CPU accounting

For private read-write anonymous memory iKernel caches up to 64 recent ranges per process.
The BSD mmap path supplies mach_vm_region and the Mach allocation path supplies VM_SHARE.
Mapping replacement, protection changes, fork and exec discard notes. Overlapping memory entries
and cache misses use the normal host map walk. This targets allocation overhead in rendering workloads
([iDroid #3738](https://github.com/tiann/iDroid/pull/3738), [#3773](https://github.com/tiann/iDroid/pull/3773)).
Host-tested only.

iKernel answers host_processor_info with per-CPU basic information and load
ticks. It uses /proc/stat where available. The per-thread cpuidle fallback
starts a new baseline after fork and credits frozen low-frequency idle
intervals until the kernel reports the corresponding sleep on wake. It
does not change thread affinity to wake cores for measurement.
