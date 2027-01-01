# Vibration, haptics and button feedback

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Trace a missing effect from the guest request through the actuator or bridge to the Android vibrator. Compare the route used by the affected app with the route used by the test. Keyboard feedback and a direct vibration test exercise different paths.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 5. Vibration and haptics

### The phone [F]

- Actuator: an LRA on a **Cirrus CS40L26A**, I2C address 0x40 (`cirrus,cs40l26a`, `e3q_eur_openx_w00_r09.dts` line
  11453; `samsung,f0-tracking`, dynamic boost control on). Modules `input_cs40l26_i2c`, `snd_soc_cs40l26`, `cl_dsp`.
- Exposed by Samsung's wrapper `sec_vib_inputff` (line 682; `CONFIG_SEC_VIBRATOR_INPUTFF=m`, `CONFIG_INPUT_CS40L26_I2C=m`
  in `arch/arm64/configs/oem/e3q_defconfig`) as an **evdev force-feedback device**: `/dev/input/event8`, name
  `sec_vibrator_inputff`, EV_FF bitmap `124020000`: `FF_PERIODIC`, `FF_SINE`, `FF_CUSTOM`, `FF_GAIN`; **no
  `FF_RUMBLE`** [F, owner's phone as root].
- Driver source: `drivers/vibrator/cs/cs40l26/cs40l26.c` and `drivers/vibrator/common/inputff/` in
  [samsung-sm8650/android_kernel_samsung_sm8650@809f7ed](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650/blob/809f7edaad95be2f60ce09f577fe5104d8940214/drivers/vibrator/cs/cs40l26/cs40l26.c):
  - `FF_PERIODIC` only (`cs40l26_upload_effect`); `FF_SINE` programs the chip's buzz generator
    (`cs40l26_sine_upload`, line 3234): period clamped to 4..10 ms (100..250 Hz), magnitude 0..255, length in ms;
  - `FF_CUSTOM` with two values `[bank, index]` plays a stored waveform (bank 0 RAM, 1 ROM, 3 buzz), with more
    values a composite or PWLE waveform uploaded to the chip (`cs40l26_custom_upload`, line 3335);
  - `FF_GAIN`: Samsung's scale 0..10000 (`gain / 100` = percent, `cs40l26_set_gain`, line 2569).
- The AIDL vibrator HAL (`android.hardware.vibrator-service.samsung`) and IVibratorManager run and hold `event8`
  open; a second open is allowed, and an effect belongs to the file that uploaded it.
- Also present and not used: `qcom,hv-haptics` and `qcom,pm8550b-swr-haptics` nodes (PMIC haptics, Qualcomm's
  reference design), `leds_qpnp_vibrator_ldo`.

### iOS side (`drivers/haptics`, port of iOSPlus10 `patches/laurel/xnu/2700-laurel-pmi632-haptics.patch`)

- `OneiOSVibrator.cpp` (LaurelVibrator as is): the IOService named `vibrator` that FigVibrator's legacy path finds
  (`IOServiceNameMatching("vibrator")`, `IORegistryEntrySetCFProperties`): start
  `{hertz_millisecs = ({intensity = 16.16 fixed}, on_ms, false, off_ms, ...), repeat}`, stop = a CFNumber 0. The
  step timer, the repeat cap (a loop without a new request ends after 60 s: iOS loops a pattern without
  TotalDuration for 31 days and relies on its client's stop), the key stop, the one log line per request shape are
  kept. Changed: the `intensity` of a step is kept (0..1000) and sent to the host (the Mi A3's ERM was on/off);
  the service is made by `oneios_vibrator_start()` instead of a KernelConfigTables entry, so no kernel patch.
- `oneios_haptic.c` (laurel_haptic.c): `/dev/oneios-haptic` and `/dev/redwood-haptic` (the node ios-topaz's
  RedwoodAudio HAL plug-in opens for its "Actuator" output): S16LE mono 48 kHz. Kept: 2 ms blocks, a peak above
  256/32768 is "on", the closed-loop rule (publish `IODeviceTree:/product/haptics {closed-loop 1}` only when the root
  has an Actuator plug-in and VirtualAudio.plugin: with closed-loop on and no Actuator device iOS plays no vibration
  at all), the node made before the audio server can ask for it. Replaced: the SPMI lane, the LDO and the motor
  thread (overdrive, minimum on-time, duty limit, watchdog). Those protected an ERM on a bare LDO; here the chip's
  DSP brakes and protects the LRA. New: each write's loud span is sent with its peak as the intensity and its
  zero-crossing rate as the frequency.
- Messages: `OB_HAPTIC_VIB {on_ms, intensity 0..1000, frequency_hz}`, `OB_HAPTIC_STOP`,
  `OB_HAPTIC_IMPACT {kind 1..3}` (an explicit one-shot, never a short VIB segment; only when the host
  advertised `OB_FEAT_HAPTIC_IMPACT` in a length-extended v1 `OB_CTL_HELLO`, else the guest sends none and an
  old host's 8-byte hello reads as features=0).

### UI haptics: the Actuator audio device (media, 2026-11-12; built, not run on the phone)

Why taps did nothing [F, iOS's log of the 14:12 session]: `ONEIOS HAPTIC UI: off: no Actuator HAL plug-in in the
root`, so no closed-loop node; UIKit then says `_UIKBFeedbackGenerator: ... Haptics: unsupported ... Mode: audio
only`, `_UIFeedbackSystemSoundEngine` plays the feedback as a system sound, and backboardd says `Device doesn't support
Haptic Music`. Only FigVibrator's legacy `vibrator` path ran (`ONEIOS VIBRATOR: request kind 1 from audiomxd`).

How iOS 27 plays a tap [F 24A446 unless marked]: VirtualAudio.plugin (`/Library/Audio/Plug-Ins/HAL/VirtualAudio.plugin`
on the OS volume, not in the shared cache) has `Device_Actuator_Aspen.cpp`, `VirtualAudioDevice_Actuator`,
`VAD_Actuator`, `ActuatorIV`, `Creating Actuator Port`, `Could not find actuator port after 8 seconds`; its routing
already looks for the actuator's settings (`Cannot find strips file oneios,xnuhost/VAD/d42_actuator_general` in every
session). [V iOS 16, iOSPlus10 docs/haptics-plan.md 8.1; I for iOS 27] the physical device with UID **"Actuator"**
becomes that VAD; UIKit's level 2 (taps, keyboard) and Core Haptics need MobileGestalt's closed-loop answer, which is
`IODeviceTree:/product/haptics closed-loop`. The V54 device tree has `/product/haptics {closed-loop 1,
supports-3rd-party-haptics 1, power-control-features 2, controller-coeff-cal "syscfg/CLCL"}`; the loader does not
copy it (`/product`'s children are not copied). The kernel drops MobileGestalt's cache at each boot
(`gestalt-cache-drop`), so a node published before the first answer is what it reads.

What is built:
- **The device**: the audio archive (`oneios-tool kernel gen audio`) stages a third
  IOAudio2Device into `DroidVMAudio.cpp`: UID `Actuator`, one output stream, mono S16 at 48 kHz
  (`oneios-actuator-channels=2` for stereo), the speaker's engine (240-frame periods on the guest's clock), output
  latency one period (not the speaker's 6480 frames: the haptic synth keeps haptics in step with a device's
  latency). Each period goes to `oneios_haptic_actuator_play()`, not to virtio-snd. Published only when
  `drivers/haptics` has the host's actuator and UI haptics are on; `oneios-actuator=0` leaves it out.
- **The requests** (`drivers/haptics/oneios_actuator.h`, host-tested by `drivers/haptics/test_actuator.c`, 19 checks):
  a period is loud above 256 of 32768; the first loud period asks 20 ms (a tap), the run renews when less than 12 ms
  is left (50 ms segments after 20 ms) or the level moves by more than 100 of 1000; a run of 30 ms or more is stopped
  after 10 ms of silence, a tap runs out. Intensity = the period's peak; frequency = the run's zero crossings with
  hysteresis, after 10 ms. A tap is one request; a long vibration about 20 a second (each is an effect upload on
  the CS40L26's I2C).
- **Native impacts** (off by default, both sides opt in): with the guest boot argument `oneios_native_impacts=1`
  and the host started with `ONEIOS_HAPTIC_NATIVE_IMPACTS=1` on a HAL whose `getSupportedEffects` advertises
  TICK, CLICK and HEAVY_CLICK, a short isolated run (under 30 ms, confirmed by 10 ms of silence) becomes one
  `OB_HAPTIC_IMPACT` instead of 20 ms motor starts; the intensity maps to LIGHT (<=250), MEDIUM (<=800), HEAVY.
  The host plays the matching `IVibrator.perform()` preset through the same serialized worker; a later STOP never
  cancels an already-finished preset (its HAL-reported duration bounds `off()`), so One UI's own vibration is not
  interrupted. Longer runs keep VIB/STOP semantics, malformed or unsupported impacts are dropped, never mapped to
  VIB. Host-tested (`test_bridges` native-impacts case, `test_hal_binder` preset case); not run on the phone.
  **The session's switch** (2026-11-21, from the S26 Ultra fork's bec7efe, adapted): the OneOS fork starts xnuhost
  with no environment, so the two halves are one xnuhost setting, `haptics-native-impacts=1` in the image set's
  `xnuhost.conf` (or `--set`; [booter.md](booter.md) section 1): it tells the bridge to ask for the presets
  (`haptics::set_native_impacts`, no `setenv`) and appends `oneios_native_impacts=1` to the boot arguments,
  keeping them whole. xnuhost refuses it (exit 2) unless `hw-backend-haptics=treble`, `hw-backend-fallback=0`,
  `haptics=auto` and the bridges are on, and when the boot arguments already say `oneios_native_impacts=` with
  another value; `=0` turns it off whatever the environment says. Unset (the default on every phone), the
  environment decides as before. Host-tested (`test_xnuhost` config cases, `test_bridges` override case).
  On the phone, beside One UI: `ONEIOS_HAPTIC_NATIVE_IMPACTS=1 ONEIOS_HW_BACKEND_HAPTICS=treble ONEIOS_HW_FALLBACK=0
  bridgectl haptic-native-inspect` checks the same preset preflight without playing anything (runtime/bridges
  README, "On the phone"). On the S26 Ultra, the default AIDL path delivers haptics through the Treble vibrator
  HAL; native-impact presets are opt-in through `oneios_native_impacts=1` (`docs/s26.md`).
- **Intensity floor** (off by default, 2026-11-29, from YumikoHayamato/OneiOS 6b1b1976, haptics floor only):
  `ONEIOS_HAPTIC_MIN_INTENSITY=N` (read once, clamped to 0..1000; unset, empty, not a number or 0 = off, every request
  played as before) makes the bridge drop a vibrate request weaker than N of 1000 in `Haptic::vib` before it is queued
  (counted in `vib`, never replaces a pending request, the worker is not woken; stops always pass). Lasting log lines:
  `haptics: requests weaker than N of 1000 are not played` once when set, and `haptics: K request(s) under the floor
  not played (the last: ...)` on each power of two of K. The fork used 150 against UIKit's selection ticks (about 12 %
  of full scale, lifted to the LRA's floor into clear 20 ms buzzes); the S24 Ultra default stays 0 (no unbooted
  default flip). The OneOS fork starts xnuhost with no environment, so for now it reaches a manual run (`bridgectl`,
  xnuhost started by hand); no `xnuhost.conf` key yet (out of this change's scope). Host-tested (`haptic.rs`
  `floor_tests`); not booted.
- **The closed-loop node**: `oneios_haptic.c` waits (5 s at most) for the audio archive's decision
  (`oneios_haptic_actuator_published`), then publishes `/product/haptics {closed-loop 1, supports-3rd-party-haptics 1}`
  when the device exists (the old rule, an Actuator HAL plug-in in the root, stays as the second way in). Not copied
  from the DT: `controller-coeff-cal` (a syscfg key the guest has not) and `power-control-features` (unknown use).
- With closed-loop on, FigVibrator also takes the unified engine [V iOS 16]: ringtones and alerts then play on the
  Actuator too, and the `vibrator` service gets no requests.

backboardd's `BKButtonHapticsController` and its "click states" [F, backboardd strings]: it configures the click
haptics of a button through the ButtonHaptics framework and the HID haptic interface (`BKSButtonHapticsDefinition
homeButtonDefinition`, `clickStatesPending`, `clickStatesConfigured`, `BKHIDHapticFeedbackInterface`), the path of a
haptic Home button or a touch-sensitive button, not of the Actuator audio device. The device above does not satisfy it;
on this identity (`home-button-type 2`, no haptic Home button) its pending state is harmless [I]. Corrected
2026-11-13 (fix-haptics, read in backboardd): not harmless for a caller of `playHapticForClickState:clickSpeed:`,
which then blocks until ButtonResolver is ready ("Haptics do nothing" below).

Next boot's log (kernel lines):
```
DroidVMAudio: published Speaker=1 Mic=1 Actuator=1 as IOAudio2Devices (UIDs Speaker, Mic, Actuator x1; ...)
ONEIOS HAPTIC: Actuator audio device published (UID "Actuator", mono 48 kHz S16)
ONEIOS HAPTIC UI: on: /product/haptics closed-loop = 1 (... -> VirtualAudioDevice_Actuator -> the Actuator IOAudio2Device -> the host's actuator)
ONEIOS HAPTIC: Actuator: I/O started by audiomxd (start 1)          (at the first haptic)
ONEIOS HAPTIC: play 1: 20 ms, intensity N of 1000, 0 Hz (resonance)   (each tap; the first 24 are logged)
ONEIOS HAPTIC: Actuator: I/O stopped: N periods, N loud, N requests to the motor so far
```
In iOS's log: no `Haptics: unsupported` from `_UIKBFeedbackGenerator`. If the device is published and no `I/O
started` line comes: VirtualAudio did not make the VAD (`Could not find actuator port`) or MobileGestalt still says
no. To go back: `oneios-actuator=0` (no device, no node: the `vibrator` path as before).

### The power key since the Actuator (15:35 boot; read in 24A446's shared cache on the Linux PC, mem, 2026-11-12)

In the 15:35 boot the side key's presses reached backboardd (34 HID events, 0 dropped) and no `request_power_change`
followed; the boots before the Actuator device locked and woke. What is read [V, `ipsw dyld disass`, SystemOS cryptex
`043-70037-715.dmg`]; what follows from it is marked [I]:

- iOS 27 resolves hardware button presses (single, double, long) in the private framework **ButtonResolver**
  (`BRButtonResolverController`, `+[BRInterface interfaces]`: a `BRInterfaceLegacy`, a `BRInterfaceKeyboard` and, when
  `+[BRInterfaceAOP interface]` gives one, a `BRInterfaceAOP`). The AOP interface is made when MobileGestalt's
  `JwLB44/jEB8aFDpXQ16Tuw` answers 1, or with `initWithFastHaptics:YES` when `MGIsDeviceOneOfType` matches a list of
  device types (0x2569b3e20-0x2569b3ee4; which models the list holds is not decoded). It talks to the always-on
  processor's button and haptics drivers (strings `AppleSPUButtonDriver`, `AppleSPUHapticsAudioDriver`,
  `IOServiceMatched`), loads the press haptics through Haptics.framework's `HAButtonHapticsLoader`, waits for
  `HAButtonHapticsLoaderServiceIsAvailableNotification` (`-[BRInterfaceAOP _receiveLoaderAvailableNotification:]`),
  and tells its users when it is ready (`scheduleReadyNotificationOnDispatchQueue:withBlock:`). This guest has none of
  the SPU services.
- libMobileGestalt reads `closed-loop` (the `/product/haptics` node that `drivers/haptics` publishes with the
  Actuator device).
- [I, not proven] With `closed-loop = 1` the haptics loader expects the SPU haptics path, which never appears, so the
  resolver's haptic interface is never ready and the presses it should resolve are dropped; before the node, the
  loader answered "no haptic" (`HasHaptic: NO`) and the presses went on. The media agent's earlier reading
  (`BKButtonHapticsController`'s click states, harmless with `home-button-type 2`) is about another class.

**The test (needs the phone):** boot with `oneios-actuator=0` (no Actuator device, so no `/product/haptics` node:
`drivers/haptics` never publishes closed-loop without the Actuator route) and press the side key once (lock) and
once more (wake). If it locks and wakes, the haptics node is the cause; then `oneios_haptic_ui=0` is the same with
the kernel's UI haptics off as well. Read in iOS's log (backboardd, the logarchive procedure of `docs/newtodo.md`):
ButtonResolver's lines `HasHaptic: ...`, `... get asset components: ... haptic: ... success: ...` and any
`HAButtonHapticsLoader` line, with and without the switch.

**Fix candidates, by what the test shows:** (1) the node off by default (`oneios_haptic_ui` default 0) until (2) is
done: UI haptics then go through the vibrator path again; (2) keep closed-loop and tell iOS the side buttons have
no haptics: an answer for ButtonResolver's haptics query that says "none" (a userland hook in backboardd, built with
the Metal plug-in as `BacklightMode.inc` is) so that the AOP interface is ready without the loader; which call to
answer is the first `HasHaptic` / loader line of the log above. Nothing of this is built yet.

### Haptics do nothing (23:45 boot; fix-haptics, 2026-11-13)

On the phone every layer said "on" (`haptics: on: /dev/input/event5`, `ONEIOS HAPTIC: on`, the Actuator device and
`/product/haptics closed-loop = 1` published) and no line showed a request reaching any of them: no `Actuator: I/O
started`, no `play N`, and the `vibrator` service got nothing (with closed-loop on it is not used). Spotlight's log
had `AVHapticClient ... Got error during transaction` (subsystem `com.apple.corehaptics`).

**What iOS 27 reads, in 24A446** [V: llvm-objdump and ipsw on the 24A446 binaries, `oneios-tool image apfs-copy` for
the OS volume's files; the MobileGestalt table read from `libMobileGestalt.dylib`'s `__AUTH_CONST`]:

- MobileGestalt's two haptics answers come from our node only: **`DeviceSupportsHaptics`** (`cBy4BcYs5YWtFHbBpt4C6A`)
  is "`IODeviceTree:/product` has a child `haptics`", **`DeviceSupportsClosedLoopHaptics`** (`gqDnklGQnpv5ilgh5uHckw`)
  is that node's `closed-loop`. `supports-3rd-party-haptics`, `power-control-features` (`HapticsPowerControlFeatures`)
  and `pre-warm-disabled` are other keys of the same node. Before the Actuator change both answers were NO; since
  the 15:35 boot both are YES.
- There is no `hapticsd` in 24A446: no launchd job names one. Core Haptics' client (`AVHapticClient`, CoreHaptics)
  talks to the Mach service `com.apple.audio.hapticd`, which **audiomxd** publishes (`com.apple.audiomxd.plist`);
  VirtualAudio.plugin runs in audiomxd too. So `--proc audiomxd` holds the haptic server, VirtualAudio and the
  Actuator VAD.
- `Got error during transaction: %@` is logged by ten `AVHapticClient` calls (`loadHapticEvent:reply:`,
  `prepareHapticSequence:error:`, `loadAndPrepareHapticSequenceFromVibePattern:reply:`,
  `loadAndPrepareHapticSequenceFromEvents:reply:`, `createCustomAudioEvent:...`, `copyCustomAudioEvent:...`,
  `referenceCustomAudioEvent:`, `releaseCustomAudioEvent:`, `setChannelEventBehavior:`, `setSequenceEventBehavior:`)
  with the method's name before it and the server's NSError after it: the whole line says which transaction and which
  error. [I] A server whose haptic engine has no actuator port answers every transaction with an error.
- VirtualAudio, at its plug-in's creation (`New_VirtualAudio_PlugIn`), asks `MGGetBoolAnswer("DeviceSupportsHaptics")`
  and then waits up to 8 s for the actuator port: `Beginning loop to wait for actuator port`, then `Found actuator
  port!` or `Could not find actuator port after 8 seconds of waiting`. The port is made by `Device_Actuator_Aspen`
  (`Creating Actuator Port`) for the physical device whose UID is `Actuator`; its settings come from
  `ActuatorSettingsFactory_Aspen` by product type (exceptions `Invalid Product Type`, `Invalid ActuatorDatabaseType in
  platform attributes`). Earlier sessions logged `Cannot find strips file oneios,xnuhost/VAD/d42_actuator_general`;
  the OS volume's `/System/Library/Audio/Tunings` has only `AID8022`, `Generic` and `IRs`, so [U] whether a missing
  strips file stops the VAD or only its DSP tuning.
- The V54 ADT's own Actuator is `arm-io/iop-audio-controller/audio-haptic` (`uid "Actuator"`, `model-name "leap"`,
  `identifier "chpa"`, `input-latency 8`, `output-latency 8`, `thermal-budget-range`, `peak-power-range`,
  functions `hpsc`/`pkpw`/`ther` on `arm-io/haptics-support-interface`), with `audio-hpdbg` ("Haptic Debug") and
  `audio-haptic-leap` (`AppleHapticsAudioInterface`). Our device publishes the UID and the stream; [U] whether
  `Device_Actuator_Aspen` reads any of the others (the CPMS lines `CPMS-Actuator: Get ThermalBudgetRange` suggest the
  thermal budget).

**Where it stops is not known yet: the 23:45 log has no line between the "on" lines and the motor.** So every layer
now counts (2026-11-13: host-tested; the hosted kernel built on the Linux PC (`HOSTED_OUT=fixhap`) and prelinked, audit 0 failures, `stubs-check` 666 good; no PC boot, not on the phone):

| Layer | Line | Says |
|---|---|---|
| Actuator's user clients (DroidVMAudio.cpp as staged) | `ONEIOS HAPTIC: Actuator: user client N opened by audiomxd`, `... asks for N channels at R Hz (the device: 1 at 48000 Hz: the same\|differs, refused ...)`, `... selector N refused`, `... maps memory type 0x...` (the first 24) | whether VirtualAudio opened the device at all, and whether it refused our format |
| The device's I/O | `ONEIOS HAPTIC: Actuator: I/O started by audiomxd (start N)` and `I/O stopped: ...` (as before) | whether a VAD ran I/O |
| The samples | `ONEIOS HAPTIC: counters: Actuator N opens (N closed, last by X), N selectors (N StartIO, N StopIO, N refused, N formats asked, last S), N maps; N periods (N ms), N with samples, N loud, peak P of 32768` and `ONEIOS HAPTIC: counters: N requests to the motor \| vibrator service N requests \| /dev/oneios-haptic N frames \| bridge N vib + N stop + N impacts sent, N failed, N with no host actuator` (two lines since 2026-11-29 so each stays under XNU's 255-byte console buffer; every 30 s while a figure moved; `oneios_haptic_report=0` leaves it out) | whether samples reached the ring (`with samples`), were loud enough (`loud`, above 256), became requests and went over the bridge |
| xnuhost's bridge | `haptics: effect N played on /dev/input/eventN: N ms, period N ms, level N (intensity N, N Hz asked)` (the first 8, then 16, 32, 64, ...), `haptics: counters: N requests from the guest (N vibrate, N stop; N replaced before they started), N effects played, N stopped, N failed on ...` (at 16, 32, ... and at the end), `haptics: 60 s: +N requests (+N vibrate, +N stop, +N impacts), +N played, +N failed` (xnuhost, every 60 s when they moved: docs/booter.md 2.9b) | whether the requests arrived and the force-feedback device took them |

**The power key (fault 2) and this fault** [V for what is read; I where marked]: backboardd's
`BKButtonHapticsController` is made in every boot, by backboardd's start-up step `ButtonHaptics` right after `HID
event processing`, independent of our node. Its init enters a dispatch group that only
`-[BRButtonResolverController scheduleReadyNotificationOnDispatchQueue:withBlock:]` leaves (log `_BRController ready:
device haptic asset slot count:%d`); with `home-button-type` 2 it queues `_configureAsyncWithBlock:`, whose block
waits on that group with no time limit on the serial queue `com.apple.backboardd.buttonHaptics`. Every later
`playHapticForClickState:clickSpeed:` goes through `_configureSyncWithBlock:` (`dispatch_sync` on that queue): until
ButtonResolver is ready, its caller blocks for good. Its caller is backboardd's MIG routine `_BKHIDXXPlayHaptic`
(clients with the entitlements `BKFastHapticPlayEntitlement` / `BKBackBoardClientEntitlement`). ButtonResolver
itself asks MobileGestalt only `HomeButtonType` (`JwLB44/jEB8aFDpXQ16Tuw`) and `MGIsDeviceOneOfType`; Haptics.framework's
`HAButtonHapticsLoader` waits for an IOKit service by property match (`IOServiceAddMatchingNotification`). **Neither
reads `/product/haptics`**, so the node does not change whether ButtonResolver gets ready. So the same missing piece
does not explain both by this reading: [I] what the node can change is who asks backboardd for a button haptic, or a
lock path that waits on audiomxd's haptic server (the transactions above). Not proven either way; the first test
decides:

- `oneios-actuator=0` (no Actuator device, so no `/product/haptics`: both MobileGestalt answers NO, as before 15:35).
  If the side key locks and wakes again, the node is the switch: then the `oneios-ubt=SpringBoard,backboardd` lines
  after a press name the wait (`_dispatch_sync_f_slow` under `playHapticForClickState:clickSpeed:` and
  `_BKHIDXXPlayHaptic` in backboardd; `dispatch_group_wait` in the `com.apple.backboardd.buttonHaptics` block; or a
  SpringBoard thread in an `AVHapticClient`/`AudioServicesPlaySystemSound` call). If it still does not lock, the node
  is not the cause of fault 2, and the haptics fault is a separate one.

### The power key: a stand-in for the button haptics service (fix-power-key, 2026-11-14; built, not on the phone)

The owner confirmed in the 9f6dc38 session that the power key neither sleeps nor wakes the display. The presses reach
iOS (`oneios-hid: buttons: ... 24 key events ... 24 HID reports`, `HID events queued ..., 0 dropped`), so the stop is
above the HID service, as in the 15:35 boot.

What ButtonResolver needs to get ready [V: ButtonResolver, Haptics.framework and the kernelcache of 24A446]:

- `+[BRInterfaceAOP interface]` makes the AOP interface when MobileGestalt's `HomeButtonType` is 1, or, with fast
  haptics, when `MGIsDeviceOneOfType` matches its list of device types. [I] iPhone18,2 (a Camera Control phone) is in
  that list: the list is hashes and was not decoded.
- `-[BRInterfaceAOP _findService]`: an `IOServiceNameMatching` notification for **`AppleSPUHapticsAudioDriver`** (fast
  haptics; else `AppleSPUButtonDriver`), then `IOServiceOpen` type 0 (`AOP service added: %u`). `updateReadyState`
  logs `%s isReady: %s loaderReady: %s`: ready needs the service **and** the loader.
- Haptics.framework's `HAButtonHapticsLoader` matches `IOPropertyMatch {"Button Haptics Asset Interface" = 1}` (a
  number), opens type 0, maps memory type 0 (`IOConnectMapMemory`), calls scalar method 1 (`GetNumberOfSupportedAssets`,
  one scalar out) and posts `HAButtonHapticsLoaderServiceIsAvailableNotification` (also if that call fails; not if
  the open or the mapping fails: `Unable to open user client err %d`). Assets go in through struct method calls
  (`UpdateSSHBAsset`).
- `-[BRInterfaceAOP playState:forSpeed:error:]` is scalar method 2 with three scalars in; the configuration goes in
  with `IORegistryEntrySetCFProperty` on the service.
- Apple's `AppleSPUHapticsAudioDriver` is in the kernelcache (the string is in `kernelcache.macho`; in our `kernel.kc`
  until 2026-11-25, when `prelink roots` left com.apple.driver.AppleSPU out: section 7, "Motion"), but it belongs to the
  always-on processor's kexts, which have no hardware to match here: neither
  service exists, so ButtonResolver is never ready and backboardd's `BKButtonHapticsController` queue waits for good
  (section above). Also read: backboardd's `_BKHIDXXApplyButtonDefinitions` does not wait on this home-button type
  (`not configuring SSHB because we don't have a real home button`); its `_BKHIDXXPlayHaptic` does.

**The stand-in** (`drivers/haptics/OneiOSButtonHaptics.cpp`, a driver-archive source, no XNU patch; **off by default**):
boot argument `oneios-button-haptics=1` publishes `IOService:/IOResources/oneios-button-haptics/AppleSPUHapticsAudioDriver`
with `"Button Haptics Asset Interface" = 1`; its user client takes every call (selector 1 answers the slot count,
`oneios-button-haptics-slots=N`, default 8; selector 2 and the others succeed, outputs zeroed), maps 128 KiB of type
0, and its `setProperties` keeps every key. Nothing is played on the actuator. Log:
`ONEIOS BUTTON HAPTICS: off (...)` or `ONEIOS BUTTON HAPTICS: on: AppleSPUHapticsAudioDriver published ...`, then
`user client N (type 0) opened by backboardd`, `backboardd calls selector N (call N; ...)` (the first 4 calls of each
selector), `backboardd sets KEY` (each new key).
Tested: compiled with the drivers (`oneios-tool kernel drivers --check`, 17 sources). **Whether it brings the power key
back is not known**: the power key worked before `/product/haptics`, and nothing above reads the node, so the stand-in
helps only if the blocked path above is the one the press takes. The next boots decide (A/B):

| Boot | Boot arguments | If the power key then works |
|---|---|---|
| A | as now, plus `oneios-ubt=SpringBoard,backboardd oneios-ubt-at=240 oneios-ubt-every=60` | (the control; the `oneios-ubt` lines after a press show where the threads wait) |
| B | A plus `oneios-button-haptics=1` | ButtonResolver's readiness was the stop: keep it (then make it the default) |
| C | A plus `oneios-actuator=0` (no Actuator device, no `/product/haptics`) | the node is the switch, by another path than ButtonResolver |
| D | A plus `oneios-bl-mode=0` (CoreBrightness keeps VMBLControl; the slider then does nothing again) | the backlight control's mode is the switch (below) |
| E | A plus `oneios-hid-buttons-builtin=1` | backboardd did not route the buttons because it took them for an external keyboard (below) |

**The buttons look like an external keyboard to backboardd** [F, the PC boot of 2026-11-14 with `haptics=sim`,
`oneios-button-haptics=1` and the input script; iOS's log read with `oneios-tool ioslog show ... --proc backboardd`]:
`Services discovered: [<BKIOHIDService ...; eventSource: externalKeyboard; primaryUsagePage: 0x1; primaryUsage: 0x6;
name: OneiOS buttons; transport: Virtual>` (the touch screen: `eventSource: builtin; ... authenticated; builtIn`), and
every volume press as `VolumeIncrement page:0xC usage:0xE9 downEvent:1 source:externalKeyboard senderID:100000219
down`, `0xC/0xE9/100000219 began: ... destinations:<none>`. No power-key line came from the button processor in the
8 s between backboardd's start-up and the end of that boot, so the power key's own route on the PC is not seen, and
SpringBoard had only just become the shell, so `destinations:<none>` may be early. [I] An external keyboard's
consumer keys are not the hardware buttons SpringBoard listens to. `oneios-hid-buttons-builtin=1` (the HID archive,
`kernel/patches/oneios-hosted/hid/OneiOSHidInput.cpp`, off by default) publishes `Built-In` and the Consumer Control
pair (0x0C, 1) on the buttons' event service and interface, as the touch screen's are, once the event driver has
attached (log `oneios-hid: buttons: Consumer Control, Built-In published on the event service`). The device's own pair
(1, 6), which the personality matches, stays. Also seen in that boot: ButtonHaptics was `ready in 0.73 s` and
ButtonResolver opened two HID event system connections, but nothing opened the stand-in `AppleSPUHapticsAudioDriver`
before the boot ended (8 s later), so whether ButtonResolver uses the AOP interface on iPhone18,2 is not settled.
The decisive line on the phone: backboardd's `BackBoard:Button` line of a power press (`page:0xC usage:0x30 ...
source:... destinations:...`) in the 9f6dc38 log.

**The 15:35 boot changed two things, not one** [F git]: it was the first with the Actuator (5e426f3, 15:01) and the
first with `drivers/brightness/BacklightMode.inc` in the Metal plug-in (7d6d6a3, 15:23), which turns CoreBrightness's
VMBLControl into BLControl in backboardd. A lock's display-off and a wake's display-on go through backboardd's
brightness control, so [I] the power key may stop there as well: SpringBoard's lock asks backboardd for the backlight
off, which BLControl now sends to our backlight service (as brightness 0 or a display power change), and the press
"does not sleep the display" if that request is taken but the panel is not blanked. The brightness bridge never writes
0 to the panel (`never 0`, section 7a), so a display-off would show as the lowest brightness, not as a dark panel. The
9f6dc38 session's "a brightness of 0 put the touch IC to sleep" may be that display-off. So read, before any boot,
whether the 9f6dc38 xnuhost log has a brightness request of 0 (`ONEIOS BACKLIGHT` / `brightness:` lines) within a
second or two of a power press (`oneios-hid: buttons:` at +5083..+5175). If it does, iOS locked and the stop is ours:
the panel is not turned off and on (the bridge's side, fix-brightness-touch's area).

What a lock looks like in iOS's log on its way [V strings of SpringBoard.framework and backboardd 24A446; the order is
[I]]: backboardd `UISensor mode changing to: ... changeSource: LockButton` (seen in 9f6dc38: the UI mode change comes
with the lock button), then SpringBoard `Lock button down: state=%d`, `Lock button single press should wait for
double-press timeout: ...`, `Lock button single press recognized.`, `Lock button single press: state=%d`,
`lockUIFromSource:%{public}@ options:%{public}@`, then backboardd's backlight factor change and CoreBrightness. A
wake: `Button press up; waking screen.`, `unlockUIFromSource`. The first of these that is missing names the step.

In iOS's log, B should show backboardd's `_BRController ready: device haptic asset slot count:8` (a default-level line), ButtonResolver's (debug level: they may not be stored)
`AOP service added`, `isReady: YES loaderReady: YES`, and Haptics' `UpdateSSHBAsset` without `err`. What a working
press produces [I, from backboardd's and SpringBoard's strings, not traced]: SpringBoard's lock path asks backboardd to
turn the display off (backlight to 0 and the framebuffer's power state off; on the next press, on); the display and
backlight drivers see that as a brightness of 0 and then a brightness above 0, or a framebuffer power-state change
(`kernel/patches/oneios-hosted/display/README.md`, the power word).

### Haptics silent again: `owner-hide-vmm` named audiomxd (fix-haptics-hide-vmm, 2026-12-04; xnuhost-enforced, needs a phone boot to see)

**The fault (the open sessions of 2026-12-03/04, runtime 0.1.59-main1722, kernel tagged
`kernel-...-24B156-7a5d4b40cdfd`):** no vibration from taps, the keyboard, notifications or ringtones, although every
layer below said "on" (`haptics: on: /dev/input/event6`, the Actuator device published, `/product/haptics
closed-loop = 1`, audiomxd opening the Actuator's user client twice and mapping its memories). Between the layers:
the pulled iOS log (`phone pull-log`, the `ioslog-haptics.txt` summary) showed audiomxd's haptic server **never up**
(`server: up 0`), all 235 Core Haptics engines timing out at their first XPC call (`AVHapticClient.mm:1138 Initial
XPC call to server timed out`: SpringBoard 138, Spotlight 31, Camera 30, MobileSafari 30, Photos 6; engine `start 0,
events 0`), UIKit falling back to `_UIFeedbackSystemSoundEngine` (5 asks, 0 through Core Haptics), and — from the
guest's counters — 0 requests to the motor, 0 Actuator StartIO, and the host bridge at 0 vib + 1 stop in a 5018 s
boot.

**The cause [F the logs and the phone's conf]:** the phone's mutable `config/xnuhost.conf` carried
`boot-args-add=... owner-hide-vmm=wifip2pd,cameracaptured,airplayd,audiomxd,mediaremoted,mediaplaybackd ...` since
the 2026-12-03 hotfix (2026-11-28's fully-working boot had `owner-hide-vmm=cameracaptured` only, 2026-12-02
`wifip2pd,cameracaptured`). Batch 12 (2026-12-03) had already established the mechanism — audiomxd reads
`kern.hv_vmm_present`, gets 0 outside a VM, and skips its HapticServerManager/`com.apple.audio.hapticd` startup, so
every Core Haptics client sits in 1 s synchronous XPC timeouts — but xnuhost only warned ("take it out") and the
conf still named audiomxd.

**The fix:** `config::boot_args_hide_vmm_take` (runtime/xnuhost/src/config.rs) removes every `audiomxd` entry from
every `owner-hide-vmm=` word of the composed boot arguments (an emptied list loses its word; other entries and other
words, including `xowner-hide-vmm=...`, untouched), and `session.rs` takes it out before the boot with one lasting
notice instead of the warning (`boot arguments: owner-hide-vmm: audiomxd taken out of the list (N entries):
...`). The phone's conf needs no edit for this to work; trimming its `boot-args-add` as well is tidy but optional.
`bluetoothd` and `mediaplaybackd` stay advisories (a crash loop and a quality issue, not silence, and both are
deliberate owner choices).

**Tested:** `cargo test -p xnuhost --lib config::` 35 passed (the add-suite extended with the remover: mid-list,
doubled entry, emptied list with and without a following word, empty tail, other names kept, non-word
`xowner-hide-vmm=`). Host-built only — **not booted**. The phone proof of the next boot: the notice line above;
then `ONEIOS HAPTIC: Actuator: I/O started by audiomxd (start 1)`, `play 1: 20 ms, intensity ...`, the 60 s
`haptics: +N requests (+N vibrate ...)` with N > 0, and audiomxd's `server: up` in the pulled iOS log with no
`Initial XPC call to server timed out`. On the phone, a tap buzzes.

### Core Haptics' server gave up at its start: no preset for "oneios,xnuhost" (fix-hapticd, 2026-11-15)


**The fault (phone, main 8644ae9, 2026-11-15):** typing lags in every text field (the Wi-Fi password sheet, Settings'
search) with Preferences at 102-110 % of a CPU, and no haptic is ever felt (keyboard, system, buttons). iOS's log:
Preferences 180 and SpringBoard 42 times `[com.apple.corehaptics:hcln] AVHapticClient.mm:1138 operator(): Initial XPC
call to server timed out. Invalidating connection to prevent hang` with `Default XPC timeout` and `-[AVHapticClient
setupConnectionWithOptions:error:]: [xpc] Got error during transaction: ... Code=4099`, in bursts while typing, each
with a new connection to `com.apple.audio.hapticd`; with keyboard haptics off still SpringBoard 114 and Preferences 18
(8644ae9-b); HangTracer: Preferences 38 hangs (251 s, the longest 61 s), SpringBoard 25 (71 s).

**The cause [F, iOS's log of a PC boot with `haptics=sim`, 2026-11-14, `oneios-tool ioslog show ... --proc
audiomxd`]:** the Mach service `com.apple.audio.hapticd` is audiomxd's haptic server (Core Haptics' server). At its
start it loads its synth preset from `/Library/Audio/Tunings/<hardware model>/Haptics/hapticengineconfig.plist`, and
the guest's hardware model is the device tree's first `compatible`, `oneios,xnuhost` (xnuhost's loader, with no
identity tree: the same name as in `Cannot find strips file oneios,xnuhost/VAD/d42_actuator_general`):
```
audiomxd  HapticServerManager.mm:41  === Initializing Haptic 2.0 Engine ===
audiomxd  AVHapticServer.mm:2014  -[AVHapticServer loadSynthPreset]: ERROR: Unable to load the configuration plist: ...
          NSFilePath=/Library/Audio/Tunings/oneios,xnuhost/Haptics/hapticengineconfig.plist ... No such file or directory
audiomxd  AVHapticServer.mm:2036  -[AVHapticServer incrementInit:]: ERROR: failed to load haptic preset
audiomxd  AVHapticServer.mm:1848  -[AVHapticServer init]: ERROR: Failed to set up SSS client -- server bailing out
audiomxd  HapticServerManager.mm:43  ERROR: Haptic Engine & Server Failure
```
launchd still holds the service's port (`com.apple.audiomxd.plist`'s MachServices), so a client's first call waits
for a reply that never comes, its default XPC timeout, on the calling thread: for the keyboard that is the app's main
thread at each key (the lag and the CPU), whatever the haptics setting (the keyboard and SpringBoard make their haptic
clients either way). Nothing reached the Actuator device: every `ONEIOS HAPTIC: counters:` line had `0 StartIO`. The
OS volume has the iPhone's own folder: `/Library/Audio/Tunings/V54/Haptics` (the preset and the tap, keyboard and
wheel waveforms; the preset names them by absolute `/Library/Audio/Tunings/V54/Haptics/...` paths), and nothing else
under V54. Not the cause: the Actuator IOAudio2Device (audiomxd opened it, mapped its memory and built
`VirtualAudioDevice_Actuator` and its port before the server's start: `Created and published port: [ ... type: pact;
uid: Actuator ...]`), the `AppleSPUHapticsAudioDriver` stand-in (`oneios-button-haptics=1`; backboardd's ButtonHaptics,
another path: `ButtonHaptics ready in 0.73 s`), the haptics bridge (it never got a request), and HAL's `HALS_UCPlugIn
... construction failed, probably because this isn't a server plug-in` (three of the OS's HAL bundles that are not
server plug-ins; the PC's boot has them too).

**The fix (hosted 0078, `kernel/patches/oneios-hosted/README.md` "0078"):** before launchd the kernel makes the Data
folder `/private/var/oneios/addons/AudioTunings` with one link, `oneios,xnuhost -> V54`, and shows it read-only over
`/Library/Audio/Tunings` (0031's union mount): `/Library/Audio/Tunings/oneios,xnuhost/Haptics/...` is then the
iPhone's own sealed folder. Nothing of Apple's is copied; an existing Data store gets it at its next boot.
`oneios-audio-tunings=0` turns it off (the A/B switch). Why not the board name in `compatible` instead: `V54AP` first
would make `hw.model` the iPhone's and every per-board table (CoreMotion, MediaExperience, the speaker's VAD tunings)
and possibly an original platform kext would follow it (`kernel/profiles/iphone18-2-ios27.md`); the link changes only
the haptics folder.

PC_RESULTS_HERE

### The Actuator played silence: no DSP chain for it (fix-audio-volume-haptics, hosted 0086, 2026-11-22; built, not on the phone)

**The fault (phone, 2026-11-22, kernel with 0082 + 0083, 0078 in place):** no haptic is felt. 0078 works: audiomxd's
haptic server starts (`=== Initializing Haptic 2.0 Engine ===` and no failure), clients connect, and SpringBoard's and
Settings' players start with haptics on (`start: client ID: 0x... audio: 0 haptic: 1`, `startSynthRunning: Calling
startRunning(0, 1, 0x1) on synth`). The Actuator device runs I/O (`ONEIOS HAPTIC: counters: Actuator 1 opens ..., 9
selectors (4 StartIO, 3 StopIO, ...), 61920 periods (309600 ms), 0 with samples, 0 loud`), and every period is
silence: audiomxd's own meter says the same at the HAL (`RTAID [ ... node=Actuator-Output ... ] -- [ rms:[-120.000000],
peaks:[-240.000000] ]`, 30 times in the s7 boot). xnuhost's `haptics: 60 s: +1 requests (+0 vibrate, +1 stop, ...),
+0 played` follows from it. Not the cause: the keyboard (its client is in audio-only mode, `Muting haptics on client
ID ... AudioOnly 1`: iOS's keyboard haptic feedback is off by default, Settings > Sounds & Haptics > Keyboard Feedback),
the device's format (no refused selector, no format asked), the Actuator's open (1 open, its memory mapped).

**The cause [F iOS's log; V 24A446's VirtualAudio.plugin and the OS volume's tunings]:** VirtualAudio makes the
Actuator's virtual stream with a DSP chain and finds no strips file for it:
```
audiomxd StreamUtilities.cpp:402  Created virtual stream for [vzzz] (cbkg/imdf) port pact with DSP chain 'd42_actuator_general', ...
audiomxd RoutingSettings_Aspen.cpp:700  Cannot find strips file oneios,xnuhost/VAD/d42_actuator_general
```
(the lookup is `/Library/Audio/Tunings/<hardware model>/VAD/<chain>`, then `Generic/VAD/<chain>`: the two `Cannot find
strips file` formats of the plug-in). The virtual stream has 2 channels (`forced virt chans: 2`, the haptic synth's
2-channel haptic bus: `LegacyHapticSynth ... haptic output bus format to 2-chan`) and the physical Actuator 1; the
chain is what turns one into the other. The iPhone's own chain is on the OS volume:
`/Library/Audio/Tunings/AID8022/VAD/actuator_general.dspg` wires `in` (2 channels) -> `AUHapticsProtection` -> 1
channel -> `AUVolumeForHaptics` -> `out`, its `.austrip` holds the two units' presets, and `AID8022/VAD/
graph_configurations.plist` says the same (`actuator_general`: busChannelCounts 2 -> 1). AID8022 is the V54's
`/product/audio acoustic-id 8022`; the guest has no `/product/audio` (`IORegistryEntryFromPath IODeviceTree:/product/
audio returned MACH_PORT_NULL`), so VirtualAudio uses the hardware model and its legacy chain name. [I] Without the
chain the stream's two channels do not reach the one-channel device; that this is the only cause is not proven until
the phone boot below.

**The fix (hosted 0086, `kernel/patches/oneios-hosted/README.md` "0086"):** 0078's link `oneios,xnuhost -> V54` in the
Data folder `/private/var/oneios/addons/AudioTunings` becomes a folder of links, still shown read-only over
`/Library/Audio/Tunings`: `Haptics -> ../V54/Haptics` (the preset, as before), `VAD/d42_actuator_general.austrip ->
../../AID8022/VAD/actuator_general.austrip` and `.dspg` the same. Nothing of Apple's is copied; an existing store's
0078 link is replaced at the next boot. `oneios-audio-tunings-vad=0`: only the Haptics link. Not chosen:
`/product/audio acoustic-id 8022` in the guest tree, which would hand every route the iPhone's tunings (the speaker's
protection needs its `syscfg` Thiele-Small values, the microphones' beam forming three microphones; we have one).

**Tested:** the patch applies after 0083 with and without the camera helper's 0084 (both orders);
`HOSTED_OUT=audio kernel/build-hosted.sh` (Mac, 2026-11-23, 962 s: `xnu.macho` sha256 `dbf9fc9f...`, no warning in
the new code, its strings in the kernel); `KERNEL=out/kernel/current-hosted-audio/xnu.macho OUT=out/kernel/audio-24A446
kernel/prelink/build.sh`: `kernel.kc` 96,845,824 bytes, sha256
`a50202ea0aa3a71c3529222abf4fc74a9e5bced8e8c80a59f6252369072101c8`, audit 2712 paired, 0 failures; `prelink
stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8. The same `kernel.kc` has the Speaker's volume control
(section 6, "Volume"). Not on the phone.

**The phone check:** in `xnuhost.log` `oneios-audio-tunings: ... oneios,xnuhost/Haptics -> V54/Haptics,
oneios,xnuhost/VAD/d42_actuator_general -> AID8022/VAD/actuator_general (N entries made), the Actuator's strip
visible; stage 5, status 0`; in iOS's log (`oneios-tool phone pull-log`) no `Cannot find strips file
oneios,xnuhost/VAD/d42_actuator_general`, and RTAID's `node=Actuator-Output` with a level above -120 dB when a haptic
plays (a toggle in Settings, a long press on an icon); then `ONEIOS HAPTIC: counters: ... N with samples, N loud,
... N requests to the motor` with N > 0, and xnuhost's `haptics: 60 s: ... +N played` with N > 0. Keyboard taps need
Settings > Sounds & Haptics > Keyboard Feedback > Haptic on (iOS's default is off). If the strip is visible and the
Actuator still gets silence, the next reading is VirtualAudio's DSP set-up lines for `[vzzz]` in the same log.

### The boot of 2026-11-23: no haptic was asked for (fix-haptics-waveform, 2026-11-23)

**What the boot was read as:** main `44d9c49` with 0086 on the phone, `ONEIOS HAPTIC: counters: Actuator 1 opens ...
(1 StartIO, 1 StopIO ...), 2689 periods (13445 ms), 0 with samples, 0 loud`, so "the Actuator still plays silence".

**What iOS's log of that boot says [F, `ioslog haptics` on its `phone pull-log` text]:** 0086 works, and the boot
played no haptic at all.
- The chain is there and well formed: no `Cannot find strips file`, then `DSPChainConfig:d42_actuator_general ...
  [dpio] {2, 1} ... [dprt]: 1751216240` (`happ`, AUHapticsProtection, 2 channels to 1) and `[dpio] {1, 1} ... [dprp]
  {[64002]: 1} ... [dprt]: 1987013737` (`voli`, AUVolumeForHaptics), `Instantiated DSP Processor type 'happ'` and
  `'voli'`, the mapping `0v: 32/48000/2` to `0a: 16/48000/1`.
- The one I/O run is SpringBoard's prewarm: `prewarm engine <_UIFeedbackCoreHapticsHapticsOnlyEngine>` at 21:59:52,
  `Starting prewarm on cold client ID`, `StartIOProcID: 79 Actuator` at 21:59:52.94, `Stopping prewarmed client` and
  `StopIOProcID` at 22:00:06.39: the 13445 ms. A prewarm plays nothing, so its periods are zero by design.
- No haptic was sent: `engine: made 1, prewarm 1, start 0, events 0`, `server: start 0`. The one feedback of the boot
  (`UINotificationFeedbackGenerator`, the power-connected sound, SSID 1106) went to `_UIFeedbackSystemSoundEngine`,
  and MediaExperience gave it `Vibration = 0` (`mShouldVibe 0`). The session had 28 touch contacts and SpringBoard
  logged no feedback after 22:00:06. The keyboard says `Haptics: supported. Haptics: disabled` (iOS's default).

So the waveform's path after the synth (the chain, the device's copy, the bridge) is **not tested yet on the phone**.
[U] whether AUHapticsProtection gives a level without the iPhone's actuator calibration: the graph form of the chain
(`AID8022/VAD/actuator_general.dspg`) wires two properties from the host into the units (`hprt` to
AUHapticsProtection 88000, `acst` to AUVolumeForHaptics 64003) that the strip form does not set, and `/product/haptics
controller-coeff-cal "syscfg/CLCL"` names a calibration the guest does not have. AUVolumeForHaptics' preset has `_swv`
0, `volt` 3, `volv` 3; `failed to fetch software volume command ... port pact` is logged once at the route's set-up
(its effect is not known).

**The lasting tool:** `oneios-tool ioslog haptics` (`tools/oneios-tool/README.md` "haptics"; `phone pull-log` writes
`ioslog-haptics.txt`): one line per step of the path, each step's count shown, so the first 0 is where a haptic stops.

**The phone check (the test this boot did not make):** in the session, press an icon on the Home Screen long (the
context menu's haptic), move a switch in Settings, and with Settings > Sounds & Haptics > Keyboard Feedback > Haptic
on, type. Then `oneios-tool phone pull-log DIR` and read `DIR/ioslog-haptics.txt`:
- `feedback: ... core haptics N` and `engine: ... events N` with N > 0: a haptic was sent (else nothing was asked);
- then `device: ... stopped with requests N`, `ONEIOS HAPTIC: counters: ... N with samples, N loud ... N requests to
  the motor` and xnuhost's `haptics: 60 s: ... +N played` with N > 0: the path works;
- `events` above 0 with `level: silent N` and `device: stopped silent` only: the chain gives silence. The next fix is
  then our own strip for `oneios,xnuhost/VAD/d42_actuator_general` without AUHapticsProtection (0086's folder of
  links can hold a file of ours in place of the link), not a third reading of the same logs.

Not done here: a boot on the PC with a scripted long press (`haptics=sim`, 2026-11-23) was stopped at the owner's
word before SpringBoard had made its engine (a first boot on a new Data store: 38 minutes, audiomxd had opened the
Actuator, `server: up 1`, `chain: made 1`, no feedback asked yet).

### The haptic router (haptics-router, 2026-12-18; host-tested, not booted)

**What felt cheap:** in the iKernel runtime iOS's actuator waveform (Core Haptics and UIKit's feedback generators,
through `/dev/idroid-haptic`) became taps and sustains in xnuhost's detector, and every tap left as the same 18 ms
sine at the guessed 166 Hz resonance; only its level changed, on a linear scale that crowded light taps near the floor.
A selection tick, a keyboard click and a heavy impact felt alike. A sustain was a 1.2 s effect uploaded again at every
intensity change, so a swelling pattern restarted the motor many times a second. The HAL path ignored the sharpness.

**The router** (`runtime/bridges/haptics/router.rs`, on the bridge's one worker; `Haptic::transient`, `sustain`,
`level`) keeps iOS's two numbers, Core Haptics' intensity and sharpness (0..1). The detector's taps take their
sharpness from the waveform's pitch (logarithmic, 80 Hz soft to 230 Hz sharp [I]).
- **Transient on a Treble vibrator HAL** (`hw-backend-haptics=treble`, the S26 Ultra and S26 default): uses the
  verified `on(length_ms) + setAmplitude(level / 255)` path with the router's sharpness-shaped duration (9..24 ms)
  and perceptual level (40..255, amplitude 0.16..1.0). On Galaxy S26 Ultra (`SM-S948B`, runtime 0.1.109, issue #464),
  Samsung's `IVibrator` v3 (capabilities `0x3c`) advertised `CAP_COMPOSE_EFFECTS` and accepted all 51 `compose()`
  calls (`LOW_TICK`/`LIGHT_TICK`, 20 ms, scales 0.07..0.45, 0 failures) with no felt vibration, whereas `on(ms) +
  setAmplitude()` was physically verified working (`5ed9d822`). HAL composition (`IVibrator::compose`) is therefore
  opt-in via `ONEIOS_HAPTIC_COMPOSE=1` (minimum scale 0.20, falling back to `on() + setAmplitude()` after 3 errors).
  `Vibrator` also tracks `pending_play` across `upload()` -> `play()` so a sustain starting after a transient never
  sends a premature `setAmplitude()` to an idle motor before `on()`.
- **Transient on the evdev sine** (the S24 Ultra's default, `sec_vibrator_inputff`, unchanged) or a HAL without
  composition: length 9 ms (sharp) to 24 ms (soft), times 0.8..1.2 with the intensity; period 5 ms (200 Hz) sharp to
  8 ms (125 Hz) soft; level 40 + 215 x intensity^0.65.
- **Continuous events:** started once at full scale and given their level through `FF_GAIN` (evdev) or `setAmplitude`
  (HAL); a later level only re-levels the running effect (`HapticBackend::amplitude`). The next upload sets `FF_GAIN`
  back to 10000. xnuhost's sink re-arms the 3 s event every 1.5 s while iOS keeps it going; the detector's end (100 ms
  of silence) stops it.
- The hosted and Gunyah guests' `vib(on_ms, intensity, frequency)` requests are unchanged.
- `ONEIOS_HAPTIC_ROUTER=legacy` restores the earlier mapping (18 ms taps, 1.2 s sustains, a restart per change).

**Lasting lines:** `haptics: router: transients as composed primitives (CLICK, LIGHT_TICK, ...)` at the HAL's open;
`haptics: transient N played on ...: LIGHT_TICK at scale 0.38, 9 ms (intensity 300, sharpness 900)`; `haptics: effect N
played on ...: 9 ms, period 5 ms, level 177 (Transient: intensity 500, 0 Hz asked, sharpness 1000)`; the counter line
now ends `(N discrete impacts, N re-levels)`.

**Tested (host):** `cargo test -p onebridges --lib -- haptics::` (the mapping functions; the worker on a fake motor:
crisp and dull taps, a sustain uploaded once and re-levelled without a restart, composed primitives, the fallback
after failed compositions), `cargo test -p xnuhost --lib -- ikernel_host::haptic` (taps and a swelling vibration
through the detector and the sink), and `tests/hal_binder.rs` against the fake vibrator HAL (`compose` parcels,
`setAmplitude` with no second `on()`).

**Phone proof (host-tested only, not yet booted after the `ONEIOS_HAPTIC_COMPOSE` fix; stage `bin/xnuhost`):** on
the S24 Ultra (evdev, unchanged), keyboard taps, toggles and picker ticks feel short and crisp, heavy impacts and
soft notifications longer and duller; `haptics: effect N played ... (Transient: ... sharpness N)` lines with lengths
and periods that vary; during a ringtone or a Core Haptics pattern the counter line's `re-levels` climbs while
`effects played` stays small. On the S26 Ultra (`hw-backend-haptics=treble`), `xnuhost.log` logs `haptics: router:
HAL advertises composition (0x3c), using on()+setAmplitude for transients (ONEIOS_HAPTIC_COMPOSE=1 to opt in)` and
`haptics: effect N played on the vibrator HAL: ... (Transient: ...)` with tactile haptics working on taps and system
feedback.

### The bridge (`runtime/bridges/haptics/haptic.rs`)

- Two backends since 2026-11-15 (section 7e): samsung, the evdev device below (the default, unchanged); treble, the
  vibrator HAL `android.hardware.vibrator.IVibrator/default` (`on(ms)`, then `setAmplitude(level / 255)` when its
  capabilities have amplitude control, `off()`; `Haptic::open_as`, `haptics/vibrator.rs`).
- Finds the device by its EV_FF bits (`sec_vibrator_inputff` first), sets `FF_GAIN` 10000 once.
- One effect, updated for every request: `FF_PERIODIC` / `FF_SINE`, period = 1000 / frequency clamped to 4..10 ms
  (6 ms when iOS names none), magnitude = 40 + 215 x intensity / 1000 (an LRA does not move below a floor), length
  = the request's (at most 10 s). Then `EV_FF` play; stop = play 0. A worker thread does the ioctls (each is I2C
  traffic), the newest request wins.
- The motor is stopped when the guest resets the device, when the bridge closes, and by the kernel when the file
  closes (xnuhost exits).
- Counters (2026-11-13): requests from the guest (vibrate, stop, replaced before the worker started them), effects
  played, stops, failures; the first 8 effects and every power of two after are logged (`haptics: effect N played on
  ...`), and `haptics: counters: ...` at 16, 32, ... effects and when the bridge closes.
- `haptics=` in `xnuhost.conf` (or `--set`): `auto` (the device above, with the bridges on), `off`, `sim`: **a
  stand-in actuator** for a boot with no vibrator (the PC), with the bridges on or off; it takes every request,
  counts and logs it, and makes the guest's whole path run (the hello names the haptic channel, so `drivers/haptics`
  publishes the Actuator device and `/product/haptics`). Host test: `runtime/bridges/haptics/test_haptic.rs`
  (the C's `test_haptic` in `test_bridges.c`: the counters of the fake motor and of the stand-in, and the bridge channel's).

| iOS | Reaches the phone as |
|---|---|
| Ringtone, alert and system-sound patterns (`hertz_millisecs`) | on steps as sine effects at the step's intensity; off steps as silence |
| Core Haptics continuous events (through the Actuator device) | sine effects following the stream's level and frequency, renewed every 30-40 ms |
| Core Haptics transients, UI and keyboard taps (Actuator device, 3-20 ms bursts) | hosted: a 20 ms sine burst at the tap's peak; iKernel: the haptic router (above): a composed primitive, or a 9..24 ms sine shaped by sharpness and intensity. [U] how sharp it feels; the ROM "click" waveforms (`FF_CUSTOM` `[1, index]`) are not used yet |
| Sharpness | frequency, within 100..250 Hz |

### Missing, unknown

- [U] the LRA's resonance (attribute `f0_measured` of class `sec_vib_inputff`): 6 ms (166 Hz) is a guess.
- [U] whether the buzz generator stops fast enough for taps; if not, map bursts under about 25 ms to ROM clicks.
  The table of ROM/RAM indices is Samsung's firmware (`cs40l26.wmfw`/`.bin` on the phone), not in the kernel source.
- Not run on the phone yet: the Actuator device (above). [U] whether iOS 27's VirtualAudio wants the `ActuatorIV`
  input (current and voltage sense) as well; HackiOS ran iOS 16 without it. [U] whether the HAL asks the Actuator for
  more than one channel (`LegacyHapticSynth: ... output bus format to 2-chan` in iOS's log is the synth's bus, not
  the device's): `oneios-actuator-channels=2` if the log shows a refused format (selector 5).
- [U] iOS 27: `hertz_millisecs` is still in the iOS 26.5 MediaExperience [F iOSPlus10]; that MobileGestalt's
  closed-loop answer still comes from `/product/haptics` is [V] for iOS 16 only.
- The key stop (`oneios_vibrator_key`) is not wired: the HID input driver must call it on power and volume presses.
- The AIDL vibrator HAL is the second route: `on(ms) + setAmplitude()` is the default for both transients and
  sustains; `perform` (native impacts, `ONEIOS_HAPTIC_NATIVE_IMPACTS=1`) and `compose` (`ONEIOS_HAPTIC_COMPOSE=1`)
  are explicit opt-ins. S24 Ultra evdev as root stays the default.
