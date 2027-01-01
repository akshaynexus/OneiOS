# Check a running native session

[Build guide](../building.md)

Use the checks that match the symptom. Confirm the first frame, the behavior under test and return to Android. Keep logs private.

- [Check a live native takeover](#check-a-live-native-takeover)
- [Native phone validation](#native-phone-validation)
- [Native companion icon](#native-companion-icon)
- [Native display and service diagnostics](#native-display-and-service-diagnostics)

## Check a live native takeover

After hosted image removal, use `$T phone status` with iOS stopped. Confirm
iKernel, the installed build (`24B156` or `24C69`) and a ready preflight.
`$T phone switch` accepts this combination when the runtime advertises
`ONEIOS_IKERNEL_WITHOUT_IMAGE=1` and `image/`, `image.conf`, `image.ids` and
`image.sha256` are all absent. Any remaining entry keeps the manifest check.
`$T phone image-check` always requires a hosted image. Restore the image to
use hosted XNU or prepare a new iOS root. This path was host-tested only.

With the prepared root and `engine=ikernel` selected, run `$T phone switch`. Follow startup with
`$T phone log --follow --markers --grep 'versions:|guest ready: first frame'`. Check for
`engine ikernel` in the versions line and `guest ready: first frame` in the session log.
Use `$T phone return` after collecting evidence.

```sh
$T phone wifi bonjour
$T phone wifi bonjour --browse --seconds 6 --receiver 'Example TV'
$T phone sim esim
$T phone wifi throughput --save out/private/wifi-start.json
# Start the foreground download and sample again while it is transferring.
$T phone wifi throughput --since out/private/wifi-start.json --save out/private/wifi-end.json
$T phone wifi lan --phone-listen
```

The [LAN test](../port-handoff/boot42-lan.md) transfers 64 MiB from this host to wlan0 over
a direct LAN route. Use `phone wifi lan` to have the phone initiate the connection, or
`--phone-listen` to have the PC connect to the temporary phone listener. Use a trusted
local network. This isolates the local transfer from Safari and the Internet path.

The passive [Bonjour check](../port-handoff/airplay-browse.md) counts mDNS memberships and wildcard
UDP 5353 binds. After DHCP, `--browse` asks the guest for AirPlay and RAOP instances on en0.
Repeat `--receiver` to match more names locally or omit it for counts. A match proves discovery
only. Pairing, video and audio require separate checks. Run [the eSIM check](../port-handoff/esim-settings.md)
also beside One UI for host inventory. During takeover, `guest_qmux=bidirectional` confirms modem
traffic. Native iOS has no independent provisioning endpoint and `add_esim=blocked` still applies.

The [throughput check](../port-handoff/boot39-throughput.md) needs two samples at least 100 ms apart
in the same boot, session and interface. It measures all wlan0 traffic using the phone clock.
TCP and UDP counts are system-wide, including loopback. A PHY rate or the largest external TCP
socket alone cannot establish Safari's speed. The numeric JSON contains no peer or network names.

Collect the [native log](../port-handoff/native-pull-log.md) before returning. Use a fresh directory
and a local main cache with its siblings from the matching build. Omit `--dyld-cache` if unavailable.

```sh
MAIN=out/dsc-24B156/dyld_shared_cache_arm64e
$T phone pull-log out/private/native-boot --native --dyld-cache "$MAIN" --keep
$T ioslog show out/private/native-boot/native --boot last --dyld-cache "$MAIN" \
  --proc SpringBoard -o out/private/native-boot/springboard.txt
```

`--native` reads only current Persist and Special traces newer than `session/xnuhost.pid` plus
metadata. By default it requires a live iKernel session. After a crash or return to One UI,
use `$T phone pull-log DIR --native --stopped` before the next switch replaces the PID
and exit record. Both modes conflict with `--live` and `--boot`. Host decoding
writes private `ioslog.txt`, `ioslog-health.txt`, `ioslog-keyboard.txt` and `ioslog-haptics.txt`.
`--keep` retains the completed raw transfer in `native/db/` for the second command even if
decoding fails. Without it the CLI deletes the raw transfer. Keep reports and traces private.

On a flashed standalone iKernel GSI, run `$T phone pull-log out/private/gsi-boot --keep`
with a fresh directory. For the latest boot this selects native traces automatically, including
after the Treble service exits. The stopped check matches the PID in `logs/xnuhost.log`
and the exit in `logs/treble-init.log`. A boot that ended before logd flushed may have
no current traces. Save the runtime log with `$T phone log --save out/private/gsi-host.log`.

Use `$T phone gsi service status` on the booted GSI to read the init state, slot,
uptime and boot reasons.
`$T phone gsi service stop` and `$T phone gsi service start` request that Android init
stop or start `oneios_treble`. Both require `ro.oneios.treble.standalone=1` and leave
slot selection and rollback intact. Requests are asynchronous. Confirm the service
has stopped before replacing runtime files. Follow a start with `$T phone log --follow`.

The Mi A3 GSI defaults to uncompressed Turnip and a conventional notch. To revert,
set `ikernel-turnip-uncompressed=0` and/or `ikernel-dynamic-island=1` in
`xnuhost.conf` before the next start. For one uncompressed launch while opted out,
stage the matching runtime
and use `$T phone gsi service start --turnip-sysmem-once` on the stopped iKernel GSI on B.
Confirm `TU_DEBUG=sysmem,noubwc` in the GPU log. An explicit `TU_DEBUG` takes precedence.
The request expires on consumption or a Linux reboot and leaves boot retries unchanged.

For one comparison with Turnip's automatic tile selection, use
`$T phone gsi service start --turnip-auto-once` under the same conditions.
Verify `TU_DEBUG=noubwc` in the log. Use only one preset per launch. A hardware
reset can still trigger the bootloader's normal fallback to the other slot.

For a reboot loop use `$T phone -s SERIAL gsi recover --slot b --pstore out/console.log`.
The command waits once for the named root ADB device, or acts immediately if online.
It checks the running slot and the `oneios_treble` service before requesting a stop.
If the standalone property is still absent during early init, recovery also requires
the exact service entry in `/system/etc/init/oneios-treble.rc`. It reports uptime,
boot reasons and the immediate service state. Check `gsi service status` to confirm
the asynchronous stop. This does not prevent a later init trigger or the next boot
from starting the service. The optional `--pstore` saves up to 4 MiB of the previous
console to a new mode-0600 file if available. Keep the file private.

When `phone log` shows `GSI held after TZ-xpu-uio reset`, use
`$T phone -s SERIAL pull-log out/previous-guest --native --stopped` before starting the service.
The guard has a new PID but no guest. The reader checks the previous iKernel log and the two
adjacent launch records in `treble-init.log`, then selects trace files modified between the
interrupted launch and the guard. Logs buffered at reset can be lost.

For a stall on the flashed GSI, identify the host Linux PID with `$T phone procs --seconds 0`.
Session rows such as `SpringBoard [ikernel]` use the guest name from the process sample.
Linux limits the name to 15 bytes, so use the PID to distinguish duplicate names.
Use `$T phone procs --seconds 2` for CPU shares. Each guest's percentage counts its own
user and system time. The session total excludes children that exit before the second
reading because their lifetime CPU time cannot be assigned to that interval reliably.
Replaying a saved `--raw` capture with `--from` applies the same accounting.
Run `$T phone gsi stacks HOST_PID` for launchd or a direct iKernel child. It shows thread waits
where available and requests a guest stack dump through the process's SIGPWR handler. Look for
`ikernel: thread` in `$T phone log` and keep the log private.

For a playback stall, run [`$T phone media-waits`](../port-handoff/media-waits.md) once before
the route change and again during the stall. The command reports selected media services'
wait classes and I/O counts. Match the process start time as well as PID before comparing
samples. Take the native log capture in the same active session.
The snapshot includes `clocksyncd` and the TCP queue sizes and timers for
`airplayd` without endpoints. Use `$T phone media-waits --stacks` for
`mediaplaybackd` or `$T phone media-waits --clock-stacks` for `clocksyncd`.
Each requests a guest stack dump in the private host log. Collect the frames with
`$T phone log --save out/private/playback.log` after the dump completes.

When the app handles its own downloads, use `$T phone media-waits --client YouTube`
or `$T phone media-waits --client Music`. The extra row includes the app's TCP
queues and total UDP queue sizes. These are instantaneous queue readings.
Check the player's buffer and frame counters separately.

To exercise Safari's direct URL cache without a receiver, run `$T phone media-sample`
and open the printed loopback URL in Safari. The command serves a generated 40-second
stereo WAV through a temporary adb reverse mapping, checks coverage across byte ranges
and removes its mapping. `contiguous_bytes=7680044` confirms delivery to the socket.
Verify [buffering, playback and replay](../port-handoff/boot45-playback.md) separately.

Use `$T phone screenshot --out out/private/current.png` to capture the awake native iKernel
compositor in upright SDR. The updated runtime supplies one frame, and the host writes a private
sRGB PNG with the red and blue channels in display order. Capture happens before panel color
calibration and brightness. For a screenshot saved by iOS in Photos, use the
[`--photos` option](../port-handoff/native-screenshot.md) on an unlocked, non-sensitive screen.
Take both types of captures outside performance measurements.

## Native phone validation

On 2026-12-14, S24 Ultra Boot 40 ([PR 275](https://github.com/akshaynexus/OneiOS/pull/275))
verified 16 rollback files, completed both netbench pairs before and after the runtime update,
and synced the V54 DNS, camera, Island, companion and launchd changes. The switch reached
`guest ready: first frame` with `engine ikernel`. The first native log pull decoded two current
traces and wrote all three reports. The first screenshot attempt produced **no new PNG**.
The first Bonjour browse matched one of two requested names for AirPlay. A second browse
with the exact advertised suffix matched both, including one RAOP service. The eSIM report
showed bidirectional QMUX traffic and blocked provisioning. Local records are in
`out/session-logs/2026-12-14/boot40/` (`backup.log`, `netbench-pre.log`, `netbench-after.log`,
`sync.log`, `start.log`, `early.log`, `bonjour-first.log` and `sim-first.log`). These checks leave
camera preview, Island layout and AirPlay playback unverified.

For touch testing, `oneios-tool phone ikernel home com.apple.mobilesafari` reads the
saved SpringBoard layout on an installed takeover root. Supply up to 32 bundle IDs.
Only requested entries are printed. Page, Dock and folder positions are one-based.
`mixed-layout` indicates a non-icon entry earlier on the page, so entry numbers
are unsuitable as grid coordinates. A missing placement does not establish
whether an app is installed. The command makes no layout changes.

## Native companion icon

With `ANDROID_SERIAL` set to the intended device, check the companion on the flashed GSI.
The first command is read-only and works during a session. The remaining commands are for
a missing placement when a verified system companion exists and iOS has saved Home pages.

```sh
oneios-tool phone ikernel companion --allow-treble
oneios-tool phone gsi service stop
oneios-tool phone ikernel companion --allow-treble --pin out/ikernel/guest
oneios-tool phone gsi service start
oneios-tool phone ikernel companion --allow-treble
```

Before writing, the tool validates the local guest kit and compares the executable,
Info.plist and both icons to the installed system app by SHA-256. It checks
`IconState.plist` and `DesiredIconState.plist` when present, retains existing Dock,
folder and page placements and appends a page only to layouts missing the icon.
The report covers `/Applications/OneiOS.app` and `OneiOS.app` under the guest's
`/private/var/containers/Bundle/Application/<UUID>/` with matching container metadata.
It cannot confirm LaunchServices registration or change an app into a user installation.

Keep the printed `backup=companion-home.XXXXXXXX` value. To undo the pin, stop iOS
and run `oneios-tool phone ikernel companion --allow-treble --restore companion-home.XXXXXXXX`
with that exact name. The backups remain private on the phone under
`/data/local/tmp/oneios/`. Restore refuses to overwrite a layout that has changed since
the pin. Start the GSI service again after checking the result. The host simulation used
the built guest kit and a synthetic Home Screen layout.

## Native display and service diagnostics

`oneios-tool phone ikernel status` distinguishes the standalone root from the takeover root,
checks the staged SAPD service, libraries and assets, and queries the loopback readiness
endpoint during native takeover. A ready signer alone does not verify App Store browsing.
The status command labels the last 64 KiB of SAPD events as live or saved, summarizes failures
by category, and shows address, gateway and DNS availability during takeover. Kernel USB error
counts cover the available ring buffer and can include earlier sessions. Raw service output,
network names and addresses stay on the phone.

Run `oneios-tool phone ikernel status` before and after a native session to compare the
Turnip (`data/.cache/mesa_shader_cache*`) and Reims (`data/.cache/reims-vgpu-rt`) disk
footprints in KiB. Reims also reports the count and total bytes of completed pipeline
blobs. Either cache may be absent before first use. Files surviving a session show
persistence but do not establish cache hits or faster launches.

For a cold compilation comparison with iOS stopped, run
`oneios-tool phone ikernel cold-gpu-cache` before switching. It parks the
default Mesa and Reims directories in `data/.cache/.oneios-warm` and refuses
a second park. After returning to Android, run
`oneios-tool phone ikernel cold-gpu-cache --restore` to recover the originals.
The new cache files remain in the printed trial directory. The command
does not clear guest wallpaper thumbnails or change custom cache locations.

To rebuild stale previews for saved iOS 27 Mercury wallpaper pairs, stop iOS and
run `oneios-tool phone ikernel cold-mercury-cache`. This moves only the generated
`versions/0/scratch/SnapshotCache.cachedb` directories from Mercury's saved
configurations in PosterBoard store 61 to `.oneios-mercury-previews` under the
phone's OneiOS stage. Open Settings > Wallpaper on the next boot. After returning
to One UI, `oneios-tool phone ikernel cold-mercury-cache --restore` puts the
original previews back and prints where any rebuilt caches were retained.
Use the same restore command after an interrupted move. The host tests cover
recovery, symlink rejection and preservation of configurations and descriptors.

During native takeover, `oneios-tool phone ikernel diag --stacks --save boot.log`
prints a one-second GPU worker CPU sample and saves the session log. Match the
thread IDs to the stack records. Multiple Reims worker names truncate identically.
The same diagnostic prints SDE frame retirement, measured controller FPS, Samsung VRR,
ALPM, all `vrr_lfd` client requests and the resulting limits where available. It also
prints the loaded `msm_drm` module's GNU build ID when its sysfs note is readable.
Compare the terminal output before lock, during AOD and after wake. Neither the
controller sample nor the panel policy measures internal OLED refresh.

On the native direct window with linear AB24 or XB24 buffers, the GPU dump also starts
a short RGB comparison. Read the asynchronous result with
`oneios-tool phone log --grep 'RGB changes:'`. It counts equal adjacent
frames and pairs with fewer than 1% of visible pixels changed. A zero pair
count is inconclusive. Sample before input, then repeat during a drag.
The comparison temporarily adds CPU and memory traffic, so use a separate
run for timing. No screenshots are saved.

For a sustained drag use `oneios-tool phone ikernel bench --seconds 30 --save drag.log`.
The command records the session log's inode and byte offset after any unlock swipe.
It saves the full log but summarizes only the new part. The FPS calculation excludes
the first and last GPU host reports, which can straddle touch boundaries, and ignores
overlapping windows and the receiver's ten-second flip counts. Fewer than three usable
reports leave no complete window. The mean divides total frames sent by total reported
seconds, which the GPU host rounds to hundredths per window. The lowest window's end
timestamp locates it in the log. Drops and release waits cover the same complete windows.

Use `oneios-tool phone ikernel bench --seconds 15 --hz 120 --step 18` and
repeat with `--step 36` (default) and `--step 54` to vary reversal cadence
at the same input rate. Each move advances 1–2900 raw horizontal touch
units. On Samsung's 0–4095 axes the drag clips at 600 and 3500. After the initial leg from 3400, the
three steps take 162, 81 and 54 moves per traversal respectively.

On a flashed GSI with a live iKernel session, use a named device and opt in
with `--allow-treble` or a model prefix such as `ONEIOS_IKERNEL_MODELS=Mi`.
For the Mi A3's 0–720 X axis, try
`oneios-tool phone -s SERIAL ikernel bench --allow-treble --seconds 15 --hz 120 --step 6 --save drag.log`.
The benchmark checks the session PID, reads the chosen touch device and both ranges
from the current runtime log and checks the device name against sysfs before opening it.
It scales the start, reversal points and optional `--unlock` swipe to those axes.
The requested input rate is independent of measured display FPS.

The host injector reports reversals, worst write lateness and full input
slots missed. Writes over half a period late reset the next deadline
to one period after the write, avoiding catch-up bursts. A delayed run
can take longer to send all moves. The rate excludes finger-up and ADB
shutdown. These are host timings. Phone-side delivery may differ.

With a matching GPU host, the KMS commits line uses the timestamps xnuhost
returns after successful display commits. It includes gaps across report
boundaries and counts intervals over 12.5 and 20 ms, the longest gap, and
frames returned without a commit. A 120 Hz period is about 8.33 ms.
These are software commit intervals, not optical measurements. Older
GPU hosts still produce the send-rate summary alone.
With matching iKernel, the guest SwapEnd line reports gaps over 12.5 ms and
the longest interval between guest frame submissions. Its reporting clock
is independent of KMS. Each excludes its own first and last reports, so the
two maxima need not refer to the same frame.
The swap worker line counts superseded frames in complete guest windows
and reports peak queue time for selected swaps and peak GPU host present
call duration. Coalescing happens before scanout. Neither time is a GPU
execution timer.

For short transitions, use the matching native GPU host and xnuhost on
the S24 Ultra. Start unlocked on Home with the intended icons visible.
The command injects real touch events. Confirm each icon center on the
current page before passing it. The example variables are raw X,Y pairs
on the 0..4095 touchscreen, not pixels. Folder and widget layouts can
change the coordinates. Use only apps that can be safely opened and
dismissed without handling a prompt.

```sh
oneios-tool phone ikernel transitions apps --icon "$CLOCK_XY" --icon "$SETTINGS_XY" --cycles 6 --save apps.log
oneios-tool phone ikernel transitions control-center --cycles 2 --period-ms 2000 --save settled.log
oneios-tool phone ikernel transitions control-center --cycles 6 --save control-center.log
oneios-tool phone pull-log --native out/session-logs/transition-guest
oneios-tool phone ikernel transition-evidence out/session-logs/transition-guest
```

An app cycle taps an icon and swipes up from the bottom to Home.
Repeating `--icon` cycles through the supplied positions. Apps may resume
from memory. The command does not force-quit them. A Control Center cycle
swipes down from the upper right and up from the bottom. Use `--unlock`
only when a preliminary swipe is needed. Each pair uses two 600 ms
measurement windows at an 850 ms start interval by default
(`--period-ms 650..3000`, `--cycles 1..30`). Check one pair before
increasing the count. Stop if the wrong view appears.
The injector waits for the phone to open the touch device before timing the first gesture.
The tool checks before each pair and stops at 42 °C case or 95 °C SoC.
Use `--period-ms 2000` separately to allow slow animations to settle.
Check `transition-evidence` for interrupted and completed Control Center animations.

Each line counts KMS commits in the half-open interval beginning with
the device's touch-down time. At 120 Hz, 72 commits fit in 600 ms.
The longest gap and counts over 12.5 and 20 ms include gaps clipped at
both window edges. A missing timestamp boundary invalidates the score.
Read the pre-run and subsequent thermal samples alongside each capture.
Five-second samples can miss short peaks. A steady display can repeat
the same content. Verify real transitions separately using the UTC
capture time and the guest's display-layout timeline. The offline
command counts complete cycles across the entire supplied log, including
earlier activity. Some logs omit layout changes after the first Home event.
The separate Control Center count requires SpringBoard's accessibility
overlay to appear, the opening and closing animations to complete in order,
then the same overlay to disappear. An interrupted animation cancels the
sequence. The counts can describe the same gestures, so never add them.
App round trips still require main-display layouts.

The separate count of distinct `still in flight after 50 ms` warnings covers the whole
gesture capture. These rate-limited warnings concern the present reply. Zero warnings
cannot rule out stalls. Scanout FPS measures submission throughput and cannot establish
per-frame timing, input latency or physical panel refresh. The injected touch rate is
reported separately.

Host replay of the S24 Ultra Boot 35 logs reproduced 2,861 frames in 27.20 s
(105.18 FPS) and 2,747 in 28.14 s (97.62 FPS). The six warnings in the subsequent
lock were outside both gestures. The updated CLI was host-tested on those saved logs.

For the experimental native USB transport, stage the matching runtime and both session scripts.
See [USB mux alongside adb](../usb.md) for the `usb-mux.on` marker, prerequisites, validation and rollback.

With matching host and Android tools, `oneios-tool phone ikernel rebuild-icons`
moves a stopped V54 [icon cache](../userland.md#persistent-icon-recovery) out of the
guest. Use `--restore` while stopped to roll back.

For repeated ClockPoster ambient descriptor crashes on V54, stop iOS and run
`oneios-tool phone ikernel repair-ambient-clock` before the next switch. Save the printed
backup path. See [ambient clock recovery](../userland.md#ambient-clock-recovery) for checks and rollback.

If first-boot migration replaced the setup seed, stop iOS and use
`oneios-tool phone -s SERIAL ikernel repair-setup-seed --allow-treble` on the flashed GSI.
The command checks the prepared root and accepts only a 90-byte binary
`com.apple.purplebuddy.plist` containing just `lastPrepareLaunchSentinel` with a date
and integer 1. It keeps that marker, reapplies the installer's setup keys and preserves
guest ownership and mode metadata. Other preferences, activation and lock settings
stay unchanged. Save the printed on-device backup path. The command checks the old
and replacement hashes and refuses to replace a changed or already repaired file.
