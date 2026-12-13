/*
 * SPDX-License-Identifier: MIT
 *
 * Still photos on a phone without an Apple Neural Engine (zm19, 2026-12-10). Every photo of the Camera app failed
 * -16808: -[BWPhotonicEngineNode _setupResourceCoordinator] found -[BWPhotonicEngineNodeResourceCoordinator
 * setupProcessorControllersAndMemoryResources] failed ("Failure was triggered in: 0->15"), and every later still was
 * refused ("Resource coordinator setup previously failed"). The chain, read in the 24B156 CMCapture:
 *
 *  1. Step 11 of that setup makes the Photonic engine's inference controller: -[BWInferenceEngineController
 *     initWithConfiguration:contextName:] from -[BWPhotonicEngineNodeConfiguration inferenceControllerConfiguration].
 *     Its first inference is Vision's face landmarks (BWFaceSegmentsWithLandmarksInferenceConfiguration, added when
 *     enabledVisionInferences != 0), and Vision refuses its revision ("VNDetectFaceRectanglesRequest does not support
 *     VNDetectFaceRectanglesRequestPrivateRevisionANSTModel"), so the init answers nil: "Failed to configure inference
 *     controller -- all inference processing will fail". The other inferences of that controller are ANE-precompiled
 *     E5 networks, which fail here as the preview's BWInferenceNodes do (e5rt ... precompiled_compute_operation err=9,
 *     -31710). That failure alone is not fatal: no inference controller is added.
 *  2. Step 15 makes the intelligent distortion correction (IDC) controller of the Triple camera's ultra-wide. With
 *     portTypesWithIntelligentDistortionCorrectionEnabled not empty and no deferred photo processor, it needs the
 *     inference controller's LowResPersonSegmentationMask pool and size (_inferenceOutputPixelBufferPoolForAttachedMediaKey:
 *     ...); without step 11 there is none, and that is the fatal "0->15".
 *  3. Even past setup, a still that needs inferences (semantic rendering, styles, red-eye, inference attached media)
 *     would find no inference controller: -[BWPhotonicEngineNode _setupProcessingStateForInferenceWithSettings:...]
 *     answers -73215 (0xfffee201) when controllerForType: is nil.
 *
 * The fix turns off what needs an ANE, where CMCapture decides it, and makes nothing up:
 *  - IDC off: the HAL's frames are already distortion-corrected (as for GDC, oneios_camera_no_gdc), and IDC's face-aware
 *    part needs the ANE person mask. The source's support, the sink's and the still settings' requests answer NO, the
 *    Photonic engine configuration's IDC port types are empty and its IDC controller configuration nil, so step 15 is
 *    skipped and _setupProcessingStateForIntelligentDistortionCorrectionIfNeeded... answers 0 (its nil-configuration
 *    path).
 *  - The Photonic engine's inference controller off: its configuration answers nil (step 11 skipped), and the still
 *    settings' "inferences needed" questions answer NO, so no still asks for an inference controller that cannot exist.
 *  - Learned NR and Deep Fusion off (zm32): the still otherwise reached NRF's LearnedHRNR, which binds its input as a
 *    RAW Bayer plane (R16Float) and refused our YUV still ("bindTexture is nil", the photo failed -1). The formats'
 *    isLearnedNRSupported and isDeepFusionSupported answer NO, and the learnedNRMode getters answer 0.
 * The preview's own BWInferenceNodes are not touched.
 *
 * A lasting line: each setup of the resource coordinator says its answer and time ("photo: still processing set up
 * ..."), at most SETUP_LINES a process. Boot argument oneios-camera-inference=1 keeps CMCapture's own answers (the
 * rollback; that boot's photos fail as before).
 */
#include <Block.h>
#include <CoreFoundation/CoreFoundation.h>
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <pthread.h>
#if __has_include(<ptrauth.h>)
#include <ptrauth.h>
#endif
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include "OneiOSCamera.h"

#define SETUP_LINES 16

typedef void (*inference_imp_t)(void);

static struct {
	void *(*get_class)(const char *);
	void *(*sel)(const char *);
	void *(*instance_method)(void *, void *);
	inference_imp_t (*set_imp)(void *, inference_imp_t);
	void *msg_send;
} rt;

static void *empty_array; /* [[NSArray alloc] init], kept for the process */
static int32_t (*orig_setup_resources)(void *, void *);
static void mem_said_totals(void);
static _Atomic int setup_lines;

static void *
answer_nil(void *self, void *cmd)
{
	(void)self;
	(void)cmd;
	return NULL;
}

static void *
answer_empty_array(void *self, void *cmd)
{
	(void)self;
	(void)cmd;
	return empty_array;
}

static bool
answer_no(void *self, void *cmd)
{
	(void)self;
	(void)cmd;
	return false;
}

static bool
answer_no_1(void *self, void *cmd, void *a)
{
	(void)self;
	(void)cmd;
	(void)a;
	return false;
}

static bool
answer_no_2(void *self, void *cmd, void *a, void *b)
{
	(void)self;
	(void)cmd;
	(void)a;
	(void)b;
	return false;
}

static int32_t
answer_zero(void *self, void *cmd)
{
	(void)self;
	(void)cmd;
	return 0;
}

static uint64_t
now_ms(void)
{
	struct timespec ts;

	(void)clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000u + (uint64_t)ts.tv_nsec / 1000000u;
}

/* -[BWPhotonicEngineNodeResourceCoordinator setupProcessorControllersAndMemoryResources] (0, or an error), answered
 * unchanged and said: its answer and how long it took. */
static int32_t
hook_setup_resources(void *self, void *cmd)
{
	uint64_t start = now_ms();
	int32_t err = orig_setup_resources(self, cmd);

	if (setup_lines++ < SETUP_LINES) {
		oneios_camera_say("photo: still processing set up: resource coordinator %s (%d, %llu ms)%s",
		    err == 0 ? "ready" : "FAILED", (int)err, (unsigned long long)(now_ms() - start),
		    err == 0 ? "" : " -- every still of this graph fails -16808; see CMCapture's \"Failure was triggered in\"");
	}
	oneios_camera_photo_tone_hook();       /* NRF's controllers made: SoftLTM there (the photograph's tone) */
	mem_said_totals();
	return err;
}

static bool
runtime_found(void)
{
	rt.get_class = (void *(*)(const char *))dlsym(RTLD_DEFAULT, "objc_getClass");
	rt.sel = (void *(*)(const char *))dlsym(RTLD_DEFAULT, "sel_registerName");
	rt.instance_method = (void *(*)(void *, void *))dlsym(RTLD_DEFAULT, "class_getInstanceMethod");
	rt.set_imp = (inference_imp_t (*)(void *, inference_imp_t))dlsym(RTLD_DEFAULT, "method_setImplementation");
	rt.msg_send = dlsym(RTLD_DEFAULT, "objc_msgSend");
	return rt.get_class != NULL && rt.sel != NULL && rt.instance_method != NULL && rt.set_imp != NULL &&
	    rt.msg_send != NULL;
}

/* The method -[cls sel], or NULL (a missing class or method is only counted). */
static void *
method_of(const char *cls, const char *sel)
{
	void *c = rt.get_class(cls);
	void *s = rt.sel(sel);

	return c != NULL && s != NULL ? rt.instance_method(c, s) : NULL;
}

static void *
make_empty_array(void)
{
	void *(*send)(void *, void *) = (void *(*)(void *, void *))rt.msg_send;
	void *cls = rt.get_class("NSArray");
	void *obj;

	if (cls == NULL) {
		return NULL;
	}
	obj = send(cls, rt.sel("alloc"));
	return obj != NULL ? send(obj, rt.sel("init")) : NULL;
}

void
oneios_camera_photo_without_ane(void)
{
	static const struct {
		const char *cls, *sel;
		inference_imp_t answer;
		bool needs_array;
	} answers[] = {
		/* IDC: the HAL's frames are already corrected; its face part needs the ANE person mask. */
		{ "FigCaptureSourceVideoFormat", "intelligentDistortionCorrectionSupported", (inference_imp_t)answer_no, false },
		{ "FigCaptureIrisSinkConfiguration", "intelligentDistortionCorrectionEnabled", (inference_imp_t)answer_no, false },
		{ "FigCaptureStillImageSettings", "autoIntelligentDistortionCorrectionEnabled", (inference_imp_t)answer_no, false },
		{ "BWPhotonicEngineNodeConfiguration", "portTypesWithIntelligentDistortionCorrectionEnabled",
		    (inference_imp_t)answer_empty_array, true },
		{ "BWPhotonicEngineNodeConfiguration", "intelligentDistortionCorrectionProcessorControllerConfiguration",
		    (inference_imp_t)answer_nil, false },
		/* The Photonic engine's inference controller: Vision ANST faces and ANE-precompiled E5 networks only. */
		{ "BWPhotonicEngineNodeConfiguration", "inferenceControllerConfiguration", (inference_imp_t)answer_nil, false },
		{ "BWPhotonicEngineNodeConfiguration", "areInferencesRequiredByProcessorControllersForSettings:",
		    (inference_imp_t)answer_no_1, false },
		{ "BWPhotonicEngineNodeConfiguration", "shouldProvideInferenceAttachedMediaWithSettings:",
		    (inference_imp_t)answer_no_1, false },
		{ "BWPhotonicEngineNodeConfiguration", "isInferenceInputImageRequiredForSettings:portType:",
		    (inference_imp_t)answer_no_2, false },
		/* Learned NR and Deep Fusion: neural networks of the ANE. With them the still went to NRF's LearnedHRNR, which binds
		 * the frame as a RAW Bayer plane (R16Float, the BayerPattern key) and refused our YUV still (zm32: "bindTexture is
		 * nil", the photo failed -1). The formats say they have neither, and the modes CMCapture keeps answer 0 (off). */
		{ "FigCaptureSourceVideoFormat", "isLearnedNRSupported", (inference_imp_t)answer_no, false },
		{ "FigCaptureSourceVideoFormat", "isDeepFusionSupported", (inference_imp_t)answer_no, false },
		{ "BWFigVideoCaptureDevice", "learnedNRMode", (inference_imp_t)answer_zero, false },
		{ "BWPhotonicEngineNodeConfiguration", "learnedNRMode", (inference_imp_t)answer_zero, false },
		{ "BWNRFProcessorControllerConfiguration", "learnedNRMode", (inference_imp_t)answer_zero, false },
		{ "BWUBNRFProcessorControllerConfiguration", "learnedNRMode", (inference_imp_t)answer_zero, false },
		{ "BWUBNodeConfiguration", "learnedNRMode", (inference_imp_t)answer_zero, false },
	};
	static bool done;
	int set = 0;
	char missing[256] = "";
	size_t used = 0;
	void *m;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (!runtime_found()) {
		oneios_camera_say("photo: no Objective-C runtime: CMCapture's inference and IDC answers kept");
		return;
	}
	m = method_of("BWPhotonicEngineNodeResourceCoordinator", "setupProcessorControllersAndMemoryResources");
	if (m != NULL) {
		orig_setup_resources = (int32_t (*)(void *, void *))rt.set_imp(m, (inference_imp_t)hook_setup_resources);
	}
	if (oneios_camera_boot_arg("oneios-camera-inference=1")) {
		oneios_camera_say("photo: oneios-camera-inference=1: CMCapture's inference and IDC answers kept (stills need "
		                  "an ANE there and fail); resource coordinator %s",
		    orig_setup_resources != NULL ? "said" : "not found");
		return;
	}
	empty_array = make_empty_array();
	for (size_t i = 0; i < sizeof(answers) / sizeof(answers[0]); i++) {
		m = answers[i].needs_array && empty_array == NULL ? NULL : method_of(answers[i].cls, answers[i].sel);
		if (m != NULL) {
			(void)rt.set_imp(m, answers[i].answer);
			set++;
		} else if (used + 2 < sizeof(missing)) {
			int n = snprintf(missing + used, sizeof(missing) - used, "%s%s", used == 0 ? "; not found: " : ", ",
			    answers[i].sel);

			used = n > 0 && (size_t)n < sizeof(missing) - used ? used + (size_t)n : sizeof(missing) - 1;
		}
	}
	oneios_camera_say("photo: no Apple Neural Engine: the Photonic engine's inference controller, IDC, learned NR and Deep Fusion answered off "
	                  "(%d of %zu)%s; resource coordinator %s",
	    set, sizeof(answers) / sizeof(answers[0]), missing, orig_setup_resources != NULL ? "said" : "not found");
}


/*
 * No deferred photo processing (2026-12-11, docs/camera-pipeline.md section 4). A photograph is deferred (a proxy now,
 * the fusion later in deferredmediad) only for capture types 12, 13 and 14 or type 1 with learned NR, all answered off
 * here (oneios_camera_photo_without_ane), so none ever is; but the Camera asks for deferred processing and the format
 * says it has it, so the Photonic engine was set up for it (zm68: the "DeepFusion deferred synthetic intermediate
 * pool" and "DeepFusion deferred fusion map pool", BWDeferredContainerPixelBufferPools, and the deferred container and
 * processor controller configurations). The chain, read in 24B156:
 *   -[FigCaptureSourceVideoFormat isDeferredPhotoProcessingSupported] (the format's DeferredPhotoProcessingSupported)
 *   -> cs_stillImagePhotonicEngineSinkPipelineConfiguration: setDeferredProcessingSupported:(supported ? the sink's
 *      deferredProcessingEnabled : NO)
 *   -> -[FigCapturePhotonicEngineSinkPipeline _buildStillImageSinkPipeline...]: the node configuration's
 *      setDeferredCaptureSupportEnabled:
 *   -> -[BWPhotonicEngineNodeResourceCoordinator setupProcessorControllersAndMemoryResources] and the controller
 *      configurations (deferredCaptureSupportEnabled, read in 20 functions).
 * Its two other readers: captureSession_createStillImageSinkPipelineSessionStorage (the same rule) and
 * -[FigCaptureSourceVideoFormat highResStillImageDimensions], where NO only makes the deferred proxy's dimensions 0.
 * Answered NO, the graph is the one a client that never asks for deferred processing gets (every app but the Camera).
 * What it does not remove: with maxDeepFusionOutputCount above 0 the resource coordinator then makes the two plain
 * "Deep Fusion synthetic ..." pools instead (capped to 1 buffer and not made ahead, pool_caps); and assetsd's prewarm
 * of deferredmediad is assetsd's own, outside this process. Boot argument oneios-camera-deferred=1 keeps the format's
 * own answer (the rollback).
 */
void
oneios_camera_no_deferred_photos(void)
{
	static bool done;
	void *m;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-deferred=1")) {
		oneios_camera_say("photo: oneios-camera-deferred=1: the formats' own isDeferredPhotoProcessingSupported kept (the "
		                  "Photonic engine sets up deferred containers no photograph of ours uses)");
		return;
	}
	m = runtime_found() ? method_of("FigCaptureSourceVideoFormat", "isDeferredPhotoProcessingSupported") : NULL;
	if (m == NULL) {
		oneios_camera_say("photo: no -[FigCaptureSourceVideoFormat isDeferredPhotoProcessingSupported] here: deferred "
		                  "photo processing as CMCapture answers it");
		return;
	}
	(void)rt.set_imp(m, (inference_imp_t)answer_no);
	oneios_camera_say("photo: deferred photo processing answered off (isDeferredPhotoProcessingSupported NO: no capture "
	                  "type of ours is ever deferred; no deferred container pools or controllers in the Photonic engine)");
}
/*
 * The photograph's bracket in YUV, not Bayer RAW (zm35-zm36, 2026-12-10). The iPhone18,2 model plist gives the back
 * camera a soft ISP (softISPSupported): CMCapture turns on the source pipeline's softISPEnabled and its sensor-RAW still
 * outputs, -[FigCapturePhotonicEngineSinkPipeline _buildStillImageSinkPipelineWithConfiguration:...] calls
 * -[BWFigVideoCaptureDevice setSensorRawStillImageOutputsEnabled:YES], and the device's soft ISP mode puts bit 2 in
 * every still's capture flags. -[BWFigVideoCaptureDevice _ubEnabledOutputsForCaptureFlags:captureType:...] (a direct
 * method, reading the ivar the setter writes, offset 0x970 in 24B156) then asks each bracket frame on the sensor-RAW
 * output only (EnabledOutputs 1, RAW frame flags, bit 62), and
 * -[BWFigVideoCaptureStream sourceNodeShouldDiscardStillImageSampleBuffer:sensorRawOutput:] discards a YUV frame on
 * StillImage whose flags have no YUV bit: zm35's B1..B4 were all discarded, -16800 after 4 s.
 *
 * zm36 answered softISPSupported NO: the bracket became YUV (enabled outputs 2) but without the soft ISP NRFV4 sized no
 * Metal memory ("currentMemInfo.sharedMetalBufferSizeRequested > 0", NRFProcessorV4.m:1379, err -4), the resource
 * coordinator failed "0->1" and every still -16808. So the soft ISP stays as iOS answers it, and only the device's own
 * still decisions see the RAW still outputs off:
 *  - -[BWFigVideoCaptureDevice setSensorRawStillImageOutputsEnabled:] keeps the asked answer for the getter and stores
 *    NO in the ivar. Every reader of the ivar is a BWFigVideoCaptureDevice still method (_ubEnabledOutputs...,
 *    _ubResolveStillImageCaptureFlags..., _ubStillImageCaptureSettingsWithSettings:..., _ubAdaptive...,
 *    _ubAddSensorRawOutputBuffersToStillImageCaptureOptionsIfNeeded:..., _addCoreMediaMetadataAttachments...): with NO
 *    a bracket frame gets no EnabledOutputs and YUV flags (bit 60), and no RAW buffers are attached to a capture.
 *  - -[BWFigVideoCaptureDevice sensorRawStillImageOutputsEnabled] answers what was asked, so the readers outside the
 *    device (-[BWPhotonicEngineNode initWithNodeConfiguration:captureDevice:], which makes its RAW input from it,
 *    BWStillImageCoordinatorNode's responsive shutter and worst-case buffer count) are as in zm34-zm35, where the
 *    resource coordinator set up and NRF prepared "processing type '1'".
 * Lines: once at install, and once a process when CMCapture first asks the outputs on ("photo: the sensor-RAW still
 * outputs asked on: ..."). Boot argument oneios-camera-raw-bracket=1 keeps CMCapture's own (the rollback: the bracket
 * is then RAW-only and discarded, as zm35).
 */
#define RAW_DEVICES 8

static void (*orig_set_raw_outputs)(void *, void *, bool);
static bool (*orig_raw_outputs)(void *, void *);
static struct {
	void *device;
	bool asked;
} raw_outputs[RAW_DEVICES];
static unsigned raw_outputs_next;
static pthread_mutex_t raw_outputs_lock = PTHREAD_MUTEX_INITIALIZER;
static _Atomic int raw_outputs_said;

static void
hook_set_raw_outputs(void *self, void *cmd, bool on)
{
	unsigned i;

	pthread_mutex_lock(&raw_outputs_lock);
	for (i = 0; i < RAW_DEVICES && raw_outputs[i].device != self; i++) {
	}
	if (i == RAW_DEVICES) {
		i = raw_outputs_next++ % RAW_DEVICES;
		raw_outputs[i].device = self;
	}
	raw_outputs[i].asked = on;
	pthread_mutex_unlock(&raw_outputs_lock);
	orig_set_raw_outputs(self, cmd, false);
	if (on && raw_outputs_said++ == 0) {
		oneios_camera_say("photo: the sensor-RAW still outputs asked on: the Photonic engine sees them on (its RAW "
		                  "input, as zm35), the device's still decisions off (the bracket in YUV on StillImage)");
	}
}

static bool
hook_raw_outputs(void *self, void *cmd)
{
	bool found = false, asked = false;

	pthread_mutex_lock(&raw_outputs_lock);
	for (unsigned i = 0; i < RAW_DEVICES; i++) {
		if (raw_outputs[i].device == self) {
			found = true;
			asked = raw_outputs[i].asked;
			break;
		}
	}
	pthread_mutex_unlock(&raw_outputs_lock);
	return found ? asked : orig_raw_outputs(self, cmd);
}

void
oneios_camera_photo_yuv_bracket(void)
{
	static bool done;
	void *set, *get;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-raw-bracket=1")) {
		oneios_camera_say("photo: oneios-camera-raw-bracket=1: CMCapture's sensor-RAW still outputs kept (a "
		                  "photograph's bracket is asked as Bayer RAW only, and these YUV frames are discarded)");
		return;
	}
	if (!runtime_found()) {
		oneios_camera_say("photo: no Objective-C runtime: CMCapture's sensor-RAW still outputs kept");
		return;
	}
	set = method_of("BWFigVideoCaptureDevice", "setSensorRawStillImageOutputsEnabled:");
	get = method_of("BWFigVideoCaptureDevice", "sensorRawStillImageOutputsEnabled");
	if (set == NULL || get == NULL) {
		oneios_camera_say("photo: no -[BWFigVideoCaptureDevice %s] here: CMCapture's sensor-RAW still outputs kept",
		    set == NULL ? "setSensorRawStillImageOutputsEnabled:" : "sensorRawStillImageOutputsEnabled");
		return;
	}
	orig_raw_outputs = (bool (*)(void *, void *))rt.set_imp(get, (inference_imp_t)hook_raw_outputs);
	orig_set_raw_outputs = (void (*)(void *, void *, bool))rt.set_imp(set, (inference_imp_t)hook_set_raw_outputs);
	oneios_camera_say("photo: a photograph's bracket in YUV: BWFigVideoCaptureDevice's own still decisions see the "
	                  "sensor-RAW still outputs off, the rest of CMCapture as asked (the soft ISP kept)");
}

/*
 * Smart HDR's EV- frame in CMCapture's own plan (README "The photograph's EV- frame", zm63). CMCapture plans the
 * bracket all EV0 here (its HDR-scene decision comes from statistics our frames do not carry), and it writes each
 * bracket frame's RequestedExposureBias, which NRF reads for its EVM frame, and the frame's EV- flag from the frame's
 * MainExposureBias in -[BWStillImageCaptureStreamSettings unifiedBracketedCaptureParams]
 * (_BWAddStillImageCaptureFrameMetadataToSampleBuffer), over the plug-in's own tag: zm63's EV- frame, exposed by the host
 * at -2 EV, still reached NRF as EV0 ("EVM frame is missing"). The getter answers a copy whose StillImage frame of ours
 * says MainExposureBias -2 (oneios_camera_bracket_with_evm), kept with the settings (one copy for each array), so the
 * plan, the StillImageCaptureNow options, the frame metadata and the frame flags all say it. Lines: "photo: CMCapture's
 * bracket of N frames: frame K is its EV- frame at B EV" each photograph. Rollback: oneios-camera-hdr-plan=0 (or
 * oneios-camera-hdr-evm=0, no EV- frame at all).
 */
#define OBJC_RETAIN_NONATOMIC 1u

static void *(*orig_ub_params)(void *, void *);
static void (*evm_assoc_set)(void *, const void *, void *, uintptr_t);
static void *(*evm_assoc_get)(void *, const void *);
static pthread_mutex_t evm_lock = PTHREAD_MUTEX_INITIALIZER;
static char evm_key;

static void *
hook_ub_params(void *self, void *cmd)
{
	void *params = orig_ub_params(self, cmd);
	CFArrayRef pair, made;
	const void *two[2];
	void *answer = params;
	int at = -1;

	if (params == NULL) {
		return NULL;
	}
	pthread_mutex_lock(&evm_lock);
	pair = evm_assoc_get(self, &evm_key);
	if (pair != NULL && CFGetTypeID(pair) == CFArrayGetTypeID() && CFArrayGetCount(pair) == 2 &&
	    CFArrayGetValueAtIndex(pair, 0) == params) {
		const void *mine = CFArrayGetValueAtIndex(pair, 1);

		pthread_mutex_unlock(&evm_lock);
		return mine != (const void *)kCFNull ? (void *)mine : params;
	}
	made = (CFArrayRef)oneios_camera_bracket_with_evm(params, &at);
	two[0] = params;
	two[1] = made != NULL ? (const void *)made : (const void *)kCFNull;
	pair = CFArrayCreate(NULL, two, 2, &kCFTypeArrayCallBacks);
	if (pair != NULL) {
		evm_assoc_set(self, &evm_key, (void *)pair, OBJC_RETAIN_NONATOMIC);   /* the settings keep the copy */
		CFRelease(pair);
		answer = made != NULL ? (void *)made : params;
	}
	if (made != NULL) {
		CFRelease(made);        /* held by the pair, or not answered */
	}
	pthread_mutex_unlock(&evm_lock);
	if (answer != params) {
		oneios_camera_say("photo: CMCapture's bracket of %ld frames: frame %d is its EV- frame at %.1f EV "
		                  "(unifiedBracketedCaptureParams' MainExposureBias: RequestedExposureBias and the EV- flag)",
		    (long)CFArrayGetCount((CFArrayRef)params), at + 1, (double)oneios_camera_hdr_evm_bias() / 1000.0);
	}
	return answer;
}

void
oneios_camera_photo_evm_plan(void)
{
	static bool done;
	void *m;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (oneios_camera_hdr_evm_bias() >= 0 || oneios_camera_boot_arg("oneios-camera-hdr-plan=0")) {
		oneios_camera_say("photo: CMCapture's bracket kept as planned (%s): the EV- frame of ours, if any, only in the "
		                  "plug-in", oneios_camera_hdr_evm_bias() >= 0 ? "oneios-camera-hdr-evm=0" : "oneios-camera-hdr-plan=0");
		return;
	}
	evm_assoc_set = (void (*)(void *, const void *, void *, uintptr_t))dlsym(RTLD_DEFAULT, "objc_setAssociatedObject");
	evm_assoc_get = (void *(*)(void *, const void *))dlsym(RTLD_DEFAULT, "objc_getAssociatedObject");
	m = runtime_found() && evm_assoc_set != NULL && evm_assoc_get != NULL ?
	    method_of("BWStillImageCaptureStreamSettings", "unifiedBracketedCaptureParams") : NULL;
	if (m == NULL) {
		oneios_camera_say("photo: no -[BWStillImageCaptureStreamSettings unifiedBracketedCaptureParams] here: "
		                  "CMCapture's bracket kept as planned");
		return;
	}
	orig_ub_params = (void *(*)(void *, void *))rt.set_imp(m, (inference_imp_t)hook_ub_params);
	oneios_camera_say("photo: CMCapture's bracket gets Smart HDR's EV- frame at %.1f EV when it plans none "
	                  "(unifiedBracketedCaptureParams)", (double)oneios_camera_hdr_evm_bias() / 1000.0);
}

/*
 * The photograph's tone (2026-12-11, zm88; README "The photograph's tone"). Since zm88 (BlackLevel 0, NRF's input colour
 * space 2) the photograph was neutral but much darker than its preview (encoder input Y 28 against the frames' 68) with
 * its shadows crushed. NRFV4 24B156:
 *  - -[UBProcessorV4 _nrfFuseImages] asks -[DenoiseFusePipeline isHazeCorrectionEnabled:] (its SoftLTM's: YES when the
 *    tuning's PortType entry has Features.EnableHazeEstimation, as the S25U's back camera's does), and then
 *    doHazeEstimation:... runs Smart HDR's soft LTM (CameraColorProcessing's LTMProcessor) on the EV0 and the darkest
 *    frame's pyramid and processLTMMetadata:... writes its LTM tables, global LTM and tone curve over the ones each frame
 *    carried. Ours were never used: zm88's ltc texture is 65x16 (ours have 33 entries), its gtcFinal mean 0.669 (ours
 *    the identity, 0.5), the same in zm77 to zm88.
 *  - In input colour space 2 the fused frame sits at the darkest (EV-) frame's level (zm88: LTM input 0.157, the EV-
 *    pyramid 0.155, the EV0 pyramid 0.267), and those curves rendered it at 0.118.
 * Answered NO (both -[SoftLTM isHazeCorrectionEnabled:] and -isHazeCorrectionEnabledForPortType:, the latter is what
 * the tone mapping's hazeAppliedInMIWB reads), NRF skips the haze estimation (the path of a camera whose tuning has
 * none) and keeps each frame's own LTM metadata: the EV- frame's tables carry its gain back to the EV0 level with a
 * shoulder (ltm_put, ocf_ltm_gain). One switch for both: oneios-camera-photo-tone=0 (the rollback). NRFV4 may load
 * after the plug-in, so the hook is tried again until SoftLTM is there. Lines: once, "photo: Smart HDR's soft LTM
 * answered off (...)" or "photo: oneios-camera-photo-tone=0: ..."; "photo: NRFV4's SoftLTM not loaded yet ..." once
 * when the first try finds no class.
 */
bool
oneios_camera_photo_tone_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-photo-tone=0");
	}
	return on > 0;
}

void
oneios_camera_photo_tone_hook(void)
{
	static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
	static atomic_bool done;
	static unsigned tries;
	void *enabled, *for_port;

	if (atomic_load(&done) || oneios_camera_off()) {
		return;
	}
	pthread_mutex_lock(&lock);
	if (atomic_load(&done)) {
		pthread_mutex_unlock(&lock);
		return;
	}
	if (!oneios_camera_photo_tone_on()) {
		atomic_store(&done, true);
		pthread_mutex_unlock(&lock);
		oneios_camera_say("photo: oneios-camera-photo-tone=0: Smart HDR's soft LTM as NRF's tuning says (it replaces the "
		                  "frames' LTM curves) and the square-root LTM tables (the zm88 photograph, darker than its preview)");
		return;
	}
	if (!runtime_found()) {
		atomic_store(&done, true);
		pthread_mutex_unlock(&lock);
		oneios_camera_say("photo: no Objective-C runtime: Smart HDR's soft LTM kept");
		return;
	}
	enabled = method_of("SoftLTM", "isHazeCorrectionEnabled:");
	for_port = method_of("SoftLTM", "isHazeCorrectionEnabledForPortType:");
	if (enabled == NULL) {
		bool say = tries++ == 0;

		pthread_mutex_unlock(&lock);
		if (say) {
			oneios_camera_say("photo: NRFV4's SoftLTM not loaded yet: Smart HDR's soft LTM is answered off when it is "
			                  "(after the Photonic engine's set-up, or with the first photograph frame)");
		}
		return;
	}
	(void)rt.set_imp(enabled, (inference_imp_t)answer_no_1);
	if (for_port != NULL) {
		(void)rt.set_imp(for_port, (inference_imp_t)answer_no_1);
	}
	atomic_store(&done, true);
	pthread_mutex_unlock(&lock);
	oneios_camera_say("photo: Smart HDR's soft LTM answered off (SoftLTM isHazeCorrectionEnabled: NO%s, try %u): NRF "
	                  "tone-maps the photograph with the frames' own LTM tables (the EV- frame's gain to the EV0 level)",
	    for_port != NULL ? ", isHazeCorrectionEnabledForPortType: NO" : "; no isHazeCorrectionEnabledForPortType:",
	    tries + 1);
}

/*
 * CMCapture's graph timeout on this machine (zm38, 2026-12-10). -[BWGraph initWithConfigurationQueuePriority:] gives
 * every graph 10 s to change state (60 s only in deferredmediad at a low QoS); -[BWGraph _graphStateTransitionTimeout]
 * turns it into the deadline of _waitForSourceNodesToStart, _waitForStartOrCommitToComplete, stop: and stopSources:,
 * and _attributeGraphTimeoutWithStopping: then traps the process to name the late node. Here a cold Photonic engine
 * setup takes 16 s (zm38: "resource coordinator ready (0, 16308 ms)"; its Metal pipelines compile 20-30 times slower
 * than an iPhone's), so the restarted cameracaptured[388] trapped (EXC_BREAKPOINT) after "Timed out while waiting on
 * graph start after waiting 10s" with the PhotonicEngine node's input not live, and the Camera lost its session.
 * Every graph now gets at least GRAPH_TIMEOUT_S (deferredmediad's own slow value): the init's answer is raised, and
 * -[BWGraph setGraphStateTransitionTimeoutSeconds:] (captureSession_stopGraph sets 30 s for a while, then restores)
 * never lowers it below that. A real hang is still caught, later. Line: once a process, "graph: ... 10 s -> 60 s".
 * Boot argument oneios-camera-graph-timeout=apple keeps CMCapture's values.
 */
#define GRAPH_TIMEOUT_S 60

static void *(*orig_graph_init)(void *, void *, long);
static void (*orig_graph_set_timeout)(void *, void *, int32_t);
static _Atomic int graph_timeout_said;

static void
hook_graph_set_timeout(void *self, void *cmd, int32_t seconds)
{
	orig_graph_set_timeout(self, cmd, seconds >= 0 && seconds < GRAPH_TIMEOUT_S ? GRAPH_TIMEOUT_S : seconds);
}

static void *
hook_graph_init(void *self, void *cmd, long priority)
{
	void *graph = orig_graph_init(self, cmd, priority);
	int32_t (*get)(void *, void *) = (int32_t (*)(void *, void *))rt.msg_send;
	int32_t seconds;

	if (graph == NULL) {
		return graph;
	}
	seconds = get(graph, rt.sel("graphStateTransitionTimeoutSeconds"));
	if (seconds >= 0 && seconds < GRAPH_TIMEOUT_S) {
		hook_graph_set_timeout(graph, rt.sel("setGraphStateTransitionTimeoutSeconds:"), seconds);
		if (graph_timeout_said++ == 0) {
			oneios_camera_say("graph: CMCapture's graph state timeout %d s -> %d s (a cold Photonic engine setup takes "
			                  "16 s here; zm38 trapped at 10 s)", (int)seconds, GRAPH_TIMEOUT_S);
		}
	}
	return graph;
}

void
oneios_camera_graph_timeout(void)
{
	static bool done;
	void *init, *set;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-graph-timeout=apple")) {
		oneios_camera_say("graph: oneios-camera-graph-timeout=apple: CMCapture's graph state timeouts kept (10 s)");
		return;
	}
	if (!runtime_found()) {
		oneios_camera_say("graph: no Objective-C runtime: CMCapture's graph state timeouts kept");
		return;
	}
	init = method_of("BWGraph", "initWithConfigurationQueuePriority:");
	set = method_of("BWGraph", "setGraphStateTransitionTimeoutSeconds:");
	if (init == NULL || set == NULL || method_of("BWGraph", "graphStateTransitionTimeoutSeconds") == NULL) {
		oneios_camera_say("graph: no BWGraph timeout methods here: CMCapture's graph state timeouts kept");
		return;
	}
	orig_graph_set_timeout = (void (*)(void *, void *, int32_t))rt.set_imp(set, (inference_imp_t)hook_graph_set_timeout);
	orig_graph_init = (void *(*)(void *, void *, long))rt.set_imp(init, (inference_imp_t)hook_graph_init);
	oneios_camera_say("graph: every BWGraph gets at least %d s to change state (CMCapture's 10 s)", GRAPH_TIMEOUT_S);
}

/*
 * cameracaptured's memory, named (zm41, 2026-12-10). The guest has 5129 MiB of RAM and GPU memory is guest RAM (each
 * blob a udmabuf over it). In PHOTO mode cameracaptured's own GPU memory went 51 -> 899 MiB in the Photonic engine's
 * setup, then 1283, 1439 and 2015 MiB (oneios-gpu-kinds: "own task 107 (2015 MiB)"; 60 blobs of 32-64 MiB), with 369
 * MiB of IOSurfaces imported and 320 MiB of the shared external memory resource; memorystatus available fell to 982
 * MiB and jetsam killed the Camera (vm-pageshortage) before any photo was asked. Those blobs are CMCapture's Metal
 * memory: FigMetalAllocator (CMImaging) backs each processor controller with one heap
 * (-[FigMetalHeapAllocator setupWithDescriptor:]: newHeapWithDescriptor: of the descriptor's memSize, wired when
 * wireMemory) or one buffer (-[FigMetalBufferAllocator setupWithDescriptor:]); its purgeResources does nothing on
 * iOS 27, so a heap holds its size for the session. The pixel buffer pools (BWPixelBufferPool, IOSurfaces) are made
 * ahead: -[BWPixelBufferPool preallocate] and preallocateWithCompletionHandler: make every buffer of the capacity
 * (CVPixelBufferPoolPreAllocate), sized for the worst case (the longest bracket, the sensor-RAW still outputs).
 *
 * Lasting lines, so that each boot names its memory (at most MEM_LINES a process, then every 32nd):
 *  - "memory: Metal heap|buffer 'LABEL' N MiB (wired): the camera's Metal allocators T MiB in K" for each allocator;
 *  - "memory: Metal texture|buffer|heap N MiB (W x H fmt F) from IMAGE+0xOFFSET" for a Metal resource of 16 MiB or
 *    more made outside an allocator, with its caller (an offset in the image, to map on the dyld cache's symbols);
 *  - "memory: pool 'NAME' WxH 'FMT' x CAP = N MiB" for each pool of 1 MiB or more;
 *  - after each Photonic engine setup, the totals ("memory: after the still processing setup: ...").
 * The cut: a pool of a photograph's buffers (10 MP and more) is not made ahead; its buffers are made when they are
 * first used, so a capacity sized for a longer bracket than ours, or for the sensor-RAW still outputs that the YUV
 * bracket never fills (BWFigVideoCaptureDevice's "%@_SensorRawBufferPool_%u", 3 x 4224x3024 Bayer), costs nothing
 * until used. The line says each pool and the MiB not made ahead. Boot argument oneios-camera-pool-ahead=1 makes them
 * ahead again (the rollback).
 */
#define MEM_LINES 200
#define MEM_BIG (16ull << 20)        /* a Metal resource said outside an allocator */
#define POOL_SAID (1ull << 20)       /* a pool said */
#define POOL_AHEAD_PIXELS 10000000ull /* a photograph's buffers: not made ahead */

typedef void (^prealloc_done_t)(int32_t);

static _Atomic int mem_lines;
static _Atomic uint64_t mem_alloc_bytes, mem_big_bytes, mem_pool_bytes, mem_not_ahead_bytes;
static _Atomic unsigned mem_allocs, mem_bigs, mem_pools, mem_not_ahead;
static _Thread_local int mem_in_allocator;
static bool mem_pools_ahead;
static void *(*mem_object_class)(void *);
static bool (*mem_responds)(void *, void *);

static int32_t (*orig_heap_setup)(void *, void *, void *);
static int32_t (*orig_mbuf_setup)(void *, void *, void *);
static void *(*orig_pool_init)(void *, void *, void *, uint64_t, void *, bool, void *, bool, bool);
static int32_t (*orig_prealloc)(void *, void *);
static void (*orig_prealloc_async)(void *, void *, void *);
static void *(*orig_dev_buffer)(void *, void *, uint64_t, uint64_t);
static void *(*orig_dev_texture)(void *, void *, void *);
static void *(*orig_dev_heap)(void *, void *, void *);

/* Whether this boot's line budget allows one more line (the first MEM_LINES, then every 32nd). */
static bool
mem_line(void)
{
	int n = mem_lines++;

	return n < MEM_LINES || n % 32 == 0;
}

static double
mib(uint64_t bytes)
{
	return (double)bytes / (1024.0 * 1024.0);
}

static bool
responds(void *obj, const char *sel)
{
	return obj != NULL && mem_object_class != NULL && mem_responds != NULL && mem_responds(mem_object_class(obj), rt.sel(sel));
}

static uint64_t
send_u64(void *obj, const char *sel)
{
	return responds(obj, sel) ? ((uint64_t (*)(void *, void *))rt.msg_send)(obj, rt.sel(sel)) : 0;
}

static void *
send_ptr(void *obj, const char *sel)
{
	return responds(obj, sel) ? ((void *(*)(void *, void *))rt.msg_send)(obj, rt.sel(sel)) : NULL;
}

static bool
send_bool(void *obj, const char *sel)
{
	return responds(obj, sel) && ((bool (*)(void *, void *))rt.msg_send)(obj, rt.sel(sel));
}

/* An NSString (toll-free a CFString) into OUT, or "?" */
static void
string_of(void *s, char *out, size_t len)
{
	if (s == NULL || !CFStringGetCString((CFStringRef)s, out, (CFIndex)len, kCFStringEncodingUTF8)) {
		snprintf(out, len, "?");
	}
}

/* Bytes per 2 pixels of a CoreVideo format (an estimate for a pool's size: planes, not padding). */
static uint64_t
bytes_per_2px(uint32_t f)
{
	switch (f) {
	case '420f': case '420v': case '&8v0': case '&8f0': return 3;
	case 'x420': case 'xf20': case '&xv0': case '&xf0': return 6;
	case 'x422': case 'xf22': case '2vuy': case 'yuvs': return 4;
	case 'x444': case 'xf44': return 12;
	case 'BGRA': case 'RGBA': case 'l10r': case 'w30r': case 'L00f': case 'R10k': return 8;
	case 'RGhA': return 16;
	case 'RGfA': return 32;
	case 'L008': case 'b08g': return 2;
	default: return 4; /* 16-bit planes: Bayer RAW, L016, half-float depth */
	}
}

/* Bytes per pixel of a Metal pixel format, by its family (an estimate: no block formats). */
static uint64_t
metal_bpp(uint64_t pf)
{
	if (pf >= 10 && pf < 20) {
		return 1;
	}
	if (pf >= 20 && pf < 50) {
		return 2;
	}
	if (pf >= 50 && pf < 100) {
		return 4;
	}
	if (pf >= 100 && pf < 120) {
		return 8;
	}
	if (pf >= 120 && pf < 130) {
		return 16;
	}
	return pf >= 500 && pf < 520 ? 2 : 4;
}

/* The caller RET as "image+0xoffset" (the dyld cache's image and the offset from its header). */
static void
caller_of(void *ret, char *out, size_t len)
{
	Dl_info info;
	const char *base;

#if __has_include(<ptrauth.h>)
	ret = ptrauth_strip(ret, ptrauth_key_return_address);
#endif
	if (ret == NULL || dladdr(ret, &info) == 0 || info.dli_fname == NULL) {
		snprintf(out, len, "%p", ret);
		return;
	}
	base = strrchr(info.dli_fname, '/');
	snprintf(out, len, "%s+0x%lx", base != NULL ? base + 1 : info.dli_fname,
	    (unsigned long)((uintptr_t)ret - (uintptr_t)info.dli_fbase));
}

static void
mem_said_allocator(const char *kind, void *desc, int32_t err)
{
	uint64_t size = send_u64(desc, "memSize"), total;
	bool wired = send_bool(desc, "wireMemory"), external = send_ptr(desc, "externalBuffer") != NULL;
	unsigned n;
	char label[96];

	if (err != 0 || external) {
		if (mem_line()) {
			string_of(send_ptr(desc, "label"), label, sizeof(label));
			oneios_camera_say("memory: Metal %s '%s' %.1f MiB %s", kind, label, mib(size),
			    err != 0 ? "FAILED" : "over an external buffer (no new memory)");
		}
		return;
	}
	total = atomic_fetch_add(&mem_alloc_bytes, size) + size;
	n = ++mem_allocs;
	if (mem_line()) {
		string_of(send_ptr(desc, "label"), label, sizeof(label));
		oneios_camera_say("memory: Metal %s '%s' %.1f MiB%s: the camera's Metal allocators %.0f MiB in %u", kind, label,
		    mib(size), wired ? " (wired)" : "", mib(total), n);
	}
}

static void mem_device_hooks(void);

static int32_t
hook_heap_setup(void *self, void *cmd, void *desc)
{
	int32_t err;

	mem_in_allocator++;
	err = orig_heap_setup(self, cmd, desc);
	mem_in_allocator--;
	mem_said_allocator("heap", desc, err);
	mem_device_hooks();
	return err;
}

static int32_t
hook_mbuf_setup(void *self, void *cmd, void *desc)
{
	int32_t err;

	mem_in_allocator++;
	err = orig_mbuf_setup(self, cmd, desc);
	mem_in_allocator--;
	mem_said_allocator("buffer", desc, err);
	mem_device_hooks();
	return err;
}

/* A big Metal resource made outside an allocator: counted, and said with its caller. */
static void
mem_said_big(const char *kind, uint64_t bytes, const char *what, void *ret)
{
	uint64_t total;
	unsigned n;
	char caller[160];

	if (mem_in_allocator > 0 || bytes < MEM_BIG) {
		return;
	}
	total = atomic_fetch_add(&mem_big_bytes, bytes) + bytes;
	n = ++mem_bigs;
	if (mem_line()) {
		caller_of(ret, caller, sizeof(caller));
		oneios_camera_say("memory: Metal %s %.1f MiB%s%s from %s: big Metal resources outside the allocators %.0f MiB in %u",
		    kind, mib(bytes), what[0] != '\0' ? " " : "", what, caller, mib(total), n);
	}
}

/*
 * The Metal device's allocations timed (2026-12-11, zm97), a lasting tool: zm97's ultra-wide switch had the runtime's
 * `GA al 162/921ms` (allocations on the client's threads) against 59/195 ms in the 10 s before it, while the hub dropped
 * 88 frames with no new buffer of its own: the new master's nodes made their textures and buffers at the switch. Every
 * buffer, texture, heap and texture over an IOSurface made on the device is counted with its time here; the lens
 * switch's line says those of its window (oneios_camera_metal_allocs). Two clock reads an allocation.
 */
static _Atomic uint64_t metal_alloc_n, metal_alloc_ns, metal_alloc_max_ns;

static void
metal_alloc_note(uint64_t from)
{
	uint64_t took = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from, max = atomic_load(&metal_alloc_max_ns);

	atomic_fetch_add(&metal_alloc_n, 1);
	atomic_fetch_add(&metal_alloc_ns, took);
	while (took > max && !atomic_compare_exchange_weak(&metal_alloc_max_ns, &max, took)) {
	}
}

/* The device's allocations so far and their time (never cleared), and the longest one since the last call (cleared). */
void
oneios_camera_metal_allocs(uint64_t *n, uint64_t *ns, uint64_t *max_ns)
{
	*n = atomic_load(&metal_alloc_n);
	*ns = atomic_load(&metal_alloc_ns);
	*max_ns = atomic_exchange(&metal_alloc_max_ns, 0);
}

static void *
hook_dev_buffer(void *self, void *cmd, uint64_t length, uint64_t options)
{
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	void *b = orig_dev_buffer(self, cmd, length, options);

	metal_alloc_note(from);

	if (b != NULL) {
		mem_said_big("buffer", length, "", __builtin_return_address(0));
	}
	return b;
}

static void *
hook_dev_texture(void *self, void *cmd, void *desc)
{
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	void *t = orig_dev_texture(self, cmd, desc);

	metal_alloc_note(from);

	if (t != NULL && mem_in_allocator == 0) {
		uint64_t w = send_u64(desc, "width"), h = send_u64(desc, "height"), d = send_u64(desc, "depth");
		uint64_t a = send_u64(desc, "arrayLength"), pf = send_u64(desc, "pixelFormat");
		uint64_t bytes = w * h * (d > 1 ? d : 1) * (a > 1 ? a : 1) * metal_bpp(pf);
		char what[64];

		snprintf(what, sizeof(what), "(%llux%llu format %llu)", (unsigned long long)w, (unsigned long long)h,
		    (unsigned long long)pf);
		mem_said_big("texture", bytes, what, __builtin_return_address(0));
	}
	return t;
}

static void *
hook_dev_heap(void *self, void *cmd, void *desc)
{
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	void *heap = orig_dev_heap(self, cmd, desc);

	metal_alloc_note(from);

	if (heap != NULL) {
		mem_said_big("heap", send_u64(desc, "size"), "", __builtin_return_address(0));
	}
	return heap;
}

/*
 * Metal textures over IOSurfaces, by kind (zm43: cameracaptured's own GPU memory grew 681 -> 2095 MiB with 32-64 MiB
 * blobs in step with the IOSurfaces it imported, while its Metal allocators held 272 MiB and no Metal resource of 16
 * MiB or more was made on the device). The runtime makes a texture over a two-plane YCbCr surface as its own
 * RGBA16Float image, converted from the planes (rt patch 0011, Buffer::new_ycbcr_texture): 8 bytes a pixel of memory of
 * its own for each such texture while it lives. Said once a kind (surface format, size, plane, texture format and size)
 * and again at 2, 4, 8, ... surfaces of it: "memory: Metal textures over IOSurfaces '420f' 4032x3024 plane 0 as format
 * 500 4032x3024 (converted: an own RGBA16Float image of 93.0 MiB each): 8 surfaces, 12 textures".
 */
#define SURF_KINDS 64
#define SURF_SEEN 4096

static void *(*orig_dev_surface_texture)(void *, void *, void *, void *, uint64_t);
static struct {
	uint32_t fourcc, w, h, plane, pf, tw, th;
	unsigned textures, surfaces;
} surf_kinds[SURF_KINDS];
static uint64_t surf_seen[SURF_SEEN]; /* kind << 40 | plane << 32 | surface ID, open addressing; 0 empty */
static unsigned surf_kind_count;
static pthread_mutex_t surf_lock = PTHREAD_MUTEX_INITIALIZER;

static uint32_t (*surf_id)(void *);
static size_t (*surf_width)(void *), (*surf_height)(void *);
static uint32_t (*surf_format)(void *);
static size_t (*surf_planes)(void *);

/* Whether KEY is new to the seen table (added then). */
static bool
surf_first(uint64_t key)
{
	uint64_t i = (key * 0x9e3779b97f4a7c15ull) >> 52;

	for (unsigned n = 0; n < SURF_SEEN; n++, i = (i + 1) % SURF_SEEN) {
		if (surf_seen[i] == key) {
			return false;
		}
		if (surf_seen[i] == 0) {
			surf_seen[i] = key;
			return true;
		}
	}
	return false;
}

static void *
hook_dev_surface_texture(void *self, void *cmd, void *desc, void *surface, uint64_t plane)
{
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	void *t = orig_dev_surface_texture(self, cmd, desc, surface, plane);
	uint32_t fourcc, w, h, pf, tw, th, id;
	unsigned k, textures = 0, surfaces = 0;
	bool say = false;

	metal_alloc_note(from);
	if (t == NULL || surface == NULL || surf_id == NULL) {
		return t;
	}
	fourcc = surf_format(surface);
	w = (uint32_t)surf_width(surface);
	h = (uint32_t)surf_height(surface);
	id = surf_id(surface);
	pf = (uint32_t)send_u64(desc, "pixelFormat");
	tw = (uint32_t)send_u64(desc, "width");
	th = (uint32_t)send_u64(desc, "height");
	pthread_mutex_lock(&surf_lock);
	for (k = 0; k < surf_kind_count; k++) {
		if (surf_kinds[k].fourcc == fourcc && surf_kinds[k].w == w && surf_kinds[k].h == h &&
		    surf_kinds[k].plane == plane && surf_kinds[k].pf == pf && surf_kinds[k].tw == tw && surf_kinds[k].th == th) {
			break;
		}
	}
	if (k == surf_kind_count && k < SURF_KINDS) {
		surf_kinds[k].fourcc = fourcc;
		surf_kinds[k].w = w;
		surf_kinds[k].h = h;
		surf_kinds[k].plane = (uint32_t)plane;
		surf_kinds[k].pf = pf;
		surf_kinds[k].tw = tw;
		surf_kinds[k].th = th;
		surf_kind_count++;
	}
	if (k < SURF_KINDS) {
		textures = ++surf_kinds[k].textures;
		if (surf_first(((uint64_t)(k + 1) << 40) | ((uint64_t)(plane & 0xff) << 32) | id)) {
			surfaces = ++surf_kinds[k].surfaces;
			say = (surfaces & (surfaces - 1)) == 0;
		}
	}
	pthread_mutex_unlock(&surf_lock);
	if (say && mem_line()) {
		/* not the one-plane views 576-579 (R10Unorm_X6, RG10Unorm_X12: an xf20 plane, held as R16Unorm / RG16Unorm,
		 * not converted; zm77 named them two-plane) */
		bool converted = pf >= 500 && pf < 630 && !(pf >= 576 && pf <= 579) && surf_planes != NULL &&
		    surf_planes(surface) >= 2;
		/* rt 0049 with oneios-ycbcr-narrow=1 (the plug-in sets METAL2VULKAN_YCBCR_NARROW=1 in this process): an 8- or
		 * 10-bit code format (RGB8_420_2P 540, RGB10_420_2P 543) is held in RGBA8Unorm / RGB10A2Unorm, 4 bytes a pixel
		 * (zm97 said 29.0 MiB RGBA16Float for 540 with narrow on: it was 14.5) */
		const char *nv = getenv("METAL2VULKAN_YCBCR_NARROW");
		bool narrow = nv != NULL && strcmp(nv, "1") == 0 && (pf == 540 || pf == 543);
		char how[112] = "";

		if (converted) {
			snprintf(how, sizeof(how), " (two-plane: the runtime converts it into an own %s image, %.1f MiB each)",
			    narrow ? (pf == 540 ? "RGBA8Unorm" : "RGB10A2Unorm") : "RGBA16Float",
			    mib((uint64_t)tw * th * (narrow ? 4 : 8)));
		}
		oneios_camera_say("memory: Metal textures over IOSurfaces '%c%c%c%c' %ux%u plane %u as format %u %ux%u%s: %u "
		                  "surfaces, %u textures", (fourcc >> 24) & 0xff, (fourcc >> 16) & 0xff, (fourcc >> 8) & 0xff,
		    fourcc & 0xff, w, h, (unsigned)plane, pf, tw, th, how, surfaces, textures);
	}
	return t;
}

/* The Metal device's own allocations, hooked once the first allocator has set up (its device then exists). */
static void
mem_device_hooks(void)
{
	static _Atomic bool done;
	void *(*create)(void);
	void *device, *cls, *m;

	if (atomic_exchange(&done, true)) {
		return;
	}
	create = (void *(*)(void))dlsym(RTLD_DEFAULT, "MTLCreateSystemDefaultDevice");
	device = create != NULL ? create() : NULL;
	cls = device != NULL ? mem_object_class(device) : NULL;
	if (cls == NULL) {
		oneios_camera_say("memory: no Metal device: big Metal resources outside the allocators not said");
		return;
	}
	if ((m = rt.instance_method(cls, rt.sel("newBufferWithLength:options:"))) != NULL) {
		orig_dev_buffer = (void *(*)(void *, void *, uint64_t, uint64_t))rt.set_imp(m, (inference_imp_t)hook_dev_buffer);
	}
	if ((m = rt.instance_method(cls, rt.sel("newTextureWithDescriptor:"))) != NULL) {
		orig_dev_texture = (void *(*)(void *, void *, void *))rt.set_imp(m, (inference_imp_t)hook_dev_texture);
	}
	if ((m = rt.instance_method(cls, rt.sel("newHeapWithDescriptor:"))) != NULL) {
		orig_dev_heap = (void *(*)(void *, void *, void *))rt.set_imp(m, (inference_imp_t)hook_dev_heap);
	}
	surf_id = (uint32_t (*)(void *))dlsym(RTLD_DEFAULT, "IOSurfaceGetID");
	surf_width = (size_t (*)(void *))dlsym(RTLD_DEFAULT, "IOSurfaceGetWidth");
	surf_height = (size_t (*)(void *))dlsym(RTLD_DEFAULT, "IOSurfaceGetHeight");
	surf_format = (uint32_t (*)(void *))dlsym(RTLD_DEFAULT, "IOSurfaceGetPixelFormat");
	surf_planes = (size_t (*)(void *))dlsym(RTLD_DEFAULT, "IOSurfaceGetPlaneCount");
	if (surf_id == NULL || surf_width == NULL || surf_height == NULL || surf_format == NULL) {
		surf_id = NULL;
	} else if ((m = rt.instance_method(cls, rt.sel("newTextureWithDescriptor:iosurface:plane:"))) != NULL) {
		orig_dev_surface_texture = (void *(*)(void *, void *, void *, void *, uint64_t))rt.set_imp(
		    m, (inference_imp_t)hook_dev_surface_texture);
	}
	oneios_camera_say("memory: Metal resources of %llu MiB or more made outside the allocators are said (buffers %s, "
	                  "textures %s, heaps %s; textures over IOSurfaces %s)", (unsigned long long)(MEM_BIG >> 20), orig_dev_buffer != NULL ? "yes" : "no",
	    orig_dev_texture != NULL ? "yes" : "no", orig_dev_heap != NULL ? "yes" : "no", orig_dev_surface_texture != NULL ? "yes" : "no");
}

/* A pool's dimensions, format and capacity, from its video format FORMAT. */
static uint64_t
pool_bytes(void *format, uint64_t capacity, uint64_t *w, uint64_t *h, uint32_t *pf)
{
	*w = send_u64(format, "width") & 0xffffffffu;
	*h = send_u64(format, "height") & 0xffffffffu;
	*pf = (uint32_t)send_u64(format, "pixelFormat");
	return *w * *h * bytes_per_2px(*pf) / 2 * (capacity & 0xffffffffu);
}

/*
 * Pool capacities cut where CMCapture sizes a pool for a path this device does not take (zm43's inventory, PHOTO graph).
 * A pool's capacity is its MinimumBufferCount (with MaximumBufferAge 0 every buffer it ever made stays), its
 * back-pressure semaphore and what preallocate makes; a pool of a path that runs keeps its count. Each cut is said once
 * a pool: "memory: pool 'NAME' WxH 'FMT' capacity A -> B (N MiB less at most): WHY". Boot argument
 * oneios-camera-pool-caps=0 keeps every capacity CMCapture asks (the rollback).
 */
static const struct {
	const char *name;  /* the pool's name, or its end when it starts with '*' */
	unsigned capacity; /* at most this */
	const char *why;
} pool_caps[] = {
	/* The soft ISP renders a RAW frame into these; the bracket is YUV on StillImage (oneios_camera_photo_yuv_bracket),
	 * so it gets none. Kept, not removed: NRF's setup needs the soft ISP (zm36). */
	{ "YUV SoftISP output pool", 2, "the soft ISP gets no RAW frame from the YUV bracket" },
	{ "SoftISP output pool (b64h)", 2, "the soft ISP gets no RAW frame from the YUV bracket" },
	{ "PhotonicEngine:DemosaicedRaw", 1, "no RAW frame to demosaic with the YUV bracket" },
	/* Deep Fusion is answered off (oneios_camera_photo_without_ane). */
	{ "DeepFusion deferred synthetic intermediate pool", 1, "Deep Fusion is answered off" },
	{ "DeepFusion deferred fusion map pool", 1, "Deep Fusion is answered off" },
	{ "Deep Fusion synthetic intermediate pool", 1, "Deep Fusion is answered off" },
	{ "Deep Fusion synthetic fusion map pool", 1, "Deep Fusion is answered off" },
	/* The stream's still frames: the plug-in fills StillImage from a pool of its own ("a pool of ours"), and the
	 * bracket asks 4 frames there. */
	{ "*_StillImage_BufferPool", 4, "the bracket asks 4 frames on StillImage" },
	/* The stitched preview: CMCapture's own choice for this node in the movie graph is 10. */
	{ "BWPreviewStitcherNode:PrimaryFormat", 10, "the preview stitcher's movie-graph count" },
};
static bool pool_caps_off;
static _Atomic uint64_t mem_pool_live_bytes, mem_pool_cut_bytes;
static _Atomic unsigned mem_pool_live, mem_pool_cuts;
static void (*orig_pool_dealloc)(void *, void *);
#define LIVE_POOLS 256
static struct {
	void *pool;
	uint64_t bytes;
} live_pools[LIVE_POOLS];
static pthread_mutex_t live_pools_lock = PTHREAD_MUTEX_INITIALIZER;

static unsigned
pool_cap(const char *label, unsigned capacity, const char **why)
{
	size_t n = strlen(label);

	if (pool_caps_off) {
		return capacity;
	}
	for (size_t i = 0; i < sizeof(pool_caps) / sizeof(pool_caps[0]); i++) {
		const char *c = pool_caps[i].name;
		bool match = c[0] == '*' ? n >= strlen(c + 1) && strcmp(label + n - strlen(c + 1), c + 1) == 0 :
		                           strcmp(label, c) == 0;

		if (match && capacity > pool_caps[i].capacity) {
			*why = pool_caps[i].why;
			return pool_caps[i].capacity;
		}
	}
	return capacity;
}

/*
 * The size CMCapture gives a photograph's frames on each port (2026-12-10, zm53). The graph makes the StillImage
 * output's pool, "<port>_StillImage_BufferPool" (the port type without "PortType": "Back", "BackSuperWide"), at the
 * still size it chose: 4032x3024 for the Back Camera's Photo format, whose sensor is 4224x3024, and 3352x1886 or
 * 3072x1728 for a 16:9 picture. NRF's registration engine is set up for that size (its "Still Image Filter Processing
 * Pool" is 2016x1512, half of it); the stream's StillImage configuration names no pool, so the plug-in fills a pool of
 * its own and sizes it from this record (oneios_camera_still_pool_size), in the pool's pixel format too (zm56: NRF
 * downsamples the registration input of 10-bit frames only). The newest pool of each port is kept.
 */
#define STILL_POOLS 8
static struct {
	char port[48];
	uint32_t w, h, pf;
} still_pools[STILL_POOLS];
static pthread_mutex_t still_pools_lock = PTHREAD_MUTEX_INITIALIZER;
static const char still_pool_end[] = "_StillImage_BufferPool";

static void
still_pool_seen(const char *label, uint64_t w, uint64_t h, uint32_t pf)
{
	size_t n = strlen(label), e = sizeof(still_pool_end) - 1, port_n;
	unsigned slot = STILL_POOLS;

	if (n <= e || strcmp(label + n - e, still_pool_end) != 0 || w == 0 || h == 0 || w > 16384 || h > 16384) {
		return;
	}
	port_n = n - e < sizeof(still_pools[0].port) ? n - e : sizeof(still_pools[0].port) - 1;
	pthread_mutex_lock(&still_pools_lock);
	for (unsigned i = 0; i < STILL_POOLS; i++) {
		if (strncmp(still_pools[i].port, label, port_n) == 0 && still_pools[i].port[port_n] == '\0') {
			slot = i;
			break;
		}
		if (slot == STILL_POOLS && still_pools[i].port[0] == '\0') {
			slot = i;
		}
	}
	if (slot < STILL_POOLS) {
		memcpy(still_pools[slot].port, label, port_n);
		still_pools[slot].port[port_n] = '\0';
		still_pools[slot].w = (uint32_t)w, still_pools[slot].h = (uint32_t)h;
		still_pools[slot].pf = pf;
	}
	pthread_mutex_unlock(&still_pools_lock);
}

bool
oneios_camera_still_pool_size(const char *port, int *w, int *h, uint32_t *pf)
{
	bool found = false;

	if (port == NULL || port[0] == '\0') {
		return false;
	}
	pthread_mutex_lock(&still_pools_lock);
	for (unsigned i = 0; i < STILL_POOLS && !found; i++) {
		if (strcmp(still_pools[i].port, port) == 0) {
			*w = (int)still_pools[i].w, *h = (int)still_pools[i].h;
			*pf = still_pools[i].pf;
			found = true;
		}
	}
	pthread_mutex_unlock(&still_pools_lock);
	return found;
}

static void *
hook_pool_init(void *self, void *cmd, void *format, uint64_t capacity, void *name, bool client, void *pool, bool bp,
    bool report)
{
	uint64_t w, h, bytes, total, asked = capacity & 0xffffffffu;
	uint32_t pf;
	unsigned n, cap = (unsigned)asked;
	const char *why = NULL;
	char label[96];
	void *p;

	string_of(name, label, sizeof(label));
	if (!client) {
		cap = pool_cap(label, (unsigned)asked, &why);
	}
	p = orig_pool_init(self, cmd, format, why != NULL ? cap : capacity, name, client, pool, bp, report);
	if (p == NULL || client) {
		return p;
	}
	bytes = pool_bytes(format, cap, &w, &h, &pf);
	still_pool_seen(label, w, h, pf);
	total = atomic_fetch_add(&mem_pool_bytes, bytes) + bytes;
	pthread_mutex_lock(&live_pools_lock);
	for (unsigned i = 0; i < LIVE_POOLS; i++) {
		if (live_pools[i].pool == NULL) {
			live_pools[i].pool = p;
			live_pools[i].bytes = bytes;
			atomic_fetch_add(&mem_pool_live_bytes, bytes);
			++mem_pool_live;
			break;
		}
	}
	pthread_mutex_unlock(&live_pools_lock);
	n = ++mem_pools;
	if (why != NULL) {
		uint64_t less = pool_bytes(format, asked, &w, &h, &pf) - bytes;

		atomic_fetch_add(&mem_pool_cut_bytes, less);
		++mem_pool_cuts;
		if (mem_line()) {
			oneios_camera_say("memory: pool '%s' %llux%llu '%c%c%c%c' capacity %u -> %u (%.1f MiB less at most%s): %s "
			                  "(oneios-camera-pool-caps=0 keeps it)", label, (unsigned long long)w, (unsigned long long)h,
			    (pf >> 24) & 0xff, (pf >> 16) & 0xff, (pf >> 8) & 0xff, pf & 0xff, (unsigned)asked, cap, mib(less),
			    bp ? ", back-pressured" : "", why);
		}
	}
	if (bytes >= POOL_SAID && mem_line()) {
		oneios_camera_say("memory: pool '%s' %llux%llu '%c%c%c%c' x %u = %.1f MiB%s: the pools %.0f MiB in %u, %.0f MiB "
		                  "in %u live", label, (unsigned long long)w, (unsigned long long)h, (pf >> 24) & 0xff,
		    (pf >> 16) & 0xff, (pf >> 8) & 0xff, pf & 0xff, cap, mib(bytes), bp ? " (back-pressured)" : "", mib(total), n,
		    mib(mem_pool_live_bytes), (unsigned)mem_pool_live);
	}
	return p;
}

/* A pool gone: out of the live total (its graph torn down). */
static void
hook_pool_dealloc(void *self, void *cmd)
{
	pthread_mutex_lock(&live_pools_lock);
	for (unsigned i = 0; i < LIVE_POOLS; i++) {
		if (live_pools[i].pool == self) {
			atomic_fetch_sub(&mem_pool_live_bytes, live_pools[i].bytes);
			--mem_pool_live;
			live_pools[i].pool = NULL;
			break;
		}
	}
	pthread_mutex_unlock(&live_pools_lock);
	orig_pool_dealloc(self, cmd);
}

/* Whether the pool SELF is not made ahead (a photograph's buffers); said with the MiB it leaves to first use. */
static bool
pool_not_ahead(void *self)
{
	uint64_t w, h, bytes, total;
	uint32_t pf;
	void *format = send_ptr(self, "videoFormat");

	if (mem_pools_ahead || format == NULL) {
		return false;
	}
	bytes = pool_bytes(format, send_u64(self, "capacity"), &w, &h, &pf);
	if (w * h < POOL_AHEAD_PIXELS) {
		return false;
	}
	total = atomic_fetch_add(&mem_not_ahead_bytes, bytes) + bytes;
	++mem_not_ahead;
	if (mem_line()) {
		oneios_camera_say("memory: a pool of %llux%llu '%c%c%c%c' x %u not made ahead (%.1f MiB; %.0f MiB so far): its "
		                  "buffers are made when used (oneios-camera-pool-ahead=1 makes them ahead)",
		    (unsigned long long)w, (unsigned long long)h, (pf >> 24) & 0xff, (pf >> 16) & 0xff, (pf >> 8) & 0xff,
		    pf & 0xff, (unsigned)send_u64(self, "capacity"), mib(bytes), mib(total));
	}
	return true;
}

static int32_t
hook_prealloc(void *self, void *cmd)
{
	return pool_not_ahead(self) ? 0 : orig_prealloc(self, cmd);
}

static void
hook_prealloc_async(void *self, void *cmd, void *handler)
{
	prealloc_done_t done;

	if (!pool_not_ahead(self)) {
		orig_prealloc_async(self, cmd, handler);
		return;
	}
	if (handler == NULL) {
		return;
	}
	/* as the original: the handler on a global queue, with 0 (no error) */
	done = (prealloc_done_t)_Block_copy(handler);
	dispatch_async(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^{
		done(0);
		_Block_release(done);
	});
}

/* Said after each setup of the Photonic engine's resource coordinator (hook_setup_resources). */
static void
mem_said_totals(void)
{
	if (mem_line()) {
		oneios_camera_say("memory: after the still processing setup: Metal allocators %.0f MiB in %u, big Metal "
		                  "resources outside them %.0f MiB in %u, pools %.0f MiB in %u live (%.0f MiB in %u made in all; "
		                  "%.0f MiB in %u not made ahead; capacities cut in %u pools, %.0f MiB less at most)",
		    mib(mem_alloc_bytes), (unsigned)mem_allocs, mib(mem_big_bytes), (unsigned)mem_bigs,
		    mib(mem_pool_live_bytes), (unsigned)mem_pool_live, mib(mem_pool_bytes), (unsigned)mem_pools,
		    mib(mem_not_ahead_bytes), (unsigned)mem_not_ahead, (unsigned)mem_pool_cuts, mib(mem_pool_cut_bytes));
	}
}

void
oneios_camera_memory(void)
{
	static bool done;
	void *m;
	int hooked = 0;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (!runtime_found()) {
		oneios_camera_say("memory: no Objective-C runtime: the camera's memory not said");
		return;
	}
	mem_object_class = (void *(*)(void *))dlsym(RTLD_DEFAULT, "object_getClass");
	mem_responds = (bool (*)(void *, void *))dlsym(RTLD_DEFAULT, "class_respondsToSelector");
	if (mem_object_class == NULL || mem_responds == NULL) {
		oneios_camera_say("memory: no object_getClass here: the camera's memory not said");
		return;
	}
	mem_pools_ahead = oneios_camera_boot_arg("oneios-camera-pool-ahead=1");
	pool_caps_off = oneios_camera_boot_arg("oneios-camera-pool-caps=0");
	if ((m = method_of("FigMetalHeapAllocator", "setupWithDescriptor:")) != NULL) {
		orig_heap_setup = (int32_t (*)(void *, void *, void *))rt.set_imp(m, (inference_imp_t)hook_heap_setup);
		hooked++;
	}
	if ((m = method_of("FigMetalBufferAllocator", "setupWithDescriptor:")) != NULL) {
		orig_mbuf_setup = (int32_t (*)(void *, void *, void *))rt.set_imp(m, (inference_imp_t)hook_mbuf_setup);
		hooked++;
	}
	m = method_of("BWPixelBufferPool", "initWithVideoFormat:capacity:name:clientProvidesPool:memoryPool:"
	                                   "providesBackPressure:reportSlowBackPressureAllocations:");
	if (m != NULL) {
		orig_pool_init = (void *(*)(void *, void *, void *, uint64_t, void *, bool, void *, bool, bool))rt.set_imp(
		    m, (inference_imp_t)hook_pool_init);
		hooked++;
	}
	if ((m = method_of("BWPixelBufferPool", "dealloc")) != NULL) {
		orig_pool_dealloc = (void (*)(void *, void *))rt.set_imp(m, (inference_imp_t)hook_pool_dealloc);
		hooked++;
	}
	if ((m = method_of("BWPixelBufferPool", "preallocate")) != NULL) {
		orig_prealloc = (int32_t (*)(void *, void *))rt.set_imp(m, (inference_imp_t)hook_prealloc);
		hooked++;
	}
	if ((m = method_of("BWPixelBufferPool", "preallocateWithCompletionHandler:")) != NULL) {
		orig_prealloc_async = (void (*)(void *, void *, void *))rt.set_imp(m, (inference_imp_t)hook_prealloc_async);
		hooked++;
	}
	oneios_camera_say("memory: the camera's Metal allocators and pixel buffer pools are said (%d of 6 hooks); a "
	                  "photograph's pools (%llu MP and more) %s; pool capacities %s",
	    hooked, POOL_AHEAD_PIXELS / 1000000ull,
	    mem_pools_ahead ? "made ahead (oneios-camera-pool-ahead=1)" : "made when used, not ahead",
	    pool_caps_off ? "as CMCapture asks (oneios-camera-pool-caps=0)" : "cut for the paths not taken here");
}
