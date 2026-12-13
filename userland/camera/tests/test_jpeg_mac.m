// SPDX-License-Identifier: MIT
// Host test of the Live Photo's intermediate JPEGs on lanes (OneiOSCamera.c "The Live Photo's intermediate JPEGs on
// lanes") on a Mac, against macOS's own CMCapture BWIntermediateJPEGCompressor and CMPhoto (nothing of Apple's is in the
// repository). The wrappers are installed as on the phone (oneios_camera_intermediate_jpeg_for_test: the same where
// CMPhoto has JPEG hardware; RequireHardwareCodec is dropped, so CMPhoto's software encoder runs, as on the phone). It
// checks, for a compressor named as the staging node's ("intermediateJPEGCompressor", quality 0.8):
//   - at the preview's rate each call hands back the oldest JPEG done or none, in the frames' order, with its frame's
//     time, attachment and picture (each frame a gray of its own, read back with ImageIO); after the first frames (the
//     copies made at the first one here) every frame is handed back, a frame or two later (camera-jpeg3);
//   - the preview frame may go at once (the test lets go of it right after the call: the lanes encode a copy);
//   - frames far faster than the encodes: some left out, no call waits for an encode, the JPEGs still in order;
//   - a call takes far less than an encode (the staging node's hold of a preview buffer);
//   - flush drops what the lanes had not handed back and starts over; dealloc lets the lanes and our compressor go.
//   - a byte budget compressor (a compression rate, as the staging node's) encodes at the fixed quality 0.75
//     (oneios_camera_jpeg_options_quality), and the rewrite leaves a quality or 0 alone.
#import <Foundation/Foundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <ImageIO/ImageIO.h>
#import <IOSurface/IOSurfaceRef.h>
#include <dlfcn.h>
#include <mach/mach_time.h>
#include <objc/message.h>
#include <objc/runtime.h>
#include <math.h>
#include <time.h>
#include "OneiOSCamera.h"

// CMCapture's compressor, as its class answers (declared here so ARC knows init's and new's ownership)
@interface NSObject (OneiOSIntermediateJPEG)
- (id)initWithCompressionQuality:(float)quality compressionRate:(float)rate jpegSurfacePoolLowWaterBufferCount:(int)lo
    jpegSurfacePoolHighWaterBufferCount:(int)hi compressedBufferPoolAllocationTimeoutMS:(uint64_t)timeout name:(NSString *)name;
- (CMSampleBufferRef)newJPEGSampleBufferFromUncompressedSampleBuffer:(CMSampleBufferRef)sample CF_RETURNS_RETAINED;
- (void)flush;
@end

static int checks, failures;
#define CHECK(c) do { checks++; if (!(c)) { failures++; printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); } } while (0)

#define W 2304
#define H 1650
#define FRAMES 24

static CFStringRef frame_key = CFSTR("OneiOSTestFrame");

static uint64_t now_ns(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }

static uint8_t gray_of(int n) { return (uint8_t)(32 + (n * 8) % 192); }

// A 420f frame N: luma gray_of(N) everywhere, chroma 128; its time N/30 s and the attachment frame_key = N.
static CMSampleBufferRef frame(int n)
{
  NSDictionary *attrs = @{ (id)kCVPixelBufferIOSurfacePropertiesKey: @{}, (id)kCVPixelBufferBytesPerRowAlignmentKey: @64 };
  CVPixelBufferRef pb = NULL;
  CMVideoFormatDescriptionRef fmt = NULL;
  CMSampleBufferRef sb = NULL;
  if (CVPixelBufferCreate(NULL, W, H, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, (__bridge CFDictionaryRef)attrs, &pb) != kCVReturnSuccess)
    return NULL;
  CVPixelBufferLockBaseAddress(pb, 0);
  memset(CVPixelBufferGetBaseAddressOfPlane(pb, 0), gray_of(n), CVPixelBufferGetBytesPerRowOfPlane(pb, 0) * H);
  memset(CVPixelBufferGetBaseAddressOfPlane(pb, 1), 128, CVPixelBufferGetBytesPerRowOfPlane(pb, 1) * (H / 2));
  CVPixelBufferUnlockBaseAddress(pb, 0);
  CVBufferSetAttachment(pb, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVAttachmentMode_ShouldPropagate);
  CMVideoFormatDescriptionCreateForImageBuffer(NULL, pb, &fmt);
  CMSampleTimingInfo t = { CMTimeMake(1, 30), CMTimeMake(n, 30), kCMTimeInvalid };
  CMSampleBufferCreateReadyWithImageBuffer(NULL, pb, fmt, &t, &sb);
  CFRelease(fmt);
  CVPixelBufferRelease(pb);
  if (sb != NULL)
    CMSetAttachment(sb, frame_key, (__bridge CFTypeRef)@(n), kCMAttachmentMode_ShouldPropagate);
  return sb;
}

// The gray at the middle of JPEG sample buffer SB (ImageIO), or -1.
static int gray_in(CMSampleBufferRef sb)
{
  CMBlockBufferRef bb = CMSampleBufferGetDataBuffer(sb);
  size_t len = bb != NULL ? CMBlockBufferGetDataLength(bb) : 0;
  int gray = -1;
  if (len < 4)
    return -1;
  NSMutableData *d = [NSMutableData dataWithLength:len];
  if (CMBlockBufferCopyDataBytes(bb, 0, len, d.mutableBytes) != kCMBlockBufferNoErr)
    return -1;
  const uint8_t *b = d.bytes;
  if (b[0] != 0xff || b[1] != 0xd8)
    return -2;  // not a JPEG
  CGImageSourceRef src = CGImageSourceCreateWithData((__bridge CFDataRef)d, NULL);
  CGImageRef img = src != NULL ? CGImageSourceCreateImageAtIndex(src, 0, NULL) : NULL;
  if (img != NULL && CGImageGetWidth(img) == W && CGImageGetHeight(img) == H) {
    uint8_t px[4] = { 0 };
    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    CGContextRef cg = CGBitmapContextCreate(px, 1, 1, 8, 4, cs, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGContextDrawImage(cg, CGRectMake(-(CGFloat)W / 2, -(CGFloat)H / 2, W, H), img);
    gray = px[1];
    CGContextRelease(cg);
    CGColorSpaceRelease(cs);
  }
  if (img != NULL)
    CGImageRelease(img);
  if (src != NULL)
    CFRelease(src);
  return gray;
}

static int frame_of(CMSampleBufferRef sb)
{
  NSNumber *n = (__bridge NSNumber *)CMGetAttachment(sb, frame_key, NULL);
  return n != nil ? n.intValue : -1;
}

int main(void)
{
  @autoreleasepool {
    if (dlopen("/System/Library/PrivateFrameworks/CMCapture.framework/CMCapture", RTLD_NOW) == NULL ||
        objc_getClass("BWIntermediateJPEGCompressor") == Nil) {
      printf("camera JPEG lanes (Mac): no BWIntermediateJPEGCompressor here: skipped\n");
      return 0;
    }
    oneios_camera_name_format_failures();
    oneios_camera_intermediate_jpeg_for_test();
    Class cls = objc_getClass("BWIntermediateJPEGCompressor");
    id c = [[cls alloc] initWithCompressionQuality:0.8f compressionRate:0.0f jpegSurfacePoolLowWaterBufferCount:6
                         jpegSurfacePoolHighWaterBufferCount:12 compressedBufferPoolAllocationTimeoutMS:1000
                                                        name:@"intermediateJPEGCompressor"];
    CHECK(c != nil);
    // the preview's rate: each call hands back the oldest JPEG done or nothing, in the frames' order, never waits
    uint64_t call_ns_late = 0, calls_late = 0, call_max = 0;
    int handed = 0, in_order = 0, right_gray = 0, last = -1;
    for (int n = 0; n < FRAMES; n++) {
      CMSampleBufferRef sb = frame(n);
      CHECK(sb != NULL);
      uint64_t from = now_ns();
      CMSampleBufferRef jpeg = [c newJPEGSampleBufferFromUncompressedSampleBuffer:sb];
      uint64_t took = now_ns() - from;
      CFRelease(sb);  // the preview frame goes back at once: the lanes have a copy, or it was left out
      if (n >= 8) {
        call_ns_late += took;
        calls_late++;
        if (took > call_max)
          call_max = took;
      }
      if (n == 0)
        CHECK(jpeg == NULL);  // nothing done before the first frame
      if (jpeg != NULL) {
        handed++;
        int f = frame_of(jpeg), g = gray_in(jpeg);
        CMTime pts = CMSampleBufferGetPresentationTimeStamp(jpeg);
        in_order += f > last && f < n && CMTimeCompare(pts, CMTimeMake(f, 30)) == 0;
        right_gray += g >= 0 && f >= 0 && abs(g - gray_of(f)) <= 3;
        if (f <= last || f >= n || abs(g - gray_of(f)) > 3)
          printf("frame %d: handed back frame %d after %d, gray %d (want %d)\n", n, f, last, g, f >= 0 ? gray_of(f) : -1);
        last = f;
        CFRelease(jpeg);
      }
      struct timespec ts = { 0, 33 * 1000000L };  // the preview's rate
      nanosleep(&ts, NULL);
    }
    // the copies are made at the first frame (no prepareForVideoFormat: here): a few frames left out, then each one
    printf("camera JPEG lanes (Mac): %d of %d frames handed back at 30 fps, the last frame %d\n", handed, FRAMES, last);
    CHECK(handed >= FRAMES - 5);
    CHECK(in_order == handed);
    CHECK(right_gray == handed);
    CHECK(last >= FRAMES - 3);
    // frames far faster than the encodes: some left out, none waited for, the JPEGs still in order
    {
      int burst_handed = 0, burst_last = -1, burst_bad = 0;
      uint64_t burst_max = 0;
      for (int n = 200; n < 260; n++) {
        CMSampleBufferRef sb = frame(n);
        uint64_t from = now_ns();
        CMSampleBufferRef jpeg = [c newJPEGSampleBufferFromUncompressedSampleBuffer:sb];
        uint64_t took = now_ns() - from;
        CFRelease(sb);
        if (took > burst_max)
          burst_max = took;
        if (jpeg != NULL) {
          int f = frame_of(jpeg);
          if (f >= 200) {
            burst_bad += f <= burst_last || f >= n;
            burst_last = f;
            burst_handed++;
          }
          CFRelease(jpeg);
        }
      }
      uint64_t bn, bns, bmax;
      oneios_camera_jpeg_window(&bn, &bns, &bmax);  // (the window starts again: the timing below counts from here)
      printf("camera JPEG lanes (Mac): a burst of 60 frames: %d handed back, the longest call %.2f ms\n", burst_handed,
             (double)burst_max / 1e6);
      CHECK(burst_bad == 0);
      CHECK(burst_handed > 0 && burst_handed < 60);
      // no call waited for an encode (an encode of a 2304x1650 frame takes several ms here)
      CHECK(bn == 0 || burst_max < bns / bn);
      [c flush];
    }
    // the byte budget the init made (rate 0 here: quality 0.8 is type 3 already) is left; a budget compressor gets 0.75
    {
      CFStringRef *tk = dlsym(RTLD_DEFAULT, "kCMPhotoCompressionOption_QualityControllerType");
      CFStringRef *pk = dlsym(RTLD_DEFAULT, "kCMPhotoCompressionOption_QualityControllerParameters");
      CFStringRef *vk = dlsym(RTLD_DEFAULT, "kCMPhotoQualityControllerParameter_QualityValue");
      CHECK(tk != NULL && pk != NULL && vk != NULL);
      if (tk != NULL && pk != NULL && vk != NULL) {
        NSDictionary *budget = @{ (__bridge id)*tk: @10, (__bridge id)*pk: @{ @"ByteBudget": @1000000 }, @"Other": @1 };
        const void *slot = CFBridgingRetain(budget), *was = slot;
        CHECK(oneios_camera_jpeg_options_quality(&slot, *tk, *pk, *vk, 0.75f) && slot != was);
        NSDictionary *now = (__bridge NSDictionary *)slot;
        CHECK([now[(__bridge id)*tk] intValue] == 3 && fabsf([now[(__bridge id)*pk][(__bridge id)*vk] floatValue] - 0.75f) < 1e-6f);
        CHECK([now[@"Other"] intValue] == 1);
        CHECK(!oneios_camera_jpeg_options_quality(&slot, *tk, *pk, *vk, 0.75f));   // a quality already: untouched
        CFRelease(slot);
        slot = CFBridgingRetain(budget);
        CHECK(!oneios_camera_jpeg_options_quality(&slot, *tk, *pk, *vk, 0.0f));    // 0: the budget kept
        CFRelease(slot);
        // a compressor made with a rate, as the staging node's: its options say quality 0.75 after its first JPEG
        id r = [[cls alloc] initWithCompressionQuality:0.0f compressionRate:4.0f jpegSurfacePoolLowWaterBufferCount:2
                     jpegSurfacePoolHighWaterBufferCount:8 compressedBufferPoolAllocationTimeoutMS:1000 name:@"rateCompressor"];
        CMSampleBufferRef sb = frame(7), j1 = [r newJPEGSampleBufferFromUncompressedSampleBuffer:sb];
        CMSampleBufferRef j2 = [r newJPEGSampleBufferFromUncompressedSampleBuffer:sb];
        CHECK(j1 != NULL && j2 != NULL && abs(gray_in(j2) - gray_of(7)) <= 3);
        Ivar iv = class_getInstanceVariable(cls, "_compressionOptions");
        NSDictionary *opts = iv != NULL ? (__bridge NSDictionary *)*(CFDictionaryRef *)((char *)(__bridge void *)r + ivar_getOffset(iv)) : nil;
        CHECK([opts[(__bridge id)*tk] intValue] == 3 && fabsf([opts[(__bridge id)*pk][(__bridge id)*vk] floatValue] - 0.75f) < 1e-6f);
        if (j1 != NULL) CFRelease(j1);
        if (j2 != NULL) CFRelease(j2);
        CFRelease(sb);
        r = nil;
      }
    }
    uint64_t n_jpeg, ns_jpeg, max_jpeg;
    // the preview's rate again, for the timing: an encode against a call
    for (int n = 300; n < 316; n++) {
      CMSampleBufferRef sb = frame(n);
      uint64_t from = now_ns();
      CMSampleBufferRef jpeg = [c newJPEGSampleBufferFromUncompressedSampleBuffer:sb];
      uint64_t took = now_ns() - from;
      CFRelease(sb);
      call_ns_late += took;
      calls_late++;
      if (took > call_max)
        call_max = took;
      if (jpeg != NULL)
        CFRelease(jpeg);
      struct timespec ts = { 0, 33 * 1000000L };
      nanosleep(&ts, NULL);
    }
    oneios_camera_jpeg_window(&n_jpeg, &ns_jpeg, &max_jpeg);
    printf("camera JPEG lanes (Mac): %llu JPEGs, %.1f ms each to encode (at most %.1f); a call %.2f ms each after the "
           "first 8, at most %.2f\n", n_jpeg, n_jpeg ? (double)ns_jpeg / n_jpeg / 1e6 : 0.0, (double)max_jpeg / 1e6,
           calls_late ? (double)call_ns_late / calls_late / 1e6 : 0.0, (double)call_max / 1e6);
    CHECK(n_jpeg >= 12);
    // the staging node's hold: a copy, not an encode
    CHECK(calls_late != 0 && n_jpeg != 0 && call_ns_late / calls_late < ns_jpeg / n_jpeg);
    // flush: what was not handed back is dropped; the next call hands back nothing, the later ones the new frames
    [c flush];
    {
      int got = 0, bad = 0, prev = 99;
      for (int n = 100; n < 106; n++) {
        CMSampleBufferRef sb = frame(n);
        CMSampleBufferRef jpeg = [c newJPEGSampleBufferFromUncompressedSampleBuffer:sb];
        CFRelease(sb);
        if (n == 100)
          CHECK(jpeg == NULL);
        if (jpeg != NULL) {
          int f = frame_of(jpeg);
          bad += f <= prev || f >= n || abs(gray_in(jpeg) - gray_of(f)) > 3;
          prev = f;
          got++;
          CFRelease(jpeg);
        }
        struct timespec ts = { 0, 33 * 1000000L };
        nanosleep(&ts, NULL);
      }
      CHECK(got >= 4 && bad == 0);
    }
    __weak id gone = c;
    c = nil;  // dealloc: the lanes waited for and let go, with our compressor
    CHECK(gone == nil);
  }
  printf("camera JPEG lanes (Mac): %d checks, %d failed\n", checks, failures);
  return failures != 0;
}
