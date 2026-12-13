# userland/camera: the capture plug-in (iOS side of the camera)

Owner: camera (was fable-camera). The host side: `runtime/bridges/camera`. The kernel side: `drivers/camera`. The
whole path: `docs/hardware.md` section 7.

**State (2026-11-12): built for iOS 27 with Xcode (arm64e, 4 KiB pages, `macho-check.py` PASS against the guest's own
24A446 stubs) and run on the Mac against macOS 27's CMCapture (35 checks).** In iOS on the phone (2026-11-22, iOS's log
`out/session-logs/2026-11-22/s7-ioslog`): `Camera driver AppleH9CamIn is active`, `loaded`, `the device made: stream 0
Back Camera (17 formats)`, `stream 1 Front Camera (8 formats)`, `Created FigCaptureDeviceRef`, `user client opened by
cameracaptured`; then CMCapture made no source: `Fig assert: "modelSpecificAVCaptureSessionPlist"`, err -12780,
`Created 0 in-memory built-in backings`. Its per-model folder comes from MobileGestalt's `HWModelDescriptionForCamera`
(`/product unique-model`), which the guest's tree did not have; the loader writes it now with the camera nodes
(`docs/hardware.md` 7, "The camera nodes"), and hosted 0084 removes MobileGestalt's cache once when the tree changes.
Its value is "ONEIOSV54AP" since 2026-12-10 ("OneiOSAP" 2026-11-23 to 2026-12-10, which CommCenter's hardware-model parser refused on 24B156; with "V54AP" AVGestalt's webcam answer stopped all audio): CMCapture's
folder `ONEIOSV54` is hosted 0088's link to `V54` (`docs/hardware.md` 7, "The model name stopped all audio").

**2026-11-23 (runtime 0.1.16, `out/session-logs/2026-11-23/boot-0.1.16`):** the nodes worked (the Camera icon, the
app opens, V54's plist read), and the preview was black: CMCapture freed the Back stream right after its
`BWFigCaptureStream` init (`initializing`, then `dealloc` for `Back`), then `unable to find a stream with port type
PortTypeBack`, err -12780, and every device of the plist `will be disabled`. Cause [F, 24A446 cache]:
`-[BWFigCaptureDevice initWithFigCaptureDevice:deviceID:]` drops every Back, BackTelephoto and BackSuperWide stream
when `FigCaptureExternalCameraReplacesBuiltIn`, which is `FigCaptureIsRunningInVirtualization`
(`kern.hv_vmm_present`). Fix: xnuhost adds `cameracaptured` to `owner-hide-vmm=` (`camera-vm=show` in `xnuhost.conf`
turns it off), so only cameracaptured sees no VM; and the front stream is `PortTypeFrontSuperWide` (V54's front
devices look for that port) with the formats of "Front Ultra Wide Camera". Host-tested, not run on the phone.
Tested on the build laptop: `runtime/host-tests.sh` (all nine parts pass), `runtime/build.sh` (the Android xnuhost),
`userland/camera/build.sh` (arm64e, 4 KiB pages, CDHash `3927e183...`) and `tests/host.sh` (26 reader checks; the Mac
part skipped on Linux).

**What reaches the phone how:** the back camera needs only the new xnuhost (the runtime): the plug-in of the phone's
Data store already gives a `PortTypeBack` stream, and only the VM check dropped it. The front port is in the plug-in,
which lives in the Data store. Since hosted 0090 (2026-11-23) a new plug-in reaches an existing Data store as the boot
addon ("Getting it to the phone"), no new seed.

**2026-11-23, second boot (main 44d9c49; iOS's log `rel-logs/ioslog-int2/ioslog.txt` on the build laptop): the back
stream stayed (the VM fix worked), the preview was black, and cameracaptured crashed again and again.** The causes, each
read in the 24A446 shared cache (`docs/hardware.md` 7, "The second 2026-11-23 boot", has the code addresses):
the stream did not list `ModuleInfo`, so CMCapture had no sensor ID (`Unexpected sensor ID ((null)) found for
PortTypeBack`); no stream format matched a named one (`failed to resolve format 'Video-FES-60'` and all others: the
formats had no front-end scaler output size and no SIFR binning factor); and the Metal plug-in refused
FigMetalAllocator's heap options (0x600200) and had no `newFunctionWithName:constantValues:pipelineLibrary:error:`
(`function is nil`), after which cameracaptured died with SIGSEGV. **Fixes (host-tested on the build laptop, not run on
the phone):** `ModuleInfo` `{sensorID}` from `CameraSetup.plist` `DefaultSensorIDs` (back `0x0903`, front `0x0914`);
the stream formats from `oneios_camera_formats.c` (CMCapture's own rule, checked in `tests/test_formats.c`, and run by
the plug-in over its own list at each create); `x420` and `x422` outputs; the camera opened at the graph's Start only
(it was opened at every stream reservation, for nothing); the two Metal fixes (`docs/gpu.md`, "What the camera needs");
the boot addon (hosted 0090, `oneios-tool ios addon`, `phone addon`).

**2026-11-23 13:45 (boot-jobs, the plug-in by the boot addon; iOS's log `session-logs/boot-jobs/ioslog.txt` on the build
laptop): cameracaptured lived, the plug-in's formats passed its own check (`29 of 29`), and the Camera app still showed
nothing.** What the log shows: the `device: streams asked for (1)` at 08:17:26 and `streams given back (2)` at 08:17:28
are the vendor publishing the device and its 2 s close timer (`Setting up timer to power off ISP ... in 2.00 seconds`),
not a capture session. The Camera app (pid 289, 08:18:15) opened on the front camera (`Photo/FrontWide`), and `Can't add
<AVCaptureDeviceInput: ... [Front Camera]> because the device does not support AVCaptureSessionPresetHigh`: its session
had no input (`connections: count = 0`), so the graph never started a stream. The causes, each read in the 24A446 cache
and the plists ("How CMCapture picks a stream format", "How CMCapture builds a companion"):
- **Every format of the front devices failed** (`failed to resolve format 'Video-16x10-FES-30'`, ..., and the
  `AVCaptureDeviceFormat '1080p30-16x9-422-10Bit' is derived from FigCaptureStreamFormat 'Video-16x10-FES-30', but that
  format couldn't be found` lines): their named formats are in the devices' `deviceInfoBase` files, which the plug-in did
  not read, and "Front Camera" (the plist's "Front Virtual Camera") resolves against the same stream. **Fix:** the front
  stream has the formats of all three front devices with their bases. The 10-bit 4:2:2 (`x422`) output was there already.
- **`failed to resolve format 'Photo[FESCompanionFormat]'`** and the two `[MidFrameSynchronizationOptimizedCompanionFormat]`:
  CMCapture sets `FES` and `OptimizedForMidFrameSynchronization` in those companions itself. **Fix:** its companion table.
- **`failed to copy WhiteBalanceGain (err=-12787)`**, both streams: asked with requireSupported for the source's
  `DefaultWhiteBalanceGains` (`{RedGain, GreenGain, BlueGain}`, integers with 12 fraction bits). **Fix:** listed and
  answered 4096 each (a gain of 1: the picture comes white-balanced).
- **`Fig assert: "pixelFormatIsSupported"`**: the 11 ProRes RAW (`btp2`) device formats; expected, no change.
- **`Failed to open streams for device Back Telephoto Camera`**: no telephoto stream, CMCapture disables that device and
  the dual and triple ones by itself; expected, no change (`OneiOSCaptureDevice.c`, `known`, says why).
Host-tested on the build laptop (`tests/host.sh`: 26 reader checks, 101 formats checks), built for iOS (`build.sh`);
not run on the phone. Whether the Camera app then opens the back or the front camera, and why it chose the front
(`Attempted to change to mode Portrait with an unsupported device (BackWide). Auto device for both positions
unsupported`), is not known.

**2026-12-03 (`s24u-batch6-120hz/ioslog/ioslog.txt`, `s24u-batch11-all/xnuhost-camera.log`, iOS 27.2.1 `24B156`,
`session-mode=takeover`): Camera.app built a 3-connection graph, aborted with `err=-12783` before `stream_start()`,
and spun at 226% (`cameracaptured`) + 154% (`Camera`) + 56% (`logd`) CPU showing a black viewfinder.**
- **Cause [F, batch6 ioslog + 24A446/24B156 CMCapture]:** `BWFigVideoCaptureStream` init (line 647) calls
  `FigMotionGetGravityFactor` (`FigMotionProcessingUtilities.c:301`) -> `GetFocalLengthParametersFromArrayUsingModuleInfo`
  (`FigMotionProcessingUtilities.c:1893`), which looks up `ModuleLensID`, `ModuleActuatorID`, and `ModuleIntegratorID`
  in the stream's `ModuleInfo` dictionary and asserts `lensIDcf && actuatorIDcf && integratorIDcf` (`err=-12783`).
  `OneiOSCaptureDevice.c` only populated `sensorID`, so every graph build failed during `FigCaptureSourceActivate`
  before `stream_start()` (and `OC_CMD_START` to `oneios-camera`) was ever reached, and `CAMCaptureEngine` retried
  session recovery every ~30 ms in an infinite loop.
- **Fix (built and host-tested on Linux, not yet phone-booted):** `OneiOSCaptureDevice.c` now populates `ModuleLensID`,
  `ModuleActuatorID`, `ModuleIntegratorID`, `ModuleFocusID`, and `ModuleIRFilterID` (`0`, resolved from `CMCaptureCore`
  `kFigCapturePropertyValue_Module*` with string fallbacks) in `ModuleInfo`, allowing
  `GetFocalLengthParametersFromArrayUsingModuleInfo` to succeed and `FigMotionGetGravityFactor` to fall back cleanly to
  the default `FocalLengthCharacterization` entry; also lists `ModelID`, `LocalizedName`, and `Manufacturer` (already
  answered by `stream_copy_property`) in `SupportedPropertiesDictionary`.

**2026-12-04 (`out/session-logs/2026-12-04-owner-new/xnuhost.log` runtime 0.1.59-main1722,
`/tmp/oneios-debug-live/ioslog/ioslog.txt`, iOS 27.2.1 `24B156`): the Depth fix is on the phone (the staged sidecar's
plug-in is byte-identical to a fresh `build.sh` product, sha256 `d6d7fd95...`; `oneios-camera-addon: ... 5 of the Metal
plug-in` at every boot) and its `-12780` gap is closed - no more `an output not here: Depth`, both streams are made
(Back 25 formats, Front Ultra Wide 35), the format resolves (`format 34`), and the graph reaches
`csp_configureMultiStreamCameraNode`. The session still never reaches Running: the viewfinder stays black.**
- **Cause [disassembly of the 24B156 shared cache (`out/ios272-cache-24B156-full/`, `ipsw dyld`), plus the live log]:**
  the graph now dies one step later, in camera characterization for the intrinsic matrix:
  `-[BWMultiStreamCameraSourceNode _retrieveCameraCharacterizationDataForCameraIntrinsicMatrixDelivery]`
  (`0x1b0474f00` in CMCapture) asks `FigMotionGetCameraCharacterizationData` (`0x1b046dac4`,
  FigMotionProcessingUtilities.c:1756) for the source's characterization. That walks the `FocalLengthCharacterization`
  arrays against the stream's `ModuleInfo` IDs. Our ModuleInfo carried the real `sensorID` (0x0903/0x0914) but fake
  `ModuleActuatorID`/`ModuleIntegratorID` = 0, so the module lookup matched nothing and the lens-coefficients walker
  hit `Fig assert: "value && ( CFNumberGetTypeID() == CFGetTypeID( value ) )"` at FigMotionProcessingUtilities.c:1860
  (err=-12783; 11 pairs per session in the ioslog). The retriever then asserted `err == 0` at
  BWMultiStreamCameraSourceNode.m:1777 (err=-12780), `captureSession_buildGraphWithConfiguration` tore the graph down,
  and CAMCaptureEngine restarted it - forever; `stream_start`/`OC_CMD_START` were never reached, so the kernel side
  never streamed and the picture was black.
- **Fix (`OneiOSCaptureDevice.c`, host-tested, NOT yet phone-booted):** `ModuleInfo` now answers the stream's real
  sensor ID for `ModuleLensID`/`ModuleActuatorID`/`ModuleIntegratorID` (`ModuleFocusID`/`ModuleIRFilterID` stay 0;
  equal above the first hex digit, the way CMCapture's `IDsEqualAboveFirstHexDigit` compares), and the device answers
  a new `FocalLengthCharacterization` property (`Collection`, listed in `SupportedPropertiesDictionary`): one entry
  whose every scalar is a CFNumber - `ModuleIDSchemeVersion` 1, the module IDs, `GravityFactor` 1.0,
  `LensCoefficients` [{`LensID`, `LensCoefficient` [focal length, 0]}] - so the walker always finds a compliant entry
  even where CMCapture consults its own tables. `tests/host.sh` 28 reader + 126 formats/pool checks pass; the Mac
  device test compiles it only on a Mac.
- **Deploy:** the phone addon replaces the whole sidecar - build the COMBINED one (the `--metal` rule above), e.g.
  `oneios-tool ios addon out/userland/camera/H9ISP.gpuaddon.combined --metal
  out/release-local/0.1.57/guest-24B156/NativeAdrenoMetal.bundle --camera out/userland/camera`
  (built 2026-12-04: 6 files, 9772376 bytes, sha256 `70b8b1c9...`), then `oneios-tool phone addon
  out/userland/camera/H9ISP.gpuaddon.combined` and `phone switch`. At the next boot expect, in order: the io log
  WITHOUT the :1860/:1756/:1777 assert trio, `Idle -> Starting Running` followed by NO
  `Tearing down graph to recover`, `ONEIOS CAMERA: ios: ... stream: posted StreamStarted` (if
  `oneios-camera-notify` is on), kernel `reading frames through AppleH9CamIn`, nonzero cameracaptured surfaces in
  `oneios-gpu-pixels`, and finally a viewfinder with content.

**2026-12-06 (S24 Ultra boot12, `out/boot12-pulled-ioslog/ioslog.txt`, `out/boot12-camera-xnuhost.log`, iOS 27.2.1
`24B156`, `H9ISP.mediacapture` CDHash `be0ddf8b...`): both rear and front cameras still showed a black viewfinder while
`cameracaptured[62]` spun at 155–161% CPU and `Camera[427]` at 51–56% CPU.**
- **Root causes (verified in 24B156 `CMCapture` via `oneios-tool sym`):**
  1. **Fatal `-12780` at `BWMultiStreamCameraSourceNode.m:1781`:** `_retrieveCameraCharacterizationDataForCameraIntrinsicMatrixDelivery`
     does NOT cause `:1781`; `configure:` (`0x1b063dbac`) calls `_updateOutputRequirements` (`0x1b06456f4`), which in Photo
     mode (`sensorRawStillImageOutputEnabled = YES`, both Back and Front) maps `StillImageRaw` (`0x1b064b604`) and checks
     `[[format[@"SupportedOutputs"] allKeys] containsObject:@"StillImageRaw"]` (`0x1b06459ec..0x1b0645ac4`), jumping
     straight to `mov w20, #-12780` (`0x1b06462f8`) with no inner assert because `StillImageRaw` was absent from
     `SupportedOutputs`. Immediately after that passes, `_supportedPixelFormatsForOutputID:` (`0x1b064fc64..0x1b064fd34`)
     calls `-[BWFigVideoCaptureDevice sensorRawPixelFormat]` (`0x1b0651ae4`), which queries
     `SensorRawOutputBufferPoolRequirements` (`0x1b0651c38`) and validates all 6 CoreVideo keys
     (`MinimumBufferCount`, `Width`, `Height`, `BytesPerRowAlignment`, `PlaneAlignment`, `PixelFormatType`).
  2. **`FigMotionProcessingUtilities.c:1860` (`err=-12783`):** `_FigMotionGetCameraCharacterizationData` (`0x1b063e0d8..0x1b063e184`)
     requires `ModuleFocusID != 0 && ModuleActuatorID != 0` to enter `_GetFocalLengthParametersFromArrayUsingModuleInfo`
     (which matches V54 `CameraSetup.plist` cleanly via entry `[0]`). Leaving `ModuleFocusID = 0` forced the legacy
     fixed-focus `_GetFocalLengthParametersFromArrayUsingModuleLensID` (`0x1b0a09960`) -> line `1860` assert.
- **Fix (`OneiOSCaptureDevice.c`, built + host-tested, NOT yet phone-booted):**
  - Advertise `"StillImageRaw"`, `"Raw"`, `"StillImageQuadra"` (Bayer raw `'bgg4'`/`'rgg4'`/`'gbr4'`/`'grb4'`/`'bgp2'`/`'bp16'` +
    `'420f'`/`'420v'`, omitting `'btp2'` ProRes RAW), `"HueMap"` (`'L008'` + video), `"FrontEndPyramidScale0"`,
    `"FrontEndPyramidScale1"`, and `"SecureSurfaces"` in `SupportedOutputs` on every stream format, plus
    `"SensorRawPixelFormat"` = `'bgg4'`.
  - Serve `"SensorRawOutputBufferPoolRequirements"` (all 6 CoreVideo keys + `IOSurfaceProperties`, sized from the active
    format, `'bgg4'`) and read/write `"SensorRawOutputBufferPool"`, `"SensorRawOutputBufferPools"`,
    `"SensorRawOutputRetainedBufferCount"`, `"SensorRawOutputRetainedBufferCounts"`, and
    `"MaximumFrameRateForSensorRawOutputBufferPoolRequirements"`.
  - Keep all passive outputs in `passive_output()` / `extra_handlers` / `extra_configs` / `extra_enabled`; set
    `ModuleFocusID = 1` in `ModuleInfo`; fix `say_once` truncation with `CFStringGetBytes`.
- **Build & live S24 Ultra boot13 verification (`out/boot13-camera-ioslog.log`):** `332855f9...` **completely
  eliminated** both `FigMotionProcessingUtilities.c:1860 (-12783)` and `BWMultiStreamCameraSourceNode.m:1781 (-12780)` on
  both Back (`format 19`) and Front (`format 34`) cameras.

**2026-12-06 (S24 Ultra boot13, `out/boot13-camera-ioslog.log`, iOS 27.2.1 `24B156`, `H9ISP.mediacapture` CDHash
`332855f9...`): graph progressed past `BWMultiStreamCameraSourceNode` and hit a single remaining ANE-only graph-build
blocker in `BWSmartStyleLearningNode` (188/188 failures across Back and Front).**
- **Root causes (verified in `out/boot13-camera-ioslog.log` + 24B156 `CMCapture` via `oneios-tool sym`):**
  1. **Fatal `-12786` at `FigCaptureCameraSourcePipeline.m:8833` (`BWSmartStyleLearningNode.m:476`, `-12780`,
     `preparationStatus=-31701`):** V54's sealed `AVCaptureSession.plist` sets `SmartStyleRenderingVersion = 1` and
     `SmartStyleRenderingSupported = true` (with no `FigCaptureStream`/`FigCaptureDevice` property override).
     `_captureSession_buildGraphWithConfiguration` (`0x1b05f8b68`) passes `[parsedConfig smartStyleRenderingEnabled]` to
     `_captureSession_createCameraSourcePipelineConfigurationFromParsedConfiguration` (`0x1b06253f0..0x1b06255b0`), which
     sets `config->smartStyleLearningEnabled = YES` (`[config, #332] = 1`). `FigCaptureCameraSourcePipeline`
     (`0x1b065cb4c`, `0x1b0b7d008`) then attaches `BWSmartStyleLearningNode` (`0x1b066060c`), whose
     `_initVMRefinerInference` tries to add `BWInferenceTypeVMRefiner` to `BWInferenceEngine` and fails with
     `preparationStatus=-31701` because Galaxy S24 Ultra has no Apple Neural Engine (`ANEServicesDeviceOpen failed: 0x8`).
  2. **Non-fatal `-12787` at `BWFigVideoCaptureDevice.m:8658` / `8523` (97 Front + 91 Back = 188/188):**
     `-[BWFigVideoCaptureDevice _copySensorRawBufferPoolRequirements:]` (`0x1b0651c30..0x1b0651cf8`) queries
     `ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements` on single-stream `BWFigCaptureStream`
     (validating the same 6 CoreVideo keys as `SensorRawOutputBufferPoolRequirements`).
- **Fix (`OneiOSCamera.c`, `OneiOSCamera.h`, `OneiOSCaptureDevice.c`, built + host-tested, NOT yet phone-booted):**
  - `oneios_camera_disable_ane_smartstyle()` (run at `dlopen` constructor time and idempotently in
    `H9ISPCaptureDeviceCreate`, using `dlsym` on `libobjc.A.dylib` with arm64e `paciza`-signed IMPs; opt-out via
    `oneios-camera-smartstyle=1` in `kern.bootargs`) overrides the ANE-gated SmartStyle/TextureStyle getters in
    `CMCapture` (`FigCaptureSourceCommonSettings.smartStyleRenderingVersion` / `textureStyleRenderingVersion` -> `0`,
    `FigCaptureSourceVideoFormat.isSmartStyleRenderingSupported` / `isTextureStyleSupported` -> `NO`, and
    `FigCaptureSessionConfiguration` / `FigCaptureSessionParsedConfiguration` `smartStyleRenderingEnabled` /
    `smartStyleReversibilityEnabled` / `textureStyleEnabled` -> `NO`). This causes `CMCapture` to leave
    `smartStyleLearningEnabled = NO` and cleanly skip `BWSmartStyleLearningNode`, `BWSmartStyleApplyNode`, and
    PhotonicEngine SmartStyle renderers on both rear and front cameras while keeping Photo/Video preview and still
    capture intact.
  - Advertise and answer `"ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements"` with
    `raw_pool_requirements(s)` in `OneiOSCaptureDevice.c`.
- **Build & live S24 Ultra boot14 verification (`out/boot14-pulled-ioslog/ioslog.txt`):** `9a085acf...` fired
  `smartstyle: disabled ANE-only SmartStyle/TextureStyle on no-ANE host (8/10 methods)` cleanly and **completely
  eliminated** `ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements (-12787)` and
  `BWSmartStyleLearningNode (-31701 / -12780)` / `FigCaptureCameraSourcePipeline (-12786)`.

**2026-12-06 (S24 Ultra boot14, `out/boot14-pulled-ioslog/ioslog.txt`, iOS 27.2.1 `24B156`, `H9ISP.mediacapture` CDHash
`9a085acf...`): `cameracaptured` crashed with `SIGABRT` (`NSInvalidArgumentException`) 10 ms after `set VideoOutputHandlers`.**
- **Root cause (verified via `ReportCrashService` ASI + `oneios-tool sym` on 24B156 `CMCapture`, slide `0xa890000`):**
  - Uncaught exception: `-[__NSCFConstantString objectForKeyedSubscript:]: unrecognized selector sent to instance 0x1eff3b4b8`
    at `0x1b0651f78` (`-[BWFigVideoCaptureDevice _copyActiveNondisruptiveSwitchingSensorRawBufferPoolRequirements]`,
    called by `0x1b0651d1c` -> `sensorRawPixelFormat` `0x1b0651b00` -> `_updateOutputRequirements` `0x1b0645afc`).
  - `ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements` expects a **`CFArrayRef` of requirement
    `CFDictionaryRef`s** (`NSArray<NSDictionary *>`), NOT a single flat `CFDictionaryRef` (unlike
    `SensorRawOutputBufferPoolRequirements`). Fast-enumerating the bare dict yielded its string keys and crashed when
    subscripting them with the 6 CoreVideo keys.
- **Fix (`OneiOSCaptureDevice.c`, `OneiOSCamera.c`, `tests/test_device_mac.m`, built + host-tested, NOT yet phone-booted):**
  - Return a 1-element `CFArrayRef` wrapping `raw_pool_requirements(s)` for
    `ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements` (keeping bare `CFDictionaryRef` for
    `SensorRawOutputBufferPoolRequirements`), and preserve arbitrary `CFTypeRef` (array or dict) for
    `SensorRawOutputBufferPools` and `SensorRawOutputRetainedBufferCounts`.
  - Cache `EPERM`/`EACCES` on `/private/var/oneios/log/camera.log` in `oneios_camera_say()` to stop repeated sandbox
    violation log spam.
- **Build & host checks:** `oneios-tool build guest camera --build 24B156` (arm64e, 4 KiB pages, CDHash
  `74dd384370ae7d3acaa27ec104869d63c72079c4`), `oneios-tool ios macho-check --sdk` PASS (141/141 symbols bound),
  `userland/camera/tests/host.sh` PASS (28 reader + 126 formats/scalers/pool checks, 0 failed),
  `.github/scripts/check-invariants.sh` PASS. Remember to repack the **COMBINED** `.gpuaddon` (Metal + camera +
  sapd/FairPlay) and update `owner-trust.json`/manifest before boot15!

**2026-12-09 (S25 Ultra SM-S938B, iOS 27.2.1 `24B156`, runtime 0.1.71 with xnuhost built from this branch): the 15630
loop is gone; the stream starts; with the HAL fix below, the first live picture (front camera).**
- **Why the 2026-12-06 fix still failed (read from the 24B156 cache):** `_verifyColorSpacePropertiesForAllOutputs` runs
  inside `-allocateOrReuseBufferPoolsFromSourceNode:` (`_bringStreamUpToDate`, assert 7481; its own assert 4392), so
  the thread-local node is set. 15630 is the **StillImage** check (preview 15614 and video 15620 passed). Per output,
  `_colorSpacePropertiesForOuputID:` (objc_direct) gives the node's `_colorSpaceProperties` (`int`, ivar `0x1d8`, public
  getter `-colorSpaceProperties`) for PrimaryScaler, SecondaryScaler, IntermediateTap and StillImageQuadra, the still
  rule (`_stillImageColorSpaceProperties`, objc_direct) for StillImage and StillImageIntermediateTap, and 0 (no check)
  otherwise; an output with properties 0 is skipped, any other must equal
  `+[BWVideoFormat pixelBufferAttachmentsForColorSpaceProperties:]` exactly (`isEqualToDictionary:`; a missing key
  fails, -12780). The still rule, with fw = `usesFirmwareStillImageOutput || forceFirmwareStillImageOutputEnabled`: fw,
  p != 0 and a video-range `clientVideoFormat` -> 7 for p 5..7, else 1; fw and `stillImageOutputRequires10BitPixelFormat`
  -> 3 when p's capture colour space is wide (p 3, 4, 10, 11), else 1; otherwise p. On the phone p was 0, so StillImage
  got 1, and `oneios_camera_node_colour_info()` returned NULL on p 0 before its still rule: an empty
  `VideoOutputsColorInfo`, 133 resets a minute, `cameracaptured` at about 130% of a CPU.
- **Fix (`OneiOSCamera.c`, `OneiOSCamera.h`):** the per-output rule above, done again in the plug-in
  (`output_colour_props`, `still_colour_props`; `FigCapturePixelFormatIsFullRange` by `dlsym`); outputs with properties
  0 are left out; one lasting line whenever the properties change: `colour: the node's properties P, the still
  output's S; reported: ...`. Built on the Mac (`oneios-tool build guest camera`, CDHash
  `e0103327cd2b2dac029e1c9729051f43a7cb9720`, `ios macho-check` PASS), `tests/host.sh` 126/126.
- **Phone proof (boot of 2026-12-09 22:44, `out/session-logs/cam3`):** `colour: the node's properties 0, the still
  output's 1; reported: StillImage 1, StillImageIntermediateTap 1`, `colour: StillImage: properties 1: reported and
  tagged { ColorPrimaries ITU_R_709_2; TransferFunction ITU_R_709_2; YCbCrMatrix ITU_R_601_4 }`; no assert at
  15630, 4392 or 7481; `stream: posted StreamStarting`, `stream: posted StreamStarted`, `stream Front Ultra Wide
  Camera: the graph starts the stream (format 34)`, `reading frames through AppleH9CamIn`; `cameracaptured` 0% after
  the start. Then `no frame: Resource temporarily unavailable`.
- **What is left (seen in the same boot):** (1) Samsung's camera provider configures the streams and then waits for
  `android.frameworks.sensorservice.ISensorManager/default` once a second, for ever (logcat `Waited one second for
  ...`): system_server, which serves it, is stopped in a session, so no frame comes (`camctl --backend hal` in a
  session: the same, on the back camera too). `runtime/bridges/camera/backend_hal/ffi.rs` now registers a stand-in
  with no sensors when that service is missing; with it the front camera shows a live picture (2026-12-09 23:04:
  `the first frame: 1920x1080, camera 2, turned 270`, `PrimaryScaler: the first picture given (884x1178 '420f')`;
  `runtime/bridges/camera/README.md`, "In a session on the S25 Ultra"). (2) The Metal plug-in refuses two of the
  SoftISP library's functions (`problem function TARR_..._f16_pack4", available: 4`, `function: invalid descriptor:
  EntryNotFound`; iOS: `FigMetalContext.m:565 function is nil`, `SoftISPKernelWithFunctionConstants.m:508 err=-73633`).

**2026-12-09, later (S25 Ultra, `24B156`, from `out/session-logs/cam4`): the per-frame asserts, the photo that never
comes, the missing back camera.** Built and host-tested, not booted.
- **Why cameracaptured spent 28-68% of a CPU on a live preview (read from the 24B156 cache):** every frame logged
  four asserts, all about the frame metadata a real ISP attaches and ours did not
  (`kFigCaptureSampleBufferAttachmentKey_MetadataDictionary` held only `PortType`):
  - `-[BWMultiStreamCameraSourceNode _attachCameraIntrinsicMatrixToSampleBuffer:...]` reads `QuadraBinningFactor`;
    `FigMotionGetSensorValidCropRect` wants `SensorRawValidBufferRect`, else `TotalSensorCropRect`, else `RawCropRect`
    (`FigMotionProcessingUtilities.c:405`/`:419`, -12780, with none); `FigMotionGetGravityZ` wants `ISPMotionData`
    (`:355 "cfISPMotionData"`, then `BWMultiStreamCameraSourceNode.m:13135` -12783); then `CurrentFocusPosition`
    (SInt32), `PracticalFocalLength` or `FocalLength`, `OpticalCenter` and `ValidBufferRect`.
  - `-[BWExposureAnalyticsMonitor addMetadataFromSampleBuffer:]` asserts `targetFNumber != 0`
    (`BWExposureAnalyticsMonitor.m:275`) without `TargetFNumber`; it reads `AESignals` and `ExposureMode` too.
  - `ISPMotionData` is a CFData `{ u32 version 0, i32 count }` and `count` entries of 40 bytes `{ u64 host time, i32,
    quaternion w x y z (Q30), gravity x y z (Q16) }`, its length exactly `8 + 40 * count`
    (`FigMotionISPMotionDataFromCFData`).
  - `BWPixelTransferNode.m:1912 "supportedScalingConfiguration"`: the node keeps `+[FigM2MController maxUpscale]` and
    `1/maxDownscale` (CMImaging's IOSurfaceAccelerator `MaxHUpscale`/`MaxVUpscale`/`MaxHDownscale`/`MaxVDownscale`),
    which are (0, 0) with no M2M scaler, so `_intermediateBufferDimensionsForInputDimensions:outputDimensions:` found no
    supported scaling on every frame.
- **Fix:** `OneiOSCaptureDevice.c` `frame_metadata()` attaches, on every frame, `PortType`, `QuadraBinningFactor` 1,
  the four rects as the whole sensor of the active format (`SensorWidth` x `SensorHeight`, CGRect dictionaries),
  `OpticalCenter` at its middle, `CurrentFocusPosition` 128, `FocalLength` and `PracticalFocalLength` (the camera
  table's millimetres; the unit `PracticalFocalLength` wants is a guess), `TargetFNumber` and `Fnumber`, `AESignals` 0,
  `ExposureMode` 2, and a fresh 48-byte `ISPMotionData` (one entry at the frame's time, no rotation, gravity down the
  picture's y axis: `ocf_isp_motion_data()`, `oneios_camera_formats.c`, checked by `tests/test_formats.c`). All but
  `ISPMotionData` is made once per format and copied per frame. `OneiOSCamera.c` `oneios_camera_m2m_limits()` keeps
  CMImaging's M2M limits when it has some and otherwise answers 16 both ways (a choice, not Apple's number).
- **Not ours: `pixelSum.c:418 "(cmpLen & 0x07) == 0"`.** `-[BWSceneStabilityMonitor
  _calculateStabilityWithSceneMotionForPixelBuffer:pts:]` needs `(width - 112) % 8 == 0` of the buffer it gets; the
  graph asks PrimaryScaler for 884x1178 (its crop `{264, 0, 1584, 2112}`, the preview size of the S25 Ultra's panel),
  and 884 fails. The size comes from the graph and the display, not from the plug-in.
- **The photo (captureID:13 at 22:07:24.556):** `-[BWStillImageCoordinatorNode captureStillImageNowWithSettings:]:
  called` and nothing after; the plug-in never got `StillImageCaptureNow` (no `stream: a photograph asked for`).
  At 22:06:19 `-[BWPhotonicEngineNode _setupResourceCoordinator]: Failed to setup resource coordinator -- all
  processing will fail!`, after the SoftISP Metal failures (`FigMetalContext.m:565 function is nil`): the Metal
  plug-in's side. The coordinator logs none of its state changes, so `oneios_camera_log_still_states()` wraps
  `-[FigStateMachine transitionToState:]` and its three siblings and, on the machine labelled
  `BWStillImageCoordinator state machine` only, says each one: `still: Idle -> ... (asked 0x.., error N)` (a lasting
  log, at most 400 lines a process).
- **No back camera in the Camera app (not the plug-in's):** `-[CAMCaptureCapabilities isBackCameraSupported]` is
  `AVGestaltGetBoolAnswer(AVGQRearFacingCameraCapability)` (likewise `AVGQFrontFacingCameraCapability`), and AVFCapture
  builds those answers (`__avgestalt_buildDataBase_block_invoke`, `AVGestaltGetDeviceFeatures`) from a table of 41
  iPhone model names (`V53-V54`, `D93-D94`, ...) keyed by CMCapture's `FigCaptureGetModelSpecificName`, that is
  `/product unique-model` less "AP". Ours is `ONEIOSV54AP` (`OneiOSAP` until 2026-12-10; `camera-model=`, `runtime/loader/src/machine.rs`
  `CAMERA_MODEL`), in no row, so every AVGestalt camera answer is false and the app finds Photo and Portrait
  unsupported on every device (`Attempted to change to mode Photo with an unsupported device`). cameracaptured itself
  makes "Back Camera". The answer is xnuhost's (the lead's): a model name AVGestalt knows (`camera-model=V54AP`)
  brings back the audio failure of 2026-11-23 (docs/hardware.md 7, "The model name stopped all audio"), so either
  that VirtualAudio webcam subport is fixed, or the Camera app gets the V54 answers another way. **Done 2026-12-10
  (built and host-tested, not booted):** the S25 Ultra's host row gives `camera-model=V54AP`, and audiomxd alone gets
  `liboneios-avgestalt.dylib` (`OneiOSAVGestalt.c`, hosted 0135), which answers VirtualAudio's webcam key false
  (docs/hardware.md 7, "The webcam key in audiomxd"; the proof lines there).
- **Build & host checks:** `oneios-tool build guest camera` on the Mac, CDHash
  `53f0a4884ad3a19514a37df0b01677dcae607b6c`, `ios macho-check` PASS; `tests/host.sh` 32 reader + 134
  formats/scalers/pool checks, 0 failed; `tests/host-mac.sh` 52 checks, 2 failed (the `SensorRawOutputBufferPool`
  pixel format check at `test_device_mac.m:121` expects `14Bayer_BGGR`; it fails the same at HEAD, since `bvc8`);
  `.github/scripts/check-invariants.sh` ok.
- **The next boot must show:** `stream <name>: frame metadata for format N: sensor rects 0,0 WxH, f/1.7, 6.3 mm, focus
  128, ISPMotionData each frame`, `scaler: no M2M capabilities (maxUpscale 0 x 0): 16 answered ...`, `still: the still
  image coordinator's transitions are said (4 of 4 FigStateMachine calls wrapped)`, and on a photo `still: ... -> ...`
  lines; no more `cfISPMotionData`, `:405`, `:419`, `13135`, `targetFNumber != 0` or `supportedScalingConfiguration`;
  `cameracaptured` well under its 28-68% in `oneios-cpu`. `pixelSum.c:418` stays (above).
- **Phone proof (boots of 2026-12-09 23:38 and 23:49, `out/session-logs/cam5`, `cam6`):** `frame metadata for
  format` and `scaler: no M2M` once each, `still: the still image coordinator's transitions are said (4 of 4
  FigStateMachine calls wrapped)` in each cameracaptured; `cfISPMotionData`, `targetFNumber` and
  `supportedScalingConfiguration` 0 lines (the `13135` hits are other processes' timestamps). `pixelSum.c:418` 353-357
  a boot, as expected. No `still: <from> -> <to>` line on the shutter: the press does not reach the coordinator while
  the Photonic engine's resource coordinator fails (`setupProcessorControllersAndMemoryResources: Failed`, with
  `BWInferenceNode ... err:-31710`). With the Metal plug-in's camera fixes (docs/gpu.md) cameracaptured is killed by
  memorystatus every ~14 s at its stock 150 MB inactive limit (`exceeded mem limit: InactiveHard 150 MB (fatal)`);
  `userland/config/daemons.toml` raises it to 768 MB for new images (docs/userland.md, jetsam limits).

**2026-12-06 (S24 Ultra Boot 15h/15i/15j/15l, iOS 27.2.1 `24B156`): graph builds cleanly (`-16401` resolved via `'bvc8'`
sensor raw), then hits `-12780` at `BWMultiStreamCameraSourceNode.m:15630` (`_verifyColorSpacePropertiesForAllOutputs`).**
- **Root cause (`24B156` `CMCapture`):**
  - `_verifyColorSpacePropertiesForAllOutputs` reads `VideoOutputsColorInfo` from the stream and compares each output's
    dictionary against `+[BWVideoFormat pixelBufferAttachmentsForColorSpaceProperties:]` of the node's colour-space
    properties. Because `CMCapture` never sets `VideoOutputsColorInfo` on our stream, our empty dictionary failed every
    session start with `-12780`.
  - `_verifyColorSpacePropertiesForOutputID:matchVideoOutputsColorInfo:`, `_colorSpacePropertiesForOuputID:`, and
    `_bringStreamUpToDate` are compiled `objc_direct` (Boot 15i/15l: `class_respondsToSelector` returned `NO` for
    `_colorSpacePropertiesForOuputID:`).
- **Fix (`OneiOSCamera.c`, `OneiOSCamera.h`, `OneiOSCaptureDevice.c`, built + host-tested as CDHash
  `dd503111c64dea78aab828c2f82f8130c0002a12`, NOT yet phone-booted):**
  - Wrap `-[BWMultiStreamCameraSourceNode allocateOrReuseBufferPoolsFromSourceNode:]` (standard `objc_msgSend`) to
    capture the active source node on the calling thread, and query the **public** ObjC getter
    `-[BWMultiStreamCameraSourceNode colorSpaceProperties]` (plus `configuration` still-image 10-bit rule) inside
    `oneios_camera_node_colour_info()` to report `VideoOutputsColorInfo` and tag delivered `CVPixelBuffer`s via
    `tag_learned_colour()`.
  - Host-tested (`userland/camera/tests/host.sh`: 154/154 passed; `oneios-tool build guest camera --build 24B156`
    succeeded and packed into `out/boot15m-stage/kernel.kc.gpuaddon`). Not booted yet.

## Where the camera broke (iOS's own log, sessions of 2026-11-12)

iOS's capture stack never touched our camera. Every start of `cameracaptured` (21 a session) logged, in order:

```
<<<< FigCaptureCommon >>>> fcc_probeCameraDriverService_block_invoke: Camera driver not started in time
<<<< FigCaptureCommon >>>> FigCaptureGetCaptureDeviceCreateFunction: Failed to load CaptureDeviceCreate function
<<<< BWFigCaptureDeviceVendor >>>> -[BWFigCaptureDeviceVendor _createDevice:reason:clientPID:figCaptureDevice:]: Cannot create device without create function!
<<<< FigCaptureSourceBackingsProvider >>>> csu_createSourceInfoDictionariesFromAVCaptureSessionPlistForCaptureDeviceIDs: Error -12786 while creating FigCaptureDevice.
<<<< FigCaptureSourceBackingsProvider >>>> cs_getBackingsForBuiltInCameras: 0 total in-memory backings
```

So every client saw no camera (`callservicesd`: "Supports Back Camera: NO"). The kernel side was up
(`ONEIOS CAMERA: on: 3 cameras from the host so far`), but nothing in iOS read it: the old plug-in was in no image,
and nothing would have loaded it.

## How iOS 27 finds a camera [F, read in the 24A446 shared cache]

- `fcc_probeCameraDriverService` (CMCapture) adds an `IOServiceMatching(name)` first-match notification for each row
  of its table `sCameraDriverInfo` and waits 5 s:

  | Service class | Plug-in that is `dlopen()`ed | Function looked up |
  |---|---|---|
  | `AppleCamera` | `/System/Library/MediaCapture/ISP.mediacapture` | `ISPCaptureDeviceCreate` |
  | `AppleH16CamIn` | `/System/Library/MediaCapture/H16ISP.mediacapture` (in the shared cache) | `H16ISPCaptureDeviceCreate` |
  | `AppleH13CamIn`, `AppleH10CamIn`, **`AppleH9CamIn`**, `AppleH6CamIn` | `.../H13ISP`, `H10ISP`, **`H9ISP`**, `H6ISP.mediacapture` | **`H9ISPCaptureDeviceCreate`** for H9 |

- `FigCaptureGetCaptureDeviceCreateFunction` loads the matched row's plug-in and symbol, and
  `BWFigCaptureDeviceVendor` makes every device with it: `create(allocator, options, &device)` (x0, x1, x2 at the
  call in `_createDevice:reason:clientPID:figCaptureDevice:`).
- So the camera enters **through Apple's own plug-in loader**: no method of CMCapture is replaced, no
  `DYLD_INSERT_LIBRARIES`. The kernel publishes `AppleH9CamIn` (no kext of the collection has that class; the name
  is only in the sandbox profiles), and this plug-in is `/System/Library/MediaCapture/H9ISP.mediacapture`. That
  folder is empty on the sealed OS volume; hosted patch 0056 shows the Data seed's folder over it. `AppleCamera` is
  left alone: the ANE driver and `mobilerepaird` look for it.
- The object layout, read in `H16ISP.mediacapture` (`kH16ISPCaptureDeviceBaseClass`, `kH16ISPCaptureDeviceClass`,
  `kH16ISPCaptureStreamBaseClass`, `kH16ISPCaptureStreamClass`), is HakiOS's iOS 16.5 layout: base class version 1
  (size, equal, invalidate, finalize, description, copyProperty, setProperty, ...), device class version 3
  (ProcessingSessionCreate, RequestStreams, RelinquishStreams, PearlCalibration), stream class version 2 (Start, Stop,
  AddAttachmentsToSampleBuffer).
- Frames: `cameracaptured` runs sandboxed. Its profile lists `AppleH9CamInUserClient` among the user clients it may
  open; `/dev/oneios-camera` is not known to be allowed. So the plug-in reads frames through that user client
  (`drivers/camera/OneiOSCameraService.cpp`), and uses the node only where the user client is not there.

## How CMCapture picks a stream format [F, read in the 24A446 shared cache, 2026-11-23]

- **The sensor ID.** `BWFigCaptureStream` copies the stream's `ModuleInfo` (with requireSupported: a name missing from
  SupportedPropertiesDictionary is answered -12787 by CMCapture itself), and `+[FigCaptureCameraParameters
  sensorIDStringFromModuleInfo:]` makes `[NSString stringWithFormat:@"0x%04x", ModuleInfo[@"sensorID"]]`
  (`kFigCapturePropertyValue_SensorID` of CMCaptureCore). `csu_createMultiStreamSourceFormatsArrayAndAddAVCompressionSettingsAttribute`
  then looks the camera's tables up by port type and that string, and logs `Unexpected sensor ID (...) found for ...`
  when there is none. V54's `CameraSetup.plist` keys its tuning so (`DefaultSensorIDs`: PortTypeBack `0x0903`,
  PortTypeBackSuperWide `0x0972`, PortTypeBackTelephoto `0x0973`, PortTypeFrontSuperWide `0x0914`, ...); the plug-in
  reads that table at the first create.
- **The named formats.** For each name of the device's `MultiStream` `FigCaptureStreamFormats` (an entry with
  `Unsupported` is skipped) `csu_resolveFormatIndexForNamedStreamFormat` (0x1b07b7644) takes the first stream format
  (SupportedFormatsArray, `Experimental` ones skipped) whose keys agree with the entry's:

  | The plist entry | The stream format (CMCaptureCore's key) | Rule |
  |---|---|---|
  | `SensorWidth`, `SensorHeight` | `SensorWidth`, `SensorHeight` | equal |
  | `Binned` | `VideoIsBinned` | equal |
  | `HDR` | `SensorHDRMode` | HDR when the mode is above 0 |
  | `FES`, `FESWidth`, `FESHeight` | `FrontEndScalerOutputWidth`, `...Height` | the format has an output size when FES; the sizes equal when the entry gives them |
  | `MaxFrameRate` | `VideoMaxFrameRate` | equal, when the entry gives one |
  | `SIFREnabled`, `SIFRBinningFactor` | `SIFREnabled`, `SIFRBinningFactor` | equal; with SIFR on both, the entry's factor (else 2 when binned, 1 when not) equals the format's (at least 1) |
  | `QuadraBinningFactor` | `QuadraBinningFactor` | none on either side, or the format's equals the entry's (2 when the entry has none) |
  | `OptimizedForMidFrameSynchronization` | the same name | equal |
  | `SecureSigningFaceIDSupported` | `SensorSigningEnabled` | equal |

  Companions are in "How CMCapture builds a companion" below.
- **The pixel format.** `csu_createSourceFormatDictFromDeviceFormat` asks every output of the resolved stream format's
  `SupportedOutputs` for the device format's `PixelFormatType` (default `420v`; `420f` for some device types): V54's
  device formats (and their `Variants`: `1080p30-422-10Bit`, ...) ask `x420` (36) and `x422` (27), both given, and `btp2`
  (ProRes RAW, 16, not given: a Bayer raw picture cannot be made from the phone's finished frames). So each
  non-experimental `btp2` format gives one `Fig assert: "pixelFormatIsSupported"` (FigCaptureSourceBackingsProvider.m:7470)
  and stays off: 3 of the Back Camera, 8 of "Front Ultra Wide Camera" (11 in the boot of 2026-11-23 13:45, all of them).
- **The devices of a port.** Every device of the plist whose port is a stream's resolves its own named formats against that
  one stream (`Resolving formats for X, using N stream formats`): on the front port "Front Ultra Wide Camera", "Front
  Camera" (the plist's "Front Virtual Camera") and "Front Ultra Wide Metadata Camera". V54's front devices keep their named
  formats in `deviceInfoBase` files of the same folder (`FrontUltraWideCamera-DeviceInfoBase.plist`: 22;
  `FrontVirtualCamera-DeviceInfoBase.plist`: 15; `FrontMetadataCamera-DeviceInfoBase.plist`: 1); the session plist's own
  entry of "Front Ultra Wide Camera" has only its 8 ProRes RAW ones. CMCapture asks both (phone 2026-11-23: it failed the 22
  base names, not the 8). The plug-in reads each device's base too and makes the front stream's formats of all three.

## How CMCapture builds a companion [F, read in the 24A446 shared cache, 2026-11-23]

`csu_createMultiStreamSourceFormatsArrayAndAddAVCompressionSettingsAttribute` (0x1b07b2f7c), after a named format resolved:
a `mutableCopy` of the parent's entry, a few `setObject:forKeyedSubscript:` calls with the companion's entry, then the
resolver with the name parent + `[...]`. "If there": the companion is asked first (a `cbz`); "take": its value is set as
it is, so none removes the key. `oneios_camera_formats.c` has the table (`ocf_companion_rule`), the plug-in runs it on the
plist's dictionaries and the host test on the keys the resolver reads:

| Companion (key of the parent) | Name | Steps |
|---|---|---|
| `FESCompanionFormats` (an array, one each) | `[FESCompanionFormat]` | FES true; FESWidth, FESHeight, MaxFrameRate taken; CaptureStillsFromVideoStream false |
| `NonSIFRCompanionFormat` | `[NonSIFRCompanionFormat]` | SIFREnabled false, SIFRBinningFactor removed; SensorWidth/Height if there; FES, FESWidth, FESHeight, MaxFrameRate taken |
| `FullBinSIFRCompanionFormat` | `[FullBinSIFRCompanionFormat]` | SIFRBinningFactor 2 |
| `MidFrameSynchronizationOptimizedCompanionFormat` (skipped when it has `Unsupported`) | `[MidFrame...CompanionFormat]` | SensorWidth/Height, FES, FESWidth/Height, SIFRBinningFactor if there; OptimizedForMidFrameSynchronization true |
| `ActionCameraCompanionFormat` | `[ActionCameraCompanionFormat]` | SensorWidth/Height, SensorCropWidth/Height, SIFRBinningFactor if there; FES removed |
| `DepthCompanionFormat`, `FSDNetCompanionFormat` | `[DepthCompanionFormat]`, `[FSDNetCompanionFormat]` | FESWidth, FESHeight taken; FES true; SensorWidth/Height, SIFRBinningFactor, MaxFrameRate if there |
| `StereoVideoCompanionFormat` | `[StereoVideoCompanionFormat]` | SensorWidth/Height, SensorCropWidth/Height, SIFRBinningFactor, StereoVideoAEMaxGain if there; FES, FESWidth, FESHeight, CropWidthForFES, CropHeightForFES removed |
| `FaceIDCompanionFormat` | `[FaceIDCompanionFormat]` | SecureSigningFaceIDSupported true |
| `HasSensorHDRCompanionFormat` (a flag of the parent) | `[SensorHDRCompanionFormat]` | HDR true |

`UltraHighResCompanionFormat` is not resolved there; the plug-in keeps a format for it made the old way (its keys over the
parent's). Before this table the plug-in only laid the companion's keys over the parent's, which missed what CMCapture sets
itself: `Photo[FESCompanionFormat]` (V54's companion names a size and a rate but no `FES`) and the two
`[MidFrameSynchronizationOptimizedCompanionFormat]` (no `OptimizedForMidFrameSynchronization` in the plist) did not
resolve on the phone. Checked on V54's own plists (out/, a scratch program over the library, nothing kept): the old way
gives exactly those 3 failures of 28 asked on the back, CMCapture's way none; the front as it was (the 8 ProRes RAW
formats) fails 41 of 49, the three devices with their bases none.

## The back lenses (2026-12-10)

V54's plist (the iPhone18,2) has three back ports: `PortTypeBackSuperWide` ("Back Ultra Wide Camera"), `PortTypeBack`
("Back Camera") and `PortTypeBackTelephoto` ("Back Telephoto Camera"), and the virtual "Back Dual Wide Camera", "Back
Dual Camera" and "Back Triple Camera" built of them. The Camera app shows its lens buttons beside 1x from the virtual
device. The plug-in now has a stream for each port (`known[]`, `enum lens`), and the device answers
`SupportedSynchronizedStreamsGroups` with the three groups (`lens_groups`): FigCaptureSynchronizedStreamsGroup objects
laid out as H16ISP's (`kH16ISPCaptureGroupVTable` in the 24B156 shared cache: a CMBaseObject with CopyProperty,
SetProperty and Finalize, and a group class of version 2 with Stop alone; the property names are H16ISP's
`getGroupProperties` table). `SupportedStreams` is the group's streams, `BaseZoomFactorsByPortType` V54's
(`synchronizedStreamsBaseZoomFactorOverrides`: 1, 1.7754, 7.63422), what CMCapture sets is kept and read back, and a
property asked that has no answer is said once (`group: no answer for X`).

The phone side: all three are fed by the phone's one logical back camera (the S25 Ultra's camera 0,
`CAM_AUTO_NORMAL_UW_W_T_MCX`: its 0.6x, 1x, 3x and 5x cameras behind one stream). The zoom of the lens in use (the
group's `SynchronizationMaster`, else the back stream whose `ZoomFactor` was set) times that lens's field of view
against the wide one (the ultra-wide 0.56, the telephoto 4.3) goes to the host as the HAL's zoom ratio
(`ONEIOS_CAMERA_ZOOM` through AppleH9CamIn's user client, `lens_zoom_send`; changes above 0.5% only), and Samsung's
own lens switching picks the physical camera, so a pinch through 0.6x, 1x, 3x and 5x keeps each camera's own
sharpness. The plug-in then crops nothing for a back lens (`crop_zoom`); with a host that refuses the zoom it crops as
before. The ultra-wide and the telephoto are listed only when the host takes a zoom (`lenses_usable`, one
`ONEIOS_CAMERA_ZOOM` of 1x at the first device creation). Boot argument `oneios-camera-lenses=0`: the back wide
camera alone, as before.

The picture the hub asks for (`hub_ask_for`): the active format's `SensorWidth` x `SensorHeight` scaled down to fit
the kernel's largest frame (`OC_MAX_WIDTH` x `OC_MAX_HEIGHT`, 4096x3072 since 2026-12-10; the host and the kernel fit it further into what they hold: "Frames up to 4096x3072, read without a copy" below), at the stream's `MaximumFrameRate`; asked
again when the stream whose picture is shown changes its format or rate (`hub_follow`). It was 1920x1080 at 30 for every
format: a 4:3 photo format got a 4:3 window cut out of a 16:9 frame (ph1, 2026-12-10: "window 1510x1080 at 204,0 of the
1920x1080 frame into 2216x1584"), the framing of a 16:9 video, upscaled. Lines: `hub (camera 1): reading frames through
AppleH9CamIn, 1440x1080 at 30 fps asked`, `hub (camera 1): asked again for 1920x1080 at 60 fps`.

One reader thread (the hub, `worker`) holds the kernel's camera and gives each frame to the streams on it (`members`):
a back lens that starts while another runs joins it without a new open, so iOS starting or stopping a slave lens
leaves no gap in the lens in use. The lens in use gets every frame; a secondary lens every frame too, unless CMCapture
set its secondary configuration (the group's `PrimaryStreamConfiguration` `SecondaryStreamConfigurationByPortType`,
`group_secondaries`, or the stream's `SynchronizedStreamsSecondaryStreamConfiguration`) with `FrameSkippingEnabled`,
then one in `PrimaryToSecondaryFrameRateRatio` (`secondary_every_of`), and none at all with `StreamingOutputsEnabled`
0 (since zm34, section "The preview at the ISP's size"). Until zm10 (2026-12-10) the others got one in ten while
the configuration we answer said every frame (the black preview was the missing capture ID, below).
A stream of the other camera (the front one) stops the hub's members first.

Lines (iOS's log): `lens: the host takes a zoom: the ultra-wide and the telephoto are listed` (or `no zoom from the
host: the back wide camera alone`), `the device made: group Back Triple Camera`, `group Back Triple Camera: the master
is Back Telephoto Camera`, `lens: zoom 3.10x of the wide (Back Camera 3.10, ZoomFactor)` (at most once a second),
`stream Back Ultra Wide Camera: joins the running camera 1 (2 streams on it)`, `hub (camera 1): reading frames through
AppleH9CamIn`, `group: no answer for X`, `group: set X`.

Built and host-tested (the Mac's device test, `tests/host-mac.sh`: 57 checks, the 2 old raw-pool failures).

What the phone boots of 2026-12-10 needed (`out/session-logs/zm2` .. `zm6`), in the order CMCapture 24B156 asks:

- **The base device's formats.** V54's back ultra-wide, telephoto and virtual devices name `baseCaptureDeviceUniqueName
  = "Back Camera"`, and their `MultiStream.FigCaptureStreamFormats` are sparse overrides of Back Camera's named formats.
  `device_stream_formats` now merges them over the base device's (`device_stream_formats_at`, `merge_entry`: a
  dictionary entry merged key by key, recursively). Without it the Camera app threw "Unknown pixel format ()" (zm2).
  Phone line: `87 of 87` and `83 of 83 resolve by CMCapture's rule (all)`.
- **Extrinsics.** `-[BWFigVideoCaptureSynchronizedStreamsGroup init...]` (`_getViewAndPoseMatrices`) reads the group's
  `Extrinsics`: `{portA: {portB: 48-byte NSData}}`, a row-major 3x4 `[R|t]` of floats from A to B. The plug-in answers
  R the identity and t the lenses' offset along y (`group_extrinsics`, `lens_place_mm`: ultra-wide -11 mm, telephoto
  +11 mm). Without it, `BWFigVideoCaptureSynchronizedStreamsGroup.m:421 err=-12783` and a black preview (zm1).
- **The largest group first.** `-[BWFigCaptureDevice copySynchronizedStreamsGroupForStreams:]` takes the first group whose
  streams pass its test against the asked streams. With Dual Wide first, the Triple device's three streams got a group
  without the telephoto. Its stream mapper then had no BW stream for it, `-[BWFigCaptureSynchronizedStreamsGroup
  setActiveStreams:]` inserted nil, and cameracaptured aborted at every start (zm3, `NSInvalidArgumentException`).
  `lens_groups` now lists Triple, Dual and Dual Wide in that order.
- **iOS 27's names.** CMCapture 24B156 reads Primary/Secondary names. CMCaptureCore still defines the old Master/Slave
  symbols, but the string "SynchronizationMaster" is gone from CMCapture. The group answers `SynchronizationPrimaryStream`,
  `PrimaryStreamConfiguration` (its `PrimaryStream` is followed as the lens in use), `PrimaryStreamConfigurationSupportedKeys`,
  `MinimumPrimaryToSecondaryFrameRateRatio` and the `MaximumNumberOfSecondary...` counts beside the old names. A stream
  answers `SynchronizedStreamsSecondaryStreamConfiguration` (kept as set; before that, `FrameSkippingEnabled` no,
  `PrimaryToSecondaryFrameRateRatio` 1, `StreamingOutputsEnabled` yes, `TimeMachineEnabled` no),
  `SynchronizedStreamsIsSynchronizationSource`, `SynchronizedStreamsBaseZoomFactorRelativeToSynchronizationSource` and
  `SynchronizedStreamsLensOcclusionDetectionEnabled`. Without the secondary configuration, `BWFigVideoCaptureStream.m:543
  err=-12787` at every start (zm4, 1416 times).
- **`DecouplePrimaryScalerFromStreaming`.** `-[BWMultiStreamCameraSourceNode initWithCaptureDevice:captureStream:]` sets
  `_supportsDecouplingPrimaryScalerOnly` when the stream lists it. A lens of a group runs with `primaryScalerDecoupled`,
  and then only that flag makes the SecondaryScaler free for its secondary preview. Without it,
  `_updateOutputIDMappingsForStreamingOutputs` found no free output ID and returned -12780
  (`BWMultiStreamCameraSourceNode.m:5198`, then `:2022`, then `:1781`), and the graph was torn down at every start (zm5).
  The stream keeps and answers it (`primary_decoupled`).
- **The group's raw pool requirements.** On a device of lenses (`isBravoVariant`), `-[BWFigVideoCaptureDevice
  _sensorRawPoolsRequirements]` asks the group, not a stream, for
  `ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements`, and enumerates the answer the way it
  enumerates a stream's: an array of requirement dictionaries. The group answers each lens's array, one after the other.
  Without it, `BWFigVideoCaptureDevice.m:8651 err=-12783` (zm5).

`out/dsc-index/CMCapture-24B156.s` is the whole CMCapture disassembly (`ipsw dsc disass --image CMCapture --quiet`).
Assert lines are `mov w7, #LINE` before `FigDebugAssert3`, and `ipsw dsc a2s` names the function. To find an assert
`X.m:N`, grep it for `#0x<N in hex>`. The selector stubs (`0x1b80xxxxx`) are named by `ipsw dsc disass --vaddr STUB
--count 4`.

## Zoom: the reader's API (2026-12-10)

```c
int oneios_camera_reader_set_zoom(oneios_camera_reader *r, uint32_t role, uint32_t ratio_milli);
int oneios_camera_control_transient(uint32_t command, uint32_t role, uint32_t value, int iokit_only);
```

`ratio_milli` is the zoom ratio x1000 (1000 = 1x, 600 = 0.6x, 3000 = 3x), clamped to `ONEIOS_CAMERA_ZOOM_MIN` (100)
.. `ONEIOS_CAMERA_ZOOM_MAX` (100000). `role` is the camera (`ONEIOS_CAMERA_WIDE` ...); 0 is the one the kernel's
session selected (with no session: the host's running, else last, camera). The kernel sends it to the host at once
(`ONEIOS_CAMERA_ZOOM`, `drivers/camera/README.md` "Zoom"); the host keeps it per role, a running stream of that camera
follows without a restart (on the phone's logical rear camera the HAL switches lenses itself), and the next start of
that camera begins there; the host clamps it to the camera's own range. 0, or -errno: -EINVAL from a kernel without
the command (or a ratio the kernel refuses), -ENODEV for a role above `ONEIOS_CAMERA_TELE5`, -ENXIO without the
camera device.

`oneios_camera_control_transient(ONEIOS_CAMERA_ZOOM or ONEIOS_CAMERA_TORCH, role, value, iokit_only)` sends one such
command through a client of its own, opened and closed around it, with no frame buffer: AppleH9CamIn's user client
(the iOS build), which hands it to the host without taking the camera from the client that streams; else, unless
`iokit_only`, `/dev/oneios-camera` (exclusive: -EBUSY while another client has it). -EBUSY when `iokit_only` and
there is no user client, -EINVAL for another command. Send a ratio only when it changes: each call is a user client
open, a command and a close.

## Frames up to 4096x3072, read without a copy (2026-12-10; booted on the S25 Ultra, zm28)

The reader takes frames up to `OC_MAX_WIDTH` x `OC_MAX_HEIGHT` (4096x3072: a 3840x2160 recording, the 4032x3024 photo
frame). What really comes is fitted by the kernel and the host into their buffers (`drivers/camera/README.md`, "Frame
sizes up to 4096x3072"); the header says the size.

- `oneios_camera_reader_select`: a kernel from before 2026-12-10 refuses a `FORMAT` above 1920x1080 with EINVAL; the reader then asks
  the same shape fitted into 1920x1080 (`oc_fit` with `OC_FRAME_BYTES_LEGACY`).
- `oneios_camera_reader_next` (the iOS build): AppleH9CamIn's selector 3 (`READ_MAPPED`) gives the header and where the
  picture lies in the frame buffers, which the reader maps once read-only (`IOConnectMapMemory64`, type 0); the
  picture stays the reader's until its next read. A kernel without it (the map or selector 3 unsupported): selector 2,
  the copy into the reader's buffer, from then on. At 4K30 that saves a 12.44 MB copy a frame (373 MB/s).
- Functions changed: `oneios_camera_reader_close` (the map), `oneios_camera_reader_select`, `reader_count` (the counters,
  shared), `mapped_next` (new), `oneios_camera_reader_next`. `OneiOSCaptureDevice.c` is unchanged by this:
  `hub_ask_for` already fits into `OC_MAX_WIDTH` x `OC_MAX_HEIGHT`, so it asks the larger sizes once built with the new
  header.
- Shipped together: `oneios_camera_reader.c` needs `drivers/camera/oneios_camera_proto.h` of the same change
  (`OC_LEGACY_WIDTH`, `oc_fit`, `OC_FRAME_BYTES_LEGACY`).
- Tests: `tests/host.sh` (`test_reader.c`: 3840x2160 and 4032x3024 taken, `OC_MAX_WIDTH`+2 refused).

## A photograph that completes: frame statistics and software JPEG (2026-12-10; host-tested, not booted)

In ph10 (`out/session-logs/ph10/ioslog.txt`) the stock Camera app's shutter did nothing. There were two causes, one for
each Live Photo setting.

- **Live Photo off: the coordinator stayed in Resolving.** `BWStillImageCoordinatorNode` asks
  `-[BWFigVideoCaptureDevice prepareToCaptureStillImageNowWithSettings:completionHandler:]` and waits for its
  completion. The device runs that request only once its own "Still Image State Machine" has left
  `WaitingForValidFrameStatistics` for `Idle`. It leaves only on a frame whose `BWFrameStatisticsByPortType` has a valid
  pts, and the statistics take that pts from the frame metadata's `OriginalPresentationTimeStamp`
  (`kFigCaptureSampleBufferAttachmentKey_OriginalPresentationTimeStamp`, a CMTime dictionary). Our metadata had no such
  key, so the machine waited for ever. Because of that, `StillImageCaptureNow` never reached the plug-in.
  - Fix: `frame_metadata` (`OneiOSCaptureDevice.c`, the shared per-frame metadata) puts the frame's own time there,
    the same `CMClockMakeHostTimeFromSystemUnits(pts)` the PixelBufferHandler gets. This is one CMTime dictionary a
    frame.
  - New key `MDK_ORIGINAL_PTS`. Functions changed: `frame_metadata` and the `md_key_names` table.
  - The still-state log (`oneios_camera_log_still_states`, `OneiOSCamera.c`) now also says the device machine's
    transitions as `still device: A -> B (asked 0x.., error N)`. Functions changed: `still_machine` (it now returns
    which machine), `say_transition` and the four `hook_to_state*` wrappers.
- **Live Photo on: the staging node's JPEGs failed.** With Live Photo on, `BWIrisStagingNode` compresses every preview
  frame with a `BWIntermediateJPEGCompressor`, whose options carry `kCMPhotoCompressionOption_RequireHardwareCodec`.
  This phone has no JPEG hardware, so every frame failed with `CMPhotoUnifiedJPEGEncoder signalled err=-16994`. The
  staging node logged `error -1`, was never ready, and `captureStillImageNow` timed out after 2 s.
  - Fix: `oneios_camera_software_intermediate_jpeg` (`OneiOSCamera.c`) acts only when CMPhoto reports no JPEG hardware
    (`CMPhotoUnifiedJPEGEncoderIsHardwareAvailable`). It wraps `-newJPEGSampleBufferFromUncompressedSampleBuffer:` and
    removes that one key from the `_compressionOptions` dictionary (`oneios_camera_jpeg_options_software`), so CMPhoto
    picks its software encoder.
  - The options are made inside the first call after each `prepareForVideoFormat:`, so the first frame of each
    compressor still asks for hardware and is lost. Every later frame is encoded.
- Tests: `tests/host-mac.sh` (`test_device_mac.m`):
  - a delivered frame's metadata has `OriginalPresentationTimeStamp` equal to the handler's time;
  - the options rewrite drops only that key, leaves a dictionary without it untouched, and accepts NULL.
- What the next boot's iOS log should show:
  - `still device: WaitingForValidFrameStatistics -> Idle` once frames flow;
  - `still: ... -> ...` past Resolving after the shutter;
  - `stream: a photograph asked for StillImageCaptureNow`;
  - `jpeg: no JPEG hardware (CMPhoto): intermediate JPEG compressors are given CMPhoto's software encoder`, then one
    `jpeg: an intermediate JPEG compressor asked for hardware JPEG ...` and no more `err=-16994` after the first frame;
  - no `BWIrisStagingNode ... error -1` run and no 2 s `captureStillImageNow` timeout.
- The heap refusal beside them (`method 2, 0xE00002C2`: FigMetalAllocator's 260 MiB shared heap over the Darwin
  virtio-gpu backend's 256 MiB buffer cap) is fixed in Turnip (`docs/gpu.md`, `turnip-darwin-virtgpu-large-bo.patch`).

## The photo's resource coordinator without an ANE (zm19, 2026-12-10; not built, not booted)

In zm19 (`out/session-logs/zm19/ioslog.txt`) every photo of the Triple camera failed -16808:
`-[BWPhotonicEngineNodeResourceCoordinator setupProcessorControllersAndMemoryResources]: Failed to setup resource
coordinator ... Failure was triggered in: 0->15`. Read in the 24B156 CMCapture:

- Step 11 makes the Photonic engine's inference controller (`BWInferenceEngineController
  initWithConfiguration:contextName:`). Its first inference is Vision's face landmarks, and Vision refuses its revision
  (`VNDetectFaceRectanglesRequestPrivateRevisionANSTModel`), so the init answers nil: `Failed to configure inference
  controller`. Its other inferences are ANE-precompiled E5 networks (the preview's `BWInferenceNode`s fail -31710 on
  them). Not fatal by itself.
- Step 15 makes the ultra-wide's intelligent distortion correction (IDC) controller. Without a deferred photo processor
  it needs the inference controller's `LowResPersonSegmentationMask` pool; there is none, and that is the fatal `0->15`.
- A still that needs inferences would then fail -73215 (`_setupProcessingStateForInferenceWithSettings:...`, no
  inference controller).

Fix: `oneios_camera_photo_without_ane` (`OneiOSInference.c`) answers off, where CMCapture decides them, IDC (the
source's support, the sink's and the settings' requests, the Photonic engine configuration's IDC port types and IDC
controller configuration: the HAL's frames are already corrected, as for GDC) and the Photonic engine's inference
controller (its configuration nil; `areInferencesRequiredByProcessorControllersForSettings:`,
`shouldProvideInferenceAttachedMediaWithSettings:`, `isInferenceInputImageRequiredForSettings:portType:` NO). The
preview's inference nodes are untouched. It wraps `setupProcessorControllersAndMemoryResources` for a lasting line,
`photo: still processing set up: resource coordinator ready|FAILED (err, ms)`. `oneios-camera-inference=1` keeps
CMCapture's answers (rollback). The next boot must show `photo: no Apple Neural Engine: ... answered off (9 of 9)`,
then on the first photo `photo: still processing set up: resource coordinator ready`, and no `Failed to configure
inference controller`, `Failure was triggered in` or `err:-16808`. Not fixed here: the same capture was also flushed
-12787 (`failed to copy TimeMachinePTSRange`, `Zero Shutter Lag capture failed due to '2'`), the stream's side.

Phone-booted in zm22 (2026-12-10): `photo: no Apple Neural Engine: ... answered off (8 of 9); not found:
portTypesWithIntelligentDistortionCorrectionEnabled` and, on the first photo, `photo: still processing set up: resource
coordinator ready (0, 29399 ms)`; no `Failed to configure inference controller` or `-16808`. Zero shutter lag is answered off
where CMCapture reads the format (`oneios_camera_no_zsl`, OneiOSCamera.c: `isZeroShutterLagSupported` and its four
siblings of FigCaptureSourceVideoFormat NO; `oneios-camera-zsl=1` keeps them; line `zsl: no time machine of past frames:
zero shutter lag answered off (5 of 5)`): no `Zero Shutter Lag capture failed` in zm22. The photo is still flushed with
-12787 30 ms after `_setupProcessing`, before the stream is asked for `StillImageCaptureNow`: not found yet.

**Video mode (zm21, zm22).** Video mode stayed on its blurred switch frame. In zm21 the graph start timed out in
`BWPhotonicEngineNode` (the resource coordinator, fixed above) and cameracaptured was killed; in zm22 the video graph
failed -12780 at `BWMultiStreamCameraSourceNode.m:5340` (`keypointDescriptorDataOutputSupported`): V54's video formats on
the Triple device use the ISP's light-source mask and keypoint descriptors for green ghost (lens flare) mitigation, and
a software ISP makes neither. `oneios_camera_no_green_ghost` (OneiOSCamera.c) answers it off where CMCapture decides it
(FigCaptureSourceVideoFormat's four green ghost getters, the connection's `videoGreenGhostMitigationEnabled`, the movie
sink's offline metadata, the source pipeline's and the source node configuration's keypoint and light-source mask
outputs; line `ghost: ... answered off (N of 10)`). Phone-booted in zm23: Video mode shows a live 16:9 preview.

**The SIGBUS at the switch from Photo to Video (zm22-zm26).** cameracaptured died with `Data/Stack execution not
permitted ... protections were read-write` at each switch (zm11: at the switch to the front camera). The kernel's exception
dump (`boot-args-add=sheng-exc-name=cameracaptured`) named it: `lr` was our hub thread's handler call in `deliver_locked`,
`x0` the null object. When the graph stops, `-[BWMultiStreamCameraSourceNode _unregisterStreamOutputHandlers]` sets each
output's `PixelBufferHandler` to `NSNull`, not to nothing, and the hub called it as a block. `handler_keep` now keeps a
handler only when it is a block (`_Block_copy`), and takes it away otherwise (line `<output>: its handler is taken away (a
NSNull, not a block)`). Phone-booted in zm26: Photo to Video and back with no crash.

**The photo (zm23-zm26).** On the Triple camera CMCapture asks the lens group, not a stream, for `StillImageCaptureNow`;
the group did not list it, so `-[BWFigCaptureSynchronizedStreamsGroup _setProperty:value:]` answered -12787 itself. The
group now lists it and `group_still_now` hands each named lens its options (line `group Back Triple Camera: a photograph
asked of Back Camera`). The StillImage output's configuration names no `BufferPool`, so a pool of ours is made at the
configuration's size, else the sensor's (`StillImage: no pool of the graph's in the configuration (1 keys): a pool of ours,
4224x3024 '420f'`). Phone-booted in zm24: `stream Back Camera: the photograph is given`, BWStillImageCoordinatorNode
receives it and posts `IrisDidCaptureStillImage`. The Photonic engine then fails (-6680 for a pixel buffer pool with no
CoreVideo description, NRF not prepared, -73343): not fixed yet.

**The Photonic engine's compressed output (zm24, zm26).** The -6680 is a compressed pixel format: CMCapture's platform
table says H18/H19 (iPhone18,2) has universal lossless and lossy buffer compression, so `-[BWPhotonicEngineNode
didSelectFormat:forInput:]` adds the compressed variants of `420f` (`&8f0`, lossy) to its output, and the NRF
processor's output buffer comes from that output's pool; CoreVideo registers those formats only when MobileGestalt's
GPU answer has `universal-buffer-compression`, which this GPU does not. `_prepareProcessorForProcessingType:` then gave
up before `prepareToProcess:` (no "Processor set up" line), and NRFProcessorV4 had no processor (-73343).
`oneios_camera_no_buffer_compression` (OneiOSCamera.c) answers `FigCapturePlatformSupportsUniversalCompression` and
`...UniversalLossyCompression` off, by clearing the static byte each exported getter reads, only when CoreVideo describes
neither `&8f0` nor `&8v0` (line `compression: CoreVideo has no '&8f0' here: ... (lossless 1 -> 0; lossy 1 -> 0;
)`; rollback `oneios-camera-compression=1`). The `originalWidth` and `aspectRatioEnforcedFullRect` asserts before it are
not fatal (the coordinator's `dimensionsByResolutionFlavorByPortType` has no Back entry for flavor 0, and it falls back to
the asked dimensions). Booted in zm28: `compression: CoreVideo has no '&8f0' here: ... (lossless 1 -> 0; lossy 1 -> 0; )` in
every cameracaptured; whether NRF now prepares is not seen yet (the shot of zm28 timed out first, frames at about one a
second, below).

**The front camera (zm26).** Switching to the front camera aborted cameracaptured (`Can't add a nil node` after
`BWVideoDepthInferenceConfiguration.m:603`): its depth would be inferred by the AppleDepth network, which is not installed
and needs the ANE. `oneios_camera_no_inferred_depth` (OneiOSCamera.c) answers the depth type 0 on the device, the camera
source pipeline and its configuration (line `depth: ... asked depth type N: answered 0`; rollback `oneios-camera-depth=1`).
Booted in zm27: the device asked depth type 4 and got 0, yet the front camera still aborted (`BWVideoDepthInferenceConfiguration.m:218`,
then `no format provided`): only `-[BWFigVideoCaptureDevice depthType]` exists in 24B156 (the line `depth: no -[...
depthType] here` names the other two). So the formats also say they deliver no depth: `FigCaptureSourceVideoFormat`
`isStreamingDepthSupported`, `isStillImageDepthSupported` and `isStreamingDepthOnlyPrivatelySupported` answer NO and
`supportedDepthDataFormats` nil (line `... the formats deliver no depth (4 of 4)`). Booted in zm28: no abort any more; the
front camera still shows no picture (`BWVideoDepthInferenceConfiguration` `scaleDescriptorFormat` assert, not fatal): open.

**The flip button's -12780 (zm28, zm58).** Tapping the Camera app's flip button failed the session -12780 (2282 times in
zm28): `FigCaptureSessionConfiguration.m:3006`, in `-[FigCaptureSourceConfiguration initWithXPCEncoding:clientAuditToken:]`,
asserts `format` when the client's `depthDataFormatUniqueID` names no format of the required format's
`supportedDepthDataFormats`, which the hook above answers nil. The client saw one: `-[FigCaptureSourceVideoFormat
copyXPCEncoding]` sends a copy of the format's dictionary and rebuilds `SupportedDepthDataFormats` only where the getter's
count is above 0, so the raw dictionary's depth formats (the front 4032x4032 format's still-image-only depth) reached the
Camera app, which asked one. Fixed (`no_depth_formats_sent`, OneiOSCamera.c): the wrapper of
`initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:` (the one that takes cinematic stabilization out) now also
takes `SupportedDepthDataFormats` out of each format's dictionary, so server and client agree there is no depth (line
`depth: a format's depth data formats taken out: ...`, once); a guard on `initWithXPCEncoding:clientAuditToken:` takes a
configuration that still names a depth format without it (an `xpc_copy` of its encoding without `depthDataFormatUniqueID`;
line `depth: a source configuration asked depth format ...`, the first and every 64th). At load: `depth: the formats'
depth data formats are not sent to the Camera app (format dictionaries trimmed); a configuration asking one is taken
without it (guarded)`. Rollback: `oneios-camera-front-depth-formats=1` (or `oneios-camera-depth=1`, every depth hook).
The `is missing formats` lines are the ProRes RAW formats left out by design (`btp2`): not fatal, left. The front picture
itself is HAL camera 1 through hub camera 2, turned 270 (`frame_turned`), which iOS mirrors. Built on the Mac 2026-12-10
from HEAD 5cfafc2e plus this change as `out/camera-front` (`H9ISP.mediacapture` CDHash
`069c3f9698a82c969617b4dfbfa2f153e09882d7`, sha256 `20d481e63aad5619b620956ab7cc99a9fc8b399b3997360fedb2b0c503b47b07`;
`H9ISP.gpuaddon` sha256 `b210acc23d6bc73236c8c1d4207d9a304f86f68413696ab9233db36bfd61c9b9`); `tests/host.sh` passes, and
`tests/host-mac.sh` has the same 2 Bayer pool failures (`test_device_mac.m:122`) with or without this change. Not booted.
Proof lines on the next boot (tap the flip button): cameracaptured's `depth: the formats' depth data formats are not sent
... (format dictionaries trimmed) ... (guarded)` and `depth: a format's depth data formats taken out`; no
`FigCaptureSessionConfiguration.m:3006` and no -12780; `hub (camera 2): reading frames`; xnuhost's `hal: camera 1 (front)`.

**The ultra-wide's and the telephoto's sensor IDs (zm28).** The recording never started because every video frame was
dropped: those two streams had sensor ID 0 (`csu_createResolvedStreamFormatsDict: Unexpected sensor ID (0x0000)`), so
`FigMotionGetCameraCharacterizationData` took the legacy lens path, failed -12783, and the motion attachments processor
(one for all the ports) was never made (`MotionAttachments: 1. error -12783, setup SBP`). V54's `CameraSetup.plist` keeps
`DefaultSensorIDs` under `TuningParameters`: `sensor_id_for` now looks there too, and the fallbacks are V54's own
(ultra-wide `0x0972`, telephoto `0x0973`). Booted: `the device made: stream 2 Back Ultra Wide Camera (26 formats, sensor
0x0972)`, `stream 3 Back Telephoto Camera (25 formats, sensor 0x0973)`, and no `Unexpected sensor ID` line.


### Learned NR and Deep Fusion off (2026-12-10, zm32-zm33)

With the photo's Metal buffer answered (`docs/gpu.md`, "The still photo's output buffer"), zm32's still reached NRF:
`Setting up processor with processing type '7'`, `Add frame`, then `LearnedHRNRProcessor addFrame: bindTexture is nil`
and `Emitting error '-1'`; no photo was saved. `-[LearnedHRNRProcessor addFrame:]` (NRFV4) reads the frame's
`BayerPattern` and binds plane 0 as `R16Float` (`bindPixelBufferToMTL2DTexture:` with pixel format 25): it works on a
RAW Bayer frame. Ours is the YUV still (4224x3024 `420f`, 4224-byte rows), so the texture was refused (`a texture at
offset 512, rows 4224 bytes apart, does not lie in whole texels`). Learned NR and Deep Fusion are neural networks of the
ANE (their E5 networks fail here, as the preview's do), so `OneiOSInference.c` answers them off where CMCapture decides:
`-[FigCaptureSourceVideoFormat isLearnedNRSupported]` and `isDeepFusionSupported` answer NO, and the `learnedNRMode`
getters (`BWFigVideoCaptureDevice`, `BWPhotonicEngineNodeConfiguration`, `BWNRFProcessorControllerConfiguration`,
`BWUBNRFProcessorControllerConfiguration`, `BWUBNodeConfiguration`) answer 0. NRF's other noise reduction is kept,
and the HAL's frames already carry the ISP's own (the preview template's fast mode). `oneios-camera-inference=1` keeps
CMCapture's answers. Line: `photo: no Apple Neural Engine: the Photonic engine's inference controller, IDC, learned
NR and Deep Fusion answered off (13 of 16)` (24B156: two of the `learnedNRMode` getters and the IDC port types are not
there). zm33: NRF set up with `processing type '1'` (7 before), no `bindTexture is nil`, and `BWCMPhotoEncoderManager
closeContainer: ... (err:0)` for the photo; the session ended before the HEIC reached the library (next boot: wait for it).

### The photograph's bracket (2026-12-10; booted zm35)

zm34 (learned NR off, 84082c74) set NRF up with `processing type '1'`, gave our still to `UBProcessorV4 addFrame:`, then
waited: `Still image capture of type ... did not complete in 3.00 seconds (captureID:15)`, `Received error -16800`, no
photograph. iOS's request is a Smart HDR one: StillImageCaptureNow carries `PreBracketFrameCaptureParams` (one frame
before the bracket, `DeliverOnStreamingOutputs = 1`) and `UnifiedBracketedCaptureParams` (the bracket, one dictionary
a frame with its `ExposureType`). CMCapture finds each frame it gets by the frame's metadata:
`-[BWStillImageCaptureStreamSettings captureFrameInfoForFrame:]` takes a frame with `PreBracketingFrame` as number 0 and
any other by `BracketedCaptureSequenceNumber`, and `-[BWFigVideoCaptureDevice _ubStillImageCaptureSettingsWithSettings:...]`
numbers the frames it expects from 0 (the pre-bracket frame) and the bracket from 1. Our one untagged frame was read as
number 0, so the bracket's frames never came. Now the plug-in reads the request (`still_plan_of`, `ocf_still_plan` in
`oneios_camera_formats.c`, host-tested in `test_formats.c`), queues each frame for the output it goes to (the pre-bracket
frame on the streaming outputs, the bracket on StillImage, one camera frame each, in order) and tags it
(`PreBracketingFrame`, `BracketedCaptureSequenceNumber`). A request with neither key is one untagged frame, as before;
the frames not given when a graph stops are dropped. The bracket's frames are the same exposure for now (the HAL's
repeating request): Smart HDR's EV- frame needs the helper to ask the HAL for a shorter exposure (next). Lines:
`stream Back Camera: a photograph of 4 frames asked: a pre-bracket frame on the streaming outputs, 3 on StillImage (the
bracket's exposure types ...)`, `the photograph's pre-bracket frame is given on the streaming outputs`, `the
photograph's frame N is given (..., M more)`. zm35: `a photograph of 5 frames asked: a pre-bracket frame on the streaming
outputs, 4 on StillImage`, then CMCapture named them (`Received still image buffer from Back for StillImage(StillImage):
B1 (Back)` .. `B4`, zm34 had an untagged `SF`) and discarded each (`Discarding still image buffer ... B1`):
`-[BWFigVideoCaptureStream sourceNodeShouldDiscardStillImageSampleBuffer:sensorRawOutput:]` keeps a frame on a YUV
output only when its frame info's flags have bit 60 or 61, and the bracket's are flagged for the sensor-raw output (the
Photonic engine's RAW input went live): iOS asks the bracket as Bayer RAW. Next: a YUV bracket (or the RAW one).
The 4 frames took 7 s to come (the hub scaled each 12 MP frame into the preview first, 0.7 s a frame).

### The photograph's bracket in YUV, the soft ISP kept (2026-12-10; the first try booted in zm36, this one host-tested, not booted)

Why zm35's bracket was RAW-only, read in the 24B156 CMCapture: the iPhone18,2 model plist gives the back camera
`softISPSupported` (`_csu_createVideoCaptureSourceInfoForCaptureDeviceFromModelSpecificPlist`): Apple's ISP hands Bayer
frames and the GPU's soft ISP (`BWSoftISPProcessorController`, set up in zm35) makes the picture. From
`-[FigCaptureSourceAttributes softISPSupported]`, `_FigCaptureSoftISPEnabled` and
`_captureSession_createCameraSourcePipelineConfigurationFromParsedConfiguration` turn on the source pipeline's
`softISPEnabled` and `sensorRawStillImageOutputsEnabledIfAvailable`; `-[FigCapturePhotonicEngineSinkPipeline
_buildStillImageSinkPipelineWithConfiguration:...]` then calls `-[BWFigVideoCaptureDevice
setSensorRawStillImageOutputsEnabled:]` (and `-[BWPhotonicEngineNode initWithNodeConfiguration:captureDevice:]` makes
its `RAW input` from the getter), and the device's soft ISP mode puts bit 2 in every still's capture flags
(`_ubResolveStillImageCaptureFlagsForCaptureType:...`). `-[BWFigVideoCaptureDevice
_ubEnabledOutputsForCaptureFlags:captureType:baseCaptureFrameFlagsOut:...]`, a direct method reading the setter's ivar,
gives each bracket frame `EnabledOutputs = 1` (the sensor-RAW output only) and RAW frame flags (bit 62) when the RAW
still outputs are on and bit 2 is set; `EnabledOutputs = 2` and YUV flags (bit 60) when bit 2 is clear; no
`EnabledOutputs` and YUV flags when the RAW still outputs are off. `sourceNodeShouldDiscardStillImageSampleBuffer:` keeps
a frame on StillImage only with a YUV flag.

The first try (ea8e388c, booted in zm36) answered `softISPSupported` NO. The bracket became YUV (`enabled outputs
2,2,2,2`; the RAW still outputs stayed on), but without the soft ISP NRFV4 sized no Metal memory (`NRF Fig assert:
"currentMemInfo.sharedMetalBufferSizeRequested > 0" at NRFProcessorV4.m:1379`, then `NRFProcessorV4.m:1218 err=-4`), the
resource coordinator failed (`Failure was triggered in: 0->1`, 10 s) and every photo failed -16808. NRFV4's tuning
reader (`PlistCommon interpolate_with_gain: no entries in table!!`) found 123 empty tables there against 74 in zm34 and
zm35, where the coordinator set up: the non-soft-ISP NRF reads tuning this sensor's tables do not have (which keys was
not traced).

The fix now (`oneios_camera_photo_yuv_bracket`, `OneiOSInference.c`) keeps the soft ISP and the Photonic engine's RAW
input as iOS sets them, and only BWFigVideoCaptureDevice's own still decisions see the RAW still outputs off:
`setSensorRawStillImageOutputsEnabled:` keeps the asked answer and stores NO in the ivar, and the getter answers what
was asked. Every reader of that ivar is a BWFigVideoCaptureDevice still method (`_ubEnabledOutputs...`,
`_ubResolveStillImageCaptureFlags...`, `_ubStillImageCaptureSettingsWithSettings:...`, `_ubAdaptive...`,
`_ubAddSensorRawOutputBuffersToStillImageCaptureOptionsIfNeeded:...`, `_addCoreMediaMetadataAttachments...`): a bracket
frame then gets no `EnabledOutputs` and YUV flags, and no RAW buffers are attached to a capture. The getter's readers
(the Photonic engine's init, BWStillImageCoordinatorNode's responsive shutter and worst-case buffer count) see the
outputs on, as in zm34-zm35. Whether the Photonic engine processes a YUV bracket with capture-flag bit 2 (soft ISP) set
is the open question; zm34's one YUV frame (taken as the pre-bracket frame, YUV-flagged) did reach `UBProcessorV4
addFrame:` with the soft ISP on. Making Bayer frames instead was weighed and not done: a 12 MP pass a frame, and the
soft ISP would then need sensor tuning and calibration this phone does not have.

Lines: at load `photo: a photograph's bracket in YUV: BWFigVideoCaptureDevice's own still decisions see the sensor-RAW
still outputs off, ...`, at the first graph `photo: the sensor-RAW still outputs asked on: the Photonic engine sees them
on (its RAW input, as zm35), the device's still decisions off ...`. The plan line says each bracket frame's
`EnabledOutputs` (`(the bracket's exposure types 0,0,0,0; enabled outputs -,-,-,-)`, `-` for none: StillImage), and
frames asked on the sensor-RAW output only are said (`stream Back Camera: N of the bracket's frames are asked on the
sensor-RAW output only (Bayer): ...`). Rollback: boot argument `oneios-camera-raw-bracket=1` keeps CMCapture's own (line
`photo: oneios-camera-raw-bracket=1: ...`; the bracket is then RAW-only and discarded, as zm35). What proves it on the
phone: `photo: CMCapture` no longer asked about a soft ISP; `setupProcessorControllersAndMemoryResources` done with
`BWSoftISPProcessorController` among the controllers (as zm35, no `Failure was triggered in`); `enabled outputs
-,-,-,-`; `Received still image buffer ... B1 (Back)` with no `Discarding` after it; UB/NRF processing lines;
`Delivering still image ... err:0`; the photo in the library (assetsd).

zm38 (0b47dfef) booted it: `photo: the sensor-RAW still outputs asked on: ...`, `resource coordinator ready (0, 16308
ms)`, `enabled outputs -,-,-,-`, and B1..B4 received with no `Discarding` (13:43:13.96, 14.35, 14.73, 14.89: all four
within 0.93 s), `UBProcessorV4 _registerImages:` and `addFrame:`. The photograph still failed, `Delivering still image ...
err:-12780`, for want of GPU memory: at 13:43:11.71, while NRF/UB prepared, `native-metal: newBufferWithIOSurface: the
import of surface 9 (18301312 bytes) refused` (UB's 4032x3024 output as an MTLBuffer; `vkAllocateMemory failed: A device
memory allocation has failed` all through that window, the preview's rotations failing -12914 too), then
`UBProcessor Fig assert: "_outputAsMTLBuffer" at bail (UBProcessorV4.m:304)` (-73465), and NRF finished the bracket with
-12780. cameracaptured held 1439+595 MiB of GPU memory (zm35, the same Photonic engine setup: 757+495), 42 own buffers
of 32-64 MiB against 20; none of zm33-zm36 had a refused import. The still path's own setup is the same as zm35's
(the soft ISP and RAW input kept); where the extra GPU memory goes is not traced here (a guess: the hub's wired buffers of 5e21d858, fixed on the hub's side).

### CMCapture's graph timeout: 60 s (2026-12-10; host-tested, not booted)

zm38's restarted cameracaptured[388] trapped itself (`sheng-exc: ... exception type=0x6`, EXC_BREAKPOINT) after
`-[BWGraph _waitForStartOrCommitToComplete]: Timed out while waiting on graph start after waiting 10s`, the
PhotonicEngine node's inputs not live (`liveConfigurationID:0 didBecomeLive:0`): `-[BWGraph
initWithConfigurationQueuePriority:]` gives every graph 10 s to change state (60 s only in deferredmediad at a low QoS),
`-[BWGraph _graphStateTransitionTimeout]` makes it the deadline of `_waitForSourceNodesToStart`,
`_waitForStartOrCommitToComplete`, `stop:` and `stopSources:`, and `_attributeGraphTimeoutWithStopping:` traps to name
the late node. A cold Photonic engine setup takes 16 s here (`resource coordinator ready (0, 16308 ms)`; 2.9 s warm).
`oneios_camera_graph_timeout` (`OneiOSInference.c`) raises the init's answer to at least 60 s (deferredmediad's own slow
value) and keeps `setGraphStateTransitionTimeoutSeconds:` (captureSession_stopGraph sets 30 s for a while) from lowering
it below that; a real hang is still caught, later. Lines: `graph: every BWGraph gets at least 60 s to change state
(CMCapture's 10 s)` at load, `graph: CMCapture's graph state timeout 10 s -> 60 s ...` at the first graph. Rollback:
`oneios-camera-graph-timeout=apple`. What proves it: no `Timed out while waiting on graph start after waiting 10s` and no
`sheng-exc: cameracaptured` on a cold start whose coordinator takes more than 10 s.

### cameracaptured's memory in PHOTO mode, named; a photograph's pools made when used (2026-12-10, zm41; booted zm43, c1737906)

zm41 (the GPU heap at about 4 GiB since 1e172cce) ran out of guest RAM instead: the guest has 5129 MiB and every GPU blob
is a udmabuf over it. With the Camera in PHOTO mode and no photo asked, cameracaptured's own GPU memory (Turnip's BOs:
Metal heaps, buffers and textures) went 51 MiB -> 899 MiB in the Photonic engine's setup (15:48:09-14), then 1283
(15:48:34), 1439 and 2015 MiB (15:48:55, `oneios-gpu-kinds: cameracaptured own task 107 (2015 MiB)`; `<64 60` blobs of
32-64 MiB, `<8 87`), beside 369 MiB of IOSurfaces imported and the shared external memory resource (`Using shared emr:
260.0 MB (12:231.5 MB, 6:260.0 MB, 15:65.0 MB ...)`, the `other 3 (320)` wired blobs). The guest's wired memory reached
3489 MiB, memorystatus available 982 MiB, and jetsam killed the Camera (`killing_top_process pid 325 [Camera]
(vm-pageshortage ...)` at 15:48:58). zm39 and zm40 show the same steps, then a plateau (zm39: 883 -> 1425 MiB own, flat
for a minute), so it is the Photonic engine's demand, not a leak in time.

Read in the 24B156 cache: CMCapture's processor controllers (`BWNRFProcessorController, BWDeferredCaptureController,
BWPhotoEncoderController, BWSoftISPProcessorController, BWSWFRProcessorController, BWRedEyeReductionController` in zm41)
take their Metal memory from CMImaging's FigMetalAllocator: `-[FigMetalHeapAllocator setupWithDescriptor:]` makes one
`newHeapWithDescriptor:` of the descriptor's `memSize` (wired when `wireMemory`: options | 0x600000, the bits our
runtime makes the heap without), `-[FigMetalBufferAllocator setupWithDescriptor:]` one buffer (or one over an external
buffer). Their `purgeResources` does nothing in iOS 27, so each heap keeps its size for the session.
`-[BWPhotonicEngineNodeResourceCoordinator _allocateMetalHeap:...]` sets them up, the shared one labelled
`FigMetalAllocatorBackend-Shared-PhotonicEngine`. The pixel buffer pools (`BWPixelBufferPool`, IOSurfaces) are made
whole ahead: `preallocate` and `preallocateWithCompletionHandler:` call `CVPixelBufferPoolPreAllocate` for the full
capacity, sized for the worst case. One of them is certain waste here: `-[BWFigVideoCaptureDevice _updateSensorRawPools]`
makes and preallocates `%@_SensorRawBufferPool_%u` for the sensor-RAW still outputs (zm41: `capacity of 3`, 4224x3024
Bayer, about 73 MiB), which the YUV bracket never fills. Which controller holds which heap, and its size, is not in any
log: these logs only give the totals above.

`oneios_camera_memory` (`OneiOSInference.c`) names it from now on, and makes a photograph's pools when used:
- `memory: Metal heap 'LABEL' N MiB (wired): the camera's Metal allocators T MiB in K` for each FigMetalAllocator heap
  or buffer (`over an external buffer (no new memory)` or `FAILED` when so);
- `memory: Metal texture|buffer|heap N MiB (WxH format F) from IMAGE+0xOFFSET: big Metal resources outside the
  allocators ...` for each Metal resource of 16 MiB or more made on the device directly (its caller: an offset from the
  image's header in the dyld cache; the device's methods are hooked once the first allocator has set up);
- `memory: pool 'NAME' WxH 'FMT' x CAP = N MiB: the pools T MiB in K` for each pool of 1 MiB or more (an estimate from
  the format: planes, not padding);
- `memory: after the still processing setup: Metal allocators ..., big Metal resources outside them ..., pools ... (...
  not made ahead)` after each `photo: still processing set up` line;
- the cut: a pool of 10 MP or more (a photograph's buffers: 4224x3024, the sensor-RAW pool) is not made ahead:
  `preallocate` answers 0 and `preallocateWithCompletionHandler:` calls its handler with 0 on a global queue, as
  CMCapture's own does, and the buffers are made by the pool when first used. `memory: a pool of WxH 'FMT' x CAP not
  made ahead (N MiB; T MiB so far) ...`. The preview's and the movie's pools (8.3 MP at 4K and less) are made ahead as
  before. Rollback: `oneios-camera-pool-ahead=1`.
At most 200 `memory:` lines a process, then every 32nd. Built on the Mac (`oneios-tool build guest camera`; `host-mac.sh`
57 checks, the 2 known `test_device_mac.m:121` failures), not booted. The cut saves at least the sensor-RAW pool (about
73 MiB of wired IOSurfaces) and whatever capacity a photograph's pools hold beyond what a photo uses; it does not touch
the Metal heaps, which are most of the 2 GiB. The next step, once a boot names the heaps: answer smaller sizes or fewer
frames where a heap is sized for a path this device does not take (to be read from the boot's `memory:` lines).

What proves it on the phone: `memory: the camera's Metal allocators and pixel buffer pools are said (5 of 5 hooks)` (6 of 6 since the change below) at
load; `memory: Metal heap ...` lines during the setup whose MiB add up to `oneios-gpu-kinds: cameracaptured own task`;
`memory: a pool of 4224x3024 ... not made ahead` (the sensor-RAW pool); a photo that still completes
(`Delivering still image ... err:0`); and `oneios-gpu-kinds: cameracaptured` wired IOSurface MiB and `oneios-mem: ...
wired` lower than zm41's at the same step.


#### zm43: the inventory booted, the wire limit, and pool capacities cut (2026-12-10; booted zm45, 01fc1185)

zm43 booted c1737906: every `memory:` line appeared, the Camera was not killed, and the photograph went plan (5
frames) -> B1 -> `nrfp_addFrame` -> `UBProcessorV4 addFrame:`, then `Skipped adding frame number 2..4 of 4
(requestErr:-73247)` and `Delivering still image ... err:-12780` (16:15:06). Just before it: `FigWiredMemory mlock()
failed ... errno=35, length=17244160` (16:15:01).

The wire limit, read in the kernel's xnu-12377 (`osfmk/vm/vm_kern.c` `kmem_set_user_wire_limits`, `vm_map.c`
`vm_map_preflight_wire_space`): `vm_global_user_wire_limit` = `vm_per_task_user_wire_limit` = max_mem x
`wire_limit_percents[log2(bit_floor(max_mem)) - 32]`; with `hw.memsize 5300 MiB` the floor is 4 GiB, index 0, 80%
(CONFIG_JETSAM): about 4240 MiB. mlock (user wiring) checks the task's own mlocked bytes against it (small here) and
`size + ptoa(vm_page_wire_count + vm_lopage_free_count)` against the global one, which counts every wired page: the
kernel's, the GPU blobs' and the IOSurfaces'. `oneios-mem` wired was 3691 MiB at 16:14:45 and 4504 MiB at 16:15:16, so
the 16.4 MiB mlock failed on the global limit (KERN_RESOURCE_SHORTAGE, EAGAIN). Raising the limit would not help:
free memory was 29 MiB at that point. The cure is less memory.

What the inventory says (PHOTO graph, 25 pools, 16:14:14-16:14:31): the pools' capacity was 1099 MiB, the only one
preallocated the sensor-RAW pool (now made when used), the Metal allocators 272 MiB (the 260 MiB
`FigMetalAllocatorBackend-Shared-PhotonicEngine` heap, `VCP_FigMetalAllocator` 10, Disparity 2), and no Metal resource
of 16 MiB or more made on the device. Yet cameracaptured's own GPU memory went 681 -> 2095 MiB (16:14:24 -> 16:15:07)
with its 32-64 MiB blobs (18 -> 62) in step with the IOSurfaces it imported (30 -> 77). The runtime makes a texture over
a two-plane YCbCr surface as an RGBA16Float image of its own (rt patch 0011, `Buffer::new_ycbcr_texture`, 8 bytes a
pixel) and other surface textures as shadows when their rows do not suit the GPU: memory per surface textured, made
outside every hook above. Which kinds those are is the new lasting line's job (a guess until it is booted).

The changes (`OneiOSInference.c`):
- `memory: Metal textures over IOSurfaces 'FMT' WxH plane P as format F TWxTH (two-plane: the runtime converts it into
  an own RGBA16Float image, N MiB each): S surfaces, T textures`, once a kind and at 2, 4, 8, ... surfaces of it
  (`-newTextureWithDescriptor:iosurface:plane:` on the Metal device);
- the pools' totals are now live (`-[BWPixelBufferPool dealloc]` takes a torn-down graph's pools out): `pools N MiB in
  K live (M MiB in J made in all; ...)`;
- pool capacities cut for paths this device does not take; each said once a pool, `memory: pool 'NAME' WxH 'FMT'
  capacity A -> B (N MiB less at most[, back-pressured]): WHY`. A capacity is the pool's MinimumBufferCount (with
  MaximumBufferAge 0 every buffer it made stays), its back-pressure count and what preallocation makes, so the saving
  is real only where the pool fills:

| Pool (zm43) | Capacity | Why |
|---|---|---|
| `YUV SoftISP output pool` 4032x3024 'hf20' | 8 -> 2 | the soft ISP gets no RAW frame from the YUV bracket (kept: NRF's setup needs it, zm36) |
| `SoftISP output pool (b64h)` 4032x3024 | 7 -> 2 | the same |
| `PhotonicEngine:DemosaicedRaw` 4032x3024 'hf20' | 2 -> 1 | no RAW frame to demosaic |
| `DeepFusion deferred synthetic intermediate pool`, `... fusion map pool`, `Deep Fusion synthetic ...` | 2-3 -> 1 | Deep Fusion is answered off |
| `*_StillImage_BufferPool` 4032x3024 'xf20' | 5 -> 4 | the bracket asks 4 frames on StillImage (filled from the plug-in's own pool) |
| `BWPreviewStitcherNode:PrimaryFormat` 1180x2556 | 15 -> 10 | CMCapture's own count for this node in the movie graph |

  At most 420 MiB of capacity less. The video graph's `Back_PrimaryScaler_BufferPool` (x53) is the movie's and left
  alone. Rollback: boot argument `oneios-camera-pool-caps=0`.
Host-tested (`tests/host.sh`, check-invariants), built on the Mac (`host-mac.sh`: the 2 known `test_device_mac.m:121`
failures), not booted. Not settled: the photograph's `requestErr:-73247` on frames 2-4 came 3 s after the failed
mlock and has no proven link to memory; if it stays with the memory lower, it is its own fault.

What proves it on the next boot: `memory: ... (%d of 6 hooks) ...; pool capacities cut for the paths not taken here`;
the `capacity A -> B` lines; `memory: Metal textures over IOSurfaces ...` lines whose MiB account for
`oneios-gpu-kinds: cameracaptured own task`; `oneios-mem: ... wired` staying under about 4240 MiB; no `FigWiredMemory
mlock() failed`; and `Delivering still image ... err:0`.

**Booted in zm45** (01fc1185 with c1737906, `out/session-logs/zm45`): no `FigWiredMemory mlock() failed` (zm43: 1), no
jetsam kill of the Camera or cameracaptured, the cuts said (`memory: pool 'Back_StillImage_BufferPool' 4032x3024 'xf20'
capacity 5 -> 4 (34.9 MiB less at most)`, `memory: after the still processing setup: Metal allocators 272 MiB in 3, ...
pools 759 MiB in 23 live (...; capacities cut in 7 pools, 365 MiB less ...)`), and xnuhost's `oneios-gpu-clients: ...
cameracaptured 1771+671 MiB`. The photograph still failed, in NRF (next section). zm49 and zm51 (with the GPU
helper's memory fixes) kept 0 mlock failures and no kills.


#### The photograph's NRF: the frames' sensor ID (2026-12-10, zm43/zm45; booted zm49 and zm51, 284a215e)

zm45 (camera-mem2: no wire-limit failure, no jetsam kill) still ended each photograph -12780: B1 reached the Photonic
engine on its YUV input, `UBProcessorV4 _registerImages`, `nrfp_addFrame: Set reference frame index to 0`, `Add
frame`, then no `Added frame number 1 of 4`, and frames 2-4 `Skipped adding frame number N of 4 (requestErr:-73247)`,
`_processUBFusion`, `BWPhotonicEngineNode.m:9141 (err=-12780)`. Read in the 24B156 cache (NRFV4 and CMCapture):
`nrfp_addFrame` stores the answer of the processor's addFrame: as the request's error and skips every later frame of
a failed request; -73247 is set in one place, `-[UBProcessorV4 requestTuningParametersIfNeeded:cfp:]`, which looks the
frame's tuning up by the frame metadata's `kFigCaptureStreamMetadata_SensorID` in `_tuningParams` and
`_tuningParamsPlist`, whose keys are CameraSetup's DefaultSensorIDs read as numbers (`-[NRFProcessorV4 getOptions:]`,
NSScanner, NSNumber). The plug-in's frames had no SensorID (only the stream's ModuleInfo had one), so both lookups were
nil and every photograph failed there. `+[FigCaptureCameraParameters sensorIDStringFromMetadata:]` reads the same key
as a number.

Fix (`frame_metadata_base`, `OneiOSCaptureDevice.c`): every frame's metadata carries SensorID, the stream's ModuleInfo
sensor ID (zm45: Back 0x0903, Back Ultra Wide 0x0972, Back Telephoto 0x0973, Front Ultra Wide 0x0914). Line, once a
format: `stream Back Camera: frame metadata for format N: ..., sensor ID 0x0903, ISPMotionData each frame`. Rollback:
boot argument `oneios-camera-frame-sensor-id=0`. What proves it: `Added frame number 1 of 4` and `2 of 4` .. `4 of 4`
with no `requestErr:-73247`, the `UBProcessor` `GGM is < ... >` line, and `Delivering still image ... err:0`. If the
photograph then fails later in NRF, that is the next fault.

The bracket's timing in zm45: the hub was asked again for 4080x2920 at 16:30:08.217 (the photograph's mode); frame 1
came 2.32 s later (10.533), frames 2, 3 and 4 0.66, 0.55 and 0.52 s apart (11.189, 11.736, 12.253): 4.0 s for the
bracket, against the preview's 1.4 fps at that time.

**Booted in zm49 and zm51** (284a215e): `stream Back Camera: frame metadata for format 19: ... sensor ID 0x0903, ISPMotionData
each frame` (Back Ultra Wide 0x0972, Back Telephoto 0x0973). The sensor's tuning was then found (zm51: `GGM is < (1) >`), and
the photograph stopped one level down, next section.

#### zm49: the sensor's tuning found, the tone curve picks the capture type (2026-12-10; booted zm51, ba3c3329)

zm49 (camera-nrf, 284a215e) proved the SensorID line (`frame metadata for format 19: ... sensor ID 0x0903`; UW
0x0972, Tele 0x0973) and moved the fault one level down: after `nrfp_addFrame: Add frame` came `<<<< UBProcessor >>>>
Fig assert: "_nrfPlist->denoiseAndSharpening" at bail (UBProcessorV4.m:1111)`, then the same three `requestErr:-73247`
and `Delivering still image ... 4032x3024 err:-12780`. So the sensor lookup in `requestTuningParametersIfNeeded:cfp:`
now succeeds; what misses is the capture type inside that sensor's tuning. Read in the 24B156 cache and the guest
image:

- The tuning: CameraSetup.plist's per-sensor dictionary (`TuningParameters.PortTypeBack.0x0903`) has no NRF keys of
  its own; its `IQTuning` names `BackWide-IQTuning.plist` (BackSuperWide-, BackTele-, Front- for the others, all in
  `CMCapture.framework/V54/`), whose `NRFParameters.NRFParameters` has DenoiseAndSharpening, NoiseModel, Fusion,
  ToneMapping, ... each keyed by capture type. `-[NRFProcessorV4 getOptions:]` builds `_tuningParams` per sensor from
  DefaultSensorIDs (NSScanner hex to NSNumber), so the frame's SensorID number (an NSNumber of 0x0903, as sent) is the
  right type and key; no portType or CameraTuningParameters is needed for this lookup.
- The capture type: `-[UBProcessorV4 getProcessingTypeKey:metadata:separateHWISP:]`, for processing type 1 (UB, the
  photograph), answers `ToneMappedUBParameters` when the frame's `inputColorSpace` is 0 and `DefaultUBModeParameters`
  otherwise (the Quadra variants for a quadra frame). `getTuningFrom:forCaptureType:` reads that key of each part.
- `inputColorSpace`: `-[UBProcessorV4 initFrameProperties:cameraInfo:metadata:pixelBuffer:]` makes it from the frame
  metadata's `kFigCaptureStreamMetadata_ToneCurve` (an NSNumber): none or 0 gives 0, 1 gives 1, a linear half-float
  format or a ColorCorrectionMatrix with BlackLevel gives 2. Our frames had no ToneCurve, so 0.
- V54's four IQTuning plists have `DefaultUBModeParameters` (and the Quadra variant for the back lenses) in every part
  and no `ToneMappedUBParameters` anywhere: DenoiseAndSharpening was nil, the assert at :1111, -73247.

Fix (`frame_metadata_base`, `frame_tone_curve`, `OneiOSCaptureDevice.c`): every frame's metadata carries ToneCurve 1
(the HAL's frames are tone-mapped YUV, as an iPhone ISP's are), so UB picks `DefaultUBModeParameters`. Rollback: boot
argument `oneios-camera-frame-tone-curve=0` (the zm49 behaviour). Lasting lines: once a format, `stream Back Camera:
frame metadata for format N: ..., sensor ID 0x0903, tone curve 1 (NRF: DefaultUBMode tuning), ISPMotionData each
frame`; and with each stream the device makes, `the device made: stream 0 Back Camera (N formats, sensor 0x0903); NRF
tuning BackWide-IQTuning.plist of sensor 0x0903: DenoiseAndSharpening found, NoiseModel found, Fusion found,
ToneMapping found (key DefaultUBModeParameters)` (it reads the sensor's IQTuning file once per camera; `MISSING` or
`no IQTuning` names a tuning that would fail). The Mac host test checks ToneCurve 1 and SensorID 0x0903 in a frame.
What proves it on the phone: no `_nrfPlist->denoiseAndSharpening` assert, `Added frame number 1 of 4` .. `4 of 4`, the
`GGM is < ... >` line, and `Delivering still image ... err:0`; a later NRF fault is the next one.

**Booted in zm51** (ba3c3329, `out/session-logs/zm51`): all four `the device made: ...; NRF tuning ...-IQTuning.plist of
sensor 0x....: DenoiseAndSharpening found, NoiseModel found, Fusion found, ToneMapping found (key
DefaultUBModeParameters)`, no `_nrfPlist->denoiseAndSharpening` assert, and at 17:39:52.6398 `-[UBProcessorV4
requestTuningParametersIfNeeded:cfp:]: GGM is < (1) >, portType = < PortTypeBack >, processingType = 1`.

**Where the photograph stops now (zm51, not a camera plug-in fault).** 32 ms later NRF's
`-[DenoiseFusePipeline allocateCoallesedFusionInputPyramidsForWidth:height:levels:frames:]` made its first pyramid band
texture (R16Float luma, RG16Float chroma, usage 7, the frame halved per level) with CMImaging's `FigMetalAllocator` in
the Photonic engine's Shared-storage heap (`FigMetalAllocatorBackend-Shared-PhotonicEngine`, 260 MiB). The range
allocator found room, then `[MTLHeap newTextureWithDescriptor:offset:]` answered nil: a Fault at 17:39:52.672177 ending
`<<<< FigMetalAllocator >>>> -[FigMetalAllocatorBackend newTextureWithDescriptor:sizeAlign:fault:]: returned retTex is
nil`, then `Fig assert: "_inputBands->bands[i]->textureY[lvl]" at bail (DenoiseFusePipelineV4.m:741)`, err -73465,
`UBProcessorV4.m:1729 _aggregateErr`, `requestErr:-73465` on frames 2-4, -12780. Cause: the Metal runtime places
heap textures only in Private blocks (metal2vulkan-runtime `Device::heap_source`, `Gap::HeapTexture` "a heap texture of
R16Float is not placed in this heap on this device"); the bridge makes a Shared heap a Shared block
(`nmb_heap_new`), and the frontend says that refusal only with GPU logging on (`GLOG`). The GPU path's to fix
(`docs/gpu.md`); what proves it: no `returned retTex is nil`, `Added frame number 1 of 4` .. `4 of 4`, `Delivering still
image ... err:0`.

#### The photograph's EV- frame and its LTM metadata (2026-12-10, zm57; booted zm63; the zm63 fix not booted)

**zm57** (`out/session-logs/zm57`, camera-photo4 72523101 + 8b35cfb1): the four bracket frames reached NRF (`a pool of
ours, 4032x3024 'xf20'`, `nrfp_addFrame: Added frame number 1..4 of 4`), then UB fusion stopped:
`-[UBProcessorV4 _setupFusionConfig]: EVM frame is missing`, `"_fusionConf.ltcFrameIndex >= 0" (UBProcessorV4.m:3767)`
-73255, `NRFMetadataV4.m:1027 metadata.ltmCurves->averageLTMCurveValid`, `GainMapStage _gainMapCommandBuffer is nil`,
-73257, -12780. The plug-in's own line had said the bracket's exposure types `0,0,0,0`: all EV0.

Causes (NRFV4 and CMCapture of 24B156, read in the cache):
- NRF takes a frame as the EVM (EV-) frame when its metadata says `RequestedExposureBias` below 0 (or `SIFRFrame`):
  `-[NRFProcessorV4 _loadFrameMetadata:]`. UB fusion needs one for its local tone curves (`ltcFrameIndex`). CMCapture
  plans the EV- frame only for an HDR scene (`_ubIsHDRCaptureUsingSceneFlags`: the AF sample-buffer processor's
  `HDRScene` from its scene statistics, objc_direct methods a plug-in cannot answer), so every bracket came all EV0.
- NRF reads each frame's LTM curves from its metadata (`_getLTMCurvesFromMetadataWithKeys`): `LTMLookUpTables`,
  `GlobalLTMLookUpTable` and `GlobalToneCurveLookUpTable` (all three, else -12784), and `AverageLTM` (65 numbers), which
  sets `averageLTMCurveValid`; our frames had none.

Fix:
- **An EV- frame of ours.** When CMCapture asks for no negative `MainExposureBias`, the plug-in makes the last bracket
  frame on the StillImage output (not one shown in the preview) the EV- frame at -2 EV (`ocf_still_evm`). When that
  slot is next, the plug-in asks the host for three frames at that bias (the kernel gives a reader the newest frame, so
  one alone may be passed over) (`ONEIOS_CAMERA_EXPOSURE`,
  `oneios_camera_exposure_transient`; `drivers/camera/README.md` "Exposure"): the HAL back end exposes the running
  camera's next request at the AE's exposure time x 2^bias at the same ISO (`runtime/bridges/camera/README.md`
  "Exposure from iOS"), and the frame comes back with the bias in its header (`margin`, its exposure time in `mode`, the
  ISO in `gain`). The slot takes only a frame biased that way (`ocf_still_take`); an EV0 slot never takes a biased
  frame, and a biased frame never goes to the preview. Without one after 45 frames (an older kernel answers 0 and its
  frames say margin 0), or when the host says ENOTSUP, the slot takes the next frame, said as not confirmed.
- **Each frame of a photograph** says `RequestedExposureBias` in EV (0 for the EV0 frames, -2 for ours), its
  `ExposureTime` from the header when the host gives it, and neutral LTM metadata (`ocf_ltm_neutral`,
  `ocf_tone_curve_neutral`, `ocf_average_ltm_neutral`): a version 4 `LTMLookUpTables` blob (16 x 12 tiles covering the
  frame, 33-entry curves; version 4 because CMCapture's `simu_ltmLUTsFromMetadata` reads only 4 to 6), the identity
  257-point global LTM and tone curves, `AverageLTM` i/64 x 65535. The HAL's frames are tone-mapped already, and the
  neutral LTM curve was made the square root (65535 sqrt(e/32)), on the reading that the photograph's FinalLuma mode
  skips `GlobalToneCurveLookUpTable`. That reading was wrong and NRF's soft LTM replaced every one of these curves
  anyway (2026-12-11, "The photograph's tone" below; `docs/camera-pipeline.md` 2.3); the square-root tables stay as
  the rollback `oneios-camera-photo-tone=0`.
- **The input of a photograph** is measured once a frame: `the photograph's frame N is given (WxH, N more; mean Y y
  Cb cb Cr cr; n bright samples (Y 64+) Cb cb Cr cr)` (or `the photograph is given (...)` for a still of the still
  stream), every 2nd pixel of every 4th row of the NV12 picture (`ocf_nv12_mean`; the bright samples are the lamps),
  to set against the encoder's `input Y` of the photograph's session in `xnuhost.log` and the camera helper's `hal:
  still TAG as the HAL gave it (...)` of the same still, sampled the same way (which stage darkens or tints it; zm79:
  the input was already dark, the lamps green only in the photograph).

Lines: `photographs: an EV- frame at -2 EV when CMCapture asks none`, `photographs: LTM metadata on each frame
(square-root LTM tables: the inverse of NRF's gamma 2; identity global curves and AverageLTM; the SDR and the HLG keys)`,
`stream Back Camera: the bracket's exposure biases 0,0,0,-2000 milli-EV`, `stream Back
Camera: frame 4 is the EV- frame of ours at -2000 milli-EV: ...`, `stream Back Camera: the EV- frame asked of the host at
-2000 milli-EV: taken`, `stream Back Camera: the photograph's EV- frame 4 is given: exposed by the host at -2000 milli-EV
(asked -2000), exposure N us, ISO N, N frames after the ask` (or `NOT CONFIRMED (...)`); the helper's `hal: camera 0
exposure -2.00 EV asked for 3 frame(s) from request N` and `hal: frame N exposed at -2.00 EV: 2.083 ms ISO 125 (the AE's
8.333 ms ISO 125), luma mean L against L0 of frame M` (L well below L0); `hal: result metadata inline from frame N`
once a stream (or `... by the FMQ ...`: then `hal: exposure -2.00 EV not taken: no AE values in 30 requests`).

Switches: `oneios-camera-hdr-evm=0` (no EV- frame of ours, the rollback), `oneios-camera-hdr-ev=-1` / `-3` (-1 or -3
EV), `oneios-camera-frame-ltm=0` (no LTM metadata). Tests: `tests/test_formats.c` (`still_evm`, `neutral_ltm`),
`tests/test_reader.c`. What proves it on the phone: no `EVM frame is missing`, no `averageLTMCurveValid`, `Delivering
still image ... err:0`. It needs the kernel (`drivers/camera`) and the runtime (`xnuhost`, `oneios-camera`) of the same
change for a real EV- frame; with the plug-in alone the slot is not confirmed and NRF fuses four EV0 frames.

**zm63** (`out/session-logs/zm63`, bbc25b4e: kernel-hdr1, runtime-hdr1, camera-hdr2): the EV- frame is real (`hal:
frame 215 exposed at -2.00 EV: 4.996 ms ISO 191 (the AE's 19.983 ms ISO 191), luma mean 41 against 86 of frame 214`;
`the photograph's EV- frame 4 is given: exposed by the host at -2000 milli-EV`), the `ltcFrameIndex` and
`NRFMetadataV4.m:1027` asserts are gone, nothing is killed. Two stops remain, with their causes (24B156's CMCapture and
NRFV4):
- `UBProcessorV4 _setupFusionConfig: EVM frame is missing`, still. CMCapture writes each StillImage frame's
  `RequestedExposureBias` itself, over the plug-in's: `-[BWFigVideoCaptureStream
  _handleStillImageSampleBuffer:withError:cachedStreamingBuffer:]` calls `_BWAddStillImageCaptureFrameMetadataToSampleBuffer`,
  which finds the frame in `-[BWStillImageCaptureStreamSettings unifiedBracketedCaptureParams]` by its
  `BracketedCaptureSequenceNumber` and sets `RequestedExposureBias` to that frame's `MainExposureBias` (0 in its all-EV0
  plan), the `UnifiedExposureType`, and the frame flags (EV- is flag 4, from a negative bias). NRF then saw four EV0
  frames.
- `GainMapStageV4.m:596 "ltmBaseAddr != NULL" - Unable to get LTM LUT data`, then `:836 Unable to create HDR average
  curve`, -12780. The gain map stage averages two sets of LTM curves: the SDR set (`LTMLookUpTables`, which we send)
  and the HLG set, read from `LTMLookUpTables_HLG`, `GlobalLTMLookUpTable_HLG`, `GlobalToneCurveLookUpTable_HLG` and
  `AverageLTM_HLG` (`_getHDRLTMCurvesFromMetadata`). We sent no HLG keys, so its blob was empty and `_getLTM_data`
  (versions 1 to 6 only) gave NULL.

Fix (built and host-tested, not booted):
- **CMCapture's plan carries the EV- frame.** `oneios_camera_photo_evm_plan` (OneiOSInference.c) answers
  `unifiedBracketedCaptureParams` with a copy of CMCapture's array (`oneios_camera_bracket_with_evm`,
  OneiOSCaptureDevice.c) in which the StillImage frame of ours (`ocf_still_evm`, the same slot as before) says
  `MainExposureBias` -2. The copy is kept with the settings object (an associated pair, so each array gets one copy).
  The plan, the frame metadata and the frame's EV- flag then all say -2. When CMCapture plans an EV- frame itself, its
  array is answered unchanged.
- **The HLG curves.** Every photograph frame carries the four `_HLG` keys too, with the same neutral curves as the SDR
  keys.

Lines: `photo: CMCapture's bracket gets Smart HDR's EV- frame at -2.0 EV when it plans none
(unifiedBracketedCaptureParams)` at load; for each photograph, `photo: CMCapture's bracket of 4 frames: frame 4 is its EV-
frame at -2.0 EV (...)`. The plug-in also prints `stream Back Camera: the bracket's exposure biases 0,0,0,-2000 milli-EV
(CMCapture's own, ours through its plan, or too short a bracket)` and `photographs: LTM metadata on each frame
(square-root LTM tables: the inverse of NRF's gamma 2; identity global curves and AverageLTM; the SDR and the HLG keys)`.
Rollback: `oneios-camera-hdr-plan=0` keeps CMCapture's plan.
Proof on the phone: no `EVM frame is missing`, no `GainMapStageV4.m:596`/`:836`, `Delivering still image ... err:0`.
Noted, not fixed: zm63's EV- frame came 3 s after its ask (19:45:02.4 to 05.6, "8 frames after the ask"). During the
photograph the hub reads 4080x3060 at about 11 fps, and the host first needs its AE values.

#### The photograph's soft LTM gains (2026-12-10, zm65)

zm65 (camera-hdr3) proved the plan fix: `its EV- frame at -2.0 EV`, no `EVM frame is missing`, no GainMapStageV4
assert, all four frames added. The photograph then stopped in Smart HDR's soft LTM:
`LTMExtractMetadataV2.mm:207 "value"`, `-[LTMExtractMetadataV2 extractFrom:toDriverInput:ltmGeometry:]: ispDGain is nil`,
`LTMProcessor.m:712` -74476, `SoftLTMV4.m:576`, `DenoiseFusePipeline doHazeEstimation: ltmEV0Metadata is nil`,
`UBProcessorV4.m:3354` -73378, -12780.

Cause: that method (CameraColorProcessing) reads 17 `kFigCaptureStreamMetadata_` keys from the frame's metadata (found
with `oneios-tool sym dis` of the method and `sym ptrs` of the keys' exported addresses). Six must be there, or it fails:
`ispDGain` (intValue), `LuxLevel`, `AGC` (unsignedShortValue), `ExposureTime`, `sensorDGain` (unsignedShortValue) and
`ExposureBias` (floatValue). Our frames had only `LuxLevel` and `ExposureTime`. The method scales `ispDGain` by 1/256,
so the gains are 8.8 fixed point. The other keys it reads are optional: `PortType`, `GlobalShutterFlag`, `AWBLocked`,
`SIFRFrame`, `SIFRExposureBias`, `BracketedExposureBias`, `HREnabled` (`HRGainDownRatio` is required only when HR is
on), `RealizedExposureBias`, `ExposureTradeOffRatio` and `FaceBasedGlobalExposureBoostRatio`.
`+extractCCMFromMetadata:` reads `ColorCorrectionMatrix`. Without it the method logs and goes on. We do not send it,
because it changes NRF's tone-curve choice (`frame_tone_curve`).

Fix (plug-in only, host-tested and built, not booted): every frame's metadata (`frame_metadata_base`) carries:
- `ispDGain` 256 and `sensorDGain` 256 (1.0: the HAL's picture is gained already);
- `ExposureBias` 0 (no compensation);
- `AGC`: the frame's analog gain, `ocf_agc` of the NCFRAME1 header's gain (ISO x 256 / 100), kept within 256..65535;
  256 when the host gives no ISO. Reading the gain as relative to ISO 100 is a guess.

The AGC number is made again only when it changes (`motion_metadata_put`). Line, once:
`frames: the soft LTM's gains on each frame (ispDGain 256, sensorDGain 256, ExposureBias 0, AGC the frame's ISO x 256 /
100)`. Rollback: `oneios-camera-frame-gains=0`. Tests: `tests/test_formats.c` (`neutral_ltm`). Proof on the phone: no
`ispDGain is nil`, no `ltmEV0Metadata is nil`, `Delivering still image ... err:0`.

zm67 (camera-hdr4, dc8ef9de) booted it: `ispDGain is nil` was gone and all four frames were added. The same method then
failed with `Missing metadata: <private>` (the same -74476, `ltmEV0Metadata is nil`, -73378, -12780). Besides its six
asserted keys, the method collects missing keys in an array, and when the array is not empty it logs them joined
(`componentsJoinedByString:`) and fails. The keys collected are:
- `RealizedExposureBias` (float; not needed when the processor preserves the exposure bias);
- `ExposureTradeOffRatio` (float);
- `FaceBasedGlobalExposureBoostRatio` (float);
- `SIFRExposureBias` (float; read only on a SIFR frame or with a SIFR processor).

`BracketedExposureBias`, `HREnabled`, `GlobalShutterFlag`, `AWBLocked` and `SIFRFrame` are truly optional (a default
when absent). Fix (host-tested and built, not booted): every frame also carries `RealizedExposureBias` 0,
`ExposureTradeOffRatio` 1.0, `FaceBasedGlobalExposureBoostRatio` 1.0 and `SIFRExposureBias` 0. A frame the host
exposed at a bias (the header's margin) has its own `RealizedExposureBias`, in EV. The rollback is the same
(`oneios-camera-frame-gains=0`).

A lasting check line, one per photograph frame, lists which of the method's 17 keys the frame carries and each one's
type (`i` integer, `f` float, `b` boolean, `s` string, `d` dictionary), and the ones it lacks: `stream Back Camera: the
photograph frame's soft LTM keys: PortType=s,...; lacks HREnabled,...`. The four required by the collected list and the
six asserted ones must never appear after `lacks`.

zm68 (camera-hdr5) booted it: no `Missing metadata`, no `ltmEV0Metadata is nil`, no -73378 or -12780, frames 1-4 added,
the keys line with every required key. The same method then failed at `LTMExtractMetadataV2.mm:1050 "false"` and `:353
Missing or incorrect global CCM`. `+[LTMExtractMetadataV2 extractCCMFromMetadata:toDriverInput:]` reads
`ColorCorrectionMatrix` (the constant's string, found through its pointer slot in the cache) as data of exactly 36
bytes: 9 float32 in row order, each kept x 4096 as an int16. Nil is line 1050; any other length is line 1045. Fix
(camera-still1; host-tested and built, not booted): every frame carries the identity (`ocf_ccm_identity`), as the
HAL's YUV picture is colour corrected already. The keys line now lists `ColorCorrectionMatrix=data36` (data with its
length).

cameracaptured then ended with `exit(1)` 0.5 s later (launchd at 22:38:30.33; its exit handlers ran at 22:38:28.70,
with nothing logged before). It was not jetsam (no memorystatus kill), not a crash, and not our code (the plug-in has no
`exit`). CMCapture's only `exit` call is `-[BWDeferredTransactionBroker exitImmediately]`'s `exit(0)`. The other images'
`exit` stubs are in stub islands that `sym refs` does not scan, so the caller is not known yet. A lasting line names it
at the next one. The plug-in's `atexit` handler runs on the thread that called `exit` and logs `exit: the process ends
(footprint N MiB), called from ADDRESSES (exit is at A); K frames follow` (one line, before
any `dladdr`: in zm69 another thread faulted 3 ms into the exit and no per-frame line came; `oneios-tool sym ADDRESSES`
names them), then `exit: called from I: image symbol+off (address)` per frame
(`oneios-tool sym` names a `<redacted>` address).

#### The photograph's green: NRF's input colour space 2 (2026-12-11, zm82-zm84; host-tested and built, not booted)

The fused photograph was green in the mid-tones (zm81 decoded RGB 36/65/37 for a neutral scene; zm82's coarsest fused
chroma `FuseChromaTopBand_Frag` 252x189 `RG16Float mean -0.208 -0.254`, every sample below zero). zm84 (metal-preview10,
the GPU readback tool, `docs/gpu.md` 5.3) read the stages before the fusion, and NRFV4 24B156 (its disassembly and its
kernels' AIR) explains them:

- The pyramid: `-[PyramidStage runGPUWithFilters:doShift:pyramid:]` builds each frame's pyramid with
  `kernelRec709DownsampleY` / `kernelRec709DownsampleCbCrFilterOrder2` when the luma texture is 10-bit (pixel format
  576 or 588, our `xf20` stills) or the input colour space is 2, else with the plain `pyramid_downsample`. The Rec709
  kernels write signed chroma (their AIR: the input minus 0.5, `pack.snorm2x16`): zm84 `r tex ... RG16Unorm 2016x1512
  mean 0.501 0.502` in, `w ... RG16Float 1008x756 mean 0.006 0.001` out, and the 504x378 and 252x189 levels the same.
- `correctGTC`: `-[DenoiseFusePipeline addFrameWithInputLuma:...]` runs it on pyramid levels 1 and up when the frame's
  `inputColorSpace` is 1. Its AIR takes the chroma as biased (subtracts 0.5), converts to RGB (BT.601), clamps, looks
  each channel up in the GTC table (exactly sqrt(i/256)) and goes back, adding 0.5. On biased chroma it is the identity
  apart from the clamp; on signed chroma a neutral pixel reads as Cb = Cr = -0.5, so R = B = 0 and G = Y + 0.53: zm84's
  levels came out `0.217 0.165` (luma 0.429 -> 0.514), which that arithmetic gives.
- The fusion: `-[FusionRemixStage runFusionForBandIndex:...]` subtracts a uniform chroma bias of 0.5 unless the
  configuration's input colour space is 2 (`-[UBProcessorV4 _setupFusionConfig]` sets bytes 0x528-0x52a from
  `inputColorSpace` 0, 1, 2), and `runGrayGhostDetection:...hasChromaBias:` passes `inputColorSpace != 2`. So zm84's
  fused bands came out `-0.204 -0.247` (252x189), `-0.203 -0.246` (504x378), `-0.031 -0.044` (2016x1512).
- `inputColorSpace`: `-[UBProcessorV4 initFrameProperties:cameraInfo:metadata:pixelBuffer:]` makes it 2 for a frame
  whose metadata has `ToneCurve`, `ColorCorrectionMatrix` and `BlackLevel` (the transfer function by the ToneCurve
  number, 1 = gamma 2; `_colorspace_setDefaultCscMatrix(BlackLevel)`: full range BT.601, luma from BlackLevel / 65535,
  chroma centred at 0.5); without `BlackLevel`, ToneCurve 1 gives 1. Ours had ToneCurve 1 and the CCM but no
  BlackLevel: 1, the only combination in which NRF's stages disagree on the pyramid's chroma. An iPhone's 10-bit ISP
  frames take 2.

So the green is NRF's, made by our metadata, not by the Metal translator (rt's mip, level-view and LOD handling are not
on this path: the pyramid is made by compute kernels). Fix (`frame_black_level`, `ocf_black_level`,
`OneiOSCaptureDevice.c`, `oneios_camera_formats.c`): every frame of a full range YCbCr format (`420f`, `422f`, `444f`,
`xf20`, `xf22`, `xf44`) carries `BlackLevel` 0 (one shared CFNumber, set on the frame's metadata in `deliver_locked`;
no call per frame), so NRF takes `inputColorSpace` 2: the signed pyramid is consistent, `correctGTC` is not run, the
fusion's bias is 0. Video range frames (`420v`, `x420`) say none: the matrix models a black level but not video
range's white and chroma scale, so they stay at 1 (NRF would hit the same mismatch with `x420` stills; not ours today).
Needs ToneCurve and the CCM (`oneios-camera-frame-tone-curve=0` or `oneios-camera-frame-gains=0` turn it off too).
Side effects: the photograph's relative brightness of each bracket frame is computed in the gamma-2 domain
(`_getRelativeBrightnessForProperties` mode 1) in place of a linear ratio, and the fused frame sits at the EV- frame's
level (zm88: the photograph too dark, "The photograph's tone"). The tone mapping's `outputMode` is 0 in both spaces
(the guess here that it changed was wrong). Rollback:
boot argument `oneios-camera-frame-black-level=0` (the zm84 behaviour). Host test `tests/test_formats.c`
(`ocf_black_level`). Lasting lines: once a process `frames: BlackLevel 0 on each full range frame ('420f', 'xf20',
...): NRF's inputColorSpace 2, signed pyramid chroma, no correctGTC` (or `no BlackLevel (...)`), and once per stream
and pixel format `stream Back Camera: 'xf20' frames say BlackLevel 0 (NRF: inputColorSpace 2)`. What proves it on the
phone: those lines; with `oneios-gpu-stat-kernels=correctGTC,FuseChromaTopBand_Frag,FuseChromaBand_Frag,LTM`, no
`gpu-stat: ... compute correctGTC` line and `FuseChromaTopBand_Frag ... RG16Float 252x189 ...: mean` within about
0.02 of 0 in a neutral scene (zm84 -0.204 -0.247); the decoded photograph's mid-tones neutral (R, G, B within a few
levels; zm81 36/65/37).

#### The photograph's tone (2026-12-11, zm88; zm89 booted it: black, fixed, the fix not booted)

zm88 (camera-still12, `out/session-logs/zm88`) booted the BlackLevel fix: the photograph is neutral (`IMG_0073.HEIC`
mean RGB 30/30/29), but much darker than its preview (encoder session 3 `input Y 28`; the stills `mean Y 68`, the EV-
one 39), with crushed shadows. Its readback (`gpu-stat:` of `LTM`) and NRFV4 24B156 (the disassembly, the LTM kernel's
AIR m463) give the cause:

- **NRF's LTM kernel** (`applyLTM`) takes a neutral grey Y to gtcFinal(gtcRatio(ltc(Y^2))): it squares the RGB
  (`inputIsLinear` 0), looks l (the linear luminance, floored at 2^-10) up in the darkest frame's LTM tables (`ltc`,
  sampled at (entries - 1) l) and scales the RGB by ltc(l) / l, then by gtcRatio(ltc) / max(ltc, 1/255) (the darkest
  frame's `GlobalLTMLookUpTable`), then looks each channel up in gtcFinal (the EV0 frame's
  `GlobalToneCurveLookUpTable`). gtcFinal is applied: `performLTM` writes textures 9 and 2, its `outputMode` 0, and
  LTMParams' byte 128 ("skip gtcFinal", set for `outputMode` 1) is 0. The log's `LTMOutputMode_FinalLuma 1` is not that
  mode; the reading that it skips gtcFinal (cb988f00) was wrong. `scaleInput` is 1 (`-[CMIPostConfig setDefaults]`),
  the hard gain `ispDGain` / 256 / `ispSoftDGain` = 1, the exposure bias factor 1 (no AE/LTM lock).
- **Our curves were never used.** `-[UBProcessorV4 _nrfFuseImages]` asks `-[DenoiseFusePipeline
  isHazeCorrectionEnabled:]`, which is its `SoftLTM`'s: YES when the tuning's entry for the frame's `PortType` has
  `Features.EnableHazeEstimation`. Then `doHazeEstimation:...` runs Smart HDR's soft LTM (CameraColorProcessing's
  `computeLTMFromLuma:...`) on the EV0 and the darkest frame's pyramid, and `processLTMMetadata:...` writes its LTM
  tables, global LTM and tone curve over each frame's. Every boot's readback shows it: `ltc` `R16Unorm 65x16` (ours
  have 33 entries), `gtcRatio` `257x1 mean 0.452`, `gtcFinal` `mean 0.669` (ours: the identity, 0.5), the same in zm77,
  zm78, zm84, zm87 and zm88. So f1d828ca and cb988f00 changed nothing.
- **The fused frame sits at the EV- level** in input colour space 2: the LTM's input luma (`r tex 8`) 0.157 in zm88,
  the EV- frame's pyramid 0.155 and the EV0 frames' 0.267 (zm84, space 1: 0.265). An iPhone's darkest-frame tables
  bring it back up; the soft LTM's curves took it to 0.118 (`w tex 9`), its `localGainMap` 0.539.

Fix (plug-in only; `OneiOSInference.c` `oneios_camera_photo_tone_hook`, `OneiOSCaptureDevice.c` `ltm_put` and
`give_frame`, `oneios_camera_formats.c`):
- **The soft LTM answered off:** `-[SoftLTM isHazeCorrectionEnabled:]` and `-isHazeCorrectionEnabledForPortType:` (read
  for the tone mapping's `hazeAppliedInMIWB`) answer NO. NRF then skips the haze estimation, the path of a camera whose
  tuning has none, and keeps each frame's LTM metadata (`_loadFrameMetadata`); with no `HazeCorrection` key the kernel's
  haze terms are 0. NRFV4 may load after the plug-in: the hook is tried at load, after the Photonic engine's set-up and
  with each photograph frame's metadata, until `SoftLTM` is there.
- **Curves made for the kernel** (`oneios_camera_formats.h` "The photograph's tone"): the LTM tables linear,
  65 entries a curve, 65535 S(G e / 64) (`ocf_ltm_gain`; 65, not 33: zm89 below): G = 1 on an EV0 frame (the identity), and on the EV- frame (the darkest, whose
  tables NRF applies to the fused frame) G = (EV0 mean Y / EV- mean Y)^2 of the stills (`ocf_evm_tone_gain`; the means
  are measured before the frame is given: the last EV0 still of the photograph and the EV- one), within 1 and 2^-bias
  (without usable means the bias at a gamma of 2.4, a guess); S is the identity up to 0.25 linear and a shoulder
  (1 - (1 - s)^p, slope 1 at the knee) that reaches 1.0 at l = 1, so the EV- frame's highlights are kept.
  `GlobalLTMLookUpTable` the identity but entries 512 and 257 (`ocf_global_ltm_toe`: the ratio 1 at 1/256, above 1
  below it, against the kernel's 1/255 floor and gtcFinal's linear first step); `GlobalToneCurveLookUpTable` the square
  root, 257 entries (`ocf_tone_curve_sqrt`), the gamma back on per channel. `AverageLTM` stays the identity; the `_HLG`
  keys get the same curves.
- A neutral grey then comes out sqrt(G) Y below the knee: zm88's 0.157 at G = (68 / 39)^2 = 3.04 comes out 0.274, the
  EV0 frames' level; the EV0 frames' white (Y 0.574 in the EV- frame) 0.87; Y 1 1.0. Without an EV- frame
  (`oneios-camera-hdr-evm=0`) the darkest frame is an EV0 one and Y comes out Y (within 0.004 from Y 0.07, -11 % to
  +8 % from 0.032; below the kernel's floor, Y 0.031, the output goes as Y^2 whatever the tables).

Test: `tests/test_formats.c` `photo_tone`, with a model of the kernel on a neutral grey (its halves rounded to 11 bits,
linear texture filtering at its texel coordinates; not modelled: the GPU's filtering precision): the tables' bytes,
the gain rule (zm88 3.04; zm63's 86 / 41 kept to 4), the shoulder, zm88's mid-grey, monotonic output, highlights not
clipped, the EV0 case, the rollback's tables (0.157 to 0.139, the shadows lost: the square root in 33 entries).
Lines: `photo: Smart HDR's soft LTM answered off (SoftLTM isHazeCorrectionEnabled: NO, isHazeCorrectionEnabledForPortType:
NO, try N): ...` once (before it, at most once, `photo: NRFV4's SoftLTM not loaded yet: ...`); `photographs: LTM
metadata on each frame (the photograph's tone: linear LTM tables, ...)`; per photograph `stream Back Camera: the
photograph's EV- frame N: its LTM tables xG (the means' ratio squared: EV0 mean Y A, its B)`. Rollback: boot argument
`oneios-camera-photo-tone=0` (the soft LTM and the square-root tables, the zm88 photograph). What proves it on the
phone: those lines; no `doHazeEstimation` or `LTMExtractMetadataV2` line in iOS's log during the photograph; with
`oneios-gpu-stat-kernels=LTM oneios-gpu-stat-process=cameracaptured` (metal-preview10), `r tex 4` and `r tex 14` (`ltc`)
`R16Unorm 65x16` (as the soft LTM's in zm88, but) with a mean about 0.78 at G 3 (zm88 0.447; zm89 `33x8` all 0), `r tex 5` (`gtcRatio`) `mean 0.500` (zm88
0.452), `r tex 6` (`gtcFinal`) `mean 0.666` (zm88's soft curve 0.669: no test), `w tex 9` (the output luma) near
sqrt(G) x `r tex 8` (zm88: 0.157 in, 0.118 out; now about 0.27), `w tex 3` (`localGainMap`, out / in) about 1.7; the encoder's session 3 `input Y` near the stills' EV0 `mean Y`
(zm88: 28 against 68); the decoded photograph as bright as its preview, highlights not clipped. Side effects
(guesses): the output metadata's `GlobalToneCurveLookUpTable` (`toneMapAndDenoise...` copies the curves into the
photograph's metadata) is the square root, not the soft LTM's; the noise model's soft gain reads `GlobalLTMLookUpTable`
at 0.18 (unchanged there).

**zm89** (camera-tone1, e0497de9, `out/session-logs/zm89`): the soft LTM was off (`photo: Smart HDR's soft LTM answered
off (... try 2)` 10 s before the photograph), `gtcRatio` and `gtcFinal` were ours (`mean 0.500`, `0.667`), but the photograph
was black: NRF's `LTM` read `r tex 4` and `r tex 14` as `R16Unorm 33x8`, every sample 0, its output luma `w tex 9` 0
(input 0.153), encoder session 3 `input Y 0`. Cause, NRFV4 24B156: `-[ToneMappingCurves setToneCurvesWithLTC:GTC:...]`
binds a 33-entry table as the texture `-updateToneCurveAllocationsWithLTC:` makes at a fixed 33 x 8 x 6 (an iPhone ISP's
8 x 6 tiles), and a 65- or 129-entry table as one of entries x validWidth x validHeight. Our blob was parsed right (v4,
16 x 12 tiles, 33 entries), and `replaceRegion:` wrote its 33 x 16 x 12 into the 33 x 8 x 6 texture, outside it, so
nothing landed and each pixel was scaled by 0 / l. **Fixed 2026-12-11, host-tested and built (`out/camera-tone2`), not
booted:** the tone's tables have 65 entries over the same 16 x 12 tiles (`OCF_LTM_GAIN_ENTRIES`, 24984 bytes, within
NRF's 0x1b018), so NRF makes a 65 x 16 x 12 texture, the soft LTM's shape (zm77-zm88). The rollback's square-root tables
keep 33 entries (the soft LTM replaces them). Test: `ltc_texture_fits` in `photo_tone` models NRF's choice (false for
the 33-entry blob, true for the 65-entry one); the kernel model on 65 entries gives the same tone (0.157 to 0.274, the
EV0 white 0.875, from Y 0.07 within 0.001 of Y without an EV- frame). Proof: as above, `r tex 4` `R16Unorm 65x16` not
0, `w tex 9` about 0.27.

#### The photograph from a still stream (2026-12-10, Live Photo; host-tested and built, not booted)

Until now each photograph switched the stream to its size: the hub asked the host for 4080x3060 (`asked again for
4080x3060 ... (a photograph)`), the HAL restarted the sensor, the preview and Iris's movie fell to about 11 fps (Live
Photo's movie -11800), and the EV- frame came 3 s after its ask (zm63). Now the hub takes it the way Android's own
camera does. The preview keeps its size and rate. The host configures a second output of the camera at the
photograph's size beside the preview, and each photograph frame is one still of it, in a capture request with the
preview.

- **The still stream.** When the photograph's size (`hub_full_w` x `hub_full_h`) is larger than the preview's
  (`ocf_still_lane_on`), the hub's select carries it (`oneios_camera_reader_select_still`: FORMAT's `d`). Line: `hub
  (camera 1): reading frames through AppleH9CamIn, 1920x1440 at 30 fps asked (the preview; a photograph 4080x3060,
  from a still stream beside it)`. The preview is never switched for a photograph.
- **Each frame of a photograph.** While a member wants a photograph and no still is in flight, the hub asks one
  (`oneios_camera_reader_still`: ONEIOS_CAMERA_STILL with the head slot's bias, -2000 for Smart HDR's EV- frame, and a
  tag). Line: `hub (camera 1): still N asked at -2000 milli-EV (4080x3060 beside the preview 1920x1440)`. Its frame
  (header `still` = ONEIOS_CAMERA_STILL_FRAME | tag) goes only to the StillImage output of the members that want a
  photograph, whatever its bias. The stream's frames never go there while the still lane is on (`hub_still_ok`
  false). The preview skips the stream's frame of a biased request, as before. Line: `hub (camera 1): still N came:
  4080x3060 at -2000 milli-EV (asked -2000), exposure U us, ISO I, T ms and K stream frames after the ask`. A still is
  not counted with the stream's frames (`reader.stills`; `missed` is the stream's only).
- **The old way, for one photograph or the session.** A still that does not come within `OCF_STILL_LANE_WAIT` (90)
  stream frames, or a refused ask, makes this photograph the old way (the stream switched to its size, the EV- frame by
  ONEIOS_CAMERA_EXPOSURE). ENOTSUP (the host has no still stream: `camera-still=0`, a host row at 1080p, a HAL that
  refused the pair) or EINVAL (an older kernel) does so for the session. Lines: `hub (camera 1): still N did not come
  in 90 stream frames: this photograph the old way`, `hub (camera 1): still N not taken: <errno>: this photograph [and
  the session's] the old way (the stream switched to 4080x3060)`.
- **Rollback:** `oneios-camera-still-stream=0` (line `photographs: the stream switched to their size
  (oneios-camera-still-stream=0)`); the host's own is xnuhost's `camera-still=0`.
- **Tests:** `tests/test_formats.c` (`ocf_still_lane_on`), `tests/test_reader.c` (the commands as the kernel takes
  them, a still's frame not counted).

What proves it on the phone (with kernel-still1 and runtime-still1):
- the helper's `hal: still stream 4080x3060 beside the preview 1920x1440 (...)` at the open;
- for each photograph frame, `hub ... still N asked` then `still N came ... T ms after the ask` and xnuhost's `camera:
  still N to the guest ...`;
- no `asked again for 4080x3060` during a photograph, and the hub's 10 s line at about 30 fps through it;
- Iris's movie without -11800;
- the EV- frame's `still N came: ... at -2000 milli-EV` within a few hundred ms of its ask.

#### Every still lost to the copy's room (2026-12-11, zm71-zm73; host-tested, not booted)

zm71, zm72 and zm73 booted the still lane: the host sent each still (xnuhost `camera: still 1 to the guest: 4080x3060
at 0 milli-EV, exposure 0 us, 286 ms after the ask`), and the hub never read it (`hub (camera 1): still 1 did not come
in 90 stream frames: this photograph the old way`, 3 s later). So every photograph went the old way: the stream was
switched to 4080x3060 and back, and Iris's staging node had no video frame from 99904.94 to 99911.72 s around a still at
99905.73 (zm73 `opening valve ... queues contain V 99903.2495-99904.9434`, `Average FPS 1.60`): the 0.215 s movie of 4
frames and -11800. The cause is in the reader: the frame buffers are not mapped (`frame buffers not mapped
(0xe00002c2): copied into 4052 KiB`), and the copy asks the kernel for the last frame's size, the preview's 4 MB. A
still of 18.7 MB came cut, the reader read again with the whole scratch (`read again whole N`), and that second read
got the next stream frame: the kernel hands each frame once and gave the still's buffer back to the host after the cut
copy.

- **The fix (`oneios_camera_reader.c`):** after a still is asked (`oneios_camera_reader_still` answered 0) the copy asks
  the whole scratch until a still is read, or until `ONEIOS_CAMERA_READER_STILL_FRAMES` (120) stream frames went by
  (`oneios_camera_reader_copy_asked`). About 10 frames a photograph frame are read with the larger room. A still that
  comes cut all the same is counted (`stills_cut`).
- **Line:** the hub's 10 s "the pages" line ends `; stills read N, lost cut M` once a still was asked. M must be 0.
- **Test:** `tests/test_reader.c` (the room, the still pending, read, and the wait ending).
- **Not done:** why the map is refused (0xe00002c2, `kIOReturnBadArgument`, from AppleH9CamIn's memory type 0); with the
  map the stills would never be copied.

Proof on the next boot: `hub (camera 1): still N came: 4080x3060 ...` for each photograph frame, no `did not come`, no
`asked again for 4080x2920 ... (a photograph)`, the hub's 10 s line at about 30 fps through the photograph, the staging
node's valve opening with video queued past the still's time, and no -11800.

## The capture pipeline's camera-side gaps (2026-12-11; host-tested and built as camera-still3, not booted)

`docs/camera-pipeline.md` traced the photograph, Live Photo and movie pipeline around the fusion and listed what the
plug-in does not give (its section 8, gaps 2, 5, 8, 9 and 10). Each was read again in the 24B156 disassembly before it
was written. Plug-in only: no kernel or runtime change.

### The Live Photo's intermediate JPEGs decoded in software (gap 2)

zm65 to zm70: `CMPhotoDecompressionSession signalled err=-16992 at <>:930` and `JPEGDecompressSurface : Picture decode
failed: E00002CD`, 3 to 4 times a Live Photo; the movie then had no video frame and the app got -11800.

- **Who decodes:** a `BWPhotoDecompressor` (the Live Photo movie's tail pipeline). Its direct
  `-_setupDecompressionOptions` makes `{ HighPriority: YES, ForceHighSpeed: NO, AccelerationMode: 2 }` plus
  `OutputPixelFormat` (or `ApplyBorderRows`) and `MaxPixelSize`, and keeps it in the `_decompressionOptions` ivar (an
  `NSMutableDictionary`). The constant read at `0x1e5696cf8` is 2.
- **What the mode means (CMPhoto):** `CMPhotoUnifiedJPEGDecoderShouldUseHWForOperation(decoder, mode, ...)` answers
  hardware for mode 2 whatever the machine has; for mode 1 software; for mode 0 hardware only when
  `__isHWAvailableHelper.sHWAvailable`. `__queueAsyncImageDecode` and `__decodeImageAsync` refuse a mode of 3 or more.
  With mode 2, `CMPhotoDecompressionSessionCopyPooledJPEGHWSession` finds no `AppleJPEGDriver`: the -16992.
- **The compress side:** `BWIntermediateJPEGCompressor` asks CMPhoto for a JPEG container (`ContainerOption_Format`,
  `BackingType`) with `CodecType` JPEG, `BitDepth` 8 for an 8-bit frame (12 for a 10-bit one), a quality or byte-budget
  controller, and `RequireHardwareCodec`, which the plug-in already drops. So each staged frame is an ordinary 8-bit
  4:2:0 JPEG that CMPhoto's software encoder wrote (the staging pool is `420f`); the same library's software decoder
  reads it. **Guess:** that a 10-bit (12-bit JPEG) frame decodes in software too; the Live Photo frames are 8-bit.
- **The fix (`oneios_camera_software_jpeg_decode`, `OneiOSCamera.c`):** where
  `CMPhotoUnifiedJPEGDecoderHardwareAvailable()` says no, the two public decode methods
  (`newUncompressedSampleBufferFromSampleBuffer:`, `newUncompressedPixelBufferFromSampleBuffer:`) are wrapped. A
  decompressor whose options say mode 2 gets a copy that says 1. The options are made inside the first decode
  (`-_setupResources`), so the wrapper looks before and after each call and does a failed first decode again once the
  options are rewritten: no frame is lost.
- **Lines:** `jpeg: no JPEG decoder hardware (CMPhoto): photo decompressors decode in software (AccelerationMode 1 for
  CMCapture's 2; 2 of 2 decode methods wrapped)` at load; once a process `jpeg: a photo decompressor asked
  hardware-only JPEG decode ... (AccelerationMode 2 -> 1; said once)`; and `jpeg: N intermediate JPEGs decoded in
  software, M failed` at 1, 2, 4, 8 ... decodes and at each power of two of failures.
- **Rollback:** `oneios-camera-jpeg-decode=hardware`.
- **Cost, not measured:** each Live Photo decodes its staged frames (up to 45 of 2304x1650) on the CPU. Read the
  `perf:` and `oneios-cpu` lines of the boot.

### `BrightnessValue` and the EXIF keys (gaps 5 and 8)

| Key | Who reads it, as what | What the plug-in sends |
|---|---|---|
| `BrightnessValue` | `-[BWFlexGTCNode renderSampleBuffer:forInput:]` requires it once a photograph has a gain map (`BWFlexGTCNode.m:196`, `floatValue`); `FigCaptureMetadataUtilitiesCreateMetadataAttachments` copies it into EXIF | each frame: APEX Bv = log2(N^2) - log2(t) - log2(ISO / 3.125) from the host's exposure time and ISO and the lens's f-number, a float (`ocf_brightness_value`). A frame the host exposed at a bias has the bias taken out again (same scene). Without the host's exposure: 2.32, the Bv of 400 lux |
| `ISOSpeedRating` | the same EXIF function: `floatValue`, snapped to its ISO table (`fcmu_snapISO`) | each frame: the host's ISO, an int (`ocf_iso`); not sent when the host gives none |
| `ISOBase` | EXIF (`intValue`), `_fs_updateFrameStatisticsWithFrameMetadata` (`floatValue`) | 100: the ISO of `AGC` 1.0 in the header's convention (ISO = ISOBase x AGC / 256) |
| `FocalLenIn35mmFilm` | EXIF: `doubleValue` above 0, times the source's `exifFocalLengthMultiplier`, rounded | the lens's 35 mm equivalent, an int: 24 wide, 14 ultra-wide (0.56x), 103 telephoto (4.3x), 26 front; the number the pinhole focal length is made of (`ocf_focal_35mm`) |
| `MeteringMode` | EXIF: `intValue`; 1 (average) without the key | 5 (pattern), as an iPhone says. A documented value: the host passes no metering mode |
| `DigitalZoomRatio` | EXIF: `doubleValue`, written only above 1 | 1.0: the frame is the lens's whole field; CMCapture scales it for its own crop |

`LuxLevel` stays the fixed 400 (it feeds the scene flags and the lens selector; a real value could make CMCapture
choose Night mode or a flash capture). So `BrightnessValue` follows the real exposure and `LuxLevel` does not: the
line says both, `stream Back Camera: exposure metadata: BrightnessValue 4.10 (the host's exposure time and ISO; about
1372 lux by it, LuxLevel says 400), ISOSpeedRating 125, ISOBase 100, f/1.7`, once since the graph started the stream.
The lens values in the table are for the S25 Ultra's lens table (`lens_of_wide`); read the line for the real ones.

### White balance gains (gap 8)

All six gains (`AWBRGain`, `AWBGGain`, `AWBBGain`, `AWBComboRGain`, `AWBComboGGain`, `AWBComboBGain`) are sent as
4096, an int. The HAL's YUV is white balanced already, so these are not the sensor's gains but what the picture still
needs: 1.0. Read in 24B156:

- NRFV4 `_getExposureParameters` reads each as `intValue` and takes 4096.0 for a missing one (and 256.0 for a missing
  `ispDGain`): 4096 is 1.0, and NRF sees no change. NRFV4 `_loadFrameMetadata` reads the gains only when the frame has
  `MIWBOutputMetadata` (ours has none).
- `+[LTMExtractMetadataV2 extractAWBMetadataFromMetadata:validBufferRect:ltmGeometryData:toDriverInput:]` (the soft
  LTM) reads `AWBComboRGain` and `AWBComboBGain` as `unsignedShortValue` with no default: until now it got 0 for both.
- `+[CMISoftwareFlashRenderingCommon getWhiteBalanceGains:outputVector:]` divides R and B by G.
- `_fs_updateFrameStatisticsWithFrameMetadata` keeps the six as unsigned shorts; `_BWCopyWhiteBalanceMetadata` copies
  them for the maker note and the DNG.
- The stream's own `WhiteBalanceGain` property already answers 4096 each (the same unit).

**`CCT` is not sent.** The host passes no colour temperature (the frame's wire has two words, both used: the exposure
time, and the ISO with the bias). NRF reads a missing `CCT` as 0 (not known); a made-up number would be read as
measured. Rollback of the gains: `oneios-camera-frame-awb=0`.

### The lock flags (gap 9)

`AELocked`, `AELimitsReached`, `AFLocked` and `AWBLocked` are sent NO, and `AFStable` YES (beside `AFStatus` 4 and
`AEStable` YES, sent before). `_fs_updateFrameStatisticsWithFrameMetadata` reads each as `boolValue`. The HAL runs its
own AE, AF and AWB and nothing of iOS locks them, so NO is true for the three locks. Until 2026-12-11 the host passed
no AE or AF state, so `AELimitsReached` NO and `AFStable` YES were not measured; since then a frame with the host's
capture result says its own (below, "The host's exposure in each frame").

Each NO is what a missing key reads as. So the frame statistics, the scene flags (`_ubStillImageSceneFlagsFor
CaptureStream:` reads `aeLocked` and `aeLimitsReached`) and the capture type do not change: type 10 "UB.wysiwyg" with
scene flags 0, as zm68. `AETarget`, `AEAverage`, `LTMCurve`, `NormalizedSNRQsum`, `ReadNoise_*` and
`ISPMotionDataStatus` are still not sent: they would change the scene flags.

Rollback of the EXIF keys, `BrightnessValue` and the flags together: `oneios-camera-frame-exif=0`.

### No deferred photo processing (gap 10)

`-[FigCaptureSourceVideoFormat isDeferredPhotoProcessingSupported]` answers NO (`oneios_camera_no_deferred_photos`,
`OneiOSInference.c`). The chain read: the session sets the Photonic pipeline configuration's
`deferredProcessingSupported` to the sink's `deferredProcessingEnabled` only when the format supports it; the pipeline
passes it to the node configuration's `deferredCaptureSupportEnabled`; the resource coordinator and the controller
configurations read that (20 functions). Its other readers: the session storage (the same rule) and
`highResStillImageDimensions`, where NO only makes the deferred proxy's dimensions 0. So NO gives the graph of a
client that never asks for deferred processing (every app but the Camera).

What changes: no `DeepFusion deferred synthetic intermediate pool` and `DeepFusion deferred fusion map pool`
(`BWDeferredContainerPixelBufferPool`s), no deferred container or processor controller. What does not: while
`maxDeepFusionOutputCount` is above 0 the coordinator makes the two plain `Deep Fusion synthetic ...` pools instead
(already capped to 1 buffer and not made ahead); and assetsd's prewarm of deferredmediad is assetsd's own, outside
cameracaptured, so it may stay. No capture type of ours was ever deferred (12, 13, 14 and learned-NR type 1 are off).
Line: `photo: deferred photo processing answered off (isDeferredPhotoProcessingSupported NO: ...)`. Rollback:
`oneios-camera-deferred=1`.

### The keys lines

Each photograph frame now says two lines. `the photograph frame's soft LTM keys: ...` lists the soft LTM's 20 keys
(`AWBComboRGain` and `AWBComboBGain` added: both must be `=i`). `the photograph frame's EXIF and statistics keys:
...` lists `BrightnessValue ISOSpeedRating ISOBase FocalLength FocalLenIn35mmFilm Fnumber MeteringMode
DigitalZoomRatio AWBRGain AWBGGain AWBBGain AWBComboGGain CCT AELocked AELimitsReached AEStable AFLocked AFStable
AFStatus`. Only `CCT` may appear after `lacks` (and `ISOSpeedRating` on a host that gives no ISO).

### Tests and proof

- **Tests:** `tests/test_formats.c` (`ocf_iso`, `ocf_brightness_value`, `ocf_lux_of_bv`, `ocf_focal_35mm`, the
  constants); `tests/test_device_mac.m` (every frame's keys and values; `oneios_camera_decompression_options_software`).
- **Proof on the phone, Live Photo:** the two `jpeg:` decode lines above; `jpeg: N intermediate JPEGs decoded in
  software, 0 failed`; no `err=-16992` and no `Picture decode failed`; the writer's `primary video:` with times, not
  `inf--inf/NaN`.
- **Proof, metadata:** the three `frames:` lines at the first frame; the `exposure metadata` line with `the host's
  exposure time and ISO`; the EXIF keys line lacking only `CCT`; `Still image capture type:10 ... scene flags:0` as
  before; in a delivered photograph, EXIF ISO, 35 mm focal length and brightness.
- **Proof, deferred:** the `photo: deferred photo processing answered off` line; no `memory: pool 'DeepFusion deferred
  ...'` line; `resource coordinator ready`.

## The host's exposure in each frame (2026-12-11; host-tested, plug-in not built, not booted)

zm71-zm73: the frames said ISO 0 and exposure 0 after the first second (the helper read the HAL's results only while
an exposure bias wanted them), so `ISOSpeedRating` was not sent and `BrightnessValue` fell back to 400 lux; the AE,
AF and AWB flags were constants. Now each frame carries the HAL's capture result from the helper through the kernel
(`runtime/bridges/camera/README.md` and `drivers/camera/README.md`, "The frame's capture result").

- **The reader** (`oneios_camera_reader.c`): at the first select it sends `ONEIOS_CAMERA_META` (version 1) once; an
  older kernel answers EINVAL (`meta_state` -1) and nothing changes. Then each header is 192 bytes, the capture result
  after the 120 and the picture at `header_bytes` (the copy, the node and selector 3, which gets the 192 bytes into its
  structure). `oneios_camera_header_check` takes both sizes. `oneios_camera_reader_meta` gives the last frame's
  (`known` 0: none came).
- **The frame metadata** (`OneiOSCaptureDevice.c` `frame_exif_put`, `frame_states_put`, `motion_metadata_put`;
  `oneios_camera_formats.c` `ocf_frame_exposure`), for the stream's frames and the stills alike:
  - `ISOSpeedRating`: the picture's ISO, `SENSOR_SENSITIVITY` x `CONTROL_POST_RAW_SENSITIVITY_BOOST` / 100.
  - `BrightnessValue`: from that ISO, the frame's exposure time and the frame's f-number (`ocf_brightness_value_iso`);
    a biased frame's bias is taken out again as before.
  - `ExposureTime`: the frame's, in nanoseconds.
  - `Fnumber`, `FocalLength`: the frame's when its focal length is the stream's lens within 15% (`ocf_focal_matches`:
    the logical back camera gives one result for whichever lens it uses); else the lens table's.
    `PracticalFocalLength`, `PinholeCameraFocalLength` and `TargetFNumber` stay the lens table's.
  - `AEStable` when the AE converged, locked, needs the flash, or is off (inactive: a set exposure, the EV- frame);
    `AELocked` when locked. `AFStable` when passive focused, focused and locked, or inactive (a fixed-focus lens);
    `AFLocked` when focused and locked. `AWBStable` when converged, locked or inactive; `AWBLocked` when locked. A
    state the result lacks keeps the earlier constant (stable YES, locked NO). `AFStatus` stays 4.
  - `AELimitsReached`: computed (the AE needs the flash, or the sensitivity is at `SENSOR_INFO_SENSITIVITY_RANGE`'s
    top with the exposure at the frame's whole duration within 5%), and sent NO: YES enters the scene flags
    (`_ubStillImageSceneFlagsForCaptureStream:`; low light means auto flash, capture type 2, and Night mode, type
    11, which this port does not serve). `oneios-camera-frame-ae-limits=1` sends the computed value (a test switch;
    line `frames: AELimitsReached ...`).
  - `LuxLevel` stays 400, for the same reason. The six AWB gains stay 4096: the HAL's YUV is white balanced already,
    and the keys that would carry the real gains (`AWBRGain` ..., copied for the maker note by
    `_BWCopyWhiteBalanceMetadata`) are the ones NRF and the soft LTM read as what the picture still needs; no
    EXIF-only key for them exists, so the real gains are only in the line. `CCT` is still not sent: Android has no
    standard tag for it and the helper reads no vendor tags (its `hal:` line counts them).
  - The capture type stays 10 "UB.wysiwyg": nothing of this changes HDR, Night or flash.
- **Line** (once at the stream's first frame with a capture result, again when the AE, AF or AWB state changes, at
  most once a second): `stream Back Camera: the host's exposure: ISO 125 (sensitivity 100 x boost 125%), 16.7 ms,
  f/1.7, 6.3 mm, AE converged, AF passive focused, AWB converged, gains R 2.01 G 1.00 B 1.62, CCT none`. The
  `exposure metadata` line then says `the HAL's capture result: exposure time, sensitivity x boost, f-number`, and the
  hub's still line the still's own ISO.
- **Rollback:** the EXIF keys and flags with `oneios-camera-frame-exif=0` as before; the host's side is versioned (an
  older kernel or helper gives none, and the frames are as before).
- **Tests:** `tests/test_reader.c` (both header sizes from the kernel's own `oca_header` and `oca_meta`, the command
  sent once, a block without its magic ignored); `tests/test_formats.c` `capture_results` (the ISO, the flags of each
  state, the AE limits, the line, the focal length match, Bv from an ISO).

Proof on the next boot (a runtime, kernel and plug-in with this change):
- the helper's `hal: frame N's capture result gives sensitivity, boost, exposure, ... to the guest; lacks ...; V vendor
  tags not read (CCT: none, no standard tag)` once a stream;
- xnuhost's `camera: still N to the guest: 4080x3060 at 0 milli-EV, exposure U us, ISO I, a capture result from the HAL`
  with U and I not 0;
- the plug-in's `stream Back Camera: the host's exposure: ISO ...` with real values, again with `(a state changed)` as
  the AF scans; `exposure metadata: BrightnessValue ... (the HAL's capture result: ...)` and an `ISOSpeedRating` not 0;
- the EXIF keys line lacking only `CCT`; `Still image capture type:10 ... scene flags:0` as before; in a delivered
  photograph, EXIF ISO and exposure time as the HAL's.

## The movie's video stabilization: exposure and readout in each frame (2026-12-10; booted zm40, 85762a30)

**The fault (zm38, zm39; `docs/hardware.md` 7g "A recording saved with no picture").** A recording ran and was saved
with no video track: the video stabilization node (`BWVISNode`, the `VideoStabilizationV2.bundle` processor) dropped
every frame (`VIS: N. error -12783, VIS Processor ready callback, generating drop`), the movie writer ended with `primary
video: inf--inf/NaN`, the paravirtual encoder got no `'efrm'`; a Live Photo movie the same (`we were expecting transform
data`). Each frame had `FigMotionProcessingUtilities.c:2787 "val"` and `:500 "number"`; the preview's
`BWPreviewGyroStabilization.m:922 "valuePresent"` (2830 times in zm39) is the same want.

**What the motion code reads [F, 24B156: CMCapture and `/System/Library/VideoProcessors/VideoStabilizationV2.bundle`
(not in the dyld cache; read from the image's root), instruction by instruction].** The chain is camera frame ->
`BWMotionAttachmentsNode` (CMCapture's `sbp_ma_*`) -> `BWVISNode` -> the VIS bundle's `sbp_gvs_processSampleBuffer`; the
VIS bundle carries its own copy of `FigMotionProcessingUtilities.c`, so its asserts carry the same file and lines.
Every key is the `kFigCaptureStreamMetadata_*` symbol's own name without the prefix (the CFStrings in CMCaptureCore).

| Key | Type, unit | Read by | Without it |
|---|---|---|---|
| `ExposureTime` | CFNumber double (`CFNumberGetValue` type 6), seconds | `FigMotionComputeAverageSpherePosition`; `GVSExtractMetadataFromTopToBottomRows`; `BWPreviewGyroStabilization _getAllMetadataFromDictionary:` | `:2787 "val"`, -12783: VIS fails the frame (its own copy), the preview stabilization fails (`.m:922`), `FigMotionComputeWideToNarrowShift` fails (`:3331`) |
| `FrameRollingShutterSkew` | SInt32 (type 3), microseconds: this frame's readout | the same three (VIS and the preview take `RollingShutterSkew` when it is missing) | `FigMotionComputeAverageSpherePosition` fails (cold.2) |
| `RollingShutterSkew` | SInt32, microseconds: the readout of `RawSensorHeight` rows | `FigMotionComputeFramePTSOffsetFromISPCrop` (`sbp_ma_addMotionDataToMetadataDictionary`, the preview) | `:500 "number"`, -12780 (non-fatal in `sbp_ma`, `MotionAttachments.c:807 nonFatalErr`) |
| `RawSensorHeight` | SInt32, must be above 0 | the same; `FigMotionComputeRawSensorCenterInBuffer` (with `RawSensorWidth`) | the same `:500` |
| `SensorReadoutRect` | CGRect dictionary, optional | the PTS offset: `(valid crop Y - readout Y) x skew / (RawSensorHeight x 1e6)` s | treated as Y 0 |
| `ISPHallData` | CFData, optional | `FigMotionComputeAverageSpherePosition`, `FigMotionGetMotionDataFromISP` | tolerated: no lens movement, sphere position 0 |

The `ISPHallData` layout (`FigMotionGetISPHallData`, 24B156 0x1b07114e4): `{ u32 version (0 or 1), i32 count }` then
`count` entries, version 0 `{ u64 host time; i32 x; i32 y }` (16 bytes), version 1 `{ u64 host time; i32 a, b, c, d }`
(24 bytes), positions in 1/256 units. Shorter than 8 bytes: -12783; a version above 1: -12781; a length other than
`8 + entry x count`: the assert `availableDataSize == requiredDataSize` and an error. Count 0, or the key absent, gives
no samples and no error. We have no lens position readout, so it is not given.
`FigMotionComputeAverageSpherePosition` averages hall samples over `[pts - ExposureTime / 2, pts - ExposureTime / 2 +
FrameRollingShutterSkew / 1e6]` (the constant at 0x1b0cabdf8 is 1e6: the skew is in microseconds).

After the frame's keys, VIS's `GVSExtractMetadataFromTopToBottomRows` needs, besides `CurrentFocusPosition` (given since
2026-12-09) and `PortType`, what the motion attachments node adds: `FramePTSSeconds` (always, even when the PTS offset
fails), and `MotionData` (CoreMotion's) or `MotionAttachmentsISPMotionData` (built from our per-frame `ISPMotionData`,
one sample at the frame's time) as VIS's `useISPMotionData` says. `FigMotionComputeQuaternionForTimeStamp` takes the
nearest sample within 1 s of the frame (interpolating when one each side is within 11-18 ms), so one sample a frame is
enough; with none within 1 s the frame fails (cold.19). `LensPosition`, `ScalingFactor` and the hall data are optional
there. [I] Which motion source VIS uses on this graph was not read (the selector calls are not resolved in our
disassembly): if it is CoreMotion's and the guest's CoreMotion gives no device motion, frames still fail; the next boot's
VIS line says.

**The fix.** Each frame's metadata (`frame_metadata`) now carries `ExposureTime`, `FrameRollingShutterSkew` and
`RollingShutterSkew`, and the per-format base `RawSensorWidth`, `RawSensorHeight` (the format's sensor size, as our other
rects) and `SensorReadoutRect` (0,0 and that size: the PTS offset is 0). The values come from `ocf_motion_times`
(`oneios_camera_formats.c`): the frame header's `exposure_lines x line_ns` and `line_ns x rows` (rows: `sensor_h`, else
the frame's height) when the host fills them; the host does not yet (both 0, `drivers/camera/oneios_camera_abi.h`), so
**an estimate**: the exposure is half the frame interval (16.7 ms at 30 fps, a 180-degree shutter) and the readout three
quarters of it, at most 33 ms (25 ms at 30 fps, 6.25 ms at 120 fps); both within the frame interval, rounded to the
microsecond. The phone's real exposure changes with the light; the estimate only places the motion samples, and with
our one identity sample a frame there is nothing to correct. The two CFNumbers are kept in the stream and made again
only when a value changes (three dictionary sets a frame, no allocation). `ISPHallData` stays absent.

**The line (once each time the graph starts a stream, and after a format change):** `stream NAME: motion metadata:
ExposureTime 0.01667 s (estimate: half the frame interval), FrameRollingShutterSkew = RollingShutterSkew 25000 us
(estimate: 3/4 of the frame interval, at most 33 ms), RawSensorWidth W, RawSensorHeight H, SensorReadoutRect 0,0 WxH,
PTS offset 0.000000 s, ISPMotionData 1 sample a frame, ISPHallData none`. Host tests: `tests/test_formats.c`
`motion_times` (the estimate at 10, 30 and 120 fps, the host's values, the caps, CMCapture's PTS offset).

**Booted in zm40 (85762a30):** the line came (`ExposureTime 0.01667 s (estimate ...)`) and `:2787`, `:500` and the
VIS -12783 were gone. VIS still dropped every movie frame, with a new error, next section.

### The movie's VIS without the video tone filter (2026-12-10, zm40; booted zm42, af969c24)

**The fault (zm40, `out/session-logs/zm40/ioslog.txt`).** From the recording's start (15:43:32.59) each movie frame logged
the VIS bundle's non-fatal `:2116` (err 0), `:134` and `:6421` (-12780, the GDC polynomial: no
`GeometricDistortionCoefficients` in the camera info, `GVSExtractGDCPolynomialFromCameraInfoByPortType` "gdcDict"; VIS
goes on without it). 91 frames later (35.934) and on every frame after: `signalled err=-12785 at <>:2131`, asserts at
`:8565` and `:9993`, `VIS: N. error -12785, VIS Processor ready callback, generating drop` (303 times); the writer's
`ending PTS: NaN`, the host's `encoder: session 3 closed after 18.8 s ...: frames in 0`.

**Where [F, `VideoStabilizationV2` of 24B156, symbols in the bundle].** `:2131` is
`sbp_gvs_cinematicAddMetadataToQuaternionAndSphereRingBuffers.cold.5`: the assert `smBuf.centerIndex >= 0` after
`-[GVSSmoothingBuffers openForNewData]`. The smoothing ring (`GVSSmoothingBuffers`, `2 x CinematicLookAheadFrameCount +
1` entries: 91, so N = 45) takes each frame's motion metadata (`openForNewData`, `commitData`); a full ring shifts and
lowers `centerIndex`; only an output frame (`sbp_gvs_gaussianAverageGetStabilizedSampleBuffer` ->
`incrementCenter`) raises it. Below 0 after 91 frames means no frame was ever output. The cause is in
`sbp_gvs_processSampleBuffer` after the metadata went in: with `LTMStabilizationMode` set (the processor option
`VideoSTFParameters`, `Version` >= 1), a frame whose metadata has no `kFigCaptureStreamMetadata_LTMLookUpTables` (the
ISP's local tone map curves, read by `-[STFVideoProcessorV1 prepareToProcessWithMetadata:]`) counts up, and from the
fourth such frame every frame lets the LTC texture go and leaves with no output and no error
(`sbp_ltm_deallocateLtcCorrectionTexture`, then the frame-done path; the sample buffer ring and the smoothing output are
skipped). CMCapture gives the processor `VideoSTFParameters` when `_cs_shouldEnableVideoSTF` says so: the connection's
`[[sourceConfiguration requiredFormat] isVideoSTFSupported]` (V54's video formats say `VideoSTFSupported`), no
Live Photo / moment movie, and the color space. A software ISP makes no LTM tables (our streams take
`LTMThumbnailMetadataEnabled` and make nothing), so video STF cannot run here.

**The fix (`OneiOSCamera.c` `oneios_camera_no_video_stf`, at the plug-in's load).** `-[FigCaptureSourceVideoFormat
isVideoSTFSupported]` answers NO, as on an iPhone without video STF (the pattern of `no_zsl`, `no_green_ghost`): no
`VideoSTFParameters`, `LTMStabilizationMode` 0, no LTM check, every frame goes through the smoothing ring to the
encoder: the movie is stabilized, without the tone filter. Rollback: boot argument `oneios-camera-stf=1`
(`docs/switches.md`). Line, once in cameracaptured: `stf: no local tone map tables (LTMLookUpTables) from a software
ISP: the movie's video STF answered off (isVideoSTFSupported NO)` (or `stf: kept (oneios-camera-stf=1)`). Not
host-testable (an Objective-C method of CMCapture); built for the guest.

Not fixed here: the per-frame `:134` / `:6421` GDC asserts (non-fatal) and `:2116` (err 0).

**What proved it on the phone (zm42, below):** in cameracaptured the `stf:` line, no `VIS: N. error -12785` and no
`<>:2131`; `ONEIOS CODEC: message` lines with `'efrm'` during a recording; xnuhost's `encoder: session N: 10 s: frames
in ~300, coded ~300 (keyframes 5)`; the movie writer's ending PTS a number (not `NaN`); the movie plays in Photos with
a picture.

**Booted in zm42 (af969c24):** the `stf:` line came, no -12785, and for the first time frames reached the encoder
(`encoder: session 3 closed after 20.6 s (HEVC 1920x1080): frames in 6, coded 6 (keyframes 2), 2 KiB, errors 0`).
What stopped the rest is the next section.

### The movie's look-ahead and VIS's refused draws (2026-12-10, zm42-zm43; booted zm44)

**Booted in zm44** (e67e16f6, `out/session-logs/zm44`): both `vis:` lines, the movie pool `'Back_PrimaryScaler_BufferPool'
2152x1540 'x420' x 8 = 75.9 MiB` (zm43: x 53, 502.5 MiB), cameracaptured steady at `403+119 MiB` through a 27 s recording
(zm42: 2343+642 and the Camera killed), no jetsam kill. The encoder still got only 4-8 frames a 10 s (`encoder:
session 3: 10 s: frames in 8, coded 8 (keyframes 2)`): 869 `a draw with AttachmentFormats is not built` refusals, each
a VIS `-12782` drop, the GPU path's part.

**The look-ahead (zm42 `out/session-logs/zm42/ioslog.txt`, zm43).** The Camera app asked cinematic extended enhanced
stabilization for the movie (the session's movie connection `VIS:5,0`; V54's 1080p30 format says `supports vis
(modes: standard, cinematic, extended, enhanced, preview)`). Its look-ahead is the format's
`CinematicVideoStabilizationExtendedLookAheadDuration`, 1.5 s: 45 frames at 30 fps, VIS's smoothing ring of 91 (zm40),
and CMCapture sizes the source's movie pool for it: zm43's `memory: pool 'Back_PrimaryScaler_BufferPool' 2152x1540
'x420' x 53 = 502.5 MiB` (VIS's own output pool: `'Tail 0 VIS Pipeline Stabilizer (GPU):PrimaryFormat' 1920x1080 'x420'
x 11 = 65.3 MiB`). In zm42 the recording started at 16:01:22.41 and its first frame reached the encoder at 28.28
(`compressing first video buffer 72452.5717`, the start's own time); in those 10 s cameracaptured's GPU memory went
`357+159 -> 1932+532 MiB` (`oneios-gpu-kinds: ... made +169 gone +4`), 10 s later `2343+642 MiB`; the guest fell to
`memorystatus_available_pages` 63712, the hub to `68 frames (6.1 fps) ... 2440 page faults a frame`, and jetsam killed
the Camera app (`killing_top_process pid 305 [Camera] (vm-pageshortage ...)`). In zm43 the graph did not even get its
first movie frame before the stop (`stopping while still trying to start recording ... timed out`, `encoder: session 4
closed after 28.1 s ...: frames in 0`), the pools at 2423 MiB. The look-ahead does not fit beside the rest of a ~5 GiB
guest.

**The fix (`OneiOSCamera.c` `oneios_camera_standard_vis`, at the plug-in's load).** Every `FigCaptureSourceVideoFormat`
is made (`-initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:`, wrapped; the source backings provider makes
the formats after the plug-in loads) from its dictionary without `CinematicVideoStabilizationSupported`,
`CinematicVideoStabilizationExtendedLookAheadDuration` and `CinematicVideoStabilizationExtendedEnhancedSupported`, as on
an iPhone without cinematic stabilization. `-isStabilizationModeSupported:` reads those keys (mode 2: supported and
cinematic; 3: also the look-ahead duration; 5: the duration and enhanced), so it answers NO for 2, 3 and 5 and keeps
standard (1), preview (4) and low latency (6). The format's dictionary is what `copyXPCEncoding` sends the Camera app
(`formatDictionary`), so the app sees the same modes and asks standard. Rollback: boot argument `oneios-camera-cvis=1`
(`docs/switches.md`). Lines, in cameracaptured: at load `vis: cinematic stabilization's 1.5 s look-ahead does not fit
beside the guest: the video formats are made without it, the movie is stabilized in standard mode
(initWithFigCaptureStreamFormatDictionary:pixelFormatOverride: wrapped)`, and once `vis: a video format's cinematic
stabilization taken out (it offered a look-ahead of 1.50 s): the movie is stabilized in standard mode` (with the switch
`vis: cinematic stabilization kept (oneios-camera-cvis=1)`). Not host-testable (CMCapture's Objective-C); built for the
guest.

**The refused draws (zm42, not fixed here).** After its first output VIS failed some frames with -12782
(`kCMBaseObjectError_UnsupportedOperation`): `VIS: N. error -12782, VIS Processor ready callback, generating drop`,
4 times in 15 s. The chain in `VideoStabilizationV2` (symbols in the bundle): `:1141` `"! _gpuProcessFailed"` in
`-[affineGPUMetal renderWithPixelBuffer:metadata:pixelBufferValidRect:ltmLUT:outputPixelBuffer:isAttachmentRendering:]`
("GPU operation failed"), `:1337` "GPU rendering has failed" in `-renderWithSampleBuffer:...`, then `:107`
`AffineTransformArrayApply`, `:5085`/`:5340` `sbp_gvs_createStabilizedPixelBuffer`, `:5892`
`sbp_gvs_createStabilizedSampleBuffer`, `:7478` `sbp_gvs_gaussianAverageGetStabilizedSampleBuffer`, `:8728`
`sbp_gvs_processSampleBuffer`. Each follows a command buffer the GPU runtime refused: `native-metal: command buffer
refused: drawIndexedPrimitives: indexed draw: a draw with AttachmentFormats is not built` (16 in the recording, none
before it). rt's `DrawKind::AttachmentFormats`: the pipeline state's colour formats are not the pass's attachments.
Read, not proven: `-[affineGPUMetal _transformInputPixelBuffer:outputPixelBuffer:ltmLUT:isAttachment:commandBuffer:]`
draws the output per plane (`R16Unorm` and `RG16Unorm` for `x420`, `R8Unorm`/`RG8Unorm` for `420f`) unless the frame
needs one pass (a transform grid wider than 2, the P3 to BT.2020 conversion, Smart Style or relighting attachments, an
LTM table); then it renders into one two-plane YCbCr texture of the output (pixel format 543 for `x420`, 540 for
`420f`/`420v`). Our bridge makes a two-plane YCbCr texture over a surface only as a GPU-converted read view (rt 0011,
`userland/metal/rt/bridge/src/abi/texture.rs`), which cannot be a colour attachment of that pipeline. Which of those
conditions held is not in the log. The fix belongs to the GPU path (a YCbCr colour attachment rendered and converted
back into the planes); a dropped frame gives its buffers back, so the drops do not hold memory.

**What proves it on the phone (not booted):** the two `vis:` lines; in the Camera app's log the 1080p formats `supports
vis (modes: standard, preview)` and the movie connection `VIS:1,...`; `memory: pool 'Back_PrimaryScaler_BufferPool'
... x N` with N well under 53; `compressing first video buffer` within about a second of `sending marker Start`;
cameracaptured's `oneios-gpu-clients` steady during a recording; no `killing_top_process ... [Camera]`; xnuhost's
`encoder: session N: 10 s: frames in ~300`, fewer by the refused draws while those last (`VIS: N. error -12782`).

## The hub's rate (2026-12-10, zm29-zm30: a lasting line)

Every 10 s while frames come the hub says `hub (camera R): 10 s: N frames (F fps), M made by the host and not read;
waited W ms, handed out in H ms (at most X) a frame: scaling S ms, the graph's handlers G ms (one at most Y)`: the
frames read from the kernel, the frames the host's camera made that this reader never saw (gaps in the sequence), the
time in the kernel's read, and the time handing each frame to the members, split into the scaling into the graph's
buffers and the graph's own handlers (its source node, which waits when a node downstream holds its buffers). The
runtime's helper and xnuhost have their own 10 s lines (`runtime/bridges/camera/README.md`, "The frame rate, at each
step").

zm29 (4080x3060 frames): `hub (camera 1): 10 s: 3 frames (0.0 fps), 272 made by the host and not read; waited 85.3 ms,
handed out in 20690.6 ms (at most 57609.2) a frame`, while the host made 30 frames a second: the preview ran at
0.4 fps (CMCapture's own `Preview metrics failure. Average frame rate: 0.40 fps`) because handing a frame to the graph
took seconds, not because frames were missing. zm26 and zm27 (1080p) show the same rate (`the frames stopped (82)` after
88 s). The split (scaling or the graph's handlers) is in the plug-in of zm30.

Since 2026-12-10 (camera-pf2) the line also says the frames' size, this process's page faults a frame (`task_info`
`TASK_EVENTS_INFO`, read once a line) and the graph's buffers filled for the first time (an IOSurface not among the
output's last 16): `hub (camera R): 10 s: N frames (F fps) of WxH, M made by the host and not read; ...; P page faults
a frame, B new graph buffers`. The CPU work of a frame is small (the 4080x3060 to 2304x1650 scaling takes 1.1 ms on a
desktop x86 core with `-O2`, measured 2026-12-10), so a slow `scaling` is the memory it touches: P high with B near 0 is the
frame buffers' pages (the kernel's or the pool's) faulting again each frame, B high is a pool that makes new buffers.

## The preview's faults, the scaler's bands and a photograph first (2026-12-10; host-tested, not booted)

**What zm35 showed.** The host streamed 1920x1440 at 30.0 fps; the hub handed out 13-24 fps, `scaling 21.0-48.0 ms` a
frame with `24-728 page faults a frame` into the graph's 2304x1650 buffers, and a photograph's 4080x3060 frames took
`scaling 706.8 ms` (`2610 page faults a frame`): its four bracket frames reached StillImage 7 s after the ask. The CPU
work is about 1 ms: the same scaling (a 1920x1374 window into 2304x1650) takes 0.92 ms on an M5 Max core and 1.2 ms on
the build PC (`tests/bench_scale.c`), so 20-47 ms of each frame were the memory, not the arithmetic. The kernel's lines
of those minutes: `oneios-perf` `kernel_task ... VM_pageout_scan` 4.2-11.9 s of CPU a 30 s and `0101: ... refmod
243132/463105` flushes; `oneios-top: cameracaptured ... fills 133597, own unmaps 139948` a 30 s. The cause read from
them (not proven on the phone): the graph's IOSurfaces are pageable, the pageout clears their pages' referenced bits,
and in the hosted pmap that clear unmaps the page from the task (hosted 0101), so each 16 KiB page of each buffer
faults again at the next write, about 30 us each (348 pages a 2304x1650 buffer, two buffers a frame with the ultra
wide). The kernel's frame buffers are wired kernel memory and off the pageout's queues.

**What changed.**
- **Wired buffers** (`OneiOSCaptureDevice.c` `wire_surface`): each buffer of the graph's pools the hub fills is wired
  with `mlock` the first time it is seen (its IOSurface's base address and allocation size), so the pageout leaves its
  pages and their mappings alone; the wiring goes when the pool frees the surface. The reader's mapping of the kernel's
  frame buffers is wired when it is made (`oneios_camera_reader.h` `wire_map`). Lines: `hub: the graph's buffers are
  wired as they come (the first: N KiB)`, `hub: a buffer of N KiB not wired: ERROR` (every 100th failure). Switch
  `oneios-camera-wire=0`.
- **Pages touched first** (`oneios_camera_touch_pages`): before the scaling the hub reads one byte a page of the frame
  and reads and writes back one byte a page of each buffer, on its own thread, timed: a mapped page costs nanoseconds,
  so these times are the faults of each side, and the bands below do not fault in turn on the task's one TLB lock.
- **The scaler in bands** (`oneios_camera_scale.c`): one job per call (column maps built once, each destination row
  reading source row `row * src_h / height`, the row the old running sum picked: the same bytes, checked by
  `tests/test_formats.c` `bands()`), a row that repeats the source row of the row above copied from it, the column maps
  on the stack up to 8192 columns (the 4224-wide photograph used the per-pixel running sum before: 12.3 ms, now 2.8 ms
  on one M5 core), and an output of 1 MP or more split into up to 8 bands of rows that `dispatch_apply_f` runs at once
  on the hub's QoS (now user-interactive). Line `hub: the scaler splits an output of 1 MP or more into up to N bands of
  rows (C CPUs)`. Switch `oneios-camera-bands=0` (one pass on the hub's thread). Since camera-lens21 the bands are made
  by the thread that asks and the scaler's own 3 helper threads, and an output of at most 4 MiB stays one pass ("zm130
  and zm132").
- **A photograph first** (`give_frame`): the StillImage output takes a frame before the streaming outputs, and a frame
  it took is not scaled into the preview too, unless the photograph asked a pre-bracket frame on the streaming outputs.
  Switch `oneios-camera-still-first=0`.
- **No 12 MP preview between two graphs** (`hub_ask_for`): with no output sized while the hub runs (the photo graph's
  outputs taken away before the video graph set its own: zm35 13:09:36 and 13:09:43, `the preview 4080x2920 for
  buffers of 0x0`, the HAL restarted at 12 MP for 1.6 s), the preview asked so far stays; the outputs' sizes ask again
  when the graph sets them. zm35's video graph (format 16, sensor 4224x3024) then asked `2152x1540` for its
  PrimaryScaler, which the hub followed.

**Benchmarks** (`tests/bench_scale.c`, ms a frame; before = 48bc77b1's scaler):

| Case | M5 Max, before | M5 Max, one pass | M5 Max, 8 bands | build PC (x86), before | one pass | 8 bands |
|---|---|---|---|---|---|---|
| 1920x1440 (window 1920x1374) into 2304x1650 | 0.92 | 0.73 | 0.21 | 1.15-1.29 | 0.83-0.97 | 0.32 |
| 4080x3060 (window 4080x2920) into 4224x3024 | 12.27 | 2.75 | 0.55 | 12.2-13.2 | 3.7-5.9 | 1.47 |
| 4080x3060 (window 4080x2922) into 2304x1650 | 0.97 | 0.90 | 0.23 | 1.3-1.6 | 1.3-1.5 | 0.42 |

**The line** (the part after `new graph buffers` is new): `hub (camera R): 10 s: N frames (F fps) of WxH, ...; P page
faults a frame, B new graph buffers; pages touched first: the frame's T1 ms, the graph's buffers' T2 ms a frame;
scaled in up to K bands; graph buffers wired W (M MiB), not X; frame buffers wired|not wired|not asked|not mapped`.
**What the next boot must show:** F near 30 in the preview (the xnuhost line `camera: 10 s (role 1): N frames to the
guest (F fps), M made while it had no buffer posted` with M near 0), `scaling` a few ms, T1 and T2 near 0 (above 1 ms:
that side still faults; the cause read above is then wrong for it), P far below 24-728, `frame buffers wired`, W
growing with the pools and X 0; a photograph's `stream Back Camera: the photograph's frame N is given` lines within
a few hundred ms of `asked again for 4080x2920 ... (a photograph)`; at PHOTO to VIDEO no `asked again for 4080x2920
... (the preview)`. **Not done:** a GPU path (a Metal compute or blit in cameracaptured: metal2vulkan's compiles there
took over 20 s, `docs/gpu.md` "The compile deadline"), left for when the CPU path's numbers are in.

## The wired set bounded, the copy's room and its wiring (2026-12-10, zm37; booted zm39)

**Booted in zm39** (85b9cf97, `out/session-logs/zm39`): the hub handed out `300 frames (30.0 fps) of 1920x1440, 0 made
by the host and not read; ... scaling 1.9 ms ... 0 page faults a frame, 0 new graph buffers; ... the lock and wiring
0.03 ms a frame; 0 page faults a read; ... graph buffers wired now 4 (38 MiB), unwired 231` (zm35: 13-24 fps, scaling
21-48 ms, 24-728 faults a frame); no jetsam kill. The photo still failed there, on GPU memory (`vkAllocateMemory
failed` in cameracaptured at 1425+584 MiB, once the Photonic engine made its processing buffers), not on the hub.

**What zm37 showed** (5e21d858 booted). The host gave the guest 28.9-29.4 fps; the hub handed out 13.1-24.0 fps of
1920x1440, `scaling 10.5-99.4 ms`, `241-1441 page faults a frame`, `31-95 new graph buffers` a 10 s (zm35 and zm36:
0-26), the buffers' touch time down from 19.36 ms to 0.07-0.44 ms, `graph buffers wired 97 ... 431 (2429 MiB)` and
`frame buffers not mapped`. What the kernel's lines of those minutes say:
- The wired count was a sum, not what stayed wired: `oneios-wired: owners` at 13:37:17 gives `MLOCK 91` MiB (zm35,
  before the wiring: 16). A pool that frees a surface unmaps it and the unmap takes the user wiring with it; nothing
  was kept alive by the plug-in.
- The memory that grew is the graph's own Metal: `oneios-gpu-kinds: cameracaptured own task 96 (1717 MiB)` (Turnip's
  buffers and textures in cameracaptured, `OneiOSAdreno.cpp` "own task"; zm35 and zm36: 750-913 MiB at most), with
  `wired IOSurface 66 (329 MiB)`. The guest ran out of memory: `oneios-mem: free 1 MiB ... wired 3808, compressor
  312 MiB holding 1016 MiB` (13:36:46), `oneios-pressure: level warning`, and the pageout's flushes (`0101: ...
  page_protect 331795/1229101, refmod 190801/194643` a 30 s) made cameracaptured fault 160,730 times a 30 s
  (`oneios-top`), about 233 a frame: the hub line's 241 are this process's faults on all its threads. The graph's
  new buffers (95 a 10 s) came in the same minutes; a pool flushed under memory pressure is the likely cause (a guess:
  nothing in the log names the pool's reason). Not changed here: the Metal memory is the graph's.
- `frame buffers not mapped`: `IOConnectMapMemory64` of the frame buffers was refused, so every frame came through
  selector 2, the copy, which asked the kernel for the whole scratch (18.9 MB). The kernel prepares (wires) the caller's
  buffer for each read and completes it after (`OneiOSCameraService.cpp`): 1,152 pages a frame for a 4 MB picture, and
  the scratch's pages were pageable between frames in a guest short of memory.

**What changed.**
- **The wired set** (`OneiOSCaptureDevice.c` `wire_keep`, `wire_sweep`, replacing `wire_surface`): only a streaming
  output's buffer is wired (a photograph's is filled once), at most `WIRED_MAX` 24 (the least recently filled one is
  let go for a new one), and each one the hub has not filled for `WIRED_IDLE_FRAMES` 60 frames is let go, all of them
  when the hub's frames stop. No reference is taken: a surface found again by its ID (`IOSurfaceLookup`) at the same
  address is unwired (`munlock`); one not found, or whose address a new surface holds, is counted gone (its wiring
  went with its unmap). The counts are what is wired now.
- **The copy's room** (`oneios_camera_reader.c` `copy_room`, `copy_cut`): the user client's read asks the last
  frame's size rounded up to a page (a 1920x1440 frame: 4,064 KiB, 254 pages, not 1,152), growing at once (a frame cut
  short is read again with the whole scratch: `read again whole N`) and shrinking after 30 smaller frames in a row.
  With `wire_map` (the hub sets it: `oneios-camera-wire`) that part of the scratch is wired, so the pageout cannot take
  its pages between two reads; `close` unwires it.
- **The reasons in the line**: the map's refusal (its `kern_return_t`), the copy's room and wiring, the lock and wiring
  time inside `scaling`, and the page faults during a read (one frame in four, two `task_info` calls).

**The line** (the part after `pages touched first`): `...; the lock and wiring T3 ms a frame; P2 page faults a read;
scaled in up to K bands; graph buffers wired now W (M MiB), unwired U, gone G, refused X; frame buffers mapped [and
wired]` or `frame buffers not mapped (0xE): copied into R KiB, wired|not wired[: ERROR], read again whole N`. The first
wiring says `hub: the streaming outputs' buffers are wired while the hub fills them (the first: N KiB; at most 24, let
go after 60 frames unfilled)`.

**What the next boot must show:** W at most 24 and steady (not growing with the frames), `oneios-wired: owners ...
MLOCK` near M plus R, `copied into 4064 KiB, wired` for a 1920x1440 preview (or `frame buffers mapped and wired` on a
kernel that maps them), P2 near 0, and the hub's fps against `oneios-mem: free` (with the guest short of memory the
faults of the other threads stay). **Not done:** why the map is refused (E says; the frame buffers are
`kmem_alloc_contig(... KMA_KOBJECT ...)` kernel-object memory, which a user mapping of a `withAddressRange(kernel_task)`
descriptor may not reach: a guess until E is read) and a kernel whose frame buffers map (a kernel change and a
`kernel.kc`); the graph's Metal memory (1.7 GiB in zm37).

## The graph's pools bounded, the lenses' buffers kept wired (2026-12-10, zm52; host-tested, not booted)

**What zm52 showed** (`out/session-logs/zm52`, a lens-switching run). The hub started at `217 frames (21.7 fps) of
1920x1440 ... scaling 23.1 ms ... 745 page faults a frame, 52 new graph buffers` and after the switches fell to
`54 frames (5.1 fps) ... scaling 128.3 ms ... 3101 page faults a frame, 93 new graph buffers`, then 2.6-3.7 fps with
19-29 new buffers a 10 s; CMCapture said `Preview metrics failure. Average frame rate: 1.36 fps. Average latency:
21.514 sec.` and jetsam killed the Camera and cameracaptured at 18:02:12 (vm-pageshortage). The kernel's lines of
those minutes: `oneios-mem: free 22 MiB ... wired 2872` (18:01:25), then `wired 4300`, `oneios-wired: ... GPU blobs:
own 2308, imported 1068`, `kext com.apple.iokit.IOSurface 906` MiB (18:01:56), `oneios-pressure: level warning`.
The camera's `memory:` lines: the streaming outputs' pools are `MaximumBufferAge = 0; MinimumBufferCount = 6`
(2304x1650 '420f', 5.5 MiB a buffer), and the Metal textures over such surfaces, each converted into an image of its
own by the Metal runtime, reached `64 surfaces, 64 textures` at 18:01:46. The cause read from them: CoreVideo makes a
new buffer whenever none has come back to the pool, and the graph, once behind, held every frame it had; each new
buffer was a fresh IOSurface (its pages fault on the hub's first write, beyond the wired set's 24), a new converted
image in the GPU's memory, and, with MaximumBufferAge 0, never freed. Less memory made the pageout unmap more of the
buffers' pages, the hub slower, the graph further behind and the pool larger again.
zm54 (camera-lens2 and metal-surfheap, a lens run) the same: the hub's `46, 10, 28, 52, 38, 50, 33, 30 new graph
buffers` a 10 s with 21.0 then 2.4-6.4 fps, the Metal runtime's GY row `cv 24 s 24 t 42 h 42 f 0` then `cv 103 s 103
t 162 h 162 f 0` (103 surfaces under converted images, none freed: their pools never free a buffer), xnuhost's `frame:
10 s: 59-87 guest frames`, and jetsam's kill again. The images are freed when their textures go (zm53's GY row: `f 42`
in cameracaptured once a graph was torn down, `f 824` in another process), so the textures live because the surfaces do.

**What changed** (`OneiOSCaptureDevice.c`).
- **The pools bounded** (`pb_pool_create_bounded`, `oneios_camera_pool.c` `ocp_pool_bound`): a streaming output's
  buffer of the graph's pool is made with `kCVPixelBufferPoolAllocationThresholdKey` at the pool's
  `MinimumBufferCount` plus the `OCP_HELD` 3 the hub keeps after a frame (9 for the preview's 6). At the bound the pool
  answers `kCVReturnWouldExceedAllocationThreshold`, `ocp_acquire` gives an idle held buffer back to it, and when none
  is idle the frame is dropped (as an ISP whose fixed ring is full drops one) rather than a buffer made: the graph's lag
  stays a few frames and the pool's memory, and the converted images over it, fixed. Stills (a photograph's bracket)
  and a pool of the plug-in's own are not bounded. Line at the first frame: `hub: a streaming output's pool makes at
  most its MinimumBufferCount and 3 held buffers (oneios-camera-pool-bound=0 lets it grow)`; an output's
  `the graph's pool has no idle buffer to spare (N frames dropped, S in-use skips; its bound B buffers)` every 300th
  drop. Switch `oneios-camera-pool-bound=0` (the pools grow, as before).
- **The lenses' buffers kept wired** (`WIRED_MAX` 24 -> 32, `WIRED_IDLE_FRAMES` 60 -> 900): only the master lens's
  outputs are filled, so a switch left the other lens's buffers unfilled and after 2 s unwired; a switch back wired each
  again on its first fill (an `mlock` faulting in 352 pages, about 10 ms a buffer, in the frames right after the
  switch). Three lenses' bounded preview pools are 27 buffers, which the pools keep whether wired or not; now up to 32
  stay wired for 30 s unfilled, and all go when the hub's frames stop.
- **The hub's line in two**: the log cut it after `graph buffers wired now`, so the wiring and the frames' source
  never showed. Now `hub (camera R): 10 s: N frames (F fps) of WxH, ...; P page faults a frame, B new graph buffers,
  C not made (their pool at its bound), D frames dropped for want of a buffer` and `hub (camera R): 10 s, the pages:
  touched first: ...; graph buffers wired now W (M MiB), unwired U, gone G, refused X; frame buffers ...`.

**Tested:** `tests/host.sh` (`ocp_pool_bound`); `tests/host-mac.sh` takes buffers of a pool of MinimumBufferCount 2
until the bounded call refuses (5 buffers), checks a buffer given back is given again and that the unbounded call still
grows the pool (62 checks on the Mac, 2 failed: the sensor-RAW pool requirements check at line 121, which fails the
same way at 1fd09244 without this change). Built on the Mac as `out/camera-fps` (`oneios-tool build guest camera`:
H9ISP.mediacapture sha256 `428910f7...`, CDHash `b84722af...`). **What the next boot must show:** the hub's `30.0 fps`, `B new graph buffers` 0 after the start (and
after each lens's first frames), `C not made` and `D frames dropped` near 0 while the preview keeps up, `page faults a
frame` near 0 and `scaling` under 3 ms through lens switches, `graph buffers wired now` at most 27 and steady, the
camera's `Metal textures over IOSurfaces '420f' 2304x1650 ... as format 540` count staying at the pools' 9 a lens (not
64), `oneios-mem: free` not falling to tens of MiB, and xnuhost's `frame: 10 s:` guest frames near the display's rate.
**Not done:** the Metal runtime still holds one converted image (14.5 MiB, narrow) for every live texture over a
two-plane surface, used or not (`docs/gpu.md`); with the pools bounded that is the pools' surfaces, not a growing set.

## The preview at the ISP's size (2026-12-10; built, not booted)

zm31 (S25 Ultra, 5.4 GiB of guest RAM): `hub (camera 1): reading frames through AppleH9CamIn, 4096x2932 at 30 fps asked`,
then `10 s: 89 frames (8.9 fps), 257 made by the host and not read; ... handed out in 97.1 ms ... a frame: scaling
101.0 ms`, while the helper copied 30.2 fps of 4080x3060 and xnuhost gave the guest 13.6 fps (`166 made while it had
no buffer posted`). The cause: the hub asked the photo format's whole picture (format 19's sensor size scaled into
4096x3072, a 1.4:1 shape the HAL does not list, so the host took its largest size, 4080x3060) and scaled every 12 MP
frame into the 2304x1650 PrimaryScaler buffer on the CPU, about 100 ms a frame, holding the kernel's frame buffer
meanwhile (the host's frames with no buffer posted).

The fix (`hub_ask_for`, `ocf_hub_asks`, the host's `pick_size_within`):

- **The preview is asked at its own size.** The hub asks the size of the largest output the graph streams
  (PrimaryScaler, SecondaryScaler, IntermediateTap: their `VideoOutputConfigurations` Width and Height), within the
  transport and the camera's largest picture (the kernel's list). The host takes a size of the HAL's list of the
  camera's whole field of view near it (`runtime/bridges/camera/README.md`, "Sizes and rates"): for 2304x1650 on the
  S25 Ultra 1920x1440, which the ISP scales in hardware. The plug-in then scales a 2.8 MP frame (or copies one of the
  same size: a 1920x1080 video preview from 1920x1080) instead of a 12.5 MP one; the helper copies and xnuhost moves
  4.1 MB a frame instead of 18.7 MB.
- **A photograph is the full picture.** When CMCapture asks for one (`StillImageCaptureNow`), the hub asks the active
  format's whole picture (as before: 4080x2920 within the S25 Ultra's 4080x3060, the host gives 4080x3060), gives
  StillImage the first frame of another size than the preview's (`ocf_still_frame_ok`; after 60 frames any frame, so a
  host that gives one size for both never stalls a photo), then asks the preview's size again. The preview's own outputs
  keep their frames meanwhile. Cost: two restarts of the HAL's stream per photograph (about 0.7 s each at zm31's
  start: the preview pauses, the shutter waits for the first full frame). Where both asks are one size (the S24
  Ultra's 1920x1080 transport: both 1508x1080) nothing restarts and the next frame is the photograph, as before.
- **Off switch:** the boot argument `oneios-camera-preview-ask=0` asks the full picture for the preview too (before
  2026-12-10); its line `oneios-camera-preview-ask=0: the hub asks the format's full picture for the preview too`.
- **Lines:** `hub (camera R): reading frames through AppleH9CamIn, WxH at F fps asked (the preview; a photograph WxH)`,
  `hub (camera R): asked again for WxH at F fps (a photograph|the preview)`, `stream S: the photograph is given (WxH)`,
  the hub's 10 s line above with the frames' size.
- **Expected at the next S25 Ultra boot:** `reading frames ..., 2304x1650 at 30 fps asked (the preview; a photograph
  4080x2920)`; the helper's `hal: camera 0 (wide) 1920x1440 at 30-30 fps (asked 2304x1650 ...)`; `hal: 10 s: ~300
  pictures copied (30 fps) of 1920x1440`; xnuhost's `camera: 10 s (role 1): ~300 frames to the guest (30 fps), D made
  while it had no buffer posted` with D near 0; the hub's `10 s: ~300 frames (30 fps) of 1920x1440` with `scaling` well
  under 33 ms. Not run on a phone yet: whether the remaining 2304x1650 writes into the graph's buffers fault per frame
  is what the line's page faults and new buffers will say; if they do, the next step is the GPU (the graph's own
  Metal) or a preview buffer the graph sizes to the ISP's frame, not more CPU.
- **Not done:** a second, full-size HAL stream beside the preview's (the photograph without a restart): the helper's
  HAL session has one output stream (`backend_hal.rs` `write_session_configuration`), and the guest asks for a
  photograph only by a new size.

Host tests: `tests/test_formats.c` `hub_asks` (13 checks: zm31's asks, the S24 Ultra's single size, the still frame's
rule); `cargo test -p onecamera` `meta::tests::preview_sizes_at_the_isp` (the S25 Ultra's list).

**zm34 (2026-12-10): the preview was still asked at 12 MP, and scaled three times a frame.** zm34 booted the above:
`hub (camera 1): reading frames through AppleH9CamIn, 4080x2920 at 30 fps asked (the preview; a photograph 4080x2920)`,
the hub at 8.8-21.9 fps with `scaling 23.8-118.2 ms` a frame, while the graph's PrimaryScaler buffers were 2304x1650
(`Back Camera PrimaryScaler: the first picture given (2304x1650 '420f' from 4080x3060)`). Two causes, both ours:

- The Back Camera's PrimaryScaler configuration in the Photo format names its `BufferPool` and no `Width` or `Height`
  (`stream: an output's configuration without a CropRect`), so `streamed_output_dims` found no streamed output and the
  preview was asked at the full picture. It now takes an output's size from its pool's pixel buffer attributes
  (`output_buffer_dims`; the configuration's `Width` and `Height` only without a pool): the buffers the hub fills.
- Every frame went to all three lenses' PrimaryScaler (`stream Back Telephoto Camera: stopped (1126 frames, 1076
  pictures given ...)`): CMCapture gives the secondary lenses' configuration in the group's `PrimaryStreamConfiguration`
  (`SecondaryStreamConfigurationByPortType`; in Photo: telephoto `PrimaryToSecondaryFrameRateRatio` 15,
  `StreamingOutputsEnabled` 0, ultra wide 1 and 1; in Video both 10 and 0), not in the stream's
  `SynchronizedStreamsSecondaryStreamConfiguration`, which never came. The group now applies it to each lens
  (`group_secondaries`): its frame ratio, and with `StreamingOutputsEnabled` 0 no frames on its outputs (a photograph
  asked of that lens still gets its frame). In Photo the hub now fills two buffers a frame (wide and ultra wide), in
  Video one.

With both, a preview frame is a 1920x1440 picture (4.1 MB) scaled into one or two 2304x1650 buffers, not a 12.5 MP
one scaled into three: no 12 MP frame is scaled in the preview path, and the GPU copy asked for after zm34 is not
needed for it (its premise, a 4080x2920 PrimaryScaler, was the missing `Width`, not the graph's buffers). The hub's
count of new graph buffers now remembers the last 64 IOSurfaces of each output instead of 16 (a pool of more buffers,
cycled in turn, counted as new on every frame).

- **Lines:** `stream Back Camera: the preview 2304x1650 for buffers of 2304x1650, a photograph 4080x2920 (format
  4224x3024)` (said when the asks change), `group Back Triple Camera: Back Telephoto Camera: one frame in 15 (a
  secondary), none on its streaming outputs`, `group Back Triple Camera: Back Ultra Wide Camera: one frame in 1 (a
  secondary)`.
- **Off switch:** `oneios-camera-secondaries=all` gives every back lens every frame, as before (its line
  `oneios-camera-secondaries=all: every back lens gets every frame ...`); `oneios-camera-preview-ask=0` as above.
- **Expected at the next S25 Ultra boot (built, not booted):** `reading frames ..., 2304x1650 at 30 fps asked`; the
  helper's `hal: camera 0 (wide) 1920x1440`; the hub's `10 s: ~300 frames (30 fps) of 1920x1440` with `scaling` a few
  ms; at the stop `stream Back Telephoto Camera: stopped (N frames, 0 pictures given ...)`; the page faults a frame and
  the new graph buffers near 0 once the pools are filled.

## A stream given back while it streams (2026-12-10; built, not booted)

zm31, the switch from PHOTO to VIDEO: the vendor gave the three back streams back
(`device: streams given back (3)`) and asked for them again 0.1 s later (`device: streams asked for (3)`, then
`format 16`). The plug-in had stopped them at the give-back and posted StreamStopped (`stream Back Camera: stopped (19
frames ...)`, `hub (camera 1): the frames stopped (20)`); BWFigCaptureStream got the notification while it still
counted the stream as streaming (`fcs_handleStreamStoppedNotification: ... streaming: 1`), the new graph's source nodes
started (`BWGraph start: started source node <... Back Camera>`) without calling the stream's Start (no `the graph
starts the stream` line after it), and no frame came again: the preview froze and the video recorded nothing (its
timer at 00:00:00, `captureSession_FileSinkStartRecording` with no frame).

Now (`device_relinquish_streams`, `device_request_streams`, `give_back_expired`): a stream given back while it streams
keeps the phone's camera and the hub running, and its outputs get no frame (they were the old graph's); asked for again,
it gives frames to its outputs again once the new graph has set them (`VideoOutputsEnabled`, the last of
the three a graph sets, or both `VideoOutputHandlers` and `VideoOutputConfigurations`) or starts it, and the hub follows the new format's size. A stream not
asked for again within 3 s is stopped as before (StreamStopping, StreamStopped, the camera closed). Lines: `stream S:
given back while it streams: the camera stays open 3 s for the next graph`, `stream S: asked for again while it
streams: kept streaming for the new graph`, `stream S: the new graph set VideoOutputsEnabled: its frames go on (the stream
kept streaming across the switch)`, `stream S: given back and not asked for again in 3 s: stopped`. Expected at the next
boot's PHOTO to VIDEO switch: those three lines, `hub (camera 1): asked again for 1920x1080 at 30 fps (the preview)`
(format 16's output), and the hub's 10 s lines going on, with no `the frames stopped` until the Camera app closes.

## The photograph's buffers ready before the shutter (2026-12-11, zm80; booted zm81, retired)

zm80's Live Photo ended -11800. The movie was never made: `BWIrisStagingNode ... can't open valve for captureID:15
because there isn't enough video (... still was captured 2531.2ms ago). Hit error -16955`. The first still came from
the host 354 ms after the ask (`hub (camera 1): still 1 came`, 02:25:39.444), but it was given to CMCapture only at
02:25:41.865 (`Back Camera StillImage: the first picture given`). By then the video that the Live Photo needs from
before the still had left the staging queue. Two costs made up those 2.4 s, both on the hub thread:

- Our StillImage pool was made at the first still, and each of its 4032x3024 'xf20' buffers (35 MiB) was new. Faulting
  their pages in took about 1 s a still: the hub line said `the graph's buffers' 30.24 ms a frame` over 138 frames.
- Scaling into them took about 1 s more (`scaling 34.2 ms` a frame). This guess is not measured: iOS's 16 KiB page is
  four of the host's 4 KiB pages, and `touch_buffer` writes one byte every 16 KiB.

The whole 4-frame bracket took 9 s.

**The fix (retired 2026-12-11, booted once in zm81).** `still_warm` made the StillImage output's pool of ours 60 frames
after the stream's start, once CMCapture's still size was known, and warmed 5 of its buffers (every 4 KiB written) on
a utility queue. zm81 showed it could not work: CMCapture sets the pool-less StillImage configuration
(`{ RetainedBufferCount = 4; }`) at the shutter (`StillImage: no pool of the graph's in the configuration` at
09:18:16.049, 22 ms before `a photograph asked for StillImageCaptureNow`), so the warm-up started with the photograph,
ran 43 s at the utility QoS (`5 buffers made ready ... (174 MiB, 43077 ms on a utility queue)`) and competed with the
bracket's own faults. The boot word `oneios-camera-still-warm=0` is gone with it. The next section is the fix that
replaced it.

## The stills given off the hub (2026-12-11, zm80-zm81; built, not booted)

**What zm81 showed** (daylight, `out/session-logs/zm81`; zm80 the same at night). Each still of the still lane came
from the host 285-502 ms after its ask, and the hub gave it 1.2-1.6 s later (`hub (camera 1): still 1 came` 09:18:16.574,
`the photograph's frame 1 is given` 09:18:17.920; zm80's first: 2.4 s). The hub gave the four stills itself, with
`members_lock` held, so no preview frame went out meanwhile. The hub's 10 s line of the photograph: `162 frames (14.9
fps)`, `127 made by the host and not read`, `scaling 31.3 ms`, `the graph's buffers' 27.32 ms a frame` (the
preview's frames take 3 ms and 0.05 ms). Spread over the 4 stills, that is about 1.1 s touching a fresh 35 MiB
4032x3024 'xf20' buffer (one access each 16 KiB) and 1.3 s scaling into it a still: the faults of its pages, about
0.12 ms each 4 KiB host page. The scaler's arithmetic is a few ms (`tests/bench_scale.c`). The Live Photo's movie got
the gaps: `BWIrisStagingNode closeValve ... Average FPS 4.74`, `exceeds discontinuity search limit`, the movie's
encoder session (HEVC 1920x1440) `frames in 4`, `DidFinishProcessingLivePhoto (Error -11800)`. The bracket took 6.3 s
from the first ask to the last frame given (zm80: 9 s).

**What changed.**
- **The still queue** (`OneiOSCaptureDevice.c` `still_hand_off`, `still_run`). The hub copies a still into a still
  slot of its own, since the reader's buffer is the next read's. The copy is about 19 MB into memory already wired
  and touched: a few ms. A serial dispatch queue at the user-initiated QoS then gives the still to the members that
  wanted it. That is below the hub's user-interactive, so the preview goes first. Meanwhile the hub reads and gives
  the preview on. The giving holds `still_give_lock`, not `members_lock`. `stream_stop_locked` takes that lock after
  it removes the stream, so a stream that leaves is never given a still after its stop returns. The members are
  retained for the job and released after the lock. Each still's time is worked out by the hub as it came, in order
  with the stream's frames, and its capture result travels with it (`frame_meta_of`'s `still_meta`).
- **The next still asked as soon as one came.** The stills on the queue count as asked: the stream's
  `lane_inflight` and `ocf_still_lane_next` give the slot after them. A still is not asked while both slots are in
  use. A still that came for a later slot after an earlier slot's still was not given is dropped, and that slot is
  asked again (`stream ...: a still asked for the photograph's frame N came while frame M was not given`).
- **The slots** (`still_slots_make`, `ocf_still_slot_take`). There are 2 slots of `STILL_SLOT_BYTES` (19 MiB:
  4352x3072 NV12). They are made on the still queue 30 frames after the hub starts with the still lane on (mmap,
  mlock, every 4 KiB touched in bands), and let go after the stills handed before the hub stopped. Without a slot
  the hub gives the still itself, as before: none made yet, a still larger than a slot, or the queue switched off.
  The still's line then says `(on the hub: ...)`.
- **A photograph's buffers wired** (`still_wire`). A still buffer is wired (mlock) before it is touched and stays
  wired while the hub runs: at most 6 buffers (about 210 MiB at 4032x3024 'xf20'), the least recently filled one let
  go for a new one, all when the hub stops. The pool of ours keeps its buffers (MaximumBufferAge 0,
  MinimumBufferCount 2), so a later photograph's frames go into buffers whose pages are in. Basis: the streaming
  buffers, wired before they are touched, cost about a third as much a MiB in the same boot (zm81's first 10 s: 16
  new 2304x1650 buffers, `wiring 0.35 ms` and `touched 1.83 ms a frame`; an estimate from the 10 s averages).
- **The still's pages touched at the host's 4 KiB, in bands** (`touch_buffer` with a still's times,
  `oneios_camera_touch_pages_bands`). A 16 KiB step left three host pages of four to fault in the scaling. The bands
  are up to the scaler's (8) of at least 1 MiB each, run at once by `dispatch_apply_f`. The streaming buffers keep the
  16 KiB step on the hub.
- A still's times go to its own line, not to the hub's 10 s line, whose `scaling` and `the graph's buffers'` are now
  the preview's.

**Rollback.** Boot word `oneios-camera-still-queue=0` makes the hub give every still itself, as before (the still
wiring and the 4 KiB touch stay; `oneios-camera-wire=0` takes the wiring away too).

**The line, one a still** (a lasting line): `hub (camera R): still N given in T ms after it came (on the still queue):
copied C ms, waited Q ms, buffer B ms, wiring W ms (wired now|wired before|refused: E|not asked), touched P ms in K
bands, scaled S ms, the handler H ms; F stream frames read meanwhile; the photograph's buffers wired N (M MiB)`. T runs
from `still N came` to the end of its giving. C is the copy into the slot on the hub, Q the wait for the queue, and
F the stream frames the hub read meanwhile: the preview went on, about 30 a second.

**Proof lines** for the next boot:

| Line | Expected |
|---|---|
| `hub: 2 still slots of 19 MiB made for the stills given off the hub (...)` | once, about 1 s after the camera opens; its ms says what wiring and touching 38 MiB cost |
| The still's line, the bracket's first still | `given` with `(on the still queue)`; T well under 1 s (zm81: 1346 ms; zm80: 2.4 s); C a few ms; F about T x 30 / 1000 |
| The still's line, a later photograph's stills | `wired before` (the pool's buffers reused; the first photograph's four are new: `wired now`), `touched` and `scaled` a few ms each |
| `hub (camera 1): still N asked` | the next one right after `still N-1 came`, not after it is given (while a slot is free); the 4-frame bracket from the first ask to the last still given well under zm81's 6.3 s (the asks alone take about 1.4 s: 0.3-0.5 s a still) |
| The hub's 10 s line over the photograph | near 30 fps, `made by the host and not read` near 0 (zm81: 14.9 fps, 127) |
| `BWIrisStagingNode` | no `exceeds discontinuity search limit`; `Average FPS` near 30 (zm81: 4.74); no `can't open valve` |
| The Live Photo movie's encoder session | about 90 frames in (zm81: 4) |
| `DidFinishProcessingLivePhoto` | without `(Error -11800)` |

**Tests.** `tests/host.sh`: `still_slots()` in `tests/test_formats.c` checks the slots (taken, busy, none made, too
large, given back), the next still after those in flight and the bands of a page touch (they cover the buffer once, in
page multiples, and the banded touch keeps the bytes). Built for arm64e iOS 27 on the Mac, and `tests/host-mac.sh`
ran with the 2 known failures at `test_device_mac.m:123`. Not booted. **Not done:** whether faults run in parallel in
the hosted kernel is not known. If they do not, the bands only save the threads' own time, and the still's line will
show it (`touched` against the bands). The JPEG decode of 5.2 (the movie's frames) is a separate gap.

**zm85 (booted 2026-12-11, camera-still9):**

- **What worked:**
  - The Live Photo saved without -11800 for the first time: `DidFinishProcessingLivePhoto` with no error, and `IMG_0067.MOV` written (HEVC 1920x1440).
  - The slots were made (`2 still slots of 19 MiB made ... (287 ms: wired 42 ms, touched 245 ms in 8 bands)`).
  - Each still took 548-1094 ms from came to given on the still queue (zm81: 1.2-1.6 s on the hub). The next still was asked right after the one before it came.
- **What did not:**
  - The movie had 7 frames over 1.25 s. The staging node's `Average FPS 8.70` with `exceeds discontinuity search limit`.
  - The hub's 10 s line over the photograph read `25.0 fps, 51 made by the host and not read ... (at most 661.4)`.

The 661 ms frame is the first still's `buffer 657.8 ms`. `give_frame` holds the stream's lock while `deliver_locked` takes the still's buffer (`output_buffer`): there the pool made its first 35 MiB IOSurface. The hub takes the same lock for that stream's preview frame. Wiring, touching and scaling already run outside the lock.

**Fixed 2026-12-11 (built, host-tested, not booted):** the still queue makes the buffer ahead, outside the lock (`still_buffer_ahead`). Only the pool is chosen under the lock (`output_pool`, split out of `output_buffer`). The queue takes a buffer of that pool, wires and touches it, and gives it back. A photograph's pool keeps its buffers, so `output_buffer` under the lock then takes one that is already made.

**Proof lines** for the next boot:
- The still's line says `buffer B ms (made ahead outside the stream's lock in A ms)`, with B a few ms and A carrying the cost.
- The hub's 10 s line over the photograph shows `at most` well under 100 ms and near 30 fps.
- `Average FPS` is well above 8.7 and the movie has far more than 7 frames.

**Rollback:** `oneios-camera-still-queue=0`.

**zm86 (booted 2026-12-11, camera-still10):**

- **The stall is gone:** the hub's 10 s line over the photograph read `29.5 fps, 5 made by the host and not read ... (at most 90.9)`.
- **The buffer moved its cost to the still queue:** it took `made ahead outside the stream's lock in 2201.0 ms`, beside the photograph's processing setup.
- **The first still came too late:** it was given 2351 ms after it came. The Live Photo's valve refused it (`can't open valve ... there isn't enough video`), and `DidFinishProcessingLivePhoto (Error -11800)` came again.
- **Touching wired buffers again:** stills of buffers `wired before` still spent 210-330 ms `touched`.

**Fixed 2026-12-11 (built, host-tested, not booted):** two changes.

- **The buffer made at the ask:** the hub queues `still_ahead_run` on the still queue when it asks a still, so the buffer is made while the HAL exposes it (300-640 ms). `still_run` makes one again only when the pool has none to spare.
- **No second touch:** a buffer `wired before` is not touched again (in `still_buffer_ahead` and `deliver_locked`). It was touched when it was wired, and its pages stayed in.

**Proof lines:**
- `stream ...: the photograph's buffer made at the still's ask in N ms`.
- The first still is `given in` well under zm85's 1094 ms.
- No `can't open valve`, and no -11800.
- The hub's `at most` stays under 100 ms.

**zm87 (booted 2026-12-11, camera-still11):**

- **What worked:**
  - The Live Photo saved without -11800. The valve opened (`opening valve for captureID:15 (Live Photo) ... captured 1434.9ms ago`).
  - The movie had 14 frames (zm85: 7).
  - The hub held: `29.8 fps ... (at most 89.4)`.
- **What is left:**
  - Making one 35 MiB photograph buffer takes 578-2180 ms, even outside every lock (`made at the still's ask in 1563.8 ms (wiring 25.4 ms, touched 109.8 ms)`): the IOSurface's creation itself.
  - The serial still queue made stills 2 and 3 wait behind it: they were given 2920 and 2670 ms after they came.
  - The valve's `Average FPS 8.19`: the staging node got few video frames while the photograph was processed, though the hub gave 30.

Next: the surfaces made before the shutter, or several at once, and where the staging node's frames go.

**zm88 (camera-still12): where the staging node's frames go.**

- The still delivery is fast: stills were given 11-277 ms after they came. The valve opened (`captured 242.4ms ago`), and the movie had 37 frames over 1.61 s.
- The valve's `Average FPS 2.71`, and cameracaptured logged `Dropped preview frame ... due to: VideoDeviceDroppedFrame`.
- The hub dropped those frames itself: `PrimaryScaler: the graph's pool has no idle buffer to spare (... its bound 9 buffers)`, and up to `440 not made (their pool at its bound), 369 frames dropped for want of a buffer` a 10 s.
- The bound (zm52, "The graph's pools bounded") is MinimumBufferCount 6 + 3. A Live Photo's staging node keeps about 1.6 s of video (`queues contain V 137975.0973-137976.6681`), so the bounded pool runs dry.
- Not fixed yet. A larger bound costs memory: each new surface is also a texture image in the Metal runtime, and zm52 was killed by an unbounded pool.

The second-to-last point was wrong; see "The Live Photo reserve" below.

### The Live Photo reserve (2026-12-11, zm88; host-tested and built as `out/camera-pool1`, not booted)

**Who holds the preview's buffers** (read in 24B156 and zm88's log, `out/session-logs/zm88`):

- **Not the staging node's ring.** With intermediate JPEG compression on, `-[BWIrisStagingNode _updateRetainedBufferCount]` sets its input's `retainedBufferCount` and `delayedBufferCount` to 0. It keeps the ring, `ceil(bufferingTime / targetFrameDuration) + 4` and more, as JPEG surfaces (`_intermediateJPEGSurfaceLocalRetainedBufferCount`). `_doingJPEGCompression` is set at init when the compression quality or rate is above 0. zm88 compressed: `jpeg: an intermediate JPEG compressor asked for hardware JPEG ...` and `jpeg: 32 intermediate JPEGs decoded in software`. So the `queues contain V ...` of the valve are JPEGs, and CMCapture sizes the preview pool at 6, as on an iPhone. The PrimaryScaler pool was not cut by our capacity caps: its `memory: pool 'Back_PrimaryScaler_BufferPool' 2304x1650 '420f' x 6` line has no `capacity A -> B`.
- **The staging node's encode.** It calls `newJPEGSampleBufferFromUncompressedSampleBuffer:` inside `-renderSampleBuffer:forInput:`, on its input's queue. The preview buffer stays held until the encode ends, and the encode is CMPhoto's software encoder here. On an iPhone the JPEG hardware gives the buffer back within a frame.
- **The preview's GPU path** holds the same buffer at the same time. Steady state: `Displayed Frames` latency 80-111 ms. During the photograph: cameracaptured's `GL lag` (commit-to-submission summed over 10 s) went 861, 15481, 4353 ms against 339-444 ms steady, the displayed preview fell to 0-4.8 fps, and its latency rose to 1-6.5 s.
- **Two buffers per camera frame.** zm88 made no BackSuperWide PrimaryScaler pool. Only `Back_` and `BackTelephoto_PrimaryScaler_BufferPool` were made. Both the wide and the ultra-wide stream were given all 1949 frames (`stopped (1949 frames, 1479 pictures given ...)` and `... 1421 pictures given`). Yet the hub's `graph buffers wired now` stayed at 9 (49 MiB). Read from that: the two streams fill one pool, and the ultra-wide's buffer rides the wide's frame as its synchronized slave frame (`BWSlaveFrameSynchronizerNode`; the staging node takes `SynchronizedSlaveFrame` as attached media). The bound of 9 is then about 4.5 camera frames in flight. The ask line below names the pool's address for each output, so the next boot proves or refutes the sharing.
- The staging node got every frame the hub gave: the 2 streams' 998 dropped pictures match the hub's `frames dropped for want of a buffer`, and its `Average FPS 17.56` over the session matches what the hub delivered. It drops nothing itself.

**What changed** (`OneiOSCaptureDevice.c` "The Live Photo reserve", `oneios_camera_pool.c` `ocp_acquire_reserved`, `OneiOSCamera.c` `hook_new_jpeg`):

- **The reserve.** Once this graph's staging node has made its first JPEG, each PrimaryScaler output that is given frames gets a reserve. That is a pool of its own of `OCP_LIVE_RESERVE` (4) buffers, made with the graph pool's own buffer attributes. A utility queue makes the buffers, wires them (`wire_keep`) and gives them back to it, so the hub never makes a surface for it. A 5.5 MiB surface made on the hub cost up to 120-230 ms in zm88's first frames.
- **When the reserve is used.** The hub takes a reserve buffer only when the graph's pool refuses. The reserve's create refuses once its 4 are out, so it never grows. The graph holds at most the pool's bound plus 4 for each output given frames: 9 + 4 + 4 = 17 for the wide and ultra-wide, whatever it lags. zm52's runaway cannot come back.
- **Lifetime.** The reserve goes with the output's buffers (`let_go`): a new configuration, the output disabled, or the graph stopped.
- **The staging node's encodes timed.** Two clock reads a frame in the compressor hook. The hub says them every 10 s.

**Memory, for each output given frames:**

- 4 surfaces of the preview's size: 2304x1650 `420f`, 21.8 MiB, wired.
- The Metal runtime's converted image over each one the preview makes a texture over: 29 MiB each in zm88 (`two-plane: the runtime converts it into an own RGBA16Float image, 29.0 MiB each`).
- At most about 138 MiB more for each output, so 276 MiB for the wide and ultra-wide pair, in a guest that zm88 showed at 1-52 MiB free during the photograph (`oneios-mem`).
- Rollback: `oneios-camera-live-reserve=0` (`docs/switches.md`).

**Lines:**

- At the ask: `hub: Back Camera PrimaryScaler: the Live Photo staging node compresses the preview in software (N JPEGs so far; ...): a reserve of 4 buffers beside the graph's pool 0x..., made ahead on a utility queue; this output takes at most 13 (the pool's bound 9: MinimumBufferCount 6 and 3 held, shared with every output that fills the same pool, and the reserve's 4), never more ...`. This is the bound chosen and why.
- When made: `hub: Back Camera PrimaryScaler: the Live Photo reserve made: 4 of 4 buffers of 2304x1650 '420f' (21.8 MiB, wired) in T ms on a utility queue; ...`.
- Every 10 s: `hub (camera 1): 10 s, the Live Photo: the staging node compressed N preview frames in software (F fps), M ms each, at most X ms (a preview buffer held for each); R frames given a buffer of the reserve (4 an output)`.
- The drop line now ends `its bound 9 buffers, the Live Photo reserve 4)`.

**Tested:** `tests/host.sh` (`ocp_live_reserve`; with a graph that keeps every buffer, `ocp_acquire_reserved` gives 9 from the pool, then 4 from the reserve, then none; a reserve buffer given back is given again; a pool buffer given back is preferred; without a reserve the bound alone). `tests/host-mac.sh` checks that a reserve pool made ahead gives the same 4 surfaces again and never a fifth (75 checks, the 2 known failures at `test_device_mac.m:124`). Built on the Mac as `out/camera-pool1`. Not booted.

**Proof lines for the next boot:**

- Both ask lines name the same pool address for Back Camera and Back Ultra Wide Camera. If they name different pools, the sharing was a wrong guess.
- `the Live Photo reserve made: 4 of 4 ...` for each, in tens to hundreds of ms.
- The hub's 10 s lines outside the photograph: `frames dropped for want of a buffer` near 0 (zm88: 30-46), with `R frames given a buffer of the reserve` above 0.
- The staging node's `M ms each`: near or above 33 ms means its encode, not the pool, limits it to 1000/M fps.
- The stream stop lines' `pictures given` near the frames (zm88: 1479 and 1421 of 1949).
- The movie's part before the still near 30 fps (zm88: about 31 frames over 1.38 s).
- `graph buffers wired now` at most 17.
- No `killing_top_process ... [Camera]` and no cameracaptured kill.

**Not fixed by this:** the movie's part after the still. During the photograph the GPU queue lagged up to 15 s summed in 10 s and the preview path held every buffer. Four more buffers buy about 0.13 s of video there. The after part needs the photograph's GPU work not to starve the preview's (`docs/gpu.md`), or a cheaper intermediate JPEG.

**zm90 (booted 2026-12-11, camera-pool1, `oneios-camera-photo-tone=0`):**

- **The shared pool is confirmed:** the Back Camera and the Back Ultra Wide Camera lines name the same graph pool (`0x106340b40`).
- **The reserve was made late:** `4 of 4 buffers ... (22.0 MiB, wired) in 4424 ms` (Ultra Wide) and `in 899 ms` (Back), on a utility queue.
- **Outside the photograph:**
  - 29-57 frames a 10 s were given a buffer of the reserve.
  - The drops went to 8-37 a 10 s, then 0 from 11:17.
  - Stream stop: `1997 frames, 1540 pictures given` (zm88: 1479 of 1949).
- **During the photograph:**
  - The valve's `Average FPS 15.56` (zm88: 2.71).
  - The 10 s with the photograph still dropped 448 frames, and the staging node compressed 1.1 fps then (76.4 ms each).
- **The staging node's software JPEG** costs 28.5-54.4 ms a frame (17-22 fps compressed): that, not the pool, is now the preview's limit for the movie.
- **The movie was shorter:** `IMG_0077.MOV` has 14 frames over 0.835 s, because the valve opened late (`captured 841.8ms ago`; zm88: 242.4 ms).
  - The first still's buffer took `1113.9 ms` to make at the ask, longer than the 503 ms exposure, so the still was given 628 ms after it came.
  - IOSurface creation in this kernel is slow and varies (35 MiB: 0.3-2.2 s, zm86-zm90; 22 MiB: 0.9-4.4 s).

**Next:**
- make the photograph's buffers before the shutter, so that no surface is created between the ask and the give;
- find why a surface takes that long to create;
- make the staging node's JPEG cheaper.

The first two are the next section.

### The photograph's buffers made before the shutter (2026-12-11, zm86-zm90; host-tested and built as `out/camera-early1`, not booted)

**Where a surface's time goes** (zm86-zm91's lines, `out/session-logs/zm86` .. `zm91`; read from the logs, no new
boot). Each line `the photograph's buffer made at the still's ask in T ms (wiring W ms, touched U ms)` splits into
three parts:

- **The surface itself** (T less W and U) is 10-21 ms for the third and fourth buffers of zm88-zm91, but 120-768 ms
  for the first two of zm90 and zm91 (zm90: 768 and 120 ms; zm91: 706 and 321 ms; zm88's fourth: 193 ms). These lines
  do not say whether its pages are taken at the surface's creation or at its wiring; the memory note below does (the
  pages zero-filled meanwhile).
- **The wiring** (`mlock`) takes 15-18 ms for 35 MiB at best (about 7 us a 16 KiB page), and 76-735 ms otherwise.
- **The touch** takes 200-290 ms for 35 MiB, steady in every boot. The pages are wired then, so the kernel has
  nothing to do. Each 16 KiB page costs one host mapping into cameracaptured's Linux process: a trap, a fill from the
  tables (0046's fault-around of 8 pages is on for the S25 Ultra; zm94 without it touched the photograph buffers in 14.4 s, zm92 with it 3.7 s), and one `mmap` of the RAM memfd per page,
  carried out at the next release. xnuhost's `perf:` line of zm90's photograph says `maps by release n 545691 mean
  87.51 us` for 1253377 maps, about 38 us a map. The hub's two 19 MiB `malloc`'d slots show the same:
  `touched 192-550 ms in 8 bands`. So this part is the hosted pmap's cost (`docs/booter.md` 2.6a), not the surface's.
  The 8 bands are one task, so their faults wait on one another.

**Why the variation** [G: read from the 30 s lines, not from each buffer]: the guest's memory pressure. iOS's own
lines of zm90's photograph (11:15:34 and 11:16:04; zm91's the same: free 23-29 MiB, wired 2564-3057 MiB,
`VM_pageout_scan` 8.7 s a 30 s) say:

- `oneios-mem: free 26-77 MiB`; the pageout's free target is 8000 pages (125 MiB), and the free line says
  `free target 8000`.
- `wired 3110 MiB` of the 5044 MiB window (263 MiB at boot, 1727 MiB before the camera).
- `compressor 437 MiB holding 1106 MiB`.
- `oneios-perf: kernel_task: ... VM_pageout_scan 4780782 ... VM_compressor 3707331 VM_compressor 3656385 us`, and
  10.9 s of `VM_pageout_scan` in the next 30 s, while the pageout's TLB flushes unmapped 1.9 million task pages
  (`task_unmap 1881632 queued`).

A new page waits for the pageout to compress one, so the same 35 MiB is made in 15 ms or in 768 ms. The guest's RAM is
5120 MiB (`ram=auto`: MemAvailable 8869 MiB less the headroom and the tasks' cost). It is prefaulted and `mlock`ed on
the host, so no host fault adds to this.

**Not fixed in the kernel or xnuhost:**

- The pressure is the guest's size against what the camera wires. More RAM for the S25 Ultra's guest
  (`ram=`/`ram-percent` in `xnuhost.conf`) would need its own A/B boot.
- The per-page host map is the design of the hosted pmap (one `mmap` per 16 KiB page that is not physically next to
  the one before). Joining adjacent maps is done already (`XsOp::queue_join`). A surface's pages are not contiguous.

**What changed** (`OneiOSCaptureDevice.c`, "The photograph's buffers made before the shutter"):

- **The buffers are made before the shutter.** CMCapture's StillImage configuration, with no pool of the graph's,
  arrives at the shutter (zm81). But CMCapture's StillImage pool record (`memory: pool 'Back_StillImage_BufferPool'
  4032x3024 'xf20'`, zm90 11:15:07) and the StillImage output's handler and enabled flag are there when the graph
  starts. zm90's shutter came at 11:15:31.
- **How.** 45 hub frames after the start (`OCF_STILL_EARLY_AFTER`, after the still slots' 30), `still_early_ask`
  picks one stream: the group's master, else the first member whose StillImage output is enabled, has a handler, and
  has a record in a pixel format the plug-in fills. A video graph has none. A utility queue (`still_early_run`) then
  makes the pool `own_pool` would make (`own_pool_make`: the record's size and format, no age-out) and 4 buffers of it
  (`OCF_STILL_EARLY_BUFFERS`, the bracket's 4). It wires each one (`still_wire`), touches it, holds all 4 so the pool
  makes 4, and gives them back.
- **How the shutter uses it.** The pool is the output's `early` from the start of the job. At the shutter, `own_pool`
  takes it when it would make the same pool (`ocf_still_early_fits`: the same size and format). Otherwise it lets it
  go and makes its own, as before. So the bracket's `still_ahead_run` finds a buffer that is made, wired and touched.
- **Lifetime.** The pool goes when the stream stops (`still_early_let_go`).
- **A lasting line for the cost of a surface.** Both the early line and `made at the still's ask` now end with the
  guest's memory around the make: `the guest's memory: free F MiB before, G after, wired W MiB before, X after; C
  pages compressed, D decompressed and Z zero-filled meanwhile`. That is `host_statistics64`, one Mach call before and
  one after. A slow buffer with many pages compressed is the pressure; one without is something else.

**Memory:** 4 buffers of the record's size, wired, from about 1.5 s after the camera opens until the stream stops. At
4032x3024 'xf20' that is 4 x 34.9 MiB = 139.5 MiB. Before, the same 4 were made at the first photograph and kept as
long, so a session with a photograph costs the same. A camera opened and closed without a photograph now pays them
too. Making them adds the same pressure, at the camera's opening instead of at the shutter.

**Rollback:** `oneios-camera-still-early=0` (`docs/switches.md`): none are made ahead, as zm90.

**Tested:** `tests/host.sh`: `ocf_still_early_want` and `ocf_still_early_fits` (enabled, handler, a format we fill, an
even size from 16 to 16384, no pool yet; the same size and format only). `tests/host-mac.sh`: the pool `own_pool`
makes keeps the 4 buffers made ahead (`MaximumBufferAge` 0) and gives those same 4 surfaces to the next 4 asks (79
checks, the 2 known failures at `test_device_mac.m:125`). Built on the Mac as `out/camera-early1`. Not booted.

**Proof lines for the next boot:**

- About 1.5 s after the hub starts: `stream Back Camera: the photograph's buffers made before the shutter: 4 of 4 of
  4032x3024 'xf20' (139.5 MiB, wired) in T ms on a utility queue (made ..., wiring ..., touched ... in 8 bands);
  the guest's memory: ...`.
- At the shutter: `StillImage: no pool of the graph's in the configuration (1 keys): a pool of ours, 4032x3024 'xf20'
  (the size and format of CMCapture's StillImage pool): the pool made before the shutter, 4 of 4 buffers made, wired
  and touched ahead`.
- The 4 `the photograph's buffer made at the still's ask in T ms (wiring W ms, touched 0.0 ms)` lines with T of a few
  ms (zm90: 300-1114 ms): the pool gives a made buffer, `still_wire` finds it wired, and nothing is touched. A slow
  one's memory note says why.
- `still 1 given in` well under zm90's 628 ms, with `buffer 0.x ms` and `wiring 0.0 ms (wired before)`.
- The valve `captured ... ms ago` well under zm90's 841.8 ms, and the movie longer than zm90's 14 frames.
- Not wanted: `NOT kept`, or `let go, not this size or format` (the record and the shutter's size differ).

**zm92 (booted 2026-12-11, camera-early1, 6157cb87): the Live Photo's movie whole.**

- **The buffers made before the shutter:**
  - The first opening: `4 of 4 of 4032x3024 'xf20' (139.6 MiB, wired) in 10932 ms on a utility queue (made 4869.1 ms, wiring 2316.4 ms, touched 3679.9 ms in 8 bands); the guest's memory: free 78 MiB`.
  - The second opening: `in 1684 ms ... free 835 MiB`. The time follows the guest's free memory.
- **At the shutter:** `the pool made before the shutter, 4 of 4 buffers made, wired and touched ahead`. Each buffer was `made at the still's ask in 0.3-1.2 ms`.
- **The stills** were given 143, 31, 27 and 34 ms after they came (zm90: 628, 459, 368, 361).
- **The valve** opened `captured 206.1ms ago` (zm90: 841.8), its `Average FPS 20.95`.
- **The movie:** `IMG_0081.MOV` has 44 frames over 2.33 s (zm90: 14 over 0.835 s; zm88: 37 over 1.61 s). No -11800.

Left:
- the buffers' cost when the guest has little free memory;
- the staging node's software JPEG (28-54 ms a frame), which keeps the movie near 20 fps.

The owner gave iOS any RAM it needs (2026-12-11), so zm93 takes `ram=7168M` (5376 MiB by `ram=auto`).

**zm93 (booted 2026-12-11, `ram=7168M`): more RAM does not fit yet.**

- xnuhost refused to lock it: `ram=7168 MiB is more than this host can hold without swapping it (5545 MiB fit): the host will swap iOS's RAM`.
- The RAM was held but not locked (`prefaulted 0 of 7168 MiB`), and the host swapped it in and out (`host swap-ins +1271, swap-outs +3688 pages` a 30 s).
- That breaks "iOS's RAM is never swapped" (CLAUDE.md), so the config went back to `ram=auto`.
- zm92 (5376 MiB, `ram=auto`) shows why. During the camera the host's `MemAvailable` fell to 782-1929 MiB, under its 2048 MiB headroom, by user (MiB):

| User | MiB |
|---|---|
| the guest's RAM | 5376 |
| the rest | 1274 |
| unreclaimable slab | 1247 |
| page cache | 1189 |
| page tables | 533 (2176 KiB for each of 251 tasks) |
| zram's pool | 236 |

The GPU blobs, 863 MiB, are inside the guest's RAM. More RAM for iOS needs the host's own use made smaller first: the slab, the rest (the camera HAL's buffers, a guess), and the page tables.

## Lens switches (2026-12-11, zm66 and zm85-zm94; built as `out/camera-lens1`, booted zm95; the zm95 fixes built as `out/camera-lens2`, booted zm97; the zm97 fixes built as `out/camera-lens3`, booted zm98 and zm99; the zm98 fixes built as `out/camera-lens4`; `out/camera-lens5` booted zm104; `out/camera-lens6` booted zm106; the zm106 fixes built as `out/camera-lens7`; the HAL's lens change covered in `out/camera-lens8`, not booted)

The preview lags most just after a lens switch (0.5x, 1x, 2x, 4x/5x, 8x) and after a Photo to Video switch. The back
lenses are all HAL camera 0, a logical camera: a switch is the group's master changing in the plug-in
(`group_set_property`) and the zoom ratio going to the host, where Samsung's HAL picks the lens. The causes, read from
the logs (no new boot):

- **The new lens's pool made and wired on the hub.** zm66's 4x switch (20:30:57): 9 new graph buffers in the first
  frames, each 5.5 MiB surface made, wired and touched on the hub's thread, the hub's longest frame 112.9 ms and 397
  page faults a frame; the first tele frame 36 ms and the first picture 76 ms after the tap. The other switches of
  zm66 (20:30:35 0.5x, 20:30:46 1x, 20:31:08 8x) show the same. A first touch costs about 60 ms for each 5.5 MiB
  buffer.
- **The video graph got the Live Photo reserve.** The reserve's condition compared the JPEG total with the hub's start
  only, so the video graph after a photo graph counted the photo graph's JPEGs: zm91 11:23:15 and zm90 11:16:44 made
  two reserves of 4 x 38.7 MiB 'x420' (about 77 MiB wired) for a graph with no staging node.
- **The buffers made ahead ran together under memory pressure.** The Live Photo reserve, the photograph's early
  buffers and the still slots were made at once on the global utility queue during the preview's first seconds. The
  early buffers (4 x 34.9 MiB 'xf20', 139.6 MiB wired) took 16.7 s in zm94 (free 598 -> 49 MiB, 275173 pages
  compressed) and 10.9 s in zm92 (78 MiB free before).
- **The host closed and opened the camera at each Photo to Video switch** (`runtime/bridges/camera/README.md`, "The
  same session kept"): about 0.5 s plus the first frame, and zm91 lost the zoom.
- **The Live Photo's software JPEG** (not fixed here): in photo mode the staging node compresses each preview frame
  in software (27-74 ms, 5-27 fps) while holding a preview buffer, and the pool runs dry: 100-301 frames dropped for
  want of a buffer every 10 s (zm92, zm94). This is the main lag in the steady state.

**What changed** (`OneiOSCaptureDevice.c` "Lens switches", `oneios_camera_formats.c` `ocf_lens_warm_count`,
`ocf_make_room`, `ocf_jpeg_since`, `ocf_switch_*`):

- **The other lenses warmed ahead.** From 150 hub frames after the start, every 30 frames, the hub asks for each lens
  of the group whose preview pool is not warmed yet (the PrimaryScaler output, its graph pool, not the master's pool).
  The maker queue makes that pool's buffers up to its bound less the 3 the hub holds. It makes no more than 8, and no
  more than 48 MiB for each lens or than the guest's free memory leaves 256 MiB for. It wires each one, notes it as
  seen (so the switch's first frames count no new buffer) and gives it back to its pool. A lens's wired buffers are
  kept while their pool keeps them: past 900 idle frames the entry is looked up again (`IOSurfaceLookup`) and let go
  only when its surface is gone. The wired set's bound (32) and its oldest-first eviction stay.
- **One maker queue.** The Live Photo reserve, the photograph's early buffers and the lens warm-up run one at a time on
  one serial utility queue (`oneios-camera-maker`), not together on the global queue.
- **The reserve once per graph.** The reserve is asked only after 8 JPEGs made since this output's buffers were let go
  (`let_go` records the total), so a video graph after a photo graph gets none.
- **The early buffers only when they fit.** Before each of the photograph's early buffers the guest's free memory is
  read. If it is under the buffer and 256 MiB, the making stops and the rest are made at the shutter, as before zm92.
- **The switch measured** (a lasting line, two clock reads a frame): for the 60 frames after the master changes, the
  first frame's delay, the longest handout, the frames over 33.3 ms or with a drop, when the frames became steady, the
  new graph buffers, the drops and the page faults a frame.

**Lines:**

- once: `lens: the other lenses' preview buffers are made and wired ahead on the maker queue and a lens's stay wired
  while its pool keeps them (oneios-camera-lens-warm=0: made at the switch)`
- for each lens: `hub: Back Telephoto Camera PrimaryScaler: warmed for a lens switch: N of M buffers of WxH 'FMT'
  (S MiB, W wired now, the rest wired before) in T ms on the maker queue; the guest's memory: ...`
- at each switch: `hub (camera N): lens switch to CAMERA: the first frame given F ms after it, 60 frames in T ms (R
  fps); handed out in at most M ms, K over a frame's time or with a drop, steady from S ms; B new graph buffers, D
  frames dropped for want of a buffer, P page faults a frame; the lenses' preview buffers warmed ahead`
- the early buffers: `stream NAME: the photograph's buffers made before the shutter: n of 4 ... on the maker queue
  (the guest's free memory F MiB, under a buffer and 256 MiB: the rest made at the shutter) ...` when memory stopped
  it.

**Proof to look for in the next boot:** at a lens switch, the `lens switch to` line with 0-2 new graph buffers, a
longest handout under about 40 ms and steady from under about 100 ms (zm66: 9 new, 112.9 ms); a `warmed for a lens
switch` line for each lens before the first switch; no `Live Photo reserve` line after the video graph's `asked again
for 2152x1540`; at the Photo to Video switch the host's `kept streaming` line, with no `hal: error` flush lines and
no `zoom 1.00 at the open`.

**Rollback:** `boot-args-add=oneios-camera-lens-warm=0` (nothing warmed; a lens's buffers made and wired at its first
frames and unwired after 30 s idle, as before; the switch line stays). The reserve and the early buffers keep their own
switches (`oneios-camera-live-reserve=0`, `oneios-camera-still-early=0`).

**Memory:** up to 48 MiB wired for each lens of the group (about 33 MiB at 2304x1650 '420f': 6 buffers), and never
while the guest has under 256 MiB free beyond it.

**Not done:** the Live Photo's software JPEG (the pool still runs dry in photo mode); the Metal runtime's converted
image for each two-plane surface (about 14.5 MiB each, made at a surface's first use); the front camera (a real close
and open of HAL camera 1, not warmed by this).

### zm95: camera-lens1 booted; one preview pool, one photograph pool, every lens's photograph (camera-lens2; host-tested, not booted)

**What zm95 showed** (`out/session-logs/zm95`, 2026-12-11, `camera-lens1` and `stage-lens1`):

- **Switches.** The first frame came 45-117 ms after each switch (zm66: 76 ms to the first picture), but the switches
  were steady only after 1.3-2.7 s. To the ultra-wide (12:56:52): at most 317.9 ms, 8 new graph buffers, 95 frames
  dropped (280 in its 10 s, against 23-33 before). To the tele (12:57:15): 8 new, 62 dropped (100 in its 10 s), 263
  page faults a frame. The tele again (12:58:38): 16 new, 1005 page faults a frame.
- **The warm-up was refused for want of memory:** `Back Telephoto Camera PrimaryScaler: warmed for a lens switch: 0
  of 6 ... (the guest's free memory leaves room for no more ...)`. The guest had 48-103 MiB free for most of the
  session (5376 MiB, which cannot grow: zm93, zm94).
- **The new lens had no Live Photo reserve.** The tele's came at 12:57:23, 8 s after the switch, because a reserve is
  asked only for an output that is given frames. Without one, the software JPEG drained its pool.
- **The early still buffers stopped at 1 of 4**, in 15737 ms (free 742 -> 103 MiB meanwhile). That one job held the
  maker queue, so the reserves and the warm-up waited behind it.
- **The first photograph on another lens failed.** It was on the 4x tele, at 12:57:32. `StillImage: no pool of the
  graph's in the configuration (1 keys): a pool of ours, 4032x3024 '420f' (the size of the format's
  HighQualitySensorWidth/Height)`; then `pyramidLevel0Width <= _regEng->inCfg.largestPyramidLevel0ImageWidth` at
  RegWarpPP.m:901, UBProcessorV4.m:4079 and :1777 (-73464), `nrfp_addFrame: Skipped adding frame number 2..4 of 4
  (requestErr:-17401)`, and the photograph -12780 (-11800 in the Camera). This is zm56's cause on another lens.
  CMCapture makes one StillImage pool for a group, named for its first port (`Back_StillImage_BufferPool` 4032x3024
  'xf20'), so the tele found no record of its own. The fallback took the preview's '420f', and NRF downsamples only
  10-bit frames for its registration. The `(cmpLen & 0x07) == 0` (pixelSum.c:418) and `originalWidth` asserts are in
  zm92's working photographs too: not the cause.
- **The Photo to Video switch reopened the HAL.** The host never said `kept streaming`: the kernel's restart is a stop
  and a start (`runtime/bridges/camera/README.md`, "The same session kept").

**What changed:**

- **Every lens's photograph** (`still_size`, `ocf_still_pick`, `ocf_still_sibling_port`). The lens's own CMCapture
  record is used first. Without one, the record of another lens of the same facing is used, the group's first port
  first (Back, BackSuperWide, BackTelephoto; Front, FrontSuperWide). Without either, the format's size in 'xf20'. So
  NRF always gets 10-bit frames at the size it was set up for. The pool line says `(the size and format of CMCapture's
  StillImage pool of another lens of the group: ...)`. Ultra-wide and front photographs are covered by the same rule,
  but none is booted yet. The front camera has its own graph, and so its own record.
- **One photograph pool for the group** (`still_share`). The newest photograph pool of ours, made before the shutter
  or at it, is offered to the other lenses. A lens whose photograph needs the same size and format takes it: the
  tele's photograph uses the Back Camera's buffers, made and wired before the shutter, and no second 4 x 34.9 MiB set
  is made (zm95 kept both). The offer ends when its pool is let go, and when the frames stop.
- **One preview pool for the group** (`lens_share_pool`). The Back, Ultra Wide and Telephoto PrimaryScaler pools are
  the same 2304x1650 '420f' with bound 9. The first one the hub fills leads, and the other lenses' outputs are filled
  from it. A switch then makes, wires and touches no buffer, and the Metal runtime already has an image for each one.
  The shared pool's bound is the bounds of the pools it stands for, summed (the wide and the lens in use are both given every frame: 18 for the Back and Telephoto pools), so it never holds more than the separate pools would. The group has one Live Photo reserve, which the new lens takes at once. A pool the lead covers is not warmed, which
  frees the warm-up's memory. A lens of another shape keeps its own pool and its warm-up. "New graph buffers" now
  counts buffers new to the group. The share goes with the lead's buffers (`let_go`). Line: `lens: CAMERA PrimaryScaler
  fills the group's one preview pool P of WxH 'FMT' (bound B a pool, summed) in place of its own Q ...`.
- Rollback: `boot-args-add=oneios-camera-lens-share=0` (each lens fills its own pool, as zm95). The per-lens photograph
  rule has `oneios-camera-still-size=format` (the format's size in '420f', as zm53).

**Proof to look for:**

- A photograph on the 4x tele and on 0.5x completes, with `StillImage: ... 4032x3024 'xf20' (the size and format of
  CMCapture's StillImage pool of another lens ...)` or `... the photograph pool another lens of the group made, taken
  (one for the group)`, and no RegWarpPP.m:901.
- At a switch, `lens switch to ...` with 0 new graph buffers, few drops beyond the 10 s baseline, and `from the
  group's one pool`.
- The `lens: ... fills the group's one preview pool` line once.
- No second `the Live Photo reserve made` line after the group's first.

**Not done:** the early still buffers still hold the maker queue while they are made (zm95: 15.7 s); the drops the
Live Photo's software JPEG causes in photo mode belong to the JPEG lanes (`e431f14f`, the other helper's).

### zm97: camera-lens2 booted; the switch window measured to the end, the tele merged ahead (camera-lens3; host-tested, not booted)

**What zm97 showed** (`out/session-logs/zm97`, 2026-12-11, `camera-jpeg2` = `8181a422` with `e8abc7fd`, `stage-lens2`):

- **Photographs on the 4x tele and at 1x work.** 4 frames `from BackTelephoto`, `dimensions: 4032x3024 err:0`,
  `didFinishProcessingPhoto error=(null)`; the Live Photos were saved.
- **Switches still drop frames.** To the ultra-wide: 0 new graph buffers, but 88 frames dropped for want of a buffer in
  the window and a frame handed out in up to 223.7 ms. To the tele: 12 new graph buffers, 81 dropped, up to 258.8 ms,
  499 page faults a frame. The tele's PrimaryScaler joined the group's pool only when the hub first filled it, at the
  switch (13:30:28.638); its bound raised the share's from 18 to 27, so the pool made 12 buffers on the hub.
- **"Steady from 2342 ms" was the window's own end.** The window was 60 frames, and frames were still late when it
  ended: the 10 s line holding the ultra-wide switch counted 222 drops (31-50 in the 10 s lines before it).
- **The host's side was smooth.** The HAL is one logical camera; a switch is a zoom request in the same session
  (`hal: camera 0 zoom 0.60`, `4.30`, `9.01`): no reopen. The host gave the guest 29.5-30 fps through every switch.
- **The guest was out of memory at the switch.** `oneios-mem: free 14 MiB`, the compressor holding 839 MiB,
  `kernel_task` at 101% (deferred deallocation 6.6 s, the pageout 2.5 s, the compressor 4.7 s of CPU in 30 s).
  cameracaptured's GPU memory grew by about 230 MiB a switch (289+412 -> 477+455 MiB at the ultra-wide, -> 641+527
  MiB at the tele): its new master's nodes made their textures and buffers at the switch (the runtime's `GA al
  162/921ms` against 59/195 ms before it). The display (`frame:`) ran at 21-36 frames a second, interval p95 100-134 ms
  and max 309-446 ms in those windows.
- **The `hal: error 3/4` lines were not at Photo to Video.** They came at the two closes (about 13:32:04 and 13:33:28, the
  Camera going to the Photos app): the close's flush answers the 5 requests in flight with ERROR_REQUEST/RESULT/BUFFER,
  as the HAL interface asks. `zoom 1.00 at the open` is the reopen when the Camera came back. Photo to Video itself
  kept the session (`kept streaming ... after the guest's stop, held back`).

**What changed:**

- **The tele merged into the group's pool ahead of its switch** (`lens_share_merge_ahead`, `lens_share_fill_run`).
  `lens_warm_ask` merges each lens whose PrimaryScaler pool the share covers as soon as the pool exists. The maker queue
  then makes, wires and notes the buffers its bound adds. The share's raised bound would make them on the hub at the
  switch otherwise, so this job is not held back for OCF_MAKE_HEADROOM of free memory. Line: `hub: lens: CAMERA's
  PrimaryScaler merged into the group's one pool ahead of its switch: N of 9 buffers made ...`. Memory: the same 9
  buffers (49 MiB wired, and their converted images once textured) that zm97 made at the switch.
- **The switch line measures the whole switch** (`ocf_switch`). The window now runs until 30 frames in a row are in
  time (`steady from N ms`), or 300 frames (`not steady in 300 frames`). A frame counts as a hitch when it is handed out
  late, a frame is dropped, or the gap since the frame before is over 50 ms. The line now leads with the drops and the
  output and pool that had no buffer. It adds the worst hand-out split into the members' lock, the scaling and the
  graph's handler, and the longest gap between two frames. It also gives the Metal allocations made in the process
  meanwhile, and the guest's free memory at the switch and at its lowest:
  `hub (camera 1): lens switch to CAMERA: D frames dropped for want of a buffer (the last by CAMERA OUTPUT, the group's
  one pool at its bound B), L late or after a gap over 50 ms; the first frame given ...; steady from N ms; the worst
  hand-out ... (the members' lock ..., scaling ..., the graph's handler ...), the longest gap between two frames ...;
  N new graph buffers, ...; Metal allocations meanwhile N in T ms (the longest M ms); the guest's free memory ...`.
- **The display around a switch** (xnuhost `src/frame_path.rs`): `frame: camera zoom: N zoom changes from the guest
  (a lens switch or the zoom dial), F display frames in T ms (R/s); interval ms p50/p95/max ...; over 8.4 ms (a beat
  missed at 120 Hz) A, over 16.7 ms B, over 33.4 ms C`. It runs from the guest's first zoom command until 2 s after its
  last one (onecamera's `ZOOM_AT_US`).
- **The close's flush is no longer logged as errors** (`backend_hal/ffi.rs`). The errors for requests in flight after
  the stop are counted and said once: `hal: N error messages for the requests in flight at the stop, as the close's flush
  answers them ...: not a fault`. They are no longer counted in the next session's `10 s: ... error messages`.
- **The converted-texture line names the format held.** With `oneios-ycbcr-narrow=1` (the S25 Ultra row), an
  `RGB8_420_2P` texture is held in RGBA8Unorm, 14.5 MiB for 2304x1650, not 29.0 MiB.
- Rollback: `oneios-camera-lens-share=0` (no share and nothing merged); the lines are measurements only.

**Proof to look for:**

- `hub: lens: Back Telephoto Camera's PrimaryScaler merged into the group's one pool ahead of its switch: 9 of 9 ...`
  before the first switch to the tele, and that switch's line with 0 new graph buffers.
- At each switch, `lens switch to ...` with `0 frames dropped` and `steady from` under about 100 ms, and the
  `frame: camera zoom:` line with no interval over 16.7 ms. Anything else names its cause in the same line: the output
  that ran dry, the part of the worst hand-out, the Metal allocations, the guest's free memory.

**Not done, and what the bar needs:** this boot's switches dropped frames because the guest had no free memory while
the new lens's CMCapture nodes made about 230 MiB of GPU resources. The camera's 10 s lines dropped 31-50 frames even
with no switch, and the display ran at 21-36 frames a second with the camera open. So 0 drops at every switch needs
about 250 MiB more free in the guest at the switch, which the memory helper is working on. It also needs the Live
Photo's software JPEG not to hold preview buffers (the JPEG lanes, the other helper's). Neither is fixed by this change.
The new lines show both on the next boot. The early still job still holds the maker queue while it runs (zm97: 1 of 4
in 3317 ms).

### zm98 and zm99: camera-lens3 booted; the share counted by lens, the movie's stop, the optical centre (camera-lens4; host-tested, not booted)

**What zm98 and zm99 showed** (`out/session-logs/zm98`, `out/session-logs/zm99`, 2026-12-11, `camera-lens3` = `16a38d88`,
`stage-lens3`; zm99 with the memory helper's runtime):

- **Later switches met the bar; the first photo-mode ones did not.** zm98's video-mode switches had 0 frames dropped,
  worst 6-25 ms; zm99's later switches 0 dropped (steady from 78 ms at the ultra-wide, 66 ms at the tele). In photo mode the first switches dropped 234 (ultra-wide)
  and 164 (tele) frames in zm98, 133 (tele) in zm99, each line naming `the group's one pool at its bound 18`. The
  tele's merge ahead made `0 of 9 buffers` (the pool already at 18). The photo-mode 10 s lines dropped 36-315 frames
  with no switch, `147-784 not made (their pool at its bound)`.
- **The cause:** the share's bound was a graph pool's (9) for each graph pool merged. CMCapture gives the wide and the
  ultra-wide one PrimaryScaler pool, so three lenses had 18, and before the tele merged two lenses had 9.
- **Every movie's stop waited for the next graph change.** The stop taps arrived (`captureSession_FileSinkStopRecording`
  9 s after the start in zm99, the recording's 8.982 s). The file coordinator sent Stop; the movie writer had it on
  inputs 0-3 and 5-7 within 0.8 s, never on input 4. Input 4 is the Audio Mix analysis
  (`BWAudioRemixAnalysisMetadataNode`, built because the Camera app asks the cinematic audio mode for a video: its
  `Cinematic_MixWithOthers`, `Setting audio capture mode to 2`). Its SoundAnalysis session is never made here
  (`AudioRemixSessionManager: handleSessionCreated was called with a non-null error: Error
  Domain=SoundAnalysis.MovieRemix.DomainError Code=6`), and at the Stop it `signalled err=-16992 at <>:656` and passed
  nothing on. The writer ended only when the graph stopped for something else (zm98: 63 s later at Photo; zm99: 74 s
  later at the front camera) with `early termination err code: -16414`, and the app said -11818 "Recording Stopped"
  with `AVErrorRecordingSuccessfullyFinishedKey=true`: the back camera's movies hold their video (zm99 `wrote:
  152577.8276-152586.8956, primary video: 152577.8503-152586.8058`; encoder session 23 `frames in 265`). The Camera UI
  was not stalled and the frames did not stop: the writer waited for one marker.
- **The front camera's movie has no video.** Its standard stabilization (`VIS:1,0`, 1080x1920) fails at setup:
  `BWVISProcessorController.m:289 err -12780` (`Setup VIS Processor`), then `BWVISNode.m:1287 "_processorController"`
  on every frame (`VIS: N. error -12780, when rendering`), so the encoder (zm98 session 16, zm99 session 29, HEVC
  1080x1920) got `frames in 0 ... no picture from the guest` and the writer `primary video: inf--inf/NaN` (`duration:
  Zero`, `Missing video preview surface`). The back camera's same mode works. The asserts before it are private
  (`<private>:2972`, `:3158`, `:11034`, `:11254`); `VideoStabilizationV2.bundle` is not in the dyld cache; read from
  the image's root later, it is traced in "Not done" below.
- **The optical centre asserts.** `Fig assert: "! __CGPointEqualToPoint( widerOpticalCenterOffset, CGPointZero )"
  (BWMultiStreamCameraSourceNode.m:15030)` and `narrower... :15031`, 1714 lines in zm98, many a second in video mode:
  `-[BWMultiStreamCameraSourceNode _bravoShiftMitigationCropOffset:...]` wants each lens's optical centre offset
  (`-[BWFigVideoCaptureStream _recomputeOpticalCenterOffsets]`: the stream's `OpticalCenter` less the middle of the
  sensor), and the plug-in answered the exact middle.

**What changed:**

- **The share's bound counts the lenses** (`ocf_share_bound`, `lens_share_lens_locked`): a graph pool's bound for each
  lens filled from the share or merged ahead, at least for each graph pool merged: 27 for the three back lenses.
  `lens_warm_ask` merges a lens ahead also when its graph pool is another lens's (the ultra-wide's is the wide's), so
  the ultra-wide's 9 buffers are made ahead on the maker queue too. Memory: 9 more 2304x1650 buffers than zm98 (about
  50 MiB, wired), made before the first switch instead of failing at it.
- **A movie's cinematic audio mode is answered mono** (`oneios_camera_mono_movie_audio`, OneiOSCamera.c): in
  cameracaptured, `-[FigAudioCaptureConnectionConfiguration audioCaptureMode]` gives 0 (photo mode's mono) where it was
  2. No cinematic audio output, no Audio Mix node; the writer's audio is a Live Photo movie's, and a stop is not held.
  Lines: at load `audio: the Audio Mix analysis has no SoundAnalysis session here ... (-[FigAudioCaptureConnectionConfiguration
  audioCaptureMode] wrapped)`, and once `audio: the movie's cinematic audio mode (2) answered mono (0) ...`. Rollback:
  `oneios-camera-cinematic-audio=1`.
- **Each lens answers an optical centre one physical pixel off the middle** (`ocf_optical_centre_offset`): in the active
  format's pixels, the active sensor width over the physical one (SensorDimensions), so 0.5 for a 2x binned format.
  Every lens has the same physical offset: the asserts stop and the lenses' difference, which the mitigation crop
  follows, stays 0. Rollback: `oneios-camera-optical-centre=0` (the exact middle).

**Proof to look for:**

- `hub: lens: Back Ultra Wide Camera's PrimaryScaler merged into the group's one pool ahead of its switch: 9 of 9 ...
  (the pool's bound 27 now ...)` and the tele's the same; in photo mode the first `lens switch to ...` lines with `0
  frames dropped`, and the photo-mode 10 s lines with no `not made (their pool at its bound)`.
- A video's stop: `captureSession_FileSinkStopRecording`, then `received marker Stop` and `_doEndRecordingAtTime ...
  early termination err code: 0` within about a second, no `BWAudioRemixAnalysisMetadataNode` line, no -11818 in the
  Camera app; `Setting audio capture mode to 0` in video mode.
- No `widerOpticalCenterOffset` or `narrowerOpticalCenterOffset` assert.

**Not done:** the front camera's movie (VIS setup -12780). Traced (2026-12-11, static, the image's
`VideoStabilizationV2.bundle` read beside the 24B156 CMCapture; nothing booted):

- The failing check is the stabilizer's overscan: (input - output) / 2 across and down, from the input and output pixel
  buffer attributes. A negative one with undistorted overscan off returns -12780 (`.cold.10` at line 2972), and
  3158, 11034, 11254 and `BWVISProcessorController.m:289` pass it on. The input is the PrimaryScaler's buffer, zm99
  `1560x1560 '420v'`; the output is the movie's 1080x1920; 1920 > 1560. Not the stabilizer's parameters, gyro, frame
  metadata or the lens calibration.
- The front movie's plist format is `1080p30-9x16`, stream format `Video-10x16-FES-30`: the 4896 square sensor, front-end
  scaler 2496x2496, FES crop 1560x2496 (10:16). The plug-in's stream format 3 is that entry (it carries
  `CropWidthForFES`/`CropHeightForFES`), and three more named entries with the same compared keys share it
  (`Video-16x10-FES-30`, the landscape 2496x1560 crop; `Video-3by4-Medium-Resolution`; `Video-FES-30`).
- CMCapture sized the PrimaryScaler square and sent no `CropRect` (zm99 `window 2736x2736 ... CropRect 0,0 0x0`); an
  iPhone's would be inside the 10:16 crop. The back's movie shows the same shape (2152x1540 from the 4224x3024 format, no
  `CropRect`) and only passes because 2152x1540 covers 1920x1080. The sizing is
  `_mscsn_calculateScalerCropAndOutputDimensions` (crop: `cropDimensionsWhenFESIsEnabled`, else the format's sensor crop;
  asked aspect: the node's `cropAspectRatio`, zeroed when stabilization is on; the stream's `NativeWidth`/`NativeHeight`);
  two of its paths give "square, no `CropRect`", and which one ran is not known from the code alone.
- Answering format 3's scalers at 1560x2496 would break the landscape front movie (16x10 resolves to the same format),
  which fails the same check today (1560 < 1920 across).

camera-lens5 adds the lasting line that tells the paths apart: `config: <camera> <output>: WxH 'PF', CropRect x,y wxh;
format N (sensor WxH, FES WxH, FES crop WxH)`, said when CMCapture sets an output's configuration and the text changes
(`config_line`; `CropRect none` when there is none). A stopgap (the front formats without stabilization) waits for the
owner.
The zm104 `config:` lines settled it for the portrait movie: section "zm104: the front photograph, the front movie and
an indoor photograph" below (the scalers' native size is the FES crop).

### zm104: camera-lens5 booted; the share at two lenses, one Live Photo reserve, the switch line in two (camera-lens6; host-tested, not booted)

zm104 (2026-12-11, `out/session-logs/zm104/`) booted camera-lens5 with the guest at 6400 MiB and the host short of
memory (lowest MemAvailable 333 MiB, the host swapping). The switches, from the hub's lines in `ioslog.txt`:

| Switch | Dropped | Late | Steady from | Worst hand-out | Share bound |
|---|---|---|---|---|---|
| first tele | 341 | 205 | not noted | not given | 27 |
| 1x | 0 | 15 | 4593 ms (first frame 226 ms) | 163.2 ms (scaling 162.1) | 27 |
| UW | 78 | 122 | not noted | not given | 33 |
| tele | 0 | 10 | 1606 ms | not noted | 33 |
| 1x | 0 | 18 | 6531 ms | 325.5 ms (scaling 324.6) | 33 |

Where the guest's memory went:
- The group's one preview pool counted every lens: 9 a lens (MinimumBufferCount 6 + the 3 the hub holds) x 3 = 27, and
  33 once CMCapture's second graph asked MinimumBufferCount 8. Pools cycle all their buffers, so every one is textured:
  5.5 MiB of IOSurface and 14.5 MiB of Metal converted image each, about 20 MiB a buffer. cameracaptured's `GM cv` went
  from 27 images (397 MiB) to 39 (573 MiB).
- Three Live Photo reserves of 4 buffers were made (Back, Ultra Wide, Telephoto), where the group's one pool needs one.
  The Back and Ultra Wide PrimaryScaler outputs asked 0.2 s apart, before the first reserve was made and offered to the
  share (`lens_share_has_reserve` only looked for a made one); the tele's took 11.5 s under memory pressure, at its
  switch.
- The ~230 MiB per switch of zm97 was the same thing: the new lens's 12 buffers (66 MiB of surfaces) and their converted
  images (174 MiB). Since camera-lens3 they are made ahead, but at the full per-lens bound.

CMCapture streams only two lenses of a group at once: the master and one secondary with streaming outputs; the third
gets one frame in 15 and nothing on its streaming outputs (`group_secondaries`). The third lens's buffers only made the
graph's queue longer: photo mode dropped 18-225 frames a 10 s at bound 27 and at 33 alike, while the preview's GPU path
waited (`GW ... wc 2395-4566` ms a 10 s, `Preview metrics failure`). The worst hand-outs are `scaling` stalls under the
host's memory pressure (the other helper's part).

The 1x switch: every 1x switch in zm97-zm99 and zm104 came from the tele, where the HAL changes its physical sensor
(4.30 to 1.00) inside the session; the hub placed the tele's picture at 1/4.3 or a stale 1/9.01 for about 4 frames
(ZOOM_PLACE_LAG). The host delivered 30 fps with no frame made while no buffer was posted in the window, yet the hub saw
gaps of 91-100 ms; the switch line could not tell whose gap it was. In video mode a placed 10-bit secondary was also
filled sample by sample outside its rectangle: 9.3 ms of scaling a frame against 1.7 (zm99 14:17:44).

camera-lens6 changes:
- **The share at two lenses** (`ocf_share_bound`'s new `streaming` cap, `OCF_SHARE_STREAMING` 2): 27 becomes 18, 33
  becomes 22. Merging the third lens ahead then makes no buffer. Line once: `lens: the group's one preview pool holds at
  most 2 lenses' buffers (...)`. Rollback: `boot-args-add=oneios-camera-share-lenses=all` (every lens counted, as
  camera-lens5).
- **One Live Photo reserve for the group** (`lens_share_reserve_claim`): the first output of the share to ask claims
  the reserve before it is made; another output of the share asks nothing while it is made, and takes it once offered.
  A claim whose reserve was not kept (its output changed meanwhile, or its buffers were not made) is given up
  (`lens_share_reserve_unclaim`), and the share's let-go clears it. Line: `hub: CAMERA PrimaryScaler: the Live Photo
  reserve ... (the group's one, for every lens of its one preview pool)`, once a group. The same rollback switch
  (`oneios-camera-live-reserve=0`) turns reserves off.
- With both: the group's preview at most 18 + 4 = 22 buffers (about 440 MiB with converted images) against 27 + 12 and
  33 + 12 in zm104 (about 780-900 MiB).
- **The black outside a placed picture** (`fill_outside`) is written eight bytes at a time for the two-byte 10-bit
  black and BGRA (`ocf_fill_pattern`), no longer a `memcpy` a sample.
- **The switch line in two:** iOS's log cuts a line near 1 KiB, and zm99's lost its memory part. `hub (camera N): lens
  switch to CAMERA: ... the longest gap between two frames X ms (the sensor's own times: Y ms)` and `hub (camera N): lens
  switch to CAMERA, its cost: ... new graph buffers, ... page faults a frame; Metal allocations ...; the guest's free
  memory ...`. Y is the longest interval between the frames' sensor times (the host's frame header,
  `host_time_hi`/`host_time_lo`) in the switch window: Y near X means the gap came from the HAL's lens change, Y near
  33 ms with a large X means the guest.

Tests: `tests/test_formats.c` checks the capped bound (`ocf_share_bound(9, 3, 2, 2) == 18`, `(11, 3, 2, 2) == 22`,
uncapped 27) and `ocf_fill_pattern` byte for byte against a sample-at-a-time loop for units 1, 2 and 4 at every start
phase and length up to 80 bytes. `bash userland/camera/tests/host.sh`: 7279 checks, 0 failed.

Proof lines for the next boot (`oneios-tool phone pull-log`, `ioslog.txt`):
- `lens: the group's one preview pool holds at most 2 lenses' buffers` once, and `fills the group's one preview pool`
  lines with bound 18 (22 when MinimumBufferCount is 8), never 27 or 33.
- One `the Live Photo reserve ... (the group's one, ...)` line for the group, not one for each lens.
- cameracaptured's `GM cv` near 22 images, not 39.
- Each switch's two lines, with `(the sensor's own times: ...)` on the first and the free memory on the second.
- In video mode with the tele as master, the 10 s line's `scaling` near the wide's, not 9 ms more.

Not fixed here: the graph's GPU wait in photo mode (`GW wc`), the host's memory pressure (another helper), and the 1x
switch's gap if the sensor's own times show it is the HAL's.

### zm104: the front photograph, the front movie and an indoor photograph (2026-12-11; host-tested, built as `out/camera-video1`, not booted)

Three failures of zm104 (and zm98, zm99), traced in iOS's log and the 24B156 cache:

- **Every front photograph -73247** (`UBProcessorV4.m:1111 "_nrfPlist->denoiseAndSharpening"`, then
  `BWPhotonicEngineNode.m:9282`). NRFV4 `-[UBProcessorV4 getProcessingTypeKey:metadata:separateHWISP:]` picks the
  tuning entry by the processing type, the input colour space and the frame's `QuadraBinningFactor` (from
  `_getExposureParameters`, 0 when absent): with 1 (an unbinned quadra readout) it asks the Quadra entry
  (`DefaultUBModeQuadraParameters`, `SingleImageQuadraParameters`, ...), otherwise the plain one. Every frame carried
  1. V54's back tunings have both entries; `Front-IQTuning.plist` has only `DefaultUBModeParameters`,
  `SingleImageParameters` and their non-Quadra kin, so the front's entry was nil. **Fix:** `frame_metadata_base`
  gives the front camera's frames `QuadraBinningFactor` 0 (`ocf_frame_quadra_binning`). CMCapture and NRFV4 scale
  geometry by `max(factor, 1)` (`_attachCameraIntrinsicMatrixToSampleBuffer:`, `_loadFrameMetadata`), so 0 places the
  picture as 1 did. The back cameras keep 1: their photographs worked in daylight. Rollback:
  `oneios-camera-front-qbf=1`. Line: `stream Front Ultra Wide Camera: frame metadata for format N: ..., QuadraBinningFactor 0
  (NRF: the plain tuning), ...`.
- **The front movie (VIS -12780, no frames in the 1080x1920 encoder session).** `config: Front Ultra Wide Camera
  PrimaryScaler: 1560x1560 '420v', CropRect 468,468 1560x1560; format 3 (sensor 4896x4896, FES 2496x2496, FES crop
  1560x2496)`. `_mscsn_calculateScalerCropAndOutputDimensions` makes the scaler's crop the largest rectangle with the
  aspect of the output's `NativeWidth`/`NativeHeight` inside the format's FES crop (the residual sensor overscan of
  `stabilizationOverscanFromSensorForFESCropDimensions:`). The plug-in gave every scaler the FES output's size
  (2496x2496, square), so `Video-10x16-FES-30`'s 1560x2496 crop shrank to 1560x1560: no room for a 1080x1920 movie and
  its stabilisation. The back's `Video-FullSensor-FES-30` lost its sides the same way (native 2464x1764, crop
  2464x1540, scaler 2152x1540; its movies recorded). **Fix:** `format()` gives `PrimaryScaler`, `SecondaryScaler` and
  `IntermediateTap` the format's `CropWidthForFES` x `CropHeightForFES` as their native size when it has one (inside
  the FES output). Rollback: `oneios-camera-scaler-native=fes`. Line: `config: Front Ultra Wide Camera PrimaryScaler:
  WxH ..., CropRect 0,0 1560x2496; format 3 (...)`, with W at most 1560 and H at most 2496, taller than wide.
  Not fixed: the landscape front movie. `Video-16x10-FES-30` (crop 2496x1560) resolves to the same stream format 3
  (CMCapture's resolver does not compare the FES crop), whose scalers now say 1560x2496; it failed before too (a
  square 1560x1560 is narrower than 1920) and is expected to fail still. That needs a stream format of its own, which
  the resolver would have to tell apart. Whether the crop's aspect comes from the scalers' native size or from
  `PostGDCCropWidth`/`Height` (both 2496x2496 before) is inferred from the two zm104 lines, not read: if the next
  boot still shows a square crop, `PostGDCCropWidth`/`Height` is the next to answer with the FES crop.
  zm107 showed the square crop again; camera-video2 answers `PostGDCCropWidth`/`Height` and turns the landscape
  formats' crops, and gives the scalers the FES output's size back ("zm107: camera-video1 booted", below).
- **An indoor back photograph -11800** (tele and wide, 30 ms at ISO 1502 and 2951): `FusionRemixStage` -73367 at
  `:1924` on the 4th frame, the EV- one the plug-in adds (`hdr_evm_bias`). The host made it as a quarter of the time
  at the same ISO, 7.5 ms, banded by the 50 Hz mains lamps; NRF's flicker and grey-ghost test refused it. **Fix** (the
  camera bridge, `runtime/bridges/camera/README.md`): on the lamps' flicker grid the EV- frame keeps 10 ms and lowers
  the ISO (`biased_values`). Rollback: `ONEIOS_CAMERA_EVM_FLICKER=off`.

Video on the other lenses: zm104's four back movies (encoder sessions 5, 10, 16, 20, 1920x1080) coded 120-190
frames each; only the front's (session 24) had none. Session 25 (1920x1440, no frames) is the Live Photo movie of
the failed front photograph.

Tests: `tests/test_formats.c` (`ocf_frame_quadra_binning`), `runtime/bridges/camera` `exposure_bias` and
`still_bracket_exposure`. Built as `out/camera-video1` (HEAD with camera-lens6; `H9ISP.mediacapture` CDHash `20570c76...`).
The Mac's `tests/host.sh` passes (the device test builds the plug-in with ASan and UBSan): it had stopped on three
old faults, fixed here: `ltm_blob` took an offset from a NULL buffer before its check (UBSan), the lanes' throughput
test ran its workers at utility QoS, whose sleeps macOS stretches (fewer than 10 jobs back in 600 ms), and the device
test still wanted 14-bit Bayer sensor raw where the plug-in says `bvc8` since 5f190277.

Proof lines for the next boot:
- A front photograph: no `_nrfPlist->denoiseAndSharpening` assert, `Delivering still image ... err:0`.
- A front movie: the `config:` line above, then encoder frames in the 1080x1920 session and no VIS -12780.
- An indoor back photograph: `hal: frame N exposed at -2.00 EV: 10.000 ms ISO I on the lamps' 10.000 ms flicker
  grid ...`, no `FusionRemixStage` `err=-73367`, `Delivering still image ... err:0`.

### zm107: camera-video1 booted; the front movie's shape is the post-GDC crop's (camera-video2; host-tested, not booted)

zm107 (2026-12-11, `out/session-logs/zm107/`) booted camera-video1. The front photograph's `denoiseAndSharpening`
assert is gone. Two `on the lamps'` lines came. Three photographs gave `DidFinishProcessingPhoto`, and one Live Photo
gave -11800. The front movie still failed: `config: Front Ultra Wide Camera PrimaryScaler: 1560x1560 '420v', CropRect
0,468 1560x1560` (zm104: `468,468`), and 16 `VIS: N. error -12780`.

Causes:
- **The front movie: the shape is the post-GDC crop's, not the scalers' native size.** camera-video1 moved the crop
  into the scalers' crop-sized native space (0,468 instead of 468,468) but kept it square. The shape comes from
  `_csp_videoCaptureDimensionsFromConnectionConfigurations` (read in the 24B156 cache). It starts the movie's capture
  size from the format's `postGDCCropDimensions` (`PostGDCCropWidth`/`Height`), keeps that aspect against the
  outputs' sizes, and converts it with `FigCaptureConvertDimensionsForAspectRatio`. The plug-in said the FES output,
  2496x2496, which is square. `_mscsn_calculateScalerCropAndOutputDimensions` then fits that shape inside the FES crop
  (1560 wide) and never makes it larger. **Fix:** `format()` says the FES crop as `PostGDCCropWidth`/`Height`
  (1560x2496 for `Video-10x16-FES-30`). It does so only when the FES output is square (the front's). The back's
  `Video-FullSensor-FES-30` (2464x1764, crop 2464x1540) keeps its zm107 sizing: 2152x1540, and its movies record. The
  scalers' native size and `GeometricDistortionCorrectedNative*` are the FES output again, as before camera-video1.
  Their CropRect is in that space. Rollback: `oneios-camera-postgdc=fes`, which replaces camera-video1's
  `oneios-camera-scaler-native=fes`.
- **The landscape front movie.** `Video-16x10-FES-30` (crop 2496x1560) and `Video-FES-30` resolve to the same stream
  format 3 as the portrait 10x16 entry, because CMCapture's resolver does not compare the FES crop. Their device
  formats (`1080p30-16x9`, `1080p30`, `720p30`: 1920x1080 and 1280x720) therefore got its portrait crops. CMCapture
  builds each source format from a copy of the stream format it resolved to, with the device format's
  `Width`/`Height`. **Fix:** the `FigCaptureSourceVideoFormat` wrapper (`OneiOSCamera.c`,
  `oneios_camera_crop_orientation`) turns a source format's `CropWidthForFES`/`Height`, `PostGDCCrop*`,
  `SensorCrop*` and `PreGDCSensorCrop*` to its own output's orientation. It does this when one is landscape, the
  other is portrait, and the turned crop fits the FES output (`ocf_crop_turns`). The Camera app receives the turned
  dictionary too (`copyXPCEncoding`). The stream itself keeps format 3, so the scalers' CropRect comes in its
  2496x2496 space, as the front's did in zm104. Rollback: `oneios-camera-crop-turn=0`. That the source format's
  dictionary holds the device format's `Width`/`Height` is read from `-[FigCaptureSourceVideoFormat
  _outputDimensions]` (it reads `kCVPixelBufferWidthKey` from that dictionary). Without them nothing turns, and the
  `crop: a WxH format's ... turned` line does not come.
- **The Live Photo -11800 (captureID 15, `AVFoundationErrorDomain -11800`, status -16950)** was a Portrait-mode
  photograph of the back camera (`commitMomentCapture as Photo: (Portrait)` at 17:32:51.96). Its photograph took
  12.6 s (`DidCapturePhoto` 1.8 s, `DidBecomeReadyForResponsiveRequest` 14.4 s; `Assertion failed _renderPipeline` of
  `com.apple.portrait` at 17:33:14). The Live Photo staging node started 20 s after the still
  (`_tagStillImageVISKeyFrames: ... currentBufferHostTime 3333.267s, stillImageCaptureHostTime 3313.644s`). By then
  the frames before the still had gone from its ring, so the movie had 1.05 s of video (3332.52-3333.57) against
  2.6 s of audio and ended with -16950. Every Live Photo in Photo mode recorded (captureID 16 and the others). The
  cause is the Portrait rendering's time, not the movie path. It is not changed here.

Tests: `tests/test_formats.c` (`ocf_crop_turns`: the landscape outputs turn, and the portrait, the square, a crop
already landscape and the back's 2464x1764 FES do not). `bash userland/camera/tests/host.sh`: reader 84, formats 7296
checks, m2m 32, lanes ok, 0 failed, on the build laptop and on the Mac, whose camera device test (79 checks, 0 failed)
builds `OneiOSCamera.c` with the wrapper. Built as `out/camera-video2` (HEAD e123ec63 with camera-lens8;
`H9ISP.mediacapture` CDHash `f65a408d...`); not booted.

Proof lines for the next boot:
- At load, `crop: a landscape format sharing a portrait stream format gets its crops turned (... wrapped)`. When the
  front's formats are made: `crop: a 1920x1080 format's 1560x2496 crop turned to 2496x1560 ...` (at most four lines).
- A portrait front movie: `config: Front Ultra Wide Camera PrimaryScaler: WxH '420v', CropRect X,Y W'xH'; format 3
  (...)` with the crop taller than wide (about 1560x2496 or less, X about 468), encoder frames in the 1080x1920
  session, and no `VIS: N. error -12780`.
- A landscape front movie (the phone turned): the PrimaryScaler's crop wider than tall, frames in the 1920x1080
  session.
- The back movies as in zm107: `PrimaryScaler: 2152x1540 'x420', CropRect 156,0 2152x1540; format 16`.

### zm106: camera-lens6 booted; the share made to its bound ahead, the telephoto's reserve, the late frames named (camera-lens7; host-tested, not booted)

zm106 (2026-12-11, `out/session-logs/zm106/`) booted camera-lens6, the guest at 5888 MiB, the host's lowest
MemAvailable 623 MiB. The bound 18 line came. The switches, with the new capture-time gap:

| Switch | Dropped | Late | Steady from | Longest gap | The sensor's own | Free memory (lowest) |
|---|---|---|---|---|---|---|
| first tele (photo) | 220 | 156 | not steady in 300 frames | 323.7 ms | not noted | 83 (50) MiB |
| 1x | 0 | 8 | 2527 ms | 151.0 ms | 133.3 ms | 92 (87) MiB |
| UW (video) | 0 | 11 | 3397 ms | 75.6 ms | 33.3 ms | 426 (406) MiB |
| tele | 0 | 2 | 356 ms | 167.5 ms | 152.4 ms | 466 MiB |
| 1x | 0 | 3 | 706 ms | 92.0 ms | 107.2 ms | 440 MiB |

- The wide and tele switches' gaps are the HAL's: the sensor's own interval is as long (107-152 ms, the HAL changing
  its physical sensor inside the session). The ultra-wide's 75.6 ms is ours (its sensor at 33.3 ms).
- The first tele switch cost `8 new graph buffers, 149 page faults a frame; Metal allocations meanwhile 2463 in 1295 ms
  (the longest 295.8 ms); the guest's free memory 83 MiB at the switch, 50 MiB at the lowest, 62785 pages compressed`.
  Its window also held the first photograph (17:21:46-48).

Causes found in the log and the code:
- **The pool had not made its bound.** The share's pool makes a buffer only when the hub finds none idle, so it held
  what the steady preview needed. The telephoto, the third lens at 1x, has no streaming outputs (not enabled, no
  handler), so `lens_warm_ask` skipped it and it was merged only at its switch (`fills the group's one preview pool` at
  17:21:39.001, the switch's own frame). The 8 buffers the bound still lacked were made on the hub at 83 MiB free, and
  their first textures made their converted images in the Metal runtime there.
- **A second Live Photo reserve.** The telephoto asked its reserve on the hub 0.1 ms before its first fill from the
  share (`out->from_share` still false), so the group's claim did not cover it: a second reserve of 4 buffers was made in
  7408 ms at the switch (`the Live Photo reserve made ... in 7408 ms`, no `the group's one`).
- **370 kernel errors from our memory reads.** `vm_note_now` passed the SDK's `HOST_VM_INFO64_COUNT` (104 words, revision
  6) and the guest's kernel knows 62: each call logged `host_statistics64() count is larger than expected ... likely to
  result in memory corruption`, every 10 frames of a switch's window.

camera-lens7 changes:
- **The share made to its bound ahead** (`lens_share_topup`, `lens_share_fill_run`): `lens_warm_ask` merges a lens by its
  graph pool's shape, with or without streaming outputs, and asks the maker queue once for each bound for the buffers
  the pool has not made (the share counts the buffers it noted new, `lens_share.made`). The per-lens merge jobs are gone.
  Line: `hub: lens: the group's one preview pool made ahead to its bound (asked on CAMERA's frames): N of M buffers made
  (the pool's bound 18; ...)`. The rollback is the share's own (`oneios-camera-lens-share=0`).
- **The reserve claimed by the graph pool's shape** (`lens_share_reserve_claim`): an output whose graph pool the share
  covers takes the group's reserve, filled from the share or not yet. A claimed reserve is offered to the group even
  before its output's first fill.
- **`host_statistics64` asked for revision 1** (`HOST_VM_INFO64_REV1_COUNT`, 38 words; the fields read are all in it).
- **A third switch line names the late frames** (`struct ocf_switch_late`, the first 12): `hub (camera N): lens switch
  to CAMERA, its late frames (L, the first K): T ms (gap G, hand-out H, sensor S, D dropped); ...`, each frame's time
  from the switch, the gap before it, its hand-out and the sensor's own interval, in ms. The ultra-wide's 3.4 s settle
  (the window held a recording's stop, `VTCompressionSessionInvalidate` at 17:24:14.70) is read from it next.

Not changed here, with the reasons:
- **The converted images** (14.5 MiB a textured 2304x1650 '420f' surface) are the Metal runtime's: sampling the planes
  with no copy needs a `VkSamplerYcbcrConversion`, an immutable sampler that the translated pipelines' bindless arrays do
  not take (`docs/gpu.md`, "The boot-args read whole"). That is metal2vulkan-rt work, not the plug-in's. The plug-in's
  part is how many distinct surfaces get textured: the share at 18 and one reserve of 4.
- **The HAL's 107-152 ms sensor change** was left for a separate build: covered since camera-lens8 ("The HAL's lens
  change covered", below).
- `BWPhotoDecompressorNode:PrimaryFormat` (21 x 5.5 MiB, the Live Photo movie's decoder) is left at CMCapture's count:
  it decodes the movie's frames, and a smaller pool would leave frames out of the movie.

Tests: `tests/test_formats.c` checks the late list (a frame's time, gap, hand-out and drops; at most `OCF_SWITCH_LATE`
kept, every late frame counted). `bash userland/camera/tests/host.sh`: 7283 checks, 0 failed.

Proof lines for the next boot:
- `hub: lens: the group's one preview pool made ahead to its bound ...` once, near the start, with the bound 18. Then at
  the first tele switch, `its cost: 0 new graph buffers`.
- One `the Live Photo reserve made` line for the group (`the group's one`). The telephoto has none of its own.
- No `host_statistics64() count is larger than expected` line.
- After each switch, a third line `... its late frames ...`. For the ultra-wide, its times against the recording's stop.

### The HAL's lens change covered (camera-lens8; host-tested, not booted)

zm106 measured the HAL's own gap at each change of its physical camera: the sensor's interval was 133.3 ms (to 1x),
152.4 ms (to the tele) and 107.2 ms (to 1x), 3-4 frames with no frame at all. The preview froze on the last frame
and then jumped. The guest cannot get the new camera's frames sooner, but it can keep the cadence:
- **Armed** (`cover_arm`) for 1.5 s (`OCF_COVER_ARM_NS`) when the zoom sent to the HAL passes a camera's
  (`ocf_cover_crosses`: below 1x the ultra-wide, 1x to 3x the wide, 3x to 5x the 3x, from 5x the 5x), and at a master
  change.
- **While armed**, the hub copies each stream frame it reads (picture, header, capture result) into a wired buffer of
  its own (about 1 ms for 1920x1440). From 0.85 of a frame time after the last frame it reads without waiting
  (`oneios_camera_reader_next_nowait`, the kernel's existing "do not wait" input of selectors 2 and 3), every 2 ms.
  Since camera-lens20 the read waits on a thread of its own and wakes the hub, with no polling and no sleep ("zm125
  and zm127" below).
- **When no frame came 2 1/3 frame times after the last one** (`ocf_cover_due`: 78, 111, 144 ms at 30 fps; camera-lens8
  had 1 1/3, 44 ms, see zm110 below), it hands the copy out again (`hub_cover_read`):
  - the same picture, sequence and capture result, so each lens is placed as for that frame, and the secondaries get
    their frames and metadata at their usual cadence;
  - the next frame time;
  - a capture ID of its own (`capture_id_shift`: every frame's ID is its sequence plus the copies before it, unique and
    rising, as `BWSlaveFrameSynchronizerNode` pairs by it).
- iOS crops each frame at its zoom of that moment, so its zoom animation goes on over the last picture until the new
  camera's first frame. After `OCF_COVER_MAX` (8) copies in a row the read waits as before: a stop, not a change.
- Never a copy: during a photograph (the stream switched to the photograph's size, or a photograph wanted), as a still,
  or after the size asked changed. No kernel or host change is needed.

Lines:
- `hub: the HAL's lens changes covered: ...` once.
- `hub (camera N): the HAL's lens change covered: K copies of the last frame over a gap of G ms (the sensor's own S ms)`,
  once for each covered gap (camera-lens21 adds `; N more not handed out, the hub came after their time`).
- The switch line's first part now ends `; K copies of the last frame handed out (the cover)`.

Rollback: `boot-args-add=oneios-camera-cover=0` (the read always waits, as camera-lens7).

Tests: `tests/test_formats.c` checks the cameras a zoom takes, the crossings, the frame time and when each copy is due.
`tests/test_reader.c` checks the no-wait read on the node (it returns -EAGAIN at the end, as the wait does).
`bash userland/camera/tests/host.sh`: reader 84, formats 7288 checks, 0 failed.

Proof lines for the next boot:
- At the 1x and tele switches, `the HAL's lens change covered: 3 copies ... over a gap of about 130 ms (the sensor's own
  133 ms)`.
- The switch line's longest gap between two frames under 50 ms where the sensor's own times show 107-152 ms, and its
  late frames line without those gaps.
- No new `Dropped preview frame` or `FrameSynchronizer` errors around a switch.
- xnuhost's `frame: camera zoom:` intervals without the 4-frame hole.

### zm110: camera-lens8 booted; the video share at one lens, the switch's new buffers by kind (camera-lens9; host-tested, not booted)

zm110 (2026-12-11, camera-video2 = HEAD with camera-lens7 and camera-lens8, guest 5632 MiB) had three back sessions:
photo (18:10:22-18:12:37: switches to the ultra-wide, the tele and back to 1x), a short photo one (18:12:46-18:13:01)
and video (from 18:13:01: a recording, a switch to the ultra-wide). What the lines showed:

- **The tele switch's "8 new graph buffers" were not the preview's.** The group's one pool had its bound 18 from
  18:10:43 (`graph buffers wired now 18 (98 MiB)`). In the switch's 12.4 s window the hub filled 4 buffers of the
  Live Photo reserve (asked 18:10:56.2, made 18:10:57.7 in 1393 ms) and 4 of a photograph's bracket (18:11:03-18:11:07
  on the tele; `made before the shutter: 1 of 4`, so 3 of 34.9 MiB were made at the shutter). The window's 220 page
  faults a frame, 19 MiB free at the lowest and 203710 pages compressed were that photograph, the reserve and the
  graph's 1821 Metal allocations at 57 MiB free, not the share. `note_surface` counted all three as "new graph
  buffers", and the reserve's 4 also as the share's own (`lens_share_note`, the pool's made count).
- **"10 of 13 made" in the video session** (18:13:02.8): the pool answered its threshold
  (`kCVReturnWouldExceedAllocationThreshold`), so every buffer it had was out (the graph's and the fill's): it was at
  its bound 22, 3 more than `lens_share_note` had counted. Nothing was missing.
- **Two reserves, one a session**: 18:10:57.7 beside pool `0x102d92c40` (the first photo session) and 18:12:51.1 beside
  `0x102d92d00` (the second; the first session's went with its share at `let_go`). Not two in one group.
- **The video share held two lenses' buffers for one lens**: the video graph streams the master alone (`one frame in 10
  (a secondary), none on its streaming outputs` for both others), but the share counted two lenses: 22 2152x1540
  'x420' buffers (`graph buffers wired now 22 (208 MiB)`), 96.6 MiB of them made ahead, while the graph held all 22
  behind its own lag and dropped 25-234 frames a 10 s all the same (the bound did not keep a frame).
- **The cover copied the hub's own late reads**: its three lines were `1 copies ... over a gap of 60-65 ms (the
  sensor's own 23.3-33.3 ms)`: no HAL gap; the hub read late. The copy at 44 ms carried the next frame time, and the
  real frame 16-21 ms later had that time too (`ocp_next_pts` gave it one tick more): the same picture twice, and the
  real one later by the copy's scaling. The HAL's 107-152 ms gaps did not come in zm110.

The fixes (camera-lens9):
- **The share holds the lenses CMCapture streams now** (`share_streaming_cap`, `ocf_share_streaming`): of the group's
  lenses, those whose `StreamingOutputsEnabled` is not 0, at least 1 and at most 2, from the configuration
  `group_secondaries` read last. Photo mode keeps 2 (18 at 9 a pool); video mode 1 (11, not 22: about 106 MiB of
  IOSurfaces less, and their converted images in the Metal runtime). Line, when it changes: `lens: group G streams N of
  its M lenses on their outputs: the group's one preview pool holds N lens's buffers ...`. Rollback:
  `boot-args-add=oneios-camera-share-lenses=2` (two lenses always, as camera-lens8).
- **The switch's new buffers by kind**: the cost line says `K new graph buffers (A the streaming outputs', B the Live
  Photo reserve's, C photographs')`; a reserve's buffer is no longer counted as the share's (`output_buffer` notes
  `from_reserve`), so the fill ahead asks what the pool lacks.
- **The fill says when the pool is at its bound**: `... (the pool at its bound B: these H and the G the graph held)`
  and the count is set to the bound (`lens_share_at_bound`), so no fill is asked again for buffers the pool has.
- **The cover's first copy at 2 1/3 frame times** (78 ms at 30 fps, then one a frame time): past the guest's own
  jitter (zm110's late frames: gaps of 50-99 ms with the sensor at 33-66 ms), inside the HAL's 107-152 ms. Rollback
  of the whole cover as before: `oneios-camera-cover=0`.

Not fixed here, found in the same log:
- The photograph's bracket at the shutter on the tele (3 of 4 buffers of 34.9 MiB made then, the guest at 57 MiB free):
  the photograph's path.
- The recording's stop (18:13:46) left the video graph holding every preview buffer for 60 s (`301 frames dropped for
  want of a buffer` every 10 s, the graph's handlers 0 ms, iOS's shutter `disabled for reasons: CaptureUnavailable`):
  the recording path.
- Hand-outs of 13-29 ms and scaling up to 168 ms in the late-frames lines at 3-116 page faults a frame: the hub
  competes for the CPU and memory with the graph's own work at the switch.

Tests: `tests/test_formats.c` checks `ocf_share_streaming` (photo 2, video 1, none seen 2, never 0 or over 2), the
video bound (11 a pool, one lens: 11) and the cover's new due times (no copy at 65 ms, one before 107 ms).
`bash userland/camera/tests/host.sh`: reader 84, formats 7300 checks, 0 failed; the Mac's device and lanes tests with
the build.

Proof lines for the next boot:
- Photo: `lens: group Back Triple Camera streams 2 of its 3 lenses ...`; video: `... streams 1 of its 3 lenses ...`
  and the video session's `graph buffers wired now` at about 11 of 9.7 MiB, not 22.
- Each switch's cost line with `(A the streaming outputs', B the Live Photo reserve's, C photographs')`: A 0 at the
  tele switch.
- A fill line ending `(the pool at its bound ...)` or with all asked made.
- No `the HAL's lens change covered` line with the sensor's own interval under 70 ms.

### zm111: camera-lens8 booted; the gaps the cover did not fill, measured (camera-lens10; host-tested, not booted)

zm111 (2026-12-11, camera-video2 = camera-lens8, guest 6144 MiB): all five switches dropped 0 frames and made 0 new
graph buffers. Late frames: tele 11, 1x 48, ultra-wide 3, tele 2, 1x 1. The cover handed out copies 6 times (1-3 copies
over gaps of 55-123 ms), but the longest gaps had none:
- The first tele switch (18:22:21.8): 294.7 ms at 668 ms (the sensor's own 33.3 ms: the frame came late) and 273 ms at
  942 ms (299.9 ms: the HAL had no frame), the cover armed (by the master change and the zoom 0.56x -> 4.30x), 0 copies.
- The ultra-wide switch (18:24:58.7): 207 ms at 429 ms (the sensor's own 33.3 ms), with copies handed out before and
  after it in the same armed window (18:24:58.876 and 18:25:00.040), so the cover was armed and had its frame.
- The host's `camera: 10 s` lines: 13 and 36 frames "made while it had no buffer posted" in the 20 s from the tele
  switch, 6 in the ultra-wide's: the guest did not read (a read gives the kernel's buffers back to the host). The host
  delivered 30 fps otherwise, and its physical camera changes came 33.3 ms after the frame before
  (`frame N from physical camera ...`), 590-620 ms after the zoom to 0.60.
- So the hub thread did not hand out a copy for 200-300 ms: either it was stalled in its read without waiting (that
  read takes the kernel camera driver's `ocd_lock`, which a control call, a zoom, holds while the host answers, up to
  200 ms before it gives up) or it did not run (the tele switch's worst scaling 44.7 ms where 5 ms is usual;
  cameracaptured at 243% CPU). Not more than 8 copies (none came), not an unarmed window.

camera-lens10 says which, at each such gap:
- `hub (camera N): a gap of G ms between two real frames (the sensor's own S ms; K copies handed out): R ms in the reads
  (the longest without waiting X ms; the cover's K sleeps ran over by at most V ms), O ms outside them; the hub's CPU
  time meanwhile C ms; the cover: ...` (the sleeps and a CPU time that is read: camera-lens17, zm120; since
  camera-lens20 `R ms in the reads (the cover's K waits for a copy's time ran over by at most V ms)`; since
  camera-lens21 `K copies handed out, N not: their time had passed`), for each
  gap of 100 ms or more in a switch's window or while the cover is armed (`hub_gap_note`; two clock reads a frame there,
  none elsewhere). X near G: the read was held in the kernel (a control call); O near G with C small: the hub did not
  run; C near G: the hub ran and was slow.
- The switch's cost line adds `zoom sends to the host N (the slowest X ms)`: each zoom control call is timed.

The kernel driver's part is fixed without waiting for that boot (2026-12-11, `drivers/camera`, built as
`out/kernel-ocd1`, not booted): a control call (zoom, exposure, torch, still) makes its host request under `ocd_lock`
and sends it after dropping it, under the transport's own command lock (`oc_cmd_lock` in `oneios_camera.c`), so the
read without waiting never waits for a host round trip. Starts and stops still hold `ocd_lock` for theirs (they change
the stream the reads take). With it, the gap line's "longest without waiting" stays at a read's own time (no host round
trip in it) while the switch line's zoom sends take what they take; a gap left with O near G is the hub not running.

The 1x switch's 48 late frames (18:22:53.3): the first 12 have gaps of 51-86 ms, a third of them with the sensor's own
interval at 66-73 ms (frames the host made while no buffer was posted, or the HAL's), the rest 51-60 ms with the
sensor at 33 ms: the hub 20-30 ms late. The window had the guest at 71 MiB free, 33 at the lowest, 61404 pages
compressed, while deferredmediad, healthd, ABDatabaseDoctor and HealthBalanceWidgetExtension started after the
photograph at 18:22:29 (the iOS daemons' memory), and the Live Photo staging node encoded 1-3 JPEGs in 10 s at
9.8-20.1 s each. The plug-in's own: the group's one pool at 22 buffers (120 MiB wired) and the photograph's 4 buffers
(139 MiB wired between photographs, the still path's choice since zm80).

Tests: no unit change (the lines are the hub's); `bash userland/camera/tests/host.sh` as camera-lens9; the Mac build and
its device and lanes tests.

Proof lines for the next boot: at each switch, the `a gap of ... between two real frames` lines for its long gaps, and
the cost line's `zoom sends to the host`.

### zm112: camera-lens9 booted; the Live Photo reserve at the camera's start, never at a switch (camera-lens11; host-tested, not booted)

zm112 (camera-lens9, `out/session-logs/zm112/`): the first tele switch (18:33:31) dropped 235 frames for want of a
buffer (the group's one pool at its bound 18) and had 181 late; its cost line said `11 new graph buffers (0 the
streaming outputs', 8 the Live Photo reserve's, 3 photographs')`. The other switches dropped none (2, 6, 2 and 15 late),
and the group streamed 1 of its 3 lenses in video and 2 in photo, as designed.
- One reserve, counted twice: the only `the Live Photo reserve made` line in that window (18:33:34.8, 4 of 4 buffers,
  "the group's one") was the group's one reserve. The wide's and the telephoto's PrimaryScaler each took its 4 buffers,
  and each output counted them as new from its own list of the surfaces it filled, so 8. The other two reserves of the
  session were later configurations' (18:35:33 after the photo graph was made again, 18:37:54 the front camera's).
- Made in the switch's window: the reserve was asked once the staging node had made `OCF_LIVE_JPEGS` (8) JPEGs, and the
  first JPEGs came 36 s after the start, 3 s into the tele switch (`8 JPEGs so far`, 18:33:34.7). Its 22 MiB were made
  and wired there with the guest at 15 MiB free at the lowest (134936 pages compressed). The pool ran dry before the
  reserve came (PrimaryScaler: 301 frames dropped, the reserve at 4 afterwards), while the staging node's software JPEG
  encodes held preview buffers for 257 ms to 7.5 s each (the encoder path's, not this plug-in's).

The fix (`live_reserve_ask_locked`, `ocf_reserve_ask_now`, `reserve_note`):
- The group's photo graph asks its one reserve at the camera's start: once the output fills the group's one preview
  pool (its second frame) and the group streams two lenses (photo mode's `StreamingOutputsEnabled`), before any JPEG,
  while the guest's memory is free. Another output (the front camera, a lens of another shape) still waits for the
  8 JPEGs. Video (one lens streaming) asks none, as before (no Live Photo staging node there).
- No reserve is asked while a lens switch is open: from the group's master change until the hub's switch line
  (`lens_switch_open_ns`, at most 20 s, `ocf_switch_open`). The ask waits and says once `hub: <camera> PrimaryScaler:
  the Live Photo reserve waits for the lens switch's end ...`.
- A reserve's buffer is new once, whichever output takes it first (`reserve_note`, one list for every output): the cost
  line's `the Live Photo reserve's` counts buffers made, not outputs that took them.
- Cost: the photo graph's reserve (4 x 2304x1650 '420f', 22 MiB wired) is made in every photo session, also one with no
  Live Photo. Rollback: `oneios-camera-live-reserve-early=0` (the 8 JPEGs, a switch's window included, as camera-lens10).
  Since camera-lens12 (zm114, below) the default is after the 8 JPEGs again, never in a switch's window, and this
  start-of-graph ask is `oneios-camera-live-reserve-early=1`.

Tests: `ocf_reserve_ask_now` and `ocf_switch_open` in `tests/test_formats.c` (Linux `bash userland/camera/tests/host.sh`:
reader 84, formats 7313, m2m 32, lanes ok, 0 failed; the Mac build and its device and lanes tests). Built as
`out/camera-lens11` from this commit, not booted.

Proof lines for the next boot: `hub: Back Camera PrimaryScaler: the group's photo graph started (two lenses
streaming): its reserve now, ...` and its `the Live Photo reserve made: 4 of 4 ... (the group's one ...)` in the
session's first seconds, before the first switch; every switch's cost line with `0 the Live Photo reserve's`; no
`reserve made` line inside a switch's window.

### zm110-zm112: the second movie, the front movie's VIS, the photograph's buffers at the start (camera-video3; host-tested, not booted)

zm110, zm111 and zm112 (2026-12-11, `out/session-logs/zm110/`, `zm111/`, `zm112/`) showed three faults.

- **The second movie of a session was never coded (zm110; a runtime fix).**
  - The first recording (18:13:15-18:13:26) finished in 9.3 s.
  - The second (18:13:36-18:13:46) never finished, until the graph stopped at 18:14:39.
  - Meanwhile the video graph held every preview buffer: `PrimaryScaler: the graph's pool has no idle buffer to spare`,
    up to 1801 frames dropped, and the shutter showed `CaptureUnavailable`.
  - The host's `encoder: session 15` coded 26 and then 32 frames, then `frames in 9, coded 0`. It closed after
    143.2 s with `not coded 8`.
  - The cause: CMCapture keeps one compression session across movies. The encoder helper's `CodecSession::drain`
    (`runtime/bridges/encoder/backend_ndk.rs`) queued MediaCodec's end of stream once, and `eos_queued` stayed true.
    A MediaCodec in sync mode takes no input after its end of stream until `AMediaCodec_flush`. So the second movie's
    frames went into a codec that had ended, its drain did nothing, and the guest's encoder kept the pixel buffers it
    had been given.
  - The fix: a codec that has ended is flushed before its next frame or drain. `RESTARTS` counts the flushes, and the
    next frame is a key frame.
  - The helper says `session N: flushed after its drain, coding again from a key frame` once a movie. The encoder's
    README has the details.
- **The front movie's VIS: no camera pose for the front (zm111).**
  - camera-video2's crop was right: `config: Front Ultra Wide Camera PrimaryScaler: 1320x2112 '420v', CropRect 468,0
    1560x2496`.
  - VIS still failed: `VIS: 1. error -12780, Setup VIS Processor`, then 9 `when rendering`.
  - The asserts before it (iOS's log, lines `2181` err 0, then `3328`, `11034` and `11254` err -12780) are
    VideoStabilizationV2's `GVSExtractCameraGeometryFromCameraInfoByPortType`. That assert is `cameraPoseData` (nil), so
    `FigSampleBufferProcessorCreateForGyroVideoStabilization` bailed with -12780. Pixel size and optical centre (its
    lines 2165 and 2175) passed.
  - The pose in `cameraInfoByPortType` is `-[BWFigVideoCaptureStream cameraPoseMatrix]`, which its init takes in this
    order:
    - the stream's own `CameraViewMatrix` when the stream lists it (the pose is its inverse);
    - else the lens group's `cameraPoseMatrixForPortType:` (the back lenses have a group; their VIS works);
    - else, for a single camera, an identity 3x4 that CMCapture makes only above platform 12, or for a repaired module.
  - The front has no group and got neither.
  - The fix: the front stream lists `CameraViewMatrix` and answers that same identity, 12 row-major floats (48 bytes,
    read from the 24B156 cache).
  - Boot argument `oneios-camera-front-view-matrix=0` lists nothing, as before (`docs/switches.md`).
  - Whether VIS's later steps pass is for the phone to show.
- **The photograph's buffers: decided once, at the camera's start (zm110, zm112).**
  - zm112's job started with 1200 MiB free. The still processing setup (11.9 s from the graph's start) took the memory
    while the job made, wired and touched one buffer at a time, and the job looked again before each one.
  - Result: `2 of 4 ... in 20596 ms ... (the guest's free memory 228 MiB ...)`. The telephoto's photograph made the
    other 2 at its asks, in 3856 and 858 ms, with 69289 and 40494 pages compressed. Those were the "3 photographs'"
    new buffers of the first tele switch's cost line, whose window dropped 235 frames.
  - zm110 was the same: 543 MiB free at the start, 1 of 4.
  - The fix, `still_early_run`:
    - It decides the count once, from the free memory at its start (`ocf_still_early_count`: as many as fit above
      `OCF_MAKE_HEADROOM`, at most 4).
    - It makes them all at once, then wires and touches them. What the setup takes meanwhile no longer stops it.
    - With 1200 or 543 MiB free, that is all 4.
  - A pool still left short is topped up (`still_early_top_up`, on the hub once a second, one vm look a second only
    while a pool is short). That happens once the free memory holds another buffer above the headroom, while no
    photograph has taken the pool. Since camera-lens17 (zm120) also one buffer a look while the compressor is quiet
    and the file-backed memory holds it (`ocf_top_up_count`, "zm120 and zm121" below).
  - The line now says `the photograph's buffers made before the shutter[, topped up]: N of 4 of ... (K new, ...)` and,
    when short, `(the guest's free memory F MiB at the start, N above 256 MiB: the rest when the memory is back, else
    at the shutter)`.
  - `oneios-camera-still-early=0` stays the rollback.
- Not this change's: zm112's switch line also counted `8 the Live Photo reserve's` (two reserves in one window). The
  reserve's claim belongs to the lens work, not to this change.

The phone should show:
- the helper's `session N: flushed after its drain` at a second movie, that movie's host session coding frames, and no
  run of drops after its stop;
- no `VIS: N. error -12780` for a front movie;
- `made before the shutter: 4 of 4` near the camera's start, and a first tele switch's cost with `0 photographs'`.

### zm113-zm115: the reserve after the JPEGs again, the lanes at default QoS, their copies at the start, a stall's threads (camera-lens12; host-tested, not booted)

What the logs showed (`out/session-logs/zm111` to `zm115`):

- **The lanes' encodes do not hold the preview's buffers.** Since camera-jpeg3 the staging node's call copies the frame
  and returns: every `jpeg: 10 s` line of zm111-zm115 says `the staging node's call (its hold of the preview buffer)
  0.01-2.41 ms a frame, at most 86.4 ms`. The "257 ms to 36 s each" of the hub's Live Photo line are the lanes' encodes
  of the plug-in's own 3 copies. The reserve's ask line said the opposite ("each preview buffer held by its encode") and
  is reworded. They are software encodes because the guest has no JPEG hardware (no AppleJPEGDriver; CMPhoto's
  paravirtualized JPEG path needs a kernel and host bridge, outside this plug-in).
- **Why an encode took seconds.** A calm encode is 33-66 ms (zm115 20:04:47: 144 in 10 s, 33.3 ms each). The slow ones
  come when the guest has no free memory: zm115 20:03:06-20:03:40, 4 encodes of 6.5-17.9 s, with `oneios-mem: free 1
  MiB ... wired 3376, compressor 497 MiB holding 1266 MiB` at 20:03:29 (wired 2580 MiB and nothing compressed 30 s
  before; `oneios-wired` owners IOKIT 788 to 2057 MiB, IOSurface kext 438, MLOCK 218; `oneios-gpu-clients`
  cameracaptured 129+44 to 550+721 MiB), and the kernel's own 10 s `oneios-cpu` line missing for 59 s. The lanes ran at
  utility QoS on top of that. The hub dropped 322 and 444 frames in those two 10 s windows with 2 and 0 frames given
  to the lanes: the graph itself lagged (the preview's GPU path and the pageout), not the JPEGs.
- **zm115's one failed photo** (`captureID:15`, `didFinishProcessingLivePhotoToMovieFileAtURL ... -11800`, status
  -16950) is that stall: `BWIrisStagingNode openValveWithIrisRequest: ... still PTS is 12347.7432 ..., queues contain V
  12322.3142-12324.3152`: the staging node's video queue had no frame of the 23 s before the still (the 4 encodes
  above), so the Live Photo's movie had no video. The still itself was written (`Closed container for captureID:15
  (err:0)`).
- **zm114's early reserve** (camera-lens11) took no buffer of the group's one pool and none of its bound: it is a pool
  of its own (`live_reserve_run`, 4 buffers, 22 MiB). What it cost was its place and time: asked 0.9 s after the start
  with the guest's CPUs full, made in 9678 ms (57-285 ms in zm111, zm113 and zm115, asked after the JPEGs) on the one
  serial maker queue, in front of the photograph's buffers, whose job then ran from 19:54:12.3 to 19:54:35.6 (23312 ms:
  139.6 MiB, free 963 to 80 MiB, 302071 pages zero-filled meanwhile), through the ultra-wide switch at 19:54:26 (182
  dropped, 67 MiB free) and into the telephoto's at 19:54:33.8 (555 dropped). zm115 (`oneios-camera-live-reserve-early=0`)
  had the photograph's buffers in 2174 ms, 9 s after the start, and the reserve in 57 ms after them.
- **zm114's preview then stopped for good**: `BWImageQueueSinkNode (Displayed Frames)` 4.08 fps at 19:54:35.99, 2.00
  at 19:54:37.99, then none; every hub line to the log's end has 590-602 frames dropped for want of a buffer; no `jpeg:
  10 s` line after 19:54:35; no `oneios-gpu-text` line of cameracaptured after 19:54:39; cameracaptured at 108-111% CPU
  with the guest idle (`oneios-top: cameracaptured cpu 109%, 11338 traps`): one thread spinning in user space while
  the graph kept all 22 buffers. Which thread is not in the log. zm115 (the kernel's control-call fix, the GPU
  runtime's held-imports fix, the reserve late) did not stop. Not proven which of the three it was.
- **zm115's first telephoto switch still dropped 276 frames** (`20:03:34.004581`, free 188 to 24 MiB, 103102 pages
  compressed, 2211 Metal allocations in 2059 ms); the four later switches dropped 0. Its `4 photographs'` were the 4
  buffers made, wired and touched 31 s before, filled for the first time (`still 1 given ... wiring 0.0 ms (wired
  before)`), not buffers made in the switch.

The fix (this commit, `out/camera-lens12`):

- The group's reserve is asked after the staging node's 8 JPEGs again (the default), behind the photograph's buffers on
  the maker queue, and never while a lens switch is open (camera-lens11's rule, now for this path too).
  `oneios-camera-live-reserve-early=1`: at the photo graph's start, as camera-lens11. `=0`: after the JPEGs, a switch's
  window included, as camera-lens10 and as zm115 ran.
- The lanes' 3 copies are asked when the group's photo graph gives its first frame (`oneios_camera_jpeg_copies_early`,
  from the hub), not at the staging node's first frame, and made on a user-initiated queue (was utility: 2.7 s in
  zm115, 13-24 s in zm111-zm114 with the frames `left out: the copies not made yet`). So the 8 JPEGs, and the reserve
  after them, come in the first seconds. Rollback `oneios-camera-jpeg-copies-early=0`.
- The lanes run at default QoS (was utility): below the hub and the graph's user-initiated work, above the daemons'
  utility and background work that fills the CPUs in a session's first minute. `oneios-camera-jpeg-qos=utility` is the
  rollback; `oneios-camera-jpeg-utility=0` still gives user-initiated.
- Lasting tools: the lanes' 10 s line ends with `the encodes done: N at default QoS, A ms each, B ms of it on a CPU`
  (since camera-lens13 a line of its own, `jpeg: 10 s, the lanes' encodes: ...`: zm116's log cut it off)
  (the thread's own CPU time: a slow encode that used little CPU waited for a page or a CPU, not for the encoder); the
  switch's cost line says `N photographs', M of them wired at the shutter, the rest made and wired before it`; and when
  a 10 s window dropped as many output frames as it read (at least 100 read; `ocf_stall_report`), the hub says this
  process's threads: `hub (camera N): the graph gave back too few buffers (...)` and up to 5 `stall thread T: P% CPU,
  name '...', queue '...': image+0xOFF (symbol+N) < ...` lines for the busiest of the next second, plus up to 8 named
  or queued as the camera's. At most 6 reports a process, one every 30 s; `oneios-camera-stall-threads=0` turns them
  off. A thread is suspended only for its register read and frame walk.

Not done here: the guest's memory in the camera's first minute (free 1 MiB in zm115, 67 MiB in zm114) is what slows
the encodes and the graph; the plug-in's own part of it is `MLOCK 218 MiB` (the photograph's 139.6, the reserve's 22,
the copies' 16.3 and the frame buffers' mapping), the rest is the graph's surfaces and the GPU runtime's imports
(`userland/metal`, another owner). JPEG hardware through the host is not built.

Tests: `ocf_stall_report` in `tests/test_formats.c`, the tiers in `tests/test_lanes.c` (Linux `bash
userland/camera/tests/host.sh`: reader 84, formats 7317, m2m 32, lanes ok, 0 failed; on the Mac `tests/host-mac.sh`:
JPEG lanes 46, device 79, 0 failed). The stall's thread walk is compiled for arm64e and macOS and not run by a test.
Built as `out/camera-lens12` (H9ISP.mediacapture CDHash `fd521db7f3e700f92e286fbe908a9edd3d199102`), not booted.

The phone should show:
- `jpeg: the lanes' copies asked at the group's photo graph's start ...` once, then `jpeg: the lanes' copies made: 3 of
  2304x1650 ... on a user-initiated queue, asked at the group's photo graph's start` within about a second of the start;
- `the photograph's buffers made before the shutter: 4 of 4` first, then `the Live Photo staging node compresses the
  preview in software (8 JPEGs so far; their encodes read copies ...)` and `the Live Photo reserve made: 4 of 4 ... in`
  some tens of ms, both before the first lens switch;
- `jpeg: the staging node's compressor: 2 lanes off its queue at default QoS` and 10 s lines ending `the encodes done:
  N at default QoS, A ms each, B ms of it on a CPU`;
- no `-11800` for a Live Photo's movie; if a window stalls, the `stall thread` lines name what runs.

### zm116: camera-lens12 booted; where the memory of the first minute goes, the reserve's job out of a switch (camera-lens13; host-tested, not booted)

zm116 ran camera-lens12 (`out/session-logs/zm116`). Its lines as expected: `jpeg: the lanes' copies made: 3 of 2304x1650
... in 704.8 ms on a user-initiated queue, asked at the group's photo graph's start` (2.7-24 s before), the lanes `at
default QoS`, the reserve asked after the 8 JPEGs 13 s after the start. The first telephoto switch still dropped 288
frames (free 293 to 18 MiB), the four later switches 0, and the second photograph's Live Photo movie failed -11800.

**The camera is opened 18 s after the boot's last line and the guest has no free memory from its third second.**

| when | what the log says |
|---|---|
| 20:18:16 | `oneios-mem: free 2944 MiB ... wired 741` |
| 20:18:44 | the Camera opens; the home screen's own surfaces are made in the same seconds |
| 20:18:47 | `free 30 MiB ... speculative 1581, wired 2182`; `GPU blobs: own 1197` MiB (235 at 20:18:36): backboardd 188 to 602 MiB, cameracaptured 38 to 407 MiB, the widgets and posters about 200 MiB |
| 20:18:45-47 | `memory: Metal textures over IOSurfaces '420f' 2304x1650 plane 0 as format 540 ... (two-plane: the runtime converts it into an own RGBA8Unorm image, 14.5 MiB each): 16 surfaces`: every buffer of the group's one preview pool that the graph has shown costs its 5.4 MiB surface and a 14.5 MiB image of the GPU runtime's (`oneios-gpu-sizes: cameracaptured ... <32 18`) |
| 20:18:51-20:19:02 | the still processing set-up, 10367 ms: the Photonic engine's pools (`memory: pool ...`: 777 MiB of capacity in 22 pools after this plug-in's cuts of 376 MiB) and `Metal heap 'FigMetalAllocatorBackend-Shared-PhotonicEngine' 260.0 MiB (wired)` (`Using shared emr: 260.0 MB (12:231.5 MB, 6:260.0 MB, 15:65.0 MB ...)`; the kernel's `cameracaptured ... other 3 (320 MiB)`) |
| 20:18:52-20:19:26 | the photograph's 4 buffers, 139.6 MiB wired, in 34348 ms on the maker queue (1793 ms in the second session, with 676 MiB free): `free 1323 MiB before, 45 after ... 397515 zero-filled meanwhile` (1553 MiB by every process) |
| 20:19:10-13 | the zoom towards the telephoto: BGRA surfaces of a new size at every step (`2240x1664`, `1472x1664`, `1600x1536` ..., up to 14.9 MiB each), the preview stitcher's CoreImage intermediates |
| 20:19:17.8 | the telephoto switch: no pool is made for it (its PrimaryScaler fills the group's one pool, its photograph takes the wide's early pool); `Metal allocations meanwhile 2182 in 4717 ms`, `oneios-gpu-kinds: cameracaptured ... made +352 gone +306` |
| 20:19:26.0 | the shutter (captureID 15, a 4-frame bracket and a Live Photo), 8 s into the switch |
| 20:19:26.06-26.58 | a fifth photograph buffer made at the still's ask (514.9 ms, 34.9 MiB, 9852 pages compressed; `the photograph's buffers wired 5 (174 MiB)`): the early job still held its 4 |
| 20:19:26.7-28.8 | the Live Photo reserve made (2088 ms, 22 MiB), behind the photograph's job on the maker queue: inside the switch's window (`4 the Live Photo reserve's`) |
| 20:19:29.0-29.3 | `FigCaptureMemoryReporter: m11:710096` to `m11:1028470`: cameracaptured 318 MiB larger in 0.3 s (the bracket's fusion); `m25` (compressed) 269 to 1428 MiB in the next 8 s |
| 20:19:30-40 | the Live Photo's movie: `Metal textures over IOSurfaces '420f' 2304x1650 ...: 32 surfaces, 81 textures` (16 before), `oneios-gpu-kinds: cameracaptured own task 230 (848 MiB) ... wired IOSurface 80 (509 MiB)` (119, 525 MiB and 43, 299 MiB at 20:19:30): the pools `BWPhotoDecompressorNode:PrimaryFormat 2304x1650 x 21 = 114.2 MiB` and `Tail 0 VIS Pipeline Stabilizer (GPU) 1920x1440 x 12 = 47.5 MiB` filled for the first time |
| 20:19:50 | `oneios-wired: 3306 MiB ... IOKIT 1980, IOSurface 395, MLOCK 253`, `compressor 346 MiB holding 845 MiB` |

So nothing is allocated "for the new lens". The 10 s around the first switch hold the first photograph (the fusion and
the Live Photo movie's pipeline filled for the first time), this plug-in's fifth photograph buffer and its reserve, and
the zoom's CoreImage intermediates, in a guest that had 293 MiB free because the camera's own start, the still
processing set-up and the home screen had taken the rest in the 33 s before.

**The stall's threads** (20:19:36, `333 output frames dropped ..., 219 frames read`): `oneios-camera` (the hub) 39%,
`com.apple.coremedia.sharedRootQueue.56` 21%, `m2v-submit` 17%, `m2v-fence` 7%, an unnamed thread 7%, the lanes 3% and
2%: under one CPU in all, nothing spinning. The process waited (for pages: `oneios-top: cameracaptured ... vm_fault
68226 (2739445 us)`). `its stack was not read` on all 7 and no queue label: the line did not say which call refused.

**The second photograph's movie** (captureID 16, 20:20:09, -16950): `queues contain V 13323.6222-13342.3245` with the
still at 13350.3443. From 20:19:50 to 20:20:19 the lanes finished 7 encodes of 7.5 to 18.6 s (`left out ... no copy
free, the lanes busy`), while the first photograph's processing and its movie ran. The encode's CPU figure read 0.0 ms
for every encode (CLOCK_THREAD_CPUTIME_ID does not count in this kernel) and the log cut the end of the 10 s line.

This commit (`out/camera-lens13`):

- The reserve's job waits while a lens switch is open (at most 20 s, `ocf_maker_wait`) and its line says `(N ms of it
  waiting for a lens switch's end)`. `oneios-camera-live-reserve-early=0` (camera-lens10's) does not wait.
- The lanes' encode figures are a line of their own, `jpeg: 10 s, the lanes' encodes: N done at default QoS, A ms each,
  B ms of it on a CPU ...`, and the CPU time is `thread_info`'s (which gave the lanes 2-3% in the stall's lines).
- A stall thread's line says why its stack was not read: `its stack was not read (thread_suspend 0x..)` or
  `(thread_get_state 0x.., N words)`.

What the plug-in could take from CMCapture, not done here (each changes what a boot must prove):

| lever | saves at most | risk |
|---|---|---|
| a cap on `BWPhotoDecompressorNode:PrimaryFormat` (21) and the VIS stabilizer's pool (12) in `pool_caps` (`OneiOSInference.c`) | about 70 and 24 MiB of surfaces at half, and the GPU runtime's textures over them | the Live Photo movie's tail stalls if it holds more at once; needs a boot with a Live Photo |
| the group's one preview pool at fewer than 18 and 4 (each buffer 5.4 MiB and a 14.5 MiB GPU image) | 20 MiB a buffer | more frames dropped for want of a buffer when the graph lags (zm52-zm106's history) |
| the fifth photograph buffer (the early job gives its 4 back before it wires them, or the ask waits for it) | 34.9 MiB at the first shutter | none known; not done only for want of a boot to prove the order |
| the photograph's early buffers later or fewer | 139.6 MiB in the first 30 s | the first photograph makes them at the shutter (zm112: 3.9 s a buffer) |
| Live Photo off, a smaller photograph, a shorter bracket | hundreds of MiB | each takes a capability away: the owner's decision |

The larger parts are not this plug-in's: the GPU runtime's 14.5 MiB image for each two-plane surface (`userland/metal`),
the home screen's 400 MiB of GPU memory arriving with the camera's start, and the guest's RAM (5886 MiB).

Tests: `ocf_maker_wait` in `tests/test_formats.c` (Linux `bash userland/camera/tests/host.sh`: reader 84, formats 7320,
m2m 32, lanes ok, 0 failed; Mac `tests/host-mac.sh`: JPEG lanes 46, device 79, 0 failed). Built as `out/camera-lens13`
(H9ISP.mediacapture CDHash `50e826152d48483d87275f50ac5379a24067f0b1`), not booted.

The phone should show: `the Live Photo reserve made: 4 of 4 ... (N ms of it waiting for a lens switch's end)` and a
first switch's cost with `0 the Live Photo reserve's`; `jpeg: 10 s, the lanes' encodes: ... B ms of it on a CPU` with B
above 0; a stall thread's line with a stack or the call that refused it.

### Live Photo off with `oneios-camera-live-photo=0` (2026-12-11, camera-lens14; host-tested, not booted)

The owner (2026-12-11): Live Photo may be turned off. What it cost in every photo session (zm88-zm116): CMCapture's
`BWIrisStagingNode` compresses each preview frame to a JPEG, in software here (the guest has no JPEG hardware: 2 lanes
of 33-66 ms encodes, cameracaptured at 150-250 % of a CPU in photo mode); the plug-in's reserve (4 x 5.4 MiB) and the
lanes' 3 copies (16.3 MiB), all wired; at the first photograph the movie's pools
(`BWPhotoDecompressorNode:PrimaryFormat` 21 x 5.4 MiB, the stabilizer's 12 x 4 MiB) and the GPU runtime's image of
each; and a movie that ended -11800 whenever the lanes were starved (zm115 captureID 15, zm116 captureID 16).

**How it is turned off.** In the device's `AVCaptureSession.plist` only the Photo format (4032x3024) has
`IrisSupported` (and `IrisVideoStabilizationSupported`). The plug-in's format wrapper
(`-[FigCaptureSourceVideoFormat initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:]`, the one that already
takes out cinematic stabilization and the depth formats: zm116 has its `vis:`, `depth:` and `crop:` lines) gives
CMCapture a copy of the dictionary without the two keys. Read in the 24B156 cache (`oneios-tool sym find` and `sym
dis`):

| who | reads | so |
|---|---|---|
| `-[FigCaptureSourceVideoFormat isIrisSupported]` (CMCapture, cameracaptured and every client) | the format dictionary's `IrisSupported` | NO; the dictionary a client is sent (`copyXPCEncoding`, `initWithXPCEncoding:`) has no such key |
| `-[AVCapturePhotoOutput _updateLivePhotoCaptureSupportedForSourceDevice:]` (AVFCapture, the client) | the active format's `isIrisSupported` | `isLivePhotoCaptureSupported` NO |
| `-[CAMIrisVideoRecordingCommand executeWithContext:]` (CameraUI) | `isLivePhotoCaptureSupported` before `setLivePhotoCaptureEnabled:` | Live Photo capture is never enabled, so cameracaptured's graph has no staging node, movie sink or Live Photo stabilizer |
| `-[CAMStillImageCaptureRequest _sanitizeCapturePhotoSettings:withContext:]` (CameraUI) | `isLivePhotoCaptureEnabled` | a photograph's settings lose the movie's URLs and metadata: it is a still |

cameracaptured's `isIrisSupported` and `isIrisVideoStabilizationSupported` are answered NO as well (a format made
before the wrap). When the wrap cannot be made, nothing is changed (`live photo: kept: ...`): the getters alone would
leave a client asking for a movie cameracaptured cannot make. In the plug-in, with Live Photo off, the lanes' copies
are not asked at the photo graph's start and no reserve is made (`live_reserve_on`, `oneios_camera_jpeg_copies_early`).

**Not changed:** the Camera's LIVE button. `CAMCaptureCapabilities` (`isLivePhotoSupportedForDevicePosition:`) takes it
from AVGestalt's table of the model in the Camera's own process, not from the format; pressing it changes nothing (a
guess from the code read above, not seen on the phone). Hiding it needs AVGestalt's answer in the Camera's process
(as `liboneios-avgestalt.dylib` does in audiomxd, hosted 0135) or a default of `com.apple.camera`: not done.

**The switch.** Boot argument `oneios-camera-live-photo=0`: off. Without the word, or with
`oneios-camera-live-photo=1`, Live Photo is as CMCapture's format says (as camera-lens13). It is the S25 Ultra's
default through its host row's `boot-args-add` (`runtime/bridges/hw/host_device.rs`, the commit after this
section's; `oneios-camera-live-photo=1` in a session's `boot-args-add` keeps the row's word out: the rollback). With
a runtime built before the row had the word, the session config sets it: `oneios-tool phone conf set
boot-args-add="... oneios-camera-live-photo=0"` (with the config's other words). Every other row, the S24 Ultra's
first, is not changed.

Tests: `tests/test_device_mac.m` (the dictionary's copy without the two keys, one without them left alone; with
macOS's own CMCapture, a `FigCaptureSourceVideoFormat` made of a dictionary with `IrisSupported` answers
`isIrisSupported` YES before the wrap and NO after it, its `formatDictionary` without the key): Mac
`tests/host-mac.sh` JPEG lanes 46, device 88, 0 failed; Linux `bash userland/camera/tests/host.sh` reader 84, formats
7320, m2m 32, lanes ok, 0 failed. Built as `out/camera-lens14` (H9ISP.mediacapture sha256 `fada63a4c0fe...`, CDHash
`88b2a6480834e8c1ab51feb16013fc7fe9e5c24a`), not booted.

The phone should show, with the word: `live photo: off (oneios-camera-live-photo=0): IrisSupported leaves every source
format ...` at the plug-in's load and `live photo: off: a 4032x3024 source format is made without IrisSupported (N so
far)` for each device's Photo format; no `BWIrisStagingNode` line in iOS's log (zm116: 110), no `jpeg:` line of the
plug-in (no lanes, no copies), no `the Live Photo reserve` line and `Live Photo off (oneios-camera-live-photo=0): no
Live Photo reserve: ...` once; no pool `BWPhotoDecompressorNode:PrimaryFormat` in the `memory: pool` lines; a
photograph's `Delivering still image with processing flags ...` in cameracaptured and `didFinishProcessingPhoto:error:`
and `didFinishCaptureForResolvedSettings:` in the Camera with no error, and no `DidFinishRecordingLivePhoto`.

### The master's picture alone in photo mode, one word for nothing made ahead, why the frame buffers never mapped (2026-12-11, `docs/camera-redesign.md` B1, B2, C3; camera-lens15; host-tested, not booted)

**The secondary lens gets no streaming frames (B1).** One host stream feeds every back lens (`lens_place` cuts each
lens's picture from the one HAL frame). In photo mode CMCapture's group configuration names the ultra-wide beside the
wide with `StreamingOutputsEnabled` 1 at ratio 1 (zm116: `group Back Triple Camera: Back Ultra Wide Camera: one frame in
1 (a secondary)`), so the hub scaled every HAL frame twice, into the master's PrimaryScaler buffer and into the
secondary's: the same picture. zm116 in photo mode: `handed out in 5.3-7.5 ms a frame: scaling 3.9-5.3 ms`, `graph
buffers wired now 18 (98 MiB)` (two lenses' share of the group's one pool, each buffer with a 14.5 MiB converted image
in the GPU runtime once textured), and 190-333 frames a 10 s `dropped for want of a buffer`. Video mode already runs on
the master alone (CMCapture's own `StreamingOutputsEnabled` 0 for both others), and zm35-zm51 ran photo mode with no
frame at all for the secondaries: the preview ran, only the lens choice failed, for want of their metadata, which the
master's frames carry since then (`md_share_only`, at least once in `OCF_SHARE_EVERY` frames).

Now a secondary lens of a group whose lenses are cut from one host stream is given no frames on its streaming outputs
whatever the configuration says (`ocf_secondary_off` in `oneios_camera_formats.c`, applied in `group_secondaries`):
the group streams 1 lens in both modes, the group's one preview pool holds one lens's buffers (bound 9 in photo), and
the hub scales each frame once. A photograph asked of a secondary still gets its frames (`stream_wants_still`), the
lens that becomes the master gets every frame from that moment, and the primary and a camera that is no lens (the
front) are as configured. The photo graph is still known by CMCapture's own configuration (`share_streaming_config`:
the lanes' copies and `oneios-camera-live-reserve-early=1` with Live Photo on). Boot argument
`oneios-camera-secondaries=config`: CMCapture's `StreamingOutputsEnabled` as it is, as camera-lens14 (rollback);
`oneios-camera-secondaries=all` as before. The risk, not seen in any log: at a zoom across a lens the preview stitcher
or the selector may want the two pictures at the same time, and the one pool has 9 buffers, not 18, while the old
master's frames are still in the graph; the first boot compares the switch lines with `=config`.

**One word for nothing made ahead (B2).** `oneios-camera-ahead=0`: the photograph's buffers are made at the shutter (as
`oneios-camera-still-early=0`: 4 x 34.9 MiB wired from the camera's start otherwise), no Live Photo reserve is made (as
`oneios-camera-live-reserve=0`) and the JPEG lanes' copies are not wired. It is not the default and no second build is
needed: the same `out/camera-lens15` with the word. To boot only once the GPU runtime's memory cut has left the guest
free memory at the first photograph; with memory short the shutter pays the first touches again (zm112: 3.9 s a
buffer). With `oneios-camera-live-photo=0` the reserve and the copies are gone already and the word is
`oneios-camera-still-early=0`'s.

**Why the frame buffers never mapped (C3).** `frame buffers not mapped (0xe00002c2)` in every boot since zm55: the
kernel's own line is in the same logs, once at each camera start, `60[cameracaptured]: rejecting attempt to extract
from kernel_object` (zm116: 4, in `ioslog.txt` and `xnuhost.log`). The frame buffers are `kmem_alloc_contig(...
KMA_KOBJECT ...)` memory, pages of the kernel's own object; `AppleH9CamIn`'s memory type 0 described them by their
kernel addresses, and mapping that into a task makes a named entry of the kernel map's range
(`IOGeneralMemoryDescriptor::memoryReferenceCreate`, `mach_make_memory_entry_share`, `vm_map_remap_extract`), which
`_vm_map_remap_check_not_kernel` refuses with that line (`KERN_INVALID_RIGHT`); `IOConnectMapMemory64` answers any failed
map `kIOReturnBadArgument`. The kernel's side is fixed by the host helper (a physical-range descriptor,
`drivers/camera/README.md` "The frame buffers' map", `out/kernel-ocd2-stage`, not booted); the plug-in's side needed
no change (`oneios_camera_reader.c` maps memory type 0 at its first read and reads with selector 3; the reader's host
test covers that path, the phone has never run it).

Tests: `ocf_secondary_off` and the triple camera's photo configuration in `tests/test_formats.c` (Linux `bash
userland/camera/tests/host.sh`: reader 84, formats 7325, m2m 32, lanes ok, 0 failed; Mac `tests/host-mac.sh`: JPEG
lanes 46, device 88, 0 failed). Built as `out/camera-lens15` (H9ISP.mediacapture sha256 `3feeeeb6c734...`, CDHash
`2947d5f13727be822ad4e43646d53aaf762abdf2`), not booted.

The phone should show: `lens: a secondary lens of a group fed by one host stream is given no streaming frames ...`
once; in photo mode `group Back Triple Camera: Back Ultra Wide Camera: one frame in 1 (a secondary), none on its
streaming outputs (CMCapture asked them: one host stream feeds every lens, the master's picture alone)` and `lens: group
Back Triple Camera streams 1 of its 3 lenses on their outputs: the group's one preview pool holds 1 lens's buffers`;
the hub's pages line with `graph buffers wired now` about 9 (zm116: 18) and its 10 s line with `scaling` about half
(zm116: 3.9-5.3 ms); the five lens switches' lines with 0 dropped. With the kernel of `out/kernel-ocd2-stage`:
`AppleH9CamIn: memory type 0: 3 frame buffers of B bytes as a physical range`, the hub's pages line with `frame
buffers mapped and wired` (or `mapped`) in place of `not mapped (0xe00002c2)`, and no `rejecting attempt to extract from
kernel_object` line.

### A map that cannot be read no longer kills cameracaptured (2026-12-11, zm119; camera-lens16; host-tested, not booted)

**The fault (zm119, kernel-ocd2: the first kernel whose map came back good).** `AppleH9CamIn: memory type 0: 3 frame
buffers of 18878464 bytes as a physical range` at each camera start, and about 0.6 s later
`sheng-exc: cameracaptured[60] exception type=0x1 code=0x2 subcode=0x12561c040` (EXC_BAD_ACCESS,
KERN_PROTECTION_FAILURE, to the process SIGBUS): 16 times in the boot, once for each cameracaptured launchd started
(pids 60, 436, 441, 445, 450, 454, 459, 562, 573, 587, 596, 605, 623, 650, 703 and one more), no preview frame, no
lens switch. The plug-in's mapped read (`mapped_next`, selector 3) ran on the phone for the first time there.

**What the plug-in did at the fault [F, the exception's registers].** `pc=0x100866c74` is `ldrb w10, [x0, x8]` with
`x0 = far = 0x12561c040`, `x8 = 0`, `x1 = 0x3f4800` (4,147,200: one 1920x1440 4:2:0 picture), `x2 = 0x1000`: the hub's
first touch of the frame's pages (one byte a page), its first iteration. So: a byte load (no alignment, no exclusive
or atomic access), of the first byte of the first picture (the offset selector 3 gave, 64 bytes into a page: the
frame's header before it), inside the map (the reader checks `offset + bytes <= the map's bytes` before). The sizes:
18878464 is the driver's span of a buffer (`OC_FRAME_DATA` 64 + the room 18874368 + the capture result's room,
rounded up to 4 KiB; `drivers/camera/oneios_camera.c`, `oc_memory`), 18874432 in the driver's other line is the room
and the header: both are the kernel's, the plug-in reads only the offset and the bytes the kernel gives for a frame.
Every one of the 16 faults is at `...040`. `far page 0x0 managed=-1`: the task's page table had no entry for the
page when the exception was made, and `code=0x2` is the fault handler's answer: the kernel could not serve a read of
the range it had mapped. The cause is on the kernel's side (the host helper's reading, `docs/hardware.md` 7 and
`drivers/camera/README.md`: the buffers began 12 KiB into a 16 KiB page, and IOKit's physical memory entry for such
a range has a negative offset; kernel-ocd3 puts them on whole 16 KiB pages); `oneios-camera-map=0` (zm120) is the
kernel-address descriptor again, whose map is refused and the plug-in copies.

**The fix here (`oneios_camera_reader.c`).** A map the kernel gives is read through the kernel before a frame is read
out of it: `oneios_camera_reader_map_check` reads the first and the last byte of a range with `vm_read_overwrite`
(one byte each: a page that cannot be served is an error returned, not a fault taken), on the whole map when it is
made (before it is wired) and on each picture the first time a frame lies at a new offset of the map (3 buffers: 8
reads in all for a camera's life, about 70 us each). A failed check gives the map back (`IOConnectUnmapMemory64`)
and the copy (selector 2) is read from then on: one frame is lost when the check fails on a picture. The hub's 10 s
pages line then says `frame buffers mapped but not readable (0x<the read's kern_return_t>, the region's protection
read|no read|none): unmapped: copied into N KiB, ...` in place of `frame buffers mapped and wired` or `frame buffers
not mapped (0xe00002c2): ...`: the region's protection (`vm_region_64` at the failed byte) says whether the kernel
made the mapping without read access or made it readable and could not fill it.

**Not known:** whether the kernel's read of such a range fails as the task's did (zm119's exception code is the
fault handler's own, which a `vm_read_overwrite` of the same address goes through too, so it should; a boot with a
kernel whose map is given and cannot be read is the proof: `mapped but not readable` and a preview, or the fault
again). No switch: the check is 2 reads at a camera's start and 6 more.

**Tested:** `tests/host.sh` on Linux (reader 84, formats 7325, m2m 32, lanes: 0 failed) and `tests/host-mac.sh` on the
Mac build host (JPEG lanes 46, device 95, 0 failed; 7 new: a readable range passes, also from 64 bytes into it; a
range of no access and a range whose last page alone has none are an error with the region's protection 0, not a
fault). Built as `out/camera-lens16` (`H9ISP.mediacapture` sha256 `66b5251a896443a4...`, CDHash
`39fe575213223bd397dd7b2bd8e002bc267c1d80`). **Not booted.**

### zm153 and zm154: camera-lens35 on the phone (2026-12-12, runtime-post28 and post29; phone-booted)

zm153 (camera-lens35, runtime-post28; `out/session-logs/zm153`, `out/rec/zm153a`) and zm154 (camera-lens35,
runtime-post29; `out/session-logs/zm154`):

- **The direct zoom in from the ultra wide is a fast zoom, no box.** `.5 -> 8`: `27 ms 1.09 (0.62x, crop 0.32, ...,
  forced); 60 ms 0.95 (2.64x, crop 0.62, ..., forced); 94 ms 0.99 (4.03x, crop 0.94 ...)` (zm151: `90 ms 0.18`);
  `.5 -> 4`: `64 ms 0.95 (1.48x ...); 88 ms 0.98 (2.19x ...)` (zm151: `0.33`). The screen recording's frames
  1940-2010 (`out/rec/zm153-png/sheet11.png`) fill the screen through the whole change: steps of 4.30, 1.55, 1.27,
  1.21, 1.07 and 1.11 times on the wide, then the cut to the telephoto. The first 4.3 times is iOS's own first step
  at 30 frames a second.
- **8x -> 1x and 1x -> 4x stay right** (`93 ms 1.00 (7.92x, crop 7.92, placed for 4.67 P ...)`; 1x -> 4x
  `68 ms 0.95 ... forced`).
- **Still open:** the zoom outs from the guarded wide's 4x have one frame about 1.25 times tighter than iOS
  (`99 ms 1.25 (4.97x, crop 7.03, placed for 4.23 P ...)` on 4 -> .5, `89 ms 1.24 (5.01x, crop 4.04, placed for 2.41
  P ...)` on 4 -> 1; zm151: 1.59), and the cut between two lenses still shows their parallax.
- **Video at 4x (zm154):** three movies, each 1x -> 4x -> 1x; the preview zoomed at 4x and kept running, and the
  pulled IMG_0270.MOV shows the 4x part filling the frame (the encoder deadlock that froze zm153's movie and preview is
  `runtime/bridges/encoder/README.md` "Units that come after the feeds stopped").

### Two cameras at once: a multi-camera session's front camera runs beside the back one (2026-12-12, camera-lens67; booted as dual1: `docs/hardware.md` "Two cameras at once")

The owner's decision after tg3: run two cameras at once, as an iPhone does. The phone's HAL lists the pairs it runs at
once (`dumpsys media.camera` on One UI: `== Concurrent ID combinations: 2 == { 1 0 } { 3 0 }`): the front camera 1
with the back logical camera 0. What was built, layer by layer:

- **The host** (`runtime/bridges/camera/README.md` "Two cameras at once", commit `d6120acb`): a second camera helper
  process with a ring of its own runs the second camera; the `oneios,camera` device puts both helpers' frames on the
  one frame queue, each with its camera in `oc_frame.role` (`OC_CMD_START2`, `OC_CMD_STOP2`). On only where the host
  row says so (`ONEIOS_CAMERA_SECOND=1`, the Galaxy S25 Ultra's; `camera-second=0` is the rollback). The second camera
  is capped at 1920x1440 and 30 fps and refused (EBUSY) beside a stream above 2560x1440 or 30 fps: two cameras cost
  power.
- **The kernel** (`drivers/camera/README.md` "Two cameras at once"): `ONEIOS_CAMERA_SECOND` starts and stops the
  second camera beside the session's; a read never passes over a frame for one of the other camera.
- **This plug-in**: the hub's camera is the back one, with everything it has with one camera (the lenses by the HAL's
  zoom, the cover, the photograph, the torch); the front is the second camera. Its streams are not members: the hub
  reads its frames through the same reads (`header.sensor` is the front's) and gives them to the second camera's
  streams as they come (`second_give`, the same `give_frame` and `deliver_locked` as a member's), before any of the
  hub's own state is touched. A Start of a front stream while the hub runs the back for a stream its graph streams
  makes it a stream of the second camera (`ocf_second_how`: join); a Start of a back stream while the hub runs the
  front makes the back take the hub and the front's streams the second camera's (swap: the back's lenses and zoom are
  the hub's). The hub asks the kernel before its next read (`second_ask_locked`, as the torch's level).
- **The fallback is tg1's dark stream**: where the kernel or the host refuses the second camera, or it gives no frame
  for 2.5 s after the ask (2 s after its last frame: `ocf_second_late`; a HAL that refuses the pair, a helper that
  died), `second_fail` starts its streams again the old way: the front takes the phone's one camera, the back's
  streams go on dark, and the session tries no second camera again until every stream stopped. Without
  `oneios-camera-second=1` in the boot arguments (every phone but the S25 Ultra's row) nothing of this runs: a
  multi-camera session is tg1's, and one camera is as before.
- When the back's streams stop and the front's are still streamed, the front gets the hub 300 ms later
  (`dark_promote`), as a dark stream does.

**Telegram's back device** in its dual mode is the plain wide `Back Camera` (`configure(position: .back, dual: true)`
skips the triple camera; 1920x1080): it is the hub's stream, so the flip shows the real back picture (Telegram only
changes which data output it records). A pinch on it sets that device's zoom factor, which goes to the HAL as camera
0's zoom ratio (`lens_zoom_send`): the logical camera changes to the 3x and the 5x itself, as in the Camera app. A
wide-angle device's zoom begins at 1x, so the ultra-wide is not reachable from Telegram's dual mode by a pinch (it is
in Telegram's own non-dual recorder, which uses the triple camera).

Host tests: `tests/test_formats.c` `second_camera` (which Start joins or swaps, when the second camera is given up),
the driver's `tests/test_camera_dev.c` (the command, the START2 and STOP2 due, the pass-over rule, the cap), the
host's `cargo test -p onecamera` (`second_camera`: frames of both roles through the device with the test back end).
The plug-in compiles and the Mac's device test passes (one camera: `95 checks, 0 failed`); the two-camera lifecycle
of the plug-in (join, swap, fail, promote) is not run by any host test: the phone is its test.

Built as `out/camera-lens67` (CDHash `fca9b0a7...`), addon `out/addon-dual1/kernel.kc.gpuaddon`; kernel
`out/kernel-dual1/kernel.kc` (sha256 `b4a876b4a8270bb1`); runtime `out/rt-dual1`. Not booted. On the phone, a
Telegram video message: `two cameras at once: on`, `stream Front ...: started while the back camera runs ...: the
second camera beside it`, `hub (camera 1): the second camera 2 asked beside it, WxH at 30 fps: two cameras at once`,
`hub (camera 1): the second camera 2's first frame`, and every 10 s `hub (camera 1): the second camera 2: 10 s, N
frames`; in `xnuhost.log` `camera: second camera on:` and `camera: 10 s (role 2, the second camera)`. A fallback says
`the second camera 2 gave no frame for` or `asked beside it, ...: <error>` and then tg1's dark lines. Rollback:
`oneios-tool phone conf set camera-second=0`.

### tg3: Telegram's flip inside its multi-camera session gives the session no sign (2026-12-12, camera-lens65 booted; no code change)

Booted tg3 (camera-lens65, `out/session-logs/tg3`): a 15 s hold recorded and sent a round video (the first one that
worked); in a second, locked recording the in-recorder flip at 21:28:09.88 turned the round preview black until the
cancel. That black is the dark back stream, as "tg1" said it would be. What the flip looks like from our side:

- **Nothing reaches cameracaptured.** Between 21:28:09.8 and 21:28:10.5 the log has no line of Telegram's
  `AVCaptureSession`, `AVCaptureFigVideoDevice` or connection, no new configuration, no Stop or Start, no stream
  property set. Both `BWImageQueueSinkNode (Displayed Frames)` monitors and both data outputs go on at their rates
  before and after (27.6 and 9.4 a second in the interval that ends 21:28:11.97, as in the one before the flip).
- **Telegram's source says the same** (`submodules/Camera/CameraLegacy/Sources/LegacyCamera.swift`, `togglePosition`):
  with its dual camera on, a flip only changes which of the two data outputs' frames its recorder takes
  (`positionValue`, `markPositionChange`). The session, both previews and both outputs stay as they are. The one
  call that follows the camera in use is the zoom (`setZoomDelta`: the front's device when the front is shown, else the
  back's), and it comes only with a pinch.

So there is no signal to move the phone's one camera on: in this mode an iPhone runs both cameras, and so must we
for the flip to show the back. That is not done ("two cameras at once" below: more than one open camera in the
helper, a second stream of frames through xnuhost's device and the kernel's client, and a hub that feeds two cameras).
The cheapest shape seen so far, not built: keep the one channel, have the helper run the two cameras and tag each
frame with its camera (the header's `sensor`), and let the hub give each frame to the members of its camera. Whether
the S25 Ultra's HAL opens the front and the back together is not checked. (Done since, in another shape: a second helper
process runs the second camera; "Two cameras at once" above, 2026-12-12, not booted.)

**Where "multi-camera supported" comes from, and why the plug-in cannot answer NO (24B156, read 2026-12-12).**
`+[AVCaptureMultiCamSession isMultiCamSupported]` is one tail call, `AVGestaltGetBoolAnswer(
AVGQCaptureSessionSupportsMultiCamCapture)`. That table is built once in each process by
`__avgestalt_buildDataBase_block_invoke`, whose only calls are `FigCaptureGetModelSpecificName`,
`AVGestaltGetDeviceFeatures`, `dyld_get_active_platform` and `dyld_program_sdk_at_least`; `AVGestaltGetDeviceFeatures`
is compiled code over the 41 model names (it makes `NSNumber`s, reads no file). So the answer depends on the model
name (`/product unique-model`, our `camera-model=V54AP`) and the app's SDK, and on nothing cameracaptured, the
plug-in's formats, a plist of the image, a preference or MobileGestalt says. The stream formats' own multi-camera
flags do not enter it; Telegram does not read them, and a multi-camera session whose formats say no is refused when the
input is added, not avoided. From our layers the answer can change in two ways only, neither done:

- another model name: one in no row loses the rear camera in the Camera app (2026-12-09, "No back camera in the
  Camera app"), and a row with the back's virtual cameras and without multi-camera is not expected among iOS 27's
  phones (not checked row by row);
- code inside every app's process: hosted 0135's insert, which today gives `liboneios-avgestalt.dylib` to audiomxd
  alone, widened to the apps, and the library replacing that class method (its `__interpose` does not reach a call
  inside the shared cache, so it would be the method's implementation that is replaced). That puts our library, with
  get-task-allow and without `CS_RESTRICT`, into every App Store app: the owner's decision, not taken here.

**Telegram has a mode with one camera, and it is the one the owner's goal describes.** `legacyIsDualCameraSupported`
(`LegacyCameraImpl.swift`) answers no for the round video when iOS's Low Power Mode is on
(`ProcessInfo.isLowPowerModeEnabled`). Telegram then makes a plain `AVCaptureSession` with one camera; its flip stops
the session, puts the other camera in and starts it (the flip the Camera app and Instagram do, zm189), and its back
camera is then the virtual one (`builtInTripleCamera`; in the dual mode it is the wide alone, with no lens to switch
to), so a pinch switches the lenses as in Instagram. Not tried on the phone: turn Low Power Mode on in iOS (Settings,
Battery), then record a video message, flip, pinch, send. The start should also be shorter (a session of one camera
is running 0.23 s after its Starts, zm189; tg2's multi-camera one took 3.7 s).

### tg2: the multi-camera session started, the recording began 0.65 s before the finger left (2026-12-12, camera-lens65 booted; camera-lens66 host-tested, not booted)

Booted tg2 (camera-lens65, `out/session-logs/tg2`, Telegram pid 429; the hold from the haptic at 21:18:59.11 to the one
at 21:19:06.69, 7.6 s). The dark stream worked: `stream Back Camera: started while the phone's one camera runs the
front ... a dark stream` 21:19:00.537, cameracaptured's `ConfigurationDidBecomeLive` and `DidStartRunning` at
21:19:03.709 (tg1: never), Telegram's `AVCaptureSessionDidStartRunningNotification` 21:19:03.734, no `Timed out
waiting for session to start`. The timer still stayed at 0:00,00 and nothing was sent, because the recorder started too
late for this hold, not because it failed: Telegram's asset writer was made at 21:19:06.04 (`FigProcessStateMonitor`
lines, then the encoder's `AppleProResHW_CheckPlatform` at 21:19:06.76), the finger left at 21:19:06.69, and the
encoder took the 33 frames of that last second in one go (`encoder: session 4 closed after 0.1 s ... frames in 33,
coded 34 (keyframes 3) ... errors 0`). Telegram drops a recording that short. The frames' times were right (the first
front frame `emitting video buffer 77559.1795` for a frame read at 21:19:01.233; the guest's clock was 77559.903 at
21:19:01.944), and the microphone ran the whole time (`microphone stopped: 6.2 s ... 1216 periods sent, 0 lost`).

Where the 6.9 s from the finger to the recorder went:

| From | To | Seconds | What |
|---|---|---|---|
| 21:18:59.11 | 21:19:00.01 | 0.9 | Telegram, to `startRunning` |
| 21:19:00.01 | 21:19:00.54 | 0.5 | cameracaptured builds the graph, to the streams' Start |
| 21:19:00.54 | 21:19:01.23 | 0.7 | the HAL opens the front camera, to its first frame |
| 21:19:01.23 | 21:19:03.71 | 2.5 | the first frames pass the graph's nodes; the session is live when the back (dark) preview's first frame is out (`Preview Scaler: 111298000 ... emitting video buffer` 21:19:03.707; the front's preview had its own at 21:19:02.220) |
| 21:19:03.73 | 21:19:06.04 | 2.3 | Telegram, to its asset writer; cameracaptured's deferred start for the session's photo output ran inside it (`WillRunDeferredStart` 21:19:04.269, `setupProcessorControllersAndMemoryResources ... took 1441.56ms`, `DidRunDeferredStart` 21:19:05.737). Whether Telegram waited for that is a guess: its own log is not in the system log |

In a session of one camera `DidStartRunning` comes 0.23 s after the Starts and does not wait for frames (zm189); a
multi-camera session waits for every preview's first frame. Two costs in that 2.5 s were ours:

- The back chain's first black frame was given only with the front's first frame, 0.7 s after the Start, and its
  handler held the hub 0.29 s (21:19:01.250 to 21:19:01.541). **camera-lens66:** a dark stream's first black frame is
  given at once, from a queue of its own (`dark_prime`), so the back chain's first-frame work runs while the HAL opens
  the front camera.
- The dark stream got 51 frames of 2112x1512 in 5.7 s through the back chain (its stabilizer and two scalers) while
  the front camera's stream got 16.7 a second and its data output 12 (`Summary: Total frames 95, fps 16.69`,
  `Video Data Remote Queue Sink ... Total frames 69, fps 12.12`). **camera-lens66:** each of the first 4 black frames,
  then one in 15 (2 a second at 30 fps; `OCF_DARK_FIRST`, `OCF_DARK_EVERY`).

How much of the 2.5 s these two give back is not known before a boot (a guess: 0.7 to 1 s); the rest of the start
(the graph's first-frame work in cameracaptured, the photo output's deferred start, Telegram's own 2.3 s) is not in
the plug-in. Tests: `dark_streams` (16928 checks, 0 failed), `host.sh` on Linux and on the Mac (95 device checks).
Built as `out/camera-lens66` (CDHash `a1af9ace...`), addon `out/addon-tg3/kernel.kc.gpuaddon`. Not booted.

To check on the phone: `oneios-tool phone addon out/addon-tg3/kernel.kc.gpuaddon --cdhashes
out/addon-tg3/kernel.kc.gpuaddon.cdhashes`, switch, and hold the camera button 15 s (or slide up to lock it) before
any shorter hold: the timer should count from about 7 s after the finger and the round video be sent; `xnuhost.log`
`encoder: session N: H.264 400x400` then closes after several seconds, not 0.1 s. Then compare the time from
`-[AVCaptureSession startRunning]` to `posting AVCaptureSessionDidStartRunningNotification` with tg2's 3.72 s, and
the front's `Summary: Total frames ..., fps` with tg2's 16.7.

### tg1: a multi-camera session (Telegram's video message): the camera that does not run gives black frames (2026-12-12, camera-lens65; host-tested; booted tg2, above)

**The fault (tg1, `out/session-logs/tg1` and `tg1b`, 2026-12-12 20:47 UTC).** Telegram's round video message recorded
nothing: the timer stayed at 0:00,00 and no message was sent. Its recorder builds an `AVCaptureMultiCamSession` when
`+[AVCaptureMultiCamSession isMultiCamSupported]` is true (AVGestalt's per-process table for the model V54AP: true,
and not ours to change inside an app), with the back and the front camera in one session
(`FigCaptureSessionConfiguration ... multiCam: 1`, inputs `[Back Camera]` and `[Front Camera]`, each with a video data
output and a preview layer). The phone runs one camera at a time, so the second Start took the camera from the first:

```
20:47:49.293 stream Back Camera: the graph starts the stream (format 16)
20:47:49.293 stream Front Ultra Wide Camera: the graph starts the stream (format 25)
20:47:49.293 stream Back Camera: stopped (0 frames, 0 pictures given, 0 in-use skips): the camera is closed
```

The back stream gave no frame while its graph went on streaming it. cameracaptured never posted
`ConfigurationDidBecomeLive` or `DidStartRunning` for that configuration (in zm189's Instagram session they come
0.23 s after the source nodes start), and the client waited: `-[AVCaptureSession _buildAndRunGraph:skipWait:]: Timed
out waiting for session to start` at 20:47:57.455, 9 s after `startRunning`. Telegram's camera queue was inside
`startRunning` for the whole hold (finger down about 20:47:47.1, up about 20:47:53.8), so its `startRecording` and
`stopRecording` ran back to back after it: xnuhost's `encoder: session 4: H.264 400x400 ... fps=0`, then `closed after
0.0 s ... frames in 1, coded 0`. The microphone (`virtio-snd: microphone capture ended ... 1708 periods to the
guest`), the encoder session and the front camera's frames (first at 20:47:49.947) were all fine. That the back
chain's missing frames are what held the configuration back is an inference from these lines (the one
`becomingLiveForInput` of the front's sink at 20:47:50.483, the second only during the stop), not shown directly.

**The fix (`OneiOSCaptureDevice.c`, `ocf_dark_keeps`, `ocf_dark_takes`, `ocf_dark_due`).** A Start of the other camera
while a member of the hub is streamed by its graph (not given back: a flip's old stream is given back first) is a
multi-camera session's. The front keeps or takes the phone's one camera, whichever Start comes first; the other
camera's streams become *dark streams*: off the hub's members, no camera, no controls to the HAL, and the hub gives
their streaming outputs (not StillImage) a black picture at the running camera's frame times, with the frame metadata
of a real one: each of the first 30, then one in three (camera-lens66: the first 4, then one in 15, and the first at
once; "tg2" above). The session's configuration becomes
live and `startRunning` returns.

- A dark stream ends with its graph's Stop, or when it is given back (no black frames to a graph that reads it no
  more; `resume` is set, so the next graph opens it without a Start, as for a stream another camera's Start closed).
- A dark stream still streamed 0.3 s after the camera is free (the running camera's last stream stopped, or all of
  them given back) gets the camera (`dark_promote`); so does one whose own camera runs again.
- An app's flip inside such a session (Telegram's dual mode switches which data output it records) shows black for
  the back camera: the phone still runs one camera. Two cameras at once need more than one open camera in
  `drivers/camera`, xnuhost's device and the helper: done 2026-12-12 for the S25 Ultra's row ("Two cameras at once"
  above, not booted); elsewhere and as its fallback this section stands.
- A Start of the back camera that comes while the front's stream is neither stopped nor given back now waits (dark)
  until the front's stream ends, where it took the camera at once before. The Camera app's and Instagram's flips give
  the old stream back first (zm189) and are not changed.
- Rollback: `oneios-camera-multicam-dark=0` (the camera started last takes the camera, the other gets no frame).

Lines (lasting, each once per event): `multi-camera sessions: the phone runs one camera, the front when both are
asked; ...`, `stream Back Camera: its graph still streams it while Front Ultra Wide Camera takes the phone's one
camera (a multi-camera session): a dark stream, black frames at that camera's times (1 dark)`, `Back Camera
PrimaryScaler: the first black picture given (1920x1080 '420v'; a multi-camera session, the phone's camera runs the
front)`, `stream Back Camera: stopped (a dark stream: N black frames given)`, `stream ...: a multi-camera session's
dark stream gets the phone's camera`. The second of them would have named tg1's fault at once.

Tests: `dark_streams` in `tests/test_formats.c` (which stream keeps the camera, when a member counts as streamed, the
black frames' rate); `bash userland/camera/tests/host.sh` passes on Linux (16954 checks) and on the Mac with macOS's
CMCapture (95 device checks, one camera: the two-camera lifecycle itself is not exercised by a host test). Built on
the Mac as `out/camera-lens65` (H9ISP.mediacapture CDHash `4eb96b0a...`), addon `out/addon-tg2/kernel.kc.gpuaddon`
(zm189's addon with this plug-in). Not booted.

To check on the phone: `oneios-tool phone addon out/addon-tg2/kernel.kc.gpuaddon --cdhashes
out/addon-tg2/kernel.kc.gpuaddon.cdhashes`, switch, open a Telegram chat, tap the microphone button once so it shows
the camera, hold it 6 s and let go. Expected in iOS's log: the `a dark stream` and `first black picture` lines,
cameracaptured's `ConfigurationDidBecomeLive` and `DidStartRunning` within about a second of the Starts, no `Timed out
waiting for session to start` from Telegram; in `xnuhost.log` an `encoder: session N: H.264 400x400` that closes after
about the hold's length with `coded` frames above 0; on the screen the timer counts and the round video is sent.

### zm188: Instagram's Story camera and the ultra-wide; each back lens's own field of view (2026-12-12, camera-lens64; host-tested; booted zm189)

Booted zm189 (2026-12-12 21:06-21:08): in Instagram's Story camera a pinch out (`phone inject pinch 50 45 40 10`) gave `group Back Triple Camera: the master is Back Ultra Wide Camera` and a wider picture; pinches in gave `master is Back Telephoto Camera` at 6.6x and 11.07x; the front camera and the flip back worked; no crash, nothing captured. The iOS Camera still switched .5x, 1x, 2x and 4x (`master is Back Telephoto Camera` at 4.30x).

zm188 (`out/session-logs/zm188/ioslog.txt`, Instagram pid 436, 19:45:46-19:50 UTC) ran Instagram's Story camera on
the rear, the front and back, and the tester saw no lens or zoom control. What iOS's log shows Instagram opened:

- **The device is the Back Triple Camera**, the one with the ultra-wide: `-[AVCaptureSession addInput:] ...
  <AVCaptureDeviceInput: ... [Back Triple Camera]>`, preset `AVCaptureSessionPreset1280x720`, format `'vide'/'420f'
  1280x 720, { 2- 30 fps}, ... fov:78.000, ... max zoom:135.00 (upscales @3.00), system zoom range:1.0-24.0, ...
  supports multicam`; frames through an `AVCaptureVideoDataOutput` (Instagram draws its own preview).
- **It starts at the wide, as on an iPhone:** the plug-in's `lens: Back Camera's ZoomFactor 1.544 at iOS's zoom 1.775`
  (19:49:15): Instagram set the virtual device's zoom to the wide's switch-over (V54's client base zooms 1, 2, 8 for
  the ultra-wide, the wide and the telephoto: `synchronizedStreamsClientBaseZoomFactorsByPortType`; 1.7754 in the
  group's units). At that open the graph first ran the ultra-wide (`group Back Triple Camera: the master is Back Ultra
  Wide Camera`, then `the master is Back Camera` 0.7 s later), so the ultra-wide is in the device and reachable by zoom.
- **No zoom was ever asked below 1x:** no `lens: iOS zoom` line in that window (no pinch was made). Instagram's Story
  camera shows no lens button on an iPhone either as far as we know (a guess: its 0.5x is the pinch out); Instagram's
  binary is not here to check.

What was wrong in our layer: every stream format said the wide's `VideoFieldOfView` 78 degrees (`format`), so the
back ultra-wide's and the telephoto's `AVCaptureDeviceFormat.videoFieldOfView` did too (AVFCapture 24B156:
`-[AVCaptureDeviceFormat videoFieldOfView]` is `FigCaptureSourceVideoFormat`'s `fieldOfView`, the stream format's
`kFigSupportedFormat_VideoFieldOfView` with its crop; CMCapture adds nothing for a lens). An app that sizes a lens
choice or its effects by the field of view saw an ultra-wide no wider than the wide. **Fix:** each back lens's stream
says its own field (`lens_fov`, `ocf_lens_fov_deg`): 2 atan(tan(39 degrees) / the lens's focal length over the
wide's), the base zooms of the plist (`lens_of_wide`): the ultra-wide 110.2, the telephoto 21.3. The wide, the front
and the virtual devices (they resolve against the Back Camera stream: `Resolving formats for Back Triple Camera, using
25 stream formats`) keep 78. `oneios-camera-lens-fov=0`: 78 for every stream, as before. The stream format line now
ends with its field: `stream Back Ultra Wide Camera: 26 stream formats ... (all); field of view 110.2 degrees`.

Tests: `ocf_lens_fov_deg` in `tests/test_formats.c` (16859 checks, 0 failed); `bash userland/camera/tests/host.sh`
passes. Built on the Mac as `out/camera-lens64` (H9ISP.mediacapture CDHash `7f7fd4fa...`), addon
`out/addon-zm189/kernel.kc.gpuaddon` (zm186's addon with this plug-in). Not booted.

To try the ultra-wide in Instagram: in the Story camera, pinch out (two fingers together) on the preview;
`oneios-tool phone inject pinch 50 50 40 10` pinches from 40% to 10% of the width apart at the screen's middle. The
iOS log should show `lens: iOS zoom` below 1.775 and `group Back Triple Camera: the master is Back Ultra Wide Camera`;
a pinch in (`inject pinch 50 50 10 60`) to the telephoto's zoom (8 in the client's units, an iPhone's 4x)
gives `the master is Back Telephoto Camera` when the stream selector takes it (light and focus distance allowing).

### zm184: the region engaged, the viewfinder stayed black and the front movie regressed (2026-12-12, camera-lens63; host-tested; booted zm186: front movie IMG_0333 clean, the viewfinder drawn with rt 0069)

zm184 (lens62, `out/session-logs/zm184/`) engaged lens61's region: `stream Front Ultra Wide Camera: an output
2112x1320 in buffers of 2112x2112: filled at its own size from the buffer's origin, ValidBufferRect 0,0 2112x1320`.

- **The viewfinder was still black.** The cause is past the plug-in: only in front video mode, backboardd logged 1461
  times `native-metal: texture over surface refused: ycbcr texture over a surface: no texture of RGB104202PPACKED is
  made on this device`. The display makes no texture over the front preview's 10-bit packed surface (the HDR10 `x420`
  of the 1920x1920 front video format, camera-lens60). That is a GPU runtime gap (`userland/metal`), not the fill.
- **The front movie regressed:** IMG_0327.MOV has a green band over its left quarter and the scene shifted. The
  A guess: the movie's stabilizer still takes its crop from the square's middle, which with only the 2112x1320 at the
  origin filled reaches into unfilled rows.
  lens60/lens61's front movies (IMG_0319, zm182; the region not engaged) were good.
- **Fix:** the region is off by default (`ocf_output_fill`): every output's buffer is filled whole and said valid, the
  front video exactly as in camera-lens60. `oneios-camera-output-region=1` turns it on. lens62's kept configured size
  (`cfg_w`, `cfg_h`) stays; it is read only by the region, so off it changes nothing.

Tests: `ocf_output_fill` in `tests/test_formats.c` (16855 checks, 0 failed); `bash userland/camera/tests/host.sh`
EXIT=0. Not booted.

The phone should show, at the first configured output: `output: every buffer filled whole
(oneios-camera-output-region off, the default)`, and no `filled at its own size` line; the front movie as IMG_0319
(no green band). The front viewfinder stays black until native-metal makes the `RGB104202PPACKED` texture.

### zm183: lens61's region never engaged: the graph's second configuration has no size (2026-12-12, camera-lens62; host-tested, not booted)

zm183 (lens61): the front video's viewfinder was still black, the movie fine (IMG_0323 1920x1080).

- **Why lens61 never engaged:** its load line came, but no `an output WxH in buffers of ...` line. The graph sets each
  output's `VideoOutputConfigurations` twice:
  - first with its size, pixel format and CropRect (`config: ... PrimaryScaler: 2112x1320 'x420', CropRect 0,468
    2496x1560`),
  - then at once again with its `BufferPool` and no size (`config: ... PrimaryScaler: 0x0 '-', CropRect none`, and
    `stream: an output's configuration without a CropRect: config = { BufferPool = ...`).

  The second replaced the first, so the fill read no Width/Height when it ran. That is also why every window line says
  `CropRect 0,0 0x0`: the windows have been the frame trimmed to the buffer's aspect, on the back too.
- **Fix:** each output keeps the size of the last configuration that had one (`cfg_w`, `cfg_h`). A configuration
  without a size keeps it, and a cleared one drops it. The region (`ocf_output_region`) is taken from it.
- **Kept as it is:** the window still ignores the CropRect, as before. Applying it now would change every lens's
  framing, which is tuned on the frame trimmed to the aspect.
- **Not ruled out:** if the viewfinder stays black with the region line present, the cause is past the plug-in's fill
  (the 10-bit preview to the display).

The phone should show, in front video: `stream Front Ultra Wide Camera: an output 2112x1320 in buffers of 2112x2112:
filled at its own size from the buffer's origin, ValidBufferRect 0,0 2112x1320`, and a live viewfinder.

### zm182: the front video's viewfinder was black (2026-12-12, camera-lens61; host-tested, not booted)

zm182 (lens60, `out/session-logs/zm182/`) recorded the front movie: IMG_0319 is HEVC 1920x1080 with 313 frames and
a real picture. Front photo, the flip back, rear video and rear photo also worked. But in front video mode the
viewfinder stayed black the whole time (shots `out/shots/zm182/a1`-`a3`). Frames did reach iOS: 1244 pictures given,
`x420` textures made for them.

- **What the graph asked for:**
  - `config: Front Ultra Wide Camera PrimaryScaler: 2112x1320 'x420', CropRect 0,468 2496x1560`, in the pool
    `FrontSuperWide_PrimaryScaler_BufferPool` of 2112x2112 buffers.
  - With a dynamic aspect ratio (the front's square Center Stage formats), CMCapture makes the output's pool square at
    its largest side and configures the output oblong inside it.
- **What the plug-in did:** it filled the whole 2112x2112 square with a square window of the frame, and said 0,0
  2112x2112 as the buffer's `ValidBufferRect`. The movie's stabilizer took its 1920x1080 from the middle of that and
  had a picture. The preview, which follows the configured 2112x1320, was black.
- **Why the back is not affected:** its buffers are the configured size (`the preview 2152x1540 for buffers of
  2152x1540`).
- **Fix** (`ocf_output_region`, in the frame fill of `OneiOSCaptureDevice.c`):
  - An oblong output in a square buffer is filled at its configured size from the buffer's origin. Its window is the
    CropRect trimmed to that size, and its `ValidBufferRect` is 0,0 at that size.
  - Square outputs and buffers of the configured size are as before.
  - Boot argument `oneios-camera-output-region=0` fills the whole buffer again (the rollback).
- **A guess:** that the picture belongs at the buffer's origin and not in its middle. The `ValidBufferRect` says where
  it is either way.

Tests: `ocf_output_region` in `tests/test_formats.c` (16849 checks, 0 failed); `bash userland/camera/tests/host.sh`
EXIT=0; the Mac's device test. Not booted.

The phone should show:
- At load: `output: an oblong output in a square buffer ... filled at its configured size ...`.
- In front video: `stream Front Ultra Wide Camera: an output 2112x1320 in buffers of 2112x2112: filled at its own size
  from the buffer's origin, ValidBufferRect 0,0 2112x1320`, and a live viewfinder.
- The movie still 1920x1080 with a picture.

### zm181: the front movie's formats were dropped before they were made (2026-12-12, camera-lens60; host-tested, not booted)

zm181 (lens59, `out/session-logs/zm181/`) fixed the flip back to the rear: IMG_0317 is HEVC 1920x1080 with 305
frames. 60 fps with Auto FPS off also works: IMG_0318 is 60/1. The front movie still had no video track (IMG_0316),
with the same `Attempting to configure a mode with out a preset or device format!` and
`StartSession failed for 4032 x 3024`. lens59's crop lines named only 1280x1280 formats.

- **What the Camera app asks for** (24B156 cache):
  - `cam_supportsFrontFacingFormatForVideoConfiguration:...` asks for 1920x1920 for 1080p with the square format
    (Center Stage), 1080x1920 or 1920x1080 without it, and 1280x1280 for configuration 6. It also asks for 30 fps.
  - Its `cam_supportsFrameRate:width:height:colorSpace:...` adds two more checks:
    - The pixel format must match the colour space: `420v` for 0 and 1, `x420` for 2 (HLG, the `Auto_HDR10` the app
      asked for), `x422` for 3 and 4.
    - The format's `supportedColorSpaces` must list that colour space. For `x420` that is HLG.
  - So the HDR10 front movie needs a 1920x1920 `x420` format. In V54 that is only `1080p30-10Bit`, the variant of
    `1080p30` on `Video-FES-30`.
- **Why it was not there:**
  - `csu_createSourceFormatDictFromDeviceFormat` checks every device format against the stream format it resolves to
    (`FigCaptureSourceBackingsProvider.m:7879`). The format's Width and Height must fit that stream format's
    `CropWidthForFES`/`CropHeightForFES`; without a crop, its FES output; without that, its sensor.
  - The front's `Video-FES-30`, `Video-16x10-FES-30` and `Video-10x16-FES-30` all resolve to the stream format made
    from the portrait one, with a 1560x2496 crop. So every front format wider than 1560 was dropped: `1080p30` and its
    10-bit variant (1920x1920), and `1080p30-16x9` (1920x1080).
  - The UHD formats were dropped the same way: `UHD30`'s 3840x3840 on `Video-10x16-30`'s 2880x4608 crop.
  - zm181 logged this as eight `csu_validateDeviceFormatAgainstStreamFormat(...)` asserts for Front Ultra Wide Camera
    and seven for Front Camera, at the backings' build (14:45:36.27-36.30). lens59's square crop ran in the format
    wrapper after that, too late. Only the 1280x1280 ones it logged had passed.
- **Fix:**
  - A stream format whose FES output is square and whose crop is oblong now says its FES output as its crop
    (`ocf_fes_crop_opens`, `format()`). The crop's shape stays in `PostGDCCropWidth`/`Height`.
  - The format wrapper gives each source format that crop back as its FES crop (`restore_crop`, said as `crop: a WxH
    format's FES crop ... given back as ...`). It then turns it to a landscape output's orientation or squares it for a
    square output, as lens58 and lens59 did.
  - Same rollback switch: `oneios-camera-crop-turn=0`. The opening is also skipped with `oneios-camera-postgdc=fes`.
  - The wrapper now logs eight crop lines of each kind, not four.

Tests: `ocf_fes_crop_opens` in `tests/test_formats.c` (16842 checks, 0 failed); `bash userland/camera/tests/host.sh`
EXIT=0; the Mac's device test. Not booted.

The phone should show:
- At the backings' build: no `csu_validateDeviceFormatAgainstStreamFormat` asserts for the Front cameras. The
  `pixelFormatIsSupported` ones (the back's ProRes RAW `btp2`, and the front's 8) are not this change's.
- `crop: a 1920x1920 format's FES crop 2496x2496 (its stream format's, opened) given back as 1560x2496`, and
  `crop: a square 1920x1920 format's 1560x2496 crop made square 2496x2496`.
- At the swipe to front video: no `with out a preset` line, and a 1920x1920 `x420` active format. An xnuhost encoder
  session at 1920x1080 or 1080x1920 should get frames, and the MOV should have a video track.

### zm179: the front movie with no picture and the flip back to the rear that never reopened it (2026-12-12, camera-lens59; host-tested, not booted)

zm179 (2026-12-12, `out/session-logs/zm179/`; guest log in UTC, one hour behind the taps in `out/rec/zm179.taps.txt`)
took two front photographs, a front movie and a flip back to the rear.

- **The front movie had no video track (IMG_0314.MOV: AAC and metadata only).**
  - At the swipe to video (14:21:49.53) the Camera app asked for `Video/FrontSuperWide(Auto_HDR10_AutoFPS,...)` and
    logged `Attempting to configure a mode with out a preset or device format!`. It set no format, so the front stayed
    on the photo mode's 24MP format: `stream Front Ultra Wide Camera: format 0`, `PrimaryScaler: 4032x3024 '420f'`.
  - At the shutter, CMCapture's compression session started at 4032x3024 and failed:
    `ParavirtualizedVideoEncoder_StartSession: ... StartSession failed for 4032 x 3024 with error -12904`, then
    `VTVideoEncoderSelection ... err=-12908` once per frame. The host's `session 5: HEVC 640x480 ... closed after 0.0 s`
    is the thumbnail's session, not the movie's. No 1920x1080 session was opened.
  - Every front movie since zm104 logged the same "without a preset or device format" line. The ones that recorded
    (zm111-zm127) came from a flip in video mode, where the front's default format was already a video one (format 3,
    8-bit `420v`).
  - The lookup is CameraUI's `-[CAMCaptureEngineDevice videoDeviceFormatForGraphConfiguration:...]`. With a
    dynamic aspect ratio (the front) it goes through `_deviceFormatForDynamicAspectRatioWithGraphConfiguration:` to
    `-[AVCaptureDevice cam_frontFacingFormatForVideoConfiguration:...useSquareFormat:requireVideoBinned:]`. That
    function wants a format of exactly 1920x1920 for 1080p with the square format, or 1080x1920 / 1920x1080 without
    it. The format must also be of the asked pixel format (`x420` for HDR10), list the colour space and allow 30 fps
    (read from the 24B156 cache).
  - V54's `Charleston-v1-Camera.plist` has those square formats: `1080p30` (1920x1920, its `1080p30-10Bit` variant
    `x420`), `UHD30`, `720p30` and the binned ones. They are all on stream format `Video-FES-30` (FES 2496x2496, no crop)
    with `DynamicAspectRatioSupported`.
  - The plug-in resolves `Video-FES-30` to the stream format made from the portrait `Video-10x16-FES-30` (crop 1560x2496,
    sensor crop 3060x4896), because CMCapture's resolver does not compare the crop. So a 1920x1920 output had a crop
    1560 wide. `ocf_crop_turns` (zm107) turns only oblong outputs.
  - **Fix:** the format wrapper (`OneiOSCamera.c`, `square_crop`, `ocf_crop_squares`) makes a square output's crop
    pairs square to their long side: FES and post-GDC 2496x2496 inside the FES output, sensor 4896x4896. That is the
    plist's own `Video-FES-30`. Rollback is the same switch, `oneios-camera-crop-turn=0`.
  - Whether this crop is what kept the 1920x1920 format from the Camera app's lookup is a guess: the lookup itself
    compares only size, pixel format, colour space and rate. The proof lines below settle it.
- **The flip back to the rear froze on the front's last frame (no rear movie, timer 00:00:00).**
  - At the flip to the front (14:21:14.87) CMCapture gave the three back streams back while they streamed, without a
    Stop. The plug-in kept them open for the next graph (zm31's rule).
  - 60 ms later the front's Start took the phone's one camera: `stream_begin` stopped the back streams
    (`stream Back Camera: stopped (484 frames ...)`) without telling their graph.
  - At the flip back (14:22:24.42) the back streams were asked for again and their source nodes "started", but
    BWFigCaptureStream still thought they streamed, so no Start came. `device_request_streams` kept only a stream that
    was still running, so camera 0 was never opened. xnuhost shows no `camera 0` after the front's open.
  - **Fix:** a stream given back and then closed by another camera's Start is marked `resume`. When it is asked for
    again, the next graph's output properties (`VideoOutputConfigurations` and `VideoOutputHandlers`, or
    `VideoOutputsEnabled`) open the camera again as a Start would (`stream_begin(o, true)`).
  - A real Stop clears the mark, and so does a Start or the 3 s give-back expiry. No switch: it is the missing half of
    zm31's keep-open rule.
- Not this change's: the rear 60 fps (zm180), which the Fable helper is diagnosing. In zm179 the rear 60 movie had
  no frames only because camera 0 was never reopened.

Tests: `tests/test_formats.c` (`ocf_crop_squares`: square outputs on the portrait and landscape crops, and the
sensor's, made square; oblong outputs, square crops and a long side past the FES output left). Formats 16835 checks,
0 failed; `bash userland/camera/tests/host.sh` EXIT=0. The Mac's device test builds `OneiOSCamera.c` and
`OneiOSCaptureDevice.c`. Not booted.

The phone should show:
- At load: `crop: a landscape format sharing a portrait stream format gets its crops turned, a square one its crops
  made square (... wrapped)`, then up to four `crop: a square 1920x1920 format's 1560x2496 crop made square
  2496x2496 ...`.
- At the swipe to front video: no `Attempting to configure a mode with out a preset or device format!`. Instead, a
  `_setActiveFormat:` of the Front Ultra Wide Camera to a 1920x1920 `x420` format, `stream Front Ultra Wide Camera:
  format N` other than 0, and a PrimaryScaler that is not 4032x3024.
- At the shutter: no `StartSession failed for 4032 x 3024`, an xnuhost `encoder: session N: HEVC 1920x1080` (or
  1080x1920) coding frames, and a MOV with a video track.
- At the flip back to the rear: `stream Back Camera: asked for again after another camera's start closed it while given
  back`, then `stream Back Camera: the new graph set ...: the camera another camera's start closed is opened again`,
  `the graph starts the stream`, and xnuhost's `camera 0 (wide) ... at 30-30 fps` with the hub's 10 s lines.

### zm176: the -6.4% frame was the HAL's ultra-wide at 0.93x shown whole, the frame before the cut (2026-12-12, camera-lens58; host-tested, not booted)

zm176 booted lens57. The ramp was smooth, but the single -6.4% frame was still there at every 0.5x -> 1x (movie
10.24, 20.94, 31.64 and 42.37 s), and the cut's matched scale was unchanged (x1.065-1.073).

**Lined up with the trace** (`lens switch to Back Camera, its frames ...`, each frame with its sensor time):
- The wide master's frames show the HAL's ultra-wide cropped to 1.00x: `own 0.60x` and `own 0.60x`.
- Before its cut to the wide, the HAL zooms its ultra-wide itself: `225 ms ... own 0.65x`, `254 ms ... own 0.78x`,
  `280 ms ... own 0.93x`. Then `317 ms ... cam 5 ... own 1.00x` is the wide, which is the cut.
- The movie's frame 299 is the `own 0.93x` frame, and its frames 300-302 are the cut's dissolve.
- The windows: the 0.65x and 0.78x frames were cropped to 1.00x (`1242x888`, `1488x1064`), but the 0.93x frame was
  taken whole (`1920x1374 at 0,32`). `ocf_lens_place` takes a picture within `OCF_LENS_PLACE_SLACK` (10%) of the
  lens's field for the lens's own field, which was meant for the HAL's ultra-wide at 0.60x against the iPhone's
  0.563x (so no black).
- For a picture wider than the lens, that slack skips a crop. The 0.93x frame was shown 7% wider than the frames on
  either side: one frame -6.4%.
- The cut's match then compared the wide's first frame with that frame: x1.065-1.073. The window had no room to grow
  (already the whole frame), and the dissolve laid that 7%-wider frame over the new one, giving the double picture of
  frames 299-301.

camera-lens57's reading (the step at the master's change) was wrong: the master's change comes at the trace's 0 ms,
the step at its 280 ms. lens57's placement stays, with its switch. It ends the ultra-wide's ramp at its true field:
the zm176 ramp's measured total is about 4% shorter than zm175's, as it predicts.

**Fix:** `ocf_lens_place_exact` crops a picture wider than the lens to the lens's field always, even within the slack.
Only a narrower one is still taken whole within it (no black).
- With the lens hold (the S25 Ultra's row), in photo mode as well; photo's 0.5x -> 1x passes the same HAL frames.
- Rollback: `oneios-camera-exact-crop=0`.

Host test `test_lens_place_exact` checks zm176's frames 0.60, 0.65, 0.78, 0.93 and 1.00x: each is shown at 1.00x,
with no step.

**Proof for the next boot:**
- In the trace, the `own 0.93x` frame is followed by a PrimaryScaler window narrower than the whole frame (about
  1786 wide).
- In the movie, no step at the frame before the cut.
- The cut's matched scale near x1.00, and the dissolve without a doubled picture (only the lenses' parallax).

### zm175: the one -6.4% frame at each 0.5x -> 1x was the ultra-wide at the HAL's limit taken as its whole field (2026-12-12, camera-lens57; host-tested, not booted)

zm175 booted lens56. The movie's frame intervals were 33.3 ms (p95 33.3), and each 0.5x -> 1x ramp was a smooth ease
with no step of 9.5% or more. One step was left, the same at every 0.5x -> 1x: a single frame 6.4% wider (-6.4%,
-6.4%, -6.2%, -6.4%), 0.6 s after the ramp starts.
- **When:** it falls on the master's change to the wide (`group Back Triple Camera: the master is Back Camera` at
  13:29:05.572, 24.489, 33.222 and 41.946), about 0.3 s before the HAL's cut. It is not the cut's match nor its
  dissolve: those come with the cut.
- **Cause:** the iPhone's ultra-wide is 0.563x of the wide (base zooms 1 and 1.7754), and the HAL's ultra-wide gives
  0.60x at most (`own 0.60x`).
  - A frame at the HAL's lower limit is placed as the lens's whole field (`ocf_zoom_field`'s TARGET, so 0.5x shows
    no black): `Back Ultra Wide Camera's frames: the HAL's picture (0.56x of the wide) whole`.
  - At 1x iOS crops the ultra-wide's frames by 1.7754, which showed the 0.60x picture as 1.065x of the wide.
  - The wide's first frames after the master's change (the same picture cropped 1.67) showed the true 1.00x: 6.4%
    wider in one frame.
  - The same mismatch is the cut's matched scale of x1.05-1.07 in zm174 and zm175.
- **Fix:** `ocf_limit_place` places the ultra-wide master's picture smaller by the ratio R = 0.60 / 0.563, spread over
  iOS's crop: R^F with F = log Z / log 1.7754. That is 1 at 0.5x (whole, as before) and R at the hand-over (the true
  field, the black border inside iOS's crop).
  - Every step of iOS's ramp is shown 11% smaller (in log), with no step at the master's change and never black
    (R^F <= Z).
  - In video mode only (`ios_video_now`), with the lens hold. Rollback: `oneios-camera-limit-place=0`.

Host test `test_limit_place` replays iOS's ramp 1 -> 1.7754 over 40 frames. What is shown goes 0.60 -> 1.00 with no
step back, no black and no step larger than iOS's own; before, it went to 1.065 against the wide's 1.00.

**Proof for the next boot:**
- No single-frame step at the master's change in the movie.
- The cut's matched scale near x1.00 rather than x1.05-1.07 on the 0.5x -> 1x cuts.

**Corrected by zm176 (camera-lens58):** the -6.4% frame was not at the master's change but at the HAL's 0.93x frame
just before the cut, shown whole. This placement stays, since it ends the ramp at the ultra-wide's true field.

### zm174: the 0.5x -> 1x jump was in iOS's ramp, the frames' times uneven; given at the sensor's pace (2026-12-12, camera-lens56; host-tested, not booted)

zm174 booted lens55. All 8 cuts were matched (shifts under 1.1%, scale x1.03-1.07, correlation 0.96-0.98) and
dissolved (4-6 frames over 189-224 ms). The movie (IMG_0302) still jumped once at three of the four 0.5x -> 1x
zooms: frame 341 +12.5%, 1082 +12.1%, 1496 +13.4%.

Lined up with the taps (the movie's zoom outs at 4.0, 18.3, 33.4 and 44.7 s start 0.1-0.4 s before the taps' times
less the movie's start), these frames are two or three frames into iOS's own ramp. The master's change comes about
1.1 s later and the HAL's cut about 1.4 s later. So the jump is not the cut. During the ramp nothing of ours moves:
the ultra-wide master's frames are the HAL's whole picture, and no PrimaryScaler window or zoom line is said between
the tap and the master's change. iOS crops them.

What steps unevenly is the frames' times. Each ramp's steps follow the time since the frame before:
- `340: 20 ms 3.7%`, `341: 40 ms 12.5%`
- `1081: 48 ms 4.9%`, `1082: 47 ms 12.1%`
- `1496: 50 ms 13.4%`

Over the whole movie, 223 of 1690 frame intervals are outside 26-40 ms; the sensor's own are a steady 33.3 ms.
- **Cause:** the time a frame was given to iOS with (its PTS, `oca_header`'s `.time`) was when the guest's driver
  read it, not when the sensor made it. iOS's zoom model advances by the PTS
  (`updateZoomModelForNextFrameWithPTS:captureID:`), so a frame read late took a double step of the ramp.
  camera-lens52's "per frame, not per time" was one sample of zm171; this is 4 ramps.
- **Fix:** `sensor_pts_pace` makes each stream frame's time earlier by its read's lag past the least one seen
  (`ocf_sensor_pts_lag`: LO the least of read time minus sensor time, rising 20 us a frame to follow the clocks; a new
  start at a gap of 500 ms, the sensor's time going back, or a lag over 150 ms). The times then keep the sensor's
  33.3 ms, never later than the read; the movie's frames are even too.
  - Not applied to the cover's copies (they follow the kept frame's paced time) nor to photographs.
  - Where the lens hold is on (the S25 Ultra's row). Rollback: `oneios-camera-sensor-pts=0`.
  - Line every 10 s: `hub (camera N): the frames' times at the sensor's pace: the largest lag L ms, N new starts`.
- **Also:** zm174's 10-bit dissolve took 13.4 ms a frame (its weight worked out for every sample). It now lays the
  middle columns at the row's weight, as the 8-bit one does.

**The ghosting in the tester's screenshots (t4, t6, t8):** the dissolve itself. It starts at the HAL's cut, about
1.4 s after a 1x tap, which is when they were taken. The match aligns the scene as a whole, so near objects (the lamp,
the table's edge) show both lenses' parallax for its 200 ms. It is not held past its end: each `the cut's dissolve`
line ends after 189-224 ms.

**Before (zm174, lens55):** ramp steps 3.7 / 12.5, 4.9 / 12.1, 13.4 / 8.8% beside 20-50 ms frame intervals.

**Proof for the next boot:**
- The movie's frame intervals at 33.3 ms (none outside 26-40 ms but at a new start).
- The ramp's steps even (none over about 9%).
- The 10 s line's largest lag 5-20 ms with 0-1 new starts.

Host tests: `test_sensor_pts` replays zm174-like read delays and checks the times keep 33.3 ms within the drift,
never later than the read, and start again on a gap, a step back, or a lag too long.

### zm172: video's 0.5x -> 1x cut neither matched nor dissolved, its preview 10-bit (2026-12-12, camera-lens55; host-tested, not booted)

The owner, after zm172's video: 1x -> 0.5x is good enough now, but 0.5x -> 1x still has "a very noticeable jump". The
field-of-view measure gave only +8% steps, so the frames themselves were looked at.

IMG_0298's first 0.5x -> 1x (movie frames 605-645, contact sheet with ffmpeg) shows:
- iOS's ramp, frames 605-623: smooth, as in the trace.
- The master change, ultra wide to wide (frame 624, the log's 12:32:47.773): one step, 6% wider and shifted. It was
  seen in this cut only; the other cuts (IMG_0298 at 52.6 s, IMG_0299 at 39.2 s) show none.
- The HAL's cut from the ultra wide to the wide (frames 632-633, 12:32:48.095): frame 632 is 5.5% wider and shifted,
  then 633 is 7.9% tighter, with the wide's sharpness and colour, and its mean luma 55.7 -> 59.4 (decaying to 54 over
  12 frames as the blend's gain eases). That is a hard cut in one frame.

Photo mode's 0.5x -> 1x is seamless because of the cut's match (camera-lens37/43: the new camera's picture shifted
and scaled to the last frame before the cut) and its cross-dissolve (camera-lens43-45). In video neither ran. No
`lens: the cut from the HAL's camera` or `the cut's dissolve` line appears in zm171 or zm172, while every photo session
from zm160 to zm170 has 6-10 of them. Both are made in the hub's 8-bit branch (`420f`, `420v`). Video mode's
PrimaryScaler buffers are 10-bit `x420` (`the first picture given (2152x1540 'x420' ...)`), which took the 10-bit
scaler's branch, where only the tone blend was made.

The fix (camera-lens55): the 10-bit 4:2:0 branch (`x420`, `xf20`) now runs the same match and dissolve.
- The match reads the luma's high bytes (`ocf_luma_thumb16`, the same thumbnail as the 8-bit one's) and remakes the
  frame with the shift and scale it found.
- The kept frame is the 16-bit planes' high bytes (`ocf_high_bytes`, the same NV12 buffers and windows), laid over the
  new 16-bit samples by `ocf_dissolve_feather16` (the same feather and alpha, the samples' low six bits zero).
- The cost while a zoom or switch is under way: one gather of the high bytes a frame (about 5 MB at 2152x1540) in
  place of the 8-bit branch's copy.
- 4:2:2 previews are left as they were.
- Rollback: `oneios-camera-cut-align=0`, `oneios-camera-cut-dissolve=0` (as in photo mode). The lens hold's row only
  (the S25 Ultra).

Host tests: `test_cut_10bit` checks the 16-bit thumbnail against the 8-bit one of the same picture, the high bytes,
and the 16-bit dissolve against the 8-bit one's weights (within one 8-bit level, low bits zero).

**Before (zm172, lens53):** the HAL's cut is a one-frame step, -5.5% then +7.9% with the movie's luma +3.7, and the
trace has no match or dissolve line.

**Proof lines for the next video boot:**
- At each 0.5x -> 1x: `lens: the cut from the HAL's camera 2 to 5: matched (... its scale x...)` and `lens: the cut's
  dissolve: N frames over T ms ...`.
- In the movie: no single-frame step at the cut, the old frame fading out over about 6 frames.

**Not fixed here:** the master change's 6% step (seen in one of three cuts), and the luma's +3.7 at the cut. The
dissolve covers 70% of the latter at the cut; the rest is the tone blend's start.

### zm172: the switches to 8x traced, a flapping master's frames each placed for their own lens (2026-12-12, camera-lens54; host-tested, not booted)

zm172 (camera-lens53) recorded two movies (IMG_0298, IMG_0299) and the screen (zm172a). The switches to 8x jumped:
- 2x -> 8x: +47%, +28%, +12%, +23%, +17%.
- 0.5x -> 8x: +222%, +183%, -183%, +123%, the worst.

Lined up with the log, the screen's steps on the 2x -> 8x (zm172a frames 2006-2024, about 200 ms after the frames are
placed) match the telephoto's first PrimaryScaler windows one for one: 888, 606, 480 and 446 pixels wide, then
growing again as the HAL zooms its wide to 2.90x. The screen steps are 1.468, 1.276 and 1.114; the window ratios are
1.465, 1.263 and 1.076. The HAL's picture was the wide's whole field throughout. What moved the screen was where the
frames were placed.

Two causes are fixed here:
- **A switch's own frames were never traced.** In every switch to 8x since zm171, a crossing of the HAL's camera range
  (`lens_zoom_sent`, about 750 ms after the master changed) started a new trace and a new switch window. The report
  then held only the frames after the HAL's change (`lens switch to Back Telephoto Camera, the HAL's camera at 4.30x`,
  all `1.00`), and the frames that jumped were gone.
  - Now that crossing is not measured as a switch while a master switch's window is still open.
  - A master change within 300 ms of a trace's start (`LENS_TRACE_KEEP_NS`) keeps the trace. zm172's 0.5x -> 8x went
    Back, Telephoto, Back, Telephoto in 103 ms.
  - Each traced frame now also says the lens it was placed for and its stream's ZoomFactor, for example
    `(T isp 1.09, 4.30x, crop ...)`. In video mode that ZoomFactor is iOS's ISP zoom of the stream.
- **A flapping master's frame took the other lens's window.** On the 0.5x -> 8x, the master went back to the wide
  28 ms after the telephoto. The wide's frame then took the telephoto's window to the pixel (`578x414 at 670,512`, at
  the wide's ZoomFactor 2.85). iOS crops the wide's frames by that ZoomFactor, so the screen went 2.83 times in and
  out again (+183%, -183%). The cause: `lens_hold_k` placed each HAL frame once (by its sequence) and gave the same
  window to whichever master stream asked. Now a frame is placed again for each master stream.

These changes are inside `lens_hold_k` and the lens trace, so they apply only where the lens hold is on (the S25
Ultra's row). The placement change is a bug fix and has no switch. The trace adds no lines, only words to the
existing ones.

**Still open, for the next boot's trace (not guessed here):**
- The first telephoto frames' fast zoom in (2x -> 8x: +47%, +28%). iOS's zoom ramp followed frame by frame (`own`) is
  the suspect, as are the crops the frames were placed for (S, K, P or G in the trace).
- The 0.5x -> 8x's first step (+222%: the window 1864 to 578 in one frame).
- The 8x -> 1x and 8x -> 0.5x runs of -9% to -40% (no trace of them was said either).

The telephoto change and the Fable helper's ISP-zoom mapping may change these. The proof lines are
`lens switch to Back Telephoto Camera: ... its frames 1/N: ... (T isp ..., ...)` with the master switch's first
frames, and no `the HAL's camera at` switch report within a second of a master change.

### zm170: video mode's 1x was the wide at 1.54x (2026-12-12, camera-lens51v; host-tested, not booted)

The owner: "are you sure the 1x isn't cropped? it looks very zoomed in" (video mode). It was, 1.54 times.

**Measured** (zm170: the screen recordings `out/rec/zm170b` photo and `out/rec/zm170c` video, the movie
`out/photos/zm170/IMG_0294.MOV`, the 12 MP photograph `IMG_0293.HEIC`; the phone did not move between them):

| | Of the wide's field, long x short side | An object on the screen against photo 1x |
|---|---|---|
| Photo 1x, preview and photograph (the HAL's 1920x1440 whole) | 1.00 x 1.00 | 1 |
| Video 1x as zm170 ran: the movie and the preview | 0.60 x 0.45 (the chain: 0.579 x 0.435) | 2.2-2.3 times larger |
| Video 1x, iOS's own cut alone (the fix) | 0.892 x 0.669 | 1.49 times larger |
| A 16:9 cut of the wide with no stabilization | 1.00 x 0.75 | 1.33 times larger |

- Four distances between the same things, in the movie's frame 60 and the photograph: the movie has 0.75-0.82 of the
  photograph's pixels across them (0.79), so its 1080 across are 1367 of the photograph's 3024 (0.45) and its 1920 are
  2430 of 4032 (0.60). On the screen recordings (both 393 wide) the same things are 2.17-2.35 times larger in video.
- The chain, link by link: the HAL's wide at **1.54x** (`lens: zoom 1.54x of the wide (Back Camera 1.54, ZoomFactor)`,
  the frames' `own 1.54x`); the scaler's window 1920x1374 of the 1920x1440 frame into the 2152x1540 buffer (the
  buffer's shape, no CropRect: all of the width, 0.954 of the height, in rows iOS does not use); iOS's stabilizer
  (`StabilizationMedium`, the movie connection's standard VIS: `CAMUserPreferenceVideoStabilizationMode = 0` is the
  user's setting, not "off") takes 1920x1080 of the 2152x1540, 0.892 x 0.701. 1 / 1.54 x 0.892 = 0.579 and
  0.954 x 0.701 / 1.54 = 0.435.
- Not the cause: the HAL's stream is the same 1920x1440 in both modes (`hub: 10 s: 301 frames of 1920x1440`; the
  bridge asks no video size and no crop), the scaler crops nothing iOS shows, and the format's own field is the whole
  sensor's (`fov:78.000` over 4224, against photo's 75.4 over 4032).

**The cause.** In video mode CMCapture sets the group's primary stream's `ZoomFactor` every frame, and it is not a crop
of the lens. Read in CMCapture 24B156 (`out/research/video-zoom-ios.md` has the chain):
- `-[BWMultiStreamCameraSourceNode _serviceZoomForPTS:synchronizedStreamsCaptureID:]` takes the handler's zoom Z of the
  frame, in the group's units (the ultra-wide's field 1, the wide's 1x 1.7754 here), and calls
  `-[BWFigVideoCaptureDevice setISPZoomFactor:totalZoomFactor:]` with max(1, Z / (1 + r)), r the larger of
  `fudgedBaseZoomFactorForAspectRatio: / baseZoomFactor - 1` and `_overscanReservedInISPZoom` (the overscan iOS keeps
  for itself). `_setNewISPZoomFactorOnStream` sets that number as the stream's `ZoomFactor`, without dividing by the
  lens's base. Photo mode (over-capture) sets 1.
- zm169 and zm170: 1.54 at the wide's 1x, so 1 + r = 1.7754 / 1.54 = 1.153 (which of the two r is, is not read: a
  guess, the stabilization's); 1.52 and 1.53 in a zoom out's first frames; 2.30 on the way to 8x.
- What the ISP did iOS reads from each frame: `_ispAppliedZoomFactorFromSampleBufferMetadataDictionary:...` is the
  stream's `baseZoomFactor` times the frame's metadata `ZoomFactor`, the base alone without one. Our frames say none,
  so iOS takes each frame for the lens's own field and crops all of its zoom itself (the `crop` of the switch lines).
- The plug-in sent the number to the HAL as "1.54x of the wide" (`stream_set_property`, and `oneios_camera_ios_zoom`
  for a zoom under the next camera's). So video's 1x was 1.54 times too tight, and so was every zoom above it up to the
  lens guard's 2.90x (2x would have been the HAL at 2.90x under iOS's crop of 2.1).

**zm171 (camera-lens51) agrees.** Video's 2x and 8x looked "very heavily zoomed" to the tester: at the 2x button the
wide's ZoomFactor (3.73 / 1.153 = 3.23) took the HAL to its 3x camera (`lens switch to Back Camera, the HAL's camera at
3.02x`, 12:18:01 and 12:19:06) under iOS's crop of 2.1. And camera-lens51's wide first did not get its 1x: the next
frame's ZoomFactor sent 1.5x again (`the wide first: 0.56x of the wide asked 122 ms after the 1x (not shown in time; the
frame's own zoom 1.54x)`, three times).

**It was the twitch at rest too.** After each return to the wide the HAL crept from 1.00x to 1.54x on its own, in the
second after the switch, with nothing asked of the screen: zm170c 20.46-20.74 s, 0.8 s after the 0.5x -> 1x, steps of
+3.3, +9.6, +3.3, +9.6, +3.3% (the trace's `366 ms own 0.87x; 406 ms own 1.02x; 898 ms own 1.54x`); zm169b 19.40-19.67 s,
+3.3, +8.8, +13.9, +3.9, +10.7, +3.7%. Outside the switches and that creep, zm170c has no step at rest at 1x (0-12 s) or
at 8x (23.9-27.3 s).

**The fix.** A stream of a group asks the HAL for its lens's own field whatever `ZoomFactor` CMCapture sets, as photo
mode's 1.00 does: the buffer holds the lens's field, the frames say no `ZoomFactor` (the same to iOS as saying 1), and
iOS crops by its zoom. The number is kept and read back.
- `ocf_group_lens_zoom` (`oneios_camera_formats.c`), used by `stream_lens_zoom` (`OneiOSCaptureDevice.c`) at the four
  sends that took `s->zoom` (`ZoomFactor`, `iOS zoom` under the next camera, `start`, `master`) and in `crop_zoom`.
- On where the lens hold is on (the S25 Ultra's row), elsewhere with `oneios-camera-group-zoom=1`.
  `oneios-camera-group-zoom=0`: sent as a crop (camera-lens51's). A lens outside a group is as before.
- camera-lens51's wide first (`oneios-camera-wide-first`) has nothing left to do from 1x (the HAL is at 1.00x already);
  it still acts from a zoom between 1x and the next camera, where the HAL is at 1.00x too, so never. It is left in.
- Lines: once `lens: a group's stream ZoomFactor (iOS's ISP zoom in video mode ...) is not sent to the HAL`; at most
  one a second in video mode `lens: Back Camera's ZoomFactor 1.540 at iOS's zoom 1.775 (its zoom over 1.153: iOS's ISP
  zoom, the group's units; the lens's base 1.7754): the HAL is asked 1.00x of the lens's own field, iOS crops the frame
  by its zoom` (the lasting record of 1 + r). The `PrimaryScaler: window` lines are no longer held to one a second in
  video mode (they were, by the ZoomFactor over 1).
- Host test `test_group_zoom` (`tests/test_formats.c`): iOS's rule gives 1.54 at the wide's 1x; a group's stream asks
  1, the rollback and a lens alone the number; the scaler's window as the boot's; the movie's field 0.579 x 0.435 at
  1.54x (measured 0.60 x 0.45) and 0.892 x 0.669 now. `tests/host.sh` 16809 checks, `tests/host-mac.sh` 95, built as
  `out/camera-lens53` (with camera-lens52; `out/camera-lens51v` was this change alone on the same base). Not booted.
- **Booted, zm172 (camera-lens53):** the line once, `the HAL is asked 1.00x of the lens's own field` 15 times, `Back
  Camera's frames: the HAL's picture (1.00x of the wide) whole`. Measured on the 1x photograph `IMG_0297.HEIC` and the
  movie `IMG_0298.MOV` at 2 s (the phone not moved; five distances between the same things): the movie has 0.526 of
  the photograph's pixels across them (0.52-0.53), so its 1080 across are 2053 of the photograph's 3024 (0.68; 0.669
  predicted, 0.45 before) and its 1920 are 3650 of 4032 (0.905; 0.892 predicted). On the screen a thing is 1.47 times
  its size in photo mode (1.49 predicted, 2.2-2.3 before; the tester's eye said about 1.3): 1.33 of it is the 16:9
  shape, 1.11 iOS's stabilizer.
- Proof on the phone, video mode at 1x: the two lines above; `lens: Back Camera's frames: the HAL's picture (1.00x of
  the wide) whole`; no `lens: zoom 1.5Nx of the wide (Back Camera 1.5N, ZoomFactor)`; the switch frames' `own 1.00x`
  at the wide; no `the wide first:` line. A screen recording and a movie at 1x beside a photograph: the movie's 1080
  across 0.67 of the photograph's short side (zm170: 0.45), things on the screen 1.49 times photo's size (2.25), and no
  steps in the second after a return to 1x.
- Left, the owner's to decide: (a) iOS's standard stabilization still cuts 1920 of 2152 (11%), and it has no gyro data
  from us (`ISPMotionData` is a stand-in), so it steadies nothing; a format without VIS would give the whole width.
  (b) The movie's 1920 across are 1713 of the HAL's 1920x1440 frame (2152 from 1920, then 1920 of it): a HAL stream
  of 2304 or more across in video mode would make it 1:1. (c) Above 1x iOS means the ISP to zoom (Z / 1.153) and to
  say so in the frames; the HAL doing it, each frame's `ZoomFactor` metadata saying how much, would give a sharper 2x
  movie than iOS's crop of 1920x1440, but changes what iOS crops in every switch. Not done.
- Not this change's (the switch helper's): the 8x -> 4x part of a zoom out steps unevenly in zm170c (27.41-27.67 s:
  -9.6, -6.6, -6.8, -9.6, -3.3, -6.8, -3.3, -2.4, -3.3%) with the HAL's picture steady (`own 2.90x`) and no camera
  change: the windows 1258-1294 are the glide and ease re-timing iOS's ramp against a crop that is only predicted in
  video mode (`crop 1.20, placed for 1.22 P`; `crop 1.18, placed for 1.13 G`), so each frame's error of 2-4% is on the
  screen. A guess at its source: the prediction counts frames of 33 ms where the frames came 24-45 ms apart.

### Video mode's frames take the zoom iOS applied: its delay learned in video (2026-12-12, camera-lens52; host-tested, not booted)

From `out/research/video-zoom-ios.md` (section 1.3, read in CMCapture 24B156). In video mode (over-capture off) iOS
makes the plain `updateZoomModelForNextFrameWithPTS:captureID:` call. Then, on a master frame, it calls
`-[BWZoomCommandHandler updateAppliedZoomFactorForDelayedISPAppliedZoomFactor:]`. That is the same BWZoomDelayBuffer
as photo mode's, and its `didApplyZoomFactor:` delegate call comes inside it. So frame n is cropped by the model zoom of
frame n - D in video too. camera-lens50 and 51 took each video frame as cropped by its own model zoom. That is why
zm170's 2x -> 8x was guessed for all 31 frames, a frame or more off iOS's crop.

- The fix: `updateAppliedZoomFactorForDelayedISPAppliedZoomFactor:` is wrapped too (`OneiOSCamera.c`,
  `hook_applied_isp`; void, one float). The plain call's frame waits for it on the same thread. It then goes to the
  plug-in as a delayed call with the zoom applied (`didApplyZoomFactor:`'s), so D is learned in video as in photo, by
  the zoom and the way (camera-lens46/47), and the switch's crops come from iOS's delay and the handler's prediction.
  A frame whose master call does not come is handed on as a plain one at the next plain call. Video mode is told by
  the plain calls themselves (`ios_video_now`: one in the last 200 ms), which the wide first (camera-lens51) now uses.
- Lines: `lens: iOS's zoom ramp followed: ... video's applied-zoom call wrapped ...` and `lens: video mode's frames take
  the zoom iOS applied ...` once. In a video switch, `iOS crops each frame by the zoom it computed N frames before`, and
  the switch lines' `from iOS's delay` and `predicted` in place of `guessed`.
- On where the lens hold is on. `oneios-camera-video-applied=0`: camera-lens51's behaviour.
- Not this change's: zm170's wide frame of 22.029 was placed for its stream's ZoomFactor of 2.30 (the HAL's 1.54x picture
  cropped 1.49). iOS reads the ISP zoom it applied from each frame's `ZoomFactor` metadata, which our frames do not
  carry, so iOS takes it as 1 and crops the whole ramp on top (research 5c, a guess: the +118.6% then -63.9%). The
  frames' `ZoomFactor` metadata and the ZoomFactor-to-HAL mapping are a separate change (the 1x video level). This one
  assumes the frames will carry the ISP zoom applied.

### zm170: video mode's switches, the 8x guess, the wide first and every frame traced (2026-12-12, camera-lens51; host-tested, not booted)

zm170 ran lens50. Its photographs saved (4 of 4), and `iOS's frame calls give no applied zoom (video mode)` was said
once. The video switches still jumped, in the movie (`out/rec/zm170-movie`, `screen-frames --movie`) and on the screen
(`out/rec/zm170c`).

- 1x -> 0.5x: 28 predicted, 5 guessed (lens50's fix held), but the screen stood at about 1.5x for the ultra-wide's
  238 ms start. In video mode the HAL's wide sits at iOS's video zoom (1.52x of the wide at iOS's 1x), and the zoom out
  to 0.60 was sent at once, so the wide stayed at 1.54x until the ultra-wide came. The hold then eased 1.44x -> 0.60x at
  9% a frame (11 frames; the movie's -15.5%, then six of -9% to -10%). Photo mode's wide sits at 1.0x, a 1.67 times
  ease. Fix, the wide first: in video mode a zoom out below 1x from above it asks the HAL for 1.0 first, and the zoom
  asked once a frame shows 1.03x or wider, or after 100 ms (`lens_wide_first_due`, the hub's). Lines: `lens: zoom 1.00x
  of the wide (...); the wide first (video mode): 0.60x asked once the HAL's wide shows 1x`, then `lens: the wide
  first: 0.60x of the wide asked N ms after the 1x (the wide showed it; ...)`. The hold-ended line gives the
  ultra-wide's arrival (`hold ended after N ms: the HAL's wider picture came`). Check that against zm170's 238 ms in an
  A/B: the ultra-wide may start up to 100 ms later. `oneios-camera-wide-first=0`: sent at once (camera-lens50).
- 2x -> 8x: `0 predicted, 31 guessed`. The handler's prediction was 0 ("not ramping") at every frame of the button's
  ramp. The frame was then placed for the last said zoom, a frame behind iOS's ramp. Fix
  (`ocf_ios_zoom_predicted_video`): in video mode a prediction of 0 keeps the last steps carried on
  (`ocf_ios_ramp_extrapolate`). Host test `test_video_guess`: over a ramp of 1.25 a frame the last said is 20% behind,
  the carried steps exact. `oneios-camera-video-guess=0`: the last said (camera-lens50). Whether this is all of the
  8x back-step is not known. The trace of that switch said 1 of its 31 frames, all "as asked", while the movie stepped
  +48.6%, +118.6%, -63.9%, +33.9%, +9.9%, +26.9%, +11.2%. Our windows were 1358, 970, 726, 696, 688 (the HAL's 1.54x
  picture placed for 4.30x), then 1024, 1294, 1356 as the HAL's own zoom went to 2.90x. If that frame's pixels were
  still the 1.54x picture, the 688 -> 1024 frame matches the movie's -63.9% step back. That would mean the HAL's result
  zoom leads its pixels in video mode. This is a guess, not settled: the movie and the logs have no shared clock.
- The trace, a lasting tool: where the lens hold is on, every traced frame of a switch is said (48 at most, 3 a line),
  each with `@S`, its picture's sensor time in ms. That is the host's capture timestamp, of the clock family of `phone
  screen-record`'s present times give or take the suspended time. So the next boot's switch lines up with a screen
  recording frame by frame. `oneios-camera-trace-all=0`: the changed frames only (camera-lens23 to 50).
- Proof on the phone, an A/B of `oneios-camera-wide-first=0`:
  - The video 1x -> 0.5x should show the wide-first lines and a hold whose `own` zoom falls from 1.54x to 1.0x before
    `cam 2`.
  - The movie's and the screen's steps should stay under about 8%.
  - The 8x switch's lines should read `N guessed` with every frame said.
  - The steps of `screen-frames` should line up with the `@S` times.

### zm169: video mode's lens switches placed from a stale photo-mode guess (2026-12-12, camera-lens50; host-tested, not booted)

The owner saw the lens switches jump in video mode, on the screen and in the recorded movie alike.

- The movie read frame by frame (`oneios-tool screen-frames --movie out/photos/zm169/IMG_0289.MOV out/rec/zm169-movie`,
  new): the same steps as the screen recording (`out/rec/zm169b`). At the 1x -> 0.5x the field of view steps -16.6%,
  -11.6%, -10.3%, -10.7%, -10.1% in five frames (frames 246-252, 8.47-8.67 s). At the 2x -> 8x it steps +48.6% and
  +93.5%, then -23.9% back (frames 542-544, 18.30-18.37 s). So the hold, dissolve and glide reach the movie too: one
  PrimaryScaler output (2152x1540 in video mode) feeds both the preview and the movie, and a misplaced frame is in both.
  The fudge table is the same in video mode: relearned there, 193 knots, as in photo mode.
- The cause: in video mode iOS calls `-[BWZoomCommandHandler updateZoomModelForNextFrameWithPTS:captureID:]` alone (no
  applied zoom, no BWZoomDelayBuffer), so each frame is cropped by its model's own zoom. camera-lens33 to 49 kept
  "delayed" from the first `...AndAppliedZoomFactor...` call on. zm169 opened in photo mode, so in video mode
  `ocf_ios_zoom_guess_map` took the delayed path. That path guesses from the last steps and never asks the handler's
  prediction. Every video switch logged `0 predicted, 31 guessed` (11:24:47.89, :55.26, :58.75, 11:25:01.60). The photo
  mode switches of the same boot logged 21 and 23 predicted. In the 1x -> 0.5x, 6 frames were placed for a crop 3-7%
  off iOS's, the cover rule then fought the glide (black 95-98%), and the screen stepped +13%, -7%, -7% and +15% within
  a zoom out.
- The fix: each call kind is stamped with its time (`ocf_ios_delayed_now`). The frames count as delayed while
  AndApplied calls come, and stop counting so once plain calls alone have come for 200 ms
  (`OCF_IOS_DELAYED_GONE_NS`). In video mode the crops past the last said are then asked of the handler's prediction,
  as photo mode's guarded ones are. Line at each change: `lens: iOS's frame calls give no applied zoom (video mode):
  ...` and `... give the zoom applied (photo mode) ...`. On where the lens hold is on (the S25 Ultra's row), elsewhere
  with `oneios-camera-video-predict=1`. `oneios-camera-video-predict=0` gives camera-lens49's behaviour.
- Host test `test_video_predict` (`tests/test_formats.c`) checks the call kinds by time. It also runs a 1x -> 0.5x
  model ramp with a stale photo-mode model, frame by frame. The delayed path is never asked and puts 3 frames over 2%
  off (the worst 11%). The video path asks the handler for all 18 frames, all of them exact. That test takes the
  handler's prediction as its model carried on; this is not checked on the phone.
- Proof on the phone: in video mode the switch lines should read `N predicted` with few or none `guessed`, the
  `lens: iOS's frame calls give no applied zoom (video mode)` line once at the mode change, and `screen-frames` (screen
  and `--movie`) should show no step over 8% in a switch.
- Not fixed here, still to look at on that boot: the 8x telephoto's windows jitter by +-2% frame to frame in video mode
  (11:24:57.2-11:25:01.1). iOS's video ZoomFactor of 1.54 on the wide leaves the glide little room past the cut.

### zm169: the photographs NRF gave up, the EV- frame levelled (2026-12-12, camera-lens50; host-tested, not booted)

zm168 (4 photographs) and zm169 (1) saved none: Camera's `didFinishProcessingPhoto` said AVFoundation -11800 / OSStatus
-12780 (`out/session-logs/zm169/ioslog.txt`, the shutter at 11:25:31Z). The chain, 3.6 ms after the EV- frame's
`registerImages`: `FusionRemixStage signalled err=-73367 at <>:1924`, `DenoiseFusePipelineV4.m:1725`,
`UBProcessorV4.m:4298` and `:1785` (-73461), `BWPhotonicEngineNode.m:9141` (-12780). The kept photographs (zm162,
zm164) went on to `selectNRFFusionReferenceFrame` instead. The `FigCaptureMetadataUtilities` asserts before
(`originalWidth`, `aspectRatioEnforcedFullRect`) are in zm164 too: they are not it.

Not the lens work: zm164 and zm169 ran the same runtime, kernel, `kernel.kc` and Metal plug-in (`out/addon-zm164`,
`out/addon-zm169`: only `H9ISP.mediacapture` differs, lens45 `873ebb75` against lens48 `8a922f91`), and lens46-49
changed only the streaming frames' placement (`lens_hold_k` and the guess, `!still`), not a still, its window
(`StillImage: window 4080x3060 ... zoom 1.00` in both) or its metadata.

What NRF checks (NRFV4, `-[FusionRemixStage selectNRFFusionReferenceFrame:ev0Bands:evmProperties:...]`, its
`signalled ... 0x784`): the photograph is given up when more than 8% of the rows (a count over the height from
`detectFlicker:ev0Bands:evmProperties:ev0Properties:height:`) differ between the EV- frame and the EV0 ones and
`getGrayGhostResultSync` scores at the plist's `grayGhostingCutoff`. The rows are compared at the brightness the
frames' metadata say: `_getRelativeBrightness`, the exposure time x gain ratio (x the f-number's squared), its square
root for a gamma-2 frame, so 2 at -2 EV (zm169: 29994 us ISO 2920 against 10000 us ISO 2185, 4.0). The HAL's EV-
frame is darker than that, by a curve that is not a gamma of 2, and by how much goes with the scene: the EV0 / EV- mean
Y was 2.16-2.31 in every kept photograph (zm162 67/31, 68/32, 70/32; zm164 67/29, 67/30) and 2.32-2.45 in every lost
one (zm168 76/31, 77/32, 78/32; zm169 79/34): a brighter scene (EV0 mean Y 76-79, not 67-70). The LTM gain does not
enter it (zm164's first photograph had x1.00 and was kept).

camera-lens50: the EV- still is levelled to the EV0 ones at the bias's brightness (`ocf_evm_level`): a luma gain
(above black; the chroma about its middle the same) of (EV0 mean Y / its own) / 2^(-bias / 2000), within 1/2 and 2,
made with the scaling (the scaler's tone, no second pass), its LTM gain then from the levelled mean (the bias's 4). On
with the lens hold (the S25 Ultra's row) or `oneios-camera-evm-level=1`, off with `oneios-camera-evm-level=0`.

- Line: `stream Back Camera: the photograph's EV- frame N: levelled x1.162 (EV0 / its mean Y 2.32, 2.00 asked at -2000
  milli-EV); its LTM tables x4.00 (...)` at each photograph, and once `photo: the EV- frame levelled ...`.
- Test (`tests/test_formats.c` `still_evm_level`): the still path as the phone runs it (`ocf_nv12_mean` of the two
  stills, `ocf_evm_level`, `ocf_evm_tone_gain` of the levelled mean, the EV- still scaled into an `xf20` buffer with
  the level as the tone) at the boots' ratios 2.23-2.45: every row's mean Y within 1.1% of the EV0 row's over 2 (as the
  HAL gave it 10-18% darker), the chroma's spread the same, the LTM gain 4.00.
- Proof on the phone: photographs saved (`didFinishProcessingPhoto ... error=(null)`, a new HEIC in DCIM), no
  `FusionRemixStage signalled`, `selectNRFFusionReferenceFrame` after the EV- frame, and the `levelled x` line. Not
  booted.

### zm167: iOS's model zooms unfudged exactly, the glide's cut timed from the send (2026-12-12, camera-lens49; host-tested, not booted)

zm167 booted camera-lens48 (`out/session-logs/zm167`, the recording `out/rec/zm167a` with `frames-analysis.tsv`, the
taps `out/rec/zm167.taps.txt`). The fudge was learned: `193 knots, the 1st time): 1.022 -> 1.017 to 15.657 -> 15.641`.

**What changed since zm166:**
- 0.5x -> 1x: no black.
- 1x -> 0.5x at 3.5 s and 10.3 s: nearly clean.
- Two 1x -> 0.5x still had one inward frame of +8.5%: frame 892 at 17.1 s and frame 2139 at 40.6 s (zm166: +11-12%).
- 10.3 s: black at 0.97 of the width (frames 488-491).
- 1x -> 4x at 23.7 s: black at 0.95 for one camera frame (frames 1239-1244), then a 2.2 times step (1247).
- 8x -> 1x at 30.5 s (not 0.5x: the wide's crop ends at 1.00): steps of -14.6%, -13.2%, -21.9%, -44.8%, -51.6%.

**The fudge is continuous, not a jump.** The learned line gives the first range's start and the last's end:
1.022 -> 1.017 is [1, 2] -> [1, 1.7754] (1 + 0.022 x 0.7754), and 15.657 -> 15.641 is [8, 16] -> [7.634, 16]. So the
ranges are [1, 2], [2, 8] and [8, 16], end to end, and "zm166" was wrong that zooms under 2 are not fudged.
camera-lens48 learned the table from the handler, so it placed with the right function anyway.

**Cause 1: iOS's model zooms unfudged by one ratio.** The handler gives each frame's model zoom fudged
(`updateZoomModelForNextFrameWithPTS:captureID:`'s return) and its prediction fudged. Since camera-lens24 the plug-in
divided both by the ratio of the last applied zoom to its unfudged one. That ratio is not constant:
F(Z) / Z is 0.888 at 2, 0.932 at 4 and 0.963 at 1.2. In a zoom out with iOS's delay of 2, each model zoom was divided
by the ratio of a zoom 2 frames older, so it came out 1.6-3% off. Two things followed:
- **Crops placed 2-4% off.** The crops placed from iOS's delay (`K`) were off by that much: the 8x -> 1x trace says
  `placed for 6.10 K` where iOS cropped 6.23, then 4.51/4.67, 3.36/3.48, 2.56/2.61, 1.74/1.79, all under it. The
  1x -> 0.5x placed above it: `1.55 K` where 1.51, `1.35 K` where 1.30, with black at 0.96-0.98.
- **The delay matched a frame off.** Model zooms that far off match the applied zoom (`ocf_ios_delay_match`: within
  1.5% and twice as near as any other) to the wrong frame, or to none.

The +8.5% frame at 17.1 s came 3 frames into the hold. From there to the cut, the screen stood 7.4%, 5.5% and 4.2%
tighter than iOS's crop. That is one frame of iOS's ramp (9%, then 5%, then 4% a frame) placed ahead: the delay a
frame short. This is likely the wrong match. It is a guess, because the switch trace did not say those frames (each
was within 10% of the last one said).

**The fix:** `ocf_ios_unfudge`. With the fudge learned, the model's zooms and the handler's prediction are unfudged
by the table (`ocf_ios_fudge_remove`), not by a ratio. `ocf_ios_fudge_remove` now looks for the segment that holds the
zoom exactly before trying one within 1/1000, so a continuous fudge is inverted exactly. This is part of the fudge:
`oneios-camera-ios-fudge=0` turns it off too.

**Cause 2: the glide's cut timed from iOS's first step.** The 8x -> 1x's HAL picture is the wide at 2.90x until the
HAL gives its 1.00x picture, 233 ms after the zoom was sent. The glide (camera-lens47) timed that cut from iOS's first
step, which came 94 ms after the send (iOS's delay of 2). It used the 238 ms that the 1x -> 0.5x cuts had taught. It
also kept a fixed pace from where it began, so iOS's slower first frames left the screen behind for good:
- the trace: 6.90x, 6.16x, 5.05x, 3.69x, then 2.44x, while iOS cropped 6.23, 4.67, 3.48, 2.61, 1.79;
- at the cut the screen was 1.375 times tighter than iOS, then took 34% and 20% a frame to catch up.

The HAL's cut comes about the same time after the send whatever the switch. zm167: 1x -> 0.5x 250, 223, 268 and
261 ms; 8x -> 1x 233 ms.

**The fix:** with `P->glide_send`, the cut is due `OCF_GLIDE_CUT_NS` (240 ms, then the mean of the last four, learned)
after the zoom that crosses to the HAL's other camera is sent (`lens_cover_send_ns`). The glide is never slower than
even steps from where the screen is to the edge by then. Switch `oneios-camera-glide-send=0`: camera-lens48's glide.

**A lasting trace fix:**
- The switch trace now also says each frame that steps over 5%.
- It compares the crop placed for with iOS's under 1 too: a zoom in's ramp under the lens's base, where the screen
  shows what was placed for. Before, the trace compared crops of at least 1, so it never said a zoom-in frame's
  `placed for`.

**Not fixed: the 1x -> 4x's first frames.** iOS's crop of the telephoto's first frame was 0.36 of its base (1.55x of
the wide), and the screen showed 1.03x. Its prediction from rest is bounded to iOS's last steps and 5% more
(camera-lens34), and iOS was at rest. The next frame, 18 ms later, was placed 2.4 times the wide where iOS cropped
1.8, and the cover-in floor (95% of what is asked) forced it there: black at 0.95, then the 2.2 times step. zm165 and
zm166 had the same first step (1.34-1.70). With the prediction now unfudged exactly and the trace saying the crops under
1, the next boot will show what that frame was placed for. Not changed yet.

**Replays** (`test_cut_lens49`):
- The fudge learned from the three ranges reproduces the boot's line (1.022 -> 1.017, 15.657 -> 15.641). Removing it
  is exact to 1e-5 at 1.022-15.657.
- iOS's chain over zm167's 1x -> 0.5x and 8x -> 1x with delay 2 (model fudged, applied both ways, the plug-in
  unfudging, matching and placing each frame):
  - over the ratio: 1x -> 0.5x has 5 frames placed over 2% off (the worst 3.8%) and 6 frames with the delay matched
    wrong, 6 with none matched. 8x -> 1x has 9 frames over 2% (the worst 4.6%: 6.10 where 6.23, 4.47 where 4.67, as
    the trace).
  - with the table: none over 2%, none wrong.
- zm167's 8x -> 1x: the glide from iOS's first step steps 1.514 at most (the trace's shape: 6.80, 5.98, 5.14, 3.75,
  2.48). From the send, the screen is iOS's crop until the edge, 2.64 at the cut, then iOS's. Its largest step is
  1.474, against iOS's own 1.458 (2.61 to 1.79). None back, no black, 1x at the end.
- zm165's 8x -> 0.5x and zm166's 1x -> 0.5x with the glide from the send: steps 1.141 and 1.090 (camera-lens48 1.143
  and 1.090), none back, no black.

**Lines:**
- Once: `lens: a glide's cut is due 240 ms (then as learned) after the zoom that takes the HAL to another camera is
  sent ...`.
- The hold's end line ends `glide: N cuts, T ms, C ms after the send`.
- The switch trace's frames: each step over 5% is said, and `placed for` appears under 1 too.

**What a boot should show:**
- The 1x -> 0.5x and 8x -> 1x traces: no `placed for ... K` 2-4% off, and the delay map's bands steady.
- No inward frame at a 1x -> 0.5x, and no black before its cut.
- The 8x -> 1x: the screen with iOS's crop to the cut, no step over iOS's own (about 1.46).
- The 1x -> 4x's first frames said with `placed for` (diagnosis of the not-fixed first step).

**Build:** `out/camera-lens49` (`H9ISP.mediacapture` sha256 530cac79f29ab5f5032cbe8a2ccf1368ab5d9a03ac6dafce21ab19f95f63087a,
CDHash 2c5a96cf3e48381d54ace01f1b167e85d176fe9a; `H9ISP.gpuaddon` 629b97103c0c3dd9...; `cdhashes.txt`
c22867861e3ad9e9...). Tests, all 0 failed: Linux reader 712, formats 16727, m2m 32; Mac device 95, JPEG lanes 46,
formats 16727. Not booted.

### zm166: iOS's fudge, a screen that moves only toward the target (2026-12-12, camera-lens48; host-tested, not booted)

zm166 booted camera-lens47 (`out/session-logs/zm166`, the recording `out/rec/zm166a` with `frames.tsv`, the log
`out/rec/zm166a.log`). camera-lens47's lines came, and its 8x -> 0.5x was clean.

**The faults:**
- At every 1x -> 0.5x, one frame 11-12% tighter right before the outward ramp (frames 531, 906, 2167). The first
  1x -> 0.5x also had 4 black frames (126-129).
- New black at 0.5x -> 1x: frames 361-370 and 727-734, the picture at 0.96-0.97 of the screen.
- Frame 1864 measured +467% then -434% (fit 0.35/0.33). This is not a zoom: it was at 2x with no lens switch, and a
  person's dark clothing filled the frame (a flat, blurred picture). `screen-frames` cannot match such a frame.

**Cause: iOS's fudge.** `BWZoomCommandHandler`'s model ramps an unfudged zoom (the wide at 1x is 2.0, as on an
iPhone). The crop the preview gets is that zoom fudged: `-[BWZoomCommandHandler _applyFudgeToZoomFactor:]` maps a zoom
inside one of its `BWZoomRange`s linearly from [lower, upper] onto [fudgedLower, fudgedUpper] and leaves other zooms as
they are (CMCapture 24B156; `-[BWZoomRange applyFudgeToZoomFactor:]`). With the S25 Ultra's lens bases (1, 1.7754,
7.63422) the range is [2, 8] -> [1.7754, 7.634]: the selector's 1.775 at 1x, 3.728 at 2x, 7.634 at 4x. Under 2,
nothing changes. (Corrected by zm167: the boot learned [1, 2] -> [1, 1.7754] too, the fudge continuous; the 12% step
below is not iOS's own then, and camera-lens48 placed with the learned table either way, "zm167".) camera-lens47 took
the model's zoom for the crop:
- At 1x, the wide's crop was taken as 2.00 / 1.7754 = 1.127, but iOS cropped 1.00. A 1x -> 0.5x's first ramp step
  (the model's 1.97-1.99, under 2, not fudged) is 1.11-1.12 of the wide. So iOS itself shows that frame 11-12% tighter
  than the 1x before it, and the plug-in, which believed it was already at 1.127, saw no step to correct. The
  recording agrees: frame 531 is 10.7% tighter than 522, and the 1x and 0.5x resting pictures differ by 1.754
  (measured twice, 522/600 and 410/300). The fudge gives 1.7754; the model alone would give 1.95.
- At 0.5x -> 1x, the way of the zoom (`ocf_ios_delay_way_of`) compared the selector's fudged target (1.775) with the
  model's unfudged zoom. From 1.78 on, a zoom in was taken for a zoom out and placed with a zoom out's delay of 2
  frames (camera-lens47's map, from the nearest band). Those frames were placed for an earlier, wider crop: `placed
  for 1.00 K` where iOS cropped 1.08, and `1.08 K` where it cropped 1.11. At the cut the new wide picture was shown
  too small, causing the black. The guess's extrapolation and floor stopped at 1.775 instead of 2.0 for the same
  reason.
- iOS overshoots too: a 0.5x -> 1x ramps to the model's 1.99 (1.12 of the wide), then its 2.0 crops 1.00.

**The fix (camera-lens48):**
- `ocf_ios_fudge` learns iOS's fudge from the handler's own `applyFudgeToZoomFactor:` (asked under its lock, about
  1,000 calls once per handler, again if a frame's check differs). The function is kept as knots, with a jump as two
  knots; the line `lens: iOS's fudge learned (N knots, ...): 2.000 -> 1.775 to 8.000 -> 7.634, ...` lists the ranges.
- `ios_zoom_for` unfudges the selector's target before the guess (`ocf_ios_fudge_remove`, the range's first: 1.775
  is 2.0), then fudges the guess (`ocf_ios_guess_fudge`: its zoom fudged, its bound the least fudge between the bound
  and the zoom). The switch trace's crops are fudged too, so a crop at 1x rest now reads 1.00, not 1.13.
- `ocf_master_place` with `P->no_back`: what is asked lies between what was shown and iOS's target, so the screen
  moves only toward the target, never back and never past it. Zooming out from the field's whole picture, the hold's
  3% overscan is no tighter than what was shown.
- On where the lens hold is on (the S25 Ultra's row). Switch `oneios-camera-ios-fudge=0`: camera-lens47.

**Replays** (`test_cut_lens48`):
- The fudge learned from CMCapture's ranges (float, as the handler's) is exact to 2e-5 at 0.6-40, including 1.99,
  1.9999, 2.0 and 8.0. The minimum over [1.9, 2.5] is 1.7754. `remove(1.775)` is 2.0, `remove(3.728)` is 4.0. The
  identity gives no knots, and a handler that answers nothing gives no fudge.
- zm166's third 1x -> 0.5x (the trace's zooms; the recording's steps for 70-169 ms; 202 ms a guess): camera-lens47's
  first step is 1.120 in (one frame back). camera-lens48's first step is 1.000, none back, no black, 0.5x at the end,
  and its largest step is 1.090.
- zm165's and zm163's 8x -> 0.5x with the crops fudged: none back, no black, largest steps 1.143 and 1.112.
- zm166's 0.5x -> 1x guess (a zoom out's map 2 then 1, the target 1.775): from the ramp's fourth frame on, 6 frames
  are placed more than 2% wide (the worst 8.5%). Unfudged, none are (the worst 0.3%).
- zm166's 0.5x -> 1x placed: camera-lens47 followed the overshoot and stepped back 12.1%. camera-lens48 has none
  back, no black, and 1.00 at the end.

**Lines:**
- Once: `lens: iOS's crop of each frame its model's zoom fudged ...` (or `oneios-camera-ios-fudge=0: ...`).
- `lens: iOS's zoom ramp followed: ... the prediction asked, the fudge asked`.
- `lens: iOS's fudge learned (...)`, once per handler (again only if it changed).

**What a boot should show:**
- The fudge learned: `2.000 -> 1.775 to 8.000 -> 7.634`, and maybe a range above 8.
- At each 1x -> 0.5x: no inward frame before the ramp. The screen stands at 1x for 3-4 frames, then only outward.
- At 0.5x -> 1x: no `placed for` a crop under iOS's mid-ramp, no black at the cut, no overshoot past 1x.
- The crops line at 1x rest: `crop 1.00`.

**Build:** `out/camera-lens48` (`H9ISP.mediacapture` sha256 d10bc1f80e9f59d50d0fc97f01004eff3887b0d3957cf65f6691b17ebe2bbb87,
CDHash 8a922f91937692d55cfa4d92925cd2537766de30; `H9ISP.gpuaddon` 010c0978d6e2a308...; `cdhashes.txt`
db92a6df3545e634...). Tests, all 0 failed: Linux reader 712, formats 16704, m2m 32; Mac device 95, JPEG lanes 46,
formats 16704. Not booted. The same commit has the Rust clippy fixes in `runtime/bridges/camera` (`convert.rs`: the
chroma pairs by `chunks_mut(2)`; `ring.rs`: `OFF_META & 7 == 0`; no behaviour change; `cargo clippy -p onecamera
--all-targets -D warnings`, host and `aarch64-linux-android`, and `cargo test -p onecamera` pass).

### zm165: iOS's delay by the zoom, the glide from afar (2026-12-12, camera-lens47; host-tested, not booted)

zm165 booted camera-lens46 (`out/session-logs/zm165`, the recording `out/rec/zm165a` with `frames-analysis.tsv`, the
taps `out/rec/zm165.taps.txt`, the sheet `out/rec/zm165-png/k.png` = frames 890-936). Both of camera-lens46's lines
came. Black: 4 frames, the least 98% of the width (zm163: 94%). The first 1x -> 0.5x was clean (all steps outward).

**The faults:**
- 1x -> 0.5x at 11.1 s: +5.8%, +3.0%, then -11.0% (frames 506-515).
- 1x -> 0.5x at 17.9 s: +10.5%, -1.2%, -4.3%, +5.5% over the first 150 ms (frames 898-913). The goose and the pole
  also move sideways frame to frame.
- 8x -> 0.5x at 48.2 s: -14.8%, -25.9%, three frames standing, then -30% over two frames (frames 2500-2519).

**Cause 1: iOS's delay changes with the zoom.** The switch summaries said `a zoom out's 1` after every zoom out, though
each zoom out's delay line said 2 (the line is said at most once a second, so the change to 1 inside a ramp was not
said). In CMCapture 24B156, `-[BWFigVideoCaptureDevice _updateISPZoomDelayForNondisruptiveSwitchingWithZoomingOut:]`
sets the delay buffer's delay (`-[BWZoomCommandHandler updateISPZoomDelay:]`, `-[BWZoomDelayBuffer updateZoomDelay:]`)
from the zoom: a step at a time between two delays while the zoom passes the band before a lens's switch-over. So a
zoom out starts at 2 frames and ends at 1 (1x -> 0.5x), or reaches 3 (8x -> 1x, `a zoom out's 3` at 10:00:19).
camera-lens46 kept the last delay learned for the way, the end's 1, and placed the next zoom out's first frames with it:
- 11.1 s and 17.9 s: switch 3's second frame `placed for 1.79 K` where iOS cropped 2.00, the screen 10.5% tighter,
  then back.
- 48.2 s: `placed for 5.58 K` where iOS cropped 7.03.

(A zoom in's delay stays 0: in a zoom in, `-[BWZoomDelayBuffer zoomRequestForISPAppliedZoomFactor:...]` returns the
model's newest zoom while the ISP's applied zoom is under it. At a zoom out's first step the buffer is filled with the
zoom before, so the crop holds for the delay's frames.)

The fix: `ocf_ios_delay_map` keeps the delay learned for each way and each band of the model's zoom (16 bands a
doubling, from 0.25). A frame is placed with the delay of its own zoom: the model's zoom carried on to the frame
(`ocf_ios_zoom_guess_map`). Where the band was never learned, the nearest learned band of the way is used, else the
delay by the way (camera-lens46). Switch `oneios-camera-ios-delay-zoom=0`: the delay by the way alone. camera-lens46's
`8 placed for a crop more than 2% off` (the K crops 2.5-4% off mid-ramp, "zm163") is likely this too, near the
switch-over band (a guess until a boot's counts show it).

**The sideways moves** in frames 898-913 come with the zoom wobble. The pole near the middle moved about 2% of the
width while the zoom stepped +10% and back, so iOS's crop of the ultra-wide is not about the buffer's middle (a guess:
about the wide's place in the ultra-wide's picture). The cut's alignment acts only after the cut (from frame 924), so
it is not the cause. With the wobble gone, the sideways moves should go too.

**Cause 2: the glide began too late at 8x.** The 8x -> 0.5x began 1.45 times the glide's edge, past `OCF_GLIDE_ROOM`
(1.25), so it did not glide. The screen followed iOS's own first steps (12% and 20%), stood at the edge of the wide's
2.90x picture for 3 frames, and took the cut with a 30% step over two frames: the stop, then the rush. Now
(`P->glide_far`) a zoom out toward a target the picture does not reach glides from iOS's first step, whatever the
distance. Its pace is fixed at the start: even steps from there to the edge by the cut (`P->glide_pace`). camera-lens46
recomputed the pace each frame, so the ease's slow first frames were made up later with growing steps. Switch
`oneios-camera-glide-room=1`: camera-lens46's.

**Replays** (`test_cut_lens47`):
- iOS's delay as CMCapture sets it (2, then 1 under a zoom of 1.45; two zoom outs with a zoom in between, each frame
  placed one past the last said): by the way, 3 of the second zoom out's frames are placed more than 2% off (the
  worst 7.2%); by the zoom, none.
- zm165's 8x -> 0.5x (the trace's crops; the 3 frames between 132 and 263 ms not in it, at even steps): camera-lens46's
  largest step before the cut is 1.274 and 3 frames stand. camera-lens47's steps are 2.9%, 5.9%, then 4.7-5.6% to the
  cut, none standing; the cut 8.7%; then 11.8%, 15.1% and 14.1% while iOS's own steps are 17-23%, then 9%. The largest
  step 1.151 (was 1.274), none back, no black, 0.5x at the end.
- zm163's 8x -> 0.5x: before the cut at most 5.9% (was 27.4%), none standing, the largest step 1.112.
- zm160's 1x -> 0.5x and zm157's 8x -> 1x with the glide from any distance: no black, none back, no step larger
  than camera-lens46's.
- The map's unit checks: a band's own, the nearest, LAST; the text.

**Lines:**
- Once: `lens: iOS's delay kept by the way and the zoom of its model ...`.
- Once: `lens: a zoom out past the HAL's picture glides from iOS's first step ...`.
- The switch trace's crops line ends `iOS's delay by its zoom, zooming out: <from>-<to> <delay>, ...; in: ...` (for
  example `1.92-1.61 2, 1.24-1.09 1`): the bands learned, a lasting record of where the delay changes.

**What a boot should show:**
- At each 1x -> 0.5x: no frame `placed for` a crop 10% under iOS's at the start; the recording's steps all outward.
- The crops line's map for a zoom out: 2 frames from 1x down to a band, then 1 (and 3 somewhere in an 8x -> 1x).
- Fewer `placed for a crop more than 2% off` than zm165's 6-9 a zoom out.
- At the 8x -> 0.5x: steps of about 5% to the cut, no frame standing, no step over about 16%.

**Build:** `out/camera-lens47` (`H9ISP.mediacapture` sha256 ff0b44f0fafad9fd5ce76b12ec2e49a96498672280753624178c30260412ae07,
CDHash 5b5830588c178dbc01165b60bcabcff43628b9a9; `H9ISP.gpuaddon` 7da8fec4442bc047...; `cdhashes.txt`
1504bb1420e0d559...). Tests, all 0 failed: Linux reader 712, formats 16672, m2m 32; Mac device 95, JPEG lanes 46,
formats 16672. Not booted.

### zm163: a zoom out that never steps in (2026-12-12, camera-lens46; host-tested, not booted)

zm163 booted camera-lens45 (`out/session-logs/zm163`, the recording `out/rec/zm163a` with `frames-analysis.tsv`, the
taps `out/rec/zm163.taps.txt`, the sheet `out/rec/zm163-png/k.png` = frames 560-605). The ghosts are gone: the
dissolve's frames 567-586 show one pole, one shelf and one plant. Dissolves took 3-6 frames over 176-236 ms, with 2-4
frames of a fast zoom counted twice at the zoom outs, and 0.9-2.1 ms a frame. Black: 4 frames in 50 s, all at the
first switch (frame 155, a hand in front of the lens).

**The fault: the screen zooms in before it zooms out.**
- 1x -> 0.5x at 11.1 s (tap 3): +9.0%, +4.5%, +7.9%, then -16.6% (frames 555-567). The same at 17.8 s (+5.3%, +8.5%,
  +2.6%, -10.7%) and, smaller, at 41.4 s (+4.7%, +2.2%).
- 8x -> 0.5x at 48.1 s: +2.4%, -2.2%, -15.0%, -25.9%, +13.0%, -31.3% (frames 2527-2555).

**The screen crops each frame by its own crop.** camera-lens44 assumed the crop of the frame after it (zm160's
black). In zm163 the trace's shown zoom (iOS's said crop of the frame itself, times M) matches the recording, chained
step by step from frame 554: 1.226, 1.382 and 1.152 against the trace's 1.23, 1.37 and 1.15, through crop steps of
1.86 -> 1.56. The next frame's crop would give 1.15 and 1.08. Three causes, all fixed:

1. **The delay of the wrong way.** iOS's delay is 2 frames in every zoom out's ramp and 0 in every zoom in's (the
   learned lines alternate at each lens button in zm156-zm163). One delay was kept for both, so each zoom out's first
   2-3 frames used the zoom in's 0: they were placed for the model's own zoom, two frames ahead of iOS's crop.
   - 1x -> 0.5x: placed for 1.47 where iOS cropped 1.86 (`placed for 1.47 P no delay`). The screen showed 1.23, 1.28,
     1.37, then 1.15.
   - 8x -> 0.5x: placed for 7.62 where iOS cropped 7.03.
   - Now a delay is kept for each way (`ocf_ios_ramp_way`, `ocf_ios_delay_for`; `ios_delay_way`). A frame takes the
     delay of the way iOS's target lies from its crop. Switch `oneios-camera-ios-delay-way=0`: one delay.
2. **The glide placed for the next crop.** Under iOS's own crop, each gliding frame showed one step of iOS's ramp
   tighter than placed:
   - the 1x -> 0.5x's glide began 5-7% in;
   - the 8x -> 0.5x's hold went 3.17, 3.69, 4.20, 3.97 (the ramp's steps there are 15-32% a frame).

   Now each frame is placed for its own crop. What is shown glides to, and holds at, `OCF_GLIDE_EDGE` (1.05) times the
   picture's edge (its field x 1.03), and never tighter than shown before. That margin is about what the next crop
   gave in zm162 and zm163: the glides' last frames were at 1.06-1.10 of the field, none black. zm160's hold, at
   0.98-0.99 of the field by the trace, had black around the picture at 0.90-0.94. This is not explained by the crop
   (a guess: iOS's crop of those frames a little off the said one), so the margin stays. Switch
   `oneios-camera-cut-glide-next=1`: camera-lens45's placement.
3. **Another frame's said crop.** The said crop was looked up within 40% of the last two said frames' interval. At a
   lens's first frames that interval is a gap of 46-65 ms, so the ultra-wide's frames 14 and 26 ms after the one
   before took its crop:
   - placed for 1.17 where iOS cropped 1.10 (11.1 s, the -14.6% at frame 582);
   - placed for 2.47 where iOS cropped 1.92 (48.1 s): 29% wider, then 20% back in.

   iOS says each frame's own time, so an entry within 1 ms of another frame given to iOS is that frame's
   (`ocf_ios_zoom_guess_sent` with the frames given). No switch: the frame takes iOS's delay as any frame not yet
   said.

**Not fixed:** the crops from iOS's delay (`K`) are still off by 2.5-4% at some frames mid-ramp (8 of about 30 a
switch; high after the cut, low before it). That can make a step of a few percent back in. The cause is not known.

**Replays** (`test_cut_lens46`, each frame cropped by its own crop):
- zm160's 1x -> 0.5x:
  - camera-lens45 steps back in by 4.6%.
  - camera-lens46 glides 1.127 -> 1.082 (about 1% a frame), then the cut (3.5%), then 6.6% and 9%. It never steps
    back, covers the whole screen, and ends at 0.5x by 514 ms.
  - If the screen were one frame late, the picture would cover 0.971 of the screen.
- zm163's 8x -> 0.5x:
  - camera-lens45 steps back by 13.7% (2 frames).
  - camera-lens46 goes 3.245 -> 3.226 -> 3.178 at the hold, then a cut step of 3.4%. It never steps back, has no
    black, and ends by 975 ms.
- Unit checks: the way and the delay chosen, and a said crop kept to its own frame.

**Lines:**
- Once: `lens: iOS's delay kept for a zoom out and a zoom in apart ...`.
- Once: `lens: a gliding frame placed for its own crop, to 1.05 times the picture's edge ...`.
- The delay line ends `... frames before (BWZoomDelayBuffer) in a zoom out|in: ...`.
- The switch trace's crops line says `(N frames, a zoom out's D, a zoom in's D; ...)`.

**What a boot should show:**
- At a 1x -> 0.5x: no `placed for ... P no delay` frames, and steps in the recording all outward until 0.5x.
- At an 8x -> 0.5x: the hold's frames within 1% of each other.
- No `placed for X S` where the crop differs.

**Build:** `out/camera-lens46` (`H9ISP.mediacapture` sha256 a10ea9ad4ae7f0d809fbc8b6281741c0267d2a9b287e58bd2e7d9994028a347f,
CDHash 00dc65e5442f955a4e05c6ac9053f316e61b510a; `H9ISP.gpuaddon` 1be93dba287990ac...; `cdhashes.txt`
77c8bb07be71ce44...). Tests, all 0 failed: Linux reader 712, formats 16661, m2m 32, lanes ok; Mac device 95, lanes
46, formats 16661 (arm64).

### zm162: the dissolve's old frame laid through the windows (2026-12-12, camera-lens45; host-tested, not booted)

zm162 booted camera-lens44 (`out/session-logs/zm162`, the recording `out/rec/zm162a`, the sheets
`out/rec/zm162-png/cuts.png` and `dissolve.png`). The glide works: 5 black frames in 50 s, the least 94% of the width
(frame 156), and the steps before the cut are small and outward. Holds ended after 74-186 ms, and the learned glide
time went from 266 to 213 ms over 5 cuts. The tone matched by eye.

**Ghosts still showed.** In the 1x -> 0.5x of 09:10:28 the recording's frames 164-173 are clean. From 177 on, as the
screen zooms out 5-8% a frame, the red pillow's edge, the keyboard and the laptop's right edge show doubled by 12-15
pixels of 393 (3-4% of the width).

**The cause, in our lay.** camera-lens44 laid the kept frame about the buffer's middle, at the new frame's field over
the first new frame's. That is not where the new frames show the same content:
- Their content moves about the window's middle, which the cut's match shifted (1.9-4.2% of the width in zm162).
- That shift is a fraction of the window, so it grows as the window grows with the zoom out.
- The window's shift and its scale are bounded by the frame's room (`ocf_align_window`, `ocf_scale_window`).

The new test with zm162's geometry (a window growing from 1/1.6 of the HAL's frame to the whole frame, shifted 4%)
gives camera-lens44's lay a mean difference from the new frame of 2.8 levels at the second frame, 9.1 at the fourth
and 30.5 at the last, on a textured scene.

**The fix (camera-lens45):**
- **`ocf_dissolve_place`** maps the kept frame through the two frames' windows. It takes the first new frame's window
  in the HAL's frame and its picture's place in the buffer (where the kept frame shows the same content), and this
  frame's. A point of the kept buffer at K is shown at A K + B. The kept picture (its rect: not the black around it)
  is brought there within the buffer, which gives the destination rect and the kept frame's window that fills it.
  The same test: a mean difference of 0.20 at every frame (the bilinear's own error).
- **A fast zoom counts double.** A dissolve frame whose content's scale moved more than 3% from the frame before
  counts its time twice (`OCF_DISSOLVE_FAST`). A dissolve over the zoom out after a 1x -> 0.5x cut then ends in about
  100 ms rather than 180, as the coordinator asked: any residue left is shorter.
- **The alignment eases from the cut again,** over 300 ms. camera-lens44 held it through the dissolve; the lay now
  follows the windows as they move.
- The feathered picture-only blend of camera-lens44 stays.

**Not certain (a note for the next boot):** in the recording the screen stands from frame 164 to 173 (about 85 ms),
then moves. A soft double edge is still seen at frame 190, 258 ms after the cut frame 161, past the dissolve's 180 ms.
Either the screen shows our frames two or three frames late, or something else also doubles those frames. A zoom ramp
of the same lens without a cut (frames 1302-1317) shows no double edges. The next recording will tell. With the lay
through the windows and the dissolve shortened, a double that remains past about 120 ms after the cut is not the
dissolve's.

**Line:** after each dissolve: `lens: the cut's dissolve: N frames over T ms from 70% of the camera before's last frame
(its nominal field xR the first new frame's; laid through the windows, F frames of a fast zoom counted twice), U us a
frame`.

Built as `out/camera-lens45` on camera-lens44 (H9ISP.mediacapture sha256 `8dda2506716a42b9...`, CDHash
`873ebb750c84b9e6545cd1c750e3b582e27b8cc8`; H9ISP.gpuaddon `e85f520bb4ed81be...`; cdhashes.txt
`bc7f8a37c1ba04f8...`). Host tests, 0 failed:
- Linux: reader 712, formats 16649 checks, m2m 32, lanes.
- Mac: device 95, lanes 46, formats 16649 on arm64.

**Not booted.**
- **Proof:** the dissolve line with `F` of 2-4 frames at a 1x -> 0.5x and T near 100-120 ms. In the recording, no
  double edge at the cut's first frames while the screen zooms out.
- **Rollback:** `oneios-camera-cut-dissolve=0` (no dissolve).

### zm160: the 1x -> 0.5x glides, the dissolve without ghosts (2026-12-12, camera-lens44; host-tested, not booted)

zm160 (camera-lens43; `out/session-logs/zm160`, the recording `out/rec/zm160a` with `frames-analysis.tsv`, the contact
sheet `out/rec/zm160-png/cuts.png`). The 0.5x -> 1x now looks smooth. The 1x -> 0.5x still showed two faults.

**1. The hold before the ultra-wide's first frame.** To the eye it was "stop, then rush". Frame by frame it is worse
than a stop. At the hold's first frame (148, 531, 895, 2139: every 1x -> 0.5x of the recording, and also zm156-zm158)
the picture is 0.90-0.92 of the screen, with black around it. Over the next three frames it grows about 3% a frame
back to the whole screen: a zoom out of 9%, then a zoom in of 9%. Then the cut comes, then steps of 12%, 5%, 9%, 9%.
- **Why the black:** the trace said the picture covered 98-99%. The screen crops each frame by iOS's crop of the frame
  *after* it. A replay of the trace's crops that crops each frame one frame later gives 0.912, 0.925, 0.983, the same
  as the recording. With iOS's learned delay of 1 frame, that next crop is the model's next zoom, `ocf_ios_zoom_guess`'s
  `lo`. Since camera-lens27, `ocf_ios_place_lo` leaves that bound out for a known crop over 1.
- **Why the stop:** the wide shows only 1.13 times the field of iOS's 1x. iOS's ramp passes the wide's field in 3
  frames. The ultra-wide's first frame comes 223-255 ms after the tap: after 7 frames.
- **The HAL (the coordinator's idea c):** the zm160 HAL lines show the switch at the frame where the HAL's own result
  crosses (`hal: zoom 1.00 -> 0.60 ... frame 566 physical 5 -> 2`). As found for zm158 (camera-lens42), the zoom out is
  sent at once. Nothing was found that warms the ultra-wide earlier. Not changed.

**The fix: the glide (`ocf_master_place` with `p->glide`, `OCF_GLIDE_*`; with the lens hold, the S25 Ultra's row).**
It applies to a zoom out toward a target that the HAL's picture does not reach, starting from a frame shown within
OCF_GLIDE_ROOM (1.25) of the picture's edge. The wide's 1x is 1.09 from its edge; an 8x on the telephoto's picture is
far from it, so zm157's 8x -> 1x is unchanged.
- **Placement:** each frame is placed for iOS's crop of the frame after it (`p->z_next`, from `ocf_ios_place_lo_out`)
  until 500 ms after the cut.
- **The glide:** from iOS's first step, what is shown moves to the picture's edge (its field x 1.03) in even steps,
  timed to get there at the cut. The time is 220 ms from iOS's first step at first, then the mean of the last cuts,
  learned at each cut.
- **After the cut:** what is shown speeds up from the glide's pace by at most a third of 9% a frame, for 500 ms.
- The zm160 replay (`test_cut_lens44`, the screen cropping one frame later):
  - lens43: the picture covers 0.912 of the screen, with a step back of 1.063.
  - lens44: 1.6% a frame to the edge, the cut, then 2.9%, 5.9%, 9%. It covers the whole screen at every frame, with no
    frame standing and no step back. The largest step is 1.09, it ends at iOS's 0.5x by 481 ms (as before), and the
    learned time is 230 ms.
  - If the screen were not one frame late (each frame cropped by its own crop), lens44 still shows no black: the
    largest step is 1.13 and one step back is 1.05.
- Switch `oneios-camera-cut-glide=0`: camera-lens43's hold.

**2. Ghosts in the dissolve (frames 163-174).** The old frame shows as a box with dark edges, and its pole and box
show doubled over the new picture. Three causes, all fixed:
- **The black from the hold.** The kept buffer is the whole master buffer. Its picture was placed at 1/1.28 under
  iOS's crop of 1.32, so the black placed around it (11% of each side) was outside iOS's view. Laid at 70% under the
  new frame's crop of 1.13 (which shows from 5.7% of each side), that black became a dark frame. Now only the old
  picture's rect is laid (brought to the new frame's field about the middle), eased in from each side inside the
  buffer over 3% of the width (`ocf_dissolve_feather`).
- **The alignment moved under the kept frame.** The cut's shift (4.3-4.6% of the width) and scale (x1.05) eased out
  over 300 ms from the cut, while the kept frame stayed put. That is about 1.2% of drift by 100 ms and 2.9% by 180
  ms: a double image. Now the alignment is held whole through the dissolve (`cut_align_now`), then eased out over the
  300 ms after it (camera-lens45: eased from the cut again, the kept frame laid through the windows: "zm162").
- **The kept frame's field.** It was laid at the old frame's nominal field times the match's scale: x0.986-1.028 at
  the first new frame, where the match had already made the two coincide. Now it is laid at the first new frame's
  field (x1 at the cut, then the new frames' own field changes). zm162 still showed ghosts while the screen zoomed out:
  the field about the middle does not follow the window's shift (camera-lens45, "zm162").
- **Not fixable by a transform (a guess):** a near object seen from the two lenses' different places (parallax)
  stays offset by a few pixels. The dissolve's fade hides it.

**Lines:**
- Once: `lens: a zoom out to a wider camera glides to the HAL's picture's edge by the cut, placed for iOS's next crop
  (oneios-camera-cut-glide=0: the hold)`.
- The hold-ended line ends with `; glide: N cuts, T ms` (the time learned).
- The dissolve line now reads `(its nominal field xR the first new frame's; laid at it)`.

Built as `out/camera-lens44` on camera-lens43 (H9ISP.mediacapture sha256 `45fad9c58cbda6fa...`, CDHash
`e013cd9d8f87bc8e8aa96ec3acbd1182539d5546`; H9ISP.gpuaddon `20e0c4ba18c8d24b...`; cdhashes.txt `c72e99eb54ad6197...`).
Host tests, 0 failed:
- Linux: reader 712, formats 16639 checks, m2m 32, lanes.
- Mac: device 95, lanes 46, formats 16639 on arm64.

**Not booted.**
- **Proof:** in the recording, at each 1x -> 0.5x:
  - no `black` frame in `frames-analysis.tsv` (zm160: frames 148-160, 531-540, 895-902, 2139-2154);
  - steps outward on every frame from the tap to the end (a slow 1-2% before the cut, rising after it), none back;
  - in the dissolve frames, no dark box and no doubled pole.
- **Proof (log):** the hold-ended line's `glide: N cuts, T ms` with T near the cuts' 220-250 ms.
- **Rollback:** `oneios-camera-cut-glide=0`; `oneios-camera-cut-dissolve=0` (the dissolve).

### zm158: the cut between two physical lenses made seamless (2026-12-12, camera-lens43; host-tested, not booted)

zm158 (camera-lens41; `out/session-logs/zm158`, `out/rec/zm158b`, contact sheets `out/rec/zm158-png/t12.png` and
`cuts.png`). The owner: the switch between two physical lenses (0.5x <-> 1x) "has a bit of a sudden jump during the
animation".

**What the recording shows at the 0.5x -> 1x cut (frame 352, 7.62 s):** in one frame the picture changes three ways.
- **Scale:** a x1.17 step, where iOS's zoom moved 1.03 (the steps before: 1.12, 1.08; after: 1.04). The two cameras'
  fields at the cut are about 13-15% apart from what the model says; the cut's match searched the shift alone (its
  line: `the new picture's zoom x1.000 the old's`).
- **Brightness and colour:** the HAL's raw means are far apart (the ultra-wide's Y 15-20, the wide's 34-43; the
  ultra-wide more violet). The blend of camera-lens18 already brings the mean over (the shown mean 21.0 -> 21.8 ->
  22.2), but not the contrast: the wide's picture has about twice the ultra-wide's spread.
- **Sharpness and noise:** the ultra-wide's soft, noisy picture, then the wide's sharp one.

**The fix (camera-lens43), three parts, each with the lens hold (the S25 Ultra's row) and a switch of its own:**
- **The scale in the cut's match** (`ocf_thumb_match_scaled`): the new picture's scale searched too, 17 steps of 0.025
  about 1 (0.8-1.2; the best at either end is no match). Every scale and every other shift on every other sample, then
  the best scale and its two neighbours at each sample about the best shift, the scale refined by a parabola: 2.5 ms
  a cut on the laptop (the shift alone: 1.4 ms). The new frames are shown at the old one's scale (`ocf_scale_window`:
  the window made larger about its middle as far as the frame has room, never black; smaller at most 1.12) and the
  scale is eased out with the shift over 300 ms. On the wide at 1.07x there is room for a 1.07 of zm158's 1.17 only;
  the dissolve hides the rest. Switch `oneios-camera-cut-scale=0`: the shift alone (camera-lens39).
- **The spread in the brightness match** (`ocf_blend_step` with `spread`): each new frame's luma made `Y' = DY + Y x
  GAIN`, GAIN the old picture's spread over the new one's (the spread of the means of 2x2 pixels on the 16-pixel grid
  `ocf_picture_means` reads, so the sensors' noise counts half; within 2 either way; the mean's ratio when either is
  under 2 levels), DY what then brings the mean to the old's (at most 64), the chroma's offsets as before; eased to
  none over 500 ms (was 700). The scaler takes the luma offset in the same pass (`oneios_camera_tone.dy`; NEON and a
  sample at a time give the same bytes). Switch `oneios-camera-lens-spread=0`: the mean's ratio over 700 ms
  (camera-lens18).
- **The cross-dissolve** (`cut_dissolve_frame`): the last frame of the camera before the cut (the master's preview
  buffer as made, kept while a zoom or a lens change is under way, 2 s after either) is laid over the new camera's
  first frames, 70% of it at the cut eased (smoothstep) to none over 180 ms: six frames at 30 a second, none more than
  a quarter of the way from one picture to the other. Each frame the kept one is brought to the new buffer's field
  (the new field over the kept one's, times the scale the match found; since camera-lens44 the new field over the
  first new frame's, its picture alone, feathered, the alignment held through it: "zm160") by one scale of it, then
  one pass over the buffer (`ocf_dissolve`). The master's 8-bit preview only (420f, 420v), before it is turned; its
  two buffers (7 MB at 1800x1350) are made and touched on a thread of their own at the first frame. Switch
  `oneios-camera-cut-dissolve=0`.

**Lines:**
- At each cut: `lens: the cut from the HAL's camera A to B: matched (X% of the width, Y% of the height, its scale xS;
  correlation C, unshifted U, the new picture's zoom xR the old's; the tone: gain G, offset D, Cb .., Cr ..)`, or
  `no match (WHY), not moved (...)`; WHY now also `the scale at the search's edge`.
- `lens: the HAL's camera changed (...): its first frames eased in over 500 ms ... (mean Y a to b, spread s to s', Cb
  ..., Cr ...; ...): the first frame's gain G, offset D`.
- After each dissolve: `lens: the cut's dissolve: N frames over T ms from 70% of the camera before's last frame (at
  xR the first new frame's field), U us a frame` (the hub thread's cost of it).
- Once each: `lens: the cut's match finds the new picture's scale too ...`, `lens: a new camera's first frames matched
  to the last picture's mean, spread and colour ...`, `lens: at a cut between the HAL's cameras the last frame before
  it dissolved over the new one's ...`.

**Host tests (`test_cut_lens43`):** a synthetic pair, the ultra-wide's frame (Y 20, soft, noise 8) and the wide's
(Y 40, twice the contrast, sharp, noise 3) at scales 0.85-1.17 and shifts of 3-4% across and 1-1.5% down:
- the scale found within 1.5% and the shift within 0.6% at each (the shift alone: a poorer correlation, and at 1.17
  `no better than unshifted`); with the fields as placed (0.86) and a scale 1.08 together; nothing past the search
  (1.3), for another scene or for noise alone;
- the toned wide frame through the scaler: mean 18.1 against the old 19.1, spread 7.0 against 7.0, Cb and Cr within
  1.5 (gain 0.541, offset -2); half way at 250 ms, none at 500 ms; the mean's ratio alone without `spread`;
- the dissolve's schedule (179/256 at the cut, 0 at 180 ms, no frame's step over 64/256) and its blend;
- the cut as shown (the old frame, then six toned new ones with the old dissolved over them): the largest change
  between two frames shown 2.2 levels of mean absolute difference, against 19.4 for the new frames as they come;
- `ocf_scale_window` (larger, past the room, no room, smaller, the 1.12 bound); the tone's luma offset in every
  format, NEON against a sample at a time (on the Mac's arm64 too).

**The zm158 8x -> 0.5x (tap 12, the recording's frame 2156, x0.59), camera-lens42: no change.** The proposal was to
send the target zoom to the HAL at the tap. It is sent then already: the selector's first decision and the master
change are at 08:07:38.556, 47 ms after the touch's end (38.5096), and the plug-in sends the new master's zoom at the
master change (`lens_zoom_send(..., "master")`); the host's `samsung` zoom style sends a zoom out in its first
request. The touch's start carries no zoom. The HAL's own result went 2.90 -> 0.60 in one frame and its physical camera
5 -> 2 the next (`hal: zoom 2.90 -> 0.60 ... frame 2761 physical 5 -> 2`): the 236 ms is the HAL's 8 requests in flight
and the ultra-wide's start (`camera-inflight=3` cost the HAL 21 frames a second in zm123). zm156's identical switch,
whose trace is in, shows the x0.6 at the cut is iOS's own crop step (.87 .78 .74 .72 .71 .85 .63 ...), and the
recording's steps at tap 12 match iOS's (.88 .78 .72 .75 .81 .59 .84). camera-lens41's skip rule spreads zm156's to
x0.71 in replay; zm158's trace of tap 12 is again not in the pulled log (it ends at 08:07:39.376, the switch's summary
comes about 1.3 s after the switch): pull the log at least 2 s after the last tap. The cut's dissolve and scale now
cover this cut too.

Built as `out/camera-lens43` on camera-lens41 (H9ISP.mediacapture sha256 `d469c756de7ecd39...`, CDHash
`d84ea005815b681a8d3f6af90cf7afc804a392a5`; H9ISP.gpuaddon `58219569ae95e63b...`; cdhashes.txt `dfba6413cb1ecbe2...`).
Host tests (Linux: reader 712, formats 16630 checks, m2m 32, lanes; Mac: device 95, lanes 46, formats 16630 on arm64),
0 failed. **Not booted.**
- **Proof:** at each cut `matched (... its scale x...)` (about 1.1-1.2 at the 0.5x -> 1x), `the cut's dissolve: 5-6
  frames over 180 ms ... U us a frame` with U a few ms, the tone line's spread and offset; in the recording no frame
  at a cut stepping more than its neighbours in scale, brightness or colour.
- **Rollback:** `oneios-camera-cut-scale=0`, `oneios-camera-lens-spread=0`, `oneios-camera-cut-dissolve=0` (each on
  its own) in `boot-args-add`.

### zm157: a skip of iOS's zoom ramp, and a zoom in inside the zoom out (2026-12-12, camera-lens40; host-tested, not booted)

zm157 (camera-lens39; `out/session-logs/zm157`, `out/rec/zm157b`, `out/rec/zm157.cuts.txt`).

**The cut's alignment** matched all 5 cuts in the log: 5.1%, 4.9% and 5.4% of the width at the wide -> ultra-wide cuts
(correlation 0.88-0.89, unshifted 0.53-0.54); -1.6% and -11.1% at the ultra-wide -> wide cuts.
- The -11.1% (07:45:37.23, 0.5x -> 4x, correlation 0.90, unshifted 0.24) checks out against the recording. Its
  consecutive frames 1645 -> 1651 (the cut) correlate best unshifted (0.78), with no step.
- The picture then slides about 13% of the measured region over the next 9 frames (-1, -2, -2, -2, -2, -2, -1, -1,
  0%), the 300 ms ease of the shift.
- A guess: a near subject's parallax, which grows with the zoom (about 4x here).

**Two zoom out jumps remain on screen.**

**8x -> 1x (07:45:23.29, the recording's frames 881-914).** The trace and the recording agree frame by frame: the
recording's steps 0.875, 0.785, 0.868, 0.638, 0.809, 0.873, 1.112 are the trace's 96-308 ms.
- **196 ms (frame 893), x1.52 out.** iOS's own crop went 5.58 -> 3.66 in one frame. Its ramp's values are the same
  in every 8x -> 1x: zm147, zm150, zm155 and zm156 give 9.01, 8.59, 7.92, 6.35, 5.58, 4.86, 4.22, 3.66, 2.78, ...
  Each frame takes the latest value, so a frame sometimes skips two of them. The placement followed it as it came
  (camera-lens30: M 1.00).
- **308 ms (frame 906), x1.14 in.**
  - The frame at 268 ms was placed for iOS's said 2.78, but iOS cropped it 2.44: the screen showed 2.44, the ease
    stood at 2.78.
  - iOS then skipped again, 2.44 -> 1.61. Against 2.78 the step was x1.78, past `OCF_EASE_FOLLOW_MAX` (1.7), so it
    was taken as a jump: the ease from rest from 2.78. The screen went 2.44 -> 2.78, a zoom in inside the zoom out.
  - It was then 1.73 times tighter than iOS, eased out until 645 ms.
  - Neither the hold's end, the cut's alignment (no cut: camera 5 throughout) nor the HAL's zoom out (2.90x -> 1.00x
    at 248 ms) caused a step.

**8x -> 0.5x (tap 12, about 07:45:47 in iOS's log's time, the recording's frames 2148-2177).** Its trace is not in
the pulled log: iOS's log ends at 07:45:40.66. The recording's consecutive scales show the same pattern:
0.87, 0.77, 1.18 (a zoom in), 0.83, 0.71, 0.61, 0.74, 0.80. At the cut (2166 -> 2169) the two frames correlate
best 1% apart, so the cut's alignment held. The 0.61 there is a step of the zoom.

**The fix (camera-lens40, `ocf_zoom_ease_step`):**
- **A skip of iOS's ramp.** A step over `OCF_EASE_SKIP` (1.8) times the ramp's step before it, in the same direction,
  and over `OCF_EASE_SKIP_MIN` (x1.35), is a skip. The screen moves at most a tenth more than the mean of the two
  steps, and catches up on the frames after, following iOS at up to a tenth more than its step.
- **A step past `OCF_EASE_FOLLOW_MAX`** in the way iOS's ramp moved within `OCF_EASE_RAMP_NS` (150 ms) is the ramp's,
  not a jump. A jump with no ramp before it (zm150's selector step at the master change) is eased as before.
- **Off switch:** boot argument `oneios-camera-ramp-skip=0` (camera-lens39's). Line, once: `lens: a skip of iOS's
  zoom ramp ... spread over the frames after it`.
- **Scope (camera-lens41):** on only where the lens hold is on (the S25 Ultra's row), as the cut's alignment;
  `ocf_zoom_ease.skip` is the caller's choice and off by default, so other devices keep camera-lens39's ease. The
  replays run both ways: without it they still show lens39's numbers (zm157: step 1.525, back 1.142), with it the
  fixed ones (Linux formats 16422 checks). Built as `out/camera-lens41` (H9ISP.mediacapture sha256
  `ad54f3f1ca4d4359...`, CDHash `5f749c3497072e690ab0067250c3bb4a28a077fc`; H9ISP.gpuaddon `329e69e2bcde10dd...`;
  cdhashes.txt `32acc367ff78cb38...`); Mac device 95, lanes 46, 0 failed. Not booted.

**Host tests:**
- `replay_zm157_8to1` replays the trace's 24 frames: the crop placed for, iOS's crop (the screen's) and the HAL
  picture's field. It reproduces lens39's screen (step 1.525, back 1.142, 1.73 tighter at 308-370 ms, the trace's
  M to 0.01).
- With lens40: the largest step 1.37, none back, at most 1.12 tighter than iOS, at 1.13 by 542 ms as iOS.
- The replays that followed the same skip exactly now require it spread, and fail on lens39 (step 1.52):
  - the guarded 8x -> 1x;
  - zm141's 12.69 -> 8.63;
  - zm147's and zm150's leads.

  Each now needs a step under 1.4, at most 1.2 behind iOS, and no settling after iOS.
- With camera-lens34's bound off, zm150 had stepped 1.99 (`over_ios > 1.3`, the check that the bound was needed).
  The skip rule now keeps that case under 1.4 too.

Built as `out/camera-lens40` (H9ISP.mediacapture sha256 `a644c6364367c404...`, CDHash
`80fb2d7957fb2857234de092c6af8512722cd44a`; H9ISP.gpuaddon `0fb750b9e1319cc4...`; cdhashes.txt `f16be44cfcac6540...`),
on camera-lens39.
Host tests (Linux: reader 712, formats 15851 checks, m2m 32; Mac: device 95, lanes 46), 0 failed. **Not booted.**
- **Proof:** the 8x -> 1x trace without a frame stepping over about 1.4 (`the screen's largest step between two
  frames`), M up to about 1.12 at the skips and no frame shown tighter than the one before. In the recording,
  no x0.64 step and no zoom in at the end of the ramp.
- **The 8x -> 0.5x:** pull iOS's log while the session is open to have its trace.

### zm156: the cut's alignment never matched (2026-12-12, camera-lens39; host-tested, not booted)

zm156 (camera-lens38; `out/session-logs/zm156`, `out/rec/zm156a`, `out/rec/zm156.traces.txt`, `out/rec/zm156.cuts.txt`).
The zoom outs from the guarded wide are fixed on the phone (8x -> 1x `29 ms 1.02 ... 99 ms 1.00`, 4x -> 0.5x and
8x -> 0.5x the same). The cut's alignment never shifted: all 8 cuts between the ultra-wide (the HAL's camera 2) and the
wide (5) said `no match, not shifted`, "difference" 0.46, 0.58, 0.71, 0.72 (2 -> 5) and 0.78, 0.85, 0.86, 1.32 (5 -> 2).

**Causes, from zm156's own frames:**
- **Two fields.** The thumbnail is of the placed picture. At a cut from the wide, the hold shows the wide's whole
  picture small (field 1.00x). The ultra-wide's first frame is its picture cropped to what iOS shows. From the traces
  (shown / crop, at least the HAL picture's own zoom):

  | Cut | Old frame (wide) | New frame (ultra-wide) | New over old |
  |---|---|---|---|
  | 07:17:37, 07:18:01 | `0.99x, crop 1.21, black: 99%`: 1.00 | `0.97x, crop 1.13`: 0.858 | 0.858 |
  | 07:18:08 | `2.26x, crop 2.47`: 1.00 | `1.52x, crop 1.72`: 0.884 | 0.884 |
  | 07:18:15 | `2.33x, crop 4.14`: 1.00 | `1.97x, crop 3.50`: 0.563 | 0.563 (the 1.32) |

  The 2 -> 5 cuts had the same field on both sides (1.00, 4.29) or 0.975.
- **Noise and aliasing.** Each thumbnail sample was a 2x2 point of a 19x19 cell of the 1800x1350 buffer: 4 pixels of
  352. The scenes were at Y 13-37.
- **The measure.** The rejection "best over half the picture's own deviation" asks for a correlation of about 0.875.
  The screen recording's last-old and first-new frames, aligned, reach 0.84-0.89 at best, because the two cameras
  differ in sharpness and noise and near leaves step more than the wall behind them. Their best shift was 6.2% along
  the lenses' side (frames 139 -> 142, 1425 -> 1428). One pair (2122 -> 2126) needed 11.5%, past the +-8% search.

**The fix (camera-lens39, `ocf_luma_thumb`, `ocf_thumb_match`, `cut_align_frame`):**
- **Thumbnail:** each sample is its cell's mean: 4 rows through the cell, every other pixel. That is about 260
  thousand reads a frame, 0.2 ms on the build PC.
- **Same field:** the plug-in gives each frame's field as placed (the HAL picture's own zoom times the frame's width
  over the window's). At a cut, the wider thumbnail's middle is made the whole size, so both show the narrower field.
  The shift is given in the new picture's width.
- **Compare:** both thumbnails are smoothed ([1 2 1] across and down) and compared by their correlation, so brightness
  and contrast do not count. The search is +-12% of the width (the lenses' side) and +-8% of the height, refined by a
  parabola. One search costs 1.4 ms on the build PC, once a cut.
- **The rejection rules are kept, measured anew.** No shift when:
  - the fields are more than 2 times apart;
  - the picture is flat (a spread below 2 levels);
  - the best is at the search's edge;
  - the correlation is below 0.5;
  - the best is not clearly better than no shift (1 - best above 0.8 of 1 - unshifted).
- **Line:** `lens: the cut from the HAL's camera A to B: shifted to match | no match (WHY), not shifted (X% of the
  width, Y% of the height; correlation C, unshifted U, the new picture's zoom xR the old's)`.
- **Off switch:** `oneios-camera-cut-align=0`, as before.

**Host tests (`test_cut_align_zm156`):** zm156's 8 cuts are made from the log, with each thumbnail's field, the HAL
cameras' own zooms and the trace's Y. The cell spread is the recording's at those Y (17.5, 10.5, 6). Value noise of
three sizes is used, the ultra-wide's finest one softer. Guesses: sensor noise 8 levels a HAL pixel and the parallax
(6% for 5 -> 2, -3% for 2 -> 5 at 1x, 6% at 4.3x). These were picked so lens38's matcher, kept in the test, gives about
the phone's numbers.

| Cut | Fields | lens38 (the phone's) | lens39 shift (true) | Correlation (unshifted) |
|---|---|---|---|---|
| 1, 5 -> 2 | 0.858 | none 0.89 (0.85) | 5.97%, 1.02% (6, 1) | 0.98 (0.50) |
| 2, 2 -> 5 | 1.000 | none 0.65 (0.71) | -2.89%, -0.48% (-3, -0.5) | 0.97 (0.83) |
| 3, 5 -> 2 | 0.858 | none 0.88 (0.86) | 5.96%, 1.02% | 0.97 (0.50) |
| 4, 2 -> 5 at 4.4x | 0.975 | none 1.16 (0.46) | -6.08%, -1.34% (-6, -1) | 0.85 (0.62) |
| 5, 5 -> 2 | 0.884 | none 0.83 (0.78) | 5.94%, 1.03% | 0.97 (0.51) |
| 6, 2 -> 5 at 4.3x | 1.000 | none 1.17 (0.58) | -6.02%, -1.33% | 0.86 (0.64) |
| 7, 5 -> 2 | 0.563 | none 1.17 (1.32) | 6.01%, 1.02% | 0.96 (0.34) |
| 8, 2 -> 5 | 1.000 | none 0.67 (0.72) | -2.94%, -0.53% | 0.97 (0.83) |

- The test checks lens38 finds none at each cut, and lens39 finds the shift within 0.5%. Cut 7, with the fields taken
  as the same (lens38's way), finds none.
- These give no match: another part of the scene (30%, 20% away), a shift of 15% (past the search: `at the search's
  edge`), and the sensor's noise alone. The noise cases are 6 seeds at 8 levels (`a flat picture`) and 6 at 40 levels
  (correlation 0.07-0.12).
- `test_cut_align` (lens37's synthetic pairs) still passes on the new matcher.
- zm141-zm155's replays pass.
- The zoomed cuts (4, 6) are the weakest: their measured lens38 numbers were lower than the model's.

Built as `out/camera-lens39` (H9ISP.mediacapture sha256 `0f2b37d92a62323e...`, CDHash
`4b27cb89ef7fe7dcddf8170de4ec2cb0ea122c70`; H9ISP.gpuaddon `a5009f13eeee4be7...`; cdhashes.txt `da923dd44d7c2d80...`), on camera-lens38.
Host tests (Linux: reader 712, formats 15850 checks, m2m 32; Mac: device 95, lanes 46), 0 failed. **Not booted.**
- **Proof:** the per-cut lines say `shifted to match` with about 6% at the wide -> ultra-wide cuts and a correlation
  near 0.85-0.95. In the recording, the subject keeps its place across the cut (zm156's frames 139 -> 142 stepped).
  A `no match` line now says why.

### zm155: the first frames of a zoom out with the delay learned 0 (2026-12-12, camera-lens38; host-tested, not booted)

zm155 (camera-lens36; `out/session-logs/zm155`, `out/rec/zm155a`, `out/rec/zm155.traces.txt`). Three zoom outs from the
guarded wide kept the second frame (after a gap of about 70 ms) far tighter than iOS:
- **8x -> 1x:** `99 ms 1.61 (12.76x, crop 7.92, placed for 4.02 P ...)`. zm153's lens35 had `placed for 4.67`.
- **8x -> 0.5x:** `100 ms 1.72 (13.50x, crop 13.93, placed for 6.55 P)`.
- **4x -> 0.5x:** `100 ms 1.25 (4.97x, crop 7.03, placed for 4.23 P)`, the same as zm153.

**Cause:**
- The delay between iOS's model and its crop was learned 0 at the end of the ramp before. The lines are `lens: iOS crops
  each frame by the zoom it computed 0 frames before`, at 06:35:41, 51, 58 and 06:36:05, each about 3 s after a
  switch. It went back to 2 only 3 frames into the next ramp.
- With a delay of 0, `ocf_ios_zoom_guess_sent` did not bound the prediction (`G->bounded = d >= 1` since camera-lens32).
  So the handler's own prediction, already 2 frames into the ramp, was placed for as it was.
- camera-lens34's strict bound and camera-lens36's floor under iOS's last reported crop sat inside that bound, so they
  never engaged. zm153's 8x -> 1x had the delay 2 at the tap, which is why it stayed fixed there.

**Fix (camera-lens38, `oneios_camera_formats.c`):**
- The prediction is bounded whatever the delay (`G->bounded` true; off only with `oneios-camera-predict-bound=0`).
- With the delay 0 (`G->undelayed`), the strict bound allows one model step for each frame predicted rather than one in
  all. There the model is taken for iOS's crop, so the frames predicted are real frames ahead of it. A single step put
  a true delay-0 ramp 1.79 off iOS in zm141's replays.
- The trace's `placed for X P` now says ` no delay` when the delay used was 0, a lasting check of this case.

**Tried and not taken:** the floor under iOS's last reported crop with no conditions.
- At zm141's camera change (the 5x's picture to the wide's) the said crop lags an accelerating ramp. The floor placed
  4.54 where iOS cropped 2.78, and the screen stepped 1.5 times iOS's.
- With the handler's prediction kept as the lower bound, zm155's frames stayed 1.34-1.66 tighter.
- With the floor's own lower bound, zm145's fast ramp (crop 7.26 -> 4.14 across a dropped frame) went 1.6% black.
- So the floor keeps camera-lens36's conditions: the HAL's field as the frame before, and 2 frames predicted or iOS
  not yet moving.

**Replays:** each fails on camera-lens37's code and passes on camera-lens38.

| Replay | Built from | camera-lens37 | camera-lens38 |
|---|---|---|---|
| `replay_zm147` with `zm155_tele_wide`, `z147_learn0 = 0` | the trace's crops, the delay learned from 0 as the plug-in does | ratio 1.69-1.71 | 1.02-1.04 |
| `replay_drops` with `zm153_uw` and `drop_learn0 = 0` | 4x -> 0.5x | first frames 1.61-3.40 off | 1.02 |
| `replay_drops` with `zm155_8uw` | 8x -> 0.5x | fails | within 1.10 |

zm150's 8x -> 1x (the zm153 trace) and zm141-zm153 pass.

The delay learned 0 at a ramp's end is not itself changed. Its cause is not known from the logs (a guess: iOS's crop
meets its model at the target), and the bound now covers it.

Built as `out/camera-lens38` (H9ISP.mediacapture sha256 `7b25a8198ffbbf0b...`, CDHash `0ed729f3b0eacff53b84dbb041f9462c0a8eecc3`; H9ISP.gpuaddon `bce6309c62593c98...`; cdhashes.txt `0e32d0733fec29fc...`), with camera-lens37's cut alignment. Host tests (Linux: reader 712, formats
15818 checks, m2m 32; Mac: device 95, lanes 46), 0 failed. **Not booted.**
- **Proof:** the three zoom outs' second frames within about 1.05 of iOS's crop, `no delay` on their P frames where the
  delay was 0.

### camera-lens37: the cut's alignment (2026-12-12; host-tested, not booted)

At a cut from one of the HAL's cameras to another (zm153's wide -> telephoto, frames 1974 -> 1989) the subject steps a
few percent. The lenses sit side by side (parallax), and the HAL gives no extrinsics or intrinsics to the bridge.
Samsung's own app hides the step by shifting the incoming camera's picture to match and easing the shift out. camera-lens37
does the same from the pictures themselves.

**How it works:**
- **Thumbnail:** each preview frame of the master is made small as shown, 96x72 of its luma, a 2x2 mean per sample
  (`ocf_luma_thumb`). The cost is about 28 thousand reads a frame on the hub's thread.
- **Match:** at a cut (the frame's physical camera differs from the frame before), `ocf_thumb_match` searches the new
  thumbnail against the last one.
  - It searches over +-8% of the width and height. The cost is the mean absolute difference of the middle, each
    picture's mean taken off (a brightness step at the cut does not matter), and the best is refined to a tenth of a
    sample by a parabola.
  - It finds nothing (no shift) for a flat picture, a best at the search's edge, a best over half the picture's own
    deviation, or a best not 20% under no shift.
- **The shift:** a found shift makes that frame again with the shifted window (once a cut, `cut_align_frame`). The shift
  then eases to nothing over 300 ms (`OCF_ALIGN_NS`, smoothstep; `cut_align_now`), on every streaming output of the
  master.
- **Never black:** `ocf_align_window` shifts the window inside the frame. It uses the frame's spare field first; else it
  makes the window smaller about its middle (at most `OCF_ALIGN_ZOOM_MAX` 1.12) and never goes past the frame's edge.
- **Scope:** 8-bit NV12 previews only (the 10-bit outputs follow the shift found on the preview). On with the lens
  hold (the S25 Ultra's row).
- **Off switch:** boot argument `oneios-camera-cut-align=0`.
- **Lines:** once `lens: at a cut between the HAL's cameras the new one's picture shifted ...`. At each cut, `lens: the
  cut from the HAL's camera A to B: shifted to match | no match, not shifted (X% of the width, Y% of the height;
  difference D of the picture's own)`. camera-lens39 changed the thumbnail, the match and this line (section "zm156").

**Host tests (`test_cut_align`):**
- A synthetic scene shifted 3% right and 2% up, the new camera 18 levels brighter, is found within 0.4%. A shift of
  -4.7% and +2.8% is found the same way.
- No shift and no step give a zero shift.
- A 15% shift (past the search), a flat picture and an unrelated picture give no match.
- The window: a whole frame is made 1.064 smaller and shifted inside it; a window with spare field is shifted without
  being made smaller; a shift beyond 1.12's room is clamped at the edge.
- zm141-zm153's replays pass.

**Not measured:** the matcher's cost on the phone, and how often a real cut matches (the per-cut line says). During
the fast zoom of a direct 0.5x -> 8x the two frames at the cut differ in zoom, so a match is likely rejected (no shift)
or small and eased out.

Built as `out/camera-lens37` (H9ISP.mediacapture sha256 `7f136b2124dac2d2...`, CDHash
`06df68f4dc41ec385582205a7f141808a4c634ac`; H9ISP.gpuaddon `4b20df6c6bb8cf68...`; cdhashes.txt `37b431663eb05a9c...`), on
camera-lens36. Host tests (Linux: reader 712, formats 15524 checks, m2m 32; Mac: device 95, lanes 46), 0 failed.
**Not booted.**
- **Proof:** the per-cut lines `shifted to match` with a few percent at the wide -> telephoto cut, and the recording's
  subject without the step at the cut (frames around the switch).

### zm153: the guarded wide's zoom outs, a frame after a gap (2026-12-12, camera-lens36; host-tested, not booted)

zm153 (camera-lens35; `out/session-logs/zm153`, `out/rec/zm153a`, `out/rec/zm153.traces.txt`):
- The .5x -> 8x and .5x -> 4x boxes are gone (M 0.95-0.99), and 8x -> 1x and 1x -> 4x are right.
- Left: the zoom outs from the guarded wide's 4x keep one frame about 1.25 tighter than iOS, the second frame after a
  60-70 ms gap:
  - 4x -> 0.5x: `99 ms 1.25 (4.97x, crop 7.03, placed for 4.23 P, own 2.90x)`.
  - 4x -> 1x: `89 ms 1.24 (5.01x, crop 4.04, placed for 2.41 P)`.
- The prediction was bounded about the model's own last zoom (5.64, the next frame's crop), which is itself a frame
  ahead of iOS's crop there.

**Fix (camera-lens36, `ocf_ios_zoom_predicted`):**
- **When it applies:** a zoom out, strict (the HAL's picture 1.3 times wider than the last field placed), steady (the
  same field as the frame before: `G->steady`, set by the caller), and either 2 frames predicted or iOS's said crop not
  yet moving.
- **What it does:** the crop placed for is never more than one of iOS's own steps (`OCF_IOS_PREDICT_SLACK`, 5%, at a
  ramp's start) for each frame past its last said crop under that crop.
- **Effect:** a crop placed a step too large shows a little looser on the guarded wide's room, never black.
- **Not when the HAL's field changes:** zm141's 5x -> wide replays would then step 2.4 times iOS's. Nor mid-ramp with
  one frame predicted: zm145-zm146's replays would show black 0.8%.
- **Off switch:** `oneios-camera-predict-bound=0` turns it off with the rest of the bound.

**Replays:**
- The trace's numbers (`ocf_ios_zoom_predicted`): iOS said 8.00, the model's last 5.64, the handler's 4.23 where iOS
  cropped 7.03. Placed within 1.05 of iOS. Not steady (camera-lens35): 1.25 off, as on the phone.
- `replay_drops` with `zm153_uw` (the gap after the first frame), handler 0-3 frames ahead: no black, within 1.10 of iOS
  on the first frames.
- zm141-zm151 pass.

**Lens-cut parallax** (the subject shifts at the wide -> telephoto cut, zm153 frames 1974 -> 1989): not done in this
round. Done in camera-lens37 (the next section). The camera bridge passes no per-camera calibration (no `LENS_POSE_*` or intrinsics in
`runtime/bridges/camera`). The alternative, a coarse luma block match of the two frames around the cut, is new code on
the hub's frame path (a low-resolution match of the last outgoing and first incoming picture, then an offset eased to 0
over about 300 ms in `lens_hold_k`'s placement) and was not safe to write and test by 08:05.

Built as `out/camera-lens36` (H9ISP.mediacapture sha256 `d4afa5313245afb4...`, CDHash `493bcb55a18fc6213e8745fe9edd4d90d6e25b97`; H9ISP.gpuaddon `6188f6e74819d70c...`; cdhashes.txt `bc0fbf9577fdf08e...`), on camera-lens35. Host tests (Linux: reader 712, formats 15515 checks, m2m
32; Mac: device 95, lanes 46), 0 failed. **Not booted.**
- **Proof:** the 4x -> 0.5x and 4x -> 1x second frames within about 1.05 of iOS's crop (no `1.25`).

### zm151: the direct zoom in from the ultra wide, and the guarded wide's units (2026-12-12, camera-lens35; host-tested, not booted)

zm151 (camera-lens34; `out/session-logs/zm151`, `out/rec/zm151a`) confirmed several fixes:
- The 8x -> 1x is fine (`98 ms 1.00 (7.92x, crop 7.92, placed for 4.67 P)`).
- The 1x -> 4x is eased.
- No buffer drops in 15 switches, and the still pool's line is present.

Two issues remain:

- **0.5x -> 8x and 0.5x -> 4x direct showed the picture as a shrunken box on black** (`24 ms 1.09 (0.62x, crop 0.32,
  cam 2, forced); 90 ms 0.18 (0.73x, crop 0.94 ...); 130 ms 0.18 (0.97x, crop 1.22 ...)`).
  - iOS's crop of the telephoto jumps 0.32 -> 0.94 in a frame (2.9 times), more than the 1.7 times followed as a ramp,
    so it was eased at 9% a frame. What was shown stayed at 0.15-0.33 of the field iOS asked for. Once the HAL's
    picture narrowed (the wide's 1.06-2.90x), it was shrunk on black (out up to 2.1).
  - **Fix (camera-lens35, `ocf_master_place`):** this covers a zoom in of iOS's own (the zoom asked is tighter than the
    ease's) where the HAL's picture covers the field asked (`field x crop <= asked`). There the ease's floor is
    `OCF_COVER_IN` (0.95) of the field asked: a fast zoom at iOS's own steps instead of a box.
  - Boot argument `oneios-camera-cover-in=0` (`place.no_cover_in`) restores camera-lens34's behaviour. Line once:
    `lens: a zoom in of iOS's own shown at least 95% of the field it asks ...`.
  - Replay `replay_zm151` (the trace's crops and times, the ultra wide's and then the wide's own zooms): at least 0.95
    of the field asked on every frame. With the switch off: 0.15-0.33, out up to 2.1 (the phone's 0.18 box).
- **4x -> 0.5x (guarded wide): `103 ms 1.59 (6.28x, crop 7.03, placed for 3.65 P, own 2.90x)`.**
  - camera-lens34's strict bound compared the HAL's field with the last crop placed, taken in the units of the new
    master. At the tap that was the telephoto's 1.04 read in the ultra wide's units (0.59 for 4.47), so the first P
    frame was not strict (`placed for 7.01 P`).
  - **Fix:** the last field placed is kept in the wide's units (`last_field = zc x of_wide`). Replay `replay_drops` with
    the telephoto's 4.45x before the tap (`drop_pre_field`): strict from the first frame, within 1.10 of iOS on the
    first 3 frames.
  - **Not fixed:** the second frame (103 ms, after a 75 ms gap). There the model's own last zoom (the bound's centre) is
    itself ahead of iOS's crop. Bounding about iOS's last said crop instead put the picture wider than iOS in 11
    replays (zm141-zm146), so it is not in this build.

Built as `out/camera-lens35` (H9ISP.mediacapture sha256 `b58b70acae683fe7...`, CDHash `a9e053321cd1e0fa88998ed201fdcee9ed77918c`; H9ISP.gpuaddon `67f0c33a15ff8486...`; cdhashes.txt `b6c2b63232513d4d...`), on camera-lens34. Host tests (Linux: reader 712, formats 15509 checks, m2m
32; Mac: device 95, lanes 46), 0 failed. **Not booted.**
- **Proof lines:** the 0.5x -> 8x's frames at M 0.95 or more (no `0.18`), with `forced` on the first ones.
- The 4x -> 0.5x's first frame placed within a step of iOS's crop.

### zm150: the 8x -> 1x jump back, and the still's preview pool (2026-12-12, camera-lens34; host-tested, not booted)

zm150 (camera-lens33; `out/session-logs/zm150`, `out/rec/zm150a`): video at 4x fills the screen (the zm149 fix holds).
Two things went back:

- **8x -> 1x** (iOS's log 05:25:58): `27 ms 1.00 (9.01x, crop 9.01, placed for 8.57 P ...); 89 ms 1.61 (12.76x, crop
  7.92, placed for 4.02 P ...)`. On the recording that is x1.41 in, x0.48 out.
  - The frame has no `(handler ...)`, so the bound did not move the prediction: iOS's model was already 2 frames into
    the ramp (steps of 1.14-1.25). camera-lens33's 2 times its steps per frame predicted allowed a factor of 2 or more.
  - **Fix (camera-lens34):** where the HAL's picture holds `OCF_IOS_STRICT_ROOM` (1.3) times more field than the last
    crop placed (the lens guard's wide at 2.90x under 8x or 4x; set in `lens_hold_k`, `G->strict`), the prediction is
    kept within one of the model's steps of its last zoom, whatever the frames predicted. The lower bound is the same.
  - A crop placed a step too large there shows a step looser, never black.
  - Elsewhere (the HAL's picture no wider than the crop: zm141's 5x until the wide comes) camera-lens33's bound stays:
    a tighter bound there put black around the picture (zm141's replays, cover 0.69-0.92).
- **1x -> 4x first step x1.74** (frame 554): camera-lens33 took a change across a time with no frame as that many
  frames' steps. At the master change that followed iOS's first step of 2.54 times at once. That rule is reverted
  (camera-lens30's: a step over 1.7 times is a jump, eased); zm148 (camera-lens32) eased it (`17 ms 0.57`).
- **.5x -> 4x direct** (`29 ms 1.10 (0.62x, crop 0.22, ... forced); 96 ms 0.45 (1.00x, crop 0.51 ...)`): not a
  regression. zm148 (camera-lens32) has the same numbers (`30 ms 1.10 ... crop 0.22; 106 ms 0.45 ... crop 0.51`).
  - The crops are iOS's zoom over the telephoto's base (its ramp from the ultra wide's 1.0 to 7.63 of the group's), not
    mixed units.
  - The HAL stays on the ultra wide for 300 ms while iOS's steps are over 1.7 times a frame (a jump, eased 9% a frame).
    So what is shown lags wider than asked (0.45). Below the telephoto's own field the buffer is filled only in part.
  - Not changed in this round.
- **Video's 4x -> 1x** (05:27:22): `8 ms 1.00 (1.13x, crop 1.13, placed for 4.51 G, black: 39%)`, then 3.89 eased down
  over 300 ms. The video's zoom jumps (no ramp), the first frame was placed for the last said 4.51, and the jump was
  eased at 9% a frame. Not changed in this round.
- **Replays:** `replay_zm147` with `zm150_tele_wide` (the trace's crops). The handler 0-3 frames ahead: at most 1.02 off
  iOS, steps 1.007 of iOS's, no black. Unbounded: 1.59 off iOS (the 1.61 on the phone). Every replay sets
  `G->strict` as the plug-in does. zm141-zm149 pass.

**The still's preview pool** (zm149, the camera helper's diagnosis): 7 frames were dropped for want of a buffer. They
were the photo-mode preview pool (`Back_PrimaryScaler_BufferPool` 1800x1350, its bound 9) running dry during each
photograph: its GPU jobs (fences up to 413 ms) keep the graph's preview buffers longer.
- **Fix (camera-lens34, `share_streaming_cap`):** two lenses' bound (`OCF_SHARE_STREAMING`) while the still image
  coordinator is past Ready, and `SHARE_STILL_NS` (1.5 s) after it is Idle again, as after a master change (at most a
  lens's bound more, about 33 MiB).
- The coordinator's state comes from `OneiOSCamera.c` `say_transition` (`oneios_camera_still_busy`), past the 400
  lines' end too.
- Boot argument `oneios-camera-share-still=0`: the master's bound alone (camera-lens33); line once `lens: the group's
  one preview pool holds two lenses' buffers during a photograph and 1.5 s after it ...`.
- No host replay: plug-in glue, built and compiled by the Mac's device tests.
- **Proof on the next boot:** `0 frames dropped for want of a buffer` around the stills; the 8x -> 1x's first frames
  within a step of iOS's crop.

Built as `out/camera-lens34` (H9ISP.mediacapture sha256 `76ac6d783f6fafa7...`, CDHash `f38e452c838d4a2e8312fb410eaa2ce978485f9e`; H9ISP.gpuaddon `d2e8bee7aed6a967...`; cdhashes.txt `f73d1ac071eda2f0...`), on camera-lens33. Host tests (Linux: reader 712, formats 15506 checks,
m2m 32, lanes; Mac: device 95, lanes 46), 0 failed. The runtime is unchanged. **Not booted.**

### zm148 and zm149: the direct 4x -> 0.5x, and the video's 4x shrunk on black (2026-12-12, camera-lens33; host-tested, not booted)

zm148 (camera-lens32; `out/session-logs/zm148`): the 8x -> 1x follows iOS's ramp (`placed for 7.06 P` and `4.67 P` at
crops 9.01 and 7.92, shown 1.00). The direct 4x -> 0.5x did not (iOS's log 05:08:28): `96 ms 1.45 (5.76x, crop 7.03,
placed for 3.65 P ...)`, then `240 ms 1.62`, `266 ms 1.58`, `300 ms 1.56` on the ultra wide's first frames.

- The bound of camera-lens32 (4 times the model's last steps) let 3.65 through once the model moved (a step of 5% gives
  4 x 5% + 5% a frame, over 3 frames 2.1 times). And the handler's prediction stayed the lower bound the picture
  covers, so the picture was placed for 3.65 anyway.
- **Fix (camera-lens33, `ocf_ios_zoom_predicted`):** `OCF_IOS_PREDICT_FOLLOW` 2 (from 4). The lower bound is itself
  at most the bound under the crop placed for. The trace's `P` frames now say the handler's own value and the frames
  it was asked for: `placed for 7.26 P (handler 3.65, 2 on)` (a lasting tool).
- The 1.56-1.62 on the ultra wide's first frames is not a crop guess (`K`, within 3%). It is the ease: the wide's 2.90x
  (the lens guard) holds what is shown at 2.99 while iOS goes to 1.86 (in the wide's units), and the ease then
  catches up at most a tenth faster than iOS moves (camera-lens30). **Not fixed:** a catch-up of 12% a frame more
  closed it in 2 frames (1.56 to 1.39, then 1.21), but its steps are 1.12 times iOS's own and 49 replay checks of
  camera-lens30's rule fail. It needs the coordinator's word.
- The ease's step over a time with no frame (zm146's 56 ms at a master change) is now taken as the steps of the frames'
  time it spans (`OCF_EASE_FRAME_NS`), not a jump eased at 9% a frame.
- **Replay** (`replay_drops` with `zm148_uw`, the trace's crops a frame each 33 ms, the wide's 2.90x until 240 ms).
  - The handler 0-2 frames ahead, bounded: steps within iOS's, no black, settled within a frame. The 1.56 tail stays
    (`ios_ratio` < 1.65).
  - Unbounded: steps 1.21 of iOS's.
- The 1x -> 0.5x (`black: 99%`, 1.20-1.52 while the ultra wide comes late): the wide cannot show under its own field.
  Not cheap; not changed.

zm149 (camera-lens32; photos and video; `out/session-logs/zm149`, `out/shots/zm149`): video at 4x showed the guarded
wide's picture as a small box on black.

- At 05:14:52 the telephoto became the master. iOS's handler in the video graph is called without the applied zoom
  (`updateZoomModelForNextFrameWithPTS:captureID:`). That call feeds the said ring alone, so the model ring kept the
  photo mode's last zoom, 2.00 of the group's. The guess took the model's last zoom (the telephoto's crop 0.26) where
  iOS cropped 1.04. The hold line `its place 1 / 0.67, iOS's crop 0.26` shows it; so do `28 guessed, 28 placed for a
  crop more than 2% off` and `1.00-3.89 times the framing asked` for 1928 ms. The PrimaryScaler windows show iOS
  cropping 1.48 to 1.0.
- The recorded movie: not checked. It is cut from the same buffers, so it most likely shows the box too (a guess).
- **Fix (camera-lens33, `ocf_ios_zoom_guess_sent`):** the model is used only while it is fed with the crops: its
  newest frame no older than the said ring's newest. Otherwise the said ring's last steps are carried on.
- **Replay** (`replay_zm149`): placed for iOS's said crops, no black, at most 1.19 off iOS while the HAL's 2.90x is
  narrower than iOS's start, settled 1 frame after the ramp. With the stale model: placed for 0.26 where iOS crops
  1.04, 1.44 off iOS for 21 frames.

zm149's `HEIF to JPEG recode failed` (3 times, one a still): assetsd's ImageIO (`finalizeDestination`), making a JPEG
from the saved HEIC after the asset was created. The photos are in the library. Not ours to fix cheaply. A guess at
the cause: the JPEG encoder assetsd's ImageIO uses, not the capture plug-in's lanes.

- **Proof on the next boot:**
  - the 4x -> 0.5x without `placed for` far under its crop at its first frames;
  - `P` frames with `(handler X, N on)`;
  - video at 4x filling the screen: no `hold the HAL's picture at what iOS shows ... iOS's crop 0.2x`, the telephoto
    switch's crops `S`/`G` within 2%.

Built as `out/camera-lens33` (`H9ISP.mediacapture` sha256 `7e8ced0c740d19b1...`, CDHash
`f2cb9b99206d1d1da06c43e61990484159ca71fc`; `H9ISP.gpuaddon` `659dba5d4cf13e39...`, `H9ISP.gpuaddon.cdhashes`
`0439673412e423d2...`), with camera-lens32. Host tests (Linux: reader 712, formats 15151 checks,
m2m 32, lanes; Mac: device 95, lanes 46), 0 failed. The runtime is unchanged. **Not booted.**

### zm147: the handler's prediction ahead of iOS's crop at a zoom out's start (2026-12-12, camera-lens32; host-tested, not booted)

zm147 (camera-lens31; `out/rec/zm147a*`, `out/rec/zm147.{switch,crops,taps}.txt`, `out/session-logs/zm147`). Zoom ins
follow iOS's own ramp (1.48, 1.35, 1.26, 1.19 a frame at 1x -> 4x). The 8x -> 1x (iOS's log 04:53:00) did not:

- `26 ms 1.01 (9.13x, crop 9.01, placed for 7.87 P ...)`, `98 ms 1.61 (13.86x, crop 8.59, placed for 4.02 P ...)`, then
  `126 ms 1.00 (6.35x, crop 6.35)` and only `K` frames within 2-4%. The screen recording: x1.52 in, x0.45 out (frames
  867/870, 17.7 s).
- The handler's prediction (`P`, `-[BWZoomCommandHandler predictRampZoomFactorAfterNumberOfFrames:...]`) was 1.3 and 3
  frames ahead of iOS's crop (7.87 between the next crops 8.59 and 6.35; 4.02 past 4.22, 3 frames on). The shift is not a
  fixed count (the 72 ms gap between the two frames adds to it), so no frame index fixes it. The other zoom outs:
  4x -> 0.5x 7.01 P at 8.00, 8x -> 0.5x 15.15 P at 16.00 (the first frame, 6-14% ahead); with iOS's delay 0 the
  predictions of the zoom ins were 5-7% either side.
- **Fix (camera-lens32):** with iOS's delay (1 frame or more), each prediction is kept near the model's last zoom: each
  frame predicted at most `OCF_IOS_PREDICT_FOLLOW` (4) times the largest of the model's last 3 steps and
  `OCF_IOS_PREDICT_SLACK` (5%) more (`ocf_ios_zoom_predicted`). iOS's ramps start from rest (a first step of 5% in zm141
  and zm147), then grow (zm141's 1.11 to 1.47). The prediction stays the picture's lower bound (no black down to it).
  The guess (`G`) is the model's own last steps carried on already. Boot argument `oneios-camera-predict-bound=0`: as
  predicted (camera-lens31); line once `lens: the handler's prediction of iOS's crop kept within its model's own last
  steps ...`.
- **Replay** (`replay_zm147`, `tests/test_formats.c`): zm147's crops, iOS's delay 2, the first 2 frames 4 past the last
  said. Handler 2 frames ahead, unbounded: 14.61 shown where iOS crops 8.59 (1.70 off iOS, steps 1.65 of iOS's), the
  zm147 jump. Bounded, the handler 0, 1 or 2 frames ahead: at most 1.019 off iOS, steps within iOS's, settled 0
  frames after its ramp, no black. The zm141 replays (a handler that is right, the ramp's 1.47 step) unchanged.
- **Proof on the next boot:** no `placed for` with `P` far under its crop at a zoom out's first frames (8x -> 1x,
  4x -> 0.5x, 8x -> 0.5x); `screen-frames` without the x1.5 in / x0.45 out pair; the line above once.

Built as `out/camera-lens32` (`H9ISP.mediacapture` sha256 `04024ac29a803b20...`, CDHash
`6ee15397346f0b44562699baf8d05e8cb843ec31`; `H9ISP.gpuaddon` `e0ee65f22016a6e6...`, `H9ISP.gpuaddon.cdhashes`
`9be336ebd0acbd3c...`), with camera-lens31. Host tests (Linux: reader 712, formats 15145 checks, m2m 32, lanes; Mac:
device 95, lanes 46), 0 failed. The runtime is unchanged. **Not booted.**

### zm146: the zoom outs from the guarded wide began a frame too far on (2026-12-12, camera-lens31; host-tested, not booted)

zm146 (camera-lens29 with runtime-post25; `out/rec/zm146a`, `out/session-logs/zm146`; iOS's log holds 5 of the 13
switches).

- **What worked.** No switch dropped a frame for want of a buffer (camera-lens29's pool fix). The zoom ins (1 -> 4,
  4 -> 8, 0.5 -> 4, 0.5 -> 8) moved in steps of about 1.10.
- **The flaw, on every zoom out from the guarded wide at 8x or 4x.** The first changed frame jumped in by 1.25-1.30
  (screen frames 879 and 2138); 2-3 more frames went on in; then came a jump out of 0.62 or 0.51. The 8x -> 1x trace
  shows it:
  - `28 ms 1.24 (11.17x, crop 9.01, placed for 7.06, ..., own 2.90x)`, then `126 ms 1.12 (7.10x, crop 6.35, ...)`.
  - The frame's own zoom was 2.90 throughout, so the HAL's zoom metadata was right. The coordinator suspected that
    the metadata led the pixels; the trace does not show that.
  - The placement was off instead: placed for iOS's crop of a frame further on (7.06) where iOS still cropped 9.01.
- **The cause.** The frames past the last one iOS said were counted by time (and, since camera-lens29, less the frames
  we dropped). The new master's first frame came 56 ms after the switch (`the first frame given 56 ms after it`). That
  gap held no frame, but the count took it for a step of iOS's ramp, so the frame was placed for the model's zoom a
  frame or more too far on. The delay learned flipped between 0, 1 and 2 frames in this boot. This is a guess: those
  flips may be the same miscount seen from the other side.
- **The fix.** The plug-in keeps the times of the master's frames it gives iOS (`ios_sent`, once a frame time, in
  `lens_hold_k`). `ocf_ios_sent_ahead` counts the frames past the last said as those given since it, plus the frame
  placed, when the ring reaches back to it; otherwise the count by time stands. The camera-lens29 drop count becomes a
  special case. Switch: `oneios-camera-ios-sent=0` counts by time again (camera-lens30).
- **A lasting tool.** A frame of the switch trace placed for a crop more than 2% off now says how that crop was had:
  `placed for 7.06 K` (`S` said, `K` from iOS's delay, `P` predicted, `G` guessed).
- **Tests** (`tests/test_formats.c`):
  - `replay_drops` mode 2 (the frames given counted), on zm145's 4 drops, not noted, and on gaps with no frame at all
    (slot 0, the master change, and slot 3): steps at most 1.005 times iOS's, no black.
  - With camera-lens30's count (time less the drops noted), the gaps give a step 1.046 times over iOS's. The replay's
    ramp starts slower than zm146's (its first model step 0.91 where zm146's was 0.78), so the recorded 1.24 is
    larger.
  - `ocf_ios_sent_ahead` unit checks.
- **Proof on the next boot:**
  - no `placed for` far under its crop at the first frames of a zoom out from 8x or 4x (and its letter, if any);
  - `screen-frames` without the 1.25 in, 0.6 out pair;
  - the delay line stable at one value across the switches.

Built as `out/camera-lens31` (`H9ISP.mediacapture` sha256 `b36f629fa6def9ae...`, CDHash
`9b6ef2a28863303483fe776d901689b643dcc875`; `H9ISP.gpuaddon` `6cdd1ef3374fdf04...`, `H9ISP.gpuaddon.cdhashes`
`c8ae7fd94c328bc1...`), with camera-lens30. Host tests (Linux: reader 712, formats 14861 checks, m2m 32, lanes; Mac:
device 95, lanes 46), 0 failed. The runtime is unchanged. **Not booted.**

### camera-lens30: what is shown follows iOS's own ramp, an iPhone's animation (2026-12-12; host-tested, not booted)

The owner wants the iPhone's own animation, and iOS's per-frame zoom is that animation. The cap of 9% a frame
(`OCF_EASE_STEP`, camera-lens22) was ours, to hide the HAL's jumps. With it, zm145's 4x -> 0.5x took about 24 frames
where iOS's ramp takes 8, and the zoom shown was up to 2.85 times tighter than iOS's framing for about a second.

- **The change** (`ocf_zoom_ease_step`, `struct ocf_zoom_ease` `own` and `capped`):
  - **iOS ramps (its own zoom of the frame, `own`).** A frame in which iOS's zoom moves by a ramp's step (at most
    `OCF_EASE_FOLLOW_MAX` 1.7) may move what is shown by up to `OCF_EASE_FOLLOW` (1.10) times that step, in its log,
    and by at least 9%.
  - **Where the picture covers iOS's crop,** the shown zoom is iOS's own, frame by frame.
  - **Behind it** (the floor: the HAL's wider camera not there yet), it catches up at most a tenth faster than iOS
    moves.
  - **While iOS stands still,** the old ease of 9% a frame applies. A speed taken from iOS's ramp is not carried on.
  - **A larger change** (a jump of the selector's zoom, not a ramp) still eases at 9%.
  - **Switch:** `oneios-camera-lens-follow=0` gives the ease alone (camera-lens29). The new behaviour is on by default.
- **Tests** (`tests/test_formats.c`). Each replay now measures what is shown against what an iPhone shows (iOS's zoom
  of each frame): the largest ratio of the two; the largest step over what iOS's own step allows (1.10 times it, at
  least 1.09); and the frames from the end of iOS's ramp until what is shown is within 1% for good. The step checks
  are now against iOS's step: at most 1.005 times what it allows where the crops are known (1.01 with the delay
  learned from crops 0.4% off). The table below gives camera-lens30, then camera-lens29 (`REPLAY_CAPPED=1`):

  | Replay | Largest ratio to iOS | Frames to settle after iOS's ramp |
  |---|---|---|
  | zm145 direct 4x -> 0.5x, 4 drops (`replay_drops`) | 1.88 / 4.38 | 6 / 17 |
  | guarded 8x -> 1x (zm141's crops, `replay_guard`) | 1.05 / 3.15 | 0 / 9 |
  | zm143 8x -> 1x on the wide (`replay_ramp`, delay learned) | 1.04 / 3.15 | 0 / 9 |
  | zm141 8x -> 1x from the 5x, primed (`replay_zm141`) | 2.53 / 4.95 | 6 / 15 |
  | 1x -> 4.3x (`replay_switch`, iOS's own zoom) | 1.01 / 2.07 | 0 / 8 |
  | 8x -> 1x (`replay_switch`, iOS's own zoom) | 2.45 / 5.36 | 8 / 19 |
  | zm143 1x -> 0.5x, the ultra wide late (frame 14) | 1.83 / 1.83 | 10 / 10 |

  Where the ratio stays near 2, the HAL's wider picture comes late, and what is shown cannot go wider than it until
  then.
- **Proof on the next boot:**
  - the switch lines' `its picture: 1.00-X times the framing asked` with X near 1 where the HAL's camera is there
    (zm145: 2.85);
  - the frame-by-frame M (the trace's first number) back at 1.0 within a few frames of iOS's crop reaching its end;
  - `screen-frames` with a 4x -> 0.5x of about 8 frames, its steps as large as iOS's own (about 1.3-1.5) and no larger.

Built as `out/camera-lens30` (`H9ISP.mediacapture` sha256 `9d0ef67db192850e...`, CDHash
`cbdc335e89e139a151cca3a0a0e59d6a2c287dfa`; `H9ISP.gpuaddon` `9cae4aa5edf82809...`, `H9ISP.gpuaddon.cdhashes`
`c3a3d4711dc80d9f...`). Host tests (Linux: reader 712, formats 14848 checks, m2m 32, lanes; Mac: device 95, lanes
46), 0 failed. The runtime is unchanged. **Not booted.**

### zm145: the direct 4x -> 0.5x: frames dropped in the hand-over were counted as steps of iOS's ramp (2026-12-12, camera-lens29; host-tested, not booted)

zm145 (camera-lens28 with runtime-post25; `out/rec/zm145a-png`, `out/session-logs/zm145`).

- **The guard fix works.** At 4x the line was `the HAL's picture (2.90x of the wide) cropped 1.48`, 8x was tight, and
  2 -> 4 and 4 -> 8 zoomed in with steps of about 1.10.
- **The tapped order exposed a direct 4x -> 0.5x** (screen frames 845-935). The 4x picture stayed up to frame 857,
  frame 861 jumped in by 1.52, frame 865 jumped out by 0.43 to about 2x, and then the zoom eased down to the ultra
  wide.
  - The switch line: `4 frames dropped for want of a buffer (the last by Back Ultra Wide Camera PrimaryScaler, the
    group's one pool at its bound 9), 7 late`.
  - The trace: `101 ms 1.84 (7.92x, crop 7.62, placed for 3.65, ...)`, then `131 ms 1.11 (3.51x, crop 5.64, ...)`.
- **The cause.** `ocf_ios_zoom_guess` counts the frames past the last one iOS said by their time.
  - iOS's model and its crops step once per frame it gets. A frame dropped for want of a buffer is no step.
  - With 2 frames dropped before it, the frame at 101 ms was placed for the model's zoom 2 frames too far on: 3.65
    where iOS cropped 7.62. Its picture was 2.1 times too tight, and the next frame was right again.
  - The 1x -> 0.5x switches dropped nothing and had no such frame.
- **The fixes:**
  - **Dropped frames are not counted.** The plug-in keeps the times of the master's preview frames dropped for want of
    a buffer (`ocf_ios_drops`, from `deliver_locked`). `ocf_ios_zoom_guess_drops` counts the frames since the last said
    at the frames' own period (the last two said, less the drops between them) and takes the drops off.
  - **A switch gets two lenses' buffers.** The group's one preview pool holds two lenses' buffers for 2 s after a
    master change (`SHARE_SWITCH_NS`), even when the master streams alone (zm145's video mode: 1 lens, bound 9). This
    covers iOS still holding the old master's frames while the new master's come. The buffers made then stay in the
    pool: at most a lens's bound more, about 33 MiB at 1800x1350 (a guess from the buffer size). The rollback is
    `oneios-camera-share-lenses=all`, which counts every lens.
  - **The `0.00x` line.** `the HAL's picture (0.00x of the wide) whole` came at a stream's first frames, before any
    zoom was sent (the frames were whole, as they should be). It now reads `the HAL's picture whole (no zoom sent to
    the HAL yet, its field not known)`.
- **Left as it is: the ease.** After the jump, the zoom shown lagged iOS's for about 1 s (`2.85 times the framing
  asked`).
  - iOS ramps 4.5x -> 0.56x (8 times) in about 8 frames, and the screen moves at most 9% a frame: about 24 frames
    (800 ms at 30 fps), longer with late frames.
  - That is the price of steps of at most 1.10. Following iOS's own ramp would mean steps of about 1.3.
- **Tests** (`tests/test_formats.c`):
  - `replay_drops`: the ultra wide the master from the tap, iOS's crop 8.0 -> 1.0 over 8 of the frames it gets, the
    wide's 2.90x for 5 of them, 4 frames dropped (slots 1, 2, 4, 6), iOS's delay 1-2, said 1-2 frames behind. The fix
    gives steps of at most 1.09, no black and the end at 0.563. Counting by time (camera-lens28) gives a step of 1.87:
    the frame placed for 4.14 where iOS cropped 7.32, as zm145 recorded.
  - `ocf_ios_drops_between` unit checks.
- **Proof on the next boot:**
  - a direct 4x -> 0.5x (or 8x -> 0.5x) trace with no frame `placed for` less than about 0.9 times its crop;
  - `screen-frames` without the 1.5 in and 0.43 out pair;
  - the switch's line with fewer or no `frames dropped for want of a buffer`;
  - no `0.00x` line.

Built as `out/camera-lens29` (`H9ISP.mediacapture` sha256 `0b7db89b820a1de4...`, CDHash
`fd1dbe55ee7b44b964c4bc70cb6298c79ec615e4`; `H9ISP.gpuaddon` `24aca2a84de7811f...`, `H9ISP.gpuaddon.cdhashes`
`ae203961e9eead49...`). Host tests (Linux: reader 712, formats 14845 checks, m2m 32, lanes; Mac: device 95, lanes
46), 0 failed. The runtime is unchanged (post25 runs it). **Not booted.**

### zm144: the lens guard's 2.90x cropped to 4x and 8x at rest (2026-12-12, camera-lens28; host-tested, not booted)

zm144 (camera-lens27 with runtime-post25; `out/rec/zm144a-png`, `out/session-logs/zm144`).

- **What the recording showed.** 1x -> 4x eased well up to about 4x (frames 558-629). At frame 630 the picture jumped
  out by 0.668 and stayed there: the steady "4x" was the HAL's 2.90x, uncropped. At "8x" (frames 700-884) the picture
  was the same 2.90x. 8x -> 1x began with that picture, then a step of 3.39 times in when the ramp started (frame 894).
  That step was zm143's "flash". zm143 had the same jump (frame 603, 0.669).
- **The cause.** `ocf_zoom_field` learns the HAL's limits from frames whose zoom stays short of the one asked. The guard's
  cap (the wide at 2.90x, 4.30x asked) was learned as the HAL's upper limit (`lens: the HAL's zoom ends at 2.90x of the
  wide (4.30x was asked, physical camera 5): its picture there is taken for the field asked`). A frame at a limit had
  the field asked, so the telephoto took the 2.90x picture as its own 4.30x (`the HAL's picture (4.30x of the wide)
  whole, 1.00`) and did not crop it. Before the limit was learned (6 frames), each frame's field came from its own zoom
  and was right. That is why the ramp looked good and the jump came after it.
- **The fix.** At the upper limit a frame keeps its own field, the asked field times shown over asked, and the rest is
  a digital crop: 1.48 at 4.30x, 3.11 at 9.01x. The lower limit is unchanged: 0.56x asked, 0.60x given, the field
  asked, because a wider picture cannot come from a crop. The limit line now says `its picture there keeps its own
  field, the rest cropped from it` at the upper end.
- **Tests** (`tests/test_formats.c`):
  - `ocf_zoom_field`: 100x asked with the HAL at 30x gives 30. The guard's 2.90x for 4.30x and for 9.01x stays 2.90
    over 60 frames each.
  - `replay_guard`: iOS at 4.30x on the telephoto for 60 frames, its ramp to 9.01x over 15 frames, 60 frames there,
    then 8x -> 1x on the wide with zm141's crops. The wide is at 2.90x throughout, then at 1x from the sixth frame of
    the switch. The field goes through `ocf_zoom_field` as in the plug-in, and the screen is computed from the true one.
    Results: 4.30 and 9.01 shown at rest with no step, the ramp and 8x -> 1x at most 1.09 a frame, no black, nothing
    forced. With camera-lens27's rule the replay gives what zm144 recorded: 2.90 at both, a 1.48 step at rest and 3.1
    at the switch.
- **Proof on the next boot:**
  - `lens: Back Telephoto Camera's frames: the HAL's picture (2.90x of the wide) cropped 1.48` at 4x (3.11 at 8x),
    and no `(4.30x of the wide) whole`;
  - the switch trace's frames at rest at `own 2.90x` show 4.30 or 9.01;
  - `screen-frames` without the jump out after 1x -> 4x, a different picture at 8x than at 4x, and 8x -> 1x steps of
    at most about 1.10 from its first frame.

Built as `out/camera-lens28` (`H9ISP.mediacapture` sha256 `733e0b002842f13d...`, CDHash
`e2b2af5880cc7d885daeb9d5433621a41b4ff10e`; `H9ISP.gpuaddon` `150cac948f937a14...`, `H9ISP.gpuaddon.cdhashes`
`f8cdeca1258bd0aa...`). Host tests (Linux: reader 712, formats 14837 checks, m2m 32, lanes; Mac: device 95, lanes
46), 0 failed. The runtime is unchanged (post25 runs it). **Not booted.**

### zm143: the delay learned from crops a little off the model's; a known crop's bound where the wide fills the buffer (2026-12-12, camera-lens27; host-tested, not booted)

zm143 (camera-lens26 with runtime-post25; `out/rec/zm143a`, `out/session-logs/zm143`).

**The lens guard works.** The `lens guard: keeps out the 3x ...` line was there, and so was `kept the wide at 4.30x (the HAL
given 2.90x ...): ISO 4085 here, the 3x would need 15523`. The HAL's zoom never went past 2.90 (`[SAT_DBG]`
0.60 -> 2.90), and 1x -> 4x had no parallax cut. Two flaws were left.

- **8x -> 1x: coarse steps on the wide alone** (`screen-frames` 865-925: x3.69, then 0.76, 1.29, 0.78 and 0.79). The
  trace placed each frame for a crop lower than iOS's: 7.87 for 9.01, 4.67 for 7.92, 2.38 for 3.66. Its crops were
  14 predicted and 17 guessed, with the delay `0 frames` kept from before (`delay learned last kept (0 frames)`, 3
  times). iOS's crops were a frame behind its model, but they matched no model zoom within 0.1%, so the delay was never
  learned again.
- **1x -> 0.5x the second time: black at 84-97% of the width for 4 frames.** The ultra wide was 282 ms late. The
  crops were all `from iOS's delay (1 frames)`, but one frame long: the wide was placed for 1.88 where iOS cropped
  1.66, and for 1.70 where it cropped 1.47.
- **The fixes:**
  - `ocf_ios_delay_match` takes the nearest model zoom within 1.5% when it is clearly nearer than any other (the
    second at least twice as far, and 0.5% or more off). It used to need a unique match within 0.1%.
  - A known crop carries a bound: the crop of a delay a frame shorter (the model's next zoom, or its last step
    carried one frame on). `ocf_ios_place_lo` gives `ocf_master_place` that bound only where it reaches the buffer
    whole (under 1), so the wide fills the screen until the ultra wide comes. A known crop's whole bound held the
    telephoto's frames 1.33 times too tight in the zm141 replays.
- **Tests** (`tests/test_formats.c` `replay_ramp`):
  - zm143's 8x -> 1x: zm141's crops, on the wide at the HAL's 2.90x, then at 1x.
  - Its second 1x -> 0.5x: the trace's crops at 33-259 ms; the frames between them and the ultra wide's field 0.55
    are guesses.
  - Each with iOS's delay 0-2 and the plug-in's delay learned, learned from crops 0.4% off the model's after starting
    a frame long, or kept wrong by 0-3 frames.
  - Learned: steps at most 1.09 and no black on both. Kept wrong: no black, and 8x -> 1x steps of 1.22-1.44, as the
    recording showed.
- **Not explained: the flash at the 8x -> 1x tap.** Screen frames 858 and 862 show the wide's framing. The screen
  repeated one picture from 14.5 s up to them. The plug-in's trace starts at 26 ms with iOS's crop 9.01 on the wide at
  2.90x. None of its frames was placed or shown at about 1x, so those two screen frames came before the trace or from
  elsewhere. A next boot's switch trace and recording, side by side, are needed to place them.
- The delay-0 case is right: with 0 frames, no crop is known ahead, and each one past the last said is the handler's
  prediction.

Built as `out/camera-lens27` (`H9ISP.mediacapture` sha256 `5f70400edb65ab48...`, CDHash
`616024622c9d369e4982c0679aad6e34a8d7a072`; `H9ISP.gpuaddon` `3b52169b09f4ea4c...`, `H9ISP.gpuaddon.cdhashes`
`6303783b22f95eaa...`). Host tests (Linux: formats 14713 checks, m2m 32, lanes; Mac: device 95, lanes 46), 0 failed.
The runtime is unchanged (post25 runs it). **Not booted.** Proof on the next boot:
- fewer or no `delay learned last kept` lines, and `K from iOS's delay` or `P predicted` with few placed more than 2%
  off iOS's;
- 8x -> 1x's screen steps at most about 1.10;
- no `BLACK` in 1x -> 0.5x's trace, and `screen-frames` without black.

### zm142: the lens guard capped the HAL but the 3x still came; the delay learned last kept in a ramp (2026-12-12, camera-lens26 with runtime-post25; host-tested, not booted)

zm142 (camera-lens25, runtime-post23; `out/rec/zm142a`, `out/session-logs/zm142`).
- **Black around the picture: much less.** 27 frames had it, the narrowest at 94% of the width (zm141: 76-78%). The
  `lens: iOS crops each frame by the zoom it computed N frames before` lines were there (N 0, 1 and 2).
- **The 8x -> 1x switch was slow.** Its trace said 79 frames in 2710 ms, steady from 1731 ms, with screen steps of
  1.42 and 0.63 (`screen-frames` 875-908). Its crops: `1 said, 0 from iOS's delay (-1 frames ...), 0 predicted, 63
  guessed`, and 11 placed for a crop more than 2% off iOS's.
  - **The cause.** iOS's crop matched none of its model's zooms in 3 frames of the ramp, so the delay was dropped
    (-1). A delayed frame without a delay is not asked of the handler, so each crop was guessed from the last steps:
    placed for 9.01 where iOS cropped 7.92, 5.09 for 5.58, 4.90 for 3.66.
  - **The fix.** `oneios_camera_ios_zoom_frame` now keeps the delay learned last when the matches stop, and says so
    (`lens: iOS's crop equals none of the zooms its model computed (3 frames in a ramp): the delay learned last kept
    (N frames)`). The crops past it are then the handler's, as in the replays with the delay learned before the switch
    (`replay_zm141`, primed: cover 1.00, steps at most 1.09).
  - `ocf_ios_zoom_guess`: a delay longer than the model ring asks the handler one frame on. Before, `ahead - delay` wrapped
    round to about 4 billion frames.
- **The 3x still came at 1x -> 4x and 0.5x -> 4x** (frames 627 and 1631, the parallax jump), with no `lens: kept` line.
  The guard had capped: `hal: camera 0 zoom 3.20` at each 4x tap, the 3x camera (`cam 6`) running at `own 3.20x`. The
  HAL started the 3x anyway, either from Samsung's jump target that came with the zoom (`zoomJumpTargetRatio` 3.20,
  `transientAction` 1) or because 3.20 is above the 3x's own ratio. The line was missing because a change was only said
  when the zoom asked then was above the cap (it was at 1x), and a lens button capped later said nothing.
  runtime-post25: see `runtime/bridges/camera/README.md`, "The lens guard".

Built as `out/camera-lens26` (`H9ISP.mediacapture` sha256 `1350ac476e981489...`, CDHash
`217da5b7978229dcf72951d780942416057b5b75`; `H9ISP.gpuaddon` `2a13e45fd4779669...`, `H9ISP.gpuaddon.cdhashes`
`05ea6b8cc1b6d12e...`; `liboneios-avgestalt.dylib` unchanged). Host tests (Linux: formats 14603 checks, m2m 32, lanes;
Mac: device 95, lanes 46), 0 failed. runtime-post25 is `out/runtime-post25` (8f516dc2: xnuhost sha256
`62db96b222df33dd...`, `oneios-camera` `4d8040ed6539d6ca...`; xnuhost and the ctl tools differ from post23 only by
the host row's caps; onecamera 82 tests, clippy on the host and for Android). **Not booted.** Proof lines on the next boot:
- `lens guard: keeps out the 3x (the HAL given at most 2.90x) ...` once; with the plant near, `lens: kept the wide at
  4.00x (the HAL given 2.90x, the rest cropped): subject at 0.27 m (3.70 D ...)` or `...: ISO N here ...`, `hal:
  camera 0 zoom 2.90`, no cut to the 3x in the trace (`own 2.90x`, the wide's camera) and none in the screen recording;
- in 8x -> 1x)'s trace, `K from iOS's delay` and `P predicted` with few `guessed`, and no step past about 1.10;
- a `lens: iOS's crop equals none ... the delay learned last kept` line in a ramp.

### zm141: no black around the picture in a zoom out's ramp; the 3x and 5x kept out of the HAL for a near subject or low light (2026-12-12, camera-lens25 with runtime-post23; host-tested, not booted)

zm141 (camera-lens24, the screen recording) had two flaws left. 8x -> 1x showed black around the picture in frames
832-848 before the cut (88% and 78% of the width), and two other switches showed 95-96%. At each cut the picture moved
sideways and up or down, softened, and got darker.

- **The black: the cause.** In zm141 iOS ran its handler's delayed mode
  (`updateZoomModelAndAppliedZoomFactorForNextFrameWithPTS:captureID:delayedISPAppliedZoomFactor:`). In CMCapture
  24B156 that call returns the model's zoom for the next frame. The zoom the preview crops by (the applied one) comes
  from `BWZoomDelayBuffer zoomRequestForISPAppliedZoomFactor:...`, a ring of the model's zooms that gives back the
  one from `currentZoomDelay` frames before. So iOS's crop of frame n is the model's zoom of frame n - D. camera-lens24
  had no crop said for the frames placed ahead: at rest it carried the last one (9.01), and in the ramp it extrapolated
  the log rate past iOS's (placed for 6.44 where iOS cropped 4.86). A wider crop than the placement's showed past the
  picture's edge.
- **The fix.** `OneiOSCaptureDevice.c` keeps the model's zoom of each delayed call in a ring (`ios_model`) and learns D
  where the applied zoom equals exactly one of its last 9 model zooms (`ocf_ios_delay_match`, the older one there and
  different; three misses while it changes: not known). A frame placed ahead by A frames then has its crop known when
  A <= D: the model's zoom of D - A frames before (`OCF_IOS_KNOWN`). Further ahead it is predicted by the handler, or
  guessed from the model's newest zoom. Every crop not said or known also carries a lower bound (`ocf_ios_zoom_floor`:
  the target reached at most 8% a frame, `OCF_IOS_GUESS_SHARE` 0.92). `ocf_master_place` takes that bound (`z_lo`) and
  never places the picture smaller than a crop of it would show whole: the zoom shown lags iOS's ramp for 2-4 frames,
  and the 9% ease catches up after the cut.
- **Lines (lasting):** `lens: iOS crops each frame by the zoom it computed N frames before (BWZoomDelayBuffer): ...`
  (once a second at most, when D changes; `lens: iOS's crop equals none of the zooms its model computed: ...` when it
  is lost). Each switch's trace has a new second line: `hub (camera N): lens switch to X, its crops when placed: S said,
  K from iOS's delay (D frames; -1: not known), P predicted, G guessed, U not known (the selector's); F placed for a
  crop more than 2% off iOS's`, and a frame placed for a crop more than 2% off iOS's own says `, placed for Z`.
- **Tests** (`tests/test_formats.c` `ios_ramp`): the delay match (a lone entry gives no delay), the floor, the guess's
  kinds; zm141's 8x -> 1x replayed (iOS's applied zooms 16 -> 2.0 of the trace, the 3x's field 9.01 to the cut, then
  the wide's). Placed as camera-lens24 did, the picture covers less than 92% of the width (black, as the recording).
  With the delay learned and the handler there, it covers 99.5% or more, steps at most 1.095 (1.16 when placed further
  ahead than D + 1). At the first switch, before D is learned, with the handler: at least 98%, steps at most 1.25.
- **The cut: the 3x and 5x kept out for a near subject or low light (runtime-post23).** The camera helper's read-only
  diagnosis of zm141: the shift at each cut is parallax. The test scene was a plant 25-30 cm away. The 3x focuses from
  40 cm and the 5x from 80 cm, so both were out of focus there (the softening). In that light they also got about 2
  stops less (ISO/N^2: the 3x 0.26 of the wide's light), hence the darker picture. Samsung's Camera app does not cut
  there (zm-sam2: the wide stays master at 3.00x). runtime-post23's lens guard caps the ratio the HAL gets below a
  lens's cut while that is so, and the plug-in crops the rest (`lens_place`, k < 1).
  `runtime/bridges/camera/README.md`, "The lens guard".

Built as `out/camera-lens25` (`H9ISP.mediacapture` sha256 `84207be5932ca326...`, CDHash
`9cdcabc18a9ad44d7708679bc2b74c2f1990903f`; `H9ISP.gpuaddon` `73ebe3e1b13d156d...`, `H9ISP.gpuaddon.cdhashes`
`7be3a5713d97da3c...`; `liboneios-avgestalt.dylib` `cddc4f4648a3842f...`); host tests (Linux: formats 14602 checks,
m2m 32, lanes; Mac: device 95, lanes 46), 0 failed. **Not booted.** Proof lines on the next boot: the `lens: iOS crops
each frame by the zoom it computed N frames before` line; in 8x -> 1x's trace `K from iOS's delay` with K the most and
no `BLACK` in the head line; with a near subject, `lens: kept the wide at ...x (the HAL given 3.20x, the rest
cropped): subject at 0.27 m, the 3x focuses from 0.40 m` in `xnuhost.log` and no cut in `phone camera sat`; and the
screen recording (`screen-frames`) with no black frame.

### zm140: the screen recording's four jumps were iOS's own zoom ramp, placed for its target (2026-12-12, camera-lens24; host-tested, not booted)

zm140 (runtime-post21, camera-lens23, photo mode, taps .5 -> 1 -> 4 -> 8 -> 1 -> .5 -> 4 -> 1; the recording
`out/rec/zm140a`, the logs `out/session-logs/zm140`) was the first switch seen on the screen rather than in the plug-in's
own numbers. The picture lines said 1.09-1.10 at most; the recording showed four flaws: 1x -> 0.5x and 8x -> 1x
jumped in at the first frame (1.8 and 7.8 times on the screen) and then zoomed out 10-35% a frame; 4x -> 8x showed the
3x camera's picture at 54% of the screen's width with black around it, growing back over six camera frames; 1x -> 4x
stepped 1.12 in, 0.92 back, then 1.25.

- **The cause.** iOS does not jump its zoom at a lens button. Its stream selector (`oneios_camera_ios_zoom`, the only
  zoom the plug-in followed) is given the target at once, so the lens choice is made early, but the preview crops each
  frame by the zoom `BWZoomCommandHandler` ramps for that frame's time, 200-500 ms from the old zoom to the target.
  `lens_hold_k` placed every master frame for the target's crop: on a zoom out the new master's first frames (the old
  camera's picture, held at 1.03 times what iOS shows) were cropped again by iOS's ramp from the old zoom (1.78 at
  0.5x, 9 at 1x from 8x), and our 9% ease then ran on top of iOS's ramp (8x -> 1x: 25-35% a frame); on 4x -> 8x the 3x
  picture was placed at 1/2.04 of the buffer for a crop of 2.10 that iOS reached 300 ms later. The trace computed what
  is shown with the same target crop, so it agreed with itself and not with the screen. (The camera helper's read-only
  diagnosis came to the same cause.)
- **The fix: each frame placed for iOS's own zoom of it.** `OneiOSCamera.c` wraps `BWZoomCommandHandler`'s per-frame
  calls (`updateZoomModelForNextFrameWithPTS:captureID:`, which returns the fudged zoom when it changes, and the
  `...AndAppliedZoomFactor...:delayedISPAppliedZoomFactor:` twin) and `-[BWFigVideoCaptureDevice
  zoomCommandHandler:didApplyZoomFactor:zoomFactorWithoutFudge:...]` (the fudge), and keeps the handler (retained)
  for its own `predictRampZoomFactorAfterNumberOfFrames:settingZoomFactorOfInterest:` (0 for the zoom of interest: a
  read under its lock). Signatures read from CMCapture 24B156 (a float return; the frame time a pointer to a CMTime;
  the capture ID an int). `ocf_ios_ramp` (`oneios_camera_formats.c`) keeps the zoom iOS computed for each frame time,
  96 of them. `ios_zoom_for` gives a master frame (by its PTS as iOS gets it) the zoom iOS said for that time, else
  the handler's prediction that many frames ahead (unfudged), else (no handler) the last steps carried on, else 0: not
  ramping, the selector's zoom as before (and the pinch rule). `ocf_master_place` (the easing branch of
  `lens_hold_k`, now plain C) makes what is shown follow what iOS shows of that frame (the lens's field x iOS's zoom,
  below 1 too in a zoom in's ramp) at most 9% a frame and never wider than the HAL's picture, and places the picture
  for iOS's real crop C of the frame (none below 1): OUT = K x OF_WIDE x C / S. A zoom in's master (the 3x under its
  base) shows its buffer whole as before. The HAL's zoom still goes to the target at once (the selector's), so the HAL
  changes camera early; only the placement follows the ramp. Rollback `oneios-camera-ios-ramp=0` (the selector's zoom
  only, camera-lens23). Lines: `lens: iOS's zoom ramp followed: the frame calls wrapped and ..., the applied zoom
  wrapped, the prediction asked` and `lens: iOS's own zoom followed frame by frame ...`, once.
- **The trace measures the screen.** Each traced frame keeps its PTS, its buffer's field (the picture's over its
  place) and the picture's; when the line is said (a second after the switch) each is shown under iOS's own crop of
  that frame from the ring (`crop Z`; `crop Z?` when iOS had not said it, the crop it was placed for), the first step
  from the last master frame before the switch measured the same way. A frame whose picture does not fill the screen is
  said with `black: P%` (its share of the width), and the head line counts them: `...; the screen's largest step
  between two frames S times (from the frame before the switch on; iOS's own crop in K/N); BLACK around the picture
  in N frames (its width as little as P% of the screen's); ...`.
- **Tests** (`tests/test_formats.c` `ios_ramp`): the ring (a frame time said, ahead by N frames, the same time said
  twice, the last step's rate not past the target, aged out after 96); and zm140's switches replayed with iOS's ramp
  (smoothstep in log) as the crop the screen applies and the HAL's fields of the zm140 trace: placed for the target
  (camera-lens23) they reproduce the recording (1x -> 0.5x 1.83 times at the first frame, 8x -> 1x 9.3, 4x -> 8x the
  picture at 49% of the width); placed for iOS's own zoom the largest step on the screen is 1.09, no black, 0 forced,
  and the ends 0.563, 9.01, 1.00 and 4.30; with only the ring's extrapolation (no handler) at most 1.13 and 96.9% of
  the width at the ramp's first frame.
- **Seen in the recording, not fixed here:** 1x -> 4x's cut to the 3x camera (frame 576, 551 ms) moves the picture
  sideways and softens it (the two cameras' centres differ; the scale changes little): the 3x camera's offset from the
  wide's, which iOS's stitcher registers on an iPhone.
- **`screen-frames`** (`tools/oneios-tool`): the search covers 11 times either way (a zoom out measured the other way
  round), a step at the search's edge, under a fit of 0.2 or with black in the region is printed `-` and counted, and
  each frame's share of the width the picture covers is a column (`black` in the flags). zm140a read again: 849 x7.77
  (8x -> 1x), 1038 x1.80 (1x -> 0.5x), black in 13 frames (677: 54% of the width).

Built as `out/camera-lens24` (`H9ISP.mediacapture` sha256 `38b9314291fe81af...`, CDHash
`fca4d7d20dc5177a8ce7a1427156d471394e9af7`; `H9ISP.gpuaddon` `4676b9ee42fa6856...`, `H9ISP.gpuaddon.cdhashes`
`d8965a2b5a1fcc8c...`); host tests (Linux: formats 11637 checks; Mac: device 95, lanes 46), 0 failed. The runtime is
unchanged (post21 runs it). macOS's CMCapture has no `BWZoomCommandHandler`: the wrappers are first run on the phone.
**Not booted.** Proof lines on the next boot: the two `lens:` lines above; the switch trace's head line with `iOS's
own crop in N/N` and no `BLACK`; the frame lines' crops without `?`; and the screen recording's steps at most about
1.10 with `screen-frames` saying no black frame.

### zm136-zm137: the last forced step, a camera's widest field learned at the cut; the frame lists whole; a lens edge without a master change measured (2026-12-12, camera-lens23; host-tested, not booted)

zm136 (runtime-post19b, camera-lens22) and zm137 (runtime-post22, camera-lens22; `out/session-logs/zm136`, `zm137`):
the picture lines' largest step of what is shown 1.09-1.10 in every switch, 0 frames forced, but one: the 0.6x -> 4.3x
lens button, which went ultra-wide -> wide (476 and 441 ms after the zoom) -> telephoto (755 and 694 ms) and had one
frame forced, 1.20 times (zm136) and 1.31 (zm137).

- **The cause.** `ocf_sensor_field` keeps a frame's field within the widest its camera was seen to give, learned from
  30 steady frames (camera-lens21: the HAL says 0.60x one to three frames before its camera changes on a zoom out). The
  telephoto had only been seen steady at 4.30x (the 1x -> 4.3x and 9x -> 4.3x switches before), so 4.30x was taken for
  its widest; the frames of the 0.6x -> 4.3x zoom's cut to it say about 3.3x (the host's line: an 11.4% step from the
  wide's last frame), and were placed as 4.30x: the floor jumped past the ease. The PrimaryScaler lines show it: the
  window of the HAL's picture grew 984 -> 1590 of 1920 over the wide's frames (the ramp catching up with the ease)
  and then 1920 whole at the telephoto's first frame (1920/1590 = 1.21).
- **The fix** (`ocf_sensor_seen`): at the frame where the HAL changes its camera with a field not wider than the frame
  before's (a zoom in, or a zoom out's target), that field is one the new camera gives: its learned widest comes down
  to it. Only a camera already learned is lowered; a frame on the same camera teaches nothing this way, so the zoom
  out's early 0.60x on the wide is still held at 1.00x. Tests (`tests/test_formats.c`): the telephoto learned at
  4.30x, then the cut at 3.3x gives 3.3x and the next frame 3.6x; a zoom out's 1.00x on the telephoto stays at its
  base, the wide's 1.00x first frame is its own; 1x -> 0.6x as before.
- **The frame list was cut.** `lens switch to X, its picture: ...` carried its frames in the same line, and
  `oneios_camera_say` writes 512 bytes: zm136 and zm137 gave three frames, so the forced one could not be named. The
  frames now follow in lines of their own, three to a line (`hub (camera N): lens switch to X, its frames K/L: T ms M
  (Wx, crop Z, cam P F mm, own Rx, Y y[, forced]); ...`), up to 30 said (the first, each forced one, each where the
  camera, what is shown by 10% or the luma changes), and the head line ends `; N frames, K said their own zoom; S said
  in L lines`.
- **Two of zm137's eight taps had no switch line.** 4.3x -> 9x keeps the telephoto as iOS's master (iOS crops it 2.10;
  the HAL changes its own camera 6 -> 7, 284 ms after the zoom), and the switch window opened only at a master change:
  its frames were not measured. The last tap (4.3x -> 1x, 02:07:2x) is not in the pulled log: `pull-log` beside the
  open session read the store's newest checkpoint, which ended at 02:07:09 (the host's line for it is in
  `zm137-xnuhost.log`: the cut 321 ms after the zoom). Now a zoom sent to the host that passes a lens edge (1x, 3x,
  5x) with no master change in the last 300 ms opens the window too, named `X, the HAL's camera at Zx`; a master change
  that follows re-opens it under the master's name.

Proof lines for the next boot: the 0.6x -> 4.3x switch's `its picture: ... the largest step ... 1.09-1.10 times ...
0 frames forced`, its `its frames K/L` lines with the cut to `cam 6` at about 3.3x and no `forced`; a `lens switch to
Back Telephoto Camera, the HAL's camera at 9.01x` set of lines for 4.3x -> 9x. Not booted. Built as `out/camera-lens23` (`H9ISP.mediacapture` sha256
`55ebe0e948acf423...`, CDHash `ed41b93f6dfbebc07814acc184c21e6d3edb1445`; `H9ISP.gpuaddon` `59fc6b6668be7efa...`; the Mac's
`host-mac.sh`: lanes 46, device 95, 0 failed; here `tests/host.sh`: formats 11436, reader 712, m2m 32, 0 failed), with
`out/runtime-post21` (7c00aa93: xnuhost `5470d2b90d1817bd...` with the screen recorder, `oneios-camera` unchanged
`a4ff6a87...`).

### zm134: what is shown eased at most 9% a frame through every zoom change, a zoom in included; the picture line's first step (2026-12-12, camera-lens22 with runtime-post19; host-tested, not booted)

zm134 (`runtime-post17`, camera-lens21, `camera-zoom-style=samsung`; `out/session-logs/zm134`). The host's lines
(`hal: zoom A -> B: ...`): 0 frames dropped in every switch; 1x <-> 0.6x at most 9.3% a frame (the cut 1.5-4.6%);
1x <-> 4.3x 28.8% a frame just before the cut and 21-27% at the cut; 9.01x -> 1x 801% in one frame. The picture lines:

| Switch | What is shown, frame by frame | The largest step the line gave |
|---|---|---|
| 1x -> 0.6x | 1.03x held 280-310 ms (the wide's last picture), then 0.88, 0.80, 0.68 ... | 1.19-1.21 |
| 0.6x -> 1x, 1x -> 4.3x | 1.00x and 4.30x from the new master's first frame | 1.00 |
| 4.3x -> 1x | 4.43x held 368 ms, then 4.28, 3.65, 2.42 ... | 1.83 |
| 9.01x -> 1x | 9.28x held 246 ms, then 7.61, 4.48, 2.16 ... | 2.07 |

- **A zoom in jumped, and the line did not see it.** iOS jumps its own zoom at a lens button: its stream selector went
  1.775 -> 7.634 (1x -> 4.3x of the wide) in one decision and made the telephoto the master at once, with its crop
  1.00. The placement then cropped the HAL's picture (still the wide's 1x, ramping) to 4.3x from the new master's first
  frame: a 4.3 times step between the old master's last frame and the new one's first, which the line, starting at the
  switch, did not count (`1.00 times`). The HAL's ramp was hidden under the crop; only the sharpness changed at the cut.
- **A zoom out eased in 200 ms.** The hold kept the old picture at what iOS shows until the wider camera came, then
  `ocf_hold_step` eased M to 1 over 200 ms (6 frames): 9.28 -> 1 is a factor 9 in 6 frames, 2.07 times between two.
- **The HAL's ramp delayed the cut** for 0.6x -> 1x to 492-519 ms after the zoom (post15: 332-402): the ratio reached
  the wide's 1x only at the end of post17's 300 ms ramp. A zoom out's ramp cannot help at all: the old lens cannot
  widen past its own field.

**The fix.** What the master's frames show is eased by the plug-in, through every zoom change
(`ocf_zoom_ease_step`, oneios_camera_formats.h): a zoom of the wide (the lens's field x iOS's crop x M) that moves
toward what iOS asks by at most `OCF_EASE_STEP` (9%) a frame, its speed rising from rest by a third of that a frame and
falling in time to stop there, never wider than the HAL's picture (the floor: its field, and the hold's 3% more while
it is narrower than iOS asks, for at most the hold's 1.5 s). A frame is a step: a late frame shows no larger change.
- A zoom in shows more than iOS asks of the new master (M below 1: the HAL's wider picture placed smaller, never
  smaller than iOS's crop) and zooms in to it: 1x -> 4.3x in 19 frames (633 ms at 30 fps, 317 ms at 60), 0.6x -> 1x in
  8.
- A zoom out holds while the HAL's picture is narrower (as before) and eases out on the wider camera's frames: 9.28x ->
  1x in 28 frames, 1x -> 0.6x in 8.
- The duration: an iPhone's lens button takes about 350-450 ms for 1x -> 5x at 60 fps, about 7% a frame. At 30 fps
  that would be 14% a frame, so the 9% cap (the goal: no step over 8-10%) makes ours longer at 30 fps (1x -> 4.3x 633
  ms, 9x -> 1x 933 ms after the cut) and the same at 60 fps. `OCF_EASE_STEP` is the one number to change.
- The host (runtime-post19, `samsung_ramp_steps`): a zoom out goes to the HAL at once (the HAL cuts as soon as the wider
  lens is ready; the plug-in eases the wider picture out from the old field), a zoom in as a ramp 4 requests shorter
  than this ease (its result, 6-8 frames after each request, stays at or below what is shown, and the new lens's ratio
  comes 4 requests sooner, so the cut lands inside the ease). `runtime/bridges/camera/README.md`, "What the guest sees,
  eased by the plug-in".
- `oneios-camera-lens-ease=0` beside `oneios-camera-lens-hold=1`: camera-lens21's hold and its 200 ms ease (with
  runtime-post19 a zoom out then holds until the cut and eases in 200 ms, as in zm134; a zoom in shows the new zoom at
  once, as in zm134).

**The picture line** (`hub (camera N): lens switch to X, its picture: ...`): the first step is now the one from the
last frame shown before the switch (the zoom in's jump), `M0-M1 times the framing asked` the narrowest and widest M,
`eased at most 9% a frame: F frames forced past it by the HAL's picture (the largest X times)` (a HAL picture narrower
than the ease forces it: the HAL's own jump, shown), and the frames listed where the camera, the luma or what is shown
(10%) changed. A line once: `lens: the zoom shown eased: at most 9% a frame, from rest in 3 frames and back, never
wider than the HAL's picture (oneios-camera-lens-ease=0: the hold's 200 ms ease)`; the hold's end line says `the
framing eases from M times the one asked at most 9% a frame`.

#### Tests

`tests/test_formats.c`: `ocf_zoom_ease_step` (1x -> 4.3x in 19 frames, every step at most 9%, the first under 3%;
zm134's 9.01x -> 1x held 7 frames at 9.28x and then 28 frames out, every step at most 9%; 1x -> 0.6x in 8 frames with a
66 ms frame among them; a HAL picture narrower than the ease shown at it, forced past 9% counted; a restart at once).
Linux `tests/host.sh` (address and undefined-behaviour sanitizers): reader 712, formats 11428, m2m 32 checks, 0
failed. The host's `samsung_jumps_follow_the_shown_ease` steps the same ease in Rust (`ShownEase`, the same 19, 28
and 8 frames) against the HAL's ramp 6 frames late. The hub's part (`lens_hold_k`, the picture line) is not run by a
host test (the Mac's device test has no lens group).
Built as `out/camera-lens22` on the Mac (`H9ISP.mediacapture` sha256 `13f32cd118a8743e...`, CDHash
`759be9baf223250eb029c326dd8293032bab50f3`; `H9ISP.gpuaddon` `bc822b9e178c7e10...` holds it, `liboneios-avgestalt.dylib`
unchanged); the Mac ran its own tests (`tests/host-mac.sh`): the JPEG lanes 46 and the device test 95 checks, 0
failed. **Not booted.**

#### Proof on the phone

With runtime-post19 and `camera-zoom-style=samsung`:
- once: `lens: the zoom shown eased: at most 9% a frame ...`.
- each switch's picture line: `the largest step of what is shown between two frames` at most 1.09 (1.10 with the
  rounding of the hundredths), the zoom in's too (`1.00x ... 4.30x` was a 4.3 times first step); `0 frames forced` (a
  forced frame is the HAL's picture jumping past the ease: say which switch); a zoom in's listed frames climbing from
  the old zoom (`0.2x-1.0 times the framing asked`), a zoom out's from the held framing on the wider camera's frames.
- the host's switch lines: 0.6x -> 1x's `T ms after the zoom` under post17's 492-519 ms; a zoom out's near post15's
  (211-289 ms to the ultra-wide).
- the final check is a screen recording of the switches, frame by frame (no jump of the picture's size, no black
  edge).

Left: the ease stops where the HAL's picture holds it (a zoom out until the wider camera's first frame: 250-350 ms
after the tap) and starts again from rest there; the cameras' optical centres are not aligned; iOS's focus and face
boxes are in iOS's framing, not the eased one, for the ease's frames.

### zm130 and zm132: each frame placed by its own zoom and physical camera, the scaler's own helpers, the cover's frame at its arming, no late copies (2026-12-12, camera-lens21; host-tested, not booted)

Three things in one build: the host's per-frame zoom and physical camera (its `0915d752`) wired into the lens code;
what zm130 and zm132 (camera-lens20 on the phone: photo mode with the lens buttons and a pinch, a photograph, in zm130
30 s of video with the buttons) showed of camera-lens20; and the scaler's CPU (the GPU lane's profile of zm127:
33.7 % of cameracaptured's samples in `scale_band`).

Switches (`boot-args-add=`, all off by default):

| Word | What it does |
|---|---|
| `oneios-camera-frame-zoom=0` | the frames' own zoom and physical camera are not used: the field asked, 4 frames after the zoom was sent, the camera by the focal length (camera-lens20) |
| `oneios-camera-scale-helpers=0` | the scaler's bands by `dispatch_apply_f`'s workers, the hub waiting for each (until camera-lens19) |
| `oneios-camera-scale-one-pass=1` | every job of quick rows of at most 9 MP in one pass on the thread that asks (camera-lens20's default); `=0`: none; no word: only an output of at most 4 MiB |

#### What zm130 and zm132 showed

| | zm125 (lens19) | zm127 (lens19) | zm130 (lens20) | zm132 (lens20) |
|---|---|---|---|---|
| scaling a frame, photo preview 1800x1350 '420f' | 1.0-1.5 ms | 0.8-1.3 ms | 2.0-2.3 ms | 1.7-2.5 ms |
| scaling a frame, movie 2152x1540 'x420' | - | 3.8-9.8 ms | 7.6-13.4 ms | - |
| worst scaling of a photo-mode lens switch | 6.2-74.2 ms | 12.0-34.2 ms | 2.8-10.4 ms | 3.5-17.9 ms |
| photo-mode switches: dropped, late | 0-14, 0-36 | 0-6, 1-10 | 0, 0-4 | 0, 0-6 |
| cameracaptured, % of a vCPU, photo mode | - | 33-41 | 40-45 | 35-47 |

- **The look in photo mode held**: every `its picture` line has the largest step of the framing at 1.00-1.23 times
  (1.56-1.87 in the 200 ms ease from the telephoto's 4.43 and 9.28), the old camera's picture held until the new
  one's first frame (249-630 ms after the button) and eased; no drop.
- **One pass on the hub's thread cut the tail and doubled the wall time of a frame's scaling.** The worst scaling of a
  switch went from 12-34 ms to 3-18 ms (no worker to wait for), but a frame's scaling takes twice as long as it did in
  bands: the time is not the rows' arithmetic. The frame's 4 MB and the pool's buffers (6-11 of 3.6-10 MB in turn) are
  not in a cache, and the bench of camera-lens20 scaled the same two buffers 300 times (in the Mac's cache: 0.13 ms
  for the photo preview against 2.1 ms on the phone). With 12 destination buffers in turn and the source written anew
  each frame (this session's bench, not in the tree; the Mac): one pass 0.15, 0.35 and 0.74 ms (photo preview, movie
  preview, 3840x2160 'x420'), a sample at a time in dispatch_apply's 8 bands 0.10, 0.24 and 0.43 ms, 16 at a time in
  those bands 0.06, 0.10 and 0.19 ms. In photo mode 2 ms of the hub's 33 is harmless; in video mode the hub's thread
  was busy 11-13 ms of each 33.
- **The scaler's CPU.** In bands of a sample at a time (zm127) the scaler was 33.7 % of cameracaptured's profile
  samples: up to 8 threads each as long as the wall time above. camera-lens20's one pass is one thread: 1.7-2.5 ms a
  frame in photo mode (5-8 % of a vCPU, about a sixth of cameracaptured's 35-47 %) and 11-13 ms in video mode (33-40 %
  of a vCPU, about a sixth of cameracaptured's 223 % while recording). An estimate from the hub's `scaling` time; no
  profile of zm130 or zm132 was taken. This build measures it itself (the 10 s scaler line, below).
- **The cover handed out late copies in a row** (zm130, video). After a hand-out that took 145 ms, the three copies
  due meanwhile went out 4, 0 and 0 ms apart, each dropped for want of a buffer (`1106 ms (gap 150, hand-out 145 ...);
  1110 ms (gap 4, ... 1 dropped); 1110 ms (gap 0, ... 1 dropped)`), and `the cover's 3 waits for a copy's time ran
  over by at most 38.9 ms`: a timed wait that came back 39 ms late (the kernel lane's timer lateness).
- **The first switch to the ultra-wide got no copy** (zm132: `the first frame given 263 ms after it`). The HAL starts
  that sensor cold at the session's first zoom below 1x and gave no frame for 233.2 ms (`a gap of 255 ms between two
  real frames (the sensor's own 233.2 ms; 0 copies handed out): 247 ms in the reads ...; the cover: armed, no frame
  kept (the read waits)`). The zoom's send arms the cover, and the cover keeps the frames read while it is armed: the
  gap began before any was read. The later switches had frames kept (the HAL's master changes some 10 frames after
  the zoom) and their first frames came 43-77 ms after the button.
- **`steady from 3189 ms` at that switch** is six frames handed out 50-89 ms after the one before, the last at
  3188 ms: two were the HAL's own (`sensor 41` and `66`: the ultra-wide's first seconds), four came 33 ms apart by
  the sensor and reached the hub 17-28 ms late with hand-outs of 2-5 ms: a woken thread that ran late (the kernel
  lane's), 16 s after the camera opened, with the guest still at 244 % of a vCPU in all (150-190 % later, where the
  other switches had 0-2 such frames). The first three of them were in the cover's armed 1.5 s, where a frame wakes
  two threads in a row (the read's, then the hub).
- **The picture line's `largest step` was the wrong number at a master change.** zm130's video-mode switch from the
  telephoto to the ultra-wide said `at most 14.55 times tighter than asked, the largest step 9.90 times`: M (the
  hold's factor) jumps where the master changes, by design, while the screen does not. What the screen showed, M x
  the lens's field x iOS's crop: 8.2, 9.3, 9.3, 9.3, 9.8, 7.8, 5.0 times the wide's: one zoom out, its largest
  step 1.57 times.

#### The stalled hand-outs: 236.9 ms (zm130), 321.4 ms (zm132), and video mode's pool bound (explained, not the plug-in's to fix)

zm130, video mode: `the worst hand-out 236.9 ms (the members' lock 0.0, scaling 236.5: the buffer's lock and wiring
0.0 and its pages' first touches 0.1 of it ...)` with `a gap of 240 ms between two real frames (the sensor's own
233.3 ms; 0 copies handed out): 3 ms in the reads, 237 ms outside them; the hub's CPU time meanwhile 235.7 ms`.
zm132, photo mode, the last switch (the 3x to the wide): `the worst hand-out 321.4 ms (the members' lock 0.0, scaling
9.8 ..., the graph's handler 308.8)` with `a gap of 325 ms ...: 3 ms in the reads, 321 ms outside them; the hub's CPU
time meanwhile 321.8 ms`. The same thing in two places: once in our scaler (a job that takes 12 ms there), once in
CMCapture's own frame handler (0.1 ms a frame otherwise), with no lock, wiring, page fault or read of ours in it, and
XNU counting the thread as running the whole time, which in the hosted kernel only says its vCPU was given to it.

In zm132 it was not the hub alone. From 01:01:31.743 to 01:01:32.065 no process of the guest logged a line, the
kernel's own per-frame lines included (every 10-14 ms before and after); audiomxd's I/O thread came back overloaded
(`Deadline is prior to Start time`, `Audio IO Overload`) at 32.066; the host saw no display frame for 331.9 ms
(`frame: camera zoom: ... interval ms p50/p95/max 14.7/50.3/331.9`); and xnuhost's half minute has `up (trap->vCPU)`
max 213.8 ms, `down (vCPU->task)` max 266.0 ms, `kick` max 180.9 ms, the guest's `wake:` max 305.1 ms, with every
vCPU 66-90 % idle and `waited for a host CPU 9-19 %`. The host went on meanwhile: the HAL's frames kept coming (`the
longest wait for the HAL's next picture 53.8 ms`, `7 made while it had no buffer posted`). So the guest's threads
were not run by the host for some 320 ms while the host had idle CPUs: the vCPU and timer code of xnuhost and the
host's scheduling of its pinned threads (the kernel lane's timer and wake lateness, the next task there), not a
camera path. Both stalls came 0.5-1.1 s after a lens button, while the HAL stops one sensor and starts another (zm132's
`sat.txt`: three sensors active at 01:01:31.348, the 3x stopped at 31.464, the stall from 31.743).

The host in both boots: CPU 522-559 % of 800 in photo mode with xnuhost at 54-100 % of it (zm132), 682-753 % with
xnuhost 129-167 % while recording (zm130), and 368-388 % with the camera closed and the guest idle (zm130; zm132: 374 %
with xnuhost 81 % in the half minute before the Camera was opened); the SoC at 102.7-107.3 C, the case 44-51 C. Some 300 % of the host's CPU
is neither xnuhost nor the guest before the camera opens, and the camera adds 150-180 % that is not xnuhost either
(the camera provider). cameracaptured's 35-47 % of one vCPU is small beside that.

The pool at its bound in video mode (zm130: 9 dropped, 58 late; 11 of the group's one pool) is a consequence, not a
pool that is too small: after a hand-out that stalled, the hub hands out what waited (the kernel's up to 3 frames,
and until this build the cover's late copies) within a few ms, while the graph, late itself under the same load, still
holds the buffers of the frames before; the drops are in such runs (`gap 4, hand-out 0, sensor 0, 1 dropped`, three
times after the 145 ms hand-out). A larger bound would cost 9.5 MiB a buffer and the frames would still come in a run.

What this build does about them: the copies whose time passed are not handed out; the hub's thread should be busy
about a third as long in video mode (the helpers; the Mac's ratio, not measured on the phone); and a stall in the scaler says itself the next time: `its longest 16 rows N ms` in
the worst hand-out line and the 10 s scaler line (16 rows take a few tenths of a ms when their thread runs; tens of
ms: the thread was not run there).

#### Each frame placed by its own zoom and physical camera

The host gives, in each frame's capture result, the zoom ratio the frame shows and the physical camera that made it
(`ONEIOS_CAMERA_META_ZOOM` 0x1000 `zoom_milli`, the field that was `reserved2`; `ONEIOS_CAMERA_META_PHYSICAL` 0x2000
`physical`; `ONEIOS_CAMERA_META_ALL` 0x3fff; S25 Ultra ids: 2 ultra-wide, 5 wide, 6 the 3x, 7 the 5x; set only on a
frame's own result, not on a borrowed one). The plug-in's reader masks with the shared header's
`ONEIOS_CAMERA_META_ALL`, so a build from this tree takes the two bits (camera-lens20 was built before them).

Until now the field of a frame's picture was a guess: the field asked, 4 frames after the zoom was sent
(`ZOOM_PLACE_LAG`), kept within what the frame's camera had been seen to give. The HAL takes 6-10 frames (zm130's
`sat.txt`: its master camera changed 10 frames after the zoom passed 1x) and with `samsung-client` every frame of the
ramp is in between, so between the send and the end the frames were placed for a field they did not show, and the
hold and its ease acted on that.

- **The field** (`ocf_zoom_field`, `zoom_field_own`, `lens_place`). A frame that says its zoom R, while A was asked
  of the HAL and the field will be T once the HAL shows A (T is A, but for a lens's own ZoomFactor), has the field
  T x R / A: the frames of the lag are placed as the old picture they are, each step of a ramp as that step. The
  ratio asked is the one last sent (a change under 0.5 % is not sent). The hold, the crop of a narrower lens and the
  placement of a wider one follow from it (`ocf_lens_place`, `ocf_hold_step`, unchanged).
- **Not wider than the frame's camera gives**, as before (`ocf_sensor_field`), now with the camera by its physical
  id: a HAL that says the new ratio while its old camera still makes the frames (the wide's picture cannot be 0.6x)
  keeps the old camera's field until the frame's physical id changes, and the hold's ease starts at that frame.
- **The HAL's limits.** 0.56x asked gives 0.60x for good (`sat.txt`: `[0.60] ... M : 0`). A ratio that stays short of
  the one asked for 6 equal frames since the ask, once it moved or the camera changed since the ask, or for 30 in any
  case, is taken for a limit (line `lens: the HAL's zoom ends at X ...`); a frame at the lower limit with a wider field
  asked has the field asked (no black: the HAL gives nothing wider). At the upper limit the frame keeps its own field
  and the rest is cropped from it (camera-lens28, "zm144": until then it also had the field asked, and the lens guard's
  2.90x was shown uncropped at 4x and 8x). A frame that shows a ratio beyond a limit forgets it (it was a slow HAL). That also covers a HAL that
  says 1x for its ultra-wide's frames (the host's note: below 1x `CONTROL_ZOOM_RATIO` says 1; whether Samsung's own
  zoom tag comes in our session's results is not seen yet): the ultra-wide's first frame is then at the limit, by its
  physical camera.
- **A frame without the bit** (a borrowed result): the field of the last frame that had it, when that is at most 4
  frames old; else the guess as before. A host or kernel from before gives neither bit: all as camera-lens20.
- **The camera of a frame** is its physical id once a frame gave one (kept over borrowed results), else its focal
  length as before. The blend's start (`lens_tone`), the cameras' widest fields and the lines use it: a borrowed
  result's focal length is up to 4 frames old, the physical id is the frame's own.
- All of it only with `oneios-camera-lens-hold=1` (the S25 Ultra's row), as the rest of the look.

#### The scaler: one pass for a small output, its own helpers for a large one, its time measured

- **A small output stays one pass** on the thread that asks (`oneios_camera_scale_set_one_pass_bytes`, 4 MiB in the
  plug-in): the photo preview's 3.6 MB, as booted in zm130 and zm132 (1.7-2.5 ms, the least CPU, no thread woken).
- **A larger one goes to bands made by the scaler's own helpers** (`oneios_camera_scale_pool_*`,
  `oneios_camera_scale.c`, plain pthreads): the movie preview's 9.9 MB of 10-bit rows, a 4K output. 3 threads of the
  scaler's (`oneios-camera-scale`) wait for a job. The thread that asks wakes them and takes bands itself, one after
  another; a helper that has woken takes bands too; when no band is left, the asker waits only for the bands a helper
  is in the middle of (it looks for 0.3 ms before it sleeps). A helper that wakes late finds no band and nobody waits
  for it: `dispatch_apply_f` returns only when every worker it asked for has run, which is what made camera-lens19's
  worst frames. So a job takes at most what one pass takes and a wake call, and less with each helper that comes in
  time; the work is the same rows, on up to 4 threads. The same bench (buffers not in the cache; the Mac): the movie
  preview 0.11 ms and the 4K output 0.25 ms against one pass's 0.35 and 0.74. Two threads at once (a still while the
  preview runs): the helpers follow the later job, the earlier asker makes its own bands. A helper the host stops in
  the middle of a band holds the frame as the hub's own thread would.
- **Its CPU, measured** (`oneios_camera_scale_work_ns`: each band's own clock, all threads added; two clock reads a
  band): the 10 s scaler line says `its threads' time in the rows T ms a frame, P% of a CPU`, to set against
  cameracaptured's share in the guest's `oneios-cpu: 10 s` line of the same seconds (zm130 and zm132, one pass: T was
  the hub's `scaling`, 1.7-2.5 ms and 5-8 % in photo mode, 11-13 ms and 33-40 % while recording).

**Not scaling at all** is not something the plug-in can do alone, and this build does not. The frame arrives in the
kernel's frame buffers (mapped read-only, no copy) and the graph takes IOSurface buffers of its pool: one pass over
the picture from the one into the other is the least there is, and the scaler is that pass. At the pool's own size (the host's `ONEIOS_CAMERA_SCALE=1`, "Frames scaled on
the host" below) the pass stays, as a copy. Without it, the host would have to write the frame into the graph's
buffer itself: the plug-in posts the pool buffer it will hand out next (its wired pages) through the kernel driver,
and the host helper scales the HAL's picture straight into those pages, window and format given with the buffer; the
frames of a lens switch (the hold's window, the blend's tone, each frame's own zoom) would stay with the plug-in's
scaler. That is the kernel driver's and the host helper's work first (`drivers/camera`, `runtime/bridges/camera`: a
posted destination, 10-bit and video-range output, the guest's pages reached from the helper), then this plug-in's;
not started. A GPU pass in cameracaptured would still need the frame in an IOSurface first (the same copy).

#### The cover: its frame at the arming, no late copies; the picture line

- **Armed after its last frame was read** (zm132's first ultra-wide switch): the hub keeps that frame, which is
  still the reader's until the next read, when it comes to read with the cover armed and no frame kept. A gap that
  starts with the zoom's send gets its copies from 78 ms on. Line `hub (camera N): the cover was armed after its last
  frame was read: that frame kept (K so far); a gap from here on gets its copies`. Not after another selection (a
  photograph's size) or while a read is out.
- `ocf_cover_late`: when the hub comes for a copy after its time (a hand-out that took long), the copies whose whole
  frame time has passed are not handed out; the one whose time it is goes out with its own frame time, the next waits
  its turn. The gap line and the covered line count them (`N copies handed out, K not: their time had passed`).
- The picture line's step is of what is shown, and each listed frame says it: `T ms M (Wx, crop Z, cam P F mm, own
  Rx, Y y)`, W the scene's size on the screen in the wide's, P the physical camera, R the frame's own zoom; `K said
  their own zoom` at the end; at most 11 frames listed (iOS's log cuts a line near 1 KiB).

#### Tests

`tests/test_formats.c`: `ocf_zoom_field` (the android style's lag after a long stand, the Samsung ramp to the
ultra-wide with the cameras as they come, the limit learned after 6 frames and kept, a lens's own ZoomFactor, the
upper end, a HAL that says 1x for the ultra-wide, a HAL that stands still, a wrong limit forgotten, a new ask
starting the count again), `ocf_cover_late` (zm130's case), and the helpers (`scale_helpers`: every band once with
0, 3 and 7 helpers, bands that take 2 ms shared out, two callers at once, the movie preview's bytes through the
helpers equal to one pass's 20 times, the 4 MiB limit, the threads' time, stop and start). Linux `tests/host.sh`
(x86, address and undefined-behaviour sanitizers): reader 712, formats 11313, m2m 32 checks, 0 failed; the format
tests under the thread sanitizer too (3 runs, no report). The Mac (arm64, NEON): the same 712, 11313 and 32, the
JPEG lanes 46 and the device test 95 checks, 0 failed, and the thread sanitizer (3 runs, no report). The hub's part
(the atomics, the camera number, `lens_place` with the hold, the copies, the frame kept at the arming) is not run by
any host test: the Mac's device test has no lens group; it does start the helpers (`hub: the scaler's helpers: 3
threads`). Built as `out/camera-lens21` (`H9ISP.mediacapture` sha256 `9913b7b1b258545d...`, CDHash
`6ba5c2a24e1aedfcbb940899cd193fadbcd08eb4`; `liboneios-avgestalt.dylib` and `H9ISP.gpuaddon` unchanged), which holds
camera-lens20. **Not booted.**

#### Proof on the phone

With the host's `0915d752` and a kernel whose camera driver copies the two fields:
- `lens: each frame's field from its own capture result (this one shows R of the wide, physical camera P; A was
  asked) ...` once, soon after the camera starts. Without it the frames carry no zoom and the lens code is
  camera-lens20's.
- each switch's picture line: `K said their own zoom` near the frame count; the listed frames' `own Rx` moving
  through the lag or the ramp, `cam P` changing at the frame where M starts its ease; `the largest step of what is
  shown` at most about 1.6 times (iOS's own zoom moves that much a frame after a button).
- going wider: `hold ended ... the HAL's wider picture came (... its physical camera 5, 7 when the hold began ...)`.
- on the ultra-wide: one `lens: the HAL's zoom ends at 0.60x of the wide (0.56x was asked ...)`; `ends at 1.00x`
  means the HAL's results give no zoom below 1x (tell the host lane).
- the first switch to the ultra-wide: `the cover was armed after its last frame was read: that frame kept`, then
  `the HAL's lens change covered: K copies ...` for the HAL's 233 ms, and `the first frame given` under 100 ms.
- the scaler: `hub: the scaler's helpers: 3 threads`; in photo mode the 10 s line `the scaler: N jobs in one pass and
  0 in up to 8 bands ...; its threads' time in the rows 1.7-2.5 ms a frame, 5-8% of a CPU`; while recording `0 jobs in
  one pass and N in up to 8 bands: A bands made by the thread that asked, B by the scaler's 3 helpers, C jobs slept
  ...`, and the hub's `scaling` under zm130's 11-13 ms there (the threads' time says what the bands cost in CPU:
  near zm130's 11-13 ms a frame is the same work, well above it means the bands contend).
- the CPU share to report: `its threads' time ... P% of a CPU` over cameracaptured's `oneios-cpu: 10 s` percentage,
  photo mode and recording, beside zm127's profile (33.7 %) and the estimates above (about a sixth).
- the copies: no run of late frames with `gap 0 ... sensor 0, 1 dropped`; `K not: their time had passed` where the
  hub came late.
- a stalled hand-out: `its longest 16 rows` near the whole of `scaling` in the worst hand-out line says the thread
  was not run (the kernel lane's); a small one with a long scaling says the job itself was slow. A stall in
  `the graph's handler` (zm132) has no such measure: it is CMCapture's code.

Left: a frame whose result is borrowed at the very frame the camera changes is placed as the frame before it (one
frame); the cameras' optical centres are not aligned; the hub still hands out the real frames that waited in a run
after a stall (they are the movie's frames); the stalls themselves and the frames a woken thread brings 17-28 ms
late (the kernel lane); the frame written straight into the graph's buffer (above).

### zm125 and zm127: the scaler 16 samples at a time on the hub's thread, the cover's read on a thread of its own, the held framing after a lens button (2026-12-12, camera-lens20; booted zm130 and zm132: "zm130 and zm132" above)

zm125 (`camera-lens19`, the host's `android` zoom style) and zm127 (the same plug-in, `camera-zoom-style=samsung-client`,
`runtime-post9`), `out/session-logs/zm125` and `zm127`. The switch lines:

| Boot, mode | Switch to | Dropped | Late | Steady from | Worst hand-out (scaling) |
|---|---|---|---|---|---|
| zm127 photo | ultra-wide | 0 | 2 | 298 ms | 17.4 ms (12.0) |
| zm127 photo | telephoto | 0 | 1 (after the HAL's own 99.9 ms) | 888 ms | 14.8 ms (13.1) |
| zm127 photo | wide | 0 | 1 | 615 ms | 25.8 ms (24.6) |
| zm127 movie | ultra-wide | 0 | 3 | 682 ms | 35.2 ms (34.2) |
| zm127 movie | telephoto | 6 (the pool at its bound, 11) | 10 | 918 ms | 29.2 ms (27.2) |
| zm125 photo | all | 0 | 0-2 | 67-409 ms | 11.5-20.1 ms |
| zm125 movie | ultra-wide | 0 | 3 | 617 ms | 46.9 ms (33.3) |
| zm125 movie | telephoto | 14 | 36 | 5174 ms | 75.4 ms (74.2) |
| zm125 movie | wide | 0 | 11 | 4419 ms | 41.6 ms (31.5) |

In every slow hand-out the buffer's lock and wiring and its pages' first touches are 0.0-0.1 ms: the time is the
scaling's own. The hub's 10 s lines: 1.0-1.3 ms a frame in photo mode, 4.6-7.7 ms in movie mode while recording, with
hand-outs to 123 ms, 3-13 frames dropped and 5-25 host frames not read every 10 s.

**1. The scaling.** The work itself is about a millisecond (the Mac's column, below); what took 12-74 ms was its
bands. Each frame woke up to 8 threads (`dispatch_apply`): zm127's `xnuhost.log` counts 7477 `workq_kernreturn` calls
by cameracaptured in 30 s, and a thread woken in the hosted kernel waits 54 us on average and up to 29.6 ms; the frame
waits for the slowest of its bands. Page fills are not it (cameracaptured: 8899 faults, 58.9 ms, in those 30 s). And
the movie preview's rows (10-bit, video range) and every toned frame still went a sample at a time through a table,
the tone as a second pass over the buffer. Now:
- **Blocks of 16** (`blocks_make`, `row8_simd`, `row16_simd`; NEON, arm64): the row is cut into blocks of 16
  destination samples (8 CbCr pairs). A block whose 16 samples are 16 consecutive source bytes is one load; one whose
  samples lie within 64 source bytes is one table lookup through 16 indices made with the map (`vqtbl1q` to `vqtbl4q`);
  the rest go by the map. The last block of a row starts 16 before its end.
- **The range conversion is arithmetic**, the tables' own rule: `base + m1 * v + floor(v * m2 / 255)` with
  `floor(t / 255) = (t + 1 + (t >> 8)) >> 8` (8-bit video luma {16, 0, 219} and chroma {16, 0, 224}; 10 bits full range
  {0, 4, 3}, video luma {64, 3, 111} and chroma {64, 3, 131}). The same value as the table for all 256 inputs of all
  five (checked; the tests compare every byte with the table path).
- **The tone is part of the scaling** (`oneios_camera_scale_nv12_tone`, `oneios_camera_scale_10bit_tone`): the blend's
  gain and chroma offsets are applied to the 16 samples in hand. `oneios_camera_tone_planes` (a second pass over the
  whole buffer, in bands of its own) is gone.
- **One pass on the hub's thread**: a job of such rows of at most 9 MP (every preview and movie output; not the 12 MP
  photograph) runs on the thread that asks, no band woken. Larger jobs, and all with `oneios-camera-scale-simd=0` or
  `oneios-camera-scale-one-pass=0`, go in bands as before.
- Runs (camera-lens19) stay for the full-range 8-bit rows whose runs are 12 bytes or more on average; shorter runs are
  left to the blocks (2304x1650: 0.49 ms in runs, 0.34 ms in blocks).

Measured on the Mac (arm64, one thread, 300 frames each, with this session's own bench, which is not in the tree):

| Scale | A sample at a time | camera-lens20 | With the blend's tone, before | After |
|---|---|---|---|---|
| 1920x1440 to 1800x1350 '420f' (the photo preview) | 0.69 ms | 0.13 ms | 1.08 ms | 0.25 ms |
| A held picture, 1110x832 to 1800x1350 '420f' | 0.36 ms | 0.13 ms | 0.71 ms | 0.18 ms |
| 1920x1440 to 1800x1350 '420v' | 1.08 ms | 0.23 ms | 1.08 ms | 0.30 ms |
| 1920x1374 to 2152x1540 'x420' (the movie preview) | 1.20 ms | 0.34 ms | 1.20 ms | 0.48 ms |
| A held picture, 1110x832 to 2152x1540 'x420' | 0.84 ms | 0.27 ms | 0.86 ms | 0.36 ms |
| 1920x1440 to 2304x1650 '420f' | 0.76 ms | 0.35 ms | 1.50 ms | 0.37 ms |
| 1920x1440 to 3840x2160 'x420' | 2.25 ms | 0.68 ms | 2.24 ms | 0.96 ms |

The phone's cores are slower than the Mac's; the hub's 10 s line gives the phone's figure.

**2. The cover's missing copies, and frames that came late.** The cover read without waiting every 2 ms between
`nanosleep`s. The gap lines say what went wrong: gaps of 111 and 143 ms (zm125) and 130 ms (zm127) got 0 copies, each
with one sleep of 2 ms that ran over by 74.6, 106.2 and 86.1 ms; the gaps whose sleeps ran over by at most 8.2 ms got
their 1-2 copies. zm127's two gaps were not the HAL's at all: the sensor's own intervals were 33.3 and 60.7 ms, the
frames were there and the hub slept past them, then handed them out in a burst (the 6 dropped and 10 late of the movie's
telephoto switch). The reads without waiting also took 20-67 ms of the hub's CPU a 100 ms gap. Why a 2 ms sleep takes
76-108 ms in the hosted kernel is not known (a guess: the timer's delivery to a vCPU that is in a host call; the kernel
lane's to look at).

Now the read waits in the kernel as it always does, on a thread of its own (`oneios_camera_reader_wait_*` in
`oneios_camera_reader.c`; thread `oneios-camera-read`, made at the first armed read, user-interactive), and its return
wakes the hub at once: a thread woken by another, no timer. The hub waits for the frame until the copy's time
(`ocf_cover_due`, unchanged: 78, 111, 144 ms after the last frame at 30 fps), hands out the copy if none came, and
goes on waiting for the same read. A timer that runs over now delays a copy, never a frame. A read asked when the
copy's time has already passed (the hub came late) gets 3 ms first, so a frame that waits in the kernel comes before a
copy. One read at a time; the hub makes no other call on the reader while one is out: before a still, the torch or a
new stream size it waits for the read's end (the size change drops that frame, which is of the size before), and the
thread ends before the reader closes. `oneios_camera_reader_next_nowait` is no longer called.

The gap line is now `R ms in the reads (the cover's K waits for a copy's time ran over by at most V ms)`, and
`the cover: armed, a frame kept (the read on its own thread)`.

**3. The held picture after a lens button.** zm125, 9x back to 1x (iOS's zoom 16.0 to 3.73 in one step): the hold took
iOS's crop a step and a half ahead, as for a pinch, which made it 0.24, taken as 1, where iOS's crop on the wide was
2.13 and stayed. The held telephoto picture was shown 2.13 times too tight for 84 ms and then eased back over 200 ms
(`hold ended after 84 ms: the HAL's camera did not change ... eases from 9.28`). The step ahead is now taken only in
steps of at most 10 % (a pinch); after a jump the crop is iOS's own.

**4. What a switch showed, in the log** (a lasting line, with the switch's others; with `oneios-camera-lens-hold=1`):
`hub (camera N): lens switch to X, its picture: at most M times tighter than asked, the largest step between two
frames S times, of the mean luma L; T ms M (crop Z, F mm, Y y); ... (N frames)`. For each of the master's first 64
frames after the master's change: how many times tighter than asked the picture was shown (1.00: the framing iOS
asked), iOS's crop, the focal length of the camera that made the frame, and the mean luma shown (the picture's, times
the blend's gain). The line lists the first frame and each frame where the camera, the framing (by 2 %) or the luma
(by 4) changed, at most 18. A jump the eye sees is a large S or L. The framing is the plug-in's own account: it takes
the HAL's field for the one asked 4 frames after a zoom (below).

Words (each a rollback; none set on any row): `oneios-camera-scale-simd=0` (a sample at a time through the tables, in
bands), `oneios-camera-scale-one-pass=0` (blocks of 16, in bands), `oneios-camera-scale-runs=0` (no runs),
`oneios-camera-cover=0` (no cover and no thread).

Tests: `tests/test_formats.c` `band_case` makes each scale three ways (a sample at a time in one pass; runs and blocks
in 8 bands; one pass on the caller's thread) and compares every byte, with 9 more geometries (enlargements, reductions
of 1.5, 3.4 and 5.3, widths that are not whole blocks, 1:1 rows in 10 bits and video range); `tone_case` (30 cases: 5
formats, 6 tones) compares the toned blocks with the table path and with the tone's rule written out in the test.
`tests/test_reader.c` runs the read's thread against a pipe (a timed take that gives up at its time, a frame that
wakes the take, the join before a call on the reader, 200 frames in a row, a refused frame, a stop with a read out):
712 checks, also clean under the thread sanitizer on Linux and on the Mac. Linux `tests/host.sh` (address and
undefined-behaviour sanitizers; the scaler's plain path): reader 712, formats 11113, m2m 32 checks, 0 failed. The Mac
(arm64: the NEON path, the same sanitizers): `tests/host.sh` the same counts, device 95 and JPEG lanes 46 checks, 0
failed. The Mac's device test has no lens group: the cover's use of the thread in the hub, the trace line and the
hold are not run by any host test. Built as `out/camera-lens20` (`H9ISP.mediacapture` sha256 `f9646364d921e379...`,
CDHash `d9d9f650a72fbf8bd7fd5f65d1fed3cf05301312`). **Not booted.**

Proof on the phone:
- at the start `hub: the scaler's rows 16 samples at a time ...; a job of such rows of at most 9 MP in one pass on the
  thread that asks`, and at the first armed read `hub: the cover's reads on a thread of their own (oneios-camera-read)`;
- the 10 s pages line `scaled N in one pass on its thread and 0 in up to 8 bands` (photographs count as banded;
  since camera-lens21 the 10 s scaler line, and one pass only for an output of at most 4 MiB);
- the 10 s line's `scaling S ms`: under 1 ms in photo mode (zm127: 1.0-1.3), about 1-2 ms while recording (4.6-7.7);
- each switch line: `0 frames dropped`, 0-1 late, `the worst hand-out` under 8 ms with its `scaling` under 3 ms;
- gap lines only for the HAL's own gaps (`the sensor's own` near the gap), each with 1-2 copies and waits that ran
  over by a few ms; no gap line whose sensor interval is a frame or two;
- the picture line: `the largest step between two frames` near 1.0 except at the camera's change, and no
  `eases from 9.28` after the 9x to 1x button (since camera-lens21 `the largest step of what is shown`).

zm130 and zm132 booted it: the lines were all there; the scaling's worst came down and its mean went up, the look
held in photo mode. "zm130 and zm132" above has the numbers and what camera-lens21 changes.

Not done, and for other lanes:
- **The framing while the HAL ramps its zoom** (the `samsung-client` style: 3-6 requests after a jump). The plug-in
  takes the HAL's field for the one asked 4 frames after its zoom send; during a ramp the frames are in between, and
  the hold and its 200 ms ease then act on a framing that is not the frame's. The frames carry no applied zoom. The
  exact fix is the host's and the kernel's: each frame's applied zoom ratio in its capture result (the bridge's result
  block in `runtime/bridges/camera`, the kernel driver's field-by-field copy in `drivers/camera/oneios_camera.h`, a new
  `ONEIOS_CAMERA_META_*` bit; `struct oneios_camera_meta` has `reserved2` free), which `lens_place` would then use in
  place of its 4-frame guess. With the default `android` style (the ratio set at once) the guess holds.
  **Done 2026-12-12**: the host's `0915d752` gives `zoom_milli` (the field that was `reserved2`,
  `ONEIOS_CAMERA_META_ZOOM`) and `physical` (`ONEIOS_CAMERA_META_PHYSICAL`), and camera-lens21 places each frame by
  them ("zm130 and zm132" above).
- The 2 ms sleep that takes 76-108 ms (above): the kernel lane's. The plug-in no longer depends on it here.
- The telephoto's widest field is learned from its first steady frames; the cameras' optical centres are not aligned.
- A frame the HAL itself gives late (zm127's telephoto: 99.9 ms by the sensor's times) is covered by a copy, not made
  earlier.

### The scaler's rows copied in runs (2026-12-11, zm121's profile; camera-lens19; host-tested, not booted)

zm121's `phone profile` of cameracaptured (`out/session-logs/zm121/prof-busiest2-6155.raw`, read by the GPU lane): 43 %
of its samples were one loop of `scale_band`, the nearest-neighbour copy a byte at a time through the column map (four
loads of an index, four byte loads and stores a turn), under `give_frame` in the scaler's bands. That is the photo
preview: 1920x1440 into 1800x1350 '420f'.

The map rises by one source byte a column except where a source column is skipped or shown twice: 15 columns in 16 of
that preview. `runs_make` turns each job's maps into runs of columns that read consecutive source bytes, and
`runs_copy` copies a run 16 bytes at a time (a copy may run past its run's end inside the row; the next run writes
those bytes again; the last runs of a row are copied exactly). Runs are used for the full-range 8-bit rows when a run
is 4 columns or more on average and there are at most 1024 of them; a large reduction or a tight crop stays column by
column. Measured on the Mac (arm64, one thread, 300 frames each):

| Scale | Column by column | Runs |
|---|---|---|
| 1920x1440 to 1800x1350 '420f' (the photo preview) | 0.69 ms a frame | 0.14 ms (4.8 times) |
| 1920x1440 to 2304x1650 '420f' | 0.76 ms | 0.50 ms (1.5 times) |
| 1920x1440 to 1800x1350 '420v' | 0.91 ms | unchanged (not in runs) |
| 1920x1440 to 2152x1540 'x420' (the movie preview) | 1.19 ms | unchanged (not in runs) |

The 10-bit and the video-range rows take each sample through a table; copied in runs first and then through the table
they were 0.9 times as fast, so they are left as they were. `oneios-camera-scale-runs=0`: every row column by column.

Tests: `band_case` now makes its one pass column by column and its bands in runs and compares every byte, with new
cases for the photo preview, video range, the movie preview and a photograph in 10 bits, a 7.6 times crop and a 2.3
times reduction (Linux `tests/host.sh` under the address sanitizer: formats 10207 checks, 0 failed; Mac: device 95, JPEG
lanes 46, 0 failed). Built as `out/camera-lens19` (`H9ISP.mediacapture` sha256 `c3f14ad5259dd66f...`, CDHash
`30fb787c542948a43b6390b699e0428fae073724`), which holds camera-lens18's changes too. **Not booted.** Proof on the
phone: the hub's 10 s line `scaling S ms` in photo mode (zm121: 1.1-2.6 ms a frame), cameracaptured's `oneios-top`
(zm120: 57-85 %), and `scale_band`'s share in a `phone profile`.

Left: the movie preview's 10-bit rows (a table a sample; an arithmetic form of the table in 16-sample steps is the next
step: done in camera-lens20, "zm125 and zm127" above), and the frames scaled on the host to the pool's size ("Frames scaled on the host" below, `ONEIOS_CAMERA_SCALE=1`,
the host lane's fcfb07e4), with which the hub scales nothing. CMCapture's own `PixelSumASM` (6.6 %) and scene stability
monitor are Apple's code on our frames and were not touched.

### The look of a lens switch: the old picture held, the new one eased in (2026-12-11, zm120 and zm121; camera-lens18; host-tested, not booted)

**A correction of the section below first.** Its table says the old lens's picture was `placed` or `cropped` for
1.0 s, and that the HAL takes 1.0 s to change lens. That was read from two `lens: ...'s frames:` lines 1.0 s apart, and
that line is said at most once a second: the second line's time is the limit's, not the change's. What the logs do
show: the plug-in took the HAL's picture for the new field 4 frames after the zoom it sent (`ZOOM_PLACE_LAG`), and the
HAL's camera really changed 0.4-0.7 s after the switch, at its 100-320 ms without a frame (zm121's first switch: the
master changed at 21:32:20.15, the frames' focal length was still 6.3 mm at 20.34, the gap ended at 20.82). So going
wider a user saw the old picture small with black around it for about 4 frames, then the same old picture taken for
the wider lens's (iOS's zoom crops its middle: a jump in, then a zoom out to where it was), a freeze of 100-320 ms, and
a cut to the wider camera's picture, 1.78 times wider at once (9 times from the telephoto at 9x).

With `oneios-camera-lens-hold=1` (the `galaxy-s25-ultra` row has it; `oneios-camera-lens-hold=0` beside it turns it
off; off on every other row):

- **Each frame's field from the camera that made it.** The frames' metadata says their focal length (6.3 mm the wide,
  2.2 the ultra-wide, 7.9 and 18.6 the telephotos). `ocf_sensor_seen` learns the widest field each camera gives, from
  frames whose focal length and field stood for 30 frames; `ocf_sensor_field` keeps a frame's field from being wider
  than its camera gives. After 0.56x is asked the wide's picture stays 1.00x of the wide until the frames come from
  the ultra-wide, whenever that is. A camera not seen steady yet is taken as before (the zoom sent, 4 frames later).
  Going narrower is as before: the HAL crops the camera it has until the narrower one comes.
- **Going wider, the old picture is held at what iOS shows** (`ocf_hold_step`, `lens_hold_k`). The master's picture
  would be placed at 1/K of the buffer while iOS shows the middle 1/Z of it (its zoom on that lens, from the stream
  selector). While K is over Z the picture is made K/Z larger, and 3 % more: it fills what iOS shows, with no black
  and no shrink, while iOS's zoom runs 1.78 to 1.0. Zooming out, Z is taken a step and a half ahead, as iOS crops the
  frame a moment later (camera-lens20: only in a pinch's steps of at most 10 %, not after a lens button's jump).
- **The wider camera's first frame starts at the held framing and eases out** to the one asked over 200 ms (a
  smoothstep of the logarithm of the size): its middle 1/1.83 scaled up at first, whole 200 ms later.
- A camera that does not come in 1.5 s: the true placement (black around it), eased the same way.
- **Brightness and colour eased in** (`ocf_blend_step`, `lens_tone`, `oneios_camera_tone_planes`, which camera-lens20
  replaced by the scaler's own tone, `oneios_camera_scale_nv12_tone` and `oneios_camera_scale_10bit_tone`;
  `oneios-camera-lens-blend=0`: as they come). Each master frame's mean Y, Cb and Cr are taken over the part shown
  (one sample in 16 each way). At the first frame of another camera the frames get a gain on the luma above black and
  on the chroma about its neutral, and chroma offsets, that bring their means to the last old frame's; over 700 ms the
  gain and offsets go to none, following each frame's own means (the HAL's AE and AWB settle meanwhile). At most 2
  stops and 24 chroma steps. The pass runs in the scaler's bands, on the 8-bit and the 10-bit formats, only in those
  700 ms.
- Lines: `lens: oneios-camera-lens-hold=1: ...` once; `lens: <lens>'s frames hold the HAL's picture at what iOS shows
  (its place 1 / K, iOS's crop Z, the frame's focal length F mm)`; `lens: <lens>'s hold ended after T ms: the HAL's
  wider picture came | the HAL's camera did not change, the picture is placed (...); the framing eases from M times
  the one asked over 200 ms`; `lens: the HAL's camera changed (focal length A to B mm): its first frames eased in over
  700 ms ... (mean Y a to b, Cb, Cr)`.

Not done by this: the HAL's 100-320 ms without a frame at its change is still a freeze (the cover's missing copies:
zm123's gap lines), and the offset between the lenses' optical centres is not aligned. The telephoto's widest field
is learned as 4.30x until a steady frame at 3.0-4.3x is seen from the 7.9 mm camera: until then a switch from the
telephoto to the wide can start its ease 1.4 times too tight.

Tests (Linux `tests/host.sh`: formats 7375 checks, 0 failed): the sensors' learning, the hold over a wide to
ultra-wide switch (M = K/Z x 1.03 while held, the ease from it to 1 in 200 ms, the 1.5 s end, a placed zoom untouched),
the means, the blend (2x at first for a frame half as bright, half the stops half way, none after 700 ms, the caps), the
tone pass on 8-bit and 16-bit samples. Mac: device 95 and JPEG lanes 46 checks, 0 failed; the device test does not
turn the hold on. Built as `out/camera-lens18` (`H9ISP.mediacapture` sha256 `a6f5c7167f2d4c03...`, CDHash
`ba589d5473932ff4776324e0927f5b7609f72ca2`). **Not booted.** Proof on the phone: the three `lens:` lines above at each
switch to a wider lens, no black around the preview in a screen recording, and the `Displayed Frames` rate through
the switch.

### zm120 and zm121: what a lens switch shows; the photograph's buffers topped up; the gap line's measures (2026-12-11, camera-lens17; host-tested, not booted)

**Corrected by the section above:** the `1.0 s` of the table's "first second" column and of point 1 is the once-a-second
limit of the `lens:` line, not the HAL's time; the HAL's camera changed 0.4-0.7 s after the switch.

zm120 ran `camera-lens15` with `oneios-camera-live-photo=0` and `oneios-camera-map=0`; zm121 ran `camera-lens16` with
`kernel-ocd3` and `runtime-post4`. Both booted. What they proved:

- Live Photo off: `live photo: off (oneios-camera-live-photo=0)` and 4 `a 4032x3024 source format is made without
  IrisSupported` lines, 0 `BWIrisStagingNode` lines (zm116: 110), photographs end `error=(null)`.
- One streaming lens: `group Back Triple Camera streams 1 of its 3 lenses`, `graph buffers wired now 9 (32 MiB)`, the
  preview asked at 1800x1350 (zm118: 2304x1650).
- The first minute (zm120 against zm118): wired 2337 MiB at +56 s (3249), compressor 2 MiB (628), jetsam available at
  the lowest 1722 MiB (709), 2 jetsam kills in the boot (198).
- cameracaptured 57-85 % of a CPU in photo mode in zm120 (zm118: 205-248 %), 102-156 % recording; the hub scales a frame in
  1.1-2.6 ms in photo mode (zm118: 4.3-6.1) and 3.0-7.0 ms in video mode (2152x1540 'x420').
- The mapped read was not exercised in zm121: `AppleH9CamIn: memory type 0: 3 frame buffers of 18890752 bytes as a
  kernel address range (not on whole pages)`, the map refused (`0xe00002c2`), frames copied; 0 `sheng-exc:
  cameracaptured`. The driver's side is the host lane's (b2848c37, `kernel-ocd4`: the buffers aligned by their
  physical address).

**What a user sees at a switch** (12 switches, 0 frames dropped in 11; `FigCaptureFrameRateMonitor`'s `Displayed Frames`
lines give the preview's rate and longest frame period a 2 s):

| Switch | Session | The first second | Gaps and the displayed preview | Exposure and colour |
|---|---|---|---|---|
| wide to ultra-wide, photo | zm120 21:16:52, zm121 21:32:20 | the wide's picture `placed at 1 / 1.78`, black around it, for 1.03 s; then the ultra-wide's | a gap of 117 and 169 ms (the HAL had no frame), 0 copies; 4 and 5 late frames; zm121's longest displayed period 170 ms | ISO 4085 f/1.7 to ISO 1510 f/1.9 at the HAL's change; blue gain 2.65 to 2.06 to 1.88 over 2 s |
| ultra-wide to telephoto, photo | zm120 21:17:04, zm121 21:32:32 | the ultra-wide's picture `cropped 7.63` (a 250x188 window scaled up) for 1.02 s; then the telephoto's | zm120: a hand-out of 269 ms, displayed 25.3 fps with a 273 ms period; zm121: 59 ms at most | blue gain 1.87 to 2.02 |
| telephoto to wide, photo | zm120 21:17:49, zm121 21:33:16 | the telephoto's picture `placed at 1 / 9.01` (a ninth of the width) for 1.0 s | zm120: a gap of 315 ms (the HAL had no frame), 0 copies, displayed 23.3 fps; zm121: 54 ms | the wide starts at ISO 1596-1708 with `AE searching`, ISO 4085 a second later: 1.3 stops darker for a second |
| wide to ultra-wide, recording | zm120 21:20:07, zm121 21:35:33 | `placed at 1 / 1.78` for 1.04 s | zm120: 54 frames dropped, 83 late, free 78 to 3 MiB, 34388 pages compressed, displayed 13-24 fps for 10 s; zm121: 0 dropped, 1 late | as in photo mode |
| to telephoto, recording | zm120 21:20:29, zm121 21:35:56 | `cropped 1.78` then `cropped 7.63` for 1.02 s | gaps of 161 ms covered by 1-3 copies; 8 and 1 late | - |
| telephoto to wide, recording | zm120 21:21:12, zm121 21:36:41 | `placed at 1 / 4.30` for 1.02 s | a gap of 96-112 ms, 1 copy; zm121: 6 late until 3.4 s after | zm121: ISO 1676 at 20 ms, then ISO 3558 and 4085 at 30 ms: 1.9 stops darker at first, 2 s to settle |

So a switch is not yet an iPhone's:

1. **The HAL takes 1.0 s to change lens** (1.00-1.04 s in all 12), with one host stream. Until its picture comes the
   plug-in has only the old lens's: going wider it is placed small with black around it, going narrower it is a blurred
   crop. The zoom animation is continuous, the picture inside it is not. The host says `a zoom change waits behind the
   requests in flight (the camera offers no CONTROL_SETTINGS_OVERRIDE ZOOM)`. The cause is on the host (the HAL's
   change and the single stream); in the plug-in only what fills the frame meanwhile can change.
2. **The HAL gives no frame for 100-320 ms at its change**, and the cover handed out 0 copies in 5 of 11 such gaps
   though it was armed with a frame kept and a copy is due 78 ms after the last frame. The gap line did not say why:
   its CPU time was always `0.0 ms` (below). Not fixed: the cause is not known from these logs.
3. **Exposure and white balance step** at the HAL's change and settle over 1-2 s (the host's AE and AWB start again on
   the new sensor). Host lane.
4. **The photograph** stops the preview: zm120 one displayed period of 1565 ms and 53 frames dropped at the first
   shutter; zm121 715 ms and 26, then 333 ms and 13 at the second. In zm120 the guest's free count was 139 MiB at the
   shutter and wired went 2076 to 2629 MiB in 2.3 s (111151 pages compressed). 3 of the photograph's 4 buffers were made
   in that (below); the other 450 MiB are the still processing's own.
5. **While recording** zm120's preview was displayed at 16-20 fps with up to 116 frames a 10 s dropped for want of a
   buffer (pool bound 11); zm121 (`runtime-post4`) dropped 0-14 a 10 s. Still displayed periods of 330-1000 ms a few
   times a minute in zm121, outside switches.

**camera-lens17** (`out/camera-lens17`, `H9ISP.mediacapture` sha256 `de2b273d7b8d3e9b...`, CDHash
`cab18036886a8a4a06eed377aa1f8b7b425cb495`; host tests: formats 7336 checks, Mac device 95, JPEG lanes 46, 0 failed;
**not booted**):

- **The photograph's buffers are topped up while the compressor is quiet** (`ocf_top_up_count`). zm120 made 1 of 4
  before the shutter (free count 324 MiB at the camera's start) and the top-up never ran: it waited for a buffer above
  the 256 MiB headroom (291 MiB free), and the free count went 282, 198, 182, 139 MiB in the 50 s to the shutter, with
  1721-1989 MiB file-backed beside it and the compressor still. The other 3 were made at the shutter in 140, 601 and
  821 ms (3273, 42903 and 64975 pages compressed meanwhile); stills 3 and 4 waited 310 and 834 ms for theirs. Now a
  look (once a second while a pool is short) also makes one buffer when the compressor took fewer than 256 pages in the
  second before, the free count is at least 96 MiB, and the free and the file-backed memory hold the buffer and
  768 MiB. The first page compressed stops the next. The line says `the guest's free memory F MiB at the start and X
  MiB file-backed`. zm121 needed no top-up (412 MiB free at the start: 4 of 4, stills waited 0.1-4.9 ms). Proof on the
  phone, in a boot that starts with less than 396 MiB free: `the photograph's buffers made before the shutter, topped
  up: N of 4` lines a second apart and `0 of them wired at the shutter` in the switch's cost line. This moves 105 MiB
  out of the shutter; it does not make the memory the still processing takes there.
- **The gap line's CPU time is read.** `clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)` stands still in the hosted
  kernel: all 39 gap lines of zm116, zm118 and zm120 said `the hub's CPU time meanwhile 0.0 ms`, the gaps that held a
  frame's scaling too. The hub's time now comes from `thread_info(THREAD_EXTENDED_INFO)`, as the stall sampler's
  (which showed the hub at 28-39 %).
- **The gap line says what the cover's sleeps ran over**: `R ms in the reads (the longest without waiting X ms; the
  cover's K sleeps ran over by at most V ms)`. The cover polls every 2 ms with `nanosleep`; a gap in the reads with 0
  copies is a sleep that ran past the HAL's next frame (V near the gap) or a hub without a CPU (V small, CPU time small).
  zm125 and zm127 had three such sleeps (74.6, 86.1 and 106.2 ms over); camera-lens20 has no sleep there.
- **The switch line splits the worst hand-out's scaling**: `scaling S: the buffer's lock and wiring B and its pages'
  first touches T of it`. zm120 had hand-outs of 269 and 240 ms that were all `scaling` (zm121's worst in a switch:
  25 ms; 145-368 ms outside switches); the rest of S is the fill, the bands and the turn.

Left, by lane. Host: the HAL's 1.0 s lens change with one stream, its 100-320 ms without a frame, AE and AWB starting
again on the new sensor; the driver's map (`not on whole pages`). GPU runtime and memory: the 450 MiB wired at the
shutter, the recording preview. Plug-in: what fills the frame during the HAL's change (black now), once the owner
chooses; the cover's missing copies and the long `scaling` hand-outs, once a boot of camera-lens17 says where they go.

## The Live Photo's intermediate JPEGs on lanes (2026-12-11, zm90-zm95; host-tested and built as `out/camera-jpeg1`, not booted)

The lanes as first built (camera-jpeg1, booted zm96). camera-jpeg2 and camera-jpeg3 below changed how a frame is
given to them, the copies and what is handed back: the current behaviour is in "zm97, and camera-jpeg3".

**What is encoded, how often, and why in software** (read in 24B156's CMCapture and CMPhoto, `out/dsc-index`, and in
zm90-zm95's logs):

- **What.** With Live Photo on, `-[BWIrisStagingNode renderSampleBuffer:forInput:]` calls
  `-[BWIntermediateJPEGCompressor newJPEGSampleBufferFromUncompressedSampleBuffer:]` of its compressor
  `intermediateJPEGCompressor` for every preview frame (`_doingJPEGCompression`). The call is synchronous, on the
  staging node's input queue. The frame is the PrimaryScaler output: 2304x1650 `420f` with the 601 matrix tag, so
  CMPhoto makes no colour conversion. The returned JPEG sample buffer replaces the frame in the 1.5 s ring. The
  staging node takes its times and attachments from it, not from the frame it gave.
- **A second compressor**, `synchronizedSlaveJPEGCompressor`, runs only with spatial over capture
  (`_spatialOverCapturePercentageToApply > 0`). Otherwise the slave frame is dropped without a JPEG.
- **Through which API.** The compressor's options (`_setupJPEGCompressionOptions:`) are: codec JPEG,
  `RequireHardwareCodec` (our hook has dropped it since zm68), `ForceHighSpeed`, `UseCodecSessionPool`,
  `PoolCompressedSurfaces`, quality controller 3 (the quality value) or 10 (a byte budget), and 8 bits (12 for a 10-bit
  frame). Each frame goes through `CMPhotoCompressionSessionOpenEmptyContainer`, `AddImage`, then
  `CloseContainerAndCopyBacking`.
- **Why in software.** There is no AppleJPEGDriver in the guest (`CMPhotoUnifiedJPEGEncoderIsHardwareAvailable` is
  false), so CMPhoto's `__encodeSW` runs AppleJPEG, with restart markers and 2 threads hard-coded. That call is between
  two dylibs of the shared cache and cannot be hooked, so the thread count cannot be raised.
- **The cost** (the hub's 10 s lines): 19-35 ms a frame most of the time, 46-77 ms under load, and up to 183 ms
  (zm95), at 11-29 JPEGs a second.
  - While the encode runs, the staging node holds the preview pool's buffer and takes no other frame.
  - So the movie got the encode's rate. The valve's `Average FPS` was 15.56 (zm90), 20.95 (zm92), 12.85 (zm94), and
    9.06 and 19.42 (zm95).
- **Back pressure.** Each compressor has a semaphore of `jpegSurfacePoolHighWaterBufferCount` permits
  (`_backPressureSemaphore`, made at the first JPEG when the allocation timeout is above 0). Each JPEG's surface holds
  a permit until it is let go (`BWIntermediateJPEGCompressedBufferAssociatedSemaphore`). A failed call gives its
  permit back, so a retry is safe.

**Ruled out:**
- More AppleJPEG threads: the call cannot be hooked.
- A smaller frame: the decoder's pool is 2304x1650.
- Compression off: about 257 MiB more RAM for the ring.
- A paravirtual JPEG device: too large a change for this gap.

**The fix** (`OneiOSCamera.c` "The Live Photo's intermediate JPEGs on lanes"; `oneios_camera_lanes.c`):

- **Lanes.** The encode runs off the staging node's queue on N lanes (`oneios-camera-jpeg-lanes=N`, 1-3, default 2),
  one thread each (QoS user-initiated).
  - Lane 0 encodes with the staging node's own compressor.
  - Each other lane uses a compressor of ours made with the same quality, rate, surface pool counts, timeout and name
    (read from its ivars).
- **Each call:**
  - copies the preview frame (its planes, the pixel buffer's and the sample buffer's attachments, its timing) into a
    buffer of ours;
  - gives the copy to the next lane, after that lane has finished its previous frame;
  - hands back the JPEG of the frame given N calls before. While the pipe fills, after the start or a flush, it hands
    back nothing for N frames.
- **The copies.** N+1 buffers of the frame's size and format are made, touched and wired on a utility queue at the
  first frame (16.4 MiB for 3). While there is none free, the preview buffer itself is kept until its encode, as before.
- **The result.** The staging node holds a preview buffer only for one copy (0.4-0.5 ms on the Mac). It waits only
  when a lane is still busy with the frame of N calls before. N frames are encoded at once, so 2 lanes take an encode
  of up to about 66 ms at 30 fps.
- **The cost of the lag.** The movie's frames reach the ring N x 33 ms late. Each keeps its own times and attachments,
  since the compressor copies them from our copy, which has the preview frame's.
- **Back pressure.**
  - A JPEG that waits for its turn holds a permit, so each lane's compressor gets 2 more permits on its semaphore after
    its first JPEG. They are given again after a new format, since that makes a new semaphore.
  - Without them, one lane could deadlock: the ring holds every permit while the staging node waits for that lane,
    and the lane waits for a permit.
- **Flush, new format and dealloc.** `flush`, `prepareForVideoFormat:` and `dealloc` of the staging node's compressor
  first wait for the lanes and drop what they had not handed back. The first two also go to our compressors.
- **The first JPEG of each compressor.** The options are made lazily inside the first call and ask for hardware, so
  that JPEG failed (`BWIrisStagingNode: 1. error -1`) and its frame was lost. Now it is made once more, in software
  (`jpeg_encode`), with lanes or without.
- **Kept on the staging node's queue, as before:**
  - a compressor of another name;
  - every compressor, once a synchronized slave frame's compressor is seen, since its JPEG goes with the primary one
    of the same frame. At most the lanes' frames around that moment pair wrongly. The S25 Ultra's graphs have shown no
    slave compressor.

**Memory and CPU:**
- The 3 copies: 16.4 MiB, wired.
- Our compressor's own JPEG surface pool, of the staging node's low and high water counts. Its first line says them.
- The two compressors share the ring, so the JPEGs in flight are about as many as before.
- CPU: 2 encodes at once, of 2 AppleJPEG threads each, on 8 cores.

**Lines (lasting):**
- At load: `jpeg: no JPEG hardware (CMPhoto): intermediate JPEG compressors are given CMPhoto's software encoder; the
  Live Photo staging node's on 2 lanes off its queue (oneios-camera-jpeg-lanes=0: on its queue, as zm90)`.
- For each staging node's compressor: `jpeg: the staging node's compressor: 2 lanes off its queue (1 of 1 compressors
  of ours made: quality Q, rate R, surface pool LO/HI, timeout T ms), ...`.
- When the copies are made: `jpeg: the lanes' copies made: 3 of 2304x1650 '420f' (16.4 MiB, 3 wired) in T ms on a
  utility queue`.
- Every 10 s while frames come: `jpeg: 10 s, the Live Photo's intermediate JPEGs on 2 lanes: N frames (F fps) given to
  the lanes, C copied (X ms each: the staging node's hold of a preview buffer), K kept uncopied (no copy free); the
  staging node waited W ms each for a lane, at most M ms; E handed back empty; D dropped at flush so far`.
- At dealloc: `jpeg: a staging node's compressor let go: N frames given to 2 lanes, D not handed back ...`.
- The hub's 10 s line (`OneiOSCaptureDevice.c`) is unchanged.
  - Its `M ms each` is now one encode on a lane, and its fps is that of every lane together.
  - Its text `(a preview buffer held for each)` no longer holds with lanes: the lanes' line gives the hold.

**Tested:**
- `tests/host.sh`: `tests/test_lanes.c` (under ASan and UBSan, and under TSan by hand) checks:
  - the order with 1-3 lanes: frame N-L handed back, from its own lane and encoder, and nothing while the pipe fills;
  - the lanes running at once;
  - drain and restart at lane 0;
  - 2 lanes of 40 ms jobs given every 25 ms never wait over 35 ms;
  - a failed job handed back as nothing in its turn;
  - no leak.
- `tests/host-mac.sh`: `tests/test_jpeg_mac.m` drives macOS's own `BWIntermediateJPEGCompressor` through the wrappers,
  24 frames at 30 fps (59 checks, 0 failed). It checks:
  - the first 2 calls hand back nothing, and every later one the JPEG of 2 frames before, with its time, its
    attachment and its picture (decoded with ImageIO);
  - the preview frame is let go right after the call;
  - a call costs less than an encode (0.52 ms against 3.4 ms on the Mac);
  - flush drops 2 and starts over;
  - dealloc frees the compressor.
  The device test still has the 2 known failures at `test_device_mac.m:125`.
- Built on the Mac (`~/OneiOS-photo4`) as `out/camera-jpeg1`. Not booted.

**Proof lines for the next boot:**
- The four `jpeg:` lines above.
- In the 10 s line: the copies near 1-3 ms, `kept uncopied` near 0, the wait near 0 outside the photograph, and
  `handed back empty` only at the starts.
- The valve's `Average FPS` near 30 (zm90-zm95: 9-21).
- The movie's frames over its time near 30 fps, for example about 45 frames over 1.5 s on each side of the still
  (zm90: `IMG_0077.MOV`, 14 frames over 0.835 s).
- No `Could not create intermediate JPEG` past the 2 frames of each start or flush.
- No -11800, and `photoIris video job successfully paired`.

**Rollback:** `oneios-camera-jpeg-lanes=0`: every JPEG on the staging node's queue, as in zm90, with the retry of the
first JPEG kept.

**Not done:**
- Not booted.
- The intermediate JPEGs' decode after the shutter is still CMPhoto's software decoder (about 185 ms a frame, "The
  Live Photo's intermediate JPEGs decoded in software").
- Not scoped to a phone: the lanes run wherever CMPhoto has no JPEG hardware, as the compressor hook always did.
  `=0` turns them off.

### zm96, and camera-jpeg2 (2026-12-11; host-tested and built as `out/camera-jpeg2`, not booted)

**zm96 booted camera-jpeg1** (`out/session-logs/zm96`, `out/photos/zm96/IMG_0088.MOV`):

- **What worked.** The Live Photo was saved and paired, with no -11800.
- **The movie did not improve.**
  - The valve's `Average FPS` was 8.18 (zm92: 20.95).
  - The movie has 13 frames over 0.918 s.
  - The valve opened `captured 1046.6ms ago`: the still's request reached the staging node 1 s late.
- **The copies came late.** `the lanes' copies made: 3 ... in 9249.6 ms` and `in 5734.1 ms`: three IOSurfaces, made
  while the guest had 25-38 MiB free. In the first 10 s, `221 kept uncopied` and the waits reached `521.0 ms`.
- **The calm 10 s windows.**
  - The staging node waited 0.0-2.2 ms a frame and copied in 0.9-1.8 ms, but got only 20.7-24.0 fps.
  - So the lanes kept up, and the missing frames never reached the staging node.
  - The hub dropped 49-340 frames a 10 s `for want of a buffer` (`no idle buffer to spare ... its bound 9 buffers`).
  - Meanwhile the preview's GPU path makes an RGBA16Float image of each 2304x1650 PrimaryScaler buffer it textures
    (`two-plane: the runtime converts it into an own RGBA16Float image, 29.0 MiB each`).
  - That is the hub's and the GPU path's part, not the staging node's.
- **The 10 s with the shutter.**
  - The guest's CPU was full: `oneios-cpu: ... cameracaptured[60] 372%` to `461%`, `(all 796%)` to `(all 800%)`.
  - Each vCPU `waited for a host CPU 17-23%` of its time.
  - The encodes took 126.5 ms each. The staging node `waited 50.2 ms each for a lane, at most 525.6 ms` and got
    5.7 fps.
  - There the lanes were the limit. While the staging node waited, the frames queued at its input held preview
    buffers too.
- **What the compressors were given.** `quality 0.00, rate 4.00, surface pool 52/57`: a byte budget
  (`QualityControllerType` 10, the budget being the compressed buffer's size). With that much room CMPhoto picks about
  quality 0.95.

**Measured on the Mac** with macOS's own `BWIntermediateJPEGCompressor` in software (`PreferSoftwareCodec`), on a
2304x1650 `420f` frame of zm96's photograph (a bench that is not committed; time each, size):

| Quality | Time each | Size |
|---|---|---|
| byte budget, rate 4 (the phone's) | 4.9 ms | 710 KB |
| quality 0.90 | 4.5 ms | 641 KB |
| quality 0.80 | 3.9 ms | 486 KB |
| quality 0.75 | 3.7 ms | 450 KB |
| quality 0.70 | 3.5 ms | 405 KB |
| quality 0.60 | 3.0 ms | 293 KB |

- The same frame without an IOSurface: 4.9 ms and 710 KB.
- 2 page faults an encode: the encoder does not map memory per frame.

**What camera-jpeg2 changes** (`OneiOSCamera.c`, `oneios_camera_lanes.c`):

- **A fixed quality.** A compressor given a byte budget gets quality 0.75 instead (`oneios_camera_jpeg_options_quality`;
  `oneios-camera-jpeg-quality=N` percent, 0 keeps the budget).
  - It costs 24% less a JPEG on the Mac, and the JPEGs are 37% smaller. The ring's surfaces hold fewer pages, and the
    software decode of the movie's frames has less to read.
  - Line, said once: `jpeg: an intermediate JPEG compressor's byte budget made a fixed quality 0.75`.
- **A busy lane is waited for at most 8 ms** (`ocl_take_within`). After that the frame is left out: the call hands back
  nothing, as for the 2 frames of each start, and the same lane is next.
  - The staging node so holds a preview buffer for at most about 8 ms and a copy. Its input no longer backs up while
    the encodes are slow.
  - The movie should get the frames the lanes can encode, spread evenly, instead of a stalled staging node and a starved
    pool.
  - `oneios-camera-jpeg-skip=0` waits as camera-jpeg1 did.
- **The copies are plain memory, not IOSurfaces.** Only the software encoder reads them.

**Lines (changed):**
- At load: `jpeg: no JPEG hardware (CMPhoto): ... at quality 0.75 ...; ... a frame left out when its lane is still
  busy after 8 ms`.
- When the copies are made: `jpeg: the lanes' copies made: 3 of 2304x1650 '420f' (16.3 MiB, 3 wired, not IOSurfaces) in
  T ms on a utility queue (made M ms, touched and wired the rest)`.
- Every 10 s: `jpeg: 10 s, ... on 2 lanes: N frames (F fps) given to the lanes, C copied (X ms each), K kept uncopied
  (no copy free); S left out (R fps: the lane still busy after 8 ms); the staging node waited W ms a frame, at most M
  ms; ...`.
- At dealloc: `jpeg: a staging node's compressor let go: N frames given to 2 lanes, S left out (a lane busy), D not
  handed back ...`.

**Tested:**
- `tests/test_lanes.c` adds `within()`: a busy lane is waited for 10 ms (9-60 ms measured), nothing is taken, the same
  lane is next, then it is taken in order. Run under ASan and UBSan, and TSan by hand.
- `tests/test_jpeg_mac.m`: 67 checks, 0 failed.
  - The quality rewrite: a budget becomes type 3 at 0.75, other keys are kept, and a quality or 0 is left alone.
  - A compressor made with rate 4, as the staging node's, says quality 0.75 after its first JPEG.
  - The lanes with the copies in plain memory.
- `tests/host.sh` passes.
- Built on the Mac (`~/OneiOS-photo4`, the other camera files as in e8abc7fd) as `out/camera-jpeg2`. Not booted.

**Proof lines for the next boot:**
- The copies line in tens of ms, not seconds.
- In the calm windows: `left out` 0 and the copies near 1 ms.
- At the shutter: the wait at most about 8 ms a frame and `left out` above 0. The staging node's frames are the hub's
  less its drops.
- The hub's `M ms each` below zm96's (18.3 ms calm, 126.5 ms after the shutter).
- `frames dropped for want of a buffer` lower in the shutter's 10 s (zm96: 340).
- The valve's `Average FPS` and the movie's frames over its time above zm96's 8.18 and 13 over 0.918 s.

**Rollbacks:**
- `oneios-camera-jpeg-quality=0`: the byte budget.
- `oneios-camera-jpeg-skip=0`: wait for the lane.
- `oneios-camera-jpeg-lanes=0`: every JPEG on the staging node's queue.

**Weighed and not done:**
- **A smaller JPEG.** The movie's decoder (`BWPhotoDecompressor`) decodes at its output's size, 2304x1650: the
  1920x1440 movie is cut from it, with room for stabilization. A half-size JPEG would need CMPhoto to scale it up in
  software and would halve the movie's detail.
- **No JPEG, YUV in the ring.** The staging node compresses whenever its quality or rate is above 0. Without
  compression its ring is `ceil(bufferingTime / targetFrameDuration) + 4`, about 50 YUV buffers of 5.5 MiB (275 MiB),
  in a guest at 25-38 MiB free.
- **Hardware JPEG through the host.** CMPhoto 24B156 has a paravirtualized guest JPEG path:
  `CMPhotoParavirtualizedGuestJPEGHardwareEncode` calls `VTParavirtualizedJPEGSessionCreate` and `...EncodeImage`, with
  the quantization tables CMPhoto chose. It runs over the same `AppleVideoToolboxParavirtualizationDriver` transport
  the codec bridge serves. Today the bridge answers its `jcap` query -12908 (`kernel/patches/oneios-hosted/codec/README.md`).
  - A host JPEG encoder answering it would take the encodes, and the decodes (`...HardwareDecode`), out of the guest.
  - It pays only if it is hardware: the host's CPUs were 656% of 800 at the shutter. The SM8750's JPEG block is
    reached through the camera HAL, not MediaCodec.
  - It is a kernel, host-bridge and runtime change of its own, not made here.
- **A lower priority for the photograph's processing**, so the movie's encodes win the CPU at the shutter: not done.
  The lanes run at user-initiated QoS.
- **Not this plug-in's part:**
  - the hub's drops for want of a PrimaryScaler buffer while the preview's GPU path holds them;
  - the still's request reaching the staging node 1 s late.

### zm97, and camera-jpeg3 (2026-12-11; host-tested and built as `out/camera-jpeg3`, not booted)

**zm97 booted camera-jpeg2** with the lens fixes of e8abc7fd (`out/session-logs/zm97`, `out/photos/zm97/IMG_0091.MOV`):

- **The movie got worse.** The valve's `Average FPS` was 2.88 (capture 15, on the telephoto) and 8.26 (capture 16,
  on the wide). `IMG_0091.MOV` has 22 frames over 2.49 s.
- **The JPEG path still held preview buffers while its copies were made.**
  - The copies were asked at the first frame and took `4653.4 ms` and `4273.6 ms` (the guest at 14-38 MiB free).
  - Meanwhile each frame's preview buffer was kept until its encode: `223 kept uncopied`, then `67 kept uncopied` in
    the first session, and `100 kept uncopied` in the second.
  - The hub dropped 50, 31 and 18 frames `for want of a buffer` in those 10 s windows.
  - With the copies made and no photograph (13:31:07), the hub dropped none: `300 frames (29.9 fps) ... 0 frames
    dropped`, and the lanes took 221 frames with none kept uncopied.
- **The 8 ms skip left frames out without need.** A frame was left out whenever its lane was still busy after 8 ms,
  and that lane was then idle until the next frame: 54 frames of 1842 over the first session. Meanwhile the staging
  node held the preview buffer for the wait (at most 26.2 ms a call).
- **At the first shutter the whole preview stalled.** The hub's window `133 frames (13.3 fps)`, `handed out in ...
  at most 2540.7 ms`, and the staging node compressed 17 frames in 10 s. So the valve's 2.88 fps was the frames that
  reached the staging node, not the lanes.
- **After the second photograph the hub dropped 100-257 frames every 10 s for 40 s** with nothing kept uncopied (the
  staging node's wait 0.1-0.4 ms a frame), and the Live Photo reserve gave 152-196 buffers each 10 s.
  - The encodes then took 55-77 ms each at user-initiated QoS, against 16-45 ms before.
  - `cameracaptured` used 332-402% and `assetsd` 95-115%.
  - The guest had 14-28 MiB free, and its compressor held 1.1-1.26 GiB (`oneios-mem` in `zm97-xnuhost.log`).
  - The preview's own path held its buffers longer under that load. The lanes, at user-initiated QoS, took about a
    core from it.

**What camera-jpeg3 changes** (`OneiOSCamera.c` "The Live Photo's intermediate JPEGs on lanes", `oneios_camera_lanes.c`):

- **The preview buffer is never kept, and the staging node never waits.**
  - Each call copies the frame into a free copy of ours (about 1 ms: the preview buffer's only hold) and puts it on a
    queue served by the lanes.
  - When no copy is free (all of them are with the lanes, or they are not made yet), the frame is left out (none is
    handed back for it). It is never kept.
  - Each call hands back the JPEG of the oldest frame put, once that one is done, in the frames' order. When none is
    done, it hands back nothing, as for a lost frame (CMCapture's `Could not create intermediate JPEG`).
  - Neither a busy lane nor a missing JPEG is waited for.
- **A queue instead of one frame a lane in turn.** `oneios_camera_lanes.c` is now a queue of at most N+1 frames
  (`ocl_put`, `ocl_get`), served by N workers, each with its own compressor. A frame waits for the first free worker,
  so no lane is idle while frames wait. Before, frame k went to lane k mod N, and a busy lane cost a frame and left the
  other idle.
- **The lanes run at utility QoS** (until camera-lens11; default QoS since camera-lens12, "zm113-zm115" above, with
  `oneios-camera-jpeg-qos=utility` the rollback), below the preview's own work. Under load the preview wins the CPU, and the movie
  gets the frames the lanes had time for. `oneios-camera-jpeg-utility=0` keeps them at user-initiated QoS, as
  camera-jpeg1 and 2.
- **The copies are made before the first frame, once for the process.**
  - They are asked at the staging compressor's `prepareForVideoFormat:` (its `BWVideoFormat`'s `formatDescription`),
    before its first frame, and again at a frame of another size.
  - One set serves every staging compressor (a mode change, a new session) and is kept until no staging node has been
    there for 30 s.
  - N+1 copies: 3 for 2 lanes, 16.3 MiB, wired, plain memory.
- **The hub's 10 s Live Photo line** now says `(the encodes; the call: the jpeg line)`: its times are the lanes'
  encodes, and the staging node's hold of the preview buffer is in the `jpeg: 10 s` line.

Weighed and not done: **a lower rate or size while the valve is closed.**
- The ring kept while the valve is closed is the movie's first half (the 1.5 s before the still). A lower rate there
  halves that half's frames.
- A smaller frame needs CMPhoto to scale it back up for the decoder (see "Weighed and not done" above).
- With utility QoS the lanes already take only the CPU the preview leaves. Idle they keep up (zm97: 221 frames in a
  calm 10 s, with no hub drop).

**Lines (changed):**
- At load: `jpeg: no JPEG hardware (CMPhoto): ... on 2 lanes off its queue (...) at utility QoS
  (oneios-camera-jpeg-utility=0: user-initiated); a frame left out when no copy is free, not waited for (...)`.
- For each staging compressor: `jpeg: the staging node's compressor: 2 lanes off its queue at utility QoS (...); each
  frame copied into one of 3 copies of ours (the preview buffer held only for the copy), a frame left out when no copy
  is free; the JPEG handed back the oldest one done (none when none is)`.
- The copies: `jpeg: the lanes' copies made: 3 of 2304x1650 '420f' (16.3 MiB, 3 wired, not IOSurfaces) in T ms on a
  utility queue, asked at the staging node's new format (...)`. Later, `jpeg: the lanes' copies let go: 3 (16.3 MiB),
  no staging node for 30 s`.
- Every 10 s: `jpeg: 10 s, the Live Photo's intermediate JPEGs on 2 lanes: N frames came (F fps), G given to the lanes
  (fps, copied in X ms each), L left out (fps: A no copy free, the lanes busy; B the copies not made yet; C no room);
  H JPEGs handed back (fps), E calls handed back none; the staging node's call (its hold of the preview buffer) X ms a
  frame, at most Y ms; D dropped at flush so far`.
- At dealloc: `jpeg: a staging node's compressor let go: N frames given to 2 lanes, L left out (no copy free), D not
  handed back ...`.

**Tested:**
- `tests/test_lanes.c` (ASan and UBSan in `tests/host.sh`, TSan by hand) checks:
  - the JPEGs in the order put, each from its worker's own encoder, at 1-3 workers;
  - workers running at once;
  - a put refused at the queue's depth, and no call waiting for an encode;
  - 2 workers of 40 ms given a frame every 10 ms: about half left out, the rest handed back;
  - a failed encode handed back as nothing in its turn;
  - `ocl_wait_room` waiting within its bound;
  - drain discarding the frames not encoded yet, and no leak.
- `tests/test_jpeg_mac.m` on the Mac (46 checks, 0 failed) uses macOS's `BWIntermediateJPEGCompressor`:
  - at 30 fps, 22 of 24 frames are handed back, in order, each with its time, attachment and picture (the copies are
    made at the first frame there);
  - a burst of 60 frames back to back: 45 handed back in order, the longest call 0.75 ms;
  - a call 0.37 ms against an encode of 4.6 ms;
  - flush, dealloc, and the quality rewrite.
  The device test has its 2 known failures at `test_device_mac.m:125`.
- Built on the Mac (`~/OneiOS-photo4`, the camera files of 16a38d88 plus this change) as `out/camera-jpeg3`.
  `H9ISP.mediacapture` CDHash 30551204ab461e9260453e9cca8e4104e52ecf5e. Not booted.
- Not tested on the Mac: the copies asked at `prepareForVideoFormat:` (the test has no `BWVideoFormat`). The phone's
  copies line says `asked at the staging node's new format` when it works, `asked at a frame` when not.

**Proof lines for the next boot:**
- The copies line `asked at the staging node's new format`, before the first `jpeg: 10 s` line. In the second session,
  no copies line: the set is kept.
- In every `jpeg: 10 s` line: the call near 1 ms, at most a few ms; `B the copies not made yet` 0 after the first
  window.
- The hub's `frames dropped for want of a buffer` 0 in every 10 s without a switch or a photograph, including the
  first one (zm97: 50 and 31).
- The valve's `Average FPS` and the movie's frames over its time above zm97's 2.88 and 8.26, and 22 over 2.49 s. Where
  the hub itself stalls at the shutter (zm97's 2540.7 ms), the movie can have no more than the frames it gives.

**Rollbacks:**
- `oneios-camera-jpeg-utility=0`: the lanes at user-initiated QoS.
- `oneios-camera-jpeg-skip=0`: a frame with no room waits for a lane's end (the preview buffer held meanwhile).
- `oneios-camera-jpeg-lanes=0`: every JPEG on the staging node's queue.
- `oneios-camera-jpeg-quality=0`: the byte budget.

**Not done:**
- Not booted.
- The hub's drops after a photograph, and the preview's stall at the shutter, come from the preview's own path under
  load (above), not from the JPEG path. They are the hub's and the GPU path's part.

## Files

| File | What |
|---|---|
| `OneiOSCaptureDevice.c` | `H9ISPCaptureDeviceCreate`: a FigCaptureDevice (CMCaptureDevice's class) with a stream for each of the back wide and the front camera that the kernel lists, and the back ultra-wide and telephoto with V54's three lens groups when the host takes a zoom (section "The back lenses"; one reader thread, the hub, feeds them all) (cached across `-EBUSY` so a second device creation never drops the front camera). Each stream's formats are the device's own `CMCapture.framework/V54/AVCaptureSession.plist` stream formats (`FigCaptureStreamFormats` of every device on the stream's port: "Back Camera"; "Front Ultra Wide Camera", "Front Virtual Camera" and "Front Ultra Wide Metadata Camera", each with its `deviceInfoBase` file; read at the first create, every key kept, companions made as CMCapture makes them, so that each AVCaptureDevice format of those files resolves). Publishes `PrimaryScaler`, `SecondaryScaler`, `StillImage`, `IntermediateTap`, `StillImageIntermediateTap`, `Depth`, and `Metadata` (`LTMThumbnail`, `PreLTMThumbnail`, `PostColorProcessingThumbnail`, `'L008'` semantic masks) in `SupportedOutputs`, preserves and returns all `VideoOutputConfigurations` / `VideoOutputsEnabled` keys (merging `Metadata` feature configs with H16ISP-compatible defaults, keeping the graphs' `PixelBufferHandler` blocks of the passive `Depth`/`StillImageIntermediateTap`/`Metadata` taps in `extra_handlers`; the passive outputs read back configured-when-set and disabled-by-default, sized from the stream's largest format), serves `ModuleInfo`, `WhiteBalanceGain`, and Torch/Flashlight properties (`TorchLevel`, `TorchActive`, `TorchOverheated`, `TorchBeamWidth`, `LowCurrentTorchEnabled`, `HighCurrentTorchEnabled`, `FlashMode`, sharing cross-stream rear `global_torch_milli` and sending lock-free IOKit `ONEIOS_CAMERA_TORCH` without `lifecycle_lock` first, falling back to cross-stream `pending_torch_*` / transient reader only on `-EBUSY`). Serializes the single active kernel stream across all device instances (`lifecycle_lock`), checks `IOSurfaceGetUseCount() > 1` via `oneios_camera_pool.c` before writing recycled pool buffers, clears stale attachments (`CVBufferRemoveAllAttachments`), keeps strictly monotonic host-time PTS, scales into `420f`, `420v`, `x420`, `x422`, `xf20`, `xf22` and `BGRA` pools, and invokes `PixelBufferHandler` without holding `s->lock`; the still lane's stills given on a still queue while the hub reads on (`still_hand_off`, `still_run`, "The stills given off the hub") |
| `oneios_camera_pool.c`, `.h` | plain C: pool acquisition that skips in-use IOSurfaces (never evicting in-use held slots and dropping frames cleanly when all pool buffers are busy) and strictly monotonic PTS calculation |
| `oneios_camera_formats.c`, `.h` | plain C: what a named stream format of the plist asks for, the keys of our stream format made from it, CMCapture 24A446's rule for "this format is that name" (`csu_resolveFormatIndexForNamedStreamFormat`, "How CMCapture picks a stream format" below), its companion table (`ocf_companion_rule`, "How CMCapture builds a companion"), `WhiteBalanceGain`'s fixed point, the per-frame `ISPMotionData` and the frame's exposure and rolling-shutter readout (`ocf_motion_times`, "The movie's video stabilization"); the still lane's slots, its next still and the bands of a page touch (`ocf_still_slot_take`, `ocf_still_lane_next`, `ocf_band`) |
| `oneios_camera_scale.c` | plain C: the kernel's NV12 frame scaled into `420f`/`420v`, `x420`/`x422` (10-bit video range), `xf20`/`xf22` (10-bit full range) or `BGRA` buffers using row copies, static LUTs, column maps (up to 8192 columns on the stack), 16.16 fixed-point YUV->BGRA and, for an output of 1 MP or more, bands of rows run at once through the caller's apply function (`oneios_camera_scale_set_apply`; the plug-in: `dispatch_apply_f`, section "The preview's faults, the scaler's bands and a photograph first"); since 2026-12-10 from a window of the frame (`oneios_camera_frame_window`: the output's `CropRect` in the active format, the format laid over the frame's centre, trimmed to the buffer's aspect; without a `CropRect` the whole frame trimmed to that aspect), so no output is stretched (the cam6 preview had a 1920x1080 frame squeezed into 884x1178); one `window:` line per output and window; `oneios_camera_touch_pages_bands` touches a buffer's pages in the same bands |
| `oneios_camera_m2m.c` | plain C: the M2M scaler in software (`oneios_m2m_transform`, `oneios_m2m_fill_black`): a source rectangle into a destination rectangle, bilinear (a box average beyond a 1.5x reduction), IOSurfaceAccelerator's symmetric-transform code (flips, quarter turn), the YUV ranges, 8-bit, 10-bit, half and float components; tested by `tests/test_m2m.c` (32 checks) |
| `oneios_camera_lanes.c`, `.h` | plain C: the Live Photo JPEG lanes (`ocl_create`, `ocl_put`, `ocl_get`, `ocl_wait_room`, `ocl_drain`): a queue of at most a depth of jobs served by N worker threads, each with its encoder (utility QoS when asked); a put refused when the queue is full, the results taken back in the order put, never waited for (camera-jpeg3); tested by `tests/test_lanes.c` (sections "The Live Photo's intermediate JPEGs on lanes" and "zm97, and camera-jpeg3") |
| `oneios_camera_m2m_objc.c` | FigM2MController without an M2M scaler: `-_initWithTransformPriority:` makes the controller with no accelerator when `IOSurfaceAcceleratorCreate` fails, and its transforms, black fills and shared events run in `oneios_camera_m2m.c` (`m2m:` lines) |
| `OneiOSInference.c` | still photos without an ANE: the Photonic engine's inference controller, IDC, learned NR and Deep Fusion answered off (`oneios_camera_photo_without_ane`, section "The photo's resource coordinator without an ANE"; `photo:` lines; `oneios-camera-inference=1` keeps CMCapture's answers); a photograph's bracket in YUV with the soft ISP kept (`oneios_camera_photo_yuv_bracket`, section "The photograph's bracket in YUV, the soft ISP kept"; `oneios-camera-raw-bracket=1` keeps CMCapture's own); CMCapture's graph state timeout raised to 60 s (`oneios_camera_graph_timeout`, section "CMCapture's graph timeout: 60 s"; `oneios-camera-graph-timeout=apple` keeps it); cameracaptured's memory named and a photograph's pools made when used (`oneios_camera_memory`, section "cameracaptured's memory in PHOTO mode, named"; `memory:` lines, the Metal textures over IOSurfaces by kind; pool capacities cut for paths not taken, `oneios-camera-pool-caps=0` keeps them; `oneios-camera-pool-ahead=1` makes the photograph's pools ahead) |
| `OneiOSCamera.c`, `.h` | the log (`ONEIOS CAMERA: ios: <process>[pid]: ...` to the unified log, `/dev/console` and `/private/var/oneios/log/camera.log`, each where the sandbox lets it), the off switch, a line when it is loaded; among its hooks the Live Photo's intermediate JPEG compressor (software CMPhoto, on lanes off the staging node's queue: section "The Live Photo's intermediate JPEGs on lanes") |
| `oneios_camera_reader.c`, `.h` | the kernel's frames, torch and zoom control: AppleH9CamIn's user client (`-DONEIOS_CAMERA_IOKIT`, the iOS build) or `/dev/oneios-camera`; sends `ONEIOS_CAMERA_SENSOR`, `ONEIOS_CAMERA_FORMAT`, `ONEIOS_CAMERA_TORCH` and `ONEIOS_CAMERA_ZOOM` (`oneios_camera_reader_set_zoom`; `oneios_camera_control_transient` for a torch or zoom command through a client of its own, without a frame buffer; section "Zoom: the reader's API"); checks each header; copies the NV12 planes, or (AppleH9CamIn's selector 3, since 2026-12-10) hands them where they lie in the kernel's buffers mapped read-only (`mapped_next`) |
| `OneiOSAVGestalt.c` | `liboneios-avgestalt.dylib`, not part of the plug-in: audiomxd's answer to AVGestalt's webcam key `AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY` (an `__interpose` of `AVGestaltGetBoolAnswer`: that key false, every other AVFCapture's), so `camera-model=V54AP` gives the Camera app V54's rear cameras without stopping VirtualAudio. Built and signed beside the plug-in (`com.oneios.avgestalt`, the second line of `cdhashes.txt`), packed as `addons/liboneios-avgestalt.dylib` (hosted 0031: `/System/Library/Extensions/`); hosted 0135 inserts it into audiomxd with `oneios-avgestalt-audio=1`, which xnuhost adds (`docs/hardware.md` 7, "The webcam key in audiomxd") |
| `build.sh` | Compatibility launcher for `oneios-tool build guest camera`; Rust owns the parallel compile, sign, checks and addon |
| `tests/host.sh` | CI: the reader against stand-ins (41 checks including `ONEIOS_CAMERA_TORCH`, `ONEIOS_CAMERA_ZOOM`, `oca_torch_request`, `oca_control_request` and `oneios_camera_control_transient`, honoring `TMPDIR`), the formats, scalers and pool lifecycle (`tests/test_formats.c`, 6534 checks with `bands()` and `motion_times()`: serial and banded scaling byte-equal and the nearest source pixel, at zm35's sizes; with the frame windows, the zoom window and the half turn: V54's named formats and companions, front device info bases, white balance gain, `420f`/`420v`/`x420`/`x422`/`xf20`/`xf22`/`BGRA` 1:1 and DDA scaling, invalid input guards, `IOSurfaceIsInUse` skipping, non-eviction of in-use held buffers, and monotonic PTS), then `host-mac.sh` |
| `tests/host-mac.sh`, `test_jpeg_mac.m` | on a Mac, macOS's own `BWIntermediateJPEGCompressor` through the JPEG wrappers and lanes (59 checks: order, times, attachments and pictures of the JPEGs, a call cheaper than an encode, flush, dealloc); built and run before the device test |
| `tests/host-mac.sh`, `test_device_mac.m` | on a Mac, our create function under macOS 27's own CMCapture: the device is of `FigCaptureDeviceGetClassID`'s class; the stream answers (port, formats from a stand-in plist, pixel size, clock, supported properties); **macOS's `BWFigCaptureDeviceVendor` makes a `BWFigCaptureDevice` over ours with our function**; a frame from a stand-in node reaches the PrimaryScaler's handler, scaled into the test's pool (35 checks; since 2026-11-23 also a `deviceInfoBase` stand-in, an FES companion and `WhiteBalanceGain`, 40 checks: written on Linux, **not run**, it needs the Mac) |

What the property names are worth: they are HakiOS's (iOS 16). (2026-11-25: the stream's output and handler names are iOS 27's
too, in 24A446's CMCaptureCore; the stream now posts its Start and Stop notifications, `oneios-camera-notify`;
`docs/hardware.md` 7, "The stream that never started".) Every property iOS 27 asks for that is not answered,
and every one it sets that is not used, is logged once by name. That list, from the first session with the
plug-in, is the next step.

## Getting it to the phone

```sh
oneios-tool build guest camera --camera-out out/userland/camera
# -> out/userland/camera/H9ISP.mediacapture, liboneios-avgestalt.dylib (since 2026-12-10), cdhashes.txt,
#    H9ISP.gpuaddon{,.cdhashes} (camera/MediaCapture/H9ISP.mediacapture and addons/liboneios-avgestalt.dylib)
# (the target: env.sh's IOS_TARGET, arm64e iOS 27 by default; IOS_MIN=16.5 IOS_TARGET=arm64-apple-ios16.5 for a 16.5
# guest, its signature then checked as arm64; the 16.5 CMCapture ABI is not proven)
# JOBS=N or oneios-tool --jobs N bounds object compilation. userland/camera/build.sh is a compatibility launcher.
# then the image build (docs/building.md section 1): the image hook takes out/userland/camera (ONEIOS_CAMERA_PLUGIN=DIR for another)
```

- The image hook (the root tweaks' `camera-plugin` tweak, `oneios-tool image tweaks`) writes it to
  `/private/var/oneios/addons/MediaCapture/H9ISP.mediacapture` in the Data seed and its CDHash to
  `overlay/userland/owner-trust.json` (library validation in `cameracaptured`). **A new seed starts the phone's Data
  store over** (settings, joined Wi-Fi networks, everything iOS wrote).
- **Without a new seed (hosted 0090, 2026-11-23):** `build.sh` also writes `H9ISP.gpuaddon` and its
  `H9ISP.gpuaddon.cdhashes` (`oneios-tool ios addon`); `oneios-tool phone addon out/userland/camera/H9ISP.gpuaddon`
  stages it as `image/kernel.kc.gpuaddon`, with the phone's `owner-trust.json` plus the plug-in's CDHash and a manifest
  for both. At the next boot the kernel writes it to `/private/var/ngpu/camera/MediaCapture/H9ISP.mediacapture` and 0056
  shows that folder instead of the seed's. With a rebuilt Metal plug-in too, one sidecar holds both: `oneios-tool ios
  addon OUT --metal out/userland/NativeAdrenoMetal.bundle --camera out/userland/camera`, then `phone addon OUT`.
  `phone addon --remove` goes back to the seed's plug-ins. The kernel must have 0090.
- **`phone addon` REPLACES the whole sidecar** (2026-12-03 lesson, live: a camera-only stage left the boot with
  `0 of the Metal plug-in`, `NativeAdrenoMetal.clients "*": not written`, no Metal at all until a combined sidecar went
  on). When the currently-staged sidecar has a Metal plug-in, never stage a camera-only `H9ISP.gpuaddon`: build the
  COMBINED one (the `--metal` command above; 0.1.57's bundle: `out/release-local/0.1.57/guest-24B156/NativeAdrenoMetal.bundle`)
  and check at the next boot: `oneios-camera-addon: … 5 of the Metal plug-in (addons/)` and
  `oneios-gpu-plugin: … library validation of NativeAdrenoMetal: error 0`.
- The kernel must have AppleH9CamIn and hosted 0056 (one kernel build has both). `addons/liboneios-avgestalt.dylib`
  is used only by a kernel with hosted 0135 and a `camera-model=` other than the default (`ONEIOSV54AP`) (the S25 Ultra's row); its
  CDHash is in the sidecar's `.cdhashes` like the plug-in's, so `phone addon` adds it to `owner-trust.json`.
- Off without a rebuild: the boot argument `oneios-camera-plugin=0` (no AppleH9CamIn, no mount), or the file
  `/private/var/oneios/camera/off` (the plug-in makes no device).

## The still-image graph and SceneClassifierVersion (Boot 15, 2026-12-06)

Boot 15 was the first boot past Boot 14's `cameracaptured` SIGABRT (the raw pool requirements array). The session then
built its graph and failed every time with FigCaptureSession **-16401** (`BWGraph.m:1395` "! error", AVFoundation
-11800, the viewfinder closed with `RuntimeError`), 71 times in one session. Just before each failure the still-image
setup set the stream's `SceneClassifierVersion` (to 1282) with requireSupported, and BWFigCaptureStream answered
**-12787** itself because the name was not in the stream's `SupportedPropertiesDictionary`. The line never appears in a
boot without the graph failure. The other lines next to it are not the cause: `apsMode does not match` and `Could not
find sync group` were in Boot 13 189 times with no graph failure. The stream now lists `SceneClassifierVersion`
(Number, ReadWrite), keeps what is set and reads it back (`tests/test_device_mac.m` checks both). Built 2026-12-06
(CDHash `3d5638c7`), staged over the Boot 15 addon with `ios addon --merge ... --camera ... --replace`. **Not booted
yet** when written. Proof: no `failed to set SceneClassifierVersion`, no `(-16401)`, and the viewfinder open.

**Booted 2026-12-06 (Boot 15d, `out/boot15d/ioslog.txt`):** `failed to set SceneClassifierVersion` is gone (the stream
logs `set (kept, no scene classifier) SceneClassifierVersion = 1282`), but the graph still failed **-16401** at the
same `BWGraph.m:1395`, 116 times in one Camera session, viewfinder closed with `RuntimeError`. So the property was one
cause, not the last one.

## The graph's format resolution, named (Boot 15d, 2026-12-06)

Where `BWGraph.m:1395` is, read with `oneios-tool sym` on 24B156's cache (`sym imm --image CMCapture 1395`, `sym
callers`, `sym stub`; tools/oneios-tool/README.md): the assert is in `-[BWGraph commitConfigurationWithID:error:]`,
taken when `-[BWGraph _resolveFormats:]` returns an error. `_resolveFormats:` walks every node's outputs and fails when
one `-[BWNodeConnection resolveCommonBufferFormat]` answers NO: `+[BWVideoFormat formatByResolvingRequirements:
printErrors:]` found no format that both ends of the connection accept (pixel formats, sizes, alignments). CMCapture
logs nothing about which connection. The step before it in the log is `-[BWPhotonicEngineNode
_setupProcessorControllerConfigurations]` (the still-image graph); `BWPhotonicEngineNode`'s video input takes 8- or
10-bit 4:2:0 (`inputIs10Bit`) plus `FigCaptureSupportedCompressedPixelFormatsForSettings` with its own width, height
and row alignments, and a second input for sensor raw stills.

`OneiOSCamera.c` (`oneios_camera_name_format_failures`, run at load) now wraps those two methods, leaving their answers
unchanged. When a connection finds no common format it logs, at most 8 times a process:

```
ONEIOS CAMERA: ios: cameracaptured[N]: format: connection 1 of this process found no common format (graph -16401): media vide
ONEIOS CAMERA: ios: cameracaptured[N]: format: from [1/k] <the output's node>
ONEIOS CAMERA: ios: cameracaptured[N]: format: to [1/k] <the input's node>
ONEIOS CAMERA: ios: cameracaptured[N]: format: output requires / input requires [i/k] <their format requirements>
ONEIOS CAMERA: ios: cameracaptured[N]: format: unmet together [i/k] <the requirements formatByResolvingRequirements could not meet>
```

and at load `format: graph format failures are named (resolveCommonBufferFormat wrapped, formatByResolvingRequirements
wrapped)`. A lasting log (only on a failure), so the next mismatch is named in one boot. Built 2026-12-06 (CDHash
`c1cbeb46`), merged over Boot 15c's addon with `ios addon --merge ... --camera ... --replace` (`out/boot15e-stage`).
**Not booted** when written.

**Booted 2026-12-06 (Boot 15e, `out/boot15e/ioslog.txt`; the Camera opened by injected touches, Cover Sheet then a
left swipe):** the wrappers loaded (`format: graph format failures are named (... wrapped, ... wrapped)`), and two
faults followed:

- **cameracaptured crashed** (`service has crashed 1 times`, 17:22:55) right after `_setupProcessorControllerConfigurations`:
  the first format failure reached the wrapper's log, which sent `description` to `-[BWNodeOutput mediaType]`'s
  answer, a FourCharCode (`'vide'`), not an object. Fixed: `fourcc()` reads it as a number. This also shows the
  -16401 format failure is real on this path too.
- **Cover Sheet camera: -12780 every build** (`FigCapturePreviewSinkPipeline.m:1092` `"pocketDetectionNode"` after
  `BWCoreMotionSuppressionStateMonitor.m:51` `"[CMSuppressionManager isAvailable]"`): a camera opened from the Cover
  Sheet or lock screen gets pocket detection, which needs CoreMotion's suppression manager, absent here. Fixed:
  `oneios_camera_disable_pocket_detection()` makes `-[FigCaptureSourceVideoFormat isPocketDetectionSupported]` answer
  NO, only when `[CMSuppressionManager isAvailable]` is not YES (load line `pocket: ...`).

Built 2026-12-06 (CDHash `5626e2f9`), host tests pass, staged as `out/boot15f-stage/kernel.kc.gpuaddon`. Proof
lines: `pocket: no CMSuppressionManager ...: pocket detection off`, no `pocketDetectionNode` assert, no cameracaptured
crash, and `format: connection 1 ...` naming the -16401 connection.

**Boot 15f (booted 2026-12-06):** the pocket gate works (`pocket: no CMSuppressionManager (not available): pocket
detection off`), no -12780, no crash. The Camera at boot is only a dasd prewarm (suspended a second later); the session
runs once the Cover Sheet's camera page stays open (`oneios-tool phone inject swipe 75 50 10 50`: a slow drag snaps
back, and the page's client is then refused as backgrounded, interruption -16403). Then every graph build failed
-16401, named by the format hook:

```text
format: connection 1 of this process found no common format (graph -16401): media vide
format: from [1/1] <BWMultiStreamCameraSourceNode> 'FrontSuperWide Camera'
format: to [1/1] <BWStillImageCoordinatorNode> 'Still Image Coordinator'
format: output requires ... HeightAlignment = 16, bgg4, ... BPRAlignment = 64, PlaneAlignment = 64
format: unmet together ( "... bgg4 ...", "... WidthAlignment = 16, HeightAlignment = 16, [bxc8, bvc8], ... BPRAlignment = 64" )
```

The coordinator's sensor-raw input takes any format (an empty `BWVideoFormatRequirements`, passthrough); the `bxc8`/
`bvc8` demand is its consumer's, the BWCompressedShotBufferNode (Responsive Shutter's ring of CMPhoto-compressed raw
frames: `sym imm --image CMCapture 0x62786338` finds both FourCCs in it and in
`FigCapturePixelFormatEquivalentRegroupedLayoutPixelFormat`). `-[FigCapturePhotonicEngineSinkPipeline
_buildStillImageSinkPipelineWithConfiguration:...]` builds that node only when the configuration's
`responsiveShutterSupported` and `fastCapturePrioritizationEnabled` are YES. A software ISP never writes Apple's
regrouped Bayer, so `oneios_camera_disable_responsive_shutter()` makes `responsiveShutterSupported` answer NO on
`FigCapturePhotonicEngineSinkPipelineConfiguration` and `FigCaptureStillImageUnifiedBracketingSinkPipelineConfiguration`
(load line `shutter: responsiveShutterSupported -> NO on 2 of 2 still pipeline configurations ...`). Built (CDHash
`a77ddd74`), host tests pass, staged as `out/boot15g-stage/kernel.kc.gpuaddon`. Proof lines: that load line, no
`format: connection` line, `transitionToSessionStatus: ... Starting Running -> Running`.

**Boot 15g (booted 2026-12-06): the shutter gate was not the cause; Boot 15h: the stream reports `bvc8` sensor raw.**
15g loaded the gate (`shutter: ... 2 of 2`), the Cover Sheet flick opened the camera page and the session started,
and every graph build still failed -16401 (about 12 a second) with the same unmet pair: the source's `bgg4` and
`[bxc8, bvc8], WidthAlignment = 16`. Reading the code again (`sym dis`) showed the BWCompressedShotBufferNode's input
is an empty requirement in passthrough: it never asked for `bxc8`. The cause is ours: the stream reported
`SensorRawPixelFormat` `bgg4`, which no iPhone18,2 ISP hands out. Apple's `H16ISP::getCVPixelFormat` gives `bvc8`
for sensor raw and CoreVideo registers it (`_pixelFormatDictionaryInit`), and the still pipeline's raw consumer takes
only `bxc8`/`bvc8`. `OneiOSCaptureDevice.c` now reports `PF_SENSOR_RAW` = `bvc8` in `SensorRawPixelFormat`,
`SensorRawOutputBufferPoolRequirements` and the raw outputs' configurations, and lists `bvc8`/`bxc8` first among
the raw outputs' formats (`bgg4` and the others stay). The raw outputs stay passive (the software ISP never writes
them). The Responsive Shutter gate stays: that node would compress raw frames we never write. The format hook
now also follows a passthrough "to" node's outputs (`format: downstream D <node>` and its `input requires`, 4
deep), so the next mismatch names the node that asks. Host tests pass (126). Staged as
`out/boot15h-stage/kernel.kc.gpuaddon`, Boot 15h. Proof lines: no `format: connection` line,
`transitionToSessionStatus: ... Starting Running -> Running`.

## What the next session's logs must show

Kernel log (`xnuhost.log`):

```
ONEIOS CAMERA: on: 3 cameras from the host so far, 3 frame buffers of 3110464 bytes, interrupt
ONEIOS CAMERA: AppleH9CamIn published: CMCapture's probe loads /System/Library/MediaCapture/H9ISP.mediacapture
oneios-camera-addon: /private/var/oneios/addons/MediaCapture over /System/Library/MediaCapture: stage 5, status 0 (...)
ONEIOS CAMERA: user client opened by cameracaptured
```

Since the camera nodes (2026-11-22), `xnuhost.log` also has `camera: iOS is told of a rear camera and a front camera
(3 cameras from the helper)`, `identity: <16 hex digits> (/chosen oneios-identity: ...)` and, from hosted 0084,
`oneios-mg-cache: identity ... (marker none): cache removed (0), marker written (0)` on the first boot of an existing
Data store (`(marker the same): cache kept` after it).

Since 2026-11-23 `xnuhost.log` also has `camera: cameracaptured is not told of the VM (owner-hide-vmm gets it): ...`,
`owner-hide-vmm=cameracaptured` in the `placed: ... boot-args` line, and (hosted 0062) `oneios-iokit: cameracaptured[N]
sysctl kern.hv_vmm_present -> 0 (the virtual machine hidden by owner-hide-vmm)`.

Since fix-audio-camera-model (2026-11-23; `docs/hardware.md` 7, "The model name stopped all audio") the model name is
in no AVGestalt table: "OneiOSAP" until 2026-12-10 and "ONEIOSV54AP" since (`camera-model=`), so `xnuhost.log` has
`camera: unique-model ONEIOSV54AP (camera-model=): CMCapture's tables
through the kernel's link to V54, ...` and the kernel's `oneios-cmcapture-model: /private/var/oneios/addons/CMCapture
over /System/Library/PrivateFrameworks/CMCapture.framework: ONEIOSV54 -> V54 (link made 0), stage 5, status 0`; iOS's log
has no `Fig assert: "modelSpecificAVCaptureSessionPlist"` with it either (CMCapture reads `ONEIOSV54/AVCaptureSession.plist`,
which is V54's), and no `Creating subport config for webcam recording` from audiomxd. With `camera-model=V54AP` there
is no `oneios-cmcapture-model:` mount (`... is there already ...: nothing mounted`) and audio stops again.

iOS's log (and `xnuhost.log` too if the sandbox lets `cameracaptured` write the console): `Camera driver AppleH9CamIn
is active` in place of "not started in time"; `ONEIOS CAMERA: ios: cameracaptured[..]: loaded`; `the device made:
stream 0 Back Camera (17 formats)`; no "Cannot create device without create function"; no `Fig assert:
"modelSpecificAVCaptureSessionPlist"` and a non-zero `cs_getBackingsForBuiltInCameras: Created N in-memory built-in
backings`. MobileGestalt logs no answers: its `still-camera` shows as the Camera icon on the home screen (and, with
`phone pull-data`, in the rebuilt cache). After the device: two `BWFigCaptureStream ... initializing` lines (`Back` and the front one) with no
`dealloc` right after the first, no `unable to find a stream with port type PortTypeBack` and no `Failed to open
streams for device Back Camera`. When the Camera app opens:
`device: streams asked for`, `the graph starts the stream`, `the first frame`, `PrimaryScaler: the first picture
given`. Lines that say where it stops: `error '...' trying to load dylib` (the mount or the trust list),
`stage 1 status 2` (no plug-in in this Data store), `the kernel's camera: Operation not permitted` (the sandbox
refused the user client), `no answer for X` (a property to add).

Since fix-camera-preview-stream (2026-11-23; the kernel with 0090, the plug-in and the Metal plug-in by `phone addon`),
the lines that prove each step, in order. `xnuhost.log`: `oneios-camera-addon: boot addon: N files (-1 none), 1 of the
capture plug-in (camera/), M of the Metal plug-in (addons/)`, then `oneios-camera-addon: /private/var/ngpu/camera/MediaCapture
over /System/Library/MediaCapture: stage 5, status 0`; with M above 0 also `oneios-gpu-addon: /private/var/ngpu/addons over
/System/Library/Extensions: stage 5`, and `oneios-gpu-plugin: ... code signature of ...: error 0` (the CDHashes trusted).
iOS's log (`phone pull-log`):
1. `ONEIOS CAMERA: ios: cameracaptured[N]: .../V54/AVCaptureSession.plist: read; .../V54/CameraSetup.plist: read`.
2. `stream Back Camera: M stream formats for 17 named formats and K companions of the plist's Back Camera; X of X resolve
   by CMCapture's rule (all)`: the plug-in's own check (a name listed after "these do not" is a key to add). Since
   fix-camera-formats (2026-11-23): `.../V54/FrontUltraWideCamera-DeviceInfoBase.plist: read` (and the Virtual and Metadata
   ones), then `stream Front Ultra Wide Camera: M stream formats for 46 named formats and K companions of the plist's Front
   Ultra Wide Camera, Front Virtual Camera, Front Ultra Wide Metadata Camera; X of X resolve by CMCapture's rule (all)`
   (2026-11-23 13:45: 8 named formats, of "Front Ultra Wide Camera" alone).
3. No `failed to copy ModuleInfo`, no `failed to copy WhiteBalanceGain`, no `Unexpected sensor ID`, no `failed to resolve
   format` (13:45 boot: `Photo[FESCompanionFormat]`, the two `[MidFrameSynchronizationOptimizedCompanionFormat]` of the
   back, all 41 of the front), no `Fig assert: "streamFormatDict"` and no `... is derived from FigCaptureStreamFormat ...,
   but that format couldn't be found` (`1080p30-16x9-422-10Bit` was a front format: its `Video-16x10-FES-30` is in the
   front device info base); `pixelFormatIsSupported` 11 times per source lookup, the ProRes RAW (`btp2`) device formats
   only. `Failed to open streams for device Back Telephoto Camera` (and Back Ultra Wide, Back Dual, Back Dual Wide, Back
   Triple, Front Infrared, Front TrueDepth, Back Time of Flight, Back LiDAR, Desk View) stays: CMCapture disables the
   devices whose port has no stream, which is V54's list without them (`OneiOSCaptureDevice.c`, `known`).
   The Camera app: no `Can't add <AVCaptureDeviceInput: ... [Front Camera]> because the device does not support
   AVCaptureSessionPresetHigh`, and its session's `building configuration: ... connections: count =` above 0.
4. No `native-metal: heap refused`; at most one `native-metal: heap options 0x600200: bits 0x600000 are not Metal's known
   ones; made without them`; no `missing NBLibrary newFunctionWithName:constantValues:pipelineLibrary:error:`, no
   `function is nil`; no `exited due to SIGSEGV` for cameracaptured.
5. With the Camera app open: `device: streams asked for (1)`, `stream Back Camera: format N`, `stream Back Camera: the
   graph starts the stream (format N)`, `stream Back Camera: reading frames through AppleH9CamIn`, `stream Back Camera: the
   first frame: 1920x1080, camera 0, turned 90`, `Back Camera PrimaryScaler: the first picture given (WxH '420f' from
   1920x1080)`: a picture on the screen. A photo: `stream: a photograph asked for StillImageCaptureNow` and `stream Back
   Camera: the photograph is given`.
6. Before the app opens, no `reading frames through AppleH9CamIn` (the camera opens at the graph's Start only).
If cameracaptured still crashes, boot with `sheng-exc-name=newfs_apfs,cameracaptured` in `xnuhost.conf`'s boot
arguments: the kernel logs each exception's pc, lr, far and return addresses (give them to `oneios-tool sym`).

## Frames scaled on the host (2026-12-11, the host's half only: `ONEIOS_CAMERA_SCALE=1`, off by default; not booted)

The host helper can now deliver frames at the size the plug-in asks even when the camera has no such size
(`runtime/bridges/camera/README.md`, "Frames scaled on the host to the guest's pool"): with `ONEIOS_CAMERA_SCALE=1` in
xnuhost's environment, a FORMAT of an even width x height that the camera lacks, within the transport's 4096x3072 and
the frame buffer's room, gives frames of exactly that size: the largest centred window of that aspect of the camera's
nearest picture, scaled bilinearly on the host (1920x1440 into 2304x1650: the window 1920x1374 at 0,32). Each frame's
header says the size; so does the START's answer. Nothing changes for a FORMAT of a size the camera has (what the plug-in
asks today), so this half alone changes nothing on the phone.

What this plug-in has to do to use it (left to this plug-in's helper; `docs/camera-redesign.md` B9, C2):

1. **Ask the pool's size.** `oneios_camera_reader.c` (`command_d(r, ONEIOS_CAMERA_FORMAT, width, height, fps, d)`)
   asks the PrimaryScaler's size of the output it fills (zm115: `PrimaryScaler: 2304x1650 '420f'`) instead of the
   active format's camera size, when there is one output to fill (with two outputs of different sizes, the larger, or
   the camera's size as now). Keep the still size (`d`) as it is.
2. **Skip the scaling when the frame is the buffer.** In the hub's fill (the frame's window,
   `oneios_camera_frame_window` and `oneios_camera_zoom_window`), when `f->width x f->height` equals the buffer's size
   and the window is the whole frame (no CropRect inside the format, zoom window 1: `crop_zoom(s) * lens_zoom` = 1),
   copy the planes row by row (or fill the buffer straight from the frame buffer selector 3 maps) instead of running the
   scaler. Otherwise scale as now from the frame given, whose picture is the centre of the camera's at the asked aspect.
3. **Keep the half turn** for the front camera (`frame_turned`): the host does not turn the picture.

Lines to show it works: the helper's start line `..., scaled on the host to 2304x1650 from its centre 1920x1374 at
0,32 (ONEIOS_CAMERA_SCALE=1)`, the hub's `hub (camera N): 10 s: ... of 2304x1650 ... scaling 0.x ms` (the copy only),
and the helper's `hal: 10 s: ... C ms a copy` for the host's cost (3.5 ms a frame on the build PC; the phone's not
measured).

## Not done

1. Run in iOS. Whether the 27 capture graph takes this device as it is, what it asks that is missing (the log
   lists it), and whether it needs more of HakiOS's replaced methods (stabilisation, noise reduction, the portrait
   prewarm): not known.
2. The front camera: since 2026-11-23 the port `PortTypeFrontSuperWide` and the formats of V54's three front devices
   with their device info bases (4896x4896 sensor formats of a square sensor; the phone's front camera gives 4:3 pictures
   up to 1920x1080, scaled). Not run with the bases (boot-jobs ran it with the 8 session formats only: no front format).
3. The device tree nodes for MobileGestalt (`/arm-io/isp` `camera-rear`, `camera-front`, `/product/camera`,
   `/product unique-model`): added 2026-11-22 (the Camera icon was not there without them: Camera.app's `SBAppTags`
   is `still-camera`). iOSPlus10 saw the app hang with the nodes and no frames on iOS 16; on 27 the source list needs
   `unique-model` first. Not run on the phone yet.
4. Stills above 4096x3072; focus, exposure and zoom from the sensor; the torch; two cameras at once (since
   camera-lens65 a multi-camera session starts, the camera that does not run giving black frames: "tg1: a
   multi-camera session").
5. The other cameras: done 2026-12-10 in another way than first planned (section "The back lenses"): the ultra-wide
   and the telephoto are streams fed by the logical back camera at the HAL's zoom, in V54's lens groups; one camera of
   the phone at a time stays. Not booted yet. Real streams of several cameras at once (depth, a slave lens's own
   picture) would need more than one camera open in `drivers/camera` and the helper.
6. ~~A way to put a new plug-in into the phone's Data store without a new seed~~: done 2026-11-23 (hosted 0090, `phone
   addon`); not run on the phone yet.
7. ~~`WhiteBalanceGain` and the companions' parameters~~: done 2026-11-23 (fix-camera-formats), not run on the phone.
   `WhiteBalanceCalibrations` (asked without requireSupported, for the source's `WhiteBalanceCalibrations`) is not
   answered; the next log says whether anything needs it.

**GDC off (zm8, 2026-12-10).** The `configure:` wrapper (`output ids:` lines) named the 5198 failure:
`-12780 on PortTypeBackSuperWide: client 420f; videoCaptureOutputEnabled geometricDistortionCorrectionOnPreviewOutputEnabled
geometricDistortionCorrectionOnVideoCaptureOutputEnabled optimizeBandwidthForPreviewOutput`. V54 gives only the ultra-wide
`geometricDistortionCorrection=true`, and an iPhone's ISP scalers do that GDC. Samsung's HAL frames are already corrected,
so `oneios_camera_no_gdc` answers NO from FigCaptureSourceAttributes `geometricDistortionCorrectionSupported`,
FigCaptureSourceConfiguration `geometricDistortionCorrectionEnabled` and the three per-output flags of the camera source
node's configuration. The phone should show `gdc: ... answered off (5 of 5)` and no `output ids:` line, and the Triple
preview should no longer be black. Booted in zm9: `gdc: ... answered off (5 of 5)` and no 5198.

**The stitcher's calibration (zm9, zm10).** With GDC off, the Triple preview's stitcher failed:
`BWAdaptiveCorrectionPreviewRegistration.m:182 "sensorDimensions"`, then `FigCapturePreviewSinkPipeline.m:1213
"stitcherNode"`, and the session tore the preview down (`FigCaptureSession.m:15770`, 522 times). BWFigVideoCaptureStream
reads `SensorDimensions` (`{width, height}`, the largest SensorWidth x SensorHeight of the lens's formats) and
`OpticalCenter` (a CGPoint dictionary, the active format's sensor centre) at init; both are answered now. zm10 proved it:
the graph builds, all three lenses get frames (`the first picture given (2304x1650 '420f' from 1920x1080)`) and the lens
buttons change the HAL's zoom. The preview was still black.

**The frames' capture ID (zm11).** `-[BWSlaveFrameSynchronizerNode renderSampleBuffer:forInput:]` pairs a master frame
with the secondary frames of the same `kFigCaptureStreamMetadata_SynchronizedStreamsCaptureID` and reads
`SynchronizedStreamsIsMaster`; our frames had neither, so every Triple preview frame was dropped (`Dropped preview
frame ... due to: VideoDeviceDroppedFrame`, 10047 times in 2 minutes of zm11, which already gave the secondary lenses
every frame). Each frame's metadata now carries the camera frame's `sequence` (the same number in every lens the hub
gives it) and whether the lens is the group's master. zm12 (2026-12-10) proved it: the 1x Triple preview is live,
upright and not stretched.

**The frame rate in the metadata (zm12).** At the first tap on .5 cameracaptured aborted, and again at every restart
(`NSInvalidArgumentException`, `Invalid frame rate`, 73 times): the stitcher's transition coordinator takes
`_currentFrameRate` from the narrower lens's `kFigCaptureStreamMetadata_CurrentFrameRate`, and the recentering spring
ramp of a lens switch (`-[BWRamp startSpringRampFrom:...frameRate:]`) throws at 0. Each frame now carries the camera's
rate (the frame header's `fps`). zm13 proved it: no abort; .5x shows the ultra-wide's field of view and back.

**The secondary lenses' statistics (zm13).** At 4x the picture stayed a crop of the wide camera: the HAL's zoom stayed
1.00 because `BWBravoStreamSelector` never made the telephoto the master. `-[BWFrameStatisticsByPortType
updateWithFrameMetadata:updateFocusDistance:]` takes every non-master lens's statistics from the master frame's
`SynchronizedStreamsSlaveMetadataByPortType`, and the selector waits for the telephoto's AE and focus to be stable
(`_focusIsStable:` wants `AFStatus` 4). Each back lens now keeps its latest frame metadata (`md_share_frame`, once a
camera frame) and the master's frames carry the others'; every frame says `AEStable`, `AWBStable`, `AFStatus` 4 and a
`LuxLevel` of 400 (a guess: the HAL's own exposure is not passed through). Line: `lens: Back Camera's frames carry the
metadata of 2 secondary lens(es)`, seen in zm14. zm14 still kept the wide lens at 8x: the selector said `reason changed
from 0 to 1 for PortTypeBack`. CameraSetup's scene thresholds are a focus distance in centimetres
(`TooCloseFocusDistanceThreshold` 21 to 100) and `TooDarkNormalizedSNRThreshold` 22.2, and our frames had neither, so
every subject read as too close and too dark for the telephoto. The frames now also say `FocusDistance` 200 (2 m) and
`NormalizedSNR` 40; the HAL still picks the real lens and focus from the zoom. Built and host-tested, not booted yet
(`out/addon-zm15`). zm15 and zm17 still kept the wide lens (reason 1). The trace (below) logged nothing more. V54's
`synchronizedStreamsSwitchOverParameters` set `autoFocusRecommendedPrimaryPortTypeEnabled`, and the statistics take the
ISP's recommendation from the frames' `AutoFocusRecommendedPrimaryPortType`; ours had none. The back lenses' frames now
recommend the telephoto (the narrowest lens), so autofocus never holds the zoom on a wider lens; the HAL does its own
close-focus fallback. Phone-booted in zm18 (2026-12-10): at the 4x button BWBravoStreamSelector logs "Recommending stream
switch from PortTypeBack to PortTypeBackTelephoto based on reason 0", the plug-in logs `group Back Triple Camera: the
master is Back Telephoto Camera` and `lens: zoom 4.30x of the wide (Back Telephoto Camera 1.00, master)`, and the host
logs `hal: camera 0 zoom 4.30`: the 4x and 8x buttons show the S25 Ultra's 3x telephoto. iOS sets no zoom on the
streams or the group past the lens choice (its stitcher crops in software: no `ZoomFactor` or
`ZoomFactorByPortTypeAndOutput` at 8x), so 8x is iOS's 2x crop of the telephoto and the 5x periscope is not reached yet.

**The 3x and 5x cameras under iOS's software zoom.** The plug-in now wraps `-[BWBravoStreamSelector
recommendMasterStreamUsingCurrentMasterStream:frameStatisticsByPortType:zoomFactor:...]` (`oneios_camera_follow_ios_zoom`,
line `lens: iOS's zoom is followed (BWBravoStreamSelector)`) and hands iOS's zoom to `oneios_camera_ios_zoom`. iOS's crop
of the master is that zoom over the master's `BaseZoomFactorsByPortType` (the ultra-wide 1, the wide 1.7754, the telephoto
7.63422). When the whole zoom passes the phone's next camera (3x of the wide with the wide master, 5x with the telephoto
master; back under 97% of it), the HAL gets the whole zoom, so Samsung's HAL takes its 3x or 5x camera, and every output
buffer gets the HAL's picture at 1/crop in its middle with black around it (`placed_rect`, `fill_outside`, all formats),
starting 4 frames after the zoom is sent (`ZOOM_PLACE_LAG`, the HAL's frames in flight): iOS's own crop of the middle
shows it at the field of view it asked for. Line (at most one a second): `lens: iOS zoom Z: <lens> crop C, the HAL Hx of
the wide (placed)`. Phone-booted in zm20 (2026-12-10, `out/session-logs/zm20`): the selector's zoom is 1.775 at 1x, 3.728 at
2x, 7.634 at 4x and 16.000 at 8x (`lens: iOS zoom 16.000: Back Telephoto Camera crop 2.10, the HAL 9.01x of the wide
(placed)`), and the host logs `hal: camera 0 zoom 9.01`: 8x is the 5x periscope, the viewfinder full and at the field of
view of 4x times 2.1 (screenshot). Between 3x and 4.3x on the wide master the HAL takes its 3x camera the same way. The
dimmed strip iOS shows above the viewfinder is black there (the periscope sees nothing outside its field of view). The selector's trace is the preference
`bwbravostreamselector_trace` of `com.apple.coremedia`.

**The secondary lenses' metadata without their frames (zm35-zm51; 2026-12-10, host-tested and built, not booted).**
Since zm34 the hub gives a secondary lens whose `StreamingOutputsEnabled` is 0 no frame at all ("The preview at the
ISP's size"), and the ultra-wide and the telephoto are such secondaries on the Triple camera (zm51: `group Back Triple
Camera: Back Ultra Wide Camera: one frame in 10 (a secondary), none on its streaming outputs`, the same for the
telephoto). Their metadata was only kept from the frames they were given (`md_share_frame` in `frame_metadata`), so it
aged out of the master's 30-frame window: from zm35 on the line said `lens: Back Camera's frames carry the metadata of 1
secondary lens(es)` once at the start (zm14-zm34: 2) and the master's frames carried none after. Without the
telephoto's statistics `BWBravoStreamSelector` never makes it the master (as in zm13-zm17), and no boot from zm21 to
zm51 has `Recommending stream switch ... to PortTypeBackTelephoto`. 4x and 8x then stay iOS's crops of the wide
master: the zoom follow gives the HAL the whole zoom (its 3x and 5x cameras) but places their pictures at 1/4.3 and 1/9
of each buffer, which iOS scales up 4.3 and 9 times. The fix: a member the hub gives no frame still shares its
metadata at least once in 5 camera frames (`ocf_member_do`, `OCF_SHARE_EVERY`; `md_share_only` builds the frame's
metadata dictionary without a picture). The line now says the count whenever it changes (`... the metadata of 2
secondary lens(es)` on the Triple camera; `0 ... (none recent: BWBravoStreamSelector keeps the master, iOS crops it)`).
Rollback: `oneios-camera-secondary-md=0` (line `oneios-camera-secondary-md=0: a secondary lens given no frame shares no
metadata`). Host test: `tests/test_formats.c` `member_shares` (every share of frames CMCapture may set, 1 in 1 to 60,
outputs on or off, reaches the master at least every 5 frames).

**zm52: the telephoto became the master, then memory ran out (2026-12-10).** zm52 booted 69c66679: `lens: Back
Camera's frames carry the metadata of 2 secondary lens(es)`, .5 the ultra-wide (`hal: camera 0 zoom 0.60`, `the master
is Back Ultra Wide Camera`), and at 4 `lens: iOS zoom 7.634: Back Camera crop 4.30, the HAL 4.30x of the wide
(placed)`, `hal: camera 0 zoom 4.30`, then the telephoto the master (18:01:51). The 4x and 8x screenshots still showed
the 1x picture because the preview was 21 s late (`Preview metrics failure. Average frame rate: 1.36 fps. Average
latency: 21.514 sec.`): the guest ran out of memory. cameracaptured's GPU memory went 840 -> 1512+872 MiB (xnuhost
`oneios-gpu-clients`), the guest's available memory 2495 -> 1471 -> 360 MiB, the hub slowed to 2.6-5 fps (`scaling
343.2 ms`, 2127-3101 page faults a frame), the tap on 8 was never taken (no `iOS zoom 16.000`), and at 18:02:12 jetsam
killed the Camera app and cameracaptured (`vm-pageshortage`). The HAL's `error 4`/`error 3` lines after it are the
camera's close, not a fault. The plug-in's memory line names the growth: `memory: Metal textures over IOSurfaces '420f'
2304x1650 plane 0 as format 540 2304x1650 (two-plane: the runtime converts it into an own RGBA16Float image, 29.0 MiB
each): 64 surfaces` (zm51: 32; distinct surfaces seen, not all alive at once). The pools of that size are the lenses'
preview pools (`Back_PrimaryScaler_BufferPool`, `BackTelephoto_PrimaryScaler_BufferPool`, 6 each) and
`BWPhotoDecompressorNode:PrimaryFormat` (21); which of them were textured the line does not say. Each is converted into
an image of its own by the Metal runtime: the GPU path's (`docs/gpu.md`, rt 0049/0050).

Fixed in the plug-in (host-tested and built, not booted):
- **`PinholeCameraFocalLength` in every frame.** `-[BWPreviewGyroStabilization _getAllMetadataFromDictionary:
  cameraMetadata:]` asserted `pinholeCameraFocalLength != 0.0f` (`BWPreviewGyroStabilization.m:946`, then `:978` and
  `:1425` -12783 and `BWPreviewStabilizationNode.m:341`) on every preview frame since the lenses came (2646 times in
  zm51), and `BWAdaptiveCorrectionPreviewRegistration.m:818` `focalLength[i]` read it from the wider and the narrower
  lens at each switch (zm52). The frames now carry it in pixels of the frame (`ocf_pinhole_focal_px`): the wide camera
  as 24 mm (35 mm equivalent), the other back lenses at their share of the zoom (`lens_of_wide`: the ultra-wide 13.5,
  the telephoto 103 mm), the front at 26 mm; about 2881 px for the wide's 4224x3024. Line: `stream NAME: frame metadata
  for format N: ..., pinhole P px, ...`.
- **The secondaries' metadata fresh in the hub's frames.** The age was counted in camera frames: at 3 fps the host made
  about 10 a read, and a lens shared every 5 reads looked 50 frames old, so the count went 1, 2, 1, 2 (17 lines in 40
  s). It is counted in the hub's reads now (`hub_tick`).
- **The 3A controls taken.** `AEWindowParams`, `Apply3AWindowSettings`, `HistogramParams`, `AEFaceDetectionMetering`,
  `AEStability`, `AEConvergenceSpeed`, `MatrixFocusParams`, `AFSearchPositions` and `LuxAdaptiveParameters` were
  refused (`failed to set ... (err=-12787)`, 80-132 times each in zm40-zm52, each a
  `FigSampleBufferProcessor_Autofocus.m:4417` -12787). They are listed and taken, not used (the HAL runs its own AE and
  AF; `stream: set (taken, not used)`).

Not fixed: `hdrSceneDetectionProcessing: HDR scene detection is enabled, but tuning is missing. Port type:
PortTypeBackTelephoto` (and `PortTypeBackSuperWide`; 161 in zm52, 242 in zm20): CameraSetup has `HDRscene_*` for
0x0972 and 0x0973 as for 0x0903, so it is not the plist; harmless so far (log lines). Proof on the next boot: no
`pinholeCameraFocalLength`, `focalLength[i]` or `failed to set AEWindowParams`; the secondary-lens line said once or
twice, not in turn; and, once the runtime's conversion memory is fixed, 4 and 8 as above.

**zm53: the photograph's frames at CMCapture's still size (2026-12-10).** zm53 booted 69c66679 with the Metal runtime's
Shared-heap textures (7b511ecb): the photograph got past the Metal textures (no `returned retTex is nil`), NRF took the
reference frame (`nrfp_addFrame: Set reference frame index to 0`), then refused the second bracket frame: `Fig assert:
"pyramidLevel0Width <= _regEng->inCfg.largestPyramidLevel0ImageWidth" at bail (RegWarpPP.m:901)` (CMImaging), then
`RegWarpPP.m:328`, `UBProcessorV4.m:4079` `ibpErr`, `UBProcessorV4.m:1777` (-73464), `Skipped adding frame number 2 of
4 (requestErr:-17401)` for frames 2-4 and the photograph -12780. The cause: the StillImage output's configuration names
no pool (`StillImage: no pool of the graph's in the configuration (1 keys)`, only `RetainedBufferCount = 4`), so the
plug-in filled a pool of its own at the format's sensor size, `4224x3024 '420f'`, while CMCapture had set the still
pipeline up for 4032x3024: its own `Back_StillImage_BufferPool` is 4032x3024 (the Photo format's
`HighQualitySensorWidth/Height`), and NRF's `Still Image Filter Processing Pool` is 2016x1512, half of it. The
registration engine's largest pyramid level 0 is that width; a 4224-wide frame is wider. Fixed (host-tested and built,
not booted): the memory hooks note the size of each `<port>_StillImage_BufferPool` CMCapture makes
(`oneios_camera_still_pool_size`: 4032x3024, or 3352x1886 and 3072x1728 for a 16:9 picture in earlier boots), and the
plug-in's StillImage pool takes the size of its port's (else the format's `HighQualitySensorWidth/Height`; the pool is
made again when that size changes). The HAL's 4080x3060 picture is scaled into 4032x3024 whole (no CropRect: the frame
trimmed to the buffer's aspect), and the still frame's `TotalSensorCropRect` is the sensor's part of that aspect,
centred (96,0 4032x3024 of the 4224x3024 sensor; `ValidBufferRect` the buffer). Rollback `oneios-camera-still-size=format`
(the format's sensor size, as zm53). Proof lines on the next boot: `StillImage: no pool of the graph's in the
configuration (1 keys): a pool of ours, 4032x3024 '420f' (the size of CMCapture's StillImage pool)`, `StillImage: window
4080x3060 at 0,0 of the 4080x3060 frame into 4032x3024`, `Back Camera StillImage: the first picture given (4032x3024
'420f' from 4080x3060)`, no `RegWarpPP.m:901`, and `nrfp_addFrame: Add frame` for frames 2-4 instead of `Skipped adding
frame number`.

**zm56: the photograph's frames in CMCapture's pixel format, 'xf20' (2026-12-10).** zm56 booted 2b2f5710: the pool
took CMCapture's size (`StillImage: no pool of the graph's in the configuration (1 keys): a pool of ours, 4032x3024
'420f' (the size of CMCapture's StillImage pool)`, `Back Camera StillImage: the first picture given (4032x3024 '420f'
from 4080x3060)`), and the same assert came at the second frame (`RegWarpPP.m:901`, 18:30:12.72; frames 2-4
-17401). Read in the 24B156 cache: `-[RegWarpPP processParameters:inputImage:]` (CMImaging) takes the input buffer's
width (or its crop's) as `pyramidLevel0Width`, halved unless its configuration says the input is level 0 already, and
`-[RegWarpPP allocateResources:imageHeight:imageFormat:...]` sets `inCfg.largestPyramidLevel0ImageWidth` to half the
width it is allocated for. `-[UBProcessorV4 _registerImages:]` (NRFV4) gives it a downsampled 8-bit copy of each frame
(`_downsampleImageForRegistration:outputImage:`, `convertInput10BitPixBuf:downsampledOutput8BitPixBuf:mtlCommandBuffer:`)
only when `-[UBProcessorV4 shouldDownsampleRWPPInputWithPixelFormat:processingType:]` answers YES: for the 10-bit
formats `xf20`, `hf20`, `pf20` and their compressed kinds (`&xf0`, `/xf0`, `|xf0`, `-xf0`, ...), not for `420f`.
CMCapture's own `Back_StillImage_BufferPool` is `'xf20'`, so its frames reach the engine at half size; ours went in
whole, twice as wide as the engine was allocated for (the reference frame, registered without that check, passed).
Fixed (host-tested and built, not booted): the plug-in's StillImage pool takes the pixel format of CMCapture's
StillImage pool as well as its size, when it is one the plug-in fills (420f, 420v, x420, x422, xf20, xf22, BGRA); the
hub fills `xf20` as it does `x420`. Rollback the same `oneios-camera-still-size=format` (the format's size, 420f). Proof
lines: `StillImage: ... a pool of ours, 4032x3024 'xf20' (the size and format of CMCapture's StillImage pool)`, `Back
Camera StillImage: the first picture given (4032x3024 'xf20' from 4080x3060)`, no `RegWarpPP.m:901`, and
`nrfp_addFrame: Add frame` for frames 2-4.

**zm55: each lens at its own field of view (2026-12-10).** zm55 booted a6906664 (the hub at 28-30 fps through the lens
switches, no kills; 4 showed the telephoto's magnified picture at once). The preview registration of the wide against
the telephoto failed all the time the wide was the master: `Fig assert: "status.pass2SPGConverged" at bail
(BWAdaptiveCorrectionPreviewRegistration.m:1463)`, then `:461` err -1, 51 times, about 1.5 a second (none while the
ultra-wide or the telephoto was the master), matching the telephoto's one frame in 15 (`group Back Triple Camera: Back
Telephoto Camera: one frame in 15 (a secondary)`). The cause: every back lens is fed from the one HAL picture and each
got it as the master did, so the telephoto's frames were the HAL's whole 1x picture while its metadata said a lens of
4.3 times the wide's focal length (`PinholeCameraFocalLength`, the 4.3x base zoom), and the ultra-wide's frames the same
picture as a lens of 0.56. Fixed (host-tested and built, not booted): each lens shows the HAL's picture at its own field
(`lens_place`, `ocf_lens_place`): the field of the HAL's picture against the wide's (the zoom sent, over the zoom the
master shows whole) over the lens's own (`lens_of_wide`); above 1 the picture is placed at 1/k in the middle as for
iOS's crop, below 1 its middle 1/k is cropped, within 10% whole (the HAL's 0.60 against the ultra-wide's 0.563). With the
wide the master at 1x the telephoto's frames are the middle 1/4.3 of the picture and the ultra-wide's that picture at
1/1.78 with black around it; with the telephoto the master the wide's frames are its 4.3x picture at 1/4.3. The change
follows the HAL's frames as the placement does (`ZOOM_PLACE_LAG`), so at a tap on 4 the telephoto shows the middle of the
wide's picture until the HAL's 4.3x arrives. Line (at most one a second a lens): `lens: Back Telephoto Camera's frames:
the HAL's picture (1.00x of the wide) cropped 4.30`. Rollback `oneios-camera-lens-place=master` (every lens as the
master, as zm55; line `oneios-camera-lens-place=master: every lens's frames placed as the master's`). Host test:
`tests/test_formats.c` `lens_places`. The group's extrinsics (11 mm offsets, guesses) were left as they are: frames of
one picture have no parallax between them, but a zero baseline may break what divides by it.
Other zm55 findings:
- `signalled err=-12786 at <>:240` (once, 18:24:56.06) came with the video encoder's load (`AVE ERR: AVE_UC_Create ...
  can not find matched driver`, -1005, 0.35 s later), not with the registration; not the camera plug-in's.
- `hdrSceneDetectionProcessing: HDR scene detection is enabled, but tuning is missing` (161 in zm52) is in none of
  zm53, zm54 and zm55.
- The zoom buttons move with the lens (shots 1 and 4, 288x624): with 1x chosen they are .5 40.3%, 1x 50%, 2 59.7%, 4
  69.8%, 8 79.5% of the width, at 71.1% of the height; once 4x is chosen the row centres on it: .5 20.3%, 1 30.2%, 2
  40%, 4x 50%, 8 59.9%. zm55's tap at 79.6% after 4x was a tap to focus (`Setting focusMode=AutoFocus
  pointOfInterest={0.928, 0.205}`, 18:25:06.94), and its tap on 1 at 50% landed on 4x.
- The front camera: the tap on the flip button reached the app (shots 7 and 8 show the front camera's controls in place
  of the zoom row, and a third control at the top), but the plug-in never opened it: xnuhost has `camera: 10 s (role
  1)` to the close and no `hal: camera 1 (front)`; iOS's log of zm55 ends at 18:25:24, before that tap, so why the
  front graph did not start is not in it. Proof wanted from the next boot: iOS's log past the flip, with `stream Front
  Ultra Wide Camera: the graph starts the stream`, `hub (camera 2): reading frames through AppleH9CamIn` and xnuhost
  `hal: camera 1 (front) ...`. The plug-in's front path was read again (stream_begin stops the back hub's members and
  starts the hub on the front camera; the front stream has no lens, so no zoom, placement or lens crop; a frame at 270
  is given half a turn): nothing found at fault.

What each lens of the stock Camera app is on the S25 Ultra (the helper's list, zm51 `oneios-camera: hal: 8 cameras`:
0 the logical back camera, zoom 0.60-10.00; 1 the front; 2 the ultra-wide; 6 the 3x telephoto; 7 the 5x periscope;
3, 4 and 5 other; the kernel is told of the five with a role). All back lenses are camera 0, so a switch is Samsung's
own within one running stream, with no close and open (a physical camera opened by itself would be about a second of
black at each switch):

| Button | iOS master, iOS zoom | HAL zoom (camera 0) | Samsung's camera | The picture |
|---|---|---|---|---|
| .5 | Back Ultra Wide, 1.0 | 0.60 (0.56 asked, clamped) | ultra-wide | whole |
| 1x | Back Camera, 1.775 | 1.00 | wide | whole |
| 2 | Back Camera, 3.73 (crop 2.1) | 1.00 | wide | iOS's 2.1x crop |
| pinch 3x-4.3x | Back Camera, crop 1.7-2.4 | 3.0-4.3 (placed) | 3x telephoto | placed at 1/crop, iOS's crop shows it |
| 4 | Back Telephoto, 7.634 (crop 1) | 4.30 | 3x telephoto (1.43x of it) | whole |
| pinch 5x+, 8 | Back Telephoto, 16.0 at 8 (crop 2.1) | 5.0 and up, 9.01 at 8 (placed) | 5x periscope | placed at 1/crop |
| front toggle | Front Ultra Wide (the kernel's camera 2) | none | the front camera (HAL camera 1) | whole, half a turn |

Above 10x the HAL's range ends: the picture stays at 10x. Proof on the next boot (iOS's log): `lens: Back Camera's
frames carry the metadata of 2 secondary lens(es)` after the Triple camera starts and no `0 ... (none recent`; at 4
`Recommending stream switch from PortTypeBack to PortTypeBackTelephoto`, `group Back Triple Camera: the master is Back
Telephoto Camera`, `lens: iOS zoom 7.634: Back Telephoto Camera crop 1.00, the HAL 4.30x of the wide` (not `Back Camera
crop 4.30 ... (placed)`); at 8 `lens: iOS zoom 16.000: Back Telephoto Camera crop 2.10, the HAL 9.01x of the wide
(placed)`; xnuhost `oneios-camera: hal: camera 0 zoom 4.30` and `zoom 9.01`. The front: `hub (camera 2): reading frames
through AppleH9CamIn`, `stream Front Ultra Wide Camera: the first frame: ..., camera 2, turned 270 (given half a turn:
iOS takes 90)`, `hub (camera 2): 10 s: N frames`, and xnuhost `hal: camera 1 (front) ...`. No boot since the hub
(zm10 on) has opened the front: its last runs (cam5, cam6, 2026-12-09) gave pictures (`Front Ultra Wide Camera
PrimaryScaler: the first picture given`), cam7 got none from the host (`no frame: Resource temporarily unavailable`,
0 frames), and nothing in the plug-in's front path was found at fault.

**The camera switches were ignored (zm16).** The guest's boot arguments are 1129 bytes, and the plug-in read
`kern.bootargs` into a 1024-byte buffer: `sysctlbyname` failed and every camera switch (`oneios-camera-lenses=0`,
`oneios-camera-notify=0`, `oneios-camera-smartstyle=1`) was ignored. `oneios_camera_boot_arg` now reads the whole string
once (line `kern.bootargs: ...: the camera switches are off` if it cannot). New switch `oneios-camera-trace=1` (a lasting
tool; set it with `boot-args-add=` in a pushed `xnuhost.conf`, since `phone conf set` does not change `boot-args-add`):
the plug-in sets the preference `bwbravostreamselector_trace` of `com.apple.coremedia` in cameracaptured, and
BWBravoStreamSelector logs why it keeps or changes the master lens (line `trace: bwbravostreamselector_trace on`).
Built and host-tested, not booted.
zm11 also showed one SIGBUS of cameracaptured at the switch to the front camera ("Data/Stack execution not permitted
... at 0x203621000, protections were read-write", a ChronoUIServices `__TEXT` page of the cache); not explained yet.

## camera-zoom1: a held finger's zoom near 3x no longer flips the HAL's zoom each step (2026-12-13, perf1)

**What the owner saw** (perf1, S25 Ultra, Instagram's story camera zoomed by a held finger dragged up and down,
`phone inject drag 50,81.7 50,55 50,81.7 50,65 50,81.7 --hold 2000 --ms 5000`): many twitches. The screen recording
(`recD/frames-analysis.tsv`) has the picture's field of view step +6.6% and -8.1% every 30-40 ms, about 25 times,
between t=9.6 and 11.3 s.

**What the logs show.** That window is exactly a `lens switch to Back Camera, the HAL's camera at 3.05x` trace (23:49:45.6
to 47.3 UTC): iOS's zoom 3.05-3.58x of the wide, the master the wide (`cam 5 6.3 mm` in every frame), 29 zoom sends
to the host in 1.8 s, and the frames' own zoom from their capture results cycling `1.02, 1.09, 1.20, 1.37, 1.02 ...`
every 3-4 frames. Two senders fought over the HAL's zoom ratio: `oneios_camera_ios_zoom` placed iOS's whole zoom on the
HAL from 3x (`lens: iOS zoom 5.755: Back Camera crop 3.24, the HAL 3.24x of the wide (placed)`), and every
`ZoomFactor` Instagram set at each step of the finger sent the lens's own field, 1.00x (`lens: zoom 1.00x of the wide
(Back Camera 1.00, ZoomFactor)`). The HAL's smooth zoom started from 1x again at each 1.00x, never reached its 3x
camera, and the placement (`zoom_place_set`) switched between the placed field and the lens's own with each send, so
the frames were placed for a framing that was not theirs, frame after frame. The HAL's own lens choice
(CONTROL_ZOOM_RATIO on the logical camera) was not the fault: it was never given a steady ratio to switch at.

**The fix.**
- While iOS's zoom is placed on a lens (`lens_placed`), that lens's `ZoomFactor` and the group's zoom are not sent
  (`lens: Back Camera's ZoomFactor 1.00 not sent: iOS's zoom is placed (the HAL 3.24x of the wide; N left out so far,
  camera-zoom1)`, at the first and every 100th); the iOS zoom alone sets the HAL's ratio. A camera's start and a new
  master send as before and end the placing.
- Hysteresis and dwell (`ocf_place_decide`): placed from 3x (5x from the telephoto), back to the lens's own field only
  below 0.92 of it (was 0.97), and no change within 500 ms of the last. Both states frame the same picture, so holding
  one longer costs no framing; a finger that wiggles across 3x moves the HAL across its own lens change at most twice a
  second.
- The per-frame placement by each frame's own zoom (camera-lens21) and the ease are unchanged: with one sender the
  frames' own zoom follows one ramp.

Host tests: `tests/test_formats.c` (`ocf_place_decide`: the switch point, 0.92, the 500 ms dwell, 5x from the
telephoto); the Mac's device test `95 checks, 0 failed`. Built as `out/camera-zoom1` (H9ISP.mediacapture CDHash
`51301ea21d334eb01dbb9fd4cb15277c9a898e70`), merged onto `out/addon-slow1` as `out/addon-zoom1/kernel.kc.gpuaddon`.
Not booted. **Proof on the phone** (the same drag): the `lens switch ... the HAL's camera at` trace's frames say a
steady `own` zoom ramp (no fall back to 1.0x between sends), the `cam` changes from 5 (wide) to the 3x camera at most
once per crossing of 3x, `the screen's largest step between two frames` at most 1.02; the `not sent: iOS's zoom is
placed` line; in a screen recording's `frames-analysis.tsv` no step over 2% that the next frame undoes.

## camera-zoom2: a hold's end eased over 400 ms, and iOS's crop guessed on its two-frame beat (2026-12-13, perf2)

**What perf2 showed** (camera-zoom1 booted; story D's screen recording, `frames-analysis.tsv`, and the `lens switch
... the HAL's camera at 2.99x` trace at 00:17:42): the ramps were steady (2.2-2.8% a step) and story E had no
alternation, but D still flipped at the reversal, and no `ZoomFactor` sender did it (one `not sent` line):
- **+7.3% then -7.3% at 9.6 s.** In low light (ISO 920) the phone's HAL took the placed 3.12x from the telephoto to
  the wide on its own (`the HAL's camera changed (physical camera 6 to 5 ...)`). When the wide's picture came the
  floor let go and what was shown went from 1.07 times what iOS asks to 1.00 in two frames (`1.07, 1.02, 1.00`;
  iOS's scaler window 1788 to 1882 to 1920).
- **±2.2% each frame** (10.4-10.7 s, 11.3-11.7 s). iOS's preview crop stepped every other frame (3.05, 2.99, 2.99,
  2.92, 2.92, 2.86 ...). Every crop was guessed (`31 guessed`), and `ocf_ios_ramp_extrapolate` carried the last
  step on: after a step it guessed another (`crop 2.99, placed for 2.92 G`), so every other frame was placed a step
  ahead of iOS's crop (`3.21x, 3.14x, 3.21x, 3.14x`).

**The fix.**
- `ocf_zoom_ease_step` (`end_ease`, on; `oneios-camera-hold-end-ease=0` as before): when the floor stops holding
  what is shown more than 2% above what iOS asks, the gap is closed over `OCF_HOLD_END_NS` (400 ms) at an even pace,
  on top of iOS's own step that way. Never faster than before, never wider than the floor: the frames are a little
  tighter than iOS asks for those 400 ms, never black. Line: `lens: a hold's end eased over 400 ms`.
- `ocf_ios_ramp_extrapolate`: when the last four crops iOS said come in equal pairs, each a step toward its target,
  a frame ahead steps on the pairs' beat (after a repeat the next frame steps, after a step it repeats). A ramp that
  steps every frame is guessed as before.

Host tests: `tests/test_formats.c` (perf2's staircase guessed with no miss, two frames ahead, a ramp of a step a
frame as before; a hold's end of 1.07: before, steps over 2.5% in a frame; now under 1% a frame over 10-13 frames,
ending at what iOS asks): `16955 ... checks, 0 failed`; the Mac's device test `95 checks, 0 failed`. Built as
`out/camera-zoom2`, merged onto `out/addon-ig5` as `out/addon-zoom2/kernel.kc.gpuaddon`. Not booted. **Proof on the
phone** (the same drag with a reversal near 3x): the `lens switch` trace's frames without `placed for` on every other
frame of a ramp; the `lens: a hold's end eased over 400 ms` line; after `the HAL's camera changed`, the trace's M
going from its hold to 1.00 over about 12 frames; in `frames-analysis.tsv` no step over 2% that the next frame undoes.

## camera-zoom3: iOS's crop guessed on a beat of two to four frames (2026-12-13, ig5)

ig5 booted camera-zoom1, not zoom2. In story 2's pinch at the HAL's 1.00x, iOS's own crop stepped about 2.4% every
third frame (every 100 ms) for 9 s, in and then out (`st2/frames-analysis.tsv`, 5.5-14.9 s). Near the reversal
(9.5-11.6 s) there were steps of 6-9% that the next frame undid. zoom2's guess knew a two-frame beat only. On a
three-frame beat it carried the last step on every frame, so it placed frames a step ahead and then a step back.
`ocf_ios_ramp_extrapolate` now reads the beat from the ring:

- r: the run of the last zoom.
- L: the whole run before it, 2 to `OCF_IOS_STAIR_MAX` (4) frames.
- Each run must be a step the same way as the one before it, toward the target.

Given those, a frame N ahead takes its first step after L - r more frames, then one step every L frames. The ring's
first run counts only once the last zoom has come twice, as zoom2 had it. A hold longer than 4 frames, or a step every
frame, is guessed as before.

`tests/test_formats.c` adds a three-frame staircase in and out, guessed one and three frames ahead within 0.2%, and a
5-frame hold that guesses no step. zoom2's two-frame checks and the lens-switch replays still pass (16958 checks, 0
failed), as does the Mac device test (95 checks). Built on the Mac as `out/camera-zoom3` (H9ISP CDHash
`8222f894da990019ddcd1528224218ee5338b3ff`), with zoom2's hold-end ease, and merged into `out/addon-ig6` (docs/gpu.md
5.23). Not booted. **Proof on the phone:** the same pinch, with `frames-analysis.tsv` steps only on iOS's own beat and
no step over 3% that the next frame undoes.

The 10 Hz staircase itself is how often iOS changed its crop. Most likely that is Instagram's zoom updates, slowed by
its busy main thread (a guess, not measured).

## camera-zoom4: a frame's own zoom checked against its picture (2026-12-13, all1)

all1 booted camera-zoom3 (addon-ig6). In story 2 (the drag up to about 3x and back) one frame was 7.0% larger than the
one before it, and the next frame 7.9% smaller (`S2/frames-analysis.tsv` at 8967 and 9018 ms; the recording's frames
at 8.97-9.02 s show the subject larger for those 50 ms, then back). Which mechanism:

- **Not the hold's end.** That was the zoom out, 1 s later (`hold ended after 1009 ms` at 01:27:32.46); its ease
  widened the window 0.7-1.1% a frame (`PrimaryScaler` lines).
- **Not the cut or the crop guess.** The cut from the HAL's camera 5 to 6 came 0.45 s later (the dissolve, 9.42 s in
  the recording). iOS's own crop moved 0.4-1% a frame through the ramp, and the switch said `0 placed for a crop more
  than 2% off iOS's`.
- **The HAL's own zoom ramp on the wide.** The switch's trace shows the wide's frames zooming themselves, 1.00 -> 2.96x,
  before the cut (`own` 1.23, 1.26, 1.29, 1.33, 1.37, 1.40, **1.52**, 1.56, 1.62 ...). The one step of 8.6% among
  steps of 2-4% is the frame at the recording's 8967 ms (the cut at 9.42 s is 14 frames later; the frame's sensor
  time @92462814-848). The placement follows each frame's result (`ocf_zoom_field`). One picture was not at the zoom its
  result said, so its subject was placed about 8% too large, and the next frame, right again, undid it.

**The fix.** While the HAL's zoom moves (a frame's said zoom is not the one asked, or changed since the frame before),
each frame's luma is made small (`ocf_luma_thumb`, 96x72). It is matched against the frame before's at the two frames'
zooms (`ocf_thumb_match_scaled`, the cut's match with its scale search, FIELDS the said zoom over the last frame's zoom
as its picture showed it). A residual scale of 2.5-15% at a correlation of at least 0.85 is the picture's own: that
frame is placed at its zoom times the scale (`ocf_own_check`, `zoom_field_own`). The next frame is checked against
that zoom, so a frame right again is left as it says. A frame after a fixed one is always checked. A result that
lags every frame by the same amount has no reference and is left as it is: it makes no step.

A settled zoom makes no thumbnail. During a move, a thumbnail reads about a tenth of the frame's luma (every other
pixel of 4 rows in 20), and the match is the cut's, on 96x72 samples; since camera-zoom5 both run on the scaler's helpers.

**Switch and line.** On with the lens hold (the S25 Ultra's row). Boot argument `oneios-camera-own-check=0`: every
frame at its result's zoom. Line once: `lens: while the HAL's zoom moves, each frame's own zoom checked against its
picture ...`. For each fixed frame (the first 20, then every 50th): `lens: a frame's picture at xS of its own zoom Z
(its result's; correlation C): placed at Z' (N of M frames checked so far)`.

**Tests.** `tests/test_formats.c` `test_own_check_zoom4`: all1's ramp, rendered with the 1.40 frame's picture at
1.52. That frame is placed at 1.520, every other frame as it says, and 7 of 9 are checked. A result that lags every
frame is not changed, except where its lag jumps: no frame steps more than 2.5% against the ones around it. Another
camera's frame is a new reference. A flat picture finds no match. Host tests `ok: 17000 ... 0 failed` (Linux and
the Mac); the Mac's device test `95 checks, 0 failed`.

**Built** on the Mac as `out/camera-zoom4` (`oneios-tool build guest camera --camera-out out/camera-zoom4`; H9ISP
CDHash `4f8a8c790fe9da3f984919c6b1d8158f96251ef0`, with zoom2's hold-end ease and zoom3's beat). Merged onto
`out/addon-ig8` as `out/addon-zoom4/kernel.kc.gpuaddon` (`oneios-tool ios addon out/addon-zoom4/kernel.kc.gpuaddon
--merge out/addon-ig8/kernel.kc.gpuaddon --camera out/camera-zoom4 --replace`; sha256
`85db015c6336c33a0b295d80bcf5466680bf71cfe2dab044abbbdbc5affd7a88`). Against ig8, only H9ISP differs. Not booted.

**Proof on the phone.** The same story drag. Look for the `lens: a frame's picture at x...` lines in the HAL's ramp
before its cut to the 3x camera, and `frames-analysis.tsv` with no step over 2% that the next frame undoes.

### camera-zoom5: the check's work and the cut's match on the scaler's helpers (2026-12-13)

The owner's rule (2026-12-11) allows no single-threaded per-frame CPU work on the frame path. zoom4's thumbnail and
match ran on one thread. So did the cut's match, `cut_align_frame`, which since camera-lens37 has made a thumbnail of
every master preview frame. Neither runs on the GPU: the cut's scale match is CPU code (`ocf_thumb_match_scaled`). Both
now run as jobs of the scaler's helpers (`oneios_camera_scale_pool_apply`; `dispatch_apply` without them,
`oneios-camera-scale-helpers=0`), the same pool that makes a frame's bands:

- `ocf_luma_thumb_apply` and `ocf_luma_thumb16_apply`: the thumbnail in `OCF_THUMB_BANDS` (8) bands of its rows.
- `ocf_thumb_match_scaled_apply`: each of the 17 scales of the first pass, then the 3 of the second, is one job.
  Both are byte for byte what one pass gives.

**Waiting.** The frame's thread still waits for this work. It needs the result for the same frame: the fix is that
frame's placement. Using the frame before's result would move the bad frame one frame later instead of removing it.
As with a frame's bands, the waiting thread takes jobs itself, a helper takes the rest, and nobody waits for a helper
that has not woken. So the time on the frame's path is the work divided across the helpers, not added to it.

**Tests.** `test_own_check_pool_zoom5`, run with 3 helpers: the thumbnails (8-bit and 16-bit) and the match (shift
alone, and with the scale) are equal to one pass, and all1's ramp is placed the same, its 1.40 frame at the 1.52 it
shows. `ok: 17013 ... 0 failed` (Linux and the Mac); the Mac's device test `95 checks, 0 failed`.

**Built** on the Mac as `out/camera-zoom5` (H9ISP CDHash `a2abef5e57afb055979a989657a0258d46fadff8`). Merged onto
`out/addon-ig8` as `out/addon-zoom5/kernel.kc.gpuaddon` (sha256
`64de28e62d45363820291577e581a6a31b3d25cab5a559896e39b11f3d5315be`). Against ig8, only H9ISP differs. It replaces
addon-zoom4. Rollback: `oneios-camera-own-check=0` (the check). Not booted.

### camera-zoom6: the frames after a cut checked as shown (2026-12-13)

**What blob0 showed.** All three video stories (addon-zoom5) had one frame +7.3-8.5% larger than the frames around it,
the next -8.1-9.0%: S1 at 8984 ms, S2 at 8980 ms, S3 at 9160 ms. It is not a camera-zoom4/5 regression. trap2
(addon-ig8, which has camera-zoom3 and neither zoom4 nor zoom5) had the same jump in its first story (+7.7/-8.1 at
8978 ms) and a smaller one in its second (+2.6/-3.0 at 8995 ms). all1's story 2 (8967/9018 ms), which zoom4 was made
for, is the same event. Each one is at the HAL's cut from the wide (physical camera 5) to its 3x camera (6), inside the
zoom in:

- The recording's zoom rises until about 9.0 s and falls from about 9.5 s. iOS's crop in the hub's trace rises until
  the cut (41.36 s in S2), stands at 3.56 until about 41.9 s, and then falls. So the jump sits at the cut.
- At the cut the HAL's last wide frames ramp their own zoom fast (blob0 S2 2.05, 2.19, 2.43, then 3.36 on camera 6;
  trap2 S1 2.29, 2.74, then 3.56). The jump is largest where that step is largest (the cut's "new picture's zoom
  x1.30-1.47 the old's": 7.3-8.5%; x1.11: 2.6%).
- The recording's frames (S2 at 8.87-9.07 s, scales found by matching the frames against each other) put the bad
  picture on the new camera's second frame: +4% (the first, the cut's own match had it at x0.982), +8%, then back.

zoom4's check never looked at that frame. It starts over at a camera change (the first frame of the new camera is its
reference). It also skips a frame whose result says the same zoom as the frame before, even while the zoom moves. An
unchecked frame that is off its zoom then becomes the reference for the next frame, which the check then misplaces
(the host test shows 5.6%).

**The fix.** The cut's match (`cut_align_frame`) already makes a thumbnail of every master preview frame, as shown
(the 8-bit preview and video's 10-bit x420). For the first `OCF_CUT_FOLLOW_FRAMES` (8) frames after a cut, each
thumbnail is now matched against the frame before at their two fields (`ocf_own_check` with the new `every` set). The
first new frame is the reference, at the field the cut's match found for it. A frame 2.5-15% off the field it was
placed for (correlation 0.85 or more) is made again at the scale its picture shows. Only that frame is changed (`again`
multiplies the cut's eased scale for the second make). The next frame is checked against this one's corrected field.
The match runs as jobs of the scaler's helpers (camera-zoom5). zoom4's check of the HAL's raw pictures now also checks
every moving frame (`every`), not only those whose result's zoom changed.

Cost: one 96x72 scaled match for each of 8 frames after a cut, on the helpers. A second make happens only for a frame
it fixes, as the cut's first frame already has.

Rollback: boot argument `oneios-camera-cut-follow=0` gives the frames after a cut as placed (the rest stays as
zoom5). `oneios-camera-cut-align=0` turns it off with the cut's alignment.

**Tests.** `test_cut_follow_zoom6` replays the cut: the last wide frame, the 3x camera's first frame, then its second
at the next one's zoom (8% off) while its result repeats the first's. Without `every` (zoom4/5) the 8% stands, and the
next three frames are misplaced against it (worst 7.4%). With `every` only that frame is placed at what it shows (within
1.5%) and the others as said. `ok: 17026 ... 0 failed` (Linux and the Mac); the Mac's device test `95 checks, 0
failed`.

**Built** on the Mac as `out/camera-zoom6` (H9ISP CDHash `f8099995c3cc56e75a407ee8aab4c394739b1bb3`). Merged onto
`out/addon-ig8` as `out/addon-zoom6/kernel.kc.gpuaddon` (sha256
`d0fc6fd72c8d944e81456a1ed369878806d5600abd284f886f6381f2785cab7c`). Against ig8, only H9ISP differs. It replaces
addon-zoom5. Not booted.

**Proof on the phone.** In iOS's log: `lens: the 8 frames after a cut between the HAL's cameras each checked ...` once,
and at a 5 -> 6 cut `lens: after the cut, a frame's picture at xS of the field placed F (its 2nd after the cut; ...):
made again at it`. In `frames-analysis.tsv` (`fov.sh`), no step over 2% undone by the next frame at the cut, about
9.0 s into each story of the zoom in-out drag.
