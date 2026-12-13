/*
 * SPDX-License-Identifier: MIT
 *
 * OneiOSCaptureDevice: the FigCaptureDevice of the phone's cameras for iOS 27's capture server.
 *
 * Ported from iOSPlus10 userland/camera/camera_device.c, which is ported from HakiOS userland/src/camera_device.c
 * (MIT License, Copyright (c) 2025-2026 the HakiOS authors). What is ours: the iOS 27 entry point, the cameras the
 * kernel lists, the formats read from the device's own AVCaptureSession.plist, finished NV12 frames in place of
 * the raw sensor and its software ISP, the user client in place of a /dev node.
 *
 * How it is reached. CMCapture 27 probes for a camera driver; for AppleH9CamIn (drivers/camera/OneiOSCameraService.cpp)
 * it dlopen()s /System/Library/MediaCapture/H9ISP.mediacapture (this dylib, shown there by hosted patch 0056) and
 * hands H9ISPCaptureDeviceCreate to BWFigCaptureDeviceVendor, which calls it for every device it makes
 * (-[BWFigCaptureDeviceVendor _createDevice:reason:clientPID:figCaptureDevice:]: x0 the allocator, x1 the options,
 * x2 where the device goes; read in the 24A446 cache). No method of CMCapture is replaced.
 *
 * The objects are CoreMedia derived objects. Their layout, read in H16ISP.mediacapture of the 24A446 cache
 * (kH16ISPCaptureDeviceBaseClass, kH16ISPCaptureDeviceClass, kH16ISPCaptureStreamBaseClass, kH16ISPCaptureStreamClass),
 * is the one HakiOS used on iOS 16.5:
 *   base    version 1, storage size, equal, invalidate, finalize, copyDebugDescription, copyProperty, setProperty, ...
 *   device  version 3: ProcessingSessionCreate, RequestStreams, RelinquishStreams, PerformPearlCalibration
 *   stream  version 2: Start, Stop, AddAttachmentsToSampleBuffer
 * The property names are HakiOS's (iOS 16); which of them iOS 27 asks and which it asks that are not answered is
 * written to the log once per name ("ONEIOS CAMERA: ios: ... no answer for ..."): that list is the next step.
 *
 * A frame: the kernel's newest (NV12, at most 1920x1080, BT.601 full range) is scaled into a buffer of the pool
 * the graph gave each output (VideoOutputConfigurations' BufferPool) and handed to that output's
 * PixelBufferHandler with the host time of its arrival. 420f, 420v, x420, x422 and BGRA buffers are filled
 * (oneios_camera_scale.c); others are said once and skipped. The camera is opened by the graph's Start only. The
 * stream posts StreamStarting, StreamStarted, StreamStopping and StreamStopped as H10ISP's does (from Jesvi-iOS).
 *
 * The stream formats are the plist's named formats and their companions with the keys CMCapture's resolver compares
 * (oneios_camera_formats.c), and each stream answers ModuleInfo with its sensor ID (CameraSetup.plist DefaultSensorIDs).
 * Run in iOS on the phone since 2026-11-22 (userland/camera/README.md has what each boot showed); the Mac test
 * (tests/host-mac.sh) runs it against macOS 27's own CMCapture.
 */
#include <CoreFoundation/CoreFoundation.h>
#include <CoreMedia/CoreMedia.h>
#include <CoreVideo/CoreVideo.h>
#include <IOSurface/IOSurfaceRef.h>
#include <Block.h>
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <errno.h>
#include <execinfo.h>
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <math.h>
#include <pthread.h>
#include <pthread/qos.h>
#if __has_include(<ptrauth.h>)
#include <ptrauth.h>
#endif
#include <stdatomic.h>
#include <time.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <unistd.h>
#include "OneiOSCamera.h"
#include "oneios_camera_formats.h"
#include "oneios_camera_pool.h"
#include "oneios_camera_proto.h"
#include "oneios_camera_reader.h"

/* ---- CoreMedia's derived objects, as CMCapture 27 lays them out (see the top) ---- */
typedef struct OpaqueCMBaseObject *CMBaseObjRef;
typedef const void *CMBaseClassIDRef;

struct base_class {
	uint64_t version;
	uint64_t storage_size;
	Boolean (*equal)(CMBaseObjRef, CMBaseObjRef);
	OSStatus (*invalidate)(CMBaseObjRef);
	void (*finalize)(CMBaseObjRef);
	CFStringRef (*copy_debug_description)(CMBaseObjRef);
	OSStatus (*copy_property)(CMBaseObjRef, CFStringRef, CFAllocatorRef, void *);
	OSStatus (*set_property)(CMBaseObjRef, CFStringRef, CFTypeRef);
	OSStatus (*notification_barrier)(CMBaseObjRef);
	const void *reserved[3];
};
struct device_class {
	uint64_t version;               /* 3 */
	void *processing_session_create;
	OSStatus (*request_streams)(CMBaseObjRef, CFArrayRef, CFDictionaryRef);
	OSStatus (*relinquish_streams)(CMBaseObjRef, CFArrayRef, CFDictionaryRef);
	void *pearl_calibration;
	void *reserved[3];
};
struct stream_class {
	uint64_t version;               /* 2 */
	OSStatus (*start)(CMBaseObjRef);
	OSStatus (*stop)(CMBaseObjRef);
	OSStatus (*add_attachments)(CMBaseObjRef, CMSampleBufferRef, CFDictionaryRef);
	void *reserved[2];
};
struct vtable {
	const void *reserved;
	const struct base_class *base;
	const void *derived;
};

#define ERR_PARAM               (-12780)
#define ERR_UNSUPPORTED         (-12782)
#define ERR_NOT_AVAILABLE       (-12783)

static OSStatus (*derived_create)(CFAllocatorRef, const struct vtable *, CMBaseClassIDRef, CMBaseObjRef *);
static void *(*derived_storage)(CMBaseObjRef);
static CMBaseClassIDRef (*device_class_id)(void);
static CMBaseClassIDRef (*stream_class_id)(void);
static CMBaseClassIDRef (*group_class_id)(void);  /* FigCaptureSynchronizedStreamsGroupGetClassID: none, no lens groups */
static CFStringRef port_back, port_front, port_superwide, port_tele;
static CFStringRef md_attachment;       /* kFigCaptureSampleBufferAttachmentKey_MetadataDictionary */
static CFStringRef md_sensor_id;        /* kFigCapturePropertyValue_SensorID ("sensorID"): ModuleInfo's key */
static CFStringRef md_module_keys[5];   /* ModuleLensID, ModuleActuatorID, ModuleIntegratorID, ModuleFocusID, ModuleIRFilterID */
static CFStringRef wb_keys[3];          /* kFigCaptureStreamWhiteBalanceGainKey_Red, _Green, _Blue (CMCaptureCore) */

static CFStringRef
symbol_string(const char *name)
{
	CFStringRef *p = dlsym(RTLD_DEFAULT, name);

	return p != NULL ? *p : NULL;
}

static bool
find_functions(void)
{
	derived_create = dlsym(RTLD_DEFAULT, "CMDerivedObjectCreate");
	derived_storage = dlsym(RTLD_DEFAULT, "CMBaseObjectGetDerivedStorage");
	device_class_id = dlsym(RTLD_DEFAULT, "FigCaptureDeviceGetClassID");
	stream_class_id = dlsym(RTLD_DEFAULT, "FigCaptureStreamGetClassID");
	port_back = symbol_string("kFigCapturePortType_BackFacingCamera");
	group_class_id = dlsym(RTLD_DEFAULT, "FigCaptureSynchronizedStreamsGroupGetClassID");
	port_superwide = symbol_string("kFigCapturePortType_BackFacingSuperWideCamera");
	port_tele = symbol_string("kFigCapturePortType_BackFacingTelephotoCamera");
	/* The iPhone 17 Pro's front camera is a super-wide one: V54's AVCaptureSession.plist builds "Front Camera" and "Front Ultra
	 * Wide Camera" from a PortTypeFrontSuperWide stream (iOS's log, 2026-11-23: "unable to find a stream with port type
	 * PortTypeFrontSuperWide" with our PortTypeFront stream there). */
	port_front = symbol_string("kFigCapturePortType_FrontFacingSuperWideCamera");
	md_attachment = symbol_string("kFigCaptureSampleBufferAttachmentKey_MetadataDictionary");
	md_sensor_id = symbol_string("kFigCapturePropertyValue_SensorID");
	md_module_keys[0] = symbol_string("kFigCapturePropertyValue_ModuleLensID");
	md_module_keys[1] = symbol_string("kFigCapturePropertyValue_ModuleActuatorID");
	md_module_keys[2] = symbol_string("kFigCapturePropertyValue_ModuleIntegratorID");
	md_module_keys[3] = symbol_string("kFigCapturePropertyValue_ModuleFocusID");
	md_module_keys[4] = symbol_string("kFigCapturePropertyValue_ModuleIRFilterID");
	wb_keys[0] = symbol_string("kFigCaptureStreamWhiteBalanceGainKey_Red");
	wb_keys[1] = symbol_string("kFigCaptureStreamWhiteBalanceGainKey_Green");
	wb_keys[2] = symbol_string("kFigCaptureStreamWhiteBalanceGainKey_Blue");
	if (port_back == NULL) {
		port_back = CFSTR("PortTypeBack");
	}
	if (port_front == NULL) {
		port_front = CFSTR("PortTypeFrontSuperWide");
	}
	if (port_superwide == NULL) {
		port_superwide = CFSTR("PortTypeBackSuperWide");
	}
	if (port_tele == NULL) {
		port_tele = CFSTR("PortTypeBackTelephoto");
	}
	oneios_camera_say("CoreMedia: CMDerivedObjectCreate %s, FigCaptureDeviceGetClassID %s, FigCaptureStreamGetClassID %s, "
	    "metadata key %s", derived_create ? "found" : "MISSING", device_class_id ? "found" : "MISSING",
	    stream_class_id ? "found" : "MISSING", md_attachment ? "found" : "missing");
	return derived_create && derived_storage && device_class_id && stream_class_id;
}

/* ---- small helpers ---- */
static CFNumberRef
number_i(int64_t v)
{
	return CFNumberCreate(NULL, kCFNumberSInt64Type, &v);
}

static CFNumberRef
number_f(double v)
{
	return CFNumberCreate(NULL, kCFNumberDoubleType, &v);
}

static CFMutableDictionaryRef
new_dict(void)
{
	return CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
}

/* Puts `value` under `key` and releases it. */
static void
put(CFMutableDictionaryRef d, const char *key, CFTypeRef value)
{
	CFStringRef k = CFStringCreateWithCString(NULL, key, kCFStringEncodingUTF8);

	if (value != NULL) {
		CFDictionarySetValue(d, k, value);
		CFRelease(value);
	}
	CFRelease(k);
}

static bool
key_is(CFStringRef key, const char *name)
{
	char buffer[160];

	return key != NULL && CFGetTypeID(key) == CFStringGetTypeID() &&
	    CFStringGetCString(key, buffer, sizeof(buffer), kCFStringEncodingUTF8) && strcmp(buffer, name) == 0;
}

static double
number_of(CFTypeRef v, double otherwise)
{
	double n = otherwise;

	if (v != NULL && CFGetTypeID(v) == CFNumberGetTypeID()) {
		CFNumberGetValue(v, kCFNumberDoubleType, &n);
	} else if (v != NULL && CFGetTypeID(v) == CFBooleanGetTypeID()) {
		n = CFBooleanGetValue(v);
	}
	return n;
}

static CFMutableSetRef said_names;
static pthread_mutex_t said_lock = PTHREAD_MUTEX_INITIALIZER;

/* Says `what key = value` the first time this pair of what and key comes. */
static void
say_once(const char *what, CFStringRef key, CFTypeRef value)
{
	CFStringRef tag = CFStringCreateWithFormat(NULL, NULL, CFSTR("%s %@"), what, key);
	char name[160] = "?", text[240] = "";
	bool first;

	pthread_mutex_lock(&said_lock);
	if (said_names == NULL) {
		said_names = CFSetCreateMutable(NULL, 0, &kCFTypeSetCallBacks);
	}
	first = !CFSetContainsValue(said_names, tag);
	CFSetAddValue(said_names, tag);
	pthread_mutex_unlock(&said_lock);
	CFRelease(tag);
	if (!first) {
		return;
	}
	if (key != NULL) {
		CFStringGetCString(key, name, sizeof(name), kCFStringEncodingUTF8);
	}
	if (value != NULL) {
		CFStringRef d = CFCopyDescription(value);

		if (d != NULL) {
			CFIndex used = 0;

			CFStringGetBytes(d, CFRangeMake(0, CFStringGetLength(d)), kCFStringEncodingUTF8, '?', false,
			    (UInt8 *)text, (CFIndex)(sizeof(text) - 1), &used);
			text[used] = '\0';
			CFRelease(d);
		}
		for (char *c = text; *c; c++) {
			*c = *c == '\n' ? ' ' : *c;
		}
	}
	oneios_camera_say("%s %s%s%s", what, name, value ? " = " : "", text);
}

/* ---- the properties each object lists (SupportedPropertiesDictionary: { name: { PropertyType, ReadWriteStatus } }) ---- */
struct prop {
	const char *name, *type, *access;
};

static const struct prop stream_props[] = {
	/* ModuleInfo must be listed: BWFigCaptureStream asks it with requireSupported, and answers -12787 itself for a name
	 * that is not here (phone 2026-11-23: "failed to copy ModuleInfo (err=-12787)") */
	{ "PortType", "String", "ReadOnly" }, { "ModuleInfo", "Collection", "ReadOnly" }, { "UniqueID", "String", "ReadOnly" },
	{ "ModelID", "String", "ReadOnly" }, { "NonLocalizedName", "String", "ReadOnly" }, { "LocalizedName", "String", "ReadOnly" },
	{ "Manufacturer", "String", "ReadOnly" },
	/* asked with requireSupported too, when CMCapture makes the source (its DefaultWhiteBalanceGains): phone 2026-11-23, "failed to
	 * copy WhiteBalanceGain (err=-12787)" for both streams */
	{ "WhiteBalanceGain", "Collection", "ReadOnly" },
	{ "SupportedFormatsArray", "Collection", "ReadOnly" }, { "FocalLength", "Number", "ReadOnly" },
	{ "LensFNumber", "Number", "ReadOnly" }, { "PixelSize", "Number", "ReadOnly" },
	{ "MaxZoomFactor", "Number", "ReadOnly" }, { "SupportedColorSpaces", "Collection", "ReadOnly" },
	{ "HasAutoFocusPositionSensor", "Boolean", "ReadOnly" }, { "Clock", "Clock", "ReadOnly" },
	{ "FormatIndex", "Number", "ReadWrite" }, { "MinimumFrameRate", "Number", "ReadWrite" }, { "MaximumFrameRate", "Number", "ReadWrite" },
	{ "MaximumAllowedFrameRate", "Number", "ReadWrite" }, { "VideoOutputConfigurations", "Collection", "ReadWrite" },
	{ "VideoOutputsEnabled", "Collection", "ReadWrite" }, { "VideoOutputHandlers", "Collection", "WriteOnly" },
	{ "DeferAdditionOfAttachments", "Boolean", "ReadWrite" }, { "TorchLevel", "Number", "ReadWrite" },
	{ "TorchActive", "Boolean", "ReadOnly" }, { "TorchOverheated", "Boolean", "ReadOnly" },
	{ "TorchBeamWidth", "Number", "ReadWrite" },
	{ "LowCurrentTorchEnabled", "Boolean", "ReadWrite" }, { "HighCurrentTorchEnabled", "Boolean", "ReadWrite" },
	{ "ColorSpace", "Number", "ReadWrite" }, { "ZoomFactor", "Number", "ReadWrite" },
	{ "ExposureBias", "Number", "ReadWrite" }, { "DeviceOrientation", "Number", "ReadWrite" }, { "FlashMode", "Number", "ReadWrite" },
	{ "StillImageCaptureNow", "Collection", "WriteOnly" }, { "LockAENow", "Boolean", "WriteOnly" }, { "UnlockAENow", "Boolean", "WriteOnly" },
	{ "LockAWBNow", "Boolean", "WriteOnly" }, { "UnlockAWBNow", "Boolean", "WriteOnly" }, { "MaxIntegrationTime", "Number", "ReadWrite" },
	{ "AEMaxGain", "Number", "ReadWrite" }, { "AEMinGain", "Number", "ReadWrite" }, { "FaceDetectionEnabled", "Boolean", "ReadWrite" },
	{ "FaceDetectionConfiguration", "Collection", "ReadWrite" }, { "LTMThumbnailMetadataEnabled", "Boolean", "ReadWrite" },
	{ "DeliverLTMThumbnailMetadataOnStreamingOutputs", "Boolean", "ReadWrite" },
	{ "VideoRecordingInProgress", "Boolean", "ReadWrite" }, { "MemoryPoolID", "Number", "ReadWrite" },
	{ "ChromaNoiseReductionEnabled", "Boolean", "ReadWrite" }, { "TemporalNoiseReductionEnabled", "Boolean", "ReadWrite" },
	{ "MultipleOutputSupportEnabled", "Boolean", "ReadWrite" }, { "VideoOutputsColorInfo", "Collection", "ReadWrite" },
	{ "RegionOfInterestForCameraControls", "Collection", "ReadWrite" }, { "AEMeteringMode", "Number", "ReadWrite" },
	/* The ISP's 3A controls fsbp_Autofocus and the AE code set on every lens (zm40-zm52: "failed to set
	 * AEWindowParams (err=-12787)" 105 times in zm52 at a tap, HistogramParams 132, AEFaceDetectionMetering 126,
	 * AEStability and AEConvergenceSpeed 111, MatrixFocusParams and AFSearchPositions 81, LuxAdaptiveParameters 27, each
	 * one a FigSampleBufferProcessor_Autofocus.m:4417 err=-12787): BWFigCaptureStream refuses a name not listed here.
	 * The HAL runs its own AE and AF, so they are taken and not used ("stream: set (taken, not used)"). */
	{ "AEWindowParams", "Collection", "ReadWrite" }, { "Apply3AWindowSettings", "Boolean", "ReadWrite" },
	{ "HistogramParams", "Collection", "ReadWrite" }, { "AEFaceDetectionMetering", "Number", "ReadWrite" },
	{ "AEStability", "Number", "ReadWrite" }, { "AEConvergenceSpeed", "Number", "ReadWrite" },
	{ "MatrixFocusParams", "Collection", "ReadWrite" }, { "AFSearchPositions", "Collection", "ReadWrite" },
	{ "LuxAdaptiveParameters", "Collection", "ReadWrite" },
	{ "MaxFrameCoalescingDuration", "Number", "ReadWrite" }, { "LimitAERange", "Boolean", "ReadWrite" },
	{ "TimeMachineSuspendNow", "Boolean", "WriteOnly" }, { "TimeMachineResumeNow", "Boolean", "WriteOnly" },
	{ "AutoFocusNow", "Collection", "WriteOnly" }, { "ContinuousAutoFocusNow", "Collection", "WriteOnly" },
	{ "FocusNow", "Collection", "WriteOnly" }, { "LockAFNow", "Boolean", "WriteOnly" }, { "AFWindowParams", "Collection", "ReadWrite" },
	{ "AutoFocusMode", "Number", "ReadWrite" },
	/* A lens of a group (iOS 27's Primary/Secondary names; CMCaptureCore keeps the old Master/Slave symbols, CMCapture
	 * 24B156 reads these): -[BWFigVideoCaptureStream init...synchronizedStreamsGroup:] copies the secondary
	 * configuration with requireSupported, and without the name answered -12787 for every start of the Triple device
	 * (zm4, 2026-12-10: BWFigVideoCaptureStream.m:543, 1416 times, the preview black) */
	{ "SynchronizedStreamsSecondaryStreamConfiguration", "Collection", "ReadWrite" },
	{ "SynchronizedStreamsSlaveConfiguration", "Collection", "ReadWrite" },
	{ "SynchronizedStreamsIsSynchronizationSource", "Boolean", "ReadOnly" },
	{ "SynchronizedStreamsBaseZoomFactorRelativeToSynchronizationSource", "Number", "ReadOnly" },
	{ "SynchronizedStreamsLensOcclusionDetectionEnabled", "Boolean", "ReadWrite" },
	/* -[BWMultiStreamCameraSourceNode initWithCaptureDevice:captureStream:] sets _supportsDecouplingPrimaryScalerOnly when
	 * the stream lists it (an iPhone's streams do). zm6 still failed at BWMultiStreamCameraSourceNode.m:5198 with it: that
	 * -12780 was the ultra-wide's GDC outputs (OneiOSCamera.c oneios_camera_no_gdc, zm8) */
	{ "DecouplePrimaryScalerFromStreaming", "Boolean", "ReadWrite" },
	/* The lens's calibration for the Triple preview's stitcher (zm9 2026-12-10): BWFigVideoCaptureStream reads
	 * SensorDimensions ({width, height}) and OpticalCenter (a CGPoint dictionary in the active format's sensor pixels) at
	 * init; without SensorDimensions BWAdaptiveCorrectionPreviewRegistration.m:182 asserted "sensorDimensions", the
	 * BWPreviewStitcherNode had no registration (FigCapturePreviewSinkPipeline.m:1213 "stitcherNode") and the session
	 * tore the preview down (FigCaptureSession.m:15770, 522 times); without OpticalCenter every frame logged "Missing
	 * optical center - proceeding without" (1566 lines). The HAL's frames are centred and corrected: the centre of
	 * the sensor is answered. */
	{ "SensorDimensions", "Collection", "ReadOnly" },
	{ "OpticalCenter", "Collection", "ReadOnly" },
	/* BWMultiStreamCameraSourceNode + BWFigVideoCaptureDevice (iOS 27.2.1 24B156) query
	 * SensorRawOutputBufferPoolRequirements and
	 * ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements during
	 * _updateOutputRequirements -> _supportedPixelFormatsForOutputID ("StillImageRaw"/"Raw") and
	 * sensorRawPixelFormat, and configure the shared raw pool via SensorRawOutputBufferPool(s) and
	 * SensorRawOutputRetainedBufferCount(s). */
	{ "SensorRawOutputBufferPoolRequirements", "Collection", "ReadOnly" },
	{ "ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements", "Collection", "ReadOnly" },
	{ "SensorRawOutputBufferPool", "Collection", "ReadWrite" },
	{ "SensorRawOutputBufferPools", "Collection", "ReadWrite" },
	{ "SensorRawOutputRetainedBufferCount", "Number", "ReadWrite" },
	{ "SensorRawOutputRetainedBufferCounts", "Collection", "ReadWrite" },
	{ "MaximumFrameRateForSensorRawOutputBufferPoolRequirements", "Number", "ReadWrite" },
	/* The still-image graph sets it with requireSupported once the source is up; BWFigCaptureStream answers -12787
	 * itself for a name not listed here, and BWGraph's build then fails (BWGraph.m:1395, FigCaptureSession -16401,
	 * AVFoundation -11800, the viewfinder closed with RuntimeError). Boot 15 (2026-12-06, the first boot past the
	 * Boot 14 SIGABRT): "failed to set SceneClassifierVersion (err=-12787) to 1282" before each of its 71 graph
	 * failures, never in a boot without them. Kept and read back as given; there is no scene classifier here. */
	{ "SceneClassifierVersion", "Number", "ReadWrite" },
}, device_props[] = {
	{ "StreamArray", "Collection", "ReadOnly" }, { "Clock", "Clock", "ReadOnly" }, { "ClientIsActive", "Boolean", "ReadWrite" },
	{ "SupportedSynchronizedStreamsGroups", "Collection", "ReadOnly" }, { "MemoryPoolID", "Number", "ReadWrite" },
	{ "SupportedISPProcessionSessionTypes", "Collection", "ReadOnly" },
	/* BWMultiStreamCameraSourceNode's intrinsic-matrix delivery asks the characterization through the source
	 * attributes CMCapture derives from the device (kFigCaptureSourceAttributeKey_FocalLengthCharacterization, read
	 * in CMCapture's csu_createSourceInfoDictionaries...); answering it keeps FigMotionGetCameraCharacterizationData
	 * (FigMotionProcessingUtilities.c:1756) out of its -12783 bail (see device_copy_property). */
	{ "FocalLengthCharacterization", "Collection", "ReadOnly" },
};

static CFDictionaryRef
supported(const struct prop *p, size_t n)
{
	CFMutableDictionaryRef all = new_dict();

	for (size_t i = 0; i < n; i++) {
		CFMutableDictionaryRef one = new_dict();

		put(one, "PropertyType", CFStringCreateWithCString(NULL, p[i].type, kCFStringEncodingUTF8));
		put(one, "ReadWriteStatus", CFStringCreateWithCString(NULL, p[i].access, kCFStringEncodingUTF8));
		put(all, p[i].name, one);
	}
	return all;
}

/* ---- the cameras ---- */
#define PF_420F 0x34323066u     /* '420f' */
#define PF_420V 0x34323076u     /* '420v' */
#define PF_X420 0x78343230u     /* 'x420': 10-bit 4:2:0 video range (V54's -10Bit device formats) */
#define PF_X422 0x78343232u     /* 'x422': 10-bit 4:2:2 video range (V54's -422-10Bit device formats) */
#define PF_XF20 0x78663230u     /* 'xf20': 10-bit 4:2:0 full range */
#define PF_XF22 0x78663232u     /* 'xf22': 10-bit 4:2:2 full range */
#define PF_BGRA 0x42475241u     /* 'BGRA' */
#define PF_L008 0x4c303038u     /* 'L008': 8-bit single-channel semantic mask */
#define PF_BGG4 0x62676734u     /* 'bgg4': kCVPixelFormatType_14Bayer_BGGR (StillImageRaw / Raw) */
#define PF_RGG4 0x72676734u     /* 'rgg4': kCVPixelFormatType_14Bayer_RGGB */
#define PF_GBR4 0x67627234u     /* 'gbr4': kCVPixelFormatType_14Bayer_GBRG */
#define PF_GRB4 0x67726234u     /* 'grb4': kCVPixelFormatType_14Bayer_GRBG */
#define PF_BGP2 0x62677032u     /* 'bgp2': packed Bayer raw */
#define PF_BP16 0x62703136u     /* 'bp16': 16-bit packed Bayer raw (H16ISP::getCVPixelFormat) */
#define PF_BVC8 0x62766338u     /* 'bvc8': regrouped (versatile) Bayer raw, H16ISP::getCVPixelFormat's sensor raw */
#define PF_BXC8 0x62786338u     /* 'bxc8': its sibling layout (FigCapturePixelFormatEquivalentRegroupedLayoutPixelFormat) */
/* The sensor-raw format a stream reports (SensorRawPixelFormat, SensorRawOutputBufferPoolRequirements, the raw outputs'
 * configurations). Boot 15f/15g (2026-12-06): with bgg4 every Photo-mode graph failed -16401, the source's raw output
 * (bgg4) meeting the still pipeline's raw consumer behind the Still Image Coordinator, which takes only [bxc8, bvc8]
 * with WidthAlignment 16. A real iPhone18,2 ISP hands out bvc8 (H16ISP::getCVPixelFormat; CoreVideo registers it), so
 * the stream reports bvc8 too. The raw outputs stay passive: the software ISP never writes them. */
#define PF_SENSOR_RAW PF_BVC8
#define MAX_STREAMS 4
#define OUTPUTS 4
static const char *const output_names[OUTPUTS] = { "PrimaryScaler", "SecondaryScaler", "StillImage", "IntermediateTap" };

/* Which lens of the back group a stream is (README "The back lenses"): its port type and its share of the zoom. */
enum lens { LENS_NONE, LENS_WIDE, LENS_SUPERWIDE, LENS_TELE };

struct camera {
	uint32_t role;                  /* the kernel's camera that feeds it: ONEIOS_CAMERA_WIDE, ONEIOS_CAMERA_FRONT */
	const char *name;               /* the device's uniqueName in AVCaptureSession.plist */
	const char *unique_id;
	bool front;
	double focal_length, f_number, pixel_size;
	int sensor_id;                  /* when CameraSetup.plist's DefaultSensorIDs has none for the port */
	const char *devices[4];         /* the plist's devices on this stream's port, whose named formats it must have */
	enum lens lens;                 /* LENS_SUPERWIDE and LENS_TELE: listed only when the host takes the zoom */
};

/*
 * The back wide camera and the front camera, named as V54's plist names the devices whose stream formats they take.
 * The sensor IDs are V54's own (CameraSetup.plist TuningParameters.DefaultSensorIDs: PortTypeBack 0x0903,
 * PortTypeBackSuperWide 0x0972, PortTypeBackTelephoto 0x0973, PortTypeFrontSuperWide 0x0914): CMCapture keys every
 * camera table by port type and "0x%04x" of the stream's ModuleInfo sensorID. The ultra-wide and the telephoto had 0
 * here, and the plist lookup missed (it read DefaultSensorIDs at the top level), so their ModuleInfo said 0x0000
 * ("csu_createResolvedStreamFormatsDict: Unexpected sensor ID (0x0000) found for PortTypeBackSuperWide") and its
 * ModuleActuatorID was 0: FigMotionGetCameraCharacterizationData took the legacy LensID walk for those ports and failed
 * (FigMotionProcessingUtilities.c:1860/:1756 err=-12783), FigSampleBufferProcessorCreateForMotionAttachments failed
 * ("MotionAttachments: 1. error -12783, setup SBP"), BWMotionAttachmentsNode dropped every video frame, and
 * BWFileCoordinatorNode never saw a first frame ("stopping while still trying to start recording", zm25/zm26).
 *
 * Each device of the plist on a stream's port resolves its own named formats against that one stream's formats (phone
 * 2026-11-23: "Resolving formats for Front Ultra Wide Camera, using 8 stream formats", then the same 8 for "Front Camera",
 * which is the plist's "Front Virtual Camera", and for "Front Ultra Wide Metadata Camera"). So the front stream has the
 * formats of all three; the Camera app's front camera is "Front Camera", which had none ("does not support
 * AVCaptureSessionPresetHigh", no input, no picture).
 *
 * The ultra-wide and the telephoto (2026-12-10): streams of their own on PortTypeBackSuperWide and PortTypeBackTelephoto,
 * so that CMCapture keeps V54's "Back Ultra Wide Camera", "Back Telephoto Camera" and the virtual "Back Dual Wide",
 * "Back Dual" and "Back Triple Camera" built from them (each needs a synchronized streams group: lens_groups), and the
 * Camera app shows its lens buttons beside 1x. All three are fed by the phone's one logical back camera (on the Galaxy
 * S25 Ultra camera 0, CAM_AUTO_NORMAL_UW_W_T_MCX: 0.6x, 1x, 3x and 5x behind one stream): the zoom iOS asks of the
 * lens in use goes to the host as the HAL's zoom ratio (ONEIOS_CAMERA_ZOOM, lens_zoom_send), and Samsung's own lens
 * switching picks the physical camera. They are listed only when the host takes that zoom (lenses_usable); boot
 * argument oneios-camera-lenses=0 lists the back wide camera alone, as before.
 */
static const struct camera known[MAX_STREAMS] = {
	{ ONEIOS_CAMERA_WIDE, "Back Camera", "com.apple.avfoundation.avcapturedevice.built-in_video:0", false, 6.3, 1.7, 1.0, 0x0903,
	  { "Back Camera", "Back Dual Wide Camera", "Back Dual Camera", "Back Triple Camera" }, LENS_WIDE },
	{ ONEIOS_CAMERA_FRONT, "Front Ultra Wide Camera", "com.apple.avfoundation.avcapturedevice.built-in_video:1", true, 3.3, 2.2, 1.0, 0x0914,
	  { "Front Ultra Wide Camera", "Front Virtual Camera", "Front Ultra Wide Metadata Camera" }, LENS_NONE },
	{ ONEIOS_CAMERA_WIDE, "Back Ultra Wide Camera", "com.apple.avfoundation.avcapturedevice.built-in_video:5", false, 2.2, 2.2, 0.7, 0x0972,
	  { "Back Ultra Wide Camera", "Back Dual Wide Camera", "Back Triple Camera" }, LENS_SUPERWIDE },
	{ ONEIOS_CAMERA_WIDE, "Back Telephoto Camera", "com.apple.avfoundation.avcapturedevice.built-in_video:2", false, 15.7, 2.8, 0.7, 0x0973,
	  { "Back Telephoto Camera", "Back Dual Camera", "Back Triple Camera" }, LENS_TELE },
};

/*
 * The front camera's view matrix (zm111, 2026-12-11: the front movie's VIS failed "Setup VIS Processor" -12780 and
 * every frame after it "when rendering"). VideoStabilizationV2's FigSampleBufferProcessorCreateForGyroVideoStabilization
 * reads each port's geometry from the device's cameraInfoByPortType (GVSExtractCameraGeometryFromCameraInfoByPortType):
 * the front's CameraPoseMatrix was nil ("cameraPoseData", :2181), so the processor bailed (:3328, -12780). That pose
 * comes from -[BWFigVideoCaptureStream init...]: the stream's own CameraViewMatrix property when it lists one (the pose
 * is its inverse), else the lens group's (the back lenses have a group), else, for a single camera on a platform above
 * 12, an identity 3x4 that CMCapture keeps for itself; our platform is not one, so the front stream had neither. The
 * front stream answers that same identity [R|t] (12 row-major floats, 48 bytes, as CMCapture's own default); boot
 * argument oneios-camera-front-view-matrix=0 lists nothing, as before. The back lenses keep their group's.
 */
static bool
front_view_matrix(const struct camera *camera)
{
	return camera->front && !oneios_camera_boot_arg("oneios-camera-front-view-matrix=0");
}

static CFDataRef
identity_view_matrix(void)
{
	static const float m[12] = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0 };

	return CFDataCreate(NULL, (const UInt8 *)m, sizeof(m));
}

#ifndef ONEIOS_CAMERA_SESSION_PLIST
#define ONEIOS_CAMERA_SESSION_PLIST "/System/Library/PrivateFrameworks/CMCapture.framework/V54/AVCaptureSession.plist"
#endif
#ifndef ONEIOS_CAMERA_SETUP_PLIST
#define ONEIOS_CAMERA_SETUP_PLIST "/System/Library/PrivateFrameworks/CMCapture.framework/V54/CameraSetup.plist"
#endif

static CFPropertyListRef session_plist, setup_plist;

static CFPropertyListRef
read_plist(const char *path)
{
	CFStringRef s = CFStringCreateWithCString(NULL, path, kCFStringEncodingUTF8);
	CFURLRef url = CFURLCreateWithFileSystemPath(NULL, s, kCFURLPOSIXPathStyle, false);
	CFReadStreamRef in = url ? CFReadStreamCreateWithFile(NULL, url) : NULL;
	CFPropertyListRef p = NULL;

	if (in != NULL && CFReadStreamOpen(in)) {
		p = CFPropertyListCreateWithStream(NULL, in, 0, kCFPropertyListImmutable, NULL, NULL);
		CFReadStreamClose(in);
	}
	if (in) {
		CFRelease(in);
	}
	if (url) {
		CFRelease(url);
	}
	CFRelease(s);
	return p;
}

/* The sensor ID of a port: CameraSetup.plist's DefaultSensorIDs ("0x0903"), else the camera's own. V54's plist keeps
 * the table under TuningParameters ({ TuningParameters = { Common, DefaultSensorIDs, PortTypeBack, ... } }, 24B156);
 * the top level is still looked at first. */
static int
sensor_id_for(CFStringRef port, const struct camera *c)
{
	CFDictionaryRef top = setup_plist != NULL && CFGetTypeID(setup_plist) == CFDictionaryGetTypeID() ? setup_plist : NULL;
	CFDictionaryRef ids = top != NULL ? CFDictionaryGetValue(top, CFSTR("DefaultSensorIDs")) : NULL;

	if (ids == NULL && top != NULL) {
		CFDictionaryRef tuning = CFDictionaryGetValue(top, CFSTR("TuningParameters"));

		ids = tuning != NULL && CFGetTypeID(tuning) == CFDictionaryGetTypeID() ?
		    CFDictionaryGetValue(tuning, CFSTR("DefaultSensorIDs")) : NULL;
	}
	CFStringRef text = ids != NULL && CFGetTypeID(ids) == CFDictionaryGetTypeID() ? CFDictionaryGetValue(ids, port) : NULL;
	char buffer[24];

	if (text != NULL && CFGetTypeID(text) == CFStringGetTypeID() && CFStringGetCString(text, buffer, sizeof(buffer), kCFStringEncodingUTF8)) {
		long id = strtol(buffer, NULL, 16);

		if (id > 0 && id < 0x10000) {
			return (int)id;
		}
	}
	return c->sensor_id;
}

/*
 * The tone curve the frames' metadata says (kFigCaptureStreamMetadata_ToneCurve, an NSNumber) and the NRF tuning it
 * picks (zm49 2026-12-10). With the frames' SensorID NRFV4 found the sensor's tuning, then failed one level down:
 * -[UBProcessorV4 initFrameProperties:cameraInfo:metadata:pixelBuffer:] makes a YUV frame's inputColorSpace from the
 * metadata's ToneCurve (none or 0: 0; 1: 1; a linear half-float format or a ColorCorrectionMatrix with BlackLevel: 2),
 * and -[UBProcessorV4 getProcessingTypeKey:metadata:separateHWISP:] takes, for the photograph's processing type 1 (UB),
 * "ToneMappedUBParameters" when inputColorSpace is 0 and "DefaultUBModeParameters" (the Quadra variants for a quadra
 * frame) otherwise. -[UBProcessorV4 requestTuningParametersIfNeeded:cfp:] then reads that key of each part of the
 * sensor's NRFParameters (getTuningFrom:forCaptureType:): V54's IQTuning plists (BackWide-, BackSuperWide-, BackTele-,
 * Front-IQTuning.plist, which CameraSetup.plist's per-sensor "IQTuning" names) have DefaultUBMode(Quadra)Parameters in
 * DenoiseAndSharpening, NoiseModel, Fusion and ToneMapping and no ToneMappedUB key at all, so without a ToneCurve
 * _nrfPlist->denoiseAndSharpening was nil (Fig assert UBProcessorV4.m:1111), addFrame: answered -73247, frames 2-4 were
 * skipped and the photograph failed -12780. Our frames are the HAL's tone-mapped YUV, an iPhone ISP's YUV is the same,
 * and 1 is the value that takes the tuning V54 has. Boot argument oneios-camera-frame-tone-curve=0 leaves it out (the
 * rollback: the zm49 behaviour).
 */
static int
frame_tone_curve(void)
{
	return oneios_camera_boot_arg("oneios-camera-frame-tone-curve=0") ? 0 : 1;
}

/* A dictionary's value for a C string key, when it is a dictionary. */
static CFDictionaryRef
dict_at(CFTypeRef d, const char *key)
{
	CFStringRef k = CFStringCreateWithCString(NULL, key, kCFStringEncodingUTF8);
	CFTypeRef v = d != NULL && CFGetTypeID(d) == CFDictionaryGetTypeID() ? CFDictionaryGetValue(d, k) : NULL;

	CFRelease(k);
	return v != NULL && CFGetTypeID(v) == CFDictionaryGetTypeID() ? v : NULL;
}

/*
 * The lasting line of the NRF tuning a camera's frames get (said with "the device made"): the sensor's IQTuning file
 * from CameraSetup.plist (TuningParameters, port, "0x%04x", IQTuning), and whether the key frame_tone_curve makes
 * NRFV4 ask is in each part of its NRFParameters. Read once per camera: one ~220 KB plist each.
 */
static const char *
nrf_tuning_note(CFStringRef port, const struct camera *c, int sensor_id)
{
	static const char *parts[] = { "DenoiseAndSharpening", "NoiseModel", "Fusion", "ToneMapping" };
	static char notes[MAX_STREAMS][256];
	static bool made[MAX_STREAMS];
	ptrdiff_t i = c - known;
	CFDictionaryRef top, tuning, nrf;
	CFStringRef file;
	char name[96], path[512], sensor[8];
	const char *want = frame_tone_curve() != 0 ? "DefaultUBModeParameters" : "ToneMappedUBParameters";
	CFPropertyListRef iq;
	size_t used;

	if (i < 0 || i >= MAX_STREAMS) {
		return "";
	}
	if (made[i]) {
		return notes[i];
	}
	top = setup_plist != NULL && CFGetTypeID(setup_plist) == CFDictionaryGetTypeID() ? setup_plist : NULL;
	tuning = dict_at(top, "TuningParameters") != NULL ? dict_at(top, "TuningParameters") : top;
	snprintf(sensor, sizeof(sensor), "0x%04x", (unsigned)sensor_id);
	file = NULL;
	if (tuning != NULL && port != NULL) {
		CFTypeRef by_port = CFDictionaryGetValue(tuning, port);

		file = dict_at(by_port, sensor) != NULL ? CFDictionaryGetValue(dict_at(by_port, sensor), CFSTR("IQTuning")) : NULL;
	}
	if (file == NULL || CFGetTypeID(file) != CFStringGetTypeID() ||
	    !CFStringGetCString(file, name, sizeof(name), kCFStringEncodingUTF8) || strchr(name, '/') != NULL) {
		snprintf(notes[i], sizeof(notes[i]), "NRF tuning: no IQTuning for sensor %s in CameraSetup.plist%s", sensor,
		    top == NULL ? " (not read)" : "");
		made[i] = true;
		return notes[i];
	}
	snprintf(path, sizeof(path), "%s", ONEIOS_CAMERA_SETUP_PLIST);
	if (strrchr(path, '/') != NULL) {
		strrchr(path, '/')[1] = '\0';
	} else {
		path[0] = '\0';
	}
	strlcat(path, name, sizeof(path));
	iq = read_plist(path);
	nrf = dict_at(dict_at(iq, "NRFParameters"), "NRFParameters");
	used = (size_t)snprintf(notes[i], sizeof(notes[i]), "NRF tuning %s of sensor %s: %s", name, sensor,
	    iq == NULL ? "not read" : nrf == NULL ? "no NRFParameters" : "");
	for (size_t p = 0; nrf != NULL && p < sizeof(parts) / sizeof(parts[0]) && used < sizeof(notes[i]); p++) {
		CFDictionaryRef part = dict_at(nrf, parts[p]);

		used += (size_t)snprintf(notes[i] + used, sizeof(notes[i]) - used, "%s%s %s", p ? ", " : "", parts[p],
		    part == NULL ? "none" : dict_at(part, want) != NULL ? "found" : "MISSING");
	}
	if (nrf != NULL && used < sizeof(notes[i])) {
		snprintf(notes[i] + used, sizeof(notes[i]) - used, " (key %s)", want);
	}
	if (iq != NULL) {
		CFRelease(iq);
	}
	made[i] = true;
	return notes[i];
}

static void
copy_entry(const void *key, const void *value, void *context)
{
	CFDictionarySetValue(context, key, value);
}

/*
 * A derived device's named format over its base device's (CMCapture's merge of a device with baseCaptureDeviceUniqueName):
 * a dictionary over a dictionary is merged key by key, anything else replaces. The ultra-wide's "Photo" is
 * { FastSwitchingConfiguration } over Back Camera's full "Photo" (SensorWidth 4032, FES, companions, ...), and a companion
 * given as { Unsupported = 1 } over the base's companion turns it off.
 */
static void
merge_entry(const void *key, const void *value, void *context)
{
	CFMutableDictionaryRef into = context;
	CFTypeRef had = CFDictionaryGetValue(into, key);

	if (had != NULL && CFGetTypeID(had) == CFDictionaryGetTypeID() && CFGetTypeID(value) == CFDictionaryGetTypeID()) {
		CFMutableDictionaryRef both = CFDictionaryCreateMutableCopy(NULL, 0, had);

		CFDictionaryApplyFunction(value, merge_entry, both);
		CFDictionarySetValue(into, key, both);
		CFRelease(both);
	} else {
		CFDictionarySetValue(into, key, value);
	}
}

/* A device's (or a device info base's) MultiStream FigCaptureStreamFormats, or NULL. */
static CFDictionaryRef
stream_formats_in(CFTypeRef d)
{
	CFDictionaryRef ms = d != NULL && CFGetTypeID(d) == CFDictionaryGetTypeID() ? CFDictionaryGetValue(d, CFSTR("MultiStream")) : NULL;
	CFDictionaryRef f = ms != NULL && CFGetTypeID(ms) == CFDictionaryGetTypeID() ? CFDictionaryGetValue(ms, CFSTR("FigCaptureStreamFormats")) : NULL;

	return f != NULL && CFGetTypeID(f) == CFDictionaryGetTypeID() ? f : NULL;
}

static CFMutableDictionaryRef base_plists;     /* the device info bases read so far: file name -> plist (kCFNull: none) */
static pthread_mutex_t base_lock = PTHREAD_MUTEX_INITIALIZER;

/* A device's deviceInfoBase file of the session plist's folder ("FrontUltraWideCamera-DeviceInfoBase.plist"), read once. */
static CFTypeRef
device_info_base(CFStringRef file)
{
	const char *session = ONEIOS_CAMERA_SESSION_PLIST;
	char name[128], path[600];
	const char *slash = session != NULL ? strrchr(session, '/') : NULL;
	CFTypeRef p;

	if (slash == NULL || file == NULL || CFGetTypeID(file) != CFStringGetTypeID() ||
	    !CFStringGetCString(file, name, sizeof(name), kCFStringEncodingUTF8) || strchr(name, '/') != NULL ||
	    (size_t)(slash - session) + 2 + strlen(name) > sizeof(path)) {
		return NULL;
	}
	pthread_mutex_lock(&base_lock);
	if (base_plists == NULL) {
		base_plists = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
	}
	p = CFDictionaryGetValue(base_plists, file);
	if (p == NULL) {
		snprintf(path, sizeof(path), "%.*s/%s", (int)(slash - session), session, name);
		p = read_plist(path);
		oneios_camera_say("%s: %s", path, p != NULL ? "read" : "not read");
		CFDictionarySetValue(base_plists, file, p != NULL ? p : kCFNull);
		if (p != NULL) {
			CFRelease(p);
		}
		p = CFDictionaryGetValue(base_plists, file);
	}
	pthread_mutex_unlock(&base_lock);
	return p != kCFNull ? p : NULL;
}

/*
 * The FigCaptureStreamFormats of the plist's device with this uniqueName, with those of its deviceInfoBase: V54's front
 * devices keep theirs there (FrontUltraWideCamera-DeviceInfoBase.plist has 22 named formats, the session plist's entry 8 more;
 * CMCapture asks both, phone 2026-11-23), over those of its base device (baseCaptureDeviceUniqueName: V54's back
 * ultra-wide, telephoto and virtual devices are overrides of "Back Camera"'s, merged name by name with merge_entry;
 * without that the ultra-wide's and telephoto's Photo and Video formats had no sensor size and resolved to no stream
 * format, and the virtual devices' formats had no pixel format: the Camera app aborted "Unknown pixel format ()",
 * zm2 2026-12-10). The device's own entry wins a name both have. A new dictionary, or NULL.
 */
static CFDictionaryRef device_stream_formats_at(const char *unique_name, int depth);

static CFDictionaryRef
device_stream_formats(const char *unique_name)
{
	return device_stream_formats_at(unique_name, 0);
}

static CFDictionaryRef
device_stream_formats_at(const char *unique_name, int depth)
{
	CFArrayRef devices = session_plist != NULL && CFGetTypeID(session_plist) == CFDictionaryGetTypeID() ?
	    CFDictionaryGetValue(session_plist, CFSTR("AVCaptureDevices")) : NULL;

	for (CFIndex i = 0; devices != NULL && CFGetTypeID(devices) == CFArrayGetTypeID() && i < CFArrayGetCount(devices); i++) {
		CFDictionaryRef d = CFArrayGetValueAtIndex(devices, i), own, base, from_above = NULL;
		CFStringRef name = CFGetTypeID(d) == CFDictionaryGetTypeID() ? CFDictionaryGetValue(d, CFSTR("uniqueName")) : NULL;
		CFStringRef above = name != NULL ? CFDictionaryGetValue(d, CFSTR("baseCaptureDeviceUniqueName")) : NULL;
		CFMutableDictionaryRef all;
		char text[80] = "", above_text[80] = "";

		if (name == NULL || CFGetTypeID(name) != CFStringGetTypeID() || !CFStringGetCString(name, text, sizeof(text), kCFStringEncodingUTF8) ||
		    strcmp(text, unique_name) != 0) {
			continue;
		}
		own = stream_formats_in(d);
		base = stream_formats_in(device_info_base(CFDictionaryGetValue(d, CFSTR("deviceInfoBase"))));
		if (above != NULL && CFGetTypeID(above) == CFStringGetTypeID() && depth < 4 &&
		    CFStringGetCString(above, above_text, sizeof(above_text), kCFStringEncodingUTF8) && strcmp(above_text, text) != 0) {
			from_above = device_stream_formats_at(above_text, depth + 1);
		}
		if ((own == NULL || CFDictionaryGetCount(own) == 0) && (base == NULL || CFDictionaryGetCount(base) == 0) &&
		    from_above == NULL) {
			return NULL;
		}
		all = from_above != NULL ? CFDictionaryCreateMutableCopy(NULL, 0, from_above) :
		    CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
		if (base != NULL) {
			CFDictionaryApplyFunction(base, copy_entry, all);
		}
		if (own != NULL) {
			CFDictionaryApplyFunction(own, from_above != NULL ? merge_entry : copy_entry, all);
		}
		if (from_above != NULL) {
			CFRelease(from_above);
		}
		return all;
	}
	return NULL;
}

/* Without the camera's devices in the plist (another model): the first back or front device's formats. */
static CFDictionaryRef
first_stream_formats(const struct camera *c, char *name, size_t room)
{
	CFArrayRef devices = session_plist != NULL && CFGetTypeID(session_plist) == CFDictionaryGetTypeID() ?
	    CFDictionaryGetValue(session_plist, CFSTR("AVCaptureDevices")) : NULL;

	for (CFIndex i = 0; devices != NULL && CFGetTypeID(devices) == CFArrayGetTypeID() && i < CFArrayGetCount(devices); i++) {
		CFDictionaryRef d = CFArrayGetValueAtIndex(devices, i);
		CFStringRef n = CFGetTypeID(d) == CFDictionaryGetTypeID() ? CFDictionaryGetValue(d, CFSTR("uniqueName")) : NULL;
		CFDictionaryRef f;

		if (n != NULL && CFGetTypeID(n) == CFStringGetTypeID() && CFStringGetCString(n, name, (CFIndex)room, kCFStringEncodingUTF8) &&
		    strncmp(name, c->front ? "Front" : "Back", c->front ? 5 : 4) == 0 && (f = device_stream_formats(name)) != NULL) {
			return f;
		}
	}
	return NULL;
}

static CFDictionaryRef
output_info_for_formats(int width, int height, const uint32_t *formats, size_t n_formats)
{
	CFMutableDictionaryRef o = new_dict();
	CFNumberRef pf[16];
	size_t count = n_formats < 16 ? n_formats : 16;

	for (size_t i = 0; i < count; i++) {
		pf[i] = number_i((int64_t)formats[i]);
	}
	put(o, "SupportedPixelFormats", CFArrayCreate(NULL, (const void **)pf, (CFIndex)count, &kCFTypeArrayCallBacks));
	for (size_t i = 0; i < count; i++) {
		CFRelease(pf[i]);
	}
	put(o, "NativeWidth", number_i(width));
	put(o, "NativeHeight", number_i(height));
	put(o, "MaxDownscaleFactor", number_f(32));
	put(o, "MaxScaleFactor", number_f(1));
	put(o, "MinScaleFactor", number_f(1.0 / 32));
	put(o, "OutputWidthAlignmentRequirement", number_i(16));
	return o;
}

static CFDictionaryRef
output_info(int width, int height)
{
	static const uint32_t video_pf[] = {
		PF_420F, PF_420V, PF_X420, PF_X422, PF_XF20, PF_XF22, PF_BGRA
	};

	return output_info_for_formats(width, height, video_pf, sizeof(video_pf) / sizeof(video_pf[0]));
}

/* Bayer raw output capabilities for StillImageRaw / Raw / StillImageQuadra (deliberately excludes 'btp2' ProRes RAW). */
static CFDictionaryRef
raw_output_info(int width, int height)
{
	static const uint32_t raw_pf[] = {
		PF_BVC8, PF_BXC8, PF_BGG4, PF_RGG4, PF_GBR4, PF_GRB4, PF_BGP2, PF_BP16, PF_420F, PF_420V
	};

	return output_info_for_formats(width, height, raw_pf, sizeof(raw_pf) / sizeof(raw_pf[0]));
}

static CFDictionaryRef
huemap_output_info(int width, int height)
{
	static const uint32_t huemap_pf[] = {
		PF_L008, PF_420F, PF_420V, PF_BGRA
	};

	return output_info_for_formats(width, height, huemap_pf, sizeof(huemap_pf) / sizeof(huemap_pf[0]));
}

static CFDictionaryRef
metadata_feature_cap(int max_w, int max_h, uint32_t pf, bool post_ltm)
{
	CFMutableDictionaryRef cap = new_dict(), dims = new_dict();
	CFNumberRef pfn = number_i((int)pf);

	put(dims, "width", number_i(max_w));
	put(dims, "height", number_i(max_h));
	put(cap, "MaxOutputDimensions", dims);
	put(cap, "SupportedPixelFormats", CFArrayCreate(NULL, (const void **)&pfn, 1, &kCFTypeArrayCallBacks));
	CFRelease(pfn);
	if (post_ltm) {
		put(cap, "PostLTMThumbnailSupported", CFRetain(kCFBooleanTrue));
	}
	return cap;
}

/*
 * SupportedOutputs["Metadata"] capabilities checked by BWMultiStreamCameraSourceNode (iOS 27.2.1 24B156):
 * - BWMultiStreamCameraSourceNode.m:5351 asserts metadataOutputCapabilities[semanticMaskType]
 * - BWMultiStreamCameraSourceNode.m:8677 reads LTMThumbnail.{PostLTMThumbnailSupported,MaxOutputDimensions}
 *   before setting and reading back VideoOutputConfigurations["Metadata"]["LTMThumbnailConfiguration"].
 */
static CFDictionaryRef
metadata_output_info(void)
{
	static const char *const mask_keys[] = {
		"HumanFullBodiesMask", "HumanHairMask", "HumanSkinsMask", "SkyMask",
		"FocusSegmentationMask", "LightSourceMask", "WeightSegmentMap",
	};
	CFMutableDictionaryRef m = new_dict();

	put(m, "LTMThumbnail", metadata_feature_cap(512, 512, PF_420F, true));
	put(m, "PreLTMThumbnail", metadata_feature_cap(512, 512, PF_420F, false));
	put(m, "PostColorProcessingThumbnail", metadata_feature_cap(512, 512, PF_420F, false));
	for (size_t i = 0; i < sizeof(mask_keys) / sizeof(mask_keys[0]); i++) {
		put(m, mask_keys[i], metadata_feature_cap(512, 384, PF_L008, false));
	}
	put(m, "DetectedObjectsInfo", new_dict());
	return m;
}

static int
int_at(CFDictionaryRef d, const char *key)
{
	CFStringRef k = CFStringCreateWithCString(NULL, key, kCFStringEncodingUTF8);
	double v = number_of(d != NULL ? CFDictionaryGetValue(d, k) : NULL, 0);

	CFRelease(k);
	return (int)v;
}

/* Which of the keys the resolver reads the entry has (ocf_params.has). */
static void
mark_key(const void *key, const void *value, void *context)
{
	char name[64];

	(void)value;
	if (CFGetTypeID(key) == CFStringGetTypeID() && CFStringGetCString(key, name, sizeof(name), kCFStringEncodingUTF8)) {
		*(unsigned *)context |= ocf_key_bit(name);
	}
}

/* A named stream format of the plist as CMCapture's resolver reads it (oneios_camera_formats.h). */
static void
params_of(CFDictionaryRef e, struct ocf_params *p)
{
	*p = (struct ocf_params){
		.sensor_w = int_at(e, "SensorWidth"), .sensor_h = int_at(e, "SensorHeight"), .fes = int_at(e, "FES") != 0,
		.fes_w = int_at(e, "FESWidth"), .fes_h = int_at(e, "FESHeight"), .binned = int_at(e, "Binned") != 0,
		.hdr = int_at(e, "HDR") != 0, .max_fps = int_at(e, "MaxFrameRate"), .sifr = int_at(e, "SIFREnabled") != 0,
		.sifr_bf = int_at(e, "SIFRBinningFactor"), .qbf = int_at(e, "QuadraBinningFactor"),
		.mid_sync = int_at(e, "OptimizedForMidFrameSynchronization") != 0,
		.signing = int_at(e, "SecureSigningFaceIDSupported") != 0, .unsupported = int_at(e, "Unsupported") != 0,
	};
	if (e != NULL) {
		CFDictionaryApplyFunction(e, mark_key, &p->has);
	}
}

/* The plist entry's own scalar keys (numbers, booleans, strings): a companion's and a stream format's start. */
static void
copy_scalar(const void *key, const void *value, void *context)
{
	CFTypeID t = CFGetTypeID(value);

	if (t == CFNumberGetTypeID() || t == CFBooleanGetTypeID() || t == CFStringGetTypeID()) {
		CFDictionarySetValue(context, key, value);
	}
}

/*
 * One stream format for a named format of the plist: the entry's scalar keys, then the keys CMCapture's resolver
 * compares (ocf_format_for: without FrontEndScalerOutputWidth/Height and SIFRBinningFactor no V54 format resolved,
 * phone 2026-11-23), and the keys a stream's own format carries.
 */
static CFDictionaryRef
format(CFStringRef name, CFDictionaryRef entry, double fov, struct ocf_format *k)
{
	CFMutableDictionaryRef f = new_dict(), outputs = new_dict();
	struct ocf_params p = { 0 };
	CMVideoFormatDescriptionRef fd = NULL;
	int w, h, native_w, native_h, crop_w, crop_h, post_w, post_h;

	if (entry != NULL) {
		params_of(entry, &p);
		CFDictionaryApplyFunction(entry, copy_scalar, f);
	}
	ocf_format_for(&p, k);
	w = k->sensor_w;
	h = k->sensor_h;
	native_w = k->fes_out_w > 0 ? k->fes_out_w : w;
	native_h = k->fes_out_h > 0 ? k->fes_out_h : h;
	crop_w = int_at(entry, "SensorCropWidth") > 0 ? int_at(entry, "SensorCropWidth") : w;
	crop_h = int_at(entry, "SensorCropHeight") > 0 ? int_at(entry, "SensorCropHeight") : h;
	/*
	 * The post-GDC crop: the FES crop when the format has one (2026-12-11, zm104 and zm107: every front movie -12780).
	 * _csp_videoCaptureDimensionsFromConnectionConfigurations starts the movie's capture size from the format's
	 * postGDCCropDimensions (PostGDCCropWidth/Height) and keeps its aspect; BWMultiStreamCameraSourceNode then fits the
	 * PrimaryScaler's crop and output of that shape inside the format's FES crop, never larger. The front's
	 * Video-10x16-FES-30 (FES 2496x2496, crop 1560x2496) said a square post-GDC crop (the FES output), and its 1080x1920
	 * movie got a square 1560x1560 PrimaryScaler (zm104 CropRect 468,468; zm107, with the scalers' native size the crop,
	 * 0,468 in that space), no room for the movie and its stabilisation (VIS -12780). With the crop's own size the
	 * shape is the crop's: 1560x2496. Only for a square FES output (the front's): the back's oblong one (2464x1764, crop
	 * 2464x1540) already gives its movies a 2152x1540 PrimaryScaler that works (zm107). The scalers' native size stays the
	 * FES output, the space of their CropRect (zm107's crop-sized native space is gone). CMCapture's resolver does not
	 * compare the FES crop, so the landscape Video-16x10-FES-30 and Video-FES-30 share this stream format: their
	 * source formats are turned to their own output's orientation in OneiOSCamera.c (oneios_camera_crop_orientation).
	 * Boot argument oneios-camera-postgdc=fes says the FES output's size again (the rollback).
	 */
	post_w = native_w, post_h = native_h;
	if (native_w == native_h && int_at(entry, "CropWidthForFES") > 0 && int_at(entry, "CropHeightForFES") > 0 &&
	    int_at(entry, "CropWidthForFES") <= native_w && int_at(entry, "CropHeightForFES") <= native_h &&
	    !oneios_camera_boot_arg("oneios-camera-postgdc=fes")) {
		post_w = int_at(entry, "CropWidthForFES");
		post_h = int_at(entry, "CropHeightForFES");
	}
	/*
	 * The FES crop opened to the square FES output (zm181, ocf_fes_crop_opens): CMCapture drops every device format
	 * wider or taller than the FES crop of the stream format it resolves to, and the front's square and landscape
	 * formats resolve to this portrait one (1080p30's 1920x1920, the 10-bit HDR10 one the Camera app's front video
	 * asks for, was never made). The shape stays in PostGDCCropWidth/Height (post_w x post_h, the entry's crop), from
	 * which the format wrapper gives each source format its own orientation's crop back. Only while the post-GDC crop
	 * keeps that shape (not with oneios-camera-postgdc=fes) and the wrapper turns crops (oneios-camera-crop-turn=0: the
	 * shared crops, as before).
	 */
	if (post_w != post_h &&
	    ocf_fes_crop_opens(native_w, native_h, int_at(entry, "CropWidthForFES"), int_at(entry, "CropHeightForFES")) &&
	    !oneios_camera_boot_arg("oneios-camera-crop-turn=0")) {
		put(f, "CropWidthForFES", number_i(native_w));
		put(f, "CropHeightForFES", number_i(native_h));
	}
	if (name != NULL) {
		CFDictionarySetValue(f, CFSTR("FormatName"), name);
	}
	if (CMVideoFormatDescriptionCreate(NULL, PF_420F, w, h, NULL, &fd) == 0 && fd != NULL) {
		put(f, "FormatDescription", fd);
	}
	/* what the resolver compares (kFigCaptureStreamVideoFormatKey_*, kFigSupportedFormat_*: their CMCaptureCore names) */
	put(f, "SensorWidth", number_i(w));
	put(f, "SensorHeight", number_i(h));
	if (k->fes_out_w > 0) {
		put(f, "FrontEndScalerOutputWidth", number_i(k->fes_out_w));
		put(f, "FrontEndScalerOutputHeight", number_i(k->fes_out_h));
	}
	put(f, "VideoIsBinned", CFRetain(k->binned ? kCFBooleanTrue : kCFBooleanFalse));
	if (k->hdr_mode > 0) {
		put(f, "SensorHDRMode", number_i(k->hdr_mode));
	}
	put(f, "VideoMaxFrameRate", number_i(k->max_fps));
	put(f, "SIFREnabled", CFRetain(k->sifr ? kCFBooleanTrue : kCFBooleanFalse));
	if (k->sifr_bf > 0) {
		put(f, "SIFRBinningFactor", number_i(k->sifr_bf));
	}
	if (k->qbf > 0) {
		put(f, "QuadraBinningFactor", number_i(k->qbf));
	}
	put(f, "OptimizedForMidFrameSynchronization", CFRetain(k->mid_sync ? kCFBooleanTrue : kCFBooleanFalse));
	put(f, "SensorSigningEnabled", CFRetain(k->signing ? kCFBooleanTrue : kCFBooleanFalse));
	put(f, "Experimental", CFRetain(kCFBooleanFalse));
	/* the rest of a stream format */
	put(f, "VideoMinFrameRate", number_f(2));
	put(f, "VideoBinningFactorHorizontal", number_i(k->binned ? 2 : 1));
	put(f, "VideoBinningFactorVertical", number_i(k->binned ? 2 : 1));
	put(f, "VideoFieldOfView", number_f(fov));
	put(f, "VideoMinIntegrationTime", number_i(100));
	put(f, "VideoMaxIntegrationTime", number_i(1000000 / 15));
	put(f, "VideoRawBitDepth", number_i(10));
	put(f, "SensorRawPixelFormat", number_i((int64_t)PF_SENSOR_RAW));
	put(f, "VideoMaxWidth", number_i(native_w));
	put(f, "VideoMaxHeight", number_i(native_h));
	put(f, "ISOBase", number_f(32));
	put(f, "DefaultAEMaxGain", number_f(64));
	put(f, "SensorCropWidth", number_i(crop_w));
	put(f, "SensorCropHeight", number_i(crop_h));
	put(f, "PreGDCSensorCropWidth", number_i(crop_w));
	put(f, "PreGDCSensorCropHeight", number_i(crop_h));
	put(f, "PostGDCCropWidth", number_i(post_w));
	put(f, "PostGDCCropHeight", number_i(post_h));
	put(f, "GeometricDistortionCorrectedNativeWidth", number_i(native_w));
	put(f, "GeometricDistortionCorrectedNativeHeight", number_i(native_h));
	put(outputs, "PrimaryScaler", output_info(native_w, native_h));
	put(outputs, "SecondaryScaler", output_info(native_w, native_h));
	put(outputs, "StillImage", output_info(w, h));
	/* IntermediateTap must be listed: BWMultiStreamCameraSourceNode._preferIntermediateTapOverSecondaryScalerForPreviewOutputBasedOnBandwidth
	 * queries _supportedPixelFormatsForOutputID("IntermediateTap") -> _FigCapturePixelFormatWithLeastAverageBandwidth;
	 * an absent entry returns 0 and throws NSInternalInconsistencyException "Unknown pixel format ()" (Batch 12 crash). */
	put(outputs, "IntermediateTap", output_info(native_w, native_h));
	put(outputs, "StillImageIntermediateTap", output_info(w, h));
	/* StillImageRaw must be listed: in iOS 27.2.1 (24B156), Camera.app Photo mode enables
	 * sensorRawStillImageOutputEnabled on both Back and Front streams, _updateOutputIDMappingsForOnDemandStills
	 * assigns kFigCaptureStreamVideoOutputID_StillImageRaw ("StillImageRaw"), and _updateOutputRequirements
	 * checks [[format["SupportedOutputs"] allKeys] containsObject:@"StillImageRaw"]. Without it the node
	 * returns -12780 directly to configure: (BWMultiStreamCameraSourceNode.m:1781), tearing down the graph
	 * and looping forever before stream_start() is ever called (boot12 black viewfinder, 160% CPU spin).
	 * Raw/HueMap/StillImageQuadra/FrontEndPyramidScale0/1/SecureSurfaces cover the remaining stream outputs
	 * checked in _updateOutputRequirements and _updateOutputIDMappingsForStreamingOutputs. */
	put(outputs, "StillImageRaw", raw_output_info(w, h));
	put(outputs, "Raw", raw_output_info(w, h));
	put(outputs, "StillImageQuadra", raw_output_info(w, h));
	put(outputs, "HueMap", huemap_output_info(native_w, native_h));
	put(outputs, "FrontEndPyramidScale0", output_info(native_w, native_h));
	put(outputs, "FrontEndPyramidScale1", output_info(native_w, native_h));
	put(outputs, "SecureSurfaces", output_info(native_w, native_h));
	/* Depth must be listed too: the FrontVirtualWide multi-stream node wires a Depth output through
	 * VideoOutputHandlers -> VideoOutputConfigurations. */
	put(outputs, "Depth", output_info(native_w, native_h));
	put(outputs, "Metadata", metadata_output_info());
	put(f, "SupportedOutputs", outputs);
	return f;
}

static CFComparisonResult
compare_names(const void *a, const void *b, void *context)
{
	(void)context;
	return CFStringCompare(a, b, 0);
}

/* What formats_for builds: the stream formats with their compared keys, and every name of the plist with its params. */
struct format_list {
	CFMutableArrayRef out;
	struct ocf_format *keys;
	int n, room;
	struct ocf_params *asked;
	CFMutableArrayRef asked_names;
	int n_asked, room_asked, companions;
	double fov;                     /* the stream's VideoFieldOfView: lens_fov */
};

static void
list_ask(struct format_list *l, CFStringRef name, CFDictionaryRef entry)
{
	struct ocf_format k;
	CFDictionaryRef f = format(name, entry, l->fov, &k);
	bool known = false;

	if (l->n_asked == l->room_asked) {
		l->room_asked = l->room_asked ? 2 * l->room_asked : 64;
		l->asked = realloc(l->asked, (size_t)l->room_asked * sizeof(*l->asked));
	}
	params_of(entry, &l->asked[l->n_asked++]);
	CFArrayAppendValue(l->asked_names, name);
	/* one stream format for each distinct set of compared keys: the resolver takes the first match anyway */
	for (int i = 0; i < l->n && !known; i++) {
		known = ocf_same(&l->keys[i], &k);
	}
	if (!known && !l->asked[l->n_asked - 1].unsupported) {
		if (l->n == l->room) {
			l->room = l->room ? 2 * l->room : 64;
			l->keys = realloc(l->keys, (size_t)l->room * sizeof(*l->keys));
		}
		l->keys[l->n++] = k;
		CFArrayAppendValue(l->out, f);
	}
	CFRelease(f);
}

struct companion_context {
	struct format_list *list;
	CFStringRef parent_name;
	CFDictionaryRef parent;
};

/* CMCapture's steps of a companion (ocf_companion_rule) on the parent's mutable copy, with the companion's entry. */
static void
apply_steps(const struct ocf_companion *rule, CFMutableDictionaryRef merged, CFDictionaryRef value)
{
	for (unsigned i = 0; i < sizeof(rule->steps) / sizeof(rule->steps[0]) && rule->steps[i].key != NULL; i++) {
		CFStringRef k = CFStringCreateWithCString(NULL, rule->steps[i].key, kCFStringEncodingUTF8);
		CFTypeRef v = value != NULL ? CFDictionaryGetValue(value, k) : NULL;
		CFNumberRef two;

		switch (rule->steps[i].op) {
		case OCF_TAKE_IF_THERE:
			if (v != NULL) {
				CFDictionarySetValue(merged, k, v);
			}
			break;
		case OCF_TAKE:
			if (v != NULL) {
				CFDictionarySetValue(merged, k, v);
			} else {
				CFDictionaryRemoveValue(merged, k);
			}
			break;
		case OCF_SET_TRUE:
		case OCF_SET_FALSE:
			CFDictionarySetValue(merged, k, rule->steps[i].op == OCF_SET_TRUE ? kCFBooleanTrue : kCFBooleanFalse);
			break;
		case OCF_REMOVE:
			CFDictionaryRemoveValue(merged, k);
			break;
		case OCF_SET_TWO:
			two = number_i(2);
			CFDictionarySetValue(merged, k, two);
			CFRelease(two);
			break;
		}
		CFRelease(k);
	}
}

/*
 * A companion's named format, made as CMCapture 24A446 makes it (ocf_companion_rule: phone 2026-11-23, "failed to resolve
 * format 'Photo[FESCompanionFormat]'" and the two MidFrameSynchronization ones, when the plug-in only laid the companion's
 * keys over its parent's: an FES companion names no FES and a mid-frame one no OptimizedForMidFrameSynchronization, CMCapture
 * sets both). A companion CMCapture does not resolve (UltraHighResCompanionFormat) keeps the old way: its keys over the
 * parent's, named without the "s".
 */
static void
companion(CFStringRef key, CFDictionaryRef value, struct companion_context *c)
{
	CFMutableDictionaryRef merged;
	CFStringRef name;
	const struct ocf_companion *rule;
	char text[96] = "";

	CFStringGetCString(key, text, sizeof(text), kCFStringEncodingUTF8);
	rule = ocf_companion_rule(text);
	if (rule != NULL && rule->skip_unsupported && value != NULL && number_of(CFDictionaryGetValue(value, CFSTR("Unsupported")), 0) != 0) {
		return;
	}
	merged = new_dict();
	CFDictionaryApplyFunction(c->parent, copy_scalar, merged);
	CFDictionaryRemoveValue(merged, CFSTR("Unsupported"));
	if (rule != NULL) {
		apply_steps(rule, merged, value);
		name = CFStringCreateWithFormat(NULL, NULL, CFSTR("%@%s"), c->parent_name, rule->suffix);
	} else {
		if (text[0] != '\0' && text[strlen(text) - 1] == 's') {
			text[strlen(text) - 1] = '\0';
		}
		if (value != NULL) {
			CFDictionaryApplyFunction(value, copy_scalar, merged);
		}
		name = CFStringCreateWithFormat(NULL, NULL, CFSTR("%@[%s]"), c->parent_name, text);
	}
	list_ask(c->list, name, merged);
	c->list->companions++;
	CFRelease(name);
	CFRelease(merged);
}

static void
companions_of(const void *key, const void *value, void *context)
{
	struct companion_context *c = context;
	const struct ocf_companion *rule;
	char text[96] = "";

	if (CFGetTypeID(key) != CFStringGetTypeID() || CFStringFind(key, CFSTR("CompanionFormat"), 0).location == kCFNotFound) {
		return;
	}
	if (CFGetTypeID(value) == CFBooleanGetTypeID()) {
		/* HasSensorHDRCompanionFormat: a flag of the parent, the companion is the parent with HDR */
		CFStringGetCString(key, text, sizeof(text), kCFStringEncodingUTF8);
		rule = ocf_companion_rule(text);
		if (rule != NULL && rule->flag && CFBooleanGetValue(value)) {
			companion(key, NULL, c);
		}
	} else if (CFGetTypeID(value) == CFDictionaryGetTypeID()) {
		companion(key, value, c);
	} else if (CFGetTypeID(value) == CFArrayGetTypeID()) {
		for (CFIndex i = 0; i < CFArrayGetCount(value); i++) {
			CFDictionaryRef one = CFArrayGetValueAtIndex(value, i);

			if (CFGetTypeID(one) == CFDictionaryGetTypeID()) {
				companion(key, one, c);
			}
		}
	}
}

/*
 * The stream's formats: one for each distinct named format of the plist's stream formats of the devices on this camera's
 * port (camera.devices, with their device info bases) and of their companions (so that every AVCaptureDevice format of the
 * plist resolves to one), the named ones in name order first; without the plist, 1920x1080 at 30. Then CMCapture's own
 * rule is run over them for every name (a lasting check, one line per camera): "all resolve", or the names that do not.
 */
static CFArrayRef
sorted_names(CFDictionaryRef list)
{
	CFIndex n = CFDictionaryGetCount(list);
	const void **keys = calloc((size_t)n + 1, sizeof(void *));
	CFMutableArrayRef names = CFArrayCreateMutable(NULL, n, &kCFTypeArrayCallBacks);

	CFDictionaryGetKeysAndValues(list, keys, NULL);
	for (CFIndex i = 0; i < n; i++) {
		CFArrayAppendValue(names, keys[i]);
	}
	CFArraySortValues(names, CFRangeMake(0, n), compare_names, NULL);
	free(keys);
	return names;
}

static double lens_of_wide(enum lens lens);

/*
 * The stream's VideoFieldOfView (2026-12-12, zm188): every stream format said the wide's 78 degrees, so the back
 * ultra-wide's and the telephoto's AVCaptureDeviceFormat.videoFieldOfView did too (-[AVCaptureDeviceFormat
 * videoFieldOfView] is FigCaptureSourceVideoFormat's fieldOfView, the stream format's kFigSupportedFormat_VideoFieldOfView
 * with its crop: AVFCapture and CMCapture 24B156). An app that sizes its lens choice or its effects by the field of
 * view (Instagram's Story camera opened the Back Triple Camera at 1280x720 in zm188) saw an ultra-wide no wider than the
 * wide. Each back lens now says its own field: the wide's 78 over its focal length against the wide's (lens_of_wide, the
 * plist's base zooms), the ultra-wide about 110, the telephoto about 21 (ocf_lens_fov_deg). The wide, the front and the
 * virtual devices (which resolve against the Back Camera stream) keep 78. Boot argument oneios-camera-lens-fov=0: 78
 * for every stream, as before.
 */
static double
lens_fov(const struct camera *c)
{
	if (c->front || c->lens == LENS_NONE || c->lens == LENS_WIDE || oneios_camera_boot_arg("oneios-camera-lens-fov=0")) {
		return OCF_WIDE_FOV_DEG;
	}
	return ocf_lens_fov_deg(OCF_WIDE_FOV_DEG, lens_of_wide(c->lens));
}

static CFArrayRef
formats_for(const struct camera *c)
{
	struct format_list l = { .out = CFArrayCreateMutable(NULL, 0, &kCFTypeArrayCallBacks),
		.asked_names = CFArrayCreateMutable(NULL, 0, &kCFTypeArrayCallBacks), .fov = lens_fov(c) };
	CFDictionaryRef lists[4] = { NULL };
	int named = 0, resolved = 0, n_lists = 0;
	char missing[200] = "", from[200] = "";

	/* every device of the plist on this stream's port, each with its device info base's formats */
	for (unsigned k = 0; k < sizeof(c->devices) / sizeof(c->devices[0]) && c->devices[k] != NULL; k++) {
		if ((lists[n_lists] = device_stream_formats(c->devices[k])) != NULL) {
			n_lists++;
			strlcat(from, from[0] ? ", " : "", sizeof(from));
			strlcat(from, c->devices[k], sizeof(from));
		}
	}
	if (n_lists == 0) {
		char name[80] = "";

		if ((lists[0] = first_stream_formats(c, name, sizeof(name))) != NULL) {
			n_lists = 1;
			strlcpy(from, name, sizeof(from));
		}
	}
	/* the named formats first (each device's in name order), then the companions */
	for (int pass = 0; pass < 2; pass++) {
		for (int k = 0; k < n_lists; k++) {
			CFArrayRef names = sorted_names(lists[k]);

			for (CFIndex i = 0; i < CFArrayGetCount(names); i++) {
				CFStringRef name = CFArrayGetValueAtIndex(names, i);
				CFDictionaryRef entry = CFDictionaryGetValue(lists[k], name);
				struct companion_context cc = { &l, name, entry };

				if (CFGetTypeID(entry) != CFDictionaryGetTypeID()) {
					continue;
				}
				if (pass == 0) {
					list_ask(&l, name, entry);
					named++;
				} else {
					CFDictionaryApplyFunction(entry, companions_of, &cc);
				}
			}
			CFRelease(names);
		}
	}
	for (int k = 0; k < n_lists; k++) {
		CFRelease(lists[k]);
	}
	if (CFArrayGetCount(l.out) == 0) {
		struct ocf_format k;
		CFDictionaryRef f = format(NULL, NULL, l.fov, &k);

		CFArrayAppendValue(l.out, f);
		CFRelease(f);
	}
	for (int i = 0; i < l.n_asked; i++) {
		if (l.asked[i].unsupported || ocf_resolve(&l.asked[i], l.keys, l.n) >= 0) {
			resolved++;
		} else if (strlen(missing) < sizeof(missing) - 40) {
			char text[80] = "";

			CFStringGetCString(CFArrayGetValueAtIndex(l.asked_names, i), text, sizeof(text), kCFStringEncodingUTF8);
			strlcat(missing, missing[0] ? ", " : ": ", sizeof(missing));
			strlcat(missing, text, sizeof(missing));
		}
	}
	oneios_camera_say("stream %s: %d stream formats for %d named formats and %d companions of the plist's %s; %d of %d resolve by "
	    "CMCapture's rule%s%s; field of view %.1f degrees", c->name, (int)CFArrayGetCount(l.out), named, l.companions,
	    from[0] ? from : "(no device)", resolved, l.n_asked, resolved == l.n_asked ? " (all)" : ", these do not", missing, l.fov);
	free(l.keys);
	free(l.asked);
	CFRelease(l.asked_names);
	return l.out;
}

/* ---- the stream ---- */
typedef void (^pixel_buffer_handler)(CVPixelBufferRef, CMTime);

struct output {
	const char *name;
	CFDictionaryRef config;         /* from VideoOutputConfigurations */
	bool enabled;
	void *handler;                  /* a block ^(CVPixelBufferRef, CMTime) */
	uint64_t delivered, refused, busy_skipped;
	bool said_pool, said_format;
	uint32_t said_window[4];       /* the last window said (x, y, w, h) */
	bool said_no_crop, said_region;   /* said_region: the output filled at its configured size (output_region_on) */
	/* the configured size (Width x Height) of the last configuration that had one (zm183: the graph sets each output's
	 * configuration twice, the second with its BufferPool and no size, which replaced the first) */
	int cfg_w, cfg_h;
	uint64_t said_window_ns;	/* when the window was last said (a pinch changes it every frame: at most once a second) */
	char said_config[160];          /* the last "config:" line's text (config_line): said again only when it changes */
	CVPixelBufferPoolRef own_pool;     /* ours, for an output whose configuration names no pool (output_buffer) */
	int own_w, own_h;                  /* its size and pixel format */
	uint32_t own_pf;
	bool own_still;                    /* sized by still_size: made again when CMCapture's still size changes */
	struct ocp_held held;
	uint32_t seen_surfaces[64];      /* IOSurface IDs this output filled lately: one not among them is a new buffer */
	unsigned seen_next;
	CVPixelBufferPoolRef reserve;      /* the Live Photo reserve beside the graph's pool (live_reserve_run), or NULL */
	unsigned reserve_gen;              /* let_go's count: a reserve made for an older one is not kept */
	bool reserve_asked;                /* asked of the maker queue since the last let_go */
	bool reserve_waited;               /* its ask waited for a lens switch's end (said once since the last let_go) */
	bool copies_asked;                 /* the JPEG lanes' copies asked at the photo graph's start (since the last let_go) */
	uint64_t reserve_jpeg;             /* oneios_camera_jpeg_total() at the last let_go (ocf_jpeg_since) */
	bool warm_asked;                   /* PrimaryScaler: its pool warmed ahead, or looked at, since the last let_go */
	CFTypeRef share_graph;             /* PrimaryScaler: the graph pool whose shape is below (compared only; lens_share) */
	uint32_t share_w, share_h, share_pf;
	unsigned share_bound;
	bool from_share;                   /* its last buffer came from the group's one preview pool (lens_share) */
	bool from_reserve;                 /* its last buffer came from a Live Photo reserve (output_buffer) */
	/* StillImage only: the photograph's pool made before the shutter (still_early_run), which own_pool takes */
	CVPixelBufferPoolRef early;
	int early_w, early_h;
	uint32_t early_pf;
	unsigned early_made;               /* its buffers made, wired and touched so far */
	unsigned early_gen;                /* still_early_let_go's count: a pool made for an older one is not kept */
	bool early_asked;                  /* asked of the utility queue since the last let go */
	bool early_busy;                   /* a job of still_early_run on it (the first or a top-up) */
};

struct stream {
	const struct camera *camera;
	CFStringRef port;
	double said_place;              /* lens_place: the placement last said, and when */
	uint64_t said_place_ns;
	CFArrayRef formats;
	CFDictionaryRef supported, colour_info;
	CFMutableDictionaryRef extra_configs;   /* VideoOutputConfigurations for non-video outputs (e.g. Metadata) */
	CFMutableDictionaryRef extra_enabled;   /* VideoOutputsEnabled for non-video outputs */
	CFMutableDictionaryRef extra_handlers;  /* Handler dicts of passive outputs (StillImageRaw, Raw, Depth, Metadata, ...) */
	CFTypeRef raw_pool;                     /* SensorRawOutputBufferPool */
	CFTypeRef raw_pools;                    /* SensorRawOutputBufferPools (array or dict) */
	CFTypeRef raw_retained_counts;          /* SensorRawOutputRetainedBufferCounts (array or dict) */
	int raw_retained_count;                 /* SensorRawOutputRetainedBufferCount */
	double raw_pool_max_fps;                /* MaximumFrameRateForSensorRawOutputBufferPoolRequirements */
	int64_t scene_classifier_version;       /* SceneClassifierVersion as CMCapture set it (0: not set) */
	CFTypeRef secondary_config;             /* SynchronizedStreamsSecondaryStreamConfiguration as CMCapture set it */
	_Atomic unsigned secondary_every;      /* a secondary lens gets one frame in this many (1: every frame; the hub) */
	_Atomic bool streaming_off;            /* a secondary lens whose StreamingOutputsEnabled is 0: its outputs get no frames (the hub) */
	bool primary_decoupled;                 /* DecouplePrimaryScalerFromStreaming as CMCapture set it */
	int sensor_id;                  /* ModuleInfo sensorID (CameraSetup.plist DefaultSensorIDs) */
	int format_index;
	double min_fps, max_fps, zoom;
	double torch_level, torch_beam_width;
	bool low_current_torch, high_current_torch;
	int flash_mode;
	/* the frames of the photographs asked, in order (StillImageCaptureNow, ocf_still_plan; README "The photograph's
	 * bracket"): still_q for the StillImage output (stills_wanted of them from still_head), stream_q for the streaming
	 * outputs (DeliverOnStreamingOutputs: the pre-bracket frame); tag_now: the frame being given (deliver_locked) */
	unsigned stills_wanted, still_head, stream_head, stream_n;
	/* the still lane's stills handed to the still queue for this stream and not given yet (still_run): the next still
	 * asked is for the slot after them (ocf_still_lane_next; hub and still queue, s->lock) */
	unsigned lane_inflight;
	struct ocf_still_frame still_q[OCF_STILL_FRAMES_MAX], stream_q[OCF_STILL_FRAMES_MAX];
	const struct ocf_still_frame *tag_now;
	/* the photograph's tone (README "The photograph's tone"): the LTM gain of the still being given (tone_gain_now, 1 but
	 * for the EV- frame), from the mean Y of this photograph's last EV0 still (ev0_mean_y; s->lock) */
	double tone_gain_now;
	unsigned ev0_mean_y;
	/* the EV- frame's level (ocf_evm_level, camera-lens50): the luma gain the still being given is scaled with, 1 but for
	 * an EV- frame (s->lock) */
	double evm_level_now;
	/* Smart HDR's EV- frame (README "The photograph's EV- frame"): asked of the host when its slot is the head of
	 * still_q (evm_asked), the frames waited since for one exposed at its bias (evm_wait), the host could not
	 * (evm_failed: the slot takes the next frame) */
	bool evm_asked, evm_failed;
	unsigned evm_wait;
	struct output out[OUTPUTS];
	pthread_mutex_t lock;
	_Atomic bool running, graph_running;   /* a member of the hub; the graph started it */
	/* given back while streaming (device_relinquish_streams): the hub keeps the camera open for the next graph (it
	 * stops after GIVE_BACK_GRACE_NS unless the stream is asked for again); give_back_gen cancels a pending stop;
	 * rearm: asked for again, frames go to the outputs again once the new graph has set them: VideoOutputsEnabled (the
	 * last of the three a graph sets), or both VideoOutputHandlers and VideoOutputConfigurations (rearm_seen: 1, 2)
	 * (lifecycle_lock)
	 * resume: given back while it streams, then taken off the hub by another camera's Start (a flip to the front and
	 * back, zm179): BWFigCaptureStream was never told it stopped, so the next graph's source node calls no Start on it;
	 * the camera is opened again once that graph sets its outputs (stream_rearm_after_give_back) (lifecycle_lock) */
	bool given_back, rearm, resume;
	unsigned give_back_gen, rearm_seen;
	uint64_t frames;
	uint64_t dark_given;                    /* black frames given while a dark stream (give_dark; the hub) */
	_Atomic bool second;                    /* a stream of the second camera (second[]): not the hub's to ask for */
	uint64_t last_pts_units;
	CFDictionaryRef md_base;               /* the frame metadata that only the format changes (frame_metadata_base) */
	int md_format;                          /* the format_index md_base was made for */
	/* the frame's ExposureTime and rolling-shutter skews (frame_metadata, ocf_motion_times): made again only when a
	 * value changes; md_motion_said: the "motion metadata" line was said since the graph started the stream or the
	 * format changed */
	CFNumberRef md_exposure, md_skew, md_agc, md_bv, md_iso;
	double md_exposure_s;
	int32_t md_skew_us;
	unsigned md_agc_value;
	float md_bv_value;                      /* BrightnessValue (frame_exif_put) */
	unsigned md_iso_value;                  /* ISOSpeedRating */
	bool md_motion_said;
	uint32_t md_black_said[4];              /* the pixel formats whose BlackLevel line was said (deliver_locked) */
	/*
	 * The frame's capture result from the host (2026-12-11, frame_states_put): Fnumber and FocalLength made again only
	 * on a change; md_meta_states (ocf_exposure_states) and md_meta_said_ns: the "the host's exposure" line, said at the
	 * stream's first frame with a capture result and again when a state changes (at most once a second).
	 */
	CFNumberRef md_fnumber, md_focal;
	uint32_t md_fnumber_milli, md_focal_um;
	uint32_t md_meta_states;
	uint64_t md_meta_said_ns;
	bool md_meta_said;
};

/*
 * Serializes stream start/stop across all FigCaptureDevice instances (the kernel allows one open client at a time).
 *
 * One reader thread (the hub) holds the kernel's camera and gives each frame to the streams that run on it (members):
 * the front camera alone, or any of the back lenses together (they are fed by the same camera of the phone, role
 * ONEIOS_CAMERA_WIDE; README "The back lenses"). A stream that starts on the hub's camera joins it without a new open
 * (no gap for the lens in use when iOS starts or stops another lens), one on another camera stops the hub first.
 * members_lock guards the member list; the hub holds it while it gives a frame, so a stream that leaves is never given
 * one after its stop returns.
 */
static pthread_mutex_t lifecycle_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t members_lock = PTHREAD_MUTEX_INITIALIZER;
static CMBaseObjRef members[MAX_STREAMS];
static unsigned n_members;
static uint32_t hub_role;               /* the kernel's camera the hub reads (lifecycle_lock) */
static pthread_t hub_thread;
static bool hub_started;                /* lifecycle_lock */
static _Atomic bool hub_running;
/*
 * A multi-camera session's streams of the camera the phone does not run (README "A multi-camera session", tg1
 * 2026-12-12: Telegram's video message, an AVCaptureMultiCamSession of the back and the front): no members, the hub
 * gives each black frames at the running camera's frame times (give_dark), so the session's configuration becomes
 * live. Listed under lifecycle_lock and members_lock both; the hub reads the list under members_lock.
 */
static CMBaseObjRef dark[MAX_STREAMS];
static unsigned n_dark;
/*
 * Two cameras at once (README "Two cameras at once", 2026-12-12): the streams of the second camera, the front beside
 * the hub's back camera, where the host runs one (second_on). Not members: the hub gives each the second camera's
 * frames as it reads them (second_give). Listed under lifecycle_lock and members_lock both, as dark[]. second_ask_*:
 * what the hub asks of the kernel before its next read (role 0: stop it). second_asked_ns, second_last_ns: when the
 * hub asked and when its last frame came (ocf_second_late). second_dead (lifecycle_lock): it failed in this session:
 * one camera and dark streams, as before, until every stream stopped.
 */
static CMBaseObjRef second[MAX_STREAMS];
static unsigned n_second;
static bool second_dead;
static _Atomic uint32_t second_ask_role, second_ask_w, second_ask_h, second_ask_fps;
static _Atomic bool second_ask_dirty, second_failing;
static _Atomic uint64_t second_asked_ns, second_last_ns;
/* Cross-stream rear torch state and fallback queue when an active worker owns a non-IOKit/legacy kernel client. */
static _Atomic uint32_t global_torch_milli;
static _Atomic uint32_t pending_torch_role;
static _Atomic uint32_t pending_torch_milli;
static _Atomic bool pending_torch_dirty;
static double crop_zoom(const struct stream *s);
static double stream_lens_zoom(const struct stream *s);
static void stream_zoom_say(const struct stream *s);
static void lens_zoom_send(const struct stream *s, double zoom, const char *why);
static double zoom_place_for(uint64_t sequence, double *master_of_wide);
static double lens_place(struct stream *s, const struct oneios_camera_frame *f, const uint8_t *picture);
static bool cut_align_on(void);
static bool cut_align_master(const struct stream *s);
static void cut_align_now(double *dx, double *dy, double *scale);
static bool cut_dissolve_on(void);
static void cut_dissolve_frame(uint8_t *y, size_t ys, uint8_t *cbcr, size_t cs, unsigned unit, uint32_t width, uint32_t height,
    const uint32_t rect[4], const double win[4],
    double zoom);
static bool cut_align_frame(const uint8_t *y, size_t stride, unsigned unit, uint32_t width, uint32_t height, double zoom,
    double *again);
static bool lens_hold_on(void);
static bool lens_blend_on(void);
static double lens_hold_k(struct stream *s, const struct oneios_camera_frame *f, double k, int64_t pts_ns);
static int64_t pts_ns_of(uint64_t pts_units);
static void ios_drop_note(int64_t pts_ns);
static void lens_trace_begin(uint64_t at_ns);
static void lens_trace_say(uint32_t role, const char *to);
static bool lens_tone(struct stream *s, const struct oneios_camera_frame *f, const uint8_t *picture, double k, struct ocf_tone *tone);
static void fill_outside(uint8_t *base, size_t stride, uint32_t row_bytes, uint32_t rows, uint32_t x0, uint32_t x1, uint32_t y0,
    uint32_t y1, const uint8_t *pattern, unsigned unit);
static void placed_rect(uint32_t width, uint32_t height, double k, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h);
static void hub_follow(CMBaseObjRef o);
static void stream_rearm_after_give_back(CMBaseObjRef o, CFStringRef key);
static CMBaseObjRef _Atomic lens_master;        /* the stream a group made its SynchronizationMaster (compared only) */
static double lens_base(enum lens lens);

static struct stream *
stream_of(CMBaseObjRef o)
{
	return derived_storage(o);
}

/* The supported-but-passive outputs: advertised in SupportedOutputs and configured/enabled/handled by the graph,
 * but no frames of ours are delivered on them (nothing reads their pools). Depth is what the FrontVirtualWide node's
 * graph build needs to see configured; a depth map synthesized from one stream's picture would be wrong for the fused
 * output, so the handler is kept and called when (if) real disparity arrives — today it never does, mirroring how
 * Metadata outputs behave. */
static bool
passive_output(CFTypeRef name)
{
	return key_is(name, "Metadata") || key_is(name, "Depth") || key_is(name, "StillImageIntermediateTap") ||
	    key_is(name, "StillImageRaw") || key_is(name, "Raw") || key_is(name, "StillImageQuadra") ||
	    key_is(name, "HueMap") || key_is(name, "FrontEndPyramidScale0") ||
	    key_is(name, "FrontEndPyramidScale1") || key_is(name, "SecureSurfaces");
}

static void
active_format_dims(const struct stream *s, int *out_w, int *out_h)
{
	int w = 0, h = 0;

	if (s->formats != NULL && CFArrayGetCount(s->formats) > 0) {
		CFIndex idx = (s->format_index >= 0 && s->format_index < CFArrayGetCount(s->formats)) ? s->format_index : 0;
		const void *v = CFArrayGetValueAtIndex(s->formats, idx);

		if (v != NULL && CFGetTypeID(v) == CFDictionaryGetTypeID()) {
			w = int_at((CFDictionaryRef)v, "SensorWidth");
			h = int_at((CFDictionaryRef)v, "SensorHeight");
		}
	}
	if (w <= 0 || h <= 0 || w > 16384 || h > 16384) {
		w = 1920;
		h = 1080;
	}
	*out_w = w;
	*out_h = h;
}

/*
 * SensorRawOutputBufferPoolRequirements dictionary validated by -[BWFigVideoCaptureDevice sensorRawPixelFormat]
 * (iOS 27.2.1 24B156 CMCapture 0x1b0651ba4..0x1b0651ce4): requires all 6 CoreVideo keys
 * (MinimumBufferCount, Width, Height, BytesPerRowAlignment, PlaneAlignment, PixelFormatType).
 */
static CFDictionaryRef
raw_pool_requirements(const struct stream *s)
{
	CFMutableDictionaryRef d = new_dict();
	CFMutableDictionaryRef io = new_dict();
	CFNumberRef n;
	int w, h;

	active_format_dims(s, &w, &h);
	n = number_i(3);
	CFDictionarySetValue(d, kCVPixelBufferPoolMinimumBufferCountKey, n);
	CFRelease(n);
	n = number_i(w);
	CFDictionarySetValue(d, kCVPixelBufferWidthKey, n);
	CFRelease(n);
	n = number_i(h);
	CFDictionarySetValue(d, kCVPixelBufferHeightKey, n);
	CFRelease(n);
	n = number_i(64);
	CFDictionarySetValue(d, kCVPixelBufferBytesPerRowAlignmentKey, n);
	CFRelease(n);
	n = number_i(64);
	CFDictionarySetValue(d, kCVPixelBufferPlaneAlignmentKey, n);
	CFRelease(n);
	n = number_i((int64_t)PF_SENSOR_RAW);
	CFDictionarySetValue(d, kCVPixelBufferPixelFormatTypeKey, n);
	CFRelease(n);
	CFDictionarySetValue(d, kCVPixelBufferIOSurfacePropertiesKey, io);
	CFRelease(io);
	return d;
}

static int
output_index(CFTypeRef name)
{
	for (int i = 0; i < OUTPUTS; i++) {
		if (key_is(name, output_names[i])) {
			return i;
		}
	}
	return -1;
}

/*
 * The text of an output's "config:" line (s->lock held): the Width, Height, PixelFormat and CropRect CMCapture set in
 * its VideoOutputConfigurations entry, with the stream's format index and that format's sensor, front-end scaler and
 * FES crop sizes. A lasting line (2026-12-11, zm99): the front movie's VIS failed (-12780) on a 1560x1560 PrimaryScaler
 * with no CropRect for a 1080x1920 movie, and the one dump of a configuration (say_once) never showed the front video's.
 * Said by the caller when the text changes, so once per graph and output.
 */
static void
config_line(const struct stream *s, const struct output *out, char *text, size_t room)
{
	CFDictionaryRef c = out->config;
	CFTypeRef crop = c != NULL ? CFDictionaryGetValue(c, CFSTR("CropRect")) : NULL;
	CFDictionaryRef f = s->formats != NULL && s->format_index >= 0 && s->format_index < CFArrayGetCount(s->formats) ?
	    CFArrayGetValueAtIndex(s->formats, s->format_index) : NULL;
	uint32_t pf = (uint32_t)int_at(c, "PixelFormat");
	char fcc[5] = "-";
	int cx = 0, cy = 0, cw = 0, ch = 0;

	if (pf != 0) {
		fcc[0] = (char)(pf >> 24), fcc[1] = (char)(pf >> 16), fcc[2] = (char)(pf >> 8), fcc[3] = (char)pf, fcc[4] = 0;
	}
	if (crop != NULL && CFGetTypeID(crop) == CFDictionaryGetTypeID()) {
		CFDictionaryRef r = crop;

		cx = int_at(r, "X"), cy = int_at(r, "Y"), cw = int_at(r, "Width"), ch = int_at(r, "Height");
	}
	snprintf(text, room, "%dx%d '%s', CropRect %s%d,%d %dx%d; format %d (sensor %dx%d, FES %dx%d, FES crop %dx%d)",
	    int_at(c, "Width"), int_at(c, "Height"), fcc, crop != NULL ? "" : "none ", cx, cy, cw, ch, s->format_index,
	    int_at(f, "SensorWidth"), int_at(f, "SensorHeight"), int_at(f, "FrontEndScalerOutputWidth"),
	    int_at(f, "FrontEndScalerOutputHeight"), int_at(f, "CropWidthForFES"), int_at(f, "CropHeightForFES"));
}

static void *
pb_pool_create(void *ctx)
{
	CVPixelBufferRef pb = NULL;

	return ctx != NULL && CVPixelBufferPoolCreatePixelBuffer(NULL, (CVPixelBufferPoolRef)ctx, &pb) == kCVReturnSuccess ? pb : NULL;
}

static bool
pb_is_in_use(void *ctx, void *buf)
{
	IOSurfaceRef surf;

	(void)ctx;
	if (buf == NULL) {
		return false;
	}
	surf = CVPixelBufferGetIOSurface((CVPixelBufferRef)buf);
	/* The pool slot's own CVPixelBufferRef holds IOSurface use count 1; only > 1 means another consumer holds it. */
	return surf != NULL && IOSurfaceGetUseCount(surf) > 1;
}

static void
pb_release(void *ctx, void *buf)
{
	(void)ctx;
	if (buf != NULL) {
		CVPixelBufferRelease((CVPixelBufferRef)buf);
	}
}

static const struct ocp_ops pb_ops = {
	.create = pb_pool_create,
	.is_in_use = pb_is_in_use,
	.release = pb_release,
};

/*
 * The graph's pools bounded (2026-12-10, zm52): CMCapture gives a streaming output a pool of MaximumBufferAge 0 and
 * MinimumBufferCount 6 (2304x1650 '420f', 5.5 MiB a buffer), and CoreVideo makes a new buffer whenever none has come
 * back, so a graph that fell behind (the preview 21 s late) grew the pool by every frame it held: the hub filled 52,
 * 93, 29 "new graph buffers" a 10 s, each a fresh IOSurface whose pages fault on their first write (3101 faults a
 * frame), which the Metal runtime converted into a texture image of its own (14.5 MiB each: 64 such surfaces), and,
 * MaximumBufferAge 0, none went back: the guest's free memory fell to 22 MiB (wired 4300 MiB: the IOSurfaces 906, the
 * GPU 2308) and jetsam killed the camera. An ISP fills a fixed ring of buffers; the hub now does too: a streaming
 * output's buffer is made with kCVPixelBufferPoolAllocationThresholdKey at ocp_pool_bound(MinimumBufferCount), so a
 * pool at its bound answers kCVReturnWouldExceedAllocationThreshold, ocp_acquire gives a held buffer back to it, and
 * when none is idle the frame is dropped (the output's "no idle buffer to spare" line) rather than a buffer made: the
 * graph's lag stays a few frames, its memory fixed. The hub's line counts the buffers not made. Boot argument
 * oneios-camera-pool-bound=0: the pools grow as before. Stills are not bounded (a photograph's bracket is filled once).
 */
static _Atomic uint64_t hub_pool_full;  /* buffers not made: their pool at its bound */
static _Atomic uint64_t hub_no_buffer;  /* frames a streaming output dropped: its bounded pool had no idle buffer */
static _Atomic uint64_t hub_no_buffer_total;   /* the same, never cleared (a lens switch's count: ocf_switch) */
/* the streaming output that last dropped a frame for want of a buffer, its pool and bound (the hub only: a lens switch's line) */
static char hub_dry[96];
#define POOL_BOUND_AUX 64

static bool
pool_bound_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-pool-bound=0");
		oneios_camera_say(on ? "hub: a streaming output's pool makes at most its MinimumBufferCount and %u held buffers "
		                       "(oneios-camera-pool-bound=0 lets it grow)" :
		                       "oneios-camera-pool-bound=0: the graph's pools grow while the graph holds their buffers (as before; "
		                       "%u held)", OCP_HELD);
	}
	return on != 0;
}

/* The auxiliary attributes of a buffer of a pool bounded at `bound` (made once a bound, kept for the process). */
static CFDictionaryRef
pool_bound_aux(unsigned bound)
{
	static _Atomic(CFDictionaryRef) made[POOL_BOUND_AUX];
	CFDictionaryRef aux, was = NULL;
	CFNumberRef n;
	int v = (int)bound;

	if (bound == 0 || bound >= POOL_BOUND_AUX) {
		return NULL;
	}
	aux = atomic_load(&made[bound]);
	if (aux != NULL) {
		return aux;
	}
	n = CFNumberCreate(NULL, kCFNumberIntType, &v);
	if (n == NULL) {
		return NULL;
	}
	aux = CFDictionaryCreate(NULL, (const void **)&kCVPixelBufferPoolAllocationThresholdKey, (const void **)&n, 1,
	    &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
	CFRelease(n);
	if (aux != NULL && !atomic_compare_exchange_strong(&made[bound], &was, aux)) {
		CFRelease(aux);
		aux = was;
	}
	return aux;
}

/* The bound of a graph's pool (ocp_pool_bound of its MinimumBufferCount), 0 for none. */
static unsigned
pool_bound_of(CVPixelBufferPoolRef pool)
{
	CFDictionaryRef attrs = CVPixelBufferPoolGetAttributes(pool);
	CFTypeRef count = attrs != NULL ? CFDictionaryGetValue(attrs, kCVPixelBufferPoolMinimumBufferCountKey) : NULL;
	int minimum = 0;

	if (count == NULL || CFGetTypeID(count) != CFNumberGetTypeID() || !CFNumberGetValue(count, kCFNumberIntType, &minimum) ||
	    minimum < 0) {
		return 0;
	}
	return ocp_pool_bound((unsigned)minimum);
}

static unsigned lens_share_bound_of(CVPixelBufferPoolRef pool);

static void *
pb_pool_create_bounded(void *ctx)
{
	CVPixelBufferPoolRef pool = ctx;
	CVPixelBufferRef pb = NULL;
	CFDictionaryRef aux;
	unsigned shared_bound;
	CVReturn rc;

	if (pool == NULL) {
		return NULL;
	}
	shared_bound = lens_share_bound_of(pool);       /* the group's one preview pool: its pools' bounds summed */
	aux = pool_bound_aux(shared_bound != 0 ? shared_bound : pool_bound_of(pool));
	if (aux == NULL) {
		return pb_pool_create(ctx);
	}
	rc = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(NULL, pool, aux, &pb);
	if (rc == kCVReturnWouldExceedAllocationThreshold) {
		atomic_fetch_add(&hub_pool_full, 1);
	}
	return rc == kCVReturnSuccess ? pb : NULL;
}

static const struct ocp_ops pb_ops_bounded = {
	.create = pb_pool_create_bounded,
	.is_in_use = pb_is_in_use,
	.release = pb_release,
};

/* A buffer of POOL (a CVPixelBufferPoolRef), bounded as a streaming output's (OneiOSCamera.h; the Mac's host test). */
void *
oneios_camera_pool_buffer(const void *pool, bool bounded)
{
	return bounded ? pb_pool_create_bounded((void *)pool) : pb_pool_create((void *)pool);
}

/*
 * The Live Photo reserve (2026-12-11, zm88; oneios_camera_pool.h OCP_LIVE_RESERVE). zm88's Live Photo movie had 37
 * frames over 1.61 s and the staging node's valve said `Average FPS 2.71`; the hub dropped 30-46 preview frames every
 * 10 s for want of a buffer before and after the photograph (369 in its 10 s) with the PrimaryScaler pool at its bound
 * of 9. The staging node does not keep the preview's buffers: with intermediate JPEG compression on
 * (-[BWIrisStagingNode _updateRetainedBufferCount], 24B156) its input asks 0 retained and 0 delayed buffers and the
 * 1.5 s ring is kept as JPEG surfaces (_intermediateJPEGSurfaceLocalRetainedBufferCount); its "queues contain V ..." are
 * JPEGs. But it compresses each frame inside -renderSampleBuffer:forInput:, in software here, while the preview's GPU
 * path holds the same buffer: CMCapture's count of 6 is an iPhone's, whose JPEG hardware gives the buffer back within
 * a frame. And the wide and ultra-wide streams fill one pool: zm88 made no BackSuperWide PrimaryScaler pool (only
 * 'Back_' and 'BackTelephoto_PrimaryScaler_BufferPool'), both streams were given all 1949 frames (1479 and 1421
 * pictures given), yet the hub's wired graph buffers stayed at 9 (49 MiB): two buffers of the pool a camera frame, the
 * ultra-wide's riding the wide's frame as its synchronized slave frame through the preview and the staging node. So
 * once the staging node has made its first JPEG (oneios_camera_jpeg_total), each PrimaryScaler output given frames gets a
 * reserve: a pool of its own of OCP_LIVE_RESERVE buffers made with the graph pool's own buffer attributes, made, wired
 * (wire_keep) and given back on a utility queue, so the hub never makes a surface for it (a 5.5 MiB surface made on the
 * hub cost up to 120-230 ms in zm88's first frames). The hub takes a reserve buffer only when the graph's pool refuses
 * (ocp_acquire_reserved), and the reserve's create refuses once its 4 are out: the graph holds at most the pool's bound
 * plus 4 an output given frames (9 + 4 + 4 = 17 for zm88's wide and ultra-wide on the 2304x1650 preview's 6), whatever
 * it lags (zm52's runaway cannot come back). Memory, an output: 4 surfaces of the preview's size (2304x1650 '420f':
 * 21.8 MiB, wired), and the Metal runtime's converted image over each one the preview makes a texture over (29 MiB each
 * in zm88): at most about 138 MiB more an output, 276 MiB for the pair, in cameracaptured. The reserve goes with
 * the output's buffers (let_go: a new configuration, disabled, the graph stopped). Lines: at the ask `hub: PrimaryScaler:
 * the Live Photo staging node compresses the preview in software: ...` (the bound chosen and why), when made `hub:
 * PrimaryScaler: the Live Photo reserve made: ...`, and every 10 s `hub (camera N): 10 s, the Live Photo: ...`. Boot
 * argument oneios-camera-live-reserve=0: no reserve (the pool's bound alone, as zm88).
 */
static _Atomic uint64_t hub_from_reserve;      /* frames given a reserve buffer (the 10 s line) */
static _Atomic uint64_t live_jpeg_base;        /* oneios_camera_jpeg_total() when the hub started */
static void wire_keep(CVPixelBufferRef pb);
static bool wire_on(void);
static bool lens_warm_on(void);
static void still_pool_release(CVPixelBufferPoolRef *pool);
static void still_share_drop(CVPixelBufferPoolRef pool);

static bool
live_reserve_on(void)
{
	static int on = -1;

	if (on < 0) {
		bool word = oneios_camera_boot_arg("oneios-camera-live-reserve=0");

		/* Live Photo off (oneios-camera-live-photo=0): no staging node holds preview buffers, so no reserve for it;
		 * oneios-camera-ahead=0: nothing made ahead */
		on = !word && oneios_camera_live_photo_on() && !oneios_camera_ahead_off();
		if (!on) {
			oneios_camera_say("%s: no Live Photo reserve: the preview's pool at its bound alone (MinimumBufferCount and "
			    "%u held)", word ? "oneios-camera-live-reserve=0" : oneios_camera_live_photo_on() ? "oneios-camera-ahead=0" :
			    "Live Photo off (oneios-camera-live-photo=0)", OCP_HELD);
		}
	}
	return on != 0;
}

/*
 * When the group's reserve is asked (2026-12-11, zm114 and zm115). camera-lens11 asked it at the photo graph's start:
 * zm114's was made there in 9678 ms (57-285 ms when asked after the JPEGs: zm111, zm113, zm115), the guest's CPUs full
 * with the camera's start, on the one serial maker queue in front of the photograph's buffers, whose 139.6 MiB were
 * then made, wired and touched from 11.5 to 34.8 s after the start, through the first ultra-wide switch (182 frames
 * dropped, 67 MiB free at the lowest) and into the telephoto's (555). The reserve is a pool of its own beside the
 * group's one pool (it takes none of its buffers and none of its bound): what it cost was its place and its time.
 * zm115, asked after the JPEGs (oneios-camera-live-reserve-early=0), had the photograph's buffers in 2174 ms at the
 * start and the reserve in 57 ms after them. So the default is again after OCF_LIVE_JPEGS JPEGs (which now come within
 * seconds: the lanes' copies are asked at the graph's start, oneios_camera_jpeg_copies_early), behind the photograph's
 * buffers on the maker queue, and never in a lens switch's window. LIVE_RESERVE_AT_START: =1, camera-lens11's (at the
 * photo graph's start); LIVE_RESERVE_IN_WINDOW: =0, camera-lens10's (after the JPEGs, a switch's window included, as
 * zm115 ran).
 */
enum { LIVE_RESERVE_AFTER_JPEGS, LIVE_RESERVE_AT_START, LIVE_RESERVE_IN_WINDOW };

static int
live_reserve_when(void)
{
	static int when = -1;

	if (when < 0) {
		when = oneios_camera_boot_arg("oneios-camera-live-reserve-early=1") ? LIVE_RESERVE_AT_START :
		    oneios_camera_boot_arg("oneios-camera-live-reserve-early=0") ? LIVE_RESERVE_IN_WINDOW : LIVE_RESERVE_AFTER_JPEGS;
		if (when == LIVE_RESERVE_AT_START) {
			oneios_camera_say("oneios-camera-live-reserve-early=1: the Live Photo reserve asked at the group's photo "
			                  "graph's start (as camera-lens11), never in a lens switch's window");
		} else if (when == LIVE_RESERVE_IN_WINDOW) {
			oneios_camera_say("oneios-camera-live-reserve-early=0: the Live Photo reserve asked after %u JPEGs, a lens "
			                  "switch's window included (as camera-lens10)", OCF_LIVE_JPEGS);
		}
	}
	return when;
}

/* The reserve's create: a buffer of the reserve pool while fewer than OCP_LIVE_RESERVE are out (made ahead: none new). */
static void *
pb_reserve_create(void *ctx)
{
	CVPixelBufferPoolRef pool = ctx;
	CVPixelBufferRef pb = NULL;
	CFDictionaryRef aux = pool_bound_aux(OCP_LIVE_RESERVE);

	if (pool == NULL || aux == NULL) {
		return NULL;
	}
	return CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(NULL, pool, aux, &pb) == kCVReturnSuccess ? pb : NULL;
}

static const struct ocp_ops pb_ops_reserve = {
	.create = pb_reserve_create,
	.is_in_use = pb_is_in_use,
	.release = pb_release,
};

/* A buffer of a Live Photo reserve POOL (a CVPixelBufferPoolRef), as the hub takes one (OneiOSCamera.h; the Mac's host test). */
void *
oneios_camera_reserve_buffer(const void *pool)
{
	return pb_reserve_create((void *)pool);
}

/*
 * One preview pool for the group's lenses (2026-12-11, zm95; README "Lens switches"). zm95's switches handed their first
 * frame in 45-117 ms but were steady only after 1.3-2.7 s: the Back Telephoto Camera's PrimaryScaler pool was made,
 * wired and touched at the switch (8 and 16 new graph buffers, 263-1005 page faults a frame), because its warm-up was
 * refused with the guest at 48-103 MiB free, and its Live Photo reserve came 8 s after the switch (the reserve is asked
 * of an output given frames), so the Live Photo's software JPEG drained its pool: 62-100 frames dropped. The Back, Ultra
 * Wide and Telephoto PrimaryScaler pools are the same 2304x1650 '420f' with the same bound, so the first of them the hub
 * fills (the lead) fills them all (CMCapture already shares one between the wide and the ultra-wide, zm88): a switch
 * hands the new lens buffers that are made, wired, touched and known to the Metal runtime, the group has one reserve
 * that the new lens has at once, and no lens is warmed (lens_warm_ask) whose pool this replaces. A lens of another
 * shape keeps its own pool. The share goes with the lead's buffers (let_go: a new configuration, the output disabled,
 * the graph stopped); the next output the hub fills leads then. lens_share_lock is a leaf: taken with a stream's lock
 * held, never the other way. Boot argument oneios-camera-lens-share=0: each lens fills its own pool (as zm95).
 */
static struct {
	CVPixelBufferPoolRef pool;      /* retained: the lead's graph pool, or NULL */
	const struct output *lead;      /* compared only */
	CVPixelBufferPoolRef reserve;   /* retained: the Live Photo reserve of an output filled from it, or NULL */
	bool reserve_asked;             /* an output filled from it asked the reserve (one for the group: zm104 made three) */
	uint32_t w, h, pf;
	unsigned bound;                 /* each graph pool's (pool_bound_of) */
	CFTypeRef merged[4];            /* the graph pools it stands for (compared only) */
	unsigned n_merged;
	const void *lenses[MAX_STREAMS]; /* the lenses (streams, compared only) filled from it or merged ahead */
	unsigned n_lenses;
	uint32_t seen[64];              /* IOSurface IDs filled from it lately (note_surface: a new buffer is new to the group) */
	unsigned seen_next;
	unsigned made;                  /* its buffers noted new (lens_share_note): the pool's made so far */
	unsigned filled_bound;          /* the bound a fill ahead was last asked for (lens_share_topup: once a bound) */
	bool said;
} lens_share;
static pthread_mutex_t lens_share_lock = PTHREAD_MUTEX_INITIALIZER;

/* Called with lens_share_lock held: WHO (a stream) noted as a lens of the share; true when it is new. */
static bool
lens_share_lens_locked(const void *who)
{
	for (unsigned k = 0; k < lens_share.n_lenses; k++) {
		if (lens_share.lenses[k] == who) {
			return false;
		}
	}
	if (lens_share.n_lenses >= MAX_STREAMS) {
		return false;
	}
	lens_share.lenses[lens_share.n_lenses++] = who;
	return true;
}

/*
 * Called with lens_share_lock held: the share's bound, a graph pool's for each lens it serves (zm98, 2026-12-11). It was
 * a graph pool's for each graph pool merged, but CMCapture gives the wide and the ultra-wide one PrimaryScaler pool, so
 * three lenses had 18: photo mode dropped 36-315 frames a 10 s for want of a buffer ("not made (their pool at its
 * bound)" 147-784 times), the telephoto's merge ahead made 0 of 9 (the pool already at 18), and the first switches
 * dropped 234 (ultra-wide) and 164 (telephoto) frames. The lenses are counted (the lead, each lens filled from it, each
 * merged ahead), at least the merged pools.
 */
static bool share_streaming_cap_on(void);
static unsigned share_streaming_cap(void);

static unsigned
lens_share_bound_locked(void)
{
	return ocf_share_bound(lens_share.bound, lens_share.n_lenses, lens_share.n_merged, share_streaming_cap());
}

/*
 * The share's bound at the lenses CMCapture streams at once (2026-12-11, zm104; ocf_share_bound). zm104 (camera-lens5)
 * counted every lens of the group: 27 buffers for three lenses at 9 a pool, then 33 at 11 (CMCapture's second graph asked
 * MinimumBufferCount 8), and beside them three Live Photo reserves of 4 (one an output: lens_share_reserve_claim); 45
 * preview surfaces of 5.5 MiB, each with a converted image of 14.5 MiB in the Metal runtime once textured
 * (cameracaptured `GM cv 39/573M`). CMCapture streams the master and one secondary (StreamingOutputsEnabled 1) of the
 * group; the third gets one frame in 15 and nothing on its streaming outputs (group_secondaries), so the third lens's
 * buffers only lengthened the graph's queue: zm104 dropped 18-225 frames a 10 s in photo mode at 27 and at 33 alike
 * while the graph's preview waited on the GPU (`GW ... wc 2395-4566` ms a 10 s, `Preview metrics failure`), and a larger
 * pool only held more frames behind it. The bound is now two lenses' (18 at 9 a pool, 22 at 11), and the group's one
 * reserve covers a switch's overlap. Line once: `lens: the group's one preview pool holds at most 2 lenses' buffers ...`.
 * Boot argument oneios-camera-share-lenses=all: every lens counted (camera-lens5).
 */
#define SHARE_SWITCH_NS 2000000000ull

static bool
share_streaming_cap_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-share-lenses=all");
		oneios_camera_say(on ? "lens: the group's one preview pool holds the buffers of the lenses CMCapture streams, at most "
		                       "%u (the master and the secondary with streaming outputs; the third gets no streaming frames), "
		                       "and one Live Photo reserve for the group (oneios-camera-share-lenses=all: every lens counted)" :
		                       "oneios-camera-share-lenses=all: the group's one preview pool counts every lens (as "
		                       "camera-lens5; %u streamed at once)", OCF_SHARE_STREAMING);
	}
	return on > 0;
}

/*
 * The lenses the group streams now, of the configuration CMCapture set last (group_secondaries; zm110, 2026-12-11;
 * ocf_share_streaming): photo mode 2, video mode 1. zm110's video graph (MinimumBufferCount 8: 11 a pool) had the
 * two-lens share of 22 2152x1540 'x420' buffers (208 MiB wired, and a converted image each in the Metal runtime once
 * textured) while its two other lenses had no frame on their streaming outputs; the graph held all 22 behind its own
 * lag and dropped 25-234 frames a 10 s all the same, and the fill made 96.6 MiB of them ahead. Now 11. Boot argument
 * oneios-camera-share-lenses=2: two lenses always (camera-lens8); =all: every lens (camera-lens5).
 */
static _Atomic unsigned share_streaming_now;    /* 0: no group configuration seen (OCF_SHARE_STREAMING) */
/* the same of CMCapture's own configuration, before ocf_secondary_off: 2 is the photo graph, also when its secondary is
 * given no frames (the lanes' copies at its start, the reserve's early ask) */
static _Atomic unsigned share_streaming_config;
static _Atomic uint64_t lens_switch_ns;         /* when the group's master changed (group_set_property), 0: measured */
static _Atomic uint64_t lens_cover_send_ns;     /* camera-lens49: when a zoom that takes the HAL to another camera was sent */
/* a zoom past a lens edge with the master kept (4.3x -> 9x on the telephoto: the HAL changes its camera, iOS does not):
 * the switch window and its frames measured all the same (camera-lens23; zm137 said 6 switch lines for 8 taps) */
static _Atomic uint64_t lens_master_change_ns;  /* when the master last changed */
/* camera-lens34 (zm149): a photograph under way (the still image coordinator past Ready), when the last ended */
#define SHARE_STILL_NS 1500000000ull
static _Atomic bool still_busy_now;
static _Atomic uint64_t still_idle_ns;

/* Boot argument oneios-camera-share-still=0: the master alone's bound during a photograph too (camera-lens33). Line once. */
static bool
share_still_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-share-still=0");
		oneios_camera_say(on ? "lens: the group's one preview pool holds two lenses' buffers during a photograph and 1.5 s "
		                       "after it (its GPU jobs keep the preview's longer; oneios-camera-share-still=0: the master's "
		                       "alone)" : "oneios-camera-share-still=0: the preview pool's bound the master's alone during "
		                       "a photograph");
	}
	return on > 0;
}
static _Atomic bool lens_switch_by_zoom;         /* the window armed by such a zoom */
static char lens_switch_by_zoom_name[112];     /* its name in the switch lines (hub_switch_note) */
static _Atomic uint64_t lens_switch_open_ns;    /* the hub's switch window open since (hub_switch_note), 0: none */

static bool
share_two_always(void)
{
	static int on = -1;

	if (on < 0) {
		on = oneios_camera_boot_arg("oneios-camera-share-lenses=2");
		if (on) {
			oneios_camera_say("oneios-camera-share-lenses=2: the group's one preview pool holds two lenses' buffers "
			                  "whatever CMCapture streams (as camera-lens8)");
		}
	}
	return on > 0;
}

static unsigned
share_streaming_cap(void)
{
	unsigned n;

	if (!share_streaming_cap_on()) {
		return 0;
	}
	n = atomic_load(&share_streaming_now);
	n = share_two_always() || n == 0 ? OCF_SHARE_STREAMING : n;
	/* a lens switch's hand-over: iOS still holds the old master's frames while the new one's come, so the master alone's
	 * bound ran dry (camera-lens29, zm145's direct 4x -> 0.5x: 4 frames dropped by the ultra wide's PrimaryScaler, the
	 * group's one pool at its bound 9, a hand-out of 108 ms). Two lenses' bound for SHARE_SWITCH_NS after a master change;
	 * the buffers made then stay in the pool (at most a lens's bound more, about 33 MiB at 1800x1350) */
	if (n < OCF_SHARE_STREAMING && clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - atomic_load(&lens_master_change_ns) <
	    SHARE_SWITCH_NS) {
		n = OCF_SHARE_STREAMING;
	}
	/* a photograph under way, and SHARE_STILL_NS after it: its long GPU jobs (fences up to 413 ms) keep the graph's
	 * preview buffers longer, and the master alone's bound ran dry (camera-lens34, zm149: 7 frames dropped by
	 * Back_PrimaryScaler_BufferPool 1800x1350 at its bound 9 during the stills, none at 18 after a switch) */
	if (n < OCF_SHARE_STREAMING && share_still_on() &&
	    (atomic_load(&still_busy_now) ||
	        clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - atomic_load(&still_idle_ns) < SHARE_STILL_NS)) {
		n = OCF_SHARE_STREAMING;
	}
	return n;
}

/* The still image coordinator's state (OneiOSCamera.c say_transition): a photograph from Resolving to Idle. */
void
oneios_camera_still_busy(bool busy)
{
	if (atomic_exchange(&still_busy_now, busy) && !busy) {
		atomic_store(&still_idle_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
	}
}

static bool
lens_share_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-lens-share=0");
		(void)share_streaming_cap_on();        /* said once, here: never first under lens_share_lock */
		(void)share_two_always();
		(void)share_still_on();
		if (!on) {
			oneios_camera_say("oneios-camera-lens-share=0: each lens's preview output fills its own graph pool");
		}
	}
	return on > 0;
}

/* POOL's buffer size, pixel format and bound (pool_bound_of); 0s for what its attributes do not say. */
static void
pool_shape(CVPixelBufferPoolRef pool, uint32_t *w, uint32_t *h, uint32_t *pf, unsigned *bound)
{
	CFDictionaryRef attrs = pool != NULL ? CVPixelBufferPoolGetPixelBufferAttributes(pool) : NULL;

	*w = *h = *pf = 0;
	*bound = pool != NULL ? pool_bound_of(pool) : 0;
	if (attrs != NULL) {
		CFTypeRef v = CFDictionaryGetValue(attrs, kCVPixelBufferPixelFormatTypeKey);

		if (v != NULL && CFGetTypeID(v) == CFArrayGetTypeID()) {
			v = CFArrayGetCount(v) > 0 ? CFArrayGetValueAtIndex(v, 0) : NULL;
		}
		*w = (uint32_t)number_of(CFDictionaryGetValue(attrs, kCVPixelBufferWidthKey), 0);
		*h = (uint32_t)number_of(CFDictionaryGetValue(attrs, kCVPixelBufferHeightKey), 0);
		*pf = (uint32_t)number_of(v, 0);
	}
}

/*
 * Called with s->lock held, for a streaming output's buffer: GRAPH (its graph's pool), or the group's one preview pool
 * when the output is a lens's PrimaryScaler of the same shape (retained in *SHARED, released by the caller; with the
 * group's reserve, retained, in *RESERVE when the output has none of its own). The first such output leads.
 */
static CFTypeRef
lens_share_pool(const struct stream *s, struct output *out, CFTypeRef graph, CVPixelBufferPoolRef *shared,
    CVPixelBufferPoolRef *reserve)
{
	CFTypeRef use = graph;
	bool said = false;

	*shared = *reserve = NULL;
	out->from_share = false;
	if (out != &s->out[0] || s->camera->lens == LENS_NONE || graph == NULL || !lens_share_on() || !pool_bound_on()) {
		return graph;
	}
	if (out->share_graph != graph) {
		out->share_graph = graph;
		pool_shape((CVPixelBufferPoolRef)graph, &out->share_w, &out->share_h, &out->share_pf, &out->share_bound);
	}
	pthread_mutex_lock(&lens_share_lock);
	if (lens_share.pool == NULL && ocf_pool_shareable(out->share_w, out->share_h, out->share_pf, out->share_bound,
	    out->share_w, out->share_h, out->share_pf, out->share_bound)) {
		lens_share.pool = CVPixelBufferPoolRetain((CVPixelBufferPoolRef)graph);
		lens_share.lead = out;
		lens_share.w = out->share_w, lens_share.h = out->share_h, lens_share.pf = out->share_pf;
		lens_share.bound = out->share_bound;
		memset(lens_share.seen, 0, sizeof(lens_share.seen));
		lens_share.seen_next = 0;
		lens_share.made = lens_share.filled_bound = 0;
		lens_share.merged[0] = graph, lens_share.n_merged = 1;
		lens_share.lenses[0] = s, lens_share.n_lenses = 1;
	}
	if (lens_share.pool != NULL && ((CFTypeRef)lens_share.pool == graph || ocf_pool_shareable(out->share_w,
	    out->share_h, out->share_pf, out->share_bound, lens_share.w, lens_share.h, lens_share.pf, lens_share.bound))) {
		bool merged = false;

		/* zm95: the wide and the lens in use are both given every frame; the shared bound is the pools' summed */
		for (unsigned k = 0; k < lens_share.n_merged; k++) {
			merged = merged || lens_share.merged[k] == graph;
		}
		if (!merged && lens_share.n_merged < sizeof(lens_share.merged) / sizeof(lens_share.merged[0])) {
			lens_share.merged[lens_share.n_merged++] = graph;
		}
		use = lens_share.pool;
		(void)lens_share_lens_locked(s);
		*shared = CVPixelBufferPoolRetain(lens_share.pool);
		if (out->reserve == NULL && lens_share.reserve != NULL) {
			*reserve = CVPixelBufferPoolRetain(lens_share.reserve);
		}
		out->from_share = true;
		if (!lens_share.said && (CFTypeRef)lens_share.pool != graph) {
			lens_share.said = said = true;
		}
	}
	pthread_mutex_unlock(&lens_share_lock);
	if (said) {
		oneios_camera_say("lens: %s %s fills the group's one preview pool %p of %ux%u '%c%c%c%c' (bound %u a pool, summed) in place of its "
		    "own %p: a lens switch makes, wires and touches no buffer, and the group's Live Photo reserve goes with it "
		    "(oneios-camera-lens-share=0: each lens its own pool)", s->camera->name, out->name, (void *)lens_share.pool,
		    out->share_w, out->share_h, (char)(out->share_pf >> 24), (char)(out->share_pf >> 16),
		    (char)(out->share_pf >> 8), (char)out->share_pf, out->share_bound, graph);
	}
	return use;
}

/* For pb_pool_create_bounded: the bound of POOL when it is the group's one pool (the merged pools' summed), else 0. */
static unsigned
lens_share_bound_of(CVPixelBufferPoolRef pool)
{
	unsigned bound = 0;

	pthread_mutex_lock(&lens_share_lock);
	if (pool != NULL && pool == lens_share.pool) {
		bound = lens_share_bound_locked();
	}
	pthread_mutex_unlock(&lens_share_lock);
	return bound;
}

/* Called with s->lock held: the reserve just made for OUT, offered to the group when OUT fills its one pool. */
static void
lens_share_reserve_offer(const struct output *out, CVPixelBufferPoolRef reserve, bool claimed)
{
	pthread_mutex_lock(&lens_share_lock);
	if ((out->from_share || claimed) && lens_share.pool != NULL && lens_share.reserve == NULL && reserve != NULL) {
		lens_share.reserve = CVPixelBufferPoolRetain(reserve);
	}
	pthread_mutex_unlock(&lens_share_lock);
}

/*
 * Called with s->lock held: true when OUT fills the group's one pool and the group has its reserve or one is being made
 * (none to ask); else, for an output of the share, the ask is the group's from now (*CLAIMED set). zm104 made three
 * reserves (the Back and Ultra Wide PrimaryScaler asked 0.2 s apart, before the first was made and offered, and the
 * telephoto's took 11.5 s under memory pressure at its switch): 12 buffers where the group's one pool needs 4.
 */
static bool
lens_share_reserve_claim(const struct output *out, CFTypeRef graph, bool *claimed)
{
	uint32_t w, h, pf;
	unsigned bound;
	bool has = false, ours;

	*claimed = false;
	pool_shape((CVPixelBufferPoolRef)graph, &w, &h, &pf, &bound);
	pthread_mutex_lock(&lens_share_lock);
	/* zm106: the telephoto asked before the hub first filled it from the share (from_share still false): its graph pool's
	 * shape says it will be, and it made a second reserve of its own, 7.4 s at the guest's 50 MiB free, at its switch */
	ours = lens_share.pool != NULL && (out->from_share || graph == (CFTypeRef)lens_share.pool ||
	    ocf_pool_shareable(w, h, pf, bound, lens_share.w, lens_share.h, lens_share.pf, lens_share.bound));
	if (ours) {
		has = lens_share.reserve != NULL || lens_share.reserve_asked;
		if (!has) {
			lens_share.reserve_asked = *claimed = true;
		}
	}
	pthread_mutex_unlock(&lens_share_lock);
	return has;
}

/* A reserve the group's claim asked for was not kept (its output changed meanwhile): another output may ask again. */
static void
lens_share_reserve_unclaim(void)
{
	pthread_mutex_lock(&lens_share_lock);
	if (lens_share.reserve == NULL) {
		lens_share.reserve_asked = false;
	}
	pthread_mutex_unlock(&lens_share_lock);
}

/* Called with s->lock held: true when a pool of this shape is filled from the group's one pool (nothing to warm). */
static bool
lens_share_covers(uint32_t w, uint32_t h, uint32_t pf, unsigned bound)
{
	bool covers;

	pthread_mutex_lock(&lens_share_lock);
	covers = lens_share.pool != NULL && ocf_pool_shareable(w, h, pf, bound, lens_share.w, lens_share.h, lens_share.pf,
	    lens_share.bound);
	pthread_mutex_unlock(&lens_share_lock);
	return covers;
}

/*
 * A lens merged into the group's one pool ahead of its switch (2026-12-11, zm97). zm97's telephoto PrimaryScaler joined
 * the share only when the hub first filled it, at the switch (13:30:28.638); its bound raised the share's (9 a pool,
 * summed: 18 -> 27) and the pool made 12 buffers on the hub in the switch's window (499 page faults a frame, a frame
 * handed out in up to 258.8 ms). lens_warm_ask merges each lens whose PrimaryScaler pool the share covers as soon as the
 * pool exists (lens_share_merge_ahead: the number of buffers its bound adds, 0 when the lens was counted before; since
 * zm98 the lenses are counted, not the graph pools, so the ultra-wide, whose graph pool is the wide's, adds its own),
 * and the maker queue makes those buffers in the share's pool (since zm106 lens_share_topup asks them, whatever lens
 * raised the bound, and lens_share_fill_run makes them): held together until as many new
 * surfaces as the bound added came, wired, noted as the group's (not "new graph buffers" at the switch) and given back.
 * Unlike a lens's own warm-up this is not held back for OCF_MAKE_HEADROOM of free memory: the share's raised bound makes
 * them at the switch otherwise, where each costs the hub a frame. Line: `hub: lens: CAMERA's PrimaryScaler merged into
 * the group's one pool ahead of its switch: ...`. With oneios-camera-lens-share=0 nothing is merged.
 */
static unsigned
lens_share_merge_ahead(const void *who, CFTypeRef graph, uint32_t w, uint32_t h, uint32_t pf, unsigned bound)
{
	unsigned add = 0, before;
	bool merged = false;

	pthread_mutex_lock(&lens_share_lock);
	if (lens_share.pool != NULL && graph != NULL && ocf_pool_shareable(w, h, pf, bound, lens_share.w, lens_share.h,
	    lens_share.pf, lens_share.bound)) {
		before = lens_share_bound_locked();
		for (unsigned k = 0; k < lens_share.n_merged; k++) {
			merged = merged || lens_share.merged[k] == graph;
		}
		if (!merged && lens_share.n_merged < sizeof(lens_share.merged) / sizeof(lens_share.merged[0])) {
			lens_share.merged[lens_share.n_merged++] = graph;
		}
		(void)lens_share_lens_locked(who);
		add = lens_share_bound_locked() - before;
	}
	pthread_mutex_unlock(&lens_share_lock);
	return add;
}

/*
 * The buffers the group's one pool still lacks for its bound, asked of the maker queue once a bound (0: none to make).
 * zm106 (camera-lens6): the first switch to the telephoto made 8 new graph buffers on the hub at 83 MiB of free memory
 * (149 page faults a frame, then their converted images in the Metal runtime: 2463 Metal allocations in 1295 ms, the
 * longest 295.8 ms; 220 frames dropped): the pool had made what the steady preview needed, not its bound, and the
 * telephoto, with no streaming outputs at 1x, was merged only at its switch. Now the share is made to its bound ahead,
 * from 150 hub frames after the start (lens_warm_ask), whatever lens raised it: lens_share_fill_run, then its line
 * `hub: lens: the group's one preview pool made ahead to its bound: ...`.
 */
static unsigned
lens_share_topup(void)
{
	unsigned add = 0, bound;

	pthread_mutex_lock(&lens_share_lock);
	if (lens_share.pool != NULL) {
		bound = lens_share_bound_locked();
		if (bound != lens_share.filled_bound && bound > lens_share.made) {
			add = bound - lens_share.made;
			lens_share.filled_bound = bound;
		}
	}
	pthread_mutex_unlock(&lens_share_lock);
	return add;
}

/* The group's one pool, retained, and its summed bound; NULL when there is none. */
static CVPixelBufferPoolRef
lens_share_pool_now(unsigned *bound)
{
	CVPixelBufferPoolRef pool = NULL;

	pthread_mutex_lock(&lens_share_lock);
	if (lens_share.pool != NULL) {
		pool = CVPixelBufferPoolRetain(lens_share.pool);
		*bound = lens_share_bound_locked();
	}
	pthread_mutex_unlock(&lens_share_lock);
	return pool;
}

/* The group's one pool answered its threshold (all its buffers out): it has its bound, whatever lens_share_note counted. */
static void
lens_share_at_bound(CVPixelBufferPoolRef pool, unsigned bound)
{
	pthread_mutex_lock(&lens_share_lock);
	if (lens_share.pool == pool && lens_share.made < bound) {
		lens_share.made = bound;
	}
	pthread_mutex_unlock(&lens_share_lock);
}

/*
 * Called with s->lock held: true when ID, a Live Photo reserve's buffer, is new to every output (noted). zm112's first
 * tele switch said "8 the Live Photo reserve's" for the group's one reserve of 4: the wide's and the telephoto's
 * PrimaryScaler each counted its 4 buffers as new (each output's own seen list).
 */
static uint32_t reserve_seen[2 * OCP_LIVE_RESERVE];
static unsigned reserve_seen_next;

static bool
reserve_note(uint32_t id)
{
	bool fresh = true;

	pthread_mutex_lock(&lens_share_lock);
	for (unsigned i = 0; i < sizeof(reserve_seen) / sizeof(reserve_seen[0]) && fresh; i++) {
		fresh = reserve_seen[i] != id;
	}
	if (fresh) {
		reserve_seen[reserve_seen_next++ % (sizeof(reserve_seen) / sizeof(reserve_seen[0]))] = id;
	}
	pthread_mutex_unlock(&lens_share_lock);
	return fresh;
}

/* Called with s->lock held: true when ID is new to the group's one pool (noted). */
static bool
lens_share_note(uint32_t id)
{
	bool fresh = true;

	pthread_mutex_lock(&lens_share_lock);
	for (unsigned i = 0; i < 64 && fresh; i++) {
		fresh = lens_share.seen[i] != id;
	}
	if (fresh) {
		lens_share.seen[lens_share.seen_next++ % 64] = id;
		lens_share.made++;
	}
	pthread_mutex_unlock(&lens_share_lock);
	return fresh;
}

/* Called with OUT's stream lock held, from let_go: the share goes with its lead's buffers. */
static void
lens_share_let_go(const struct output *out)
{
	CVPixelBufferPoolRef pool = NULL, reserve = NULL;

	pthread_mutex_lock(&lens_share_lock);
	if (lens_share.lead == out && lens_share.pool != NULL) {
		pool = lens_share.pool, reserve = lens_share.reserve;
		lens_share.pool = lens_share.reserve = NULL;
		lens_share.lead = NULL;
		lens_share.reserve_asked = false;
	}
	pthread_mutex_unlock(&lens_share_lock);
	if (pool != NULL) {
		CVPixelBufferPoolRelease(pool);
	}
	if (reserve != NULL) {
		CVPixelBufferPoolRelease(reserve);
	}
}

static void
let_go(struct output *out)
{
	ocp_release_all(&out->held, &pb_ops, NULL);
	lens_share_let_go(out);
	out->share_graph = NULL;
	out->from_share = false;
	/* the reserve's buffers the graph still holds go when it gives them back (each keeps its pool) */
	if (out->reserve != NULL) {
		CVPixelBufferPoolRelease(out->reserve);
		out->reserve = NULL;
	}
	out->reserve_asked = false;
	out->reserve_waited = false;
	out->copies_asked = false;
	out->reserve_jpeg = oneios_camera_jpeg_total();
	out->warm_asked = false;
	out->reserve_gen++;
}

/*
 * The maker queue (2026-12-11, zm92, zm94; README "Lens switches"): one serial utility queue for the buffers made ahead
 * off the hub (the Live Photo reserves, the photograph's buffers before the shutter, the lenses' warmed preview
 * buffers). They ran on the global utility queue, at once: in zm94's first seconds the two reserves (653 and 2782 ms)
 * and the photograph's 4 buffers (16.7 s) faulted in pages together while the pageout compressed 275173 pages, and the
 * hub's frames waited behind them (a frame handed out in up to 275 ms, 142 dropped in a 10 s). One at a time, each
 * sees the free memory the one before left (ocf_make_room).
 */
static dispatch_queue_t maker_q;

static void
maker_queue_init(void)
{
	dispatch_queue_attr_t attr = dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_UTILITY, 0);

	maker_q = dispatch_queue_create("oneios-camera-maker", attr);
}

static dispatch_queue_t
maker_queue(void)
{
	static pthread_once_t once = PTHREAD_ONCE_INIT;

	pthread_once(&once, maker_queue_init);
	return maker_q;
}

struct live_reserve_job {
	CMBaseObjRef o;                 /* retained: its stream's storage stays while the job runs */
	CVPixelBufferPoolRef graph;     /* retained: the graph's pool the reserve is made like */
	unsigned gen, bound;
	bool claimed;                   /* asked as the group's one reserve (lens_share_reserve_claim) */
};

/*
 * The reserve's job waits for a lens switch's end (2026-12-11, zm116). Its ask never comes in a switch's window, but
 * its job runs behind the photograph's buffers on the one maker queue: zm116's was asked at 20:18:57, 13 s after the
 * start, and ran at 20:19:26.7 for 2088 ms, after the photograph's 34348 ms job and 9 s into the first telephoto
 * switch (its cost line: "4 the Live Photo reserve's"), with the guest at 45 MiB free. So the job itself waits while a
 * switch is open (lens_switch_ns, lens_switch_open_ns; looked at every 20 ms, at most OCF_RESERVE_SWITCH_MAX_NS:
 * ocf_maker_wait); the graph runs on its pool's bound meanwhile, as before the reserve. The time waited: the job's line.
 */
static uint64_t
live_reserve_wait_switch(void)
{
	const struct timespec nap = { 0, 20000000 };
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), now = from;

	if (live_reserve_when() == LIVE_RESERVE_IN_WINDOW) {
		return 0;
	}
	while (ocf_maker_wait(atomic_load(&lens_switch_ns) != 0, ocf_switch_open(atomic_load(&lens_switch_open_ns), now),
	    now - from)) {
		nanosleep(&nap, NULL);
		now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	}
	return now - from;
}

/* On a utility queue: the reserve made like the graph's pool, its buffers wired and given back to it, then kept by the
 * output if it still has that pool (and no let_go came meanwhile). */
static void
live_reserve_run(void *context)
{
	struct live_reserve_job *j = context;
	struct stream *s = stream_of(j->o);
	struct output *out = &s->out[0];
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	CFDictionaryRef attrs = CVPixelBufferPoolGetPixelBufferAttributes(j->graph);
	CFMutableDictionaryRef pool_attrs = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks,
	    &kCFTypeDictionaryValueCallBacks);
	CVPixelBufferPoolRef reserve = NULL;
	CVPixelBufferRef bufs[OCP_LIVE_RESERVE] = { NULL };
	CFDictionaryRef aux = pool_bound_aux(OCP_LIVE_RESERVE);
	uint64_t waited = live_reserve_wait_switch();
	unsigned made = 0, w = 0, h = 0;
	uint32_t pf = 0;
	size_t bytes = 0;
	bool kept = false;
	CFNumberRef n;

	if (pool_attrs != NULL) {
		n = number_i(OCP_LIVE_RESERVE);
		CFDictionarySetValue(pool_attrs, kCVPixelBufferPoolMinimumBufferCountKey, n);
		CFRelease(n);
		n = number_i(0);        /* never aged out: the reserve keeps its buffers (as the graph's pool keeps its own) */
		CFDictionarySetValue(pool_attrs, kCVPixelBufferPoolMaximumBufferAgeKey, n);
		CFRelease(n);
	}
	if (attrs != NULL && pool_attrs != NULL && aux != NULL &&
	    CVPixelBufferPoolCreate(NULL, pool_attrs, attrs, &reserve) != kCVReturnSuccess) {
		reserve = NULL;
	}
	for (unsigned i = 0; reserve != NULL && i < OCP_LIVE_RESERVE; i++) {
		IOSurfaceRef surface;

		if (CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(NULL, reserve, aux, &bufs[i]) != kCVReturnSuccess) {
			bufs[i] = NULL;
			break;
		}
		made++;
		w = (unsigned)CVPixelBufferGetWidth(bufs[i]), h = (unsigned)CVPixelBufferGetHeight(bufs[i]);
		pf = CVPixelBufferGetPixelFormatType(bufs[i]);
		surface = CVPixelBufferGetIOSurface(bufs[i]);
		bytes += surface != NULL ? IOSurfaceGetAllocSize(surface) : 0;
		/* its pages in now, off the hub: wired as the hub wires a buffer it fills (the hub then finds it wired), else
		 * touched */
		if (CVPixelBufferLockBaseAddress(bufs[i], 0) == kCVReturnSuccess) {
			if (wire_on()) {
				wire_keep(bufs[i]);
			} else if (surface != NULL) {
				oneios_camera_touch_pages(IOSurfaceGetBaseAddress(surface), IOSurfaceGetAllocSize(surface), 4096, true);
			}
			CVPixelBufferUnlockBaseAddress(bufs[i], 0);
		}
	}
	for (unsigned i = 0; i < made; i++) {
		CVPixelBufferRelease(bufs[i]);  /* back to the reserve, which keeps it */
	}
	pthread_mutex_lock(&s->lock);
	if (reserve != NULL && made == OCP_LIVE_RESERVE && out->reserve == NULL && out->reserve_gen == j->gen &&
	    out->config != NULL && CFDictionaryGetValue(out->config, CFSTR("BufferPool")) == (CFTypeRef)j->graph) {
		out->reserve = reserve;
		reserve = NULL;
		kept = true;
		lens_share_reserve_offer(out, out->reserve, j->claimed);       /* the group's, when it fills the group's one pool */
	}
	pthread_mutex_unlock(&s->lock);
	if (!kept && j->claimed) {
		lens_share_reserve_unclaim();   /* the group may ask again */
	}
	if (reserve != NULL) {
		CVPixelBufferPoolRelease(reserve);
	}
	oneios_camera_say("hub: %s %s: the Live Photo reserve %s: %u of %u buffers of %ux%u '%c%c%c%c' (%.1f MiB, %s) in %.0f ms on "
	    "a utility queue (%.0f ms of it waiting for a lens switch's end); the graph holds at most %u of its buffers%s", s->camera->name, out->name, kept ? "made" : "NOT kept",
	    made, OCP_LIVE_RESERVE, w, h, (char)(pf >> 24), (char)(pf >> 16), (char)(pf >> 8), (char)pf,
	    (double)bytes / 1048576.0, wire_on() ? "wired" : "touched, not wired",
	    (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from) / 1e6, (double)waited / 1e6,
	    kept ? j->bound + OCP_LIVE_RESERVE : j->bound,
	    kept ? (j->claimed ? " (the group's one, for every lens of its one preview pool)" : "") :
	    made < OCP_LIVE_RESERVE ? " (the reserve's buffers were not made)" : " (the output changed meanwhile)");
	CVPixelBufferPoolRelease(j->graph);
	CFRelease(j->o);
	free(j);
}

/* Called with s->lock held, on the hub before a stream frame is given: asks the PrimaryScaler output's reserve at the
 * group's photo graph's start, else once a Live Photo staging node has compressed OCF_LIVE_JPEGS frames since the hub
 * started, never in a lens switch's window (ocf_reserve_ask_now; a few atomic loads a frame until then). */
static void
live_reserve_ask_locked(CMBaseObjRef o, struct stream *s)
{
	struct output *out = &s->out[0];
	CFTypeRef pool;
	struct live_reserve_job *j;
	unsigned bound, minimum;
	bool claimed = false, jpegs, early, photo_graph, switching = false;
	unsigned streaming = atomic_load(&share_streaming_config);     /* CMCapture's own: 2 is the photo graph */
	uint64_t base = atomic_load(&live_jpeg_base);

	if (out->reserve != NULL || out->reserve_asked) {
		return;
	}
	/* the group's photo graph: this output fills the group's one preview pool while two lenses stream */
	photo_graph = out->from_share && streaming >= 2 && lens_share_on();
	/*
	 * The Live Photo JPEG lanes' copies at the photo graph's start (zm111-zm115: asked at the staging node's first
	 * frame and made 2.7-24 s later on a utility queue, the staging node's frames left out meanwhile and, in zm112 and
	 * zm114, its first encodes in the first lens switches): asked here once, of the preview's shape, whatever the
	 * reserve does below.
	 */
	if (photo_graph && !out->copies_asked) {
		CFTypeRef shape = out->config != NULL ? CFDictionaryGetValue(out->config, CFSTR("BufferPool")) : NULL;

		out->copies_asked = true;
		if (shape != NULL && CFGetTypeID(shape) == CVPixelBufferPoolGetTypeID()) {
			uint32_t cw, ch, cpf;
			unsigned cbound;

			pool_shape((CVPixelBufferPoolRef)shape, &cw, &ch, &cpf, &cbound);
			if (cw != 0 && ch != 0 && cpf != 0) {
				oneios_camera_jpeg_copies_early(cw, ch, cpf);
			}
		}
	}
	/* a JPEG of this configuration's graph: ocf_jpeg_since past the hub's start and the output's last let_go */
	jpegs = ocf_jpeg_since(oneios_camera_jpeg_total(), out->reserve_jpeg > base ? out->reserve_jpeg : base);
	/* oneios-camera-live-reserve-early=1 (camera-lens11; zm114): the photo graph's at its start */
	early = live_reserve_when() == LIVE_RESERVE_AT_START && photo_graph;
	if (!jpegs && !early) {
		return;
	}
	if (live_reserve_when() != LIVE_RESERVE_IN_WINDOW) {
		switching = atomic_load(&lens_switch_ns) != 0 ||
		    ocf_switch_open(atomic_load(&lens_switch_open_ns), clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
	}
	if (!ocf_reserve_ask_now(jpegs, early, switching)) {
		if (!out->reserve_waited) {
			out->reserve_waited = true;
			oneios_camera_say("hub: %s %s: the Live Photo reserve waits for the lens switch's end (never made in its "
			    "window: zm112's first tele switch made it there, 235 frames dropped)", s->camera->name, out->name);
		}
		return;
	}
	out->reserve_asked = true;      /* asked or refused: once until the next let_go */
	pool = out->config != NULL ? CFDictionaryGetValue(out->config, CFSTR("BufferPool")) : NULL;
	if (!live_reserve_on() || !pool_bound_on() || out->handler == NULL || !out->enabled || pool == NULL ||
	    CFGetTypeID(pool) != CVPixelBufferPoolGetTypeID()) {
		return;
	}
	if (lens_share_on() && lens_share_reserve_claim(out, pool, &claimed)) {
		return;                 /* the group's one pool has its reserve (or it is being made), which this output takes */
	}
	bound = pool_bound_of((CVPixelBufferPoolRef)pool);
	minimum = bound >= OCP_HELD ? bound - OCP_HELD : 0;
	if (ocp_live_reserve(minimum, true) == 0 || (j = calloc(1, sizeof(*j))) == NULL) {
		if (claimed) {
			lens_share_reserve_unclaim();
		}
		return;
	}
	j->o = (CMBaseObjRef)CFRetain(o);
	j->graph = CVPixelBufferPoolRetain((CVPixelBufferPoolRef)pool);
	j->gen = out->reserve_gen;
	j->bound = bound;
	j->claimed = claimed;
	oneios_camera_say("hub: %s %s: %s (%llu JPEGs so far; their "
	    "encodes read copies, not the preview's buffers: the reserve is for the graph's own lag behind the hub): a "
	    "reserve of %u buffers beside the graph's pool %p, made ahead on a utility queue; this output takes at most %u "
	    "(the pool's bound %u: MinimumBufferCount %u and %u held, shared with every output that fills the same pool, and "
	    "the reserve's %u), never more (oneios-camera-live-reserve=0: the bound alone)", s->camera->name, out->name,
	    early && !jpegs ? "the group's photo graph started (two lenses streaming): its reserve now, while the memory is "
	    "free, never in a lens switch's window; its Live Photo staging node compresses the preview in software" :
	    "the Live Photo staging node compresses the preview in software", (unsigned long long)oneios_camera_jpeg_total(),
	    OCP_LIVE_RESERVE, pool, bound + OCP_LIVE_RESERVE, bound, minimum, OCP_HELD, OCP_LIVE_RESERVE);
	dispatch_async_f(maker_queue(), j, live_reserve_run);
}

/*
 * An output's PixelBufferHandler, kept only when it is a block (2026-12-10, zm22-zm25). When the graph stops,
 * -[BWMultiStreamCameraSourceNode _unregisterStreamOutputHandlers] sets each output's PixelBufferHandler to the null object,
 * not to nothing; the hub then called that object as a block: cameracaptured SIGBUS at the switch from Photo to Video
 * ("Data/Stack execution not permitted", sheng-exc pc = the word after the null object, x0 = the null object, lr =
 * deliver_locked's call in worker) and at the switch to the front camera (zm11); with _Block_copy alone it faulted at
 * address 0x288 inside _Block_copy (zm25). A value that is not a block now takes the handler away. A block is kept with
 * _Block_copy (a heap copy of a block not on the heap yet, a reference to one that is). Said once a process: the kind of
 * block each output was given, and the first handler taken away.
 */
static void *
handler_keep(struct output *out, const void *h)
{
	static const char *(*class_name)(const void *);
	static bool looked, said[OUTPUTS], said_none;

	if (!looked) {
		looked = true;
		class_name = (const char *(*)(const void *))dlsym(RTLD_DEFAULT, "object_getClassName");
	}
	if (h == NULL || (CFTypeRef)h == kCFNull ||
	    (class_name != NULL && strstr(class_name(h), "Block") == NULL)) {
		if (!said_none) {
			said_none = true;
			oneios_camera_say("%s: its handler is taken away (a %s, not a block): no pictures until a block is given", out->name,
			    h == NULL ? "NULL" : class_name != NULL ? class_name(h) : "null");
		}
		return NULL;
	}
	for (int k = 0; k < OUTPUTS; k++) {
		if (out->name != NULL && strcmp(out->name, output_names[k]) == 0 && !said[k]) {
			said[k] = true;
			oneios_camera_say("%s: its handler is a %s, kept with _Block_copy", out->name,
			    class_name != NULL ? class_name(h) : "block");
		}
	}
	return _Block_copy(h);
}

static bool
is_mask_config_key(CFStringRef key)
{
	return key_is(key, "HumanFullBodiesMaskConfiguration") || key_is(key, "HumanHairMaskConfiguration") ||
	    key_is(key, "HumanSkinsMaskConfiguration") || key_is(key, "SkyMaskConfiguration") ||
	    key_is(key, "FocusSegmentationMaskConfiguration") || key_is(key, "LightSourceMaskConfiguration") ||
	    key_is(key, "WeightSegmentMapConfiguration");
}

static bool
is_thumbnail_config_key(CFStringRef key)
{
	return key_is(key, "LTMThumbnailConfiguration") || key_is(key, "PreLTMThumbnailConfiguration") ||
	    key_is(key, "PostColorProcessingThumbnailConfiguration");
}

/*
 * The colour each output was told to carry (Boot 15h, 2026-12-06). An ISP tags every output's buffers with the colour
 * the source node asked for and reports those tags in VideoOutputsColorInfo; -[BWMultiStreamCameraSourceNode
 * _verifyColorSpacePropertiesForAllOutputs] compares them with +[BWVideoFormat pixelBufferAttachmentsForColorSpace
 * Properties:] for each output and fails the graph -12780 (BWMultiStreamCameraSourceNode.m:15630) on any mismatch.
 * CMCapture never sets the property here, so the plug-in's check wrapper (OneiOSCamera.c) hands each output's
 * expected attachments to oneios_camera_learn_output_colour(); the stream then reports them and tags that output's
 * frames with them. Process-wide: every stream reports the one sRGB ColorSpace.
 */
static pthread_mutex_t colour_lock = PTHREAD_MUTEX_INITIALIZER;
static CFMutableDictionaryRef learned_colour;

void
oneios_camera_learn_output_colour(const void *output, const void *attachments)
{
	if (output == NULL || attachments == NULL || CFGetTypeID(output) != CFStringGetTypeID() ||
	    CFGetTypeID(attachments) != CFDictionaryGetTypeID()) {
		return;
	}
	pthread_mutex_lock(&colour_lock);
	if (learned_colour == NULL) {
		learned_colour = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
	}
	CFDictionarySetValue(learned_colour, output, attachments);
	pthread_mutex_unlock(&colour_lock);
}

/* A copy of the learned colours (an empty dictionary when none), for VideoOutputsColorInfo. */
static CFDictionaryRef
learned_colour_copy(void)
{
	CFDictionaryRef d;

	pthread_mutex_lock(&colour_lock);
	d = learned_colour != NULL ? CFDictionaryCreateCopy(NULL, learned_colour) : NULL;
	pthread_mutex_unlock(&colour_lock);
	return d != NULL ? d : new_dict();
}

/* VideoOutputsColorInfo when CMCapture never set one: the source node's expected attachments of each of the stream's
 * outputs (the rendered ones and the passive ones it configured), asked while the node allocates its pools
 * (oneios_camera_node_colour_info); outside that, the colours learned before. With s->lock held. */
static CFDictionaryRef
node_colour_info(const struct stream *s)
{
	const char *names[OUTPUTS + 24];
	char extra[24][64];
	size_t n = 0;
	const void *d;

	for (int i = 0; i < OUTPUTS; i++) {
		names[n++] = output_names[i];
	}
	if (s->extra_configs != NULL) {
		CFIndex count = CFDictionaryGetCount(s->extra_configs);
		const void **keys = calloc((size_t)count + 1, sizeof(void *));

		if (keys != NULL) {
			CFDictionaryGetKeysAndValues(s->extra_configs, keys, NULL);
			for (CFIndex i = 0; i < count && n < OUTPUTS + 24; i++) {
				if (CFGetTypeID(keys[i]) == CFStringGetTypeID() &&
				    CFStringGetCString(keys[i], extra[n - OUTPUTS], sizeof(extra[0]), kCFStringEncodingUTF8)) {
					names[n] = extra[n - OUTPUTS];
					n++;
				}
			}
			free(keys);
		}
	}
	d = oneios_camera_node_colour_info(names, n);
	return d != NULL ? d : learned_colour_copy();
}

/* Tags pb with the colour learned for output (true), or leaves it (false: the caller's defaults apply). */
static bool
tag_learned_colour(CVPixelBufferRef pb, const char *output)
{
	CFStringRef name = CFStringCreateWithCString(NULL, output, kCFStringEncodingUTF8);
	CFDictionaryRef a = NULL;

	pthread_mutex_lock(&colour_lock);
	if (learned_colour != NULL && name != NULL) {
		a = CFDictionaryGetValue(learned_colour, name);
		if (a != NULL) {
			CFRetain(a);
		}
	}
	pthread_mutex_unlock(&colour_lock);
	if (name != NULL) {
		CFRelease(name);
	}
	if (a == NULL) {
		return false;
	}
	CVBufferSetAttachments(pb, a, kCVAttachmentMode_ShouldPropagate);
	CFRelease(a);
	return true;
}

static CFMutableDictionaryRef
make_metadata_feature_cfg(int width, int height, uint32_t pf)
{
	CFMutableDictionaryRef d = new_dict();

	put(d, "Width", number_i(width));
	put(d, "Height", number_i(height));
	put(d, "PixelFormat", number_i((int)pf));
	put(d, "BufferPoolBytesPerRowAlignmentRequirement", number_i(64));
	put(d, "BufferPoolPlaneAlignmentRequirement", number_i(64));
	return d;
}

/* Default VideoOutputConfigurations["Metadata"] dictionary matching H16ISP CopyMetadataOutputFeatureConfiguration. */
static CFMutableDictionaryRef
default_metadata_config(void)
{
	static const char *const thumb_keys[] = {
		"LTMThumbnailConfiguration", "PreLTMThumbnailConfiguration", "PostColorProcessingThumbnailConfiguration",
	};
	static const char *const mask_keys[] = {
		"HumanFullBodiesMaskConfiguration", "HumanHairMaskConfiguration", "HumanSkinsMaskConfiguration",
		"SkyMaskConfiguration", "FocusSegmentationMaskConfiguration", "LightSourceMaskConfiguration",
		"WeightSegmentMapConfiguration",
	};
	CFMutableDictionaryRef m = new_dict();

	for (size_t i = 0; i < sizeof(thumb_keys) / sizeof(thumb_keys[0]); i++) {
		put(m, thumb_keys[i], make_metadata_feature_cfg(512, 384, PF_420F));
	}
	for (size_t i = 0; i < sizeof(mask_keys) / sizeof(mask_keys[0]); i++) {
		put(m, mask_keys[i], make_metadata_feature_cfg(512, 384, PF_L008));
	}
	return m;
}

static void
copy_dict_entry(const void *key, const void *value, void *context)
{
	CFDictionarySetValue((CFMutableDictionaryRef)context, key, value);
}

/*
 * Merges a caller-supplied VideoOutputConfigurations["Metadata"] update into `dst`, keeping prior feature
 * configurations and filling in default Width/Height/PixelFormat/alignment keys when the caller omits them
 * (BWMultiStreamCameraSourceNode reads back LTMThumbnailConfiguration and *MaskConfiguration immediately after set).
 */
static void
merge_metadata_config(CFMutableDictionaryRef dst, CFDictionaryRef src)
{
	CFIndex n = CFDictionaryGetCount(src);
	const void **keys = calloc((size_t)n + 1, sizeof(void *));
	const void **values = calloc((size_t)n + 1, sizeof(void *));

	if (keys == NULL || values == NULL) {
		free(keys);
		free(values);
		return;
	}
	CFDictionaryGetKeysAndValues(src, keys, values);
	for (CFIndex i = 0; i < n; i++) {
		CFStringRef k = keys[i];
		CFTypeRef v = values[i];

		if (CFGetTypeID(k) == CFStringGetTypeID() && v != NULL && CFGetTypeID(v) == CFDictionaryGetTypeID() &&
		    (is_thumbnail_config_key(k) || is_mask_config_key(k))) {
			CFTypeRef prev = CFDictionaryGetValue(dst, k);
			CFMutableDictionaryRef merged = prev != NULL && CFGetTypeID(prev) == CFDictionaryGetTypeID() ?
			    CFDictionaryCreateMutableCopy(NULL, 0, prev) :
			    make_metadata_feature_cfg(512, 384, is_mask_config_key(k) ? PF_L008 : PF_420F);

			CFDictionaryApplyFunction(v, copy_dict_entry, merged);
			if (!CFDictionaryContainsKey(merged, CFSTR("Width"))) {
				put(merged, "Width", number_i(512));
			}
			if (!CFDictionaryContainsKey(merged, CFSTR("Height"))) {
				put(merged, "Height", number_i(384));
			}
			if (!CFDictionaryContainsKey(merged, CFSTR("PixelFormat"))) {
				put(merged, "PixelFormat", number_i((int)(is_mask_config_key(k) ? PF_L008 : PF_420F)));
			}
			if (!CFDictionaryContainsKey(merged, CFSTR("BufferPoolBytesPerRowAlignmentRequirement"))) {
				put(merged, "BufferPoolBytesPerRowAlignmentRequirement", number_i(64));
			}
			if (!CFDictionaryContainsKey(merged, CFSTR("BufferPoolPlaneAlignmentRequirement"))) {
				put(merged, "BufferPoolPlaneAlignmentRequirement", number_i(64));
			}
			CFDictionarySetValue(dst, k, merged);
			CFRelease(merged);
		} else if (v != NULL) {
			CFDictionarySetValue(dst, k, v);
		}
	}
	free(keys);
	free(values);
}

/*
 * Opens a transient camera reader to send ONEIOS_CAMERA_TORCH.
 * When `iokit_only` is true, succeeds only over AppleH9CamInUserClient (where the kernel handles torch
 * lock-free without acquiring d.open) and returns -EBUSY on non-IOKit /dev or host stand-in paths so the
 * caller serializes through lifecycle_lock instead.
 */
static int
send_torch_transient(uint32_t role, uint32_t level_milli, bool iokit_only)
{
#ifndef ONEIOS_CAMERA_IOKIT
	if (iokit_only) {
		return -EBUSY;
	}
#endif
	oneios_camera_reader tmp;
	int e = oneios_camera_reader_open(&tmp, NULL);

	if (e != 0) {
		return e;
	}
	if (iokit_only && tmp.connect == 0) {
		oneios_camera_reader_close(&tmp);
		return -EBUSY;
	}
	e = oneios_camera_reader_set_torch(&tmp, role, level_milli);
	oneios_camera_reader_close(&tmp);
	return e;
}

/*
 * Applies a torch brightness request (0 = off, 1..=1000 = on) to the host bridge via the kernel camera driver.
 * First attempts a lock-free IOKit torch call WITHOUT taking lifecycle_lock: AppleH9CamInUserClient handles
 * ONEIOS_CAMERA_TORCH via oneios_camera_session_torch() without d.open, preventing a cameracaptured /
 * Control Center deadlock when another stream is open or stuck stopping in stream_stop_locked -> pthread_join.
 * Only falls back to lifecycle_lock (queuing onto the running hub or using a non-IOKit transient reader) on -EBUSY.
 */
static void
stream_apply_torch(struct stream *s, uint32_t level_milli)
{
	static bool said_unsupported;
	uint32_t role = s->camera->role;
	int e;

	if (level_milli > 1000u) {
		level_milli = 1000u;
	}
	e = send_torch_transient(role, level_milli, true);
	if (e == -EBUSY) {
		pthread_mutex_lock(&lifecycle_lock);
		if (atomic_load(&hub_running)) {
			atomic_store(&pending_torch_role, role);
			atomic_store(&pending_torch_milli, level_milli);
			atomic_store(&pending_torch_dirty, true);
			pthread_mutex_unlock(&lifecycle_lock);
			return;
		}
		e = send_torch_transient(role, level_milli, false);
		pthread_mutex_unlock(&lifecycle_lock);
	}
	if (e == 0) {
		oneios_camera_say("stream %s: torch %u/1000", s->camera->name, level_milli);
	} else if (e == -EINVAL) {
		if (!said_unsupported) {
			said_unsupported = true;
			oneios_camera_say("stream %s: torch command not supported by running kernel (EINVAL)", s->camera->name);
		}
	} else {
		oneios_camera_say("stream %s: torch %u/1000 failed: %s", s->camera->name, level_milli, strerror(-e));
	}
}

/* A lens's secondary configuration before CMCapture sets one: streaming at the primary's rate, no time machine. */
static CFDictionaryRef
secondary_config_default(CFStringRef key)
{
	CFMutableDictionaryRef d = new_dict();
	CFNumberRef one = number_i(1);

	CFDictionarySetValue(d, CFSTR("FrameSkippingEnabled"), kCFBooleanFalse);
	CFDictionarySetValue(d, key_is(key, "SynchronizedStreamsSlaveConfiguration") ? CFSTR("MasterToSlaveFrameRateRatio") :
	    CFSTR("PrimaryToSecondaryFrameRateRatio"), one);
	CFDictionarySetValue(d, CFSTR("StreamingOutputsEnabled"), kCFBooleanTrue);
	CFDictionarySetValue(d, CFSTR("TimeMachineEnabled"), kCFBooleanFalse);
	CFRelease(one);
	return d;
}

/*
 * How many frames a secondary lens is given one of, from its secondary configuration (the hub; zm10 2026-12-10): every
 * frame unless CMCapture enabled FrameSkippingEnabled, then one in PrimaryToSecondaryFrameRateRatio (MasterToSlave... on
 * older names). The hub gave a secondary lens one frame in ten (V54's NominalSlaveFrameRate) while the configuration
 * answered (secondary_config_default) said every frame. (The Triple preview's black screen was the frames' missing
 * SynchronizedStreamsCaptureID, frame_metadata.)
 */
static unsigned
secondary_every_of(CFTypeRef config)
{
	CFTypeRef skip, ratio;
	double n;

	if (config == NULL || CFGetTypeID(config) != CFDictionaryGetTypeID()) {
		return 1;
	}
	skip = CFDictionaryGetValue(config, CFSTR("FrameSkippingEnabled"));
	if (skip == NULL || !(CFGetTypeID(skip) == CFBooleanGetTypeID() ? CFBooleanGetValue(skip) : number_of(skip, 0) != 0)) {
		return 1;
	}
	ratio = CFDictionaryGetValue(config, CFSTR("PrimaryToSecondaryFrameRateRatio"));
	if (ratio == NULL) {
		ratio = CFDictionaryGetValue(config, CFSTR("MasterToSlaveFrameRateRatio"));
	}
	n = number_of(ratio, 1);
	return n >= 1 && n <= 60 ? (unsigned)n : 1;
}

static OSStatus
stream_copy_property(CMBaseObjRef o, CFStringRef key, CFAllocatorRef allocator, void *out)
{
	struct stream *s = stream_of(o);
	CFTypeRef value = NULL;

	(void)allocator;
	if (key_is(key, "PortType")) {
		value = CFRetain(s->port);
	} else if (key_is(key, "ModuleInfo")) {
		/* CMCapture reads sensorID (+[FigCaptureCameraParameters sensorIDStringFromModuleInfo:]: "0x%04x" of
		 * kFigCapturePropertyValue_SensorID) to locate tuning tables, and FigMotionProcessingUtilities.c:1893
		 * (GetFocalLengthParametersFromArrayUsingModuleInfo, called from BWFigVideoCaptureStream init ->
		 * FigMotionGetGravityFactor) asserts lensIDcf && actuatorIDcf && integratorIDcf (else err=-12783, aborting
		 * graph build and spinning Camera.app in session recovery). Passing 0 for the module IDs satisfied the assert
		 * and lets FigMotionGetGravityFactor fall back to the default FocalLengthCharacterization entry.
		 *
		 * Phone 2026-12-03/04 (out/session-logs/2026-12-04-owner-new): with all-zeros the characterization lookup
		 * walked CMCapture's FocalLengthCharacterization array for LensID 0, found no lens-module entry for it, and
		 * the coefficients walker asserted "value && ( CFNumberGetTypeID() == CFGetTypeID( value ) )" at
		 * FigMotionProcessingUtilities.c:1860 (err=-12783 twice per graph build, once at :1756 in
		 * FigMotionGetCameraCharacterizationData) -> BWMultiStreamCameraSourceNode.m:1777 err=-12780 -> the session
		 * tore the graph down and recovered, forever; the Camera app stayed black. The IDs are the stream's real
		 * sensor ID now (CameraSetup.plist DefaultSensorIDs: PortTypeBack 0x0903, PortTypeFrontSuperWide 0x0914),
		 * equal above the first hex digit as CMCapture's IDsEqualAboveFirstHexDigit compares them, so V54's own
		 * characterization entries match; the same values are answered in FocalLengthCharacterization (below). */
		/* ModuleFocusID must be nonzero alongside ModuleActuatorID: FigMotionGetCameraCharacterizationData
		 * (24B156 CMCapture 0x1b063e0d8..0x1b063e184) branches on ModuleFocusID != 0 && ModuleActuatorID != 0
		 * to select GetFocalLengthParametersFromArrayUsingModuleInfo (which reads V54 CameraSetup.plist's
		 * LensCoefficients/GravityFactor table and falls back cleanly to entry [0]). With ModuleFocusID == 0
		 * it fell through to the legacy fixed-focus GetFocalLengthParametersFromArrayUsingModuleLensID and
		 * asserted "value && ( CFNumberGetTypeID() == CFGetTypeID( value ) )" at FigMotionProcessingUtilities.c:1860
		 * (err=-12783 on every graph build in boot12). */
		static const char *const module_names[5] = {
			"ModuleLensID", "ModuleActuatorID", "ModuleIntegratorID", "ModuleFocusID", "ModuleIRFilterID"
		};
		CFMutableDictionaryRef m = new_dict();
		CFNumberRef id = number_i(s->sensor_id);
		CFNumberRef focus_id = number_i(1);
		CFNumberRef zero = number_i(0);

		CFDictionarySetValue(m, md_sensor_id != NULL ? md_sensor_id : CFSTR("sensorID"), id);
		for (int i = 0; i < 3; i++) {
			CFStringRef k = md_module_keys[i] != NULL ? CFRetain(md_module_keys[i]) :
			    CFStringCreateWithCString(NULL, module_names[i], kCFStringEncodingUTF8);

			CFDictionarySetValue(m, k, id);
			CFRelease(k);
		}
		{
			CFStringRef k3 = md_module_keys[3] != NULL ? CFRetain(md_module_keys[3]) :
			    CFStringCreateWithCString(NULL, module_names[3], kCFStringEncodingUTF8);
			CFStringRef k4 = md_module_keys[4] != NULL ? CFRetain(md_module_keys[4]) :
			    CFStringCreateWithCString(NULL, module_names[4], kCFStringEncodingUTF8);

			CFDictionarySetValue(m, k3, focus_id);
			CFDictionarySetValue(m, k4, zero);
			CFRelease(k3);
			CFRelease(k4);
		}
		CFRelease(zero);
		CFRelease(focus_id);
		CFRelease(id);
		value = m;
	} else if (key_is(key, "WhiteBalanceGain")) {
		/* { RedGain, GreenGain, BlueGain }, integers with 12 fraction bits (oneios_camera_formats.h): 1 each, the phone's
		 * picture comes white-balanced */
		static const char *const names[3] = { "RedGain", "GreenGain", "BlueGain" };
		CFMutableDictionaryRef g = new_dict();
		CFNumberRef one = number_i(OCF_WB_GAIN_ONE);

		for (int i = 0; i < 3; i++) {
			CFStringRef k = wb_keys[i] != NULL ? CFRetain(wb_keys[i]) : CFStringCreateWithCString(NULL, names[i], kCFStringEncodingUTF8);

			CFDictionarySetValue(g, k, one);
			CFRelease(k);
		}
		CFRelease(one);
		value = g;
	} else if (key_is(key, "UniqueID") || key_is(key, "ModelID")) {
		value = CFStringCreateWithCString(NULL, s->camera->unique_id, kCFStringEncodingUTF8);
	} else if (key_is(key, "NonLocalizedName") || key_is(key, "LocalizedName")) {
		value = CFStringCreateWithCString(NULL, s->camera->name, kCFStringEncodingUTF8);
	} else if (key_is(key, "Manufacturer")) {
		value = CFRetain(CFSTR("Apple Inc."));
	} else if (key_is(key, "SupportedFormatsArray")) {
		value = CFRetain(s->formats);
	} else if (key_is(key, "FormatIndex")) {
		value = number_i(s->format_index);
	} else if (key_is(key, "MinimumFrameRate")) {
		value = number_f(s->min_fps);
	} else if (key_is(key, "MaximumFrameRate") || key_is(key, "MaximumAllowedFrameRate")) {
		value = number_f(s->max_fps);
	} else if (key_is(key, "Clock")) {
		value = CFRetain(CMClockGetHostTimeClock());
	} else if (key_is(key, "TorchLevel")) {
		if (!s->camera->front) {
			value = number_f((double)atomic_load(&global_torch_milli) / 1000.0);
		} else {
			pthread_mutex_lock(&s->lock);
			value = number_f(s->torch_level);
			pthread_mutex_unlock(&s->lock);
		}
	} else if (key_is(key, "TorchActive")) {
		if (!s->camera->front) {
			value = CFRetain(atomic_load(&global_torch_milli) > 0u ? kCFBooleanTrue : kCFBooleanFalse);
		} else {
			pthread_mutex_lock(&s->lock);
			value = CFRetain(s->torch_level > 0.0 ? kCFBooleanTrue : kCFBooleanFalse);
			pthread_mutex_unlock(&s->lock);
		}
	} else if (key_is(key, "TorchOverheated")) {
		value = CFRetain(kCFBooleanFalse);
	} else if (key_is(key, "TorchBeamWidth")) {
		pthread_mutex_lock(&s->lock);
		value = number_f(s->torch_beam_width);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "ExposureBias")) {
		value = number_f(0);
	} else if (key_is(key, "VideoOutputConfigurations") || key_is(key, "VideoOutputsEnabled")) {
		/* Read back by the graph while it builds (HakiOS: a failed read tears the graph down). Includes both
		 * rendered video outputs (PrimaryScaler/SecondaryScaler/StillImage/IntermediateTap) and extra outputs
		 * such as Metadata (LTMThumbnailConfiguration, semantic mask configurations). */
		bool configs = key_is(key, "VideoOutputConfigurations");
		CFMutableDictionaryRef d = new_dict();

		pthread_mutex_lock(&s->lock);
		if (configs && s->extra_configs != NULL) {
			CFDictionaryApplyFunction(s->extra_configs, copy_dict_entry, d);
		} else if (!configs && s->extra_enabled != NULL) {
			CFDictionaryApplyFunction(s->extra_enabled, copy_dict_entry, d);
		}
		for (int i = 0; i < OUTPUTS; i++) {
			CFStringRef name = CFStringCreateWithCString(NULL, output_names[i], kCFStringEncodingUTF8);

			if (configs && s->out[i].config != NULL) {
				CFDictionarySetValue(d, name, s->out[i].config);
			} else if (!configs) {
				CFDictionarySetValue(d, name, s->out[i].enabled ? kCFBooleanTrue : kCFBooleanFalse);
			}
			CFRelease(name);
		}
		pthread_mutex_unlock(&s->lock);
		value = d;
	} else if (key_is(key, "VideoOutputsColorInfo")) {
		pthread_mutex_lock(&s->lock);
		value = s->colour_info != NULL ? CFRetain(s->colour_info) : NULL;
		if (value == NULL) {
			value = node_colour_info(s);
		}
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "SupportedPropertiesDictionary")) {
		value = CFRetain(s->supported);
	} else if (key_is(key, "FocalLength")) {
		value = number_f(s->camera->focal_length);
	} else if (key_is(key, "LensFNumber")) {
		value = number_f(s->camera->f_number);
	} else if (key_is(key, "CameraViewMatrix") && front_view_matrix(s->camera)) {
		value = identity_view_matrix();
	} else if (key_is(key, "PixelSize")) {
		value = number_f(s->camera->pixel_size);     /* required by the graph (HakiOS) */
	} else if (key_is(key, "MaxZoomFactor")) {
		value = number_f(8);
	} else if (key_is(key, "ZoomFactor")) {
		value = number_f(s->zoom);
	} else if (key_is(key, "SupportedColorSpaces")) {
		CFNumberRef srgb = number_i(0);

		value = CFArrayCreate(NULL, (const void **)&srgb, 1, &kCFTypeArrayCallBacks);
		CFRelease(srgb);
	} else if (key_is(key, "ColorSpace") || key_is(key, "DeviceOrientation")) {
		value = number_i(0);
	} else if (key_is(key, "FlashMode")) {
		pthread_mutex_lock(&s->lock);
		value = number_i(s->flash_mode);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "LowCurrentTorchEnabled")) {
		pthread_mutex_lock(&s->lock);
		value = CFRetain(s->low_current_torch ? kCFBooleanTrue : kCFBooleanFalse);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "HighCurrentTorchEnabled")) {
		pthread_mutex_lock(&s->lock);
		value = CFRetain(s->high_current_torch ? kCFBooleanTrue : kCFBooleanFalse);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "FaceDetectionConfiguration")) {
		value = new_dict();
	} else if (key_is(key, "HasAutoFocusPositionSensor") || key_is(key, "DeferAdditionOfAttachments") ||
	    key_is(key, "LTMThumbnailMetadataEnabled") || key_is(key, "DeliverLTMThumbnailMetadataOnStreamingOutputs")) {
		value = CFRetain(kCFBooleanFalse);
	} else if (key_is(key, "SensorRawOutputBufferPoolRequirements")) {
		pthread_mutex_lock(&s->lock);
		value = raw_pool_requirements(s);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements")) {
		/* BWFigVideoCaptureDevice _copyActiveNondisruptiveSwitchingSensorRawBufferPoolRequirements (24B156
		 * CMCapture 0x1b0651e10..0x1b0651fb0) fast-enumerates this property as an NSArray<NSDictionary *> and
		 * subscripts each entry with the 6 CoreVideo keys; returning a bare CFDictionary causes an uncaught
		 * -[__NSCFConstantString objectForKeyedSubscript:] NSInvalidArgumentException -> SIGABRT. */
		CFDictionaryRef req;

		pthread_mutex_lock(&s->lock);
		req = raw_pool_requirements(s);
		pthread_mutex_unlock(&s->lock);
		value = CFArrayCreate(NULL, (const void **)&req, 1, &kCFTypeArrayCallBacks);
		CFRelease(req);
	} else if (key_is(key, "SensorRawOutputBufferPool")) {
		pthread_mutex_lock(&s->lock);
		value = s->raw_pool != NULL ? CFRetain(s->raw_pool) : NULL;
		pthread_mutex_unlock(&s->lock);
		if (value == NULL) {
			return ERR_NOT_AVAILABLE;
		}
	} else if (key_is(key, "SensorRawOutputBufferPools")) {
		pthread_mutex_lock(&s->lock);
		value = s->raw_pools != NULL ? CFRetain(s->raw_pools) : new_dict();
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "SensorRawOutputRetainedBufferCount")) {
		pthread_mutex_lock(&s->lock);
		value = number_i(s->raw_retained_count);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "SensorRawOutputRetainedBufferCounts")) {
		pthread_mutex_lock(&s->lock);
		value = s->raw_retained_counts != NULL ? CFRetain(s->raw_retained_counts) : new_dict();
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "MaximumFrameRateForSensorRawOutputBufferPoolRequirements")) {
		pthread_mutex_lock(&s->lock);
		value = number_f(s->raw_pool_max_fps > 0 ? s->raw_pool_max_fps : s->max_fps);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "SceneClassifierVersion")) {
		pthread_mutex_lock(&s->lock);
		value = number_i(s->scene_classifier_version);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "SynchronizedStreamsSecondaryStreamConfiguration") ||
	    key_is(key, "SynchronizedStreamsSlaveConfiguration")) {
		pthread_mutex_lock(&s->lock);
		value = s->secondary_config != NULL ? CFRetain(s->secondary_config) : secondary_config_default(key);
		pthread_mutex_unlock(&s->lock);
	} else if (key_is(key, "SynchronizedStreamsIsSynchronizationSource")) {
		CMBaseObjRef master = atomic_load(&lens_master);

		value = CFRetain(master == o || (master == NULL && s->camera->lens == LENS_WIDE) ? kCFBooleanTrue : kCFBooleanFalse);
	} else if (key_is(key, "SynchronizedStreamsBaseZoomFactorRelativeToSynchronizationSource")) {
		CMBaseObjRef master = atomic_load(&lens_master);
		double source = lens_base(master != NULL ? stream_of(master)->camera->lens : LENS_WIDE);

		value = number_f(source > 0 ? lens_base(s->camera->lens) / source : 1);
	} else if (key_is(key, "SynchronizedStreamsLensOcclusionDetectionEnabled")) {
		value = CFRetain(kCFBooleanFalse);
	} else if (key_is(key, "DecouplePrimaryScalerFromStreaming")) {
		value = CFRetain(s->primary_decoupled ? kCFBooleanTrue : kCFBooleanFalse);
	} else if (key_is(key, "SensorDimensions")) {
		/* the physical sensor: the largest SensorWidth x SensorHeight of the lens's formats */
		static CFStringRef width_key, height_key;
		CFMutableDictionaryRef d = new_dict();
		int w = 0, h = 0;

		if (width_key == NULL) {
			CFStringRef wk = symbol_string("kFigCapturePropertyValue_width");
			CFStringRef hk = symbol_string("kFigCapturePropertyValue_height");

			width_key = wk != NULL ? wk : CFSTR("width");
			height_key = hk != NULL ? hk : CFSTR("height");
		}
		for (CFIndex i = 0; i < CFArrayGetCount(s->formats); i++) {
			CFDictionaryRef f = CFArrayGetValueAtIndex(s->formats, i);
			int fw = int_at(f, "SensorWidth"), fh = int_at(f, "SensorHeight");

			if ((int64_t)fw * fh > (int64_t)w * h) {
				w = fw;
				h = fh;
			}
		}
		CFNumberRef nw = number_i(w), nh = number_i(h);

		CFDictionarySetValue(d, width_key, nw);
		CFDictionarySetValue(d, height_key, nh);
		CFRelease(nw);
		CFRelease(nh);
		value = d;
	} else if (key_is(key, "OpticalCenter")) {
		/* As a CGPoint dictionary ({X, Y}) in the active format's sensor pixels: the middle of the sensor plus one
		 * pixel of the physical sensor (SensorDimensions) right and down, the same for every lens (zm98, 2026-12-11).
		 * -[BWFigVideoCaptureStream _recomputeOpticalCenterOffsets] makes the offset from the middle; the exact middle
		 * (an offset of 0) made -[BWMultiStreamCameraSourceNode _bravoShiftMitigationCropOffset:...] assert
		 * "! __CGPointEqualToPoint( widerOpticalCenterOffset, CGPointZero )" (:15030, and narrower :15031) on every
		 * frame of a video (1714 lines in zm98). The HAL's frames are centred and corrected, so the true offset is
		 * not known here; one physical pixel for each lens leaves the lenses' difference, which the mitigation crop
		 * follows, at 0. oneios-camera-optical-centre=0: the exact middle again (rollback). */
		static int centre_exact = -1;
		CFDictionaryRef f = s->format_index >= 0 && s->format_index < CFArrayGetCount(s->formats) ?
		    CFArrayGetValueAtIndex(s->formats, s->format_index) : NULL;
		CFMutableDictionaryRef d = new_dict();
		int aw = int_at(f, "SensorWidth"), ah = int_at(f, "SensorHeight"), pw = 0, ph = 0;
		double dx = 0, dy = 0;

		if (centre_exact < 0) {
			centre_exact = oneios_camera_boot_arg("oneios-camera-optical-centre=0") ? 1 : 0;
		}
		for (CFIndex i = 0; i < CFArrayGetCount(s->formats); i++) {
			CFDictionaryRef g = CFArrayGetValueAtIndex(s->formats, i);
			int gw = int_at(g, "SensorWidth"), gh = int_at(g, "SensorHeight");

			if ((int64_t)gw * gh > (int64_t)pw * ph) {
				pw = gw;
				ph = gh;
			}
		}
		if (!centre_exact) {
			ocf_optical_centre_offset(aw, ah, pw, ph, &dx, &dy);
		}
		put(d, "X", number_f(aw / 2.0 + dx));
		put(d, "Y", number_f(ah / 2.0 + dy));
		value = d;
	} else {
		say_once("stream: no answer for", key, NULL);
		return ERR_NOT_AVAILABLE;
	}
	*(CFTypeRef *)out = value;
	return 0;
}

/*
 * The bias of Smart HDR's EV- frame of ours (README "The photograph's EV- frame", zm57: CMCapture planned the bracket
 * all EV0 and NRF's UB fusion failed "EVM frame is missing"), in milli-EV: -2000 (a quarter of the AE's exposure time),
 * oneios-camera-hdr-ev=-1 or -3 for -1000 or -3000; 0 with oneios-camera-hdr-evm=0 (the rollback: no EV- frame).
 */
static int32_t
hdr_evm_bias(void)
{
	static int32_t bias = 1;

	if (bias == 1) {
		bias = oneios_camera_boot_arg("oneios-camera-hdr-evm=0") ? 0 :
		       oneios_camera_boot_arg("oneios-camera-hdr-ev=-1") ? -1000 :
		       oneios_camera_boot_arg("oneios-camera-hdr-ev=-3") ? -3000 : OCF_EVM_BIAS_DEFAULT;
		oneios_camera_say("photographs: %s", bias == 0 ? "no EV- frame of ours (oneios-camera-hdr-evm=0)" :
		    bias == -1000 ? "an EV- frame at -1 EV when CMCapture asks none (oneios-camera-hdr-ev=-1)" :
		    bias == -3000 ? "an EV- frame at -3 EV when CMCapture asks none (oneios-camera-hdr-ev=-3)" :
		    "an EV- frame at -2 EV when CMCapture asks none");
	}
	return bias;
}

/*
 * A frame parameter of StillImageCaptureNow (a dictionary): its value for the CMCaptureCore key SYMBOL (the literal
 * FALLBACK when the symbol is not found).
 */
static CFTypeRef
frame_param(CFTypeRef params, const char *symbol, const char *fallback)
{
	CFStringRef k = symbol_string(symbol);
	CFTypeRef v;

	if (params == NULL || CFGetTypeID(params) != CFDictionaryGetTypeID()) {
		return NULL;
	}
	if (k != NULL && (v = CFDictionaryGetValue(params, k)) != NULL) {
		return v;
	}
	k = CFStringCreateWithCString(NULL, fallback, kCFStringEncodingUTF8);
	v = k != NULL ? CFDictionaryGetValue(params, k) : NULL;
	if (k != NULL) {
		CFRelease(k);
	}
	return v;
}

static CFNumberRef number_f32(float v);

/*
 * CMCapture's own bracket with Smart HDR's EV- frame (README "The photograph's EV- frame", zm63). The frame metadata's
 * RequestedExposureBias that NRF reads is not ours: _BWAddStillImageCaptureFrameMetadataToSampleBuffer (CMCapture,
 * from -[BWFigVideoCaptureStream _handleStillImageSampleBuffer:withError:cachedStreamingBuffer:]) sets it on every
 * bracket frame from the frame's MainExposureBias in -[BWStillImageCaptureStreamSettings unifiedBracketedCaptureParams],
 * with the EV- flag of the frame's StillImageCaptureFrameFlags, so zm63's frame 4 reached NRF as EV0 ("EVM frame is
 * missing"). BRACKET is that array: the answer is a copy (+1) whose frame *AT (the one ocf_still_evm picks: the last of
 * the StillImage frames, when CMCapture asked none below 0) says MainExposureBias = the EV- bias of ours, or NULL to
 * keep BRACKET (no EV- frame of ours: oneios-camera-hdr-evm=0, CMCapture's own EV- frame, a bracket of one).
 */
int32_t
oneios_camera_hdr_evm_bias(void)
{
	return hdr_evm_bias();
}

const void *
oneios_camera_bracket_with_evm(const void *array, int *at)
{
	CFArrayRef bracket = (CFArrayRef)array;
	struct ocf_still_frame plan[OCF_STILL_FRAMES_MAX];
	bool on_streaming[OCF_STILL_FRAMES_MAX];
	int32_t bias[OCF_STILL_FRAMES_MAX];
	int32_t want = hdr_evm_bias();
	CFIndex count;
	CFStringRef key;
	CFMutableArrayRef copy;
	CFMutableDictionaryRef frame;
	CFNumberRef value;
	unsigned n;
	int i;

	*at = -1;
	if (want >= 0 || bracket == NULL || CFGetTypeID(bracket) != CFArrayGetTypeID()) {
		return NULL;
	}
	count = CFArrayGetCount(bracket);
	if (count < 2 || count > OCF_STILL_FRAMES_MAX) {
		return NULL;
	}
	for (CFIndex k = 0; k < count; k++) {
		CFTypeRef f = CFArrayGetValueAtIndex(bracket, k);

		if (f == NULL || CFGetTypeID(f) != CFDictionaryGetTypeID()) {
			return NULL;
		}
		on_streaming[k] = number_of(frame_param(f, "kFigCaptureStreamStillImageCaptureNow_FrameParam_DeliverOnStreamingOutputs",
		    "DeliverOnStreamingOutputs"), 0) != 0;
		bias[k] = (int32_t)lround(1000.0 * number_of(frame_param(f,
		    "kFigCaptureStreamStillImageCaptureNow_FrameParam_MainExposureBias", "MainExposureBias"), 0));
	}
	n = ocf_still_plan(false, false, (unsigned)count, on_streaming, NULL, bias, plan, OCF_STILL_FRAMES_MAX);
	i = ocf_still_evm(plan, n, want);    /* no pre-bracket frame: the plan's index is the bracket's */
	if (i < 0 || i >= count) {
		return NULL;
	}
	key = symbol_string("kFigCaptureStreamStillImageCaptureNow_FrameParam_MainExposureBias");
	if (key == NULL) {
		key = CFSTR("MainExposureBias");
	}
	copy = CFArrayCreateMutableCopy(NULL, 0, bracket);
	frame = CFDictionaryCreateMutableCopy(NULL, 0, CFArrayGetValueAtIndex(bracket, i));
	value = number_f32((float)want / 1000.0f);
	if (copy == NULL || frame == NULL || value == NULL) {
		if (copy != NULL) {
			CFRelease(copy);
		}
		if (frame != NULL) {
			CFRelease(frame);
		}
		if (value != NULL) {
			CFRelease(value);
		}
		return NULL;
	}
	CFDictionarySetValue(frame, key, value);
	CFArraySetValueAtIndex(copy, i, frame);
	CFRelease(value);
	CFRelease(frame);
	*at = i;
	return copy;
}

/*
 * The frames StillImageCaptureNow's VALUE asks for (ocf_still_plan; README "The photograph's bracket"). OUTPUTS (LEN
 * bytes) gets each bracket frame's EnabledOutputs ("-" when it has none: the StillImage output) and *RAW_ONLY the count
 * of frames asked on the sensor-RAW output only (EnabledOutputs without bit 1, the YUV one): CMCapture discards a YUV
 * frame given for them (README "The photograph's bracket in YUV").
 */
static unsigned
still_plan_of(CFTypeRef value, struct ocf_still_frame *plan, char *outputs, size_t len, unsigned *raw_only)
{
	CFTypeRef pre = NULL, bracket = NULL;
	bool on_streaming[OCF_STILL_FRAMES_MAX] = { false };
	int32_t exposure[OCF_STILL_FRAMES_MAX];
	int32_t bias[OCF_STILL_FRAMES_MAX];
	unsigned n_bracket = 0;
	size_t used = 0;

	outputs[0] = '\0';
	*raw_only = 0;

	if (value != NULL && CFGetTypeID(value) == CFDictionaryGetTypeID()) {
		pre = CFDictionaryGetValue(value, CFSTR("PreBracketFrameCaptureParams"));
		bracket = CFDictionaryGetValue(value, CFSTR("UnifiedBracketedCaptureParams"));
	}
	if (bracket != NULL && CFGetTypeID(bracket) == CFArrayGetTypeID()) {
		for (CFIndex i = 0; i < CFArrayGetCount(bracket) && n_bracket < OCF_STILL_FRAMES_MAX; i++) {
			CFTypeRef f = CFArrayGetValueAtIndex(bracket, i);
			CFTypeRef type = frame_param(f, "kFigCaptureStreamUnifiedBracketedCapture_FrameParam_ExposureType",
			    "ExposureType");
			CFTypeRef enabled = frame_param(f, "kFigCaptureStreamStillImageCaptureNow_FrameParam_EnabledOutputs",
			    "EnabledOutputs");
			int64_t mask = enabled != NULL && CFGetTypeID(enabled) == CFNumberGetTypeID() ?
			    (int64_t)number_of(enabled, -1) : -1;
			int w;

			if (mask >= 0 && (mask & 2) == 0) {
				(*raw_only)++;
			}
			w = mask >= 0 ? snprintf(outputs + used, len - used, "%s%lld", used ? "," : "", (long long)mask) :
			                snprintf(outputs + used, len - used, "%s-", used ? "," : "");
			used = w > 0 && (size_t)w < len - used ? used + (size_t)w : len - 1;

			on_streaming[n_bracket] = number_of(frame_param(f,
			    "kFigCaptureStreamStillImageCaptureNow_FrameParam_DeliverOnStreamingOutputs", "DeliverOnStreamingOutputs"),
			    0) != 0;
			exposure[n_bracket] = type != NULL && CFGetTypeID(type) == CFNumberGetTypeID() ? (int32_t)number_of(type, -1) : -1;
			/* the frame's exposure bias in EV (Smart HDR's EV- frame), in milli-EV */
			bias[n_bracket] = (int32_t)lround(1000.0 * number_of(frame_param(f,
			    "kFigCaptureStreamStillImageCaptureNow_FrameParam_MainExposureBias", "MainExposureBias"), 0));
			n_bracket++;
		}
	}
	return ocf_still_plan(pre != NULL, number_of(frame_param(pre,
	    "kFigCaptureStreamStillImageCaptureNow_FrameParam_DeliverOnStreamingOutputs", "DeliverOnStreamingOutputs"), 0) != 0,
	    n_bracket, on_streaming, exposure, bias, plan, OCF_STILL_FRAMES_MAX);
}

static OSStatus
stream_set_property(CMBaseObjRef o, CFStringRef key, CFTypeRef value)
{
	struct stream *s = stream_of(o);

	if (key_is(key, "FormatIndex")) {
		int64_t i = (int64_t)number_of(value, -1);

		if (i < 0 || i >= CFArrayGetCount(s->formats)) {
			return ERR_PARAM;
		}
		s->format_index = (int)i;
		oneios_camera_say("stream %s: format %lld", s->camera->name, (long long)i);
		hub_follow(o);
		return 0;
	}
	if (key_is(key, "ZoomFactor")) {
		double zoom = number_of(value, 1);

		s->zoom = zoom < 1 ? 1 : zoom > 8 ? 8 : zoom;
		{
			CMBaseObjRef master = atomic_load(&lens_master);

			/* the stream in use (a group's master, or any back lens without a group) sets the HAL's zoom */
			if (master == NULL || master == o) {
				lens_zoom_send(s, stream_lens_zoom(s), "ZoomFactor");
			}
			stream_zoom_say(s);
		}
		return 0;
	}
	if (key_is(key, "MinimumFrameRate") || key_is(key, "MaximumFrameRate")) {
		*(key_is(key, "MinimumFrameRate") ? &s->min_fps : &s->max_fps) = number_of(value, 30);
		say_once("stream: set", key, value);
		if (key_is(key, "MaximumFrameRate")) {
			hub_follow(o);
		}
		return 0;
	}
	if (key_is(key, "TorchLevel")) {
		double level = number_of(value, 0.0);
		uint32_t milli;

		if (level < 0.0) {
			level = 0.0;
		} else if (level > 1.0) {
			level = 1.0;
		}
		milli = level <= 0.0 ? 0u : (uint32_t)(level * 1000.0 + 0.5);
		if (milli > 1000u) {
			milli = 1000u;
		}
		pthread_mutex_lock(&s->lock);
		s->torch_level = (double)milli / 1000.0;
		pthread_mutex_unlock(&s->lock);
		if (!s->camera->front) {
			atomic_store(&global_torch_milli, milli);
			stream_apply_torch(s, milli);
		}
		return 0;
	}
	if (key_is(key, "TorchBeamWidth")) {
		pthread_mutex_lock(&s->lock);
		s->torch_beam_width = number_of(value, 0.5);
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "LowCurrentTorchEnabled")) {
		pthread_mutex_lock(&s->lock);
		s->low_current_torch = number_of(value, 0.0) != 0.0;
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "HighCurrentTorchEnabled")) {
		pthread_mutex_lock(&s->lock);
		s->high_current_torch = number_of(value, 0.0) != 0.0;
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "FlashMode")) {
		pthread_mutex_lock(&s->lock);
		s->flash_mode = (int)number_of(value, 0.0);
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "VideoOutputConfigurations") || key_is(key, "VideoOutputsEnabled") || key_is(key, "VideoOutputHandlers")) {
		bool configs = key_is(key, "VideoOutputConfigurations"), enabled = key_is(key, "VideoOutputsEnabled");
		CFIndex n;
		const void **keys, **values;
		char said[OUTPUTS][256];        /* the "config:" lines, said after the lock (config_line) */
		int n_said = 0;

		say_once("stream: set", key, value);
		if (value == NULL || CFGetTypeID(value) != CFDictionaryGetTypeID()) {
			return 0;
		}
		n = CFDictionaryGetCount(value);
		keys = calloc((size_t)n + 1, sizeof(void *));
		values = calloc((size_t)n + 1, sizeof(void *));
		CFDictionaryGetKeysAndValues(value, keys, values);
		pthread_mutex_lock(&s->lock);
		for (CFIndex i = 0; i < n; i++) {
			int k = output_index(keys[i]);
			struct output *out;

			if (k < 0) {
				if (configs && s->extra_configs != NULL && values[i] != NULL &&
				    CFGetTypeID(values[i]) == CFDictionaryGetTypeID()) {
					if (key_is(keys[i], "Metadata")) {
						CFTypeRef prev = CFDictionaryGetValue(s->extra_configs, CFSTR("Metadata"));
						CFMutableDictionaryRef dst = prev != NULL && CFGetTypeID(prev) == CFDictionaryGetTypeID() ?
						    CFDictionaryCreateMutableCopy(NULL, 0, prev) : default_metadata_config();

						merge_metadata_config(dst, values[i]);
						CFDictionarySetValue(s->extra_configs, CFSTR("Metadata"), dst);
						CFRelease(dst);
					} else {
						CFDictionarySetValue(s->extra_configs, keys[i], values[i]);
					}
				} else if (enabled && s->extra_enabled != NULL && values[i] != NULL) {
					CFDictionarySetValue(s->extra_enabled, keys[i], values[i]);
				} else if (!configs && !enabled && s->extra_handlers != NULL) {
					/* Retain the full handler dictionary for passive outputs (StillImageRaw, Raw,
					 * Depth, StillImageIntermediateTap, Metadata, HueMap, ...), removing it on clear. */
					if (values[i] != NULL && CFGetTypeID(values[i]) == CFDictionaryGetTypeID() &&
					    CFDictionaryGetCount(values[i]) > 0) {
						CFDictionarySetValue(s->extra_handlers, keys[i], values[i]);
					} else {
						CFDictionaryRemoveValue(s->extra_handlers, keys[i]);
					}
				}
				if (!passive_output(keys[i])) {
					say_once("stream: an output not here:", keys[i], NULL);
				}
				continue;
			}
			out = &s->out[k];
			if (configs) {
				if (out->config != NULL) {
					CFRelease(out->config);
				}
				let_go(out);
				out->said_pool = false;
				still_pool_release(&out->own_pool);
				out->said_format = false;
				out->config = CFGetTypeID(values[i]) == CFDictionaryGetTypeID() ? CFRetain(values[i]) : NULL;
				if (out->config == NULL) {
					out->cfg_w = 0, out->cfg_h = 0;
				} else if (int_at(out->config, "Width") > 0 && int_at(out->config, "Height") > 0) {
					out->cfg_w = int_at(out->config, "Width"), out->cfg_h = int_at(out->config, "Height");
				}
				if (out->config != NULL && n_said < OUTPUTS) {
					char text[sizeof(out->said_config)];

					config_line(s, out, text, sizeof(text));
					if (strcmp(text, out->said_config) != 0) {
						strlcpy(out->said_config, text, sizeof(out->said_config));
						snprintf(said[n_said++], sizeof(said[0]), "%s %s: %s", s->camera->name, out->name, text);
					}
				}
			} else if (enabled) {
				bool now_enabled = number_of(values[i], 1) != 0;

				if (out->enabled && !now_enabled) {
					let_go(out);
				}
				out->enabled = now_enabled;
			} else {
				CFTypeRef h = CFGetTypeID(values[i]) == CFDictionaryGetTypeID() ?
				    CFDictionaryGetValue(values[i], CFSTR("PixelBufferHandler")) : NULL;

				if (out->handler != NULL) {
					_Block_release(out->handler);
				}
				out->handler = h != NULL ? handler_keep(out, h) : NULL;
			}
		}
		pthread_mutex_unlock(&s->lock);
		for (int i = 0; i < n_said; i++) {
			oneios_camera_say("config: %s", said[i]);
		}
		free(keys);
		free(values);
		stream_rearm_after_give_back(o, key);
		hub_follow(o);  /* the preview's size may have changed: the hub asks the ISP for it */
		return 0;
	}
	if (key_is(key, "StillImageCaptureNow")) {
		struct ocf_still_frame plan[OCF_STILL_FRAMES_MAX];
		char outputs[96];
		unsigned raw_only;
		unsigned n = still_plan_of(value, plan, outputs, sizeof(outputs), &raw_only), on_still = 0;
		char exposures[96] = "";
		char biases[96] = "";
		int evm = hdr_evm_bias() < 0 ? ocf_still_evm(plan, n, hdr_evm_bias()) : -1;

		pthread_mutex_lock(&s->lock);
		for (unsigned i = 0; i < n; i++) {
			if (plan[i].on_streaming && s->stream_n < OCF_STILL_FRAMES_MAX) {
				s->stream_q[(s->stream_head + s->stream_n++) % OCF_STILL_FRAMES_MAX] = plan[i];
			} else if (!plan[i].on_streaming && s->stills_wanted < OCF_STILL_FRAMES_MAX) {
				s->still_q[(s->still_head + s->stills_wanted++) % OCF_STILL_FRAMES_MAX] = plan[i];
				on_still++;
			}
			if (plan[i].sequence > 0) {
				size_t used = strlen(exposures);

				snprintf(exposures + used, sizeof(exposures) - used, "%s%d", used ? "," : "", (int)plan[i].exposure);
				used = strlen(biases);
				snprintf(biases + used, sizeof(biases) - used, "%s%d", used ? "," : "", (int)plan[i].bias_milli);
			}
		}
		pthread_mutex_unlock(&s->lock);
		say_once("stream: a photograph asked for", key, value);
		oneios_camera_say("stream %s: a photograph of %u frames asked: %s%u on StillImage%s%s%s%s%s", s->camera->name, n,
		    n > 0 && plan[0].pre_bracket ? (plan[0].on_streaming ? "a pre-bracket frame on the streaming outputs, " :
		    "a pre-bracket frame, ") : "", on_still, exposures[0] ? " (the bracket's exposure types " : "", exposures,
		    exposures[0] ? "; enabled outputs " : "", exposures[0] ? outputs : "", exposures[0] ? ")" : "");
		if (biases[0] != '\0') {
			oneios_camera_say("stream %s: the bracket's exposure biases %s milli-EV%s", s->camera->name, biases,
			    evm >= 0 ? "" : hdr_evm_bias() < 0 ? " (CMCapture's own, ours through its plan, or too short a bracket)" :
			    " (oneios-camera-hdr-evm=0: no EV- frame of ours)");
			if (evm >= 0) {
				oneios_camera_say("stream %s: frame %d is the EV- frame of ours at %d milli-EV: asked of the host when it "
				    "is next; NRF takes it by RequestedExposureBias < 0", s->camera->name, (int)plan[evm].sequence,
				    (int)plan[evm].bias_milli);
			}
		}
		if (raw_only > 0) {
			/* -[BWFigVideoCaptureDevice _ubEnabledOutputsForCaptureFlags:...]: 1 is the sensor-RAW output, 2 StillImage */
			oneios_camera_say("stream %s: %u of the bracket's frames are asked on the sensor-RAW output only (Bayer): "
			                  "these YUV frames are given on StillImage and CMCapture discards them (the RAW still outputs "
			                  "seen on by the device: oneios-camera-raw-bracket=1?)", s->camera->name, raw_only);
		}
		return 0;
	}
	if (key_is(key, "VideoOutputsColorInfo")) {
		pthread_mutex_lock(&s->lock);
		if (s->colour_info != NULL) {
			CFRelease(s->colour_info);
		}
		s->colour_info = value != NULL && CFGetTypeID(value) == CFDictionaryGetTypeID() ? CFRetain(value) : NULL;
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "SensorRawOutputBufferPool")) {
		pthread_mutex_lock(&s->lock);
		if (s->raw_pool != NULL) {
			CFRelease(s->raw_pool);
		}
		s->raw_pool = value != NULL ? CFRetain(value) : NULL;
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "SensorRawOutputBufferPools")) {
		pthread_mutex_lock(&s->lock);
		if (s->raw_pools != NULL) {
			CFRelease(s->raw_pools);
		}
		s->raw_pools = value != NULL ? CFRetain(value) : NULL;
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "SensorRawOutputRetainedBufferCount")) {
		pthread_mutex_lock(&s->lock);
		s->raw_retained_count = (int)number_of(value, 0);
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "SensorRawOutputRetainedBufferCounts")) {
		pthread_mutex_lock(&s->lock);
		if (s->raw_retained_counts != NULL) {
			CFRelease(s->raw_retained_counts);
		}
		s->raw_retained_counts = value != NULL ? CFRetain(value) : NULL;
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "MaximumFrameRateForSensorRawOutputBufferPoolRequirements")) {
		pthread_mutex_lock(&s->lock);
		s->raw_pool_max_fps = number_of(value, s->max_fps);
		pthread_mutex_unlock(&s->lock);
		return 0;
	}
	if (key_is(key, "SceneClassifierVersion")) {
		pthread_mutex_lock(&s->lock);
		s->scene_classifier_version = (int64_t)number_of(value, 0);
		pthread_mutex_unlock(&s->lock);
		say_once("stream: set (kept, no scene classifier)", key, value);
		return 0;
	}
	if (key_is(key, "DecouplePrimaryScalerFromStreaming")) {
		/* kept and answered; the PrimaryScaler is filled while it is enabled either way (VideoOutputsEnabled) */
		s->primary_decoupled = value != NULL && CFEqual(value, kCFBooleanTrue);
		say_once("stream: set (kept)", key, value);
		return 0;
	}
	if (key_is(key, "SynchronizedStreamsSecondaryStreamConfiguration") ||
	    key_is(key, "SynchronizedStreamsSlaveConfiguration")) {
		pthread_mutex_lock(&s->lock);
		if (s->secondary_config != NULL) {
			CFRelease(s->secondary_config);
		}
		s->secondary_config = value != NULL ? CFRetain(value) : NULL;
		atomic_store(&s->secondary_every, secondary_every_of(value));
		pthread_mutex_unlock(&s->lock);
		say_once("stream: set (kept)", key, value);
		return 0;
	}
	say_once("stream: set (taken, not used)", key, value);
	return 0;
}

/*
 * The size of a photograph's frames on StillImage (2026-12-10, zm53). The StillImage configuration names no pool, so
 * the plug-in filled a pool of its own at the format's sensor size, 4224x3024 for the Back Camera's Photo format, while
 * CMCapture had set the still pipeline up for 4032x3024 (its own "Back_StillImage_BufferPool", the format's
 * HighQualitySensorWidth/Height; NRF's "Still Image Filter Processing Pool" 2016x1512). NRF's registration engine
 * refused the second bracket frame: "pyramidLevel0Width <= _regEng->inCfg.largestPyramidLevel0ImageWidth" at
 * RegWarpPP.m:901, then UBProcessorV4.m:4079 and :1777 (-73464), "Skipped adding frame number 2 of 4 (requestErr:
 * -17401)" for frames 2-4 and the photograph -12780. Now the pool is made at the size CMCapture made its own StillImage
 * pool for the stream's port (oneios_camera_still_pool_size: 4032x3024, or 3352x1886 for a 16:9 picture), else at the
 * format's HighQualitySensorWidth/Height; the HAL's 4080x3060 picture is scaled into it whole when the aspects agree
 * (no CropRect: output_window trims the frame to the buffer's aspect), and the frame's TotalSensorCropRect is the
 * sensor's part of that aspect, centred (4032x3024 at 96,0 of the 4224x3024 sensor). The pool line says which size it
 * took.
 *
 * And in CMCapture's pixel format (zm56): at 4032x3024 '420f' the same assert came back. -[RegWarpPP
 * processParameters:inputImage:] (CMImaging) takes the input's width (or its crop's), halved unless its configuration
 * says the input is level 0 already, as pyramidLevel0Width, and -[RegWarpPP allocateResources:imageHeight:...] set
 * largestPyramidLevel0ImageWidth to half the width UBProcessorV4 allocated it for. UBProcessorV4 gives it a downsampled
 * copy of each frame (_downsampleImageForRegistration:outputImage:, convertInput10BitPixBuf:downsampledOutput8BitPixBuf:)
 * only when -[UBProcessorV4 shouldDownsampleRWPPInputWithPixelFormat:processingType:] says so: for the 10-bit formats
 * ('xf20', 'hf20', 'pf20' and their compressed kinds), not for '420f'. CMCapture's own StillImage pool is 'xf20', so its
 * frames are downsampled for the registration; ours, '420f', went in whole, twice as wide as the engine was made for.
 * The pool now takes the pixel format of CMCapture's StillImage pool too, when it is one the plug-in fills (420f,
 * 420v, x420, x422, xf20, xf22, BGRA). The pool line names it.
 *
 * And on every lens (zm95): CMCapture makes one StillImage pool for a group, named for its first port, so the Back
 * Telephoto Camera's photograph (the first one on another lens) found no record, fell back to the format's size in the
 * preview's '420f', and met the same assert (frames 2-4 -17401, -12780). Now a lens without a record of its own takes
 * another lens's of the same facing (ocf_still_sibling_port: the group's first port first), and with none the format's
 * size in 'xf20' (ocf_still_pick), so NRF always gets 10-bit frames at the size it was set up for.
 *
 * Boot argument oneios-camera-still-size=format keeps the format's sensor size in 420f (the rollback, as zm53).
 */
static bool
still_size_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-still-size=format");
		if (!on) {
			oneios_camera_say("oneios-camera-still-size=format: a photograph's frames at the format's sensor size");
		}
	}
	return on > 0;
}

/* A pixel format the plug-in fills a photograph's frames in. */
static bool
still_pf_fills(uint32_t f)
{
	return f == PF_420F || f == PF_420V || f == PF_X420 || f == PF_X422 || f == PF_XF20 || f == PF_XF22 || f == PF_BGRA;
}

/* The size of the StillImage output's frames, and where it came from; NULL (and no size) when the switch is off or
 * nothing gave one (ocf_still_pick: the lens's own CMCapture record, another lens's of the group, the format's size).
 * PF: CMCapture's pixel format for them when it is one the plug-in fills, else 'xf20' (zm95: NRF's registration). */
static const char *
still_size(const struct stream *s, const struct output *out, int *w, int *h, uint32_t *pf)
{
	char port[64] = "";
	const char *p = port, *q;
	struct ocf_still_rec own = { 0 }, sibling = { 0 }, pick;
	uint32_t format_w = 0, format_h = 0;
	int rw, rh;
	uint32_t f = 0;

	*pf = 0;

	if (strcmp(out->name, "StillImage") != 0 || !still_size_on()) {
		return NULL;
	}
	if (s->port != NULL && CFStringGetCString(s->port, port, sizeof(port), kCFStringEncodingUTF8)) {
		if (strncmp(port, "PortType", 8) == 0) {
			p = port + 8;
		}
		if (oneios_camera_still_pool_size(p, &rw, &rh, &f) && rw > 0 && rh > 0) {
			own = (struct ocf_still_rec){ (uint32_t)rw, (uint32_t)rh, still_pf_fills(f) ? f : 0 };
		}
		/* none of its own (zm95: the group's one StillImage pool is named for its first port): another lens's */
		for (unsigned i = 0; own.w == 0 && (q = ocf_still_sibling_port(p, i)) != NULL; i++) {
			if (oneios_camera_still_pool_size(q, &rw, &rh, &f) && rw > 0 && rh > 0) {
				sibling = (struct ocf_still_rec){ (uint32_t)rw, (uint32_t)rh, still_pf_fills(f) ? f : 0 };
				break;
			}
		}
	}
	if (s->formats != NULL && CFArrayGetCount(s->formats) > 0) {
		CFIndex idx = (s->format_index >= 0 && s->format_index < CFArrayGetCount(s->formats)) ? s->format_index : 0;
		const void *v = CFArrayGetValueAtIndex(s->formats, idx);

		if (v != NULL && CFGetTypeID(v) == CFDictionaryGetTypeID()) {
			int fw = int_at((CFDictionaryRef)v, "HighQualitySensorWidth");
			int fh = int_at((CFDictionaryRef)v, "HighQualitySensorHeight");

			if (fw > 0 && fh > 0 && fw <= 16384 && fh <= 16384) {
				format_w = (uint32_t)fw, format_h = (uint32_t)fh;
			}
		}
	}
	switch (ocf_still_pick(&own, &sibling, format_w, format_h, &pick)) {
	case OCF_STILL_OWN:
		*w = (int)pick.w, *h = (int)pick.h, *pf = pick.pf;
		return "CMCapture's StillImage pool";
	case OCF_STILL_SIBLING:
		*w = (int)pick.w, *h = (int)pick.h, *pf = pick.pf;
		return "CMCapture's StillImage pool of another lens of the group: its one pool, named for its first port";
	case OCF_STILL_FORMAT:
		*w = (int)pick.w, *h = (int)pick.h, *pf = pick.pf;
		return "the format's HighQualitySensorWidth/Height, in 10-bit for NRF's registration";
	default:
		return NULL;
	}
}

/* ---- the frames ---- */
/*
 * A pool of ours for an output whose configuration names none (2026-12-10, zm23). The Triple camera's photo reached our
 * stream (StillImageCaptureNow through the group) but the StillImage output's configuration had no BufferPool, so no
 * photograph was given and BWStillImageCoordinatorNode flushed it -16800 after 45 s. The picture is made at the
 * configuration's Width, Height and PixelFormat when it names them, else at the PrimaryScaler's, else at the format's
 * sensor size in 420f; IOSurface-backed like the graph's own pools. The keys the configuration did name are said once.
 */
static int
config_int(CFDictionaryRef d, const char *key)
{
	CFStringRef k = CFStringCreateWithCString(NULL, key, kCFStringEncodingUTF8);
	CFTypeRef v = d != NULL && k != NULL ? CFDictionaryGetValue(d, k) : NULL;

	if (k != NULL) {
		CFRelease(k);
	}
	return (int)number_of(v, 0);
}

/*
 * One photograph pool for the group's lenses (2026-12-11, zm95). Each StillImage output made its own pool of ours: after
 * the tele's photograph the Back Camera's (made before the shutter) and the tele's, 4 x 34.9 MiB 'xf20' each, were both
 * kept wired, with the guest at 48-103 MiB free; and the tele's four buffers were made at the still's asks in 162-679
 * ms. Now the newest photograph pool of ours (made at a shutter or before it) is offered here, and a lens whose
 * photograph needs the same size and pixel format takes it (still_share_take, retained), so a photograph on any lens
 * finds the buffers made and wired before the shutter. The entry is dropped when its pool is let go by the output that
 * offered it (still_pool_release) and when the hub's frames stop; the outputs holding it keep their own reference.
 */
static struct {
	CVPixelBufferPoolRef pool;      /* retained, or NULL */
	int w, h;
	uint32_t pf;
} still_share;
static pthread_mutex_t still_share_lock = PTHREAD_MUTEX_INITIALIZER;     /* a leaf */

static CVPixelBufferPoolRef
still_share_take(int w, int h, uint32_t pf)
{
	CVPixelBufferPoolRef pool = NULL;

	pthread_mutex_lock(&still_share_lock);
	if (still_share.pool != NULL && still_share.w == w && still_share.h == h && still_share.pf == pf) {
		pool = CVPixelBufferPoolRetain(still_share.pool);
	}
	pthread_mutex_unlock(&still_share_lock);
	return pool;
}

static void
still_share_offer(CVPixelBufferPoolRef pool, int w, int h, uint32_t pf)
{
	CVPixelBufferPoolRef old = NULL;

	pthread_mutex_lock(&still_share_lock);
	if (still_share.pool != pool) {
		old = still_share.pool;
		still_share.pool = CVPixelBufferPoolRetain(pool);
	}
	still_share.w = w, still_share.h = h, still_share.pf = pf;
	pthread_mutex_unlock(&still_share_lock);
	if (old != NULL) {
		CVPixelBufferPoolRelease(old);
	}
}

/* POOL (any, or NULL: all) no longer offered. */
static void
still_share_drop(CVPixelBufferPoolRef pool)
{
	CVPixelBufferPoolRef old = NULL;

	pthread_mutex_lock(&still_share_lock);
	if (still_share.pool != NULL && (pool == NULL || still_share.pool == pool)) {
		old = still_share.pool;
		still_share.pool = NULL;
	}
	pthread_mutex_unlock(&still_share_lock);
	if (old != NULL) {
		CVPixelBufferPoolRelease(old);
	}
}

/* An output's photograph pool (or any pool of ours) let go: no longer offered to the other lenses, then released. */
static void
still_pool_release(CVPixelBufferPoolRef *pool)
{
	if (*pool != NULL) {
		still_share_drop(*pool);
		CVPixelBufferPoolRelease(*pool);
		*pool = NULL;
	}
}

/* A pool of ours of W x H in PF, IOSurface-backed like the graph's own; a photograph's (STILL) keeps its buffers. */
static CVPixelBufferPoolRef
own_pool_make(int w, int h, int pf, bool still)
{
	CFMutableDictionaryRef attrs = new_dict(), io = new_dict(), pool_attrs = new_dict();
	CVPixelBufferPoolRef pool = NULL;
	CFNumberRef n;

	n = number_i(w);
	CFDictionarySetValue(attrs, kCVPixelBufferWidthKey, n);
	CFRelease(n);
	n = number_i(h);
	CFDictionarySetValue(attrs, kCVPixelBufferHeightKey, n);
	CFRelease(n);
	n = number_i(pf);
	CFDictionarySetValue(attrs, kCVPixelBufferPixelFormatTypeKey, n);
	CFRelease(n);
	n = number_i(64);
	CFDictionarySetValue(attrs, kCVPixelBufferBytesPerRowAlignmentKey, n);
	CFRelease(n);
	CFDictionarySetValue(attrs, kCVPixelBufferIOSurfacePropertiesKey, io);
	/* a photograph's pool keeps the buffers it made (no age-out), and the still wiring keeps them wired (still_wire):
	 * the next photograph's frames go into buffers whose pages are in (2026-12-11, zm81) */
	n = number_i(2);
	CFDictionarySetValue(pool_attrs, kCVPixelBufferPoolMinimumBufferCountKey, n);
	CFRelease(n);
	if (still) {
		n = number_i(0);
		CFDictionarySetValue(pool_attrs, kCVPixelBufferPoolMaximumBufferAgeKey, n);
		CFRelease(n);
	}
	if (CVPixelBufferPoolCreate(NULL, pool_attrs, attrs, &pool) != kCVReturnSuccess) {
		pool = NULL;
	}
	CFRelease(attrs);
	CFRelease(io);
	CFRelease(pool_attrs);
	return pool;
}

/* OneiOSCamera.h: the photograph's pool, as the Mac's host test makes it. */
void *
oneios_camera_still_pool(int w, int h, uint32_t pf)
{
	return own_pool_make(w, h, (int)pf, true);
}

static CVPixelBufferPoolRef
own_pool(const struct stream *s, struct output *out)
{
	CFDictionaryRef primary = s->out[0].config;
	CVPixelBufferPoolRef pool = NULL;
	char early[160] = "";
	int w = config_int(out->config, "Width"), h = config_int(out->config, "Height");
	int pf = config_int(out->config, "PixelFormat");
	CFIndex keys = out->config != NULL ? CFDictionaryGetCount(out->config) : -1;
	const char *from = NULL;
	uint32_t still_pf = 0;

	if (w <= 0 || h <= 0) {
		from = still_size(s, out, &w, &h, &still_pf);
	}
	if (from == NULL && (w <= 0 || h <= 0)) {
		w = config_int(primary, "Width"), h = config_int(primary, "Height");
	}
	if (w <= 0 || h <= 0 || w > 16384 || h > 16384) {
		active_format_dims(s, &w, &h);
	}
	if (pf == 0 && still_pf != 0) {
		pf = (int)still_pf;
	}
	if (pf == 0) {
		pf = config_int(primary, "PixelFormat");
	}
	if (pf == 0) {
		pf = 875704422; /* '420f' */
	}
	w &= ~1, h &= ~1;
	out->own_w = w, out->own_h = h, out->own_still = from != NULL;
	out->own_pf = (uint32_t)pf;
	/* the photograph's pool made before the shutter (still_early_run), when it is the pool this would make */
	if (out->early != NULL) {
		if (from != NULL && ocf_still_early_fits((uint32_t)out->early_w, (uint32_t)out->early_h, out->early_pf, (uint32_t)w,
		    (uint32_t)h, (uint32_t)pf)) {
			pool = out->early;
			snprintf(early, sizeof(early), ": the pool made before the shutter, %u of %u buffers made, wired and touched "
			    "ahead%s", out->early_made, OCF_STILL_EARLY_BUFFERS, out->early_made < OCF_STILL_EARLY_BUFFERS ?
			    " (the rest still being made)" : "");
		} else {
			snprintf(early, sizeof(early), ": the pool made before the shutter (%dx%d '%c%c%c%c') let go, not this size "
			    "or format", out->early_w, out->early_h, (char)(out->early_pf >> 24), (char)(out->early_pf >> 16),
			    (char)(out->early_pf >> 8), (char)out->early_pf);
			CVPixelBufferPoolRelease(out->early);
		}
		out->early = NULL;
	}
	/* a photograph pool another lens of the group made, of this size and format (still_share) */
	if (pool == NULL && from != NULL && (pool = still_share_take(w, h, (uint32_t)pf)) != NULL) {
		snprintf(early, sizeof(early), ": the photograph pool another lens of the group made, taken (one for the group)");
	}
	if (pool == NULL) {
		pool = own_pool_make(w, h, pf, from != NULL);
	}
	if (pool != NULL && from != NULL) {
		still_share_offer(pool, w, h, (uint32_t)pf);
	}
	oneios_camera_say("%s: no pool of the graph's in the configuration (%ld keys): a pool of ours, %dx%d '%c%c%c%c'%s%s%s%s%s",
	    out->name, (long)keys, w, h, (pf >> 24) & 0xff, (pf >> 16) & 0xff, (pf >> 8) & 0xff, pf & 0xff,
	    from == NULL ? "" : still_pf != 0 && (uint32_t)pf == still_pf ? " (the size and format of " : " (the size of ",
	    from != NULL ? from : "", from != NULL ? ")" : "",
	    pool != NULL ? "" : ": FAILED", early);
	if (out->config != NULL) {
		say_once("stream: an output's configuration without a pool:", CFSTR("config"), out->config);
	}
	return pool;
}

/* Called with s->lock held: the pool an output's next buffer comes from (the graph's, else one of ours, made here). */
static CFTypeRef
output_pool(const struct stream *s, struct output *out)
{
	CFTypeRef value = out->config != NULL ? CFDictionaryGetValue(out->config, CFSTR("BufferPool")) : NULL;

	if (value == NULL || CFGetTypeID(value) != CVPixelBufferPoolGetTypeID()) {
		int sw, sh;
		uint32_t spf;

		/* a photograph of another size (the graph's still pool made again: 4:3, then 16:9) gets a pool of its size */
		if (out->own_pool != NULL && out->own_still && still_size(s, out, &sw, &sh, &spf) != NULL &&
		    ((sw & ~1) != out->own_w || (sh & ~1) != out->own_h || (spf != 0 && spf != out->own_pf))) {
			let_go(out);
			still_pool_release(&out->own_pool);
			out->said_pool = false;
		}
		if (out->own_pool == NULL && !out->said_pool) {
			out->said_pool = true;
			out->own_pool = own_pool(s, out);
		}
		if (out->own_pool == NULL) {
			return NULL;
		}
		value = out->own_pool;
	}
	return value;
}

/* Called with s->lock held. Never hands out an IOSurface that a consumer (e.g. backboardd/Camera) is still reading. A
 * streaming output (not still) takes a buffer of its graph's pool only within the pool's bound (pb_ops_bounded). */
static CVPixelBufferRef
output_buffer(const struct stream *s, struct output *out, bool still)
{
	CFTypeRef value = output_pool(s, out);
	CVPixelBufferPoolRef shared = NULL, share_reserve = NULL, reserve;
	unsigned skipped = 0;
	CVPixelBufferRef pb;
	bool bounded, from_reserve = false;

	if (value == NULL) {
		return NULL;
	}
	/* a lens's preview from the group's one pool, with the group's reserve ("One preview pool for the group's lenses") */
	if (!still && value != out->own_pool) {
		value = lens_share_pool(s, out, value, &shared, &share_reserve);
	}
	reserve = out->reserve != NULL ? out->reserve : share_reserve;
	bounded = !still && value != out->own_pool && pool_bound_on();
	/* the Live Photo reserve only when the graph's pool has no buffer to give ("The Live Photo reserve") */
	pb = ocp_acquire_reserved(&out->held, bounded ? &pb_ops_bounded : &pb_ops, (void *)value,
	    bounded && reserve != NULL ? &pb_ops_reserve : NULL, bounded ? reserve : NULL, OCP_MAX_TRIES, &skipped,
	    &from_reserve);
	if (from_reserve) {
		atomic_fetch_add(&hub_from_reserve, 1);
	}
	out->from_reserve = pb != NULL && from_reserve;
	out->busy_skipped += skipped;
	if (pb == NULL && bounded) {
		atomic_fetch_add(&hub_no_buffer, 1);
		atomic_fetch_add(&hub_no_buffer_total, 1);
		snprintf(hub_dry, sizeof(hub_dry), "%s %s, %s at its bound %u", s->camera->name, out->name,
		    shared != NULL ? "the group's one pool" : "its pool", shared != NULL ?
		    lens_share_bound_of((CVPixelBufferPoolRef)value) : pool_bound_of((CVPixelBufferPoolRef)value));
	}
	if (pb == NULL && out->refused++ % 300 == 0) {
		oneios_camera_say("%s: the graph's pool has no idle buffer to spare (%llu frames dropped, %llu in-use skips; its bound %u "
		    "buffers, the Live Photo reserve %u)", out->name, (unsigned long long)out->refused,
		    (unsigned long long)out->busy_skipped, bounded ? pool_bound_of((CVPixelBufferPoolRef)value) : 0,
		    bounded && reserve != NULL ? OCP_LIVE_RESERVE : 0);
	}
	if (shared != NULL) {
		CVPixelBufferPoolRelease(shared);   /* a buffer keeps its pool; the share may let it go meanwhile */
	}
	if (share_reserve != NULL) {
		CVPixelBufferPoolRelease(share_reserve);
	}
	return pb;
}

/*
 * The per-frame metadata an Apple ISP attaches (kFigCaptureSampleBufferAttachmentKey_MetadataDictionary), the part that
 * CMCapture 24B156 asserts on for every frame when it is missing (phone 2026-12-09, cam4: cameracaptured 37-68% CPU on
 * the assert logging alone):
 *  - -[BWMultiStreamCameraSourceNode _attachCameraIntrinsicMatrixToSampleBuffer:...] reads QuadraBinningFactor, then
 *    FigMotionGetSensorValidCropRect reads SensorRawValidBufferRect, else TotalSensorCropRect, else RawCropRect
 *    (FigMotionProcessingUtilities.c:405/419 err=-12780 with none), FigMotionGetGravityZ reads ISPMotionData
 *    (":355 cfISPMotionData", BWMultiStreamCameraSourceNode.m:13135 err=-12783), FigMotionCalculateAdjustedLensPosition
 *    reads CurrentFocusPosition (SInt32, 0..255), then PracticalFocalLength or FocalLength, and FigMotionComputePrincipalPoint
 *    OpticalCenter and ValidBufferRect;
 *  - -[BWExposureAnalyticsMonitor addMetadataFromSampleBuffer:] asserts "targetFNumber != 0" (BWExposureAnalyticsMonitor.m:275)
 *    without TargetFNumber, and reads AESignals and ExposureMode beside it;
 *  - -[BWFrameStatisticsByPortType updateWithFrameMetadata:updateFocusDistance:] takes the frame statistics' pts from
 *    OriginalPresentationTimeStamp (kFigCaptureSampleBufferAttachmentKey_OriginalPresentationTimeStamp, a CMTime
 *    dictionary), and BWFigVideoCaptureDevice's "Still Image State Machine" leaves WaitingForValidFrameStatistics for Idle
 *    only on a frame whose statistics have a valid pts (-_updateStateUsingVideoSampleBuffer:fromCaptureStream:). Without
 *    it the device never runs a pending -prepareToCaptureStillImageNowWithSettings:completionHandler:, so the still image
 *    coordinator waited in Resolving for ever and no photograph reached the plug-in (ph10, 2026-12-10, captureID:21);
 *  - the motion code (README "The movie's video stabilization", zm38: every movie frame dropped by VIS, error -12783):
 *    FigMotionComputeAverageSpherePosition reads ExposureTime (CFNumber double, seconds) and FrameRollingShutterSkew
 *    (SInt32, us) and ISPHallData only when there (FigMotionProcessingUtilities.c:2787 "val" without ExposureTime);
 *    FigMotionComputeFramePTSOffsetFromISPCrop reads RollingShutterSkew (SInt32, us) and RawSensorHeight (SInt32 > 0),
 *    SensorReadoutRect when there (:500 "number"); BWPreviewGyroStabilization (.m:922) and the VIS bundle's
 *    GVSExtractMetadataFromTopToBottomRows need ExposureTime and a skew too, and read RawSensorWidth/Height.
 * Everything but ISPMotionData's and OriginalPresentationTimeStamp's time depends only on the camera and the active
 * format, so it is made once per format (md_base) and each frame gets a mutable copy with its own ISPMotionData and
 * time: a copy, one 48-byte CFData and one CMTime dictionary a frame.
 * The rects are the whole sensor of the format (our picture is the full readout, no crop); the focal lengths are the
 * camera table's millimetres (a guess at the unit for PracticalFocalLength); the focus position 128 is mid-range.
 */
enum {
	MDK_PORT, MDK_QBF, MDK_TOTAL_CROP, MDK_RAW_VALID, MDK_RAW_CROP, MDK_VALID, MDK_CENTRE, MDK_FOCUS, MDK_FOCAL, MDK_PRACTICAL,
	MDK_TARGET_F, MDK_F, MDK_AE_SIGNALS, MDK_EXPOSURE_MODE, MDK_MOTION, MDK_ORIGINAL_PTS, MDK_CAPTURE_ID, MDK_IS_MASTER,
	MDK_FRAME_RATE, MDK_AE_STABLE, MDK_AWB_STABLE, MDK_AF_STATUS, MDK_LUX, MDK_SLAVES,
	MDK_FOCUS_DISTANCE, MDK_SNR, MDK_AF_PRIMARY, MDK_BRACKET_SEQUENCE, MDK_PRE_BRACKET,
	MDK_EXPOSURE_TIME, MDK_FRAME_SKEW, MDK_SKEW, MDK_RAW_W, MDK_RAW_H, MDK_READOUT, MDK_SENSOR_ID, MDK_TONE_CURVE,
	MDK_PINHOLE, MDK_REQUESTED_BIAS, MDK_LTM, MDK_GLOBAL_LTM, MDK_GLOBAL_TONE, MDK_AVERAGE_LTM,
	MDK_LTM_HLG, MDK_GLOBAL_LTM_HLG, MDK_GLOBAL_TONE_HLG, MDK_AVERAGE_LTM_HLG,
	MDK_AGC, MDK_ISP_DGAIN, MDK_SENSOR_DGAIN, MDK_EXPOSURE_BIAS, MDK_REALIZED_BIAS, MDK_TRADEOFF, MDK_FACE_BOOST,
	MDK_SIFR_BIAS, MDK_CCM, MDK_BLACK_LEVEL,
	MDK_BRIGHTNESS, MDK_ISO, MDK_ISO_BASE, MDK_FOCAL_35, MDK_METERING, MDK_DIGITAL_ZOOM,
	MDK_AWB_R, MDK_AWB_G, MDK_AWB_B, MDK_AWB_COMBO_R, MDK_AWB_COMBO_G, MDK_AWB_COMBO_B,
	MDK_AE_LOCKED, MDK_AE_LIMITS, MDK_AF_LOCKED, MDK_AF_STABLE, MDK_AWB_LOCKED, MDK_COUNT
};
static const struct {
	const char *symbol, *fallback;
} md_key_names[MDK_COUNT] = {
	[MDK_PORT] = { "kFigCaptureStreamMetadata_PortType", "PortType" },
	[MDK_QBF] = { "kFigCaptureStreamMetadata_QuadraBinningFactor", "QuadraBinningFactor" },
	[MDK_TOTAL_CROP] = { "kFigCaptureStreamMetadata_TotalSensorCropRect", "TotalSensorCropRect" },
	[MDK_RAW_VALID] = { "kFigCaptureStreamMetadata_SensorRawValidBufferRect", "SensorRawValidBufferRect" },
	[MDK_RAW_CROP] = { "kFigCaptureStreamMetadata_RawCropRect", "RawCropRect" },
	[MDK_VALID] = { "kFigCaptureStreamMetadata_ValidBufferRect", "ValidBufferRect" },
	[MDK_CENTRE] = { "kFigCaptureStreamMetadata_OpticalCenter", "OpticalCenter" },
	[MDK_FOCUS] = { "kFigCaptureStreamMetadata_CurrentFocusPosition", "CurrentFocusPosition" },
	[MDK_FOCAL] = { "kFigCaptureStreamMetadata_FocalLength", "FocalLength" },
	[MDK_PRACTICAL] = { "kFigCaptureStreamMetadata_PracticalFocalLength", "PracticalFocalLength" },
	[MDK_TARGET_F] = { "kFigCaptureStreamMetadata_TargetFNumber", "TargetFNumber" },
	[MDK_F] = { "kFigCaptureStreamMetadata_Fnumber", "Fnumber" },
	[MDK_AE_SIGNALS] = { "kFigCaptureStreamMetadata_AESignals", "AESignals" },
	[MDK_EXPOSURE_MODE] = { "kFigCaptureSampleBufferMetadata_ExposureMode", "ExposureMode" },
	[MDK_MOTION] = { "kFigCaptureStreamMetadata_ISPMotionData", "ISPMotionData" },
	[MDK_ORIGINAL_PTS] = { "kFigCaptureSampleBufferAttachmentKey_OriginalPresentationTimeStamp", "OriginalPresentationTimeStamp" },
	[MDK_CAPTURE_ID] = { "kFigCaptureStreamMetadata_SynchronizedStreamsCaptureID", "SynchronizedStreamsCaptureID" },
	[MDK_IS_MASTER] = { "kFigCaptureStreamMetadata_SynchronizedStreamsIsMaster", "SynchronizedStreamsIsMaster" },
	[MDK_FRAME_RATE] = { "kFigCaptureStreamMetadata_CurrentFrameRate", "CurrentFrameRate" },
	[MDK_AE_STABLE] = { "kFigCaptureStreamMetadata_AEStable", "AEStable" },
	[MDK_AWB_STABLE] = { "kFigCaptureStreamMetadata_AWBStable", "AWBStable" },
	[MDK_AF_STATUS] = { "kFigCaptureStreamMetadata_AFStatus", "AFStatus" },
	[MDK_LUX] = { "kFigCaptureStreamMetadata_LuxLevel", "LuxLevel" },
	[MDK_FOCUS_DISTANCE] = { "kFigCaptureStreamMetadata_FocusDistance", "FocusDistance" },
	[MDK_SNR] = { "kFigCaptureStreamMetadata_NormalizedSNR", "NormalizedSNR" },
	[MDK_AF_PRIMARY] = { "kFigCaptureStreamMetadata_AutoFocusRecommendedPrimaryPortType",
	    "AutoFocusRecommendedPrimaryPortType" },
	[MDK_SLAVES] = { "kFigCaptureStreamMetadata_SynchronizedStreamsSlaveMetadataByPortType",
	    "SynchronizedStreamsSlaveMetadataByPortType" },
	/* a photograph's frames (README "The photograph's bracket"): set by still_tag_put only */
	[MDK_BRACKET_SEQUENCE] = { "kFigCaptureStreamMetadata_BracketedCaptureSequenceNumber", "BracketedCaptureSequenceNumber" },
	[MDK_PRE_BRACKET] = { "kFigCaptureStreamMetadata_PreBracketingFrame", "PreBracketingFrame" },
	/* the motion code's (README "The movie's video stabilization"): ExposureTime, the skews and RawSensorHeight each frame */
	[MDK_EXPOSURE_TIME] = { "kFigCaptureStreamMetadata_ExposureTime", "ExposureTime" },
	[MDK_FRAME_SKEW] = { "kFigCaptureStreamMetadata_FrameRollingShutterSkew", "FrameRollingShutterSkew" },
	[MDK_SKEW] = { "kFigCaptureStreamMetadata_RollingShutterSkew", "RollingShutterSkew" },
	[MDK_RAW_W] = { "kFigCaptureStreamMetadata_RawSensorWidth", "RawSensorWidth" },
	[MDK_RAW_H] = { "kFigCaptureStreamMetadata_RawSensorHeight", "RawSensorHeight" },
	[MDK_READOUT] = { "kFigCaptureStreamMetadata_SensorReadoutRect", "SensorReadoutRect" },
	[MDK_SENSOR_ID] = { "kFigCaptureStreamMetadata_SensorID", "SensorID" },
	[MDK_TONE_CURVE] = { "kFigCaptureStreamMetadata_ToneCurve", "ToneCurve" },
	[MDK_PINHOLE] = { "kFigCaptureStreamMetadata_PinholeCameraFocalLength", "PinholeCameraFocalLength" },
	/* a photograph's frames (README "The photograph's EV- frame"): set by still_tag_put only */
	[MDK_REQUESTED_BIAS] = { "kFigCaptureSampleBufferMetadata_RequestedExposureBias", "RequestedExposureBias" },
	[MDK_LTM] = { "kFigCaptureStreamMetadata_LTMLookUpTables", "LTMLookUpTables" },
	[MDK_GLOBAL_LTM] = { "kFigCaptureStreamMetadata_GlobalLTMLookUpTable", "GlobalLTMLookUpTable" },
	[MDK_GLOBAL_TONE] = { "kFigCaptureStreamMetadata_GlobalToneCurveLookUpTable", "GlobalToneCurveLookUpTable" },
	[MDK_AVERAGE_LTM] = { "kFigCaptureStreamMetadata_AverageLTM", "AverageLTM" },
	/* the same curves as the HDR (HLG) ones: NRF's GainMapStage makes its HDR average curve of them (zm63,
	 * GainMapStageV4.m:596 "Unable to get LTM LUT data" without them) */
	[MDK_LTM_HLG] = { "kFigCaptureSampleBufferMetadata_LTMLookUpTables_HLG", "LTMLookUpTables_HLG" },
	[MDK_GLOBAL_LTM_HLG] = { "kFigCaptureSampleBufferMetadata_GlobalLTMLookUpTable_HLG", "GlobalLTMLookUpTable_HLG" },
	[MDK_GLOBAL_TONE_HLG] = { "kFigCaptureSampleBufferMetadata_GlobalToneCurveLookUpTable_HLG",
	    "GlobalToneCurveLookUpTable_HLG" },
	[MDK_AVERAGE_LTM_HLG] = { "kFigCaptureSampleBufferMetadata_AverageLTM_HLG", "AverageLTM_HLG" },
	/* the soft LTM's gains (zm65, ocf_agc: LTMExtractMetadataV2 "ispDGain is nil", then -12780): every frame */
	[MDK_AGC] = { "kFigCaptureStreamMetadata_AGC", "AGC" },
	[MDK_ISP_DGAIN] = { "kFigCaptureStreamMetadata_ispDGain", "ispDGain" },
	[MDK_SENSOR_DGAIN] = { "kFigCaptureStreamMetadata_sensorDGain", "sensorDGain" },
	[MDK_EXPOSURE_BIAS] = { "kFigCaptureStreamMetadata_ExposureBias", "ExposureBias" },
	/* the same method's "Missing metadata" list (zm67): these four, read as floats, each missing one named there */
	[MDK_REALIZED_BIAS] = { "kFigCaptureStreamMetadata_RealizedExposureBias", "RealizedExposureBias" },
	[MDK_TRADEOFF] = { "kFigCaptureStreamMetadata_ExposureTradeOffRatio", "ExposureTradeOffRatio" },
	[MDK_FACE_BOOST] = { "kFigCaptureStreamMetadata_FaceBasedGlobalExposureBoostRatio", "FaceBasedGlobalExposureBoostRatio" },
	[MDK_SIFR_BIAS] = { "kFigCaptureStreamMetadata_SIFRExposureBias", "SIFRExposureBias" },
	/* the global CCM (zm68: LTMExtractMetadataV2.mm:1050, :353 "Missing or incorrect global CCM"), ocf_ccm_identity */
	[MDK_CCM] = { "kFigCaptureStreamMetadata_ColorCorrectionMatrix", "ColorCorrectionMatrix" },
	/* the black level of a full range frame (zm82-zm84: NRF's inputColorSpace 2, ocf_black_level, frame_black_level) */
	[MDK_BLACK_LEVEL] = { "kFigCaptureStreamMetadata_BlackLevel", "BlackLevel" },
	/* EXIF, the gain map's tone mapping and the frame statistics (docs/camera-pipeline.md 1.4, 3.3, 3.5; frame_exif_on) */
	[MDK_BRIGHTNESS] = { "kFigCaptureStreamMetadata_BrightnessValue", "BrightnessValue" },
	[MDK_ISO] = { "kFigCaptureStreamMetadata_ISOSpeedRating", "ISOSpeedRating" },
	[MDK_ISO_BASE] = { "kFigCaptureStreamMetadata_ISOBase", "ISOBase" },
	[MDK_FOCAL_35] = { "kFigCaptureStreamMetadata_FocalLenIn35mmFilm", "FocalLenIn35mmFilm" },
	[MDK_METERING] = { "kFigCaptureStreamMetadata_MeteringMode", "MeteringMode" },
	[MDK_DIGITAL_ZOOM] = { "kFigCaptureStreamMetadata_DigitalZoomRatio", "DigitalZoomRatio" },
	[MDK_AWB_R] = { "kFigCaptureStreamMetadata_AWBRGain", "AWBRGain" },
	[MDK_AWB_G] = { "kFigCaptureStreamMetadata_AWBGGain", "AWBGGain" },
	[MDK_AWB_B] = { "kFigCaptureStreamMetadata_AWBBGain", "AWBBGain" },
	[MDK_AWB_COMBO_R] = { "kFigCaptureStreamMetadata_AWBComboRGain", "AWBComboRGain" },
	[MDK_AWB_COMBO_G] = { "kFigCaptureStreamMetadata_AWBComboGGain", "AWBComboGGain" },
	[MDK_AWB_COMBO_B] = { "kFigCaptureStreamMetadata_AWBComboBGain", "AWBComboBGain" },
	[MDK_AE_LOCKED] = { "kFigCaptureStreamMetadata_AELocked", "AELocked" },
	[MDK_AE_LIMITS] = { "kFigCaptureStreamMetadata_AELimitsReached", "AELimitsReached" },
	[MDK_AF_LOCKED] = { "kFigCaptureStreamMetadata_AFLocked", "AFLocked" },
	[MDK_AF_STABLE] = { "kFigCaptureStreamMetadata_AFStable", "AFStable" },
	[MDK_AWB_LOCKED] = { "kFigCaptureStreamMetadata_AWBLocked", "AWBLocked" },
};
static CFStringRef md_keys[MDK_COUNT];
static pthread_once_t md_keys_once = PTHREAD_ONCE_INIT;

static void
md_keys_find(void)
{
	for (int i = 0; i < MDK_COUNT; i++) {
		CFStringRef k = symbol_string(md_key_names[i].symbol);

		md_keys[i] = k != NULL ? (CFStringRef)CFRetain(k) :
		    CFStringCreateWithCString(NULL, md_key_names[i].fallback, kCFStringEncodingUTF8);
	}
}

static void
md_put(CFMutableDictionaryRef d, int key, CFTypeRef value)
{
	if (value != NULL) {
		CFDictionarySetValue(d, md_keys[key], value);
		CFRelease(value);
	}
}

static CFNumberRef
number_s32(int32_t v)
{
	return CFNumberCreate(NULL, kCFNumberSInt32Type, &v);
}

static CFNumberRef number_f32(float v);

/* Whether the frames carry the soft LTM's gains (frame_metadata_base; rollback oneios-camera-frame-gains=0). Said once. */
static bool
frame_gains_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-frame-gains=0");
		oneios_camera_say("frames: %s", on ? "the soft LTM's gains on each frame (ispDGain 256, sensorDGain 256, "
		    "ExposureBias 0, AGC the frame's ISO x 256 / 100)" : "no ispDGain, sensorDGain, AGC or ExposureBias "
		    "(oneios-camera-frame-gains=0: Smart HDR's soft LTM fails, ispDGain is nil)");
	}
	return on > 0;
}

/*
 * BlackLevel 0 on each full range frame (ocf_black_level, zm82-zm84: the photograph green in the mid-tones). With the
 * frames' ToneCurve 1 and ColorCorrectionMatrix it makes NRF's inputColorSpace 2 (gamma 2, full range BT.601, signed
 * pyramid chroma) in place of 1, under which NRF's own stages disagree on the pyramid's chroma bias. Needs the ToneCurve
 * (frame_tone_curve) and the CCM (frame_gains_on). Rollback oneios-camera-frame-black-level=0 (inputColorSpace 1, the
 * zm84 behaviour). One CFNumber for every frame.
 */
static pthread_once_t black_level_once = PTHREAD_ONCE_INIT;
static CFNumberRef black_level_zero;

static void
black_level_init(void)
{
	bool on = !oneios_camera_boot_arg("oneios-camera-frame-black-level=0") && frame_tone_curve() != 0 && frame_gains_on();

	black_level_zero = on ? number_s32(0) : NULL;
	oneios_camera_say("frames: %s", on ? "BlackLevel 0 on each full range frame ('420f', 'xf20', ...): NRF's "
	    "inputColorSpace 2, signed pyramid chroma, no correctGTC" : "no BlackLevel (oneios-camera-frame-black-level=0, "
	    "or no ToneCurve or CCM): NRF's inputColorSpace 1, the photograph green (zm84)");
}

/* The BlackLevel number for a frame of pixel format PF, or NULL for none (not retained). */
static CFNumberRef
frame_black_level(uint32_t pf)
{
	pthread_once(&black_level_once, black_level_init);
	return ocf_black_level(pf) == 0 ? black_level_zero : NULL;
}

/* Whether the frames carry the EXIF keys, BrightnessValue and the lock flags (frame_metadata_base, frame_exif_put;
 * rollback oneios-camera-frame-exif=0). Said once. */
static bool
frame_exif_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-frame-exif=0");
		oneios_camera_say("frames: %s", on ? "EXIF and statistics keys on each frame (BrightnessValue and ISOSpeedRating "
		    "of the frame's exposure, ISOBase 100, FocalLenIn35mmFilm of the lens, MeteringMode 5, DigitalZoomRatio 1, "
		    "AELocked AFLocked AWBLocked AFStable AEStable AWBStable from the HAL's states when the host gives them, else NO "
		    "and YES; AELimitsReached NO)" : "no BrightnessValue, ISO, 35 mm focal "
		    "length, metering mode or lock flags (oneios-camera-frame-exif=0: a gain map photograph fails "
		    "BWFlexGTCNode.m:196)");
	}
	return on > 0;
}

/* Whether the frames carry the white balance gains (frame_metadata_base; rollback oneios-camera-frame-awb=0). Said once. */
static bool
frame_awb_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-frame-awb=0");
		oneios_camera_say("frames: %s", on ? "white balance gains 1.0 on each frame (AWBRGain AWBGGain AWBBGain and the "
		    "Combo gains 4096: the HAL's picture is white balanced)" : "no white balance gains "
		    "(oneios-camera-frame-awb=0: the soft LTM reads its Combo gains as 0)");
	}
	return on > 0;
}

/*
 * The LTM metadata of a photograph's frame (README "The photograph's EV- frame" and "The photograph's tone";
 * oneios_camera_formats.h). NRFV4's LTM kernel takes a neutral grey Y to gtcFinal(gtcRatio(ltc(Y^2))): ltc the darkest
 * frame's LTMLookUpTables, gtcRatio its GlobalLTMLookUpTable, gtcFinal the EV0 frame's GlobalToneCurveLookUpTable.
 * The photograph's tone (on unless oneios-camera-photo-tone=0): the LTM tables linear (ocf_ltm_gain: x1 on an EV0
 * frame, GAIN on the EV- frame, which brings the fused frame from the EV- level back to the EV0 one, with a shoulder),
 * GlobalLTMLookUpTable the identity from 1/255 (ocf_global_ltm_toe), GlobalToneCurveLookUpTable the square root
 * (ocf_tone_curve_sqrt). With oneios-camera-photo-tone=0: the square-root tables (ocf_ltm_neutral) and identity global
 * curves. AverageLTM the identity. The x1 tables are made once for the last frame size asked, the EV- frame's for the
 * last gain. Rollback of all: oneios-camera-frame-ltm=0 (no LTM metadata: NRF then fails NRFMetadataV4.m:1027
 * averageLTMCurveValid, zm57).
 */
static pthread_mutex_t ltm_lock = PTHREAD_MUTEX_INITIALIZER;
static CFDataRef ltm_global_ltm, ltm_global_tone, ltm_tables, ltm_gained;
static CFArrayRef ltm_average;
static uint32_t ltm_w, ltm_h, ltm_gw, ltm_gh;
static double ltm_gain_made;

/* An LTMLookUpTables blob for WIDTH x HEIGHT: the photograph's tone's tables at GAIN (TONE), else the square root. */
static CFDataRef
ltm_tables_make(uint32_t width, uint32_t height, bool tone, double gain)
{
	uint8_t *blob = malloc(OCF_LTM_GAIN_BYTES);     /* the larger of the two */
	CFDataRef d = NULL;
	size_t n;

	if (blob != NULL) {
		n = tone ? ocf_ltm_gain(blob, OCF_LTM_GAIN_BYTES, width, height, gain) :
		    ocf_ltm_neutral(blob, OCF_LTM_GAIN_BYTES, width, height);
		d = n != 0 ? CFDataCreate(NULL, blob, (CFIndex)n) : NULL;
		free(blob);
	}
	return d;
}

static void
ltm_put(CFMutableDictionaryRef md, uint32_t width, uint32_t height, double gain)
{
	static int on = -1;
	static bool tone;
	CFDataRef tables;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-frame-ltm=0");
		tone = on && oneios_camera_photo_tone_on();
		oneios_camera_say("photographs: %s", !on ? "no LTM metadata (oneios-camera-frame-ltm=0)" : tone ?
		    "LTM metadata on each frame (the photograph's tone: linear 65-entry LTM tables, x1 on an EV0 frame and on the EV- "
		    "frame its gain back to the EV0 level with a shoulder past 0.25 linear; GlobalLTMLookUpTable the identity from "
		    "1/255, GlobalToneCurveLookUpTable the square root; AverageLTM the identity; the SDR and the HLG keys)" :
		    "LTM metadata on each frame (oneios-camera-photo-tone=0: square-root LTM tables, identity global curves and "
		    "AverageLTM; the SDR and the HLG keys)");
	}
	if (!on) {
		return;
	}
	if (tone) {
		oneios_camera_photo_tone_hook();        /* until NRFV4's SoftLTM is there (cheap once done) */
	}
	pthread_mutex_lock(&ltm_lock);
	if (ltm_global_ltm == NULL) {
		uint8_t curve[OCF_TONE_CURVE_BYTES];
		float avg[OCF_AVERAGE_LTM_POINTS];
		CFNumberRef numbers[OCF_AVERAGE_LTM_POINTS];

		ltm_global_ltm = CFDataCreate(NULL, curve, (CFIndex)(tone ? ocf_global_ltm_toe(curve, sizeof(curve)) :
		    ocf_tone_curve_neutral(curve, sizeof(curve))));
		ltm_global_tone = tone ? CFDataCreate(NULL, curve, (CFIndex)ocf_tone_curve_sqrt(curve, sizeof(curve))) :
		    ltm_global_ltm != NULL ? (CFDataRef)CFRetain(ltm_global_ltm) : NULL;
		ocf_average_ltm_neutral(avg);
		for (unsigned i = 0; i < OCF_AVERAGE_LTM_POINTS; i++) {
			numbers[i] = number_f32(avg[i]);
		}
		ltm_average = CFArrayCreate(NULL, (const void **)numbers, OCF_AVERAGE_LTM_POINTS, &kCFTypeArrayCallBacks);
		for (unsigned i = 0; i < OCF_AVERAGE_LTM_POINTS; i++) {
			CFRelease(numbers[i]);
		}
	}
	if (ltm_tables == NULL || ltm_w != width || ltm_h != height) {
		if (ltm_tables != NULL) {
			CFRelease(ltm_tables);
		}
		ltm_tables = ltm_tables_make(width, height, tone, 1.0);
		ltm_w = width, ltm_h = height;
	}
	tables = ltm_tables;
	if (tone && gain > 1.0) {
		/* the EV- frame (the darkest: its tables are the ones NRF applies to the fused frame) */
		if (ltm_gained == NULL || ltm_gain_made != gain || ltm_gw != width || ltm_gh != height) {
			if (ltm_gained != NULL) {
				CFRelease(ltm_gained);
			}
			ltm_gained = ltm_tables_make(width, height, true, gain);
			ltm_gain_made = gain, ltm_gw = width, ltm_gh = height;
		}
		tables = ltm_gained;
	}
	if (tables != NULL && ltm_global_ltm != NULL && ltm_global_tone != NULL && ltm_average != NULL) {
		CFDictionarySetValue(md, md_keys[MDK_LTM], tables);
		CFDictionarySetValue(md, md_keys[MDK_GLOBAL_LTM], ltm_global_ltm);
		CFDictionarySetValue(md, md_keys[MDK_GLOBAL_TONE], ltm_global_tone);
		CFDictionarySetValue(md, md_keys[MDK_AVERAGE_LTM], ltm_average);
		CFDictionarySetValue(md, md_keys[MDK_LTM_HLG], tables);
		CFDictionarySetValue(md, md_keys[MDK_GLOBAL_LTM_HLG], ltm_global_ltm);
		CFDictionarySetValue(md, md_keys[MDK_GLOBAL_TONE_HLG], ltm_global_tone);
		CFDictionarySetValue(md, md_keys[MDK_AVERAGE_LTM_HLG], ltm_average);
	}
	pthread_mutex_unlock(&ltm_lock);
}

/*
 * A lasting check (zm67: "Missing metadata: <private>", the key's name hidden): which keys each photograph frame
 * carries and their types (i an integer number, f a float number, b a boolean, s a string, d a dictionary, dataN N
 * bytes of data, ? another), and the ones it lacks. Two lines a photograph frame:
 *  - "soft LTM keys": the keys Smart HDR's soft LTM reads (-[LTMExtractMetadataV2 extractFrom:toDriverInput:
 *    ltmGeometry:], and +extractAWBMetadataFromMetadata:...'s AWBComboRGain and AWBComboBGain, unsigned shorts);
 *  - "EXIF and statistics keys": what the encoder's EXIF, the gain map's tone mapping (BrightnessValue) and the frame
 *    statistics read (docs/camera-pipeline.md 1.4, 3.3, 3.5). CCT is listed and lacking: the host passes none.
 */
static const char *const ltm_key_names[] = {
	"PortType", "GlobalShutterFlag", "AWBLocked", "ispDGain", "LuxLevel", "AGC", "ExposureTime", "sensorDGain", "SIFRFrame",
	"SIFRExposureBias", "BracketedExposureBias", "HREnabled", "HRGainDownRatio", "ExposureBias", "RealizedExposureBias",
	"ExposureTradeOffRatio", "FaceBasedGlobalExposureBoostRatio", "ColorCorrectionMatrix", "AWBComboRGain", "AWBComboBGain",
};
static const char *const exif_key_names[] = {
	"BrightnessValue", "ISOSpeedRating", "ISOBase", "FocalLength", "FocalLenIn35mmFilm", "Fnumber", "MeteringMode",
	"DigitalZoomRatio", "AWBRGain", "AWBGGain", "AWBBGain", "AWBComboGGain", "CCT", "AELocked", "AELimitsReached", "AEStable",
	"AFLocked", "AFStable", "AFStatus",
};
#define LTM_KEYS (sizeof(ltm_key_names) / sizeof(ltm_key_names[0]))
#define EXIF_KEYS (sizeof(exif_key_names) / sizeof(exif_key_names[0]))
static CFStringRef ltm_keys[LTM_KEYS], exif_keys[EXIF_KEYS];
static pthread_once_t ltm_keys_once = PTHREAD_ONCE_INIT;

static void
keys_find(const char *const *names, CFStringRef *keys, size_t n)
{
	for (size_t i = 0; i < n; i++) {
		char symbol[96];
		CFStringRef k;

		snprintf(symbol, sizeof(symbol), "kFigCaptureStreamMetadata_%s", names[i]);
		k = symbol_string(symbol);
		keys[i] = k != NULL ? (CFStringRef)CFRetain(k) : CFStringCreateWithCString(NULL, names[i], kCFStringEncodingUTF8);
	}
}

static void
ltm_keys_find(void)
{
	keys_find(ltm_key_names, ltm_keys, LTM_KEYS);
	keys_find(exif_key_names, exif_keys, EXIF_KEYS);
}

static void
keys_say(const struct stream *s, CFDictionaryRef md, const char *what, const char *const *names, const CFStringRef *keys, size_t n)
{
	char has[700] = "", lacks[400] = "";
	size_t hn = 0, ln = 0;

	for (size_t i = 0; i < n; i++) {
		CFTypeRef v = keys[i] != NULL ? CFDictionaryGetValue(md, keys[i]) : NULL;
		char type = '?';

		if (v == NULL) {
			ln += (size_t)snprintf(lacks + ln, ln < sizeof(lacks) ? sizeof(lacks) - ln : 0, "%s%s", ln ? "," : "", names[i]);
			ln = ln < sizeof(lacks) ? ln : sizeof(lacks) - 1;
			continue;
		}
		if (CFGetTypeID(v) == CFNumberGetTypeID()) {
			type = CFNumberIsFloatType((CFNumberRef)v) ? 'f' : 'i';
		} else if (CFGetTypeID(v) == CFBooleanGetTypeID()) {
			type = 'b';
		} else if (CFGetTypeID(v) == CFStringGetTypeID()) {
			type = 's';
		} else if (CFGetTypeID(v) == CFDictionaryGetTypeID()) {
			type = 'd';
		} else if (CFGetTypeID(v) == CFDataGetTypeID()) {
			/* data: its length in the line (ColorCorrectionMatrix must be 36 bytes) */
			hn += (size_t)snprintf(has + hn, hn < sizeof(has) ? sizeof(has) - hn : 0, "%s%s=data%ld", hn ? "," : "",
			    names[i], (long)CFDataGetLength((CFDataRef)v));
			hn = hn < sizeof(has) ? hn : sizeof(has) - 1;
			continue;
		}
		hn += (size_t)snprintf(has + hn, hn < sizeof(has) ? sizeof(has) - hn : 0, "%s%s=%c", hn ? "," : "", names[i], type);
		hn = hn < sizeof(has) ? hn : sizeof(has) - 1;
	}
	oneios_camera_say("stream %s: the photograph frame's %s keys: %s; lacks %s", s->camera->name, what, has, ln ? lacks : "none");
}

static void
ltm_keys_say(const struct stream *s, CFDictionaryRef md)
{
	pthread_once(&ltm_keys_once, ltm_keys_find);
	keys_say(s, md, "soft LTM", ltm_key_names, ltm_keys, LTM_KEYS);
	keys_say(s, md, "EXIF and statistics", exif_key_names, exif_keys, EXIF_KEYS);
}

/*
 * The tags of a photograph's frame (ocf_still_plan) in its metadata MD: CMCapture finds the frame by them. NRF takes
 * the frame whose RequestedExposureBias is below 0 as the EV- one (README "The photograph's EV- frame"): each frame
 * of a photograph says its bias in EV, and carries the LTM metadata of its size F (ltm_put; GAIN: its tables' gain, 1
 * but on the EV- frame, the photograph's tone).
 */
static void
still_tag_put(CFMutableDictionaryRef md, const struct ocf_still_frame *tag, const struct oneios_camera_frame *f,
    double gain)
{
	if (tag->pre_bracket) {
		CFDictionarySetValue(md, md_keys[MDK_PRE_BRACKET], kCFBooleanTrue);
	}
	if (tag->sequence >= 0) {
		md_put(md, MDK_BRACKET_SEQUENCE, number_s32(tag->sequence));
	}
	md_put(md, MDK_REQUESTED_BIAS, number_f32((float)tag->bias_milli / 1000.0f));
	ltm_put(md, f->width, f->height, gain);
}

static CFNumberRef
number_f32(float v)
{
	return CFNumberCreate(NULL, kCFNumberFloat32Type, &v);
}

/* A CGRect's dictionary representation ({ X, Y, Width, Height }, as CGRectCreateDictionaryRepresentation makes it). */
static CFDictionaryRef
rect_dict(double x, double y, double w, double h)
{
	CFMutableDictionaryRef d = new_dict();

	put(d, "X", number_f(x));
	put(d, "Y", number_f(y));
	put(d, "Width", number_f(w));
	put(d, "Height", number_f(h));
	return d;
}

/* Called with s->lock held: the format's metadata (md_base), made again when the format changed. */
/* The frame's pinhole focal length in pixels of its WxH picture (MDK_PINHOLE). */
static double lens_of_wide(enum lens lens);

static float
pinhole_px(const struct stream *s, int w, int h)
{
	double equiv = s->camera->front ? OCF_FRONT_EQUIV35_MM :
	    OCF_WIDE_EQUIV35_MM * (s->camera->lens != LENS_NONE ? lens_of_wide(s->camera->lens) : 1);

	return (float)ocf_pinhole_focal_px(equiv, w, h);
}

/* The frame's QuadraBinningFactor (ocf_frame_quadra_binning): the front camera's tuning has no Quadra entries. */
static int
frame_qbf(const struct stream *s)
{
	return ocf_frame_quadra_binning(!s->camera->front || oneios_camera_boot_arg("oneios-camera-front-qbf=1"));
}

static CFDictionaryRef
frame_metadata_base(struct stream *s)
{
	CFMutableDictionaryRef d, centre;
	int w, h;

	if (s->md_base != NULL && s->md_format == s->format_index) {
		return s->md_base;
	}
	pthread_once(&md_keys_once, md_keys_find);
	active_format_dims(s, &w, &h);
	d = new_dict();
	CFDictionarySetValue(d, md_keys[MDK_PORT], s->port);
	/* 1 on the back, 0 on the front (V54 has no Quadra tuning for it: ocf_frame_quadra_binning); boot argument
	 * oneios-camera-front-qbf=1 gives the front 1 again (the rollback) */
	md_put(d, MDK_QBF, number_s32(frame_qbf(s)));
	/*
	 * The sensor ID of each frame (zm43, zm45: every photograph -12780). NRFV4's -[UBProcessorV4
	 * requestTuningParametersIfNeeded:cfp:] looks the frame's tuning up by its metadata SensorID (an NSNumber; the keys
	 * are CameraSetup's DefaultSensorIDs, "0x0903", read as numbers by -[NRFProcessorV4 getOptions:]) in _tuningParams and
	 * _tuningParamsPlist; with no SensorID both are nil and addFrame: answers -73247, so BWNRFProcessorController skipped
	 * every bracket frame after the first ("Skipped adding frame number 2 of 4 (requestErr:-73247)") and the photograph
	 * failed at BWPhotonicEngineNode.m:9141. +[FigCaptureCameraParameters sensorIDStringFromMetadata:] reads the same
	 * key as a number ("0x%04x" of its intValue). The stream's ModuleInfo sensor ID (CameraSetup.plist DefaultSensorIDs).
	 * Boot argument oneios-camera-frame-sensor-id=0 leaves it out (the rollback).
	 */
	if (s->sensor_id != 0 && !oneios_camera_boot_arg("oneios-camera-frame-sensor-id=0")) {
		md_put(d, MDK_SENSOR_ID, number_s32(s->sensor_id));
	}
	/* The ISP's tone curve of the frame (zm49: with the SensorID the tuning was found, then UBProcessorV4.m:1111
	 * "_nrfPlist->denoiseAndSharpening" and -73247): frame_tone_curve. */
	if (frame_tone_curve() != 0) {
		md_put(d, MDK_TONE_CURVE, number_s32(frame_tone_curve()));
	}
	md_put(d, MDK_TOTAL_CROP, rect_dict(0, 0, w, h));
	md_put(d, MDK_RAW_VALID, rect_dict(0, 0, w, h));
	md_put(d, MDK_RAW_CROP, rect_dict(0, 0, w, h));
	md_put(d, MDK_VALID, rect_dict(0, 0, w, h));
	/* the raw sensor is the format's whole picture, read from row 0: FigMotionComputeFramePTSOffsetFromISPCrop's
	 * offset is (crop y 0 - readout y 0) x skew / RawSensorHeight = 0 (ocf_pts_offset_s) */
	md_put(d, MDK_RAW_W, number_s32(w));
	md_put(d, MDK_RAW_H, number_s32(h));
	md_put(d, MDK_READOUT, rect_dict(0, 0, w, h));
	centre = new_dict();
	put(centre, "X", number_f(w / 2.0));
	put(centre, "Y", number_f(h / 2.0));
	md_put(d, MDK_CENTRE, centre);
	md_put(d, MDK_FOCUS, number_s32(128));
	md_put(d, MDK_FOCAL, number_f32((float)s->camera->focal_length));
	md_put(d, MDK_PRACTICAL, number_f32((float)s->camera->focal_length));
	/* The focal length in the frame's pixels (zm49-zm52: "pinholeCameraFocalLength != 0.0f" at
	 * BWPreviewGyroStabilization.m:946, in _getAllMetadataFromDictionary:cameraMetadata:, 2646 times in zm51, then
	 * :978/:1425 -12783 and BWPreviewStabilizationNode.m:341 each frame; BWAdaptiveCorrectionPreviewRegistration.m:818
	 * "focalLength[i]" reads it from the wider and the narrower lens's metadata at a lens switch, zm52). From the
	 * picture the frame really has: the phone's wide camera at about 24 mm (35 mm equivalent), the other back lenses at
	 * their share of the zoom (lens_of_wide), the front one at 26 mm (ocf_pinhole_focal_px). */
	md_put(d, MDK_PINHOLE, number_f32(pinhole_px(s, w, h)));
	md_put(d, MDK_TARGET_F, number_f32((float)s->camera->f_number));
	md_put(d, MDK_F, number_f32((float)s->camera->f_number));
	md_put(d, MDK_AE_SIGNALS, number_s32(0));
	md_put(d, MDK_EXPOSURE_MODE, number_s32(2)); /* continuous auto exposure */
	/* The HAL runs its own AE, AWB and AF: their state as settled (BWFrameStatistics aeStable, awbStable; afStatus 4 is
	 * what -[BWBravoStreamSelector _focusIsStable:] takes as focused) and an indoor light level, a guess. A frame with the
	 * host's capture result says its own AE, AWB and AF states over these (2026-12-11, frame_states_put); LuxLevel stays
	 * 400 (it feeds the scene flags: low light means auto flash and Night mode, which this port does not serve).
	 * Without them the stream selector never found the telephoto's exposure and focus
	 * stable enough to switch to it, and 4x stayed a crop of the wide camera (zm13 2026-12-10). */
	CFDictionarySetValue(d, md_keys[MDK_AE_STABLE], kCFBooleanTrue);
	CFDictionarySetValue(d, md_keys[MDK_AWB_STABLE], kCFBooleanTrue);
	md_put(d, MDK_AF_STATUS, number_s32(4));
	md_put(d, MDK_LUX, number_s32(400));
	/*
	 * The digital gains and the exposure compensation (zm65: Smart HDR's soft LTM, -[LTMExtractMetadataV2
	 * extractFrom:toDriverInput:ltmGeometry:], requires ispDGain, AGC, sensorDGain and ExposureBias beside LuxLevel and
	 * ExposureTime; without ispDGain it failed "ispDGain is nil", LTMProcessor -74476, "ltmEV0Metadata is nil",
	 * UBProcessorV4 -73378, -12780). The HAL's picture is gained already: both digital gains 1.0 (8.8 fixed point),
	 * no compensation; AGC is the frame's own (frame_gains_put). Rollback: oneios-camera-frame-gains=0.
	 */
	if (frame_gains_on()) {
		md_put(d, MDK_ISP_DGAIN, number_s32((int32_t)OCF_GAIN_UNITY));
		md_put(d, MDK_SENSOR_DGAIN, number_s32((int32_t)OCF_GAIN_UNITY));
		md_put(d, MDK_EXPOSURE_BIAS, number_f32(0.0f));
		md_put(d, MDK_AGC, number_s32((int32_t)OCF_GAIN_UNITY));
		/*
		 * zm67: then "Missing metadata: <private>", the same -74476 and -12780. The method also collects into a list,
		 * and fails when it is not empty: RealizedExposureBias (unless the processor preserves the exposure bias),
		 * ExposureTradeOffRatio, FaceBasedGlobalExposureBoostRatio, and SIFRExposureBias on a SIFR frame or processor.
		 * Neutral values: no bias realized (a biased frame gets its own, frame_gains_put), ratios 1.0.
		 */
		md_put(d, MDK_REALIZED_BIAS, number_f32(0.0f));
		md_put(d, MDK_TRADEOFF, number_f32(1.0f));
		md_put(d, MDK_FACE_BOOST, number_f32(1.0f));
		md_put(d, MDK_SIFR_BIAS, number_f32(0.0f));
		/*
		 * zm68: then LTMExtractMetadataV2.mm:1050 and :353 "Missing or incorrect global CCM": the same method reads
		 * ColorCorrectionMatrix, 9 float32 as 36 bytes of data (+extractCCMFromMetadata:toDriverInput:, x 4096 into
		 * int16). The HAL's picture is colour corrected already: the identity.
		 */
		{
			uint8_t ccm[OCF_CCM_BYTES];

			md_put(d, MDK_CCM, CFDataCreate(NULL, ccm, (CFIndex)ocf_ccm_identity(ccm, sizeof(ccm))));
		}
	}
	/*
	 * EXIF, the frame statistics' lock flags and the white balance gains (2026-12-11, docs/camera-pipeline.md 1.4, 3.5).
	 * What only the lens decides is here; BrightnessValue and ISOSpeedRating are the frame's own (frame_exif_put).
	 *  - FocalLenIn35mmFilm: FigCaptureMetadataUtilitiesCreateMetadataAttachments reads it as a double above 0 and
	 *    writes EXIF's FocalLenIn35mmFilm; the lens's 35 mm equivalent, the one the pinhole focal length is made of.
	 *  - MeteringMode: an int; without it EXIF says 1 (average). 5 (pattern), as an iPhone says (a documented value:
	 *    the host passes no metering mode).
	 *  - DigitalZoomRatio 1.0: the picture is the lens's whole field (EXIF writes it only above 1; CMCapture scales it
	 *    for its own crop).
	 *  - ISOBase: the ISO of AGC 1.0 (EXIF's ISO from it as an int, the frame statistics as a float): 100, ocf_agc's unit.
	 *  - AELocked, AELimitsReached, AFLocked, AWBLocked NO (booleans in _fs_updateFrameStatisticsWithFrameMetadata,
	 *    NRF and the soft LTM): the HAL's AE, AF and AWB run on their own, nothing of iOS locks them. AFStable YES beside
	 *    AFStatus 4 (the maker note, BWStillImageTimeMachine). Each is the value a missing key reads as. A frame with the
	 *    host's capture result (2026-12-11) says its own locks and AFStable from the HAL's states (frame_states_put);
	 *    AELimitsReached stays NO unless oneios-camera-frame-ae-limits=1 (YES enters the scene flags).
	 * Rollback: oneios-camera-frame-exif=0.
	 */
	if (frame_exif_on()) {
		double equiv = s->camera->front ? OCF_FRONT_EQUIV35_MM :
		    OCF_WIDE_EQUIV35_MM * (s->camera->lens != LENS_NONE ? lens_of_wide(s->camera->lens) : 1);

		if (ocf_focal_35mm(equiv) != 0) {
			md_put(d, MDK_FOCAL_35, number_s32((int32_t)ocf_focal_35mm(equiv)));
		}
		md_put(d, MDK_METERING, number_s32(OCF_METERING_PATTERN));
		md_put(d, MDK_DIGITAL_ZOOM, number_f32(1.0f));
		md_put(d, MDK_ISO_BASE, number_s32((int32_t)OCF_ISO_BASE));
		CFDictionarySetValue(d, md_keys[MDK_AE_LOCKED], kCFBooleanFalse);
		CFDictionarySetValue(d, md_keys[MDK_AE_LIMITS], kCFBooleanFalse);
		CFDictionarySetValue(d, md_keys[MDK_AF_LOCKED], kCFBooleanFalse);
		CFDictionarySetValue(d, md_keys[MDK_AWB_LOCKED], kCFBooleanFalse);
		CFDictionarySetValue(d, md_keys[MDK_AF_STABLE], kCFBooleanTrue);
	}
	/*
	 * The white balance gains: 1.0 each, 4096 (OCF_AWB_GAIN_UNITY). The HAL's YUV is white balanced already, so these
	 * are not the sensor's gains but what the picture still needs: none. Read in 24B156:
	 *  - NRFV4 _getExposureParameters takes each of the six as an int and 4096.0 when it is missing (no change there);
	 *    +[CMISoftwareFlashRenderingCommon getWhiteBalanceGains:outputVector:] divides R and B by G;
	 *  - +[LTMExtractMetadataV2 extractAWBMetadataFromMetadata:...] (Smart HDR's soft LTM) reads AWBComboRGain and
	 *    AWBComboBGain as unsigned shorts with no default: a missing key gave it gains of 0;
	 *  - _fs_updateFrameStatisticsWithFrameMetadata keeps the six as unsigned shorts, and _BWCopyWhiteBalanceMetadata
	 *    copies them for the maker note.
	 * CCT is not sent: the host passes no colour temperature, and NRF reads a missing one as 0 (not known).
	 * Rollback: oneios-camera-frame-awb=0.
	 */
	if (frame_awb_on()) {
		for (int k = MDK_AWB_R; k <= MDK_AWB_COMBO_B; k++) {
			md_put(d, k, number_s32((int32_t)OCF_AWB_GAIN_UNITY));
		}
	}
	/* a subject 2 m away (centimetres, as CameraSetup's TooCloseFocusDistanceThreshold 21..100) and a clean picture
	 * (NormalizedSNR, TooDarkNormalizedSNRThreshold 22.2): with neither, the selector kept the wide lens at 8x for
	 * reason 1 (zm14 2026-12-10). The HAL makes the real choice of lens and focus from the zoom it is sent. */
	md_put(d, MDK_FOCUS_DISTANCE, number_f32(200.0f));
	md_put(d, MDK_SNR, number_f32(40.0f));
	/* The ISP's autofocus recommends the primary lens (V54's autoFocusRecommendedPrimaryPortTypeEnabled; read by
	 * -[BWFrameStatisticsByPortType _updateAutoFocusRecommendedPortTypesWithFrameMetadata:]): the narrowest lens, so that
	 * autofocus never holds the zoom on a wider lens. The HAL does its own close-focus fallback between its cameras.
	 * Without it the selector kept the wide lens at 4x and 8x ("reason changed from 0 to 1", zm14 to zm17). */
	if (s->camera->lens != LENS_NONE && port_tele != NULL) {
		CFDictionarySetValue(d, md_keys[MDK_AF_PRIMARY], port_tele);
	}
	if (s->md_base != NULL) {
		CFRelease(s->md_base);
	}
	s->md_base = d;
	s->md_format = s->format_index;
	s->md_motion_said = false;
	oneios_camera_say("stream %s: frame metadata for format %d: sensor rects 0,0 %dx%d, f/%.1f, %.1f mm, "
	    "pinhole %.0f px, focus 128, "
	    "sensor ID 0x%04x%s, tone curve %s, QuadraBinningFactor %d%s, ISPMotionData each frame", s->camera->name,
	    s->format_index, w, h,
	    s->camera->f_number, s->camera->focal_length, (double)pinhole_px(s, w, h), (unsigned)s->sensor_id,
	    s->sensor_id == 0 ? " (none: NRF finds no tuning, photographs fail -73247)" :
	    oneios_camera_boot_arg("oneios-camera-frame-sensor-id=0") ? " not in the frames (oneios-camera-frame-sensor-id=0)" : "",
	    frame_tone_curve() != 0 ? "1 (NRF: DefaultUBMode tuning)" :
	    "none (oneios-camera-frame-tone-curve=0: NRF asks ToneMappedUB tuning, V54 has none, photographs fail -73247)",
	    frame_qbf(s), frame_qbf(s) == 1 ? " (NRF: the Quadra tuning)" : " (NRF: the plain tuning)");
	return d;
}

/*
 * The secondary lenses' metadata in the master's frames (zm13 2026-12-10): -[BWFrameStatisticsByPortType
 * updateWithFrameMetadata:updateFocusDistance:] takes the statistics of every lens but the master from the master
 * frame's SynchronizedStreamsSlaveMetadataByPortType ({port: metadata}), as an iPhone's ISP gives them. Without it the
 * telephoto had no statistics, BWBravoStreamSelector never made it the master, and 4x was a crop of the wide picture
 * (the HAL kept zoom 1.00). Each back lens that is not the master keeps a copy of its latest frame's metadata here
 * (once a camera frame, not once an output); the master's frames carry those of the last MD_SHARE_FRAMES frames. The
 * lock is a leaf: taken with a stream's lock held, never the other way.
 */
#define MD_SHARE_FRAMES 30
static pthread_mutex_t md_share_lock = PTHREAD_MUTEX_INITIALIZER;
static struct {
	CFStringRef port;
	CFDictionaryRef md;
	uint64_t capture_id;
	uint64_t tick;                  /* the hub's frame count when kept (hub_tick) */
} md_share[LENS_TELE + 1];
static _Atomic uint64_t hub_tick;      /* the hub's frames read since it started (worker) */

static void
md_share_frame(const struct stream *s, CFMutableDictionaryRef m, uint64_t capture_id, bool is_master)
{
	enum lens lens = s->camera->lens;
	CFMutableDictionaryRef slaves = NULL;

	if (lens == LENS_NONE || lens > LENS_TELE) {
		return;
	}
	pthread_mutex_lock(&md_share_lock);
	if (!is_master) {
		if (md_share[lens].md == NULL || md_share[lens].capture_id != capture_id) {
			if (md_share[lens].md != NULL) {
				CFRelease(md_share[lens].md);
			}
			md_share[lens].md = CFDictionaryCreateCopy(NULL, m);
			md_share[lens].port = s->port;
			md_share[lens].capture_id = capture_id;
			md_share[lens].tick = atomic_load(&hub_tick);
		}
	} else {
		for (int l = LENS_WIDE; l <= LENS_TELE; l++) {
			/* in the hub's frames, not the camera's: at 3 fps the host made 10 frames a read, and a lens
			 * shared every 5 reads looked 50 frames old (zm52: "1 secondary" and "2" in turn, 17 times in 40 s) */
			int64_t age = (int64_t)(atomic_load(&hub_tick) - md_share[l].tick);

			if (l == (int)lens || md_share[l].md == NULL || age > MD_SHARE_FRAMES || age < 0) {
				continue;
			}
			if (slaves == NULL) {
				slaves = new_dict();
			}
			CFDictionarySetValue(slaves, md_share[l].port, md_share[l].md);
		}
	}
	pthread_mutex_unlock(&md_share_lock);
	if (is_master) {
		/* said when the count changes (a lasting line): 2 on a Triple camera while every lens is fed */
		static _Atomic long said_count = -1;
		long count = slaves != NULL ? (long)CFDictionaryGetCount(slaves) : 0;

		if (atomic_exchange(&said_count, count) != count) {
			oneios_camera_say("lens: %s's frames carry the metadata of %ld secondary lens(es)%s", s->camera->name, count,
			    count == 0 ? " (none recent: BWBravoStreamSelector keeps the master, iOS crops it)" : "");
		}
	}
	if (slaves != NULL) {
		md_put(m, MDK_SLAVES, slaves);
	}
}

/*
 * The capture result of the frame the hub read last (2026-12-11, the reader's ONEIOS_CAMERA_META): frame_metadata runs
 * within give_frame and md_share_only of that frame, so the hub keeps it here beside the header it read;
 * frame_meta_of gives it for that header only (NULL: none came, or another frame). A still given on the still queue
 * (still_run) carries its own copy beside its own header (still_meta, still_meta_for: the still queue's, one still at a
 * time), since the hub reads on meanwhile.
 */
static struct oneios_camera_meta hub_meta, still_meta;
/* the cover of the HAL's lens changes (hub_cover_read): when it was armed, the copies handed out, and the capture IDs they
 * took (each frame's ID is its sequence and the copies before it) */
static _Atomic uint64_t cover_armed_ns, cover_copies_total, capture_id_shift;
static void cover_arm(void);
static const struct oneios_camera_frame *_Atomic hub_meta_for;
static const struct oneios_camera_frame *_Atomic still_meta_for;

static const struct oneios_camera_meta *
frame_meta_of(const struct oneios_camera_frame *f)
{
	if (f == NULL) {
		return NULL;
	}
	if (f == atomic_load(&still_meta_for)) {
		return still_meta.known != 0 ? &still_meta : NULL;
	}
	return f == atomic_load(&hub_meta_for) && hub_meta.known != 0 ? &hub_meta : NULL;
}

/* Whether the frames send the computed AELimitsReached (oneios-camera-frame-ae-limits=1; ocf_frame_exposure). Said once. */
static bool
frame_ae_limits_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = oneios_camera_boot_arg("oneios-camera-frame-ae-limits=1");
		oneios_camera_say("frames: AELimitsReached %s", on ? "the host's (oneios-camera-frame-ae-limits=1: YES in low light "
		    "enters the scene flags, auto flash and Night mode)" : "NO (computed for the line only; "
		    "oneios-camera-frame-ae-limits=1 sends it)");
	}
	return on > 0;
}

/* A float key made again only when its value (x 1000) changes. */
static void
md_number_cached(CFMutableDictionaryRef m, int key, CFNumberRef *cache, uint32_t *cached, double value)
{
	uint32_t milli = (uint32_t)(value * 1000.0 + 0.5);

	if (*cache == NULL || *cached != milli) {
		if (*cache != NULL) {
			CFRelease(*cache);
		}
		*cache = number_f32((float)value);
		*cached = milli;
	}
	if (*cache != NULL) {
		CFDictionarySetValue(m, md_keys[key], *cache);
	}
}

/*
 * Called with s->lock held: the frame's own values of the host's capture result in M over the base's (2026-12-11,
 * ocf_frame_exposure; frame_exif_on): AEStable, AWBStable and AFStable from the HAL's AE, AWB and AF states, the lock
 * flags, AELimitsReached (with frame_ae_limits_on), and Fnumber and FocalLength when the result's focal length is the
 * stream's lens (a logical back camera gives one result for whichever lens it uses). LuxLevel stays the base's 400:
 * it feeds the scene flags (low light: auto flash, capture type 2; Night mode, type 11), which this port does not
 * serve. The AWB gains stay the base's 4096: the HAL's picture is white balanced already, and every key that would
 * carry the real gains (AWBRGain ..., _BWCopyWhiteBalanceMetadata's for the maker note) is the one the fusion reads.
 * Says the "the host's exposure" line at the stream's first such frame and when a state changes (at most once a second).
 */
static void
frame_states_put(struct stream *s, CFMutableDictionaryRef m, const struct oneios_camera_meta *cm)
{
	struct ocf_frame_exposure e;
	uint32_t states;
	uint64_t now;

	if (cm == NULL || !frame_exif_on()) {
		return;
	}
	ocf_frame_exposure(cm, &e);
	if (cm->known & ONEIOS_CAMERA_META_AE_STATE) {
		CFDictionarySetValue(m, md_keys[MDK_AE_STABLE], e.ae_stable ? kCFBooleanTrue : kCFBooleanFalse);
		CFDictionarySetValue(m, md_keys[MDK_AE_LOCKED], e.ae_locked ? kCFBooleanTrue : kCFBooleanFalse);
	}
	if (frame_ae_limits_on()) {
		CFDictionarySetValue(m, md_keys[MDK_AE_LIMITS], e.ae_limits ? kCFBooleanTrue : kCFBooleanFalse);
	}
	if (cm->known & ONEIOS_CAMERA_META_AWB_STATE) {
		CFDictionarySetValue(m, md_keys[MDK_AWB_STABLE], e.awb_stable ? kCFBooleanTrue : kCFBooleanFalse);
		CFDictionarySetValue(m, md_keys[MDK_AWB_LOCKED], e.awb_locked ? kCFBooleanTrue : kCFBooleanFalse);
	}
	if (cm->known & ONEIOS_CAMERA_META_AF_STATE) {
		CFDictionarySetValue(m, md_keys[MDK_AF_STABLE], e.af_stable ? kCFBooleanTrue : kCFBooleanFalse);
		CFDictionarySetValue(m, md_keys[MDK_AF_LOCKED], e.af_locked ? kCFBooleanTrue : kCFBooleanFalse);
	}
	if (ocf_focal_matches(e.focal_mm, s->camera->focal_length)) {
		md_number_cached(m, MDK_FOCAL, &s->md_focal, &s->md_focal_um, e.focal_mm);
		if (e.f_number > 0.0) {
			md_number_cached(m, MDK_F, &s->md_fnumber, &s->md_fnumber_milli, e.f_number);
		}
	}
	states = ocf_exposure_states(cm);
	now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	if (!s->md_meta_said || (states != s->md_meta_states && now - s->md_meta_said_ns >= 1000000000ull)) {
		char line[320];

		ocf_frame_exposure_line(line, sizeof(line), cm);
		oneios_camera_say("stream %s: %s%s", s->camera->name, line, s->md_meta_said ? " (a state changed)" : "");
		s->md_meta_said = true;
		s->md_meta_states = states;
		s->md_meta_said_ns = now;
	}
}

/*
 * Called with s->lock held: the frame's BrightnessValue and ISOSpeedRating in M (2026-12-11, docs/camera-pipeline.md
 * 3.3, 3.5; frame_exif_on). BrightnessValue is REQUIRED by -[BWFlexGTCNode renderSampleBuffer:forInput:] once a
 * photograph has a gain map (BWFlexGTCNode.m:196, read as a float) and copied into EXIF; ISOSpeedRating is read as a
 * float and snapped to EXIF's ISO table (FigCaptureMetadataUtilitiesCreateMetadataAttachments). Both from the host's
 * exposure of the frame: its capture result when the host gives one (2026-12-11: the HAL's sensitivity x post-raw
 * boost, its exposure time and f-number; frame_meta_of), else the header's mode (microseconds) and gain (ISO x 256 /
 * 100) with the lens's f-number (ocf_brightness_value); a frame the host exposed at a bias (the EV- frame) saw the same
 * scene, so its bias is taken out again. Without the host's exposure (an older host): the Bv of the 400 lux LuxLevel
 * says, and no ISOSpeedRating.
 * LuxLevel itself stays the fixed 400 (it feeds the scene flags and the lens selector): the line says the lux this
 * exposure means beside it, once since the graph started the stream. The CFNumbers are made again only on a change.
 */
static void
frame_exif_put(struct stream *s, CFMutableDictionaryRef m, const struct oneios_camera_frame *f,
    const struct ocf_motion_times *t, bool say)
{
	const struct oneios_camera_meta *cm = frame_meta_of(f);
	struct ocf_frame_exposure e;
	bool from_meta, known;
	double bv;
	unsigned iso;

	ocf_frame_exposure(cm, &e);
	from_meta = e.iso != 0 && e.exposure_s > 0.0;
	known = from_meta || (f->mode != 0 && f->gain != 0);
	if (from_meta) {
		bv = ocf_brightness_value_iso(e.exposure_s, e.iso, e.f_number > 0.0 ? e.f_number : s->camera->f_number);
		iso = e.iso;
	} else {
		bv = ocf_brightness_value(known ? t->exposure_s : 0.0, f->gain, s->camera->f_number);
		iso = known ? ocf_iso(f->gain) : 0;
	}

	if (!frame_exif_on()) {
		return;
	}
	if (known) {
		bv += (double)(int32_t)f->margin / 1000.0;
		bv = bv < OCF_BV_MIN ? OCF_BV_MIN : bv > OCF_BV_MAX ? OCF_BV_MAX : bv;
	}
	if (s->md_bv == NULL || s->md_bv_value != (float)bv) {
		if (s->md_bv != NULL) {
			CFRelease(s->md_bv);
		}
		s->md_bv = number_f32((float)bv);
		s->md_bv_value = (float)bv;
	}
	if (s->md_bv != NULL) {
		CFDictionarySetValue(m, md_keys[MDK_BRIGHTNESS], s->md_bv);
	}
	if (iso != 0) {
		if (s->md_iso == NULL || s->md_iso_value != iso) {
			if (s->md_iso != NULL) {
				CFRelease(s->md_iso);
			}
			s->md_iso = number_s32((int32_t)iso);
			s->md_iso_value = iso;
		}
		if (s->md_iso != NULL) {
			CFDictionarySetValue(m, md_keys[MDK_ISO], s->md_iso);
		}
	}
	frame_states_put(s, m, cm);
	if (say) {
		oneios_camera_say("stream %s: exposure metadata: BrightnessValue %.2f (%s; about %.0f lux by it, LuxLevel says "
		    "400), ISOSpeedRating %u%s, ISOBase %u, f/%.1f", s->camera->name, bv,
		    from_meta ? "the HAL's capture result: exposure time, sensitivity x boost, f-number" :
		    known ? "the host's exposure time and ISO" : "not known: the 400 lux LuxLevel says", ocf_lux_of_bv(bv), iso,
		    iso != 0 ? "" : " (none sent: the host gives no ISO)", OCF_ISO_BASE,
		    e.f_number > 0.0 ? e.f_number : s->camera->f_number);
	}
}

/*
 * Called with s->lock held: the frame's ExposureTime, FrameRollingShutterSkew and RollingShutterSkew in M (README "The
 * movie's video stabilization"), from the frame header when the host fills it, else estimated from the rate
 * (ocf_motion_times). The CFNumbers are kept in the stream and made again only when a value changes. Says once since
 * the graph started the stream (or the format changed) what the motion code is given: "stream NAME: motion metadata:
 * ...". ISPHallData is not given (no lens position readout): CMCapture and VIS take a frame without it as one whose
 * lens did not move.
 */
static void
motion_metadata_put(struct stream *s, CFMutableDictionaryRef m, const struct oneios_camera_frame *f, uint32_t fps)
{
	struct ocf_motion_times t;
	bool first;
	int w, h;

	ocf_motion_times(fps, f->exposure_lines, f->line_ns, f->sensor_h != 0 ? f->sensor_h : f->height, &t);
	if (f->mode != 0) {
		/* the host's exposure time of the frame (2026-12-10: header mode, microseconds; a biased frame's own) */
		t.exposure_s = f->mode / 1e6;
		t.exposure_estimated = false;
	}
	{
		/* the capture result's, in nanoseconds (2026-12-11) */
		const struct oneios_camera_meta *cm = frame_meta_of(f);

		if (cm != NULL && (cm->known & ONEIOS_CAMERA_META_EXPOSURE) && cm->exposure_ns != 0) {
			t.exposure_s = (double)cm->exposure_ns / 1e9;
			t.exposure_estimated = false;
		}
	}
	if (s->md_exposure == NULL || s->md_exposure_s != t.exposure_s) {
		if (s->md_exposure != NULL) {
			CFRelease(s->md_exposure);
		}
		s->md_exposure = CFNumberCreate(NULL, kCFNumberFloat64Type, &t.exposure_s);
		s->md_exposure_s = t.exposure_s;
	}
	if (s->md_skew == NULL || s->md_skew_us != t.skew_us) {
		if (s->md_skew != NULL) {
			CFRelease(s->md_skew);
		}
		s->md_skew = number_s32(t.skew_us);
		s->md_skew_us = t.skew_us;
	}
	if (s->md_exposure != NULL) {
		CFDictionarySetValue(m, md_keys[MDK_EXPOSURE_TIME], s->md_exposure);
	}
	if (s->md_skew != NULL) {
		CFDictionarySetValue(m, md_keys[MDK_FRAME_SKEW], s->md_skew);
		CFDictionarySetValue(m, md_keys[MDK_SKEW], s->md_skew);
	}
	/* a frame the host exposed at a bias realized it (Smart HDR's EV- frame): its RealizedExposureBias, in EV */
	if (frame_gains_on() && (int32_t)f->margin != 0) {
		md_put(m, MDK_REALIZED_BIAS, number_f32((float)(int32_t)f->margin / 1000.0f));
	}
	/* the frame's analog gain (ocf_agc), made again only when it changes; the base's 1.0 when the host gives none */
	if (frame_gains_on() && f->gain > OCF_GAIN_UNITY) {
		unsigned agc = ocf_agc(f->gain);

		if (s->md_agc == NULL || s->md_agc_value != agc) {
			if (s->md_agc != NULL) {
				CFRelease(s->md_agc);
			}
			s->md_agc = number_s32((int32_t)agc);
			s->md_agc_value = agc;
		}
		if (s->md_agc != NULL) {
			CFDictionarySetValue(m, md_keys[MDK_AGC], s->md_agc);
		}
	}
	first = !s->md_motion_said;
	if (!s->md_motion_said) {
		s->md_motion_said = true;
		active_format_dims(s, &w, &h);
		oneios_camera_say("stream %s: motion metadata: ExposureTime %.5f s (%s), FrameRollingShutterSkew = "
		    "RollingShutterSkew %d us (%s), RawSensorWidth %d, RawSensorHeight %d, SensorReadoutRect 0,0 %dx%d, "
		    "PTS offset %.6f s, ISPMotionData 1 sample a frame, ISPHallData none", s->camera->name, t.exposure_s,
		    t.exposure_estimated ? "estimate: half the frame interval" : "the host's", (int)t.skew_us,
		    t.skew_estimated ? "estimate: 3/4 of the frame interval, at most 33 ms" : "the host's line time",
		    w, h, w, h, ocf_pts_offset_s(0, 0, t.skew_us, h));
	}
	frame_exif_put(s, m, f, &t, first);
}

/* Called with s->lock held: this frame's metadata dictionary (a new mutable copy; the caller releases it). */
static CFMutableDictionaryRef
frame_metadata(struct stream *s, uint64_t pts_units, const struct oneios_camera_frame *f)
{
	CMBaseObjRef master = atomic_load(&lens_master);
	uint64_t capture_id = f->sequence + atomic_load(&capture_id_shift);  /* a copy's own (hub_cover_read) */
	uint32_t fps = f->fps;
	int64_t id = (int64_t)capture_id;
	CFMutableDictionaryRef m = CFDictionaryCreateMutableCopy(NULL, 0, frame_metadata_base(s));
	unsigned char motion[OCF_ISP_MOTION_SIZE];

	ocf_isp_motion_data(motion, pts_units);
	md_put(m, MDK_MOTION, CFDataCreate(NULL, motion, sizeof(motion)));
	motion_metadata_put(s, m, f, fps);
	/* the frame's own time, as the PixelBufferHandler gets it (deliver_locked) */
	md_put(m, MDK_ORIGINAL_PTS, CMTimeCopyAsDictionary(CMClockMakeHostTimeFromSystemUnits(pts_units), NULL));
	/* the camera frame this picture is, the same number in every lens given it (the hub's one frame), and whether this
	 * lens is the group's master: BWSlaveFrameSynchronizerNode pairs a master frame with the secondary frames of its
	 * capture ID (zm11 2026-12-10: without them every Triple preview frame was dropped, "Dropped preview frame ... due to:
	 * VideoDeviceDroppedFrame" 10047 times in 2 minutes, and the preview stayed black). A lens outside a group is its own
	 * master. */
	md_put(m, MDK_CAPTURE_ID, CFNumberCreate(NULL, kCFNumberSInt64Type, &id));
	CFDictionarySetValue(m, md_keys[MDK_IS_MASTER], master == NULL || stream_of(master) == s ? kCFBooleanTrue : kCFBooleanFalse);
	/* the rate the camera runs at: -[BWPreviewStitcherTransitionCoordinator updateWithFramePairInfo:...] takes its
	 * _currentFrameRate from the narrower lens's CurrentFrameRate, and the recentering spring ramp of a lens switch
	 * (-[BWRamp startSpringRampFrom:...frameRate:]) throws "Invalid frame rate" at 0 (zm12 2026-12-10: cameracaptured
	 * aborted at every switch to the ultra-wide, NSInvalidArgumentException, 73 times) */
	md_put(m, MDK_FRAME_RATE, number_f32(fps > 0 ? (float)fps : 30.0f));
	md_share_frame(s, m, capture_id, master == NULL || stream_of(master) == s);
	return m;
}

/* Rollback: oneios-camera-secondary-md=0, the secondaries' metadata only from the frames they are given (zm34 to zm51). */
static bool
secondary_md_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-secondary-md=0");
		if (!on) {
			oneios_camera_say("oneios-camera-secondary-md=0: a secondary lens given no frame shares no metadata");
		}
	}
	return on > 0;
}

/*
 * A back lens the hub gives no frame this time (a secondary whose StreamingOutputsEnabled is 0, or not its turn): its
 * metadata still goes to md_share, at least once in OCF_SHARE_EVERY camera frames (ocf_member_do), so the master's
 * frames keep carrying it. Since zm34 (group_secondaries) the ultra-wide and the telephoto got no frames at all: their
 * metadata aged out after 30 frames, the master carried "1 secondary lens(es)" at the start and none after,
 * BWBravoStreamSelector never made the telephoto the master (zm35-zm51: no "Recommending stream switch ... to
 * PortTypeBackTelephoto"), and 4x and 8x were crops of the wide master: the HAL's 3x and 5x pictures shrunk to 1/4.3
 * and 1/9 in the middle of each buffer (oneios_camera_ios_zoom). One metadata dictionary, no picture: microseconds.
 */
static void
md_share_only(CMBaseObjRef o, const struct oneios_camera_frame *header)
{
	struct stream *s = stream_of(o);
	uint64_t pts_units;
	CFMutableDictionaryRef m;

	if (md_attachment == NULL || s->camera->lens == LENS_NONE || !atomic_load(&s->graph_running)) {
		return;
	}
	pts_units = ocp_next_pts(header->time, mach_absolute_time(), &s->last_pts_units);
	pthread_mutex_lock(&s->lock);
	m = frame_metadata(s, pts_units, header);
	pthread_mutex_unlock(&s->lock);
	if (m != NULL) {
		CFRelease(m);
	}
}

/* Called with s->lock held; releases s->lock across CPU scaling and the PixelBufferHandler callback, then re-acquires it. */
/*
 * The frame's pixels this output shows (s->lock held): CMCapture's CropRect of the output (in the active format's
 * SensorWidth x SensorHeight) on the format laid over the frame's centre, trimmed to the buffer's aspect
 * (oneios_camera_frame_window); without a CropRect the whole frame trimmed to that aspect. Before 2026-12-10 the whole frame was scaled into every buffer, so a 1920x1080 frame
 * filled an 884x1178 preview squeezed 2.4 times across (cam6). Said once a window ("window: ..."). false: the whole
 * frame (no usable size).
 */
/*
 * Whether a frame is given half a turn: the helper says how far the sensor is turned (Android's SENSOR_ORIENTATION:
 * 90 for the back cameras, 270 for the front ones) and iOS takes every buffer as an iPhone's, at 90. A front picture
 * was upside down until 2026-12-10. A quarter turn (sensors at 0 or 180) is not done here.
 */
static bool
frame_turned(const struct oneios_camera_frame *f)
{
	return f->orientation == 270;
}

/*
 * An oblong output in a square buffer filled at its configured size (zm182, ocf_output_region). The picture at the
 * buffer's origin, its ValidBufferRect that size, the rest of the buffer untouched. OFF by default since
 * camera-lens63: zm184 engaged it (lens62) and the front video's viewfinder stayed black (the cause is the display:
 * backboardd makes no texture over the 10-bit packed RGB104202PPACKED surface), while the front movie regressed (a
 * green band over its left quarter, the scene shifted). Boot argument oneios-camera-output-region=1 turns it on; off,
 * every buffer is filled whole and said valid, as in camera-lens60 (ocf_output_fill).
 */
static bool
output_region_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = oneios_camera_boot_arg("oneios-camera-output-region=1");
		oneios_camera_say(on ? "output: an oblong output in a square buffer (a dynamic aspect ratio) filled at its "
		                       "configured size from the buffer's origin, its ValidBufferRect that size "
		                       "(oneios-camera-output-region=1)" :
		                       "output: every buffer filled whole (oneios-camera-output-region off, the default)");
	}
	return on > 0;
}

/* A filled buffer turned half a turn in place, plane by plane (its base address locked). */
static int
turn_buffer(CVPixelBufferRef pb, uint32_t pf, uint32_t width, uint32_t height)
{
	if (pf == PF_BGRA) {
		return oneios_camera_turn180(CVPixelBufferGetBaseAddress(pb), CVPixelBufferGetBytesPerRow(pb), width, height, 4);
	}
	if (CVPixelBufferGetPlaneCount(pb) != 2) {
		return -EINVAL;
	}
	bool wide = pf == PF_X420 || pf == PF_X422 || pf == PF_XF20 || pf == PF_XF22;
	bool c422 = pf == PF_X422 || pf == PF_XF22;
	int e = oneios_camera_turn180(CVPixelBufferGetBaseAddressOfPlane(pb, 0), CVPixelBufferGetBytesPerRowOfPlane(pb, 0), width,
	    height, wide ? 2 : 1);

	if (e == 0) {
		e = oneios_camera_turn180(CVPixelBufferGetBaseAddressOfPlane(pb, 1), CVPixelBufferGetBytesPerRowOfPlane(pb, 1), width / 2,
		    c422 ? height : height / 2, wide ? 4 : 2);
	}
	return e;
}

static bool
output_window(const struct stream *s, struct output *out, const struct oneios_camera_frame *f, uint32_t width, uint32_t height,
    double lens_zoom, double align_dx, double align_dy, double align_scale, struct oneios_camera_window *win)
{
	CFTypeRef crop = out->config != NULL ? CFDictionaryGetValue(out->config, CFSTR("CropRect")) : NULL;
	int fw, fh, cx = 0, cy = 0, cw = 0, ch = 0;

	active_format_dims(s, &fw, &fh);
	if (crop != NULL && CFGetTypeID(crop) == CFDictionaryGetTypeID()) {
		cx = int_at((CFDictionaryRef)crop, "X");
		cy = int_at((CFDictionaryRef)crop, "Y");
		cw = int_at((CFDictionaryRef)crop, "Width");
		ch = int_at((CFDictionaryRef)crop, "Height");
	}
	if (cw <= 0 || ch <= 0) {
		if (!out->said_no_crop) {
			out->said_no_crop = true;
			say_once("stream: an output's configuration without a CropRect:", CFSTR("config"), out->config);
		}
		/* no crop: the frame itself, trimmed to the buffer's aspect (the format's own aspect would only lose picture) */
		fw = 0, fh = 0;
	}
	if (oneios_camera_frame_window(f->width, f->height, fw, fh, cx, cy, cw, ch, width, height, win) != 0) {
		return false;
	}
	/* LENS_ZOOM: the middle of the HAL's picture that a narrower lens shows (lens_place) */
	oneios_camera_zoom_window(win, crop_zoom(s) * lens_zoom);
	/* the cut's alignment (camera-lens37, cut_align_now): inside the frame, before it is turned (the shift is of what
	 * is shown) */
	if (align_scale > 0 && fabs(align_scale - 1) > 0.002 && win->w > 0 && win->h > 0) {
		/* camera-lens43: the new camera's picture at the old's scale (the window larger: its subject smaller), the
		 * shift then of the same picture (fractions of the window before) */
		uint32_t w0 = win->w, h0 = win->h;

		ocf_scale_window(f->width, f->height, &win->x, &win->y, &win->w, &win->h, align_scale);
		align_dx *= (double)w0 / win->w, align_dy *= (double)h0 / win->h;
	}
	if (align_dx != 0 || align_dy != 0) {
		ocf_align_window(f->width, f->height, &win->x, &win->y, &win->w, &win->h, align_dx, align_dy);
	}
	if (frame_turned(f)) {
		/* the buffer is turned half a turn after scaling, so the window is taken from the frame's mirrored place */
		win->x = f->width - win->x - win->w;
		win->y = f->height - win->y - win->h;
	}
	if (out->said_window[0] != win->x || out->said_window[1] != win->y || out->said_window[2] != win->w ||
	    out->said_window[3] != win->h) {
		struct timespec ts;
		uint64_t now;

		clock_gettime(CLOCK_MONOTONIC, &ts);
		now = (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
		if (stream_lens_zoom(s) > 1.0001 && now - out->said_window_ns < 1000000000ull) {
			return true; /* a pinch: said again at most once a second */
		}
		out->said_window_ns = now;
		out->said_window[0] = win->x, out->said_window[1] = win->y, out->said_window[2] = win->w, out->said_window[3] = win->h;
		oneios_camera_say("%s: window %ux%u at %u,%u of the %ux%u frame into %ux%u (format %dx%d, CropRect %d,%d %dx%d, zoom %.2f)",
		    out->name, win->w, win->h, win->x, win->y, f->width, f->height, width, height, fw, fh, cx, cy, cw, ch, s->zoom);
	}
	return true;
}

/* The hub's line splits the time a frame takes into the scaling into the graph's buffers and the graph's own handler
 * (its source node, which waits when a node downstream holds its buffers: back pressure). */
static _Atomic uint64_t hub_scale_ns, hub_handler_ns, hub_handler_max_ns;
/* Buffers of the graph's pools this plug-in had not filled lately (a pool that makes a new IOSurface for a frame costs
 * a fault on each of its pages the first time it is written: the hub's line says how many) */
static _Atomic uint64_t hub_new_buffers;
static _Atomic uint64_t hub_new_total;  /* the same, never cleared (a lens switch's count: ocf_switch) */
/* the same by kind, never cleared (the switch's cost line): the streaming outputs' pools, the Live Photo reserves, the
 * photographs' (zm110: the telephoto switch's "8 new graph buffers" were the reserve's 4 and a bracket's 4, not the
 * preview's: the group's one pool had its bound 18 from 18:10:43) */
static _Atomic uint64_t hub_new_stream_total, hub_new_reserve_total, hub_new_still_total;
/* the photographs' that were wired at the shutter, not before it (zm115: the first telephoto switch's "4 photographs'"
 * were the 4 made, wired and touched 31 s before, filled for the first time: "wiring 0.0 ms (wired before)") */
static _Atomic uint64_t hub_new_still_cold_total;
/* The time spent touching each page of the buffers before they are filled (oneios_camera_touch_pages: a page whose
 * mapping is gone faults there, so this is the buffers' fault time; a mapped page costs nanoseconds), the time in
 * CVPixelBufferLockBaseAddress and the wiring, and the graph's buffers wired: now, their bytes, unwired since the hub
 * started, gone (freed by their pool, or not found by their ID: their wiring left to their unmap), refused (wire_keep,
 * wire_sweep) */
static _Atomic uint64_t hub_dst_touch_ns, hub_lock_ns, hub_wired, hub_wired_bytes, hub_unwired, hub_wire_gone, hub_wire_failed;

/*
 * The graph's buffers kept in RAM (2026-12-10, zm35): the hub took 21-48 ms to fill a 2304x1650 preview buffer that a
 * pass of the scaler fills in about 1 ms, with 24-728 page faults a frame. In those minutes the kernel's pageout ran
 * hard (oneios-perf: VM_pageout_scan 4-12 s of CPU a 30 s, refmod flushes 243,000) and cameracaptured refilled its
 * mappings 133,597 times a 30 s against 139,948 unmaps of its own (oneios-top). The graph's IOSurfaces are pageable:
 * the pageout clears their pages' referenced bits, and in the hosted pmap that clear unmaps the page from the task
 * (hosted 0101, "the clear still unmaps"), so the next write of each 16 KiB page faults again, about 30 us each: 348
 * faults a 2304x1650 buffer. A wired page is not on the pageout's queues, so it keeps its mapping. zm37 (5e21d858)
 * showed it: the buffers' touch time fell from 19.4 ms a frame to 0.07-0.44 ms.
 *
 * Which buffers, and for how long (zm37): 5e21d858 wired every new buffer of every output and never let one go; its
 * count only grew (431 buffers, 2429 MiB by the end), though the memory wired by mlock then was 91 MiB (oneios-wired
 * "MLOCK"): a pool that frees a surface unmaps it, and the unmap takes the wiring with it. Now the set is bounded and
 * kept by the hub: a streaming output's buffer is wired when the hub first fills it (a photograph's buffers have a set
 * of their own since 2026-12-11: still_wire), WIRED_MAX at most (the least recently filled one goes for a
 * new one), and wire_sweep lets go (munlock) of each buffer the hub has not filled for WIRED_IDLE_FRAMES frames and of
 * all of them when the hub's frames stop. No reference is taken: a surface the pool frees takes its wiring with it,
 * and before an munlock the surface is looked up by its ID (IOSurfaceLookup) and must still be at the same address,
 * so an address the surface's mapping no longer holds is never unwired. The hub's line gives the buffers wired now.
 * Boot argument oneios-camera-wire=0: nothing wired (as before 5e21d858).
 *
 * The lenses' pools kept wired across a switch (2026-12-10, zm52): only the master lens's outputs are filled, so a
 * switch left the other lens's buffers unfilled, and after 60 frames (2 s) they were unwired; a switch back wired each
 * again on its first fill (an mlock that faults in its 352 pages: about 10 ms a buffer, in the frames right after the
 * switch). With the pools bounded ("The graph's pools bounded": 9 buffers an output), three lenses' preview pools are
 * 27 buffers, which their pools keep whether wired or not (MaximumBufferAge 0): now 32 at most, let go after 900
 * frames (30 s) unfilled, and all when the hub's frames stop.
 */
#define WIRED_MAX 32
#define WIRED_IDLE_FRAMES 900
struct wired_surface {
	IOSurfaceID id;
	void *base;
	size_t bytes;
	uint64_t seen;          /* wired_tick when the hub last filled it */
	bool warm;              /* a lens's preview buffer: kept wired while its surface lives (wire_sweep; "Lens switches") */
};
static struct wired_surface wired_set[WIRED_MAX];
static unsigned wired_n;
static uint64_t wired_tick;
static pthread_mutex_t wired_lock = PTHREAD_MUTEX_INITIALIZER;

static bool
wire_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-wire=0");
		if (!on) {
			oneios_camera_say("oneios-camera-wire=0: the graph's buffers and the frame buffers are not wired");
		}
	}
	return on != 0;
}

/* Unwires a wired surface if it is still where it was wired (looked up by its ID): true when it was. */
static bool
wire_undo(const struct wired_surface *w)
{
	IOSurfaceRef surface = IOSurfaceLookup(w->id);
	bool done = false;

	if (surface != NULL) {
		done = IOSurfaceGetBaseAddress(surface) == w->base && munlock(w->base, w->bytes) == 0;
		CFRelease(surface);
	}
	return done;
}

/* wired_set[i] out of the set (the last entry takes its place), unwired if its surface is still where it was wired
 * (unmap: false when its mapping is known to be gone). wired_lock held. */
static void
wire_drop_locked(unsigned i, bool unmap)
{
	struct wired_surface w = wired_set[i];

	wired_set[i] = wired_set[--wired_n];
	atomic_fetch_sub(&hub_wired, 1);
	atomic_fetch_sub(&hub_wired_bytes, w.bytes);
	unmap = unmap && wire_undo(&w);
	atomic_fetch_add(unmap ? &hub_unwired : &hub_wire_gone, 1);
}

/* The streaming buffer the hub fills now, or a lens's preview buffer warmed ahead (its base address locked): wired if it
 * is not yet, marked filled if it is; WARM marks it a lens's (kept wired while its surface lives). 1: wired now, 0:
 * wired before, -1: not wired. */
static int
wire_keep_as(CVPixelBufferRef pb, bool warm)
{
	IOSurfaceRef surface = CVPixelBufferGetIOSurface(pb);
	uint8_t *base = surface != NULL ? IOSurfaceGetBaseAddress(surface) : NULL;
	size_t bytes = surface != NULL ? IOSurfaceGetAllocSize(surface) : 0;
	IOSurfaceID id = surface != NULL ? IOSurfaceGetID(surface) : 0;
	unsigned oldest = 0;
	bool first;

	if (base == NULL || bytes == 0) {
		return -1;
	}
	pthread_mutex_lock(&wired_lock);
	for (unsigned i = 0; i < wired_n;) {
		struct wired_surface *w = &wired_set[i];

		if (w->id == id && w->base == base) {
			w->seen = wired_tick;
			w->warm = w->warm || warm;
			pthread_mutex_unlock(&wired_lock);
			return 0;
		}
		/* a surface gone whose address a new one holds: its wiring went with its mapping */
		if (w->id == id || ((uint8_t *)w->base < base + bytes && base < (uint8_t *)w->base + w->bytes)) {
			wire_drop_locked(i, false);
			continue;
		}
		i++;
	}
	if (wired_n == WIRED_MAX) {
		for (unsigned i = 1; i < wired_n; i++) {
			if (wired_set[i].seen < wired_set[oldest].seen) {
				oldest = i;
			}
		}
		wire_drop_locked(oldest, true);
	}
	if (mlock(base, bytes) != 0) {
		pthread_mutex_unlock(&wired_lock);
		if (atomic_fetch_add(&hub_wire_failed, 1) % 100 == 0) {
			oneios_camera_say("hub: a buffer of %zu KiB not wired: %s", bytes / 1024, strerror(errno));
		}
		return -1;
	}
	wired_set[wired_n++] = (struct wired_surface){ .id = id, .base = base, .bytes = bytes, .seen = wired_tick, .warm = warm };
	first = atomic_fetch_add(&hub_wired, 1) == 0 && atomic_load(&hub_unwired) == 0;
	atomic_fetch_add(&hub_wired_bytes, bytes);
	pthread_mutex_unlock(&wired_lock);
	if (first) {
		oneios_camera_say("hub: the streaming outputs' buffers are wired while the hub fills them (the first: %zu KiB; at "
		    "most %u, let go after %u frames unfilled; a lens's preview buffers kept while their pool keeps them)",
		    bytes / 1024, WIRED_MAX, WIRED_IDLE_FRAMES);
	}
	return 1;
}

static void
wire_keep(CVPixelBufferRef pb)
{
	(void)wire_keep_as(pb, false);
}

/* A warm entry idle past WIRED_IDLE_FRAMES: true while its surface is still where it was wired (its pool keeps it). */
static bool
wire_alive(const struct wired_surface *w)
{
	IOSurfaceRef surface = IOSurfaceLookup(w->id);
	bool alive = false;

	if (surface != NULL) {
		alive = IOSurfaceGetBaseAddress(surface) == w->base;
		CFRelease(surface);
	}
	return alive;
}

/* Once a frame on the hub (all: when its frames stop): lets go of the buffers it no longer fills. */
static void
wire_sweep(bool all)
{
	pthread_mutex_lock(&wired_lock);
	wired_tick++;
	for (unsigned i = 0; i < wired_n;) {
		struct wired_surface *w = &wired_set[i];

		if (!all && wired_tick - w->seen > WIRED_IDLE_FRAMES && w->warm) {
			/* a lens's preview buffer: kept while its pool keeps it (looked up again WIRED_IDLE_FRAMES later), its
			 * entry let go once its surface is gone (its wiring went with its mapping) */
			if (wire_alive(w)) {
				w->seen = wired_tick;
				i++;
			} else {
				wire_drop_locked(i, false);
			}
		} else if (all || wired_tick - w->seen > WIRED_IDLE_FRAMES) {
			wire_drop_locked(i, true);
		} else {
			i++;
		}
	}
	pthread_mutex_unlock(&wired_lock);
}

/*
 * A photograph's buffers wired (2026-12-11, zm80-zm81). Each still went into a fresh 4032x3024 'xf20' buffer (35 MiB)
 * of the StillImage pool: touched one access each 16 KiB it took 1.1 s, and its scaling 1.3 s more, the faults of its
 * pages (about 0.12 ms each 4 KiB host page) on the hub's thread, while the preview waited. The streaming buffers, wired
 * by mlock before they are touched, came to about a third of that a MiB in the same boot (zm81's first 10 s: 16 new
 * 2304x1650 buffers, wired 0.35 ms and touched 1.83 ms a frame), and a wired page keeps its mapping from the pageout
 * (wire_keep's comment). So a still buffer is wired (mlock) before it is touched and stays wired while the hub runs:
 * the pool of ours keeps its buffers (no age-out, own_pool), so the next photograph's frames go into buffers whose
 * pages are in and mapped. STILL_WIRED_MAX at most (a bracket's 4 and 2 more: about 210 MiB at 4032x3024 'xf20'), the
 * least recently filled one let go for a new one, all when the hub's frames stop (still_wire_drop_all). As wire_keep:
 * no reference is taken, a surface freed takes its wiring with it, and an munlock looks the surface up by its ID
 * first. Boot argument oneios-camera-wire=0 leaves them unwired too.
 */
#define STILL_WIRED_MAX 6
static struct wired_surface still_wired[STILL_WIRED_MAX];
static unsigned still_wired_n;
static uint64_t still_wired_use;
static size_t still_wired_bytes;
static pthread_mutex_t still_wired_lock = PTHREAD_MUTEX_INITIALIZER;

/* still_wired[i] out of the set, unwired when its surface is still where it was wired (unmap). still_wired_lock held. */
static void
still_wire_drop_locked(unsigned i, bool unmap)
{
	struct wired_surface w = still_wired[i];

	still_wired[i] = still_wired[--still_wired_n];
	still_wired_bytes -= w.bytes;
	if (unmap) {
		(void)wire_undo(&w);
	}
}

/* A photograph's buffer (its base address locked) wired if it is not yet: 1 wired now, 0 wired before, -errno refused. */
static int
still_wire(CVPixelBufferRef pb)
{
	IOSurfaceRef surface = CVPixelBufferGetIOSurface(pb);
	uint8_t *base = surface != NULL ? IOSurfaceGetBaseAddress(surface) : NULL;
	size_t bytes = surface != NULL ? IOSurfaceGetAllocSize(surface) : 0;
	IOSurfaceID id = surface != NULL ? IOSurfaceGetID(surface) : 0;
	unsigned oldest = 0;

	if (base == NULL || bytes == 0) {
		return -EINVAL;
	}
	pthread_mutex_lock(&still_wired_lock);
	still_wired_use++;
	for (unsigned i = 0; i < still_wired_n;) {
		struct wired_surface *w = &still_wired[i];

		if (w->id == id && w->base == base) {
			w->seen = still_wired_use;
			pthread_mutex_unlock(&still_wired_lock);
			return 0;
		}
		/* a surface gone whose address a new one holds: its wiring went with its mapping */
		if (w->id == id || ((uint8_t *)w->base < base + bytes && base < (uint8_t *)w->base + w->bytes)) {
			still_wire_drop_locked(i, false);
			continue;
		}
		i++;
	}
	if (still_wired_n == STILL_WIRED_MAX) {
		for (unsigned i = 1; i < still_wired_n; i++) {
			if (still_wired[i].seen < still_wired[oldest].seen) {
				oldest = i;
			}
		}
		still_wire_drop_locked(oldest, true);
	}
	if (mlock(base, bytes) != 0) {
		int e = errno;

		pthread_mutex_unlock(&still_wired_lock);
		return -e;
	}
	still_wired[still_wired_n++] = (struct wired_surface){ .id = id, .base = base, .bytes = bytes, .seen = still_wired_use };
	still_wired_bytes += bytes;
	pthread_mutex_unlock(&still_wired_lock);
	return 1;
}

/* The photograph's buffers wired now and their bytes (the per-still line). */
static unsigned
still_wired_now(size_t *bytes)
{
	unsigned n;

	pthread_mutex_lock(&still_wired_lock);
	n = still_wired_n;
	*bytes = still_wired_bytes;
	pthread_mutex_unlock(&still_wired_lock);
	return n;
}

/* When the hub's frames stop: the photograph's buffers are not kept wired while no frame comes. */
static void
still_wire_drop_all(void)
{
	pthread_mutex_lock(&still_wired_lock);
	while (still_wired_n > 0) {
		still_wire_drop_locked(still_wired_n - 1, true);
	}
	pthread_mutex_unlock(&still_wired_lock);
}

/*
 * The scaler's bands (oneios_camera_scale_set_apply): an output of 1 MP or more is split into up to one band of rows a
 * CPU (at most 8) (2026-12-10: one thread scaled everything, while cameracaptured's other threads had room on the
 * other cores). The pages are touched on the hub's thread first (touch_buffer), so the bands do not fault in turn.
 * Who makes the bands (2026-12-12, camera-lens21, from zm125, zm127 and zm130; oneios_camera_scale.c "The scaler's own
 * helpers"): the thread that asks and up to SCALE_HELPERS helper threads of the scaler's, each taking the next band
 * not taken; the thread that asks never waits for a helper that has not woken. A job of quick rows whose output is at
 * most SCALE_ONE_PASS_BYTES stays one pass on the thread that asks, as in camera-lens20 (the photo preview's 3.6 MB:
 * 1.7-2.5 ms a frame in zm130 and zm132, the least CPU, no thread woken); a larger one goes to the bands (the movie
 * preview's 9.9 MB of 10-bit rows: 11-13 ms a frame of the hub's thread in zm130). Boot arguments:
 * oneios-camera-scale-helpers=0, dispatch_apply_f's workers (until camera-lens19: the hub waits for each worker it
 * asked for, a late one made the frame late); oneios-camera-scale-one-pass=1, every job of quick rows in one pass
 * (camera-lens20), =0, none; oneios-camera-bands=0: one pass for everything.
 */
#define SCALE_HELPERS 3u
#define SCALE_ONE_PASS_BYTES ((size_t)4u << 20)

static void
scale_dispatch_apply(size_t count, void *context, void (*work)(void *, size_t))
{
	dispatch_apply_f(count, DISPATCH_APPLY_AUTO, context, work);
}

static void
scale_bands_init(void)
{
	int cpus = 0;
	size_t len = sizeof(cpus);
	unsigned bands, helpers = 0;
	bool one_pass_all = oneios_camera_boot_arg("oneios-camera-scale-one-pass=1");
	bool one_pass_none = oneios_camera_boot_arg("oneios-camera-scale-one-pass=0");

	if (sysctlbyname("hw.activecpu", &cpus, &len, NULL, 0) != 0 || cpus < 1) {
		cpus = 1;
	}
	bands = cpus > 8 ? 8 : (unsigned)cpus;
	if (oneios_camera_boot_arg("oneios-camera-bands=0")) {
		bands = 1;
	}
	if (bands > 1 && !oneios_camera_boot_arg("oneios-camera-scale-helpers=0")) {
		int e = oneios_camera_scale_pool_start(bands - 1 < SCALE_HELPERS ? bands - 1 : SCALE_HELPERS);

		helpers = oneios_camera_scale_pool_helpers();
		if (e != 0) {
			oneios_camera_say("hub: the scaler's helpers: %u started, then %s", helpers, strerror(-e));
		}
	}
	oneios_camera_scale_set_apply(bands < 2 ? NULL : helpers != 0 ? oneios_camera_scale_pool_apply : scale_dispatch_apply, bands);
	if (oneios_camera_boot_arg("oneios-camera-scale-runs=0")) {
		oneios_camera_scale_set_runs(false);
		oneios_camera_say("hub: oneios-camera-scale-runs=0: the scaler copies no row in runs");
	}
	if (oneios_camera_boot_arg("oneios-camera-scale-simd=0")) {
		oneios_camera_scale_set_simd(false);
	}
	oneios_camera_scale_set_one_pass(!one_pass_none);
	oneios_camera_scale_set_one_pass_bytes(one_pass_all ? SIZE_MAX : SCALE_ONE_PASS_BYTES);
	oneios_camera_say("hub: the scaler's rows %s; a job of such rows %s",
	    oneios_camera_scale_simd() ? "16 samples at a time (oneios-camera-scale-simd=0: a sample at a time through the tables)" :
	    "a sample at a time through the tables (oneios-camera-scale-simd=0, or no NEON)",
	    !oneios_camera_scale_simd() || one_pass_none ? "in bands like the others (oneios-camera-scale-one-pass=0, or no NEON)" :
	    one_pass_all ? "of at most 9 MP in one pass on the thread that asks (oneios-camera-scale-one-pass=1)" :
	    "with an output of at most 4 MiB in one pass on the thread that asks, a larger one in bands "
	    "(oneios-camera-scale-one-pass=1: all of at most 9 MP in one pass, =0: none)");
	oneios_camera_say("hub: the scaler splits an output of 1 MP or more into up to %u bands of rows (%d CPUs%s), made by %s",
	    bands, cpus, bands > 1 ? "" : oneios_camera_boot_arg("oneios-camera-bands=0") ? "; oneios-camera-bands=0" : "",
	    bands < 2 ? "the thread that asks" : helpers != 0 ?
	    "the thread that asks and the scaler's helpers (oneios-camera-scale), each band by who takes it first: it never "
	    "waits for a helper that has not woken (oneios-camera-scale-helpers=0: dispatch_apply's workers)" :
	    "dispatch_apply's workers and the thread that asks, which waits for each (oneios-camera-scale-helpers=0, or none "
	    "started)");
	if (helpers != 0) {
		oneios_camera_say("hub: the scaler's helpers: %u threads", helpers);
	}
}

static void
scale_bands_setup(void)
{
	static pthread_once_t once = PTHREAD_ONCE_INIT;

	pthread_once(&once, scale_bands_init);
}

/*
 * A still's times, said by its line (still_say): taking the buffer (its pool may make a new IOSurface), wiring it
 * (still_wire: 1 wired now, 0 wired before, -errno refused, 2 not asked), touching its pages (at the host's 4 KiB, in
 * up to touch_bands bands at once), scaling into it, and the graph's handler. deliver_locked adds a still's times here,
 * not to the hub's 10 s line (whose "a frame" figures are then the preview's).
 */
struct still_times {
	uint64_t buffer_ns, wire_ns, touch_ns, scale_ns, handler_ns, ahead_ns;
	int wired;
	unsigned touch_bands;
};

/*
 * The bytes of a pixel buffer's planes (its base address locked) touched for writing, the time added to the hub's line,
 * or for a still (t) to its times: every 4 KiB (the host's page; iOS's is 16 KiB, so a 16 KiB step left three host
 * pages of four to fault in the scaling: zm81) in bands at once (oneios_camera_touch_pages_bands).
 */
static void
touch_buffer(CVPixelBufferRef pb, struct still_times *t)
{
	static size_t page;
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	size_t planes = CVPixelBufferGetPlaneCount(pb);

	if (page == 0) {
		page = (size_t)getpagesize();
	}
	for (size_t i = 0; i < (planes ? planes : 1); i++) {
		uint8_t *base = planes ? CVPixelBufferGetBaseAddressOfPlane(pb, i) : CVPixelBufferGetBaseAddress(pb);
		size_t n = planes ? CVPixelBufferGetBytesPerRowOfPlane(pb, i) * CVPixelBufferGetHeightOfPlane(pb, i) :
		    CVPixelBufferGetBytesPerRow(pb) * CVPixelBufferGetHeight(pb);

		if (t != NULL) {
			unsigned bands = oneios_camera_touch_pages_bands(base, n, 4096, true);

			t->touch_bands = bands > t->touch_bands ? bands : t->touch_bands;
		} else {
			oneios_camera_touch_pages(base, n, page, true);
		}
	}
	if (t != NULL) {
		t->touch_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from;
	} else {
		atomic_fetch_add(&hub_dst_touch_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from);
	}
}

/* Called with s->lock held: counts pb as new when its IOSurface is not among the output's last 64 (16 counted a pool of more
 * buffers than that, cycled in turn, as new on every frame: zm34's 60-120 "new graph buffers" may be that). True: new. */
static bool
note_surface(struct output *out, CVPixelBufferRef pb, bool still)
{
	IOSurfaceRef surface = CVPixelBufferGetIOSurface(pb);
	uint32_t id;

	if (surface == NULL) {
		return false;
	}
	id = IOSurfaceGetID(surface);
	for (unsigned i = 0; i < 64; i++) {
		if (out->seen_surfaces[i] == id) {
			return false;
		}
	}
	out->seen_surfaces[out->seen_next++ % 64] = id;
	/* from the group's one pool: new only when no lens filled it before (the switch's "new graph buffers"); a buffer of
	 * the Live Photo reserve is not the pool's (zm110: counted as the pool's made, and as the switch's new preview) */
	if (out->from_share && !still && !out->from_reserve && !lens_share_note(id)) {
		return false;
	}
	if (out->from_reserve && !still && !reserve_note(id)) {
		return false;   /* the group's one reserve, another output's already */
	}
	atomic_fetch_add(&hub_new_buffers, 1);
	atomic_fetch_add(&hub_new_total, 1);
	atomic_fetch_add(still ? &hub_new_still_total : out->from_reserve ? &hub_new_reserve_total : &hub_new_stream_total, 1);
	return true;
}

/*
 * The photograph's EV- frame levelled to its EV0 frames (camera-lens50, ocf_evm_level; README "zm169: the photographs
 * NRF gave up"): on where the lens hold is (the S25 Ultra's row), oneios-camera-evm-level=1 elsewhere,
 * oneios-camera-evm-level=0 off.
 */
static bool
evm_level_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-evm-level=0") &&
		    (lens_hold_on() || oneios_camera_boot_arg("oneios-camera-evm-level=1"));
		oneios_camera_say("photo: the EV- frame %s", on ? "levelled to the EV0 frames at the bias's brightness (its mean Y "
		    "the EV0 one's over 2^(-bias / 2), NRF's flicker check: camera-lens50)" : "as the HAL gives it "
		    "(oneios-camera-evm-level=0, or no lens hold: oneios-camera-evm-level=1 turns it on)");
	}
	return on > 0;
}

static bool
deliver_locked(struct stream *s, struct output *out, bool still, const struct oneios_camera_frame *f, const uint8_t *picture,
    uint64_t pts_units, struct still_times *t)
{
	uint64_t buffer_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	CVPixelBufferRef pb = output_buffer(s, out, still);
	void *handler;
	uint32_t pf, width, height;
	CVReturn lock_rc;
	int e = -EINVAL;
	CFMutableDictionaryRef md;
	struct oneios_camera_window win;
	bool windowed, aligning, dissolving;
	double k, adx = 0, ady = 0, asc = 1, again = 1, hal_zoom = 0, evm_level;
	uint32_t px = 0, py = 0, pw, ph;
	uint64_t scale_from, handler_from, handler_ns, wire_ns = 0, touch_at = 0;
	bool touch = true;

	if (t != NULL) {
		t->buffer_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - buffer_from;
	}

	if (pb == NULL) {
		CMBaseObjRef master = atomic_load(&lens_master);

		/* the master's preview frame iOS never gets: no step of its zoom's ramp (ocf_ios_drops, camera-lens29) */
		if (!still && out == &s->out[0] && master != NULL && stream_of(master) == s) {
			ios_drop_note(pts_ns_of(pts_units));
		}
		return false;
	}
	(void)note_surface(out, pb, still);
	handler = (void *)_Block_copy(out->handler);
	evm_level = still ? s->evm_level_now : 1.0;     /* s->lock held */
	md = md_attachment != NULL ? frame_metadata(s, pts_units, f) : NULL;
	if (md != NULL && s->tag_now != NULL) {
		still_tag_put(md, s->tag_now, f, still ? s->tone_gain_now : 1.0);
		if (still) {
			ltm_keys_say(s, md);
		}
	}
	pf = CVPixelBufferGetPixelFormatType(pb);
	width = (uint32_t)CVPixelBufferGetWidth(pb);
	height = (uint32_t)CVPixelBufferGetHeight(pb);
	if (!still) {
		int rw, rh;

		/* off by default (lens63, zm184): the whole buffer, as in lens60. On, the size of the last configuration that
		 * had one (out->cfg_w): the graph's second one has none (zm183) */
		if (ocf_output_fill(out->cfg_w > 0 && output_region_on(), (int)width, (int)height, out->cfg_w, out->cfg_h,
		    &rw, &rh)) {
			if (!out->said_region) {
				out->said_region = true;
				oneios_camera_say("stream %s: an output %dx%d in buffers of %ux%u: filled at its own size from the "
				                  "buffer's origin, ValidBufferRect 0,0 %dx%d", s->camera->name, rw, rh, width, height,
				                  rw, rh);
			}
			width = (uint32_t)rw, height = (uint32_t)rh;
		}
	}
	if (md != NULL) {
		/* a full range frame's black level (frame_black_level: NRF's inputColorSpace 2, zm82-zm84 the green photograph) */
		CFNumberRef black = frame_black_level(pf);
		unsigned i = 0;

		if (black != NULL) {
			CFDictionarySetValue(md, md_keys[MDK_BLACK_LEVEL], black);
		}
		while (i < 4 && s->md_black_said[i] != 0 && s->md_black_said[i] != pf) {
			i++;
		}
		if (i < 4 && s->md_black_said[i] == 0) {
			s->md_black_said[i] = pf;
			oneios_camera_say("stream %s: '%c%c%c%c' frames %s", s->camera->name, (char)(pf >> 24), (char)(pf >> 16),
			    (char)(pf >> 8), (char)pf,
			    black != NULL ? "say BlackLevel 0 (NRF: inputColorSpace 2)" : "say no BlackLevel (NRF: inputColorSpace 1)");
		}
	}
	/* the HAL's picture at this lens's field: placed in the middle (iOS's software zoom, oneios_camera_ios_zoom, or a
	 * wider lens), its middle cropped (a narrower lens), or whole (lens_place) */
	k = s->camera->lens != LENS_NONE ? lens_place(s, f, picture) : 1;
	/* the HAL picture's own zoom (the wide's 1x: 1): the cut's alignment brings two cameras' frames to one field */
	hal_zoom = s->camera->lens != LENS_NONE ? k * lens_of_wide(s->camera->lens) : 0;
	if (!still && s->camera->lens != LENS_NONE && lens_hold_on()) {
		/* the master's picture never smaller than what iOS shows ("The look of a lens switch"), placed for iOS's crop of it */
		k = lens_hold_k(s, f, k, pts_ns_of(pts_units));
	}
	/* the master's streaming frames shifted to match the last frame of the HAL's camera before a cut (camera-lens37) */
	aligning = !still && s->camera->lens != LENS_NONE && cut_align_on() && cut_align_master(s);
	if (aligning) {
		cut_align_now(&adx, &ady, &asc);
	}
	/* the cut's cross-dissolve (camera-lens43): the master's preview, the last frame before a cut over the first ones
	 * after */
	dissolving = !still && s->camera->lens != LENS_NONE && cut_dissolve_on() && cut_align_master(s);
	windowed = output_window(s, out, f, width, height, k < 1 ? 1 / k : 1, adx, ady, asc, &win);
	pw = width, ph = height;
	if (k > 1) {
		placed_rect(width, height, k, &px, &py, &pw, &ph);
	}
	if (md != NULL) {
		/* the valid rectangle of this output's buffer, as the ISP gives each output (the format's own size made
		 * BWMultiStreamCameraSourceNode say "validBufferRect exceeds pixel buffer size" on every frame, cam8) */
		md_put(md, MDK_VALID, rect_dict(0, 0, width, height));
		if (out->own_still && width > 0 && height > 0) {
			/* the sensor's part a photograph of CMCapture's still size shows (still_size): the buffer's aspect, centred */
			int sw, sh, cw, ch;

			active_format_dims(s, &sw, &sh);
			if ((uint64_t)width * sh > (uint64_t)height * sw) {
				cw = sw, ch = (int)((uint64_t)sw * height / width) & ~1;
			} else {
				ch = sh, cw = (int)((uint64_t)sh * width / height) & ~1;
			}
			md_put(md, MDK_TOTAL_CROP, rect_dict((sw - cw) / 2, (sh - ch) / 2, cw, ch));
		}
	}
	pthread_mutex_unlock(&s->lock);

	scale_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	lock_rc = CVPixelBufferLockBaseAddress(pb, 0);
	if (lock_rc == kCVReturnSuccess) {
		if (still && wire_on()) {
			/* a photograph's buffer wired before it is touched (still_wire: about a third of the faults' time a MiB) */
			uint64_t wire_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			int w = still_wire(pb);

			wire_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - wire_from;
			touch = w != 0;     /* wired before: touched then, its pages stayed in */
			if (w == 1) {
				atomic_fetch_add(&hub_new_still_cold_total, 1);   /* made at the shutter (the switch's cost line) */
			}
			if (t != NULL) {
				t->wire_ns += wire_ns;
				t->wired = w;
			}
		} else if (!still && wire_on()) {
			/* a lens's preview buffer stays wired while its pool keeps it, so a switch back finds it in ("Lens
			 * switches") */
			(void)wire_keep_as(pb, out == &s->out[0] && s->camera->lens != LENS_NONE && lens_warm_on());
		}
		if (t == NULL) {
			atomic_fetch_add(&hub_lock_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - scale_from);
		}
		/* the pages that fault, on this thread before the bands (the faults of one task wait for one another) */
		touch_at = t != NULL ? t->touch_ns : 0;
		if (touch) {
			touch_buffer(pb, t);
		}
		touch_at = t != NULL ? t->touch_ns - touch_at : 0;
		/* the first frames of another camera of the HAL's at the brightness and colour of the last of the one before,
		 * made with the scaling (no second pass over the buffer) */
		struct ocf_tone tone = { 4096, 0, 0, 0 };
		bool toned = !still && s->camera->lens != LENS_NONE && lens_blend_on() && lens_tone(s, f, picture, k, &tone);

		/* camera-lens50: the EV- frame at the EV0 ones' level (ocf_evm_level), made with the scaling */
		if (still && evm_level != 1.0) {
			tone.gain_q12 = (uint32_t)lround(4096.0 * evm_level);
			toned = true;
		}
		const struct oneios_camera_tone scale_tone = { tone.gain_q12, tone.dcb, tone.dcr, tone.dy };

		if ((pf == PF_420F || pf == PF_420V) && CVPixelBufferGetPlaneCount(pb) == 2) {
			uint8_t *y = CVPixelBufferGetBaseAddressOfPlane(pb, 0);
			uint8_t *cbcr = CVPixelBufferGetBaseAddressOfPlane(pb, 1);

			size_t ys = CVPixelBufferGetBytesPerRowOfPlane(pb, 0), cs = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);

			if (y != NULL && cbcr != NULL) {
				if (k > 1) {
					const uint8_t yb[1] = { pf == PF_420V ? 16 : 0 }, cb[2] = { 128, 128 };

					fill_outside(y, ys, width, height, px, px + pw, py, py + ph, yb, 1);
					fill_outside(cbcr, cs, width, height / 2, px, px + pw, py / 2, (py + ph) / 2, cb, 2);
				}
				e = oneios_camera_scale_nv12_tone(f, picture, y + py * ys + px, ys, cbcr + py / 2 * cs + px, cs, pw, ph,
				    pf == PF_420V, windowed ? &win : NULL, toned ? &scale_tone : NULL);
				if (e == 0 && aligning && windowed && out == &s->out[0] && win.w > 0 &&
				    cut_align_frame(y + py * ys + px, ys, 1, pw, ph, hal_zoom * f->width / win.w, &again)) {
					/* the cut's shift found in this frame: the frame again with it (once a cut); camera-zoom6: or a frame
					 * after it at the scale its picture shows (AGAIN, that frame only) */
					cut_align_now(&adx, &ady, &asc);
					asc *= again;
					pthread_mutex_lock(&s->lock);
					windowed = output_window(s, out, f, width, height, k < 1 ? 1 / k : 1, adx, ady, asc, &win);
					pthread_mutex_unlock(&s->lock);
					e = oneios_camera_scale_nv12_tone(f, picture, y + py * ys + px, ys, cbcr + py / 2 * cs + px, cs, pw,
					    ph, pf == PF_420V, windowed ? &win : NULL, toned ? &scale_tone : NULL);
				}
				if (e == 0 && dissolving && out == &s->out[0]) {
					/* the buffer's field (the wide's 1x: 1), the picture's own as placed in it */
					double field = (windowed && win.w > 0 ? hal_zoom * f->width / win.w : hal_zoom) * pw / width;

					/* the window the picture was made from, in the HAL's frame (camera-lens45) */
					const double fw[4] = { windowed ? win.x : 0, windowed ? win.y : 0, windowed ? win.w : f->width,
						                   windowed ? win.h : f->height };

					cut_dissolve_frame(y, ys, cbcr, cs, 1, width, height, (const uint32_t[4]){ px, py, pw, ph }, fw, field);
				}
			}
		} else if ((pf == PF_X420 || pf == PF_X422 || pf == PF_XF20 || pf == PF_XF22) && CVPixelBufferGetPlaneCount(pb) == 2) {
			uint8_t *y = CVPixelBufferGetBaseAddressOfPlane(pb, 0);
			uint8_t *cbcr = CVPixelBufferGetBaseAddressOfPlane(pb, 1);

			size_t ys = CVPixelBufferGetBytesPerRowOfPlane(pb, 0), cs = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);
			bool c422 = pf == PF_X422 || pf == PF_XF22, video = pf == PF_X420 || pf == PF_X422;

			if (y != NULL && cbcr != NULL) {
				if (k > 1) {
					const uint8_t yb[2] = { 0, video ? 0x10 : 0 }, cb[2] = { 0, 0x80 };

					fill_outside(y, ys, width * 2, height, px * 2, (px + pw) * 2, py, py + ph, yb, 2);
					fill_outside(cbcr, cs, width * 2, c422 ? height : height / 2, px * 2, (px + pw) * 2, c422 ? py : py / 2,
					    c422 ? py + ph : (py + ph) / 2, cb, 2);
				}
				e = oneios_camera_scale_10bit_tone(f, picture, y + py * ys + px * 2, ys, cbcr + (c422 ? py : py / 2) * cs + px * 2,
				    cs, pw, ph, c422, video, windowed ? &win : NULL, toned ? &scale_tone : NULL);
				/* camera-lens55 (zm172: video's 0.5x -> 1x a hard cut, its shift, scale and colour in one frame): the cut's
				 * match and dissolve on video's 10-bit preview too, as on the 8-bit one (4:2:0 only) */
				if (e == 0 && !c422 && aligning && windowed && out == &s->out[0] && win.w > 0 &&
				    cut_align_frame(y + py * ys + px * 2, ys, 2, pw, ph, hal_zoom * f->width / win.w, &again)) {
					cut_align_now(&adx, &ady, &asc);
					asc *= again;
					pthread_mutex_lock(&s->lock);
					windowed = output_window(s, out, f, width, height, k < 1 ? 1 / k : 1, adx, ady, asc, &win);
					pthread_mutex_unlock(&s->lock);
					e = oneios_camera_scale_10bit_tone(f, picture, y + py * ys + px * 2, ys,
					    cbcr + py / 2 * cs + px * 2, cs, pw, ph, c422, video, windowed ? &win : NULL,
					    toned ? &scale_tone : NULL);
				}
				if (e == 0 && !c422 && dissolving && out == &s->out[0]) {
					double field = (windowed && win.w > 0 ? hal_zoom * f->width / win.w : hal_zoom) * pw / width;
					const double fw[4] = { windowed ? win.x : 0, windowed ? win.y : 0, windowed ? win.w : f->width,
						                   windowed ? win.h : f->height };

					cut_dissolve_frame(y, ys, cbcr, cs, 2, width, height, (const uint32_t[4]){ px, py, pw, ph }, fw, field);
				}
			}
		} else if (pf == PF_BGRA) {
			uint8_t *bgra = CVPixelBufferGetBaseAddress(pb);

			size_t bs = CVPixelBufferGetBytesPerRow(pb);

			if (bgra != NULL) {
				if (k > 1) {
					const uint8_t black[4] = { 0, 0, 0, 255 };

					fill_outside(bgra, bs, width * 4, height, px * 4, (px + pw) * 4, py, py + ph, black, 4);
				}
				e = oneios_camera_scale_bgra_window(f, picture, bgra + py * bs + px * 4, bs, pw, ph, windowed ? &win : NULL);
			}
		}
		if (e == 0 && frame_turned(f)) {
			e = turn_buffer(pb, pf, width, height);
		}
		CVPixelBufferUnlockBaseAddress(pb, 0);
	}
	if (t != NULL) {
		t->scale_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - scale_from - wire_ns - touch_at;
	} else {
		atomic_fetch_add(&hub_scale_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - scale_from);
	}
	if (lock_rc != kCVReturnSuccess || e != 0) {
		CVPixelBufferRelease(pb);
		_Block_release(handler);
		if (md != NULL) {
			CFRelease(md);
		}
		pthread_mutex_lock(&s->lock);
		if (lock_rc == kCVReturnSuccess && !out->said_format) {
			out->said_format = true;
			oneios_camera_say("%s: %ux%u '%c%c%c%c' buffers are not filled here", out->name, width, height, (char)(pf >> 24),
			    (char)(pf >> 16), (char)(pf >> 8), (char)pf);
		}
		return false;
	}
	/* Clear recycled pool buffer attachments so metadata from prior frames cannot leak across frames. */
	CVBufferRemoveAllAttachments(pb);
	if (!tag_learned_colour(pb, out->name)) {
		if (pf != PF_BGRA) {
			CVBufferSetAttachment(pb, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVAttachmentMode_ShouldPropagate);
		}
		CVBufferSetAttachment(pb, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2, kCVAttachmentMode_ShouldPropagate);
		CVBufferSetAttachment(pb, kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_ITU_R_709_2, kCVAttachmentMode_ShouldPropagate);
	}
	if (md != NULL) {
		CVBufferSetAttachment(pb, md_attachment, md, kCVAttachmentMode_ShouldPropagate);
		CFRelease(md);
	}
	handler_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	((pixel_buffer_handler)handler)(pb, CMClockMakeHostTimeFromSystemUnits(pts_units));
	handler_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - handler_from;
	if (t != NULL) {
		t->handler_ns += handler_ns;
	} else {
		atomic_fetch_add(&hub_handler_ns, handler_ns);
		if (handler_ns > atomic_load(&hub_handler_max_ns)) {
			atomic_store(&hub_handler_max_ns, handler_ns);
		}
	}
	_Block_release(handler);

	pthread_mutex_lock(&s->lock);
	if (!still && atomic_load(&s->graph_running) && out->enabled) {
		ocp_hold(&out->held, &pb_ops, NULL, pb);
	} else {
		CVPixelBufferRelease(pb);
	}
	if (out->delivered++ == 0) {
		oneios_camera_say("%s %s: the first picture given (%ux%u '%c%c%c%c' from %ux%u)", s->camera->name, out->name, width, height,
		    (char)(pf >> 24), (char)(pf >> 16), (char)(pf >> 8), (char)pf, f->width, f->height);
	}
	return true;
}

/* ---- the back lenses (README "The back lenses") ---- */

/* Boot argument oneios-camera-lenses=0: the back wide camera alone, no ultra-wide, telephoto or lens groups. */
static bool
lenses_wanted(void)
{
	static int wanted = -1;

	if (wanted < 0) {
		wanted = !oneios_camera_boot_arg("oneios-camera-lenses=0");
		if (!wanted) {
			oneios_camera_say("oneios-camera-lenses=0: the back wide camera alone");
		}
	}
	return wanted != 0;
}

/* The plist's entry of a device (AVCaptureDevices: { uniqueName ... }), or NULL. */
static CFDictionaryRef
session_device(const char *unique_name)
{
	CFArrayRef devices = session_plist != NULL && CFGetTypeID(session_plist) == CFDictionaryGetTypeID() ?
	    CFDictionaryGetValue(session_plist, CFSTR("AVCaptureDevices")) : NULL;

	for (CFIndex i = 0; devices != NULL && CFGetTypeID(devices) == CFArrayGetTypeID() && i < CFArrayGetCount(devices); i++) {
		CFDictionaryRef d = CFArrayGetValueAtIndex(devices, i);
		CFStringRef name = CFGetTypeID(d) == CFDictionaryGetTypeID() ? CFDictionaryGetValue(d, CFSTR("uniqueName")) : NULL;
		char text[80] = "";

		if (name != NULL && CFGetTypeID(name) == CFStringGetTypeID() && CFStringGetCString(name, text, sizeof(text), kCFStringEncodingUTF8) &&
		    strcmp(text, unique_name) == 0) {
			return d;
		}
	}
	return NULL;
}

static CFStringRef
lens_port(enum lens lens)
{
	return lens == LENS_SUPERWIDE ? port_superwide : lens == LENS_TELE ? port_tele : port_back;
}

/*
 * A lens's base zoom factor: the field of view of the ultra-wide over the lens's, as CMCapture computes the zoom of a
 * group with it (V54's "Back Triple Camera" synchronizedStreamsBaseZoomFactorOverrides: PortTypeBackSuperWide 1,
 * PortTypeBack 1.7754, PortTypeBackTelephoto 7.63422; these are the values without the plist).
 */
static double
lens_base(enum lens lens)
{
	static double base[4];
	static bool read;

	if (!read) {
		CFDictionaryRef triple = session_device("Back Triple Camera");
		CFDictionaryRef over = triple != NULL ? CFDictionaryGetValue(triple, CFSTR("synchronizedStreamsBaseZoomFactorOverrides")) : NULL;

		base[LENS_SUPERWIDE] = 1;
		base[LENS_WIDE] = 1.7754;
		base[LENS_TELE] = 7.63422;
		for (int l = LENS_WIDE; over != NULL && CFGetTypeID(over) == CFDictionaryGetTypeID() && l <= LENS_TELE; l++) {
			double v = number_of(CFDictionaryGetValue(over, lens_port((enum lens)l)), 0);

			if (v > 0.1 && v < 100) {
				base[l] = v;
			}
		}
		read = true;
	}
	return lens > LENS_NONE && lens <= LENS_TELE ? base[lens] : 1;
}

/* A lens's field of view against the wide one's (the ultra-wide 0.56, the telephoto 4.3): the HAL's zoom of its 1x. */
static double
lens_of_wide(enum lens lens)
{
	return lens_base(lens) / lens_base(LENS_WIDE);
}

static _Atomic uint32_t lens_zoom_milli;        /* the zoom the host has, x1000 of the wide (0: none sent yet) */
/* iOS's zoom now and before its last change (x1000, the group's), when it changed; the focal length of the frame the hub
 * gives now (0: not said): lens_hold_k, lens_tone */
static _Atomic uint32_t ios_zoom_milli, ios_zoom_prev_milli, frame_focal_um;
/* The same frame's own zoom ratio x1000 (0: its result gave none) and its camera: the physical camera's id + 1 (0: not
 * given), and a number that names the camera for what follows it (frame_camera: the physical id once one was given,
 * kept over a frame whose result is borrowed; else the focal length) */
static _Atomic uint32_t frame_zoom_milli, frame_physical, frame_camera;
/* camera-lens51: the same frame's sensor time (the host's capture timestamp, ns; 0 not known), for the switch trace */
static _Atomic uint64_t frame_sensor_ns;
static _Atomic uint64_t ios_zoom_ns;
static _Atomic bool lens_hal_zoom;              /* the host takes the zoom: the HAL crops (and picks the lens), not us */
/*
 * camera-zoom1 (2026-12-13, perf1: the owner's "many twitches" in an Instagram story zoomed by a held finger near 3x):
 * the lens whose zoom iOS's zoom sends to the HAL whole (oneios_camera_ios_zoom: placed; LENS_NONE: none), and when that
 * last changed. Instagram sets the master's ZoomFactor at each step of the finger; each set sent the lens's own field
 * (1.00x) between the iOS zoom's placed 3.05-3.58x, 29 sends in 1.8 s: the HAL's smooth zoom restarted from 1x each time
 * (the frames' own zoom 1.02, 1.09, 1.20, 1.37, 1.02 ...), never reached its 3x camera, and the placement flipped with
 * each send (the screen +6.6% / -8.1% every 30-40 ms, 25 times). While placed, the ZoomFactor's and the group's sends
 * are left out (the iOS zoom has it); a camera's start and a new master send as before and end the placing.
 */
static _Atomic int lens_placed = LENS_NONE;
static _Atomic uint64_t lens_placed_ns;
static _Atomic uint32_t lens_placed_kept;       /* the ZoomFactor/group sends left out while placed */

/*
 * iOS's own zoom, frame by frame (2026-12-12, camera-lens24; oneios_camera_formats.h ocf_ios_ramp; README "zm140").
 * The stream selector (oneios_camera_ios_zoom) is given a lens button's target at once, but the preview crops each
 * frame by the zoom BWZoomCommandHandler ramps for that frame's time: OneiOSCamera.c's wrappers of its per-frame calls
 * (updateZoomModelForNextFrameWithPTS:captureID:, and ...AndAppliedZoomFactor...:delayedISPAppliedZoomFactor:, which
 * reports the zoom applied) hand each frame time and zoom here (oneios_camera_ios_zoom_frame), and
 * -[BWFigVideoCaptureDevice zoomCommandHandler:didApplyZoomFactor:...] its fudge (oneios_camera_ios_zoom_applied).
 * lens_hold_k places each master frame for iOS's zoom of that frame (ios_zoom_for): the one iOS said for its time, else
 * its ramp's own prediction (-[BWZoomCommandHandler predictRampZoomFactorAfterNumberOfFrames:...], unfudged), else
 * the selector's as before (not ramping). Boot argument oneios-camera-ios-ramp=0: the selector's zoom only (camera-lens23).
 * Lines: `lens: iOS's own zoom followed frame by frame ...` once; the switch trace's crops are iOS's own (`?`: guessed).
 * camera-lens25 (zm141, README "zm141"): with the AndApplied call iOS crops each frame by the zoom its model computed
 * DELAY frames before (BWZoomDelayBuffer); the model's zooms are kept too (ios_model), DELAY learned from them
 * (ocf_ios_delay_match; line `lens: iOS crops each frame by the zoom it computed N frames before ...` when it changes),
 * so the next DELAY frames are placed for their known crop, and the ones past it for the handler's prediction of the
 * model; a guess keeps a lower bound that ocf_master_place covers (no black around the picture).
 */
static pthread_mutex_t ios_ramp_lock = PTHREAD_MUTEX_INITIALIZER;
static struct ocf_ios_ramp ios_ramp;
/* camera-lens25: the zoom iOS's model computed for each frame time (the AndApplied call's own, unfudged), and the frames
 * between it and the crop (ocf_ios_delay_match; -1: not learned) */
static struct ocf_ios_ramp ios_model;
static int ios_delay = -1;
/* camera-lens46 (zm156-zm163): the delay learned in a zoom in's ramp ([0]) and a zoom out's ([1]), -1 not learned */
static int ios_delay_way[2] = { -1, -1 };
/* camera-lens47 (zm165): and by the model's zoom (ocf_ios_delay_map): iOS sets it from the zoom */
static struct ocf_ios_delay_map ios_delay_map;
static unsigned ios_delay_misses;
static double ios_ramp_fudge = 1, ios_ramp_last, ios_model_last; /* applied / unfudged; the last zooms (unfudged) */
static _Atomic bool ios_ramp_delayed;                   /* iOS reports the zoom applied (the AndApplied call) */
/* camera-lens50: the last times of each call (ocf_ios_delayed_now: video mode's plain calls end "delayed") */
static _Atomic uint64_t ios_ramp_delayed_ns, ios_ramp_plain_ns;
/* camera-lens29 (zm145): the master's frames dropped for want of a buffer, no steps of iOS's ramp (ocf_ios_drops) */
static struct ocf_ios_drops ios_drops;
/* camera-lens31 (zm146): the master's frames given to iOS, counted from the last said (ocf_ios_sent_ahead) */
static struct ocf_ios_drops ios_sent;
static int64_t ios_sent_last;

/* The master frame of PTS_NS given to iOS (once a frame time, whatever its outputs). */
static void
ios_sent_note(int64_t pts_ns)
{
	pthread_mutex_lock(&ios_ramp_lock);
	if (pts_ns != 0 && pts_ns != ios_sent_last) {
		ios_sent_last = pts_ns;
		ocf_ios_drop_note(&ios_sent, pts_ns);
	}
	pthread_mutex_unlock(&ios_ramp_lock);
}

static void
ios_drop_note(int64_t pts_ns)
{
	pthread_mutex_lock(&ios_ramp_lock);
	ocf_ios_drop_note(&ios_drops, pts_ns);
	pthread_mutex_unlock(&ios_ramp_lock);
}

static bool
ios_ramp_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-ios-ramp=0");
		oneios_camera_say("lens: iOS's own zoom %s", on ? "followed frame by frame (BWZoomCommandHandler): each master frame "
		    "placed for the crop iOS gives that frame, not the target its stream selector is given at once "
		    "(oneios-camera-ios-ramp=0: the target)" : "not followed (oneios-camera-ios-ramp=0): the stream selector's target");
	}
	return on > 0;
}

/* camera-lens46: iOS's delay kept for each way of its zoom (ocf_ios_delay_for), where the lens hold is on (the S25
 * Ultra's row); boot argument oneios-camera-ios-delay-way=0: the one learned last for both (camera-lens25 to 45) */
static bool
ios_delay_way_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-ios-delay-way=0");
		oneios_camera_say(on ? "lens: iOS's delay kept for a zoom out and a zoom in apart (2 and 0 frames in every "
		                       "boot): a zoom out's first frames placed for the crops it knows "
		                       "(oneios-camera-ios-delay-way=0: one delay)" :
		                       "lens: iOS's delay the one learned last, whichever way its zoom goes");
	}
	return on > 0;
}

/* camera-lens47 (zm165): iOS's delay kept by the way and the model's zoom too (ocf_ios_delay_map), with the delay by
 * the way; boot argument oneios-camera-ios-delay-zoom=0: by the way alone (camera-lens46) */
static bool
ios_delay_zoom_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = ios_delay_way_on() && !oneios_camera_boot_arg("oneios-camera-ios-delay-zoom=0");
		oneios_camera_say(on ? "lens: iOS's delay kept by the way and the zoom of its model (it changes near a lens's "
		                       "switch-over: a zoom out's 2 frames, then 1 or 3): each frame placed with the one "
		                       "learned for its zoom (oneios-camera-ios-delay-zoom=0: by the way alone)" :
		                       "oneios-camera-ios-delay-zoom=0: iOS's delay by the way of its zoom alone");
	}
	return on > 0;
}

/*
 * camera-lens48 (zm166): iOS crops each frame by its model's zoom fudged (ocf_ios_fudge; -[BWZoomCommandHandler
 * appliedZoomFactor]); the model's zooms (ios_ramp, ios_model) stay unfudged, as iOS gives them, and are fudged where
 * a crop is made of them (ios_zoom_for, lens_trace_shown); the selector's target (fudged) unfudged for the guess, so
 * that a zoom in toward the wide's 2.0 is not taken for a zoom out from the model's 1.78 on (zm166's 0.5x -> 1x placed
 * with a zoom out's delay of 2: for 1.00 and 1.08 where iOS cropped 1.08 and 1.11, black at the cut). Learned from the
 * handler's own applyFudgeToZoomFactor: when its handler is first kept, again when a frame's check differs. Where the
 * lens hold is on (the S25 Ultra's row); boot argument oneios-camera-ios-fudge=0: the model's zoom as iOS's crop
 * (camera-lens47).
 */
static pthread_mutex_t ios_fudge_lock = PTHREAD_MUTEX_INITIALIZER;     /* a leaf: nothing else taken under it */
static struct ocf_ios_fudge ios_fudge, ios_fudge_new;
static bool ios_fudge_known;
static unsigned ios_fudge_gen, ios_fudge_learns;

static bool
ios_fudge_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && ios_ramp_on() && !oneios_camera_boot_arg("oneios-camera-ios-fudge=0");
		if (lens_hold_on()) {
			oneios_camera_say(on ? "lens: iOS's crop of each frame its model's zoom fudged (BWZoomCommandHandler's "
			                       "zoom ranges: the wide's 2.0 is its 1.7754, learned from the handler), the screen never "
			                       "stepping against the way to iOS's target (oneios-camera-ios-fudge=0: the model's "
			                       "zoom)" : "oneios-camera-ios-fudge=0: iOS's crop taken as its model's zoom");
		}
	}
	return on > 0;
}

static double
ios_fudge_ask(void *ctx, double z)
{
	(void)ctx;
	return oneios_camera_ios_zoom_fudge(z);
}

/* the fudge known now (learned once for the handler kept, and again when the handler's own fudge of ZOOM, asked once a
 * frame, is not the table's); the hub's thread, outside ios_ramp_lock (the handler takes its own lock) */
static bool
ios_fudge_ready(double zoom)
{
	unsigned gen = oneios_camera_ios_zoom_handler_gen();
	double asked = -1, kept = 0;
	bool known, again;

	if (!ios_fudge_on() || gen == 0) {
		return false;
	}
	pthread_mutex_lock(&ios_fudge_lock);
	known = ios_fudge_known && ios_fudge_gen == gen;
	if (known && zoom > 0) {
		kept = ocf_ios_fudge_apply(&ios_fudge, zoom);
	}
	pthread_mutex_unlock(&ios_fudge_lock);
	if (known && zoom > 0) {
		asked = oneios_camera_ios_zoom_fudge(zoom);
	}
	again = !known || (asked > 0 && fabs(asked - kept) > 1e-4 * asked);
	if (again && ios_fudge_learns < 64) {
		/* about 1,000 calls of the handler's, a few ms, once a handler (at most 64 times a process) */
		bool ok = ocf_ios_fudge_learn(&ios_fudge_new, ios_fudge_ask, NULL);
		char text[200] = "";
		size_t at = 0;

		ios_fudge_learns++;
		/* the ranges as learned: the knots where it is not the identity, lowest first (a line only when it changed) */
		for (unsigned i = 0; ok && i < ios_fudge_new.n && at + 40 < sizeof(text); i++) {
			bool own = fabs(ios_fudge_new.y[i] - ios_fudge_new.x[i]) > 1e-5 * ios_fudge_new.x[i];
			bool before = i > 0 && fabs(ios_fudge_new.y[i - 1] - ios_fudge_new.x[i - 1]) > 1e-5 * ios_fudge_new.x[i - 1];
			bool after = i + 1 < ios_fudge_new.n &&
			    fabs(ios_fudge_new.y[i + 1] - ios_fudge_new.x[i + 1]) > 1e-5 * ios_fudge_new.x[i + 1];

			if (own && (!before || !after)) {
				int w = snprintf(text + at, sizeof(text) - at, "%s%.3f -> %.3f", at ? (before ? " to " : ", ") : "",
				    ios_fudge_new.x[i], ios_fudge_new.y[i]);

				at += w > 0 ? (size_t)w : 0;
			}
		}
		pthread_mutex_lock(&ios_fudge_lock);
		if (ok) {
			bool changed = !ios_fudge_known || ios_fudge.n != ios_fudge_new.n ||
			    memcmp(ios_fudge.y, ios_fudge_new.y, sizeof(double) * ios_fudge_new.n) != 0;

			ios_fudge = ios_fudge_new;
			ios_fudge_known = true;
			ios_fudge_gen = gen;
			pthread_mutex_unlock(&ios_fudge_lock);
			if (changed) {
				oneios_camera_say("lens: iOS's fudge learned (%u knots, the %u%s time): %s", ios_fudge_new.n,
				    ios_fudge_learns, ios_fudge_learns == 1 ? "st" : "th", at ? text : "none (the identity)");
			}
		} else {
			pthread_mutex_unlock(&ios_fudge_lock);
			oneios_camera_say("lens: iOS's fudge not learned (the handler gave no zoom): its model's zoom taken");
		}
		known = ok;
	}
	return known;
}

/* camera-lens49 (zm167): a zoom iOS gives fudged (its model's, the handler's prediction) in its model's units: the
 * learned fudge removed (ocf_ios_unfudge), else over RATIO (camera-lens24's one ratio, applied over unfudged of the last
 * frame: 1.6-3% off in a ramp, the crops placed from it 2-4% off iOS's and its delay matched a frame off). Any thread
 * (ios_fudge_lock is a leaf: taken under ios_ramp_lock and the handler's lock too). */
static double
ios_unfudge(double fudged, double ratio)
{
	double z;

	pthread_mutex_lock(&ios_fudge_lock);
	z = ocf_ios_unfudge(ios_fudge_known ? &ios_fudge : NULL, fudged, ratio);
	pthread_mutex_unlock(&ios_fudge_lock);
	return z;
}

/* Z (the model's unfudged zoom) as iOS's crop's zoom; FUDGED false: Z as it is. Any thread. */
static double
ios_fudge_apply(double z, bool fudged)
{
	pthread_mutex_lock(&ios_fudge_lock);
	z = fudged && ios_fudge_known ? ocf_ios_fudge_apply(&ios_fudge, z) : z;
	pthread_mutex_unlock(&ios_fudge_lock);
	return z;
}
void
oneios_camera_ios_zoom_applied(double applied, double unfudged)
{
	if (!(applied > 0) || !(unfudged > 0) || !ios_ramp_on()) {
		return;
	}
	pthread_mutex_lock(&ios_ramp_lock);
	ios_ramp_fudge = applied / unfudged;
	pthread_mutex_unlock(&ios_ramp_lock);
}

void
oneios_camera_ios_zoom_plain_seen(void)
{
	atomic_store(&ios_ramp_plain_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
}

/* camera-lens52: video mode's frames handed on with the master's applied zoom (OneiOSCamera.c, hook_applied_isp), where
 * the lens hold is on; oneios-camera-video-applied=0: as plain calls (camera-lens51), =1 elsewhere too. Line once. */
bool
oneios_camera_ios_video_applied_on(void)
{
	static _Atomic int on = -1;
	int v = atomic_load(&on);

	if (v < 0) {
		v = !oneios_camera_boot_arg("oneios-camera-video-applied=0") &&
		    (lens_hold_on() || oneios_camera_boot_arg("oneios-camera-video-applied=1"));
		atomic_store(&on, v);
		oneios_camera_say(v ? "lens: video mode's frames take the zoom iOS applied (updateAppliedZoomFactorForDelayed"
		                      "ISPAppliedZoomFactor:, its BWZoomDelayBuffer): the delay learned as in photo mode "
		                      "(oneios-camera-video-applied=0: each frame its own model zoom)" :
		                      "lens: video mode's frames each cropped by its own model zoom (no delay learned)");
	}
	return v > 0;
}

/* Video mode: iOS's plain frame calls came in the last 200 ms (photo mode makes none). */
static bool
ios_video_now(void)
{
	uint64_t plain = atomic_load(&ios_ramp_plain_ns);

	return plain != 0 && clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - plain < OCF_IOS_DELAYED_GONE_NS;
}

void
oneios_camera_ios_zoom_frame(int64_t pts_ns, double returned, bool delayed, double applied_unfudged)
{
	double zoom;

	if (!ios_ramp_on()) {
		return;
	}
	int said_delay = -2, kept_delay = -1, said_way = -1;
	bool by_way = ios_delay_way_on();       /* outside ios_ramp_lock: its line once */
	bool by_zoom = ios_delay_zoom_on();

	pthread_mutex_lock(&ios_ramp_lock);
	if (delayed) {
		double model = returned > 0 ? ios_unfudge(returned, ios_ramp_fudge) : ios_model_last;
		int d;

		atomic_store(&ios_ramp_delayed, true);
		atomic_store(&ios_ramp_delayed_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
		zoom = applied_unfudged > 0 ? applied_unfudged : ios_ramp_last;
		if (model > 0) {
			ios_model_last = model;
			ocf_ios_ramp_frame(&ios_model, pts_ns, model);
		}
		/* the delay between the model and the crop: the one model zoom the applied one equals. A ramp's frames that
		 * equal none (3 in a row) are said, and the delay learned last is kept (camera-lens26: zm142's 8x -> 1x lost it
		 * there, and 63 of its 64 crops were guessed from the last steps, the handler never asked; placed for 9.01
		 * where iOS cropped 7.92, screen steps of 1.42 and 0.63) */
		d = applied_unfudged > 0 ? ocf_ios_delay_match(&ios_model, applied_unfudged) : -1;
		if (d >= 0) {
			int way = by_way ? ocf_ios_ramp_way(&ios_model, d) : -1;

			ios_delay_misses = 0;
			said_delay = d != ios_delay || (way >= 0 && d != ios_delay_way[way]) ? d : -2;
			said_way = way;
			ios_delay = d;
			if (way >= 0) {
				ios_delay_way[way] = d;
				if (by_zoom && model > 0) {
					ocf_ios_delay_map_note(&ios_delay_map, way, model, d);
				}
			}
		} else if (applied_unfudged > 0 && zoom != ios_ramp_last && ++ios_delay_misses == 3 && ios_delay >= 0) {
			said_delay = -1;
			kept_delay = ios_delay;
		}
	} else {
		/* the call gives the zoom (fudged) when it changed, else 0 */
		zoom = returned > 0 ? ios_unfudge(returned, ios_ramp_fudge) : ios_ramp_last;
		atomic_store(&ios_ramp_plain_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
	}
	if (!(zoom > 0)) {
		zoom = atomic_load(&ios_zoom_milli) / 1000.0;
	}
	ios_ramp_last = zoom;
	ocf_ios_ramp_frame(&ios_ramp, pts_ns, zoom);
	pthread_mutex_unlock(&ios_ramp_lock);
	if (said_delay != -2) {
		static _Atomic uint64_t said_ns;
		uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), was = atomic_load(&said_ns);

		/* when it changes, at most a line a second */
		if (now - was >= 1000000000ull && atomic_compare_exchange_strong(&said_ns, &was, now)) {
			if (said_delay >= 0) {
				oneios_camera_say("lens: iOS crops each frame by the zoom it computed %d frames before "
				    "(BWZoomDelayBuffer)%s: the crops of the next %d frames known when they are placed, the ones "
				    "past them from its model", said_delay,
				    said_way == 1 ? " in a zoom out" : said_way == 0 ? " in a zoom in" : "", said_delay);
			} else {
				oneios_camera_say("lens: iOS's crop equals none of the zooms its model computed (3 frames in a ramp): the "
				    "delay learned last kept (%d frames)", kept_delay);
			}
		}
	}
}

/* The frame time iOS gets for a frame of PTS_UNITS (CMClockMakeHostTimeFromSystemUnits, as deliver_locked gives it), ns. */
static int64_t
pts_ns_of(uint64_t pts_units)
{
	CMTime t = CMClockMakeHostTimeFromSystemUnits(pts_units);

	return t.timescale > 0 ? (int64_t)((__int128)t.value * 1000000000 / t.timescale) : 0;
}

/* camera-lens31 (zm146): the frames past the last said counted as given to iOS (ocf_ios_sent_ahead), not by time;
 * boot argument oneios-camera-ios-sent=0: by time (camera-lens30). Line once. */
static bool
ios_sent_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-ios-sent=0");
		oneios_camera_say(on ? "lens: iOS's crop of a frame past the last it said: the frames given to iOS since counted, "
		                       "not the time (a gap with no frame is no step of its ramp; oneios-camera-ios-sent=0: by time)" :
		                       "oneios-camera-ios-sent=0: iOS's crops past the last said counted by time");
	}
	return on > 0;
}

/* camera-lens32 (zm147): the handler's prediction kept within the model's own steps carried on (at most 2 times its
 * last steps and 5% a frame: ocf_ios_zoom_predicted); boot argument oneios-camera-predict-bound=0: as the handler
 * predicts (camera-lens31). Line once. */
static bool
ios_predict_bound_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-predict-bound=0");
		oneios_camera_say(on ? "lens: the handler's prediction of iOS's crop kept within its model's own last steps "
		                       "(oneios-camera-predict-bound=0: as predicted)" :
		                       "oneios-camera-predict-bound=0: the handler's prediction of iOS's crop used as it is");
	}
	return on > 0;
}

/* A zoom in of iOS's own the HAL's picture covers, shown at least OCF_COVER_IN of the field asked (camera-lens35, zm151's
 * 0.5x -> 8x: 0.18 of it for 10 frames, a box); boot argument oneios-camera-cover-in=0: eased 9% a frame however far
 * behind iOS (camera-lens34). Line once. */
static bool
lens_cover_in_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-cover-in=0");
		oneios_camera_say(on ? "lens: a zoom in of iOS's own shown at least 95%% of the field it asks where the HAL's picture "
		                       "covers it (oneios-camera-cover-in=0: eased 9%% a frame)" :
		                       "oneios-camera-cover-in=0: a zoom in eased 9%% a frame however far behind iOS");
	}
	return on > 0;
}

/* iOS's crop (its zoom, the group's units) of the master frame of time PTS_NS (ocf_ios_zoom_guess): G->how SAID, KNOWN
 * (the model's of the delay before), PREDICTED (the handler's own), GUESS (its last steps carried on; G->lo its lower
 * bound), NONE (G->zoom 0: not known, the stream selector's zoom stands). */
/*
 * Whether the frames are cropped by a zoom some frames old (photo mode's AndApplied calls) or by their own (video
 * mode's plain calls): camera-lens50, ocf_ios_delayed_now; boot argument oneios-camera-video-predict=0: delayed from
 * the first AndApplied call on, as camera-lens33 to 49. On where the lens hold is on (the S25 Ultra's row), elsewhere
 * with oneios-camera-video-predict=1. Says each change (a mode change: rare).
 */
static bool
ios_delayed_now(void)
{
	static int on = -1;
	static _Atomic int said = -1;
	bool d;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-video-predict=0") &&
		    (lens_hold_on() || oneios_camera_boot_arg("oneios-camera-video-predict=1"));
		if (!on) {
			oneios_camera_say("lens: iOS's frames taken as cropped by a zoom some frames old from its first "
			    "AndApplied call on, video mode too (camera-lens49; oneios-camera-video-predict=1: by the calls)");
		}
	}
	if (on == 0) {
		return atomic_load(&ios_ramp_delayed);
	}
	d = ocf_ios_delayed_now(atomic_load(&ios_ramp_delayed_ns), atomic_load(&ios_ramp_plain_ns));
	if (atomic_exchange(&said, d ? 1 : 0) != (d ? 1 : 0) && atomic_load(&ios_ramp_plain_ns) != 0) {
		oneios_camera_say(d ? "lens: iOS's frame calls give the zoom applied (photo mode, or video's master call): each "
		                      "frame cropped by its model's zoom some frames before (BWZoomDelayBuffer)" :
		                      "lens: iOS's frame calls give no applied zoom (video mode): each frame cropped by its "
		                      "model's own zoom, the crops past the last said asked of the handler's prediction "
		                      "(camera-lens50; oneios-camera-video-predict=0: as photo mode's)");
	}
	return d;
}

/*
 * camera-lens51 (zm170): in video mode, a frame the handler says no ramp for (its prediction 0) placed for the last
 * steps carried on, not the last said zoom (ocf_ios_zoom_predicted_video). Where the lens hold is on; boot argument
 * oneios-camera-video-guess=0: the last said (camera-lens50), =1 elsewhere too. Line once.
 */
static bool
ios_video_guess_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-video-guess=0") &&
		    (lens_hold_on() || oneios_camera_boot_arg("oneios-camera-video-guess=1"));
		oneios_camera_say(on ? "lens: video mode, a frame the handler predicts no ramp for: the last steps carried on "
		                       "(oneios-camera-video-guess=0: the last said)" :
		                       "lens: video mode, a frame the handler predicts no ramp for: the last said zoom");
	}
	return on > 0;
}

static void
ios_zoom_for(int64_t pts_ns, bool roomy, bool steady, struct ocf_ios_guess *g)
{
	static double checked;  /* camera-lens48: the zoom of the frame before, its fudge checked (the hub's thread) */
	double fudge, target = atomic_load(&ios_zoom_milli) / 1000.0;

	memset(g, 0, sizeof(*g));
	if (pts_ns == 0 || !ios_ramp_on()) {
		return;
	}
	bool by_zoom = ios_delay_zoom_on();     /* outside ios_ramp_lock: its line once */
	bool delayed = ios_delayed_now();
	/* camera-lens48: the selector's target (fudged) in the model's units, a range's first (the wide's 1.775 is 2.0) */
	bool fudged = ios_fudge_ready(checked);

	if (fudged) {
		pthread_mutex_lock(&ios_fudge_lock);
		target = ocf_ios_fudge_remove(&ios_fudge, target);
		pthread_mutex_unlock(&ios_fudge_lock);
	}

	pthread_mutex_lock(&ios_ramp_lock);
	double now = 0;

	(void)ocf_ios_ramp_back(&ios_ramp, 0, &now);
	ocf_ios_zoom_guess_map(&ios_ramp, &ios_model, delayed, by_zoom ? &ios_delay_map : NULL,
	    ocf_ios_delay_for(ios_delay, ios_delay_way, target, now), pts_ns, target, ios_sent_on() ? &ios_sent : NULL,
	    &ios_drops, g);
	fudge = ios_ramp_fudge;
	pthread_mutex_unlock(&ios_ramp_lock);
	if (g->predict != 0) {
		/* outside ios_ramp_lock: the handler takes its own lock, and the per-frame calls take ios_ramp_lock under it */
		double pred = oneios_camera_ios_zoom_predict(g->predict);

		g->bounded = g->bounded && ios_predict_bound_on();
		g->strict = roomy;
		g->steady = steady;
		/* < 0: no handler to ask; camera-lens51: 0 in video mode, the last steps carried on (ios_video_guess_on) */
		ocf_ios_zoom_predicted_video(g, pred > 0 ? ios_unfudge(pred, fudge) : pred, target,
		    !delayed && atomic_load(&ios_ramp_plain_ns) != 0 && ios_video_guess_on());
	}
	checked = g->zoom;
	/* camera-lens48: the guess (the model's) as iOS's crop: fudged, its bound the least of the fudge down to it */
	if (fudged) {
		pthread_mutex_lock(&ios_fudge_lock);
		ocf_ios_guess_fudge(&ios_fudge, g);
		pthread_mutex_unlock(&ios_fudge_lock);
	}
}

/*
 * The zoom of the stream in use goes to the host as the HAL's zoom ratio against the wide camera: on the S25 Ultra's
 * logical back camera, Samsung's own lens switching then takes the 0.6x, 1x, 3x or 5x camera, at once and without a
 * restart, so that every lens of iOS shows its real field of view and a pinch through 1x, 2x, 3x, 5x stays sharp.
 * Sent through AppleH9CamIn's user client (oneios_camera_control_transient), never taking the camera from the hub.
 * Only changes of more than 0.5% are sent; at most one line a second.
 */
static void zoom_place_set(double field, double master_of_wide, double asked);

/* lens_zoom_send with the picture's placement: PLACED, the HAL takes iOS's software zoom (oneios_camera_ios_zoom) and the
 * picture is placed at 1/zoom in the middle of each buffer; else the HAL gives the lens's own field of view. */
/*
 * The zoom sends' time (zm111, 2026-12-11): a control call holds the kernel camera driver's lock (ocd_lock) while the
 * host answers, and the hub's read, even the one that does not wait (the cover's), takes that lock. zm111's first
 * telephoto and ultra-wide switches had gaps of 207-295 ms between frames that the armed cover did not fill. The switch's
 * cost line says the sends in its window and the slowest (hub_switch_note).
 */
static _Atomic uint64_t zoom_sends_total, zoom_send_max_ns;

static void
zoom_send_note(uint64_t took)
{
	uint64_t was = atomic_load(&zoom_send_max_ns);

	atomic_fetch_add(&zoom_sends_total, 1);
	while (took > was && !atomic_compare_exchange_weak(&zoom_send_max_ns, &was, took)) {
	}
}

static void lens_zoom_sent(uint32_t last, uint32_t milli);

/*
 * The wide first (camera-lens51, zm170's video 1x -> 0.5x): in video mode the HAL's wide sits at iOS's video zoom (1.52x
 * of the wide at iOS's 1x), and a zoom out below 1x sent at once left it there for the ultra-wide's 238 ms start: the
 * screen stood at 1.5x, then eased 1.44x -> 0.60x at 9% a frame (11 frames; the movie's seven of about 10%). Now such a
 * send asks the HAL for 1.0 first (its wide widened in a frame or two, digitally, so the hold follows iOS's ramp down to
 * 1x), and the zoom asked (WIDE_FIRST_MILLI) once a frame shows 1.03x or wider or after WIDE_FIRST_MAX_NS
 * (lens_wide_first_due, the hub's). In video mode (iOS's plain frame calls, ios_delayed_now) where the lens hold is on;
 * boot argument oneios-camera-wide-first=0: the zoom asked at once (camera-lens50), =1 elsewhere too.
 */
#define WIDE_FIRST_MAX_NS 100000000ull
static _Atomic uint32_t wide_first_milli, wide_first_field_milli, wide_first_master_milli;
static _Atomic uint64_t wide_first_ns;

static bool
wide_first_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-wide-first=0") &&
		    (lens_hold_on() || oneios_camera_boot_arg("oneios-camera-wide-first=1"));
		oneios_camera_say(on ? "lens: video mode's zoom out below 1x: the HAL's wide widened to 1x first, the zoom asked "
		                       "once it shows it (oneios-camera-wide-first=0: at once)" :
		                       "lens: video mode's zoom out below 1x sent at once");
	}
	return on > 0;
}

static void
lens_zoom_send_placed(const struct stream *s, double zoom, const char *why, bool placed)
{
	static bool said_taken, said_refused;
	static uint64_t said_ns;
	double total = lens_of_wide(s->camera->lens) * (zoom < 1 ? 1 : zoom);
	uint32_t milli = total < 0.1 ? 100u : total > 100 ? 100000u : (uint32_t)(total * 1000 + 0.5);
	uint32_t last = atomic_load(&lens_zoom_milli), first = 0, pend = atomic_load(&wide_first_milli);
	double field;
	struct timespec ts;
	uint64_t now;
	bool sends;
	int e;

	if (s->camera->lens == LENS_NONE || !lenses_wanted()) {
		return;
	}
	if (pend != 0) {
		if (milli == pend) {
			return;         /* waiting for the wide (lens_wide_first_due) */
		}
		(void)atomic_compare_exchange_strong(&wide_first_milli, &pend, 0);     /* another zoom asked meanwhile */
	}
	/* the field of the HAL's picture against the wide's: the whole zoom when placed, else the lens's own field (the stream's
	 * own ZoomFactor is the picture's, shown whole) */
	sends = !(last != 0 && (milli > last ? milli - last : last - milli) * 200u < last);
	field = atomic_load(&lens_hal_zoom) ? (placed ? total : lens_of_wide(s->camera->lens)) : 0;
	if (sends && last > 1005u && milli < 1000u && ios_video_now() && wide_first_on()) {
		atomic_store(&wide_first_field_milli, (uint32_t)(field * 1000 + 0.5));
		atomic_store(&wide_first_master_milli, (uint32_t)(lens_of_wide(s->camera->lens) * 1000 + 0.5));
		atomic_store(&wide_first_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
		atomic_store(&wide_first_milli, milli);
		first = milli, milli = 1000u;
		field = field > 0 ? 1.0 : 0;
	}
	zoom_place_set(field, lens_of_wide(s->camera->lens), (sends ? milli : last) / 1000.0);  /* the ratio last sent */
	if (!sends) {
		return;
	}
	{
		uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), took;

		e = oneios_camera_control_transient(ONEIOS_CAMERA_ZOOM, ONEIOS_CAMERA_WIDE, milli, 1);
		took = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from;
		zoom_send_note(took);
	}
	if (e != 0) {
		atomic_store(&lens_hal_zoom, false);
		zoom_place_set(0, 1, 0);
		if (!said_refused) {
			said_refused = true;
			oneios_camera_say("lens: the host refused the zoom (%s): the plug-in crops", strerror(-e));
		}
		return;
	}
	lens_zoom_sent(last, milli);
	if (!said_taken) {
		said_taken = true;
		oneios_camera_say("lens: the host takes the zoom: the phone's HAL picks the lens");
	}
	clock_gettime(CLOCK_MONOTONIC, &ts);
	now = (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
	if (now - said_ns >= 1000000000ull || first != 0) {
		char more[96] = "";

		if (first != 0) {
			snprintf(more, sizeof(more), "; the wide first (video mode): %.2fx asked once the HAL's wide shows 1x",
			    first / 1000.0);
		}
		said_ns = now;
		oneios_camera_say("lens: zoom %.2fx of the wide (%s %.2f, %s)%s", milli / 1000.0, s->camera->name, zoom, why,
		    more);
	}
}

/* What follows a zoom the host took (MILLI, LAST the one before): the cover armed and the switch measured when it
 * crosses a camera's range. */
static void
lens_zoom_sent(uint32_t last, uint32_t milli)
{
	atomic_store(&lens_zoom_milli, milli);
	atomic_store(&lens_hal_zoom, true);
	if (ocf_cover_crosses(last, milli)) {
		uint64_t at = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

		cover_arm();     /* the HAL may change its camera now (hub_cover_read) */
		atomic_store(&lens_cover_send_ns, at);  /* camera-lens49: the glide's cut timed from here */
		/* the master kept (none changed in the last 300 ms, and none waiting): the HAL's own camera change measured as a
		 * switch */
		/* camera-lens54 (zm172): not while a master switch's window is still open (its trace goes on through the HAL's
		 * camera change; all three of zm172's switches to 8x had their trace restarted here, the switch's own frames lost) */
		if (at - atomic_load(&lens_master_change_ns) > 300000000ull && atomic_load(&lens_switch_ns) == 0 &&
		    atomic_load(&lens_switch_open_ns) == 0) {
			atomic_store(&lens_switch_by_zoom, true);
			atomic_store(&lens_switch_ns, at);
			lens_trace_begin(at);
		}
	}
}

/* The zoom the wide first holds back (wide_first_on), sent once the HAL's frame shows 1.03x of the wide or wider
 * (FRAME_ZOOM, x1000; 0 not known) or WIDE_FIRST_MAX_NS after the 1x. The hub's, at each frame. */
static void
lens_wide_first_due(uint32_t frame_zoom)
{
	uint32_t pend = atomic_load(&wide_first_milli), last;
	uint64_t now, from;
	int e;

	if (pend == 0) {
		return;
	}
	now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), from = atomic_load(&wide_first_ns);
	if (!((frame_zoom != 0 && frame_zoom <= 1030u) || now - from >= WIDE_FIRST_MAX_NS) ||
	    !atomic_compare_exchange_strong(&wide_first_milli, &pend, 0)) {
		return;
	}
	last = atomic_load(&lens_zoom_milli);
	zoom_place_set(atomic_load(&wide_first_field_milli) / 1000.0, atomic_load(&wide_first_master_milli) / 1000.0,
	    pend / 1000.0);
	e = oneios_camera_control_transient(ONEIOS_CAMERA_ZOOM, ONEIOS_CAMERA_WIDE, pend, 1);
	zoom_send_note(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - now);
	if (e == 0) {
		lens_zoom_sent(last, pend);
	}
	oneios_camera_say("lens: the wide first: %.2fx of the wide asked %.0f ms after the 1x (%s; the frame's own zoom "
	    "%.2fx)%s", pend / 1000.0, (double)(now - from) / 1e6, frame_zoom != 0 && frame_zoom <= 1030u ? "the wide showed "
	    "it" : "not shown in time", frame_zoom / 1000.0, e != 0 ? ": the host refused it" : "");
}

static void
lens_zoom_send(const struct stream *s, double zoom, const char *why)
{
	/* camera-zoom1: while iOS's zoom is placed on this lens, its ZoomFactor and the group's zoom are not sent over it */
	if (s->camera->lens != LENS_NONE && atomic_load(&lens_placed) == (int)s->camera->lens &&
	    (strcmp(why, "ZoomFactor") == 0 || strcmp(why, "group") == 0)) {
		uint32_t n = atomic_fetch_add(&lens_placed_kept, 1) + 1;

		if (n == 1 || n % 100 == 0) {
			oneios_camera_say("lens: %s's %s %.2f not sent: iOS's zoom is placed (the HAL %.2fx of the wide; %u left out "
			    "so far, camera-zoom1)", s->camera->name, why, zoom, atomic_load(&lens_zoom_milli) / 1000.0, n);
		}
		return;
	}
	if (strcmp(why, "start") == 0 || strcmp(why, "master") == 0) {
		atomic_store(&lens_placed, LENS_NONE);
		atomic_store(&lens_placed_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
	}
	lens_zoom_send_placed(s, zoom, why, false);
}

/*
 * The S25 Ultra's 3x and 5x cameras under iOS's software zoom (2026-12-10). iOS 27 picks a master lens and zooms the
 * rest in software, telling the device nothing (zm18): 8x was a 2x crop of the telephoto stream (the HAL's 3x camera
 * at 4.3), and the 5x periscope was never used. iOS's zoom now comes from its stream selector (OneiOSCamera.c,
 * oneios_camera_follow_ios_zoom). When it passes the next camera of the phone (the 3x from the wide master at 3x, the
 * 5x from the telephoto master at 5x of the wide), the HAL gets the whole zoom (Samsung's own lens choice), and each
 * buffer gets that picture at 1/k of its size in its middle, k being iOS's crop of the master, with black around it:
 * iOS's software crop of the middle then shows the HAL's picture at the field of view iOS asked for, from the 3x or
 * 5x camera. The HAL's frames take a few frames to follow a new zoom, so a new placement starts ZOOM_PLACE_LAG frames
 * after it was sent. A lasting line, at most one a second: `lens: iOS zoom Z: <lens> crop C, the HAL H of the wide`.
 */
#define ZOOM_PLACE_LAG 4u

static pthread_mutex_t zoom_place_lock = PTHREAD_MUTEX_INITIALIZER;
/* the field of view of the HAL's picture, in the wide camera's (0: the HAL does not zoom), and the master's own */
static double zoom_place_now, zoom_place_next, zoom_master_now = 1, zoom_master_next = 1;
static double zoom_asked_next;          /* the ratio asked of the HAL for zoom_place_next (ocf_zoom_field) */
static uint64_t zoom_place_from, zoom_place_seen;

static void
zoom_place_set(double field, double master_of_wide, double asked)
{
	field = field < 0 ? 0 : field > 100 ? 100 : field;
	pthread_mutex_lock(&zoom_place_lock);
	zoom_asked_next = asked < 0.1 ? 0 : asked > 100 ? 100 : asked;       /* as the send clamps it */
	if (field != zoom_place_next || master_of_wide != zoom_master_next) {
		zoom_place_next = field;
		zoom_master_next = master_of_wide;
		zoom_place_from = zoom_place_seen + ZOOM_PLACE_LAG;
	}
	pthread_mutex_unlock(&zoom_place_lock);
}

/* The field of the HAL's picture in the frame SEQUENCE (0: none) and the master's own field then. */
static double
zoom_place_for(uint64_t sequence, double *master_of_wide)
{
	double field;

	pthread_mutex_lock(&zoom_place_lock);
	if (sequence + 1000 < zoom_place_seen) {
		/* the camera started again: its frames count from 0 */
		zoom_place_from = 0;
	}
	zoom_place_seen = sequence;
	if ((zoom_place_now != zoom_place_next || zoom_master_now != zoom_master_next) && sequence >= zoom_place_from) {
		zoom_place_now = zoom_place_next;
		zoom_master_now = zoom_master_next;
	}
	field = zoom_place_now;
	*master_of_wide = zoom_master_now;
	pthread_mutex_unlock(&zoom_place_lock);
	return field;
}

/*
 * Each frame's field from its own capture result (2026-12-12, camera-lens21; the host's 0915d752: the zoom ratio the
 * frame shows, ONEIOS_CAMERA_META_ZOOM, and its physical camera, ONEIOS_CAMERA_META_PHYSICAL). Until then the field was
 * a guess: the one asked, ZOOM_PLACE_LAG frames after the zoom was sent, kept within what the frame's camera was seen
 * to give. The HAL takes 6-8 frames, not 4, and with the Samsung style's ramp every frame of it is in between, so the
 * hold and its ease acted on a framing that was not the frame's. Now a frame that says its zoom is placed by it
 * (ocf_zoom_field); a frame whose result is borrowed (neither bit) takes the last such frame's, when that is at most
 * FRAME_ZOOM_NEAR frames old; else, and with a host from before or with oneios-camera-frame-zoom=0, the guess stands.
 * Either way the field is kept within what the frame's camera gives (lens_place), the camera now by its physical id.
 * With oneios-camera-lens-hold=1 only, as the rest of the look. Lines: once `lens: each frame's field from its own
 * capture result ...`, and `lens: the HAL's zoom ends at X (Y was asked) ...` when a limit is learned.
 */
#define FRAME_ZOOM_NEAR 4u

/*
 * camera-zoom4 (2026-12-13, all1's story 2: one frame 7.0% larger, the next 7.9% smaller, in the HAL's own zoom ramp
 * on the wide, where its results said 1.37, 1.40, 1.52, 1.56): while the HAL's zoom moves, each frame's own zoom is
 * checked against its picture (ocf_own_check: the frame's luma made small and matched against the frame before's at
 * their two zooms); a picture 2.5-15% off the zoom its result says is placed at the zoom it shows. Only while the
 * HAL's zoom moves (the said zoom not the one asked, or changed): a settled zoom makes no thumbnail. With the lens hold
 * (the S25 Ultra's row) and the frames' own zoom; boot argument oneios-camera-own-check=0: the results as they say.
 * Lines: once at the first frame checked; `lens: a frame's picture at xS of its own zoom Z (its result's; correlation
 * C): placed at Z' (N of M frames checked so far)` for the first 20 fixed frames, then every 50th.
 */
static bool
own_check_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-own-check=0");
		oneios_camera_say(on ? "lens: while the HAL's zoom moves, each frame's own zoom checked against its picture "
		                       "(matched small against the frame before's; 2.5-15%% off: placed at the zoom it shows; "
		                       "oneios-camera-own-check=0: as its result says)" :
		                       "lens: each frame placed at the zoom its result says (no check of its picture)");
	}
	return on > 0;
}

/* camera-zoom5: the check's thumbnail and match as jobs of the scaler's helpers (the hub takes jobs too, as with a
 * frame's bands); without them (oneios-camera-scale-helpers=0) dispatch_apply's, as the scaler then */
static ocf_apply_fn
own_check_apply(void)
{
	return oneios_camera_scale_pool_helpers() != 0 ? oneios_camera_scale_pool_apply : scale_dispatch_apply;
}

static bool
frame_zoom_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-frame-zoom=0");
		if (!on) {
			oneios_camera_say("oneios-camera-frame-zoom=0: the frames' own zoom and physical camera are not used (the field "
			    "asked, %u frames after it was sent)", ZOOM_PLACE_LAG);
		}
	}
	return on > 0;
}

/* The field of the frame SEQUENCE by its own zoom; false: not known, the guess stands. */
static bool
zoom_field_own(uint64_t sequence, const struct oneios_camera_frame *f, const uint8_t *picture, double *field)
{
	static struct ocf_own_check check = { .every = true };     /* camera-zoom6: a moving frame whose result says the
	                                                             * zoom of the one before checked too */
	static uint8_t thumb[OCF_THUMB_W * OCF_THUMB_H];
	static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
	static struct ocf_zoom_track track;
	static uint64_t seq = UINT64_MAX, own_seq = UINT64_MAX;
	static double made;
	static bool made_ok, made_limit, said;
	uint32_t shown = atomic_load(&frame_zoom_milli);
	double target, asked, lo, hi;
	bool ok;

	if (!frame_zoom_on()) {
		return false;
	}
	pthread_mutex_lock(&zoom_place_lock);
	target = zoom_place_next, asked = zoom_asked_next;
	pthread_mutex_unlock(&zoom_place_lock);
	pthread_mutex_lock(&lock);
	if (sequence != seq) {
		seq = sequence;
		if (shown != 0 && target > 0 && asked > 0) {
			lo = track.lo, hi = track.hi;
			made = ocf_zoom_field(&track, shown / 1000.0, asked, target, atomic_load(&frame_camera), &made_limit);
			if (f != NULL && picture != NULL && f->format == ONEIOS_CAMERA_NV12 && own_check_on()) {
				/* camera-zoom4: the picture checked against the zoom its result says, while the HAL's zoom moves */
				uint32_t camera = atomic_load(&frame_camera);
				double said = shown / 1000.0, fix;
				bool wanted = ocf_own_check_wanted(&check, said, asked, camera) && f->width >= OCF_THUMB_W * 2 &&
				    f->height >= OCF_THUMB_H * 2;

				if (wanted) {
					/* camera-zoom5: in bands on the scaler's helpers, and the match's scales too (the hub takes bands) */
					check.apply = own_check_apply();
					ocf_luma_thumb_apply(picture, f->stride, f->width, f->height, thumb, check.apply);
				}
				fix = ocf_own_check_frame(&check, wanted ? thumb : NULL, said, camera);
				if (fix != 1) {
					made *= fix;
					if (check.fixed_frames <= 20 || check.fixed_frames % 50 == 0) {
						oneios_camera_say("lens: a frame's picture at x%.3f of its own zoom %.3f (its result's; "
						    "correlation %.2f): placed at %.3f (%u of %u frames checked so far)", fix, said,
						    check.found.ncc, said * fix, check.fixed_frames, check.checked);
					}
				}
			}
			made_ok = true;
			own_seq = sequence;
			if (!said) {
				said = true;
				oneios_camera_say("lens: each frame's field from its own capture result (this one shows %.2fx of the wide, "
				    "physical camera %d; %.2fx was asked): the frames of the HAL's lag and ramp are placed as they are, not "
				    "as the zoom asked (oneios-camera-frame-zoom=0: the zoom asked, %u frames after it was sent)",
				    shown / 1000.0, (int)atomic_load(&frame_physical) - 1, asked, ZOOM_PLACE_LAG);
			}
			if ((track.lo != lo && track.lo > 0) || (track.hi != hi && track.hi > 0)) {
				/* the upper end keeps the frame's own field, the rest cropped (camera-lens28, zm144: the lens guard) */
				oneios_camera_say("lens: the HAL's zoom ends at %.2fx of the wide (%.2fx was asked, physical camera %d): %s",
				    shown / 1000.0, asked, (int)atomic_load(&frame_physical) - 1, shown / 1000.0 < asked ?
				    "its picture there keeps its own field, the rest cropped from it" :
				    "its picture there is taken for the field asked");
			}
		} else if (!(made_ok && own_seq != UINT64_MAX && sequence > own_seq && sequence - own_seq <= FRAME_ZOOM_NEAR &&
		    target > 0)) {
			made_ok = false;        /* no zoom of its own and none near: the guess */
		}
	}
	ok = made_ok;
	*field = made;
	pthread_mutex_unlock(&lock);
	return ok;
}

/*
 * Each lens's frames at its own field of view (2026-12-10, zm55). Every back lens of iOS is fed from the one HAL
 * picture, and every one of them was given it as its master was: with the wide the master at 1x, the telephoto's frames
 * (one in 15, for the stream selector and the preview registration) were the HAL's whole 1x picture while iOS took them
 * for a lens of 4.3 times the wide's focal length (PinholeCameraFocalLength, the 4.3x base zoom), and the ultra-wide's
 * the same picture as a lens of 0.56. The registration of the wide against the telephoto never converged:
 * "status.pass2SPGConverged" at BWAdaptiveCorrectionPreviewRegistration.m:1463 and :461 err -1, 51 times in zm55, about
 * 1.5 a second while the wide was the master. Now each lens shows the HAL's picture at its own field (ocf_lens_place):
 * the telephoto the middle 1/4.3 of the wide's picture, the ultra-wide that picture at 1/1.78 in its middle, and the
 * master as before (whole, or placed at iOS's crop). The HAL's picture changes some frames after a zoom is sent
 * (ZOOM_PLACE_LAG): the telephoto just made the master shows the middle of the wide's picture until the HAL's 4.3x
 * comes, at its own field, not the wide's. Line (at most one a second a lens): `lens: Back Telephoto Camera's frames:
 * the HAL's picture (1.00x of the wide) cropped 4.30`. Boot argument oneios-camera-lens-place=master: every lens's
 * frames as the master's (as zm55).
 */
static bool
lens_place_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-lens-place=master");
		if (!on) {
			oneios_camera_say("oneios-camera-lens-place=master: every lens's frames placed as the master's");
		}
	}
	return on > 0;
}

/*
 * A picture a little wider than the lens cropped to the lens's field (2026-12-12, camera-lens58, zm176; README
 * "zm176"): ocf_lens_place takes a picture within OCF_LENS_PLACE_SLACK (10%) of the lens's field for the lens's own,
 * whole, for the HAL's ultra-wide at 0.60x against the iPhone's 0.563x (no black). For a wider picture that is a crop
 * not made: the HAL's ultra-wide zooms itself 0.60 -> 0.65 -> 0.78 -> 0.93 before its cut to the wide, and the 0.93x
 * frame was shown whole as the wide's 1.00x, 7% wider than the frames around it. With the lens hold (the S25 Ultra's
 * row); boot argument oneios-camera-exact-crop=0: whole within the slack (camera-lens57). Line, once.
 */
static bool
exact_crop_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-exact-crop=0");
		oneios_camera_say(on ? "lens: a picture wider than its lens by under 10%% cropped to the lens's field (the HAL's "
		                       "ultra-wide at 0.93x for the wide: oneios-camera-exact-crop=0: shown whole)" :
		                       "lens: a picture within 10%% of its lens's field shown whole");
	}
	return on > 0;
}

/* Called with s->lock held: k of the frame SEQUENCE for the stream s (ocf_lens_place: > 1 placed, < 1 cropped). */
static double
lens_place(struct stream *s, const struct oneios_camera_frame *f, const uint8_t *picture)
{
	uint64_t sequence = f->sequence;
	double master_of_wide, field = zoom_place_for(sequence, &master_of_wide), own, k;
	uint64_t now;

	if (field > 0 && lens_hold_on()) {
		/* the frame's own zoom when its result says it, else the guess; and not wider than the camera that made this
		 * frame gives (ocf_sensor_field): the HAL may say the new zoom before its camera changes */
		static pthread_mutex_t sensors_lock = PTHREAD_MUTEX_INITIALIZER;
		static struct ocf_sensors sensors;
		static uint64_t sensors_seq = UINT64_MAX;
		uint32_t camera = atomic_load(&frame_camera);
		if (zoom_field_own(sequence, f, picture, &own)) {
			field = own;
		}
		pthread_mutex_lock(&sensors_lock);
		if (sequence != sensors_seq) {
			sensors_seq = sequence;
			ocf_sensor_seen(&sensors, camera, field);
		}
		field = ocf_sensor_field(&sensors, camera, field);
		pthread_mutex_unlock(&sensors_lock);
	}
	if (lens_place_on()) {
		k = ocf_lens_place(field, lens_of_wide(s->camera->lens));
		/* camera-lens58: a picture wider than the lens by less than the slack cropped to the lens's field, not shown
		 * whole (zm176: the HAL's ultra-wide at 0.93x, its last frame before the cut to the wide, shown 7% wider than
		 * the wide's 1.00x: one frame -6.4%, then the cut, matched at x1.065-1.073, its dissolve a double picture) */
		if (lens_hold_on() && exact_crop_on()) {
			k = ocf_lens_place_exact(field, lens_of_wide(s->camera->lens));
		}
	} else {
		k = ocf_lens_place(field, master_of_wide);
		k = k < 1 ? 1 : k;
	}
	if (fabs(k - s->said_place) > 0.01 * k) {
		now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		if (now - s->said_place_ns >= 1000000000ull) {
			s->said_place_ns = now;
			s->said_place = k;
			/* no zoom sent yet (the stream's first frames, before its first zoom: zm144-zm145's "0.00x"): whole */
			if (!(field > 0)) {
				oneios_camera_say("lens: %s's frames: the HAL's picture whole (no zoom sent to the HAL yet, its field not "
				    "known)", s->camera->name);
			} else {
				oneios_camera_say("lens: %s's frames: the HAL's picture (%.2fx of the wide) %s %.2f", s->camera->name,
				    field, k > 1 ? "placed at 1 /" : k < 1 ? "cropped" : "whole,", k < 1 ? 1 / k : k);
			}
		}
	}
	return k;
}

/*
 * The look of a lens switch (2026-12-11, zm120 and zm121; README "The look of a lens switch"; oneios_camera_formats.h
 * ocf_hold_step, ocf_blend_step). Boot argument oneios-camera-lens-hold=1 turns it on (the S25 Ultra's row has it),
 * oneios-camera-lens-hold=0 beside it off again; oneios-camera-lens-blend=0 leaves the brightness and colour as they
 * come.
 */
static bool
lens_hold_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = oneios_camera_boot_arg("oneios-camera-lens-hold=1") && !oneios_camera_boot_arg("oneios-camera-lens-hold=0");
		if (on) {
			oneios_camera_say("lens: oneios-camera-lens-hold=1: a wider lens's frames hold the last picture at what iOS shows "
			    "until the HAL's wider camera gives its first, then ease to it over %u ms; each frame's field from the "
			    "camera that made it (its focal length)", (unsigned)(OCF_HOLD_ANIM_NS / 1000000ull));
		}
	}
	return on > 0;
}

static bool
lens_blend_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-lens-blend=0");
	}
	return on > 0;
}

/* camera-lens43: the blend matches the luma's spread too (a gain and an offset, over OCF_BLEND_SPREAD_NS); with the
 * lens hold (the S25 Ultra's row); oneios-camera-lens-spread=0: the mean's ratio over OCF_BLEND_NS (camera-lens20) */
static bool
lens_spread_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_blend_on() && !oneios_camera_boot_arg("oneios-camera-lens-spread=0");
		oneios_camera_say(on ? "lens: a new camera's first frames matched to the last picture's mean, spread and "
		                       "colour, eased out over %u ms (oneios-camera-lens-spread=0: the mean alone)" :
		                       "lens: a new camera's first frames matched to the last picture's mean (%u ms)",
		    (unsigned)((on ? OCF_BLEND_SPREAD_NS : OCF_BLEND_NS) / 1000000ull));
	}
	return on > 0;
}

/*
 * The cut's alignment (2026-12-12, camera-lens37; README "zm153"): at a cut from one of the HAL's cameras to another
 * (the wide's to the telephoto's) the subject steps a few percent (the lenses side by side: parallax; the HAL gives no
 * extrinsics). As Samsung's camera does, the new camera's picture is shifted to match the last frame of the one before
 * (ocf_thumb_match on the preview's luma as shown, made 96x72) and the shift eased to nothing over OCF_ALIGN_NS. The
 * shift is taken into the frame's spare field, else the window made at most OCF_ALIGN_ZOOM_MAX smaller: never black.
 * A poor match (a flat picture, at the search's edge, not clearly better than none): no shift. With the lens hold
 * (the S25 Ultra's row); boot argument oneios-camera-cut-align=0: none (camera-lens36). Line at each cut.
 * camera-lens39 (zm156: 8 cuts between the ultra-wide and the wide, none matched, "difference" 0.46-1.32): the
 * thumbnails were of two fields (the wide's whole picture held small, 1.00x, against the ultra-wide's cropped to
 * 0.56-0.88x: each frame's field now given, the picture's own zoom over the part of it shown), a 2x2 point of each
 * 19x19 cell (now the cell's mean) and compared by a difference no two cameras' pictures reach at night (now their
 * correlation; README "zm156"). Line: `lens: the cut from the HAL's camera A to B: shifted to match (X% of the width,
 * Y% of the height; correlation C, unshifted U, the new picture's zoom xR the old's)` or `no match (WHY), not
 * shifted (...)`.
 */
static _Atomic int64_t cut_align_dx_u, cut_align_dy_u;   /* the cut's shift, millionths of the picture */
static _Atomic uint64_t cut_align_from_ns;
/* camera-lens43: the scale found at the last match (eased out with the shift) and at the last cut (1: none; the
 * dissolve's), millionths; the blend's tone of the last frame (lens_tone), for the cut's line */
static _Atomic int64_t cut_align_scale_u = 1000000, cut_found_scale_u = 1000000;
static _Atomic uint32_t cut_tone_gain_q12 = 4096;
static _Atomic int32_t cut_tone_dy, cut_tone_dcb, cut_tone_dcr;

static bool
cut_align_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-cut-align=0");
		oneios_camera_say(on ? "lens: at a cut between the HAL's cameras the new one's picture shifted to match the last "
		                       "frame before it, eased out over 300 ms (oneios-camera-cut-align=0: none)" :
		                       "lens: no alignment at a cut between the HAL's cameras");
	}
	return on > 0;
}

/* camera-lens43: the cut's match searches the new picture's scale too (0.8-1.2), eased out with the shift; with the
 * alignment; oneios-camera-cut-scale=0: the shift alone (camera-lens39) */
static bool
cut_scale_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = cut_align_on() && !oneios_camera_boot_arg("oneios-camera-cut-scale=0");
		if (on) {
			oneios_camera_say("lens: the cut's match finds the new picture's scale too (0.8-1.2), shown at the old's "
			    "and eased out with the shift (oneios-camera-cut-scale=0: the shift alone)");
		}
	}
	return on > 0;
}

/* camera-lens43: the cut's cross-dissolve; with the lens hold (the S25 Ultra's row); oneios-camera-cut-dissolve=0:
 * none */
static bool
cut_dissolve_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-cut-dissolve=0");
		if (on) {
			oneios_camera_say("lens: at a cut between the HAL's cameras the last frame before it dissolved over "
			    "the new one's, %.0f%% of it eased to none over %u ms (8-bit previews and video's 10-bit x420; "
			    "oneios-camera-cut-dissolve=0: none)",
			    OCF_DISSOLVE_ALPHA * 100, (unsigned)(OCF_DISSOLVE_NS / 1000000ull));
		}
	}
	return on > 0;
}

static bool
cut_align_master(const struct stream *s)
{
	CMBaseObjRef master = atomic_load(&lens_master);

	return master != NULL && stream_of(master) == s;
}

/* the cut's shift now, eased from its whole at the cut to nothing over OCF_ALIGN_NS (camera-lens44 held it through the
 * dissolve; since camera-lens45 the kept frame follows the windows, ocf_dissolve_place) */
static void
cut_align_now(double *dx, double *dy, double *scale)
{
	uint64_t from = atomic_load(&cut_align_from_ns), now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	double left, s = (double)atomic_load(&cut_align_scale_u) / 1e6;

	*dx = 0, *dy = 0, *scale = 1;
	if (from == 0 || now < from || now - from >= OCF_ALIGN_NS) {
		return;
	}
	left = (double)(now - from) / (double)OCF_ALIGN_NS;
	left = 1 - left * left * (3 - 2 * left);     /* smoothstep, as the hold's ease */
	*dx = left * (double)atomic_load(&cut_align_dx_u) / 1e6;
	*dy = left * (double)atomic_load(&cut_align_dy_u) / 1e6;
	*scale = s > 0.5 && s < 2 ? exp(left * log(s)) : 1;    /* camera-lens43: the scale eased out with the shift */
}

/*
 * camera-zoom6 (2026-12-13, blob0: all three stories +7.3-8.5% then -8.1-9.0% at the HAL's cut from the wide to its 3x
 * camera, 8.98-9.16 s into each; trap2's (camera-zoom3) first story the same, +7.7/-8.1, its second +2.6/-3.0; all1's
 * story 2 at 8967/9018 ms the same cut, taken for zoom4's ramp): the screen recording's frames put it on the new
 * camera's second frame, after the cut's own match had placed its first at the old one's framing (scale x0.98-1.01).
 * The own check (zoom4) starts over at a camera change, and a frame whose result says the zoom of the one before is
 * not checked at all, so nothing looked at that frame. Now the master's first OCF_CUT_FOLLOW_FRAMES frames after a cut
 * are each matched, as shown, against the one before at their two fields (ocf_own_check with EVERY set): a picture
 * 2.5-15% off the field it was placed for (correlation >= 0.85) is made again at the scale it shows, that frame only.
 * The thumbnail is the one every master frame makes for the cut's match (no second one); the match runs as jobs of
 * the scaler's helpers (camera-zoom5). With the cut's alignment; boot argument oneios-camera-cut-follow=0: as before.
 * Lines: once; `lens: after the cut, a frame's picture at xS of the field placed F (its Nth after the cut;
 * correlation C): made again at it (K of M frames checked after cuts)` for the first 20, then every 50th.
 */
static bool
cut_follow_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = cut_align_on() && !oneios_camera_boot_arg("oneios-camera-cut-follow=0");
		oneios_camera_say(on ? "lens: the %u frames after a cut between the HAL's cameras each checked against the one "
		                       "before as shown (2.5-15%% off its field: made again at the scale it shows; "
		                       "oneios-camera-cut-follow=0: as placed)" :
		                       "lens: the frames after a cut as placed (%u not checked)", OCF_CUT_FOLLOW_FRAMES);
	}
	return on > 0;
}

/* the master's preview frame as shown (Y, its luma plane, WIDTH x HEIGHT, UNIT bytes a sample: 2 for video's 10-bit
 * x420, camera-lens55): kept small; at a cut, its shift found (true: this frame to be made again with it, AGAIN 1);
 * camera-zoom6: a frame after the cut at a scale other than its field's (true, AGAIN the scale it shows). The hub's
 * thread only. */
static bool
cut_align_frame(const uint8_t *y, size_t stride, unsigned unit, uint32_t width, uint32_t height, double zoom,
    double *again)
{
	static uint8_t last[OCF_THUMB_W * OCF_THUMB_H], now[OCF_THUMB_W * OCF_THUMB_H];
	static struct ocf_own_check follow = { .every = true };
	static uint32_t last_physical, follow_left, follow_n;
	static double last_zoom;
	static bool have;
	uint32_t physical = atomic_load(&frame_physical);
	bool found = false;

	*again = 1;

	if (width < OCF_THUMB_W * 2 || height < OCF_THUMB_H * 2) {
		return false;
	}
	/* camera-zoom5: in bands on the scaler's helpers (each master preview frame's), the match's scales too */
	if (unit == 2) {
		ocf_luma_thumb16_apply(y, stride, width, height, now, own_check_apply());
	} else {
		ocf_luma_thumb_apply(y, stride, width, height, now, own_check_apply());
	}
	if (have && physical != 0 && last_physical != 0 && physical != last_physical) {
		/* ZOOM: this frame's field as placed (the wide's 1x: 1); the new picture's over the old's */
		double fields = zoom > 0 && last_zoom > 0 ? zoom / last_zoom : 0;
		struct ocf_thumb_found m;

		found = ocf_thumb_match_scaled_apply(last, now, fields, cut_scale_on(), &m, own_check_apply());
		if (found) {
			atomic_store(&cut_align_dx_u, (int64_t)(m.dx * 1e6));
			atomic_store(&cut_align_dy_u, (int64_t)(m.dy * 1e6));
			atomic_store(&cut_align_scale_u, (int64_t)(m.scale * 1e6));
			atomic_store(&cut_align_from_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
		}
		atomic_store(&cut_found_scale_u, found ? (int64_t)(m.scale * 1e6) : 1000000);
		oneios_camera_say("lens: the cut from the HAL's camera %u to %u: %s%s%s (%.1f%% of the width, %.1f%% of the "
		    "height, its scale x%.3f; correlation %.2f, unshifted %.2f, the new picture's zoom x%.3f the old's; the "
		    "tone: gain %.3f, offset %d, Cb %d, Cr %d)", last_physical - 1, physical - 1,
		    found ? "matched" : "no match (", found ? "" : m.why, found ? "" : "), not moved", m.dx * 100,
		    m.dy * 100, m.scale, m.ncc, m.unshifted, fields, atomic_load(&cut_tone_gain_q12) / 4096.0,
		    (int)atomic_load(&cut_tone_dy), (int)atomic_load(&cut_tone_dcb), (int)atomic_load(&cut_tone_dcr));
		/* camera-zoom6: this frame (as made, before the cut's shift; at the field the match found) the reference of the
		 * ones after it */
		follow_left = 0;
		if (cut_follow_on() && zoom > 0) {
			follow.apply = own_check_apply();
			(void)ocf_own_check_frame(&follow, NULL, zoom, physical);
			(void)ocf_own_check_frame(&follow, now, zoom, physical);
			follow.last_zoom = found ? zoom * m.scale : zoom;   /* its field as its picture showed it against the old */
			follow_left = OCF_CUT_FOLLOW_FRAMES;
			follow_n = 0;
		}
	} else if (follow_left > 0) {
		double fix = 1;

		follow_left--;
		follow_n++;
		if (have && physical != 0 && physical == last_physical && zoom > 0) {
			follow.apply = own_check_apply();
			fix = ocf_own_check_frame(&follow, now, zoom, physical);
		} else {
			follow_left = 0;
		}
		if (fix != 1) {
			*again = fix;
			found = true;
			if (follow.fixed_frames <= 20 || follow.fixed_frames % 50 == 0) {
				oneios_camera_say("lens: after the cut, a frame's picture at x%.3f of the field placed %.3f (its %u%s "
				    "after the cut; correlation %.2f): made again at it (%u of %u frames checked after cuts)", fix, zoom,
				    follow_n + 1, follow_n == 1 ? "nd" : follow_n == 2 ? "rd" : "th", follow.found.ncc,
				    follow.fixed_frames, follow.checked);
			}
		}
	}
	memcpy(last, now, sizeof(last));
	last_physical = physical;
	last_zoom = zoom;
	have = true;
	return found;
}

/*
 * The cut's cross-dissolve (2026-12-12, camera-lens43; README "zm158"): the owner saw "a bit of a sudden jump" at the
 * cut between two physical lenses (zm158's 0.5x -> 1x: in one frame the picture's brightness, colour, scale and
 * sharpness). As Samsung's and the iPhone's cameras do, the last frame of the camera before the cut (the buffer as
 * made, kept while a zoom or a lens change is under way: CUT_KEEP_NS) is laid over the new camera's first frames,
 * OCF_DISSOLVE_ALPHA of it eased to none over OCF_DISSOLVE_NS (ocf_dissolve_alpha), laid each frame where the new
 * frame shows what the first new frame showed there (camera-lens45: through the two frames' windows,
 * ocf_dissolve_place; camera-lens43 brought it to the new buffer's field times the match's scale, camera-lens44 to the
 * field over the first new frame's, about the middle), its picture only, feathered (camera-lens44); a frame of a fast
 * zoom counts its time twice (OCF_DISSOLVE_FAST, camera-lens45): one scale of the kept frame and one pass of the
 * buffer a frame, for six frames a cut. The master's 8-bit preview (420f, 420v; camera-lens55: and video's 10-bit x420, its high bytes kept), before it is turned; the hub's thread
 * only. Its buffers (twice the preview's NV12, 7 MB) made and touched on a thread of their own at the first frame
 * (some 1800 page faults: not on the hub, not at a cut). Line at each: `lens: the cut's dissolve: N frames over T ms
 * from A% of the camera before's last frame (its nominal field xR the first new frame's; laid through the windows, F
 * frames of a fast zoom counted twice), U us a frame`.
 */
#define CUT_KEEP_NS 2000000000ull
static struct {
	uint8_t *keep, *made;       /* the last frame before the cut (NV12, packed); it at this frame's field */
	uint32_t width, height, physical, frames;
	uint32_t rect[4];           /* the kept frame's picture in it (x, y, w, h: the black placed around it not laid) */
	double zoom, scale, first_r, first_zoom;
	double win0[4], pic0[4];    /* the first new frame's window in the HAL's frame and picture in the buffer */
	double last_a;              /* the kept frame's scale on the frame before (camera-lens45) */
	uint64_t last_ns;
	unsigned fast;              /* frames of a fast zoom (OCF_DISSOLVE_FAST) */
	bool valid;
	unsigned first_alpha;
	uint64_t from_ns, spent_ns;
} cut_dz;

/* the dissolve's buffers, made and touched on a thread of their own (cut_dissolve_make): BYTES, then the buffer */
static void *_Atomic cut_dz_given;
static size_t cut_dz_asked;

static void *
cut_dissolve_make(void *arg)
{
	size_t bytes = (size_t)(uintptr_t)arg;
	size_t *p = malloc(sizeof(size_t) * 2 + bytes);

	if (p != NULL) {
		p[0] = bytes;
		memset(p + 2, 0, bytes);
	}
	atomic_store(&cut_dz_given, p);
	return NULL;
}

/* the buffers for a frame of BYTES (both together) on this frame, else asked for: true when there */
static bool
cut_dissolve_buffers(size_t bytes, uint32_t width, uint32_t height)
{
	size_t *given;

	if (cut_dz.keep != NULL && cut_dz.width == width && cut_dz.height == height) {
		return true;
	}
	if (cut_dz_asked != 0) {
		given = atomic_exchange(&cut_dz_given, NULL);
		if (given == NULL) {
			return false;
		}
		cut_dz_asked = 0;
		if (given[0] == bytes) {
			free(cut_dz.keep != NULL ? (size_t *)(void *)cut_dz.keep - 2 : NULL);
			cut_dz.keep = (uint8_t *)(given + 2), cut_dz.made = cut_dz.keep + bytes / 2;
			cut_dz.width = width, cut_dz.height = height, cut_dz.valid = false, cut_dz.from_ns = 0;
			return true;
		}
		free(given);
	}
	{
		pthread_t th;
		pthread_attr_t attr;

		pthread_attr_init(&attr);
		pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
		if (pthread_create(&th, &attr, cut_dissolve_make, (void *)(uintptr_t)bytes) == 0) {
			cut_dz_asked = bytes;
		}
		pthread_attr_destroy(&attr);
	}
	return false;
}

static uint32_t
cut_even(double v)
{
	long n = lround(v);

	return n < 2 ? 2 : (uint32_t)(n & ~1L);
}

/* the kept frame laid over this one ALPHA / 256 (camera-lens45): its window SRC (the kept frame's pixels) made DST of
 * the buffer (ocf_dissolve_place: what the new frame shows there), eased in from DST's sides inside the buffer over 3%
 * of the width (ocf_dissolve_feather); false: the scale too far (past 0.5-2) or the scaler's error */
static bool
cut_dissolve_lay(uint8_t *y, size_t ys, uint8_t *cbcr, size_t cs, unsigned unit, const uint32_t dst[4],
    const double src[4], unsigned alpha)
{
	uint32_t w = cut_dz.width, h = cut_dz.height, feather, sides = 0;
	const uint8_t *from = cut_dz.keep;
	double r = dst[2] / src[2];

	if (!(r > 0.5 && r < 2)) {
		return false;
	}
	if (fabs(src[0] - dst[0]) > 0.5 || fabs(src[1] - dst[1]) > 0.5 || fabs(src[2] - dst[2]) > 1 ||
	    fabs(src[3] - dst[3]) > 1) {
		/* the kept frame's window, the HAL's even pixels within it, made DST in the made buffer at its place */
		struct oneios_camera_frame kf = { .width = w, .height = h, .stride = w };
		uint32_t x0 = (uint32_t)fmax(fmin(lround(src[0]), w - 2), 0) & ~1u;
		uint32_t y0 = (uint32_t)fmax(fmin(lround(src[1]), h - 2), 0) & ~1u;
		struct oneios_camera_window win = { x0, y0, 0, 0 };

		win.w = cut_even(fmin(src[2], w - x0)), win.h = cut_even(fmin(src[3], h - y0));
		win.w = win.w > w - x0 ? (w - x0) & ~1u : win.w, win.h = win.h > h - y0 ? (h - y0) & ~1u : win.h;
		if (oneios_camera_scale_nv12_window(&kf, cut_dz.keep, cut_dz.made + (size_t)dst[1] * w + dst[0], w,
		        cut_dz.made + (size_t)w * h + (size_t)dst[1] / 2 * w + dst[0], w, dst[2], dst[3], false, &win) != 0) {
			return false;
		}
		from = cut_dz.made;
	}
	/* its sides inside the buffer eased (at the buffer's own edge iOS's crop shows none) */
	sides |= dst[0] >= 2 ? OCF_SIDE_LEFT : 0, sides |= dst[0] + dst[2] + 2 <= w ? OCF_SIDE_RIGHT : 0;
	sides |= dst[1] >= 2 ? OCF_SIDE_TOP : 0, sides |= dst[1] + dst[3] + 2 <= h ? OCF_SIDE_BOTTOM : 0;
	feather = (uint32_t)(w * 0.03) & ~1u;
	feather = feather < 8 ? 8 : feather;
	if (unit == 2) {
		/* camera-lens55: video's 10-bit preview, the kept frame's 8 bits laid over its 16-bit samples */
		ocf_dissolve_feather16(y + (size_t)dst[1] * ys + (size_t)dst[0] * 2, ys, from + (size_t)dst[1] * w + dst[0], w,
		    dst[2], dst[3], 1, feather, sides, alpha);
		ocf_dissolve_feather16(cbcr + (size_t)dst[1] / 2 * cs + (size_t)dst[0] * 2, cs,
		    from + (size_t)w * h + (size_t)dst[1] / 2 * w + dst[0], w, dst[2] / 2, dst[3] / 2, 2, feather / 2, sides,
		    alpha);
		return true;
	}
	ocf_dissolve_feather(y + (size_t)dst[1] * ys + dst[0], ys, from + (size_t)dst[1] * w + dst[0], w, dst[2], dst[3], 1,
	    feather, sides, alpha);
	ocf_dissolve_feather(cbcr + (size_t)dst[1] / 2 * cs + dst[0], cs,
	    from + (size_t)w * h + (size_t)dst[1] / 2 * w + dst[0], w, dst[2] / 2, dst[3] / 2, 2, feather / 2, sides, alpha);
	return true;
}

static void
cut_dissolve_frame(uint8_t *y, size_t ys, uint8_t *cbcr, size_t cs, unsigned unit, uint32_t width, uint32_t height,
    const uint32_t rect[4], const double win[4], double zoom)
{
	uint32_t physical = atomic_load(&frame_physical);
	uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), zoomed = atomic_load(&ios_zoom_ns);
	uint64_t switched = atomic_load(&lens_switch_ns);
	size_t bytes = (size_t)width * height * 3 / 2;
	const double pic[4] = { rect[0], rect[1], rect[2], rect[3] };

	if (width < 16 || height < 16 || (width & 1) != 0 || (height & 1) != 0 || !(zoom > 0)) {
		cut_dz.valid = false, cut_dz.from_ns = 0;
		return;
	}
	if (!cut_dissolve_buffers(bytes * 2, width, height)) {
		cut_dz.valid = false, cut_dz.from_ns = 0;
		return;
	}
	if (cut_dz.from_ns == 0 && cut_dz.valid && physical != 0 && cut_dz.physical != 0 && physical != cut_dz.physical) {
		int64_t s = atomic_load(&cut_found_scale_u);

		cut_dz.from_ns = now, cut_dz.frames = 0, cut_dz.spent_ns = 0, cut_dz.fast = 0;
		cut_dz.scale = s > 0 ? (double)s / 1e6 : 1;
		cut_dz.first_zoom = zoom, cut_dz.last_a = 1, cut_dz.last_ns = now;
		memcpy(cut_dz.win0, win, sizeof(cut_dz.win0));
		memcpy(cut_dz.pic0, pic, sizeof(cut_dz.pic0));
	}
	if (physical != 0) {
		cut_dz.physical = physical;
	}
	if (cut_dz.from_ns != 0) {
		/* camera-lens45: laid where the new frame shows what the first new frame showed there (ocf_dissolve_place,
		 * through both frames' windows; zm162's doubled edges where camera-lens44's field about the middle did not
		 * follow the window's shift and its bounds), and over a fast zoom (OCF_DISSOLVE_FAST a frame) its time counted
		 * twice */
		uint32_t dst[4];
		double src[4], a;
		bool placed = ocf_dissolve_place(cut_dz.win0, cut_dz.pic0, win, pic, cut_dz.rect, width, height, dst, src);
		unsigned alpha;

		a = placed ? dst[2] / src[2] : cut_dz.last_a;
		if (cut_dz.frames != 0 && (a > cut_dz.last_a * OCF_DISSOLVE_FAST || a * OCF_DISSOLVE_FAST < cut_dz.last_a)) {
			uint64_t dt = now - cut_dz.last_ns;

			cut_dz.from_ns -= dt < cut_dz.from_ns ? dt : 0;
			cut_dz.fast++;
		}
		cut_dz.last_a = a, cut_dz.last_ns = now;
		alpha = ocf_dissolve_alpha(now - cut_dz.from_ns);
		if (alpha > 0 && (!placed || cut_dissolve_lay(y, ys, cbcr, cs, unit, dst, src, alpha))) {
			if (cut_dz.frames == 0) {
				cut_dz.first_alpha = alpha, cut_dz.first_r = zoom * cut_dz.scale / cut_dz.zoom;
			}
			cut_dz.frames++;
			cut_dz.spent_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - now;
			return;     /* the kept frame stays the camera before's while it is laid over */
		}
		oneios_camera_say("lens: the cut's dissolve: %u frames over %llu ms from %.0f%% of the camera before's last "
		    "frame (its nominal field x%.3f the first new frame's; laid through the windows, %u frames of a fast zoom "
		    "counted twice), %llu us a frame", cut_dz.frames,
		    (unsigned long long)((now - cut_dz.from_ns) / 1000000ull), cut_dz.first_alpha * 100.0 / 256, cut_dz.first_r,
		    cut_dz.fast, (unsigned long long)(cut_dz.frames != 0 ? cut_dz.spent_ns / cut_dz.frames / 1000ull : 0));
		cut_dz.from_ns = 0;
	}
	/* kept only while a zoom or a lens change is under way (each cut follows one): the other frames copy nothing */
	if (!((zoomed != 0 && now - zoomed < CUT_KEEP_NS) || (switched != 0 && now - switched < CUT_KEEP_NS))) {
		cut_dz.valid = false;
		return;
	}
	for (uint32_t r = 0; r < height; r++) {
		if (unit == 2) {
			ocf_high_bytes(cut_dz.keep + (size_t)r * width, y + (size_t)r * ys, width);
		} else {
			memcpy(cut_dz.keep + (size_t)r * width, y + (size_t)r * ys, width);
		}
	}
	for (uint32_t r = 0; r < height / 2; r++) {
		if (unit == 2) {
			ocf_high_bytes(cut_dz.keep + (size_t)width * height + (size_t)r * width, cbcr + (size_t)r * cs, width);
		} else {
			memcpy(cut_dz.keep + (size_t)width * height + (size_t)r * width, cbcr + (size_t)r * cs, width);
		}
	}
	cut_dz.zoom = zoom, cut_dz.valid = true;
	memcpy(cut_dz.rect, rect, sizeof(cut_dz.rect));
}


/*
 * The frames' times at the sensor's pace (2026-12-12, camera-lens56, zm174; oneios_camera_formats.h
 * ocf_sensor_pts_lag, README "zm174"): the time a frame is given to iOS with (its PTS) was when the guest's driver read
 * it, 24-46 ms apart for a sensor's steady 33.3 ms; iOS's zoom model advances by the PTS, so the movie's 0.5x -> 1x ramp
 * stepped +3.7% then +12.5% a frame, and the movie's frames were as uneven. The read's time made earlier by the read's
 * delay past its least (the sensor's own time kept apart: the hub's frame_sensor_ns). Where the lens hold is on (the
 * S25 Ultra's row); boot argument oneios-camera-sensor-pts=0: the read's time (camera-lens55). Lines: once which, and
 * with the hub's 10 s lines `hub: the frames' times at the sensor's pace: the largest lag L ms, N new starts`.
 */
static struct ocf_sensor_pts sensor_pts;

static bool
sensor_pts_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-sensor-pts=0");
		oneios_camera_say(on ? "lens: the frames' times given to iOS at the sensor's pace (a frame read late not a "
		                       "late time: iOS's zoom ramp steps by them; oneios-camera-sensor-pts=0: when read)" :
		                       "lens: the frames' times given to iOS are when they were read");
	}
	return on > 0;
}

/* HEADER's time (mach units, when read) made earlier by the read's lag past its least. The hub's thread only. */
static void
sensor_pts_pace(struct oneios_camera_frame *header)
{
	static mach_timebase_info_data_t tb;
	uint64_t sensor = (uint64_t)header->host_time_hi << 32 | header->host_time_lo, lag, arrival, units;

	if (sensor == 0 || header->time == 0 || !sensor_pts_on()) {
		return;
	}
	if (tb.denom == 0) {
		(void)mach_timebase_info(&tb);
	}
	if (tb.numer == 0 || tb.denom == 0) {
		return;
	}
	arrival = (uint64_t)((__int128)header->time * tb.numer / tb.denom);
	lag = ocf_sensor_pts_lag(&sensor_pts, sensor, arrival);
	units = (uint64_t)((__int128)lag * tb.denom / tb.numer);
	header->time = units < header->time ? header->time - units : header->time;
}

/*
 * What a lens switch showed, frame by frame (2026-12-12, camera-lens20; a lasting line): the master's frames from the
 * master's change on, each with how many times tighter than asked its picture is (the hold's M: 1 is the framing iOS
 * asked), iOS's crop, the focal length of the camera that made it and the mean luma shown (the picture's, times the
 * blend's gain). A jump the user sees is a step of what is shown or of the luma between two frames; the line gives
 * the largest of each and the frames where something changed. What is shown: the scene's size on the screen in the
 * wide camera's, M x the lens's field x iOS's crop (camera-lens21; until then the step was M's own, which jumps where
 * the master changes while the screen does not: zm130's video switch from the telephoto to the ultra-wide said
 * `9.90 times` for a picture shown 8.2, 9.3, 9.3, 9.3, 9.8, 7.8, 5.0 times the wide's). Line, with the switch's
 * others: `hub (camera N): lens switch to X, its picture: at most M times tighter than asked, the largest step of
 * what is shown between two frames S times, of the mean luma L; T ms M (Wx, crop Z, cam P F mm, own Rx, Y y); ...`: W
 * what is shown, P the frame's physical camera and R the zoom its own result says it shows (`cam ?` and `own ?x`: its
 * result gave none), `K said their own zoom` at the end. Kept for the first LENS_TRACE_MAX frames of a switch.
 * camera-lens22 (zm134): the first step is the one from the last frame shown before the switch (zm134's 1x -> 4.3x
 * showed 4.3x from the switch's first frame: a 4.3 times step the line did not count), `M0-M1 times the framing
 * asked` the narrowest and widest M (below 1: a zoom in shows more than iOS asks until the ease gets there), and
 * `eased at most 9% a frame: F frames forced past it by the HAL's picture (the largest X times)` what the ease did
 * (`the ease off` with oneios-camera-lens-ease=0). camera-lens23 (zm136): the frames follow in lines of their own,
 * LENS_TRACE_LINE to a line (`hub (camera N): lens switch to X, its frames K/L: ...`), a forced one marked `forced`:
 * in one line the list was cut at oneios_camera_say's 512 bytes, after the third frame. A zoom past a lens edge that
 * keeps the master (4.3x -> 9x) opens the window too, named `X, the HAL's camera at Zx`.
 * camera-lens24 (zm140's screen recording showed four jumps the line had called 1.09-1.10): what the screen shows is
 * each frame's buffer (the picture's field over its place) under iOS's own crop of that frame, looked up when the line
 * is said (ios_zoom_for: `crop Z` iOS's, `crop Z?` the one it was placed for), the first step from the last master
 * frame before the switch measured the same way; a frame whose picture does not fill the screen is said with `black: P%`
 * (its share of the width) and counted in the head line (`BLACK around the picture in N frames ...`).
 * camera-lens25 (zm141: black in 2 frames, their crop guessed ahead too high): how each frame's crop was known when it
 * was placed, in a line of its own (`its crops when placed: S said, D from iOS's delay, P predicted, G guessed`), and a
 * frame placed for a crop that is not iOS's by more than 2% says the one it was placed for (`crop Z, placed for P`).
 * camera-lens51 (zm170's video 2x -> 8x: the line said 1 of 31 frames, all "as asked", while the movie stepped +49%,
 * +119%, -64%): where the lens hold is on every frame is said (lens_trace_all; boot argument
 * oneios-camera-trace-all=0: the changed ones), each with `@S` the sensor's own time of its picture in ms (the host's
 * capture timestamp, the clock family of `phone screen-record`'s present times give or take the suspended time), so a
 * switch lines up with a screen recording frame by frame.
 */
#define LENS_TRACE_MAX 64u
#define LENS_TRACE_SAID 48u
#define LENS_TRACE_LINE 3u

struct lens_trace_frame {
	int64_t pts_ns;                 /* the frame's time as iOS gets it (iOS's own zoom of it looked up when said) */
	float m, crop;                  /* the hold's M; iOS's crop the frame was placed for (C, not below 1) */
	float field, buffer, base;      /* the HAL's picture's field and the buffer's (wide's), the lens's base zoom */
	uint16_t at_ms, focal_dmm;
	uint16_t r_centi;               /* the frame's own zoom x100, 0: none */
	int16_t physical;               /* -1: not given */
	int16_t y;                      /* -1: not measured (oneios-camera-lens-blend=0) */
	bool forced;                    /* the HAL's picture moved it past the ease's step (ocf_zoom_ease_step) */
	uint8_t how;                    /* how the crop it was placed for was known when it was placed (enum ocf_ios_how) */
	uint8_t predict;                /* P: the frames past the model's last the handler was asked for (camera-lens33) */
	float handler;                  /* P: the handler's own prediction before the bound, group units over the base */
	bool undelayed;                 /* P: placed with the delay 0 (camera-lens38: zm155's first frames) */
	float placed;                   /* camera-lens49: the crop it was placed for, under 1 too (CROP is not below 1) */
	uint64_t sensor_ns;             /* camera-lens51: the sensor's own time of its picture (the host's), 0 not known */
	float isp;                      /* camera-lens54: the stream's ZoomFactor (video: iOS's ISP zoom of it), 0 none */
	char lens;                      /* camera-lens54: the master's lens it was placed for (U, W, T): a flap seen */
};

static struct {
	pthread_mutex_t lock;
	uint64_t from_ns;               /* 0: no switch under way */
	unsigned n;
	bool last_on;
	struct lens_trace_frame last;   /* the master's last frame (before a switch: the first step's start) */
	struct lens_trace_frame before;
	struct lens_trace_frame f[LENS_TRACE_MAX];
} lens_trace = { .lock = PTHREAD_MUTEX_INITIALIZER };

static uint16_t
trace_u16(double v)
{
	return (uint16_t)(v < 0 ? 0 : v > 65535 ? 65535 : v + 0.5);
}

/* camera-lens54 (zm172's 0.5x -> 8x: the master went Back, Telephoto, Back, Telephoto in 103 ms): a master change within
 * LENS_TRACE_KEEP_NS of the trace's start keeps its frames (one trace for the whole hand-over, its first frames the
 * ones that jumped) */
#define LENS_TRACE_KEEP_NS 300000000ull

static void
lens_trace_begin(uint64_t at_ns)
{
	pthread_mutex_lock(&lens_trace.lock);
	if (lens_trace.from_ns != 0 && at_ns >= lens_trace.from_ns && at_ns - lens_trace.from_ns < LENS_TRACE_KEEP_NS) {
		pthread_mutex_unlock(&lens_trace.lock);
		return;
	}
	lens_trace.from_ns = at_ns;
	lens_trace.n = 0;
	lens_trace.before = lens_trace.last;
	lens_trace.before.field = lens_trace.last_on ? lens_trace.last.field : 0;
	pthread_mutex_unlock(&lens_trace.lock);
}

/* A frame of the master (time PTS_NS), made at NOW with the hold's M for iOS's crop CROP (HOW: how it was known, enum
 * ocf_ios_how), its HAL picture's field FIELD placed in a buffer of field BUFFER (wide's) of a lens of base zoom BASE
 * (FORCED: the HAL's picture moved the ease past its step); G: the guess (P: the handler's own and its frames). */
static void
lens_trace_frame_put(uint64_t now, int64_t pts_ns, double m, double crop, double placed, unsigned how,
    const struct ocf_ios_guess *g, double of_wide, double field, double buffer, double base, uint32_t focal_um, bool forced,
    const struct stream *s)
{
	struct lens_trace_frame fr = { pts_ns, (float)m, (float)crop, (float)field, (float)buffer, (float)base, 0,
		trace_u16(focal_um / 100.0), trace_u16(atomic_load(&frame_zoom_milli) / 10.0),
		(int16_t)((int)atomic_load(&frame_physical) - 1), -1, forced, (uint8_t)how,
		(uint8_t)(g != NULL && g->predict < 255 ? g->predict : 0), (float)(g != NULL ? g->handler / base : 0),
		g != NULL && g->undelayed, (float)placed, atomic_load(&frame_sensor_ns), (float)s->zoom,
		s->camera->lens == LENS_SUPERWIDE ? 'U' : s->camera->lens == LENS_TELE ? 'T' : 'W' };

	(void)of_wide;
	pthread_mutex_lock(&lens_trace.lock);
	lens_trace.last = fr;
	lens_trace.last_on = true;
	if (lens_trace.from_ns != 0 && now >= lens_trace.from_ns && lens_trace.n < LENS_TRACE_MAX) {
		fr.at_ms = trace_u16((double)(now - lens_trace.from_ns) / 1e6);
		lens_trace.f[lens_trace.n++] = fr;
	}
	pthread_mutex_unlock(&lens_trace.lock);
}

/* The mean luma that frame shows. */
static void
lens_trace_luma(double y)
{
	pthread_mutex_lock(&lens_trace.lock);
	if (lens_trace.from_ns != 0 && lens_trace.n != 0 && lens_trace.f[lens_trace.n - 1].y < 0) {
		lens_trace.f[lens_trace.n - 1].y = (int16_t)(y < 0 ? 0 : y > 255 ? 255 : y + 0.5);
	}
	pthread_mutex_unlock(&lens_trace.lock);
}

/* What the screen showed of a traced frame (the wide's field): its buffer under iOS's own crop of it when iOS said its
 * zoom of that frame (*EXACT; the ring keeps 3 s), else under the crop it was placed for. Called with lens_trace.lock. */
static double
lens_trace_shown(const struct lens_trace_frame *f, double *crop, bool *exact)
{
	double zoom = 0;

	*exact = false;
	*crop = f->crop;
	if (f->pts_ns != 0 && f->base > 0) {
		pthread_mutex_lock(&ios_ramp_lock);
		*exact = ocf_ios_ramp_at(&ios_ramp, f->pts_ns, &zoom);
		pthread_mutex_unlock(&ios_ramp_lock);
		if (*exact) {
			*crop = ios_fudge_apply(zoom, ios_fudge_on()) / f->base;   /* camera-lens48: fudged */
		}
	}
	return ocf_shown_field(f->field, f->field / f->buffer, *crop);
}

static bool lens_ease_on(void);

/* camera-lens51: every traced frame said (where the lens hold is on; oneios-camera-trace-all=0: the changed ones, as
 * camera-lens23 to 50; =1 elsewhere too). Line once. */
static bool
lens_trace_all(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-trace-all=0") &&
		    (lens_hold_on() || oneios_camera_boot_arg("oneios-camera-trace-all=1"));
		oneios_camera_say(on ? "lens: a switch's every frame said with its sensor time (`@S` ms; "
		                       "oneios-camera-trace-all=0: the changed ones)" :
		                       "lens: a switch's changed frames said (oneios-camera-trace-all=1: every one)");
	}
	return on > 0;
}

static void
lens_trace_say(uint32_t role, const char *to)
{
	/* the frames said LENS_TRACE_LINE to a line: oneios_camera_say's line is 512 bytes (zm136's frame list was cut
	 * after its third frame, so its forced frame could not be named) */
	char text[LENS_TRACE_SAID / LENS_TRACE_LINE + 1][LENS_TRACE_LINE * 168 + 8], ease[96], black[96] = "";
	bool all = lens_trace_all();
	double m_max = 0, m_min = 0, step_max = 1, forced_max = 1, cover_min = 1, before = 0, last_said = 0;
	unsigned n, said = 0, more = 0, own = 0, forced = 0, lines, known = 0, blacks = 0, off = 0, hows[5] = { 0 };
	int delay, delay_out, delay_in;
	char map_out[200], map_in[120];
	const struct lens_trace_frame *last = NULL;
	int y_step = 0;
	size_t at = 0;
	bool exact;

	pthread_mutex_lock(&lens_trace.lock);
	n = lens_trace.n;
	for (unsigned k = 0; k < sizeof(text) / sizeof(text[0]); k++) {
		text[k][0] = '\0';
	}
	if (lens_trace.before.field > 0) {
		double crop;

		before = lens_trace_shown(&lens_trace.before, &crop, &exact);
	}
	for (unsigned i = 0; i < n; i++) {
		const struct lens_trace_frame *f = &lens_trace.f[i];
		double m = f->m, crop, shown = lens_trace_shown(f, &crop, &exact);
		/* the step into this frame of what the screen shows: from the frame before it, the first from the last frame
		 * before the switch; and the share of the screen the HAL's picture covers (below 1: black around it) */
		double step = before > 0 && shown > 0 ? (shown > before ? shown / before : before / shown) : 1;
		double cover = f->field > 0 && shown > 0 && shown < f->field ? shown / f->field : 1;

		before = shown;
		known += exact;
		hows[f->how < 5 ? f->how : 0]++;
		/* camera-lens49: the crop placed for against iOS's, under 1 too (a zoom in's ramp under the lens's base: the
		 * screen shows what it was placed for) */
		bool placed_off = exact && f->placed > 0 && crop > 0 && fabs(f->placed - crop) > 0.02 * crop;

		off += placed_off;
		m_max = i == 0 || m > m_max ? m : m_max;
		m_min = i == 0 || m < m_min ? m : m_min;
		own += f->r_centi != 0;
		step_max = step > step_max ? step : step_max;
		if (cover < 0.995) {
			blacks++;
			cover_min = cover < cover_min ? cover : cover_min;
		}
		if (f->forced) {
			forced++;
			forced_max = step > forced_max ? step : forced_max;
		}
		if (i != 0) {
			int dy = f->y >= 0 && lens_trace.f[i - 1].y >= 0 ? abs(f->y - lens_trace.f[i - 1].y) : 0;

			y_step = dy > y_step ? dy : y_step;
		}
		/* said: the first frame, a forced one, one with black around the picture, and each where the camera, what is
		 * shown (10 %) or the luma (4) is not the last said's; camera-lens49: and each that steps over 5% (zm167's
		 * +8.5% frame of a 1x -> 0.5x was within 10% of the last said, not said) */
		if (last == NULL || f->forced || cover < 0.995 || f->focal_dmm != last->focal_dmm ||
		    f->physical != last->physical || fabs(shown - last_said) * 10 > last_said ||
		    (f->y >= 0 && last->y >= 0 && abs(f->y - last->y) >= 4) || step > 1.05 || all) {
			if (said < LENS_TRACE_SAID) {
				char cam[8] = "?", zoom[12] = "?", dark[24] = "", placed[72] = "", lens[24] = "",
				     *line = text[said / LENS_TRACE_LINE];
				int w;

				if (said % LENS_TRACE_LINE == 0) {
					at = 0;
				}
				if (f->physical >= 0) {
					snprintf(cam, sizeof(cam), "%d", f->physical);
				}
				if (f->r_centi != 0) {
					snprintf(zoom, sizeof(zoom), "%.2f", f->r_centi / 100.0);
				}
				if (placed_off) {
					/* and how its crop was had (camera-lens31): S said, K from iOS's delay, P predicted, G guessed */
					snprintf(placed, sizeof(placed), ", placed for %.2f %c", f->placed, "-SKPG"[f->how < 5 ? f->how : 0]);
					if (f->how == OCF_IOS_PREDICTED && f->handler > 0 && fabs(f->handler - f->crop) > 0.005 * f->crop) {
						/* camera-lens33: the handler's own, before the bound, and the frames it was asked for */
						size_t n = strlen(placed);

						snprintf(placed + n, sizeof(placed) - n, " (handler %.2f, %u on)", f->handler, f->predict);
					}
					if (f->how == OCF_IOS_PREDICTED && f->undelayed) {
						/* camera-lens38: the delay used 0 (learned at a ramp's end) */
						size_t n = strlen(placed);

						snprintf(placed + n, sizeof(placed) - n, " no delay");
					}
				}
				if (cover < 0.995) {
					snprintf(dark, sizeof(dark), ", black: %.0f%%", cover * 100);
				}
				char when[24] = "";

				if (f->lens != 0) {
					/* camera-lens54: the lens placed for and its stream's ZoomFactor (zm172's flapping masters) */
					if (f->isp > 0) {
						snprintf(lens, sizeof(lens), "%c isp %.2f, ", f->lens, f->isp);
					} else {
						snprintf(lens, sizeof(lens), "%c, ", f->lens);
					}
				}

				if (f->sensor_ns != 0) {
					snprintf(when, sizeof(when), " @%.1f", (double)f->sensor_ns / 1e6);
				}
				w = snprintf(line + at, sizeof(text[0]) - at, "%s%u ms%s %.2f (%s%.2fx, crop %.2f%s%s, cam %s %.1f mm, own "
				    "%sx, Y %d%s%s)", at ? "; " : "", f->at_ms, when, m, lens, shown, crop, exact ? "" : "?", placed, cam,
				    f->focal_dmm / 10.0, zoom, f->y, dark, f->forced ? ", forced" : "");
				at += w > 0 ? (size_t)w : 0;
				at = at < sizeof(text[0]) ? at : sizeof(text[0]) - 1;
				said++;
			} else {
				more++;
			}
			last = f;
			last_said = shown;
		}
	}
	lens_trace.from_ns = 0;
	pthread_mutex_unlock(&lens_trace.lock);
	if (n == 0) {
		return;
	}
	if (lens_ease_on()) {
		snprintf(ease, sizeof(ease), "eased at most %.0f%% a frame: %u frames forced past it by the HAL's picture (the "
		    "largest %.2f times)", (OCF_EASE_STEP - 1) * 100, forced, forced_max);
	} else {
		snprintf(ease, sizeof(ease), "the ease off");
	}
	if (blacks != 0) {
		snprintf(black, sizeof(black), "; BLACK around the picture in %u frames (its width as little as %.0f%% of the "
		    "screen's)", blacks, cover_min * 100);
	}
	lines = (said + LENS_TRACE_LINE - 1) / LENS_TRACE_LINE;
	oneios_camera_say("hub (camera %u): lens switch to %s, its picture: %.2f-%.2f times the framing asked; the screen's "
	    "largest step between two frames %.2f times (from the frame before the switch on; iOS's own crop in %u/%u)%s; "
	    "the mean luma's %d; %s; %u frames%s, %u said their own zoom; %u said in %u lines", role, to, m_min, m_max,
	    step_max, known, n, black, y_step, ease, n, n == LENS_TRACE_MAX ? " (the first)" : "", own, said, lines);
	pthread_mutex_lock(&ios_ramp_lock);
	delay = ios_delay;
	delay_out = ios_delay_way[1], delay_in = ios_delay_way[0];
	/* camera-lens47: the delays learned by iOS's zoom (its model's), a zoom out's and a zoom in's */
	ocf_ios_delay_map_text(&ios_delay_map, 1, map_out, sizeof(map_out));
	ocf_ios_delay_map_text(&ios_delay_map, 0, map_in, sizeof(map_in));
	pthread_mutex_unlock(&ios_ramp_lock);
	oneios_camera_say("hub (camera %u): lens switch to %s, its crops when placed: %u said, %u from iOS's delay (%d "
	    "frames, a zoom out's %d, a zoom in's %d; -1: not known), %u predicted, %u guessed, %u not known (the "
	    "selector's); %u placed for a crop more than 2%% off iOS's; iOS's delay by its zoom, zooming out: %s; in: %s",
	    role, to, hows[OCF_IOS_SAID], hows[OCF_IOS_KNOWN], delay, delay_out, delay_in, hows[OCF_IOS_PREDICTED],
	    hows[OCF_IOS_GUESS], hows[OCF_IOS_NONE], off, ios_delay_zoom_on() ? map_out : "not kept",
	    ios_delay_zoom_on() ? map_in : "not kept");
	for (unsigned k = 0; k < lines; k++) {
		oneios_camera_say("hub (camera %u): lens switch to %s, its frames %u/%u: %s%s", role, to, k + 1, lines, text[k],
		    k + 1 == lines && more != 0 ? "; ..." : "");
	}
}

/*
 * The ease of what is shown (2026-12-12, camera-lens22, zm134; oneios_camera_formats.h ocf_zoom_ease_step, README
 * "The look of a lens switch"): with oneios-camera-lens-hold=1, what the master's frames show moves at most 9% a frame
 * through a zoom change, a zoom in included, following iOS's own zoom of each frame (camera-lens24, ios_zoom_for), and
 * never wider than the HAL's picture. oneios-camera-lens-ease=0 beside it: camera-lens21's hold and its 200 ms ease.
 * Line, once: `lens: the zoom shown eased ...`.
 */
static bool
lens_ease_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-lens-ease=0");
		if (on) {
			oneios_camera_say("lens: the zoom shown eased: at most %.0f%% a frame, from rest in %u frames and back, never wider "
			    "than the HAL's picture (oneios-camera-lens-ease=0: the hold's %u ms ease)", (OCF_EASE_STEP - 1) * 100,
			    OCF_EASE_ACCEL_FRAMES, (unsigned)(OCF_HOLD_ANIM_NS / 1000000ull));
		}
	}
	return on > 0;
}

/*
 * A skip of iOS's ramp spread (2026-12-12, camera-lens40, zm157; oneios_camera_formats.h OCF_EASE_SKIP, README
 * "zm157"): iOS's crop at times jumps two of its ramp's steps in a frame (8x -> 1x: 5.58 -> 3.66, 2.44 -> 1.61). Such a
 * step, over OCF_EASE_SKIP times the ramp's step before it and over OCF_EASE_SKIP_MIN, is shown at most half of it and
 * of the step before (a tenth more), the rest caught up on the next frames; a step past OCF_EASE_FOLLOW_MAX in the
 * way the ramp moved is still the ramp's (it had been a jump: the ease from rest, a zoom in inside the zoom out).
 * On with the lens hold (the S25 Ultra's row; camera-lens41), as the cut's alignment; elsewhere camera-lens39's. Boot
 * argument oneios-camera-ramp-skip=0: followed as it comes (camera-lens39). Line, once.
 */
static bool
lens_skip_on(void);

/*
 * camera-lens44 (zm160's 1x -> 0.5x: the hold stood 150 ms with black around the picture, then the cut's 13% step): a
 * zoom out the HAL's picture does not reach glides to the picture's edge, timed to reach it at the cut, each frame
 * placed for iOS's crop of the frame after it (ocf_master_place, OCF_GLIDE_HOLD_NS). Where the lens hold is on (the
 * S25 Ultra's row); boot argument oneios-camera-cut-glide=0: camera-lens43's hold. Line, once.
 * camera-lens46 (zm163: the screen crops each frame by its own crop): each frame placed for its own crop, the glide to
 * OCF_GLIDE_EDGE times the edge; boot argument oneios-camera-cut-glide-next=1: placed for the next crop
 * (camera-lens45).
 */
/* camera-zoom2: a hold's end eased over OCF_HOLD_END_NS (oneios_camera_formats.h; perf2's story D: 1.07 to 1.00 in two
 * frames when the HAL's wide picture came); boot argument oneios-camera-hold-end-ease=0: as before */
static bool
lens_hold_end_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-hold-end-ease=0");
		oneios_camera_say(on ? "lens: a hold's end eased over %u ms (oneios-camera-hold-end-ease=0: at the ease's pace)" :
		                       "lens: a hold's end at the ease's pace (camera-zoom2 off; on: over %u ms)", (unsigned)(OCF_HOLD_END_NS / 1000000ull));
	}
	return on > 0;
}

static bool
lens_glide_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-cut-glide=0");
		oneios_camera_say(on ? "lens: a zoom out to a wider camera glides to the HAL's picture's edge by the cut "
		                       "(oneios-camera-cut-glide=0: the hold)" :
		                       "lens: a zoom out to a wider camera held at the HAL's picture until the cut");
	}
	return on > 0;
}

static bool
lens_glide_next_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_glide_on() && oneios_camera_boot_arg("oneios-camera-cut-glide-next=1");
		if (lens_glide_on()) {
			oneios_camera_say(on ? "oneios-camera-cut-glide-next=1: a gliding frame placed for iOS's next crop (not "
			                       "for its own, to %.2f times the picture's edge)" :
			                       "lens: a gliding frame placed for its own crop, to %.2f times the picture's edge "
			                       "(oneios-camera-cut-glide-next=1: for iOS's next crop)", OCF_GLIDE_EDGE);
		}
	}
	return on > 0;
}

/* camera-lens47 (zm165's 8x -> 0.5x): the glide from iOS's first step however far the edge (P->glide_far); boot
 * argument oneios-camera-glide-room=1: within OCF_GLIDE_ROOM of it only (camera-lens44 to 46). Line once. */
static bool
lens_glide_far_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_glide_on() && !oneios_camera_boot_arg("oneios-camera-glide-room=1");
		if (lens_glide_on()) {
			oneios_camera_say(on ? "lens: a zoom out past the HAL's picture glides from iOS's first step, however far "
			                       "from the picture's edge (oneios-camera-glide-room=1: within %.2f times of it)" :
			                       "oneios-camera-glide-room=1: a zoom out glides only within %.2f times the "
			                       "picture's edge", OCF_GLIDE_ROOM);
		}
	}
	return on > 0;
}

/* camera-lens49 (zm167's 8x -> 1x): the glide's cut due a learned time after the zoom's send (ocf_master_place
 * P->glide_send, OCF_GLIDE_CUT_NS); boot argument oneios-camera-glide-send=0: after iOS's first step (camera-lens47) */
static bool
lens_glide_send_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_glide_on() && !oneios_camera_boot_arg("oneios-camera-glide-send=0");
		if (lens_glide_on()) {
			oneios_camera_say(on ? "lens: a glide's cut is due %.0f ms (then as learned) after the zoom that takes the HAL "
			                       "to another camera is sent, not after iOS's first step (oneios-camera-glide-send=0: "
			                       "after iOS's first step)" : "oneios-camera-glide-send=0: a glide's cut is due after "
			                       "iOS's first step", OCF_GLIDE_CUT_NS / 1e6);
		}
	}
	return on > 0;
}

static bool
lens_skip_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-ramp-skip=0");
		oneios_camera_say(on ? "lens: a skip of iOS's zoom ramp (a step over %.1f times its step before) spread over the "
		                       "frames after it (oneios-camera-ramp-skip=0: followed as it comes)" :
		                       "lens: a skip of iOS's zoom ramp followed as it comes", OCF_EASE_SKIP);
	}
	return on > 0;
}

/*
 * What is shown follows iOS's own ramp (2026-12-12, camera-lens30, zm145; oneios_camera_formats.h ocf_zoom_ease_step,
 * README "zm145"): the owner wants an iPhone's own animation, and iOS's per-frame zoom is it. Where the picture covers
 * iOS's crop the frames show it frame by frame; behind it (a hold until the HAL's wider camera) they catch up at most
 * OCF_EASE_FOLLOW times iOS's own step, and the ease of 9% a frame only while iOS stands still. A 4x -> 0.5x takes iOS's
 * 8 frames, not 24. Boot argument oneios-camera-lens-follow=0: the ease of 9% a frame alone (camera-lens29). Line, once.
 */
static bool
lens_follow_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-lens-follow=0");
		oneios_camera_say(on ? "lens: the zoom shown follows iOS's own ramp frame by frame where the HAL's picture covers it, "
		                       "behind it at most %.0f%% faster than iOS moves, the %.0f%% ease while iOS stands still "
		                       "(oneios-camera-lens-follow=0: the ease alone)" :
		                       "oneios-camera-lens-follow=0: the zoom shown not with iOS's ramp (its step +%.0f%%), eased at "
		                       "most %.0f%% a frame alone", (OCF_EASE_FOLLOW - 1) * 100, (OCF_EASE_STEP - 1) * 100);
	}
	return on > 0;
}

/*
 * The ultra-wide at the HAL's limit placed toward its true field over iOS's ramp (2026-12-12, camera-lens57, zm175;
 * oneios_camera_formats.h ocf_limit_place, README "zm175"): the HAL's ultra-wide is 0.60x of the wide, the iPhone's
 * 0.563x; its frames were placed as the lens's whole field, so iOS's 1x crop showed them 6.4% tighter than the wide's
 * first frames after the master's change (every 0.5x -> 1x: one frame -6.4%). The ultra-wide master's picture is
 * shown smaller by the same factor spread over iOS's crop, 1 at 0.5x to its true field at the hand-over. With the lens
 * hold (the S25 Ultra's row), in video mode (ios_video_now: photo mode's 0.5x -> 1x was not seen to step); boot
 * argument oneios-camera-limit-place=0: as the lens's whole field (camera-lens56).
 * Line, once.
 */
static bool
limit_place_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = lens_hold_on() && !oneios_camera_boot_arg("oneios-camera-limit-place=0");
		oneios_camera_say(on ? "lens: the ultra-wide's picture at the HAL's limit (0.60x for the lens's 0.56x) placed "
		                       "toward its own field over iOS's crop, whole at 0.5x, its own at the hand-over to the "
		                       "wide (oneios-camera-limit-place=0: as the lens's whole field)" :
		                       "lens: the ultra-wide's picture at the HAL's limit placed as the lens's whole field");
	}
	return on > 0;
}

/* Called with s->lock held, for a streaming frame F of a lens whose picture would be placed at 1/K (K < 1: cropped):
 * K / M for the master (ocf_zoom_ease_step, or ocf_hold_step with oneios-camera-lens-ease=0), K for the others. */
static double
lens_hold_k(struct stream *s, const struct oneios_camera_frame *f, double k, int64_t pts_ns)
{
	static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
	static struct ocf_hold hold = { .m = 1 };
	static struct ocf_master_place place;
	static uint64_t seq = UINT64_MAX, held_ns, said_ns;
	static const struct stream *seq_s;      /* camera-lens54: the stream SEQ was placed for */
	static double m = 1, out = 1, last_field, last_hal;
	static bool held, said;
	static int held_physical = -1;
	CMBaseObjRef master = atomic_load(&lens_master);
	uint32_t zm = atomic_load(&ios_zoom_milli), zp = atomic_load(&ios_zoom_prev_milli);
	uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	struct ocf_ios_guess g;
	double z, z_lo;
	bool ramp;

	if (master == NULL || stream_of(master) != s) {
		return k;
	}
	/* iOS's crop of this very frame (ios_zoom_for: its zoom ramps to a lens button's target over 200-500 ms, while the
	 * stream selector is given the target at once), else the selector's */
	/* the HAL's picture with room around the last crop placed (OCF_IOS_STRICT_ROOM; camera-lens34), in the wide's units
	 * (camera-lens35: zm151's 4x -> 0.5x took the telephoto's crop 1.03 in the ultra wide's, and was not strict) */
	ios_zoom_for(pts_ns, last_field > 0 && k * lens_of_wide(s->camera->lens) * OCF_IOS_STRICT_ROOM < last_field,
	    last_hal > 0 && fabs(k * lens_of_wide(s->camera->lens) / last_hal - 1) < 0.01, &g);
	ios_sent_note(pts_ns);          /* given to iOS (camera-lens31): counted for the next frames' crops */
	ramp = g.zoom > 0;
	z = ramp ? g.zoom / lens_base(s->camera->lens) : zm != 0 ? zm / 1000.0 / lens_base(s->camera->lens) : 1;
	/* zooming out in a pinch's small steps: iOS crops this frame a step or two later. Not after a jump (a lens button:
	 * zm125's 16.0 to 3.73 made the crop 0.24, taken as 1, where iOS's was 2.1 and stayed: the held picture was shown
	 * 2.1 times too tight for 84 ms and then eased back over 200 ms). Not when iOS's own zoom of the frame is known. */
	if (!ramp && zm != 0 && zp > zm && (uint64_t)zm * 10 >= (uint64_t)zp * 9 &&
	    now - atomic_load(&ios_zoom_ns) < 100000000ull) {
		z *= pow((double)zm / zp, 1.5);
	}
	/* camera-lens57: the ultra-wide's picture at the HAL's 0.60x limit brought to its true field by the hand-over to
	 * the wide (ocf_limit_place; zm175's -6.4% at each 0.5x -> 1x's master change) */
	if (s->camera->lens == LENS_SUPERWIDE && ios_video_now() && limit_place_on()) {
		k = ocf_limit_place(k, lens_of_wide(LENS_SUPERWIDE), atomic_load(&frame_zoom_milli) / 1000.0, z,
		    lens_base(LENS_WIDE) / lens_base(LENS_SUPERWIDE));
	}
	/* the least crop iOS may give it (a guess's lower bound: no black around the picture down to it, camera-lens25) */
	z_lo = ramp ? ocf_ios_place_lo(&g, lens_base(s->camera->lens), z) : z;
	pthread_mutex_lock(&lock);
	/* camera-lens54: placed once a HAL frame for each master (zm172's 0.5x -> 8x: the master went back to the wide
	 * 28 ms after the telephoto, and the wide's frame took the telephoto's window to the pixel, 578x414 of the ultra
	 * wide's picture, where iOS crops the wide's by its own ZoomFactor, 2.85: the screen 2.83 times in and out again) */
	if (f->sequence != seq || s != seq_s) {
		/* C: the crop iOS gives the buffer (none below 1: a zoom in's ramp under this lens's base shows it whole) */
		double zc = z > 1 ? z : 1, of_wide = lens_of_wide(s->camera->lens), field = k * of_wide;

		last_field = zc * of_wide;
		last_hal = field;
		bool easing = lens_ease_on(), anim, forced = false;

		seq = f->sequence;
		seq_s = s;
		if (easing) {
			/* what is shown follows what iOS shows of this frame (the lens's field x iOS's own zoom of it, below 1 too: a
			 * zoom in's ramp), at most 9% a frame, never wider than the HAL's picture (ocf_master_place) */
			double shown;
			bool narrow;

			place.ease.capped = !lens_follow_on();
			place.ease.skip = lens_skip_on();
			place.no_cover_in = !lens_cover_in_on();
			place.glide = lens_glide_on();
			place.ease.end_ease = lens_hold_end_on();
			place.glide_next = lens_glide_next_on();
			place.glide_far = lens_glide_far_on();
			place.no_back = ios_fudge_on();
			place.glide_send = lens_glide_send_on();
			place.send_ns = atomic_load(&lens_cover_send_ns);
			place.target = zm != 0 ? zm / 1000.0 / lens_base(s->camera->lens) : 0;
			place.z_next = ramp ? ocf_ios_place_lo_out(&g, lens_base(s->camera->lens), z) : 0;
			out = ocf_master_place(&place, k, of_wide, z, z_lo, ramp, now, &m, &shown, &narrow, &forced);
			anim = !narrow;
		} else {
			m = ocf_hold_step(&hold, k, z, now);
			out = k / m;
			anim = hold.anim;
		}
		out = out > 0.995 && out < 1.005 ? 1 : out;
		lens_trace_frame_put(now, pts_ns, m, zc, z, g.how, &g, of_wide, field, field / out, lens_base(s->camera->lens),
		    atomic_load(&frame_focal_um), forced, s);
		if (!held && m > 1.02 && !anim) {
			held = true;
			held_ns = now;
			held_physical = (int)atomic_load(&frame_physical) - 1;
			said = now - said_ns >= 1000000000ull;  /* at most a pair of lines a second (a pinch out in a placed zoom) */
			said_ns = said ? now : said_ns;
		}
		if (held && held_ns == now && said) {
			oneios_camera_say("lens: %s's frames hold the HAL's picture at what iOS shows (its place 1 / %.2f, iOS's crop "
			    "%.2f, the frame's focal length %.1f mm): no black around it until the HAL's wider camera comes", s->camera->name,
			    k, z, atomic_load(&frame_focal_um) / 1000.0);
		} else if (held && (anim || m <= 1.02)) {
			held = false;
		}
		if (!held && said && held_ns != now) {
			char how[64];

			said = false;
			if (easing) {
				snprintf(how, sizeof(how), "at most %.0f%% a frame", (OCF_EASE_STEP - 1) * 100);
			} else {
				snprintf(how, sizeof(how), "over %u ms", (unsigned)(OCF_HOLD_ANIM_NS / 1000000ull));
			}
			oneios_camera_say("lens: %s's hold ended after %.0f ms: %s (the frame's focal length %.1f mm, its physical "
			    "camera %d, %d when the hold began, its own zoom %.2fx: -1 and 0.00 not said); the framing eases from %.2f "
			    "times the one asked %s; glide: %u cuts, %.0f ms, %.0f ms after the send", s->camera->name, (double)(now - held_ns) / 1e6,
			    k > z * 1.005 ? "the HAL's picture is still narrower than iOS shows, the picture is placed" :
			    "the HAL's wider picture came", atomic_load(&frame_focal_um) / 1000.0,
			    (int)atomic_load(&frame_physical) - 1, held_physical, atomic_load(&frame_zoom_milli) / 1000.0,
			    !easing && hold.anim ? hold.from : m, how, place.glides,
			    (double)(place.glide_hold_ns != 0 ? place.glide_hold_ns : OCF_GLIDE_HOLD_NS) / 1e6,
			    (double)(place.glide_cut_ns != 0 ? place.glide_cut_ns : OCF_GLIDE_CUT_NS) / 1e6);
		}
	}
	z = out;
	pthread_mutex_unlock(&lock);
	return z;
}

/* For a streaming frame F of the master with its PICTURE, made with K: the tone that eases another camera's first frames
 * in (ocf_blend_step); false: none. The means once a frame (10800 samples of a 1920x1440 picture). */
static bool
lens_tone(struct stream *s, const struct oneios_camera_frame *f, const uint8_t *picture, double k, struct ocf_tone *tone)
{
	static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
	static struct ocf_blend blend;
	static struct ocf_means last;
	static struct ocf_tone made = { 4096, 0, 0, 0 };
	static uint32_t last_focal, last_camera;
	static uint64_t seq = UINT64_MAX;
	static bool made_on;
	CMBaseObjRef master = atomic_load(&lens_master);
	bool on;

	if (master == NULL || stream_of(master) != s || picture == NULL) {
		return false;
	}
	pthread_mutex_lock(&lock);
	if (f->sequence != seq) {
		/* the frame's camera: its physical id when its result says it (the frame's own, exact at the change), else the
		 * focal length, which a borrowed result gives up to 4 frames late; a change of the kind of number is no change */
		uint32_t focal = atomic_load(&frame_focal_um), camera = atomic_load(&frame_camera);
		uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		struct ocf_means cur;
		char said[448];
		bool started = false;

		seq = f->sequence;
		ocf_picture_means(picture, f->stride, f->width, f->height, k < 1 ? k : 1, &cur);
		if (camera != 0 && last_camera != 0 && camera != last_camera && ((camera ^ last_camera) & 0x80000000u) == 0 &&
		    last.y >= 4 && cur.y >= 4) {
			char ids[48] = "";

			if (camera & 0x80000000u) {
				snprintf(ids, sizeof(ids), "physical camera %u to %u, ", last_camera & 0xffu, camera & 0xffu);
			}
			/* camera-lens43: the spread too, over OCF_BLEND_SPREAD_NS (the picture's own steps: black 0) */
			blend.spread = lens_spread_on();
			blend.ns = blend.spread ? OCF_BLEND_SPREAD_NS : 0;
			blend.black = 0;
			ocf_blend_start(&blend, &last, now);
			started = true;
			snprintf(said, sizeof(said), "lens: the HAL's camera changed (%sfocal length %.1f to %.1f mm): its first "
			    "frames eased in over %u ms from the last picture's brightness and colour (mean Y %.0f to %.0f, "
			    "spread %.1f to %.1f, Cb %.0f to %.0f, Cr %.0f to %.0f; oneios-camera-lens-blend=0: as they come)", ids,
			    last_focal / 1000.0, focal / 1000.0, (unsigned)((blend.ns != 0 ? blend.ns : OCF_BLEND_NS) / 1000000ull),
			    last.y, cur.y, last.sy, cur.sy, last.cb, cur.cb, last.cr, cur.cr);
		}
		if (camera != 0) {
			last_camera = camera;
		}
		made_on = ocf_blend_step(&blend, &cur, now, &made);
		atomic_store(&cut_tone_gain_q12, made.gain_q12);
		atomic_store(&cut_tone_dy, made.dy);
		atomic_store(&cut_tone_dcb, made.dcb), atomic_store(&cut_tone_dcr, made.dcr);
		if (started) {
			oneios_camera_say("%s: the first frame's gain %.3f, offset %d", said, made.gain_q12 / 4096.0, made.dy);
		}
		lens_trace_luma(made_on ? cur.y * made.gain_q12 / 4096.0 : cur.y);
		last = cur;
		if (focal != 0) {
			last_focal = focal;
		}
	}
	*tone = made;
	on = made_on;
	pthread_mutex_unlock(&lock);
	return on;
}

void
oneios_camera_ios_zoom(double zoom)
{
	static _Atomic uint32_t last_milli;
	static CMBaseObjRef _Atomic last_master;
	static uint64_t said_ns;
	CMBaseObjRef master = atomic_load(&lens_master);
	uint32_t milli = zoom > 0.1 && zoom < 1000 ? (uint32_t)(zoom * 1000 + 0.5) : 0;
	const struct stream *ms;
	double crop, full, next;
	bool place;
	struct timespec ts;
	uint64_t now;

	if (milli != 0 && atomic_load(&ios_zoom_milli) != milli) {
		atomic_store(&ios_zoom_prev_milli, atomic_load(&ios_zoom_milli));
		atomic_store(&ios_zoom_milli, milli);
		atomic_store(&ios_zoom_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
	}
	/* called with every decision of the selector (each frame): only a new zoom or a new master does anything */
	if (milli == 0 || master == NULL || (atomic_exchange(&last_milli, milli) == milli &&
	    atomic_exchange(&last_master, master) == master)) {
		return;
	}
	atomic_store(&last_master, master);
	ms = stream_of(master);
	if (ms->camera->lens != LENS_WIDE && ms->camera->lens != LENS_TELE) {
		atomic_store(&lens_placed, LENS_NONE);
		return;
	}
	crop = zoom / lens_base(ms->camera->lens);
	crop = crop < 1 ? 1 : crop > 16 ? 16 : crop;
	full = lens_of_wide(ms->camera->lens) * crop;
	next = ms->camera->lens == LENS_TELE ? 5.0 : 3.0;
	{
		/* camera-zoom1: from 3x (5x), back below 0.92 of it, at most one change in 500 ms (ocf_place_decide) */
		const bool was = atomic_load(&lens_placed) == (int)ms->camera->lens;
		const uint64_t at = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

		place = ocf_place_decide(was, full, next, atomic_load(&lens_placed_ns), at);
		if (place != was) {
			atomic_store(&lens_placed_ns, at);
		}
	}
	lens_zoom_send_placed(ms, place ? crop : stream_lens_zoom(ms), "iOS zoom", place);
	atomic_store(&lens_placed, place && atomic_load(&lens_hal_zoom) ? (int)ms->camera->lens : LENS_NONE);
	clock_gettime(CLOCK_MONOTONIC, &ts);
	now = (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
	if (now - said_ns >= 1000000000ull) {
		said_ns = now;
		oneios_camera_say("lens: iOS zoom %.3f: %s crop %.2f, the HAL %.2fx of the wide%s", zoom, ms->camera->name, crop,
		    atomic_load(&lens_zoom_milli) / 1000.0, place ? " (placed)" : "");
	}
}

/* Black (video range when VIDEO) outside the rectangle x0..x1, y0..y1 of a plane: UNIT bytes a sample, PATTERN one. */
static void
fill_outside(uint8_t *base, size_t stride, uint32_t row_bytes, uint32_t rows, uint32_t x0, uint32_t x1, uint32_t y0, uint32_t y1,
    const uint8_t *pattern, unsigned unit)
{
	for (uint32_t r = 0; r < rows; r++) {
		uint8_t *row = base + (size_t)r * stride;
		uint32_t spans[2][2] = { { 0, r < y0 || r >= y1 ? row_bytes : x0 }, { r < y0 || r >= y1 ? row_bytes : x1, row_bytes } };

		/* a two-byte black (the 10-bit formats) eight bytes at a time, not a sample at a time (zm99: 9.3 ms of a frame) */
		for (int i = 0; i < 2; i++) {
			if (spans[i][1] > spans[i][0]) {
				ocf_fill_pattern(row + spans[i][0], (spans[i][1] - spans[i][0]) / unit * unit, pattern, unit);
			}
		}
	}
}

/* The middle of a WIDTHxHEIGHT buffer at 1/K: its size and place, all even and the margins equal (a half turn keeps it). */
static void
placed_rect(uint32_t width, uint32_t height, double k, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h)
{
	uint32_t pw = (uint32_t)(width / k), ph = (uint32_t)(height / k);

	pw = pw < 4 ? 4 : pw > width ? width : pw;
	ph = ph < 4 ? 4 : ph > height ? height : ph;
	pw += (width - pw) % 4;
	ph += (height - ph) % 4;
	*w = pw > width ? width : pw;
	*h = ph > height ? height : ph;
	*x = (width - *w) / 2;
	*y = (height - *h) / 2;
}

/* The zoom the plug-in crops a stream's outputs by: none when the host's HAL zooms the back lenses itself. */
static double
crop_zoom(const struct stream *s)
{
	return s->camera->lens != LENS_NONE && atomic_load(&lens_hal_zoom) ? 1.0 : stream_lens_zoom(s);
}

/*
 * A group's stream ZoomFactor is iOS's ISP zoom, not a crop of the lens (2026-12-12, camera-lens51v, zm170: the owner's
 * "the 1x looks very zoomed in" in video mode; oneios_camera_formats.h ocf_group_lens_zoom, README "zm170: video mode's
 * 1x"). In video mode CMCapture sets the wide's ZoomFactor to its zoom in the group's units over 1.153 (1.54 at 1x) and,
 * as the frames say no ZoomFactor of their own, crops all of its zoom itself: sent to the HAL as "1.54x of the wide",
 * video's 1x was 1.54 times too tight. Where the lens hold is on (the S25 Ultra's row) a stream of a group asks the HAL
 * for its lens's own field, as photo mode does; the number is kept and read back. Boot argument
 * oneios-camera-group-zoom=0: sent as a crop (camera-lens51), =1 elsewhere too. Lines: once which, and at most one a
 * second `lens: <stream>'s ZoomFactor Z at iOS's zoom T (its zoom over D: iOS's ISP zoom ...)`.
 */
static bool
group_zoom_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-group-zoom=0") &&
		    (lens_hold_on() || oneios_camera_boot_arg("oneios-camera-group-zoom=1"));
		oneios_camera_say(on ? "lens: a group's stream ZoomFactor (iOS's ISP zoom in video mode, the group's zoom over its "
		                       "overscan: 1.54 at the wide's 1x) is not sent to the HAL: each lens's own field, iOS crops "
		                       "(oneios-camera-group-zoom=0: sent as a crop of the lens)" :
		                       "lens: a group's stream ZoomFactor is sent to the HAL as a crop of the lens "
		                       "(oneios-camera-group-zoom=1: the lens's own field, iOS crops)");
	}
	return on > 0;
}

/* The zoom of its own field the stream S asks of the HAL (and crops by, where the HAL takes none). */
static double
stream_lens_zoom(const struct stream *s)
{
	bool grouped = s->camera->lens != LENS_NONE && atomic_load(&lens_master) != NULL;

	return ocf_group_lens_zoom(s->zoom, grouped, grouped && !group_zoom_on());
}

/* The lasting line of a ZoomFactor CMCapture set on S (a group's: its ISP zoom), at most one a second. */
static void
stream_zoom_say(const struct stream *s)
{
	static _Atomic uint64_t said_ns;
	uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), was = atomic_load(&said_ns);
	uint32_t zm = atomic_load(&ios_zoom_milli);
	double lens = stream_lens_zoom(s);

	if (s->camera->lens == LENS_NONE || atomic_load(&lens_master) == NULL || !(s->zoom > 1.0001) ||
	    (was != 0 && now - was < 1000000000ull) || !atomic_compare_exchange_strong(&said_ns, &was, now)) {
		return;
	}
	oneios_camera_say("lens: %s's ZoomFactor %.3f at iOS's zoom %.3f (its zoom over %.3f: iOS's ISP zoom, the group's "
	    "units; the lens's base %.4f): the HAL is asked %.2fx of the lens's own field%s", s->camera->name, s->zoom,
	    zm / 1000.0, zm != 0 ? zm / 1000.0 / s->zoom : 0.0, lens_base(s->camera->lens), lens,
	    lens == 1 ? ", iOS crops the frame by its zoom" : " (oneios-camera-group-zoom=0)");
}

/* Whether the host takes a zoom of its own (a kernel and host with ONEIOS_CAMERA_ZOOM): the lenses are listed then. */
static bool
lenses_usable(void)
{
	static int usable = -1;

	if (usable < 0 && lenses_wanted() && group_class_id != NULL) {
		int e = oneios_camera_control_transient(ONEIOS_CAMERA_ZOOM, ONEIOS_CAMERA_WIDE, 1000, 1);

		usable = e == 0;
		oneios_camera_say("lens: %s", usable ? "the host takes a zoom: the ultra-wide and the telephoto are listed" :
		    "no zoom from the host: the back wide camera alone");
		if (usable) {
			atomic_store(&lens_zoom_milli, 1000);
			atomic_store(&lens_hal_zoom, true);
		}
	}
	return usable > 0;
}

/* The lens CMCapture uses at the host's zoom, when no group named a master: the one whose 1x is the zoom or below. */
static enum lens
lens_in_use(void)
{
	double total = atomic_load(&lens_zoom_milli) / 1000.0;

	return total >= lens_of_wide(LENS_TELE) - 0.01 ? LENS_TELE : total >= 0.99 ? LENS_WIDE : LENS_SUPERWIDE;
}

/*
 * What the hub asks the phone's camera for (ocf_hub_asks; README "The preview at the ISP's size"): two sizes of the
 * stream whose picture is shown, at its MaximumFrameRate.
 *  - full: the active format's picture (its SensorWidth x SensorHeight: 4:3 for a photo format, 16:9 for a video one)
 *    scaled down into the kernel's largest frame (OC_MAX_WIDTH x OC_MAX_HEIGHT) and the camera's own largest picture.
 *    Asking 1920x1080 for every format gave a photo format a 4:3 window cut out of a 16:9 frame (cam10). Asked while a
 *    photograph is wanted: the photograph is that frame.
 *  - preview: the largest output the graph streams (PrimaryScaler, SecondaryScaler, IntermediateTap), in the same boxes.
 *    Asked otherwise: the phone's ISP scales each frame to about the preview's size in hardware, so the plug-in copies
 *    or scales a frame of that size instead of the 12 MP one (zm31: 4080x3060 frames into a 2304x1650 preview, 101 ms a
 *    frame on the CPU, 8.9 fps; the host takes the size of its list nearest the ask, 1920x1440 there).
 * The boot argument oneios-camera-preview-ask=0 asks the full picture all the time (as before 2026-12-10).
 */
static _Atomic uint32_t hub_full_w, hub_full_h, hub_preview_w, hub_preview_h, hub_ask_fps;
static uint32_t cam_max_w[8], cam_max_h[8];     /* the kernel's list: each role's largest picture (cameras_there) */

static bool
preview_ask_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-preview-ask=0");
		if (!on) {
			oneios_camera_say("oneios-camera-preview-ask=0: the hub asks the format's full picture for the preview too");
		}
	}
	return on != 0;
}

/*
 * The size of the buffers an output is filled in: its pool's (the graph's BufferPool, its pixel buffer attributes'
 * Width and Height), else its configuration's Width and Height. zm34 (2026-12-10): the Back Camera's PrimaryScaler
 * configuration in the Photo format named a pool and no Width or Height, so the hub saw no streamed output and asked the
 * full 4080x2920 for the preview while the pool's buffers were 2304x1650 (a 12 MP frame scaled for each of them).
 */
static void
output_buffer_dims(const struct output *out, int *w, int *h)
{
	CFTypeRef pool = CFDictionaryGetValue(out->config, CFSTR("BufferPool"));

	*w = 0, *h = 0;
	if (pool != NULL && CFGetTypeID(pool) == CVPixelBufferPoolGetTypeID()) {
		CFDictionaryRef attrs = CVPixelBufferPoolGetPixelBufferAttributes((CVPixelBufferPoolRef)pool);

		if (attrs != NULL) {
			*w = (int)number_of(CFDictionaryGetValue(attrs, kCVPixelBufferWidthKey), 0);
			*h = (int)number_of(CFDictionaryGetValue(attrs, kCVPixelBufferHeightKey), 0);
		}
	}
	if (*w <= 0 || *h <= 0) {
		*w = int_at(out->config, "Width");
		*h = int_at(out->config, "Height");
	}
}

/* The largest output the graph streams on s (its buffer's size), 0 x 0 for none. */
static void
streamed_output_dims(struct stream *s, int *w, int *h)
{
	double best = 0;

	*w = 0, *h = 0;
	pthread_mutex_lock(&s->lock);
	for (int i = 0; i < OUTPUTS; i++) {
		const struct output *out = &s->out[i];
		int ow, oh;

		if (i == 2 || out->config == NULL || !out->enabled || out->handler == NULL) {
			continue;       /* StillImage: the photograph's own size comes with the full ask */
		}
		output_buffer_dims(out, &ow, &oh);
		if (ow > 0 && oh > 0 && (double)ow * oh > best) {
			best = (double)ow * oh;
			*w = ow, *h = oh;
		}
	}
	pthread_mutex_unlock(&s->lock);
}

static void
hub_ask_for(struct stream *s)
{
	int fw, fh, ow, oh;
	double fps = s->max_fps > 0 ? s->max_fps : 30;
	uint32_t role = s->camera->role, cw = 0, ch = 0;
	struct ocf_hub_asks asks;

	active_format_dims(s, &fw, &fh);
	streamed_output_dims(s, &ow, &oh);
	if (role < 8) {
		cw = cam_max_w[role];
		ch = cam_max_h[role];
	}
	ocf_hub_asks(fw, fh, preview_ask_on() ? ow : 0, preview_ask_on() ? oh : 0, cw, ch, OC_MAX_WIDTH, OC_MAX_HEIGHT, &asks);
	/*
	 * No output sized while the hub runs (zm35, 13:09:36 and 13:09:43: the photo graph's outputs were taken away before
	 * the video graph set its own, so the hub asked the phone for the full 4080x2920 as the preview, the HAL restarted at
	 * 12 MP, and 1.6 s later back at 2304x1650): the preview asked so far stays (within the new full picture), and the
	 * outputs' sizes, when the graph sets them, ask again (hub_follow). Only a hub that has asked no preview yet takes
	 * the full picture for it.
	 */
	if (preview_ask_on() && (ow <= 0 || oh <= 0) && atomic_load(&hub_running) && atomic_load(&hub_preview_w) > 0 &&
	    atomic_load(&hub_preview_h) > 0) {
		uint32_t kw = atomic_load(&hub_preview_w), kh = atomic_load(&hub_preview_h);

		if ((uint64_t)kw * kh < (uint64_t)asks.full_w * asks.full_h) {
			asks.preview_w = kw, asks.preview_h = kh;
		}
	}
	if (asks.preview_w != atomic_load(&hub_preview_w) || asks.preview_h != atomic_load(&hub_preview_h) ||
	    asks.full_w != atomic_load(&hub_full_w) || asks.full_h != atomic_load(&hub_full_h)) {
		/* said when it changes (a property set while streaming calls this again with the same answer) */
		oneios_camera_say("stream %s: the preview %ux%u for buffers of %dx%d, a photograph %ux%u (format %dx%d)", s->camera->name,
		    asks.preview_w, asks.preview_h, ow, oh, asks.full_w, asks.full_h, fw, fh);
	}
	atomic_store(&hub_full_w, asks.full_w);
	atomic_store(&hub_full_h, asks.full_h);
	atomic_store(&hub_preview_w, asks.preview_w);
	atomic_store(&hub_preview_h, asks.preview_h);
	atomic_store(&hub_ask_fps, fps < 1 ? 1 : fps > 240 ? 240 : (uint32_t)(fps + 0.5));
}

/* A running stream's format, rate or outputs changed: the hub asks again when the stream is the one whose picture is shown. */
static void
hub_follow(CMBaseObjRef o)
{
	struct stream *s = stream_of(o);
	CMBaseObjRef master = atomic_load(&lens_master);
	bool shown;

	if (!atomic_load(&s->running) || !atomic_load(&hub_running) || atomic_load(&s->second)) {
		return;
	}
	if (pthread_equal(pthread_self(), hub_thread)) {
		/* set from a handler the hub calls: the hub holds members_lock already */
		shown = n_members == 1 || master == o || (master == NULL && s->camera->lens == lens_in_use());
	} else {
		pthread_mutex_lock(&members_lock);
		shown = n_members == 1 || master == o || (master == NULL && s->camera->lens == lens_in_use());
		pthread_mutex_unlock(&members_lock);
	}
	if (shown) {
		hub_ask_for(s);  /* the hub compares it with what it asked before each read */
	}
}

/*
 * How a frame is given (give_frame): whether it may be a photograph (ocf_still_frame_ok, the hub's); whether it is a
 * still of the still lane (it goes to a StillImage slot only, whatever its bias). For a still given on the still queue
 * (still_run, 2026-12-11): its time, worked out by the hub as it came, in order with the stream's frames (0: worked out
 * here); the sequence of the slot it was asked for (expect: a still asked for a later slot, after a slot before it was
 * not given, is dropped, and that slot is asked again); its times (NULL: the hub's 10 s line).
 */
struct give_how {
	bool still_ok, lane_still, expect;
	int32_t sequence;
	uint64_t pts_units;
	struct still_times *t;
};
_Static_assert(OCF_STILL_LANE_MAX_W == OC_MAX_WIDTH && OCF_STILL_LANE_MAX_H == OC_MAX_HEIGHT, "the still lane's sizes");

/*
 * The still lane (2026-12-10, README "The photograph from a still stream"; Android's own camera takes a photograph so):
 * the hub asks the host for a still stream of the photograph's size beside the preview (FORMAT's d), and each
 * photograph frame as one still of it (ONEIOS_CAMERA_STILL, the slot's bias with it), so the preview keeps its size
 * and rate and the sensor is never switched. Rollback: oneios-camera-still-stream=0 (each photograph switches the
 * stream to its size, as before). Said once.
 */
static bool
still_lane_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-still-stream=0");
		oneios_camera_say("photographs: %s", on ? "from a still stream beside the preview when the host has one "
		    "(the old way otherwise)" : "the stream switched to their size (oneios-camera-still-stream=0)");
	}
	return on > 0;
}

/*
 * A photograph's frame first (2026-12-10, zm35): the outputs were filled in their order, so each 4080x3060 frame of a
 * photograph was scaled into the PrimaryScaler's 2304x1650 preview buffer before the StillImage output's 4224x3024 one
 * (707 ms a frame, with the faults of the still's fresh buffers), and the photograph's four bracket frames took 7 s to
 * reach the graph. Now the StillImage output takes a frame first, and a frame it took is not given to the streaming
 * outputs too (the preview skips that frame, as it does when the graph's pool is empty), unless the photograph asked
 * for a pre-bracket frame on them (the streaming outputs then get it, tagged, as before). Boot argument
 * oneios-camera-still-first=0: the outputs in their order, the preview given every frame (as before).
 */
static const int still_first_order[OUTPUTS] = { 2, 0, 1, 3 };
_Static_assert(OUTPUTS == 4, "still_first_order lists every output");

static bool
still_first_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-still-first=0");
		if (!on) {
			oneios_camera_say("oneios-camera-still-first=0: a photograph's frames are scaled into the preview first");
		}
	}
	return on != 0;
}

/* Gives a frame to a stream's outputs (the hub, with members_lock; the still queue, with still_give_lock). True: a
 * photograph's frame was given. */
static bool
give_frame(CMBaseObjRef o, const struct oneios_camera_frame *header, const uint8_t *picture, const struct give_how *how)
{
	struct stream *s = stream_of(o);
	uint64_t pts_units;
	bool still_ok = how->still_ok, lane_still = how->lane_still;

	if (!lane_still && s->frames++ == 0) {
		oneios_camera_say("stream %s: the first frame: %ux%u, camera %u, turned %u%s", s->camera->name, header->width, header->height,
		    header->sensor, header->orientation, frame_turned(header) ? " (given half a turn: iOS takes 90)" : "");
	}
	pts_units = how->pts_units != 0 ? how->pts_units : ocp_next_pts(header->time, mach_absolute_time(), &s->last_pts_units);
	pthread_mutex_lock(&s->lock);
	if (!lane_still) {
		live_reserve_ask_locked(o, s);
	}
	if (how->expect && s->stills_wanted > 0 && s->still_q[s->still_head].sequence != how->sequence) {
		int32_t head = s->still_q[s->still_head].sequence;

		pthread_mutex_unlock(&s->lock);
		oneios_camera_say("stream %s: a still asked for the photograph's frame %d came while frame %d was not given: "
		    "dropped (frame %d asked again)", s->camera->name, (int)how->sequence, (int)head, (int)head);
		return false;
	}
	/* a photograph's pre-bracket frame asked on the streaming outputs: this frame, tagged on each of them */
	const struct ocf_still_frame *pre = s->stream_n > 0 ? &s->stream_q[s->stream_head] : NULL;
	bool pre_given = false, still_given = false, first = still_first_on();
	/* Smart HDR's EV- frame (README "The photograph's EV- frame"): a frame the host exposed at a bias (the header's
	 * margin) goes only to a StillImage slot of that bias, never to the preview; the slot of ours asks the host for it
	 * when it is next, then waits for it (ocf_still_take) */
	int32_t frame_bias = (int32_t)header->margin, slot_bias = 0, ask_bias = 0;
	enum ocf_still_take take = OCF_STILL_TAKE;

	if (s->stills_wanted > 0 && still_ok && lane_still) {
		slot_bias = s->still_q[s->still_head].bias_milli;
	} else if (s->stills_wanted > 0 && still_ok) {
		slot_bias = s->still_q[s->still_head].bias_milli;
		if (slot_bias != 0 && !s->evm_asked) {
			s->evm_asked = true;
			s->evm_wait = 0;
			ask_bias = slot_bias;
		}
		take = ocf_still_take(slot_bias, frame_bias, s->evm_wait, s->evm_failed ? 0 : OCF_EVM_WAIT_FRAMES);
		if (take == OCF_STILL_WAIT && slot_bias != 0) {
			s->evm_wait++;
		}
	}
	/* a photograph's still: its means first (said once it is given, against the encoder's "input Y" of the photograph,
	 * zm78, and the helper's "as the HAL gave it" line of the same still); the EV- frame's LTM gain from them (README
	 * "The photograph's tone": the EV0 stills' mean Y over its own, squared) */
	unsigned mean[OCF_MEANS] = { 0 };
	bool have_mean = false, gain_measured = false;

	if (s->stills_wanted > 0 && still_ok && take != OCF_STILL_WAIT) {
		have_mean = ocf_nv12_mean(picture, (size_t)header->stride * header->height * 3 / 2, header->width,
		    header->height, header->stride, mean);
	}
	/* camera-lens50: the EV- frame levelled to the EV0 ones at the bias's brightness (ocf_evm_level), its LTM gain then
	 * from the levelled mean */
	s->evm_level_now = slot_bias < 0 && have_mean && evm_level_on() ? ocf_evm_level(s->ev0_mean_y, mean[0], slot_bias) : 1.0;
	s->tone_gain_now = slot_bias < 0 ? ocf_evm_tone_gain(s->ev0_mean_y,
	    have_mean ? ocf_evm_levelled_y(mean[0], s->evm_level_now) : 0u, slot_bias, &gain_measured) : 1.0;

	for (int n = 0; atomic_load(&s->graph_running) && n < OUTPUTS; n++) {
		int i = first ? still_first_order[n] : n;
		struct output *out = &s->out[i];
		bool still = i == 2, given;

		if (out->handler == NULL || out->config == NULL || !out->enabled || (still && (s->stills_wanted == 0 || !still_ok))) {
			continue;
		}
		if (lane_still && !still) {
			continue;       /* a still of the still lane is the photograph's only */
		}
		if ((still && take == OCF_STILL_WAIT) || (!still && frame_bias != 0)) {
			continue;       /* not this slot's exposure; a biased frame is never shown in the preview */
		}
		if (first && !still && still_given && pre == NULL) {
			continue;       /* the photograph's frame is not scaled into the preview too (still_first_on) */
		}
		s->tag_now = still ? &s->still_q[s->still_head] : pre;
		given = deliver_locked(s, out, still, header, picture, pts_units, still ? how->t : NULL);
		s->tag_now = NULL;
		still_given = still_given || (given && still);
		if (given && still && s->stills_wanted > 0) {
			int32_t sequence = s->still_q[s->still_head].sequence;

			if (slot_bias != 0) {
				oneios_camera_say("stream %s: the photograph's EV- frame %d is given: %s at %d milli-EV (asked %d), "
				    "exposure %u us, ISO %u, %u frames after the ask", s->camera->name, (int)sequence,
				    lane_still ? "a still of the still stream" :
				    take == OCF_STILL_TAKE ? "exposed by the host" : s->evm_failed ?
				    "NOT CONFIRMED (the host cannot bias: an EV0 frame tagged EV-)" :
				    "NOT CONFIRMED (no biased frame came: an EV0 frame tagged EV-)", (int)frame_bias, (int)slot_bias,
				    header->mode, header->gain * 100u / 256u, s->evm_wait);
				s->evm_asked = s->evm_failed = false;
			}
			if (slot_bias < 0) {
				oneios_camera_say("stream %s: the photograph's EV- frame %d: levelled x%.3f (EV0 / its mean Y %.2f, "
				    "%.2f asked at %d milli-EV%s); its LTM tables x%.2f (%s: EV0 mean Y %u, its %u)%s", s->camera->name,
				    (int)sequence, s->evm_level_now, mean[0] > 0 ? (double)s->ev0_mean_y / mean[0] : 0.0,
				    pow(2.0, -(double)slot_bias / 2000.0), (int)slot_bias,
				    evm_level_on() ? "" : ", not levelled: oneios-camera-evm-level=0 or no lens hold", s->tone_gain_now,
				    gain_measured ? "the levelled means' ratio squared" : "no usable means: the bias at a gamma of 2.4",
				    s->ev0_mean_y, have_mean ? ocf_evm_levelled_y(mean[0], s->evm_level_now) : 0u,
				    oneios_camera_photo_tone_on() ? "" : " -- not sent (oneios-camera-photo-tone=0)");
			} else if (slot_bias == 0 && have_mean) {
				s->ev0_mean_y = mean[0];        /* this photograph's EV0 level, for its EV- frame */
			}
			s->still_head = (s->still_head + 1) % OCF_STILL_FRAMES_MAX;
			s->stills_wanted--;
			char means[112] = "";

			if (have_mean) {
				snprintf(means, sizeof(means), "; mean Y %u Cb %u Cr %u; %u bright samples (Y %u+) Cb %u Cr %u", mean[0],
				    mean[1], mean[2], mean[3], OCF_MEAN_BRIGHT_Y, mean[4], mean[5]);
			}
			if (sequence < 0) {
				oneios_camera_say("stream %s: the photograph is given (%ux%u%s)", s->camera->name, header->width,
				    header->height, means);
			} else {
				oneios_camera_say("stream %s: the photograph's frame %d is given (%ux%u, %u more%s)", s->camera->name,
				    (int)sequence, header->width, header->height, s->stills_wanted, means);
			}
		} else if (given && !still && pre != NULL) {
			pre_given = true;
		}
	}
	if (pre_given) {
		s->stream_head = (s->stream_head + 1) % OCF_STILL_FRAMES_MAX;
		s->stream_n--;
		oneios_camera_say("stream %s: the photograph's pre-bracket frame is given on the streaming outputs (%ux%u)",
		    s->camera->name, header->width, header->height);
	}
	pthread_mutex_unlock(&s->lock);
	if (ask_bias != 0) {
		/* the host's exposure for the slot of ours: the running camera's next frame (a few frames on: its AE's values
		 * first, then the request); outside s->lock (an IOKit call) */
		int e = oneios_camera_exposure_transient(0, ask_bias, OCF_EVM_FRAMES, 1);

		oneios_camera_say("stream %s: the EV- frame asked of the host at %d milli-EV: %s", s->camera->name, (int)ask_bias,
		    e == 0 ? "taken" : strerror(e < 0 ? -e : e));
		if (e != 0) {
			pthread_mutex_lock(&s->lock);
			s->evm_failed = true;    /* the slot takes the next frame, said as not confirmed */
			pthread_mutex_unlock(&s->lock);
		}
	}
	return still_given;
}

/* Whether a stream waits for a photograph. */
static bool
stream_wants_still(CMBaseObjRef o)
{
	struct stream *s = stream_of(o);
	bool wanted;

	pthread_mutex_lock(&s->lock);
	wanted = s->stills_wanted > 0;
	pthread_mutex_unlock(&s->lock);
	return wanted;
}

/* Whether a member of the hub wants a photograph (members_lock held). */
static bool
hub_photo_wanted_locked(void)
{
	bool wanted = false;

	for (unsigned i = 0; i < n_members && !wanted; i++) {
		struct stream *s = stream_of(members[i]);

		pthread_mutex_lock(&s->lock);
		wanted = s->stills_wanted > 0 && atomic_load(&s->graph_running);
		pthread_mutex_unlock(&s->lock);
	}
	return wanted;
}

/* The bias of the photograph's next frame of a member that wants one (members_lock held): false when none wants one.
 * The stills on the still queue count as asked (ocf_still_lane_next): the next still is for the slot after them. *who:
 * that member, retained. */
static bool
hub_still_head_locked(int32_t *bias, CMBaseObjRef *who)
{
	bool found = false;

	for (unsigned i = 0; i < n_members && !found; i++) {
		struct stream *s = stream_of(members[i]);
		unsigned slot;

		pthread_mutex_lock(&s->lock);
		if (atomic_load(&s->graph_running) && ocf_still_lane_next(s->stills_wanted, s->lane_inflight, s->still_head, &slot)) {
			*bias = s->still_q[slot].bias_milli;
			*who = (CMBaseObjRef)CFRetain(members[i]);
			found = true;
		}
		pthread_mutex_unlock(&s->lock);
	}
	return found;
}

/* The hub counts the page faults of its reads on one frame in READ_FAULTS_EVERY (two task_info calls, about 70 us each) */
#define READ_FAULTS_EVERY 4u

/* This process's page faults so far (all threads): the hub's line gives them per frame. */
static uint64_t
task_faults(void)
{
	task_events_info_data_t info;
	mach_msg_type_number_t count = TASK_EVENTS_INFO_COUNT;

	if (task_info(mach_task_self(), TASK_EVENTS_INFO, (task_info_t)&info, &count) != KERN_SUCCESS) {
		return 0;
	}
	return (uint64_t)(uint32_t)info.faults;
}

/*
 * Stills given off the hub (2026-12-11, zm80-zm81). The hub gave each still of the still lane to the members itself,
 * with members_lock held: zm81's four stills each took 1.2-1.6 s from `still N came` to `the photograph's frame N is
 * given` (zm80's first 2.4 s), the faults of a fresh 35 MiB StillImage buffer (touch_buffer 1.1 s, the scaling 1.3 s
 * more), and no preview frame was given meanwhile: the hub's 10 s line of the photograph said 14.9 fps, 127 frames made
 * by the host and not read. The Live Photo's movie got those gaps: BWIrisStagingNode "Average FPS 4.74", "exceeds
 * discontinuity search limit", the movie's encoder session 4 frames in, and DidFinishProcessingLivePhoto -11800; zm80's
 * valve found no video from before a still given 2.5 s after it was taken (-16955). The bracket took 6.3-9 s.
 *
 * Now the hub copies a still into a slot of its own (the reader's buffer is the next read's; about 19 MB, a few ms into
 * memory already wired and touched) and hands it to the still queue (serial, user-initiated: below the hub's
 * user-interactive, so the preview goes first), which gives it to the members that wanted it, with still_give_lock
 * (stream_stop_locked waits on it, so a stream that leaves is never given a still after its stop returns), while the
 * hub reads and gives the preview on. The next still is asked as soon as this one came (ocf_still_lane_next counts the
 * stills on the queue as asked), unless every slot is in use. The slots (STILL_SLOTS of STILL_SLOT_BYTES) are made on
 * the still queue STILL_SLOTS_AFTER frames after the hub starts with the still lane on (mmap, mlock, every 4 KiB touched
 * in bands) and let go when the hub stops. Without a slot (none made yet, a still larger than a slot, the queue off)
 * the hub gives the still itself, as before. One line a still gives where its time went (still_say).
 * Boot argument oneios-camera-still-queue=0: every still given on the hub (as before).
 */
#define STILL_SLOTS 2u
#define STILL_SLOTS_AFTER 30u
#define STILL_SLOT_BYTES (((size_t)(OCF_STILL_LANE_MAX_W + 256u) * OCF_STILL_LANE_MAX_H * 3u / 2u + 16383u) & ~(size_t)16383u)
_Static_assert(STILL_SLOTS <= OCF_STILL_SLOTS_MAX, "the still slots fit the slots' busy bits");

static pthread_mutex_t still_slots_lock = PTHREAD_MUTEX_INITIALIZER;
static struct ocf_still_slots still_slots;              /* still_slots_lock */
static uint8_t *still_slot_base[STILL_SLOTS];           /* still_slots_lock */
static unsigned still_slots_gen, still_slots_made_gen;  /* the running hub's slots; the hub's whose slots are made */
static pthread_mutex_t still_give_lock = PTHREAD_MUTEX_INITIALIZER;

static bool
still_queue_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-still-queue=0");
		if (!on) {
			oneios_camera_say("oneios-camera-still-queue=0: the hub gives every still itself");
		}
	}
	return on != 0;
}

static dispatch_queue_t still_queue;

static void
still_queue_init(void)
{
	dispatch_queue_attr_t attr = dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0);

	still_queue = dispatch_queue_create("oneios-camera-still", attr);
}

static dispatch_queue_t
still_queue_get(void)
{
	static pthread_once_t once = PTHREAD_ONCE_INIT;

	pthread_once(&once, still_queue_init);
	return still_queue;
}

/* On the still queue: the slots of the hub GEN (context) made, wired and touched, kept if that hub still runs. */
static void
still_slots_make(void *context)
{
	unsigned gen = (unsigned)(uintptr_t)context, made = 0, bands = 0;
	uint8_t *base[STILL_SLOTS] = { NULL };
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), wire_ns = 0, touch_ns = 0;
	int wire_e = 0, map_e = 0;
	bool kept = false;

	for (unsigned i = 0; i < STILL_SLOTS; i++) {
		uint64_t t0;
		void *p = mmap(NULL, STILL_SLOT_BYTES, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);

		if (p == MAP_FAILED) {
			map_e = errno;
			break;
		}
		base[i] = p;
		made++;
		t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		if (wire_on() && mlock(p, STILL_SLOT_BYTES) != 0 && wire_e == 0) {
			wire_e = errno;
		}
		wire_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0;
		t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		bands = oneios_camera_touch_pages_bands(p, STILL_SLOT_BYTES, 4096, true);
		touch_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0;
	}
	pthread_mutex_lock(&still_slots_lock);
	if (made == STILL_SLOTS && gen == still_slots_gen && !still_slots.ready && still_slot_base[0] == NULL) {
		for (unsigned i = 0; i < STILL_SLOTS; i++) {
			still_slot_base[i] = base[i];
		}
		still_slots = (struct ocf_still_slots){ .n = STILL_SLOTS, .bytes = STILL_SLOT_BYTES, .ready = true };
		still_slots_made_gen = gen;
		kept = true;
	}
	pthread_mutex_unlock(&still_slots_lock);
	if (!kept) {
		for (unsigned i = 0; i < made; i++) {
			munmap(base[i], STILL_SLOT_BYTES);
		}
	}
	oneios_camera_say("hub: %u still slots of %zu MiB %s for the stills given off the hub (%.0f ms: wired %.0f ms%s%s, "
	    "touched %.0f ms in %u bands)%s%s", STILL_SLOTS, STILL_SLOT_BYTES >> 20, kept ? "made" : "NOT made",
	    (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from) / 1e6, (double)wire_ns / 1e6, wire_e ? ", refused: " : "",
	    wire_e ? strerror(wire_e) : !wire_on() ? " (not asked)" : "", (double)touch_ns / 1e6, bands,
	    map_e ? ": mmap: " : made == STILL_SLOTS && !kept ? ": the hub stopped meanwhile" : "", map_e ? strerror(map_e) : "");
}

/* On the still queue, after the stills handed before the hub GEN (context) stopped: its slots and the photograph's
 * wired buffers let go. */
static void
still_hub_end_run(void *context)
{
	unsigned gen = (unsigned)(uintptr_t)context;
	uint8_t *base[STILL_SLOTS] = { NULL };

	pthread_mutex_lock(&still_slots_lock);
	if (still_slots_made_gen == gen && still_slot_base[0] != NULL) {
		for (unsigned i = 0; i < STILL_SLOTS; i++) {
			base[i] = still_slot_base[i];
			still_slot_base[i] = NULL;
		}
		still_slots = (struct ocf_still_slots){ 0 };
		still_slots_made_gen = 0;
	}
	pthread_mutex_unlock(&still_slots_lock);
	for (unsigned i = 0; i < STILL_SLOTS; i++) {
		if (base[i] != NULL) {
			munmap(base[i], STILL_SLOT_BYTES);
		}
	}
	still_wire_drop_all();
	still_share_drop(NULL);        /* the photograph pool the lenses shared: no longer offered when the frames stop */
}

/* The hub's start: its slots' generation (none made yet). */
static unsigned
still_hub_begin(void)
{
	unsigned gen;

	pthread_mutex_lock(&still_slots_lock);
	gen = ++still_slots_gen;
	if (gen == 0) {
		gen = ++still_slots_gen;        /* 0 is "none made" */
	}
	still_slots.ready = false;
	pthread_mutex_unlock(&still_slots_lock);
	return gen;
}

/* The hub's end: no still is handed to its slots any more; they go once the stills handed before are given. */
static void
still_hub_end(unsigned gen)
{
	pthread_mutex_lock(&still_slots_lock);
	still_slots.ready = false;
	pthread_mutex_unlock(&still_slots_lock);
	dispatch_async_f(still_queue_get(), (void *)(uintptr_t)gen, still_hub_end_run);
}

/* Whether the hub may ask the next still: false only while every slot is in use. */
static bool
still_can_ask(void)
{
	bool ok;

	if (!still_queue_on()) {
		return true;
	}
	pthread_mutex_lock(&still_slots_lock);
	ok = ocf_still_slot_can_ask(&still_slots);
	pthread_mutex_unlock(&still_slots_lock);
	return ok;
}

/* A still handed to the still queue: its picture (in a slot), header and capture result, the members it is for, the time
 * and the sequence of each one's slot (worked out by the hub as it came), and when it came and was handed over. */
struct still_job {
	struct oneios_camera_frame header;
	struct oneios_camera_meta meta;
	const uint8_t *picture;
	int slot;
	uint32_t role, tag;
	unsigned n;
	CMBaseObjRef members[MAX_STREAMS];
	uint64_t pts[MAX_STREAMS];
	int32_t sequence[MAX_STREAMS];
	uint64_t came_ns, handed_ns, copy_ns, came_tick;
};

/*
 * The still's line: from `still N came` to the end of its giving, split into the copy into its slot (on the hub), the
 * wait for the still queue, taking the buffer, wiring it, touching it, scaling into it and the graph's handler; the
 * stream frames the hub read meanwhile (the preview went on: about 30 a second) and the photograph's buffers wired now.
 */
static void
still_say(uint32_t role, uint32_t tag, uint64_t came_ns, uint64_t copy_ns, uint64_t handed_ns, uint64_t start_ns,
    const struct still_times *t, unsigned given, uint64_t came_tick, const char *where)
{
	size_t wired_bytes = 0;
	unsigned wired = still_wired_now(&wired_bytes);
	char wire[48];

	if (t->wired == 2) {
		snprintf(wire, sizeof(wire), "not asked");
	} else if (t->wired < 0) {
		snprintf(wire, sizeof(wire), "refused: %s", strerror(-t->wired));
	} else {
		snprintf(wire, sizeof(wire), "%s", t->wired ? "wired now" : "wired before");
	}
	oneios_camera_say("hub (camera %u): still %u %s in %.0f ms after it came (%s): copied %.1f ms, waited %.1f ms, "
	    "buffer %.1f ms (made ahead outside the stream's lock in %.1f ms), wiring %.1f ms (%s), touched %.1f ms in %u bands, scaled %.1f ms, the handler %.1f ms; %llu "
	    "stream frames read meanwhile; the photograph's buffers wired %u (%zu MiB)", role, tag,
	    given ? "given" : "NOT given", (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - came_ns) / 1e6, where,
	    (double)copy_ns / 1e6, start_ns > handed_ns && handed_ns != 0 ? (double)(start_ns - handed_ns) / 1e6 : 0.0,
	    (double)t->buffer_ns / 1e6, (double)t->ahead_ns / 1e6, (double)t->wire_ns / 1e6, wire, (double)t->touch_ns / 1e6, t->touch_bands,
	    (double)t->scale_ns / 1e6, (double)t->handler_ns / 1e6,
	    (unsigned long long)(atomic_load(&hub_tick) - came_tick), wired, wired_bytes >> 20);
}

/*
 * The photograph's buffer made ahead, outside the stream's lock (2026-12-11, zm85): give_frame holds s->lock while
 * deliver_locked takes the still's buffer (output_buffer), and the hub takes the same lock for the same stream's preview
 * frame. zm85's first still took 657.8 ms there (its pool's first 35 MiB IOSurface), and one preview frame waited 661 ms
 * (the hub's `at most 661.4`; the Live Photo's valve at 8.70 fps, its movie 7 frames). Here the still queue takes a
 * buffer of the same pool with only the pool chosen under the lock, wires and touches it, and gives it back to the pool
 * (a photograph's pool keeps its buffers: own_pool), so output_buffer under the lock takes one that is made.
 */
static void
still_buffer_ahead(struct stream *s, struct still_times *t)
{
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	struct output *out = &s->out[2];
	CFTypeRef pool = NULL;
	CVPixelBufferRef pb = NULL;

	pthread_mutex_lock(&s->lock);
	if (atomic_load(&s->graph_running) && out->handler != NULL && out->config != NULL && out->enabled &&
	    s->stills_wanted > 0) {
		pool = output_pool(s, out);
		if (pool != NULL) {
			CFRetain(pool);
		}
	}
	pthread_mutex_unlock(&s->lock);
	if (pool == NULL) {
		return;
	}
	if (CVPixelBufferPoolCreatePixelBuffer(NULL, (CVPixelBufferPoolRef)pool, &pb) == kCVReturnSuccess && pb != NULL) {
		if (CVPixelBufferLockBaseAddress(pb, 0) == kCVReturnSuccess) {
			if (wire_on()) {
				uint64_t wire_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

				t->wired = still_wire(pb);
				t->wire_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - wire_from;
			}
			/* a buffer wired before was touched when it was wired, and its pages stayed in */
			if (!wire_on() || t->wired != 0) {
				touch_buffer(pb, t);
			}
			CVPixelBufferUnlockBaseAddress(pb, 0);
		}
		CVPixelBufferRelease(pb);
	}
	CFRelease(pool);
	t->ahead_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from;
}

/*
 * On the still queue, queued when the hub asks a still (2026-12-11, zm86): the photograph's buffer made while the HAL
 * exposes it. zm86 made it only when the still came: 2201 ms beside the photograph's processing setup, the first still
 * given 2351 ms after it came, and the Live Photo's valve refused it ("there isn't enough video"), -11800. The still
 * takes 300-640 ms to come, so the buffer is made meanwhile; still_run makes one again only if the pool has none spare.
 */
/*
 * The guest's memory around a photograph's buffers being made (2026-12-11, zm86-zm90): a lasting tool. A 35 MiB
 * 'xf20' buffer took 300-2200 ms and its wiring 16-735 ms, while the same buffer's pages wired in 16 ms when memory was
 * free. iOS's oneios-mem lines of zm90's photograph said free 26-77 MiB (the pageout's free target is 8000 pages, 125
 * MiB), wired 3110 MiB of the 5044 MiB window, the compressor holding 1106 MiB, and oneios-perf's kernel_task line
 * VM_pageout_scan 4.8-10.9 s and VM_compressor 2 x 3.7 s of CPU a 30 s: a new page waited for the pageout to compress
 * one. So each line that makes such a buffer says the free and wired memory before and after (host_statistics64,
 * one Mach call each) and the pages compressed and zero-filled meanwhile: a slow buffer with many pages compressed is
 * the guest's memory pressure, one without is something else.
 */
struct vm_note {
	uint64_t free, wired, compressions, decompressions, zero_fill;
	uint64_t file;          /* the file-backed pageable memory (external_page_count): dropped, not compressed, when taken */
	bool ok;
};

static void
vm_note_now(struct vm_note *v)
{
	static mach_port_t host;
	static vm_size_t page;
	vm_statistics64_data_t st;
	/*
	 * The fields read here are all in the structure's revision 1 (38 words). The SDK's HOST_VM_INFO64_COUNT is 104 words
	 * (revision 6), and the guest's kernel knows 62: zm106 logged 370 kernel errors "host_statistics64() count is larger
	 * than expected (actual:104 > HOST_VM_INFO64_COUNT:62) ... likely to result in memory corruption", one a call (every 10
	 * frames of a lens switch's window, each a kernel log line).
	 */
#ifdef HOST_VM_INFO64_REV1_COUNT
	mach_msg_type_number_t n = HOST_VM_INFO64_REV1_COUNT;
#else
	mach_msg_type_number_t n = HOST_VM_INFO64_COUNT;
#endif

	memset(v, 0, sizeof(*v));
	if (host == MACH_PORT_NULL) {
		host = mach_host_self();
	}
	if (page == 0 && host_page_size(host, &page) != KERN_SUCCESS) {
		page = 16384;
	}
	if (host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&st, &n) != KERN_SUCCESS) {
		return;
	}
	v->free = (uint64_t)st.free_count * page;
	v->wired = (uint64_t)st.wire_count * page;
	v->file = (uint64_t)st.external_page_count * page;
	v->compressions = st.compressions;
	v->decompressions = st.decompressions;
	v->zero_fill = st.zero_fill_count;
	v->ok = true;
}

static void
vm_note_text(char *buf, size_t cap, const struct vm_note *a, const struct vm_note *b)
{
	if (!a->ok || !b->ok) {
		snprintf(buf, cap, "the guest's memory not read (host_statistics64)");
		return;
	}
	snprintf(buf, cap, "the guest's memory: free %llu MiB before, %llu after, wired %llu MiB before, %llu after; %llu pages "
	    "compressed, %llu decompressed and %llu zero-filled meanwhile", (unsigned long long)(a->free >> 20),
	    (unsigned long long)(b->free >> 20), (unsigned long long)(a->wired >> 20), (unsigned long long)(b->wired >> 20),
	    (unsigned long long)(b->compressions - a->compressions), (unsigned long long)(b->decompressions - a->decompressions),
	    (unsigned long long)(b->zero_fill - a->zero_fill));
}

static void
still_ahead_run(void *context)
{
	CMBaseObjRef o = context;
	struct stream *s = stream_of(o);
	struct still_times t = { .wired = 2 };
	struct vm_note before, after;
	char vm[256];

	vm_note_now(&before);
	still_buffer_ahead(s, &t);
	if (t.ahead_ns != 0) {
		vm_note_now(&after);
		vm_note_text(vm, sizeof(vm), &before, &after);
		oneios_camera_say("stream %s: the photograph's buffer made at the still's ask in %.1f ms (wiring %.1f ms, touched "
		    "%.1f ms); %s", s->camera->name, (double)t.ahead_ns / 1e6, (double)t.wire_ns / 1e6, (double)t.touch_ns / 1e6, vm);
	}
	CFRelease(o);
}

/*
 * The photograph's buffers made before the shutter (2026-12-11, zm86-zm90; README "The photograph's buffers made before
 * the shutter"). The StillImage configuration, with no pool of the graph's, arrives at the shutter (zm81), so the pool of
 * ours and its 4 buffers were made then: each when its still was asked (still_ahead_run), 300-2200 ms each in zm87-zm90
 * (zm90: 1114, 465, 300, 322 ms), and the first still came late enough that the Live Photo's movie was short or its
 * valve refused it. CMCapture's StillImage pool record (its size and pixel format, oneios_camera_still_pool_size) and the
 * StillImage output's handler and enabled flag are there when the graph starts (zm90: the record at 11:15:07, the
 * shutter at 11:15:31). So OCF_STILL_EARLY_AFTER hub frames after the start (still_early_ask) a utility queue makes the
 * pool own_pool would make for that record (own_pool_make) and OCF_STILL_EARLY_BUFFERS buffers of it, each wired
 * (still_wire) and touched, and gives them back to it (a photograph's pool keeps its buffers); the pool is the output's
 * `early` from its first buffer on, and own_pool takes it at the shutter when it would make the same pool
 * (ocf_still_early_fits), else lets it go and makes its own (as before). One stream a hub: the group's master, else the
 * first member with an enabled StillImage output, a handler and a record with a pixel format the plug-in fills (a video
 * graph has none). Memory: 4 buffers of the record's size, wired, from about 1.5 s after the camera opens until the
 * stream stops (4032x3024 'xf20': 4 x 34.9 MiB = 139.5 MiB), where before the same 4 were made at the first photograph
 * and kept as long; a camera opened and closed without a photograph now pays them too. Lines: `stream NAME: the
 * photograph's buffers made before the shutter: ...` when made, and own_pool's pool line says it took them. Boot
 * argument oneios-camera-still-early=0: none made ahead (as zm90).
 */
static bool
still_early_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-still-early=0") && !oneios_camera_ahead_off();
		if (!on) {
			oneios_camera_say("oneios-camera-still-early=0: the photograph's buffers made at the shutter, none before");
		}
	}
	return on != 0;
}

struct still_early_job {
	CMBaseObjRef o;         /* retained: its stream's storage stays while the job runs */
	int w, h;
	uint32_t pf;
	unsigned gen;
	bool top_up;            /* the pool made before, short: its rest (still_early_top_up) */
	uint64_t compressed;    /* a top-up: the pages the compressor took in the look before it (ocf_top_up_count) */
};

/* Called with s->lock held: the pool made before the shutter let go (the stream stops); a job running keeps none. */
static void
still_early_let_go(struct output *out)
{
	still_pool_release(&out->early);
	out->early_made = 0;
	out->early_asked = false;
	out->early_gen++;
}

/*
 * The count decided once, when the job starts (zm112, 2026-12-11): the job made a buffer, wired and touched it, then
 * looked at the guest's free memory again before the next. It started with 1200 MiB free, but the still processing
 * setup (11.9 s from the graph's start) took the memory meanwhile: 2 of 4 made in 20.6 s, free 228 MiB at the third, the
 * rest made at the shutter (3856 and 858 ms each, 69289 and 40494 pages compressed) inside the telephoto switch's
 * window. zm110 the same (543 MiB free, 1 of 4). Now the job takes ocf_still_early_count's buffers (what the free memory
 * at its start holds above OCF_MAKE_HEADROOM) all at once, then wires and touches them, and is not stopped by what the
 * setup takes meanwhile; a pool left short is topped up once the memory is back (still_early_top_up).
 */
static _Atomic uint64_t still_early_short;     /* a buffer's bytes when a pool made before the shutter is short, else 0 */

/* On a utility queue: the pool and its buffers made, wired and touched, kept as the StillImage output's `early`. */
static void
still_early_run(void *context)
{
	struct still_early_job *j = context;
	struct stream *s = stream_of(j->o);
	struct output *out = &s->out[2];
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), make_ns = 0;
	uint64_t bytes_one = ocf_pixel_bytes((uint32_t)j->w, (uint32_t)j->h, j->pf);
	struct still_times t = { .wired = 2 };
	struct vm_note before, after;
	CVPixelBufferRef bufs[OCF_STILL_EARLY_BUFFERS] = { NULL };
	CVPixelBufferPoolRef pool = NULL;
	unsigned made = 0, wired = 0, have = 0, want = OCF_STILL_EARLY_BUFFERS;
	size_t bytes = 0;
	int wire_e = 0;
	bool kept = false, taken = false, still_ours = false;
	char vm[256], room_said[256] = "";

	vm_note_now(&before);
	if (j->top_up) {
		/* the pool made before, short of its buffers: those it has come back from it first (no new memory) */
		pthread_mutex_lock(&s->lock);
		if (out->early != NULL && out->early_gen == j->gen && atomic_load(&s->graph_running) &&
		    ocf_still_early_fits((uint32_t)out->early_w, (uint32_t)out->early_h, out->early_pf, (uint32_t)j->w,
		    (uint32_t)j->h, j->pf)) {
			pool = CVPixelBufferPoolRetain(out->early);
			have = out->early_made;
			kept = true;
		}
		pthread_mutex_unlock(&s->lock);
	} else {
		pool = own_pool_make(j->w, j->h, (int)j->pf, true);
		pthread_mutex_lock(&s->lock);
		if (pool != NULL && atomic_load(&s->graph_running) && out->early == NULL && out->early_gen == j->gen &&
		    !(out->own_pool != NULL && out->own_still)) {
			out->early = CVPixelBufferPoolRetain(pool);
			out->early_w = j->w, out->early_h = j->h, out->early_pf = j->pf, out->early_made = 0;
			kept = true;
			still_share_offer(pool, j->w, j->h, j->pf);     /* a photograph on another lens takes it too */
		}
		pthread_mutex_unlock(&s->lock);
	}
	/* only what the guest's free memory holds now ("Lens switches": zm92, zm94), decided once (zm112) */
	if (before.ok) {
		want = j->top_up ? ocf_top_up_count(have, before.free, before.file, j->compressed, bytes_one) :
		    ocf_still_early_count(have, before.free, bytes_one);
	}
	/* all held until the end, so the pool makes that many: the first HAVE are the pool's own again */
	for (unsigned i = 0; kept && i < want; i++) {
		uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

		if (CVPixelBufferPoolCreatePixelBuffer(NULL, pool, &bufs[i]) != kCVReturnSuccess || bufs[i] == NULL) {
			bufs[i] = NULL;
			break;
		}
		if (i >= have) {
			make_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0;
		}
		made++;
	}
	for (unsigned i = have; i < made; i++) {
		IOSurfaceRef surface = CVPixelBufferGetIOSurface(bufs[i]);
		bool gone;

		bytes += surface != NULL ? IOSurfaceGetAllocSize(surface) : 0;
		if (CVPixelBufferLockBaseAddress(bufs[i], 0) == kCVReturnSuccess) {
			int r = 2;

			if (wire_on()) {
				uint64_t w0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

				r = still_wire(bufs[i]);
				t.wire_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - w0;
				if (r > 0) {
					wired++;
				} else if (r < 0 && wire_e == 0) {
					wire_e = -r;
				}
			}
			/* a buffer wired before was touched when it was wired */
			if (r != 0) {
				touch_buffer(bufs[i], &t);
			}
			CVPixelBufferUnlockBaseAddress(bufs[i], 0);
		}
		pthread_mutex_lock(&s->lock);
		if (out->early == pool) {
			out->early_made = i + 1;
		}
		taken = taken || out->own_pool == pool;
		/* the stream stopped, or own_pool let it go for another size: the rest are not made ready */
		gone = out->early != pool && out->own_pool != pool;
		pthread_mutex_unlock(&s->lock);
		if (gone) {
			break;
		}
	}
	for (unsigned i = 0; i < made; i++) {
		CVPixelBufferRelease(bufs[i]);  /* back to the pool, which keeps it */
	}
	pthread_mutex_lock(&s->lock);
	taken = taken || out->own_pool == pool;
	still_ours = out->early == pool || out->own_pool == pool;
	out->early_busy = false;
	pthread_mutex_unlock(&s->lock);
	atomic_store(&still_early_short, kept && still_ours && !taken && made < OCF_STILL_EARLY_BUFFERS ? bytes_one : 0);
	vm_note_now(&after);
	vm_note_text(vm, sizeof(vm), &before, &after);
	if (kept && made < OCF_STILL_EARLY_BUFFERS) {
		snprintf(room_said, sizeof(room_said), " (the guest's free memory %llu MiB at the start and %llu MiB file-backed, %u "
		    "held above %llu MiB free: the rest one a second while the free queue is at its target and the compressor "
		    "quiet, else at the shutter)", (unsigned long long)(before.free >> 20), (unsigned long long)(before.file >> 20),
		    want, (unsigned long long)(OCF_MAKE_HEADROOM >> 20));
	}
	oneios_camera_say("stream %s: the photograph's buffers made before the shutter%s: %u of %u of %dx%d '%c%c%c%c' (%u new, "
	    "%.1f MiB, %s) in %.0f ms on the maker queue%s (made %.1f ms, wiring %.1f ms, touched %.1f ms in %u bands)%s; %s",
	    s->camera->name, j->top_up ? ", topped up" : "", made, OCF_STILL_EARLY_BUFFERS, j->w, j->h, (char)(j->pf >> 24),
	    (char)(j->pf >> 16), (char)(j->pf >> 8), (char)j->pf, made > have ? made - have : 0, (double)bytes / 1048576.0,
	    !wire_on() ? "touched, not wired" : wire_e != 0 ? strerror(wire_e) : wired == made - have ? "wired" : "wired in part",
	    (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from) / 1e6, room_said, (double)make_ns / 1e6,
	    (double)t.wire_ns / 1e6, (double)t.touch_ns / 1e6, t.touch_bands,
	    !kept ? ": NOT kept (the stream stopped or a pool of ours was there)" : !still_ours ? ": let go meanwhile (the stream "
	    "stopped, or the photograph is of another size)" : taken ? ": the photograph took the pool meanwhile" : "", vm);
	if (pool != NULL) {
		CVPixelBufferPoolRelease(pool);
	}
	CFRelease(j->o);
	free(j);
}

/*
 * On the hub once a second after still_early_ask (no lock held): a pool made before the shutter that the guest's memory
 * left short (still_early_short) gets the rest, while no photograph has taken it (own_pool, still_share_take: the
 * photograph makes its own rest then): all the free memory holds above OCF_MAKE_HEADROOM, else one buffer a look while
 * the compressor is quiet and the file-backed memory holds it (ocf_top_up_count, zm120: the free memory was never
 * back in the 50 s to the first shutter and 3 of 4 were made at it). One vm look a second only while a pool is short.
 */
static void
still_early_top_up(void)
{
	uint64_t one = atomic_load(&still_early_short);
	struct still_early_job *j = NULL;
	struct vm_note room;
	static uint64_t compressions_before;     /* the hub's thread alone */
	uint64_t compressed;

	if (one == 0 || !still_early_on()) {
		compressions_before = 0;
		return;
	}
	vm_note_now(&room);
	if (!room.ok) {
		return;
	}
	/* the pages the compressor took since the look a second ago (the first look of a short pool: not known, none made) */
	compressed = compressions_before == 0 ? UINT64_MAX : room.compressions - compressions_before;
	compressions_before = room.compressions != 0 ? room.compressions : 1;
	if (ocf_top_up_count(0, room.free, room.file, compressed, one) == 0) {
		return;
	}
	pthread_mutex_lock(&members_lock);
	for (unsigned i = 0; i < n_members && j == NULL; i++) {
		struct stream *s = stream_of(members[i]);
		struct output *out = &s->out[2];
		CVPixelBufferPoolRef pool = NULL;
		bool taken = false;

		pthread_mutex_lock(&s->lock);
		if (out->early != NULL && !out->early_busy && out->early_made < OCF_STILL_EARLY_BUFFERS &&
		    atomic_load(&s->graph_running)) {
			pool = out->early;
		}
		pthread_mutex_unlock(&s->lock);
		for (unsigned k = 0; pool != NULL && k < n_members && !taken; k++) {
			struct stream *o = stream_of(members[k]);

			pthread_mutex_lock(&o->lock);
			taken = o->out[2].own_pool == pool;
			pthread_mutex_unlock(&o->lock);
		}
		if (pool == NULL || taken) {
			continue;
		}
		pthread_mutex_lock(&s->lock);
		if (out->early == pool && !out->early_busy && (j = calloc(1, sizeof(*j))) != NULL) {
			j->o = (CMBaseObjRef)CFRetain(members[i]);
			j->w = out->early_w, j->h = out->early_h, j->pf = out->early_pf;
			j->gen = out->early_gen;
			j->top_up = true;
			j->compressed = compressed;
			out->early_busy = true;
		}
		pthread_mutex_unlock(&s->lock);
	}
	pthread_mutex_unlock(&members_lock);
	if (j == NULL) {
		atomic_store(&still_early_short, 0);    /* taken, let go or being made: nothing to top up */
		return;
	}
	atomic_store(&still_early_short, 0);            /* the job says it again if still short */
	dispatch_async_f(maker_queue(), j, still_early_run);
}

/* On the hub, OCF_STILL_EARLY_AFTER frames after its start (no lock held): one stream's photograph buffers asked. */
static void
still_early_ask(void)
{
	CMBaseObjRef master;
	struct still_early_job *j = NULL;
	unsigned looked = 0;

	if (!still_early_on()) {
		return;
	}
	pthread_mutex_lock(&members_lock);
	master = atomic_load(&lens_master);
	/* the master first, then the other members */
	for (unsigned pass = 0; pass < 2 && j == NULL; pass++) {
		for (unsigned i = 0; i < n_members && j == NULL; i++) {
			CMBaseObjRef o = members[i];
			struct stream *s;
			struct output *out;
			int w = 0, h = 0;
			uint32_t pf = 0;

			if ((pass == 0) != (o == master)) {
				continue;
			}
			s = stream_of(o);
			out = &s->out[2];
			looked++;
			pthread_mutex_lock(&s->lock);
			if (!out->early_asked && atomic_load(&s->graph_running) && still_size(s, out, &w, &h, &pf) != NULL &&
			    ocf_still_early_want(out->enabled, out->handler != NULL, (uint32_t)(w & ~1), (uint32_t)(h & ~1), pf,
			    out->early != NULL || (out->own_pool != NULL && out->own_still)) &&
			    (j = calloc(1, sizeof(*j))) != NULL) {
				j->o = (CMBaseObjRef)CFRetain(o);
				j->w = w & ~1, j->h = h & ~1, j->pf = pf;
				j->gen = out->early_gen;
				out->early_asked = true;
				out->early_busy = true;
			}
			pthread_mutex_unlock(&s->lock);
		}
	}
	pthread_mutex_unlock(&members_lock);
	if (j == NULL) {
		oneios_camera_say("hub: the photograph's buffers not made before the shutter: none of %u streams has an enabled "
		    "StillImage output with a handler and CMCapture's still pool record in a format the plug-in fills (a video "
		    "graph), or its pool is made", looked);
		return;
	}
	dispatch_async_f(maker_queue(), j, still_early_run);
}

/*
 * Lens switches (2026-12-11; README "Lens switches"; ocf_lens_warm_count). The back lenses are one camera of the phone,
 * so a switch is Samsung's own inside one stream and the hub's next frame goes to the new master at once (zm66: the
 * telephoto's first frame 36 ms after the tap on 4). What took the time was that lens's preview pool, filled for the
 * first time: 9 new graph buffers, each faulted in and wired on the hub (about 60 ms a buffer in zm66's window), a
 * frame handed out in up to 112.9 ms. Now, OCF_LENS_WARM_AFTER hub frames after the start and then once a second for
 * a new graph's pools, each lens of the group that is not given every frame and whose PrimaryScaler pool is not the
 * master's (the ultra-wide fills the wide's pool in a photo graph) gets its pool's MinimumBufferCount buffers made and
 * wired on the maker queue, as many as the guest's free memory leaves OCF_MAKE_HEADROOM for, and noted as seen by its
 * output (they are not "new graph buffers" when filled). A lens's preview buffers stay wired while their pool keeps
 * them (wire_sweep looks each up again WIRED_IDLE_FRAMES later), so a switch back finds them in too; they go when the
 * pool frees them (a new graph) or the hub's frames stop. Memory: a 2304x1650 '420f' telephoto pool of 6 is 33 MiB
 * wired, which before became wired at the first switch to it and was let go 30 s unfilled. Lines: `hub: CAMERA
 * PrimaryScaler: warmed for a lens switch: ...` when made, and at each switch (a lasting tool, ocf_switch) `hub (camera
 * N): lens switch to CAMERA: ...`. Boot argument oneios-camera-lens-warm=0: nothing warmed, a lens's buffers unwired 30 s
 * unfilled (as before; the switch line stays).
 */

static bool
lens_warm_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-lens-warm=0");
		oneios_camera_say(on ? "lens: the other lenses' preview buffers are made and wired ahead on the maker queue and a "
		                       "lens's stay wired while its pool keeps them (oneios-camera-lens-warm=0: made at the switch)" :
		                       "oneios-camera-lens-warm=0: a lens's preview buffers are made and wired at its first frames "
		                       "after a switch and let go 30 s unfilled (as before)");
	}
	return on != 0;
}

/* Called with s->lock held: ID among the output's seen surfaces (note_surface), not counted as a new buffer. */
static void
seen_add_locked(struct output *out, uint32_t id)
{
	for (unsigned i = 0; i < 64; i++) {
		if (out->seen_surfaces[i] == id) {
			return;
		}
	}
	out->seen_surfaces[out->seen_next++ % 64] = id;
}

struct lens_warm_job {
	CMBaseObjRef o;                 /* retained: its stream's storage stays while the job runs */
	CVPixelBufferPoolRef pool;      /* retained: the lens's PrimaryScaler pool (the graph's) */
	unsigned gen;                   /* the output's let_go count when asked: a new configuration ends the job */
	unsigned add;                   /* nonzero: the buffers a lens merged ahead adds to the group's one pool (lens_share_fill_run) */
};

/* On the maker queue: the buffers the group's one pool lacks for its bound (lens_share_topup), made, wired, noted as the
 * group's and given back. At most SHARE_FILL_HOLD held at once (the pool's idle ones come first). */
#define SHARE_FILL_HOLD 48u
static void
lens_share_fill_run(struct lens_warm_job *j)
{
	struct stream *s = stream_of(j->o);
	unsigned bound = 0, held = 0, fresh = 0, wired_now = 0;
	CVReturn rc = kCVReturnSuccess;
	CVPixelBufferPoolRef pool = lens_share_pool_now(&bound);
	CFDictionaryRef aux = pool != NULL ? pool_bound_aux(bound) : NULL;
	CVPixelBufferRef bufs[SHARE_FILL_HOLD] = { NULL };
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), bytes = 0;
	struct vm_note before, after;
	char vm[256], why[160] = "";

	vm_note_now(&before);
	while (aux != NULL && fresh < j->add && held < SHARE_FILL_HOLD && held < bound) {
		IOSurfaceRef surface;

		rc = CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(NULL, pool, aux, &bufs[held]);
		if (rc != kCVReturnSuccess || bufs[held] == NULL) {
			bufs[held] = NULL;
			break;
		}
		surface = CVPixelBufferGetIOSurface(bufs[held]);
		if (surface == NULL || !lens_share_note(IOSurfaceGetID(surface))) {
			held++;
			continue;       /* one the group filled before (idle in the pool) */
		}
		fresh++;
		bytes += IOSurfaceGetAllocSize(surface);
		if (CVPixelBufferLockBaseAddress(bufs[held], 0) == kCVReturnSuccess) {
			if (wire_keep_as(bufs[held], true) > 0) {
				wired_now++;
			}
			CVPixelBufferUnlockBaseAddress(bufs[held], 0);
		}
		held++;
	}
	for (unsigned i = 0; i < held; i++) {
		CVPixelBufferRelease(bufs[i]);  /* back to the group's pool, which keeps it (MaximumBufferAge 0) */
	}
	/*
	 * zm110 (camera-lens8): "10 of 13 buffers made (the pool's bound 22 ...; the pool gave no more)": the pool answered
	 * its threshold, so every buffer it has was out (the graph's and these), and it had its bound 22: 3 more than
	 * lens_share_note had counted. Said so now, and the count set to the bound (nothing asked again for it).
	 */
	if (pool != NULL && (rc == kCVReturnWouldExceedAllocationThreshold || held >= bound)) {
		lens_share_at_bound(pool, bound);
		snprintf(why, sizeof(why), " (the pool at its bound %u: these %u and the %u the graph held%s)", bound, held,
		    bound > held ? bound - held : 0, fresh < j->add ? "; it had more than counted, none left to make" : "");
	} else if (pool != NULL && fresh < j->add) {
		snprintf(why, sizeof(why), " (the pool gave no more: CVReturn %d; the rest made when used)", (int)rc);
	}
	vm_note_now(&after);
	vm_note_text(vm, sizeof(vm), &before, &after);
	oneios_camera_say("hub: lens: the group's one preview pool made ahead to its bound (asked on %s's frames): %u of %u "
	    "buffers made (the pool's bound %u; %.1f MiB, %u wired) in %.0f ms on the maker queue%s; %s",
	    s->camera->name, fresh, j->add, bound, (double)bytes / 1048576.0, wired_now,
	    (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from) / 1e6, pool == NULL ? " (the group's pool went meanwhile)" :
	    why, vm);
	if (pool != NULL) {
		CVPixelBufferPoolRelease(pool);
	}
	CFRelease(j->o);
	free(j);
}

/* On the maker queue: a lens's preview buffers made (within its pool's bound), wired, noted as seen and given back. */
static void
lens_warm_run(void *context)
{
	struct lens_warm_job *j = context;

	if (j->add != 0) {
		lens_share_fill_run(j);
		return;
	}
	struct stream *s = stream_of(j->o);
	struct output *out = &s->out[0];
	uint64_t from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), each;
	CFDictionaryRef attrs = CVPixelBufferPoolGetPixelBufferAttributes(j->pool);
	unsigned bound = pool_bound_of(j->pool), minimum = bound >= OCP_HELD ? bound - OCP_HELD : 0;
	unsigned cap = minimum < OCF_LENS_WARM_MAX ? minimum : OCF_LENS_WARM_MAX;
	CFDictionaryRef aux = pool_bound_aux(bound);
	CVPixelBufferRef bufs[OCF_LENS_WARM_MAX] = { NULL };
	struct vm_note before, after;
	unsigned want, made = 0, wired_now = 0, w = 0, h = 0;
	uint32_t pf = 0;
	size_t bytes = 0;
	bool current = true;
	char vm[256];

	if (attrs != NULL) {
		CFTypeRef v = CFDictionaryGetValue(attrs, kCVPixelBufferPixelFormatTypeKey);

		if (v != NULL && CFGetTypeID(v) == CFArrayGetTypeID()) {
			v = CFArrayGetCount(v) > 0 ? CFArrayGetValueAtIndex(v, 0) : NULL;
		}
		w = (unsigned)number_of(CFDictionaryGetValue(attrs, kCVPixelBufferWidthKey), 0);
		h = (unsigned)number_of(CFDictionaryGetValue(attrs, kCVPixelBufferHeightKey), 0);
		pf = (uint32_t)number_of(v, 0);
	}
	each = ocf_pixel_bytes(w, h, pf);
	vm_note_now(&before);
	want = aux != NULL ? ocf_lens_warm_count(minimum, before.ok ? before.free : 0, each) : 0;
	for (unsigned i = 0; i < want && current; i++) {
		IOSurfaceRef surface;

		/* all held until the end, so the pool gives as many distinct buffers; within its bound (the hub's own call) */
		if (CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(NULL, j->pool, aux, &bufs[i]) != kCVReturnSuccess ||
		    bufs[i] == NULL) {
			bufs[i] = NULL;
			break;
		}
		made++;
		surface = CVPixelBufferGetIOSurface(bufs[i]);
		bytes += surface != NULL ? IOSurfaceGetAllocSize(surface) : 0;
		if (CVPixelBufferLockBaseAddress(bufs[i], 0) == kCVReturnSuccess) {
			if (wire_keep_as(bufs[i], true) > 0) {
				wired_now++;
			}
			CVPixelBufferUnlockBaseAddress(bufs[i], 0);
		}
		pthread_mutex_lock(&s->lock);
		current = out->reserve_gen == j->gen;
		if (current && surface != NULL) {
			seen_add_locked(out, IOSurfaceGetID(surface));
		}
		pthread_mutex_unlock(&s->lock);
	}
	for (unsigned i = 0; i < made; i++) {
		CVPixelBufferRelease(bufs[i]);  /* back to the graph's pool, which keeps it (MaximumBufferAge 0) */
	}
	vm_note_now(&after);
	vm_note_text(vm, sizeof(vm), &before, &after);
	oneios_camera_say("hub: %s PrimaryScaler: warmed for a lens switch: %u of %u buffers of %ux%u '%c%c%c%c' (%.1f MiB, %u "
	    "wired now, the rest wired before) in %.0f ms on the maker queue%s; %s", s->camera->name, made, cap, w, h,
	    (char)(pf >> 24), (char)(pf >> 16), (char)(pf >> 8), (char)pf, (double)bytes / 1048576.0, wired_now,
	    (double)(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - from) / 1e6,
	    !current ? " (the output changed meanwhile: the rest not made)" : want < cap ? " (the guest's free memory leaves "
	    "room for no more: the rest made at the switch)" : made < want ? " (its pool gave no more)" : "", vm);
	CVPixelBufferPoolRelease(j->pool);
	CFRelease(j->o);
	free(j);
}

/* On the hub, no lock held: the lenses of the group whose preview pools are not warmed yet, asked of the maker queue.
 * The lens given every frame (the master, else the lens in use) and a pool it fills are only marked (the hub fills
 * them). */
static void
lens_warm_ask(void)
{
	struct lens_warm_job *jobs[MAX_STREAMS + 1];
	CFTypeRef pools[MAX_STREAMS + 1];
	unsigned n_jobs = 0, n_pools = 0;
	CMBaseObjRef primary = NULL;

	if (!lens_warm_on() || !wire_on()) {
		return;
	}
	pthread_mutex_lock(&members_lock);
	if (n_members < 2) {
		pthread_mutex_unlock(&members_lock);
		return;
	}
	primary = atomic_load(&lens_master);
	for (unsigned i = 0; i < n_members && primary == NULL; i++) {
		if (stream_of(members[i])->camera->lens == lens_in_use()) {
			primary = members[i];
		}
	}
	/* the primary first: its pool is never warmed (the hub fills it) */
	for (unsigned pass = 0; pass < 2; pass++) {
		for (unsigned i = 0; i < n_members; i++) {
			struct stream *s = stream_of(members[i]);
			struct output *out = &s->out[0];
			CFTypeRef pool;
			bool seen = false;

			if ((pass == 0) != (members[i] == primary) || s->camera->lens == LENS_NONE) {
				continue;
			}
			pthread_mutex_lock(&s->lock);
			pool = out->config != NULL ? CFDictionaryGetValue(out->config, CFSTR("BufferPool")) : NULL;
			/* zm106: the telephoto, the third lens at 1x (no streaming outputs: not enabled, no handler), was merged only
			 * at its switch; its pool's shape is enough to count it (lens_share_topup then makes what the bound adds) */
			if (pass == 1 && pool != NULL && CFGetTypeID(pool) == CVPixelBufferPoolGetTypeID() && lens_share_on() &&
			    pool_bound_on()) {
				uint32_t mw, mh, mpf;
				unsigned mbound;

				pool_shape((CVPixelBufferPoolRef)pool, &mw, &mh, &mpf, &mbound);
				if (lens_share_covers(mw, mh, mpf, mbound)) {
					(void)lens_share_merge_ahead(s, pool, mw, mh, mpf, mbound);
				}
			}
			if (out->warm_asked || pool == NULL || CFGetTypeID(pool) != CVPixelBufferPoolGetTypeID() || !out->enabled ||
			    out->handler == NULL) {
				pthread_mutex_unlock(&s->lock);
				continue;       /* asked, or no pool or handler yet: looked at again in a second */
			}
			out->warm_asked = true;
			for (unsigned k = 0; k < n_pools; k++) {
				seen = seen || pools[k] == pool;
			}
			if (!seen) {
				pools[n_pools++] = pool;
			}
			if (pass == 1 && lens_share_on() && pool_bound_on()) {
				uint32_t pw, ph, ppf;
				unsigned pbound;

				/* filled from the group's one pool at the switch: nothing of its own to warm (zm95); merged now and
				 * the buffers its bound adds made ahead (zm97: at the switch, 12 new buffers on the hub), also for
				 * a lens whose graph pool another lens has (zm98: the ultra-wide's is the wide's) */
				pool_shape((CVPixelBufferPoolRef)pool, &pw, &ph, &ppf, &pbound);
				seen = seen || lens_share_covers(pw, ph, ppf, pbound);      /* merged above */
			}
			if (pass == 1 && !seen && pool_bound_of((CVPixelBufferPoolRef)pool) > 0 &&
			    (jobs[n_jobs] = calloc(1, sizeof(*jobs[n_jobs]))) != NULL) {
				jobs[n_jobs]->o = (CMBaseObjRef)CFRetain(members[i]);
				jobs[n_jobs]->pool = CVPixelBufferPoolRetain((CVPixelBufferPoolRef)pool);
				jobs[n_jobs]->gen = out->reserve_gen;
				n_jobs++;
			}
			pthread_mutex_unlock(&s->lock);
		}
	}
	/* the group's one pool made to its bound ahead (lens_share_topup), on the maker queue after the lenses' own */
	if (primary != NULL && lens_share_on() && pool_bound_on() && n_jobs <= MAX_STREAMS) {
		unsigned add = lens_share_topup();

		if (add != 0 && (jobs[n_jobs] = calloc(1, sizeof(*jobs[n_jobs]))) != NULL) {
			jobs[n_jobs]->o = (CMBaseObjRef)CFRetain(primary);
			jobs[n_jobs]->gen = stream_of(primary)->out[0].reserve_gen;
			jobs[n_jobs]->add = add;
			n_jobs++;
		}
	}
	pthread_mutex_unlock(&members_lock);
	for (unsigned k = 0; k < n_jobs; k++) {
		dispatch_async_f(maker_queue(), jobs[k], lens_warm_run);
	}
}

/*
 * On the hub: a lens switch's frames (ocf_switch), said once its window is complete: until the preview is steady
 * (OCF_SWITCH_STEADY frames in a row in time) or 10 s. The owner's bar (2026-12-11): no frame dropped and every frame in
 * time at every switch, every time; the line says what a boot needs to prove it or name the cause: the frames dropped
 * for want of a buffer and the output and pool that had none, the worst hand-out split into the members' lock, the
 * scaling and the graph's handler, the longest gap between two frames handed out (the preview's own interval), the
 * Metal allocations made in the process meanwhile (oneios_camera_metal_allocs: the new master's nodes making theirs),
 * and the guest's free memory at the switch and its lowest in the window (every OCF_SWITCH_VM_EVERY frames: a
 * host_statistics64 call). The display's own intervals are xnuhost's `frame: camera switch` line.
 */
#define OCF_SWITCH_VM_EVERY 10u
void oneios_camera_metal_allocs(uint64_t *n, uint64_t *ns, uint64_t *max_ns);       /* OneiOSInference.c */

struct hub_parts {
	uint64_t lock_ns, scale_ns, handler_ns;
	uint64_t buffer_ns, touch_ns;   /* of scale_ns: the buffer's lock and wiring, its pages' first touches */
	uint64_t stop_ns;               /* the longest 16 rows of its scaling (oneios_camera_scale_stop_ns) */
};

struct hub_switch {
	struct ocf_switch w;
	const char *to;
	uint64_t drops, fresh, faults, allocs, alloc_ns, free_at, free_min, compressions;
	uint64_t sensor_last_ns, sensor_gap_max_ns;     /* the sensor's own times (the host's frame header), 0: none */
	uint64_t copies;                                /* cover_copies_total at the switch (hub_cover_read) */
	uint64_t fresh_stream, fresh_reserve, fresh_still;      /* hub_new_*_total at the switch */
	uint64_t fresh_still_cold;
	uint64_t zooms;                                 /* zoom_sends_total at the switch (zoom_send_max_ns cleared) */
	struct hub_parts worst;
	bool vm_ok;
};

static void
hub_switch_note(struct hub_switch *sw, uint32_t role, uint64_t given_from, uint64_t now, const struct hub_parts *parts,
    const struct oneios_camera_frame *f)
{
	uint64_t at = atomic_exchange(&lens_switch_ns, 0), drops, fresh, unused;
	uint64_t sensor_ns = f != NULL ? (uint64_t)f->host_time_hi << 32 | f->host_time_lo : 0, sensor_iv;
	unsigned late_before;
	bool done;
	struct vm_note vm;

	if (at != 0) {
		CMBaseObjRef master = atomic_load(&lens_master);

		ocf_switch_begin(&sw->w, at);
		atomic_store(&lens_switch_open_ns, at);        /* no Live Photo reserve made meanwhile (live_reserve_ask_locked) */
		sw->to = master != NULL ? stream_of(master)->camera->name : "?";
		if (atomic_exchange(&lens_switch_by_zoom, false)) {
			snprintf(lens_switch_by_zoom_name, sizeof(lens_switch_by_zoom_name), "%s, the HAL's camera at %.2fx", sw->to,
			    atomic_load(&lens_zoom_milli) / 1000.0);
			sw->to = lens_switch_by_zoom_name;
		}
		sw->drops = atomic_load(&hub_no_buffer_total), sw->fresh = atomic_load(&hub_new_total);
		sw->faults = task_faults();
		oneios_camera_metal_allocs(&sw->allocs, &sw->alloc_ns, &unused);
		memset(&sw->worst, 0, sizeof(sw->worst));
		hub_dry[0] = '\0';
		vm_note_now(&vm);
		sw->vm_ok = vm.ok, sw->free_at = sw->free_min = vm.free, sw->compressions = vm.compressions;
		sw->sensor_last_ns = sensor_ns, sw->sensor_gap_max_ns = 0;
		sw->copies = atomic_load(&cover_copies_total);
		sw->fresh_stream = atomic_load(&hub_new_stream_total);
		sw->fresh_reserve = atomic_load(&hub_new_reserve_total);
		sw->fresh_still = atomic_load(&hub_new_still_total);
		sw->fresh_still_cold = atomic_load(&hub_new_still_cold_total);
		sw->zooms = atomic_load(&zoom_sends_total);
		atomic_store(&zoom_send_max_ns, 0);
		return;         /* this frame was handed out before the switch was seen: the window starts with the next */
	}
	if (sw->w.at_ns == 0) {
		return;
	}
	/* the sensor's own interval: a gap there is the host's (the HAL changing lenses), not the guest's */
	sensor_iv = sensor_ns != 0 && sw->sensor_last_ns != 0 && sensor_ns > sw->sensor_last_ns ? sensor_ns - sw->sensor_last_ns : 0;
	if (sensor_iv > sw->sensor_gap_max_ns) {
		sw->sensor_gap_max_ns = sensor_iv;
	}
	sw->sensor_last_ns = sensor_ns;
	drops = atomic_load(&hub_no_buffer_total), fresh = atomic_load(&hub_new_total);
	if (now - given_from > sw->w.max_ns) {
		sw->worst = *parts;
	}
	if (sw->vm_ok && sw->w.frames % OCF_SWITCH_VM_EVERY == 0) {
		vm_note_now(&vm);
		if (vm.ok && vm.free < sw->free_min) {
			sw->free_min = vm.free;
		}
	}
	late_before = sw->w.n_late;
	done = ocf_switch_frame(&sw->w, given_from, now, (uint32_t)(drops - sw->drops), (uint32_t)(fresh - sw->fresh));
	if (sw->w.n_late > late_before) {
		sw->w.late[sw->w.n_late - 1].sensor_ms = (uint16_t)(sensor_iv / 1000000u < 65535u ? sensor_iv / 1000000u : 65535u);
	}
	if (done) {
		uint64_t faults = task_faults(), span = now - sw->w.at_ns, allocs, alloc_ns, alloc_max;

		atomic_store(&lens_switch_open_ns, 0);
		char steady[48], dry[112] = "", mem[160] = "", sensor[64] = "", cov[80];

		oneios_camera_metal_allocs(&allocs, &alloc_ns, &alloc_max);
		if (sw->sensor_gap_max_ns != 0) {
			snprintf(sensor, sizeof(sensor), " (the sensor's own times: %.1f ms)", (double)sw->sensor_gap_max_ns / 1e6);
		}
		snprintf(cov, sizeof(cov), "; %llu copies of the last frame handed out (the cover)",
		    (unsigned long long)(atomic_load(&cover_copies_total) - sw->copies));
		if (sw->w.steady) {
			snprintf(steady, sizeof(steady), "steady from %.0f ms", (double)sw->w.steady_ns / 1e6);
		} else {
			snprintf(steady, sizeof(steady), "not steady in %u frames", sw->w.frames);
		}
		if (sw->w.drops != 0 && hub_dry[0] != '\0') {
			snprintf(dry, sizeof(dry), " (the last by %s)", hub_dry);
		}
		if (sw->vm_ok) {
			vm_note_now(&vm);
			snprintf(mem, sizeof(mem), "; the guest's free memory %llu MiB at the switch, %llu MiB at the lowest, %llu "
			    "pages compressed meanwhile", (unsigned long long)(sw->free_at >> 20),
			    (unsigned long long)(sw->free_min >> 20),
			    vm.ok && vm.compressions >= sw->compressions ? (unsigned long long)(vm.compressions - sw->compressions) :
			    0ull);
		}
		/* in two lines: iOS's log cuts a line near 1 KiB, and zm99's lost its memory part */
		oneios_camera_say("hub (camera %u): lens switch to %s: %u frames dropped for want of a buffer%s, %u late or "
		    "after a gap over %.0f ms; the first frame given %.0f ms after it, %u frames in %.0f ms (%.1f fps), %s; the "
		    "worst hand-out %.1f ms (the members' lock %.1f, scaling %.1f: the buffer's lock and wiring %.1f and its pages' "
		    "first touches %.1f of it, its longest 16 rows %.1f, the graph's handler %.1f), the longest gap "
		    "between two frames %.1f ms%s%s",
		    role, sw->to, sw->w.drops, dry, sw->w.slow, (double)OCF_SWITCH_GAP_NS / 1e6, (double)sw->w.first_ns / 1e6,
		    sw->w.frames, (double)span / 1e6, span ? (double)sw->w.frames * 1e9 / (double)span : 0.0, steady,
		    (double)sw->w.max_ns / 1e6, (double)sw->worst.lock_ns / 1e6, (double)sw->worst.scale_ns / 1e6,
		    (double)sw->worst.buffer_ns / 1e6, (double)sw->worst.touch_ns / 1e6, (double)sw->worst.stop_ns / 1e6,
		    (double)sw->worst.handler_ns / 1e6, (double)sw->w.gap_max_ns / 1e6, sensor, cov);
		oneios_camera_say("hub (camera %u): lens switch to %s, its cost: %u new graph buffers (%llu the streaming outputs', "
		    "%llu the Live Photo reserve's, %llu photographs', %llu of them wired at the shutter, the rest made and wired "
		    "before it), %.0f page faults a frame; "
		    "Metal allocations meanwhile %llu in %.0f ms (the longest %.1f ms)%s; zoom sends to the host %llu (the "
		    "slowest %.1f ms); the lenses' preview buffers %s", role,
		    sw->to, sw->w.fresh, (unsigned long long)(atomic_load(&hub_new_stream_total) - sw->fresh_stream),
		    (unsigned long long)(atomic_load(&hub_new_reserve_total) - sw->fresh_reserve),
		    (unsigned long long)(atomic_load(&hub_new_still_total) - sw->fresh_still),
		    (unsigned long long)(atomic_load(&hub_new_still_cold_total) - sw->fresh_still_cold),
		    faults >= sw->faults ? (double)(faults - sw->faults) / (double)sw->w.frames : 0.0,
		    (unsigned long long)(allocs - sw->allocs), (double)(alloc_ns - sw->alloc_ns) / 1e6, (double)alloc_max / 1e6,
		    mem, (unsigned long long)(atomic_load(&zoom_sends_total) - sw->zooms),
		    (double)atomic_load(&zoom_send_max_ns) / 1e6,
		    lens_share_on() && pool_bound_on() ? "from the group's one pool, the others merged and made ahead" :
		    lens_warm_on() && wire_on() ? "warmed ahead" : "not warmed (oneios-camera-lens-warm=0)");
		if (sw->w.n_late != 0) {
			char late[OCF_SWITCH_LATE * 64];
			size_t at = 0;

			late[0] = '\0';
			for (unsigned k = 0; k < sw->w.n_late && at < sizeof(late); k++) {
				const struct ocf_switch_late *l = &sw->w.late[k];
				int n = snprintf(late + at, sizeof(late) - at, "%s%u ms (gap %u, hand-out %u, sensor %u, %u dropped)",
				    k ? "; " : "", l->at_ms, l->gap_ms, l->took_ms, l->sensor_ms, l->drops);

				at += n > 0 ? (size_t)n : 0;
			}
			/* a third line: when each late frame came (the first OCF_SWITCH_LATE), against the sensor's own interval */
			oneios_camera_say("hub (camera %u): lens switch to %s, its late frames (%u, the first %u): %s", role, sw->to,
			    sw->w.slow, sw->w.n_late, late);
		}
		lens_trace_say(role, sw->to);   /* a fourth: what it showed, frame by frame */
		sw->w.at_ns = 0;
	}
	sw->drops = drops, sw->fresh = fresh;
}

/* On the still queue: a still given to the members it was handed for that are still members. */
static void
still_run(void *context)
{
	struct still_job *j = context;
	struct still_times t = { .wired = 2 };
	uint64_t start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	unsigned given = 0;

	pthread_mutex_lock(&still_give_lock);
	still_meta = j->meta;
	atomic_store(&still_meta_for, &j->header);
	for (unsigned i = 0; i < j->n; i++) {
		CMBaseObjRef o = j->members[i];
		struct stream *s = stream_of(o);
		bool member = false;

		pthread_mutex_lock(&members_lock);
		for (unsigned k = 0; k < n_members && !member; k++) {
			member = members[k] == o;
		}
		pthread_mutex_unlock(&members_lock);
		if (member) {
			struct give_how how = { .still_ok = true, .lane_still = true, .expect = true, .sequence = j->sequence[i],
				.pts_units = j->pts[i], .t = &t };

			still_buffer_ahead(s, &t);
			given += give_frame(o, &j->header, j->picture, &how) ? 1 : 0;
		}
		pthread_mutex_lock(&s->lock);
		if (s->lane_inflight > 0) {
			s->lane_inflight--;
		}
		pthread_mutex_unlock(&s->lock);
	}
	atomic_store(&still_meta_for, NULL);
	pthread_mutex_unlock(&still_give_lock);
	pthread_mutex_lock(&still_slots_lock);
	ocf_still_slot_give_back(&still_slots, j->slot);
	pthread_mutex_unlock(&still_slots_lock);
	still_say(j->role, j->tag, j->came_ns, j->copy_ns, j->handed_ns, start, &t, given, j->came_tick, "on the still queue");
	/* outside still_give_lock: the last reference of a stream finalizes it, and its stop waits on that lock */
	for (unsigned i = 0; i < j->n; i++) {
		CFRelease(j->members[i]);
	}
	free(j);
}

/*
 * The hub, as a still of the still lane came (header and picture its read's): the still copied into a free slot and
 * handed to the still queue for the members that want one, or given here when no slot can take it. The photograph still
 * wanted after it (hub_photo_wanted_locked).
 */
static bool
still_hand_off(uint32_t role, uint32_t tag, const struct oneios_camera_frame *header, const uint8_t *picture, uint64_t came_ns,
    uint64_t tick)
{
	size_t bytes = (size_t)header->stride * (header->height * 3 / 2 - 1) + header->width;
	int slot = OCF_STILL_SLOT_NONE;
	uint8_t *dst = NULL;
	const char *why = "on the hub: oneios-camera-still-queue=0";
	struct still_job *j = NULL;
	bool wanted;

	if (still_queue_on()) {
		pthread_mutex_lock(&still_slots_lock);
		slot = ocf_still_slot_take(&still_slots, bytes);
		dst = slot >= 0 ? still_slot_base[slot] : NULL;
		why = !still_slots.ready ? "on the hub: no still slot made yet" : bytes > still_slots.bytes ?
		    "on the hub: a still larger than a slot" : "on the hub: every still slot in use";
		pthread_mutex_unlock(&still_slots_lock);
	}
	if (slot >= 0 && (dst == NULL || (j = calloc(1, sizeof(*j))) == NULL)) {
		pthread_mutex_lock(&still_slots_lock);
		ocf_still_slot_give_back(&still_slots, slot);
		pthread_mutex_unlock(&still_slots_lock);
		slot = OCF_STILL_SLOT_NONE;
		why = "on the hub: no memory for its job";
	}
	if (slot < 0) {
		/* given here, as before: the preview waits for it */
		struct still_times t = { .wired = 2 };
		struct give_how how = { .still_ok = true, .lane_still = true, .t = &t };
		uint64_t start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		unsigned given = 0;

		pthread_mutex_lock(&members_lock);
		for (unsigned i = 0; i < n_members; i++) {
			if (stream_wants_still(members[i])) {
				given += give_frame(members[i], header, picture, &how) ? 1 : 0;
			}
		}
		wanted = hub_photo_wanted_locked();
		pthread_mutex_unlock(&members_lock);
		still_say(role, tag, came_ns, 0, 0, start, &t, given, tick, why);
		return wanted;
	}
	{
		uint64_t copy_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		const struct oneios_camera_meta *m = frame_meta_of(header);

		memcpy(dst, picture, bytes);
		j->copy_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - copy_from;
		j->header = *header;
		if (m != NULL) {
			j->meta = *m;
		}
	}
	j->picture = dst, j->slot = slot, j->role = role, j->tag = tag, j->came_ns = came_ns, j->came_tick = tick;
	pthread_mutex_lock(&members_lock);
	for (unsigned i = 0; i < n_members && j->n < MAX_STREAMS; i++) {
		struct stream *s = stream_of(members[i]);
		unsigned next;
		bool take = false;

		pthread_mutex_lock(&s->lock);
		if (atomic_load(&s->graph_running) && ocf_still_lane_next(s->stills_wanted, s->lane_inflight, s->still_head, &next)) {
			j->sequence[j->n] = s->still_q[next].sequence;
			s->lane_inflight++;
			take = true;
		}
		pthread_mutex_unlock(&s->lock);
		if (take) {
			/* the still's time in order with the stream's frames (the hub's alone writes last_pts_units) */
			j->pts[j->n] = ocp_next_pts(header->time, mach_absolute_time(), &s->last_pts_units);
			j->members[j->n++] = (CMBaseObjRef)CFRetain(members[i]);
		}
	}
	wanted = hub_photo_wanted_locked();
	pthread_mutex_unlock(&members_lock);
	if (j->n == 0) {
		pthread_mutex_lock(&still_slots_lock);
		ocf_still_slot_give_back(&still_slots, slot);
		pthread_mutex_unlock(&still_slots_lock);
		free(j);
		oneios_camera_say("hub (camera %u): still %u came while no member waits for one: dropped", role, tag);
		return wanted;
	}
	j->handed_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	dispatch_async_f(still_queue_get(), j, still_run);
	return wanted;
}

/*
 * Who runs while the graph gives no buffer back (2026-12-11, zm114): a lasting tool. zm114's preview stopped for good
 * 2.9 s into the first telephoto switch: from 19:54:44 every frame of both streaming outputs was dropped for want of a
 * buffer (590-602 of 600 a 10 s, the group's one pool at its bound 18 and the reserve's 4 all with the graph), the
 * displayed frames were 0 fps, and cameracaptured sat at 108-111% CPU with the guest idle (all 125-145%): one thread
 * spinning in user space (11338 traps in 30 s), and nothing in the log said which. When a 10 s window dropped as many
 * output frames as it read (ocf_stall_report), the hub's line is followed by this process's threads: the STALL_SAY busiest over the next
 * second and those named or queued as the camera's (the hub, the JPEG lanes, CMCapture's graph queues), each with its
 * CPU share, name, dispatch queue label and stack (image+offset and the nearest exported symbol, for `oneios-tool sym`).
 * A thread is suspended only for its register read and frame walk (kernel reads of its stack, no lock of ours); at most
 * STALL_REPORTS a process, one every STALL_EVERY_NS. Boot argument oneios-camera-stall-threads=0: no such lines.
 */
#define STALL_THREADS  192
#define STALL_SAY      5
#define STALL_NAMED    8
#define STALL_DEPTH    12
#define STALL_REPORTS  6
#define STALL_EVERY_NS 30000000000ull
#define STALL_SPAN_NS  1000000000ull

struct stall_job {
	uint32_t role;
	uint64_t frames, dropped;
};

struct stall_seen {
	uint64_t tid, cpu_ns;
};

static bool
stall_read(uintptr_t at, void *into, size_t size)
{
	vm_size_t got = 0;

	return at != 0 && vm_read_overwrite(mach_task_self(), (vm_address_t)at, size, (vm_address_t)into, &got) == KERN_SUCCESS &&
	       got == size;
}

static bool
stall_thread(thread_act_t th, uint64_t *tid, uint64_t *cpu_ns, char *name, size_t name_size, uintptr_t *qaddr)
{
	thread_extended_info_data_t ext;
	thread_identifier_info_data_t ident;
	mach_msg_type_number_t count = THREAD_EXTENDED_INFO_COUNT;

	if (thread_info(th, THREAD_EXTENDED_INFO, (thread_info_t)&ext, &count) != KERN_SUCCESS) {
		return false;
	}
	*cpu_ns = ext.pth_user_time + ext.pth_system_time;
	if (name != NULL) {
		ext.pth_name[sizeof(ext.pth_name) - 1] = 0;
		snprintf(name, name_size, "%s", ext.pth_name);
	}
	count = THREAD_IDENTIFIER_INFO_COUNT;
	if (thread_info(th, THREAD_IDENTIFIER_INFO, (thread_info_t)&ident, &count) != KERN_SUCCESS) {
		return false;
	}
	*tid = ident.thread_id;
	if (qaddr != NULL) {
		*qaddr = (uintptr_t)ident.dispatch_qaddr;
	}
	return true;
}

/* The label of the dispatch queue a thread runs (QADDR: its slot of the current queue), read as a debugger does. */
static void
stall_queue_label(uintptr_t qaddr, char *label, size_t size)
{
	/* libdispatch's dispatch_queue_offsets, exported for debuggers: dqo_version, dqo_label (the label pointer's offset) */
	static _Atomic(const uint16_t *) offsets;
	static _Atomic bool looked;
	const uint16_t *o;
	uintptr_t queue = 0, text = 0;
	size_t n = 0;

	label[0] = 0;
	if (!atomic_exchange(&looked, true)) {
		atomic_store(&offsets, (const uint16_t *)dlsym(RTLD_DEFAULT, "dispatch_queue_offsets"));
	}
	o = atomic_load(&offsets);
	if (o == NULL || o[1] == 0 || !stall_read(qaddr, &queue, sizeof(queue)) || !stall_read(queue + o[1], &text, sizeof(text))) {
		return;
	}
	for (; n + 1 < size; n++) {
		char c;

		if (!stall_read(text + n, &c, 1) || c == 0) {
			break;
		}
		label[n] = c >= 0x20 && c < 0x7f ? c : '?';
	}
	label[n] = 0;
}

/* TH's program counter and return addresses (at most MAX), read with the thread suspended; 0 when not read, with the
 * call that refused and its answer in WHY (zm116: none of 7 was read, and the line did not say which call refused). */
static unsigned
stall_stack(thread_act_t th, uintptr_t *pcs, unsigned max, char *why, size_t why_size)
{
	unsigned n = 0;
	kern_return_t kr;

	snprintf(why, why_size, "no arm64 thread state here");
#if defined(__arm64__)
	arm_thread_state64_t ts;
	mach_msg_type_number_t count = ARM_THREAD_STATE64_COUNT;
	uintptr_t fp, lr, frame[2];

	if ((kr = thread_suspend(th)) != KERN_SUCCESS) {
		snprintf(why, why_size, "thread_suspend 0x%x", (unsigned)kr);
		return 0;
	}
	if ((kr = thread_get_state(th, ARM_THREAD_STATE64, (thread_state_t)&ts, &count)) != KERN_SUCCESS) {
		snprintf(why, why_size, "thread_get_state 0x%x, %u words", (unsigned)kr, (unsigned)count);
	} else {
#if __has_feature(ptrauth_calls)
		pcs[n++] = (uintptr_t)ptrauth_strip(ts.__opaque_pc, ptrauth_key_function_pointer);
		lr = (uintptr_t)ptrauth_strip(ts.__opaque_lr, ptrauth_key_function_pointer);
		fp = (uintptr_t)ptrauth_strip(ts.__opaque_fp, ptrauth_key_frame_pointer);
#else
		pcs[n++] = (uintptr_t)ts.__pc;
		lr = (uintptr_t)ts.__lr;
		fp = (uintptr_t)ts.__fp;
#endif
		if (n < max && lr != 0) {
			pcs[n++] = lr;          /* the caller, or a call's stale target in a function that kept a frame */
		}
		while (n < max && fp != 0 && (fp & 7) == 0 && stall_read(fp, frame, sizeof(frame))) {
			uintptr_t ret = frame[1];

#if __has_feature(ptrauth_calls)
			ret = (uintptr_t)ptrauth_strip((void *)ret, ptrauth_key_return_address);
#endif
			if (ret == 0 || frame[0] <= fp) {
				break;
			}
			if (ret != pcs[n - 1]) {
				pcs[n++] = ret;
			}
			fp = frame[0];
		}
	}
	(void)thread_resume(th);
#else
	(void)th;
	(void)pcs;
	(void)max;
	(void)kr;
#endif
	return n;
}

/* PCS as text: image+offset, with the nearest exported symbol when dyld knows one. */
static void
stall_stack_text(const uintptr_t *pcs, unsigned n, char *text, size_t size)
{
	size_t at = 0;

	text[0] = 0;
	for (unsigned i = 0; i < n && at + 96 < size; i++) {
		Dl_info info;
		const char *image = NULL;

		if (dladdr((const void *)pcs[i], &info) != 0 && info.dli_fname != NULL) {
			image = strrchr(info.dli_fname, '/');
			image = image != NULL ? image + 1 : info.dli_fname;
			at += (size_t)snprintf(text + at, size - at, "%s%s+0x%lx", i != 0 ? " < " : "", image,
			    (unsigned long)(pcs[i] - (uintptr_t)info.dli_fbase));
			if (info.dli_sname != NULL && at + 72 < size) {
				at += (size_t)snprintf(text + at, size - at, " (%.48s+%lu)", info.dli_sname,
				    (unsigned long)(pcs[i] - (uintptr_t)info.dli_saddr));
			}
		} else {
			at += (size_t)snprintf(text + at, size - at, "%s0x%lx", i != 0 ? " < " : "", (unsigned long)pcs[i]);
		}
		if (at >= size) {
			break;
		}
	}
}

static bool
stall_named(const char *name, const char *label)
{
	static const char *const marks[] = { "oneios", "Iris", "iris", "preview", "Preview", "bw.", "BW", "cameracapture" };

	for (size_t i = 0; i < sizeof(marks) / sizeof(marks[0]); i++) {
		if (strstr(name, marks[i]) != NULL || strstr(label, marks[i]) != NULL) {
			return true;
		}
	}
	return false;
}

/* On a user-initiated queue: two looks at this process's threads, STALL_SPAN_NS apart, and the lines. */
static void
stall_run(void *context)
{
	struct stall_job *j = context;
	struct stall_seen *before = calloc(STALL_THREADS, sizeof(*before));
	thread_act_array_t threads = NULL;
	mach_msg_type_number_t count = 0;
	const struct timespec span = { (time_t)(STALL_SPAN_NS / 1000000000ull), (long)(STALL_SPAN_NS % 1000000000ull) };
	thread_act_t self = mach_thread_self();
	unsigned n_before = 0, said = 0, named = 0;
	uint64_t top[STALL_SAY] = { 0 };

	if (before != NULL && task_threads(mach_task_self(), &threads, &count) == KERN_SUCCESS) {
		for (mach_msg_type_number_t i = 0; i < count; i++) {
			if (n_before < STALL_THREADS &&
			    stall_thread(threads[i], &before[n_before].tid, &before[n_before].cpu_ns, NULL, 0, NULL)) {
				n_before++;
			}
			mach_port_deallocate(mach_task_self(), threads[i]);
		}
		vm_deallocate(mach_task_self(), (vm_address_t)threads, count * sizeof(threads[0]));
		threads = NULL;
		count = 0;
	}
	nanosleep(&span, NULL);
	if (before == NULL || task_threads(mach_task_self(), &threads, &count) != KERN_SUCCESS) {
		oneios_camera_say("hub (camera %u): the graph gave back too few buffers; this process's threads were not read", j->role);
		goto out;
	}
	/* the STALL_SAY largest CPU times of the span (a thread not seen before counts from 0) */
	for (mach_msg_type_number_t i = 0; i < count; i++) {
		uint64_t tid, cpu, was = 0;

		if (!stall_thread(threads[i], &tid, &cpu, NULL, 0, NULL)) {
			continue;
		}
		for (unsigned k = 0; k < n_before; k++) {
			if (before[k].tid == tid) {
				was = before[k].cpu_ns;
				break;
			}
		}
		cpu = cpu > was ? cpu - was : 0;
		for (unsigned k = 0; k < STALL_SAY; k++) {
			if (cpu > top[k]) {
				memmove(&top[k + 1], &top[k], (STALL_SAY - 1 - k) * sizeof(top[0]));
				top[k] = cpu;
				break;
			}
		}
	}
	oneios_camera_say("hub (camera %u): the graph gave back too few buffers (%llu output frames dropped for want of one, %llu frames "
	    "read, in 10 s): this process's %u threads, the busiest of the next %.0f ms and the camera's own (CPU of the span, "
	    "name, queue, stack as image+offset; oneios-camera-stall-threads=0: not said)", j->role,
	    (unsigned long long)j->dropped, (unsigned long long)j->frames, (unsigned)count, (double)STALL_SPAN_NS / 1e6);
	for (mach_msg_type_number_t i = 0; i < count; i++) {
		uint64_t tid, cpu, was = 0;
		uintptr_t qaddr = 0, pcs[STALL_DEPTH];
		char name[64] = "", label[64] = "", stack[1024], why[64];
		bool busy, ours;
		unsigned depth;

		if (threads[i] == self || !stall_thread(threads[i], &tid, &cpu, name, sizeof(name), &qaddr)) {
			continue;
		}
		for (unsigned k = 0; k < n_before; k++) {
			if (before[k].tid == tid) {
				was = before[k].cpu_ns;
				break;
			}
		}
		cpu = cpu > was ? cpu - was : 0;
		stall_queue_label(qaddr, label, sizeof(label));
		busy = cpu != 0 && cpu >= top[STALL_SAY - 1] && cpu * 100 >= STALL_SPAN_NS && said < STALL_SAY;
		ours = !busy && named < STALL_NAMED && stall_named(name, label);
		if (!busy && !ours) {
			continue;
		}
		said += busy;
		named += ours;
		depth = stall_stack(threads[i], pcs, STALL_DEPTH, why, sizeof(why));
		if (depth != 0) {
			stall_stack_text(pcs, depth, stack, sizeof(stack));
		} else {
			snprintf(stack, sizeof(stack), "its stack was not read (%s)", why);
		}
		oneios_camera_say("hub (camera %u): stall thread %llu: %.0f%% CPU, name '%s', queue '%s': %s", j->role,
		    (unsigned long long)tid, (double)cpu * 100.0 / (double)STALL_SPAN_NS, name, label,
		    stack);
	}
out:
	for (mach_msg_type_number_t i = 0; i < count; i++) {
		mach_port_deallocate(mach_task_self(), threads[i]);
	}
	if (threads != NULL) {
		vm_deallocate(mach_task_self(), (vm_address_t)threads, count * sizeof(threads[0]));
	}
	mach_port_deallocate(mach_task_self(), self);
	free(before);
	free(j);
}

/* On the hub, at its 10 s line: FRAMES read, DROPPED output frames of theirs for want of a buffer (ocf_stall_report). */
static void
stall_note(uint32_t role, uint64_t frames, uint64_t dropped)
{
	static int on = -1;
	static unsigned reports;
	static uint64_t last_ns;
	uint64_t now;
	struct stall_job *j;

	if (!ocf_stall_report(frames, dropped)) {
		return;
	}
	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-stall-threads=0");
	}
	now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	if (!on || reports >= STALL_REPORTS || (last_ns != 0 && now - last_ns < STALL_EVERY_NS) ||
	    (j = calloc(1, sizeof(*j))) == NULL) {
		return;
	}
	reports++;
	last_ns = now;
	*j = (struct stall_job){ .role = role, .frames = frames, .dropped = dropped };
	dispatch_async_f(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), j, stall_run);
}

/*
 * The hub's rate (2026-12-10, zm26-zm28: about one frame a second reached the graph while the HAL made 30, at 1080p
 * and at 12 MP alike). Every 10 s while frames come, a lasting line: the frames read and their rate, the frames the
 * host's camera made that this reader never saw (gaps in the sequence), the time spent waiting in the kernel's read
 * and the time spent handing each frame to the members (scaling into the graph's pools), the frames' size, this
 * process's page faults a frame and the graph's buffers filled for the first time. Waiting high: the host or the
 * kernel starves the reader; handing high: the plug-in itself is the limit.
 */
struct hub_rate {
	uint64_t since_ns, wait_ns, give_ns, give_max_ns, frames, missed_at_start, faults_at_start, src_touch_ns;
	uint64_t read_faults, reads_sampled;   /* the page faults during the reads of every READ_FAULTS_EVERY-th frame */
	uint64_t stop_max_ns;                  /* the longest 16 rows of a scaling (oneios_camera_scale_stop_ns) */
	uint32_t last_w, last_h;
};

static void
hub_rate_note(struct hub_rate *rate, uint32_t role, const oneios_camera_reader *reader, const struct oneios_camera_frame *f,
    uint64_t given_from, uint64_t now)
{
	uint64_t give = now - given_from, span, frames, missed, faults;

	if (rate->since_ns == 0) {
		*rate = (struct hub_rate){ .since_ns = now, .missed_at_start = reader->missed, .faults_at_start = task_faults() };
		atomic_store(&hub_new_buffers, 0);
		atomic_store(&hub_pool_full, 0);
		atomic_store(&hub_no_buffer, 0);
		return;
	}
	rate->frames++;
	rate->give_ns += give;
	rate->last_w = f->width, rate->last_h = f->height;
	if (give > rate->give_max_ns) {
		rate->give_max_ns = give;
	}
	span = now - rate->since_ns;
	if (span < 10000000000ull) {
		return;
	}
	frames = rate->frames;
	missed = reader->missed - rate->missed_at_start;
	faults = task_faults();
	{
		uint64_t scale = atomic_exchange(&hub_scale_ns, 0), handler = atomic_exchange(&hub_handler_ns, 0);
		uint64_t handler_max = atomic_exchange(&hub_handler_max_ns, 0), fresh = atomic_exchange(&hub_new_buffers, 0);
		uint64_t dst_touch = atomic_exchange(&hub_dst_touch_ns, 0);
		uint64_t lock = atomic_exchange(&hub_lock_ns, 0), no_buffer = atomic_exchange(&hub_no_buffer, 0);
		char source[288];

		/* where the frames come from: the frame buffers mapped (and wired), or the copy (the map refused: its error,
		 * the room asked of the kernel and its wiring, the reads done again with the whole scratch) */
		if (reader->map != NULL) {
			snprintf(source, sizeof(source), "frame buffers mapped%s", reader->map_wired > 0 ? " and wired" :
			    reader->map_wired < 0 ? ", not wired" : "");
		} else {
			char why[96];

			/* refused by the kernel, or given and not readable (zm119): the read's error and the region's protection */
			if (reader->map_unreadable) {
				snprintf(why, sizeof(why), "mapped but not readable (0x%x, the region's protection %s): unmapped",
				    (unsigned)reader->map_error, reader->map_prot < 0 ? "none" : reader->map_prot & 1 ? "read" : "no read");
			} else {
				snprintf(why, sizeof(why), "not mapped (0x%x)", (unsigned)reader->map_error);
			}
			snprintf(source, sizeof(source), "frame buffers %s: copied into %zu KiB, %s%s%s, read again whole %llu",
			    why, reader->room / 1024, reader->scratch_wired ? "wired" : "not wired",
			    reader->scratch_wire_error ? ": " : "", reader->scratch_wire_error ? strerror(-reader->scratch_wire_error) : "",
			    (unsigned long long)reader->regrown);
		}
		/* the still lane's reads (2026-12-11, zm71-zm73: the stills were cut by the preview's room and lost) */
		if (reader->stills != 0 || reader->stills_cut != 0) {
			size_t at = strlen(source);

			snprintf(source + at, sizeof(source) - at, "; stills read %llu, lost cut %llu",
			    (unsigned long long)reader->stills, (unsigned long long)reader->stills_cut);
		}
		/* Two lines (2026-12-10): one was cut by the log after "graph buffers wired now" (zm52), so the wiring and the
		 * source never showed. The first: the rate and the time a frame takes, the page faults a frame, the graph's
		 * buffers filled for the first time and those its bounded pools did not make (hub_pool_full; the frames dropped
		 * for want of one: hub_no_buffer). The second ("the pages"): the time the frame's pages and the graph's buffers'
		 * pages took to touch before the scaling (their faults: a mapped page costs nanoseconds), the lock of the graph's
		 * buffers and their wiring (in the scaling's time), the page faults of this process during a read (every
		 * READ_FAULTS_EVERY-th frame's), the most bands the scaler splits an output of 1 MP or more into, the graph's
		 * buffers wired now (wire_keep, wire_sweep) and where the frames come from */
		if (sensor_pts_on()) {
			oneios_camera_say("hub (camera %u): the frames' times at the sensor's pace: the largest lag %.1f ms, %u new "
			    "starts", role, sensor_pts.lag_max_ns / 1e6, sensor_pts.resets);
			sensor_pts.lag_max_ns = 0;
		}
		oneios_camera_say("hub (camera %u): 10 s: %llu frames (%.1f fps) of %ux%u, %llu made by the host and not read; waited %.1f ms, "
		    "handed out in %.1f ms (at most %.1f) a frame: scaling %.1f ms, the graph's handlers %.1f ms (one at most %.1f); "
		    "%.0f page faults a frame, %llu new graph buffers, %llu not made (their pool at its bound), %llu frames dropped "
		    "for want of a buffer",
		    role, (unsigned long long)frames, (double)frames * 1e9 / (double)span, rate->last_w, rate->last_h, (unsigned long long)missed,
		    frames ? (double)rate->wait_ns / 1e6 / (double)frames : 0.0, frames ? (double)rate->give_ns / 1e6 / (double)frames : 0.0,
		    (double)rate->give_max_ns / 1e6, frames ? (double)scale / 1e6 / (double)frames : 0.0,
		    frames ? (double)handler / 1e6 / (double)frames : 0.0, (double)handler_max / 1e6,
		    frames && faults >= rate->faults_at_start ? (double)(faults - rate->faults_at_start) / (double)frames : 0.0,
		    (unsigned long long)fresh, (unsigned long long)atomic_exchange(&hub_pool_full, 0), (unsigned long long)no_buffer);
		stall_note(role, frames, no_buffer);     /* most of them dropped: this process's threads, a lasting tool */
		uint64_t scaled_one_pass, scaled_banded, by_caller, by_helpers, slept;

		oneios_camera_scale_counts(&scaled_one_pass, &scaled_banded);
		oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
		uint64_t work = oneios_camera_scale_work_ns();

		/* the scaler: who made the bands, its threads' time (the CPU it takes: to set against the process's in
		 * oneios-cpu) and the longest 16 rows (a few tenths of a ms when their thread runs) */
		oneios_camera_say("hub (camera %u): 10 s, the scaler: %llu jobs in one pass and %llu in up to %u bands: %llu bands "
		    "made by the thread that asked, %llu by the scaler's %u helpers, %llu jobs slept for a helper's last band; its "
		    "threads' time in the rows %.1f ms a frame, %.1f%% of a CPU; the longest 16 rows of a frame's scaling %.1f ms "
		    "(tens of ms: their thread was not run)", role,
		    (unsigned long long)scaled_one_pass, (unsigned long long)scaled_banded, oneios_camera_scale_bands_for(8192, 8192),
		    (unsigned long long)by_caller, (unsigned long long)by_helpers, oneios_camera_scale_pool_helpers(),
		    (unsigned long long)slept, frames ? (double)work / 1e6 / (double)frames : 0.0,
		    span ? (double)work * 100.0 / (double)span : 0.0, (double)rate->stop_max_ns / 1e6);
		oneios_camera_say("hub (camera %u): 10 s, the pages: touched first: the frame's %.2f ms, the graph's buffers' %.2f ms a "
		    "frame; the lock and wiring %.2f ms a frame; %.0f page faults a read; graph buffers "
		    "wired now %llu (%llu MiB), unwired %llu, gone %llu, refused %llu; %s",
		    role, frames ? (double)rate->src_touch_ns / 1e6 / (double)frames : 0.0,
		    frames ? (double)dst_touch / 1e6 / (double)frames : 0.0, frames ? (double)lock / 1e6 / (double)frames : 0.0,
		    rate->reads_sampled ? (double)rate->read_faults / (double)rate->reads_sampled : 0.0,
		    (unsigned long long)atomic_load(&hub_wired), (unsigned long long)(atomic_load(&hub_wired_bytes) >> 20),
		    (unsigned long long)atomic_load(&hub_unwired), (unsigned long long)atomic_load(&hub_wire_gone),
		    (unsigned long long)atomic_load(&hub_wire_failed), source);
		/* The Live Photo (2026-12-11, zm88): the staging node's intermediate JPEGs of these 10 s (their encodes: on the
		 * lanes from copies since camera-jpeg2/3, the preview buffer held only for the copy, the staging node's own
		 * "jpeg: 10 s" line has the call; with oneios-camera-jpeg-lanes=0 each held a preview buffer for its encode) and
		 * the frames given a buffer of the reserve ("The Live Photo reserve") */
		{
			uint64_t jn, jns, jmax, from_reserve = atomic_exchange(&hub_from_reserve, 0);

			oneios_camera_jpeg_window(&jn, &jns, &jmax);
			if (jn != 0 || from_reserve != 0) {
				oneios_camera_say("hub (camera %u): 10 s, the Live Photo: the staging node compressed %llu preview frames "
				    "in software (%.1f fps), %.1f ms each, at most %.1f ms (the encodes; the call: the jpeg line); %llu frames "
				    "given a buffer of the reserve (%u an output)", role, (unsigned long long)jn,
				    (double)jn * 1e9 / (double)span, jn ? (double)jns / 1e6 / (double)jn : 0.0, (double)jmax / 1e6,
				    (unsigned long long)from_reserve, live_reserve_on() ? OCP_LIVE_RESERVE : 0);
			}
		}
	}
	*rate = (struct hub_rate){ .since_ns = now, .missed_at_start = reader->missed, .faults_at_start = faults };
}

/*
 * The cover of the HAL's sensor change (2026-12-11, zm106; oneios_camera_formats.h ocf_cover_*, README "Lens switches").
 * While a change may be under way (cover_armed: OCF_COVER_ARM_NS after a zoom sent to the HAL that passes a camera, or a
 * master change), the hub copies each stream frame it reads (hub_cover_keep: the picture's bytes into a wired buffer of
 * its own, about 1 ms for 1920x1440) and has the next frame read on a thread of its own (oneios_camera_reader_wait_*), which
 * wakes it when the frame is there. When no frame came 2 1/3 frame times after the last
 * (zm110: 1 1/3 copied the hub's own late reads), the copy is handed out again (hub_cover_read): the same picture,
 * sequence and capture result (each lens placed as for that frame, the secondaries' metadata kept), the next frame
 * time, and a capture ID of its own (capture_id_shift: one more for each copy, so every ID stays unique and rising, as
 * BWSlaveFrameSynchronizerNode pairs by it). iOS crops each
 * frame at its zoom of the moment, so its zoom goes on over the last picture. At most OCF_COVER_MAX copies in a row;
 * then the read waits as before (a stop, not a change). No kernel or host change. Line, once a covered gap: `hub (camera N): the HAL's lens change
 * covered: K copies of the last frame over a gap of G ms (the sensor's own S ms)`; the switch line counts them too.
 * Boot argument oneios-camera-cover=0: no copy, the read always waits (camera-lens7).
 */
#define OCF_COVER_GRACE_NS 3000000ull    /* a read just asked is given this long before a copy that is already due */

struct hub_cover {
	uint8_t *buf;                   /* wired (mlock) when it could be */
	size_t cap, bytes;
	struct oneios_camera_frame hdr;
	struct oneios_camera_meta meta;
	bool valid;
	uint64_t last_ns;               /* when the hub read the last real stream frame */
	unsigned n;                     /* the copies' times that came since: handed out or passed over */
	unsigned given, passed;         /* of them: handed out, and not (the hub came after their time: ocf_cover_late) */
	uint64_t gap_max_ns;            /* the longest covered gap since the camera started (the switch line's) */
	uint64_t wait_over_max_ns;      /* the most a wait for a copy's time ran over since the last real frame (hub_cover_read) */
	unsigned waits;                 /* the waits that ended at a copy's time since then */
};

/*
 * The read on a thread of its own while the cover is armed (2026-12-12, camera-lens20). Until then the hub read without
 * waiting every 2 ms between sleeps, and a sleep that ran over made it late for the frame itself: zm125 and zm127 have
 * 2 ms sleeps that took 76.6, 88.1 and 108.2 ms (the gap line's "sleeps ran over by at most"), each in a gap that got no
 * copy (0 copies in gaps of 111, 130 and 143 ms) and whose real frame was handed out that late too, the frames after it
 * in a burst (6 dropped and 10 late at zm127's second telephoto switch, the pool at its bound); and the reads without
 * waiting took 20-67 ms of the hub's CPU a 100 ms gap. Now the kernel's read waits as always, on this thread, and its
 * return wakes the hub at once (a thread woken by another, no timer); only a copy's time is a timed wait, so a timer
 * that runs over delays a copy and never a frame. One read at a time: the hub asks, takes the result, asks again; it
 * touches the reader only between the two (oneios_camera_reader_wait_join before a control call). The thread and its
 * waits are the reader's (oneios_camera_reader_wait_*, oneios_camera_reader.c; tests/test_reader.c runs them against
 * a pipe).
 */
/* On the hub: a read asked of the reader's thread (made at the first one, said once); false: no thread. */
static bool
hub_wait_ask(struct oneios_camera_reader_wait *w, oneios_camera_reader *r, bool *fresh)
{
	bool had = w->started, ok = oneios_camera_reader_wait_ask(w, r, fresh);

	if (ok && !had) {
		oneios_camera_say("hub: the cover's reads on a thread of their own (oneios-camera-read): the frame wakes the hub, "
		    "only a copy's time is a timed wait");
	}
	return ok;
}

static bool
cover_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-cover=0");
		oneios_camera_say(on ? "hub: the HAL's lens changes covered: the last frame handed out again, at most %u in a row, "
		                       "while no frame comes (oneios-camera-cover=0: the read waits)" :
		                       "oneios-camera-cover=0: the HAL's lens changes not covered (at most %u copies otherwise)",
		    OCF_COVER_MAX);
	}
	return on > 0;
}

/* A change of the HAL's camera may come now: the hub keeps and covers for OCF_COVER_ARM_NS. */
static void
cover_arm(void)
{
	atomic_store(&cover_armed_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
}

static bool
cover_armed(uint64_t now)
{
	uint64_t at = atomic_load(&cover_armed_ns);

	return at != 0 && now >= at && now - at < OCF_COVER_ARM_NS && cover_on();
}

/* On the hub: the stream frame just read kept as the one to hand out again (its picture's bytes as the reader gave them). */
static void
hub_cover_keep(struct hub_cover *c, const struct oneios_camera_frame *h, const uint8_t *picture)
{
	size_t bytes = h->height >= 1 ? (size_t)h->stride * (h->height * 3 / 2 - 1) + h->width : 0;

	c->valid = false;
	if (bytes == 0) {
		return;
	}
	if (bytes > c->cap) {
		size_t cap = (bytes + 16383) & ~(size_t)16383;
		uint8_t *buf = malloc(cap);

		if (buf == NULL) {
			return;
		}
		if (c->buf != NULL) {
			(void)munlock(c->buf, c->cap);
			free(c->buf);
		}
		(void)mlock(buf, cap);  /* its pages stay mapped between changes; refused: touched as copied */
		c->buf = buf, c->cap = cap;
	}
	memcpy(c->buf, picture, bytes);
	c->bytes = bytes;
	c->hdr = *h;
	c->meta = hub_meta;
	c->valid = true;
}

/*
 * On the hub, armed with a frame kept: the next frame as soon as the read's thread has it; else the kept one again
 * (*COVERED set) once 2 1/3 frame times passed with none (ocf_cover_due). 0 with a frame, else the reader's error.
 */
static int
hub_cover_read(struct oneios_camera_reader_wait *w, oneios_camera_reader *r, struct hub_cover *c, struct oneios_camera_frame *header,
    const uint8_t **picture, bool *covered)
{
	static mach_timebase_info_data_t tb;
	uint64_t interval = ocf_cover_interval_ns(c->hdr.fps), now, due, copy_due, step;
	unsigned late;
	bool fresh;
	int e = 0;

	*covered = false;
	if (tb.denom == 0) {
		(void)mach_timebase_info(&tb);
	}
	if (!hub_wait_ask(w, r, &fresh)) {
		return oneios_camera_reader_next(r, header, picture);   /* no thread: the read waits, no copy */
	}
	if (c->n >= OCF_COVER_MAX) {
		(void)oneios_camera_reader_wait_take(w, ONEIOS_CAMERA_READER_WAIT_EVER, header, picture, &e);    /* a stop, not a change */
		return e;
	}
	due = copy_due = ocf_cover_due(c->last_ns, c->n, interval);
	now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	if (fresh && due < now + OCF_COVER_GRACE_NS) {
		due = now + OCF_COVER_GRACE_NS;  /* the hub came late: a frame that waits in the kernel comes before a copy */
	}
	if (oneios_camera_reader_wait_take(w, due > now ? due - now : 0, header, picture, &e)) {
		return e;
	}
	now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
	if (now > due && now - due > c->wait_over_max_ns) {
		c->wait_over_max_ns = now - due;
	}
	c->waits++;
	/* the copies whose time passed while the hub was away (a hand-out that took long) are not handed out, one after
	 * the other, now: the one whose time it is, with its own frame time */
	late = ocf_cover_late(copy_due, now, interval);
	if (late != 0) {
		if (c->n + late >= OCF_COVER_MAX) {
			c->passed += OCF_COVER_MAX - c->n;
			c->n = OCF_COVER_MAX;
			(void)oneios_camera_reader_wait_take(w, ONEIOS_CAMERA_READER_WAIT_EVER, header, picture, &e);
			return e;
		}
		c->n += late;
		c->passed += late;
	}
	step = (uint64_t)(c->n + 1) * interval;
	*header = c->hdr;
	header->time = c->hdr.time + (tb.numer != 0 ? step * tb.denom / tb.numer : step);
	*picture = c->buf;
	c->n++;
	c->given++;
	atomic_fetch_add(&capture_id_shift, 1);
	atomic_fetch_add(&cover_copies_total, 1);
	*covered = true;
	return 0;
}

/*
 * On the hub, a real stream frame H read at NOW, before hub_cover_real (zm111, 2026-12-11): a gap of OCF_GAP_NOTE_NS or
 * more since the last real frame, in a lens switch's window or while the cover is armed, said with where it went. zm111's
 * first telephoto switch had gaps of 294.7 ms (the sensor's own 33.3: the frame came late) and 273 ms (299.9: the HAL had
 * none), and the ultra-wide one 207 ms (33.3), with the cover armed and 0 copies; the host made 13 and 36 frames in
 * those 10 s with no buffer of the guest posted, so the hub did not read: the line splits the gap into the time in the
 * reads (and the longest read without waiting: the kernel's camera lock, held by a control call while the host answers)
 * and the time outside them, with the hub thread's own CPU time (a hub that ran against one that waited for a CPU), and
 * what the cover was (HOW). Lasting: a few lines a switch. READS: the time in the reads since the last real frame.
 */
#define OCF_GAP_NOTE_NS 100000000ull

/*
 * The calling thread's CPU time so far, 0 when not read. From thread_info, as the stall sampler's (stall_thread):
 * clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) stands still in the hosted kernel, so every gap line of zm116, zm118
 * and zm120 (39 of them) said "the hub's CPU time meanwhile 0.0 ms", the gaps that held a frame's scaling too.
 */
static uint64_t
thread_cpu_now(void)
{
	thread_extended_info_data_t ext;
	mach_msg_type_number_t count = THREAD_EXTENDED_INFO_COUNT;

	if (thread_info(pthread_mach_thread_np(pthread_self()), THREAD_EXTENDED_INFO, (thread_info_t)&ext, &count) !=
	    KERN_SUCCESS) {
		return 0;
	}
	return ext.pth_user_time + ext.pth_system_time;
}

static void
hub_gap_note(const struct hub_cover *c, uint32_t role, const struct oneios_camera_frame *h, uint64_t now, uint64_t reads,
    const char *how, bool window, uint64_t *cpu_at, uint64_t *sensor_at)
{
	uint64_t sensor = (uint64_t)h->host_time_hi << 32 | h->host_time_lo, cpu = 0;
	uint64_t gap = c->last_ns != 0 && now > c->last_ns ? now - c->last_ns : 0;
	bool watch = window || cover_armed(now);
	char cpu_text[48] = "not measured (the window began with this gap)";

	if (watch) {
		cpu = thread_cpu_now();
	}
	if (watch && gap >= OCF_GAP_NOTE_NS) {
		if (*cpu_at != 0 && cpu >= *cpu_at) {
			snprintf(cpu_text, sizeof(cpu_text), "%.1f ms", (double)(cpu - *cpu_at) / 1e6);
		}
		oneios_camera_say("hub (camera %u): a gap of %.0f ms between two real frames (the sensor's own %.1f ms; %u copies "
		    "handed out, %u not: their time had passed): %.0f ms in the reads (the cover's %u waits for a copy's time ran "
		    "over by at most %.1f ms), "
		    "%.0f ms outside them; the hub's CPU time meanwhile %s; the cover: %s", role, (double)gap / 1e6,
		    sensor != 0 && *sensor_at != 0 && sensor > *sensor_at ? (double)(sensor - *sensor_at) / 1e6 : 0.0, c->given,
		    c->passed, (double)(reads < gap ? reads : gap) / 1e6, c->waits, (double)c->wait_over_max_ns / 1e6,
		    (double)(reads < gap ? gap - reads : 0) / 1e6, cpu_text, how);
	}
	*cpu_at = watch ? cpu : 0;
	*sensor_at = sensor;
}

/* On the hub, a real stream frame H read at NOW: a covered gap ends (its line), and H is kept while armed. */
static void
hub_cover_real(struct hub_cover *c, uint32_t role, const struct oneios_camera_frame *h, const uint8_t *picture, uint64_t now,
    bool keep)
{
	if (c->n != 0) {
		uint64_t gap = now - c->last_ns;
		uint64_t s0 = (uint64_t)c->hdr.host_time_hi << 32 | c->hdr.host_time_lo;
		uint64_t s1 = (uint64_t)h->host_time_hi << 32 | h->host_time_lo;

		if (gap > c->gap_max_ns) {
			c->gap_max_ns = gap;
		}
		oneios_camera_say("hub (camera %u): the HAL's lens change covered: %u copies of the last frame over a gap of %.0f "
		    "ms (the sensor's own %.1f ms); %u more not handed out, the hub came after their time", role, c->given,
		    (double)gap / 1e6, s0 != 0 && s1 > s0 ? (double)(s1 - s0) / 1e6 : 0.0, c->passed);
		c->n = 0, c->given = 0, c->passed = 0;
	}
	c->last_ns = now;
	c->wait_over_max_ns = 0, c->waits = 0;
	if (keep) {
		hub_cover_keep(c, h, picture);
	} else {
		c->valid = false;
	}
}

/* Rollback: oneios-camera-multicam-dark=0, a stream of the camera the phone does not run gets no frame (tg1). Said once. */
static bool
multicam_dark_on(void)
{
	static _Atomic int on = -1;
	int was = atomic_load(&on);

	if (was < 0) {
		was = !oneios_camera_boot_arg("oneios-camera-multicam-dark=0");
		if (atomic_exchange(&on, was) < 0) {
			if (was) {
				oneios_camera_say("multi-camera sessions: the phone runs one camera, the front when both are asked; the "
				    "other camera's streams get black frames (each of the first %u, then one in %u), so the session "
				    "starts (oneios-camera-multicam-dark=0: no frames, the session's start times out)", OCF_DARK_FIRST,
				    OCF_DARK_EVERY);
			} else {
				oneios_camera_say("multi-camera sessions: the camera started last takes the phone's camera and the "
				    "other's streams get no frame (oneios-camera-multicam-dark=0)");
			}
		}
	}
	return was > 0;
}

/* One black picture to a streaming output of a dark stream. s->lock held, as deliver_locked: let go while it fills. */
static bool
deliver_dark_locked(struct stream *s, struct output *out, const struct oneios_camera_frame *f, uint64_t pts_units)
{
	CVPixelBufferRef pb = output_buffer(s, out, false);
	CFMutableDictionaryRef md;
	void *handler;
	uint32_t pf, width, height;
	bool filled = false;

	if (pb == NULL) {
		return false;
	}
	(void)note_surface(out, pb, false);
	handler = (void *)_Block_copy(out->handler);
	md = md_attachment != NULL ? frame_metadata(s, pts_units, f) : NULL;
	pf = CVPixelBufferGetPixelFormatType(pb);
	width = (uint32_t)CVPixelBufferGetWidth(pb);
	height = (uint32_t)CVPixelBufferGetHeight(pb);
	if (md != NULL) {
		CFNumberRef black = frame_black_level(pf);

		if (black != NULL) {
			CFDictionarySetValue(md, md_keys[MDK_BLACK_LEVEL], black);
		}
		md_put(md, MDK_VALID, rect_dict(0, 0, width, height));
	}
	pthread_mutex_unlock(&s->lock);
	if (CVPixelBufferLockBaseAddress(pb, 0) == kCVReturnSuccess) {
		bool wide = pf == PF_X420 || pf == PF_X422 || pf == PF_XF20 || pf == PF_XF22;

		if ((pf == PF_420F || pf == PF_420V || wide) && CVPixelBufferGetPlaneCount(pb) == 2) {
			bool video = pf == PF_420V || pf == PF_X420 || pf == PF_X422;
			const uint8_t y8[1] = { video ? 16 : 0 }, y16[2] = { 0, video ? 0x10 : 0 }, c8[2] = { 128, 128 }, c16[2] = { 0, 0x80 };

			for (size_t p = 0; p < 2; p++) {
				uint8_t *base = CVPixelBufferGetBaseAddressOfPlane(pb, p);
				size_t len = CVPixelBufferGetBytesPerRowOfPlane(pb, p) * CVPixelBufferGetHeightOfPlane(pb, p);

				if (base == NULL) {
					break;
				}
				if (wide) {
					ocf_fill_pattern(base, len / 2 * 2, p == 0 ? y16 : c16, 2);
				} else {
					ocf_fill_pattern(base, p == 0 ? len : len / 2 * 2, p == 0 ? y8 : c8, p == 0 ? 1 : 2);
				}
				filled = p == 1;
			}
		} else if (pf == PF_BGRA && CVPixelBufferGetBaseAddress(pb) != NULL) {
			const uint8_t black[4] = { 0, 0, 0, 255 };

			ocf_fill_pattern(CVPixelBufferGetBaseAddress(pb), CVPixelBufferGetBytesPerRow(pb) * height / 4 * 4, black, 4);
			filled = true;
		}
		CVPixelBufferUnlockBaseAddress(pb, 0);
	}
	if (!filled) {
		CVPixelBufferRelease(pb);
		_Block_release(handler);
		if (md != NULL) {
			CFRelease(md);
		}
		pthread_mutex_lock(&s->lock);
		if (!out->said_format) {
			out->said_format = true;
			oneios_camera_say("%s: %ux%u '%c%c%c%c' buffers are not filled black here", out->name, width, height,
			    (char)(pf >> 24), (char)(pf >> 16), (char)(pf >> 8), (char)pf);
		}
		return false;
	}
	CVBufferRemoveAllAttachments(pb);
	if (pf != PF_BGRA) {
		CVBufferSetAttachment(pb, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVAttachmentMode_ShouldPropagate);
	}
	CVBufferSetAttachment(pb, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2, kCVAttachmentMode_ShouldPropagate);
	CVBufferSetAttachment(pb, kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_ITU_R_709_2, kCVAttachmentMode_ShouldPropagate);
	if (md != NULL) {
		CVBufferSetAttachment(pb, md_attachment, md, kCVAttachmentMode_ShouldPropagate);
		CFRelease(md);
	}
	((pixel_buffer_handler)handler)(pb, CMClockMakeHostTimeFromSystemUnits(pts_units));
	_Block_release(handler);
	pthread_mutex_lock(&s->lock);
	if (atomic_load(&s->graph_running) && out->enabled) {
		ocp_hold(&out->held, &pb_ops, NULL, pb);
	} else {
		CVPixelBufferRelease(pb);
	}
	out->delivered++;
	if (s->dark_given == 0) {
		oneios_camera_say("%s %s: the first black picture given (%ux%u '%c%c%c%c'; a multi-camera session, the phone's "
		    "camera runs %s)", s->camera->name, out->name, width, height, (char)(pf >> 24), (char)(pf >> 16), (char)(pf >> 8),
		    (char)pf, f->sensor == ONEIOS_CAMERA_FRONT ? "the front" : "the back");
	}
	return true;
}

/* The hub's frame HEADER (of the running camera) as a black frame to a dark stream's streaming outputs (members_lock held). */
static void
give_dark(CMBaseObjRef o, const struct oneios_camera_frame *header)
{
	struct stream *s = stream_of(o);
	uint64_t pts_units = ocp_next_pts(header->time, mach_absolute_time(), &s->last_pts_units);
	bool given = false;

	pthread_mutex_lock(&s->lock);
	for (int i = 0; atomic_load(&s->graph_running) && i < OUTPUTS; i++) {
		struct output *out = &s->out[i];

		/* not the StillImage output (2): a photograph of a camera that does not run is not made */
		if (i == 2 || out->handler == NULL || out->config == NULL || !out->enabled) {
			continue;
		}
		given = deliver_dark_locked(s, out, header, pts_units) || given;
	}
	pthread_mutex_unlock(&s->lock);
	s->dark_given += given ? 1 : 0;
}

/* Two cameras at once, where the host runs a second camera (the S25 Ultra's row gives oneios-camera-second=1; a
 * later oneios-camera-second=0, or the host's camera-second=0, is the rollback). Said once. */
static bool
second_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = oneios_camera_boot_arg("oneios-camera-second=1") && !oneios_camera_boot_arg("oneios-camera-second=0");
		if (on) {
			oneios_camera_say("two cameras at once: on (oneios-camera-second=1): a multi-camera session's front camera runs "
			    "beside the back one; the other's streams dark where the host or the HAL refuses the pair");
		}
	}
	return on != 0;
}

/* On the hub: a frame of the second camera to its streams, as it came. */
static void
second_give(const struct oneios_camera_frame *header, const uint8_t *picture)
{
	struct give_how how = { .still_ok = false };

	atomic_store(&second_last_ns, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
	pthread_mutex_lock(&members_lock);
	for (unsigned i = 0; i < n_second; i++) {
		(void)give_frame(second[i], header, picture, &how);
	}
	pthread_mutex_unlock(&members_lock);
}

static void second_fail(void *context);

/* The hub: reads the kernel's camera hub_role and gives each frame to its members, the lens in use at full rate. */
static void *
worker(void *context)
{
	uint32_t role = (uint32_t)(uintptr_t)context;
	oneios_camera_reader reader;
	unsigned quiet = 0;
	uint64_t tick = 0, frames = 0;
	struct hub_rate rate = { 0 };
	/* what is asked now; whether it is the photograph's (full) size; frames read since; the preview frames' size */
	uint32_t sel_w = atomic_load(&hub_preview_w), sel_h = atomic_load(&hub_preview_h), sel_f = atomic_load(&hub_ask_fps);
	bool full = false, photo_wanted = false;
	struct hub_cover cover = { 0 };       /* the HAL's lens changes covered (hub_cover_read) */
	struct oneios_camera_reader_wait wait = { .started = false };   /* its reads, on a thread of their own */
	bool physical_seen = false;           /* a frame said its physical camera: frame_camera is that from then on */
	/* the last stream frame read, while it is still the reader's (until the next read or a new selection) */
	struct oneios_camera_frame last_hdr = { 0 };
	const uint8_t *last_picture = NULL;
	bool last_real = false;
	unsigned cover_kept_late = 0;         /* frames kept for the cover when it was armed after their read */
	uint32_t since = 0, preview_fw = 0, preview_fh = 0;
	/* the still lane (still_lane_on): the still stream asked; the host or kernel has none (the session the old way);
	 * this photograph the old way (a still lost, refused or late); the still in flight, its bias, the stream's frames
	 * read since it was asked and when */
	uint32_t sel_sw = 0, sel_sh = 0, lane_tag = 0, lane_last_tag = 0, lane_waited = 0;
	bool lane_dead = false, lane_fallback = false;
	int32_t lane_bias = 0;
	uint64_t lane_asked_ns = 0;
	/* the still slots of this hub (still_hub_begin) and whether they were asked of the still queue */
	unsigned slots_gen;
	bool slots_asked = false;
	/* the photograph's buffers made before the shutter asked (still_early_ask) */
	bool early_asked = false;
	/* a lens switch's frames measured (hub_switch_note) */
	struct hub_switch lens_sw = { 0 };
	/* hub_gap_note: the time in the reads since the last real frame, the hub's CPU time and the sensor's time then */
	uint64_t gap_reads_ns = 0, gap_cpu_at = 0, gap_sensor_at = 0;
	const char *cover_how = "";
	/* two cameras at once: the second camera asked of the kernel (0: none), its frames read, its 10 s line's start */
	uint32_t sec_role = 0;
	uint64_t sec_frames = 0, sec_rate_since = 0, sec_rate_frames = 0, sec_rate_missed = 0;
	int e;

	pthread_setname_np("oneios-camera");
	/* the preview is what the user looks at: the hub and the scaler's bands (dispatch_apply_f runs them at the caller's
	 * QoS) at user-interactive, the QoS an iPhone's camera threads have (not realtime) */
	(void)pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
	scale_bands_setup();
	if ((e = oneios_camera_reader_open(&reader, NULL)) == 0) {
		reader.wire_map = wire_on();    /* the frame buffers' mapping wired when it is made (oneios_camera_reader.h) */
	}
	/* the still lane from the start: the first select asks it, so the stream starts once (still_lane_on) */
	if (still_lane_on() && ocf_still_lane_on(atomic_load(&hub_full_w), atomic_load(&hub_full_h), sel_w, sel_h)) {
		sel_sw = atomic_load(&hub_full_w), sel_sh = atomic_load(&hub_full_h);
	}
	if (e != 0 || (e = oneios_camera_reader_select_still(&reader, role, sel_w, sel_h, sel_f, sel_sw, sel_sh)) != 0) {
		oneios_camera_say("hub (camera %u): the kernel's camera: %s", role, strerror(-e));
		if (reader.scratch) {
			oneios_camera_reader_close(&reader);
		}
		atomic_store(&hub_running, false);
		return NULL;
	}
	oneios_camera_say("hub (camera %u): reading frames through %s, %ux%u at %u fps asked (the preview; a photograph %ux%u%s)", role,
	    reader.connect ? "AppleH9CamIn" : ONEIOS_CAMERA_DEVICE, sel_w, sel_h, sel_f, atomic_load(&hub_full_w), atomic_load(&hub_full_h),
	    sel_sw != 0 ? ", from a still stream beside it" : "");
	/* Apply any torch level set before stream_start (e.g. Camera.app video torch or Control Center). */
	if (role != ONEIOS_CAMERA_FRONT) {
		uint32_t init_torch = atomic_load(&global_torch_milli);

		if (init_torch > 0u) {
			(void)oneios_camera_reader_set_torch(&reader, role, init_torch);
		}
	}
	slots_gen = still_hub_begin();
	/* the Live Photo reserve waits for this graph's staging node's first JPEG ("The Live Photo reserve") */
	atomic_store(&live_jpeg_base, oneios_camera_jpeg_total());
	while (atomic_load(&hub_running)) {
		struct oneios_camera_frame header;
		const uint8_t *picture;
		CMBaseObjRef master;
		enum lens in_use;
		bool master_here = false, lens_here = false, asks_same;
		uint32_t fw = atomic_load(&hub_full_w), fh = atomic_load(&hub_full_h), f = atomic_load(&hub_ask_fps);
		uint32_t pw = atomic_load(&hub_preview_w), ph = atomic_load(&hub_preview_h);
		/* the still lane: the photograph's size beside the preview, which then never switches for a photograph */
		bool lane = !lane_dead && still_lane_on() && ocf_still_lane_on(fw, fh, pw, ph);
		uint32_t sw = lane ? fw : 0, sh = lane ? fh : 0;
		bool old_way = photo_wanted && (!lane || lane_fallback);
		uint32_t w = old_way ? fw : pw, h = old_way ? fh : ph;

		asks_same = fw == pw && fh == ph;
		if (w != sel_w || h != sel_h || f != sel_f || sw != sel_sw || sh != sel_sh) {
			int se, stale_e;

			last_real = false;      /* another selection: the frame read before it is not kept for the cover */

			/* the cover's read under way ends first; its frame is of the size before: not handed out */
			if (wait.out) {
				(void)oneios_camera_reader_wait_take(&wait, ONEIOS_CAMERA_READER_WAIT_EVER, &header, &picture, &stale_e);
			}
			se = oneios_camera_reader_select_still(&reader, role, w, h, f, sw, sh);

			cover.valid = false;    /* a copy of the size before is not handed out after it */

			if (old_way && !full) {
				since = 0;
			}
			full = old_way && !asks_same;
			sel_w = w, sel_h = h, sel_f = f, sel_sw = sw, sel_sh = sh;
			if (sw != 0) {
				oneios_camera_say("hub (camera %u): asked again for %ux%u at %u fps (%s), a still stream %ux%u beside it%s%s",
				    role, w, h, f, old_way ? "a photograph" : "the preview", sw, sh, se ? ": " : "",
				    se ? strerror(-se) : "");
			} else {
				oneios_camera_say("hub (camera %u): asked again for %ux%u at %u fps (%s)%s%s", role, w, h, f,
				    old_way ? "a photograph" : "the preview", se ? ": " : "", se ? strerror(-se) : "");
			}
		}
		/* the next photograph frame as a still of the still stream, one at a time, as soon as the one before came (the
		 * stills on the still queue count as asked: hub_still_head_locked), while a still slot is free */
		if (lane && !lane_fallback && photo_wanted && lane_tag == 0 && still_can_ask()) {
			int32_t bias = 0;
			CMBaseObjRef who = NULL;
			bool wanted;

			pthread_mutex_lock(&members_lock);
			wanted = hub_still_head_locked(&bias, &who);
			pthread_mutex_unlock(&members_lock);
			if (wanted) {
				uint32_t tag = lane_last_tag % ONEIOS_CAMERA_STILL_TAG_MAX + 1;
				int se;

				oneios_camera_reader_wait_join(&wait);  /* the cover's read under way ends first (its frame is read next) */
				se = oneios_camera_reader_still(&reader, 0, bias, tag);

				lane_last_tag = tag;
				if (se == 0) {
					lane_tag = tag, lane_bias = bias, lane_waited = 0;
					lane_asked_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
					oneios_camera_say("hub (camera %u): still %u asked at %d milli-EV (%ux%u beside the preview %ux%u)",
					    role, tag, (int)bias, sw, sh, pw, ph);
					if (who != NULL) {
						/* the buffer made while the HAL exposes the still (still_ahead_run) */
						dispatch_async_f(still_queue_get(), (void *)who, still_ahead_run);
						who = NULL;
					}
				} else {
					/* the host has no still stream (ENOTSUP), or an older kernel (EINVAL): the session the old way */
					lane_dead = se == -ENOTSUP || se == -EINVAL;
					lane_fallback = true;
					oneios_camera_say("hub (camera %u): still %u not taken: %s: this photograph%s the old way (the stream "
					    "switched to %ux%u)", role, tag, strerror(-se), lane_dead ? " and the session's" : "", fw, fh);
				}
				if (who != NULL) {
					CFRelease(who);
				}
				continue;       /* select again (the old way) or read */
			}
		}
		if (atomic_exchange(&pending_torch_dirty, false)) {
			uint32_t torch_role = atomic_load(&pending_torch_role);
			uint32_t lvl = atomic_load(&pending_torch_milli);
			int te;

			oneios_camera_reader_wait_join(&wait);
			te = oneios_camera_reader_set_torch(&reader, torch_role, lvl);
			oneios_camera_say("hub: torch %u/1000 (role %u, streaming)%s%s", lvl, torch_role, te ? " failed: " : "", te ? strerror(-te) : "");
		}
		/* two cameras at once: the second camera asked or stopped since the last read (second_ask_locked) */
		if (atomic_exchange(&second_ask_dirty, false) && role == ONEIOS_CAMERA_WIDE) {
			uint32_t ar = atomic_load(&second_ask_role), aw = atomic_load(&second_ask_w), ah = atomic_load(&second_ask_h);
			uint32_t af = atomic_load(&second_ask_fps);
			int se;

			oneios_camera_reader_wait_join(&wait);
			se = oneios_camera_reader_second(&reader, ar, aw, ah, af);
			if (ar == 0) {
				if (sec_role != 0) {
					oneios_camera_say("hub (camera %u): the second camera %u stopped (%llu frames given, %llu made by the host "
					    "and not read)%s%s", role, sec_role, (unsigned long long)sec_frames,
					    (unsigned long long)reader.second_missed, se ? ": " : "", se ? strerror(-se) : "");
				}
				sec_role = 0;
				atomic_store(&second_asked_ns, 0);
			} else {
				oneios_camera_say("hub (camera %u): the second camera %u asked beside it, %ux%u at %u fps: %s", role, ar, aw, ah, af,
				    se == 0 ? "two cameras at once" : strerror(-se));
				sec_role = se == 0 ? ar : 0;
				sec_frames = 0, sec_rate_since = 0;
				atomic_store(&second_asked_ns, se == 0 ? clock_gettime_nsec_np(CLOCK_UPTIME_RAW) : 0);
				if (se != 0 && !atomic_exchange(&second_failing, true)) {
					/* the host or the kernel has none (an older one, camera-second=0): one camera, as before */
					dispatch_async_f(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), NULL, second_fail);
				}
			}
		}
		bool sample = tick % READ_FAULTS_EVERY == 0;
		uint64_t waited_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW), given_from, faults_from = sample ? task_faults() : 0;

		bool covered = false;

		/* armed since the last frame was read (zm132's first switch to the ultra-wide: the HAL's cold sensor start gave
		 * no frame for 233 ms from the zoom's send on, and the cover, armed by that send, had no frame: no copy, the
		 * first frame 263 ms after the switch): that frame, still the reader's until the next read, is kept now */
		if (!cover.valid && last_real && !wait.out && !full && !photo_wanted && cover_armed(waited_from)) {
			hub_cover_keep(&cover, &last_hdr, last_picture);
			if (cover.valid) {
				oneios_camera_say("hub (camera %u): the cover was armed after its last frame was read: that frame kept "
				    "(%u so far); a gap from here on gets its copies", role, ++cover_kept_late);
			}
		}
		last_real = false;
		/* armed for a change of the HAL's camera, with a frame kept: no wait past the next frame's time (the cover) */
		if (cover.valid && !full && !photo_wanted && cover_armed(waited_from)) {
			cover_how = "armed, a frame kept (the read on its own thread)";
			e = hub_cover_read(&wait, &reader, &cover, &header, &picture, &covered);
		} else {
			cover_how = !cover_on() ? "off" : full || photo_wanted ? "not used (a photograph)" :
			    !cover_armed(waited_from) ? "not armed" : "armed, no frame kept (the read waits)";
			if (wait.out) {
				/* the read asked while it was armed */
				(void)oneios_camera_reader_wait_take(&wait, ONEIOS_CAMERA_READER_WAIT_EVER, &header, &picture, &e);
			} else {
				e = oneios_camera_reader_next(&reader, &header, &picture);
			}
		}
		if (e == 0 && !covered && header.still == 0 && header.sensor != role && second_on()) {
			/* two cameras at once: the second camera's frame goes to its streams as it came; the hub's own state (the
			 * lens, the cover, the photograph, its rate) is its camera's and is not touched */
			uint64_t came = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

			rate.wait_ns += came - waited_from;
			gap_reads_ns += came - waited_from;
			if (header.sensor != sec_role) {
				continue;       /* stopped meanwhile: a frame from before */
			}
			hub_meta = *oneios_camera_reader_meta(&reader);
			hub_meta_for = &header;
			if (sec_frames++ == 0) {
				oneios_camera_say("hub (camera %u): the second camera %u's first frame: %ux%u, %.0f ms after it was asked", role,
				    sec_role, header.width, header.height, (double)(came - atomic_load(&second_asked_ns)) / 1e6);
			}
			second_give(&header, picture);
			hub_meta_for = NULL;
			if (sec_rate_since == 0) {
				sec_rate_since = came, sec_rate_frames = sec_frames, sec_rate_missed = reader.second_missed;
			} else if (came - sec_rate_since >= 10000000000ull) {
				/* its 10 s line (the hub's own line is its camera's) */
				oneios_camera_say("hub (camera %u): the second camera %u: 10 s, %llu frames (%.1f fps) %ux%u, %llu made by the "
				    "host and not read", role, sec_role, (unsigned long long)(sec_frames - sec_rate_frames),
				    (double)(sec_frames - sec_rate_frames) * 1e9 / (double)(came - sec_rate_since), header.width, header.height,
				    (unsigned long long)(reader.second_missed - sec_rate_missed));
				sec_rate_since = came, sec_rate_frames = sec_frames, sec_rate_missed = reader.second_missed;
			}
			continue;
		}
		if (e == 0) {
			hub_meta = covered ? cover.meta : *oneios_camera_reader_meta(&reader);
			atomic_store(&frame_focal_um, hub_meta.known & ONEIOS_CAMERA_META_FOCAL ? hub_meta.focal_um : 0);
			atomic_store(&frame_zoom_milli, hub_meta.known & ONEIOS_CAMERA_META_ZOOM ? hub_meta.zoom_milli : 0);
			atomic_store(&frame_sensor_ns, (uint64_t)header.host_time_hi << 32 | header.host_time_lo);
			if (!covered && header.still == 0) {
				sensor_pts_pace(&header);       /* camera-lens56: iOS's times of the frames at the sensor's pace */
			}
			lens_wide_first_due(hub_meta.known & ONEIOS_CAMERA_META_ZOOM ? hub_meta.zoom_milli : 0);
			atomic_store(&frame_physical, hub_meta.known & ONEIOS_CAMERA_META_PHYSICAL ? hub_meta.physical + 1u : 0);
			if (frame_zoom_on() && (hub_meta.known & ONEIOS_CAMERA_META_PHYSICAL)) {
				physical_seen = true;
				atomic_store(&frame_camera, 0x80000000u | hub_meta.physical);
			} else if (!physical_seen) {
				atomic_store(&frame_camera, atomic_load(&frame_focal_um));    /* a host from before: by the focal length */
			}
			hub_meta_for = &header;
		}
		given_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
		if (sample && e == 0) {
			rate.read_faults += task_faults() - faults_from;
			rate.reads_sampled++;
		}
		rate.wait_ns += given_from - waited_from;
		gap_reads_ns += given_from - waited_from;
		if (e != 0) {
			if (!atomic_load(&hub_running)) {
				break;
			}
			if (quiet++ % 30 == 0) {
				oneios_camera_say("hub (camera %u): no frame: %s", role, strerror(-e));
			}
			usleep(e == -EAGAIN ? 10000 : 100000);       /* the kernel's EAGAIN comes after a 1 s wait */
			continue;
		}
		quiet = 0;
		/* two cameras at once: a second camera that gives no frame (the HAL refused the pair, or it stopped) is given up */
		if (sec_role != 0 && !atomic_load(&second_failing) &&
		    ocf_second_late(atomic_load(&second_asked_ns), atomic_load(&second_last_ns), given_from)) {
			oneios_camera_say("hub (camera %u): the second camera %u gave no frame for %.1f s (%llu so far): the session goes on "
			    "with one camera and dark streams", role, sec_role,
			    (double)(sec_frames == 0 ? OCF_SECOND_FIRST_NS : OCF_SECOND_STALL_NS) / 1e9, (unsigned long long)sec_frames);
			sec_role = 0;
			atomic_store(&second_asked_ns, 0);
			atomic_store(&second_failing, true);
			dispatch_async_f(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), NULL, second_fail);
		}
		if (header.still != 0) {
			/* a still of the still lane: the photograph's next frame, handed to the still queue for the members that want
			 * one (still_hand_off), while this thread goes on with the preview */
			uint32_t tag = header.still & ONEIOS_CAMERA_STILL_TAG_MAX;

			if (tag != lane_tag) {
				oneios_camera_say("hub (camera %u): still %u came, not the one asked (%u): dropped", role, tag, lane_tag);
				continue;
			}
			uint64_t came_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

			oneios_camera_say("hub (camera %u): still %u came: %ux%u at %d milli-EV (asked %d), exposure %u us, ISO %u, "
			    "%.0f ms and %u stream frames after the ask", role, tag, header.width, header.height, (int)header.margin,
			    (int)lane_bias, header.mode, hub_meta.known & ONEIOS_CAMERA_META_SENSITIVITY ?
			    (unsigned)((uint64_t)hub_meta.sensitivity * (hub_meta.known & ONEIOS_CAMERA_META_BOOST && hub_meta.boost ? hub_meta.boost : 100u) / 100u) :
			    header.gain * 100u / 256u,
			    (double)(came_ns - lane_asked_ns) / 1e6, lane_waited);
			lane_tag = 0;
			photo_wanted = still_hand_off(role, tag, &header, picture, came_ns, tick);
			if (!photo_wanted) {
				lane_fallback = false;
			}
			continue;
		}
		if (!covered) {
			uint64_t real_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

			hub_gap_note(&cover, role, &header, real_ns, gap_reads_ns, cover_how, lens_sw.w.at_ns != 0, &gap_cpu_at,
			    &gap_sensor_at);
			gap_reads_ns = 0;
			hub_cover_real(&cover, role, &header, picture, real_ns, !full && cover_armed(real_ns));
			last_hdr = header, last_picture = picture;
			last_real = !full;      /* a stream frame, the reader's until the next read */
		}
		if (!covered && lane_tag != 0 && ++lane_waited > OCF_STILL_LANE_WAIT) {
			oneios_camera_say("hub (camera %u): still %u did not come in %u stream frames: this photograph the old way", role,
			    lane_tag, OCF_STILL_LANE_WAIT);
			lane_tag = 0;
			lane_fallback = true;
		}
		frames++;
		/* the still slots, once the camera's opening is past (still_hand_off) */
		if (!slots_asked && lane && frames >= STILL_SLOTS_AFTER && still_queue_on()) {
			slots_asked = true;
			dispatch_async_f(still_queue_get(), (void *)(uintptr_t)slots_gen, still_slots_make);
		}
		/* the photograph's buffers, before the shutter (still_early_run) */
		if (!early_asked && frames >= OCF_STILL_EARLY_AFTER) {
			early_asked = true;
			still_early_ask();
		} else if (early_asked && (frames - OCF_STILL_EARLY_AFTER) % OCF_LENS_WARM_EVERY == 0) {
			still_early_top_up();       /* a pool the memory left short, once a second */
		}
		/* the other lenses' preview buffers, before a switch to them (lens_warm_ask; a new graph's pools a second on) */
		if (!covered && frames >= OCF_LENS_WARM_AFTER && (frames - OCF_LENS_WARM_AFTER) % OCF_LENS_WARM_EVERY == 0 &&
		    lenses_usable()) {
			lens_warm_ask();
		}
		if (!covered) {
			/* the frame's pages that fault, here before the bands (the time is the hub line's "the frame's ... ms") */
			uint64_t touch_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

			oneios_camera_touch_pages((uint8_t *)(uintptr_t)picture, (size_t)header.stride * (header.height * 3 / 2 - 1) + header.width,
			    (size_t)getpagesize(), false);
			rate.src_touch_ns += clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - touch_from;
		}
		if (full) {
			since++;
		} else {
			preview_fw = header.width, preview_fh = header.height;
		}
		/* with the still lane the stream's frames are never the photograph's (its stills are), unless it went the old way */
		bool still_ok = covered || (lane && !lane_fallback) ? false :
		    ocf_still_frame_ok(asks_same || !preview_ask_on(), full, since, header.width, header.height, preview_fw, preview_fh);
		struct give_how how = { .still_ok = still_ok };

		atomic_store(&hub_tick, tick);  /* md_share's clock: a secondary's metadata is fresh MD_SHARE_FRAMES */
		/* the parts of this hand-out (a lens switch's worst: hub_switch_note) */
		struct hub_parts parts = { 0 };
		uint64_t parts_scale = atomic_load(&hub_scale_ns), parts_handler = atomic_load(&hub_handler_ns);
		uint64_t parts_buffer = atomic_load(&hub_lock_ns), parts_touch = atomic_load(&hub_dst_touch_ns);
		uint64_t lock_from = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

		pthread_mutex_lock(&members_lock);
		parts.lock_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - lock_from;
		master = atomic_load(&lens_master);
		in_use = lens_in_use();
		for (unsigned i = 0; i < n_members; i++) {
			master_here = master_here || members[i] == master;
			lens_here = lens_here || stream_of(members[i])->camera->lens == in_use;
		}
		for (unsigned i = 0; i < n_members; i++) {
			const struct stream *s = stream_of(members[i]);
			bool all = n_members == 1 || (master_here ? members[i] == master : !lens_here || s->camera->lens == in_use);

			/* a secondary whose streaming outputs CMCapture turned off (group_secondaries) gets no frame, only its metadata */
			bool off = !all && atomic_load(&s->streaming_off) && !stream_wants_still(members[i]);

			switch (ocf_member_do(all, off, atomic_load(&s->secondary_every), tick, secondary_md_on())) {
			case OCF_MEMBER_GIVE:
				(void)give_frame(members[i], &header, picture, &how);
				break;
			case OCF_MEMBER_SHARE:
				md_share_only(members[i], &header);
				break;
			case OCF_MEMBER_NONE:
				break;
			}
		}
		/* a multi-camera session's streams of the other camera: black frames at this camera's times */
		for (unsigned i = 0; i < n_dark; i++) {
			if (ocf_dark_due(stream_of(dark[i])->dark_given, tick, OCF_DARK_EVERY)) {
				give_dark(dark[i], &header);
			}
		}
		/* a photograph still wanted after this frame: the full picture (or the still lane's next still) is asked before
		 * the next read */
		photo_wanted = hub_photo_wanted_locked();
		pthread_mutex_unlock(&members_lock);
		if (!photo_wanted) {
			lane_fallback = false;  /* the next photograph tries the still lane again */
		}
		if (wire_on()) {
			wire_sweep(false);
		}
		tick++;
		{
			uint64_t now = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

			parts.scale_ns = atomic_load(&hub_scale_ns) - parts_scale;
			parts.handler_ns = atomic_load(&hub_handler_ns) - parts_handler;
			parts.buffer_ns = atomic_load(&hub_lock_ns) - parts_buffer;
			parts.touch_ns = atomic_load(&hub_dst_touch_ns) - parts_touch;
			parts.stop_ns = oneios_camera_scale_stop_ns();
			if (parts.stop_ns > rate.stop_max_ns) {
				rate.stop_max_ns = parts.stop_ns;
			}
			hub_switch_note(&lens_sw, role, given_from, now, &parts, &header);
			hub_rate_note(&rate, role, &reader, &header, given_from, now);
		}
	}
	if (wire_on()) {
		wire_sweep(true);       /* the graph's buffers are not kept wired while no frame comes */
	}
	still_hub_end(slots_gen);     /* its slots and the photograph's wired buffers, after the stills handed */
	oneios_camera_reader_wait_stop(&wait);        /* before the reader goes */
	if (cover.buf != NULL) {
		(void)munlock(cover.buf, cover.cap);
		free(cover.buf);
	}
	oneios_camera_reader_close(&reader);
	oneios_camera_say("hub (camera %u): the frames stopped (%llu)", role, (unsigned long long)frames);
	return NULL;
}

static OSStatus stream_stop(CMBaseObjRef o);

/*
 * The stream's own notifications, as H10ISP's stream posts them (CoreMedia's notification center, the stream as the
 * object): "StreamStarting" and "StreamStarted" around a Start, "StreamStopping" and "StreamStopped" around a Stop.
 * Ported from Jesvi-iOS userland/src/camera_device.c post() (a13e406; MIT, the HakiOS authors): there
 * BWFigVideoCaptureDevice waited for StreamStopped (captureStreamWillStopStreaming:, _deviceDidStopStreaming), and
 * without it every stop ended in "Timed out waiting for the capture graph to stop" and mediaserverd's SIGTRAP. Ours
 * posted none (2026-11-25), and the 2026-11-24 boot's graph never reached a Start. Boot argument
 * oneios-camera-notify=0 posts none (docs/switches.md). Each posted name is said once: "stream: posted StreamStarted".
 */
static bool
notify_on(void)
{
	static int on = -1;

	if (on < 0) {
		on = !oneios_camera_boot_arg("oneios-camera-notify=0");
	}
	return on != 0;
}

static void
post(CMBaseObjRef o, CFStringRef name)
{
	static void *(*center)(void);
	static OSStatus (*post_notification)(void *, CFStringRef, const void *, CFTypeRef, uint32_t);
	static bool looked;
	static unsigned said;

	if (!notify_on()) {
		return;
	}
	if (!looked) {
		looked = true;
		center = dlsym(RTLD_DEFAULT, "CMNotificationCenterGetDefaultLocalCenter");
		post_notification = dlsym(RTLD_DEFAULT, "CMNotificationCenterPostNotification");
		if (center == NULL || post_notification == NULL) {
			oneios_camera_say("stream: no CMNotificationCenter: the stream's notifications are not posted");
		}
	}
	if (center != NULL && post_notification != NULL) {
		(void)post_notification(center(), name, o, NULL, 0);
		if (said++ < 8) {
			char text[32] = "";

			(void)CFStringGetCString(name, text, sizeof(text), kCFStringEncodingUTF8);
			oneios_camera_say("stream: posted %s", text);
		}
	}
}

/* Ends the hub (with lifecycle_lock): its members are not given frames any more, the kernel's camera is closed. */
static void
hub_end_locked(void)
{
	if (hub_started) {
		atomic_store(&hub_running, false);
		pthread_join(hub_thread, NULL);
		hub_started = false;
	}
}

/*
 * A dark stream's first black frame at once (dispatched from dark_add_locked), not at the running camera's first frame
 * (tg2, 2026-12-12: the HAL opened the front in 0.7 s, and the multi-camera session became live only when the back
 * chain's first frame had passed its preview's nodes, 2.5 s after it was given): the chain's first-frame work runs
 * while the camera opens. Its header is made here: this stream's format size, 30 fps, now.
 */
static void
dark_prime(void *context)
{
	CMBaseObjRef o = context;
	struct stream *s = stream_of(o);
	struct oneios_camera_frame header = { .format = ONEIOS_CAMERA_NV12, .gain = 256, .gain_unity = 256, .gain_max = 256,
		                                  .fps = 30, .focus = ONEIOS_CAMERA_NO_FOCUS };
	int w = 0, h = 0;
	bool listed = false;

	active_format_dims(s, &w, &h);
	header.width = header.stride = (uint32_t)(w > 0 ? w : 0);
	header.height = (uint32_t)(h > 0 ? h : 0);
	header.sensor = s->camera->front ? ONEIOS_CAMERA_WIDE : ONEIOS_CAMERA_FRONT;    /* the camera that runs: the other */
	header.time = mach_absolute_time();
	pthread_mutex_lock(&members_lock);
	for (unsigned i = 0; i < n_dark; i++) {
		listed = listed || dark[i] == o;
	}
	if (listed && s->dark_given == 0) {
		give_dark(o, &header);
	}
	pthread_mutex_unlock(&members_lock);
	CFRelease(o);
}

/* lifecycle_lock held. Whether O is a dark stream (dark_find_locked), made one, or taken off the list. */
static bool
dark_find_locked(CMBaseObjRef o)
{
	for (unsigned i = 0; i < n_dark; i++) {
		if (dark[i] == o) {
			return true;
		}
	}
	return false;
}

static void
dark_add_locked(CMBaseObjRef o)
{
	struct stream *s = stream_of(o);

	if (dark_find_locked(o) || n_dark >= MAX_STREAMS) {
		return;
	}
	s->dark_given = 0;
	pthread_mutex_lock(&s->lock);
	atomic_store(&s->graph_running, true);  /* its graph streams it */
	s->last_pts_units = 0;
	pthread_mutex_unlock(&s->lock);
	pthread_mutex_lock(&members_lock);
	dark[n_dark++] = o;
	pthread_mutex_unlock(&members_lock);
	dispatch_async_f(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), (void *)CFRetain(o), dark_prime);
}

static bool
dark_remove_locked(CMBaseObjRef o)
{
	bool was = false;

	pthread_mutex_lock(&members_lock);
	for (unsigned i = 0; i < n_dark; i++) {
		if (dark[i] == o) {
			dark[i] = dark[--n_dark];
			was = true;
			break;
		}
	}
	pthread_mutex_unlock(&members_lock);
	return was;
}

/*
 * Two cameras at once, with lifecycle_lock held (README "Two cameras at once"). second_find_locked: whether O is a
 * stream of the second camera. second_ask_locked: what the hub asks of the kernel before its next read: the second
 * camera at S's format and rate (the host caps it: 1920x1440 at 30 at most), or with S NULL its stop.
 * second_add_locked: O becomes a stream of the second camera (its graph streams it; the first one asks for the camera).
 * second_remove_locked: O taken off the list (the last one stops the camera).
 */
static bool
second_find_locked(CMBaseObjRef o)
{
	for (unsigned i = 0; i < n_second; i++) {
		if (second[i] == o) {
			return true;
		}
	}
	return false;
}

static void
second_ask_locked(const struct stream *s)
{
	int fw = 0, fh = 0;
	double fps = s != NULL && s->max_fps > 0 ? s->max_fps : 30;

	if (s != NULL) {
		active_format_dims(s, &fw, &fh);
		if (fw < 16 || fh < 16) {
			fw = 1920, fh = 1080;
		}
	}
	atomic_store(&second_ask_w, (uint32_t)fw & ~1u);
	atomic_store(&second_ask_h, (uint32_t)fh & ~1u);
	atomic_store(&second_ask_fps, fps < 1 ? 1 : fps > 240 ? 240 : (uint32_t)(fps + 0.5));
	atomic_store(&second_ask_role, s != NULL ? s->camera->role : 0);
	atomic_store(&second_ask_dirty, true);
}

static void
second_add_locked(CMBaseObjRef o)
{
	struct stream *s = stream_of(o);

	if (second_find_locked(o) || n_second >= MAX_STREAMS) {
		return;
	}
	s->frames = 0;
	pthread_mutex_lock(&s->lock);
	atomic_store(&s->graph_running, true);  /* its graph streams it */
	s->last_pts_units = 0;
	pthread_mutex_unlock(&s->lock);
	atomic_store(&s->second, true);
	atomic_store(&s->running, true);
	pthread_mutex_lock(&members_lock);
	second[n_second++] = o;
	pthread_mutex_unlock(&members_lock);
	if (n_second == 1) {
		second_ask_locked(s);
	}
}

static bool
second_remove_locked(CMBaseObjRef o)
{
	bool was = false;

	pthread_mutex_lock(&members_lock);
	for (unsigned i = 0; i < n_second; i++) {
		if (second[i] == o) {
			second[i] = second[--n_second];
			was = true;
			break;
		}
	}
	pthread_mutex_unlock(&members_lock);
	if (was) {
		atomic_store(&stream_of(o)->second, false);
		if (n_second == 0) {
			second_ask_locked(NULL);
		}
	}
	return was;
}

/* Called with lifecycle_lock held. Takes the stream off the hub (ending the hub with its last member) and releases held buffers. */
static void
stream_stop_locked(CMBaseObjRef o)
{
	struct stream *s = stream_of(o);
	bool was = false, was_dark = dark_remove_locked(o), was_second = second_remove_locked(o);

	pthread_mutex_lock(&members_lock);
	for (unsigned i = 0; i < n_members; i++) {
		if (members[i] == o) {
			members[i] = members[--n_members];
			was = true;
			break;
		}
	}
	pthread_mutex_unlock(&members_lock);
	/* a still the still queue gives this stream now ends first; a later one finds it no member (still_run) */
	pthread_mutex_lock(&still_give_lock);
	pthread_mutex_unlock(&still_give_lock);
	pthread_mutex_lock(&s->lock);
	atomic_store(&s->graph_running, false);
	/* the photographs' frames not given belonged to that graph: a later one starts its own numbering */
	s->stills_wanted = 0;
	s->lane_inflight = 0;
	s->evm_asked = s->evm_failed = false;
	s->stream_n = 0;
	for (int i = 0; i < OUTPUTS; i++) {
		let_go(&s->out[i]);
	}
	/* the photograph's pool made before the shutter goes with the stream (139.5 MiB wired at 4032x3024 'xf20') */
	still_early_let_go(&s->out[2]);
	pthread_mutex_unlock(&s->lock);
	atomic_store(&s->running, false);
	s->given_back = false;
	s->rearm = false;
	if (atomic_load(&lens_master) == o) {
		atomic_store(&lens_master, NULL);
	}
	if (was) {
		oneios_camera_say("stream %s: stopped (%llu frames, %llu pictures given, %llu in-use skips)%s", s->camera->name,
		    (unsigned long long)s->frames, (unsigned long long)s->out[0].delivered, (unsigned long long)s->out[0].busy_skipped,
		    n_members == 0 ? ": the camera is closed" : "");
	}
	if (was_dark) {
		oneios_camera_say("stream %s: stopped (a dark stream: %llu black frames given)", s->camera->name,
		    (unsigned long long)s->dark_given);
	}
	if (was_second) {
		oneios_camera_say("stream %s: stopped (a stream of the second camera: %llu frames, %llu pictures given)%s",
		    s->camera->name, (unsigned long long)s->frames, (unsigned long long)s->out[0].delivered,
		    n_second == 0 ? ": the second camera is closed" : "");
	}
	if (n_members == 0) {
		hub_end_locked();
	}
	if (n_members == 0 && n_dark == 0 && n_second == 0) {
		second_dead = false;    /* every stream stopped: the next session tries two cameras again */
	}
}

static OSStatus stream_begin(CMBaseObjRef o, bool graph);

/*
 * The second camera failed (dispatched by the hub: the kernel or the host refused it, or it gave no frame:
 * ocf_second_late): this session goes on as without two cameras at once. Its streams start again the old way: the
 * front takes the phone's one camera and the back's streams go on dark (stream_begin, second_dead).
 */
static void
second_fail(void *context)
{
	CMBaseObjRef list[MAX_STREAMS];
	unsigned n = 0;

	(void)context;
	pthread_mutex_lock(&lifecycle_lock);
	second_dead = true;
	while (n_second > 0) {
		CMBaseObjRef o = second[0];

		list[n++] = (CMBaseObjRef)CFRetain(o);
		(void)second_remove_locked(o);
		atomic_store(&stream_of(o)->running, false);
	}
	pthread_mutex_unlock(&lifecycle_lock);
	for (unsigned i = 0; i < n; i++) {
		if (atomic_load(&stream_of(list[i])->graph_running)) {
			oneios_camera_say("stream %s: the second camera gave it no frames: it takes the phone's one camera and the other "
			    "camera's streams go on dark, as without two cameras at once (until every stream stopped)",
			    stream_of(list[i])->camera->name);
			(void)stream_begin(list[i], false);
		}
		CFRelease(list[i]);
	}
	atomic_store(&second_failing, false);
}

/*
 * The dark streams whose camera can run now get it (dispatched; README "A multi-camera session"): the hub ended with
 * the other camera's last stream (OCF_DARK_PROMOTE_NS before: a graph stops its streams one after another), or it runs
 * their own camera (a stream of it started after the other camera stopped).
 */
static void
dark_promote(void *context)
{
	(void)context;
	for (unsigned n = 0; n < MAX_STREAMS; n++) {
		CMBaseObjRef o = NULL;
		bool was_second = false;

		pthread_mutex_lock(&lifecycle_lock);
		for (unsigned i = 0; i < n_dark && o == NULL; i++) {
			bool wanted = false;

			for (unsigned k = 0; k < n_members; k++) {
				wanted = wanted || ocf_dark_keeps(true, stream_of(members[k])->given_back);
			}
			if (!hub_started || !wanted || (atomic_load(&hub_running) && stream_of(dark[i])->camera->role == hub_role)) {
				o = (CMBaseObjRef)CFRetain(dark[i]);
			}
		}
		/* two cameras at once: the back camera's streams stopped, the second camera's are still streamed: they get the
		 * phone's camera as the hub's (the kernel's second camera ended with the hub's) */
		for (unsigned i = 0; i < n_second && o == NULL; i++) {
			if (!hub_started || hub_role != ONEIOS_CAMERA_WIDE) {
				o = (CMBaseObjRef)CFRetain(second[i]);
				was_second = true;
				(void)second_remove_locked(o);
				atomic_store(&stream_of(o)->running, false);
			}
		}
		pthread_mutex_unlock(&lifecycle_lock);
		if (o == NULL) {
			break;
		}
		if (was_second) {
			oneios_camera_say("stream %s: the second camera's stream gets the phone's camera as the hub's (the back camera's "
			    "streams stopped)", stream_of(o)->camera->name);
		} else {
			oneios_camera_say("stream %s: a multi-camera session's dark stream gets the phone's camera (the other camera's "
			    "streams stopped, or its own camera runs): real frames from now", stream_of(o)->camera->name);
		}
		(void)stream_begin(o, false);
		CFRelease(o);
	}
}

/* Frames are read from the graph's Start on and given out while it runs (stream_stop ends both). */
static OSStatus
stream_begin(CMBaseObjRef o, bool graph)
{
	struct stream *s = stream_of(o);
	bool first;
	CMBaseObjRef swap[MAX_STREAMS];
	unsigned n_swap = 0;

	if (graph) {
		pthread_mutex_lock(&s->lock);
		atomic_store(&s->graph_running, true);
		s->last_pts_units = 0;
		s->md_motion_said = false;
		s->md_meta_said = false;
		pthread_mutex_unlock(&s->lock);
		oneios_camera_say("stream %s: the graph starts the stream (format %d)", s->camera->name, s->format_index);
	}
	pthread_mutex_lock(&lifecycle_lock);
	if (graph) {
		s->given_back = false;  /* a Start of the new graph: nothing left to wait for */
		s->rearm = false;
		s->resume = false;
	}
	if (atomic_load(&s->running)) {
		pthread_mutex_unlock(&lifecycle_lock);
		return 0;
	}
	/* A multi-camera session ("A multi-camera session"): a member its graph streams now (not given back) and a Start of
	 * the other camera. The phone runs one camera: the front keeps or takes it, the other's streams go on dark. */
	if (hub_started && atomic_load(&hub_running) && hub_role != s->camera->role && atomic_load(&s->graph_running)) {
		bool wanted = false, takes;
		enum ocf_second_how two;

		for (unsigned i = 0; i < n_members; i++) {
			wanted = wanted || ocf_dark_keeps(multicam_dark_on(), stream_of(members[i])->given_back);
		}
		takes = ocf_dark_takes(s->camera->front, hub_role == ONEIOS_CAMERA_FRONT);
		/* two cameras at once (README "Two cameras at once"): the front runs as the second camera beside the back */
		two = ocf_second_how(second_on(), second_dead, wanted, s->camera->front, hub_role == ONEIOS_CAMERA_WIDE,
		    hub_role == ONEIOS_CAMERA_FRONT && s->camera->role == ONEIOS_CAMERA_WIDE);
		if (two == OCF_SECOND_JOIN) {
			(void)dark_remove_locked(o);
			second_add_locked(o);
			oneios_camera_say("stream %s: started while the back camera runs for a stream its graph streams (a multi-camera "
			    "session): the second camera beside it, two cameras at once (%u streams on it)", s->camera->name, n_second);
			pthread_mutex_unlock(&lifecycle_lock);
			return 0;
		}
		if (two == OCF_SECOND_SWAP) {
			/* the back takes the hub (its lenses, zoom and photographs are the hub's); the front's streams its graph
			 * streams become the second camera's once the hub runs the back (below) */
			for (unsigned i = 0; i < n_members;) {
				CMBaseObjRef m = members[i];

				if (!ocf_dark_keeps(true, stream_of(m)->given_back) || n_swap >= MAX_STREAMS) {
					i++;
					continue;       /* given back: stopped below, as before */
				}
				stream_stop_locked(m);      /* takes it off members: the same index is the next */
				swap[n_swap++] = m;
			}
			wanted = false;
		}
		if (wanted && !takes) {
			if (!dark_find_locked(o)) {
				dark_add_locked(o);
				oneios_camera_say("stream %s: started while the phone's one camera runs the front for a stream its graph "
				    "streams (a multi-camera session): a dark stream, black frames at the front's times (%u dark)",
				    s->camera->name, n_dark);
			}
			pthread_mutex_unlock(&lifecycle_lock);
			return 0;
		}
		if (wanted) {
			for (unsigned i = 0; i < n_members;) {
				CMBaseObjRef m = members[i];

				if (!ocf_dark_keeps(true, stream_of(m)->given_back)) {
					i++;
					continue;       /* given back: stopped below, as before */
				}
				stream_stop_locked(m);      /* takes it off members: the same index is the next */
				dark_add_locked(m);
				oneios_camera_say("stream %s: its graph still streams it while %s takes the phone's one camera (a "
				    "multi-camera session): a dark stream, black frames at that camera's times (%u dark)",
				    stream_of(m)->camera->name, s->camera->name, n_dark);
			}
		}
	}
	(void)dark_remove_locked(o);
	/* One camera of the phone at a time: the kernel has one client, across all FigCaptureDevice instances. A stream of
	 * another camera stops the hub's members; one of the hub's camera joins them. */
	if (hub_started && (!atomic_load(&hub_running) || hub_role != s->camera->role)) {
		while (n_members > 0) {
			CMBaseObjRef m = members[0];
			bool resume = stream_of(m)->given_back;   /* its graph never sent Stop: it still thinks it streams */

			stream_stop_locked(m);
			stream_of(m)->resume = resume;
		}
		hub_end_locked();
	}
	s->frames = 0;
	atomic_store(&s->running, true);
	first = !hub_started;
	if (!hub_started) {
		hub_role = s->camera->role;
		hub_ask_for(s);
		atomic_store(&hub_running, true);
		if (pthread_create(&hub_thread, NULL, worker, (void *)(uintptr_t)hub_role) != 0) {
			atomic_store(&hub_running, false);
			atomic_store(&s->running, false);
			pthread_mutex_unlock(&lifecycle_lock);
			return ERR_UNSUPPORTED;
		}
		hub_started = true;
	} else {
		oneios_camera_say("stream %s: joins the running camera %u (%u streams on it)", s->camera->name, hub_role, n_members + 1);
	}
	pthread_mutex_lock(&members_lock);
	members[n_members++] = o;
	pthread_mutex_unlock(&members_lock);
	/* two cameras at once: the front's streams the back took the hub from are the second camera's; a hub of the back
	 * that starts while the second camera's streams wait (their hub ended) asks for it again */
	for (unsigned i = 0; i < n_swap; i++) {
		second_add_locked(swap[i]);
		oneios_camera_say("stream %s: its graph still streams it while %s takes the hub (a multi-camera session): the "
		    "second camera beside the back, two cameras at once (%u streams on it)", stream_of(swap[i])->camera->name,
		    s->camera->name, n_second);
	}
	if (first && n_swap == 0 && n_second > 0 && hub_role == ONEIOS_CAMERA_WIDE) {
		second_ask_locked(stream_of(second[0]));
	}
	/* a dark stream of the camera that runs now joins it (dark_promote) */
	for (unsigned i = 0; i < n_dark; i++) {
		if (stream_of(dark[i])->camera->role == hub_role) {
			dispatch_async_f(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), NULL, dark_promote);
			break;
		}
	}
	pthread_mutex_unlock(&lifecycle_lock);
	if (first && s->camera->lens != LENS_NONE) {
		lens_zoom_send(s, stream_lens_zoom(s), "start");   /* the lens that opens the camera: its zoom, not a joining slave's */
	}
	return 0;
}

static OSStatus
stream_start(CMBaseObjRef o)
{
	OSStatus st;

	post(o, CFSTR("StreamStarting"));
	st = stream_begin(o, true);
	if (st == 0) {
		post(o, CFSTR("StreamStarted"));
	}
	return st;
}

static OSStatus
stream_stop_internal(CMBaseObjRef o, bool notify)
{
	if (notify) {
		post(o, CFSTR("StreamStopping"));   /* every Stop, as Jesvi-iOS posts them: the graph waits for StreamStopped */
	}
	pthread_mutex_lock(&lifecycle_lock);
	stream_stop_locked(o);
	stream_of(o)->resume = false;   /* its graph knows it stopped: a Start of its own comes */
	if (!hub_started && (n_dark > 0 || n_second > 0)) {
		/* the camera is free and a multi-camera session's dark stream is still streamed: it gets the camera */
		dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, (int64_t)OCF_DARK_PROMOTE_NS),
		    dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), NULL, dark_promote);
	}
	pthread_mutex_unlock(&lifecycle_lock);
	if (notify) {
		post(o, CFSTR("StreamStopped"));
	}
	return 0;
}

static OSStatus
stream_stop(CMBaseObjRef o)
{
	return stream_stop_internal(o, true);
}

static OSStatus
stream_add_attachments(CMBaseObjRef o, CMSampleBufferRef sbuf, CFDictionaryRef options)
{
	struct stream *s = stream_of(o);
	CVImageBufferRef image = sbuf != NULL ? CMSampleBufferGetImageBuffer(sbuf) : NULL;
	CFTypeRef ours = image != NULL && md_attachment != NULL ? CVBufferCopyAttachment(image, md_attachment, NULL) : NULL;

	(void)options;
	(void)s;
	if (ours != NULL) {
		if (CMGetAttachment(sbuf, md_attachment, NULL) == NULL) {
			CMSetAttachment(sbuf, md_attachment, ours, kCMAttachmentMode_ShouldPropagate);
		}
		CFRelease(ours);
	}
	return 0;
}

static OSStatus
stream_invalidate(CMBaseObjRef o)
{
	return stream_stop_internal(o, true);
}

static void
stream_finalize(CMBaseObjRef o)
{
	struct stream *s = stream_of(o);

	/* Never post notifications on an object being finalized. */
	(void)stream_stop_internal(o, false);
	if (!s->camera->front && s->torch_level > 0.0) {
		s->torch_level = 0.0;
		atomic_store(&global_torch_milli, 0u);
		stream_apply_torch(s, 0u);
	}
	for (int i = 0; i < OUTPUTS; i++) {
		if (s->out[i].config) {
			CFRelease(s->out[i].config);
		}
		if (s->out[i].handler) {
			_Block_release(s->out[i].handler);
		}
		let_go(&s->out[i]);
		still_pool_release(&s->out[i].own_pool);
		still_early_let_go(&s->out[i]);
	}
	if (s->extra_configs) {
		CFRelease(s->extra_configs);
	}
	if (s->extra_enabled) {
		CFRelease(s->extra_enabled);
	}
	if (s->extra_handlers) {
		CFRelease(s->extra_handlers);
	}
	if (s->raw_pool) {
		CFRelease(s->raw_pool);
	}
	if (s->raw_pools) {
		CFRelease(s->raw_pools);
	}
	if (s->raw_retained_counts) {
		CFRelease(s->raw_retained_counts);
	}
	if (s->secondary_config) {
		CFRelease(s->secondary_config);
	}
	if (s->formats) {
		CFRelease(s->formats);
	}
	if (s->supported) {
		CFRelease(s->supported);
	}
	if (s->colour_info) {
		CFRelease(s->colour_info);
	}
	if (s->md_base) {
		CFRelease(s->md_base);
	}
	if (s->md_exposure) {
		CFRelease(s->md_exposure);
	}
	if (s->md_skew) {
		CFRelease(s->md_skew);
	}
	if (s->md_bv) {
		CFRelease(s->md_bv);
	}
	if (s->md_iso) {
		CFRelease(s->md_iso);
	}
	if (s->md_fnumber) {
		CFRelease(s->md_fnumber);
	}
	if (s->md_focal) {
		CFRelease(s->md_focal);
	}
	if (s->md_agc) {
		CFRelease(s->md_agc);
	}
	pthread_mutex_destroy(&s->lock);
}

static CFStringRef
stream_description(CMBaseObjRef o)
{
	return CFStringCreateWithFormat(NULL, NULL, CFSTR("<OneiOSCaptureStream: %s, the phone's camera %u>"), stream_of(o)->camera->name,
	    stream_of(o)->camera->role);
}

static const struct base_class stream_base = {
	1, sizeof(struct stream), NULL, stream_invalidate, stream_finalize, stream_description, stream_copy_property, stream_set_property,
	NULL, { NULL, NULL, NULL }
};
static const struct stream_class stream_derived = { 2, stream_start, stream_stop, stream_add_attachments, { NULL, NULL } };
static const struct vtable stream_vtable = { NULL, &stream_base, &stream_derived };

static CMBaseObjRef
stream_create(CFAllocatorRef allocator, const struct camera *camera)
{
	CMBaseObjRef o = NULL;
	struct stream *s;

	if (derived_create(allocator, &stream_vtable, stream_class_id(), &o) != 0 || o == NULL) {
		oneios_camera_say("the stream of %s cannot be made", camera->name);
		return NULL;
	}
	s = stream_of(o);
	memset(s, 0, sizeof(*s));
	pthread_mutex_init(&s->lock, NULL);
	s->camera = camera;
	s->port = camera->front ? port_front : camera->lens == LENS_SUPERWIDE ? port_superwide : camera->lens == LENS_TELE ? port_tele : port_back;
	s->sensor_id = sensor_id_for(s->port, camera);
	atomic_store(&s->secondary_every, 1u);
	s->min_fps = 2;
	s->max_fps = 30;
	s->zoom = 1;
	s->torch_beam_width = 0.5;
	s->extra_configs = new_dict();
	put(s->extra_configs, "Metadata", default_metadata_config());
	s->extra_enabled = new_dict();
	s->extra_handlers = new_dict();
	for (int i = 0; i < OUTPUTS; i++) {
		s->out[i].name = output_names[i];
	}
	s->out[0].enabled = true;       /* PrimaryScaler defaults enabled unless VideoOutputsEnabled turns it off */
	s->formats = formats_for(camera);
	/* Seed passive advertised outputs in VideoOutputConfigurations/VideoOutputsEnabled (disabled by default,
	 * sized from the stream's first format) so BWMultiStreamCameraSourceNode never sees an absent read when
	 * walking SupportedOutputs on Back or Front streams. */
	int dw = 0, dh = 0;

	active_format_dims(s, &dw, &dh);
	put(s->extra_configs, "Depth", make_metadata_feature_cfg(dw, dh, PF_420F));
	put(s->extra_configs, "StillImageIntermediateTap", make_metadata_feature_cfg(dw, dh, PF_420F));
	put(s->extra_configs, "StillImageRaw", make_metadata_feature_cfg(dw, dh, PF_SENSOR_RAW));
	put(s->extra_configs, "Raw", make_metadata_feature_cfg(dw, dh, PF_SENSOR_RAW));
	put(s->extra_configs, "StillImageQuadra", make_metadata_feature_cfg(dw, dh, PF_SENSOR_RAW));
	put(s->extra_configs, "HueMap", make_metadata_feature_cfg(dw, dh, PF_L008));
	put(s->extra_configs, "FrontEndPyramidScale0", make_metadata_feature_cfg(dw, dh, PF_420F));
	put(s->extra_configs, "FrontEndPyramidScale1", make_metadata_feature_cfg(dw, dh, PF_420F));
	put(s->extra_configs, "SecureSurfaces", make_metadata_feature_cfg(dw, dh, PF_420F));
	put(s->extra_enabled, "Depth", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "StillImageIntermediateTap", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "StillImageRaw", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "Raw", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "StillImageQuadra", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "HueMap", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "FrontEndPyramidScale0", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "FrontEndPyramidScale1", CFRetain(kCFBooleanFalse));
	put(s->extra_enabled, "SecureSurfaces", CFRetain(kCFBooleanFalse));
	s->supported = supported(stream_props, sizeof(stream_props) / sizeof(stream_props[0]));
	if (front_view_matrix(camera)) {
		CFMutableDictionaryRef one = new_dict();

		put(one, "PropertyType", CFStringCreateWithCString(NULL, "Data", kCFStringEncodingUTF8));
		put(one, "ReadWriteStatus", CFStringCreateWithCString(NULL, "ReadOnly", kCFStringEncodingUTF8));
		put((CFMutableDictionaryRef)s->supported, "CameraViewMatrix", one);
	}
	return o;
}

/* ---- the lens groups (FigCaptureSynchronizedStreamsGroup) ---- */

/*
 * A synchronized streams group of back lenses, as H16ISP's (kH16ISPCaptureGroupVTable, read in the 24B156 shared
 * cache: a CMBaseObject with CopyProperty, SetProperty and Finalize, and a group class of version 2 with Stop alone).
 * CMCapture builds V54's virtual devices from them (copySynchronizedStreamsGroupForStreams: the group whose streams are
 * the device's): "Back Dual Wide Camera" (wide and ultra-wide), "Back Dual Camera" (wide and telephoto) and "Back
 * Triple Camera" (all three), which give the Camera app its lens buttons. The properties are those of H16ISP's table
 * (getGroupProperties); what CMCapture sets is kept and read back, the master is followed (lens_master), and a
 * property asked that is not answered is said once ("group: no answer for").
 */
struct group {
	CFArrayRef streams;
	CFMutableDictionaryRef kept;            /* what CMCapture set */
	CFDictionaryRef supported;
	const char *name;
};

struct group_class {
	uint64_t version;               /* 2 */
	OSStatus (*stop)(CMBaseObjRef);
	void *reserved[3];
};

static const struct prop group_props[] = {
	{ "SupportedStreams", "Collection", "ReadOnly" }, { "BaseZoomFactorsByPortType", "Collection", "ReadOnly" },
	/* iOS 27 names the master SynchronizationPrimaryStream (CMCaptureCore's string; "SynchronizationMaster" is gone from
	 * CMCapture 24B156): -[BWFigCaptureSynchronizedStreamsGroup initWithFigCaptureSynchronizedStreamsGroup:...] reads it */
	{ "Extrinsics", "Collection", "ReadOnly" }, { "SynchronizationPrimaryStream", "Collection", "ReadWrite" },
	{ "SynchronizationMaster", "Collection", "ReadWrite" },
	{ "ActiveStreams", "Collection", "ReadWrite" }, { "MinimumMasterToSlaveFrameRateRatio", "Number", "ReadOnly" },
	{ "MasterConfiguration", "Collection", "ReadWrite" }, { "MasterConfigurationSupportedKeys", "Collection", "ReadOnly" },
	{ "MinimumPrimaryToSecondaryFrameRateRatio", "Number", "ReadOnly" },
	{ "PrimaryStreamConfiguration", "Collection", "ReadWrite" },
	{ "PrimaryStreamConfigurationSupportedKeys", "Collection", "ReadOnly" },
	{ "MaximumNumberOfSecondaryStreamsWithoutFrameSkipping", "Number", "ReadOnly" },
	{ "MaximumNumberOfEnabledSecondaryTimeMachines", "Number", "ReadOnly" },
	{ "MaximumNumberOfSecondaryStreamsWithFrameProcessingEnabled", "Number", "ReadOnly" },
	{ "ZoomFactorByPortTypeAndOutput", "Collection", "ReadWrite" },
	{ "MaximumNumberOfSlaveStreamsWithoutFrameSkipping", "Number", "ReadOnly" },
	{ "MaximumNumberOfEnabledSlaveTimeMachines", "Number", "ReadOnly" },
	{ "MaximumNumberOfSlaveStreamsWithFrameProcessingEnabled", "Number", "ReadOnly" },
	{ "MidFrameSynchronizationEnabled", "Boolean", "ReadWrite" }, { "SensorRawOutputBufferPool", "Collection", "ReadWrite" },
	{ "SensorRawOutputBufferPoolRequirements", "Collection", "ReadOnly" },
	{ "ActiveNondisruptiveSwitchingFormatIndexByPortType", "Collection", "ReadWrite" },
	{ "AWBStatisticsAveragingEnabled", "Boolean", "ReadWrite" }, { "SensorRawOutputRetainedBufferCount", "Number", "ReadWrite" },
	{ "AEMatchIntegrationTimes", "Boolean", "ReadWrite" },
	{ "ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements", "Collection", "ReadOnly" },
	{ "SensorRawOutputBufferPools", "Collection", "ReadWrite" }, { "SensorRawOutputRetainedBufferCounts", "Collection", "ReadWrite" },
	{ "AEWindowParamsByPortType", "Collection", "ReadWrite" }, { "AFWindowParamsByPortType", "Collection", "ReadWrite" },
	{ "RegionOfInterestForCameraControlsByPortType", "Collection", "ReadWrite" },
	{ "LumaHistogramRegionOfInterestByPortType", "Collection", "ReadWrite" },
	/* The photo of a device of lenses is asked of the group (group_still_now): without the name here
	 * -[BWFigCaptureSynchronizedStreamsGroup _setProperty:value:] answered -12787 itself, before our set (zm22) */
	{ "StillImageCaptureNow", "Collection", "WriteOnly" },
};

static struct group *
group_of(CMBaseObjRef o)
{
	return derived_storage(o);
}

static bool
group_has(const struct group *g, CFTypeRef stream)
{
	return stream != NULL && g->streams != NULL && CFArrayContainsValue(g->streams, CFRangeMake(0, CFArrayGetCount(g->streams)), stream);
}

/* The zoom of the master's port in ZoomFactorByPortTypeAndOutput ({ port: { output: zoom } } or { port: zoom }). */
static void
group_zoom_follow(const struct group *g, CFTypeRef value)
{
	CMBaseObjRef master = atomic_load(&lens_master);
	CFIndex n = g->streams != NULL ? CFArrayGetCount(g->streams) : 0;

	if (value == NULL || CFGetTypeID(value) != CFDictionaryGetTypeID()) {
		return;
	}
	for (CFIndex i = 0; i < n; i++) {
		CMBaseObjRef o = (CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, i);
		const struct stream *s = stream_of(o);
		CFTypeRef z = CFDictionaryGetValue(value, s->port);

		if ((master != NULL && o != master) || z == NULL) {
			continue;
		}
		if (CFGetTypeID(z) == CFDictionaryGetTypeID()) {
			CFTypeRef p = CFDictionaryGetValue(z, CFSTR("PrimaryScaler"));

			z = p != NULL ? p : NULL;
		}
		if (z != NULL && CFGetTypeID(z) == CFNumberGetTypeID()) {
			lens_zoom_send(s, number_of(z, 1), "group");
			return;
		}
	}
}

/*
 * A lens's place on the camera bump, in millimetres along the phone's long side from the wide lens. These are guesses
 * from the S25 Ultra's layout (the ultra-wide above the wide, the telephoto below it); the HAL gives no extrinsics
 * here. CMCapture uses them for the view and pose matrices of a switch between lenses, not to place the picture.
 */
static float
lens_place_mm(enum lens lens)
{
	switch (lens) {
	case LENS_SUPERWIDE:
		return -11.0f;
	case LENS_TELE:
		return 11.0f;
	default:
		return 0.0f;
	}
}

/*
 * Extrinsics: { port A: { port B: 48 bytes } } for every two ports of the group, a 3x4 row-major float matrix [R | t]
 * from A to B (R the identity, t the lenses' offset in millimetres). -[BWFigVideoCaptureSynchronizedStreamsGroup
 * _getViewAndPoseMatrices] (24B156) copies it at the group's making and fails the group without it (zm1, 2026-12-10:
 * BWFigVideoCaptureSynchronizedStreamsGroup.m:421 err=-12783, BWFigVideoCaptureDevice.m:1566 "synchronizedStreamsGroup",
 * the session's graph not built and a black viewfinder); it reads ext[port][world] or else inverts ext[world][port],
 * and checks the length is 48.
 */
static CFDictionaryRef
group_extrinsics(const struct group *g)
{
	CFMutableDictionaryRef ext = new_dict();
	CFIndex n = CFArrayGetCount(g->streams);

	for (CFIndex a = 0; a < n; a++) {
		const struct stream *sa = stream_of((CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, a));
		CFMutableDictionaryRef row = new_dict();

		for (CFIndex b = 0; b < n; b++) {
			const struct stream *sb = stream_of((CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, b));
			float m[12] = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0 };
			CFDataRef d;

			if (a == b) {
				continue;
			}
			m[7] = lens_place_mm(sa->camera->lens) - lens_place_mm(sb->camera->lens);
			d = CFDataCreate(NULL, (const UInt8 *)m, sizeof(m));
			CFDictionarySetValue(row, sb->port, d);
			CFRelease(d);
		}
		CFDictionarySetValue(ext, sa->port, row);
		CFRelease(row);
	}
	return ext;
}

static OSStatus
group_copy_property(CMBaseObjRef o, CFStringRef key, CFAllocatorRef allocator, void *out)
{
	struct group *g = group_of(o);
	CFTypeRef value = NULL, kept = g->kept != NULL ? CFDictionaryGetValue(g->kept, key) : NULL;

	(void)allocator;
	if (key_is(key, "SupportedPropertiesDictionary")) {
		value = CFRetain(g->supported);
	} else if (key_is(key, "SupportedStreams")) {
		value = CFRetain(g->streams);
	} else if (kept != NULL) {
		value = CFRetain(kept);
	} else if (key_is(key, "ActiveStreams")) {
		value = CFRetain(g->streams);
	} else if (key_is(key, "SynchronizationPrimaryStream") || key_is(key, "SynchronizationMaster")) {
		value = CFRetain(CFArrayGetValueAtIndex(g->streams, 0));
	} else if (key_is(key, "BaseZoomFactorsByPortType")) {
		CFMutableDictionaryRef d = new_dict();

		for (CFIndex i = 0; i < CFArrayGetCount(g->streams); i++) {
			const struct stream *s = stream_of((CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, i));
			CFNumberRef n = number_f(lens_base(s->camera->lens));

			CFDictionarySetValue(d, s->port, n);
			CFRelease(n);
		}
		value = d;
	} else if (key_is(key, "Extrinsics")) {
		value = group_extrinsics(g);
	} else if (key_is(key, "MinimumMasterToSlaveFrameRateRatio") || key_is(key, "MinimumPrimaryToSecondaryFrameRateRatio")) {
		value = number_i(1);
	} else if (key_is(key, "MaximumNumberOfSlaveStreamsWithoutFrameSkipping") ||
	    key_is(key, "MaximumNumberOfSlaveStreamsWithFrameProcessingEnabled") ||
	    key_is(key, "MaximumNumberOfSecondaryStreamsWithoutFrameSkipping") ||
	    key_is(key, "MaximumNumberOfSecondaryStreamsWithFrameProcessingEnabled")) {
		value = number_i(CFArrayGetCount(g->streams) - 1);
	} else if (key_is(key, "MaximumNumberOfEnabledSlaveTimeMachines") ||
	    key_is(key, "MaximumNumberOfEnabledSecondaryTimeMachines")) {
		value = number_i(0);
	} else if (key_is(key, "ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements")) {
		/*
		 * -[BWFigVideoCaptureDevice _sensorRawPoolsRequirements] asks the group, not a stream, on a device of lenses
		 * (isBravoVariant), and enumerates the answer as the stream's: an array of pool requirement dictionaries. Without
		 * it, BWFigVideoCaptureDevice.m:8651 err=-12783 and sensorRawPixelFormat asserted (zm5, 2026-12-10). Each lens's
		 * own answer, one after the other.
		 */
		CFMutableArrayRef all = CFArrayCreateMutable(NULL, 0, &kCFTypeArrayCallBacks);
		CFStringRef per_stream = CFSTR("ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements");

		for (CFIndex i = 0; i < CFArrayGetCount(g->streams); i++) {
			CMBaseObjRef s = (CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, i);
			CFTypeRef one = NULL;

			if (stream_copy_property(s, per_stream, NULL, &one) == 0 && one != NULL) {
				if (CFGetTypeID(one) == CFArrayGetTypeID()) {
					CFArrayAppendArray(all, one, CFRangeMake(0, CFArrayGetCount(one)));
				} else if (CFGetTypeID(one) == CFDictionaryGetTypeID()) {
					CFArrayAppendValue(all, one);
				}
				CFRelease(one);
			}
		}
		value = all;
	} else if (key_is(key, "PrimaryStreamConfigurationSupportedKeys")) {
		const void *keys[] = { CFSTR("PrimaryStream"), CFSTR("SecondaryStreamConfigurationByPortType"),
			CFSTR("AutoExposureControlStream"), CFSTR("AutoFocusControlStream"), CFSTR("AutoWhiteBalanceControlStream") };

		value = CFArrayCreate(NULL, keys, sizeof(keys) / sizeof(keys[0]), &kCFTypeArrayCallBacks);
	} else if (key_is(key, "MidFrameSynchronizationEnabled") || key_is(key, "AWBStatisticsAveragingEnabled") ||
	    key_is(key, "AEMatchIntegrationTimes")) {
		value = CFRetain(kCFBooleanFalse);
	} else if (key_is(key, "MasterConfigurationSupportedKeys")) {
		value = CFArrayCreate(NULL, NULL, 0, &kCFTypeArrayCallBacks);
	} else {
		say_once("group: no answer for", key, NULL);
		return ERR_NOT_AVAILABLE;
	}
	*(CFTypeRef *)out = value;
	return 0;
}

/*
 * StillImageCaptureNow on a group. On the Triple camera (SuperBravo) -[BWFigVideoCaptureDevice
 * _captureStillImageNowOnStreamWithOptions:captureStreamProperties:] sets it on the group, not on a stream, and
 * -[BWFigCaptureSynchronizedStreamsGroup _setProperty:value:] answered -12787 itself for a name the group did not list:
 * zm22 (2026-12-10), "still device: InProgress -> Idle" then BWStillImageCoordinatorNode _flushStillImageRequestWithError:
 * -12787, no photo. The value (_ubConvertStillImageCaptureSettings:useSynchronizedStreamsGroup:YES...) is { port type:
 * that lens's options }: each lens named takes its own StillImageCaptureNow. A value not keyed by port goes whole to
 * the lens the group follows.
 */
static OSStatus
group_still_now(const struct group *g, CFTypeRef value)
{
	CFIndex n = g->streams != NULL ? CFArrayGetCount(g->streams) : 0, given = 0;
	CMBaseObjRef master = atomic_load(&lens_master);
	OSStatus err = 0;

	for (CFIndex i = 0; value != NULL && CFGetTypeID(value) == CFDictionaryGetTypeID() && i < n; i++) {
		CMBaseObjRef o = (CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, i);
		CFTypeRef options = CFDictionaryGetValue(value, stream_of(o)->port);
		OSStatus e;

		if (options == NULL) {
			continue;
		}
		e = stream_set_property(o, CFSTR("StillImageCaptureNow"), options);
		err = err != 0 ? err : e;
		given++;
		oneios_camera_say("group %s: a photograph asked of %s", g->name, stream_of(o)->camera->name);
	}
	if (given > 0) {
		return err;
	}
	if (master == NULL || !group_has(g, master)) {
		master = n > 0 ? (CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, 0) : NULL;
	}
	if (master == NULL) {
		return ERR_NOT_AVAILABLE;
	}
	oneios_camera_say("group %s: a photograph asked of %s (options not by port)", g->name, stream_of(master)->camera->name);
	return stream_set_property(master, CFSTR("StillImageCaptureNow"), value);
}

/*
 * The secondary lenses of a group's PrimaryStreamConfiguration (MasterConfiguration before iOS 27): its
 * SecondaryStreamConfigurationByPortType (SlaveConfigurationByPortType) is { port type: { PrimaryToSecondaryFrameRateRatio,
 * StreamingOutputsEnabled, FrameSkippingEnabled, ... } }, what -[BWFigVideoCaptureSynchronizedStreamsGroup
 * setMasterStream:allStreams:] logs as "Secondary stream configuration". The stream's own
 * SynchronizedStreamsSecondaryStreamConfiguration never came (zm34, 2026-12-10), so the hub gave the telephoto
 * (StreamingOutputsEnabled 0, one frame in 15) and the ultra wide every frame too: three 12 MP scalings a frame. Each lens
 * named takes its ratio (secondary_every_of) and, with StreamingOutputsEnabled 0, no frames on its outputs (a photograph
 * asked of it still gets one); a lens not named (the primary) gets every frame. Said when a lens's share changes.
 */
static void
group_secondaries(const struct group *g, CFDictionaryRef primary_config)
{
	CFTypeRef by_port = CFDictionaryGetValue(primary_config, CFSTR("SecondaryStreamConfigurationByPortType"));
	CFIndex n = g->streams != NULL ? CFArrayGetCount(g->streams) : 0;

	static int keep_all = -1, master_only = -1;

	/*
	 * One host stream, the master's picture alone (2026-12-11, docs/camera-redesign.md B1; zm116). Photo mode names one
	 * secondary with StreamingOutputsEnabled 1 at ratio 1 (the ultra-wide beside the wide), and the hub scaled every HAL
	 * frame a second time into that lens's PrimaryScaler buffer: the same picture as the master's, cropped (one host
	 * stream feeds every lens: lens_place). That is half the hub's scaling, 9 more preview buffers of the group's one
	 * pool (49 MiB wired, and the Metal runtime's converted image of each once the graph textures it) and the preview
	 * stitcher's registration of two identical pictures (BWAdaptiveCorrectionPreviewRegistration's asserts at each
	 * zoom). Video mode already runs on the master alone (CMCapture's own StreamingOutputsEnabled 0), and the
	 * master's frames carry the secondary's metadata (md_share_only) for BWBravoStreamSelector. So a secondary lens of
	 * such a group is given no frames on its streaming outputs whatever CMCapture's configuration says
	 * (ocf_secondary_off); a photograph asked of it still gets its frames (stream_wants_still), and the lens that
	 * becomes the master gets every frame from that moment. Boot argument oneios-camera-secondaries=config: CMCapture's
	 * StreamingOutputsEnabled as it is (camera-lens13).
	 */
	if (master_only < 0) {
		master_only = !oneios_camera_boot_arg("oneios-camera-secondaries=config");
		oneios_camera_say(master_only ? "lens: a secondary lens of a group fed by one host stream is given no streaming "
		    "frames (the master's picture alone, as video mode; oneios-camera-secondaries=config: CMCapture's "
		    "StreamingOutputsEnabled, as camera-lens13)" : "oneios-camera-secondaries=config: a secondary lens streams as "
		    "CMCapture's StreamingOutputsEnabled says (as camera-lens13)");
	}
	if (keep_all < 0) {
		keep_all = oneios_camera_boot_arg("oneios-camera-secondaries=all");
		if (keep_all) {
			oneios_camera_say("oneios-camera-secondaries=all: every back lens gets every frame (the group's secondary configuration not applied)");
		}
	}
	if (keep_all) {
		return;
	}
	if (by_port == NULL) {
		by_port = CFDictionaryGetValue(primary_config, CFSTR("SlaveConfigurationByPortType"));
	}
	if (by_port != NULL && CFGetTypeID(by_port) != CFDictionaryGetTypeID()) {
		by_port = NULL;
	}
	unsigned lenses = 0, offs = 0, config_offs = 0, streaming;

	for (CFIndex i = 0; i < n; i++) {
		struct stream *s = stream_of((CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, i));
		CFTypeRef config = by_port != NULL && s->port != NULL ? CFDictionaryGetValue(by_port, s->port) : NULL;
		CFTypeRef streaming = config != NULL && CFGetTypeID(config) == CFDictionaryGetTypeID() ?
		    CFDictionaryGetValue(config, CFSTR("StreamingOutputsEnabled")) : NULL;
		unsigned every = secondary_every_of(config);
		bool config_off = streaming != NULL && !(CFGetTypeID(streaming) == CFBooleanGetTypeID() ? CFBooleanGetValue(streaming) :
		    number_of(streaming, 1) != 0);
		/* a lens (LENS_WIDE, LENS_SUPERWIDE, LENS_TELE) is listed only when one host stream is cut into the lenses */
		bool off = ocf_secondary_off(config_off, config != NULL, s->camera->lens != LENS_NONE, master_only != 0);

		bool every_changed = atomic_exchange(&s->secondary_every, every) != every;
		bool off_changed = atomic_exchange(&s->streaming_off, off) != off;

		if (every_changed || off_changed) {
			oneios_camera_say("group %s: %s: one frame in %u%s%s", g->name, s->camera->name, every,
			    config == NULL ? " (the primary)" : " (a secondary)", !off ? "" : config_off ?
			    ", none on its streaming outputs" : ", none on its streaming outputs (CMCapture asked them: one host stream "
			    "feeds every lens, the master's picture alone)");
		}
		if (s->camera->lens != LENS_NONE) {
			lenses++, offs += off ? 1u : 0u, config_offs += config_off ? 1u : 0u;
		}
	}
	/* the lenses whose buffers the group's one preview pool holds (share_streaming_cap) */
	streaming = ocf_share_streaming(lenses, offs);
	if (lenses >= 2) {
		atomic_store(&share_streaming_config, ocf_share_streaming(lenses, config_offs));
	}
	if (lenses >= 2 && atomic_exchange(&share_streaming_now, streaming) != streaming && share_streaming_cap_on() &&
	    !share_two_always()) {
		oneios_camera_say("lens: group %s streams %u of its %u lenses on their outputs: the group's one preview pool "
		    "holds %u lens%s buffers (the master alone; with oneios-camera-secondaries=config photo's master and a secondary; "
		    "oneios-camera-share-lenses=2: two always)", g->name, lenses - offs < 1 ? 1 : lenses - offs, lenses, streaming,
		    streaming == 1 ? "'s" : "es'");
	}
}

static OSStatus
group_set_property(CMBaseObjRef o, CFStringRef key, CFTypeRef value)
{
	struct group *g = group_of(o);

	if (key_is(key, "StillImageCaptureNow")) {
		/* a command, not kept (group_copy_property would answer it back) */
		return group_still_now(g, value);
	}
	if (value != NULL) {
		CFDictionarySetValue(g->kept, key, value);
	} else {
		CFDictionaryRemoveValue(g->kept, key);
	}
	if ((key_is(key, "PrimaryStreamConfiguration") || key_is(key, "MasterConfiguration")) && value != NULL &&
	    CFGetTypeID(value) == CFDictionaryGetTypeID()) {
		group_secondaries(g, value);
		/* its PrimaryStream (iOS 27; "Master" before) is the lens the group follows, as SynchronizationPrimaryStream */
		CFTypeRef primary = CFDictionaryGetValue(value, CFSTR("PrimaryStream"));

		value = primary != NULL ? primary : CFDictionaryGetValue(value, CFSTR("Master"));
		key = CFSTR("SynchronizationPrimaryStream");
	}
	if (key_is(key, "SynchronizationPrimaryStream") || key_is(key, "SynchronizationMaster")) {
		if (value != NULL && group_has(g, value)) {
			CMBaseObjRef master = (CMBaseObjRef)(uintptr_t)value;
			CMBaseObjRef was = atomic_exchange(&lens_master, master);

			/* a lens switch: the hub measures its frames (hub_switch_note, "Lens switches") */
			if (was != NULL && was != master) {
				uint64_t at = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);

				atomic_store(&lens_master_change_ns, at);
				atomic_store(&lens_switch_by_zoom, false);
				atomic_store(&lens_switch_ns, at);
				lens_trace_begin(at);
				cover_arm();
			}
			oneios_camera_say("group %s: the master is %s", g->name, stream_of(master)->camera->name);
			lens_zoom_send(stream_of(master), stream_lens_zoom(stream_of(master)), "master");
		}
		return 0;
	}
	if (key_is(key, "ZoomFactorByPortTypeAndOutput")) {
		group_zoom_follow(g, value);
		return 0;
	}
	say_once("group: set", key, value);
	return 0;
}

/* The group's Stop: its streams stop (H16ISPCaptureGroupStop stops the streams of the group). */
static OSStatus
group_stop(CMBaseObjRef o)
{
	struct group *g = group_of(o);

	oneios_camera_say("group %s: stop", g->name);
	for (CFIndex i = 0; i < CFArrayGetCount(g->streams); i++) {
		CMBaseObjRef s = (CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(g->streams, i);

		if (atomic_load(&stream_of(s)->running)) {
			(void)stream_stop(s);
		}
	}
	return 0;
}

static void
group_finalize(CMBaseObjRef o)
{
	struct group *g = group_of(o);

	if (g->streams) {
		CFRelease(g->streams);
	}
	if (g->kept) {
		CFRelease(g->kept);
	}
	if (g->supported) {
		CFRelease(g->supported);
	}
}

static OSStatus
group_invalidate(CMBaseObjRef o)
{
	(void)o;
	return 0;
}

static CFStringRef
group_description(CMBaseObjRef o)
{
	return CFStringCreateWithFormat(NULL, NULL, CFSTR("<OneiOSCaptureGroup %s>"), group_of(o)->name);
}

static const struct base_class group_base = {
	1, sizeof(struct group), NULL, group_invalidate, group_finalize, group_description, group_copy_property, group_set_property,
	NULL, { NULL, NULL, NULL }
};
static const struct group_class group_derived = { 2, group_stop, { NULL, NULL, NULL } };
static const struct vtable group_vtable = { NULL, &group_base, &group_derived };

/* A group of the given lenses when the device has a stream for each (V54's virtual device `name`), else NULL. */
static CMBaseObjRef
group_create(CFAllocatorRef allocator, const char *name, CMBaseObjRef const *streams, unsigned n_streams, const enum lens *lenses,
    unsigned n_lenses)
{
	CMBaseObjRef chosen[3], o = NULL;
	struct group *g;

	for (unsigned l = 0; l < n_lenses; l++) {
		chosen[l] = NULL;
		for (unsigned i = 0; i < n_streams; i++) {
			if (stream_of(streams[i])->camera->lens == lenses[l]) {
				chosen[l] = streams[i];
			}
		}
		if (chosen[l] == NULL) {
			return NULL;
		}
	}
	if (derived_create(allocator, &group_vtable, group_class_id(), &o) != 0 || o == NULL) {
		oneios_camera_say("the group %s cannot be made", name);
		return NULL;
	}
	g = group_of(o);
	memset(g, 0, sizeof(*g));
	g->name = name;
	g->streams = CFArrayCreate(NULL, (const void **)chosen, (CFIndex)n_lenses, &kCFTypeArrayCallBacks);
	g->kept = new_dict();
	g->supported = supported(group_props, sizeof(group_props) / sizeof(group_props[0]));
	return o;
}

/* V54's lens groups that the device's streams make: the wide one first, as the master a group starts with. */
static CFArrayRef
lens_groups(CFAllocatorRef allocator, CMBaseObjRef const *streams, unsigned n)
{
	static const enum lens dual_wide[] = { LENS_WIDE, LENS_SUPERWIDE }, dual[] = { LENS_WIDE, LENS_TELE },
	    triple[] = { LENS_WIDE, LENS_SUPERWIDE, LENS_TELE };
	CFMutableArrayRef all = CFArrayCreateMutable(NULL, 0, &kCFTypeArrayCallBacks);
	CMBaseObjRef g[3];

	if (group_class_id == NULL) {
		return all;
	}
	/*
	 * The largest first: -[BWFigCaptureDevice copySynchronizedStreamsGroupForStreams:] takes the first group whose stream
	 * set passes its test against the asked streams. With Dual Wide first, the Triple device's three streams got a group
	 * without the telephoto, whose stream mapper had no BW stream for it: -[BWFigCaptureSynchronizedStreamsGroup
	 * setActiveStreams:] inserted nil and cameracaptured aborted at every start (zm3, 2026-12-10).
	 */
	g[0] = group_create(allocator, "Back Triple Camera", streams, n, triple, 3);
	g[1] = group_create(allocator, "Back Dual Camera", streams, n, dual, 2);
	g[2] = group_create(allocator, "Back Dual Wide Camera", streams, n, dual_wide, 2);
	for (int i = 0; i < 3; i++) {
		if (g[i] != NULL) {
			CFArrayAppendValue(all, g[i]);
			oneios_camera_say("the device made: group %s", group_of(g[i])->name);
			CFRelease(g[i]);
		}
	}
	return all;
}

/* ---- the device ---- */
struct device {
	CFArrayRef streams;
	CFArrayRef groups;              /* SupportedSynchronizedStreamsGroups: the lens groups (lens_groups) */
	CFDictionaryRef supported;
};

static OSStatus
device_copy_property(CMBaseObjRef o, CFStringRef key, CFAllocatorRef allocator, void *out)
{
	struct device *d = derived_storage(o);
	CFTypeRef value;

	(void)allocator;
	if (key_is(key, "StreamArray")) {
		value = CFRetain(d->streams);
	} else if (key_is(key, "Clock")) {
		value = CFRetain(CMClockGetHostTimeClock());
	} else if (key_is(key, "SupportedPropertiesDictionary")) {
		value = CFRetain(d->supported);
	} else if (key_is(key, "FocalLengthCharacterization")) {
		/* One entry per lens module, the shape FigMotionProcessingUtilities walks (read in the 24B156 shared cache):
		 * every scalar a CFNumber - ModuleIDSchemeVersion, the module IDs (ours equal the stream's sensor ID, see
		 * stream_copy_property's ModuleInfo), GravityFactor, and LensCoefficients [{LensID, LensCoefficient[2]}].
		 * With it FigMotionGetCameraCharacterizationData (FigMotionProcessingUtilities.c:1756) finds a compliant
		 * entry for the requested LensID instead of asserting "value && ( CFNumberGetTypeID() == CFGetTypeID(
		 * value ) )" (:1860, err=-12783), which made BWMultiStreamCameraSourceNode.m:1777 fail -12780 and spin
		 * Camera.app's session recovery on a black viewfinder (phone 2026-12-03/04, 11 assert pairs per session).
		 * The coefficients are the gravitational default's shape, not calibration: Camera.app's field of view is
		 * driven by the stream's FocalLength and the formats, as before. */
		struct stream *s = d->streams != NULL && CFArrayGetCount(d->streams) > 0 ?
		    stream_of((CMBaseObjRef)(uintptr_t)CFArrayGetValueAtIndex(d->streams, 0)) : NULL;
		CFMutableDictionaryRef coeffs, entry;
		CFMutableArrayRef coeff_list, all;
		CFArrayRef lc;
		CFNumberRef id, grav, num[2];

		id = number_i(s != NULL ? s->sensor_id : 0);
		grav = number_f(1.0);
		num[0] = number_f(s != NULL ? s->camera->focal_length : 3.0);
		num[1] = number_f(0.0);
		coeffs = new_dict();
		CFDictionarySetValue(coeffs, CFSTR("LensID"), id);
		lc = CFArrayCreate(NULL, (const void **)num, 2, &kCFTypeArrayCallBacks);
		CFDictionarySetValue(coeffs, CFSTR("LensCoefficient"), lc);
		CFRelease(lc);
		coeff_list = CFArrayCreateMutable(NULL, 0, &kCFTypeArrayCallBacks);
		CFArrayAppendValue(coeff_list, coeffs);
		entry = new_dict();
		CFNumberRef ver = number_i(1);
		CFDictionarySetValue(entry, CFSTR("ModuleIDSchemeVersion"), ver);
		CFRelease(ver);
		CFDictionarySetValue(entry, CFSTR("ModuleLensID"), id);
		CFDictionarySetValue(entry, CFSTR("ModuleActuatorID"), id);
		CFDictionarySetValue(entry, CFSTR("ModuleIntegratorID"), id);
		CFDictionarySetValue(entry, CFSTR("GravityFactor"), grav);
		CFDictionarySetValue(entry, CFSTR("LensCoefficients"), coeff_list);
		all = CFArrayCreateMutable(NULL, 0, &kCFTypeArrayCallBacks);
		CFArrayAppendValue(all, entry);
		CFRelease(coeffs);
		CFRelease(coeff_list);
		CFRelease(entry);
		CFRelease(grav);
		CFRelease(num[0]);
		CFRelease(num[1]);
		CFRelease(id);
		value = all;
	} else if (key_is(key, "SupportedSynchronizedStreamsGroups") && d->groups != NULL) {
		value = CFRetain(d->groups);
	} else if (key_is(key, "SupportedSynchronizedStreamsGroups") || key_is(key, "SupportedISPProcessionSessionTypes")) {
		value = CFArrayCreate(NULL, NULL, 0, &kCFTypeArrayCallBacks);
	} else if (key_is(key, "ClientIsActive")) {
		value = CFRetain(kCFBooleanTrue);
	} else {
		say_once("device: no answer for", key, NULL);
		return ERR_NOT_AVAILABLE;
	}
	*(CFTypeRef *)out = value;
	return 0;
}

static OSStatus
device_set_property(CMBaseObjRef o, CFStringRef key, CFTypeRef value)
{
	(void)o;
	say_once("device: set (taken, not used)", key, value);
	return 0;
}

/*
 * A stream given back while it streams (zm31, 2026-12-10). At a switch of the Camera app's mode (PHOTO to VIDEO) the
 * vendor gives the streams back and asks for them again 0.1 s later, with the stream still streaming as far as
 * BWFigCaptureStream knows: the new graph's source nodes never call Start on it. The plug-in stopped the stream at the
 * give-back (posting StreamStopped), so the hub ended ("the frames stopped (20)"), no Start came, and the preview froze
 * for the rest of the session (the video recorded no frame, its timer at 00:00:00). Now a stream given back while it
 * streams keeps the camera open: its outputs get no frame (the old graph's handlers) until the new graph sets its
 * outputs (VideoOutputConfigurations, VideoOutputsEnabled, VideoOutputHandlers) or starts it; it is stopped as before
 * (StreamStopping, StreamStopped, the camera closed) when it is not asked for again within GIVE_BACK_GRACE_NS.
 */
#define GIVE_BACK_GRACE_NS (3ull * NSEC_PER_SEC)

struct give_back_check {
	CMBaseObjRef stream;
	unsigned gen;
};

static void
give_back_expired(void *context)
{
	struct give_back_check *c = context;
	struct stream *s = stream_of(c->stream);
	bool stop;

	pthread_mutex_lock(&lifecycle_lock);
	stop = s->given_back && s->give_back_gen == c->gen && atomic_load(&s->running);
	s->given_back = stop ? false : s->given_back;
	pthread_mutex_unlock(&lifecycle_lock);
	if (stop) {
		oneios_camera_say("stream %s: given back and not asked for again in %llu s: stopped", s->camera->name,
		    GIVE_BACK_GRACE_NS / NSEC_PER_SEC);
		(void)stream_stop(c->stream);
	}
	CFRelease(c->stream);
	free(c);
}

/* stream_set_property: the new graph set an output property of a stream it was given back with: frames go to it again. */
static void
stream_rearm_after_give_back(CMBaseObjRef o, CFStringRef key)
{
	struct stream *s = stream_of(o);
	bool rearm, resume;
	char name[40] = "";

	pthread_mutex_lock(&lifecycle_lock);
	if (s->rearm) {
		s->rearm_seen |= key_is(key, "VideoOutputHandlers") ? 1u : key_is(key, "VideoOutputConfigurations") ? 2u : 4u;
	}
	rearm = s->rearm && (atomic_load(&s->running) || s->resume) && (s->rearm_seen & 4u || s->rearm_seen == 3u);
	resume = rearm && s->resume && !atomic_load(&s->running);
	if (rearm) {
		s->rearm = false;
		s->resume = false;
	}
	pthread_mutex_unlock(&lifecycle_lock);
	if (!rearm) {
		return;
	}
	(void)CFStringGetCString(key, name, sizeof(name), kCFStringEncodingUTF8);
	if (resume) {
		/* the camera another camera's Start closed (zm179's flip back to the rear): opened again as a Start would */
		oneios_camera_say("stream %s: the new graph set %s: the camera another camera's start closed is opened again "
		    "(its graph never stopped it, so no Start comes)", s->camera->name, name);
		(void)stream_begin(o, true);
		return;
	}
	pthread_mutex_lock(&s->lock);
	atomic_store(&s->graph_running, true);
	pthread_mutex_unlock(&s->lock);
	oneios_camera_say("stream %s: the new graph set %s: its frames go on (the stream kept streaming across the switch)",
	    s->camera->name, name);
}

static OSStatus
device_request_streams(CMBaseObjRef o, CFArrayRef streams, CFDictionaryRef options)
{
	struct device *d = derived_storage(o);

	(void)options;
	oneios_camera_say("device: streams asked for (%ld)", streams ? (long)CFArrayGetCount(streams) : 0L);
	/*
	 * The vendor reserves the streams for each device it publishes too (every start of cameracaptured), not only for a
	 * capture session: HakiOS opened the camera here, so each start of cameracaptured opened the phone's camera for
	 * frames nobody took ("reading frames through AppleH9CamIn", then "no frame", phone 2026-11-23). The camera is
	 * opened by the graph's Start (stream_start) only; a stream given back while it streams is kept (above).
	 */
	for (CFIndex i = 0; streams != NULL && d->streams != NULL && i < CFArrayGetCount(streams); i++) {
		CMBaseObjRef stream = (CMBaseObjRef)CFArrayGetValueAtIndex(streams, i);
		struct stream *s;
		bool kept, resume;

		if (!CFArrayContainsValue(d->streams, CFRangeMake(0, CFArrayGetCount(d->streams)), stream)) {
			continue;
		}
		s = stream_of(stream);
		pthread_mutex_lock(&lifecycle_lock);
		kept = s->given_back && atomic_load(&s->running);
		if (kept) {
			s->given_back = false;
			s->give_back_gen++;     /* the pending stop is cancelled */
			s->rearm = true;
			s->rearm_seen = 0;
		}
		resume = !kept && s->resume && !atomic_load(&s->running);
		if (resume) {
			s->rearm = true;  /* opened again once the new graph sets its outputs */
			s->rearm_seen = 0;
		}
		pthread_mutex_unlock(&lifecycle_lock);
		if (kept) {
			oneios_camera_say("stream %s: asked for again while it streams: kept streaming for the new graph", s->camera->name);
		}
		if (resume) {
			oneios_camera_say("stream %s: asked for again after another camera's start closed it while given back: opened "
			    "again when the new graph sets its outputs", s->camera->name);
		}
	}
	return 0;
}

static OSStatus
device_relinquish_streams(CMBaseObjRef o, CFArrayRef streams, CFDictionaryRef options)
{
	static unsigned said;
	struct device *d = derived_storage(o);

	(void)options;
	if (said++ < 5) {
		oneios_camera_say("device: streams given back (%ld)", streams ? (long)CFArrayGetCount(streams) : 0L);
	}
	/* A stream given back is not read by its graph any more: no frames to its outputs; the camera is closed when it
	 * is not asked for again within GIVE_BACK_GRACE_NS (give_back_expired). */
	for (CFIndex i = 0; streams != NULL && d->streams != NULL && i < CFArrayGetCount(streams); i++) {
		CMBaseObjRef stream = (CMBaseObjRef)CFArrayGetValueAtIndex(streams, i);
		struct stream *s;
		struct give_back_check *c;

		if (!CFArrayContainsValue(d->streams, CFRangeMake(0, CFArrayGetCount(d->streams)), stream)) {
			continue;
		}
		s = stream_of(stream);
		pthread_mutex_lock(&lifecycle_lock);
		if (dark_find_locked(stream) || second_find_locked(stream)) {
			/* a multi-camera session's dark stream: no black frames to a graph that reads it no more; no Stop came, so
			 * the next graph sends no Start (resume, as for a stream another camera's Start closed) */
			stream_stop_locked(stream);
			s->resume = true;
		}
		pthread_mutex_unlock(&lifecycle_lock);
		if (!atomic_load(&s->running)) {
			continue;
		}
		c = calloc(1, sizeof(*c));
		if (c == NULL) {
			(void)stream_stop(stream);
			continue;
		}
		pthread_mutex_lock(&s->lock);
		atomic_store(&s->graph_running, false);
		s->stills_wanted = 0;
		s->stream_n = 0;
		s->evm_asked = s->evm_failed = false;
		pthread_mutex_unlock(&s->lock);
		pthread_mutex_lock(&lifecycle_lock);
		s->given_back = true;
		s->rearm = false;
		c->gen = ++s->give_back_gen;
		pthread_mutex_unlock(&lifecycle_lock);
		c->stream = (CMBaseObjRef)CFRetain(stream);
		dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, (int64_t)GIVE_BACK_GRACE_NS),
		    dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), c, give_back_expired);
		oneios_camera_say("stream %s: given back while it streams: the camera stays open %llu s for the next graph",
		    s->camera->name, GIVE_BACK_GRACE_NS / NSEC_PER_SEC);
	}
	pthread_mutex_lock(&lifecycle_lock);
	if (n_dark > 0) {
		/* the running camera's streams given back and a dark stream still streamed: it gets the camera (dark_promote) */
		dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, (int64_t)OCF_DARK_PROMOTE_NS),
		    dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), NULL, dark_promote);
	}
	pthread_mutex_unlock(&lifecycle_lock);
	return 0;
}

static OSStatus
device_invalidate(CMBaseObjRef o)
{
	(void)o;
	return 0;
}

static void
device_finalize(CMBaseObjRef o)
{
	struct device *d = derived_storage(o);

	if (d->streams) {
		CFRelease(d->streams);
	}
	if (d->groups) {
		CFRelease(d->groups);
	}
	if (d->supported) {
		CFRelease(d->supported);
	}
}

static CFStringRef
device_description(CMBaseObjRef o)
{
	(void)o;
	return CFRetain(CFSTR("<OneiOSCaptureDevice: the phone's cameras through xnuhost>"));
}

static const struct base_class device_base = {
	1, sizeof(struct device), NULL, device_invalidate, device_finalize, device_description, device_copy_property, device_set_property,
	NULL, { NULL, NULL, NULL }
};
static const struct device_class device_derived = { 3, NULL, device_request_streams, device_relinquish_streams, NULL, { NULL, NULL, NULL } };
static const struct vtable device_vtable = { NULL, &device_base, &device_derived };

/* Which of the known cameras the kernel has: from its list, or cached across -EBUSY, or the back one. */
static unsigned
cameras_there(const struct camera **out)
{
	static uint32_t cached_mask;
	static bool cached_valid;
	oneios_camera_reader r;
	struct oc_camera list[OC_MAX_CAMERAS];
	unsigned n = 0, have = 0;
	uint32_t mask = 0;
	int e = oneios_camera_reader_open(&r, NULL);

	if (e == 0) {
		have = oneios_camera_reader_cameras(&r, list, OC_MAX_CAMERAS);
		oneios_camera_reader_close(&r);
		for (unsigned k = 0; k < MAX_STREAMS; k++) {
			for (unsigned i = 0; i < have; i++) {
				if (list[i].role == known[k].role) {
					mask |= 1u << k;
				}
			}
		}
		if (mask != 0) {
			pthread_mutex_lock(&lifecycle_lock);
			cached_mask = mask;
			cached_valid = true;
			for (unsigned i = 0; i < have; i++) {
				if (list[i].role < 8) {
					cam_max_w[list[i].role] = list[i].max_width;   /* the hub's asks stay within it */
					cam_max_h[list[i].role] = list[i].max_height;
				}
			}
			pthread_mutex_unlock(&lifecycle_lock);
		}
	} else if (e == -EBUSY) {
		/* Another stream holds the single kernel client: reuse the previously discovered camera set. */
		pthread_mutex_lock(&lifecycle_lock);
		if (cached_valid) {
			mask = cached_mask;
		}
		pthread_mutex_unlock(&lifecycle_lock);
	} else {
		oneios_camera_say("the kernel's camera: %s", strerror(-e));
		return 0;
	}
	for (unsigned k = 0; k < MAX_STREAMS; k++) {
		bool listed = mask != 0 ? (mask & (1u << k)) != 0 : known[k].role == ONEIOS_CAMERA_WIDE;

		if (listed && (known[k].lens == LENS_SUPERWIDE || known[k].lens == LENS_TELE)) {
			listed = lenses_usable();   /* fed by the wide camera at the HAL's zoom: only with a host that takes it */
		}

		if (listed) {
			out[n++] = &known[k];
		}
	}
	return n;
}

/*
 * Who ends the process (zm68: cameracaptured exit(1) 0.4 s after a photograph's "Missing or incorrect global CCM",
 * nothing said before; CMCapture's only exit call is BWDeferredTransactionBroker's exit(0)). An atexit handler runs on
 * the thread that called exit, so its backtrace names the caller. A lasting line, once, at the process's end:
 * `exit: the process ends (footprint N MiB), called from ADDRESSES (exit is at A)` (`oneios-tool sym` names them). Then one line a frame:
 * `exit: called from N: image symbol+off (address)`.
 */
static void
exit_say(void)
{
	void *frames[20];
	int n = backtrace(frames, 20);
	task_vm_info_data_t vm;
	mach_msg_type_number_t count = TASK_VM_INFO_COUNT;
	unsigned long long footprint = 0;

	if (task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&vm, &count) == KERN_SUCCESS) {
		footprint = vm.phys_footprint;
	}
	/* The addresses first, in one line and before any dladdr (zm69: another thread faulted 3 ms into the exit and the
	 * per-frame lines never came); `oneios-tool sym` names them, `exit` itself gives the cache's slide. */
	{
		char raw[420];
		int at = 0;

		for (int i = 1; i < n && at < (int)sizeof(raw) - 20; i++) {
			at += snprintf(raw + at, sizeof(raw) - (size_t)at, " %p", frames[i]);
		}
		oneios_camera_say("exit: the process ends (footprint %llu MiB), called from%s (exit is at %p); %d frames follow",
		    footprint >> 20, raw, (void *)&exit, n > 1 ? n - 1 : 0);
	}
	for (int i = 1; i < n; i++) {
		Dl_info info = { 0 };
		const char *image = "?", *slash;

		if (dladdr(frames[i], &info) != 0 && info.dli_fname != NULL) {
			image = (slash = strrchr(info.dli_fname, '/')) != NULL ? slash + 1 : info.dli_fname;
		}
		if (info.dli_sname != NULL && info.dli_saddr != NULL) {
			oneios_camera_say("exit: called from %d: %s %s+0x%lx (%p)", i, image, info.dli_sname,
			    (unsigned long)((uintptr_t)frames[i] - (uintptr_t)info.dli_saddr), frames[i]);
		} else {
			oneios_camera_say("exit: called from %d: %s (%p)", i, image, frames[i]);
		}
	}
}

OSStatus H9ISPCaptureDeviceCreate(CFAllocatorRef allocator, CFDictionaryRef options, CMBaseObjRef *out);

__attribute__((visibility("default"))) OSStatus
H9ISPCaptureDeviceCreate(CFAllocatorRef allocator, CFDictionaryRef options, CMBaseObjRef *out)
{
	static bool usable;
	static unsigned calls;
	const struct camera *cams[MAX_STREAMS];
	CMBaseObjRef device = NULL, streams[MAX_STREAMS];
	struct device *d;
	unsigned n;

	if (out == NULL) {
		return ERR_PARAM;
	}
	*out = NULL;
	if (calls++ < 3) {
		say_once("device create: options", CFSTR("(the vendor's)"), options);
	}
	if (oneios_camera_off()) {
		return ERR_NOT_AVAILABLE;
	}
	oneios_camera_disable_ane_smartstyle();
	if (!usable) {
		static bool tried;

		if (!tried) {
			tried = true;
			atexit(exit_say);
			usable = find_functions();
			session_plist = read_plist(ONEIOS_CAMERA_SESSION_PLIST);
			setup_plist = read_plist(ONEIOS_CAMERA_SETUP_PLIST);
			oneios_camera_say("%s: %s; %s: %s", ONEIOS_CAMERA_SESSION_PLIST, session_plist ? "read" : "not read: formats of our own",
			    ONEIOS_CAMERA_SETUP_PLIST, setup_plist ? "read" : "not read: V54's sensor IDs");
		}
		if (!usable) {
			return ERR_UNSUPPORTED;
		}
	}
	if ((n = cameras_there(cams)) == 0) {
		oneios_camera_say("no device: the kernel has no camera for iOS");
		return ERR_NOT_AVAILABLE;
	}
	for (unsigned i = 0; i < n; i++) {
		if ((streams[i] = stream_create(allocator, cams[i])) == NULL) {
			for (unsigned k = 0; k < i; k++) {
				CFRelease(streams[k]);
			}
			return ERR_UNSUPPORTED;
		}
	}
	if (derived_create(allocator, &device_vtable, device_class_id(), &device) != 0 || device == NULL) {
		for (unsigned k = 0; k < n; k++) {
			CFRelease(streams[k]);
		}
		oneios_camera_say("the device cannot be made");
		return ERR_UNSUPPORTED;
	}
	d = derived_storage(device);
	memset(d, 0, sizeof(*d));
	d->streams = CFArrayCreate(NULL, (const void **)streams, (CFIndex)n, &kCFTypeArrayCallBacks);
	d->groups = lens_groups(allocator, streams, n);
	d->supported = supported(device_props, sizeof(device_props) / sizeof(device_props[0]));
	for (unsigned i = 0; i < n; i++) {
		oneios_camera_say("the device made: stream %u %s (%ld formats, sensor 0x%04x); %s", i, cams[i]->name,
		    (long)CFArrayGetCount(stream_of(streams[i])->formats), (unsigned)stream_of(streams[i])->sensor_id,
		    nrf_tuning_note(stream_of(streams[i])->port, cams[i], stream_of(streams[i])->sensor_id));
		CFRelease(streams[i]);
	}
	*out = device;
	return 0;
}
