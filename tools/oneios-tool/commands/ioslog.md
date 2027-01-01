# Analyze iOS logs

[CLI reference](../README.md)

Read a saved log with `ioslog`. For an active guest use `phone ioslog`. Keep personal data out of public reports.

- [ioslog: iOS's unified log from the phone's Data store](#ioslog-ioss-unified-log-from-the-phones-data-store)
- [health: the counts that tell lag and heat apart](#health-the-counts-that-tell-lag-and-heat-apart)
- [keyboard: the keyboard's path in one boot](#keyboard-the-keyboards-path-in-one-boot)
- [haptics: the path of a haptic in one boot](#haptics-the-path-of-a-haptic-in-one-boot)
- [The comparison](#the-comparison)
- [The APFS reader](#the-apfs-reader)

## ioslog: iOS's unified log from the phone's Data store

For a live iKernel takeover, use the [native log pull](../../../docs/port-handoff/native-pull-log.md)
before returning to One UI. The hosted `data.img` can contain a different session. Choose a fresh
private directory. In this example `MAIN` points to a matching local cache beside its subcaches.

```sh
umask 077
MAIN=out/dsc-24B156/dyld_shared_cache_arm64e
oneios-tool phone pull-log out/native-capture --native --dyld-cache "$MAIN" --keep
oneios-tool ioslog show out/native-capture/native --boot last --dyld-cache "$MAIN" \
  --proc SpringBoard -o out/native-capture/springboard.txt
```

`--native` checks the live session PID and streams Persist and Special traces newer than
`session/xnuhost.pid` plus timesync and string tables. It rejects `--live` and explicit `--boot`.
The host decodes the last boot into `ioslog.txt` and writes `ioslog-health.txt`, `ioslog-keyboard.txt`
and `ioslog-haptics.txt`. All four files are private (0600). `--keep` retains the complete
transfer under `native/db/`, even on a decode error, for the second command. An empty capture
can mean logd has yet to flush. No fallback reads another session.

After a crash or return to One UI, use `phone pull-log DIR --native --stopped`
before the next switch. The recorded PID must have exited and the matching native
session log must still contain its exit record. The same cache and archive options apply.

On a flashed standalone iKernel GSI, `oneios-tool phone pull-log out/private/gsi-boot --keep`
selects native traces automatically for the latest boot. Use a new directory each time.
When `oneios_treble` is stopped the reader checks the PID in `logs/xnuhost.log` and the
exit in `logs/treble-init.log`. Explicit `--native` still requests a live session unless
paired with `--stopped`. A missing trace after an early failure does not trigger a fallback
to an old hosted store.

`--dyld-cache MAIN` is optional for `phone pull-log --native` and `ioslog show`. It fills a missing
`uuidtext/dsc` table in memory for the corresponding UUID. Existing tables win. Without a matching
cache some formats can remain unresolved. Short catalog persona names such as `mobile` are expanded
on the decoder's private copy. The archive and local Apple cache files stay unchanged.

`ioslog` also reads iOS's own log from a copy of the Data store (`data.img`) without mounting it, on Linux and macOS alike, and
writes it as text, CSV or JSON lines. It replaces these manual steps (macOS only): attach the image with `hdiutil`,
mount the Data volume, copy `db/diagnostics/{Persist,Special,Signpost,HighVolume,timesync}` and `db/uuidtext/*` into a
`.logarchive`, run `unifiedlog_iterator -m log-archive -i ARCHIVE -f csv -o OUT`.

```sh
oneios-tool ioslog show SOURCE [--dyld-cache MAIN] [-f text|csv|jsonl] [-o OUT] [filters] [--sort] [--library-times]
oneios-tool ioslog boots SOURCE                       # the boots: UUID, start, first and last entry, entries
oneios-tool ioslog checks SOURCE [--boot last|all|UUID] [--examples N]
oneios-tool ioslog health [SOURCE] [--boot last|all|UUID] [--top N] [--detail] [--examples N] [-o FILE] [--stage DIR]
                                                      # hangs, watchdog kills, XPC timeouts, jetsam kills, crashes, stuck
                                                      # idle demotions, encode failures, VirtualAudio's start: one line per kind ("health" below)
oneios-tool ioslog keyboard [SOURCE] [the same options as health]
                                                      # the keyboard's path: key taps by app, hangs, asset locks and
                                                      # queries, language models, keyboard layouts ("keyboard" below)
oneios-tool ioslog haptics [SOURCE] [the same options as health]
                                                      # the path of a haptic, step by step: feedbacks asked, the engine,
                                                      # the server, the Actuator's chain, level and device ("haptics" below)
oneios-tool ioslog appleid [SOURCE...] [--json] [--detail] [-o FILE] [--boot last|all|UUID] [--stage DIR]
                                                      # where an Apple ID sign-in or verification stopped: the steps in
                                                      # order, every error's code chain and meaning, the kernel's
                                                      # `ikernel: appleid:` lines; SOURCEs read together ("appleid" below)
oneios-tool ioslog save SOURCE NAME.logarchive        # the copy the manual steps made, for other tools
# every subcommand: [--volume N|NAME] [--block0 | --checkpoint XID] [--apfs own|fuse|auto] [-v]
```

- `SOURCE`: a raw image of the Data store; or a `.logarchive` folder; or a folder that holds `db/diagnostics` and
  `db/uuidtext` (a mounted Data volume; also `private/var/db/...`, `var/db/...`, or `diagnostics` + `uuidtext`).
- The image: every volume of the container is tried in order and the first that holds `db/diagnostics` is read (the
  phone's Data volume is the third, named `Data`, with no role). `--volume 2` or `--volume Data` names one: a
  volume's number is its place in the container superblock's list (`nx_fs_oid`), as apfs-fuse's `vol=N` counts,
  and a place may be empty (the Data store iOS made on the PC has one volume, `Data`, in place 2). The
  container is read at its **newest checkpoint that passes the checks**, not as block 0 has it: block 0 holds the
  state of the last clean unmount only, every session ends with the kernel killed, and the newest checkpoint may
  be cut off in the middle of a write ("The APFS reader": the checks, the fall back to an older checkpoint).
  **Every command says on stderr which transaction it read**, how many newer checkpoints it skipped and why:
  `data.img: volume 2 (Data) is read at checkpoint xid 198 (superblock at block 20, volume superblock xid 198): the
  newest of 95; block 0 has xid 14; 1746 tree nodes checked`. `--checkpoint XID` reads that checkpoint (if it
  passes), `--block0` block 0's state (if what it names is still there); `oneios-tool image apfs-checkpoints
  data.img` lists every checkpoint with what passes and what is refused at it.
- Filters of `show` (all optional, combined with "and"): `--boot last|UUID-start`, `--since T`, `--until T`
  (`2026-11-12T14:12:00Z` or `"2026-11-12 14:12:00"`; the guest's clock, UTC), `--proc NAME` (the last part of the
  process path; repeatable), `--pid N`, `--subsystem PREFIX`, `--category NAME`, `--type error,fault,...` (the CSV's
  "Log Type", lower case), `--grep REGEX` (on the message). The cheap fields are tested first; a message is
  formatted only for `--grep` and for entries that are written.
- `--boot last`: the boot whose start is the newest in logd's time records (`timesync`); without such records, the
  last boot by its entries.
- Output: `csv` and `jsonl` are `unifiedlog_iterator`'s, field for field; `text` is one entry per line,
  `TIME PROCESS[PID] TYPE [SUBSYSTEM:CATEGORY] MESSAGE` (a message may hold line ends). Entries come in the
  decoder's order (file by file); `--sort` writes them by time and keeps the selected entries in memory.
  An existing output file is replaced (`unifiedlog_iterator` appends).
- `checks` counts, for one boot, the lines of the known problems, with the first and last time and a few examples:
  touch paths (`MAX_PATH_COUNT`), UISensor modes (`digitizerEnabled`, `pocketTouchesExpected`), backlight
  (`VMBLControl`, `No container for handle Display`), crashes and "Too many corpses", launch constraint violations,
  jetsam kills, watchdogs (`Extension is hanging on launch`, `0x8BADF00D`), audio (`configure_thread_for_realtime`,
  `timed out after 3.000s`), heic (`CMPhotoCompressionSessionAddImage`, `codec: 'hvc1'`, `Content load failed`: CMPhoto
  has no HEVC encoder, chronod's widget snapshots are white; expected 0 with the codec
  archive and `encoder=auto`, not yet seen on the phone, 2026-11-22). **The patterns are the texts the project's
  notes quote; they were written without the phone's log at hand.** A count of 0 means the text is not in the log.
- The guest's clock was about a day behind the host's in the 2026-11-12 sessions, so the log's dates are too.
- **Times on the phone's counter (fixed 2026-11-22).** The decoder library turns a boot's ticks into nanoseconds only for
  the timebase 125/3 (Apple's 24 MHz counter) and takes every other one as 1/1. The phone's counter runs at 19.2 MHz
  (timebase 625/12, 52.08 ns a tick), so before the fix each time was 52 times too near the time record before it: the
  2026-11-22 boot of 47.6 min read as 55 s, and the kernel's 10 s `oneios-cpu` lines were 0.19 s apart. Every command
  (`show`, `boots`, `checks`, `health`, `keyboard`, the `--since`/`--until` filters) now scales each time from the
  record the library placed it by (`Clock` in `src/lib.rs`; a boot of 125/3 or 1/1 is left as it is). Checked on that
  session's store: backboardd's AttentionAwareness lines carry its own clock (seconds since boot), and three gaps of it
  (121.75 s, 120.15 s, 217.14 s) are now the gaps of the entries' times to 1 ms; the `oneios-cpu` lines are 10.0 s
  apart. One case is not undone exactly [I]: an entry the library placed from the boot's start (a chunk with no base
  time) before the first record. `show --library-times` writes the library's own times, as `unifiedlog_iterator` does
  (its CSV of that store, `--proc wifid`, is byte for byte the old tool's); `tests/ioslog/compare.sh` and `debug
  ioslog-filters` use it. Test: `cargo test -p oneios-ioslog guest_clock` (the library's own resolver, a 19.2 MHz boot
  with three records, a 125/3 and a 1/1 boot).
- For hosted XNU, `oneios-tool phone pull-log DIR` runs `ioslog show` on the phone and pulls only the
  gzipped text. The host writes the health, keyboard and haptics reports.
- Copying `data.img` from the phone is `oneios-tool phone pull-data OUT [--ioslog]` ("phone" below). Not there: an
  `Info.plist` in the saved archive (Apple's `log show --archive` wants one; Mandiant's tool does not).

### health: the counts that tell lag and heat apart

`ioslog health` (2026-11-15, the owner's request: every session shows the same lasting numbers) counts, for one
boot, the lines of iOS's own log that say that a main thread hung, a process was killed or a call timed out. One
line per kind: its count; for hangs the total seconds, the longest and how many were over 1 s; the top processes;
and, where the lines name something, those names.

```sh
oneios-tool ioslog health data.img                         # the last boot of a copy of the Data store
oneios-tool ioslog health data.img --detail                # under each kind: its texts, every process, examples
oneios-tool ioslog health data.img -o ioslog-health.txt    # the lines on stdout, the report with details in the file
oneios-tool ioslog health ioslog.txt                       # a text file that `ioslog show ... -o` wrote: every entry of it
oneios-tool ioslog health                                  # on the phone itself, as root: the staged data/data.img
```

Its output for the tests' log (`tests/ioslog/health.txt`, **written by hand, not a session**):

```
tests/ioslog/health.txt: the entries of a text file (ioslog show's), 42 entries, from 2026-11-15 09:00:00.000000Z to 2026-11-15 09:10:00.000000Z (600 s)
hangs              8  109.7 s in all, longest 61.27 s (Preferences), 5 over 1 s; Preferences 4 (64.9 s, longest 61.27 s, 2 over 1 s), SpringBoard 2 (40.1 s, longest 39.34 s, 1 over 1 s), MobileSafari 2 (4.8 s, longest 3.50 s, 2 over 1 s)
watchdog           5  chronod 3, SpringBoard 1, backboardd 1; named: com.example.clock.widget 2, com.example.weather.widget 2
xpc-timeouts       4  SpringBoard 3, Preferences 1; services: com.example.photos.service 2, com.example.settings.service 1
jetsam             4  MobileSafari 2, Preferences 1, nfcd 1
crashes            3  chronod 2, Preferences 1
stuck-idle         3  profiled 2, coreauthd 1
encode-fail        3  chronod 2, SpringBoard 1; errors: kCMBaseObjectError_UnsupportedOperation [-12782] 2, -16993 1
audio              6  started 0, webcam 1, failed at 1, failed 1, status 1, not ready 2; audiomxd 6; failures: RoutingSettings_N71.cpp:1196 1, webcamRecordingDSPList && "Need valid DSPConfig for webcam recording" 1
```

- **The head:** the source (for an image with its volume, as the other commands name it), the boot (`boot UUID`,
  `all boots`, or the entries of a text file), the entries read, the first and the last entry's time and the seconds
  between them.
- **A kind's line:** `NAME COUNT`, then, separated by `; `: for a kind whose lines carry seconds `T s in all, longest
  L s (PROCESS), N over 1 s`; the processes, the largest count first (`NAME COUNT`; for hangs `NAME COUNT (T s,
  longest L s, N over 1 s)`; beyond `--top N`, default 5: `and N more with COUNT`); and for a kind filed by the
  process that logged the line, when its lines name something: `named:`, `services:` or `errors:` and those names.
  A kind whose texts are steps of one thing (`audio`) gives each text's count first (`started 0, webcam 1, ...`), so
  that a step that never came shows as 0. A kind with no line is `NAME 0` (with those counts for such a kind). The lines are not indented;
  everything else below the head is.
- **`--detail`** adds, indented under each kind: `counts:` what the kind means; `first T, last T`; `texts:` each
  text's count (for a kind of several texts filed by the logger also who logged it: `extension 3 (chronod 3)`);
  `by process:` every process; the names; `logged by:` for the kernel's kinds; and `e.g.` example lines
  (`--examples N`, default 3). **`-o FILE`** writes the report with the details to FILE, whatever stdout shows.
- **A count is a number of log lines, not of events.** One event may be logged more than once: RunningBoard's exit
  status of one process is logged by every process that watches it (in the PC boot's log SpringBoard has one exit
  twice, as `Firing exit handlers for PID` and as `[osservice<NAME>:PID] Process exited`). So compare a count with
  the same count of another session, and read `texts:` for each text apart. A count is what `ioslog show SOURCE
  --boot last --proc NAME --grep TEXT | grep -c TEXT` gives for that process and text.
- **`--boot`**: `last` (default), `all`, or the start of a UUID, as `checks`. A text file names no boots: all of
  its entries are counted (`--boot UUID` is refused: choose the boot with `ioslog show --boot` when writing it).
- **SOURCE** is what every `ioslog` command takes, or a text file of `ioslog show` (`-f text`; a file whose first
  line is an entry). In the text form `[SUBSYSTEM:CATEGORY]` is taken off before the message is matched (a message
  that itself starts with `[word:word] `, in an entry without a subsystem, loses that start: the text cannot tell
  the two apart), and the times are the text's, cut to the microsecond. On the PC boot's Data store the report from
  the image and the one from `ioslog show`'s text of it are the same below the head (97,417 entries each).
- **Without SOURCE** (the form for the phone itself; the tool builds for Android arm64, "For the phone itself"
  above): `STAGE/data/data.img`, with `--stage DIR` (default `/data/local/tmp/oneios`). It only reads. Beside an
  open session (`STAGE/session/xnuhost.pid` names a running xnuhost) it says on stderr that the store is being
  written: what is counted is the newest checkpoint that passes the reader's checks, and what iOS logged last may
  not be in it yet. **Not run on the phone yet** (`ioslog boots` and `show` were, 3.1 s and 4.0 s; `health` is
  one more pass of the same decoder). With `health` in it the tool builds for `aarch64-linux-android` on Linux
  x86_64 (2026-11-15: NDK 28.2, API 30, the command above with `linux-x86_64`; a PIE for `/system/bin/linker64`,
  13.9 MB stripped); this box has no Android to run it on.

The kinds are one table, `KINDS` in `crates/oneios-ioslog/src/health.rs`:

| Kind | Texts (regular expressions on the message; a line counts once per kind, under the first that matches) | Filed by | Also |
|---|---|---|---|
| `hangs` | `Hang detected: N s` (HangTracer, `[com.apple.hangtracer:]`; `0.52s` and `0.52 s`) | the process that logged the line: the one that hung | total seconds, the longest and who, how many over 1 s (1.00 s is not over) |
| `watchdog` | `RBSProcessExitStatus\| domain:watchdog` (`exit status`), `Extension process termination watchdogged` (`extension`), `watchdog fired` in any case (`fired`) | the process that logged the line | `named:` RunningBoard's name of the process at the line's start (`[xpcservice<NAME(...)>:PID]`), else the first reverse-DNS name in the line |
| `xpc-timeouts` | `Initial XPC call to server timed out` (`initial call`), `Default XPC timeout` (`default`), `XPC timeout` (`timeout`) | the process that logged the line: the client | `services:` the first reverse-DNS name in the line |
| `jetsam` | `memorystatus: killing_idle_process` (`idle exit`: a clean daemon ended while idle), `memorystatus: killing` (`kill`: every other reason) | the process the line names (`pid N [NAME]`, `process N [NAME]`) | |
| `crashes` | the kernel's `NAME[PID] Corpse allowed N of 5` (`corpse`), `NAME[PID] Corpse failure, too many` (`too many corpses`) | the process the line names | |
| `stuck-idle` | `timed out stuck process` (`memorystatus_perform_idle_demotion() timed out stuck process PID [NAME], moving to idle band`) | the process the line names | |
| `encode-fail` | `CMPhotoCompressionSessionAddImage ... err =` | the process that logged the line | `errors:` what follows `err =`: a name of up to three words with its number (`kCMBaseObjectError_UnsupportedOperation [-12782]`, `unknown error [-12900]`), else one word (`-16993`). Until 2026-11-22 a name of more words was cut to its first (`unknown`) |
| `audio` | VirtualAudio's start in audiomxd (2026-11-23: no sound, volume or haptics in the v0.1.16 boot): `Ending Deferred Initialization` (`started`; 0: VirtualAudio never started), `Creating subport config for webcam recording` (`webcam`: made only when AVFCapture's AVGestalt answers its webcam key, `docs/hardware.md` 7), `FILE:LINE  PRECONDITION FAILURE` (`failed at`), `Precondition failure: TEXT` (`failed`), `VA Init Status: N` with N not 0 (`status`), `VirtualAudio PlugIn is not initialized yet` (`not ready`: each call refused after a failed start) | the process that logged the line (audiomxd) | `failures:` the file and line of a failed precondition and its text; the line gives each text's count (`texts_in_line`) |
| `sensors` | whether iOS uses the motion and light sensors (2026-12-06, `docs/hardware.md` 7i): `No accelerometer; not detecting orientation!` (`no accelerometer`: CoreMotion knows no platform, so no rotation; Boot 15e had 4 before `/product product-id`), `no deviceMotion available on this device` (`no deviceMotion`), `Orientation blocking: timeout exceeded!` (`orientation timeout`), `[CLIoHidInterface] Service ref with usage pair {P, U}` (`hid services`: a sensor service CoreMotion found), `trusted Lux` (`lux`: a light reading CoreBrightness took), `[BRT update: ALS]: Begin ramp` (`ramps`: auto-brightness moved the backlight) | the process that logged the line | `usage pairs:` the services found (`{65280, 3}` accelerometer, `{65280, 9}` gyroscope, `{32, 138}` orientation, `{65280, 8}` proximity); the line gives each text's count |

**To add a kind, add a row** (name, what it means, the texts, `By::Logger` or `By::Named`, what the names are, the
expressions that find a name, the "over" limit, whether the line gives each text's count) and its lines to `tests/ioslog/health.txt` with their numbers in
`health_tests.rs`: the counter, the report, `cycle` and `summary.md` take the table as it is. A text may hold the
named groups `s` (a number of seconds: the kind then gets a total, a longest and an "over" count) and `who` (the
process, extension or service the line names).

Where the texts are from, and what is a guess:
- **Seen in a real log** (the Data store that iOS wrote on the PC, read on this Linux box): the `stuck-idle` line,
  the kernel's `Corpse allowed` line, RunningBoard's `[osservice<com.apple.chronod>:87] Process exited:
  <RBSProcessExitContext| specific, status:<RBSProcessExitStatus| domain:signal(2) code:SIGABRT(6)>>`. That log (one
  boot, 192 s, 97,417 entries): hangs 0, watchdog 0, xpc-timeouts 0, jetsam 0, crashes 1 (chronod), stuck-idle 26
  (24 processes), encode-fail 0; `grep -c` on `ioslog show`'s text gives the same 26 and 1.
- **The owner's quotes from the phone's log** (2026-11-15; the log is on the Mac): the hang text, the three
  watchdog texts, the three XPC texts, the CMPhoto text. `docs/hardware.md` 7g quotes the CMPhoto line whole
  (session 8644ae9, chronod, 58 times): `writeImageAtIndex: *** CMPhotoCompressionSessionAddImage: err =
  kCMBaseObjectError_UnsupportedOperation [-N] (codec: 'hvc1')`.
- **Guesses**, written without those lines at hand: where a watchdog or an XPC timeout line names its extension or
  service (`named:` and `services:` may be empty, or name something else in the line: the per-process counts do
  not depend on it); the forms of the jetsam line (XNU's source: `killing_idle_process pid N [NAME]`,
  `killing_specific_process`, `killing_top_process`, `killing process N [NAME]`; no jetsam kill is in the PC
  log). Crashes are the kernel's corpse lines only, so that a crash counts once (ReportCrash's and launchd's
  lines of the same crash are not counted; a crash without a corpse is not counted).

Where it runs by itself: `cycle`'s `collect` step and `phone pull-data --ioslog` write the report with its details
to **`ioslog-health.txt`** (the session's folder, or beside the copy) and print the head and the kinds' lines;
`summary.md` has them too ("cycle" and "phone" below). For another caller (the app's `serve`, branch
`tool-app-progress`): `health` is a plain subcommand, and `oneios_ioslog::health` is public (`read` gives a
`Report` with each kind's `Count`: the tallies by logger and by name; `write` is what `cycle` calls; `summary_of`
takes the kinds' lines out of a saved report). It has no progress or `serve` code of its own.

Tested (Linux x86_64, 2026-11-15): `cargo test -p oneios-ioslog` 11 tests (7 new in `health_tests.rs`: the table,
the hand-written log's counts per kind, process, name and text, the lines byte for byte, a log with nothing in it,
the text form's parsing, the sources and the stage form, the command line), `cargo test -p oneios-tool --test
ioslog_health` 1 test (the binary: stdout, `--detail`, `-o`, `--top`, `--examples 0`, the form without SOURCE, the
exit statuses 0, 1 and 2); `cargo test --release` for the whole workspace: 142 tests pass, 0 fail (these 8 are
new). The stand-in suites, `tests/phone/modes.sh` (with origin/main at `fb4ec88` merged in):
`host` and `stand-in` mode each **phone 232** checks (222 before), **app 103**, **cycle 122** (117 before), all
ok, no stand-in session left. The ten new phone checks: `pull-data --ioslog` on the stand-in's `data.img`, which
is no APFS store (it ends at `ioslog boots`, the copy stays, no `ioslog-health.txt`); `ioslog health` without
SOURCE (the stage's own `data.img` is the one read; a stage without a store is refused by name; on a stage whose
`data.img` is the hand-written log: the head and nine lines (seven before `audio`, 2026-11-23; eight before `sensors`, 2026-12-06), the counts per kind and process, nothing on stderr;
`--top 1 -o FILE`); beside a stand-in session (it reads, and says on stderr that the store is being written; a pid
file of a process that is gone is no session). The five new cycle checks: `cycle --only collect` in a folder that
holds the hand-written log as `ioslog.txt` (the head and seven lines printed; `ioslog-health.txt` with the
details; `summary.md`'s section with the seven lines and without the details), in a folder with neither a store
nor a log (one line that says so, status 0), and in the folder of the failed `--pull-data` case, whose `data.img`
is no APFS store (`collect: ioslog health: ...`, status 1, no report). **The stand-in phone's `data.img` cannot
be read as a store, so `pull-data --ioslog`'s and `--pull-data`'s health of a real copy are not run by the
suites**. Run by hand instead (2026-11-15): a stand-in phone (`tests/phone/lib.sh`'s `make_phone`) whose
`data.img` is a copy of the Data store iOS wrote on the PC, then `oneios-tool phone pull-data OUT --ioslog`:
status 0, the copy is the store byte for byte (32 GiB, 1.5 GB written), `ioslog boots` and `checks` ran, then
`--- ioslog health OUT`, the head (`boot FB412AD9..., 97417 entries, ... (192 s)`), the seven lines (crashes 1
chronod, stuck-idle 26, the rest 0) and `ioslog-health.txt` beside the copy (27 lines).
**Not tested: the phone's own store** (it is on the Mac). The check to run there, with the owner's numbers from
that log:

```sh
oneios-tool ioslog health out/session-logs/2026-11-15/main-8644ae9-b/data.img --detail -o out/session-logs/2026-11-15/main-8644ae9-b/ioslog-health.txt
# expected: hangs: Preferences 38 (251.1 s, longest 61.27 s, ...), SpringBoard 25 (70.8 s, longest 39.34 s, ...)
#           watchdog: chronod 84        xpc-timeouts: SpringBoard 114, Preferences 18
#           (docs/hardware.md 7g has chronod's CMPhoto line 58 times in session 8644ae9: encode-fail, if -b is that boot)
# a number that differs: `texts:` under the kind has each text's count and who logged it; the same count by hand is
#   oneios-tool ioslog show .../data.img --boot last --proc chronod --grep 'watchdog' | grep -c watchdog
```

### keyboard: the keyboard's path in one boot

`ioslog keyboard` (2026-11-22, the owner's report: typing lags, a key comes out twice, the keyboard goes away in
Spotlight, keys do nothing in the captive portal's sheet) counts, for one boot, the lines of the keyboard's path with the
same counter and report as `health` (`crates/oneios-ioslog/src/keyboard.rs`, its own table `KEYBOARD`; health.rs's
`Counter::with` and `read_with` take any table). Its options are health's. One line per kind:

| Kind | What it counts |
|---|---|
| `key-taps` | UIKit's `KeyboardTouch` `touch down` / `touch up`, by the app that had the keyboard (`--detail`: downs and ups apart, per app). More ups than downs is where doubled keys start |
| `hangs` | HangTracer's main-thread hangs, as in health: a key waits for the app's main thread |
| `asset-lock` | MobileAsset's short-term lock of an asset set that failed (`_shortTermOpenSharedLockFile} (SYMLINK) ... errno:2`); the names are the asset sets |
| `asset-query` | UnifiedAssetFramework's queries (`UAF.retrieveAssetSetWithToken`, `assetsForQuery: <query: NAME`); the names are the asset types |
| `language-model` | `LM model is not valid yet`, `Unable to load ... model`, `embedding generation timeout` |
| `kb-screen` | UIKit's `Keyboard screen not found for window` |
| `kb-placement` | the keyboard laid out again: `endPlacementForInputViewSet` and `Notifying observers of geometry update` |
| `text-input` | TextInputUI's requests of the app's input session (`TUIInputSessionProxy handleRequest`, `TUIKeyboardInputManagerMux forwardInvocation`) |

```sh
oneios-tool ioslog keyboard data.img                        # the last boot of a copy of the Data store
oneios-tool ioslog keyboard ioslog.txt --detail -o kb.txt   # a text file that `ioslog show -o` wrote; details in kb.txt
```

The first run, on the 2026-11-22 20:28 session (runtime 0.1.15, `ioslog show --boot last -o` of its Data store, 262923
entries): `key-taps 72` (WebSheet 66: 12 downs and 54 ups; Spotlight 6), `hangs 114` (434.5 s; WebSheet 48 with 321.3 s,
the longest 52.21 s; Spotlight 30 with 76.9 s; SpringBoard 30), `asset-lock 94` (kbd 57; asset sets
com.apple.linguisticdata 71), `asset-query 165` (kbd 112), `language-model 8`, `kb-screen 25` (Spotlight 21),
`kb-placement 481` (WebSheet 231, SpringBoard 137, Spotlight 77), `text-input 90`. As in health, a count is a number of
log lines. That run's times ran 52 times too slow (the library's timebase, fixed 2026-11-22 above: the boot lasted
47.6 min, not 55 s); the counts do not change. Tests: `cargo test -p oneios-ioslog` (keyboard_tests.rs: lines written by hand in the
shapes of that session's lines, no Apple file).

### haptics: the path of a haptic in one boot

`ioslog haptics` (2026-11-23) counts, for one boot, the lines of a haptic's path in the order the haptic travels, with
the same counter and report as `health` (`crates/oneios-ioslog/src/haptics.rs`, its own table `HAPTICS`). Its options
are health's. Each line gives every step's count, so a 0 is visible. The first step with a 0 is where the haptic stops.
`phone pull-log` writes it as `ioslog-haptics.txt`.

| Kind | Its steps |
|---|---|
| `feedback` | UIKit's feedback generators, by app: `asked` (a generator plays a feedback), `core haptics` (played by a Core Haptics engine, on to the Actuator), `system sound` (played as a sound: no haptic) |
| `keyboard-mode` | the keyboard's feedback mode: `haptics on`, `off in Settings` (iOS's default: Settings > Sounds & Haptics > Keyboard Feedback > Haptic), `unsupported` (no closed-loop answer: no `/product/haptics`) |
| `engine` | the app's Core Haptics engine: `made`, `prewarm`, `start`, `events` (an event array sent to the server: a haptic to play), `timed out` (the server did not answer: hosted 0078) |
| `server` | audiomxd's haptic server: `up`, `prewarm`, `start` (a client started with haptics), `haptics muted` (an audio-only client), `preset missing`, `gave up` (hosted 0078's faults) |
| `chain` | VirtualAudio's DSP chain of the Actuator's stream: `made`, `no strips file` (hosted 0086's fault), `no volume command` |
| `level` | audiomxd's meter (RTAID) at the Actuator's nodes (`Actuator-Output`, the port's `PreDSP`, `PostDSP`): `silent` (-120 dB), `with a level` |
| `device` | the guest's Actuator device (the kernel's `ONEIOS HAPTIC:` lines): `opened`, `I/O started`, `stopped with requests` (an I/O run with loud periods), `stopped silent` (a prewarm, or samples lost on the way) |
| `system-sound` | the system sound server's actions: `with vibration`, `sound only` |

How to read it: `feedback` with `asked 0` means nothing was asked for (touch a switch, press an icon long). `engine`
with `events 0` means no haptic was sent to the server: a `prewarm` plays nothing, and its I/O run is silent by design.
`events` above 0 with `level` only `silent` and `device` only `stopped silent` means the samples are lost between the
synth and the device (the DSP chain).

```sh
oneios-tool ioslog haptics data.img                        # the last boot of a copy of the Data store
oneios-tool ioslog haptics ioslog.txt --detail -o h.txt    # a text file that `ioslog show -o` wrote; details in h.txt
```

`ioslog appleid` (2026-12-19, issue #373) says where an Apple ID sign-in or verification stopped
(`crates/oneios-ioslog/src/appleid.rs`). It reads several logs together: iOS's own log (`phone pull-log`'s
`ioslog.txt`, the live `session/ioslog.log`, a Data store image or a `.logarchive`) and the session's `xnuhost.log`,
whose `ikernel: appleid:` lines (native iKernel, `runtime/ikernel/src/appleid.rs`) name what iOS does not log: an
IOKit service an account daemon asked for and that the kernel does not have, and every exit of an account daemon.
`phone pull-log` (and `--native`) writes it as `ioslog-appleid.txt` and `ioslog-appleid.json` and prints its
`stopped at` line.

| Step | Failed when | Whose |
|---|---|---|
| `adid` | akd's `com.apple.adid` lookups fail, ADI -45017 | ours: the launchd cache's adid job |
| `containers` | `no system container path found for ID "com.apple.akd"` (or adid, the store daemons) | ours |
| `fairplay` | `ikernel: appleid: adid[PID] IOKit lookup failed: no service: ...FairPlay...` | ours: native iKernel has no FairPlayIOKit |
| `network` | `NSURLErrorDomain` in akd or the account daemons | not known |
| `anisette-start` | Apple's provisioning start answers anything but 200 (503: a rate limit after a retry storm) | Apple's server |
| `anisette-end` | `ADIProvisioningEnd failed` (-43004), `No Anisette for you today` | ours: the device side of ADI |
| `keychain` | An account process reports `ACMContextCreate failed` or `NSOSStatusErrorDomain` -26276 | ours: no Secure Enclave |
| `sign-in` | `AKAuthenticationError` can include background requests | match the error time to the sign-in attempt |
| `store-account` | `AMSErrorDomain` 7 or "doesn't have a storefront", excluding Simple Profile lookups | not known |

The first step that failed and never succeeded is the `stopped at` line, with what to check next. Under it, every
error is one line per code chain, outermost first (`AKAuthenticationError -7018 < AKAnisetteError -8004 <
AKUnderlyingADIErrors -43004`), with its count, first and last time, processes and the meaning of its cause
(`--detail`: every code's meaning and one example line). adid's unsigned codes are shown as the OSStatus they are
(`4294922244` is -45052). `--json` prints the same as one object, `"schema": "oneios-appleid/1"`: `stopped`,
`steps[]` (`step`, `state`, `ok`, `failed`, `first_failed`, `last_failed`, `whose`, `example`), `errors[]` (`key`,
`count`, `first`, `last`, `processes`, `chain[]` of `domain`, `code`, `meaning`, `whose`, plus `related_from`,
`context` and `example`) and
`kernel[]`. Examples are one line cut to 400 bytes, with e-mail addresses, phone numbers and long tokens replaced
(`<email>`, `<phone>`, `<token>`).

For `itunescloudd` and Music, the report keeps the outer `ICError` and associated
network errors separate from the account sign-in steps. It omits raw Music
examples. `context` lists fixed descriptions observed for that group of records.
For example, AMS code 2 alone cannot explain why authentication failed. The
report mentions password reuse only when the message identifies that condition.
When iOS lists multiple underlying errors, brackets enclose the list and
`related_from` gives its zero-based start in `chain`. It is `null` for a
single chain. The summary uses the enclosing error for a list. Counts are
log entries, which can include several reports of the same request.

Use a full `phone pull-log` for Music. The narrower `--apple-account` export
omits Music and `itunescloudd`. Supply a matching local `--dyld-cache` when
Home and HTTP messages lack their format strings. A zero count means that
the decoded log contained no matching entries. The **Apple Music** section
(`music` in JSON) shows the latest
timestamped subscriber and Cloud Library flags from `itunescloudd`. A
successful UI callback alone cannot confirm a sync. The report counts
failed Home updates independently of retries and counts HTTP 403 status
lines across the whole app. It also counts MusicKit profile rejections
(40300), failed device registrations, Cloud Library authentication failures
(2022), and requests to disable the library. Explicit AuthKit server throttle
messages (-7120) cover all requests in the log. A second mention of the same
error in a passwordless sign-in result stays in the error table. Missing
`music` evidence or missing `last_flags` appears as `null` in JSON.

```sh
oneios-tool phone pull-log out/boot                                  # writes out/boot/ioslog-appleid.{txt,json}
oneios-tool phone log --save out/boot/xnuhost.log                    # the session's log, for its `ikernel: appleid:` lines
oneios-tool ioslog appleid out/boot/ioslog.txt out/boot/xnuhost.log  # iOS's log and the session's together
oneios-tool ioslog appleid out/boot/ioslog.txt --json | jq .stopped  # for a script or the app
```

### The comparison

```sh
# the reference: Mandiant's own tool at the commit Cargo.lock pins
git clone https://github.com/mandiant/macos-unifiedlogs && git -C macos-unifiedlogs checkout 3d5b27a
cargo build --release --manifest-path macos-unifiedlogs/examples/Cargo.toml -p unifiedlog_iterator
export REF_ITER=$PWD/macos-unifiedlogs/examples/target/release/unifiedlog_iterator
JSONL=1 tools/oneios-tool/tests/ioslog/compare.sh ARCHIVE.logarchive
```

`compare.sh` (its header lists the steps) checks, for one archive: (1, 2) `ioslog show ARCHIVE` in CSV and JSON
lines against `unifiedlog_iterator` on the same archive, with `cmp`; (3) a Data-store image made from the archive's
files by `oneios-tool debug mkapfs` (`tests/ioslog/mkapfs.py` until 2026-11-21; three volumes, the log in the third as `db/diagnostics` and `db/uuidtext`, block
0 one transaction behind, files over 8 blocks in two extents), which **apfs-fuse must read as the folder it was made
from** before the image is trusted; (4) `ioslog save IMAGE` against the manual copy out of apfs-fuse's mount, with
`diff -r`; (5) `ioslog show IMAGE` against `unifiedlog_iterator` on that manual copy; (6) the same from the mounted
volume; (7) `--block0` must find no log; (8) ten filter combinations, `--sort`, the text output and `checks`
against the same selection made from the unfiltered CSV by rules written apart from ioslog's (`oneios-tool debug
ioslog-filters`; `tests/ioslog/filters.py` until 2026-11-21). The JSON lines of
step 2 are the same to the byte because the archive's files have the same paths for both tools; from an image the
`evidence` field names `IMAGE:/db/diagnostics/...` instead (the CSV has no such column).

Result (Linux x86_64, 2026-11-12, Mandiant's test archives of BUILDING.md; every step the same for each):

| Archive | Entries | CSV bytes | `unifiedlog_iterator` | `ioslog show` (archive) | `ioslog show` (image) | Image: files, `save` |
|---|---|---|---|---|---|---|
| macOS 10.13 (high_sierra) | 569,796 | 238,965,139 | 2.5 s | 1.5 s | 0.9 s | 447 files, 0.04 s |
| macOS 11 (big_sur) | 747,616 | 353,341,596 | 3.5 s | 2.8 s | 2.4 s | 554 files, 0.3 s |
| macOS 11, private data on | 887,890 | 423,230,870 | 4.3 s | 2.8 s | 3.2 s | 577 files, 0.5 s |
| macOS 11, public and private mix | 1,287,628 | 615,105,718 | 8.8 s | 4.4 s | 3.8 s | 572 files, 0.3 s |
| macOS 12 (monterey) | 2,397,109 | 1,176,616,820 | 16.6 s | 9.4 s | 8.3 s | 1,687 files, 1.4 s |
| macOS 26 (tahoe) | 4,288,584 | 2,066,088,069 | 27.7 s | 20.0 s | 13.2 s | 910 files, 2.5 s |
| macOS 27 (tart_goldengate; the format of iOS 27) | 4,754,401 | 2,166,781,973 | 30.8 s | 20.0 s | 19.4 s | 1,048 files, 0.9 s |

The image has no `logdata.LiveData.tracev3` (only `log collect` writes one), so its entry count is lower than the
archive's. Run again on all seven after the third round's changes to the reader (compressed files, attributes kept
in streams, the apfs-fuse backend): every step the same, 140 checks. The box ran two other agents' jobs: the times are not clean.

`ioslog` decodes on one thread. Decoding the tracev3 files side by side was tried (2026-11-12) and is not in
the tool: the library's per-file function needs its oversize cache, whose module is private, its string storage is
made for one thread, and oversize payloads are looked up across files, so the files cannot be decoded
independently from outside the library without changing the output ([todo_rust.md](../todo_rust.md) section 5 has
the details and what upstream would have to open).

**What this does not show**, because neither the phone's Data store nor the Mac's files are on the Linux box:

1. `ioslog` on the phone's own `data.img`. Its first run there (2026-11-13, on the Mac) failed with `short read
   at 1152903912689233920`; the cause and the fix are in "The APFS reader" below. The fixed reader was run on a
   Data store that iOS 27's own APFS wrote on the PC (the same failure before, `ioslog boots` after), on stand-ins
   with a cut-off newest checkpoint, and on the images below; **the phone's store itself has not been read again**
   (it stays on the Mac). To run there: `oneios-tool ioslog boots data.img`, `ioslog checks data.img`, and if
   either refuses, `oneios-tool image apfs-checkpoints data.img` (it prints no file name and no file contents:
   transactions, block numbers, object types, volume names).
2. `ioslog show` against the Mac's `out/session-logs/2026-11-12/ios3-log.csv` (made from `ios3.logarchive`). To
   run it there: `tests/ioslog/compare.sh out/session-logs/2026-11-12/ios3.logarchive`, and
   `oneios-tool ioslog show ios3.logarchive -f csv -o X && cmp X ios3-log.csv` (the same only if `ios3-log.csv` was
   made by `unifiedlog_iterator` of commit `3d5b27a`; version 0.7.0 formats some messages differently).
3. `checks` on a real session's log.

### The APFS reader

Our reader (`crates/oneios-image/src/apfs.rs`, `apfs/files.rs`, `apfs/check.rs`) is the default everywhere; apfs-fuse is the
independent reader it is checked against, and since the third Linux round also an optional second backend.

**Checkpoints: checks before every read, and the fall back** (`apfs/check.rs`, 2026-11-13). The first run on the
phone's real Data store failed: `ioslog boots` and `ioslog checks` ended with `short read at 1152903912689233920`.
That number is 0x0ffff0000ffff000, block 0xffff0000ffff. **The cause**, found again on a Data store that iOS 27's
own APFS wrote on the PC (`image apfs-info` of it gave the same number to the digit): before `ioslog` looked at
any checkpoint it counted the volumes with imagetool.py's reader, which reads **block 0's** superblock. On a used
store that superblock is old (transaction 14 on the PC's store, whose newest checkpoint is 198), and the block it
names as the container's object map has long been written again: it was a node of the extent reference tree by
then (`type 0x40000003/0xf, oid 8257812, xid 191`). A tree node's two empty free lists (`ff ff 00 00 ff ff 00 00`)
lie at offset 48, where an object map has its tree's address: read as that address they are block 0xffff0000ffff,
and the read of it was the "short read". The copy was good, the reader was wrong: nothing checked what a block
was before a field of it was used. Now:

- **Before a block is read**, its address is checked against the container's block count and against the file's
  length: the address of an object, a tree node's child, an object map's value, and a file extent's start and
  length. **Before a field of an object is used**, its header is checked: the Fletcher-64 checksum (`o_cksum`), the
  type (`o_type`), the object id (`o_oid`: a physical object's is its own address, a virtual one's the id it was
  looked up by, the container superblock's is 1), and a transaction (`o_xid`) that is **not newer than the
  checkpoint's**: a newer one means the block was freed and written again after that checkpoint. A tree node must
  also be the root or a child as its parent says, on the level below its parent, with its table and every key and
  value inside the node. What fails is **refused by name**: `refused the container's object map at block 8257812
  (0x7e0114) [type 0x40000003/0xf: a tree node, oid 8257812, xid 191], named by block 0: it is a tree node, not the
  container's object map`. No command ends with a bare short read any more.
- **The checkpoint.** Block 0 is taken only for where the checkpoint descriptor area is (`nx_xp_desc_base`,
  `nx_xp_desc_blocks`) and for the container's UUID. Every container superblock of the area is a candidate, tried
  from the highest transaction down (block 0's own superblock too, when the area has no good one of its
  transaction). A candidate passes when its superblock (checksum, type, oid 1, magic, block size, the same
  container UUID, the last block of its own run in the area), its checkpoint map blocks (each: checksum, type, its
  superblock's transaction, the last one marked last, every address inside the container) and the container's
  object map with **every node of its tree** pass. This is the order of Apple's "Mounting an Apple File System
  Partition" ("the container superblock that has the largest transaction identifier and isn't malformed").
  apfs-fuse (`ApfsContainer::Init`) takes the superblock with the highest transaction and a good checksum and
  goes no further back; this reader does, when an object below that superblock is refused. What fsck_apfs does was
  not looked at (no Mac on the box).
- **The volume.** For the volume asked for, at the newest candidate that passes: its superblock, its object map
  with every node of its tree, **every node of its file-system tree** (each child reached through the volume's
  object map, as a lookup reaches it), a sealed volume's file extent tree, and the roots of the extent reference
  tree and of the snapshot metadata tree. If one is refused, an older mapping of the volume in the same
  checkpoint's object map is tried when there is one (the format allows it; a real container's object map is
  `OMAP_MANUALLY_MANAGED`, has no snapshots and keeps one mapping per volume), then the next older checkpoint. So
  one volume can be read at an older checkpoint than the others. The used transaction and every candidate that was
  skipped, with its reason, are in the reader's result and on stderr; when none passes, the error lists each
  candidate with its reason.
- **Not checked:** file contents (APFS has no checksum of them; an extent is checked against the container when it
  is read), the ephemeral objects a checkpoint map names (the space manager, the reaper: never read here), the
  nodes of a sealed volume's hashed tree against their hashes (they carry no header: 32 zero bytes and
  `BTNODE_NOHEADER`, the root too; their shape is checked), the extent reference and snapshot metadata trees
  below their roots.
- **Which commands.** `ioslog` (every command), `image apfs-ls` and `apfs-copy` with `--newest`, and
  `image apfs-checkpoints` choose a checkpoint this way; `--checkpoint XID` takes one (and refuses it by name if it
  does not pass). `--block0` and `apfs-ls`/`apfs-copy` without `--newest` read block 0's state with the same
  checks, each object when a read reaches it (one candidate: nothing to choose). `image apfs-info`, `apfs-owners`,
  `tree-copy --owners-from` and `manifest` stay imagetool.py's reader, without these checks: they read the set's
  read-only images, which are written once, and must print what the Python tool prints.

```sh
oneios-tool image apfs-checkpoints data.img     # every checkpoint: does the container pass, does each volume, and why not
```

**The tests of it** (2026-11-13, Linux x86_64; no Apple file and no owner data in them). The stores:
`tests/support/apfs_store.rs` (Rust, for `cargo test`) takes two stores of `mkapfs.rs` (beside it; `mkapfs.py` until 2026-11-21), an older and a newer
state of the same three volumes (Preboot, xART, Data), and grafts them into one container with two checkpoints:
the older one stays where it is as transaction 5 (and block 0), the newer one's blocks follow it with every
address moved (object ids of physical objects, object map values and child addresses, the volumes' object map
addresses, file extents) and every checksum written again, and its superblock and checkpoint map become
transaction 6 in the second place of the descriptor area. Where the objects of each checkpoint are is read by a
walk of its own (not the reader's), so a test damages an object by name. apfs-fuse reads the grafted store as its
newer state (`ONEIOS_TEST_FUSE=1`, below). `crates/oneios-image/tests/apfs_checkpoints.rs` (5 tests, the reader)
and `crates/oneios-tool/tests/ioslog_checkpoints.rs` (1 test: the binary's `ioslog show -f csv`, `boots`, `checks`
and `save` on each store against the same four commands on the folder of the state that must come out, and what
stderr says):

| Case | The damage to the newest checkpoint (transaction 6) | Result |
|---|---|---|
| good | none | transaction 6 is read; `--checkpoint 5` and `--block0` give the older state |
| a | the superblock: one bit changed, or zeros from byte 64 on; its checkpoint map: a pattern from byte 512 on | transaction 5 is read; `1 newer of 2 skipped: xid 6 at block 4: refused the container superblock ... its checksum is wrong` |
| b | the superblock whole (checksum written again), its object map address 0xffff0000ffff; the object map whole, its tree's address 0xffff0000ffff; a tree node copied over the object map (the phone's case: its free lists are that address); address 0 | transaction 5; `refused the container's object map at block 281470681808895 (0xffff0000ffff), named by block 4: the address is past the container's end`, or `it is a tree node, not the container's object map` |
| c | half written, zeros or the pattern `ff ff 00 00` from an offset on (0, 64, 100, 600, 1024, 2000, 2048, 3000, the last 16 bytes): a node of the container's object map tree, the Data volume's superblock, its object map, a node of its object map tree, the root and a leaf of its file-system tree | transaction 5 for the Data volume, each refused by name with its type, oid and xid. When only the Data volume's objects are damaged, Preboot and xART are still read at transaction 6 |
| whole, and wrong | a leaf with a later transaction (9), another object id, a wrong level, an entry outside the node; an object map value past the container; a superblock with another container's UUID; one that is not the last block of its checkpoint; the file cut off inside the newer checkpoint's blocks | transaction 5, each with its reason (`its transaction 9 is newer than the checkpoint's (6)`, `the block is past the file's end`, ...) |
| history | a second mapping of the Data volume in transaction 6's object map (to transaction 5's volume superblock), and its newest tree damaged | checkpoint 6 is read with the volume's older state: `a newer state of the volume in this checkpoint was skipped` |
| d | every candidate: transaction 6's superblock, and transaction 5's object map (which block 0 names too) | status 1, one error: `none of the 3 container superblocks can be read:` and a line per candidate with its reason. With the Data volume damaged in both checkpoints only: `volume 2 cannot be read at any of the 2 checkpoints:`, the other volumes are read |
| at a read | a file extent whose block is 0xffff0000ffff (the node whole); a damaged leaf in block 0's state read with `--block0` | the store opens; the read is refused by name (`refused an extent of data stream N: ... it runs past the container's end`, `refused the node of the file-system tree ...`) |

No message of any case holds "short read". `cargo test` makes the log files as stand-ins (header chunks: no
entries), so there it is the files of `save` and the equal answers of the commands that are compared. With a real
archive the log itself is: `ONEIOS_TEST_LOGARCHIVE=system_logs_high_sierra.logarchive ONEIOS_TEST_FUSE=1
ONEIOS_TOOL=target/release/oneios-tool cargo test -p oneios-tool --test ioslog_checkpoints` (Mandiant's macOS 10.13
archive; the older state lacks the last of `Persist`'s three files): the nine stores of the cases above give the
CSV of the state that must come out to the byte (84,856,013 bytes for the older state, 116,141,721 for the newer),
the same `boots` and `checks`, the same 446 or 447 saved files, each command says the transaction it read; and
apfs-fuse reads the good store as its newer state.

**On stores and images written by Apple's APFS** (2026-11-13):

| Image | Result |
|---|---|
| A Data store that iOS 27's own APFS wrote on the PC, its kernel killed (32 GiB, 1.5 GB written; one volume, `Data`, in place 2; 94 checkpoints, transactions 105 to 198; block 0 at transaction 14) | The binary from before: `image apfs-info`, `ioslog boots`: `short read at 1152903912689233920`, the phone's number. Now: `ioslog boots` reads transaction 198 (`the newest of 95`), 1,746 tree nodes checked, one boot of 97,417 entries, 0.4 s of CPU. `apfs-checkpoints`: the ten newest checkpoints pass; at four older ones the container passes and the block named as the volume's object map is a tree node now; the other 80 and block 0 fail at the container (78: the block named as its object map is a tree node now; 3: that block is of a later transaction). `NEWEST=1 tests/image/apfs-read.sh data.img 2`: **7,213 files and links the same as apfs-fuse's (7,211 files, 1,490,636,746 bytes), 0 differ**. `--block0` is refused by name there (what block 0 names is gone) |
| 24A446 OS image (sealed, 10.4 GB) | `apfs-checkpoints`: both checkpoints pass, 56,870 tree nodes checked, 1.3 s. `apfs-info` and `apfs-owners private/var` (imagetool.py's reader) print what the binary from before prints (332 and 2,765,028 bytes) |
| 24A446 SystemOS image (sealed) | `apfs-read.sh` without and with `NEWEST=1`: 2,194 the same (2,192 files, 7,462,414,742 bytes), 0 differ, none skipped, as before; 7,233 nodes checked with `--newest`; `apfs-fuse.sh` with `ioslog` on a two-checkpoint store: 16 checks ok |
| 24A446 AppOS image (sealed) | `apfs-read.sh` without and with `NEWEST=1`: 1,155 the same, 0 differ, as before; `apfs-fuse.sh` ok |
| dfvfs's `apfs.raw` | 8 the same, without and with `NEWEST=1`, as before |

`tests/image/parity.py` (the image tool against imagetool.py on stand-ins; both deleted on 2026-11-21): 138 cases, all the same.
`cargo test` of the workspace: 92 pass, among them `oneios-image` 31 + 1 (`apfs_files.rs`) + 5
(`apfs_checkpoints.rs`) and `oneios-tool` 1 (`ioslog_checkpoints.rs`); 4 of `oneios-kernel`'s `tests/golden.rs`
fail on this box with and without this change (their files under `tests/kernelgen/golden/build/` are not in a
fresh checkout: `.gitignore` has `build/`). The seven archives of "The comparison" above were run again with this
reader: every step the same, 140 checks.
**Not done:** the phone's own store (on the Mac); `tests/image/compare-python.sh` on the real set (the Linux box's
set is not where the script looks; `apfs-info` and `apfs-owners` of its three images were compared with the
binary from before instead, six outputs the same to the byte); macOS (no Mac on the box).

**Compressed files (decmpfs)** are read since the third Linux round (`apfs/decmpfs.rs`): the inline kinds and the
resource-fork kinds of zlib (3, 4; `flate2`), LZVN (7, 8; `lzvn-core`), stored (9, 10), LZFSE (11, 12;
`lzfse_rust`) and **LZBITMAP (13, 14; the `zbitmap` crate)**, which is what iOS 27 uses for most files (869 of the
AppOS image's 930 compressed files). `lzvn-core` stops at the LZVN end opcode and accepts trailing bytes in real
APFS chunks; wrapping them in `lzfse_rust`'s strict `bvxn` stream decoder rejected those macOS chunks.
A resource fork is an
attribute kept in a data stream of its own, which the reader now follows; a compressed file's size is its plain
size (from the attribute's header), as apfs-fuse shows it.

`tests/image/apfs-read.sh IMAGE [VOLUME]`: `apfs-copy` copies the volume, apfs-fuse mounts it, and every file
must be byte for byte the same, with the same names on both sides (Linux x86_64, 2026-11-12):

| Image | Result |
|---|---|
| dfvfs's `apfs.raw` (macOS, unsealed, 1 volume) | 8 files and links the same, with and without `--newest` (the round before; no compressed file) |
| 24A446 AppOS image (sealed) | **1,155 the same, 0 differ, none skipped** (930 were kept compressed); before decmpfs: 225 the same, 930 skipped |
| 24A446 SystemOS image (sealed; the dyld shared cache) | **2,194 the same (2,192 files, 7,462,414,742 bytes), 0 differ, none skipped** (1,980 were kept compressed, the shared cache's `.symbols` and `.dyldlinkedit` among them); `apfs-copy` 43 s; before: 214 the same, 1,980 skipped |

So all 2,910 compressed files of the two images come out as apfs-fuse gives them. Not checked: an image whose
files use the zlib resource-fork kind (4) or LZVN in the resource fork (8) for real (the unit tests make such
files; which kinds besides LZBITMAP the two images hold was not counted), and the OS image's volume (`os.img`).

**The apfs-fuse backend** (Linux; optional): `--apfs own|fuse|auto` on `image apfs-ls`, `image apfs-copy` and every
`ioslog` command. `own` is our reader, `fuse` mounts the volume read-only with `apfs-fuse -o ro,vol=N` on a new
folder under the temporary folder and reads the files there, and `auto` (the default) takes our reader and falls
back to apfs-fuse only when ours refuses the image or the volume, saying so on stderr (for `ioslog`: when ours can
read neither the container nor any volume; a volume it reads and that holds no log is an answer, and `--block0`
never falls back).
The mount is always taken down again (`fusermount3 -u`, else `fusermount -u`): at the end, after an error, and on
Ctrl-C or SIGTERM (a lazy unmount from the signal handler, then exit status 130). apfs-fuse is GPL-2.0: it is
started as a program and never linked. With `fuse`, `--volume` is a number (or a name our reader can look up), and
`--newest`/`--block0` have no meaning (apfs-fuse reads the container as it finds it).

```sh
tools/oneios-tool/tests/image/apfs-fuse.sh IMAGE [VOLUME [FOLDER]]     # IOSLOG_IMAGE=FILE adds ioslog with both readers
```

Result (2026-11-12, the SystemOS image, `System/Library/CoreServices`, and a Data-store stand-in made by
`mkapfs.py` from the macOS 10.13 archive; the AppOS image the same): `apfs-ls` of the root and of a folder and
`apfs-copy` of a folder give the same text and files with both readers; a file that is not APFS and a folder that
is not there end with status 1; with our reader made to refuse (`ONEIOS_APFS_TEST_REFUSE=1`, a hook for this
test), `auto` answers through apfs-fuse and `own` does not; Ctrl-C in a copy of the whole volume ends with status
130; `ioslog show -f csv` is the same 116,141,721 bytes with both; and after each of these nothing is left
mounted and the mount's folder is gone. 16 checks, all ok.
