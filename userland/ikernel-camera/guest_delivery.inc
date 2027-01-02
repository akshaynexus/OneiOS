// SPDX-License-Identifier: GPL-3.0-or-later
// Opt in per frame, not per process/thread. A resized or padded NV12 buffer,
// other mode, Photo/Still, or a lock/address failure follows the prior fill path.
// Make no writes before both destinations have been validated under the lock.
#ifdef ONEIOS_GUEST_DELIVERY_COREVIDEO
static inline bool oneios_guest_fill_private_packed(CVPixelBufferRef pixel,
                                                    const uint8_t *src,
                                                    size_t width, size_t height,
                                                    bool privateUHD) {
  if (!privateUHD || !src || width!=3840 || height!=2160 ||
      !oneios_processed_nv12_output(pixel) ||
      CVPixelBufferGetWidthOfPlane(pixel,0)!=width ||
      CVPixelBufferGetHeightOfPlane(pixel,0)!=height ||
      CVPixelBufferGetBytesPerRowOfPlane(pixel,0)!=width ||
      CVPixelBufferGetBytesPerRowOfPlane(pixel,1)!=width)
    return false;
  if (CVPixelBufferLockBaseAddress(pixel,0)) return false;
  void *y=CVPixelBufferGetBaseAddressOfPlane(pixel,0), *uv=CVPixelBufferGetBaseAddressOfPlane(pixel,1);
  bool copied=y && uv;
  if (copied) {
    struct OneIOSPrivateBlit b={{src,src+width*height},{y,uv},{width,width},{width,width},width,height,
      CVPixelBufferGetPixelFormatType(pixel)==kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange};
    oneios_private_blit(&b);
  }
  CVPixelBufferUnlockBaseAddress(pixel,0);
  return copied;
}
#endif

struct OneIOSGuestTiming { uint64_t samples, sumNs, maxNs; };
static void oneios_guest_timing_note(struct OneIOSGuestTiming *timing,
                                     uint64_t start, uint64_t end) {
  if (!start || end < start) return;
  uint64_t elapsed = end - start;
  ++timing->samples;
  timing->sumNs += elapsed;
  if (elapsed > timing->maxNs) timing->maxNs = elapsed;
}
static uint64_t oneios_guest_timing_avg_us(const struct OneIOSGuestTiming *timing) {
  return timing->samples ? timing->sumNs / timing->samples / 1000 : 0;
}

// Bounded GPU/decoder pool ownership remains unchanged; we never expose the shared mmap
// to Fig callbacks. The two prepared output buffers remain separately owned.
#define OneIOSGuestPrivatePairMax 2u
