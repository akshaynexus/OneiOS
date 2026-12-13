/*
 * SPDX-License-Identifier: MIT
 *
 * The stream formats CMCapture 27 matches: what a named stream format of the device's AVCaptureSession.plist
 * (MultiStream FigCaptureStreamFormats) asks for, the keys of our stream format made from it, and CMCapture's own
 * rule for "this stream format is that named format". The rule is csu_resolveFormatIndexForNamedStreamFormat of the
 * 24A446 shared cache (CMCapture 0x1b07b7644), read instruction by instruction (userland/camera/README.md, "How
 * CMCapture picks a stream format"). Plain C: the plug-in uses it, and tests/test_formats.c checks it on the host.
 */
#ifndef ONEIOS_CAMERA_FORMATS_H
#define ONEIOS_CAMERA_FORMATS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* The keys of a named format the resolver reads, as bits of ocf_params.has (the entry has the key). */
enum {
	OCF_HAS_SENSOR_W = 1u << 0, OCF_HAS_SENSOR_H = 1u << 1, OCF_HAS_FES = 1u << 2, OCF_HAS_FES_W = 1u << 3,
	OCF_HAS_FES_H = 1u << 4, OCF_HAS_BINNED = 1u << 5, OCF_HAS_HDR = 1u << 6, OCF_HAS_MAX_FPS = 1u << 7,
	OCF_HAS_SIFR = 1u << 8, OCF_HAS_SIFR_BF = 1u << 9, OCF_HAS_QBF = 1u << 10, OCF_HAS_MID_SYNC = 1u << 11,
	OCF_HAS_SIGNING = 1u << 12, OCF_HAS_UNSUPPORTED = 1u << 13,
};

/* A named stream format of the plist, by the keys the resolver reads (0 or false: the key is not there). */
struct ocf_params {
	int sensor_w, sensor_h;         /* SensorWidth, SensorHeight */
	bool fes;                       /* FES */
	int fes_w, fes_h;               /* FESWidth, FESHeight */
	bool binned;                    /* Binned */
	bool hdr;                       /* HDR */
	int max_fps;                    /* MaxFrameRate */
	bool sifr;                      /* SIFREnabled */
	int sifr_bf;                    /* SIFRBinningFactor */
	int qbf;                        /* QuadraBinningFactor */
	bool mid_sync;                  /* OptimizedForMidFrameSynchronization */
	bool signing;                   /* SecureSigningFaceIDSupported */
	bool unsupported;               /* Unsupported: the resolver skips the name */
	unsigned has;                   /* OCF_HAS_*: which keys the entry has (a companion's "take it when there") */
};

/* The bit of a key's name ("SensorWidth": OCF_HAS_SENSOR_W), or 0 for a key the resolver does not read. */
unsigned ocf_key_bit(const char *name);
/* Sets the key of `bit` to value (a boolean: 0 or 1) and marks it there; ocf_unset takes it away. */
void ocf_set(struct ocf_params *p, unsigned bit, int value);
void ocf_unset(struct ocf_params *p, unsigned bit);
/* Marks every key whose value is not 0 as there (for entries written as C literals). */
void ocf_mark(struct ocf_params *p);

/*
 * How CMCapture 24A446 makes a companion's named format (csu_createMultiStreamSourceFormatsArrayAndAddAVCompressionSettingsAttribute,
 * 0x1b07b2f7c, read instruction by instruction; userland/camera/README.md "How CMCapture builds a companion"): a mutable copy of the
 * parent's entry, then these steps with the companion's entry, then the resolver under the name parent + suffix. A companion
 * key that is not in the table (UltraHighResCompanionFormat) is not resolved there.
 */
enum ocf_op {
	OCF_TAKE_IF_THERE,              /* the companion's value, when the companion has the key */
	OCF_TAKE,                       /* the companion's value, or none (the key removed) when it has not */
	OCF_SET_TRUE, OCF_SET_FALSE,
	OCF_REMOVE,
	OCF_SET_TWO,                    /* the number 2 (FullBinSIFR's SIFRBinningFactor) */
};
struct ocf_step {
	const char *key;
	enum ocf_op op;
};
struct ocf_companion {
	const char *key;                /* the parent's key: a dictionary (an array of them for FESCompanionFormats), or a flag */
	const char *suffix;             /* CMCapture's name of it: the parent's name and this */
	bool flag;                      /* key is a boolean of the parent (HasSensorHDRCompanionFormat), not a companion entry */
	bool skip_unsupported;          /* a companion entry with Unsupported is skipped */
	struct ocf_step steps[12];      /* ends at the first key NULL */
};
/* The rule for a parent's key ("FESCompanionFormats", "HasSensorHDRCompanionFormat"), or NULL. */
const struct ocf_companion *ocf_companion_rule(const char *key);
/* The companion's named format as CMCapture's resolver reads it: the rule's steps on the parent's keys. */
void ocf_companion_params(const struct ocf_companion *c, const struct ocf_params *parent, const struct ocf_params *companion,
    struct ocf_params *out);

/* The stream's WhiteBalanceGain: { RedGain, GreenGain, BlueGain } integers with 12 fraction bits (CMCapture reads each with
 * scvtf #12 into the source's DefaultWhiteBalanceGains, 0x1b07ace0c). The picture comes white-balanced: each gain is 1. */
#define OCF_WB_GAIN_ONE 4096
/* A gain as CMCapture reads the integer. */
double ocf_wb_gain(int fixed);

/* The keys of one of our stream formats (SupportedFormatsArray) that the resolver compares, named as in CMCaptureCore. */
struct ocf_format {
	int sensor_w, sensor_h;         /* kFigCaptureStreamVideoFormatKey_SensorWidth, _SensorHeight */
	int fes_out_w, fes_out_h;       /* _FrontEndScalerOutputWidth, _FrontEndScalerOutputHeight (0: not put) */
	bool binned;                    /* kFigSupportedFormat_VideoIsBinned */
	int hdr_mode;                   /* _SensorHDRMode (0: not put) */
	int max_fps;                    /* kFigSupportedFormat_VideoMaxFrameRate */
	bool sifr;                      /* _SIFREnabled */
	int sifr_bf;                    /* _SIFRBinningFactor (0: not put) */
	int qbf;                        /* _QuadraBinningFactor (0: not put) */
	bool mid_sync;                  /* _OptimizedForMidFrameSynchronization */
	bool signing;                   /* _SensorSigningEnabled */
	bool experimental;              /* kFigSupportedFormat_Experimental: the resolver skips the format */
};

/* The format that the resolver matches to p (a named format without a sensor size gets 1920x1080; MaxFrameRate 30). */
void ocf_format_for(const struct ocf_params *p, struct ocf_format *f);

/* CMCapture's rule: true when the resolver takes f for p. */
bool ocf_matches(const struct ocf_params *p, const struct ocf_format *f);

/* Two formats the resolver cannot tell apart. */
bool ocf_same(const struct ocf_format *a, const struct ocf_format *b);

/* The index of the first format of fs that the resolver takes for p (as CMCapture: the first match), or -1. */
int ocf_resolve(const struct ocf_params *p, const struct ocf_format *fs, int n);

/*
 * The per-frame kFigCaptureStreamMetadata_ISPMotionData an ISP attaches (CMCapture 24B156 FigMotionISPMotionDataFromCFData
 * and FigMotionGetMotionDataFromISP, read instruction by instruction): a CFData of a header { u32 version (0), i32 count }
 * and count entries of 40 bytes { u64 host time; i32 (unused here, 0); i32 quaternion w, x, y, z (Q30); i32 gravity x, y, z
 * (Q16) }, little-endian; its length must be 8 + 40 * count. Without it every frame failed "cfISPMotionData"
 * (FigMotionProcessingUtilities.c:355) in -[BWMultiStreamCameraSourceNode _attachCameraIntrinsicMatrixToSampleBuffer:...].
 * We have no gyro samples per frame: one entry at the frame's time, no rotation, gravity straight down the picture's
 * y axis (a phone held upright), as a still iPhone reports it.
 */
#define OCF_ISP_MOTION_ENTRY 40
#define OCF_ISP_MOTION_SIZE (8 + OCF_ISP_MOTION_ENTRY)
#define OCF_Q30_ONE (1 << 30)
#define OCF_Q16_ONE (1 << 16)
void ocf_isp_motion_data(unsigned char out[OCF_ISP_MOTION_SIZE], unsigned long long host_time);
/* CMCapture's per-frame check of an ISPMotionData blob (version 0, length 8 + 40 * count): its count, or -1. */
int ocf_isp_motion_count(const unsigned char *data, unsigned long length);

/*
 * The frame's exposure and rolling-shutter readout that iOS's motion code takes from each frame's metadata (README
 * "The movie's video stabilization", 2026-12-10; CMCapture 24B156 and VideoStabilizationV2, read instruction by
 * instruction): kFigCaptureStreamMetadata_ExposureTime (a CFNumber double, seconds), FrameRollingShutterSkew (SInt32,
 * microseconds: the readout of this frame's rows) and RollingShutterSkew (SInt32, microseconds: the readout of the raw
 * sensor's RawSensorHeight rows). Without them every movie frame was dropped by the video stabilization ("VIS ... error
 * -12783, VIS Processor ready callback, generating drop", zm38) and the movie had no video track.
 * From the frame header when the host fills it (exposure_lines x line_ns; line_ns x rows for the readout), else an
 * estimate: the exposure half the frame interval (a 180-degree shutter), the readout three quarters of it and at most
 * 33 ms (the phone's HAL does not pass either through yet). Both at least 1 us and at most the frame interval. fps 0
 * is 30. Our picture is the whole readout, so the two skews are the same.
 */
struct ocf_motion_times {
	double exposure_s;      /* ExposureTime */
	int32_t skew_us;        /* FrameRollingShutterSkew and RollingShutterSkew */
	bool exposure_estimated, skew_estimated;
};
void ocf_motion_times(unsigned fps, unsigned exposure_lines, unsigned line_ns, unsigned rows, struct ocf_motion_times *out);
/*
 * CMCapture's FigMotionComputeFramePTSOffsetFromISPCrop (24B156 0x1b07013c4): the time from the frame's PTS to the
 * readout of the first row of the valid crop, (crop_y - readout_y) x skew_us / (raw_h x 1e6) seconds; -1 when raw_h
 * is not above 0 (CMCapture's ":500 number" assert, -12780). Our rects all start at row 0: the offset is 0.
 */
double ocf_pts_offset_s(double crop_y, double readout_y, int32_t skew_us, int32_t raw_h);

/*
 * What the hub asks the phone's camera for (README "The preview at the ISP's size", 2026-12-10). full: the active
 * format's picture (fmt_w x fmt_h) scaled down into box_w x box_h (the transport's largest frame) and into the camera's
 * own largest picture cam_w x cam_h (the kernel's list; 0 x 0: not known): the photograph's frame. preview: the largest
 * output the graph streams (out_w x out_h: PrimaryScaler, SecondaryScaler; 0 x 0: none), scaled down into the same boxes,
 * so that the phone's ISP scales each frame to about the size the preview shows (zm31: 4080x3060 frames scaled on the
 * CPU into a 2304x1650 preview took 101 ms a frame, the preview ran at 8.9 fps). The host takes the size of its list
 * nearest each (runtime/bridges/camera meta.rs pick_size_within). The preview is never larger than full. Sides even, at
 * least 16; 1920x1080 when the format names no size.
 */
struct ocf_hub_asks {
	unsigned full_w, full_h;
	unsigned preview_w, preview_h;
};
void ocf_hub_asks(int fmt_w, int fmt_h, int out_w, int out_h, unsigned cam_w, unsigned cam_h, unsigned box_w, unsigned box_h,
    struct ocf_hub_asks *out);

/*
 * Whether this frame may be the photograph (StillImage) while one is wanted: the hub asks for the full picture when a
 * photograph is wanted and gives the first frame of that size. asks_same: the full and the preview ask are one (no
 * restart: any frame); full_selected: the full picture is asked; frames_since: frames read since it was asked; the
 * frame's size and the preview frames' size before the ask. A frame of another size than the preview's is the new one;
 * after OCF_STILL_WAIT_FRAMES frames any frame is taken (a host that gives the same size for both never stalls a photo).
 */
#define OCF_STILL_WAIT_FRAMES 60u
bool ocf_still_frame_ok(bool asks_same, bool full_selected, unsigned frames_since, unsigned frame_w, unsigned frame_h,
    unsigned preview_frame_w, unsigned preview_frame_h);

/*
 * What the hub does with one member of its camera for one camera frame (README "The secondary lenses' metadata"):
 * OCF_MEMBER_GIVE the frame, OCF_MEMBER_SHARE only its metadata (the master's frames carry it in
 * SynchronizedStreamsSlaveMetadataByPortType, which BWBravoStreamSelector needs to switch lenses), or nothing. primary:
 * the master (else the lens in use, or the only member) gets every frame; off: a secondary whose StreamingOutputsEnabled
 * is 0 and that is asked no photograph; every: a secondary's one frame in N; tick: the hub's frame count; share: the
 * metadata of a lens given no frame is shared (oneios-camera-secondary-md=0 turns it off). Every secondary is then given
 * a frame or shares its metadata at least once in OCF_SHARE_EVERY frames: well inside the master's 30-frame window.
 */
/*
 * The pinhole focal length in pixels of a WxH picture whose diagonal field of view is that of a lens of EQUIV35_MM on
 * a 35 mm frame (43.27 mm diagonal): kFigCaptureStreamMetadata_PinholeCameraFocalLength. The phone's wide camera is
 * taken as 24 mm and its front camera as 26 mm (the Galaxy S24 and S25 Ultra: 23-24 and 26 mm); 0 for no size.
 */
#define OCF_WIDE_EQUIV35_MM 24.0
#define OCF_FRONT_EQUIV35_MM 26.0
double ocf_pinhole_focal_px(double equiv35_mm, int w, int h);

/*
 * ocf_lens_fov_deg: a lens's horizontal field of view (kFigSupportedFormat_VideoFieldOfView, degrees) from the wide
 * camera's WIDE_FOV_DEG and the lens's focal length over the wide's (LENS_OF_WIDE: its base zoom over the wide's, the
 * ultra-wide 1 / 1.7754, the telephoto 7.63422 / 1.7754 on V54): 2 atan(tan(WIDE_FOV_DEG / 2) / LENS_OF_WIDE).
 * WIDE_FOV_DEG itself for a ratio of 1, none (0 or less) or out of reason (above 100); 0 for no wide field. Every stream
 * format said the wide's OCF_WIDE_FOV_DEG until 2026-12-12 (zm188), so the ultra-wide's AVCaptureDeviceFormat said
 * 78 degrees, the telephoto's too: the ultra-wide now says about 110, the telephoto about 21.
 */
#define OCF_WIDE_FOV_DEG 78.0
double ocf_lens_fov_deg(double wide_fov_deg, double lens_of_wide);

/*
 * The QuadraBinningFactor a frame of a camera carries (kFigCaptureStreamMetadata_QuadraBinningFactor, 2026-12-11, zm98,
 * zm99, zm104: every front photograph -73247). NRFV4 -[UBProcessorV4 getProcessingTypeKey:metadata:separateHWISP:]
 * takes the frame's exposure parameters' QuadraBinningFactor (0 when absent) and asks the Quadra tuning
 * ("DefaultUBModeQuadraParameters", "SingleImageQuadraParameters", ...) when it is 1, an unbinned quadra readout, and
 * the plain one otherwise. V54's back tunings have both; Front-IQTuning.plist has no Quadra entry, so with 1 the
 * front's denoiseAndSharpening was nil (UBProcessorV4.m:1111) and the photograph failed. 0 is what a sensor
 * without a quadra readout gives: CMCapture and NRFV4 scale by it as max(factor, 1) (the intrinsic matrix,
 * _loadFrameMetadata), so the geometry is that of 1. The back cameras keep 1 (their photographs work, zm96-zm99).
 * QUADRA_TUNING: the camera's tuning has Quadra entries.
 */
int ocf_frame_quadra_binning(bool quadra_tuning);

/*
 * A source format's crop turned to its output's orientation (2026-12-11, zm107: the front movie). CMCapture's resolver does
 * not compare the FES crop, so the front's landscape Video-16x10-FES-30 (crop 2496x1560) and Video-FES-30 share the
 * stream format made from the portrait Video-10x16-FES-30 (crop 1560x2496), and their device formats (1920x1080) were
 * given its portrait crop: a landscape movie would fit inside 1560 wide. True when the output (OUT_W x OUT_H) and the
 * crop (CROP_W x CROP_H) are both oblong, one landscape and the other portrait, and the turned crop fits the space
 * (SPACE_W x SPACE_H, the FES output; 0 for none): then the crop's width and height (and the sensor crop's) swap.
 */
bool ocf_crop_turns(int out_w, int out_h, int crop_w, int crop_h, int space_w, int space_h);

/*
 * A square source format's crop made square (2026-12-12, zm179: the front movie had no picture). The front's square
 * Video-FES-30 (FES 2496x2496, no crop: the 1920x1920 device format 1080p30 and its 10-bit variant, the Center Stage
 * formats with DynamicAspectRatioSupported the Camera app looks for in video mode, and UHD30, 720p30, the binned ones)
 * shares the stream format made from the portrait Video-10x16-FES-30 (crop 1560x2496), so a 1920x1920 output was
 * given a crop 1560 wide. True when the output (OUT_W x OUT_H) is square, the crop (CROP_W x CROP_H) oblong, and its
 * long side fits the space (SPACE_W x SPACE_H: the FES output for the FES and post-GDC crops, the sensor for the
 * sensor crops; 0 for none): then each crop pair becomes its long side square (2496x2496, the sensor's 4896x4896).
 */
bool ocf_crop_squares(int out_w, int out_h, int crop_w, int crop_h, int space_w, int space_h);

/*
 * A stream format's FES crop opened to its square FES output (2026-12-12, zm181: the front movie still had no picture).
 * CMCapture checks each device format against the stream format it resolves to before making it
 * (csu_createSourceFormatDictFromDeviceFormat, FigCaptureSourceBackingsProvider.m:7879): the format's Width and
 * Height must fit the stream format's CropWidthForFES/CropHeightForFES (else its FES output, else its sensor). The
 * front's Video-FES-30, Video-16x10-FES-30 and Video-10x16-FES-30 all resolve to the stream format made from the
 * portrait one (crop 1560x2496), so every front format wider than 1560 was dropped: 1080p30 and its 10-bit 1920x1920
 * x420 (the only square HDR10 1080p one, what the Camera app's front video lookup asks for), 1080p30-16x9, and on
 * Video-10x16-30's 2880x4608 crop UHD30's 3840x3840. True when the FES output (NATIVE_W x NATIVE_H) is square and the
 * crop (CROP_W x CROP_H) oblong and inside it: the stream format then says the FES output as its crop, and each source
 * format gets its own orientation's crop back from its post-GDC crop (OneiOSCamera.c, oneios_camera_crop_orientation).
 */
bool ocf_fes_crop_opens(int native_w, int native_h, int crop_w, int crop_h);

/*
 * The part of a square buffer an oblong output fills (2026-12-12, zm182: the front video's viewfinder was black). With
 * a dynamic aspect ratio (the front's square Center Stage formats) CMCapture makes the output's pool square at its
 * largest side (2112x2112) and configures the output oblong inside it (PrimaryScaler 2112x1320, CropRect 0,468
 * 2496x1560): the picture is the configured size at the buffer's origin, said by its ValidBufferRect. The plug-in
 * filled the whole square and said it valid, and the preview stayed black while the movie (VIS's crop of the middle)
 * had a picture. True, with *W x *H the configured size, when the buffer (BUF_W x BUF_H) is square and the
 * configured output (CFG_W x CFG_H) oblong and inside it; else false and *W x *H the buffer.
 */
bool ocf_output_region(int buf_w, int buf_h, int cfg_w, int cfg_h, int *w, int *h);

/*
 * The size a video output's buffer is filled at and said valid (2026-12-12, camera-lens63). REGION_ON is the switch
 * oneios-camera-output-region=1 (off by default since zm184: ocf_output_region engaged, the front video's viewfinder
 * stayed black and its movie regressed, a green band over the left quarter). Off, or with no configured size (CFG_W 0),
 * *W x *H is the whole buffer, as before camera-lens61; on, ocf_output_region's part. True when it is not the buffer.
 */
bool ocf_output_fill(bool region_on, int buf_w, int buf_h, int cfg_w, int cfg_h, int *w, int *h);

/*
 * Where a lens's frame shows the HAL's picture (2026-12-10, zm55). Every back lens of iOS is fed from the one HAL
 * picture, whose field of view is FIELD times the wide camera's (the zoom sent, over the zoom the master shows whole);
 * a lens whose own field is OF_WIDE times the wide's shows it at k = FIELD / OF_WIDE of its frame: k > 1, the picture
 * placed at 1/k in the middle (the lens sees more than the HAL gives); k < 1, the middle 1/k of the picture cropped
 * (the lens sees less); 1, whole. Within OCF_LENS_PLACE_SLACK of 1 (the HAL's 0.60 against the ultra-wide's 0.563)
 * it is 1. No field (0: the HAL does not zoom) or no lens: 1.
 */
#define OCF_LENS_PLACE_SLACK 1.10
/* camera-lens58 (zm176): as ocf_lens_place, but a picture wider than the lens (FIELD under OF_WIDE) is always cropped to the
 * lens's field, within the slack too: only a narrower one is taken whole within it (no black) */
double ocf_lens_place_exact(double field, double of_wide);
double ocf_lens_place(double field, double of_wide);

/*
 * A lens switch that looks continuous (2026-12-11, zm120 and zm121; README "The look of a lens switch"). The HAL changes
 * its camera some 0.4-0.7 s after a zoom that passes one, with 100-320 ms without a frame at the change (the frames'
 * focal length says which camera made each). Until then a wider lens's frames can only be the old camera's picture.
 *
 * ocf_sensors: the widest field each of the HAL's cameras (by its frames' focal length) was seen to give, learned from
 * frames whose focal length and field stood for OCF_SENSOR_STEADY frames. ocf_sensor_field: the field of a frame's
 * picture, FIELD (what the zoom sent asks) but not wider than its camera gives: the wide's picture stays 1.00x of the
 * wide after 0.56x was asked, until the frames come from the ultra-wide. A camera not seen steady yet: FIELD.
 * camera-lens23 (zm136, zm137): a camera seen steady only at a narrower field (the telephoto at 4.30x) learned that as
 * its widest, so the first frames of the 0.6x -> 4.3x zoom's cut to it, which say about 3.3x, were taken for 4.30x: a forced
 * step of 1.20 and 1.31 times. The frame at which the HAL changes its camera with a field not wider than
 * the frame before's (a zoom in, or the target of a zoom out) shows a field its new camera gives: its base comes down to
 * it. A frame that says a wider field than the one before on the same camera (the HAL's new ratio before its camera
 * changes) teaches nothing.
 */
#define OCF_SENSORS 6u
#define OCF_SENSOR_STEADY 30u
struct ocf_sensors {
	uint32_t focal_um[OCF_SENSORS];
	double base[OCF_SENSORS];
	uint32_t run_focal_um;
	double run_field;
	unsigned run;
	uint32_t last_focal_um;          /* the frame before's camera and field (a camera change on a zoom in) */
	double last_field;
};
void ocf_sensor_seen(struct ocf_sensors *t, uint32_t focal_um, double field);
double ocf_sensor_field(const struct ocf_sensors *t, uint32_t focal_um, double field);

/*
 * ocf_zoom_field (2026-12-12, camera-lens21): the field of a frame's picture, in the wide camera's, from the zoom ratio
 * its own capture result says it shows (ONEIOS_CAMERA_META_ZOOM), while ASKED was asked of the HAL and the picture's
 * field will be TARGET once the HAL shows what was asked (TARGET is ASKED, but for a lens's own ZoomFactor). Until then
 * (the HAL's lag, its ramp) the field is TARGET x SHOWN / ASKED: the frame's own, not a guess of how many frames the
 * HAL takes. The HAL ends at its limits (0.56x asked gives 0.60x for good), so a ratio that stays short of the one
 * asked is taken for a limit: after OCF_ZOOM_LIMIT_FRAMES equal frames since the ask once it moved or the camera
 * changed since the ask (CAMERA: any number that names the frame's camera, 0 not known), after OCF_ZOOM_LIMIT_STEADY
 * equal frames since the ask in any case (the HAL's lag is 6-8 frames). A frame that shows a ratio beyond a limit
 * forgets it (it was a slow HAL, not its end). A frame at the lower limit with a wider field asked has the field
 * TARGET, with *AT_LIMIT set (no black: the HAL gives no wider picture); that also covers a HAL that says 1x for its
 * ultra-wide's frames. A frame at the upper limit with more asked keeps its own field, TARGET x SHOWN / ASKED, with
 * *AT_LIMIT set: the rest is a digital crop of its picture (camera-lens28, zm144: the lens guard keeps the wide at 2.90x
 * for 4.30x or 9.01x; taken for the field asked, the steady "4x" and "8x" were the HAL's 2.90x uncropped, and the 8x to
 * 1x switch began with a step of 3.4 times). The caller keeps every field within what the
 * frame's camera gives (ocf_sensor_field): a HAL that says the new ratio before its camera changes. Nothing shown,
 * asked or aimed at: TARGET.
 */
#define OCF_ZOOM_LIMIT_FRAMES 6u
#define OCF_ZOOM_LIMIT_STEADY 30u
struct ocf_zoom_track {
	double lo, hi;                  /* the HAL's limits as learned (0: not yet) */
	double asked, at_ask;           /* the ratio asked now, and what the frames showed when it was first asked */
	double last;                    /* the last frame's ratio */
	uint32_t camera, camera_at_ask;
	unsigned same;                  /* frames in a row at `last` since the ask */
};
double ocf_zoom_field(struct ocf_zoom_track *t, double shown, double asked, double target, uint32_t camera, bool *at_limit);

/*
 * ocf_hold_step: how much larger than its true size the master's picture is shown, M >= 1, for a frame whose picture
 * would be placed at 1/K of the buffer (ocf_lens_place) while iOS shows the middle 1/Z of it (its zoom on that lens).
 * K over Z: the picture would not fill what iOS shows (black around it), so it is held at the display's size, M = K / Z
 * and OCF_HOLD_OVERSCAN more (iOS's zoom of the frame's moment is a little past the one known here). When K comes down
 * (the new camera's first frame), M eases to 1 over OCF_HOLD_ANIM_NS: the new picture starts at the held framing and
 * zooms out to the one asked. A hold of OCF_HOLD_MAX_NS without the new camera ends the same way (the true placement,
 * black around it). The frame is then made with K / M.
 */
#define OCF_HOLD_ANIM_NS 200000000ull
#define OCF_HOLD_MAX_NS 1500000000ull
#define OCF_HOLD_OVERSCAN 1.03
struct ocf_hold {
	double m, from;
	uint64_t anim_from_ns, held_from_ns;
	bool anim;
};
double ocf_hold_step(struct ocf_hold *h, double k, double z, uint64_t now_ns);

/*
 * ocf_zoom_ease_step (2026-12-12, camera-lens22; zm134): what the master's frames show through a zoom change, eased,
 * as an iPhone's lens button zooms. iOS jumps its zoom at a lens button (1.775 to 7.634 in one decision of its stream
 * selector) and the placement followed at once: zm134's 1x -> 4.3x showed 4.3x from the first frame of the new master
 * (a 4.3 times jump, the HAL's own ramp hidden under the crop), and a zoom out showed the hold's ease of 200 ms: 2.07
 * times between two frames from 9x to 1x, 1.83 from 4.3x. Now what is shown is a zoom of the wide (the lens's field x
 * iOS's crop x the hold's M) that moves toward ASKED (what iOS shows) by at most OCF_EASE_STEP a frame, its speed
 * rising from rest by a third of that a frame and falling in time to stop there, and never wider than FLOOR (the
 * HAL's picture: no black around it). A frame is a step, so a late frame shows no larger change. 1x -> 4.3x takes 19
 * frames (633 ms at 30 fps, 317 ms at 60), 1x -> 0.6x 8. A zoom out moves once the HAL's wider picture comes (the
 * floor holds it as the hold did); a zoom in shows more than iOS asks of the master (M < 1: the HAL's wider picture
 * placed smaller) until the ease gets there. A FLOOR above the ease forces it (*FORCED: by more than OCF_EASE_STEP).
 * The first frame, or one after OCF_EASE_RESET_NS without a frame, shows ASKED (or FLOOR) at once. The runtime's
 * Samsung-style ramp (runtime/bridges/camera samsung_ramp_steps, post19) keeps the HAL's picture under the ease on a
 * zoom in and sends a zoom out at once, so the cut lands inside the ease. camera-lens24: iOS does not jump; its stream
 * selector is given the target at once while the preview ramps to it (ocf_ios_ramp): ASKED is iOS's own zoom of each
 * frame (ocf_master_place).
 *
 * camera-lens30 (zm145, the owner: an iPhone's own animation): iOS's ramp is the iPhone's animation, and the cap of
 * OCF_EASE_STEP was ours, to hide the HAL's jumps; a 4x -> 0.5x took 24 frames where iOS's takes 8. With E->OWN (ASKED
  * is iOS's own zoom of the frame, ocf_master_place) and not E->CAPPED, a frame in which ASKED moves by a ramp's step (at
 * most OCF_EASE_FOLLOW_MAX) may move what is shown by up to OCF_EASE_FOLLOW times that step (in its log), and at
 * least OCF_EASE_STEP: on iOS's zoom it follows it frame by frame, behind it (a hold, the floor) it catches up at
 * most a tenth faster than iOS moves; while iOS stands still the ease of OCF_EASE_STEP. A larger change of ASKED (a
 * jump: the selector's zoom, not a ramp) and E->CAPPED (oneios-camera-lens-follow=0): OCF_EASE_STEP alone.
 */
#define OCF_EASE_STEP 1.09
#define OCF_EASE_ACCEL_FRAMES 3u
#define OCF_EASE_RESET_NS 500000000ull
#define OCF_EASE_FOLLOW 1.10
#define OCF_EASE_FOLLOW_MAX 1.7
#define OCF_EASE_CATCHUP 1.12        /* behind iOS in the way it moves: this more a frame than its step (camera-lens33) */
/*
 * camera-lens40 (zm157's 8x -> 1x, screen recording frames 893 and 906): iOS's crop skips steps of its own ramp, two at
 * once (5.58 -> 3.66 and 2.44 -> 1.61, x1.52, where its steps around them were x1.14-1.32). The first was followed as
 * it came (a x1.52 step on the screen, 1.76 the recording's); the second, past OCF_EASE_FOLLOW_MAX after a frame placed
 * for its said 2.78 where it cropped 2.44, was taken as a jump: the ease from rest, the screen 2.44 -> 2.78, a zoom in
 * inside the zoom out. A step in the way iOS's ramp moved within OCF_EASE_RAMP_NS is still the ramp's; one over
 * OCF_EASE_SKIP times the ramp's step before it (in the log) and over OCF_EASE_SKIP_MIN is a skip: the screen moves at
 * most a tenth more than the mean of the two steps, and catches up on the frames after (iOS's ramps whose steps grow
 * less than that are followed as before). zm157's replay: the largest step 1.37 (1.52), none back (1.14), at iOS's 1.13
 * when iOS is. Only with E->skip (camera-lens41: the plug-in sets it where the lens hold is on, the S25 Ultra's row;
 * oneios-camera-ramp-skip=0 none); without it camera-lens39's.
 */
#define OCF_EASE_SKIP 1.8
#define OCF_EASE_SKIP_MIN 1.35
#define OCF_EASE_RAMP_NS 150000000ull
/*
 * camera-lens44 (zm160's 1x -> 0.5x, the owner: seamless, not "stop, then rush"). The wide shows only 1.13 times the
 * field of iOS's 1x, and the ultra-wide's first frame comes 160-200 ms after iOS's ramp starts: iOS's ramp passes the
 * wide's field in 3 frames, the hold then stood 4-5 frames, and the cut came with steps of 13%, 6%, 9%, 8% (the
 * recording's frames 142-178, every 1x -> 0.5x of zm156-zm160). It did not even stand: at the hold's first frame the
 * picture was 0.90-0.92 of the screen with black around it, then grew 3% a frame back to the whole screen, as the
 * screen cropped each frame by iOS's crop of the frame after it (the model's next zoom, ocf_ios_zoom_guess_sent's
 * LO, which ocf_ios_place_lo left out over 1). With E->glide (ocf_master_place's P->glide, the plug-in's with the lens
 * hold): a zoom out toward a target the HAL's picture does not reach, from a frame shown within OCF_GLIDE_ROOM of the
 * picture's edge (its field and OCF_HOLD_OVERSCAN; the wide's 1x is 1.09 from it, a 8x on the telephoto's picture is
 * not), glides: each frame is placed for that next crop (P->z_next, ocf_ios_place_lo_out; until OCF_GLIDE_ACCEL_NS
 * after the cut), and what is shown moves to
 * the edge no faster than in even steps timed to reach it at the cut (OCF_GLIDE_HOLD_NS after iOS's first step, then
 * the mean of the last cuts' times, learned); after it what is shown speeds up from that pace by at most a third of
 * OCF_EASE_STEP a frame (OCF_EASE_ACCEL_FRAMES) for OCF_GLIDE_ACCEL_NS: a zoom out that starts slowly and gathers
 * speed, without a stop. zm160's replay: 1.6% a frame to the edge, the cut, 3%, 6%, 9%; no frame stands, none black.
 */
#define OCF_GLIDE_ACCEL_NS 500000000ull
#define OCF_GLIDE_HOLD_NS 220000000ull
/*
 * camera-lens49 (zm167's 8x -> 1x): the glide's cut timed from the zoom's send, not from iOS's first step. The HAL takes
 * its other camera (or its wider picture) 223-268 ms after the zoom that crosses to it is sent, whatever the switch
 * (zm167: 1x -> 0.5x 250, 223, 268, 261 ms; 8x -> 1x 233 ms), while iOS's first step comes 35-100 ms after it by
 * iOS's delay (2 frames from 8x): timed from that step with the 1x -> 0.5x's 238 ms learned, the 8x -> 1x's glide went
 * at 12% a frame for a cut due 105 ms later than it came, and the screen then caught up with iOS in steps of 27% and
 * 34% (the recording's -44.8%, -51.6%). With P->glide_send and P->send_ns, the glide's cut is due OCF_GLIDE_CUT_NS
 * (learned: the mean of the last four, P->glide_cut_ns) after the send.
 */
#define OCF_GLIDE_CUT_NS 240000000ull
#define OCF_GLIDE_ROOM 1.25
/*
 * camera-lens46 (zm163's recording, frames 555-582 and 2182-2213): the screen crops each frame by iOS's crop of that
 * frame, not of the frame after it. The recording's zoom, step by step, is the trace's (iOS's said crop of the
 * frame itself) through big steps of the crop (1.23, 1.28, 1.37, then 1.15 at 1.86 -> 1.56), where the crop of the
 * frame after would give 1.15 and 1.08. Placed for the next crop, each gliding frame was shown a step of iOS's ramp
 * tighter than placed: the glide began with a zoom in of 5-7% (1x -> 0.5x) and the 8x -> 0.5x's hold went 3.17, 3.69,
 * 4.20, 3.97 (a ramp step of 15-32% a frame). Now each frame is placed for its own crop, and what is shown glides to,
 * and holds at, OCF_GLIDE_EDGE times the picture's edge (its field and OCF_HOLD_OVERSCAN; never tighter than shown
 * before): the margin the next crop gave in zm162 and zm163 (the glides' last frames 1.06-1.10 times the field, no
 * black), against zm160's hold at 0.98-0.99 of it with black around (not explained by the crop: a guess, iOS's crop
 * of the picture there a little off the said one). P->glide_next: camera-lens44/45's placement for the next crop.
 */
#define OCF_GLIDE_EDGE 1.05
/*
 * camera-lens47 (zm165's 8x -> 0.5x, the recording's frames 2500-2519): shown 1.45 times the glide's edge when iOS's
 * ramp began, past OCF_GLIDE_ROOM, the screen followed iOS's own first steps (12% and 20% a frame), stood at the edge
 * for 3 frames and took the cut with a 30% step over two frames: the stop, then the rush, that the glide is for. With
 * P->glide_far a zoom out toward a target the picture does not reach glides from its first step whatever the distance:
 * even steps to the edge by the cut (5-6% a frame from 8x), then the speed gathered after it.
 */
struct ocf_zoom_ease {
	double x, v;            /* the log of what is shown, its change a frame */
	double asked;           /* the log of the last frame's ASKED (camera-lens30) */
	uint64_t last_ns;
	bool on, asked_on;
	bool own, capped;       /* set by the caller: ASKED is iOS's own zoom; OCF_EASE_STEP alone (camera-lens30) */
	bool skip;              /* set by the caller: a skip of iOS's ramp spread (camera-lens40); else as it comes */
	int ramp_dir;           /* the way iOS's ramp last moved when followed (-1 out, 1 in, 0 none; camera-lens40) */
	double ramp_step;       /* its step then (the log) */
	uint64_t ramp_ns;       /* when */
	bool glide;             /* set by the caller: the hold's margin and the speed after it (camera-lens44) */
	uint64_t held_ns;       /* the last frame the floor held what is shown (camera-lens44) */
	bool end_ease;          /* set by the caller: a hold's end eased over OCF_HOLD_END_NS (camera-zoom2) */
	bool was_held;          /* the floor held the frame before (camera-zoom2) */
	uint64_t release_ns;    /* the hold's end (camera-zoom2; 0: none) */
	double release_d;       /* the log between what was shown and asked then (camera-zoom2) */
};
double ocf_zoom_ease_step(struct ocf_zoom_ease *e, double asked, double floor, uint64_t now_ns, bool *forced);
/*
 * camera-zoom2 (perf2's story D, 2026-12-13): a hold's end eased. At a zoom out in low light the phone's HAL took its
 * placed 3.12x from the telephoto to the wide on its own, and when the wide's picture came the floor let go: what was
 * shown went from 1.07 times what iOS asks to 1.00 in two frames (the screen recording's +7.3% and -7.3% at 9.6 s).
 * With E->END_EASE, where the floor stops holding what is shown above ASKED by more than 2%, that gap is closed over
 * OCF_HOLD_END_NS at an even pace on top of iOS's own step toward it (never faster than before, never wider than
 * the floor: the frames show a little tighter than iOS asks meanwhile, never black).
 */
#define OCF_HOLD_END_NS 400000000ull

/*
 * iOS's own zoom, frame by frame (2026-12-12, camera-lens24; zm140's screen recording). iOS does not jump its zoom at a
 * lens button: its stream selector is given the target at once (the lens choice is made early), but the crop the
 * preview shows ramps there over 200-500 ms (-[BWZoomCommandHandler updateZoomModelForNextFrameWithPTS:captureID:],
 * once a frame). The placement took the target as iOS's crop of every frame: a zoom out showed the new master's first
 * frames as much as 1.78 times too tight (1x -> 0.5x), 9 times (8x -> 1x), and a zoom within a lens the HAL's picture
 * at half the screen with black around it (4x -> 8x: placed for a crop of 2.10 that iOS reached 300 ms later).
 * ocf_ios_ramp keeps the zoom iOS computed for each frame time (PTS, ns) it said: ocf_ios_ramp_frame. ocf_ios_ramp_at:
 * the zoom of a frame time iOS said (within 40% of a frame); ocf_ios_ramp_ahead: how many frames past the last one iOS
 * said a frame time is (0: said, or nothing known); ocf_ios_ramp_extrapolate: the zoom N frames past the last one said,
 * at the rate of the last step and not past TARGET. ocf_shown_field: the field the screen shows (in the wide camera's)
 * of a buffer whose picture of field FIELD is placed at 1 / OUT, under iOS's crop CROP (none below 1).
 */
#define OCF_IOS_RAMP_N 96u
/* the longest run of one zoom ocf_ios_ramp_extrapolate takes for a step of iOS's crop (camera-zoom3: ig5 had 3) */
#define OCF_IOS_STAIR_MAX 4u
struct ocf_ios_ramp {
	int64_t pts_ns[OCF_IOS_RAMP_N];
	double zoom[OCF_IOS_RAMP_N];
	unsigned n, next;       /* entries kept, where the next goes */
};
void ocf_ios_ramp_frame(struct ocf_ios_ramp *r, int64_t pts_ns, double zoom);
bool ocf_ios_ramp_at(const struct ocf_ios_ramp *r, int64_t pts_ns, double *zoom);
unsigned ocf_ios_ramp_ahead(const struct ocf_ios_ramp *r, int64_t pts_ns);
double ocf_ios_ramp_extrapolate(const struct ocf_ios_ramp *r, unsigned frames, double target);
double ocf_shown_field(double field, double out, double crop);

/*
 * The crops of the frames iOS has not reached yet (2026-12-12, camera-lens25; zm141's screen recording: black around
 * the 5x's picture in 2 frames of 8x -> 1x, its width down to 78%). The placement guessed iOS's crop of the frames it
 * makes ahead of iOS from the last steps iOS said, and a zoom out's ramp speeds up (iOS's 16.0 -> 2.0 went 14.06,
 * 12.69, 8.63: placed for 6.4 where iOS cropped 4.86). But in the pipeline the Camera runs (the AndApplied call), iOS
 * crops each frame by the zoom its model computed DELAY frames before (-[BWZoomDelayBuffer
 * zoomRequestForISPAppliedZoomFactor:...]: the ISP's delay), so the crops of the next DELAY frames are already computed
 * when they are placed: MODEL, a second ring, keeps the zoom the model computed for each frame time, and
 * ocf_ios_delay_match learns DELAY from the zoom applied to a frame (the one entry of MODEL it equals, -1: none or
 * several). ocf_ios_zoom_guess: iOS's crop of the frame of PTS_NS and a lower bound of it (G->lo): said (SAID), its
 * model's of DELAY frames before (KNOWN), else the model's last carried on, and the handler's own prediction asked for
 * G->predict frames (ocf_ios_zoom_predicted with its answer: > 0 the zoom, 0 not ramping, < 0 no handler); a guess
 * (GUESS) has a lower bound for a zoom out toward TARGET: the ramp's share of the way left OCF_IOS_GUESS_SHARE a frame
 * (zm141's first steps 0.94, 0.91, 0.89; ocf_ios_zoom_floor). ocf_master_place never shows black around the picture
 * for a crop down to that bound (the shown zoom lags iOS's ramp instead).
 */
#define OCF_IOS_DELAY_MAX 8u
/* camera-lens32 (zm147): with iOS's delay, the handler's prediction kept within OCF_IOS_PREDICT_FOLLOW times the model's
 * largest last step and OCF_IOS_PREDICT_SLACK more, a frame predicted, of the model's last zoom (ocf_ios_zoom_predicted) */
#define OCF_IOS_PREDICT_SLACK 1.05
#define OCF_IOS_PREDICT_FOLLOW 2.0
/* camera-lens34 (zm150): where the HAL's picture holds this much more field than iOS's last crop shows (the lens guard's
 * wide at 2.90x under an 8x or 4x), the prediction at most one of the model's steps from its last zoom: a crop placed a
 * step too large shows a step looser, never black */
#define OCF_IOS_STRICT_ROOM 1.3 /* of the field last placed, in the wide's units */
#define OCF_IOS_GUESS_SHARE 0.92
enum ocf_ios_how { OCF_IOS_NONE, OCF_IOS_SAID, OCF_IOS_KNOWN, OCF_IOS_PREDICTED, OCF_IOS_GUESS };
struct ocf_ios_guess {
	double zoom, lo;        /* iOS's crop of the frame (its zoom; 0: nothing known), a lower bound of it */
	double rest;            /* the model's last zoom (what the frames get while it does not ramp) */
	unsigned predict;       /* frames past the model's last to ask the handler's prediction for (0: not asked) */
	bool bounded;           /* the handler's prediction kept near the model's own steps (camera-lens32) */
	double step;            /* the largest of the model's last 3 steps, |log| (camera-lens32) */
	double handler;         /* the handler's own prediction, before the bound (0: none; camera-lens33) */
	double said, said_step; /* iOS's last said crop, the largest of its last 3 steps (camera-lens36) */
	unsigned ahead;         /* the frames placed past the last said (camera-lens36) */
	bool undelayed;         /* the delay used 0: the model's zoom taken for iOS's crop (camera-lens38) */
	bool steady;            /* set by the caller: the HAL's picture the field of the frame before (camera-lens36) */
	bool strict;            /* set by the caller: the HAL's picture wider than the crop by OCF_IOS_STRICT_ROOM (camera-lens34) */
	enum ocf_ios_how how;
};
int ocf_ios_delay_match(const struct ocf_ios_ramp *model, double applied);
/*
 * iOS's delay by the way its zoom goes (camera-lens46; zm156-zm163, every boot): the delay learned in a zoom out's ramp
 * is 2 frames, in a zoom in's 0, the lines alternating at each lens button. One delay kept for both, each zoom out's
 * first 2-3 frames were placed with the zoom in's 0: for the model's own zoom, two frames ahead of iOS's crop (zm163's
 * 1x -> 0.5x placed for 1.47 where iOS cropped 1.86: the screen 1.23, 1.28, 1.37 times, then 1.15; 8x -> 0.5x for 7.62
 * where 7.03). ocf_ios_ramp_way: the way of the model's zoom at entry FOUND (ocf_ios_delay_match's): 1 out (it fell
 * there), 0 in, -1 not known. ocf_ios_delay_for: the delay for a frame, WAY[1] when iOS's TARGET is under its crop NOW
 * (a zoom out), WAY[0] when over it, else (or that way's not learned) LAST, the one learned last.
 */
int ocf_ios_ramp_way(const struct ocf_ios_ramp *model, int found);
int ocf_ios_delay_for(int last, const int way[2], double target, double now);
/*
 * iOS's delay by its zoom (camera-lens47; zm165, CMCapture 24B156): it is not one per way.
 * -[BWFigVideoCaptureDevice _updateISPZoomDelayForNondisruptiveSwitchingWithZoomingOut:] sets the delay buffer's
 * (-[BWZoomCommandHandler updateISPZoomDelay:], -[BWZoomDelayBuffer updateZoomDelay:]) from the zoom, a step at a
 * time between two delays as it passes the zoom band before a lens's switch-over: zm165's zoom outs began at 2 frames
 * and ended at 1 (1x -> 0.5x) or reached 3 (8x -> 1x), the summaries' "a zoom out's 1" after each. camera-lens46 kept
 * the last one learned for the way, the end's 1, and placed the next zoom out's first frames with it: placed for 1.79
 * where iOS cropped 2.00 (the screen 10% tighter, then back), 5.58 where 7.03 (8x -> 0.5x). (A zoom in takes the
 * model's own zoom while it is under the ISP's, -[BWZoomDelayBuffer zoomRequestForISPAppliedZoomFactor:...]: 0.)
 * ocf_ios_delay_map keeps the delay learned for each way (0 in, 1 out) and band of the model's zoom
 * (OCF_IOS_DELAY_PER_OCTAVE a doubling, from OCF_IOS_DELAY_ZOOM_MIN): _note the delay matched for a frame whose model
 * zoom is ZOOM; _at the delay for a frame whose model zoom is ZOOM, that band's, else the nearest band's learned for
 * the way, else LAST. Stored plus one (0: not learned), so a zeroed map is empty.
 */
#define OCF_IOS_DELAY_BANDS 128u
#define OCF_IOS_DELAY_PER_OCTAVE 16
#define OCF_IOS_DELAY_ZOOM_MIN 0.25
struct ocf_ios_delay_map {
	uint8_t d[2][OCF_IOS_DELAY_BANDS];
};
void ocf_ios_delay_map_note(struct ocf_ios_delay_map *m, int way, double zoom, int delay);
int ocf_ios_delay_map_at(const struct ocf_ios_delay_map *m, int way, double zoom, int last);
/* the map's learned bands of WAY as text, runs of one delay ("2.00-2.18 2, 1.19-1.41 1"; zooms of the band's
 * bounds, highest first for a zoom out, lowest first for a zoom in; "none" when it has none) */
void ocf_ios_delay_map_text(const struct ocf_ios_delay_map *m, int way, char *buf, size_t size);
/* the way of a frame's zoom: 1 when iOS's TARGET is under its crop NOW (a zoom out), 0 over it, -1 neither */
int ocf_ios_delay_way_of(double target, double now);
bool ocf_ios_ramp_back(const struct ocf_ios_ramp *r, unsigned back, double *zoom);
double ocf_ios_zoom_floor(double zoom, double target, unsigned frames);
void ocf_ios_zoom_guess(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed, int delay,
    int64_t pts_ns, double target, struct ocf_ios_guess *g);
/*
 * The master's frames iOS never got (camera-lens29, zm145): iOS's model and its crops step once a frame it gets, so a
 * frame dropped for want of a buffer is no step of its ramp. ocf_ios_zoom_guess counted the frames past the last said
 * by their time; zm145's direct 4x -> 0.5x dropped 4 (the group's one pool at its bound in the hand-over) and placed a
 * frame for 3.65 where iOS cropped 7.62 (the picture 1.52 times tighter for a frame, then 0.43 back). DROPS keeps the
 * times of the last OCF_IOS_DROPS_N dropped; ocf_ios_zoom_guess_drops takes the ones after the last said off AHEAD
 * (DROPS NULL: none, ocf_ios_zoom_guess).
 */
#define OCF_IOS_DROPS_N 16u
struct ocf_ios_drops {
	int64_t pts_ns[OCF_IOS_DROPS_N];
	unsigned next;
};
void ocf_ios_drop_note(struct ocf_ios_drops *d, int64_t pts_ns);
unsigned ocf_ios_drops_between(const struct ocf_ios_drops *d, int64_t after_ns, int64_t before_ns);
void ocf_ios_zoom_guess_drops(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed, int delay,
    int64_t pts_ns, double target, const struct ocf_ios_drops *drops, struct ocf_ios_guess *g);
/*
 * The frames given to iOS, counted (camera-lens31, zm146): every zoom out from the guarded wide at 8x or 4x began with
 * a frame placed for the model's zoom a frame too far on (8x -> 1x: placed for 7.06 where iOS cropped 9.01, the
 * picture 1.24 times tighter, then 0.64 back), the first frame of the new master 56 ms after the switch: a gap in time
 * with no frame in it, which the count by time took for a step. SENT (the same ring as the drops) keeps the times of
 * the master's frames given; ocf_ios_sent_ahead: AHEAD is 1 + those given after the last said (NEWEST_NS) and before
 * PTS_NS, when SENT reaches back to the last said (false: not, the count by time and DROPS stand).
 */
bool ocf_ios_sent_ahead(const struct ocf_ios_drops *sent, int64_t newest_ns, int64_t pts_ns, unsigned *ahead);
void ocf_ios_zoom_guess_sent(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed, int delay,
    int64_t pts_ns, double target, const struct ocf_ios_drops *sent, const struct ocf_ios_drops *drops,
    struct ocf_ios_guess *g);
/*
 * Which of iOS's per-frame zoom calls the frames have now (camera-lens50, zm169's video mode): photo mode's
 * updateZoomModelAndAppliedZoomFactorForNextFrameWithPTS:captureID:delayedISPAppliedZoomFactor: (each frame cropped by
 * its model's zoom some frames before, BWZoomDelayBuffer: "delayed") or video mode's
 * updateZoomModelForNextFrameWithPTS:captureID: alone (no applied zoom, no delay buffer: each frame's crop its model's
 * own zoom, ahead of the last said only by the handler's prediction). camera-lens33 to 49 kept "delayed" from the first
 * AndApplied call on: zm169's video switches then placed every frame for a guess from the last steps, the handler never
 * asked (31 of 31 guessed, 0 predicted; 6 placed for a crop 3-7% off iOS's, the screen +13%, -7%, -7%, +15% in a zoom
 * out). DELAYED_NS and PLAIN_NS are the last times of each call (0: none yet): delayed while a delayed call came, until
 * plain calls alone have come for OCF_IOS_DELAYED_GONE_NS.
 */
#define OCF_IOS_DELAYED_GONE_NS 200000000ull
bool ocf_ios_delayed_now(uint64_t delayed_ns, uint64_t plain_ns);
/* the same with iOS's delay by its zoom (camera-lens47): the frame's delay MAP's for the way of its zoom and its
 * model zoom (the model's carried on to the frame, ocf_ios_ramp_extrapolate), DELAY where the map has none (MAP NULL:
 * DELAY) */
void ocf_ios_zoom_guess_map(const struct ocf_ios_ramp *said, const struct ocf_ios_ramp *model, bool delayed,
    const struct ocf_ios_delay_map *map, int delay, int64_t pts_ns, double target, const struct ocf_ios_drops *sent,
    const struct ocf_ios_drops *drops, struct ocf_ios_guess *g);
void ocf_ios_zoom_predicted(struct ocf_ios_guess *g, double predicted, double target);
/*
 * The same in video mode (camera-lens51, zm170): iOS's frames there cropped by their own model zoom (not DELAYED), the
 * handler's prediction for a lens button's 2x -> 8x was 0 ("not ramping") at every frame, and each frame was placed
 * for the last said zoom, a frame behind iOS's ramp (0 predicted, 31 guessed; the movie stepped +49%, +119%, -64%).
 * VIDEO: a prediction of 0 keeps the last steps carried on (G's guess as ocf_ios_zoom_guess_map made it); otherwise
 * ocf_ios_zoom_predicted.
 */
void ocf_ios_zoom_predicted_video(struct ocf_ios_guess *g, double predicted, double target, bool video);
/* The lower bound ocf_master_place is given for G placed for Z (BASE: the lens's, Z = G->zoom / BASE): a guess's whole; a
 * known crop's only where it reaches the buffer whole (under 1), as a known crop's bound held a telephoto's frames
 * tighter for nothing (camera-lens27) */
double ocf_ios_place_lo(const struct ocf_ios_guess *g, double base, double z);
/* camera-lens44: the bound whatever the crop (the screen's crop of a zoom out is the next frame's) */
double ocf_ios_place_lo_out(const struct ocf_ios_guess *g, double base, double z);

/*
 * iOS's fudge (camera-lens48; zm166, CMCapture 24B156). BWZoomCommandHandler's model ramps an unfudged zoom (the
 * iPhone's own: the wide 2.0, the telephoto 8.0, the ultra-wide 1.0), and the crop the preview gets is its fudged one
 * (-[BWZoomCommandHandler appliedZoomFactor] = _applyFudgeToZoomFactor: of it; zoomCommandHandler:didApplyZoomFactor:
 * zoomFactorWithoutFudge:...). _applyFudgeToZoomFactor: maps a zoom inside one of its BWZoomRanges [lower, upper]
 * linearly onto [fudgedLower, fudgedUpper] and leaves any other as it is: on the S25 Ultra's lenses (the bases 1,
 * 1.7754, 7.63422) the range is [2, 8] -> [1.7754, 7.634] (the selector's 1.775 at 1x, 3.728 at 2x, 7.634 at 4x), and
 * under 2 nothing (zm167 learned [1, 2] -> [1, 1.7754] too: the fudge is continuous, and the step below is not
 * iOS's own; the table is learned, so the plug-in follows whichever it is). So the ultra-wide's crop is the model's own zoom (1.99 at a ramp's first step from 1x) while the
 * wide at 1x crops 1.7754 / 1.7754 = 1: camera-lens47 took the model's 2.00 over the wide's base, 1.127, for every wide
 * frame at 1x, and zm166's 1x -> 0.5x showed the first step of iOS's ramp 11-12% tighter (2.0 fudged 1.7754, 1.99 not:
 * the wide's picture at 1 / 1.78 of the ultra-wide's frame cropped 1.99) at every switch.
 * ocf_ios_fudge: the function as knots (X, Y) between OCF_IOS_FUDGE_LO and OCF_IOS_FUDGE_HI, linear between them; a
 * jump (a range's lower bound, closed) is two knots OCF_IOS_FUDGE_EPS apart. ocf_ios_fudge_learn: from F (iOS's
 * applyFudgeToZoomFactor:), sampled OCF_IOS_FUDGE_PER_OCTAVE a doubling, each cell that is not one line bisected to its
 * break; false (and no knots) when F gave nothing usable; N 0 when F is the identity. ocf_ios_fudge_apply: F at Z (the
 * identity with no knots; past the knots the ratio at the end). ocf_ios_fudge_min: the least of F over [A, B] (a lower
 * bound of a crop whose unfudged zoom lies there: F falls at a range's lower bound). ocf_ios_fudge_remove: an unfudged
 * zoom whose fudged one is Y, a range's first (as -[BWZoomRange removeFudgeFromZoomFactor:] in the handler's
 * removeFudgeFromZoomFactor:): the selector's 1.775 is the wide's 2.0, not 1.775 on the ultra-wide.
 */
#define OCF_IOS_FUDGE_LO 0.5
#define OCF_IOS_FUDGE_HI 32.0
#define OCF_IOS_FUDGE_PER_OCTAVE 32
#define OCF_IOS_FUDGE_KNOTS 320u
#define OCF_IOS_FUDGE_EPS 1e-7
struct ocf_ios_fudge {
	unsigned n;
	double x[OCF_IOS_FUDGE_KNOTS], y[OCF_IOS_FUDGE_KNOTS];
};
typedef double (*ocf_ios_fudge_fn)(void *ctx, double z);
bool ocf_ios_fudge_learn(struct ocf_ios_fudge *t, ocf_ios_fudge_fn f, void *ctx);
double ocf_ios_fudge_apply(const struct ocf_ios_fudge *t, double z);
double ocf_ios_fudge_min(const struct ocf_ios_fudge *t, double a, double b);
double ocf_ios_fudge_remove(const struct ocf_ios_fudge *t, double y);
/* camera-lens49 (zm167): a zoom iOS gives fudged (its model's, its prediction) in its model's units: the fudge removed with
 * T's knots (T learned), else divided by RATIO (iOS's applied over its unfudged of the last frame, camera-lens24's;
 * zm167: the fudge is not one ratio, F(Z) / Z 0.89 at 2 and 0.96 at 1.2, so a ramp's model zooms were 1.6-3% off
 * and the crops placed from them 2-4% off iOS's) */
double ocf_ios_unfudge(const struct ocf_ios_fudge *t, double fudged, double ratio);
/* the guess G (its zoom and bound in the model's unfudged units) in iOS's crop's: its zoom fudged, its bound the least
 * of the fudge between the bound and the zoom (T NULL or empty: unchanged) */
void ocf_ios_guess_fudge(const struct ocf_ios_fudge *t, struct ocf_ios_guess *g);

/*
 * ocf_master_place: the place of a master frame's picture with the ease on (OneiOSCaptureDevice.c lens_hold_k): K the
 * picture's place at the lens's own field (its field K x OF_WIDE, the wide's), Z iOS's zoom of this frame over the
 * lens's base (OWN: iOS's own zoom of the frame, which may be below 1 in a zoom in's ramp; else the stream selector's,
 * taken as at least 1), Z_LO the least crop iOS may give it (ocf_ios_zoom_guess; Z when known). What is shown follows
 * what iOS shows (the lens's field x Z) through ocf_zoom_ease_step, never wider than the picture under a crop down to
 * Z_LO (and 3% more while it is narrower, for at most OCF_HOLD_MAX_NS). Returns OUT: the picture placed
 * at 1 / OUT of the buffer (below 1: its middle), so that under iOS's crop (Z, none below 1) the screen shows *SHOWN;
 * *M what is shown over what iOS asks, *NARROW the picture narrower than that (the hold), *FORCED as the ease's.
 */
/*
 * The cut's alignment (camera-lens37): the subject steps a few percent at the cut from one of the HAL's cameras to the
 * next (parallax, the lenses side by side; zm153's wide -> telephoto). The luma of each preview frame as shown, made
 * small (ocf_luma_thumb: OCF_THUMB_W x OCF_THUMB_H, each sample its cell's mean: OCF_THUMB_ROWS rows through it, every
 * other pixel); at a cut, the shift of the new camera's picture that best matches the last frame of the one before
 * (ocf_thumb_match). camera-lens39 (zm156: 8 cuts, none matched, "difference" 0.46-1.32): the two thumbnails are
 * smoothed ([1 2 1] across and down), brought to the narrower of their two fields (FIELDS: the new picture's zoom over
 * the old's, as placed; zm156's cuts from the wide's picture held whole to the ultra-wide's were 0.56-0.88: the
 * wider one's middle made the whole size), and compared by their correlation (each picture's brightness and contrast
 * taken off) over +-OCF_ALIGN_SEARCH_X of the width (the lenses' side, zm156's close subjects 6-11%) and
 * +-OCF_ALIGN_SEARCH_Y of the height, refined to a tenth of a sample by a parabola. False, no shift (FOUND->why): the
 * fields more than OCF_ALIGN_FIELDS_MAX apart, a flat picture (a spread below OCF_ALIGN_FLAT levels), the best at the
 * search's edge, a correlation below OCF_ALIGN_NCC, or not clearly better than no shift (1 - best above 0.8 of 1 -
 * unshifted). FOUND->dx, dy: the window's shift, fractions of the new picture's width and height (positive: the
 * window moved right and down); ncc and unshifted the best correlation and the one with no shift. ocf_align_window
 * shifts a window by them inside the frame: into its spare field, else the window made smaller about its middle (at
 * most OCF_ALIGN_ZOOM_MAX) to make room; never past the frame's edge (never black).
 */
#define OCF_THUMB_W 96
#define OCF_THUMB_H 72
#define OCF_THUMB_ROWS 4
#define OCF_ALIGN_SEARCH_X 0.12
#define OCF_ALIGN_SEARCH_Y 0.08
#define OCF_ALIGN_NCC 0.5
#define OCF_ALIGN_FLAT 2.0
#define OCF_ALIGN_FIELDS_MAX 2.0
#define OCF_ALIGN_ZOOM_MAX 1.12
#define OCF_ALIGN_NS 300000000ull
/*
 * camera-lens43 (zm158's 0.5x -> 1x: a 1.18 step at the cut, where iOS's zoom moved 1.03): ocf_thumb_match_scaled with
 * SCALED searches the new picture's scale too, OCF_ALIGN_SCALES steps of OCF_ALIGN_SCALE_STEP about 1 (0.8-1.2):
 * every scale and every other shift on every other sample, then the best scale and its neighbours at each sample about
 * the best shift, the scale refined by a parabola. FOUND->scale: the new picture's subject over the old's (above 1:
 * larger); the best at the edge of the scales (0.8 or 1.2) is no match. ocf_scale_window makes a window SCALE times
 * larger about its middle (the new picture shown at the old's scale), as far as the frame has room on each side (never
 * black).
 * ocf_dissolve blends OLD over DST, ALPHA_Q8 / 256 of it, row by row: the cut's cross-dissolve, the last frame of the
 * camera before the cut over the new one's first, OCF_DISSOLVE_ALPHA of it at the cut eased (smoothstep) to none over
 * OCF_DISSOLVE_NS (ocf_dissolve_alpha: x256; 0 past it): six frames at 30 a second, none of them a step of the whole.
 * camera-lens44 (zm160's 1x -> 0.5x, frames 163-174: the old frame a box with dark edges and its pole and box doubled
 * over the new): ocf_dissolve_feather blends only the old frame's picture (COLS x ROWS pixels of UNIT bytes), its
 * ALPHA eased from none at each side in SIDES (OCF_SIDE_*) to the whole over FEATHER pixels: no edge of the old
 * picture, nor the black placed around it, laid over the new one.
 */
/*
 * camera-lens45 (zm162's 1x -> 0.5x, the recording's frames 177-185: the pillow's edge, the keyboard and the laptop's
 * edge doubled 3-4% of the width while the screen zoomed out 5-8% a frame after the cut): camera-lens44 laid the kept
 * frame at the new frame's field over the first one's, about the buffer's middle; the new frames' content moves about
 * the window's middle, shifted by the cut's match, the window's scale bounded by the frame's room, the shift by the
 * window's (ocf_scale_window, ocf_align_window). ocf_dissolve_place maps the kept frame through the windows themselves:
 * WIN0 and PIC0 the first new frame's (its window in the HAL's frame, its picture's place in the buffer: x, y, w, h),
 * where the kept frame shows what it shows; WIN and PIC this frame's. A point of the kept buffer at K is shown at
 * A K + B; KEEP (the kept frame's picture) brought there, within the buffer: DST (even), and SRC the kept frame's
 * window that fills it. False: nothing of it on this frame. OCF_DISSOLVE_FAST: a frame whose content's scale moved
 * more than this from the frame before counts its time twice (a dissolve over a fast zoom ends in about 100 ms).
 */
#define OCF_DISSOLVE_FAST 1.03
bool ocf_dissolve_place(const double win0[4], const double pic0[4], const double win[4], const double pic[4],
    const uint32_t keep[4], uint32_t width, uint32_t height, uint32_t dst[4], double src[4]);
#define OCF_SIDE_LEFT 1u
#define OCF_SIDE_RIGHT 2u
#define OCF_SIDE_TOP 4u
#define OCF_SIDE_BOTTOM 8u
#define OCF_ALIGN_SCALES 17
#define OCF_ALIGN_SCALE_STEP 0.025
#define OCF_DISSOLVE_NS 180000000ull
#define OCF_DISSOLVE_ALPHA 0.7
struct ocf_thumb_found {
	double dx, dy;          /* the window's shift, fractions of the new picture */
	double ncc, unshifted;  /* the best correlation, the one with no shift */
	const char *why;        /* no match: why (NULL: matched) */
	double scale;           /* the new picture's subject over the old's (1 without the scale's search) */
};
void ocf_luma_thumb(const uint8_t *y, size_t stride, uint32_t width, uint32_t height, uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H]);
bool ocf_thumb_match(const uint8_t *before, const uint8_t *now, double fields, struct ocf_thumb_found *found);
bool ocf_thumb_match_scaled(const uint8_t *before, const uint8_t *now, double fields, bool scaled,
    struct ocf_thumb_found *found);
/*
 * camera-zoom5 (the owner's rule: no single-threaded per-frame work on the frame path): ocf_thumb_match_scaled_apply is
 * ocf_thumb_match_scaled with each scale of its search a job of APPLY (count, context, work(context, index): the
 * scaler's helpers, oneios_camera_scale_pool_apply, the caller taking jobs too; NULL: one after another), the same
 * result. ocf_luma_thumb_apply (8-bit) and ocf_luma_thumb16_apply (16-bit samples) make the thumbnail in
 * OCF_THUMB_BANDS bands of its rows the same way. The cut's match (cut_align_frame, each master preview frame's
 * thumbnail) runs the same way.
 */
typedef void (*ocf_apply_fn)(size_t count, void *context, void (*work)(void *context, size_t index));
#define OCF_THUMB_BANDS 8u
bool ocf_thumb_match_scaled_apply(const uint8_t *before, const uint8_t *now, double fields, bool scaled,
    struct ocf_thumb_found *found, ocf_apply_fn apply);
void ocf_luma_thumb_apply(const uint8_t *y, size_t stride, uint32_t width, uint32_t height,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H], ocf_apply_fn apply);
void ocf_luma_thumb16_apply(const uint8_t *y, size_t stride, uint32_t width, uint32_t height,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H], ocf_apply_fn apply);
void ocf_scale_window(uint32_t frame_w, uint32_t frame_h, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h,
    double scale);
/*
 * ocf_own_check (2026-12-13, camera-zoom4; all1's story 2): a frame's own zoom checked against its picture while the
 * HAL's zoom moves. In all1 the HAL ramped its own zoom on the wide (1.00 -> 2.96x, then its cut to the 3x camera);
 * its results said 1.37, 1.40, 1.52, 1.56 on four frames in a row, and the screen showed one frame 7.0% larger than
 * the one before and the next 7.9% smaller: one frame's picture was not at the zoom its result said (the placement
 * follows the result, ocf_zoom_field). Each such frame's picture, made small (ocf_luma_thumb), is matched against the
 * frame before's at the two frames' zooms (ocf_thumb_match_scaled, FIELDS the said zoom over the last frame's as its
 * picture showed it): a residual scale past OCF_OWN_CHECK_MIN (and within OCF_OWN_CHECK_MAX) at a correlation of at
 * least OCF_OWN_CHECK_NCC is the picture's own, and the frame is placed at its zoom times that scale: the frame shown
 * as the ones around it, not a step the next frame undoes. One frame only: the next is checked against this one's
 * zoom as found (a result that keeps lagging is found again each frame; the frame after a fixed one is always
 * checked).
 * ocf_own_check_wanted: whether the frame's picture is wanted at all: the HAL's zoom moving (the said zoom not the
 * one asked, or changed since the frame before, or the frame before fixed), the same camera as the frame before. A
 * settled zoom makes no thumbnail; a frame not wanted is given as NULL to ocf_own_check_frame, which then forgets the
 * frame before (the first frame of a move is the reference, not checked). ocf_own_check_frame returns the factor for
 * the frame's zoom (1: as said); C->found the last match, C->checked and C->fixed_frames its counts. camera-zoom5: the
 * match's scales run as jobs of C->apply (the scaler's helpers), the thumbnail by ocf_luma_thumb_apply.
 */
#define OCF_OWN_CHECK_MIN 0.025
#define OCF_OWN_CHECK_MAX 0.15
#define OCF_OWN_CHECK_NCC 0.85
/* camera-zoom6: the master's frames after a cut between the HAL's cameras checked against the one before as shown
 * (ocf_own_check with EVERY set, on the preview the hub made): blob0's three stories and trap2's first showed the
 * second frame of the new camera 7.3-8.5% larger than the frames around it, the cut's own match (first frame) clean */
#define OCF_CUT_FOLLOW_FRAMES 8u
struct ocf_own_check {
	uint8_t last[OCF_THUMB_W * OCF_THUMB_H];
	double last_said, last_zoom;    /* the frame before's said zoom, and its zoom as its picture showed it */
	uint32_t last_camera;
	bool have, fixed;
	struct ocf_thumb_found found;   /* the last match */
	uint32_t checked, fixed_frames;
	ocf_apply_fn apply;              /* set by the caller: the match's jobs (camera-zoom5; NULL: one after another) */
	bool every;                     /* camera-zoom6: every frame given checked (the frames after a cut; a moving frame whose
	                                 * result says the zoom of the one before), not only one whose said zoom changed: an
	                                 * unchecked frame off its zoom is the next one's reference, which it then misplaces */
};
bool ocf_own_check_wanted(const struct ocf_own_check *c, double said, double asked, uint32_t camera);
double ocf_own_check_frame(struct ocf_own_check *c, const uint8_t *thumb, double said, uint32_t camera);
void ocf_dissolve(uint8_t *dst, size_t dst_stride, const uint8_t *old, size_t old_stride, uint32_t row_bytes,
    uint32_t rows, unsigned alpha_q8);
unsigned ocf_dissolve_alpha(uint64_t since_ns);
void ocf_dissolve_feather(uint8_t *dst, size_t dst_stride, const uint8_t *old, size_t old_stride, uint32_t cols,
    uint32_t rows, unsigned unit, uint32_t feather, unsigned sides, unsigned alpha_q8);
void ocf_align_window(uint32_t frame_w, uint32_t frame_h, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h, double dx,
    double dy);
/*
 * camera-lens55 (zm172's video 0.5x -> 1x: the cut a hard step, its frames neither matched nor dissolved): video mode's
 * preview is 10-bit (x420: each sample 16 bits, little-endian, its ten bits at the top), where the match and the
 * dissolve read and laid only 8-bit previews. ocf_luma_thumb16 is ocf_luma_thumb of a 16-bit plane (its high bytes);
 * ocf_high_bytes keeps a 16-bit row's high bytes (the kept frame stays 8-bit, NV12's layout: the same buffers);
 * ocf_dissolve_feather16 lays such an 8-bit kept picture over a 16-bit one (DST's samples 16-bit, OLD's 8-bit, UNIT
 * samples a pixel, the feather and ALPHA as ocf_dissolve_feather), the result's low six bits zero.
 */
/*
 * camera-lens56 (zm174: the movie's 0.5x -> 1x ramp stepped +3.7% then +12.5% a frame, the step following each
 * frame's time: 20 ms, then 40): the frames' times as iOS gets them (their PTS) were when the guest's driver read them,
 * 24-46 ms apart, where the sensor's own are 33.3 ms. iOS's zoom model advances by the PTS
 * (updateZoomModelForNextFrameWithPTS:), so a frame read late took a double step of the ramp (and the movie's frames
 * are as uneven). ocf_sensor_pts_lag paces them by the sensor: SENSOR_NS the sensor's time of the frame, ARRIVAL_NS when
 * it was read (any clock, one fixed offset from the sensor's); the frame's time made LAG ns earlier than its arrival,
 * LAG = (ARRIVAL - SENSOR) - LO, LO the least of that offset (rising OCF_PTS_DRIFT_NS a frame, to follow the clocks'
 * drift): the sensor's pace, at the earliest arrival. A new start (none before, the sensor's time back or OCF_PTS_GAP_NS
 * on, a lag past OCF_PTS_LAG_MAX_NS): LO from this frame, LAG 0, P->resets counted. 0: no sensor time.
 */
#define OCF_PTS_DRIFT_NS 20000ull
#define OCF_PTS_GAP_NS 500000000ull
#define OCF_PTS_LAG_MAX_NS 150000000ull
struct ocf_sensor_pts {
	uint64_t last_sensor_ns;
	int64_t lo_ns;
	unsigned resets;
	uint64_t lag_max_ns;    /* the largest lag given since the last look (the caller's to clear) */
};
uint64_t ocf_sensor_pts_lag(struct ocf_sensor_pts *p, uint64_t sensor_ns, uint64_t arrival_ns);
/*
 * camera-lens57 (zm175: one step of -6.4% at every 0.5x -> 1x, at the master's change to the wide): the HAL's
 * ultra-wide gives 0.60x of the wide at most, the iPhone's ultra-wide is 0.563x (1 / 1.7754), and a frame at the HAL's
 * lower limit is placed as the lens's whole field (ocf_zoom_field's TARGET: no black at 0.5x). iOS's crop of 1.7754 at
 * 1x then showed it as 1.065x of the wide, and the wide's first frames, at the true 1.00x, were 6.4% wider.
 * ocf_limit_place gives K (ocf_lens_place's: the HAL picture's field over the lens's, OF_WIDE the lens's in the
 * wide's) for a picture whose own field OWN is narrower than K x OF_WIDE by R = OWN / (K OF_WIDE): K x R^F,
 * F = log Z / log Z_END from 0 at iOS's crop Z of 1 to the whole at Z_END (the crop where the next lens takes over,
 * 1.7754 for the ultra-wide). What is shown is OWN x Z / R^F: the whole picture at 0.5x as before, the true field at
 * the hand-over, every step of iOS's ramp the same 11% smaller (log), never black (R^F <= Z while R <= Z_END). R up
 * to OCF_LIMIT_RATIO_MAX (else K as it was).
 */
#define OCF_LIMIT_RATIO_MAX 1.2
double ocf_limit_place(double k, double of_wide, double own, double z, double z_end);
void ocf_luma_thumb16(const uint8_t *y, size_t stride, uint32_t width, uint32_t height,
    uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H]);
void ocf_high_bytes(uint8_t *dst, const uint8_t *src16, uint32_t samples);
void ocf_dissolve_feather16(uint8_t *dst, size_t dst_stride, const uint8_t *old, size_t old_stride, uint32_t cols,
    uint32_t rows, unsigned unit, uint32_t feather, unsigned sides, unsigned alpha_q8);

struct ocf_master_place {
	struct ocf_zoom_ease ease;
	uint64_t narrow_ns;
	bool no_cover_in;       /* camera-lens34's: a zoom in eased 9% a frame however far behind iOS (zm151's 0.18) */
	bool glide;             /* set by the caller: camera-lens44's glide (OCF_GLIDE_HOLD_NS) */
	bool glide_next;        /* set by the caller: gliding frames placed for the next crop (camera-lens44/45) */
	bool glide_far;         /* set by the caller: a glide from any distance to the edge (camera-lens47) */
	double target;          /* set by the caller: iOS's target zoom over the lens's base, as Z (0: not known) */
	double z_next;          /* set by the caller: iOS's crop of the frame after this one, as Z (0: not known) */
	uint64_t glide_ns;      /* the glide's first frame (0: none) */
	uint64_t glided_ns;     /* its cut (0: none) */
	double glide_field;     /* the HAL's picture's field then */
	uint64_t glide_hold_ns; /* its time to the cut, learned (0: OCF_GLIDE_HOLD_NS) */
	unsigned glides;        /* the cuts it learned from */
	double glide_pace;      /* with glide_far: the log shown a ns, even from the glide's start to the edge */
	bool no_back;           /* set by the caller: what iOS asks never against the way to its target (camera-lens48) */
	bool glide_send;        /* set by the caller: the glide timed from the zoom's send (camera-lens49) */
	uint64_t send_ns;       /* set by the caller: when the zoom that takes the HAL to another camera was sent (0: none) */
	uint64_t glide_cut_ns;  /* the HAL's time from that send to the cut, learned (0: OCF_GLIDE_CUT_NS) */
	unsigned glide_cuts;    /* the cuts it learned from */
	uint64_t glide_end_ns;  /* with glide_send: when this glide's cut is due (0: timed from its start) */
};
/*
 * camera-lens48 (zm166): with iOS's fudge (ocf_ios_fudge) iOS itself asks a step the other way at the fudge's jump: a
 * 1x -> 0.5x's first step from the model's 2.00 (fudged 1.7754, the wide's 1x) to 1.99 (not fudged) is 12% tighter on
 * the ultra-wide, and a 0.5x -> 1x overshoots (the model's 1.99 is 1.12 of the wide, its 2.0 1.00). With P->no_back
 * and P->target, ASKED lies between what was shown and iOS's target: what is shown moves toward the target only,
 * never back nor past it (the screen stands, the picture placed for iOS's crop); zooming out from the field's whole
 * picture, the hold's overscan no tighter than shown.
 */
/* camera-lens35 (zm151): a zoom in of iOS's own (its ramp from the ultra wide to the telephoto) shown at least this
 * much of the field asked where the HAL's picture covers it: never a box shown far wider than iOS asks */
#define OCF_COVER_IN 0.95
double ocf_master_place(struct ocf_master_place *p, double k, double of_wide, double z, double z_lo, bool own,
    uint64_t now_ns, double *m, double *shown, bool *narrow, bool *forced);

/*
 * The brightness and colour of the new camera's first frames eased in (zm120, zm121: the wide starts 1.3-1.9 stops dark
 * after the telephoto, AE searching for a second; the blue gain steps 2.65 to 1.88 at the ultra-wide). ocf_picture_means:
 * the mean Y, Cb and Cr of the middle FRAC of an NV12 picture, one sample in 16 each way. ocf_blend_start at the first
 * frame of another camera, with the means of the last frame shown before it; ocf_blend_step gives each frame's gain
 * (x4096, on Y and on the chroma about its neutral) and chroma offsets (8-bit steps) that bring its means to the old
 * ones at first and to its own after OCF_BLEND_NS: false when there is nothing to do.
 */
#define OCF_BLEND_NS 700000000ull
#define OCF_BLEND_GAIN_MAX 4.0
#define OCF_BLEND_CHROMA_MAX 24
/*
 * camera-lens43 (zm158, the owner: "a bit of a sudden jump" at the cut between two physical lenses): with B->spread the
 * luma's spread too (SY: of the means of 2x2 pixels at the same points, the sensors' noise halved): the new frames' Y
 * made BLACK + DY + (Y - BLACK) x GAIN, GAIN the old spread over the new (within OCF_BLEND_SPREAD_MAX either way; the
 * mean's ratio where either spread is under OCF_BLEND_SPREAD_MIN levels) and DY what then brings the mean to the old's
 * (at most OCF_BLEND_Y_MAX steps), eased to nothing over B->ns (OCF_BLEND_NS when 0).
 */
#define OCF_BLEND_SPREAD_MAX 2.0
#define OCF_BLEND_SPREAD_MIN 2.0
#define OCF_BLEND_Y_MAX 64
#define OCF_BLEND_SPREAD_NS 500000000ull
struct ocf_means {
	double y, cb, cr;
	double sy;              /* the luma's spread (camera-lens43; 0: not measured) */
};
struct ocf_blend {
	bool on;
	uint64_t from_ns;
	struct ocf_means ref;
	bool spread;            /* set by the caller: the mean and the spread matched (camera-lens43) */
	uint64_t ns;            /* set by the caller: the ease's length (0: OCF_BLEND_NS) */
	double black;           /* set by the caller: the luma's black (16 video range, else 0) */
};
struct ocf_tone {
	uint32_t gain_q12;
	int dcb, dcr;
	int dy;                 /* the luma's offset, 8-bit steps (camera-lens43) */
};
void ocf_picture_means(const uint8_t *picture, size_t stride, uint32_t width, uint32_t height, double frac, struct ocf_means *m);
void ocf_blend_start(struct ocf_blend *b, const struct ocf_means *ref, uint64_t now_ns);
bool ocf_blend_step(struct ocf_blend *b, const struct ocf_means *cur, uint64_t now_ns, struct ocf_tone *t);

enum ocf_member_do { OCF_MEMBER_NONE, OCF_MEMBER_GIVE, OCF_MEMBER_SHARE };
#define OCF_SHARE_EVERY 5u
enum ocf_member_do ocf_member_do(bool primary, bool off, unsigned every, uint64_t tick, bool share);

/*
 * A multi-camera session's stream of the camera the phone does not run ("A multi-camera session", README; tg1
 * 2026-12-12). The phone runs one camera at a time, and an AVCaptureMultiCamSession starts a stream of the back and
 * one of the front in one graph: the second Start took the camera and the first stream gave no frame, its outputs'
 * part of the configuration never became live, and -[AVCaptureSession startRunning] waited 9 s ("Timed out waiting for
 * session to start"; Telegram's video message recorded nothing). Such a stream goes on as a dark one: black frames to
 * its streaming outputs, at the running camera's frame times.
 * ocf_dark_keeps: whether a member of the hub is wanted by a graph now, so that another camera's Start is a
 * multi-camera session's and the one that loses the camera goes on dark: it was not given back (a flip's old stream
 * is given back first, and a stopped one is no member).
 * ocf_dark_takes: which camera keeps the phone's one camera in such a session: the front (the picture Telegram's
 * video message shows and records first), whatever the order of the graph's Starts. True: the Start of a stream
 * (NEW_FRONT: of the front camera) takes the camera from the running one (RUNNING_FRONT), whose streams go dark;
 * false: the running camera stays and the starting stream is the dark one.
 * ocf_dark_due: whether the hub's frame TICK gives a dark stream that was GIVEN frames so far one: each of the first
 * OCF_DARK_FIRST (a node that holds frames, a stabilizer, passes the configuration on with them), then one in EVERY
 * (0 or 1: each; the black picture's own work in the graph is all waste).
 * OCF_DARK_PROMOTE_NS: a dark stream still wanted this long after the hub ended (the other camera's streams were
 * stopped or given back for good) gets the camera; not at once: a graph stops its streams one after another.
 */
#define OCF_DARK_FIRST 4u
#define OCF_DARK_EVERY 15u
#define OCF_DARK_PROMOTE_NS 300000000ull
bool ocf_dark_keeps(bool on, bool given_back);
bool ocf_dark_takes(bool new_front, bool running_front);
bool ocf_dark_due(uint64_t given, uint64_t tick, unsigned every);
/*
 * Two cameras at once (README "Two cameras at once", 2026-12-12): where the host runs a second camera beside the
 * hub's (boot argument oneios-camera-second=1, the Galaxy S25 Ultra's row: its HAL lists the front with the back
 * logical camera as a concurrent pair), a multi-camera session's two cameras both give real frames. The hub's camera
 * is the back one (its lenses, zoom, photographs and torch as with one camera); the front is the second camera, its
 * frames read by the same hub and given to its streams as they come.
 * ocf_second_how: what a Start of a stream does while the hub runs another camera for a stream its graph streams
 * (WANTED): OCF_SECOND_JOIN, a front stream beside the hub's back camera: it is the second camera's; OCF_SECOND_SWAP,
 * a back stream while the hub runs the front: the hub takes the back camera and the front's streams become the second
 * camera's; OCF_SECOND_NO: one camera, the other's streams dark (ocf_dark_*; ON false: no second camera on this
 * phone; DEAD: it failed in this session).
 * ocf_second_late: whether the second camera gave no frame for too long at NOW: none OCF_SECOND_FIRST_NS after it was
 * asked (ASKED_NS; the helper's start and the HAL's open took 0.7 s in tg2), or none OCF_SECOND_STALL_NS after its
 * last (LAST_NS, 0: none yet). The session then goes on with one camera and dark streams, as before.
 */
#define OCF_SECOND_FIRST_NS 2500000000ull
#define OCF_SECOND_STALL_NS 2000000000ull
enum ocf_second_how { OCF_SECOND_NO = 0, OCF_SECOND_JOIN = 1, OCF_SECOND_SWAP = 2 };
enum ocf_second_how ocf_second_how(bool on, bool dead, bool wanted, bool new_front, bool hub_wide, bool hub_front);
bool ocf_second_late(uint64_t asked_ns, uint64_t last_ns, uint64_t now_ns);


/*
 * The frames of one photograph as iOS asks them in StillImageCaptureNow (README "The photograph's bracket", 2026-12-10).
 * A Photonic engine capture carries PreBracketFrameCaptureParams (one frame before the bracket) and
 * UnifiedBracketedCaptureParams (the bracket: one dictionary a frame, Smart HDR's EV0, EV- and so on); each frame may
 * say DeliverOnStreamingOutputs (it comes on the preview's outputs, not the StillImage one). CMCapture finds each frame
 * by its metadata: -[BWStillImageCaptureStreamSettings captureFrameInfoForFrame:] takes a frame with PreBracketingFrame
 * as number 0 and any other by BracketedCaptureSequenceNumber, and -[BWFigVideoCaptureDevice
 * _ubStillImageCaptureSettingsWithSettings:...] numbers the pre-bracket frame 0 and the bracket from 1. Zm34 gave one
 * untagged frame (read as number 0) and the UB processor waited for the rest: "did not complete in 3.00 seconds",
 * -16800, no photograph. A request with neither key is one frame, untagged (sequence -1), as before.
 */
#define OCF_STILL_FRAMES_MAX 16u
struct ocf_still_frame {
	int32_t sequence;     /* BracketedCaptureSequenceNumber; -1: none */
	bool pre_bracket;     /* PreBracketingFrame */
	bool on_streaming;    /* on the streaming outputs (DeliverOnStreamingOutputs), not StillImage */
	int32_t exposure;     /* the frame's ExposureType (UB), -1: none or not a number */
	int32_t bias_milli;   /* its exposure bias in milli-EV: CMCapture's MainExposureBias, or ours (ocf_still_evm); 0: EV0 */
};
unsigned ocf_still_plan(bool pre, bool pre_on_streaming, unsigned n_bracket, const bool *bracket_on_streaming,
    const int32_t *bracket_exposure, const int32_t *bracket_bias, struct ocf_still_frame *out, unsigned max);

/*
 * Smart HDR's EV- frame (README "The photograph's EV- frame", 2026-12-10, zm57). NRFV4 takes a bracket frame as its EVM
 * (EV-) frame when the frame's metadata says RequestedExposureBias < 0 (-[NRFProcessorV4 _loadFrameMetadata:]), and
 * UB fusion needs one (-[UBProcessorV4 _setupFusionConfig]: "EVM frame is missing", then
 * "_fusionConf.ltcFrameIndex >= 0" at UBProcessorV4.m:3767 and -12780: no photograph). CMCapture planned the bracket
 * all EV0 (exposure types 0,0,0,0: its HDR-scene decision comes from statistics our frames do not carry), so the
 * plug-in makes one frame of a bracket of at least two the EV- one when CMCapture asked none: the last frame on the
 * StillImage output (not one shown in the preview). Returns its index in PLAN, -1 when none is made (one there
 * already, a bracket too short, or BIAS_MILLI not negative).
 */
#define OCF_EVM_BIAS_DEFAULT (-2000)
#define OCF_EVM_WAIT_FRAMES  45u
/* frames asked at the bias: the kernel gives a reader the newest frame, so one biased frame alone may be passed over */
#define OCF_EVM_FRAMES       3u
int ocf_still_evm(struct ocf_still_frame *plan, unsigned n, int32_t bias_milli);

/*
 * Whether the frame at the head of the StillImage queue (SLOT_BIAS, milli-EV) takes a frame the host exposed at
 * FRAME_BIAS (the NCFRAME1 header's margin; 0: the AE's own), WAITED frames after it became the head: an EV0 slot takes
 * only an unbiased frame, a biased slot only a frame biased the same way, until MAX frames passed (then any, said as
 * not confirmed: a host that cannot bias, or a frame lost).
 */
enum ocf_still_take { OCF_STILL_TAKE, OCF_STILL_WAIT, OCF_STILL_TAKE_UNCONFIRMED };
enum ocf_still_take ocf_still_take(int32_t slot_bias, int32_t frame_bias, unsigned waited, unsigned max);

/*
 * The neutral local tone mapping of a photograph's frame (README "The photograph's EV- frame"): NRFV4 reads the frame's
 * LTM curves from its metadata (_getLTMCurvesFromMetadataWithKeys: LTMLookUpTables, GlobalLTMLookUpTable and
 * GlobalToneCurveLookUpTable all present, else -12784; AverageLTM, 65 numbers, sets averageLTMCurveValid, which
 * _estimateLTMSoftGainFromFrameProperties asserts at NRFMetadataV4.m:1027).
 * NRFV4's LTM kernel (ToneMappingStage's "LTM", read in its AIR, README "The photograph's tone") squares the fused
 * frame's RGB (inputIsLinear 0: a gamma of 2 taken off), looks the linear luminance l up in the darkest frame's LTM
 * tables (the 3D "ltc" texture, sampled at (entries - 1) l), scales the RGB by ltc(l) / l, then by
 * gtcRatio(ltc) / max(ltc, 1/255) (the darkest frame's GlobalLTMLookUpTable, NRF scales it to end at 65535), then looks
 * each channel up in gtcFinal (the EV0 frame's GlobalToneCurveLookUpTable). gtcFinal is applied: performLTM's outputMode
 * is 0 in the photograph (it writes textures 9 and 2; "LTMOutputMode_FinalLuma 1" in NRF's log is the plist's choice,
 * not the mode), and LTMParams byte 128 (outputMode == 1, "skip gtcFinal") is 0. So a neutral grey Y comes out
 * gtcFinal(gtcRatio(ltc(Y^2))).
 * ocf_ltm_neutral: a version 4 FigCaptureLTMLookUpTables blob (the version CMCapture's simu_ltmLUTsFromMetadata and
 * NRFV4 both read): u16 version 4, lutsCountX, lutsCountY, lutsBytesPerRow, lutsBytesPerColumn, top, bottom, left,
 * right padding, tileWidth, tileHeight, curve entries; then countY rows of countX curves of OCF_LTM_CURVE_ENTRIES u16
 * values (65535 = 1.0), each the square root, 65535 sqrt(e / 32): with identity global curves the inverse of the
 * kernel's square (the rollback oneios-camera-photo-tone=0; NRF's soft LTM replaces these curves anyway then). The tiles
 * cover WIDTH x HEIGHT. Returns the bytes written, 0 when CAP is too small.
 * ocf_tone_curve_neutral: a global curve (GlobalLTMLookUpTable, GlobalToneCurveLookUpTable): u16 count 257, then 257
 * u16 values, the last 65535 (NRF normalizes by it), the identity. ocf_average_ltm_neutral: AverageLTM's 65 values,
 * i/64 x 65535 (only the noise model's soft gain, against GlobalLTMLookUpTable at 0.18, and the soft LTM read it).
 */
#define OCF_LTM_CURVE_ENTRIES 33u
#define OCF_LTM_GRID_X 16u
#define OCF_LTM_GRID_Y 12u
#define OCF_LTM_HEADER 24u
#define OCF_LTM_BYTES (OCF_LTM_HEADER + OCF_LTM_GRID_X * OCF_LTM_GRID_Y * OCF_LTM_CURVE_ENTRIES * 2u)
#define OCF_LTM_GAIN_ENTRIES 65u
#define OCF_LTM_GAIN_BYTES (OCF_LTM_HEADER + OCF_LTM_GRID_X * OCF_LTM_GRID_Y * OCF_LTM_GAIN_ENTRIES * 2u)
#define OCF_TONE_CURVE_POINTS 257u
#define OCF_TONE_CURVE_BYTES (2u + 2u * OCF_TONE_CURVE_POINTS)
#define OCF_AVERAGE_LTM_POINTS 65u
size_t ocf_ltm_neutral(uint8_t *out, size_t cap, uint32_t width, uint32_t height);
size_t ocf_tone_curve_neutral(uint8_t *out, size_t cap);
void ocf_average_ltm_neutral(float out[OCF_AVERAGE_LTM_POINTS]);

/*
 * The photograph's tone (2026-12-11, zm88: neutral but darker than its preview; README "The photograph's tone"). In
 * NRF's input colour space 2 the fused frame sits at the EV- frame's level (zm88: the LTM's input luma 0.157, the EV-
 * frame's pyramid 0.155, the EV0 frames' 0.267), and the darkest frame's LTM tables are what brings it back up, as an
 * iPhone's ISP tables do. With Smart HDR's soft LTM off (SoftLTM isHazeCorrectionEnabled: NO, OneiOSInference.c) NRF
 * keeps our curves, and they are:
 *  - ocf_ltm_gain: the LTM tables in the linear domain, OCF_LTM_GAIN_ENTRIES (65) a curve, value e = 65535 S(GAIN e / 64):
 *    the gain up to the knee (OCF_TONE_KNEE, linear), then a shoulder that reaches 1.0 at l = 1, so the EV- frame's
 *    highlights are kept; GAIN 1 is the identity (an EV0 frame's tables). 65 entries, not 33: -[ToneMappingCurves
 *    setToneCurvesWithLTC:GTC:...] binds a 33-entry table as the fixed 33 x 8 x 6 texture its
 *    updateToneCurveAllocationsWithLTC: makes (an iPhone ISP's 8 x 6 tiles) and fills it with our 33 x 16 x 12, outside
 *    that texture (zm89: the ltc texture 33x8 all zero, the photograph black); 65 or 129 entries get a texture of the
 *    blob's own tiles (entries x countX x countY), as the soft LTM's 65 x 16 x 12 (zm77-zm88). OCF_LTM_GAIN_BYTES, 24984,
 *    within NRF's 0x1b018;
 *  - ocf_global_ltm_toe (GlobalLTMLookUpTable, gtcRatio): the identity but its first two entries, 512 and 257 (1/255).
 *    The kernel divides by max(v, 1/255): with the identity a linear v below 1/255 would be squared once more (Y 0.04 to
 *    0.026); entry 1 makes the ratio 1 at 1/256, and entry 0 a ratio above 1 below it, which undoes most of
 *    gtcFinal's linear first step (16 x below 1/256, Y 0.0625): Y 0.032 to 0.0625 within -11 % and +8 % (tests);
 *  - ocf_tone_curve_sqrt (GlobalToneCurveLookUpTable, gtcFinal): 65535 sqrt(i / 256), the gamma 2 back on, per channel
 *    and with 257 entries (the square root in the 33-entry LTM tables lost the shadows: entry 1 is 0.177).
 * A neutral grey Y then comes out sqrt(S(GAIN Y^2)), sqrt(GAIN) Y below the knee (Y about 0.5 / sqrt(GAIN) in the EV-
 * frame). ocf_tone_shoulder is S. ocf_evm_tone_gain is GAIN for the EV- frame: (EV0_Y / EVM_Y)^2 of the two frames' mean
 * Y (0 to 255), which puts the fused mid-tones at the EV0 frames' (the preview's) level, kept within 1 and the bias's
 * 2^-BIAS (an EV- frame not darker than the EV0 ones, a frame the host could not bias, gets 1); without usable means
 * (either below 4) 2^(-BIAS / 1.2), the bias through a gamma of 2.4 (a guess from zm88's 68 / 39 at -2 EV). *MEASURED
 * says which. 1 for BIAS 0 or above. Below the kernel's floor (l 2^-10, Y 0.031) every pixel is scaled alike, so the
 * output goes as Y^2 there whatever the tables (the kernel expects a linear frame).
 */
#define OCF_TONE_KNEE 0.25
double ocf_tone_shoulder(double x, double gain);
double ocf_evm_tone_gain(unsigned ev0_y, unsigned evm_y, int32_t bias_milli, bool *measured);
/*
 * The EV- frame's level (camera-lens50, zm168-zm169: every photograph failed, -12780 from BWPhotonicEngineNode). NRF's
 * fusion (-[FusionRemixStage selectNRFFusionReferenceFrame:...]) gives up the photograph (err -73367, its line 1924)
 * when its flicker check finds more than 8% of the rows of the EV- frame unlike the EV0 ones at the brightness their
 * metadata say (_getRelativeBrightness: the exposure time x gain ratio, its square root for a gamma-2 frame: 2 at
 * -2 EV) and its grey ghost check scores at its cutoff. The HAL's EV- frame is darker than that: its tone curve is not
 * a gamma of 2 (EV0 / EV- mean Y 2.16-2.31 in the photographs that were kept, zm162 and zm164; 2.32-2.45 in the ones
 * lost, zm168 and zm169, a brighter scene). ocf_evm_level is the luma gain (above black, the chroma about its middle the
 * same: OneiOSCamera.h struct oneios_camera_tone) that puts the EV- frame's mean Y at the EV0 one's over 2^(-BIAS /
 * 2000): (EV0_Y / EVM_Y) / 2^(-BIAS / 2000), within 1/2 and 2; 1 for BIAS 0 or above and without usable means (either
 * below 4). ocf_evm_tone_gain of the levelled mean is then the bias's own 2^-BIAS.
 */
double ocf_evm_level(unsigned ev0_y, unsigned evm_y, int32_t bias_milli);
/* The EV- frame's mean Y once levelled by GAIN (ocf_evm_level), rounded, at most 255. */
unsigned ocf_evm_levelled_y(unsigned evm_y, double gain);

size_t ocf_ltm_gain(uint8_t *out, size_t cap, uint32_t width, uint32_t height, double gain);
size_t ocf_global_ltm_toe(uint8_t *out, size_t cap);
size_t ocf_tone_curve_sqrt(uint8_t *out, size_t cap);

/*
 * A picture's means (2026-12-11; zm78: which stage darkens the photograph; zm77 to zm79: its lamps are green, R and B
 * equal and G twice them, where the preview's are white): an NV12 picture (full range, Y rows then interleaved CbCr rows
 * of half height, STRIDE bytes a row in both) sampled at every 2nd pixel of every 4th row, as the camera helper's
 * "as the HAL gave it" line samples the HAL's picture of the same still. MEAN gets Y, Cb, Cr (0 to 255), then the
 * count of bright samples (Y at least OCF_MEAN_BRIGHT_Y: the lamps) and their Cb and Cr (0 when none). False when the
 * picture is empty or too small for its size.
 */
#define OCF_MEANS 6
#define OCF_MEAN_BRIGHT_Y 64u
bool ocf_nv12_mean(const uint8_t *picture, size_t bytes, uint32_t width, uint32_t height, uint32_t stride,
    unsigned mean[OCF_MEANS]);

/*
 * The gains of a photograph's frame (zm65, README "The photograph's soft LTM gains"): -[LTMExtractMetadataV2
 * extractFrom:toDriverInput:ltmGeometry:] (CameraColorProcessing, the soft LTM of Smart HDR) requires ispDGain (int),
 * LuxLevel, AGC (u16), ExposureTime, sensorDGain (u16) and ExposureBias in each frame's metadata; the gains are 8.8
 * fixed point (it scales ispDGain by 1/256). The HAL's picture is gained already: ispDGain and sensorDGain are 1.0
 * (OCF_GAIN_UNITY); AGC is the frame's analog gain from the NCFRAME1 header's gain (ISO x 256 / 100, 256 when not
 * known), kept within 1.0 .. 255.99 (a u16).
 */
#define OCF_GAIN_UNITY 256u
unsigned ocf_agc(uint32_t header_gain);

/*
 * The photograph's global colour matrix (zm68: LTMExtractMetadataV2.mm:1050 then :353 "Missing or incorrect global
 * CCM"): +[LTMExtractMetadataV2 extractCCMFromMetadata:toDriverInput:] reads ColorCorrectionMatrix as data of
 * exactly 36 bytes, 9 float32 in row order, and keeps each x 4096 as an int16 (so within -8 .. 8). The HAL's YUV
 * picture is colour corrected already: the identity. Writes OCF_CCM_BYTES, returns them (0 when CAP is too small).
 */
#define OCF_CCM_FLOATS 9u
#define OCF_CCM_BYTES (OCF_CCM_FLOATS * 4u)
size_t ocf_ccm_identity(uint8_t *out, size_t cap);

/*
 * The black level a frame's metadata says (kFigCaptureStreamMetadata_BlackLevel, an NSNumber; 2026-12-11, zm82-zm84:
 * the photograph green in the mid-tones). -[UBProcessorV4 initFrameProperties:cameraInfo:metadata:pixelBuffer:] makes
 * a YUV frame's inputColorSpace 2 when its metadata has ToneCurve, ColorCorrectionMatrix and BlackLevel, with the
 * transfer function of the ToneCurve number (1: power 2) and _colorspace_setDefaultCscMatrix(BlackLevel), a full range
 * BT.601 matrix whose luma starts at BlackLevel / 65535 and whose chroma is centred at 0.5; without BlackLevel,
 * ToneCurve 1 gives inputColorSpace 1. NRF's pyramid of a 10-bit frame ('xf20', a 576 or 588 luma texture) is made by
 * kernelRec709Downsample{Y,CbCr}, whose chroma is signed (0 is neutral), but in inputColorSpace 0 and 1 the rest of
 * NRF takes the pyramid's chroma as biased (0.5 neutral): -[FusionRemixStage correctGTC:] subtracts 0.5 from levels
 * 1 and up (zm84: neutral chroma 0.006 0.001 came out 0.217 0.165, the luma 0.429 -> 0.514), the fusion's uniform
 * chroma bias is 0.5 unless inputColorSpace is 2, and runGrayGhostDetection's hasChromaBias is inputColorSpace != 2.
 * The fused coarse chroma was -0.208 -0.254 (zm82), the photograph green. So a full range YCbCr frame says BlackLevel 0
 * and NRF takes its frames the way it takes a 10-bit ISP's: inputColorSpace 2, signed pyramid chroma, no correctGTC.
 * Returns the black level for pixel format PF in 16-bit units: 0 for the full range YCbCr formats ('420f', '422f',
 * '444f', 'xf20', 'xf22', 'xf44'), -1 (say none) for the others: a video range frame's black (16 of 255) would need its
 * white and chroma scaled too, which the matrix does not do, so those keep inputColorSpace 1.
 */
int ocf_black_level(uint32_t pf);

/*
 * A frame's exposure as EXIF and the gain map's tone mapping read it (2026-12-11, docs/camera-pipeline.md 3.3, 3.5).
 * ocf_iso: the frame's ISO from the NCFRAME1 header's gain (ISO x 256 / 100), rounded; 0 for no gain. OCF_ISO_BASE:
 * the ISO of gain 1.0 in that convention (kFigCaptureStreamMetadata_ISOBase: ISO = ISOBase x AGC / 256).
 * ocf_brightness_value: kFigCaptureStreamMetadata_BrightnessValue, the APEX brightness Bv = Av + Tv - Sv =
 * log2(N^2) + log2(1 / t) - log2(ISO / 3.125) of an exposure of EXPOSURE_S seconds at HEADER_GAIN and f/F_NUMBER
 * (-[BWFlexGTCNode renderSampleBuffer:forInput:] requires it, BWFlexGTCNode.m:196, read as a float; EXIF copies it).
 * Within OCF_BV_MIN .. OCF_BV_MAX; OCF_BV_OF_LUX_400 when the exposure is not known (no time, gain or f-number): the
 * Bv of a scene of 400 lux (EV100 = log2(lux / 2.5), Bv = EV100 - 5), the LuxLevel the frames say.
 * ocf_lux_of_bv: the illuminance a Bv means (2.5 x 2^(Bv + 5) lux), for the line that compares it with LuxLevel.
 * ocf_focal_35mm: kFigCaptureStreamMetadata_FocalLenIn35mmFilm of a lens of EQUIV35_MM (rounded; 0: none).
 * OCF_AWB_GAIN_UNITY: a white balance gain of 1.0 (AWBRGain ... AWBComboBGain, a u16): NRFV4's _getExposureParameters
 * takes 4096.0 for each one missing; the HAL's YUV is white balanced already, so every gain is 1.0.
 * OCF_METERING_PATTERN: EXIF MeteringMode 5 (pattern), as an iPhone says; CMCapture writes 1 (average) without the key.
 */
#define OCF_ISO_BASE 100u
#define OCF_AWB_GAIN_UNITY 4096u
#define OCF_METERING_PATTERN 5
#define OCF_BV_MIN (-20.0)
#define OCF_BV_MAX 20.0
#define OCF_BV_OF_LUX_400 2.3219280948873622
unsigned ocf_iso(uint32_t header_gain);
double ocf_brightness_value(double exposure_s, uint32_t header_gain, double f_number);
double ocf_lux_of_bv(double bv);
unsigned ocf_focal_35mm(double equiv35_mm);

/*
 * The frame's capture result from the host (2026-12-11, struct oneios_camera_meta: the HAL's per-frame values, after
 * ONEIOS_CAMERA_META) as the frame metadata uses it (ocf_frame_exposure):
 *  - iso: the picture's ISO, the sensor's sensitivity x the ISP's post-raw boost / 100 (ISOSpeedRating; 0: not known);
 *  - exposure_s, f_number, focal_mm: the frame's own (0: not known); the frame's focal length and f-number are the
 *    lens's only when ocf_focal_matches (a logical back camera gives one result for whichever lens it uses);
 *  - the flags, from Android's states: AEStable when the AE converged, locked, needs the flash, or is off (inactive: a
 *    set exposure, not searching); AELocked when locked; AFStable when passive focused or focused and locked, or
 *    inactive (a fixed-focus lens, or AF off); AFLocked when focused and locked; AWBStable when converged, locked or
 *    inactive; AWBLocked when locked. A state not given keeps the earlier constants (stable YES, locked NO).
 *  - ae_limits (AELimitsReached): the AE needs the flash, or the sensitivity is at the camera's highest with the
 *    exposure at the frame's whole duration (within 5%): no more light to take at this rate. Computed always; the
 *    frames send it only with oneios-camera-frame-ae-limits=1, since YES enters the scene flags (low light: auto flash,
 *    capture type 2; Night mode, type 11), which this port does not serve.
 * ocf_ae_state_name, ocf_af_state_name, ocf_awb_state_name: the states as the plug-in's line names them.
 * ocf_frame_exposure_line: the line "the host's exposure: ISO 125 (sensitivity 100 x boost 125%), 16.7 ms, f/1.7,
 * 6.3 mm, AE converged, AF passive focused, AWB converged, gains R 2.01 G 1.00 B 1.62, CCT none" (the values not given
 * say "not given"); returns its length (as snprintf).
 * ocf_exposure_states: the three states and which were given, one word, to say the line again on a change.
 */
struct oneios_camera_meta;
struct ocf_frame_exposure {
	bool known;                     /* any value given */
	unsigned iso, sensitivity, boost;
	double exposure_s, frame_s, f_number, focal_mm;
	bool ae_stable, ae_locked, ae_limits, af_stable, af_locked, awb_stable, awb_locked;
};
#define OCF_FOCAL_MATCH 0.15
void ocf_frame_exposure(const struct oneios_camera_meta *m, struct ocf_frame_exposure *out);
bool ocf_focal_matches(double frame_mm, double lens_mm);
double ocf_brightness_value_iso(double exposure_s, double iso, double f_number);
const char *ocf_ae_state_name(unsigned state);
const char *ocf_af_state_name(unsigned state);
const char *ocf_awb_state_name(unsigned state);
int ocf_frame_exposure_line(char *out, size_t cap, const struct oneios_camera_meta *m);
uint32_t ocf_exposure_states(const struct oneios_camera_meta *m);

/*
 * The still lane (2026-12-10, a photograph beside the preview, README "The photograph from a still stream"): whether
 * the hub asks a still stream of STILL_W x STILL_H beside a preview of PREVIEW_W x PREVIEW_H (both sizes even, 16 up,
 * within OC_MAX_WIDTH x OC_MAX_HEIGHT, and the still larger than the preview: else the preview is the photograph's
 * size and the stream alone does). OCF_STILL_LANE_WAIT: the stream's frames a still asked may take before the
 * photograph is taken the old way (the stream switched to its size), about 3 s at 30 fps.
 */
#define OCF_STILL_LANE_WAIT 90u
#define OCF_STILL_LANE_MAX_W 4096u      /* OC_MAX_WIDTH */
#define OCF_STILL_LANE_MAX_H 3072u      /* OC_MAX_HEIGHT */
bool ocf_still_lane_on(uint32_t still_w, uint32_t still_h, uint32_t preview_w, uint32_t preview_h);

/*
 * The still lane's slots (2026-12-11, zm80-zm81: each still held the hub 1.2-2.4 s while it was scaled into a fresh
 * 35 MiB buffer, the preview fell to 14.9 fps and the Live Photo's movie got 4 frames, -11800). The hub copies each
 * still into a slot of its own (the reader's buffer is the next read's) and a still queue gives it to the members
 * while the hub goes on reading. The slots are made once a session (ready), each of `bytes`; busy: a bit a slot.
 * ocf_still_slot_take: a free slot's index, OCF_STILL_SLOT_BUSY (all in use: ask the next still later) or
 * OCF_STILL_SLOT_NONE (none made, or the still larger than a slot: the hub gives it itself, as before).
 * ocf_still_slot_can_ask: false only while every slot made is in use (the next still would have nowhere to go).
 */
#define OCF_STILL_SLOTS_MAX 4u
enum { OCF_STILL_SLOT_BUSY = -1, OCF_STILL_SLOT_NONE = -2 };
struct ocf_still_slots {
	unsigned n, busy;
	size_t bytes;
	bool ready;
};
int ocf_still_slot_take(struct ocf_still_slots *r, size_t bytes);
void ocf_still_slot_give_back(struct ocf_still_slots *r, int slot);
bool ocf_still_slot_can_ask(const struct ocf_still_slots *r);
/* The still lane's next still of a stream: the slot after the stills already handed to the still queue (inflight) and
 * not given yet. False when every still wanted is in flight. */
bool ocf_still_lane_next(unsigned wanted, unsigned inflight, unsigned head, unsigned *slot);
/* Band I of BANDS of [0, BYTES): [*from, *to), its edges multiples of ALIGN (the last band ends at BYTES; an empty
 * band past the end is [BYTES, BYTES)). */
void ocf_band(size_t bytes, size_t align, unsigned bands, unsigned i, size_t *from, size_t *to);

/*
 * The photograph's buffers made before the shutter (2026-12-11, zm86-zm90; README "The photograph's buffers made before
 * the shutter"). Each of the bracket's 4 StillImage buffers (4032x3024 'xf20', 35 MiB) was made when its still was
 * asked, 300-2200 ms each, so the first still came late and the Live Photo's valve refused it or its movie was short.
 * The StillImage configuration (no pool of the graph's) arrives at the shutter, but CMCapture's StillImage pool record
 * (its size and pixel format) and the output's handler and enabled flag are there when the graph starts. So
 * OCF_STILL_EARLY_AFTER hub frames after the start the plug-in makes a pool of its own of that size and format with
 * OCF_STILL_EARLY_BUFFERS buffers made, wired and touched on a utility queue, and own_pool takes it at the shutter when it
 * would make the same pool.
 * ocf_still_early_want: CMCapture enabled the StillImage output and gave it a handler, its pool record names a size
 * (even, 16 to 16384) and a pixel format the plug-in fills (PF nonzero), and the output has no pool of ours yet.
 * ocf_still_early_fits: the pool made ahead (EW x EH, EPF) is the one own_pool would make now (W x H, PF).
 */
#define OCF_STILL_EARLY_AFTER 45u       /* the hub's frames first (the still slots are made at 30) */
#define OCF_STILL_EARLY_BUFFERS 4u      /* the bracket's frames on StillImage (pool_caps caps the graph's to 4) */
bool ocf_still_early_want(bool enabled, bool handler, uint32_t w, uint32_t h, uint32_t pf, bool have_pool);
bool ocf_still_early_fits(uint32_t ew, uint32_t eh, uint32_t epf, uint32_t w, uint32_t h, uint32_t pf);

/*
 * Buffers made ahead only while the guest has the memory (2026-12-11, zm92, zm94; README "Lens switches"). The
 * photograph's 4 buffers made before the shutter (139.6 MiB wired) took 10.9 s in zm92 (the guest's free memory 78 MiB
 * before: 224001 pages compressed meanwhile) and 16.7 s in zm94 (free 598 MiB before, 49 after: 275173 compressed), in
 * the preview's first seconds. A buffer is made ahead only when the guest's free memory (host_statistics64) is at least
 * its bytes and OCF_MAKE_HEADROOM, twice the pageout's free target (8000 pages, 125 MiB); the rest are made when used,
 * as before. ocf_pixel_bytes: a W x H buffer's bytes in PF (two bytes a sample for the 10-bit 'x' formats, 4:2:0 or
 * 4:2:2 by the last letter), an estimate made before the buffer is (the pool's alignment adds a little).
 */
#define OCF_MAKE_HEADROOM (256ull << 20)
uint64_t ocf_pixel_bytes(uint32_t w, uint32_t h, uint32_t pf);
bool ocf_make_room(uint64_t free_bytes, uint64_t buffer_bytes);

/*
 * ocf_still_early_count (zm112): the photograph's buffers a pool made before the shutter holds after a job that finds
 * HAVE made and the guest's FREE memory at its start: HAVE and as many more of BUFFER bytes as FREE holds above
 * OCF_MAKE_HEADROOM, at most OCF_STILL_EARLY_BUFFERS. Decided once a job, so the still processing setup's memory taken
 * meanwhile does not stop it (zm112: 2 of 4 with 1200 MiB free at the start).
 */
unsigned ocf_still_early_count(unsigned have, uint64_t free_bytes, uint64_t buffer_bytes);

/*
 * ocf_top_up_count (zm120): the buffers a pool left short holds after a top-up's look. The free memory alone never
 * brought the rest: host_statistics64's free count (the free and the speculative pages) was 324 MiB at the camera's start
 * (1 of 4 made), then 282, 198, 182 and 139 MiB in the 50 s to the first shutter, never a buffer above
 * OCF_MAKE_HEADROOM (291 MiB), with 1721-1989 MiB file-backed beside it and the compressor still (2 MiB in that minute).
 * The photograph made 3 of its 4 buffers at the shutter, beside the still processing's own memory (wired 2076 -> 2629
 * MiB in 2.3 s): 140, 601 and 821 ms a buffer with 3273, 42903 and 64975 pages compressed meanwhile, stills 3 and 4
 * waited 310 and 834 ms for theirs, the displayed preview stood for 1565 ms and 53 frames were dropped. So:
 * ocf_still_early_count's buffers when the free memory holds them; else one more when the compressor took fewer than
 * OCF_TOP_UP_QUIET_PAGES pages since the look a second before (no pressure now), the free count is at least
 * OCF_TOP_UP_FREE, and the free and the file-backed memory (dropped, not compressed, when its pages are taken) hold the
 * buffer and OCF_TOP_UP_FILE_HEADROOM. One a look: the pageout follows, and the first page it compresses stops the next.
 */
#define OCF_TOP_UP_FREE (96ull << 20)
#define OCF_TOP_UP_FILE_HEADROOM (768ull << 20)
#define OCF_TOP_UP_QUIET_PAGES 256u
unsigned ocf_top_up_count(unsigned have, uint64_t free_bytes, uint64_t file_bytes, uint64_t compressed_pages,
    uint64_t buffer_bytes);

/*
 * The lenses' preview buffers warmed ahead (2026-12-11, zm66; README "Lens switches"). At zm66's tap on 4 the telephoto's
 * PrimaryScaler pool was filled for the first time: 9 new graph buffers, each faulted in and wired on the hub (the
 * window's 1.45 ms touch and 0.52 ms wiring a frame: about 60 ms a buffer), a frame handed out in up to 112.9 ms, 397
 * page faults a frame. ocf_lens_warm_count: the buffers of a lens's pool of MINIMUM buffers (CMCapture's
 * MinimumBufferCount) warmed ahead, at most OCF_LENS_WARM_MAX and OCF_LENS_WARM_BYTES of them (a 2304x1650 '420f'
 * pool's 6, 5 of a video graph's 2152x1540 'x420'), and no more than the guest's free memory leaves OCF_MAKE_HEADROOM
 * after them (FREE 0: not known, none).
 */
#define OCF_LENS_WARM_MAX 8u
#define OCF_LENS_WARM_BYTES (48ull << 20)
#define OCF_LENS_WARM_AFTER 150u        /* the hub's frames first: after the still slots (30) and the photograph's (45) */
#define OCF_LENS_WARM_EVERY 30u         /* then looked at once a second (a new graph's pools) */
unsigned ocf_lens_warm_count(unsigned minimum, uint64_t free_bytes, uint64_t buffer_bytes);

/*
 * The Live Photo reserve only for a graph whose staging node compresses (2026-12-11, zm90, zm91): the reserve waited for
 * a JPEG since the hub started, so the video graph that follows a photo graph on the same hub got one too (zm91
 * 11:23:15: two of 4 x 2152x1540 'x420', 77 MiB wired, for a graph with no Live Photo). An output's reserve is asked once
 * OCF_LIVE_JPEGS JPEGs were made since its configuration (BASE: the count then; a JPEG of the graph before, still in
 * its encode at the switch, is not enough).
 */
#define OCF_LIVE_JPEGS 8u
bool ocf_jpeg_since(uint64_t total, uint64_t base);

/*
 * When an output asks its Live Photo reserve (2026-12-11, zm112): the group's photo graph (SHARE_PHOTO: the output fills
 * the group's one preview pool and the group streams two lenses, the photo mode's StreamingOutputsEnabled) asks it at
 * the camera's start, while the guest's memory is free; another output when JPEGS (ocf_jpeg_since). Never while a lens
 * switch is open (SWITCHING, ocf_switch_open): zm112's first JPEGs came 33 s after the start, in the first tele
 * switch's window, and its 4 buffers were made and wired there (235 frames dropped, 15 MiB free at the lowest).
 */
#define OCF_RESERVE_SWITCH_MAX_NS 20000000000ull        /* a switch window that never closed no longer holds it */
bool ocf_reserve_ask_now(bool jpegs, bool share_photo, bool switching);
/* Whether a switch window opened at OPEN_NS (0: none) is still open at NOW (at most OCF_RESERVE_SWITCH_MAX_NS). */
bool ocf_switch_open(uint64_t open_ns, uint64_t now);
/* Whether a maker-queue job waits on: a switch is begun (SWITCHING) or its window OPEN, and the job has waited
 * WAITED_NS, under OCF_RESERVE_SWITCH_MAX_NS (zm116: the reserve's job ran 9 s into the first telephoto switch). */
bool ocf_maker_wait(bool switching, bool open, uint64_t waited_ns);

/*
 * Whether a 10 s window of the hub is a stall worth naming this process's threads for (2026-12-11, zm114: from 2.9 s
 * into the first telephoto switch every frame of both streaming outputs was dropped for want of a buffer, 590-602 a
 * 10 s, to the session's end, one thread of cameracaptured spinning, and no line said which): DROPPED output frames for
 * want of a buffer in a window of FRAMES frames read, at least OCF_STALL_FRAMES of them, and as many dropped as read
 * (half of two streaming outputs' frames, all of one's). zm115's windows of 322 of 285 and 444 of 278 count too (the
 * guest had 1 MiB free), its 174 of 277 does not.
 */
#define OCF_STALL_FRAMES 100
bool ocf_stall_report(uint64_t frames, uint64_t dropped);

/*
 * A lens switch measured on the hub (2026-12-11; README "Lens switches"), a lasting tool: from the moment the group's
 * master changes until the preview is steady: when the first frame was given (the new master's first frame), the worst
 * hand-out time, the longest gap between two frames handed out (the preview's own frame interval: a dropped or late
 * frame shows as a gap of two frame times), the frames handed out in more than a frame's time (OCF_SWITCH_SLOW_NS),
 * with a frame dropped for want of a buffer or after a gap over OCF_SWITCH_GAP_NS, the new graph buffers, and from when
 * on every frame was in time (steady_ns, from the switch). zm95-zm97's window of 60 frames ended while frames were still
 * late ("steady from 2342 ms" was the window's own end, and the 10 s line after it counted 222 drops), so the window now
 * runs until OCF_SWITCH_STEADY frames in a row are in time (steady true) or OCF_SWITCH_MAX frames (10 s at 30 fps; steady
 * false: "not steady"). ocf_switch_frame: one frame handed out from GIVEN_FROM to NOW with DROPS frames dropped and FRESH
 * new graph buffers in it; true when the window is complete (then said once and begun again only at the next switch).
 */
#define OCF_SWITCH_STEADY 30u
#define OCF_SWITCH_MAX 300u
#define OCF_SWITCH_SLOW_NS 33333333ull
#define OCF_SWITCH_GAP_NS 50000000ull
/*
 * The late frames of the window, the first OCF_SWITCH_LATE (zm106, 2026-12-11: the ultra-wide's switch was steady only
 * from 3397 ms with 11 late frames, its longest gap 75.6 ms against the sensor's 33.3, and the line could not say when):
 * each one's time from the switch, its hand-out and the gap before it, in ms (and the sensor's own interval, which
 * hub_switch_note adds). Said as `late at T ms (gap G, hand-out H, sensor S, D dropped)`.
 */
#define OCF_SWITCH_LATE 12u
struct ocf_switch_late {
	uint32_t at_ms;
	uint16_t gap_ms, took_ms, sensor_ms, drops;
};
struct ocf_switch {
	uint64_t at_ns, first_ns, steady_ns, max_ns, last_ns, gap_max_ns;
	uint32_t frames, slow, drops, fresh, run;
	bool steady;
	struct ocf_switch_late late[OCF_SWITCH_LATE];
	unsigned n_late;
};
void ocf_switch_begin(struct ocf_switch *w, uint64_t at_ns);
bool ocf_switch_frame(struct ocf_switch *w, uint64_t given_from, uint64_t now, uint32_t drops, uint32_t fresh);

/*
 * The optical centre's offset a lens answers (OpticalCenter, zm98 2026-12-11), in the active format's sensor pixels
 * (AW x AH) for one pixel of the physical sensor (PW x PH, SensorDimensions): the same physical offset for every lens, so
 * BWMultiStreamCameraSourceNode's wider and narrower offsets are not zero (its :15030/:15031 asserts) and their
 * difference is. A size of 0 gives an offset of 1 pixel.
 */
void ocf_optical_centre_offset(int aw, int ah, int pw, int ph, double *dx, double *dy);

/*
 * The group's one preview pool's bound (zm98, 2026-12-11): a graph pool's bound PER for each of the LENSES it serves, at
 * least for each of the POOLS merged into it, at least PER, and at most PER for STREAMING lenses (0: no cap). zm98
 * summed it by graph pool, and the wide and the ultra-wide have one: three lenses had 18. zm104 (camera-lens5): three
 * lenses at 9 and then 11 a pool made 27 and 33 buffers, while CMCapture streams at most two lenses of the group at once
 * (the master and one secondary with StreamingOutputsEnabled; the third gets one frame in 15 and nothing on its
 * streaming outputs), so the third lens's share was never in use and cost its surfaces and their converted images.
 */
unsigned ocf_share_bound(unsigned per, unsigned lenses, unsigned pools, unsigned streaming);

/*
 * The cover of the HAL's sensor change (2026-12-11, zm106; README "Lens switches"). The S25 Ultra's HAL changes its
 * physical camera inside the session when the zoom it is sent passes a camera's (0.6x, 1x, 3x, 5x of the wide), and its
 * stream then has no frame for 107-152 ms (zm106: the sensor's own interval 133.3, 152.4 and 107.2 ms at the wide and
 * tele switches): the preview froze 3-4 frames and jumped. While such a change may be under way (OCF_COVER_ARM_NS after
 * a zoom that passes a camera, or a master change), the hub keeps a copy of the last frame; when no frame came 2 1/3
 * frame times after the last one (ocf_cover_due), it hands that copy out again with the next frame time, at most
 * OCF_COVER_MAX in a row, so the preview keeps its cadence and iOS's zoom goes on over the last picture (iOS crops each
 * frame at its zoom of the moment) until the new camera's first frame.
 * ocf_cover_class: which camera the HAL takes at a zoom of MILLI x1000 of the wide (0 the ultra-wide, 1 the wide, 2 the
 * 3x, 3 the 5x); ocf_cover_crosses: a zoom FROM -> TO changes it (FROM 0: none sent yet, not a change).
 */
#define OCF_COVER_MAX 8u
#define OCF_COVER_ARM_NS 1500000000ull
unsigned ocf_cover_class(uint32_t milli);
bool ocf_cover_crosses(uint32_t from, uint32_t to);
/*
 * Whether iOS's zoom goes to the HAL whole, placed (camera-zoom1, 2026-12-13; perf1's Instagram story, zoomed by a held
 * finger around 3x): the master's FULL zoom (of the wide) against the next camera's NEXT (3 from the wide, 5 from the
 * telephoto), PLACING the state now, CHANGED_NS when it last changed (0: never), at NOW. Placed from NEXT on; back to the
 * lens's own field only below NEXT x OCF_PLACE_DOWN, and neither change within OCF_PLACE_DWELL_NS of the last (a finger
 * that wiggles across 3x flips it at most twice a second, each flip moving the HAL's zoom across its own lens change).
 * Both states frame the same picture (placed: the HAL zooms, iOS's crop of the placed buffer; not: the lens's own field,
 * iOS crops), so holding one longer costs no framing.
 */
#define OCF_PLACE_DOWN 0.92
#define OCF_PLACE_DWELL_NS 500000000ull
bool ocf_place_decide(bool placing, double full, double next, uint64_t changed_ns, uint64_t now);
/* The frame time at FPS (30 when not known or out of range), in ns. */
uint64_t ocf_cover_interval_ns(uint32_t fps);
/* When the N+1st copy is due, the last real frame read at LAST_NS: (N + 2) frame times and a third after it (78 ms at 30
 * fps, then one a frame time). zm110 (camera-lens8) handed the first at 1 1/3 (44 ms): its three covered gaps were the
 * hub's own reads 60-65 ms apart with the sensor's interval 23-33 ms, so the real frame came 16-21 ms after the copy
 * with the copy's own time (ocp_next_pts then gave it one tick more): the same picture twice and the real one late by
 * the copy's scaling. The HAL's change has no frame for 107-152 ms of the sensor's own time (zm106), longer than the
 * guest's jitter (gaps of 50-99 ms with the sensor at 33-66 ms in zm110's late-frames lines), so the first copy waits
 * past that. */
uint64_t ocf_cover_due(uint64_t last_ns, unsigned n, uint64_t interval_ns);
/* The copies whose time has passed when the hub comes for one at NOW that was due at DUE: the whole frame times it is
 * late. They are not handed out (2026-12-12, zm130: after a hand-out of 145 ms the three copies due meanwhile went out
 * 4, 0 and 0 ms apart, each dropped for want of a buffer, the pool at its bound); the copy handed out is the one whose
 * time it is, with its own frame time. */
unsigned ocf_cover_late(uint64_t due_ns, uint64_t now_ns, uint64_t interval_ns);

/* The most lenses of a group CMCapture streams at once (the master and one secondary with streaming outputs). */
#define OCF_SHARE_STREAMING 2u

/*
 * The lenses of a group CMCapture streams now (zm110, 2026-12-11): of its LENSES, those whose StreamingOutputsEnabled is
 * not 0 (OFF of them are), at least 1 and at most OCF_SHARE_STREAMING; 0 LENSES (no group configuration seen) gives
 * OCF_SHARE_STREAMING. Photo mode streams the master and one secondary (2); video mode the master alone (zm110's video
 * graph: "one frame in 10 (a secondary), none on its streaming outputs" for both others), where the two-lens share of 22
 * 2152x1540 'x420' buffers (9.7 MiB each, and a converted image each in the Metal runtime once textured) had half of it
 * for a lens that got no frame: the graph held all 22 behind its own lag and still dropped 25-234 frames a 10 s.
 * Since camera-lens15 OFF counts photo mode's secondary too (ocf_secondary_off): 1 in both modes.
 */
unsigned ocf_share_streaming(unsigned lenses, unsigned off);

/*
 * Whether a member of a group is given no frames on its streaming outputs (2026-12-11, docs/camera-redesign.md B1):
 * CONFIG_OFF, CMCapture's own StreamingOutputsEnabled 0; or a SECONDARY (named in the primary's secondary
 * configuration) that is a LENS cut from the one host stream every lens of the group is fed by, while MASTER_ONLY
 * (the default; oneios-camera-secondaries=config turns it off): its picture is the master's, cropped, so photo mode's
 * secondary with StreamingOutputsEnabled 1 cost a second scaling of every frame and 9 more preview buffers. The
 * primary and a camera that is no lens (the front, a camera with its own host stream) stream as configured.
 */
bool ocf_secondary_off(bool config_off, bool secondary, bool lens, bool master_only);

/*
 * Fills LEN bytes at DST with the UNIT-byte PATTERN repeated (UNIT 1, 2 or 4; DST need not be aligned): eight bytes at
 * a time, for the black outside a placed picture (zm99: the 10-bit video buffers' two-byte black was copied a sample at
 * a time, 9.3 ms of a frame's scaling for a secondary placed at 1/4.30).
 */
void ocf_fill_pattern(uint8_t *dst, size_t len, const uint8_t *pattern, unsigned unit);

/*
 * The photograph's pool of a lens (2026-12-11, zm95). CMCapture makes one StillImage pool for a group, named for its
 * first port ("Back_StillImage_BufferPool", 4032x3024 'xf20', or 3352x1886 for 16:9), so the Back Telephoto Camera's
 * photograph found no record of its own; the plug-in took the format's HighQualitySensorWidth/Height in the preview's
 * '420f', NRF registered the 8-bit frames whole (RegWarpPP.m:901, as zm56 on the main lens: it downsamples only the
 * 10-bit ones) and the photograph failed -17401, -12780. ocf_still_pick: the lens's own record (OWN), else a record of
 * another lens of the same facing (SIBLING, ocf_still_sibling_port), else the format's size (FORMAT); the pixel format
 * the record's when it names one the plug-in fills, else OCF_STILL_PF_DEFAULT ('xf20'). A record or size of 0 is none.
 */
#define OCF_STILL_PF_DEFAULT 0x78663230u        /* 'xf20' */
struct ocf_still_rec {
	uint32_t w, h, pf;
};
enum ocf_still_from { OCF_STILL_NONE, OCF_STILL_OWN, OCF_STILL_SIBLING, OCF_STILL_FORMAT };
enum ocf_still_from ocf_still_pick(const struct ocf_still_rec *own, const struct ocf_still_rec *sibling, uint32_t format_w,
    uint32_t format_h, struct ocf_still_rec *out);
/* The I-th port (from 0) whose StillImage pool record serves PORT (a port type without "PortType": "BackTelephoto")
 * when it has none: the same facing's, the group's first port first; never PORT itself; NULL past the last. */
const char *ocf_still_sibling_port(const char *port, unsigned i);

/*
 * One preview pool for a group's lenses (2026-12-11, zm95): the PrimaryScaler outputs of the Back, Ultra Wide and
 * Telephoto cameras are all 2304x1650 '420f' with the same bound, so the hub fills each from one of them and a switch
 * makes, wires and touches no buffer. ocf_pool_shareable: the same size, pixel format and bound, none of them 0.
 */
bool ocf_pool_shareable(uint32_t w1, uint32_t h1, uint32_t pf1, unsigned bound1, uint32_t w2, uint32_t h2, uint32_t pf2,
    unsigned bound2);

/*
 * A synchronized group's stream ZoomFactor (2026-12-12, camera-lens51v, zm170: "the 1x looks very zoomed in" in video
 * mode). In video mode CMCapture 24B156 sets the group's primary stream's ZoomFactor, frame by frame, to its "ISP
 * zoom" (-[BWMultiStreamCameraSourceNode _serviceZoomForPTS:synchronizedStreamsCaptureID:], then
 * -[BWFigVideoCaptureDevice _setNewISPZoomFactorOnStream]): the handler's zoom, in the group's units (the ultra-wide's
 * field 1, the wide's 1x 1.7754 here), over 1 + the overscan it keeps for itself, never under 1 (ocf_ios_isp_zoom;
 * photo mode sets 1). zm169 and zm170: 1.54 at the wide's 1x (1.7754 / 1.153), 1.52-1.53 in a ramp's first frames,
 * 2.30 on the way to 8x. It reads what the ISP did from each frame's metadata ZoomFactor times the stream's base zoom
 * (_ispAppliedZoomFactorFromSampleBufferMetadataDictionary:...), and without one takes the frame for the lens's own
 * field and crops all of its zoom itself. The plug-in sent the number to the HAL as a crop of the wide: video's 1x was
 * the wide at 1.54x (the movie's 1080 across 0.45 of the wide's short side, measured, where iOS's own 16:9 cut and its
 * stabilization's 1920 of 2152 leave 0.67), every zoom above it 1.54 times too tight until the lens guard's 2.90x, and
 * the HAL crept 1.00 -> 1.54 in the second after each return to the wide (zm170c's steps of +3.3, +9.6, +3.3, +9.6,
 * +3.3% 0.8 s after the 0.5x -> 1x). ocf_group_lens_zoom: the zoom of its own field a lens's stream asks of the HAL: 1
 * in a group (the frames say no ZoomFactor, so iOS crops), the ZoomFactor itself outside one or with AS_CROP (the
 * rollback, oneios-camera-group-zoom=0).
 */
double ocf_ios_isp_zoom(double total, double reserved);
double ocf_group_lens_zoom(double zoom_factor, bool grouped, bool as_crop);

#endif
