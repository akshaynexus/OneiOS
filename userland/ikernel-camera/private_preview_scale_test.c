// SPDX-License-Identifier: GPL-3.0-or-later
#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <pthread.h>

// Run the actual six independent strips concurrently in reverse submission order.
// This checks byte parity, not GCD timing or thread reuse.
typedef int dispatch_queue_t;
#define DISPATCH_QUEUE_PRIORITY_DEFAULT 0
#define dispatch_get_global_queue(priority, flags) 0
struct HostStrip { void (*fn)(void *,size_t); void *context; size_t index; };

static void *host_worker(void *opaque) {
  struct HostStrip *s=opaque;
  s->fn(s->context,s->index);
  return NULL;
}

static void dispatch_apply_f(size_t count,dispatch_queue_t queue,void *context,void (*fn)(void *,size_t)) {
  (void)queue;
  struct HostStrip strips[6];
  pthread_t threads[6];
  assert(count==6);
  for(size_t i=0;i<count;++i) {
    strips[i]=(struct HostStrip){fn,context,count-1-i};
    assert(!pthread_create(&threads[i],NULL,host_worker,&strips[i]));
  }
  for(size_t i=0;i<count;++i) assert(!pthread_join(threads[i],NULL));
}

typedef struct MockPixel {
  unsigned w,h;
  size_t stride[2];
  uint8_t *plane[2];
  uint32_t format;
  bool fail_lock;
  unsigned locks,unlocks;
} *CVPixelBufferRef;
static inline bool oneios_processed_nv12_output(CVPixelBufferRef p) {
  return p && (p->format==0x34323076u || p->format==0x34323066u) && p->w>=2 && p->h>=2 && !((p->w|p->h)&1) &&
      p->stride[0]>=p->w && p->stride[1]>=p->w;
}
static inline size_t CVPixelBufferGetWidthOfPlane(CVPixelBufferRef p,unsigned i) { return i?p->w/2:p->w; }
static inline size_t CVPixelBufferGetHeightOfPlane(CVPixelBufferRef p,unsigned i) { return i?p->h/2:p->h; }
static inline size_t CVPixelBufferGetBytesPerRowOfPlane(CVPixelBufferRef p,unsigned i) { return p->stride[i]; }
static inline int CVPixelBufferLockBaseAddress(CVPixelBufferRef p,unsigned flags) { assert(!flags); ++p->locks; return p->fail_lock; }
static inline void *CVPixelBufferGetBaseAddressOfPlane(CVPixelBufferRef p,unsigned i) { return p->plane[i]; }
static inline int CVPixelBufferUnlockBaseAddress(CVPixelBufferRef p,unsigned flags) { assert(!flags); ++p->unlocks; return 0; }
#define kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange 0x34323076u
static inline unsigned CVPixelBufferGetPixelFormatType(CVPixelBufferRef p) { return p->format; }
#define ONEIOS_GUEST_DELIVERY_COREVIDEO 1
#include "private_range.inc"
#include "private_preview_scale.inc"

static uint32_t rng=0x13ddde77;
static uint8_t next(void) {
  rng^=rng<<13; rng^=rng>>17; rng^=rng<<5;
  return (uint8_t)rng;
}

// Independent exact area oracle, not the production indexed/Q7 filter.
// Pixel footprints are normalized by the original source sample dimensions.
static unsigned overlap(unsigned lo,unsigned hi,unsigned n,unsigned d) {
  unsigned a=n*d,b=a+d,start=lo>a?lo:a,end=hi<b?hi:b;
  return end>start?end-start:0;
}
static unsigned reference(const uint8_t *src,unsigned sw,unsigned sh,size_t ss,
                          unsigned dw,unsigned dh,unsigned x,unsigned y,unsigned ch,unsigned c) {
  uint64_t total=0,scale=(uint64_t)sw*sh;
  unsigned l=x*sw,r=l+sw,t=y*sh,b=t+sh;
  for(unsigned sy=t/dh;sy<(b+dh-1)/dh;++sy)
    for(unsigned sx=l/dw;sx<(r+dw-1)/dw;++sx)
      total+=(uint64_t)src[(size_t)sy*ss+(size_t)sx*ch+c]*overlap(t,b,sy,dh)*overlap(l,r,sx,dw);
  return (unsigned)((total+scale/2)/scale);
}

static void compare_plane(unsigned sw,unsigned sh,unsigned dw,unsigned dh,unsigned channels) {
  size_t ss=sw*channels+13,ds=dw*channels+17,ns=ss*sh,nd=ds*(dh+8);
  uint8_t *src=malloc(ns),*v=malloc(nd),*s=malloc(nd);
  assert(src&&v&&s);
  for (size_t i=0;i<ns;++i) src[i]=next();
  memset(v,0x5a,nd); memset(s,0x5a,nd);
  assert(oneios_guest_scale_plane(src,sw,sh,ss,v,dw,dh,ds,channels,true));
  assert(oneios_guest_scale_plane(src,sw,sh,ss,s,dw,dh,ds,channels,false));
  assert(!memcmp(v,s,nd));
  for(unsigned y=0;y<dh;++y) {
    for(unsigned x=0;x<dw;++x)
      for(unsigned c=0;c<channels;++c) {
        unsigned expected=reference(src,sw,sh,ss,dw,dh,x,y,channels,c);
        int delta=(int)v[(size_t)y*ds+(size_t)x*channels+c]-(int)expected;
        assert(delta>=-2 && delta<=2);
      }
    for(size_t j=(size_t)dw*channels;j<ds;++j) assert(v[(size_t)y*ds+j]==0x5a);
  }
  for(size_t i=ds*dh;i<nd;++i) assert(v[i]==0x5a);
  if(channels==2) {
    for(unsigned y=0;y<sh;++y) for(unsigned x=0;x<sw;++x) {
      src[(size_t)y*ss+2*x]=17;src[(size_t)y*ss+2*x+1]=235;
    }
    assert(oneios_guest_scale_plane(src,sw,sh,ss,v,dw,dh,ds,channels,true));
    for(unsigned y=0;y<dh;++y) for(unsigned x=0;x<dw;++x) {
      assert(v[(size_t)y*ds+2*x]==17); assert(v[(size_t)y*ds+2*x+1]==235);
    }
  }
  free(src);free(v);free(s);
}

// Compare the two- and three-row paths against the original three-tap Q7
// expression for all normalized coefficient triples, including 128 and 0.
// Padded destination and NULL unused third input exercise the no-read path.
static void compare_vertical(void) {
  enum { Bytes=64,Padding=19 };
  uint8_t input[3][Bytes],expected[Bytes+Padding],out[Bytes+Padding];
  for(unsigned i=0;i<3;++i) for(unsigned x=0;x<Bytes;++x)
    input[i][x]=x%4==0?0:x%4==1?255:next();
  for(unsigned wa=0;wa<=128;++wa) for(unsigned wb=0;wb<=128-wa;++wb) {
    unsigned wc=128-wa-wb;
    struct OneIOSAreaTap p={{0,1,2},{(uint8_t)wa,(uint8_t)wb,(uint8_t)wc}};
    memset(expected,0x5a,sizeof(expected));
    for(unsigned x=0;x<Bytes;++x)
      expected[x]=(uint8_t)((input[0][x]*wa+input[1][x]*wb+input[2][x]*wc+64)/128);
    for(unsigned vector=0;vector<=1;++vector) {
      memset(out,0x5a,sizeof(out));
      oneios_area_vertical(input[0],input[1],wc?input[2]:NULL,out,Bytes,&p,vector!=0);
      assert(!memcmp(out,expected,sizeof(out)));
    }
  }
}

// Preserve the original exact Q7 computation as a fixture-only oracle.
// This independently selects all three vertical rows (even zero weights)
// and applies the previous arithmetic to every destination byte.
static void original_q7_plane(const uint8_t *src,unsigned sw,unsigned sh,size_t ss,
                               uint8_t *dst,unsigned dw,unsigned dh,size_t ds,unsigned channels) {
  struct OneIOSAreaPlane p;
  assert(oneios_area_prepare(&p,src,sw,sh,ss,dst,dw,dh,ds,channels));
  uint8_t rows[ONEIOS_AREA_TAPS][ONEIOS_AREA_MAX_ROW];
  unsigned cached[ONEIOS_AREA_TAPS]={UINT_MAX,UINT_MAX,UINT_MAX};
  for(unsigned y=0;y<dh;++y) {
    struct OneIOSAreaTap t=oneios_area_tap(sh,dh,y);
    const uint8_t *row[ONEIOS_AREA_TAPS];
    for(unsigned i=0;i<ONEIOS_AREA_TAPS;++i) {
      unsigned from=t.index[i],slot=from%ONEIOS_AREA_TAPS;
      if(cached[slot]!=from) {
        oneios_area_horizontal(src+(size_t)from*ss,rows[slot],p.blocks,p.bytes,false);
        cached[slot]=from;
      }
      row[i]=rows[slot];
    }
    for(unsigned x=0;x<p.bytes;++x) {
      unsigned sum=row[0][x]*t.weight[0]+row[1][x]*t.weight[1]+row[2][x]*t.weight[2];
      dst[(size_t)y*ds+x]=(uint8_t)((sum+64)/128);
    }
  }
}

// Independent normalized Q7 oracle: horizontal half/half then vertical
// half/half. A single 4-tap round is not the same at rounding edges.
static void reference_half(const uint8_t *src,size_t ss,uint8_t *dst,size_t ds,
                            unsigned dw,unsigned dh,unsigned channels) {
  for(unsigned y=0;y<dh;++y) for(unsigned x=0;x<dw;++x) for(unsigned c=0;c<channels;++c) {
    size_t i=(size_t)y*2u*ss+2u*x*channels+c;
    unsigned top=(src[i]*64u+src[i+channels]*64u+64u)/128u;
    unsigned bottom=(src[i+ss]*64u+src[i+ss+channels]*64u+64u)/128u;
    dst[(size_t)y*ds+(size_t)x*channels+c]=(uint8_t)((top*64u+bottom*64u+64u)/128u);
  }
}
// Compare against the original serial per-plane scalar arithmetic and
// independent destination strides. Include extended rows and row padding in
// equality checks, then repeat with the vector and parallel combinations.
static void compare_pair(unsigned sw,unsigned sh,unsigned dw,unsigned dh,bool half) {
  size_t sY=sw+19,sUV=sw+37,dY=dw+33,dUV=dw+57;
  size_t srcBytes=sY*sh+sUV*(sh/2),yBytes=dY*(dh+4),uvBytes=dUV*(dh/2+3);
  uint8_t *src=malloc(srcBytes),*y=malloc(yBytes),*uv=malloc(uvBytes),*sy=malloc(yBytes),*suv=malloc(uvBytes);
  assert(src&&y&&uv&&sy&&suv);
  for(size_t i=0;i<srcBytes;++i) src[i]=next();
  // Half uses explicit saturated and distinct U/V patterns alongside random values.
  if(half) for(unsigned r=0;r<sh/2;++r) for(unsigned x=0;x<sw;x+=16) {
    uint8_t *p=src+sY*sh+r*sUV+x;
    p[0]=0;p[1]=255;p[2]=(uint8_t)(r&1u);p[3]=254;
  }
  memset(sy,0x5a,yBytes);memset(suv,0x5a,uvBytes);
  if(half) {
    reference_half(src,sY,sy,dY,dw,dh,1);
    reference_half(src+sY*sh,sUV,suv,dUV,dw/2,dh/2,2);
  } else {
    original_q7_plane(src,sw,sh,sY,sy,dw,dh,dY,1);
    original_q7_plane(src+sY*sh,sw/2,sh/2,sUV,suv,dw/2,dh/2,dUV,2);
  }
  bool (*scale)(const uint8_t*,unsigned,unsigned,size_t,size_t,uint8_t*,uint8_t*,unsigned,unsigned,
                size_t,size_t,bool,bool)=half?oneios_guest_half_pair:oneios_guest_scale_pair;
  for(unsigned vector=0;vector<=1;++vector) {
    memset(y,0x5a,yBytes);memset(uv,0x5a,uvBytes);
    assert(scale(src,sw,sh,sY,sUV,y,uv,dw,dh,dY,dUV,vector!=0,false));
    assert(!memcmp(sy,y,yBytes)&&!memcmp(suv,uv,uvBytes));
  }
  // Limited-range uses the same filter, then maps once; padding and
  // unused rows stay intact and U/V remain distinct even at saturation.
  assert(scale(src,sw,sh,sY,sUV,y,uv,dw,dh,dY,dUV,true,true));
  for(unsigned r=0;r<dh;++r) for(unsigned x=0;x<dw;++x)
    assert(y[r*dY+x]==(uint8_t)(16.+219.*sy[r*dY+x]/255.+.5));
  for(unsigned r=0;r<dh/2;++r) for(unsigned x=0;x<dw;++x)
    assert(uv[r*dUV+x]==(uint8_t)(128.+224.*((int)suv[r*dUV+x]-128)/255.+.5));
  assert(scale(src,sw,sh,sY,sUV,y,uv,dw,dh,dY,dUV,true,false));
  // A bad geometry must run no strip and must not modify either plane.
  assert(!scale(src,sw,sh,sY,sUV,y,uv,dw,dh,dw-1,dUV,true,false));
  assert(!scale(src,sw,sh,sY,sUV,y,uv,dw,dh,dY,dw-1,true,false));
  if(half) {
    assert(!scale(src,sw,sh,sw-1,sUV,y,uv,dw,dh,dY,dUV,true,false));
    assert(!scale(src,sw,sh,sY,SIZE_MAX,y,uv,dw,dh,dY,dUV,true,false));
    assert(!scale(src,sw,sh,sY,sUV,y,uv,dw,dh-2,dY,dUV,true,false));
    assert(!scale(src,sw,sh,sY,sUV,y,NULL,dw,dh,dY,dUV,true,false));
  }
  assert(!memcmp(sy,y,yBytes)&&!memcmp(suv,uv,uvBytes));
  free(src);free(y);free(uv);free(sy);free(suv);
}


static void test_half_scope(void) {
  const unsigned sw=3840,sh=2160,dw=1920,dh=1080;
  size_t srcBytes=(size_t)sw*sh*3/2,ds=dw+64;
  uint8_t *src=malloc(srcBytes),*y=malloc(ds*(dh+8)),*uv=malloc(ds*(dh/2+8));
  assert(src&&y&&uv);memset(src,37,srcBytes);memset(y,0x5a,ds*(dh+8));memset(uv,0x5a,ds*(dh/2+8));
  struct MockPixel p={dw,dh,{ds,ds},{y,uv},0x34323076u,false,0,0};
  bool half=true;
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,false,true,&half)&&!half);
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,false,&half)&&!half);
  p.format=0x78343230u;
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,&half)&&!half);
  p.format=0x34323076u;p.w=dw+2;
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,&half)&&!half);
  p.w=dw;
  assert(!p.locks&&!p.unlocks&&y[0]==0x5a&&uv[0]==0x5a);
#if defined(ONEIOS_AREA_NEON)||defined(ONEIOS_AREA_SSSE3)
  p.fail_lock=true;
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,&half)&&!half);
  assert(p.locks==1&&!p.unlocks);
  p.fail_lock=false;p.plane[1]=NULL;
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,&half)&&!half);
  assert(p.locks==2&&p.unlocks==1&&y[0]==0x5a);
  p.plane[1]=uv;
  assert(oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,&half)&&half);
  assert(p.locks==3&&p.unlocks==2);
  assert(y[0]==(uint8_t)(16.+219.*37/255.+.5) && uv[0]==(uint8_t)(128.+224.*(37-128)/255.+.5)); // 420v
  p.format=0x34323066u;
  assert(oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,&half)&&half);
  assert(p.locks==4&&p.unlocks==3);
  for(unsigned i=0;i<dh+8;++i) for(size_t x=0;x<ds;++x)
    assert(y[(size_t)i*ds+x] == (i<dh&&x<dw?37:0x5a));
  for(unsigned i=0;i<dh/2+8;++i) for(size_t x=0;x<ds;++x)
    assert(uv[(size_t)i*ds+x] == (i<dh/2&&x<dw?37:0x5a));
#endif
  free(src);free(y);free(uv);
}

static void test_scope(void) {
  const unsigned sw=3840,sh=2160,dw=2944,dh=1656;
  size_t srcBytes=(size_t)sw*sh*3/2,ds=dw+64;
  uint8_t *src=malloc(srcBytes),*y=malloc(ds*(dh+8)),*uv=malloc(ds*(dh/2+8));
  assert(src&&y&&uv); memset(src,37,srcBytes);memset(y,0x5a,ds*(dh+8));memset(uv,0x5a,ds*(dh/2+8));
  struct MockPixel p={dw,dh,{ds,ds},{y,uv},0x34323076u,false,0,0};
  // Only actual PRIVATE secondary scope. Full-size primary, other ratios, and
  // failed format/geometry go through the ordinary provider path.
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,false,true,NULL));
  p.format=0x78343230u;assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,NULL)); // x420/P010 excluded
  p.format=0x34323076u; // actual 420v log shape
  p.w=dw+2;assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,NULL));p.w=dw;
  assert(!p.locks&&!p.unlocks&&y[0]==0x5a&&uv[0]==0x5a);
#if defined(ONEIOS_AREA_NEON)||defined(ONEIOS_AREA_SSSE3)
  p.fail_lock=true;
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,NULL));
  assert(p.locks==1&&!p.unlocks);
  p.fail_lock=false;p.plane[1]=NULL;
  assert(!oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,NULL));
  assert(p.locks==2&&p.unlocks==1&&y[0]==0x5a);
  p.plane[1]=uv;
  assert(oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,NULL));
  assert(p.locks==3&&p.unlocks==2);
  assert(y[0]==(uint8_t)(16.+219.*37/255.+.5) && uv[0]==(uint8_t)(128.+224.*(37-128)/255.+.5)); // 420v
  p.format=0x34323066u; // same byte-plane layout in the 420f pool
  assert(oneios_guest_fill_private_scaled_preview(&p,src,sw,sh,true,true,NULL));
  assert(p.locks==4&&p.unlocks==3);
  for(unsigned r=0;r<dh;++r) {
    for(unsigned x=0;x<dw;++x) assert(y[(size_t)r*ds+x]==37);
    for(size_t x=dw;x<ds;++x) assert(y[(size_t)r*ds+x]==0x5a);
  }
  for(size_t i=ds*dh;i<ds*(dh+8);++i) assert(y[i]==0x5a);
  for(unsigned r=0;r<dh/2;++r) {
    for(unsigned x=0;x<dw;++x) assert(uv[(size_t)r*ds+x]==37);
    for(size_t x=dw;x<ds;++x) assert(uv[(size_t)r*ds+x]==0x5a);
  }
  for(size_t i=ds*(dh/2);i<ds*(dh/2+8);++i) assert(uv[i]==0x5a);
#endif
  free(src);free(y);free(uv);
}

int main(void) {
  assert(!oneios_area_geometry(3840,2160,1920,1080,3840,1920,1)); // ratio too large
  assert(!oneios_area_geometry(3840,2160,2944,1658,3840,2944,1)); // nonmatching aspect/crop
  assert(!oneios_area_geometry(3840,2160,3840,2160,3840,3840,1)); // primary exact
  assert(!oneios_area_geometry(3840,2160,2944,1656,3839,2944,1));
  assert(!oneios_area_geometry(3840,2160,2944,1656,3840,2943,1));
  assert(!oneios_area_geometry(31,31,24,24,31,24,1)); // vector row too short
  assert(!oneios_area_geometry(64,64,50,50,64,50,1)); // non-vector tail fallback
  compare_vertical();
  compare_plane(3840,2160,2944,1656,1);
  compare_plane(1920,1080,1472,828,2);
  compare_plane(48,48,32,32,1); // ratio bound and right-edge table clamping
  compare_plane(24,24,16,16,2);
  compare_plane(64,64,48,48,1);
  compare_plane(65,65,64,64,1); // near-unity normalized weights
  compare_pair(3840,2160,2944,1656,false);
  compare_pair(192,192,128,128,false); // all strip/row boundaries
  compare_pair(192,96,128,64,false); // asymmetric heights
  compare_pair(256,88,192,66,false); // uneven strip remainder in both planes
  compare_pair(288,162,256,144,false); // near-unity
  compare_pair(3840,2160,1920,1080,true);
  compare_pair(64,16,32,8,true);
  compare_pair(160,12,80,6,true);
  test_scope();
  test_half_scope();
  return 0;
}
