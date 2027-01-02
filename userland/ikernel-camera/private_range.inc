// SPDX-License-Identifier: GPL-3.0-or-later
// PRIVATE GPU output is full-range BT.601. Fig chooses 420v/420f per
// output pool. Convert exactly once at the destination; never change shared
// bytes (another output may request 420f), row padding or ancillary metadata.
#ifdef ONEIOS_GUEST_DELIVERY_COREVIDEO
static inline void oneios_private_rows(uint8_t *dst,size_t ds,const uint8_t *src,size_t ss,
                                       size_t width,size_t rows,bool chroma,bool limited) {
  if (!limited && ds==width && ss==width) {
    if (dst!=src) memcpy(dst,src,width*rows);
    return;
  }
  for(size_t r=0;r<rows;++r,src+=ss,dst+=ds) {
    if (!limited) { if (dst!=src) memcpy(dst,src,width); continue; }
    // Rounded Y=16+219*x/255, C=128+224*(x-128)/255. The offset
    // formulation keeps all intermediates nonnegative and preserves neutral.
    const unsigned scale=chroma?224u:219u, offset=chroma?(128u*31u):16u*255u;
    for (size_t x=0;x<width;++x) dst[x]=(uint8_t)((src[x]*scale+offset+127u)/255u);
  }
}

struct OneIOSPrivateBlit {
  const uint8_t *src[2]; uint8_t *dst[2]; size_t ss[2],ds[2],width,height;
  bool limited;
};

// Four disjoint luma strips and two chroma strips; dispatch_apply_f joins
// before the CVPixelBuffer unlock or shared-slot release.
static unsigned oneios_private_strip(size_t height,size_t i,size_t *begin,size_t *end) {
  unsigned lane=i>=4u,parts=lane?2u:4u;
  size_t rows=height/(1u+lane),strip=lane?i-4u:i;
  *begin=rows*strip/parts; *end=rows*(strip+1u)/parts;
  return lane;
}
static void oneios_private_blit_strip(void *context,size_t i) {
  const struct OneIOSPrivateBlit *b=context;
  size_t begin,end;
  unsigned lane=oneios_private_strip(b->height,i,&begin,&end);
  oneios_private_rows(b->dst[lane]+begin*b->ds[lane],b->ds[lane],b->src[lane]+begin*b->ss[lane],b->ss[lane],
                       b->width,end-begin,lane!=0,b->limited);
}
static inline void oneios_private_blit(struct OneIOSPrivateBlit *b) {
  dispatch_apply_f(6,dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT,0),b,oneios_private_blit_strip);
}
// The pinned legacy NV12 filler only crops/scales; it does not alter range.
// Fast paths below do the conversion during their fill. This is only for a
// successfully filled fallback NV12 from the positively acknowledged PRIVATE route.
static inline bool oneios_private_fallback_range(CVPixelBufferRef p) {
  if (CVPixelBufferGetPixelFormatType(p)!=kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange) return true;
  if (!oneios_processed_nv12_output(p) || CVPixelBufferLockBaseAddress(p,0)) return false;
  uint8_t *y=CVPixelBufferGetBaseAddressOfPlane(p,0),*uv=CVPixelBufferGetBaseAddressOfPlane(p,1);
  size_t ys=CVPixelBufferGetBytesPerRowOfPlane(p,0),us=CVPixelBufferGetBytesPerRowOfPlane(p,1);
  if (y && uv) {
    struct OneIOSPrivateBlit b={{y,uv},{y,uv},{ys,us},{ys,us},
      CVPixelBufferGetWidthOfPlane(p,0),CVPixelBufferGetHeightOfPlane(p,0),true};
    oneios_private_blit(&b);
  }
  CVPixelBufferUnlockBaseAddress(p,0);
  return y && uv;
}
#endif
