# Configure a session and test a change

[Build guide](../building.md)

For normal use, select a single operation from [the phone workflow](../../CLAUDE.md#existing-phone-installations). A full test cycle can stage files, switch and return.

- [Staging and session settings](#staging-and-session-settings)
- [Installing a signed IPA](#installing-a-signed-ipa)
- [OneInstaller and SSH on the running guest](#oneinstaller-and-ssh-on-the-running-guest)
- [System apps after an iOS upgrade](#system-apps-after-an-ios-upgrade)
- [Test cycle on the phone](#test-cycle-on-the-phone)
- [Apple ID sign-in: check the runtime, kernel, and boot add-on](#apple-id-sign-in-check-the-runtime-kernel-and-boot-add-on)
- [The FairPlay, Apple ID and SAPD pieces on the phone (the app's root verbs)](#the-fairplay-apple-id-and-sapd-pieces-on-the-phone-the-apps-root-verbs)

## Staging and session settings

**A release to a booted session, step by step:** [phone-staging-flow.md](../phone-staging-flow.md) has the commands
that ran end to end for v0.1.49 (download and check, `phone stage runtime`, the on-phone 24B156 prelink and `finish
kernel`, the `kernel.kc.hashes` manifest sync, the checks, the switch, the logs, the return and `restore kernel`).

**Switches.** Each change since v0.1.19 can be turned back by one key of `xnuhost.conf` (or a boot-arg through
`boot-args-add=`): [switches.md](../switches.md) has the table, the sample fragment and the `switches:` line xnuhost logs
at the start. Edit session settings on the phone in the separate mutable config `/data/local/tmp/oneios/config/xnuhost.conf`
with `oneios-tool phone conf set KEY=VALUE` / `phone conf push FILE` (outside `image/` and `manifest.json`: never needs
`phone manifest --stage` and never invalidates the image set). Legacy `image/overlay/userland/xnuhost.conf` is still read
as a lower-precedence fallback and ignored by manifest verification.

**Galaxy S25 Ultra AV1 playback.** The updated runtime uses the stream's own AV1 sequence header
when the container and the first frame both provide one ([#666](https://github.com/akshaynexus/OneiOS/issues/666)).
No image rebuild is needed. With the matching CLI, `oneios-tool phone status` shows the profile default
`decoder-av1-seq=1`. Check saved overrides with `oneios-tool phone conf show`.
With iOS stopped, use `oneios-tool phone conf set decoder-av1-seq=0` to pass both headers through,
or `oneios-tool phone conf unset decoder-av1-seq` to remove the override for the next session.
Host-tested only.

**iKernel takeover speaker volume.** The handoff is tried by default and keeps software volume
when the device's Android audio policy cannot safely hand over the built-in speaker.
To keep Android's speaker level for a direct switch, pass `ONEIOS_AUDIO_HOST_VOLUME=keep` to
`oneios_switch.sh`. For switches from OneOS, create the empty, root-owned
`/data/local/tmp/oneios/ikernel-speaker.keep` file from a root shell. Delete it to go back to the default.
The old `ikernel-speaker.ios` draft opt-in file has no effect. This is not an xnuhost.conf key.
See [speaker handoff](../hardware-audio-capture.md#ikernel-takeover-speaker-handoff) before testing full volume.

With One UI running, `oneios-tool phone pull-kernel NEW_DIR` saves the current `kernel.kc` and
`kernel.kc.hashes` before a test boot. It verifies the bytes against the phone's image manifest.
Use `oneios-tool phone manifest NEW_DIR --stage` to restore those verified files.

## Installing a signed IPA

Install [ideviceinstaller](https://github.com/libimobiledevice/ideviceinstaller) on the computer running
`oneios-tool`; use a version that supports its `install` subcommand and is available on `PATH`. With an
iOS target already visible to libimobiledevice over USB and paired with this computer, choose its UDID
with `idevice_id -l` and run:

```sh
oneios-tool phone install-ipa ./MyApp.ipa --ios-udid YOUR_IOS_UDID
```

The IPA must be signed and provisioned for that target; development-signed installs also need Developer
Mode. This uses the normal iOS installer. It does not create an iOS USB connection, pair the device,
change signing or install system apps. If only `adb devices` can see the phone, the iOS guest is not an
install target for this command yet. Verify the requested UDID: another paired device is a valid
destination if explicitly selected.

## OneInstaller and SSH on the running guest

With iOS running and its SSH service listening on guest port 2222, use the
Android ADB connection to reach it. App operations require OneInstaller and
its root helper at `/var/jb/bin/oneinstaller` on the guest.

```sh
oneios-tool phone oneinstaller install ./MyApp.ipa
oneios-tool phone oneinstaller install ./MyApp.ipa --force
oneios-tool phone oneinstaller uninstall com.example.app
oneios-tool phone shell
oneios-tool phone shell id
```

Install and uninstall use OneInstaller's default custom method. Pass
`--installd` to either operation to select its system method. The IPA is
streamed over SSH to a temporary guest directory, checked for its expected
size, and removed after the operation. Only OneInstaller-managed apps can be
uninstalled. The shell opens an interactive SSH terminal when stdin is a
terminal and also supports piped input or a command with arguments.
Interactive sessions request a PTY. The guest's patched Dropbear selects
the bootstrap zsh when its terminfo database is available and sets
`TERMINFO=/var/jb/usr/share/terminfo`. It substitutes `xterm-256color`
for an empty or dumb terminal type.

The tool asks ADB for a free ephemeral local port with `--no-rebind` and
removes the forward when the SSH session ends, including on Ctrl-C. It uses
OpenSSH's host-key verification. The shell automatically accepts a new key
on first use and rejects changed keys. App operations retain OpenSSH's
configured first-use behavior. The default host-key alias is stable
per ADB serial; set `ONEIOS_SSH_HOST_KEY_ALIAS` to reuse an already verified
alias in your SSH configuration. Verify the guest key on first connection.
Use `--serial` to select a phone when multiple ADB devices are attached.
`ADB` and `SSH` can name alternate executables.

## System apps after an iOS upgrade

With One UI running, stage the new image and a kernel built with hosted patch 0123. Before the first
switch into the new iOS version, run `oneios-tool phone system-apps prepare-upgrade`. The boot copies
the stock bundles from that image into the writable staging directory for Apple's System App Migrator.
For an already-upgraded phone that shows cloud icons for bundled apps, run
`oneios-tool phone system-apps restore` beside One UI and switch into iOS to rebuild the app registrations.
In OneiOS Studio these actions are under **Samsung → System apps**. Both use the installed image's stock
bundles. After checking the apps, return to One UI and run `oneios-tool phone system-apps clear`, or
select **Clear request** in the same panel.

On the upgrade boot, check for `oneios-apps: upgrade staging: stage 2` with files copied and zero failures,
then `Data migration complete` in the iOS log. On a recovery boot, check for
`oneios-apps: registration rebuild removed` and the count of caches removed. Confirm that Safari, Camera,
and App Store have regular icons and open. On the Galaxy S24 Ultra on 2026-12-04, the recovery
boot (kernel.kc `8d23621de81a`) removed both caches on the existing 24B156 Data store. LaunchServices
reported successful registration for App Store, Safari, and Camera. Launching the apps and testing
upgrade preparation with a pre-upgrade Data store are separate checks.

## Test cycle on the phone

Use `oneios-tool` for supported operations. If a check fails, diagnose the failure before continuing. See [native phone validation](diagnostics.md#native-phone-validation) for the commands
used on the S24 Ultra and [the staging flow](../phone-staging-flow.md) for hosted XNU.

The app's checkout is the submodule `app/` (section 7): clone with `git clone --recurse-submodules`, and
`git submodule update --remote app` brings it to the head of the fork's branch `oneios` before an `app` or `cycle`
build.

`phone status`, `phone switch`, `app version` and `cycle` prefer the full OneiOS manager
(`com.akshaynexus.oneios`). They fall back to `com.fahadali.oneos` on a legacy installation.
The switch uses the selected manager's versionCode unless you pass `--version-code N`.

```sh
T=tools/oneios-tool/target/release/oneios-tool        # cargo build --release --manifest-path tools/oneios-tool/Cargo.toml
$T phone status                    # root, the host phone (host: NAME ... defaults: ...), the installed app, Treble standalone mode/slot/live xnuhost pid, the session, the boot screen, and oneios_root.sh status (or Treble log summary when oneios_root.sh is not staged); a retained PID file alone is not live
$T phone stage runtime DIR         # an unpacked runtime package
$T phone stage image DIR           # kernel.kc, kernel.kc.hashes, manifest.json, overlay/... at their paths; a manifest-listed data.seed can be added to an incomplete staged set
$T phone sim status --detail       # One UI SIM state and hosted wifi=cell uplink verdict
$T phone sim esim                  # One UI inventory and separate guest transport / provisioning evidence
$T phone sim profiles --slot 1     # or --slot 2; supported S24/S25 Ultra already in exclusive Takeover
                                   # shared host eUICC counts only, no identifiers or writes; host-tested only
$T phone sums                      # the staged files' sha256
$T phone image-check               # verify the hosted manifest before a switch with an image (xnuhost.conf skipped)
$T phone refresh-addons --sapd-kit DIR  # refresh installed runtime plug-ins and SAPD from a matching unpacked public kit
$T phone prune                     # preview verified 24B156 duplicates and old kernel files with iOS stopped
$T phone prune --apply NAME...     # exact names from the preview only. Removing kernel.prev discards Restore kernel
$T phone manifest DIR --stage      # DIR's files (a new kernel.kc, kernel.kc.hashes) with the phone's manifest, their entries new
$T phone conf show                 # read STAGE/config/xnuhost.conf (separate from image/ and manifest.json)
$T phone conf set pen=auto encoder=auto   # edit STAGE/config/xnuhost.conf directly (no manifest update needed)
$T phone conf push my.conf         # validate and push a local xnuhost.conf to STAGE/config/xnuhost.conf (--force to skip errors)
$T phone conf unset pen            # remove a setting from STAGE/config/xnuhost.conf (`phone conf clear` removes the file)
$T phone identity show             # the device-identity profile (docs/userland.md 4c): identity-* keys, the ECID, the UDID, the phone's IMEI (masked)
$T phone identity generate         # a made-up serial and MLB, identity-udid-version=2, into STAGE/config/xnuhost.conf
$T phone identity imei --from-phone   # the S24 Ultra's own IMEI (root, Android's phone service; Luhn-checked) as identity-imei=
$T phone addon out/userland/camera/H9ISP.gpuaddon   # a rebuilt plug-in without a new seed (hosted 0090): the sidecar, its CDHashes in owner-trust.json
$T phone addon --backup NEW_DIR    # verified addon and owner trust, ready to restore with phone manifest NEW_DIR --stage
$T phone addon --remove            # the sidecar away again (the kernel's unions go back to the Data seed's folders)
$T phone switch                    # oneios_root.sh switch <the installed app's versionCode> 1
$T phone log --follow --markers    # kernel, launchd, backboardd, SpringBoard, the first frame, a panic, as they come
                                   #   (right after a switch it waits for this session's log: the switch replaces it ~40 s in)
$T phone log --gpu --tail 200      # named filters: --panic --markers --display --gpu --wifi --hid --mem --pen; --grep REGEX; --since SECONDS
$T phone log --follow --save-auto  # also into out/session-logs/DATE/live-HHMMSS.log; --analyze: timeline and stacks at the end
$T phone log --list                # the logs by name: xnuhost, ioslog (live iOS os_log stream), treble-init, switch, return, outcome, display, bootui, watchdog, usb, logs/xnuhost-<epoch>.log
$T phone ioslog --follow           # live iOS os_log stream (from guest oneios-oslog -> /dev/oneios-oslog -> session/ioslog.log) without returning to Android
$T phone pull-log out/private/account --native --apple-account --since 2026-12-30T01:00:00Z
                                   # Apple Account entries from this boot at or after UTC, plus text and JSON reports
$T phone log --file usb            # the session's USB watcher: the gadget and adbd, its repairs (oneos/interface.md 6a)
$T phone log --file bootui         # the OneOS boot-screen renderer (control/bootui/renderer.log)
$T phone log --grep 'xnuhost I usb: ' # xnuhost's own "usb: state ..., config ..., UDC ..." lines (docs/booter.md 2.9a)
$T phone status --watch            # the status again every 5 s
$T phone return                    # session/return.request, then waits for "One UI restored in place"
# only during a session (refused without one: these are One UI's then); xnuhost and iOS are not touched:
$T phone display-restart           # the display helper again: ends the one control/display.pid names (SIGTERM, then SIGKILL),
                                   #   starts it with the switch script's own command, waits for "first frame posted"
$T phone display-restart --lib out/display/bin/liboneios-display.so --dex out/display/lib/oneios-display.dex
                                   #   (built by oneios-tool build runtime display out/display; not stripped there)
                                   #   first a new library and/or dex into the staged runtime (sha256 printed for both sides,
                                   #   refused when the phone's copy differs; runtime.sha256 and runtime.ids follow)
$T phone touch status              # /sys/class/sec/tsp/enabled: 1 on, 0 off
$T phone touch wake                # 2,0 then 2,1 to it (the touch IC sleeps after iOS's brightness was 0), then reads it back
$T phone pen status                # /sys/class/sec/sec_epen/enabled (the S Pen's IC): 1 on, 0 off
$T phone pen wake                  # 2,0 then 2,1 to it (One UI's 1,0 leaves it in its screen-off mode), then reads it back
$T phone backlight status          # the panel's level, max_brightness, and One UI's own value (control/base/backlight)
$T phone backlight set 5350        # 1..12750; the return writes One UI's own value back
$T phone inject swipe 50 99.5 50 60   # only during a session: home (swipe up from the bottom edge), percent of the screen
$T phone inject swipe 75 50 10 50     # on the Cover Sheet: the camera page (a 200 ms flick; --ms 1500 is a drag the page takes back)
$T phone inject tap 50 50             # one tap
$T phone inject seq "drag 600 0 50,25"  # stationary press-and-hold (HOLD_MS 1..=60000; releases slot 0 on error or Ctrl-C)
$T phone inject power                 # one power key press during a live takeover
$T phone inject text --check          # check the awake native iOS or macOS iKernel panel without typing
$T phone inject text                  # hidden prompt; printable text only, no Return key
$T phone inject text --enter          # hidden prompt; send Return after the text
$T phone screenshot --out out/private/shot.png  # private PNG from an awake, upright SDR iKernel session
$T phone screenshot --photos --out out/private/shot.png  # guest gesture capture, original stays in iOS Photos
$T phone benchmark apple-account run out/private/account-check  # one test from the focused manual sign-in form on the S24 Ultra
$T phone benchmark apple-account collect out/private/account-check  # scoped logs after Settings responds
$T phone benchmark apple-music out/bench-radio --mode radio --tap-xy 18,19 --wait-secs 6  # fast Radio/stream check (cached uuidtext, direct GPU snapshot)
$T phone cpu                       # each CPU's core, domain, clocks and governor; the cpusets; xnuhost's and iOS's threads (read only)
$T phone cpu --trace 30 --out cpu.pftrace   # also a 30 s Perfetto trace (sched, freq, idle), copied here
$T phone hw --out logs/phone-hw   # read only, no session: the device tree, iomem, interrupts, CPUs, panel, partitions, kernel.config
                                   # services.txt lists Binder and HIDL interfaces, telephony-features.txt lists radio and GPS features
                                   # satellite-service.txt resolves Android satellite providers without starting them
$T phone wifi bonjour              # passive wlan0 multicast memberships and wildcard UDP 5353 sockets
$T phone wifi bonjour --browse --seconds 6 --receiver 'TV'  # exact receiver match via native iOS DNS-SD
$T phone wifi throughput --save before.json       # passive numeric baseline
$T phone wifi throughput --since before.json      # all wlan0 traffic during this interval
$T phone wifi lan --phone-listen                 # 64 MiB over a trusted local network, PC initiates
$T phone wifi p2p                  # the staged wifictl p2p as root (read only): every radio, Google's Wonder radio, the
                                   #   AirDrop verdicts, Wonder's files; then a summary of those lines (--save FILE keeps the report)
$T phone wifi wonder --seconds 30 --freq 5745   # wifictl wonder: a monitor interface on Wonder's radio beside wlan0,
                                   #   AWDL's frames counted, everything closed after, wlan0's link checked (docs/hardware.md 4a)
$T phone qrtr                      # read only: whether a root process reaches the sensor hub (SSC) over QRTR (the staged
                                   #   sensorctl qrtr: QRTR's nodes and services, service 400 and one lookup); --sensors: each
                                   #   SUID with its attributes; --binary STAGE/bin/sensorctl before the runtime is staged (pushed,
                                   #   run, removed); --save FILE. Decides sensors=auto (runtime/bridges/sensors/README.md)
$T phone procs                     # every process with its CPU share and RAM (read only, with or without a session):
                                   #   what of One UI still runs beside iOS and what it costs (docs/plan-ios-first-session.md)
$T phone procs --seconds 30 --raw > procs.raw; $T phone procs --from procs.raw --sort mem   # keep a capture; its report by RAM
$T phone procs --threads PID --seconds 2 --top 10   # host Linux PID, interval thread CPU
$T phone procs --threads PID --sample --seconds 2   # native iKernel guest, private simpleperf report
$T phone pull-log DIR --native [--dyld-cache MAIN] [--keep]   # live iKernel takeover, host decode
$T phone pull-log DIR               # hosted XNU, beside an open session: the runtime's oneios-tool
                                   #   reads the staged store on the phone (ioslog show), only the gzipped text crosses
                                   #   adb (11 MB for 615713 entries, 9.4 s on 2026-11-22), then DIR/ioslog.txt,
                                   #   ioslog-health.txt, ioslog-keyboard.txt and ioslog-haptics.txt here. Use it, not pull-data, for logs.
                                   #   Pass `--live` to pull the live `session/ioslog.log` stream directly (also used automatically
                                   #   as fallback when an open session's APFS checkpoint has no entries for the current boot yet).
$T phone pull-data OUT --ioslog    # the Data store's copy (no session open), then ioslog boots, checks and health
                                   #   (the health report: ioslog-health.txt beside OUT, its lines printed). In chunks
                                   #   (--chunk 256 MiB), each checked against the phone's sha256 and tried again when its
                                   #   stream breaks (--retries 5); after a stop, the same command again goes on (OUT.part,
                                   #   OUT.part.progress; --restart begins again; --verify end: the sums after the last chunk)
#   one stream by hand (no resume, no sums): adb exec-out "su -c '/data/adb/ksu/bin/busybox gzip -1 -c /data/local/tmp/oneios/data/data.img'" | $T phone sparse-write OUT --gunzip
```

One command for the whole cycle (each step can be left out with `--only` or `--skip`; `--dry-run` says what each
would do and touches nothing):

```sh
$T cycle --kernel-out NAME --runtime-version 0.1.8-dev --tests --hold 120 --name gpu1
$T cycle --skip build,tests --image DIR --runtime DIR      # stage what is built already, switch, watch, hold until Ctrl-C, return, collect
$T cycle --only return,collect --name NAME                 # end a session that was left open (--stay) and take its logs
```

| Step | What it does |
|---|---|
| `build` | Only what changed. With `--kernel-out NAME`, compile the hosted kernel using `oneios-tool build kernel --profile 24B156 --out NAME --reference --no-prelink` if its `xnu.macho` is missing or older than the newest hosted patch. Prelink that Mach-O using `build kernel --kernel XNU.MACHO --reference` with the same profile and output name if the collection at `out/kernel/24B156-NAME/kernel.kc` is missing or older than the Mach-O; **the cycle stops unless the build ends with status 0 (the audit: 0 failures) and `oneios-tool prelink stubs-check` says `0 bad`**. The runtime (`oneios-tool build package V`, unpacked into `out/cycle/runtime-V`) with `--runtime-version V`; `--runtime DIR` takes one that is built. The image parts (`kernel.kc`, `kernel.kc.hashes`; not `manifest.json` or `xnuhost.conf`: `out/image/24A446` is the Mac's own set, not the phone's) are gathered in `out/cycle/image`; `--image DIR` takes a folder instead, which is also where iOS plug-ins built elsewhere go. The iOS plug-ins build on macOS only (`--force plugins`). The app: its source's version and its checkout are said (the checkout `oneios-tool app` finds: section 7; `app/` of this checkout unless one is named with `--oneos DIR` or `ONEOS_DIR`); `--force app` runs `app build` and `app install` on it, and ends the cycle when there is no checkout (an empty `app/`: `git submodule update --init --remote app`). `--force kernel,prelink,...` builds a part whatever its state. Long builds run in tmux and the cycle waits for their exit code |
| `tests` | `--tests`: `runtime/host-tests.sh`; a failure stops the cycle before the phone is touched |
| `stage` | `phone sums`, then `stage image` with only the files whose SHA-256 differs from the phone's and `stage runtime` when a file of it differs, then `phone sums` again, which must equal the local hashes (`sums.txt`). Files staged with no `manifest.json` of their own get one made from the phone's (`phone manifest`); then `phone image-check`. `data.seed` is never staged |
| `switch` | First the way back: root, no session, `oneios_return.sh`, `oneios_switch.sh` and `bin/oneios_root.sh` staged, no import in progress (`runtime.new`, `image.new`), and the root script's preflight says `ready 1`. Then `phone switch` |
| `watch` | Reads `session/xnuhost.log`'s new lines every 2 s, and after a switch only once the file changed at or after the phone's second of the switch (until the switch replaces it, about 40 s in, it is the last session's: its first-frame line made the watch say "ready after 0 s", 2026-11-12) and prints each marker once with its time: xnuhost, kernel, darwin, bsd-root, init, launchd, backboardd, SpringBoard, ready (the first frame), PANIC, end. On a panic, when the session ends by itself, or after `--ready-timeout` (300 s) without the first frame: straight to the return, and the cycle's status is 1 |
| `hold` | `--hold S` seconds, else until Ctrl-C. Ctrl-C returns, unless `--stay`, which leaves the session open (end it with `phone return` or `cycle --only return,collect`). A panic or the session's own end during the hold returns |
| `return` | `session/return.request`, then waits (180 s) for `One UI restored` in what `return.log` gained |
| `collect` | `out/session-logs/DATE/NAME/`: `xnuhost.log`, the last 2000 lines of `switch.log` and `return.log`, `return.outcome`, `sums.txt`, and `summary.md` (versions, hashes, each step's time and result, the markers with their times, the panics, the way back). `--pull-data` adds the Data store's copy and `ioslog` (boots, checks, health). **`ioslog-health.txt`** (iOS's own counts of the last boot: hangs, watchdog kills, XPC timeouts, jetsam kills, crashes, stuck idle demotions, encode failures, VirtualAudio's start, whether CoreMotion and CoreBrightness use the sensors; `oneios-tool ioslog health`, section 10) is written from the folder's `data.img` (this run's `--pull-data`, or an earlier run's of the same `--name`), else from an `ioslog.txt` in the folder (iOS's log as text, `ioslog show ... -o`); its head and one line per kind are printed and go into `summary.md`; a folder with neither gets a line that says so. The summary's result line names every step its Steps table has as failed (`every step that ran ended well` only when none did), and a failed `collect` ends the cycle with status 1. A run that did not watch (`--only return,collect` after `--only stage,switch,watch` with the same `--name`) reads the markers from the saved `xnuhost.log` (this folder's copy, else the phone's `session/xnuhost.log`) and says so |

A cycle takes one phone lock (`out/phone.lock` of the main checkout, also from a worktree) and refuses when
another cycle holds it. That lock is this tool's own: **the coordinator's `phone-lock.sh` is still the lock between
agents** until the two are one.

## Apple ID sign-in: check the runtime, kernel, and boot add-on

A normal local runtime build packages the Apple ID compatibility shim in the boot add-on. The shim
is enabled by default **when the add-on is loaded, the selected guest kernel includes hosted patch 0124,
and the shim is present**. This is not proof that an Apple account can sign in. The standard runtime
does not include standalone `sapd-ios`, the separate FairPlay userspace bridge, or Apple's assets.
[Guest build and troubleshooting details](../sapd.md).

1. **Check the artifact, not just the build output.** In the runtime archive's boot add-on CDHash list,
   look for `addons/liboneios-appleid.dylib`. For the 24B156-default release layout, use `kernel/gpuaddon.cdhashes` for 24B156 or
   `kernel/24A446/gpuaddon.cdhashes` for 24A446; older releases used the reverse layout. Read `runtime.json`
   to identify the default kernel profile. A prebuilt Metal directory may not contain the same shims.
2. **Check what the phone actually booted.** Install the intended OneiOS runtime and use **Update the kernel**
   for that image's exact iOS build, then start a fresh guest session. `oneios-tool phone status` and
   `oneios-tool phone image-check` can check the staged versions and files. For hosted XNU, an image-specific
   `kernel.kc.gpuaddon` takes precedence over the runtime fallback; if present, verify that it came from
   the intended build before changing it. For [native iKernel](../sapd.md#native-ikernel), the matching
   runtime can refresh the Apple ID library in session scratch even with a complete image sidecar.
   Do not replace the Data seed to troubleshoot sign-in.
3. **Check the switches.** In OneOS Switches or `oneios-tool phone conf show`, check for saved overrides
   `oneios-appleid-compat=0` or `sheng-gpu-addon=0`. If you intended to test the release defaults, remove
   just those overrides and restart the guest. Do not change the device identity or disable security checks.
4. **Separate loading from sign-in.** In the fresh session log, check the guest build and the boot add-on
   load result first. Then test ordinary sign-in with your own account and its normal Apple verification.
   If Apple's web sign-in fails too, address the account or network problem there first. If only OneiOS
   fails, record the exact error, app/runtime/kernel and guest build versions, and the relevant log lines.
   Redact credentials, verification codes, account identifiers, device identifiers, and tokens before sharing.

## The FairPlay, Apple ID and SAPD pieces on the phone (the app's root verbs)

Four commands of the staged runtime's `bin/oneios-tool` run as root on the phone, without a PC: the status report
the app shows, the two placings that write an image set's boot add-on, and the kit fetch between them
([tools/oneios-tool/README.md](../../tools/oneios-tool/README.md), "ios" and "sapd kit-fetch";
[releases.md](../releases.md), "The SAPD kit"; [sapd.md](../sapd.md)).

```sh
S=/data/local/tmp/oneios
$S/runtime/bin/oneios-tool image patches [--stage DIR]                        # read only: nothing is written, no network
$S/runtime/bin/oneios-tool image addon-merge --stage $S --out DIR              # DIR absent or empty
$S/runtime/bin/oneios-tool sapd kit-fetch --out DIR [--release TAG]            # DIR absent or empty
$S/runtime/bin/oneios-tool image sapd-place --stage $S --out DIR --kit KITDIR  # DIR absent or empty; KITDIR from kit-fetch
```

- **`image patches`** (default stage `/data/local/tmp/oneios`): whether the FairPlay / Apple ID / SAPD pieces are
  applied to the staged set. It scans the staged kernel collection in 1 MiB chunks, unpacks the add-on in play, and
  reads the set's manifest and owner trust, the three config files xnuhost reads (`image/xnuhost.conf`,
  `image/overlay/userland/xnuhost.conf`, `config/xnuhost.conf`, in that order, lowest first) and the newest session
  log; it starts nothing and writes nothing anywhere. It prints one `@@PATCH <id> <applied|missing|unknown> <detail>`
  line per item (`kernel`,
  `kernel-fairplay`, `kernel-service-addon`, `kernel-sapd-inject`, `kernel-appleid-compat`, `addon`,
  `shim-appleid`, `shim-activation`, `shim-location`, `shim-fairplay`, `sapd-service`, `sapd-mescal`, `sapd-assets`,
  `corefp-kit`, `conf`, `boot`) and then `@@PATCHES done: N items, A applied, M missing, U unknown`, which is what
  proves it ran; `@@PATCHES error: WHY` (exit 1) for an unreadable stage, exit 3 for a wrong command line. The `conf`
  item names the file each kill-switch came from, with xnuhost's precedence (the last file's line wins, `boot-args`
  beats `boot-args-add`). A disabled SAPD sidecar or overlay also marks `conf` missing.
- **`image addon-merge --stage STAGE --out DIR [--replace]`**: the staged runtime's boot add-on (`runtime/kernel/<build>/gpuaddon`,
  else `runtime/kernel/gpuaddon`) reaches an image set that already has its own `kernel.kc.gpuaddon`. A member the
  sidecar lacks is added, the sidecar's own members are kept in their order, and a member both hold differently is
  refused by name -- unless `--replace`, which takes the runtime's members over the sidecar's stale ones (a runtime
  update's newer plug-ins win; the sidecar's own members otherwise stay, and a set without owner-trust.json or its
  manifest entry gets both created). It writes nothing outside `DIR`: `DIR/kernel.kc.gpuaddon`, `DIR/owner-trust.json` (the set's, with
  the merged add-on's CDHashes) and `DIR/manifest.json` (the set's, with that file's entry updated). The last line is
  `@@ADDON placed: kernel.kc.gpuaddon SHA BYTES; owner-trust.json SHA; manifest.json SHA`, which is what proves it
  worked; `@@ADDON none: WHY` (exit 0, `DIR` left empty); `@@ADDON error: WHY` (exit 1); exit 3 for a wrong command
  line. The app's root script moves the three files into `image/`, as it does for `a56_gpu_place`.
- **`sapd kit-fetch --out DIR [--release TAG]`**: the SAPD kit without a PC. It downloads
  `sapd-kit-<VERSION>.tar.zst` and its `.sha256` from the release `sapd-kit-<VERSION>` of `akshaynexus/OneiOS` (the
  newest `sapd-kit-*` release without `--release`), checks the digest before it unpacks anything, unpacks only the
  kit's own files (`sapd-ios`, `lib/*.dylib`, `oneios-init`, `oneios-oslog`, `NOTICE`; the zstd stream is read with
  `ruzstd`, so the phone needs no `zstd` program), then fetches Apple's four pinned SAP files from Apple's OS X 10.9
  update package into `DIR/sapd-home/Library/Caches/ipatool/sap/apple-assets-v2/` and checks each one's size and
  SHA-256. `DIR` must be absent or empty, nothing outside it is written, and a failure leaves nothing in it. It
  prints one `@@KIT file: PATH SHA256 BYTES` line per file written and then `@@KIT placed: N files`, which is what
  proves it worked; `@@KIT none: WHY` (exit 0, nothing written) when no kit release is published; `@@KIT error: WHY`
  (exit 1); exit 3 for a wrong command line. The result is the `--kit KITDIR` of `image sapd-place`.
- **`image sapd-place --stage STAGE --out DIR --kit KITDIR`**: the SAPD service add-on assembled on the phone from
  an `out/sapd`-shaped kit folder (`sapd-ios`, the four Apple asset files, the six dylibs, the signed arm64e
  `oneios-init`), verified by `oneios_sapd`'s own `verify_materials` and built by its add-on builder, with
  `addons/libhakios-store.dylib` added beside the other `addons/` dylibs; Apple's four asset files stay in the
  service tree and are never copied under `addons/`. A set that has no `kernel.kc.gpuaddon` of its own starts from
  the staged runtime's add-on (`runtime/kernel/<build>/gpuaddon`, else `runtime/kernel/gpuaddon`, with xnuhost's
  `oneios-target` rule), so the runtime's Metal plug-in, capture plug-in and compatibility dylibs keep reaching the
  guest once the placed sidecar wins at boot; a set with its own sidecar keeps it as the base and takes only SAPD's
  files. It writes nothing outside `DIR`: `DIR/kernel.kc.gpuaddon`,
  `DIR/owner-trust.json` and `DIR/manifest.json`. The last line is
  `@@SAPD placed: kernel.kc.gpuaddon SHA BYTES; owner-trust.json SHA; manifest.json SHA`, which is what proves it
  worked; `@@SAPD none: WHY` (exit 0, `DIR` left empty); `@@SAPD error: WHY` (exit 1, for a kit file that is missing,
  unsigned or not an iOS Mach-O, a set without `manifest.json`, a staged
  runtime add-on that cannot be read, or an add-on
  over xnuhost's 64 MiB limit); exit 3 for a wrong command line. A set without `overlay/userland/owner-trust.json`
  or without its manifest entry gets both created, as `addon-merge` does. The app's root script moves the three files into
  `image/`.
