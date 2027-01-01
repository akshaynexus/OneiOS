# Native runtime build targets

[CLI reference](../README.md)

Build only the target required for the change. For installed binaries see [updating iKernel](native.md#phone).

## Native Rust ikernel build (Alpha)

`oneios-tool build ikernel [--out DIR]` builds the native Rust iOS runtime (`runtime/ikernel` -> `bin/ikernel`,
`runtime/ikernel-gpuhost` -> `bin/ikernel-gpuhost`, GPL-3.0-or-later ports of `tiann/iDroid`) for Android ARM64 with
the runtime's pinned NDK. Both `.github/workflows/release.yml` and `oneios-tool release` now pass
`--with-ikernel` to `oneios-tool build package`. The archive includes both iKernel programs, Reims, Turnip,
the Vulkan shim and hooks, the signed guest graphics bundle, and licenses. `IKERNEL_DIR` can supply the
complete prebuilt stack. The package build fails if a required file or matching graphics wire version is missing.
`oneios-tool build all --with-ikernel` also builds the native lane with shared caches and honors `JOBS` / `--jobs`.
`oneios-tool build ikernel gpu --gpu-parts bundle` selects the Reims guest's Metal compatibility declarations
from compile checks against the chosen iPhoneOS SDK.
`oneios-tool build ikernel gpu --gpu-parts lib,driver` builds the matching
[Reims memory policy](../../../docs/port-handoff/s26-compile.md) and
[Turnip shader loop fix](../../../docs/port-handoff/turnip-loop-expansion.md).
A prebuilt `TURNIP` override must include the driver change itself.

Run the relevant build from the repository root. The output defaults to `out/ikernel`.
An [existing takeover root](../../../docs/building.md#update-a-stopped-native-v54-root)
uses the host CLI for sync and needs no separate fwprep installation.

```sh
oneios-tool build ikernel fwprep
oneios-tool build ikernel guest --guest-parts dns,camera,ultra-island,camera-zoom,oneios-app
oneios-tool build ikernel jailbreak
oneios-tool phone ikernel install-jailbreak # after return to One UI
oneios-tool build ikernel guest --guest-parts netbench
```

`oneios-tool build all --with-jailbreak` also builds the Sileo setup archive. The phone installer
defaults to `out/ikernel-cache/jailbreak/jb.tar.gz`. Use `--replace` only to back up and replace
a managed root. The normal refresh preserves package state. Android uses `--local` with the APK
asset on stdin. Both paths try BusyBox from KernelSU, APatch and Magisk in that order, then
`/system/bin/toybox`. A failed SHA-256 command and a mismatched digest produce distinct errors.
Either stops installation before extraction. See [setup and recovery](../../../docs/jailbreak.md#install-from-android).

Build the Apps tab and its user-app installer together with
`oneios-tool build ikernel guest --guest-parts oneios-app,installer`. Check `xtool sdk status`
and `swift sdk list` on a cross-build host. Standalone OneInstaller is optional.
The shipped installer omits debug symbols so Linux cross-builds do not require `dsymutil`.

Compressed tar extraction reads a pipe once, drains padding, and checks the child
exit status. It needs no temporary copy of the full uncompressed archive.

The jailbreak bundle's `uicache -p` shim uses the native iKernel runtime to mount package apps during a
session before requesting a LaunchServices rescan. See [Jailbreak support](../../../docs/jailbreak.md).

- **Root preparation.** Rust `host/fwprep` and Android `bin/fwprep` apply the v31 launchd policy
  and reject [out-of-range IPSW and APFS reads](../../../docs/port-handoff/fwprep.md#image-read-boundaries).
  The default signed `guest/usr/libexec/idroid-dns` serves loopback IPv4 DNS, publishes through
  configd and excludes `.local`. Stock mDNSResponder owns both DNS-SD transports. For the Go
  reference pair, pass `--fwprep-ref` to both `fwprep` and `guest` builds, or run
  `oneios-tool build ikernel fwprep guest --guest-parts dns --fwprep-ref --out out/ikernel-ref`.
  The reference helper needs its original Mach listener. See [DNS routing](../../../docs/port-handoff/airplay-resolver.md).
- **Guest components.** Select comma-separated `audio,camera,clipboard,dns,gpsd,ultra-island,vpn-auth,boot-guard,status-bar,camera-zoom,oneios-app,oneinstaller,installer,tests,netbench`
  or omit `--guest-parts` for the fourteen default iOS parts (all except `oneinstaller`).
  The `oneios-app` build links NetworkExtension and signs the UIKit companion with the
  hotspot configuration entitlement for [saved Wi-Fi selection](../../../docs/userland.md#import-a-saved-wi-fi-network).
  `oneios-tool build ikernel guest --guest-parts status-bar` builds only the signed
  [2× notch helper](../../../docs/userland.md#split-status-bar) in `guest/usr/libexec/`.
  `oneios-tool build ikernel guest --guest-parts boot-guard` builds the signed
  [S25 FE startup guard](../../../docs/native-runtime.md#s25-fe-springboard-startup) alone.
  With a full macOS SDK, `build runtime`, `build package` and `build all` with `--with-ikernel` also build
  the universal macOS graphics bundle, audio driver, DNS daemon and input helper. To build just those files, run
  `oneios-tool build ikernel gpu guest --gpu-parts bundle-mac --guest-parts audio-mac,dns-mac,mac-input`.
  A Linux host without a full SDK can stage the matching signed files under `out/ikernel/guest-mac/`.
  Publishing requires graphics, audio and DNS in the final runtime's `lib/guest-mac/`.
  An iOS-only local release build can use `--build-only`.
  Use `oneios-tool phone ikernel prepare-macos [--ipsw PATH_OR_URL] [--root /data/ikernel-macos-root] [--scratch /data/ikernel-macos-scratch] [--guest-mac DIR] [--force]`

  `oneios-tool build ikernel guest --guest-parts passcode --out out/ikernel-passcode` builds the experimental
  [native software passcode library](../../../docs/native-runtime.md#native-iphone-passcode-state).
  To include it in a complete local package, use `oneios-tool build all --with-ikernel --with-ikernel-passcode`.
  The passcode component is opt-in and uses the same native build cache.
  Select `passcode,face-id` with `build ikernel guest --guest-parts` to build
  the camera-based Face ID library and daemon. For a complete local package,
  add `--with-ikernel-face-id` alongside `--with-ikernel --with-ikernel-passcode`.
  With iOS stopped, use `phone ikernel update --passcode FILE` to update both the guest and
  the staged V54 runtime, including its file hashes and IDs. Add `--ikernel FILE` when rebuilding iKernel.
  For the first Face ID install include `--passcode FILE --face-id FILE --face-unlock FILE` together.
  A later update can reuse the remaining helpers when their runtime hashes match.
  While iOS is stopped, `oneios-tool phone passcode reset` clears the software passcode
  from the default iKernel guest root. It refuses an active session.
  The optional OneInstaller app can be installed with `phone ikernel install-guest-app`, which also links `/var/jb/bin/oneinstaller`.
  to install `MacBookAir10,1` (`26B131`) into an isolated root without touching `ikernel-root` or `image/`.
  On macOS build hosts, the Android GPU library build uses the NDK's `llvm-ar` and `llvm-ranlib` for Cargo and
  jemalloc's Autoconf build; Apple's host archiver cannot create a usable archive from Android ELF members. Its
  NDK-archive cache is separate from older output containing an empty jemalloc archive, and jemalloc's Autoconf
  `ranlib` cache is set to the NDK tool.
  The macOS `bundle-mac` output ad-hoc signs the complete bundle; its wire-version marker lives in
  `Contents/Resources` so codesign seals it.
  `camera-zoom` is a signed Camera.app-only zoom-stop shim; V54 preparation installs it only after reading a matching `SM-S948*` Android model on 24B156, and skips it on other models or builds. The [camera provider](../../../docs/port-handoff/boot39-camera.md)
  supplies the per-stream rear configuration. Build the [Island dylib and companion](../../../docs/port-handoff/island-boot39.md)
  together when updating layout controls.
- **TCP comparison.** `netbench` compiles the [same source](../../../runtime/ikernel/tests/netbench.c)
  into `bench/netbench-android` (static arm64) and `bench/netbench-ios` (signed arm64e).
  Explicit selection requires the NDK and iOS toolchain. An unfiltered guest build can skip the
  Android peer if no NDK is available. `build all --with-ikernel` builds the pair once. It remains
  in the output directory for `phone ikernel netbench`, outside the runtime package.

CI may assemble `build package` with a verified same-checkout Hosted XNU stage
(`ONEIOS_HOSTED_RUNTIME_STAGE`) and the separately built `IKERNEL_DIR`. Normal
local builds require neither setting and keep the same release checks.
