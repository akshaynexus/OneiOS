# Build guest apps and plug-ins

[Build guide](../building.md)

Choose the toolchain for your host and the component for your guest profile. Use the pinned sources and preserve explicit SDK overrides.

- [9. iOS user-space code (executables, dylibs, bundles): Xcode on macOS, a cross toolchain on Linux](#9-ios-user-space-code-executables-dylibs-bundles-xcode-on-macos-a-cross-toolchain-on-linux)
- [The capture plug-in (the camera)](#the-capture-plug-in-the-camera)
- [The Metal plug-in](#the-metal-plug-in)
- [The A56's guest Mesa (radeonsi over the amdgpu virtio context, iOS 16.5)](#the-a56s-guest-mesa-radeonsi-over-the-amdgpu-virtio-context-ios-165)
- [The Galaxy A56's Metal plug-in (iOS 16.5, `userland/metal-amd`)](#the-galaxy-a56s-metal-plug-in-ios-165-userlandmetal-amd)
- [The Galaxy A56's OpenGL ES (iOS 16.5, `userland/metal-amd/gl`)](#the-galaxy-a56s-opengl-es-ios-165-userlandmetal-amdgl)
- [The storefront-signing service (`tools/sapd`)](#the-storefront-signing-service-toolssapd)

## 9. iOS user-space code (executables, dylibs, bundles): Xcode on macOS, a cross toolchain on Linux

The same scripts on both hosts (`scripts/ios/env.sh` picks the parts by `uname -s`):

- **macOS** (Apple Silicon, Xcode 27 with the iOS platform): Xcode's own clang, ld and iPhoneOS SDK, through
  `xcrun`. Nothing to build or install from Apple beyond Xcode.
- **Linux**: the method of `macos_helios300` (its `CROSS-BUILD.md`): the host's clang against the SDK that xtool
  extracts from Xcode, linked by Apple's ld64 built here, signed ad hoc here.

Either way every link goes against the **guest's own iOS 27 stubs** (`out/ios27-tbd`, made from 24B156's shared
cache by default) before the SDK's, and every file is signed by `oneios-tool ios sign`. The toolchain's own steps are
`oneios-tool ios` (crate `oneios-ios`, [tools/oneios-tool/README.md](../../tools/oneios-tool/README.md) "ios"); they were
Python scripts here until 2026-11-21 (`ios-sign.py`, `macho-check.py`, `make-tbds.py` over the `ipsw` program).

```sh
scripts/setup/ios-toolchain.sh          # one line: "ios toolchain: ok: SDK ..., <linker>, <clang>, iOS 27 stubs N"
                                        #        or "ios toolchain: missing: A; B" (each with the command that makes it)
scripts/bg.sh ios-ld scripts/setup/ios-toolchain.sh --ld      # Linux, once: ld64 with .tbd support -> out/ios-toolchain (about 6 min)
                                        # (its tools find libtapi by $ORIGIN, so out/ios-toolchain survives a moved or removed worktree)
scripts/setup/ios-toolchain.sh --tbd     # once per image set: the iOS 27 stubs -> out/ios27-tbd (about 5 s)
scripts/setup/ios-toolchain.sh --test   # builds, signs and checks out/ios-test/hello
```

`--tbd` (`oneios-tool ios tbds`) reads the cache from `out/ios27-cache/`; when that copy is not there it first
copies `/System/Library/Caches/com.apple.dyld` out of `out/image/24B156/systemos.img` into it with the tool's own APFS
reader (about 7 GB; no mount, no root, no outside program). Before the image set exists, give it the decrypted SystemOS
image of the fetch: `scripts/setup/ios-toolchain.sh --tbd --image inputs/24B156/141-10617-235.dmg`.
An existing cache takes precedence over `--image`, and existing stubs are kept. When changing guest builds,
use a matching cache and a separate output directory, for example
`oneios-tool ios tbds --cache out/dsc-24B156 --out out/ios272-tbd`, then set `IOS_TBD=out/ios272-tbd`
for the build. Do not mix 24A446 and 24B156 stubs in one directory.

| Part | What | macOS | Linux |
|---|---|---|---|
| SDK | headers (and stubs, as a fallback) | Xcode's: `xcrun --sdk iphoneos --show-sdk-path` (iPhoneOS27.2 with Xcode 27.2) | `xtool sdk install <Xcode.xip>` puts it under `~/.config/swiftpm/swift-sdks/darwin.artifactbundle/.../SDKs/`; the newest `iPhoneOS*.sdk` there is used |
| linker | reads `.tbd` stubs | Xcode's ld (`ld-27106.1` with Xcode 27.2) | Apple's ld64-956.6 with libtapi: `--ld` builds cctools-port at the kernel's pin (`kernel/pins.sh`) with tpoechtrager/apple-libtapi `2a57054` into `out/ios-toolchain`. The kernel's ld64 (`out/toolchain`) cannot read a `.tbd` |
| clang | arm64e | Xcode's (Apple clang 21 with Xcode 27.2) | the host's, LLVM 19 or newer |
| iOS 27 stubs | what 24B156 really exports by default | `--tbd` runs `oneios-tool ios tbds`: one `.tbd` per image of the guest's own shared cache, from the image's export trie, laid out like an SDK in `out/ios27-tbd/` (the file count depends on the guest build). The cache is read from `out/ios27-cache/`, copied there out of the SystemOS image by the tool's APFS reader when it is missing. Derived from Apple's binaries: never committed | same |
| iOS 16.5 stubs (the A56) | what 20F66 (iPhone X, arm64) exports | `oneios-tool image apfs-copy inputs/20F66/096-04666-078.dmg System/Library/Caches/com.apple.dyld out/ios16-cache` (the SystemOS cryptex holds the cache, 3.1 GB), then `oneios-tool ios tbds --cache out/ios16-cache --out out/ios16-tbd`: 2735 stubs of target `arm64-ios` (the tool takes an arm64 cache since 2026-11-24). For the A56's Metal plug-in ([a56-gpu.md](../a56-gpu.md)): `IOS_TBD=out/ios16-tbd IOS_MIN=16.5 IOS_TARGET=arm64-apple-ios16.5`. Never committed | same |
| signing | ad hoc, 4 KiB pages | `oneios-tool ios sign` with Xcode's `codesign_allocate` | `oneios-tool ios sign` with cctools' `codesign_allocate` |

`IOS_SDK`, `IOS_LD`, `IOS_CLANG`, `IOS_TBD` and the others in `env.sh` override each part. Every build prints the
SDK it used and writes it into its build record. The deployment target is 27.0 (`LC_BUILD_VERSION` minos 27.0);
the `sdk` field is the SDK's (27.2 from Xcode 27.2 on the Mac, 26.5 from xtool's on the Linux PC until the owner
installs Xcode 27.1's there with `xtool sdk install`).

The helpers in `scripts/ios/` (settings and their overrides are in `env.sh`):

```sh
scripts/ios/ios-clang -O2 x.c -framework CoreFoundation -o x                    # executable (ios-clang++ for C++/ObjC++)
scripts/ios/ios-clang -dynamiclib -install_name /usr/lib/libx.dylib x.c -o libx.dylib
scripts/ios/ios-clang++ -bundle -fobjc-arc x.mm -framework Metal -o X           # a bundle's executable
oneios-tool ios sign --identifier com.oneios.x [--entitlements e.plist] x  # ad-hoc signature; prints the CDHash
oneios-tool ios macho-check [--local LIB] [--sdk] x                        # every import against the iOS 27 stubs
oneios-tool ios tbd-diff A B                                               # two stub trees, by what the linker reads
```

- `ios-clang`: `clang -target arm64e-apple-ios27.0 -isysroot $IOS_SDK`, with `ios-ld` as the linker.
- `ios-ld`: the linker with the iOS 27 stubs as the first `-syslibroot` (so a symbol the selected guest cache does not export
  fails the link) and `-fixup_chains` (Linux's ld64 writes the old `LC_DYLD_INFO` opcodes unless told; Xcode's ld
  writes chained fixups for iOS anyway and takes the flag).
- `ios sign`: one SHA-256 code directory with 4 KiB pages (this guest's kernel runs 4 KiB pages), an empty
  requirement set, the entitlements as XML and DER when given, an empty CMS blob. It prints
  `<cdhash> <arch> pages=4096 <identifier> <file>`. **Its output is byte for byte what Apple's
  `codesign --force --sign - --pagesize 4096 [--entitlements PLIST] --identifier ID` writes**, so a file has the
  same CDHash whichever of the two signed it: compared with Xcode 27.2's codesign on 2026-11-12 for an executable
  (16 identifier lengths times no entitlements and 8 entitlement sets: 144 of 144 identical) and for Turnip's dylib.
  It leaves codesign's room for the signature (its length plus 8, rounded up to 16). The Rust command gives the retired script's bytes: 96 of 96 files and records on
  24 made-up cases (an executable, a dylib, a bundle, a 300 KB file; three identifier lengths; with and without
  entitlements; signed once and again), and the five helpers of `userland/helpers/build.sh` byte for byte. No bundle seal
  (`_CodeSignature/CodeResources`): the kernel checks a mapped library by its CDHash alone.
- `ios macho-check`: arm64e, platform iOS, signed with 4 KiB pages, every library has a stub, every undefined symbol
  is exported by the library it is bound to (re-exports followed; a stub that lists a library only under the sibling
  ABI, as Apple's SDK stubs do under `arm64e-ios`, counts for `arm64-ios` too). `--local FILE` names a dylib that travels with
  the file; `--sdk` checks against the SDK's stubs instead. It reads the load commands, the symbol table and the
  stubs itself (the script needed `llvm-nm`, `llvm-objdump` and PyYAML); its reports are the script's, line for line,
  on 11 of 11 cases (with both sets of stubs and the Metal bundle).

**The Metal plug-in's build (2026-11-23).** `userland/metal/build.sh turnip` sets Turnip's build directory up again when
the inputs of its cross file changed (record: `out/metal/root/build/mesa-tu-ios27.cross-inputs`); the copies of
`userland/metal/patches/metal2vulkan` are not applied (docs/gpu.md section 7, "Build notes").
The default Metal staging call also stays compatible with macOS's Bash 3.2: its optional `--rt` flag is added only for
`METAL_RUNTIME=rt`, without expanding an empty array under `set -u`.

The reusable macOS workflow builds Metal and the camera plug-in through `oneios-tool build guest metal` and
`oneios-tool build guest camera` for the same selected guest build. The runtime setup script still honors
`SETUP_QEMU=0` (skip QEMU) and `SKIP_TOOL_BUILD=1` (skip building the Rust CLI).

**Trust.** The guest runs a binary whose CDHash is in a trust cache. Ours get there through the image hook: it reads
the CDHash from each signed Mach-O it places and writes `overlay/userland/owner-trust.json` ([userland.md](../userland.md)).
The Metal plug-in's build also writes its CDHashes into `out/userland/NativeAdrenoMetal.build.json`, and the hook
stops the image build when the placed bundle no longer matches that record.

Checked on the Mac on 2026-11-12 (Xcode 27.2, stubs of 24A446): `scripts/setup/ios-toolchain.sh` prints `ok` (SDK 27.2,
ld-27106.1, Apple clang 21.0.0, 4723 stubs); `--tbd` made the stubs from the fetched SystemOS image in 5 minutes
(cache `77BC8C63-93DA-3E9B-BB9C-0BE2AF0C0E17`, 4696 images, 0 failed); `--test` builds `out/ios-test/hello` (arm64e,
minos 27.0, sdk 27.2, 50224 bytes) and `macho-check.py` passes. The linker's trace (`-Wl,-t`) shows every library read
from `out/ios27-tbd`, and a call to a function no 24A446 library exports fails the link. `userland/helpers/build.sh`
builds the four helpers in 2 seconds; each passes `macho-check.py`.

Checked on the Linux PC on 2026-11-11 (SDK 26.5, stubs of 24A446): `--test` built `out/ios-test/hello` (50432 bytes:
ios-sign.py then left more room than codesign), `rcodesign print-signature-info` parsed the signature, and
`macho-check.py` passed.

Checked on the Linux PC on 2026-11-21 with the Rust commands (SDK 26.5, the 24A446 cache in `out/ios27-cache`):
`--tbd` made 4723 stubs in 4.5 s (the `ipsw`-made ones took about 6 minutes), and `oneios-tool ios tbd-diff` finds
every exported name of every file the same as `ipsw dyld tbd`'s; what differs: `ipsw` also listed 1,338,142
Objective-C classes and ivars the images do not export (read from their metadata: nothing can bind to them), wrote
no re-exported libraries in the documents it copied into a re-exporting library's file (18 files), and wrote some
versions shorter (CoreFoundation 5027, where `LC_ID_DYLIB` says 5027.0.69). `hello` and a bundle that uses
Foundation, UIKit and a dylib of its own link against either set with the same symbols bound to the same
libraries. `--test` passes; `ios macho-check` with the new stubs gives the same 11 reports. Not run on the Mac.

**Not checked: that the guest runs any of it.** No boot has exec'ed a binary built by either host.

### The capture plug-in (the camera)

```sh
userland/camera/build.sh                # -> out/userland/camera/H9ISP.mediacapture, cdhashes.txt (2 s on the Mac)
# its target is scripts/ios/env.sh's IOS_TARGET (arm64e-apple-ios27.0 by default; ONEIOS_IOS_TARGET overrides it); for a
# 16.5 guest: IOS_TBD=out/ios16-tbd IOS_MIN=16.5 IOS_TARGET=arm64-apple-ios16.5 userland/camera/build.sh (arm64; not
# run on a 16.5 phone: NoNameBuilder/OneiOS 6f875ea6)
userland/camera/tests/host.sh           # the reader; on a Mac also the device under macOS's own CMCapture (35 checks)
```

Then rebuild the image set (section 1): the image hook places `H9ISP.mediacapture` in the Data seed at
`/private/var/oneios/addons/MediaCapture` and lists its CDHash (`ONEIOS_CAMERA_PLUGIN=DIR` for another folder). That
is a new seed: the phone's Data store starts over. The kernel needs AppleH9CamIn and hosted 0056
([userland/camera/README.md](../../userland/camera/README.md)). Checked on the Mac on 2026-11-12: arm64e, 4 KiB pages,
`macho-check.py` PASS against the 24A446 stubs (114 symbols bound). Not run in iOS.

### The Metal plug-in

```sh
scripts/setup/get-references.sh         # NativeMetal, NativeAdreno, AdrenoPM4, metal2vulkan, mesa-droidvm, Droid-VM-UniXNU
rustup toolchain install 1.98.0 && rustup +1.98.0 component add rust-src
# macOS: brew install ninja glslang shaderc spirv-tools bison llvm; uv pip install --python "$(command -v python3)" meson mako pyyaml
scripts/bg.sh metal userland/metal/build.sh
# -> out/userland/NativeAdrenoMetal.bundle, NativeAdrenoMetal.build.json, NativeAdrenoMetal.check.txt,
#    NativeAdrenoMetal.gpuaddon and NativeAdrenoMetal.gpuaddon.cdhashes (ready for `oneios-tool phone addon`)
# iOS 27.2.1 (24B156; userland/metal/hooks/iPhone18,2-24B156.json): the same into out/userland-24B156 (METAL_OUT for another)
scripts/bg.sh metal272 env ONEIOS_METAL_TARGET="iPhone18,2 24B156" userland/metal/build.sh
# The bridge on metal2vulkan-rt instead (userland/metal/rt/README.md), in out/metal-rt and out/userland-rt:
rustup toolchain install nightly-2026-11-03 && rustup component add rust-src --toolchain nightly-2026-11-03
scripts/bg.sh metal-rt env METAL_RUNTIME=rt userland/metal/build.sh    # bg.sh passes no METAL_RUNTIME of its own
userland/metal/rt/build.sh check       # laptop tools: m2v-rt-check, abi_smoke (out/m2v-rt/target/release)
userland/metal/rt/build.sh test        # wrapper for the Metal RT test action in section 10
```

Then rebuild the image set (section 1): the hook places the bundle and lists its CDHashes. For the S24 Ultra
(`iPhone18,2`), the built-in hook now stops before the large image copy if the bundle or its build record is missing
or targets another build, so a successful image build cannot silently omit Metal. Build the plugin before the image;
for a deliberate CPU-only fallback, set `ONEIOS_ALLOW_NO_METAL=1` on the image build, which explicitly skips bundle
placement. What the build does, what was changed for the iPhone's shared cache and what is verified:
[gpu.md](../gpu.md) section 7.

### The A56's guest Mesa (radeonsi over the amdgpu virtio context, iOS 16.5)

```sh
scripts/setup/get-references.sh mesa-droidvm  # Mesa cecc0e9 (and the 20F66 stubs in out/ios16-tbd: the table above)
scripts/bg.sh metal-amd userland/metal-amd/build.sh          # mesa, then probe (about 8 minutes the first time, 20 cores)
userland/metal-amd/build.sh mesa                             # Mesa set up and liboneios_radeonsi.dylib (+ the Metal layer's hook)
userland/metal-amd/build.sh probe                            # oneios-amdgpu-probe
# -> out/metal-amd/ios/liboneios_radeonsi.dylib, oneios-amdgpu-probe, oneios-radeonsi.build.txt, *.cdhash, *.check.txt
userland/metal-amd/host-test.sh                              # Linux: patches, the Linux build, the Darwin vdrm test (about 6 minutes)
METAL_AMD=1 runtime/host-tests.sh                            # the same as the suite's metal-amd part
```

`build.sh` clones `external/mesa-droidvm` into `out/metal-amd/mesa` at cecc0e9 (never changing the reference), applies
`userland/metal-amd/patches/mesa/*.patch` in name order (0001-4999: this build; `5xxx-air-*`: the Metal layer's) and
clones again when the patch set changes. Darwin has no DRM: libdrm 2.4.133, the release Mesa's
`subprojects/libdrm.wrap` pins, is fetched once into `out/metal-amd/dl` (sha256 checked against the wrap; `curl`) and
unpacked into `out/metal-amd/libdrm-2.4.133` for its headers and amdgpu library. The meson cross file
(`out/metal-amd/ios.cross`) names `scripts/ios/ios-clang` with `IOS_TBD=out/ios16-tbd IOS_MIN=16.5
IOS_TARGET=arm64-apple-ios16.5` (the script's defaults) and `-D_DARWIN_C_SOURCE`; the build directory
(`out/metal-amd/build-ios`) is set up again when the SDK, target, stubs or compiler change. Options: release,
`-Dgallium-drivers=radeonsi -Damdgpu-virtio=true -Dllvm=disabled -Damd-use-llvm=false -Doneios-radeonsi-screen=true
-Doneios-libdrm-dir=...`, every GL, EGL, GBM and Vulkan part off. Both binaries are signed by `oneios-tool ios sign`
and checked by `oneios-tool ios macho-check --arch arm64 --tbd out/ios16-tbd` (arm64: the default `--arch arm64e` is
iOS 27's). After `mesa`, `userland/metal-amd/air/build.sh MESA_SOURCE BUILD_DIR` runs when it exists, then
`userland/metal-amd/gl/build.sh MESA_SOURCE BUILD_DIR` (the A56's OpenGL ES: GLES and softpipe turned on in BUILD_DIR, the
bundle in `/gl`; "The Galaxy A56's OpenGL ES" below). Needs: the
toolchain of this section, meson, ninja, bison, flex, `llvm-ar`, python3 with mako and PyYAML (Mesa's build). Disk:
about 0.7 GB for the iOS build, 1 GB more for the host test (`out/metal-amd/host`). `METAL_AMD_OUT=DIR` puts all of it
elsewhere.

Built on the build laptop on 2026-11-24 (SDK 26.5, ld64-956.6, clang 23.1.5): `liboneios_radeonsi.dylib` 17,368,448
bytes (CDHash `d2135636...`), `oneios-amdgpu-probe` 17,405,216 bytes (`1dff01f2...`), both `macho-check` PASS (205 and 206
imports bound); `host-test.sh`:
patches, linux and vdrm (51 of 51 checks) pass. Not run in iOS; nothing places them in an image yet
([a56-gpu.md](../a56-gpu.md) section 3).

### The Galaxy A56's Metal plug-in (iOS 16.5, `userland/metal-amd`)

Jesvi-iOS's AIR Metal layer on Mesa Gallium, for the A56's radeonsi ([a56-gpu.md](../a56-gpu.md) section 4). On the
build laptop, each step in tmux (`scripts/bg.sh NAME ...`):

```sh
scripts/setup/get-references.sh mesa-droidvm Jesvi-iOS    # Mesa cecc0e9; Jesvi-iOS a13e406 is only read
sh userland/metal-amd/air/host-test.sh        # Mesa cecc0e9 + patches/mesa/*.patch (0001-0006, 5xxx), softpipe, in out/metal-amd/host-build
                                              # (4 minutes the first time, 700 MB); 8 checks through air_metal.h (no GPU)
userland/metal-amd/air/build.sh mesa-ios      # the same Mesa for arm64-apple-ios16.5 (out/ios16-tbd), softpipe only:
                                              # out/metal-amd/mesa-ios/.../libOneiOSRadeonAir.dylib, no GPU screen in it
userland/metal-amd/air/build.sh plugin [MESA_BUILD]   # the bundle, from MESA_BUILD's library (default: mesa-ios's)
# -> out/metal-amd/OneiOSRadeonMetal.bundle (Info.plist, OneiOSRadeonMetal, libOneiOSRadeonAir.dylib, oneios-target
#    "iPhone10,3 20F66"), OneiOSRadeonMetal.check.txt (ios macho-check --arch arm64 against out/ios16-tbd),
#    OneiOSRadeonMetal.gpuaddon (addons/OneiOSRadeonMetal.bundle/...), metal_caps (Jesvi's probe, signed)
# The A56's bundle with radeonsi (the integration, 2026-11-24): the guest Mesa build, whose hook builds the AIR
# library with -Doneios-air-screen=radeonsi, then the plug-in from that build directory:
userland/metal-amd/build.sh mesa && userland/metal-amd/air/build.sh plugin out/metal-amd/build-ios
# The guest Mesa stage (radeonsi for Darwin) calls, after its own Mesa step:
userland/metal-amd/air/build.sh MESA_SRC MESA_BUILD   # AIR sources + 5xxx patches into its tree, -Doneios-air=true,
                                              # -Doneios-air-screen=radeonsi when its tree defines
                                              # oneios_radeonsi_screen_create, then libOneiOSRadeonAir.dylib in MESA_BUILD
```

`METAL_AMD=1 runtime/host-tests.sh` runs `host-test.sh` as the suite's `metal-amd` part (skipped by default).
`IOS_TBD` and `IOS_LD` default to the main checkout's `out/ios16-tbd` and `out/ios-toolchain` when the work tree has
none. Built on the build laptop on 2026-11-24 (iPhoneOS 26.5 SDK headers, the 20F66 stubs): both Mach-Os PASS
`macho-check` (arm64, iOS 16.5, 4 KiB pages; 171 and 149 symbols bound). With `mesa-ios`'s library the bundle has
no GPU: its device open says so (a56-gpu.md section 4). Built from `out/metal-amd/build-ios` (2026-11-24):
`libOneiOSRadeonAir.dylib` 16,912,464 bytes with radeonsi, both Mach-Os PASS (175 and 206 imports bound), the
gpuaddon 5 files, 3,844,888 bytes. No image places it yet, and nothing of it has run in iOS.

### The Galaxy A56's OpenGL ES (iOS 16.5, `userland/metal-amd/gl`)

NegroniGL (iOSPlus10) ported: Mesa's GLES over the A56's radeonsi as the GL plug-in iOS's OpenGLES loads, so that
backboardd's CoreAnimation composites on the GPU ([a56-gpu.md](../a56-gpu.md) section 4a). On the build laptop, each step
in tmux:

```sh
sh userland/metal-amd/gl/host-test.sh         # Mesa cecc0e9 + gl/patches/mesa/5101, GLES, softpipe, in out/metal-amd-gl/host-build
                                              # (4 minutes the first time, 700 MB); the checks with IOSurfaces in place,
                                              # then copied (ONEIOS_GL_SURFACE=copy), then the no-screen gate
userland/metal-amd/gl/build.sh mesa-ios       # the same Mesa for arm64-apple-ios16.5 (out/ios16-tbd), softpipe only
userland/metal-amd/gl/build.sh plugin [MESA_BUILD]   # the bundle from MESA_BUILD (default: mesa-ios's)
# -> out/metal-amd-gl/OneiOSRadeonGL.bundle (Info.plist, OneiOSRadeonGL, oneios-target "iPhone10,3 20F66"),
#    out/metal-amd-gl/oneios-gl-probe, OneiOSRadeonGL.check.txt (ios macho-check --arch arm64 against out/ios16-tbd)
# The A56's bundle with radeonsi: the guest Mesa build runs this hook after the Metal layer's (userland/metal-amd/build.sh
# mesa); it copies gl/ to MESA_SRC/src/gallium/targets/oneios-gl, applies 5101, turns on -Dgles2=enabled and
# -Dgallium-drivers=radeonsi,softpipe in MESA_BUILD, builds, and makes the bundle in $METAL_AMD_OUT/gl:
userland/metal-amd/gl/build.sh MESA_SRC MESA_BUILD
# then the Metal plug-in's step puts both bundles in one gpuaddon (OneiOSRadeonMetal.gpuaddon):
userland/metal-amd/build.sh mesa && userland/metal-amd/air/build.sh plugin out/metal-amd/build-ios
```

- `METAL_AMD=1 runtime/host-tests.sh` runs `gl/host-test.sh` as the suite's `metal-amd-gl` part.
- `METAL_AMD_GL_OUT=DIR` puts the GL folder elsewhere (default `out/metal-amd-gl`; the guest hook uses
  `$METAL_AMD_OUT/gl`).
- `IOS_TBD` and `IOS_LD` default to the main checkout's when the work tree has none.
- The generators are POSIX sh and awk (`gen-gli.sh`, `plugin/gen-gld.sh`); Mesa's own meson build still runs Mesa's
  Python.

Built on the build laptop on 2026-11-25 (iPhoneOS 26.5 SDK headers, the 20F66 stubs):
- the softpipe-only bundle: 14,093,408 bytes;
- the radeonsi one, from a scratch `METAL_AMD_OUT` with the guest Mesa stage's patches: 20,197,168 bytes;
- both MH_BUNDLE arm64 minos 16.5 with 151 exports, `macho-check` PASS (220 and 265 imports bound);
- `oneios-gl-probe` PASS;
- the gpuaddon with both bundles: 8 files, 8,819,328 bytes.
Nothing of it has run in iOS.

### The storefront-signing service (`tools/sapd`)

`sapd` is a Rust service (built by `oneios-tool build guest sapd` into `out/sapd`) that makes the App Store /
Weather chain's `X-Apple-ActionSignature` on the phone, by running Apple's x86-64 CoreFP under Unicorn
(default-on `--patch-sapd`, or `--no-sapd`; docs/sapd.md). Its own Rust crate is `tools/sapd` (a separate workspace, so it
does not disturb `oneios-tool`). Linux x86-64 uses the prebuilt `libunicorn.so.2`. macOS uses the
macOS SDK selected by `xcrun`, CMake and Ninja to build a static `libunicorn.a`. The iOS build applies
its patch in a separate source directory. `scripts/sapd/host-test.sh` runs the host tests (unit + the real sign
against Apple). On this build host the iOS cross-link and the inject dylib still need the SDK/ld64/ldid
(docs/sapd.md "The build").

When `oneios-tool build image --patch-sapd` is used, the sapd service and payload are staged in the Data seed
and overlay. The builder uses a read-only OS mount and leaves its launchd cache unchanged.
