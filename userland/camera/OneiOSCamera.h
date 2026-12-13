/*
 * SPDX-License-Identifier: MIT
 *
 * The capture plug-in's shared parts (OneiOSCamera.c): its log and its off switch. The device: OneiOSCaptureDevice.c.
 */
#ifndef ONEIOS_CAMERA_PLUGIN_H
#define ONEIOS_CAMERA_PLUGIN_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "oneios_camera_abi.h"

/* One line: "ONEIOS CAMERA: ios: ..." to the unified log, the console (the kernel's log, xnuhost.log on the phone)
 * and /private/var/oneios/log/camera.log, each where the process may write. */
void oneios_camera_say(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
/* /private/var/oneios/camera/off exists: the plug-in makes no device. */
bool oneios_camera_off(void);
/* Disable ANE-only SmartStyle / TextureStyle capability getters in CMCapture when the host has no Apple Neural Engine
 * (safe no-op if CMCapture classes are not loaded or oneios-camera-smartstyle=1 is in kern.bootargs). */
void oneios_camera_disable_ane_smartstyle(void);
/* Wrap -[BWNodeConnection resolveCommonBufferFormat] and +[BWVideoFormat formatByResolvingRequirements:printErrors:]
 * (answers unchanged) so a connection with no common format logs its nodes and requirements ("format: ..."). */
void oneios_camera_name_format_failures(void);
/* -[FigCaptureSourceVideoFormat isPocketDetectionSupported] -> NO when [CMSuppressionManager isAvailable] is not YES (the
 * Cover Sheet camera's BWPocketDetectionNode needs it; graph -12780 without). After oneios_camera_name_format_failures. */
void oneios_camera_disable_pocket_detection(void);
/* responsiveShutterSupported -> NO on the still pipeline configurations: their BWCompressedShotBufferNode keeps a ring
 * of CMPhoto-compressed sensor-raw frames, which the software ISP never writes. */
void oneios_camera_disable_responsive_shutter(void);
/* The colour attachments the source node expects on an output's buffers (learned from the source node, oneios_camera_node_colour_info): the
 * stream reports them in VideoOutputsColorInfo and tags that output's frames with them. OneiOSCaptureDevice.c. */
void oneios_camera_learn_output_colour(const void *output, const void *attachments); /* CFStringRef, CFDictionaryRef */
/* Wrap -[BWMultiStreamCameraSourceNode allocateOrReuseBufferPoolsFromSourceNode:] so its node is known while it runs;
 * oneios_camera_node_colour_info() then gives that node's expected colour attachments of each named output whose
 * colour-space properties, worked out as CMCapture does per output (the node's for the scalers, the still rule for
 * StillImage), are not 0 (a retained CFDictionary keyed by output name, learned too), or NULL outside it.
 * After oneios_camera_name_format_failures. */
void oneios_camera_learn_output_colours(void);
const void *oneios_camera_node_colour_info(const char *const *outputs, size_t count);
/* +[FigM2MController maxUpscale] and +maxDownscale answer M2M_FALLBACK_SCALE (16) both ways when CMImaging found no M2M
 * scaler (0 x 0): BWPixelTransferNode asserted "supportedScalingConfiguration" on every frame without. After
 * oneios_camera_name_format_failures. */
void oneios_camera_m2m_limits(void);
/* Says each transition of the still image coordinator's FigStateMachine ("still: A -> B") and of BWFigVideoCaptureDevice's
 * still image machine ("still device: A -> B"), answers unchanged. After
 * oneios_camera_name_format_failures. */
void oneios_camera_log_still_states(void);
/* -[BWIntermediateJPEGCompressor newJPEGSampleBufferFromUncompressedSampleBuffer:] (Live Photo staging's per-frame
 * JPEGs) loses kCMPhotoCompressionOption_RequireHardwareCodec from its _compressionOptions where CMPhoto has no JPEG
 * hardware, so CMPhoto's software encoder takes it (it failed -16994 every frame without). The staging node's primary
 * compressor encodes on oneios-camera-jpeg-lanes=N lanes (default 2, utility QoS) off its queue, each frame copied first
 * into a copy of ours (left out when none is free, never kept), and hands back the JPEG of the oldest frame done (none
 * when none is) (OneiOSCamera.c "The Live Photo's intermediate JPEGs on lanes"). After
 * oneios_camera_name_format_failures. */
void oneios_camera_software_intermediate_jpeg(void);
/* The same where CMPhoto has JPEG hardware too (the Mac host test, built with ONEIOS_CAMERA_SAY_STDERR). */
void oneios_camera_intermediate_jpeg_for_test(void);
/* The intermediate JPEGs the Live Photo staging node made in this process (0 before the first), and those of the window
 * since the last call (count, total and longest encode in ns; the window starts again). */
uint64_t oneios_camera_jpeg_total(void);
/*
 * The Live Photo JPEG lanes' copies asked for a preview of WIDTHxHEIGHT FORMAT now (2026-12-11, zm112), at the group's
 * photo graph's start, before the staging node's first frame (where they were asked in every boot: made in 2.2-23 s
 * while its frames were left out). Nothing when the lanes are off or the copies are there.
 */
void oneios_camera_jpeg_copies_early(size_t width, size_t height, uint32_t format);
void oneios_camera_jpeg_window(uint64_t *n, uint64_t *ns, uint64_t *max_ns);
/* -[BWPhotoDecompressor newUncompressedSampleBufferFromSampleBuffer:] and newUncompressedPixelBufferFromSampleBuffer:
 * (the Live Photo movie's intermediate JPEGs, decoded) get kCMPhotoDecompressionOption_AccelerationMode 1 (software)
 * for CMCapture's 2 (hardware only) in the decompressor's _decompressionOptions where CMPhoto has no JPEG decoder
 * hardware (-16992 and E00002CD every frame without). Rollback: oneios-camera-jpeg-decode=hardware. After
 * oneios_camera_name_format_failures. */
void oneios_camera_software_jpeg_decode(void);
/* -[BWMultiStreamCameraSourceNode configure:] answers unchanged; when it fails (no output ID for a lens, ...), the lens,
 * its node configuration's flags and the node's own scaler answers are said once per distinct line ("output ids: ...").
 * After oneios_camera_name_format_failures. */
void oneios_camera_name_output_id_failures(void);

/* Whether the guest's boot arguments name ARG (the whole kern.bootargs, read once; longer than 1024 bytes). */
bool oneios_camera_boot_arg(const char *arg);
/*
 * Boot argument oneios-camera-ahead=0 (2026-12-11, docs/camera-redesign.md B2): nothing of the plug-in's is made or
 * wired ahead of its use. The photograph's buffers are made at the shutter (as oneios-camera-still-early=0), no Live
 * Photo reserve is made (as oneios-camera-live-reserve=0) and the JPEG lanes' copies are not wired: 140-200 MiB of
 * MLOCK less in a photo session (zm116: MLOCK 253 MiB), for a boot once the GPU runtime's memory cut has left the
 * guest free memory at the first photograph; with memory short the shutter pays the first touches again (zm112:
 * 3.9 s a buffer). Not the default. True when it is set; said once.
 */
bool oneios_camera_ahead_off(void);
/* Wraps BWBravoStreamSelector so that iOS's zoom reaches oneios_camera_ios_zoom (OneiOSCaptureDevice.c). */
void oneios_camera_follow_ios_zoom(void);
/* Zero shutter lag answered off: the stream keeps no time machine of past frames (oneios-camera-zsl=1 keeps it). */
void oneios_camera_no_zsl(void);
/*
 * Live Photo (OneiOSCamera.c, "Live Photo off"): false with boot argument oneios-camera-live-photo=0 (the S25 Ultra's
 * row). oneios_camera_no_live_photo then takes IrisSupported out of every source format CMCapture makes
 * (oneios_camera_live_photo_hook: true when FigCaptureSourceVideoFormat's init is wrapped;
 * oneios_camera_format_without_iris: a copy of FORMAT without the two Iris keys, to release, or NULL when it has
 * neither).
 */
bool oneios_camera_live_photo_on(void);
void oneios_camera_no_live_photo(void);
bool oneios_camera_live_photo_hook(void);
const void *oneios_camera_format_without_iris(const void *format); /* CFDictionaryRef, both */
/* Video green ghost mitigation answered off: the stream makes no light-source mask or keypoint descriptors. */
void oneios_camera_no_green_ghost(void);
/* Video STF answered off: the stream makes no LTMLookUpTables, without which VIS dropped every movie frame and its
 * smoothing ring ran under (-12785, zm40); oneios-camera-stf=1 keeps it. */
void oneios_camera_no_video_stf(void);
/* Cinematic stabilization taken out of the video formats: its 1.5 s look-ahead held ~1.5 GiB of frames and the
 * Camera app was killed (zm42); the movie is stabilized in standard mode. oneios-camera-cvis=1 keeps it. */
void oneios_camera_standard_vis(void);
void oneios_camera_crop_orientation(void);
/* A movie's cinematic audio mode answered mono: the Audio Mix analysis node had no SoundAnalysis session and held
 * every movie's stop (zm98, zm99). oneios-camera-cinematic-audio=1 keeps it. */
void oneios_camera_mono_movie_audio(void);
/* The depth type answered 0: no TrueDepth and no depth network (oneios-camera-depth=1 leaves it). */
void oneios_camera_no_inferred_depth(void);
/* CMCapture's universal (lossless, lossy) buffer compression answered off where CoreVideo has no description for the
 * compressed '420f' formats (no IOSurface compression on this GPU); oneios-camera-compression=1 keeps it. */
void oneios_camera_no_buffer_compression(void);
/* iOS's zoom, in the units of BaseZoomFactorsByPortType (the ultra-wide 1): the HAL's 3x and 5x cameras follow it. */
void oneios_camera_ios_zoom(double zoom);
/*
 * iOS's own zoom of each frame (OneiOSCamera.c's wrappers of BWZoomCommandHandler, camera-lens24): the frame time PTS_NS
 * and the zoom iOS computed for it (RETURNED: fudged, 0 unchanged; DELAYED: the applied-zoom call, APPLIED its unfudged
 * zoom, 0 unchanged); the fudge of the zoom applied; the handler's own prediction FRAMES past its last (fudged, 0 not
 * ramping, -1 no handler).
 */
void oneios_camera_ios_zoom_frame(int64_t pts_ns, double returned, bool delayed, double applied);
void oneios_camera_ios_zoom_applied(double applied, double unfudged);
/* camera-lens52: video mode's plain frame call seen (its frame handed on with the master's applied zoom), and whether
 * the plain call's frame waits for updateAppliedZoomFactorForDelayedISPAppliedZoomFactor: (oneios-camera-video-applied) */
void oneios_camera_ios_zoom_plain_seen(void);
bool oneios_camera_ios_video_applied_on(void);
/* The still image coordinator's photograph under way (BUSY) or done (OneiOSCaptureDevice.c share_streaming_cap). */
void oneios_camera_still_busy(bool busy);
double oneios_camera_ios_zoom_predict(unsigned frames);
/* camera-lens48: the handler's own fudge of ZOOM (-[BWZoomCommandHandler applyFudgeToZoomFactor:], under its lock; -1
 * no handler), and a number that changes when another handler is kept (its fudge to be learned again) */
double oneios_camera_ios_zoom_fudge(double zoom);
unsigned oneios_camera_ios_zoom_handler_gen(void);
/* Boot argument oneios-camera-trace=1: CMCapture's BWBravoStreamSelector trace (the master lens choice) in cameracaptured. */
void oneios_camera_trace_selection(void);
/* GDC answered off (FigCaptureSourceAttributes geometricDistortionCorrectionSupported, FigCaptureSourceConfiguration
 * geometricDistortionCorrectionEnabled, the camera source node configuration's per-output flags): the HAL's frames are
 * already corrected; the ultra-wide's GDC outputs found no output ID (-12780, :5198). After
 * oneios_camera_name_format_failures. */
void oneios_camera_no_gdc(void);
/* *slot (a CFDictionaryRef the caller holds one reference to) without require_hw: a mutable copy replaces it and the old
 * one is released. True if it was rewritten; false (untouched) when it is NULL, not a dictionary or has no such key. */
bool oneios_camera_jpeg_options_software(const void **slot, const void *require_hw); /* CFDictionaryRef *, CFStringRef */
/* *slot whose type_key says 10 (a byte budget): a mutable copy that says 3 with params_key { value_key: quality } replaces
 * it and the old one is released. True if it was rewritten; false (untouched) when it is NULL, not a dictionary, has no
 * such key, says another type, or quality is not in (0, 1]. */
bool oneios_camera_jpeg_options_quality(const void **slot, const void *type_key, const void *params_key, const void *value_key,
    float quality);
/* *slot (a CFDictionaryRef the caller holds one reference to) whose accel_key says 2 (hardware only): a mutable copy that
 * says 1 (software) replaces it and the old one is released. True if it was rewritten; false (untouched) when it is NULL,
 * not a dictionary, has no such key or says another mode. */
bool oneios_camera_decompression_options_software(const void **slot, const void *accel_key); /* CFDictionaryRef *, CFStringRef */
/* A new or returned buffer of a CVPixelBufferPoolRef (a CVPixelBufferRef the caller releases), or NULL. bounded: as a
 * streaming output's, made only while the pool holds fewer than ocp_pool_bound(its MinimumBufferCount) buffers
 * (OneiOSCaptureDevice.c "The graph's pools bounded"). */
void *oneios_camera_pool_buffer(const void *pool, bool bounded);
/* A buffer of a Live Photo reserve pool (a CVPixelBufferRef the caller releases), or NULL once OCP_LIVE_RESERVE of its
 * buffers are out (OneiOSCaptureDevice.c "The Live Photo reserve"). */
void *oneios_camera_reserve_buffer(const void *pool);
/* The pool own_pool makes for a photograph of W x H in PF (a CVPixelBufferPoolRef the caller releases): the one the
 * photograph's buffers are made in before the shutter (OneiOSCaptureDevice.c "The photograph's buffers made before the
 * shutter"); it keeps the buffers it made. */
void *oneios_camera_still_pool(int w, int h, uint32_t pf);

/* Scales a frame's NV12 picture into a two-plane 4:2:0 buffer of any size (nearest pixel; video_range: 420v's
 * 16-235/240 levels), into a two-plane 10-bit buffer ('x420'/'xf20' 4:2:0, or 'x422'/'xf22' 4:2:2 with chroma_422;
 * video_range false = full range 0..1023, true = video range 64..940/960; the strides in bytes), or into a BGRA
 * buffer. 0, or -EINVAL. (oneios_camera_scale.c; the host tests run them.) */
int oneios_camera_scale_nv12(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool video_range);
int oneios_camera_scale_10bit(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422);
int oneios_camera_scale_10bit_range(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422, bool video_range);
int oneios_camera_scale_bgra(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *bgra, size_t stride, uint32_t width,
    uint32_t height);
/* The frame's pixels an output shows (even x, y, w, h): the format (fmt_w x fmt_h, e.g. its SensorWidth x SensorHeight)
 * laid over the frame's centre at the largest scale that fits, the format's crop rectangle (cw or ch 0: the whole format)
 * in it, trimmed about its centre to the output's aspect (out_w x out_h), so no output is stretched. 0, or -EINVAL. */
struct oneios_camera_window {
	uint32_t x, y, w, h;
};
int oneios_camera_frame_window(uint32_t frame_w, uint32_t frame_h, double fmt_w, double fmt_h, double cx, double cy, double cw, double ch,
    uint32_t out_w, uint32_t out_h, struct oneios_camera_window *win);
void oneios_camera_zoom_window(struct oneios_camera_window *win, double zoom);
int oneios_camera_turn180(uint8_t *base, size_t stride, uint32_t units, uint32_t rows, uint32_t unit_bytes);
/* The scalers above reading only win of the frame (NULL: the whole frame; -EINVAL for a window outside it or not even). */
int oneios_camera_scale_nv12_window(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool video_range, const struct oneios_camera_window *win);
int oneios_camera_scale_10bit_window(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422, bool video_range, const struct oneios_camera_window *win);
int oneios_camera_scale_bgra_window(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *bgra, size_t stride, uint32_t width,
    uint32_t height, const struct oneios_camera_window *win);
/* Runs work(context, 0..count-1), all of them, returning when every one is done (dispatch_apply_f's shape). With one
 * set and bands above 1, the scalers split outputs of 1 MP or more into up to `bands` bands of rows (at least 64 rows
 * each) run through it; NULL or bands 1: one pass on the caller's thread. Not thread-safe: set before the scalers run. */
typedef void (*oneios_camera_apply_fn)(size_t count, void *context, void (*work)(void *context, size_t index));
void oneios_camera_scale_set_apply(oneios_camera_apply_fn apply, unsigned bands);
unsigned oneios_camera_scale_bands_for(uint32_t width, uint32_t height);
/* The scaler's own helper threads and their apply function (camera-lens21): the caller wakes them and takes bands
 * itself; a helper that has woken takes bands too; the caller waits only for the bands a helper is in the middle of,
 * never for a helper that has not woken. _start: up to 7 helpers (0, or -errno with those that started kept);
 * _stop: they end and are joined (not while a job runs); _helpers: how many there are. _counts: the bands made by
 * callers and by helpers since the last call, and the jobs whose caller slept for a helper's last band. */
int oneios_camera_scale_pool_start(unsigned helpers);
void oneios_camera_scale_pool_stop(void);
unsigned oneios_camera_scale_pool_helpers(void);
void oneios_camera_scale_pool_apply(size_t count, void *context, void (*work)(void *context, size_t index));
void oneios_camera_scale_pool_counts(uint64_t *by_caller, uint64_t *by_helpers, uint64_t *slept);
/* The longest time 16 rows of a job took since the last call (a few tenths of a ms when the thread runs; tens of ms:
 * the thread was not run there), ns. */
uint64_t oneios_camera_scale_stop_ns(void);
/* The scaler's rows as runs of consecutive source bytes (the default) or column by column (false: as before). */
void oneios_camera_scale_set_runs(bool on);
/* One access each `page` bytes of [base, base + bytes) and its last byte (write: each byte read and written back as
 * it was): the pages whose mappings are gone fault here, on the calling thread. */
void oneios_camera_touch_pages(uint8_t *base, size_t bytes, size_t page, bool write);
/* The same split into up to the scalers' bands (at least 1 MiB each) run at once through the apply function set with
 * oneios_camera_scale_set_apply (none: on the calling thread). Returns the bands used (0: nothing to touch). */
unsigned oneios_camera_touch_pages_bands(uint8_t *base, size_t bytes, size_t page, bool write);
/* The rows 16 samples at a time (arm64's NEON; the default there) or a sample at a time through the tables (false, and
 * everywhere else): the same bytes. oneios_camera_scale_simd: which. */
void oneios_camera_scale_set_simd(bool on);
bool oneios_camera_scale_simd(void);
/* A job whose rows are copies or 16 samples at a time, of at most 9 MP, in one pass on the caller's thread (the
 * scaler's default; the plug-in: with the size limit below, without it with oneios-camera-scale-one-pass=1), or in the
 * bands like the others (false). */
void oneios_camera_scale_set_one_pass(bool on);
/* With one pass on: only a job whose output (its planes' rows with their padding) is at most BYTES; a larger one in
 * the bands (SIZE_MAX, the scaler's default: any). */
void oneios_camera_scale_set_one_pass_bytes(size_t bytes);
/* The time the threads spent in the scalers' rows since the last call, all bands of all jobs added (each band's own
 * clock: a thread the host did not run counts as it does in the guest's CPU time). */
uint64_t oneios_camera_scale_work_ns(void);
/* The scalers' jobs since the last call: made in one pass on the caller's thread, and in bands. */
void oneios_camera_scale_counts(uint64_t *one_pass, uint64_t *banded);
/* A tone made with the scaling (ocf_blend_step: the first frames of another camera of the HAL's): a gain (x4096, at
 * most 32767) on the luma above its black and on the chroma about its neutral, and chroma offsets (8-bit steps, at most
 * 127 either way), each sample clamped to its format's range; dy a luma offset (8-bit steps, at most 127 either way;
 * camera-lens43's spread match). NULL, or 4096 with no offsets: none. */
struct oneios_camera_tone {
	uint32_t gain_q12;
	int dcb, dcr;
	int dy;
};
int oneios_camera_scale_nv12_tone(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool video_range, const struct oneios_camera_window *win,
    const struct oneios_camera_tone *tone);
int oneios_camera_scale_10bit_tone(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422, bool video_range, const struct oneios_camera_window *win,
    const struct oneios_camera_tone *tone);

/* The M2M scaler in software (oneios_camera_m2m.c): FigM2MController's transforms where the phone has no M2M scaler. */
enum { ONEIOS_M2M_U8, ONEIOS_M2M_U16, ONEIOS_M2M_F16, ONEIOS_M2M_F32, ONEIOS_M2M_U10 /* 10 bits at the top of 16 */ };
struct oneios_m2m_layout {
	uint32_t format;
	uint8_t planes;
	bool yuv, full_range;
	struct {
		uint8_t comps, type, xsub, ysub;
	} plane[2];
};
struct oneios_m2m_image {
	const struct oneios_m2m_layout *layout;
	size_t width, height; /* of the full-size plane */
	uint8_t *base[2];
	size_t stride[2];
};
struct oneios_m2m_rect {
	double x, y, w, h; /* full-size plane pixels */
};
/* The layout of a CoreVideo pixel format this scaler takes, or NULL. */
const struct oneios_m2m_layout *oneios_m2m_layout(uint32_t format);
/* src's rectangle into dst's: scaled, then turned by IOSurfaceAccelerator's symmetric code (bit 0 vertical flip, bit 1
 * horizontal flip, bit 2 a quarter turn clockwise). 0, or -1 for layouts that differ, a rectangle outside its buffer,
 * or a code above 7. */
int oneios_m2m_transform(const struct oneios_m2m_image *src, struct oneios_m2m_rect sr, const struct oneios_m2m_image *dst,
    struct oneios_m2m_rect dr, unsigned code);
/* Black (YUV: the range's black and neutral chroma; RGBA: opaque) into dst's rectangle. 0, or -1. */
int oneios_m2m_fill_black(const struct oneios_m2m_image *dst, struct oneios_m2m_rect dr);
/* FigM2MController made without an accelerator: its transforms, black fills and shared events in software
 * (oneios_camera_m2m_objc.c). After oneios_camera_m2m_limits. */
void oneios_camera_m2m_software(void);

/* Still photos without an Apple Neural Engine (OneiOSInference.c): the Photonic engine's inference controller (Vision
 * ANST faces, ANE-precompiled E5 networks) and intelligent distortion correction (it needs that controller's person
 * mask; the HAL's frames are already corrected) answered off where CMCapture decides them, so
 * -[BWPhotonicEngineNodeResourceCoordinator setupProcessorControllersAndMemoryResources] no longer fails "0->15" and
 * every still -16808; that setup's answer is said ("photo: ..."). oneios-camera-inference=1 keeps CMCapture's answers. */
void oneios_camera_photo_without_ane(void);
/* -[FigCaptureSourceVideoFormat isDeferredPhotoProcessingSupported] answers NO (OneiOSInference.c): no capture type of
 * ours is ever deferred, so the Photonic engine sets up no deferred container pools or controllers.
 * oneios-camera-deferred=1 keeps the format's own answer. */
void oneios_camera_no_deferred_photos(void);

/* A photograph's bracket in YUV (OneiOSInference.c, zm35-zm36): BWFigVideoCaptureDevice's own still decisions see
 * the sensor-RAW still outputs off (its setter stores NO, its getter answers what was asked), so the Smart HDR bracket is
 * asked in YUV on StillImage while the soft ISP and the Photonic engine's RAW input stay as iOS sets them (with the RAW
 * outputs on, the bracket was Bayer RAW only and these YUV frames were discarded, -16800). oneios-camera-raw-bracket=1
 * keeps CMCapture's own. */
void oneios_camera_photo_yuv_bracket(void);

/* Smart HDR's EV- frame (README "The photograph's EV- frame"): the EV- bias of ours in milli-EV, 0 with
 * oneios-camera-hdr-evm=0 (OneiOSCaptureDevice.c); CMCapture's bracket array with that frame asked (a copy, +1, *AT its
 * index), or NULL to keep it; and the getter of CMCapture's bracket answering that copy (OneiOSInference.c, zm63:
 * CMCapture writes the frames' RequestedExposureBias from it). oneios-camera-hdr-plan=0 keeps CMCapture's plan. */
int32_t oneios_camera_hdr_evm_bias(void);
const void *oneios_camera_bracket_with_evm(const void *bracket, int *at);
void oneios_camera_photo_evm_plan(void);

/* The photograph's tone (README "The photograph's tone", OneiOSInference.c): whether it is on (boot argument
 * oneios-camera-photo-tone=0 turns it off: NRF's soft LTM and the square-root tables, the zm88 photograph), and
 * Smart HDR's soft LTM answered off (-[SoftLTM isHazeCorrectionEnabled:] and ...ForPortType: NO) so that NRF tone-maps
 * the photograph with the frames' own LTM tables. NRFV4 may load after the plug-in: the hook is tried at load, after
 * the Photonic engine's set-up and with each photograph frame's metadata (ltm_put) until SoftLTM is there. */
bool oneios_camera_photo_tone_on(void);
void oneios_camera_photo_tone_hook(void);

/* CMCapture's graph state timeout raised to at least 60 s (OneiOSInference.c, zm38): a cold Photonic engine setup takes
 * 16 s here and the 10 s timeout trapped cameracaptured. oneios-camera-graph-timeout=apple keeps CMCapture's. */
void oneios_camera_graph_timeout(void);

/* cameracaptured's memory named (OneiOSInference.c, zm41): each FigMetalAllocator heap or buffer, each Metal resource of 16
 * MiB or more made outside them (with its caller) and each pixel buffer pool of 1 MiB or more are said ("memory: ..."),
 * with totals after each Photonic engine setup; a photograph's pools (10 MP and more) are not made ahead, their buffers
 * are made when used. oneios-camera-pool-ahead=1 makes them ahead again. */
void oneios_camera_memory(void);

/* The size and pixel format CMCapture made the StillImage pool of PORT at (OneiOSInference.c, zm53, zm56): its
 * "<PORT>_StillImage_BufferPool", PORT the port type without "PortType" ("Back", "BackSuperWide"). false when no such
 * pool was made yet. */
bool oneios_camera_still_pool_size(const char *port, int *w, int *h, uint32_t *pf);

#endif
