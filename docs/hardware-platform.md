# Device profiles and shared bridges

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Check the host model and backend before comparing CPU topology or driver behavior. The status table records individual milestones, including results from the original C runtime. For current phone coverage use the [device list](../README.md#devices).

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## Mac pointer input

Mac guests can receive [trackpad and pointer reports](../runtime/ikernel/PORTING.md#mac-panel-motion)
over the native panel socket. The Mac registry advertises Trackpad pointer and scroll controls.
IOHIDSystem keeps their 16.16 values in the shared input queue for the session. A settings
change in one guest process is visible to HID readers in another. External mice keep
their own properties. Host-tested only. Phone touchscreen pacing is unchanged.

## 0. Driver and bridge inventory

The [native USB mux](usb.md) adds a FunctionFS bulk interface alongside adb in an opt-in iKernel takeover.
The transport and rollback have host tests. Enumeration, Trust and pairing still need phone validation.

| Device | Kernel side | Host side | State |
|---|---|---|---|
| CPU | `droidvm-amp.patch` + `DroidVMCpufreq.c` (UniXNU-droidvm, unchanged) | `runtime/bridges/cpu`: topology, vCPU plan, thread placement, the cpufreq device | host built and tested; kernel side waits for release-kernel (series, archive) and booter (device tree, placement calls) |
| GPU | UniXNU-droidvm's virtio-gpu 3D + NativeAdreno user client (unchanged) | booter's `runtime/xnuhost/src/virtio_gpu.rs` + drm2kgsl | booter's; not owned here (section 2) |
| Wi-Fi / network | `kernel/patches/oneios-hosted/net`: `IO80211Controller`/`IO80211Interface` under the collection's `IOEthernetController`/`IOEthernetInterface`, a station that asks the host, UniXNU-droidvm's virtio-net transport (section 3) | `runtime/bridges/wifi`: wlan0 is iOS's for the session: frames by AF_PACKET, scans by nl80211, joins by the vendor's supplicant (AIDL V2 over `/dev/binder`); `wifictl`; the old tap/NAT route only with `wifi=tap` | both built; host tested (132 + 35 checks, the binder client on a real binder driver); on the phone beside One UI: the supplicant's service and an nl80211 scan (53 networks) answer our client; **not yet run in a session** (wifid, a join, DHCP) |
| Bluetooth | `drivers/bluetooth` (port of iOSPlus10's transport) on `drivers/bridge` | `runtime/bridges/bt`: the HAL over `/dev/hwbinder` (HIDL), or over `/dev/binder` when the phone has only the AIDL HAL (the Galaxy A56, 2026-11-24; host-tested, not run on an A56) | both built; on by default in a session since 2026-11-11; the HAL (HIDL 1.1) is found in every session, but until 2026-11-23 bluetoothd never powered on (in a VM it powers on only with transport 10). Fixed 2026-11-23 (section 4, "Bluetooth powers on"): the nub's transport-encoding 10 and `BT_HCI_TRANSPORT=H4:POSIX` in bluetoothd's environment (hosted 0087); host-tested and built, not yet booted |
| AirDrop | `drivers/net/awdl/` (portable C11 AWDL protocol core, `BSD-2-Clause-Patent`, ported from `brunostjohn/ios-on-switch-lmao` through `e3f17fb2a9`) + `kernel/patches/oneios-hosted/0113-necp-signing-identifier-retry.patch` (NECP `SIGNING_IDENTIFIER` outside `APP_ID` with drop-flag `0x08` session retry, from `0150b66424`) + `kernel/patches/oneios-hosted/net/OneiOSAwdl.{cpp,h}`, `OneiOSAwdlNeighbor.{c,h}` (`awdl0` `ifnet`, `IFEF_AWDL`/`ND6ALT`, MTU `1560` (1600 B on-air encap budget) with `1420` fallback, `OW_AWDL_TX_DONE` completion, `IO80211InterfaceRole="AirLink"`, user-client event ring, `VIRTUAL_IF_CREATE`/`DELETE`/`STATE` on `en0`); `drivers/bluetooth/oneios_bt_h4.c` + `oneios_bt_coex.h` (BLE duplicate-filter bypass on `0xfce2` sub-op `0x1e` cleared on `0x0c03` reset + AWDL-active LE scan window/duty-cycle shaping on `0x200b`/`0x2041`, from `fcb9e9c885`) | `runtime/bridges/wifi/awdl.rs`, `wonder.rs`, `proto.rs`, `wlan.rs`, `devices/virtio_net.rs` (live Wonder 1.5 PASSTHRU vdev bridge `wonder0`/`wondertap0` over `OW_AWDL_*`, jumbo 1600 B AWDL MPDUs, `OW_AWDL_TX_DONE` completion, `guest_awdl_mac` echo drop, lazy open on `OW_AWDL_ENABLE`, guaranteed teardown on disable/exit), `wifictl p2p` and `wifictl wonder` (`oneios-tool phone wifi p2p\|wonder`) | **ported and host-tested (2026-11-29, not yet booted on phone)**: `0113` applies cleanly to XNU `necp.{h,c}`; C11 AWDL core tests, `onebridges` `awdl`/`proto`/`virtio_net` tests, `oneios-kernel` `net_transport` golden tests, `kernel/tests/host.sh`, and Bluetooth dup-bypass + coex scan-shaping tests all pass; requires kernel rebuild (`0113` + `liboneiosnet.a` + `liboneiosdrivers.a`), runtime rebuild (`xnuhost`), and phone boot to verify live AirDrop with an iPhone (section 4a) |
| Haptics | `drivers/haptics` (port of iOSPlus10's LaurelVibrator and haptic node) and, since 2026-11-12, the Actuator IOAudio2Device of the audio archive (UI and keyboard taps) | `runtime/bridges/haptics`: evdev force feedback | **fully working on the phone (the owner, 2026-11-28, SM-S928B)**: UI, keyboard, Core Haptics and system haptics through the Actuator + hosted 0078/0086 and the evdev force-feedback bridge (section 5) |
| Audio | `DroidVMVirtioSnd.c` + `DroidVMAudio.cpp`: the hosted kernel's audio archive since 2026-11-12 (before: not built, no device in iOS) | `devices/virtio_snd.rs`, `audio/aaudio_helper.rs` (`oneios-audio`) | helper run on the phone beside One UI (plays and records, 0 underruns, about 130 ms); host-tested against a fake AAudio; in sessions iOS's I/O thread failed for large buffers (system sounds 3 s late or lost): hosted 0052, not yet run; no volume (audiomxd threw at every volume set: no hardware volume control on the Speaker) and the host at One UI's media volume: the control and the host at full scale, 2026-11-22, not yet on the phone (section 6, "Volume") |
| Camera | Native V54 uses `ISP.mediacapture` and one active rear stream. Hosted XNU uses `drivers/camera` and `userland/camera`. | `runtime/bridges/camera` provides the Camera3 HAL, Camera2 NDK, frame rings and `camctl`. | [Native SM-S928B on 24C69](port-handoff/rear-hal.md) saved JPEGs from all five routes. Hosted XNU history is in section 7. |
| Backlight and light sensor | `drivers/brightness`: the backlight service (port of iOSPlus10's `AppleARMBacklight`), the light readings; the HID light sensor device, built into the hosted kernel's HID archive | `runtime/bridges/brightness`: the backlight sysfs node, `als_rear` by evdev, `brightctl` | both built; host tested; in a PC boot the HID device starts and Apple's `AppleUSBALSService` attaches to it; on the phone backboardd finds the service; the slider reached no request because CoreBrightness ran VMBLControl (fixed 2026-11-12 in backboardd through the Metal plug-in, not yet run; section 7a) |
| Motion sensors and the front light (2026-11-25; on by default since the merge into main: xnuhost `sensors=auto`, `sensors=off` turns it off; the motion half was off in v0.1.30: its kernel class `AppleSPUHIDDevice` clashed with `com.apple.driver.AppleSPU`'s and v0.1.29 panicked at kernel start on the S24 Ultra; on again on fix/motion-spu-clash, where `prelink roots` leaves AppleSPU and the kexts that link it out of both collections and xnuhost gives the motion device only to a collection without it; the front light sensor stays either way) | the HID archive: UniXNU-droidvm's `AppleSPUHIDDevice`s (accelerometer, gyroscope, orientation) and a compass (`oneios-motion=MASK`); the light sensor as an iPhone's SPU ALS (`oneios-als-spu=1`) | `runtime/bridges/sensors`: the sensor hub (SSC) over QRTR (QMI 400, ported from ios-redfin), xnuhost's motion device `/arm-io/input-N`; `sensorctl`, `oneios-tool phone qrtr` | host-tested and built. On the S24 Ultra (v0.1.29, 2026-11-25 05:05) the hub answered a root process (`sensors: on: ssc (sensors=auto): service 400 ...`, `sensors: streaming: accelerometer, gyroscope, magnetometer, light`), then the kernel panicked on the AppleSPU clash; On Boot 15e (2026-12-06) the kernel's motion devices sent about 1120 reports a minute and CoreBrightness ramped on the front light, but CoreMotion said `No accelerometer`: the tree had no `/product product-id`, so every `MGIsDeviceOfType` was NO and CoreMotion knew no platform (no rotation, no CMMotionManager, CMSuppressionManager unavailable); xnuhost gives the iPhone18,2's since (`product-id=auto`), not booted (section 7i, "iOS did not use the motion sensors") |
| Battery | `drivers/battery`: an `IOPMPowerSource` powerd reads | `runtime/bridges/battery`: Android's `power_supply` nodes, polled, changes sent over the bridge channel; `batteryctl` | both built; host tested with a fake sysfs; one phone session (2026-11-12 23:45, on the charger): published, and a "plugged in" sound before the lock screen (the startup chime: section 7c) |
| Thermal | `drivers/thermal`: `OneiOSThermal` (the readings and the level in the registry); `userland/helpers/oneios-thermal` sets iOS's `com.apple.system.thermalpressurelevel` from it — Samsung's stock thermistor→cap ladder and the 144→120→90→60 fps gates: `docs/s24u-firmware-mining.md` §2 (cluster caps, GPU DVFS floor 155 MHz, powerhint thermistors) | `runtime/bridges/thermal`: the thermal zones, Samsung's thermistors, the battery's sensors; a level on iOS's scale; xnuhost's CPU step when hot; `thermalctl` | host built and tested; the bridge and `thermalctl` run on the phone (2026-11-12); the step, the driver and the helper not yet run; an idle session's heat traced to the guest's idle cache flush (xnuhost's `setway-skip`: -40% CPU) (section 7d) |
| Hardware backends (2026-11-15) | - | `runtime/bridges/hw`, `hal`: `hw-backend=samsung\|treble` (default samsung, unchanged), per bridge `hw-backend-<bridge>`; treble = the AIDL HALs through servicemanager, evdev by capabilities, standard sysfs classes by named paths | treble done for the backlight, battery, thermal sensors and vibrator (host and stand-in phone tests, both backends); touch and keys share one capability lookup; the light sensor, Wi-Fi, Bluetooth, display next; not run on a phone (section 7e, the audit table) |
| Host device (2026-11-21) | - | `runtime/bridges/hw/host_device.rs`: which known phone xnuhost runs on (properties, soc0, the device tree) and its defaults from one table; `host-device=auto\|none\|NAME` (section 7h) | host-tested; not run on a phone |
| Touch screen and buttons | `kernel/patches/oneios-hosted/hid`: UniXNU's NativeHidInput (digitizer, buttons) under the collection's `IOHIDDevice`, UniXNU-droidvm's virtio-input transport with the side keys | xnuhost's `input.rs` (evdev, no grab) and `virtio_input.rs`; `input_script.rs` for a host with no panel | built; in a PC boot backboardd opens both services and scripted touches and keys are queued for it as HID events; never run on the phone (section 7b) |
| S Pen (roottweak writes `pen=auto` for non-20F66 images; xnuhost `pen=auto`, guest `oneios-pen=1`) | the HID archive's third NativeHidInput, Digitizer / Stylus (`staged/hid_pen.rs`): backboardd's pencil digitizer; the transport's pen code (UniXNU-droidvm, unchanged) | xnuhost's `pen.rs`: one replaceable lookup by bits (`pen::lookup`), evdev read only, no grab, a second virtio-input device `/arm-io/input-1` | built; host-tested; PC boot with the demo script's pen: backboardd "*** acquired pencil digitizer", its touchstats count the strokes as pencil touches (section 7f); first phone session 2026-11-22: device found, the pen service published and opened by backboardd, no pen event yet (the pen IC asleep [I]: the brightness bridge now wakes it, `phone pen wake` by hand; section 7f); **works on the phone (the owner, 2026-11-28, v0.1.44, iOS 27.2.1): pressure and hover** ([post](https://www.reddit.com/r/hackios/comments/1y7j0oz/s_pen_emulated_as_apple_pencil_on_ios_27/)) |

Common pieces:

- **The bridge channel** (`drivers/bridge/oneios_bridge_proto.h`): one virtio-mmio device, `/arm-io/bridge`, compatible
  `oneios,bridge`, carrying small messages (haptic requests, HCI packets). Guest end `drivers/bridge/OneiOSBridge.c`,
  host end `runtime/bridges/devices/bridge_dev.rs`. Devices that already have a virtio driver in UniXNU-droidvm
  (network, sound) use standard virtio devices instead.
- **KeyMint wrapping** is an experimental, opt-in use of bridge channel 7. xnuhost starts a private Android
  Keystore 2 helper for a pre-provisioned alias, and the hosted guest clears key buffers when it regains the
  virtio slots. Host tests and matching builds only. See [keystore-tee.md](keystore-tee.md). The software
  `AppleKeyStore` archive (`kernel/patches/oneios-hosted/keystore`) also answers iOS 27 selectors `8`, `23`
  (stable per-device RFC 9562 v8 bag UUID), `31`, `32`, `40`, `100`, `102`/`103` (first-unlock notify latch),
  `107`, `115`, and `139`, releases async wake-port references on success (`releaseAsyncReference64`), and pairs
  with clean-room Data-volume VFS content-protection ops (`0127-data-vfs-protection-ops.patch`: `FENCRYPTED`,
  `CN_RAW_ENCRYPTED`, `APFSIOC_VOLUME_CLASSKB_OP`, `F_ASSERT_BG_ACCESS`/`F_RELEASE_BG_ACCESS`); host-tested only,
  not yet phone-booted.
- **Display `relbuf_info` (opt-in, `oneios-display-relbuf=1`, default `0`)**: `0128-display-relbuf-info.patch` and
  `kernel/patches/oneios-hosted/display/OneiOSRelbufInfo.h` wire 24B156's `SupportRelbufInfoCb` (notification type
  `7`, `EnableNotifications` selector `72`, lock-free 5-word `{swapId, time1_lo, time1_hi, time2_lo, time2_hi}`
  delivered via `sendAsyncResult64WithOptions(..., kIOUserNotifyOptionCanDrop)` on swap retirement) through
  arm64e-PAC-safe guarded `IOUserClient.cpp` hooks. S24 Ultra default remains `0` until A/B phone-booted;
  host-tested only.
- **Tests**: `cd runtime && cargo test -p onebridges` (part of `runtime/tests/host.sh`, which CI runs; the C suite had 198
  checks, and 48 in `brightness/`, 65 in `battery/`, with ASan and UBSan: every one is a Rust test now), the virtio devices driven
  through xnuhost's real transport (`xh_core::virtio`, `runtime/core/src/virtio.rs`) by a guest made of plain memory; the Android
  build is `runtime/build.sh STAGE`. `oneios-tool kernel drivers --check` compiles the kernel sources with the kernel build's own compile records
  (xnu-12377, arm64e, `-Wall -Wextra -Werror`); the archive's 292 undefined symbols all resolve in `xnu.macho`.
- **On the phone**: `bridgectl` (static; `bin/bridgectl` of `runtime/build.sh STAGE`) tries each bridge without xnuhost:
  `bridgectl cpu|haptic|haptic-pattern|bt|net|audio`.

### 0.1 Baseline on the phone (2026-11-12, bringup)

Measured beside real sessions on the S24 Ultra (SM-S928B, One UI's kernel, KernelSU), with
`scripts/phone/survey.sh [session]` and the session's `xnuhost.log`. Raw output: `out/phone-baseline/2026-11-12/`
(git-ignored: `oneui-idle-before.txt`, `oneui-after-session3.txt`, `session4-survey.txt`, `session5-survey.txt`,
`session1..5-xnuhost.log`). Read only: nothing was changed that is not put back. The phone was on USB, battery
100 % (full). Kernel for sessions 3-5: the Linux-built `kernel.kc` 9476a867 of 2026-11-11 (no 0035-0037); the Mac
`kernel.kc` panics in the first 2 s (`kernel/prelink/README.md`, "On the phone").

| | One UI idle, before | Session 4: runtime 0.1.7-dev, lock screen, about 6 min after ready | Session 5: runtime 0.1.6, owner unlocked to the Home Screen | One UI, 1 min after session 3 |
|---|---|---|---|---|
| cpuss-0 / gpuss-0 / ddr / xo-therm | 29.3 / 26.8 / 27.7 / - C | 60.6 / 50.6 / 53.2 / 43.5 C | 51.7 / 45.5 / 47.7 / 41.0 C | 64.5 / 54.5 / 56.7 / 44.8 C |
| battery (thermal zone `battery`, `power_supply/battery/temp`) | 23.6 C | 36.8 C | 35.7 C | 34.9 C |
| CPU clocks (cur, kHz, cpu0-1 / 2-4 / 5-6 / 7) | 1804800 / 614400-3148800 / 1190400 / 672000 (walt) | every core at its top: 2265600 / 3148800 / 2956800 / 3340800; load 6.6 | **capped**: scaling_max 1689600 / 2035200 / 1920000 / 2035200, every core at it; load 8.0 (27.5 over 5 min) | |
| GPU (`kgsl-3d0` gpuclk, devfreq) | 231 MHz, msm-adreno-tz, 0 % busy | **1000 MHz, 0 % busy** (drm2kgsl `context 5: power constraint at the highest level`) | 231 MHz (`max_gpuclk` 500 MHz per the coordinator's read) | 231 MHz |
| render server frames per 10 s (`oneios-gpu-report`) | | 0-9, mean 8-24 ms | 0-20, mean 22-69 ms | |
| swaps (`oneios-display-report`, gap between swaps) | | 124 swaps, median 0.76 s, max 60 s | 174 swaps, median 0.17 s, max 77 s | |

On 2026-11-11 (runtime 0.1.6 with the 12:49 xnuhost, the same `kernel.kc`, Data store and seed) the same report
showed 224-544 frames per 10 s once the lock screen was up. So on 2026-11-12 the GPU path drew a frame only every few
seconds in both runtimes; the cause is not known (passed to agents gpu and thermal). Session 5's caps on the CPU
were in place after four sessions in 40 minutes: the phone was hot (cpuss-0 64.5 C one minute after session 3).

Per area, in the sessions (lines of `xnuhost.log`):

- **CPU**: `bridgectl cpu`: 8 CPUs, 2 E (cpu0-1, capacity 369, 364800..2265600 kHz) and 6 P (cpu2-4 capacity 897 to
  3148800 kHz, cpu5-6 capacity 842 to 2956800 kHz, cpu7 capacity 1024 to 3398400 kHz); plan 2 E then 6 P vCPUs; its
  thread placed and `uclamp.min 1024` set (both done). xnuhost: `cpu: 2 E + 6 P vCPUs on the host's 2 E + 6 P cores`;
  every xnuhost thread `SCHED_OTHER` (policy 0), nice 0, `oom_score_adj` 500, its own cgroup.
  No `oneios-cpu` heat lines: that helper is in no seed yet.
- **GPU**: `gpuctl nodes`: `/dev/kgsl-3d0`, `/dev/udmabuf`, `/dev/dma_heap/system` open; udmabuf `list_limit`
  1024, `size_limit_mb` 64. Metal plug-in on (`oneios-gpu-plugin`, five GPU clients). Frame numbers above.
- **Touch**: delivered, none dropped: session 4 `6165 virtio-input events, 1387 frames, 1463 HID reports, 39
  contacts`, session 5 `2751 events, 757 HID reports, 7 contacts`, `0 dropped` in both. Runtime 0.1.7-dev wakes the
  touch IC (`brightness: touch: 1 IC under /sys/class/sec (/sys/class/sec/tsp/enabled) woken`); 0.1.6 does not
  (the coordinator wrote `2,0` and `2,1` by hand in session 5). The buttons reached iOS (`buttons: 6 key events`),
  but the Volume Up + Volume Down return chord did not return in sessions 3-5; xnuhost holds `/dev/input/event0`
  and `event2` (the two volume-key devices) open (agent touch).
- **Audio**: `audio: on: helper /data/runtime/bin/oneios-audio`; no sound was played or checked.
- **Haptics**: `haptics: on: /dev/input/event5 (sine effects, period 4..10 ms, level 40..255)`; iOS's `ONEIOS HAPTIC
  UI: off: no Actuator HAL plug-in in the root` (ringtones and alerts only). A kernel from 2026-11-12 (media) on has the
  Actuator audio device (section 5).
- **Bluetooth**: 0.1.7-dev: `bluetooth: on: the phone's controller through its HAL 1.1, address 02:d7:be:af:18:ea
  (made up: /mnt/vendor/efs/bluetooth/bt_addr not read)`; no line shows bluetoothd opening it. 0.1.6: `ONEIOS BT: off:
  the host serves no Bluetooth controller`.
- **Wi-Fi / network**: every session: `xnuhost E network: oneios-net.sh up ended with status 256: the guest has no
  route out` (Wi-Fi was on in One UI before the switch).
- **Battery**: `ONEIOS BATTERY: 100%, on power, full (284/10 C, 4311 mV, 12 mA)`.

Not run, and why: `bridgectl bt`, `net`, `haptic` and `audio` (during a session xnuhost holds the Bluetooth HAL, the
tap, the vibrator and the audio helper; beside One UI, `bt` needs Bluetooth off, which the owner had on).

## 1. CPU

### The phone [F]

| Linux CPU | Core | `capacity-dmips-mhz` | Cluster (`cpu-map`) | Frequency domain |
|---|---|---|---|---|
| cpu0, cpu1 | Cortex-A520 | 1024 | cluster0 | 0 |
| cpu2, cpu3, cpu4 | Cortex-A720 | 1792 | cluster1 | 3 |
| cpu5, cpu6 | Cortex-A720 | 1792 | cluster2 | 1 |
| cpu7 | Cortex-X4 | 1894 | cluster3 | 2 |

Source: `qcom/pineapple-v2.dts` lines 419-660 in
[samsung-sm8650/android_kernel_samsung_sm8650-devicetrees@2f6a973](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650-devicetrees/blob/2f6a9734e556f2f7680b0094bec4ad4671157f8b/qcom/pineapple-v2.dts)
(decompiled stock DTBs). The core names are the SoC's (SM8650: 1 X4, 5 A720, 2 A520); the DT says `qcom,kryo`. All
eight CPUs have `paca` and `pacg` [F, owner's phone]. Top frequencies are not in the DT (they come from the
`qcom,cpufreq-epss` tables at run time): read them with `bridgectl cpu` [U].

### iOS side

- XNU reads `/cpus/cpuN` `cluster-type` (`'E'`, `'P'`) in `ml_parse_cpu_topology`
  (`osfmk/arm64/machine_routines.c`). With `__ARM_AMP__` it makes one processor set per cluster type, runs the Edge
  scheduler, and `hw.nperflevels` / `hw.perflevel0.*` (P) / `hw.perflevel1.*` (E) follow. Without it the kernel is
  SMP: one performance level, whatever the tree says. `__ARM_AMP__` for this machine configuration is UniXNU-droidvm's
  `ipados27/patches/xnu-12377/droidvm-amp.patch` (19 lines; it applies on today's series tree, checked with
  `git apply --check`). The kernel series leaves it out today (`kernel/profiles/iphone18-2-ios27.md`).
- Without CLPC every thread group would stay on the boot CPU's cluster. `DroidVMCpufreq.c` (UniXNU-droidvm,
  unchanged; it compiles with our records) registers a performance-control callout that gives each thread group its
  preferred cluster (UI, above-UI and real-time classes on P) and writes the frequency a vCPU wants into a per-vCPU
  register window, `/arm-io/cpufreq` (Linux's virtual-cpufreq layout).
- The Edge scheduler's own edges allow no move from E to P (`sched_edge_cpu_init_completed`: E -> P `no_spill`), and
  without CLPC nothing changes them: until 2026-11-22 every thread outside those three classes stayed on the two E
  vCPUs (0% idle on the phone) while the six P vCPUs were 85-99% idle. Hosted `0085` opens E -> P migration and steal
  once all CPUs are up: weight 0 for fixed-priority to default, 64 for utility, 1000 for background (us of
  scheduling latency); `oneios-edge-spill=0|1|2`, one `oneios-edge:` line (kernel/patches/oneios-hosted/README.md,
  "0085"). It runs at the end of the scheduler's completion step (`sched_cpu_init_completed`), which on this board
  nothing called until hosted `0089` (2026-11-23: the last `ml_processor_register` starts it; `oneios-smp:` lines).
- The classes DroidVMCpufreq puts on P (and boosts) can be changed with hosted `0115`'s `oneios-cpufreq-classes=MASK`
  (bit N: perfcontrol class N; the kernel's own mask is 0x188, realtime, UI and above-UI). xnuhost adds `0x3c8` (also
  non-UI/default and user-initiated) for `host-device=xiaomi-mi-a3` only: its E vCPUs are four Cortex-A53 (capacity
  572 against the A73s' 1024), and in the session of 2026-11-30 lsd's first-boot LaunchServices seeding (default
  class) ran on them for 2.3 h without finishing while the A73s were 34-77% idle (`perf: qos:`). An explicit
  `boot-args-add=oneios-cpufreq-classes=...` wins. The S24 Ultra's boot arguments do not carry it. Not booted
  (kernel/patches/oneios-hosted/README.md, "0115"; docs/userland.md, "LaunchServices' first-boot seeding").
- `l2-cache-size`, `l3-cache-size` of a cpu node are read by XNU when present.

### The bridge (`runtime/bridges/cpu/topology.rs`)

- `Topology::read("/sys")`: per CPU `cpu_capacity`, `cpufreq/cpuinfo_{min,max}_freq`,
  `scaling_available_frequencies`, `related_cpus`, `regs/identification/midr_el1`, `cache/index*`. CPUs of the lowest
  capacity are E when capacities differ: on this phone cpu0-1 are E, cpu2-7 P.
- `CpuPlan::make(&t, nvcpu, pin)`: the guest's vCPUs, **E first** (an iPhone's boot CPU is an E core), then P.
  8 vCPUs: 2 E + 6 P. Fewer: one E per four vCPUs, at least one. Each vCPU carries `type`, `cluster_id` (0 E, 1 P),
  the host CPUs it may use (`affinity`: all cores of its kind; with `pin` one core each, the X4 first), the frequency
  table and cache sizes of the core cpu-pin gives it (the rank-th of its kind, vCPU *i* on CPU *i* here; before
  2026-11-15 the fastest core in the mask), the boost frequencies included (`scaling_boost_frequencies`).
- `cpu::set_affinity(tid, mask)` with the plan's mask (`CpuPlan::pin_mask` with cpu-pin): `sched_setaffinity`. The
  `cpu_set_t` is built by a bit scan over the mask's set bits (`cpu_set_of`, `trailing_zeros` and `bits &= bits - 1`: one
  step per CPU of the mask, not 64; after YMGPwcca/OneiOS 5b764230, 2026-11-29; host-tested, `affinity_tests`: empty,
  singleton, multi-bit and bit-63 masks, every one- and two-bit mask against the old loop; not booted). For the vCPU thread, and for the Linux thread of the iOS
  thread a vCPU runs (iOS threads are threads of other processes; booter's `thread_run`, `runtime/xnuhost/src/task.rs`).
- `Cpufreq` (an `xh_core::mmio::MmioDevice`): the register window. A write of a frequency sets the utilisation clamp
  (`sched_setattr`, `SCHED_FLAG_UTIL_CLAMP_MIN`, capacity x kHz / max kHz) of the vCPU's thread; the lowest table
  entry drops the request. Linux's governor keeps clock control. `Cpufreq::requested(vcpu)` lets booter apply
  the same clamp to the iOS thread it runs (`CpuPlan::request`, `CpuPlan::util_for`). xnuhost makes it with
  `Cpufreq::with_apply` (2026-11-23): the device records the request and hands its clamp to xnuhost, which keeps each
  vCPU thread's clamp itself (`docs/booter.md` 2.6e).

### Missing

- release-kernel: `droidvm-amp.patch` in the series, `DroidVMCpufreq.c` in the board archive.
- booter: `cpu_cluster[]` and the cache properties of the cpu nodes from the plan; the `/arm-io/cpufreq` node
  (`reg` = nvcpu x 0x1000) and its MMIO region on the `Cpufreq` device; the placement on its threads. [Done since: xnuhost's
  `plan_cpus` in `runtime/xnuhost/src/session/bridges.rs` does all three.]
- [U] whether `uclamp` is writable from KernelSU's domain on Samsung's kernel (`CONFIG_UCLAMP_TASK`); `bridgectl cpu`
  says.
- [I] `hw.perflevel*` cache sizes come from the kernel reading `CCSIDR_EL1` on the running CPU, which under xnuhost
  is the host core the vCPU thread happens to be on: correct per kind as long as placement holds.

## 2. GPU

Not owned here. The references agent found the working path on this SoC (`docs/references.md` section 1): the guest's
NativeMetal plug-in, metal2vulkan and Turnip over virtio-gpu's DRM native context, served on the host by
virglrenderer's `drm2kgsl` on `/dev/kgsl-3d0`. Stock DVFS envelope for this GPU (floors, powerhint table, Adreno 750
/gen7-9-1 nodes): `docs/s24u-firmware-mining.md` §2.2. That is the 3D half of booter's `runtime/xnuhost/src/virtio_gpu.rs`;
the KGSL proxy (NativeAdreno's own user client) was retired upstream and our metal2vulkan/reims-vgpu path is the
fallback only. Facts for it from the phone [F]: Adreno 750 v2 (`Adreno750v2`, 1.0 GHz top), `/dev/kgsl-3d0`
(crw-rw-rw-, `msm_kgsl`), `/dev/udmabuf` present (`CONFIG_UDMABUF=y`), `/dev/dma_heap/system` and the qcom heaps
present. Offer on the board: this agent takes the host GPU bridge only if booter asks.

GPU memory on this phone (2026-11-11, `gpuctl` of runtime 0.1.3 as root; `docs/gpu.md` section 4.1 has the run):

- [F] **udmabuf limits**: `/sys/module/udmabuf/parameters/size_limit_mb` **64**, `list_limit` **1024** (the kernel's
  defaults; built in, parameters mode 0644). One udmabuf is at most 64 MiB and 1024 runs of adjacent pages, so
  xnuhost splits a larger or more scattered guest buffer into several (`docs/gpu.md` section 2).
- [F] **KGSL**: chip `0x43051400`, gpu id 6770, gmem 3072 KiB, msm protocol 1.12 through drm2kgsl, one priority;
  `KGSL_MEMFLAGS_VBO` works. A 64-bit process's GPU addresses are `0x4000000000`..`0x8000000000` (256 GiB,
  `kgsl_iommu.h` of [the modules repo@3e11ddc](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650-modules/tree/3e11ddcb2b63ce5af65e229e4f340ba6221bddee/qcom/opensource/graphics-kernel)),
  and a VBO of all 256 GiB is granted.
- [F] `IOCTL_KGSL_GPUOBJ_IMPORT` of a 16 KiB udmabuf returned ENOMEM beside that 256 GiB VBO; `dmesg` showed only
  `kgsl kgsl-3d0: Skipped access check` (the mem-buf permission check passing for a foreign exporter).
  [I] The cause is the VBO filling the address range, not udmabuf; drm2kgsl now leaves room. [U] until `gpuctl`
  runs again: `gpuctl routes` tests the udmabuf, `system` heap, `qcom,system` heap and `GPUOBJ_ALLOC` routes.
- [F] dma heaps present: `system`, `qcom,system`, `qcom,display`, `qcom,camera`, `qcom,secure-*`, `qcom,sp-hlos`,
  `qcom,qseecom`.

## 7e. Samsung, Treble and automatic backends

The owner's decision of 2026-11-15: the Samsung paths stay the default and keep working exactly as on the S24 Ultra;
a second, vendor-neutral backend, `treble`, sits beside them so that the image can run on generic Project Treble / GSI
Android phones (Qualcomm, Exynos, MediaTek, Tensor, etc.) without changing any S24 Ultra default. Full Project Treble /
GSI research, VINTF manifest discovery, Open Mapple / TrebleDroid comparison, and porting guide: [treble.md](treble.md).
Device profiles (the fork's) come later: `oneos/interface.md`, "The hardware backend".

**The settings** (`runtime/bridges/hw/hw_backend.rs`, `runtime/bridges/hw/treble.rs`; xnuhost's `runtime/xnuhost/src/config.rs`; `docs/booter.md` 1):

| Setting | Values | What |
|---|---|---|
| `hw-backend` | `samsung` (default), `treble`, `auto` | every bridge (`auto`: `samsung` on known/Samsung hosts, `treble` on non-Samsung Android phones) |
| `hw-backend-<bridge>` | `samsung`, `treble`, `auto` | one bridge, over `hw-backend`: `backlight`, `battery`, `thermal`, `haptics`, `touch`, `keys`, `audio`, `camera`, `wifi`, `bluetooth`, `display`, `encoder` |
| `hw-backend-fallback` | `0` (default), `1` | a treble bridge whose interface is missing uses its fallback form (1) or stays off (0) |

Under them since 2026-11-21: the host phone's table entry (section 7h) may hold `hw-backend*` defaults; none
does yet, so every known phone is samsung everywhere unless a setting says otherwise.
In xnuhost.conf (the image set's or the overlay's), with `--set KEY=VALUE`, or as `--hw-backend treble`,
`--hw-backend-battery treble`; the command line wins per setting. The ctl tools (`brightctl`, `batteryctl`,
`thermalctl`, `bridgectl`) read `ONEIOS_HW_BACKEND`, `ONEIOS_HW_BACKEND_<BRIDGE>` and `ONEIOS_HW_FALLBACK`.

**The log** names each bridge's backend and why, one line each: `hw: battery: backend treble (hw-backend=treble)`,
`hw: thermal: backend samsung (the default)`, `hw: touch: backend samsung (the default); keys: backend samsung (the
default): the same lookup in both ...`. A treble interface that is missing is one line:
`hw: battery: treble: missing: android.hardware.health.IHealth/default (no service: ...); the bridge stays off
(hw-backend-fallback=0)` or `...; falling back to samsung (hw-backend-fallback=1)`.

**The way back applies to both.** No treble path grabs an input device (the side keys are found by their capabilities
and read only), starts a realtime thread, leaves xnuhost's cgroup, writes under `/sys/power` or restarts anything.
Treble lookups never walk a directory of sysfs or /proc: a HAL is asked for by name from servicemanager
(`IServiceManager.getService`, handle 0 of `/dev/binder`), a sysfs class device by a named path, an evdev device as
`/dev/input/eventN` for N = 0..31 probed by its ioctl capabilities. The binder client is the Wi-Fi supplicant's
(`runtime/bridges/hal/binder.rs`, `aidl.rs`): no Android library.

### The audit table

Every hardware path of xnuhost, the bridges, the phone tools and the fork's session scripts (read only here), its
Samsung form (today's, the default) and its Treble form. Status: **done** (both backends in code, host-tested and
tested on the stand-in phone), **same** (one form, already vendor-neutral: both backends use it), **next** (not yet;
who or what it waits for).

| Path | Where | Samsung form (default) | Treble form | How treble finds it (no walk) | Status |
|---|---|---|---|---|---|
| Backend choice | `bridges/hw/`, `xnuhost/src/config.rs` | - | - | settings above | **done** (this PR) |
| Panel backlight | `bridges/brightness/` | `/sys/class/backlight/panel`, then `panel0-backlight`, then the class folder listed; Samsung's doubled ranges (510, 51000) halved | the standard backlight class: the first of `panel0-backlight`, `panel1-backlight`, `backlight`, `lcd-backlight`, `panel` with a `max_brightness`; the whole range (`ONEIOS_BRIGHT_MAX` caps it) | named paths only | **done** (this PR: test_brightness, hw-backend.sh) |
| Touch IC power | `bridges/brightness/` | `/sys/class/sec/tsp*/enabled` whose `input/name` is `sec_touchscreen` (folder listed), `2,0`/`2,1` and `1,0`/`1,1`; with xnuhost's pen (`ONEIOS_PEN_IC=1`) also the S Pen's `/sys/class/sec/sec_epen/enabled` in the same writes | none: no vendor-neutral node; the panel driver's own notifier handles it [I]; one line, left alone | - | **done** (treble: nothing written) |
| Ambient light | `bridges/brightness/` | evdev `als_rear` by name (`/dev/input` listed), its `/sys/class/input/eventN/device/enable` | the sensors HAL (AIDL `android.hardware.sensors.ISensors/default`): events come through an FMQ, not written yet; missing line, `hw-backend-fallback=1` uses the samsung lookup | - | next |
| Battery | `bridges/battery/` | `/sys/class/power_supply/battery/*`, `usb,ac,wireless,pogo/online`; 5000 mAh default | the health HAL: `android.hardware.health.IHealth/default`, `getHealthInfo()` | servicemanager by name | **done** (`battery::tests`, `tests/hal_binder.rs`, hw-backend.sh) |
| Thermal sensors | `bridges/thermal/` (`Sensors::find`, `Sensors::read`) | `/sys/class/thermal/thermal_zone*` (folder listed; types `cpu-*`, `cpuss-*`, `gpuss-*`, `ddr`, `xo-therm`), `/sys/class/sec/sec-ap-thermistor/temperature`, `power_supply/battery/{temp,lrp}` | the thermal HAL: `android.hardware.thermal.IThermal/default`, `getTemperatures()`: CPU, GPU, BATTERY, SKIN | servicemanager by name | **done** (test_thermal, test_hal_binder, hw-backend.sh) |
| Thermal load line | `bridges/thermal/load.rs` (`HostLoad::read`) | `/proc/stat`, `/proc/vmstat`, `/proc/self/stat`, `power_supply/battery/{current_now,status}` | the same (standard Linux, named files) | named files | same |
| Thermal policy, CPU step | `thermal/` (`thermal::decide`), `xnuhost/src/session/bridges.rs` | Samsung's scale (lrp) | not touched here (fix-ram-locked's) | - | same |
| Vibrator | `bridges/haptics/` | evdev force feedback: `/dev/input` listed for FF_PERIODIC + FF_SINE, `sec_vibrator_inputff` first | the vibrator HAL: `android.hardware.vibrator.IVibrator/default`, `setAmplitude`, `on(ms)`, `off()` | servicemanager by name | **done** (`tests/hal_binder.rs`, hw-backend.sh) |
| Touch screen | `xnuhost/src/input.rs` | `/dev/input/event0..31`: multitouch X/Y with `INPUT_PROP_DIRECT`, the first one | the same | eventN by ioctl capabilities | same (spen owns the lookup function) |
| Side keys | `xnuhost/src/input.rs` | `/dev/input/event0..31` with `KEY_POWER`, `KEY_VOLUMEUP` or `KEY_VOLUMEDOWN`, read only, never grabbed | the same | eventN by ioctl capabilities | same |
| Power key -> touch IC | `xnuhost/src/session/bridges.rs`, `Bright::key` | wakes the `sec_touchscreen` IC | nothing to wake (no touch IC node in treble) | - | **done** (`Bright::key` wakes nothing in treble) |
| CPU topology, placement | `bridges/cpu/topology.rs` | `/sys/devices/system/cpu/...` (standard) | the same | named files | same (fix-host-overhead's) |
| Audio | `bridges/audio/aaudio_helper.rs` | AAudio (NDK, `libaaudio.so`) | the same | - | same |
| Camera | `bridges/camera/backend_hal.rs`, `backend_ndk.rs` | AIDL `android.hardware.camera.provider.ICameraProvider/internal/0`; Camera2 NDK | VINTF-discovered AIDL `ICameraProvider/*` instances (`internal/0` first, then VINTF, then `legacy/0`, `default`, `external/0`; `ONEIOS_CAMERA_PROVIDER` override) | VINTF XML + servicemanager | **done** (host-tested, not booted; `docs/treble.md`) |
| Wi-Fi | `bridges/wifi/`, `xnuhost/src/session/bridges.rs` | `wlan0` (AF_PACKET, nl80211), AIDL `android.hardware.wifi.supplicant.ISupplicant/default` | primary STA interface discovered by named paths (`wlan0`, `swlan0`, `mlan0`, `wifi0`, `wlp1s0`) + AIDL `ISupplicant/default` | named `/sys/class/net/<iface>` | **done** (host-tested, not booted; `docs/treble.md`) |
| Bluetooth | `bridges/bt/hci_hidl.rs` | HIDL `android.hardware.bluetooth@1.1::IBluetoothHci/default` on `/dev/hwbinder` | HIDL 1.1/1.0 on `/dev/hwbinder` with automatic fallback to AIDL `android.hardware.bluetooth.IBluetoothHci/default` on `/dev/binder` | servicemanager, hwservicemanager | **done** (already dual HIDL+AIDL) |
| Display (drm mode) | `xnuhost/src/display.rs`, `bridges/hw/treble.rs` | `/dev/dri/card0` | `/dev/dri/card0..7` probed for a connected built-in panel connector (`DSI`, `eDP`, `LVDS`, `DPI`), falling back to `card0` | named `/dev/dri/cardN` + connector status | **done** (host-tested, not booted; `docs/treble.md`) |
| Display (shm mode) | `runtime/display` (the helper) | SurfaceControl (Java, app_process) | the same | - | same |
| GPU 3D | `xnuhost/src/gpu3d_kgsl.rs`, `gpu3d_amdgpu.rs`, `bridges/hw/treble.rs` | KGSL (`/dev/kgsl-3d0`), `/dev/dma_heap/system`, `/dev/udmabuf` | `hw::treble::probe_gpu`: KGSL Adreno (3D), DRM amdgpu/sgpu (3D with Radeon gpuaddon), clean 2D routing + diagnostics for mainline `msm`, Mali (`panfrost`/`panthor`/`/dev/mali0`), PowerVR | named `/dev` + renderD128..135 uevent | **done** for probing & 2D routing (host-tested; Qualcomm/Xclipse 3D only today) |
| RAM fix, KGSL memory | `xnuhost/src/ramfix.rs` | `/sys/class/kgsl/kgsl/proc/PID`, the session cgroup | the same on Qualcomm | named files | same (fix-ram-locked's) |
| Phone tool: backlight, touch | `oneios-tool phone backlight`, `phone touch` | `/sys/class/backlight/panel0-backlight`, `/sys/class/sec/tsp/enabled` | the backlight names above; no touch IC | named paths | next (the tool) |
| Session scripts (the fork's; read only) | `switcher/assets/oneios_switch.sh`, `oneios_return.sh`, `oneios_root.sh` | `/sys/class/backlight/*/brightness` (glob), `/sys/kernel/gpu/gpu_max_clock` and `/sys/devices/system/cpu/cpufreq_limit/*` (Samsung's), `/sys/class/kgsl/kgsl-3d0/max_gpuclk`, `/sys/class/power_supply/usb/online`, `/sys/class/udc/*/state`, watchdogs, `/sys/class/input/event*/device/enable` | cpufreq `policy*/scaling_max_freq` (standard), the KGSL devfreq, the backlight names above, `/sys/class/udc` | the fork's device profiles | next (the fork) |

### What each treble form does

The sections below say, per bridge, what the treble form reads or calls, how it maps to what the bridge gives iOS, and
how it was tested. Until a bridge's step is done its row above says next.

**Backlight** (`runtime/bridges/brightness`, README "The two backends"). Treble: the backlight class device by its
standard names, `/sys/class/backlight/{panel0-backlight,panel1-backlight,backlight,lcd-backlight,panel}/max_brightness`
read in that order (named files), the whole range, One UI's value back at the close; the touch IC's power is left
alone and the light sensor is off (one line each). Tested: `brightness/tests.rs` `treble` (C: `test_brightness.c`; both backends on one fake sysfs:
samsung takes `panel` and halves 51000, treble takes `panel0-backlight` whole and never writes `tsp/enabled`; a
vendor's own name: treble's one missing line and None, samsung with the fallback; 105 checks in the C), the stand-in phone
(`tests/phone/hw-backend.sh`: an S24, another phone, an odd one; 9 checks). On the phone the default proves itself by
`hw: backlight: backend samsung (the default)` followed by the same `brightness: panel on: ...` and `brightness:
touch: 1 IC ...` lines as before; a treble boot (`--hw-backend-backlight treble`) by `brightness: panel on:
/sys/class/backlight/panel0-backlight/brightness, 1..N of N` and the touch line `treble: no vendor-neutral power node`.

**The HAL client** (`runtime/bridges/hal/`, the crate `onehal`, which `onebridges` re-exports as `hal`): `Hal::open` opens `/dev/binder` (the binder layer the Wi-Fi supplicant's client uses,
`hal/binder.rs`, `hal/aidl.rs`), asks servicemanager for the instance by name (`getService`; no wait, no list walked), checks
the object's descriptor (`_NTF`) and reads its version; then plain calls. Each treble bridge has its own connection (one
binder looper thread each, SCHED_OTHER, idle: no HAL calls back into it); samsung opens none. A HAL that is not registered is the bridge's
one missing line. The method codes are the order of AOSP's frozen AIDL files (stable AIDL only appends), [I] until a
phone answers. The tests' fake servicemanager and HALs: `hal/fake.rs` (the bin `fake-hal DIR`, `cargo run -p onebridges --bin fake-hal`, values read
from files at every call), used by `tests/hal_binder.rs` and the stand-in phone.

`hal/power.rs` is its client for the power HAL's hint sessions (`android.hardware.power.IPower/default`, version 2 and
later): create, target, report, threads (version 4), close. `setMode` and `setBoost` are never called. A list of threads
that is empty, longer than 31, names one twice or names one that is not a live thread of the session is refused before
the binder call. The 128-byte vendor field holds the count and 31 IDs (iDroid #4069). When our process is
killed, the driver drops its reference and the HAL's session object is released. Tested against the fake HAL on a real
binder driver (`tests/hal_binder.rs` `test_power`); not yet on a phone.

**Battery** (`runtime/bridges/battery`, README "The two backends"). Treble: the health HAL,
`android.hardware.health.IHealth/default`, one `getHealthInfo()` per read; `HealthInfo` becomes what the nodes would
have said and the same mapping follows. Read only (`update()` and callbacks never called). Tested: `battery/tests.rs` `health` (C: `test_battery.c`)
(the parcel both ways, an older HAL's shorter one, a bad one, the mapping; 83 checks in the C, the 65 samsung ones unchanged),
`tests/hal_binder.rs` (C: `test_hal_binder.c`; against the fake on a real binder driver: a read, a change, the HAL's death, not registered, the
fallback), the stand-in phone (6 checks: `batteryctl` on the S24's nodes and through the fake health HAL, a phone
with only the HAL). On the phone: `hw: battery: backend samsung (the default)` then the same `battery: on:
/sys/class/power_supply, ...` line; a treble boot by `battery: on: the health HAL
android.hardware.health.IHealth/default (version N), ...` and the same `ONEIOS BATTERY` line in iOS's log.

**Thermal sensors** (`runtime/bridges/thermal`, README "The two backends of the sensors"). Treble: the thermal HAL,
`android.hardware.thermal.IThermal/default`, one `getTemperatures()` per reading: cpu, gpu, soc (CPU, GPU, SOC), the
battery, and the case from the HAL's SKIN sensor (samsung: Samsung's `lrp`). The policy is untouched and the same for
both: a SKIN of 41.2 C gives the level `lrp` 41.2 C gives. Tested: `thermal/tests.rs` (C: `test_thermal.c`, 81 checks, the 72 samsung ones
unchanged), `tests/hal_binder.rs` (a reading, a hotter one to HEAVY, the HAL's death, not registered, no
temperature), the stand-in phone (4 checks: `thermalctl` on the S24's zones and through the fake HAL, another
phone's CPU/SOC/skin). On the phone: `hw: thermal: backend samsung (the default)` then the same `thermal: on: N zones;
case ... (lrp)` line; a treble boot by `thermal: on: the thermal HAL android.hardware.thermal.IThermal/default
(version N), K temperatures; case ... (SKIN)`.

**Vibrator** (`runtime/bridges/haptics/haptic.rs`, `vibrator.rs`). Treble: the vibrator HAL,
`android.hardware.vibrator.IVibrator/default`, behind the same worker, mapping and counters: an effect is `on(length)`
(no callback) then, when `getCapabilities()` has `CAP_AMPLITUDE_CONTROL`, `setAmplitude(level / 255 x gain)` (AOSP's
vibrator service orders them so); a stop and the close are `off()` (the close always sends one: the motor is stopped
whatever the worker believed). The period has no place in `on()`: the HAL plays at its own resonance. Not registered:
one missing line and no actuator for iOS, or the evdev search with `hw-backend-fallback=1`. Tested: `tests/hal_binder.rs`
(on and amplitude for two intensities, a stop, the close, no amplitude control, not registered, the fallback), the
stand-in phone (3 checks: `bridgectl haptic 40` with the fake HAL's call log). The samsung tests (`haptics/test_haptic.rs`, C: `test_bridges.c`)
unchanged. On the phone: `hw: haptics: backend samsung (the default)` then the same `haptics: on: /dev/input/eventN
...` line; a treble boot by `haptics: on: the vibrator HAL android.hardware.vibrator.IVibrator/default (version N,
capabilities 0x...)` and `haptics: effect N played on the vibrator HAL`.

### Tested (2026-11-15, the hw-backend branch, the C tree) and what is next

- `runtime/host-tests.sh`: all pass (loader, xnuhost incl. the config checks, display, bridges incl. test-binder,
  camera, links, package). One run on a box at load 17 failed one timing check of the virtio-gpu lanes
  (`test_xnuhost.c` 951, a 2 s wait; nothing of this branch), which passed in two runs alone and in `make -C
  runtime/xnuhost test` (13883 checks, the test kernel booted). The bridges: `hw_backend` 55, brightness 105, battery 83, thermal 81, `hal binder` 37,
  bridges 295, wifi 162 checks, 0 failures; the samsung checks that were there before are unchanged.
- The stand-in suites (`tests/phone/modes.sh`, both `/proc` modes): phone 222 (22 of them `hw-backend.sh`), app 65,
  cycle 103, all ok. The cycle suite needs a short run folder in a worktree with a long path (`MODES_RUN=/tmp/...`):
  its tmux socket path is longer than a Unix socket allows otherwise (`File name too long`), a fault of the suite
  (main a591c08), not of this branch.
- Not run on a phone (no phone on the build box). With nothing set the phone is samsung everywhere; the only new
  lines are the `hw: <bridge>: backend samsung (the default)` ones.
- Next: the light sensor's treble form (the sensors HAL: events through an FMQ); Wi-Fi (the interface's name from
  nl80211), Bluetooth (the AIDL `IBluetoothHci`) and the display (the DRM card found at run time) after
  fix-settings-wifi-cpu, fix-bt-virtual and fix-boot-black merge; the camera provider's instance from
  servicemanager's list; `oneios-tool phone backlight` with the treble names; the fork's device profiles
  (`oneos/interface.md` 6b). The first phone boot with `--hw-backend treble` checks the HALs' codes ([I] above).

## 7h. The host device (host-device, 2026-11-21)

One tree for every known host phone: xnuhost finds which phone it runs on at its start and takes that phone's
defaults from one compiled-in table, `runtime/bridges/hw/host_device.rs` (its API: `onebridges::hw::host_*`).
The same table is published twice more (2026-12-03): `oneios-tool devices --json` writes it as a runtime package's
`lib/devices.json` (step 1e of `runtime/package.sh`), and the repo commits it at its root as `devices.json` —
regenerated by the `oneios-phone` guard test when the table moves — so the OneOS app can read the host-device list
from `https://raw.githubusercontent.com/akshaynexus/OneiOS/main/devices.json` before any runtime is staged
(tools/oneios-tool/README.md, "devices").
The table is the source of truth: the host profile files (`profiles/host-galaxy-s24-ultra-sm8650.toml`, one for every S24 Ultra model number,
the SM-S928W too; `profiles/host-galaxy-s25-ultra-sm8750.toml`, `profiles/host-galaxy-s25-sm8750.toml`, `profiles/host-galaxy-s25-plus-sm8750.toml`, `profiles/host-galaxy-s26-ultra-sm8850.toml`, `profiles/host-galaxy-s26-sm8850.toml`, `profiles/host-galaxy-s26-exynos-s5e9965.toml`, `profiles/host-galaxy-s23-sm8550.toml`, `profiles/host-xiaomi-mi-a3-sm6125.toml`) are records for
the port docs and are read by no code (the runtime package carries them in `lib/profiles/`, beside the IPSW profiles). The bridges' ctl tools (`brightctl`, `batteryctl`, `thermalctl`,
`bridgectl`) and `oneios-tool phone status` use the same table.

**What is read** (once, read only): the properties `ro.product.model`, `ro.product.device`, `ro.board.platform`,
`ro.soc.model`, `ro.soc.manufacturer` (bionic's property area, as xnuhost's `usb.rs` reads it: `__system_property_find` and
`__system_property_read_callback`), and as fallbacks `/sys/devices/soc0/machine`, `/sys/devices/soc0/soc_id` (logged
only) and `/proc/device-tree/compatible`. Named entries match first by their model or codename rules.
Only incomplete identities fall through to the SoC, soc0 machine, platform and device tree.

**Automatic profiles** are session defaults for Android phones whose nonempty model and codename
are both different from `unknown` and match no row. An SM8650 alone cannot give such a phone the
S24 Ultra's tested takeover, clocks, pen or thermal settings. The backend uses the existing Samsung
or Treble decision, with Treble haptics and evdev fallback under explicit settings. A connected internal
DRM connector's first valid mode supplies fallback dimensions (240–8192 on each axis). KMS still drives
the actual session. GPU node discovery is diagnostic. The [iKernel Metal check](gpu.md#automatic-profile-graphics)
must succeed on the hardware. The 55 °C battery return and latched CPU cap still apply.
The profile stays out of `devices.json` until a contributor reviews a [device test](../CONTRIBUTING.md#report-a-device-test).

**Precedence:** an explicit setting (the command line; the image set's `xnuhost.conf` or the overlay's; an
environment variable that is set) > the table's default > the built-in default.

| Setting (xnuhost; the ctl tools' variable) | Values | What |
|---|---|---|
| `host-device` (`ONEIOS_HOST_DEVICE`) | `auto` (default), `none`, a name below | `auto`: detect; `none`: no entry, today's defaults (nothing is read); a name: that entry whatever the phone says (the properties are still read for the log). A name that is not in the table is refused at start |
| `host-props=FILE` (`ONEIOS_HOST_PROPS`) | a getprop dump | read instead of the property area: `adb shell getprop` lines (`[key]: [value]`) or `key=value` (build.prop). Host tests; a PC replaying a phone. A file that cannot be read is refused |
| `host-root=DIR` (`ONEIOS_HOST_ROOT`) | a folder | stands for `/` for the sysfs and proc fallbacks (tests) |

**The table** holds settings that already exist as options. Marks follow `docs/s25.md`.
`xnuhost --host-info` prints `takeover=yes` on a tested row and `takeover=untested` otherwise.

| Name | Matched by | Defaults it changes | Why, and what is not set |
|---|---|---|---|
| `galaxy-s24-ultra` | `SM-S928*` (every S24 Ultra model number: below), `e3q`, SoC `SM8650`, platform `pineapple` | `pen=auto`, `encoder=auto`, `session-mode=takeover`, `display-ack=send`, `gpu-level=hold`, `gpu-anim-hold-ms=1200`, `cpu-ui-hold-ms=250`, `sensors-hz=20`, `ram-session-reserve=2048M`, `thermal-cap-uclamp-max=448`, `thermal-cap-dwell-ms=120000`, `boot-args-add=oneios-cpufreq-classes=0x3c8 oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1`, `ONEIOS_CPU_FAST_FIRST=1`, `ONEIOS_CPU_PIN_CORE_CTL=1` (2026-12-07) | the home device: promoted from the owner's stable Boot 15k/15l S24 Ultra config (settled at 114–168% host CPU, case 30.2 °C, SoC 37–57 °C, 0 thermal bounces; vs issue #133 defaults at 740% CPU / 50.5 °C case / 26 bounces under legacy `0x63` crowding without uclamp or `0115`/`0117`/`0125`). SM-S928 Takeover replaces the listed clock holds with `gpu-level=deadline`, `gpu-anim-hold-ms=0` and `cpu-ui-hold-ms=100`. The updated switch defaults to DRM when a DRM card is present and no display override is set; only DRM Takeover defaults to `gpu-kgsl-ui-rb=1`. It uses the parallel CPU display copy unless `display-drm-gpu-blit=1` is set explicitly. Older switch scripts retain SHM unless configured explicitly. Hosted mode and other model families keep their existing defaults. `takeover: true`: `session-mode=takeover` is default in sessions (`session-mode=hosted` overrides) |
| `galaxy-s25-ultra` | `SM-S938*`, `pa3q`, `SM8750`, platform `sun` [F] (YumikoHayamato/OneiOS: the fork's SM-S938B) | `panel-fallback=1440x3120@120`, `width=880`, `height=1912`, `scale=2`, `hz=60` (2026-12-08, DriftCore647), `pen=auto`, `encoder=auto`, `decoder-av1-seq=1`, `session-mode=takeover`, `display-ack=send`, `gpu-level=deadline` (2026-12-08; was `hold` + `gpu-anim-hold-ms=1200`), `cpu-ui-hold-ms=250`, `sensors-hz=20`, `ram-session-reserve=2048M`, `thermal-cap-uclamp-max=320` (2026-12-08; was 448), `thermal-cap-dwell-ms=120000`, `boot-args-add` (built-in buttons/haptics + `0117`/`0122`/`0125`/prox/baro), `ONEIOS_THERMAL_SOC_TRIPS=1`, `ONEIOS_THERMAL_SOC_SAMPLES=3`, `ONEIOS_THERMAL_SKIN=39,42,44,46,47` (2026-12-08: the step from a 47 C case), `ONEIOS_CPU_FAST_FIRST=1`, `ONEIOS_CPU_PIN_CORE_CTL=1`, `ONEIOS_CPU_ALL_P=1` | [F] the fork's sessions 1-7 (2026-11-19, One UI 9.0) + DriftCore647 sessions 1-19 + S24 Ultra Boot 15k/15l thermal/efficiency defaults (2026-12-07). Not set: the backlight (`panel0-backlight` max 12750 [F], One UI's manual top not measured on this phone; the S26's 2300 is not assumed). `ONEIOS_CPU_ALL_P=1` puts all 8 homogeneous Oryon cores in P so no `oneios-cpufreq-classes` override is added |
| `galaxy-s25` | `SM-S931*`, `pa1q`, `SM8750`, `sun` [F] (the `S931BXXUCDZIF` vendor_boot DT compatible list) | `panel-fallback=1080x2340@120`, `corner-radius=34`, `encoder=auto`, `session-mode=takeover`, `hw-backend-thermal=treble`, `hw-backend-fallback=1`, `display-ack=send`, `clocks-top=oneui`, `gpu-level=deadline`, `gpu-anim-hold-ms=400`, `cpu-ui-hold-ms=100`, `sensors-hz=20`, `ram-session-reserve=2048M`, `thermal-cap-uclamp-max=320`, `thermal-cap-dwell-ms=60000`, `boot-args-add` (built-in buttons/haptics + `0117`/`0122`/`0125`/prox/baro), `ONEIOS_THERMAL_SOC_TRIPS=1`, `ONEIOS_THERMAL_SOC_SAMPLES=3`, `ONEIOS_THERMAL_SKIN=39,42,44,46,47`, `ONEIOS_CPU_FAST_FIRST=1`, `ONEIOS_CPU_PIN_CORE_CTL=1` | [F] a 1080x2340 panel (`PA1_S6E3FAE_AMB616FL03`) with 34 dp / 102 px rounded corners (`corner-radius=34`, NoNameBuilder/OneiOS `120df342`); built-in side and power keys (`23b9b85f`); case temperature from the stock `android.hardware.thermal` HAL `SKIN` sensor with file fallback (`9bed1282`); the base-model efficiency defaults do not establish a fix for delayed GPU startup or hard resets (#149) |
| `galaxy-s25-plus` | `SM-S936*`, `pa2q`, `SM8750`, `sun` [F] | `panel-fallback=1440x3120@120`, `hw-backend-haptics=treble`, `hw-backend-fallback=1`, `encoder=auto`, `session-mode=takeover`, `display-ack=send`, `gpu-level=hold`, `gpu-anim-hold-ms=1200`, `cpu-ui-hold-ms=250`, `sensors-hz=20`, `ram-session-reserve=2048M`, `thermal-cap-uclamp-max=448`, `thermal-cap-dwell-ms=120000`, `boot-args-add` (built-in buttons/haptics + `0117`/`0122`/`0125`/prox/baro), `ONEIOS_THERMAL_SOC_TRIPS=1`, `ONEIOS_THERMAL_SOC_SAMPLES=3`, `ONEIOS_CPU_FAST_FIRST=1`, `ONEIOS_CPU_PIN_CORE_CTL=1` | [F] QHD+ 1440x3120@120 panel, built-in side/power keys, hardware encoder, Treble `IVibrator` haptics default with evdev fallback (native `sec_vibrator_inputff` unverified `[U]`), plus the shared 12 GB Snapdragon flagship thermal/efficiency defaults (2026-12-07) |
| `galaxy-s26-ultra` | `SM-S948*`, `m3q`, SoC `SM8850`, platform `canoe` [F] (YMGPwcca/OneiOS: the fork's SM-S948B, `S948BXXS4BZIG`; codename and platform since 2026-11-23, `docs/s26.md`) | `encoder=auto`, `session-mode=takeover`, `display-ack=send`, `gpu-level=deadline`, `s26-gpu-refresh-budget=1`, `s26-gpu-blob-prep=1`, `gpu-anim-hold-ms=1200`, `cpu-ui-hold-ms=250`, `sensors-hz=20`, `ram-session-reserve=2048M`, `thermal-cap-uclamp-max=448`, `thermal-cap-dwell-ms=120000`, `hz=60`, `clocks-top=oneui`, `boot-args-add` (`0117`/`0122`/`0125`/prox/baro), `hw-backend-haptics=treble`, `touch-rim-mm=5`, `ONEIOS_BRIGHT_MAX=2300`, `ONEIOS_AUDIO_PROBE_PREFILL=1`, `ONEIOS_CAMERA_RAW=0`, `ONEIOS_CPU_FAST_FIRST=1`, `ONEIOS_CPU_PIN_CORE_CTL=1` | [F] `ONEIOS_AUDIO_PROBE_PREFILL=1` + `ONEIOS_BRIGHT_MAX=2300` (conservative manual top vs 12750 HBM), plus the shared 12 GB+ Snapdragon flagship thermal/efficiency defaults (2026-12-07). `hz=60` + `clocks-top=oneui` [F] (2026-12-08, YMGPwcca/OneiOS `integration/sm8850-upstream`: the S26 Ultra runs at `hz=60` with One UI's CPU ceilings). The row also sets `gpu-level=deadline`, `s26-gpu-refresh-budget=1`, `s26-gpu-blob-prep=1`, `hw-backend-haptics=treble`, `touch-rim-mm=5` and `ONEIOS_CAMERA_RAW=0`: `hw-backend-haptics=treble` is required because `sec_vibrator_inputff` returns `EINVAL` on `EVIOCSFF`, and `touch-rim-mm=5` calibrates edge gestures to the 157 mm panel. `takeover: true` (`session-mode=hosted` overrides) |
| `galaxy-s26` | `SM-S942*`, `SM-S941*`, `SC-51G*`, `SCG36*`, `m1q`, `SM8850`, `canoe` [F] (burugou05-wq/OneiOS `e85405f1`: live docomo `SC-51G` / `SM-S942D` + 2026-12-07 community S26 defaults) | `panel-fallback=1080x2340@120`, `width=1179`, `height=2556`, `scale=3`, `hz=120`, `artwork-subtype=2556`, `corner-radius=39`, `encoder=auto`, `session-mode=takeover`, `display-ack=send`, `cpu-pin=1`, `brightness-hold-off=1`, `memory-class=auto`, `ram-session-reserve=2048M`, `task-trim-idle=20`, `hw-backend-haptics=treble`, `wifi-cell-if-no-wifi=1`, `cell-iradio=1`, `gpu-level=hold`, `gpu-anim-hold-ms=1200`, `cpu-ui-hold-ms=250`, `sensors-hz=20`, `thermal-cap-uclamp-max=448`, `thermal-cap-dwell-ms=120000`, `boot-args-add` (`0117`/`0122`/`0125`/prox/baro), `ONEIOS_BRIGHT_MAX=2300`, `ONEIOS_THERMAL_SOC_TRIPS=1`, `ONEIOS_THERMAL_SOC_SAMPLES=3`, `ONEIOS_CPU_FAST_FIRST=1`, `ONEIOS_CPU_PIN_CORE_CTL=1` | [F] FHD+ 1080x2340@120 panel (`mMaxLuminance 1275.0`), 8 Oryon cores (`cpu0-5` cap 741, `cpu6-7` cap 1024), Adreno 840 KGSL + `/dev/udmabuf`, thermal passive 105–114 C / hot 125 C (`docs/s26.md`). Guest canvas `1179x2556@3x` + `artwork-subtype=2556` + `corner-radius=39` avoids iOS 27 status-bar corner clipping; `hw-backend-haptics=treble` avoids evdev FF `EINVAL` errors; `cpu-pin=1`, `display-ack=send`, `brightness-hold-off=1`, `memory-class=auto`, `task-trim-idle=20`, `wifi-cell-if-no-wifi=1`, `cell-iradio=1` lock 120 Hz pacing, 12 GB memory management, and cellular fallback |
| `galaxy-s26-exynos` | `SM-S942*`, `SM-S941*`, `m1s`, `s5e9965`, `erd9965` [I] (burugou05-wq/OneiOS `e85405f1`) | `gpu=2d`, `panel-fallback=1080x2340@120`, `hw-backend-haptics=treble`, `hw-backend-fallback=1`, `ONEIOS_CPU_FAST_FIRST=1` | Exynos 2600 (`m1s`) profile: no KGSL (Xclipse 960 on amdgpu), so 2D fallback, FHD+ panel fallback and Treble `IVibrator` haptics with evdev fallback |
| `galaxy-a56` | `SM-A566*`, `a56x`, SoC `s5e8855` (the fork's gate: `ro.soc.model`), platform `s5e8855` [I] | `gpu=auto`, `panel-fallback=1080x2340@120`, `width=720`, `height=1560`, `scale=2`, `hz=60`, `return-graceful-ms=4000`, `hw-backend-haptics=treble`, `hw-backend-fallback=1` | [F] no KGSL (Xclipse 540 on amdgpu, `/dev/dri/renderD128`). `gpu=auto` since 2026-11-24 (`gpu=2d` before, when xnuhost's 3D half was drm2kgsl only): xnuhost's amdgpu renderer only when the kernel's gpuaddon carries the A56's Metal plug-in (`OneiOSRadeonMetal`) and the renderer's self-test passes at the start, else 2D as before with a `gpu: 2D only: ...` line ([a56-gpu.md](a56-gpu.md) 2; its 8 MiB GPU pool then unused); `gpu=2d` in the image's `xnuhost.conf` keeps it 2D. Not run on an A56. The panel: 1080x2340 [F] (the fork's `docs/a56-guide.md`), as for the S25. Since 2026-11-24 (the other A56 fork, Musicalista/OneiOS-A56 to `c83b9ca`, [a56.md](a56.md) "The second port"): the guest frame 720x1560 @2x at 60 Hz [F] (the same 360x780 points as 1080x2340 @3x, 2.25x fewer pixels for its CPU compositor; the display helper scales the frame to the panel; the frame is taken as one setting, and its scale wins over the image set's `scale=3` but not over the command line's, and not where the command line or the image set gives a width or a height); `return-graceful-ms=4000` [F] (hosted 0106 sends logd `SIGTERM` in that window, so iOS's log reaches the Data store); haptics on the AIDL vibrator HAL [I] (issue 73's log: `haptics: off: no force-feedback device with FF_PERIODIC + FF_SINE under /dev/input`; the fork found no vibrator either), with the evdev search behind it if the HAL is not registered. Bluetooth: the AIDL HAL, no HIDL one [F]: the probe finds it with no setting (section 4, "AIDL mode", 2026-11-24; not run on an A56). Touch, battery and thermal names [U]: samsung stays |
| `galaxy-a35` | Exact `SM-A356B`, `a35x`, `s5e8835` ([A35 port](a35.md)) | Hosted-only, 20F66, 2D at 720x1560 @2x / 60 Hz | The contributor reached the lock screen; upstream boot, touch and return are unverified. |
| `galaxy-a55` | `SM-A556*`, `a55x`, SoC `s5e8845`, platform `s5e8845` [F] (record `profiles/host-galaxy-a55-s5e8845.toml`, [a55.md](a55.md)) | `gpu=auto`, `panel-fallback=1080x2340@120`, `width=720`, `height=1560`, `scale=2`, `hz=60`, `return-graceful-ms=4000`, `astc=0`, `ios16-serial=ONEIOS16A55`, `ram-heap=1` | [F] the A55 5G on its own kernel (`6.1.162-android14-11`, read in a chroot on 2026-12-05): `soc0.machine` "Samsung A55X MEA OPEN board based on S5E8845", the device tree's `samsung,s5e8845`; no KGSL, the Xclipse 530 on `sgpu` (which speaks the amdgpu UAPI, `/dev/dri/renderD128`, version `3.42.0`, device `0x73a0`, family `147` = `AMDGPU_FAMILY_XCLIPSE`, 2 CUs, 1 shader engine); `/dev/udmabuf` 64 MiB / 1024 runs, but importing one panics this kernel ([a55.md](a55.md): `amdgpu_dma_buf.c:361` calls an op a udmabuf lacks), so `ram-heap=1` backs guest RAM with 4 MiB `/dev/dma_heap/system` DMA buffers reused by the GPU context. `gpu=auto` is the default (2026-12-18, #377; `gpu=2d` before): the session tries 3D with the shipped 20F66 Radeon plug-in after a self-test on the heap RAM, and lays itself out as 2D when either fails. The contributor demonstrated Metal on this GFX10.3 GPU with the updated Radeon kit in the 0.3.2 fork build; this combined build still needs a hardware retest. The guest frame 720x1560 @2x at 60 Hz [I], the A56's (the same 360x780 points as 1080x2340 @3x, 2.25x fewer pixels for the CPU compositor; the display helper scales it to the panel); `return-graceful-ms=4000` [I] (the same hosted-kernel 0106 window as the A56's); `astc=0` (as the A56: ASTC was measured on an Adreno phone only). Panel 1080x2340 at 120/60 Hz [F] (the DRM connector's modes). CPU: 4× Cortex-A78 (MIDR `0x411fd412`, to 2.75 GHz) + 4× Cortex-A55 (`0x412fd050`, to 2.05 GHz) [F], ARMv8.2-class with LSE atomics, RCpc and dot product, no PAC (cpuinfo has no `paca`/`pacg`), so `non-pac-emu=auto` turns on; no per-device class mask (a normal big.LITTLE). 8 GB RAM (`MemTotal 7606432 kB`) [F]; `ram-heap` fixes the guest's size at the start (the heap's pages are allocated at once), and the heap's own limit is half of RAM. `sec_touchscreen` touch and `sec_vibrator_inputff` as an evdev force-feedback device [F], so the default evdev haptics stays (the A56's treble haptics is not set); backlight `panel` (max 761) [F], no cap; side keys `gpio_keys` and `s2mpu15-power-keys` (never grabbed). Touch, battery and thermal node names [U]: samsung stays. The contributor reports boot, brightness and Metal-over-Vulkan on SM-A556E; upstream hardware validation is pending. `takeover: false` |
| `xiaomi-mi-a3` | `Mi A3*`, `laurel_sprout`, SoC `SM6125`/`Trinket`, platform `trinket` [F] (`akshaynexus/iOSPlus10` `laurel-sprout` `b2ffcac`; record `profiles/host-xiaomi-mi-a3-sm6125.toml`, [laurel-sprout.md](laurel-sprout.md)) | `gpu=auto`, `panel-fallback=720x1560@60`, `width=720`, `height=1560`, `scale=2`, `hz=60`, `return-graceful-ms=4000`, `astc=0`, `hw-backend=treble`, `hw-backend-fallback=1`, `ram-gpu-reserve=1024M` (2026-12-01: the KGSL SVM renderer's buffers are host memory beside the guest's RAM, [treble.md](treble.md)), `ram-tasks=200`, `ram-tasks-awake=100`, `ram-task-cost=2M`, `ram-session-reserve=512M`, `sensors-hz=25` (section 7i), `ONEIOS_BRIGHT_MAX=2047`; xnuhost also adds `oneios-cpufreq-classes=0x3c8` (section 1) | First non-Samsung Project Treble test device (`takeover: false`). [F] 4× Kryo 260 Gold + 4× Kryo 260 Silver (**ARMv8.0 only — no PAC/LSE/RCpc**: needs `arm64` iOS such as `profiles/ios-16.5-a56.toml` `20F66` first, or PAC-lowered userland), 6 GB RAM (`MemTotal 5738336 kB`), Adreno 610 v1 KGSL (`0x06010000`; its 4.14 kernel has no `/dev/udmabuf` and no `KGSL_MEMFLAGS_VBO`, so `gpu=auto` runs 3D Metal on the KGSL SVM renderer, [gpu.md](gpu.md) 2.4e), 720×1560@60 AMOLED (320 dpi `@2x`, DCS backlight max `2047`), Goodix GT9883 / FocalTech FT3518 evdev touch, PM6125 PON + GPIO 5 side keys (never grabbed), LineageOS 24 on 4.14 legacy HIDL vendor. **Booted with OneiOS to the lock screen on 2026-12-01** (iOS 27.2.1 `24B156`, Treble standalone, 3D on KGSL SVM; [laurel-sprout.md](laurel-sprout.md)) |
| `galaxy-s23` | `SM-S911*` (S23 base, issue #111), `dm1q`, SoC `SM8550`, platform `kalama` [F] (record `profiles/host-galaxy-s23-sm8550.toml`, [s23.md](s23.md)) | `panel-fallback=1080x2340@120`, `hw-backend-haptics=treble`, `hw-backend-fallback=1`, `session-mode=takeover`, `display-ack=send`, `gpu-level=hold`, `gpu-anim-hold-ms=1200`, `cpu-ui-hold-ms=250`, `sensors-hz=20`, `thermal-cap-uclamp-max=640`, `thermal-cap-dwell-ms=30000`, `cpu-pin-core-ctl=0` (over the row's environment; PR #402), `boot-args-add` (`0115` `0x3c8` + `0117`/`0122`/`0125`, 15 idle jobs off, prox/baro; Siri's `siriknowledged` and `modelcatalogd` stay on), `ONEIOS_CPU_FAST_FIRST=1`, `ONEIOS_CPU_PIN_CORE_CTL=1` | [F] the issue's SM-S911B: Snapdragon 8 Gen 2 (`SM8550`/kalama), Android 17 One UI 9 (`S911BXXUAGZIF`), 5.15 GKI kernel, Adreno 740 v2, 1080x2340@120 panel, 8 GB RAM, big.LITTLE Cortex-X3/A715/A710/A510. Gets the same thermal/efficiency/big.LITTLE defaults as S24 Ultra (2026-12-07), keeping the default `1536M` RAM reserve (not `2048M`) for 8 GB RAM, and Treble `IVibrator` haptics default with evdev fallback (`vibrator` `[U]`). Hosted XNU booted on an S23 by PR #402's author (2026-12-15, [s23.md](s23.md)); this merge is host-tested only. `takeover: true` |

**The S24 Ultra's models.** One entry for every model number, matched by `ro.product.model`'s prefix (record: `profiles/host-galaxy-s24-ultra-sm8650.toml`; host-tested for
each one below: `runtime/bridges/hw/test_hw_backend.rs`, `host.rs`, `scripts/port/test-verify-host.sh`, `tools/oneios-tool/tests/phone/run.sh`):

| Model | Market | What is known |
|---|---|---|
| SM-S928B | Europe, Asia (global) | [F] the owner's phone: e3q, SM8650, platform pineapple; every session in this tree |
| SM-S928U, SM-S928U1 | US carrier, US unlocked | e3q, SM8650 [I] (one hardware family); not booted with iOS |
| SM-S928W | Canada (CSC XAC) | The same path as the B in the runtime and in the OneOS fork (its profile `s-ultra-8650`, the iOS 27 card, the switch's own check, the custom-ROM rule since fork 0.4.89: host-tested there too). the US carrier model's bootloader and vendor partition under its own firmware: `ro.bootloader` `S928USQU6EZIF`, `ro.product.vendor.model` `SM-S928U`, firmware `S928WVLU6EZIF` [F per the OneOS fork's public issue 128, a stock phone, 2026-11-10]. Nothing in the runtime reads either, so its own model matches. e3q, SM8650, pineapple [I]; its side keys, panel, touch and pen nodes, backlight path, thermal zones and HAL instance names [U] (the B's are kept: same hardware [I]). Root: KernelSU as on the B; whether its bootloader can be unlocked is [U] (the user's own matter). Not booted with iOS |
| SM-S928N, SM-S9280 | Korea, China | e3q, SM8650 [I]; not booted with iOS |
| SC-52E, SCG26 | Japan (docomo, au) | Codename [U]. With a complete identity the runtime needs a matching codename to select this row. Sharing SM8650 alone gives no tested status. |

Which keys an entry may hold: xnuhost settings that `config.rs` merges as device defaults (`gpu`, `panel-fallback`, `corner-radius`, `artwork-subtype`, `boot-args-add`, `thermal-cap`, `thermal-cap-dwell-ms`, `thermal-cap-uclamp-max`, `display-ack`, `gpu-anim-hold-ms`, `cpu-ui-hold-ms`, `gpu-level`, `s26-gpu-refresh-budget`, `s26-gpu-blob-prep`, `hz`, `width`, `height` and `scale` (one frame), `ram-heap`, `ios16-serial`, `return-graceful-ms`, `astc`, `pen`, `encoder`, `decoder-av1-seq`, `session-mode`, `wifi`, `sensors-hz`, `memory-class`, `brightness-hold-off`, `task-trim-idle`, `cpu-pin`, `wifi-cell-if-no-wifi`, `cell-iradio`, `touch-rim-mm`, `ram-*`, `hw-backend*`; an entry with another key makes xnuhost refuse to start, and the test `config::tests::host_device` forces every entry and checks each default lands), and environment variables a bridge reads (`ONEIOS_BRIGHT_MAX`, `ONEIOS_THERMAL_SOC_TRIPS`, `ONEIOS_THERMAL_SOC_SAMPLES`, `ONEIOS_THERMAL_CAP_DWELL_MS`, `ONEIOS_CPU_*`; xnuhost sets them while it has one thread, without overwriting a variable the session set). **Unknown Android phones** (no matching row, with Android properties present and `host-device` not `none`) default haptics to the Treble `IVibrator` HAL with evdev fallback (`hw-backend-haptics=treble`, `hw-backend-fallback=1`) unless `hw-backend` or `hw-backend-haptics` is set explicitly; phones with verified native `sec_vibrator_inputff` (`galaxy-s24-ultra`, `galaxy-s25-ultra`, `galaxy-s25`, `galaxy-s26-ultra`) stay on the native evdev backend. `gpu`'s default moved with this: unset until the config's finish (C: `xh_config_finish`), so an image set's `gpu=` is now taken (it was read and dropped before; no image this tree writes has one).

**The log line** (xnuhost's start, right after `xnuhost: session ABI ...`):

```
host: galaxy-s24-ultra (Galaxy S24 Ultra (SM-S928, SM8650)), matched by ro.product.model=SM-S928B; read: ro.product.model=SM-S928B ro.product.device=e3q ro.board.platform=pineapple ro.soc.model=SM8650 ro.soc.manufacturer=QTI; defaults: none (today's)
host: galaxy-a56 (Galaxy A56 (SM-A566, Exynos 1580)), matched by ro.product.model=SM-A566E; read: ...; defaults: gpu=auto, panel-fallback=1080x2340@120, width=720, height=1560, scale=2, hz=60, return-graceful-ms=4000, astc=0, hw-backend-haptics=treble, hw-backend-fallback=1
host: galaxy-a56 (...), ...; defaults: gpu=auto not taken (the command line or the image set gives it)
host: galaxy-a55 (Galaxy A55 (SM-A556, Exynos 1480)), matched by ro.product.model=SM-A556B; read: ...; defaults: gpu=auto, panel-fallback=1080x2340@120, width=720, height=1560, scale=2, hz=60, return-graceful-ms=4000, astc=0, ios16-serial=ONEIOS16A55, ram-heap=1
host: galaxy-s26-ultra (...), matched by ro.product.model=SM-S948B; read: ...; defaults: ONEIOS_BRIGHT_MAX=2300, ONEIOS_AUDIO_PROBE_PREFILL=1, ONEIOS_CAMERA_RAW=0, ONEIOS_CPU_FAST_FIRST=1, ONEIOS_CPU_PIN_CORE_CTL=1, hw-backend-haptics=treble
host: automatic (untested), engine=ikernel metal=required gpu-probe=drm-amdgpu panel=1080x2340 backend=samsung; read: ro.product.model=SM-A576B ro.product.device=a57x ...
host: detection off (host-device=none): today's defaults
```

The ctl tools print the same line first (`bridges: host: ...`, or `  host: ...` in `bridgectl`); `bridgectl host` prints
what was read, the match and the whole table (read only, safe beside One UI and beside a session).

**Tested** (2026-11-21, on the PC, the C build; no phone; the same cases now in Rust): `runtime/bridges/hw/test_hw_backend.c` (now `test_hw_backend.rs` `host_device`) (each phone, a codename, a SoC and
a platform alone, soc0's machine, the compatible list, an unknown phone, getprop and build.prop dumps, forced, none, a
bad name, a missing file, the environment's defaults taken and kept, the ctl tools' line); `runtime/xnuhost/tests/test_xnuhost.c` (now `runtime/xnuhost/src/config/tests.rs`)
`test_host_device` (the S24 Ultra, an unknown phone, no property area, the S25s and the S26 finish to exactly the config of
`host-device=none`; the A56's `gpu=auto` (`gpu=2d` before 2026-11-24) under the command line and the image set, and `gpu-node=`; the image set's `host-device=none`;
every entry forced); the stand-in phone (`tools/oneios-tool/tests/phone/hw-backend.sh`: `brightctl` on an S26 Ultra's
panel, 1..2300 of 12750 detected, 1..12750 with `none` or the S24's properties, a set `ONEIOS_BRIGHT_MAX` kept; `run.sh`:
`phone status`'s host line for each phone). 2026-11-23, on the build laptop: every S24 Ultra model number above (SM-S928B, U, U1, W, N, 0; the W with its US vendor model and bootloader) in `test_hw_backend.c` (the C, on main), `host.rs`, `test-verify-host.sh` and `run.sh`; the same day in the Rust (`cargo test -p onebridges host_device`, `test_hw_backend.rs`): those models, the stock SM-S928W, and the S26 Ultra by its codename `m3q` and by its platform `canoe` alone; `cpu::test_cpu::cpu` has the S26 Ultra's SM8850 topology (the C's `test_bridges.c` `test_cpu`). The S26 Ultra row reports `host-info: device=galaxy-s26-ultra takeover=yes clocks-top=oneui (matched by ro.product.model=SM-S948B)` (`docs/s26.md`); other first phone starts show the line above, and on the S24 Ultra it says `galaxy-s24-ultra ... defaults: none (today's)`.

## 8. Sources

| What | Repository and commit |
|---|---|
| Stock device trees (decompiled): CPUs, haptics, audio, Wi-Fi, Bluetooth, camera slots | [samsung-sm8650/android_kernel_samsung_sm8650-devicetrees@2f6a973](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650-devicetrees/tree/2f6a9734e556f2f7680b0094bec4ad4671157f8b) (`samsung/e3q_eur_openx_w00_r09.dts`, `qcom/pineapple-v2.dts`) |
| Samsung's kernel source: CS40L26 and sec_vib_inputff drivers, `e3q_defconfig`, `drivers/optics/stk6d2x*.c` (the light sensor) | [samsung-sm8650/android_kernel_samsung_sm8650@809f7ed](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650/tree/809f7edaad95be2f60ce09f577fe5104d8940214) |
| Common device tree: HAL binaries (Bluetooth HIDL 1.1, vibrator service, camera provider, sensor modules) | [samsung-sm8650/android_device_samsung_sm8650-common@48c66f6](https://github.com/samsung-sm8650/android_device_samsung_sm8650-common/tree/48c66f6543b31784fce4e7d23ea855897f18ce6e) |
| e3q device tree: Wi-Fi and Bluetooth firmware names | [samsung-sm8650/android_device_samsung_e3q@fb2ba30](https://github.com/samsung-sm8650/android_device_samsung_e3q/tree/fb2ba3010d59c0f38ddf81aef7fd9c78e2172860) |
| Other trees seen, not used: Samsung OSS builds with KernelSU, the Gunyah kernel | `YuzakiKokuban/android_kernel_samsung_sm8650` (7c7f8dd), `Andy312432/android_kernel_samsung_sm8650_gunyah` (bacbd93) |
| iOS-side ports | iOSPlus10 (local, read-only): `patches/laurel/xnu/2700-laurel-pmi632-haptics.patch`, `2600-laurel-bluetooth-wcn3990.patch`, `docs/laurel_sprout/{haptics,bluetooth,camera,audio}.md` |
| Guest drivers taken unchanged | UniXNU-droidvm f9121cd (`external/UniXNU-droidvm/package/`), `docs/references.md` |
| What other ports would fix in the open areas (sensors, auto-brightness, camera, audio, Bluetooth), ranked, with licences, effort and proof lines (2026-11-25, research only: nothing ported then) | [ports-2026-11-25-hw.md](ports-2026-11-25-hw.md): ios-redfin 23019ab4, ios-guacamole 53e6c5e, UniXNU-sheng c8f92b2, UniXNU-droidvm f9121cd, Jesvi-iOS a13e406 |
| The owner's phone | board notes of 2026-11-10 in `docs/agents.md` (shell and root reads) |

Only single files were fetched from the kernel and device repositories (raw downloads at the pinned commit) and one
shallow clone of the 748 KiB devicetrees repository; nothing of them is in this repository.

## Galaxy S25 (SM-S931B, SM8750)

The second target; the facts, what changed for it and what is unknown are in [s25.md](s25.md). Ported here so far:
the CPU topology rule (`runtime/bridges/cpu/topology.rs`: a Qualcomm core, MIDR implementer 0x51, is never E, and a
host whose cores are all P but of different speeds lends its slowest cores to the guest as E vCPUs), the
read-only phone probe (`tools/probe/s25-probe.sh`), and — for the S25 Ultra (SM-S938, pa3q) — the Adreno 830 fence
default (`0007-a830`), `virgl_fence_table_init`, the host profile, `scripts/port/verify-host.sh`,
`scripts/phone/ssh-forward.sh` and the guest shell builders ([s25.md](s25.md), "Galaxy S25 Ultra"). The S24 Ultra sections above stay as they were.
