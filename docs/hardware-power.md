# Battery, thermals and display power

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Keep [return and battery safeguards](../CLAUDE.md#protect-the-return-to-one-ui) enabled. Distinguish battery, enclosure and SoC temperatures in every comparison. Use [panel policy](#s24-ultra-panel-policy-boot-35) for the S24 Ultra and [thermal bridge details](../runtime/bridges/thermal/README.md) for sensor interpretation.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 7c. Battery (battery bridge, 2026-11-11)

Details and the phone test: `runtime/bridges/battery/README.md`, `drivers/battery/README.md`.
Two backends since 2026-11-15 (section 7e): samsung, the `power_supply` nodes below (the default, unchanged); treble,
the health HAL (`android.hardware.health.IHealth/default`, `getHealthInfo`).

- **Before this**: iOS showed a near-empty battery with no charging state. [I] nothing published an `IOPMPowerSource`
  under the hosted kernel (none of the classes that do has its hardware here); no log or registry dump confirmed it.
- **Route**: `runtime/bridges/battery` reads `/sys/class/power_supply/` in xnuhost (read only, one normal-priority
  thread, every 3 s only while iOS listens); `OB_CH_BATTERY` carries one `struct ob_battery_state`, at once for a
  change of level or charging state, the rest at most every 30 s; `drivers/battery/OneiOSBattery.cpp` publishes it.
- [F 24A446 `powerd`, disassembled] it matches `IOServiceMatching("IOPMPowerSource")`, and its reader needs
  `BatteryInstalled` = true, `CurrentCapacity` and `MaxCapacity`.
- **The order** (since 2026-11-13, `drivers/battery/oneios_battery_props.h`): the guest asks the host before its service
  exists; the host's first reading is in the service's registry properties before `registerService()`, so powerd's first
  match reads the real ExternalConnected; that first publish sends no `kIOPMMessageBatteryStatusHasChanged`, and a later
  host message sends one only when a published value changed. Host-tested (`drivers/tests/host.sh`: 21 checks;
  `runtime/bridges/battery`: 65, among them the phone on its charger: the real state at the query, no report while it
  stays, an unplug and a plug each reported). The code before 2026-11-13 already put the first reading in before
  `registerService()`; it also messaged (to no client yet) at that publish. PC boot with a fake
  charger (2026-11-13): `ONEIOS BATTERY: on: IOPMPowerSource published at 100%, on power (ExternalConnected true, ...
  before registerService)` 3 s in, minutes before launchd.
- **The charging chime** [F 24A446 powerd and SpringBoard, disassembled; `drivers/battery/README.md` "The charging
  chime"]: powerd publishes `Play Charging Chime` = ExternalConnected; SpringBoard's `SBChargingController` chimes for
  an unmarked power source with it true, and at startup marks the connected ones silently only when its startup
  context has the boot overlay (backboardd's boot UI) or is dark. Phone, 2026-11-12 23:45 and again on a later boot
  (c1223f8, iOS log read): the "plugged in" sound played before the lock screen. **Proven** from that log: the boot
  overlay was still up (`addOverlay(1-init 2)`, `Current bootUI is an Apple Logo`) but its boot-UI activity assertion
  had timed out at 37 s before SpringBoard's startup context tested it, so the startup took the chime branch; no
  `isChimeDisabled:` line (not powerd, not a late power-source change). The battery service is not the cause; what the
  startup context's overlay test reads is the backboardd-saved overlay that a clean iOS shutdown leaves and the next
  boot restores. A session ends by killing xnuhost, so iOS never shuts down cleanly and nothing is saved: every boot
  looks like a boot after a crash. The fix is the return's graceful shutdown (`docs/booter.md` "The return",
  `return-graceful-ms`): ask iOS to power off before the kill so it saves its overlay. Host side built and tested; the
  guest half (iOS actually powering off) is the Mac's to build and is not yet verified.

| Android node | iOS key | Mapping |
|---|---|---|
| `battery/capacity` | `CurrentCapacity` (`MaxCapacity` = 100) | percent, clamped to 0..100 |
| `battery/status` | `IsCharging`, `FullyCharged` | Charging -> IsCharging; Full, or Not charging at 100 % on power -> FullyCharged |
| `usb,ac,wireless,pogo /online` (any > 0), or status Charging/Full | `ExternalConnected`, `ExternalChargeCapable`, `AppleRawExternalConnected` | never `otg` (a device on the port draws power from the phone) |
| `battery/present` | `BatteryInstalled` | missing: taken as present |
| `battery/temp` (tenths C) | `Temperature` (hundredths C [I]) | x 10 |
| `battery/voltage_now` | `Voltage` (mV) | numbers >= 100000 are µV, others mV |
| `battery/current_now` | `Amperage`, `InstantAmperage` (mA, + into the battery) | unit learned from size (>= 20000 is µA, sticky), sign from `status` |
| `battery/charge_full`, `charge_full_design` | `NominalChargeCapacity`, `AppleRawMaxCapacity`, `DesignCapacity` | numbers >= 100000 are µAh, others mAh; 5000 mAh if neither exists |
| computed: `charge_full` x percent | `AppleRawCurrentCapacity` | percent is the source of truth for the level |
| `battery/cycle_count` or Samsung's `battery_cycle` | `CycleCount` | |
| computed: remaining mAh / current | `TimeRemaining` (minutes) | 0xFFFF while unknown |

### Missing, unknown

- [F owner's phone, 2026-11-11, on USB] supplies: `ac battery max77775-charger max77775-fuelgauge max77775-otg mfc-charger
  otg pca9481-charger pogo sec-direct-charger usb wireless`. `usb/online`=1, `ac`, `wireless`, `pogo` 0; `battery/online`=19 is
  a cable type and is not read. `capacity`=100, `status`=Full, `temp`=389, `voltage_now`=4294000 (µV), `current_now`=74,
  `charge_full` and `charge_full_design`=5000000 (µAh), `cycle_count` empty, `battery_cycle`=1103.
- [U] `current_now`'s unit: 74 fits both 74 mA and 74 µA at Full. A reading of 20000 or more under load settles it (the
  learned unit); until then the number is taken as mA. Its sign in charging and discharging is not read either; the
  status gives it. `batteryctl` prints them; `ONEIOS_BATTERY_SUPPLIES`, `ONEIOS_BATTERY_MAH` and
  `ONEIOS_BATTERY_CURRENT_UNIT` override.
- [U] that SpringBoard's status bar and BatteryCenter follow `powerd` here, which is the point of the first session.
- [U] that `/sys/class/power_supply` is visible in xnuhost's session namespace (it is read from there).
- Battery health: `powerd`'s `AppleSmartBatteryPack` paths (health, per-cell data) find nothing and stay off.

## 7d. Thermal (thermal, 2026-11-12)

For the SM-S928 native runtime, the guest enclosure warning uses case and
battery readings when both are available. A SoC-only trapping decision
reports heavy pressure to iOS. The host still uses the full decision for
thermal protection. See [thermal reporting](../runtime/bridges/thermal/README.md#native-s24-ultra-enclosure-warning).

In native iKernel sessions, the interactive boost watchdog also reads case and
battery temperature. At its critical threshold, it releases its CPU and GPU
minimums together. Android's governors and hardware protections retain control.
See [native power controls](port-handoff/ikernel-power.md) for the S24 Ultra and
S25 Ultra evidence, recovery behavior and validation limits.

Details: `runtime/bridges/thermal/README.md` (sensors, levels, the step, `thermalctl`), `drivers/thermal/README.md`.
The sensors have two backends since 2026-11-15 (section 7e): samsung, the files below (the default, unchanged);
treble, the thermal HAL (`android.hardware.thermal.IThermal/default`, `getTemperatures`). The levels and the step are
the same for both.

### Interpreting high temperatures (9f6dc38, 14 November 2026)

Measured from outside at about +6060 s: `/proc/vmstat` pswpin +12190 and pswpout +10291 pages in 5 s (zram
compressing the guest's RAM: the memory fix is fix-ram-fit's), top 800 % with 226 % sys and 167 % user, xnuhost
148-155 %, battery 40.3 C charging (1.6 A at the boot); in the guest backboardd 291-364 %, Spotlight 78-107 %,
SpringBoard about 70 %. Two new lines say where the heat goes at the next boot, and what decides each part:

- `thermal: 30 s: host CPU ...` (the bridge, every 30 s: the host's busy, sys, user, irq; swap in and out KiB/s;
  xnuhost's own CPU; the battery's temperature, status and current; case and SoC): `runtime/bridges/thermal/README.md`.
  The periodic line and `thermalctl watch` report signed milliamps using the battery bridge's sticky µA detection.
  `ONEIOS_BATTERY_CURRENT_UNIT=u` or `=m` overrides that detection.
- `oneios-cpu-sys: 10 s: ...` after each `oneios-cpu:` line (the gpu archive, `OneiOSAdreno.cpp`): the same busiest
  processes' kernel time. **backboardd's 300 %:** its share in kernel time is its system calls, faults and IOKit calls,
  among them the framebuffer swap. A BGRA frame is presented from the surface's own pages (no copy in the guest; the
  copy into the display's buffer is xnuhost's device thread, `display: 10 s: flushes N, copy mean ...`, and the
  helper's into the Android buffer is the helper's); a half-float `RGhA` frame without `oneios-display-wide=1` and
  without the GOP presenter's GPU hand-off is converted to 8-bit sRGB by the CPU in the swap (`NativeLegacyDisplay`
  `convertHalfRows`, a full 1440x3120 frame each time), after waiting for the GPU's work in 100 us sleeps up to
  200 ms (`LegacyDisplayProbe.cpp` `waitForGpuWork`). Which one runs is the boot's `oneios-display: the compositor swaps
  format '...'` and `oneios-display: half-float frames: ...` lines. Mostly user time instead is Core Animation's and
  Metal's own work (metal2vulkan's translation, Turnip's command building): `oneios-ubt=backboardd` samples named
  with `oneios-tool sym` say which. Nothing is changed in the display path until those lines are read [the CPU
  conversion as a cause is a guess].
- **Spotlight:** the guest's `Spotlight` is the app (`/Applications/Spotlight.app`), the indexer jobs are
  `com.apple.searchd` and `com.apple.spotlight.IndexAgent` (24A446's launchd cache); `com.apple.spotlightknowledged` and
  `com.apple.hybridsearchd` are already disabled (`userland/config/daemons.toml` base). iOS runs its indexing as
  maintenance work, and plugged-in time is when its scheduler runs such work [Apple's documented behaviour for
  background tasks, not read in this build]. The least-risk test, no seed: one boot with
  `oneios-disable-jobs=com.apple.accessibility.axassetsd,com.apple.aonsensed,com.apple.prngseedd,com.apple.searchd,com.apple.spotlight.IndexAgent`
  (hosted 0053; keep the default list, axassetsd, aonsensed and prngseedd since 2026-11-22, in it). It writes the Data store's `disabled.plist`, so it stays for later
  boots until `oneios-enable-jobs=com.apple.analyticsd,com.apple.searchd,com.apple.spotlight.IndexAgent` (0044) turns
  them on again. Cost while off: search finds nothing new (apps, settings, mail, notes are not indexed). Not run.

### The phone in a session [F, the phone, 2026-11-12]

- Kept running: the kernel's 81 thermal zones (`step_wise`), LMh, `thermal-engine-v2` (empty
  `/vendor/etc/thermal-engine.conf`), `vendor.samsung.hardware.thermal-service`, the charger's own temperature limits.
  Gone with system_server: Samsung's case-temperature policy (SSRM) and the power HAL's boosts.
- The kernel's trips are junction trips: X4 90 C (`cpufreq-cpu7`), GPU 95 C (KGSL devfreq), DDR 90 C, the cores pause
  at 108-110 C, `xo-therm` 78/80 C, the BCL levels. They cap every Linux thread, xnuhost's too; nothing caps on the
  case temperature any more. xnuhost's thermal step does (inside the process only: thread affinities; no cpufreq,
  devfreq or `/sys/power` node is written, so a SIGKILL leaves nothing to restore).
- Sensors: `cpu-*`, `cpuss-*`, `gpuss-0..7`, `ddr`, `xo-therm` zones; `/sys/class/sec/sec-{ap,cf,lp,pa,wf}-thermistor`;
  `power_supply/battery/temp` and `lrp`. No `skin` zone. `lrp` is the case sensor Samsung's charger limits current by
  (device tree: 37-39 C with the screen on, 46 C `mix_v2_lrp_cond`).
- One UI's limits move: `policy7/scaling_max_freq` read 3187200, 3302400 and 3340800 kHz within a minute (hardware top
  3398400); the power HAL raised `scaling_min_freq` of all four policies to near their top in bursts.

### iOS's side [F 24A446]

thermalmonitord is product-tuned: `/System/Library/ThermalMonitor/V54AP-Info.plist` asks for an SMC
(`usesSMCSensorExchange`, group `zETM`), HID temperature sensors by name (`Tarc`, `NAND CH0 temp`, the camera dies) and
a die-temperature PID (`DieTempHS`, target 90); its battery sensor `TG0B-IOPMPowerSource` reads an `IOPMPowerSource`'s
`Temperature` (ours publishes it, section 7c). None of the SMC and PMU sensors exist here, so it reports nominal. The
pressure level iOS's frameworks read is the notify state `com.apple.system.thermalpressurelevel` (0, 10, 20, 30, 40,
50: `OSThermalNotification.h`); `oneios-thermal` sets it from the host's level. Not proven in a guest.

### Measured (thermalctl watch, every 10 s; the phone on USB, so "battery mA" is the net current, not the draw)

Bringup's sessions of 2026-11-12, read only from outside (runtime 0.1.7-dev without the thermal bridge; kernel.kc
9476a867):

| | One UI, screen on, between sessions | session 3, boot to lock screen (08:43-08:48) | session 4, lock screen after boot (08:52-08:56) |
|---|---|---|---|
| CPU zones (hottest) | 33-46 C | 55-82 C | 60-77 C (boot: 94.6 C) |
| GPU zones | 30-35 C | 46-56 C | 50-60 C |
| board (`sec-ap-thermistor`) | 29-35 C | 44-50 C | 48-55 C |
| case (`lrp`) | 29-33 C | 37-39 C | 40.7-43.2 C, still rising at 4 min |
| battery | 26-30 C | 33 C | 36-37 C |
| GPU clock | 231 MHz | 231-1000 MHz (1000 most of the time) | 231-1000 MHz |
| CPU in use (800 = all cores) | 30-240 | 360-530 | 300-500 |
| xnuhost / the whole session | - | 235-410 / 300-480 | 240-420 / 300-500 |

### The sustained burn and the threshold ride (2026-12-03, out/session-logs/2026-12-02*-s24u-batch*, 2026-12-03*, the owner's phone, runtime 0.1.57)

Six saved sessions read with `oneios-tool log thermal LOG` (the report of 2026-12-03, one command from a saved log;
the same numbers by hand are in it). Ordinary app use (Safari, the camera, widgets, Mail — not a stress test):

- The host sits at **~700-745 % of 800 CPU, sys ~340 %** for tens of minutes; xnuhost itself ~290-390 %.
- The SoC junctions (the hottest of the `cpu-*` zones) plateau at **94-96 C** the whole time, while the kernel's own
  first passive trip is at 108 C on this phone: the silicon is below its throttle, and the bridge's default SoC rule
  (HEAVY from 95 C, `ONEIOS_THERMAL_SOC_TRIPS` unset on the S24 Ultra — the SM8750 phones have it from their table
  rows) tells iOS HEAVY almost whenever a heavy app is open: 50 `heavy (was nominal` events across those logs. iOS
  then spends less on its own scheduler for as long, work stretches, and the total energy of the same work grows.
- The case (`lrp`) climbs steadily 37 -> 50 C and then rides the SLEEPING edge: **15 `sleeping (was trapping` and
  12 `trapping (was sleeping` events**, periods of 60-90 s, each one a cap toggle (`thermal_step`, every vCPU
  re-placed) — the flapping `dwell_cap` (`thermal-cap-dwell-ms`, opt-in) exists for.
- The two biggest guest-side residencies: `backboardd` at **~90 % of one vCPU on average over 901 `oneios-cpu`
  windows** and `cameracaptured` at 68 % over 205 (the camera agent's side); `kernel_task` spikes to 307-794 % are
  bounded. Spawn storms pay the hosted slow path per fault (`oneios-top: ... vm_fault 17139 (1052033 us)` in one 10 s
  window): the memory/mmap agents' side.
- Swap: with the RAM locked, swap stays at a trickle (mostly < 300 KiB/s in, one 6.4 MB/s burst), versus the 2.4 MB/s
  of the 2026-11-14 sessions that made the first thermal fix.

**Candidate policy changes, each opt-in until a phone A/B (no S24 Ultra default flips unbooted, CLAUDE.md):**

| Switch | Sets | The A/B measures (`oneios-tool log thermal`) |
|---|---|---|
| `ONEIOS_THERMAL_SOC_TRIPS=1` (+ `ONEIOS_THERMAL_SOC_SAMPLES=2..3`) | the SoC rule raised to the kernel's own trips (HEAVY at first-passive+10 C = 118 C here) | `heavy` windows shrink toward real throttle; level changes per session fewer; case slope under the same workload |
| `thermal-cap-dwell-ms=120000..180000` | the host step rides out the case's 47-50 C hysteresis band | `bounce:` count to 0-1, cap step toggles (table `host cap steps`) roughly by the dwell factor; case max and `heavy` span watched for regressions |

A default flip for the S24 Ultra's table row (`host_device.rs`) or a change of the default dwell happens only after
such an A/B records better-or-equal `thermal:` lines (level/case/steadiness) at equal `oneios-cpu` throughput.

**Fixed 2026-12-06 (`thermal-cap-uclamp-max` vCPU `EINVAL` in S24 Ultra boot11):** in `out/boot11-xnuhost.log`
(`thermal-cap-uclamp-max=448`), entering `step 2 (sleeping)` at `case 50.2 C` logged `uclamp.max 448 on 1 vCPU threads`
(while lifting back to `1024` succeeded on `8 vCPU threads`): `thermal_step` (`runtime/xnuhost/src/session/bridges.rs`)
passed `SCHED_FLAG_UTIL_CLAMP_MAX` alone without `SCHED_FLAG_UTIL_CLAMP_MIN`, which Linux `sched_setattr(2)` rejects
with `EINVAL` whenever a thread's current `uclamp.min` exceeds the new `uclamp.max`. As a result, 7 of 8 vCPU threads
remained uncapped (`policy2` 97% -> 82% at 3.15 GHz, `policy7` 80% -> 59% at 3.40 GHz during `sleeping`). `thermal_step`
now lowers `uclamp.min` and `uclamp.max` atomically (`UTIL_CLAMP_MIN | UTIL_CLAMP_MAX`, rounded down to a 64-unit
bucket <= `hi`), clamps `v.own_uclamp`, `v.ui_clamp` (`cpu-ui-hold-ms`), `cpufreq_apply`, `vcpu_uclamp`, and
late-starting vCPU threads in `place(0, vcpu)` to `THERMAL_UCLAMP_MAX`, and logs `(of N)` if any active vCPU fails.
Host-tested (`cargo test -p xnuhost --lib session::bridges::tests::thermal_ceiling_uclamp_helpers`); awaiting boot12
verification (`uclamp.max 448 on 8 vCPU threads`).

Where a still lock screen's CPU goes (`thermalctl top`, session 4, 10 s after the first frame): xnuhost 281%, all of it
the eight vCPU threads (`xnu-cpu0` 55% ... `xnu-cpu7` 6%), the iOS processes 80% (two at 26% and 23%). The vCPU
threads run the guest kernel, so the kernel, not iOS's user space, keeps the phone hot. Session 3's stop line: cpu2
emulated 104 million trapped instructions in 400 s (260,000 a second; cpu3 62 M, cpu4 37 M, the E vCPUs about 1 M),
each a signal round trip on its thread.

**The cause, found in a session of mine (09:19, runtime 0.1.7-thermal, kernel.kc 9476a867):** xnuhost's new count
(SIGQUIT, `emulated: insn ...`) had `0xd5087e42` (`dc cisw, x2`, clean and invalidate by set/way) 115 million times in
about 3 minutes, with CLIDR, CSSELR and CCSIDR accesses 112,280 times each. That is XNU's `cpu_idle` ->
`platform_cache_idle_enter()` -> `FlushPoU_Dcache` (`osfmk/arm/caches.c`, `osfmk/arm64/caches_asm.s`
`DCACHE_SET_WAY`: this board is not `APPLE_ARM64_ARCH_FAMILY`): a set/way flush of L1 at every idle entry, 1024 trapped
`dc` each (256 sets x 4 ways of the geometry xnuhost's CCSIDR gives), about 600 idle entries a second. On a host process
the flush does nothing. xnuhost now ends that loop after its first trap (`setway-skip`, on by default: the operand
becomes the level's last set and way; `docs/booter.md` 2.5). The fix in the kernel (`platform_cache_idle_enter` empty
under `XNU_HOSTED`) is asked of hosted-xnu on the board; it was not built because Mac-built `kernel.kc`s panic on the
phone today.

My two sessions, one after the other, lock screen untouched, the same kernel and runtime; B with `setway-skip=1` in the
image's `xnuhost.conf` (logs in `out/phone-baseline/2026-11-12/thermal/`):

| Lock screen, after the first frame | One UI, screen off (09:13-09:18) | A: one trap per line (09:22-09:24) | B: setway-skip (09:31-09:35) |
|---|---|---|---|
| CPU in use, the phone (800 = all cores) | 40 | 480 | 334 |
| xnuhost / the whole session | - | 334 / 409 | 197 / 264 |
| vCPU threads (`thermalctl top`, 30 s) | - | 310% (`xnu-cpu2` 62, `cpu3` 54, `cpu0` 54, `cpu1` 54, `cpu4` 40, `cpu5` 24, `cpu6` 14, `cpu7` 8) | 233% (`cpu0` 56, `cpu1` 56, `cpu2` 38, `cpu3` 32, `cpu4` 22, `cpu5` 14, `cpu6` 9, `cpu7` 5) |
| `dc cisw` traps per flush | - | 1024 | 1 (192,940 flushes in 4 min) |
| CPU zones (mean) | 38.3 C | 50.1 C | 44.4 C |
| GPU zones | 36.2 C | 42.6 C | 38.9 C |
| board thermistor | 35.5 C | 40.5 C | 37.8 C |
| case (`lrp`) | 34.3 C (cooling from bringup's session) | 35.3 C | 34.4 C |
| GPU clock (mean of samples) | 231 MHz | 441 MHz | 417 MHz |
| battery current | about 0 mA: on USB and full, so not the phone's draw | same | same |

The sessions were 5 and 7 minutes (the coordinator's rule: short sessions, each ended with `return.request`), so the
case had not reached its level: compare the CPU lines, not the case. Not measured: 15 minutes, a scroll or animation
load (nothing can touch the panel from the Mac), the drain off USB.

What is left in B: the E vCPUs (`cpu0`, `cpu1`, 56% each) run most of iOS's system calls (1.5 million task traps each
in session 3 against 0.3 million on a P vCPU); interrupts are about 2,900 a second (`ICC_IAR1_EL1` 688,826 in 4 min);
each idle entry still traps 6 times (CLIDR twice, CSSELR, CCSIDR twice, the one `dc`). The kernel fix removes those too.

### One UI's limits stay in a session

One UI (Samsung's SSRM in system_server, and the HALs it drives) caps the clocks when the phone is warm: at 09:18
`policy0..7/scaling_max_freq` read 1689600, 2035200, 2035200, 2035200 kHz (the hardware's 2265600, 3148800, 2956800,
3398400) and `/sys/kernel/gpu/gpu_max_clock` 500 MHz (owner `system`, written at 08:58, after a return). KGSL shows that
cap as `thermal_pwrlevel` 9 (`max_gpuclk` 500000000; its devfreq and `gpu` cooling devices were at state 0, so the
kernel's thermal zones did not set it). The switch stops system_server, so whatever cap One UI last set stays for the
whole session (sessions A and B ran with these; bringup's sessions 3 and 4, after a cool One UI, had 3340800 and 1000
MHz). A session that starts after a warm One UI is slowed for its whole length, and one that starts cool has no case
policy but ours. **The OneOS fork now saves and lifts them** (branch `oneios`, `oneios_switch.sh` `clocks_save` /
`clocks_tops`, `oneios_return.sh`; the fork's `docs/oneios.md`, "Session flow"): at the baseline it saves Samsung's
`/sys/devices/system/cpu/cpufreq_limit/cpufreq_max_limit` and `cpufreq_min_limit`, `scaling_min_freq` and `scaling_max_freq` of each policy, `/sys/kernel/gpu/gpu_max_clock` and KGSL's `max_gpuclk`
(`control/base/clocks`); once system_server is gone it writes the hardware's range (`cpuinfo_min_freq`,
`cpuinfo_max_freq`, the top of the GPU tables) and logs each node `old -> new` in `switch.log`; the return writes One
UI's values back before Gate A and zygote, on every way back but the reboot (a SIGKILL of xnuhost does not skip the
return), and logs them in `return.log`. The kernel's thermal zones, trips and cooling devices and `/sys/power` are not
written: the kernel's junction trips, LMh and xnuhost's thermal step are the session's caps. In the opt-in Android takeover
(`session-mode=takeover`, [oneos/interface.md](../oneos/interface.md) 4a) the fork adds one of its own: its CPU cap lowers
each policy's `scaling_max_freq` from the case at 46 C (80 %, 60 % at 48 C; a return at 50 C), and the same return
puts One UI's values back. Tested against a fake
sysfs (`OneiosScriptTest`). The first phone run (prelink's session of 10:28) lifted the GPU (`gpu_max_clock` 500 -> 1000,
`thermal_pwrlevel` 0) but not the CPUs: `scaling_max_freq` still read 1689600/2035200 after the write. The holder is
Samsung's `cpufreq_limit` driver (`drivers/cpufreq/cpufreq_limit.c` of the SM8650 kernel, read at 809f7ed): SSRM writes
one value to `cpufreq_max_limit` and the driver keeps a freq QoS max request per cluster of its own, which a write of
`scaling_max_freq` cannot lift; `-1` releases it. All cooling devices were at 0, `msm_performance` `cpu_max_freq`
unlimited and WALT's `sched_fmax_cap` only on cluster 0 (1804800). The fork now releases `cpufreq_limit` first and puts
it back last (fork 2nd commit; tested against a fake sysfs, not yet on the phone). In takeover sessions,
`oneios_switch.sh --cpu-cap` also releases a positive `cpufreq_max_limit` latch back to `-1` at level 0 when the
session baseline target is `-1` and no thermal cap or battery safeguard is active (for example when Samsung HYPER-HAL
latches `cpufreq_max_limit` after camera open; issue #444, host-tested in `runtime/scripts/test-cpu-cap.sh`). The
55 C battery safeguard and active thermal caps remain untouched. xnuhost itself writes none of them.

The return no longer writes every saved value back. `scaling_max_freq` and `scaling_min_freq` read the effective limits,
so a switch from a throttled or boosted One UI saved a passing value and the return made it One UI's limit until a
reboot (SM-S918B, One UI 9, 2026-12-29: `policy0/3/7/scaling_max_freq` back at 1555200/1286400/1593600 of
2016000/2803200/3360000, and the floors at the same values). The return now releases the floors
(`cpuinfo_min_freq`, `cpufreq_min_limit` -1) on every phone. With `clocks-top=hardware` it also releases the
ceilings (`cpuinfo_max_freq`, `cpufreq_max_limit` -1, the top of the GPU tables; marker
`control/base/clocks-release`), and One UI's own services limit again from there. `clocks-top=oneui` keeps One UI's saved
ceilings. Host-tested in `runtime/scripts/test-cpu-cap.sh`. Run on the SM-S918B:
boosted floors were released and the limits moved again; a throttled ceiling is not yet proven on a phone.

### Missing, unknown

- Run on the phone: the thermal bridge in xnuhost (`thermal: on: 29 zones; case 32.7 C (lrp), SoC 48.1 C (cpu-1-2-0),
  battery 30.8 C; nominal`); the level stayed nominal (case below 39 C), so no step was taken. Not run: the step, the
  driver (it needs a new `kernel.kc`), the helper (the helpers are in no image yet: `docs/userland.md` 7).
- [U] Whether the "heavy" and "critical" levels change what iOS does (frame rate, the cool-down screen).
- [U] The case thresholds are a guess on Samsung's scale, not Samsung's policy.
- The GPU: drm2kgsl's burst rule (`docs/gpu.md` 2.2) and its constraint are the gpu agent's; at heavy pressure they
  could stop constraining (a note on the board). The KGSL constraint stays under the thermal devfreq limit [inference].

## OLED lock fades and Always On Display

On the SM-S928B (staged image 24B156, runtime 0.1.110), the power key went down at
90189.850, a linear level of 232 was logged at 90190.891 and the AOD
request followed at 90193.028. The 1 Hz request stayed active until
90241.377. The log records neither the last small brightness steps nor
the light emitted by the panel.

In a host replay on the S24 Ultra's 1–12750 range, a fade reaching the
floor immediately before AOD kept the panel at 1. The bridge now restores
the last lit target under the existing AOD limit. With the standard
4096 slider cap a bright target becomes 51. A subsequent linear 232 maps
to 46 and stays there through a late zero. A linear 1 also rounds to the
off step and is ignored during AOD. True Off still sets 1. The same
test covers the S23 Ultra 1–612 range, a stricter output cap, wake and
One UI restoration. The [brightness bridge](../runtime/bridges/brightness/README.md)
uses the existing OLED detection and overrides.

A host regression with an unlisted UTF-8 model reproduced a panic before
the bridge could inspect the panel. The model check now skips partial
characters and the test reaches the LTPO `vrr_lfd` marker. This covers
detection only. No new panel was tested on a phone.

The fake `SAMSUNG_PLS_LCD_1080P` panel also reproduced a false OLED
match. `AMS` inside the vendor name no longer counts as a panel code.
The host test verifies that the LCD powers off, ignores late AOD levels
and restores its brightness on wake. `Samsung_AMS643YE01` still matches.

The same host replay on a 1–127 Treble backlight found that the default
squared dim ceiling itself rounded to 1. On such short OLED ranges the
default uses the first distinct step when it is at most 1% of the range.
The 1–127 test now dims to 2, honors a temporary cap of 0 and restores
the original level on wake. Configured dim ceilings still take precedence.
This is a simulated range, not a measurement of phone luminance.

With `ONEIOS_AOD=0` or an LCD, the host declines AOD. A host replay
found that a late linear 232 request then replaced the wake brightness
of 25500 with 91. The bridge now ignores these clock updates while
AOD is blocked, keeps the panel at its floor and restores the saved
brightness on wake. This does not change ordinary Off requests.

The [iKernel framebuffer](native-runtime.md#always-on-display-on-existing-v54-and-v68-registries)
keeps the last surface during a lock while AOD is armed and accepts new clock
frames. Guest VSync drops to 1 Hz, clock updates skip interactive Android
performance hints and [unused motion streams pause](hardware-input.md#native-motion-during-always-on-display).
The host leaves the panel driver's own LTPO policy intact.

Host-tested only, not booted. On a phone, check a readable clock past the
lock fade and through the next minute, then tap and use the power key to
wake. With AOD disabled in Settings, check that locking blanks the panel.
Physical refresh and luminance require a device measurement.

### S24 Ultra panel policy, Boot 35

On 2026-12-14 the SM-S928B requested dimmed AOD at 319946.659 and woke at
319985.657. The SDE one-second samples showed zero new frames while locked,
119.8 FPS after wake and zero again during the second lock. The GPU log
recorded one present in 48.03 seconds at 320184.455. All three snapshots
showed `vrr=120 1`, `alpm=0` and normal LFD limits of 1–120 Hz. **Physical
1 Hz remains unverified.**

The loaded Samsung `msm_drm.ko` matched the local firmware module by GNU
build ID `cb7b050b2ffb62f3adbe083ca58312ef9f0fab44`. Its `vrr_show` reports
the configured mode. `vrr_lfd_show` calls `ss_get_lfd_div` to calculate limits
for normal, LPM and HMD separately. The full client dump showed an empty
`disp` block and `aod` requesting `scalability=6` in normal scope. There was
no display-client cap to clear. The store parses `min=` and `max=` and has
no parser for the legacy divider keys. The runtime leaves this interface and ALPM
alone. `te_check` samples a GPIO and exposes no panel data-refresh counter.

For physical confirmation, use a documented panel counter that counts pixel
data refreshes during self-refresh, or a calibrated external measurement.
For an optical test, record a static lit patch with a fast photodiode and
oscilloscope across active display, settled AOD and wake. First validate a
refresh-specific signal against known rates on the same panel, separating
it from PWM and skip-frame emission. Require repeated approximately one-second
intervals during a stretch with no host presents. If the signal cannot
distinguish refresh from emission, the result is inconclusive. See the
[LTPO refresh and skip-frame measurements](https://www.nature.com/articles/s41598-025-96847-1).

Boot 35 delivered the same AOD transition through IDPW and `brightness.sock`
at 319946.659 and in reverse order at 320031.441. The bridge now wakes its
worker once per AOD entry and compares linear brightness and the squared
slider cap in panel units on wake. Repeated On requests still wake touch.
Host tests passed for 66 display, 17 bridge and four native brightness cases.
These changes were not booted on the phone. On the next runtime boot, check
for one `brightness: iOS's display aod` per lock, a 120 Hz request on wake,
restored brightness and touch, and unchanged Samsung client requests.

### S24 Ultra native takeover, Boot 38

On 24B156 the modem stayed up for over 30 minutes with a single private NAS
startup, one guest open per QMUX channel and no platform resets before return.
Twelve reset requests followed the bridge's shutdown. The last
sampled guest channel 4 counters were 1,024 received and 568 transmitted.
Neither phone slot had active service before takeover. See [cellular](cellular.md)
for why this does not prove registration or profile provisioning.

The Android camera HAL enumerated five roles. Only front mode 7 was requested.
The [rear-group fix](port-handoff/boot38-camera.md) needs a new provider and
V54 profile. For [AirPlay](airdrop.md), both wildcard mDNS sockets were bound,
neither multicast group was joined and the local guest DNS-SD requests timed
out. Recheck group membership and the daemon's response independently with
[the guest browser](port-handoff/airplay-browse.md). The [hosted AirPlay history](port-handoff/airplay-main.md)
lists the matching VMM settings and the distinct paths for discovery and playback.

### Native gesture timing

On the S24 Ultra, `phone ikernel transitions` uses the sec_touchscreen
0..4095 axes and slot-zero tracking IDs 31000 through 31063. The touch
bridge logs the monotonic down timestamp and index when the panel link
accepts the report. Thermal samples reuse the existing sensor pass.
See [the benchmark commands](building.md) and [thermal bridge](../runtime/bridges/thermal/README.md).

### Galaxy Z Fold5 (SM-F946B) issue #444 fixes (host-tested, not phone-booted)

Six defects reported from Galaxy Z Fold5 (`SM-F946B`, `q5q`, SM8550, iKernel 24B156, tracker Report #48) were traced
in the session logs and fixed with host unit tests:

1. **Camera and flashlight (`runtime/bridges/camera/`, `runtime/xnuhost/src/ikernel_host/camera_link.rs`):** added a
   pure-Rust `/dev/hwbinder` stand-in for `android.frameworks.sensorservice@1.0::ISensorManager/default`
   (`backend_hal/hidl_sensor.rs`, skipped when a live One UI service responds to `IBase::ping`), added liveness checks
   before reusing AIDL stand-ins or `ICameraProvider` proxies, added single-retry reconnect on `STATUS_DEAD_OBJECT`
   (`-32`) in list/open/torch, cleared stale `torch_device_id` on `-32` so torch OFF after sysfs fallback does not fail
   with `EIO`, preferred writable `/sys/class/camera/flash/rear_flash` in `set_sysfs_torch_at` when present, and
   serialized `SharedCamera::recycle` against `SharedCamera::acquire`.
2. **Microphone FIFO deletion race (`runtime/xnuhost/src/ikernel_host/bridge.rs`, `mic_link.rs`):** removed the
   duplicate `MicLink::start()` call in `Bridge::start_devices()` and guarded `MicLink::stop()` so an already-stopped
   instance never unlinks a replacement's FIFOs.
3. **Bluetooth AirPods pairing crash (`runtime/ikernel/src/skywalk_nexus.rs`, `bt.rs`, `bsd.rs`, `darwin.rs`):**
   implemented Skywalk nexus controller syscalls 503..509 (`__nexus_open`..`__nexus_set_opt`) and `NEXUS_TYPE_USER_PIPE`
   channels so `bluetoothd`'s `_os_nexus_controller_alloc_provider_instance` no longer faults on a null controller.
4. **Night Shift and True Tone on Qualcomm SDE (`runtime/xnuhost/src/display/kms/ctm.rs`, `display.rs`):** added
   Qualcomm SDE DSPP PCC fallback (`SDE_DSPP_PCC_V5`, `SDE_DSPP_PCC_V4`, `SDE_DSPP_PCC_V3`, `struct drm_msm_pcc` S3.15)
   after upstream DRM `CTM`, with the same synchronous reset (`blob_id = 0`) on `display::close()` before `DROP_MASTER`.
5. **Animation backlog ramp and `cpufreq_max_limit` latch (`runtime/xnuhost/src/ikernel_host/run.rs`, `options.rs`,
   `runtime/scripts/oneios_switch.sh`):** enabled `ikernel-swap-pacing=1` for all staged GPU devices (keeping S24 Ultra
   behavior and `ikernel-swap-pacing=0` rollback intact), and released drifted positive `cpufreq_max_limit` back to `-1`
   in `--cpu-cap` at level 0 when no thermal cap or 55 C battery safeguard is active.
6. **Device profile visibility (`runtime/bridges/hw/host_device.rs`, `tools/oneios-tool/crates/oneios-phone/src/host.rs`,
   `devices.json`, `app/` `Oneios.kt`):** populated `socs` and `platforms` for Fold5, Fold6, Fold7, Flip5, Flip7, S23+,
   and S23 Ultra (preserving bare SoC fallback precedence) and added the corresponding profile IDs to
   `OneiosSystem.PROFILE_IDS`.

**Phone proof lines for the next Fold5 boot (not yet booted):**
- Camera/torch: `hidl sensor: registered ... ISensorManager/default`, no persistent `binder status -32` or `errno 5` on
  torch OFF, and working front/rear preview plus flashlight before and after camera open.
- Microphone: single `ikernel: mic: on:` line with no immediate `ikernel: mic: stopped`, and no `audiomxd: pcm REFUSED`.
- Bluetooth: `bluetoothd` stays alive without crashing at `_os_nexus_controller_alloc_provider_instance` when pairing.
- Display: `KMS CRTC 181: using SDE_DSPP_PCC_V4` (or `V5`/`V3`) instead of `has no CTM property`, and clean identity
  reset on return to One UI.
- Performance: `SwapBegin` reports non-zero `paced` counts without monotonic 20..380 ms frame ramps, and
  `cpufreq_max_limit` returns to `-1` after camera open while cool.
- App: Galaxy Z Fold5 (`SM-F946B`, `q5q`, `SM8550`) matches `galaxy-fold5` and shows the iOS page in OneOS.
