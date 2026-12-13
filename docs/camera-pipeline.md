# The capture pipeline around the fusion: what CMCapture asks for, stage by stage

Static analysis of iOS 27 `24B156` (CMCapture, CMPhoto, the session logs `out/session-logs/zm40` to `zm69`),
2026-12-11. Nothing in this document was booted for it: it is a requirements list for the plug-in
(`userland/camera`), the codec bridge (`kernel/patches/oneios-hosted/codec`) and the Metal runtime.

How to read it:

- **[F]** a fact read in the binary (function named) or in a log (boot named). **[G]** a guess, to be checked.
- **REQUIRED** means the stage fails without it (the assert's file:line or the error code is given when it was read);
  **optional** means there is a default or the stage is skipped.
- "Today" is what the plug-in or the runtime gives at commit `32d326ee`: **sent**, **missing** or **wrong**.
- The fusion itself (NRFV4 `UBProcessorV4`, soft LTM, CameraColorProcessing) is not here: see the placeholder
  section "NRF/UB fusion (lead)".

The tools that read this (lasting, in the repo): `oneios-tool sym dis ADDR COUNT`, `sym find`, `sym imm`, with
`ONEIOS_DSC_DIR=out/ios27-cache-24B156`; the annotated listings `out/dsc-index/<image>-24B156.ann.s` and
`out/dsc-index/keys-by-func.tsv` (the metadata keys each function reads).

**The one fact that frames the rest [F, every `ioslog.txt` from zm11 to zm68]:** no boot has logged a delivered
photograph (`Delivering still image ... err:0`); the errors seen were -1, -12780, -12787, -16800, -16808, -73343.
Everything after the fusion (sections 3 to 6) has therefore never run on the phone, and its requirements below are
read from the binary only.

## 1. From the shutter to the fusion: the capture type

### 1.1 The stages, in order

| Stage | Function | What it does |
|---|---|---|
| Settings | `-[BWFigVideoCaptureDevice stillImageCaptureSettingsWithSettings:assetBundle:flushing:]` -> `_ubStillImageCaptureSettingsWithSettings:assetBundle:flushing:` | reads the client's settings and the last frame's statistics, resolves the capture type, flags and bracket |
| Scene flags | `_ubStillImageSceneFlagsForCaptureStream:...` | a 64-bit set made from `BWFrameStatistics` against the sensor's tuning thresholds |
| Capture type | `_ubResolveStillImageCaptureTypeWithSettings:sceneFlags:hdrMode:qualityPrioritization:clientBracket:canDefer:primaryPortType:...` | the decision tree of 1.3 |
| Support | `-[BWPhotonicEngineNode captureType:supportedForPortType:]`, `_infoForCaptureType:isSupportedCaptureTypeOut:isFusionCaptureTypeOut:` | the engine says which fusion types its configuration has |
| Coordinator | `BWStillImageCoordinatorNode`, `BWStillImageFrameCoordinatorNode` | asks the stream for the bracket, collects the frames (`_handleStillImageSampleBuffer:withError:cachedStreamingBuffer:`) |
| Engine set-up | `-[BWPhotonicEngineNode _setupProcessingStateWithSettings:]` (asserts `BWPhotonicEngineNode.m:5807` to `6145`) | picks the processor controllers for the type |

### 1.2 The capture types [F]

Named by `-[BWAggdDataReporter _captureTypeStringWithPrimaryCaptureType:...]`:

| Type | Name | Needs |
|---|---|---|
| 1 | wysiwyg (single image) | one frame; still goes through the NRF controller (below) |
| 2 | flash | a flash unit (`_ubIsFlashAvailable`) |
| 3 | HDR (legacy) | not chosen by the unified-bracketing resolver |
| 4 | OIS/SIS family | long exposure brackets |
| 6 | night mode (legacy) | |
| 7 | client bracket | the client's own exposure list |
| 10 | UB (unified bracketing) | "UB.HDR" if capture flag bit 20 (an EV- frame in the plan); else by scene flags "UB.wysiwyg" (`(flags & 0xc) == 0`), "UB.NR" or "UB.NR.HR" (bit 7) |
| 11 | digital flash (Night mode) | `digitalFlashSupportEnabled`, long frames, its own tuning |
| 12 | DeepFusion | `portTypesWithDeepFusionEnabled`, sensor raw, the DeepFusion networks |
| 13 | learned fusion | `learnedFusionModeAll`, Espresso networks |
| 14 | adaptive fusion | `portTypesWithAdaptiveFusionEnabled` |
| 16 | calibration | `portTypesWithCalibrationEnabled` |

### 1.3 The decision tree [F]

`_ubStillImageCaptureSettingsWithSettings:` reads from the `FigCaptureStillImageSettings`: `qualityPrioritization`,
`HDRMode`, `flashMode`, `autoDeferredProcessingEnabled`, `speedOverQuality`, `bracketType`, `resolutionFlavor`,
`constituentPhotoDeliveryEnabled`, `rawOutputFormat`. It passes `hdrMode = 1` when the primary stream's frame
statistics have `ltmCurve == 2` and `qualityPrioritization > 1`, otherwise the settings' `HDRMode`.

The resolver, first match wins:

1. `_ubIsDigitalFlashCaptureForSettings` -> **11**.
2. `flashMode == 1` and a flash -> **2**.
3. `hdrMode == 1` -> **10**.
4. a client bracket -> **7**.
5. `flashMode == 2` and `_ubIsAutoFlashForSceneFlags` -> **2**.
6. `qualityPrioritization < 2` and `hdrMode != 2` -> **1**.
7. quality >= 2, scene flag bit 34, `learnedNRMode & 1` -> **1** (with learned NR).
8. the engine is asked for 12, 13, 14 (and 6) in turn (`captureType:supportedForPortType:`, the resolution flavor).
9. fall-through: `learnedNRMode & 3` (and no ultra-high-resolution downgrade) -> **1**; `(learnedNRMode & 17) == 17`
   -> **1**; `unifiedBracketingMode == 0` -> **1**; else `FigCapturePlatformIdentifier() <= 12 ? 10 : 1`.

Then the deferred downgrade (`autoDeferredProcessingEnabled`, `canDeferUsingActiveFSCheck:`) and
`_speedOverQualitySupportedIfEnabled:`.

**What the phone does [F, zm68 22:38:27]:** `Still image capture type:10, capture flags: 0x42000004, scene flags:0`,
the client's settings `HDR:2 quality:3`, five frames (the pre-bracket frame and four at exposure type 0): this is
"UB.wysiwyg", four equal frames fused. The plug-in answers `isLearnedNRSupported` and `isDeepFusionSupported` NO
(`OneiOSInference.c`), so steps 7 and 8 never match; with scene flags 0 type 10 came from step 3 or 9. Which of the
two is **[G]**: the plug-in does not send `LTMCurve`, so `ltmCurve == 2` should be false and step 9 the source.

### 1.4 The scene flags' inputs

`_fs_updateFrameStatisticsWithFrameMetadata` fills `BWFrameStatistics` from each preview frame. Keys it reads
(`+` sent today, `-` missing):

`+AESignals +AEStable +AFStatus +AGC +ColorCorrectionMatrix +CurrentFocusPosition +CurrentFrameRate +ExposureBias
+ExposureTime +Fnumber +FocusDistance +ispDGain +LuxLevel +NormalizedSNR +QuadraBinningFactor +sensorDGain`
`-FinalCropRect -AEAverage -AEFaceAverage -AELimitsReached -AELocked -AEStatistics -AETarget -AFLocked -AWBRGain
-AWBGGain -AWBBGain -AWBCombo{R,G,B}Gain -AWBSkin{R,G,B}Gain -AWBLocked -AWBSpatialCCMMixingFactor -CCT
-ConversionGain -DisplayStrobeRGBEstimate -FocusingMethod -FocusRegionType -HREnabled
-HyperfocalLogicalLensPosition -ISOBase -ispDGainRangeExpansionFactor -ISPMotionDataBiasErrorEstimate
-ISPMotionDataStatus -LogicalFocusLensPosition -LTMCurve -MotionFromAEMatrix -NormalizedSNRQsum -ReadNoise_1x
-ReadNoise_8x -SIFRMetadata -TimeOfFlightAssistedAutoFocusEstimatorData`

All are optional for the resolver (a missing key reads as 0 or NO). Their effect: with them missing the scene flags
stay 0 (zm68), so the low-light, HDR-scene, auto-flash and Night-mode branches never trigger. That is the wanted
state for a first photograph. The HDR decision (`_ubIsHDRCaptureUsingSceneFlags:`) is `(sceneFlags & 0x10002) != 0`
on a device without SIFR; the flags come from the AF processor's `HDRScene` property and the statistics above.

### 1.5 What each alternative needs, and the cheapest path for a YUV-only source

`_setupProcessingStateWithSettings:` requires `hasSuccessfullySetupProcessorControllersAndMemoryResources`. Every
branch, fusion or not, takes `controllerForType:6` (`BWNRFProcessorController`): the single-image branch
`_setupProcessingStateForSingleImageCaptureWithSettings:processingPlan:` does too. There is **no** path in the
Photonic-engine sink that avoids the NRF controller, except `_shouldPassthroughWithStillImageSettings:`, which is
only for a sensor-raw ("sushi") capture without preview or thumbnail.

| Path | Frames | Extra needs | For us |
|---|---|---|---|
| Type 1, single image | 1 | NRF controller in its single-frame mode; optional IDC, scaler, DeepZoom, SmartStyle, disparity (all skipped when their configuration is off) | **the cheapest**; whether NRF's single-frame mode skips registration, fusion and the gain map is the lead's part **[G: it needs fewer per-frame keys]** |
| Type 10 "UB.wysiwyg" | 4 + pre-bracket | what the fusion needs (lead) | what runs today |
| Type 10 "UB.HDR" | EV0 frames + EV- | a real EV- frame (`RequestedExposureBias`, `SIFRExposureBias`, exposure really changed), scene flags | later: needs the host camera to bracket |
| 11 Night | long frames | digital-flash tuning, per-frame motion data | not now |
| 12/13/14 | raw | sensor raw, Espresso/ANE networks | not possible from YUV |

**How to steer CMCapture to type 1 [F for the conditions, not booted]:**

- `unifiedBracketingMode == 0` on the device (`-[BWFigVideoCaptureDevice setUnifiedBracketingMode:]`, ivar at
  +0x92c): step 9 then gives 1 for every quality. The mode is set by the session from the format's and the sink
  pipeline's configuration; a hook on the setter that stores 0 is the smallest change **[G: nothing else reads the
  mode that the engine's set-up depends on]**.
- or the client asks for `qualityPrioritization` speed (< 2) with HDR off: step 6. Camera.app asks quality 3, so this
  alone does not help the stock app.

Keep this as a switch (`oneios-camera-capture-type=single|ub`), default unchanged until a boot compares the two.

## 2. NRF/UB fusion

Read from `out/dsc-index/NRFV4-24B156.ann.s` and `CameraColorProcessing-24B156.ann.s` (`fcalls.sh IMAGE 'label:'`
lists a function's calls, strings, keys and assert lines in order) and checked against boots zm63 to zm70. [F] is read
in the code or seen in a log, [G] a guess.

### 2.1 The stages, in order [F]

`BWNRFProcessorController nrfp_addFrame` (one call a frame, log "Added frame number N of M") ->
`-[UBProcessorV4 addFrame:]` -> `_perFrameProcessing:input:cfp:` (`initFrameProperties:cameraInfo:metadata:pixelBuffer:`,
`_loadFrameMetadata`, `_getExposureParameters`, `DenoiseFusePipeline addFrame:cfp:...` which builds the frame's
pyramid) and `_registerImages:` for the frames so far. After the last frame `_processUBFusion` ->
`-[UBProcessorV4 process]` -> `_multiFrameProcessing`:

1. `updateEV0ReferenceFrameIfNecessary`, `_registerImages:` (`RegWarpPP`: `convertInput10BitPixBuf:...`,
   `processReference:regionOfInterest:numKeypoints:mapping:`, `processNonReference:seedTransform:...`,
   `sanityCheckHomographyForBracketIndex:`). Asserts: `referencePixelBuffer`, `ibpErr == ibpErrCode_NoError`,
   `! _bracketProperties[idx].meta.isEVMFrame` (the reference is never the EV- frame), `numValidNonReference > 0`.
2. `_processSIFRandRefEV0IfPossible:`, `_setupFusionConfig` ("EVM frame is missing" when no frame has a negative bias:
   zm57; fixed by the real EV- frame, zm63).
3. `_nrfFuseImages`: `_processInferenceImage:...`, `DenoiseFusePipeline doHazeEstimation:...`,
   `fuseFramesWithConfig:properties:nrfPlist:batchN:...` (dense registration, the pyramids' fusion, the soft LTM through
   `SoftLTM` and CameraColorProcessing's `LTMExtractMetadataV2`, `toneMapAndDenoiseFusedFramesWithConfig:`), then
   `doGainMap:properties:output:outputHeadroom:...` into `gainMapOutputPixelBuffer`, `extractLinearBufferWithConfig:`
   when a linear output is asked, and `processor:outputReadyWithFrameType:outputPixelBuffer:outputMetadata:error:`.
4. `_prepareOutputMetadata` writes `NRFStatus`, `NRFSRLStatus`, `GainMapHeadroom`, `NRFInputBracketCount`,
   `NRFRegisteredBracketCount`, `NoiseModel` and the STF/green-ghost results on the output.

All of 1 to 3 is Metal compute and render work in `cameracaptured` (command buffer labels `FigRegToolbo...`,
`fusionCompletionBuffer`).

### 2.2 Why no photograph was delivered up to zm70 [F]

zm70's exit line (`exit: the process ends ..., called from ...`) resolves to our own Vulkan driver:
`libvulkan_freedreno.dylib` offset 0x4e1e0c, the `exit(1)` after ir3's "Compute shader (%s) which has workgroup barrier
cannot be used because it's impossible to have enough concurrent waves", reached from a pipeline compile asked by the
Metal runtime. A fusion kernel's thread group, as our runtime bakes it into the shader's `LocalSize`, is larger than ir3
can keep running at once on the Adreno 830 for a shader with a barrier, and the compiler ends the process instead of
failing the pipeline. Nothing of CMCapture's is wrong at this point: the four frames are added, registered, and the
LTM's metadata is accepted (zm69: no `LTMExtractMetadataV2` line). The fix is the GPU layer's (thread group limits
reported and baked within ir3's, and a compile failure instead of `exit`); the app's -11819 is the service's restart.

Booted since: zm72 (`6f59a792`'s driver, `oneios-gpu-observer-threads=512`) kept `cameracaptured` alive, but the 512
cap fails the engine's setup: `"_constrainedRegDownsample2D.maxTotalThreadsPerThreadgroup >= 32 * 32"`
(`CMIRawNightModeRegistrationStageV4.m:266`), resource coordinator -12786, every still -16808: Apple's kernels require
1024-thread groups. zm73 (the cap at 1024) is the first boot with a delivered photograph: `Delivering still image ...
4032x3024 err:0`, the HEIC's 48 tiles coded (`encoder: session 3 ... (HEVC 512x512): frames in 48, coded 49`), the
asset in Photos. One kernel is still refused (`ir3: compute shader ? refused: a workgroup barrier and local size
1024x1x1 needs 16 waves, at most 13 can run (branchstack 37 ...)`) and the saved picture is green with speckles; whether
the refused kernel or the encode makes it green is open. Live Photo: the movie is recorded, its processing ends -11800.

The green is the fusion's output, not the encode (2026-12-11, read from the file, `oneios-tool phone pull-photo`: IMG_0043.HEIC and .MOV, no boot). The main image is 4032x3024 8-bit 4:2:0, sRGB (nclx), 48 tiles of 512x512; about 86% of a middle tile's pixels decode to Y 0, Cb 0, Cr 0 (an all-zero NV12 buffer shows as RGB 0,135,0), with sparse red, blue and black blocks. The embedded thumbnail (416x312, scaled by CMPhoto from the same picture and coded by an encoder session of its own) shows the same picture with the same red bar. So the tile sessions coded what they were given, and the picture handed to the encoder was already empty. zm74 (70db18b4: no kernel refused) is green the same way, so the refused kernel was not the cause. The fused buffer is `420f` 4032x3024 (`Did finish processing ... ('420f', 4032x3024`); the main tiles are coded from it (surface 59, 0x1174180 bytes), the thumbnail from a copy CMPhoto scaled from it. **Guess, to prove with `runtime-still2`'s encoder line:** the GPU's writes into that surface never reach its guest memory (the engine writes it through textures; the CPU and the codec read the IOSurface's bytes), so they read a fresh, zeroed pool buffer. **Wrong; the cause, found 2026-12-11 (no boot):** the decoded picture has one bright luma texel on a 33.6-pixel grid (the scaler's 1.05 zoom of a 32-pixel grid), one valid texel of each 32x32 block of the fused surface. NRF's `LTM` (and 150 of NRFV4's kernels) write their output through an explicit imageblock whose size the stage sets with `setImageblockWidth:height:` (32x32 for `LTM`); the Metal frontend's compute encoder had no such method and the call was dropped without a line, so rt ran every imageblock 1 by 1 and each threadgroup's slice was one texel. Fixed in the frontend and the rt bridge (`docs/gpu.md` "zm73-zm75: the green photograph"); proof line: encoder session 3's `input Y` near the scene's, not 0. zm74 also has 155 `Fig assert: "(cmpLen & 0x07) == 0" at pixelSum.c:418` between the fusion and the delivery. The codec took 8-bit pictures only (`pictures: 8-bit 53, 10-bit 0`). The EXIF is as the plug-in sends it (1/60 s, f/1.7, 6.3 mm, 24 mm equivalent, pattern metering, BrightnessValue 2.32, the fallback; no ISOSpeedRating: the host gave none). The HDR gain map is declared (a 2016x1512 grid of 12 tiles) but its tiles have no data: the codec refused the `L008` surface (`errors 2 (last: step 97 value 68)`, `lookup 68: 0 planes`: the lookup takes two-plane surfaces only; gap 6). The MOV is 0.215 s with 4 video frames (5.4). A lasting line now says it on the host at each session's close: `encoder: session N closed after ...; input Y y Cb cb Cr cr (N sampled), all-zero Z (green: every picture the guest gave was empty)` (`runtime/bridges/encoder/README.md`).

### 2.3 Per-frame metadata the fusion reads

REQUIRED = a nil value stops the photograph with the line given (all seen on the phone, zm65 to zm68):

| Key | Type | Read by | Without it |
|---|---|---|---|
| `ispDGain`, `sensorDGain`, `AGC`, `ExposureTime`, `LuxLevel`, `ExposureBias` | numbers | `LTMExtractMetadataV2 extractFrom:toDriverInput:ltmGeometry:` | "`X is nil`", -73378, -12780 (zm65) |
| `RealizedExposureBias`, `ExposureTradeOffRatio`, `FaceBasedGlobalExposureBoostRatio`, `SIFRExposureBias` | numbers | same | "Missing metadata: ..." (zm67) |
| `HRGainDownRatio` when `HREnabled` | number | `extractHRGainDownRatioFrom:` | "HRGainDownRatio is nil" |
| `ColorCorrectionMatrix` | data, 9 float32 x 4096 as int16 | `extractCCMFromMetadata:toDriverInput:`, `_loadFrameMetadata`, `initFrameProperties:` | `LTMExtractMetadataV2.mm:1050`/`:353` "Missing or incorrect global CCM" (zm68; identity sent since `5d171db4`, accepted in zm69) |
| `RawSensorWidth`, `RawSensorHeight`, `SensorID`, `ValidBufferRect` | numbers, rect dictionary | `extractRectanglesInformationFrom:` | "Missing rawsensor dimensions", "Invalid input texture size" |
| `LTMLookUpTables`, `GlobalLTMLookUpTable`, `GlobalToneCurveLookUpTable` (and the `_HLG` ones for `xf20`) | data | `_getLTMCurvesFromMetadataWithKeys`, `toneMapAndDenoiseFusedFramesWithConfig:` | `GainMapStageV4.m:596` "Unable to get LTM LUT data" (zm63) |
| a frame with `BracketedExposureBias` < 0 | number | `_setupFusionConfig` | "EVM frame is missing" (zm57) |
| `PortType`, `ToneCurve`, `BlackLevel` (0 taken; with `ToneCurve` and `ColorCorrectionMatrix` it makes `inputColorSpace` 2, sent for full range frames since 2026-12-11, gap 1b) | string, number, number | `addFrame:`, `initFrameProperties:` | assert in `UBProcessorV4.m`; without `BlackLevel` the photograph green (zm84) |

The LTM kernel and the photograph's tone curves [F, read in NRFV4 24B156 and its LTM kernel's AIR (m463), 2026-12-11;
zm77-zm88]: `UBProcessorV4 initFrameProperties:` picks the frame's transfer function by its `ToneCurve` number; 1
(ours, "NRF: DefaultUBMode tuning") is a pure gamma 2 (inverse: scale 1, threshold 0, power 2; 3 would be sRGB). The
LTM kernel (`applyLTM`) turns the fused YCbCr into RGB (BT.601 full range) and squares it (`inputIsLinear` 0), applies
the CCM and the hard gain (`ispDGain` / 256 / `ispSoftDGain`: 1 for ours), takes l = (Rec709 luminance + max) / 2
(floored at 2^-10), looks it up in the darkest frame's LTM tables (the 3D `ltc` texture, sampled at (entries - 1) l)
and scales the RGB by ltc(l) / l, then by gtcRatio(ltc) / max(ltc, 1/255) (`gtcRatio`: the darkest frame's
`GlobalLTMLookUpTable`, which NRF scales to end at 65535), then looks each channel up in `gtcFinal` (the EV0 frame's
`GlobalToneCurveLookUpTable`, `-[ToneMappingCurves setToneCurvesWithLTC:GTC:...]`; its flex-point shift needs UTM, off
here) and goes back to YCbCr. A neutral grey Y comes out gtcFinal(gtcRatio(ltc(Y^2))). `gtcFinal` is skipped only
when LTMParams' byte 128 is set (`outputMode` 1); the photograph runs in `outputMode` 0: every boot's readback has
`performLTM` writing textures 9 and 2, which it binds in mode 0 (mode 1 writes 10 and 11). The log's
`LTMOutputMode_FinalLuma 1` is the plist's choice, not that mode (the earlier reading here, that the photograph skips
`gtcFinal`, was wrong). The input colour space does not change the kernel (the ToneMappingStage line is the same in
zm77 to zm88); it changes the level of the fused frame: in input colour space 2 it sits at the darkest (EV-) frame's
level (zm88: LTM input luma 0.157, the EV- pyramid 0.155, the EV0 pyramid 0.267; zm84 in space 1: 0.265), and the
darkest frame's tables must bring it back up.

None of our curves were used before 2026-12-11: `-[UBProcessorV4 _nrfFuseImages]` asks `isHazeCorrectionEnabled:`
(SoftLTM: YES when the tuning's PortType entry has `Features.EnableHazeEstimation`), and `doHazeEstimation:...` runs
Smart HDR's soft LTM (CameraColorProcessing's LTMProcessor) on the EV0 and the darkest frame's pyramid, then
`processLTMMetadata:...` writes its tables and global curves over each frame's. zm77-zm88's `ltc` texture is
`R16Unorm 65x16` (ours have 33 entries), `gtcRatio` mean 0.452 and `gtcFinal` mean 0.669 (ours were the identity, 0.5),
in every boot alike. So f1d828ca (the square root as `GlobalToneCurveLookUpTable`, zm78) and cb988f00 (the square root
in the LTM tables) changed nothing, and zm88's dark photograph is the soft LTM's curves on a fused frame at the EV-
level: 0.157 in, 0.118 out (encoder `input Y 28`, the stills' 68). The fix (gap 1b; `userland/camera/README.md` "The
photograph's tone"): the soft LTM answered off, and our curves made for this kernel, with 65 entries: a 33-entry table
goes into a texture `-updateToneCurveAllocationsWithLTC:` makes at a fixed 33 x 8 x 6 (an iPhone ISP's 8 x 6 tiles), and
16 x 12 tiles fall outside it (zm89: all zero, the photograph black); 65 or 129 entries get entries x validWidth x
validHeight.

Sent today: all of the above. Read but optional (a default is taken; values matter for the picture, not for a
photograph to exist) and **not sent**: the AWB gains (`AWBRGain/GGain/BGain`, the `Combo`, `Skin` and `Computed`
ones, `AWBSpatialCCMMixingFactor`, `AWBSkinCCMMixingFactor`, `CCT`), read by `_loadFrameMetadata`,
`_getExposureParameters`, `H13FastAWB` and `extractAWBMetadataFromMetadata:` (the last only with the spatial CCM, off
for us); the noise model's `ReadNoise_1x`, `ReadNoise_8x`, `ConversionGain`, `SensorBlackLevel`
(`_getExposureParameters`, `CMINoiseModels`): without them the denoiser's strength is not matched to the sensor,
which is the place to tune noise reduction [G on the effect]; `AEAverage`, `AETarget`, `AELocked`, `LTMLocked`,
`AverageFocusScore`, `ispDGainRangeExpansionFactor`, `ispSoftDGain`, `LensShadingModulationWeight`,
`QuadraInverseBinningGainFactor`; faces (`DetectedObjectsInfo` / `HumanFaces` / `ObjectsArray` with `Rect`,
`ConfidenceLevel`, `AngleInfoRoll`, `AngleInfoYaw`) for the face-weighted tone mapping; `DistortionOpticalCenter`,
`SkinColorCorrectionMitigationMatrix`, `Stationary`, `RequestedExposureBias`. The full table per function is
`out/dsc-index/keys-by-func.tsv` (rebuilt from the dumps), 112 keys read by NRFV4, CMImaging and CameraColorProcessing
that the plug-in does not send: most belong to the raw (Bayer) path (`SoftISP*`, `H13Fast*`, `RawNightMode*`,
`LearnedNR*`), which a YUV source never enters.

### 2.4 The single-frame mode (question of 1.5) [F]

`-[UBProcessorV4 processSingleImage]` skips registration, the EV- requirement and the pyramids' fusion, but runs the
same haze estimation, `denoiseSingleImage:...` (the same LTM keys of 2.3 except the EV- frame), the flare source
detector and `doGainMapOnSingleFrameWithFrameIndex:`. It reads `ColorProcessingMode` and the lens shading gain map
attachments (optional). So type 1 needs one frame instead of four and less GPU work, not fewer keys; it uses the same
compute kernels' family, so it does not avoid 2.2 by itself [G]. Keep type 10 (it is the HDR photograph the owner
asks for) and fix 2.2.

## 3. From the fused picture to the file

The graph after the engine (`FigCapturePhotonicEngineSinkPipeline _buildStillImageSinkPipeline...`, node names as
built): PhotonicEngine -> Resizing (`BWStillImageScalerNode`) -> [inference routers, depth, matting, SmartStyle fan
out: all conditional] -> `BWStillImageFilterNode` -> `BWMeteorHeadroomNode` -> `BWFlexGTCNode` ->
`BWStillImageTurnstileNode` -> Encoder (`BWPhotoEncoderNode`) -> `BWStillImageSampleBufferSinkNode`.

### 3.1 The pools the engine allocates [F, zm68]

| Pool | Size, format | Use |
|---|---|---|
| `Back_StillImage_BufferPool` | 4032x3024 `xf20` x4 | the plug-in's frames (sent, zm56) |
| `PhotonicEngine:PrimaryFormat` | 4032x3024 `420f` x2 | the fused picture |
| `GainMap` | 2016x1512 `L008` | the HDR gain map |
| `PersonSegmentationMask`, `PersonSemanticsSkin`, `PersonSemanticsSky` | 2016x1512 `L008` | filled only when the networks run |
| `DemosaicedRaw`, soft-ISP outputs | 4032x3024 `hf20`, `bveh`, `b64h` | raw paths, unused from YUV |
| `SuperBravo_SensorRawBufferPool` | 4224x3024 `bvc8` | raw, unused |
| `Still Image Filter Processing Pool` | 2016x1512 | filters |

Metal needs: render targets and textures for `L008` (R8Unorm), `420f` (two-plane 8-bit), `xf20` (two-plane 10-bit
full range), `hf20` (two-plane 16-bit float). `hf20` is only touched if a soft-ISP stage runs **[G]**.

### 3.2 Scaler, filters (optional stages)

- `BWStillImageScalerNode renderSampleBuffer:`: `VTPixelTransferSession` (software path works without IOKit) or
  `VTFillPixelBufferBorderWithBlack`; reads `FinalCropRect`, `StillSettings`. Failure text: "Failed to handle input
  image ... client will not get an image back" (`BWStillImageScalerNode.m:594`). Today: nothing missing known.
- `BWStillImageFilterNode`: Core Image filters for the legacy photo filters, SmartStyle, portrait effects. With no
  filter chosen and SmartStyle off (the plug-in answers `isSmartStyleRenderingSupported` NO) it passes the buffer on.
- SmartStyle, TextureStyle, subject relighting, semantic segmentation, person mattes: each is gated by the format's
  capability getters and the inference scheduler. zm68: `BWPhotoEncoderController prepareForCurrentConfiguration
  ToBecomeLive: No inference engine created -- inferenceScheduler is nil`. So none runs today, and none is REQUIRED
  for a plain photograph.

### 3.3 Gain map (HDR photograph): `BWMeteorHeadroomNode`, `BWFlexGTCNode`

Both run only when the sample buffer carries a gain map (made by NRF's GainMapStage).

- `BWMeteorHeadroomNode renderSampleBuffer:`: reads `ExposureTime`, `PortType`, `DetectedFacesArray`, the image gain
  (`FigCaptureComputeImageGainFromMetadata`: `AGC`, `ispDGain`, `sensorDGain`), the valid rect; sets
  `MeteorHeadroom`, `MeteorPlusGainMapAverage`. Soft failures: "Failed to determine validRect, skipping Meteor
  processing" (`BWMeteorHeadroomNode.m:401`), the same for `gainMapValidRect` (`:361`). Today: keys sent.
- `BWFlexGTCNode renderSampleBuffer:`: REQUIRED when it runs: `FaceBasedGlobalExposureBoostRatio`
  (`BWFlexGTCNode.m:193`, sent) and **`BrightnessValue`** (`:196`, **missing**); also the gain map buffer (`:176`),
  the gain map metadata (`:260`), crop rects. Proposed: send `BrightnessValue` (CFNumber, APEX Bv: `log2(N^2 / t) -
  log2(ISO / 3.125)`, from the host's exposure time and ISO).
- Encoder side: `_newGainMapAuxiliaryImagePropertiesForEncodingScheme:` reads `FlexRangeMetadataDictionary`,
  `HDRAlternateGainMapModelCurve` and the pixel buffer's colour primaries (P3 D65 expected); these are written by the
  nodes above, not by the plug-in.

Without a gain map the photograph is SDR and these stages are skipped. That is acceptable for a first photograph.

### 3.4 The encoder: `BWPhotoEncoderNode` -> `BWPhotoEncoderController` -> `BWCMPhotoEncoderManager` -> CMPhoto

| Step | Function | Asks CMPhoto for |
|---|---|---|
| Session | `-[BWCMPhotoEncoderManager initWithDeferredPhotoProcessorEnabled:]` | `CMPhotoCompressionSessionCreate` with `UseCodecSessionPool`, `ForceHighSpeedEncode`, a `CMPhotoSurfacePool` |
| Prewarm | `_handlePrewarmForMainImageForEncodingScheme:...` | `CodecType`, `PrimaryImage`, `ReserveImageHandle`, `ImageOrientation`, `MaxPixelSize`, `IncludeThumbnailWithOptions` |
| Container | `openContainerWithOptions:settingsID:` | `CMPhotoCompressionSessionOpenEmptyContainer`, `kCMPhotoCompressionContainerOption_Format` |
| Main image | `_encodePhotoForEncodingScheme:...`, `_addQualityOptionsToDictionary:...` | `kVTCompressionPropertyKey_Quality`, `Tiling` ("Default" or "12MPAndLarger"), `QualityControllerType` and parameters (HEVC quantization scaling matrix preset), `MaxPixelSize`, `ImageOrientation`, `ProvidedImageHandle`; `addMainImage:` -> `CMPhotoCompressionSessionAddImage(Async)` |
| Aux images | `_addOrPrewarmAuxImagesIfNeededForEncodingScheme:...` | gain map, depth, mattes: only those present on the sample buffer |
| Close | `closeContainerAndCopySurfaceOut:` | the file's bytes in an IOSurface |

**HEIC through the paravirtual encoder [F]:** CMPhoto writes HEIC with VideoToolbox's tile session (`ests`, `epti`,
`etil`, `ecti`), which the codec bridge answers and the phone's `c2.qti.hevc.encoder` codes (96x96 to 8192x8192,
Main10; tiles in `420v`, `420f`, `x420`, `xf20`; `docs/hardware.md` 7g). zm68: the prewarm for the photograph ran
without error (`Prewarmed for captureID:15 err 0` 22:38:20.96, `ParavirtualizedVideoEncoder_CreateInstance... hvc1
-> 0`, `closeContainer (err:0)`), and `tile session 512x512` and `416x312` (the thumbnail) were opened. So the path
is usable; it has coded widgets and screenshots, never a 12 MP photograph.

Risks, all **[G]** until a photograph reaches the encoder:

1. **The `L008` gain map.** The bridge's step 101 refuses a tile surface that is not `420v`, `420f`, `x420` or
   `xf20`. A gain map is a monochrome (4:0:0) auxiliary image; CMPhoto may hand `L008` tiles. Proposed: take `L008`
   in `etil` and code it as 4:2:0 with a constant chroma plane of 128 (the SPS still says 4:2:0, which decoders
   accept for an auxiliary image), or hold the gain map back until booted.
2. **Tile count.** 4032x3024 in 512x512 tiles is 48 tiles in one session, each a surface lookup and a round trip
   (about 70 us a syscall): fine, but the session pool's timeout (`CodecSessionPoolTimeoutMilliseconds`) and
   `ForceHighSpeedEncode` assume a hardware encoder.
3. **JPEG.** There is no JPEG hardware (`jcap` answered -12908, no `AppleJPEGDriver`). A JPEG photograph ("Most
   Compatible") must be coded by CMPhoto in software. `BWPhotoEncoderController` sets no "require hardware" option
   for the main image [F: only `BWIntermediateJPEGCompressor` sets `RequireHardwareCodec`], so it should fall back
   **[G]**.

### 3.5 Thumbnail, preview, EXIF and maker note

- Thumbnail: inside the container (`IncludeThumbnailWithOptions`), a second small tile session (zm68: 416x312).
- Preview image for the client: `_generatePreviewForSampleBuffer` (pixel transfer; not read in detail).
- EXIF, `FigCaptureMetadataUtilitiesCreateMetadataAttachments`: `+AESignals +ExposureBias +ExposureTime +Fnumber
  +FocalLength +ExposureMode +PortType +SIFRExposureBias +SynchronizedStreamsCaptureID` sent; `-BrightnessValue
  -ISOSpeedRating -ISOBase -FocalLenIn35mmFilm -DigitalZoomRatio -MeteringMode -Sharpness -ImageUniqueID
  -BracketedExposureBias -ExifOrientation` missing. All optional (the tag is left out or computed), but a photograph
  without ISO and 35 mm focal length looks wrong in Photos. Proposed values: `ISOSpeedRating` and `ISOBase` from the
  host's sensitivity, `FocalLenIn35mmFilm` from the lens table, `MeteringMode` 5 (pattern), `DigitalZoomRatio` 1.0.
- Maker note, `_fcmu_makerNoteMetadata` (81 keys) and `FigCaptureMetadataUtilitiesCreateMakerNoteFlatDictionary`:
  sent `AESignals AEStable BracketedCaptureSequenceNumber CurrentFocusPosition FocusDistance LuxLevel PortType
  SensorID OriginalPresentationTimeStamp`; missing `AEAverage AETarget AEMatrix AFStable CCT SensorTemperature
  ISPMotionDataStatus HDR_ToneMapped FocusAccelerometerVector SphereMode/Status` and the NRF/flare/noise-model
  results that the processors write. All optional: each is copied if present.
- White balance for the DNG and the maker note, `_BWCopyWhiteBalanceMetadata`: `AWBRGain AWBGGain AWBBGain`, the
  combo and skin gains, `CCT`: all missing; `ColorCorrectionMatrix` sent (identity, not booted). Optional here; the
  fusion's need for them is the lead's.

### 3.6 Delivery and assetsd

`BWStillImageSampleBufferSinkNode` hands the encoded surface to the session, which sends it to the client
(AVFoundation's `AVCapturePhoto`); Camera.app writes it through `assetsd`. Nothing of ours is in that path. Not
verified on the phone: no photograph has been delivered. When `cameracaptured` dies in between, the client gets
-11819 (`AVErrorMediaServicesWereReset`): that is the zm68 app error at 22:38:31, a consequence of the exit in
section 2, not a fault of its own.

### 3.7 The zm68 symptoms explained

| Line | Cause [F] |
|---|---|
| `CMPhotoDecompressionSession signalled err=-16992 at :930` | `CMPhotoDecompressionSessionCopyPooledJPEGHWSession`: `JPEGDeviceInterface_openDriverConnection` found no `AppleJPEGDriver` |
| `JPEGDecompressSurface : Picture decode failed: FFFFFFFFE00002CD` | the same call's result, `kIOReturnNotOpen` |
| who decodes | `BWPhotoDecompressor` of the Live Photo movie's tail pipeline (`irisIntermediateJPEGPhotoDecompressorNode`, pool `BWPhotoDecompressorNode:PrimaryFormat` 2304x1650 `420f` x21); `_setupDecompressionOptions` sets `kCMPhotoDecompressionOption_AccelerationMode` = 2 (hardware only) |
| app error -11819 | `cameracaptured` exited (section 2) |

The Live Photo's staged frames are JPEG-compressed by `BWIntermediateJPEGCompressor` (in software, after the
plug-in's hook) and then cannot be decompressed, because the decompressor demands hardware: 3 to 4 failures per Live
Photo in zm65, zm67 and zm68. See 5.2 for the fix.

## 4. Deferred processing

- **When a photograph is deferred [F]:** `autoDeferredProcessingEnabled` in the settings, and
  `-[BWDeferredCaptureContainerManager canDeferUsingActiveFSCheck:]`, and the capture type is 12, 13 or 14
  (`_ubDeliverDeferredPhotoProxyImageForCaptureType:...`), or type 1 with the learned-NR flag (bit 7) or bit 18.
  Types 10 and plain 1 are never deferred. With DeepFusion and learned NR answered NO by the plug-in, **no
  photograph of ours is deferred**.
- **The format's gate:** `-[FigCaptureSourceVideoFormat isDeferredPhotoProcessingSupported]` reads the format
  dictionary's `DeferredPhotoProcessingSupported`.
- **What the container needs:** `BWDeferredContainer` stores the intermediates (`BWDeferredBufferIntermediate`,
  compressed through CMPhoto with `AllowExperimentalCodecs`) under the capture's UUID in the deferred store, and
  deferredmediad rebuilds the graph (`FigCaptureDeferredProcessingEngine`) with raw DeepFusion inputs. Not read
  further: it is not reachable from YUV.
- **Seen [F, zm68 22:38:41]:** assetsd started deferredmediad (`captureDeferredPhotoProcessor_Prewarm`); it logged
  `BWDeferredContainer.m:1262 "UUID" Could not create UUID` (a prewarm with no container) and loaded our GPU
  plug-in. Harmless, but it costs RAM and a second Metal device.
- **Recommendation:** keep deferral off. It already is in effect; to make it explicit and to stop the engine from
  allocating the `DeepFusion deferred synthetic intermediate pool` and `deferred fusion map pool` (seen in zm68),
  answer `isDeferredPhotoProcessingSupported` NO in `OneiOSInference.c`'s table **[G: that this removes the pools]**.

## 5. Live Photo

**2026-12-11:** with boot argument `oneios-camera-live-photo=0` the Photo format is made without `IrisSupported`
and nothing of this section runs (no `BWIrisStagingNode`, no movie): `userland/camera/README.md`, "Live Photo off
with `oneios-camera-live-photo=0`" (camera-lens14, host-tested, not booted). The rest of the section is Live Photo on.

### 5.1 What the 3 s movie needs: `BWIrisStagingNode`

The node keeps a ring of the preview stream's frames (`bufferingTime`, `targetFrameDuration`), audio and metadata,
and on a photograph cuts 1.5 s before and after the still's time.

| Input | Read in | Need | Today |
|---|---|---|---|
| `OriginalPresentationTimeStamp` (attachment, CMTime) | `_hostPTSForSampleBuffer:` | REQUIRED to place the still among the video frames | sent |
| a video frame at or near the still's host time, and at least 3 frames before it | `_adjustedStartTimeForTrimmedStartTime:ensuringAtLeast3FramesBeforeStillTime:...`, `_indexOfBufferBeforeOrEqualToHostPTS:` (assert `startBufferIndex != NSNotFound`, `BWIrisStagingNode.m:3178`) | REQUIRED | **wrong in zm68**: no preview frame for 6.4 s around the still |
| continuous frames | `_processQueuedVideoFrames` ("discontinuity detected", "exceeds discontinuity search limit") | REQUIRED for a movie longer than the gap | **wrong in zm68** |
| `PortType`, `FinalCropRect`, `ValidBufferRect`, `FrameRollingShutterSkew`, `BracketedCaptureSequenceNumber` | `renderSampleBuffer:forInput:` | optional | sent except `FinalCropRect` (added by CMCapture's source node) |
| `ISPMotionData`, `DetectedObjectsInfo` (faces, cats, dogs) | `_feedTrimmerWithVideoSampleBuffer:` (auto-trim, vitality) | optional | motion sent, objects missing |
| `LuxLevel`, zoom, `SmartStyleRenderingRequiredForSRL` | `_tagStillImageVISKeyFrames` (key frame for VIS, subject relighting) | optional | sent |
| intermediate JPEG of each staged frame | `renderSampleBuffer:` ("Could not create intermediate JPEG for primary frame") | REQUIRED when `intermediateJPEGCompressor` exists | compresses (software hook), **cannot be decompressed** (3.7) |
| audio | "noting first audio buffer" | optional | sent |

The intermediate JPEG is made synchronously inside `renderSampleBuffer:forInput:`, on the staging node's input queue, so
its cost sets the movie's frame rate. With CMPhoto's software encoder (no AppleJPEGDriver in the guest) it was 19-77 ms
a frame: the valve's `Average FPS` was 9-21 in zm90-zm95. Since 2026-12-11 (built, not booted) the capture plug-in
encodes on 2 lanes off that queue: each frame is copied first, and the JPEG of 2 frames before is handed back
(`oneios-camera-jpeg-lanes`, `userland/camera/README.md` "The Live Photo's intermediate JPEGs on lanes").
zm96 showed that this alone did not raise the movie's rate (8.18 fps): the hub dropped frames before the staging
node, and at the shutter the guest's CPUs were full. camera-jpeg2 (built, not booted) encodes at quality 0.75 instead of
the byte budget, waits at most 8 ms for a busy lane before leaving a frame out, and makes its copies in plain memory
(README "zm96, and camera-jpeg2").
zm97 (camera-jpeg2) gave the valve 2.88 and 8.26 fps: while its copies were made (4.3-4.7 s from the first frame) the
plug-in kept each preview buffer until its encode and the hub dropped 50 and 31 frames in those 10 s, and the 8 ms wait
left frames out with a lane idle. camera-jpeg3 (built, not booted) never keeps the preview buffer and never waits: a
frame is copied into a free copy (about 1 ms) and queued for the lanes, or left out when none is free; the oldest JPEG
done is handed back; the copies are made at the compressor's `prepareForVideoFormat:` and kept for the process; the
lanes run at utility QoS so the preview wins the CPU (`oneios-camera-jpeg-utility=0`; README "zm97, and camera-jpeg3"). Since camera-lens12
(host-tested, not booted) the copies are asked at the group's photo graph's start and made on a user-initiated queue, and
the lanes run at default QoS (`oneios-camera-jpeg-qos=utility` the rollback; README "zm113-zm115: ...").

### 5.2 Why -11800 with a 0.157 s movie [F, zm68 22:38:27 to 28; the same in zm65]

1. The photograph switched the stream to 4080x3060: the preview had no frame from 96269.3 to 96275.7 s (1.34 fps on
   average) while the still's time was 96270.43.
2. The valve opened with video queued only to 96269.30; the node then logged "allowing valve to fully flow because
   current frame 96277.7459 exceeds discontinuity search limit 96269.5099".
3. The movie started at 96277.6428 and stopped at 96277.7663; the writer: "wrote 96277.6427-96277.7987, primary
   video: inf--inf/NaN": audio only, **no video frame**, because each staged frame's JPEG failed to decode (3.7).
4. AVFoundation: -11800, status -16950.

Two causes, both needed for a fix:

- **The frame gap.** Commit `5d171db4` takes the photograph from a still stream beside the preview (host-tested, not
  booted). Proof lines for the boot: no "discontinuity" line, a `BWIrisStagingNode` valve that opens with video
  queued past the still's time, preview `frame:` lines at 30 fps through the photograph.
- **The JPEG decode.** Proposed fix (not written): a hook beside `oneios_camera_software_intermediate_jpeg` on
  `-[BWPhotoDecompressor _setupDecompressionOptions]` that removes `kCMPhotoDecompressionOption_AccelerationMode`
  (or sets it to the software value) so CMPhoto decodes in software. `CMPhotoUnifiedJPEGDecoderHardwareAvailable`
  and `...ShouldUseHWForOperation` show CMPhoto has the software path and takes it when the mode is not 2 [F].
  Cheaper alternative **[G]**: make `intermediateJPEGDownstreamRetainedBufferCount` 0 so that the staging node keeps
  uncompressed frames (45 frames of 2304x1650 `420f` is about 257 MiB; the compressor exists to save that).
  Software JPEG of 45 frames costs CPU on every Live Photo; measure with `perf:` lines.

**zm88 (camera-still12): the movie's frames, not its gap.** The valve opened in time and the movie saved, but it had 37
frames over 1.61 s (`Average FPS 2.71` while the valve was open). The staging node dropped nothing itself: its
whole-session `Average FPS 17.56` matches what the hub delivered. The hub dropped 30-46 preview frames every 10 s for
want of a buffer outside the photograph, and 369 in its 10 s. The PrimaryScaler pool sat at its bound of 9
(MinimumBufferCount 6 + 3). Our capacity caps did not cut it. The staging node does not hold those buffers: with
intermediate JPEG compression on, `-[BWIrisStagingNode _updateRetainedBufferCount]` asks 0 retained and 0 delayed input
buffers and keeps its ring as JPEG surfaces [F, 24B156]. The holders are its synchronous software encode in
`-renderSampleBuffer:forInput:` and the preview's GPU path. During the photograph, cameracaptured's `GL lag` reached
15.5 s summed in 10 s, against 0.34-0.44 s steady. The wide and ultra-wide streams appear to fill one pool [G: no
BackSuperWide PrimaryScaler pool was made, 9 wired graph buffers for both streams]. **Fixed 2026-12-11, not booted
(`out/camera-pool1`):** a Live Photo reserve of 4 buffers for each PrimaryScaler output, made and wired ahead on a
utility queue once the staging node has made its first JPEG. It is used only when the graph's pool refuses, and has a
hard ceiling of the pool's bound + 4 for each output. Memory: up to about 138 MiB for each output, counting the Metal
runtime's converted images. Rollback: `oneios-camera-live-reserve=0` (`userland/camera/README.md` "The Live Photo
reserve"). It does not cover the GPU backlog during the photograph: the movie's part after the still stays short until
the photograph's GPU work stops starving the preview's. Since camera-lens6 (2026-12-11, zm104; host-tested, not
booted) the lenses filled from the group's one preview pool have one reserve between them, claimed by the first output
that asks (zm104 made three, 12 buffers), and that pool holds two lenses' buffers, not three
(`oneios-camera-share-lenses=all` rolls the bound back; `userland/camera/README.md`, "zm104: camera-lens5 booted; ...").
zm106 showed the claim missed a lens whose output the share had not filled yet: the telephoto, at its switch, made a
second reserve in 7.4 s. Since camera-lens7 (host-tested, not booted) the claim goes by the graph pool's shape
(`userland/camera/README.md`, "zm106: camera-lens6 booted; ...").
zm110's two reserves were one a session (each let go with its session's share). Since camera-lens9 (host-tested, not
booted) a reserve's buffer is not counted as the share's own, and the share holds the lenses CMCapture streams now:
two in photo mode, the master alone in video mode (11 buffers, not 22; `oneios-camera-share-lenses=2` rolls it back).

**zm90 (camera-pool1): the valve at 15.56 fps, but it opened late.** The first still's 35 MiB buffer took 1114 ms to
make at the ask, so the valve opened `captured 841.8ms ago` and the movie had 14 frames. Where that time goes
(zm86-zm91): the surface itself takes 10-21 ms for a photograph's third and fourth buffers, but 120-768 ms for its
first two; wiring its pages takes 15 ms at best and up to 735 ms. During the photograph the guest had `oneios-mem: free 26-77 MiB`,
`wired 3110 MiB` of 5044, the compressor holding 1106 MiB, and `VM_pageout_scan` at 4.8-10.9 s of CPU a 30 s
[G: a new page waits for the pageout]. Touching the wired pages takes 200-290 ms: one host `mmap` per 16 KiB page, about
38 us each (xnuhost's `maps by release`). **Fixed 2026-12-11, not booted (`out/camera-early1`):** the 4 StillImage
buffers are made, wired and touched on a utility queue 45 hub frames after the start, in the pool `own_pool` takes at
the shutter when the size and format match. They are sized from CMCapture's StillImage pool record, which exists when
the graph starts. Memory: 139.5 MiB wired at 4032x3024 'xf20' from the camera's opening, where before it was from the
first photograph. Each such buffer's line now says the guest's free and wired memory and the pages compressed
meanwhile (a lasting tool). Rollback: `oneios-camera-still-early=0` (`userland/camera/README.md` "The photograph's
buffers made before the shutter").

### 5.3 The movie file

`BWIrisMovieGenerator` and `BWQuickTimeMovieFileSinkNode` write a `.mov` with HEVC video from the same
`BWVideoCompressorNode` as a recording (section 6), the still-image-time metadata track
(`FigLivePhotoMetadataSerializeIntoBufferV3`) and audio. zm68 opened `encoder: session 2: HEVC 1920x1440` for it.
Nothing else is known to be missing; not verified, since no frame reached it.

### 5.4 zm71 to zm73: the still lane's stills lost by the reader [F]

With the still stream beside the preview (`5d171db4`) the host sent each still (`camera: still 1 to the guest:
4080x3060 ... 286 ms after the ask`) and the plug-in never read it (`still 1 did not come in 90 stream frames: this
photograph the old way`), so each photograph still switched the stream to 4080x3060 and back. zm73: the staging
node's video ends at 99904.94 s and the still is at 99905.73 (`exceeds discontinuity search limit`, `Average FPS
1.60`); the MOV has 4 video frames over 0.215 s; -11800. The cause: the frame buffers are not mapped
(`frame buffers not mapped (0xe00002c2): copied into 4052 KiB`), the copy asks the kernel for the preview's room, an
18.7 MB still came cut, and the read again with the whole scratch got the next stream frame, since the kernel hands a
frame once. Fixed 2026-12-11 (not booted): the copy asks the whole scratch while a still is pending
(`userland/camera/README.md` "Every still lost to the copy's room"). Still open: why the map is refused.

### 5.5 zm80: the first still given 2.4 s late [F]

The still lane now delivers its stills (`stills read 4, lost cut 0`), and the Live Photo still ends -11800. The
staging node: `can't open valve for captureID:15 because there isn't enough video (still image host time 109909.2015
< minimum required host time 109911.6662, queues contain V 109909.1447-109911.6602 ... still was captured 2531.2ms
ago). Hit error -16955`. `didCaptureIrisStill` fires when the bracket's first frame is given. That frame came from the
host at 02:25:39.444 and was given at 02:25:41.865, so the video from before the still had left the queue (about
2.5 s long). The 2.4 s went into faulting in the pages of a new 35 MiB 'xf20' buffer of our StillImage pool (about
1 s) and scaling into it (about 1 s), both on the hub thread. The fix tried first (`da0fcdaa`, a warm-up of 5
buffers before the shutter) could not work: zm81 showed CMCapture sets the pool-less StillImage configuration at the
shutter, so the warm-up began with the photograph and ran 43 s. It is retired; 5.6 replaced it.

### 5.6 zm81: the preview stopped while each still was given [F]

zm81 (daylight): each still came 285-502 ms after its ask and was given 1.2-1.6 s later, by the hub itself, so no
preview frame went out meanwhile (`14.9 fps`, `127 made by the host and not read` in the photograph's 10 s; `the
graph's buffers' 27.32 ms a frame` and `scaling 31.3 ms` over 162 frames: the faults of a fresh 35 MiB buffer a
still). The staging node: `Average FPS 4.74`, `exceeds discontinuity search limit`; the movie's encoder session got 4
frames; `DidFinishProcessingLivePhoto (Error -11800)`. Fixed 2026-12-11 (built, not booted): the hub copies each still
into a slot of its own and a still queue gives it, while the hub goes on with the preview. The next still is asked as
soon as one came. A still's buffers are wired before they are touched, touched at 4 KiB in bands, and kept wired. One
line a still says where its time went (`userland/camera/README.md` "The stills given off the hub"; rollback
`oneios-camera-still-queue=0`).

## 6. Video recording

### 6.1 What works [F]

zm63 to zm68: `BWVideoCompressorNode ... compressing first video buffer` and `emitting first video compressed
buffer`; xnuhost `encoder: session N: HEVC 1920x1080 on mediacodec-helper: 8-bit` (and 640x480 beside it). VIS runs
with the per-frame keys of `userland/camera/README.md` ("The movie's video stabilization"). So 1080p 30 fps 8-bit
HEVC is the proven base.

### 6.2 What the compressor asks of the encoder: `BWVideoCompressorNode`

- `_createEncoderSessionWithWidth:height:inputPixelFormat:isHDResolution:videoCodec:encoderSpecification:`:
  `VTCompressionSessionCreate`, then `VTSessionCopySupportedPropertyDictionary` (asserts `BWVideoCompressorNode.m:
  2383` to `2389` when either fails: REQUIRED).
- `_setEncoderCompressionPropertiesWithCompressionSession:...`: sets `TransferFunction`, `YCbCrMatrix`,
  `ColorPrimaries` (from the input when `compressionColorSpacePropertiesFromInputEnabled`), `InputPixelFormat`,
  `MaximumRealTimeFrameRate`, `ExpectedFrameRate`, `MaxKeyFrameInterval`, `AverageNonDroppableFrameRate`,
  `BaseLayerFrameRate`, thread priority. A property that fails logs "Failed to set encoder session property" and is
  optional unless the supported-property dictionary listed it.
- `_validateBFrameEncodingAbility`: sets `AllowFrameReordering` NO and `AverageBitRate` when the encoder falls
  behind (asserts `:1976`, `:1981` log only).
- Per frame, `renderSampleBuffer:forInput:`: `ForceKeyFrame`, `FinalFrame`, `HDRImageStatistics`,
  `AmbientViewingEnvironment`, `StabilizedDetectedFacesArray`, `ReducedResolutionSourceFrame`; drops frames when
  "compressed bytes in flight" exceeds 400 MiB.

Since 2026-12-12 (the codec archive's edit 13; booted zm188 (Instagram Story camera 4.5 min, front and flip, no crash; 0 `Compression property`)) the supported-property dictionary lists
`AverageBitRate`, `ConstantBitRate`, `DataRateLimits`, `ExpectedFrameRate`, `MaxKeyFrameInterval`,
`MaxKeyFrameIntervalDuration`, `AllowFrameReordering`, `AllowTemporalCompression`, `ProfileLevel`, `RealTime`,
`MaximizePowerEfficiency` and `PrioritizeEncodingSpeedOverQuality` (H.264 also `H264EntropyMode`), and the bit rate,
the frame rate and the key frame interval set are given to the phone's encoder. Until then it listed
`UsingHardwareAcceleratedVideoEncoder` alone: the compressor's sets above were answered `kVTPropertyNotSupportedErr`
by VideoToolbox itself (optional, so the movie went on at the bridge's own bit rate), and an app's AVAssetWriterInput
with a bit rate in its output settings raised an exception (zm187: Instagram's Story camera, `Compression property
AverageBitRate is not supported for video codec type hvc1`). `kernel/patches/oneios-hosted/codec/README.md` "The
encoder's properties".

### 6.3 Per format: what is needed to offer every stock Android mode (requirements, mostly [G])

This part was read least: the per-format encoder settings come from `FigCaptureMovieFileSinkPipeline` and the
format dictionaries, which were not traced. What follows combines the facts above with the bridge's limits.

| Mode | Stream | Encoder | Open |
|---|---|---|---|
| 1080p 30/60 SDR | `420v`/`420f` | HEVC Main 8-bit: works at 30 | 60: the host camera must deliver 60 fps; `ExpectedFrameRate` 60 |
| 4K 30/60 SDR | 3840x2160 | within `c2.qti.hevc.encoder` | preview and VIS pools grow 4x (VIS output pool was 502 MiB at 1080p `x420` x53); copy cost per frame |
| HDR (HLG, "xf20"/`x420` 10-bit) | `x420` (video range) for HLG | `efrm` takes `x420` as P010, HEVC Main10 [F, host-tested] | the format must be marked HDR; CMCapture then wants the `_HLG` tone-curve keys (sent) and sets `TransferFunction` HLG, `ColorPrimaries` 2020; `HDRImageStatistics` per frame is optional |
| Dolby Vision (profile 8.4) | 10-bit HLG plus RPU | the RPU is made by VideoToolbox's own encoder from `HDRImageStatistics`, `AmbientViewingEnvironment` | the paravirtual encoder has no Dolby Vision RPU: offer HLG only, do not list Dolby Vision in the format |
| 120/240 fps slow motion | high-speed stream, 1080p | 120 fps is within the Qualcomm encoder's level; `MaximumRealTimeFrameRate`, `BaseLayerFrameRate` (temporal layers) | the hub's rate today is about 30 fps (README zm52, zm55); every frame costs a copy and about 70 us a syscall: 240 fps is not realistic through the hub, 120 needs zero-copy |
| Cinematic, Action, ProRes, spatial | depth, look-ahead, other codecs | | not offered |

To enable several at once, list each as its own format in the plug-in's format array with the true maximum frame
rate, `x420` for the HDR ones, and leave out Dolby Vision, ProRes and depth keys; CMCapture builds the graph from
the format's capability getters, so a capability that is listed must work.

## 7. Portrait (last)

The still graph's portrait branch [F, node names from `_buildStillImageSinkPipeline`]: "Depth Conditional Router"
-> depth synchronizer -> `BWDepthConverterNode`; or without a depth stream: "Inference Conditional Router" ->
`BWInferenceNode` with `BWMonocularDepthConfiguration` ("MonocularDepth", "MonaDepth"),
`BWRGBPersonSegmentationInferenceConfiguration` ("RGBSegmentation"), "PersonSemantics", "Matting",
"LearnedMatting" -> `BWMatteMediaScalerNode` -> `BWStillImagePortraitMetadataNode` -> `BWStillImageFilterNode
_processPortraitEffects:` (the blur, Core Image and Metal).

Minimum for a portrait photograph:

1. a depth or disparity map for the frame: from a depth stream (the host has no usable one for the back camera;
   front depth is answered off) or from the monocular-depth network;
2. a person segmentation matte (network);
3. the SDOF renderer (`BWStreamingRaytracingSDOFRenderer` for the preview, Core Image's portrait filters for the
   still), which is Metal compute.

Both networks are Espresso models run by `BWInferenceEngine` on the ANE; there is no ANE here, and zm68 shows no
inference engine at all (`inferenceScheduler is nil`). Feasibility **[G]**: only with Espresso running these models
on the GPU or CPU (not tried; `AppleDepth` was absent in earlier boots), or by the plug-in supplying a depth map
and matte computed on the Android side as attached media under the same keys. Neither is small. Keep portrait
answered off until photographs and Live Photos work.

## 8. The gap list, by priority

| # | Gap | Evidence | Proposed |
|---|---|---|---|
| 1 | `cameracaptured` exits with status 1 inside the fusion; no photograph has ever been delivered | zm68 22:38:28.70; zm11 to zm68 no `err:0` delivery | lead (section 2); the `exit:` line names the caller; fix the Metal frontend fault zm69 showed |
| 1a | The delivered photograph is green (zm73-zm75): the fused surface Y 0 but one texel of each 32x32 block | encoder session 3 `input Y 0 Cb 15 Cr 15`; the decoded picture's 33.6-pixel grid (2.2) | **Fixed 2026-12-11, not booted:** the compute encoder's `setImageblockWidth:height:` reaches rt (it was dropped: every explicit imageblock ran 1 by 1); `docs/gpu.md` "zm73-zm75: the green photograph". Proof: session 3's `input Y` near the scene's |
| 1b | The photograph is too dark, with green lamps (zm77, zm78: a dark room at night) | zm78: decoded mean Y 1.43 of 255 (zm77 1.45) against its preview's 3.3 in the same view; shadows at about 0.27 of the preview, the lamps' halo green (RGB 30/99/30 where the preview is neutral), highlights pressed to about 114; encoder session 3 `input Y 0`, the thumbnail's `input Y 2` | **zm78 booted f1d828ca** (the square root as `GlobalToneCurveLookUpTable`): no change, (read then as the photograph's mode skipping that curve; wrong: NRF's soft LTM replaced it, see zm88 and 2.3 "The LTM kernel and the photograph's tone curves"). **Fixed 2026-12-11, host-tested, not booted:** the LTM tables (and `_HLG`) are the square root, the global curves the identity again; each input frame of a photograph now says its mean Y, Cb, Cr. Proof: `photographs: LTM metadata on each frame (square-root LTM tables: ...)`; the frames' `mean Y` against session 3's `input Y` (close if the LTM was the dark stage); the decoded picture's shadows near the preview's. The green: not explained; the frames' `mean Cb Cr` against the encoder's tell whether it is in the input or in NRF (candidates in NRF: the EV- frame where EV0 is clipped, the CAC defringing). **zm79 (camera-still6):** the input stills were already dark (frames 1-3 `mean Y 2 Cb 128 Cr 128`, the -2 EV frame `mean Y 4 Cb 129 Cr 130`; session 3 `input Y 0`, decoded 1.36): the 0 EV stills went under the AE (29.994 ms ISO 4085) and the -2 EV one, manual at the same ISO and a quarter of the time, came out brighter (`luma mean 7 against 2`). **Fixed 2026-12-11, host-tested and built, not booted:** every still manual at the AE's values, the -2 EV one at a quarter of the time (`runtime/bridges/camera/README.md` "The stills' exposure"). Proof: `hal: frame N exposed at +0.00 EV: 29.994 ms ISO 4085 (the AE's ...), luma mean L against M` with L above M; the frames' `mean Y` above 2 and the -2 EV frame's below the 0 EV ones. The green lamps: bright pixels with R equal to B (Cb and Cr both about 26 below 128) where the preview's are neutral; the helper's `as the HAL gave it ... bright samples` against the plug-in's `bright samples` of the same still say before or in the guest. **zm80 (runtime-still3, camera-still7):** the manual 0 EV stills came out brighter (`exposed at +0.00 EV: 29.994 ms ISO 4085 ..., luma mean 8 against 1`; frames `mean Y 5`, zm79 2; decoded 1.97, zm79 1.36). The video's `input Y 19` is not a brighter stream: the video surfaces are `420v` (cameracaptured's Metal textures over `'420v' 1920x1080`), video range, so 19 is 16 plus about 3 of full range, the preview's level (screenshots: preview 6.0, video mode 6.4); the still stream is as bright as the preview stream at the same request. The lamps: the stills' bright samples are neutral on both sides (`Cb 125 Cr 127`), and the coded picture is green itself (the HEIC's 48 main tiles and the thumbnail decoded to YCbCr: Y 64-127 at Cb 107 Cr 102, Y 128-191 at 120/123), so the green is made in the guest between the stills and the encoder, not by a decoder or the gain map. Ruled out in NRFV4: the `ColorCorrectionMatrix` (`_loadFrameMetadata` reads 9 float32, the identity stays the identity), the spatial CCM (`spatialCCMTexValid 0`; a v4 LTM blob has no CCM entries), MIWB (`MIWB SKIPPED ... canRun=0`); `applyLTM` (m463) keeps a neutral pixel neutral (every gain a scalar, the colour matrix the identity). Not found yet: the stage after LTM or in the fusion. **Tool 2026-12-11 (built, host-tested, not booted):** the GPU readback tool (docs/gpu.md 5.3) says, per NRF pass, each output's mean and its chroma by luma quarter; next boot `oneios-gpu-stat-kernels=FuseChromaTopBand_Frag,FuseChromaBand_Frag,FuseLumaTopBand_Frag,FuseLumaBand_Frag,DenoiseRemixLumaChroma_frag,DenoiseLumaDenoiseRemixChroma_frag,DenoiseChroma_frag,defringe_still,LTM oneios-gpu-stat-process=cameracaptured`, then `gpu-stat:` lines: the first pass whose `by ... value:` chroma leaves 0.5 in the midtones made the green. The gain map: 3 of its 12 tiles coded (items 54-62 without data or `hvcC`, which ffmpeg and libheif refuse). The gain map's tile 3 failed -12902 in zm77: gap 6.

**zm82 (metal-preview8, the tool on, daylight).** The coarsest fused chroma is already off:

- `FuseChromaTopBand_Frag` 252x189: `RG16Float mean -0.208 -0.254 min -0.385 -0.419 max -0.104 -0.132`. This is signed chroma, and every sample of both channels is below zero for a neutral scene, which is green. The 504x378 and 1008x756 levels show the same.
- At 2016x1512 the mean is `-0.034 -0.049`: the midtone quarter is at `-0.094 -0.117` and the darks at 0.
- `LTM` reads that chroma and writes it about 0.5 (`[.5,.75) ... at 0.410 0.387`), and the denoise passes keep it.
- The photo decodes to RGB 36/65/37 (zm81).

So the green is made before the fusion, in the stages that build each frame's chroma pyramid. Their names are not known.

**Tool 2026-12-11 (host-tested, not booted):** `oneios-gpu-stat-from=` and `oneios-gpu-stat-trail=` (docs/gpu.md 5.3) name those stages and read them.

**zm84 (metal-preview10, `oneios-gpu-stat-kernels=` on the pyramid, `correctGTC` and the fusion bands): found, NRF's own colour-space mismatch, caused by our metadata.**

- The pyramid of an `xf20` still is made by `kernelRec709DownsampleCbCrFilterOrder2`, whose chroma is signed: `RG16Unorm 2016x1512 mean 0.501 0.502` in, `RG16Float 1008x756 mean 0.006 0.001` out; `pyramid_downsample` keeps 504x378 and 252x189 at `0.006 0.001`.
- `correctGTC` (run on levels 1 to 3 of each frame because the frames' `inputColorSpace` is 1) takes that chroma as biased. It left `0.217 0.165` (min `0.118 0.081`), and the luma `0.429 -> 0.514`; the EV- frame `0.250 0.195`. Its AIR does exactly this to signed chroma: R = B = 0, G = Y + 0.53.
- The fusion subtracts a chroma bias of 0.5 unless `inputColorSpace` is 2. `FuseChromaTopBand_Frag` 252x189 wrote `-0.204 -0.247`, 504x378 `-0.203 -0.246`, 2016x1512 `-0.031 -0.044`.
- `inputColorSpace` is 2 only with `ToneCurve`, `ColorCorrectionMatrix` and `BlackLevel` in the frame's metadata. Ours had no `BlackLevel`, so 1.

The details and the NRFV4 reading are in `userland/camera/README.md` "The photograph's green: NRF's input colour space 2". It is not a translator fault: the pyramid is made by compute kernels, not by mipmaps or level views.

**Fixed 2026-12-11, host-tested and built (`out/camera-black1`), not booted:** every full range frame carries `BlackLevel` 0. Rollback `oneios-camera-frame-black-level=0`.

Proof:
- `stream ...: 'xf20' frames say BlackLevel 0 (NRF: inputColorSpace 2)`.
- No `gpu-stat: ... compute correctGTC` line.
- `FuseChromaTopBand_Frag ... RG16Float 252x189 ...: mean` within about 0.02 of 0.
- The decoded photograph's mid-tones neutral.

**zm88 (camera-still12, booted 2026-12-11, daylight): the green is gone, and the photograph is too dark.**

- The colour is fixed:
  - `stream Back Camera: 'xf20' frames say BlackLevel 0 (NRF: inputColorSpace 2)`, and no `correctGTC` line.
  - `FuseChromaTopBand_Frag` 252x189 `mean 0.001 -0.001` (zm84 `-0.204 -0.247`); every finer band and the 2016x1512 output are at `0.002 -0.001`.
  - `LTM`'s chroma is at 0.5 in every luma quarter.
  - Encoder session 3 `input Y 28 Cb 127 Cr 127` (zm87: Y 48, Cb 118, Cr 116).
  - `IMG_0073.HEIC` decodes to mean RGB 30/30/29: neutral.
- The photograph is now darker than its preview, with the shadows crushed (screenshot `out/shots/zm88/3-gallery-photo.png` against `1-preview.png`).
  - `LTM`'s luma output (`w tex 9 R16Float 4032x3024`) has mean 0.118.
  - Its input luma (`r tex 8`) 0.157, the EV- frame's pyramid level 0.155, the EV0 frames' 0.267: in `inputColorSpace` 2 the fused frame sits at the EV- level (zm84, space 1: 0.265).
  - The guess that space 2 changed the LTM's output mode was wrong: the mode is 0 in every boot (`performLTM` writes textures 9 and 2), so `gtcFinal` always applied. The cause (2.3): NRF's tuning runs Smart HDR's haze estimation, whose soft LTM writes its own curves over every frame's (`ltc` `R16Unorm 65x16`, ours 33 entries; `gtcRatio` mean 0.452, `gtcFinal` 0.669, ours the identity), in zm77 to zm88 alike, so none of our curves was ever used; on the EV- level frame its curves give 0.118.
  - **Fixed 2026-12-11, host-tested and built (`out/camera-tone1`), not booted:** `-[SoftLTM isHazeCorrectionEnabled:]` and `...ForPortType:` answer NO, so NRF keeps the frames' own curves, now made for its LTM kernel: linear LTM tables (x1 on EV0 frames, on the EV- frame (EV0 mean Y / EV- mean Y)^2 with a shoulder past 0.25 linear), `GlobalLTMLookUpTable` the identity with toe entries 512, 257, `GlobalToneCurveLookUpTable` the square root. A model of the kernel (`tests/test_formats.c` `photo_tone`) takes zm88's 0.157 to 0.274 (the EV0 level), the EV0 white to 0.87, Y 1 to 1.0. Rollback `oneios-camera-photo-tone=0` (`userland/camera/README.md` "The photograph's tone"). Proof: `photo: Smart HDR's soft LTM answered off (...)`, `stream Back Camera: the photograph's EV- frame N: its LTM tables xG (...)`; `gpu-stat: ... compute LTM ...: r tex 4 R16Unorm 33x16`, `r tex 5 ... mean 0.500`, `w tex 9` near sqrt(G) x `r tex 8`; encoder session 3 `input Y` near the stills' EV0 `mean Y`; the decoded photograph as bright as its preview.

**zm89 (camera-tone1, e0497de9, booted 2026-12-11): the photograph black.**

- Smart HDR's soft LTM was answered off: `photo: Smart HDR's soft LTM answered off (... try 2)`.
- `photographs: LTM metadata on each frame (the photograph's tone: ...)` was said, but NRF's `LTM` read `r tex 4` and `r tex 14` as `R16Unorm 33x8`, every sample 0.
  - Our blob is 16x12 tiles of 33 entries.
  - In zm88 the soft LTM's tables were `65x16`.
- Its output luma `w tex 9` was 0 and its gain `w tex 3` 1.000. The encoder's session 3 had `input Y 0`, and `IMG_0075.HEIC` is black.
- The colour stayed neutral (`FuseChromaTopBand_Frag` `mean 0.004 -0.003`), the input luma (`r tex 8`) was 0.153, and `gtcRatio` and `gtcFinal` were ours (0.500, 0.667).
- Cause (NRFV4 24B156): `-[ToneMappingCurves setToneCurvesWithLTC:GTC:...]` picks the ltc texture by the curves' entry count: 33 entries take the texture `-updateToneCurveAllocationsWithLTC:` makes at a fixed 33 x 8 x 6 (an iPhone ISP's 8 x 6 tiles), 65 or 129 one of entries x validWidth x validHeight. Our blob parsed fine (v4, 16 x 12, 33 entries), and `replaceRegion:` then wrote its 33 x 16 x 12 into the 33 x 8 x 6 texture, outside it: nothing landed (all zero), so every pixel was scaled by 0 / l. The soft LTM's tables were 65 x 16 x 12, which fit.
- **Fixed 2026-12-11, host-tested and built (`out/camera-tone2`), not booted:** the tone's LTM tables have 65 entries (16 x 12 tiles, 24984 bytes), the texture NRF makes for them is 65 x 16 x 12. The host test models the texture choice (`ltc_texture_fits`: false for the old 33-entry blob, true for the new) and the kernel on 65 entries (zm88's 0.157 to 0.274). Proof: `r tex 4` and `r tex 14` `R16Unorm 65x16` with a mean about 0.78 at a gain of 3, `w tex 9` about 0.27 (sqrt(gain) x `r tex 8`), `w tex 3` about 1.7, encoder session 3 `input Y` near the stills' EV0 `mean Y`. Rollback `oneios-camera-photo-tone=0` (zm88's photograph, neutral and dark).

**zm91 (camera-tone2, 1e85b2e9 and a1ad8775, booted 2026-12-11, daylight): the photograph's tone works.**

- NRF read our tables: `r tex 4` and `r tex 14` `R16Unorm 65x16 mean 0.765` (zm89: `33x8`, 0).
- `gtcRatio` 0.500 and `gtcFinal` 0.667 (ours); the gain `w tex 3` mean 1.190 (min 0.207, max 1.804).
- The output luma `w tex 9` mean 0.197 from the input's 0.154 (zm88: 0.118; zm89: 0). The model predicted about 0.27 at a gain of 3.
- Encoder session 6 `input Y 48 Cb 128 Cr 126` (zm88: 28; the stills' EV0 frames about 68). The chroma stayed at 0.5 in every luma quarter.
- The gallery's photograph (`out/shots/zm91/3-gallery-photo.png`) is close to its preview and neutral, with the window's highlights kept. Its deep shadows are still a little darker than the preview's.
- `IMG_0079.HEIC` was not yet in the Data store's newest checkpoint, so it was not pulled.
- Left: the output about 0.07 below the model in the mean, and the deep shadows (the kernel's floor below Y 0.031).

**The gain map:** zm82 coded 12 of 12 tiles (encoder session 5 `frames in 12`; `lookup 65: 0 planes 0 format L008`), fixed by c18a2ab3. |
| 2 | Live Photo frames cannot be decoded: `BWPhotoDecompressor` demands JPEG hardware | -16992 at :930, `E00002CD`, zm65/67/68 | hook `_setupDecompressionOptions`: no `AccelerationMode` 2 (software decode); or no intermediate JPEG. **Written 2026-12-11, not booted (camera-still3):** the two public decode methods are wrapped and the `_decompressionOptions` say `AccelerationMode` 1 where CMPhoto has no JPEG decoder hardware; rollback `oneios-camera-jpeg-decode=hardware` (`userland/camera/README.md` "The capture pipeline's camera-side gaps") |
| 3 | No preview frames around the still (6.4 s gap), so the Live Photo movie is 0.157 s and -11800 | zm68 valve and writer lines | boot commit `5d171db4` (still stream beside the preview); proof lines in 5.2. **Booted zm71-zm73: the host sent each still, the reader lost it** (a copy of the preview's 4 MB room cut the 18.7 MB still, and the read again got the next frame), so each photograph went the old way and zm73's movie had 4 frames and -11800 (5.4). **Fixed 2026-12-11, not booted:** the copy asks the whole scratch while a still is pending (`userland/camera/README.md` "Every still lost to the copy's room"). **zm80-zm81:** the stills came (`stills read 4, lost cut 0`), but the hub gave each one itself for 1.2-2.4 s and the preview stopped meanwhile (5.5, 5.6). **Fixed 2026-12-11, not booted:** a still queue gives the stills while the hub goes on (`userland/camera/README.md` "The stills given off the hub"). **zm85 (camera-still9):** the Live Photo saved without -11800 for the first time (`IMG_0067.MOV`), but its movie had 7 frames over 1.25 s (`Average FPS 8.70`): one preview frame waited 661 ms on the stream's lock while the first still's 35 MiB buffer was made under it (`buffer 657.8 ms`). **Fixed 2026-12-11, not booted:** the buffer made ahead outside the lock (same README section). **zm86 (camera-still10):** the preview held (at most 90.9 ms, 29.5 fps), but the buffer made when the still came took 2.2 s, the first still was given 2.35 s late and the valve refused it (-11800 again). **Fixed 2026-12-11, not booted:** the buffer made at the still's ask, wired buffers not touched again. **zm88 (camera-still12):** the still came in time and the movie saved, but with 37 frames over 1.61 s: the hub dropped preview frames for want of a PrimaryScaler buffer (the pool at its bound of 9), held by the staging node's software JPEG encode and the lagging preview GPU path (5.2). **Fixed 2026-12-11, not booted (`out/camera-pool1`):** a Live Photo reserve of 4 wired buffers made ahead for each output; rollback `oneios-camera-live-reserve=0` (`userland/camera/README.md` "The Live Photo reserve"). The GPU backlog during the photograph is not fixed. **zm90 (camera-pool1):** the valve at 15.56 fps, but it opened 841.8 ms after the still and the movie had 14 frames: the first still's 35 MiB buffer took 1114 ms to make at the ask, in a guest at 26-77 MiB free (5.2). **Fixed 2026-12-11, not booted (`out/camera-early1`):** the 4 StillImage buffers made, wired and touched before the shutter; rollback `oneios-camera-still-early=0` (`userland/camera/README.md` "The photograph's buffers made before the shutter") |
| 4 | Capture type 10 with four equal frames where type 1 would do | zm68 `capture type:10 ... scene flags:0` | switch `oneios-camera-capture-type=single` forcing `unifiedBracketingMode` 0; A/B boot; depends on the lead's answer on NRF single-frame |
| 5 | `BrightnessValue` missing: REQUIRED by `BWFlexGTCNode` once a gain map exists | `BWFlexGTCNode.m:196` | send APEX Bv per frame. **Written 2026-12-11, not booted:** a float from the host's exposure time, ISO and the f-number; the Bv of 400 lux when the host gives no exposure; `LuxLevel` stays 400 |
| 6 | The gain map is `L008`; the tile encoder refuses anything but four YCbCr formats (step 101) | codec README, pool list zm68 | take `L008` in `etil` (constant chroma), host test with a 2016x1512 plane. **zm73: refused one step earlier**, at the lookup (`step 97`, `lookup 68: 0 planes`: `lookupSurface` of `DroidVMVTHost.cpp` takes two-plane surfaces only), so the HEIC declares a gain map with no data. **Fixed 2026-12-11, not booted** (codec edit 10, `staged/codec.rs`): the lookup takes an `L008` surface with no plane table, its width, height and bytes per row read at the lock result's 0x28, 0x30, 0x38 (24B156's `IOSurfaceClientGetWidth`, `GetHeight`, `GetBytesPerRow` read the client object's 0x98, 0xa0, 0xa8; the result is the object less 0x70, as format 0x48 and planes 0x58), `etil` takes `L008`, and the copy gives it neutral chroma (128): coded monochrome as 4:2:0. Host test `test_picture` mono. Whether CMPhoto takes a 4:2:0 gain map with neutral chroma is a guess. Proof: no `step 97` / `lookup N: 0 planes` for the gain map session; its `input Y y Cb 128 Cr 128`. **zm80 (kernel-still3):** the full surface taken, 3 of 12 tiles coded, then the first edge tile refused (`lookup 69: 0 planes 1`, a 512x512 surface of its own with a one-plane table; `step 97 value 69`). **Fixed 2026-12-11, `out/kernel-still4`, not booted:** an `L008` surface of one plane takes plane 0 from its table; the lookup line names the format. Proof: no `step 97`; 12 gain map tiles in the HEIC |
| 7 | A 12 MP HEIC (48 tiles) and a software JPEG main image have never been coded | no delivery in any boot | after 1: check `encoder: session` lines and `heic` row of `ioslog checks`; `phone pull-log` for `CMPhotoCompressionSessionAddImage` errors |
| 8 | EXIF incomplete: ISO, 35 mm focal length, metering mode, white balance gains, CCT | 3.5 key lists | send `ISOSpeedRating`, `ISOBase`, `FocalLenIn35mmFilm`, `MeteringMode`, `AWB{R,G,B}Gain`, `CCT` from the host's capture result. **Written 2026-12-11, not booted, in part:** `ISOSpeedRating` (the host's), `ISOBase` 100, `FocalLenIn35mmFilm`, `MeteringMode` 5, `DigitalZoomRatio` 1 and the six AWB gains 4096 (neutral: the HAL's picture is white balanced). **Not done:** `CCT` and the HAL's real gains (the frame's wire has no room; they need a kernel and runtime change). **Done 2026-12-11 (e5e2d9a4, host-tested, not booted):** ISOSpeedRating and BrightnessValue from the HAL's capture result of each frame, stills too (SENSOR_SENSITIVITY x POST_RAW_SENSITIVITY_BOOST / 100, SENSOR_EXPOSURE_TIME, LENS_APERTURE), as are ExposureTime, FNumber and FocalLength (the last two only when the result's focal length is the stream's lens). The AWB gains stay 4096: the YUV is balanced already and no EXIF-only key exists (`_BWCopyWhiteBalanceMetadata` copies the same `AWB*Gain` keys the fusion reads); the real gains are only in the plug-in's line. CCT not sent (no standard Android tag; no vendor tag read). LuxLevel stays 400 (it feeds the scene flags: auto flash type 2, Night type 11, which are not served) |
| 9 | Frame statistics mostly empty (`AELimitsReached`, `AELocked`, `AFLocked`, `LTMCurve`, `NormalizedSNRQsum`, `ReadNoise_*`, `ISPMotionDataStatus`): scene flags stay 0, so no HDR, Night or auto-flash decision | 1.4 | send the lock and limit flags now (cheap, true values); leave SNR and noise until HDR brackets are wanted. **Written 2026-12-11, not booted:** `AELocked`, `AELimitsReached`, `AFLocked`, `AWBLocked` NO and `AFStable` YES; each NO is what a missing key reads as, so the scene flags and the capture type do not change. `AELimitsReached` and `AFStable` are not measured (the host passes no AE or AF state). **Done 2026-12-11 (e5e2d9a4, host-tested, not booted):** AEStable/AELocked, AFStable/AFLocked and AWBStable/AWBLocked follow CONTROL_AE/AF/AWB_STATE each frame (stable: converged, locked, flash required or inactive for AE; passive focused, focused locked or inactive for AF; converged, locked or inactive for AWB); a state the result lacks keeps the old constant. AELimitsReached is computed (FLASH_REQUIRED, or the sensitivity at its range's top with the exposure within 5% of the frame time) but sent NO unless `oneios-camera-frame-ae-limits=1`, since YES enters the scene flags (types 2 and 11). AFStatus stays 4; the capture type stays 10 |
| 10 | Deferred pools allocated and deferredmediad prewarmed although nothing can be deferred | zm68 pools, 22:38:41 | answer `isDeferredPhotoProcessingSupported` NO. **Written 2026-12-11, not booted:** answered NO (rollback `oneios-camera-deferred=1`): no deferred container pools or controllers. The plain Deep Fusion pools (capped to 1) stay while `maxDeepFusionOutputCount` is above 0; assetsd's deferredmediad prewarm is outside cameracaptured and not confirmed to stop |
| 11 | HDR video, 60 fps, 4K listed only when the hub can deliver them; no Dolby Vision | 6.3 | formats per mode; HLG `x420` only; phone A/B per format |
| 12 | Real EV- frame for "UB.HDR" | 1.5 | host camera bracketing with `RequestedExposureBias`; after 1 to 4 |
| 13 | Portrait: no depth, no segmentation, no inference engine | section 7 | stays off |

## 9. What was and was not verified

- Verified in logs: every line quoted with a boot name and time (zm40 to zm69).
- Read in the binary, not run: sections 1.3, 3.2 to 3.5, 4, 5.1, 6.2, 7.
- Not traced: `FigCaptureMovieFileSinkPipeline`'s per-format encoder settings, `BWIrisMovieGenerator`,
  `BWDeferredContainer`'s file layout, `_generatePreviewForSampleBuffer`, the `cameracaptured` executable (it is not
  in the shared cache).
- Nothing here was booted; no code was changed for it.
