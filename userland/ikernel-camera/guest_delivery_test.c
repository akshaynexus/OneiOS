// SPDX-License-Identifier: GPL-3.0-or-later
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
typedef struct MockPixel {
  size_t width,height,strides[2];
  void *planes[2];
  bool nv12, lockFails;
  unsigned locks,unlocks;
  bool limited;
} *CVPixelBufferRef;
static bool oneios_processed_nv12_output(CVPixelBufferRef p) { return p && p->nv12; }
static size_t CVPixelBufferGetWidthOfPlane(CVPixelBufferRef p, unsigned i) { return i?p->width/2:p->width; }
static size_t CVPixelBufferGetHeightOfPlane(CVPixelBufferRef p, unsigned i) { return i?p->height/2:p->height; }
static size_t CVPixelBufferGetBytesPerRowOfPlane(CVPixelBufferRef p, unsigned i) { return p->strides[i]; }
static int CVPixelBufferLockBaseAddress(CVPixelBufferRef p, unsigned flags) { assert(!flags); ++p->locks; return p->lockFails; }
static void *CVPixelBufferGetBaseAddressOfPlane(CVPixelBufferRef p, unsigned i) { return p->planes[i]; }
static int CVPixelBufferUnlockBaseAddress(CVPixelBufferRef p, unsigned flags) { assert(!flags); ++p->unlocks; return 0; }
enum { kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange=0x34323076u };
static inline unsigned CVPixelBufferGetPixelFormatType(CVPixelBufferRef p) { return p->limited?0x34323076u:0x34323066u; }
#define DISPATCH_QUEUE_PRIORITY_DEFAULT 0
#define dispatch_get_global_queue(PRI,FLAGS) 0
static unsigned strips;
static void dispatch_apply_f(size_t count,int q,void *ctx,void (*fn)(void *,size_t)) {
  (void)q;assert(count==6);while(count) { ++strips;fn(ctx,--count); }
}
#define ONEIOS_GUEST_DELIVERY_COREVIDEO 1
#include "private_range.inc"
#include "guest_delivery.inc"

static void test_private_scope(void) {
  const size_t w=3840,h=2160,ybytes=w*h, bytes=ybytes*3/2;
  uint8_t *src=malloc(bytes),*dst=malloc(bytes);
  assert(src&&dst);
  for (size_t i=0; i<bytes; ++i) src[i]=(uint8_t)((i*13)^(i>>9));
  memset(dst,0x5a,bytes);
  struct MockPixel p={w,h,{w,w},{dst,dst+ybytes},true,false,0,0,false};
  // Every ordinary mode and still keeps its old fill function, even at UHD dimensions.
  assert(!oneios_guest_fill_private_packed(&p,src,w,h,false));
  assert(!p.locks&&!p.unlocks&&dst[0]==0x5a);
  assert(!oneios_guest_fill_private_packed(&p,src,1920,1080,true));
  p.width=2944;p.height=1656;
  assert(!oneios_guest_fill_private_packed(&p,src,w,h,true));
  p.width=w;p.height=h;p.strides[1]=w+64;
  assert(!oneios_guest_fill_private_packed(&p,src,w,h,true));
  p.strides[1]=w;p.nv12=false;
  assert(!oneios_guest_fill_private_packed(&p,src,w,h,true));
  assert(!p.locks&&!p.unlocks&&dst[0]==0x5a);
  p.nv12=true;p.lockFails=true;
  assert(!oneios_guest_fill_private_packed(&p,src,w,h,true));
  assert(p.locks==1 && p.unlocks==0);
  p.lockFails=false;p.planes[1]=NULL;
  assert(!oneios_guest_fill_private_packed(&p,src,w,h,true));
  assert(p.locks==2&&p.unlocks==1);
  for (size_t i=0;i<bytes;++i) assert(dst[i]==0x5a);
  p.planes[1]=dst+ybytes;
  assert(oneios_guest_fill_private_packed(&p,src,w,h,true));
  assert(p.locks==3&&p.unlocks==2&&!memcmp(src,dst,bytes));
  // Full byte ramps in every row, including saturated U/V and neutral.
  p.limited=true;
  for (size_t i=0;i<bytes;++i) src[i]=(uint8_t)i;
  assert(oneios_guest_fill_private_packed(&p,src,w,h,true));
  assert(strips==12);
  for(size_t i=0;i<bytes;++i) {
    double v=i<ybytes?16.+219.*src[i]/255.:128.+224.*((int)src[i]-128)/255.;
    assert(dst[i]==(uint8_t)(v+.5) && src[i]==(uint8_t)i);
  }
  free(src);free(dst);
}

static void test_fallback_range(void) {
  enum { W=256,H=10,YStride=259,UVStride=267 };
  uint8_t y[YStride*H],uv[UVStride*H/2];
  memset(y,77,sizeof(y));memset(uv,77,sizeof(uv));
  for(unsigned r=0;r<H;++r) for(unsigned c=0;c<W;++c)y[r*YStride+c]=(uint8_t)c;
  for(unsigned r=0;r<H/2;++r) for(unsigned c=0;c<W;++c)uv[r*UVStride+c]=(uint8_t)c;
  struct MockPixel p={W,H,{YStride,UVStride},{y,uv},true,false,0,0,false};
  assert(oneios_private_fallback_range(&p) && !p.locks); // 420f identity
  p.limited=true;
  assert(oneios_private_fallback_range(&p) && p.locks==1 && p.unlocks==1);
  for(unsigned r=0;r<H;++r) for(unsigned c=0;c<YStride;++c) {
    assert(y[r*YStride+c]==(c<W?(uint8_t)(16.+219.*c/255.+.5):77));
  }
  for(unsigned r=0;r<H/2;++r) for(unsigned c=0;c<UVStride;++c) {
    assert(uv[r*UVStride+c]==(c<W?(uint8_t)(128.+224.*((int)c-128)/255.+.5):77));
  }
}

int main(void) {
  struct OneIOSGuestTiming t={0};
  assert(oneios_guest_timing_avg_us(&t)==0);
  oneios_guest_timing_note(&t,0,1000000); // unavailable start ignored
  oneios_guest_timing_note(&t,5000,4000); // invalid monotonic duration ignored
  assert(t.samples==0);
  oneios_guest_timing_note(&t,1000,4000);
  oneios_guest_timing_note(&t,5000,14000);
  assert(t.samples==2 && t.sumNs==12000 && t.maxNs==9000);
  assert(oneios_guest_timing_avg_us(&t)==6);
  assert(OneIOSGuestPrivatePairMax==2);
  test_private_scope();
  test_fallback_range();
  return 0;
}
