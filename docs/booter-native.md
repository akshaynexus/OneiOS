# Native iKernel session reference

[Boot guide](booter.md) · [Engine selection](architecture.md#engine-selection) · [Runtime settings](switches.md)

The Rust host supervises iKernel and bridges device services. Start with the
[session model](#session-model) for engine and memory behavior. Match any device
workaround to the exact build in its test record.

[Routes](#native-ikernel-route-lookups) · [Modem](#native-ikernel-modem-bridge) · [AirPlay](#native-airplay-sender) · [Camera](#native-camera-stream-changes) · [Thermals](#native-thermal-and-network-reporting) · [Scanout](#native-direct-scanout-on-sm-s928) · [Features](#idroid-features) · [Transitions](#native-transition-measurements) · [Warmup](#opt-in-ikernel-pipeline-warmup)

## Session model

The [switch script](architecture.md#engine-selection) chooses the session engine.
`--mode ikernel` selects iKernel with takeover. The separate `runtime/ikernel` executable
runs as a child of `xnuhost`. Its processes allocate memory directly through Linux.
The hosted kernel collection, virtual disks, vCPUs and fixed guest RAM pool do not run.
`finish_ikernel` bypasses `finish_ram`. The panel uses DRM takeover and rejects `display=shm`.

For iKernel processes running as mobile (UID 501) without an explicit persona,
the runtime supplies the mobile bank persona (ID 1000). Bank voucher queries return
the original holder and the most recent sender separately, even after either
process exits. Explicit personas retain their assigned value.

| Key | Default | What |
|---|---|---|
| `engine` | `xnu` | `ikernel` selects this mode |
| `ikernel-bin` | `<runtime>/bin/ikernel` | the executable |
| `ikernel-root` | `<parent of image>/ikernel-root` (e.g. `/data/ikernel-root`) | the firmware root iOS's files are read from (outside read-only manifest-sealed `image/`) |
| `ikernel-scratch` | `<data>/ikernel-scratch` | shared memory objects and the battery and torch sockets |
| `ikernel-program` | `/sbin/launchd` | the first program (a guest path) |
| `ikernel-gpu-engine` | `reims` | `reims\|nativemetal`: Metal GPU engine for iKernel. `reims` (default) uses Metal2Vulkan + Reims (`reims-graphics.bundle` + `ikernel-gpuhost`). `nativemetal` opts into [UniXNU/NativeMetal](https://github.com/UniXNU/NativeMetal) (direct KGSL `0x4147`, no `ikernel-gpuhost`) on Adreno 740/750 (SM8550/SM8650) when the verified bundle is staged, falling back to `reims` otherwise. Host-tested only. |
| `ikernel-gpu-host` | `auto` (`<runtime>/bin/ikernel-gpuhost` if present, else `off`) | the GPU host (Reims engine); ikernel gets `--gpu @oneios-ikernel-gpu` |
| `ikernel-gpu-driver` | `auto` (`<runtime>/lib` or `<runtime>/lib/ikernel-gpu` for Turnip, with the shim in `bin`, `lib`, or `lib/ikernel-gpu`) | custom Vulkan driver folder passed to `ikernel-gpuhost --driver DIR`. `off` uses the vendor Vulkan driver. Auto selection keeps the vendor driver on unsupported hardware. |
| `decoder`, `decoder-codecs` | `auto`, `h264,hevc,vp9,av1` | VideoToolbox decoder formats advertised by the native codec socket. `decoder=off` leaves encoding available. |
| `decoder-av1-seq` | 1 on `galaxy-s25-ultra`, 0 elsewhere | The native codec socket starts the same [AV1 helper](hardware.md#galaxy-s25-ultra-av1-playback) as hosted XNU. The setting leaves the advertised codecs unchanged. |
| `ikernel-panel-port` | `27042` | the panel link's TCP port on 127.0.0.1; the audio link is the next one |
| `ikernel-ppi` | `505` | the panel density iOS is told |
| `ikernel-realtime` | `1` | the bounded realtime band for threads iOS marks realtime; `0` is the rollback |
| `ikernel-log` | empty | ikernel's own `--log` mask; `mach`, `launch` and `memorystatus` enable Mach IPC, process-launch and guest memory-status traces |
| `ikernel-log-only` | empty | ikernel's `--only PROG,PROG` list: the `ikernel-log` detail kinds (`trap`, `enter`, `vm`, `path`, `caller`, `mach`, `launch`, `memorystatus`) apply to these programs alone; every other program keeps only the always-on lines, so a single guest program (for example `fairplayd.H2`) can be traced without flooding the log |
| `ikernel-features` | empty | Changes taken over from iDroid: `name` turns one on, `-name` off, separated by commas. See "iDroid features" below |
| `ikernel-os` | `auto` | `auto\|ios\|macos`: guest OS selection for `ikernel-root` (`auto` checks `SystemVersion.plist` for `macOS` or `Caches/idroid/identity` for `machine=Mac`; see [macos-ikernel.md](macos-ikernel.md), host-tested only) |
| `ikernel-panel` | `auto` | optional guest desktop resolution override `WxH` (`320..=7680` x `240..=4320`, or `auto`); on macOS over portrait S24 Ultra `1440x3120`, `auto` rotates 270 degrees to `2560x1182@416` |
| `ikernel-input` | `auto` | `auto\|trackpad\|touch-mouse`: touchscreen mode (`auto` uses `IDTP` relative trackpad on macOS and `IDTC` multitouch on iOS; `touch-mouse` sends rotated `IDPT` absolute pointer events on macOS) |

For [iKernel video playback](hardware.md#ikernel-video-bursts), xnuhost requeues a decoder
buffer when the guest releases the corresponding picture. All native decoder formats use
the existing OCDC `MSG_RELEASE` message. This needs only a runtime update.

The native codec socket forwards [AVConference screen timing](port-handoff/airplay-codec.md#screen-rate-and-keyframes)
in the existing 36-byte OCDC encoder open. A GOP word of `4294967294`
passes through to the helper for sender-timed HEVC. A word of `4294967295`
still selects the backend default. Stage the guest, xnuhost and encoder
from the same runtime. Host-tested only, phone not booted.

Set `ikernel-log=mach,launch` in the session configuration to enable both traces on the next boot.
`mach` records Mach messages and port ownership with a shared limit of 24,000 entries. `launch` records
image entry and process spawn. Both are off by default; with `ikernel-log-only=PROG,PROG` the detail
kinds apply to the named programs alone (for example `ikernel-log=enter,launch,mach` with
`ikernel-log-only=fairplayd.H2` traces every trap of fairplayd.H2 and nothing else).
The `memorystatus` category records memory-status command results and confirmed JETSAM exits for
[guest priority-query diagnosis](../runtime/ikernel/PORTING.md#guest-memory-priority-queries).

ikernel's command line: `ikernel --root R --scratch S --panel-port P --panel WxH@PPI --refresh HZ --battery-socket
S/battery.sock --torch-socket S/torch.sock [--gpu @oneios-ikernel-gpu | --gpu-engine nativemetal] [--log M] /sbin/launchd`; no RAM size, CPU set
or GPU level. The start line `ikernel: cpus=N ram=all gpu=uncapped cpufreq=uncapped memory.max=none lock=off
return-reserve=NMiB realtime=on|off` is what a phone run is checked by. With `ikernel-gpu-engine=nativemetal` on
Adreno 740/750 (SM8550/SM8650), xnuhost logs `ikernel: gpu engine: nativemetal (Adreno 740|750, chip_id=0x...)`,
skips `ikernel-gpuhost`, and passes `--gpu-engine nativemetal` plus `--guest-env NATIVE_ADRENO_METAL_FORCE_PUBLISH=1`;
ikernel logs `ikernel: gpu engine nativemetal ready (...)`, moving its internal `surface_ram` memfd and
`/dev/kgsl-3d0` / `/dev/udmabuf` descriptors above the `POSIX_SPAWN_CLOEXEC_DEFAULT` `0..1024` sweep (`>= 2000`)
so child processes such as `backboardd` keep access to the shared IOSurface pool across `posix_spawn` (#567,
#571, host-tested only).

With NativeMetal active, iKernel reports `oneios-bl-sync=1` through `kern.bootargs` only to iOS
`backboardd`. This keeps the shared plug-in's hosted brightness override out of
[CoreBrightness display discovery](../drivers/brightness/README.md#native-ikernel-display-discovery).
Updating `bin/ikernel` is sufficient. No guest image, plug-in or configuration change is needed.

On unsupported GPUs or when the guest bundle is missing,
xnuhost logs `ikernel: gpu engine: nativemetal requested but unavailable (...); falling back to reims` and starts the
default Reims path. Under Reims, Adreno (`KgslAdreno`) and Samsung Xclipse (`DrmAmdgpu` / `sgpu`) hosts use the
full Vulkan floor with GPU-composited `backboardd` and standard `DRM_FORMAT_XRGB8888` `IDFB` conversion; only
Mali/non-full-floor hosts (such as Pixel 6 Pro's Mali-G78) use `M2V_SMALL_FLOOR=1` and `--gpu-not backboardd`,
and only `pixel-6-pro` enables the shifted `[0, R, G, B]` panel quirk (#575, host-tested only). During iKernel DRM Takeover, `oneios_switch.sh --bootui` advances the DRM-native boot splash
through iKernel's log stages (`ikernel: gpu engine:`, `ikernel: started, pid`, `ikernel: panel link on`,
`ikernel: panel power on`, `guest ready: first frame`) and `display.rs` retires `BOOT_SPLASH_ACTIVE` atomically on the
first guest frame whether it arrives via Reims DMA-BUF scanout (`flip_dmabuf`) or the panel-link / NativeMetal
dumb-buffer path (`scanout_write` / `flush` / `drm_frame_locked`), as well as on `display::close()`. Host-tested only
(not yet phone-booted).

## Session lifecycle

The session (`ikernel_host/run.rs`, entered from `session::main` right after the versions line; nothing of the hosted
machine runs):

1. Every online CPU (`/sys/devices/system/cpu/online`): the process's affinity is widened to all of them while it has
   one thread, so ikernel and every iOS process inherit it (the cgroup's cpuset still bounds it). The resources line
   above, then the realtime line: `ikernel: realtime band=1..40 rttime=200ms rt_runtime=R/P guard=50`, or
   `ikernel: realtime off (rt_runtime=...)` with `ikernel-realtime=0` or with the kernel's RT throttling off.
2. xnuhost becomes the child subreaper (`PR_SET_CHILD_SUBREAPER`); SIGTERM, SIGINT, SIGHUP, SIGQUIT and SIGCHLD are
   blocked and read from one signalfd.
3. When the native iPhone image has an enabled [SAPD kit](sapd.md#native-ikernel), xnuhost prepares
   its read-only service and launchd cache mounts before opening the panel. It passes
   `ONEIOS_NATIVE_SAPD=1` to iKernel only after both mounts succeed. A preparation error leaves
   the guest on the stock cache. The mounts are released on session exit.
   Then `display::init` takes over DRM at the panel's mode.
4. The GPU host when set: `ikernel-gpuhost --scanout @oneios-scanout --mode WxH [--driver DIR] @oneios-ikernel-gpu`,
   with `<runtime>/lib` (and `<runtime>/lib/ikernel-gpu` when present) prepended to `LD_LIBRARY_PATH` so
   `libreims_vgpu.so` resolves to the staged patched library; `--driver DIR` is passed when `ikernel-gpu-driver`
   resolves to a directory (auto-detected when both `libvulkan_freedreno.so` and `libidroid_vulkan.so` are staged, or
   overridden by `ikernel-gpu-driver=off|DIR`), and `TU_DEBUG=nocb` is set by default when a custom driver is active
   and `TU_DEBUG` is not already set (matching hosted `userland/metal/rt/RtSwitches.inc`). `ikernel-gpuhost` itself
   uses Turnip only on a Qualcomm Adreno 6xx or newer (`/dev/kgsl-3d0` there, `/sys/class/kgsl/kgsl-3d0/gpu_model`
   not older than Adreno 6xx); elsewhere (Exynos Xclipse, Mali; issue #279) it logs `gpu-host: --driver DIR not used:
   ...; Vulkan through the device's own driver`, and a shim that fails to load falls back the same way (`--driver DIR
   failed to load`) instead of ending the GPU host (since 2026-12-13; host-tested only). xnuhost reads its
   output until `gpu-host: listening on @oneios-ikernel-gpu` (at most 15 s) and checks that the child is still
   running. Failure ends setup with exit 2 before ikernel starts. Each child reads stdin from `/dev/null` and
   writes stdout and stderr to a pipe that a thread copies into `xnuhost.log` (`ikernel: started, pid N`, then
   the child's lines). Each child gets `PR_SET_PDEATHSIG` SIGKILL and
   the realtime limits (`RLIMIT_RTPRIO` 40 or 0, `RLIMIT_RTTIME` 200 ms / 1 s, `RLIMIT_NICE` -8, `CAP_SYS_NICE`
   dropped). Same namespace and cgroup as xnuhost. The GPU host keeps xnuhost's OOM score (`oom_score_adj` 500);
   ikernel, and so every iOS process, starts at `oom_score_adj` 800 or higher (`ikernel-features` `guest-oom-first`,
   on by default, `-guest-oom-first` off; only ever raised, #551): when the host runs out of memory the kernel's OOM
   killer takes an iOS process, which iOS survives as a jetsam kill, before the GPU host, whose end ends the session.
   xnuhost logs `ikernel: OOM order: iOS's processes oom_score_adj at least 800, ...` at the start.
5. The main thread is the return guard: SCHED_FIFO 50 (`SCHED_RESET_ON_FORK`) when the band is granted, else CFS, and
   blocks in one poll on the signalfd and a timerfd.
6. When launchd exits, xnuhost returns 0 for a clean exit and 4 otherwise. The first stop signal sends SIGTERM
   to launchd and arms `return-graceful-ms` if configured. A second signal or the deadline stops iOS immediately.
   In an accelerated session, losing the GPU host while launchd is running also ends the session, even if the host
   exits with status 0. Software frames cannot restore the guest's Metal connections. The supervisor logs
   `ikernel: gpu-host (pid N) ended (signal 9): returning to One UI` for a SIGKILL, stops the bridges and returns
   exit 4 through the normal One UI recovery path. For a SIGKILL end of the GPU host or launchd it reads the kernel's
   log (`/dev/kmsg`) once and logs who sent it: `ikernel: gpu-host (pid N) SIGKILL: by the kernel's OOM killer: Out
   of memory: Killed process N ...` or `... SIGKILL: no OOM-killer line names it in the kernel's log, so not the
   kernel's OOM killer ...`, with the host's MemAvailable, swap and `full` memory pressure (#551; `killer.rs`).
   A requested stop or launchd exit in the same batch takes precedence. Sessions started without a GPU host are
   unaffected. After the wait, xnuhost kills and reaps remaining descendants, logs
   `ikernel: end: N process(es) killed, exit C` and releases the panel.

   Android GPU hosts also register a memory PSI trigger (100 ms of some stalls over two seconds).
   On a notification the worker rechecks MemAvailable. Below 12% of MemTotal, the first iKernel jetsam
   threshold, it asks bionic to return unused heap pages with M_PURGE even between shader compilations.
   An unavailable trigger leaves compile-time reclaim in place. Live GPU allocations are unaffected.
   A client that disconnects during a surface import now retains its waiter until the device replies.
   Context teardown releases accepted imports and refused imports return their blocks immediately.

   On the S24 Ultra on 2026-12-14 (boot26), the old supervisor logged GPU host signal 9 and kept running.
   The guest then logged 3,130 failed GPU reconnects in `black.log`. The recovery change is host-tested only.

## Bridge adapters

The adapters (`ikernel_host/bridge.rs`; started once the panel is up, stopped first at the end):

- Panel link (`panel.rs`): at `ikernel: panel link on ADDR` in ikernel's output xnuhost connects once (no timer; a
  server that restarts says the line again). When `@oneios-scanout` and `ikernel-gpuhost` are active, `panel.rs`
  immediately sends `IDNP(1)` (`wire::no_pictures(true)`) so `ikernel` skips GPU-shown CPU downloads (`changed(true)`),
  and sends `IDNP(0)` if the GPU host exits; while `scanout_link` holds a DMA-BUF frame on KMS, `panel.rs` also skips
  `display::scanout_write` so software `IDFB` frames never contend for KMS planes. Otherwise each `IDFB` frame's RGBA is
  read into one buffer kept for the session and written into the panel's next DRM buffer by `display::scanout_write`,
  converted to B,G,R,X on a persistent strip pool
  in `runtime/core/src/strips.rs`. The panel uses up to three workers plus the caller.
  Each worker computes its own row range without allocating a list of strips.
  A failed strip still joins the frame before the caller can release its buffers. A frame of
  another size is drawn at the top left, cut to the panel. Every 10 s: `ikernel: panel frames N in 10 s (seq S, D not
  shown), convert avg/max A/M ms on T threads`. `IDPW`: `ikernel: panel power on|aod|off, refresh N Hz`, forwarded to
  `onebridges::brightness` (backlight + touch IC power, restored on exit; a power-key press wakes the touch IC). Writes
  to the link time out after 100 ms and end it. The [native boost policy](port-handoff/boot38-pacing.md)
  uses the IDPW and brightness states to distinguish active input from contacts during AOD.
  The [native AOD path](native-runtime.md#always-on-display-on-existing-v54-and-v68-registries)
  uses a single shared power mode for `IDPW`, frame acceptance and VSync. Its lit
  1 Hz message is the guest cadence. The panel driver controls physical refresh.
  On connect the host sends a 20-byte `IDCO` colour subscription even when scanout is
  inactive. The host loopback test consumes that record before closing the socket
  so TCP cannot reset the connection with the last wake in flight. It checks the
  callback and both panel flags after each 1 Hz, off and 120 Hz transition.

  The native adaptation of [iDroid #4156](https://github.com/tiann/iDroid/commit/43afe885d8d594a8f6fdb23a685858a15c43fc0c)
  shares one socket between reader and writer. Sessions 64 and 65 logged a panel
  reset followed by a broken pipe 57 ms and 4 ms later. A reset can make the peer
  address unavailable, so cleanup now identifies the socket by its shared handle.
  A failed write wakes the reader and the disconnected link releases its colour
  matrix. A replacement takes over only after the subscription write and reader
  startup succeed. A retired reader cannot clear the new matrix or change power
  or sensor settings. Host loopback tests cover TCP reset, failed send, reader
  startup failure and delayed teardown across a reconnect. Phone not booted for
  this change. On a subsequent boot, check that a panel reset ends the link
  without a later broken pipe and that reconnect restores colour and AOD events.
- Touch and side keys (`touch.rs`): /dev/input/event* read by one thread in one poll, nothing grabbed (the side keys
  still reach One UI's switch readers). The touchscreen's report buffer is allocated once when it opens.
  Multitouch protocol B: per SYN_REPORT one `IDTM` (the kernel's CLOCK_MONOTONIC
  stamp) and one `IDTC` per slot that changed (finger = slot, x and y 0..1 from the axis ranges); after SYN_DROPPED
  the slots are read again (EVIOCGMTSLOTS) and the difference sent. A touchscreen without `ABS_MT_SLOT` is read as
  protocol A (contacts ended by SYN_MT_REPORT, matched to slots by tracking id, an unlisted contact lifts; after
  SYN_DROPPED the cut frame is dropped and the next full frame decides; #509). Volume up/down and power: `IDKY`
  (consumer page 0xe9, 0xea, 0x30), no autorepeat. Lines: `ikernel: input PATH "NAME" touch (x .., y .., MT protocol
  A|B ...)|keys, not grabbed`, `ikernel: input: touch rotate N deg (...); Android's own mapping: ...` (the
  `touch-rotate` angle and the `.idc` `touch.orientation`, read only) and once `ikernel: input: first touch frame
  from PATH sent to iOS`.
  After sending power-down on a lit screen, the reader requests a bounded GPU and UI boost for
  the lock animation. A power press or accepted double tap from AOD requests the ordinary wake
  hold. Full display-off cancels the hold and defers boosting to panel wake. See the
  [native KGSL policy](gpu.md#native-ikernel-kgsl-idle-boost).
- Native interactive power (`kgsl_boost.rs`) follows guest display mode, scanout and
  thread QoS. Device-wide GPU busy can only extend a hold once per fresh guest demand.
  Such extensions release the UI CPU minima. A late frame within 250 ms of the last
  fast flip preserves the steady stream's busy thresholds. Input still boosts immediately.
  Isolated AOD ticks leave idle clocks alone. Critical case or battery heat releases
  the interactive CPU and GPU minima together. See [power controls and validation](port-handoff/ikernel-power.md).
  Following [the S23 Ultra wake report](https://github.com/akshaynexus/OneiOS/issues/470),
  the worker applies each eligible thread's minimum as it finds it. It verifies cached
  display and poster process names and parent chains back to xnuhost before using them,
  including after a long AOD interval. A stale entry forces discovery. The worker
  indexes children by parent and skips processes already visited. See the
  [scan timings and phone checks](gpu.md#native-aod-input-and-wake-latency).
- With the native Bluetooth socket available, the loader checks the 24C69
  `/usr/sbin/bluetoothd` dispatcher fingerprint before guarding its
  [missing H4 callback](hardware.md#native-bluetooth-h4-callback-on-24c69).
  The selected Mach-O slice must also have an empty optional callback slot
  and a populated close slot. Only the private process mapping changes.
  Reverting the runtime restores the original behavior.
  During [Bluetooth initialization](native-runtime.md#settings-and-bluetooth-power-changes-on-24c69),
  xnuhost watches the guest socket for hangup. Closing the session waits
  up to 250 ms for an outstanding Reset without sending a duplicate.
- Native network (`net_uplink.rs`) reports [Wi-Fi association](hardware.md#native-wi-fi-join-results)
  as soon as the supplicant completes the join. The worker checks the selection
  number on every queued callback. It also checks for a newer request when
  publishing the result so a correction during a radio call stays pending.
  The worker releases the queue lock before calling the radio or starting DHCP.
  Native `wifi.sock` operation 20 returns the last involuntary disconnection reason
  and peer for Apple80211 GET 29. Power-off and a new join clear the record.
  A directed scan that overlaps a wildcard scan keeps its target. The host
  rechecks the target and cache validity before completing delayed scan reuse.
  DHCP has a separate deadline and
  sends the address event after configuring the lease and routing. If the
  initial address request fails, the radio worker retries after 500 ms with exponential backoff
  up to 15 seconds. Link loss or power-off cancels the deadline. No second supplicant join is
  sent. Normal lease renewal and rebinding use the acknowledged T1 and T2 deadlines.
  An accepted Control Center disconnect clears the current network before
  the command reply. The Settings switch also changes the radio's logical
  power and clears discovery on power-off. Bytes 100–103 of the 104-byte
  Wi-Fi state reply hold a little-endian counter. It advances once per
  accepted power-off so clients can discard stale scans across a rapid
  off/on. Older hosts leave the word zero. The worker performs the matching
  radio operations in order. If a power change fails it reconciles the
  visible switch unless a newer request supersedes it.
  The [native scan protocol](port-handoff/wifi-autojoin.md#s26-ultra-on-24c69)
  carries up to 2,048 bytes of complete information elements per network. Each
  page still fits one 32 KiB control packet. The first successful BSD scan
  copy per process logs its size without network names or addresses.
  The control socket preserves the original SSID bytes through DHCP. In the
  `uplink.state` fallback, letters, numbers, spaces, dots, hyphens and underscores
  can appear directly in `wifi_ssid`. Other names use `wifi_ssid_hex` with two
  hex digits per byte, up to 32 bytes. The uplink summary logs only the SSID length.
  A private eventfd interrupts the worker's DHCP receive wait on leave,
  power-off, replacement join, loss of the selected link or teardown.
  This covers discovery, renewal and rebinding. The next association
  drains the previous wake under the command lock. A callback for the
  old selection cannot interrupt the new lease or publish a late address.
  [Temporary AP selection](port-handoff/boot41-bssid.md) lasts only through association.
  A protected network with a fresh, strong 5 GHz candidate can use it for an automatic join.
  If iOS supplies a WPA2 key without naming an AP, a stronger SAE-only radio
  no longer masks a fresh compatible WPA2 radio on the same network.
  The worker releases the selection before DHCP so roaming remains possible.
  On eligible links [idle AWDL discovery](port-handoff/boot42-awdl.md) reduces
  off-channel visits during a station transfer. Peer activity restores full discovery.
  The [native resolver](port-handoff/native-dns.md) uses an explicit `IDROID_RESOLV_CONF` or
  the atomically published takeover file. The file contains up to four distinct resolvers from
  the primary network. Offline it contains only a comment.
- Dual-stack Wi-Fi IPv6 and DHCP stability (host-tested and phone-booted on Galaxy S24 Ultra,
  SM-S928B, iOS 27.3 `24C69`, 2026-12-30: `mDNSResponder` reports `interface properties: {ipv4, ipv6}`,
  `attributes: {a-ok, aaaa-ok}`, and zero `SO_NOAPNFALLBK`/`SO_RANDOMPORT` errors):
  `net_uplink.rs` (`parse_ip6_routes`, `plan_ip6_commands_with_routes`) mirrors learned
  global/ULA IPv6 on-link prefixes and default routes on `wlan0` into table 208 alongside
  `fe80::/64` and `ff00::/8` (refreshed non-disruptively as SLAAC Router Advertisements
  arrive, and torn down cleanly on leave/return; IPv4-only links are unchanged).
  `bsd_if.rs` (`NecpRoutes`, `net_necp_interfaces`, `netsrc_source`) and `bsd_net.rs`
  (`necp_result`, `NecpSocketPath::sample`, `necp_socket_result`, `COPY_INTERFACE`) align
  `HAS_IPV6` (`0x2c`), `NECP_INTERFACE_FLAG_IPV6_ROUTABLE` (`0x2000`), `netsrc_source`, and
  native `AF_INET6` NECP flow assignment (`sockaddr_in6` TLVs 200/201 and viability),
  assigning `EVFILT_SOCK`-connected TCP flows on `getsockname`, `getpeername`, and
  `TCP_CONNECTION_INFO`/`TCP_INFO` as well as `SO_ERROR` and `IP_OUT_IF` so connected TCP
  flows report a local endpoint and viable state; `refresh_route` (`necp_uplink_ready`) holds
  NECP primary satisfaction while a live `network-dns.lock` publisher has not yet matched
  `network-v4` to the active uplink IP so early boot clients do not race ahead of DNS
  publication; `socket_option` also accepts verified Darwin options `SO_NOADDRERR` (`0x1023`),
  `SO_RANDOMPORT` (`0x1082`), `SO_DEFUNCTOK` (`0x1100`), `SO_NECP_LISTENUUID` (`0x1120`),
  `SO_WANT_KEV_SOCKET_CLOSED` (`0x1124`), `SO_NOWAKEFROMSLEEP` (`0x10000`),
  `SO_NOAPNFALLBK` (`0x20000`), and maps `IPV6_USE_MIN_MTU` (`42` -> Linux `63`).
  Native `net_uplink.rs` also honors `wifi-joined-scan` (`cache` reuses the last good wildcard
  scan for 120 s while `LINK_UP` and passes `NL80211_SCAN_FLAG_LOW_PRIORITY | LOW_SPAN` with
  fallback on active scans; `low` keeps the 8 s reuse window with low-impact flags; `plain`
  omits scan flags; host-tested and phone-verified on Galaxy S24 Ultra SM-S928B, iOS 27.3
  `24C69`, 2026-12-30), preventing `locationd`'s 6 s scans from forcing 5+ s off-channel
  full-band active scans every ~17.5 s while associated.
  In `userland/ikernel-dns/lease.inc`, when `idroid-dns` mirrors the routed Wi-Fi lease
  onto `State:/Network/Service/dev.idroid.en0/IPv4`, it marks the configured DHCP UUID
  service with `PrimaryRank=Never` while keeping its full address/router/DNS keys for
  `wifid` and Settings (and dropping `PrimaryRank` whenever user custom DNS or foreign
  services take over), preventing `configd`'s 127 s DHCP `'no server'` timeout from
  flipping `IPMonitor`'s `PrimaryService` and broadcasting global Network Configuration
  Changes.
- `AppleCredentialManager` OOL and host MIG buffer handling (host-tested and phone-booted on
  Galaxy S24 Ultra, SM-S928B, iOS 27.3 `24C69`, 2026-12-30: zero `acm: reject` lines in
  `xnuhost.log` and zero `ACMContextCreate failed: -536870206` errors in `ioslog.txt`):
  `runtime/ikernel/src/iokit/acm.rs` (`acm::call`, `acm::respond`) reads host MIG request
  buffers directly (only calling `copy_in` for guest-range pointers) and supports out-of-line
  input and output buffers (`ool_in`/`ool_out`, up to 64 KiB via `copy_in`/`copy_out`) for
  `io_connect_method` (MIG 2865) instead of rejecting real `mig::dispatch` requests and
  `> 4096`-byte `IOConnectCallStructMethod` replies with `kIOReturnBadArgument`
  (`-536870206`), unblocking `coreauthd` (`ACMContextCreateWithFlags`, `SEPControl`,
  `GetEnvironmentVariable`), `ctkd`, `akd`, and `devicecheckd`, with a bounded (first 8)
  diagnostic line on remaining rejected ACM wire shapes (headers/sizes only, never
  credential payloads).
  On a legal 5 GHz AWDL home channel the [native idle scheduler](port-handoff/boot39-awdl.md)
  splits duplicate wildcard visits across passes. On the S24 Ultra,
  [Wonder's station slots](airdrop.md#listening-on-the-station-channel) alternate with
  the search pass, so the radio can listen across all 16 phases. The
  [passive surveys](port-handoff/boot43-awdl.md) release the shared radio
  after a full sweep or earlier when a download starts. Explicit discovery, peer traffic and
  service registrations use the full schedule. The [socket path](port-handoff/boot39-throughput.md)
  preserves TCP receive autotuning when Linux would clip a large buffer request.
- Motion sensors (`sensors.rs`) use the same SSC worker as the environmental sensors.
  On Always On Display, the [active motion subscriptions](hardware.md#native-motion-during-always-on-display)
  select which streams stay open. A new `IDSR` during AOD takes effect without waking
  the display. Full Off still pauses the hub and On restores the configured streams.
  If the brightness bridge declines AOD on an LCD or with `ONEIOS_AOD=0`,
  the host applies Off to the sensor hub, GPU and control status. The bridge sends
  only the motion samples requested with `IDSR`, at most at the requested rate
  (`IDTM` + `IDSN`). The accelerometer gives the gravity vector in g (face up z = -1),
  the gyroscope rad/s and the magnetometer microtesla. Orientation (sensor 5) is sent when it changes, from
  gravity with iDroid's 60-degree hysteresis, whenever iOS asks for it (backboardd does at boot), even with
  DeviceMotion off. From portrait or landscape, entering face-up or face-down requires two consecutive matching
  motion frames. First delivery, lift from flat and in-plane rotation remain immediate. DeviceMotion (`IDDM`) from a Mahony fusion of the accelerometer and gyroscope, at its interval.
  The compass's motion (`IDCM`, sensor 7 in `IDSR`) is a north-referenced fusion with the magnetometer and the hub's own
  calibration of it (`mag_cal`); without a calibration nothing is sent. Proof lines: `sensors: magnetometer calibration
  status N of 3` and `sensors: iOS asks CompassMotion every N us`.
- Battery and torch (`devices.rs`, `unixlink.rs`): ikernel makes `battery.sock` and `torch.sock` in its scratch folder
  with no line. xnuhost watches the folder with inotify from before ikernel starts; when a socket appears it takes a
  shared `flock` on `PATH.lock` (the listener holds it exclusive from its bind to its `listen()`), then connects: no
  retry, no timer. Battery: onebridges::battery (nodes or health HAL; it wakes on change) as `IDBT`, the first report
  at once (ikernel waits up to 2 s for it before launchd). On SM-S918, SM-S928, SM-S931, SM-F946 and SM-S948, `IDTR` prefers the camera
  server's shared `bin/oneios-camera` helper and `IDTS` reports the rear flash strength steps. Other models try
  direct sysfs first. The flashlight choice is independent of the S24 Ultra's network and thermal policies.
  Disconnect releases the flashlight. See [backend selection and verification](../runtime/bridges/camera/README.md).
- Wi-Fi and Bluetooth: the Wi-Fi worker cancels delayed scan completions and rejects
  pending joins while powered off. The Bluetooth link retires tracked connections after
  a successful controller reset completion, including new connections that arrived
  while the reset was pending. Native controller and Skywalk startup summaries cover
  the first 32 commands to include flow control and erroneous-data reporting.
  See [the S23 Ultra Settings watchdog](hardware.md#native-bluetooth-startup-and-settings-on-sm-s918u1)
  for the local readback rule and the limits of the original trace.
- At `ikernel: audio link on ADDR`, xnuhost reads the `IDAU` format and waits for a complete frame before
  starting AAudio output. Native 48 kHz stereo S16 requests PCM passthrough in `AU_START.reserved`.
  The audio thread can wait up to 20 ms for a whole packet on a busy helper socket. Mono is doubled.
  Unsupported formats are drained. The [takeover speaker handoff](hardware.md#ikernel-takeover-speaker-handoff)
  sends unscaled stereo with the exact `IDVL` level in `AU_NATIVE_LEVEL_PCM`. The helper applies that gain
  once. For ordinary `AU_PCM`, xnuhost has already scaled the samples.
  A [broken speaker socket](hardware.md#recovering-a-disconnected-native-speaker) can be replaced while
  the guest keeps the same `IDAU` connection. Each replacement gets START and the rejected packet.
  A busy socket keeps its helper. Bridge shutdown retires the speaker so late PCM cannot restart it.
  Deploy matching switch script, display dex, `bin/xnuhost` and `bin/oneios-audio` for the handoff.
- The microphone (`mic_link.rs`, 2026-12-18): with the device readers, before ikernel starts, xnuhost makes
  `mic-pcm.fifo` and `mic-demand.fifo` (0600) beside `ikernel-root`; ikernel gives them to audiomxd as
  `/dev/idroid-mic-pcm` and `/dev/idroid-mic-demand`. The worker discards stale FIFO
  data before exposing the link, then asks a dedicated `bin/oneios-audio` process to
  prepare a stopped 48 kHz mono AudioRecord. Only input demand starts recording.
  Every 5 ms of mono samples is written as stereo S16LE with a two-cycle queue bound.
  After 200 ms without demand the worker drains the unread PCM and stops capture.
  A failed STOP or a disconnected helper releases that socket. If an idle helper
  died, the first new request can start a replacement. Session exit removes both
  FIFOs. `ONEIOS_IKERNEL_MIC=0` skips the FIFOs and helper entirely.
  `ONEIOS_IKERNEL_MIC_HEADROOM_DB` (default 18) sets the headroom.
  Stage xnuhost and the audio helper together. See [microphone checks](../drivers/audio/README.md).
- Zero-copy GPU scanout link (`scanout_link.rs`, `runtime/ikernel-gpuhost/PROTOCOL.md`): bound and listening on
  `@oneios-scanout` (`AF_UNIX`, `SOCK_SEQPACKET`, 64-byte packets + `SCM_RIGHTS`) before `ikernel-gpuhost` starts.
  With `ikernel-hdr=1`, [native HDR presentation](hdr.md) negotiates AB30 and tests a disposable
  buffer before the first swap. Color transitions commit synchronously with the frame and restore
  the connector on SDR, blank or teardown. The following describes steady-state flips.
  Replies `READY` (`SHOWING` + panel `refresh_mhz`) to `HELLO`; imports each `BUFFER` dma-buf once via
  `PRIME_FD_TO_HANDLE` + `ADDFB2` (with modifier when non-linear, AB24 -> XB24 fallback, modifier logged once per
  buffer) and caches it by 64-bit buffer id; flips each `FRAME` via non-blocking atomic KMS with plane acquire fence
  (`IN_FENCE_FD`, falling back to Qualcomm `msm_drm`'s `input_fence`, resolved and logged once per plane) and
  CRTC/connector out-fence (`display::flip_dma_buf`), releasing the replaced frame via `RELEASED` carrying the replacing
  commit's out-fence (or mailbox-skipping an older pending frame on `EBUSY` with its own acquire fence, clearing any
  already-signaled `last_out_fence` to back off instead of spinning); destroys framebuffers and closes dma-buf fds on
  `FORGET`, disconnect, or stop (after restoring the dumb framebuffer). `ikernel-gpuhost` inspects Qualcomm gralloc's
  `private_handle_t` (`magic == 'gmsm'`, `PRIV_FLAGS_UBWC_ALIGNED`) matching Mesa Turnip's `u_gralloc_fallback.c` so
  UBWC buffers carry `DRM_FORMAT_MOD_QCOM_COMPRESSED` rather than `LINEAR`. No pixel is read, written, or copied on the
  CPU.

Tests: `cargo test -p xnuhost --lib ikernel` and `cargo test -p xnuhost --lib display::scanout_kms_tests` (the codecs,
the settings, `--driver` auto-detection and `off`/directory overrides, `LD_LIBRARY_PATH` construction, the command line,
the CPU list and affinity, the child's limits and log pipe, the stop states, the
process tree, the scanout link protocol/mailbox/fence lifecycle, the KMS `IN_FENCE_FD` flip arrays, and
`config::tests::ikernel_engine_has_no_ram_block_and_no_caps`).

### 2.10 ikernel mode (`engine=ikernel`, `--mode ikernel`)

In runtime 0.1.127, iKernel could stall at “Loading kernel” while publishing FairPlayIOKit
([Galaxy S25 report #680](https://github.com/akshaynexus/OneiOS/issues/680)). The registry builder
called `load()` again and waited on its own `REGISTRY_LOCK`. It now reads the Data store identity
directly from `IODeviceTree:/arm-io/data-store` in the tree under construction, with the same
`ONEIOS_DATASTORE_UUID` and `ONEIOS_DATASTORE_SHA256` fallback. Other readers still wait for
the complete registry. A runtime update suffices without an image rebuild or settings change.
To verify a phone boot with FairPlay enabled, check `xnuhost.log` for
`oneios-fairplay: FairPlayIOKit started in software` followed by `guest ready: first frame (it has content)`.

The [native GNSS link](hardware.md#native-gnss-availability) retires pending
fixes when its last reader disconnects or the HAL dies. The next reader
starts a fresh session. The OGNS accuracy hint is independent of interval.
The HAL receives the strongest setting among live readers.

For a Galaxy S25 FE iOS session the host requests the [SpringBoard startup guard](native-runtime.md#s25-fe-springboard-startup).
iKernel limits it to the initial SpringBoard on 24C69 and claims it only when the helper is present.
Adding `oneios-s25-fe-boot-guard=0` to the guest boot arguments disables it. Existing BackBoard recovery,
the return guard and the 55 °C battery limit are unchanged.

With the rootless bootstrap enabled, xnuhost maintains the package app mounts for the current takeover.
A guest root process can send a single bundle basename through `/dev/oneios-appmount`. xnuhost opens
the bundle under the pinned package directory and mounts it read-only at the corresponding
`/Applications` path. It rejects occupied paths that belong to other apps and removes its mount
views when the session ends. Runtime attachments use Linux `open_tree`, `mount_setattr`, and
`move_mount` so the view is read-only before it becomes visible. See [Jailbreak support](jailbreak.md).

On older ARM hosts iKernel follows iDroid's `AT_HWCAP` checks and first-trap instruction
replacement. The native SIGILL handler also uses the register-only A13 implementation
in `runtime/xnuhost/src/arm64_emu_a13.rs` for missing SIMD operations, including half-precision
vector comparisons and indexed multiplies. Hosted memory and system instructions stay in
`arm64_emu_a13_host.rs`. Native execution needs no CPU model list or per-build instruction table.
When `HWCAP_FPHP` is missing, the same page rewriter replaces half-to-integer and half-to-half
register moves with ARMv8.0 lane-zero moves. The reverse integer-to-half direction still uses
the emulator to mask the high bits. The startup line `isa_compat:` lists the detected gaps.

In a standalone GSI, the first service launch after an `androidboot.bootreason=TZ-xpu-uio`
reset records the Linux boot ID in `session/treble-xpu-boot` and returns before GPU startup.
This leaves ADB available for recovery. A subsequent `oneios-tool phone gsi service start`
in the same Linux boot can start the updated runtime. The guard never changes slot metadata.

The optional `--turnip-sysmem-once` start creates an empty `session/turnip-sysmem-<boot-id>`
directory. The GPU launcher removes it atomically before choosing the Mi A3 Turnip preset.
Only the current Linux boot ID matches. An explicit driver environment still wins.
The alternative `--turnip-auto-once` uses `session/turnip-auto-<boot-id>`
to select uncompressed automatic tiling for one start. The GPU launcher
consumes both markers on a conflict and keeps the system-memory preset.

On the Mi A3's native 720x1560 mode at 2x, the supervisor passes both
`--panel 720x1560@283` (measured physical density, overridable with `ikernel-ppi`)
and `--phone-display 720x1560@2` (UIKit backing scale). The Rust iDroid port accepts
360 and 406 point widths and even-point heights through 21:9. At launch the scale
feeds the device tree's `/chosen/display-scale` and a changed mode invalidates the
generated MobileGestalt display cache. Panel resolution and touch axes stay unchanged.

The iOS framebuffer shim also publishes `IOMFBDisplayRefresh` at 60 Hz.
As in iDroid, minimum and maximum are both 400,000 Mach ticks at 24 MHz and
the two variable-step fields are zero. This describes the fixed display mode.
Use the scanout and KMS measurements to check actual frame delivery. Higher
refresh modes retain the previous APT timing.

The Mi A3 profile defaults to a conventional notch. iKernel omits
`island-notch-location` from the in-memory product node. For a 720x1560
conventional notch at 2x, the product node also describes the 360x780-point
artwork grid and a 75-pixel corner radius. The `-notch-2340` marker replaces
`-notch` for this geometry and refreshes the cached traits once on upgrade.
`ikernel-dynamic-island=1` keeps the firmware's original product traits.
The Mi A3 Treble GSI selects `sysmem,noubwc` on staged Turnip. Use
`ikernel-turnip-uncompressed=0` for the previous `nocb,sysmem` path.

On this phone, default QoS in SpringBoard and backboardd retains CFS nice -8.
Utility and background QoS still lower priority. Each image selects its scheduling
tier at exec and children inherit it until exec. On kernels rejecting the clamp
ABI with E2BIG, xnuhost stops repeating the UI thread scan. The thermal limits,
KGSL floor control, realtime policy and Android fallback are unchanged.

On phone boots a host thread in launchd handles threshold-based memory-object
collection for all guest processes. A shared futex coalesces requests while
the worker checks mappings. This keeps a scan of every guest process's maps
out of ordinary shared-buffer allocations. Entry generation and port checks
still guard reclamation. Exhaustion still triggers an immediate synchronous
scan, and startup falls back to inline collection if thread creation fails.

The loader reserves nearby atomic and RCpc2 stubs after mapping every Mach-O segment.
It serializes publication with page replacement and fork so a child inherits both the branch
and its target. Only equivalent loader rewrites survive shared-cache reuse. Guest writes
still force a remap. The commpage uses the cached `hw.ncpu` count so forked launchers do
not reenter bionic stdio to open `/sys/devices/system/cpu/possible`.

On the Galaxy S26 Ultra, the native control link accepts an optional string `request_id` in
`privacy_display.request` and echoes it in `privacy_display.response.json` on success or error
for a decoded request. The [companion app](../userland/OneiOSApp/README.md) uses that ID to
ignore replies from earlier updates.

Before hiding Android data, the native iOS switch runs `xnuhost --prepare-wifi-picker` once.
It extracts eligible names, security flags and hidden flags from Android shared and user 0 Wi-Fi
XML stores to `control/wifi-choices.json` (0600, read-only in the session, removed on return).
The native control link accepts `import_wifi.request` with action `import_wifi` and a nonempty
`request_id` up to 64 bytes, then returns the ID and network choices (`ssid`, `secured`, `hidden`) in
a mode 0600 `import_wifi.response.json`. The [UIKit picker](userland.md#import-a-saved-wi-fi-network)
removes the matched reply. Only the count is logged. The guest never receives the Android store.

The native control link accepts `touch_rotate.request` (`action: touch_rotate`, `degrees` 0, 90, 180 or 270,
optional `request_id`; issue #520) in an iOS touch session: xnuhost turns the session's touch to that angle at once
and saves `touch-rotate=N` in the separate `config/xnuhost.conf`, then writes `touch_rotate.response.json` (`ok`,
`degrees`, `saved`, `message`, echoed `request_id`). `telemetry.json` publishes `touch_rotate` (`available`, `degrees`).
The native control link also accepts `pen_button.request` (`action: pen_button`, required `mapping`
one of `none`, `action_button`, `media_play_pause`, `media_next`, `media_previous`, `volume_up`,
`volume_down`, `mute`, optional `request_id`) and writes `pen_button.response.json` (`ok`, `mapping`,
`message`, echoed `request_id`). The host publishes the current state as `pen_button` in
`telemetry.json` (`available`, `action`). The mapping is kept for the current session (starts at
`none`) and is consumed by the native pen reader: side-button `BTN_STYLUS` edges trigger the selected
media/volume key, the press-and-hold Action Button, or the host speaker Mute/Unmute toggle. Button edges
are delivered in order, including when one device read returns several reports. Availability requires
both the pen reader and the button worker; ending the session releases a held action.

For native sessions xnuhost passes the configured `ram-session-reserve` in bytes as
`ONEIOS_RETURN_RESERVE_BYTES` to iKernel. The guest's `TASK_VM_INFO` and
`os_proc_available_memory()` reports subtract that reserve from host availability.
Standalone runs default to 1792 MiB. This is a reporting limit. No RAM is allocated
by these queries. See the [memory and process backports](port-handoff/idroid-next.md).

The OneOS switch checks the effective `ikernel-root` before stopping Android.
In the mount namespace `/data/ikernel-root` means `/data/local/tmp/oneios/ikernel-root`
outside it. In the switch's session layout, xnuhost translates the app's
`/data/local/tmp/oneios/` prefix to `/data/` for both `ikernel-root` and
`ikernel-scratch` before OS detection, bridge setup and launch. This keeps
[OneMacOS](macos-ikernel.md#41-setting-up-on-the-phone-oneos-app-onemacos) on the
same root that preflight checked. A read-only check runs `bin/ikernel --root DIR --check-root` for existing
installations. An empty or absent default root can be [prepared from a staged V54
image](building.md#first-ikernel-switch-on-iphone182-24b156). Only the actual switch
does this. It then restarts preflight to check current power, temperature, space,
image and session state. A matching existing V54 installation gets its bundled guest
update through the same path before takeover. The normal return path and hosted
switches are unchanged.

An installed iPhone18,2 root can start without a hosted image. This requires
`engine=ikernel`, the default `/data/ikernel-root`, and **all four** hosted entries
absent from the stage (`image/`, `image.conf`, `image.ids`, `image.sha256`). A
partial set still goes through hosted verification. The switch checks ownership,
the APFS signature on `disks/disk0s1` and both volume markers. It takes the iOS
version from the installed build confirmed by `update-v54 --check` (27.2.1 for
`24B156`, 27.3 for `24C69`). The loader check in `prepare-v54 --check` must also
pass. Only a guest update or storage refresh may run before a fresh preflight.

The session still passes `--image /data/image` to xnuhost. The mount step skips
the absent directory. In iKernel mode xnuhost uses the parent path to find
`/data/config/xnuhost.conf` and the installed root. Scratch stays under
`/data/data/ikernel-scratch`. The switch creates no replacement image and
does not erase the root, disks or scratch. Restore a complete image for hosted
XNU or a new installation. Host fixtures covered both builds and config lookup.
No phone boot was run for this change.

The native iPhone runtime serves positional file I/O for the MediaToolbox disk cache.
Each participating process starts one file worker on first use. It parks when there
is no work. Overlapping Mach receive watches keep distinct registrations, so deleting
an older dispatch source leaves the replacement subscribed. See the
[Boot 45 playback investigation](port-handoff/boot45-playback.md) for validation,
remaining limits and the stopped-root file test.

## Native services

### Native iKernel route lookups

The guest's PF_ROUTE `RTM_GET` replies include the selected interface, route
prefix and source address. Scoped queries select the longest matching prefix
on the requested interface. A split tunnel has no implicit default route.
Wi-Fi and cellular report a default route only when the selected interface
has one. Local-only Wi-Fi can still reach its connected subnet when the
subnet mask is known. Missing routes return an error in the reply. These
lookups leave Android's routes unchanged.

### Native iKernel VPN shutdown

After the supervisor reaps the guest, it checks both IP families for orphan
VPN rules. A rule must carry Linux's `FIB_RULE_OIF_DETACHED` flag and match
the private protocol, priority, interface name and per-unit table. Live
interfaces and rules with additional selectors stay untouched.

### Native iKernel extended attributes

The native filesystem stores guest extended attributes in Linux's `user.*` namespace.
`listxattr` and `flistxattr` return the guest names without that prefix and omit
iKernel's private ownership, mode and document metadata. The path form honors
`XATTR_NOFOLLOW`. A zero-sized buffer requests the required length, and a short
buffer returns `ERANGE`.

Happ stores subscription attributes on its subscription directory. Returning an
empty attribute list prevented the app from reading them after a successful
download. The regression test `path::tests::extended_attribute_lists_expose_only_guest_names`
checks path and descriptor queries, buffer errors and private attribute filtering.

On the Galaxy S25 Ultra (SM-S938B), the test passed on Android and the rebuilt
iKernel exposed `Subscription.Attributes` in the guest. Happ displayed the
subscription and its refresh logged HTTP 200, 12 servers and `UPDATED subscription`.
The VPN tunnel itself was not tested.

### Native iKernel modem bridge

In Takeover, a guest power-on request starts QMUX1 discovery on the modem worker. The link comes
up when QRTR advertises a Network Access Service (NAS) endpoint on an open pipe. Carrier
registration is a separate result. Only an explicit interface open assigns a `baseband.sock`
owner. `xnuhost` ignores writes and closes from a replaced connection. The native bridge filters
shared eUICC slot metadata. See [cellular validation and limits](cellular.md#native-ikernel-euicc-boundary-takeover).

On a native V54AP root with a host firmware manifest and a verified
24B156 or 24C69 shared cache, the CommCenter child
can request this discovery before entering dyld. The host must complete an actual
NAS request on the operating transport to select [host-managed modem startup](cellular.md#host-managed-modem-startup).
This does not assign the QMUX channel to the platform connection. The native
worker retains its own NAS watcher while powered. Closing a guest PCI interface
releases its clients without repeating the NAS startup request on reopen. Power-off
releases the watcher. A rejected power request returns `-EAGAIN` without changing
the power preference. See the [Boot 37 QMUX lifetime analysis](port-handoff/qmux-lifetime.md).

The [SCG13](s22.md) and [NX809J](redmagic.md) rows retain the automatic
profile's iKernel takeover and hardware Metal checks. Both advertise
`engine=ikernel metal=required` in `--host-info`. Preflight rejects an
incompatible engine or missing GPU host before stopping Android.

For [native packet data](cellular.md#native-packet-data-on-s25-ultra-and-s26-ultra),
xnuhost checks the live Android properties and selected profile before passing
`ONEIOS_S25_PDN=1` to iKernel. In addition to the matched S25 Ultra and S26 Ultra,
the flag covers the S23 Ultra, [S24 Ultra](cellular.md#s24-ultra-packet-data-in-ikernel)
and named or automatic REDMAGIC NX809J sessions with explicit `native-cellular=1`.
The S24 Ultra requires the `galaxy-s24-ultra` profile and live `SM-S928*` / `e3q` /
`SM8650` together. It stays off by default. `ONEIOS_S25_PDN=0` disables the fallback
while keeping the modem bridge available. Other launches receive zero. The two guest proxies share
the backend session's bearer. Data and radio requests use the same worker
queue as channel operations. The baseband server joins the worker and
releases the bearer before the network manager stops.

### S26 Ultra baseband descriptor

The SM-S948B experiment publishes the guest baseband descriptor only after the native cellular worker starts and the existing eligibility checks pass. It uses the scalar descriptor variant, without importing device-tree links or opaque firmware configuration. See [cellular.md](cellular.md#opt-in-native-radio-on-the-galaxy-s26-ultra).

### Native AirPlay sender

In `--mode ikernel`, [HEVC screen mirroring](port-handoff/airplay-mirroring.md)
uses MediaCodec rate control inside `avconferenced` on verified 24B156 and
24C69 builds. This is a private change made by the loader at exec, conditional
on the existing VideoToolbox bridge. No other process inherits it across exec.

## Media and performance

### Native camera stream changes

The camera link validates a new stream before preempting the active one.
Each pending start has its own acknowledgement. Controls replay after
startup, repeated zoom values coalesce and preview processing reuses
parallel workers. A short socket write retains the frame and advances
the offset without copying the unsent pixels. See [V54 camera routing](hardware.md#v54-native-camera-routing-on-the-galaxy-s24-ultra).

The native link keeps the requested V54 role separate from the camera that
actually opened. When a role is missing it prefers the closest wider lens
on the same side and converts the guest's lens-relative zoom. A 5× request
on a 3× lens starts at 5/3 digital zoom. A 3× request on a phone with
wide and 5× starts on wide. Switching back resets the crop even if both
requests use the same physical camera. The backend limits zoom to its
supported range. Digital zoom cannot add a missing ultrawide field of view.
Restarting the same lens replays its calibrated zoom before autofocus.
Consecutive zoom commands share one pending ratio. Shutters, lens switches
and other commands first flush that ratio.

The helper groups telephotos into two roles by 35 mm equivalent focal
length. The native link compares each telephoto's equivalent focal length
with the wide camera's at stream start and on lens changes. When the
ratio differs from the nominal stop by more than 10%, it corrects the
digital crop. A 2× lens needs 1.5× digital zoom for a 3× request and a
4× lens needs 1.25× for 5×. A physical 6× lens cannot widen to 5×.
It reaches 6× at its native crop and needs 1.25× digital zoom at 7.5×.
Missing focal lengths retain the nominal stops. The rounded SM-S928B
inventory in `out/camera16/boot10final.log` (22, 61 and 113 mm) falls
within the tolerance, so 3× and 5× keep their native framing.

The Galaxy S24 Ultra inventory in `out/session-logs/wall326/final12.log`
reports 4080×3060 stills for wide and 5× and 4000×3000 for the other
three roles. The first stream fixes the socket's output dimensions.
When a later NV12 photo has a different size, parallel workers resample luma
and chroma at pixel centres with bilinear interpolation. A change in
aspect ratio crops the centre, including when a 16:9 preview supplies
a 4:3 fallback photo. A preview fallback still has only preview detail.
Matching sizes keep the existing copy or rotation path.

On `camera.sock`, a provider can send the single byte 2 to request
preview feedback. Older servers ignore it. An opted-in provider receives
tag 2, the actual role byte and one little-endian 32-bit result before
the first preview and whenever these values change. The record shares
the next frame's socket write. Tags 0 and 1 keep their existing timestamp
and NV12 layout. A lens switch replays an active single-shot focus request
after the metering region, leaving cancelled and continuous scans alone.

The provider can also send byte 3 to request sensor RAW16 stills.
iKernel writes the camera selector before the provider's open returns,
so the server accepts initial options for up to 40 ms after the selector,
including helper setup. Incoming options and Stop wake it immediately.
A late request applies on the next physical lens switch. Setting
`ONEIOS_CAMERA_RAW=0` in the xnuhost environment before opening the
connection keeps the NV12 still path. Lenses without a negotiated RAW
output continue to use tag 1.

Tag 3 carries a little-endian 64-bit timestamp in nanoseconds, 32-bit
sensor width and height, 128 bytes of calibration metadata and two bytes
per Bayer sample in original sensor order. Metadata offset 124 gives the
clockwise rotation in degrees as a little-endian 32-bit integer. The host
retains the original connection dimensions for NV12 outputs and sends
the sensor payload directly from the ring snapshot. The guest processes
the samples and returns command `0x24` with one status byte. The host logs
`ikernel: camera: RAW16 guest render ok (Apple CIRAWFilter)` for 3 or
`ok (Apple CIImage DNG)` for 4. Status 1 means the guest fallback used
vImage, 2 means it used software and 0 signals a render failure. The
host accepts one acknowledgement per RAW frame. Check the resulting
photo in Photos separately.

Host-tested with `cargo test -p xnuhost --lib ikernel_host::camera_link::`
in `runtime/`. For phone validation check `switching active role` and
`role … started` with the negotiated still dimensions, verify the
helper's `ZoomRatio` on phones missing a telephoto, and compare framing
and straight edges in saved images before and after switching lenses.

For a native update, keep `xnuhost`, `oneios-camera` and `camctl` together.
The [V54 sync](building.md#updating-native-v54-camera-support) reads available
lens roles and geometry before building the guest profile.

### Native thermal and network reporting

On SM-S928, iOS and the control report use the [enclosure warning](../runtime/bridges/thermal/README.md#native-s24-ultra-enclosure-warning).
Background backoff and the host thermal log retain the aggregate pressure.

On SM-S938 or pa3q, the [native S25 Ultra background policy](../runtime/bridges/thermal/README.md#native-s25-ultra-background-work)
requests a 1 s sensor interval. The 0.1.92 report with this profile's detailed
CPU accounting showed the SoC rising from 60.2 to 103.8 °C between 5 s
samples. Backoff covered 2,134 background threads at that point and 2,442 at
105.4 °C five seconds later. The SoC then fell to 89.2 °C. A separate rise to
104.6 °C preceded the GPU host's out-of-memory errors and abort.

The background ceiling reaches 192 at SoC heavy pressure and refreshes while
hot, with a 1 s sustained heavy dwell before clamping and a 5 s cooldown
before releasing so brief video/UI spikes do not oscillate `/proc` scans;
trapping pressure remains immediate and descendant scans run on a dedicated
worker thread off the thermal loop. Foreground media, Now Playing, Live
Activity/widget, camera and audio processes (`MediaRemoteUI`, `mediaremoted`,
`WidgetRenderer_`, `chronod`, `MobileSafari`, `com.apple.WebKi`,
`cameracaptured`, `Camera`, `coreaudiod`, `avconferenced`) stay excluded from
background clamps. On all native profiles, cooldown or a foreground promotion
restores each thread's prior ceiling. If another scheduler changed the
ceiling during backoff, its value becomes the new baseline. Host tests cover
these changes, the reported temperature sequence, new thread coverage and GPU
exclusion. On-device temperature reduction remains unverified.
Look for `read every 1000 ms` and
`bg backoff heavy (uclamp.max 192` when the SoC crosses 95 °C. Compare
the peak SoC and case readings, frame delivery and One UI return with the
same workload. Setting `ONEIOS_THERMAL_SOC=95,105` explicitly restores
the previous native cadence and backoff at those thresholds.

The December 15 [cold wallpaper check](port-handoff/turnip-scratch.md)
on SM-S928B used this build of xnuhost. Its existing heavy policy applied
`uclamp.max 320` to 1,681 background threads. After cooldown the host
reported restoring 1,667 threads to their previous ceilings. One UI
returned in place with SELinux enforcing. This run did not exercise
the S25 Ultra policy.

The [guest lease publisher](port-handoff/boot47-wifi.md) and
[AirLink subscription handling](port-handoff/airdrop-boot47.md) cover separate
paths for infrastructure Wi-Fi and peer discovery.

### Native direct scanout on SM-S928

The separate `ikernel-home-grid` setting is read by V54 guest preparation
before takeover. It defaults to enabled for the [S24 Ultra Home grid](../userland/ultra-island/README.md#home-screen-grid).
Setting it to `0` keeps the stock layout. It does not change panel resolution,
refresh rate, display scale or the artwork subtype.

For the custom GPU driver, xnuhost supplies `IKERNEL_SCANOUT_UBWC=1`
when the environment has no override and `ikernel-scanout-ubwc` is on.
Setting `ikernel-scanout-ubwc=0` forces linear allocation. Other models
retain their allocator policy. See [GPU notes](gpu.md) for validation.

On every phone with a staged GPU driver, `ikernel-swap-pacing=1` (default) lets
BackBoard wait at SwapBegin for the display worker to take a pending
unfenced frame (previously gated to S24 Ultra only; S24 Ultra behavior is
unchanged; issue #444, host-tested, not phone-booted on Fold5). Set
`ikernel-swap-pacing=0` to restore unrestricted submission. An explicit setting
takes precedence over the inherited `IKERNEL_SWAP_PACING` value. The
[native runtime](native-runtime.md) describes the timeout and counters.

On every phone xnuhost sets `IKERNEL_QUEUE_DISPLAY=1` in the GPU host
unless inherited, so the window's copy is queued behind the frame's
submitted writers. `ikernel-features=-queued-present` sets it to `0`:
the window read then waits for the GPU to finish, and iKernel waits
for the render's event before it presents. Before the December 19
iDroid update only the S24 Ultra with pacing had this.

### iDroid features

`ikernel-features=LIST` (xnuhost.conf) turns changes taken over from iDroid off (`-name`) or on (`name`), separated by
commas; the last word on a name counts. The table records defaults for the December 19 iDroid update. The features had no phone validation at that point. xnuhost passes the list to iKernel in `IKERNEL_FEATURES`. Follow the [current validation rules](../CLAUDE.md#verification) before shipping a default change.

| Name | What it does | iDroid |
|---|---|---|
| `port-limit` | A Mach send to a port with 1024 queued messages waits, or times out, instead of growing the queue | #3310 |
| `fault-handlers` | A program's own signal handler gets its faults; without it a fault always ends the process | #3662 |
| `queued-present` | A swap goes to the GPU with its render's event, and the window's copy runs behind the render on the GPU's queue. Without it iKernel waits for the event, then the GPU host for the writers to finish | #3422 |
| `qos-policy` | A thread's nice follows the QoS it sets on itself, the override its work item carries, and the background, realtime and fixed-priority policies set on it, inside the program's tier (`nice -8` at best). Without it only a QoS set on itself counts | #3177 |
| `compass-motion` | iOS finds the two compass motion services its maps and Compass app take a heading from. iKernel adds them to the registry it loads, so no new image is needed. Without it only the raw magnetometer is there | #3721 |
| `soft-pacga` | On a phone whose cores have no PACGA, or disagree on it (two children ask every core before the first program), the shared cache's 732 PACGA become branches to stubs that compute the code with a key of iKernel's. Nothing changes on other phones. Without it a missing PACGA is answered trap by trap, and disagreeing cores are left to the processor | #3441, #3768 |
| `home-cores` | From a touch until the compositor begins its next frame, 80 ms at most, the main thread of SpringBoard runs on the faster of the cores it may use. It stays inside the cpuset and the frequency limits of the moment, and gets its own cores back after. Nothing changes on a phone whose clusters are equally fast. A foreground iOS app can also use its permitted fast cores during cold launch for at most 1.5 s. Explicit per-program affinity takes priority | #3668, #5192 |
| `tsd-reads` | The shared cache's reads of the thread pointer take it from iKernel's own thread record through a stub, not from x18, which some callers use as a scratch register. Which instructions are reads is in `idroid-tsd-ADDRESS` beside the cache, written by `oneios-fwprep` when it prepares the cache; a root installed before has no index, and there libSystem and the Objective-C runtime are searched instead | #3605 |
| `export-remap` | Memory that `mach_vm_remap` gives a second address moves into a file that a memory entry can name later. Without it such memory stays in a memory file of the process, and an entry made of it separates the two addresses | #2977 |
| `frame-hint` | Performance hint sessions for the GPU host's and iOS's frame threads (compositor render/swap threads, SpringBoard and app main threads) against three quarters of the refresh period, via Android's `performance_hint` service or directly through the vendor's `IPower/default` HAL when `system_server` is stopped. Sessions close on `SIGHUP` when return to One UI starts and on `SIGTERM`. Without it `xnuhost` passes `--no-frame-hint` to `ikernel-gpuhost` and iKernel sends no `FRAME_THREAD`. A verified foreground app can request headroom before its first frame | #3081, #3623, #5192 |
| `guest-oom-first` | ikernel, and so every iOS process, starts at `oom_score_adj` 800 (only ever raised); the GPU host and xnuhost keep the session's 500. When the host runs out of memory the kernel's OOM killer takes an iOS process (survived as a jetsam kill) before the GPU host, whose end ends the session (S23 Ultra, #527, #531, #551). Host-tested only | OneiOS |

During continuous contact with a confirmed interactive GPU floor, the
native KGSL watchdog skips redundant `touch_wake` writes when both input
and scanout were seen within 25 ms. It still checks the thermal floor at
the existing cadence. Gaps in either stream restore the usual wake policy.
This change was host-tested after boot G.

### Native transition measurements

For touch slot zero with benchmark tracking IDs 31000 through 31063,
xnuhost logs the sequence index and monotonic SYN_REPORT time in
microseconds after successfully forwarding a new contact. Ordinary
coordinates are omitted. The thermal worker reports existing case and
SoC readings at most once every five seconds with a monotonic millisecond
timestamp. Sampling, cap decisions and recovery remain unchanged.

On the S24 Ultra with a staged GPU driver, the GPU child uses the private
session data directory as its home when the inherited Android home is
missing, is the filesystem root or disappeared behind the stage bind.
Reims can then reuse `$HOME/.cache/reims-vgpu-rt`. Turnip also gets
`XDG_CACHE_HOME` at `$HOME/.cache` unless explicitly
set. An existing accessible home takes precedence. For the native Vulkan
path, the same GPU child defaults to `MESA_SHADER_CACHE_DISABLE=false`
and `MESA_SHADER_CACHE_DIR=<session data>/.cache`. Android Mesa otherwise
expects EGL to supply a cache. Explicit environment settings win, including
the older `MESA_GLSL_CACHE_DIR`. Set `MESA_SHADER_CACHE_DISABLE=true` in
the supervisor environment to opt out. The guest and other children keep
their original environments.

For SM-S948 iKernel capture, xnuhost preserves a fixed-rate wide camera
request for 1920x1080 during start, restart and lens switch. Telephoto
and variable-rate preview keep the 4:3 HAL workaround. The capture
wire protocol is unchanged. See [rear video](hardware.md#ikernel-rear-video-and-43-capture).

### Opt-in iKernel pipeline warmup

The normal iKernel session does not record or replay a custom pipeline journal.
To experiment, set `REIMS_VGPU_PRECOMPILE` in the supervisor environment to an
absolute, private, writable directory for this GPU/driver/guest combination.
Do not reuse a journal from another runtime or an untrusted source. An unset or
empty value disables recording and replay; ordinary Mesa and Reims caches are
unchanged. Keep the directory outside any source-control checkout.

1. Record with no `hot.list`. Optionally set `REIMS_VGPU_PIPELINE_TRACE=1`,
   exercise the workload, and return normally. Recording alone does not run replay.
2. Run `oneios-tool warmup-select LOG --window START_NS:END_NS --max-keys 8`.
   Windows use `CLOCK_MONOTONIC` nanoseconds and can be repeated. Check that the
   keys are from the intended workload and match usable entries in the journal.
   Write the selected lowercase keys, one per line, to `hot.list` in that
   directory while the GPU host is stopped. No list is shipped.
3. On the next session, the GPU host attempts those keys once in order. It
   verifies and replays each selected entry before reading the next one. The
   launcher's one-second monotonic budget includes GPU-host startup; boot
   continues even if a file read or driver call already in progress finishes
   later. Missing keys do not trigger a full-journal fallback.

Request-specific progress releases the boot wait. Check each
`pipeline-warmup` result and `overrun_ns` to establish what actually ran;
`done` does not prove a pipeline cache hit. Android may defer compute until
first dispatch or defer speculative render finishes under memory pressure.
This does not replay animations or warm future draw variants. Trace measures
actual blocking on a single identifiable pending pipeline; it neither identifies
the physical frame that missed its deadline nor measures driver cache hits.

To turn off replay but keep recording, remove or rename the local `hot.list`
while the GPU host is stopped. Clear the environment setting to disable both.
The feature is experimental and has no verified handset frame-time benefit.
