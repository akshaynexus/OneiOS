# Camera preview, photos and recording

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Start with the [lens checklist](camera-todo.md). Check [native camera routing](#v54-native-camera-routing-on-the-galaxy-s24-ultra) and [video capture](#ikernel-rear-video-and-43-capture) for the matching model. A working preview alone cannot establish photo or movie capture.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 7. Camera

**Galaxy S26 Ultra rear video** ([#468](https://github.com/akshaynexus/OneiOS/issues/468), host-tested only).
On SM-S948B with 24C69 the rear HAL streamed a 1440×1080 Photo preview and flushed.
The log has no subsequent fixed-rate rear start and does not identify the requested
Fig property. Fig can report 1920×1080 at 30 fps in both modes. The V54 profile now
distinguishes the rear wide Photo transport from fixed-rate video on SM-S948.
The ISP drains an incompatible live stream and reopens the latest selected mode.
Stop cancels the restart. Compatible modes still share the transport.

Stage the matching ISP and profile. Check `oneios-mode: format restart result=0` on
a live change, `mode 5 -> starting role 1 1920x1080@30`, sustained frames, encode
and clean close. Play the saved movie with sound, then take a full-resolution photo.

**iKernel Video mode ([Fold5 #453](https://github.com/akshaynexus/OneiOS/issues/453),
[S25 Ultra #460](https://github.com/akshaynexus/OneiOS/issues/460), host-tested only).**
On 0.1.108 the Fold5 front preview streamed 1920x1080 NV12 but H.264 opened at the still size
3648x2736. After 35 input frames, CMCapture reported a stop timeout in the capture graph.
Both phones streamed rear 1920x1080 NV12 without a corresponding recording session.
The host logs cannot identify which Fig property the graph chose or prove where it blocked.

The native ISP now describes continuous samples at the PrimaryScaler dimensions. The named
sensor mode and full-resolution StillImage output stay separate. A VGA preset sharing the
Photo entry no longer overrides the preview when the profile has dedicated video modes.
Photo and Video can switch on a running transport with matching dimensions and rate.
The provider applies per-output updates without discarding the other ports, checks for a
stopped session before delivery and restarts incompatible formats after pump teardown.

The signed provider built from iDroid `60710777dd40`. Linux host tests covered transport reuse
and delivery guards. The Objective-C Fold5 front and rear tests were syntax-checked against the
iOS SDK. After [staging the ISP](building.md#updating-native-v54-camera-support), select 1080p30
on both lenses. Verify `role 1 streaming 1920x1080 NV12` and `role 2 streaming 1920x1080 NV12`,
an encode session at 1920x1080, a clean codec close, a saved playable movie with audio and a
full-resolution photo after switching back. Check for any recurrence of `BWPixelTransferNode`.

**iKernel RAW startup recovery ([#452](https://github.com/akshaynexus/OneiOS/issues/452), host-tested only).**
The Galaxy S23 SM-S911U1 retains the usual RAW16 opt-in from the guest. If an automatic RAW start
misses its acknowledgement or first usable preview deadline before the stream header, xnuhost reaps
the helper and retries once with YUV stills on the same socket. The new helper receives the selected
lens, size, rate and controls. Further opens in that session use YUV. A second timeout closes the
connection. Once a header has gone out, a wedged lens switch requires a new open. An explicit
`ONEIOS_CAMERA_RAW=1` keeps RAW enabled and `ONEIOS_CAMERA_RAW=0` keeps it off.
After staging xnuhost, check for `retrying role ... with YUV stills on the same connection` followed
by `role ... streaming` with a new helper PID in the start line. The S23 failure mechanism still
needs confirmation on the phone.

**iKernel flashlight (SM-S928, SM-S931, SM-F946 and SM-S948, host-tested only).** On S24 Ultra Boot 24, direct Qualcomm
switch writes succeeded but the LED stayed dark. The [base Galaxy S25 report](https://github.com/akshaynexus/OneiOS/issues/308)
also showed a software ON state without visible light. The [S26 Ultra report](https://github.com/akshaynexus/OneiOS/issues/468)
described a brief flash while `sysfs-rear-flash` acknowledged ON and the guest still requested light.
The [torch bridge](../runtime/bridges/camera/README.md)
prefers the same helper as Camera, uses its reported rear brightness steps and checks the helper result.
If no rear camera is available from the helper, direct sysfs remains a fallback. Check steady light after the slider stops and
`hal: camera 0 torch ... (strength ...)`, then verify OFF and the One UI flashlight after return.

**iKernel V54 rear selection (2026-12-14, host-tested only).** Boot 21 repeatedly reached
`mode 5 -> starting role 1`. Boots 23 and 24 enumerated five lenses but opened only mode 7
(front). The previous provider advertised master property names that differ from the strings
CMCapture uses on 24B156. The dual, dual-wide and triple groups now expose
`SynchronizationPrimaryStream` and `PrimaryStreamConfiguration` with their access descriptors.
The provider remembers a primary lens selected before the wide stream opens. A live switch
requires a member of the same rear group. Separate autofocus, exposure and white balance
stream updates leave the selected physical lens alone.

**Exposure and autofocus.** Boot 24 logged 23 copies of the same continuous AF request and
23 pairs of `AeBiasMilliEv(0)` and `AeBiasMilliEv(8000)`. On 24B156, Fig encodes
`ExposureBias` as a linear gain, `round(256 × 2^EV)`. The provider now treats 256 as neutral,
returns the gain on reads and converts it to milli-EV for the HAL. The BW setter and Fig echo
share that gain so repeated values produce one update. Repeated continuous focus at the same
point also produces one update. Each single-focus tap still triggers autofocus.

The host test `camera_provider_translates_fig_gain_and_coalesces_continuous_controls` runs the
generated control code against the boot 24 sequence and checks rear zoom routing. Stage the
signed `ISP.mediacapture` with `phone ikernel sync-v54 --camera-provider FILE`. Phone verification
needs a visible rear preview, `role 1 streaming 1920x1080 NV12`, front and back switches,
0.5x/1x/3x/5x zoom, a saved still and neutral exposure without repeated +8000 mEV requests.

**iKernel manual focus.** The camera provider sends the iOS position in the range 0 (near) to 1 (far)
and returns the last valid manual position on property reads. The HAL and NDK scale it using the
selected lens's reported focus range. A lens switch replays the normalized position so the new lens
can resolve it independently. Boot 23 reported 20 diopters for ultrawide and 1.25 for the 5x
telephoto, which explains why a common 10-diopter range missed close focus on the ultrawide and
saturated early on the telephoto. Fixed-focus lenses and lenses that explicitly omit manual focus
keep their existing focus mode. The updated provider and Android helper must be staged together.
Phone validation needs near and far targets at 0.5x and 5x, followed by autofocus and a lens switch
while manual focus is active. The helper's `FocusPosition` controls and `fd=` values show what
was requested, and the recorded images show whether the lens reached the focus target.
[Apple lens position](https://developer.apple.com/documentation/avfoundation/avcapturedevice/lensposition?language=objc)
· [Android focus calibration](https://developer.android.com/reference/kotlin/android/hardware/camera2/CameraCharacteristics#LENS_INFO_FOCUS_DISTANCE_CALIBRATION)

Single and automatic photo flash are applied only to the HAL's dedicated still request. The next
preview request restores its own flash-off metadata, with continuous torch overrides preserved.
The NDK fallback has repeating preview controls and no dedicated high-resolution still flash.
On the phone, verify that Single does not fire in preview and fires when taking a still, Auto
responds to light level on a still, and continuous torch stays on until switched off.

If the vendor HAL explicitly rejects the selected preview stream configuration, the camera
helper tries one smaller advertised size of the same aspect ratio on the same physical or logical
camera. Malformed replies, camera-in-use, permission problems and transport errors do not change
the mode. The preview fallback does not add an independent high-resolution still stream.

Built on all three sides. **Where it broke (iOS's own log of the 2026-11-12 sessions): iOS's capture stack never used
our camera.** CMCapture 27 probes for one of six camera driver classes, found none in 5 s ("Camera driver not
started in time"), so its device vendor had no create function and every client got error -12786 and no camera;
the old plug-in was in no image and nothing would have loaded it. **The route now (2026-11-12, built, not run):
Apple's own plug-in loader.** The kernel publishes `AppleH9CamIn`; for that class CMCapture `dlopen()`s
`/System/Library/MediaCapture/H9ISP.mediacapture` and makes every device with its `H9ISPCaptureDeviceCreate`; that
file is our plug-in, on the Data seed and shown there by hosted 0056; it reads frames through AppleH9CamIn's user
client, which `cameracaptured`'s sandbox allows. No method of CMCapture is replaced. Details and the log lines the
next session must show: `userland/camera/README.md`. The host side's first phone run (camctl, NDK back end, 2026-11-11):
the cameras are listed and one opens, no frame arrived; the cause is fixed in the code and the fix has not run on
the phone yet ("The first phone run" below). Also `runtime/bridges/camera/README.md` (the host, the phone commands),
`drivers/camera/README.md`.

**The 2026-11-22 sessions (main 203a9e7, kernel with 0082; iOS's own log `out/session-logs/2026-11-22/s7-ioslog`):
the plug-in route works up to the device; CMCapture then had no model name.** In order: the kernel published
`AppleH9CamIn`, 0056 mounted the plug-in, `fcc_probeCameraDriverService ... Camera driver AppleH9CamIn is active`,
`ONEIOS CAMERA: ios: cameracaptured[51]: loaded`, `the device made: stream 0 Back Camera (17 formats)`, `stream 1
Front Camera (8 formats)`, `Created FigCaptureDeviceRef`, `ONEIOS CAMERA: user client opened by cameracaptured`. Then,
at each of cameracaptured's lookups: `Fig assert: "modelSpecificAVCaptureSessionPlist" at loopBail
(FigCaptureSourceBackingsProvider.m:2316)`, err -12780, `Created 0 in-memory built-in backings`: no source, so no
stream was ever asked for and no frame went to cameracaptured. **Cause** [F, read in the 24A446 shared cache]:
`csu_createSourceInfoDictionariesFromAVCaptureSessionPlistForCaptureDeviceIDs` reads its per-model plist with
`fcsbp_plistCreateAndPreprocess(FigCaptureGetModelSpecificName())`; that name is MobileGestalt's
`HWModelDescriptionForCamera` less a trailing "AP" (or "DEV"), and MobileGestalt answers it from `/product
unique-model` (on the iPhone18,2 "V54AP", so `CMCapture.framework/V54/`). The guest's `/product` had no
`unique-model`, so the name was NULL. **Fix (2026-11-22, built and host-tested, not run on the phone):** the loader
writes `unique-model` "V54AP" and the camera nodes (below, "The camera nodes"), and hosted 0084 removes
MobileGestalt's cache once when the tree changes (until 0084 the kernel removed it at every boot; `docs/userland.md`,
"MobileGestalt's cache follows the tree"). The same answer is MobileGestalt's `HWModelDescriptionForAnalytics`,
`...ForAudio`, `...ForPowerPerf` and `...ForAutomatedTesting` (one table entry each, all reading `unique-model`):
those were NULL before and are "V54AP" from 2026-11-22, "OneiOSAP" from 2026-11-23, "ONEIOSV54AP" from 2026-12-10 (below), with the cameras only. [U] who reads them (a search of the shared cache
for their importers stopped at its 10 minute limit); audio's tunings are found by HWModelStr (`oneios,xnuhost`, 0078).

**The 2026-11-23 session (runtime 0.1.16, hosted to 0087; `out/session-logs/2026-11-23/boot-0.1.16`): the Camera
icon shows and the app opens, the preview is black; CMCapture dropped the back stream because it runs in a VM.**
The nodes and `unique-model` worked: CMCapture read `V54/AVCaptureSession.plist` and made the device with both
streams. Then `-[BWFigCaptureStream initWithFigCaptureStream:...]` for `Back` was followed at once by `-[BWFigCaptureStream
dealloc]` for `Back`, and every source lookup failed: `unable to find a stream with port type PortTypeBack` (and
`PortTypeFrontSuperWide` for the front devices), `Fig assert: "err == 0 " at bail (BWFigCaptureDeviceVendor.m:1362)
- (err=-12780)`, `Failed to open streams for device Back Camera, this device will be disabled` (and the same for each
device of the plist). So no stream was asked for (`virtio: 60 s: ... camera#0 q0 +1`) and no frame came.
**Cause** [F, read in the 24A446 shared cache]: `-[BWFigCaptureDevice initWithFigCaptureDevice:deviceID:]` (0x1b041bc50)
takes the "external camera replaces built-in" path when `FigCaptureExternalCameraReplacesBuiltIn` is true, and that
is `FigCaptureIsRunningInVirtualization`: `sysctlbyname("kern.hv_vmm_present")` not 0. On that path it removes every
stream whose port is Back, BackTelephoto or BackSuperWide and keeps the front one. Our guest is a VM to iOS
(`/defaults vmm-present` = 1; bluetoothd needs it, section 4). Every caller of the two checks is in cameracaptured
(`_createDevice`, the vendor's init, `_copyStreamsForUnderlyingSourceAttributes`, `captureSourceServer_handleCopySourcesMessage`,
`csu_createVideoCaptureSourceInfoForCaptureDeviceFromModelSpecificPlist`, `CMIOExtensionFigCaptureStreamCreate`).
A second fault was behind it: V54's front devices ("Front Ultra Wide Camera", "Front Camera") want a
`PortTypeFrontSuperWide` stream, and ours was `PortTypeFront`.
**Fix (2026-11-23, host-tested, not run on the phone):** xnuhost adds `cameracaptured` to the boot arguments'
`owner-hide-vmm=` (the kernel's per-process `kern.hv_vmm_present` switch, Droid-VM-UniXNU's patch, in our kernel
since 2026-11-11) when the camera helper lists a camera; only cameracaptured is told it is not in a VM, bluetoothd
and the rest keep the VM. `camera-vm=show` in `xnuhost.conf` turns it off (`docs/booter.md`). The plug-in's front
stream is `PortTypeFrontSuperWide` and takes the formats of "Front Ultra Wide Camera" by name (a new plug-in: it reaches
the phone only with a new seed; the back camera needs only the new xnuhost). Lines that prove it
on the phone: `userland/camera/README.md`, "What the next session's logs must show".

**The second 2026-11-23 boot (main 44d9c49; iOS's log on the laptop `rel-logs/ioslog-int2/ioslog.txt`, xnuhost's
`rel-logs/boot-int2.log`): the VM fix worked, the back stream stayed, and the preview was still black.**
`oneios-iokit: cameracaptured[51] sysctl kern.hv_vmm_present -> 0`, `Created 2 sources`, `device: streams asked for (1)`.
Then five faults, each traced to its cause [F, read in the 24A446 shared cache with `ipsw dyld disass|xref`]:
1. `failed to copy ModuleInfo (err=-12787)`, then `Fig assert: "( portType && sensorIDString )"` and `Unexpected sensor ID
   ((null)) found for PortTypeBack`. `BWFigCaptureStream` asks `ModuleInfo` with requireSupported and answers -12787 itself
   when our SupportedPropertiesDictionary does not list it; `+[FigCaptureCameraParameters sensorIDStringFromModuleInfo:]`
   is `[NSString stringWithFormat:@"0x%04x", ModuleInfo[kFigCapturePropertyValue_SensorID ("sensorID")]]`, and
   `csu_createMultiStreamSourceFormatsArrayAndAddAVCompressionSettingsAttribute` looks the camera's tables up by port type
   and that string (V54's `CameraSetup.plist` `DefaultSensorIDs`: PortTypeBack `0x0903`, PortTypeFrontSuperWide `0x0914`).
   **Fix:** the plug-in lists and answers `ModuleInfo` `{sensorID: N}`, N from `DefaultSensorIDs` of the stream's port.
2. `failed to resolve format 'Video-FES-60'` (and every other name), then `Fig assert: "streamFormatDict"` and
   `"pixelFormatIsSupported"` for each AVCaptureDevice format. `csu_resolveFormatIndexForNamedStreamFormat` (CMCapture
   0x1b07b7644) compares a named format's SensorWidth/Height, Binned, HDR, FES with FESWidth/Height, MaxFrameRate,
   SIFREnabled with its binning factor (SIFRBinningFactor, else 2 when binned), QuadraBinningFactor,
   OptimizedForMidFrameSynchronization and SecureSigningFaceIDSupported with the stream format's SensorWidth/Height,
   VideoIsBinned, SensorHDRMode, FrontEndScalerOutputWidth/Height, VideoMaxFrameRate, SIFREnabled, SIFRBinningFactor,
   QuadraBinningFactor, OptimizedForMidFrameSynchronization and SensorSigningEnabled (first match wins, Experimental ones
   skipped). Our formats had no FrontEndScalerOutput size and no SIFR factor, so none matched.
   **Fix:** `userland/camera/oneios_camera_formats.c` makes those keys from each named format and from each companion
   (`Photo[DepthCompanionFormat]`: the parent's keys with the companion's over them), and the plug-in runs CMCapture's rule
   over its own list at each create (a lasting line, below). The outputs also list `x420` and `x422` (V54's 10-bit device
   formats; filled by `oneios_camera_scale.c`); the default `420v`/`420f` were there.
3. `native-metal: heap refused: ... UndefinedValue { ty: "MTLResourceOptions", raw: 6291968 }` (0x600200), then
   `Fig assert: "_heap" ... Failed to allocate metal heap` (FigMetalAllocator.m:878). FigMetalAllocator's heaps set bits 21
   and 22, which metal2vulkan refuses as not Metal's. **Fix** (our Metal plug-in, `docs/gpu.md` "What the camera needs"):
   the frontend takes unknown option bits off, once said per set.
4. `native-metal: missing NBLibrary newFunctionWithName:constantValues:pipelineLibrary:error: (answered nil)`, and
   `Fig assert: "function" ... function is nil (FigMetalContext.m:565)`: CMImaging's `-[FigMetalContext
   computePipelineStateFor:constants:additionalPipelineOptions:reflection:]` makes every compute function with that
   selector. **Fix:** NBLibrary answers it (the pipeline library is not needed: the runtime compiles its own).
5. cameracaptured `exited due to SIGSEGV` about 2 s after (3) and (4), 7 times in a few minutes (pids 51, 259, 271, 281,
   ...), each restart opening the camera again. [I] the crash is the graph using the nil heap or function (no stack was
   logged: the boot's `sheng-exc-name=` named only newfs_apfs); our plug-in's own code was not running then (its lines stop at `stopped (0
   pictures given)`). The plug-in also opened the phone's camera at the vendor's stream reservation for its published
   device (each cameracaptured start: `reading frames through AppleH9CamIn`, `no frame: Resource temporarily unavailable`);
   **fix:** it opens the camera at the graph's Start only, and closes it when the streams are given back.
The plug-in reaches the phone without a new seed since hosted 0090 (the boot addon, `oneios-tool phone addon`).
Host-tested; the next boot's lines: `userland/camera/README.md`, "What the next session's logs must show".

**The boot of 2026-11-23 13:45 (boot-jobs, the plug-in and the Metal plug-in by the boot addon): cameracaptured no
longer crashed and the Camera app still showed nothing** (`docs/HANDOFF-2026-11-23.md` 4c). The streams asked for at
08:17:26 and given back at 08:17:28 were the vendor publishing the device (its 2 s close timer), not a session. The
Camera app opened on the front camera, and "Front Camera" had no format (`Can't add <AVCaptureDeviceInput: ... [Front
Camera]> because the device does not support AVCaptureSessionPresetHigh`), so its session had no input. Causes [F, read
in the 24A446 cache with `ipsw dyld disass` and in V54's plists]:
1. Every named format of the front devices failed, and with them their device formats (`AVCaptureDeviceFormat
   '1080p30-16x9-422-10Bit' is derived from FigCaptureStreamFormat 'Video-16x10-FES-30', but that format couldn't be
   found`): V54's front devices keep their formats in `deviceInfoBase` files (`FrontUltraWideCamera-DeviceInfoBase.plist`,
   ...), which the plug-in did not read, and three devices ("Front Ultra Wide Camera", "Front Camera" = the plist's
   "Front Virtual Camera", "Front Ultra Wide Metadata Camera") resolve against the one front stream. **Fix:** the front
   stream has all three devices' formats with their bases. The `x422` output was already there.
2. `failed to resolve format 'Photo[FESCompanionFormat]'` and the two `[MidFrameSynchronizationOptimizedCompanionFormat]`
   of the back: CMCapture makes a companion from a copy of its parent with fixed steps (an FES companion gets `FES` true,
   a mid-frame one `OptimizedForMidFrameSynchronization` true, ...); the plug-in only laid the companion's keys over the
   parent's. **Fix:** CMCapture's table in `oneios_camera_formats.c` (`userland/camera/README.md`, "How CMCapture builds a
   companion"). On V54's own plists the old way gives exactly the phone's 3 back failures, the new way none.
3. `failed to copy WhiteBalanceGain (err=-12787)`: asked with requireSupported for the source's DefaultWhiteBalanceGains
   (`{RedGain, GreenGain, BlueGain}`, 4.12 fixed point). **Fix:** listed and answered 1.0 each.
4. `Fig assert: "pixelFormatIsSupported"` (11): the ProRes RAW (`btp2`) device formats, which stay off. No change.
5. `Failed to open streams for device Back Telephoto Camera, this device will be disabled` (and the ultra-wide, dual and
   triple): no stream on those ports; CMCapture disables them and goes on, which is V54's device list without them. No
   telephoto stream of the wide camera (it would publish a 4x lens that is not there). No change.
Host-tested and built for iOS (fix-camera-formats); not run on the phone.

### The model name stopped all audio: `OneiOSAP` and a link to V54 (fix-audio-camera-model, hosted 0088, 2026-11-23)

**The fault (the same v0.1.16 session, iOS's log `ioslog2/ioslog.txt`, 20:21:48):** no sound, no volume and no haptics
for the whole session. audiomxd logged `RoutingSettings_N71.cpp:1195 Creating subport config for webcam recording`,
then `PRECONDITION FAILURE (std::logic_error)`, `Precondition failure: webcamRecordingDSPList && "Need valid DSPConfig for
webcam recording"`, `VA Init Status: 1`, no `Ending Deferred Initialization`, no VAD device and no Speaker port, and
`VirtualAudio PlugIn is not initialized yet` 1618 times. The 2026-11-22 boots (s6-s9b, before 9ae1f0c) have no
webcam line, `Ending Deferred Initialization` and `VA Init Status: 0`.

**Cause [F, read in 24A446's VirtualAudio.plugin and shared cache on the laptop]:** RoutingSettings_N71 makes the
webcam subport only when `AVGestaltGetBoolAnswer(AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY)` is true, and its DSP list exists
only with input processing on (this guest logs `Input processing disabled`). AVFCapture's `AVGestaltGetDeviceFeatures`
looks up `FigCaptureGetModelSpecificName()` in its table of 41 models (each entry a `-` separated list of names:
`D93-D94`, `V53-V54`, `J517-J517x-J518-...`; `componentsSeparatedByString:` and `containsObject:`), and the webcam
key is 1 in every entry. That name is MobileGestalt's `HWModelDescriptionForCamera` less a trailing "AP" (or "DEV";
"v64s" becomes "V64s"): `___FigCaptureGetModelSpecificName_block_invoke`. Before 9ae1f0c the name was NULL (no
entry: false); 9ae1f0c's `unique-model` "V54AP" gave "V54", found in `V53-V54`.

**Fix (built and host-tested on the laptop, not run on the phone):**
- The loader's `/product unique-model` with the cameras is `CAMERA_MODEL` "ONEIOSV54AP" since 2026-12-10
  (`runtime/loader/src/machine.rs`,
  `Machine::unique_model` for `camera-model=`; the C's `XL_CAMERA_MODEL` in `machine.c`), in no entry of either table, so AVGestalt answers every key as with no name and
  VirtualAudio builds no webcam subport. Before 2026-12-10 it was "OneiOSAP", which has no digit and made
  `CommCenter` abort on 24B156 ("The model name and CommCenter" below). xnuhost's **`camera-model=NAME`** (`xnuhost.conf` or `--set`; 3-15 letters and
  digits ending in "AP"; `docs/booter.md`) chooses another: `camera-model=V54AP` is the name of 9ae1f0c, for an A/B
  boot. The name is part of the identity of hosted 0084, so a change of the setting makes MobileGestalt's cache again
  once in an existing Data store. One xnuhost line: `camera: unique-model ONEIOSV54AP (camera-model=): CMCapture's tables
  through the kernel's link to V54, AVGestalt has no entry (VirtualAudio builds no webcam subport)`.
- CMCapture still reads V54's tables: its folder for "ONEIOSV54AP" is `CMCapture.framework/ONEIOSV54`
  (`fcmss_createPropertyListForModelAndBundleIdentifier`: the bundle `com.apple.CMCapture`, the model's folder, then
  the plist; there is no `Default` folder on the image, `image apfs-ls` of `os.img`). Hosted 0088 makes
  `/private/var/oneios/addons/CMCapture/ONEIOSV54 -> V54` before launchd and shows that folder over
  `/System/Library/PrivateFrameworks/CMCapture.framework` read-only (0031's union mount, as 0056 and 0078). The name
  comes from the tree's `/product unique-model`, so the kernel follows `camera-model=`; a name whose folder is sealed
  (`V54AP`) or no `unique-model` (no camera): nothing is made or mounted. `oneios-cmcapture-model=0` turns it off,
  `=NAME` links another folder. Kernel line: `oneios-cmcapture-model: /private/var/oneios/addons/CMCapture over
  /System/Library/PrivateFrameworks/CMCapture.framework: ONEIOSV54 -> V54 (link made 0), stage 5, status 0`.
- `oneios-tool ioslog health` has an `audio` line: `started` (`Ending Deferred Initialization`), `webcam`, `failed
  at` and `failed` (the precondition's file:line and text, as names), `status` (`VA Init Status` not 0), `not ready`.
- Tested on the build laptop (2026-11-23, the C runtime on main): the loader's tests (196 checks), `runtime/host-tests.sh` (all nine parts;
  xnuhost 14,283 checks with `camera-model=` from `--set` and from the image set's `xnuhost.conf`, the bad names refused),
  `cargo test` of `oneios-ioslog` and `oneios-tool` (the `audio` kind on the hand-written lines of the v0.1.16 boot and a
  good start), `tests/phone/run.sh` and `tests/cycle/run.sh` (ALL OK), `runtime/build.sh` (`bin/xnuhost` sha256
  `dc4f7e17e2ce6b4f...`), the kernel with 0088 (`kernel.kc` sha256 `71d7db1449994d58...`, audit 0 failures, stubs 666
  good; `kernel/patches/oneios-hosted/README.md`, "0088"). Not run on the phone.
- The Rust port (branch rust-runtime, 2026-11-23): `cargo test -p xnuloader --test loader` (`machine_cameras_and_identity`:
  "ONEIOSV54AP" by default (it was "OneiOSAP" until 2026-12-10), `camera-model=V54AP` with its 6 bytes and another identity, back to the default identity;
  `machine_identity_tree`: an identity's own name kept, `camera-model=` over it). xnuhost's `camera-model=` setting
  feeds `Machine::unique_model` (`runtime/xnuhost/src/session/bridges.rs` `camera_identity`, with the camera-vm=
  part: `config::boot_args_hide_vmm_add`; the C's `config.c` and `main.c`); `cargo test -p xnuhost config::` (`image_set_settings`:
  `camera-model=` and `camera-vm=` from the image set's `xnuhost.conf`, the command line winning;
  `boot_argument_helpers`: every case of the C's owner-hide-vmm add and the camera-model names refused). Not run
  on the phone.

### The model name and CommCenter: `ONEIOSV54AP` (2026-12-10, host-read; not yet A/B booted)

**The fault (S25 Ultra, 24B156, v0.1.72, the default `OneiOSAP`, native cellular):** `CommCenter` logged `Node
baseband found`, then `stripLongPrefix: received string parameter with no suffix (non-numeric) characters`,
`TelephonyUtilParseHardwareModel: aborting because stripLongPrefix failed`, `Failed to set hardware model info
based on hardware model string '<private>'` and `Treating device as unknown Telephony product due error determining
hardware model info from MobileGestalt query`; then `No CommandDriver dylib was loaded!`, `unrecognized
machine/model` and `Initializing NoBBRadioModule`. The native radio never came up ([cellular.md](cellular.md)).

**Cause [F, read in 24B156's `libTelephonyUtilDynamic`]:** `TelephonyUtilParseHardwareModel` (with `stripLongPrefix`
inlined) reads the string **from the end**: every trailing non-digit goes into the suffix, then the digit run, then
exactly one more character, which must be a letter (`toupper`, stored as the prefix); everything before that letter
is dropped. It needs at least one digit (the "no suffix (non-numeric) characters" message means exactly that: no
numeric part), the digit run must not start the string, the value must be ASCII and at most 31 characters, and the
suffix decides the release type (`AP` = 2, `DEV` = 1, `SIM` = 3, `FPGA` = 4, `Mac` or anything else = 5). The
caller is `___TelephonyCapabilitiesGetHardwareModel_block_invoke`, which takes the string from a **MobileGestalt
query** (`CFStringGetCString(..., 32, kCFStringEncodingASCII)`), so on this guest the parsed value is
`/product unique-model`, the same answer the two camera tables look up. `OneiOSAP` has no digit; `V54AP` parses
(`V`, 54, `AP`, 2) but is in both camera tables and stops all audio.

**Fix:** the default is `ONEIOSV54AP`. CommCenter parses it to exactly what the working `V54AP` boot gave (`V`,
54, `AP`, 2), while the name the two tables look up is the upper-cased value less `AP`, `ONEIOSV54`, which is in
neither of their 41 rows; all upper case, so `FigCaptureGetModelSpecificName`'s `uppercaseString` is a no-op and
the folder hosted 0088 links (`CMCapture.framework/ONEIOSV54`) is the one CMCapture opens. It satisfies xnuhost's
rule (3 to 15 letters and digits ending in `AP`) and 0088's size and alphabet rules. **Not yet A/B booted:** a
tagged release must not carry this default before a phone boot compares `frame:`, `touch:` and `thermal:` lines
and the camera and audio behaviour. What a boot must show: the four `stripLongPrefix` /
`TelephonyUtilParseHardwareModel` / `Failed to set hardware model info` / `Treating device as unknown Telephony
product` lines gone, `Successfully set the hardware model info` in their place, xnuhost's `camera: unique-model
ONEIOSV54AP (camera-model=): CMCapture's tables through the kernel's link to V54, AVGestalt has no entry
(VirtualAudio builds no webcam subport)`, and the kernel's `oneios-cmcapture-model: ... ONEIOSV54 -> V54 (link
made 0), stage 5, status 0` without "is there already".

**What the camera loses with a name in no table, as far as the code shows [F, the same reading]:**
- AVFCapture's AVGestalt (the app side: `avgestalt_buildDataBase`) has no entry: every one of its per-model answers
  (bool, integer and float tables, hashed key names) takes its default, as before 9ae1f0c. The block sets a few
  keys itself after the lookup (one to false, the Continuity Camera key by platform); those do not depend on the name.
- CMCapture's own `CMCaptureGestalt` (`cmcapturegestalt_buildDataBase`, in cameracaptured) has the same 41-entry table
  and also finds no entry: its per-model answers take their defaults. [U] which of them (hashed names) the back stream,
  the photo path or the formats need: the v0.1.16 boot (V54AP, both tables answered) did not get as far as a frame.
- Functions that compare the name with other models (`BWDeviceModelIsV6x`, `BWDeviceModelIsV68`, ...) answer false for
  both names. The VM regexp alias (`FigCaptureResolveAliasedModelSpecificName`, `VM\d\d\d\d`) is for other names.
- Not lost: the per-model plists (`AVCaptureSession.plist`, `CameraSetup.plist`, the IQ tunings and module configs of
  `V54/`), all read through the link.
- VirtualAudio's own camera checks (`FigCaptureMicrophoneInterferenceMitigationIsSupported`) go by `MGGetProductType`
  and the platform, not by the name. [U] who reads `HWModelDescriptionForAudio` (the same answer): VirtualAudio calls
  no MobileGestalt model key, and a search of the shared cache for callers of its MobileGestalt function found none
  (the calls go through stubs, so not a proof).

The phone's proof (A/B with `camera-model=V54AP`): in iOS's log no `Creating subport config for webcam recording`
before `Ending Deferred Initialization`, `VA Init Status: 0`, a Speaker port, `Reconfiguring volume curve with dB
range {-64, 0}` (`ioslog health`: `audio ... started 1, webcam 0`); in xnuhost's log `oneios-audio: ... frames in` above
0 when a sound plays, `DroidVMAudio: speaker volume N of 128` at a key press, `ONEIOS HAPTIC: counters: ... StartIO`
above 0 after a haptic; the kernel's `oneios-cmcapture-model: ... stage 5, status 0`; and for the camera the back stream
still opens (`ONEIOS CAMERA: ... streams asked for`, the `camera#0` count on the `virtio: 60 s` line).

### The phone [F]

- Sensors (module files in
  [android_device_samsung_sm8650-common@48c66f6](https://github.com/samsung-sm8650/android_device_samsung_sm8650-common/blob/48c66f6543b31784fce4e7d23ea855897f18ce6e/proprietary-files.txt),
  slots 0, 1, 2, 3, 6, 12 in the DT, `qcom,cam-sensor*`, lines 15571-16040):

  | Slot | Module file | Sensor | Role [I from the slot names] | Bridge role |
  |---|---|---|---|---|
  | 0 | `com.samsung.sensormodule.0_lsi_s5khp2.bin` | Samsung S5KHP2 (200 MP) | rear wide | `wide` |
  | 1, 12 | `1_lsi_s5k3lu.bin`, `12_lsi_s5k3lu_full.bin` | Samsung S5K3LU (12 MP) | front | `front` |
  | 2 | `2_sony_imx564.bin` | Sony IMX564 (12 MP) | rear ultra-wide | `ultrawide` |
  | 3 | `3_sony_imx754_x3.bin` | Sony IMX754 (10 MP) | rear 3x | `tele3` |
  | 6 | `6_sony_imx854.bin` | Sony IMX854 (50 MP) | rear 5x | `tele5` |

- Services running in a session: the provider HAL `vendor.samsung.hardware.camera.provider`
  (`ICameraProvider/internal/0`), `media.camera` (cameraserver), and the vendor-facing
  `android.frameworks.cameraservice.service.ICameraService/default`.
- Cameras by cameraserver [F the phone, SM-S928B, Android 17 `CP2A.260605.016.S928BXXU6EZIF`, `camctl --backend
  ndk list` as root, 2026-11-11]. Every one has YUV sizes up to 1920x1080 and the frame rate ranges 15-15, 24-24,
  15-30, 30-30, 15-60, 60-60:

  | Id | Facing | Focal length (35 mm equivalent) | Sensor array | Turned | Kind | Bridge role |
  |---|---|---|---|---|---|---|
  | 0 | back | 6.30 mm (22) | 4080x3060 | 90 | logical multi-camera | `wide` |
  | 1 | front | 3.30 mm (25) | 4000x3000 | 270 | | `front` |
  | 2 | back | 2.20 mm (14) | 4000x3000 | 90 | | `ultrawide` |
  | 3 | front | 3.30 mm (30) | 3392x2544 | 270 | | `other` (not given to the guest) |

  The 3x and 5x telephotos are not cameras of their own: they are physical cameras behind logical camera 0. The
  bridge lists a logical camera's physical cameras after these and opens one as a physical stream of its logical
  camera. [U] their ids, and whether the HAL gives such a stream alone (else: camera 0 with a zoom ratio).
- [U] which ids the provider HAL lists (expected: every sensor and Samsung's hidden ones). Roles are given by
  facing and 35 mm equivalent focal length (below 18 mm ultra-wide, below 45 wide, below 90 3x, else 5x).

### The first phone run (2026-11-11)

`camctl --backend ndk --camera wide --frames 90 capture`, root through KernelSU, One UI running, runtime 0.1.1:
camera 0 opened, the 1280x720 30 fps session was made, the repeating request was accepted, and `no frame arrived`,
with no error.

- **Cause [F AOSP `android17-release`; I that it is the only one]: no binder threads.** cameraserver delivers
  everything by binder calls into the client: the callbacks, and the pictures (the `AImageReader`'s buffer queue is
  in the client; cameraserver's request thread calls its `dequeueBuffer`). An app has binder threads from zygote; a
  plain executable has none and the NDK camera and media libraries start none. The calls made while the client is
  itself inside a call (open, configure) are served on the calling thread, so those succeed; then cameraserver's
  first `dequeueBuffer` waits for ever, and the error callback could not arrive either.
- **Not the cause [F the same sources]:** uid state (uids below 10000 are always active; an idle uid is
  disconnected with an error, not starved), app-ops (none for a native client below uid 10000), the privacy switch
  and device policy (they refuse the open). The reader's format (YUV_420_888), its CPU-read usage and the
  `TEMPLATE_PREVIEW` request with the reader's window as its target were already right.
- **Fix:** both back ends start the binder thread pool (4 threads, ordinary priority) before anything else; the
  NDK back end prints every session, device and capture callback and every status by name, and at the stop a
  `stopped at:` line that names the stage when no picture came (`camctl -v`, `-vv`). Not yet run on the phone.
- **If it still gives no frame:** the HAL back end (`--backend hal`) becomes the route with One UI running too.

### The path

| Part | Where | State |
|---|---|---|
| Helper process `bin/oneios-camera`: opens a camera, NV12 frames with the sensor's time into a memfd ring | `runtime/bridges/camera` | built for Android; 131 host checks with a test picture; on the phone: the list and the open work, no frame yet (above) |
| xnuhost: the helper's socket and ring, the `oneios,camera` virtio device (`/arm-io/camera`, `DeviceKind::Camera`) | `runtime/bridges/camera` (the crate `onecamera`, linked statically), `runtime/xnuhost/src/session/bridges.rs` | linked into xnuhost; the device tested on xnuhost's transport against a guest of plain memory |
| Kernel: the transport and `/dev/oneios-camera` (the `NCFRAME1` layout of iOSPlus10's and HakiOS's node, NV12); `AppleH9CamIn` and its user client (the same session) | `drivers/camera` | compiles with the kernel's records, in the `HOSTED_OUT=cam` kernel; 37 host checks of the pure parts; on the phone (2026-11-12) the transport came up with 3 cameras; the service not run |
| Kernel: the plug-in's folder over `/System/Library/MediaCapture` | `kernel/patches/oneios-hosted/0056-camera-plugin-mount.patch` | on the phone (2026-11-22): mounted, `stage 5, status 0` |
| Plug-in `H9ISP.mediacapture`: `H9ISPCaptureDeviceCreate`, a FigCaptureDevice with the back and front streams, formats from the device's own `AVCaptureSession.plist`, frames scaled into the graph's pools | `userland/camera` | built with Xcode (arm64e, `macho-check.py` PASS); on the Mac macOS's own `BWFigCaptureDeviceVendor` makes a device with it and a frame reaches an output's handler (35 checks); in iOS (the phone, 2026-11-22): cameracaptured loads it and it makes the device with both streams, then CMCapture made no source (no model name, fixed above); 2026-11-23: the back stream dropped in a VM and the front port wrong (fixed above, not run); placed in the seed by the image hook (a new seed) |

- **Route on the host** [F AOSP android15-release for the reason, I for Samsung's build]: the provider HAL directly
  when system_server is gone, Camera2 NDK through cameraserver while One UI runs (`auto`). cameraserver refuses every
  client outside its own process without system_server: its camera-permission check asks the `permission_checker`
  service, waits 10 s for it and denies (uid 0 too). The uid-state and app-op checks would pass. The HAL needs
  nothing of system_server. Both back ends are in the helper and in `camctl`.
- **No ISP in the guest**: the HAL's pictures are finished. Exposure, focus and gain commands of a raw-sensor reader
  are accepted and ignored.
- **A frame**: NV12, at most 1920x1080, 4:2:0 BT.601 full range (iOS's `420f`), a sequence number that rises by one
  per frame the camera made, the sensor's time, the camera's role and how it is turned. Copies: gralloc buffer ->
  ring (conversion), ring -> guest buffer, guest buffer -> reader (read()), reader -> IOSurface.
- **What iOS needs** [F the 24A446 cache for the loader; F iOSPlus10 `docs/laurel_sprout/camera.md` section 3 for the
  rest]: Apple's ISP firmware protocol cannot be served by another camera, so the IOKit side is only a name:
  `AppleH9CamIn`, which CMCapture's probe matches and for which it loads `H9ISP.mediacapture` from
  `/System/Library/MediaCapture` (on iOS 16 HakiOS had to replace `+[BWFigCaptureDeviceVendor
  sharedCaptureDeviceVendor]` instead; iOS 27 takes the create function from the plug-in it loads). The plug-in's
  FigCaptureDevice hands CVPixelBuffers to the capture graph. The app needs, in order: the capture servers running,
  a FigCaptureDevice with a steady preview stream, a still from the same stream, and only then the Camera icon's
  device tree nodes (`/arm-io/isp` `camera-rear`, `camera-front`; `/product/camera`): with the nodes and no frame
  path the launch hangs [F iOSPlus10, iOS 16]. On 27 the nodes are added now (below): the source list itself needs
  `unique-model`, and without the nodes nothing can open the Camera app to test the stream.

### The camera nodes (2026-11-22)

The loader (`runtime/loader/src/machine.rs`, `Machine::cameras`) adds them only with the `oneios,camera` device and
only for the roles the helper lists; xnuhost waits for the list before the tree (at most 3 s; 170 ms on the phone).
Values are the iPhone18,2's (`out/kernel-inputs/24A446/devicetree.bin`, `xnuloader-inspect adt`):

| Node, property | Value | Given when | MobileGestalt answer (24A446, read in libMobileGestalt) |
|---|---|---|---|
| `/arm-io/isp` `camera-rear` | u32 1 | a back camera is listed (wide, ultra-wide or a telephoto) | `rear-facing-camera`; `still-camera` (Camera.app's `SBAppTags`) |
| `/arm-io/isp` `camera-front` | u32 1 | the front camera is listed | `front-facing-camera`; `still-camera` |
| `/product/camera` | empty node | either | `video-camera` (presence) |
| `/product` `unique-model` | "ONEIOSV54AP" since 2026-12-10 (`camera-model=`; "V54AP" 2026-11-22 to 2026-11-23, "OneiOSAP" 2026-11-23 to 2026-12-10) | either; `camera-model=` wins over an identity tree's own | `HWModelDescriptionForCamera`: CMCapture's model folder `ONEIOSV54`, hosted 0088's link to `V54` (the model name stopped all audio, above; the 24B156 CommCenter parse, "The model name and CommCenter") |

Left out on purpose: `/arm-io/isp`'s other properties (`compatible "isp,isp-generic-ex|isp,s5l8960x"`, `reg`, the
exclave services: no driver may match the node); `/product/camera`'s feature flags (the iPhone's has about 80: `flash`,
`live-photo-capture`, `rear-cam-superwide-capability`, `rear-cam-telephoto-capability`, slow motion, 4K, portrait,
...), because the plug-in gives two streams of at most 1920x1080 and no torch: a flag the plug-in cannot honour would
make the Camera app offer a mode with no device behind it. The ultra-wide and the telephotos get their flags with
their streams. The S24 Ultra defaults are unchanged (the nodes follow the camera device, which follows the helper).
Host test: `runtime/loader/tests/loader.rs` `machine_cameras_and_identity` (no nodes without the device; both, rear only, front only with an
identity; the identity's own `unique-model` kept unless `camera-model=` names one; `camera-model=V54AP` and its other identity; the identity hash).

### The stream that never started (fix/s24-fps-heat-camera, 2026-11-25; built, not on the phone)

In the gpumem session of 2026-11-24 (`docs/s24-fps-heat-camera.md`) the Camera app opened and the preview stayed
black: `camera#0 q0` moved only at the device's creation, so the graph never called the stream's Start. Its Metal
compute pipelines failed meanwhile, `oneios-gpu-text: cameracaptured[62] problem compute pipeline ...:
Compile(Budget(Time))` (the noise-reduction kernels, `kMotionThreshold`, `kIIRUpdateCoefficient`): metal2vulkan's 20 s
compile deadline on a phone with every core at its top clock. What changed:

- The compile deadline of every Metal client but backboardd is 120 s (`oneios-compile-s`, docs/gpu.md 2.5b).
- The stream posts StreamStarting and StreamStarted around a Start and StreamStopping and StreamStopped around a Stop
  (CoreMedia's notification center, the stream as the object), as H10ISP's does; ported from Jesvi-iOS
  `userland/src/camera_device.c` `post()` (a13e406, MIT), where BWFigVideoCaptureDevice waited for StreamStopped and
  every stop otherwise timed out. Switch `oneios-camera-notify=0`.
- A crash of cameracaptured in the Metal plug-in's reflection (`nmb_compute_pipeline_reflection`, SIGSEGV at 0): a
  compute pipeline rebuilt with its unset function constants zero freed its function before the reflection read it
  (CCPortrait's kernels in cameracaptured's precompilation, every boot on Droid-VM). Ported from Droid-VM/NativeMetal
  3c46b5e (MIT) as a frontend edit (docs/gpu.md "What the camera needs"); no switch (a crash fix). Proof: no
  cameracaptured crash report naming `nmb_compute_pipeline_reflection`, no `oneios-kill` exit of cameracaptured with the
  Camera app open.
- Checked, no change needed: the names the plug-in takes (`VideoOutputConfigurations`, `VideoOutputsEnabled`,
  `VideoOutputHandlers`, `PixelBufferHandler`, `BufferPool`, the outputs `PrimaryScaler`, `SecondaryScaler`,
  `StillImage`) are in 24A446's CMCaptureCore as they were in iOS 16 (`oneios-tool sym cstr`); iOS 27 adds outputs
  (`IntermediateTap`, `FrontEndPyramidScale0`, `StillImageRaw`, ...), which the plug-in names once as `stream: an output
  not here:`.

Proof lines (`phone pull-log`, iOS's log, with the Camera app open): no `Compile(Budget(Time))` for cameracaptured;
`ONEIOS CAMERA: ios: cameracaptured[N]: stream: posted StreamStarting`, `stream Back Camera: the graph starts the
stream (format N)`, `stream: posted StreamStarted`, `stream Back Camera: the first frame: ...`, `Back Camera
PrimaryScaler: the first picture given ...`; xnuhost's `virtio: 60 s` with `camera#0 q0 +N` while the app is open.

### Black screen + 226%/154% CPU recovery spin on S24 Ultra takeover (2026-12-03; built and host-tested, not yet booted)

In `out/session-logs/2026-12-02/s24u-batch6-120hz/ioslog/ioslog.txt` and `out/session-logs/2026-12-03/s24u-batch11-all/xnuhost-camera.log`
(`session-mode=takeover`, iOS 27.2.1 `24B156`), `oneios-camera` connected directly to Samsung's vendor AIDL provider
(`android.hardware.camera.provider.ICameraProvider/internal/0`, `hal: 5 cameras` -> `the helper has 3 cameras`), and
`Camera.app` built a 3-connection graph, but the viewfinder stayed black while `cameracaptured` spun at ~226% CPU,
`Camera` at ~154% CPU, and `logd` at ~56% CPU, and `oneios-camera` never received `OC_CMD_START`.

- **Root cause #1 (iOS capture plug-in, proven by batch6 ioslog):** `BWFigVideoCaptureStream` init (`BWFigVideoCaptureStream.m:647`)
  calls `FigMotionGetGravityFactor` (`FigMotionProcessingUtilities.c:301`) -> `GetFocalLengthParametersFromArrayUsingModuleInfo`
  (`FigMotionProcessingUtilities.c:1893`), which asserts `lensIDcf && actuatorIDcf && integratorIDcf` (`err=-12783`) on
  the stream's `ModuleInfo` dictionary. `userland/camera/OneiOSCaptureDevice.c` returned only `sensorID` in `ModuleInfo`,
  aborting `FigCaptureSourceActivate` (`err=-12783`) before `stream_start()` and driving `CAMCaptureEngine` into an
  infinite ~30 ms session-recovery retry loop.
  **Fix:** `OneiOSCaptureDevice.c` now populates `ModuleLensID`, `ModuleActuatorID`, `ModuleIntegratorID`, `ModuleFocusID`,
  and `ModuleIRFilterID` (`0`) in `ModuleInfo` (allowing `FigMotionGetGravityFactor` to fall back to the default
  `FocalLengthCharacterization` entry) and lists `ModelID`, `LocalizedName`, and `Manufacturer` in `SupportedPropertiesDictionary`.
- **Root cause #2 (host HAL backend, audited for first `OC_CMD_START` on S24 Ultra AIDL v2):**
  1. `runtime/bridges/camera/meta.rs` treated any presence of `ANDROID_INFO_SUPPORTED_BUFFER_MANAGEMENT_VERSION` (`0x150002`)
     as camera-wide HAL buffer management, even for `SESSION_CONFIGURABLE` (`1`, AIDL v2+), where `HalStream.enableHalBufferManager`
     decides per stream. **Fix:** only `HIDL_DEVICE_3_5` (`0`) sets `CamInfo::hal_buffers = true`.
  2. `runtime/bridges/camera/backend_hal/ffi.rs` passed `HalStream.overrideFormat` directly to `AHardwareBuffer_allocate`
     (failing if `0` or a vendor override format) and silently dropped frames on `AHardwareBuffer_lockPlanes` or plane
     stride mismatches. **Fix:** `resolve_alloc_format()` defaults `<= 0` to `YCbCr_420_888`, `AHardwareBuffer_allocate`
     falls back to `YCbCr_420_888` / `CAMERA_OUTPUT | CPU_READ_OFTEN` with diagnostic error logging, and `buffer_done`
     logs `AHardwareBuffer_lockPlanes`/plane failures once per stream.

Proof lines on next phone boot (`session-mode=takeover`):
- iOS log: no `lensIDcf && actuatorIDcf && integratorIDcf` / `err=-12783` recovery loop; `ONEIOS CAMERA: ios: ... stream ...: the graph starts the stream`, `stream: posted StreamStarted`, `the first frame:`, `PrimaryScaler: the first picture given`.
- `xnuhost.log`: `oneios-camera: hal: camera 0 (wide) ...` (or front `1`), `camera: on: WxH at N fps`, and `cameracaptured`/`Camera` CPU drops from 226%/154% spin to steady streaming.

### Batch 12 `cameracaptured` crashes (`Unknown pixel format ()`, `-12780`) + Flashlight/Torch (2026-12-03; built and host-tested, not yet booted)

In Batch 12 (`out/session-logs/2026-12-03/s24u-batch12-all/ioslog/ioslog.txt`, `session-mode=takeover`, iOS 27.2.1
`24B156`), the `ModuleInfo` fix eliminated the 1,806 `err=-12783` assertions, advancing graph build into
`BWMultiStreamCameraSourceNode`, where two remaining plug-in gaps blocked the live viewfinder and caused 2 of the 3
`cameracaptured` corpses (the 3rd corpse, `cameracaptured[418]`, was an `InactiveHard 150 MB` jetsam kill during
background `ShaderPreloader` + Metal shader compilation):

- **Root cause #1 (2x SIGABRT crashes in `cameracaptured[61]` & `[413]`):** Switching to Video mode (format 27) threw
  `NSInternalInconsistencyException: 'Unknown pixel format ()'` in `_FigCapturePixelFormatBytesPerPixel(0)` <-
  `-[BWMultiStreamCameraSourceNode _bytesPerOutputBufferForOutputConfiguration:outputID:]` <-
  `-[BWMultiStreamCameraSourceNode _preferIntermediateTapOverSecondaryScalerForPreviewOutputBasedOnBandwidth]`.
  `OneiOSCaptureDevice.c` omitted `"IntermediateTap"` from `SupportedOutputs`, so `_supportedPixelFormatsForOutputID:`
  returned empty and `_FigCapturePixelFormatWithLeastAverageBandwidth` returned `0`.
  **Fix:** `OneiOSCaptureDevice.c` now publishes `"IntermediateTap"` and `"StillImageIntermediateTap"` in
  `SupportedOutputs`, and adds `"IntermediateTap"` to the plug-in's active rendered outputs (`OUTPUTS = 4`).
- **Root cause #2 (Photo-mode `-12780` graph teardown loop):** `BWMultiStreamCameraSourceNode` asserted
  `metadataOutputCapabilities[semanticMaskType]` (`BWMultiStreamCameraSourceNode.m:5351`), then
  `ltmThumbnailConfiguration` (`BWMultiStreamCameraSourceNode.m:8677`), then failed with `err=-12780`
  (`BWMultiStreamCameraSourceNode.m:1781`) because `SupportedOutputs` lacked `"Metadata"` (`LTMThumbnail`,
  `PreLTMThumbnail`, `PostColorProcessingThumbnail`, and semantic mask capabilities) AND `stream_set_property` /
  `stream_copy_property` dropped `"Metadata"` from `VideoOutputConfigurations` instead of preserving and returning its
  feature configurations (`Width`, `Height`, `PixelFormat`, alignment).
  **Fix:** `OneiOSCaptureDevice.c` now populates `SupportedOutputs["Metadata"]` (`LTMThumbnail` with
  `PostLTMThumbnailSupported=true` & `MaxOutputDimensions`, `PreLTMThumbnail`, `PostColorProcessingThumbnail`, and
  `'L008'` semantic mask capabilities), preserves and merges all extra keys in `VideoOutputConfigurations` and
  `VideoOutputsEnabled` (with H16ISP-compatible default `Width`/`Height`/`PixelFormat`/alignment on readback), and
  exposes `FaceDetectionConfiguration` and `SupportedISPProcessionSessionTypes` to clear noisy `-12787` errors.
- **Flashlight / Torch end-to-end (`userland/camera/` + `runtime/bridges/camera/`):**
  - `OneiOSCaptureDevice.c` now stores and serves `TorchLevel`, `TorchActive`, `TorchBeamWidth`,
    `LowCurrentTorchEnabled`, `HighCurrentTorchEnabled`, and `FlashMode`, and forwards `TorchLevel` (`0.0..1.0` ->
    `0..1000` milli-units) via `oneios_camera_reader_set_torch()` (`ONEIOS_CAMERA_TORCH = 7`) both while streaming (on
    the worker's open reader) and standalone (transient reader for Control Center `FigFlashlightLocal`), turning torch
    OFF cleanly on `stream_finalize`.
  - `runtime/bridges/camera/` (`proto.rs`, `msg.rs`, `meta.rs`, `core.rs`, `link.rs`, `helper.rs`, `virtio_camera.rs`,
    `backend_hal.rs`, `backend_hal/ffi.rs`, `backend_ndk.rs`, `camctl.rs`) adds `OC_CMD_TORCH = 4` / `Kind::Torch = 7`,
    reads `ANDROID_FLASH_INFO_AVAILABLE` (`0x50000`) & `ANDROID_FLASH_INFO_STRENGTH_MAXIMUM_LEVEL` (`0x50002`), drives
    Samsung S24 Ultra's AIDL v2 `ICameraDevice::turnOnTorchWithStrengthLevel` (method 7) / `setTorchMode` (method 6)
    when idle, patches `ANDROID_FLASH_MODE` (`0x40002`) in capture requests while streaming, falls back to Qualcomm
    `pm8350c-flash-led` (`/sys/class/leds/led:torch_0/brightness`) or `/sys/class/camera/flash/rear_flash`, guarantees
    torch OFF on `HalBackend`/`NdkBackend`/`Core` drop, helper exit, and virtio reset, and adds `camctl torch off|1..100`.
  - **Remaining kernel/loader wiring needed for Control Center Flashlight UI:** `FlashlightModule.bundle` and
    `+[AVFlashlight hasFlashlight]` require MobileGestalt `"camera-flash"` (DeviceTree `/product/camera` `flash = <1>`
    in `runtime/loader/src/machine.rs`), and the kernel driver `drivers/camera/` needs a ~15-line pass-through from
    `ONEIOS_CAMERA_TORCH` (`7`) to `OC_CMD_TORCH` (`4`).

Proof lines on Batch 13 phone boot (`session-mode=takeover`):
- iOS log: zero `Unknown pixel format ()` crashes, zero `metadataOutputCapabilities[semanticMaskType]` /
  `ltmThumbnailConfiguration` / `BWMultiStreamCameraSourceNode.m:1781 err=-12780` errors, and live
  `stream ...: the graph starts the stream` -> `the first frame:` -> `the first picture given`.
- Host / `camctl`: `camctl --backend hal list` shows `flash(1..5)` on camera 0 (`wide`); `camctl --backend hal torch 50`
  logs `hal: camera 0 torch 500/1000 (strength ...)` and turns off cleanly on exit.

### The last graph-build gap: the FrontVirtualWide node's `Depth` output (2026-12-03/04; built + host-tested, not yet phone-booted)

Despite Batch 13, the overnight boot of 2026-12-04 (logs pulled to `out/session-logs/2026-12-03-live-camera/`,
runtime 0.1.57, iOS 27.2.1 `24B156`) still shows **no camera ever starting**: 108 graph builds
(`captureSession_StartRunning`), every one `Idle -> Starting Running -> Idle`, zero sessions reaching Running.

- **Evidence trail (ioslog.txt):** after the fixed `metadataOutputCapabilities[semanticMaskType]` /
  `ltmThumbnailConfiguration` asserts (`:5351`/`:8677`), the multi-stream node requests the front virtual's outputs and
  our plug-in refuses two of them:

      ONEIOS CAMERA: ios: cameracaptured[61]: stream: set VideoOutputHandlers = {...}
      ONEIOS CAMERA: ios: cameracaptured[61]: stream: an output not here: Depth
      ONEIOS CAMERA: ios: cameracaptured[61]: stream: an output not here: StillImageIntermediateTap
      ONEIOS CAMERA: ios: cameracaptured[61]: stream: set VideoOutputConfigurations = { Metadata = { LTMThumbnailConfiguration = ...

  then `BWMultiStreamCameraSourceNode` fails `Fig assert: "err == 0 "` at bail
  (**`BWMultiStreamCameraSourceNode.m:1777`** on 24B156, `:1781` on 24A446) with `err=-12780`, cascading through
  `FigCaptureCameraSourcePipeline.m:4635/6049/582` into `captureSession_commitInflightConfiguration: error (-12780)`
  and `resetSessionRunningStateOnFatalError: Error (-12780) is fatal`. All 108 fatal builds are
  `FigCaptureSourceDeactivate: <... FrontVirtualWide Camera ...>`, `csp_configureMultiStreamCameraNode: FrontSuperWide`
  — the back camera is never even tried, because the session's recovery restarts the same configuration forever.
- **Root cause:** every `FrontVirtualWide` graph (the only source Camera.app configures) wires a **Depth** output
  (`VideoOutputHandlers` set with a `PixelBufferHandler`, then `VideoOutputConfigurations`). Our plug-in advertised six
  outputs in `SupportedOutputs` but no `Depth`, dropped handler dictionaries of any non-rendered output, and read back
  configurations/enabled maps that had never heard of `Depth` — the negotiation fails and CMCapture tears the graph
  down as fatal, which the Camera app then retries, forever.
- **Fix (`userland/camera/OneiOSCaptureDevice.c`):** `Depth` is published in `SupportedOutputs`
  (FES-sized, `'420f'`); the set path now keeps the graphs' `PixelBufferHandler` blocks of the passive outputs
  (`Depth`, `StillImageIntermediateTap`, `Metadata`) in `extra_handlers` instead of dropping them; and at stream create
  the `VideoOutputConfigurations`/`VideoOutputsEnabled` read-back seeds the passive outputs as known, disabled entries
  with default configurations sized from the stream's largest format. The passive outputs carry no frames of ours
  (mirroring `Metadata`), which is what negotiation requires; a wrong synthesized depth map would be worse than none.
- **What a passing phone boot shows:** iOS log has no `BWMultiStreamCameraSourceNode.m:1777/1781` / no
  `resetSessionRunningStateOnFatalError: Error (-12780)`; `transitionToSessionStatus` shows
  `Idle -> Starting Running -> Running` at least once after Camera opens; `xnuhost.log` gains the usual
  `ONEIOS CAMERA: ios: ... stream ...: the graph starts the stream` and `the first frame:` lines. Plugin CDHash of the
  build: `e3bc9399a80f4c8b415acc45966e88149c2d767e` (`out/userland/camera-fix/`, staged with
  `oneios-tool phone addon out/userland/camera-fix/H9ISP.gpuaddon`).
- **Host tests:** `userland/camera/tests/host.sh` (reader 28 checks, formats/scalers/pool 126 checks, 0 failed; the Mac
  device test skipped on Linux); `userland/camera/build.sh` compiles the plug-in with `-Werror` (iOS 27 SDK, arm64e).

### Boot12 black viewfinder + 160% CPU spin (`BWMultiStreamCameraSourceNode.m:1781` `-12780` & `FigMotionProcessingUtilities.c:1860` `-12783`, 2026-12-06; built + host-tested, not yet phone-booted)

On S24 Ultra boot12 (`out/boot12-pulled-ioslog/ioslog.txt`, `out/boot12-camera-xnuhost.log`, iOS 27.2.1 `24B156`,
`H9ISP.mediacapture` CDHash `be0ddf8b...` which already included the `Depth` and `ModuleInfo`/`FocalLengthCharacterization`
commits), opening Camera.app still showed a black viewfinder on both cameras while `cameracaptured[62]` spun at 155–161%
CPU and `Camera[427]` at 51–56% CPU.

- **Evidence (boot12 `ioslog.txt`, `09:12:13.941`–`09:12:49.143`):** every graph build resolved `format 34`, accepted
  `VideoOutputHandlers` and `VideoOutputConfigurations` (`Metadata` `LTMThumbnailConfiguration`), and immediately died
  with two distinct failures before `stream_start()` was ever reached:
  1. **Fatal `-12780` at `BWMultiStreamCameraSourceNode.m:1781` (verified in 24B156 `CMCapture` via `oneios-tool sym`):**
     `-[BWMultiStreamCameraSourceNode configure:]` (`0x1b063dbac`) calls `_updateOutputRequirements` (`0x1b06456f4`) and
     bails at line `1781` (`0x1b063dd18`) when it returns `-12780`. Inside `_updateOutputRequirements`,
     `_updateOutputIDMappingsForOnDemandStills` (`0x1b064b604`) sees `sensorRawStillImageOutputEnabled = YES` (Camera.app
     Photo mode on V54, both Back and Front) and assigns `kFigCaptureStreamVideoOutputID_StillImageRaw` (`"StillImageRaw"`).
     At `0x1b06459ec..0x1b0645ac4`, `_updateOutputRequirements` checks
     `[[format[@"SupportedOutputs"] allKeys] containsObject:@"StillImageRaw"]` for every active/nondisruptive format and
     branches directly to `0x1b06462f8` (`mov w20, #-12780`) with no inner `Fig assert` when `"StillImageRaw"` is absent.
     Immediately after that check passes, `_supportedPixelFormatsForOutputID:` (`0x1b064fc64..0x1b064fd34`) calls
     `-[BWFigVideoCaptureDevice sensorRawPixelFormat]` (`0x1b0651ae4`), which queries
     `SensorRawOutputBufferPoolRequirements` (`0x1b0651c38`) and verifies all 6 CoreVideo keys
     (`MinimumBufferCount`, `Width`, `Height`, `BytesPerRowAlignment`, `PlaneAlignment`, `PixelFormatType`) before matching
     the pixel format against `SupportedOutputs[@"StillImageRaw"][@"SupportedPixelFormats"]`.
  2. **Non-fatal `-12783` at `FigMotionProcessingUtilities.c:1860`:** `_FigMotionGetCameraCharacterizationData`
     (`0x1b063e0d8..0x1b063e184`) checks `ModuleInfo[ModuleFocusID] != 0 && ModuleInfo[ModuleActuatorID] != 0` to choose
     the AF path `_GetFocalLengthParametersFromArrayUsingModuleInfo` (`0x1b061491c`, which reads V54 `CameraSetup.plist`'s
     `LensCoefficients`/`GravityFactor` table and falls back cleanly to entry `[0]`). Because `OneiOSCaptureDevice.c` left
     `ModuleFocusID = 0`, it always fell through to the legacy fixed-focus `_GetFocalLengthParametersFromArrayUsingModuleLensID`
     (`0x1b0a09960`) and asserted at line `1860` (`err=-12783`).
- **Fix (`userland/camera/OneiOSCaptureDevice.c`):**
  - Advertise `"StillImageRaw"`, `"Raw"`, and `"StillImageQuadra"` in `SupportedOutputs` for every stream format (both
    Back and Front) with Bayer raw pixel formats (`'bgg4'`, `'rgg4'`, `'gbr4'`, `'grb4'`, `'bgp2'`, `'bp16'`, `'420f'`,
    `'420v'`, deliberately omitting `'btp2'` ProRes RAW), plus `"HueMap"` (`'L008'` + YUV/BGRA), `"FrontEndPyramidScale0"`,
    `"FrontEndPyramidScale1"`, and `"SecureSurfaces"`, and set `"SensorRawPixelFormat"` = `'bgg4'` on each format dict.
  - Add `"SensorRawOutputBufferPoolRequirements"` (returning all 6 required CoreVideo keys sized from the active format
    with `'bgg4'` + empty `IOSurfaceProperties`) and read/write support for `"SensorRawOutputBufferPool"`,
    `"SensorRawOutputBufferPools"`, `"SensorRawOutputRetainedBufferCount"`, `"SensorRawOutputRetainedBufferCounts"`, and
    `"MaximumFrameRateForSensorRawOutputBufferPoolRequirements"` to `stream_props` and `stream_copy_property`/`stream_set_property`.
  - Keep all passive outputs (`StillImageRaw`, `Raw`, `StillImageQuadra`, `HueMap`, `FrontEndPyramidScale0/1`,
    `SecureSurfaces`, `Depth`, `StillImageIntermediateTap`, `Metadata`) in `passive_output()`, retain full passive handler
    dictionaries in `extra_handlers`, and seed them disabled-by-default in `extra_configs`/`extra_enabled`.
  - Set `ModuleFocusID = 1` in `ModuleInfo` so `_FigMotionGetCameraCharacterizationData` takes the AF characterization path.
  - Truncate long `CFCopyDescription` values safely via `CFStringGetBytes` in `say_once` so `VideoOutputHandlers` logs its
    keys instead of blank.
- **Build & live S24 Ultra boot13 verification (`out/boot13-camera-ioslog.log`):** `332855f9...` **completely
  eliminated** both `FigMotionProcessingUtilities.c:1860` (`err=-12783`) and `BWMultiStreamCameraSourceNode.m:1781`
  (`err=-12780`) on both Back (`format 19`) and Front (`format 34`) streams.

### Boot13 `BWSmartStyleLearningNode` ANE failure (`preparationStatus=-31701` / `err=-12786`, 2026-12-06; built + host-tested, not yet phone-booted)

On S24 Ultra boot13 (`out/boot13-camera-ioslog.log`, iOS 27.2.1 `24B156`, `H9ISP.mediacapture` CDHash `332855f9...`),
both Back (`format 19`) and Front (`format 34`) streams passed `BWMultiStreamCameraSourceNode` cleanly and hit the
single remaining graph-build blocker (188/188 failures):

- **Evidence (boot13 `out/boot13-camera-ioslog.log`, lines 30720, 107406–107408, 171645–171673):**
  1. **Fatal `-12786` at `FigCaptureCameraSourcePipeline.m:8833` (`BWSmartStyleLearningNode.m:476`, `err=-12780`,
     `preparationStatus=-31701`):** V54's sealed `AVCaptureSession.plist` declares `SmartStyleRenderingVersion = 1` and
     `SmartStyleRenderingSupported = true` (copied straight into source format dicts by
     `_csu_createSourceFormatDictFromDeviceFormat` with no `FigCaptureStream`/`FigCaptureDevice` property gate).
     `_captureSession_buildGraphWithConfiguration` (`0x1b05f8b68`) passes `[parsedConfig smartStyleRenderingEnabled]` to
     `_captureSession_createCameraSourcePipelineConfigurationFromParsedConfiguration` (`0x1b06253f0..0x1b06255b0`), which
     sets `config->smartStyleLearningEnabled = YES` (`[config, #332] = 1`). `FigCaptureCameraSourcePipeline`
     (`0x1b065cb4c`, `0x1b0b7d008`) then builds `BWSmartStyleLearningNode` (`0x1b066060c`), whose
     `_initVMRefinerInference` tries to add `BWInferenceTypeVMRefiner` to `BWInferenceEngine` and fails with
     `preparationStatus=-31701` because S24 Ultra has no Apple Neural Engine (`ANEServicesDeviceOpen failed: 0x8` at
     `cameracaptured[62]` startup).
  2. **Non-fatal `-12787` at `BWFigVideoCaptureDevice.m:8658` / `8523` (97 Front + 91 Back = 188/188):**
     `-[BWFigVideoCaptureDevice _copySensorRawBufferPoolRequirements:]` (`0x1b0651c30..0x1b0651cf8`) queries
     `ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements` on single-stream `BWFigCaptureStream`
     and validates the same 6 CoreVideo keys as `SensorRawOutputBufferPoolRequirements`.
- **Fix (`userland/camera/OneiOSCamera.c`, `userland/camera/OneiOSCamera.h`, `userland/camera/OneiOSCaptureDevice.c`):**
  - Added `oneios_camera_disable_ane_smartstyle()` (run in `oneios_camera_load()` and idempotently in
    `H9ISPCaptureDeviceCreate()`, resolving `libobjc.A.dylib` via `dlsym` with arm64e `paciza`-signed IMPs; opt-out via
    `oneios-camera-smartstyle=1` in `kern.bootargs`) to return `0`/`NO` from CMCapture's ANE-gated SmartStyle and
    TextureStyle capability getters (`FigCaptureSourceCommonSettings.smartStyleRenderingVersion` /
    `textureStyleRenderingVersion`, `FigCaptureSourceVideoFormat.isSmartStyleRenderingSupported` /
    `isTextureStyleSupported`, and `FigCaptureSessionConfiguration` / `FigCaptureSessionParsedConfiguration`
    `smartStyleRenderingEnabled` / `smartStyleReversibilityEnabled` / `textureStyleEnabled`). This keeps
    `smartStyleLearningEnabled = NO` (`[config, #332] = 0`) and cleanly skips `BWSmartStyleLearningNode`,
    `BWSmartStyleApplyNode`, and PhotonicEngine SmartStyle renderers on both rear and front cameras while keeping
    Photo/Video preview and still capture working.
  - Advertised and answered `"ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements"` in `stream_props`
    and `stream_copy_property` using `raw_pool_requirements(s)`.
- **Build & host checks (2026-12-06, NOT yet phone-booted):** `oneios-tool build guest camera --build 24B156` built
  `out/guest-24B156/camera/H9ISP.mediacapture` (arm64e, 4096-byte pages, CDHash
  `9a085acf49b0104f9d4b18f371ffda5d8359eb98`), verified arm64e `paciza` IMP signing via `llvm-objdump`,
  `oneios-tool ios macho-check --sdk` PASS (141/141 undefined symbols bound), `userland/camera/tests/host.sh` PASS
  (28 reader + 126 formats/scalers/pool checks, 0 failed), and `.github/scripts/check-invariants.sh` PASS.
- **Boot14 proof lines:** iOS log shows `ONEIOS CAMERA: ios: cameracaptured[...]: smartstyle: disabled ANE-only
  SmartStyle/TextureStyle on no-ANE host (N/10 methods)`, no `ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements`
  `-12787` / `BWFigVideoCaptureDevice.m:8658`, no `BWSmartStyleLearningNode` `-31701` / `FigCaptureCameraSourcePipeline`
  `-12786`, no `Tearing down graph to recover`, `Idle -> Starting Running -> Running`, `the graph starts the stream`,
  `reading frames through AppleH9CamIn`, `the first frame:`, and `PrimaryScaler: the first picture given` with live
  rear and front viewfinder frames.

### Boot 15: the still-image graph's -16401 (SceneClassifierVersion, then format resolution; 2026-12-06)

- Boot 15b: every graph build failed -16401 (`BWGraph.m:1395`) after the stream refused `SceneClassifierVersion`
  (-12787). The stream now lists it (23899595); booted in Boot 15d: that failure is gone, the -16401 is not (116 times
  in one Camera session, viewfinder closed).
- Traced with `oneios-tool sym imm`/`stub`/`callers` (new, tools/oneios-tool/README.md) to `-[BWGraph
  commitConfigurationWithID:error:]` -> `_resolveFormats:` -> a `-[BWNodeConnection resolveCommonBufferFormat]` with no
  common format, which CMCapture does not log. The plug-in now wraps it (answers unchanged) and logs the connection's
  nodes and unmet requirements on a failure (`format: ...` lines; userland/camera/README.md "The graph's format
  resolution, named"). Boot 15e: the log itself crashed cameracaptured (mediaType is a FourCharCode; fixed), and the
  Cover Sheet camera failed -12780 on pocket detection (no CMSuppressionManager; now off where unavailable). Built
  (CDHash `5626e2f9`), booted in Boot 15f: `pocket: ... pocket detection off`, no -12780, no crash.
- Boot 15f, the camera page opened with `oneios-tool phone inject swipe 75 50 10 50` (the session ran `Idle -> Starting
  Running`): every build of the front camera's graph failed -16401 at the connection `FrontSuperWide Camera` ->
  `Still Image Coordinator`: the source's sensor raw is `bgg4`, the coordinator (a passthrough) feeds the
  BWCompressedShotBufferNode, which takes only `bxc8`/`bvc8` (Apple ISP's compressed regrouped Bayer). That node is
  built only for `responsiveShutterSupported` and `fastCapturePrioritizationEnabled`; the plug-in now answers
  `responsiveShutterSupported` NO on both still pipeline configurations (load line `shutter: ...`). Built (CDHash
  `a77ddd74`), staged as `out/boot15g-stage/kernel.kc.gpuaddon`, Boot 15g.
- Boot 15g: the gate loaded and -16401 stayed: the compressed shot buffer's input takes any format (passthrough), so
  it was not the node asking for `[bxc8, bvc8]`. The cause was the stream's `SensorRawPixelFormat` `bgg4`; a real
  iPhone18,2 ISP hands out `bvc8` (`H16ISP::getCVPixelFormat`, registered by CoreVideo). The capture device now
  reports `bvc8` (`PF_SENSOR_RAW`, `OneiOSCaptureDevice.c`), the format hook names the downstream nodes of a
  passthrough (`format: downstream D ...`). Host tests pass; staged as `out/boot15h-stage/kernel.kc.gpuaddon`, Boot 15h.

### Missing, unknown

- **The first session with the sensor IDs, the resolved formats and the two Metal fixes** (the phone check:
  `userland/camera/README.md`, "What the next session's logs must show"): whether the graph builds and starts the
  stream, whether cameracaptured still crashes (boot with `sheng-exc-name=newfs_apfs,cameracaptured`: the kernel then
  logs its exceptions' pc, lr, far and return addresses for `oneios-tool sym`), and which
  properties it asks for that are not answered (`WhiteBalanceGain` was asked and is not listed).
- [U] on the phone: the capture again with the fix, the telephotos, the diagnostic run if no frame arrives
  (`runtime/bridges/camera/README.md`, "On the phone" and "When no frame arrives"), and "In a
  session" (the HAL back end with system_server stopped; whether Samsung's HAL takes a plain YCbCr_420_888 stream
  from a client that is not cameraserver; what a killed helper leaves in the provider).
- oneos: if a killed helper leaves the camera "in use" in the provider, the provider's init service has to be
  restarted at the return; its name is not known yet (`getprop | grep -i 'init.svc.*camera'` on the phone).
- Stills above 1920x1080, exposure/focus/zoom/flash from iOS, two cameras at once: not done.

## V54 native camera routing on the Galaxy S24 Ultra

On 2026-12-16, the SM-S928B running native iOS 27.3 saved a JPEG through
each of the five HAL routes. See the [per-lens results](port-handoff/rear-hal.md)
for input sizes, EXIF, zoom controls and validation limits. The full-width
front mode saved 4000×3000. The other phones have host coverage only.

`oneios-tool phone camera-modes` on this phone showed one aperture per lens,
AF modes 0 through 4 and no sensor pixel mode request key. The largest
advertised YUV and JPEG streams for these routes fit the 4096×3072 still lane.
The [camera bridge](../runtime/bridges/camera/README.md#native-still-capture)
checks still processing support per lens and waits for focus and metering
with a bounded delay. It reads both inline metadata and the session's result
queue. On other phones the helper and host use the ratio of telephoto to wide
35 mm equivalents when it differs from the nominal stop by more than 10%.
The matching V54 ISP requests sensor RAW16 alongside processed preview
and [develops it inside iOS](userland.md#native-sensor-still-processing).
P010 is advertised by the HAL but is not part of this transport.

The 24C69 camera provider uses the rear preview stitcher's single-stream path
for the OneiOS transport. The HAL and NDK choose an available autofocus mode
per lens. Single-shot autofocus cannot track continuously. A HAL focus or
exposure lock requested before the first usable sensor reading keeps automatic
control active until the missing reading arrives. The NDK clears old metering
regions when reset and restores the active array when leaving a digital crop.
The V54 profile carries both telephoto apertures, with one active lens at a time.

Boot 21 recorded rear mode 5 and front mode 7. Boot 27 opened only mode 7,
without a rear HAL rejection. Both recorded the same dotFix Metal refusal,
so that line by itself cannot explain the loss of the rear preview.
The S24 Ultra entered heavy thermal pressure before Camera opened.

The guest provider publishes the rear triple group first. It distinguishes
the active imaging lens from synchronization and focus sources, applies
group zoom origins and retains the selected lens across asynchronous
startup. The V54 profile uses the [HAL lens inventory](port-handoff/rear-hal.md)
for optics, focus limits and still dimensions. On SM-S928B the wide and 5×
sensors offer up to 4080×3060 and the other three offer up to 4000×3000.
[Same-lens restarts](https://github.com/tiann/iDroid/commit/5dee2c6d)
restore calibrated rear zoom before autofocus, including when changing frame rate.
[Zoom ramps](https://github.com/tiann/iDroid/commit/b6cabbe1) send the latest
pending value before each shutter or lens change.
The HAL maps tap regions to the preview crop,
clears stale AF triggers and seeds manual controls from live state. See
[the camera bridge](../runtime/bridges/camera/README.md#native-ikernel-focus-exposure-and-flash).

Host tests covered group activation, control replay, partial socket writes
and focus mapping. Phone acceptance requires mode 5 and role 1 streaming,
front and rear switches, roles 3 through 5, focus on near and far subjects,
exposure response and a saved still. Sensor limits are lens-specific.

Boot 48 enumerated all five roles and passed the earlier missing-input
failure. Rear preview still failed before the HAL opened. See the
[24B156 capture graph evidence](userland.md#v54-rear-camera-on-boot-48).

On the SM-S928B running 24C69, the rear group chose Back and marked both
secondaries `StreamingOutputsEnabled:0`. Fig still called start on every
port. The unguarded starts preempted role 1 and then role 3, leaving only
role 4 streaming to the inactive telephoto output. The provider now keeps
the wide connection for grouped requests and uses role changes for optical
switches. A standalone physical port can still open its own connection.
The ISP supplies the centre crop from the current frame size and zoom.
The HAL continues to own autofocus and exposure convergence.

## iKernel rear video and 4:3 capture

The physical wide camera exposes 1920x1440 and 1440x1080 MultiCam
formats at 30 fps when supported. With HAL inventory, the size and
fixed rate must both be listed. Legacy profiles use sensor dimensions.
The provider sends the selected named video rate if Fig omits a fixed
pair. On SM-S948 the bridge honors fixed-rate wide 1920x1080 requests
without the telephoto still workaround.

Host-tested only. Report 61 on SM-S948B, 24C69 shows role 1 streaming at
1440x1080, a flush, then role 2. To verify, record rear video with sound,
play back the saved file and switch front and back. Compare the selected
guest format, the host's starting role, dimensions and rate, and the
streaming acknowledgement. Check telephoto stills separately.

### Virtual camera video modes, Weather XR10, and AAudio mic reuse (#483, #484, #495; host-tested only, not phone-booted)

- **Virtual multi-camera Video mode presets (`tools/oneios-tool/crates/oneios-fwprep/src/camera.rs`):**
  `supported_video_rates()` now falls back to covering variable FPS ranges (`range.min <= fps && range.max >= fps`,
  bounded by `min_frame_duration_ns`) when a lens does not advertise an exact fixed `(fps, fps)` range. In
  `virtual_camera_video_modes()`, if intersecting sub-lens video modes becomes empty because a sub-lens omitted video
  inventory or reported disjoint modes, selection falls back to the populated sub-lenses' intersection, then `Back
  Camera`'s video modes, and finally the standard `1080p30`/`720p30` fallback rather than stripping every Video preset
  from `Back Triple Camera`, `Back Dual Camera`, and `Back Dual Wide Camera`. Existing S24 Ultra default lens profiles
  remain unchanged.
- **Reims XR10 denylist (`runtime/ikernel-gpuhost/patches/reims-vgpu/0002-ios-withhold-xr10-from-render-server.patch`):**
  switched `-[RgfxMetalDevice supportsExtendedXR10Formats]` from a Poster-only allowlist to a `backboardd`-only
  denylist so `backboardd` stays off two-plane XR10 render targets on Turnip while `Weather` (iOS 27.2.1 `24B156`) and
  other apps no longer throw `CAMetalLayerInvalid 'unsupported extended range format'`.
- **AAudio native microphone stop/reuse (`runtime/bridges/audio/oneios_audio.rs`, `aaudio_helper.rs`):**
  `input_stopped()` now queries `AAudioStream_getState` and loops `AAudioStream_waitForStateChange` across
  `STARTING`/`STARTED`/`STOPPING` until `STOPPED` (bounded to 200 ms total) so `end_dir()` parks healthy streams in
  `in_ready` instead of closing them when still transiently `STARTED`. When a short recording stops while a slow open
  or `requestStart` is in flight on a native prepared mic (`self.in_gen != mine`), the opened stream is parked in
  `in_ready` (stopped back to `STOPPED` first if already started) so the next recording reuses it immediately without
  paying another 5 s open; the `opened and started` log line now reports `open <N> ms, start <M> ms`.
