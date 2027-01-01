# Release package reference

[Release guide](releases.md) · [Release checklist](agent-workflows.md#releases) · [Public notes](building.md#public-release-notes)

Use the manifest to verify the runtime, session ABI and image formats.
The section on excluded files applies to every published artifact. Older examples
identify the version and environment used for each measurement.

[Exclusions](#what-is-never-in-a-release) · [Companion kit](#the-sapd-kit) · [ELF checks](#what-a-release-must-be-able-to-load) · [Manifest](#runtimejson) · [Versioning](#versions) · [Mac builds](#building-a-package-on-a-mac) · [App integration](#how-the-oneos-fork-consumes-it)

## What a release is

A [release job](release-pipeline.md#ci-and-releases) can publish the following assets and their checksums.

```
oneios-runtime-<version>-arm64.tar.zst             the runtime package (this repository's code)
oneios-runtime-<version>-arm64.tar.zst.sha256      one sha256sum line: "<64 hex>  <file name>"
oneios-tool-<version>-android-arm64                the package's bin/oneios-tool by itself, with the runtime (from
oneios-tool-<version>-android-arm64.sha256         the release after v0.1.9; for a developer's adb push)
OneiOS-<versionName>-debug.apk                     the OneiOS Android manager from app/
OneiOS-<versionName>-debug.apk.sha256              one sha256sum line
```

A tag push releases both. A dispatch can release the runtime only or the APK only; a release without the runtime is
never marked latest, because the app's runtime download reads `releases/latest` and refuses a release that has no
`oneios-runtime-*-arm64.tar.zst` (the fork's `OneiosReleases.parse`). The updater checks the APK separately
using the app version in the [public release notes](building.md#public-release-notes). Both local releases
and CI use `oneios-tool` to add that version line when an APK is present.

OneOS checks the OneiOS releases for app and runtime updates and shows release notes in What's New.
Starting with Android app 0.5.271, when both updates are available, the combined update prompt
offers the app first. Automatic runtime updates wait for the app update or your choice of **Later**.
In OneOS, open the iOS screen and choose Hardware options for supported switches and device defaults.
The iKernel selection verifies both the kernel and GPU host against the staged artifact hashes.
Starting in 0.1.85 the [first native switch](building.md#first-ikernel-switch-on-iphone182-24b156)
can prepare a missing default iPhone18,2 24B156 root from the installed image.
[OneOS 0.5.180](https://github.com/akshaynexus/OneOS/pull/25) adds **Repair iKernel** to
the incomplete-installation warning. Tap it to review the cause and confirm repair in One UI.
**What root said** shows the copyable reason. Install the [matching runtime](https://github.com/akshaynexus/OneiOS/pull/305)
for in-place cache repair without replacing iOS user data. Host-tested only.

**OneOS report guidance (unreleased).** The app pin includes [OneOS #31](https://github.com/akshaynexus/OneOS/pull/31):
manual reports that mention Apple ID or FairPlay in **What’s broken?** show a known-issue warning before preview.
The draft stays intact so the reporter can remove those details and report a separate bug.

**Native iOS 27.3 update (unreleased).** Pair the
[updated OneOS APK](https://github.com/akshaynexus/OneOS/commit/fa6445dedcf42c6bf8b10ec2383d5a38671fd00c)
with a [runtime containing `phone ikernel update-v54`](https://github.com/akshaynexus/OneiOS/commit/3aa7129739339a24d4611edde700b9c2984c041f).
The app can offer
**Update to iOS 27.3** for a prepared native iPhone18,2 installation
on iOS 27.2.1 (24B156). If the installed tool predates this feature,
OneOS checks for a newer runtime first. The installer fetches the pinned
Apple firmware directly on the phone. Budget about 11.9 GB of downloads
and 36 GiB of free space plus room for a separate copy of the guest's data.
The old native installation and the hosted XNU image are retained.
The [migration checks](https://github.com/akshaynexus/OneiOS/commit/159b3239cee96e29e12d5f04474aaed3aa4ac128)
verify the signed companion, compare both copied Data volumes
with the originals and record the system and disk exchange for recovery
after interruption. A failed comparison blocks the switch. OneOS explains
first-boot setup and warns that removing iOS deletes both native copies.
After verification the user can switch to 27.3 or stay in One UI.
See the [app protocol](../oneos/interface.md#native-ios-273-update).
The Android debug APK and arm64 tool built successfully. Host checks
identified both builds, rejected a mismatched device tree and stopped
an update with insufficient storage before the download. A full update
from OneOS has not been run on a phone.

[OneiOS 0.1.92](https://github.com/akshaynexus/OneiOS/releases/tag/v0.1.92)
pairs [OneOS 0.5.183](https://github.com/akshaynexus/OneOS/commit/8dad4d68b19357cb350dcc134ce98af99ca2cf17)
(Android version code 312) with the [matching SAPD kit](https://github.com/akshaynexus/OneiOS/releases/tag/sapd-kit-0.1.92).
Install the APK and update the runtime from One UI. Let OneOS prepare the
guest if prompted. Keep the current image, data and configuration.

- **S24 Ultra graphics.** The [Turnip shader cache](https://github.com/akshaynexus/OneiOS/commit/811498c0)
  persists across sessions. [BackBoard pacing](https://github.com/akshaynexus/OneiOS/commit/a9f8cc6d)
  limits pending work when display swaps fall behind. The experimental
  [Reims change](https://github.com/akshaynexus/OneiOS/commit/590ae462) orders window reads
  after accepted GPU writers. Its independent speed benefit was inconsistent.
- **Runtime and memory.** [iKernel](https://github.com/akshaynexus/OneiOS/commit/3b818b87)
  answers valid empty IOSurface transaction queries. The [GPU host](https://github.com/akshaynexus/OneiOS/commit/3762ebbf)
  checks free memory without allocating under pressure. [GPU reclaim and planar texture fixes](https://github.com/akshaynexus/OneiOS/commit/ba34d34e)
  address idle allocations and the pipeline format reported in [#319](https://github.com/akshaynexus/OneiOS/issues/319).
- **Display and app.** [#322](https://github.com/akshaynexus/OneiOS/pull/322)
  recovers SM8850 modesetting with an active CRTC.
  [#321](https://github.com/akshaynexus/OneiOS/pull/321) preserves the latest session
  when the telemetry preview lacks the engine name.
- **Tools.** [Transition benchmarks and Metal2Vulkan](https://github.com/akshaynexus/OneiOS/commit/e3f99e25)
  cover rapid app launches, Home and Control Center. The builder
  [replays individual Metal patches](https://github.com/akshaynexus/OneiOS/commit/563c4f83).
  [`phone prune`](https://github.com/akshaynexus/OneiOS/commit/8025167f)
  previews obsolete 24B156 backups and byte-identical image copies. Removal
  requires explicit names. Selecting `kernel.prev` discards the previous kernel fallback.
- **S24 Ultra validation.** The published [build](https://github.com/akshaynexus/OneiOS/commit/07760262)
  ran on SM-S928B with 24B156 on 15 December 2026. The app switch reported
  version code 312. The [phone log](gpu.md#s24-ultra-release-check-on-15-december-2026)
  showed `memory pressure: PSI reclaim armed`, `sapd-native: ready (image add-on)`,
  `first flip committed` and Home. Two Control Center cycles completed.
  The measured windows averaged 100 KMS commits/s opening and 95 closing.
  Case and SoC peaks were 35.7 °C and 95.4 °C. One UI returned in place
  with SELinux enforcing. Login, App Store downloads and sustained 120 FPS
  remain unverified.
- **Host tools after tagging.** [Refresh an existing SAPD kit](https://github.com/akshaynexus/OneiOS/commit/043e087b)
  from the matching release and [check Control Center evidence](https://github.com/akshaynexus/OneiOS/commit/b8f7f9da)
  even when repeated layouts are missing. Both commands were checked against this
  installation or its logs. Build the host CLI from main to use them.
- **Open reports.** The
  [S25 Ultra Settings failure](https://github.com/akshaynexus/OneiOS/issues/324)
  and [S24 Ultra sound and wallpaper report](https://github.com/akshaynexus/OneiOS/issues/325)
  still need reproduction on the affected phones. GPU memory pressure was
  present in the reports. Neither the audio symptom nor a device reboot
  has been established as a consequence of that pressure.

[OneiOS 0.1.91](https://github.com/akshaynexus/OneiOS/releases/tag/v0.1.91)
pins [OneOS 0.5.182](https://github.com/akshaynexus/OneOS/commit/ed15409e076f56edc8b2eaf6260f12fc595520c5)
at Android version code 311. The app update includes troubleshooting guidance.
Install the runtime update while iOS is stopped to pick up the fixes. Existing
images and settings can stay in place.

- **Graphics memory.** [Turnip](https://github.com/akshaynexus/OneiOS/commit/9b014a1007c45872d8dddc247220ca1d7def6361)
  avoids expanding large optional shader loops. [Reims](https://github.com/akshaynexus/OneiOS/commit/249d2bad9233f918b3670fac9f74b779649664e2)
  checks available memory before the first speculative render finish and can
  reclaim unused heap pages while compilation is still in progress.
- **Power.** [Native boost handling](https://github.com/akshaynexus/OneiOS/commit/d93d141450a754c5e21f245447b1cd942026d4c5)
  releases temporary CPU and GPU minimums at critical case or battery heat.
  GPU activity alone cannot renew the boost indefinitely. Maximum clocks and
  compiler worker counts are unchanged.
- **Validation.** The [S24 Ultra graphics test](port-handoff/s26-compile.md)
  ran the three graphics binaries on a development runtime and returned to One UI.
  The [power change](port-handoff/ikernel-power.md) was host-tested separately.
  The reporting [S25 Ultra](https://github.com/akshaynexus/OneiOS/issues/314)
  still needs verification under memory pressure. The complete release was not phone-booted.

[OneiOS 0.1.90](https://github.com/akshaynexus/OneiOS/releases/tag/v0.1.90)
pins the [merged OneOS 0.5.181 source](https://github.com/akshaynexus/OneOS/commit/9f6ab699cd68c2a2033b746b11e3be0979363ff0)
at Android version code 310. [OneOS #26](https://github.com/akshaynexus/OneOS/pull/26)
adds a **Live switch log** while One UI is still running. It shows the current
check, extraction counts and late refusals. **Copy details** and **Share**
use a filtered summary of the current attempt. The full switch log is a
separate option and can contain older sessions. The app defers its extra
status check while iKernel prepares the guest. **Edit file** checks drafts
and offers explicit values for incomplete switches such as `native-cellular`.
The [CLI repair commands](../tools/oneios-tool/README.md) also keep a backup.
The [configuration editor](https://github.com/akshaynexus/OneiOS/pull/313)
also works with the 0.1.88 runtime catalog. Host tests, S24 Ultra log replay and
APK signature and content checks passed. Phone UI verification is pending.

The same runtime adds [missing launchd repair](https://github.com/akshaynexus/OneiOS/pull/309)
for standard 24B156 installations, [shared storage reporting](https://github.com/akshaynexus/OneiOS/pull/311)
for the native iPhone Data volume and [rear camera flashlight selection](https://github.com/akshaynexus/OneiOS/pull/310)
on the base Galaxy S25. These changes have host coverage. The [GPU changes](https://github.com/akshaynexus/OneiOS/pull/312)
include [S24 Ultra measurements](port-handoff/s26-compile.md) from a development build.
The pressure threshold was never reached during that session. The [reconnect fix](port-handoff/gpu-host-reconnect.md)
was host-tested separately.

Release checks require the switch script, Android tool, V54 profile and five core guest
files alongside the native binaries and Reims bundle. OneOS installs the matching helpers
before native takeover on new and existing default V54 roots. No separate download is
needed for DNS, AirPlay policy, audio, camera or GPS. SAPD remains a separate opt-in kit.
The [S25 Ultra failure](https://github.com/akshaynexus/OneiOS/issues/299)
was reproduced at the filesystem boundary. The repair is host-tested only.
Users who opt in can choose to share eligible retained performance sessions as well as future
sessions. Each retained run uses its recorded engine and version when available.
The updated OneOS app keeps the latest session selected when the bounded preview has no engine.
The runtime can still identify the engine from the full log during attestation. This change
has JVM test coverage only.

The runtime package:

The format is the one the OneOS fork reads (`oneos/interface.md` section 1): a zstd frame (level 19, 8 MiB
window) around a ustar archive of regular files, `runtime.json` first, no top folder.

| In the package | What |
|---|---|
| `runtime.json` | manifest, below |
| iKernel GPU files in `bin/`, `lib/`, and `lib/guest/reims-graphics.bundle/` | With `--with-ikernel`, required Reims host library and shader compiler, Turnip, the Vulkan shim and four hooks, and the signed guest graphics bundle. Packaging checks the architecture and guest wire version and rejects an incomplete stack. Non-Adreno hosts use their vendor Vulkan driver. |
| `bin/xnuhost`, `bin/ikernel`, `bin/ikernel-gpuhost`, other `bin/*` | the booter, native `ikernel` runtime binaries (GPL-3.0-or-later ports of `tiann/iDroid`, built and staged by default in `.github/workflows/release.yml` and `oneios-tool release` via `oneios-tool build package --with-ikernel`), and helpers, arm64 Android, built from `runtime/Cargo.toml`, `runtime/ikernel/Cargo.toml`, and `runtime/ikernel-gpuhost/Cargo.toml` by `oneios-tool build runtime --with-ikernel` (cargo, linked by NDK 28.2.13676358's clang; [runtime/RUST.md](../runtime/RUST.md)). Without a runtime workspace: a placeholder (`runtime/package/placeholder-xnuhost.rs`, built by rustc alone, 1104 bytes; the C one was 968) that prints `xnuhost: not built yet ...` and exits 2. `bin/oneios-gunyah` (static, built when `runtime/gunyah/Cargo.toml` is present or required with `oneios-tool build package --with-gunyah`, which `.github/workflows/release.yml` and `oneios-tool release` use by default, [gunyah.md](gunyah.md)) is included when staged and recorded as `"gunyah_runner": "bin/oneios-gunyah"` in `runtime.json` (omitted when absent) |
| `lib/guest/ikernel/24B156/usr/local/lib/liboneios-passcode.dylib` | Optional native software passcode library for local packages. The native guest package checks the Mach-O type and signing identity before staging it. Use [the opt-in build](building.md#native-runtime-build-ikernel-and-phone-ikernel) to include it. |
| `bin/gpuctl`, `bin/bridgectl`, `bin/wifictl`, `bin/brightctl`, `bin/batteryctl`, `bin/thermalctl`, `bin/sensorctl`, `bin/displayctl, `bin/camctl`, `bin/encctl` | the phone checks, each a tool of its own that runs as root with One UI up (`docs/gpu.md`, `runtime/bridges/README.md`, `runtime/bridges/brightness/README.md`, `runtime/bridges/battery/README.md`, `runtime/bridges/thermal/README.md`, `runtime/bridges/sensors/README.md`, `runtime/display/README.md`, `runtime/bridges/camera/README.md`, `runtime/bridges/encoder/README.md`). The fork's **Hardware checks** screen runs them from the staged runtime (`oneios_root.sh check <id>`, the fork's `docs/oneios.md`) |
| `bin/oneios-tool` | the Rust tools (`tools/oneios-tool`) for `aarch64-linux-android`, linked for API 30 by the NDK's clang and stripped (`oneios-tool build package` step 1b, [building.md](building.md) section 4). The OneOS app runs it as root from the staged runtime, one `oneios-tool serve` per flow (`oneios_root.sh tool`, [../oneos/interface.md](../oneos/interface.md) section 9) |
| `lib/profiles/*.toml` | this repository's IPSW profiles (`profiles/`: the members' names, sizes and hashes, no Apple file), and its host records (`profiles/host-*.toml`: what is known of each host phone, read by no code; the S24 Ultra's names every model number, the SM-S928W too), for the phone's `oneios-tool serve` `fetch`: the OneOS app's Make iOS image fetches the IPSW's members with `$STAGE/runtime/lib/profiles/ios-27.3-iPhone18-2.toml` by default (27.2.1 and 27.0.1 remain selectable), and on a Galaxy A56 with `ios-16.5-a56.toml` (iOS 16.5 20F66, Apple's pins since 2026-11-23; docs/a56.md; `runtime/package/test.sh` checks it is packed) (a package path has no comma; `oneios-tool build package` step 1c) |
| `lib/switches.json` | (since 2026-11-25) xnuhost's switch catalog, `oneios-tool switches --json` of the tree the package is made from (`oneios-tool build package` step 1d; the list is `runtime/switches`, from which xnuhost's `switches:` line is made): every switch of [switches.md](switches.md) with its rule, default, off value, group, title, help and phone state, and every other key of xnuhost.conf with its rule. The OneOS app's Switches screen reads it with `bin/oneios-tool switches --json --runtime DIR` and changes the image's `overlay/userland/xnuhost.conf` with `bin/oneios-tool conf` ([tools/oneios-tool/README.md](../tools/oneios-tool/README.md) "switches and conf"); `runtime/package/test.sh` checks it is packed, version 1, and reads back as the tree's catalog. About 38 KB |
| `lib/devices.json` | (since 2026-12-03, enriched 2026-12-07) host-phone manifest (`oneios-tool devices --json`): per-device models, SoCs, platforms, `takeover`, `tested`, user-facing `note`, supported `images`, and top-level `images` catalog (`24C69`, `24B156`, `24A446`, `20F66`). Also committed at the repo root (`devices.json`) for offline/pre-stage fetch |
| `lib/checks.json` | (since 2026-12-07) hardware-check catalog (`oneios-tool checks --json`), paired with `oneios-tool checks classify <id> --exit N\|--timeout S --kv` invoked by `oneios_root.sh check` so tool-specific stdout parsing stays in OneiOS |
| `lib/kb/<build>/*` | (since 2026-12-07) prelink pairing files (`kb.json`, `profile.toml`, `reviewed.json`, `pairs.json`, `stubs.json`, `lead.json`, `user.json`, `match/fixtures/*`) for each supported Apple build (`24A446`, `24B156`, `24C69`), indexed in `runtime.json` under `"kbs"`. Replaces the ~42k lines previously bundled inside the OneOS APK (`assets/kb*`) so runtime updates carry their own pairing updates |
| `scripts/*` | `runtime/scripts/*` (`scripts/oneios_switch.sh` and `scripts/oneios_return.sh`, mode `0755`), installed atomically into `$STAGE/` by `oneios_root.sh` on runtime staging/switch |
| `kernel/xnu.macho`, `kernel/xnu.macho.build.json` | the XNU that `kernel/` builds from Apple's open source, and its build record. Only when a kernel was built |
| `kernel/gpuaddon`, `kernel/<build>/gpuaddon` and their `.cdhashes` | (since 2026-11-28, issue #86; `METAL_BOOT_ADDON=1` given to `oneios-tool build package`, which `oneios-tool release` sets) each Metal plug-in of `lib/guest/` plus `camera/H9ISP.mediacapture` plus the three in-tree `BSD-2-Clause-Patent` compatibility shims and FairPlay companion (`addons/liboneios-appleid.dylib`, `addons/liboneios-activation.dylib`, `addons/liboneios-location.dylib`, `addons/liboneios-fairplay.dylib`, built via `oneios-tool build guest compat` and signed with `oneios-tool ios sign`) as a boot addon (`oneios-tool ios addon --metal ... --camera ... --compat ...`, NGPUADD2, about 9.7 MB) with its `.cdhashes` list (including all four companion CDHashes): xnuhost hands the one for the image set's build to the kernel when the set has no `kernel.kc.gpuaddon` and trusts all listed CDHashes automatically, so a runtime update replaces the Metal plug-in, capture plug-in, and compatibility shims atomically ([gpu.md](gpu.md), "A runtime update brings its plug-in"; hosted `0031`, `0090`) |
| `lib/guest/NativeAdrenoMetal.bundle/*`, `lib/guest/NativeAdrenoMetal.build.json`, `lib/guest/camera/H9ISP.mediacapture`, `lib/guest/NOTICE` | the guest's own iOS plug-ins (since 2026-11-24, when `oneios-tool build package` is given `METAL_DIR` and `CAMERA_DIR`; `oneios-tool release` builds them from HEAD): the Metal plug-in as `userland/metal/build.sh` leaves it, with its build record (target, CDHashes, the sources' pins), and the capture plug-in. Our builds from source, linked against stubs of the SDK, signed ad hoc; no Apple code (the check below). The phone's Make iOS image seeds them into the image it makes when the bundle's `oneios-target` is that image's ([image-format.md](image-format.md), "The Metal plug-in of an image made on the phone"). `lib/guest/NOTICE`: the licences of the sources (metal2vulkan GPL-2.0-or-later or LGPL-3.0-or-later, Mesa MIT and the rest of its LICENSING.md, NativeMetal, NativeAdreno, AdrenoPM4 MIT, Droid-VM-UniXNU, NativeMobileDisplay BSD-2-Clause-Patent; their texts from `external/`) and where their source is (URL and commit). About 36 MB unpacked |
| `lib/guest/OneiOSRadeonMetal.bundle/*`, `lib/guest/OneiOSRadeonGL.bundle/*` and their `.build.json` | the Galaxy A56's GPU plug-ins for iOS 16.5 (since 2026-11-25, when `oneios-tool build package` is given `METAL_AMD_DIR`, step 3c; `oneios-tool release` builds them from HEAD, or `--metal-amd-dir DIR`, or leaves them out with `--no-metal-amd`): the Metal layer of Jesvi-iOS on Mesa radeonsi and the OpenGL ES layer (iOSPlus10's NegroniGL), each with its build record (`oneios-tool ios bundle-record`: target `iPhone10,3 20F66`, the CDHash of each Mach-O, the sources' pins). Beside the Adreno plug-in, never instead of it; checked by the same rule (our own ad hoc signed iOS code only, each file the CDHash its record lists). `lib/guest/NOTICE` adds Mesa's, Jesvi-iOS's (MIT), iOSPlus10's NegroniGL (MIT) and libdrm 2.4.133's (MIT) notices and sources. On the phone, Update the kernel (and Make iOS image) puts them into an iOS 16.5 set as `kernel.kc.gpuaddon` with their CDHashes in its `owner-trust.json` ([a56-gpu.md](a56-gpu.md) 6). About 37 MB unpacked |
| `NOTICE`, `LICENSE`, `LICENSE.ikernel` | licences (`LICENSE.ikernel` carries the GPL-3.0-or-later text for `bin/ikernel` and `bin/ikernel-gpuhost` when packaged with `--with-ikernel`); with a kernel, the APSL notice (`kernel/NOTICE.kernel`) |

## What is never in a release

Nothing of Apple's: no IPSW, no kernelcache, no cryptex or disk image, no trust cache, no kext, and no kernel
collection (the source-built XNU prelinked with Apple's kexts). Those are the **image set**, which each owner
builds on their own machine from Apple's restore files (`scripts/image/`), and which the app imports from a file.

`oneios-tool package` (`tools/oneios-tool/crates/oneios-package/src/pack.rs`; it was `runtime/package/pack.py` until
2026-11-13, and refuses exactly what that script refused: 91 frozen cases, `tools/oneios-tool/tests/packagepy`)
enforces this on every package, and `runtime/package/test.sh` tests it:

- by name: `kernelcache*`, `*cryptex*`, `.ipsw`, `.dmg`, `.aea`, `.img`, `.im4p`, `.img4`, `.kc`, `.trustcache`,
  `BuildManifest.plist` and the rest of `.gitignore`'s firmware names. Linux kernel modules (`*.ko`) are allowed: the
  Galaxy S25 Gunyah host modules go in `lib/gunyah` ([gunyah.md](gunyah.md) section 9);
- by content: IMG4/IM4P containers, AEA archives, disk images, dyld caches, and **every Mach-O**;
- the one Mach-O allowed is our own XNU: an arm64 `MH_EXECUTE` with a build record next to it
  (`<name>.build.json`) written by `oneios-tool kernel build-record`: `builder` is `oneios-kernel`, `sha256` is the file's,
  `prelinked` and `kernelcache_kexts_added` are false, `apple_binary_inputs` is empty. A kernel collection
  (`MH_FILESET`) is refused with or without a record.
- our iOS plug-ins under `lib/guest/` must be thin arm64 `MH_DYLIB` or `MH_BUNDLE` files signed ad hoc for iOS
  with an identifier outside `com.apple.*`. A file of `NAME.bundle` must have the
  CDHash that `NAME.build.json` beside the bundle lists for it. The Metal bundle goes whole (its `oneios-target`
  and a record of the same target), the capture plug-in only with it. On the bundle the laptop built on
  2026-11-24 (main c62f974) and on the capture plug-in the check passes; `oneios-package`'s tests and
  `runtime/package/test.sh` part 5 refuse a `com.apple.*` library that is not ad hoc, an executable, an unsigned
  library, a bundle file whose CDHash is not its record's, and a bundle without its record or target.
- the V54 kit also permits exactly two signed arm64e executables under `lib/guest/ikernel/24B156/usr/libexec/`.
  The packager checks the path, Mach-O type, signing identity and implementation marker of `idroid-dns`
  and `ikernel-gpsd`. Only the OneiOS GPS bridge uses the stock service identity `com.apple.gpsd`, with
  the `com.apple.gpsd.ikernel` dispatch marker. The audio bundle, its plist and the camera library also
  have fixed paths. The companion under `Applications/OneiOS.app/` has one
  signed arm64e executable with identifier `org.oneios.ControlCenter`, a matching
  Info.plist and two PNG icons. The package uses `-2x` and `-3x` in the icon
  names to fit the Android importer. The native installer restores `@2x` and
  `@3x`. An incomplete kit fails packaging.

A refusal ends with exit code 3 and no package. CI also refuses firmware-like names, Mach-O files and files over
5 MiB in git (`.github/scripts/check-tracked-files.sh`), and a package with a member outside `runtime.json`,
`NOTICE`, `LICENSE`, `bin/`, `lib/`, `scripts/` and `kernel/xnu.macho` with its record (the runtime job, which never
checks out the fork's tree `app/`).

**The APK** carries no package set, no system image and no firmware: nothing of Apple's, Samsung's, Google's or
OPPO's. The build packs the Android package sets only with `-Poneos.packSets=true`, which CI never passes; the app
downloads them by SHA-256, and the iOS image set is imported by its owner. The APK keeps its files
content-addressed (`assets/oneos/files/<sha256>`) and names them in its own lists (`assets/oneos/sets/<set>.sha256`,
and `scripts.sha256` for the session scripts). `.github/scripts/check-apk.sh APK app/app-android/packages` (the apk
job, before the upload) unpacks every entry of the APK, prints its `assets/` with their sizes and, for a
content-addressed file, the name its hash has in those lists, and refuses it (exit 3) when an entry:

- has the SHA-256 of a package set's file (the fork's `app-android/packages/<set>.sha256` lists, 373 files on
  2026-11-15; `OneOSGuest.apk`, the fork's own in-guest app, excepted);
- has, itself or by its hash in the APK's lists, a firmware, image or OTA name: Apple's (as above), `.img`,
  `.simg`, `.erofs`, `.ext4`, `payload.bin`, `.new.dat`, Samsung's `.tar.md5`, `.pit`, `.lz4`, `sboot*.bin`, OPPO's
  `.ozip`, `.ofp`, `.ops`, an image's `.apex`, `.odex`, `.vdex`, `.oat`, or a `.tar`. The sole exception is the
  model-card asset `oneos_devpics.tar`, pinned to SHA-256
  `8fc2c066c9a92862e1c1fad73ca1849144e824be44ecfecbbdecfb76d4b6b03c`; it contains only 66 PNG/WebP device
  pictures. A changed archive hash stays blocked until its contents are reviewed;
- is a Mach-O, an IMG4 container, an AEA archive, a dyld cache or an Android sparse image, or from 1 MiB an ext4,
  erofs or APFS volume or a `.dmg`. A `CAFEBABE` file is a fat Mach-O only when its next word is under 45; a Java
  class has its version there (kotlinx-coroutines' `DebugProbesKt.bin` at the APK's top, which the first run
  refused, is one);
- is over 64 MiB (the largest real entry, the debug `guest_manager.apk`, was 45,548,812 bytes in the first run;
  the first version of the check had 32 MiB and refused it).

Tested on stand-in APKs (2026-11-15, Linux): one made of the fork's `switcher/assets` and root scripts passes, and
so do a Java class, a 45 MB file and a file with `OneOSGuest.apk`'s listed hash; one each with a `system.img`, a
sparse image, a Mach-O, a fat Mach-O, an AEA file, an Odin `.tar.md5`, an `.ozip`, an ext4 volume, a 70 MB file, a
file whose hash a set list names, and a file that the APK's own list names `vendor_boot.img` is refused. On the
real APK (fork 0.5.14, versionCode 143, 2026-11-15): the first run (43705081715) refused it for the two
false refusals above; with the fix, run 43710905603 passes it: 3310 entries, every content-addressed file named
by the APK's `scripts.sha256` (the largest `guest_manager.apk`, 45,548,812 bytes), no set file among them.

## The SAPD kit

Native runtime packages carry the [SAPD session support](sapd.md#native-ikernel) in
`bin/oneios-tool`, `bin/xnuhost` and `bin/ikernel`. Update all three together. The runtime
uses the enabled kit already placed in the owner's image. Its generated scratch directory,
the guest launchd cache and Apple assets must stay outside release staging.

The SAPD kit is a release asset of its own, `sapd-kit-<VERSION>.tar.zst` with its `.sha256`, on the release
`sapd-kit-<VERSION>` of `akshaynexus/OneiOS`. It is not part of the runtime package and not part of the APK.

Why it is separate:

- **Licence.** `sapd-ios` is OneiOS's `tools/sapd` (MIT), but it links Unicorn 2.1.4 statically, and Unicorn's own
  code is GPL-2.0. A binary that links it is distributed under GPL-2.0, which the MIT runtime package does not carry.
- **The existing rule.** Standalone SAPD is not a public runtime release content (the top of this file); the kit is
  how a phone gets it, on request, instead of every runtime user carrying it.

What the archive holds. `oneios-tool release`'s kit lane calls `oneios-tool build kit VERSION`, which runs
the existing builders (`oneios-tool build guest sapd --component ios,inject` for the phone signer and the inject
and compatibility dylibs; no host binary and no asset component; `oneios-tool build guest anisette` for the
on-device Anisette/ADI provider and `fpdec`; then `oneios-tool build helpers core` for the
signed arm64e service manager), stages the members, checks them, packs the stage with the Rust archive helper and
`zstd -19`, and verifies the archive with the phone's own `kit-fetch` reader. The same command is a lane of
`oneios-tool build all` (`--no-kit`, or `--no-sapd`, leaves it out):

| In the archive | What |
|---|---|
| `sapd-ios` | the phone's storefront-signing and Absinthe/NAC service, a signed arm64 Mach-O for iOS |
| `oneios-anisetted` | the on-device Anisette/ADI provider (`:6969`) with in-process `fpdec`, when built |
| `lib/libhakios-mescal.dylib`, `lib/libhakios-store.dylib` | the inject libraries, built from hakios's pinned sources with OneiOS's compile-time fixes |
| `lib/liboneios-fairplay.dylib`, `lib/liboneios-appleid.dylib`, `lib/liboneios-activation.dylib`, `lib/liboneios-location.dylib` | OneiOS's FairPlay companion and the three compatibility shims (`liboneios-appleid.dylib` includes `OneiOSSignInCompat.mm`) |
| `oneios-init` | the signed arm64e service manager |
| `oneios-oslog` | the live os_log helper, only when the helpers build made one |
| `NOTICE` | the licences below |

Apple's four SAP files (`CoreFP`, `CommerceKit`, `CommerceCore`, `CoreFP.icxs`) are not in the archive and are
never in a release: the phone fetches them itself from Apple's OS X 10.9 update package and checks each one's size
and SHA-256 against the pins of `tools/sapd/src/assets.rs`. `oneios-tool sapd kit-fetch --out DIR [--release TAG]`
does both halves: it downloads the kit and its `.sha256` from the release, checks the digest before it unpacks
anything, unpacks only the kit's own files, then fetches and verifies Apple's four files into
`DIR/sapd-home/Library/Caches/ipatool/sap/apple-assets-v2/`. It writes nothing outside `DIR`, which must be absent
or empty, and prints one `@@KIT file: PATH SHA256 BYTES` line per file written and then `@@KIT placed: N files`;
`@@KIT none: WHY` (exit 0, nothing written) when no `sapd-kit-*` release is published; `@@KIT error: WHY` (exit 1)
when something is refused; exit 3 for a wrong command line.

The notice the archive carries: `tools/sapd` is MIT / GPL-3.0-or-later, carries the MPL-2.0 Absinthe/NAC engine
from `UniXNU/AppleAuthStore@ceacc01` and GPL-3.0-or-later per-device NAC identity / IPSW locator work from
`tiann/iauth@88c16e9`, and links Unicorn 2.1.4 (GPL-2.0) statically; `oneios-anisetted` (`userland/anisette`) is
MIT with `fpdec` MPL-2.0 (from `UniXNU/AppleAuthStore@ceacc01`) and links `apple-auth` v0.1.3 (MIT) and MbedTLS
3.6.2 (Apache-2.0 OR GPL-2.0-or-later); the hakios inject sources are MIT for hakios's own work and APSL-2.0
where they extend XNU; the compatibility shims under `tools/sapd/compat` are BSD-2-Clause-Patent with MIT AuthKit
Anisette / FairPlay guards from `UniXNU/AppleAuthStore@ceacc01` and GPL-3.0-or-later iOS 27 sign-in/sign-out hooks
in `OneiOSSignInCompat.mm` and store machine hooks in `OneiOSStoreMachine.mm` from `tiann/iauth@88c16e9`. `xnuhost` also links the shared BSD-2-Clause-Patent AWDL core,
whose attribution and license are in the runtime archive's `NOTICE`. `oneios-init` and `oneios-oslog` are
OneiOS's `userland/helpers` (MIT).

The kit release is a pre-release, so it never becomes `releases/latest`, which the app reads for the runtime
package. Its notes carry the same linked changelog block as the main release (`## Changelog since <previous tag>`,
one linked line per commit, and the full-diff link), the kit description, and a line saying the kit is host-tested
only. The kit lane fails the release when the kit cannot be built or uploaded; `--no-kit` leaves it out, and the
release notes then say so.

## What a release must be able to load

A package with a library or a dynamic helper that Android's linker would refuse is refused too (exit code 3, no
package). `oneios-tool build package` runs `runtime/package/elf-check.sh` on the stage, after `oneios-tool build runtime` (which runs
it on its own stage, and fails when the check does) and before the manifest: every NEEDED library of every dynamic arm64 ELF file
(`bin/liboneios-display.so`, `bin/oneios-audio`, `bin/oneios-camera`, `bin/camctl`) must be one of the NDK's API 30
stubs or a library in the package, and every undefined symbol must be defined by one of the file's NEEDED libraries
([building.md](building.md) section 4 has the rule, the check and its tests). The host tests also verify that
`bin/oneios-drm-blit` uses `/system/bin/linker64`, reading the full program header before matching the interpreter.
The package refusal names the file, the symbol and the library that has it:

```
bin/liboneios-display.so: symbol ANativeWindow_getBuffersDataSpace is in none of its NEEDED libraries (NEEDED: libandroid.so, libm.so, libdl.so, libc.so); it is in libnativewindow.so
package: refused: Android cannot load a file of the package (the lines above; runtime/package/elf-check.sh, docs/releases.md)
```

That is the library of `1f7dd1f` (PR #15): it linked, and the phone could not load it (2026-11-14: the display helper
ended with `UnsatisfiedLinkError`, the panel stayed on the OneOS splash). No tagged release has that commit
(`git tag --contains 1f7dd1f` is empty; the last tag is v0.1.8); the phone ran a build of `main`.
`runtime/package/test.sh` makes such a library (`runtime/package/elf-fault.rs`, built by rustc as a cdylib with the
NDK's clang, without `-z defs` and without `libnativewindow`), puts it in the display helper's place and expects the refusal. The check reads the files only: what it
cannot see is in [building.md](building.md) section 4.

## runtime.json

```json
{
  "format": 1, "name": "oneios-runtime", "version": "0.1.0", "arch": "arm64",
  "session_abi": 1, "image_formats": [1], "xnuhost": "bin/xnuhost",
  "git": { "commit": "<40 hex>", "dirty": false },
  "min_oneos_fork": "0.4.74",
  "placeholder": false,
  "kernel": { "path": "kernel/xnu.macho", "build_id": "...", "sha256": "...", "xnu": "xnu-12377.121.6",
              "profile": "ios-27.2.1-24B156", "record": "kernel/xnu.macho.build.json" },
  "files": [ { "path": "bin/xnuhost", "size": 1234567, "sha256": "<64 hex>", "mode": "0755" } ]
}
```

The first seven keys and `files` are the fork's format 1. When optional `bin/oneios-gunyah` is staged (`oneios-tool build package --with-gunyah`, [gunyah.md](gunyah.md)), `"gunyah_runner": "bin/oneios-gunyah"` is also emitted right after `"xnuhost"` (omitted completely when absent so existing manifests stay backward-compatible). Added by this repository: `git` (the commit the
package was built from; `dirty` when `runtime/` or `kernel/` had uncommitted changes), `min_oneos_fork`
(`runtime/package/min-oneos-fork`: the lowest version of the fork that can run this package; the oneos agent
raises it when the session ABI or the package layout changes), `placeholder` (true while `bin/xnuhost` is the
placeholder), `kernel` (null without one), `metal` (`{"bundle": "lib/guest/NativeAdrenoMetal.bundle", "record":
"lib/guest/NativeAdrenoMetal.build.json", "target": "iPhone18,2 24B156", "cdhashes": [...]}`, null without one) and `camera`
(`{"path": "lib/guest/camera", "cdhash": "..."}`, null without one): what the phone's `serve make-image` takes; and `metal_a56`
(since 2026-11-25: `{"target": "iPhone10,3 20F66", "metal": {"bundle": "lib/guest/OneiOSRadeonMetal.bundle", "record": ...},
"gl": {"bundle": "lib/guest/OneiOSRadeonGL.bundle", "record": ...}, "cdhashes": [...]}`, null without them): the Galaxy A56's
GPU plug-ins, of which the phone makes an iOS 16.5 image's `kernel.kc.gpuaddon` ([a56-gpu.md](a56-gpu.md) 6). `files` lists every file except `runtime.json`.

Two iOS builds in one package (supported since 2026-11-25): `kernels` lists every kernel, the default's
first, each the `kernel` object plus `build`. In the current layout this is
`[{"path": "kernel/xnu.macho", ..., "build": "24B156"}, {"path": "kernel/24A446/xnu.macho", ...,
"record": "kernel/24A446/xnu.macho.build.json", "build": "24A446"}]` (`[]` without a kernel).
`metals` and `cameras` list every plug-in target, the default's first; the secondary files are
`lib/guest/24A446/NativeAdrenoMetal.bundle` and `lib/guest/24A446/camera`, each `cameras` entry
with its bundle's `target`. `kernel`, `metal` and `camera` name the default (24B156); consumers must
read these records instead of assuming the older 24A446-default layout. Selecting 20F66 preserves
its 24A446 kernel and pairing files. `oneios-tool build package` takes the others
from `KERNEL_MORE_DIRS` and `METAL_MORE_DIRS` (its header); `oneios-tool release` passes them (below).

## Versions

- `N.N.N` (semantic versioning) for releases, `N.N.N-suffix` for pre-releases (`0.1.0-rc1`); the tag is `v` + version.
- A tag push is the whole release: the tag fires `release.yml` and every job after it runs by itself; a hand
  `workflow run` dispatch only picks the runtime or the APK alone.
- The APK's versionName and versionCode need no hand bump: `app-android/app/build.gradle.kts` reads the fork's git
  history (the commits since OneiOS 0.1.10's fork commit on top of 143 for the code, the same count in the name's
  patch number), and the apk step only checks the code grew past 143 (`AppUpdate` compares codes).
- The CI caches the pinned NDK, the Rust toolchain and cargo between runs (`actions/cache`): the first run after a
  change to the pin or `Cargo.lock` saves them, the next runs restore in seconds and skip the installs.
- 0.x while nothing boots. The minor number goes up when the session ABI, the image format or the kernel-to-booter
  interface changes; the patch number for everything else.
- `session_abi` and `image_formats` are what the fork checks at run time. A package with a new `session_abi` needs a
  new fork: raise `runtime/package/min-oneos-fork` in the same commit.
- The kernel has its own identity, the **build id** `xnu-<xnu version>-<profile>-<first 12 hex of the series hash>`
  (`oneios-tool kernel build-record`). The same sources, patches and configuration give the same id on any machine.

For the OneOS APK, the archive-name check permits the hash-pinned `oneos_devpics.tar` PNG and WebP
illustrations asset at its content-addressed path. Package-set hash checks and content checks
still apply.

## Building a package on a Mac

`oneios-tool build package VERSION` runs on a Linux x86_64 PC (as CI does) and on a Mac.
Component selection is explicit: `runtime [--with-gunyah] STAGE`, `phone-tool VERSION STAGE`, or `catalogs STAGE` builds just that input; `all VERSION` (or only `VERSION`) assembles the complete package.
Independent runtime and phone-tool builds share the available CPUs with bounded job counts.
The phone-tool build uses the NDK's `llvm-ar` for its native Android dependencies.
On a Mac it takes the NDK from
`$HOME/Library/Android/sdk/ndk/28.2.13676358` (the revision is checked as on Linux) and builds with its
`darwin-x86_64` tools (the Rust builders select the host toolchain; cargo's linker `runtime/ndk-cc` retains its host fallback). The archive is always written by
the Rust `oneios-tool package archive` implementation (formerly `pack.py archive`): the same ustar layout, owner 0:0, time `SOURCE_DATE_EPOCH`; for the same files its
bytes equal GNU tar 1.35's (checked 2026-11-12). Each `.sha256` keeps the standard two-space `<hash>  <file name>` line.
The Apple-file checks are the same `package check` code. The earlier 19-test suite passed on the Mac with `pack.py` and on Linux with the first Rust command.
The current assembler suite passed **39/39 on Linux**, including a repeated-build byte comparison and every optional input above; it has **not been run on a Mac** and did not use a phone. The phone binaries built on the Mac had the same SHA-256 before and after the port's source
changes; they were not compared with a Linux build of the same commit.

```sh
runtime/host-tests.sh                                  # every runtime host test (in Apple's container on a Mac)
oneios-tool build package 0.1.7-dev                  # -> out/release/oneios-runtime-0.1.7-dev-arm64.tar.zst
```

## How the OneOS fork consumes it

1. Takes the latest release of `akshaynexus/OneiOS` (or a pinned tag), downloads the `.tar.zst` and the `.sha256`.
2. Checks the SHA-256 of the archive, unpacks it, and checks every file against `runtime.json` (size, SHA-256, mode);
   a file that is not listed, or a listed file that is missing, refuses the whole package.
3. Stages it as `/data/local/tmp/oneios/runtime/` and starts `runtime.json`'s `xnuhost` with the command line of
   `oneos/interface.md` section 4. With the placeholder the start ends at once with exit code 2 and the fork returns
   to One UI: that is the download-and-verify test.
4. "I have the file" in the app takes the same `.tar.zst` from storage (a build before a release: `oneios-tool build package
   0.1.0-dev`, then `adb push`).
