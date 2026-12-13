// SPDX-License-Identifier: MIT
// Host test of the capture plug-in's device on the Mac, against macOS 27's own CoreMedia and CMCapture (the same
// derived-object machinery and capture classes as iOS 27's; nothing of Apple's is in the repository). It checks:
//   - H9ISPCaptureDeviceCreate makes a FigCaptureDevice of CMCaptureDevice's class with one stream (the back camera),
//     whose formats come from an AVCaptureSession.plist (a stand-in written here) and whose properties answer;
//   - CMCapture's own BWFigCaptureDeviceVendor (macOS's), given our create function, makes the device (Apple's code calls ours);
//   - a frame from the stand-in node reaches the PixelBufferHandler of the PrimaryScaler output, scaled into a buffer
//     of the pool the "graph" (this test) gave, with the right levels.
// The node: a file with 48 bytes of room for the reader's two commands (its write()s move the offset), then one frame.
#import <Foundation/Foundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <IOSurface/IOSurfaceRef.h>
#include <dlfcn.h>
#include <mach/mach_time.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include "OneiOSCamera.h"
#include "oneios_camera_pool.h"
#include "oneios_camera_formats.h"
#include "oneios_camera.h"
#include "oneios_camera_reader.h"
#include <sys/mman.h>

typedef struct OpaqueCMBaseObject *Obj;
struct base_class { uint64_t version, size; void *equal, *invalidate, *finalize, *desc;
  OSStatus (*copy)(Obj, CFStringRef, CFAllocatorRef, void *); OSStatus (*set)(Obj, CFStringRef, CFTypeRef); };
struct device_class { uint64_t version; void *pses; OSStatus (*request)(Obj, CFArrayRef, CFDictionaryRef); OSStatus (*relinquish)(Obj, CFArrayRef, CFDictionaryRef); };
struct stream_class { uint64_t version; OSStatus (*start)(Obj); OSStatus (*stop)(Obj); };
struct vtable { const void *reserved; const struct base_class *base; const void *derived; };
extern OSStatus H9ISPCaptureDeviceCreate(CFAllocatorRef, CFDictionaryRef, Obj *);

static int checks, failures;
#define CHECK(c) do { checks++; if (!(c)) { failures++; printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); } } while (0)

static const struct vtable *vt(Obj o) { return ((const struct vtable *(*)(Obj))dlsym(RTLD_DEFAULT, "CMBaseObjectGetVTable"))(o); }
static CFTypeRef prop(Obj o, const char *name)
{
  CFTypeRef v = NULL;
  CFStringRef k = CFStringCreateWithCString(NULL, name, kCFStringEncodingUTF8);
  OSStatus e = vt(o)->base->copy(o, k, NULL, &v);
  CFRelease(k);
  return e ? NULL : v;
}

int main(void)
{
  @autoreleasepool {
    CHECK(dlopen("/System/Library/PrivateFrameworks/CMCaptureDevice.framework/CMCaptureDevice", RTLD_NOW) != NULL);
    CHECK(dlopen("/System/Library/PrivateFrameworks/CMCapture.framework/CMCapture", RTLD_NOW) != NULL);
    const char *node = getenv("ONEIOS_TEST_NODE"), *plist = getenv("ONEIOS_TEST_PLIST");
    // The stand-in plist: one back camera with two stream formats, as the device's own file names them, one an FES companion
    // (CMCapture's "Photo[FESCompanionFormat]"), and a third in the device's deviceInfoBase file beside it.
    NSDictionary *fmts = @{ @"Photo": @{ @"SensorWidth": @4224, @"SensorHeight": @3024, @"MaxFrameRate": @60,
                                         @"FESCompanionFormats": @[ @{ @"MaxFrameRate": @30, @"FESWidth": @2464, @"FESHeight": @1764 } ] },
                            @"Video-Binned-60": @{ @"Binned": @YES, @"SensorWidth": @2112, @"SensorHeight": @1512 } };
    NSDictionary *root = @{ @"AVCaptureDevices": @[ @{ @"uniqueName": @"Back Camera", @"deviceInfoBase": @"BackCamera-DeviceInfoBase.plist",
                                                       @"MultiStream": @{ @"FigCaptureStreamFormats": fmts } } ] };
    CHECK([root writeToURL:[NSURL fileURLWithPath:@(plist)] error:nil]);
    NSDictionary *base = @{ @"MultiStream": @{ @"FigCaptureStreamFormats": @{ @"Video-30": @{ @"SensorWidth": @4224, @"SensorHeight": @2376, @"MaxFrameRate": @30 } } } };
    NSString *base_path = [[@(plist) stringByDeletingLastPathComponent] stringByAppendingPathComponent:@"BackCamera-DeviceInfoBase.plist"];
    CHECK([base writeToURL:[NSURL fileURLWithPath:base_path] error:nil]);
    // One frame, 64x48, rows 80 bytes apart: luma = column * 4, chroma 128 (grey).
    enum { W = 64, H = 48, STRIDE = 80 };
    static uint8_t picture[STRIDE * H * 3 / 2];
    for (int r = 0; r < H; r++) for (int x = 0; x < STRIDE; x++) picture[r * STRIDE + x] = (uint8_t)(x * 4);
    memset(picture + STRIDE * H, 128, STRIDE * H / 2);
    struct oc_frame wire = { .magic = OC_FRAME_MAGIC, .sequence = 7, .timestamp_ns = 1, .width = W, .height = H, .stride = STRIDE,
                             .format = OC_FMT_NV12, .bytes = sizeof picture, .role = OC_ROLE_WIDE, .orientation = 90, .fps = 30 };
    struct oneios_camera_frame header;
    oca_header(&header, &wire, OC_FACING_BACK, mach_absolute_time());
    // the reader writes FORMAT, then META (2026-12-11: the capture results), then reads the frame
    NSMutableData *file = [NSMutableData dataWithLength:3 * sizeof(struct oneios_camera_command)];
    [file appendBytes:&header length:sizeof header];
    [file appendBytes:picture length:sizeof picture];
    CHECK([file writeToFile:@(node) atomically:NO]);

    Obj device = NULL;
    CHECK(H9ISPCaptureDeviceCreate(kCFAllocatorDefault, NULL, &device) == 0 && device != NULL);
    if (!device) { printf("camera device (Mac): %d checks, %d failed\n", checks, failures); return 1; }
    const void *(*device_class)(void) = dlsym(RTLD_DEFAULT, "FigCaptureDeviceGetClassID");
    const void *(*base_class_of)(Obj) = dlsym(RTLD_DEFAULT, "CMBaseObjectGetClassID");
    CHECK(base_class_of(device) == device_class());
    CFArrayRef streams = prop(device, "StreamArray");
    CHECK(streams && CFArrayGetCount(streams) == 1);
    Obj stream = (Obj)CFArrayGetValueAtIndex(streams, 0);
    CFStringRef port = prop(stream, "PortType");
    CFStringRef *back = dlsym(RTLD_DEFAULT, "kFigCapturePortType_BackFacingCamera");
    CHECK(port && back && CFEqual(port, *back));
    CFArrayRef formats = prop(stream, "SupportedFormatsArray");
    // the named ones in name order (the base's Video-30 among them), then the companion
    CHECK(formats && CFArrayGetCount(formats) == 4);
    if (formats && CFArrayGetCount(formats) == 4) {
      NSDictionary *f0 = (__bridge NSDictionary *)CFArrayGetValueAtIndex(formats, 0), *f1 = (__bridge NSDictionary *)CFArrayGetValueAtIndex(formats, 1);
      NSDictionary *f2 = (__bridge NSDictionary *)CFArrayGetValueAtIndex(formats, 2), *f3 = (__bridge NSDictionary *)CFArrayGetValueAtIndex(formats, 3);
      CHECK([f0[@"FormatName"] isEqual:@"Photo"] && [f0[@"SensorWidth"] intValue] == 4224 && [f0[@"VideoMaxFrameRate"] intValue] == 60);
      CHECK([f1[@"FormatName"] isEqual:@"Video-30"] && [f1[@"SensorHeight"] intValue] == 2376);
      CHECK([f2[@"FormatName"] isEqual:@"Video-Binned-60"] && [f2[@"VideoIsBinned"] boolValue] && [f2[@"VideoMaxFrameRate"] intValue] == 30);
      CHECK([f3[@"FormatName"] isEqual:@"Photo[FESCompanionFormat]"] && [f3[@"FrontEndScalerOutputWidth"] intValue] == 2464 &&
            [f3[@"VideoMaxFrameRate"] intValue] == 30 && [f3[@"FES"] boolValue]);
      CMFormatDescriptionRef fd = (__bridge CMFormatDescriptionRef)f0[@"FormatDescription"];
      CHECK(fd && CMVideoFormatDescriptionGetDimensions(fd).height == 3024);
      NSDictionary *so = f0[@"SupportedOutputs"];
      CHECK(so[@"PrimaryScaler"] != nil && so[@"StillImage"] != nil && so[@"StillImageRaw"] != nil &&
            so[@"Raw"] != nil && so[@"HueMap"] != nil && so[@"Depth"] != nil && so[@"Metadata"] != nil);
      NSArray *rawPfs = so[@"StillImageRaw"][@"SupportedPixelFormats"];
      CHECK(rawPfs != nil && [rawPfs containsObject:@(kCVPixelFormatType_14Bayer_BGGR)]);
    }
    CHECK(prop(stream, "PixelSize") != NULL && prop(stream, "Clock") != NULL && prop(stream, "SupportedPropertiesDictionary") != NULL);
    // ModuleInfo: sensorID plus module IDs required by FigMotionGetGravityFactor / FigMotionGetCameraCharacterizationData
    NSDictionary *mi = (__bridge_transfer NSDictionary *)prop(stream, "ModuleInfo");
    CHECK(mi && mi[@"sensorID"] != nil && mi[@"ModuleLensID"] != nil && mi[@"ModuleActuatorID"] != nil &&
          mi[@"ModuleIntegratorID"] != nil && mi[@"ModuleFocusID"] != nil && [mi[@"ModuleFocusID"] intValue] != 0 &&
          mi[@"ModuleIRFilterID"] != nil);
    // SensorRawOutputBufferPoolRequirements (NSDictionary) &
    // ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements (NSArray<NSDictionary *>):
    // all 6 CoreVideo keys checked by BWFigVideoCaptureDevice sensorRawPixelFormat
    NSDictionary *rawReqs = (__bridge_transfer NSDictionary *)prop(stream, "SensorRawOutputBufferPoolRequirements");
    NSArray *rawReqsArr = (__bridge_transfer NSArray *)prop(stream, "ActiveNondisruptiveSwitchingFormatsSensorRawOutputBufferPoolRequirements");
    CHECK([rawReqs isKindOfClass:[NSDictionary class]]);
    CHECK([rawReqsArr isKindOfClass:[NSArray class]] && rawReqsArr.count == 1 && [rawReqsArr[0] isKindOfClass:[NSDictionary class]]);
    for (NSDictionary *d in @[ rawReqs ?: @{}, (rawReqsArr.count ? rawReqsArr[0] : @{}) ]) {
      CHECK(d[(id)kCVPixelBufferPoolMinimumBufferCountKey] != nil &&
            d[(id)kCVPixelBufferWidthKey] != nil && d[(id)kCVPixelBufferHeightKey] != nil &&
            d[(id)kCVPixelBufferBytesPerRowAlignmentKey] != nil &&
            d[(id)kCVPixelBufferPlaneAlignmentKey] != nil &&
            [d[(id)kCVPixelBufferPixelFormatTypeKey] unsignedIntValue] == 0x62766338u /* 'bvc8', as an iPhone18,2 ISP (5f190277) */);
    }
    // WhiteBalanceGain: listed (CMCapture asks it with requireSupported) and 1.0 each in 4.12 fixed point
    NSDictionary *wb = (__bridge_transfer NSDictionary *)prop(stream, "WhiteBalanceGain");
    CHECK(wb && [wb[@"RedGain"] intValue] == 4096 && [wb[@"GreenGain"] intValue] == 4096 && [wb[@"BlueGain"] intValue] == 4096);
    NSDictionary *supported = (__bridge NSDictionary *)prop(stream, "SupportedPropertiesDictionary");
    CHECK(supported[@"WhiteBalanceGain"] != nil && supported[@"ModuleInfo"] != nil && supported[@"Manufacturer"] != nil);
    // SceneClassifierVersion: listed read-write (the still-image graph sets it with requireSupported; unlisted, Boot 15's
    // graph failed -16401) and read back as set
    CHECK([supported[@"SceneClassifierVersion"][@"ReadWriteStatus"] isEqual:@"ReadWrite"]);
    CHECK(vt(stream)->base->set(stream, CFSTR("SceneClassifierVersion"), (__bridge CFTypeRef)@1282) == 0);
    NSNumber *scene = (__bridge_transfer NSNumber *)prop(stream, "SceneClassifierVersion");
    CHECK(scene != nil && scene.intValue == 1282);
    // TorchOverheated: listed read-only and false
    CHECK([supported[@"TorchOverheated"][@"ReadWriteStatus"] isEqual:@"ReadOnly"]);
    NSNumber *overheated = (__bridge_transfer NSNumber *)prop(stream, "TorchOverheated");
    CHECK(overheated != nil && !overheated.boolValue);
    CHECK(prop(stream, "NoSuchProperty") == NULL);
    CHECK(prop(device, "SupportedPropertiesDictionary") != NULL);

    // Apple's vendor with our function: it calls H9ISPCaptureDeviceCreate and keeps the device.
    Class vendor_class = objc_getClass("BWFigCaptureDeviceVendor");
    CHECK(vendor_class != Nil);
    if (vendor_class) {
      id v = ((id (*)(id, SEL))objc_msgSend)(vendor_class, sel_registerName("alloc"));
      v = ((id (*)(id, SEL, void *))objc_msgSend)(v, sel_registerName("initWithDefaultDeviceCreateFunction:"), (void *)H9ISPCaptureDeviceCreate);
      CHECK(v != nil);
      int err = 0;
      id d = v ? ((id (*)(id, SEL, id, int *))objc_msgSend)(v, sel_registerName("copyDeviceForPublishingWithID:error:"), @"Default", &err) : nil;
      printf("vendor: device %s, error %d\n", d ? [[d description] UTF8String] : "(nil)", err);
      CHECK(d != nil && err == 0);
    }

    // The graph's side: a pool for PrimaryScaler, the handler, then reserve and start.
    CVPixelBufferPoolRef pool = NULL;
    NSDictionary *attrs = @{ (id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange),
                             (id)kCVPixelBufferWidthKey: @32, (id)kCVPixelBufferHeightKey: @24, (id)kCVPixelBufferIOSurfacePropertiesKey: @{} };
    CHECK(CVPixelBufferPoolCreate(NULL, NULL, (__bridge CFDictionaryRef)attrs, &pool) == 0);
    __block int given = 0; __block int y_left = -1, y_right = -1, c = -1; __block bool pts_valid = false;
    __block int tone_curve = -1, sensor_id = -1;
    // EXIF, the gain map's BrightnessValue, the white balance gains and the lock flags (docs/camera-pipeline.md 1.4, 3.3, 3.5)
    __block int focal35 = -1, metering = -1, iso_base = -1, awb_r = -1, awb_combo_b = -1, ae_locked = -1, af_stable = -1, has_cct = -1;
    __block double brightness = -1000; __block bool brightness_float = false;
    CFStringRef (^mdk)(const char *) = ^CFStringRef(const char *name) {
      char symbol[96];
      snprintf(symbol, sizeof(symbol), "kFigCaptureStreamMetadata_%s", name);
      CFStringRef *k = dlsym(RTLD_DEFAULT, symbol);
      return k && *k ? *k : (__bridge CFStringRef)[NSString stringWithUTF8String:name];
    };
    CFStringRef *tc_key = dlsym(RTLD_DEFAULT, "kFigCaptureStreamMetadata_ToneCurve"), *si_key = dlsym(RTLD_DEFAULT, "kFigCaptureStreamMetadata_SensorID");
    CFStringRef *md_key = dlsym(RTLD_DEFAULT, "kFigCaptureSampleBufferAttachmentKey_MetadataDictionary");
    CFStringRef *pts_key = dlsym(RTLD_DEFAULT, "kFigCaptureSampleBufferAttachmentKey_OriginalPresentationTimeStamp");
    void (^handler)(CVPixelBufferRef, CMTime) = ^(CVPixelBufferRef pb, CMTime t) {
      CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
      const uint8_t *yp = CVPixelBufferGetBaseAddressOfPlane(pb, 0), *cp = CVPixelBufferGetBaseAddressOfPlane(pb, 1);
      y_left = yp[0]; y_right = yp[31]; c = cp[0];
      CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
      // the frame statistics' pts (the still image device machine waits for a valid one): the frame's own time
      CFDictionaryRef md = md_key ? CVBufferCopyAttachment(pb, *md_key, NULL) : NULL;
      CFDictionaryRef od = md ? CFDictionaryGetValue(md, pts_key ? *pts_key : CFSTR("OriginalPresentationTimeStamp")) : NULL;
      CMTime ot = od ? CMTimeMakeFromDictionary(od) : kCMTimeInvalid;
      pts_valid = CMTIME_IS_VALID(ot) && CMTimeCompare(ot, t) == 0;
      // NRF's tuning lookup (zm45, zm49): the sensor ID and the tone curve 1 (DefaultUBMode tuning) in every frame
      CFNumberRef tc = md ? CFDictionaryGetValue(md, tc_key ? *tc_key : CFSTR("ToneCurve")) : NULL, si = md ? CFDictionaryGetValue(md, si_key ? *si_key : CFSTR("SensorID")) : NULL;
      if (tc) CFNumberGetValue(tc, kCFNumberIntType, &tone_curve);
      if (si) CFNumberGetValue(si, kCFNumberIntType, &sensor_id);
      if (md) {
        CFNumberRef n;
        if ((n = CFDictionaryGetValue(md, mdk("FocalLenIn35mmFilm")))) CFNumberGetValue(n, kCFNumberIntType, &focal35);
        if ((n = CFDictionaryGetValue(md, mdk("MeteringMode")))) CFNumberGetValue(n, kCFNumberIntType, &metering);
        if ((n = CFDictionaryGetValue(md, mdk("ISOBase")))) CFNumberGetValue(n, kCFNumberIntType, &iso_base);
        if ((n = CFDictionaryGetValue(md, mdk("AWBRGain")))) CFNumberGetValue(n, kCFNumberIntType, &awb_r);
        if ((n = CFDictionaryGetValue(md, mdk("AWBComboBGain")))) CFNumberGetValue(n, kCFNumberIntType, &awb_combo_b);
        if ((n = CFDictionaryGetValue(md, mdk("BrightnessValue")))) { CFNumberGetValue(n, kCFNumberDoubleType, &brightness); brightness_float = CFNumberIsFloatType(n); }
        CFBooleanRef b;
        if ((b = CFDictionaryGetValue(md, mdk("AELocked")))) ae_locked = CFBooleanGetValue(b);
        if ((b = CFDictionaryGetValue(md, mdk("AFStable")))) af_stable = CFBooleanGetValue(b);
        has_cct = CFDictionaryContainsKey(md, mdk("CCT"));
      }
      if (md) CFRelease(md);
      given++;
    };
    const struct vtable *sv = vt(stream);
    CHECK(sv->base->set(stream, CFSTR("VideoOutputConfigurations"), (__bridge CFTypeRef)@{ @"PrimaryScaler": @{ @"BufferPool": (__bridge id)pool } }) == 0);
    CHECK(sv->base->set(stream, CFSTR("VideoOutputHandlers"), (__bridge CFTypeRef)@{ @"PrimaryScaler": @{ @"PixelBufferHandler": handler } }) == 0);
    CHECK(sv->base->set(stream, CFSTR("VideoOutputsEnabled"), (__bridge CFTypeRef)@{ @"PrimaryScaler": @YES }) == 0);
    CHECK(sv->base->set(stream, CFSTR("FormatIndex"), (__bridge CFTypeRef)@1) == 0);
    CHECK(sv->base->set(stream, CFSTR("FormatIndex"), (__bridge CFTypeRef)@9) != 0);
    CFDictionaryRef back_configs = prop(stream, "VideoOutputConfigurations");
    CHECK(back_configs && CFDictionaryContainsKey(back_configs, CFSTR("PrimaryScaler")) &&
          CFDictionaryContainsKey(back_configs, CFSTR("StillImageRaw")));
    const struct stream_class *sc = sv->derived;
    const struct device_class *dc = vt(device)->derived;
    CHECK(sc->version == 2 && dc->version == 3);
    CHECK(sc->start(stream) == 0);          // frames are given once the graph starts; the reader opens the node
    for (int i = 0; i < 300 && given == 0; i++) usleep(10000);
    CHECK(given >= 1);
    CHECK(pts_valid);
    CHECK(tone_curve == 1 && sensor_id == 0x0903);
    // every frame: the lens's 35 mm focal length, pattern metering, ISO 100 at gain 1.0, neutral white balance gains (4096),
    // nothing locked, focus stable, a BrightnessValue (a float, an APEX value) and no made-up CCT
    CHECK(focal35 >= 10 && focal35 <= 300 && metering == 5 && iso_base == 100);
    CHECK(awb_r == 4096 && awb_combo_b == 4096 && ae_locked == 0 && af_stable == 1 && has_cct == 0);
    CHECK(brightness_float && brightness >= -20.0 && brightness <= 20.0);
    CHECK(y_left == 0 && y_right == 31 * 2 * 4 && c == 128);   // column 62 of 64 at x = 31 of 32
    CHECK(sc->stop(stream) == 0);
    CHECK(dc->request(device, streams, NULL) == 0 && dc->relinquish(device, streams, NULL) == 0);
    CHECK(sc->stop(stream) == 0);
    CFRelease(device);
    // A streaming output's pool bounded (zm52): with every buffer still held by the graph, a pool of MinimumBufferCount 2
    // makes ocp_pool_bound(2) buffers and no more; unbounded (stills, oneios-camera-pool-bound=0) it grows.
    {
      CVPixelBufferPoolRef small = NULL;
      NSDictionary *pool_attrs = @{ (id)kCVPixelBufferPoolMinimumBufferCountKey: @2, (id)kCVPixelBufferPoolMaximumBufferAgeKey: @0 };
      CHECK(CVPixelBufferPoolCreate(NULL, (__bridge CFDictionaryRef)pool_attrs, (__bridge CFDictionaryRef)attrs, &small) == 0);
      void *taken[16];
      unsigned n = 0;
      while (n < 16 && (taken[n] = oneios_camera_pool_buffer(small, true)) != NULL) n++;
      CHECK(n == ocp_pool_bound(2));
      CVPixelBufferRelease(taken[0]);
      taken[0] = oneios_camera_pool_buffer(small, true);   // one back: the pool gives it again
      CHECK(taken[0] != NULL && oneios_camera_pool_buffer(small, true) == NULL);
      void *more = oneios_camera_pool_buffer(small, false);
      CHECK(more != NULL);
      if (more) CVPixelBufferRelease(more);
      for (unsigned i = 0; i < n; i++) if (taken[i]) CVPixelBufferRelease(taken[i]);
      CVPixelBufferPoolRelease(small);
    }
    // The Live Photo reserve (zm88): made ahead (its OCP_LIVE_RESERVE buffers taken and given back), it gives those same
    // surfaces again and never makes another: no surface is made on the hub, and the graph's lag cannot grow it.
    {
      CVPixelBufferPoolRef reserve = NULL;
      NSDictionary *pool_attrs = @{ (id)kCVPixelBufferPoolMinimumBufferCountKey: @(OCP_LIVE_RESERVE),
                                    (id)kCVPixelBufferPoolMaximumBufferAgeKey: @0 };
      CHECK(CVPixelBufferPoolCreate(NULL, (__bridge CFDictionaryRef)pool_attrs, (__bridge CFDictionaryRef)attrs, &reserve) == 0);
      CVPixelBufferRef r[OCP_LIVE_RESERVE + 1] = { NULL };
      IOSurfaceID ids[OCP_LIVE_RESERVE] = { 0 };
      unsigned made = 0, same = 0;
      for (unsigned i = 0; i < OCP_LIVE_RESERVE; i++) {
        r[i] = oneios_camera_reserve_buffer(reserve);
        if (r[i] != NULL) {
          made++;
          ids[i] = CVPixelBufferGetIOSurface(r[i]) ? IOSurfaceGetID(CVPixelBufferGetIOSurface(r[i])) : 0;
        }
      }
      CHECK(made == OCP_LIVE_RESERVE && oneios_camera_reserve_buffer(reserve) == NULL);
      for (unsigned i = 0; i < OCP_LIVE_RESERVE; i++) if (r[i]) CVPixelBufferRelease(r[i]);
      for (unsigned i = 0; i < OCP_LIVE_RESERVE; i++) {
        r[i] = oneios_camera_reserve_buffer(reserve);
        IOSurfaceID id = r[i] && CVPixelBufferGetIOSurface(r[i]) ? IOSurfaceGetID(CVPixelBufferGetIOSurface(r[i])) : 0;
        for (unsigned k = 0; k < OCP_LIVE_RESERVE; k++) if (id != 0 && id == ids[k]) { same++; break; }
      }
      CHECK(same == OCP_LIVE_RESERVE);
      r[OCP_LIVE_RESERVE] = oneios_camera_reserve_buffer(reserve);
      CHECK(r[OCP_LIVE_RESERVE] == NULL);
      for (unsigned i = 0; i <= OCP_LIVE_RESERVE; i++) if (r[i]) CVPixelBufferRelease(r[i]);
      CVPixelBufferPoolRelease(reserve);
    }
    // The photograph's buffers made before the shutter (zm86-zm90): the pool own_pool makes keeps the 4 buffers made
    // ahead (no age-out) and gives those same surfaces to the bracket's 4 asks, none new.
    {
      CVPixelBufferPoolRef still = (CVPixelBufferPoolRef)oneios_camera_still_pool(64, 48, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange);
      CVPixelBufferRef b[OCF_STILL_EARLY_BUFFERS] = { NULL };
      IOSurfaceID ids[OCF_STILL_EARLY_BUFFERS] = { 0 };
      unsigned made = 0, same = 0;
      CHECK(still != NULL);
      NSDictionary *pa = still ? (__bridge NSDictionary *)CVPixelBufferPoolGetAttributes(still) : nil;
      CHECK(pa != nil && [pa[(id)kCVPixelBufferPoolMaximumBufferAgeKey] doubleValue] == 0.0);
      for (unsigned i = 0; still && i < OCF_STILL_EARLY_BUFFERS; i++) {
        if (CVPixelBufferPoolCreatePixelBuffer(NULL, still, &b[i]) == 0 && b[i] && CVPixelBufferGetIOSurface(b[i])) {
          ids[i] = IOSurfaceGetID(CVPixelBufferGetIOSurface(b[i]));
          made++;
        }
      }
      CHECK(made == OCF_STILL_EARLY_BUFFERS && b[0] && CVPixelBufferGetWidth(b[0]) == 64 &&
            CVPixelBufferGetPixelFormatType(b[0]) == kCVPixelFormatType_420YpCbCr10BiPlanarFullRange);
      for (unsigned i = 0; i < OCF_STILL_EARLY_BUFFERS; i++) if (b[i]) { CVPixelBufferRelease(b[i]); b[i] = NULL; }
      for (unsigned i = 0; still && i < OCF_STILL_EARLY_BUFFERS; i++) {
        IOSurfaceID id = CVPixelBufferPoolCreatePixelBuffer(NULL, still, &b[i]) == 0 && b[i] && CVPixelBufferGetIOSurface(b[i]) ?
            IOSurfaceGetID(CVPixelBufferGetIOSurface(b[i])) : 0;
        for (unsigned k = 0; k < OCF_STILL_EARLY_BUFFERS; k++) if (id != 0 && id == ids[k]) { same++; break; }
      }
      CHECK(same == OCF_STILL_EARLY_BUFFERS);
      for (unsigned i = 0; i < OCF_STILL_EARLY_BUFFERS; i++) if (b[i]) CVPixelBufferRelease(b[i]);
      if (still) CVPixelBufferPoolRelease(still);
    }
    // The scalers alone: 420v levels and BGRA.
    uint8_t y[4 * 4], cc[2 * 4], bgra[4 * 4 * 4];
    CHECK(oneios_camera_scale_nv12(&header, picture, y, 4, cc, 4, 4, 4, true) == 0 && y[0] == 16 && cc[0] == (uint8_t)(16 + 128 * 224 / 255));
    CHECK(oneios_camera_scale_bgra(&header, picture, bgra, 16, 4, 4) == 0 && bgra[3] == 255 && bgra[4 * 2 + 1] == bgra[4 * 2]);
    CHECK(oneios_camera_scale_nv12(&header, picture, y, 2, cc, 4, 4, 4, false) == -EINVAL);
    // The intermediate JPEG options without RequireHardwareCodec: a copy without the key replaces the dictionary.
    {
      CFStringRef hw = CFSTR("RequireHardwareCodec"), q = CFSTR("Quality");
      const void *keys[] = { hw, q }, *vals[] = { kCFBooleanTrue, kCFBooleanFalse };
      const void *slot = CFDictionaryCreate(NULL, keys, vals, 2, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
      const void *was = slot;
      CHECK(oneios_camera_jpeg_options_software(&slot, hw) && slot != was);
      CHECK(!CFDictionaryContainsKey(slot, hw) && CFDictionaryContainsKey(slot, q) && CFDictionaryGetCount(slot) == 1);
      CHECK(!oneios_camera_jpeg_options_software(&slot, hw));   // already without it: untouched
      const void *none = NULL;
      CHECK(!oneios_camera_jpeg_options_software(&none, hw) && none == NULL);
      CFRelease(slot);
    }
    // The photo decompressor's options: AccelerationMode 2 (hardware only) becomes 1 (software) in a copy; another mode,
    // no mode or no dictionary is left alone.
    {
      CFStringRef accel = CFSTR("AccelerationMode"), hp = CFSTR("HighPriority");
      const void *keys[] = { accel, hp }, *vals[] = { (__bridge CFNumberRef)@2, kCFBooleanTrue };
      const void *slot = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
      CFDictionarySetValue((CFMutableDictionaryRef)slot, keys[0], vals[0]);
      CFDictionarySetValue((CFMutableDictionaryRef)slot, keys[1], vals[1]);
      const void *was = slot;
      int mode = -1;
      CHECK(oneios_camera_decompression_options_software(&slot, accel) && slot != was);
      CHECK(CFNumberGetValue(CFDictionaryGetValue(slot, accel), kCFNumberIntType, &mode) && mode == 1);
      CHECK(CFDictionaryGetValue(slot, hp) == kCFBooleanTrue && CFDictionaryGetCount(slot) == 2);
      was = slot;
      CHECK(!oneios_camera_decompression_options_software(&slot, accel) && slot == was);   // software already: untouched
      CFDictionaryRemoveValue((CFMutableDictionaryRef)slot, accel);
      CHECK(!oneios_camera_decompression_options_software(&slot, accel) && slot == was);   // CMPhoto's own choice: untouched
      const void *none = NULL;
      CHECK(!oneios_camera_decompression_options_software(&none, accel) && none == NULL);
      CFRelease(slot);
    }
  }
  // Live Photo off (oneios-camera-live-photo=0): a format's dictionary loses its two Iris keys in a copy; one without
  // them is left alone. Then CMCapture's own class, wrapped: a format made of a dictionary with IrisSupported answers
  // isIrisSupported NO and keeps no such key in what it sends a client. Last: the wrap stays for the process.
  @autoreleasepool {
    NSDictionary *with = @{ @"IrisSupported": @YES, @"IrisVideoStabilizationSupported": @YES, @"Width": @4032, @"Height": @3024 };
    NSDictionary *plain = @{ @"Width": @1920, @"Height": @1080 };
    CFDictionaryRef without = oneios_camera_format_without_iris((__bridge CFDictionaryRef)with);
    CHECK(without != NULL && CFDictionaryGetCount(without) == 2 && !CFDictionaryContainsKey(without, CFSTR("IrisSupported")));
    CHECK(without != NULL && !CFDictionaryContainsKey(without, CFSTR("IrisVideoStabilizationSupported")) &&
          CFDictionaryContainsKey(without, CFSTR("Width")) && with.count == 4);
    if (without != NULL) CFRelease(without);
    CHECK(oneios_camera_format_without_iris((__bridge CFDictionaryRef)plain) == NULL && oneios_camera_format_without_iris(NULL) == NULL);
    CHECK(oneios_camera_format_without_iris((__bridge CFArrayRef)@[]) == NULL);
    Class format_class = objc_getClass("FigCaptureSourceVideoFormat");
    SEL init = sel_registerName("initWithFigCaptureStreamFormatDictionary:");
    SEL iris = sel_registerName("isIrisSupported");
    // CMCapture refuses a format without its name ("Format is missing FigCaptureSourceFormatKey_Name"): its own key
    const CFStringRef *name_key = dlsym(RTLD_DEFAULT, "FigCaptureSourceFormatKey_Name");
    NSMutableDictionary *named = [with mutableCopy];
    named[name_key != NULL && *name_key != NULL ? (__bridge NSString *)*name_key : @"Name"] = @"Photo";
    if (format_class != Nil && [format_class instancesRespondToSelector:init] && [format_class instancesRespondToSelector:iris]) {
      // init consumes the alloc's reference and returns one: said to ARC
      typedef id (*make_fn)(__attribute__((ns_consumed)) id, SEL, id) __attribute__((ns_returns_retained));
      make_fn make = (make_fn)objc_msgSend;
      BOOL (*asks)(id, SEL) = (BOOL (*)(id, SEL))objc_msgSend;
      id before = nil, after = nil;
      BOOL was = NO, made = NO;
      @try {
        before = make([format_class alloc], init, named);
        was = before != nil && asks(before, iris);
        made = YES;
      } @catch (NSException *e) {
        fprintf(stderr, "test: macOS's FigCaptureSourceVideoFormat refuses a small dictionary (%s): the wrap is not exercised\n",
                e.reason.UTF8String);
      }
      CHECK(oneios_camera_live_photo_on());           // this Mac's boot arguments have no oneios-camera-live-photo=0
      CHECK(oneios_camera_live_photo_hook() && oneios_camera_live_photo_hook());
      if (made && before != nil) {
        after = make([format_class alloc], init, named);
        CHECK(after != nil && was && !asks(after, iris));
        if (after != nil && [after respondsToSelector:sel_registerName("formatDictionary")]) {
          NSDictionary *kept = ((id (*)(id, SEL))objc_msgSend)(after, sel_registerName("formatDictionary"));
          CHECK(kept[@"IrisSupported"] == nil && [kept[@"Width"] intValue] == 4032);
        }
        CHECK(!asks(before, iris));                    // the getter of a format made before the wrap answers NO too
      }
    } else {
      fprintf(stderr, "test: no FigCaptureSourceVideoFormat here: the wrap is not exercised\n");
    }
  }
  // The reader's check of a map before a frame is read out of it (zm119: a map the kernel gave and no read of which
  // could be served killed cameracaptured at each camera start): a readable range passes, a range of no access and a
  // range given back are an error returned, not a fault, with the region's protection.
  {
    size_t page = (size_t)getpagesize(), bytes = 4 * page;
    uint8_t *good = mmap(NULL, bytes, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
    uint8_t *none = mmap(NULL, bytes, PROT_NONE, MAP_ANON | MAP_PRIVATE, -1, 0);
    uint8_t *tail = mmap(NULL, bytes, PROT_READ, MAP_ANON | MAP_PRIVATE, -1, 0);
    int prot = 77;

    CHECK(good != MAP_FAILED && none != MAP_FAILED && tail != MAP_FAILED);
    CHECK(oneios_camera_reader_map_check(good, bytes, &prot) == 0 && prot == -1);
    CHECK(oneios_camera_reader_map_check(good + 64, bytes - 64, &prot) == 0);
    prot = 77;
    CHECK(oneios_camera_reader_map_check(none, bytes, &prot) != 0 && prot == 0);     // a region, no read
    CHECK(mprotect(tail + 3 * page, page, PROT_NONE) == 0);
    prot = 77;
    CHECK(oneios_camera_reader_map_check(tail, bytes, &prot) != 0 && prot == 0);     // the last byte alone
    CHECK(oneios_camera_reader_map_check(tail, 3 * page, &prot) == 0);
    munmap(good, bytes);
    munmap(none, bytes);
    munmap(tail, bytes);
  }
  printf("camera device (Mac, macOS CMCapture): %d checks, %d failed\n", checks, failures);
  return failures != 0;
}
