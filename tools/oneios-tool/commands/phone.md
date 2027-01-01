# Phone command reference

[CLI reference](../README.md)

These commands are alternatives. Start with `oneios-tool phone status`. Confirm the target and scope before any writes. For native updates see [rollback files](native.md#native-v54-update-and-rollback-files).

## Phone command reference

Use the running guest's SSH service through a temporary, automatically
allocated ADB forward. App operations require `/var/jb/bin/oneinstaller` on
the guest and default to its custom method. The shell also supports piped
input and commands. See [the SSH and OneInstaller guide](../../../docs/building.md#oneinstaller-and-ssh-on-the-running-guest)
for host-key verification and options.

```sh
oneios-tool phone oneinstaller install ./MyApp.ipa
oneios-tool phone oneinstaller uninstall com.example.app
oneios-tool phone shell
oneios-tool phone shell id
```

`oneios-tool phone [--serial S] CMD`: the phone on adb. Written against a stand-in (`tests/phone/fake-adb.sh`);
**run on the real phone on 2026-11-12** (the Mac, SM-S928B): `status`, `stage runtime` (runtime 0.1.7 from the
release's asset), `stage image`, `sums`, `image-check`, `switch`, `log --follow --markers`, `log --list`, `log --file`.
The initial `pull-data` ran there on 2026-11-13 over wireless adb as a single gzip stream and broke twice.
The current command transfers verified chunks (below, "The copy that goes on").

```sh
oneios-tool phone install-ipa FILE.ipa --ios-udid UDID  # host ideviceinstaller from PATH; installs a signed, provisioned app on an already paired USB iOS device, not via ADB (docs/building.md)
oneios-tool phone status                      # root, the host phone, the installed app, Treble standalone mode/slot/live xnuhost pid, the session, the boot screen's step, `oneios_root.sh status` (when staged; Treble log summary otherwise); a retained PID file alone is not live (read only)
oneios-tool phone stage runtime DIR           # an unpacked runtime package, through oneios_root.sh begin/receive/finish
                                              #   (finish's ten fields: runtime.json's kernel build_id, sha256, xnu last,
                                              #   or `none` each; the fork's script since 53abb04, fixed here 2026-11-21)
oneios-tool phone ikernel backup --out NEW_DIR # verified subset of installed runtime and V54 files
oneios-tool phone ikernel firmware-backup --out NEW.tar.zst # system frameworks and OS cryptex only
oneios-tool phone ikernel firmware-offload --check --archive FILE.tar.zst # read-only comparison
oneios-tool phone ikernel firmware-offload --archive FILE.tar.zst # removes verified system trees, old guest cannot boot
oneios-tool phone ikernel firmware-offload --archive FILE.tar.zst --restore # restore those trees to their original slot
oneios-tool phone ikernel update-v54 --local /data/local/tmp/oneios --check # on device, identify the native build offline
oneios-tool phone ikernel update-v54 --local /data/local/tmp/oneios # on device, fetch verified 24C69, migrate stopped 24B156 and select without booting
                                              # the original iKernel root and disks must be on the stage filesystem
oneios-tool phone ikernel old-v54 --local /data/local/tmp/oneios [--remove] # on device, report or delete the 24B156 installation 24C69 replaced
oneios-tool phone ikernel upgrade-v54 --firmware inputs/24C69 # stage an independent guest and disk
oneios-tool phone ikernel clean-v54 --firmware inputs/24C69 --check # verify leftover SystemOS transfer against the host copy
oneios-tool phone ikernel clean-v54 --firmware inputs/24C69 # reclaim that duplicate only, safe during a live session
oneios-tool phone ikernel select-v54 24C69 # select a verified slot by its actual SystemVersion build
oneios-tool phone ikernel update [FILE OPTIONS] # update runtime or guest-root files while iOS is stopped
oneios-tool phone ikernel prepare-v54 [--check|--repair]   # install, check or repair the takeover root
oneios-tool phone ikernel storage [--json]                 # measure while stopped, estimate while running
oneios-tool phone ikernel storage --gib 32                 # total including iOS, change while stopped
oneios-tool phone ikernel storage --auto                   # use shared space above the 2 GiB reserve
oneios-tool phone ikernel sync-v54 [FILE OPTIONS] # refresh policy and optionally install guest components
oneios-tool phone ikernel netbench [--from DIR] # Android and guest loopback with iOS stopped
oneios-tool phone ikernel aiocheck [--from DIR] # asynchronous file I/O with iOS stopped
oneios-tool phone ikernel ipccheck [--from DIR] # semaphore permits and Mach rights with iOS stopped
oneios-tool phone ikernel backportcheck [--from DIR] # signed native regression suite with iOS stopped
oneios-tool phone media-waits                  # one live native media process snapshot
oneios-tool phone media-waits --client YouTube # also check the player's own network queues
oneios-tool phone media-waits --stacks         # also request mediaplaybackd stacks in xnuhost.log
oneios-tool phone media-waits --clock-stacks   # request clocksyncd stacks instead
oneios-tool phone media-sample                 # local direct URL playback fixture
oneios-tool phone stage runtime-asis DIR      # the same with each file's own size and SHA-256
oneios-tool phone stage image DIR             # files of an image set at their paths; image.sha256 and image.ids follow.
                                              #   With no image staged (no image/, image.conf) and a whole set in DIR
                                              #   (its manifest.json): the first import, oneios_root.sh begin, receive
                                              #   each file (manifest.json's size and SHA-256), finish image; each pushed
                                              #   copy removed once received (from YumikoHayamato/OneiOS 1fadd759)
oneios-tool phone status --watch [SECONDS]    # the same again every 5 s until Ctrl-C
oneios-tool phone log --file cpu-cap           # takeover thermal limits and changes to CPU frequency ceilings
oneios-tool phone log [--file NAME] [--tail N] [--follow] [--save PATH | --save-auto] [filters] [--since S] [--analyze]
                                              #   resolves both OneOS (`session/xnuhost.log`, `session/ioslog.log`, `control/display.log`) and Treble (`logs/xnuhost.log`, `logs/ioslog.log`, `logs/treble-init.log`, `logs/display.log`)
oneios-tool phone ioslog [--tail N] [--follow] [--grep REGEX] [--save PATH | --save-auto] [--since S]
                                              #   shorthand for `phone log --file ioslog`: streams live iOS os_log from `oneios-oslog` over `/dev/oneios-oslog` (OB_CH_OSLOG) without returning to Android
oneios-tool phone log --list                  # the logs by name (including `ioslog` and Treble `logs/`), with sizes
oneios-tool phone sums                        # sha256 of the staged kernel.kc, its hash list, manifest.json, data.seed's line, xnuhost.conf, the runtime
oneios-tool phone image-check                 # the staged manifest.json against the staged files (image.sha256), xnuhost.conf skipped (read only)
oneios-tool phone refresh-addons --sapd-kit DIR  # from One UI after staging the matching runtime, with SAPD already installed
                                              #   DIR is a trusted unpacked public kit (release-local/VERSION/kit/stage).
                                              #   Verify the transfer, run OneOS addon-merge replace then sapd-place, check the image.
                                              #   Only public kit files are replaced. The phone's sapd-home stays in place.
                                              #   Each placement commits separately. Rerun after a partial failure.
oneios-tool phone prune [NAME ...]            # preview the selected obsolete OneOS files, or all candidates
oneios-tool phone prune --apply NAME ...      # remove exactly these stage-relative names after repeating the checks
                                              #   24B156 V54 only, from One UI with a ready guest and no active mounts or imports
                                              #   make/inputs/*.dmg must match the corresponding live image byte for byte.
                                              #   Only inactive kernel-build records and an empty tmp-bundle are eligible.
                                              #   Selecting kernel.prev also discards the app's Restore kernel fallback.
                                              #   Staged image, guest, data, settings, DeviceTree and One UI recovery files stay in place.
oneios-tool phone manifest DIR [--out FILE] [--stage]   # the phone's manifest.json with DIR's files' entries set to theirs; when DIR's own manifest.json records DIR's OS images as they are on disk, each staged file takes that manifest's whole entry (an image's APFS volumes with it) and the manifest's os, version, build and device too (files are hashed in blocks: the OS images are 10 GiB and more)
oneios-tool phone conf show                   # read STAGE/config/xnuhost.conf (outside image/ and manifest.json; read only)
oneios-tool phone conf push FILE [--force]    # validate and stage FILE as STAGE/config/xnuhost.conf (no manifest update)
oneios-tool phone conf set NAME=VALUE...      # edit STAGE/config/xnuhost.conf in place (no manifest update)
oneios-tool phone conf unset NAME...          # remove settings from STAGE/config/xnuhost.conf
oneios-tool phone conf clear                  # remove STAGE/config/xnuhost.conf (fall back to image/host defaults)
oneios-tool phone identity show [--reveal]    # the device-identity profile (identity-* keys of STAGE/config/xnuhost.conf), the Data store's ECID and the UDID it gives, the phone's own IMEI (masked to the last four characters unless --reveal; read only)
oneios-tool phone identity generate [--force] [--no-udid]   # a made-up serial (10), MLB (17) and model number (MXXXXrr/A) from /dev/urandom here, and identity-udid-version=2, into the session config (--force replaces existing ones)
oneios-tool phone identity imei --from-phone  # the phone's own IMEI (root: service call iphonesubinfo 1, getDeviceId; Luhn-checked; no SIM needed) as identity-imei=; or `phone identity imei VALUE`
oneios-tool phone identity clear              # every identity-* key out of the session config (the device tree as before)
oneios-tool phone system-apps prepare-upgrade # before switching into an updated image: stage stock apps for migration
oneios-tool phone system-apps restore         # rebuild stock-app registrations from the current image on the next boot
oneios-tool phone system-apps clear           # after returning to One UI: clear the app request from session config
oneios-tool phone addon FILE [--cdhashes LIST]   # a boot addon (ios addon) as image/kernel.kc.gpuaddon, owner-trust.json plus its CDHashes, a manifest
oneios-tool phone addon --backup NEW_DIR        # save the verified addon and owner trust in One UI, then restore with phone manifest NEW_DIR --stage
oneios-tool phone addon --remove              # no boot addon at the next boot (owner-trust.json is left as it is)
oneios-tool phone switch [--version-code N]   # busybox setsid sh oneios_root.sh switch <the installed app's versionCode> 1
oneios-tool phone return [--timeout 180] [--note TEXT]   # session/return.request, then waits for "One UI restored"
# only during a session (refused without one; "The session's own commands" below):
oneios-tool phone display-restart [--lib PATH] [--dex PATH] [--timeout 30] [--kill-after 3]
                                              # end the display helper (control/display.pid) and start it as the switch does;
                                              #   waits for `first frame posted` in control/display.log
oneios-tool phone touch status                # /sys/class/sec/tsp/enabled: 1 on, 0 off (read only)
oneios-tool phone touch wake                  # 2,0 then 2,1 to that node, then reads it back
oneios-tool phone pen status                  # /sys/class/sec/sec_epen/enabled (the S Pen's IC): 1 on, 0 off (read only)
oneios-tool phone pen wake                    # 2,0 then 2,1 to that node, then reads it back
oneios-tool phone backlight status            # the panel's level, max_brightness, One UI's own value (read only)
oneios-tool phone inject power                # live takeover only, checks the native session banner against xnuhost.pid
oneios-tool phone inject text --check         # verify the live iOS or macOS keyboard link without typing
oneios-tool phone inject text                 # hidden terminal prompt, no text argument; no Return
oneios-tool phone inject text --enter         # send Return after the hidden text prompt
oneios-tool phone inject tap X Y              # a finger tap written into the touch screen's evdev node (percent; x across, y down)
oneios-tool phone inject swipe X1 Y1 X2 Y2 [--steps 12] [--ms 200]   # a swipe of STEPS moves over MS ms (a page flick by default)
oneios-tool phone inject seq [--file PATH] [STEP...]                 # scripted touch/wait benchmark sequence (e.g. bench/*.seq)
oneios-tool phone screenshot --out NEW.png    # fast private PNG from the awake iKernel SDR compositor
oneios-tool phone screenshot --photos --out NEW.png  # guest gesture screenshot, retained in Photos
oneios-tool phone pull-log DIR --native --apple-account [--since UTC]  # export only Apple Account logs and reports
oneios-tool phone benchmark apple-account run NEW_DIR  # one incorrect-password test on the S24 Ultra
oneios-tool phone benchmark apple-account collect DIR  # logs from the test's UTC start time
oneios-tool phone benchmark apple-music OUT_DIR [--mode radio|stream|observe] [--tap-xy X,Y] [--dismiss-alert] [--wait-secs 4] [--dyld-cache MAIN] [--no-screenshots] [--json]
                                              # fast Apple Music Radio/stream check: batched preflight, direct GPU snapshot, cached uuidtext Persist+Special trace pull, PASS/FAIL verdict
oneios-tool phone benchmark apple-music --analyze DIR [--mode radio|stream|observe] [--json]
                                              # offline Apple Music classifier on a saved capture directory
oneios-tool phone benchmark voice-memos OUT_DIR [--record-secs 4] [--open-via spotlight|coords] [--app-xy X,Y] [--record-xy X,Y] [--stop-xy X,Y] [--no-screenshots] [--json]
                                              # live Voice Memos mic capture test: opens app, records, captures screenshots + logs, classifies PASS/FAIL
oneios-tool phone benchmark voice-memos --analyze DIR [--json]       # offline Voice Memos PASS/FAIL check on saved DIR (xnuhost.log + ioslog.txt)
oneios-tool phone benchmark siri OUT_DIR [--listen-secs 4] [--trigger spotlight|side-button|coords] [--siri-xy X,Y] [--no-screenshots] [--json]
                                              # live Siri mic test: triggers Siri, listens, captures screenshots + logs, classifies PASS/FAIL
oneios-tool phone benchmark siri --analyze DIR [--json]              # offline Siri PASS/FAIL check on saved DIR (xnuhost.log + ioslog.txt)
oneios-tool phone benchmark mic-suite OUT_DIR [--no-screenshots] [--json]   # run both voice-memos and siri (or `--analyze DIR` offline)
oneios-tool phone backlight set N             # 1..max_brightness (12750); the return writes One UI's own value back
oneios-tool phone cpu [--trace S] [--out F]   # cores, domains, top and capped clocks, cpusets, xnuhost's threads and uclamps (read only)
oneios-tool phone hw [--out DIR]              # the hardware map of a new port: fdt.dtb, iomem, interrupts, partitions, treble.txt, kernel.config (read only)
oneios-tool phone wifi throughput [--since FILE] [--save FILE] # numeric counters and optional interval
oneios-tool phone wifi lan [--phone-listen] # trusted LAN only, 64 MiB from PC to wlan0
oneios-tool phone wifi bonjour               # read passive Wi-Fi mDNS group and UDP socket counts
oneios-tool phone wifi bonjour --browse --seconds 6 [--receiver NAME]  # guest en0, repeat --receiver for local matches
oneios-tool phone wifi p2p [--station IFACE] [--save FILE]   # the staged wifictl p2p as root (read only): every radio, Wonder,
                                              #   the AirDrop verdicts, Wonder's files; then a summary of those lines
oneios-tool phone wifi wonder [--seconds 30] [--freq 2437|5220|5745] [--country CC] [--save FILE]
                                              # wifictl wonder (docs/hardware.md 4a), its lines as they come (adb exec-out)
oneios-tool phone wifi speed OUT [--seconds 45] [--safari X Y] [--no-open] [--no-screenshot]
                                              # fast.com in iOS's Safari by taps; wlan0's rx/tx each second: OUT/speed.tsv, summary.txt,
                                              #   wifi.log (xnuhost's wifi: lines of the run), fast.png (key map not calibrated yet)
oneios-tool phone sim [status [--detail] [--save FILE] | esim | probe [--slot 1|2] [--binary FILE] [--live] [--timeout-ms N] [--save FILE]]
                                              # read only (docs/cellular.md): SIM1/SIM2 state, One UI eSIM counts,
                                              #   default IPv4 uplink, hosted `wifi=cell` verdict, and AIDL IRadio* v2 HAL probe
                                              #   esim reports unknown counts when One UI subscription lists are unavailable.
                                              #   Native iOS has no isolated eUICC. Host profiles cannot prove guest service.
                                              #   (never prints ICCID, IMSI, EID, phone numbers, or cell identities; skips
                                              #   dumpsys gracefully during an open iOS session; `probe --live` queries live
                                              #   rild callbacks via cellctl inside a session)
oneios-tool phone sim profiles --slot 1        # or --slot 2; a supported S24/S25 Ultra must already be in exclusive Takeover
                                              # shared host eUICC enabled/disabled/unknown counts, never identifiers or profile changes
                                              # host-tested only; not validated on Samsung firmware
oneios-tool phone qrtr [--sensors] [--binary FILE] [--save FILE]
                                              # read only: can a root process beside One UI reach the sensor hub (SSC) over
                                              #   QRTR: sensorctl qrtr lists the QRTR nodes and services, says whether the SNS
                                              #   service (400) is there and answers a lookup; --sensors: every SUID and its
                                              #   attributes (no stream). --binary: this machine's sensorctl pushed to
                                              #   /data/local/tmp/oneios-sensorctl, run, removed (runtime/bridges/sensors/README.md)
oneios-tool phone procs [--seconds 5] [--sort cpu|mem] [--top N] [--kernel] [--raw] [--from FILE]
                                              # every process with its CPU share and RAM, with or without a session (read only):
                                              #   the session, the fork's watchers, the kernel's threads, and each Android or
                                              #   vendor process that still runs beside iOS ("The process list" below)
oneios-tool phone pull-log DIR --native [--dyld-cache MAIN] [--keep] # live takeover, host decoding
oneios-tool phone pull-log DIR [--boot last|UUID] [--live] [--keep]   # hosted XNU: ioslog show runs on the phone (the runtime's
                                              #   oneios-tool on the staged store; an open session is fine, its newest
                                              #   checkpoint is read, falling back automatically to the live `session/ioslog.log`
                                              #   stream when an open session's APFS checkpoint has no entries yet; `--live` pulls
                                              #   the live stream directly), only the gzipped text crosses adb; then DIR/ioslog.txt,
                                              #   ioslog-health.txt, ioslog-keyboard.txt, ioslog-haptics.txt. 2026-11-22: 615713 entries, 11 MB over
                                              #   adb, 9.4 s (pull-data: 0.8-2.8 GB, about 7.5 min, the session ended first).
oneios-tool phone pull-data OUT [--ioslog]    # data/data.img in chunks, each checked against the phone's sha256, zero runs as holes;
                                              #   run again after a stop and it goes on (OUT.part, OUT.part.progress)
                                              #   [--chunk MIB] [--retries 5] [--backoff 2] [--stall 120] [--verify chunk|end] [--restart]
oneios-tool phone sparse-write OUT [--gunzip] [--expect-size N]   # stdin to OUT, zero runs as holes (no phone)
```

**The host phone in `status` (2026-11-21).** After `root: yes`, one line: `host: galaxy-s24-ultra (Galaxy S24 Ultra
(SM-S928, SM8650)), matched by ro.product.model=SM-S928B; defaults: pen=auto, encoder=auto` (xnuhost's table's S24 Ultra row since 7c70ef93; this mirror followed on 2026-11-28), or for another known phone its
defaults (`galaxy-s26-ultra ... defaults: ONEIOS_BRIGHT_MAX=2300, ONEIOS_AUDIO_PROBE_PREFILL=1`, `galaxy-a56 ... defaults: gpu=auto, panel-fallback=1080x2340@120, width=720, height=1560, scale=2, hz=60, return-graceful-ms=4000, astc=0, hw-backend-haptics=treble, hw-backend-fallback=1`, `galaxy-a55 ... defaults: gpu=auto, panel-fallback=1080x2340@120, width=720, height=1560, scale=2, hz=60, return-graceful-ms=4000, astc=0`), or `host: unknown
phone (ro.product.model=... ...): xnuhost keeps today's defaults (host-device=NAME forces one)`. One `adb shell` call as
the shell user: `getprop` of `ro.product.model`, `ro.product.device`, `ro.board.platform`, `ro.soc.model`,
`ro.soc.manufacturer`, and `/sys/devices/soc0/{machine,soc_id}`, `/proc/device-tree/compatible`; matched in xnuhost's
order against `crates/oneios-phone/src/host.rs`, a copy of `runtime/bridges/hw/host_device.rs`'s table (the unit test
`table_matches_the_bridges` reads that file and fails when they differ). It says what xnuhost's own start line will
say about the phone (`docs/hardware.md` 7h), not what a session's command line or image set overrides. Tested: the
unit tests (each phone, a codename, the SoC, the platform, soc0, the compatible list, unknown) and the stand-in phone
(`tests/phone/run.sh`: the S24 Ultra, S26 Ultra, A56, S25 Ultra, an unknown phone and soc0's machine with no
properties, via the stand-in's `getprop` reading `.fake/props`). Not run on a phone.

**Galaxy S25 Ultra video playback.** When an AV1 stream and its container both supply a sequence
header, the updated runtime keeps the stream's header. With the matching CLI, `oneios-tool phone status`
lists the profile default `decoder-av1-seq=1` and `oneios-tool phone conf show` lists saved overrides.
With iOS stopped, run `oneios-tool phone conf set decoder-av1-seq=0` to pass both headers through
or `oneios-tool phone conf unset decoder-av1-seq` to remove the override. The next session picks
up the change. Host-tested only.

**The local forms (2026-11-15): the same readings on the phone itself, without adb.** The OneOS app runs the tool
on the phone (`oneios-tool serve`, "serve" above), where there is no adb and `serve` starts no shell. Four of the
commands above have a request there that does the same reading from the stage's and the phone's own files
(`crates/oneios-phone/src/local.rs`, and `sums` in `crates/oneios-serve/src/cmds.rs`):

| adb form | `serve` request | The same? |
|---|---|---|
| `phone sums` (`sha256sum` on the phone of six named files) | `sums` of a folder against its list (`image` and `image.sha256`, `runtime` and `runtime.sha256`): every file of the list, the files in parallel | every row's SHA-256 is `sha256sum`'s, and `kernel.kc`'s is `phone sums`'s, on the stand-in phone (`tests/phone/serve.sh`) |
| `phone log --list` | `log-list` | the eight named logs with their sizes, and the earlier sessions' (`logs/xnuhost-EPOCH.log`: the stage's own folder is listed) |
| `phone log [--file] [--tail] [filters] [--since]` (once, no `--follow`) | `log` | the filtered lines are `phone log`'s, as `line` events (`tests/phone/serve.sh`); `--follow`, `--save` and `--analyze` stay with the adb form |
| `phone cpu` | `cpu` | the same `cpuN`, `cpufreq boost`, `cpuset` and `xnuhost` lines from the same named files (the CPUs 0 to 7 by name, the four cpusets, xnuhost's `cmdline`, `status`, `cpuset`). Where the adb form lists xnuhost's threads (it asks `ps -T`), the local form gives xnuhost's own line from `/proc/PID/stat` (thread count, last CPU, nice): it starts no program and lists no folder of `/proc`. No `--trace` (perfetto is a program) |

They read **named files only** (a unit test reads the module's source for a folder listing: only the stage's `logs/`
is listed), write nothing unless an `out` file under the stage is asked for, and run beside a session. Tested on
stand-in files and on the stand-in phone; **not run on the phone**.

The rules of `docs/building.md` section 6 are in the tool (`crates/oneios-phone/src/adb.rs`):
- **One phone only.** `--serial`, `ANDROID_SERIAL`, or the only phone attached; several attached is refused, and
  so is a phone adb lists as anything but `device`.
- **Root first.** Every command asks `su -c 'id -u'` before anything else and says so when the answer is not 0
  (KernelSU's root does not survive a restart of the phone). Nothing is changed then. With no `su` on the phone but
  `adbd` itself running as root (`adb root`: LineageOS's rooted debugging, the Xiaomi Mi A3), a plain `id -u` of 0 is
  taken instead and the root scripts run as `sh -s` (`Adb::need_root`, `root_cmd`; 2026-11-30, used on the Mi A3 for
  `phone status`, `conf push`, `pull-log`).
- **Named files only.** No command sends `find`, `ls -R`, `du` or any walk of a tree to the phone (a walk of
  sysfs or /proc panicked the phone's kernel on 2026-11-12). `stage image` lists the *local* folder.
- **Nothing but status, return, log and the session's own commands runs beside a session.** A session is open when
  `session/xnuhost.pid` names a live process that is still an xnuhost (stage.sh's test). `sums` refuses too, which
  stage.sh's does not: it reads the whole kernel collection.
- **The session's own commands run only in a session** (`display-restart`, `touch`, `backlight`): without one they
  are refused and nothing is changed, because the display helper, the touch IC and the panel's level are One UI's
  then.
- **No restart, nothing under `/sys/power`**, and nothing of One UI's is written: only the stage, through the
  fork's root script or stage.sh's own commands, and in a session the touch IC's node and the panel's level, which
  the return hands back to One UI.
- Words that go into a script for root's shell (file names, `runtime.json`'s fields, the note of `return`) are
  refused or cut down unless they are letters, digits and `._+-/,`.

What each does:
- `image-check` reads the staged `image/manifest.json` and `image.sha256` (the sums the app and `stage image` write
  when they stage a file; nothing is hashed on the phone) and names every entry whose staged file has another
  SHA-256 or is missing, skipping mutable session config (`xnuhost.conf`, `overlay/userland/xnuhost.conf`) so
  editing session config never blocks a switch even on legacy manifests. xnuhost refuses a set whose verified files
  differ ("trust caches of /data/image: a file of the image set is not the one manifest.json lists"): on 2026-11-12
  23:04 a cycle staged the Mac's own `out/image/24A446/manifest.json` (another set: `data.seed` `58db87e4`, the
  phone's is `f201d6ca`) with a new kernel, and the session ended 2 s after One UI was stopped. `switch` checks
  the manifest first whenever any hosted image files or records remain. `stage image` checks it after staging and warns.
- After hosted image removal, `phone switch` requires the staged switch to advertise
  `ONEIOS_IKERNEL_WITHOUT_IMAGE=1` and the app's read-only status to confirm iKernel, iOS, both native binaries,
  installed build `24B156` or `24C69` and a ready preflight. The app repeats full preflight before takeover.
  This applies only when `image/`, `image.conf`, `image.ids` and `image.sha256` are all absent.
  `phone image-check` still requires the hosted manifest. Host-tested only.
- `conf show|push|set|unset|clear` (2026-11-29) reads or edits the separate mutable session config at
  `STAGE/config/xnuhost.conf` (visible to xnuhost as `/data/config/xnuhost.conf`), outside `image/` and
  `manifest.json`. `push`, `set`, and `unset` validate against the built-in switch catalog (`oneios-conf`) and write
  atomically (`root:root`, `0644` inside `0700` `config/`) without touching `image/`, `manifest.json`, `image.sha256`,
  or `image.ids`, so changing session config never requires `phone manifest --stage`. `show` is read-only and works
  beside an open session; the write commands refuse during a session.
- `manifest DIR` makes the manifest for files staged on their own (a new `kernel.kc` and `kernel.kc.hashes`): the
  phone's `manifest.json` (read with oneios-common's `json`, so the key order is kept, and written with an indent of 2,
  the layout the fork's `manifest_rekernel` awk reads line by line), each entry of DIR's
  files set to their SHA-256 and size. Every other entry must already list the staged file, and a file of DIR
  that the manifest does not list is refused (except `kernel.kc.gpuaddon` and session config `xnuhost.conf`; if
  `overlay/userland/xnuhost.conf` is in DIR and missing from a `v0.1.54` manifest, it is inserted in sorted order for
  OneOS app `<= 0.5.104` compatibility). Printed, `--out FILE`, or `--stage`: DIR's files and the manifest
  staged together, then `image-check`. Run on the phone: the manifest it replaced by hand that night (21 entries,
  all equal to `image.sha256`). The kernel's boot addon `kernel.kc.gpuaddon` is a sidecar DIR may hold that the
  manifest does not list (xnuhost reads a sidecar beside the kernel itself): it is staged new, its lines added.
- `addon FILE` (2026-11-23, hosted 0090): `ios addon`'s sidecar staged as `image/kernel.kc.gpuaddon` with the phone's
  `overlay/userland/owner-trust.json` plus the CDHashes of `FILE.cdhashes` (`--cdhashes LIST`; sorted, each once, every
  other key kept) and a manifest for both, through `manifest --stage`. Refused: a file that is not NGPUADD2, one over
  64 MiB, a set whose manifest lists no owner-trust.json. `--remove` deletes the sidecar and its lines. Tested on the
  stand-in phone (`tests/phone/run.sh`, "phone addon"); not run on the phone yet.
- `switch` reads the versionCode from `dumpsys package com.akshaynexus.oneios`, with `com.fahadali.oneos`
  as the legacy fallback. `status`, `app version` and `cycle` use the same order. Use `--version-code N`
  to override it. A refusal of the preflight (`@@REFUSED ...`) is printed and is exit status 1. If
  `setsid` lets adb go before the script answers, the new `epoch` line of `switch.log` is the proof it started.
- `return` does nothing when no session is open. Otherwise it notes `return.log`'s length, writes the request,
  and reads only what the log gained, every 2 s, until `One UI restored` is there; then it prints
  `return.outcome`. At `--timeout` it ends with status 1 and the last lines of the log (and says when the phone
  no longer answers: a restart is the return's failsafe).
- `pull-data` copies `data/data.img` in chunks of `--chunk` MiB (256), each one adb stream of a range of that
  one named file, unpacked with `flate2` (`zlib-rs`) and written at its offset into `OUT.part` (a block of zeros
  is not written: "The sparse copy" below). Each chunk is checked against the phone's SHA-256 of the same range.
  A stream that breaks is tried again (`--retries`), and a run that stopped, was killed or gave up goes on at
  the first chunk that is not done when the same command is run again. `OUT.part` becomes `OUT` only when every
  chunk is verified and the store's size and modification time are what they were at the start. `--ioslog` then
  runs `ioslog boots OUT`, `ioslog checks OUT` and `ioslog health OUT`: the health report with its details goes
  to `ioslog-health.txt` in OUT's folder, and its head and one line per kind are printed ("health" above). A step
  that fails ends the command with status 1 (`ioslog boots ended with status 1`; `ioslog health: REASON`), and the
  copy stays. `phone log` itself reads the stage's log files only, never the Data store: `pull-data --ioslog` is
  the `phone` command that reads it. "The copy that goes on" below has the design, the options and the test.
- `sparse-write OUT` is the copy without the phone, and the first port's `pull-data` by hand (one stream, no
  resume, no sums): `adb exec-out "su -c
  '/data/adb/ksu/bin/busybox gzip -1 -c /data/local/tmp/oneios/data/data.img'" | oneios-tool phone sparse-write
  OUT --gunzip`. stdin goes to OUT; `--gunzip` unpacks it first; `--expect-size N` fails when another number of
  bytes came. It prints `OUT: N bytes, M of them written (S s)`.

- `log` reads one named file of the stage and runs beside a session (it only reads). `--file`: `xnuhost`
  (`session/xnuhost.log`, the default), `switch`, `return`, `outcome`, `display`, `bootui` (`control/bootui/renderer.log`),
  `watchdog`, `usb` (the names of
  `oneos/interface.md` section 3), or `logs/xnuhost-<epoch>.log` for an earlier session. `--list` prints each name
  with its size and time (`stat` of the named files, and the earlier sessions as the fork's read-only
  `oneios_root.sh logs` gives them): no folder of the phone is listed.
  - `--tail N`; `--follow` (`tail -n +K -f` on the file's descriptor; before each connection one root script
    looks at the file: `stat %i %Z`, `wc -l`, its first line, and for `xnuhost` switch.log's last `epoch`):
    - after a switch only a log changed at or after it counts (the cycle's watch keeps the same rule): the switch
      replaces `session/xnuhost.log` only about 40 s in, so a follow started right after `phone switch` says the
      file there is the last session's and waits for this session's, printing none of the old one;
    - when adb drops, the follow waits (1 to 5 s) and carries on after the last whole line it got when the file is
      the same one (the same inode and first line, and not fewer lines than were read): no line lost or twice;
      another file (another inode, even with the same first line, or another first line, or fewer lines) is read
      from its start;
    - while it reads, a look every 2 s ends the stream when the file was replaced (a switch while following), and
      the new file is read from its start (`-F` would follow the new file inside the same stream, so the count of
      lines read would mix the two files: the phone, 2026-11-12, printed the last session's log and, after a drop,
      the whole current one a second time).
    Ctrl-C ends it with status 0.
  - `--save PATH`, `--save-auto` (`out/session-logs/DATE/live-HHMMSS.log`): **every** line read goes to the file,
    whatever the filters print.
  - Filters (a line is printed when it matches any of them; none: every line): `--grep REGEX` (repeatable),
    `--panic` (`panic(`, `xnuhost !!`, `xnuhost E`, `sheng-exc`, `sheng-exit`, `crashed:`, `stopping:`, `exit`),
    `--display` (`oneios-display`, `sheng-vsync`, `ONEIOS BACKLIGHT`, `ONEIOS ALS`, `oneios-swap`), `--gpu`
    (`oneios-gpu*`, `sheng-gpu`, `oneios-adreno`), `--wifi` (`ONEIOS WIFI`, `oneios-wifi`, `sheng-wifi`,
    `oneios-net`), `--hid` (`oneios-hid`, `ONEIOS HAPTIC`, `oneios-haptic`, `ONEIOS VIBRATOR`, `oneios-actuator`, xnuhost's `haptics:` and `DroidVMAudio:`; fix-haptics 2026-11-13),
    `--mem` (`oneios-swap`, `oneios-fault-around`, `oneios-gpu-memory`, `memorystatus`, `jetsam`). `--pen` (spen,
    2026-11-22): xnuhost's `pen:` lines, the guest's `oneios-hid: pen:`, `droidvm input /arm-io/input-1` and
    `oneios-hid: virtio-input:` (the S Pen's path, `docs/hardware.md` 7f; tested on the PC boot's formats). The prefixes
    are the ones `docs/booter.md`, `docs/hardware.md`, `docs/gpu.md` and the hosted patches' README name; they were
    not checked against a real session's log here.
  - `--markers`: the stages of `oneos/interface.md` section 8, each once per boot (xnuhost, kernel, darwin,
    bsd-root, init, launchd, backboardd, SpringBoard, ready), and every panic and end line.
  - `--since SECONDS`: from that second of the log's own `[seconds.millis]` stamps on.
  - `--analyze`: when the reading ends (the file's end, or Ctrl-C of a follow), `oneios-tool log timeline` of the
    saved lines, and `oneios-tool log stacks --summary` when a `sym` index exists (`out/dsc-index/latest` here or
    in the main checkout, or `ONEIOS_DSC_INDEX`). It is not line by line: the analysis is of the log so far.

```sh
tools/oneios-tool/tests/phone/run.sh          # 258 checks against the stand-in phone (94 of them session-cmds.sh: display-restart, touch, backlight;
                                              #   24 of them wifi.sh, 2026-11-23: phone wifi p2p and wonder against a stand-in wifictl (on the Mac:
                                              #   251 ok, hw-backend and serve cpu skipped there; ALL OK);
                                              #   30 of them usb.sh: with a fork checkout that has --usb-watch (found as `app dir` finds it);
                                              #   34 of them hw-backend.sh (12 the bridgectl haptic checks, 2026-11-21): the bridges' samsung and treble backends on stand-in
                                              #   phones, their host-built tools; docs/hardware.md 7e;
                                              #   12 of them serve.sh, 2026-11-15: `oneios-tool serve` on the stand-in's stage,
                                              #   its local forms against the adb forms, the refusals in a session); ALL OK
                                              #   since 2026-11-25 also qrtr.sh's 14 (`phone qrtr` with a stand-in sensorctl: staged,
                                              #   --binary pushed and removed, a closed QRTR);
                                              #   since 2026-11-23 also procs.sh's 38 (`phone procs` on a made-up /proc). The Mac,
                                              #   2026-11-23: 265 ok, ALL OK (hw-backend.sh skipped: the bridges' host tools do not
                                              #   build there; before that day the suite failed on the Mac: lib.sh, below)
tools/oneios-tool/tests/cycle/run.sh          # phone log, status --watch and cycle: 117 checks; ALL OK
tools/oneios-tool/tests/phone/modes.sh        # phone, app and cycle in each /proc mode this host has (below); ALL OK
FAKE_PROC=stand-in tools/oneios-tool/tests/phone/run.sh   # one suite with the stand-in's own /proc (macOS's way)
tools/oneios-tool/tests/phone/sparse-compare.sh   # sparse-write against the stream and cp --sparse: 28 checks; ALL SAME ("The sparse copy" below)
```

The stand-in phone: `fake-adb.sh` runs what the tool sends on this machine, inside a folder that plays the
phone's file system (`/data/...` becomes `FOLDER/data/...`); `su` is a stand-in that can refuse; the stage's
`bin/oneios_root.sh` hands `status`, `begin`, `receive` and `finish` to **the OneOS fork's own root script under
its test root** (`ONEIOS_TEST_ROOT`), and plays `switch` (a process named xnuhost whose log grows with a boot's
lines) and the return (the restore line, `return.outcome`). `stage` and `sums` are compared with
`scripts/phone/stage.sh` itself on a second, equal stand-in: the same output and the same stage afterwards
(`runtime`, `runtime-asis`, `image`, a file that is not staged). Result, Linux x86_64, 2026-11-12: 64 checks, all
ok, two runs. What the stand-in cannot show: the real `su`, adb's behaviour when One UI's framework stops, the
time a 64 GiB store takes (6 min on the Mac with the Python script), the fork's real switch and return.

**/proc, and macOS.** The session check reads `/proc/PID/cmdline` on the phone (`adb.rs`
`session_check_script`; a unit test and a stand-in check, which compares the root script the tool sent, keep it
the phone's command byte for byte). The stand-in answers it in one of two modes, `FAKE_PROC`:
- `host`: the phone's commands read this machine's `/proc` (Linux; the default where `/proc/self/cmdline` can be
  read);
- `stand-in`: `/proc/...` in what the tool sends becomes the stand-in's own `FOLDER/.fake/proc/...`
  (`fake-rewrite.sh`, the same rewrite that maps `/data`), where each stand-in session (`fake-session.sh`, named
  `fake-xnuhost`) keeps `PID/cmdline` while it runs and removes it when it ends; `fake-adb.sh` drops the entry of
  a process that is gone, as the kernel does. macOS has no `/proc`, so this is its default; on Linux
  `FAKE_PROC=stand-in` runs the same path, and `modes.sh` runs the phone, app and cycle suites in both modes.
- **Several runs at once** (several agents on one box): each `modes.sh` run has its own folder
  (`out/rustport-modes/run.XXXXXX`, or `MODES_RUN=DIR`), gives each suite its own `WORK=` in it, and counts only its
  own stand-in sessions; the cycle suite runs its stand-in build steps on a tmux server of its own (`TMUX_TMPDIR` a
  short `/tmp/oneios-cycle-tmux.XXXXXX`, since a Unix socket path is at most 108 bytes and a deep worktree's work
  folder is longer; `TMUX` unset) and stops only that server at its end. The cycle's `summary.md` check reads
  the fork checkout's own `versionName`/`versionCode` (it moves with each upstream merge). Checked 2026-11-15: two
  `modes.sh cycle` runs at once, against the fork's `oneios` (0.4.86) and PR #3's merge (0.5.14): both 103 ok in both
  modes, no session left on the box's tmux server.

**macOS's bash 3.2 (2026-11-23).** The suites run under `/bin/bash`, which is 3.2 on the Mac. `lib.sh`'s
`file_entries` (2026-11-21) had a `case "$p" in bin/*) ...` inside `$( )`: bash 3.2 takes that `)` for the end of the
substitution, so the stand-in phone's `manifest.json` and `runtime.json` got no `files` list and many checks of
`tests/phone/run.sh` failed on the Mac (`manifest.json has no "files" list`). The pattern is now `(bin/*)`, which
both bash versions read. Seen and fixed while adding `procs.sh`: before the fix 168 ok and the rest FAILED, after it 265 ok and none FAILED.

Before this (the Mac, 2026-11-12) the stand-in on macOS read a `/proc` that is not there: the tool never saw a
stand-in session (status said none, the refusals in a session did not come, a return found "no session"), and
the session lived on into the next case, where the fork's root script refused the switch. Simulated on Linux with
the stand-in's `/proc` pointed at a folder that does not exist: the phone suite failed the Mac's 12 checks
exactly, the cycle suite 31 of the Mac's 34. Of the other three, `log --since` and (probably) the collected log's
comparison raced a log that kept growing because its session never ended. `log --analyze without a sym index`
failed on the Mac for another reason: `--analyze` looks for the index in the main checkout of the folder's
repository, and the test's folder lies inside the checkout's `out/` (the Mac's checkout has an index); the test's
folder is now a repository of its own.

Sessions: every case ends the stand-in session it left (`end_case`, so that one failure does not spread to the
next case), and `lib.sh`'s traps end every stand-in session of the suite (its process group: fake xnuhost and
what it started), and the suite's background jobs, on exit, a failure or Ctrl-C. Each suite's last check is that
none is left running. The checks use GNU coreutils and sed (`stat -c`, `date +%N`, `sed -i`, `timeout`,
`sha256sum`): on macOS put Homebrew's `coreutils` and `gnu-sed` gnubin folders first on PATH (the suites say so
and stop otherwise). `setsid` comes from perl where it is missing (macOS). The rewrite uses `sed -E`, which GNU's
and BSD's sed read the same way.
Ctrl-C while the tool runs: the tool catches SIGINT and ends with status 0, so bash runs no INT trap and would go
on; a small perl watcher in `lib.sh` turns the Ctrl-C into a SIGTERM for the suite, which then stops (status 143)
and ends its sessions.

Result, Linux x86_64, 2026-11-13 (`modes.sh`, two runs): `host` mode: phone 76, app 65, cycle 95 checks, all ok;
`stand-in` mode: the same counts, all ok; no stand-in session left after any suite; a Ctrl-C sent to a cycle
suite's process group while a session ran stopped it with none left, in both modes; `cargo test -p oneios-phone`:
5 passed. Before the change, on the same box: the host mode passed (phone 73, cycle 90 checks); the stand-in's
`/proc` pointed at nothing (the Mac's case) failed 12 and 31 (above). **Linux only**: macOS itself was not run
here; there, `stand-in` is the only mode, and the GNU tools and perl's setsid are the Mac's.
