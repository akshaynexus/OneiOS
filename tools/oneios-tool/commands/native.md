# Native update and rollback

[CLI reference](../README.md)

Inspect the installed version and preserve matching originals. Use the narrowest update for the current engine.

- [phone](#phone)
- [Native V54 update and rollback files](#native-v54-update-and-rollback-files)
- [Live native checks](#live-native-checks)

## phone

`phone preflight` runs the installed switch script's full read-only check in One UI,
including shell errors that the manager's quick status check can omit. A switch
refreshes the script from the staged runtime before repeating the checks.
Incremental `phone ikernel update --runtime-file` installs of
`scripts/oneios_switch.sh` and `scripts/oneios_return.sh` keep mode 0755.

`phone ios-volume [PERCENT]` reads or sets the saved speaker media volume on a
stopped native iOS root after returning to One UI. Use 0 to mute or 100 for
maximum. The command verifies the original file before replacement and reads
back the result. It does not change other audio routes or Android volume.

Use `oneios-tool phone restart-ios` after native iOS reaches its first frame.
Add `--patch PATH` once for each trusted Android ARM64 executable named
`xnuhost`, `ikernel` or `ikernel-gpuhost`. The host verifies the transfer before
requesting teardown. The replacement applies only to this session. Check the new
first frame with `phone log --follow --grep 'guest ready'`. See the
[restart procedure](../../../docs/building.md#restart-native-ios-while-one-ui-stays-stopped).

### Native V54 update and rollback files

OneOS handles ordinary updates on the next iKernel switch. `build package --with-ikernel`
includes the signed DNS, audio, camera, GPS, Ultra layout, VPN status, SpringBoard startup guard, Camera zoom and OneiOS companion files under `lib/guest/ikernel/24B156/`.
For prebuilt inputs, supply the guest files from
`oneios-tool build ikernel guest --guest-parts audio,camera,dns,gpsd,ultra-island,vpn-auth,boot-guard,status-bar,camera-zoom,oneios-app,installer`.
The Camera zoom shim is prepared automatically only on verified `SM-S948*` devices; unsupported models do not receive it. Older kits can omit the Ultra helper or the companion. New releases require both.
On SM-S928 the optional helper
corrects the compact Home grid without changing Island preferences.
Use `oneios-tool phone conf set ikernel-home-grid=0` to opt out or
`oneios-tool phone conf unset ikernel-home-grid` to restore automatic selection.
The change takes effect at the next V54 switch. A separately installed Island
library remains owner-managed.
An older prebuilt with none of them requires the guest build tools. Manual
`sync-v54` remains available for development and optional Island controls.
For S26 Ultra native cellular, run `prepare-v54` after a full sync: the sync
removes the obsolete cell-data launchd job, but does not remove its executable
or synchronize the guarded dual-SIM cache adaptations. An obsolete executable
also makes `prepare-v54 --check` request a guest refresh.

`oneios-tool phone --serial SERIAL ikernel prepare-v54 --check` checks the takeover
root or the inputs for its first install. Omit `--check` to prepare a missing or empty
default root from the staged iPhone18,2 `24C69` (iOS 27.3) or `24B156` (iOS 27.2.1)
volumes while iOS is stopped. OneOS runs this on the first iKernel switch. `prepare-v54`
stages both `reims-graphics.bundle` and the mandatory verified
[UniXNU/NativeMetal](https://github.com/UniXNU/NativeMetal) bundle matching the target OS
build (`lib/guest/<build>/NativeAdrenoMetal.bundle` or `lib/guest/NativeAdrenoMetal.bundle`)
so users can switch between `ikernel-gpu-engine=reims` (default) and `nativemetal` in the
Switches UI. The
internal `--local STAGE` form runs on the phone without adb. It never replaces a
nonempty root or prepares a custom path. Allow 24 GiB free and internet access if the
signed device tree is absent from the image build cache. See [first switch](../../../docs/building.md#first-ikernel-switch-on-iphone182-24b156).

On Android, `prepare-v54` lets the system cache a digest of the SELinux rules for the
verified default root. Android can then [skip the guest tree at boot](../../../docs/building.md#android-boot-after-ikernel-installation).
After updating the runtime, switch once or run `prepare-v54` with iOS stopped.
The host CLI streams preparation output as the phone checks pending roots.
Fresh installs, guest updates, firmware staging and selection also cover verified
V54 copies in private slots. The first pass can take several minutes. Each root
gets one automatic retry on failure. Use `--repair` to retry before the next
guest or Android update. `--check` remains read-only.

With iOS stopped, `oneios-tool phone --serial SERIAL ikernel prepare-v54 --repair`
can restore missing `/sbin/launchd` or the OS cryptex from the matching verified
`24C69` or `24B156` system image in a standard default installation. If the entire
`/sbin` directory is absent it restores the stock directory atomically. It refuses
unsafe paths, preserves existing files and rolls back the restoration if the native
root check fails.

`oneios-tool phone --serial SERIAL ikernel home com.apple.mobilesafari` locates one
or more requested app IDs in the saved native Dock, pages and folders. It prints
one-based positions, omits neighboring apps and keeps no layout file. These are
saved entries, which can differ from visual slots on pages with widgets.

For `phone ikernel`, set `ANDROID_SERIAL` or use `phone --serial SERIAL ikernel …`, even with one
device connected. These commands target an installed takeover root. Stop iOS and standalone
guest processes first. The standalone `ikernel stage`, `prepare-root` and headless `boot`
commands use a separate root. See the [full procedure](../../../docs/building.md#6-on-the-phone).
The headless `run` and `boot` commands pass the staged program and arguments directly across the cgroup
launcher. The startup check and `stop` read the PIDs in `cgroup.procs`. A zero file size alone does not
mean the group is idle.

With the V54 guest stopped, `oneios-tool phone ikernel island` reads the
installed Ultra Island library SHA-256 and the saved mode, top offset, scale
and activity preference. To update just that installed library after a
verified backup, use
`oneios-tool phone ikernel update --ultra-island out/motion-island/guest/usr/local/lib/liboneios-ultra-island.dylib`.
The command checks the supported Ultra model, 24B156 cache, Mach-O header
and installed file. It leaves launchd and user settings alone. To roll back
use the same option with the backup's
`ikernel-root/usr/local/lib/liboneios-ultra-island.dylib`.
Use `sync-v54` for a first installation.

```sh
export ANDROID_SERIAL=SERIAL
umask 077
mkdir -p out/private
oneios-tool phone ikernel status
oneios-tool phone ikernel backup --out out/private/before-v54
oneios-tool build ikernel guest --guest-parts tests --out out/ikernel
oneios-tool phone ikernel clockcheck --from out/ikernel
oneios-tool phone ikernel aiocheck --from out/ikernel
oneios-tool phone ikernel ipccheck --from out/ikernel
oneios-tool phone ikernel backportcheck --from out/ikernel
oneios-tool phone ikernel netbench --from out/ikernel
G=out/ikernel/guest
oneios-tool phone ikernel sync-v54 \
  --dns "$G/usr/libexec/idroid-dns" \
  --camera-provider "$G/System/Library/MediaCapture/ISP.mediacapture" \
  --ultra-island "$G/usr/local/lib/liboneios-ultra-island.dylib" \
  --oneios-app "$G/Applications/OneiOS.app"
```

`phone ikernel companion [--allow-treble]` locates the system companion, matching
`OneiOS.app` bundle containers and saved Home Screen positions. With iOS stopped,
`--pin out/ikernel/guest` checks the installed system bundle against the built guest kit
and adds missing placements on a new last page. `--restore companion-home.XXXXXXXX`
uses the printed private backup name and refuses later layout changes. Neither option
installs apps or changes registration. See [Native companion icon](../../../docs/building.md#native-companion-icon).

`backup` requires a new directory and an installed `runtime/bin/ikernel`. It hashes a fixed subset
of up to 22 runtime and guest files including `libreims_vgpu.so`, `ikernel-gpuhost`, `oneios-camera`, `camctl`, the audio driver and plist, checks the host copies and confirms the manifest
is unchanged before writing `SHA256SUMS`. Review the manifest for coverage. Preserve any other
files you will replace separately. The backup excludes user data. Keep it private.

Both `prepare-v54` and `sync-v54` seed [ReplayKit recording](../../../docs/userland.md#screen-recording)
when the domain lacks a codec choice. Manual sync checks for a linked path and
a changed file before writing. Malformed overrides stay in place. A fresh
domain gets mode 0644, existing files retain their mode and guest metadata.
The v31 launchd refresh repairs missing stock AirPlay and ReplayKit listeners
on demand, keeping local jobs and overrides. See the
[firmware checks](../../../docs/port-handoff/fwprep.md#screen-service-repair).
Local preparation of a stopped default V54 root also removes the contents of
[retired boot directories](../../../docs/port-handoff/fwprep.md#retired-boot-directories).
Check-only runs leave the files untouched.

On a stopped iOS root, `fwprep wifi -root DIR` registers the native Wi-Fi service in
the current location. Adding `-remove` [removes the service from all locations](../../../docs/port-handoff/fwprep.md#wi-fi-service-removal)
and preserves other services and their proxy settings.

The separate `fwprep locale` command handles the
[legacy iPhone 14 GB sales region](../../../docs/port-handoff/fwprep.md#gb-locale-on-the-iphone-14-profile)
without altering V54 or custom identities. Mac registry refresh updates
[old synthetic volume UUIDs](../../../docs/port-handoff/fwprep.md#mac-volume-identifiers)
where the generated value still matches.
Mac Data and job preparation preserve existing choices when adding
[desktop preferences](../../../docs/port-handoff/fwprep.md#mac-desktop-preferences).
For the updated kernel, `out/ikernel/host/fwprep job -root DIR` on a stopped
Mac root also restores missing [Shortcuts listeners](../../../docs/port-handoff/fwprep.md#mac-shortcuts)
from the original launchd files. The `mac-4` pruning stamp keeps the update idempotent.

[`clockcheck`](../../../docs/port-handoff/clockcheck.md) runs the signed guest test in the stopped
takeover root with the installed kernel. It checks the 125/3 timebase, session identity,
system and calendar services, a 10 ms wait and two local clock conversions. The result
contains only intervals and checks. This test makes no network connection.

[`aiocheck`](../../../docs/port-handoff/boot45-playback.md) uses the same stopped root and
the signed `guest/usr/local/bin/aiocheck` built by `--guest-parts tests`. It writes
two 16 KiB blocks to an unlinked file, waits on a list and reads the ranges in reverse
order. It checks the data, gap, guard bytes, request reuse and completion status.

[`ipccheck`](../../../docs/port-handoff/idroid-c5efe1f5.md) runs a signed named-semaphore and Mach
port regression on the same stopped root. One post must allow exactly one wait. It duplicates
and drops the send right on both a work interval and an audit session, checking the name after
each drop. Expect `ipccheck ok permits=1 work_interval=retired audit_session=retired`.

[`backportcheck`](../../../docs/port-handoff/idroid-next.md) checks valid and invalid
Mach handoffs, 8 GiB VM alignment, task memory headroom, local UDP and 6,000 kqueue
cycles. It then runs the upstream `workgroup`, `once`, `kqclear` and `exitquiet`
tests. Each command checks the signed program, enforces a 30 s limit per program
and cleans up the temporary upload. Use the repository's rebuilt CLI.

`netbench` accepts the parent of `bench/` (default `out/ikernel`). It verifies both binaries,
runs four 64 MiB TCP transfers on loopback and removes temporary files. For each receive size
(16,384 and 65,536 bytes) the Android result precedes the iKernel result. Compare elapsed time
and call counts over repeated pairs. The [benchmark](../../../docs/port-handoff/netbench.md)
excludes Wi-Fi and Internet traffic. The separate `phone ikernel bench` drives live touch gestures.

Pass only the file options you need to `sync-v54`. The `--dns` option requires the default signed UDP-only helper and
checks for a single stock DNS-SD Mach listener. Without it a legacy helper retains its old job.
Restore the DNS helper and its matching launchd cache together for rollback. `--camera-provider`
updates ISP.mediacapture with the V54 profile. `--ultra-island` checks the Galaxy Ultra model
and 24B156 cache UUID. Pass the entire app directory with `--oneios-app`. Other supported inputs
are `--devicetree FILE`, `--audio-driver DIR` and `--gpsd FILE`.

Before a native update, run `phone ikernel backup --out NEW_DIR` with iOS stopped.
The backup includes `runtime/bin/oneios-encoder` when installed so you can restore
the encoder helper alongside the matching iKernel.
For [full-firmware recovery](../../../docs/building.md#stage-a-native-273-upgrade),
also keep a separate firmware archive. The host checks the three fixed system
trees against an independent walk by the phone CLI. Staging retains the old guest's
Data, copies it locally into a separate root, and leaves the active selection
unchanged. Selecting a build checks its SystemVersion, device tree and native
boot files and exchanges both directories with the other slot. An offloaded
system requires its firmware folders back before it can be selected.
The inputs receipt selects the profile by basename under `profiles/`.
Use `--profile FILE` to supply the trusted profile explicitly. V54 hardware
identity, the target build and each member's size and SHA-256 must match.
This host recovery command is independent of the Settings OTA service.

The private backup covers up to 44 installed files, including both copies of the startup guard and the phone's
`runtime/bin/oneios-tool` that prepares the V54 guest, the launchd cache and its overrides.
The GPU files include the installed compiler, Vulkan shim, loader hooks, Turnip driver,
notices, bundle plist, build record, both Reims binaries, library and Rust GPU host.
Compare the saved files against `phone sums` before updating. Keep them together for rollback.
`phone ikernel update --runtime-file REL=PATH` installs the Reims and Turnip libraries
with the package's mode 0755 even when the local input is a private backup.

For runtime updates, `phone ikernel update` accepts `--ikernel FILE`, `--xnuhost FILE`,
`--gpuhost FILE` and repeatable `--runtime-file REL=PATH` relative to `runtime/`.
The runtime Reims executable at `lib/guest/reims-graphics.bundle/reims-graphics` retains mode
0755 and its `lib/guest/reims-graphics.build.json` record uses 0644. Pass `--bundle FILE` for
the guest executable and `--registry FILE` for a replacement guest registry.
For the [OneOS upgrade](../../../docs/building.md#stage-a-native-273-upgrade),
`update-v54` requires a complete OneiOS companion kit before fetching firmware.
An older host-assisted kit cannot replace a system that already has the app
unless the kit supplies the companion. Before registration the tool verifies the
copied data and restores verified hard links split by the copy, without linking
back to the original installation. `prepare-v54 --check` reports unfinished system and disk
exchanges without modifying them. Normal preparation recovers the original
pair under the stage lock.

Within `lib/guest/ikernel/24B156/`, native binaries use package mode 0755
and the plists and icons use 0644. The two packaged `OneiOS.app` icons use
`-2x` and `-3x` in place of `@2x` and `@3x` for compatibility with OneOS.
Apply a staged kit with `phone ikernel prepare-v54`. This restores the iOS icon names.

`oneios-tool phone ikernel rebuild-icons` parks the entire V54 icon cache with
iOS stopped. Stage the matching Android CLI first. Use `--restore` for
[rollback](../../../docs/userland.md#persistent-icon-recovery) without losing a replacement.

`oneios-tool phone ikernel repair-ambient-clock` moves the broken V54 ClockPoster tree to a private
backup with iOS stopped. It requires two matching crashes in the session log, ambient configurations
without descriptor identifiers and empty descriptor directories. It leaves SQLite alone. See
[recovery and rollback](../../../docs/userland.md#ambient-clock-recovery).

If first-boot migration replaced the setup seed, stop iOS and use
`oneios-tool phone -s SERIAL ikernel repair-setup-seed --allow-treble` on the flashed GSI.
The command checks the prepared root and accepts only a 90-byte binary
`com.apple.purplebuddy.plist` containing just `lastPrepareLaunchSentinel` with a date
and integer 1. It keeps that marker, reapplies the installer's setup keys and preserves
guest ownership and mode metadata. Other preferences, activation and lock settings
stay unchanged. Save the printed on-device backup path. The command checks the old
and replacement hashes and refuses to replace a changed or already repaired file.

Running `sync-v54` without file options applies v31 policy. It restores missing stock
`rapportd` ([PairingManager](../../../docs/port-handoff/airplay-services.md)), `deviceaccessd`,
`coreduetd`, `biomed`, `searchd`, [`intelligentroutingd`](../../../docs/port-handoff/media-routing.md)
and the [account and store jobs](../../../docs/userland.md#native-iphone-storefront-jobs)
on demand from `System/Library/xpc/launchd.plist.orig`.
The [Store and Music migration](../../../docs/userland.md#native-app-store-and-music-service-audit)
restores shared providers and selected stock account, subscription, library and download events.
It restores `dmd` for Screen Time and removes the unresponsive H2 job
generated by v24 or v25 unless explicitly enabled or locally modified.
Version 27 restores the stock `com.apple.mobile.softwareupdated` listener on
demand. It preserves the Automatic Updates preference. The tool does not
request a download or install. The supported native image remains 24B156.
It retains custom event dictionaries and leaves the Watch policy unchanged.
It also adapts the `spaceattributiond` device-tree condition for per-app storage sizing.
The installed phone tool also restores these jobs during a V54 guest update in `prepare-v54`.
For these jobs only an actual restoration clears an old disable. Later explicit disables survive.
With either cellular setting the sync also restores missing `duetexpertd` and `mobileassetd` for
Add New Wallpaper and `passd` and `financed` for Passbook widgets.

On Galaxy S25 Ultra, `prepare-v54` and `sync-v54` restore CommCenter, its mobile helper and
on-demand CallKit listeners by default only when Android reports `SM-S938*`, `pa3q` and
`SM8750` together. Both commands apply the S25 Ultra's `native-cellular` setting from the
base image, then the image overlay, then the session config. The matched S26 Ultra still
requires `s26-cellular=1` and keeps its
separate dual-SIM adaptation. Other phones require `native-cellular=1`. An explicit
`native-cellular=0` disables cellular on all phones.

For the S25 Ultra, stage the updated runtime and run
`ONEIOS_IKERNEL_MODELS=SM-S938 oneios-tool phone --serial SERIAL ikernel prepare-v54`
with iOS stopped. OneOS also prepares the guest at the next switch. A change in the effective
cellular setting triggers a refresh even with the same runtime. The phone tool updates the
three cellular launchd overrides on existing roots and after copying Data during a firmware
upgrade, preserving unrelated overrides. This migration is host-tested only.

Each V54 sync rebuilds the identity file and registry from the current phone. The first
reported version in Android's comma-separated `gsm.version.baseband` supplies `baseband_version`
and the `/baseband` properties `baseband-firmware-version` and `firmware-version`. Empty and
`unknown` slots are skipped. If the property is unavailable or unusable, the rebuilt files
omit all three fields even with a configured IMEI. This metadata does not establish modem startup
or network registration. Re-run sync with the rebuilt host CLI to clear an older placeholder.

If a saved Home Screen layout lacks OneiOS, installing the companion adds a page at the end.
Existing icon placements, folders and widgets stay in their original slots.

### Live native checks

- **Wi-Fi.** Run `oneios-tool phone wifi throughput --save before.json` before a foreground transfer
  and `oneios-tool phone wifi throughput --since before.json --save during.json` during it.
  Take samples at least 100 ms apart on the same phone, boot, interface and session. The JSON stores numeric
  snapshots. The terminal gives wlan0 RX/TX Mbps and CPU load over the interval. TCP and UDP deltas
  cover the whole system including loopback. The largest external socket can change between samples.
  See [interpreting throughput](../../../docs/port-handoff/boot39-throughput.md).
- **LAN speed.** `oneios-tool phone wifi lan` measures a 64 MiB download from the PC to
  wlan0 on a trusted local network. Use [`--phone-listen`](../../../docs/port-handoff/boot42-lan.md)
  when the PC needs to initiate the connection. Keep Internet tests separate.
- **Bonjour.** `phone wifi bonjour` reports passive group and UDP 5353 counts. After DHCP,
  `--browse` asks guest mDNSResponder for AirPlay and RAOP on en0 for 5 seconds by default
  (`--seconds 1` through `30`). Repeat `--receiver NAME` for local exact matches, ignoring ASCII
  case. Without filters it prints active counts. A timeout is inconclusive. A
  [discovery match](../../../docs/port-handoff/airplay-browse.md) cannot confirm pairing or playback.
- **eSIM.** `phone sim esim` reports One UI inventory outside takeover. During takeover the
  `esim-check:` line reports unknown host fields and guest QMUX evidence. A bidirectional exchange
  establishes transport only. Check `ios_endpoint`, `settings_add_esim` and `add_esim` separately.
  [Provisioning](../../../docs/port-handoff/esim-settings.md) remains blocked.
- **Playback.** Use [`phone media-waits`](../../../docs/port-handoff/media-waits.md) during
  native takeover. Compare two snapshots only when session and process start times
  agree. The snapshot includes AirPlay TCP queue sizes and timers without
  addresses. Add `--client NAME` to include one exact guest process name
  (1–14 ASCII letters, digits, dots, hyphens or underscores) and its TCP
  and UDP queues. Counters and wait states cannot establish audible playback.
  Add `--stacks` for the playback daemon or `--clock-stacks` for the clock
  daemon. Each writes guest stacks asynchronously to the private host log.
  Run [`phone media-sample`](../../../docs/port-handoff/boot45-playback.md) and open its
  printed URL in Safari on the test phone. It serves a 40-second, 48 kHz stereo WAV
  locally and removes its temporary adb reverse mapping. Check the final contiguous
  byte count, then confirm playback and a seek after the server exits.
- **Capture.** Use `phone pull-log DIR --native` before returning to One UI. Use
  `oneios-tool phone screenshot --out out/private/current.png` on an awake, upright SDR iKernel
  session with the updated runtime. The host writes a new mode-0600 sRGB PNG from the compositor
  before panel color calibration and brightness. Add `--photos` for the
  [guest's Power + Volume Up screenshot](../../../docs/port-handoff/native-screenshot.md). It leaves
  the original in iOS Photos and works in hosted or native takeover. Full-Screen Previews may
  require manual saving. Take screenshots outside benchmarks.

[Boot 40 on the S24 Ultra](../../../docs/building.md#native-phone-validation)
([PR 275](https://github.com/akshaynexus/OneiOS/pull/275)) verified 16 backup files, ran paired
netbench, synced V54 and reached the native first frame. The first screenshot produced no new PNG.
