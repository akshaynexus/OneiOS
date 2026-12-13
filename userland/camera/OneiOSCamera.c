/*
 * SPDX-License-Identifier: MIT
 *
 * OneiOSCamera: the capture plug-in's log, off switch and load report. The plug-in is one dylib that iOS 27's
 * CMCapture loads itself, as /System/Library/MediaCapture/H9ISP.mediacapture, when its probe finds the kernel's
 * AppleH9CamIn (drivers/camera/OneiOSCameraService.cpp; README.md has the whole route). The device it makes:
 * OneiOSCaptureDevice.c.
 *
 * Before 2026-11-12 this file replaced +[BWFigCaptureDeviceVendor sharedCaptureDeviceVendor] (HakiOS's route on
 * iOS 16, where nothing loaded a plug-in by itself). iOS 27 does not need that: the vendor takes the create function
 * from the plug-in it loads (FigCaptureGetCaptureDeviceCreateFunction). The only CMCapture overrides installed here
 * are the ANE-only SmartStyle/TextureStyle capability gates (oneios_camera_disable_ane_smartstyle), because V54's
 * sealed AVCaptureSession.plist enables SmartStyleRenderingVersion=1 / SmartStyleRenderingSupported=true and causes
 * FigCaptureCameraSourcePipeline to attach BWSmartStyleLearningNode, which fails _initVMRefinerInference with
 * preparationStatus=-31701 (no Apple Neural Engine on Galaxy S24 Ultra).
 *
 * Files it reads: /private/var/oneios/camera/off (exists: no device). Log: oneios_camera_say().
 */
#include <CoreFoundation/CoreFoundation.h>
#include <CoreMedia/CoreMedia.h>
#include <CoreVideo/CoreVideo.h>
#include <IOSurface/IOSurfaceRef.h>
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <mach/mach.h>
#include <os/log.h>
#include <pthread.h>
#include <ptrauth.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <time.h>
#include <unistd.h>
#include "OneiOSCamera.h"
#include "oneios_camera_formats.h"
#include "oneios_camera_lanes.h"

#define OFF_FILE "/private/var/oneios/camera/off"
#define LOG_FILE "/private/var/oneios/log/camera.log"

void
oneios_camera_say(const char *fmt, ...)
{
	static int console = -2;
	static bool log_denied;
	char line[512];
	va_list ap;
	int n;
	FILE *f;

	n = snprintf(line, sizeof(line), "ONEIOS CAMERA: ios: %s[%d]: ", getprogname(), (int)getpid());
	va_start(ap, fmt);
	vsnprintf(line + n, sizeof(line) - (size_t)n - 1, fmt, ap);
	va_end(ap);
	os_log(OS_LOG_DEFAULT, "%{public}s", line);
	if (console == -2) {
		console = open("/dev/console", O_WRONLY | O_NOCTTY | O_CLOEXEC);
	}
	n = (int)strlen(line);
	line[n++] = '\n';
	line[n] = 0;
	if (console >= 0) {
		(void)write(console, line, (size_t)n);
	}
#ifdef ONEIOS_CAMERA_SAY_STDERR
	(void)write(2, line, (size_t)n);        /* the host tests */
#endif
	if (!log_denied) {
		if ((f = fopen(LOG_FILE, "a")) != NULL) {
			fputs(line, f);
			fclose(f);
		} else if (errno == EPERM || errno == EACCES) {
			log_denied = true;
		}
	}
}

bool
oneios_camera_off(void)
{
	static bool said;
	bool off = access(OFF_FILE, F_OK) == 0;

	if (off && !said) {
		said = true;
		oneios_camera_say("%s exists: off, no device", OFF_FILE);
	}
	return off;
}

typedef void (*oneios_objc_imp_t)(void);

static int
oneios_ret_zero_int(void *self, void *cmd)
{
	(void)self;
	(void)cmd;
	return 0;
}

static bool
oneios_ret_false_bool(void *self, void *cmd)
{
	(void)self;
	(void)cmd;
	return false;
}

static void *
oneios_ret_nil(void *self, void *cmd)
{
	(void)self;
	(void)cmd;
	return NULL;
}

/*
 * Whether the guest's boot arguments name ARG. The whole kern.bootargs is read: OneiOS's are longer than 1024 bytes
 * (1129 in zm16, 2026-12-10), and a 1024-byte buffer made sysctlbyname fail with ENOMEM, so every camera switch
 * (oneios-camera-lenses, -notify, -smartstyle, -trace) was silently ignored.
 */
static char boot_args[8192];
static bool boot_args_read;
static pthread_once_t boot_args_once = PTHREAD_ONCE_INIT;

static void
boot_args_load(void)
{
	size_t size = sizeof(boot_args) - 1;

	boot_args_read = sysctlbyname("kern.bootargs", boot_args, &size, NULL, 0) == 0;
	if (!boot_args_read) {
		oneios_camera_say("kern.bootargs: %s: the camera switches are off", strerror(errno));
	}
}

bool
oneios_camera_boot_arg(const char *arg)
{
	pthread_once(&boot_args_once, boot_args_load);
	return boot_args_read && strstr(boot_args, arg) != NULL;
}

bool
oneios_camera_ahead_off(void)
{
	static _Atomic int off = -1;
	int was = atomic_load(&off);

	if (was < 0) {
		was = oneios_camera_boot_arg("oneios-camera-ahead=0");
		if (atomic_exchange(&off, was) < 0 && was) {
			oneios_camera_say("oneios-camera-ahead=0: nothing made or wired ahead: the photograph's buffers at the shutter "
			    "(as oneios-camera-still-early=0), no Live Photo reserve (as oneios-camera-live-reserve=0), the JPEG lanes' "
			    "copies not wired");
		}
	}
	return was != 0;
}

/* The number after PREFIX (e.g. "oneios-camera-jpeg-quality=") in the boot arguments: true and *VALUE when one is there. */
static bool
boot_arg_number(const char *prefix, unsigned long *value)
{
	const char *at;
	char *end;

	pthread_once(&boot_args_once, boot_args_load);
	if (!boot_args_read || (at = strstr(boot_args, prefix)) == NULL) {
		return false;
	}
	at += strlen(prefix);
	if (*at < '0' || *at > '9') {
		return false;
	}
	*value = strtoul(at, &end, 10);
	return end != at;
}

static bool
smartstyle_forced_on(void)
{
	return oneios_camera_boot_arg("oneios-camera-smartstyle=1");
}

/*
 * Disable ANE-dependent SmartStyle / TextureStyle capability getters in CMCapture inside cameracaptured.
 *
 * Boot13 (iOS 27.2.1 24B156 on S24 Ultra) showed FigCaptureCameraSourcePipeline passing BWMultiStreamCameraSourceNode
 * on both Back (format 19) and Front (format 34), then failing graph build 188/188 times inside
 * BWSmartStyleLearningNode._initVMRefinerInference (BWInferenceTypeVMRefiner preparationStatus=-31701 ->
 * BWSmartStyleLearningNode.m:476 err=-12780 -> FigCaptureCameraSourcePipeline.m:8833/8173/6465/583 err=-12786)
 * because S24 Ultra has no Apple Neural Engine (ANEServicesDeviceOpen failed: 0x8).
 *
 * V54's sealed AVCaptureSession.plist sets SmartStyleRenderingVersion=1 and SmartStyleRenderingSupported=true with no
 * FigCaptureStream/FigCaptureDevice property override. Replacing these capability getters via libobjc (resolved through
 * dlsym so no extra link dependency is added) causes _captureSession_buildGraphWithConfiguration and
 * _captureSession_createCameraSourcePipelineConfigurationFromParsedConfiguration to leave smartStyleLearningEnabled=NO
 * (skipping BWSmartStyleLearningNode, BWSmartStyleApplyNode, and PhotonicEngine SmartStyle renderers) while keeping
 * Photo/Video preview and still capture working on both rear and front cameras.
 */
void
oneios_camera_disable_ane_smartstyle(void)
{
	static bool done;
	void *(*fn_get_class)(const char *);
	void *(*fn_sel_reg)(const char *);
	void *(*fn_get_method)(void *, void *);
	oneios_objc_imp_t (*fn_set_imp)(void *, oneios_objc_imp_t);
	static const struct {
		const char *cls;
		const char *sel;
		bool is_int;
	} hooks[] = {
		{ "FigCaptureSourceCommonSettings", "smartStyleRenderingVersion", true },
		{ "FigCaptureSourceCommonSettings", "textureStyleRenderingVersion", true },
		{ "FigCaptureSourceVideoFormat", "isSmartStyleRenderingSupported", false },
		{ "FigCaptureSourceVideoFormat", "isTextureStyleSupported", false },
		{ "FigCaptureSessionConfiguration", "smartStyleRenderingEnabled", false },
		{ "FigCaptureSessionConfiguration", "smartStyleReversibilityEnabled", false },
		{ "FigCaptureSessionConfiguration", "textureStyleEnabled", false },
		{ "FigCaptureSessionParsedConfiguration", "smartStyleRenderingEnabled", false },
		{ "FigCaptureSessionParsedConfiguration", "smartStyleReversibilityEnabled", false },
		{ "FigCaptureSessionParsedConfiguration", "textureStyleEnabled", false },
	};
	unsigned patched = 0;

	if (done || oneios_camera_off() || smartstyle_forced_on()) {
		return;
	}
	fn_get_class = dlsym(RTLD_DEFAULT, "objc_getClass");
	fn_sel_reg = dlsym(RTLD_DEFAULT, "sel_registerName");
	fn_get_method = dlsym(RTLD_DEFAULT, "class_getInstanceMethod");
	fn_set_imp = dlsym(RTLD_DEFAULT, "method_setImplementation");
	if (fn_get_class == NULL || fn_sel_reg == NULL || fn_get_method == NULL || fn_set_imp == NULL) {
		return;
	}
	for (size_t i = 0; i < sizeof(hooks) / sizeof(hooks[0]); i++) {
		void *cls = fn_get_class(hooks[i].cls);
		void *sel;
		void *m;

		if (cls == NULL) {
			continue;
		}
		sel = fn_sel_reg(hooks[i].sel);
		m = sel != NULL ? fn_get_method(cls, sel) : NULL;
		if (m != NULL) {
			(void)fn_set_imp(m, hooks[i].is_int ? (oneios_objc_imp_t)oneios_ret_zero_int
			                                    : (oneios_objc_imp_t)oneios_ret_false_bool);
			patched++;
		}
	}
	if (patched > 0) {
		done = true;
		oneios_camera_say("smartstyle: disabled ANE-only SmartStyle/TextureStyle on no-ANE host (%u/%zu methods)",
		    patched, sizeof(hooks) / sizeof(hooks[0]));
	}
}

/*
 * The graph's format failures, named (a lasting log, only on failure). Boot 15c: once the stream listed
 * SceneClassifierVersion, every graph build still failed -16401 at BWGraph.m:1395, which is -[BWGraph
 * commitConfigurationWithID:error:] after -[BWGraph _resolveFormats:]: one -[BWNodeConnection
 * resolveCommonBufferFormat] answered NO (no format both of its ends accept) and CMCapture logs nothing about which.
 * The wrappers below keep CMCapture's answers unchanged; when a connection fails they log its two nodes, its media
 * type and, from +[BWVideoFormat formatByResolvingRequirements:printErrors:] calls inside it that came back nil, the
 * requirements that could not be met (pixel formats, sizes, alignments). At most FORMAT_FAILURE_LOGS failures per
 * process: the camera app retries a failed graph about 100 times a session.
 */
#define FORMAT_FAILURE_LOGS 8
#define DESCRIPTION_MAX 1400

struct objc_fns {
	void *(*get_class)(const char *);
	void *(*sel)(const char *);
	void *(*instance_method)(void *, void *);
	void *(*class_method)(void *, void *);
	oneios_objc_imp_t (*set_imp)(void *, oneios_objc_imp_t);
	bool (*responds)(void *, void *);
	void *(*object_class)(void *);
	void *(*pool_push)(void);
	void (*pool_pop)(void *);
	void *msg_send;
};

static struct objc_fns objc;
static bool (*orig_resolve_common)(void *, void *);
static void *(*orig_format_by_resolving)(void *, void *, void *, bool);
static _Thread_local int resolving_depth;
static _Thread_local char unmet[DESCRIPTION_MAX];
static int format_failures;

/* [obj sel], or NULL when obj is nil or does not answer sel. */
static void *
send0(void *obj, const char *sel_name)
{
	void *sel = objc.sel(sel_name);

	if (obj == NULL || sel == NULL || !objc.responds(objc.object_class(obj), sel)) {
		return NULL;
	}
	return ((void *(*)(void *, void *))objc.msg_send)(obj, sel);
}

/* [[obj description] UTF8String] (or [obj sel] first) copied into out, "nil" for none; whitespace runs folded. */
static const char *
describe(void *obj, const char *sel_name, char *out, size_t size)
{
	void *value = sel_name != NULL ? send0(obj, sel_name) : obj;
	void *text = send0(value, "description");
	const char *utf8 = send0(text, "UTF8String");
	size_t n = 0;
	bool space = false;

	if (size == 0) {
		return out;
	}
	if (utf8 == NULL) {
		utf8 = value == NULL ? "nil" : "?";
	}
	for (; *utf8 != 0 && n + 1 < size; utf8++) {
		bool ws = *utf8 == ' ' || *utf8 == '\n' || *utf8 == '\t';

		if (ws && space) {
			continue;
		}
		out[n++] = ws ? ' ' : *utf8;
		space = ws;
	}
	out[n] = 0;
	return out;
}

/* [obj sel] for a selector that returns a FourCharCode (BWNodeOutput mediaType: 'vide', not an object; Boot 15e
 * crashed cameracaptured by asking that number for its description), as its four letters; "????" when unanswered. */
static const char *
fourcc(void *obj, const char *sel_name, char out[8])
{
	void *sel = objc.sel(sel_name);
	uint32_t v;

	if (obj == NULL || sel == NULL || !objc.responds(objc.object_class(obj), sel)) {
		return strcpy(out, "????");
	}
	v = ((uint32_t (*)(void *, void *))objc.msg_send)(obj, sel);
	for (int i = 0; i < 4; i++) {
		char c = (char)(v >> (24 - 8 * i));

		out[i] = c >= 0x20 && c < 0x7f ? c : '.';
	}
	out[4] = 0;
	return out;
}

/* A long text over several lines of the log (oneios_camera_say keeps 512 bytes a line). */
static void
say_long(const char *label, const char *text)
{
	const size_t piece = 360;
	size_t len = strlen(text);
	size_t parts = len == 0 ? 1 : (len + piece - 1) / piece;

	for (size_t part = 0; part < parts; part++) {
		size_t at = part * piece;
		size_t n = len - at < piece ? len - at : piece;

		oneios_camera_say("format: %s [%zu/%zu] %.*s", label, part + 1, parts, (int)n, text + at);
	}
}

/* The nodes behind a passthrough "to" node, whose input requirements its own input carries (Boot 15g: the Still Image
 * Coordinator's input said "any" while the unmet set held a [bxc8, bvc8] requirement from further down). Each output
 * in passthrough mode is followed through its connection to the next node, up to 4 deep and 4 outputs a node:
 * "format: downstream D <node> input requires ...". Only on a failure, under FORMAT_FAILURE_LOGS. */
static void
say_downstream(void *node, int depth)
{
	void *outputs = send0(node, "outputs");
	void *at = objc.sel("objectAtIndex:");
	size_t count = (size_t)(uintptr_t)send0(outputs, "count");
	char text[DESCRIPTION_MAX], label[32];

	if (outputs == NULL || at == NULL || depth > 4 || !objc.responds(objc.object_class(outputs), at)) {
		return;
	}
	for (size_t i = 0; i < count && i < 4; i++) {
		void *output = ((void *(*)(void *, void *, size_t))objc.msg_send)(outputs, at, i);
		void *config = send0(output, "primaryMediaConfiguration");
		void *input = send0(send0(output, "connection"), "input");
		void *next = send0(input, "node");

		if ((int)(intptr_t)send0(config, "passthroughMode") == 0 || next == NULL) {
			continue;
		}
		snprintf(label, sizeof(label), "downstream %d", depth);
		say_long(label, describe(next, NULL, text, sizeof(text)));
		snprintf(label, sizeof(label), "downstream %d input requires", depth);
		say_long(label, describe(input, "formatRequirements", text, sizeof(text)));
		say_downstream(next, depth + 1);
	}
}

static void *
hook_format_by_resolving(void *cls, void *cmd, void *requirements, bool print_errors)
{
	void *format = orig_format_by_resolving(cls, cmd, requirements, print_errors);

	if (format == NULL && resolving_depth > 0) {
		describe(requirements, NULL, unmet, sizeof(unmet));
	}
	return format;
}

static bool
hook_resolve_common(void *self, void *cmd)
{
	bool ok;

	resolving_depth++;
	if (resolving_depth == 1) {
		unmet[0] = 0;
	}
	ok = orig_resolve_common(self, cmd);
	resolving_depth--;
	if (!ok && resolving_depth == 0 && format_failures < FORMAT_FAILURE_LOGS) {
		void *pool = objc.pool_push != NULL ? objc.pool_push() : NULL;
		char from[DESCRIPTION_MAX], to[DESCRIPTION_MAX], media[8];
		void *output = send0(self, "output");
		void *input = send0(self, "input");

		format_failures++;
		oneios_camera_say("format: connection %d of this process found no common format (graph -16401): media %s",
		    format_failures, fourcc(output, "mediaType", media));
		say_long("from", describe(send0(output, "node"), NULL, from, sizeof(from)));
		say_long("to", describe(send0(input, "node"), NULL, to, sizeof(to)));
		say_long("output requires", describe(output, "formatRequirements", from, sizeof(from)));
		say_long("input requires", describe(input, "formatRequirements", to, sizeof(to)));
		if (unmet[0] != 0) {
			say_long("unmet together", unmet);
		}
		say_downstream(send0(input, "node"), 1);
		if (pool != NULL) {
			objc.pool_pop(pool);
		}
	}
	return ok;
}

void
oneios_camera_name_format_failures(void)
{
	static bool done;
	void *cls, *m;

	if (done || oneios_camera_off()) {
		return;
	}
	objc.get_class = dlsym(RTLD_DEFAULT, "objc_getClass");
	objc.sel = dlsym(RTLD_DEFAULT, "sel_registerName");
	objc.instance_method = dlsym(RTLD_DEFAULT, "class_getInstanceMethod");
	objc.class_method = dlsym(RTLD_DEFAULT, "class_getClassMethod");
	objc.set_imp = dlsym(RTLD_DEFAULT, "method_setImplementation");
	objc.responds = dlsym(RTLD_DEFAULT, "class_respondsToSelector");
	objc.object_class = dlsym(RTLD_DEFAULT, "object_getClass");
	objc.pool_push = dlsym(RTLD_DEFAULT, "objc_autoreleasePoolPush");
	objc.pool_pop = dlsym(RTLD_DEFAULT, "objc_autoreleasePoolPop");
	objc.msg_send = dlsym(RTLD_DEFAULT, "objc_msgSend");
	if (objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL || objc.class_method == NULL ||
	    objc.set_imp == NULL || objc.responds == NULL || objc.object_class == NULL || objc.msg_send == NULL ||
	    (objc.pool_push == NULL) != (objc.pool_pop == NULL)) {
		return;
	}
	done = true;
	cls = objc.get_class("BWVideoFormat");
	m = cls != NULL ? objc.class_method(cls, objc.sel("formatByResolvingRequirements:printErrors:")) : NULL;
	if (m != NULL) {
		orig_format_by_resolving = (void *(*)(void *, void *, void *, bool))objc.set_imp(m, (oneios_objc_imp_t)hook_format_by_resolving);
	}
	cls = objc.get_class("BWNodeConnection");
	m = cls != NULL ? objc.instance_method(cls, objc.sel("resolveCommonBufferFormat")) : NULL;
	if (m != NULL) {
		orig_resolve_common = (bool (*)(void *, void *))objc.set_imp(m, (oneios_objc_imp_t)hook_resolve_common);
	}
	oneios_camera_say("format: graph format failures are named (resolveCommonBufferFormat %s, formatByResolvingRequirements %s)",
	    orig_resolve_common != NULL ? "wrapped" : "not found", orig_format_by_resolving != NULL ? "wrapped" : "not found");
}


/*
 * Pocket detection off where CoreMotion cannot back it (Boot 15e, 2026-12-06). The camera opened from the Cover Sheet
 * (or the lock screen) asks for pocket detection: FigCapturePreviewSinkPipeline adds a BWPocketDetectionNode, whose
 * BWCoreMotionSuppressionStateMonitor needs [CMSuppressionManager isAvailable] (the always-on motion processor's
 * pocket state). On the S24 Ultra it is not available, so the node is nil and every graph build failed -12780
 * (FigCapturePreviewSinkPipeline.m:1092 "pocketDetectionNode", FigCaptureSession.m:15770), 100+ times a session.
 * -[FigCaptureSourceVideoFormat isPocketDetectionSupported] (V54's PocketDetectionSupported format key) answers NO
 * then, so CMCapture never asks for the node. Kept when the suppression manager reports itself available.
 */
void
oneios_camera_disable_pocket_detection(void)
{
	static bool done;
	void *mgr, *avail, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL || objc.responds == NULL || objc.object_class == NULL || objc.msg_send == NULL) {
		return;
	}
	done = true;
	mgr = objc.get_class("CMSuppressionManager");
	avail = objc.sel("isAvailable");
	if (mgr != NULL && avail != NULL && objc.responds(objc.object_class(mgr), avail) &&
	    ((bool (*)(void *, void *))objc.msg_send)(mgr, avail)) {
		oneios_camera_say("pocket: CMSuppressionManager is available: pocket detection kept");
		return;
	}
	m = objc.get_class("FigCaptureSourceVideoFormat") != NULL ?
	    objc.instance_method(objc.get_class("FigCaptureSourceVideoFormat"), objc.sel("isPocketDetectionSupported")) : NULL;
	if (m != NULL) {
		(void)objc.set_imp(m, (oneios_objc_imp_t)oneios_ret_false_bool);
	}
	oneios_camera_say("pocket: no CMSuppressionManager%s: pocket detection %s", mgr == NULL ? " class" : " (not available)",
	    m != NULL ? "off (isPocketDetectionSupported -> NO)" : "left (isPocketDetectionSupported not found)");
}

/*
 * No geometric distortion correction on top of the HAL's (a lasting fix, zm8, 2026-12-10). V54's AVCaptureSession.plist
 * gives "Back Ultra Wide Camera" geometricDistortionCorrection=true, so the Triple device's ultra-wide lens was
 * configured with GDC on its preview and video capture outputs; on an iPhone the ISP's scalers do that GDC, and here
 * -[BWMultiStreamCameraSourceNode _updateOutputIDMappingsForStreamingOutputs] found no output ID that takes a GDC video
 * capture output for that lens: -12780 at BWMultiStreamCameraSourceNode.m:5198, the graph torn down, the preview black
 * ("output ids: -12780 on PortTypeBackSuperWide: ... geometricDistortionCorrectionOnPreviewOutputEnabled
 * geometricDistortionCorrectionOnVideoCaptureOutputEnabled"). Samsung's camera HAL already corrects the ultra-wide's
 * distortion in every frame it gives, so GDC is answered off where CMCapture decides it: the source's attributes
 * (geometricDistortionCorrectionSupported), the source configuration (geometricDistortionCorrectionEnabled) and the
 * camera source node configuration's per-output flags. Said once a process: "gdc: ...".
 */
void
oneios_camera_no_gdc(void)
{
	static const struct {
		const char *cls, *sel;
	} answers[] = {
		{ "FigCaptureSourceAttributes", "geometricDistortionCorrectionSupported" },
		{ "FigCaptureSourceConfiguration", "geometricDistortionCorrectionEnabled" },
		{ "BWMultiStreamCameraSourceNodeConfiguration", "geometricDistortionCorrectionOnPreviewOutputEnabled" },
		{ "BWMultiStreamCameraSourceNodeConfiguration", "geometricDistortionCorrectionOnVideoCaptureOutputEnabled" },
		{ "BWMultiStreamCameraSourceNodeConfiguration", "geometricDistortionCorrectionOnStillImageOutputEnabled" },
	};
	static bool done;
	int set = 0;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	for (size_t i = 0; i < sizeof(answers) / sizeof(answers[0]); i++) {
		void *c = objc.get_class(answers[i].cls);
		void *m = c != NULL ? objc.instance_method(c, objc.sel(answers[i].sel)) : NULL;

		if (m != NULL) {
			(void)objc.set_imp(m, (oneios_objc_imp_t)oneios_ret_false_bool);
			set++;
		}
	}
	oneios_camera_say("gdc: the HAL's frames are already corrected: geometric distortion correction answered off (%d of %zu)",
	    set, sizeof(answers) / sizeof(answers[0]));
}

/*
 * Responsive Shutter off: its ring of compressed raw frames needs Apple's ISP (Boot 15f, 2026-12-06).
 * -[FigCapturePhotonicEngineSinkPipeline _buildStillImageSinkPipeline...] adds a BWCompressedShotBufferNode when the
 * configuration's responsiveShutterSupported and fastCapturePrioritizationEnabled are both YES; it keeps a ring of
 * the source's sensor-raw frames, each compressed by CMPhoto (SlimX). Our camera is a software ISP that makes NV12
 * and never writes the raw outputs, so that ring would only compress empty buffers. responsiveShutterSupported
 * answers NO on both still-image pipeline configurations, as on an iPhone without Responsive Shutter.
 * (Boot 15g showed it was not the cause of the -16401: the shot buffer's input takes any format, in passthrough; the
 * cause was the stream's bgg4 sensor raw, PF_SENSOR_RAW in OneiOSCaptureDevice.c.)
 */
void
oneios_camera_disable_responsive_shutter(void)
{
	static const char *const classes[] = {
		"FigCapturePhotonicEngineSinkPipelineConfiguration",
		"FigCaptureStillImageUnifiedBracketingSinkPipelineConfiguration",
	};
	static bool done;
	void *sel, *c, *m;
	int set = 0;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	sel = objc.sel("responsiveShutterSupported");
	for (size_t i = 0; sel != NULL && i < sizeof(classes) / sizeof(classes[0]); i++) {
		c = objc.get_class(classes[i]);
		m = c != NULL ? objc.instance_method(c, sel) : NULL;
		if (m != NULL) {
			(void)objc.set_imp(m, (oneios_objc_imp_t)oneios_ret_false_bool);
			set++;
		}
	}
	oneios_camera_say("shutter: responsiveShutterSupported -> NO on %d of 2 still pipeline configurations (no "
	    "compressed shot buffer: it would compress raw frames a software ISP never writes)", set);
}

/*
 * Each output's colour, as an ISP reports it (Boot 15h/15i, 2026-12-06). With the sensor raw fixed the graph built,
 * and every session start then failed -12780 at -[BWMultiStreamCameraSourceNode _verifyColorSpacePropertiesForAllOutputs]
 * (BWMultiStreamCameraSourceNode.m:15630): for each output it compares the stream's VideoOutputsColorInfo[output] with
 * +[BWVideoFormat pixelBufferAttachmentsForColorSpaceProperties:] of the node's colour-space properties for that
 * output (properties 0 skip the check). An ISP tags every output's buffers that way and reports the tags (H16ISP's
 * CopyVideoOutputsColorInfo); CMCapture never sets the property here, and the properties (0, 1 and 2 are all
 * ColorSpace 0, sRGB) are the node's own, so the stream cannot work them out alone. The check, the node's
 * _colorSpacePropertiesForOuputID: and _bringStreamUpToDate are all called directly (Boot 15i: wrapping the check
 * changed nothing), so -[BWMultiStreamCameraSourceNode allocateOrReuseBufferPoolsFromSourceNode:], sent through
 * objc_msgSend and calling _bringStreamUpToDate, notes its node for the length of the call; the stream's
 * VideoOutputsColorInfo read inside it (OneiOSCaptureDevice.c) asks oneios_camera_node_colour_info() for that node's
 * expected attachments of each output, reports them and tags that output's frames with them.
 */
static void *(*orig_allocate_pools)(void *, void *, void *);
static _Thread_local void *colour_node;
static int colour_logs;

static void *
hook_allocate_pools(void *self, void *cmd, void *source)
{
	void *saved = colour_node, *r;

	colour_node = self;
	r = orig_allocate_pools(self, cmd, source);
	colour_node = saved;
	return r;
}

/*
 * The colour-space properties CMCapture's -[BWMultiStreamCameraSourceNode _colorSpacePropertiesForOuputID:] gives an
 * output (24B156, read from the cache 2026-12-09; both it and _stillImageColorSpaceProperties are objc_direct, so the
 * rule is done again here): the node's properties p for PrimaryScaler, SecondaryScaler, IntermediateTap and
 * StillImageQuadra; the still rule for StillImage and StillImageIntermediateTap; 0 (no check) for any other output.
 * The still rule, with fw = usesFirmwareStillImageOutput || forceFirmwareStillImageOutputEnabled: fw, p != 0 and a
 * video range clientVideoFormat -> 7 for p 5..7, else 1; fw and stillImageOutputRequires10BitPixelFormat -> 3 when p's
 * capture colour space is wide (p 3, 4, 10, 11), else 1; otherwise p. So p 0 (preview and video unchecked) still
 * gives StillImage properties 1 on a firmware 10-bit still output: S25 Ultra 2026-12-09, 15630 at every start while
 * this function gave up on p 0 and the stream answered an empty dictionary.
 */
static int
output_colour_props(const char *output, int p, int still)
{
	static const char *const node_outputs[] = { "PrimaryScaler", "SecondaryScaler", "IntermediateTap", "StillImageQuadra" };

	for (size_t i = 0; i < sizeof(node_outputs) / sizeof(node_outputs[0]); i++) {
		if (strcmp(output, node_outputs[i]) == 0) {
			return p;
		}
	}
	if (strcmp(output, "StillImage") == 0 || strcmp(output, "StillImageIntermediateTap") == 0) {
		return still;
	}
	return 0;
}

static bool
send_bool(void *o, const char *name)
{
	void *sel = objc.sel(name);

	return sel != NULL && objc.responds(objc.object_class(o), sel) && ((bool (*)(void *, void *))objc.msg_send)(o, sel);
}

/* The still rule above, from the node's configuration (p when it has none). */
static int
still_colour_props(void *node, int p)
{
	static bool (*full_range)(uint32_t);
	static bool looked;
	void *cfg = send0(node, "configuration"), *fmt_sel;
	bool fw;

	if (cfg == NULL) {
		return p;
	}
	if (!looked) {
		looked = true;
		full_range = (bool (*)(uint32_t))dlsym(RTLD_DEFAULT, "FigCapturePixelFormatIsFullRange");
	}
	fw = send_bool(cfg, "usesFirmwareStillImageOutput") || send_bool(cfg, "forceFirmwareStillImageOutputEnabled");
	fmt_sel = objc.sel("clientVideoFormat");
	if (fw && p != 0 && full_range != NULL && fmt_sel != NULL && objc.responds(objc.object_class(cfg), fmt_sel) &&
	    !full_range(((uint32_t (*)(void *, void *))objc.msg_send)(cfg, fmt_sel))) {
		return (p >= 5 && p <= 7) ? 7 : 1;
	}
	if (fw && send_bool(cfg, "stillImageOutputRequires10BitPixelFormat")) {
		return (p == 3 || p == 4 || p == 10 || p == 11) ? 3 : 1;
	}
	return p;
}

const void *
oneios_camera_node_colour_info(const char *const *outputs, size_t count)
{
	void *props_sel = objc.sel != NULL ? objc.sel("colorSpaceProperties") : NULL;
	void *attach_sel = objc.sel != NULL ? objc.sel("pixelBufferAttachmentsForColorSpaceProperties:") : NULL;
	void *format_cls, *dict_cls, *string_cls, *dict, *pool;
	static int last_p = -1, last_still = -1;
	int node_props, still_props;
	char text[DESCRIPTION_MAX], reported[256];
	size_t used = 0;

	if (colour_node == NULL || props_sel == NULL || attach_sel == NULL ||
	    !objc.responds(objc.object_class(colour_node), props_sel)) {
		return NULL;
	}
	format_cls = objc.get_class("BWVideoFormat");
	dict_cls = objc.get_class("NSMutableDictionary");
	string_cls = objc.get_class("NSString");
	if (format_cls == NULL || dict_cls == NULL || string_cls == NULL || !objc.responds(objc.object_class(format_cls), attach_sel)) {
		return NULL;
	}
	node_props = ((int (*)(void *, void *))objc.msg_send)(colour_node, props_sel);
	still_props = still_colour_props(colour_node, node_props);
	reported[0] = '\0';
	dict = send0(send0(dict_cls, "alloc"), "init");      /* retained: the caller releases it (CFRelease) */
	pool = objc.pool_push != NULL ? objc.pool_push() : NULL;
	for (size_t i = 0; dict != NULL && i < count; i++) {
		int props = output_colour_props(outputs[i], node_props, still_props);
		void *name, *expected;

		if (props == 0) {
			continue;      /* CMCapture checks no output whose properties are 0 */
		}
		name = ((void *(*)(void *, void *, const char *))objc.msg_send)(string_cls, objc.sel("stringWithUTF8String:"), outputs[i]);
		expected = name != NULL ? ((void *(*)(void *, void *, int))objc.msg_send)(format_cls, attach_sel, props) : NULL;
		if (expected == NULL) {
			continue;
		}
		((void (*)(void *, void *, void *, void *))objc.msg_send)(dict, objc.sel("setObject:forKey:"), expected, name);
		oneios_camera_learn_output_colour(name, expected);
		if (used < sizeof(reported)) {
			int n = snprintf(reported + used, sizeof(reported) - used, "%s%s %d", used ? ", " : "", outputs[i], props);

			used += n > 0 ? (size_t)n : 0;
		}
		if (colour_logs < FORMAT_FAILURE_LOGS) {
			colour_logs++;
			oneios_camera_say("colour: %s: properties %d: reported and tagged %s", outputs[i], props,
			    describe(expected, NULL, text, sizeof(text)));
		}
	}
	if (pool != NULL) {
		objc.pool_pop(pool);
	}
	/* Lasting: one line whenever the node's properties change, also when nothing is checked. */
	if (node_props != last_p || still_props != last_still) {
		last_p = node_props;
		last_still = still_props;
		oneios_camera_say("colour: the node's properties %d, the still output's %d; reported: %s", node_props, still_props,
		    reported[0] != '\0' ? reported : "none (every output unchecked)");
	}
	return dict;
}

void
oneios_camera_learn_output_colours(void)
{
	static bool done;
	void *cls, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL || objc.responds == NULL || objc.object_class == NULL || objc.msg_send == NULL) {
		return;
	}
	done = true;
	cls = objc.get_class("BWMultiStreamCameraSourceNode");
	m = cls != NULL ? objc.instance_method(cls, objc.sel("allocateOrReuseBufferPoolsFromSourceNode:")) : NULL;
	if (m != NULL) {
		orig_allocate_pools = (void *(*)(void *, void *, void *))objc.set_imp(m, (oneios_objc_imp_t)hook_allocate_pools);
	}
	oneios_camera_say("colour: output colours %s", orig_allocate_pools != NULL ?
	    "from the source node (allocateOrReuseBufferPoolsFromSourceNode: wrapped)" : "not learned (no allocateOrReuseBufferPoolsFromSourceNode:)");
}

/*
 * The M2M scaler's limits where the phone has none (phone 2026-12-09, cam4). -[BWPixelTransferNode
 * initWithfractionalSourceRectEnabled:] keeps +[FigM2MController maxUpscale] and 1/+maxDownscale (CMImaging: the
 * IOSurfaceAccelerator capabilities MaxHUpscale/MaxVUpscale and MaxHDownscale/MaxVDownscale, from +queryCapabilities,
 * an IOKit query of Apple's M2M scaler). There is no such scaler here, so both came back (0, 0): every frame,
 * -[BWPixelTransferNode _intermediateBufferDimensionsForInputDimensions:outputDimensions:] found no supported scaling and
 * asserted "supportedScalingConfiguration" (BWPixelTransferNode.m:1912) before taking the direct path anyway.
 * The wrappers keep CMImaging's answer when it has one, and otherwise answer M2M_FALLBACK_SCALE both ways (our pixel
 * transfers go to VideoToolbox's software and GPU paths, which have no such limit; the number is a choice, not
 * Apple's), so the node takes its direct path without the assert. Said once: "scaler: ...".
 */
#define M2M_FALLBACK_SCALE 16.0

struct m2m_pair {
	double h, v;
};

static struct m2m_pair (*orig_m2m_max_upscale)(void *, void *);
static struct m2m_pair (*orig_m2m_max_downscale)(void *, void *);

static struct m2m_pair
m2m_or_fallback(struct m2m_pair p, const char *which)
{
	static _Atomic bool said;

	if (p.h > 0 && p.v > 0) {
		return p;
	}
	if (!atomic_exchange(&said, true)) {
		oneios_camera_say("scaler: no M2M capabilities (%s %g x %g): %g answered for the upscale and downscale limits",
		    which, p.h, p.v, M2M_FALLBACK_SCALE);
	}
	return (struct m2m_pair){ M2M_FALLBACK_SCALE, M2M_FALLBACK_SCALE };
}

static struct m2m_pair
hook_m2m_max_upscale(void *self, void *cmd)
{
	return m2m_or_fallback(orig_m2m_max_upscale(self, cmd), "maxUpscale");
}

static struct m2m_pair
hook_m2m_max_downscale(void *self, void *cmd)
{
	return m2m_or_fallback(orig_m2m_max_downscale(self, cmd), "maxDownscale");
}

void
oneios_camera_m2m_limits(void)
{
	static bool done;
	void *cls, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.class_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	cls = objc.get_class("FigM2MController");
	m = cls != NULL ? objc.class_method(cls, objc.sel("maxUpscale")) : NULL;
	if (m != NULL) {
		orig_m2m_max_upscale = (struct m2m_pair (*)(void *, void *))objc.set_imp(m, (oneios_objc_imp_t)hook_m2m_max_upscale);
	}
	m = cls != NULL ? objc.class_method(cls, objc.sel("maxDownscale")) : NULL;
	if (m != NULL) {
		orig_m2m_max_downscale = (struct m2m_pair (*)(void *, void *))objc.set_imp(m, (oneios_objc_imp_t)hook_m2m_max_downscale);
	}
	if (orig_m2m_max_upscale == NULL || orig_m2m_max_downscale == NULL) {
		oneios_camera_say("scaler: +[FigM2MController maxUpscale/maxDownscale] %s", cls == NULL ? "class not found" : "not found");
	}
}

/*
 * Where a photograph stops (a lasting log). The still image coordinator (BWStillImageCoordinatorNode) runs each capture
 * request through a FigStateMachine labelled "BWStillImageCoordinator state machine", and CMCapture logs none of its
 * transitions: on 2026-12-09 (cam4) captureID:13 logged "captureStillImageNowWithSettings: called" and nothing after.
 * The public transitionToState: calls (each goes on to the direct -_transitionToState:fromStates:errorStatus:) are
 * wrapped, answers unchanged; on that machine only, each one is said: "still: <from> -> <to> (asked 0x.., error N)".
 * BWFigVideoCaptureDevice's own "Still Image State Machine" (WaitingForValidFrameStatistics, Idle, Pending, InProgress)
 * is said the same way as "still device: ...": the coordinator's prepareToCaptureStillImageNow waits for it to reach
 * Idle, which it does only on a frame whose metadata has OriginalPresentationTimeStamp (ph10: the coordinator stayed in
 * Resolving; OneiOSCaptureDevice.c frame_metadata). At most STILL_TRANSITION_LOGS lines a process.
 */
#define STILL_TRANSITION_LOGS 400

static uint64_t (*orig_to_state)(void *, void *, uint64_t);
static uint64_t (*orig_to_state_from)(void *, void *, uint64_t, uint64_t);
static uint64_t (*orig_to_state_error)(void *, void *, uint64_t, int32_t);
static uint64_t (*orig_to_state_froms)(void *, void *, uint64_t, uint64_t);
static _Atomic int still_transitions;

static const char *
utf8_of(void *obj, const char *sel_name)
{
	const char *s = send0(send0(obj, sel_name), "UTF8String");

	return s != NULL ? s : "?";
}

/* "still" (the coordinator's machine), "still device" (BWFigVideoCaptureDevice's) or NULL (neither). The coordinator's
 * past the lines' end too: its state goes to the preview pool's bound (oneios_camera_still_busy, camera-lens34) */
static const char *
still_machine(void *machine)
{
	const char *label;

	label = utf8_of(machine, "label");
	if (strstr(label, "StillImageCoordinator") != NULL) {
		return "still";
	}
	return strcmp(label, "Still Image State Machine") == 0 ? "still device" : NULL;
}

static void
say_transition(const char *which, void *machine, const char *before, uint64_t state, int32_t error)
{
	char from[64];

	snprintf(from, sizeof(from), "%s", before);
	if (strcmp(which, "still") == 0) {
		/* a photograph under way from Resolving to Idle (Ready: waiting for the next) */
		const char *now = utf8_of(machine, "currentStateLabel");

		oneios_camera_still_busy(strcmp(now, "Idle") != 0 && strcmp(now, "Ready") != 0);
	}
	if (atomic_fetch_add(&still_transitions, 1) < STILL_TRANSITION_LOGS) {
		oneios_camera_say("%s: %s -> %s (asked 0x%llx, error %d)", which, from, utf8_of(machine, "currentStateLabel"),
		    (unsigned long long)state, (int)error);
	}
}

static uint64_t
hook_to_state(void *self, void *cmd, uint64_t state)
{
	const char *which = still_machine(self);
	char before[64];
	uint64_t r;

	if (which == NULL) {
		return orig_to_state(self, cmd, state);
	}
	snprintf(before, sizeof(before), "%s", utf8_of(self, "currentStateLabel"));
	r = orig_to_state(self, cmd, state);
	say_transition(which, self, before, state, 0);
	return r;
}

static uint64_t
hook_to_state_from(void *self, void *cmd, uint64_t state, uint64_t from)
{
	const char *which = still_machine(self);
	char before[64];
	uint64_t r;

	if (which == NULL) {
		return orig_to_state_from(self, cmd, state, from);
	}
	snprintf(before, sizeof(before), "%s", utf8_of(self, "currentStateLabel"));
	r = orig_to_state_from(self, cmd, state, from);
	say_transition(which, self, before, state, 0);
	return r;
}

static uint64_t
hook_to_state_error(void *self, void *cmd, uint64_t state, int32_t error)
{
	const char *which = still_machine(self);
	char before[64];
	uint64_t r;

	if (which == NULL) {
		return orig_to_state_error(self, cmd, state, error);
	}
	snprintf(before, sizeof(before), "%s", utf8_of(self, "currentStateLabel"));
	r = orig_to_state_error(self, cmd, state, error);
	say_transition(which, self, before, state, error);
	return r;
}

static uint64_t
hook_to_state_froms(void *self, void *cmd, uint64_t state, uint64_t froms)
{
	const char *which = still_machine(self);
	char before[64];
	uint64_t r;

	if (which == NULL) {
		return orig_to_state_froms(self, cmd, state, froms);
	}
	snprintf(before, sizeof(before), "%s", utf8_of(self, "currentStateLabel"));
	r = orig_to_state_froms(self, cmd, state, froms);
	say_transition(which, self, before, state, 0);
	return r;
}

void
oneios_camera_log_still_states(void)
{
	static bool done;
	void *cls, *m;
	int wrapped = 0;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL || objc.responds == NULL || objc.object_class == NULL || objc.msg_send == NULL) {
		return;
	}
	done = true;
	cls = objc.get_class("FigStateMachine");
	if (cls == NULL) {
		oneios_camera_say("still: no FigStateMachine class: transitions not said");
		return;
	}
	if ((m = objc.instance_method(cls, objc.sel("transitionToState:"))) != NULL) {
		orig_to_state = (uint64_t (*)(void *, void *, uint64_t))objc.set_imp(m, (oneios_objc_imp_t)hook_to_state);
		wrapped++;
	}
	if ((m = objc.instance_method(cls, objc.sel("transitionToState:fromState:"))) != NULL) {
		orig_to_state_from = (uint64_t (*)(void *, void *, uint64_t, uint64_t))objc.set_imp(m, (oneios_objc_imp_t)hook_to_state_from);
		wrapped++;
	}
	if ((m = objc.instance_method(cls, objc.sel("transitionToState:errorStatus:"))) != NULL) {
		orig_to_state_error = (uint64_t (*)(void *, void *, uint64_t, int32_t))objc.set_imp(m, (oneios_objc_imp_t)hook_to_state_error);
		wrapped++;
	}
	if ((m = objc.instance_method(cls, objc.sel("transitionToState:fromStates:"))) != NULL) {
		orig_to_state_froms = (uint64_t (*)(void *, void *, uint64_t, uint64_t))objc.set_imp(m, (oneios_objc_imp_t)hook_to_state_froms);
		wrapped++;
	}
	oneios_camera_say("still: the still image coordinator's transitions are said (%d of 4 FigStateMachine calls wrapped)", wrapped);
}


/*
 * The Live Photo staging node's intermediate JPEGs in software (a lasting fix, ph10, 2026-12-10). With Live Photo on,
 * BWIrisStagingNode compresses every preview frame with a BWIntermediateJPEGCompressor, whose direct
 * -_setupJPEGCompressionOptions: asks CMPhoto for kCMPhotoCompressionOption_RequireHardwareCodec (with PreferSoftwareCodec
 * absent, CMPhoto's codec choice 2: hardware or nothing). This phone has no AppleJPEG hardware, so CMPhoto's __encodeBuffer
 * failed every frame ("CMPhotoUnifiedJPEGEncoder signalled err=-16994 at <>:912", about every 30 ms), the staging node
 * logged "BWIrisStagingNode: N. error -1", never became ready, and captureStillImageNow timed out after 2 s waiting for it.
 * Where CMPhoto says it has no JPEG hardware (CMPhotoUnifiedJPEGEncoderIsHardwareAvailable), the compressor's options
 * (the CF dictionary in its _compressionOptions ivar) lose that one key, so CMPhoto's own choice (codec choice 0) takes its
 * software encoder. The options are made lazily on the first frame after each prepareForVideoFormat:, inside
 * -newJPEGSampleBufferFromUncompressedSampleBuffer:, so the wrapper looks before and after each call: that first frame
 * of a compressor is lost (hardware asked), every later one is encoded. Said once a process: "jpeg: ...".
 */
static void *(*orig_new_jpeg)(void *, void *, void *);
static void *jpeg_sel;
static ptrdiff_t jpeg_options_offset = -1;
static CFStringRef jpeg_require_hw;
static _Atomic int jpeg_rewritten;
#define JPEG_QUALITY_DEFAULT 75 /* percent; 0: CMCapture's byte budget (about 0.95 here) */

bool
oneios_camera_jpeg_options_software(const void **slot, const void *require_hw)
{
	CFDictionaryRef d = *slot;
	CFMutableDictionaryRef m;

	if (d == NULL || require_hw == NULL || CFGetTypeID(d) != CFDictionaryGetTypeID() || !CFDictionaryContainsKey(d, require_hw)) {
		return false;
	}
	if ((m = CFDictionaryCreateMutableCopy(NULL, 0, d)) == NULL) {
		return false;
	}
	CFDictionaryRemoveValue(m, require_hw);
	*slot = m;      /* our reference replaces the one the compressor took (CFRetain) */
	CFRelease(d);
	return true;
}

/*
 * The intermediate JPEGs' quality (2026-12-11, zm96). The staging node gives its compressors a compression rate (4 on
 * the S25 Ultra's graphs), so each JPEG is made under a byte budget of the compressed buffer's size
 * (kCMPhotoCompressionOption_QualityControllerType 10, ByteBudget); with that much room CMPhoto picks a quality of
 * about 0.95 (macOS's CMPhoto on a 2304x1650 frame of zm96's photograph: 710 KB, the size quality 0.95 gives). Measured
 * there in software (PreferSoftwareCodec): 4.9 ms for the budget, 3.7 ms and 450 KB at quality 0.75, 3.0 ms and 293 KB
 * at 0.6. The JPEGs are only the 1.5 s ring the movie's frames are decoded from before its HEVC encode, so a budget
 * compressor gets a fixed quality instead (QualityControllerType 3, QualityValue): oneios-camera-jpeg-quality=N
 * percent (JPEG_QUALITY_DEFAULT; 0 keeps CMCapture's budget). Its compressed buffers stay the budget's size, so a JPEG
 * still fits; a compressor CMCapture gave a quality is left as it is.
 */
#define JPEG_BYTE_BUDGET   10   /* kCMPhotoCompressionOption_QualityControllerType: 3 quality value, 10 byte budget */
#define JPEG_QUALITY_VALUE 3
static unsigned jpeg_quality = JPEG_QUALITY_DEFAULT;
static CFStringRef jpeg_qtype_key, jpeg_qparams_key, jpeg_qvalue_key;
static _Atomic int jpeg_quality_set;

bool
oneios_camera_jpeg_options_quality(const void **slot, const void *type_key, const void *params_key, const void *value_key,
    float quality)
{
	CFDictionaryRef d = *slot, params;
	CFMutableDictionaryRef m;
	CFNumberRef type, n, v;
	int32_t value = 0, three = JPEG_QUALITY_VALUE;
	const void *k[1], *o[1];

	if (d == NULL || type_key == NULL || params_key == NULL || value_key == NULL || !(quality > 0.0f && quality <= 1.0f) ||
	    CFGetTypeID(d) != CFDictionaryGetTypeID() || (type = CFDictionaryGetValue(d, type_key)) == NULL ||
	    CFGetTypeID(type) != CFNumberGetTypeID() || !CFNumberGetValue(type, kCFNumberSInt32Type, &value) ||
	    value != JPEG_BYTE_BUDGET) {
		return false;
	}
	n = CFNumberCreate(NULL, kCFNumberSInt32Type, &three);
	v = CFNumberCreate(NULL, kCFNumberFloatType, &quality);
	k[0] = value_key;
	o[0] = v;
	params = v != NULL ? CFDictionaryCreate(NULL, k, o, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks) : NULL;
	m = n != NULL && params != NULL ? CFDictionaryCreateMutableCopy(NULL, 0, d) : NULL;
	if (m != NULL) {
		CFDictionarySetValue(m, type_key, n);
		CFDictionarySetValue(m, params_key, params);
		*slot = m;      /* our reference replaces the compressor's */
		CFRelease(d);
	}
	if (n != NULL) {
		CFRelease(n);
	}
	if (v != NULL) {
		CFRelease(v);
	}
	if (params != NULL) {
		CFRelease(params);
	}
	return m != NULL;
}

/* True when the compressor's options asked hardware and were rewritten now (its quality set too, once made). */
static bool
jpeg_options_fix(void *compressor)
{
	const void **slot = compressor != NULL ? (const void **)((char *)compressor + jpeg_options_offset) : NULL;
	bool dropped;

	if (slot == NULL) {
		return false;
	}
	if (jpeg_quality != 0 && oneios_camera_jpeg_options_quality(slot, jpeg_qtype_key, jpeg_qparams_key, jpeg_qvalue_key,
	    (float)jpeg_quality / 100.0f) && atomic_fetch_add(&jpeg_quality_set, 1) == 0) {
		oneios_camera_say("jpeg: an intermediate JPEG compressor's byte budget made a fixed quality %.2f "
		    "(oneios-camera-jpeg-quality; said once)", (double)jpeg_quality / 100.0);
	}
	if (!(dropped = oneios_camera_jpeg_options_software(slot, jpeg_require_hw))) {
		return false;
	}
	if (atomic_fetch_add(&jpeg_rewritten, 1) == 0) {
		oneios_camera_say("jpeg: an intermediate JPEG compressor asked for hardware JPEG, which this phone has not: "
		    "CMPhoto's software encoder takes it (RequireHardwareCodec dropped; said once)");
	}
	return true;
}

/*
 * Each intermediate JPEG's time, a lasting measure (2026-12-11, zm88): BWIrisStagingNode calls the compressor inside
 * -renderSampleBuffer:forInput:, on its input's queue, with the preview buffer it compresses. Before the lanes below
 * that preview buffer was held, and the staging node took no other frame, for as long as the encode took (CMPhoto's
 * software encoder here). The hub says them every 10 s (oneios_camera_jpeg_window) and makes the Live Photo reserve
 * once the first one is made (oneios_camera_jpeg_total; OneiOSCaptureDevice.c "The Live Photo reserve"). Two clock
 * reads a frame, on whichever thread encodes.
 */
static _Atomic uint64_t jpeg_total, jpeg_win_n, jpeg_win_ns, jpeg_win_max_ns;
/*
 * The same encodes for the lanes' own 10 s line (2026-12-11, zm112-zm113): how many, their time and how much of it the
 * encoding thread was on a CPU (thread_info's run time, jpeg_thread_cpu_ns: zm116's CLOCK_THREAD_CPUTIME_ID read 0.0 ms
 * for every encode while thread_info gave the lanes 2-3% of a CPU; AppleJPEG's second thread is not counted). An encode of 33-45 ms
 * took 257 ms to 36 s there: the line says whether such an encode ran (its CPU time near its time) or waited (for a CPU,
 * a page or a back-pressure permit). Two thread_info calls an encode. Said on a line of its own: zm116's log cut it off
 * the end of the lanes' 10 s line.
 */
static _Atomic uint64_t jpeg_enc_n, jpeg_enc_ns, jpeg_enc_cpu_ns;

uint64_t
oneios_camera_jpeg_total(void)
{
	return atomic_load_explicit(&jpeg_total, memory_order_relaxed);
}

void
oneios_camera_jpeg_window(uint64_t *n, uint64_t *ns, uint64_t *max_ns)
{
	*n = atomic_exchange(&jpeg_win_n, 0);
	*ns = atomic_exchange(&jpeg_win_ns, 0);
	*max_ns = atomic_exchange(&jpeg_win_max_ns, 0);
}

/*
 * One intermediate JPEG by COMPRESSOR, timed. The options are made lazily inside a compressor's first call, after each
 * prepareForVideoFormat:, and ask for hardware there: before 2026-12-11 that first frame of each compressor was lost
 * ("BWIrisStagingNode: 1. error -1"); now a first call that failed with its options just rewritten is made once more,
 * in software (CMCapture's own failure path closes the container and gives its back-pressure permit back).
 */
/* This thread's time on a CPU, user and system (0 when the kernel does not say). */
static uint64_t
jpeg_thread_cpu_ns(void)
{
	thread_extended_info_data_t ext;
	mach_msg_type_number_t count = THREAD_EXTENDED_INFO_COUNT;

	if (thread_info(pthread_mach_thread_np(pthread_self()), THREAD_EXTENDED_INFO, (thread_info_t)&ext, &count) !=
	    KERN_SUCCESS) {
		return 0;
	}
	return ext.pth_user_time + ext.pth_system_time;
}

static void *
jpeg_encode(void *compressor, void *sbuf)
{
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), took, max;
	uint64_t cpu = jpeg_thread_cpu_ns(), cpu_now;
	void *r;

	(void)jpeg_options_fix(compressor);
	r = orig_new_jpeg(compressor, jpeg_sel, sbuf);
	if (jpeg_options_fix(compressor) && r == NULL) {
		r = orig_new_jpeg(compressor, jpeg_sel, sbuf);
	}
	if (r != NULL) {
		took = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from;
		cpu_now = jpeg_thread_cpu_ns();
		cpu = cpu_now > cpu ? cpu_now - cpu : 0;
		atomic_fetch_add_explicit(&jpeg_enc_n, 1, memory_order_relaxed);
		atomic_fetch_add_explicit(&jpeg_enc_ns, took, memory_order_relaxed);
		atomic_fetch_add_explicit(&jpeg_enc_cpu_ns, cpu, memory_order_relaxed);
		atomic_fetch_add_explicit(&jpeg_total, 1, memory_order_relaxed);
		atomic_fetch_add_explicit(&jpeg_win_n, 1, memory_order_relaxed);
		atomic_fetch_add_explicit(&jpeg_win_ns, took, memory_order_relaxed);
		max = atomic_load_explicit(&jpeg_win_max_ns, memory_order_relaxed);
		while (took > max && !atomic_compare_exchange_weak(&jpeg_win_max_ns, &max, took)) {
		}
	}
	return r;
}

/*
 * The Live Photo's intermediate JPEGs on lanes (2026-12-11, zm90-zm97; oneios_camera_lanes.c). With Live Photo on,
 * BWIrisStagingNode compresses each preview frame (2304x1650 '420f' on the S25 Ultra) with its BWIntermediateJPEGCompressor
 * "intermediateJPEGCompressor" inside -renderSampleBuffer:forInput:, on its input's serial queue, and keeps its 1.5 s
 * ring as JPEGs. CMPhoto's __encodeSW (AppleJPEG, 2 threads, restart markers) took 25-55 ms a frame (zm90-zm94's hub
 * lines, up to 77 ms during a photograph); the staging node took no other frame meanwhile and held the preview buffer
 * the whole time (its caller holds the frame for the whole call), so it got 13-24 fps and the hub dropped frames for
 * want of a buffer: the valve's Average FPS was 15.56 (zm90), 20.95 (zm92), 12.85 (zm94).
 *
 * The staging node's primary compressor gets a queue served by N workers, the lanes (oneios-camera-jpeg-lanes=N, 1-3,
 * default 2): lane 0 encodes with the staging node's own compressor, each other lane with a compressor of ours made with
 * the same quality, rate, surface pool counts, timeout and name. Since camera-jpeg3 (zm97) the staging node's call
 * never waits and never keeps the preview frame:
 *   - it copies the frame into a free copy of ours (about 1 ms: the preview buffer's only hold) and puts the copy on the
 *     queue; when no copy is free (the lanes hold all of them, N+1, or they are not made yet) the frame is left out,
 *     never kept (camera-jpeg2 kept the preview buffer itself until its encode then: zm97's "223 kept uncopied" and
 *     "67 kept uncopied" while the copies were made, the hub's 50 and 31 frames dropped for want of a buffer in those
 *     10 s, none in the 10 s after);
 *   - it hands back the JPEG of the oldest frame put once that one is done, the JPEGs in the frames' order, or NULL when
 *     none is done (as for a frame lost: CMCapture's "Could not create intermediate JPEG"); a frame left out or a JPEG
 *     not ready is no wait (camera-jpeg2 waited up to 8 ms for a busy lane, the preview buffer held meanwhile, then left
 *     the frame out with the lane idle soon after; a queue keeps both lanes busy: no lane waits for the next frame);
 *   - the lanes run at default QoS (ocl_tier), below the preview's own work (the hub user-interactive, the graph's
 *     queues user-initiated or above) and beside the system's ordinary work. camera-jpeg3 to camera-lens11 ran them at
 *     utility (zm97: the hub dropped 100-257 frames every 10 s for 40 s after a photograph, the encodes then 55-77 ms
 *     each at user-initiated QoS), below every default thread: with the guest's CPUs full (zm112 "all 800%": widgets,
 *     NewsToday2, MapKit snapshots, locationd beside cameracaptured's 162-298%) an encode took 257 ms to 7.5 s, the
 *     lanes left out 155-224 frames of a 10 s, and the Live Photo movie had 9.59 fps (oneios-camera-jpeg-qos=utility
 *     keeps utility; oneios-camera-jpeg-utility=0 user-initiated as camera-jpeg1/2).
 * The copies (N+1 plain buffers of the frame's size, not IOSurfaces: zm96's IOSurfaces took 5.7-9.2 s to make) are
 * made, touched and wired on a user-initiated queue (a utility queue until camera-lens11: the job waited 4 s for a
 * thread and then took 13-23 s for its 16 MiB in zm111-zm113, the guest's CPUs full, 228 MiB and more free), asked at
 * the group's photo graph's start by the hub (oneios_camera_jpeg_copies_early: its second frame, the camera's first
 * second), at the staging node's compressor's new format (prepareForVideoFormat:) and at a frame of another size (zm97
 * made them at the first frame and they took 4.3-4.7 s with the guest at 14-38 MiB free), and kept for the process across compressors (a mode change, a new session) until no staging
 * node has been there for JPEG_COPIES_KEEP_NS. The movie's frames reach the staging node's ring a frame or two late,
 * each with its own times and attachments: the compressor itself copies them from our copy, which has the frame's.
 *
 * Kept on the staging node's queue as before: a compressor of another name, and every one once a synchronized slave
 * frame's JPEG compressor is seen in the process (spatial over capture: that JPEG is attached to the primary one of the
 * same frame). Each lane's compressor gets JPEG_LANE_PERMITS more back-pressure permits after its first JPEG (its own
 * semaphore, of jpegSurfacePoolHighWaterBufferCount): the JPEGs the queue holds count against it. flush,
 * prepareForVideoFormat: and dealloc discard the frames not encoded yet, wait for the running ones and drop what was
 * not handed back (said in the 10 s line and at dealloc).
 *
 * Lines: at install "jpeg: ... on N lanes ..."; for each staging compressor "jpeg: the staging node's compressor:
 * N lanes ..."; when the copies are made "jpeg: the lanes' copies made: ..." and let go "jpeg: the lanes' copies let
 * go ..."; every 10 s while frames come "jpeg: 10 s, the Live Photo's intermediate JPEGs on N lanes: ..." (the frames
 * given, left out and why, the JPEGs handed back, the staging node's call: its hold of the preview buffer); at dealloc
 * "jpeg: a staging node's compressor let go: ...". oneios-camera-jpeg-skip=0: a frame with no room waits for a lane's
 * end (the preview buffer held meanwhile). Rollback: oneios-camera-jpeg-lanes=0 (each JPEG on the staging node's queue,
 * as zm90).
 */
#define JPEG_LANES_DEFAULT 2
#define JPEG_LANE_PERMITS  2
#define JPEG_STATES        8
#define JPEG_WINDOW_NS     10000000000ull
#define JPEG_COPIES_KEEP_NS 30000000000ull  /* the copies kept this long after the last staging node went */
#define JPEG_WAIT_FOREVER  UINT64_MAX

struct jpeg_state {
	void *compressor;       /* the staging node's (not retained: its dealloc ends this state) */
	_Atomic int refs;
	pthread_mutex_t lock;
	bool alive, off;
	struct ocl_pipe *pipe;
	unsigned lanes, depth;
	void *encoders[OCL_MAX_LANES];  /* [0] the compressor, the others ours (retained) */
	void *permits_given[OCL_MAX_LANES];     /* the semaphore each lane's compressor got its permits on (its lane's thread) */
	uint64_t given_total, left_total, dropped;
	uint64_t win_from, win_calls, win_given, win_copy_ns, win_no_copy, win_not_made, win_no_room, win_handed, win_none,
	    win_call_ns, win_call_max, win_wait_ns;
	bool said_wait;
};

static unsigned jpeg_lanes_wanted;
static uint64_t jpeg_wait_ns;           /* 0: a frame with no room left out; JPEG_WAIT_FOREVER: waited for (jpeg-skip=0) */
static enum ocl_tier jpeg_lanes_tier = OCL_TIER_DEFAULT;        /* oneios-camera-jpeg-qos=utility, -jpeg-utility=0 */
static _Atomic bool jpeg_slave_seen;
static pthread_mutex_t jpeg_states_lock = PTHREAD_MUTEX_INITIALIZER;
static struct jpeg_state *jpeg_states[JPEG_STATES];
static ptrdiff_t jpeg_name_offset = -1, jpeg_sem_offset = -1, jpeg_quality_offset = -1, jpeg_rate_offset = -1,
    jpeg_lo_offset = -1, jpeg_hi_offset = -1, jpeg_timeout_offset = -1;
static char jpeg_lo_type, jpeg_hi_type, jpeg_timeout_type;
static void (*orig_jpeg_flush)(void *, void *);
static void (*orig_jpeg_prepare)(void *, void *, void *);
static void (*orig_jpeg_dealloc)(void *, void *);

/*
 * The lanes' copies, one set for the process (the staging nodes' states share them): buffers of one size and format,
 * ours alone (retain count 1) when free. Picked and filled under the lock, so two staging nodes never fill one.
 */
static struct {
	pthread_mutex_t lock;
	CVPixelBufferRef bufs[OCL_MAX_DEPTH];
	unsigned n, want, users;
	size_t width, height;
	OSType format;
	bool making;
	uint64_t gen;           /* a new user or a new size: a pending let-go is off */
} jpeg_copies = { .lock = PTHREAD_MUTEX_INITIALIZER };

static void
jpeg_state_release(struct jpeg_state *st)
{
	if (st != NULL && atomic_fetch_sub(&st->refs, 1) == 1) {
		pthread_mutex_destroy(&st->lock);
		free(st);
	}
}

/* An integer ivar of type TYPE (an Objective-C type encoding's first character) at OFFSET in OBJ. */
static int64_t
jpeg_ivar_int(void *obj, ptrdiff_t offset, char type)
{
	const char *p = (const char *)obj + offset;

	switch (type) {
	case 'c': case 'C': case 'B': return *(const int8_t *)p;
	case 's': case 'S': return *(const int16_t *)p;
	case 'i': return *(const int32_t *)p;
	case 'I': return *(const uint32_t *)p;
	default: return *(const int64_t *)p;     /* q Q l L */
	}
}

static bool
jpeg_name_is(void *compressor, CFStringRef name)
{
	CFStringRef n = jpeg_name_offset >= 0 ? *(CFStringRef *)((char *)compressor + jpeg_name_offset) : NULL;

	return n != NULL && CFGetTypeID(n) == CFStringGetTypeID() && CFStringCompare(n, name, 0) == kCFCompareEqualTo;
}

/* A compressor of ours made as COMPRESSOR was (its ivars), or NULL. */
static void *
jpeg_clone(void *compressor, char *said, size_t said_size)
{
	typedef void *(*init_fn)(void *, void *, float, float, int, int, int64_t, void *);
	void *cls = objc.get_class("BWIntermediateJPEGCompressor"), *obj;
	float quality, rate;
	int lo, hi;
	int64_t timeout;

	if (cls == NULL || objc.msg_send == NULL || jpeg_quality_offset < 0 || jpeg_rate_offset < 0 || jpeg_lo_offset < 0 ||
	    jpeg_hi_offset < 0 || jpeg_timeout_offset < 0 || jpeg_name_offset < 0) {
		return NULL;
	}
	quality = *(const float *)((char *)compressor + jpeg_quality_offset);
	rate = *(const float *)((char *)compressor + jpeg_rate_offset);
	lo = (int)jpeg_ivar_int(compressor, jpeg_lo_offset, jpeg_lo_type);
	hi = (int)jpeg_ivar_int(compressor, jpeg_hi_offset, jpeg_hi_type);
	timeout = jpeg_ivar_int(compressor, jpeg_timeout_offset, jpeg_timeout_type);
	/* the init's own rules (it throws otherwise): a quality in (0, 1] with rate 0, or a rate above 0 with quality 0 */
	if (!((rate == 0.0f && quality > 0.0f && quality <= 1.0f) || (rate > 0.0f && quality == 0.0f))) {
		return NULL;
	}
	snprintf(said, said_size, "quality %.2f, rate %.2f, surface pool %d/%d, timeout %lld ms", (double)quality, (double)rate,
	    lo, hi, (long long)timeout);
	obj = ((void *(*)(void *, void *))objc.msg_send)(cls, objc.sel("alloc"));
	if (obj == NULL) {
		return NULL;
	}
	return ((init_fn)objc.msg_send)(obj, objc.sel("initWithCompressionQuality:compressionRate:"
	    "jpegSurfacePoolLowWaterBufferCount:jpegSurfacePoolHighWaterBufferCount:compressedBufferPoolAllocationTimeoutMS:"
	    "name:"), quality, rate, lo, hi, timeout, *(void **)((char *)compressor + jpeg_name_offset));
}

/* On a lane's thread: one JPEG of the copied frame JOB, which it gives up (its copy free again). */
static void *
jpeg_lane_run(void *ctx, unsigned lane, void *encoder, void *job)
{
	struct jpeg_state *st = ctx;
	void *pool = objc.pool_push != NULL ? objc.pool_push() : NULL;
	void *r = jpeg_encode(encoder, job), *sem;

	CFRelease(job);
	/* the semaphore is made at a compressor's first JPEG (and again after a new format): its permits once each */
	if (r != NULL && jpeg_sem_offset >= 0 && (sem = *(void **)((char *)encoder + jpeg_sem_offset)) != NULL &&
	    sem != st->permits_given[lane]) {
		st->permits_given[lane] = sem;
		for (int i = 0; i < JPEG_LANE_PERMITS; i++) {
			dispatch_semaphore_signal((dispatch_semaphore_t)sem);
		}
	}
	if (pool != NULL) {
		objc.pool_pop(pool);
	}
	return r;
}

/* A JPEG never handed back, or a copied frame never encoded (its copy free again). */
static void
jpeg_lane_let_go(void *ctx, void *obj)
{
	(void)ctx;
	CFRelease(obj);
}

static const struct ocl_ops jpeg_lane_ops = { jpeg_lane_run, jpeg_lane_let_go, jpeg_lane_let_go };

struct jpeg_make {
	size_t width, height;
	OSType format;
	unsigned count;
	const char *why;
};

static void jpeg_copies_let_go(void *ctx);

/* On a user-initiated queue: COUNT copies for a frame of WIDTHxHEIGHT FORMAT, made, touched and wired, then given to the set. */
static void
jpeg_make_copies(void *ctx)
{
	struct jpeg_make *mk = ctx;
	CVPixelBufferRef made[OCL_MAX_DEPTH] = { NULL };
	unsigned n = 0, kept = 0, wired = 0;
	uint64_t gen;
	bool idle;
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), create_ns = 0, t;
	size_t bytes = 0;
	CFMutableDictionaryRef attrs = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks,
	    &kCFTypeDictionaryValueCallBacks);
	int align = 64;
	CFNumberRef a = CFNumberCreate(NULL, kCFNumberIntType, &align);

	/*
	 * Plain memory, not IOSurfaces (2026-12-11, zm96: 3 IOSurfaces took 9249.6 and 5734.1 ms here, the guest at 25-38 MiB
	 * free): only CMPhoto's software encoder reads them (macOS's CMPhoto encodes a buffer without an IOSurface the same,
	 * 710 KB in 4.9 ms against 4.9 ms).
	 */
	if (attrs != NULL && a != NULL) {
		CFDictionarySetValue(attrs, kCVPixelBufferBytesPerRowAlignmentKey, a);
		CFDictionarySetValue(attrs, kCVPixelBufferPlaneAlignmentKey, a);
		for (; n < mk->count && n < OCL_MAX_DEPTH; n++) {
			size_t planes;
			bool locked = true;

			t = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			if (CVPixelBufferCreate(NULL, mk->width, mk->height, mk->format, attrs, &made[n]) != kCVReturnSuccess) {
				made[n] = NULL;
				break;
			}
			create_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t;
			if (CVPixelBufferLockBaseAddress(made[n], 0) != kCVReturnSuccess) {
				continue;
			}
			planes = CVPixelBufferGetPlaneCount(made[n]);
			for (size_t p = 0; p < (planes != 0 ? planes : 1); p++) {
				uint8_t *base = planes != 0 ? CVPixelBufferGetBaseAddressOfPlane(made[n], p) : CVPixelBufferGetBaseAddress(made[n]);
				size_t size = planes != 0 ? CVPixelBufferGetBytesPerRowOfPlane(made[n], p) * CVPixelBufferGetHeightOfPlane(made[n], p)
				                          : CVPixelBufferGetBytesPerRow(made[n]) * CVPixelBufferGetHeight(made[n]);

				if (base == NULL) {
					locked = false;
					continue;
				}
				memset(base, 0, size);  /* each page taken here, not by the first copies */
				/* oneios-camera-ahead=0: taken, not wired */
				locked = !oneios_camera_ahead_off() && mlock(base, size) == 0 && locked;
				bytes += size;
			}
			wired += locked;
			CVPixelBufferUnlockBaseAddress(made[n], 0);
		}
	}
	if (a != NULL) {
		CFRelease(a);
	}
	if (attrs != NULL) {
		CFRelease(attrs);
	}
	pthread_mutex_lock(&jpeg_copies.lock);
	jpeg_copies.making = false;
	if (jpeg_copies.width == mk->width && jpeg_copies.height == mk->height && jpeg_copies.format == mk->format) {
		for (unsigned i = 0; i < n && jpeg_copies.n < OCL_MAX_DEPTH; i++) {
			jpeg_copies.bufs[jpeg_copies.n++] = made[i];
			made[i] = NULL;
			kept++;
		}
	}
	idle = jpeg_copies.users == 0;
	gen = jpeg_copies.gen;
	pthread_mutex_unlock(&jpeg_copies.lock);
	oneios_camera_say("jpeg: the lanes' copies %s: %u of %zux%zu '%c%c%c%c' (%.1f MiB, %u wired, not IOSurfaces) in %.1f ms "
	    "on a user-initiated queue, asked %s (made %.1f ms, touched and wired the rest); kept for the process until no staging "
	    "node for %.0f s", kept == n && n != 0 ? "made" : "not used (another size meanwhile, or one not made)", n,
	    mk->width, mk->height, (char)(mk->format >> 24), (char)(mk->format >> 16), (char)(mk->format >> 8),
	    (char)mk->format, (double)bytes / 1048576.0, wired, (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from) / 1e6,
	    mk->why, (double)create_ns / 1e6, (double)JPEG_COPIES_KEEP_NS / 1e9);
	for (unsigned i = 0; i < n; i++) {
		if (made[i] != NULL) {
			CVPixelBufferRelease(made[i]);
		}
	}
	/* no staging node since the ask: let them go later, as at a dealloc */
	if (idle) {
		dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, (int64_t)JPEG_COPIES_KEEP_NS),
		    dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), (void *)(uintptr_t)gen, jpeg_copies_let_go);
	}
	free(mk);
}

/*
 * The set wants WANT copies of WIDTHxHEIGHT FORMAT: copies of another size let go (those a lane still reads go with
 * their frame), the missing ones asked of a user-initiated queue (one making at a time; the next ask makes the rest). WHY for
 * the line. Called with the set's lock held.
 */
static void
jpeg_copies_ask_locked(size_t width, size_t height, OSType format, unsigned want, const char *why)
{
	struct jpeg_make *mk;

	if (width == 0 || height == 0) {
		return;
	}
	if (width != jpeg_copies.width || height != jpeg_copies.height || format != jpeg_copies.format) {
		for (unsigned i = 0; i < jpeg_copies.n; i++) {
			CVPixelBufferRelease(jpeg_copies.bufs[i]);
			jpeg_copies.bufs[i] = NULL;
		}
		jpeg_copies.n = 0;
		jpeg_copies.width = width;
		jpeg_copies.height = height;
		jpeg_copies.format = format;
		jpeg_copies.gen++;
	}
	if (want > OCL_MAX_DEPTH) {
		want = OCL_MAX_DEPTH;
	}
	if (want > jpeg_copies.want) {
		jpeg_copies.want = want;
	}
	if (jpeg_copies.making || jpeg_copies.n >= jpeg_copies.want || (mk = calloc(1, sizeof(*mk))) == NULL) {
		return;
	}
	*mk = (struct jpeg_make){ .width = width, .height = height, .format = format, .count = jpeg_copies.want - jpeg_copies.n,
	    .why = why };
	jpeg_copies.making = true;
	/*
	 * User-initiated (zm112): on the utility queue the job waited for a worker thread while the guest's CPUs were full,
	 * and the copies (about 85 ms made, then touched and wired) took 2.2-23 s in every boot (zm95-zm112), the staging
	 * node's frames left out meanwhile. One job of 16 MiB a camera's start.
	 */
	dispatch_async_f(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), mk, jpeg_make_copies);
}

void
oneios_camera_jpeg_copies_early(size_t width, size_t height, uint32_t format)
{
	static _Atomic int on = -1;
	int was = atomic_load(&on);

	/* Live Photo off (oneios-camera-live-photo=0): no staging node will ask a JPEG, so no copies */
	if (jpeg_lanes_wanted == 0 || orig_new_jpeg == NULL || atomic_load(&jpeg_slave_seen) ||
	    !oneios_camera_live_photo_on()) {
		return;
	}
	if (was < 0) {
		was = !oneios_camera_boot_arg("oneios-camera-jpeg-copies-early=0");
		if (atomic_exchange(&on, was) < 0) {
			oneios_camera_say(was ? "jpeg: the lanes' copies asked at the group's photo graph's start, before the staging "
			                        "node's first frame (oneios-camera-jpeg-copies-early=0: at its new format or first "
			                        "frame, as camera-lens11)" :
			                        "oneios-camera-jpeg-copies-early=0: the lanes' copies asked at the staging node's new "
			                        "format or first frame (as camera-lens11)");
		}
	}
	if (!was) {
		return;
	}
	pthread_mutex_lock(&jpeg_copies.lock);
	jpeg_copies_ask_locked(width, height, (OSType)format, jpeg_lanes_wanted + 1, "at the group's photo graph's start");
	pthread_mutex_unlock(&jpeg_copies.lock);
}

/* At a staging node's prepareForVideoFormat:: its copies asked before its first frame (FORMAT: a BWVideoFormat). */
static void
jpeg_copies_for_format(void *format)
{
	CMFormatDescriptionRef fd = NULL;
	CMVideoDimensions d;
	void *sel;

	if (format == NULL || objc.object_class == NULL || objc.responds == NULL || objc.msg_send == NULL) {
		return;
	}
	/* a BWVideoFormat (24B156): its -formatDescription, not retained */
	if (objc.responds(objc.object_class(format), (sel = objc.sel("formatDescription")))) {
		fd = ((void *(*)(void *, void *))objc.msg_send)(format, sel);
	}
	if (fd == NULL || CFGetTypeID(fd) != CMFormatDescriptionGetTypeID() || CMFormatDescriptionGetMediaType(fd) != kCMMediaType_Video) {
		return;
	}
	d = CMVideoFormatDescriptionGetDimensions(fd);
	if (d.width <= 0 || d.height <= 0) {
		return;
	}
	pthread_mutex_lock(&jpeg_copies.lock);
	jpeg_copies_ask_locked((size_t)d.width, (size_t)d.height, CMFormatDescriptionGetMediaSubType(fd), jpeg_lanes_wanted + 1,
	    "at the staging node's new format");
	pthread_mutex_unlock(&jpeg_copies.lock);
}

/*
 * A copy of frame SBUF in a free copy of the set, as a sample buffer to give a lane, or NULL: *NOT_MADE when the set
 * has none of the frame's size yet (then asked), else every copy is still with a lane. *COPY_NS the copy's time.
 */
static CMSampleBufferRef jpeg_copy_frame(CMSampleBufferRef src, CVPixelBufferRef dst);

static CMSampleBufferRef
jpeg_copy_take(CMSampleBufferRef sbuf, unsigned want, bool *not_made, uint64_t *copy_ns)
{
	CVImageBufferRef pb = CMSampleBufferGetImageBuffer(sbuf);
	size_t width = pb != NULL ? CVPixelBufferGetWidth(pb) : 0, height = pb != NULL ? CVPixelBufferGetHeight(pb) : 0;
	OSType format = pb != NULL ? CVPixelBufferGetPixelFormatType(pb) : 0;
	CMSampleBufferRef job = NULL;
	uint64_t from;

	*not_made = false;
	*copy_ns = 0;
	if (pb == NULL) {
		*not_made = true;
		return NULL;
	}
	pthread_mutex_lock(&jpeg_copies.lock);
	jpeg_copies_ask_locked(width, height, format, want, "at a frame");
	if (jpeg_copies.n == 0) {
		*not_made = true;
	}
	for (unsigned i = 0; i < jpeg_copies.n; i++) {
		if (CFGetRetainCount(jpeg_copies.bufs[i]) == 1) {       /* ours alone: no lane reads it */
			from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			job = jpeg_copy_frame(sbuf, jpeg_copies.bufs[i]);
			*copy_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from;
			break;
		}
	}
	pthread_mutex_unlock(&jpeg_copies.lock);
	return job;
}

/* After JPEG_COPIES_KEEP_NS on a utility queue: the copies let go if no staging node came since (CTX: the set's gen). */
static void
jpeg_copies_let_go(void *ctx)
{
	uint64_t gen = (uint64_t)(uintptr_t)ctx;
	CVPixelBufferRef bufs[OCL_MAX_DEPTH];
	unsigned n = 0;
	size_t bytes = 0;

	pthread_mutex_lock(&jpeg_copies.lock);
	if (jpeg_copies.users == 0 && jpeg_copies.gen == gen && !jpeg_copies.making) {
		n = jpeg_copies.n;
		memcpy(bufs, jpeg_copies.bufs, sizeof(bufs));
		memset(jpeg_copies.bufs, 0, sizeof(jpeg_copies.bufs));
		jpeg_copies.n = 0;
		jpeg_copies.want = 0;
		jpeg_copies.width = jpeg_copies.height = 0;
		jpeg_copies.format = 0;
	}
	pthread_mutex_unlock(&jpeg_copies.lock);
	for (unsigned i = 0; i < n; i++) {
		bytes += CVPixelBufferGetDataSize(bufs[i]);
		CVPixelBufferRelease(bufs[i]);
	}
	if (n != 0) {
		oneios_camera_say("jpeg: the lanes' copies let go: %u (%.1f MiB), no staging node for %.0f s", n,
		    (double)bytes / 1048576.0, (double)JPEG_COPIES_KEEP_NS / 1e9);
	}
}

/* A staging node's state came (+1) or went (-1): the last one gone lets the copies go after JPEG_COPIES_KEEP_NS. */
static void
jpeg_copies_user(int delta)
{
	uint64_t gen = 0;
	bool last;

	pthread_mutex_lock(&jpeg_copies.lock);
	jpeg_copies.users = (unsigned)((int)jpeg_copies.users + delta);
	jpeg_copies.gen++;
	last = jpeg_copies.users == 0;
	gen = jpeg_copies.gen;
	pthread_mutex_unlock(&jpeg_copies.lock);
	if (last) {
		dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, (int64_t)JPEG_COPIES_KEEP_NS),
		    dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), (void *)(uintptr_t)gen, jpeg_copies_let_go);
	}
}

/* The state of a staging node's primary compressor, retained (made at its first frame), or NULL: not one, or no lanes. */
static struct jpeg_state *
jpeg_state_for(void *compressor)
{
	struct jpeg_state *st = NULL;
	char said[128] = "";
	unsigned slot = JPEG_STATES, clones = 0;

	pthread_mutex_lock(&jpeg_states_lock);
	for (unsigned i = 0; i < JPEG_STATES; i++) {
		if (jpeg_states[i] != NULL && jpeg_states[i]->compressor == compressor) {
			st = jpeg_states[i];
			atomic_fetch_add(&st->refs, 1);
			pthread_mutex_unlock(&jpeg_states_lock);
			return st;
		}
		if (jpeg_states[i] == NULL && slot == JPEG_STATES) {
			slot = i;
		}
	}
	pthread_mutex_unlock(&jpeg_states_lock);
	if (jpeg_name_is(compressor, CFSTR("synchronizedSlaveJPEGCompressor"))) {
		if (!atomic_exchange(&jpeg_slave_seen, true)) {
			oneios_camera_say("jpeg: a synchronized slave frame's JPEG compressor (spatial over capture): the staging "
			    "node's JPEGs are made on its queue from now on, no lanes (its slave JPEG goes with the primary one of the "
			    "same frame)");
		}
		return NULL;
	}
	if (slot == JPEG_STATES || atomic_load(&jpeg_slave_seen) || !jpeg_name_is(compressor, CFSTR("intermediateJPEGCompressor")) ||
	    (st = calloc(1, sizeof(*st))) == NULL) {
		return NULL;
	}
	st->compressor = compressor;
	st->refs = 2;   /* the table's and the caller's */
	st->alive = true;
	pthread_mutex_init(&st->lock, NULL);
	st->encoders[0] = compressor;
	st->lanes = 1;
	for (unsigned i = 1; i < jpeg_lanes_wanted; i++) {
		if ((st->encoders[i] = jpeg_clone(compressor, said, sizeof(said))) == NULL) {
			break;
		}
		st->lanes++;
		clones++;
	}
	st->depth = st->lanes + 1;
	st->pipe = ocl_create(st->lanes, st->depth, st->encoders, &jpeg_lane_ops, st, "oneios-jpeg-lane", jpeg_lanes_tier);
	if (st->pipe == NULL) {
		for (unsigned i = 1; i < st->lanes; i++) {
			CFRelease(st->encoders[i]);
		}
		oneios_camera_say("jpeg: the staging node's compressor: no lane threads, its JPEGs stay on its queue");
		pthread_mutex_destroy(&st->lock);
		free(st);
		return NULL;
	}
	pthread_mutex_lock(&jpeg_states_lock);
	jpeg_states[slot] = st;
	pthread_mutex_unlock(&jpeg_states_lock);
	jpeg_copies_user(1);
	oneios_camera_say("jpeg: the staging node's compressor: %u lanes off its queue at %s QoS (%u of %u compressors of ours "
	    "made%s%s); each frame copied into one of %u copies of ours (the preview buffer held only for the copy), a frame "
	    "left out when no copy is free%s; the JPEG handed back the oldest one done (none when none is)", st->lanes,
	    ocl_tier_name(jpeg_lanes_tier), clones, jpeg_lanes_wanted - 1, said[0] != 0 ? ": " : "", said,
	    st->depth, jpeg_wait_ns == JPEG_WAIT_FOREVER ? " (oneios-camera-jpeg-skip=0: a lane's end waited for)" : "");
	return st;
}

/* The state of COMPRESSOR if it has one, retained, without making one. */
static struct jpeg_state *
jpeg_state_find(void *compressor, bool remove)
{
	struct jpeg_state *st = NULL;

	pthread_mutex_lock(&jpeg_states_lock);
	for (unsigned i = 0; i < JPEG_STATES; i++) {
		if (jpeg_states[i] != NULL && jpeg_states[i]->compressor == compressor) {
			st = jpeg_states[i];
			if (remove) {
				jpeg_states[i] = NULL;  /* the table's reference goes to the caller */
			} else {
				atomic_fetch_add(&st->refs, 1);
			}
			break;
		}
	}
	pthread_mutex_unlock(&jpeg_states_lock);
	return st;
}

/* SRC's pixels and attachments in DST (same size and format). */
static bool
jpeg_copy_pixels(CVPixelBufferRef src, CVPixelBufferRef dst)
{
	size_t planes = CVPixelBufferGetPlaneCount(src);
	bool ok = planes == CVPixelBufferGetPlaneCount(dst);
	CFDictionaryRef a;

	if (!ok || CVPixelBufferLockBaseAddress(src, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
		return false;
	}
	if (CVPixelBufferLockBaseAddress(dst, 0) != kCVReturnSuccess) {
		CVPixelBufferUnlockBaseAddress(src, kCVPixelBufferLock_ReadOnly);
		return false;
	}
	for (size_t p = 0; ok && p < (planes != 0 ? planes : 1); p++) {
		const uint8_t *s = planes != 0 ? CVPixelBufferGetBaseAddressOfPlane(src, p) : CVPixelBufferGetBaseAddress(src);
		uint8_t *d = planes != 0 ? CVPixelBufferGetBaseAddressOfPlane(dst, p) : CVPixelBufferGetBaseAddress(dst);
		size_t sb = planes != 0 ? CVPixelBufferGetBytesPerRowOfPlane(src, p) : CVPixelBufferGetBytesPerRow(src);
		size_t db = planes != 0 ? CVPixelBufferGetBytesPerRowOfPlane(dst, p) : CVPixelBufferGetBytesPerRow(dst);
		size_t rows = planes != 0 ? CVPixelBufferGetHeightOfPlane(src, p) : CVPixelBufferGetHeight(src);

		if (s == NULL || d == NULL) {
			ok = false;
		} else if (sb == db) {
			memcpy(d, s, sb * rows);
		} else {
			for (size_t y = 0; y < rows; y++) {
				memcpy(d + y * db, s + y * sb, sb < db ? sb : db);
			}
		}
	}
	CVPixelBufferUnlockBaseAddress(dst, 0);
	CVPixelBufferUnlockBaseAddress(src, kCVPixelBufferLock_ReadOnly);
	if (!ok) {
		return false;
	}
	CVBufferRemoveAllAttachments(dst);
	if ((a = CVBufferCopyAttachments(src, kCVAttachmentMode_ShouldPropagate)) != NULL) {
		CVBufferSetAttachments(dst, a, kCVAttachmentMode_ShouldPropagate);
		CFRelease(a);
	}
	if ((a = CVBufferCopyAttachments(src, kCVAttachmentMode_ShouldNotPropagate)) != NULL) {
		CVBufferSetAttachments(dst, a, kCVAttachmentMode_ShouldNotPropagate);
		CFRelease(a);
	}
	return true;
}

/* A sample buffer of DST holding SRC's frame (pixels, timing, the attachments of both), or NULL. */
static CMSampleBufferRef
jpeg_copy_frame(CMSampleBufferRef src, CVPixelBufferRef dst)
{
	CVImageBufferRef pb = CMSampleBufferGetImageBuffer(src);
	CMVideoFormatDescriptionRef fmt = NULL;
	CMSampleBufferRef out = NULL;
	CMSampleTimingInfo t;
	CFDictionaryRef a;

	if (pb == NULL || !jpeg_copy_pixels(pb, dst)) {
		return NULL;
	}
	if (CMSampleBufferGetSampleTimingInfo(src, 0, &t) != noErr) {
		t.duration = kCMTimeInvalid;
		t.presentationTimeStamp = CMSampleBufferGetPresentationTimeStamp(src);
		t.decodeTimeStamp = kCMTimeInvalid;
	}
	if (CMVideoFormatDescriptionCreateForImageBuffer(NULL, dst, &fmt) != noErr) {
		return NULL;
	}
	if (CMSampleBufferCreateReadyWithImageBuffer(NULL, dst, fmt, &t, &out) != noErr) {
		out = NULL;
	}
	CFRelease(fmt);
	if (out == NULL) {
		return NULL;
	}
	if ((a = CMCopyDictionaryOfAttachments(NULL, src, kCMAttachmentMode_ShouldPropagate)) != NULL) {
		CMSetAttachments(out, a, kCMAttachmentMode_ShouldPropagate);
		CFRelease(a);
	}
	if ((a = CMCopyDictionaryOfAttachments(NULL, src, kCMAttachmentMode_ShouldNotPropagate)) != NULL) {
		CMSetAttachments(out, a, kCMAttachmentMode_ShouldNotPropagate);
		CFRelease(a);
	}
	return out;
}

/* The staging node's call for frame SBUF, on lanes: never waits for an encode, never keeps SBUF. ST locked inside. */
static void *
jpeg_lanes_call(struct jpeg_state *st, CMSampleBufferRef sbuf)
{
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), waited = 0, copy_ns = 0, now, took;
	CMSampleBufferRef job = NULL;
	void *r = NULL;
	unsigned dropped;
	bool got, not_made = false;

	pthread_mutex_lock(&st->lock);
	if (st->off || atomic_load(&jpeg_slave_seen)) {
		if (!st->off) {
			st->off = true;
			dropped = ocl_drain(st->pipe);
			st->dropped += dropped;
			oneios_camera_say("jpeg: the staging node's compressor back on its queue (a slave frame's compressor seen): "
			    "%u frames of the lanes dropped", dropped);
		}
		pthread_mutex_unlock(&st->lock);
		return jpeg_encode(st->compressor, sbuf);
	}
	got = ocl_get(st->pipe, &r);
	if (jpeg_wait_ns == JPEG_WAIT_FOREVER) {
		(void)ocl_wait_room(st->pipe, JPEG_WAIT_FOREVER, &waited);      /* oneios-camera-jpeg-skip=0 */
		if (waited > 1000000000ull && !st->said_wait) {
			st->said_wait = true;
			oneios_camera_say("jpeg: the staging node waited %.0f ms for a lane (oneios-camera-jpeg-skip=0; said once)",
			    (double)waited / 1e6);
		}
	}
	job = jpeg_copy_take(sbuf, st->depth, &not_made, &copy_ns);
	if (job != NULL && ocl_put(st->pipe, (void *)job)) {
		st->given_total++;
		st->win_given++;
		st->win_copy_ns += copy_ns;
	} else {
		if (job != NULL) {
			CFRelease(job);         /* no room: the copy free again */
			st->win_no_room++;
		} else if (not_made) {
			st->win_not_made++;
		} else {
			st->win_no_copy++;
		}
		st->left_total++;
	}
	if (got && r != NULL) {
		st->win_handed++;
	} else {
		st->win_none++;
	}
	now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	took = now - from;
	st->win_calls++;
	st->win_call_ns += took;
	st->win_wait_ns += waited;
	if (took > st->win_call_max) {
		st->win_call_max = took;
	}
	if (st->win_from == 0) {
		st->win_from = now;
	} else if (now - st->win_from >= JPEG_WINDOW_NS) {
		double s = (double)(now - st->win_from) / 1e9;
		uint64_t left = st->win_no_copy + st->win_not_made + st->win_no_room;
		uint64_t en = atomic_exchange(&jpeg_enc_n, 0), ens = atomic_exchange(&jpeg_enc_ns, 0);
		uint64_t ecpu = atomic_exchange(&jpeg_enc_cpu_ns, 0);

		oneios_camera_say("jpeg: 10 s, the Live Photo's intermediate JPEGs on %u lanes: %llu frames came (%.1f fps), %llu "
		    "given to the lanes (%.1f fps, copied in %.2f ms each), %llu left out (%.1f fps: %llu no copy free, the lanes "
		    "busy; %llu the copies not made yet; %llu no room); %llu JPEGs handed back (%.1f fps), %llu calls handed back "
		    "none; the staging node's call (its hold of the preview buffer) %.2f ms a frame, at most %.1f ms%s; %llu "
		    "dropped at flush so far", st->lanes, (unsigned long long)st->win_calls, (double)st->win_calls / s,
		    (unsigned long long)st->win_given, (double)st->win_given / s,
		    st->win_given != 0 ? (double)st->win_copy_ns / (double)st->win_given / 1e6 : 0.0, (unsigned long long)left,
		    (double)left / s, (unsigned long long)st->win_no_copy, (unsigned long long)st->win_not_made,
		    (unsigned long long)st->win_no_room, (unsigned long long)st->win_handed, (double)st->win_handed / s,
		    (unsigned long long)st->win_none, (double)st->win_call_ns / (double)st->win_calls / 1e6,
		    (double)st->win_call_max / 1e6, jpeg_wait_ns == JPEG_WAIT_FOREVER ? " (a lane waited for: jpeg-skip=0)" : "",
		    (unsigned long long)st->dropped);
		oneios_camera_say("jpeg: 10 s, the lanes' encodes: %llu done at %s QoS, %.1f ms each, %.1f ms of it on a CPU (the "
		    "lane's own thread; the rest it waited: for a CPU, a page or a permit)", (unsigned long long)en,
		    ocl_tier_name(jpeg_lanes_tier), en != 0 ? (double)ens / (double)en / 1e6 : 0.0,
		    en != 0 ? (double)ecpu / (double)en / 1e6 : 0.0);
		st->win_from = now;
		st->win_calls = st->win_given = st->win_copy_ns = st->win_no_copy = st->win_not_made = st->win_no_room = 0;
		st->win_handed = st->win_none = st->win_call_ns = st->win_call_max = st->win_wait_ns = 0;
	}
	pthread_mutex_unlock(&st->lock);
	return r;
}

static void *
hook_new_jpeg(void *self, void *cmd, void *sbuf)
{
	struct jpeg_state *st;
	void *r;

	(void)cmd;
	if (jpeg_lanes_wanted == 0 || sbuf == NULL || (st = jpeg_state_for(self)) == NULL) {
		return jpeg_encode(self, sbuf);
	}
	r = jpeg_lanes_call(st, (CMSampleBufferRef)sbuf);
	jpeg_state_release(st);
	return r;
}

/*
 * A flush or a new format: under ST's lock (no frame given meanwhile), the frames not encoded yet discarded, the running
 * ones waited for and what was not handed back dropped. A new format lets the compressors go and make a new semaphore,
 * maybe at the same address: the next JPEG of each lane gives its permits again.
 */
static void
jpeg_lanes_reset_locked(struct jpeg_state *st, bool new_format)
{
	st->dropped += st->pipe != NULL ? ocl_drain(st->pipe) : 0;
	for (unsigned i = 0; new_format && i < st->lanes; i++) {
		st->permits_given[i] = NULL;     /* the lanes are idle now */
	}
}

static void
hook_jpeg_flush(void *self, void *cmd)
{
	struct jpeg_state *st = jpeg_state_find(self, false);

	if (st == NULL) {
		orig_jpeg_flush(self, cmd);
		return;
	}
	pthread_mutex_lock(&st->lock);
	jpeg_lanes_reset_locked(st, false);
	for (unsigned i = 1; i < st->lanes; i++) {
		orig_jpeg_flush(st->encoders[i], cmd);
	}
	orig_jpeg_flush(self, cmd);
	pthread_mutex_unlock(&st->lock);
	jpeg_state_release(st);
}

static void
hook_jpeg_prepare(void *self, void *cmd, void *format)
{
	struct jpeg_state *st = jpeg_state_find(self, false);

	/* the staging node's copies made now, before its first frame */
	if (jpeg_lanes_wanted != 0 && !atomic_load(&jpeg_slave_seen) &&
	    (st != NULL || jpeg_name_is(self, CFSTR("intermediateJPEGCompressor")))) {
		jpeg_copies_for_format(format);
	}
	if (st == NULL) {
		orig_jpeg_prepare(self, cmd, format);
		return;
	}
	pthread_mutex_lock(&st->lock);
	jpeg_lanes_reset_locked(st, true);
	for (unsigned i = 1; i < st->lanes; i++) {
		orig_jpeg_prepare(st->encoders[i], cmd, format);
	}
	orig_jpeg_prepare(self, cmd, format);
	pthread_mutex_unlock(&st->lock);
	jpeg_state_release(st);
}

static void
hook_jpeg_dealloc(void *self, void *cmd)
{
	struct jpeg_state *st = jpeg_state_find(self, true);
	struct ocl_pipe *pipe;
	unsigned dropped;

	if (st != NULL) {
		pthread_mutex_lock(&st->lock);
		st->alive = false;
		pipe = st->pipe;
		st->pipe = NULL;
		dropped = pipe != NULL ? ocl_drain(pipe) : 0;
		st->dropped += dropped;
		pthread_mutex_unlock(&st->lock);
		ocl_destroy(pipe);
		for (unsigned i = 1; i < st->lanes; i++) {
			CFRelease(st->encoders[i]);
		}
		oneios_camera_say("jpeg: a staging node's compressor let go: %llu frames given to %u lanes, %llu left out (no copy "
		    "free), %llu not handed back (dropped at flush, new format or here)", (unsigned long long)st->given_total,
		    st->lanes, (unsigned long long)st->left_total, (unsigned long long)st->dropped);
		jpeg_copies_user(-1);
		jpeg_state_release(st);
	}
	orig_jpeg_dealloc(self, cmd);
}

/* oneios-camera-jpeg-lanes=N: 0 (the JPEGs on the staging node's queue, as zm90) to OCL_MAX_LANES; JPEG_LANES_DEFAULT. */
static unsigned
jpeg_lanes_setting(void)
{
	char arg[48];

	for (unsigned n = 0; n <= OCL_MAX_LANES; n++) {
		snprintf(arg, sizeof(arg), "oneios-camera-jpeg-lanes=%u", n);
		if (oneios_camera_boot_arg(arg)) {
			return n;
		}
	}
	return JPEG_LANES_DEFAULT;
}

/*
 * oneios-camera-jpeg-quality=N (0-100 percent, 0 CMCapture's byte budget; JPEG_QUALITY_DEFAULT),
 * oneios-camera-jpeg-skip=0 (a frame with no room waits for a lane's end, the preview buffer held meanwhile; by default
 * it is left out), oneios-camera-jpeg-utility=0 (the lanes at user-initiated QoS, as camera-jpeg1/2),
 * oneios-camera-jpeg-qos=utility (the lanes at utility QoS, as camera-jpeg3 to camera-lens11; by default default QoS),
 * and the quality keys of CMPhoto.
 */
static void
jpeg_settings(void)
{
	CFStringRef *k;
	unsigned long v;

	if (boot_arg_number("oneios-camera-jpeg-quality=", &v) && v <= 100) {
		jpeg_quality = (unsigned)v;
	}
	if (oneios_camera_boot_arg("oneios-camera-jpeg-skip=0")) {
		jpeg_wait_ns = JPEG_WAIT_FOREVER;
	}
	if (oneios_camera_boot_arg("oneios-camera-jpeg-utility=0")) {
		jpeg_lanes_tier = OCL_TIER_USER_INITIATED;
	} else if (oneios_camera_boot_arg("oneios-camera-jpeg-qos=utility")) {
		jpeg_lanes_tier = OCL_TIER_UTILITY;
	}
	jpeg_qtype_key = (k = dlsym(RTLD_DEFAULT, "kCMPhotoCompressionOption_QualityControllerType")) != NULL ? *k : NULL;
	jpeg_qparams_key = (k = dlsym(RTLD_DEFAULT, "kCMPhotoCompressionOption_QualityControllerParameters")) != NULL ? *k : NULL;
	jpeg_qvalue_key = (k = dlsym(RTLD_DEFAULT, "kCMPhotoQualityControllerParameter_QualityValue")) != NULL ? *k : NULL;
	if (jpeg_quality != 0 && (jpeg_qtype_key == NULL || jpeg_qparams_key == NULL || jpeg_qvalue_key == NULL)) {
		oneios_camera_say("jpeg: CMPhoto's quality keys not found: the intermediate JPEGs keep CMCapture's byte budget");
		jpeg_quality = 0;
	}
}

/* The lanes' ivars and the compressor's flush, prepareForVideoFormat: and dealloc wrapped; false: no lanes. */
static bool
jpeg_lanes_install(void *cls, void *(*get_ivar)(void *, const char *), ptrdiff_t (*ivar_offset)(void *))
{
	const char *(*ivar_type)(void *) = dlsym(RTLD_DEFAULT, "ivar_getTypeEncoding");
	void *name = get_ivar(cls, "_name"), *sem = get_ivar(cls, "_backPressureSemaphore");
	void *quality = get_ivar(cls, "_compressionQuality"), *rate = get_ivar(cls, "_compressionRate");
	void *lo = get_ivar(cls, "_jpegSurfacePoolLowWaterBufferCount"), *hi = get_ivar(cls, "_jpegSurfacePoolHighWaterBufferCount");
	void *timeout = get_ivar(cls, "_compressedBufferPoolAllocationTimeoutMS");
	void *flush = objc.instance_method(cls, objc.sel("flush"));
	void *prepare = objc.instance_method(cls, objc.sel("prepareForVideoFormat:"));
	void *dealloc = objc.instance_method(cls, objc.sel("dealloc"));
	const char *t;

	if (name == NULL || sem == NULL || flush == NULL || prepare == NULL || dealloc == NULL || ivar_type == NULL) {
		oneios_camera_say("jpeg: no lanes for the Live Photo's JPEGs (ivars _name %s, _backPressureSemaphore %s; methods "
		    "flush %s, prepareForVideoFormat: %s, dealloc %s): on the staging node's queue", name != NULL ? "found" : "missing",
		    sem != NULL ? "found" : "missing", flush != NULL ? "found" : "missing", prepare != NULL ? "found" : "missing",
		    dealloc != NULL ? "found" : "missing");
		return false;
	}
	jpeg_name_offset = ivar_offset(name);
	jpeg_sem_offset = ivar_offset(sem);
	/* the clones' init arguments: one lane only when one is missing or of an unexpected type */
	if (quality != NULL && rate != NULL && lo != NULL && hi != NULL && timeout != NULL &&
	    (t = ivar_type(quality)) != NULL && t[0] == 'f' && (t = ivar_type(rate)) != NULL && t[0] == 'f' &&
	    (t = ivar_type(lo)) != NULL && strchr("cCsSiIqQlL", t[0]) != NULL && (jpeg_lo_type = t[0]) != 0 &&
	    (t = ivar_type(hi)) != NULL && strchr("cCsSiIqQlL", t[0]) != NULL && (jpeg_hi_type = t[0]) != 0 &&
	    (t = ivar_type(timeout)) != NULL && strchr("cCsSiIqQlL", t[0]) != NULL && (jpeg_timeout_type = t[0]) != 0) {
		jpeg_quality_offset = ivar_offset(quality);
		jpeg_rate_offset = ivar_offset(rate);
		jpeg_lo_offset = ivar_offset(lo);
		jpeg_hi_offset = ivar_offset(hi);
		jpeg_timeout_offset = ivar_offset(timeout);
	} else if (jpeg_lanes_wanted > 1) {
		oneios_camera_say("jpeg: the compressor's init arguments not read (an ivar missing or of another type): one lane");
		jpeg_lanes_wanted = 1;
	}
	orig_jpeg_flush = (void (*)(void *, void *))objc.set_imp(flush, (oneios_objc_imp_t)hook_jpeg_flush);
	orig_jpeg_prepare = (void (*)(void *, void *, void *))objc.set_imp(prepare, (oneios_objc_imp_t)hook_jpeg_prepare);
	orig_jpeg_dealloc = (void (*)(void *, void *))objc.set_imp(dealloc, (oneios_objc_imp_t)hook_jpeg_dealloc);
	return true;
}

static void
jpeg_install(bool force)
{
	static bool done;
	void *(*get_ivar)(void *, const char *);
	ptrdiff_t (*ivar_offset)(void *);
	bool (*hw_available)(void);
	CFStringRef *key;
	void *cls, *ivar, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL || objc.set_imp == NULL) {
		return;
	}
	hw_available = (bool (*)(void))dlsym(RTLD_DEFAULT, "CMPhotoUnifiedJPEGEncoderIsHardwareAvailable");
	if (!force && hw_available != NULL && hw_available()) {
		return; /* real JPEG hardware: nothing to do */
	}
	key = dlsym(RTLD_DEFAULT, "kCMPhotoCompressionOption_RequireHardwareCodec");
	get_ivar = dlsym(RTLD_DEFAULT, "class_getInstanceVariable");
	ivar_offset = dlsym(RTLD_DEFAULT, "ivar_getOffset");
	cls = objc.get_class("BWIntermediateJPEGCompressor");
	ivar = cls != NULL && get_ivar != NULL ? get_ivar(cls, "_compressionOptions") : NULL;
	jpeg_sel = objc.sel("newJPEGSampleBufferFromUncompressedSampleBuffer:");
	m = cls != NULL ? objc.instance_method(cls, jpeg_sel) : NULL;
	if (key == NULL || *key == NULL || ivar == NULL || ivar_offset == NULL || m == NULL) {
		if (cls != NULL) {
			oneios_camera_say("jpeg: no JPEG hardware, but the intermediate compressor is not wrapped (key %s, ivar %s, method %s)",
			    key != NULL ? "found" : "missing", ivar != NULL ? "found" : "missing", m != NULL ? "found" : "missing");
		}
		return;
	}
	done = true;    /* not before: the Mac test installs again once CMCapture is loaded */
	jpeg_require_hw = *key;
	jpeg_options_offset = ivar_offset(ivar);
	jpeg_lanes_wanted = jpeg_lanes_setting();
	jpeg_settings();
	if (jpeg_lanes_wanted != 0 && !jpeg_lanes_install(cls, get_ivar, ivar_offset)) {
		jpeg_lanes_wanted = 0;
	}
	orig_new_jpeg = (void *(*)(void *, void *, void *))objc.set_imp(m, (oneios_objc_imp_t)hook_new_jpeg);
	oneios_camera_say("jpeg: no JPEG hardware (CMPhoto): intermediate JPEG compressors are given CMPhoto's software encoder, "
	    "at quality %.2f (0: CMCapture's byte budget); the Live Photo staging node's on %u lanes off its queue "
	    "(oneios-camera-jpeg-lanes=0: on its queue, as zm90) at %s QoS (oneios-camera-jpeg-qos=utility: utility, as "
	    "camera-lens11; oneios-camera-jpeg-utility=0: user-initiated); "
	    "a frame left out when no copy is free, not waited for (%s)", (double)jpeg_quality / 100.0, jpeg_lanes_wanted,
	    ocl_tier_name(jpeg_lanes_tier),
	    jpeg_wait_ns == JPEG_WAIT_FOREVER ? "oneios-camera-jpeg-skip=0: a lane's end waited for" : "jpeg-skip=0 waits");
}

void
oneios_camera_software_intermediate_jpeg(void)
{
	jpeg_install(false);
}

#ifdef ONEIOS_CAMERA_SAY_STDERR
/* The host test on a Mac (tests/test_jpeg_mac.m): the same wrappers where CMPhoto has JPEG hardware. */
void
oneios_camera_intermediate_jpeg_for_test(void)
{
	jpeg_install(true);
}
#endif

/*
 * The Live Photo's intermediate JPEGs decoded in software (2026-12-11, docs/camera-pipeline.md 3.7, 5.2; zm65 to zm70:
 * "CMPhotoDecompressionSession signalled err=-16992 at <>:930" and "JPEGDecompressSurface : Picture decode failed:
 * E00002CD" 3 to 4 times a Live Photo, the movie then audio only and -11800). The frames the staging node compressed
 * (above) are decoded by a BWPhotoDecompressor (the movie's tail pipeline, irisIntermediateJPEGPhotoDecompressorNode).
 * Its direct -_setupDecompressionOptions makes the options { HighPriority YES, ForceHighSpeed NO, AccelerationMode 2 }
 * with the output pixel format and size, kept in the _decompressionOptions ivar; in CMPhoto 24B156
 * CMPhotoUnifiedJPEGDecoderShouldUseHWForOperation answers hardware for mode 2 whatever the machine has (then
 * CMPhotoDecompressionSessionCopyPooledJPEGHWSession finds no AppleJPEGDriver: -16992), software for mode 1, and for
 * mode 0 hardware only when there is some; the modes are 0..2 (3 and up: an error at :0x1280).
 * Where CMPhoto says it has no JPEG decoder hardware, a decompressor whose options say mode 2 gets a copy that says 1
 * (software). What it decodes: the compressor's JFIF of one 8-bit 4:2:0 image (codec 'jpeg', BitDepth 8 for an
 * 8-bit frame, 12 for a 10-bit one, written by the same CMPhoto in software), which CMPhoto's software decoder reads.
 * The options are made lazily inside the first decode (-_setupResources), so the wrappers of the two public decode
 * methods look before and after each call, and a first decode that failed with the options just rewritten is done
 * again: no frame is lost. Lines: once at install, once a process at the first rewrite ("jpeg: a photo decompressor
 * ... AccelerationMode 2 -> 1"), and the decodes done and failed at 1, 2, 4, 8 ... ("jpeg: N intermediate JPEGs
 * decoded in software, M failed"). Boot argument oneios-camera-jpeg-decode=hardware keeps CMCapture's options (the
 * rollback: every Live Photo frame fails to decode, as zm70).
 */
#define JPEG_DECODE_SOFTWARE 1          /* kCMPhotoDecompressionOption_AccelerationMode: 0 CMPhoto's choice, 1 software, 2 hardware */
#define JPEG_DECODE_HARDWARE 2

static void *(*orig_dec_sbuf)(void *, void *, void *);
static void *(*orig_dec_pbuf)(void *, void *, void *);
static ptrdiff_t dec_options_offset = -1;
static CFStringRef dec_accel_key;
static _Atomic int dec_rewritten;
static _Atomic unsigned dec_done, dec_failed;

bool
oneios_camera_decompression_options_software(const void **slot, const void *accel_key)
{
	CFDictionaryRef d = *slot;
	CFMutableDictionaryRef m;
	CFNumberRef n;
	const void *mode;
	int32_t value = 0, software = JPEG_DECODE_SOFTWARE;

	if (d == NULL || accel_key == NULL || CFGetTypeID(d) != CFDictionaryGetTypeID() ||
	    (mode = CFDictionaryGetValue(d, accel_key)) == NULL || CFGetTypeID(mode) != CFNumberGetTypeID() ||
	    !CFNumberGetValue(mode, kCFNumberSInt32Type, &value) || value != JPEG_DECODE_HARDWARE) {
		return false;
	}
	if ((m = CFDictionaryCreateMutableCopy(NULL, 0, d)) == NULL) {
		return false;
	}
	if ((n = CFNumberCreate(NULL, kCFNumberSInt32Type, &software)) == NULL) {
		CFRelease(m);
		return false;
	}
	CFDictionarySetValue(m, accel_key, n);
	CFRelease(n);
	*slot = m;      /* our reference replaces the one the decompressor took (alloc, init) */
	CFRelease(d);
	return true;
}

static bool
dec_options_fix(void *decompressor)
{
	if (decompressor == NULL || !oneios_camera_decompression_options_software(
	    (const void **)((char *)decompressor + dec_options_offset), dec_accel_key)) {
		return false;
	}
	if (atomic_fetch_add(&dec_rewritten, 1) == 0) {
		oneios_camera_say("jpeg: a photo decompressor asked hardware-only JPEG decode, which this phone has not: "
		    "CMPhoto's software decoder takes it (AccelerationMode 2 -> 1; said once)");
	}
	return true;
}

static void *
dec_call(void *(*orig)(void *, void *, void *), void *self, void *cmd, void *sbuf)
{
	void *r;
	unsigned done, failed;

	(void)dec_options_fix(self);
	r = orig(self, cmd, sbuf);
	if (dec_options_fix(self) && r == NULL) {
		r = orig(self, cmd, sbuf);      /* the first decode made the options and asked hardware: once more in software */
	}
	done = atomic_fetch_add(&dec_done, 1) + 1;
	failed = r == NULL ? atomic_fetch_add(&dec_failed, 1) + 1 : atomic_load(&dec_failed);
	if ((done & (done - 1)) == 0 || (r == NULL && (failed & (failed - 1)) == 0)) {
		oneios_camera_say("jpeg: %u intermediate JPEGs decoded in software, %u failed%s", done - failed, failed,
		    r == NULL ? " (this one: see CMPhoto's line before)" : "");
	}
	return r;
}

static void *
hook_dec_sbuf(void *self, void *cmd, void *sbuf)
{
	return dec_call(orig_dec_sbuf, self, cmd, sbuf);
}

static void *
hook_dec_pbuf(void *self, void *cmd, void *sbuf)
{
	return dec_call(orig_dec_pbuf, self, cmd, sbuf);
}

void
oneios_camera_software_jpeg_decode(void)
{
	static bool done;
	void *(*get_ivar)(void *, const char *);
	ptrdiff_t (*ivar_offset)(void *);
	bool (*hw_available)(void);
	CFStringRef *key;
	void *cls, *ivar, *sbuf, *pbuf;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL || objc.set_imp == NULL) {
		return;
	}
	done = true;
	hw_available = (bool (*)(void))dlsym(RTLD_DEFAULT, "CMPhotoUnifiedJPEGDecoderHardwareAvailable");
	if (hw_available != NULL && hw_available()) {
		return; /* real JPEG hardware: nothing to do */
	}
	cls = objc.get_class("BWPhotoDecompressor");
	if (cls == NULL) {
		return; /* no CMCapture here */
	}
	if (oneios_camera_boot_arg("oneios-camera-jpeg-decode=hardware")) {
		oneios_camera_say("jpeg: oneios-camera-jpeg-decode=hardware: photo decompressors keep CMCapture's hardware-only "
		    "JPEG decode (AccelerationMode 2: a Live Photo's frames fail -16992 here)");
		return;
	}
	key = dlsym(RTLD_DEFAULT, "kCMPhotoDecompressionOption_AccelerationMode");
	get_ivar = dlsym(RTLD_DEFAULT, "class_getInstanceVariable");
	ivar_offset = dlsym(RTLD_DEFAULT, "ivar_getOffset");
	ivar = get_ivar != NULL ? get_ivar(cls, "_decompressionOptions") : NULL;
	sbuf = objc.instance_method(cls, objc.sel("newUncompressedSampleBufferFromSampleBuffer:"));
	pbuf = objc.instance_method(cls, objc.sel("newUncompressedPixelBufferFromSampleBuffer:"));
	if (key == NULL || *key == NULL || ivar == NULL || ivar_offset == NULL || (sbuf == NULL && pbuf == NULL)) {
		oneios_camera_say("jpeg: no JPEG decoder hardware, but the photo decompressor is not wrapped (key %s, ivar %s, "
		    "methods %s): its JPEG decode stays hardware-only", key != NULL && *key != NULL ? "found" : "missing",
		    ivar != NULL ? "found" : "missing", sbuf != NULL || pbuf != NULL ? "found" : "missing");
		return;
	}
	dec_accel_key = *key;
	dec_options_offset = ivar_offset(ivar);
	if (sbuf != NULL) {
		orig_dec_sbuf = (void *(*)(void *, void *, void *))objc.set_imp(sbuf, (oneios_objc_imp_t)hook_dec_sbuf);
	}
	if (pbuf != NULL) {
		orig_dec_pbuf = (void *(*)(void *, void *, void *))objc.set_imp(pbuf, (oneios_objc_imp_t)hook_dec_pbuf);
	}
	oneios_camera_say("jpeg: no JPEG decoder hardware (CMPhoto): photo decompressors decode in software "
	    "(AccelerationMode 1 for CMCapture's 2; %d of 2 decode methods wrapped)", (sbuf != NULL) + (pbuf != NULL));
}

/*
 * A lens's streaming outputs that find no output ID, named (a lasting tool, zm5/zm6 2026-12-10). With the Triple device,
 * -[BWMultiStreamCameraSourceNode _updateOutputIDMappingsForStreamingOutputs] returned -12780 for a lens
 * (BWMultiStreamCameraSourceNode.m:5198, then :2022 and :1781): each of the node's streaming outputs (preview, video
 * capture, their "secondary" twins) needs one of the stream's three IDs (PrimaryScaler, SecondaryScaler,
 * IntermediateTap), and which ones count depends on the node configuration's flags and the stream's answers. The
 * node methods that decide it are direct (no selector, nothing to wrap), so -configure: (BWMultiStreamCameraSourceNode.m:1781
 * is its bail) is wrapped: it answers unchanged, and on an error says the lens, its configuration's flags and the stream's
 * outputs, once per distinct line ("output ids: ...").
 */
static int32_t (*orig_update_output_ids)(void *, void *, void *);

static int32_t
hook_update_output_ids(void *self, void *cmd, void *given)
{
	static uint32_t said[16];
	static unsigned n_said;
	static const char *const flags[] = { "previewOutputEnabled", "videoCaptureOutputEnabled",
		"secondaryPreviewOutputEnabled", "secondaryVideoCaptureOutputEnabled", "primaryScalerDecoupled",
		"primaryScalerDeprioritized", "secondaryScalerIsNotAvailable", "smartStyleOnPreviewOutputEnabled",
		"smartStyleOnVideoCaptureOutputEnabled", "smartStyleOnSecondaryPreviewOutputEnabled",
		"smartStyleOnSecondaryVideoCaptureOutputEnabled", "geometricDistortionCorrectionOnPreviewOutputEnabled",
		"geometricDistortionCorrectionOnVideoCaptureOutputEnabled", "optimizeBandwidthForPreviewOutput",
		"sensorRawOutputEnabled", "videoStabilizationEnabled", "depthDataDeliveryEnabled" };
	int32_t err = orig_update_output_ids(self, cmd, given);
	char line[900], port[40], pf[8], outputs[300];
	void *config, *stream;
	uint32_t hash = 2166136261u;
	int n;

	if (err == 0) {
		return err;
	}
	config = given != NULL ? given : send0(self, "configuration");
	stream = send0(self, "captureStream");
	n = snprintf(line, sizeof(line), "%d on %s: client %s;", err, describe(stream, "portType", port, sizeof(port)),
	    fourcc(config, "clientVideoFormat", pf));
	for (size_t i = 0; i < sizeof(flags) / sizeof(flags[0]) && n > 0 && (size_t)n < sizeof(line); i++) {
		if (send_bool(config, flags[i])) {
			n += snprintf(line + n, sizeof(line) - (size_t)n, " %s", flags[i]);
		}
	}
	/* the node's own _primaryScalerIsAvailable and the like are direct methods (no selector): not asked */
	if (n > 0 && (size_t)n < sizeof(line)) {
		void *sel = objc.sel("depthType");
		int depth = config != NULL && sel != NULL && objc.responds(objc.object_class(config), sel) ?
		    ((int (*)(void *, void *))objc.msg_send)(config, sel) : -1;

		n += snprintf(line + n, sizeof(line) - (size_t)n, "; depthType %d; stream outputs %s", depth,
		    describe(stream, "supportedOutputs", outputs, sizeof(outputs)));
	}
	for (const char *p = line; *p != 0; p++) {
		hash = (hash ^ (uint8_t)*p) * 16777619u;
	}
	for (unsigned i = 0; i < n_said; i++) {
		if (said[i] == hash) {
			return err;
		}
	}
	if (n_said < sizeof(said) / sizeof(said[0])) {
		said[n_said++] = hash;
		say_long("output ids:", line);
	}
	return err;
}

void
oneios_camera_name_output_id_failures(void)
{
	static bool done;
	void *cls, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL || objc.responds == NULL || objc.object_class == NULL || objc.msg_send == NULL) {
		return;
	}
	done = true;
	cls = objc.get_class("BWMultiStreamCameraSourceNode");
	m = cls != NULL ? objc.instance_method(cls, objc.sel("configure:")) : NULL;
	if (m != NULL) {
		orig_update_output_ids = (int32_t (*)(void *, void *, void *))objc.set_imp(m, (oneios_objc_imp_t)hook_update_output_ids);
	}
	oneios_camera_say("output ids: a lens whose configure: fails is named (%s)",
	    orig_update_output_ids != NULL ? "wrapped" : "not found");
}

__attribute__((constructor))
static void
oneios_camera_load(void)
{
	oneios_camera_say("loaded (H9ISPCaptureDeviceCreate for CMCapture's vendor)%s", access(OFF_FILE, F_OK) == 0 ? "; off" : "");
	oneios_camera_disable_ane_smartstyle();
	oneios_camera_name_format_failures();
	oneios_camera_disable_pocket_detection();
	oneios_camera_disable_responsive_shutter();
	oneios_camera_no_gdc();
	oneios_camera_photo_without_ane();
	oneios_camera_no_deferred_photos();
	oneios_camera_photo_yuv_bracket();
	oneios_camera_photo_evm_plan();
	oneios_camera_photo_tone_hook();
	oneios_camera_graph_timeout();
	oneios_camera_memory();
	oneios_camera_no_zsl();
	oneios_camera_no_live_photo();
	oneios_camera_no_green_ghost();
	oneios_camera_no_video_stf();
	oneios_camera_standard_vis();
	oneios_camera_crop_orientation();
	oneios_camera_mono_movie_audio();
	oneios_camera_no_inferred_depth();
	oneios_camera_no_buffer_compression();
	oneios_camera_learn_output_colours();
	oneios_camera_m2m_limits();
	oneios_camera_m2m_software();
	oneios_camera_log_still_states();
	oneios_camera_software_intermediate_jpeg();
	oneios_camera_software_jpeg_decode();
	oneios_camera_name_output_id_failures();
	oneios_camera_trace_selection();
	oneios_camera_follow_ios_zoom();
}

/*
 * Boot argument oneios-camera-trace=1, a lasting tool (2026-12-10): CMCapture's own trace of the master lens choice in
 * cameracaptured. +[BWBravoStreamSelector initialize] reads the preference bwbravostreamselector_trace of
 * com.apple.coremedia; set in this process before CMCapture first uses the class, BWBravoStreamSelector logs why it keeps
 * or changes the master lens (zm14 and zm15 kept the wide lens at 4x and 8x, "reason changed from 0 to 1"). Take the
 * argument out again after the boot that tests a fix.
 */
void
oneios_camera_trace_selection(void)
{
	int one = 1;
	CFNumberRef on;

	if (!oneios_camera_boot_arg("oneios-camera-trace=1")) {
		return;
	}
	on = CFNumberCreate(NULL, kCFNumberIntType, &one);
	CFPreferencesSetAppValue(CFSTR("bwbravostreamselector_trace"), on, CFSTR("com.apple.coremedia"));
	CFRelease(on);
	oneios_camera_say("trace: bwbravostreamselector_trace on (com.apple.coremedia), oneios-camera-trace=1");
}

/*
 * iOS's own zoom, frame by frame (2026-12-12, camera-lens24; OneiOSCaptureDevice.c ios_zoom_for, README "zm140"). The
 * stream selector (below) is given a lens button's target at once, but the preview crops each frame by the zoom
 * BWZoomCommandHandler ramps for that frame's time (200-500 ms from the old zoom to the target): zm140's screen
 * recording showed the plug-in's placement for the target as frames up to 1.78 (1x -> 0.5x) and 9 (8x -> 1x) times
 * too tight, and black around a half-size picture (4x -> 8x). The wrappers hand iOS's zoom of each frame time to the
 * plug-in: -[BWZoomCommandHandler updateZoomModelForNextFrameWithPTS:captureID:] (returns the fudged zoom when it
 * changed, else 0) and its ...AndAppliedZoomFactorForNextFrameWithPTS:captureID:delayedISPAppliedZoomFactor: twin
 * (whose -[BWFigVideoCaptureDevice zoomCommandHandler:didApplyZoomFactor:zoomFactorWithoutFudge:...] inside it gives the
 * zoom applied); the handler is kept (retained) for its own prediction of the next frames'
 * (-[BWZoomCommandHandler predictRampZoomFactorAfterNumberOfFrames:settingZoomFactorOfInterest:] with no zoom of
 * interest: a read under its lock, 0 when it does not ramp). CMCapture's methods run unchanged.
 * camera-lens52 (out/research/video-zoom-ios.md 1.3): in video mode (over-capture off) iOS calls the plain
 * updateZoomModelForNextFrameWithPTS:captureID:, then, on a master frame, -[BWZoomCommandHandler
 * updateAppliedZoomFactorForDelayedISPAppliedZoomFactor:] (void, a float): the same BWZoomDelayBuffer as photo mode's,
 * its didApplyZoomFactor: delegate call inside it on a change. camera-lens50 and 51 took video's frames as cropped by
 * their own model zoom (no delay). That one is wrapped too: the plain call's frame waits for it on the same thread
 * (video_frame), and goes to the plug-in as a delayed call with the zoom applied, so the delay is learned in video as in
 * photo; a frame whose master call does not come is handed on as plain at the next plain call
 * (oneios_camera_ios_video_applied_on; boot argument oneios-camera-video-applied=0: camera-lens51's).
 */
typedef float (*zoom_update_fn)(void *, void *, const CMTime *, int);
typedef float (*zoom_update_applied_fn)(void *, void *, const CMTime *, int, float);
typedef void (*did_apply_fn)(void *, void *, void *, float, float, float, int, long);
typedef void (*applied_isp_fn)(void *, void *, float);
static zoom_update_fn orig_zoom_update;
static applied_isp_fn orig_applied_isp;
static _Thread_local struct {
	bool pending;
	int64_t pts_ns;
	float returned;
} video_frame;
static zoom_update_applied_fn orig_zoom_update_applied;
static did_apply_fn orig_did_apply;
static pthread_mutex_t zoom_handler_lock = PTHREAD_MUTEX_INITIALIZER;
static void *zoom_handler, *zoom_predict_sel;                  /* retained */
static void *zoom_fudge_sel;                                    /* camera-lens48: applyFudgeToZoomFactor: */
static _Atomic unsigned zoom_handler_gen;
static void *_Atomic zoom_handler_seen;
static void *(*fn_objc_retain)(void *);
static void (*fn_objc_release)(void *);
static _Thread_local bool zoom_in_update;
static _Thread_local float zoom_applied_here;

static int64_t
cmtime_ns(const CMTime *t)
{
	return t != NULL && t->timescale > 0 && (t->flags & kCMTimeFlags_Valid) ?
	    (int64_t)((__int128)t->value * 1000000000 / t->timescale) : 0;
}

static void
zoom_handler_note(void *handler)
{
	void *old = NULL;

	if (handler == NULL || atomic_load(&zoom_handler_seen) == handler || fn_objc_retain == NULL || fn_objc_release == NULL) {
		return;
	}
	pthread_mutex_lock(&zoom_handler_lock);
	if (zoom_handler != handler) {
		old = zoom_handler;
		zoom_handler = fn_objc_retain(handler);
		atomic_fetch_add(&zoom_handler_gen, 1);
	}
	pthread_mutex_unlock(&zoom_handler_lock);
	atomic_store(&zoom_handler_seen, handler);
	if (old != NULL) {
		fn_objc_release(old);
	}
}

double
oneios_camera_ios_zoom_predict(unsigned frames)
{
	float z = -1;

	pthread_mutex_lock(&zoom_handler_lock);
	if (zoom_handler != NULL && zoom_predict_sel != NULL) {
		z = ((float (*)(void *, void *, int, float))objc.msg_send)(zoom_handler, zoom_predict_sel, (int)frames, 0.0f);
	}
	pthread_mutex_unlock(&zoom_handler_lock);
	return z;
}

double
oneios_camera_ios_zoom_fudge(double zoom)
{
	float z = -1;

	pthread_mutex_lock(&zoom_handler_lock);
	if (zoom_handler != NULL && zoom_fudge_sel != NULL) {
		z = ((float (*)(void *, void *, float))objc.msg_send)(zoom_handler, zoom_fudge_sel, (float)zoom);
	}
	pthread_mutex_unlock(&zoom_handler_lock);
	return z;
}

unsigned
oneios_camera_ios_zoom_handler_gen(void)
{
	return atomic_load(&zoom_handler_gen);
}

static float
hook_zoom_update(void *self, void *cmd, const CMTime *pts, int capture_id)
{
	float r = orig_zoom_update(self, cmd, pts, capture_id);

	zoom_handler_note(self);
	if (orig_applied_isp != NULL && oneios_camera_ios_video_applied_on()) {
		if (video_frame.pending) {
			oneios_camera_ios_zoom_frame(video_frame.pts_ns, video_frame.returned, false, 0);   /* no master call came */
		}
		oneios_camera_ios_zoom_plain_seen();
		video_frame.pending = true, video_frame.pts_ns = cmtime_ns(pts), video_frame.returned = r;
		return r;
	}
	oneios_camera_ios_zoom_frame(cmtime_ns(pts), r, false, 0);
	return r;
}

static void
hook_applied_isp(void *self, void *cmd, float isp)
{
	zoom_in_update = true;
	zoom_applied_here = 0;
	orig_applied_isp(self, cmd, isp);
	zoom_in_update = false;
	if (video_frame.pending) {
		video_frame.pending = false;
		oneios_camera_ios_zoom_frame(video_frame.pts_ns, video_frame.returned, true, zoom_applied_here);
	}
}

static float
hook_zoom_update_applied(void *self, void *cmd, const CMTime *pts, int capture_id, float delayed)
{
	float r;

	zoom_in_update = true;
	zoom_applied_here = 0;
	r = orig_zoom_update_applied(self, cmd, pts, capture_id, delayed);
	zoom_in_update = false;
	zoom_handler_note(self);
	oneios_camera_ios_zoom_frame(cmtime_ns(pts), r, true, zoom_applied_here);
	return r;
}

static void
hook_did_apply(void *self, void *cmd, void *handler, float applied, float unfudged, float target, int complete, long id)
{
	if (zoom_in_update) {
		zoom_applied_here = unfudged;
	}
	oneios_camera_ios_zoom_applied(applied, unfudged);
	orig_did_apply(self, cmd, handler, applied, unfudged, target, complete, id);
}

static void
follow_ios_zoom_ramp(void)
{
	void *handler = objc.get_class("BWZoomCommandHandler"), *device = objc.get_class("BWFigVideoCaptureDevice"), *m;
	void *predict = objc.sel("predictRampZoomFactorAfterNumberOfFrames:settingZoomFactorOfInterest:");

	fn_objc_retain = dlsym(RTLD_DEFAULT, "objc_retain");
	fn_objc_release = dlsym(RTLD_DEFAULT, "objc_release");
	if (handler == NULL || fn_objc_retain == NULL || fn_objc_release == NULL) {
		oneios_camera_say("lens: iOS's zoom ramp not followed (no BWZoomCommandHandler)");
		return;
	}
	zoom_predict_sel = objc.instance_method(handler, predict) != NULL ? predict : NULL;
	zoom_fudge_sel = objc.instance_method(handler, objc.sel("applyFudgeToZoomFactor:")) != NULL ?
	    objc.sel("applyFudgeToZoomFactor:") : NULL;
	m = objc.instance_method(handler, objc.sel("updateZoomModelForNextFrameWithPTS:captureID:"));
	if (m != NULL) {
		orig_zoom_update = (zoom_update_fn)objc.set_imp(m, (oneios_objc_imp_t)hook_zoom_update);
	}
	m = objc.instance_method(handler,
	    objc.sel("updateZoomModelAndAppliedZoomFactorForNextFrameWithPTS:captureID:delayedISPAppliedZoomFactor:"));
	if (m != NULL) {
		orig_zoom_update_applied = (zoom_update_applied_fn)objc.set_imp(m, (oneios_objc_imp_t)hook_zoom_update_applied);
	}
	m = objc.instance_method(handler, objc.sel("updateAppliedZoomFactorForDelayedISPAppliedZoomFactor:"));
	if (m != NULL) {
		orig_applied_isp = (applied_isp_fn)objc.set_imp(m, (oneios_objc_imp_t)hook_applied_isp);
	}
	m = device != NULL ? objc.instance_method(device, objc.sel("zoomCommandHandler:didApplyZoomFactor:"
	    "zoomFactorWithoutFudge:targetZoomFactor:rampComplete:rampCommandID:")) : NULL;
	if (m != NULL) {
		orig_did_apply = (did_apply_fn)objc.set_imp(m, (oneios_objc_imp_t)hook_did_apply);
	}
	oneios_camera_say("lens: iOS's zoom ramp followed: the frame calls %s and %s, video's applied-zoom call %s, the "
	    "applied zoom %s, the prediction %s, the fudge %s", orig_zoom_update != NULL ? "wrapped" : "not found",
	    orig_zoom_update_applied != NULL ? "wrapped" : "not found", orig_applied_isp != NULL ? "wrapped" : "not found",
	    orig_did_apply != NULL ? "wrapped" : "not found",
	    zoom_predict_sel != NULL ? "asked" : "not found", zoom_fudge_sel != NULL ? "asked" : "not found");
}

/*
 * iOS's zoom, for the S25 Ultra's 3x and 5x cameras (2026-12-10). iOS 27 picks the master lens and then zooms in
 * software: past the lens choice it sets no zoom on the device (zm18: no ZoomFactor, no ZoomFactorByPortTypeAndOutput
 * at 8x), so the plug-in never learned that 8x was asked and the HAL stayed on its 3x camera. The stream selector gets
 * the zoom with every decision (-[BWBravoStreamSelector recommendMasterStreamUsingCurrentMasterStream:
 * frameStatisticsByPortType:zoomFactor:...], in the units of BaseZoomFactorsByPortType); the wrapper hands it to the
 * plug-in (oneios_camera_ios_zoom) and calls CMCapture's own method unchanged.
 */
typedef void *(*recommend_master_fn)(void *, void *, void *, void *, float, bool, int, bool, void *, void *);
static recommend_master_fn orig_recommend_master;

static void *
hook_recommend_master(void *self, void *cmd, void *current, void *stats, float zoom, bool auto_flash, int digital_flash,
    bool stationary, void *objects, void *controls)
{
	oneios_camera_ios_zoom(zoom);
	return orig_recommend_master(self, cmd, current, stats, zoom, auto_flash, digital_flash, stationary, objects, controls);
}

void
oneios_camera_follow_ios_zoom(void)
{
	static bool done;
	void *cls, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	cls = objc.get_class("BWBravoStreamSelector");
	m = cls != NULL ? objc.instance_method(cls, objc.sel("recommendMasterStreamUsingCurrentMasterStream:"
	    "frameStatisticsByPortType:zoomFactor:isAutoFlashScene:digitalFlashMode:isStationary:detectedObjects:"
	    "cameraControlsStatisticsMasterStream:")) : NULL;
	if (m != NULL) {
		orig_recommend_master = (recommend_master_fn)objc.set_imp(m, (oneios_objc_imp_t)hook_recommend_master);
	}
	follow_ios_zoom_ramp();
	oneios_camera_say("lens: iOS's zoom is %s (BWBravoStreamSelector)", orig_recommend_master != NULL ? "followed" : "not found");
}

/*
 * No zero shutter lag (2026-12-10, zm19). V54's Photo format says ZeroShutterLagSupported, so the capture device takes
 * a photo from the stream's time machine of past frames: -[BWFigVideoCaptureDevice _ubStillImageCaptureSettingsWith
 * Settings:assetBundle:flushing:] asked the stream for TimeMachinePTSRange, which our stream does not keep (an iPhone's
 * ISP holds the last frames for it), logged "Zero Shutter Lag capture failed due to '2'" and the still coordinator
 * flushed the photo with -12787. ZSL is answered off where CMCapture reads the format (as on an iPhone without it), so
 * a photo is the next frame through StillImageCaptureNow, which the stream gives. Boot argument oneios-camera-zsl=1
 * keeps CMCapture's answers (rollback). Said once a process: "zsl: ...".
 */
void
oneios_camera_no_zsl(void)
{
	static const char *const sels[] = {
		"isZeroShutterLagSupported", "isUltraHighResolutionZeroShutterLagSupported", "isZeroShutterLagWithDepthSupported",
		"isDigitalFlashZeroShutterLagSupported", "isAutoFullFullUltraHighResolutionZeroShutterLagSupported",
	};
	static bool done;
	void *c;
	int set = 0;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-zsl=1")) {
		oneios_camera_say("zsl: kept (oneios-camera-zsl=1)");
		return;
	}
	c = objc.get_class("FigCaptureSourceVideoFormat");
	for (size_t i = 0; c != NULL && i < sizeof(sels) / sizeof(sels[0]); i++) {
		void *m = objc.instance_method(c, objc.sel(sels[i]));

		if (m != NULL) {
			(void)objc.set_imp(m, (oneios_objc_imp_t)oneios_ret_false_bool);
			set++;
		}
	}
	oneios_camera_say("zsl: no time machine of past frames: zero shutter lag answered off (%d of %zu)", set,
	    sizeof(sels) / sizeof(sels[0]));
}

/*
 * No green ghost (lens flare) mitigation in video (2026-12-10, zm22). V54's video formats on the Triple device use the
 * ISP's light-source mask and keypoint descriptors for it; our stream makes neither output, so the video graph failed
 * -12780 at BWMultiStreamCameraSourceNode.m:5340 ("keypointDescriptorDataOutputSupported") and Video mode stayed on its
 * blurred switch frame. It is answered off where CMCapture decides it: the format, the connection and the camera source
 * node's outputs, as on an iPhone without it. Said once a process: "ghost: ...".
 */
void
oneios_camera_no_green_ghost(void)
{
	static const struct {
		const char *cls, *sel;
	} answers[] = {
		{ "FigCaptureSourceVideoFormat", "isVideoGreenGhostMitigationSupported" },
		{ "FigCaptureSourceVideoFormat", "isVideoGreenGhostMitigationUsesLightSourceMaskAndKeypointDescriptorData" },
		{ "FigCaptureSourceVideoFormat", "isVideoGreenGhostOfflineMetadataEnabled" },
		{ "FigCaptureSourceVideoFormat", "isVideoGreenGhostOfflineLightSourceMaskEnabled" },
		{ "FigVideoCaptureConnectionConfiguration", "videoGreenGhostMitigationEnabled" },
		{ "FigCaptureMovieFileSinkPipelineConfiguration", "videoGreenGhostOfflineMetadataEnabled" },
		{ "FigCaptureCameraSourcePipeline", "isKeypointDescriptorDataOnVideoCaptureOutputsEnabledForSourceDeviceType:" },
		{ "FigCaptureCameraSourcePipeline", "isLightSourceMaskOnVideoCaptureOutputsEnabledForSourceDeviceType:" },
		{ "BWMultiStreamCameraSourceNodeConfiguration", "keypointDescriptorDataOutputEnabled" },
		{ "BWMultiStreamCameraSourceNodeConfiguration", "lightSourceMaskOutputEnabled" },
	};
	static bool done;
	int set = 0;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	for (size_t i = 0; i < sizeof(answers) / sizeof(answers[0]); i++) {
		void *c = objc.get_class(answers[i].cls);
		void *m = c != NULL ? objc.instance_method(c, objc.sel(answers[i].sel)) : NULL;

		if (m != NULL) {
			(void)objc.set_imp(m, (oneios_objc_imp_t)oneios_ret_false_bool);
			set++;
		}
	}
	oneios_camera_say("ghost: no light-source mask or keypoints from a software ISP: green ghost mitigation answered off (%d of %zu)",
	    set, sizeof(answers) / sizeof(answers[0]));
}

/*
 * No video STF (2026-12-10, zm40). V54's video formats say VideoSTFSupported, so _cs_shouldEnableVideoSTF (CMCapture)
 * gives the movie's VIS processor VideoSTFParameters (LTMStabilizationMode). VideoStabilizationV2's
 * sbp_gvs_processSampleBuffer then wants each frame's kFigCaptureStreamMetadata_LTMLookUpTables (the ISP's local tone
 * map curves, read by -[STFVideoProcessorV1 prepareToProcessWithMetadata:]); a software ISP makes none, so from the
 * fourth frame on every frame was dropped silently (the LTC texture let go, no output) after its motion metadata had
 * gone into the smoothing ring. Nothing left the ring, and after 2N+1 frames (91: zm40's 91 frames before the first
 * error) GVSSmoothingBuffers' centerIndex went below 0: -12785 "smBuf.centerIndex >= 0" at :2131 in
 * sbp_gvs_cinematicAddMetadataToQuaternionAndSphereRingBuffers, then every frame "VIS: error -12785 ... generating
 * drop", and the movie had no picture. isVideoSTFSupported is answered NO, as on an iPhone without it: no
 * VideoSTFParameters, no LTM check, every frame goes through the smoothing ring to the encoder (stabilized, without the
 * tone filter). Boot argument oneios-camera-stf=1 keeps CMCapture's answer (rollback). Said once a process: "stf: ...".
 */
void
oneios_camera_no_video_stf(void)
{
	static bool done;
	void *c, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-stf=1")) {
		oneios_camera_say("stf: kept (oneios-camera-stf=1)");
		return;
	}
	c = objc.get_class("FigCaptureSourceVideoFormat");
	m = c != NULL ? objc.instance_method(c, objc.sel("isVideoSTFSupported")) : NULL;
	if (m != NULL) {
		(void)objc.set_imp(m, (oneios_objc_imp_t)oneios_ret_false_bool);
	}
	oneios_camera_say("stf: no local tone map tables (LTMLookUpTables) from a software ISP: the movie's video STF %s",
	    m != NULL ? "answered off (isVideoSTFSupported NO)" : "not found (isVideoSTFSupported)");
}

/*
 * The movie stabilized in standard mode (2026-12-10, zm42). V54's video formats offer cinematic, cinematic extended and
 * cinematic extended enhanced stabilization (CinematicVideoStabilizationSupported,
 * CinematicVideoStabilizationExtendedLookAheadDuration, CinematicVideoStabilizationExtendedEnhancedSupported); the
 * Camera app asked the enhanced one (the movie connection's "VIS:5,0"). Its look-ahead is 1.5 s (45 frames at 30 fps:
 * VideoStabilizationV2's smoothing ring of 2 x 45 + 1), each of those frames held with its larger overscan buffer
 * until the frame 1.5 s later comes. zm42: the first movie frame reached the encoder 5.9 s after the recording started,
 * cameracaptured's own GPU memory went 357 -> 1932 MiB in those 10 s (made +169 buffers, gone +4) and 2343 MiB 10 s
 * later, the guest fell to 148 MiB available, the hub's frames to 6.1 fps (2440 page faults a frame) and jetsam
 * killed the Camera app: the look-ahead does not fit beside the rest of a ~5 GiB guest at our frame rates.
 *
 * Each FigCaptureSourceVideoFormat is made here (-initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:, the
 * source backings provider's formats, after this plug-in loads) from its dictionary without those three keys, as on
 * an iPhone without cinematic stabilization: -isStabilizationModeSupported: answers NO for modes 2, 3 and 5 and keeps
 * standard (1), preview (4) and low latency (6); the dictionary also goes to the Camera app (copyXPCEncoding), whose
 * AVCaptureDeviceFormat then says "supports vis (modes: standard, preview)" and asks standard (expected, not booted: a
 * few frames of delay instead of 46). Boot argument oneios-camera-cvis=1 keeps V54's formats (rollback). Lines: at
 * load "vis: ...", and once the first time a format is trimmed (the look-ahead it offered).
 */
static void *(*orig_video_format_init)(void *, void *, CFDictionaryRef, uint32_t);
static _Atomic unsigned vis_formats_trimmed;
/* What the wrapper takes out: cinematic stabilization (oneios_camera_standard_vis) and, since zm58, the depth formats
 * (oneios_camera_no_inferred_depth); each set once at load, before a format is made. */
static bool trim_cvis, trim_depth;
static _Atomic unsigned depth_formats_trimmed;
/* oneios_camera_crop_orientation: a shared portrait crop turned to a landscape device format's own orientation. */
static bool turn_crops;
static _Atomic unsigned crops_turned;

static int
format_int(CFDictionaryRef d, const char *name)
{
	CFStringRef key = CFStringCreateWithCString(NULL, name, kCFStringEncodingUTF8);
	const void *v = key != NULL ? CFDictionaryGetValue(d, key) : NULL;
	int n = 0;

	if (v != NULL && CFGetTypeID(v) == CFNumberGetTypeID()) {
		(void)CFNumberGetValue(v, kCFNumberIntType, &n);
	}
	if (key != NULL) {
		CFRelease(key);
	}
	return n;
}

static void
format_set_int(CFMutableDictionaryRef d, const char *name, int n)
{
	CFStringRef key = CFStringCreateWithCString(NULL, name, kCFStringEncodingUTF8);
	CFNumberRef v = CFNumberCreate(NULL, kCFNumberIntType, &n);

	if (key != NULL && v != NULL) {
		CFDictionarySetValue(d, key, v);
	}
	if (key != NULL) {
		CFRelease(key);
	}
	if (v != NULL) {
		CFRelease(v);
	}
}

/* The pairs a turned crop swaps: the FES crop, the post-GDC crop (the movie's shape) and the sensor crops. */
static const char *const crop_pairs[][2] = {
	{ "CropWidthForFES", "CropHeightForFES" },
	{ "PostGDCCropWidth", "PostGDCCropHeight" },
	{ "SensorCropWidth", "SensorCropHeight" },
	{ "PreGDCSensorCropWidth", "PreGDCSensorCropHeight" },
};

static _Atomic unsigned crops_restored;

/*
 * The FES crop a source format had before its stream format's was opened (zm181, ocf_fes_crop_opens in
 * OneiOSCaptureDevice.c's format()): when the FES crop is the square FES output and the post-GDC crop oblong inside it,
 * a mutable copy (in *COPY) with the FES crop the post-GDC crop's (the stream format's own, 1560x2496 on the front's
 * 10x16). turn_crop and square_crop then give it the output's orientation. True when it did.
 */
static bool
restore_crop(CFDictionaryRef dict, CFMutableDictionaryRef *copy)
{
	int fes_w = format_int(dict, "FrontEndScalerOutputWidth"), fes_h = format_int(dict, "FrontEndScalerOutputHeight");
	int crop_w = format_int(dict, "CropWidthForFES"), crop_h = format_int(dict, "CropHeightForFES");
	int post_w = format_int(dict, "PostGDCCropWidth"), post_h = format_int(dict, "PostGDCCropHeight");

	if (crop_w != fes_w || crop_h != fes_h || !ocf_fes_crop_opens(fes_w, fes_h, post_w, post_h)) {
		return false;
	}
	if (*copy == NULL && (*copy = CFDictionaryCreateMutableCopy(NULL, 0, dict)) == NULL) {
		return false;
	}
	format_set_int(*copy, "CropWidthForFES", post_w);
	format_set_int(*copy, "CropHeightForFES", post_h);
	if (atomic_fetch_add(&crops_restored, 1) < 2) {
		oneios_camera_say("crop: a %dx%d format's FES crop %dx%d (its stream format's, opened) given back as %dx%d",
		    format_int(dict, "Width"), format_int(dict, "Height"), crop_w, crop_h, post_w, post_h);
	}
	return true;
}

/* DICT turned when its output (Width x Height, the device format's) and its FES crop are of opposite orientations: a
 * mutable copy (in *COPY, made here when NULL) with each crop pair swapped. */
static void square_crop(CFDictionaryRef dict, CFMutableDictionaryRef *copy);

static void
turn_crop(CFDictionaryRef dict, CFMutableDictionaryRef *copy)
{
	int out_w = format_int(dict, "Width"), out_h = format_int(dict, "Height");
	int crop_w = format_int(dict, "CropWidthForFES"), crop_h = format_int(dict, "CropHeightForFES");

	if (!ocf_crop_turns(out_w, out_h, crop_w, crop_h, format_int(dict, "FrontEndScalerOutputWidth"),
	    format_int(dict, "FrontEndScalerOutputHeight"))) {
		square_crop(dict, copy);
		return;
	}
	if (*copy == NULL && (*copy = CFDictionaryCreateMutableCopy(NULL, 0, dict)) == NULL) {
		return;
	}
	for (size_t i = 0; i < sizeof(crop_pairs) / sizeof(crop_pairs[0]); i++) {
		int a = format_int(dict, crop_pairs[i][0]), b = format_int(dict, crop_pairs[i][1]);

		if (a > 0 && b > 0) {
			format_set_int(*copy, crop_pairs[i][0], b);
			format_set_int(*copy, crop_pairs[i][1], a);
		}
	}
	if (atomic_fetch_add(&crops_turned, 1) < 8) {
		oneios_camera_say("crop: a %dx%d format's %dx%d crop turned to %dx%d (its stream format is the portrait one)",
		    out_w, out_h, crop_w, crop_h, crop_h, crop_w);
	}
}

static _Atomic unsigned crops_squared;

/* DICT made square when its output is square and its FES crop oblong (ocf_crop_squares, zm179: the front's square
 * Video-FES-30 formats given the portrait 10x16 crop): a mutable copy (in *COPY) with each crop pair its long side
 * square, the FES and post-GDC crops within the FES output, the sensor crops within the sensor. */
static void
square_crop(CFDictionaryRef dict, CFMutableDictionaryRef *copy)
{
	int out_w = format_int(dict, "Width"), out_h = format_int(dict, "Height");
	int crop_w = format_int(dict, "CropWidthForFES"), crop_h = format_int(dict, "CropHeightForFES");
	int fes_w = format_int(dict, "FrontEndScalerOutputWidth"), fes_h = format_int(dict, "FrontEndScalerOutputHeight");
	int sensor_w = format_int(dict, "SensorWidth"), sensor_h = format_int(dict, "SensorHeight");

	if (!ocf_crop_squares(out_w, out_h, crop_w, crop_h, fes_w, fes_h)) {
		return;
	}
	if (*copy == NULL && (*copy = CFDictionaryCreateMutableCopy(NULL, 0, dict)) == NULL) {
		return;
	}
	for (size_t i = 0; i < sizeof(crop_pairs) / sizeof(crop_pairs[0]); i++) {
		int a = format_int(dict, crop_pairs[i][0]), b = format_int(dict, crop_pairs[i][1]);
		bool sensor = i >= 2;   /* SensorCrop*, PreGDCSensorCrop*: in the sensor's pixels */

		if (a > 0 && b > 0 &&
		    ocf_crop_squares(out_w, out_h, a, b, sensor ? sensor_w : fes_w, sensor ? sensor_h : fes_h)) {
			int side = a > b ? a : b;

			format_set_int(*copy, crop_pairs[i][0], side);
			format_set_int(*copy, crop_pairs[i][1], side);
		}
	}
	if (atomic_fetch_add(&crops_squared, 1) < 8) {
		oneios_camera_say("crop: a square %dx%d format's %dx%d crop made square %dx%d (its stream format is the oblong one)",
		    out_w, out_h, crop_w, crop_h, crop_w > crop_h ? crop_w : crop_h, crop_w > crop_h ? crop_w : crop_h);
	}
}

/*
 * Live Photo off (2026-12-11; the owner: Live Photo may go). V54's Photo format says IrisSupported, so the Camera turns
 * Live Photo capture on and CMCapture builds its staging node, which compresses every preview frame to a JPEG in
 * software here (no JPEG hardware in the guest: 2 lanes of 33-66 ms encodes a frame, cameracaptured at 150-250 % of a
 * CPU in photo mode), with the plug-in's reserve and copies (38 MiB wired), the movie's decompressor pool (21 x 5.4
 * MiB) and stabilizer pool (12 x 4 MiB) at the first photograph, and a movie that failed -11800 whenever the lanes
 * were starved (zm115, zm116).
 *
 * It is taken out where every reader finds it: the format's dictionary. -[FigCaptureSourceVideoFormat
 * initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:] (the one-argument form calls it) is given a copy
 * without IrisSupported and IrisVideoStabilizationSupported, so cameracaptured's format answers isIrisSupported NO
 * and the attributes it sends a client lack the key: AVCapturePhotoOutput's isLivePhotoCaptureSupported is NO
 * (_updateLivePhotoCaptureSupportedForSourceDevice: reads the active format's isIrisSupported), the Camera's
 * CAMIrisVideoRecordingCommand sets livePhotoCaptureEnabled only when it is supported, and its
 * -[CAMStillImageCaptureRequest _sanitizeCapturePhotoSettings:withContext:] clears the movie's URLs of a photograph's
 * settings when it is not enabled: a photograph is a still, as on a format without Live Photo. The Camera's LIVE
 * button stays (CAMCaptureCapabilities reads AVGestalt's table of the model in its own process, not the format).
 * cameracaptured's two getters answer NO as well, for a format made before this ran.
 *
 * Boot argument oneios-camera-live-photo=0 turns it off (the S25 Ultra's row adds it, runtime/bridges/hw/
 * host_device.rs); without the word, or with oneios-camera-live-photo=1 in a session's boot-args-add (the row's word
 * is then not added), Live Photo is as CMCapture's format says. Said once a process: "live photo: ...".
 */
bool
oneios_camera_live_photo_on(void)
{
	static _Atomic int on = -1;
	int was = atomic_load(&on);

	if (was < 0) {
		was = !oneios_camera_boot_arg("oneios-camera-live-photo=0");
		atomic_store(&on, was);
	}
	return was != 0;
}

static bool trim_iris;
static _Atomic unsigned live_photo_formats;

/* DICT's two Iris keys taken out of a mutable copy (in *COPY, made here when NULL): true when it had one. */
static bool
format_trim_iris(CFDictionaryRef dict, CFMutableDictionaryRef *copy)
{
	static const char *const names[] = { "FigCaptureSourceFormatKey_IrisSupported",
		                             "FigCaptureSourceFormatKey_IrisVideoStabilizationSupported" };
	CFStringRef keys[2] = { CFSTR("IrisSupported"), CFSTR("IrisVideoStabilizationSupported") };

	for (size_t i = 0; i < 2; i++) {
		/* CMCapture's own name of the key, when it exports it (the plist's key otherwise: the same text) */
		const CFStringRef *own = dlsym(RTLD_DEFAULT, names[i]);

		if (own != NULL && *own != NULL && CFGetTypeID(*own) == CFStringGetTypeID()) {
			keys[i] = *own;
		}
	}
	if (!CFDictionaryContainsKey(dict, keys[0]) && !CFDictionaryContainsKey(dict, keys[1])) {
		return false;
	}
	if (*copy == NULL && (*copy = CFDictionaryCreateMutableCopy(NULL, 0, dict)) == NULL) {
		return false;
	}
	CFDictionaryRemoveValue(*copy, keys[0]);
	CFDictionaryRemoveValue(*copy, keys[1]);
	return true;
}

const void *
oneios_camera_format_without_iris(const void *format)
{
	CFMutableDictionaryRef copy = NULL;

	if (format == NULL || CFGetTypeID(format) != CFDictionaryGetTypeID()) {
		return NULL;
	}
	(void)format_trim_iris(format, &copy);
	return copy;
}

static const char *const cvis_keys[] = {
	"CinematicVideoStabilizationSupported",
	"CinematicVideoStabilizationExtendedLookAheadDuration",
	"CinematicVideoStabilizationExtendedEnhancedSupported",
};

static void *
hook_video_format_init(void *self, void *cmd, CFDictionaryRef dict, uint32_t pixel_format_override)
{
	CFMutableDictionaryRef trimmed = NULL;
	double look_ahead = 0;
	bool cvis = false, iris = false;
	void *r;

	if (dict != NULL && CFGetTypeID(dict) == CFDictionaryGetTypeID() && turn_crops) {
		/* its own crop first (zm181: the stream format's FES crop is opened), then turned or squared to its output */
		turn_crop(restore_crop(dict, &trimmed) ? trimmed : dict, &trimmed);
	}
	if (dict != NULL && CFGetTypeID(dict) == CFDictionaryGetTypeID() && trim_depth &&
	    CFDictionaryContainsKey(dict, CFSTR("SupportedDepthDataFormats"))) {
		if (trimmed == NULL) {
			trimmed = CFDictionaryCreateMutableCopy(NULL, 0, dict);
		}
		if (trimmed != NULL) {
			CFDictionaryRemoveValue(trimmed, CFSTR("SupportedDepthDataFormats"));
			if (atomic_fetch_add(&depth_formats_trimmed, 1) == 0) {
				oneios_camera_say("depth: a format's depth data formats taken out: the Camera app asks no depth of it");
			}
		}
	}
	if (dict != NULL && CFGetTypeID(dict) == CFDictionaryGetTypeID() && trim_cvis) {
		for (size_t i = 0; i < sizeof(cvis_keys) / sizeof(cvis_keys[0]); i++) {
			CFStringRef key = CFStringCreateWithCString(NULL, cvis_keys[i], kCFStringEncodingUTF8);
			const void *v = key != NULL ? CFDictionaryGetValue(dict, key) : NULL;

			if (v != NULL && trimmed == NULL) {
				trimmed = CFDictionaryCreateMutableCopy(NULL, 0, dict);
				if (trimmed == NULL) {
					CFRelease(key);
					break;
				}
			}
			if (v != NULL && CFGetTypeID(v) == CFNumberGetTypeID() && i == 1) {
				(void)CFNumberGetValue(v, kCFNumberDoubleType, &look_ahead);
			}
			if (v != NULL && trimmed != NULL) {
				CFDictionaryRemoveValue(trimmed, key);
				cvis = true;
			}
			if (key != NULL) {
				CFRelease(key);
			}
		}
	}
	if (dict != NULL && CFGetTypeID(dict) == CFDictionaryGetTypeID() && trim_iris) {
		iris = format_trim_iris(dict, &trimmed);
	}
	if (iris) {
		unsigned n = atomic_fetch_add(&live_photo_formats, 1) + 1;

		if (n <= 4) {
			oneios_camera_say("live photo: off: a %dx%d source format is made without IrisSupported (%u so far%s)",
			    format_int(dict, "Width"), format_int(dict, "Height"), n, n == 4 ? "; the next ones are not said" : "");
		}
	}
	r = orig_video_format_init(self, cmd, trimmed != NULL ? trimmed : dict, pixel_format_override);
	if (trimmed != NULL) {
		if (cvis && atomic_fetch_add(&vis_formats_trimmed, 1) == 0) {
			oneios_camera_say("vis: a video format's cinematic stabilization taken out (it offered a look-ahead of "
			    "%.2f s): the movie is stabilized in standard mode", look_ahead);
		}
		CFRelease(trimmed);
	}
	return r;
}

/* The format wrapper, once, for whichever trim asks first. */
static void
video_format_wrap(void)
{
	void *c, *m;

	if (orig_video_format_init != NULL) {
		return;
	}
	c = objc.get_class("FigCaptureSourceVideoFormat");
	m = c != NULL ? objc.instance_method(c, objc.sel("initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:")) :
	    NULL;
	if (m != NULL) {
		orig_video_format_init = (void *(*)(void *, void *, CFDictionaryRef, uint32_t))objc.set_imp(m,
		    (oneios_objc_imp_t)hook_video_format_init);
	}
}

bool
oneios_camera_live_photo_hook(void)
{
	static const char *const sels[] = { "isIrisSupported", "isIrisVideoStabilizationSupported" };
	static bool getters;
	void *c;

	if (objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL || objc.set_imp == NULL) {
		return false;
	}
	video_format_wrap();
	if (orig_video_format_init == NULL) {
		return false;   /* the getters alone would leave a client asking for a movie cameracaptured cannot make */
	}
	trim_iris = true;
	c = objc.get_class("FigCaptureSourceVideoFormat");
	for (size_t i = 0; !getters && c != NULL && i < sizeof(sels) / sizeof(sels[0]); i++) {
		void *m = objc.instance_method(c, objc.sel(sels[i]));

		if (m != NULL) {
			(void)objc.set_imp(m, (oneios_objc_imp_t)oneios_ret_false_bool);
		}
	}
	getters = true;
	return true;
}

void
oneios_camera_no_live_photo(void)
{
	static bool done;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (oneios_camera_live_photo_on()) {
		oneios_camera_say("live photo: as CMCapture's formats say (no oneios-camera-live-photo=0)");
		return;
	}
	if (oneios_camera_live_photo_hook()) {
		oneios_camera_say("live photo: off (oneios-camera-live-photo=0): IrisSupported leaves every source format, so no "
		    "client turns Live Photo capture on: no staging node and JPEG lanes, no reserve and copies, no movie pools "
		    "(oneios-camera-live-photo=1 in a session's boot-args-add: on)");
	} else {
		oneios_camera_say("live photo: kept: FigCaptureSourceVideoFormat's init was not found (oneios-camera-live-photo=0)");
	}
}

void
oneios_camera_standard_vis(void)
{
	static bool done;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-cvis=1")) {
		oneios_camera_say("vis: cinematic stabilization kept (oneios-camera-cvis=1)");
		return;
	}
	trim_cvis = true;
	video_format_wrap();
	oneios_camera_say("vis: cinematic stabilization's 1.5 s look-ahead does not fit beside the guest: the video "
	    "formats are made without it, the movie is stabilized in standard mode (%s)",
	    orig_video_format_init != NULL ? "initWithFigCaptureStreamFormatDictionary:pixelFormatOverride: wrapped" :
	    "not found: initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:");
}

/*
 * The landscape front movie's crop (2026-12-11, zm107). The front's Video-16x10-FES-30 (crop 2496x1560) and Video-FES-30
 * resolve to the stream format made from the portrait Video-10x16-FES-30 (crop 1560x2496; CMCapture's resolver does not
 * compare the FES crop), so their device formats (1080p30-16x9, 1080p30, 720p30: 1920x1080 and 1280x720) were given its
 * portrait FES, post-GDC and sensor crops, and a landscape movie would be fitted inside 1560 wide. The format wrapper
 * turns a source format's crops to its own output's orientation (ocf_crop_turns: one landscape, the other portrait, and
 * the turned crop inside the FES output); a square one (the front's Video-FES-30 formats, zm179) gets its crops made square
 * (square_crop). Boot argument oneios-camera-crop-turn=0 keeps the shared crops (rollback).
 * Lines: at load "crop: ...", and for the first four formats turned their size and crop.
 */
void
oneios_camera_crop_orientation(void)
{
	static bool done;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-crop-turn=0")) {
		oneios_camera_say("crop: the formats keep their stream format's crops (oneios-camera-crop-turn=0)");
		return;
	}
	turn_crops = true;
	video_format_wrap();
	oneios_camera_say("crop: a landscape format sharing a portrait stream format gets its crops turned, a square one its "
	    "crops made square (%s)",
	    orig_video_format_init != NULL ? "initWithFigCaptureStreamFormatDictionary:pixelFormatOverride: wrapped" :
	    "not found: initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:");
}


/*
 * The movie's sound in mono, not cinematic (2026-12-11, zm98/zm99). The Camera app asks the cinematic audio mode for a
 * video (its configuration "Cinematic_MixWithOthers": -[FigAudioCaptureConnectionConfiguration audioCaptureMode] 2;
 * photo mode asks mono, 0) because V54's plist says CinematicAudioCaptureSupported. Then
 * -[FigCaptureMovieFileSinkHeadPipeline _buildMovieFileSinkHeadPipeline:...] puts a BWAudioRemixAnalysisMetadataNode
 * (the Audio Mix analysis) between the audio source and the movie writer's input 4. Its SoundAnalysis session is never
 * made here ("AudioRemixSessionManager: handleSessionCreated was called with a non-null error:
 * SoundAnalysis.MovieRemix.DomainError Code=6"; the audio source logs "Unexpected channel layout for
 * kFigCaptureSourceAudioCaptureMode_Cinematic mode"), and at the stop it signals -16992 and never passes the Stop
 * marker on: the writer had Stop on inputs 0-3 and 5-7 within 0.8 s of the tap and waited for input 4 until the graph
 * stopped for something else (zm98: 63 s later at Photo, zm99: 74 s later at the front camera), then ended the file
 * with -16414 and the app said -11818 "Recording Stopped" (zm99: duration 8.982 s for the 9 s between the taps; the
 * stop taps did arrive: "captureSession_FileSinkStopRecording" 0.06 s after each). The mode is answered mono in
 * cameracaptured: no cinematic audio output, no remix node, the writer's audio as a Live Photo movie's. Rollback:
 * oneios-camera-cinematic-audio=1. Lines: at load "audio: ...", and once a process the first time a cinematic mode was
 * answered mono.
 */
#define ONEIOS_AUDIO_MODE_MONO 0u      /* kFigCaptureSourceAudioCaptureMode: photo mode's "Mono" */
#define ONEIOS_AUDIO_MODE_CINEMATIC 2u /* video's "Cinematic" (Stereo is 1) */
static uint32_t (*orig_audio_capture_mode)(void *, void *);
static _Atomic unsigned audio_modes_answered;

static uint32_t
hook_audio_capture_mode(void *self, void *cmd)
{
	uint32_t mode = orig_audio_capture_mode(self, cmd);

	if (mode != ONEIOS_AUDIO_MODE_CINEMATIC) {
		return mode;
	}
	if (atomic_fetch_add(&audio_modes_answered, 1) == 0) {
		oneios_camera_say("audio: the movie's cinematic audio mode (2) answered mono (0): no Audio Mix analysis, the "
		    "movie writer's stop not held by it");
	}
	return ONEIOS_AUDIO_MODE_MONO;
}

void
oneios_camera_mono_movie_audio(void)
{
	static bool done;
	void *c, *m;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-cinematic-audio=1")) {
		oneios_camera_say("audio: cinematic audio kept (oneios-camera-cinematic-audio=1)");
		return;
	}
	c = objc.get_class("FigAudioCaptureConnectionConfiguration");
	m = c != NULL ? objc.instance_method(c, objc.sel("audioCaptureMode")) : NULL;
	if (m != NULL) {
		orig_audio_capture_mode = (uint32_t (*)(void *, void *))objc.set_imp(m,
		    (oneios_objc_imp_t)hook_audio_capture_mode);
	}
	oneios_camera_say("audio: the Audio Mix analysis has no SoundAnalysis session here and held every movie's stop: a "
	    "movie's cinematic audio mode is answered mono (%s)", orig_audio_capture_mode != NULL ?
	    "-[FigAudioCaptureConnectionConfiguration audioCaptureMode] wrapped" : "not found: audioCaptureMode");
}
/*
 * No inferred depth (2026-12-10, zm26). Switching to the front camera, cameracaptured aborted ("Can't add a nil node",
 * after BWVideoDepthInferenceConfiguration.m:603 "scaleDescriptorFormat != NULL": the AppleDepth ML model is not
 * installed and there is no ANE to run it), four times in a row. Our front camera has no TrueDepth (the plist's Front
 * Infrared Camera does not open), so its depth would be inferred by that network. The depth type the device and the
 * camera source pipeline report is answered 0 (no depth), as on a camera without depth; what was asked is said once per
 * value ("depth: ..."). Rollback: oneios-camera-depth=1.
 */
static void no_depth_formats_sent(void);
typedef int (*depth_type_fn)(void *, void *);	/* an enum: read as 32 bits whatever its width */
static depth_type_fn orig_device_depth_type, orig_pipeline_depth_type, orig_pipeline_config_depth_type;

static int
depth_none(const char *who, int asked)
{
	static _Atomic unsigned long said;	/* a bit per value 0..63 said */
	unsigned long bit = asked >= 0 && asked < 64 ? 1ul << asked : 1ul << 63;

	if ((atomic_fetch_or(&said, bit) & bit) == 0) {
		oneios_camera_say("depth: %s asked depth type %d: answered 0 (no depth: no TrueDepth, no depth network)", who, asked);
	}
	return 0;
}

static int
hook_device_depth_type(void *self, void *cmd)
{
	return depth_none("the device", orig_device_depth_type(self, cmd));
}

static int
hook_pipeline_depth_type(void *self, void *cmd)
{
	return depth_none("the camera source pipeline", orig_pipeline_depth_type(self, cmd));
}

static int
hook_pipeline_config_depth_type(void *self, void *cmd)
{
	return depth_none("the source pipeline configuration", orig_pipeline_config_depth_type(self, cmd));
}

void
oneios_camera_no_inferred_depth(void)
{
	static const struct {
		const char *cls;
		depth_type_fn *orig;
		oneios_objc_imp_t hook;
	} hooks[] = {
		{ "BWFigVideoCaptureDevice", &orig_device_depth_type, (oneios_objc_imp_t)hook_device_depth_type },
		{ "FigCaptureCameraSourcePipeline", &orig_pipeline_depth_type, (oneios_objc_imp_t)hook_pipeline_depth_type },
		{ "FigCaptureCameraSourcePipelineConfiguration", &orig_pipeline_config_depth_type,
		    (oneios_objc_imp_t)hook_pipeline_config_depth_type },
	};
	static const struct {
		const char *sel;
		oneios_objc_imp_t answer;
	} formats[] = {
		{ "isStreamingDepthSupported", (oneios_objc_imp_t)oneios_ret_false_bool },
		{ "isStillImageDepthSupported", (oneios_objc_imp_t)oneios_ret_false_bool },
		{ "isStreamingDepthOnlyPrivatelySupported", (oneios_objc_imp_t)oneios_ret_false_bool },
		{ "supportedDepthDataFormats", (oneios_objc_imp_t)oneios_ret_nil },
	};
	static bool done;
	int set = 0, set_formats = 0;

	if (done || oneios_camera_off() || objc.get_class == NULL || objc.sel == NULL || objc.instance_method == NULL ||
	    objc.set_imp == NULL) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-depth=1")) {
		oneios_camera_say("depth: left as iOS asks (oneios-camera-depth=1)");
		return;
	}
	for (size_t i = 0; i < sizeof(hooks) / sizeof(hooks[0]); i++) {
		void *c = objc.get_class(hooks[i].cls);
		void *m = c != NULL ? objc.instance_method(c, objc.sel("depthType")) : NULL;

		if (m != NULL) {
			*hooks[i].orig = (depth_type_fn)objc.set_imp(m, hooks[i].hook);
			set++;
		} else {
			oneios_camera_say("depth: no -[%s depthType] here", hooks[i].cls);
		}
	}
	/* zm27: with the type answered 0 the front camera still configured the depth network (BWVideoDepthInferenceConfiguration.m:218,
	 * then "no format provided"): the formats themselves say they deliver no depth, so no client asks for it */
	for (size_t i = 0; i < sizeof(formats) / sizeof(formats[0]); i++) {
		void *c = objc.get_class("FigCaptureSourceVideoFormat");
		void *m = c != NULL ? objc.instance_method(c, objc.sel(formats[i].sel)) : NULL;

		if (m != NULL) {
			(void)objc.set_imp(m, formats[i].answer);
			set_formats++;
		}
	}
	oneios_camera_say("depth: the depth type is answered 0 where CMCapture reads it (%d of %zu); the formats deliver no depth (%d of %zu)",
	    set, sizeof(hooks) / sizeof(hooks[0]), set_formats, sizeof(formats) / sizeof(formats[0]));
	no_depth_formats_sent();
}

/*
 * No depth format sent to the Camera app (2026-12-10, zm58). Tapping the flip button, the front camera's session failed
 * -12780 (2282 times in zm28): FigCaptureSessionConfiguration.m:3006, in -[FigCaptureSourceConfiguration
 * initWithXPCEncoding:clientAuditToken:], asserted "format" because the client's depthDataFormatUniqueID named no
 * format of [requiredFormat supportedDepthDataFormats], which the getter above answers nil. The client saw one: -[
 * FigCaptureSourceVideoFormat copyXPCEncoding] sends a copy of the format's dictionary and rebuilds its
 * SupportedDepthDataFormats only where the getter's count is above 0, so the raw dictionary's depth formats (the front
 * 4032x4032 format's still-image-only depth) went to the Camera app unchanged, and it asked one. So the format
 * dictionary loses SupportedDepthDataFormats before the format keeps it (the wrapper above): server and client agree
 * there is no depth. Guard: a configuration that still names a depth format is taken without it (a copy of its encoding
 * without depthDataFormatUniqueID), said the first time and every 64th ("depth: a source configuration asked ...").
 * Rollback: oneios-camera-front-depth-formats=1 (or oneios-camera-depth=1, every depth hook).
 */
typedef void *xpc_any;
static void *(*orig_source_config_init)(void *, void *, xpc_any, void *);
static const char *(*xpc_get_string)(xpc_any, const char *);
static xpc_any (*xpc_copy_fn)(xpc_any);
static void (*xpc_set_value)(xpc_any, const char *, xpc_any);
static void (*xpc_release_fn)(xpc_any);
static _Atomic unsigned depth_asks_dropped;

static void *
hook_source_config_init(void *self, void *cmd, xpc_any enc, void *token)
{
	const char *asked = enc != NULL ? xpc_get_string(enc, "depthDataFormatUniqueID") : NULL;
	xpc_any copy = asked != NULL ? xpc_copy_fn(enc) : NULL;
	void *r;

	if (copy != NULL) {
		unsigned n = atomic_fetch_add(&depth_asks_dropped, 1);

		if (n % 64 == 0) {
			oneios_camera_say("depth: a source configuration asked depth format %s, which no format has: taken without "
			    "it (%u so far)", asked, n + 1);
		}
		xpc_set_value(copy, "depthDataFormatUniqueID", NULL);
	}
	r = orig_source_config_init(self, cmd, copy != NULL ? copy : enc, token);
	if (copy != NULL) {
		xpc_release_fn(copy);
	}
	return r;
}

static void
no_depth_formats_sent(void)
{
	void *c, *m;

	if (oneios_camera_boot_arg("oneios-camera-front-depth-formats=1")) {
		oneios_camera_say("depth: the formats' depth data formats sent as iOS has them (oneios-camera-front-depth-formats=1)");
		return;
	}
	trim_depth = true;
	video_format_wrap();
	xpc_get_string = (const char *(*)(xpc_any, const char *))dlsym(RTLD_DEFAULT, "xpc_dictionary_get_string");
	xpc_copy_fn = (xpc_any(*)(xpc_any))dlsym(RTLD_DEFAULT, "xpc_copy");
	xpc_set_value = (void (*)(xpc_any, const char *, xpc_any))dlsym(RTLD_DEFAULT, "xpc_dictionary_set_value");
	xpc_release_fn = (void (*)(xpc_any))dlsym(RTLD_DEFAULT, "xpc_release");
	c = objc.get_class("FigCaptureSourceConfiguration");
	m = c != NULL ? objc.instance_method(c, objc.sel("initWithXPCEncoding:clientAuditToken:")) : NULL;
	if (m != NULL && xpc_get_string != NULL && xpc_copy_fn != NULL && xpc_set_value != NULL && xpc_release_fn != NULL) {
		orig_source_config_init = (void *(*)(void *, void *, xpc_any, void *))objc.set_imp(m,
		    (oneios_objc_imp_t)hook_source_config_init);
	}
	oneios_camera_say("depth: the formats' depth data formats are not sent to the Camera app (%s); a configuration "
	    "asking one is taken without it (%s)", orig_video_format_init != NULL ? "format dictionaries trimmed" :
	    "not found: initWithFigCaptureStreamFormatDictionary:pixelFormatOverride:",
	    orig_source_config_init != NULL ? "guarded" : "not found: initWithXPCEncoding:clientAuditToken:");
}

/*
 * No buffer compression CoreVideo cannot make (2026-12-10, zm24, zm26). Every photo failed -73343: CMCapture's
 * platform table (fcp_reconfigurePlatformWithOverride, by ISP generation: H18/H19 for the iPhone18,2) says the
 * phone has universal lossless ('&8f0' for '420f') and universal lossy buffer compression, so -[BWPhotonicEngineNode
 * didSelectFormat:forInput:] adds the compressed variants of '420f' to its output (FigCapturePixelFormatsByAdding
 * CompressedVariants), and the NRF processor's output buffer, taken from that output's live pool
 * (-[BWPhotonicEngineNodeResourceCoordinator pixelBufferProviderForProcessorController:...] for type 1 at resolution
 * flavor 0), could not be made: "initWithPixelBufferDescription returning err -6680 because pixelFormatDesc is NULL",
 * BWPixelBufferPool.m:664. CoreVideo registers those formats only where MobileGestalt's GPU answer says
 * universal-buffer-compression (areUniversalCompressionFormatsSupported), which this GPU does not. So
 * -[BWNRFProcessorController _prepareProcessorForProcessingType:] gave up before prepareToProcess:, and NRFProcessorV4
 * process found no processor. CMCapture's answers (FigCapturePlatformSupportsUniversalCompression, ...LossyCompression)
 * are static bytes set once; each getter is called once (it sets them), the byte it reads is found from its own
 * adrp/ldrb and set to 0, only where CoreVideo describes neither '&8f0' nor '&8v0' (no universal compression
 * at all, so no lossy either: CoreVideo's lossy table needs the same GPU support): as on an iPhone without
 * compression, every node keeps the uncompressed formats. Boot argument oneios-camera-compression=1 keeps CMCapture's
 * answers (rollback). Said once a process: "compression: ...".
 */
static uint8_t *
platform_flag(const char *getter)
{
	bool (*fn)(void) = (bool (*)(void))dlsym(RTLD_DEFAULT, getter);
	const uint32_t *code;
	uintptr_t page = 0;
	int reg = -1;

	if (fn == NULL) {
		return NULL;
	}
	(void)fn(); /* CMCapture's dispatch_once: the platform is identified and the flag set */
	code = (const uint32_t *)ptrauth_strip((void *)fn, ptrauth_key_function_pointer);
	for (int i = 0; i < 12; i++) {
		uint32_t insn = code[i];

		if ((insn & 0x9f000000u) == 0x90000000u) { /* adrp xN, page */
			int64_t imm = (int64_t)((((insn >> 5) & 0x7ffffu) << 2) | ((insn >> 29) & 3u));

			if (imm & (1 << 20)) {
				imm -= 1 << 21;
			}
			page = ((uintptr_t)&code[i] & ~(uintptr_t)0xfff) + (uintptr_t)(imm * 4096);
			reg = (int)(insn & 31);
		} else if ((insn & 0xffc00000u) == 0x39400000u && reg >= 0 && (int)((insn >> 5) & 31) == reg &&
		    (insn & 31) == 0) { /* ldrb w0, [xN, #off] */
			return (uint8_t *)(page + ((insn >> 10) & 0xfff));
		} else if ((insn & 0xffc00000u) == 0xf9400000u && (int)(insn & 31) == reg) { /* ldr xN, ...: xN is no page */
			reg = -1;
		} else if (insn == 0xd65f03c0u) { /* ret */
			break;
		}
	}
	return NULL;
}

/* Whether CoreVideo describes FORMAT here (CVPixelBufferPool needs the description); true when it cannot be asked. */
static bool
corevideo_describes(uint32_t format)
{
	CFDictionaryRef (*create)(CFAllocatorRef, uint32_t) =
	    (CFDictionaryRef (*)(CFAllocatorRef, uint32_t))dlsym(RTLD_DEFAULT, "CVPixelFormatDescriptionCreateWithPixelFormatType");
	CFDictionaryRef d;

	if (create == NULL) {
		return true;
	}
	d = create(NULL, format);
	if (d == NULL) {
		return false;
	}
	CFRelease(d);
	return true;
}

void
oneios_camera_no_buffer_compression(void)
{
	static const struct {
		const char *getter, *name;
	} flags[] = {
		{ "FigCapturePlatformSupportsUniversalCompression", "lossless" },
		{ "FigCapturePlatformSupportsUniversalLossyCompression", "lossy" },
	};
	static bool done;
	char said[160];
	size_t len = 0;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	if (oneios_camera_boot_arg("oneios-camera-compression=1")) {
		oneios_camera_say("compression: CMCapture's answers kept (oneios-camera-compression=1)");
		return;
	}
	if (corevideo_describes(0x26386630u /* &8f0 */) || corevideo_describes(0x26387630u /* &8v0 */)) {
		oneios_camera_say("compression: CMCapture's answers kept (CoreVideo has the compressed '420f' '&8f0')");
		return;
	}
	said[0] = '\0';
	for (size_t i = 0; i < sizeof(flags) / sizeof(flags[0]); i++) {
		bool (*fn)(void) = (bool (*)(void))dlsym(RTLD_DEFAULT, flags[i].getter);
		uint8_t *flag;
		int before, after;

		if (fn == NULL) {
			len += (size_t)snprintf(said + len, sizeof(said) - len, "%s not found; ", flags[i].name);
			continue;
		}
		flag = platform_flag(flags[i].getter);
		before = fn() ? 1 : 0;
		if (flag == NULL || (*flag != 0) != (before != 0)) {
			len += (size_t)snprintf(said + len, sizeof(said) - len, "%s: its byte not found; ", flags[i].name);
			continue;
		}
		*flag = 0;
		after = fn() ? 1 : 0;
		len += (size_t)snprintf(said + len, sizeof(said) - len, "%s %d -> %d; ", flags[i].name, before, after);
	}
	oneios_camera_say("compression: CoreVideo has no '&8f0' here: CMCapture's universal buffer compression answered off (%s)", said);
}
