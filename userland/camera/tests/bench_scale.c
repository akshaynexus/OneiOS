/*
 * SPDX-License-Identifier: MIT
 *
 * Standalone host benchmark for userland/camera/oneios_camera_scale.c.
 *
 * Build:
 *   cc -std=c11 -O2 -Wall -Wextra -Werror -D_DEFAULT_SOURCE \
 *      -Iuserland/camera -Idrivers/camera \
 *      userland/camera/tests/bench_scale.c userland/camera/oneios_camera_scale.c \
 *      -pthread -o /tmp/bench_scale
 * Run:
 *   /tmp/bench_scale
 */
#include "OneiOSCamera.h"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <pthread.h>
#include <time.h>

/* A pthread apply for the bands (the plug-in uses dispatch_apply_f): one thread a band but the first, run here. */
struct band_arg {
	void *context;
	void (*work)(void *, size_t);
	size_t index;
};

static void *
band_thread(void *p)
{
	struct band_arg *a = p;

	a->work(a->context, a->index);
	return NULL;
}

static void
thread_apply(size_t count, void *context, void (*work)(void *, size_t))
{
	pthread_t t[16];
	struct band_arg a[16];

	for (size_t i = 1; i < count && i < 16; i++) {
		a[i] = (struct band_arg){ context, work, i };
		if (pthread_create(&t[i], NULL, band_thread, &a[i]) != 0) {
			work(context, i);
			t[i] = 0;
		}
	}
	work(context, 0);
	for (size_t i = 1; i < count && i < 16; i++) {
		if (t[i] != 0) {
			pthread_join(t[i], NULL);
		}
	}
}

enum {
	SRC_W = 1920,
	SRC_H = 1080,
	DST_W = 1280,
	DST_H = 720,
	FRAMES = 100,
};

static volatile uint64_t g_sink;

static double
now_ms(void)
{
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1e6;
}

static void *
xmalloc(size_t n)
{
	void *p = malloc(n);
	if (!p) {
		fprintf(stderr, "bench_scale: out of memory (%zu bytes)\n", n);
		exit(1);
	}
	return p;
}

/* One window of a src_w x src_h NV12 frame into a full-range two-plane buffer, `frames` times: ms a frame. */
static uint64_t
bench_window(const char *name, uint32_t src_w, uint32_t src_h, struct oneios_camera_window win, uint32_t dst_w, uint32_t dst_h,
    int frames)
{
	struct oneios_camera_frame h;
	uint8_t *src = xmalloc((size_t)src_w * src_h * 3 / 2);
	size_t ys = ((size_t)dst_w + 63) & ~(size_t)63;
	uint8_t *y = xmalloc(ys * dst_h), *c = xmalloc(ys * (dst_h / 2));
	uint64_t acc = 0;
	double t0, ms;

	for (size_t i = 0; i < (size_t)src_w * src_h * 3 / 2; i++) {
		src[i] = (uint8_t)((i * 37u + 13u) & 0xffu);
	}
	memset(&h, 0, sizeof h);
	h.width = src_w;
	h.height = src_h;
	h.stride = src_w;
	h.format = ONEIOS_CAMERA_NV12;
	if (oneios_camera_scale_nv12_window(&h, src, y, ys, c, ys, dst_w, dst_h, false, &win) != 0) {
		fprintf(stderr, "%s failed\n", name);
		exit(1);
	}
	t0 = now_ms();
	for (int f = 0; f < frames; f++) {
		if (oneios_camera_scale_nv12_window(&h, src, y, ys, c, ys, dst_w, dst_h, false, &win) != 0) {
			exit(1);
		}
		acc += y[f] + c[f];
	}
	ms = (now_ms() - t0) / frames;
	printf("BENCH %s: %.2f ms a frame (%.1f fps)\n", name, ms, 1000.0 / ms);
	free(src);
	free(y);
	free(c);
	return acc;
}

int
main(void)
{
	const size_t src_bytes = (size_t)SRC_W * SRC_H * 3 / 2;
	uint8_t *src = xmalloc(src_bytes);
	for (size_t i = 0; i < (size_t)SRC_W * SRC_H; i++) {
		src[i] = (uint8_t)((i * 37u + 13u) & 0xffu);
	}
	for (size_t i = (size_t)SRC_W * SRC_H; i < src_bytes; i++) {
		src[i] = (uint8_t)(64u + ((i * 17u) & 0x7fu));
	}

	struct oneios_camera_frame h;
	memset(&h, 0, sizeof h);
	h.width = SRC_W;
	h.height = SRC_H;
	h.stride = SRC_W;
	h.format = ONEIOS_CAMERA_NV12;

	uint8_t *nv12_y_720 = xmalloc((size_t)DST_W * DST_H);
	uint8_t *nv12_c_720 = xmalloc((size_t)DST_W * (DST_H / 2));
	uint8_t *nv12_y_1080 = xmalloc((size_t)SRC_W * SRC_H);
	uint8_t *nv12_c_1080 = xmalloc((size_t)SRC_W * (SRC_H / 2));
	uint8_t *p10_y_720 = xmalloc((size_t)DST_W * 2 * DST_H);
	uint8_t *p10_c_720 = xmalloc((size_t)DST_W * 2 * (DST_H / 2));
	uint8_t *bgra_720 = xmalloc((size_t)DST_W * 4 * DST_H);

	uint64_t acc = 0;

	/* (a) oneios_camera_scale_nv12: 1920x1080 -> 1280x720 full->video range */
	if (oneios_camera_scale_nv12(&h, src, nv12_y_720, DST_W, nv12_c_720, DST_W, DST_W, DST_H, true) != 0) {
		fprintf(stderr, "nv12 video failed\n");
		return 1;
	}
	double t0 = now_ms();
	for (int f = 0; f < FRAMES; f++) {
		int rc = oneios_camera_scale_nv12(&h, src, nv12_y_720, DST_W, nv12_c_720, DST_W, DST_W, DST_H, true);
		if (rc != 0) return 1;
		acc += nv12_y_720[f] + nv12_c_720[f];
	}
	double ms = now_ms() - t0;
	printf("BENCH camera_scale_nv12_1080p_to_720p_video: %.2f ms (%.1f fps)\n", ms, (double)FRAMES / (ms / 1000.0));

	/* (b) oneios_camera_scale_nv12: 1:1 1920x1080 full-range copy */
	if (oneios_camera_scale_nv12(&h, src, nv12_y_1080, SRC_W, nv12_c_1080, SRC_W, SRC_W, SRC_H, false) != 0) {
		fprintf(stderr, "nv12 1:1 failed\n");
		return 1;
	}
	t0 = now_ms();
	for (int f = 0; f < FRAMES; f++) {
		int rc = oneios_camera_scale_nv12(&h, src, nv12_y_1080, SRC_W, nv12_c_1080, SRC_W, SRC_W, SRC_H, false);
		if (rc != 0) return 1;
		acc += nv12_y_1080[f] + nv12_c_1080[f];
	}
	ms = now_ms() - t0;
	printf("BENCH camera_scale_nv12_1080p_1to1_full: %.2f ms (%.1f fps)\n", ms, (double)FRAMES / (ms / 1000.0));

	/* (c) oneios_camera_scale_10bit_range: 1920x1080 -> 1280x720 4:2:0 video range */
	if (oneios_camera_scale_10bit_range(&h, src, p10_y_720, (size_t)DST_W * 2, p10_c_720, (size_t)DST_W * 2, DST_W, DST_H, false, true) != 0) {
		fprintf(stderr, "10bit failed\n");
		return 1;
	}
	t0 = now_ms();
	for (int f = 0; f < FRAMES; f++) {
		int rc = oneios_camera_scale_10bit_range(&h, src, p10_y_720, (size_t)DST_W * 2, p10_c_720, (size_t)DST_W * 2, DST_W, DST_H, false, true);
		if (rc != 0) return 1;
		acc += p10_y_720[f] + p10_c_720[f];
	}
	ms = now_ms() - t0;
	printf("BENCH camera_scale_10bit_1080p_to_720p_video: %.2f ms (%.1f fps)\n", ms, (double)FRAMES / (ms / 1000.0));

	/* (d) oneios_camera_scale_bgra: 1920x1080 -> 1280x720 */
	if (oneios_camera_scale_bgra(&h, src, bgra_720, (size_t)DST_W * 4, DST_W, DST_H) != 0) {
		fprintf(stderr, "bgra failed\n");
		return 1;
	}
	t0 = now_ms();
	for (int f = 0; f < FRAMES; f++) {
		int rc = oneios_camera_scale_bgra(&h, src, bgra_720, (size_t)DST_W * 4, DST_W, DST_H);
		if (rc != 0) return 1;
		acc += bgra_720[f * 4];
	}
	ms = now_ms() - t0;
	printf("BENCH camera_scale_bgra_1080p_to_720p: %.2f ms (%.1f fps)\n", ms, (double)FRAMES / (ms / 1000.0));

	/* (e)-(g) the phone's cases (zm35): the preview, the photograph and a preview made from the photograph's frame */
	acc += bench_window("camera_scale_nv12_zm35_preview_1920x1440_to_2304x1650", 1920, 1440,
	    (struct oneios_camera_window){ 0, 32, 1920, 1374 }, 2304, 1650, 100);
	acc += bench_window("camera_scale_nv12_zm35_still_4080x3060_to_4224x3024", 4080, 3060,
	    (struct oneios_camera_window){ 0, 70, 4080, 2920 }, 4224, 3024, 20);
	acc += bench_window("camera_scale_nv12_zm35_preview_from_4080x3060_to_2304x1650", 4080, 3060,
	    (struct oneios_camera_window){ 0, 68, 4080, 2922 }, 2304, 1650, 50);

	/* the same three in 8 bands of rows (dispatch_apply_f on the phone; threads here) */
	oneios_camera_scale_set_apply(thread_apply, 8);
	acc += bench_window("camera_scale_nv12_zm35_preview_8_bands", 1920, 1440, (struct oneios_camera_window){ 0, 32, 1920, 1374 },
	    2304, 1650, 100);
	acc += bench_window("camera_scale_nv12_zm35_still_8_bands", 4080, 3060, (struct oneios_camera_window){ 0, 70, 4080, 2920 },
	    4224, 3024, 20);
	acc += bench_window("camera_scale_nv12_zm35_preview_from_12mp_8_bands", 4080, 3060,
	    (struct oneios_camera_window){ 0, 68, 4080, 2922 }, 2304, 1650, 50);
	oneios_camera_scale_set_apply(NULL, 1);

	g_sink = acc;

	free(src);
	free(nv12_y_720);
	free(nv12_c_720);
	free(nv12_y_1080);
	free(nv12_c_1080);
	free(p10_y_720);
	free(p10_c_720);
	free(bgra_720);
	return 0;
}
