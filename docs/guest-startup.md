# Guest startup and helpers

[iOS userland](userland.md)

- [6. Boot contract: what the booter and kernel must provide](#6-boot-contract-what-the-booter-and-kernel-must-provide)
- [7. Guest helpers (`userland/helpers`)](#7-guest-helpers-userlandhelpers)
- [8. What launchd, backboardd and SpringBoard need](#8-what-launchd-backboardd-and-springboard-need)
- [9. What is still missing for SpringBoard](#9-what-is-still-missing-for-springboard)
- [10. The PC boots of 2026-11-11: what the image and the device tree answer](#10-the-pc-boots-of-2026-11-11-what-the-image-and-the-device-tree-answer)
- [11. What else costs performance or reliability (audit of 2026-11-22)](#11-what-else-costs-performance-or-reliability-audit-of-2026-11-22)

## 6. Boot contract: what the booter and kernel must provide

`boot-contract.json` (schema 1). The booter builds the device tree from `adt`; the kernel implements
`launch_policy`, `addon_mounts` and `kernel_features`.

- `adt.root`, `adt.chosen`, `adt.product`, `adt.buttons`: values to set. The rest of `/product` is copied
  from the IPSW's v54ap tree, less `name`, `AAPL,phandle`, `exclaves-enabled`, `has-exclaves`,
  `artwork-display-gamut`, and with `APPLE2` and `MTL2,2` taken out of `graphics-featureset-fallbacks`
  (droidvm `make-droidvm-adt.py`: otherwise the app switcher's cards are blank: SplashBoard wrote them as ATX). xnuhost's
  loader keeps both at `astc=1` (2026-11-25), with SpringBoard's snapshot format held to JPEG or PNG instead
  (`userland/metal/SnapshotFormat.inc`, `oneios-snapshot-astc`).
- `adt.required`: properties that need a value or the guest stalls: `unique-chip-id`, the three MAC
  addresses (MobileGestalt waits 5 s per answer without them), `manifest-properties` (cryptexd), a `wlan`
  node, `/bluetooth` transport-encoding 10, `/defaults/vmm-present`.
- `adt.absent`: `baseband`, and `filesystems/fstab` (section 10: with Apple's node the boot stops in
  mount-phase-2).
- `display`: the framebuffer to present (the panel's native mode, the scale and the points it gives), and
  `scale_note` (what QuartzCore does with the scale; section 5.1).
- `launch_policy.disable_jobs`: the labels. `launch_policy.override`: where they are in force from. The seed
  carries `db/com.apple.xpc.launchd/disabled.plist` and the kernel's unpack of the seed sets its owner (root)
  and mode; the kernel's launch policy writes nothing itself (`kernel/patches/oneios-hosted/0004-README.md`,
  step 5). The report's line "the kernel writes the same override" is from before that was decided; its wording
  stays until the seed changes for another reason, because the report is a file of the seed and a seed with
  another hash makes every Data store start over.
- `launch_policy.service_manager`: start `/private/var/oneios/bin/oneios-init` once and give its task
  launchd's bootstrap port (droidvm `spawn_service_manager`, `droidvm_fix_ownervisor_bootstrap`).
- `launch_policy.force_enabled`: disabled jobs that will run anyway.
- `addon_mounts`: read-only bind mounts after Data is mounted (the Metal plugin over `/System/Library/Extensions`:
  `kernel/patches/oneios-hosted/0031-gpu-addon-mount.patch`, on without a boot argument, `docs/gpu.md` 5.1; the
  capture plug-in's folder over `/System/Library/MediaCapture`: `0056-camera-plugin-mount.patch`).
- `app_cryptex`, `staged_apps`: the two views of section 3.
- `kernel_features`: launch policy, service manager, no launch constraints for owner binaries, owner
  trust module, data-protection class in an xattr, the key-store stand-in (no passcode, wrap/unwrap),
  the software AES service, MobileGestalt cache drop, text fixups.

## 7. Guest helpers (`userland/helpers`)

The [native guest build](port-handoff/idroid-guest-c5efe1f5.md) uses iDroid `c5efe1f5`
with the V54 rear lens selector and stereo PCM bridge. The optional
`oneios-tool build ikernel guest --guest-parts clipboard` builds the standalone
`dev.idroid.clip` app using [OneiOS's entry point](../userland/ikernel-clipboard/Clip.m)
and iDroid's clipboard service. The V54 guest kit ships audio, camera, DNS, GPS,
the Ultra layout helper and the [OneiOS companion](../userland/OneiOSApp/README.md).
The clipboard app and signed regression tests stay in build output.

Native guest preparation places the signed companion in `/Applications/OneiOS.app`.
When the bundle changes, the installer invalidates the derived LaunchServices
registration cache. On first install it adds the icon to compatible saved Home
Screen layouts. Later updates leave the user's placement alone. During a firmware
upgrade the same work runs against the migrated copy of Data. The original
installation stays available for rollback. Host-tested only.

When a first boot creates the Home Screen layout after guest preparation,
`oneios-tool phone ikernel companion --allow-treble` reports the saved location
and checks for the system bundle and a matching `OneiOS.app` bundle container.
With iOS stopped, `--pin out/ikernel/guest` can add the verified system companion
to a new last page. See [the reversible procedure](building.md#native-companion-icon).
This leaves the app's signature, entitlements, installation type and registration
unchanged. A visible icon or a container alone cannot establish a user install.
The guest build uses system entitlements including `platform-application` and
`com.apple.private.security.no-container`. A user install requires an appropriate
user build and provisioning.

| Helper | Job |
|---|---|
| `oneios-init` | Our service manager outside launchd. Reads `services.d/NAME.conf` (`arg=`, `env=`, `uid=`, `keepalive=`, `throttle=`, `bootstrap=`), starts what `enabled/` names, restarts with a throttle, logs to `log/`, writes `state/status`. Ignores a service file that others can write |
| `oneios-bootstat` | `ONEIOS-GUEST stage=backboardd-up|springboard-process|springboard-up ...` on the console and in `state/boot` |
| `oneios-mg` | Asks MobileGestalt and compares with `identity.expect` (ProductType iPhone18,2, DeviceClass iPhone, main-screen 1440x3120 at the image's scale, subtype 2868) |
| `oneios-thermal` | Service `thermal`: copies the kernel's `OneiOSThermal` `ThermalPressureLevel` (the phone's thermal pressure, `drivers/thermal`) into the notify state `com.apple.system.thermalpressurelevel` every 5 s, and sets it again when thermalmonitord (which has no sensors here) changed it. `ONEIOS-GUEST thermal level=N name=... step=... case=... soc=...` on the console |
| `oneios-oslog` | Service `oslog` (`bootstrap=1`, staged alongside `oneios-init` via 0121): reads iOS `os_log` via `LoggingSupport.framework` (`OSLogEventStore.localStore` + `OSLogEventStream` polled every 5 s by default, probing `OSLogEventProxy` selectors via `class_respondsToSelector` because iOS 27's `-[OSLogEventProxy respondsToSelector:]` returns `NO` unconditionally; zero `diagnosticd` CPU; `--live` / `oneios-oslog=live` opts into `OSLogEventLiveStream`; `oneios-oslog=0` disables; `oneios-oslog=all` includes Info/Debug) and streams formatted `ioslog show -f text` lines through `/dev/oneios-oslog` (`OB_CH_OSLOG`, channel 8) to `session/ioslog.log` (64 MiB rotation). S24 Ultra boot12 proved `hasMsg=1` and real formatted output, but revealed that early-boot pre-`timed` `.tracev3` chunks carry future timestamps (~38 h ahead): `activateStreamFromDate:[now - 30s]` scanned ~10 prior boots (66–86% CPU for ~80 s) and early-boot future timestamps poisoned the `(sec, usec)` watermark and `source.newestDate` short-circuit so post-`timed` live boot12 events were dropped. Fixed to read `kern.bootsessionuuid`, start via `activateStreamFromLastBoot`, filter `OSLogEventProxy.bootUUID` before touching watermarks, deduplicate intra-boot via monotonic `machContinuousTimestamp` (immune to wall-clock steps backwards), guard `(sec, usec)` and `source.newestDate` against future timestamps (`> now + 60 s`), and preserve `activateStreamFromPosition:` EOF across idle 0-event sweeps. Read live via `oneios-tool phone ioslog`, `phone log --file ioslog`, `phone pull-log --live`, or the GUI's `ioslog` chip |
| `oneios-seed` | First start: unpacks `data.seed` (pax tar) into the new Data volume as root, with owners, modes, links and extended attributes; marks it with the seed's SHA-256; refuses `..`, absolute paths, links out of the volume, devices and hard links |

Built by `helpers/build.sh` for `arm64e-apple-ios27.0` with the toolchain of `scripts/ios` (`docs/building.md`
section 9: Xcode's on macOS, the cross toolchain on Linux), linked against the guest's iOS 27 stubs and signed by
`oneios-tool ios sign` with 4 KiB pages and the `no-container` entitlement (XML and DER). Built on the Mac on
2026-11-12 (Xcode 27.2): all four pass `macho-check.py` (`oneios-thermal`, added the same day, builds and signs; not checked with `macho-check.py`, not run in a guest). `oneios-bootstat` declares libproc's two calls itself (the
iPhoneOS SDK has no `libproc.h`; 24A446's libSystem exports both). **Not in any image yet:** with helpers in the seed
the kernel starts `oneios-init`, which changes every boot, so the Mac build went to `out/userland/helpers-mac`, which
the hook does not read (it reads `out/userland/helpers`, or `ONEIOS_HELPERS`). arm64e because iOS 27
kills arm64 platform binaries at exec (ownervisor `build.py`). A debug shell (dropbear) is not built here;
`helpers/README.md` says where to take one (`external/ownervisor`, `external/applebox`, droidvm
`ipados27/scripts/add-ownervisor-data.py`).

### 7.1 The Metal plug-in

Built by `userland/metal/build.sh` on macOS (Xcode) or Linux (`docs/gpu.md` section 7 has the pieces, the pins, what
differs from upstream and the sizes and CDHashes of each host's build), placed by this part. The build leaves `out/userland/NativeAdrenoMetal.bundle` (`Info.plist`,
`NativeAdrenoMetal`, `libvulkan_freedreno.dylib`, `oneios-target`) and beside it `NativeAdrenoMetal.build.json`:
the SDK used, the source pins, each binary's size and the CDHash the build signed it with. The hook picks the
bundle up, reads each Mach-O's CDHash from its signature into `owner-trust.json`, and compares them with the build
record: a bundle changed after its build stops the image build. The manifest's `tweaks.info` gets `metal_plugin` (placed,
target, CDHashes, SDK). The same stack passes MetalCheck 41/41 on an SM8650 / Adreno 750 phone under iPadOS 27.0.1
[F, references]; here nothing has loaded it.

**It must not be staged as upstream builds it.** Read in `external/NativeMetal/NativeAdrenoMetalPlugin.mm`:
the plug-in writes QuartzCore's options at fixed addresses of the iPad17,3 24A446 shared cache, taken
relative to `CARenderServerStart` (0x1846dce88), with no check of which cache is loaded. In the iPhone's
cache the same writes land on other memory of backboardd. So `roottweak` places a bundle only if it holds a
file `oneios-target` with `iPhone18,2 24A446`, which whoever re-finds the addresses for the iPhone cache adds
(`userland/metal/build.sh` does, after rewriting the addresses from `userland/metal/hooks/iPhone18,2-24A446.json`;
`docs/gpu.md` section 7 has the table and how each was found); otherwise the line is `off` and the guest renders on the CPU (`--metal-plugin-unchecked`
overrides). Also read there: `<Name>.publish` and `<Name>.primelist` are looked up beside the bundle, which
is where they are placed; `<Name>.clients` is read by the kernel's GPU driver, not the plug-in; and the
plug-in's debug switches are fixed paths under `/private/var/ngpu/debug`, not under `/private/var/oneios`.
GPU tests once it runs: droidvm `package/metalcheck`, `gfxprobe`, `gfxbench`.
Where the bundle comes from: on a PC `--metal-plugin` (`oneios-tool build image`: `out/userland/NativeAdrenoMetal.bundle`); on
the phone (Make iOS image, `serve make-image`, since 2026-11-24) the staged runtime's `lib/guest/` copy, with the
capture plug-in, when its `oneios-target` is the image's ([image-format.md](image-format.md), "The Metal plug-in of an
image made on the phone").

**It also carries backboardd's brightness mode** (since 2026-11-12): `build.sh stage` appends
`drivers/brightness/BacklightMode.inc` to the staged `NativeAdrenoMetalPlugin.mm`. In backboardd only, its constructor
gives CoreBrightness's `-[BrightnessSystemInternal initBLControl:]` mode 1 (BLControl) where vmm-present selects 3
(VMBLControl, which never reaches the backlight service). It runs because the plug-in loads on backboardd's main thread
before that thread instantiates BrightnessSystem; a session without the plug-in keeps VMBLControl. `oneios-bl-mode=0`
in the kernel's boot arguments turns it off. Why and what to look for: `drivers/brightness/README.md`.

### 7.2 The Galaxy A56's guest Mesa (`userland/metal-amd`, iOS 16.5)

For the A56 only (20F66, arm64; nothing of it is in an S24 Ultra or iOS 27 image). `userland/metal-amd/build.sh`
builds Mesa's radeonsi (ACO, no LLVM) over the amdgpu virtio native context and a Darwin vdrm backend that speaks to
the guest kernel's accelerator user client (open type 0x4149, `DroidVMVirtgpuABI.h`), into `out/metal-amd/ios`:

- `liboneios_radeonsi.dylib`: exports `oneios_radeonsi_screen_create(why, why_size)` alone (the radeonsi
  `pipe_screen`, K3 of [a56-gpu.md](a56-gpu.md)); install name `@loader_path/`. The A56's Metal plug-in does not load it: its
  `libOneiOSRadeonAir.dylib` compiles the same target's sources in (section 4 of a56-gpu.md), so the bundle carries
  one library with radeonsi in it.
- `oneios-amdgpu-probe`: a lasting command-line tool for a root shell on the A56: the device, the capset's GPU facts,
  a guest BO, a GFX NOP IB and its fence, one `PASS`/`FAIL` line each; `--screen` adds the radeonsi screen and a
  clear read back.

Both are arm64, minos 16.5, signed by `oneios-tool ios sign`, checked against the 20F66 stubs. Every process that
opens the GPU logs `vdrm-darwin: connected: ...` to iOS's unified log, and every screen `oneios-radeonsi: screen
"..."`. **Not placed in any image yet and not run in iOS**: the image hook does not know them; the Metal stage places
the dylib with its bundle. Where they come from, what is stubbed and the host tests: [a56-gpu.md](a56-gpu.md)
section 3; the build: [building.md](building.md) section 9, "The A56's guest Mesa".

### 7.3 The Galaxy A56's Metal plug-in (`userland/metal-amd`, iOS 16.5)

`OneiOSRadeonMetal.bundle`: Jesvi-iOS a13e406's Metal device and AIR Metal layer (MIT; `userland/metal-amd/NOTICE`
lists every file taken and changed) for the A56's 20F66 image, built by `userland/metal-amd/air/build.sh plugin`
([building.md](building.md) section 9). The bundle holds `Info.plist` (`CFBundleExecutable` OneiOSRadeonMetal,
`NSPrincipalClass` OneiOSRadeonMetalDevice), `OneiOSRadeonMetal` (the Objective-C device, arm64, iOS 16.5),
`libOneiOSRadeonAir.dylib` (the AIR frontend, Mesa's Gallium and, from the guest Mesa stage's build, radeonsi; loaded
with `dlopen` from beside the executable) and `oneios-target` (`iPhone10,3 20F66`). Metal finds it through the
accelerator the kernel publishes on an amdgpu host (`MetalPluginName` OneiOSRadeonMetal,
`MetalPluginClassName` OneiOSRadeonMetalDevice: [a56-gpu.md](a56-gpu.md) section 5).

Which processes get a device (the plug-in decides, in `-initWithAcceleratorPort:`; a process it declines gets nil, no
device, and keeps the road it has without one, as with NativeAdrenoMetal): every process but `backboardd`,
`mediaserverd`, `PosterBoard`, `AegirPoster` and `WeatherPoster` (Jesvi-iOS's own list of processes kept off this
Metal: [a56-gpu.md](a56-gpu.md) section 4 says why backboardd is). `OneiOSRadeonMetal.clients` beside the bundle (one
process name a line, `*` for all), when it exists, decides instead. `oneios-radeon-backboardd=1` in the boot
arguments gives backboardd the device (a test of the render server on this layer; not shown to work).
`oneios-metal-profile=N` sets the feature profile (Jesvi's `metal_profile=`; default 1).

Its log: os_log subsystem `com.oneios.radeonmetal` (`oneios-tool phone pull-log`), and for its errors, the device's
start and the first two pipelines a kernel text row in `xnuhost.log`: `oneios-gpu-text: PROCESS[PID] RM ...` (hosted
0039's rows; the accelerator's class must start with `AGX` for the kernel to log them).

**Not placed yet.** The image hook (`oneios-tool image tweaks`) places `NativeAdrenoMetal.bundle` for the S24 Ultra
image; no tool places this bundle in the 20F66 image, and the kernel mounts the addon as for the Adreno bundle (hosted 0031), and since hosted 0108 names the
A56 bundle in its lines (`oneios-gpu-addon: .../OneiOSRadeonMetal.bundle/Info.plist ...: visible`, the dyld lines of
`OneiOSRadeon*` files, the clients file named after the published plug-in; a56-gpu.md section 5). `oneios-tool ios gpuaddon` already keeps its name
(`addons/OneiOSRadeonMetal.bundle/...`, `addons/OneiOSRadeonMetal.publish`).

### 7.4 The Galaxy A56's OpenGL ES (`userland/metal-amd/gl`, iOS 16.5)

`OneiOSRadeonGL.bundle` is NegroniGL of the owner's iOSPlus10 (MIT; `userland/metal-amd/gl/NOTICE` lists every file
taken and changed), ported to 20F66 and to the A56. It is Mesa's GLES frontend over the A56's radeonsi (the same K3
screen as the Metal layer, compiled in), built by the guest Mesa stage's hook `userland/metal-amd/gl/build.sh`
([building.md](building.md) section 9). Its purpose: backboardd's CoreAnimation composites on the GPU through its
OpenGL ES renderer ([a56-gpu.md](a56-gpu.md) section 4a).

The bundle holds:
- `Info.plist` (`CFBundleExecutable` OneiOSRadeonGL, `com.oneios.radeongl`, MinimumOSVersion 16.5);
- `OneiOSRadeonGL`, an MH_BUNDLE, arm64, iOS 16.5. It exports libGFXShared's 129 GLD names, the 18 GLI names
  OpenGLES's `eagl_init` binds, `gliTerminateLibrary` and `oneios_gl_probe`;
- `oneios-target` (`iPhone10,3 20F66`).

How iOS finds it:
1. libGFXShared reads the accelerator's `IOGLESBundleName` (`OneiOSRadeonGL` with the kernel's `oneios-gpu-amd-gl=1`,
   which xnuhost adds when the gpuaddon carries the bundle).
2. It loads `/System/Library/Extensions/OneiOSRadeonGL.bundle/OneiOSRadeonGL` (hosted 0031's union of the gpuaddon's
   `addons/`).
3. The bundle points OpenGLES's GLI table at itself (20F66's addresses, checked before they are written).
4. Every EAGLContext of that process is then Mesa's.

Which processes get it (the bundle's gate, once per process):
- every process, unless `OneiOSRadeonGL.clients` beside the bundle (`*`, `NAME`, `-NAME`) says otherwise, or
  `OneiOSRadeonGL.bundle/off` exists (every process closed);
- the screen is radeonsi. Where radeonsi does not open, softpipe (the CPU) stands in for every process but backboardd
  (CoreImage needs a context, [gpu.md](gpu.md) 5.2), and backboardd keeps CoreAnimation's CPU renderer;
- `oneios-gl-softpipe=1` in the boot arguments gives backboardd softpipe too (a test of the EAGL road), and `=0` gives
  no process softpipe;
- backboardd runs a preflight (a triangle and an IOSurface drawn and read back) before it is handed a context.
A closed gate gives the process nil EAGLContexts, as before the bundle.

Its log:
- os_log subsystem `com.oneios.radeongl` (`oneios-tool phone pull-log`), records `SEV CAT message`;
- in `xnuhost.log`, `oneios-gpu-text: PROCESS[PID] RG ...` rows (hosted 0039) for its errors and the first lines of the
  gate, the screen, the contexts, the drawables and the first frame;
- the rate once at the 600th frame, then every 3600th (`GLI 600 frames, N a second since the first; copies: ...`).

The lasting tool `oneios-gl-probe` (built beside the bundle, `$METAL_AMD_OUT/gl/oneios-gl-probe`) loads the bundle in a
shell and prints one PASS/FAIL line: the screen, a triangle, an IOSurface round trip.

**Placed by** `oneios-tool ios gpuaddon OneiOSRadeonMetal.bundle OUT --gl OneiOSRadeonGL.bundle` (and
`userland/metal-amd/air/build.sh addon` when the GL bundle is built). The image itself is not changed.

## 8. What launchd, backboardd and SpringBoard need

| Stage | Needs | Who |
|---|---|---|
| launchd starts | The OS and SystemOS volumes mounted as Apple's root; the dyld cache; AMFI with Apple's three trust caches. Boot tasks with RequireSuccess (fsck, mount phases, data protection, launchd_cache_loader) must succeed: nothing here touches them | kernel, booter |
| Data volume | First start: `newfs_apfs -e -x -v Data` on the store, mount at `/private/var`, the seed unpacked **in the kernel** with its owners and modes, then launchd (`0004-README.md`; booted). The user-space unpacker `oneios-seed` is not used; the hook still places it in `overlay/userland/bin` when the helpers are built. No `/filesystems/fstab` in the tree and no Overprovision volume: section 10 | userland (the seed); kernel (the rest) |
| launchd settles | `disabled.plist` in force (booted: section 10); `unique-chip-id`, MAC addresses, `manifest-properties` in the tree; software AES (or configd waits 5 minutes); no watchdogd | kernel, booter; this part's list |
| keybagd, securityd | Key-store stand-in: no passcode, wrap/unwrap for the keychain, no stash on selector 34, and zero-byte SEP key metadata on selector 93. The `keybags/` directory stays empty. In the hosted kernel since `0022-keystore.patch` (`kernel/patches/oneios-hosted/keystore/README.md`: class keys from a constant, AES key wrap in software, the protection class of a Data file in an extended attribute; **not a security boundary**) | kernel; `data-layout` |
| backboardd | The original IOMobileFramebuffer with a host display behind it; a Digitizer/Touch Screen HID service; the CA preferences of 3.1; backlight properties (iOS 26.5's CoreBrightness crashed on missing `backlight-calibration-parameters`; [U] on 27) | kernel, booter; `preferences` |
| SpringBoard | Identity = iPhone (`oneios-mg` checks it); Setup skipped; migration recorded; watchdogs relaxed; CommCenter and sleepd answering; PosterBoard's store (data-protection class); staged apps and a LaunchServices database that names them (built at the store's first boot, kept from then on by hosted `0043` when it names every app of `/Applications`; a recovery file `com.apple.LaunchServices.error` that a killed session left beside it is removed before launchd by `0060`, or lsd would throw the kept database away, register every app again and so make iconservicesagent draw every icon again; `oneios-ls-state:` and `oneios-icons-state:` lines say what both stores held at boot); the drawn-icon store `com.apple.IconsCache/<UUID>` kept too (iconservicesagent empties it only when its `__cache_info__` names another build or language, the folder is not `_iconservices`' or has an ACL: read in 24A446's iconservicesagent, `-[ISMutableIconCache initWithURL:]`); @3x | all; `preferences`, `launchd-jobs`; kernel |
| Home screen with GPU | Metal plugin placed and trusted; clients list; kernel accelerator publishing `MetalPluginName` | plugin built and placed (`userland/metal`), not run; kernel |

## 9. What is still missing for SpringBoard

1. Done: the run on the real root (all 142 labels of the default policy are in the iPhone's cache) and a PC boot with it (section 10).
2. iOS builds of the helpers (`helpers/build.sh` moved to the toolchain of `docs/building.md` section 9), and their CDHashes in the kernel's owner trust module. Until then the kernel's line `no /private/var/oneios/bin/oneios-init in this seed: no service manager` stays. It is about our own helpers (boot stages on the console, the MobileGestalt check, a debug shell), not about the daemon policy.
3. Done by the kernel: the first-start Data path (`0004`), with the seed unpacked in the kernel.
4. The scale: read and wired (section 5.1), not yet seen. @2x is QuartzCore's own answer; @3x relies on two text fixups. The first SpringBoard frame decides both, and the layout risks of a 480x1040 or 720x1560 point screen.
5. Kernel features of section 6 for this profile (release-kernel, booter).
6. CommCenter without a baseband: in the PC boot launchd refused `com.apple.CommCenter.plist` (`_LimitLoadToDeviceTree baseband`: "cannot be loaded on this hardware"), loaded `com.apple.CommCenter-noncellular.plist` under the same label and CommCenter ran with no exit in the 5 minutes the log covers. Longer runs and SpringBoard's use of it: [U].
7. The Metal plug-in is built for the iPhone's cache and placed (section 7.1), but no boot has loaded it (`docs/gpu.md` sections 5.1 and 7: the kernel side is linked; a boot needs an image set with the bundle and a kernel that trusts its two CDHashes). Until then CPU rendering.
8. Camera, cellular, Face ID, NFC, haptics: idled or disabled, not provided.


## 10. The PC boots of 2026-11-11: what the image and the device tree answer

Two boots under qemu-aarch64 (`docs/building.md` section 5; `out/kernel/24A446/kernel.kc` as it was at 03:28,
sha256 `8ba32d67...`; the image set of 24A446 with this hook's seed). Their logs are in `out/q8/` on the build machine
(`boot1.log`, `boot1-launchd.log`, `boot2-fstab.log`); nothing of this ran on the phone.

### How to read what user space did

launchd writes its own log to the Data volume, `/private/var/log/com.apple.xpc.launchd/launchd.log`: every job it
spawns, every job it refuses and why, and every exit with its reason (`exited due to SIGSEGV`, `OS_REASON_DYLD`,
...), which the console does not show. After a run has stopped:

```sh
apfs-fuse -o ro,vol=2 DATA_DIR/data.img MNT        # the Data volume is the third of its container (index 2)
less MNT/root/log/com.apple.xpc.launchd/launchd.log
oneios-tool image tweaks boot-check --data MNT/root --root OS_MNT/root   # OS_MNT: apfs-fuse -o ro out/image/24A446/os.img OS_MNT
fusermount3 -u MNT
```

`boot-check` exits 1 when a disabled job was started (other than one marked `DisableAllowed = false`), when the
override would not be read (owner, mode) or when there is no launchd.log.

### The daemon policy: in force, as data

No binary and no kernel hook is needed for it. launchd of 24A446 (read in its code, then booted):

- reads `/private/var/db/com.apple.xpc.launchd/disabled.plist` once per boot, after the boot task
  `finish-demo-restore` and before `sysstatuscheck`; with `disabled.migrated` beside it, it does not look for the
  older `/private/var/db/launchd.db/*/overrides.plist`;
- takes the file only when `st_uid == 0` and `st_mode & 022 == 0`; otherwise it goes on with no override and
  logs nothing. The seed has it as root:wheel 0644 and the Data volume of the boot shows the same.

Boot 1, `boot-check` on the Data volume it left (stopped 8 minutes after launchd started; launchd.log covers the first 5):

```
override: 142 jobs disabled; root owns it, mode 0644: launchd reads it
launchd.log: 70 jobs spawned, 54 pending at load
cache: 27 of the disabled jobs want to run at load, 0 of them pending or spawned; of the 93 other such jobs, 46
lookups of disabled jobs that found no service: com.apple.analyticsd (asked by backboardd[55])
no disabled job was started: the policy is in force
```

The cache has 725 jobs. The 27 are those of the 142 with `RunAtLoad` or `KeepAlive` (assistantd,
identityservicesd, imagent, watchdogd, routined, the software update jobs, ...); the other 115 start on demand
and were not asked for. The process count of a boot does not drop against the earlier runs, because those runs
had the same seed: the kernel's line "no service manager" was read as "no daemon policy", which it is not.
launchd refused 18 more jobs by itself ("cannot be loaded on this hardware", "on current os variant").

### `/filesystems/fstab`: the tree must not have it

What reads it in 24A446 (each read in its code):

| Reader | With the node | Without it (what the tree gives now) |
|---|---|---|
| APFS kext, `DT_get_fstab_entries` (behind `sysctl vfs.generic.apfs.edt_fstab`, which is what `getfsent` of libsystem_info reads) | takes the container that holds a System-role volume as the boot container and looks up each entry's `vol.fs_role` in it; a role that is not there fails the whole list (read, not booted), except Data (0x40), whose entry is blanked (booted) | logs `failed to get filesystem entry at: /filesystems/fstab` once per call; `getfsent` returns nothing |
| `/sbin/fsck` (boot task fsck) | `os_env_type` 1: runs `fsck_apfs` on the OS container (15 s under qemu, passed) | `failed to get filesystem info`, `not booting main or diagnostic OS. Skipping fsck on OS container` |
| `/sbin/mount -P 1`, `-P 2` (mount-phase-1, -2) | looks for a Data-role volume in the boot container; with `os_env_type` 1 and phase 2 a missing one is `mount: missing data volume`, exit 66 | `data volume missing, but not required in env: 0`; no entries, nothing mounted; phase 2 goes on to `apfs_boot_util` |
| `apfs_boot_util 2` | only for the exclaves storage path, which a system without exclaves skips | the same |

Apple's node describes one container with the System, Preboot, xART, Data, Baseband-Data, Update and Hardware
volumes. OneiOS has one container per image and a Data store of its own, and the kernel has mounted all of them
before launchd (`0004-README.md`), so there is nothing for the mount phases to mount.

Boot 2 was the test: the same set and Data store, the tree with `/filesystems/fstab` = `os_env_type 1`, Apple's
`system-vol` and `data-vol` entries (a private xnuhost that copies a sidecar's whole subtree; not committed).
Result: fsck ran `fsck_apfs`; mount-phase-1 logged `failed to lookup data volume`, `not required in env: 1` and
`DT_get_fstab_entries:12873: failed to get volume for role: 64`; mount-phase-2 logged `mount: missing data
volume` and the kernel stopped with `panic: mount[8] exited ... exit status 66`.

So: `adt.absent` names `filesystems/fstab` (device profile, boot contract), the booter leaves it out as it does
now, and the one kext line per mount phase is the expected output of this layout, as on UniXNU's boards. Not
tried: a node with entries but no `os_env_type` (it would only silence the line).

### Overprovisioning: nothing to supply

`apfs_boot_util 2` always does it on iOS (`APFSOverProvModel()` in APFS.framework is the constant 2; only a
recovery boot skips it). It takes the container of `/` by `statfs`, which here is the SystemOS image (the union's
top layer: "Found container size of 6157238272 bytes"), reserves 1 % of it (at most 1 GiB) and looks there for a
volume with role 0x2c0, else creates one named `Overprovision`. The image is read-only and hash-checked, so the
creation fails with `e00002c1` and the task's own code goes on ("Ignoring..."). Neither the image set nor the
tree can answer it: the volume would have to be in Apple's image. Nothing is lost: the reserve keeps free blocks
for the NAND of a real iPhone; here the writable store is a sparse file on One UI's file system.

### `tzinit: Unable to locate data; resetting to system partition`

The normal first boot of a volume with no downloaded time zone asset: tzinit finds no `/var/db/timezone/tz_latest`
and points `/var/db/timezone/zoneinfo` at `/usr/share/zoneinfo.default` (the link is on the Data volume after
boot 1). Nothing to supply.

### Seen in passing, for their owners

- The Data volume made by `newfs_apfs -e -x -v Data` has no APFS role (`apfsutil`: "No specific role"), not the
  Data role (0x40). Nothing in these boots asked for it; newfs_apfs has `-R role` and the string "Volume role 0x%x
  is not allowed for an unencrypted volume" (not tried).
- xnuhost's sidecar tree merge (`<kernel>.adt`) copies a node's properties and its children's, not deeper levels.
- launchd.log of boot 1 names the exits the console does not: parsecd, runningboardd and powerexceptionsd with
  SIGSEGV, wcd and SpringBoard (twice in the log's 5 minutes) with SIGTRAP, powerexceptionsd once with the dyld
  assertion `!sMemoryManagerInitialized`, `iomfb_fdr_loader` exit 1.


## 11. What else costs performance or reliability (audit of 2026-11-22)

Inputs: the session folder `out/session-logs/2026-11-22/kbd-debug/` (not in git): iOS's log of the boot
`336E41F9DB7E414ABD4233A338BB9398` (262923 entries, 47.6 min once the times are right: the first item below),
`xnuhost.log` (that boot), `xnuhost-s3.log` and `live5.log` (a later session, host time 7205-8340 s), the
MobileGestalt cache `mg/mg.plist`; the iPhone18,2 tree `out/kernel-inputs/24A446/devicetree.bin` (read with
`xnuloader-inspect adt`, not committed); the root's `System/Library/xpc/launchd.plist` (`oneios-tool image apfs-copy`
of `os.img`). The cache's keys are obfuscated: a key is the first 22 characters of base64(MD5("MGCopyAnswer" + name))
(checked: `ArtworkTraits` gives `oPeik/9e8lQWMszEjbPzng`). A process start shows in the session logs as one
`triggered unnest of range ... of DYLD shared region` line.

| Item | Evidence | Cost | Fix |
|---|---|---|---|
| `ioslog` read the phone's times 52 times too slow | The decoder library converts ticks only for the timebase 125/3 (24 MHz); the phone's is 625/12 (19.2 MHz). The kernel's 10 s `oneios-cpu` lines were 0.19 s apart; `health` said the boot lasted 55 s | every gap, rate and "when" read from iOS's log was wrong (counts were right) | **Done**: `oneios-tool ioslog` scales the times itself (`tools/oneios-tool/README.md` "ioslog"); backboardd's own clock and the 10 s lines now agree with the entries' times |
| Background I/O throttled as on a rotating disk | Each session: `spec_open : ... isssd is (0)` for every hosted disk. XNU then uses periods of 40/85/200 ms (tier 1/2/3) in windows of 25/100/500 ms; the iPhone's NAND gets 5/15/25 ms and its `/defaults` sets `kern.io_throttle_period_tier3` 20, `kern.io_throttle_window_tier3` 100 | a utility or background I/O (indexers, `assetsd`, SQLite writers) slept up to 85 or 200 ms each while a foreground I/O was within the window; a lock they hold is held as long [I: not measured] | **Done**: `/defaults` has the iPhone's effective values (`runtime/loader/src/machine.c`, loader test). **Proposed**: the hosted disk publishes `Device Characteristics` = {`Medium Type` = `Solid State`} (`kernel/patches/oneios-hosted/storage/OneiOSHostedDisk.cpp`), so DKIOCISSOLIDSTATE answers 1 for APFS and the other askers too (kernel build needed) |
| `aonsensed` respawn loop | `live5.log`: 21 starts from 7790 s, every 10-20 s. iOS's log: `exited due to exit(0)`, then `Successfully spawned aonsensed ... because event publisher` at once; its job publishes `com.apple.proximity.launch` (deviceaccessd subscribes). wifid and locationd: `AONSense.isAvailable,false` | an xpcproxy, a dyld launch and a MobileGestalt cache load each 10-20 s | **Done**: daemon policy group `loops`; hosted 0053's default list for an existing Data store |
| `prngseedd` (`seputil --daemonize-reseed`) respawn loop | `live5.log`: 16 starts, about every 10 s; `Successfully spawned seputil because xpc event` (activity `com.apple.prngseedd.reseed`, interval 1800 s). No SEP here | the same per start | **Done**: as above |
| HWModelStr `oneios,xnuhost` | cache `/YYygAofPDbhrwToVsXdeA` = `oneios,xnuhost` (also `GGIIDN/ANr8X2WrgS6nBYQ`); audiomxd `Device tuning directory not found: /Library/Audio/Tunings/oneios,xnuhost`, `Cannot find preset file oneios,xnuhost/Sidetone/...`; atc `deviceModel=oneios,xnuhost` | per-board tables are not found (audio tunings, VAD strips) | Not changed: the board name stays out of `compatible` on purpose (`docs/hardware.md`, "Why not the board name"); hosted 0078 links only the haptics folder (since 0086 also the Actuator's VAD strip, `oneios,xnuhost/VAD/d42_actuator_general` -> `AID8022/VAD/actuator_general`: docs/hardware.md section 5). This boot's audiomxd still had no `/Library/Audio/Tunings/oneios,xnuhost`: check that its kernel had 0078 |
| marketing name `OneiOS guest` | cache `marketing-name` (`Z/dqyWS6OZTRy10UcmUAhw`) and `PhysicalHardwareNameString` (`bbtR9jQx50Fv5Af/affNtA`) = `OneiOS guest`; the iPhone tree's `product-name` is `iPhone 17 Pro Max` | Settings' About; apps that read the name | Proposed (the no-identity `/product`, the parent's) |
| `/product` keys of the iPhone the guest lacks | not in xnuhost's tree without an identity: `oled-display` 1, `display-corner-radius` 8 bytes (u32 62, u32 1: the Pro Max's 62-point corners [I]), `island-notch-location` 144, `device-perf-memory-class` 12 (since 2026-11-29 the opt-in `ONEIOS_MEMORY_CLASS=auto` or a class number writes CoreUI's class of the VM's RAM instead: [booter.md](booter.md) 2.1), `compatible-device-fallback` `iPhone17,2`, `supports-burnin-mitigation` 1, `thin-bezel` 1, `ui-background-quality` 100, `ui-weather-quality` 100, `display-workgroup-interval` 1, `hid-workgroup-interval` 1, `unique-model` `V54AP` (given since 2026-11-22 with the cameras, as "OneiOSAP" from 2026-11-23 and "ONEIOSV54AP" since 2026-12-10: with "V54AP" AVGestalt's webcam answer stopped all audio, and "OneiOSAP" has no digit for CommCenter's hardware-model parser on 24B156, docs/hardware.md section 7), `sub-product-type` and `fdr-product-type` `iPhone18,2` | per key: corner mask, Dynamic Island, cache sizes by memory class [I] | Proposed (the parent's; values in the report of 2026-11-22). The S24 Ultra's own corner radius is [U]: the display helper can read it from Android (`Display.getRoundedCorner`) |
| DeviceColor, DeviceEnclosureColor `unknown` | cache `mumHZHMLEfAuTkkd28fHlQ`, `JhEU414EIaDvAz8ki5DSqw` = `unknown` (iBoot fills them from syscfg; there is none) | colour-keyed defaults [I] | Proposed, low |
| analyticsd retries triald | 23 failed lookups of `com.apple.triald.namespace-management` by analyticsd; 45 `[TrialStateRelay] No sandbox extensions present, attempting to retry`; 138 `Namespace resolver file not present`; triald is in group `base` | analyticsd 10-147 % in the `oneios-cpu` lines; the retry's share [U] | Proposed: an A/B boot with `oneios-enable-jobs=com.apple.analyticsd,com.apple.triald` |
| MobileMail without maild | 1213 errors `EMRemoteConnection ... will re-attempt on daemon re-launch`, 1211 of them in one minute (15:08); Spotlight 5 failed lookups of `com.apple.mobilemail.services.xpc`; maild is in `base` | each send fails at once (no timeout) | none now |
| passd without nfcd | 136 `Failed to re-register with nfcd`, 119 `Unexpected connectionID`; nfcd in `base`, passd kept | fast failures | none now |
| MobileAsset short-term locks, errno 2 | 351 for `com.apple.linguisticdata`, 60 `AppleDepth.MLModel`, 52 `siri.tts`, 11 `search.queryparser` (kbd, Spotlight, cameracaptured, sirittsd, wifid); the file is `/private/var/MobileAsset/AssetsV2/locks/com.apple.UnifiedAssetFramework/<set>/shared_locks/atomic_instance_latest.locker`, a link mobileassetd makes for a downloaded asset set | each lock fails at once; the keyboard's path: `ioslog keyboard` | Not a seed fix: a link with no asset behind it would be a lie to the clients |
| chronod cannot write HEIC | 116 `CMPhotoCompressionSessionAddImage ... (codec: 'hvc1')`, 105 watchdog kills by chronod | blank widgets, retries | Known: the encoder bridge (`docs/hardware.md` 7g), off by default |
| runningboardd `setGPURole ... nil IOGPU device ref` | 123 | fast failures | the GPU path (`docs/gpu.md`) |
| backboardd `swap_wait ... = 0xe00002d5` | 230 lines, all in the first seconds of the boot | boot only | the display path |
| AttentionAwareness in backboardd | 5002 `notify client` lines in 8 minutes (2967 in one), to HomeGrabberView, AppSuggestionManager and sharingd; SpringBoard 2087 `attention client lost event tag is not a number`; events reached the clients 16-26 s after their own time | backboardd's CPU [I]; the delay looks like a result of backboardd's load, not its cause [I] | Proposed: look at it after the asset catalog fix |
| Wi-Fi scans | `scans asked 20 (started 4, reused 16)` | none | nothing to do: the driver reuses scans |
| cfprefsd `Couldn't open ... No such file or directory` | 4287 in the first 11 minutes of the boot, from 791 a minute down to 16 | first reads of absent plists | nothing to do |
| Most threads on the two E vCPUs (s9, 2026-11-22) | `perf: cpuN:` vCPU 0-1 0% idle, vCPU 2-7 85-99% idle in every period; the render server at 20-32 frames a second with 1.4-5.6 ms of GPU time; iOS's log (`s9b-ioslog`): SpringBoard 90 hangs (214.9 s), chronod 126 watchdog kills of widget extensions (`getAllDescriptors`, timelines) | launch and Control Center lag, blank widgets | Hosted `0085`: the Edge scheduler's E -> P edges opened (kernel/patches/oneios-hosted/README.md, "0085") |
| Fitness's first screen is black for about 80-90 s with no network | SpringBoard `scene content state changed: ready` (a first frame), Fitness `Waiting to show onboarding until initial queries complete`; fitcored's Fitness+ queries through AppleMediaServices fail slowly with no network and no storefront (`queryActiveWorkoutPlan ended in 82.3 s`, `fetchServiceSubscription ended in 93.3 s`, `AMSErrorDomain Code=205`), then `is presenting onboarding: 1`. Its failed lookups (amsengagementd, itunescloudd's in-app messages, fairplayd: groups base and hardware) end at once (`error = 3`) | the app looks dead at first launch | Not a render or policy fault. `0085` takes the CPU part out (fitcored and healthd at default and utility QoS were on the E vCPUs); with Wi-Fi the bag loads can answer (not tested) |

### 11.1 LaunchServices' first-boot seeding on a slow phone (Xiaomi Mi A3, 2026-12-01)

Inputs: `out/logs/treble-mia3-0320` (not in git): the Mi A3's Treble standalone session of 2026-11-30 19:33 (24B156,
2.3 h), its `xnuhost.log` and iOS's log (219733 entries), and the earlier `treble-slotb-*` and `laurel*` pulls.

- **What looked like a loop is the first registration, never finished.** lsd ran at 100-155% for the whole session.
  No session on the Mi A3 has ever saved a LaunchServices database (every `oneios-ls-state:` line: the app protection
  store only, or `no LaunchServices database`), so each boot starts lsd's seeding from nothing (`Seeding database with
  UID: 501`): every system app and plug-in is inspected, given its data container (`container_recreate_structure`,
  `container_set_code_signing_info_for_identifier`) and registered. By 21:25 it had 347 apps and 495 extensions,
  about 6 s each; the PC's 24A446 count was 346 apps and 928 plug-ins (kernel/patches/oneios-hosted/README.md "0060"),
  so it needs about 3 h, and a session that ends sooner leaves nothing (lsd saves at the end). Once one session
  finishes, hosted `0043` and `0060` keep the database and the next boots load it.
- **`set_data_protection ... 3→(72) UNSUPPORTED` is not the cause.** It comes once per new container (843 lines for 843
  different containers), from containermanagerd's own check of the volume (`Data protection not supported for
  containers at [/private/var/mobile/Containers/Data/Application]`): the Data volume is mounted without `MNT_CPROTECT`,
  as on the S24 Ultra (the same reason as sqlite's `volume does not support data protection`). MobileInstallation logs
  it and goes on (`Registered bundle status = success`). Per-file classes are kept as an attribute by hosted `0022`
  (`owner-dataprotect`). `Failed to enable fast disk stats ... Code=45` beside it is the same kind (ENOTSUP), once per
  container. No change.
- **The lsd "crash" is a diagnostic.** The corpse at 19:40:38 follows `process lsd [124] crossed memory high watermark
  (16 MB); EXC_RESOURCE`: a report, not a death (lsd kept pid 124). `caught burning CPU` lines (lsd, and spindump
  sampling it) come from the same seeding.
- **Where it ran (the fix).** The seeding is one default-class thread: it ran on the E vCPUs (the A53s, capacity 572)
  while the A73s were 34-77% idle. Since 2026-12-01 xnuhost adds hosted `0115`'s `oneios-cpufreq-classes=0x3c8` on
  this phone only: default and user-initiated threads start on the P cluster (`docs/hardware.md` 1). Proof on the
  phone: `oneios-cpufreq: classes on the P cluster and boosted 0x3c8`, `perf: qos:` default work on cpu4-7, lsd's
  `registered app bundle` lines closer together, and in a later boot `oneios-ls-state:` naming a
  `com.apple.LaunchServices-*.csstore`. Not booted.
- **backboardd at 60% all session** was the motion stream (`docs/hardware.md` 7i): the Mi A3 row now says `sensors-hz=25`.
- Left: the seeding still has to finish once on each new Data store; keep the first session on a new store up until
  iOS's log has lsd's `Noting rebuild statistics` (or `oneios-ls-state:` shows a `.csstore`), and do not return or
  stop it before. Why each bundle costs about 6 s of a core (3 s inspect, 3 s after `Generating identifiers for
  vendor`) is not known; a stack sample of lsd during the seeding (`oneios-tool log stacks --proc lsd`) would say.
