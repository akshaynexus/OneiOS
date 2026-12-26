# Camera: what a lens or recording option actually promises

This change starts at upstream `cb2f1d27`. It keeps camera routing in the V54
profile, guest provider, and host camera bridge. It does **not** infer a capture
mode from a Samsung model number or select a lens by changing Camera.app’s
private device-type enum. A normal file saved by the iOS Camera app is the
end-to-end test; a working viewfinder or a passing host test is not.

## Zoom and viewfinder

| User-facing control | Meaning |
| --- | --- |
| Wide / front | Separate routes. Front is not a member of the rear zoom group; a rear logical Android ID is not proof of a particular physical sensor. |
| Physical zoom stops | On S26 Ultra the rear controls are **0.6× ultrawide, 1× wide, 3× tele, 5× supertele** when those routes exist. Front is a separate camera, not a fifth rear stop. These are user-facing values, not measured focal lengths. The inventory keeps each lens’s optical ratio relative to wide separately; selecting a physical stop must not crop merely because its focal ratio differs from the label. Other devices keep their existing calibration or nominal fallback. |
| Zoom between optical stops | Crop from an eligible physical lens. A 2× crop of wide is not a new physical camera. A V54 telephoto port may contain both telephoto routes; keep their capabilities separate. |
| Fixed video format | A virtual device that allows free lens switching can publish only formats common to its members. An individually supported mode is not automatically a group mode. Do not switch the running stream to an unsupported lens or silently resize a different lens’s picture. |

Separate the `PrimaryScaler` (continuous preview frame) from the still output.
A 4:3 photo preview and a 16:9 recording are different requests. At a zoom
crossing, check the selected route **and** the framing on real pixels: use a
near/far target; look for aspect changes, stretched circles, mirrored or
rotated output, stale frames, or a black viewfinder following a rejected mode.
A logical Android camera ID may select a constituent sensor internally: a
role label alone does not prove which sensor captured a frame. Retain the
physical ID (or capture-result active physical ID on a logical route) for
claims about hardware. A role opening does not demonstrate that an iOS build
shows a button for that role.

**Camera UI on iOS 27.x.** The V54 profile supplies the lens roles and zoom
coordinates; the optional Camera.app adapter only maps compatible controls to
those coordinates. It does not create a physical lens or change the device
type. On an S26 Ultra the new adapter is selected using the target guest’s
iOS product version rather than a list of build numbers. It still has to
recognize the CameraUI interface, the layout passed to it, and the generated
rear profile. An unrecognized layout remains Apple’s, not a claim of working
native zoom on a new iOS release. The ordinary camera bridge and front camera
do not require this adapter. Older runtime packages without the new adapter
do not gain 27.x compatibility by updating the host tool alone.

On the wire, the legacy `SET_FPS` / fixed-AE bit (`2`) is **not** a
recording-mode promise; Photo can use it and retain its dedicated still
surface. Only an atomic named Video request (begin options `4`, end `6`)
negotiates the per-route `FVM1` fixed-video map and sets both fixed AE and
exact-video (`4`) on the helper start. If the map is absent or the tuple
is not listed, the exact mode is refused; legacy preview and Photo remain
available. The two `4`s belong to different protocols.

Fig may change a movie’s frame-rate limits after selecting its format. The
provider treats those numbers as bounds, not a promise to capture at the
upper limit. A fixed 24, 30, 60 or 120 request can change to another listed
mode only at the same resolution on the current lens. If that tuple is
unavailable the current stream stays live; neither a local property write
nor a 120 Hz display establishes 120 FPS capture.

### Dedicated Video snapshot contract (S26 Ultra)

A named Video mode using the separate transport records a single native movie
stream. The host can also return that same frame and PTS when a snapshot is
requested; it does not open a second full-resolution Photo surface. Report the
movie dimensions for the processed StillImage and its passive intermediate tap,
not the Photo sensor size. This does not remove the snapshot callback. On
actual format transitions, an incompatible old snapshot pool must be released
from the configuration; a new caller-supplied binding remains visible exactly
as negotiated. Photo and shared/legacy transports retain their existing
still-capable profile.

The S26 Ultra iOS 27.3 log on ba5fd442 showed repeated 1080p30 format selection
followed by AVFoundation -11800 / underlying -12780 before the guest called
Start. The observed movie wire reported 1920×1080 for both preview and snapshot,
while the old device format exposed the full-resolution Photo dimensions.
This patch corrects that independent contradiction. It does not establish that
the hidden CMCapture assertion is resolved, or that 24/60/120 fps capture works.
An offline decode with the matching shared cache can isolate the original
assertion without a new device boot.

## Recording matrix and proof

For each role, evaluate this same matrix; do not assume every box is green:

| Negotiated YUV output | Fixed rates to evaluate (frames/s) |
| --- | --- |
| 1280 × 720 | 24, 30, 60, 120 |
| 1920 × 1080 | 24, 30, 60, 120 |
| 3840 × 2160 | 24, 30, 60, 120 |

Four rear routes give **48 candidates**; including front gives **60**. Keep a
separate result for each route, where it was enumerated (framework/NDK or
session/HAL), and the exact phone, firmware and build. Meaning of the stages:

1. **Absent / unknown:** absent lens, partial inventory, or no exact evidence.
   A variable AE range such as `[15,30]` does not establish fixed `[30,30]`.
2. **Requestable:** exact normal-session YUV size and fixed AE range. Firmware
   preparation intersects these with per-size timing information. A bounded
   native probe may refine an understated duration for its own route at ≤60;
   that is not an encoder or iOS test. For 120, require normal-session duration
   consistent with 120 **on that size and lens**. Never combine “4K supported”
   on one row with “120 supported” on another.
3. **Live:** verify actual incoming camera role, dimensions and frame timestamps
   after opening, and after any lens change. A `CAMERA_START` acknowledgement,
   the requested fixed rate, and a stable UI preview are not footage.
4. **Recorded:** save and reopen a movie made with iOS Camera on a continuously
   moving subject, preferably with a visible reference clock/frame counter.
   Check both the start and a sustained section after any switch. Inspect codec,
   coded dimensions, display rotation and sample timestamps, not merely the
   container’s nominal rate. Count frames/elapsed PTS; inspect interval outliers
   and compare successive decoded pictures against the moving reference to catch
   repeats. Check audio continuity, audio/video drift and preview framing.

For example, on the saved artifact (not on the phone):

```sh
ffprobe -v error -select_streams v:0 -show_entries \
  stream=codec_name,width,height,avg_frame_rate,r_frame_rate,time_base:stream_side_data=rotation \
  -of json clip.mov
ffprobe -v error -select_streams v:0 -show_frames \
  -show_entries frame=best_effort_timestamp_time -of csv=p=0 clip.mov
```

`r_frame_rate=120/1` alone cannot prove 120 different captured images/s. The
viewfinder takes the latest frame; fixed recording consumes retained samples in
sequence from a bounded ring. A slow consumer can still overrun it, and the
guest movie encoder has its own throughput limits. A 3840×2160 NV12 stream at
120 fps already carries about 1.49 GB/s of picture payload before copying and
encoding. A slower path should be reported, not relabeled as 120. The bridge configures ordinary YUV capture;
Android [constrained high-speed sessions](https://developer.android.com/reference/android/hardware/camera2/CameraDevice#createConstrainedHighSpeedCaptureSession(java.util.List,android.hardware.camera2.CameraCaptureSession.StateCallback,android.os.Handler))
require a different session and compatible preview/encoder surfaces. This
change does not implement that lane or 120→30 slow-motion encoding.

## Still photos, RAW and laser AF

Prefer processed YUV for the ordinary Photo output. Android’s ISP does the
sensor development; the provider must deliver actual 8-bit NV12 planes in the
negotiated video/full range, with compatible geometry and strides. Current
tag-1 native still packets do **not** carry a source color-range/dataspace tag;
validating the destination pixel type alone cannot certify end-to-end black and
white levels. Compare a neutral ramp/color chart in the actual saved photo; a
range mismatch needs source metadata and a single conversion at the boundary,
not a Camera.app pixel-format alias. A Bayer RAW16 buffer is not YUV with a
different tag. Where the separate optional RAW sensor path is enabled, it must
be developed into the requested pixel buffer; a DNG
used internally for development is not user-facing Apple ProRAW export.
`ONEIOS_CAMERA_RAW=0` forces a processed HAL source; `=1` requests calibrated
sensor RAW where available. Unset, empty and unrecognized values follow the
model default (processed on S26 Ultra). A failed RAW attempt can fall back to
YUV within the recovery bounds.

The Ultra sensor ratings (wide 200 MP, ultrawide 50 MP, tele 3× 10 MP,
supertele 5× 50 MP) identify modules, not four guaranteed output dimensions.
The current host still lane is bounded by 4096×3072; actual sizes can be
smaller. A [maximum-resolution stream map and pixel mode](https://developer.android.com/reference/android/hardware/camera2/CameraCharacteristics#SCALER_STREAM_CONFIGURATION_MAP_MAXIMUM_RESOLUTION)
would need separate negotiation and transport before claiming a native 50/200 MP
still. A larger interpolated file or EXIF value is not evidence. Laser AF assists
the vendor focus system; it is neither a fifth imaging lens nor a guarantee of
focus lock. A matching `camctl` can report AF, manual focus and manual exposure
separately (`--control-caps`); a positive minimum focus distance does not
establish these three controls. Verify near/far AF and sharpness on each
focus-capable physical route. For a still, record actual sensor route,
input/output dimensions, color range, orientation and framing, including a
shutter immediately after switching.

If an S26 Ultra camera is busy during V54 preparation, the last working
profile is retained and marked pending. The next switch retries the camera
profile without reinstalling unchanged guest binaries. A completed guest kit
install alone does not establish that a new camera profile was activated.

## Code map

- `tools/oneios-tool/crates/oneios-fwprep/src/{camera,camera_inventory,camera_photo}.rs`: inventory, grouped Fig profiles, photo capabilities.
- `userland/camera-zoom/route_{inventory,metadata}.inc`, `userland/ikernel-camera/formats.inc`, and `tools/oneios-tool/crates/oneios-tool/src/build_ikernel_guest.rs`: guest route and selected output format.
- `runtime/xnuhost/src/ikernel_host/camera_link.rs`: camera/helper handoff, viewfinder framing, fixed-format acceptance.
- `runtime/bridges/camera/{meta,core,backend_hal,backend_ndk,ring}.rs`: actual Android output, session type and delivery limits.
