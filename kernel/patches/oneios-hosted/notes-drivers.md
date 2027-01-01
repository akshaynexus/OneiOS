# Interrupts, drivers and memory

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

- [0003-smp-timer-irq.patch (fable-smp, 2026-11-10)](#0003-smp-timer-irqpatch-fable-smp-2026-11-10)
- [0022-keystore.patch and keystore/ (q5-keystore, 2026-11-11)](#0022-keystorepatch-and-keystore-q5-keystore-2026-11-11)
- [0024-gpu-pool.patch and Metal's kernel side in gpu/ (native-adreno, 2026-11-11)](#0024-gpu-poolpatch-and-metals-kernel-side-in-gpu-native-adreno-2026-11-11)
- [hid/: touch, buttons and the light sensor's HID device (fable-hid, 2026-11-11)](#hid-touch-buttons-and-the-light-sensors-hid-device-fable-hid-2026-11-11)
- [audio/: the speaker and the microphone (audio, 2026-11-12)](#audio-the-speaker-and-the-microphone-audio-2026-11-12)
- [codec/: the video encoder (hevc-encoder, hevc-guest, 2026-11-15)](#codec-the-video-encoder-hevc-encoder-hevc-guest-2026-11-15)
- [0052-rt-computation-held.patch (media, 2026-11-12)](#0052-rt-computation-heldpatch-media-2026-11-12)
- [0056-camera-plugin-mount.patch (camera, 2026-11-12)](#0056-camera-plugin-mountpatch-camera-2026-11-12)
- [0057-swap-folder.patch (mem, 2026-11-12)](#0057-swap-folderpatch-mem-2026-11-12)
- [0058-free-page-report.patch (mem, 2026-11-12)](#0058-free-page-reportpatch-mem-2026-11-12)

## 0003-smp-timer-irq.patch (fable-smp, 2026-11-10)

On top of 0001, all under `#if XNU_HOSTED`. Work tree `HOSTED_OUT=smp`.

| Where | What |
|---|---|
| `hosted_pmap.h` `hosted_kernel_device`, `hosted_machine.c` `hosted_exception_upcall` | A kernel data abort whose page-table entry names an address inside `xh_info.io_phys/io_size` (IOKit's IOMemoryMap of a board device, as `ArmCpu::mapGic`) is handed to the `mmio_emulate` host call with the fault's frame; the frame is resumed past the instruction. Such a page is never given to `kernel_map`. An instruction the host cannot emulate stops the kernel with the registers, instead of faulting forever. |
| `start.s` `LowResetVectorBase`, `hosted_smp.c` `hosted_secondary_entry` | The reset vector page ArmCpu passes to PSCI `CPU_ON` branches to `hosted_cpu_start`. The new vCPU finds its CPU data by `xh_cpu.index` (the node's `reg`) and runs `arm_init_cpu` on that CPU's interrupt stack. |
| `oneios-tool kernel hosted-fixup` (was `kernel/hosted-fixup.py`; run by `build-hosted.sh`, then the seal again) | `mrs xN, MPIDR_EL1` -> `ldr wN, [x18]` (the vCPU index) in the linked kernel: 7 sites, XNU's and ArmCpu's. At EL0 Linux answers MPIDR_EL1 itself with one value for every core, and ArmCpu parks a secondary whose MPIDR is not its affinity. Done after the link because the text is under corecrypto's HMAC (a rewrite at boot fails the POST with -2074). **fable-prelink:** kexts of the collection that read MPIDR_EL1 need the same rewrite. |
| `machine_routines.c` `ml_set_decrementer`, `ml_get_decrementer`, `ml_get_timer_pending`, `_enable_virtual_timer`; `hosted_smp.c` `hosted_timer_*` | The decrementer is the `timer_set` host call (one call instead of a trapped `CNTV_TVAL_EL0`). It still arrives as INTID 27 through ArmCpu's handler, which calls `rtclock_intr`. |
| `hosted_machine.c` `hosted_kernel_esr` | Uses `xh_frame.signo` (SIGTRAP = `brk`) when the host gives it. |
| `hostcall.h` | xnuhost's header as of `242ee8f`. |

Boot arguments for more than one CPU: add `sheng-smp=1` (ArmCpu starts no secondary core without it). `armcpu-spi-ipi=1`
and plain SGIs both work in xnuhost's GIC. Bench runs without a host topology: `--set clusters=EEPPPPPP`.

**What ran, what did not.** The patched kernel builds (`HOSTED_OUT=smp kernel/build-hosted.sh`), passes corecrypto's
POST with the fixup and the second seal, and boots with `--cpus 4` to the same stop as 0001 alone: `image4 interface
not available` in `trust_cache_runtime_init`, which is before ArmCpu starts. So **`hosted_kernel_device`, the secondary
entry and the timer interrupt path have not run inside XNU**: they need `kernel.kc` (or the lead's local image4 skip).
The host side of each (`mmio_emulate`, PSCI `CPU_ON` entry, timer, SGIs, the re-raise) runs in xnuhost's test kernel.

## 0022-keystore.patch and keystore/ (q5-keystore, 2026-11-11)

The AppleKeyStore service in software: UniXNU's AppleKeyStoreState with OneiOS's class keys and key wrap. What it
is, what it answers and why it is **not a security boundary**: [keystore/README.md](keystore/README.md).
The optional Android KeyMint backend wraps new keys through the host bridge and retains the software path for
legacy reads. The [build and test notes](../../../docs/keystore-tee.md) cover prerequisites and phone validation.

| Where | What |
|---|---|
| `keystore/OneiOSKeyStore.cpp`, `oneios-tool kernel gen keystore` | the archive `liboneioskeystore.a` (the component's service and user client, the start, the class keys, wrap and unwrap), added to the link by `kernel/build-hosted.sh` |
| `osfmk/arm64/oneios_host.c` | `oneios_keystore_start()` (weak default) called from `oneios_board_late_start`, after the GPU, before the first user process |
| `bsd/vfs/kpi_vfs.c` `native_dataprotect_emulated` | UniXNU's `owner-dataprotect` (a file's protection class kept in the extended attribute `com.unixnu.dataprotect-class` on a volume without content protection) is on unless `owner-dataprotect=0` |

Work tree `HOSTED_OUT=keystore`. `com.apple.driver.AppleSEPKeyStore` stays out of the collection's roots.

**What ran** (PC, `qemu-aarch64 -cpu cortex-a710`, 8 vCPUs, 4 GiB, the real image set, a collection made from this
kernel with the committed prelink records of `a6c13fe` for boots 1 to 4, of the committed tree for boot 5; the first on a new Data store):

- At the board start: `oneios-keystore: AppleKeyStore started in software: system keybag loaded, no passcode, 31
  class keys, wrap and unwrap by AES key wrap. Not a security boundary.` The start's own test of the key wrap
  (wrap, unwrap, wrong class, changed byte; 32, 5 and 40 bytes) passes in the kernel; a failure would stop the start.
- launchd no longer logs `failed to find AppleKeyStore service` (0 times; once per boot before).
- launchd's keybag boot task, before: `MKB_INIT: FATAL KEYBAG ERROR: failed to load system bag`, `Could not save
  value:e00002e2`, `Rebooting...`, `REBOOTING INTO RECOVERY MODE.` Now: `oneios-keystore: first client: keybagd`,
  `selector 0 from keybagd: 0x0`, `selector 14 from keybagd: 0x0`, then `MKB_INIT: mount is with NO CPROTECT ...
  (/private/var/)`, `mount point (/private/var/) does not support Data Protection`, `****** DONE MKB_INIT ****`.
  The lines about `systembag.kb` not being there stay: `keybags/` is empty by design and the bag is the kernel's.
- `Early boot complete. Continuing system boot.` and the daemons, as before.

- **Boot 5** (the committed tree: series through 0017 plus 0022, a new collection; 8 minutes after "Early boot
  complete" and still running when stopped). Each selector's first call, as the service logs it:

  | Selector | From | Result |
  |---|---|---|
  | 0, 14 (`aks_get_system`) | keybagd | 0 |
  | 7 (lock state) | powerd | 0 |
  | 17 (device state) | backboardd | 0 |
  | 35 (extended device state) | powerd | 0 |
  | 10 (`aks_wrap_key`), 11 (`aks_unwrap_key`) | securityd | 0: the keychain's keys are wrapped and unwrapped |
  | 107 | keybagd | `0xe00002c7`, **not answered** (what it asks is not known; keybagd keeps running) |

  No selector failed other than 107. Not seen: a keychain item read back after a restart, and the
  protection-class attribute in use (PosterBoard's store): nothing was checked on the Data volume.

**What comes next.**

- `SpringBoard` still exits with status 5 each time it is started (12 times in boot 5): the display, not the key
  store (the lead's note: it dies in FBDisplayManager; `0020` and `display/` are that work).
- Selector 107 from keybagd, if something turns out to wait for it.
- Boots 1 to 3 (before the lead's 0016 and 0017, PC at load average 27 to 33) ended 50 to 100 s after "Early boot
  complete" in the task layer: twice `hosted: thread_create in task N failed (-110)` then `panic: hosted: no task
  process or thread for thread ... @hosted_user.c:383`, once seven "Text page corruption detected" lines, "Too many
  corpses being created", then `panic: Console I/O from interrupt-disabled context @serial_console.c:175`. A boot
  of the same collection with `oneios-keystore=0 owner-dataprotect=0` (boot 4) showed the old failure lines again
  and ran 7 minutes without a panic; boot 5, with the key store on, ran 8. Whether a working keybag task makes
  those stops likelier (more daemons get further at once) is not known: one boot each way.

## 0024-gpu-pool.patch and Metal's kernel side in gpu/ (native-adreno, 2026-11-11)

`0024` (`hosted_pmap.h`, `hosted_pa_in_gpu_pool`): the host RAM object's pages between the kernel's window and the
boot framebuffer (xnuhost's GPU pool, `/arm-io/virtio-gpu` `drm-host-pool`; at most 64 MiB) may be handed to the
host's `kernel_map` and `task_map`, as `0020` allows the boot framebuffer for kernel mappings. The virtio-gpu 3D
driver maps each context's response buffer from the pool into the client's task. Not run: xnuhost names a pool only
with a renderer, and the PC has none.

NativeAdreno (the `AGXAccelerator` under the collection's `IOAcceleratorES`, `AGXDeviceUserClient`) needs no patch:
it is in the GPU archive of `0005` and starts from `oneios_gpu3d_start` (`docs/gpu.md` 5.1, with the PC boot's
lines and what is not tested).

## hid/: touch, buttons and the light sensor's HID device (fable-hid, 2026-11-11)

No numbered patch: an archive (`oneios-tool kernel gen hid`, hooked into `kernel/build-hosted.sh`) whose start,
`oneios_hid_input_start`, is the last call of `oneios_drivers_start` (`drivers/bridge/OneiOSBridge.c`).
`hid/README.md` has the files, the evidence for the layout header, the buttons table and the log lines.

- `hid/OriginalHidDeviceABI.h`: the layout of the collection's original `IOHIDDevice` (iPhone18,2, 24B156's
  record by default with 24A446's beside it), checked at every build against what the kernelcache says
  (`hid/IOHIDDevice-<build>-v54.json`): 207 vtable slots with their pointer-authentication discriminators, 0xd0 bytes.
  Any driver that subclasses `IOHIDDevice` includes it.
- UniXNU's NativeHidInput as two devices (touch screen, buttons) fed by UniXNU-droidvm's virtio-input transport
  from xnuhost's `/arm-io/input-0`; `drivers/brightness/OneiOSALSDevice.cpp` built against the same header.
- It needs three pairs in the collection that were wrong or missing until 2026-11-11 (fable-prelink has them):
  `IOReportLegend::addReporterLegend(IOReporter *, ...)` (a PAC failure in `IOHIDDevice::start` without it) and
  `IOSharedDataQueue::getQueueSize` / `setQueueSize` (the panic stub when backboardd opens a service).

Seen under qemu-aarch64 (main at `3202197` plus this, 8 vCPUs, `--input-script runtime/xnuhost/tools/input-demo.script`):

1. 10 s into the boot: `droidvm input /arm-io/input-0: OneiOS touchscreen, touch`, both HID devices started under
   `IOHIDResource`, `ONEIOS ALS: on`, and `oneios-hid: light sensor: OneiOSALSDevice(IOHIDInterface(AppleUSBALSService))`:
   Apple's light sensor service attaches to our device.
2. The touch screen's and the buttons' interfaces wait (`matching deferred by IOHIDEventDriver`) until driverkitd
   is active, three to five minutes after launchd's early boot here. The collection then tries the DriverKit event
   driver first (`AppleUserHIDEventService`; `DK: ... waiting for server com.apple.driverkit.AppleUserHIDDrivers`),
   gives up after 120 s (`failed to launch server`: the driver extension's process does not start in this guest
   yet) and the kernel's `IOHIDEventDriver` takes both devices. Not a fault of this archive, but two minutes
   without touch; open.
3. `oneios-hid: touch screen: 1 user client(s) on the event service: IOHIDEventServiceUserClient (pid 84, backboardd)`
   and the same for the buttons: backboardd found the digitizer and opened it.
4. The script's events arrive as HID reports the family accepts (`last result 0x0`) and Apple's event driver
   queues its events for backboardd: `touch screen: 444 HID events queued for the service's client(s), 0 dropped`,
   `21 contacts begun (10 at an edge)`; `buttons: 66 HID events queued`.

Not seen: backboardd or SpringBoard acting on an event (no user-space log was read, and no frame is drawn yet).
Nothing ran on the phone.


## audio/: the speaker and the microphone (audio, 2026-11-12)

No numbered patch: an archive (`oneios-tool kernel gen audio`, hooked into `kernel/build-hosted.sh` like `hid/`)
whose start, `oneios_audio_start` (`audio/OneiOSAudio.c`), is the last call of `oneios_drivers_start` (weak in
`drivers/bridge/OneiOSBridge.c`). It holds UniXNU-droidvm's virtio-snd transport (`DroidVMVirtioSnd.c`, unchanged,
`-DDROIDVM_DEVICE_DYNAMIC=1`) and its two IOAudio2Devices (`DroidVMAudio.cpp`, staged with the boot arguments
`oneios-audio-out-uid`, `oneios-audio-in-uid`, `oneios-audio-latency`; its static initializer out of
`__mod_init_func`, as the HID archive's: `droidvm_audio_attach` runs it in its own module load). Before it the
hosted kernel had no audio device. Log lines, boot arguments and what was measured: `docs/hardware.md` section 6.
On the phone since `kernel.kc` `66faa3e8` (main 924a0d9, agent prelink's sessions of 2026-11-12): `ONEIOS AUDIO: on`,
both devices published, audiomxd opens them and plays (`docs/hardware.md` section 6, "In a session").

Since 2026-11-15 (fix-audio-latency) the staged source also gives the speaker a smaller ring (`oneios-audio-ring`,
default 1920 frames: iOS's I/O buffer is at most 0.375 of it, 720 frames, instead of 3072 of the 8192 ring), hands
its periods on as they start (output safety offset 240), publishes `oneios-audio-latency` (xnuhost passes the
helper's measured latency; default 720 frames, was 6480), fixes the ring's wrap for every device (8192 is not a
whole number of 240-frame periods: a period read, zeroed or written up to 208 frames past the ring's buffer; the
zero time stamp only every 245760 frames) and reports the speaker engine's timing (`ONEIOS AUDIO: speaker engine:`).
`drivers/audio/README.md`, `docs/hardware.md` section 6 "Latency end to end".

Since 2026-11-24 (fix-audio-late) every engine thread (speaker, mic, Actuator) is a time-constraint thread of the
guest's scheduler (period and constraint 5 ms, computation 2.5 ms) and waits for its period with
`TIMEOUT_URGENCY_SYS_CRITICAL` (no timer slop), behind the boot-arg `oneios-audio-rt` (default 1; 0: kernel priority
81 and `clock_delay_until`, as before). Before, a kernel thread at 81 waited behind the VM's pageout and compressor
threads (91) and the high thread calls (93), and `clock_delay_until`'s timer had the kernel tier's slop (up to 1 ms,
more at a user idle level): on the phone (2026-11-24 01:17, kernel e79886d9) the speaker took its periods 1.4-1.6 ms
late on average and up to 98 ms late while `VM_pageout_scan` used 14.7 s of CPU in those 30 s. The late counts are
also split: the counter line's `late` no longer counts the Actuator's periods (its `periods` never did), and a new
line `ONEIOS AUDIO: late periods: ...` counts the speaker's late periods by size, those the HAL had written only in
part, the Actuator's, and the realtime policy's result. Built: `xnu.macho` `6d40f8e0`, `kernel.kc` `853068df`
(`HOSTED_OUT=audiolate`, audit 0 failures, stubs 666 good); not booted. `docs/hardware.md` section 6, "Late periods".

Since 2026-11-25 (fix-audio-curve) the speaker's volume control reports -36..0 dB over its 128 steps and the engine
applies UniXNU-sheng's curve (c8f92b2 `hal/ShengAudioPlugIn.c`, BSD-2-Clause-Patent), -36 x (1 - step/128)^2 dB, to the
step iOS sets (a third of iOS's volume about -16 dB, half -9 dB), behind the boot-arg `oneios-audio-curve` (default 1;
0: linear over -64..0 dB, as before, where half of iOS's volume was about -32 dB and the phone of 2026-11-24 played at
`-29.0 dB` at step 70). `OneiOSAudio.c`'s report has a `speaker volume N of 128 (-X.Y dB applied ...)` line after a
change. Built with `HOSTED_OUT=audiovol` (docs/switches.md "Tests"); not booted. `docs/hardware.md` section 6, "The
volume curve".

Since 2026-11-29 (`staged/audio.rs`): `oneios-audio-zero-step=N` (default `0`, keeping the S24 Ultra default
unchanged; clamped to `0..127`) silences speaker steps `0..N` to gain `0` under either `oneios-audio-curve=0` or `1`
(e.g. `oneios-audio-zero-step=12` for routes whose slider zero stops at step 12 / -58 dB). The `Mic` device also
publishes a multi-selector input data source control (`OneiosMicSourceID = 2`, `'slct'`/`'dsrc'`/`'inpt'`, items
`'mc01'..'mc04'`) and accepts `SetControlValue` (selector 2) and `SetMultiControlValue` (selector 8), so CoreAudio's
HAL serves `'ssrc'` and VirtualAudio's `RoutingHandler_PlaybackAndRecord_GenericConfig1` no longer fails recording
routes with `AURemoteIO -10851` / Safari `-66637`. Host-tested (`cargo test -p oneios-kernel`); not booted on the phone.

### The Actuator device (media, 2026-11-12)

The archive also stages a third IOAudio2Device into `DroidVMAudio.cpp`: UID `Actuator` (VirtualAudio's
`VirtualAudioDevice_Actuator`: Core Haptics, UI and keyboard taps), mono S16 at 48 kHz, the speaker's engine, whose
periods go to `drivers/haptics` (`oneios_haptic_actuator_play`, the host's actuator) instead of virtio-snd. Published
only when `drivers/haptics` has the host's actuator (`oneios-actuator=0`: never; `oneios-actuator-channels=2`:
stereo). `drivers/haptics` publishes `/product/haptics closed-loop` only when the device exists. Built
(`HOSTED_OUT=media`); not run. `docs/hardware.md` section 5 has the design, the log lines and the way back.

## codec/: the video encoder (hevc-encoder, hevc-guest, 2026-11-15)

No numbered patch: an archive (`oneios-tool kernel gen codec`, hooked into `kernel/build-hosted.sh` after `audio/`)
whose start, `oneios_codec_start` (`codec/OneiOSCodec.c`), is the last call of `oneios_drivers_start` (weak in
`drivers/bridge/OneiOSBridge.c`). It holds UniXNU-droidvm's virtio-media transport (`DroidVMVirtioMedia.c`,
`-DDROIDVM_DEVICE_DYNAMIC=1`; since 2026-11-25 staged with edit 7, its event queue on the device's interrupt with a
guard, `oneios-codec-irq=0` the poll: `codec/README.md` "The transport on the interrupt"), its `AppleVideoToolboxParavirtualizationDriver` and user client
(`DroidVMVTParavirt.cpp`, unchanged; its static initializer out of `__mod_init_func`, as the audio archive's:
`droidvm_vt_paravirt_attach` runs it in its own module load), and the sessions behind it (`DroidVMVTHost.cpp`, staged
with five edits, `codec/README.md`: the hvcC's profile, tier and level bytes taken from the SPS without its emulation
prevention bytes; iOS 27's tile session; small HEVC sessions coded at 96x96 and cropped back; `jcap`; and since
2026-11-23 10-bit pictures, `x420`/`xf20` surfaces sent to xnuhost's device as P010 for HEVC Main10).
With xnuhost's `encoder=auto` (`/arm-io/virtio-media-0`, `droidvm-vt-paravirt=1`) the kernel publishes iOS's own
paravirtualized VideoToolbox codecs, so CMPhoto finds a hardware HEVC encoder and writes HEIC; without it (the
default) the classes are registered and no service is published, and iOS is as before. Why this route, the boot
arguments, the log lines (`ONEIOS CODEC: ...`), the limits and what was built and booted: `codec/README.md`;
`docs/hardware.md` section 7g. Built and booted on the Linux PC (`HOSTED_OUT=hevc`); on main with 0081 and 0082
built and prelinked on the Mac on 2026-11-22 (`HOSTED_OUT=codec`, audit 0 failures, stubs 666 good); on the phone on
2026-11-22 and 2026-11-23 (no tile coded yet: `codec/README.md`, "The tile session on the phone"); the 10-bit edit is
built and host-tested, not yet booted.

## 0052-rt-computation-held.patch (media, 2026-11-12)

`thread_policy_set(THREAD_TIME_CONSTRAINT_POLICY)` (osfmk/kern/thread_policy.c) refuses a computation above
`max_rt_quantum`, 50 ms in the guest's ticks. The guest's counter is the phone's (19.2 MHz): 50 ms is 960000 ticks.
iOS's audio server asks 1200000 ticks (50 ms at Apple's 24 MHz) for the HAL's I/O thread when its buffer is about
60 ms or more (`configure_thread_for_realtime - thread_policy_set failed. Cycle Size: 1536000 Thread Parameters:
1536000 1200000 1536000 1` in every boot's iOS log); the I/O thread then stopped after 0 frames, and each system
sound waited out the mixer's 3 s timeout. With the patch a computation above the maximum is held to it when the
constraint is at least the maximum, as the code below already raises a computation under half the constraint. After
macOS-DroidVM's xnu-12377 patch 0039 (the same board clock). The guest's scheduler only: xnuhost's vCPUs are normal
Linux threads, and no host thread changes its policy. Built (`HOSTED_OUT=media`); not run. `docs/hardware.md`
section 6 ("Very slow" playback).

## 0056-camera-plugin-mount.patch (camera, 2026-11-12)

- **Why.** CMCapture 27 loads the camera's FigCaptureDevice maker itself: when its probe (`fcc_probeCameraDriverService`)
  finds a service of class `AppleH9CamIn` it `dlopen()`s `/System/Library/MediaCapture/H9ISP.mediacapture` and calls
  `H9ISPCaptureDeviceCreate` (read in the 24A446 cache; `userland/camera/README.md`). The drivers archive publishes
  `AppleH9CamIn` (`drivers/camera/OneiOSCameraService.cpp`). The folder is empty on the sealed OS volume, so this
  patch shows the Data seed's `/private/var/oneios/addons/MediaCapture` over it: a read-only bindfs union made with
  UniXNU's `native_gpu_addon_mount` (scratch offset 0xa00), called in `native_gpu_addon_prepare` before 0036's call.
- **Log.** `oneios-camera-addon: /private/var/oneios/addons/MediaCapture over /System/Library/MediaCapture: stage N,
  status E`. Stage 5 status 0: mounted, `H9ISP.mediacapture` visible. Stage 1 status 2: this Data store has no
  plug-in (an older seed): nothing is mounted, and CMCapture logs that it could not load the dylib.
- **Off.** `oneios-camera-plugin=0`: no mount (and no AppleH9CamIn). `sheng-gpu-addon=0` skips it too (that function
  returns early).
- **State.** Built on the Mac (`HOSTED_OUT=cam`, on the series through 0051: before 0052 landed); not run.

## 0057-swap-folder.patch (mem, 2026-11-12)

- **Why.** XNU's compressor swaps to `/private/var/vm/swapfileN` (`SWAP_FILE_NAME` in
  `osfmk/vm/vm_compressor_backing_store_internal.h`, opened `O_CREAT | O_TRUNC | O_NOFOLLOW_ANY` by
  `vm_swapfile_open`, `bsd/vm/vm_compressor_backing_file.c`). Nothing in the kernel makes the folder: iOS's own Data
  volume has it, the image set's seeds did not. In the 15:35 session (phone, 2026-11-12) every swap file failed
  ("Failed to open swap file", errno 2 and 30) while `VM_pageout_scan` took about 95% of a vCPU. Those two are early
  tries before the Data mount (below, "errno 2 and 30"); after a failure the creation thread tries again, 15 s or more
  later, when a swap-out asks for room (`vm_swapfile_creation_delay_ns`), so swap can start once the folder is there.
- **What.** (1) `oneios_swap_folder` in `kern_exec.c`, called last in the pre-launchd list (after 0053): makes
  `/private/var/vm` root:wheel 0755 with 0004's `oneios_kern_mkdir`, or gives a folder there that owner and mode;
  anything else there (a file, a link) is left alone and said. `oneios-swap-folder=0`: nothing done. The roottweak's
  `data_layout` puts the folder in new seeds too. (2) `oneios_swapfile_failed` in `vm_compressor_backing_file.c`,
  after XNU's own line: for each errno the first time, then every 64th failure, the path, the seconds since boot (by
  the calendar), and
  the deepest folder of the path that is there with its volume and whether that is read-only.
- **Log.** `oneios-swap: /private/var/vm: made, root:wheel 0755 (0), on /private/var (apfs, read-write)` (later boots:
  `there already`). If a swap file still fails: `oneios-swap: /private/var/vm/swapfile0: errno N at S s (failure K);
  DIR is there, on MOUNT (TYPE, read-only|read-write)`. Then XNU's `VM Swap Subsystem is ON` stays as before, and swap
  in use shows as files in `/private/var/vm` and as `vm.swapusage` (`sysctl vm.swapusage` in iOS).
- **errno 2 and 30, settled on the PC (2026-11-12, pc-kernel).** Two boots of the Linux-built kernel under qemu
  (`--ram auto` = 14,080 MiB, and `--ram 2G`; logs in `out/run-pc-auto/`, git-ignored) show both errors before the Data
  volume is mounted, and neither is a swap file on the Data volume:
  - errno 2, 4 s in, on `/private/var/vm/swapfile` (no number): the freezer's budget probe (`vm_swap_max_budget`,
    `CONFIG_FREEZE`, before any swap file exists), before the root is mounted (`rootvnode is not set`; the line says
    `nothing is there, on ?`). Its failure only keeps the freezer's default daily budget.
  - errno 30, 7 s in, on `/private/var/vm/swapfile0`, right after `VM Swap Subsystem is ON` and followed by XNU's
    `low swap: failed to create swapfile`: the creation thread's first swap file, made as soon as swap starts. The line
    says `/private/var/vm is there, on / (apfs, read-only)`: the sealed root's own `/private/var/vm`, under the Data
    mount. The thread then sleeps until a swap-out wakes it (`vm_swapfile_create_needed`, from the swap-out paths of
    `vm_compressor_backing_store.c`) and tries again 15 s or more after the failure.
  - Then 0057's line, 11 s in (365 s on a first boot under qemu, which waits for the Data store):
    `oneios-swap: /private/var/vm: there already (0), on /private/var (apfs, read-write)` (the roottweak's seed has the
    folder, root:wheel 0755, read back from the Data volume after the run).
  - Not seen on the PC: a swap file. In 20 minutes at 2 GiB (to SpringBoard and the daemons, no panic) nothing asked for
    a swap-out, so the thread never tried again and `/private/var/vm` stayed empty. Whether swap starts under the phone's
    pressure is for the phone's log: a `Failed to open swap file` after the Data mount (and its `oneios-swap:` line), or
    `swapfile0` in `/private/var/vm`. **Swap serves only the freezer on iOS** (read in xnu-12377, 2026-11-12): with
    `CONFIG_FREEZE` the default `vm_compressor_mode` is `VM_PAGER_FREEZER_WITH_SWAP` (0x20; the PC's log: `"vm_compressor_mode"
    is 32`), which sets `freezer_swap_is_active` and not `swap_is_active` (`vm_config_init`, `vm_pageout.c`); a
    general compressed segment goes on the swap-out queue only with `VM_CONFIG_SWAP_IS_ACTIVE` (`C_SWAPOUT_REG`,
    `vm_compressor.c`), so only frozen apps' segments (`C_SWAPOUT_FREEZER`), donated early ones (`C_SWAPOUT_DONATE`) and,
    with `vm_compressor_scavenger_enabled=1` (off by default), old ones (`C_SWAPOUT_RIPE`) are swapped. Swap does not
    relieve the pageout scan of the 15:35 session; [I] it helps only when iOS's freezer freezes apps, which user space
    asks for. `/defaults kern.vm_compressor` in the device tree would set another mode (the phone's log line says).
- **The time in the failure line** is seconds since boot from the calendar (`clock_get_calendar_microtime` less
  `clock_get_boottime_microtime`): the hosted `mach_absolute_time` is the host's counter (wall time under qemu, the
  phone's own uptime on the phone); the first build printed `at 1794488403 s`.
- **State.** Written on the Linux PC (2026-11-12): every one of the 23 patches of the build's series that touch
  `kern_exec.c` (arch, OS, device, hosted through 0056) and then this one apply with `git apply` to xnu-12377.121.6's
  file, and the swap file hunk to its `vm_compressor_backing_file.c`. Compiled on the Linux PC once libdispatch was
  installed (`HOSTED_OUT=pc` at `7652df1`; with the time fix `HOSTED_OUT=pc2`, `kernel.kc` `cdd98e7e`; no warnings from
  it) and run on the PC as above. Not run on the phone.

## 0058-free-page-report.patch (mem, 2026-11-12)

**The goal: iOS keeps all of its ram=auto memory; the host gets back only pages iOS has freed.** (The owner's
decision, 2026-11-12: no pressure feedback, no cache cap, no change to XNU's free targets, memorystatus or jetsam.)

- **Why.** xnuhost's RAM is a memfd: the host holds a page from its first touch until the guest gives it back
  (`ram_discard`, a hole punched in the memfd), and before this patch the kernel never gave anything back. Stock arm64
  XNU enters a freed page at the tail of its free queue and allocates from the head (FIFO), so even a small working set
  walks through every never-touched page: at `ram=auto` on the PC (14,080 MiB) the host held 8,567 MiB after 7 min
  while XNU itself had 11,310 MiB free, and 12,266 MiB after 16.5 min (9,048 MiB free in XNU), when the PC's
  MemAvailable fell to 903 MiB (the run below). What fills the memfd is not the file cache: it is free pages that the
  boot's reads and allocations went through. On the phone (9.5 GiB guest of about 11.2 GiB) that memory would never
  go back to One UI.
- **What.** (`osfmk/vm/vm_resident.c`, `vm_page.h`, `vm_pageout.c`, `arm64/hosted/hosted_pmap.h`,
  `arm64/hosted/free_report.h`; all `#if XNU_HOSTED`.)
  - Only pages on XNU's own free queue are given back: memory iOS is not using at all. Cached, compressed and wired
    pages are never touched, and nothing changes `vm_page_free_count` (but for the moment a batch is out, below), the
    free target or what memorystatus counts.
  - The free queues keep two kinds of page in order: `[pages iOS freed: the host holds them][pages given back]`. A
    freed page enters at the head (taken first: memory the host still holds), a given-back one at the tail (taken
    last). Pages released at startup were never touched and enter as given back. `vm_page`'s spare bit
    (`__vmp_reserved3`) is `vmp_hosted_reported`; per colour queue, a count of held pages and the first given-back
    page, all under the free queue lock (`vm_page_free_queue_enter/remove/grab`).
  - A thread (`oneios_free_report`, utility priority) wakes every second. When the held free pages pass keep +
    hysteresis it gives back down to keep, coldest first, in batches: up to 64 pages taken off the queue with its lock,
    given back as runs of consecutive pages with the lock dropped and interrupts masked for each host call, put back
    at the tail with the lock (waiters woken, memorystatus updated). keep = `vm_page_free_target` +
    `oneios-free-report-keep` MiB (32): the pages the next allocations take; under pressure XNU keeps its free count
    between its free minimum and target, so pages that cycle through the free queue are never given back. While a
    batch is out (at most 256 KiB with 4 KiB pages, for the host calls' time, only far above the free target) the free
    count is that much lower. Nothing can allocate a page whose hole is being punched; the contiguous allocator does not
    take a page that is on no queue (`vm_page_is_relocatable`: `VM_PAGE_NOT_ON_Q`).
  - The decisions (`xh_fr_batch`: the hysteresis and the batch; `xh_fr_runs`: sorted runs; `xh_fr_keep_per_queue`)
    are `osfmk/arm64/hosted/free_report.h`, the same file as `runtime/xnuhost/include/xnuhost/free_report.h`; the host
    tests check that the two are one and test the functions.
  - Deferred unmaps (`docs/booter.md` 2.6): XNU's pmap removes every mapping of a page before it reaches the free
    queue; xnuhost may still have a stopped task's unmap queued. The punch drops the page from that task's process too,
    and the task cannot run before the stub has carried the queue out (test kernel: "ram_discard of a page whose unmap
    is queued"). With `hosted_mapcheck=1` each page given back is checked: no task mapping recorded for any 4 KiB part
    and `pmap_verify_free`; a failure prints `hosted check: page 0x... is given back to the host (0058) while N task
    mapping(s) of it remain`.
- **Boot arguments.** `oneios-free-report=0` (off: stock FIFO order, nothing given back; the `oneios-mem:` lines stay),
  `oneios-free-report-keep=MiB` (32), `oneios-free-report-hysteresis=MiB` (16), `oneios-free-report-batch=PAGES` (64,
  the most), `oneios-free-report-ms=MS` (1000), `oneios-free-report-log=SECONDS` (30; 0: no lines). A check, not a setting:
  `oneios-free-report-stress=1` makes keep 0, so every held free page above the hysteresis goes back and pages come
  back used at once (with `hosted_mapcheck=1`: the races of the paths above).
- **Log.** At the pageout daemon's start: `oneios-mem: free-page reporting on (oneios-free-report=1): keep 16192 pages
  (free target 8000 + 32 MiB), hysteresis 16 MiB, batch 64 pages, every 1000 ms; 3506783 of 3506783 free pages never
  touched`. Every 30 s, three lines (the console cuts a line past about 256 characters):
  `oneios-mem: free F MiB (G given back, H held), active, inactive, speculative, throttled, wired, compressor C MiB
  holding P MiB`, `oneios-mem: purgeable, file-backed, anonymous, secluded MiB; memorystatus available M MiB; RAM T
  MiB`, `oneios-mem: given back X MiB since boot in B batches, R runs, N rounds (0 failed, 0 out of order), D ms`.
  xnuhost's `memory:` line adds what it was given (`given back N MiB of free pages in C calls (F failed, T ms)`).
- **Measured on the PC (2026-11-12, qemu-aarch64, 8 vCPUs, `--ram auto` = 14,080 MiB, the first boot of a fresh Data
  store, `HOSTED_OUT=fpr`, `out/kernel/fpr-24A446/kernel.kc`: `216b73ba` for the control, `c8d36270` with it on; they
  differ from the committed patch only in how the `oneios-mem:` lines are cut and in the stress check).** The same kernel with `oneios-free-report=0` (control)
  and with the default (on), 18 min each; the control was stopped at 1,003 s by the run's watchdog (the PC's
  MemAvailable under 1,000 MiB). XNU's view is its `oneios-mem:` lines (MiB):

  | | control, 420 s | on, 420 s | control, 990 s | on, 990 s |
  |---|---|---|---|---|
  | memfd held by the host | 8,567 | 3,160 | 12,266 | 4,973 |
  | host MemAvailable | 4,588 | 8,903 | 1,084 | 3,769 |
  | XNU free | 11,310 | 11,032 | 9,048 | 9,084 |
  | XNU active / inactive / speculative / wired | 78 / 78 / 2,099 / 481 | 137 / 85 / 2,306 / 485 | 942 / 165 / 3,259 / 629 | 929 / 157 / 3,258 / 616 |
  | XNU RAM, compressor | 13,761, 0 | 13,761, 0 | 13,761, 0 | 13,761, 0 |

  iOS's usable memory is the same (its RAM 13,761 MiB, free plus cache plus in use within the run-to-run spread;
  memorystatus available 13,088 MiB at 990 s with it on), and the host holds about what XNU uses (active + inactive +
  speculative + wired = 4,960 MiB at 990 s). Stages: launchd 306 s / 292 s, SpringBoard 361 s / 333 s (control / on),
  no panic in either. With it on nothing reached keep + hysteresis, so 0 MiB was given back: the head-first order
  alone keeps the memfd at the working set; giving back is for bulk frees (an app's exit, a purge). A third boot
  (4 GiB, `hosted_mapcheck=1 oneios-free-report-stress=1 oneios-free-report-hysteresis=1`, the final patch,
  `out/kernel/fpr2-24A446/kernel.kc` `ff87a7ee`) gives back pages all the time: launchd 267 s, SpringBoard 310 s and the daemons (analyticsd 716 s) in 840 s, no panic, no `hosted check:` line, and
  893 MiB given back in 3,650 batches (215,240 runs; 0 failed, 0 out of order), also under pressure (free 28 MiB at
  810 s: by design this check gives back pages that cycle, 35 s of the thread's time in 840 s; the default keep
  never does). A first `hosted_mapcheck=1` boot with the default keep (4 GiB): launchd 299 s, SpringBoard 366 s, no
  panic, no `hosted check:` line, nothing given back.
- **The cost to iOS** (test kernel, `make -C runtime/xnuhost bench-arm64` (the C runtime of that date; today `runtime/xnuhost/check-arm64.sh bench`), under qemu on the PC; times about 10x the
  phone's): `ram_discard` of one 16 KiB page 5.2 us, of 1 MiB in one run 90 us (1.4 us a page); zero-filling a 16 KiB
  page that was given back 11.7 us against 6.0 us resident (the host's first touch of each 4 KiB part): +5.7 us per
  16 KiB, about 0.36 ms per MiB used again, paid only for pages given back and reused (never for pages cycling
  through keep). With the order change the boots were faster, not slower (above). So the default is on.
- **Not run on the phone.** Risks: a host with shmem huge pages for the memfd (`shmem_enabled` `always`/`within_size`,
  or a per-size mTHP setting) may split or merely zero a punched range instead of freeing it (this PC: `advise`; the
  phone's: unknown, read `/sys/kernel/mm/transparent_hugepage/shmem_enabled`); a page XNU frees while the GPU's
  renderer still holds its udmabuf stays held by Linux (the import pins it) and the guest's reuse gets a new page (a
  guest bug either way).
