# Host logs and GPU traces

[CLI reference](../README.md)

Start with `log summary` on the saved host log. Choose detailed views after identifying the failing phase.

- [warmup-select](#warmup-select)
- [log](#log)

## warmup-select

`oneios-tool warmup-select LOG [--window START_NS:END_NS]... [--max-keys N]` reads a local opt-in
`pipeline-trace` log and writes only observed keys with nonzero first-use waits
to standard output. Keys are deduplicated and ordered by accumulated observed
wait, with first observation as the tie-breaker. `--max-keys` defaults to 32
and accepts 1–4096. An empty or unrelated log produces an empty list; it does
not invent keys or select the full journal. Review the output before using it
as `hot.list`. The trace does not infer frame causality from timestamps.

For scene-specific ranking, repeat `--window START_NS:END_NS` for each measured interval
(CLOCK_MONOTONIC nanoseconds, start < end). The entire wait interval must fit in one window;
overlapping windows count an event only once. Without windows the entire log is ranked, including boot.
Window membership alone does not establish that a wait caused a late frame.

Use this only with compatible trace and journal data from the same runtime and
workload: the existence of an entry does not prove a driver-cache hit or a
future performance improvement. See [selective replay](../../../docs/booter.md#opt-in-ikernel-pipeline-warmup).

## log

`oneios-tool log stacks|timeline|summary|diff|gpu|cpu|display|perf|thermal|pen LOG...` reads an xnuhost session log
([todo_rust.md](../todo_rust.md) has each subcommand). No Python original.

`log perf`'s table of the host vCPUs (`perf: cpuN` lines) has a column `host_wait%` since 2026-11-23: the vCPU thread's
wait for a host CPU (schedstat, docs/booter.md 2.6a); empty for an older log. Tested: `cargo test -p oneios-log`
(`synthetic.rs` `report_tables`).

**`log cpu`: the host's side (2026-11-23).** Besides the guest's `oneios-cpu` tables (each report, and by process),
two tables of the host: `host vCPUs by QoS` from xnuhost's `perf: qos:` line (each vCPU per period: `cpu`, `kind`
E or P, `realtime%`, `ui%`, `default%`, `background%` of its wall time in an iOS thread's turn of that class) and `host
clocks` from the thermal bridge's `thermal: N s clocks:` line (each cpufreq policy per period: `policy`, `cpus`,
`busy%`, `mean_mhz`, `top_mhz`, `at_top%`, `under_half%`; a policy with no time counted has `-`). What the lines are:
docs/booter.md 2.6e. A log from before 2026-11-23 has neither: both tables are empty.

**`log summary` (2026-11-22): a session's health on one screen.** Its second line is xnuhost's last `versions:` line
(docs/booter.md 2.9b: the runtime and its commit, the kernel's build id, the staged `kernel.kc`'s SHA-256, the image,
the app's versionCode) with its line number and, when the log holds different ones, how many; a log from before
v0.1.19 says `versions: no line`. A tail of a log has it too (xnuhost writes it again after `stopping:`). Then, for
the log's last boot (`--all`: every boot) it
prints the boot's stages with their time after the boot's start and their line (xnuhost starts, the RAM held, the
kernel, BSD root, launchd loaded and its first line, the first virtio driver up, SpringBoard and backboardd first
seen, backboardd's framebuffer, the first swap, the guest's first frame, guest ready, the first gesture, the end: xnuhost's
last record, or the head line of its last `xnuhost !!` group such as `fatal signal 6 (SIGABRT) on thread ...`; and,
from the OneOS app after 0.5.80, the row `how xnuhost ended` with the inner shell's `exit N` or `killed by signal S
(NAME)`, the one row a SIGKILL leaves, docs/booter.md "Log"; and the row `host short of memory at the end` with the
words of xnuhost's last `memory: the host is short of memory: ...` line when no `memory: the host's shortage is over`
came after it, docs/booter.md 2.2 "The host's pressure"),
then one row per part (start, memory, disks, virtio, tasks, cpu, perf, thermal, display, gpu, input, brightness,
haptics, battery, bluetooth, wifi, audio, camera, encoder (xnuhost's `encoder:`, `decoder:` and, since 2026-11-25, the media worker's `media: 30 s` lines, with the guest's `ONEIOS CODEC:` lines), usb, return, and iOS's own report lines: launchd, memory,
cpu, gpu, display, hid, wifi, iokit): how many lines it wrote, the problems among them (`xnuhost E` lines, and lines
with a word such as `failed`, `dropped`, `none returned`, `died on its own` that is not a zero count), its last line
and its first problem. Then the crashes and kills (panics, `sheng-exc` exceptions, the tasks' fatal traps, tasks
that died on their own, jetsam kills, virtio queues that held chains), the gestures and how many had no guest frame,
and the `xnuhost E` lines with the first one. Which line each part writes: docs/booter.md 2.9b.

For iKernel, `the kernel starts` uses the supervisor's `ikernel: started, pid` line.
The text summary flags the first `ikernel: kernel lock` timeout in the selected window
with the time, source line, lock address and waiting thread ID. It compares the wait
with the whole boot's first frame, including when no frame was logged. A long wait
alone does not establish a deadlock.

For iKernel, the memory row includes `ikernel: jetsam:` messages. Both the summary and report
telemetry count each `shed at memory level` record once. Guest termination requests and processes
cleaned up at session end are excluded. The GPU row includes `gpu-host:` messages and supervisor
errors. The first GPU host out-of-memory error in the selected window has a separate line.
`ikernel: end:` marks the end of the session. When the supervisor reports that the GPU host
exited and triggered the return to One UI, the app and `log summary --json` show the child's
exit status separately from xnuhost's exit code. This applies even if the child exited with code 0.

For native guests, `log summary` lists the first watchdog kill, abort with payload
and breakpoint report in the selected window, with counts and source lines. Only
the watchdog's final SIGKILL and an abort count as deaths in `--json`. A breakpoint
can precede a different exit. The summary reports launchd's nonzero exit separately
when xnuhost exits 4. It labels a guest shutdown clean only after a PID 1 reboot
request, a zero launchd exit and a zero iKernel session exit.

```sh
oneios-tool log summary xnuhost.log                 # the last boot
oneios-tool log summary xnuhost.log --all           # every boot
oneios-tool log summary xnuhost.log --since 4900    # the rows from log second 4900 (the stages stay the whole boot's)
oneios-tool log summary xnuhost.log --since +120    # ... from 120 s after the boot's start
oneios-tool log summary xnuhost.log --last 60       # ... the boot's last 60 s
```

On `out/session-logs/2026-11-22/kbd-debug/xnuhost.log` (4584 lines, 0.09 s; written before the fixes of
docs/booter.md 2.9b, so it shows two of the wrong readings), shortened:

```text
boot 1 of 1 (lines 1-4584), 647.8 s of log
stages:
  xnuhost starts                         +0.0 s  line     19
  RAM held and locked                    +3.8 s  line     96
  the kernel starts                      +4.9 s  line    104
  BSD root mounted                       +6.4 s  line    349
  launchd loaded                         +6.7 s  line    486
  launchd's first line                  +28.9 s  line    555
  the guest's drivers: first up               -  (no line)
  SpringBoard first seen                +40.7 s  line    822
  backboardd first seen                 +47.1 s  line    841
  backboardd opens the framebuffer      +47.1 s  line    841
  the guest's first swap                +51.2 s  line    903
  the guest's first frame               +51.4 s  line    905
  guest ready                          +171.5 s  line   1514
  the first gesture                    +191.0 s  line   1606
  the end                              +647.8 s  (no stop line: the session still ran, or xnuhost was killed)
  NOTE: ready came 120.1 s after the guest's first frame (ready-content-wait: the frames read as black)
parts (lines, problems, the last line, the first problem):
  memory          73        -  +634.3 s memory: fixed RAM: held and locked; prefaulted 5632 of 5632 MiB, ...
  display         57       12  +644.4 s display: 10 s: 153 frames copied by the helper from guest RAM ...
                      +10.9 s  first: display: 10 s: 0 frames copied by the helper ... (line 494)
  gpu            188 28 (28 E)  +646.0 s gpu: 10 s level: frames 171, at the top 171; ...
                      +48.4 s  first: drm2kgsl: DRM2KGSL_PWR_CONSTRAINT: queues that ask (line 863)
  ...
crashes and kills: 0 panic(s), 0 exception(s) (sheng-exc), 0 fatal trap line(s) of tasks, 0 task(s) died on their
  own, 4 jetsam kill(s); 0 virtio queue(s) held chains
gestures: 66, 66 with no guest frame after the touch-down (xnuhost's word)
`xnuhost E` lines: 28; the first at +48.4 s (line 863): drm2kgsl: DRM2KGSL_PWR_CONSTRAINT: queues that ask
```

The `NOTE`, the 66 of 66 gestures and the 28 `E` lines are the three wrong readings fixed on 2026-11-22 (direct
frames read as black, direct frames not seen by the touch measure, drm2kgsl's facts at the error level). The
display's 12 problems are real: `N not answered within 100 ms` by the display helper. On
`gpu-debug/xnuhost-1795133100.log` (7040 lines, a session that ended with `exit 0`) the end is `+922.4 s line 7040
exit 0`, and the problems are the helper's `socket is gone` at the stop, 3 fatal trap lines of tasks and 22 touch
events dropped in the guest's HID queue. Tested: `tests/synthetic.rs` `summary_of_a_boot` (two boots, the stages,
the parts' counts and first problems, `--all`, `--since` both ways, `--last`, a refused `--since`) and the unit test
`problems_and_zero_counts` (`0 failed`, `refused 0 calls`, `timed out 0`, `-no_slto_panic` are not problems).

`log timeline` has the same new milestones since 2026-11-22: the RAM held, the guest's first frame, the first virtio
driver up, `return:` lines, tasks that died on their own, virtio queues that held chains or set FAILED, and input that
was dropped.

`oneios-tool log pen LOG [--json | --csv]` (spen, 2026-11-22; `crates/oneios-log/src/reports.rs` `pen`): the S Pen's
path through one session log (`docs/hardware.md` 7f). Four tables: the stages in order, each with its count, its first
line's time, line number and text, or `missing:` and the likely reason (host: device found, guest device, pen IC woken;
guest: transport, HID device, event driver, published, backboardd; host: first event, in range; guest: frames, queue);
the lines that end the path early (`pen: none found`, `pen=off`, `events dropped`, the guest's `oneios-pen=1, but ...`
and `not published`); one row per `pen: in range` line (ms, frames, hovering, touching, strokes, the most pressure, the
hover height, tilt, side-button presses, unchanged, coalesced, hovering under a pixel, sent; a field the line does not
have, as before 2026-11-22, is `-`); and the guest's counts (pen frames, HID reports, sent, stylus events given the
pencil's angles, of a layout not known, queued, dropped). The notes say whether the stylus wrapper is on the pen's
event driver (by the frames line, not by the publish line's `edge wrapper N`) and where iOS's own side is
(`oneios-tool ioslog ... --grep 'pencil digitizer'`). Tested: `pen_report` in `tests/synthetic.rs` (the PC boot's line
formats, a session without the pen, a host that found none) and the malformed-lines test; run on the phone sessions of
2026-11-22 (`kbd-debug/live2.log`: every host and guest stage up to backboardd, no event yet).

`oneios-tool log mem LOG [--json | --csv]` (`crates/oneios-log/src/mem.rs`): reports guest RAM over time from
`oneios-mem`, `oneios-wired`, `oneios-gpu-clients`, and per-process Metal `GM`/`GH`/`GK`/`GO`/`GP` rows, and notes the
sample with the lowest memorystatus available RAM and its top holders.

`oneios-tool log panic LOG [--kc PATH] [--kernel PATH]` prints the log's kernel panics named through `sym kernel`
("sym kernel" above), and `log stacks` ends with the same part when the log has a panic (`--no-sym` leaves it
out). Without a collection (none given, none under `out/kernel`) the addresses are listed unnamed, with the reason.

**`log redact` (2026-12-09; `crates/oneios-log/src/redact.rs`): a log bundle made safe for a public GitHub issue.**

```sh
oneios-tool log redact out/session-logs/2026-12-08/kbd-debug          # the redacted tree in ./redacted
oneios-tool log redact xnuhost.log ioslog.txt --out redacted --check  # files or folders; --check rescans
```

Every known identifier becomes a stable placeholder — the first IMEI seen `[imei:1]`, a different one `[imei:2]`,
the same value always the same token, so a redacted bundle stays cross-referenceable: IMEI and IMEISV (15/16 digits,
Luhn-checked through `runtime/switches`' `luhn_digit`), ICCID (19 or 20 digits, Luhn-checked), MAC (`:` or `-`
separated, or bare 12 hex; the same address in two shapes is one token), UDID (40 hex word-bounded, and the
`8hex-16hex` form udid-version 2 gives), ECID, email, public IPv4 (private 10/8, 172.16/12, 192.168/16, loopback
127/8, link-local 169.254/16, 0.0.0.0 and 255.255.255.255 are kept — they help debugging), E.164 phone numbers
(`+` and 7-15 digits), and any value a known identity key introduces on the same line (`SerialNumber:`,
`IOPlatformSerialNumber`, `serial`/`serial-number`/`identity-serial`, `MLB`/`MainLogicBoard`/`identity-mlb`, `IMEI`,
`IMEISV`, `MEID`, `IMSI`, `ICCID`, `PhoneNumber`/`MyNumber`, `ecid`/`UniqueChipID`/`identity-ecid`,
`UDID`/`UniqueDeviceID`, `WiFiAddress`/`BluetoothAddress`; `:`/`=`/space separated, quotes tolerated; ordinary words
such as `unknown` or `n/a` after a key are kept). A standalone 16-hex token is NOT redacted unless a key introduces
it (an ECID with no key is any hex word). Folders are walked in place; `.log`, `.txt` and extensionless files are
redacted, anything else (binary — NUL in the first 8 KiB —, other extensions, not UTF-8) is copied verbatim and
named in the folder's `redaction-manifest.txt`, which holds counts per file and in total, never values. `--check`
rescans everything it wrote (the kept text files too: a `.json` with a serial fails the check) and exits non-zero
with `file:line` for anything that survived. Nothing is redacted inside a token an earlier pass wrote. The
redaction is pattern- and context-based: it covers the standard identifiers above but is not a cryptographic
guarantee — read the manifest and grep the output before attaching it anywhere public. Tested: the 12 unit tests of
`redact.rs` (Luhn right and wrong, IMEISV mapped to its IMEI's token, the context serial stable across files and
kinds, both MAC shapes, private IPs kept and public redacted, email, E.164, 40-hex UDIDs redacted whatever they
are, ECID only with a key, `--check` clean on redacted output and hitting unredacted lines with line numbers,
manifest counts, the directory walk with relative paths and the binary kept verbatim, no token re-redacted); a
synthetic bundle smoke run (`--check` clean, exit 0; and an identifier planted in a kept-as-is `.json` failing the
check with its file:line). Not run on a real pulled bundle yet.

**`log bundle` (2026-12-09; `crates/oneios-log/src/bundle.rs`): one step from a stage to a bug-report zip.**

Both diagnostic reports and opt-in session metrics derive iKernel FPS from panel flips when present.
Thermal charts include native pressure-transition temperatures alongside periodic readings.

```sh
oneios-tool log bundle --stage /data/local/tmp/oneios --out oneios-logs.zip   # on the phone (or a pulled copy)
oneios-tool log bundle --include switch,xnuhost --report draft.md             # fewer logs, a report draft inside
```

The engine serve's `log-bundle` request runs (above, "The commands"): what the OneOS app calls instead of reading
every stage log through the root script one chunk at a time. It collects the stage's logs — default: the session's
log, the five newest `logs/xnuhost-<epoch>.log`, the `logs/update-*.log`, ioslog, switch, return, display, the
watchdog feeder, usb; `--include` takes `log-list`'s ids (and `feeder` for the watchdog feeder, `session` for the
session's log) — redacts them with one engine (`log redact`'s, so the same original is the same token across the
whole bundle), runs the redact `--check` over every member before it is packed (a survivor fails the bundle), and
writes one zip: one file per log under its usual name (`xnuhost-session.log`, `xnuhost-<epoch>.log`, `switch.log`,
`return.outcome`, ...), `report.md` when a report draft was given (cut at 32 KiB on a character boundary),
`redaction-manifest.txt` (counts per log and in total, never values) and `summary.txt` (the per-log byte counts
and the session log's `log summary` health, computed from the redacted text). `--max-bytes` sets a source
byte limit for private exports and refuses instead of truncating. Omit it or pass 0 to leave private
exports uncapped. Missing logs are listed in the result. The zip is the crate's own writer
(deflate members through `flate2`, UTF-8 names, unix 0644) — GitHub and the app open it without help. The name
table of the stage's logs moved to `oneios-common::logs` for this (2026-12-09): one list for `phone log`,
`log-list`, `log-summary`, `log redact` and `log bundle`. Tested: the 8 unit tests of `bundle.rs` (the zip
round-tripped member by member with CRC checks, the default id set and the missing ones, `session`/`feeder`
aliases, redact off keeps the identifiers and the check is clean with it on, the report cut at 32 KiB, the
over-cap refusal, the name-collision refusal, the DOS-time clamp) and serve's
`the_log_bundle_collects_redacts_and_packs` (the `b64` rows reassemble to the zip, the SHA-256 matches, the
redaction counts, a refusal at `max_bytes: 10`); a CLI smoke run on a synthetic stage opened with the system
`unzip`, identifiers gone, manifest and summary in place. The zip has not been through the app's reader yet.

Tracker submissions use the same `log-bundle` request with all four challenge fields. They preserve all
selected log text except identifier redaction, and use lossless DEFLATE. The combined source logs are bounded at 256 MiB. The unpacked redacted ZIP, including the report, manifest
and summary, has the same 256 MiB scan limit. The compressed ZIP may be up to 100,000,000 bytes.
A positive `max_bytes` below this limit caps the ZIP. An omitted or zero `max_bytes` uses the tracker limit. Unredactable logs are rejected explicitly rather than omitted. The redactor covers
the tracker's 40-hex and Luhn digit checks even
when a value touches letters or underscores, and redacts the report draft before packing.
For explicit sharing choices, use `history_scope: "latest"` for the current session and its live diagnostics,
or `history_scope: "all"` for all retained xnuhost logs within the limits. An
explicit `include` list can select several archives by their `logs/xnuhost-<epoch>.log` names.
Add `xnuhost` only to include the latest runtime log. An empty list is rejected to prevent
accidental collection of default logs. Each session in a redacted ZIP gets a `summary.txt` entry with its
recorded runtime version and safe performance switches. Older logs only show switches they already
recorded; no current settings are substituted. `include_metrics: false` excludes structured telemetry and
the current config; the diagnostics still include their own startup settings and original timing and
temperature lines. Stray NUL bytes in a text log (a C string's padding printed as is, a tail zero-filled after a
crash) are dropped before redaction and counted in `redaction-manifest.txt` (`NAME: N NUL byte(s) dropped`); until
2026-12-12 any NUL made the log binary, and the 14 NULs xnuhost printed after the S24 Ultra's sensor names made every
tracker upload fail with `xnuhost-session.log cannot be safely redacted as a distinct UTF-8 log`. A member that is
not UTF-8 even without its NULs is binary: omitted whenever redaction is requested, including for local file
sharing, and a tracker upload is refused with the reason (`is not UTF-8 text` or `is selected twice`).

Each metrics series includes up to 300 points, sampled across the recorded readings with both endpoints
retained. Aggregates use all eligible readings. The tracker receives elapsed seconds in `duration_s` and
in each sample's `t`. The series use the following fields.

| Object | Aggregates | Sample fields |
|---|---|---|
| `fps` | `avg`, `min`, `max` | `t`, `v` (display flushes per second) |
| `temp` | `soc_avg_c`, `soc_max_c`, `case_max_c`, `battery_max_c` | `t`, optional `soc`, `case`, `bat` (°C) |
| `battery` | `discharge_avg_ma`, `discharge_peak_ma` | `t`, `ma` (signed mA) |

Unavailable aggregates are null. `faults` contains counts for `panics`, `kernel_faults`,
`host_faults`, `host_call_faults`, `host_thread_faults`, `jetsam`, and `crashes`.
`host_faults` is the sum of the two host fault counts. Performance-only reports also include
the recorded `runtime_version`. The attestation binds the exact `metrics_json` string, which may be up to 64 KiB. Diagnostic metrics
also carry `temp.peak_level`, `battery.samples[].state` (with nullable `ma`),
`faults.exit_reason`, `faults.first_panic`, `worked` (subsystem names), `failed` (objects with `part` and
`detail`), and `config` (redacted setting lines where available).

```sh
ONEIOS_LOG_DIR=<folder with *.log> tools/oneios-tool/tests/log/run.sh
```

Result on Linux x86_64 (2026-11-12), on the two stand-in logs of `make-log.py` (above): 33 commands, all status 0, no
panic, two runs of each equal; 1 s in all. `stacks` finds each log's slide from its addresses (`0xedb4000`: 5173 of
5173 distinct addresses follow a call) and names every frame through the `sym` index. The stand-in logs hold thread
lines and one crash only, so the tables (`gpu`, `cpu`, `display`, `perf`) and `timeline` had almost nothing to read:
their test on real lines is the Mac's run of the first round (67 commands on four real session logs, all status 0)
and the 7 unit tests on synthetic log text.

Before replacing a staged kernel, run `oneios-tool phone pull-kernel NEW_DIR` in One UI to save
both kernel rollback files and verify them against the staged manifest.
