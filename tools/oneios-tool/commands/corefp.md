# CoreFP reference

[CLI reference](../README.md)

This section records the original tool and its test scope.

## corefp: Apple Music's libCoreFP.so, and the FairPlay kit of an image (2026-12-03)

Crate `crates/oneios-corefp`; kernel side `kernel/patches/oneios-hosted/fairplay` (series 0118,
`oneios-tool kernel gen fairplay`). What this is, in one paragraph ([docs/userland.md](../../../docs/userland.md)
"App Store and FairPlay" has the full Story): Apple ships its CoreFoundation port ("CoreFP") inside Apple Music
for Android as `lib/arm64-v8a/libCoreFP.so`. `corefp` extracts that set from the APK, reads its real dependency
surface, loads it on the host under a mini bootstrap (`stub/loader.c`, under qemu-aarch64) to prove what kind of
code it is, and — the part that moves the App Store/FairPlay goal — the **make-image FairPlay kit**: a kernel-side
**FairPlayIOKit bridge** (the real kext is FORCE_OUT; without a service fairplayd hung lockdownd and the apps
behind it — droidvm's evidence) plus the extracted lib set as the staged audit artifact of the selector mapping.
The honest finding, verified on the real file: the .so is an ARM64 **Android ELF** importing only 31 bionic
`@LIBC` functions and exporting `JNI_OnLoad`, so it is not the bridge — the bridge is the kernel IOKit service
(series 0118, on by default in this branch, `oneios-fairplay=0` disables) — and it contains no FairPlay key code. The bridge's purpose is
a **working FairPlay channel** (service present, opens, the software device-identity surface answers), not
content decryption: the DRM key/attestation operations (content keys, playback licenses, SE attestation, any
purchase bypass) need Apple's server-issued keys for a recognized device (no Apple device key/SE) and are not
claimed — they answer `0xe00002c7`, logged. Nothing of Apple's is in git: the tools read/stage the
extracted set from `inputs/corefp` or `out/corefp` (both git-ignored), never download at patch time, and never
write the .so or the kernel into a release.

```sh
oneios-tool corefp fetch --out DIR [--package PKG]... [--arch ARCH]
                                            # Apple Music's APKs from APKPure into DIR (an empty folder), for
                                            #  `image corefp-place --apk` when Apple Music is not installed:
                                            #  the newest build holding lib/arm64-v8a/libCoreFP.so (an .apk,
                                            #  or an .xapk bundle); one `@@APKFET file: NAME SHA256 BYTES`
                                            #  line, then `@@APKFET fetched: ...`; `@@APKFET none:` (exit 0)
                                            #  when no package has an arm64 build with the library
oneios-tool corefp unpack APK|XAPK DIR      # the arm64 lib set of the APK into DIR/lib/arm64-v8a/ + DIR/corefp.json
                                            #  (source, package, libCoreFP.so's SHA-256)
oneios-tool corefp deps SO [--check]        # NEEDED / imports / exports / relocations of one ARM64 Android .so;
                                            #  --check: every import has a binding in the bootstrap (exit 1 else)
oneios-tool corefp run SO [--stub DIR] [--ndk PATH] [--qemu PATH]
                                            # load SO with the bootstrap stub under qemu-aarch64 and run its
                                            #  init path: JNI_OnLoad; it prints the result (0x10006 = JNI_VERSION_1_6
                                            #  on the two Apple cores) and exits 0 when the init ran
oneios-tool corefp boot LOG                 # the Store/FairPlay chain of a boot, from a text log (the acceptance
                                            #  proxy): fairplayd spawn + error = 3, the lockdownd/accountsd hang
                                            #  evidence, AMSErrorDomain, itunescloudd/amsengagementd, MobileStore;
                                            #  reports the bridge's per-selector log lines as the selector map
                                            #  (the software surface's names when they are ours)
oneios-tool image fairplay-patch SET        # SET defaults to out/image/24B156; --kernel-out defaults to out/fairplay-kernel/24B156
                                            # patch an ALREADY-BUILT image set in place: verify the local materials,
     [--libs DIR|APK] [--kernel P] [--kernel-out DIR] [--seed-tree DATA] [--overlay O]
                                            #  inject into SET/overlay/userland/corefp (+ the seed tree's
                                            #  /private/var/oneios/corefp), stage the fairplay kernel beside the
                                            #  set, verify offline (deps --check, record SHA-256, the kernel hashes)
oneios-tool image corefp-place --stage STAGE --out DIR [--apk FILE]... | [--libs DIR]
                                            #  the same kit of an ALREADY-STAGED set on the PHONE, from the
                                            #  installed Apple Music package (docs/corefp.md): the .so set under
                                            #  overlay/userland/corefp/ and the set's manifest, into DIR only;
                                            #  one `@@COREFP file: PATH SHA256 BYTES` line per file, then
                                            #  `@@COREFP placed: N files; manifest.json SHA BYTES; CoreFP SHA`;
                                            #  `@@COREFP none:` for a package without libCoreFP.so (exit 0);
                                            #  the app's root verb `oneios_root.sh corefp-place APK` moves it in
oneios-tool image patches | addon-merge | sapd-place   # the app's other root verbs (`oneios_root.sh patches`,
                                            #  `addon-merge`, `sapd-place KITDIR`, `sapd-kit DIR`): the status lines, the
                                            #  runtime's boot add-on merged into a set that has its own, and the SAPD
                                            #  service add-on from a fetched kit; each is described in the command list above
oneios-tool sapd native --image IMAGE --root IKERNEL_ROOT --out SCRATCH_DIR [--kit KIT_DIR] [--runtime RUNTIME_DIR]
                                            #  offline preparation for native iPhone takeover. Use a private
                                            #  scratch directory. Writes payload/ and launchd.plist when ready.
                                            #  A GPU add-on with only compatibility libraries and anisetted
                                            #  allows overlay, staged kit or runtime services. An explicit
                                            #  SAPD disable takes precedence.
                                            #  The tool verifies the source and checks the matching add-on
                                            #  against runtime.json. It refreshes liboneios-appleid.dylib in
                                            #  scratch even for a complete kit, sidecar or overlay. If the
                                            #  add-on lacks the library, the source copy stays in use.
                                            #  Other optional files only fill gaps.
                                            #  Exit 0 for ready or off, 1 on failure, 2 for wrong arguments.
                                            #  xnuhost mounts files only for a fresh sapd-native: ready response.
oneios-tool sapd kit-fetch --out DIR [--release TAG]
                                            #  the app, on the phone: the SAPD kit without a PC. Downloads
                                            #  sapd-kit-<VERSION>.tar.zst and its .sha256 from the release
                                            #  sapd-kit-<VERSION> of akshaynexus/OneiOS (or the newest sapd-kit-* release
                                            #  without --release), checks the digest before it unpacks anything, unpacks
                                            #  only the kit's own files (sapd-ios, lib/*.dylib, oneios-init, oneios-oslog,
                                            #  NOTICE; the zstd stream is read with ruzstd, so the phone needs no zstd
                                            #  program), then fetches Apple's four pinned SAP files from Apple's OS X 10.9
                                            #  update package into DIR/sapd-home/Library/Caches/ipatool/sap/apple-assets-v2/
                                            #  and checks each one's size and SHA-256, and the two NAC engines into
                                            #  DIR/sapd-home/fp-engines/ (AOSKit_x86_64, and AppleAccount_26A434 as
                                            #  sapd nac-fetch does; without the second it warns and goes on).
                                            #  DIR must be absent or empty and
                                            #  nothing outside it is written. One `@@KIT file: PATH SHA256 BYTES` line per
                                            #  file, then `@@KIT placed: N files`; `@@KIT none: WHY` (exit 0, nothing
                                            #  written) when no kit release is published; `@@KIT error: WHY` (exit 1); exit 3
                                            #  for a wrong command line. The result is the `--kit DIR` of `image sapd-place`
                                            #  (docs/releases.md, "The SAPD kit"; docs/sapd.md)
oneios-tool kernel gen fairplay             # the kernel-side archive (liboneiosfairplay.a): the FairPlayIOKit
                                            #  IOService + user client of series 0118; built by kernel/build-hosted.sh
```

- `run` proves on the host what the library is: libCoreFP.so loads, all 31 of its undefined symbols (all bionic,
  `@LIBC`) bind, all 190 RELATIVE + 31 JUMP_SLOT relocations apply, and `JNI_OnLoad` returns `0x10006`
  (JNI_VERSION_1_6 — the value Android's runtime requires of an init that succeeded). Its bionic sibling
  `libCoreLSKD.so` (32 imports, 1527 relocations) does the same. The stub is a statically linked aarch64 program
  built with the NDK's clang — the same toolchain that builds oneios-tool for the phone — run under qemu-aarch64
  user mode, the same mechanism `a64 selftest` uses; it is not a boot, kernel or otherwise. The same numbers are
  what say the .so cannot be the bridge: it has no IOKit and no FairPlay code to bridge with.
- The bridge (`kernel gen fairplay` + `image fairplay-patch --kernel`): the kernel's `FairPlayIOKit` service is
  the real fix for the hang — the IOKit channel completes (IOServiceOpen succeeds). The user client answers the
  software **device-identity provisioning** surface — selector 6 device identity (a self-signed, per-device
  certificate; root derived from the Data store's identity), 7 keyseed (a per-device, per-label 32-byte key),
  8 verify identity, 9 device type (the OneiOS device-type answer, a OneiOS code + the booter's device model),
  10 scoped identity sign (device id + a caller scope label + an optional request + a mode byte, mirroring
  Apple Music Android's `sign(DataBufferView, IBag, BundleInfoWrapper, byte)`) — and logs every other selector
  once per process: `oneios-fairplay: selector N from NAME:
  0x...`, so the boot log maps the selector ABI. The numbers 6-10 are OneiOS's own and provisional until the
  first staged boot names the real ones; the tool's selector table (`crates/oneios-corefp/src/selectors.rs`)
  mirrors the kernel and `kernel/tests/host.sh` checks the two agree. On by default in this branch
  (`oneios-fairplay=0` disables); no tagged release before the S24 Ultra A/B boot.
- `run` exits 0 only when the object loaded, every import bound, and JNI_OnLoad returned; 3 when the stub refused it
  (an import without a binding, no JNI_OnLoad, a map failure) or qemu failed. `deps --check` is the static half of
  that guarantee (the binding table below is compared with `stub/loader.c`'s by `tests/corefp/run.sh`, so the two
  cannot drift).
- **Status (2026-12-03):** all host-tested on the build laptop — `cargo test` (the crate's unit tests: the binding-table parity, the
  boot scan, the record, the selector map, the fairplay selector report), `kernel/tests/host.sh` (the 0118
  invariants: archive in the build list and the defconfig's force-loads, the call from `oneios_board_late_start`,
  the gate before allocation **and before the identity crypto**, the branch default and disable gate, the selector constants,
  the self-test's RFC 4231 vector, the scoped-identity blob, and the mirrored `selectors.rs` table), and
  `tests/corefp/run.sh`
  against the synthetic aarch64 object built by the test, the real `libCoreFP.so`/`libCoreLSKD.so` of Apple Music
  7.1.0-beta in `inputs/corefp` (git-ignored; the APK fetched to `out/apk` via apkeep, not in git), a fake already-built
  set for `fairplay-patch` (overlay, seed tree, and `--kernel`), and a synthetic fairplay boot-log for the selector
  report. Not booted on a phone: the kernel archive compiles inside a kernel build (`kernel gen fairplay`, the
  `iokit` record's flags), and what a staged boot must show is the start line, the selector map (which of the
  software surface's selectors 6-10 fairplayd reaches, and what else it asks), and `corefp boot LOG` free of
  fairplayd's `error = 3` and the lockdownd/accountsd hang. This branch defaults the kit and bridge on;
  `--no-fairplay` leaves the kit out and `oneios-fairplay=0` disables the bridge. The defaults still need the phone boot.

`oneios-tool phone ikernel bench --seconds 30 --save drag.log` saves the full session
and summarizes the current drag from the log position after any unlock swipe. It skips
the first and last GPU host windows, timestamped overlaps and the receiver's ten-second
flip reports. A short drag can lack complete windows. The summary gives total frames
sent divided by observed seconds, the lowest window and its log timestamp, drops and
release waits. Missing legacy counters read `unknown`. The separate count of distinct
present warnings over 50 ms covers the full gesture capture and is rate-limited.
Window FPS cannot establish individual frame times, touch latency or physical refresh.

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

`oneios-tool phone ikernel diag` prints controller FPS, last frame retirement, Samsung
VRR and ALPM, the `vrr_lfd` client requests and result, and the loaded `msm_drm` GNU
build ID from `/sys/module/msm_drm/notes/.note.gnu.build-id` when available.
A zero frame count means no new display frames in the sample. Neither the count nor
the LFD policy establishes the panel's self-refresh frequency.

The same diagnostic requests a bounded RGB comparison on native direct
linear AB24 or XB24 scanout. Use `oneios-tool phone log --grep 'RGB changes:'`
for the asynchronous result. Up to 24 adjacent pairs are compared.
Only counts leave the worker. No pairs means no comparison was possible.
Run timing measurements separately from this diagnostic.

For native GPU stalls run `oneios-tool phone ikernel diag --stacks --save boot.log`.
The terminal includes the last one-second thread sample from Android top.
Match TIDs with the GPU host stacks in the saved log to identify hot workers.

For a cold GPU comparison, run `oneios-tool phone ikernel cold-gpu-cache`
while iOS is stopped. The command parks the default Mesa and Reims caches.
After the test and return to Android, run
`oneios-tool phone ikernel cold-gpu-cache --restore` to restore both.
Trial files remain in the directory printed by the command.

`oneios-tool phone ikernel cold-mercury-cache` parks only generated pair previews
for saved Mercury wallpapers in the V54 takeover root. Run it with iOS stopped,
then boot and open Settings > Wallpaper to rebuild the previews. Saved pairs,
other providers, gallery descriptors and shader caches remain in place.
After returning, `oneios-tool phone ikernel cold-mercury-cache --restore` restores
the originals and preserves any new previews separately. A second park is
refused until the previous originals are restored. Retry `--restore` if interrupted.

`oneios-tool phone ikernel status` reports the takeover root separately from the
standalone root. It distinguishes image SAPD kit presence from a live `GET /readyz`
response on the phone. It does not send a signing request or submit account information.
The counters distinguish the current listener from saved log history where possible.
DNS failure counts remain visible after a later warm-up timeout. Live uplink status
reports the type of connection and whether an address, gateway and DNS servers are
available. The USB summary shows counts and a numeric error code when present.

The same command reports the native Turnip and Reims cache sizes in KiB, including
between sessions. Reims also shows the number of completed pipeline blobs and their
combined size in bytes. A missing cache is reported as `absent`. These totals show
what persists on disk without exposing cache keys. They do not measure cache hits.

`phone ikernel sync-v54` now creates only missing SystemConfiguration seeds.
Existing `com.apple.wifi.plist`, `NetworkInterfaces.plist` and `preferences.plist`
stay on the phone with their current contents, metadata and user choices.

The V54 camera update in `phone ikernel sync-v54 --camera-provider FILE`
uses the signed ISP.mediacapture with the matching native camera bridge.
Add `--camera-only` on a stopped, previously synced root to update only the provider
and V54 camera profile from the saved original. It requires `--camera-provider`
and cannot be combined with non-camera payloads. Apply pending runtime updates with
`phone ikernel prepare-v54` first, since guest refresh replaces the installed ISP.
The full sync also migrates preferences.
A guest runtime update refreshes the camera profile from the saved original
during preparation. If HAL inventory is unavailable, the current profile
survives and camera-only sync can retry later. The installed or incoming
iDroidAudio input driver enables firmware microphone presets. Its duplicated
mono input retains stereo output but cannot supply an iPhone microphone
array for cinematic recording. The `cam3` preparation stamp refreshes this
profile on existing roots. Both full and camera-only sync use the same rule. Set
`ONEIOS_IKERNEL_MIC=0` at sync or preparation to omit them. Offline use
`fwprep camera ROOT PROVIDER CAPABILITIES.json [-microphone]` with the
flag only for an input-capable driver. That offline flag retains the firmware profile.
On the Galaxy S26 Ultra, the V54 rear wide profile and matching guest ISP distinguish
the 4:3 Photo preview from fixed-rate video. Use the same runtime for both during
preparation or camera-only sync.
Stage matching `camctl` and `oneios-camera` binaries first. The default
`--camera-lenses auto` reads HAL characteristics. Only older SM-S928 runtimes
without inventory support use the original profile automatically. Use `hal`
to require enumeration or `s24` to restore the SM-S928 profile explicitly.

While One UI is active, `phone camera-modes [--backend hal|ndk]` runs the
staged `camctl` without starting a stream. HAL is the default. The rows
include available focus, exposure and processing modes and the advertised
sizes by pixel mode and format. The command refuses a running guest.

With Camera open, `phone camera-photo BASE --tap X Y` taps the confirmed
shutter position once in screen percentages and privately copies the one
new JPEG or HEIC. The image remains in Photos. See the
[capture checks](../../../docs/port-handoff/rear-hal.md).
Existing format choices and the selected lens survive migration. A failed
read stops the update. A concurrent preference change skips that file
instead of overwriting it. See [camera deployment](../../../docs/building.md#updating-native-v54-camera-support).
