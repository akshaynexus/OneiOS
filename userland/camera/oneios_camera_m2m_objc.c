/*
 * SPDX-License-Identifier: MIT
 *
 * FigM2MController without an M2M scaler (OneiOSCamera.h, oneios_camera_m2m_software). CMImaging's controller opens
 * Apple's M2M scaler with IOSurfaceAcceleratorCreate in -_initWithTransformPriority: and answers nil when it cannot;
 * PyramidStage (NRFV4) makes one with +new and asserts on nil ("_m2mController", PyramidStageV4.m:868), so the photo
 * path's NRF, LearnedHRNR and the Photonic engine's resource coordinator all failed (S25 Ultra, 2026-12-09, cam6).
 *
 * When the original answers nil, the wrapper makes the controller anyway, with no accelerator (_accelRef NULL) and an
 * empty _runOptions (the ivars are found by name). Such a controller ("software") does its work here:
 * -_transform:srcRect:dst:dstRect:symmetricTransform:sync_m2m: (every transform: variant and -downsample: end there)
 * and -blackFillDst:dstRect:sync_m2m: run oneios_camera_m2m.c on the locked pixel buffers, synchronously; the source
 * shared event is waited for (waitUntilSignaledValue:timeoutMS:) before the read and the destination one signalled
 * after the write, as the accelerator would; custom filters are taken and ignored (the box and bilinear filters
 * stand in); histograms are refused (-1). A controller that has an accelerator goes to the originals. Lines:
 * "m2m: ..." (the first software controller, each new format pair, refusals; at most M2M_LOGS a process).
 */
#include <CoreFoundation/CoreFoundation.h>
#include <CoreVideo/CoreVideo.h>
#include <dlfcn.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>
#include "OneiOSCamera.h"

#define M2M_LOGS 48
#define M2M_EVENTS 64
#define M2M_WAIT_MS 2000

typedef void (*imp_t)(void);

static struct {
	void *(*get_class)(const char *);
	void *(*sel)(const char *);
	void *(*instance_method)(void *, void *);
	imp_t (*set_imp)(void *, imp_t);
	imp_t (*method_imp)(void *, void *);
	void *(*create_instance)(void *, size_t);
	void *(*ivar)(void *, const char *);
	ptrdiff_t (*ivar_offset)(void *);
	bool (*responds)(void *, void *);
	void *(*object_class)(void *);
	void *(*retain)(void *);
	void (*release)(void *);
	void *msg_send;
} rt;

static ptrdiff_t off_accel = -1, off_options = -1;
static void *m2m_class;
static _Atomic int logs;

struct events {
	void *owner, *src, *dst;
	uint64_t src_value, dst_value;
};
static struct events events[M2M_EVENTS];
static pthread_mutex_t events_lock = PTHREAD_MUTEX_INITIALIZER;

#define SAY(...) do { if (atomic_fetch_add(&logs, 1) < M2M_LOGS) oneios_camera_say(__VA_ARGS__); } while (0)

static bool
software(void *self)
{
	void *accel;

	if (off_accel < 0 || self == NULL) {
		return false;
	}
	memcpy(&accel, (uint8_t *)self + off_accel, sizeof(accel));
	return accel == NULL;
}

static bool
responds(void *obj, const char *name)
{
	return obj != NULL && rt.responds(rt.object_class(obj), rt.sel(name));
}

static void
fourcc(uint32_t f, char out[5])
{
	for (int i = 0; i < 4; i++) {
		const char c = (char)(f >> (24 - 8 * i));
		out[i] = c >= 32 && c < 127 ? c : '?';
	}
	out[4] = 0;
}

/* The controller's shared events, copied out under the lock (each retained for the caller). */
static struct events
events_of(void *self)
{
	struct events e = { 0 };

	pthread_mutex_lock(&events_lock);
	for (int i = 0; i < M2M_EVENTS; i++) {
		if (events[i].owner == self) {
			e = events[i];
			break;
		}
	}
	if (e.src != NULL) {
		rt.retain(e.src);
	}
	if (e.dst != NULL) {
		rt.retain(e.dst);
	}
	pthread_mutex_unlock(&events_lock);
	return e;
}

static void
events_set(void *self, bool dst, void *event, uint64_t value)
{
	int slot = -1;
	void *old = NULL;

	if (event != NULL) {
		rt.retain(event);
	}
	pthread_mutex_lock(&events_lock);
	for (int i = 0; i < M2M_EVENTS; i++) {
		if (events[i].owner == self) {
			slot = i;
			break;
		}
		if (slot < 0 && events[i].owner == NULL) {
			slot = i;
		}
	}
	if (slot >= 0) {
		events[slot].owner = self;
		old = dst ? events[slot].dst : events[slot].src;
		if (dst) {
			events[slot].dst = event, events[slot].dst_value = value;
		} else {
			events[slot].src = event, events[slot].src_value = value;
		}
		event = NULL;
	}
	pthread_mutex_unlock(&events_lock);
	if (old != NULL) {
		rt.release(old);
	}
	if (event != NULL) {
		/* no slot: the event is not kept (said) */
		rt.release(event);
		SAY("m2m: more than %d software controllers with shared events: one is not kept", M2M_EVENTS);
	}
}

static void
events_clear(void *self)
{
	void *src = NULL, *dst = NULL;

	pthread_mutex_lock(&events_lock);
	for (int i = 0; i < M2M_EVENTS; i++) {
		if (events[i].owner == self) {
			src = events[i].src, dst = events[i].dst;
			memset(&events[i], 0, sizeof(events[i]));
		}
	}
	pthread_mutex_unlock(&events_lock);
	if (src != NULL) {
		rt.release(src);
	}
	if (dst != NULL) {
		rt.release(dst);
	}
}

static void
wait_source(const struct events *e)
{
	uint64_t now;

	if (e->src == NULL) {
		return;
	}
	if (responds(e->src, "waitUntilSignaledValue:timeoutMS:")) {
		if (!((bool (*)(void *, void *, uint64_t, uint64_t))rt.msg_send)(e->src, rt.sel("waitUntilSignaledValue:timeoutMS:"),
		    e->src_value, M2M_WAIT_MS)) {
			SAY("m2m: the source's shared event did not reach %llu in %d ms: read anyway", (unsigned long long)e->src_value,
			    M2M_WAIT_MS);
		}
		return;
	}
	now = responds(e->src, "signaledValue") ? ((uint64_t (*)(void *, void *))rt.msg_send)(e->src, rt.sel("signaledValue")) : 0;
	if (now < e->src_value) {
		SAY("m2m: the source's shared event is at %llu of %llu and cannot be waited for: read anyway", (unsigned long long)now,
		    (unsigned long long)e->src_value);
	}
}

static void
signal_destination(const struct events *e)
{
	if (e->dst != NULL && responds(e->dst, "setSignaledValue:")) {
		((void (*)(void *, void *, uint64_t))rt.msg_send)(e->dst, rt.sel("setSignaledValue:"), e->dst_value);
	}
}

static void
release_events(struct events *e)
{
	if (e->src != NULL) {
		rt.release(e->src);
	}
	if (e->dst != NULL) {
		rt.release(e->dst);
	}
}

static bool
view(CVPixelBufferRef buf, struct oneios_m2m_image *img)
{
	const size_t planes = CVPixelBufferIsPlanar(buf) ? CVPixelBufferGetPlaneCount(buf) : 0;

	memset(img, 0, sizeof(*img));
	img->layout = oneios_m2m_layout(CVPixelBufferGetPixelFormatType(buf));
	img->width = CVPixelBufferGetWidth(buf);
	img->height = CVPixelBufferGetHeight(buf);
	if (img->layout == NULL || (planes == 0 ? 1 : planes) != img->layout->planes) {
		return false;
	}
	if (planes == 0) {
		img->base[0] = CVPixelBufferGetBaseAddress(buf);
		img->stride[0] = CVPixelBufferGetBytesPerRow(buf);
	} else {
		for (size_t p = 0; p < planes; p++) {
			img->base[p] = CVPixelBufferGetBaseAddressOfPlane(buf, p);
			img->stride[p] = CVPixelBufferGetBytesPerRowOfPlane(buf, p);
		}
	}
	for (unsigned p = 0; p < img->layout->planes; p++) {
		if (img->base[p] == NULL) {
			return false;
		}
	}
	return true;
}

/* Each format pair said once (a small table; later pairs are said while logs last). */
static void
say_pair(uint32_t sf, uint32_t df, size_t sw, size_t sh, size_t dw, size_t dh, unsigned code, int r)
{
	static uint64_t said[32];
	static _Atomic int n;
	const uint64_t key = ((uint64_t)sf << 32 | df) ^ ((uint64_t)code << 61) ^ (uint64_t)(r != 0) << 60;
	char a[5], b[5];

	for (int i = 0; i < atomic_load(&n) && i < 32; i++) {
		if (said[i] == key) {
			return;
		}
	}
	const int i = atomic_fetch_add(&n, 1);
	if (i < 32) {
		said[i] = key;
	}
	fourcc(sf, a);
	fourcc(df, b);
	SAY("m2m: software transform %zux%zu '%s' -> %zux%zu '%s' (code %u): %s", sw, sh, a, dw, dh, b, code,
	    r == 0 ? "done" : "refused (a layout this scaler does not take)");
}

static int (*orig_transform)(void *, void *, CVPixelBufferRef, CGRect, CVPixelBufferRef, CGRect, unsigned, bool);
static int (*orig_black_fill)(void *, void *, CVPixelBufferRef, CGRect, bool);
static void *(*orig_init_priority)(void *, void *, int);
static int (*orig_set_src_event)(void *, void *, void *, uint64_t);
static int (*orig_set_dst_event)(void *, void *, void *, uint64_t);
static void (*orig_clear_event)(void *, void *);
static int (*orig_custom_filter_size)(void *, void *, int, int, uint64_t, uint64_t, uint64_t, uint64_t, float, float);
static int (*orig_custom_filter_buffers)(void *, void *, int, int, CVPixelBufferRef, CVPixelBufferRef, float, float);
static void (*orig_unset_custom_filter)(void *, void *);
static int (*orig_set_histogram)(void *, void *, int, CGRect);
static int (*orig_clear_histogram)(void *, void *);
static int (*orig_copy_histogram)(void *, void *, void *);
static void (*orig_reduced_precision)(void *, void *, bool);
static void (*orig_dealloc)(void *, void *);

static int
hook_transform(void *self, void *cmd, CVPixelBufferRef src, CGRect sr, CVPixelBufferRef dst, CGRect dr, unsigned code, bool sync)
{
	struct oneios_m2m_image si, di;
	struct events e;
	int r = -1;

	if (!software(self)) {
		return orig_transform(self, cmd, src, sr, dst, dr, code, sync);
	}
	if (src == NULL || dst == NULL) {
		return -1;
	}
	e = events_of(self);
	wait_source(&e);
	if (CVPixelBufferLockBaseAddress(src, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess) {
		if (dst == src || CVPixelBufferLockBaseAddress(dst, 0) == kCVReturnSuccess) {
			if (view(src, &si) && view(dst, &di)) {
				r = oneios_m2m_transform(&si, (struct oneios_m2m_rect){ sr.origin.x, sr.origin.y, sr.size.width, sr.size.height },
				    &di, (struct oneios_m2m_rect){ dr.origin.x, dr.origin.y, dr.size.width, dr.size.height }, code);
			}
			if (dst != src) {
				CVPixelBufferUnlockBaseAddress(dst, 0);
			}
		}
		CVPixelBufferUnlockBaseAddress(src, kCVPixelBufferLock_ReadOnly);
	}
	say_pair(CVPixelBufferGetPixelFormatType(src), CVPixelBufferGetPixelFormatType(dst), CVPixelBufferGetWidth(src),
	    CVPixelBufferGetHeight(src), CVPixelBufferGetWidth(dst), CVPixelBufferGetHeight(dst), code, r);
	/* signalled on a refusal too: a waiter must not hang on a transform that will never come */
	signal_destination(&e);
	release_events(&e);
	return r == 0 ? 0 : -1;
}

static int
hook_black_fill(void *self, void *cmd, CVPixelBufferRef dst, CGRect dr, bool sync)
{
	struct oneios_m2m_image di;
	struct events e;
	int r = -1;

	if (!software(self)) {
		return orig_black_fill(self, cmd, dst, dr, sync);
	}
	if (dst == NULL) {
		return -1;
	}
	e = events_of(self);
	if (CVPixelBufferLockBaseAddress(dst, 0) == kCVReturnSuccess) {
		if (view(dst, &di)) {
			r = oneios_m2m_fill_black(&di, (struct oneios_m2m_rect){ dr.origin.x, dr.origin.y, dr.size.width, dr.size.height });
		}
		CVPixelBufferUnlockBaseAddress(dst, 0);
	}
	signal_destination(&e);
	release_events(&e);
	return r == 0 ? 0 : -1;
}

static void *
hook_init_priority(void *self, void *cmd, int priority)
{
	void *made = orig_init_priority(self, cmd, priority), *options;
	imp_t ns_init;

	if (made != NULL || m2m_class == NULL || off_accel < 0 || off_options < 0) {
		return made;
	}
	/* the original released self with its nil answer: a new instance, initialised as NSObject */
	made = rt.create_instance(m2m_class, 0);
	ns_init = made != NULL ? rt.method_imp(rt.get_class("NSObject"), rt.sel("init")) : NULL;
	if (ns_init == NULL) {
		return NULL;
	}
	made = ((void *(*)(void *, void *))ns_init)(made, rt.sel("init"));
	options = (void *)CFDictionaryCreateMutable(kCFAllocatorDefault, 0, &kCFTypeDictionaryKeyCallBacks,
	    &kCFTypeDictionaryValueCallBacks);
	memcpy((uint8_t *)made + off_options, &options, sizeof(options));
	{
		static _Atomic bool said;

		if (!atomic_exchange(&said, true)) {
			oneios_camera_say("m2m: no M2M scaler (IOSurfaceAcceleratorCreate failed): FigM2MController made in software "
			    "(priority %d; transforms, black fills and shared events done here)", priority);
		}
	}
	return made;
}

static int
hook_set_src_event(void *self, void *cmd, void *event, uint64_t value)
{
	if (!software(self)) {
		return orig_set_src_event(self, cmd, event, value);
	}
	events_set(self, false, event, value);
	return 0;
}

static int
hook_set_dst_event(void *self, void *cmd, void *event, uint64_t value)
{
	if (!software(self)) {
		return orig_set_dst_event(self, cmd, event, value);
	}
	events_set(self, true, event, value);
	return 0;
}

static void
hook_clear_event(void *self, void *cmd)
{
	if (!software(self)) {
		orig_clear_event(self, cmd);
		return;
	}
	events_clear(self);
}

static int
hook_custom_filter_size(void *self, void *cmd, int filter, int alignment, uint64_t sw, uint64_t sh, uint64_t dw, uint64_t dh, float luma,
    float chroma)
{
	return software(self) ? 0 : orig_custom_filter_size(self, cmd, filter, alignment, sw, sh, dw, dh, luma, chroma);
}

static int
hook_custom_filter_buffers(void *self, void *cmd, int filter, int alignment, CVPixelBufferRef src, CVPixelBufferRef dst, float luma,
    float chroma)
{
	return software(self) ? 0 : orig_custom_filter_buffers(self, cmd, filter, alignment, src, dst, luma, chroma);
}

static void
hook_unset_custom_filter(void *self, void *cmd)
{
	if (!software(self)) {
		orig_unset_custom_filter(self, cmd);
	}
}

static int
hook_set_histogram(void *self, void *cmd, int mode, CGRect rect)
{
	if (!software(self)) {
		return orig_set_histogram(self, cmd, mode, rect);
	}
	SAY("m2m: a histogram (mode %d) asked of the software scaler: refused", mode);
	return -1;
}

static int
hook_clear_histogram(void *self, void *cmd)
{
	return software(self) ? 0 : orig_clear_histogram(self, cmd);
}

static int
hook_copy_histogram(void *self, void *cmd, void *histogram)
{
	return software(self) ? -1 : orig_copy_histogram(self, cmd, histogram);
}

static void
hook_reduced_precision(void *self, void *cmd, bool on)
{
	if (!software(self)) {
		orig_reduced_precision(self, cmd, on);
	}
}

static void
hook_dealloc(void *self, void *cmd)
{
	if (software(self)) {
		events_clear(self);
	}
	orig_dealloc(self, cmd);
}

#define WRAP(name, hook, orig) \
	do { \
		void *m_ = rt.instance_method(m2m_class, rt.sel(name)); \
		if (m_ != NULL) { \
			orig = (__typeof__(orig))rt.set_imp(m_, (imp_t)hook); \
			wrapped++; \
		} else { \
			missing = name; \
		} \
	} while (0)

void
oneios_camera_m2m_software(void)
{
	static bool done;
	const char *missing = NULL;
	int wrapped = 0;
	void *iv;

	if (done || oneios_camera_off()) {
		return;
	}
	done = true;
	rt.get_class = dlsym(RTLD_DEFAULT, "objc_getClass");
	rt.sel = dlsym(RTLD_DEFAULT, "sel_registerName");
	rt.instance_method = dlsym(RTLD_DEFAULT, "class_getInstanceMethod");
	rt.set_imp = dlsym(RTLD_DEFAULT, "method_setImplementation");
	rt.method_imp = dlsym(RTLD_DEFAULT, "class_getMethodImplementation");
	rt.create_instance = dlsym(RTLD_DEFAULT, "class_createInstance");
	rt.ivar = dlsym(RTLD_DEFAULT, "class_getInstanceVariable");
	rt.ivar_offset = dlsym(RTLD_DEFAULT, "ivar_getOffset");
	rt.responds = dlsym(RTLD_DEFAULT, "class_respondsToSelector");
	rt.object_class = dlsym(RTLD_DEFAULT, "object_getClass");
	rt.retain = dlsym(RTLD_DEFAULT, "objc_retain");
	rt.release = dlsym(RTLD_DEFAULT, "objc_release");
	rt.msg_send = dlsym(RTLD_DEFAULT, "objc_msgSend");
	if (rt.get_class == NULL || rt.sel == NULL || rt.instance_method == NULL || rt.set_imp == NULL || rt.method_imp == NULL ||
	    rt.create_instance == NULL || rt.ivar == NULL || rt.ivar_offset == NULL || rt.responds == NULL ||
	    rt.object_class == NULL || rt.retain == NULL || rt.release == NULL || rt.msg_send == NULL) {
		oneios_camera_say("m2m: the Objective-C runtime's calls are missing: no software scaler");
		return;
	}
	m2m_class = rt.get_class("FigM2MController");
	if (m2m_class == NULL) {
		oneios_camera_say("m2m: FigM2MController not found (CMImaging not loaded): no software scaler");
		return;
	}
	iv = rt.ivar(m2m_class, "_accelRef");
	off_accel = iv != NULL ? rt.ivar_offset(iv) : -1;
	iv = rt.ivar(m2m_class, "_runOptions");
	off_options = iv != NULL ? rt.ivar_offset(iv) : -1;
	if (off_accel < 0 || off_options < 0) {
		oneios_camera_say("m2m: FigM2MController has no _accelRef or _runOptions: no software scaler");
		return;
	}
	/* the transforms and events first: init makes software controllers only once they are in place */
	WRAP("_transform:srcRect:dst:dstRect:symmetricTransform:sync_m2m:", hook_transform, orig_transform);
	WRAP("blackFillDst:dstRect:sync_m2m:", hook_black_fill, orig_black_fill);
	WRAP("setSrcSharedEvent:srcSharedEventValue:", hook_set_src_event, orig_set_src_event);
	WRAP("setDstSharedEvent:dstSharedEventValue:", hook_set_dst_event, orig_set_dst_event);
	WRAP("clearSharedEvent", hook_clear_event, orig_clear_event);
	WRAP("setCustomFilter:alignment:sourceWidth:sourceHeight:destinationWidth:destinationHeight:luma_param:chroma_param:",
	    hook_custom_filter_size, orig_custom_filter_size);
	WRAP("setCustomFilter:alignment:src:dst:luma_param:chroma_param:", hook_custom_filter_buffers, orig_custom_filter_buffers);
	WRAP("unsetCustomFilter", hook_unset_custom_filter, orig_unset_custom_filter);
	WRAP("setHistogramMode:dstRect:", hook_set_histogram, orig_set_histogram);
	WRAP("clearHistogramMode", hook_clear_histogram, orig_clear_histogram);
	WRAP("copyHistogram:", hook_copy_histogram, orig_copy_histogram);
	WRAP("setReducedPrecisionFractionalOffsets:", hook_reduced_precision, orig_reduced_precision);
	WRAP("dealloc", hook_dealloc, orig_dealloc);
	if (orig_transform == NULL || orig_black_fill == NULL || orig_set_src_event == NULL || orig_set_dst_event == NULL ||
	    orig_dealloc == NULL) {
		oneios_camera_say("m2m: FigM2MController lacks %s: no software scaler (%d methods wrapped, answers unchanged)",
		    missing != NULL ? missing : "a method", wrapped);
		return;
	}
	WRAP("_initWithTransformPriority:", hook_init_priority, orig_init_priority);
	oneios_camera_say("m2m: FigM2MController without an accelerator is made in software (%d methods wrapped%s%s)", wrapped,
	    missing != NULL ? "; missing " : "", missing != NULL ? missing : "");
}
