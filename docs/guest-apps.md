# Guest apps and Home Screen

[iOS userland](userland.md)

- [Install user apps](#install-user-apps)
- [Home on native iOS](#home-on-native-ios)
- [Screen recording](#screen-recording)

## Install user apps

The UIKit [OneiOS app](../userland/OneiOSApp/README.md) and the signed iDroid installer
read `kern.oneios_jailbreak`. Only an enabled session accepts jobs. The app publishes each
checked IPA payload by renaming a private staging directory to a UUID under
`/private/var/mobile/Library/OneiOSInbox`. It wakes the installer via a FIFO. The daemon
uses the pinned iDroid transaction and registration code, writes a receipt under `.results`
and posts `org.oneios.installer.receipt`. The app checks both job and bundle identifier.
The flow requires no HTTP listener or additional Android companion. See [setup](jailbreak.md).

## Home on native iOS

On iPhone and iPad roots, firmware data preparation and job refresh seed
`SBDisableHomeButtonDoublePress` in the mobile user's SpringBoard preferences.
This removes the wait for a second Home press. An explicit false restores the
double-press window. Managed lockscreen and Dynamic Island settings stay separate.
A Home release also starts the existing bounded HomeCores window when enabled.
The preference and input path are host-tested. Guest response time is unmeasured.

For native [service staging](sapd.md), an overlay prepared with `--disable-sapd`
keeps the service off even if OneOS has a separately downloaded kit beside the image.
An explicit launchd opt-out also continues to take precedence.

The [native registry refresh](port-handoff/fwprep.md) clears stale MobileGestalt
answers for both the mobile account and the SystemGroup containers. It leaves
regenerated caches on subsequent boots and preserves valid customised V54 services
during the cache-only migration.

Native V54 camera preparation and sync keep the microphone presets and stereo
support for iDroidAudio's 48 kHz input. Its two channels contain the same mono
samples. The profile therefore omits cinematic array processing for this input.
The next runtime preparation refreshes the saved profile on 24B156 and 24C69.
`ONEIOS_IKERNEL_MIC=0` still omits the input. See the [recording checks](hardware.md#6-audio).

For SM-S948 rear wide capture, the V54 camera profile marks fixed-rate video
as a separate transport from the 4:3 Photo preview. The native ISP applies a live
format change after draining the previous stream and honors Stop during the handoff.
See [camera checks](hardware.md#7-camera-fable-camera-2026-11-11-camera-2026-11-12).

Native iKernel firmware preparation retains the Astronomy, Weather, Emoji,
Gradient, Kaleidoscope, Pride and Unity apps in `/Applications` for the
Settings wallpaper gallery.
On a V54 guest update, the installer checks known built-in providers in
PosterBoard store 61. If every snapshot in a version 0 descriptor cache
has just `Contents/Info.plist` and an empty `Resources` directory, it parks
`SnapshotCache.cachedb` beside the original path with a
`.oneios-incomplete` suffix. PosterBoard can then recreate the thumbnails.
The installer preserves existing backups, mixed caches, personal wallpaper
configurations and other store versions.
On existing V54 roots, guest updates move these bundles back from
`/private/var/staged_system_apps/.pruned` when the destination is absent
and the parked directory contains a regular `Info.plist`. The migration clears
the internal daemon's LaunchServices registration stores once so the next
boot scans the restored apps. Other parked apps and saved wallpaper pairs
remain in place. When an installed provider has an extension directory,
its matching `System/Library/AppPlaceholders` stub moves to
`System/Library/Posters/<app>.placeholder`. This prevents an automatic
removal request from killing the built-in provider while it populates
the gallery. The downloadable metadata stays in place.

### Guest source revisions

The [December 21 iDroid guest sources](https://github.com/tiann/iDroid/tree/2ec513e1/guest)
move encoder registration into the camera provider. OneiOS removes that constructor and
its header when adapting the provider. The native VideoToolbox service already handles
AVC and HEVC for Camera and screen capture. The separate Android panel's `camera.sock`
and its `H264H7.videoencoder` plug-in have no peer here. The signed installer includes
[the orientation retry](https://github.com/tiann/iDroid/commit/b40e40fc).

### Historical 24A446 host test

This run used QEMU. `oneios-tool build image` with
the hook builds the image set of 24A446 from the real images, and the hosted kernel boots that set under
qemu-aarch64 to launchd and about 120 processes. In that boot launchd applies the daemon policy (section 10 has
the numbers and how to check a run). The guest helpers are not built (the iOS toolchain of
`docs/building.md` section 9 exists since 2026-11-11; `helpers/build.sh` does not use it yet), so nothing of
`/private/var/oneios/bin` runs. The Metal plug-in is built with that toolchain and placed (section 7.1); not run. The tests use a generated fake root. Marks:
[F] taken from a source that is named, [I] inferred, [U] unknown until a boot.

What this part does: it takes Apple's iOS 27.0.1 system for iPhone18,2 (24A446) as it is and prepares
everything around it so that launchd, backboardd and SpringBoard come up under OneiOS's kernel on the
Galaxy S24 Ultra: which daemons run, the preferences of the first boot, the iPhone identity and display the
booter must present, where our own programs and the Metal plugin go, and how they are trusted.

Stopped-root preparation reclaims the [previous boot's retired directories](port-handoff/fwprep.md#retired-boot-directories)
that launchd moved aside. The current temporary directories remain in service.

The [Mac Shortcuts agents](port-handoff/fwprep.md#mac-shortcuts) run on demand
now that a sandboxed process cannot enumerate its compiled profile cache.
The [Mac registry](port-handoff/fwprep.md#mac-volume-identifiers) uses
36-character synthetic APFS volume UUIDs and repairs older generated values.

The [legacy iPhone 14 GB locale](port-handoff/fwprep.md#gb-locale-on-the-iphone-14-profile)
updates only the stock MPUX3 sales region. V54 keeps its configured identity.
Separate [Mac defaults](port-handoff/fwprep.md#mac-desktop-preferences) open Finder at home,
point Safari at its Cryptex and keep a wallpaper tap from moving the windows away.

## Screen recording

A stopped V54 refresh repairs missing stock `replayd`, `airplayd` and
`avconferenced` Mach listeners [from the saved cache](port-handoff/fwprep.md#screen-service-repair).
They remain available on demand. Customized jobs and explicit disables stay in place.

The [ReplayKit update](https://github.com/tiann/iDroid/commit/2b1227b2)
defaults SDR recordings to H.264. In
`/private/var/preferences/FeatureFlags/Domain/ReplayKit.plist` it adds
`recordingHEVC` with `Enabled` false only if that key is missing. An explicit
true selects HEVC again. Camera recording and AirPlay negotiate their own codec.
The update retains other settings and skips malformed files and symbolic links.
[Host checks and phone validation steps](port-handoff/fwprep.md#replaykit-recording-on-updated-roots).
