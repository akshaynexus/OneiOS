# Touch, S Pen, brightness and motion

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Match the input source to the symptom. A finger event, stylus report and sensor update take different routes. For wake behavior compare [motion during AOD](hardware-input.md#native-motion-during-always-on-display) with [panel policy](hardware-power.md#s24-ultra-panel-policy-boot-35).

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 7a. Panel backlight and ambient light

Details and the phone test: `runtime/bridges/brightness/README.md`, `drivers/brightness/README.md`. The panel's own
per-VRR brightness/gamma banks and HBM↔refresh coupling (why a 120 Hz jump can flicker without both banks eager):
`docs/s24u-firmware-mining.md` §1.3.

In [report 467](https://github.com/akshaynexus/OneiOS/issues/467) the Galaxy S24 Ultra's
front sensor first reported 0.000 lux. At zero the XYZ triplet has no chromaticity.
Native iKernel now supplies D65 at one millilux in the HID colour fields alone. The
illuminance, integer level, raw reading and auto-brightness input remain zero. Even
sub-lux readings with real colour keep their original XYZ. Host-tested only. Stage
the updated `bin/ikernel` and compare True Tone in darkness and daylight with Night
Shift off. Check `brightness/als: first ALS reading`, `HID ambient light sensor (XYZ)`
and `display colour matrix`, then verify the white point and auto-brightness on the panel.

Native iKernel with NativeMetal keeps CoreBrightness's choice of frame-synchronous brightness
for the built-in display. The [hosted brightness override](../drivers/brightness/README.md#native-ikernel-display-discovery)
sent `backboardd` through legacy display setup on the Galaxy S24 Ultra and S23 Ultra. The fix is
host-tested only. Check the first visible frame and slider response on both phones.

### The phone

- Panel: `E3_S6E3HAF_AMB679FN01`, command mode, `qcom,mdss-dsi-bl-pmic-control-type = "bl_ctrl_dcs"`,
  `qcom,mdss-dsi-bl-min-level = <1>`, `qcom,mdss-brightness-default-level = <0x9f6>` (2550) [F DT lines 9233-9243].
  The node carries no `bl-max-level` of its own (the `PBA_BOOTING` stand-in panels have 0x639c = 25500 and 0xfff).
  Brightness is a DCS command that Samsung's panel driver (`ss_dsi_panel`, a vendor module, not in the kernel
  repository) builds from its candela tables (`samsung,ss_candela_map_table_revA`).
- The backlight class device: expected `/sys/class/backlight/panel` (Samsung's name; Qualcomm's is
  `panel0-backlight`) [I, not read on the phone]. `max_brightness` [U]: `brightctl info` prints both.
- Light: `als_rear` = Sensortek STK6D2x, I2C address 0x47, `stk,als_scale = <1000>` [F DT line 11736,
  `drivers/optics/stk6d2x_sec.c`, `stk6d2x.h:25`]. Samsung's rear flicker sensor: it faces away from the screen.
  Off until `1` is written to the input device's `enable` attribute; then one report per frame of its FIFO:
  `REL_X` infrared, `REL_RX` UV, `REL_RY` clear (each the gain-normalised average + 1), `ABS_Y/Z/RX` the gains
  (`stk_sec_report`). `/sys/class/sensors/als_rear/` has `als_ir`, `als_clear`, `als_uv`, `als_raw_data`. No lux in
  this mode; the scale to lux is not calibrated [U].
- The front light sensor is on the sensor hub (SSC): read over QRTR by `runtime/bridges/sensors` with `sensors=auto|ssc`
  (section 7i; on by default since 2026-11-25 with `sensors=auto`, not booted); the brightness bridge then takes its readings instead of `als_rear`'s.

### iOS side (`drivers/brightness`, port of iOSPlus10 `2201-laurel-backlight-panel-power.patch` and `9005-laurel-backlight-calibration.patch`)

- `OneiOSBacklight` (service name `AppleARMBacklight`): `backlight-control`, `IODisplayParameters`, `max-nits`,
  `min-nits`, `brightness-nits`, `backlight-calibration-parameters`, `backlight-marketing-table`; takes
  `{brightness, FadePeriod}` and `brightness-nits` and sends `OB_BRIGHT_SET` on the bridge channel. Since
  2026-11-12 also iOS 27's keys (from UniXNU-sheng's working iPadOS 27 service): `IODisplayParameters.BrightnessMilliNits`,
  `LmaxProduct`/`LmidProduct`/`LminProduct`, `NativeSandboxGrantProcess = backboardd`; `brightness-nits` signed.
  Since the 15:35 session also `DisplayBrightness` (the slider's position 0..1, or a dictionary `{Brightness, Commit,
  Period}`, read in 24A446's CoreBrightness): taken as the slider's level when its value is unambiguous (a float's bits,
  data or text; not the integers 0 and 1), and logged with what it held (`drivers/brightness/README.md`,
  "DisplayBrightness"). Host-tested decoder; not run.
- **Every level the dimmest (fix-brightness-path, 2026-11-23).** Phone, 2026-11-23: CoreBrightness used
  frame-synchronous brightness (`UseSyncBrightnessTransactionForDisplay: 1`), which goes to CoreAnimation, and QuartzCore
  has no brightness handler here (`Display 1, no brightness handler registered`); the service got only a truncated
  float and slider positions of 0. Fixed, not booted: backboardd's `useSyncBrightnessTransactionForDisplay:` answers NO
  (`BacklightMode.inc`; `oneios-bl-sync=1` keeps iOS's answer), so CoreBrightness sets `brightness-nits`; `LmidProduct`
  and `LminProduct` are 16.16 nits (CoreBrightness read the whole numbers as 1/65536 of them); `brightness-nits`, once
  it came, wins over the slider position. Read in 24A446's CoreBrightness with the addresses:
  `drivers/brightness/README.md`, "Why every level was the dimmest".
- **The slider, nits 0 and the touch IC (fix-brightness-touch, 2026-11-14).** Phone, 2026-11-13 (main 9f6dc38): iOS
  sent `brightness-nits` 0 with its display on; the panel went to its floor and the bridge slept the touch IC (dead
  touch until woken by hand); Control Center's slider sent only `DisplayBrightnessSliderPosition` and
  `DisplayBrightness`, both dropped. Read in 24A446 [F]: IOKit's serializer turns a CFNumber float into its truncated
  integer (`Brightness number 0x0 (31 bits)`: 31 is Float32's width there), so `DisplayBrightness` cannot carry the
  position; `DisplayBrightnessSliderPosition` and `brightness-nits-cap` are SInt32 16.16. Now: the slider position is
  the slider's level (the sliders work, no iOS-side code), the cap is kept and holds `brightness-nits` under it, nits
  of 0 or less are no level (the panel keeps its own), and the touch IC follows iOS's display power: backboardd's
  `IOMobileFramebufferRequestPowerChange` (selector 12, seen by hosted `0069`, sent as `OB_BRIGHT_POWER`) sleeps it at
  off and wakes it at on, and every power-key press wakes it (xnuhost's evdev reader). The return writes One UI's value
  and wakes the IC as before. Host tests: `test_bl_request` 2038, the bridge's brightness 81, `runtime/bridges/tests`
  (the channel's `OB_BRIGHT_POWER`), xnuhost (the power-key hook); the driver compiles (`oneios-tool kernel drivers
  --check`); the kernel with hosted 0069 and the new driver built (HOSTED_OUT=fixbr, xnu.macho 122efae5) and prelinked (audit 0
  failures, stubs 666 good, kernel.kc 7632e390); the
  boot is not done (not on the PC: no phone panel, touch IC or power key there). Details: `drivers/brightness/README.md` ("The slider, the cap
  and nits 0"), `runtime/bridges/brightness/README.md` ("The touch IC follows the display").
- **Only a change goes to the host (fix-gpu-perf, 2026-11-15).** A Control Center drag sends about 550
  `DisplayBrightnessSliderPosition` requests a second, most of them the level the one before had; each was a bridge
  message (whose fade the host started again) and a re-publish of `IODisplayParameters` and `brightness-nits` (nine
  objects made and freed). Now a request whose level, fade and flags are the last one sent is not sent again within a
  second, and the two properties are set only when they change (`oneios_bl_request.h` `obl_send_wanted`,
  `obl_publish_wanted`; iOS's display power request makes the next level go whatever it is). `setProperty` sends no
  IOKit notification, so this was CPU and bridge traffic, not a cause of iOS redrawing (`docs/newtodo.md`, update of
  2026-11-15, "the storms"). Line: `ONEIOS BACKLIGHT: N requests repeated the level last sent (L of 65535): not sent
  again, nothing re-published` (every 1024). Host test: `test_bl_request` 2044 checks. Not run on the phone.
- **Why the slider did nothing** (phone, 2026-11-12): vmm-present makes MobileGestalt answer `IsVirtualDevice`, and
  24A446's CoreBrightness then runs `VMBLControl` (log: `Set VM Mode 3 BLControl`), which sends brightness to a
  Virtualization.framework host over remote XPC and never to the service. `drivers/brightness/BacklightMode.inc`,
  built into the Metal plug-in that runs in backboardd, gives `initBLControl:` mode 1 (BLControl) in backboardd only.
  Evidence, addresses and the next boot's lines: `drivers/brightness/README.md`. Built, not yet run.
- The original `AppleARMBacklight` class is in the kernel collection (AppleARMPlatform) [F kernelcache 24A446], so
  the class cannot have that name; conformance for CoreBrightness's `IOObjectConformsTo` is made by linking the
  class under the original's metaclass at run time (`oneios_bl_conform=0` turns it off).
- Light: `OB_BRIGHT_ALS` readings are kept in the kernel. The way to CoreBrightness is a HID device for the
  original `AppleUSBALSService` (AppleHIDALSService is in the collection): `OneiOSALSDevice.cpp`, built into the
  hosted kernel's HID archive against the collection's `IOHIDDevice` layout (section 7b) and started after the
  touch screen and the buttons. With `oneios-als-spu=1` (2026-11-25; the kernel's default 0, xnuhost adds 1 when the light comes from the hub, which `sensors=auto` makes the default) it is an iPhone's SPU light
  sensor instead, for CoreBrightness itself (section 7i).

### The bridge (`runtime/bridges/brightness`)

- Route: the backlight sysfs node as root (no system_server, no surfaceflinger, no binder). Slider squared over
  `1..ceiling`; never 0; One UI's value written back at the stop.
- `als_rear` read by evdev without a grab; clear counts x `ONEIOS_ALS_SCALE` millilux.
- Two backends (section 7e): samsung, the above; treble, the standard backlight class by named paths
  (`panel0-backlight`, `panel1-backlight`, `backlight`, `lcd-backlight`, `panel`), the whole range, the touch IC left
  alone, no light sensor yet. `runtime/bridges/brightness/README.md`, "The two backends".
- A failed panel write is logged, always on and rate-limited (2026-11-29, from Clysmic590/OneIOS-s25plus `ddb13693`):
  `brightness: panel write NODE <- VALUE: WHY` at the first failure and every 64th after it; a write that works ends the
  run. Before, a refused write was silent. `written` is not updated, so the next write of the value tries again.
- `ONEIOS_BRIGHTNESS_HOLD_OFF=1` (opt-in, 2026-11-29, same source; **off by default, the S24 Ultra unchanged** until an
  A/B phone boot): while iOS's display is off a level it sets is not written but held, a 0 after it is dropped, and the
  display on lights the panel at the held level (`brightness: ONEIOS_BRIGHTNESS_HOLD_OFF=1: ...` at open). Without it a
  level set while off is written at once (the lock screen's level lit the S25+'s locked panel). Host tests:
  `brightness::tests::hold_off`, `hold_off_env`, `session::panel_write_tests`.

### Missing, unknown

- [U] everything on the phone: the node's name and range, writing it in the session's namespace, the sensor's
  `enable` file, the counts in known light.
- [U] everything in iOS: no session reaches backboardd yet.
- The HID light sensor device is built and starts (`ONEIOS ALS: on` in a PC boot) and `AppleUSBALSService`
  attaches to it; no reading has gone through, and whether CoreBrightness uses its events is [U]. A rear sensor is a poor
  input for auto-brightness in any case (dark when the phone lies face up).
- iOS's `IOMFBBrightnessLevel` on the framebuffer is not handled here (the display driver is UniXNU-droidvm's).
- **EDR and nits (fix-display-colour, 2026-11-13).** QuartzCore takes the display's EDR headroom and nits from the
  brightness capabilities (`IOMFBDisplay::update_brightness_capabilities`: `MaxNits`, `MinNits`, `MaxNitsEDR`,
  `EDRPotentialHeadroom`) [F, 24A446]. The real iPhone18,2 tree has them on `/backlight` and `/exbright` [F,
  `out/kernel-inputs/24A446/devicetree.bin`, 16.16 numbers divided out]: `EDRPotentialHeadroom` 8.0,
  `EDRReferenceHeadroom` 12.0, `edr-max-nits` 1600, `user-accessible-max-nits` 1060, `override-boot-brightness-nits`
  80, `panel-gamma` 2.2, `LmaxProduct` 3000, `LminProduct` 10, `DBVMin` 117, `DBVMax` 2047. This service publishes
  `BrightnessMilliNits` 0.038-500 nits and `LmaxProduct` 500 and no EDR key, and the Metal plug-in holds the headroom
  at 1 in backboardd, so iOS renders no EDR here; with the 8-bit sRGB display path that is right. The S24 Ultra
  panel's own luminance is in the display helper's `panel colour mode ...; HDR types ..., luminance max ...` line (not
  read yet); EDR keys for this service wait for that number and the half-float path
  (`kernel/patches/oneios-hosted/display/README.md`, "Colour, depth and the panel").

## 7b. Touch screen and buttons (fable-hid, 2026-11-11)

Details, the layout header's evidence and the log lines: `kernel/patches/oneios-hosted/hid/README.md`.

### The phone

- Read on the phone on 2026-11-12 (One UI 8, `getevent -lp`, `/sys/class/sec/tsp`): `event0` `gpio-keys` (Volume Up only),
  `event1` `pmic_pwrkey` (Power), `event2` `pmic_resin` (Volume Down only), `event8` `sec_touchscreen` (the screen,
  `INPUT_PROP_DIRECT`), `event9` `sec_touchpad` (a pointer device with the same axes, not taken). The numbers can
  change between boots; xnuhost finds the devices by their bits, not by number. Neither key device has `EV_REP`.
- The touch IC: Synaptics S3916T, firmware SY35030014. Multitouch protocol B: 10 slots, `ABS_MT_POSITION_X/Y` 0..4095
  each, `ABS_MT_TOUCH_MAJOR/MINOR` 0..255, tracking ids 0..65535, no pressure axis. Its `cmd` interface offers, among
  others, `set_game_mode`, `dead_zone_enable`, `set_grip_data`, `blocking_palm` and `get_status` (read: `WET:0,NOISE:32,FREQ:0`).
  Nothing of OneiOS writes those; the report rate and the edge rejection One UI left are what a session gets [U: not
  measured].
- The volume keys are one rocker: holding both ends at once can chatter (session of 2026-11-12: 6 key events in 3 s).
  The fork's return chord tolerates releases under 0.5 s since OneOS `7839e4b`.
- No Home key and no ringer switch.

### The path

1. xnuhost (`runtime/xnuhost/src/input.rs`) opens every event device that has multitouch positions or one of the
   three side keys, **read only and without `EVIOCGRAB`**, and puts the events on one virtio-input
   device (`/arm-io/input-0`) with the panel's own axis ranges in its configuration. Linux power-key autorepeat
   (`KEY_POWER`, `value == 2`) is dropped rather than forwarded, and when the guest lags behind, consecutive complete
   identical-shape multitouch motion reports in `virtio_input.rs` coalesce while keeping the first motion sample after
   touch-down, key/contact lifecycles, partial reports, and S Pen events strict FIFO (`docs/booter.md` 2.8). The switch's Volume Up +
   Volume Down watcher reads the same key devices beside it. Each touch frame also carries its scan time (`EV_MSC` /
   `MSC_TIMESTAMP`, in counter ticks), and after `SYN_DROPPED` the device's state is read again so that no lift is
   lost (`docs/booter.md` 2.8).
2. In the kernel, UniXNU-droidvm's `DroidVMVirtioInput.c` (staged with `OneiOSSideKeys.inc`) reads the queue: the
   finger set goes to the digitizer, a side key's state to the buttons.
3. Two HID devices of UniXNU's `NativeHidInput`, subclasses of the collection's original `IOHIDDevice`
   (`OriginalHidDeviceABI.h`): "OneiOS touch screen" (Digitizer / Touch Screen, ten fingers, each axis 0..32767,
   Built-In, DisplayIntegrated) and "OneiOS buttons" (Consumer Menu, Power, Volume Increment and Decrement,
   Telephony Ring Enable, a boot keyboard).
4. Apple's IOHIDFamily and IOHIDEventDriver, unchanged in `kernel.kc`, parse the reports and make the HID events
   backboardd reads. The touch reports are handed over with the frame's scan time (`handleReportWithTime`), so the
   events carry the time of the scan, not of their arrival.

Where the time of one touch goes and the log lines that measure each step: `kernel/patches/oneios-hosted/hid/README.md`,
"Latency".

Coordinates: each axis of the panel's range is scaled to the digitizer's full range, which iOS maps to the whole
display, so the panel's range covers the guest's mode (the panel's own 1440 x 3120 by default) when the guest's
frame fills the panel. Home is the swipe up from the bottom edge: a finger that lands in the bottom 4 % starts on the edge, and
edge contacts carry the edge flag SpringBoard's gestures need.

### Keys

| Key | evdev code | iOS usage |
|---|---|---|
| Power | `KEY_POWER` 116 | Consumer / Power |
| Volume up | `KEY_VOLUMEUP` 115 | Consumer / Volume Increment |
| Volume down | `KEY_VOLUMEDOWN` 114 | Consumer / Volume Decrement |
| (none on this phone) | `KEY_HOMEPAGE` 172 | Consumer / Menu (Home) |
| (none on this phone) | `KEY_MUTE` 113, each press flips it | Telephony / Ring Enable (the ringer switch) |

The side keys stay ungrabbed: iOS and the switch's watcher both see every press, including the two of the
Volume Up + Volume Down chord that ends the session.

### Missing, unknown

- [U] everything on the phone: the touchscreen's axis ranges and rate, whether it reports while One UI's framework
  is stopped, palm rejection, the feel of the edge band.
- [U] whether iOS 27 reads Ring Enable = 1 as "ring"; nothing sets it on this phone.
- A guest frame that does not fill the panel (letterboxed) needs an offset in the transport's scaling; not written.
- No trackpad, no motion sensors (the transport's code for them is compiled and finds no such device). The S Pen: section 7f
  (off by default, `pen=auto`).

### Firmware double-tap to wake

During exclusive Takeover, hardware wake is forwarded by default on matching OLED Galaxy S23, S24 Ultra,
S25/S25+/S25 Ultra, and Snapdragon S26/S26 Ultra profiles. The host checks the reported model, board, and SoC
(with the existing missing-property fallback for SM-S928B). Only the selected `sec_touchscreen` advertising
`KEY_WAKEUP` can wake the guest while the screen is off. This does not change firmware power settings, unlock
the guest, or enable always-on display. Set `touch-wake-gesture=0` in the saved `xnuhost.conf` to disable it.
The broader device support is host-tested only; a real double tap from a locked, dark screen is still required
on each newly eligible hardware family.

### iKernel touch discovery, rotation, and multi-card Exynos DRM (host-tested only)

- **Touch discovery (`runtime/xnuhost/src/ikernel_host/touch.rs`, `runtime/bridges/hw/treble.rs`)**: scans
  `/dev/input/event0..63` (matching `treble_input.rs`), prefers native `sec_touchscreen` and `INPUT_PROP_DIRECT`
  multitouch devices, falls back to a non-direct non-stylus `ABS_MT_POSITION_X/Y` candidate when no direct
  touchscreen exists (such as HONOR `thp`/`ts_kit` touch hubs; issue #509), logs skipped MT candidates once at
  startup, and includes `thp`, `ts_kit`, `honor_ts`, `syna`, and `ABS_MT_POSITION_X/Y` capability matches in
  `discover_touch_names()`. Side keys remain ungrabbed.
- **Multitouch protocol A (`touch.rs` `MtProtocol`, issue #509)**: a selected touchscreen without `ABS_MT_SLOT` is
  read as protocol A: each frame lists every contact (ended by `SYN_MT_REPORT`), a contact keeps the slot of its
  tracking id (or of its place in the frame when the device sends none), and a contact no longer listed lifts.
  Before this, such a device was read as protocol B: its first finger went down and never lifted, since protocol A
  sends no `ABS_MT_TRACKING_ID -1`. Tracker report 87 (#551; HONOR PTP-N59, SM8750, runtime 0.1.114, before #542)
  selected `/dev/input/event6 "input_mt_wrapper"`, direct, `x 0..10111, y 0..22399` on a 1280x2800 panel
  (xnuhost-session.log lines 62-65); main selects the same node (`selects_the_logged_touchscreens_of_reports_87_and_92`).
  HONOR/Huawei THP drivers fill `input_mt_wrapper` from a userspace daemon and are commonly built for protocol A;
  that this phone's wrapper lacks `ABS_MT_SLOT` is a guess the next report's line shows. Lines (lasting):
  `ikernel: input PATH "NAME" touch (x A..B, y C..D, MT protocol A (SYN_MT_REPORT, no slots)|B (slots)), not grabbed`
  and, once per session, `ikernel: input: first touch frame from PATH sent to iOS` (no such line: no contact reached
  xnuhost, so the device or the vendor's touch daemon sent nothing). Host-tested only
  (`honor_input_mt_wrapper_protocol_a_taps_lift`, `protocol_a_*`); the PTP-N59 needs a retest on a runtime with
  this change.
- **Touch rotation (`touch-rotate=0|90|180|270`)**: rotates normalized iKernel iOS touch coordinates clockwise before
  rim-snap when a digitizer's axes do not match the guest display orientation (default `0`, no-op; issue #520).
  Tracker report 92 (#551; SM-F971U, SM8850, runtime 0.1.114) drove the inner panel `DSI-1` 1848x2448 (connector 70,
  xnuhost-session.log line 31) and read `/dev/input/event10 "sec_touchscreen"` (`x 0..4095, y 0..4095`, line 63);
  touch worked but turned 90 degrees, so the panel/input pairing is right and only the angle is wrong. Both axes are
  0..4095, so the log holds nothing that says 90 or 270; no automatic angle is set. Every session now logs, once,
  `ikernel: input: touch rotate N deg (wire mode ..., the touch-rotate switch); Android's own mapping: PATH
  touch.orientation=ORIENTATION_N|PATH sets no touch.orientation|no NAME.idc in Android's idc folders` (read only,
  from Android's `.idc` folders by device name). A Fold8 report with that line, or with the angle that works, gives
  the per-device default.
  To find the angle on the phone, open the OneiOS app in iOS, Overview, "Touch & S Pen", Touch Rotation, and pick 0, 90,
  180 or 270: the app writes `touch_rotate.request`, xnuhost turns the session's touch at once (`LIVE_ROTATE`, read
  once a frame by the session's readers) and saves `touch-rotate=N` in the separate `config/xnuhost.conf` so the next
  session starts with it; a tracker report then carries it in its switches. Line: `ikernel: control: touch rotate set
  to N deg from the OneiOS app (saved as touch-rotate=N in PATH|not saved: ...)`. Host-tested only.
- **Exynos / multi-card DRM (`runtime/bridges/hw/host_device.rs`, `runtime/xnuhost/src/display.rs`)**: when
  `hw-backend-fallback=1` and `/dev/dri/card0` exposes 0 connected panel connectors (such as Exynos Xclipse where
  `card0` is `sgpu`/`amdgpu` and `exynos-drm` exposes `DSI-1` on `card1`; issues #498, #504), `kms::open_for_backend`
  falls back to scanning `/dev/dri/card1..7`, and `drm_init` performs the Exynos CRTC/plane reset before atomic
  modeset whenever `DRM_IOCTL_VERSION` reports an `exynos` driver (leaving Qualcomm `msm_drm` / S24 Ultra untouched).
  An automatic profile whose GPU probe is `drm-amdgpu` (or whose first panel card is not `card0`) also gets
  `hw-backend-display=treble`, whose KMS open scans `/dev/dri/card0..7` for the connected panel first. The Galaxy A57
  report of #551 (SM-A576B, s5e8865, tracker report 80: `gpu-probe=drm-amdgpu panels=DSI-1:1080x2340120hs`, display
  bridge `samsung` on `card0`, "display: no connected KMS connector") ran runtime 0.1.114, which predates #542; the
  same facts now select the treble scan (`a57_exynos_panel_on_card1_selects_treble_kms_scan`). When no connector is
  usable, the error line names the card, its DRM driver and each connector with the reason it was passed over (or
  `0 connectors: a GPU-only card`), so the next report shows the cause.

## 7f. S Pen

The 15 November 2026 tests used an opt-in configuration. Check the installed settings before comparing results.

The S24 Ultra's S Pen (a Wacom EMR digitizer under the panel; writing needs no battery and no Bluetooth link) as an
Apple Pencil in iOS: hover, contact, pressure, tilt, the side button. **Off by default** until a phone session shows it:
xnuhost `pen=auto` (`--set pen=auto`, or `pen=auto` in `xnuhost.conf`), which also gives the guest `oneios-pen=1`.
The phone's image has had `pen=auto` in `overlay/userland/xnuhost.conf` since 2026-11-16, but xnuhost dropped the image
set's `pen=`, `pen-rotate=` and `pen-mirror=` until 2026-11-22 (then `config.c`, now `config.rs`; test in `config/tests.rs`), so the pen
had never run on the phone before that fix.

Native iKernel uses `pen=auto` on supported images. It forwards hover, contact, pressure, height, tilt,
barrel button and eraser through the `IDPN` digitizer service. Stationary hover height and tilt changes
are forwarded at the same panel rate as hover motion. `ONEIOS_IKERNEL_PEN_MODE=touch` selects tip-only touch
compatibility. A range-out keeps the last positive hover height in the child's Z while clearing range and
touch, so UIKit takes its hover-exit path (`__UIEventHIDPencilMaximumPositionZForEvent` returns 0 for Z=0)
and emits `RegionExited` to remove the hover touch. The single stylus transducer event layout and that
hover-exit path restore the hover state; see [s26.md](s26.md) "S Pen side button from iOS" for the
side-button action path.

### The phone

- [F] The pen's input device is `sec_e-pen` (event11 on the owner's phone on 2026-11-10 and in the session of
  2026-11-22; numbers move between boots, so xnuhost goes by bits and name). Read in the first session with `pen=auto`
  (2026-11-22, runtime 0.1.15 and the parent's config merge fix): `x 0..7229, y 0..15662, pressure 0..4095, distance
  0..255, tilt x -63..63, tilt y -63..63; keys: tool pen, rubber, touch, stylus`, no resolution on any axis.
- [F] Samsung's driver (read in its source, 2026-11-22: the S24 Ultra kernel tree `Elchanz3/android_kernel_samsung_pineapple_e3q`
  at 34d7e2d, `drivers/input/sec_input/wacom/wacom_core.c`; the same functions in `samsung-sm8650/android_kernel_samsung_sm8650`
  lineage-22.1; the device tree `samsung-sm8650/android_kernel_samsung_sm8650-devicetrees` 2f6a973,
  `samsung/e3q_eur_openx_w00_r09.dts`, node `wacom@56`, `wacom,wez02`):
  - one input device, `sec_e-pen`: `BTN_TOOL_PEN`, `BTN_TOOL_RUBBER`, `BTN_TOUCH`, `BTN_STYLUS` (no `BTN_STYLUS2`),
    `SW_PEN_INSERT` (1 with the pen **out** of its garage), and for its screen-off (AOP) mode `KEY_WAKEUP_UNLOCK` and
    `KEY_HOMEPAGE`; **no `INPUT_PROP_DIRECT`**; `ABS_X/Y` 0..the IC's maximum (fuzz 4), `ABS_PRESSURE` 0..4095,
    `ABS_DISTANCE` 0..255, `ABS_TILT_X/Y` -63..63, no `input_abs_set_res`. The maximums come from the IC's query at probe
    (the device tree's `sec,max_coords` 7315 x 15687, `wacom,max_tilt` 63, `wacom,max_height` 255 otherwise).
  - **no coordinate transform**: `wacom_coord_handler` reports the IC's own x and y (no `xy_switch`, no invert in the
    driver or in the device tree). The IC's frame has the short side on x, the panel's shape (7229 / 15662 = 0.462, the
    panel 1440 / 3120 = 0.462), so `pen-rotate=auto` gives 0 [F]; that the IC's origin is the panel's top left is [I]
    (the first Notes stroke from the top left corner checks it).
  - a frame: X, Y, `BTN_STYLUS`, `BTN_TOUCH`, pressure, distance (in every frame, also while touching), tilt, the tool
    key, `SYN`. The first frame of a proximity is dropped by the driver. The leave is two frames: pressure 0, `BTN_STYLUS`
    0, `BTN_TOUCH` 0, `SYN`; then distance 0, the tool keys 0, `SYN`. Whether a larger distance is farther is not in the
    source [U]: the `pen: in range` line's `height a..b/255 hovering` shows it.
  - **power**: probe ends in `wacom_enable`; after that only a userspace write changes it. `sec,enable_sysinput_enabled`
    is set, so `/sys/class/sec/sec_epen/enabled` takes `<display state>,<event>` as the touch IC's does: `2,1` runs
    `wacom_enable`, `1,0` `wacom_disable`, which leaves the IC in its garage / AOP survey mode: it sends no positions,
    only `KEY_WAKEUP_UNLOCK`, `KEY_HOMEPAGE` or a tap. One UI's input HAL writes it at panel power changes [I, as for the
    touch IC], so after the switch's blank it is asleep for iOS [I]. **Fix (2026-11-22):** with the host's pen xnuhost
    sets `ONEIOS_PEN_IC=1` and the brightness bridge writes the pen's node with the touch IC's: `2,0`, `2,1` at its open,
    at iOS's display on, at a power-key press and at the close; `1,0`, `1,1` at iOS's display off
    (`runtime/bridges/brightness/README.md`). By hand: `oneios-tool phone pen status`, `phone pen wake`.
- [I] No `EVIOCGRAB` is needed: in a session zygote and system_server are gone, so nothing else reads the device (as for
  the touch screen, `oneos/interface.md` 1); evdev gives every reader every event, and an ungrabbed device is One UI's
  again at the return as it was. xnuhost never grabs it. `input.rs` never takes it either (no side key, no multitouch), so
  the pen IC's `KEY_HOMEPAGE` never presses Home; `pen.rs` drops those keys and logs the first (`pen: key N from the pen's
  IC, not a pen key: its screen-off (AOP) mode ...`).
- [U] Palm rejection: the touch IC reports a resting hand as fingers; iOS's own handling of fingers while a pencil is in
  range is all there is (the two are separate digitizer services in iOS; nothing of ours drops fingers).

### What iOS needs (read in 24A446's shared cache on the Linux PC with `out/bin/ipsw`, 2026-11-15)

| Need | Where | Code read [F] or guess |
|---|---|---|
| A service that is Built-In with primary usage page / usage 0x0d / 0x20 (Digitizer / Stylus) is backboardd's "pencil digitizer" (`*** acquired pencil digitizer`); 0x0d/0x04 is the main display's, 0x0d/0x01 the AOP's; a second pencil service is refused (`*** already have a pencil digitizer`) | BackBoardHIDTouchEventProcessor, `__59-[BKHIDDirectTouchEventProcessor matcher:servicesDidMatch:]_block_invoke` (`isBuiltIn`, then `primaryUsagePage << 16 \| primaryUsage` against 0xd0001 / 0xd0004 / 0xd0020) | [F] |
| A touch is `UITouchTypePencil` (type 2) when its digitizer event's transducer type (field 0xb0004) is 0 (`kIOHIDDigitizerTransducerTypeStylus`); otherwise 1 (indirect) or 0 (direct, by DisplayIntegrated). No idiom check, no MobileGestalt answer, no pairing state on that path | UIKitCore `_UITouchSetBasicTouchPropertiesFromEvent` (`-[UITouch _setType:]`, ivar +0x160 = `-[UITouch type]`); `_UIEventHIDGetChildStylusEvent` | [F] |
| Hover: the feature flag PencilAndPaper/Hummingbird on, a stylus child whose Z (0xb0002) is not 0, and a maximum Z in the event's digitizer attributes | UIKitCore `_UIEventHIDShouldAllowHoverEventGeneration`, `_UIEventHIDPencilMaximumPositionZForEvent` (`BKSHIDEventGetDigitizerAttributes`); `/System/Library/FeatureFlags/Domain/PencilAndPaper.plist` in the image: Hummingbird Enabled true | [F] |
| The maximum Z and the maximum force backboardd puts in those attributes come from the service's `MaxHoverHeight` and `AccurateMaxDigitizerPressureValue` | both strings are in 24A446's BackBoardHIDTouchEventProcessor [F]; how they are read: UniXNU-droidvm's reading of iPadOS 27's backboardd (`ipados27/scripts/build-droidvm-hid-input.py`) | [I] for iPhone |
| A pencil's force is the event's pressure / 120 (an Apple Pencil's 0..4.17 for 0..500 under a maximum of 500); PencilKit widens its ink by that force | droidvm's reading (`-[UITouch _unclampedForce]`, PencilKit `InputPoint`) | [I] |
| Altitude and azimuth: UIKit reads the stylus event's polar orientation (`kIOHIDEventFieldDigitizerAltitude` 0xb000f, `Azimuth` 0xb0010) | droidvm's reading of `-[UITouch _updateWithChildEvent:]` | [I] |
| Apple's IOHIDEventDriver makes a stylus transducer of a Stylus collection; takes In Range, Tip Switch, Barrel Switch (button 1), Eraser (button 2), Tip Pressure, Z; **drops X and Y Tilt** and parses no azimuth or altitude | IOHIDFamily-2238.120.5 (the profile's pin) `IOHIDEventDriver.cpp` | [F] source at the pin |
| `IOHIDEvent::setFixedValue` is slot 26 (after getFixedValue's 25), discriminator 0x6e23 | `IOHIDEvent.h` at the pin; `__builtin_ptrauth_string_discriminator("_ZN10IOHIDEvent13setFixedValueEjij")` = 0x6e23, as the same builtin gives NativeHidInput's known 0xf637 for getFixedValue; and 24A446's kernelcache itself (`ipsw kernel cpp out/kernel-inputs/24A446/kernelcache.macho -c IOHIDEvent --methods`): slot 25 pac 0xf637, slot 26 pac 0x6e23, 37 slots | [F] |
| The event's IOHIDDigitizerEventData is 0xa0 bytes with orientationType at +0x58 (1 = polar) | droidvm (HID.framework `+polarDigitizerEvent:`); the wrapper checks size and type before it writes and counts a mismatch | [I], checked at run time |
| MobileGestalt `DeviceSupportsApplePencil`: not read by UIKitCore (no such string there); PencilKit, NotesSupport, Preferences, AnnotationKit read it (UI and settings). libMobileGestalt has a `supports-apple-pencil` string beside the `/product` `supports-*` names, and 24A446's iPhone device tree has no `supports-apple-pencil` | strings | [F] strings; [I] that the answer is that `/product` property and so false here. Not set by OneiOS: strokes do not need it; what Notes or PencilKit show differently with it is [U] |
| The side button: UIKit's pencil barrel events (double tap, squeeze) are generic-gesture HID events (type 0x27) of the pencil's own service, not the digitizer's button mask | UIKitCore `_UIEventHIDIsPencilBarrelEvent` | [F]. In native iKernel the host also turns `BTN_STYLUS` down/up into `IDKY` button events on the consumer-control service: the Action Button uses telephony page 0x0B usage 0x2D there (as backboardd reads it), media/volume use consumer page 0x0C, and Mute/Unmute toggles the host speaker gain ([s26.md](s26.md)); the xnu Barrel Switch path has no iOS action [U] |
| Pairing (PencilPairingUI, `com.apple.pencil.pairing.app`) is a Bluetooth Apple Pencil's; not needed for the digitizer's touches | | [I] |

### The path

1. **Host** (`runtime/xnuhost/src/pen.rs`; `docs/booter.md` 2.8 "The pen"). `pen::lookup` (one function, replaceable by
   another hardware backend) finds the device by its bits (`BTN_TOOL_PEN`, `ABS_X/Y`, `ABS_PRESSURE`; ranked up for
   `ABS_TILT_X`, `BTN_STYLUS`, `ABS_DISTANCE` and a pen's name; never a device with a side key or multitouch) and opens
   it read only. The filter turns each frame into one sample in fixed units (x, y 0..32767 turned to the panel; pressure
   0..4095 while the tip is down; height 1..255 while hovering; tilt in degrees; tip, side button, eraser end), sends
   only what changed, skips a frame like the last, and reads the state again after `SYN_DROPPED`. It sends at most one frame per
   8.33 ms (the panel's 120 Hz) but the edges, which go at once (see "Lag" below).
2. **The channel**: a second virtio-input device, `/arm-io/input-1` ("OneiOS pen"), with those fixed ranges, read on
   `input.rs`'s thread. The touch screen's device is unchanged.
3. **Guest transport**: the staged `DroidVMVirtioInput.c` (UniXNU-droidvm's code, unchanged: `KIND_PEN`) takes a device
   with `INPUT_PROP_DIRECT`, `BTN_TOOL_PEN` and `ABS_X/Y` as a pen and sends each frame to the pen sink: flags, x, y,
   pressure, distance, tilt, and the altitude and azimuth it computes from the tilt.
4. **Guest HID device** (`kernel/patches/oneios-hosted/hid`, `staged/hid_pen.rs`; with `oneios-pen=1`): "OneiOS pen", a
   third NativeHidInput, Transport SPI, report 4 in a Digitizer / Stylus collection (Tip Switch, Barrel Switch, In Range,
   Eraser, X, Y 0..32767, Z 0..255, Tip Pressure 0..4095, X/Y Tilt -90..90), Built-In, DisplayIntegrated,
   DigitizerCollectionDispatch, MaxHoverHeight 1, AccurateMaxDigitizerPressureValue 500. The SPI / Digitizer
   personality that takes the touch screen takes it too (IOHIDEventDriver at once).
5. **The event driver's dispatch** (NativeHidInput's edge wrapper, now on the pen's driver too) completes each stylus
   event: polar orientation, altitude, azimuth, pressure 0..500, Z 0..1. OneiOSHidInput.cpp publishes Built-In,
   DisplayIntegrated, PrimaryUsagePage 0x0d, PrimaryUsage 0x20, MaxHoverHeight and AccurateMaxDigitizerPressureValue on
   the event service and its interface once it attaches.
6. backboardd acquires it as the pencil digitizer; UIKit makes `UITouchTypePencil` touches with force, altitude and
   azimuth, and hover where the flag and Z allow.

### Tested

- Host: `pen/tests.rs` (`cd runtime && cargo test -p xnuhost pen::`; the C's `test_pen`): the lookup's test (a pen's bits, the rank, never side keys or
  multitouch), the sample (pressure scaling, hover height never 0 and half way without the axis, tilt by resolution, as
  degrees and by range, the four turns and the mirror, the eraser end, a tip without `BTN_TOOL_PEN`, out of range all
  zero), the frames (only what changed, nothing for a still pen in the air, the tip and the button, `SYN_DROPPED` read
  again), the guest device's configuration, `pen-rotate=auto`, the script's pen lines and the demo script.
- Generator: `cargo test -p oneios-kernel --test golden`, `the_pen_edits_fit_the_pinned_source` (the edits against
  NativeHidInput 24f1f3f after the phone's).
- PC boot (2026-11-15, Linux PC, qemu-aarch64 under `flock /tmp/oneios-qemu.lock`, 8 vCPUs, `--ram 4G`, a fresh Data
  store from the PC image set, `--no-input --input-script runtime/xnuhost/tools/input-demo.script --set pen=auto`;
  kernel.kc c99c179c of this branch: audit 0 failures, `stubs-check` 666 good, 0 bad; stopped by hand after 9.5 min, no
  panic). xnuhost: `pen: the guest's pen device is /arm-io/input-1 (the input script's pen); oneios-pen=1`, then 87 times
  `pen: in range 1988 ms: 70 frames (8 hovering, 62 touching), 2 strokes, pressure up to 3800/4095, tilt x 0..40 y -30..0
  degrees, the side button pressed 1 time; 0 unchanged frames not sent`. Guest: `droidvm input /arm-io/input-1: OneiOS
  pen, pen`, `virtio-input: 2 device(s) in the device tree, 2 started`, `pen: HID device started under IOHIDResource`,
  `pen: event driver IOHIDEventDriver attached`, `pen: Digitizer/Stylus, Built-In, ... published on the event service;
  edge wrapper 0` (printed before the first report: the wrapper is put on the pen's driver at its first report),
  `pen: 1 user client(s) on the event service: IOHIDEventServiceUserClient (pid 54, backboardd)`; at the end
  `pen: 6141 pen frames, 6141 HID reports (last result 0x0), 6141 sent (6055 stylus events given the pencil's angles,
  pressure and height, 0 of a layout not known)` (the 86 others are the out-of-range reports, for which the driver
  makes no event: its "multiple untouch" rule) and `pen: 3780 HID events queued for the service's client(s), 0 dropped`.
  So the event data's layout is the one the wrapper knows, in 24A446. **iOS's own log** (`oneios-tool ioslog show
  out/pcboot/data/data.img --proc backboardd --grep digitizer`): `digitizer attached (sender 100000216)
  service:<BKIOHIDService ...; eventSource: builtin; primaryUsagePage: 0xD; primaryUsage: 0x20; name: OneiOS pen;
  transport: SPI; ...>` and `*** acquired pencil digitizer` (beside `*** acquired main display digitizer` for the touch
  screen); and (`--grep encil`) 41 `touchstats 100000216-<main> ...: [ down: 2, up: 2, rangeIn: 1, rangeOut: 1, pencil: 2,
  pathsSeen: 4, destinations: { ... touchIDs: ... } ]`: backboardd counts the strokes as pencil touches and routes them
  to a destination. Not shown on the PC: an app drawing them (the boot shows no UI to the script), UIKit's hover, and
  the stroke's width.
- Host, 2026-11-22 (the Mac's arm64 Linux container of `runtime/host-tests.sh`, the xnuhost unit tests and the brightness
  bridge's only: xnuhost 14229 checks 0 failed; the whole `runtime/host-tests.sh` passed on f30188d, brightness 126 checks 0 failures; the Android xnuhost builds with
  `-Werror` on the Mac's NDK): `test_pen` with the S24 Ultra's
  `sec_e-pen` as the driver states and sends it (x 0..7314, y 0..15686, tilt -63..63, `KEY_HOMEPAGE` and
  `KEY_WAKEUP_UNLOCK` beside the pen's keys: rank 8; `pen-rotate=auto` 0 for the 1440 x 3120 panel; a hover frame in the
  driver's order, a contact whose distance the guest gets as 0, the two-frame leave, the hover height range, the
  screen-off keys and the garage switch never passed on); the coalescing (an edge at once, hover moves held and the newest sent at its
  time by the filter's `tick`, a hover within a pixel not sent, touching frames folded with the most pressure, the tip up and
  the leave at once 1 ms apart, a batch read late spaced by its own times: 5 of 40 frames sent and the 41st held, no
  period: every frame, frame times on another clock: the read's time); `test_brightness`: the pen's node woken, slept and woken with
  the touch IC only with `pen_ic`, refused when its `input/name` is not `sec_e-pen`, taken by its folder without an
  `input/` link, never written without `pen_ic`. `oneios-tool`: `cargo test -p oneios-log --test synthetic`
  (`pen_report`), `cargo test -p oneios-phone` (`--pen`, `phone pen`'s scripts). The full `runtime/host-tests.sh` was
  not run.
- Phone, 2026-11-22 (the parent; runtime 0.1.15, without this branch's fixes): the device found (`pen: /dev/input/event11
  "sec_e-pen": ... x 0..7229, y 0..15662 ...; turned 0 degrees`), `/arm-io/input-1` given, the guest's transport took it,
  the pen service published and opened by backboardd (pid 53). No `pen: the first event` while that log was read: the
  bridge of 0.1.15 never wakes the pen's IC (see "The phone"). Strokes in Notes not shown yet.

### Lag (spen-lag, 2026-11-22)

The owner's first drawing in Notes (2026-11-22, `out/session-logs/2026-11-22/kbd-debug/xnuhost-s3.log`): "S Pen works,
but the drawing is quite laggy at best and pressure does not work". The log: the IC sends about 480 frames a second while
in range (`pen: in range 188 ms: 91 frames (21 hovering, 70 touching)`), and before this fix each changed frame was a
virtio-input frame, a HID report and a stylus event (`oneios-hid: pen: 10116` at 7456.3 s to `12572` at 7464.2 s, all
sent); backboardd's CPU went to 99 %, 164 % and 126 % (`oneios-cpu`) while drawing, against about 30 to 45 % in sessions
without the pen.

**Fix (`pen.rs`'s filter, then `pen.c`'s):** at most one frame per 8.33 ms (`pen::PERIOD_NS`, the panel's 120 Hz), timed by the frames'
own kernel times. An edge (in range or out, the tip down or up, the eraser end, the side button) is sent at once with
the newest position and never held. Between sends the newest frame is held, a newer one replaces it, and `input.rs`'s
poll wakes when the held one is due (the filter's `due` and `tick`, `pen.rs`), so the last position of a pen that stops is sent too.
The pressure sent is the most of the frames folded together while the tip was down. A hovering frame within one guest
pixel of the last one sent is not sent. The `pen: in range` line counts all of it: `U unchanged frames not sent, C
coalesced (at most one frame per 8.3 ms but the edges), K hovering frames moved under a pixel; N sent`. Expected on the
phone: about 120 sent a second while drawing (a quarter of before) and backboardd's CPU back near the sessions without
the pen [I: not yet measured].

The wrapper was not the pressure's fault: that session's guest line says `12542 stylus events given the pencil's angles,
pressure and height, 0 of a layout not known` (of 12572), so every stylus event carried pressure 0..500, the polar
angles and Z. `edge wrapper 0` on the publish line is a global install counter printed before the pen's first report.

### On the phone: the lines that prove it

With `pen=auto` in the session's `xnuhost.conf` (or `--set pen=auto`):

| Step | Line |
|---|---|
| The device found, read only | xnuhost.log `pen: /dev/input/eventN "sec_e-pen": read only, not grabbed; x ..., y ..., pressure ..., distance ..., tilt x ...; keys: tool pen, ..., stylus (the side button); turned D degrees (...)` |
| The guest has the device | `pen: the guest's pen device is /arm-io/input-1 (the host's pen); oneios-pen=1`; guest `droidvm input /arm-io/input-1: OneiOS pen, pen` |
| The pen's IC awake | `brightness: pen: the S Pen's IC (/sys/class/sec/sec_epen/enabled) woken (2,0 then 2,1); it sleeps and wakes with the touch IC` (this branch's bridge); by hand `oneios-tool phone pen status` (`1`: on) and `phone pen wake`. Asleep: no `pen: the first event`, and at most `pen: key N from the pen's IC, not a pen key: its screen-off (AOP) mode ...` |
| The pen service published | `oneios-hid: pen: HID device started under IOHIDResource`; `oneios-hid: pen: event driver IOHIDEventDriver attached (...)`; `oneios-hid: pen: Digitizer/Stylus, Built-In, DisplayIntegrated, MaxHoverHeight, AccurateMaxDigitizerPressureValue published on the event service; edge wrapper 0` (a global install counter printed before the first report: it says nothing of the pen's wrapper, which goes on at the pen's first report; its proof is the frames line's `stylus events given the pencil's angles` above 0) |
| backboardd holds it | `oneios-hid: pen: 1 user client(s) on the event service: IOHIDEventServiceUserClient (pid N, backboardd)` |
| Events arrive | `pen: the first event from sec_e-pen`; per time in range `pen: in range T ms: F frames (H hovering, C touching), S strokes, pressure up to P/4095, height a..b/255 hovering, tilt x ... degrees, the side button pressed B times; U unchanged frames not sent, C coalesced (...), K hovering frames moved under a pixel; N sent` (N about 120 a second while drawing); `pen: SW_PEN_INSERT 1: the pen taken out of its garage`; guest `oneios-hid: pen: N pen frames, N HID reports (last result 0x0), N sent (N stylus events given the pencil's angles, pressure and height, 0 of a layout not known); the last: ...` and `oneios-hid: pen: N HID events queued for the service's client(s), 0 dropped` |
| iOS takes it as a pencil | `oneios-tool ioslog show DATA.img --proc backboardd --grep 'pencil digitizer'`: `*** acquired pencil digitizer` (not `already have`); `--grep 'digitizer attached'` lists the service |
| Pencil touches | Notes (or any PencilKit canvas): strokes whose width follows the pressure. `oneios-tool ioslog show DATA.img --proc backboardd --grep stylus`, `--grep 'ignoring digitizer event'` (must be absent for the pen's service), `--proc Notes --grep pencil` |

All of these at once: `oneios-tool log pen xnuhost.log` (each stage's first line or why it is missing, the stop lines, one row per time in range, the guest's counts, and whether the wrapper is on the pen's driver); live: `oneios-tool phone log --pen -f`. The tilt: this IC's -63..63 is taken as degrees (a range within +-90 without a resolution), sent as degrees, and the guest computes the altitude and azimuth from them; an S Pen leaned past 63 degrees reads 63.

`N of a layout not known` above 0 with `0 stylus events given ...` means the event data is not the layout orient()
knows: tilt and pressure then stay as the driver made them (pressure 0..1, no angles).

## 7i. Motion, ambient light, pressure and proximity

For positioning, see [GNSS across guest fork](port-handoff/idroid-gnss-fork.md).
The child keeps its device descriptors and socket path and starts without
a cached fix or a lock owned by a parent thread.

For the Galaxy S24 Ultra cadence and cross-device acceptance checks, see [the performance validation plan](s24-ultra-performance-validation.md).

Details: `runtime/bridges/sensors/README.md` (the host, the route, the HAL fallback), `kernel/patches/oneios-hosted/hid/README.md`
("Motion sensors", "The SPU light sensor", "SPU Barometer, Proximity, and fast SPU wrap watch"), `drivers/brightness/README.md`.
The research behind it: `docs/ports-2026-11-25-hw.md` sections 1 and 2.

### The phone (verified in S24 Ultra Boot 13, 2026-12-06)

- The accelerometer (`lsm6dsv`, 30..960 Hz), gyroscope (`lsm6dsv`, 30..960 Hz), magnetometer (`ak0991x`, 10..100 Hz),
  front light (`STK33F11 Light`, 5..15 Hz), barometer (`pressure`), and proximity (`proximity`) are on Qualcomm's sensor
  hub (SSC, the ADSP's sensors PD, its SEE), reached directly over Linux `AF_QIPCRTR` (QMI service 400, node 5 port
  `0x17` on S24 Ultra Boot 13). The rear light sensor `als_rear` (section 7a) gives 0 lux on the S24 [F `docs/TODO.md`].
- Boot 13 observations (`out/boot13-latest-xnuhost.log`):
  - `sensors=auto` opened `accel`, `gyro`, `mag`, and front `ambient_light` cleanly and streamed `oneios-motion=15`.
  - `oneios-als-spu=0` was active because the phone's `xnuhost.conf` explicitly set `oneios-als-spu=0` in `boot-args`,
    preventing SPU ALS auto-brightness.
  - `ak0991x` streamed at 50 Hz (3000 samples/min) because asking for 25 Hz forced the hardware up to its next rate above
    25 Hz; `pick_rate()` in `sns.rs` now picks the highest supported rate `<= target` (20 Hz on `ak0991x`).
- The hub NUL-pads the names and vendors it reports (`"STK33F11 Light\0" (Sensortek\0)`, `"lsm6dsv\0"`): xnuhost
  printed them as is, 14 NULs in every session's `sensors:` lines, and the OneOS app's "Send to iOSOnAnd tracker" then
  failed (`xnuhost-session.log cannot be safely redacted as a distinct UTF-8 log`). Fixed 2026-12-12: `sns::c_text`
  ends a hub string at its first NUL, and the log bundle drops stray NULs (tools/oneios-tool/README.md, log-bundle).
  Host-tested; not yet phone-booted.
  - Transient SEE error events `6` (`NOT_AVAILABLE`) and `4` (`INVALID_STATE`) are now logged with human-readable names.

### Native iKernel Boot 23 motion processing

On the S24 Ultra, the 306041.181 s report counted 14,225 samples each from the accelerometer and gyroscope
and 1,182 motion frames offered to the guest. The SSC decoder now reads protobuf fields directly without
building temporary field lists for each report, SUID, event and sample. The physical stream rates are unchanged.
The orientation sequence at 305775.293, .395 and .446 s was portrait, face-up, portrait. Native iKernel now
requires two matching frames to go from an upright orientation to flat, adding one frame (about 50 ms at
20 Hz) for that transition only. Host-tested, not booted. Compare `sensors: orientation ->`, `sensors: 60 s`
and `thermal: 30 s` under matched use before attributing any CPU or temperature change to this fix.

### Native motion during Always On Display

On the S23 Ultra, the panel reported 1 Hz at 8219.940 s and returned to
120 Hz at 8685.734 s. The entire minute ending at 8551.545 s was in AOD.
The hub reported 12,748 gyroscope samples and 3,000 magnetometer samples
that minute, even with only orientation requested. The S24 Ultra also
turned DeviceMotion off at 90191.494 s and entered AOD at 90193.028 s.
It still reported a face-down orientation at 90194.797 s. The two
one-minute windows that overlap this 48-second AOD interval each show
14,223 gyroscope and 3,000 magnetometer samples.

Previously the native bridge treated AOD as fully awake for every sensor.
It now leaves the light, pressure and proximity listeners running and
chooses motion streams from current iOS subscriptions. Orientation needs
the accelerometer. DeviceMotion adds the gyroscope. CompassMotion uses
both plus the magnetometer and its calibration. Raw gyro and
magnetometer readings also need the accelerometer, which triggers delivery
of a combined sample. A change in the requested set takes effect even
while the panel stays dim. Wake restores the normal stream set.

The host tests exercise the subscription mapping and send power, sensor
and light requests over a panel connection. Phone not booted. Check a
full `sensors: 60 s` interval between `panel power aod` and `panel power on`
with no gyro, magnetometer or fused motion requests. Expect zero new gyro
and magnetometer samples, working orientation changes and prompt motion
and compass delivery on wake. No battery saving has been measured.

### Native iKernel Boot 21 sensor report attribution

At `265066.227`, Boot 21 logged the same pair of unsolicited SSC error indications on all six clients, with sample
counts continuing in the next minute. The nearby iOS DeviceMotion subscription only changed delivery over the panel
link. The legacy bridge reused each discovery client for streaming and logged by receiving socket, so the capture
does not identify the indication's SUID or the firmware trigger. The bridge now closes discovery clients before
streaming, validates report SUIDs against the selected sensor, and includes the sender in SSC error logs.
Host-tested. Boot 22 verification is pending.

### iOS did not use the motion sensors: no `/product product-id` (fix/storefront-service-startup, 2026-12-06; built, not booted)

**The fault (S24 Ultra Boot 15e, 2026-12-06, `out/boot15e-live-ioslog.txt`; the session of 2026-12-06 23:19 had the
same xnuhost and kernel lines).** Every layer below iOS's frameworks worked: xnuhost `sensors: on: ssc ... oneios-motion=15
oneios-als-spu=1` and `sensors: streaming: accelerometer, gyroscope, magnetometer, light, barometer, proximity`; the
kernel `oneios-hid: motion: AppleSPUHIDDevice accelerometer, gyroscope, orientation, compass published`, the four opened
by `IOHIDEventDriver`, and `oneios-hid: motion: 60 s: 1121 frames from the host, reports: accelerometer 1121, gyroscope
1121, orientation 29, compass 1121`. Yet backboardd and SpringBoard logged, right after CoreMotion's `hwType,1,formFactor,0`
and `[CLIoHidInterface] Adding new Device with usage pair {32, 138}`, the fault `No accelerometer; not detecting
orientation!`, then `Orientation blocking: timeout exceeded!` (no rotation); LightSourceSupport `no deviceMotion available
on this device`; locationd never looked up the accelerometer `{65280, 3}` or gyroscope `{65280, 9}` services (only the
proximity's `{65280, 8}` was found); CMCapture's pocket detection had no `[CMSuppressionManager isAvailable]` (the camera
plug-in turns it off since 211d9ff4).

**The cause [F, 24B156's cache read with `oneios-tool sym cstr|refs|dis|callers`].** CoreMotion decides which motion
hardware a device has from its platform, and finds the platform by a chain of `MGIsDeviceOfType(id)` calls, one 20-byte
id per product (the chain around 0x1a842e978; V54's id there gives platform 0xc0; a device none matches is logged by its
`HWModelStr`). `MGIsDeviceOfType` compares the id with `IODeviceTree:/product product-id` (`drivers/brightness/README.md`
"Who tells the sliders", the same in 24A446). xnuhost's tree without an identity tree (the phone's image set has none)
had no `product-id` (it was given only to iOS 16.5, docs/userland.md "The iOS 16.5 identity"), so every check was NO, the
platform unknown, and CoreMotion reported no accelerometer, gyroscope or device motion: no autorotation, no
CMMotionManager data for apps, no CMSuppressionManager. bluetoothd's own `oneios-iokit: bluetoothd[N] property
"product-id" ... of IOPlatformDevice "product" -> not found` in the same boot is the same missing property.

Not the cause, checked: the board name. iOS's `HWModelStr` (and `hw.model`) is `oneios,xnuhost` (the root's first
`compatible`), not `V54AP`; UniXNU-droidvm fixed its iPad by the board name first, but there iPadOS's checks went through
it too. Changing it here would move every per-board table, among them audio's: hosted 0078/0086 keep the haptics chain in
`/Library/Audio/Tunings/oneios,xnuhost` (section 5, "The Actuator played silence"), so the board name stays.

**The fix.** xnuhost gives an iOS 27 image set without an identity tree the iPhone18,2's `/product product-id`
(`IOS27_PRODUCT_ID` in `runtime/xnuhost/src/config.rs`: the 20 bytes of 24B156's `DeviceTree.v54ap`, the same as
24A446's; the loader writes it with `product-description` as for iOS 16.5). The switch `product-id=auto|off` (default
auto; off: the tree before) is in `docs/switches.md`. One line stays on: `identity: /product product-id 198f2278...
(the iPhone18,2's) (product-id=auto; MobileGestalt's MGIsDeviceOfType, CoreMotion's platform)`. The tree changes, so
`/chosen oneios-identity` changes and hosted 0084 has MobileGestalt's cache made again once.

What else follows the id [F: the same 20 bytes are in 16 images of the cache]: CoreLocation, CoreBrightness
(`-[CBSBIM initialiseLimits:]`), UIKitCore, QuartzCore, SpringBoard, SpringBoardUIServices, SettingsFoundation,
PowerLog/PowerlogCore, ActionButtonSelector, VoiceMemos, CoreGPSTest and libMobileGestalt's own product table: the
answers a real iPhone18,2 gets. Bluetooth keeps its virtual chip: bluetoothd's chip factory takes the VM's
`APPLE_VIRTUAL` before it looks at the product (section 4). [U] whether CMSuppressionManager becomes available: if it
does, the camera plug-in's pocket-detection guard (211d9ff4) lets Cover Sheet capture build `BWPocketDetectionNode`
again; watch `cameracaptured` for -12780 with `pocketDetectionNode`. The S24 Ultra rule for defaults applies: an A/B
phone boot (`product-id=auto` and `off`, `frame:`, `touch:`, `thermal:` lines) before a tagged release.

**The lasting tool.** `oneios-tool ioslog health` has a `sensors` line (tools/oneios-tool/README.md): Boot 15e's log
gives `sensors 33  no accelerometer 4, no deviceMotion 2, orientation timeout 2, hid services 2, lux 19, ramps 4; ...;
usage pairs: {65280, 8} 2`.

**The proof lines (not booted).** xnuhost: `identity: /product product-id 198f22780020de24b092bead6616e6f88085e33c
(the iPhone18,2's) (product-id=auto; ...)`; the kernel: `oneios-mg-cache: identity ... ` with a new marker (the cache
made again). iOS (`phone pull-log DIR`, then `ioslog health`): `sensors ... no accelerometer 0, no deviceMotion 0,
orientation timeout 0, hid services N, ...; usage pairs: {65280, 3} ..., {65280, 9} ..., {32, 138} ...`; no
`hwType,1,formFactor,0` followed by `No accelerometer`; backboardd's orientation updates following the phone turned
(autorotation in an app that rotates); the kernel's `oneios-hid: motion: 60 s: ... SPU channel opens N, commands N`
with N above 0 (locationd opening the SPU channel).

**The light sensor in the same boot works**: CoreBrightness took the hub's readings (`trusted Lux: 4` ... `18`, 19 lines)
and ramped the backlight (`[BRT update: ALS]: Begin ramp: L_target=94.6 ... 102.0`, the kernel's `ONEIOS BACKLIGHT:
request N from backboardd {brightness-nits} -> level L`). Its range is narrow: `No AAB curve present in EDT. Creating
Default curves.` (`curve E1: 0.00 L1: 97.37 E2: 600.00 L2: 150.00`), because our tree's backlight has none of V54's
`/backlight` limits (`aab-constraint-e2` 600, `-l2` 220, `-l0b` 135, `-emax` 5000, `-lmax` 1060 nits, `aab-cap-e`,
`aab-cap-l`: `AAB Capping Curve loading failed due to size mismatch (4 != 0 != 0)`). Left: give the backlight those
limits scaled to the host panel's 500 nits; a brightness default, so with an A/B boot, not done here.

### The host (`runtime/bridges/sensors`, xnuhost `motion.rs`; `sensors=auto|ssc`, default auto since 2026-11-25)

- A SEE client ported from ios-redfin (MIT) on Linux's own QRTR: the hub's service 400 found at xnuhost's boot, each
  sensor's SUID and attributes (`accel`, `gyro`, `mag`, front `ambient_light`, `pressure`, `proximity`; `sensorctl qrtr
  --sensors` probes 9 types including `rgb`).
- `pick_rate()` selects an exact or lower supported ODR (preventing magnetometer ODR overshoot); `pressure` streams at
  the lowest rate `>= 1 Hz`; `proximity` subscribes on-change and decodes both `SNS_PROXIMITY_MSGID_SNS_PROXIMITY_EVENT`
  (769: `0=FAR, 1=NEAR`, raw) and fallback `1025` distance events. `Hub::start_with(Listeners { motion, light, pressure,
  proximity })` fans out all sensors on one `poll()` thread, stops every stream on display-off, and re-sends cached
  light/barometer/proximity values on display-on wake. `Hub::start(motion, light)` remains backwards-compatible.
- Motion frames go to a third virtio-input device, `/arm-io/input-N` "OneiOS motion sensors" (INPUT_PROP_ACCELEROMETER;
  the gravity vector 256 per g in iOS's sign, 16 per degree per second, 16 per microtesla); xnuhost adds `oneios-motion=7`
  (15 with a magnetometer). Only when the kernel collection has no `com.apple.driver.AppleSPU` member (`motion_allowed`,
  `session/board.rs`; v0.1.30 gave none at all): else `sensors: motion: not given to the guest: KERNEL has
  com.apple.driver.AppleSPU, ...; prelink it again`, and with one `sensors: motion: the kernel's AppleSPUHIDDevice ...`. Light readings go to the brightness bridge (`Bright::als_feed`, then `OB_BRIGHT_ALS`) in place
  of `als_rear`; xnuhost adds `oneios-als-spu=1`.
- No hub (auto): `sensors: off: source old ...`, no motion device, the rear light sensor: the boot of before.
- [I] about 125 wake-ups a second of the bridge's thread and 50 frames a second to the guest while iOS's display is on,
  one a minute while it is off.
- A frame is 10 virtio-input events (9 axes and `SYN_REPORT`): xnuhost's `virtio: 60 s: ... input#N q0 +29970` is 50
  frames a second, not touch. The guest turns each frame into an accelerometer, a gyroscope and a compass HID report
  whether or not a client asked for them (`oneios-hid: motion: 60 s: ... SPU channel opens 0, commands 0`), and
  backboardd's event system takes each one. On the Xiaomi Mi A3 (session of 2026-11-30, display on for 2.3 h) that was
  150 reports a second, one `kevent_id` wake-up each (`oneios-top: backboardd ... 375 4775` per 30 s) and 60% of an A73
  for backboardd all session. The Mi A3's host table row therefore says `sensors-hz=25` (2026-12-01; the command line
  and the image set's `sensors-hz=` win): half the reports; rotation is computed by the guest from each frame and needs
  no more. The S24 Ultra keeps 50. Not booted. Left: demand-driven reports (none while no client set a report
  interval), which needs a Report Interval feature in the motion devices' descriptors (`DroidVMMotionHid.inc`).

**S23 and S26 Ultra motion cadence candidate.** [Issue #281](https://github.com/akshaynexus/OneiOS/issues/281) and
[BlueOutside's S26 Ultra capture](https://github.com/BlueOutside/OneiOS/commit/7322048779af2e7d5482dea678d5cd62cea4d8fe)
show more than 11,000 rejected guest motion deliveries per minute. This adapts the fork's pacing idea using the existing
S24 cadence, but does not change the default on the two untested phones. Set `motion-coalesce=1` with
`oneios-tool phone conf set motion-coalesce=1` on SM-S911B or SM-S948B; set `0` to restore legacy delivery. The hub
requests, touch, and on-change sensors are unchanged. Host-tested only. With the same image, runtime options and workload,
compare the `sensors: 60 s` frame/drop/coalesced counters and rotate the device before and after display sleep,
then compare `frame:`, `touch:` and `thermal:` lines. The S23 boot or GPU issue is not established as fixed.

### iOS (`kernel/patches/oneios-hosted/hid`, `drivers/brightness`)

- Motion (`oneios-motion=MASK`): UniXNU-droidvm's `AppleSPUHIDDevice`s (proven on iPadOS 27 24A446 there: locationd and
  CoreMotion, backboardd's autorotation) for the accelerometer `{0xff00, 3}`, gyroscope `{0xff00, 9}`, device orientation
  `{0x20, 0x8a}` and, ours, the compass `{0xff00, 0x0a}`; their SPU command channel `AppleSPUHIDDeviceUserClient`.
  **Boot 15j (S24 Ultra, 2026-12-06):** once `product-id=auto` gave CoreMotion the `iPhone18,2` platform (`hwType=192`),
  SpringBoard's `CMWakeGestureManager` (`CLGestureService`) opened `{0xff0c, 3}` (upstream's trailing iPad-only "HID
  Sensor" collection on every motion descriptor), decoded the orientation device's 8-byte `mach_absolute_time()` vendor
  clear report as a Wake Gesture struct (`IsSuppressionActive:192`), and aborted SpringBoard 3× in
  `+[CMWakeGestureManager toPropertyC:]` (`CMWakeGesturePhone.mm:591`), triggering a launchd recovery reboot.
  **Fix (`staged/hid_motion.rs`, `OneiOSHidInput.cpp`, `session/board.rs`):** strip `{0xff0c, 3}` from all four staged
  motion descriptors and register exact `IOHIDEventDriver` personalities (`{"SPU", 0xff00, 3|9|0xa}` and
  `{"SPU", 0x20, 0x8a}`, score 100000) directly. `prelink roots` still leaves `com.apple.driver.AppleSPU` and the four
  kexts that link it out of both collections (`kernel/prelink/README.md`), and xnuhost / `oneios_motion_register` keep
  their AppleSPU clash guards. In addition, xnuhost (`session/board.rs`) checks the loaded `kernel.kc` for the legacy
  `{0xff0c, 3}` descriptor bytes (`06 0c ff 09 03 a1 01 c0`) and skips injecting `product-id` when `oneios-motion` is
  active against a pre-`6cc8538f` kernel (such as `v0.1.58` running with the stale `7a5d4b40cdfd` release kernel).
- Light (`oneios-als-spu=1`): the light sensor as an iPhone's SPU ALS `{0xff00, 4}` (Transport SPU, Built-In, VendorID
  0x5ac, `ALSCurveInfo`: Jesvi-iOS's reading of CoreBrightness), wrapped via `OneiOSALSEvents.cpp` to emit
  `kIOHIDEventTypeAmbientLightSensor` (12) with `kIsBuiltIn=1` and full millilux 16.16 `IOFixed` illuminance
  (`IOHIDEvent::setFixedValue`, slot 26, PAC `0x6e23`), re-posted within 15 ms of wake. `watchLightSensor()` now polls
  at 100 ms for the first 10 s so the wrapper attaches before `backboardd`/`CoreBrightness` open the service.
- Proximity (`oneios-prox=1`, **default 0**) and Barometer (`oneios-baro=1`, **default 0**): share `OneiOSALSDevice`'s
  `IOHIDDevice` metaclass (`OneiOSSensorRole`) over `OB_CH_BRIGHT` (`OB_BRIGHT_PROXIMITY=6`, `OB_BRIGHT_PRESSURE=7`),
  matching `IOHIDEventDriver` personalities `{"SPU", 0xff00, 0x08}` (Placement=1 top, `kIOHIDEventTypeProximity` mask
  `0x42`) and `{"SPU", 0x0020, 0x0031}` (`kIOHIDEventTypeAtmosphericPressure` (31), kPa 16.16 `IOFixed` + sequence for
  `CMAltimeter`). Wired end-to-end in `xnuhost` (`Hub::start_with` -> `bridge_dev::send_sensor`) and verified streaming
  in Boot 15h/15j (`barometer 59 samples, last 964.59 hPa; proximity 2 events (near)`; guest `ONEIOS BARO: 60 readings`).

### Proof lines (Boot 13 verified motion/ALS; Boot 15 targets barometer/proximity/SPU ALS)

- `oneios-tool phone qrtr --sensors`: `qrtr: SSC: service 400 version V at node N port P answers: ...` listing `accel`,
  `gyro`, `mag`, `ambient_light`, `pressure`, `proximity`, and `rgb` (if present).
- xnuhost: `sensors: on: ssc ...`, `sensors: streaming: accelerometer, gyroscope, magnetometer, light, barometer, proximity ...`,
  `sensors: 60 s: accelerometer N, gyroscope N, magnetometer ~1200 (20 Hz), ... light N readings, last N lux; barometer N
  readings, last NNN.N hPa; proximity N events, last far|near`.
- The kernel: no `class AppleSPUHIDDevice is a duplicate` panic; `oneios-hid: motion: AppleSPUHIDDevice registered below
  IOHIDDevice, ...`, `ONEIOS ALS: SPU ambient light service (0xff00/4) published`, `ONEIOS ALS: IOHIDEventDriver's
  dispatch wrapped`, and (with `oneios-prox=1 oneios-baro=1`) `ONEIOS PROX: SPU proximity service (0xff00/8) published`,
  `ONEIOS BARO: SPU barometer service (0x20/0x31) published`, plus their wrapped dispatch and 60 s counters.
- iOS (`oneios-tool phone pull-log DIR`, `ioslog --proc locationd`, `--proc backboardd`): `CLIoHidInterface` matching
  motion + barometer (`CMAltimeter`), `backboardd` proximity near/far dimming, `CoreBrightness` SPU ALS lines, auto-
  brightness following a hand over the front sensor, and autorotation.
