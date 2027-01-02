# Camera compatibility and capture verification

The V54 profile, provider and host must agree on exact size, rate, transport
and eligible lens group. No model-name inference, guessed camera IDs or
nominal FPS fields establish hardware capability. See the
[capture bridge](../../runtime/bridges/camera/README.md) for negotiation,
logical rear-group discovery, PRIVATE probing and V2 transport.

## Photo and CameraUI

- Calibrated rear optics are 0.6×, 1×, 3× and 5×; Front is separate. A 2×
  crop is not a separate sensor, and laser AF belongs to vendor focus.
  Attribute logical frames to the reported physical member.
- S26 Ultra Photo defaults to processed YUV. A negotiated logical rear Photo
  session keeps preview and dedicated still output in one provider session,
  while the HAL selects the physical member and reports each captured lens.
  On S26 Ultra all processed NV12, including physical Photo and movie
  snapshots, requires the negotiated V2 arena; RAW16 sensor records remain
  separate. Video snapshots retain their movie frame and PTS. The current
  4096×3072 still bound does not establish 24MP output.
- The CameraUI adapter checks selectors, layouts and generated route evidence
  across 27.x. The native-only picker suppresses PAL aliases and exposes exact
  qualified 24 FPS modes. Rebuild the matching profile and ISP for contract
  changes. ABI checks do not certify all builds.

## Recording

- Atomic FVM1 Video starts own the exact requested tuple until a fresh Start.
  Fixed AE alone does not prove recorded FPS. Refuse unsupported size, rate or
  lens rather than relabeling footage or silently changing the optic.
- NORMAL PRIVATE targets exact FHD/UHD 24/30/60 candidates with individually
  qualified tuples, atomic acknowledgement and mandatory NV12 V2. The guest
  derives preview; settings-aware admission does not measure cadence.
- Native UHD30/60 RAW1 avoids excess encoder input copies while preserving
  actual PTS, leases and one terminal result. Validate distinct saved MOV
  frames, not only source or encoder delivery.
- Normal 24 requires its own exact-output duration and settings-aware evidence;
  constrained high-speed 120 remains separate and unsupported. Actual saved
  frame cadence must be measured, without inserting frames or relabeling rates.

## Acceptance

Stock S26 Ultra Photo trace (12MP, 2026-12-31): one logical camera session
configured once with 1920×1440 PRIVATE preview and 4000×3000 YUV/JPEG,
then saved four photos at 1×/0.6×/3×/5×, with respective capture members
56/58/52/54. Four RAW12 outputs were configured; this is neither a RAW16
nor a 24MP processed-still result. These Camera2 identifiers are evidence,
not direct-provider IDs. OneiOS logical Photo still requires a handset test
of the combined stream configuration, actual shutter member and uninterrupted
preview on zoom and capture.

Historical SM-S948B, iOS 27.3 (24C69), H.264: HD30 29.92 FPS, HD60 57.17 FPS
(4a991a23); UHD30 29.00 FPS/316 frames with clean finish and UHD60 40.67–42.66
FPS (f1074532). These are not all-lens or all-firmware qualification.

For each advertised tuple/lens verify first preview frame, actual physical
member, dimensions/rotation, zoom, Stop→Record and snapshots. Check decoded
MOV frame count / elapsed PTS, interval outliers, repetitions, audio continuity,
`raw_tx_budget`, finish errors and still color range using a chart/ramp. Do not
add queue counts to infer lost frames. Retain profiles on transient discovery failures.

Owners: fwprep (profile/inventory), camera-zoom (UI), ikernel-camera (provider),
camera_link (host), bridges/camera (capture), bridges/encoder (recording).
