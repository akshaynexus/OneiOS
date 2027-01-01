# Process supervision and display

[Native iKernel runtime](native-runtime.md)

### Full resources and bounded realtime

- **Full hardware resources (owner decision 2026-12-12):** before spawning any thread or child, `xnuhost` widens its
  CPU affinity mask to every online CPU from `/sys/devices/system/cpu/online` (respecting the session cgroup's cpuset;
  `xnuhost` never leaves its cgroup). There is no guest RAM block, no `mlock`, no prefault, no `memory.max` cap of
  OneiOS's, and no OneiOS CPU or GPU frequency ceiling. iOS processes allocate Linux RAM on demand just as a OneOS
  Android GSI does; the switch retains `ram-session-reserve` for the return path. Logged at start as
  `ikernel: cpus=N ram=all gpu=uncapped cpufreq=uncapped memory.max=none lock=off return-reserve=RMiB realtime=on|off`.
- The standalone Rust `ikernel` accepts optional [per-program CPU lists](port-handoff/idroid-exec-cores.md)
  through `--p-cores` and `--e-cores`. Both lists are empty by default. The switch supplies neither option.
  The existing SpringBoard touch boost stays within the program's allowed CPUs.
- **Bounded realtime (`ikernel_host/realtime.rs`):** threads that iOS itself marks realtime may enter `SCHED_FIFO`
  priorities `1..=40` under `RLIMIT_RTPRIO=40`, `RLIMIT_RTTIME` (200 ms soft / 1 s hard), and `RLIMIT_NICE=-8`, with
  `CAP_SYS_NICE` dropped before `exec`. Linux kernel RT throttling (`/proc/sys/kernel/sched_rt_runtime_us`) is read and
  never disabled or written; if the kernel has throttling off, the RT band is withheld. `xnuhost`'s main return-guard
  thread runs at `SCHED_FIFO` 50 (`SCHED_RESET_ON_FORK`) when the band is granted so stop signals preempt guest
  realtime work. `ikernel-realtime=0` disables the RT band cleanly.

### Process supervision and teardown (`run.rs`, `supervisor.rs`, `childlog.rs`)

- `xnuhost` becomes a child subreaper (`PR_SET_CHILD_SUBREAPER`), blocks `SIGTERM`/`SIGINT`/`SIGHUP`/`SIGQUIT`/`SIGCHLD`
  on a `signalfd`, and opens the DRM panel (`display::init`).
- Before starting `ikernel-gpuhost`, `xnuhost` starts its device readers, watches the scratch directory with `inotify`
  for `battery.sock` and `torch.sock`, and binds/listens on `@oneios-scanout`.
- `ikernel-gpuhost` is launched first (`--scanout @oneios-scanout --mode WxH @oneios-ikernel-gpu`); `xnuhost` waits on
  its log pipe for `gpu-host: listening on @oneios-ikernel-gpu` and checks the child is still running before spawning
  `ikernel`. An early exit, broken pipe, or 15-second deadline fails setup and runs session cleanup. Each
  child gets `PR_SET_PDEATHSIG(SIGKILL)` and a dedicated log reader thread (`childlog.rs`) that forwards output to
  `xnuhost.log` and connects host links on demand as `ikernel` announces them (no retry timer loops).
- During memory stalls, the Android GPU host can reclaim unused bionic pages even when shader compilation
  has finished. See [GPU host reclaim and import ownership](booter.md) for the thresholds.
  On 2026-12-15, [#314](https://github.com/akshaynexus/OneiOS/issues/314),
  [#316](https://github.com/akshaynexus/OneiOS/issues/316) and [#317](https://github.com/akshaynexus/OneiOS/issues/317)
  all showed jetsam followed by GPU host signal 9. The logs identify neither the sender nor a unique allocation site.
  The S24 Ultra ran the updated iKernel and GPU host for 248 seconds on 24B156 with native cellular on,
  logged `memory pressure: PSI reclaim armed` and 26,662 swaps, then returned to One UI in place on request.
  This run did not reach jetsam or exercise the pressure purge. The disconnect race is covered by
  `disconnected_surface_import_is_reclaimed_after_device_reply` in the GPU host suite.
- If the OS cannot start a worker for a new GPU client, gpu-host closes just that client socket and keeps accepting
  other clients. It logs the first failure in a streak. Existing render and display connections are not closed by
  this path. This handles thread-creation failure, not a driver allocation failure or a kernel OOM kill.
- On a stop signal (graceful `SIGTERM` to `launchd` for `return-graceful-ms`, or immediate on a second signal) or
  `launchd` exit, `xnuhost` stops all bridges and the scanout receiver, kills and reaps every descendant from `/proc`,
  and closes DRM (`DROP_MASTER`).
- Guest PID 1 can finish a halt or restart with Darwin `reboot(2)`. iKernel exits
  through its normal guest cleanup path. It never reboots Android. Other guest
  processes receive `EPERM` and `RB_PANIC` still produces a failed session. In the
  [S23 Ultra trace](https://github.com/akshaynexus/OneiOS/issues/469), launchd
  asserted on `ENOSYS` (0x4e) after teardown, over 17 minutes after the Settings
  watchdog. The trace does not identify what initiated teardown. Host subprocess
  tests cover halt, restart, panic and app rejection. Not booted. After a runtime
  update, check an ordinary guest shutdown for `guest reboot requested by pid 1`,
  `launchd ended (exit 0)`, `ikernel: end: ... exit 0` and a return to One UI.

### Hardware adapters (`bridge.rs`, `panel.rs`, `touch.rs`, `sensors.rs`, `devices.rs`, `unixlink.rs`)

- **Panel fallback and power:** connects to `ikernel: panel link on ADDR`. `IDFB` RGBA frames are converted to B,G,R,X
  across a persistent worker strip pool (`strips.rs`, never single-threaded per frame) into `display::scanout_write`.
  `IDPW` drives `onebridges::brightness` (backlight and touch IC power, restored on exit).
- **Touch and side keys:** reads `/dev/input/event*` in one `poll` loop without `EVIOCGRAB` (side keys keep reaching
  One UI's return readers). Multitouch protocol B (`IDTM` + `IDTC`, resynced via `EVIOCGMTSLOTS` after `SYN_DROPPED`),
  and protocol A for a touchscreen without `ABS_MT_SLOT` (contacts ended by `SYN_MT_REPORT`, matched to slots by
  tracking id, an unlisted contact lifts; HONOR `input_mt_wrapper`, #509), and volume/power buttons (`IDKY`, no
  autorepeat; power key wakes the touch IC). The selection line names the protocol; the first touch frame sent to iOS
  and the touch rotation in effect (with Android's `.idc` `touch.orientation`, read only) are logged once.
- **Motion sensors:** `onebridges::sensors` (SSC over QRTR), forwarding accelerometer, gyro, and magnetometer samples
  (`IDTM` + `IDSN`) only at the intervals iOS requests with `IDSR`. Orientation (`IDSN` sensor 5, UIDeviceOrientation
  1..6) is computed from gravity as iDroid does (60-degree hysteresis) and sent on change whenever iOS asks for it, even
  with DeviceMotion off, so rotation is immediate; DeviceMotion (`IDDM`) comes from a 6-DOF Mahony fusion of the
  accelerometer and gyroscope. The compass's motion (`IDCM`) adds the magnetometer and the hub's calibration of it.
- **Battery and torch:** `inotify` on the scratch folder + shared `flock` on `PATH.lock` before `connect()`. Battery
  feeds `onebridges::battery` readings as `IDBT` immediately on connect and on change. Torch handles `IDTR` via
  `bin/oneios-camera`, answers `IDTS`, and turns the LED off on close.
- **Audio and volume.** The native `iDroidAudio.driver` advertises packed 48 kHz stereo S16LE for the speaker's
  virtual and physical formats. Each nonempty `WriteMix` sends four bytes per frame (left, right) unchanged to
  `/dev/idroid-audio`. The driver rejects a mismatched frame or packet stride.
  The 4,800-frame zero timestamp period describes the clock. Callback lengths can vary. Restarting speaker I/O
  gives CoreAudio a new clock seed. The driver retries an interrupted write once and never waits for queue space.
  Hostlink sends each TCP client the 16-byte `IDAU` header before the first available PCM block, even when the
  connection and PCM arrive together. It drops whole records if they end mid-frame, exceed 64 KiB or arrive
  with more than 200 ms of output pending. The stream has no per-block headers or timestamps.
  `xnuhost` forwards stereo samples unchanged at `IDVL` unity, scales lower volumes and duplicates mono
  for `bin/oneios-audio`.
  Boots 35 and 36 logged `ikernel: audio link: 48000 Hz, 2 channels, 16 bits` before these fixes. Boot 36's
  shared mixer reported 37 underruns, 2,848 frames dropped and `slips +14794/-815`. Host tests verified
  opposite-channel ramps byte for byte through the generated driver code and, separately, through real sockets
  on connect and reconnect. Playback quality remains unverified on the phone.
  **Microphone (2026-12-18, host-tested, not booted):** the driver's `DigitalMic` input opens
  `/dev/idroid-mic-pcm` and `/dev/idroid-mic-demand` at its start and is published only when both open. iKernel
  (`bsd.rs` `open_microphone`) maps them, for `audiomxd` only, onto `mic-pcm.fifo` and `mic-demand.fifo` beside the
  root. The mic link (`ikernel_host/mic_link.rs`) starts its own `bin/oneios-audio` at boot
  to [prepare a stopped AudioRecord](../drivers/audio/README.md#native-ikernel-recording-on-the-s24-and-s26-ultra).
  It records on demand in 5 ms periods. Mono is duplicated to stereo S16LE and the
  queue is bounded to two input cycles. Unread audio is drained when the recording
  ends. `ONEIOS_IKERNEL_MIC=0` skips input preparation. The routing change only
  requires a runtime update on installations with the DigitalMic driver.
  Rebuild with `oneios-tool build ikernel rust guest --guest-parts audio`. While iOS is stopped, stage the
  rebuilt iKernel and install the driver with
  `oneios-tool phone ikernel sync-v54 --audio-driver out/ikernel/guest/Library/Audio/Plug-Ins/HAL/iDroidAudio.driver`.

### Lock-screen frame info on 24B156

Boot 23 recorded a backboardd assertion in `IOMFBFlipBook::swap_frame` at 305908.915
(`frame_info_enabled ()`). SpringBoard lost its remote render context at 305909.041.
The common PC `0x187eefa30` is libc abort. The shim had returned zero tags to selector 74.

The native shim enumerates `Presentation_time` on selector 74. Selector 72 registers a
type 3 callback and selector 73 selects its mask. Successful host or CPU front-buffer
updates report the swap ID and Mach time at handoff. This timestamp estimates presentation
and does not measure panel scanout. A pending local notification suppresses further sends
until the listener catches up. Type 5 VSync remains independent.

Host coverage uses `cd runtime/ikernel && cargo test -- --test-threads=1`. Not booted.
On the phone, check for backboardd setting notification port type 3 and calling selector
73 with type 3, then lock and unlock repeatedly. Verify the same backboardd and SpringBoard
processes survive, with renewed framebuffer swaps and no flipbook assertion.

### Native session clocks

The guest uses a shared ARM counter origin, distinct system and calendar
Mach clocks, and local TimeSync conversion services. See the
[clock handoff](port-handoff/boot42-clock.md) and
[stopped-root validation](port-handoff/clockcheck.md).

### Chrono startup on native iPhones

The S23 Ultra 24C69 session in [#469](https://github.com/akshaynexus/OneiOS/issues/469)
shows the widget daemon `chronod` aborting at 7541.644. Its stack passes through
`UIScreen`, `CADisplay displays` and QuartzCore's `query_displays`. The first
framebuffer swap was at 7546.904, 5.26 seconds later. The startup wait used
to skip 24C69. The same bounded wait now covers this first stock child on
GPU-backed 24C69 iPhones. A timeout releases the child. The BackBoard
restart policy and the separate wait for `callservicesd` stay on 24B156.

Host-tested only, not booted. The process tests check build selection,
an already-ready display, one-shot timeouts and wakeup. Stage the updated
runtime and check for `chronod startup: BackBoard swaps ready` on an early
launch, then a current widget and no Chrono display-discovery abort.

S24 Ultra Boots 24, 25, 27 and 30 trapped in `chronod` during display discovery.
On Boot 30, ChronoKit's SwiftUI setup reached `UIScreen`, `CADisplay displays` and
QuartzCore's `query_displays` at 316761.945. The first Vulkan frame followed at
316763.452. QuartzCore gives the render server five seconds to answer. The
[stock launchd job](userland.md#chrono-startup-on-v54) already had `RunAtLoad` off.

With a GPU present, ikernel lets the first stock ChronoCore `chronod` child wait
up to 18 seconds after resume and before dyld entry. BackBoard's first
`SwapEnd` that starts its swap worker wakes the child through a process-shared
futex. Worker startup indicates that BackBoard has begun submitting swaps. The
wait does not require physical scanout. Earlier worker startup skips the wait,
and a timeout or interruption lets the child continue. Later launches skip it
even if the display never started. The worker signals once outside the frame loop.
Boot 34 exhausted the old three-second limit at 319500.086. Chrono aborted at
319509.350 and BackBoard first swapped at 319513.102, about 16 seconds after
Chrono launch. The longer ceiling covers this cold start while the existing
ready event releases the child immediately on a faster boot.

Host validation passed 243 tests with `cd runtime/ikernel && cargo test -- --test-threads=1`.
S24 Ultra Boot 31 ran the Android ARM64 build with the Mach handoff changes.
The log recorded `chronod startup: bounded fallback` at 317155.524 and the first
Vulkan frame at 317160.373. An earlier worker wake would log
`chronod startup: BackBoard swaps ready`. There was no display discovery abort.
GPU client snapshots at 317170.949 and 317222.625 showed unchanged host PIDs for
chronod, SpringBoard and backboardd across two power-key cycles. All five repaired
ClockPoster identifiers persisted. The panel returned from AOD to ON in 8 ms
and 2 ms respectively, so these cycles do not establish sustained AOD.
PassbookWidgetsExtension-iPhone still ended twice by host signal 9.

### S25 FE SpringBoard startup

On [#621](https://github.com/akshaynexus/OneiOS/issues/621) the S25 FE ran the boot animation and
reported `chronod startup: BackBoard swaps ready`. The earlier recovery for a compositor that never swapped
cannot address this case. The 24C69 iKernel session can now give a blocked first SpringBoard launch one retry.

The signed helper reads the same `com.apple.springboard.finishedstartup` and
`com.apple.springboard.hasBlankedScreen` states as `oneios-bootstat`. After 90 seconds of startup, if
both states are clear, it asks the main queue to acknowledge a callback. After another 30 seconds, it
exits its own process only if there was no acknowledgement and both states are still clear. Launchd can then
start SpringBoard again. A failed state read, a response, a blanked screen or a completed launch disarms
recovery. A shared iKernel flag is consumed once per session. No timer runs in the replacement process.

Host tests simulate both deadlines, notification failures, late launches, a responsive main queue,
process changes and the one-retry limit. The affected phone has not booted this fix. Check for
`ikernel: S25 FE: arming SpringBoard startup guard once (24C69)`, a usable Lock Screen after the logo
and a clean return to One UI. A first frame alone only proves display output. A responsive SpringBoard
waiting on another service is outside this recovery condition.

### BackBoard that never opens its input devices

Report [#414](https://github.com/akshaynexus/OneiOS/issues/414) (Galaxy S23, 24B156, runtime 0.1.97) stayed on the
Apple logo: backboardd started, then opened neither the HID services nor the display, crashed nothing and left the
CPU idle. SpringBoard, audio and Bluetooth setup waited behind it. The cause inside backboardd is not proven: that
log holds no stack of it.

On 24B156, when `chronod startup: bounded fallback` fires and backboardd has not opened any HID service, iKernel ends that
backboardd once per session so launchd starts it again. It first asks for the guest stacks with a SIGSEGV, then uses
SIGKILL half a second later. chronod waits again for the new one's swaps. A backboardd that opened its input devices
is never touched. `getrlimit`/`setrlimit` for the stack also stay finite (`INT64_MAX`, not the host's unlimited value).

Host-tested only, not booted. Proof lines: `panel link on` without a restart on a good boot, or
`ikernel: backboardd pid N hangs before it opened the HID services` with the guest stacks, then
`ikernel: backboardd restart: swaps ready` (`no swap` when the second one hangs too).

### An app that iOS's watchdog ends

FrontBoard and RunningBoard end an app with code `0x8badf00d` when its main thread does not answer in time. iKernel
now logs the watchdog's own reason and the stack of that main thread before the kill, in every session. A report
then shows where the app hung without iOS's log. It asks the one thread with `kDumpSignal` and waits for its lines for
at most 200 ms. Other kills are unchanged. The addresses are those of the shared cache without a slide.

Host-tested only, not booted. Proof lines: `ikernel: pid N (PATH) hangs, iOS's watchdog ends it: REASON`, then
`ikernel: thread N (PATH pid N): in a call pc ...` and its `frame` lines.

### Bounded diagnostic formatting

[iDroid #4160](https://github.com/tiann/iDroid/commit/0f67e7b4) also applies to the native trap
backtrace. The stack buffer cursor advances only by the bytes actually written. Truncation
or a formatting error ends the line at a valid terminator without allocating. The
`diagnostic_fragments` host test checks truncation, errors and a full buffer. Phone not booted.

The same cursor bounds apply to Mach message string fragments, numeric XPC values
and hexadecimal error fields ([iDroid #4161](https://github.com/tiann/iDroid/commit/f21924e6)).
The existing trap logging gate, line limits and message delivery behavior are unchanged.

### Call services and BackBoard startup

On S24 Ultra Boot 36 (24B156), the first BackBoard process exited with host signal 6
at 322362.431. Its replacement started at 322372.469. At 322373.611, `callservicesd`
PID 67 aborted in QuartzCore's `query_displays`. CopresenceCore's
`CPSystemStateObserver` created a `CPDisplayCloneStateObserver` that asked for
`+[CADisplay mainDisplay]`. The swap worker released Chrono at 322373.971 and
Vulkan queued its first frame at 322373.978. The cause of BackBoard's exit is
separate from the client startup race.

On GPU-backed 24B156 iPhones, the first stock `callservicesd` child waits before
dyld entry for the same BackBoard worker as Chrono. Its independent 12-second
limit covers the observed 11.54 seconds from BackBoard exit to worker startup.
Each child wakes as soon as the worker starts. An earlier swap, an interruption
or a timeout lets the child proceed. Neither daemon waits on relaunch.
Launchd, BackBoard, CommCenter and its mobile helper start independently.

Host-tested with `cd runtime/ikernel && cargo test -- --test-threads=1` (252 passed)
and built with `oneios-tool build ikernel rust`. Not booted. Update only
`bin/ikernel`. On an early launch check for `callservicesd startup: BackBoard swaps ready`
alongside the Chrono wake, then verify the same call services process survives
first scanout. A timeout or interruption logs `callservicesd startup: bounded fallback`.
A launch after worker startup skips the wait and logs neither line.

### Phone app that opens blank or ignores taps

On an SM-S918B (24C69, 2026-12-22) with `native-cellular=1` and no usable SIM, the Phone app opened blank. Its main
thread waited for `callservicesd`, which waited for `identityservicesd`. That waited for `ctkd`, which aborted about
every ten seconds with `Unexpected aks_key_type 0`. CommCenter waited for `identityservicesd` too.

AppleKeyStore selector 43 carries every operation on a SEP reference key. iKernel answered it with success and an
empty reply, so CryptoTokenKit got a key of type 0. There is no SEP here, so on the phone profiles iKernel now
answers `kIOReturnUnsupported`; the hosted kernel's AppleKeyStoreState (`25b0619`) answers selector 43 with
symmetric software reference keys keyed by its per-device software `deviceKey()`, with no SEP attestation and no
asymmetric keys. This supplies no hardware key and does not establish Apple Account sign-in.

The contributor reported on the SM-S918B with the v0.1.114-based branch: no `aks_key_type` abort in the first two
minutes, and the Phone app drew its keypad. This backport has not been booted on a phone. The
`serve_version_and_user_clients` unit test covers the unsupported reply and checks the existing keybag operations.
Calls, SMS and mobile data were not tested.

iOS 27.3 also makes a Kyber key at start: `identityservicesd` asks for it in `KyberObjCAdapter` and traps when it gets
none, so a refusal put it in a crash loop, `callservicesd` stopped answering and incoming calls were never shown.
Selector 43 now carries key encapsulation keys in software: Kyber round 3 (`kt` 9 and 10) and ML-KEM (`kt` 13 and 14),
768 and 1024 each, with `oke` and `okd` (`mlkem.rs`). The numbers and reply formats are those of 24C69's CryptoTokenKit
and AppleKeyStore. ML-KEM is checked against OpenSSL 3.6; round 3 has only its own round trips. The failure line now
names the operation and key type.

Phone-booted (SM-S918B, iOS 27.3 `24C69`, 2026-12-30): 14 to 16 `identityservicesd` crashes in each of three sessions
before, none in the first two minutes after, and an incoming call was shown.

### Always-On Display on existing V54 and V68 registries

On runtime updates, iKernel fills missing OLED, burn-in mitigation and always-on-time
properties on the existing `/product` node and missing `aot-mode` (13) and
`aot-linger-time-ms` (0) on `/product/iopm`. These match the fresh registry defaults
for iPhone18,2 and iPhone19,4. The repair is in memory and preserves explicit values,
including zero. It leaves SpringBoard preferences, host OLED detection, brightness
limits and thermal protection unchanged.

When QuartzCore requests normal panel power during active AOD, the iKernel bridge resolves
the effective mode before notifying the panel and brightness drivers. Both receive dimmed AOD
directly, avoiding an intervening 120 Hz request from the IOMFB handler.
IOMFB selector 12 accepts one scalar and rejects other scalar counts before changing panel
state. Host tests also cover waking directly from off into armed AOD, then waking normally
after a full power-off clears AOD.

Boot 23 reported a guest request for 1 Hz at 305908.671 and returned to 120 Hz at 305908.673, before
the lock crash. All seven `AOTEnable` entries in the pre-return log were followed by
`IOMFB.set_parameter(AOT) -> display power ON` within 3 ms. These transitions also
occurred at startup. The panel link's refresh field describes the guest's requested
cadence. The physical refresh, toggle persistence, and original registry properties remain unverified.

Boot 31 reproduced the same cancellation on both locks. In `proof.log`, iKernel
received `AOTEnable` at 317178.680 and 317202.912, then reported
`IOMFB.set_parameter(AOT) -> display power ON` at 317178.681 and 317202.914.
The two inputs shared a flag. In 24B156 QuartzCore, `IOMFBFlipBook` sets the service
property on entry or resume and clears it on exit or suspend. Selector 68 parameter
20 controls power saving separately. iKernel now keeps the service request active
across power-saving changes until the property clears or the display powers off.
Clients using only parameter 20 can still enter and leave AOD. The display constructor
sets and clears the property during initialization, so a short startup transition
remains expected.

Host validation passed 243 iKernel tests with the command above, including the
Boot 31 sequence and exact power frames through wake. From `runtime/`,
`cargo test -p onebridges --lib brightness:: -- --test-threads=1` passed 15 tests
and `cargo test -p xnuhost --lib ikernel_host:: -- --test-threads=1` passed 218.
On S24 Ultra Boot 32, the 1 Hz request remained active from 318062.265 to 318087.714,
when a power-key wake restored the 120 Hz request. GPU scanout recorded three frames in
22.29 seconds and KGSL returned to 231 MHz. Physical panel refresh remains unmeasured.
Boot 33 held the dimmed request for 84.736 seconds (318484.187 to 318568.923) until
power-key wake restored 120 Hz. Samsung reported a 1–120 Hz allowed range,
`vrr` of `120 1` and `alpm` of zero. The request alone cannot establish physical 1 Hz.
Verify that Always On Display in Settings > Display & Brightness retains both choices
after reopening, then lock with each choice. With AOD enabled and eligible, check for
sustained `panel power aod (dimmed), refresh 1 Hz` and the OLED dim cap until wake.
On wake, check for `AOTEnable -> display power ON` and the normal 120 Hz request.
Compare the panel driver's refresh and accepted flips when validating its physical rate.
With AOD disabled, check for panel off. Confirm lock and wake preserve both processes.

An Off request during armed AOD previously queued a blank framebuffer and rejected
later clock updates even though the brightness bridge held the panel in AOD.
IOMFB selectors 12 and 25, the swap queue, VSync and the panel link now use the
same effective mode across processes. With `AOTEnable` or parameter 20 armed,
repeated Off requests keep the surface and its updates visible to scanout. The
hold restores the entry level under the [OLED dim cap](hardware.md#oled-lock-fades-and-always-on-display).
Clearing AOT during a hold cannot flash an active frame. Another explicit Off
after the clear blanks the panel. Off with AOD disabled still blanks immediately.

Subscribed VSync clients receive one tick per second in AOD and wait indefinitely
on true Off. A shared futex interrupts either wait on wake, including a change in
another guest process. Wake restores the configured active rate. AOD presents
omit interactive Android frame hints. No timer redraws the clock on the host.

Host-tested only, not booted. The `iomfb_aod_keeps_the_clock_surface_and_only_blanks_on_real_off`
test drives both selectors with a queued frame and reads the actual `IDPW` messages
on a socket. The `swap_begin` tests use independent panel state so a simultaneous
brightness test cannot turn their panel off. They cover a pending frame at timeout,
dequeue before present, bypass on Off and rechecking power after a wake.
The S24 and S23 Ultra captures show 1 Hz requests but no held Off.
On an updated phone, check for `display off asked during AOD -> panel stays in AOD`
if iOS issues Off while armed. Verify two visible minute changes, 1 Hz
`display vsync` when subscribed, power-key and supported double-tap wake, a real
Off with the setting disabled and normal return to One UI. Physical refresh and
power use remain unmeasured.

### Zero-copy DMA-BUF KMS scanout (`scanout_link.rs`, `display.rs`)

After Reims acknowledges a context close and drops its surface holds, the GPU host makes the
context slots and resource IDs available to other clients before clearing the detached pages.
Blocks only return to the shared allocator after clearing, and failed closes still quarantine
their resources. The host regression pauses page reclamation and opens another GPU client with
the released slots and IDs. The change has not been measured against app-open frame times on a
phone. [iDroid context reclamation fix](https://github.com/tiann/iDroid/pull/1188)

The GPU host's frames bypass the CPU completely via the protocol in
[runtime/ikernel-gpuhost/PROTOCOL.md](../runtime/ikernel-gpuhost/PROTOCOL.md):

- `xnuhost` listens on `@oneios-scanout` (`AF_UNIX`, `SOCK_SEQPACKET`, 64-byte little-endian packets, at most one fd
  via `SCM_RIGHTS`), accepting one GPU host connection at a time and refusing a second concurrent connection.
- On `HELLO` (`OSHL`), `xnuhost` replies `READY` (`OSRD`) with `SHOWING` and the panel's `refresh_mhz`.
- On `BUFFER` (`OSBF`) with a gralloc dma-buf fd, `display::import_dma_buf` calls `DRM_IOCTL_PRIME_FD_TO_HANDLE` and
  `DRM_IOCTL_MODE_ADDFB2` (passing `DRM_MODE_FB_MODIFIERS` when non-linear, with `ABGR8888 -> XBGR8888` fallback),
  logs the modifier, and caches the framebuffer by 64-bit buffer id. Unimportable buffers are logged once and answered
  with immediate `RELEASED` for their frames.
- On `FRAME` (`OSFR`) with an optional acquire `sync_file` fd, `display::flip_dma_buf` submits a non-blocking atomic
  KMS commit with plane `IN_FENCE_FD` (on both primary and Qualcomm dual-SSPP split planes when active) and CRTC/
  connector out-fence (`output_fence`, `RETIRE_FENCE`, or `OUT_FENCE_PTR`). The acquire fence is closed after the
  commit; the display engine waits on it, never the CPU.
- As soon as a replacing commit is accepted, `xnuhost` sends `RELEASED` (`OSRL`) for the previous on-screen frame
  carrying the replacing commit's out-fence. On `EBUSY`, a newer `FRAME` skips the pending one (mailbox) and releases
  the skipped frame immediately with its own acquire fence; the receiver polls the last out-fence to retry without
  sleeping.
- On `FORGET` (`OSFG`), disconnect, or session stop, `xnuhost` sends `READY` without `SHOWING` (on stop), releases held
  frames, restores the dumb framebuffer on the CRTC, and destroys imported framebuffers (`RMFB` + `GEM_CLOSE` + closing
  dma-buf fds) once off screen.
