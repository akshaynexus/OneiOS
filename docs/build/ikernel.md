# Build native iKernel

[Build guide](../building.md)

Run `oneios-tool build ikernel` to build the Rust runtime and GPU host. Use [native updates](v54.md#update-a-stopped-native-v54-root) for an installed guest.

## Native runtime (`build ikernel` and `phone ikernel`)

For a standalone Mac guest, `ikernel --root DIR --casefold-volume /Users/darwin/Fold /guest/program`
can publish a separate mount identity for an existing Linux casefold directory.
All parents must be ordinary, case-sensitive directories. This option never changes
host flags. The default path and attribute queries already report per-directory
case sensitivity. See [Mac casefold volumes](../../runtime/ikernel/PORTING.md#mac-casefold-volumes).

On hosts known to permit `openat2`, `ikernel --root DIR --direct-lookup /guest/program`
allows [symlink-free direct lookup](../../runtime/ikernel/PORTING.md#optional-direct-mac-lookup)
for a Mac guest's writable trees. Omit this flag under older Android syscall
filters. It is off by default. Directory handles on sealed macOS System already
reuse their canonical names for bulk listings and directory changes.

`oneios-tool build ikernel [TARGET...]` builds the native iOS runtime artifacts into one output folder (default
`out/ikernel`, override `--out DIR`), sharing caches under `out/ikernel-cache` and using all available CPUs by default
(`oneios-tool --jobs N build ikernel` or `JOBS=N` limits them).

```sh
oneios-tool build ikernel                                        # default: rust + gpuhost -> out/ikernel/bin/{ikernel,ikernel-gpuhost}
oneios-tool build ikernel all --skip gpu                         # standard targets except GPU
oneios-tool build ikernel fwprep                                 # Rust oneios-fwprep -> bin/fwprep (Android) + host/fwprep
oneios-tool build ikernel guest --guest-parts dns,camera,ultra-island,oneios-app
oneios-tool build ikernel jailbreak
oneios-tool phone ikernel install-jailbreak # after return to One UI
oneios-tool build ikernel guest --guest-parts netbench           # Android and iOS TCP comparison -> bench/
oneios-tool build ikernel guest --guest-parts passcode --out out/ikernel-passcode # experimental signed iOS passcode library
oneios-tool build ikernel gpu [--gpu-parts sources,lib,host,record,driver,bundle,bundle-mac,native-metal]
oneios-tool build ikernel guest --guest-parts audio-mac,dns-mac,mac-input  # macOS guest bundles (macOS or Linux cross-compile with MACOS_SDK) -> guest-mac/
oneios-tool build ikernel ref [--src DIR]                        # C++ reference ikernel (NDK CMake + Ninja) -> bin/ikernel-ref
```

`oneios-tool build all --with-jailbreak` also builds the Sileo setup archive. The phone installer
defaults to `out/ikernel-cache/jailbreak/jb.tar.gz`. Use `--replace` only to back up and replace
a managed root. The normal refresh preserves package state. Android uses `--local` with the APK
asset on stdin. Build the Apps tab and its user-app installer together with
`oneios-tool build ikernel guest --guest-parts oneios-app,installer`. Check `xtool sdk status`
and `swift sdk list` on a cross-build host. Standalone OneInstaller is optional.
The shipped installer omits debug symbols so Linux cross-builds do not require `dsymutil`.

The jailbreak bundle includes a guest `uicache` shim. Its `-p APP.app` mode mounts and registers a package
app during a native iKernel session. Update both the runtime and jailbreak bundle to use this mode.
See [Jailbreak support](../jailbreak.md).

| Target | What | Output (under `--out`) |
|---|---|---|
| `rust` | Rust `runtime/ikernel` (`aarch64-linux-android`, static) | `bin/ikernel` |
| `gpuhost` | Rust `runtime/ikernel-gpuhost` (`aarch64-linux-android`) | `bin/ikernel-gpuhost` |
| `fwprep` | Standalone GPL-3.0-or-later `fwprep` from `tools/oneios-tool/crates/oneios-fwprep` (or iDroid's Go `tools/fwprep` with `--fwprep-ref`) | `bin/fwprep`, `host/fwprep` |
| `guest` | Select any of `audio,camera,clipboard,dns,gpsd,ultra-island,vpn-auth,boot-guard,status-bar,camera-zoom,oneios-app,oneinstaller,installer,tests,netbench` with `--guest-parts`, plus macOS guest helpers `audio-mac,dns-mac,mac-input` (native Xcode on macOS, or Linux cross-compile against `MACOS_SDK` / `out/macos-sdk/`). Omitting the option selects the fourteen default iOS parts and automatically adds the three macOS guest helpers whenever a full `MacOSX*.sdk` is present. Linux uses the xtool SDK and embeds source for six Metal tests. `oneinstaller` builds the `userland/OneInstaller` submodule into `guest/Applications/OneInstaller.app` using xtool when configured, otherwise Theos. | Signed guest files under `guest/` (iOS) and `guest-mac/` (macOS) in root layout, benchmark pair under `bench/` |
| `gpu` | Reims `3b899cbd`, Metal2Vulkan `2d78d33a`, libadrenotools and Mesa Turnip from iDroid's `gpu/sources.lock` and ordered `gpu/patches/*/series` plus mandatory `UniXNU/NativeMetal` (`native-metal`, built via `build guest metal --build 24B156`, sharing `out/nativemetal`; `IDROID_GPU_SRC` overrides the source cache, `TURNIP` + `TURNIP_NOTICES` reuse a prebuilt Turnip; `bundle-mac` builds the universal `arm64e arm64` macOS `reims-graphics.bundle` on macOS or via Linux cross-compile against `MACOS_SDK` / `out/macos-sdk/`, automatically included in default `gpu` runs when a full `MacOSX*.sdk` is present) | `gpu/`, `guest/System/Library/Extensions/reims-graphics.bundle`, `guest/System/Library/Extensions/NativeAdrenoMetal.bundle`, `guest-mac/System/Library/Extensions/reims-graphics.bundle` |
| `ref` | iDroid's C++ `ikernel` at the pinned commit (`IDROID_COMMIT`, NDK API 33 CMake + Ninja; stale CMake caches reset automatically when switching `--src`) | `bin/ikernel-ref` |

On macOS hosts, Android GPU builds use the NDK's `llvm-ar` and `llvm-ranlib` for Cargo and jemalloc's Autoconf
build. Apple's host archiver cannot create a usable archive from Android ELF members. The dedicated
`gpu/cargo-reims-ndk-archive-v3` cache prevents Cargo from reusing an older empty jemalloc archive; jemalloc's
Autoconf `ranlib` cache is explicitly pointed at the NDK tool. The macOS `bundle-mac` step ad-hoc signs the complete
`reims-graphics.bundle`; the macOS marker lives in `Contents/Resources` so the bundle signature seals it.

On Linux, `metaltri`, `metalsurf`, `metalfetch`, `metalblur`, `metalroute` and `metalxr` carry the pinned
`metaltri.metal` source in `__DATA,__oneios_msl`. The guest compiles it with Metal when
the test runs. Xcode is unnecessary for this build. Set `IOS_METALLIB=FILE` to use
an offline library instead. macOS retains the `xcrun` build. These tests need a
GPU-backed guest to run. The stopped-root kernel checks below do not start the GPU.

The default Rust fwprep and `guest --guest-parts dns` work together. Stock mDNSResponder owns
the DNS-SD socket and Mach listener. The guest helper publishes DNS through configd and forwards
ordinary IPv4 lookups over loopback, excluding `.local`. For the upstream reference pair use
`oneios-tool build ikernel fwprep guest --guest-parts dns --fwprep-ref --out out/ikernel-ref`.
If building separately, pass `--fwprep-ref` to **both** targets. The Go tool expects the original
Mach-listening helper. The [V54 migration](v54.md#update-a-stopped-native-v54-root) accepts only the
default UDP helper with `--dns`. See [resolver ownership](../port-handoff/airplay-resolver.md).

The [TCP benchmark](../port-handoff/netbench.md) builds `runtime/ikernel/tests/netbench.c` as
`bench/netbench-android` (static arm64) and `bench/netbench-ios` (signed arm64e). Selecting
`netbench` explicitly requires the Android NDK and the [iOS toolchain](guest.md#9-ios-user-space-code-executables-dylibs-bundles-xcode-on-macos-a-cross-toolchain-on-linux).
An unfiltered guest build without an NDK skips the Android peer with a notice.
`build all --with-ikernel` builds the pair once alongside the native stack. The benchmark stays
in the build output for `phone ikernel netbench` and is excluded from the runtime package.

The [iDroid submodule and source pins](../references.md#native-runtime-reference-pin) select
`1a7bdada05131e92e64c99215f5cbeb6381c6528` for `ref`, `fwprep --fwprep-ref`, upstream guest
sources and the native GPU stack. A combined build extracts the exact revision once
with `git archive`, ignoring working edits. The builder tries `IDROID_REF`,
`external/ikernel-oneios`, `out/ref/idroid` and finally `out/ikernel-cache/idroid.git`, fetching missing
commits into that cache. For an older clone, update its URL and override its saved `update=none` setting.

```sh
git submodule sync -- external/ikernel-oneios
git submodule update --init --checkout -- external/ikernel-oneios
oneios-tool build ikernel all
```

The FairPlay engine and zero-VM enrollment sources are submodules too:

```sh
git submodule update --init userland/fairplay/iOSStore userland/anisette/AppleAuthStore
```

`userland/fairplay/iOSStore` is WindySha/iOSStore (`9883225`, MIT), compiled by `build guest fairplayd`
and the fairplay host test; `userland/anisette/AppleAuthStore` is UniXNU/AppleAuthStore PR #12
(`39ff0b8`, `Allenwdk/AppleAuthStore`), which supplies `redwood_fp_enroll.*` and `apple-auth-store-v1-md.patch`
for `build guest anisette`. A clone with `--recurse-submodules` gets them too; before `build guest all`,
`build guest anisette`, `build guest fairplayd`, `oneios-tool release` or
`userland/anisette/tests/host-test.sh`, make sure both are checked out.

Use `--src DIR` to select an edited iDroid tree. The builder checks every GPU series
before changing a cached checkout. See the [GPU patch inventory](../port-handoff/gpu-patches.md)
and [guest compatibility](../port-handoff/idroid-guest-c5efe1f5.md).

Passing `--with-ikernel` (or `WITH_IKERNEL=1`) to `build runtime`, `build package`, or `build all` stages both Rust executables,
the matching Reims host and shader compiler, Turnip, the Vulkan shim and all four hooks, the signed
`reims-graphics.bundle`, and the mandatory verified `UniXNU/NativeMetal` bundle (`lib/guest/NativeAdrenoMetal.bundle`
and `NativeAdrenoMetal.build.json`) and notices so users can switch freely between `ikernel-gpu-engine=reims` (default)
and `nativemetal` in the Switches UI. It builds `lib,driver,bundle` (plus `native-metal` when `METAL_DIR` does not
already supply `UniXNU/NativeMetal`) when `IKERNEL_DIR` is unset. `build all --with-ikernel` requires the default
`--metal-runtime nativemetal` (reusing the single `guest` lane build without building `UniXNU/NativeMetal` twice).
An `IKERNEL_DIR` override must contain a complete GPU build or a complete prebuilt runtime. Staging checks the
ARM64 ELF headers and guest bundle wire version before treating the result as a usable iKernel runtime.
The native runtime also carries the signed V54 DNS, audio, camera, GPS, Ultra layout
helper and [OneiOS companion](../../userland/OneiOSApp/README.md) in
`lib/guest/ikernel/24B156/`. If a prebuilt has no iOS guest kit, packaging builds the
kit from source. Older kits may omit the layout helper or the companion. Release
checks require both. A partial app bundle or an invalid identity stops packaging.
The shared AWDL core is linked into `xnuhost` through `runtime/ndk-cc` and the same pinned NDK archive tool.

Build iKernel and the experimental [native iPhone passcode](../native-runtime.md#native-iphone-passcode-state)
with `oneios-tool build ikernel rust guest --guest-parts passcode --out out/ikernel-passcode`.
The signed library is at `out/ikernel-passcode/guest/usr/local/lib/liboneios-passcode.dylib`.
With iOS stopped, install the rebuilt iKernel and signed helper using
`oneios-tool phone ikernel update --ikernel out/ikernel-passcode/bin/ikernel --passcode out/ikernel-passcode/guest/usr/local/lib/liboneios-passcode.dylib`.
The helper flags update the stopped guest and the staged V54 runtime, including
`runtime.sha256` and `runtime.ids`, so the next `prepare-v54` keeps the updated files.
With the iOS session stopped, `oneios-tool phone passcode reset` clears the
software verifier in the default iKernel guest root. It refuses an active session.
For a complete local runtime package, use `oneios-tool build all --with-ikernel --with-ikernel-passcode`.
That option shares the native build cache and keeps its output in a separate directory. A complete
native kit supplied with `IKERNEL_DIR` can carry the library as an optional guest file. The default
guest selection and the default `build all --with-ikernel` build omit the passcode component.
Build the experimental camera-based Face ID components with
`oneios-tool build ikernel rust guest --guest-parts passcode,face-id`. To include them
in a complete local runtime package, add `--with-ikernel-face-id` alongside
`--with-ikernel --with-ikernel-passcode` to `build all`.
With the guest stopped, install all three helpers together on first use.
Run `oneios-tool phone ikernel update --ikernel out/ikernel-faceid/bin/ikernel --passcode out/ikernel-faceid/guest/usr/local/lib/liboneios-passcode.dylib --face-id out/ikernel-faceid/guest/usr/local/lib/liboneios-faceid.dylib --face-unlock out/ikernel-faceid/guest/usr/libexec/oneios-faceunlockd`.
Later Face ID updates can omit helpers already verified in the staged runtime.

With a full macOS SDK, these source builds also select `bundle-mac`, `audio-mac`, `dns-mac` and `mac-input`.
On Linux, put the complete SDK directory under `out/macos-sdk/` (for example
`out/macos-sdk/MacOSX26.5.sdk/`) or set `MACOS_SDK` to that directory. Check for
`usr/include/stdio.h` and `System/Library/Frameworks/Metal.framework` inside it.
The two CoreAudio headers in an iPhoneOS-only xtool installation are insufficient.
Keep the SDK outside Git and release assets. `oneios-tool release` cross-compiles the guest locally.
To build the macOS files alone, run
`oneios-tool build ikernel gpu guest --gpu-parts bundle-mac --guest-parts audio-mac,dns-mac,mac-input`.
The Linux cross-build signs both Reims slices with the same Info.plist and resource envelope as it stages.
For a host without the SDK, extract the matching `ci-ikernel-guest-mac` artifact into
`out/ikernel/guest-mac/`. If using `IKERNEL_DIR`, put the files in its `guest-mac/` or `lib/guest-mac/`.
Runtime staging validates them and keeps them separate from iOS in `lib/guest-mac/`.
Local iOS-only builds can omit them. Publishing a runtime requires graphics, audio and DNS for
[OneMacOS setup](../macos-ikernel.md#41-setting-up-on-the-phone-oneos-app-onemacos).

The Reims guest build checks the selected iPhoneOS SDK's Metal declarations before compilation. It adds
compatibility declarations only for types or properties that its headers lack. The ad hoc signature covers the
Mach-O. On macOS, run `codesign --verify` on a copy of `reims-graphics` outside the bundle so the verifier
checks the embedded signature without expecting a bundle resource seal.

For a split build, run `oneios-tool build ikernel gpu guest --gpu-parts bundle --guest-parts audio,camera,dns,gpsd,ultra-island,vpn-auth,boot-guard,status-bar,camera-zoom,oneios-app,installer`
on the guest build host. Transfer the resulting `out/ikernel/guest/` files to the same relative paths on Linux,
including the empty `wire-version-3` file. Use the same checkout revision on both hosts. Install the Android
target for Reims with `rustup toolchain install nightly-2026-11-03 --profile minimal --target aarch64-linux-android`
in addition to the stable targets. On Linux run
`oneios-tool build ikernel rust gpuhost gpu --gpu-parts lib,driver` with the pinned NDK, CMake, Ninja,
pkg-config, Bison, Flex, glslangValidator >= 12.2, Meson >= 1.7, and Mesa's Mako, PyYAML and packaging
dependencies. Then run `IKERNEL_DIR="$PWD/out/ikernel" oneios-tool build package --with-ikernel VERSION`.
[Release CI](../releases.md#ci-and-releases) verifies the guest checksums across that transfer. A local
`oneios-tool release VERSION --skip-tests --build-only` also needs the native GPU prerequisites
unless given a complete `IKERNEL_DIR`. The hosted plug-ins have their own prerequisites in section 9.

For a **standalone, headless** run beside One UI, use `phone ikernel stage` and `prepare-root`.
These use `/data/local/tmp/oneios/ikernel/root` and the `oneios_ikernel` cgroup. The standalone default
IPSW targets iPhone14,7. For an installed iPhone18,2 takeover root, use [section 6](phone.md#6-on-the-phone).
Every `phone ikernel` command requires an explicit adb serial even with a single device attached.
The standalone `run` and `boot` helpers resolve the staged executable and optional GPU host before entering
the child shell. They pass the argument list unchanged and join the cgroup before launch. Both the busy
check and `phone ikernel stop` read membership from `cgroup.procs`, even when its reported size is zero.

For a separate **macOS 27.2.1 (`MacBookAir10,1`, `26B131`)** root alongside iOS 27 (without touching
`/data/local/tmp/oneios/ikernel-root` or `image/`), build the macOS guest bundles on a macOS host and
prepare the root on the phone:

```sh
# On a macOS host with Xcode / macOS SDK:
oneios-tool build ikernel gpu --gpu-parts bundle-mac
oneios-tool build ikernel guest --guest-parts audio-mac,dns-mac,mac-input

# On a host connected to the phone (requires staged bin/fwprep and bin/ikernel):
export ANDROID_SERIAL=SERIAL
oneios-tool phone ikernel prepare-macos \
  [--ipsw PATH_OR_URL] \
  [--root /data/local/tmp/oneios/ikernel-macos-root] \
  [--scratch /data/local/tmp/oneios/ikernel-macos-scratch] \
  [--guest-mac out/ikernel/guest-mac] \
  [--force]

# Switch the next takeover session to macOS (and back to iOS 27):
oneios-tool phone conf set ikernel-root=/data/ikernel-macos-root
oneios-tool phone conf set ikernel-scratch=/data/ikernel-macos-scratch
oneios-tool phone switch
# Back to iOS 27:
oneios-tool phone conf unset ikernel-root
oneios-tool phone conf unset ikernel-scratch
```

The OneMacOS app saves the same paths with One UI's `/data/local/tmp/oneios/` prefix.
The runtime maps that prefix to `/data/` during takeover. For [#648](../macos-ikernel.md#41-setting-up-on-the-phone-oneos-app-onemacos),
update the runtime including its switch script. An existing macOS installation that passes
`ikernel --check-root` needs no new IPSW extraction or configuration change.

```sh
export ANDROID_SERIAL=SERIAL
oneios-tool build ikernel rust ref fwprep guest
oneios-tool phone ikernel stage out/ikernel
oneios-tool phone ikernel prepare-root --rust
oneios-tool phone ikernel log --file prepare --follow --grep '@@STEP|@@FAILED|@@DONE'
```

After `@@DONE`, stop following the log and run the comparison. On `@@FAILED`, check the named step first.
Put options such as `--out DIR` before the program path. `diff` passes everything after that path
to the guest program.

```sh
oneios-tool phone ikernel diff /usr/local/bin/hello
oneios-tool phone ikernel boot
oneios-tool phone ikernel status
oneios-tool phone ikernel log --file boot
oneios-tool phone ikernel stop
```

The standalone comparison has host tests. [Boot 40](diagnostics.md#native-phone-validation) used the OneOS switch.

For a standalone Rust iKernel boot, you can optionally restrict specific guest programs to performance
or efficiency cores. Pass exact, case-sensitive executable basenames separated by commas after `--`.

```sh
oneios-tool phone ikernel boot -- --p-cores SpringBoard,backboardd --e-cores analyticsd
```

`--p-cores` takes precedence if a name occurs in both lists. Each selection needs at least two allowed
CPUs in that cluster. Omit both options on the next boot to use normal scheduling. OneOS takeover
does not set either option. See [CPU selection at exec](../port-handoff/idroid-exec-cores.md).
