# Volume, underruns and microphone capture

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

First identify whether audio is missing, too quiet, breaking up or failing to record. Check [native PCM playback](hardware-audio.md#native-ikernel-pcm-playback) before attributing a failure to volume. For recorded audio verify that a saved file contains the expected sound.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

<a id="ikernel-takeover-speaker-handoff"></a>

## iKernel takeover host speaker volume (fix-native-audio-volume, 2026-12-21; host-tested, not phone-booted)

**The fault (Report #60, S25 Ultra Android 17, issue #463):** normal media and UI audio played very quietly
(`guest PCM peak 111-140/32768` for UI sounds, `10274-25719/32768` for video) unless One UI's Media volume was
manually raised to 100% before booting iOS. The session log showed
`oneios-audio: host volume: kept speaker index 4 of 15 (native PCM)` followed by
`oneios-audio: native speaker kept: policy, route or session mismatch`.

**The cause:** two interlocking paths left Android's live `USAGE_MEDIA` speaker index stuck at One UI's leftover level
(4/15 in Report #60, or 0/15 muted):
1. `aaudio_helper.rs` skipped `host_volume_full()` for native `AU_START_PASSTHROUGH` playback and only logged the
   speaker index (`report_native_volume()`).
2. The per-step `speaker_handoff` path rejected Android 16/17's `setVolumeIndexForAttributes(..., bool muted, ...)`
   export (`calls.set_muted`), so it immediately retired on the first `IDVL` change on Android 16/17 devices and fell
   back to software scaling while Android's hardware speaker stayed at 4/15, double-attenuating every sound (and
   leaving One UI muted at 0/15 or an uninitialized `audioserver` policy completely silent).

**The fix (`runtime/bridges/audio/aaudio_helper.rs`):** native iKernel stereo playback (`AU_START_PASSTHROUGH`) now
uses the same takeover `host_volume_full()` / `host_volume_restore()` lifecycle as hosted virtio-snd:
- In Android takeover (`!system_server_up()`, unless `ONEIOS_AUDIO_HOST_VOLUME=keep`), `oneios-audio` raises Android's
  live `USAGE_MEDIA` index on `DEVICE_OUT_SPEAKER` to `max` (including from `0/15` muted, and running
  `initStreamVolume` if `audioserver` restarted without `system_server` leaving `max <= 0`), using whichever
  `AudioSystem` setter the device exports (Android 16/17 `set_muted` or older 3-arg `set`).
- `AU_NATIVE_LEVEL_PCM` applies iOS's `IDVL` gain (`0.0..=1.0`) once in software (and `AU_PCM` carries already
  IDVL-scaled PCM from `xnuhost` at unity helper gain), so iOS's volume slider is the sole gain control with zero
  double attenuation.
- One UI's saved volume settings are never written, and non-speaker routes (Bluetooth/headsets) are never touched.
- One UI's exact original speaker index (including `0/15`) is restored on normal socket close or handled termination
  signals (`SIGTERM`, `SIGINT`, `SIGHUP`), and `oneios_return.sh` restarts `audioserver` before `zygote`/`AudioService`
  reloads One UI's saved settings on hard exit.
- `ONEIOS_AUDIO_HOST_VOLUME=keep` (or `$STAGE/ikernel-speaker.keep`) and `system_server_up()` (`bridgectl` / hosted
  beside One UI) preserve One UI's speaker index untouched. [How to turn it off](building.md#6-on-the-phone).

**Phone proof (not yet phone-booted):** in `xnuhost.log`, verify
`oneios-audio: host volume: One UI's media volume on the speaker was index N of M; set to the maximum for the session`
(and no `native speaker kept: policy, route or session mismatch` or `kept speaker index N of M (native PCM)`), audible
normal media and UI sounds at normal iOS volume levels without pre-raising One UI volume, and
`oneios-audio: host volume: One UI's media volume on the speaker put back to index N of M (status 0)` on exit, with
One UI's original Media volume unchanged after returning to One UI.

### Volume: the Speaker's hardware volume control, the host at full scale (fix-audio-volume-haptics, 2026-11-22; host-tested and built, not on the phone)

**The fault (owner, 2026-11-22):** the volume keys do nothing, iOS's level cannot be changed (keys or slider), sound
plays at a low volume. The keys reach iOS (`input: volume up down: to the guest`, 10 up and 4 down presses;
`oneios-hid: buttons: Consumer Control, Built-In published`, backboardd holds the event service), sound plays
(`oneios-audio: speaker open: ... MMAP exclusive`, `speaker stopped by the guest`).

**The cause, iOS's side [F iOS's log of the s6, s7 and s8 boots; V 24A446 VirtualAudio.plugin and CoreAudio]:** every
volume set of audiomxd throws (10-17 times a boot, at each `vaemSetDeviceVolume: Setting cmsvolume = 0.500 for device
UID: VirtualAudioDevice_Default`):
```
audiomxd OutputVolumeControl_HAL_Common.cpp:1091  Reconfiguring volume curve with dB range {0, 0} and transfer function 0
audiomxd OutputVolumeControl_HAL_Common.cpp:2090  OutputVolumeControl_HAL_Common::ReconfigureInternal() - unable to lock software volume command.
audiomxd OutputVolumeControl_HAL_Common.cpp:1423  EXCEPTION (std::invalid_argument) [mSoftwareVolumeMode == VolumeControl::SoftwareVolumeMode::kHardwareOnly
         && !HasExternalVolumeHandler() && !mPhysicalDeviceSupportsHardwareVolume is true]: "Volume Mode is HardwareOnly but physical device does not support HW volume"
```
The speaker route's software volume mode is HardwareOnly (VirtualAudio's routing database), and UniXNU-droidvm's
Speaker publishes an empty `controls` array: no volume control, a dB range of {0, 0}. So MediaExperience's volume never
reaches anything, the volume HUD has nothing to move, and no volume key or slider changes the sound (the earlier
reading, "VirtualAudio's software volume [I from iOSPlus10]", was iOS 16's and is wrong for iOS 27).

**The cause, the host's side [F code]:** the helper's stream is usage MEDIA, so AudioFlinger plays it at One UI's
media volume of the speaker, the audio policy's index when system_server stopped (nothing changes it in a session):
the "low volume". iOS's own volume could not lower or raise it (above).

**The fix:**
- **The Speaker's volume control** (the staged `DroidVMAudio.cpp`, `tools/oneios-tool/crates/oneios-kernel/src/staged/
  audio.rs`, the block "fix-audio-volume"; `drivers/audio/README.md`): `controls` holds one control in the HAL's
  IOAudio2 form (read in 24A446's CoreAudio: `HALS_IOA2Control::SynchronizeWithDictionary` reads `control ID`,
  `base class`, `class`, `scope`, `element`, `read only`, `value`, `minimum value`, `maximum value` and a `range map`
  of `start int value` (SInt32), `start db value` (Fixed64), `integer steps` (UInt32), `db per step` (Fixed64)):
  class `vlme`, base class `levl`, scope `outp`, element 0, steps 0..128 over -64..0 dB in 0.5 dB steps; step 0 is
  silence. The HAL sets it with selector 2 (`HALS_IOA2UCDevice::SetControlValue`: two scalars in, control ID and
  value, one out, the value taken), which was refused before. The speaker engine scales each 5 ms period by the
  step's gain (a Q16 table, 480 multiplies, nothing at 0 dB) before the transport. It starts at 0 dB; iOS sets its
  own level at its start. Log: `DroidVMAudio: speaker volume N of 128 (-X.Y dB, gain N of 65536), change N: iOS's
  volume, applied here (the host plays at full scale)` (the first 16 changes, then every 64th).
- **The host at full scale** (`runtime/bridges/audio/aaudio_helper.rs`, `runtime/bridges/README.md`): at the speaker's
  first open the helper sets the audio policy's index of USAGE_MEDIA on the speaker to its maximum through
  libaudioclient's `AudioSystem` (the call AudioService makes; looked up by mangled name, the Android 16 form with
  `muted` first), and restores the original index on socket closure or a handled termination signal. A failed
  AudioSystem request is retried at the next speaker open. One UI's saved volume is not written. SIGKILL cannot
  run cleanup. `ONEIOS_AUDIO_HOST_VOLUME=keep`, or system_server running (`bridgectl audio` beside One
  UI): not touched. Only the speaker device (`AUDIO_DEVICE_OUT_SPEAKER`): a headset keeps One UI's index.

**S26 Ultra volume repair:** the guest accepts both scalar and list Speaker volume requests without
changing the microphone path. `DroidVMAudio: speaker volume N of 128` follows the slider and
`host volume: ... put back to index N of M (status 0)` restores One UI's index on return.
Adapted from [BlueOutside's audio fix](https://github.com/BlueOutside/OneiOS-S26U/commit/2ac379c576fce337a533994906587161216c4ebe).

**The volume keys:** they go backboardd -> SpringBoard -> MediaExperience's volume up/down -> the same VAD volume set
that threw; `Volume button client session: None` is normal (no app claimed the buttons). [I] With the control the
set succeeds and the HUD moves; the key path itself could not be read in these boots: `pull-log`'s iOS log holds only
the first 2-3 s of userland and the last seconds, not the presses minutes later.

**Tested** (the C tree, before the Rust port): `runtime/bridges/tests/host.sh` in the host-test container (2026-11-23): `test_audio_helper` 20310
checks, 0 failed (the fake `AudioSystem` of the test gets the index set to its maximum once a run, set back when the
helper ends, not touched with `ONEIOS_AUDIO_HOST_VOLUME=keep`, at the maximum already, or with system_server up),
bridges 377, wifi 162, brightness 126, battery 83, thermal 99, hal binder 46, hw_backend 120, 0 failed; `make -C
runtime/bridges all` (the NDK build of `oneios-audio`) builds; `cargo test -p oneios-kernel` (the edit list on its
synthetic source against `golden/synthetic/audio.out`) 14 of 14; the kernel build and `kernel.kc` `a50202ea...` of
section 5's 0086 (the staged `DroidVMAudio.cpp`, sha256 `9feea520...` in `tests/kernelgen/golden/staged.sha256`,
compiled without a warning). Not on the phone.

**The phone check:** in `xnuhost.log` `oneios-audio: host volume: One UI's media volume on the speaker was index N of
M; set to the maximum for the session` (or `... is at its maximum`, or the reason it could not), at the end `... put
back to index N`; `DroidVMAudio: speaker volume N of 128 (...)` at iOS's start and at each key press or slider move;
in iOS's log no `Volume Mode is HardwareOnly but physical device does not support HW volume`, `Reconfiguring volume
curve with dB range {-64, 0}`; on the screen the volume HUD moving with the keys; by ear the level following them,
up to the phone's full loudness. Back in One UI: the media volume as it was.

### The volume curve: UniXNU-sheng's -36 dB squared (fix-audio-curve, 2026-11-25; built, not booted)

**The fault (owner):** sound is quiet with iOS's volume at a normal level. **The cause [F our logs,
`out/session-logs/2026-11-24-mac-gpumem/live.log`]:** the host plays at full scale (`oneios-audio: host volume: ...
set to the maximum for the session`) and the guest attenuates by what iOS sets on the control above: `speaker volume 70
of 128 (-29.0 dB, gain 2325 of 65536)`, `79 of 128 (-24.5 dB)`, `100 of 128 (-14.0 dB)`. iOS spreads its volume evenly
over the control's steps: from 79 each volume-up press moved 7-8 steps (79, 86, 94, 101, 108, 115, 128: 3.5-4 dB a
press), and audiomxd says `Reconfiguring volume curve with dB range {min, max} and transfer function 0`. So with a
linear -64..0 dB range half of iOS's volume is about -32 dB.

**The fix [F UniXNU-sheng c8f92b2 `hal/ShengAudioPlugIn.c` 204-210, iPadOS 27.0.1 24A446, BSD-2-Clause-Patent]:** sheng's
audio plug-in had the same quietness on the same build ("a linear -40 dB range still -26 dB (quiet); now it is -16
dB") and maps the volume s (0..1) to -36 x (1 - s)^2 dB. Here, with `oneios-audio-curve=1` (the default; the staged
`DroidVMAudio.cpp`, `tools/oneios-tool/crates/oneios-kernel/src/staged/audio.rs` block "fix-audio-curve"):

- the control keeps its 128 even steps (iOS's volume s is step / 128, as the phone showed) and reports -36..0 dB
  (`start db value` -36, 128 steps of 0.28125 dB: the curve's ends);
- the speaker engine applies the curve to the step: the gain of step v is 10^(-36 x (1 - v/128)^2 / 20) (a Q16 table,
  step 0 silent). Step 43 (a third) is -15.9 dB, 64 (half) -9.0 dB, 70 -7.4 dB, 100 -1.7 dB; before, -42.5, -32.0,
  -29.0 and -14.0 dB.
- `oneios-audio-curve=0`: -64..0 dB in 0.5 dB steps, applied as reported (before 2026-11-25).
- `oneios-audio-zero-step=N` (2026-11-29; default `0`, keeping S24 Ultra unchanged; clamped to `0..127`): silences
  speaker steps `0..N` to gain `0` under either curve (e.g. `oneios-audio-zero-step=12` for routes whose slider zero
  stops at step 12 / -58 dB).

### Microphone input data source control (`'dsrc'` / `'ssrc'`, 2026-11-29; host-tested, not booted)

VirtualAudio's recording route (`RoutingHandler_PlaybackAndRecord_GenericConfig1`) queries input data sources
(`['ssrc', 'inpt', 0]`) on the `Mic` device and rejects the route (`AURemoteIO -10851`, Safari `-66637`) when none is
published. The staged `DroidVMAudio.cpp` (`tools/oneios-tool/crates/oneios-kernel/src/staged/audio.rs`) now publishes
`OneiosMicSourceID = 2` (`'slct'` / `'dsrc'` / `'inpt'`, `multi-selector = true`, items `'mc01'..'mc04'`) on `Mic` and
handles `SetControlValue` (selector 2) and `SetMultiControlValue` (selector 8), mapping every selected ID to the single
mono capture stream and logging `DroidVMAudio: mic: data sources ... set by NAME[PID], set N`. Host-tested
(`cargo test -p oneios-kernel`); not booted on the phone.

Why not a range map of several ranges shaped like the curve (the plan's first idea): the HAL's scalar and audiomxd's
curve are fractions of the dB range [I from the IOAudio2 range-map form and audiomxd's "dB range ... transfer function"
line; not read in 24A446's CoreAudio], so a multi-range map would only move each step's dB, and iOS would still ask for
an even spread in dB. The reported dB of a step (what an app reading the control's dB sees: linear over -36..0) is not
the applied one in between the ends; nothing in iOS's speaker route reads it back [I].

**The lasting lines:** each change (the first 16, then every 64th) `DroidVMAudio: speaker volume N of 128 (-X.Y dB, gain
N of 65536), change N: iOS's volume, applied here (the host plays at full scale; curve sheng: -36 dB x (1 - v/128)^2,
oneios-audio-curve=1)`, the dB now in tenths; and in `OneiOSAudio.c`'s 30 s report, when the volume changed since the
last report, where it settled: `ONEIOS AUDIO: speaker volume N of 128 (-X.Y dB applied, gain N of 65536) after N changes
(N since the last report); curve sheng -36 dB squared (oneios-audio-curve=1)` (a slider's drag is many changes, past
the 16 change lines).

**Tested:** `cargo test -p oneios-kernel` (`staged::audio::tests::the_volume_curve_is_shengs` recomputes both tables of
the staged source from the formula; the edit list on the synthetic source against `golden/synthetic/audio.out`), the
kernel built with it, `runtime/host-tests.sh` (no qemu part) passes (docs/switches.md "Tests": the hashes, the hand-off
`out/handoff/audiovol-1c3e86a/`). **Not booted.** The phone check: the change line at a third of iOS's
volume about `-16.x dB` and at half about `-9.0 dB`; iOS's log (`ioslog --proc audiomxd`) `Reconfiguring volume curve
with dB range {-36, 0}`; by ear the middle of the slider clearly louder than before and the bottom steps still quiet;
`oneios-audio-curve=0` gives the old `-29.0 dB` at step 70 again.

### The Mic's input volume control (`'vlme'` on `'inpt'`, fix-mic-volume, 2026-12-04; host-tested, needs a phone boot)

**The fault (every archived session: the `Mic` IOAudio2Device is never run):** `ONEIOS AUDIO: ... mic idle ... 0
captured; virtio-snd ... 0 rx periods, 0 rx empty` from the first report to the last in all of
`out/session-logs/2026-11-*/2026-12-*` — no client has ever StartIO'd the Mic, so Voice Memos, dictation and calls
have nothing to record (the helper itself records fine beside One UI; only the iOS route is dark). The pulled iOS log
of the open 2026-12-03 session (kernel with #93's `'dsrc'` control) shows why the device dies at adoption:

```
18:35:19.307795  va_devmgr   HALDeviceManager.cpp:283   Handling device state [Added] for Device ID: 37 for UID: Mic
18:35:19.311108  va_device   Device_HAL_Common.mm:927   Created input stream with ID 38 ... for device ,
18:35:19.311309  va_rtutil   VolumeControl.cpp:79       Device Mic does not support hardware volume range property [inpt/0]
18:35:19.311337  va_device   PhysicalDevice.cpp:500     Adding control 114A3C798 to delete list
18:35:19.311341  va_device   PhysicalDevice.cpp:500     Adding control 11A77EF98 to delete list
... 18:35:19.297891  va_vaplug  VirtualAudio_Devices (2):  (the Speaker's vdef and the Actuator's vzzz only)
```

`VolumeControl` reads the input scope's hardware volume range (`[inpt/0]`); a `'dsrc'` selector control does not
satisfy it, and a physical device whose volume lookup fails has its controls deleted and never yields a routable
input port — while the Speaker, whose `fix-audio-volume` control carries a range map, sailed through
(`VolumeControl.cpp:74 Device Speaker, hardware volume range: -36 0 [outp/0]`, then port creation).

**The fix (staged `DroidVMAudio.cpp` again, `staged/audio.rs`):** `oneiosMicVolumeControl()` publishes the Speaker's
`'levl'`/`'vlme'` control on the input scope (element 0, 0..128 steps, a -64..0 dB range map in 0.5 dB steps,
`OneiosVolumeID` 1), and `oneiosMicAllControls()` gives the Mic both controls (data sources + volume) — also on the
re-publishes of `oneiosSetMicSources`/`oneiosSetMicVolume`, which had replaced the list wholesale. The step iOS sets
lands in `case 2` (`SetControlValue`, control ID 1 on an input device) at the new `oneiosSetMicVolume` (the step
clamped, the gain from the linear `oneios_volume_gain` table, the list refreshed, logged sparsely like the
speaker's) and is applied to the captured periods by `oneiosMicGain` in the mic engine's run loop; at step 128 the
gain is unity, so an iOS that never touches it changes nothing. `VolumeControl`'s read then succeeds (`Device Mic,
hardware volume range: -64 0 [inpt/0]`), the device keeps its controls, and the next VirtualAudio device list should
have a third member with the Mic's input stream.

**Lasting lines:** `DroidVMAudio: mic volume N of 128 (-X.Y dB, gain N of 65536), change N: iOS's input volume,
applied here (the host records at full scale)` (the first 16 changes, then every 64th), and the existing 30 s
`ONEIOS AUDIO: speaker ..., mic running, ... N captured; virtio-snd ... N rx periods, N rx empty` once iOS actually
runs the input.

**Tested:** `cargo test -p oneios-kernel` `staged::audio` 4/4 (the staged fragments asserted on the synthetic source:
the volume control, the all-controls publisher, the setter, the engine's gain call, the `case 2` branch) — **not
booted**. The phone proof: `VolumeControl.cpp:74` for `[inpt/0]` instead of `:79`, `VirtualAudio_Devices (3)`,
`mic running` with captured and rx periods climbing while Voice Memos shows a waveform.


### Late periods: the engines realtime in the guest, their wait without timer slop (fix-audio-late, 2026-11-24; built and prelinked, not booted)

The fault: iOS's audio late. The phone, 2026-11-24 01:17-01:25 (kernel `e79886d9` = main,
`out/session-logs/2026-11-24-mac-gpumem/live.log`):

- the guest: `engine 1474 periods, 123 late`, later `5092 periods, 271 late`, with `virtio-snd ... 0 dropped`;
  `speaker engine: 723 periods, taken late by 1488 us on average (max 55188)`, `751 periods, ... 1364 us ... (max
  28879)`, `3618 periods, ... 1622 us ... (max 98149); the HAL wrote 216..5680 frames ahead ..., 412 periods tight`;
- the host helper: 1 then 5 underruns, its target up to 40 ms and never down again (it comes down only when the worst
  guest period of 20 s was 3 ms inside the lower target), `latency about 40-60 ms; end-to-end 36-49 ms (max 113-141;
  the guest's period late by 0.7-2.3 ms ...; iOS is told 12 ms)`;
- 0051's `kernel_task` line in the windows of the worst lateness: `VM_pageout_scan 14706665` us of CPU in 30 s,
  before it `VM_compressor 3746618`, `VM_compressor 3527132`, `VM_pageout_scan 2081473`, `thread call high #1 815855`;
  `oneios-cpu: ... (all 800%)`: every vCPU busy; xnuhost's `perf: cpuN ... waited for a host CPU 22-31%`.

What the code shows (the cause):

1. **`late` was not the speaker's.** `droidvm_audio_late` counted every engine's period taken over a period (5 ms)
   late, the Actuator's too, while `droidvm_audio_periods` counts the speaker's and the mic's only: `engine 0
   periods, 77 late` at 01:19 were all the Actuator's (1559 periods then), and between 01:21 and 01:23, with the
   speaker stopped, `late` rose 74 on 3310 Actuator periods (2.2 %). So the 8 % was a mix; the speaker's own share was
   not printed.
2. **The engine waited behind the kernel's busy threads.** An engine is a kernel thread (`kernel_thread_start`:
   BASEPRI_KERNEL, 81, fixed). The VM's pageout and compressor threads run at BASEPRI_VM (91), the high thread calls
   and `daemon.deferred-dealloc` above that; on a guest at 800 % with `VM_pageout_scan` at half a vCPU the engine's
   period waited for them (up to 98 ms). [I] Kernel threads also prefer the boot cluster (the Edge clutch's default
   preferred pset, `sched_clutch.c`, with no CLPC to move it): cpu0's E cluster, whose two vCPUs sit on the host's
   busiest cores (`cpu0`/`cpu1` waited 30-31 % for a host CPU, the P vCPUs 22-26 %); which vCPU ran the engine is not
   logged.
3. **Its wait had timer slop.** `clock_delay_until` waits with `TIMEOUT_URGENCY_SYS_NORMAL`; XNU gives a thread at 80
   or above the kernel tier's slop (`timer_call_slop`, `arm_timer.c`: an eighth of the wait, at most 1 ms, up to
   twice that with the user idle level). The engine waits about 5 ms a period: 0.6-1.2 ms late by design, about the
   measured 1.4-1.6 ms average.

The fix (staged `DroidVMAudio.cpp`, `tools/oneios-tool/crates/oneios-kernel/src/staged/audio.rs`, block
"fix-audio-late"; boot-arg `oneios-audio-rt`, default 1, `docs/switches.md`):

- each engine thread (speaker, mic, Actuator) asks at its start `THREAD_TIME_CONSTRAINT_POLICY`: period and
  constraint one period (5 ms), computation 2.5 ms (XNU raises a computation under half the constraint to that). It
  then runs before every non-realtime thread of the guest, its preemption IPIs are immediate, and the realtime spill
  rules (0089) apply. The guest's scheduler only: no host thread is realtime (xnuhost's vCPUs stay SCHED_OTHER; the
  way back's rule holds). XNU's failsafe demotes a realtime thread that runs 1 s without blocking; an engine blocks
  every period;
- its wait is `assert_wait_deadline_with_leeway(..., TIMEOUT_URGENCY_SYS_CRITICAL, deadline, 0)`: no slop;
- `oneios-audio-rt=0`: kernel priority and `clock_delay_until`, exactly as before.

Not done, on purpose: no host thread realtime or at a negative nice (docs/booter.md 2.9); no uclamp for a vCPU that
runs the engine (the engine's work is a copy and a virtio kick, about 0.1 ms; uclamp sets the core's clock, not the
wait for it; a vCPU is pinned to its core). The host's wait for a core (`waited for a host CPU`) is the vCPUs' and is
not changed here.

The lasting lines (logging, no switch):

- `DroidVMAudio: Speaker engine: realtime in the guest (period 5 ms, computation 2.5 ms, constraint 5 ms), its wait
  without timer slop (oneios-audio-rt=1)` once per device at its first start (or `thread_policy_set refused the time
  constraint (0x..): kernel priority, ...` at every refusal);
- the counter line's `late` is the speaker's and the mic's (their `periods`); the Actuator's apart;
- `ONEIOS AUDIO: late periods: speaker N over 1 ms, N over 5 ms, N over 20 ms of N, N written by the HAL only in
  part; Actuator N over 5 ms; engine threads realtime N, refused N (oneios-audio-rt=1)` with the counter line, since
  boot. "Written by the HAL only in part": the HAL's write end was inside the period when the engine took it (iOS's
  I/O thread late, not the engine: then its rest plays as silence). A phone boot with the fix should show the
  speaker's `over 5 ms` near 0, the `speaker engine:` line's average under 0.5 ms and its max far under 28 ms, the
  helper's target back at 10 ms and its `latency about` near 15 ms; if `written by the HAL only in part` grows, the
  HAL's own thread is late and the speaker's safety offset (240 frames) is the next thing to size.

Tested: the archive built against `HOSTED_OUT=wired`'s tree with the change (`oneios-tool kernel gen audio`,
`ONEIOS_AUDIO_OUT` elsewhere: no warning; `thread_policy_set`, `assert_wait_deadline_with_leeway`, `thread_block`
undefined in `DroidVMAudio.late.o`, as the kernel defines them); `cargo test -p oneios-kernel` (the synthetic
source has the three new anchors; the staged source's hash in `golden/staged.sha256`). Then the kernel: built on the laptop with the whole series (`HOSTED_OUT=audiolate ONEIOS_CRYPTO=original`, 686 s, 182 patches, releasable): `xnu.macho` `6d40f8e0`; prelinked to `out/kernel/24A446-audiolate/kernel.kc` `853068df` (`.hashes` `fa7166ba`), audit 0 failures, stubs-check 666 good 0 bad; `kernel/tests/host.sh` 10 of 10.
`runtime/host-tests.sh` (2026-11-24, after the rebase on 904809b): workspace, lint, lint-android, port, links and package pass, boot skipped. Not booted (no qemu boot, owner's rule of 2026-11-24; not on the phone yet).

### No audio at all in v0.1.16: VirtualAudio never started (fix-audio-camera-model, 2026-11-23; built, not on the phone)

The camera's model name of 2026-11-22 (`/product unique-model` "V54AP") made AVFCapture's AVGestalt answer V54's
webcam key in audiomxd; VirtualAudio then built a webcam subport with no DSP list, its precondition failed and it
never started: no Speaker, no volume, no haptics (the Actuator is a VirtualAudio device too). Cause, fix (the name
"OneiOSAP" (now "ONEIOSV54AP") and hosted 0088's link `CMCapture.framework/<name> -> V54`; `camera-model=V54AP` the old name) and the
phone lines: section 7, "The model name stopped all audio". `oneios-tool ioslog health` says in its `audio` line
whether VirtualAudio started (`started 1`) and which precondition failed.

### The guest's signal in the speaker report (2026-11-29)

The helper's `oneios-audio: speaker running|stopped: ...` line ends in `guest PCM peak N/32768 in M frames` (the largest
sample magnitude of the guest's PCM put in the ring since the last report, both channels; -32768 counts as 32768) or
`no guest PCM this interval`. A peak of 0 in frames that came is a silent guest (iOS sent zeros: its route or volume);
a peak above 0 with nothing heard is the host's side (AAudio, the HAL, the route). Ported from
Clysmic590/OneIOS-s25plus `224aba7d` (its S25+ played silence; the line told the two apart). One compare per sample
under the ring's lock, already held for the copy. Host test: `aaudio_helper::pcm_signal_tests`. Not booted.

### Mid-song cutoffs, crackles, and underruns on Safari playback (2026-12-03; host-tested, not yet booted)

Traced from S24 Ultra session logs (`out/session-logs/2026-11-23-mac-s1824/xnuhost-2.log`,
`out/session-logs/2026-12-03/s24u-batch11-all/`, and `out/session-logs/2026-12-03/s24u-batch12-all/`):

1. **Mid-song cutoff #1 — priming deadlock above MMAP `buffer_capacity` (`xnuhost-2.log`).** S24 Ultra MMAP exclusive
   has `buffer_capacity = 3072` frames (64.0 ms) and `burst = 96` frames (2 ms), while `target_max_ms` is 80 ms (3840
   frames). Once underruns raised `target` to 65 ms (3120 frames > 3072 capacity) and set `priming = true`, `writer()`
   waited for `queued >= need` inside AAudio alone — impossible because `queued` can never exceed `buffer_capacity` —
   freezing `played` at `2607360` for 90+ s while `overflows` climbed to 1,268 (`3,651,840` frames dropped).
   - **Fix (`runtime/bridges/audio/aaudio_helper.rs`):** `buffer_fit()` now syncs before reading `buffer_size` /
     `buffer_capacity`; `aaudio_prime_cap()` caps AAudio's priming fill to `buffer_size - burst` on MMAP (full
     `buffer_size` on Legacy mixer), and priming exits once `r.count >= CHUNK && queued >= aaudio_need && (need <=
     aaudio_cap || count + queued >= need)` so any target headroom above 62 ms buffers cleanly in `r.ring`.
2. **Mid-song cutoff #2 — `AAUDIO_ERROR_DISCONNECTED` (`-899`) never reopened (`aaudio_helper.rs`).** On `n < 0` from
   `AAudioStream_write`, `writer()` only logged, slept 50 ms, and retried on the dead stream forever.
   - **Fix:** `Reopen::{FallbackLegacy, Reconnect}` triggers `restart_speaker()` on `AAUDIO_ERROR_DISCONNECTED` or 3
     consecutive write errors, reopening on the current path while preserving `guest_on` and the adapted `target`, and
     escalating to Legacy mixer after 2 disconnects without a read (or any disconnect before the first read on MMAP).
3. **Crackles & runaway slip oscillation (`s24u-batch11-all/xnuhost-safari-video.log`).**
   - Cutting a burst of silent chunks from `r.ring` blindly subtracted `CHUNK` from the slow 1 s EMA `level` (which had
     not absorbed the burst yet), plunging `level` far below actual AAudio fill (39–51 ms) and driving runaway
     `slips_up`/`slips_down` (`+1038/-673`). **Fix:** clamp `level` to `(margin - CHUNK)` and `ring_average` to
     `r.count`, and scale MMAP's downward slip deadband (`1..=5 ms`, `target / 4`).
   - Hard DC-step transitions to/from zero on underruns, partial stop tails, ring overflows, and resume after silence
     produced sharp clicks/crackles. **Fix:** `declick_chunk()` applies a 64-frame (~1.33 ms) micro-ramp only at those
     boundaries while leaving steady-state audio (including +-1..3 frame slip chunks) bit-exact.
4. **Repeated underruns under 700–800% CPU load (`s24u-batch11-all/xnuhost-safari-video.log`).** Guest Speaker periods
   arrived 5–88 ms late (172 periods > 5 ms, 48 > 20 ms of 7,285; 0 AAudio xruns during playback), causing 6 audible
   underruns as `target` crawled +5 ms at a time from 10 ms to 40 ms.
   - **Fix:** `Ring::maybe_proactive_raise()` steps `target` up by +5 ms on MMAP when a real guest stall (`>= 4 ms`
     inter-period gap) drains `ring + queued` within 3 ms of the writer's underrun threshold `low` (with a 100 ms
     cooldown after any raise so back-to-back events do not double-step); `writer()` tightens its condvar wait from 2
     ms to 1 ms when MMAP `queued < low + 3 ms`; `AudioHelper::send()` (`backend.rs`) and `Helper::run()`
     (`aaudio_helper.rs`) avoid per-period heap allocations. S24 Ultra defaults (`target_ms = 5`, new MMAP stream at
     10 ms, `SCHED_OTHER`, `nice = 0`, `uclamp.min = 512`, no realtime host threads) are unchanged.
5. **Batch 12 `owner-hide-vmm` regression (`s24u-batch12-all/`):** adding `audiomxd` to `owner-hide-vmm` prevented
   `HapticServerManager` from initializing `com.apple.audio.hapticd` (552+ `AVHapticClient` XPC timeouts, `haptics
   server up 0`); Batch 11 without `audiomxd` in `owner-hide-vmm` published both Speaker (`pspk`) and Actuator (`pact`)
   and started `hapticd`. Adding `mediaplaybackd` caused Safari's `mediaplaybackd` to select a Buffered AirPlay
   pipeline instead of local Speaker output. Keep `airplayd` in `owner-hide-vmm` (which enables AirPlay discovery) and
   keep `audiomxd` and `mediaplaybackd` out.

Phone proof lines for the next S24 Ultra boot: `oneios-audio: speaker running:` shows `played` advancing continuously
even if `target` reaches 65–80 ms (`0 overflows`, `0 dropped`), no runaway `slips` oscillation (`slips +N/-M` near
zero-drift), any route/server disconnect logs `reopening the speaker stream` and resumes without stopping playback, and
`oneios-tool ioslog health` shows `audio: started 1` and `haptics: server up 1`.

### Safari YouTube Music crackling (fix-audio-crackle, 2026-12-06; host-tested, needs Boot 14 phone boot)

Traced from live S24 Ultra Boot 13 logs (`out/boot13-ytmusic-ioslog.log` and `out/boot13-ytmusic-xnuhost.log`):

1. **Guest #1 — VirtualAudio rejected Safari's 4096-frame buffer and left Speaker at 256 frames (5.33 ms).**
   Safari/WebKit explicitly requested `0.085333 s` (`4096` frames) via `VirtualAudio_Device` (`VirtualAudio_Device.cpp:3585`),
   which `VirtualAudio_Device.cpp:4453` rejected with `EXCEPTION (kAudioHardwareIllegalOperationError)
   [!IsValidIOBufferFrameSize(inIOBufferFrameSize) is true]: "Buffer size isn't valid"` because `oneios_speaker_ring = 1920`
   capped CoreAudio's maximum I/O buffer at `1920 * 0.375 = 720` frames (and even the boot-arg clamp capped at
   `RingFrames = 8192`, max `3072 < 4096`). Instead of clamping, VirtualAudio left Speaker stuck at its **256-frame
   (5.33 ms) default** (`AQMEIO_HAL.cpp:3088 starting IO deviceID=81, frame size is 256`), where `audiomxd`'s 6–16 ms
   hosted wakeup latency caused **110 `HALS_OverloadMessage` safety violations**, **99 `Deadline is prior to Start time`**
   errors, and **54 partial/zeroed HAL writes** (`written by the HAL only in part`, +40 in 20 s of playback).
   - **Fix (`tools/oneios-tool/crates/oneios-kernel/src/staged/audio.rs`):** raise `oneios_speaker_ring` default from
     `1920` to `12000` (`50 x 240` periods = 250 ms; `12000 * 0.375 = 4500`, capped by CoreAudio at `4096`; boot-arg
     `oneios-audio-ring=` configurable `960..16384`). Low-latency callers still get the smaller I/O buffers they
     request (e.g. SpringBoard clicks at `256` frames, Apple Music at `1024`), while Safari/WebKit's `4096`-frame
     media buffer succeeds cleanly. Raise Speaker's `output safety offset` from `240` (5 ms) to `480` frames (10 ms,
     configurable via `oneios-audio-safety=`, clamped `240..4096`) to absorb 5–9 ms HAL wakeup jitter.
2. **Guest #2 — Torn `{sampleTime, hostTime}` zero-timestamp updates triggered `HALS_IORawClock` re-anchors.**
   `oneiosSpeakerPeriod()` and `run()` wrote `s->hostTime`, `dmb ish`, then `s->sampleTime` as two separate stores; a
   vCPU preemption between them let `audiomxd` read `(old sampleTime, new hostTime)` with unchanged `seed`, triggering
   3 `HALS_IORawClock::Update: Re-anchoring IO timeline. Sample time is not consecutive, host time is consecutive.`
   (`clockResetReason: TimeStampOutOfLine`) events.
   - **Fix (`staged/audio.rs`):** `oneiosPublishZeroStamp()` publishes `{sampleTime, hostTime}` in `EngineStatus` with
     one 16-byte ARM64 `stp` (`dmb ish; stp %0, %1, [%2]; dmb ish`) on Speaker, Mic, and Actuator.
3. **Host — Legacy mixer underrun silence-blast, missing proactive raise / jitter-gated decay, silence-cut clicks,
   and startup pull-transient `slips_up +200` (`runtime/bridges/audio/aaudio_helper.rs`).**
   In Boot 13, S24 Ultra fell back to the Legacy AudioFlinger mixer (`burst 1600`, `server pulls 960 frames every
   20.0 ms`) and logged `4 underruns`, `slips +200/-1547`, `7680 frames of silence cut`, and `ring 0..80 ms`:
   - On a mid-stream underrun while `guest_on == true`, `writer()` re-entered full priming and immediately blasted
     `aaudio_need - queued` (~40–50 ms) of silence into AAudio in <1 ms, turning a brief guest stall into a 50 ms
     dropout hole and forcing the arriving guest burst into an 80 ms ring spike and `-973` frames of +1.25% `slips_down`.
     **Fix:** `Ring::starved` paces minimal 5 ms (`CHUNK`) silence chunks keeping `low + CHUNK` ahead of the next pull
     (preventing AudioFlinger/DSP xruns) without blasting 45 ms of silence, and resumes real guest audio immediately.
   - Active Legacy mixer target decay previously ignored `window_late_max`. **Fix:** gate active Legacy target decay
     on `window_late_max + 3 ms < lowered` (while idle linger still decays back to the 20 ms floor), and keep MMAP
     proactive near-miss raises disabled during `starved` recovery.
   - Cutting a silent chunk between live audio now sets `r.discontinuity = true` so `declick_chunk()` crossfades instead
     of emitting a step click, and an 80 ms (16-chunk) running-mean settle window after `level` resets suppresses the
     startup pull-transient `slips_up +200` burst.

**Tested (host):** `cargo test --manifest-path tools/oneios-tool/Cargo.toml -p oneios-kernel` (39/39 unit + 19/19 golden
including real pinned `DroidVMAudio.cpp` and `staged.sha256` `868cfbae...`), `cargo test --manifest-path runtime/Cargo.toml
-p onebridges --lib audio::` (unit + full `test_audio_helper`), `kernel/tests/host.sh` (30/30), `.github/scripts/check-invariants.sh`.
**Boot 14 phone proof lines:** `DroidVMAudio: speaker: ring 12000 frames (iOS's I/O buffer at most 4096), safety offset 480`,
no `VirtualAudio_Device.cpp:4453 ... "Buffer size isn't valid"`, `AQMEIO_HAL.cpp:3088 starting IO deviceID=81, frame size is 4096`
(not `256`) during Safari YouTube Music, `HALS_OverloadMessage` and `HALS_IORawClock::Update` near 0, `written by the HAL
only in part` near 0, and `oneios-audio: speaker running:` with `0` (or minimal) underruns and no runaway `slips` or 80 ms
ring spikes.

### End-to-end microphone capture (fix-mic-capture, 2026-12-06; host-tested, needs Boot 15 phone boot)

Traced from S24 Ultra Boot 13 logs (`out/boot13-camera-ioslog.log` and `out/boot13-latest-xnuhost.log`) and full
end-to-end audit of `staged/audio.rs` -> `virtio_snd.rs` -> `oneios-audio`:

1. **Guest #1 — `Mic` had a nested `OSArray` inside `controls` and was dropped by CoreAudio.**
   In Boot 13, `audiomxd` logged `VolumeControl.cpp:79 Device Mic does not support hardware volume range property [inpt/0]`
   and `VirtualAudio_Devices (2)` listed only Speaker and Actuator (`Mic` missing). In `staged/audio.rs`,
   `oneiosMicAllControls()` called `list->setObject(v)` where `v` was the `OSArray*` returned by
   `oneiosMicVolumeControl()`, producing `[dsrc_dict, [vlme_dict]]` instead of a flat array of `OSDictionary*` controls.
   - **Fix (`tools/oneios-tool/crates/oneios-kernel/src/staged/audio.rs`):** iterate `v` and append each control
     dictionary directly into `list`.
2. **Guest #2 — `Mic` ring (8192) wasn't a multiple of 240 and capped client buffers below 4096.**
   - **Fix (`staged/audio.rs`):** raise `oneios_mic_ring` to `12000` frames (`50 x 240` = 250 ms; boot-arg
     `oneios-audio-mic-ring=` `960..16384`) and `oneios_mic_safety` to `480` frames (10 ms; boot-arg
     `oneios-audio-mic-safety=` `240..4096`), matching Speaker and using the atomic `stp` zero-timestamp path.
3. **Host #1 — AAudio mic preset & mono fallback, short-read chopping, disconnect hang, and 200 ms Speaker stall on stop.**
   - `open_mic()` (`runtime/bridges/audio/aaudio_helper.rs`, `oneios_audio.rs`) now tries `(ch, VOICE_RECOGNITION)` ->
     `GENERIC` -> `UNPROCESSED` -> `CAMCORDER`, and if mono is rejected falls back to stereo `(2)` and averages L+R down
     to mono in `reader()`.
   - `reader()` now accumulates short AAudio reads into a full 240-frame stack buffer before sending `AU_PCM` (zero
     per-period heap allocations, zero chopped/zero-padded gaps) and logs `mic PCM peak N/32768 in M frames`.
   - On `AAUDIO_ERROR_DISCONNECTED` (or 3 consecutive read errors), `reader()` flags `in_reopen` and `Helper::run()`
     restarts the mic (bounded to 3 reconnects without a read; 100 ms poll timeout while mic is active).
   - `stop_dir(false)` calls `request_stop()` before joining `in_thread` so stopping the mic unblocks `read()` without
     stalling the Speaker receive loop for 200 ms.
   - `AudioHelper::start(false, ...)` (`runtime/bridges/audio/backend.rs`) logs non-zero `AU_STATE` errors before
     flushing stale packets.
4. **Host #2 — `virtio_snd.rs` capture zero-padding and `EPIPE` handling.**
   - `capture()` (`runtime/bridges/devices/virtio_snd.rs`) accumulates partial backend reads to a full 240-frame period
     instead of zero-padding gaps, exits cleanly on `-libc::EPIPE`, and removes the redundant 5 ms sleep on `got == 0`.

**Tested (host):** `cargo test --manifest-path tools/oneios-tool/Cargo.toml -p oneios-kernel` (39/39 unit + 19/19 golden,
`staged.sha256` `25a4f2c9...`), `cargo test --manifest-path runtime/Cargo.toml -p onebridges --lib -- audio:: devices::virtio_snd`
(including `mic_open_preset_and_stereo_fallback`, `mic_short_reads_accumulate_and_reconnects_on_disconnect`, and
`capture_accumulates_partial_reads_without_zero_padding_and_exits_on_epipe`).
**Boot 15 phone proof lines:** `DroidVMAudio: mic: ring 12000 frames (iOS's I/O buffer at most 4096), safety offset 480`,
no `VolumeControl.cpp:79 Device Mic does not support hardware volume range property`, `VirtualAudio_Devices (3)` (Speaker,
Mic, Actuator), and during Voice Memos / Camera recording `oneios-audio: mic open: ...`, `mic running: ... mic PCM peak N/32768`
with nonzero peak and `virtio-snd: ... rx +N` advancing cleanly.

### The microphone's open off the helper's main loop, no lost STOP (fix-mic-open-thread, 2026-12-06; host-tested, not booted)

**What Boot 15b showed** (S24 Ultra, runtime f0199e94-era, kernel with fix-mic-capture; the session's `xnuhost.log`):
the Mic was published and adopted, Voice Memos recorded, and the recording was silent.
- The guest started the Mic at 140723.24 (`DroidVMAudio: Mic engine: realtime ...`). `oneios-audio: microphone open: 48000 Hz,
  1 channel(s) ... preset voice recognition` came about 5 s later. AAudio's input open (with system_server stopped in a session,
  a binder lookup that waits for its timeout is a guess) ran on the helper's **only** loop, so for 5 s nothing read
  xnuhost's packets: `oneios-audio: speaker running: 0.7 s, 41040 frames in, 1440 played, 1 underruns, 11 overflows (31680
  frames dropped)`.
- The guest's Mic ran about 8 s and got nothing: `virtio-snd 2420 tx periods, ... 0 rx periods, 1615 rx empty, 1 error`.
  At the guest's STOP xnuhost gave its 16 receive buffers back (`virtio: 60 s: ... snd#0 ... q3 +16`), but its `AU_STOP`
  went out with `MSG_DONTWAIT` into a full socket and was lost without a line.
- The helper then kept the microphone on for the rest of the session (4500 s), every period lost:
  `oneios-audio: microphone running: 70.1 s, 3361200 frames, 308 periods sent, 13697 lost (xnuhost behind) ...; mic PCM
  peak 1754/32768`. The microphone itself recorded sound (peaks up to 25942/32768). xnuhost read none of the 308 periods
  the helper sent; why is not proven yet (see the capture line below).

**Fix:**
- `runtime/bridges/audio/aaudio_helper.rs`: the guest's START of the microphone (`start_mic`) opens and starts the AAudio
  stream on the `audio-reader` thread (`mic_thread`), never on the main loop, which goes on with the speaker and with
  xnuhost's next START/STOP. A number (`in_gen`) moves on every START and STOP of the input. The open thread puts its
  stream in place only if the number is still its own; after a STOP that came during the open, it stops and closes the
  stream when AAudio returns. New lines: `oneios-audio: microphone: opened and started in N ms` (`(on its own thread: ...)`
  when it took 1 s or more), `... after the guest's STOP: closed`, `microphone: no stream after N ms`, and
  `microphone stopped while it opened: closed when AAudio's open returns`.
- `runtime/bridges/audio/backend.rs`: START, STOP and PROBE go through `send_control`. When the socket is full it waits up
  to 50 ms (`CONTROL_WAIT_MS`, `poll(POLLOUT)`) for the helper to read. If it is still full, it logs `audio: helper: STOP of
  the microphone lost: its socket stayed full 50 ms (the helper is not reading)` instead of dropping the packet without a
  line. Speaker periods are still dropped without waiting: a vCPU never blocks on a period.
- `runtime/bridges/devices/virtio_snd.rs`: one lasting line per recording when the capture thread ends: `virtio-snd:
  microphone capture ended (the guest stopped it | the helper closed its socket | the device is gone) after N s: N periods
  to the guest, N with no free buffer, N reads from the helper`. A capture thread that failed to spawn was ignored before;
  now it is logged (`virtio-snd: microphone: no capture thread: ...`) and START answers an I/O error. A capture thread that
  had ended by itself (the helper closed its socket) was kept as if it still ran, so no later recording got a capture
  thread; START now starts a new one.

**Tested (host):** `cargo test --manifest-path runtime/Cargo.toml -p onebridges --lib -- audio:: devices::virtio_snd`:
new `mic_slow_open_does_not_block_and_stop_during_open_closes` (a 0.6 s fake AAudio input open: the speaker starts at
once, a STOP during the open closes the stream when the open returns, and without a STOP the periods arrive),
`control_packets_wait_for_room_in_a_full_socket`, and `helper_capture_reaches_the_guest_and_stop_reaches_the_helper` (the
real `AudioHelper` over a socket pair with a fake helper, in the guest's order: SET_PARAMS, PREPARE, 16 receive buffers,
START, 40 periods, STOP, and the helper gets `AU_STOP`). `cargo clippy -p onebridges --all-targets -- -D warnings` is clean.

**Phone proof lines (not booted; stage the runtime's `bin/xnuhost` and `bin/oneios-audio`):** during a Voice Memos
recording, `oneios-audio: microphone: opened and started in N ms`, then `microphone running: ... N periods sent, 0 lost`
with `sent` going up; the guest's `ONEIOS AUDIO: ... N captured; virtio-snd ... N rx periods` above 0 and `0 errors`. No
`speaker running: ... overflows` at the start of the recording. After the recording stops: `oneios-audio: microphone
stopped: ...` and `virtio-snd: microphone capture ended (the guest stopped it) after N s: N periods to the guest`. If the
guest still gets 0 periods, the capture line's `reads from the helper` and `no free buffer` counts say which side to fix.

### iKernel: no microphone at all (fix-ikernel-mic, 2026-12-18; host-tested, not booted)

**The fault (every iKernel boot, the S24 Ultra included):** iOS had no input device. The native
`iDroidAudio.driver` (iDroid `guest/audio/idroid_audio.c`; at the 225b97ce pin its speaker stream is Float32, which the guest
patch keeps at the 16-bit PCM our host plays) opens
`/dev/idroid-mic-pcm` and `/dev/idroid-mic-demand` once, at its `Initialize`, and publishes its `DigitalMic` input only
when both open (`mic_available()`). Upstream's C++ kernel maps them onto two FIFOs beside the root
(`kernel/bsd.cpp` `open_microphone`), which iDroid's Android app makes and feeds (`MicLink.java`). The Rust iKernel
port had neither the two device nodes nor a host side, so the opens failed, the driver published Speaker and
Actuator only, and Voice Memos, dictation, Camera video and every recording app found no microphone.

**Fix (one capture path for every runtime):**
- `runtime/ikernel/src/bsd.rs` `open_microphone`: the port of upstream's. `/dev/idroid-mic-pcm` (read-only) and
  `/dev/idroid-mic-demand` (read-write) open `mic-pcm.fifo` and `mic-demand.fifo` beside `ikernel-root`, only for
  `audiomxd` on an iPhone identity, non-blocking, and only when the FIFO is ours, 0600 and has one link.
- `runtime/xnuhost/src/ikernel_host/mic_link.rs` (started with the device readers, before ikernel): makes the two FIFOs,
  waits on the demand FIFO with no timer, starts the capture at iOS's first request and stops it 200 ms after the last.
  Its own `bin/oneios-audio` process prepares one shared AudioRecord through the NDK
  (`VOICE_RECOGNITION`, 48 kHz mono PCM16). The speaker and microphone helpers never
  wait on one another. Each 5 ms period goes into the FIFO
  at once: mono doubled to stereo S16LE, iDroid's -18 dB headroom (the guest applies its own input gain;
  `ONEIOS_IKERNEL_MIC_HEADROOM_DB` changes it), a 1 ms fade-in, and 10 ms of silence ahead of a recording's first period.
- Latency is bounded, not left to grow: the FIFO never holds more than two of iOS's input cycles (measured from the
  request rate, 10..100 ms). When iOS reads late, the oldest frames are read away first; every write and every read is
  whole frames, so the stream stays aligned. A late reader costs dropped frames, never delay.
- On by default; `ONEIOS_IKERNEL_MIC=0` is the rollback (no FIFOs: iOS then has no input, as before).

**Lasting lines:** `ikernel: mic: on: mic-pcm.fifo and mic-demand.fifo in DIR (headroom 18 dB)`,
`ikernel: mic: iOS started recording: capture asked in N ms`, and at the end of each recording
`ikernel: mic: recording ended after N s: N frames to iOS, N read away (latency bound N frames, iOS cycle N frames),
N lost to a full FIFO, N empty helper reads`, beside the helper's own `oneios-audio: microphone: opened and started in
N ms` and `microphone running: ... N periods sent, 0 lost`.

**Tested (host):** `cargo test -p xnuhost --lib -- ikernel_host::mic_link`: the FIFOs are made private and a regular
file in their place is refused; mono becomes stereo with the lead, the fade and the headroom; a reader that stops for
1 s leaves at most the bound queued, frame-aligned, newest last. Real FIFO tests with a
fake backend cover an immediate first request during startup, idle preparation without
capture, a second short recording on the same helper, stale sample removal, a failed
start, read or stop, replacement of a dead helper, cancellation and shutdown cleanup.

**Phone proof (not booted; stage `bin/ikernel` and `bin/xnuhost`, no guest rebuild):** `ikernel: mic: on: ...` at the
start; in iOS's log, audiomxd lists the `DigitalMic` device; while Voice Memos records, `ikernel: mic: iOS started
recording` and the helper's `microphone running: ... 0 lost`, a waveform in Voice Memos and a recording that plays
back; after it, `recording ended ... iOS cycle N frames` with `read away` small next to `frames to iOS`. If the helper
gets no sound while system_server is stopped (takeover), its `mic PCM peak` line says so ([U] the record app-op for
uid 0, section 6 "Missing, unknown").

**Update (issue #444; host-tested, not booted):** `Bridge::start_devices()` previously called `MicLink::start()` twice
and stored the second instance over the first; dropping the first instance unlinked the shared `mic-pcm.fifo` and
`mic-demand.fifo` files right after the second instance created them, leaving the driver without
its FIFOs. `Bridge::start_devices()` now starts `MicLink` once (and stops any prior instance before
creating a replacement), and `MicLink::stop()` only unlinks the FIFOs when it actually stops a running worker thread.

**Microphone device opens ([#453](https://github.com/akshaynexus/OneiOS/issues/453), [#460](https://github.com/akshaynexus/OneiOS/issues/460), host-tested, not booted).** The Fold5 and S25 Ultra logs on 0.1.108 show `audiomxd: pcm REFUSED` with errno 13. Duplicate dispatch entries passed Darwin `O_NONBLOCK` (0x4) to a Linux flag check before opening either FIFO. Both devices now use the translated flags. Only iPhone `/usr/libexec/audiomxd` can open the private, single-link, owner-only FIFOs. Verify `audiomxd: pcm opened` and `audiomxd: demand opened` after staging the updated iKernel, then check recorded audio.

**Short native recordings** ([S24 Ultra](https://github.com/akshaynexus/OneiOS/issues/467),
[S26 Ultra](https://github.com/akshaynexus/OneiOS/issues/468), host-tested only).
On 0.1.110 both FIFOs opened. The S24 Ultra requested input five times for
0.3–2.4 seconds. The Android input opens completed after 5,017–5,194 ms.
All five recordings ended with zero frames. The owner still reported a silent
microphone after 0.1.111 introduced an exclusive input attempt.

Native input now uses [one AudioRecord route](../drivers/audio/README.md#native-ikernel-recording-on-the-s24-and-s26-ultra).
The helper can open it during boot without starting the microphone. In a host
replay with a simulated 5,194 ms open, the first 240 samples arrived about
5.5 ms after START on both recordings. This tests preparation and reuse.
It does not measure the physical microphone or Android's start latency.

Stage `bin/xnuhost` and `bin/oneios-audio` together. Check for
`shared AudioRecord prepared, capture stopped` before recording, then
`sharing shared, mmap 0`, `opened and started in N ms`, a nonzero `mic PCM peak`
while speaking and positive `frames to iOS`. Check audible playback of two
short Voice Memos, Camera video sound and silence between recordings.

The same reports also show `cameracaptured` crashing in the Audio Remix path
through SoundAnalysis and BNNS streaming setup. V54 preparation previously
copied the iPhone microphone's cinematic array support to the duplicated mono
bridge. The native profile now describes that input without requesting the
unsupported graph. Stereo and the firmware recording presets remain available.
After the update, let `phone ikernel prepare-v54` refresh the profile and check
for uninterrupted Voice Memos and rear video capture with sound and no new
`cameracaptured` fault. The profile change is host-tested only.

### iKernel: VirtualAudio's sources are refused (fix-ikernel-mic-sources, 2026-12-19; host-tested, not booted)

**What VirtualAudio does** (read in 24B156's `VirtualAudio.plugin`): for a recording route it reads the device's
current data sources (`['ssrc', 'inpt', 0]`). If they are not the list it wants, it writes its list and waits for the
change.

**The fault:** the native driver's `DigitalMic` took exactly one source, with ID 1, and refused every other write. It sent
no change notice. Upstream's driver does not let the source be set at all. The hosted kernel's Mic takes any list, has the
sources `'mc01'..'mc04'`, and Voice Memos started it on this same iPhone18,2 identity ("Microphone input data source
control" above). That this refusal is what stops Voice Memos on 0.1.99 is inferred: no audiomxd log has shown it yet.

**Fix:** `build_ikernel_guest.rs` `patch_audio_mic` gives `DigitalMic` the hosted Mic's four sources (Bottom, Front, Back,
Bottom 2). It takes any list, reports it back, and tells the HAL about the change. All of them are the one capture.
The device's UID is not a cause: VirtualAudio makes the same device class for `DigitalMic` and `Mic`.

**Lasting line** (iOS's log): `DigitalMic: N data source(s) selected, first 'ID'`.

**Tested (host):** `cargo test -p oneios-tool build_ikernel_guest` (lists, foreign IDs, more than four), and the arm64e
driver compiled. **Phone proof (not booted; needs the new guest kit):** `ikernel: mic: iOS started recording` in Voice
Memos and with Siri, and a recording that plays back.

### iKernel: the microphone is there but iOS never records (fix-ikernel-mic-route, 2026-12-19; booted, not fixed)

**Phone result (S24 Ultra, runtime 0.1.99, 2026-12-19, reported by the owner, no log yet):** not fixed. Voice Memos
still starts and stops at once. Siri no longer exits, but hears nothing. Cause 1 below was an inference and is not the
cause: the same driver without the volume control records in Voice Memos on 24B156 upstream (iDroid #609).

**The fault** (S24 Ultra, runtime 0.1.97, [#415](https://github.com/akshaynexus/OneiOS/issues/415)): the session has
`ikernel: mic: on: ...` and Siri opens, but there is no `ikernel: mic: iOS started recording` line. iOS never ran the
input. Voice Memos starts and stops at once, and Siri and dictation hear nothing. Two causes:

1. `DigitalMic` had a data source but no input volume control. VirtualAudio reads the input scope's volume range when a
   device appears and deletes the controls of one without (`VolumeControl.cpp:79`, the same fault as the hosted
   kernel's "The Mic's input volume control" above, where adding the range made the Mic's IO start). That iKernel's
   device is refused for the same reason is inferred from the same symptom: the report has no audiomxd log.
2. `com.apple.corespeechd` was disabled in the iKernel launchd policy. Siri and dictation record through it.
   Upstream restored it in iDroid #3001.

**Fix:**
- `build_ikernel_guest.rs` `patch_audio_mic`: `DigitalMic` gets a settable `'vlme'` control on the input scope
  (-64..0 dB, 0 dB by default, applied to the samples) and its data source can be set.
- `oneios-fwprep` `launchd.rs`: `corespeechd` starts on demand, and so do the services the newer Siri asks for:
  `sirittsd`, `siriappintentsd`, `siriknowledged`, `generativeexperiencesd`, `modelcatalogd` and `modelmanagerd`. They
  already run on the hosted kernel on this phone. Existing installs get them on the next switch after the update. A
  choice made with `launchctl` afterwards is kept. `aned` stays off: there is no Neural Engine, so Siri's on-device
  models are not expected to run.

**Lasting lines:** `ikernel: mic: audiomxd: pcm|demand opened` or `REFUSED: iOS has no microphone (errno N)`; in iOS's
log `DigitalMic: published` and `DigitalMic: input volume N (N dB)`.

**Tested (host):** `cargo test -p oneios-fwprep` (the upgrade from every older policy, for each service), `cargo test -p
oneios-tool build_ikernel_guest` (the control, the conversions, unity gain at 0 dB), and the arm64e driver compiled.
**Phone proof (not booted):** both `opened` lines, `ikernel: mic: iOS started recording` in Voice Memos and with Siri,
and a Voice Memos recording that plays back.

### Takeover speaker: AAudio NO_SERVICE, periods rejected (issue #551; host-tested only, not phone-booted)

**What the logs show** (#517 report 91 Nubia, #486 report 73, #503 report 82, #524 report 93; Android 13, 14, 16 and
17, not the S928B, Pixel 9 Pro or A27, which show 0 rejected). After `ikernel: audio: first PCM` the helper's
speaker open did not return: `ikernel: audio: speaker packet rejected (errno 11)` came 2.3 s later, and the link
ended with `110528 frames queued, 1258816 rejected` (report 91, 134 s with no `open speaker` line at all). Where the
open did return, it was `oneios-audio: open speaker: AAUDIO_ERROR_NO_SERVICE` about 30 s later (report 73), or
`start speaker: AAUDIO_ERROR_DISCONNECTED` on MMAP and then `NO_SERVICE` on the mixer track (report 82). The
microphone's prepare in the same sessions: `open microphone: AAUDIO_ERROR_NO_SERVICE` after 6-16 s. The cause in the
code: `start_dir` opened the speaker on the helper's only receive loop, so for as long as AAudio waited nothing read
xnuhost's periods, the socket filled and xnuhost's `write_native_with_gain` got `EAGAIN` for every period. After the
failure, nothing opened the speaker again (xnuhost sends its native START once). That audioserver had not registered
`media.audio_policy` / `media.aaudio` while system_server was stopped is a guess; the new startup line below says.

**Fix (`runtime/bridges/audio/aaudio_helper.rs`, `oneios_audio.rs`, `backend.rs`;
`runtime/xnuhost/src/ikernel_host/devices.rs`).**
- The helper's `ready:` line is followed by `oneios-audio: audio services: media.audio_flinger registered|missing,
  media.audio_policy ..., media.aaudio ... (system_server running|stopped)`. It is a
  `AServiceManager_checkService` look (libbinder_ndk, looked up at run time; it never waits), once at the start and
  at each retry. Without the symbol it says `not known` and the helper behaves as before.
- The speaker's open runs on its own `audio-open` thread. The receive loop waits for it up to
  `ONEIOS_AUDIO_OPEN_WAIT_MS` (default 500 ms, 0-5000). A normal open returns within that and the stream is in place
  as before. A longer one: `speaker: AAudio's open has not returned in N ms: the receive loop goes on ...`; the loop
  keeps reading xnuhost, keeps the newest 250 ms of periods in the ring for the stream and takes the stream when the
  open returns (`speaker: opened off the receive loop in N ms`). A START or STOP meanwhile moves a number; an open
  that returns for an old number is closed, or kept when the same stream is wanted again.
- An open that fails with `AAUDIO_ERROR_NO_SERVICE`, `DISCONNECTED` or `TIMEOUT` is tried again: 0.5 s, doubling to
  at most 30 s, and only once `media.audio_flinger` and `media.audio_policy` are registered (a look every 1 s until
  then, no AAudio call that would wait again). Lines: `speaker: open failed (...): tried again in N s ...`,
  `speaker: waiting for the audio services before the next open (...)`, `speaker: opening again after N failed
  open(s)`. A guest STOP drops a waiting retry; the next START starts over. Other failures are given up as before.
- With `media.aaudio` known missing, the speaker skips MMAP (`(media.aaudio not registered)` in its `speaker open`
  line): AAudio's MMAP open would only wait for it, then fall back to the same mixer track.
- Periods that find no stream are counted, not logged one by one: `speaker: no stream (its open is pending|failed)`
  at the first, then `speaker: no stream: N frames dropped in N ms (N in all, last open result N)` at most every
  10 s and when a stream is there again. xnuhost does the same (`RejectTally`): the first `ikernel: audio: speaker
  packet rejected (errno N)` as before, then `ikernel: audio: N speaker frames in N packets rejected in N ms (errno
  N, N in all)` at most every 10 s and once when packets are taken again. `audio link ended: ... rejected` is
  unchanged.
- The microphone's linger (`ONEIOS_AUDIO_MIC_LINGER_S`) and its own open thread are unchanged.

**Tested (host):** `cargo test --locked -p onebridges --lib audio::` (the new
`a_blocked_speaker_open_keeps_the_loop_reading_and_retries_once_the_services_appear`,
`a_slow_open_is_taken_when_it_returns_and_a_final_failure_only_counts_periods`,
`open_retry_backs_off_and_waits_for_the_audio_services`, `reject_tally_logs_the_first_then_one_summary_per_window`)
and `cargo test --locked -p xnuhost --lib audio`. **Phone proof (not booted; stage `bin/oneios-audio` and
`bin/xnuhost`):** on an affected takeover host, the `audio services:` line; with services missing, `waiting for the
audio services` then `opening again` and `speaker open:` once they appear; `audio link ended` with few or no
rejected frames. On the S24 Ultra the speaker's lines should be unchanged (its open returns within 500 ms).

### iKernel Voice Memos stops immediately on 24C69

On the Galaxy S24 Ultra (SM-S928B, 2026-12-30), Voice Memos still reported
`CaptureSessionRecorderError Code=5` less than a second after the recording UI started.
The V54 `DigitalMic` input duplicates one 48 kHz channel to stereo. It cannot provide
the four microphones required for first-order ambisonics. Firmware preparation disables
`cinematicAudioCaptureSupported` in `V54/AVCaptureSession.plist` to keep that audio
graph from crashing `cameracaptured`. Removing `/product/supports-spatial-audio-capture`
and invalidating the MobileGestalt cache alone left Voice Memos selecting spatial capture.

For `/Applications/VoiceMemos.app/VoiceMemos` on `iPhone18,2` build `24C69` only, the
[iKernel loader](../runtime/ikernel/src/loader.rs) makes both calls to
`_RCSpatialAudioCaptureIsAvailable` report false so the app can use standard capture.
It checks the SHA-256 of both five-instruction sequences at the preference and session
setup calls (`0x8918c` and `0x89b58`) before changing either call in the private mapping.
The installed executable, other apps and spatial playback stay unchanged.

**Host-tested, not booted.** `runtime/ikernel/test-host.sh --bin ikernel -- voice_memos_spatial_capture sanitize_audio_capture`
checks the app, model and build. It verifies that only the two calls change and that
truncated, modified or already patched sequences stay untouched.
The same tests passed with `ONEIOS_TEST_VOICEMEMOS_24C69` set to a local copy of the stock executable.
Stage the updated `bin/ikernel` and look for `ikernel: audio: VoiceMemos spatial capture unavailable (24C69)`,
`ikernel: mic: iOS started recording` and a positive `frames to iOS` count. Verify that a short
memo saves and plays back audibly without `CaptureSessionRecorderError Code=5`.

### Missing, unknown

- **Confirmed broken in Batch 12 (2026-12-03):** do NOT add `audiomxd` or `mediaplaybackd` to `owner-hide-vmm`
  (keep only `wifip2pd,cameracaptured,airplayd`) — hiding VMM from `audiomxd` breaks `HapticServerManager` / `hapticd`
  startup and hiding VMM from `mediaplaybackd` breaks local Speaker routing, while VirtualAudio already publishes
  Speaker (`pspk`) and Actuator (`pact`) without them. Still not verified in a clean session: the
  kernel's self-test tone, the lock click with the power key ([U] iOS's ringer state: the buttons' Ring Enable bit is 0,
  which may mean silent, so UI sounds may be muted), and the microphone in a session.
- Playback from uid 0 with system_server gone works (above). [U] Recording in a session: whether the record app-op
  silences uid 0 without system_server (AppOpsManager is a system_server service) is not measured yet.
- [U] Whether VirtualAudio of iPhone18,2 builds its speaker route on "Speaker" and "Mic" (UniXNU-droidvm's iPad
  UIDs). iOSPlus10's iOS 16 iPhone needed "Speaker" with a silent stereo input and "Hawking"; the UIDs are boot
  arguments now, a third device would be a change of the staged source.
- Volume (corrected 2026-11-22): iOS 27's speaker route wants hardware volume, not software volume; the Speaker's
  volume control and the host stream at full scale: "Volume" above.
- Latency: 131-142 ms on the phone before 2026-11-13, 105-123 ms (host side) in the 8644ae9 session; since
  2026-11-15 MMAP exclusive and the smaller speaker ring ("Latency end to end" above): [U] what the phone's HAL gives
  and the real figures, until the phone runs it. A FAST track needs a callback's realtime thread (not done).
- Routing: One UI's audio policy's default for a media stream (speaker; a wired or Bluetooth headset if connected
  [U]). The earpiece needs a voice-communication stream or AAudio's device id of the earpiece port: not done. Calls
  are out of scope (no baseband in the guest).
- The Actuator device (Core Haptics taps, section 5) is an IOAudio2Device of the same archive, but its periods go to
  the haptics bridge, not to virtio-snd and this helper.

## Native microphone kept running after STOP (#483 report 71, #484 report 72; host-tested only, not phone-booted)

**What the 0.1.114 logs show.** Fold5 (report 72), front video: `ikernel: mic: iOS started recording` at
132244.262, `microphone open: ... AudioRecord, preset voice recognition` printed at once (the prepared stream), then
`opened and started in 5020 ms`. The second clip ended after 3.9 s with `0 frames to iOS`, and the start returned later
(`opened and started in 5011 ms, after the guest's STOP: closed`). S26 Ultra (report 71): `opened and started in
5033 ms`, then a 1.5 s recording with `0 frames to iOS`. The prepared open was instant on both phones. The 5 s is in
`requestStart`, paid at every recording. The cause inside Android, with system_server stopped, is not proven. No
logcat of a recording exists.

**Fix (`runtime/bridges/audio/aaudio_helper.rs`).** A native `AU_STOP` keeps the started AudioRecord running for
`ONEIOS_AUDIO_MIC_LINGER_S` (default 60 s, the same as the speaker's linger; `0` goes back to stop-and-park. It is read from xnuhost's environment, which the helper inherits; there is no `xnuhost.conf` key). The reader
keeps reading at the hardware's pace and drops the periods. A START within the window turns sending back on with
the new recording's number: no open, no `requestStart`. A `requestStart` that returns after the guest's STOP (the
Fold5's 3.9 s clip) is kept running the same way, instead of stopped and paying 5 s again. The window is checked on
every pass of the receive loop, so a playing speaker cannot keep it open. When it ends, the stream is stopped and
parked as before. A disconnected lingering stream is closed, not reopened, and the way back closes it. The first
recording of a session still waits for Android's start. The mic stays on for at most 60 s after a recording.

**Lines:** `oneios-audio: microphone stopped by the guest: ...`, `microphone: kept running for up to N s for the next
START`, `microphone: started on the running stream in 0 ms (it ran N s since the last STOP: no open, no
requestStart)`, `microphone: opened and started in N ms (...), after the guest's STOP: kept running for up to N s`,
and `microphone: kept running N s after the guest's STOP with no START: stopped and parked for reuse`.

**Tested (host):** `cargo test --locked -p onebridges --lib audio::test_audio_helper::mic_`. New tests cover three
cases. Three STOP/START cycles keep `in_opens == 1` and `requestStart == 1`, with no PCM sent while the stream
lingers and the first period under 300 ms after START. A 1 s linger ends while the speaker sends a period every 5 ms,
and the input is parked, not closed. A STOP during a gated `requestStart` leaves the started stream running for the
next START. Earlier mic tests run with `ONEIOS_AUDIO_MIC_LINGER_S=0`, the old behaviour.

**Phone proof (not booted; stage `bin/oneios-audio`):** record two front or rear videos about 10-40 s apart, or two
Voice Memos. The second one shows `started on the running stream in 0 ms` and positive `frames to iOS` from its first
second.

**Not fixed here (needs an iOS log, `oneios-tool phone pull-log`):** Voice Memos stopping before it records
(Fold5 and S26 Ultra; no `iOS started recording` line, the same as the open S24 Ultra case in "the microphone is
there but iOS never records"); the S26 Ultra Magnifier crash (no guest fault for it in the xnuhost log). Rear video
recording is covered by the camera preset fallback in #541 and the S26 rear viewfinder routing in #537.
