// SPDX-License-Identifier: GPL-3.0-or-later
// A small separable area filter for the PRIVATE secondary viewfinder only.
// The native/movie buffer still receives the original UHD image. The lesser
// preview uses normalized area weights, no color conversion or crop. Unlike
// nearest-neighbor, elementary area coverage suppresses downscale aliasing.
// Lanczos from the ordinary provider remains the fallback for other geometries.
#include <limits.h>
#if defined(__aarch64__) || defined(__arm64__)
#include <arm_neon.h>
#define ONEIOS_AREA_NEON 1
#elif defined(__SSSE3__)
#include <tmmintrin.h>
#define ONEIOS_AREA_SSSE3 1
#endif

#define ONEIOS_AREA_MAX_ROW 4096u
#define ONEIOS_AREA_VECTOR_BYTES 16u
#define ONEIOS_AREA_TAPS 3u
#define ONEIOS_AREA_Q 7u
#define ONEIOS_AREA_ONE (1u << ONEIOS_AREA_Q)

struct OneIOSAreaTap {
  uint16_t index[ONEIOS_AREA_TAPS];
  uint8_t weight[ONEIOS_AREA_TAPS];
};
struct OneIOSAreaBlock {
  uint16_t baseByte;
  uint8_t index[ONEIOS_AREA_TAPS][ONEIOS_AREA_VECTOR_BYTES];
  uint8_t weight[ONEIOS_AREA_TAPS][ONEIOS_AREA_VECTOR_BYTES];
};

// Output pixel x covers [x*source/dest, (x+1)*source/dest). The interval
// uses integral units in which each input pixel is dest units wide.
// For a ratio <=3/2 the interval crosses at most three input pixels.
// Quantize cumulative coverage so exactly 128 weight units are conserved.
static struct OneIOSAreaTap oneios_area_tap(unsigned source,unsigned dest,unsigned x) {
  const unsigned left=x*source,right=left+source,first=left/dest;
  struct OneIOSAreaTap a={0};
  unsigned prior=0;
  for (unsigned i=0;i<ONEIOS_AREA_TAPS;++i) {
    unsigned cell=first+i, cellRight=(cell+1)*dest;
    unsigned end=cellRight<right?cellRight:right;
    unsigned covered=end>left?end-left:0;
    unsigned rounded=(covered*ONEIOS_AREA_ONE + source/2)/source;
    a.index[i]=(uint16_t)(cell<source?cell:source-1);
    a.weight[i]=(uint8_t)(rounded-prior);
    prior=rounded;
  }
  return a;
}

static bool oneios_area_geometry(unsigned sourceW,unsigned sourceH,unsigned dstW,unsigned dstH,
                                size_t srcStride,size_t dstStride,unsigned channels) {
  if ((channels!=1 && channels!=2) || !dstW || !dstH ||
      sourceW>ONEIOS_AREA_MAX_ROW/channels || sourceH>4096u ||
      dstW>=sourceW || dstH>=sourceH ||
      2*sourceW>3*dstW || 2*sourceH>3*dstH ||
      sourceW*dstH!=sourceH*dstW)
    return false;
  const unsigned srcBytes=sourceW*channels,dstBytes=dstW*channels;
  return srcBytes>=32 && dstBytes%ONEIOS_AREA_VECTOR_BYTES==0 &&
         srcStride>=srcBytes && dstStride>=dstBytes &&
         srcStride<=SIZE_MAX/sourceH && dstStride<=SIZE_MAX/dstH;
}

static bool oneios_area_build_blocks(struct OneIOSAreaBlock *blocks,
                                     unsigned source,unsigned dest,unsigned channels) {
  unsigned srcBytes=source*channels,dstBytes=dest*channels;
  for (unsigned x=0; x<dstBytes; x+=ONEIOS_AREA_VECTOR_BYTES) {
    struct OneIOSAreaBlock *block=&blocks[x/ONEIOS_AREA_VECTOR_BYTES];
    unsigned base=oneios_area_tap(source,dest,x/channels).index[0]*channels;
    if (base>srcBytes-32) base=srcBytes-32; // vector reads never cross a real row
    block->baseByte=(uint16_t)base;
    for (unsigned j=0;j<ONEIOS_AREA_VECTOR_BYTES;++j) {
      unsigned byte=x+j, channel=byte%channels;
      struct OneIOSAreaTap a=oneios_area_tap(source,dest,byte/channels);
      for (unsigned k=0;k<ONEIOS_AREA_TAPS;++k) {
        unsigned index=a.index[k]*channels+channel;
        if (index<base || index-base>=32) return false;
        block->index[k][j]=(uint8_t)(index-base);
        block->weight[k][j]=a.weight[k];
      }
    }
  }
  return true;
}

static uint8_t oneios_area_mix_scalar(unsigned a,unsigned b,unsigned c,
                                      unsigned wa,unsigned wb,unsigned wc) {
  return (uint8_t)((a*wa+b*wb+c*wc+ONEIOS_AREA_ONE/2)>>ONEIOS_AREA_Q);
}

#if defined(ONEIOS_AREA_NEON)
static uint8x16_t oneios_area_mix2_vector(uint8x16_t a,uint8x16_t b,
                                          uint8x16_t wa,uint8x16_t wb) {
  uint16x8_t lo=vmull_u8(vget_low_u8(a),vget_low_u8(wa));
  uint16x8_t hi=vmull_u8(vget_high_u8(a),vget_high_u8(wa));
  lo=vmlal_u8(lo,vget_low_u8(b),vget_low_u8(wb));
  hi=vmlal_u8(hi,vget_high_u8(b),vget_high_u8(wb));
  return vcombine_u8(vrshrn_n_u16(lo,ONEIOS_AREA_Q),vrshrn_n_u16(hi,ONEIOS_AREA_Q));
}
static uint8x16_t oneios_area_mix_vector(uint8x16_t a,uint8x16_t b,uint8x16_t c,
                                         uint8x16_t wa,uint8x16_t wb,uint8x16_t wc) {
  uint16x8_t lo=vmull_u8(vget_low_u8(a),vget_low_u8(wa));
  uint16x8_t hi=vmull_u8(vget_high_u8(a),vget_high_u8(wa));
  lo=vmlal_u8(lo,vget_low_u8(b),vget_low_u8(wb));
  hi=vmlal_u8(hi,vget_high_u8(b),vget_high_u8(wb));
  lo=vmlal_u8(lo,vget_low_u8(c),vget_low_u8(wc));
  hi=vmlal_u8(hi,vget_high_u8(c),vget_high_u8(wc));
  return vcombine_u8(vrshrn_n_u16(lo,ONEIOS_AREA_Q),vrshrn_n_u16(hi,ONEIOS_AREA_Q));
}
#elif defined(ONEIOS_AREA_SSSE3)
static __m128i oneios_area_gather(__m128i lo,__m128i hi,__m128i idx) {
  __m128i highMask=_mm_cmpgt_epi8(idx,_mm_set1_epi8(15));
  return _mm_or_si128(_mm_shuffle_epi8(lo,_mm_or_si128(idx,highMask)),
                     _mm_shuffle_epi8(hi,_mm_sub_epi8(idx,_mm_set1_epi8(16))));
}
static __m128i oneios_area_mix2_vector(__m128i a,__m128i b,__m128i wa,__m128i wb) {
  __m128i z=_mm_setzero_si128();
  __m128i lo=_mm_mullo_epi16(_mm_unpacklo_epi8(a,z),_mm_unpacklo_epi8(wa,z));
  __m128i hi=_mm_mullo_epi16(_mm_unpackhi_epi8(a,z),_mm_unpackhi_epi8(wa,z));
  lo=_mm_add_epi16(lo,_mm_mullo_epi16(_mm_unpacklo_epi8(b,z),_mm_unpacklo_epi8(wb,z)));
  hi=_mm_add_epi16(hi,_mm_mullo_epi16(_mm_unpackhi_epi8(b,z),_mm_unpackhi_epi8(wb,z)));
  __m128i round=_mm_set1_epi16(ONEIOS_AREA_ONE/2);
  return _mm_packus_epi16(_mm_srli_epi16(_mm_add_epi16(lo,round),ONEIOS_AREA_Q),
                          _mm_srli_epi16(_mm_add_epi16(hi,round),ONEIOS_AREA_Q));
}
static __m128i oneios_area_mix_vector(__m128i a,__m128i b,__m128i c,
                                      __m128i wa,__m128i wb,__m128i wc) {
  __m128i z=_mm_setzero_si128();
  __m128i lo=_mm_mullo_epi16(_mm_unpacklo_epi8(a,z),_mm_unpacklo_epi8(wa,z));
  __m128i hi=_mm_mullo_epi16(_mm_unpackhi_epi8(a,z),_mm_unpackhi_epi8(wa,z));
  lo=_mm_add_epi16(lo,_mm_mullo_epi16(_mm_unpacklo_epi8(b,z),_mm_unpacklo_epi8(wb,z)));
  hi=_mm_add_epi16(hi,_mm_mullo_epi16(_mm_unpackhi_epi8(b,z),_mm_unpackhi_epi8(wb,z)));
  lo=_mm_add_epi16(lo,_mm_mullo_epi16(_mm_unpacklo_epi8(c,z),_mm_unpacklo_epi8(wc,z)));
  hi=_mm_add_epi16(hi,_mm_mullo_epi16(_mm_unpackhi_epi8(c,z),_mm_unpackhi_epi8(wc,z)));
  __m128i round=_mm_set1_epi16(ONEIOS_AREA_ONE/2);
  return _mm_packus_epi16(_mm_srli_epi16(_mm_add_epi16(lo,round),ONEIOS_AREA_Q),
                          _mm_srli_epi16(_mm_add_epi16(hi,round),ONEIOS_AREA_Q));
}
#endif

static void oneios_area_horizontal(const uint8_t *src,uint8_t *dst,
                                    const struct OneIOSAreaBlock *blocks,
                                    unsigned bytes,bool vector) {
  for (unsigned x=0;x<bytes;x+=ONEIOS_AREA_VECTOR_BYTES) {
    const struct OneIOSAreaBlock *p=&blocks[x/ONEIOS_AREA_VECTOR_BYTES];
    const uint8_t *row=src+p->baseByte;
#if defined(ONEIOS_AREA_NEON)
    if (vector) {
      uint8x16x2_t table={{vld1q_u8(row),vld1q_u8(row+16)}};
      uint8x16_t a=vqtbl2q_u8(table,vld1q_u8(p->index[0]));
      uint8x16_t b=vqtbl2q_u8(table,vld1q_u8(p->index[1]));
      uint8x16_t c=vqtbl2q_u8(table,vld1q_u8(p->index[2]));
      vst1q_u8(dst+x,oneios_area_mix_vector(a,b,c,vld1q_u8(p->weight[0]),
                                          vld1q_u8(p->weight[1]),vld1q_u8(p->weight[2])));
      continue;
    }
#elif defined(ONEIOS_AREA_SSSE3)
    if (vector) {
      __m128i lo=_mm_loadu_si128((const __m128i *)row),hi=_mm_loadu_si128((const __m128i *)(row+16));
      __m128i a=oneios_area_gather(lo,hi,_mm_loadu_si128((const __m128i *)p->index[0]));
      __m128i b=oneios_area_gather(lo,hi,_mm_loadu_si128((const __m128i *)p->index[1]));
      __m128i c=oneios_area_gather(lo,hi,_mm_loadu_si128((const __m128i *)p->index[2]));
      _mm_storeu_si128((__m128i *)(dst+x),oneios_area_mix_vector(a,b,c,
          _mm_loadu_si128((const __m128i *)p->weight[0]),_mm_loadu_si128((const __m128i *)p->weight[1]),
          _mm_loadu_si128((const __m128i *)p->weight[2])));
      continue;
    }
#else
    (void)vector;
#endif
    for (unsigned j=0;j<ONEIOS_AREA_VECTOR_BYTES;++j)
      dst[x+j]=oneios_area_mix_scalar(row[p->index[0][j]],row[p->index[1][j]],row[p->index[2][j]],
          p->weight[0][j],p->weight[1][j],p->weight[2][j]);
  }
}

static void oneios_area_vertical(const uint8_t *a,const uint8_t *b,const uint8_t *c,
                                  uint8_t *dst,unsigned bytes,const struct OneIOSAreaTap *p,bool vector) {
  // Most rows in the UHD -> 2944x1656 preview touch only two samples. Use
  // the quantized Q7 weights, not a geometry shortcut: a zero third weight
  // has no influence on the rounded result. Such rows need no third buffer.
  if (!p->weight[2]) {
#if defined(ONEIOS_AREA_NEON)
    if (vector) {
      uint8x16_t wa=vdupq_n_u8(p->weight[0]),wb=vdupq_n_u8(p->weight[1]);
      for (unsigned x=0;x<bytes;x+=ONEIOS_AREA_VECTOR_BYTES)
        vst1q_u8(dst+x,oneios_area_mix2_vector(vld1q_u8(a+x),vld1q_u8(b+x),wa,wb));
      return;
    }
#elif defined(ONEIOS_AREA_SSSE3)
    if (vector) {
      __m128i wa=_mm_set1_epi8((char)p->weight[0]),wb=_mm_set1_epi8((char)p->weight[1]);
      for (unsigned x=0;x<bytes;x+=ONEIOS_AREA_VECTOR_BYTES)
        _mm_storeu_si128((__m128i *)(dst+x),oneios_area_mix2_vector(
            _mm_loadu_si128((const __m128i *)(a+x)),_mm_loadu_si128((const __m128i *)(b+x)),wa,wb));
      return;
    }
#endif
    for (unsigned x=0;x<bytes;++x)
      dst[x]=oneios_area_mix_scalar(a[x],b[x],0,p->weight[0],p->weight[1],0);
    return;
  }
#if defined(ONEIOS_AREA_NEON)
  if (vector) {
    uint8x16_t wa=vdupq_n_u8(p->weight[0]),wb=vdupq_n_u8(p->weight[1]),wc=vdupq_n_u8(p->weight[2]);
    for (unsigned x=0;x<bytes;x+=ONEIOS_AREA_VECTOR_BYTES)
      vst1q_u8(dst+x,oneios_area_mix_vector(vld1q_u8(a+x),vld1q_u8(b+x),vld1q_u8(c+x),wa,wb,wc));
    return;
  }
#elif defined(ONEIOS_AREA_SSSE3)
  if (vector) {
    __m128i wa=_mm_set1_epi8((char)p->weight[0]),wb=_mm_set1_epi8((char)p->weight[1]),wc=_mm_set1_epi8((char)p->weight[2]);
    for (unsigned x=0;x<bytes;x+=ONEIOS_AREA_VECTOR_BYTES)
      _mm_storeu_si128((__m128i *)(dst+x),oneios_area_mix_vector(_mm_loadu_si128((const __m128i *)(a+x)),
          _mm_loadu_si128((const __m128i *)(b+x)),_mm_loadu_si128((const __m128i *)(c+x)),wa,wb,wc));
    return;
  }
#else
  (void)vector;
#endif
  for (unsigned x=0;x<bytes;++x)
    dst[x]=oneios_area_mix_scalar(a[x],b[x],c[x],p->weight[0],p->weight[1],p->weight[2]);
}

// Width is in component samples, not bytes. UV uses channels=2 and its own
// half-sized sample lattice; the filter never mixes U and V. Immutable plans
// share the horizontal tap table between workers; each strip owns its rows.
struct OneIOSAreaPlane {
  const uint8_t *src;
  uint8_t *dst;
  size_t srcStride,dstStride;
  unsigned srcH,dstH,bytes;
  struct OneIOSAreaBlock blocks[ONEIOS_AREA_MAX_ROW/ONEIOS_AREA_VECTOR_BYTES];
};

static bool oneios_area_prepare(struct OneIOSAreaPlane *p,
                                const uint8_t *src,unsigned srcW,unsigned srcH,size_t srcStride,
                                uint8_t *dst,unsigned dstW,unsigned dstH,size_t dstStride,
                                unsigned channels) {
  if (!src || !dst || !oneios_area_geometry(srcW,srcH,dstW,dstH,srcStride,dstStride,channels) ||
      !oneios_area_build_blocks(p->blocks,srcW,dstW,channels)) return false;
  p->src=src;p->dst=dst;
  p->srcStride=srcStride;p->dstStride=dstStride;
  p->srcH=srcH;p->dstH=dstH;p->bytes=dstW*channels;
  return true;
}

static void oneios_area_rows(const struct OneIOSAreaPlane *plane,unsigned begin,unsigned end,bool vector) {
  // Three neighboring input rows are sufficient; source indices in a tap
  // are contiguous, so modulo-three slots cannot collide except identical edge clamps.
  // A worker starting in the middle of the frame gets the same taps by
  // absolute output row, and never depends on another strip's private cache.
  uint8_t rows[ONEIOS_AREA_TAPS][ONEIOS_AREA_MAX_ROW];
  unsigned cached[ONEIOS_AREA_TAPS]={UINT_MAX,UINT_MAX,UINT_MAX};
  for (unsigned y=begin;y<end;++y) {
    struct OneIOSAreaTap p=oneios_area_tap(plane->srcH,plane->dstH,y);
    const uint8_t *row[ONEIOS_AREA_TAPS]={NULL};
    unsigned taps=p.weight[2]?ONEIOS_AREA_TAPS:2u;
    for (unsigned i=0;i<taps;++i) {
      unsigned from=p.index[i],slot=from%ONEIOS_AREA_TAPS;
      if (cached[slot]!=from) {
        oneios_area_horizontal(plane->src+(size_t)from*plane->srcStride,rows[slot],
                              plane->blocks,plane->bytes,vector);
        cached[slot]=from;
      }
      row[i]=rows[slot];
    }
    // Each worker owns a disjoint range of rows and writes active components
    // only, never the neighboring strip's padding or extended pixels.
    oneios_area_vertical(row[0],row[1],row[2],plane->dst+(size_t)y*plane->dstStride,
                         plane->bytes,&p,vector);
  }
}

static inline bool oneios_guest_scale_plane(const uint8_t *src,unsigned srcW,unsigned srcH,size_t srcStride,
                                           uint8_t *dst,unsigned dstW,unsigned dstH,size_t dstStride,
                                           unsigned channels,bool vector) {
  struct OneIOSAreaPlane p;
  if (!oneios_area_prepare(&p,src,srcW,srcH,srcStride,dst,dstW,dstH,dstStride,channels)) return false;
  oneios_area_rows(&p,0,p.dstH,vector);
  return true;
}

// Exact 2:1 separable box filter for a real FHD secondary pool. It uses
// the same rounded Q7 half/half taps as the area filter on each axis:
// avg(avg(top-left,top-right),avg(bottom-left,bottom-right)). Preserve
// separate U/V component lattices and do not touch row padding.
static bool oneios_half_geometry(unsigned sw,unsigned sh,unsigned dw,unsigned dh,
                                  size_t ss,size_t ds,unsigned channels) {
  return (channels==1 || channels==2) && dw && dh &&
      sw<=ONEIOS_AREA_MAX_ROW/channels && sh<=4096u &&
      sw%2==0 && sh%2==0 && sw/2==dw && sh/2==dh &&
      (dw*channels)%ONEIOS_AREA_VECTOR_BYTES==0 &&
      ss>=sw*channels && ds>=dw*channels && ss<=SIZE_MAX/sh && ds<=SIZE_MAX/dh;
}
static inline uint8_t oneios_half_avg(unsigned a,unsigned b) {
  return (uint8_t)((a+b+1u)>>1);
}

#if defined(ONEIOS_AREA_NEON)
static uint8x16_t oneios_half_horizontal(const uint8_t *p,unsigned channels) {
  if (channels==1) {
    uint8x16x2_t pair=vld2q_u8(p);
    return vrhaddq_u8(pair.val[0],pair.val[1]);
  }
  // Separate adjacent UV pairs, not individual U/V bytes. Keep byte
  // loads (including unaligned rows), then deinterleave the register pairs.
  uint16x8x2_t pair=vuzpq_u16(vreinterpretq_u16_u8(vld1q_u8(p)),
                              vreinterpretq_u16_u8(vld1q_u8(p+16)));
  return vrhaddq_u8(vreinterpretq_u8_u16(pair.val[0]),vreinterpretq_u8_u16(pair.val[1]));
}
#elif defined(ONEIOS_AREA_SSSE3)
static __m128i oneios_half_horizontal(const uint8_t *p,unsigned channels) {
  __m128i lo=_mm_loadu_si128((const __m128i *)p),hi=_mm_loadu_si128((const __m128i *)(p+16));
  __m128i a=channels==1
      ? _mm_setr_epi8(0,2,4,6,8,10,12,14,-1,-1,-1,-1,-1,-1,-1,-1)
      : _mm_setr_epi8(0,1,4,5,8,9,12,13,-1,-1,-1,-1,-1,-1,-1,-1);
  __m128i b=_mm_add_epi8(a,_mm_setr_epi8((char)channels,(char)channels,(char)channels,(char)channels,
      (char)channels,(char)channels,(char)channels,(char)channels,0,0,0,0,0,0,0,0));
  return _mm_avg_epu8(_mm_unpacklo_epi64(_mm_shuffle_epi8(lo,a),_mm_shuffle_epi8(hi,a)),
                      _mm_unpacklo_epi64(_mm_shuffle_epi8(lo,b),_mm_shuffle_epi8(hi,b)));
}
#endif
static void oneios_half_rows(const uint8_t *src,size_t ss,uint8_t *dst,size_t ds,
                              unsigned bytes,unsigned dh,unsigned channels,bool vector) {
  for (unsigned y=0;y<dh;++y) {
    const uint8_t *a=src+(size_t)(2u*y)*ss,*b=a+ss;
    uint8_t *row=dst+(size_t)y*ds;
#if defined(ONEIOS_AREA_NEON)
    if (vector) {
      for (unsigned x=0;x<bytes;x+=ONEIOS_AREA_VECTOR_BYTES)
        vst1q_u8(row+x,vrhaddq_u8(oneios_half_horizontal(a+2*x,channels),
                                   oneios_half_horizontal(b+2*x,channels)));
      continue;
    }
#elif defined(ONEIOS_AREA_SSSE3)
    if (vector) {
      for (unsigned x=0;x<bytes;x+=ONEIOS_AREA_VECTOR_BYTES)
        _mm_storeu_si128((__m128i *)(row+x),_mm_avg_epu8(oneios_half_horizontal(a+2*x,channels),
                                                       oneios_half_horizontal(b+2*x,channels)));
      continue;
    }
#else
    (void)vector;
#endif
    for (unsigned x=0;x<bytes;++x) {
      unsigned i=(x/channels)*2u*channels+x%channels;
      row[x]=oneios_half_avg(oneios_half_avg(a[i],a[i+channels]),oneios_half_avg(b[i],b[i+channels]));
    }
  }
}

#ifdef ONEIOS_GUEST_DELIVERY_COREVIDEO
struct OneIOSHalfPair {
  struct OneIOSPrivateBlit io;
  bool vector;
};

static void oneios_half_worker(void *context,size_t i) {
  const struct OneIOSHalfPair *p=context;
  const struct OneIOSPrivateBlit *b=&p->io;
  size_t begin,end;
  unsigned lane=oneios_private_strip(b->height,i,&begin,&end);
  uint8_t *dst=b->dst[lane]+begin*b->ds[lane];
  oneios_half_rows(b->src[lane]+2u*begin*b->ss[lane],b->ss[lane],dst,b->ds[lane],
                   (unsigned)b->width,(unsigned)(end-begin),lane+1u,p->vector);
  if (b->limited) oneios_private_rows(dst,b->ds[lane],dst,b->ds[lane],b->width,end-begin,lane!=0,true);
}
static inline bool oneios_guest_half_pair(const uint8_t *src,unsigned width,unsigned height,
                                           size_t sourceYStride,size_t sourceUVStride,
                                           uint8_t *y,uint8_t *uv,unsigned dstW,unsigned dstH,
                                           size_t yStride,size_t uvStride,bool vector,bool limited) {
  if ((width|height|dstW|dstH)&1u || !src || !y || !uv ||
      !oneios_half_geometry(width,height,dstW,dstH,sourceYStride,yStride,1) ||
      !oneios_half_geometry(width/2,height/2,dstW/2,dstH/2,sourceUVStride,uvStride,2) ||
      sourceYStride*height>SIZE_MAX-sourceUVStride*(height/2)) return false;
  struct OneIOSHalfPair p={{{src,src+sourceYStride*height},{y,uv},{sourceYStride,sourceUVStride},
      {yStride,uvStride},dstW,dstH,limited},vector};
  dispatch_apply_f(6,dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT,0),&p,oneios_half_worker);
  return true;
}

// One synchronous GCD submission processes both planes. Two luma strips per
// chroma strip balance the work because the active row byte counts are equal
// and luma has twice as many rows. Keep workers bounded and reuse the system
// pool; the caller keeps its arena lease and CVPixelBuffer locked until return.
// Six tasks (4 luma, 2 chroma) are bounded independently of reported CPU count;
// GCD controls how many reusable workers run at once.
struct OneIOSAreaPair {
  struct OneIOSAreaPlane plane[2];
  bool vector,limited;
};

static void oneios_area_pair_worker(void *context,size_t index) {
  const struct OneIOSAreaPair *pair=context;
  size_t begin,end;
  unsigned lane=oneios_private_strip(pair->plane[0].dstH,index,&begin,&end);
  const struct OneIOSAreaPlane *p=&pair->plane[lane];
  oneios_area_rows(p,begin,end,pair->vector);
  if (pair->limited) {
    uint8_t *dst=p->dst+begin*p->dstStride;
    oneios_private_rows(dst,p->dstStride,dst,p->dstStride,p->bytes,end-begin,lane!=0,true);
  }
}

static bool oneios_guest_scale_pair(const uint8_t *src,unsigned width,unsigned height,
                                    size_t sourceYStride,size_t sourceUVStride,
                                    uint8_t *y,uint8_t *uv,unsigned dstW,unsigned dstH,
                                    size_t yStride,size_t uvStride,bool vector,bool limited) {
  if ((width|height|dstW|dstH)&1u ||
      !oneios_area_geometry(width,height,dstW,dstH,sourceYStride,yStride,1) ||
      !oneios_area_geometry(width/2,height/2,dstW/2,dstH/2,sourceUVStride,uvStride,2) ||
      sourceYStride*height>SIZE_MAX-sourceUVStride*(height/2) ||
      !src || !y || !uv) return false;
  struct OneIOSAreaPair pair;
  if (!oneios_area_prepare(&pair.plane[0],src,width,height,sourceYStride,
                            y,dstW,dstH,yStride,1) ||
      !oneios_area_prepare(&pair.plane[1],src+sourceYStride*height,width/2,height/2,sourceUVStride,
                            uv,dstW/2,dstH/2,uvStride,2)) return false;
  pair.vector=vector;pair.limited=limited;
  dispatch_apply_f(6,dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT,0),&pair,oneios_area_pair_worker);
  return true;
}

// The caller passes true only for the negotiated PRIVATE UHD60 secondary
// realtime output. Validate actual pool geometry rather than forcing dimensions
// or substituting a different native format. Keep the ordinary Lanczos path for
// nonmatching pools or failed locks. The native primary is never resized here.
static bool oneios_guest_fill_private_scaled_preview(CVPixelBufferRef pixel,const uint8_t *src,
                                                       unsigned width,unsigned height,bool scope,
                                                       bool halfAllowed,bool *halfFilled) {
  if (halfFilled) *halfFilled=false;
#if defined(ONEIOS_AREA_NEON) || defined(ONEIOS_AREA_SSSE3)
  // Each output pool owns its range. The filter works on full-range
  // samples; a 420v destination gets one conversion after resampling.
  if (!scope || !src || width!=3840 || height!=2160 || !oneios_processed_nv12_output(pixel))
    return false;
  size_t w=CVPixelBufferGetWidthOfPlane(pixel,0),h=CVPixelBufferGetHeightOfPlane(pixel,0);
  size_t yStride=CVPixelBufferGetBytesPerRowOfPlane(pixel,0),uvStride=CVPixelBufferGetBytesPerRowOfPlane(pixel,1);
  const bool half=halfAllowed && w==1920 && h==1080;
  if (w>UINT_MAX || h>UINT_MAX) return false;
  if (half) {
    if (!oneios_half_geometry(width,height,(unsigned)w,(unsigned)h,width,yStride,1) ||
        !oneios_half_geometry(width/2,height/2,(unsigned)w/2,(unsigned)h/2,width,uvStride,2)) return false;
  } else if (!oneios_area_geometry(width,height,(unsigned)w,(unsigned)h,width,yStride,1) ||
             !oneios_area_geometry(width/2,height/2,(unsigned)w/2,(unsigned)h/2,width,uvStride,2)) return false;
  if (CVPixelBufferLockBaseAddress(pixel,0)) return false;
  uint8_t *y=CVPixelBufferGetBaseAddressOfPlane(pixel,0),*uv=CVPixelBufferGetBaseAddressOfPlane(pixel,1);
  bool limited=CVPixelBufferGetPixelFormatType(pixel)==kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;
  bool filled=half
      ? oneios_guest_half_pair(src,width,height,width,width,y,uv,(unsigned)w,(unsigned)h,yStride,uvStride,true,limited)
      : oneios_guest_scale_pair(src,width,height,width,width,y,uv,(unsigned)w,(unsigned)h,yStride,uvStride,true,limited);
  CVPixelBufferUnlockBaseAddress(pixel,0);
  if (halfFilled) *halfFilled=half && filled;
  return filled;
#else
  (void)pixel; (void)src; (void)width; (void)height; (void)scope; (void)halfAllowed;
  return false;
#endif
}
#endif
