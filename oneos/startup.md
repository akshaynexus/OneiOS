# Startup and readiness

[Android manager and session ABI 1](interface.md)

- [4. How the switch starts xnuhost](#4-how-the-switch-starts-xnuhost)
- [4a. The session mode: hosted, or the opt-in Android takeover (2026-11-23)](#4a-the-session-mode-hosted-or-the-opt-in-android-takeover-2026-11-23)
- [4c. Gunyah readiness](#4c-gunyah-readiness)
- [5. What xnuhost must do for the switch](#5-what-xnuhost-must-do-for-the-switch)

## 4. How the switch starts xnuhost

After its preflight and the stop of One UI's zygote, `oneios_switch.sh` runs, as root (KernelSU's domain,
SELinux stays as One UI had it, usually Enforcing), detached, in a **new mount namespace**:

- The stage is bound over `/data`, so inside the namespace `/data` **is** the stage and nothing else of
  One UI's `/data` can be seen (no app data, no lock-screen or key files). `/data/runtime` and `/data/image`
  are read-only binds. `/system`, `/vendor`, `/apex`, `/dev`, `/proc`, `/sys` are the phone's own.
- Working directory `/data`. stdin `/dev/null`. stdout and stderr appended to `/data/session/xnuhost.log`
  (on the phone: `/data/local/tmp/oneios/session/xnuhost.log`).
- Command line (fixed for ABI 1):

```sh
/data/runtime/bin/xnuhost --session-abi 1 --mode takeover \
    --runtime /data/runtime --image /data/image --data /data/data --session /data/session
```

  The switch adds the session mode at the end: `--set session-mode=takeover` in the Android takeover (section 4a),
  `--set session-mode=hosted` otherwise (since 2026-12-08: a host row whose default is `takeover` made a hosted
  switch's xnuhost take the display SurfaceFlinger still held, issue #134).
  The same values are in the environment: `ONEIOS_SESSION_ABI`, `ONEIOS_MODE`, `ONEIOS_RUNTIME`,
  `ONEIOS_IMAGE`, `ONEIOS_DATA`, `ONEIOS_SESSION`, and `TMPDIR=/data/session/tmp`.
  The binary named by `runtime.json`'s `xnuhost` is what runs (the path above is the usual one).
- Must be runnable there: static, or linked only against `/system` and `/apex` libraries.
- **Who waits for it (the OneOS app after 0.5.80, fork branch `fix/xnuhost-end-record`, 2026-11-23).** The switch's inner
  shell (`oneios_switch.sh --inner`) starts xnuhost in the foreground and waits for it: a shell of its own writes its
  pid to `/data/session/xnuhost.pid` and `exec`s xnuhost, so that file holds xnuhost's own pid as before (xnuhost
  writes it again itself). xnuhost's parent is the inner shell, not init. Started in the foreground, xnuhost gets
  SIGINT and SIGQUIT at their default (a shell without job control starts a `&` command with both ignored). When
  xnuhost ends, the shell writes `oneios inner: DATE TIME xnuhost PID ended: exit N` or `... ended: killed by signal S
  (NAME)` (a wait status of 128 + S) to the log, and `pid PID exit N` or `pid PID signal S` to
  `/data/session/xnuhost.exit`, then exits with the same status. Up to the app 0.5.80 the shell `exec`'d xnuhost and nothing
  recorded how it ended (the phone, 2026-11-23 19:06: the log just stops). The watcher reads the record into
  `return.log` (section 5), and so does the return (`xnuhost's end, as its inner shell recorded it: ...`), which
  ends the inner shell only after xnuhost's stop. Nothing for xnuhost to do: an exit code below 128 is still how it
  says why (the codes of `docs/booter.md`).

What is running around it: One UI's kernel, init, vendor HALs, **surfaceflinger and the vendor composer**
(left running for a root SurfaceControl layer, plan section 5.5), audioserver, netd, vold, keystore2, the
radio. The switch holds the kernel wakelock `oneios_session` for the whole session (One UI's power manager is
gone), and feeds Samsung's software watchdog. It saves One UI's clock caps (each cpufreq policy's
`scaling_min_freq`/`scaling_max_freq`, `/sys/kernel/gpu/gpu_max_clock`, KGSL's `max_gpuclk`) and, once system_server
is gone, writes the hardware's range (with `clocks-top=oneui` from `xnuhost --host-info`, the S25 Ultra's row since
2026-12-08: the CPU ceilings `scaling_max_freq` and `cpufreq_max_limit` stay at One UI's values, never under 60 % of
the top; the floors and the GPU are lifted as before); the return releases the floors, and with
`clocks-top=hardware` the ceilings too, before zygote (`oneui`: One UI's saved ceilings are written back;
`docs/hardware.md` 7d).
**Asked of the fork, not done yet (fix-ram-hugepages, 2026-11-15):** the same for
`/sys/kernel/mm/transparent_hugepage/shmem_enabled`: save it, write `advise` (Linux's default is `never`; GKI 6.1 has
`CONFIG_TRANSPARENT_HUGEPAGE=y` and `..._MADVISE=y`), and write the saved value back at the return before zygote.
With `advise` only mappings that ask (`MADV_HUGEPAGE`: xnuhost's window of the RAM memfd) get 2 MiB shmem pages, so
One UI's own shmem is not changed. xnuhost writes nothing there: it reads the file at start and logs `memory: 2 MiB
host pages: yes, ...` or `no (shmem_enabled never: ...)` (`docs/booter.md` 2.2, "2 MiB pages"). Gone: zygote, zygote_secondary, system_server and every app. So no InputDispatcher: read
`/dev/input/event*` yourself. Do not `EVIOCGRAB` the volume-key device (see 6), or handle the chord yourself.

**The display helper and the boot screen (rule, 2026-11-14).** The switch starts `bin/oneios-display` with a fresh
`control/display.log` (the last session's moved to `display.log.1`, OneOS `fix-bootui-handoff`) and its pid in
`control/display.pid`. Every helper of the session, also one started again by hand, has its pid appended to
`control/display.pid` and its output appended to `control/display.log` (`runtime/display/README.md` has the command).
The fork's boot screen (z 2,000,000,000) ends when a helper in `control/display.pid` logs `oneios-display: first frame
posted` (or `layer up` after `session/ready`); the helper's layer (z 2,147,483,646, opaque) is above it. The
helper does not re-create its layer at a display off or on: iOS's display off is a black frame on the same layer, so
once the helper has posted, the boot screen shows through only when no helper runs.
For `engine=ikernel` with `display=drm`, the switch instead initializes the same root-owned status files and xnuhost
draws the boot progress directly through KMS. It updates from the feeder's bounded progress and status records until
the first guest DMA-BUF flip succeeds. This path does not start the SurfaceControl renderer, whose composer is stopped
for DRM takeover; hosted sessions keep the SurfaceControl behavior below.
**Since 2026-11-15 both markers mean "iOS shows something"** (the fix of the black screen between the boot screen
and the Apple logo, phone, main 3233fed): `session/ready` comes at the guest's first frame of its own that is not
all black (below, "Ready signal"), and a helper started with `--session` posts nothing, so logs no `first frame
posted` and leaves the boot screen visible under its empty layer, until `session/ready` exists. Its line then reads
`oneios-display: first frame posted (...; held T s for session/ready, N wakes for flushes not shown)`; the prefix the fork
matches is unchanged. A helper started again in a session that is already ready posts at once. The fork's rule
(`display_up`), its 30 s rule for a renderer that never drew and the dead-man timer need no change.

**Native iOS Wi-Fi picker.** Just before the session namespace hides One UI data, the switch invokes
`xnuhost --prepare-wifi-picker`. It writes only available Android network names, protection and hidden
flags to `control/wifi-choices.json` (0600). This optional step can fail without blocking launch.
The return deletes the file on both normal and failsafe paths. See [the request format](../docs/booter.md).

**The boot screen's files (`control/bootui/`, the fork's `oneios_switch.sh`; a bar since 2026-11-22).** Root's,
written only by the switch, its feeder (`--bootui`) and the return; the guest cannot write there. `title`,
`system_name`, `status` (one line: the step running now, a panic, or why xnuhost ended), `hint` (the way back),
`verbose` (1), `native` (1 once the helper set the display's projection to the panel's mode), `icon.png`,
`generation`, `ready`, `stop`, `supervisor`, `worker`, `feeder.pid`, `events.log`, `renderer.log`, and for the bar:
`progress`, one line `<step> <steps> <fraction>` (e.g. `7 12 0.235`: step 7 of 12 runs, the bar is 23.5% full; the
fraction never goes back within a boot, is 1.000 at step 12, and starts again with a restart in place), and
`next`, the next step's name (empty at step 12 and after a panic; "Going back to One UI" once xnuhost ended).
Both are written whole (a temporary file, then `mv`) and only when they change, at most once a second; the return
removes them. The twelve steps, the log line that begins each and their measured lengths are in the fork's
`docs/oneios.md`, "Boot screen"; the lines are listed in section 8 here. `oneios-tool phone status` prints both
(`boot screen: step N of 12, P%, next: ...`).

## 4a. The session mode: hosted, or the opt-in Android takeover (2026-11-23)

The owner (2026-11-23): YMGPwcca/OneOS's Framework-takeover experiment as an option, the "Android takeover" that the
iOS-first plan grows ([docs/plan-ios-first-session.md](../docs/plan-ios-first-session.md) section 5a). Off by default.
The fork's side: its `docs/oneios.md`, "Android takeover" (fork branch `takeover-session`). **Not run on a phone yet.**

**The setting the switch reads.** `session-mode=hosted|takeover`:

1. root's `switch <versionCode> <ack> takeover` (the iOS 27 card's Switch sheet, its "Android takeover (faster,
   experimental)" box, offered on the S24 Ultra and S26 Ultra profiles only) passes `ONEIOS_SESSION_MODE=takeover`;
   without the third word nothing is passed;
2. else the last `session-mode=` line of `image/xnuhost.conf`, then `image/overlay/userland/xnuhost.conf`, then (once
   the fork follows `config/xnuhost.conf`) `config/xnuhost.conf`;
3. else `hosted`.

**Follow-up asked of the fork (2026-11-29, updated 2026-11-30 for issue #109):** xnuhost and `oneios-tool` support
mutable session config at `$STAGE/config/xnuhost.conf` (outside `image/` and `manifest.json`), and `image verify`,
archive verify, and `phone image-check` all skip session config (`xnuhost.conf`, `overlay/userland/xnuhost.conf`) so
edits never break verification. For backward compatibility with OneOS app `<= 0.5.104`, `oneios-tool image manifest`
(since 2026-11-30, issue #109) keeps listing `overlay/userland/xnuhost.conf` in `manifest.json` when present on disk so
`oneios_root.sh`'s `conf_lists` / `manifest_refile` does not block the Switches UI or Edit file; `phone manifest DIR`
also inserts a missing `overlay/userland/xnuhost.conf` entry when repairing a `v0.1.54` manifest. Still needed in the
`app/` (`akshaynexus/OneOS`) submodule:
(a) `oneios_switch.sh`'s preflight (`session_mode_pick`, `display_back_pick`, `takeover_stops_pick`, `takeover_conf`,
`takeover_checks`, `--stop-loop`) still reads only `$STAGE/image/xnuhost.conf` and `$STAGE/image/overlay/userland/xnuhost.conf`
(it should append `$STAGE/config/xnuhost.conf` last, and bind-mount `/data/config` read-only in `--inner`);
(b) `oneios_root.sh` `do_conf` (`CONF_REL=overlay/userland/xnuhost.conf`, `conf_lists`, `manifest_refile`) still edits
`$STAGE/image/overlay/userland/xnuhost.conf` and requires it in `manifest.json` (it should switch to
`$STAGE/config/xnuhost.conf` and drop the manifest/list rewrites, and `OneiosSwitchesActivity.kt` /
`OneiosConfEditActivity.kt` should show the specific error rather than the generic `"oneios-tool did not start"` header).
All other xnuhost settings in `$STAGE/config/xnuhost.conf` already work immediately without a fork update because
`--inner` binds `$STAGE` to `/data`.

`hosted` is the session of sections 4 to 6 exactly as it was: no file, no line, no step, the same xnuhost command line.
Another word is refused by the preflight (`session-mode 'X' ... is not hosted or takeover`).

**`takeover`, before anything changes** (the switch's preflight; each a `PREFLIGHT REFUSED` line, One UI untouched):
the stop list `takeover-stops=` of the image's `xnuhost.conf` (below) must be `default`, `none` or names of the list,
each once; xnuhost of the staged runtime is asked, `runtime/bin/xnuhost --host-info [--config <each image xnuhost.conf>]`
([docs/booter.md](../docs/booter.md) 2.9d); its line must say `takeover=yes` (a row of the host table where the takeover was tested) or `takeover=untested` (any
other phone, since 2026-12-18: the preflight goes on and prints `Warning: Android takeover is not tested on this phone
(...)`); `takeover=no` (a runtime up to 0.1.94, whose xnuhost refuses the session there) is refused; a runtime without `--host-info` (from before 2026-11-23) is refused, and so is one from before `takeover-stops=`
when the image names it (xnuhost then refuses the conf); at least one cpufreq policy and the cell's temperature must be
readable. The preflight then prints `Host profile: host-info: ...` (after reading `xnuhost --host-info`, including
automatic-profile tokens such as `form-factor=`, `base=`, `base-by=`, `gpu-probe=`, `udmabuf=`, `panel=`,
`panels=`, `backend=`, `haptics=`, `ram-mib=`, `isa=`, `backlight=`, `wifi=`, `touch=`, `soc=`, `platform=`,
bounded under 400 bytes) and `Session mode: Android takeover (session-mode=takeover, from the app|the image's
xnuhost.conf; host-info's line): iOS gets the touchscreen alone; Android's services stopped for the session: NAMES
(from the default list|the image's xnuhost.conf (takeover-stops=...)); a CPU cap from the cell's temperature (50 C
up); ...`. If `ONEIOS_REQUIRE_METAL=1` is passed while `xnuhost.conf` has `host-device=none`, preflight refuses
with `automatic profile detection is off (host-device=none in xnuhost.conf). Remove host-device=none or set
host-device=auto`.

**The stop list** (`takeover-stops=`, takeover-stages 2026-11-23; the plan's stage 2b): services of One UI's zygote's
restart list that no bridge of a session uses. Every return restarts that list already (section 6), so a stop adds no
new step to the way back. `default` (or no line): `cameraserver` (the camera bridge uses the provider HAL, not it),
`mediaextractor`, `media.tuner`, `perfmond`, `wificond` (the Wi-Fi bridge scans by nl80211 itself).
`mediametrics`, `netd`, and `media` only when named (`takeover-stops=cameraserver,...,mediametrics,netd,media`):
`mediametrics` was removed from `default` on 2026-11-28 because `oneios-encoder`'s `AMediaCodec` blocks in
`libmediametrics` when `mediametrics` is held stopped; a Wi-Fi join and an encode without `netd`/`media` are not yet
checked on the phone. `none`: no stop. A service is stopped only when `init.svc.NAME` says `running`
and an `.rc` file of `/system`, `/system_ext`, `/product`, `/vendor`, `/odm` or `/apex/*/etc` defines it without the
`critical` option; otherwise it is named in the line as not stopped (`no such service`, `critical in its .rc`, `no .rc
names it`). xnuhost checks the same word (`config.rs` `TAKEOVER_STOPPABLE`) and names it in its takeover line.

**What the mode changes, and how each is put back:**

| What | Who | Put back |
|---|---|---|
| xnuhost's command line: section 4's, plus `--set session-mode=takeover` (`--inner`, from `control/base/mode`) | the switch | - |
| `EVIOCGRAB` of the native touchscreen `sec_touchscreen` (never a key device: the chord's devices are read as always) | xnuhost | the kernel, when xnuhost's file closes: every exit, a SIGKILL, the return's kill of the namespace |
| `setprop ctl.stop NAME` of each service of the stop list (`takeover_stops`, after zygote's stop, system_server's end and the cap's start, before the stop loop and xnuhost): each name written to `control/base/stopped` before its stop; then up to 5 s for init to say each is no longer running, so `ram=auto` sees the RAM they held. Line: `Android takeover: stopped NAMES (from ...; control/base/stopped)[; not stopped: NAME(why) ...][; still running after 5 s: ...]; host MemAvailable A -> B MiB`. Nothing persistent: a reboot brings each back | the switch | the stop loop keeps them stopped (another service's `onrestart` can start them); the return starts them with zygote's restart list in Gate B (`ctl.restart cameraserver`, `ctl.start media mediaextractor mediametrics`, `ctl.restart wificond`, `ctl.restart perfmond media.tuner` when they ran at the switch), then for each name of `control/base/stopped` (only names of the list) one more `ctl.start` if it does not run and up to 10 s for `init.svc.NAME=running`, before One UI's zygote; a stopped `netd` gets `ctl.start` instead of `ctl.restart` (init runs `onrestart` only for a running service) and zygote is started at once. `return.log`: `Android takeover: its stops run again: NAMES (control/base/stopped)` |
| The memory steps (`takeover_memory`, takeover-ram 2026-11-23, right after the stops, before the stop loop and xnuhost; [docs/booter.md](../docs/booter.md) 2.9d "More RAM in the takeover"), from the last line of the image's `xnuhost.conf` files: `takeover-reclaim=1` (the default; `0` off): `sync`, `echo 3 > /proc/sys/vm/drop_caches`, `echo 1` to each `/sys/block/zram*/compact`; line `Android takeover: caches dropped, zram compacted on N device(s) (takeover-reclaim=1; nothing to put back); host MemAvailable A -> B MiB, MemFree .. -> .. MiB, zram's RAM .. -> .. MiB, dma-buf heap pools .. -> .. MiB`. `takeover-swappiness=N` (0-200; `keep`, the default: nothing): One UI's `/proc/sys/vm/swappiness` written to `control/base/swappiness` first, then N; line `Android takeover: vm.swappiness OLD -> N for the session (takeover-swappiness=N; control/base/swappiness: the return writes OLD back)`. A word it does not take is logged and changes nothing (xnuhost's `--host-info --config` in the preflight refuses it first) | the switch | the caches: nothing (they fill again as One UI reads). `vm.swappiness`: every return (both of its ways: One UI stopped, and a switch that ended before) writes `control/base/swappiness` back and reads it back (`return.log`: `vm.swappiness back: OLD`; a failed write is logged, never the failsafe: a restart sets One UI's own) |
| `scaling_max_freq` of each cpufreq policy that `clocks_save` saved, lowered by the CPU cap (`oneios_switch.sh --cpu-cap`, in init's namespace, root cgroup, no OOM score or nice of its own) from the cell (`power_supply/battery/temp`) only: level 1 (80 % of the policy's top) at 50 C, level 2 (60 %) at 52 C, level 3 (60 %, and `session/return.request` `thermal: the Android takeover's limit: cell ...`) at 55 C; down one level when the cell is 2 C under it for 3 readings (2 s each). The case (`lrp`, else `sec-ap-thermistor`) is read and logged (`?` when it cannot be read), never a level. Never `scaling_min_freq`, a thermal node, a GPU node, `/sys/power` | the switch's cap | the return: `control/cpu-cap.off`, the cap killed and waited for (2 s), then section 4's clock restore releases the floors, and with `clocks-top=hardware` the ceilings too, or writes One UI's saved ceilings back with `clocks-top=oneui` (on every path that stopped One UI, a killed xnuhost's too) |
| `control/base/mode` (`takeover`), `control/base/stopped`, `control/base/swappiness`, `control/cpu-cap.{pid,level,log,off,ended}` | the switch, the cap | the next switch removes `control/` |

**Why the cap acts on the cell only, from 50 C** (re-judged 2026-11-23). The first cap (the case at 46/48/50 C, the cell
at 46/47/48 C) was a guess from YMGPwcca's limits. The hosted sessions of 2026-11-23 (`out/session-logs/2026-11-23-mac-*`)
run with no cap of ours either (One UI's SSRM goes with system_server in both modes), on the kernel's own trips (the SoC
at 92-95 C), with the case at 44-50.1 C and the cell up to 43.6 C: that cap would have cut the clocks at once and ended
the session at the case's 50 C. The case is the skin, not the hardware, and the kernel's junction trips already protect
the SoC. What nothing in a session guards is the cell while the SoC heats it (the kernel's battery driver stops charging
and, far higher, shuts the phone down, but caps no CPU), so the cap keeps only that, above anything a hosted session
reached and under the usual 60 C discharge limit of a Li-ion cell [a guess: Samsung's own battery limits were not read
on the phone].

**The stop loop, both modes** (stage 2a, takeover-stages 2026-11-23). `oneios_switch.sh --stop-loop XNUHOST` keeps
zygote, zygote_secondary, `bootanim` and every name of `control/base/stopped` stopped. It runs `XNUHOST --prop-wait 60
init.svc.NAME=running ...` ([docs/booter.md](../docs/booter.md) 2.9d), which sleeps on init's property area until one
of them says running: no process while nothing starts (it was three `getprop` every 0.2 s, 15 processes a second). On
a wake it stops what runs (`ctl.stop`) and looks again after 0.2 s. A runtime without `--prop-wait` (it answers 2),
or `stop-loop=poll` in the image's `xnuhost.conf` (docs/switches.md; the last such line, as for `takeover-stops=`): one
look a second. `control/stop-loop.log`: how it waits, a line for each stop, `ends: N stops in the session`; the
wait's pid in `control/stop-loop.wait.pid`. The return writes `control/stop-loop.off`, kills the wait by that pid (only
a process whose command line is that wait), so the loop ends at once, and logs `stop loop: N stops of a service that
ran again; keeps ... stopped: waits on ...`.

Nothing else: the same zygote stop, watchdog feeder, wakelock, USB watcher, display helper and boot screen as `hosted`.
What the experiment had and this mode does not ([docs/s26.md](../docs/s26.md)): a restart as the only way back, a fixed
60-600 s deadline, `oom_score_adj -1000` on its workers, a 40 % cap from the first second, KEYCODE_WAKEUP pulses, the
S26-only watchdog path, the one-shot APFS clone.

**The way back** is section 6's, unchanged: the chord and the in-place return first. In this mode the return adds three
reasons for its failsafe restart, each where the in-place return cannot put One UI back: a stopped service that does
not run again (`FAILSAFE: the Android takeover stopped NAME for the session, and it does not run again
(init.svc.NAME 'STATE')`, before One UI's framework starts), the cap still running 2 s after it was killed (`FAILSAFE:
the Android takeover's CPU cap (PID) could not be ended`), and a policy's `scaling_max_freq` that cannot be written
back while the cap was at level 1 or more (`FAILSAFE: the Android takeover's CPU cap is still in force: NODE could not
be written back`). At level 0 a node that cannot be written back is logged only, as in `hosted`. `return.log` says
`Android takeover: its CPU cap ended at level N (...)`.

## 4b. Native runtime (`engine=ikernel`, `--mode ikernel`; 2026-12-13, host-tested, not phone-booted)

`engine=ikernel` in `xnuhost.conf` or `--mode ikernel` on `xnuhost`'s command line (equivalent to `--set engine=ikernel`;
keeps `mode=takeover`, the OneOS session) runs iOS natively as Linux processes under `bin/ikernel`, with `xnuhost` as
its session supervisor and hardware bridge ([docs/booter.md](../docs/booter.md) 2.10).
When neither the app (`ONEIOS_ENGINE`) nor an `xnuhost.conf` names an engine, `oneios_switch.sh` picks `ikernel` on
every phone whose staged runtime has `bin/ikernel` (owner decision 2026-12-25, #529; host-tested only). An explicit
`engine=xnu` or the app's pick always wins, the A56's iOS 16.5 (`20F66`) image stays on `xnu`, and Gunyah stays an
explicit opt-in.

The runtime's `--check` accepts a usable native root or reports that first-time
preparation is available. Only a real switch runs the installer, before stopping
One UI. The detached switch can spend several minutes extracting the original
24B156 volumes. It also updates the matching V54 guest services when the
staged runtime changes. The existing OneOS root script installs the runtime's
switch script and reads the same preflight progress messages. The protocol
is unchanged. See [first switch](../docs/building.md#first-ikernel-switch-on-iphone182-24b156).

The exact line `ONEIOS_IKERNEL_WITHOUT_IMAGE=1` in the staged `oneios_switch.sh`
advertises support for starting iOS from the installed iKernel root alone. The
app must also verify the installation before offering hosted image removal.
Retain `ikernel-root/`, `disks/`, `config/` and `data/` including `ikernel-scratch/`.
Preserve any settings still in the image before removing it. A remaining
`image/`, `image.conf`, `image.ids` or `image.sha256`, including a dangling link,
keeps the iOS switch on the hosted image checks.

With all four absent, both quick and full preflight require the standard,
root-owned iOS installation, its APFS disk, matching runtime tools and GPU host.
The switch requires `phone ikernel update-v54 --local STAGE --check` to confirm
`24B156` or `24C69`, then checks the loader with
`phone ikernel prepare-v54 --local STAGE --check`. It reports `format ikernel-ios`
with the installed version. A real switch may refresh storage, guest files or
Android SELinux labels before repeating preflight. Only the switch's initial
check (`ONEIOS_NATIVE_PREPARED=0`) asks for pending label work. A failed label
pass cannot block the second preflight or change the app's repair result.
First installation still requires a complete image.
Host-tested with both builds. Phone takeover and return remain unverified.

- **Automatic takeover mode:** `engine=ikernel` automatically drives the panel via DRM takeover at its native mode
  (`display=drm` is forced unless given; `display=shm` is refused), without SurfaceFlinger or the hosted display helper.
  The switch's session ABI (`--session-abi 1`, `--runtime`, `--image`, `--data`, `--session`, mount namespace, cgroup,
  OOM score, and Volume Up + Volume Down return chord) is unchanged.
- **Whole-phone CPU, GPU, and RAM (zero reserved RAM cap):** `engine=ikernel` skips hosted RAM sizing completely. There
  is no guest RAM block, no `ram=`/`ram-percent=` limit, no `memory.max` of ours, no `mlock` or prefault, no task trim,
  and no pressure valve: iOS processes allocate and free directly from the host kernel (`ram=all`, zero reserved RAM
  limit of our own; `ram-session-reserve` is logged only for the return path). `xnuhost` widens its CPU affinity to
  every online CPU before spawning children (bounded only by the session cgroup's cpuset) and applies no CPU frequency
  or GPU clock/level caps. The start line checked on phone boots is
  `ikernel: cpus=N ram=all gpu=uncapped cpufreq=uncapped memory.max=none lock=off return-reserve=NMiB realtime=on|off`.
- **Staged binaries and patched GPU stack:** Under `<runtime>/`: `bin/ikernel` and `bin/ikernel-gpuhost` (required with
  `--with-ikernel`, covered by `LICENSE.ikernel`), and optionally the patched iDroid GPU stack: `lib/libreims_vgpu.so`,
  `bin/reims-vgpu-compile`, `bin/libidroid_vulkan.so` (+ `bin/lib*_hook.so`), `lib/libvulkan_freedreno.so` (Mesa
  Turnip), `lib/guest/reims-graphics.bundle` (+ `lib/guest/reims-graphics.build.json`), and `lib/LICENSES.ikernel-gpu.txt`.
- **GPU host startup and driver auto-detection:** When `xnuhost` starts `bin/ikernel-gpuhost` (listening on
  `@oneios-ikernel-gpu` and scanning out zero-copy dma-bufs over `@oneios-scanout`), it prepends `<runtime>/lib` (and
  `<runtime>/lib/ikernel-gpu` if present) to `LD_LIBRARY_PATH` so `libreims_vgpu.so` always resolves to the staged
  patched library. With `ikernel-gpu-driver=auto` (default), `xnuhost` detects `libvulkan_freedreno.so` in
  `<runtime>/lib` or `<runtime>/lib/ikernel-gpu` together with `libidroid_vulkan.so` (in `<runtime>/bin` or
  `<runtime>/lib`) and passes `--driver <dir>` to `ikernel-gpuhost`; `ikernel-gpu-driver=off|DIR` overrides it.
- **Safety and return:** `xnuhost` becomes child subreaper (`PR_SET_CHILD_SUBREAPER`), applies the bounded realtime
  policy of section 5 (`RLIMIT_RTPRIO` 40, `RLIMIT_RTTIME` 200 ms, `CAP_SYS_NICE` dropped, `ikernel-realtime=0`
  rollback), keeps its return guard thread at `SCHED_FIFO` 50 when granted, never grabs side keys, and kills and reaps
  every descendant on exit or stop before restoring the panel.

## 4c. Gunyah readiness

OneOS root status emits `@@RESULT gunyah 1` when it finds `/dev/gunyah`, the Gunyah runtime components and
the guest files in `/data/local/tmp/oneos-ios`. A missing result or `@@RESULT gunyah 0` keeps the configured
engine as the automatic choice. An explicit Gunyah selection still passes `gunyah` to the switch so its
preflight can report missing inputs before stopping One UI. See [Gunyah setup](../docs/gunyah.md#the-build-in-order).

`@@RESULT gunyah-prepare 1` means the runtime lists both guest kit manifests and the phone has `/dev/gunyah`.
The `gunyah-prepare` verb verifies the staged tool and manifests before running the phone's
`oneios-tool build gunyah prepare`. Preparation keeps One UI running. It first ends a setup that an earlier
try left running (the phone tool's `build gunyah prepare` processes only). `gunyah-reset` deletes
`/data/local/tmp/oneos-ios` and `.oneos-ios.prepare`; it refuses during a session and while one of them is mounted.
`@@RESULT gunyah-files 1` says there is something to reset. The separate switch verifies runtime
integrity and the return safeguards before launch and uses the Gunyah stage instead of the hosted image.

## 5. What xnuhost must do for the switch

- **Stay in its mount namespace**, with every process it starts (iOS task processes included). The return
  kills by namespace; a process that leaves it is a failed return and the phone reboots.
- **Write only under `/data/data` and `/data/session`.** Never to anything of One UI's.
- **Ready signal:** create the file `/data/session/ready` when the guest's first frame is on screen
  (or when it would be, while there is no display yet). With the guest's framebuffer driver
  (`kernel/patches/oneios-hosted/display/`) that is the first frame of backboardd's **that is not all black**
  (since 2026-11-15: its first frames are black, and iOS's Apple logo comes after them), or, when every frame is
  black, `ready-content-wait` seconds (120) after its first one; the kernel console, which the driver also shows,
  does not count, lit or not (`docs/booter.md` 2.8, "the ready rule"). The line with it still begins `xnuhost I
  guest ready: first frame` (`... with content, T s and N frames after the guest's first (black) frame`, or `...,
  all black: no frame with content in 120 s ...`); `display: the guest's first frame of its own: all black ...`
  marks where the rule before 2026-11-15 was ready. Until then the switch's dead-man timer runs: no
  `ready` after `ONEIOS_RETURN_MAX` seconds (600) means an automatic return to One UI.
- **Exit means return.** When the xnuhost process ends for any reason, the watcher returns to One UI.
  Exit code 0 = the guest shut down; anything else is logged as a failure. Since the OneOS app after 0.5.80 the watcher's
  line says how it ended, from the inner shell's record (section 4): `watcher: xnuhost PID ended: exit N (last log
  lines: ...)`, `... ended: killed by signal 9 (SIGKILL) (...)`, or `... ended: how is not recorded (...)` (an older
  switch, or a record of another pid). Before that line it writes, at once (the kernel's ring and logcat's are
  overwritten within minutes), `watcher: after xnuhost's end: kernel: ...` (dmesg lines of the OOM killer, `Killed
  process` or `lowmemorykiller`, at most 6, then on their own the lines naming xnuhost, `ikernel-gpuhos` or its pid,
  binder's `returned -11` left out, at most 4: until 2026-12-25 one list of six, which the session's binder lines
  filled, so an OOM kill of the GPU host could not show; #551), `lmkd: ...` (logcat's `lowmemorykiller` and
  `killinfo` lines naming xnuhost or its pid; at most 3), `logcat of pid PID: ...` (xnuhost's own logcat lines, where
  bionic's and the allocator's fatal messages go; at most 4), `host memory now: MemAvailable ..., SwapTotal ...,
  SwapFree ...; pressure: <the lines of /proc/pressure/memory>` and the session cgroup's `memory.events` (or that it
  has none: no memory controller there). The boot screen then says `xnuhost ended: killed by signal 9 (SIGKILL)`
  where xnuhost's own log says nothing.
- **A guest restart is not an exit.** When the guest restarts itself (iOS's own restart, or the kernel starting the
  Data volume over for a new image set's seed), xnuhost starts again in place: same pid, cgroup and namespace
  (`exec` of itself), so the watcher sees nothing and `ready` stays as it was. Only a guest that restarts 8 times in
  a row without getting ready ends xnuhost, with exit code 3, which is a return like any other exit. Nothing for
  the fork to do.
- **Return asked from inside** (a guest app, a shutdown): create `/data/session/return.request`
  (content free, one line is logged). The watcher sees it within a second.
- **No realtime threads, but one bounded exception (owner decision 2026-12-12).** In the hosted engine nothing of
  xnuhost's is realtime. In `--mode ikernel` (`engine=ikernel`, docs/booter.md 2.10) only the threads iOS itself
  marks realtime (Mach `THREAD_TIME_CONSTRAINT_POLICY`, realtime QoS USER_INTERACTIVE) run SCHED_FIFO, in the band
  1..40: the ikernel process tree runs without `CAP_SYS_NICE` and with `RLIMIT_RTPRIO` 40, `RLIMIT_RTTIME` 200 ms
  (SIGXCPU; SIGKILL at 1 s), and the kernel's RT throttling stays on (`/proc/sys/kernel/sched_rt_runtime_us` is
  read and checked, never written; with throttling off no realtime is granted). xnuhost's one thread that guards the
  return (stop signals, the child's end, the teardown) runs at FIFO 50, above the band, and only blocks.
  `ikernel-realtime=0` is the rollback. Side keys, `/sys/power` and reboots: unchanged, never.
