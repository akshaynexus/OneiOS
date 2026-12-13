/* SPDX-License-Identifier: MIT */
/* The software M2M scaler (oneios_camera_m2m.c): copies, reductions, turns, flips, format conversions, black fills. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "OneiOSCamera.h"

static int failures, checks;
#define CHECK(cond) do { checks++; if (!(cond)) { failures++; printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond); } } while (0)
#define FOURCC(a, b, c, d) (((uint32_t)(a) << 24) | ((uint32_t)(b) << 16) | ((uint32_t)(c) << 8) | (uint32_t)(d))

static struct oneios_m2m_image
image(uint32_t format, size_t w, size_t h, uint8_t *mem0, uint8_t *mem1, size_t bpe0, size_t bpe1)
{
	struct oneios_m2m_image img = { oneios_m2m_layout(format), w, h, { mem0, mem1 }, { w * bpe0 + 16, w * bpe1 + 16 } };

	return img;
}

static void
copy_and_reduce(void)
{
	/* a 4x4 L008 ramp copied 1:1 is unchanged; reduced to 2x2 it is the average of each 2x2 block */
	uint8_t src[4 * 20], dst[4 * 20], half[2 * 18];
	struct oneios_m2m_image s = image(FOURCC('L', '0', '0', '8'), 4, 4, src, NULL, 1, 0);
	struct oneios_m2m_image d = image(FOURCC('L', '0', '0', '8'), 4, 4, dst, NULL, 1, 0);
	struct oneios_m2m_image h = image(FOURCC('L', '0', '0', '8'), 2, 2, half, NULL, 1, 0);

	memset(src, 0, sizeof(src));
	for (int y = 0; y < 4; y++) {
		for (int x = 0; x < 4; x++) {
			src[y * 20 + x] = (uint8_t)(16 * (y * 4 + x));
		}
	}
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, &d, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, 0) == 0);
	for (int y = 0; y < 4; y++) {
		CHECK(memcmp(src + y * 20, dst + y * 20, 4) == 0);
	}
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, &h, (struct oneios_m2m_rect){ 0, 0, 2, 2 }, 0) == 0);
	/* block (0,0): 0, 16, 64, 80 -> 40; block (1,1): 160, 176, 224, 240 -> 200 */
	CHECK(half[0] == 40);
	CHECK(half[18 + 1] == 200);
}

static void
turn_and_flip(void)
{
	/* 3x2 (w x h) L008: a b c / d e f. A quarter turn clockwise gives 2x3: d a / e b / f c. */
	uint8_t src[2 * 19], dst[3 * 18], mir[2 * 19];
	struct oneios_m2m_image s = image(FOURCC('L', '0', '0', '8'), 3, 2, src, NULL, 1, 0);
	struct oneios_m2m_image d = image(FOURCC('L', '0', '0', '8'), 2, 3, dst, NULL, 1, 0);
	struct oneios_m2m_image m = image(FOURCC('L', '0', '0', '8'), 3, 2, mir, NULL, 1, 0);
	const uint8_t a = 10, b = 20, c = 30, dd = 40, e = 50, f = 60;

	src[0] = a, src[1] = b, src[2] = c, src[19] = dd, src[20] = e, src[21] = f;
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 3, 2 }, &d, (struct oneios_m2m_rect){ 0, 0, 2, 3 }, 4) == 0);
	CHECK(dst[0] == dd && dst[1] == a);
	CHECK(dst[18] == e && dst[19] == b);
	CHECK(dst[36] == f && dst[37] == c);
	/* bit 1: a horizontal mirror; bit 0: a vertical one */
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 3, 2 }, &m, (struct oneios_m2m_rect){ 0, 0, 3, 2 }, 2) == 0);
	CHECK(mir[0] == c && mir[2] == a && mir[19] == f);
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 3, 2 }, &m, (struct oneios_m2m_rect){ 0, 0, 3, 2 }, 1) == 0);
	CHECK(mir[0] == dd && mir[19] == a);
	/* a 180-degree turn (3) */
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 3, 2 }, &m, (struct oneios_m2m_rect){ 0, 0, 3, 2 }, 3) == 0);
	CHECK(mir[0] == f && mir[21] == a);
}

static void
yuv_formats(void)
{
	/* 420f grey (Y 255, CbCr 128) into 420v: Y 235, CbCr 128; into x420: Y 940 << 6 */
	uint8_t y[4 * 20], cbcr[2 * 20], vy[4 * 20], vc[2 * 20];
	uint16_t ty[4 * 12], tc[2 * 12];
	struct oneios_m2m_image s = image(FOURCC('4', '2', '0', 'f'), 4, 4, y, cbcr, 1, 1);
	struct oneios_m2m_image v = image(FOURCC('4', '2', '0', 'v'), 4, 4, vy, vc, 1, 1);
	struct oneios_m2m_image t = image(FOURCC('x', '4', '2', '0'), 4, 4, (uint8_t *)ty, (uint8_t *)tc, 2, 2);
	uint16_t w;

	memset(y, 255, sizeof(y));
	memset(cbcr, 128, sizeof(cbcr));
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, &v, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, 0) == 0);
	CHECK(vy[0] == 235 && vy[20 * 3 + 3] == 235);
	CHECK(vc[0] == 128 && vc[3] == 128);
	CHECK(oneios_m2m_transform(&s, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, &t, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, 0) == 0);
	memcpy(&w, (uint8_t *)ty, 2);
	CHECK(w >> 6 == 940 && (w & 0x3f) == 0);
	/* black fill: 420v's black is Y 16, CbCr 128 */
	CHECK(oneios_m2m_fill_black(&v, (struct oneios_m2m_rect){ 0, 0, 2, 2 }) == 0);
	CHECK(vy[0] == 16 && vy[21] == 16 && vy[2] == 235);
	CHECK(vc[0] == 128);
}

static void
refusals(void)
{
	uint8_t a[64], b[64];
	struct oneios_m2m_image l8 = image(FOURCC('L', '0', '0', '8'), 4, 4, a, NULL, 1, 0);
	struct oneios_m2m_image bgra = image(FOURCC('B', 'G', 'R', 'A'), 2, 2, b, NULL, 4, 0);

	CHECK(oneios_m2m_layout(FOURCC('&', '8', 'v', '0')) == NULL);
	CHECK(oneios_m2m_transform(&l8, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, &bgra, (struct oneios_m2m_rect){ 0, 0, 2, 2 }, 0) == -1);
	CHECK(oneios_m2m_transform(&l8, (struct oneios_m2m_rect){ 0, 0, 5, 4 }, &l8, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, 0) == -1);
	CHECK(oneios_m2m_transform(&l8, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, &l8, (struct oneios_m2m_rect){ 0, 0, 4, 4 }, 8) == -1);
	CHECK(oneios_m2m_fill_black(&bgra, (struct oneios_m2m_rect){ 0, 0, 2, 2 }) == 0);
	CHECK(b[0] == 0 && b[3] == 255);
}

int
main(void)
{
	copy_and_reduce();
	turn_and_flip();
	yuv_formats();
	refusals();
	printf("m2m: %d checks, %d failed\n", checks, failures);
	return failures != 0;
}
