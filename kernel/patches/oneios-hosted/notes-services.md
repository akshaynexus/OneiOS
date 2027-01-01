# Guest services and device integration

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

## 0083-dictation-status-navd.patch (fix-spotlight-keyboard, 2026-11-22)

The owner's reports: in Spotlight the keyboard never comes up; in Notes one character comes, then a long lag; on the
Wi-Fi password field of Settings the keyboard comes up but each key takes very long. All three on a fresh Data store
with no network.

What was found (iOS's log of the fresh boot `out/session-logs/2026-11-22/fresh/ioslog.txt` and of the Wi-Fi boot
`s6-ioslog/ioslog.txt`; `xnuhost-s5.log` and `xnuhost-s6.log` with `oneios-sysfail` and `oneios-ubt`; AssistantServices
and UIKitCore of the 24A446 cache disassembled with `ipsw dyld disass`, the full cache copied out of `systemos.img`):

- **The loop.** Spotlight's main-thread samples (`log stacks`, unslid with the boot's slide and named with
  `ipsw dyld a2s`): `-[UIDictationController dictationConnnectionDidChangeAvailability:]` -> `postNotificationName:`
  `UIKeyboardDictationAvailabilityDidChangeNotification` -> `-[UISystemKeyboardDockController updateDockItemsVisibility]`
  -> `configuredGlyphWithName:` -> `+[UIImage imageNamed:inBundle:...]` -> `_UIImageCollectImagePathsForPath`, the
  12 failing `faccessat` of `CoreGlyphsPriority.bundle/mic...` per lookup (the catalog has `microphone`; `mic` is
  an alias in CoreGlyphs' `name_aliases.strings`). Spotlight held 103-107% of a core with ~172000 such faccessat per
  30 s; Settings looked up `mic` 277 times in the 1.3 s before `oneios-sysfail-max` and its main thread stayed busy for
  more than 389 s (HangTracer's 5, 9, 17, 34, 71, 157, 389 s are one hang reported at doubling lengths).
- **Why it never ends.** The dock observes that notification (`viewDidLoad`) and, when the device is unlocked,
  `+[UIDictationController dictationIsFunctional]` calls `-[AFDictationConnection dictationIsAvailableForLanguage:]` with
  no "dictation enabled" check. With no network (`AFNetworkAvailability isAvailable` NO) that calls
  `forcedOfflineDictationIsAvailableForLanguage:synchronous:`, which caches at `self+0x20` the keys of CFPreferences
  `Offline Dictation Status` (domain `com.apple.assistant.support`, read by `-[AFPreferences offlineDictationStatus]`,
  only an `NSDictionary` counts) whose `Installed` is true, and each time it fills the cache it dispatches
  `_availabilityChanged` -> `_tellSpeechDelegateAvailabilityChanged` -> UIKit's `dictationConnnectionDidChangeAvailability:`.
  With no value the cache is `[nil keysOfEntriesPassingTest:]` = nil: it is filled again at every check, and every check
  posts again. On an iPhone assistantd writes the status; the daemon policy disables assistantd (group base).
- **What it did to the keyboard.** Spotlight's main thread was 13.78 s busy at launch, so InputUI's keyboard arbiter
  dropped Spotlight's client (`timed out with 1 assertions remaining, disconnecting`, then `Failed to access ... remote
  service ... Code=4099`): no keyboard. (The arbiter's wait looks like 0.1 s in `ioslog show` before 2026-11-22: its
  times were 52 times too short, fixed in `oneios-tool ioslog`, see tools/oneios-tool/README.md "ioslog".)
- **navd.** In the same Wi-Fi boot GeneralMapsWidget logged ~28000 `Opening connection to navigation server` /
  `failed to do a bootstrap look-up: xpc_error=No such process` for `com.apple.navigationService` (navd, disabled by
  group base), with no back-off: `oneios-cpu` GeneralMapsWidget 54-103%, geod 30-46%, launchd 13-24% next to Settings.

What the patch changes (`bsd/kern/kern_exec.c`, `XNU_HOSTED`, run before launchd with 0044 and 0078):

- `oneios_dictation_status()`: `/private/var/mobile/Library/Preferences/com.apple.assistant.support.plist` is written
  when missing as XML with `Offline Dictation Status` = `{}` (mobile 501:501, 0600); an XML file without the key gets it
  after its top `<dict>`; a file that names it is kept; a binary file without it (cfprefsd's) is left alone and said so.
  An empty dictionary means "no offline language installed": the cache becomes an empty set, filled once, posted once.
  New seeds get the same from the root tweaks (`userland/config/prefs.toml` group `dictation`, docs/userland.md 3.1).
  `oneios-dictation-status=0` is the old way. One line: `oneios-dictation: Offline Dictation Status: {} (written,
  mobile 0600) (/private/var/mobile/Library/Preferences/com.apple.assistant.support.plist)`, or `named there already:
  kept`, or `... binary plist without it: left alone (the loop stays)`.
- 0044's default `oneios-enable-jobs` list is now `com.apple.analyticsd,com.apple.navd` (the daemon policy keeps navd
  from now on: `userland/config/daemons.toml`). Its line: `oneios-jobs: com.apple.navd: enabled in disabled.plist (it was
  disabled)`.

What it costs: dictation stays unavailable offline (it was: no language is installed); navd runs (idle unless
something navigates).

Tested (Mac, 2026-11-22): `HOSTED_OUT=kbd kernel/build-hosted.sh` applied the series with 0083 and built `xnu.macho`
in 155 s (sha256 `f1f5cd7f...`; the strings `com.apple.analyticsd,com.apple.navd` and `oneios-dictation: ...` are in
it; no warning in the new code). `XNU_FILESET_REFERENCE=1` does not link since 0074 (`_native_owner_cache_original_root`
undefined in the RELEASE reference; 0082's tree has no `reference.macho` either), so the collection is without it:
`KERNEL=out/kernel/current-hosted-kbd/xnu.macho OUT=out/kernel/kbd-24A446 kernel/prelink/build.sh` gave `kernel.kc`
96,813,056 bytes, sha256 `7593e99e...`, audit 2,712 paired, 0 failures; `prelink stubs-check` 666 good, 0 bad;
`kernel/tests/host.sh` 7 of 7. The root tweaks' tests check the new seed file (mobile 0600, the empty dictionary) and
the policy (navd kept, base 127). Not booted yet. On the phone these lines prove it: `oneios-dictation: Offline
Dictation Status: {} (written, mobile 0600)` (or `named there already: kept` on the next boot) and `oneios-jobs:
com.apple.navd: enabled in disabled.plist (it was disabled)` in `xnuhost.log`; with the keyboard up in Settings or
Spotlight, `oneios-cpu` without Preferences or Spotlight near 100% and without GeneralMapsWidget, geod and launchd at
20-100%; with `oneios-sysfail=Preferences,Spotlight oneios-sysfail-enoent=1`, the `CoreGlyphsPriority.bundle/mic`
probes once per keyboard (12 lines), not hundreds of times; in iOS's log no `timed out with 1 assertions remaining,
disconnecting` for Spotlight, key taps in Spotlight, and Spotlight and Settings hangs under a second or two.

**On the phone (2026-11-22 23:37, this `kernel.kc` `7593e99e...`, the fresh Data store of 21:28, no network, the
clean `xnuhost.conf`): the keyboard works** (the owner: "finally keyboard is working"). `xnuhost.log`:
`oneios-jobs: com.apple.navd: enabled in disabled.plist (it was disabled)` and `oneios-dictation: Offline Dictation
Status: {} (written, mobile 0600)`. iOS's log (`oneios-tool phone pull-log`, `ioslog keyboard`), against the same
store's boot without 0083 (21:28): key taps in Spotlight 30 (0 before); Spotlight hangs 9, 3.8 s in all, the longest
0.50 s (27, 86.4 s, the longest 13.78 s before); `oneios-cpu` Spotlight 72% and 55% while typing, then off the list
(103-107% all the time before). Still in the log, for later: `Keyboard screen not found for window (null)` 21 times at
Spotlight's launch, and SpringBoard 10 hangs (44.4 s in all, the longest 12.36 s).

## 0090-camera-plugin-boot-addon.patch (fix-camera-preview-stream, 2026-11-23)

- **Why.** The capture plug-in lived only in the Data seed (`/private/var/oneios/addons/MediaCapture`, 0056), so a
  rebuilt plug-in reached the phone only with a new seed, which starts the Data store over. The phone boot of 2026-11-23
  ran the old plug-in for that reason. UniXNU already writes a boot addon into the Data volume before launchd
  (`native_gpu_addon_install`: the `kernel.kc.gpuaddon` sidecar, format NGPUADD2, every file under `/private/var/ngpu`
  whose content or mode differs), but 0056 never looked there, and 0031 switched the Metal plug-in's folder to
  `/private/var/ngpu/addons` for any addon at all.
- **What.** (`bsd/kern/kern_exec.c`) The install loop counts the files that are on the volume after it (written or
  already equal) by top folder: `addons/` (the Metal plug-in) and `camera/` (the capture plug-in). 0031's union takes
  `/private/var/ngpu/addons` only when the addon carried Metal files; 0056's takes `/private/var/ngpu/camera/MediaCapture`
  when it carried camera files, else the seed's folders, as before. Nothing of Apple's is written. The plug-in's CDHash
  must be in the image's `overlay/userland/owner-trust.json` (xnuhost's owner trust module), as the seed's must.
- **Tools.** `oneios-tool ios addon OUT --camera out/userland/camera [--metal out/userland/NativeAdrenoMetal.bundle]`
  writes the sidecar and `OUT.cdhashes`; `oneios-tool phone addon OUT` stages it as `image/kernel.kc.gpuaddon` with the
  phone's `owner-trust.json` plus those CDHashes and a manifest for both (`phone addon --remove` takes the sidecar away).
- **Log.** `oneios-camera-addon: boot addon: N files (-1 none), C of the capture plug-in (camera/), M of the Metal
  plug-in (addons/)`, then 0056's line, whose source is `/private/var/ngpu/camera/MediaCapture` with such an addon.
  0031's `oneios-gpu-addon: ... over /System/Library/Extensions` keeps `/private/var/oneios/addons/Extensions` for a
  camera-only addon.
- **Off.** Without the sidecar nothing changes. `oneios-camera-plugin=0` and `sheng-gpu-addon=0` as for 0056.

Numbered 0090: 0089 was the last number on main (2026-11-23); the frame-rate helper's 0091 applies after it.
Tested (the build laptop, 2026-11-23): `HOSTED_OUT=cam2 ONEIOS_CRYPTO=original kernel/build-hosted.sh` applied the series
with 0090 (no fuzz, no compiler warning from the kernel sources) and built `xnu.macho` (sha256 `3ebbc5637e4ee3de...`; both
new strings in it). `KERNEL=out/kernel/current-hosted-cam2/xnu.macho OUT=out/kernel/cam2-24A446 kernel/prelink/build.sh`:
`kernel.kc` 96,239,616 bytes, sha256 `c50ca941a445b494...` (`kernel.kc.hashes` `61096d9322aa59d1...`), audit 2,711 paired,
93 on the stub, 0 failures; `prelink stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8. Not booted yet.

## 0088-cmcapture-model-folder.patch (fix-audio-camera-model, 2026-11-23)

The v0.1.16 boot had no sound, no volume and no haptics: VirtualAudio never started (`Precondition failure:
webcamRecordingDSPList && "Need valid DSPConfig for webcam recording"`, `VA Init Status: 1`). The cause was the camera's
model name: with `/product unique-model` "V54AP" (9ae1f0c, so that CMCapture finds `CMCapture.framework/V54/`)
AVFCapture's AVGestalt finds V54 in its table of 41 iPhone models and answers its webcam key true in audiomxd, and
VirtualAudio's RoutingSettings_N71 then builds a webcam subport with no DSP list (input processing is off here).
`docs/hardware.md` 7, "The model name stopped all audio", has the code read in the shared cache.

The loader now gives "ONEIOSV54AP" (xnuhost's `camera-model=`, `docs/booter.md`; "OneiOSAP" until 2026-12-10), in no AVGestalt table; CMCapture's
folder for it is `ONEIOSV54` (the name less "AP"). The patch (`bsd/kern/kern_exec.c`, `oneios_cmcapture_model`, in
`native_gpu_addon_prepare` after 0078's `oneios_audio_tunings`): it reads `/product unique-model` from the device tree,
takes the name less "AP" (letters and digits only), and when `CMCapture.framework/NAME/AVCaptureSession.plist` is not
there it makes `/private/var/oneios/addons/CMCapture` (and its parents) with one link `NAME -> V54` (made when missing;
an entry that is there is left alone) and shows that folder over `/System/Library/PrivateFrameworks/CMCapture.framework`
read-only: `native_gpu_addon_mount`, the union mount of 0031, 0056 and 0078 (scratch 0xa00, as theirs: they are done by
then). Stage 4 proves the sealed `V54/AVCaptureSession.plist` is still seen through the union, stage 5 that
`NAME/AVCaptureSession.plist` is. Nothing of Apple's is copied.
- A name whose folder is sealed (`camera-model=V54AP`: `V54`): `... is there already ...: nothing mounted`.
- No `unique-model` (no camera listed): `no /product unique-model (no camera): nothing to do`.
- `oneios-cmcapture-model=0`: off; `=NAME`: the link points at `CMCapture.framework/NAME` instead of `V54`.
- One line: `oneios-cmcapture-model: /private/var/oneios/addons/CMCapture over
  /System/Library/PrivateFrameworks/CMCapture.framework: ONEIOSV54 -> V54 (link made 0), stage 5, status 0 (stage 5 status
  0: mounted, V54's tables visible as ONEIOSV54's; "OneiOS -> V54" with the default before 2026-12-10)`.

Numbered 0088: 0087 was the last number on main and on every open branch (`git branch -r`, 2026-11-23).
Tested (the build laptop, 2026-11-23): `HOSTED_OUT=cammodel ONEIOS_CRYPTO=original HOSTED_SERIES=<this series>
kernel/build-hosted.sh` applied the series with 0088 (no fuzz, no warning in `kern_exec.c`) and built `xnu.macho` in 636 s
(sha256 `84eb830f9608db41...`; the `oneios-cmcapture-model:` strings are in it). `KERNEL=out/kernel/current-hosted-cammodel/xnu.macho
OUT=out/kernel/cammodel-24A446 kernel/prelink/build.sh` gave `kernel.kc` 96,272,384 bytes, sha256 `71d7db1449994d58...`
(`kernel.kc.hashes` `22a4e86ed7bdbbae...`), audit 2,711 paired, 93 on the stub, 0 failures; `prelink stubs-check` 666 good,
0 bad; `kernel/tests/host.sh` 8 of 8. Not booted yet. The phone check: `docs/hardware.md` 7, "The model name stopped all
audio".

## 0087-bluetoothd-hci-transport.patch (fix-ios-bluetooth-power, 2026-11-23)

The owner's request: Bluetooth must work in iOS sessions (and AirDrop needs it first). In every session bluetoothd
logged `Bluetooth is running inside a Virtual Machine, so skipping chip initialization` and `PowerState:3`, and never
opened our transport, though xnuhost had the phone's HAL 1.1 and the guest's driver was on
(`out/session-logs/2026-11-22/s8-ioslog`, `s9b-ioslog`, `kbd-debug/xnuhost-s9.log`).

Cause, in 24A446's `/usr/sbin/bluetoothd` (docs/hardware.md 4, "Bluetooth powers on", has the addresses): in a VM its
power init passes only with transport number 10, and the same number picks the HCI transport, where 10 is BTVC, a
simulated controller in its own process. But the HCI transport choice takes `BT_HCI_TRANSPORT=TRANSPORT:DRIVER` from
the environment first and then does not read the number. Its launchd job is on the sealed root.

The patch (`bsd/kern/kern_exec.c`, `exec_extract_strings`): `char oneios_bluetoothd_env[64]`, filled by the Bluetooth
driver (`drivers/bluetooth/oneios_bt.c`, `hci_env`: `BT_HCI_TRANSPORT=H4:POSIX` when the host serves a controller;
the driver also sets the nub's `transport-encoding` to 10 and answers vendor commands as BTVC does). After the
environment of an exec is copied in, when the saved path is `/usr/sbin/bluetoothd` and the environment has no
`BT_HCI_TRANSPORT=`, the string is added (one more string and pointer slot, counted against `NCARGS` as the others).
Lines: `oneios-bt: bluetoothd gets BT_HCI_TRANSPORT=H4:POSIX (docs/hardware.md 4)` per exec, or `oneios-bt:
bluetoothd's environment names it already, kept: ...`. Off: Bluetooth off, `oneios_bt=0` or `oneios-bt-hci=0` leave the
string empty, and nothing is added. Cost: one `strcmp` per exec.

Renumbered 0087 and made again on 0086 (2026-11-23): the same code; it now applies with no fuzz after 0084-0086.
Tested (Mac, 2026-11-23): `HOSTED_OUT=bt kernel/build-hosted.sh` applied the series with it (then numbered 0084, on a main without 0084-0086) and built `xnu.macho` in
153 s (25,642,560 bytes, sha256 `be81a8a2...`; the `oneios-bt:` and `ONEIOS BT: bluetoothd: transport-encoding ...`
strings are in it; no warning in the new lines). `KERNEL=out/kernel/current-hosted-bt/xnu.macho
OUT=out/kernel/bt-24A446 kernel/prelink/build.sh` gave `kernel.kc` 96,862,208 bytes, sha256 `68b6317f2bc96f56...`,
audit 2,712 paired, 0 failures; `prelink stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8;
`drivers/tests/host.sh` with the new `bluetooth/test_bt_env.c`. Not booted yet. The phone check: docs/hardware.md 4,
"Bluetooth powers on".

## 0082-dyld-rw-data-const.patch (fix-dyld-cache-unnesting, 2026-11-22)

The owner's report: app labels show late on every boot, and apps open and close slowly. In every session log each
process, from launchd, fsck and mount on, printed `triggered unnest of range 0x1fa600000->0x1fc600000 of DYLD shared
region` (280-505 a session; xpcproxy 102 times in one). 0080's `oneios-srprot:` lines (launchd's first 24) show what
dyld does, and `oneios-top: shared region:` showed 1,278-16,835 vm_protect calls and 133-1,916 unnests per 30 s, 0 of
them no-ops (session `out/session-logs/2026-11-22/kbd-debug`, runtime 0.1.15).

What was found (dyld-27062 of 24A446, `/usr/lib/dyld` copied out of `os.img`; the cache copied out of
`systemos.img`; `otool`, `ipsw dyld info/dump/a2s`):

- **Who calls.** launchd's dyld is at `0x1008e7000`. pc `0x1008f13ac` is `__kernelrpc_mach_vm_protect_trap`+8, lr
  `0x10093a388` is in `_vm_protect`, frame `0x10093a20c` is the region block of
  `ProcessConfig::DyldCache::makeDataConstWritable`, `0x1008e8b54` is `DyldSharedCache::forEachRegion`, `0x10093a2c0`
  is `makeDataConstWritable`, `0x1008e8998` is `forEachCache`. The small ranges (frames `0x10096c120`...) are
  `lsl::MemoryManager::writeProtect`: dyld's protected memory, made writable around its work because this host has no
  TPRO.
- **The ranges.** The slide of that boot is `0x1a688000`. The six prot 0x13 ranges (`0x1fa768000-0x1fc594000` and five
  more) are exactly the cache's six `CONST_DATA` mappings (three `__DATA_CONST`, three large `__AUTH_CONST`: about
  367 MiB); the three small ones are its three `__TPRO_CONST` mappings (0x24000, 0x4000, 0x4000).
  `makeDataConstWritable` takes every `CONST_DATA` region and skips `CONST_TPRO_DATA`.
- **Why.** `prepare` calls `Loader::adjustFunctionVariantsInDyldCache`. The cache (header `0x208`) has 7 function-variant
  patch sites, all in `__TPRO_CONST`, all of kind 1 (per process) and flag bit 2 = apple[] `has_sec_transition` (MTE):
  five in QuartzCore (`__builtin_available.mte_enabled.ifunc.27` or `__builtin_available.yes`), one in libdispatch
  (`_dispatch_tagging_enabled` or `_tagging_enabled_mte_enabled`), one in AVConference (`__builtin_available.mte_enabled.ifunc`
  or `.yes`). They are 0 in the file, so dyld writes
  all 7 in every process. Before the first write it calls `DyldCacheDataConstLazyScopedWriter::makeWriteable`, which runs
  `makeDataConstWritable(true)` unless `enableReadOnlyDataConst` is off or apple[] has `dyld_hw_tpro_pagers`; the
  scope's end runs it again with READ. Apple's kernelcache of 24A446 has the strings `dyld_hw_tpro=1` and
  `dyld_hw_tpro_pagers=1` (TPRO hardware); ours cannot pass them. So every process here made 367 MiB of the nested
  shared region `VM_PROT_COPY|READ|WRITE`, which unnests it (0080's no-op shortcut excludes `VM_PROT_COPY`: its count
  stayed 0), and then faulted those pages into its own tables again. Not the cause: no root and no interposing (the
  root tweaks write only the Data volume; the GPU plug-in is not in fsck or mount), and the ObjC optimizations are on
  (0080).
- **The switch.** `ProcessConfig::Process` sets `enableReadOnlyDataConst = !(commpage dyld flags & 0x200000)`
  (`_COMM_PAGE_DYLD_FLAGS`, `0xfffffc160`). With it off, launchd's dyld maps the `CONST_DATA` mappings of the shared
  region with init protection READ|WRITE (copy-on-write, as `__DATA`; without `VM_PROT_TPRO`, which
  `shared_region_tpro_protect` ignores here anyway), and `makeWriteable` returns at once. dyld keeps the bit when
  launchd writes `kern.dyld_flags` (`setupDyldCommPage` clears only bits 0-2, 6 and 35).

What the patch changes (`bsd/kern/kern_sysctl.c`, all under `XNU_HOSTED`):

- `hosted_dyld_flags_init` (`STARTUP(LOCKDOWN)`: after `vm_commpage_init`, before `bsd_init` starts launchd) ORs
  `0x200000` into the global `dyld_flags` variable (not only the commpage write — `offline-owner-systemos-mount.patch`
  later does `dyld_flags |= 8; commpage_update_dyld_flags(dyld_flags)` right before launchd starts, which previously
  overwrote `0x200000` with `0x8` so launchd mapped `__DATA_CONST` read-only and every process still unnested the shared
  region), updates the commpage, and prints `oneios-dyld-flags: commpage dyld flags 0x200000 (...)`.
- `sysctl_dyld_flags` prints `oneios-dyld-flags: launchd set kern.dyld_flags 0x...` at launchd's write (once per launchd
  start) and adds the bit again if that write lacks it (`, 0x200000 added again`).
- `oneios-dyld-rw-data-const=0`: not done; the commpage line says so (the old way, for a comparison).

What it costs: `__DATA_CONST` of the shared cache is writable copy-on-write in every process, as it was before iOS
made it read-only; a stray write changes only that process's copy of one page. TPRO, which protects it on an iPhone, is
not on this host in any case. dyld's `__TPRO_CONST` protects (12 calls per process start, 3 small ranges) stay.

Tested (Mac, 2026-11-22): `HOSTED_OUT=dyldrw kernel/build-hosted.sh` applied the series with 0082 and built
`xnu.macho` in 366 s (`_hosted_dyld_flags_init` with its `LOCKDOWN` startup entry and the `oneios-dyld-rw-data-const`
tunable are in it); `kernel/prelink/build.sh` gave `out/kernel/dyldrw-24A446/kernel.kc` (96,813,056 bytes, sha256
`17729490...`; audit 2,712 paired, 0 failures; `prelink stubs-check` 666 good, 0 bad); `kernel/tests/host.sh` 7 of 7.
Both copies of dyld (`/usr/lib/dyld` and the cache's at `0x180482000`) have the same `makeWriteable` bytes. Not booted
yet (no PC; the phone test is the next step). On the phone, these lines prove it: `oneios-dyld-flags: commpage dyld flags 0x200000` and `oneios-dyld-flags:
launchd set kern.dyld_flags 0x...` with bit 0x200000 set and no `, 0x200000 added again`; no `triggered unnest of range ... of DYLD shared
region` line at all (the lowest writable mapping is now `__DATA_CONST`'s start, and nothing below it is unnested);
`oneios-srprot:` lines only for the three `__TPRO_CONST` ranges (`0x24000` and `0x4000` long), none with prot 0x13
over a range of MiB; `oneios-top: shared region:` with about half the vm_protect calls per process start and 6 fewer
unnests per start; and fewer `vm_fault` and fills per 30 s in `oneios-perf` while apps start.

## 0081-irq-host-calls-rpc-stats.patch (fix-mach-rpc, 2026-11-15)

The keyboard lagged everywhere (phone session 8644ae9-b: Preferences at 102-104 % while typing in Settings' search, its main
thread sampled in `_xpc_connection_send_message_with_reply_sync`; `oneios-perf` mach traps 37 us each). A synchronous
XPC message is one `mach_msg2` trap that sends and receives the reply: the server's thread is woken with `thread_go` on an
idle processor by an IPI, and the reply wakes the client's vCPU the same way (`docs/booter.md` 2.6d).

- **The IPI is a host call.** `cpu_signal_internal` (`osfmk/arm/cpu_common.c`) calls `hosted_ipi_send(cpu_phys_id)` first:
  xnuhost's `ipi` host call, SGI 0 (enabled by ArmCpu on every core; ArmCpu takes SGI 0 as an IPI too). Deferred IPIs the
  same (IOCPU sends those at once anyway). Before, `PE_cpu_signal` -> `ArmCpu::signalCPU` -> `spiIpiSend`: a store to
  GICD_ISPENDR, a trapped store (SIGSEGV, `xh_mmio_emulate`, the distributor's recompute of every CPU's line).
- **The timer and IPIs are taken by host call.** `sleh_irq` (`osfmk/arm64/sleh.c`) calls `hosted_irq_dispatch` instead of
  the registered handler: `irq_take` (xnuhost's new host call; `hostcall.h`, appended to the vector) acknowledges the
  highest pending interrupt only when it is the timer (INTID 27: `rtclock_intr(0)`, as ArmCpu calls it), an SGI or an IPI
  SPI (`cpu_signal_handler`, the handler `ml_processor_register` gives ArmCpu), and `irq_eoi` ends it; when it is a
  device's, it comes back with `XH_INTID_UNTAKEN`, stays pending, and ArmCpu's `dispatch` takes it (and anything after it)
  with its trapped `ICC_IAR1_EL1`/`ICC_EOIR1_EL1` as before. Before, every interrupt went through ArmCpu: three trapped
  system registers (IAR, EOIR, IAR again for 1023) and, for an IPI SPI, a trapped GICD_ICPENDR store.
- `oneios-fast-irq=0` (boot argument): ArmCpu's way for everything, as before; `oneios-fast-irq=2`: the two paths in turn,
  one `oneios-perf` period each (the `0081:` line says which: an A/B test in one boot, under the same load; any mix is safe,
  ArmCpu takes SGI 0 as an IPI and `irq_take` takes ArmCpu's IPI SPIs). An xnuhost without `irq_take` (vector
  size) gets ArmCpu's way too.
- **The lasting lines** of each `oneios-perf:` period:
  - `rpc:` Mach RPCs (a `mach_msg2_trap` -47 or `mach_msg_trap` -31/-32 with `MACH_SEND_MSG | MACH_RCV_MSG` in x1): the
    number, the round trip from the trap to the thread's next return to user mode (the reply, an error, a timeout; the
    server's own work included) as mean and maximum, and four bands (under 100 us, to 1 ms, to 10 ms, over), per second.
    A thread's stamp is `machine.hosted_rpc_at` (the `reserved5` word of `struct machine_thread` under `XNU_HOSTED`: the
    layout Apple's kexts see is unchanged), cleared with the twin.
  - `wake:` threads dispatched after an IPI to their CPU (`thread_dispatch`'s `latency`, `osfmk/kern/sched_prim.c`): made
    runnable -> IPI sent (the waker's scheduler) -> the interrupt taken on this CPU (the host: the futex wake or signal of
    the vCPU's thread, its way out of `cpu_idle`) -> running (the idle exit, the switch); the other dispatches' mean wait.
  - `0081:` interrupts by host call (timer, IPI) and by ArmCpu's trapped registers, with the mean time of a dispatch on
    each path (the handler's own work included); IPIs sent each way.
  - `syscalls:` 0041's bsd and mach calls split into those that came back to their own thread (the call's own kernel
    work) and those that blocked (to the vCPU's next user entry or idle: the switch and the next thread's way back).

Tested: built with the series (`HOSTED_OUT=rpc`), prelinked (audit and stubs-check below), and booted on the PC: see
`docs/booter.md` 2.6d for the bench and the boots. Not run on the phone. On the phone: the four lines in a session's
`xnuhost.log`, `oneios-fast-irq=1` in the `0081:` line, `by ArmCpu's trapped registers` near zero, the `rpc:` mean and
maximum while typing, and xnuhost's `emulated: insn 0xd538cc..` (ICC_IAR1_EL1) and `0xd518cc..` (ICC_EOIR1_EL1) counts at
the stop or on SIGQUIT (millions before, devices' only after).
## 0080-shared-region-protect.patch (fix-dyld-objc, 2026-11-15)

The keyboard lagged everywhere (phone session 8644ae9-b: `oneios-cpu: Preferences[177] 102-104%, backboardd 34-44%,
kbd[159] 12-16%`; `oneios-perf` per 30 s: 295,255 faults, 216,049 of them to vm_fault, 295,247 user maps and 281,109
unmaps: map churn), and every process logged `triggered unnest of range ... of DYLD shared region` once, from launchd
on. What was found, from the source and the PC's logs:

- **The unnest.** The range is always the 32 MiB block that holds the start of `dyld_shared_cache_arm64e.25.dylddata`'s
  `__DATA_CONST` (with the boot's slide: `0x1fd200000->0x1ff200000` at slide `0x1d130000`; that block holds the
  `__DATA_CONST` of libobjc, dyld itself and the other first images). XNU logs an unnest only below the lowest writable
  mapping, so the read-only `__DATA_CONST` is the one that shows; `__TPRO_CONST` and the `__AUTH_CONST` above it unnest
  without a line. It comes from `vm_map_protect`: its exclusive range lock (`vm_range_lock_pmap_unnest_and_clip`,
  `vm/vm_map_lock.c`) unnests the block and copies the constant submap's entries into the task's map before anything
  looks at whether the protection changes. dyld 24A446 runs from the cache (`dyld MachO: 0x180482000`) and has two
  shared-cache protect paths: `ProcessConfig::DyldCache::makeDataConstWritable` (`marking shared cache range ...`) and
  `lsl::MemoryManager`'s protected memory (`__TPRO_CONST,__allocator`), which on a device whose kernel does not pass
  `dyld_hw_tpro=1` (TPRO: per-thread write permission in hardware, which this host does not have) is made writable and
  read-only again with `mach_vm_protect` around dyld's work. `mach_vm_protect` (-14) is the PC's top Mach trap while
  processes start (7,375 per 30 s at 151 us each, about 90 per process launch).
- **The map churn of those protects (ours).** `pmap_protect` flushed its whole range whatever changed, and here a flush
  is an unmap of the task's host mappings (`hosted_pmap.h`): every page of the range is faulted in again at its next
  use. `vm_map_protect` asks the pmap for the new protection minus write when it adds write, which changes no entry; so
  each time dyld made its memory writable the whole range was unmapped for nothing, then each write went to vm_fault and
  each read was filled again.
- **The other slow paths of the phone's samples are iOS's own.** `objc::ObjectHashTable::forEachObject` under
  `_dyld_for_each_objc_protocol` is the lookup in the cache's preoptimized protocol table (libobjc calls it only when
  its shared-cache optimizations are on, so they are on); `DyldSharedCache::forEachImageTextSegment` under
  `findImageMappedAt` is dyld's search of the cache's text segments for an address in a `r-x` mapping (the cache
  header is valid and the cache is where dyld expects it); `lsl::Vector<dyld_image_info>::insert` is an image added to
  the image list by a dlopen. Nothing of ours makes them slower than on an iPhone, except that each dyld API call that
  makes its memory writable costs protects (above).

What the patch changes:

- **pmap_protect flushes only what changed** (`arm/pmap/pmap.c` `pmap_protect_options_internal`,
  `hosted_protect_changes` in `hosted_pmap.h`): the span of the entries whose host mapping changed (the page or
  `hosted_pte_prot`); entries that are the same keep their host mappings. `oneios-protect-flush-all=1` flushes the
  whole range as before.
- **A protect of the nested shared region that changes nothing leaves it nested** (`vm/vm_map.c`
  `vm_map_protect_hosted_noop`): not the maximum, no `VM_PROT_COPY`, and every entry of the range (in the constant
  submap, read under a shared range lock) already has the asked protection (no JIT or TPRO entry): `KERN_SUCCESS`, no
  exclusive lock, no unnest. `oneios-sr-protect-noop=0` is the old way.
- **`oneios-top=N`** (default 6, 0 off; printed with oneios-perf, each period): `oneios-top: shared region: V vm_protect
  calls, N that changed nothing (left nested), U unnests; pmap_protect entries flushed F, kept mapped K (unchanged)`,
  then the N processes the kernel's trap time went to most: `oneios-top: NAME[PID] cpu C%, T traps U us: vm_fault F (U
  us), fills L, own unmaps M; calls NUMBER COUNT xMEAN_US ... (-N: Mach traps); vm_protect P (shared region S, unnests
  X, last prot 0x.. from pc 0x.. lr 0x..)`. `cpu` is the process's user and system time since the report before
  (TASK_POWER_INFO; -1 the first time it is listed), which the PC otherwise lacks (`oneios-cpu` comes from the GPU
  archive, with 3D only). **`oneios-srprot:`** lines: the first 24 vm_protects of the shared region in a boot, with the
  saved pc and lr and four return addresses (`oneios-tool sym` names them).

The first build (`HOSTED_OUT=dyldobjc`, 744 s; prelink audit 0 failures, `stubs-check` 666 good, 0 bad;
`kernel/tests/host.sh` 5 of 5) stopped 1 s into its first PC boot (`oneios-protect-flush-all=1
oneios-sr-protect-noop=0`, qemu-aarch64, 8 vCPUs, 2560 MiB), right after `VM bootstrap: 30 maps, 128 entries and 16
nodes available`, xnuhost exit 4.

**Continuation, 2026-11-16: the early halt is fixed and the phone boots through the former `newfs_apfs` panic.**
`vm_shared_region_create` now sets `hosted_shared_region_ready` only after it has made a region; both the vm_map shortcut
and `hosted_top_note_protect` return before that. This covers the reporting call too, which still ran in the original
halt's `oneios-sr-protect-noop=0` boot. Mac build `HOSTED_OUT=phonefix`; `kernel.kc` `f171b71e...`, prelink audit 2,712
pairs and 0 failures. On the S24 Ultra (`ram=auto`, 6,912 MiB, `shmem_enabled=advise`): VM bootstrap continued,
`newfs_apfs` finished instead of SIGSEGV, the seed verified (6,030 files, 14,816 folders), and xnuhost reported the
first frame with content and `session/ready`. Log: `out/session-logs/2026-11-16/phonefix-xnuhost.log`. No PC A/B run yet.
The report showed **0 shared-region no-ops** and continuing unnests, so the no-op half is not proven effective; the
pmap report did show entries kept mapped (48,376 unchanged in one 30 s period). The typing comparison is still open.
**2026-11-22:** the no-op count stays 0 because every shared-region protect of dyld carries `VM_PROT_COPY`, which the
shortcut excludes. The big ones were dyld's `makeDataConstWritable` over all of `__DATA_CONST`; 0082 removes them.

**Runs, 2026-11-29 (`oneios-protect-runs=1`, off by default; ported from `YMGPwcca/OneiOS` `a00b7af7`, its 0080 part
only).** The span above still covers the unchanged entries between two changed ones. With `oneios-protect-runs=1` a
user pmap's changed entries are kept as up to 8 runs (`osfmk/arm64/hosted/hosted_protect_ranges.h`, on the stack of
`pmap_protect_options_internal`, filled under the pmap's exclusive lock in address order) and each run is flushed by
itself, after the same PTE barrier, so the pages between the runs keep their host mappings. A ninth run or a range below
the last run sets `wide`: the one span, as before. A nested (shared region) or commpage pmap keeps the one span: each of
its flushes goes to every task that filled the block (`hosted_tlb_flush_region`), and runs would multiply that fan-out.
Off (the default, the S24 Ultra's until a phone A/B boot compares it), the flush is the span exactly as before. A
lasting line after the shared-region one: `oneios-top: pmap_protect flushes: S as one span, R as N runs
(oneios-protect-runs=0|1)`. Tested: `kernel/tests/protect-ranges.c`, built by `kernel/tests/host.sh` with the header
taken out of the patch, 20,000 random cases (every changed page flushed, the runs exact while they fit, the span after a
ninth run or out of order); `git apply` of the series with no offset. **Not booted.** The A/B to run: the same session
with `oneios-protect-runs=0` and `=1`, comparing this line, `pmap: user maps/unmaps`, `oneios-perf`'s `vm_fault` count
and `frame:`, `touch:` and `thermal:` lines.

## 0076-compressor-jetsam-report.patch (fix-ios-compressor, 2026-11-15)

Three more lines in 0058's `oneios-mem:` report (every 30 s), from counters XNU keeps anyway, and one debugging tool, off by
default:

- `oneios-mem: compressor: holds P MiB of pages in C MiB of RAM (D MiB of compressed data): ratio R; room for L MiB of
  pages, low on space no|yes`: `c_segment_pages_compressed` against `VM_PAGE_COMPRESSOR_COUNT` (the compression ratio
  as the RAM sees it, segment overhead in), `compressor_bytes_used`, `c_segment_pages_compressed_limit` (the pool times
  `kern.compressor_pool_multiplier`, `vm_compressor_set_size`) and `vm_compressor_low_on_space()`.
- `oneios-mem: jetsam: available A MiB; at critical, idle, soft, reaper ... MiB; task limit N MB, entitled E MB;
  hw.memsize M MiB, memsize_physical P MiB` and `oneios-mem: jetsam: kills since boot K (idle-exit I, CAUSE N, ...)`:
  `memorystatus_available_pages` against `memstat_critical/idle/soft/reaper_threshold`, `max_task_footprint_mb` and
  `memorystatus_entitled_max_task_footprint_mb` (the `/defaults` limits the loader gives: xnuhost's `ram-view`),
  `max_mem` and `max_mem_actual`, and `memorystatus_kill_counts` summed over the bands, named as memorystatus names them
  (`hosted_memstat_report` in `kern_memorystatus.c`, called from `hosted_fr_log`).
- `oneios-compress-sweep=SECONDS` (boot argument; 0, off, by default): once, at the first report after that many seconds
  of uptime, every anonymous page goes to the compressor (`vm_pageout_anonymous_pages`, what memorystatus_control's
  compressor sweep and the freezer use); the pages fault back in as they are used. Lines `oneios-mem: compressor sweep
  (oneios-compress-sweep=N): A MiB anonymous, ... to the compressor` and `oneios-mem: compressor sweep: 0; ...`, then the
  ratio in the next reports. For a boot that never runs short of file pages (every PC boot so far), to see the
  compressor's path work here end to end (the pmap's disconnect, the compressor threads, the fault back) and its ratio on
  the guest's own memory.

Why: the phone's session of main 3233fed showed `compressor 0 MiB holding 0 MiB` and 486 jetsam lines, and nothing said
which kills they were, what the thresholds were or what the compressor would hold. What the code says about the
compressor and jetsam, and the mode the owner asked for: `docs/booter.md` 2.2, "iOS's own compressor and the memory view".

## 0049-wifi-association-event.patch (radio2, 2026-11-12)

`kev_post_msg` (bsd/kern/kern_event.c) refuses an event that does not fit one mbuf without a cluster (`MLEN`), with
`EMSGSIZE`. iOS 27's wifid reads a 540-byte record from the association event (ASSOC_DONE: ten 52-byte access point
records, the join's result at 0x214 and a flag that it is valid at 0x218; an empty event is not safe on 24A446).
The hosted Wi-Fi driver (`net/`) posts its events as kernel events, because it has no IO80211Family user client,
the pipe these events take on Apple's hardware. On the phone on 2026-11-12 the supplicant joined an open network in
3 s, the driver posted SSID_CHANGED, BSSID_CHANGED and LINK_CHANGED (32 bytes) and got `EMSGSIZE` (40) for
ASSOC_DONE: wifid never learned of the join and Settings stayed at "connecting". With the patch an event of
`KEV_VENDOR_APPLE` and `KEV_IEEE80211_CLASS` may be as long as an mbuf cluster (`MCLBYTES`) and is then built in one
(`m_getcl`); every other event keeps the limit. It is UniXNU-sheng's `sheng-wifi-association-event.patch`, under
`#if XNU_HOSTED`. Built (`HOSTED_OUT=radio`); not yet run.

## net/: the Wi-Fi, en0 on the phone's radio (radio, radio2, 2026-11-12)

No numbered patch: an archive (`oneios-tool kernel gen net`, hooked into `kernel/build-hosted.sh` like `hid/`) whose
start, `oneios_net_start` (`net/OneiOSWifi.cpp`), `oneios_drivers_start` calls before the audio's (weak in
`drivers/bridge/OneiOSBridge.c`). Before it the hosted kernel had no network driver and iOS no en0. It holds
`IO80211Controller` and `IO80211Interface` (the class names wifid and configd know) as subclasses of the
collection's **original** `IOEthernetController` and `IOEthernetInterface` (Apple's IONetworkingFamily stays in the
collection: 25 of its 130 roots link it), a station whose scans and joins are messages to xnuhost's Wi-Fi bridge
(`drivers/net/oneios_wifi_proto.h`, in-band on the virtio-net queues), and UniXNU-droidvm's virtio-net transport
(`DroidVMVirtioNet.c`, staged: multicast passes its receive filter). The classes are compiled against
IONetworkingFamily-188's headers, which the build checks against `net/IONetworking-24A446-v54.json` (250 and 221
vtable slots, every discriminator); 159 original functions are bound through `.original` stubs, none of them
non-virtual. `net/README.md` has the files, the check, the boot argument (`oneios-wifi=0`) and the log lines;
`docs/hardware.md` section 3 the design, the host's side and what ran. Built on the Mac (`HOSTED_OUT=radio`) and
prelinked: the import audit passes (0 failures) and `oneios-tool prelink stubs-check` finds 666 good stubs, 0 bad.

## display/: colour, depth and the panel (fix-display-colour, 2026-11-13)

No numbered patch: the display archive (`oneios-tool kernel gen display`) only. What iOS's render server renders
into here (8-bit sRGB `BGRA`, or `RGhA` half floats narrowed to 8 bits by the CPU; a real iPhone's 10-bit `w40a` is
refused by this display), what QuartzCore and MobileGestalt read about the panel, and the real iPhone18,2 tree's EDR
and nits values: `display/README.md`, "Colour, depth and the panel". In the archive: with `oneios-display-wide=1`
(xnuhost's `display-format=rgba16f`) half-float frames go to the virtio scanout as they are (LegacyDisplayProbe.cpp's
offer and DroidVMVirtioGpuDisplay.cpp's resources carry the scanout format: `staged/display.rs` `DISPLAY`, `SCANOUT`);
`OneiOSDisplay.cpp` logs `oneios-display: half-float frames: ...`, the display service's properties once
(`oneios-display: properties: ...`) and each surface format the compositor swaps (`oneios-display: the compositor
swaps format 'BGRA' ...: taken`). Without the boot argument the frames take the path they took before. Not compiled
yet: the kernel build, prelink and a PC boot are the next step (`display/README.md`).

## 0069-display-power-request.patch (fix-brightness-touch, 2026-11-14)

iOS's display power for the host. backboardd turns its display off and on with
`IOMobileFramebufferRequestPowerChange(fb, state)`, which is `IOConnectCallScalarMethod(selector 12, { state })` (24A446
IOMobileFramebuffer `kern_RequestPowerChange`; QuartzCore's `CA::IOMobileFramebuffer::set_power_state`). This family
answers it `kIOReturnUnsupported` without a platform subclass, so the request reached nothing. In
`iokit/Kernel/IOUserClient.cpp` (`is_io_connect_method`, beside 0029's trace), after the method and whatever it
answered, a call on `IOMobileFramebufferUserClient` with selector 12 and one scalar goes to
`oneios_display_power_request` (weak; `drivers/brightness/OneiOSBacklight.cpp`), which logs `ONEIOS BACKLIGHT: display
off: backboardd[N] asked its framebuffer (power change 0, answered 0x...)` and sends `OB_BRIGHT_POWER`: the host sleeps
the touch IC and floors the panel at off, brings both back at on (`runtime/bridges/brightness/README.md`). The method's
answer and arguments are not changed. `oneios-display-power-hook=0`: not passed. Checked: the patched file passes the
kernel's recorded compile command with `-fsyntax-only`; built on the Linux PC (2026-11-14, `HOSTED_OUT=fixbr`, series through
0069, xnu.macho 122efae5, 974 s); prelinked: audit 0 failures (2711 paired), `stubs-check` 666 good, 0 bad (kernel.kc
7632e390). Not booted; the
PC cannot press a phone's power key into a lit display. Whether backboardd calls it at the lock in this guest is [U] until a phone boot's
log shows the line.

## 0078-audio-tunings-haptics.patch (fix-hapticd, 2026-11-15)

Core Haptics' server for the guest. audiomxd publishes `com.apple.audio.hapticd` (Core Haptics' server: every UI and
keyboard haptic, the Actuator device's only client) and, at its start, loads its synth preset from
`/Library/Audio/Tunings/<hardware model>/Haptics/hapticengineconfig.plist`. The guest's hardware model is the tree's
first `compatible`, `oneios,xnuhost` (`runtime/loader/src/machine.rs`, no identity tree), so the file was not found and
the server gave up (iOS's log of the PC boot of 2026-11-14 with `haptics=sim`, `--proc audiomxd`):
`-[AVHapticServer loadSynthPreset]: ERROR: Unable to load the configuration plist ... NSFilePath=/Library/Audio/Tunings/oneios,xnuhost/Haptics/hapticengineconfig.plist ... No such file or directory`,
`-[AVHapticServer init]: ERROR: Failed to set up SSS client -- server bailing out`, `HapticServerManager.mm:43 ...
ERROR: Haptic Engine & Server Failure`. launchd still holds the service's port, so each client's first call waits for
a reply that never comes (`AVHapticClient.mm:1138 ... Initial XPC call to server timed out. Invalidating connection
to prevent hang`, with haptics on or off: the phone's sessions of 2026-11-15, Preferences 180 and SpringBoard 42 while
typing; Settings at 102-110 % of a CPU), and nothing ever played on the Actuator device (`0 StartIO` in every
`ONEIOS HAPTIC: counters:` line). The OS volume has the iPhone's own folder, `/Library/Audio/Tunings/V54` (only its
`Haptics`: the preset, whose waveforms it names by their absolute `/Library/Audio/Tunings/V54/Haptics/...` paths).

In `bsd/kern/kern_exec.c`, after 0070's step in `native_gpu_addon_prepare` (before launchd): the Data folder
`/private/var/oneios/addons/AudioTunings` (and its parents) is made when missing, gets one link `oneios,xnuhost ->
V54` when it has no entry of that name, and is shown read-only over `/Library/Audio/Tunings` with 0031's union
(`native_gpu_addon_mount`, bindfs, `MNT_RDONLY | MNT_UNION`; scratch 0xa00, as 0056's mount). The sealed folders stay
visible below, and the link resolves to the sealed V54 folder: nothing of Apple's is copied or changed, and an
existing Data store gets it at its next boot. `oneios-audio-tunings=0`: nothing made or mounted (the A/B switch);
`oneios-audio-tunings=NAME`: the link points at `NAME`. One line:
`oneios-audio-tunings: /private/var/oneios/addons/AudioTunings over /Library/Audio/Tunings: oneios,xnuhost -> V54 (link
made 0), stage 5, status 0 (stage 5 status 0: ...)`; stage 1 status N: the folder could not be looked up, stage 2: the
mount refused (N), stage 3/4: mounted, but the V54 folder or the preset through the link not found. Since 0086
(2026-11-22) `oneios,xnuhost` is a folder of links (`Haptics` and the Actuator's VAD strip) and the line says so:
"0086" above.

## 0084-mobilegestalt-cache-identity.patch (enable-camera-app, 2026-11-22)

MobileGestalt answers from the device tree and keeps the answers in its cache
(`/private/var/containers/Shared/SystemGroup/systemgroup.com.apple.mobilegestaltcache/Library/Caches/com.apple.MobileGestalt.plist`),
which it builds again only for another OS build (`CacheVersion` 24A446). The base's `native_gestalt_cache_drop`
(`bsd/kern/kern_exec.c`, in `native_gpu_addon_prepare`) removed it at every boot, so every boot ran its first seconds
without one: `Could not open .../com.apple.MobileGestalt.plist: No such file or directory` from 144 processes in the
first 8 s of the phone's boot of 2026-11-22 17:01 (271 in 21 s at 16:30), until MobileGestaltHelper had made it again.

- xnuhost's loader writes `/chosen oneios-identity` (8 bytes): FNV-1a 64 of what MobileGestalt can read that stays the
  same from boot to boot (the root's properties, `/product`, `/arm-io`, `/buttons`, `/bluetooth`, `/chosen`'s own
  properties and its display mode; `xl_machine_identity`, `docs/booter.md`).
- Before launchd, in place of the drop, `oneios_mg_cache` reads it and compares it with the marker
  `/private/var/oneios/mobilegestalt-identity` (16 hex digits). They differ, or there is no marker: the cache is removed
  (the base's `native_gestalt_cache_drop`) and the marker written, so a device-tree change (the camera nodes,
  `docs/hardware.md` 7) reaches an existing Data store once. The same: the cache stays.
- `oneios-mg-cache=2`: removed at every boot (the old way, the A/B switch); `=0`: never removed; 1 (default): as above.
  No `oneios-identity` in the tree (an older xnuhost): removed at every boot, as before.
- One line: `oneios-mg-cache: identity 1a2b3c4d5e6f7081 (marker none): cache removed (0), marker written (0)`; `...
  (marker the same): cache kept`; `cache removed (2)` when there was no cache.
- The phone's proof: the first boot of an existing store has `(marker none): cache removed (0)`; the second has `cache
  kept` and no `Could not open .../com.apple.MobileGestalt.plist` in iOS's log.

Tested (Mac, 2026-11-22): built in `HOSTED_OUT=cam` from the series (the full build, not `hosted-dev.sh`): `xnu.macho`
sha256 `ad0a2993d910cdf7...`, 167 patches; prelinked (`KERNEL=out/kernel/current-hosted-cam/xnu.macho
OUT=out/kernel/cam-24A446 kernel/prelink/build.sh`): `kernel.kc` sha256 `3c66f79ee04fbcbf...`, audit 2712 paired, 92 on
the stub, 0 failures; `prelink stubs-check`: 666 good, 0 bad. The loader's hash in `runtime/loader/tests/loader.rs`.
Not run on the phone yet. Rebased on 0083 (2026-11-23): the camera helper made it on a tree without 0083, so it did not
apply on main (`patch failed: bsd/kern/kern_exec.c:9710`); now its function comes after 0083's `oneios_dictation_status`,
the same code, and 0085 and 0086 apply after it.
