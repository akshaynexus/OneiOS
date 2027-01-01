# Native-display benchmarks

Build `oneios-tool`. Use an explicitly selected S24 Ultra, the same native 1440 × 3120 at 120 Hz, brightness, ambient temperature, network, charging state, page and app content for each build. Start close to the same case temperature. Do not change thermal protections.

```sh
oneios-tool phone --serial SERIAL benchmark run out/bench-lock lock-wake --boot
oneios-tool phone --serial SERIAL benchmark run out/bench-idle idle --boot
oneios-tool phone --serial SERIAL benchmark run out/bench-safari safari X Y
oneios-tool phone --serial SERIAL benchmark run out/bench-apps apps X1 Y1 X2 Y2 --app-dwell-ms 4000
oneios-tool phone --serial SERIAL benchmark run out/bench-audio audio PLAY_X PLAY_Y
oneios-tool phone benchmark report xnuhost.log
oneios-tool phone benchmark report xnuhost.log scroll 120.0 180.0 apps 190.0 250.0
```

## Apple Account rejection check

On the Galaxy S24 Ultra running native iKernel with the tested iOS 27.2.1 layout,
open Settings > Apple Account > Sign in Manually and focus the empty email
field on the phone. The command prompts privately for a test account email,
then uses the keyboard link and the phone's sequence timing to submit one
generated incorrect password. Use a test account you control.

```sh
oneios-tool phone --serial SERIAL benchmark apple-account run out/private/account-check
# Once Settings shows its response:
oneios-tool phone --serial SERIAL benchmark apple-account collect out/private/account-check
```

The collector uses the saved phone UTC time and writes the Apple Account log,
the text and JSON reports, and `xnuhost.log` in a new capture subdirectory.
It can run during takeover or with `collect --stopped` after returning from that
boot. If logd has yet to persist the response, collect again after it writes its
trace. The sequence leaves the response in Settings for inspection.

On the Galaxy S24 Ultra (SM-S928B), an attempt-scoped export took 8.8 seconds
after the relevant traces were available. It transferred 99 MB of native traces
and wrote 47 KiB of selected text. The report records the AuthKit error chain
observed in that window. Check the Settings dialog for the user-facing result.

## Apple Music radio and stream check

Open Apple Music in a live iKernel session. Select the Radio tab for the
station check or queue a song for the stream check. Use a fresh, private
output directory for each run.

```sh
oneios-tool phone --serial SERIAL benchmark apple-music out/bench-radio --mode radio
oneios-tool phone --serial SERIAL benchmark apple-music out/bench-stream --mode stream
oneios-tool phone --serial SERIAL benchmark apple-music out/bench-obs --mode observe --no-screenshots
oneios-tool phone benchmark apple-music --analyze out/bench-radio --mode radio --json
```

Radio is the default mode. The tap coordinates are screen percentages, `18,19`
for Radio and `79,88.5` for stream. Override them with `--tap-xy X,Y` or use
`--dismiss-alert` to tap OK at `50,55.5` first. Observe mode rejects both tap
options. The CLI captures a direct GPU snapshot unless you pass `--no-screenshots`.
`--json` writes one verdict to stdout. A failed check exits nonzero.

Radio tiles can move. Check the grid with `oneios-tool phone screenshot --out
out/private/radio-grid.png` first. On the S24 Ultra on 2027-01-01 the default
tap selected Club. Apple Music 1 was the center tile at `--tap-xy 50,19`.

The default window is 12 seconds because the speaker reports every 10 seconds
and when it stops. `--wait-secs N` accepts 1 through 30 seconds. Shorter runs
can miss the speaker report. `playback_active` requires both of these signals
in the captured logs, with no playback errors.

- The last recognized player state from Music is playing.
- The speaker report shows played frames and a nonzero guest PCM peak.

Music sometimes cancels the previous queue as it switches tracks. A recognized
`MPCEnginePlayerError Code=8` cancellation with the exact `[Queue replaced]`
reason clears only when the same Music process subsequently reports playing.
An unresolved cancellation, a mixed error, a different process or a later idle
state still fails the check. A direct station failure or a native player error
13 (asset load) or 20 (lease prevention) takes precedence over an AMD header
warning in the summary. The warning still fails its own check. An asset error
alone does not imply that Music displayed “Sign-In Required”.

Microphone input, a successful request, a synthetic lease response and a
requested playback rate do not establish playback. A failed check can mean a
signal was missing from the capture. The speaker report covers all guest audio
and cannot establish what was audible at the device.

The command records the session PID, phone UTC clock, service health and starting
offsets for the host, service and MusicBridge logs in one ADB call. When the
MusicBridge log exists at the start, the CLI saves new entries in `bridge.log`.
`phone log --file musicbridge` selects the newest regular
`<UUID>/tmp/oneios-music-bridge.log` under the native app data directory and
rejects symlinks. A Radio request failure there supplies the domain, code
and up to two underlying errors even if `ioslog.txt` is empty. A station
failure or a callback with no tracks fails the request check even when a
different request in the same window succeeds. A positive track count alone
cannot establish playback. Offline analysis accepts older captures without
`bridge.log` and leaves the original reports unchanged.

After the wait window, the CLI pulls only the newest `.tracev3` files from
both `diagnostics/Persist` and `diagnostics/Special` and caches `uuidtext/`
locally per live session PID under `<out_parent>/.oneios-uuidtext-cache/<pid>/`
(symlinked into `native/db/uuidtext`), then decodes selected processes since
the start timestamp. Use `--dyld-cache MAIN` to supply a local cache for
string recovery if the default cache is unavailable.

On the Galaxy S24 Ultra (`SM-S928B`, iKernel iOS 27.3 `24C69`), a cold run
transferred ~90 MB in ~19 s; subsequent runs in the same boot session reused the
cached `uuidtext/` tree and transferred ~6 MB in ~10.8 s total (including a 6 s
playback wait). Run `cargo test -p oneios-phone` from `tools/oneios-tool` to
check the classifier, file handling and window-pull cache layout.

On 2027-01-01, offline replay of 13 Radio, seven stream and one observe
capture removed two false `playback_active` passes based on microphone input.
All 21 overall verdicts remained failures. A separate 12-second observe run
on the S24 Ultra (iKernel, `24C69`) produced a single JSON verdict identical
to the saved report. It recorded no playing state or nonzero speaker PCM.
That run issued no taps and did not test Radio or Library playback.

On the same device, [two live Radio tests](userland.md#apple-music-subscription-lookup-on-the-s24-ultra)
failed at request construction with `ICError -7501` and underlying
`ICFairPlayError -42003`. For Apple Music 1 (`--tap-xy 50,19`), the
callback error appeared in `bridge.log` while `ioslog.txt` was empty.
A subsequent `phone pull-log out/private/radio-session --native` with the
local `--dyld-cache MAIN` recovered the matching Music error. For Club
(`--dismiss-alert` and the default tap), both logs showed the error
within the 12-second window.

After installing the [Radio observer](userland.md#apple-music-subscription-lookup-on-the-s24-ultra),
the same two taps returned the same station IDs and error chain. The first
short capture included a header generation error (`-45061`). The Club
capture missed it. Replaying the matching 12-second Music windows from a
later full log showed this error for both stations. A check saying no
errors were observed describes only the captured lines. A Library track
and a New catalog track also failed the stream check.

On the same S24 Ultra, a session-only iKernel update excluded the generic
Store request handler from Music. The same two stations returned `-7501`
with underlying `-42003`. After a full switch on 24C69, both station callbacks
returned `ICFairPlayError -42018`. Apple Music Hits (`--tap-xy 81,19`) returned
the same error after speaker recovery. Two subscription tracks returned player
error 20. A Store purchase returned player error 13 and displayed “Sign-In
Required”. The [speaker control](hardware.md#accounting-for-native-writes-during-recovery)
played a 40-second WAV through the recovered mixer. None of these Music tests
reached playback.

With just the Radio observer loaded in Music, the same phone returned
`ICError -7501` with underlying `ICFairPlayError -42003` for Apple Music 1,
Club and two stations under International Broadcasters (Virgin Radio Italy
and Nova 100). These stations all issued `ICRadioGetTracksRequest`. Use
`--mode radio` for them. The Virgin Radio Italy run used `--mode stream`
first, then `--analyze DIR --mode radio` identified the station failure
from the saved callback. The Library and New tracks both returned error 20.
Replaying all six captures in their original modes reproduced each verdict.

After a full switch with the same update installed, Apple Music 1 and Hits
returned `-42018` and both stream checks returned error 20. The four reports
matched offline reanalysis apart from the elapsed time. The station error
varied between a session restart and a full switch with both versions of the
Music process policy. Record the boot method when comparing results.

Two further 30-second checks after confirming an active subscription reproduced
the failures. Apple Music 1 returned `-42018`. A different Library song went
from preload to idle in 2.16 seconds with player error 20.

## Other display workloads

`--boot` starts a verified staged guest for idle or lock/wake, only at 38°C case or cooler, and requests and verifies One UI restoration on exit. Runs stop above 55°C case (40°C before 2026-12-12, raised by the owner; the runtime thermal steps and CPU cap still apply). Other phases require a running guest and a known portrait initial screen: Safari and apps start on Home, and Safari must have the test page preloaded. Audio starts on the prepared Safari page. Coordinates are screen percentages. Use the actual built command; no shell wrappers.

The `apps` phase waits four seconds after each tap before sending Home, instead of interrupting a slow launch at 1.5 seconds. Use `--app-dwell-ms` (1500–10000) to choose a longer dwell for slower apps or match an existing run. Keep it identical across A/B runs; the selected dwell is saved in `apps-workload.txt`. This workload does not detect when an app is ready or measure tap-to-content latency.

The report uses confirmed KMS flips and reported window durations. It excludes partial windows. Its p99 is the worst included window, not pooled. Static, locked and mixed runs are not sustained-motion FPS. Proving no skipped refreshes requires per-frame active-workload timestamps. Native 120 Hz is not proof of 120 FPS.

Keep raw run artifacts private. Never upload raw device logs without redaction.

### Finding what made an animation slow

For a short diagnostic run, set `frame-gap-probe=1` before boot (or enable it in Switches), reproduce one workload, and save the runtime log. Turn the probe off afterward. It samples host scheduling and should be off for final comparison runs unless both legs use it.

- `frame-slow:` summarizes guest flush intervals over the 8,333 µs reference budget for 120 Hz. It prints the single worst interval each reporting window, split into time before first GPU submission and time from submission to the guest flush. A missing submission or fence is reported as unknown, not zero. A render fence observed inside that interval is a timing hint, not proof that it belongs to those pixels or measures GPU execution alone.
- Pair the monotonic timestamp with nearby `frame-gap:` host runqueue and `display:` copy, queue, and confirmed KMS flip statistics. An over-budget guest flush can be caused by intentionally slower content; it is not itself a missed panel refresh. Diagnose during a known active scroll or animation, not at idle.

## S24 Ultra: 1080×2340 guest render at 120 Hz

This is a separate comparison from the generic native 1440×3120 protocol above. Keep the **guest framebuffer at
1080×2340 and the S24 Ultra panel in its native 1440×3120 mode at 120 Hz in both baseline and candidate runs**. This
measures the requested 1080×2340 guest render; a 720p guest image stretched to fill the screen is a separate, opt-in
performance mode and is not a resolution fix or a passing result for this comparison.

DMA-BUF scanout is outside this change. The current `display=drm` path copies guest pixels into panel-sized DRM dumb
buffers; `runtime/xnuhost/src/display.rs` has no imported DMA-BUF scanout or RMFB ioctl path. The S25 capture with zero
DMA-BUF frames therefore does not validate such a path. Keep any DMA-BUF scanout implementation separate until a
compatible device reports successful scanned-out frames. If that code is added later, DRM's RMFB ioctl number is
`0xAF`; `0xBB` is CURSOR2.

Use DRM for both runs when evaluating the KMS `SETCRTC` fallback. Hold the display backend and selected presentation
path (`atomic`, `PAGE_FLIP`, or `SETCRTC`) constant; if the selected path differs, the runs do not isolate the candidate
change. Keep the image and guest plug-in hashes the same; the candidate runtime should be the only changed component.
Keep the app, preloaded page, scroll sequence and coordinates, brightness, network state, unplugged charging state,
ambient temperature, and thermal configuration identical. Start each run at comparable case, SoC, and battery
temperatures, and allow the phone to cool back to those temperatures between runs. Do not disable or change thermal
protections. The existing benchmark guard starts `--boot` runs only at 38°C case temperature or cooler and stops runs
above 55°C (40°C before 2026-12-12).

The session config keys `width`, `height`, `hz`, and `display` are accepted by `phone conf set`. For this comparison,
the intended values are `display=drm width=1080 height=2340 hz=120`; apply the same values for baseline and candidate.
For example, the documented command shape is:

```sh
oneios-tool phone --serial SERIAL conf set display=drm width=1080 height=2340 hz=120
oneios-tool phone --serial SERIAL conf show
oneios-tool phone --serial SERIAL sums
oneios-tool phone --serial SERIAL benchmark run out/s24-1080-baseline safari X Y
oneios-tool phone --serial SERIAL log --save out/s24-1080-baseline/xnuhost.log
oneios-tool phone benchmark report out/s24-1080-baseline/xnuhost.log
oneios-tool phone --serial SERIAL benchmark run out/s24-1080-candidate safari X Y
oneios-tool phone --serial SERIAL log --save out/s24-1080-candidate/xnuhost.log
oneios-tool phone benchmark report out/s24-1080-candidate/xnuhost.log
```

Use the same Safari page and coordinates for both active-scroll runs. Record the actual modes and selected paths, not
just the requested config: `xnuhost.log` must report `display: KMS 1440x3120@120` and `display: drm, guest frame
1080x2340 at 120 Hz`. The periodic `display: 10 s: KMS ... by mode set` line identifies the legacy `SETCRTC` path.
`SETCRTC` and `DIRTYFB` have no confirmed flip count, so their `completed` counters are not proof of panel presentations
and the benchmark report cannot establish their FPS. For a presentation-rate A/B, use the same DRM path with flip events
or signalled out-fences in both runs; evaluate the `SETCRTC` centering/scaling fallback separately and do not infer its
FPS from the mode-set counters. The benchmark report excludes partial windows. The panel's 120 Hz mode and the guest's
configured 120 Hz are not by themselves proof of 120 presented frames per second. Compare active-workload frame timing,
CPU traces (`oneios-tool phone cpu --trace 30 --out ...`), GPU/fence timing, and `thermal: 30 s:` SoC, case, and
battery readings across the matched runs.

No benchmark was run for this update: `adb devices -l` listed no connected phone, and the prescribed build host
(`ssh -o BatchMode=yes -o ConnectTimeout=7 akshay@100.76.16.53 exit`) timed out.

## Safari background audio

Use the phone speaker, disconnect AirPlay and Bluetooth, and use the same page and account as on stock iOS. Test owned/unprotected AAC or the included `scripts/phone/safari-audio-control.html` fixture before YouTube Music. The fixture uses a standard media element, makes no network requests and logs play/pause and visibility locally. For YouTube Music use an account and playback mode that support background playback on stock iOS.

Test foreground, Home and Lock separately. Compare timestamps, audibility, WebKit playback state, media assertions and host PCM totals; host frames alone do not prove the audio was audible. Compare case, SoC and battery readings separately. A stopped run or missing measurement is not a pass.
