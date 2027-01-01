# Android takeover and session health

[Boot guide](booter.md) · [Engine selection](architecture.md#engine-selection) · [Runtime settings](switches.md)

The procedures below include dated takeover tests. Use the [current safety rules](../CLAUDE.md#protect-the-return-to-one-ui)
for all changes. A historical memory target or test option is specific to the measured build.

[Return guard](#29-what-xnuhost-must-never-do-in-a-session) · [Takeover](#29d-the-android-takeover-session-modetakeover-port-opt-in-takeover-session-2026-11-23-default-on-s23s24s25s26-snapdragon-flagships-2026-12-06) · [Blocked host calls](#29c-a-host-call-that-does-not-come-back-and-a-stop-the-main-loop-does-not-see-fix-debugger-crosscall-panic-2026-11-23) · [USB](#29a-the-usb-gadget-in-the-log-srcusbrs-2026-11-13) · [Log fields](#29b-health-lines-one-sessions-log-part-by-part-2026-11-22)

## 2.9 What xnuhost must never do in a session

Protect the return path throughout the session.

- no `EVIOCGRAB` on any input device, and never on the side keys; the Volume Up + Volume Down chord is the fork's.
  One exception: `session-mode=takeover` (default on S23/S24/S25/S26 Snapdragon Galaxy flagships since 2026-12-06;
  opt-out via `session-mode=hosted`) grabs the native touchscreen `sec_touchscreen` alone (2.9d); a key device is never
  grabbed in any mode;
- keep hosted XNU threads out of realtime classes and at nice -10 or below in priority. For native sessions follow the [bounded iKernel exception](../CLAUDE.md#realtime-scheduling-exception).
- nothing leaves the mount namespace or the session's cgroup; no change to `oom_score_adj` (one
  exception, engine=ikernel: iOS's process tree is raised to 800, never lowered, so the OOM killer takes it before
  the GPU host, 2.10 step 4); no signal to a
  process that is not xnuhost's own (the factory kills only its own process group);
- nothing under `/sys/power`, no `reboot(2)`, no `sys.powerctl`: a guest's "back to One UI" is `XH_HALT_RETURN`;
- nothing that needs a clean exit: every helper is a child inside the cgroup and dies with it.

Two things outlive a killed session and are not xnuhost's files: `vm.max_map_count` stays raised until
the phone reboots, and wlan0 keeps GRO off and `disable_ipv6` 1 if xnuhost is killed before `wlan::close`
(neither breaks One UI's Wi-Fi: [hardware.md](hardware.md) section 3, "Return"; `bin/wifictl restore
SESSION/wifi.state` puts them back). With `wifi=tap`, the tap's routing rules and iptables chains stay until
`oneios-net.sh down` (the tap itself goes with the process).

## 2.9d The Android takeover: `session-mode=takeover` (port-opt-in-takeover-session, 2026-11-23; default on S23/S24/S25/S26 Snapdragon flagships, 2026-12-06)

The owner (2026-11-23): YMGPwcca/OneOS's Framework-takeover experiment, ported as an option "part of the iOS hosted
session / Android takeover option we have", for the speed that the iOS-first plan
([plan-ios-first-session.md](plan-ios-first-session.md), stages 2-4) gets later. Since 2026-12-06, `session-mode=takeover`
is the host-table default on Snapdragon Galaxy S-series flagships (`galaxy-s24-ultra`, `galaxy-s25-ultra`, `galaxy-s25`,
`galaxy-s25-plus`, `galaxy-s26-ultra`, `galaxy-s26`, `galaxy-s23`) in normal sessions (`mode=takeover`, `input=1`);
explicit `session-mode=hosted` in `xnuhost.conf` or `--set session-mode=hosted` overrides it cleanly, bench / `--no-input`
runs stay `hosted`, and non-matching / unknown / Exynos / Treble rows keep `hosted` as default.
The OneOS switch passes the mode it runs in to xnuhost, `--set session-mode=takeover` or (since 2026-12-08)
`--set session-mode=hosted`: a hosted switch (the app's takeover toggle off, no `session-mode=` line) keeps
SurfaceFlinger, and an xnuhost left on the row's `takeover` default took the display beside it (`display: not the DRM
master ... (os error 16)`, exit 2: issue #134's S24 Ultra, v0.1.64), so every switch with the toggle off failed on
these phones.

| Setting | Values | Default | Where |
|---|---|---|---|
| `session-mode` | `hosted` (iOS runs beside One UI), `takeover` (Android takeover) | `takeover` on S23/S24/S25/S26 Snapdragon Galaxy flagships and required on automatic profiles, `hosted` elsewhere | the command line (`--set session-mode=hosted\|takeover`), `xnuhost.conf` / `overlay/userland/xnuhost.conf` / `<stage>/config/xnuhost.conf`, or the host device table (`host_device.rs`; CLI and `xnuhost.conf` win over the table) |
| `takeover-stops` (2026-11-23, takeover-stages; `mediametrics` dropped from `default` 2026-11-28) | `default` (the switch's five: `cameraserver`, `mediaextractor`, `media.tuner`, `perfmond`, `wificond`), `none`, or names of `TAKEOVER_STOPPABLE` (those five, `mediametrics`, `netd`, `media`) separated by commas, each once | `default` | the image set's `xnuhost.conf` (the switch reads the last line there, then in `overlay/userland/xnuhost.conf`); xnuhost checks the word (`config.rs` `takeover_stops_ok`: anything else is a bad setting, so `--host-info --config` refuses it too) and names it in the takeover line; the stops are the switch's ([oneos/interface.md](../oneos/interface.md) 4a) |

What xnuhost does in `takeover` (the Rust runtime, rust-runtime 2026-11-23: `runtime/xnuhost/src/config.rs`
`Config::finish_with`, `input.rs`, `session.rs` and `session/board.rs`; on `main`'s C runtime `config.c`
`xh_config_finish`, `input.c`, `main.c`, the same rules and lines):

- **Refused at the start (exit 2) unless** `mode=takeover` (the OneOS session) and `input=1`. Since 2026-12-18 the host
  table does not refuse it. The rows with `takeover: true` (`runtime/bridges/hw/host_device.rs`: `galaxy-s24-ultra`,
  `galaxy-s25-ultra`, `galaxy-s25`, `galaxy-s25-plus`, `galaxy-s26-ultra`, `galaxy-s26`, `galaxy-s23`) are the phones
  where it was tested. On any other row, an unknown phone or `host-device=none`, the session runs and logs after the
  `session:` line: `warning: session-mode=takeover is not tested on this phone (NAME): it runs, but the touchscreen
  grab, the switch's stops and the way back may not work as on the tested phones (...)`. The grab below takes only a
  touchscreen named `sec_touchscreen`, so on a phone with another touchscreen Android keeps reading it. Until
  2026-12-18 such a phone was refused with `xnuhost: session-mode=takeover is not supported on this phone (NAME): ...`.
  A forced `host-device=NAME` is that row. On takeover-default rows, `mode=bench` and `--no-input` stay `hosted`
  unless `session-mode=takeover` is passed explicitly.
- **The touchscreen grab:** `touch-exclusive` turns on (unless `touch-exclusive=` was given): `EVIOCGRAB` of the native
  `sec_touchscreen` only (`input::exclusive_touch_allowed`; C `xh_input_exclusive_touch_allowed`), so nothing else on
  the phone reads it while iOS has it. The side keys are read as in every session and never grabbed (`input::start`'s
  `read_keys`, from `Config::reads_side_keys`; C `xh_input_start`'s; only the bench preview, `mode=bench` with
  `bridges=0`, leaves them out). The grab ends with `input::stop` (C `xh_input_stop`), any exit, a SIGKILL, and the
  `exec` of a restart in place (the fd is `O_CLOEXEC`; the kernel ends a grab with its file; the new image grabs
  again). In the Rust, `input::stop` releases the grab before it waits for the reader thread (a reader blocked in a
  guest device's lock, as in 2.9c, cannot keep the touchscreen from One UI until the stop path's 60 s limit), exactly
  once (whichever of the stop and the reader's end comes first; an atomic holds the descriptor); the stop path
  (`session.rs` `end_session`, run once, from the main thread or the stop watch) calls it, and so do the two failed
  starts after the input began (the boot's, the first vCPU's), which the C left to the exit. A grab that the kernel
  refuses ends the start (`input: touch-exclusive: EVIOCGRAB ... refused`), which is a return like any exit.
- Nothing else of xnuhost changes: the bridges, the CPU placement, the RAM, the display are the session's. The mode's
  other parts are the fork's (its stops of Android's services, the independent case and battery CPU caps, the chord
  and the in-place return, the restart only where that cannot work: [oneos/interface.md](../oneos/interface.md) 4a); xnuhost
  has nothing of them to put back. The RAM the stops free is in `MemAvailable` when xnuhost starts (the switch waits
  for each to end first), so `ram=auto` (2.2) gives the guest its share of it with no setting of its own; the
  headroom (`ram-session-reserve`) stays the measured one (below, "The RAM").
  The runtime switch applies the stricter of these two `scaling_max_freq` caps. The reversible case cap uses the
  Samsung `lrp` case sensor (or the board thermistor fallback): 45/47/50 C selects 80/65/50 % of each saved CPU
  policy's top by default. On the [Galaxy S26 Ultra SM-S948B](s26.md#s26-ultra-junction-caps-2026-12-16)
  with the iKernel junction monitor, `policy=s26-lrp` applies those percentages at 42/44/46 C
  on `lrp` only. The board fallback keeps the standard thresholds. On the Galaxy S25 SM-S931B
  (pa1q / SM8750), the runtime watcher uses battery only
  by default. Set `s25-case-cpu-cap=1` in the session config (for example, `oneios-tool phone conf set s25-case-cpu-cap=1`
  before switching) to opt in to `lrp` at 45/47 C (80/60 %). With no readable `lrp`, it stays battery-only.
  Set it back to `0` to return to battery-only for the next session. This does not affect the battery cap or
  change other models. Check `control/cpu-cap.log` for the active policy and clock readback. The case level cools
  down one step after 3 consecutive readings more than 2 C below that level's threshold. An unreadable or invalid
  sample resets the recovery streak without relaxing the cap. The independent battery cap retains 50/52/55 C
  at 80/60/60 % and its existing 2 C / 3-sample recovery
  for levels 1-2; **battery level 3 alone** requests `session/return.request` and holds its 60 % cap until return.
  A case-only level 3 is reversible and never requests return; if both caps are active,
  the lower percentage applies (for example, case level 3 caps at 50 % while battery level 3 still requests return
  with its own 60 % cap). The case and battery rules limit CPU clocks only, bounded by the saved top and
  hardware minimum. On SM-S948B the independent junction rule can further limit CPU and GPU clocks.

For a full Android identity without a named match, the line begins
`host-info: device=automatic takeover=untested engine=ikernel metal=required` followed by single-word
non-personal hardware tokens bounded under 400 bytes: `form-factor=slab|fold-book|fold-flip`,
`base=<row|none>`, `base-by=form-factor+soc|fold-family|soc|form-factor|none`, `gpu-probe=<accel|unknown>`,
`udmabuf=yes|no`, `panel=<WxH|unknown>`, `backend=samsung|treble`, `haptics=treble`, and (when readable)
`ram-mib=<MiB>`, `isa=armv8.3+-pac|armv8.1/8.2-nopac|armv8.0-nopac`, `soc=<soc>`, `platform=<platform>`,
`panels=<conn:mode,...>`, `backlight=<node:max>`, `wifi=<iface>`, and `touch=<name,...>`.
An automatic profile selects a similar reference row from the host table (for example, an unlisted Galaxy Z Fold8
`SM-F976` / `q8q` picks `galaxy-fold7` via `fold-family`) only for safe portable defaults (`hw-backend`,
`hw-backend-display=treble` when the primary DRM panel lives on a non-`card0` card or `gpu-probe=drm-amdgpu`,
`hw-backend-haptics=treble`, `hw-backend-fallback=1`, probed `panel-fallback` parsed from Android DRM sysfs modes
including refresh/interface suffixes such as `1080x2340x120xvi`, `1260x2800x60cmd`, and `1080x2340120hs` or the base
row's fallback, `sensors-hz=20`, and `ram-session-reserve=2048M`) and never inherits `takeover: true`, `gpu=2d`,
`clocks-top=oneui`, `boot-args-add`, `pen=auto`, `ipsw-profile`, `panel-rotate`, or brightness caps.
With `hw-backend-display=treble`, `drm_init` opens the first `/dev/dri/card0..7` with a connected built-in panel (the
Exynos Xclipse layout: `sgpu` on `card0` with no connectors, `exynos-drm` / `exynos-drmdpu` with `DSI-1` on `card1`;
Galaxy A57, #498/#551/#584). On any Exynos DPU KMS driver (`display::is_exynos_drm()`), iKernel also resets the CRTC
and its planes before the initial modeset and registers linear 4-byte SDR scanout framebuffers with `ADDFB2` width =
`stride / 4` while keeping `ImportedFb.width` / plane `SRC_W` at the visible frame width (`pkt.width`, matching
`CRTC_W` so non-scaling Exynos DPP planes do not reject flips with `ENOTSUPP` / errno 524; #589/#590; rollback
`ONEIOS_SCANOUT_FB_WIDTH_FROM_PITCH=0`) so padded gralloc strides such as 4352 on a 1080-wide panel do not shear
diagonally. If the opened card has no usable
connector, its one error line is `display: no connected KMS connector on
<card> (driver <name>, N connector(s): <id> <type>-<n> <reason> (<modes> modes), ...)`, or `0 connectors: a GPU-only
card`.
The switch prints `Host profile: host-info: ...` during preflight and selects DRM takeover.
For automatic profiles it checks known unsupported models and codenames, then runs
`ikernel-gpuhost --check-metal` for other devices while Android is still running. A known incompatibility
or a failed probe with a specific hardware Metal requirement missing produces
`PREFLIGHT REFUSED: ONEIOS_GPU_UNSUPPORTED`. The switch checks the driver output before truncating it
for OneOS. A timeout or a generic Reims initialization error also stops the switch, with its own diagnostic.
On success, the switch records `control/base/require-metal`
and passes `ONEIOS_REQUIRE_METAL=1` into xnuhost and the GPU host. If `xnuhost.conf` sets `host-device=none` while an
automatic launch is requested, the switch refuses with an explicit message pointing to `host-device=none`.
`ikernel_host::run::main` logs the `host:` line on every iKernel session, and `oneios-tool log summary` prints it
directly below `versions:`. Conflicting hosted, 2D, and disabled or custom GPU-host settings fail setup. Missing
hardware readiness ends startup before iKernel launches. See [automatic profile graphics](gpu.md#automatic-profile-graphics)
(panel mode parsing, multi-card Exynos DRM fallback/reset, and `--check-metal` preflight are host-tested only).

`xnuhost --host-info [--host-device ...] [--host-props FILE] [--config FILE]` prints one line and exits 0 (2 for a
`host-device=` that names no row), without an image: `host-info: device=galaxy-s24-ultra takeover=yes (matched by
ro.product.model=SM-S928B)`, or `host-info: device=none takeover=untested (unknown phone; read: ...)` (`Config::host_info_line`;
C `xh_config_host_info`). `takeover=yes`: the takeover was tested on this phone (its row has `takeover: true`).
`takeover=untested`: any other row, or no row. The takeover runs there too, with a warning: the switch prints
`Warning: Android takeover is not tested on this phone`, and the session logs `warning: session-mode=takeover is
not tested on this phone (NAME): ...` after the `session:` line. Runtimes up to 0.1.94 printed `takeover=no` there
and refused it, and the switch still refuses `takeover=no`, because that xnuhost would refuse the session. The fork's
switch asks it before it stops anything; a runtime from before this has no such option (exit 2, `unknown or
incomplete argument`), and the switch then refuses the takeover.

Log lines (only in this mode; a hosted session's log has none of them): after the `host:` line `session: Android
takeover (session-mode=takeover; galaxy-s24-ultra allows it): the native touchscreen is grabbed for iOS; the side keys
are read, never grabbed; Android's services stopped by the switch: takeover-stops=default; the switch's CPU cap, its
stops and the way back are the OneOS fork's` (`takeover-stops=` as given, else `default`); `hw: touch: ... exclusive touch requested (session-mode=takeover: sec_touchscreen grab,
the side keys read and never grabbed)`; `input: touch-exclusive: sec_touchscreen grabbed (session-mode=takeover; the side
keys are read, never grabbed); Android input hidden until release`; at the stop `input: touch-exclusive: sec_touchscreen
released to Android`. (The bench preview's grab line says `grabbed for the bench preview`.)

**`xnuhost --prop-wait SECONDS NAME=VALUE...`** (takeover-stages, 2026-11-23; `runtime/xnuhost/src/propwait.rs`, run
by `session::main` before anything of a session, in both modes). The OneOS stop loop's wait (stage 2a of the plan): it
keeps zygote, zygote_secondary, the boot animation and the takeover's stops stopped, and until now ran three `getprop`
every 0.2 s for the whole session, 15 processes a second. Now it runs this with `init.svc.NAME=running` for each of its
names and 60 s: bionic's property area, read as `getprop` reads it (`__system_property_find`,
`__system_property_read_callback`), and a futex wait on the area's serial (`__system_property_area_serial`,
`__system_property_wait` with no prop_info), which init raises with every property it sets. So there is no process
and no wakeup while no property changes; a change of any property wakes it for one look at its names, and a property
set between the look and the wait ends the wait at once (the serial is read before the look). Exit 0 with each name
that holds on stdout, 1 when the time passed, 2 for a bad command line (SECONDS 0-3600, 1-32 pairs, a name of
letters, digits and `._-@:`, a value of at most 91 bytes) or a build without the property area (the host's). It sets
nothing and signals nothing, and ends with the shell that started it (`PR_SET_PDEATHSIG` SIGKILL; it exits 1 at once if
that shell is already gone). An xnuhost from before it exits 2 (`bad value for --prop-wait`): the loop then looks
once a second.

**The RAM in `takeover`** (stage 4 of the plan, judged 2026-11-23). The switch's stops come before xnuhost and it waits
for each to end, so what they held is in `MemAvailable` when `ram=auto` reads it (2.2): each MiB adds about 0.93 MiB
to the guest, through the same formula as `hosted` (no fork of it; the ram helpers keep changing its task terms on
`main`). The headroom `ram-session-reserve` (1536 MiB with the lock) is not lowered for the mode: it is the host's
swap-in floor measured on 2026-11-23 (31-42 MB/s of swap-in at 1077-1265 MiB available, under 0.2 MB/s from 1503 MiB
up), and that working set is surfaceflinger, the composer, the display helper, xnuhost's code and the image's page
cache, none of which the takeover's stops end. The stops are idle daemons (no working set to make room for). The
headroom can go down with stage 3 (surfaceflinger, the composer and the helper gone), from a takeover session's own
`memory:` lines. The proof lines: the switch's `Android takeover: stopped ...; host MemAvailable A -> B MiB`, then
xnuhost's `memory: ram=auto: host MemTotal ... MemAvailable B' MiB; the guest gets N MiB`.

**More RAM in the takeover (takeover-ram, 2026-11-23).** The owner (2026-11-23 21:30): "We need at least 10 GB of RAM
for iOS. Find ways to do it", in `session-mode=takeover` only. What the logs say (`out/session-logs/2026-11-23-mac-takeover/`,
the session of 21:11, 4608 MiB locked, before the trim):

- RAM chips 12 GiB; Linux MemTotal 11,084 MiB (the rest is the firmware's carve-outs). The switch: `Android takeover:
  stopped cameraserver mediaextractor mediametrics wificond ...; host MemAvailable 6933 -> 8441 MiB` (system_server's
  late end may be in that too [guess]). xnuhost's start: MemAvailable 8,458 MiB, so 2,626 MiB of MemTotal is the kernel, the kept
  services, zram's pool (547 MiB of Android's pages swapped) and caches MemAvailable does not count: nothing named them
  (the start line of 2.2, "The host's breakdown", names them from the next boot).
- 6 s after the start, the guest held and locked: MemAvailable 3,412 MiB, 438 MiB beyond the guest's 4,608 (9.5 %: the
  hold, the display helper's start, the boot's first host buffers). The lowest: 2,172 MiB at 126 s, page tables 662
  MiB (57 at the start); then 2.3-2.5 GiB with page tables 337-478 MiB. KGSL's own memory 2.1 MiB (`kernel 2166784`,
  `kernel_max 2363392`); `imported_mem` 2.2-2.4 GB is the GPU's blobs, inside the guest's RAM.
- With the trim (07b10a8) the same start gives `ram=auto` (8,458 - 1,536 - 256 - 850) / 1.07 = 5,435 -> **5,376 MiB**.

**10 GB locked does not fit on this phone.** 10 GB (9,537 MiB) locked needs, with today's terms, 9,537 x 1.07 + 850
(tasks) + 256 (GPU) + 1,536 (headroom) = 12,847 MiB of MemAvailable at the start, and even with every term cut hard
(headroom 512, tasks 400, GPU 64, hold 3 %) 10,799 MiB: MemTotal is 11,084, and the kernel's own share (its page
array for 12 GiB alone is about 190 MiB, the slab, stacks, zram's pool) never leaves it. 10 GiB (10,240 MiB) is more
than MemTotal less any kernel at all. What is possible:

| Way | Switch (default) | What it gives | State |
|---|---|---|---|
| A1. The caches, the page pools, zram's free space: `sync`, `drop_caches` 3 (it runs every shrinker: the dma-buf heaps' and KGSL's pools, the slab, zsmalloc's compaction) and each zram device's `compact`, after the stops, before xnuhost | `takeover-reclaim=1` (on; `0` off) | what MemAvailable did not count before; its line measures it: `Android takeover: caches dropped, zram compacted on N device(s) ...; host MemAvailable A -> B MiB, MemFree .., zram's RAM .., dma-buf heap pools ..`. [U] until a boot, 50-300 MiB [guess] | built; nothing to put back |
| A2. More stops: the kept services that no bridge uses | `takeover-stops=` (names to add to `TAKEOVER_STOPPABLE` after a boot) | the start line's process list names them with their anonymous memory and swap | the list is the next step: the start line (or `phone procs --sort mem`) first |
| A3. Stage 3: surfaceflinger, the composer and the display helper stopped (`display=drm`) | (not built) | their anonymous memory (the start line names it; 150-300 MiB [guess]) and a lower headroom (their working set is in it) | plan only: [plan-ios-first-session.md](plan-ios-first-session.md) 5b, 3b-3d |
| A4. zram's pool | none | the pool shrinks only as the kept services' swapped pages are freed (the stops) and by A1's compaction; a pool cannot be made smaller with pages in it (a `disksize` change needs a reset, which drops them). Writing its pages out needs a `backing_dev` (the start line prints it) | nothing more to build |
| A5. logd's buffers, CMA, Samsung's RBIN | none | logd: in the process list; CMA pages take the memfd's movable pages, so no loss; RBIN: the start line's `Rbin*` keys say how much there is; no switch of this tree gives it back | measured only |
| B1. The headroom (1,536 MiB, the host's swap-in floor of 2026-11-23) | `takeover-swappiness=N` (`keep`) | with a low swappiness the host drops page cache before it swaps the kept services, which is what the floor was; then the headroom can go down (Integrate's `ram-session-reserve` for the takeover, from a takeover boot's pressure and swap-in lines): 256-512 MiB [guess] | built, off |
| B2. The tasks (850 MiB with the trim) | `task-trim` | the trim's `tasks: trim:` line measures awake and trimmed tasks | on main's way (fix/task-trim) |
| B3. Holding the RAM (7 %, 376 MiB at 5,376) | - | the hold line (`memory: holding the guest's RAM: ... by user`) names it | measured from the next boot |
| B4. The GPU's 256 MiB | `ram-gpu-reserve=` | KGSL's own is 2.1 MiB; the blobs' udmabuf tables about 1 % of 2.2 GB [estimate]: 128 MiB would do [estimate] | not changed (the task cost was derived with the 256 in it) |
| C. A guest larger than what fits, the top backed on demand | `ram-ondemand=1` (**off**) with `ram=SIZE` | iOS is told SIZE; the host holds only what iOS uses, each page locked as it comes in; iOS fills it within minutes (its file cache), then the valve (the host swaps iOS) or the OOM kill of xnuhost (the return) | built, off: the owner decides (2.2, "On demand") |
| Inside the rule: iOS told more than its RAM | `ram-view=10G` or `auto` (**off**) | iOS's own compressor holds up to twice the RAM's pages, never the host's swap (2.2, "The memory view") | built 2026-11-15, not yet proven on a phone |

**The largest guest (D), with the fixed, locked RAM kept** (each line `(MemAvailable - headroom - GPU - tasks) / 1.07`,
in 256 MiB steps; [estimate] until the next boot's lines measure the gains): today with the trim 5,376 MiB; with A1
and A2 at +300 MiB, B4 at 128 and B1 at 1,280: (8,758 - 1,280 - 128 - 850) / 1.07 = 6,074 -> 5,888 MiB; with stage 3
too (+250 MiB, headroom 1,024): (9,008 - 1,024 - 128 - 850) / 1.07 = 6,547 -> **6,400 MiB**, about 6.3 GiB. The bound
with nothing of Android left but the kernel (1.0-1.5 GiB [guess]): about 8 GiB. With C the guest can be 9.5 or 10 GiB,
but only what fits (the figures above) is safe: past it iOS is swapped or the session ends. With `ram-view=10G` over a
locked 5.4-6.4 GiB, iOS's apps get a 10 GiB device's limits and its compressor's room (at 2-3:1 [guess] 9-12 GiB of
pages) without the host swapping anything: the way to "10 GB for iOS" that keeps the rule.

The three keys (`takeover-reclaim`, `takeover-swappiness`, `ram-ondemand`) are rows of [switches.md](switches.md) and words of
the `switches:` line. The proof lines for the next takeover boot (the Mac): the switch's `Android takeover: caches dropped ...` line (A1's
MiB); xnuhost's `memory: the host at the start ...` (A2, A5: the processes and the kernel's parts),
`memory: holding the guest's RAM: ...` (B3), `tasks: trim: ...` (B2), and at the stop `memory: the host at its lowest
MemAvailable ...` (the peak by user). A boot with `takeover-swappiness=20` in `overlay/userland/xnuhost.conf` then
gives B1: `Android takeover: vm.swappiness 100 -> 20 ...`, the pressure and `thermal:` swap-in figures at the lowest
MemAvailable, and the return's `vm.swappiness back: 100`.
Host tests: `config::tests::session_mode` (the two words, the image set's and the command line's, the takeover line naming
them, words refused), the fork's `OneiosScriptTest.theTakeoversMemoryStepsAndTheReturnPutsSwappinessBack` (the default
steps on a fake phone's nodes and their line, `takeover-reclaim=0`, `takeover-swappiness=20` saved, written and put back
by the return, words that change nothing) and its order check (the steps after the stops, before the stop loop; the
return's put-back on both of its ways). **Not run on a phone.**

Tests. The C runtime (`runtime/xnuhost/tests/test_xnuhost.c` `test_session_mode`, on `main`, on the build laptop,
2026-11-23: 14325 checks, 0 failed): the table (only the two rows), hosted equal to no setting, takeover on both phones
with the grab on, `touch-exclusive=0` kept, refused on the S25 Ultra, an unknown phone, `host-device=none`, the bench
and `--no-input`, the image set's setting and the command line over it, every `--host-info` line. The Rust runtime
(rust-runtime, the build laptop, 2026-11-23): `cargo test -p xnuhost config::tests::session_mode` carries every one of
those cases over, plus the refusals' texts, `touch-exclusive=0` after `session-mode=`, the bench preview's keys left
out, the mode's lines and a property file that cannot be read for `--host-info`; `input::tests::the_grab_lines_and_one_release`
checks both grab lines and that the release runs once. `oneios-tool`'s `host.rs` mirror checks each row's `takeover`
against `host_device.rs` (`table_matches_the_bridges`). Not run on a phone. takeover-stages (the build laptop,
2026-11-23): `config::tests::session_mode` also checks `takeover-stops=` (the words it takes and refuses, the image set's
line and the command line's, the takeover line naming it, `hosted` with it, a bad word in the image set refused), and
`propwait::tests` (6) the command line, a property that holds at once, a wait that looks again only after a change, the
time passing, a property that appears later, and the host build's exit 2. `--prop-wait` on bionic's area is **not run
on a phone yet**.

## 2.9c A host call that does not come back, and a stop the main loop does not see (fix-debugger-crosscall-panic, 2026-11-23)

**The fault.** Two phone boots of v0.1.16 (kernels `776f6c56613a` and `81b85dd4`, 2026-11-23) froze about 6 minutes
in, the same way. The guest panicked: `panic(cpu 0 caller ...): DebuggerXCallEnter>Debugger synch pending on cpu 1`
(the second boot: `cpu 1 ... on cpu 2`). A user process took a stackshot (`stack_snapshot_with_config`: spindump,
ReportCrash), the debugger's cross-call went to every CPU, one vCPU did not answer within `debug-ack` (about 5 s,
hosted 0017), and a stackshot does not go on without every CPU, so the kernel panicked. The panicking vCPU called
`halt` and waited in `pause()` (its wchan `sigsuspend`), six vCPUs spun in the debugger's wait loops (690% of 800),
and xnuhost never exited: the session stayed frozen until the user's chord.

**The cause** (from the logs, `out/session-logs/2026-11-23/boot-0.1.16/` and `boot-edge/`). The vCPU that did not
answer (wchan `futex_wait_queue`) was not in the hand-off to an iOS thread: it was inside a host call, in the
virtio-media device's handler. The guest's `VIDIOC_STREAMON` opened an encoder session; `maybe_open_encoder` called
the helper backend's open on the vCPU, with the device's lock held; `helper_open` started `oneios-encoder` (its
receive thread is the thread named after the vCPU that waits in `read()` / `unix_stream_read_generic`: the encoder's
socket is xnuhost's only `SOCK_STREAM` one), sent the OPEN and waited in `pthread_cond_wait` with no limit. The helper
never answered (MediaCodec's open did not come back in it: why is not known yet; the next boot's `encoder: the
helper ... (state ..., waiting in ...)` line says where it waits). A vCPU in a host call takes no interrupt, so that
vCPU stayed deaf for 80-90 s, until the stackshot. Meanwhile xnuhost's main loop reached its 60 s virtio report,
which took every device's lock in turn and waited for ever in the media device's: its 30 s and 60 s lines (`perf:`,
`memory:`, `tasks:`, `virtio:`) end at 24391 s in the first boot and 25871 s in the second, 78 s and 92 s before the
panic. So the main loop never saw the halt's stop either.

**The fixes.**

- The encoder's helper backend never waits for the helper without a limit (`runtime/bridges/encoder/README.md`): the
  HELLO and each write 1 s, an open's reply 2.5 s (under `debug-ack`). A helper that misses one is killed and the next
  open starts a new one (twice a session at most; then VideoToolbox keeps its software encoder). The stop kills the
  helper.
- The virtio health report (`xh_core::virtio::Registry::health`, `runtime/core/src/virtio.rs`; the C's
  `xh_virtio_health`) never waits for a device's lock (`pthread_mutex_trylock`): a device held for 2 s or longer by
  one request is said once per hold, with the vCPU in its handler, and again when it is free: `virtio media#0: held
  by a request on queue 0 for 78 s (cpu1 in its handler): the guest's next access to the device waits for it` /
  `virtio media#0: free again: the request that held it ended after N s` (a device thread's `Virtio::lock`, the C's `xh_virtio_lock`:
  `held by a device thread for N s`, or `held by cpuK` when a vCPU holds it). One clock read (the vDSO's) per queue
  notify. A held device's bad chains count as last seen (the C left them out of the sum, so that report's `bad chains
  +N` wrapped and the next said them again).
- **The stop watch** (`src/session.rs`, `watch`; the C's `main.c`): a thread (`xnuhost-stop`), started before the vCPUs,
  waits in a futex for the first `session::stop` (the C's `xh_stop`), then in a condvar. When the main loop has not
  left its loop 3 s after the stop, it says `stopping: the main loop did not take the stop (WHY) in 3000 ms: it waits
  in STEP; the stop path runs from the stop watch` (STEP: the loop's step, e.g. `the virtio report`), logs where each
  vCPU is (the SIGQUIT lines), and runs the stop path from another thread (`xnuhost-end`); only one thread runs it (`end_session`). In the Rust
  the session's state the stop path needs is behind locks the main loop holds only around its own ticks (`SESSION`,
  and `BRIDGES` apart, so the bridges are closed even while the main thread is blocked in a memory or USB report);
  when the main thread holds the session the stop path says `stopping: the main thread holds the session (STEP): its
  memory and USB lines at the stop are left out` and goes on.
  When the stop path has not ended 60 s after the stop: `stopping: the stop path did not end in 60 s (it is at:
  STEP): exit N now` and `_exit(N)`. So a guest panic always ends the session with exit 4, its log written, and the
  fork's way back runs.
- The halt host call (`src/hostcalls.rs` `halt`) says a panic: `guest panic: the kernel halted on cpu0 (code 0,
  panic()): ending the session` (codes: 0 `panic()`, 1 a start-up check, 2 a fatal kernel fault, 3 a panic while
  panicking).
- The hand-off's kick (section 2.6) was sent once and its result not looked at. A vCPU whose iOS thread is not back
  200 ms after the kick now sends it again (`src/task.rs` `thread_run`) at each futex step while its line is up; a
  refused `tgkill` (a full queue of real-time signals) is said once (`tasks: the kick of pid N tid T (vCPU K's interrupt) was refused: ...`), and the
  perf line counts the second kicks (`kicks of iOS threads sent again N (not back 200 ms after the first)`). Not seen
  in these boots; it keeps a lost kick from leaving a vCPU deaf the same way.

**Tests** (build laptop): `make -C runtime/xnuhost test` (`test_health_held`: a handler that blocks on another
thread; the report comes back, says `held by a request on queue 0 ... (cpu1 in its handler)` once, and `free again`
after; and check-arm64's test kernel, `test_xcall`: vCPU 1 hands off to an iOS thread that spins in user code and
never traps, so it waits in the hand-off's futex as the phone's vCPUs did; vCPU 0 sends it SGI 7 as the debugger's
cross-call does, 20 times, and each must be taken within 500 ms: `cross-call to a vCPU in the hand-off: taken 0x14 of
20, slowest (us) 0x...`), `make -C runtime/bridges/encoder test` (`test_hung_helper`: the stand-in's open hangs in the helper process
(`ONEIOS_ENCODER_STUB_HANG_OPEN`); the open comes back in its limit, the helper is killed, a new one works, after two
hangs no helper starts). Results on the build laptop, 2026-11-23: `xnuhost tests: 14269 checks, 0 failed`, `TESTKERNEL: all
passed` under qemu-aarch64 with `cross-call to a vCPU in the hand-off: taken 0x14 of 20, slowest (us) 0x146` (326 us),
`test_encoder: 218/218 checks passed`, `runtime/host-tests.sh` exit 0, the oneios-tool crates' tests 0 failed. The stop
watch and the second kick have no host test of their own (a host test that stops
the process would need a fork of xnuhost's main; not done). Those were the C's. **The Rust port** (branch
rust-runtime, 2026-11-23, build laptop): `cargo test -p xh-core virtio::` (`health_held`, the C's `test_health_held`
case for case, and `held by cpu1 for 0 s` for a device thread's `Virtio::lock`; `health_held_keeps_bad_chains`, the
C's wrapped `bad chains +N`), `cargo test -p xnuhost` (`session::tests::the_main_steps_texts`: the steps' texts and
the 3 s / 60 s limits), `cargo test --workspace --locked` exit 0, `cargo fmt --all --check` and `cargo clippy
--workspace --all-targets -- -D warnings` clean, and `runtime/xnuhost/check-arm64.sh smoke check` with the static Rust
xnuhost under qemu-aarch64: all three boots passed, `cross-call to a vCPU in the hand-off: taken 0x14 of 20, slowest
(us) 0x137, mean (us) 0x7a` (311 us, 122 us). The Rust stop watch and second kick have no host test of their own
either (the same reason). **Phone:** the lines to look for in the next boot that
opens an encoder session are `encoder: helper ... (pid N)`, then either `encoder: session N: HEVC ...` or `encoder:
the helper (pid N) did not answer an open in 2500 ms (...): killed (1 of 2)`, and never a `virtio media#0: held by`
line longer than 2-3 s.

## 2.9a The USB gadget in the log (`src/usb.rs`, 2026-11-13)

The [opt-in native USB mux](usb.md) adds a FunctionFS interface to the adb gadget during iKernel takeover.
The [switch watcher](port-handoff/usb-watcher.md) shares one shell sample of the UDC and cable attributes
between its state and repair checks. On an SM-S928 takeover, if the original Samsung `sec_charging,adb`
composite remains unbound after re-arming and a rejected rebind, the second existing attempt can request
adb alone. The saved One UI configuration remains the return target. This recovery is host-tested only.
Outside this option xnuhost never opens, writes or binds anything of USB, the USB gadget, configfs, Type-C or power supplies but
the battery and thermal bridges' reads of named files of `/sys/class/power_supply/battery` and of `online` of
`usb`, `ac`, `wireless` and `pogo` there (read only; checked in the sources, 2026-11-13), and it sets no property. Keeping
adb on the gadget through a session is the fork's (`oneos/interface.md`, "USB and adb during a session"). What
xnuhost adds is a line that says when the gadget changed, so that a session's log shows when adb's USB function,
or the controller under it, went away (phone, 2026-11-13: a cable plugged in during an iOS session, and the Mac saw
no USB device at all):

```text
usb: state <sys.usb.state>, config <sys.usb.config>, UDC <sys.usb.controller> <its state>
                                     at the start, whenever one of the four changed, and " (at the stop)"
usb: state mtp,adb, config mtp,adb, UDC a600000.dwc3 configured            (a cable to a computer, adb up)
usb: state mtp,adb, config mtp,adb, UDC a600000.dwc3 not attached          (no cable, or one that never enumerated)
```

The properties are read from Android's property area as bionic does: `__system_property_find` until the
property exists (the `prop_info` then stays where it is), its `__system_property_serial` on each poll, and
`__system_property_read_callback` for the value only when the serial changed. The UDC's state is the one named
file `/sys/class/udc/<sys.usb.controller>/state` (the kernel's `usb_state_string`: `not attached`, `powered`,
`default`, `addressed`, `configured`, `suspended`); the controller is found by that property's name, used only
when it is one path component, and `/sys/class/udc` is never listed. The main thread polls every `usb-log`
seconds (3; not a realtime thread; three serials and one small file a poll). A value that is not there reads
`(none)`, a state file that cannot be read `(unreadable)`, a controller that is not a plain name `(not a name)`.
On the PC (no property area: the host build, or the Android binary under qemu-aarch64) the line is
`usb: state (none), config (none), UDC (none) (unreadable)`, once.
`usb_line` in `src/usb.rs` (`test_xnuhost`'s `test_usb` in the C, ported case for case) checks it with a stand-in property source and state file: the first line, nothing
logged or read again while the serials and the file stay, a change of the file alone and of one property, a value
read only through its serial, a property that goes away, a controller name that is a path (`../../../proc/self`:
its file is never opened), and `usb-log`'s default and range. **Not run on the phone yet.**

## 2.9b Health lines: one session's log, part by part (2026-11-22)

**The switches line (2026-11-23).** Right after `versions:` xnuhost writes `switches: KEY=VALUE ... (docs/switches.md);
all at their defaults` (or `not at the default: KEY ...`): every switch of [switches.md](switches.md) as this session
runs it, the kernel ones as the boot-args name them. The logger caps the line at 1023 bytes.
`cpu-ui-hold-ms` and `frame-gap-probe` are near the beginning so a phone A/B can verify both
effective settings. Tests include `config::tests::the_switches` and `separate_user_config_precedence_and_fallback`.

The goal: any boot problem can be traced from one session's `xnuhost.log`. Each part of the boot and the session
writes a cheap lasting line that says its state: once per event, or a count every 10-60 s that is printed only when
it moved. `oneios-tool log summary xnuhost.log` (tools/oneios-tool/README.md, "log") reads them back on one screen:
the boot's stages and their times, then each part's count of lines, its last line and its first problem;
`--since T` / `--last S` narrow it to a window. `oneios-tool log timeline` lists the same stages among the other
milestones.

**The versions line** (2026-11-23, v0.1.19; `imageset::versions_line`, logged by `session.rs`). Right after
`xnuhost: session ABI` and when the session ends, xnuhost writes which runtime, kernel, image, app and
engine made the log:

```text
versions: runtime 0.1.19 (git 973e8f7a1b2c), kernel xnu-12377.121.6-ios-27.0.1-24A446-c889b14b24f3, kernel.kc a28fedfdf524, image iOS 27.0.1 24A446 format 1, app versionCode 209, engine xnu
```

`runtime` and `git` (12 hex, ` dirty` when the package was) are `version` and `git.commit` of the runtime's
`runtime.json` (beside `bin/`, `--runtime`); `kernel` is its `kernel.build_id`. `kernel.kc` is the first 12 hex of
the SHA-256 that the image's `manifest.json` lists for its `kernel` file (the staged one: `phone manifest --stage`
writes it; xnuhost does not hash the 100 MB file at the start); `image` is the manifest's `os`, `version`, `build`
and `format`. `app` is `ONEIOS_APP_VERSION_CODE`, which the OneOS fork's root switch verb sets to the app's
versionCode (the fork's docs/oneios.md "Session flow", from app 0.5.80 (209)); `app unknown` without it (a bench run,
the scripts of app 0.5.78 and before). Each value that cannot be read (no file, not JSON, a value with a character
other than `[A-Za-z0-9._+,-]`) is `unknown`, `none` a runtime or image that says it has no kernel; the line never
stops the session. The engine is the effective runtime (`xnu` or `ikernel`), even when both use takeover mode.
The two JSON files are read once, at the start (at most 4 MiB each). `oneios-tool log summary`
prints the log's last versions line as its second line, or `versions: no line`. Tests:
`imageset::tests::the_versions_line` (the line from files as `runtime/package.sh` and `image manifest` write them,
missing and bad files), `oneios-log`'s `summary_names_the_versions` (a whole log, a tail, two different lines).

**Boot stages** (summary's `stages:`; the first line that shows each): xnuhost starts (`xnuhost: session ABI`), the
RAM is held and locked (`memory: the guest's RAM is held:`), the kernel starts (`cpu0: entering the kernel`, the
guest's `Darwin Kernel Version`), BSD root (`BSD root:`), launchd is loaded (`load_init_program: attempting to load
/sbin/launchd`) and writes its first line (`com.apple.xpc.launchd|`), the first virtio driver is up (`virtio NAME:
the guest's driver is up`), SpringBoard and backboardd are first seen (the first guest line that names them: no line
of their own, see "Still missing"), backboardd opens the framebuffer (`oneios-display: framebuffer opened by
backboardd`), the first swap (`oneios-display: swap 1`), the guest's first frame (`display: the guest's first frame
of its own`), guest ready (`guest ready:`), the first gesture (`input: touch:`), and the end (`exit N`,
`stopping:`, a panic, or none: the session still ran or xnuhost was killed).

**The inventory** (from `out/session-logs/2026-11-22/kbd-debug/xnuhost.log` and `gpu-debug/xnuhost-*.log`, iOS's own
log `kbd-debug/ioslog-last.txt`): the part, the line that shows its state, how often, and whether it was there
before this change.

| Part | The line | How often | Before | Now |
| --- | --- | --- | --- | --- |
| xnuhost start, the host phone | `xnuhost: session ABI`, `host:`, `hw: NAME: backend`, `placed:` | once | present | present |
| which runtime, kernel, image and app (2026-11-23) | `versions: runtime ... app ...` | at the start and after `stopping:` | **missing** | present |
| RAM held and locked, host memory | `memory: the guest's RAM is held: ... locked`, `memory: host MemAvailable ...`, `memory: fixed RAM: ...` | once; 30 s | present | present |
| kernel start | `cpu0: entering the kernel`, guest `Darwin Kernel Version` | once | present | present |
| BSD root, launchd | guest `BSD root:`, `load_init_program:`, `com.apple.xpc.launchd|... Doing boot task` | once each | present (launchd's console lines end with its boot tasks) | present |
| launchd jobs that crash-loop or are disabled | none on the console: launchd writes them to logd | - | **missing** | still missing in xnuhost.log (`oneios-tool ioslog` reads them from the Data store after the session); the host side now counts them: `tasks: 60 s` and `tasks: pid N died on its own` |
| iOS processes as Linux processes | `tasks: pid N (tid T): trap kind ...` (the first 64 fatal traps) | per event | partial: no counts, nothing for a task process that died by itself | `tasks: 60 s: +N made, +N ended by the kernel, +N died on their own, +N fatal traps, +N refused; live N (most N)` (60 s, when moved); `tasks: pid N died on its own (wait status 0x..: signal N), not asked by the kernel` (per event, the first 32) |
| backboardd, SpringBoard | the first guest line that names them | - | indirect | indirect ("first seen") |
| the first frame, ready | `display: the guest's first frame of its own: ...`, `guest ready: ...` | once | present, **wrong with direct frames** (below) | fixed |
| display | `display: 10 s: N frames copied by the helper ... N not answered within 100 ms`; host copy: `display: 10 s: flushes N, copy mean X us max Y us (Z MiB)` and `display-damage: mono_ms=M window_ms=W blob_full=F blob_partial=P blob_invalid_or_empty=I` | 10 s | present | present (+ `display-damage:`) |
| one frame end to end (2026-11-24) | `frame: 10 s: N guest frames ...; ms p50/p95/max: interval ...; flush -> the next frame's first GPU submission ...; first submission -> flush ..., of it GPU ... and retired -> the guest's flush ...; the helper's answer ...; touch -> next flush ...` (`src/frame_path.rs`, docs/gpu.md 2.5a) | 10 s while the guest draws | **missing** | present |
| GPU | `gpu: 10 s ...`, guest `oneios-gpu-report: 10 s` and the other `oneios-gpu-*` lines | 10 s | present; drm2kgsl's facts were `xnuhost E` lines (below) | `xnuhost I` |
| CPU, the trap path | `perf:`, `cpuN:`, guest `oneios-cpu: 10 s`, `oneios-top:` | periodic | present | present |
| thermal | `thermal: 30 s: host CPU ...; battery ...; case ..., SoC ...` | 30 s | present | present |
| disks, the Data store | `disk N: PATH, SIZE, role ROLE` (once), `disk NAME: 30 s: ...`, `disk N: 61 s: ...`, `disk NAME: a flush took N ms` | once; 30/60 s; per event | present | present |
| the Data store's file system in iOS | Apple's own `nx_mount`, `apfs_*` console lines; `oneios-tool ioslog health` afterwards | per event | indirect | indirect |
| virtio queues (stuck or full) | none | - | **missing** | `virtio: 60 s: gpu#0 q0 +N q1 +N, input#0 q0 +N, blk#3 q0 +N (in flight N)` (60 s, when moved: chains returned in the span); `virtio NAME: queue Q: N chain(s) in flight and none returned in 60 s (...)`, `virtio NAME: queue Q: N chain(s) posted by the guest and not taken in 60 s`, `virtio NAME: queue Q returns chains again (after N s)` (once per episode); `virtio NAME: the guest's driver is up (features 0x.., N queue(s) ready)`, `... set FAILED`, `... reset by the guest's driver (it was up)` (per event) |
| input: the host's evdev | `input: /dev/input/eventN "NAME" ...` (once), `input: touch: N frames ...; merged M ... the guest's next frame N ms after the touch-down` (per gesture), `input: NAME: events dropped by the kernel` | per gesture | present, **wrong with direct frames** (below) | fixed (+ `merged`) |
| input: the side keys | none | - | **missing** | `input: power key down: to the guest (N event(s) waiting for its buffers)` (each press and release, no autorepeat) |
| input: the virtio-input backlog | none: the oldest event was dropped without a word | - | **missing** | `input: NAME: the guest posted no event buffers for 1024 events: the oldest are dropped until it does`, `input: NAME: the guest takes events again (N lost since the boot)` (once per episode) |
| input: the guest's HID to backboardd | guest `oneios-hid: touch screen: N virtio-input events, N frames, ... N HID reports`, `... queued for the service's client(s), N dropped`, `oneios-hid: buttons: N user client(s) ... (pid 53, backboardd)` | periodic, per event | present | present |
| Wi-Fi | `wifi: ...` (each step), guest `ONEIOS WIFI: 60 s: ...` | per event; 60 s | present | present |
| audio | `audio: on: helper ...`, the helper's `oneios-audio: speaker open/running/closed ...` | per event | present | present |
| haptics | `haptics: on: ...`; `haptics: counters: ...` at 16, 32, ... effects and at the stop | stop | partial: nothing during a session that ended by a kill | `haptics: 60 s: +N requests (+N vibrate, +N stop, +N impacts), +N played, +N failed` (60 s, when moved) |
| camera | `camera: helper ...`, `camera: the helper has N cameras`, `camera: iOS is told of ...` (the tree's camera nodes), `camera: cameracaptured is not told of the VM ...`; the helper's counters at its stop | once | start only | unchanged |
| video encoder | `encoder:` and the helper's lines when iOS uses it | per event | none in these logs (not used) | unchanged |
| Bluetooth | `bluetooth: on: ...` | once | start only | unchanged |
| battery | `battery: on: ... read every 3000 ms while iOS listens`; the host's battery in `thermal: 30 s` | once; 30 s | start only | unchanged |
| brightness | `brightness: iOS's display on/off ...`, `brightness: panel on: ...` | per event | present | present |
| the guest's memory pressure | guest `oneios-mem: free N MiB ...`, `memorystatus: sending ... SIGKILL` (jetsam) | periodic; per event | present | present (summary counts the kills) |
| USB | `usb: state ...` | on change | present | present |
| the return | `return: ...`, `stopping: ...`, `wifi: wlan0 given back`, `memory: the guest's RAM: ... gives all of it back`, `exit N`; after the exit the fork's `switch.log` | once | present | present |

**Three wrong readings, fixed with the lines (2026-11-22).** All three were in the kbd-debug session:

1. *Touch to frame with direct frames.* Since the display helper copies frames itself from guest RAM (the direct
   path, `xh_display_post`, now `display.rs`), xnuhost's own `xh_display_flush` no longer ran for iOS's frames, and only it ended
   `input.c`'s (now `input.rs`') touch-to-frame wait. So every gesture said `no guest frame after the touch-down` (66 of 66, while the
   helper showed 153 frames in 10 s). `xh_display_post` now ends the wait when a frame is posted
   (`test_display_mode`, now `a_posted_frame_ends_the_touch_wait` in `src/display/tests.rs`: a posted frame, and only it, counts as shown).
2. *Ready with direct frames.* The ready rule asked whether the frame is lit (`xh_pixels_lit`) of the display's own
   buffer, which a direct frame never reaches: it stayed black, and session/ready waited the whole
   `ready-content-wait` (first frame at +51.4 s, ready at +171.5 s, "no frame with content in 120 s"). `virtio_gpu.c`'s (now `virtio_gpu.rs`')
   `blob_lit` now samples the posted blob where it lies in the guest's pages, on the same grid and level
   (`test_xnuhost`, now `three_d` in `src/virtio_gpu/tests.rs`: a direct frame black at the sampled pixel reads black, a lit one reads lit, with the display's
   buffer black both times).
3. *drm2kgsl's facts as errors.* Our drm2kgsl patches print their once-per-event facts at virglrenderer's WARNING
   level (the library's threshold passes them), and xnuhost mapped WARNING to `xnuhost E`: all 28 `E` lines of the
   kbd-debug log were such facts, so a real error had no `E` of its own. Only ERROR (`drm_err`) is an `E` line now.

**Cost.** The virtio, tasks and haptics lines are checked once per main-loop pass and run every 60 s: one walk of
about 12 devices' queue counters (under each device's lock, a few loads each) and one copy of the task counts. The
per-event lines come at boot (one per device), at a key press, or at a fault. The counters are plain increments in
code that already holds the device's or the tasks' lock.

**Tested:** `test_xnuhost`'s `test_health`, now `tasks_health_line` in `src/task.rs` and `health`, `health_summary_and_bad_chains` in `runtime/core/src/virtio/tests.rs` (the tasks' line and its silence when nothing moved; a virtio device
that holds the chains it is given: the summary, the in-flight count, the episode told once, the line when it moves
again, a queue whose posted chains nobody took), the direct-frame cases above, the Rust tests of `log summary`
(`tests/synthetic.rs` `summary_of_a_boot`, the unit test `problems_and_zero_counts`), and `log summary` on the
2026-11-22 logs. **Not run on the phone**: the new lines have not been seen in a session yet.

**Still missing** (each needs the hosted kernel, a numbered patch under `kernel/patches/oneios-hosted`): a line per
launchd job that exits, crashes or is disabled (launchd writes those to logd, not the console), and a line when
backboardd and SpringBoard are spawned and when they exit; today the summary finds them by the first guest line
that names them, and `oneios-tool ioslog` reads the job states from the Data store after the session.

The Gunyah switch verifies the staged runtime and checks its separate guest folder before stopping
One UI. A hosted image is unnecessary for this engine. See [Gunyah setup](gunyah.md#on-phone-setup-with-the-guest-kit).
