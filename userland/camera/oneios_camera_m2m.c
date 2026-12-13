/*
 * SPDX-License-Identifier: MIT
 *
 * The M2M scaler in software (OneiOSCamera.h, "oneios_m2m"). CMImaging's FigM2MController drives Apple's M2M scaler
 * (IOSurfaceAcceleratorCreate / IOSurfaceAcceleratorTransformSurface); the phone has none, so every controller came
 * back nil and the photo path stopped: PyramidStage (NRFV4) makes one unconditionally and asserts "_m2mController"
 * (PyramidStageV4.m:868, err -73339), LearnedHRNR and NRF fail after it, and BWPhotonicEngineNode's resource
 * coordinator gives up (S25 Ultra, 2026-12-09, cam6). These are the transforms the hooks (oneios_camera_m2m_objc.c)
 * run in a controller made without an accelerator: a source rectangle into a destination rectangle of another pixel
 * buffer, scaled (bilinear up to a 1.5x reduction, a box average beyond), mirrored and turned by IOSurfaceAccelerator's
 * symmetric-transform code (bit 0 a vertical flip, bit 1 a horizontal flip, bit 2 a quarter turn clockwise; read in
 * -[FigM2MController transform:srcRect:dst:dstRect:rotate:flipX:flipY:sync_m2m:]), between formats of one layout (the
 * same planes and components, any component type and YUV range), and the black fill of a rectangle. Plain C: the host
 * tests (tests/test_m2m.c) run it.
 */
#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include "OneiOSCamera.h"

#define FOURCC(a, b, c, d) (((uint32_t)(a) << 24) | ((uint32_t)(b) << 16) | ((uint32_t)(c) << 8) | (uint32_t)(d))
#define BOX_SAMPLES_MAX 8

static const struct oneios_m2m_layout layouts[] = {
	/* format, planes, yuv, full range, { comps, type, xsub, ysub } per plane */
	{ FOURCC('4', '2', '0', 'f'), 2, true, true, { { 1, ONEIOS_M2M_U8, 1, 1 }, { 2, ONEIOS_M2M_U8, 2, 2 } } },
	{ FOURCC('4', '2', '0', 'v'), 2, true, false, { { 1, ONEIOS_M2M_U8, 1, 1 }, { 2, ONEIOS_M2M_U8, 2, 2 } } },
	{ FOURCC('4', '2', '2', 'f'), 2, true, true, { { 1, ONEIOS_M2M_U8, 1, 1 }, { 2, ONEIOS_M2M_U8, 2, 1 } } },
	{ FOURCC('4', '2', '2', 'v'), 2, true, false, { { 1, ONEIOS_M2M_U8, 1, 1 }, { 2, ONEIOS_M2M_U8, 2, 1 } } },
	{ FOURCC('x', 'f', '2', '0'), 2, true, true, { { 1, ONEIOS_M2M_U10, 1, 1 }, { 2, ONEIOS_M2M_U10, 2, 2 } } },
	{ FOURCC('x', '4', '2', '0'), 2, true, false, { { 1, ONEIOS_M2M_U10, 1, 1 }, { 2, ONEIOS_M2M_U10, 2, 2 } } },
	{ FOURCC('x', 'f', '2', '2'), 2, true, true, { { 1, ONEIOS_M2M_U10, 1, 1 }, { 2, ONEIOS_M2M_U10, 2, 1 } } },
	{ FOURCC('x', '4', '2', '2'), 2, true, false, { { 1, ONEIOS_M2M_U10, 1, 1 }, { 2, ONEIOS_M2M_U10, 2, 1 } } },
	{ FOURCC('B', 'G', 'R', 'A'), 1, false, true, { { 4, ONEIOS_M2M_U8, 1, 1 } } },
	{ FOURCC('R', 'G', 'B', 'A'), 1, false, true, { { 4, ONEIOS_M2M_U8, 1, 1 } } },
	{ FOURCC('R', 'G', 'h', 'A'), 1, false, true, { { 4, ONEIOS_M2M_F16, 1, 1 } } },
	{ FOURCC('R', 'G', 'f', 'A'), 1, false, true, { { 4, ONEIOS_M2M_F32, 1, 1 } } },
	{ FOURCC('L', '0', '0', '8'), 1, false, true, { { 1, ONEIOS_M2M_U8, 1, 1 } } },
	{ FOURCC('L', '0', '1', '6'), 1, false, true, { { 1, ONEIOS_M2M_U16, 1, 1 } } },
	{ FOURCC('L', '0', '0', 'h'), 1, false, true, { { 1, ONEIOS_M2M_F16, 1, 1 } } },
	{ FOURCC('L', '0', '0', 'f'), 1, false, true, { { 1, ONEIOS_M2M_F32, 1, 1 } } },
	{ FOURCC('2', 'C', '0', '8'), 1, false, true, { { 2, ONEIOS_M2M_U8, 1, 1 } } },
	{ FOURCC('2', 'C', '1', '6'), 1, false, true, { { 2, ONEIOS_M2M_U16, 1, 1 } } },
	{ FOURCC('2', 'C', '0', 'h'), 1, false, true, { { 2, ONEIOS_M2M_F16, 1, 1 } } },
	{ FOURCC('2', 'C', '0', 'f'), 1, false, true, { { 2, ONEIOS_M2M_F32, 1, 1 } } },
};

const struct oneios_m2m_layout *
oneios_m2m_layout(uint32_t format)
{
	for (size_t i = 0; i < sizeof(layouts) / sizeof(layouts[0]); i++) {
		if (layouts[i].format == format) {
			return &layouts[i];
		}
	}
	return NULL;
}

static size_t
type_bytes(uint8_t type)
{
	return type == ONEIOS_M2M_U8 ? 1 : type == ONEIOS_M2M_F32 ? 4 : 2; /* U16, U10, F16 */
}

static float
half_to_float(uint16_t h)
{
	uint32_t sign = (uint32_t)(h >> 15) << 31, exp = (h >> 10) & 0x1f, mant = h & 0x3ff, bits;
	float f;

	if (exp == 0) {
		f = ldexpf((float)mant, -24);
		return sign ? -f : f;
	}
	bits = exp == 31 ? (sign | 0x7f800000u | (mant << 13)) : (sign | ((exp + 112) << 23) | (mant << 13));
	memcpy(&f, &bits, sizeof(f));
	return f;
}

static uint16_t
float_to_half(float f)
{
	uint32_t bits, sign, mant;
	int exp;

	memcpy(&bits, &f, sizeof(bits));
	sign = (bits >> 16) & 0x8000;
	exp = (int)((bits >> 23) & 0xff) - 127 + 15;
	mant = bits & 0x7fffff;
	if (((bits >> 23) & 0xff) == 0xff) {
		return (uint16_t)(sign | 0x7c00 | (mant ? 0x200 : 0));
	}
	if (exp >= 31) {
		return (uint16_t)(sign | 0x7c00);
	}
	if (exp <= 0) {
		if (exp < -10) {
			return (uint16_t)sign;
		}
		mant |= 0x800000;
		return (uint16_t)(sign | ((mant >> (14 - exp)) + ((mant >> (13 - exp)) & 1)));
	}
	return (uint16_t)(sign | ((uint32_t)exp << 10) | ((mant >> 13) + ((mant >> 12) & 1)));
}

/* One component as a float: integers normalized to [0, 1] (a 10-bit value in a 16-bit word's top bits too). */
static float
load(const uint8_t *p, uint8_t type)
{
	uint16_t h;
	float f;

	switch (type) {
	case ONEIOS_M2M_U8:
		return *p / 255.0f;
	case ONEIOS_M2M_U16:
		memcpy(&h, p, 2);
		return h / 65535.0f;
	case ONEIOS_M2M_U10:
		/* on the 8-bit scale times 4, as CoreVideo widens 8-bit codes (video white 235 is 940) */
		memcpy(&h, p, 2);
		return (h >> 6) / 1020.0f;
	case ONEIOS_M2M_F16:
		memcpy(&h, p, 2);
		return half_to_float(h);
	default:
		memcpy(&f, p, 4);
		return f;
	}
}

static void
store(uint8_t *p, uint8_t type, float v)
{
	uint16_t h;

	switch (type) {
	case ONEIOS_M2M_U8:
		*p = (uint8_t)(v <= 0 ? 0 : v >= 1 ? 255 : (int)(v * 255.0f + 0.5f));
		break;
	case ONEIOS_M2M_U16:
		h = (uint16_t)(v <= 0 ? 0 : v >= 1 ? 65535 : (int)(v * 65535.0f + 0.5f));
		memcpy(p, &h, 2);
		break;
	case ONEIOS_M2M_U10:
		h = (uint16_t)((v <= 0 ? 0 : v * 1020.0f >= 1023.0f ? 1023 : (int)(v * 1020.0f + 0.5f)) << 6);
		memcpy(p, &h, 2);
		break;
	case ONEIOS_M2M_F16:
		h = float_to_half(v);
		memcpy(p, &h, 2);
		break;
	default:
		memcpy(p, &v, 4);
		break;
	}
}

/* Full range from either YUV range: luma 16-235 and chroma 16-240 of 255 stretched to 0-255. */
static float
to_full(float v, bool luma)
{
	return luma ? (v * 255.0f - 16.0f) / 219.0f : (v * 255.0f - 128.0f) / 224.0f + 0.5f;
}

static float
from_full(float v, bool luma)
{
	return luma ? (v * 219.0f + 16.0f) / 255.0f : ((v - 0.5f) * 224.0f + 128.0f) / 255.0f;
}

struct plane_view {
	const uint8_t *base;
	size_t stride, width, height, bytes, comps;
	uint8_t type;
};

static float
sample(const struct plane_view *v, long x, long y, size_t c, long x0, long y0, long x1, long y1)
{
	x = x < x0 ? x0 : x > x1 ? x1 : x;
	y = y < y0 ? y0 : y > y1 ? y1 : y;
	return load(v->base + (size_t)y * v->stride + ((size_t)x * v->comps + c) * v->bytes, v->type);
}

static bool
rect_ok(const struct oneios_m2m_image *img, struct oneios_m2m_rect r)
{
	return r.w > 0 && r.h > 0 && r.x >= 0 && r.y >= 0 && r.x + r.w <= (double)img->width + 0.5 &&
	    r.y + r.h <= (double)img->height + 0.5;
}

int
oneios_m2m_transform(const struct oneios_m2m_image *src, struct oneios_m2m_rect sr, const struct oneios_m2m_image *dst,
    struct oneios_m2m_rect dr, unsigned code)
{
	const struct oneios_m2m_layout *sl = src->layout, *dl = dst->layout;
	bool turn = (code & 4) != 0;

	if (sl == NULL || dl == NULL || sl->planes != dl->planes || sl->yuv != dl->yuv || !rect_ok(src, sr) ||
	    !rect_ok(dst, dr) || code > 7) {
		return -1;
	}
	for (unsigned p = 0; p < sl->planes; p++) {
		if (sl->plane[p].comps != dl->plane[p].comps || sl->plane[p].xsub != dl->plane[p].xsub ||
		    sl->plane[p].ysub != dl->plane[p].ysub) {
			return -1;
		}
	}
	for (unsigned p = 0; p < sl->planes; p++) {
		const unsigned xs = sl->plane[p].xsub, ys = sl->plane[p].ysub;
		const struct plane_view in = { src->base[p], src->stride[p], (src->width + xs - 1) / xs,
			(src->height + ys - 1) / ys, type_bytes(sl->plane[p].type), sl->plane[p].comps, sl->plane[p].type };
		const size_t comps = dl->plane[p].comps, ob = type_bytes(dl->plane[p].type);
		/* this plane's rectangles */
		const double sx = sr.x / xs, sy = sr.y / ys, sw = sr.w / xs, sh = sr.h / ys;
		const long dx0 = (long)floor(dr.x / xs), dy0 = (long)floor(dr.y / ys);
		const long dx1 = (long)ceil((dr.x + dr.w) / xs), dy1 = (long)ceil((dr.y + dr.h) / ys);
		const long dw = dx1 - dx0, dh = dy1 - dy0;
		const long cx0 = (long)floor(sx), cy0 = (long)floor(sy);
		long cx1 = (long)ceil(sx + sw) - 1, cy1 = (long)ceil(sy + sh) - 1;
		/* one destination pixel's footprint in the source */
		const double fw = turn ? sw / (double)dh : sw / (double)dw, fh = turn ? sh / (double)dw : sh / (double)dh;
		const int nx = fw > 1.5 ? (int)fmin(ceil(fw), BOX_SAMPLES_MAX) : 1;
		const int ny = fh > 1.5 ? (int)fmin(ceil(fh), BOX_SAMPLES_MAX) : 1;

		if (dw <= 0 || dh <= 0) {
			continue;
		}
		cx1 = cx1 >= (long)in.width ? (long)in.width - 1 : cx1;
		cy1 = cy1 >= (long)in.height ? (long)in.height - 1 : cy1;
		for (long j = 0; j < dh; j++) {
			uint8_t *row = dst->base[p] + (size_t)(dy0 + j) * dst->stride[p];

			for (long i = 0; i < dw; i++) {
				double s = (i + 0.5) / (double)dw, t = (j + 0.5) / (double)dh, u;

				if (code & 2) {
					s = 1.0 - s;
				}
				if (code & 1) {
					t = 1.0 - t;
				}
				if (turn) {
					u = s;
					s = t;
					t = 1.0 - u;
				}
				/* the footprint's centre, in source pixels of this plane */
				const double x = sx + s * sw - 0.5, y = sy + t * sh - 0.5;

				for (size_t c = 0; c < comps; c++) {
					float v = 0;

					if (nx == 1 && ny == 1) {
						const long xi = (long)floor(x), yi = (long)floor(y);
						const float ax = (float)(x - xi), ay = (float)(y - yi);
						const float a = sample(&in, xi, yi, c, cx0, cy0, cx1, cy1);
						const float b = sample(&in, xi + 1, yi, c, cx0, cy0, cx1, cy1);
						const float d = sample(&in, xi, yi + 1, c, cx0, cy0, cx1, cy1);
						const float e = sample(&in, xi + 1, yi + 1, c, cx0, cy0, cx1, cy1);

						v = (a * (1 - ax) + b * ax) * (1 - ay) + (d * (1 - ax) + e * ax) * ay;
					} else {
						const double bw = turn ? fh : fw, bh = turn ? fw : fh;

						for (int q = 0; q < ny; q++) {
							for (int r = 0; r < nx; r++) {
								const double ox = ((r + 0.5) / nx - 0.5) * bw;
								const double oy = ((q + 0.5) / ny - 0.5) * bh;

								v += sample(&in, (long)floor(x + 0.5 + ox), (long)floor(y + 0.5 + oy), c,
								    cx0, cy0, cx1, cy1);
							}
						}
						v /= (float)(nx * ny);
					}
					if (sl->yuv && sl->full_range != dl->full_range) {
						const bool luma = p == 0;

						v = sl->full_range ? from_full(v, luma) : to_full(v, luma);
					}
					store(row + ((size_t)(dx0 + i) * comps + c) * ob, dl->plane[p].type, v);
				}
			}
		}
	}
	return 0;
}

int
oneios_m2m_fill_black(const struct oneios_m2m_image *dst, struct oneios_m2m_rect dr)
{
	const struct oneios_m2m_layout *dl = dst->layout;

	if (dl == NULL || !rect_ok(dst, dr)) {
		return -1;
	}
	for (unsigned p = 0; p < dl->planes; p++) {
		const unsigned xs = dl->plane[p].xsub, ys = dl->plane[p].ysub;
		const size_t comps = dl->plane[p].comps, ob = type_bytes(dl->plane[p].type);
		const long dx0 = (long)floor(dr.x / xs), dy0 = (long)floor(dr.y / ys);
		const long dx1 = (long)ceil((dr.x + dr.w) / xs), dy1 = (long)ceil((dr.y + dr.h) / ys);

		for (long y = dy0; y < dy1; y++) {
			uint8_t *row = dst->base[p] + (size_t)y * dst->stride[p];

			for (long x = dx0; x < dx1; x++) {
				for (size_t c = 0; c < comps; c++) {
					float v = 0;

					if (dl->yuv) {
						v = p == 0 ? (dl->full_range ? 0.0f : 16.0f / 255.0f) : 128.0f / 255.0f;
					} else if (comps == 4 && c == 3) {
						v = 1.0f;
					}
					store(row + ((size_t)x * comps + c) * ob, dl->plane[p].type, v);
				}
			}
		}
	}
	return 0;
}
