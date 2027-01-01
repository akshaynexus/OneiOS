# Session processes, display and input

[CLI reference](../README.md)

Identify the running session before sending input events or restarting display helpers.

- [The process list (`procs`, 2026-11-23)](#the-process-list-procs-2026-11-23)
- [The session's own commands (`display-restart`, `touch`, `backlight`)](#the-sessions-own-commands-display-restart-touch-backlight)

## The process list (`procs`, 2026-11-23)

`phone procs` answers "what of One UI still runs beside iOS, and what does it cost" (`docs/plan-ios-first-session.md`:
the plan it is stage 1 of, and what to capture on the phone). Read only, with or without a session; root is needed
(the phone hides other users' `/proc` entries from the shell user). The native process report
has been tested on the host by replaying a Mi A3 GSI capture.

```sh
oneios-tool phone procs                       # two CPU readings 5 s apart, then the report
oneios-tool phone procs --seconds 30 --raw > procs.raw   # the phone's own lines, to keep
oneios-tool phone procs --from procs.raw --sort mem      # the report of a kept capture, with no phone
# session: xnuhost pid 21870
# host: CPU 352% of 800 (user 152%, sys 187%, irq 13%), 8 CPUs online      (xnuhost's `thermal: 30 s: host CPU` figure)
# memory: MemTotal 11084 MiB, MemAvailable 1996 MiB, swap 656 of 12287 MiB used, Shmem ..., Mlocked ..., page tables ...
# group                                              procs threads    cpu%  anon MiB  swap MiB   rss MiB
# the session (xnuhost, iOS's tasks, the helpers)    ...
# the fork's watchers (the way back)                 ...
# adb (this command's shell is in it)                ...
# the kernel's threads                               ...
# Android and the vendor                             ...
# init services: N running of M; zygote stopped, surfaceflinger running, ...
# Android and the vendor: N processes, by CPU, then anon + swap:
#     pid   cpu% anon MiB swap MiB  rss MiB  thr  service          command          role
# the session's own processes:        (xnuhost, helpers, individual native guests or grouped hosted tasks)
# the kernel's threads at 0.1% of a CPU or more (the first 8; --kernel: all):
```

For native guests the session table shows the Linux task name from `/proc/PID/stat`,
for example `SpringBoard [ikernel]`. Linux limits this name to 15 bytes. Use the
host PID to distinguish processes with the same name. The same formatting applies
to saved `--raw` captures read with `--from`.

`phone procs --threads PID --seconds 2 --top 10` reports the interval sample from Android
`top` for one Linux PID. It verifies the process start time on both sides of the read.
The process table also checks start ticks before calculating deltas for a reused PID.
Use `--threads PID --sample --seconds 2` to collect a private user-space call graph on
an installed native iKernel guest. This requires `simpleperf` and accepts 1 to 10 seconds.
The temporary recording is removed when the sampling shell exits.

- **What is read** (one script for root's shell, `procs.rs` `procs_script`): `/proc/stat` and every `/proc/PID/stat`
  (one `cat` of the files `ps -A -o PID=` names), the phone waits `--seconds`, the same again; then `grep -H` of six
  keys (`Uid`, `VmRSS`, `RssAnon`, `RssFile`, `RssShmem`, `VmSwap`) of every `/proc/PID/status`, `ps -A -w -o
  PID=,ARGS=`, `getprop` (init's services: `init.svc.NAME`, `init.svc_debug_pid.NAME`), `/proc/meminfo`, and the
  stage's `session/xnuhost.pid` and `control/display.pid`. Named files only: no glob, no directory walk, nothing
  written, no signal. No `smaps` or `smaps_rollup`: that read walks a process's page tables under its mmap lock,
  which would stall the maps and unmaps of iOS's tasks. So there is no PSS: `anon` (RssAnon) is a process's own
  pages, and `rss` counts shared file pages once per process.
- **cpu%** measures each process's own user and system ticks (`utime + stime`) as a percentage of one CPU.
  The denominator is the change in the aggregate `/proc/stat` CPU counters divided by the online CPU count.
  A process that started inside the interval counts from zero. When a process such as `launchd` reaps a child,
  Linux adds the child's whole lifetime to `cutime + cstime`. The session excludes these counters. Work by children
  that exit before the second reading can therefore be missing from the session total. Only the watcher and adb
  group totals include the change in these counters for `sh`, an estimate of the cost of short commands such as
  `getprop` and `ps`. The host total comes directly from the kernel and includes work by exited processes.
- **Groups.** The session: the pid of `session/xnuhost.pid` when that process is an xnuhost, and the pids of
  `control/display.pid`, each with everything it started. The fork's watchers: every process whose command line
  names `oneios_switch.sh`, `oneios_return.sh` or `oneios_root.sh`, with its children (the key readers). adb: `adbd`
  and its children, the tool's own shell among them. The kernel's threads: `PF_KTHREAD`. Android and the vendor:
  the rest.
- **service** is the init service whose pid init publishes for that process, or `NAME+` for a process a service
  started. **role** is what the repository's docs say about it (`procs.rs` `role`, the plan's table): `bridge: ...`
  (one of our bridges needs it), `keep: ...` (the way back, the keys and the TEE, the thermal and charge limits),
  `restart list; ...` (zygote's restart list, which the return restarts at every return), or `-`: **not
  classified, which is not "safe to stop"**.
- `--seconds 0`: one reading, no CPU figures, no wait. `--top N`: the first N Android processes. `--kernel`: every
  kernel thread. `--raw`: what the phone gave; `--from FILE` reads it again and needs no phone.
- Cost on the phone: three `ps`, two `cat`, one `grep`, one `getprop`, and a `sleep`.

Tested: `cargo test -p oneios-phone procs` (the script's words, a stat line whose name holds spaces and
parentheses, the groups, each figure of a session's report, both orders, one reading, a cut output, a pid file that
names no xnuhost, a shell loop's ended commands, the roles), and `tests/phone/procs.sh` from `run.sh` on a stand-in
phone with a made-up `/proc`, `ps`, `sleep` and `getprop` (the same scene through adb's stand-in, what was sent to
the phone, `--raw` and `--from`, a process that ended before the read).

## The session's own commands (`display-restart`, `touch`, `backlight`)

In the session of 2026-11-14 the Mac went to adb and scripts three times because the CLI had no command: to start
the display helper again (it had failed mid-session from a library fault, fixed since in `f7bb1c3`), to wake the
touch IC (`2,0` then `2,1` to `/sys/class/sec/tsp/enabled`, after a brightness of 0 had put it to sleep), and to
set the panel's level (5350 written to `/sys/class/backlight/panel0-backlight/brightness`). These are those three
(`crates/oneios-phone/src/session.rs`). **Not run on the phone yet**: written and tested against the stand-in.

What all of them keep:
- Root first, then **a session, or a refusal** (`no session is open: ... is One UI's while no session runs`):
  without a session the display helper, the touch IC and the panel's level are One UI's, and nothing is written.
- **xnuhost and iOS are never touched**: no signal, no file of `session/` written, nothing asked of the guest.
- **The return works during and after each.** The new helper's pid is in `control/display.pid`, where the return
  looks for it; the return writes One UI's own backlight value back; a restart that is waiting for its helper
  when a return comes ends with status 1 and the return goes on (tested).
- **Named files only**: `control/display.pid`, `control/display.log`, `control/state`, `control/base/backlight`,
  `session/return.request` (its existence), `/proc/PID/cmdline` of the one pid a pid file names,
  `/proc/PID/ns/mnt` of the script's own shell and of init, `/proc/PID/oom_score_adj` of the helper it started,
  `/sys/class/sec/tsp/enabled`, `/sys/class/backlight/panel0-backlight/brightness` and `max_brightness`,
  `/sys/fs/cgroup/oneios_session/cgroup.procs`. No listing, no `pidof` or `pkill`, nothing under `/sys/power`
  (a unit test and a stand-in check hold the list).

**`phone display-restart [--lib PATH] [--dex PATH] [--timeout 30] [--kill-after 3]`**

1. *The local files first.* `--lib` must be an arm64 shared object and `--dex` a dex (the first bytes), else the
   command stops before the phone is asked anything (a host build, or the two options swapped).
2. *The session's state.* Refused while the switch is still starting the session (`control/state` `starting`: the
   switch starts the helper itself) and while a return is under way (`control/state` `returning`, `returned` or
   `failed`, or `session/return.request` is there: the return ends the helper). The script that stops and starts
   the helper looks again itself (the session check, `control/state`, `session/return.request`) before it does
   either: a session that ended or began to return after the tool looked is refused there, with nothing stopped
   or started.
3. *`--lib`, `--dex`.* The file is pushed to `/data/local/tmp/oneios-display-tmp/` and root's script takes it from
   there: the staged file (`runtime/bin/liboneios-display.so`, `runtime/lib/oneios-display.dex`) must be there and
   listed in `runtime.sha256`; the pushed copy's SHA-256 must be the local file's; it is copied beside the staged
   file as `.part` (root's, the staged file's mode), hashed again, and renamed over it. The SHA-256 is printed for
   both sides (`--lib: local SHA PATH`, `--lib: phone SHA runtime/bin/...`). A copy on the phone that differs is
   refused: the staged file and the lists stay as they were, the pushed copy is removed and the running helper is
   not touched.
   **The runtime's lists are updated, not left** (the file's lines in `runtime.sha256` and `runtime.ids`, the way
   `stage image` rewrites `image.sha256` and `image.ids`). The reason: the fork's preflight hashes every file of
   the runtime against `runtime.sha256` and refuses the switch when one differs (`oneios_switch.sh`,
   `check_list runtime full`), and `phone sums` prints that list, not a new hash; the cycle's `stage` step decides
   by it whether to stage the runtime. A list left alone would name a file that is no longer there: the next
   switch refused (`runtime/bin/liboneios-display.so does not match its SHA-256`), and `sums` and the cycle saying
   the runtime is the package's when it is not. With the lines rewritten the lists say what is staged: the next
   switch starts with the new helper files, `phone sums` (after the return; it refuses in a session) shows them,
   and a cycle whose package has other files stages the runtime again. What stays as it was: `runtime.conf`'s
   version and the entry in the staged `runtime/runtime.json`, so the staged runtime is no longer the package they
   name; the command says so, and `phone stage runtime DIR` puts a whole package back. This is the one change of
   the stage that is made while a session is open: the two files are read by the helper on One UI's side only.
4. *The old helper.* By `control/display.pid`, and only a pid whose `/proc/PID/cmdline` holds `OneiOSDisplay` or
   `oneios-display` (the test of the fork's `end_display`): SIGTERM (the helper removes its layers and exits 0),
   and SIGKILL when it is still there after `--kill-after` seconds (surfaceflinger drops a dead client's layers).
   A pid that is gone, or that another process has by now, is left alone and said. /proc is not walked: a helper
   started by hand without the pid file is not found; it leaves when the new one connects (xnuhost serves one
   helper and closes the older one's socket: `runtime/display/README.md`, "Leaving").
5. *The new helper: the switch script's own command.* The fork has no way to start the helper again: `oneios_root.sh`
   has no verb for it and `oneios_switch.sh` no mode (read at OneOS `oneios` `3876dd5`: its modes are the session,
   `--check`, `--inner`, `--watch`, `--keys`, `--keys-poll`, `--feed`, `--bootui`, `--stop-loop`, `--usb-save`,
   `--usb-watch`, `--clocks-save`, `--clocks-tops`). So the tool sends the lines the switch runs ("The guest's
   screen" in `oneios_switch.sh`), built from named files of the stage:

   ```sh
   # DH=/data/local/tmp/oneios/runtime/bin/oneios-display: a regular file, executable, root's, not writable by others
   $NS /data/adb/ksu/bin/busybox setsid "$DH" --session /data/local/tmp/oneios/session --takeover --wait 60 \
       </dev/null >>/data/local/tmp/oneios/control/display.log 2>&1 &
   echo $! > /data/local/tmp/oneios/control/display.pid
   echo 0 > /proc/$!/oom_score_adj
   echo $! > /sys/fs/cgroup/oneios_session/cgroup.procs
   ```

   The same file with the same checks and arguments, stdin, log file and pid file, the same OOM score and cgroup
   (so the return's cgroup kill gets it too). The socket is the session's (`--session <stage>/session`, where
   xnuhost serves `display.sock`). The user is root and the environment is su's, as the switch's is; `CLASSPATH`
   is set by the launcher itself (`runtime/display/src/bin/launcher.rs`), which also finds the library and the dex next
   to itself. The switch does not change its own nice level before it starts the helper (only its watcher and key
   readers are reniced), so neither does this. The switch runs in init's mount namespace and enters it with
   `nsenter -t 1 -m` when its shell is in another; `$NS` is that `busybox nsenter -t 1 -m --` when
   `/proc/$$/ns/mnt` is not init's, and empty otherwise. A unit test compares the start line with the switch's.
6. *Ready.* `control/display.log`'s size is noted before the start and only what the log gains is read, twice a
   second; each whole line is printed once (a line still being written waits for the next look). The command ends
   with status 0 at `oneios-display: first frame posted` (in a session that is ready the helper posts the whole frame right after `layer up`,
   without waiting for a flush from xnuhost; before `session/ready` it waits for that file, since 2026-11-15:
   `runtime/display/README.md`), and says whether the session is still open. A helper that ended
   before that (two looks in a row: its pid is no helper any more) is status 1 with its last lines, which is how
   the fault of 2026-11-14 would have read (`cannot locate symbol ...`). After `--timeout` seconds without the
   line it is status 1 with the log's last lines; the helper is left running (it waits 60 s for xnuhost's socket).

**`phone touch status`, `phone touch wake`.** `status` reads `/sys/class/sec/tsp/enabled` (`1`: on, `0`: off).
`wake` writes `2,0` and then `2,1` to it (display state 2 "on", event 0 "early" then 1 "late": what One UI's input
HAL writes when the panel comes on, and what the brightness bridge writes when iOS's level leaves 0,
`runtime/bridges/brightness/README.md`), reads it back and prints it; status 1 when it does not read `1`. Only
that one named node: the bridge's own search of `tsp*` folders is not repeated here.

**`phone pen status`, `phone pen wake`** (spen, 2026-11-22). The same for the S Pen's IC, `/sys/class/sec/sec_epen/enabled`
(Samsung's Wacom driver: `2,1` runs its `wacom_enable`; `0` means its screen-off mode, which sends no positions;
`docs/hardware.md` 7f). Only in a session, only that node. The brightness bridge wakes it with the touch IC when xnuhost
gives iOS the pen (`ONEIOS_PEN_IC=1`); this is the check and the fix by hand. Unit-tested (the scripts name only
that node); the stand-in phone (`tests/phone`) has no `sec_epen` node, and the commands have not run on the phone.

The inventory includes `services.txt` (Binder and HIDL interfaces) and `telephony-features.txt` (declared telephony, satellite and GPS features). `satellite-service.txt` lists packages resolving the Android satellite service intent. These named queries do not dump subscriptions. An interface or feature does not establish carrier registration or satellite provisioning.

**`phone hw [--out DIR]`** (2026-11-28, from YumikoHayamato/OneiOS `9ff6bbd9`; `crates/oneios-phone/src/hw.rs`). Read
only, refused during a session: the phone's hardware as its running kernel was given it, the first facts of a new port
(beside `tools/probe/s25-probe.sh`; [device porting guide](../../../docs/porting.md)). Into DIR
(default `phone-hw`): `fdt.dtb` (`/sys/firmware/fdt`, the flattened tree the bootloader handed Linux; checked for its
magic; `dtc -I dtb -O dts` decompiles it), `cmdline.txt`, `version.txt`, `cpuinfo.txt`, `meminfo.txt`, `iomem.txt`
(root: real addresses), `partitions.txt`, `interrupts.txt`, `cpuregs.txt` (MIDR and REVIDR of cpu0-7 by name),
`drm.txt` (`/sys/class/drm/card0-DSI-1/{status,modes}`), `by-name.txt` (`ls -l /dev/block/by-name`), `props.txt`,
`modules.txt` (`/proc/modules`), `hyp.txt` (`ls -lZ` of `/dev/gunyah`, `/dev/kvm`, `/dev/udmabuf` and AVF's
`crosvm`, `vm`, `pvmfw.img` by name; the hypervisor's properties; the package manager's virtualization features),
`avf.txt` (`vm info`, `crosvm version`, `crosvm run --help`: queries, no VM is made, 20 s each), `treble.txt` (Project Treble probe: named-file reads of `/vendor/etc/vintf/manifest.xml`, `/odm/etc/vintf/manifest.xml`, `/dev/kgsl-3d0`, `/dev/dri/renderD128..129`, `/dev/dri/card0..3`, `/dev/mali0`, `/dev/pvrsrvkm`, `/dev/udmabuf`, `/dev/dma_heap/system`, and named backlight/LED nodes; [docs/treble.md](../../../docs/treble.md)) and `config.gz`
(`/proc/config.gz`, also unpacked to `kernel.config`); `hw.txt` lists what came. One script for the texts (each after
a `=== NAME` line, each in a subshell whose stdin is /dev/null: on the fork's phone `vm info` waited on the script's
own stdin for ever), one `exec-out` per binary. Named files only (`hw::tests::the_script_reads_named_files_only`; 3
unit tests). Run by the fork on an SM-S938B on 2026-11-20; not run here on the S24 Ultra. The files carry the
handset's serial number: keep them in the git-ignored `logs/` or `out/`.

**`phone cpu [--trace SECONDS] [--out FILE]`** (fix-host-overhead, 2026-11-15; `crates/oneios-phone/src/cpu.rs`). Read
only, with or without a session: for each of cpu0-7 by name, the core (`regs/identification/midr_el1`), `cpu_capacity`,
`topology/cluster_id`, the frequency domain (`cpufreq/related_cpus`), `cpuinfo_max_freq`, the table's top, the boost
frequencies (`scaling_boost_frequencies`), `scaling_max_freq` (`CAPPED` when below the top), the governor and the current
clock; `cpufreq/boost`; the CPUs of `/dev/cpuset/{top-app,foreground,background,system-background}`; in a session
xnuhost's cpuset and allowed CPUs, each of its threads by the TIDs `ps -T -p PID` gives (the CPU it last ran on, nice,
cpuset, `uclamp.min/max` from `/proc/PID/task/TID/sched`), and the iOS threads of its task processes (the children of
`xnuhost-tasks`) counted by CPU and `uclamp.min`. `--trace` records a Perfetto trace (`perfetto -t Ns sched freq idle`)
to `/data/misc/perfetto-traces/oneios-cpu.pftrace`, copies it to `--out` (default `oneios-cpu.pftrace`) and removes it.
No glob and no directory walk (`cpu::tests::the_script_reads_named_files_only`). Tested: the script's text and the
report's parsing (2 unit tests); not run on the phone (no phone on the PC). What to read on the phone before and after a
change: the X4's top and boost, any `CAPPED` domain, xnuhost's cpuset (`allowed 0-7`), the vCPU threads one per CPU,
and the iOS threads' uclamp.min spread (1024 on the P cores while UI runs, 0 for background).

**`phone ikernel storage`** shares its setting with **OneOS → iOS → On this phone → iOS storage**.
On the default native 24B156 installation, return to One UI to increase or shrink the
total in whole GiB. The minimum covers allocated guest blocks and the maximum adds
available shared space above 2 GiB. The next launch uses this reported capacity.
No files are truncated, no space is preallocated and there is no hard quota.
Install the matching phone tool and iKernel. See [native storage](../../../docs/building.md#native-ios-storage).

**`phone inject text`** requires a matching host and installed phone tool, the default native
iKernel panel port (27042), an awake display and an interactive terminal. It supports live iOS
and macOS iKernel guests. Use `phone inject text --check` to check the connection without
sending keys. On a trusted computer, focus an empty field in the guest and try harmless text
first. Type at the hidden prompt. Backspace edits locally. Ctrl-C or Ctrl-D cancels. Enter at
the prompt sends the text; `--enter` additionally sends the keyboard Return key. Check the
result on the phone before submitting. Only 1–128 printable US ASCII characters are supported.
The command cannot check focus, layout, Caps Lock, autocorrection or delivery to a specific
app. If the field changes or delivery is interrupted, check it before trying again.

There is no text argument, file or clipboard mode. The host sends one bounded frame through
ADB standard input without a terminal on the phone. The receiver checks for the same running
guest and a panel socket owned by its native display process (`backboardd` on iOS,
`WindowServer` on macOS) before writing keyboard events. Text and optional Return use the same
HID path on both guests.
The command does not print the text. The host, ADB, phone and focused app still see input.
Prefer direct entry on the phone for sensitive information.

**`phone inject tap X Y`, `phone inject swipe X1 Y1 X2 Y2 [--steps N] [--ms MS]` (2026-12-06).** Only during a
session: drives iOS from the computer where screencap hangs, with the logs as the feedback. It finds the touch screen
by its evdev name (`sec_touchscreen`) and range (`getevent -p`), then writes multitouch protocol B frames (slot 0) to
that node; xnuhost holds it with EVIOCGRAB, so the frames reach iOS. Each frame is one write by the shell's builtin
`print` on a descriptor opened once, with `usleep` between moves: a swipe has a known speed (default 12 moves in 200
ms, a flick). One forked `sendevent` per event made a slow, uneven drag, and the Cover Sheet's camera page snapped back
from it (Boot 15f). Points are percents (x across, y down). `phone inject tap|swipe|seq`, `phone screenshot --out`, and
`phone camera-photo` validate all coordinates, timings, sequence files/steps, and local output paths before connecting
to ADB (preserving atomic no-clobber file creation on write; host-tested only). In `phone inject seq`, a one-point
`drag HOLD_MS MS X,Y` (e.g. `oneios-tool phone inject seq "drag 600 0 50,25"`, `HOLD_MS` in `1..=60000`) performs a
stationary press-and-hold in place and installs `EXIT`/`HUP`/`INT`/`TERM` traps so slot 0 lifts once even on timer,
write, or interruption errors.

**`phone backlight status`, `phone backlight set N`.** `status` prints
`/sys/class/backlight/panel0-backlight/brightness`, `max_brightness` beside it, and One UI's own value as the
switch recorded it (`control/base/backlight`). `set N` takes 1 to `max_brightness` (12750 on this phone; 0 is
refused: it would turn the panel off), writes it, reads it back, and says that the return writes One UI's own
value back. Two things about what happens to the value afterwards (read in the code, not seen on the phone):
- *iOS's next brightness change writes over it*: xnuhost's brightness bridge writes the node whenever iOS's level
  changes, and knows nothing of a manual write.
- *The return restores One UI's value twice.* The fork's `oneios_return.sh` writes `control/base/backlight`
  back once xnuhost is gone, whatever the node holds; and the bridge's own close (`Bright::shutdown` in
  `runtime/bridges/brightness/session.rs`, which xnuhost's stop calls) always writes One UI's value, even when it
  equals the bridge's own last write, because the node may have been set outside the bridge (this command, or by
  hand). When this note was first written the C close skipped a value equal to its last write; `d4b26a6`
  (2026-11-14) made it always write, and the Rust port keeps that.

The stand-in for them (`tests/phone/session-cmds.sh`, sourced by `tests/phone/run.sh`; a phone of its own): a
display helper in the staged runtime (`fake-display.sh`, which needs its library and dex beside it and writes the
real helper's lines; flag files make it end at once with the 2026-11-14 linker error, never get ready, write its
readiness line in two pieces, or ignore SIGTERM); the stand-in session starts it as the switch does and the
stand-in return ends it by `control/display.pid`, writes `control/state`, and records and restores
`control/base/backlight` (`fake-session.sh`); `/sys/...` in what the tool sends becomes the stand-in's own
`FOLDER/sys/...` (`fake-rewrite.sh`), which holds `tsp/enabled`, the panel's two nodes and the cgroup's
`cgroup.procs`; after each root script the stand-in's "drivers" act (`.fake/drivers`: `tsp/enabled` reads `1`
after `2,1` was written to it, or stays `0` for an IC that does not wake); `readlink` and `nsenter` stand-ins
answer `/proc/PID/ns/mnt` and note the `nsenter` call; `FAKE_PUSH_CORRUPT=1` makes a pushed file arrive with one
byte more.

Result, Linux x86_64, 2026-11-14 (`tests/phone/modes.sh`): `host` mode: phone 200 checks (106 before; the 94 new
ones are `session-cmds.sh`'s), app 65, cycle 103, all ok; `stand-in` mode (the stand-in's own `/proc`, macOS's
way): the same counts, all ok; no stand-in session and no stand-in helper left after any suite; the phone suite
three times in each mode. `cargo test -p oneios-phone`: 15 passed (4 of them `session.rs`'s: the start line against
the switch's and the script's own look at the session, the named
files, the touch and backlight commands, the library and dex checks). What the 94 cover: every command refused
without a session (and with a pid file that names a process that is not an xnuhost), root asked for first; a
restart that works (the old helper ended by SIGTERM, the new one with the switch's arguments, pid file, log and
cgroup; only what the log gained printed; xnuhost the same process); through `nsenter` from another mount
namespace; a readiness line written in two pieces; an old helper that takes a SIGKILL; a pid file that names a
process that is gone, and one that names another process (not signalled); a helper that never gets ready
(`--timeout`) and one that ends at once; the refusals while the switch is starting and while a return is under
way, and a return asked between the tool's look and the script that acts (refused by the script); `--lib` and `--dex` (the copy, both sums, the mode, `runtime.sha256` and `runtime.ids`, every runtime file
then the one its list names), a copy that is not the file sent, a file of the wrong kind, a file the staged
runtime does not have; `touch status` and `wake`, an IC that stays off, a phone without the node; `backlight
status` and `set`, the range; a return while a restart waits; the return afterwards (One UI's level back, the
helper ended, no session, the commands refused again).
What the stand-in cannot show: the real helper (`app_process`, surfaceflinger), the real `su`'s mount namespace
and SELinux domain, whether adb lets the command go while the helper it started runs, the real nodes' answers
(`tsp/enabled` reading `1` after `2,1`), the fork's real return after a restart. `todo_rust.md` section 6, item 6
has the order to try them in on the phone.
