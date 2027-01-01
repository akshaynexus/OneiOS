# Inspect a phone and start a native session

[Build guide](../building.md)

First check `oneios-tool phone status` and the installed engine. Skip first-time preparation on an existing installation.

- [6. On the phone](#6-on-the-phone)
- [Restart native iOS while One UI stays stopped](#restart-native-ios-while-one-ui-stays-stopped)
- [First iKernel switch on iPhone18,2 24B156](#first-ikernel-switch-on-iphone182-24b156)
- [Android boot after iKernel installation](#android-boot-after-ikernel-installation)
- [Native iOS storage](#native-ios-storage)

## 6. On the phone

With One UI running, `oneios-tool phone preflight` runs the installed
`oneios_switch.sh --check` and shows the shell diagnostics. It checks the full
runtime and the normal image selection without switching. `phone status` uses
the quick file identity check. The manager refreshes its installed copy of
the switch script when staging a full runtime or starting a switch.
`phone ikernel update --runtime-file scripts/oneios_switch.sh=PATH` and
the corresponding return script update preserve executable mode.

With One UI restored after a native iOS session, `oneios-tool phone ios-volume`
reads the built-in speaker media level. Use `oneios-tool phone ios-volume 0` to
mute it before the next boot. Values are percentages from 0 to 100. This leaves
Bluetooth, AirPlay, ringer and Android settings alone. Check the live route and
`ikernel: volume 0.00` in the session log before starting silent playback.

### Restart native iOS while One UI stays stopped

Start a session with the updated switch script and wait for the first frame.
Use `oneios-tool phone restart-ios` for a clean guest restart or
`oneios-tool phone restart-ios --patch out/ikernel/bin/ikernel` to try a local binary.
Repeat `--patch` for additional executables named `ikernel-gpuhost` or `xnuhost`.
Use trusted Android ARM64 builds only. The command acknowledges the request.
Watch `oneios-tool phone log --follow --grep 'restarting native|session patch|guest ready'`
for the relaunch and first frame. Returning to One UI discards the session mounts.
Use normal staging for persistent changes, guest apps, scripts and add-ons.
For live logs on the phone open OneiOS → Logs. Use `oneios-tool phone pull-log out/session-logs/live --native`
to collect a native trace from the host while iOS runs.

With iOS stopped, use **Jailbreak and hardware options** in the full Android app or run
`oneios-tool phone ikernel install-jailbreak` after building the archive. If the app reports a missing
`/data/adb/ksu/bin/busybox` followed by a SHA-256 mismatch, update the staged runtime and retry.
See [setup and rollback](../jailbreak.md).

### First iKernel switch on iPhone18,2 24B156

Install the matching runtime and the original 27.2.1 image in OneOS. Allow **24 GiB free**
in addition to the installed image. Select iKernel and switch once. Leave One UI running
while preparation finishes. The first switch verifies and extracts the System and OS
cryptex volumes. It reuses a verified V54 device tree from the phone's image build or
fetches that member and IPSW metadata from Apple. Later switches reuse the prepared root.

For a manual preflight or first install with iOS stopped, run the following from the host.
The CLI requires an explicit serial. For the Galaxy S25 Ultra set
`ONEIOS_IKERNEL_MODELS=SM-S938` in the host environment. The app does not require this variable.

```sh
oneios-tool phone --serial SERIAL ikernel prepare-v54 --check
oneios-tool phone --serial SERIAL ikernel prepare-v54
```

The check reads an existing root or checks first-install prerequisites without downloading
or extracting. The install verifies both volume hashes before running the guest formatter.
Do not erase a partial root, an existing `disks/` directory or interrupted `.ikernel-prepare/`
to make a check pass. Preserve them and repair the installation or select hosted XNU.
See [native startup](../native-runtime.md#first-switch-and-loader-check) for the proof lines.

#### Android boot after iKernel installation

For an existing V54 installation, update the runtime and switch to iKernel once.
Fresh installs include this step. Leave One UI running while Android checks the
SELinux labels under `/data/local/tmp/oneios/ikernel-root` and any verified V54
rollback copies. The guest stays in place. The first pass can take several minutes.
The V54 update stamp tracks guest files, model, build, installer, camera tool and
installation options. Changing only a host binary such as xnuhost or a GPU add-on
no longer forces a guest update. The first use of the new stamp may require a full pass.
`switch.log` shows a `CHECKING` step for each root. The switch continues even if
the app's log viewer pauses.

With iOS stopped, you can also run pending checks from the host and see preparation
output as it happens. For an SM-S918B, use the following command.

```sh
ONEIOS_IKERNEL_MODELS=SM-S918 oneios-tool phone --serial SERIAL ikernel prepare-v54
```

On later Android boots, `init` can [skip the guest tree](../native-runtime.md#android-boot-and-selinux-labels)
when the SELinux rules still match. If a label check fails, iKernel can still
start, but the Android boot delay may persist. The next switch retries that root
once. Further attempts wait for a guest or Android update. Add `--repair` to the
command above to retry sooner. Custom roots, storage measurements and `--check`
skip the label pass.

#### Native iOS storage

In OneOS select **iOS → On this phone → iOS storage**. With every engine it shows what the iOS image, its data, the
runtime, the Gunyah guest and old files use, and deletes the old ones you tick
([Android app guide](https://github.com/akshaynexus/OneOS/blob/f09d40318bc2d952a2df67ad896db61481661b51/docs/oneios.md)). In iKernel mode, **Change how much space iOS can use** opens the size.
Choose automatic sizing or enter a total in whole GiB. The host CLI uses the same setting.

```sh
oneios-tool phone ikernel storage
oneios-tool phone ikernel storage --gib 32
oneios-tool phone ikernel storage --auto
```

With the default native 24B156 root, change the size in One UI and switch to iOS
to apply it. Use a larger or smaller total within the displayed range. It includes
iOS itself and its data. The tool refuses to go below measured use or above
available shared space after leaving 2 GiB for One UI. Automatic uses that maximum.
This changes [reported capacity](../native-runtime.md#native-iphone-storage-reporting)
without deleting data or enforcing a physical quota. A live query gives an estimate.
For a target of 10 GiB free, add 10 to the measured usage and round up, or leave
Automatic enabled. Check the available amount before a large download. Firmware
preparation v27 restores the stock update service on demand. The native port
still targets the 24B156 image. A successful space check does not validate
in-place installation or boot of a new build. Keep automatic updates off
during compatibility testing.

**Repair a missing launchd.** With iOS stopped, install the updated runtime and use
**Repair iKernel** in OneOS or run `oneios-tool phone --serial SERIAL ikernel prepare-v54 --repair`.
The default root must have a standard 24B156 installation marker and matching build.
Allow 1 GiB free for this repair. The tool verifies the staged `os.img` size and SHA-256,
then restores only `launchd` if `/sbin` exists or the entire stock `/sbin` if it is absent.
It refuses links, non-directories and group- or world-writable `/sbin` directories.
It never overwrites an existing entry and rolls back the restoration if the native root
check fails. Guest data and disks stay in place. Run the check above again before switching.
For reports like [#327](https://github.com/akshaynexus/OneiOS/issues/327), include
the complete final **iKernel repair (restore)** or **iKernel repair (verify)** message.
The initial missing-launchd check alone cannot distinguish a missing file from a
missing directory. Rebuilding the image preserves the existing native root.

**Normal updates need no host tool.** Install the new runtime in OneOS and switch to
iKernel. Before stopping Android, the switch updates the default 24B156 root with
the matching Reims bundle, DNS, audio, camera, GPS and AirPlay settings. It seeds
[ReplayKit AVC](../port-handoff/fwprep.md#replaykit-recording-on-updated-roots) on
fresh and upgraded roots unless the guest already chose a recording codec. It also
[restores the seven parked wallpaper providers](../userland.md) and refreshes
LaunchServices registration on the next boot when a provider moves. It checks
the V54 tree and avoids custom roots. Island controls and SAPD remain opt-in.
For development, custom files or rollback, use the [V54 update guide](v54.md#update-a-stopped-native-v54-root).
