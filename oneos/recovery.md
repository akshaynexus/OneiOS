# Recovery and connectivity

[Android manager and session ABI 1](interface.md)

- [6. Stop and return](#6-stop-and-return)
- [6a. USB and adb during a session](#6a-usb-and-adb-during-a-session)
- [6b. The hardware backend (for the fork's later device profiles)](#6b-the-hardware-backend-for-the-forks-later-device-profiles)

## 6. Stop and return

`oneios_return.sh` (run by the watcher, by Volume Up + Volume Down held 3 s, or by hand):

1. `SIGTERM` to the xnuhost pid. xnuhost should flush `/data/data` and end its tasks; it has **20 s**.
   **Default behaviour is unchanged** (immediate stop). A new setting `return-graceful-ms` (default 0; `docs/booter.md`
   "The return") can, when turned on, make the first `SIGTERM` take up to that long before xnuhost stops: it asks iOS
   to shut itself down first (so iOS saves what a clean power-off saves) and waits up to the limit, then stops as
   before. When it is on, the fork still needs no change: the 20 s budget covers the default 10000, and a second
   return — the Volume Up + Volume Down chord pressed again during the wait, which the fork turns into a second
   `SIGTERM` — makes xnuhost stop at once. Keep the fork's SIGTERM-to-SIGKILL budget at or above the image's
   `return-graceful-ms`; a shorter one has `SIGKILL` cut the shutdown short (still a correct, if abrupt, way back).
2. `SIGKILL` to every process still in the namespace.
   **Asked of the fork, not in it yet (radio2, 2026-11-12):** after this step and before zygote, when
   `session/wifi.state` exists (xnuhost was killed before its own stop), run `runtime/bin/wifictl restore
   /data/local/tmp/oneios/session/wifi.state`: it puts wlan0's GRO and `disable_ipv6` back and removes the file.
   Without it nothing breaks (`docs/hardware.md` section 3, "Return": IPv6 off is how One UI's framework itself
   leaves wlan0 between networks, GRO off only costs receive speed); a clean stop of xnuhost does it itself.
3. Checks that nothing of the session is left and One UI's vold, keystore2, servicemanager and SELinux mode
   are as they were at the switch, on the same boot. Restarts the display and other services before starting
   One UI's zygote in place.
   - **shmem THP restore (2026-12-24, host-tested only, not phone-booted):** `shmem_restore` writes the saved
     bare mode to `/sys/kernel/mm/transparent_hugepage/shmem_enabled` with the shell builtin `echo` (one
     `write()` syscall rather than Toybox `printf`'s two writes that triggered `EINVAL` on the trailing
     newline on Android 14, #503) and verifies the mode via readback before failing safe.
   - **Display composer discovery and start/restart (2026-12-24, host-tested only, not phone-booted):**
     `oneios_switch.sh` records the discovered composer service name in `control/base/composer` before stopping
     it in `display=drm` takeover. `oneios_return.sh` checks `control/base/composer`, expanded known composer
     service names (`vendor.qti.hardware.display.composer` first for S24 Ultra, plus `-service`, `hwcomposer-3`,
     `hwcomposer-3-0`, `composer-hal-3-0`, `composer-3-0`), `control/base/props` and live `getprop` matching
     `running|stopped|restarting`, and a `/vendor/etc/init/*.rc` fallback for `android.hardware.graphics.composer`
     (#486, #514, #507, #505), using `ctl.start` when stopped and `ctl.restart` when running.
   - **HIDL composer registration (2026-12-27, host-tested, not booted).** After init reports a successful
     start or restart, Gate B gives [`lshal wait`](https://android.googlesource.com/platform/frameworks/native/+/refs/heads/main/cmds/lshal/WaitCommand.cpp)
     10 seconds to retrieve `android.hardware.graphics.composer@2.1::IComposer/default`, the base interface
     [Android 17 SurfaceFlinger requests](https://android.googlesource.com/platform/frameworks/native/+/android-17.0.0_r1/services/surfaceflinger/DisplayHardware/HidlComposerHal.cpp).
     If that fails, one five-second `lshal list -i -S --types=b --neat` fallback accepts only an exact HIDL 2.x
     default composer with status `alive`. The init service must still be running. AIDL composer checks stay
     unchanged. Both paths require a new SurfaceFlinger process and a registered `SurfaceFlinger` service.
     See the [Galaxy S23 return reports](../docs/s23.md#return-to-one-ui-on-android-17).
   - **`audioserver` restart and Gate C deferral (2026-12-24, host-tested only, not phone-booted):** Gate B
     records the old `audioserver` PID, uses `ctl.restart audioserver` when running (or `ctl.start` when
     stopped) so vendor HAL `onrestart` hooks run, and verifies `init.svc.audioserver=running` with a fresh PID
     before starting `zygote`. Gate B waits up to 10 s for `media.audio_policy` (preserving the immediate S24
     Ultra / One UI fast path); on Android 16/17 ROMs where `audioserver` waits for `system_server`'s
     `activity` service before registering binder services (#534, #510, #524), Gate B logs deferral while
     `init.svc.audioserver=running` and Gate C enforces `wait_found media.audio_policy 30` and
     `wait_found media.audio_flinger 10` after `system_server` starts (failing safe if still missing, or
     immediately in Gate B if `audioserver` is not running).
4. Any failed check: reboot (the failsafe). A reboot is always a correct way back.

Independent host-side `getevent` readers watch Volume Up + Volume Down. A separate switch-side
`xnuhost --volume-hold` helper reads the current key bits twice per second without grabbing the device.
On error the switch uses its original `getevent -pl` polling and device rediscovery. The switch checks
the session token again before asking for a return.

## 6a. USB and adb during a session

**The rule: adb over USB works for the whole session, across unplug and replug (including switching unplugged and
plugging into a PC later during iOS), and the return leaves the USB gadget and a fresh `adbd` ready in One UI (both
plugged and unplugged).** It is the session scripts' to keep (`runtime/scripts/oneios_switch.sh`,
`runtime/scripts/oneios_return.sh`). The default xnuhost path reads and logs it (`docs/booter.md` 2.9a).
In an opt-in [native mux session](../docs/usb.md), the switch also records `mux_vid` and `mux_pid` in
`control/base/usb`. xnuhost adds a FunctionFS interface alongside adb. The return removes any leftover
`oneios_mux` link and `ffs.oneios` function and restores the recorded IDs before ordinary USB recovery.

**USB repairs are on by default** (recorded as `repair=1` in `control/base/usb`). To opt out for diagnostics or
rollback (log-only dry-run mode, writing nothing), create `/data/local/tmp/oneios/usb-repair.off` or set
`ONEIOS_USB_REPAIR=0`.

Why the scripts have to: the USB gadget's functions are set by One UI's framework (UsbDeviceManager in system_server,
through the USB gadget HAL or init's `sys.usb.config` triggers of `init.usb.configfs.rc`), on every plug-in and
unplug. The switch stops system_server, so from then on nobody re-arms the gadget: whatever unbinds it or drops
adb from it during the session stays.

What the scripts do (`runtime/scripts/oneios_switch.sh`, `runtime/scripts/oneios_return.sh`):

1. **At the switch's baseline** (One UI whole) it records `control/base/usb`: `sys.usb.config`, `sys.usb.state`,
   `persist.sys.usb.config`, `sys.usb.controller`, `sys.usb.configfs`, `init.svc.adbd`, the gadget's UDC file
   (`/config/usb_gadget/g1/UDC`), whether USB debugging is on (`settings get global adb_enabled` with a 3 s limit,
   falling back to adb in `sys.usb.config` or `persist.sys.usb.config` if the setting cannot be read), and `repair=1` (or `0` when opted out via
   `usb-repair.off` / `ONEIOS_USB_REPAIR=0`). `switch.log`: `USB of One UI: ...`.
2. **After the framework's stop**, with USB debugging on, a USB watcher (`oneios_switch.sh --usb-watch`, a shell loop
   in init's namespace and the root cgroup, never in xnuhost's; not a realtime thread; `control/usb.log`) reads the
   cable every 3 s (`/sys/class/power_supply/usb/online > 0`, or `/sys/class/power_supply/ac/online > 0` for USB-C PD
   host ports on Samsung `sec-battery`) and logs the full gadget state when the cable changes or every 30 s when
   different. The watcher reads single-line kernel attributes with shell builtins and shares each full sample
   with that tick's repair checks. Unplugging immediately suspends writes. It takes two consecutive online
   samples to resume, so a single-sample VBUS bounce never triggers writes or resets the re-arm budget. On a
   debounced reconnect, the watcher cycles the gadget and stops `adbd` so init creates fresh FunctionFS endpoints.
   It also detects a configured UDC losing its host while VBUS remains online. The existing repair opt-out applies.
   A configured UDC or USB `present` also counts as a connection when the charging supply reports offline.
   Online,
   at most one repair every 21 s. During Android takeover, an `accessory` function in the saved configuration selects
   `adb` alone for the session. If `sys.usb.config` or `sys.usb.state` reports `accessory`, the watcher re-arms the
   gadget through `none` and the session config. This takes Android Auto's Android Open Accessory function out of
   the gadget while retaining Android's USB ADB transport. The optional native mux uses its own USB interface.
   [Android Open Accessory protocol](https://source.android.com/docs/core/interaction/accessories/protocol)
   Other repairs restore adb gone from `sys.usb.config` (session config again), restart a stopped
   `adbd` (`ctl.start adbd`), or bind the UDC when its file is empty (One UI's `sys.usb.controller` written into
   it even when the switch happened unplugged with an empty UDC, once FunctionFS is ready on configfs phones,
   falling through immediately to a `none` -> config re-arm if the kernel rejects the write); online for 15 s with `sys.usb.state` missing `adb`,
   `/sys/class/udc/<sys.usb.controller>/state` still `not attached`, `attached` or `powered`, or `sys.usb.configfs=1`
   with `sys.usb.ffs.ready != 1` (`sys.usb.config none`, then the session config, then writing the UDC if still empty;
   twice per debounced plug-in at most, so a wall charger that never enumerates is left alone). With USB debugging off
   it does nothing.

   After a rejected UDC write the watcher rechecks the binding, config, cable and session before cycling USB.
   On an SM-S928 takeover only, if One UI's `sec_charging,adb` composite still fails to bind after its first
   re-arm and the next bind also fails, the second attempt can request `adb` alone for this session. This
   requires the known Samsung function links, the original controller, stopped zygote, ready FunctionFS and
   no native mux. The switch record and persistent settings stay intact. See the
   [USB watcher handoff](../docs/port-handoff/usb-watcher.md) for the Boot 36 evidence and validation limits.
3. **At the return** the watcher ends in step 1 (`control/usb-watch.off`, then its pid; it also ends on the state
   `returning`), and in step 4, before One UI's zygote starts, `usb_restore` puts `sys.usb.config` (with its triggers),
   `adbd` and the UDC file back where they differ from the record if debugging was enabled at the switch. This
   restores an `accessory,adb` config saved before takeover. It checks
   FunctionFS readiness before a manual configfs bind (`return.log`: `usb: before the restore: ...`,
   `usb: after the restore: ...`). Logged only; never a reason for the failsafe. **adb over USB is not back with
   `usb_restore` alone**: One UI's own framework sets the gadget up again when it starts (at UsbDeviceManager's start
   without adb, at boot completed with it), around the session's old `adbd`, which from then on serves nothing while
   every property looks right (S24 Ultra, 2026-12-04: no USB transport in `adb devices` until USB debugging was
   toggled). So last in the return (Gate C, after user 0 is unlocked and its 20 s), `usb_rearm` waits briefly for
   `service check usb` and for `sys.usb.config` to settle. A bounded settings query honors an explicit USB debugging
   off even when the gadget still lists adb. If the gadget lacks adb, the return requires a confirmed on setting
   before it can fall back to One UI's saved config from `control/base/usb`. It re-arms `adbd` and the
   gadget **both plugged and unplugged** via `sys.usb.config none` (waiting for `sys.usb.state=none` and `adbd`
   stopped, with a `ctl.stop adbd` fallback for HAL-managed devices), then One UI's config again (waiting for
   `sys.usb.state`, `sys.usb.ffs.ready=1`, and `adbd` running, with `ctl.start adbd` and UDC write fallbacks).
   Re-arming even while unplugged replaces the stale `adbd` PID before the user plugs in later. `return.log`:
   `usb: before the re-arm: ...; links ...`, `usb: re-arm (cable in|out, adbd pid ...): sys.usb.config none, then ...`,
   `usb: after the re-arm: ...; links ...`. Logged only; never a reason for the failsafe.

Only properties and named files: the UDC by the name in `sys.usb.controller`, never a listing of `/sys/class/udc`,
the gadget or `/sys/class/power_supply`. Nothing persist is written, nothing under `/sys/power`, no reboot, no input
device. The stand-in phone checks all three (`tools/oneios-tool/tests/phone/usb.sh`, from `run.sh`, against
`runtime/scripts/oneios_switch.sh` and `runtime/scripts/oneios_return.sh`).

What was found about the fault of 2026-11-13 (the Mac saw no USB device during the session at c2d281a): see the fork's
PR and `docs/oneios.md` there. In short: nothing of xnuhost or the bridges opens anything of USB, the gadget,
configfs, Type-C or a power supply but read-only `power_supply` files, and sets no property (the sources at c2d281a;
the diff c1223f8..c2d281a has no such change: 0062 is the guest's own IOKit trace); the fork's scripts touched no USB
property or file before this change; and the Mac did not see the phone on USB **before** the switch either (that
session was staged over wireless adb for that reason), with One UI's framework still running. So that session's
missing USB was not caused by the switch; the cable, the Mac's port, or a gadget state One UI already had are left
(a guess until the lines asked for in the PR come back).

## 6b. The hardware backend (for the fork's later device profiles)

xnuhost has two forms of the phone's hardware (`docs/hardware.md` 7e, `docs/booter.md` 1): `samsung` (today's
Galaxy S24 Ultra paths, the default) and `treble` (vendor-neutral: the AIDL HALs through servicemanager, evdev by
capabilities, standard sysfs classes by named paths). Nothing changes for the fork while it passes nothing: every
bridge is `samsung`, exactly as before.

A device profile of the fork chooses with settings, in the staged image set's `xnuhost.conf` or on the command line
it builds (the command line wins per setting):

| Setting | Values | Default |
|---|---|---|
| `hw-backend` | `samsung`, `treble` | `samsung` |
| `hw-backend-<bridge>` | `samsung`, `treble`; bridge: `backlight`, `battery`, `thermal`, `haptics`, `touch`, `keys`, `audio`, `camera`, `wifi`, `bluetooth`, `display` | `hw-backend`'s |
| `hw-backend-fallback` | `0` (a missing treble interface leaves the bridge off), `1` (it uses its samsung form) | `0` |

On the command line: `--hw-backend treble`, `--hw-backend-battery samsung`, `--hw-backend-fallback 1` (or `--set
KEY=VALUE`). A bad value or an unknown bridge ends xnuhost at start (exit 2, before the session) with
`xnuhost: bad value for --hw-backend...` or `xnuhost: <file>:<line>: bad setting hw-backend...`. The log has one line per bridge, `hw: <bridge>: backend <name> (<why>)`, and for a
treble interface that is missing `hw: <bridge>: treble: missing: <what>; ...`; the fork may show them in the
session's log view. The fork's own scripts keep their Samsung paths (the backlight glob, `gpu_max_clock`,
`cpufreq_limit`): the table in `docs/hardware.md` 7e lists their treble forms for the profiles.

Since 2026-11-21 xnuhost also finds the host phone itself (`docs/hardware.md` 7h): it reads `ro.product.model`,
`ro.product.device`, `ro.board.platform`, `ro.soc.model`, `ro.soc.manufacturer` and takes that phone's defaults from one
table (`runtime/bridges/hw/host_device.rs`), under every setting the fork passes. Nothing changes for the fork: on the
S24 Ultra the entry holds no defaults, and the session's command line is unchanged. A device profile may pass
`--host-device NAME` (force a row) or `--host-device none` (today's defaults on any phone); a name that is not in the
table ends xnuhost at start (exit 2) with `xnuhost: host-device=NAME is not a known phone (...)`. xnuhost's log says
the result in one line after its first, `host: NAME (...), matched by ro.product.model=...; read: ...; defaults: ...`.

### Automatic profile contract

For an unlisted ARM64 phone with a complete identity, OneOS can request
`status ikernel-metal` or `switch VERSION 1 takeover ikernel-metal`.
The app launcher sets `ONEIOS_ENGINE=ikernel`, `ONEIOS_SESSION_MODE=takeover`
and `ONEIOS_REQUIRE_METAL=1` for this request. Saved engine preferences stay intact.
The staged switch asks xnuhost for `--host-info` before selecting the engine.
It accepts `host-info: device=automatic takeover=untested engine=ikernel metal=required `
or the same prefix with `device=galaxy-s22` or `device=redmagic-11-pro-plus`.
The named rows use `exact_models` and `requires_metal=true` in `devices.json`.
OneOS checks the device, SoC, board platform and any required SoC manufacturer,
then sends the same status and switch arguments as for an automatic profile.
Their empty `models` lists leave older apps on automatic detection. Updated
apps limit native image choices to `24C69` and `24B156` and recheck saved
choices before resuming a download. The switch prints
`Automatic profile: iKernel with hardware Metal required` when the takeover checks pass.
OneOS requires that exact line as well as successful preflight. The detached switch checks again,
records `control/base/require-metal` and passes the requirement to the inner xnuhost.

For a known unsupported device or a confirmed GPU capability failure, the switch emits
`PREFLIGHT REFUSED: ONEIOS_GPU_UNSUPPORTED: <reason>`. Root passes the first 400 characters of
the reason including the marker to OneOS in `@@RESULT ready 0` or the switch refusal. Keep the marker
first so truncation cannot turn this into a generic setup failure. OneOS can show **GPU not supported**
and keep the logs local. A timeout, a missing helper or an unexplained driver failure keeps the regular
error and reporting path. This uses session ABI 1.

The GPU host must confirm a hardware Metal device before iKernel can start. A missing helper,
old library, software renderer or missing scanout fails setup. The normal return and battery
guards remain active. For the log messages, see [automatic profile graphics](../docs/gpu.md#automatic-profile-graphics).
