# CLI integration and diagnostics

[Build guide](../building.md)

For command syntax, start with the [CLI index](../../tools/oneios-tool/README.md). This reference covers host tools, device integration and validation examples.

## 10. Rust tools (`oneios-tool`)

See [native restart and temporary patches](phone.md#restart-native-ios-while-one-ui-stays-stopped) for `phone restart-ios`.
For stopped native speaker settings see [phone controls](phone.md#6-on-the-phone).

Use UTF-8 for paths in build environment variables. On startup, `oneios-tool`
drops variables with invalid UTF-8 names and replaces invalid bytes in values
with the Unicode replacement character (U+FFFD). Build subprocesses inherit
these changes. The invoking shell keeps its original environment.

`oneios-tool devices --json` includes [galaxy-s22](../s22.md) for SCG13 and
[redmagic-11-pro-plus](../redmagic.md) for NX809J. Install the updated OneOS app
and stage the matching runtime with its switch scripts. The image picker
offers `24C69` and `24B156`. Check `xnuhost --host-info` on the phone for
the named device and `engine=ikernel metal=required` before switching.
Both profiles retain the untested-device warning.

The `build ikernel jailbreak` target creates and validates the optional Sileo archive.
`phone ikernel install-jailbreak` checks the staged archive's SHA-256 before extraction.
It tries BusyBox from KernelSU, APatch and Magisk in that order, then Android's
`/system/bin/toybox`. Local APK releases include the archive unless
`ONEIOS_SKIP_JAILBREAK=1` is set. See [Android packaging](../releases.md#built-in-setup).

For [saved Wi-Fi selection](../userland.md#import-a-saved-wi-fi-network), build
`oneios-tool build ikernel guest --guest-parts oneios-app`. The UIKit companion links
NetworkExtension and needs the matching xnuhost, switch and return scripts.

### Preview release notes

`oneios-tool release-notes` prints the [public release notes](release.md#public-release-notes) as Markdown to stdout
without building or publishing. Supply both APK fields for the main release when it includes the app.
Use `--kit` to preview the separate SAPD kit body.

```sh
oneios-tool release-notes 0.1.121 --apk-version 0.5.259 --apk-code 388
oneios-tool release-notes 0.1.121 --kit
```

Run `oneios-tool build ikernel guest --guest-parts status-bar` to build just the signed
`guest/usr/libexec/idroid-status-bar.dylib` for [2× notched phones](../userland.md#split-status-bar).
The normal iOS guest set and both release builders include it.

Run `oneios-tool build ikernel guest --guest-parts boot-guard` to build and sign the arm64e
[S25 FE startup guard](../native-runtime.md#s25-fe-springboard-startup) on its own. The full guest
and release builds include it automatically. `oneinstaller` remains a separate opt-in guest part.
Installing its `OneInstaller.app` with `phone ikernel install-guest-app` also links
the helper as `/var/jb/bin/oneinstaller`. See [Jailbreak support](../jailbreak.md).

For a Gunyah build without Docker, use `oneios-tool build gunyah host --no-docker`,
`oneios-tool build all --profile 24C69 --with-gunyah-guest-kit --no-docker` or
`oneios-tool release VERSION --skip-tests --no-docker`. The flag only changes the module compiler.
It keeps all requested host files. Builds without Gunyah modules never require a running daemon.
The native compiler skips module BTF generation if the host lacks `pahole`.

`oneios-tool app install --release v0.1.121` selects a OneiOS release by tag and verifies
the manager APK's SHA-256. See [section 7](app.md#install-the-oneios-android-manager) for the manual
install alongside OneOS, repository overrides and historical app versions. The manager lookup
and download checks are host-tested with fake `adb` and `gh`. No phone boot was performed for this change.

Compressed local tar input is extracted in one pass. The reader drains trailing
padding before checking the decompressor's exit status and leaves no expanded
archive alongside the source.

`fwprep data`, `fwprep job`, `phone ikernel prepare-v54` and `phone ikernel sync-v54`
share the [screen recording preference](../userland.md#screen-recording). No image rebuild
is required for an existing default root. The same stopped-root refresh restores
[missing media services](../port-handoff/fwprep.md#screen-service-repair) from the
original launchd cache. Offline Data and job preparation reclaim
[retired boot directories](../port-handoff/fwprep.md#retired-boot-directories).
Use these commands on stopped roots only. `fwprep locale -root DIR -locale en_GB`
also updates the [stock iPhone 14 sales region](../port-handoff/fwprep.md#gb-locale-on-the-iphone-14-profile).
To unregister the native Wi-Fi service on a stopped root, `out/ikernel/host/fwprep wifi -root DIR -remove`
clears its [links in all network locations](../port-handoff/fwprep.md#wi-fi-service-removal).
Mac registry refresh [repairs the original generated APFS UUIDs](../port-handoff/fwprep.md#mac-volume-identifiers).
On Mac roots, Data and job preparation also seed [desktop preferences](../port-handoff/fwprep.md#mac-desktop-preferences).
With the updated kernel, run `out/ikernel/host/fwprep job -root DIR` on a stopped
Mac root to restore [Shortcuts action listeners](../port-handoff/fwprep.md#mac-shortcuts).

The Rust [firmware preparer](../port-handoff/fwprep.md) validates DeviceTree padding,
IPSW sections, APFS extents and the bounds of each cache slide table and mapping.
`out/ikernel/host/fwprep registry -root DIR`
repairs missing or corrupt registries from the retained DeviceTree. A successful refresh
invalidates stale MobileGestalt files. An up-to-date root keeps its regenerated caches.

The [iDroid source update](https://github.com/tiann/iDroid/compare/b39c8ec7...1a7bdada)
supplies the C++ reference and the [native graphics stack](../port-handoff/gpu-patches.md).
From `tools/oneios-tool`, run
`cargo test --locked -p oneios-tool metal_ikernel_patches_carry_cc_widget_and_clock_fixes`
to check the order, names and source markers of the eight userland Metal2Vulkan patches.
The library and compiler use the prepared Reims Cargo lock, NDK binutils and 16 KiB jemalloc pages.
The iOS and macOS bundles compile `RgfxMpsCaller.cpp`. The camera, microphone and DNS guest
helpers share this source revision. See the [native port ledger](../port-handoff/idroid-1a7bdada.md).
`oneios-tool build ikernel guest --guest-parts tests` also builds `metalrecord`,
`necpclaim`, `abi-necpclaim`, `abi-sendcontrol`, `abi-sockopt` and `abi-exec_pipe`.
The build provides the Darwin 27 declarations missing from SDK 26.5. Run the signed
programs on a staged guest to check results. Cross-compilation alone checks linkage.

`oneios-tool image patches --stage DIR` retains the 16-row format. Its `conf` row
includes `sheng-gpu-addon=0` and service sources staged with `--disable-sapd`.
See [native service checks](../sapd.md) for the expected rows before and after a kit is staged.

Native `phone ikernel prepare-v54` and `sync-v54` select the microphone profile
from the installed or incoming audio driver. See [phone setup](phone.md#6-on-the-phone).
Offline `fwprep camera -microphone` still preserves the original firmware entry.

When preparing a new V54 root from host firmware, the phone tool accounts for
each volume's optional regular `.key` sidecar in the storage check and transfer.
Keep all firmware inputs private and outside version control. Existing roots
continue to use on-device preparation.

For `oneios-tool build gsi image`, install `fakeroot` and `e2fsdroid` alongside
`mke2fs` on Linux. When available, the builder uses them for root ownership
and Android filesystem metadata, including SELinux labels from the base GSI.
Check the resulting image before flashing if either tool is missing.

`oneios-tool build guest sapd --component host,ios` builds both binaries without fetching storefront assets.
Use `--unicorn-tarball FILE` for a local copy of the pinned Unicorn 2.1.4 source archive. Both source builds
use the same verified archive. `--unicorn-src DIR` sets the extraction directory (default `out/unicorn-src`).
iOS uses `DIR/unicorn-2.1.4` and macOS uses `DIR/macos/unicorn-2.1.4`. See [the SAPD build](../sapd.md#the-build).

The report picker passes selected session names to `serve log-bundle` in a
nonempty `include` list with `include_metrics: false`. The runtime rejects an
empty list. Omit the field to request the default bundle. See the
[log bundle protocol](../../tools/oneios-tool/README.md#log).

For an existing SAPD installation, build the current host CLI and run
`oneios-tool phone refresh-addons --sapd-kit out/release-local/0.1.92/kit/stage`
after staging the matching runtime from One UI. Use the trusted kit from the same
release. The command checks each public file in transit and reuses the four
local SAPD assets on the phone. OneOS first replaces stale runtime plug-ins
and then installs the service add-on. Each placement updates the image
manifest and trust file independently. If the second step fails the runtime
refresh can already be installed. Correct the reported error and rerun.
For a first install use the app's kit download.

Rebuild the host CLI for [stopped V54 updates](v54.md#update-a-stopped-native-v54-root),
[native iKernel regression checks](../port-handoff/idroid-next.md#s24-ultra-verification),
[native log pulls, media waits, the media sample, screenshots and network measurements](diagnostics.md#check-a-live-native-takeover)
and [SIM diagnostics](../cellular.md#6-item-3-esim). With dependencies cached, check these
commands offline from the repository root.

```sh
cargo build --locked --offline --manifest-path tools/oneios-tool/Cargo.toml -p oneios-tool
cargo test --locked --offline --manifest-path tools/oneios-tool/Cargo.toml \
  -p oneios-phone -p oneios-ioslog -p oneios-fwprep --lib
cargo test --locked --offline --manifest-path tools/oneios-tool/Cargo.toml \
  -p oneios-tool --bin oneios-tool -- build_ikernel build_all::tests
```

To run just the phone benchmarks and [pairing tests](../port-handoff/kb-fixtures.md),
use `cargo test --locked --manifest-path tools/oneios-tool/Cargo.toml -p oneios-phone --lib -- --test-threads=8 benchmark:: kb::tests`.
This includes the offline Voice Memos and Siri microphone classifiers (`phone benchmark voice-memos`,
`phone benchmark siri`, and `phone benchmark mic-suite`, each supporting `--analyze DIR` for offline log
verification and live phone runs with screenshots and log capture; host-tested, not booted on a phone).
The tests use temporary matcher files. For actual packages, run
`scripts/setup/get-references.sh XnuPrelink` to fetch both the engine and
the 26C5035r fixture used by the two iOS builds.

The `build_ikernel` tests compare the Git index with `IDROID_COMMIT` even without an initialized
submodule. They check that cached archives exclude working edits and validate the GPU manifests.
To rebuild the native Metal library and compiler, run `oneios-tool build ikernel gpu --gpu-parts lib`.
The builder applies the [pinned iDroid Metal patches](../references.md#native-runtime-reference-pin)
in manifest order before the [Android](../../runtime/ikernel-gpuhost/patches/metal2vulkan) and
[userland overlays](../../userland/metal/ikernel-patches/metal2vulkan). When updating the pin, resolve each conflict in the
corresponding patch and skip changes already present upstream. Check the result from a fresh source
cache by setting `IDROID_GPU_SRC` to the absolute path of a new directory under `out/` for the build.

The GPU builder tests also check the Mesa patch list. Rebuild both native parts with
`oneios-tool build ikernel gpu --gpu-parts lib,driver` for the
[Turnip compiler](../port-handoff/turnip-loop-expansion.md) and
[Reims pressure checks](../port-handoff/s26-compile.md). A prebuilt `TURNIP`
override skips compiling the patched driver.

The offline command `out/ikernel/host/fwprep camera ROOT PROVIDER CAPABILITIES.json [-microphone]`
uses the saved firmware profile. Include `-microphone` only with a microphone-capable guest audio driver.

For fresh native iPhone roots, `oneios-tool build ikernel fwprep` builds host and Android tools
with the v31 launchd policy. For an offline copy of a v14 through v30 iPhone root,
`out/ikernel/host/fwprep job -root DIR` updates the cache in place using its stock backup.
Keep the previous cache, disabled plist and prune stamp together for rollback. For an existing
takeover root, rebuilding the host CLI and running `phone ikernel sync-v54` also refreshes baseband
metadata. On the matched S25 Ultra, the updated phone tool restores the stock cellular jobs by
default in `prepare-v54` and honors `native-cellular=0` when migrating existing Data.
Staging a new DNS helper requires the matching [guest build](ikernel.md#native-runtime-build-ikernel-and-phone-ikernel).

Use `oneios-tool phone ikernel rebuild-icons [--restore]` for
[persistent icon recovery](../userland.md#persistent-icon-recovery) with iOS stopped.

Use `oneios-tool phone ikernel storage --json` for the [native capacity](phone.md#native-ios-storage)
in bytes. The phone tool measures the stopped root and iKernel reads that record at launch.
Update both binaries together. The OneOS storage editor calls the same command locally.

Native iPhone takeover runs the following [SAPD preparation](../sapd.md#native-ikernel) automatically.
For an offline upgrade check, use a private scratch directory outside the guest root and image.
Omit `--kit KIT_DIR` when there is no separately staged kit.

```sh
oneios-tool sapd native --image IMAGE --root IKERNEL_ROOT --out SCRATCH_DIR --runtime RUNTIME_DIR --kit KIT_DIR
```

An image GPU add-on containing only compatibility libraries and `addons/oneios-anisetted` still
allows an enabled overlay, staged kit or matching runtime to supply native services. An explicit
SAPD disable still takes precedence. With the installed runtime, even a complete kit, image add-on
or overlay picks up the matching Apple ID library in `payload/lib/liboneios-appleid.dylib`.
An older runtime without it keeps
the verified source copy. The command writes only
`payload/` and `launchd.plist` there. It performs no download, mount or service launch.
Use `oneios-tool phone ikernel status` to check the live listener and inspect the persistent
[native GPU caches](diagnostics.md#native-display-and-service-diagnostics).

The hosted keystore archive generator stages selectors 34 and 93 and the unsupported-selector logging hook in
UniXNU's user client. `kernel/tests/host.sh` checks both replies and the optional AirFair IPC deadline's matcher.
See [the 24B156 migration note](../migration-24b156-2026-12-04.md) for the session boot argument and proof lines.

`tools/oneios-tool` is one binary with the project's host tools in Rust: `sym` (the backtrace symbolizer; it replaced
`scripts/debug/dsc.py`, deleted 2026-11-12), `log` (reads an xnuhost session log, and since 2026-12-09 `log redact`
rewrites a pulled log bundle for a public issue), `image` (`scripts/image/imagetool.py`), `ioslog` (iOS's
own unified log out of a copy of the phone's Data store, without a mount) and `prelink` (all twelve steps of
`kernel/prelink/build.sh`, behind `PRELINK_IMPL=rust`), and `kernel` (the kernel build's own steps: the
board archive generators `kernel gen NAME`, the build record, the records made from the kernelcache, and since 2026-11-13
the drivers' build, the fixup of the linked kernel, the series check and the KDK headers), `package` (the runtime package's
Apple-file check, manifest and archive) and `debug` (the tests' helpers). `image aea-decrypt` (2026-11-21) decrypts the IPSW's AEA images
(the key from Apple's key service, every byte authenticated), on the PC and, as `serve`'s `aea`, on the phone. Since the third Linux round also `phone` (the adb
workflow of section 6: status, stage, sums, switch, return, log, the Data store's copy, and in a session the display
helper's restart, the touch IC's wake and the panel's level; since 2026-11-23 `phone procs`, the process list with CPU
and RAM; since 2026-11-25 `phone qrtr`, whether the sensor hub answers over QRTR, read only;
`phone system-apps` prepares upgrade staging or requests a stock-app registration rebuild in section 6; since 2026-12-05
`phone identity`, the device-identity profile of the session config: show, generate, imei --from-phone, clear,
docs/userland.md 4c), `app` (the fork's app of
section 7: version, doctor, build, install, stage-scripts) and `cycle` (one test cycle: build, tests, stage, switch, watch, hold, return, collect). Since 2026-11-21 also
`image tweaks` (the root tweaks and the image build's userland hook: the port of `userland/roottweak` and
`userland/image-hook`, `apply`, `hook`, `daemons`, `cdhash`, `boot-check`; compared with the Python by
`tests/tweakspy/compare-python.sh`, 33 of 33 the same, before the Python and that script were deleted on 2026-11-21).

`oneios-tool image tweaks cdhash FILE` reports the platform and minimum OS
from a signed Mach-O's build command. It also recognizes the legacy iPhoneOS
minimum version when there is no modern build command.

Since 2026-12-03 also `corefp` (Apple Music Android's libCoreFP.so set: `unpack`, `deps`, `run`, `boot`) and its
`image fairplay-patch` for an already-built set — the App Store/FairPlay story of section 1's `--patch-fairplay`,
[userland.md](../userland.md) 4a — and `image sapd-patch` (the storefront-signing kit of `--patch-sapd`:
docs/sapd.md), which stages the `tools/sapd` Rust service and hakios's Mescal inject library into an
already-built set.
The December 2026 record above covers host testing only. See the [CLI reference](../../tools/oneios-tool/README.md) for current commands.

Downloads (`fetch`, `download`, `zip-get`; README "Parallel ranges") ask for pieces of 8 to 256 MiB, one range
request each; `ONEIOS_FETCH_RANGE_MIB=N` (8 to 256, default 256; another value is ignored) caps a piece at N MiB for a
network that delivers short ranges but throttles long responses (from Clysmic590/OneIOS-s25plus, 2026-11-29).

```sh
cargo build --release --manifest-path tools/oneios-tool/Cargo.toml     # -> tools/oneios-tool/target/release/oneios-tool
cargo test  --release --manifest-path tools/oneios-tool/Cargo.toml     # unit tests, no Apple file
```

To test the patched Metal RT host runtime and the large shader-constant regression:

```sh
oneios-tool build guest metal-rt test
```

Use the Metal reference checkout and pinned nightly in section 9. Install `llvm-as` (LLVM with
opaque-pointer IR support) and `spirv-val` (SPIRV-Tools with Vulkan 1.3 validation), and ensure
both are available to the test runner. Missing tools fail the regression instead of skipping it.
No iOS SDK or phone is needed for this test action.

Since 2026-11-25 also `switches` and `conf`, which the OneOS app's Switches screen runs as root from the staged
runtime's `bin/oneios-tool`. The app uses its line findings and catalog for guided repairs. The catalog is one
list, `runtime/switches` (crate `oneios-switches`), from which xnuhost's own `switches:` line is made; xnuhost's
`config::tests::the_catalog` fails when the two disagree. The runtime package carries it as `lib/switches.json`
(`oneios-tool build package` step 1d). The JSON of each command, the checks and the write rules:
[tools/oneios-tool/README.md](../../tools/oneios-tool/README.md) "switches and conf".

The catalog includes `decoder-av1-seq` as a boolean configuration key. It defaults to `0` globally
and to `1` in the [Galaxy S25 Ultra profile](session.md#staging-and-session-settings). Use `phone conf` to
override it. The app's Switches screen has no toggle for this key.

```sh
oneios-tool switches --json [--runtime DIR]          # every switch: where, kind, values, default, off, group, title, help, phone, warning
oneios-tool conf show FILE --json                    # text, set, boot_args_add, unknown, errors, warnings (a missing FILE is empty)
oneios-tool conf check FILE --json                   # errors block saving, warnings are advisory
oneios-tool conf lint FILE --json                    # alias for check
oneios-tool conf fix FILE NAME=VALUE... [--json]     # repair broken settings with your chosen values
oneios-tool conf set FILE NAME=VALUE... [--json]     # a boot-arg switch into boot-args-add=, a conf one as its own line; all or none
oneios-tool conf unset FILE NAME... [--json]         # back to the default (the line or word removed)
oneios-tool conf write FILE [--force] --json < TEXT  # the whole text, written only without errors (--force: anyway)
oneios-tool conf restore FILE                        # FILE.bak back (the replaced text becomes FILE.bak)
# e.g. the image's overlay on the phone (as root):
#   $STAGE/runtime/bin/oneios-tool conf set $IMAGE/overlay/userland/xnuhost.conf gpu-down=bottom oneios-pool-cut=0 --json
```

If `conf lint` flags a bare `native-cellular`, choose `native-cellular=1` for on or `native-cellular=0` for off.
For example, `oneios-tool conf fix xnuhost.conf native-cellular=1` only replaces a broken assignment.
Supply all necessary fixes together. Unknown, repeated, already valid and ambiguous targets require review.
Any remaining error prevents the write. Pass `--runtime DIR` to check against that runtime's catalog.
The host replay with 0.1.88 reproduced one missing value on line 11 and three advisory warnings.
Fix and restore each reproduced the expected file byte for byte. No phone settings were changed.

Every write is atomic (a temporary file in the folder, the file's mode, owner and SELinux label kept, renamed over
it) and keeps one backup, `FILE.bak`. Exit status: 0, 1 refused (`{"error": "..."}` with `--json`, the file
untouched), 2 a wrong command line.

Optional on Linux: **apfs-fuse** (github.com/sgan81/apfs-fuse, with `fusermount3`), a second APFS reader that
`oneios-tool image apfs-ls`, `apfs-copy` and `ioslog` use with `--apfs fuse`, or by themselves when our own reader
refuses an image (`--apfs auto`, the default); the comparison scripts check our reader against it. Nothing needs
it: our reader reads the sealed volumes and their compressed files, so the dyld shared cache for `sym` comes out of
the image with `oneios-tool image apfs-copy out/image/24B156/systemos.img System/Library/Caches/com.apple.dyld DIR`
(no mount, Linux and macOS).

Rust 1.95 or newer (apk-info-zip 1.1.1 needs 1.95; built with 1.98.0 and 1.99.1); the first build downloads the crates and one git dependency
(macos-unifiedlogs, pinned by commit in `Cargo.lock`). Linux x86_64 and macOS arm64. `oneios-tool --help` and
`oneios-tool TOOL --help` list every command and option (one clap layout for all tools).

### Rust tool integration

| Script | Switch | Effect |
|---|---|---|
| `oneios-tool build image`, `oneios-tool image verify`, `oneios-tool build fetch` | none: Rust only | Fetch, image assembly, VM-backend and mounted-root options, external hooks, tar and macOS APFS seeds, manifest, archive pack and verification run in Rust. Rust writes the fetch `SHA256SUMS` ledger and calls the profile, seed and manifest code directly; it does not start a nested image tool. `scripts/image/build.sh` and `seed-apfs-macos.sh` are retired (README "image") |
| `scripts/image/kernel-inputs.sh` | none needed; `IM4P_TOOL=PATH` forces it | without the `lzfse` program the kernelcache is decoded by `oneios-tool image im4p`; the result is checked against the pinned SHA-256 either way (section 1) |
| `kernel/build-hosted.sh`, `kernel/build-linux.sh`, `kernel/build-macos.sh` | none: Rust only since 2026-11-13 (`ONEIOS_TOOL=PATH` for another binary) | the board archives (`storage`, `board`, `aes`, `keystore`, `net`, `hid`, `audio`, `codec`, `gpu`, `display`) are built by `oneios-tool kernel gen NAME`, which UniXNU's driver runs from `board.toml`, and the VM kernel's build record by `oneios-tool kernel build-record`; the Python generators were deleted after every file they write was compared byte for byte, and their outputs are frozen in `tests/kernelgen/golden/` (README "kernel"); since 2026-11-13 `kernel gen gpu` compiles a staged `DroidVMVirtioGpu3D.cpp` with the GPU report's blob and surface-trail hooks (`staged/gpu.rs` `GPU3D`), and since 2026-11-24 (a56-gpu) a staged `NativeAdrenoAccelerator.cpp` too (`ACCELERATOR`: the Galaxy A56 accelerator's open types and CPU-composition filter, docs/a56-gpu.md 5); since 2026-11-21 `build-hosted.sh`'s two edits of its device copy (the hosted series in `board.toml`, the archives and the defconfig) are `oneios-tool kernel hosted-series` and `kernel hosted-archives`, `kernel/linux/unixnu-layout.sh`'s `xnu-host-cc` is `kernel host-cc` and `kernel/hosted-dev.sh patch` sets the patch's hash with `oneios-tool json set` (inline Python blocks until then; the same bytes: README "kernel"). The kernel build still runs other projects' Python as it is: UniXNU's driver and scripts, Droid-VM's `build-droidvm-gpu.py`, xnu-linux-toolchain's `iig` |
| `kernel/prelink/build.sh` | none: Rust only since 2026-11-12 (`ONEIOS_TOOL=PATH` for another binary) | `oneios-tool prelink` runs all twelve steps; the Python steps were deleted after every step's output was compared byte for byte, and `tests/prelink/compare-golden.sh` checks the chain against a recorded run (the released kernel, since 2026-11-22; the matcher signature is over the Rust matcher and the fixtures, no Python file is read). 14 s instead of two minutes |
| `oneios-tool build package` (and CI) | none: Rust only since 2026-11-13 (`ONEIOS_TOOL=PATH` for another binary) | `oneios-tool package check\|manifest\|archive`: the Apple-file check, `runtime.json`, the archive without GNU tar; since 2026-11-24 the check takes our ad hoc signed iOS plug-ins under `lib/guest/` (a bundle's files with its record's CDHashes) and `runtime.json` names them (`metal`, `camera`; `debug fixture guest-*` makes the tests' signed Mach-Os); `runtime/package/pack.py` was deleted after 91 frozen cases and the 19 package tests gave the same |
| `kernel/tests/host.sh`, `drivers/tests/host.sh`, by hand | none | `oneios-tool kernel series-check`, `kernel hosted-series` and `kernel hosted-archives` on copies of the committed `board.toml` and hosted defconfig, `kernel drivers --check`, `kernel hosted-fixup`, `kernel kdk-headers`, `kernel iig-fix`, `prelink classes\|stubs-check\|unmapped\|port-fixture\|lead-between\|lead-imports`: the scripts of those names were deleted on 2026-11-13 (README, the group 2 section); since 2026-11-23 `kernel/tests/host.sh` also refuses a hosted patch that reads recount's current-thread time with interrupts on, or strips a typed function pointer with `ptrauth_strip` (shell and awk; the two 0095 panics, kernel/patches/oneios-hosted/README.md) |
| `userland/metal-amd/air/build.sh plugin` (the Galaxy A56's Metal plug-in, section 9) | none | `oneios-tool ios sign`, `ios macho-check --arch arm64 --tbd out/ios16-tbd`, `ios gpuaddon`: since 2026-11-24 a bundle folder named `OneiOSRadeonMetal.bundle` keeps its name in the sidecar (`addons/OneiOSRadeonMetal.bundle/...`, `addons/OneiOSRadeonMetal.publish`); every other folder is `NativeAdrenoMetal` as before; since 2026-11-25 `--gl OneiOSRadeonGL.bundle` adds the A56's OpenGL ES beside it (`addons/OneiOSRadeonGL.bundle/...`, no marker) when `out/metal-amd/gl` has it |
| `userland/metal-amd/gl/build.sh plugin` (the Galaxy A56's OpenGL ES, section 9) | none | `oneios-tool ios sign`, `ios macho-check --arch arm64 --tbd out/ios16-tbd` |

`oneios-tool image seed-pack` writes `data.seed`'s members in parallel, each at its own offset (the same bytes as
`imagetool.py`'s; the SHA-256 is the one the trust list pins). `ONEIOS_IMAGE_TIMING=1` prints each phase's time;
`ONEIOS_SEED_SINK=map` (a mapped output, faster on tmpfs) and `plain` (no `copy_file_range`, the macOS path) choose
another way to write the same bytes. The floor and the numbers: README "seed-pack: where the time goes".

### Read saved iOS logs

`ioslog show SOURCE --dyld-cache MAIN` builds missing format strings in memory from a matching
local `dyld_shared_cache_arm64e` and its siblings. Existing `uuidtext/dsc` tables take precedence.
The decoder handles short iOS persona names on a private copy. The archive stays unchanged.
For a [native log pull](../port-handoff/native-pull-log.md) with `--keep`, pass `DIR/native` as
`SOURCE`. For a hosted Data store image use these commands on Linux or macOS without a mount.

```sh
oneios-tool ioslog boots data.img                                   # which boots the log holds
oneios-tool ioslog show data.img --boot last --proc backboardd      # text; -f csv|jsonl -o FILE for a file; times on the
                                                                    #   guest's clock (--library-times: the decoder's, 52x slow at 19.2 MHz)
oneios-tool ioslog checks data.img                                  # counts of the known problems' lines, last boot
oneios-tool ioslog health data.img [--detail] [-o FILE]             # the last boot's hangs, watchdog kills, XPC timeouts, jetsam
                                                                    #   kills, crashes, stuck idle demotions, encode failures,
                                                                    #   VirtualAudio's start (audio), the sensors CoreMotion and
                                                                    #   CoreBrightness use (sensors):
                                                                    #   one line per kind (count, total, longest, top processes)
oneios-tool ioslog health                                           # on the phone itself, as root: the staged data/data.img
oneios-tool ioslog keyboard data.img [--detail] [-o FILE]           # the keyboard's path: key taps by app (downs, ups), hangs,
                                                                    #   asset locks and queries, language models, keyboard layouts
                                                                    #   sent again (tools/oneios-tool/README.md "keyboard")
oneios-tool ioslog haptics data.img [--detail] [-o FILE]            # the path of a haptic, step by step (feedbacks asked, the engine,
                                                                    #   the server, the Actuator's chain, level and device): the first
                                                                    #   step with a 0 is where it stops (README.md "haptics")
oneios-tool ioslog appleid ioslog.txt xnuhost.log [--json] [--detail]  # where an Apple ID sign-in stopped: the steps in order,
                                                                    #   every error's code chain and meaning, the kernel's
                                                                    #   `ikernel: appleid:` lines (README.md "appleid")
oneios-tool ioslog save data.img out/session.logarchive             # the .logarchive the manual steps made
oneios-tool image apfs-checkpoints data.img                         # the store's checkpoints: which pass the checks, and why the others do not
oneios-tool image apfs-check out/image/20F66/os.img [PATH] [-v]       # every compressed file as iOS reads it: exit 1 names the ones it cannot
                                                                    #   (`image verify` of a set folder runs it; README.md "apfs-check")
oneios-tool image udif-raw IN.dmg OUT [--sha256 HEX]               # a UDIF .dmg's Apple_APFS partition as raw APFS (iOS 16's OS image)
```

`oneios-tool ioslog appleid ioslog.txt xnuhost.log` also reports Music
subscription errors from `itunescloudd` and Music. Read the time and process
alongside the account sign-in steps. Brackets group multiple underlying errors
from one entry. The JSON report includes the group boundary and fixed context
labels. See [the S24 Ultra example](../userland.md#apple-music-subscription-lookup-on-the-s24-ultra).

For a Music issue, use a full `oneios-tool phone pull-log out/boot` so both
Music processes are included. Check the Apple Music section of
`out/boot/ioslog-appleid.txt` or the `music` object in the JSON report.
It separates Home failures and app-wide HTTP 403 counts from profile
rejections and library registration errors. The latest `itunescloudd`
flags show whether it recognized a subscriber and had Cloud Library on.
AuthKit throttle counts include all requests. An unrelated background
service failing to create a key no longer marks the account keychain step
as failed.

`ioslog health` gives the numbers that tell lag and heat apart, the same way for every session (the owner's request,
2026-11-15): HangTracer's `Hang detected: N s` per process (count, total seconds, the longest, how many over 1 s),
watchdog kills, XPC timeouts per client and service, the kernel's jetsam kills, crashes (the kernel's corpse lines),
memorystatus' `timed out stuck process`, `CMPhotoCompressionSessionAddImage ... err =`, and (since 2026-11-23) VirtualAudio's
start in audiomxd: `started` (`Ending Deferred Initialization`; 0 means no sound, volume or haptics all session), its
webcam subport, the precondition that failed (file:line and text), `VA Init Status` and the calls refused after it; and
(since 2026-12-06) `sensors`: CoreMotion's `No accelerometer` faults, the HID services it found, CoreBrightness' light
readings and auto-brightness ramps (docs/hardware.md 7i). A count is a number of
log lines. `cycle`'s `collect` and `phone pull-data --ioslog` write the report with its details to
`ioslog-health.txt` and print its lines (section 6). The kinds are one table in
`tools/oneios-tool/crates/oneios-ioslog/src/health.rs` (`KINDS`): a new kind is a new row. The command, its output,
the kinds' texts, what was tested and what was not: [tools/oneios-tool/README.md](../../tools/oneios-tool/README.md)
"health".

Every `ioslog` command says on stderr which checkpoint of the store it read (`... is read at checkpoint xid N ...`)
and which newer ones it skipped and why: a store copied from the phone ends with a killed kernel, so its block 0
is old and its newest checkpoint may be half written. `--checkpoint XID` reads one checkpoint, `--block0` block
0's state. Tested on stand-in images (among them stores whose newest checkpoint is cut off), on Mandiant's test
archives (CSV byte for byte what `unifiedlog_iterator` writes) and on a Data store that iOS's own APFS wrote on
the PC. The first run on the phone's store (2026-11-13) failed with `short read at 1152903912689233920`: fixed
(README "The APFS reader"); **the phone's own store has not been read again since** (it stays on the Mac).

A session's health on one screen (2026-11-22): first which runtime, kernel, image and app made the log
(xnuhost's `versions:` line, v0.1.19 on; a tail of the log has it too), then the boot's stages and their times, then each part of xnuhost, the
bridges and iOS's report lines with its count of lines, its last line and its first problem, the crashes and kills,
the gestures and the `xnuhost E` lines, and how xnuhost ended (the row `how xnuhost ended`: the fork's inner shell's
record, `exit N` or `killed by signal S (NAME)`, from the OneOS app after 0.5.80; booter.md "Log"; and the row `host short
of memory at the end` when xnuhost's last `memory: the host is short of memory` line had no "over" after it, booter.md
2.2 "The host's pressure"). See [booter.md](../booter.md) 2.9b and the `log` section in
[the tool guide](../../tools/oneios-tool/README.md) for the report format.

The Android report form uses `vulkan_frame` from `oneios-tool log summary <LOG> --json` or
`serve` command `log-summary`. True means the latest boot queued a direct Vulkan frame.
False means the marker was absent. A GPU self-test or the hosted profile alone cannot establish rendering.

For a native boot stuck at “Loading kernel”, run `oneios-tool log summary xnuhost-session.log`
on the session from the report ZIP. The `the kernel starts` row tracks the iKernel process start.
An `iKernel lock wait` line shows the first recorded wait in the selected window and whether
the boot reached a first frame. A normal exit after a manual stop can still follow a stalled boot.

For iKernel, `log summary` and the report ZIP's `summary.txt` count processes shed under memory
pressure as jetsam kills. The GPU row includes `gpu-host:` output and the supervisor's exit message.
The summary also shows the first GPU host allocation failure even if an earlier pipeline error
appears in that row. Check the child's status before interpreting xnuhost exit 4. iKernel also
returns that code when the GPU host exits.

For native iOS, inspect the first watchdog kill, abort and breakpoint in the
selected window. In [#469](https://github.com/akshaynexus/OneiOS/issues/469)
the Settings watchdog and launchd abort occurred over 17 minutes apart.
`log summary --json` gives separate deaths and preserves launchd's failing
exit alongside the session status. It does not count a breakpoint alone as
a death. See [the summary guide](../../tools/oneios-tool/README.md) for clean shutdown.

```sh
oneios-tool log summary xnuhost.log                 # the last boot (--all: every boot)
oneios-tool log summary xnuhost.log --since +120    # the rows from 120 s after the boot's start (--since 4900: log second)
oneios-tool log summary xnuhost.log --last 60       # the rows of the boot's last 60 s
oneios-tool log timeline xnuhost.log                # the same stages among every milestone, in the log's order
oneios-tool log perf xnuhost.log                    # the perf tables; host vCPUs with host_wait% (schedstat, 2026-11-23)
oneios-tool log cpu xnuhost.log                     # iOS's CPU by process, the host's vCPUs by QoS and each policy's clocks
```

A pulled log bundle made safe for a public GitHub issue (2026-12-09): `oneios-tool log redact IN... [--out DIR]
[--check]` (details, rules and what was tested: [tools/oneios-tool/README.md](../../tools/oneios-tool/README.md)
"log redact") rewrites every known identifier — IMEI/IMEISV and ICCID (Luhn-checked), MAC (any common separator or
none), UDID (40 hex, and the `8hex-16hex` form of udid-version 2), ECID, serial, MLB, MEID, IMSI, email, public
IPv4 (private, loopback and link-local kept), E.164 phone number, and any value a known identity key introduces
(`SerialNumber:`, `identity-mlb=`, `WiFiAddress:`, ...) — into a stable placeholder (`[imei:1]`; the same original
always the same token, so a redacted bundle stays cross-referenceable). Folders are walked in place; `.log`, `.txt`
and extensionless files are redacted, anything else is copied verbatim and named in `redaction-manifest.txt`
(counts only, never values). `--check` rescans the output and exits non-zero with `file:line` for anything that
survived. The redaction is pattern- and context-based; it covers the standard identifiers but is not a
cryptographic guarantee.

```sh
oneios-tool log redact out/session-logs/2026-12-08/kbd-debug          # the redacted tree in ./redacted
oneios-tool log redact xnuhost.log ioslog.txt --out redacted --check  # files or folders; --check rescans
```

The same job in one step for the app (2026-12-09): `oneios-tool log bundle [--stage DIR] [--include ID]... [--report
FILE] [--no-redact] [--max-bytes B] [--out FILE]` collects a stage's logs, redacts them with one engine, runs the
redact `--check` over every member before it is packed, and writes one zip — the logs under their usual names plus
`report.md`, `redaction-manifest.txt` and `summary.txt`. Over `--max-bytes` the local CLI and
private ZIP export refuse instead of truncating. Omit the option or use 0 to leave private exports uncapped.
With a tracker challenge, `serve log-bundle` packs complete redacted logs with lossless compression. The
combined source logs are bounded at 256 MiB, and the same limit applies to the unpacked redacted ZIP,
including the report, manifest and summary. The compressed ZIP may be up to 100 MB (100,000,000 bytes).
Attested metrics JSON may be up to 64 KiB. The ZIP is streamed as ~64 KiB base64 rows. The stage's log-name table
moved to `oneios-common::logs` for this: one list for `phone log`, `log-list`, `log-summary`, `log redact` and
`log bundle` (README "log bundle" has the rules and the tests).
The app can request only the latest session, all retained sessions within the size budget, or select a single
archived runtime log. A selected archive never includes the current iOS log or settings. Each redacted ZIP
indexes the selected sessions in `summary.txt`, with the runtime version and allowlisted performance
switches recorded at that launch. Missing history is marked as not recorded, never guessed from current
settings. The report can omit structured telemetry independently of the redacted diagnostics.

For opt-in performance sharing, `serve`'s `telemetry-sessions` lists up to 32 closed retained sessions,
newest first. `report-attest` with `performance_only: true` and one listed `session_id` returns attested
FPS, temperatures, battery current and fault counts, and the version recorded for that boot. The picker and
report also use the engine recorded in that session, when available. Supported identifiers are `xnu`
(hosted XNU), `gunyah`, and `ikernel` (iKernel with the xnuhost driver bridge). Older logs without
engine evidence leave the field unset. It never
returns logs, process names, diagnostic messages, or settings. Include the listed
`session_fingerprint` to catch a selection that changed after listing. Oversized logs (over 32 MiB)
and logs without recorded version or performance data are not submitted. The runtime does not upload
anything: OneOS asks the user before sending. A diagnostic-only text report can use
`include_metrics: false` to attest without sharing measurements.

Performance reports accept three numeric version components of up to four digits each, an optional
leading `v`, and one optional alphanumeric suffix of up to 24 characters, such as `0.1.83-boot24fixes`.

Each metrics series includes up to 300 points, sampled across the recorded readings with both endpoints
retained. Aggregates use all eligible readings. The tracker receives elapsed seconds in `duration_s` and
in each sample's `t`. Native iKernel reports use completed panel flips for FPS when available and include
temperature readings from pressure transitions as well as periodic samples. The series use the following fields.

| Object | Aggregates | Sample fields |
|---|---|---|
| `fps` | `avg`, `min`, `max` | `t`, `v` (display flushes per second) |
| `temp` | `soc_avg_c`, `soc_max_c`, `case_max_c`, `battery_max_c` | `t`, optional `soc`, `case`, `bat` (°C) |
| `battery` | `discharge_avg_ma`, `discharge_peak_ma` | `t`, `ma` (signed mA) |

Unavailable aggregates are null. `faults` contains counts for `panics`, `kernel_faults`,
`host_faults`, `host_call_faults`, `host_thread_faults`, `jetsam`, and `crashes`.
`host_faults` is the sum of the two host fault counts. Performance-only reports also include
the recorded `runtime_version`. The attestation binds the exact `metrics_json` string. Diagnostic metrics
also carry `temp.peak_level`, `battery.samples[].state` (with nullable `ma`),
`faults.exit_reason`, `faults.first_panic`, `worked` (subsystem names), `failed` (objects with `part` and
`detail`), and `config` (redacted setting lines where available).

A user crash's neighbourhood in the dyld shared cache (`sym find` from the index, `sym callers` reading the cache;
tools/oneios-tool/README.md "sym"): which image defines a name or sends a selector, and which branches reach an
address. For iOS 16.5 the cache is `out/ios16-cache` (20F66's SystemOS cryptex, `image apfs-copy`); its slide is in the
boot's `oneios-srprot: ... vm_protect A-B` lines (A less the unslid start of the mapping of size B-A):

```sh
ONEIOS_DSC_DIR=out/ios16-cache oneios-tool sym --slide 0x2db08000 0x1c261c58c     # SpringBoard's lr: CI::GLContext::init + 0xcc
ONEIOS_DSC_DIR=out/ios16-cache oneios-tool sym find EAGLContext:                 # the images that send ...EAGLContext: selectors
ONEIOS_DSC_DIR=out/ios16-cache oneios-tool sym callers 0x194c99a00               # the branches to that stub (unslid)
ONEIOS_DSC_DIR=out/ios272-cache oneios-tool sym dis 0x18434cff4 0x60          # 24B156's framebuffer_pixel_format, with the addresses it reads
ONEIOS_DSC_DIR=out/ios272-cache oneios-tool sym find --no-index _ca_debug_options   # a data symbol (the index keeps code only)
ONEIOS_DSC_DIR=out/ios27-cache oneios-tool sym cstr PrimaryScaler                 # where a name stands as a C string (2026-11-25)
ONEIOS_DSC_DIR=out/ios27-cache oneios-tool sym ptrs 0x1f5fdcb7c                    # the words that point at it (selrefs, CFStrings)
ONEIOS_DSC_DIR=out/ios27-cache oneios-tool sym refs 0x256d8f92e                    # the adrp pairs that form it, named
ONEIOS_DSC_DIR=out/ios27-cache oneios-tool sym dis 0x2ad2b51e4 0x10                 # 16 instructions, with branches, pages and strings named
ONEIOS_DSC_DIR=out/dsc-24B156 oneios-tool sym imm --image CMCapture 1395           # the movs that load an assert's line (BWGraph.m:1395) (2026-12-06)
ONEIOS_DSC_DIR=out/dsc-24B156 oneios-tool sym imm --image CMCapture 0x62786338     # a FourCC ('bxc8'), built by movz + movk
ONEIOS_DSC_DIR=out/dsc-24B156 oneios-tool sym stub _resolveFormats:                 # the objc_msgSend$ stub of a selector, for `callers`
```

Standalone arm64/arm64e Mach-O binaries (such as daemons, frameworks, and dylibs outside the shared cache) can be
inspected directly with `oneios-tool sym macho` (`tools/oneios-tool/README.md` "sym macho"):

```sh
oneios-tool sym macho sections FILE                    # segments and sections with VMA, size, and file offset
oneios-tool sym macho strings FILE --grep PAT          # __cstring / __oslogstring / C-string literals with CFString VMAs
oneios-tool sym macho imports FILE --grep PAT          # __auth_stubs / __stubs VMA -> imported symbol name
oneios-tool sym macho xref FILE TARGET [--limit N]     # single-pass __text xref scan (VMA, symbol, or string + CFString)
oneios-tool sym macho dis FILE VMA [COUNT]             # bounded pure-Rust disassembly (yaxpeax-arm, default 40 instructions)
oneios-tool sym macho read FILE VMA [COUNT] --width 8  # dump u32/u64 words with PAC/chained-pointer and vtable annotations
```

A kernel panic of a session (`panic(cpu N caller 0x...)`, also when the console lost its first letters: `anic(cpu 0 caller 0x...)`, the fault's pc and lr, the `frame 0x...` lines), named in
the `kernel.kc` that ran and the `xnu.macho` it was prelinked from: member and segment, function + offset,
file:line and inlined frames. The first call for a pair of files builds an index under `out/ksym-index/` (2 to 9 s);
later calls take milliseconds:

```sh
oneios-tool sym kernel xnuhost.log                                  # or: oneios-tool log panic xnuhost.log
oneios-tool sym kernel --kc out/kernel/24B156/kernel.kc --kernel out/kernel/current-hosted/xnu.macho xnuhost.log
oneios-tool sym kernel --slide 0x2ff9000000 0x200454c094            # an address of the running kernel, by hand
```

Without `--kc` and `--kernel` (or `ONEIOS_KC`, `ONEIOS_KERNEL`) it takes the newest `out/kernel/*/kernel.kc` and
the `xnu.macho` its prelink record names, says which and their SHA-256, and warns when the two do not belong
together. File:line needs the kernel's DWARF: the object files of the build tree that `xnu.macho`'s debug map names
(as `kernel/build-hosted.sh` left them when `xnu.macho` was linked), or a dSYM (`--dsym`). Compared with
`llvm-symbolizer` on three Linux-built kernels; **not yet run on a panic log from the phone** (README "sym
kernel": the address rules, the comparison, what was not run).

### Android app requests

The OneOS app runs the iOS steps on the phone through one
process it starts as root once per flow: a request per line on standard input, JSON lines back (progress with
bytes, percent and ETA, the room needed, a refusal's reason in plain words). One request runs at a time, the others
wait; a request is stopped by a `cancel` request, by the end of the app's pipe, by SIGTERM or by the idle timeout,
and a stop removes what the request wrote. The work runs in a bounded number of threads at nice 10 to 19, never in
a realtime class, and pauses or stops at the case's and the battery's limits (the thermal bridge's named files).
The protocol, every command and what is not in it yet (the root tweaks; the image build's own steps are
`make-image` and the AEA decryption is `aea` and `make-image`'s `decrypt` step, both since 2026-11-21): [tools/oneios-tool/README.md](../../tools/oneios-tool/README.md) "serve". The same requests run from a
command line (a PC, a test, a measurement on the phone):

```sh
oneios-tool serve --stage DIR --request '{"id":"1","cmd":"sums","dir":"DIR/image"}'     # the stage's SHA-256 check
oneios-tool serve --stage DIR --request '{"id":"1","cmd":"apfs-copy","image":"DIR/image/os.img","src":"/usr","dst":"DIR/work/usr"}'
oneios-tool serve --stage DIR --request '{"id":"1","cmd":"cpu"}' --request '{"id":"2","cmd":"log","markers":true}'   # phone cpu, phone log: the local forms
oneios-tool --jobs 4 --nice 15 image apfs-copy IMAGE SRC DST      # every command that runs alone: its threads and its nice value
oneios-tool prelink build --kernel K --kernelcache C --profile P --reviewed F --pairs F --stubs F --xnuprelink DIR --out DIR
                                                                  # kernel/prelink/build.sh's steps in one process (the phone has no bash)
oneios-tool image build PROFILE --indir DIR --out SET --no-tweaks --xnu XNU --repo . --kernelcache -
                                                                  # the image build steps in one process (serve's make-image)
tools/oneios-tool/tests/prelink/compare-build.sh                  # KERNEL=...: `prelink build` and serve's `prelink` against build.sh
adb shell su -c 'sh /data/local/tmp/serve-on-phone.sh'            # the measurement on the phone (tests/phone/serve-on-phone.sh; not run yet)
```

For Android arm64 it builds with the NDK (README "For the phone itself": 14.6 MB stripped). **Nothing of it has run
on the phone**: tested on stand-in inputs (21 tests that start the process, 12 checks on the stand-in phone) and,
on the Linux PC, on the real image set and kernel. There, with 4 CPUs: the APFS copy of 486 MB onto tmpfs 1.39 s
with one thread and 0.59 s with four (the same tree); the stage's SHA-256 check of eight 150 MB files 5.39 s and
1.53 s (the sums are `sha256sum`'s); `prelink build` 11.65 s where `build.sh` takes 13.71 s (the same `kernel.kc`,
`ffbe95f7...`, and the same 24 files). The disk and one large file's SHA-256 bound the rest (README "Measured on
the Linux PC").

`oneios-tool mcp` serves phone controls over stdio. For typing, a copy of the server executable reads
the text from a private pipe and uses the native keyboard link. Other actions use `oneios-tool phone`
commands. Each phone command, including the typing worker, has a 120 s deadline
for execution and output collection, with a 1 MiB limit each for stdout and stderr. On timeout the
server stops the command's process group. Run `cargo test -p oneios-mcp` from `tools/oneios-tool`
for the synthetic tests. See [the CLI README](../../tools/oneios-tool/README.md) for setup.

### Job progress

See [progress reporting](../../tools/oneios-tool/commands/progress.md) for text, JSON and AK Code settings.

Keep the thread environment intact when launching a build. For an AK Code server bound to a local network
interface, the reporter verifies the local connection against `T3CODE_HOST`, `T3CODE_PORT` and the progress URL
before sending the session token. The URL alone cannot authorize a non-loopback address.
