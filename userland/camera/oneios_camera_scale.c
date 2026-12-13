/*
 * SPDX-License-Identifier: MIT
 *
 * The capture plug-in's scalers (OneiOSCamera.h): the kernel's NV12 frame (BT.601 full range) into the buffer of the
 * pool the capture graph gave an output, nearest pixel. Plain C, so the host tests (tests/test_formats.c) run them.
 * Uses row copies (1:1, and a row that repeats the row above it), static range LUTs, precomputed column maps (on the
 * stack up to SCALE_XMAP_MAX columns, so a 4224-wide photograph has one too), rows as runs of copies or 16 samples at a
 * time (NEON on arm64), 16.16 fixed-point YUV->BGRA with chroma reuse, and bands of rows run at once by the caller's
 * apply function (oneios_camera_scale_set_apply; the scaler's own helpers: oneios_camera_scale_pool_apply) for an
 * output of 1 MP or more.
 */
#include <errno.h>
#include <pthread.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __APPLE__
#include <pthread/qos.h>
#endif
#include "OneiOSCamera.h"
#include "oneios_camera_formats.h"

#define SCALE_XMAP_MAX 8192u
#define SCALE_BANDS_MAX 16u
#define SCALE_BAND_ROWS 64u                     /* the fewest destination rows a band is given */
#define SCALE_PARALLEL_PIXELS (1024u * 1024u)   /* smaller outputs: one band, on the caller's thread */
#define TOUCH_BAND_MIN (1024u * 1024u)          /* oneios_camera_touch_pages_bands: the least bytes a band */

/* Full-range [0..255] -> BT.601 video-range luma [16..235] and chroma [16..240]. */
static const uint8_t k_nv12_y_video[256] = {
	 16,  16,  17,  18,  19,  20,  21,  22,  22,  23,  24,  25,  26,  27,  28,  28,
	 29,  30,  31,  32,  33,  34,  34,  35,  36,  37,  38,  39,  40,  40,  41,  42,
	 43,  44,  45,  46,  46,  47,  48,  49,  50,  51,  52,  52,  53,  54,  55,  56,
	 57,  58,  58,  59,  60,  61,  62,  63,  64,  64,  65,  66,  67,  68,  69,  70,
	 70,  71,  72,  73,  74,  75,  76,  76,  77,  78,  79,  80,  81,  82,  82,  83,
	 84,  85,  86,  87,  88,  89,  89,  90,  91,  92,  93,  94,  95,  95,  96,  97,
	 98,  99, 100, 101, 101, 102, 103, 104, 105, 106, 107, 107, 108, 109, 110, 111,
	112, 113, 113, 114, 115, 116, 117, 118, 119, 119, 120, 121, 122, 123, 124, 125,
	125, 126, 127, 128, 129, 130, 131, 131, 132, 133, 134, 135, 136, 137, 137, 138,
	139, 140, 141, 142, 143, 143, 144, 145, 146, 147, 148, 149, 149, 150, 151, 152,
	153, 154, 155, 155, 156, 157, 158, 159, 160, 161, 162, 162, 163, 164, 165, 166,
	167, 168, 168, 169, 170, 171, 172, 173, 174, 174, 175, 176, 177, 178, 179, 180,
	180, 181, 182, 183, 184, 185, 186, 186, 187, 188, 189, 190, 191, 192, 192, 193,
	194, 195, 196, 197, 198, 198, 199, 200, 201, 202, 203, 204, 204, 205, 206, 207,
	208, 209, 210, 210, 211, 212, 213, 214, 215, 216, 216, 217, 218, 219, 220, 221,
	222, 222, 223, 224, 225, 226, 227, 228, 228, 229, 230, 231, 232, 233, 234, 235,
};

static const uint8_t k_nv12_c_video[256] = {
	 16,  16,  17,  18,  19,  20,  21,  22,  23,  23,  24,  25,  26,  27,  28,  29,
	 30,  30,  31,  32,  33,  34,  35,  36,  37,  37,  38,  39,  40,  41,  42,  43,
	 44,  44,  45,  46,  47,  48,  49,  50,  51,  52,  52,  53,  54,  55,  56,  57,
	 58,  59,  59,  60,  61,  62,  63,  64,  65,  66,  66,  67,  68,  69,  70,  71,
	 72,  73,  73,  74,  75,  76,  77,  78,  79,  80,  81,  81,  82,  83,  84,  85,
	 86,  87,  88,  88,  89,  90,  91,  92,  93,  94,  95,  95,  96,  97,  98,  99,
	100, 101, 102, 102, 103, 104, 105, 106, 107, 108, 109, 109, 110, 111, 112, 113,
	114, 115, 116, 117, 117, 118, 119, 120, 121, 122, 123, 124, 124, 125, 126, 127,
	128, 129, 130, 131, 131, 132, 133, 134, 135, 136, 137, 138, 138, 139, 140, 141,
	142, 143, 144, 145, 146, 146, 147, 148, 149, 150, 151, 152, 153, 153, 154, 155,
	156, 157, 158, 159, 160, 160, 161, 162, 163, 164, 165, 166, 167, 167, 168, 169,
	170, 171, 172, 173, 174, 174, 175, 176, 177, 178, 179, 180, 181, 182, 182, 183,
	184, 185, 186, 187, 188, 189, 189, 190, 191, 192, 193, 194, 195, 196, 196, 197,
	198, 199, 200, 201, 202, 203, 203, 204, 205, 206, 207, 208, 209, 210, 211, 211,
	212, 213, 214, 215, 216, 217, 218, 218, 219, 220, 221, 222, 223, 224, 225, 225,
	226, 227, 228, 229, 230, 231, 232, 232, 233, 234, 235, 236, 237, 238, 239, 240,
};

/* Top 10 bits of a little-endian 16-bit word: video range Y 64-940, CbCr 64-960; full range 0-1023. */
static const uint16_t k_10bit_y_video[256] = {
	0x1000u, 0x10c0u, 0x1180u, 0x1280u, 0x1340u, 0x1440u, 0x1500u, 0x1600u,
	0x16c0u, 0x1780u, 0x1880u, 0x1940u, 0x1a40u, 0x1b00u, 0x1c00u, 0x1cc0u,
	0x1d80u, 0x1e80u, 0x1f40u, 0x2040u, 0x2100u, 0x2200u, 0x22c0u, 0x23c0u,
	0x2480u, 0x2540u, 0x2640u, 0x2700u, 0x2800u, 0x28c0u, 0x29c0u, 0x2a80u,
	0x2b40u, 0x2c40u, 0x2d00u, 0x2e00u, 0x2ec0u, 0x2fc0u, 0x3080u, 0x3140u,
	0x3240u, 0x3300u, 0x3400u, 0x34c0u, 0x35c0u, 0x3680u, 0x3780u, 0x3840u,
	0x3900u, 0x3a00u, 0x3ac0u, 0x3bc0u, 0x3c80u, 0x3d80u, 0x3e40u, 0x3f00u,
	0x4000u, 0x40c0u, 0x41c0u, 0x4280u, 0x4380u, 0x4440u, 0x4500u, 0x4600u,
	0x46c0u, 0x47c0u, 0x4880u, 0x4980u, 0x4a40u, 0x4b40u, 0x4c00u, 0x4cc0u,
	0x4dc0u, 0x4e80u, 0x4f80u, 0x5040u, 0x5140u, 0x5200u, 0x52c0u, 0x53c0u,
	0x5480u, 0x5580u, 0x5640u, 0x5740u, 0x5800u, 0x5900u, 0x59c0u, 0x5a80u,
	0x5b80u, 0x5c40u, 0x5d40u, 0x5e00u, 0x5f00u, 0x5fc0u, 0x6080u, 0x6180u,
	0x6240u, 0x6340u, 0x6400u, 0x6500u, 0x65c0u, 0x6680u, 0x6780u, 0x6840u,
	0x6940u, 0x6a00u, 0x6b00u, 0x6bc0u, 0x6cc0u, 0x6d80u, 0x6e40u, 0x6f40u,
	0x7000u, 0x7100u, 0x71c0u, 0x72c0u, 0x7380u, 0x7440u, 0x7540u, 0x7600u,
	0x7700u, 0x77c0u, 0x78c0u, 0x7980u, 0x7a40u, 0x7b40u, 0x7c00u, 0x7d00u,
	0x7dc0u, 0x7ec0u, 0x7f80u, 0x8080u, 0x8140u, 0x8200u, 0x8300u, 0x83c0u,
	0x84c0u, 0x8580u, 0x8680u, 0x8740u, 0x8800u, 0x8900u, 0x89c0u, 0x8ac0u,
	0x8b80u, 0x8c80u, 0x8d40u, 0x8e00u, 0x8f00u, 0x8fc0u, 0x90c0u, 0x9180u,
	0x9280u, 0x9340u, 0x9440u, 0x9500u, 0x95c0u, 0x96c0u, 0x9780u, 0x9880u,
	0x9940u, 0x9a40u, 0x9b00u, 0x9bc0u, 0x9cc0u, 0x9d80u, 0x9e80u, 0x9f40u,
	0xa040u, 0xa100u, 0xa200u, 0xa2c0u, 0xa380u, 0xa480u, 0xa540u, 0xa640u,
	0xa700u, 0xa800u, 0xa8c0u, 0xa980u, 0xaa80u, 0xab40u, 0xac40u, 0xad00u,
	0xae00u, 0xaec0u, 0xaf80u, 0xb080u, 0xb140u, 0xb240u, 0xb300u, 0xb400u,
	0xb4c0u, 0xb5c0u, 0xb680u, 0xb740u, 0xb840u, 0xb900u, 0xba00u, 0xbac0u,
	0xbbc0u, 0xbc80u, 0xbd40u, 0xbe40u, 0xbf00u, 0xc000u, 0xc0c0u, 0xc1c0u,
	0xc280u, 0xc340u, 0xc440u, 0xc500u, 0xc600u, 0xc6c0u, 0xc7c0u, 0xc880u,
	0xc980u, 0xca40u, 0xcb00u, 0xcc00u, 0xccc0u, 0xcdc0u, 0xce80u, 0xcf80u,
	0xd040u, 0xd100u, 0xd200u, 0xd2c0u, 0xd3c0u, 0xd480u, 0xd580u, 0xd640u,
	0xd700u, 0xd800u, 0xd8c0u, 0xd9c0u, 0xda80u, 0xdb80u, 0xdc40u, 0xdd40u,
	0xde00u, 0xdec0u, 0xdfc0u, 0xe080u, 0xe180u, 0xe240u, 0xe340u, 0xe400u,
	0xe4c0u, 0xe5c0u, 0xe680u, 0xe780u, 0xe840u, 0xe940u, 0xea00u, 0xeb00u,
};

static const uint16_t k_10bit_c_video[256] = {
	0x1000u, 0x10c0u, 0x11c0u, 0x1280u, 0x1380u, 0x1440u, 0x1540u, 0x1600u,
	0x1700u, 0x17c0u, 0x18c0u, 0x1980u, 0x1a80u, 0x1b40u, 0x1c40u, 0x1d00u,
	0x1e00u, 0x1ec0u, 0x1fc0u, 0x2080u, 0x2180u, 0x2240u, 0x2340u, 0x2400u,
	0x2500u, 0x25c0u, 0x26c0u, 0x2780u, 0x2880u, 0x2940u, 0x2a40u, 0x2b00u,
	0x2c00u, 0x2cc0u, 0x2dc0u, 0x2e80u, 0x2f80u, 0x3080u, 0x3140u, 0x3240u,
	0x3300u, 0x3400u, 0x34c0u, 0x35c0u, 0x3680u, 0x3780u, 0x3840u, 0x3940u,
	0x3a00u, 0x3b00u, 0x3bc0u, 0x3cc0u, 0x3d80u, 0x3e80u, 0x3f40u, 0x4040u,
	0x4100u, 0x4200u, 0x42c0u, 0x43c0u, 0x4480u, 0x4580u, 0x4640u, 0x4740u,
	0x4800u, 0x4900u, 0x49c0u, 0x4ac0u, 0x4b80u, 0x4c80u, 0x4d40u, 0x4e40u,
	0x4f00u, 0x5000u, 0x5100u, 0x51c0u, 0x52c0u, 0x5380u, 0x5480u, 0x5540u,
	0x5640u, 0x5700u, 0x5800u, 0x58c0u, 0x59c0u, 0x5a80u, 0x5b80u, 0x5c40u,
	0x5d40u, 0x5e00u, 0x5f00u, 0x5fc0u, 0x60c0u, 0x6180u, 0x6280u, 0x6340u,
	0x6440u, 0x6500u, 0x6600u, 0x66c0u, 0x67c0u, 0x6880u, 0x6980u, 0x6a40u,
	0x6b40u, 0x6c00u, 0x6d00u, 0x6dc0u, 0x6ec0u, 0x6f80u, 0x7080u, 0x7180u,
	0x7240u, 0x7340u, 0x7400u, 0x7500u, 0x75c0u, 0x76c0u, 0x7780u, 0x7880u,
	0x7940u, 0x7a40u, 0x7b00u, 0x7c00u, 0x7cc0u, 0x7dc0u, 0x7e80u, 0x7f80u,
	0x8040u, 0x8140u, 0x8200u, 0x8300u, 0x83c0u, 0x84c0u, 0x8580u, 0x8680u,
	0x8740u, 0x8840u, 0x8900u, 0x8a00u, 0x8ac0u, 0x8bc0u, 0x8c80u, 0x8d80u,
	0x8e40u, 0x8f40u, 0x9040u, 0x9100u, 0x9200u, 0x92c0u, 0x93c0u, 0x9480u,
	0x9580u, 0x9640u, 0x9740u, 0x9800u, 0x9900u, 0x99c0u, 0x9ac0u, 0x9b80u,
	0x9c80u, 0x9d40u, 0x9e40u, 0x9f00u, 0xa000u, 0xa0c0u, 0xa1c0u, 0xa280u,
	0xa380u, 0xa440u, 0xa540u, 0xa600u, 0xa700u, 0xa7c0u, 0xa8c0u, 0xa980u,
	0xaa80u, 0xab40u, 0xac40u, 0xad00u, 0xae00u, 0xaec0u, 0xafc0u, 0xb0c0u,
	0xb180u, 0xb280u, 0xb340u, 0xb440u, 0xb500u, 0xb600u, 0xb6c0u, 0xb7c0u,
	0xb880u, 0xb980u, 0xba40u, 0xbb40u, 0xbc00u, 0xbd00u, 0xbdc0u, 0xbec0u,
	0xbf80u, 0xc080u, 0xc140u, 0xc240u, 0xc300u, 0xc400u, 0xc4c0u, 0xc5c0u,
	0xc680u, 0xc780u, 0xc840u, 0xc940u, 0xca00u, 0xcb00u, 0xcbc0u, 0xccc0u,
	0xcd80u, 0xce80u, 0xcf40u, 0xd040u, 0xd140u, 0xd200u, 0xd300u, 0xd3c0u,
	0xd4c0u, 0xd580u, 0xd680u, 0xd740u, 0xd840u, 0xd900u, 0xda00u, 0xdac0u,
	0xdbc0u, 0xdc80u, 0xdd80u, 0xde40u, 0xdf40u, 0xe000u, 0xe100u, 0xe1c0u,
	0xe2c0u, 0xe380u, 0xe480u, 0xe540u, 0xe640u, 0xe700u, 0xe800u, 0xe8c0u,
	0xe9c0u, 0xea80u, 0xeb80u, 0xec40u, 0xed40u, 0xee00u, 0xef00u, 0xf000u,
};

static const uint16_t k_10bit_full[256] = {
	0x0000u, 0x0100u, 0x0200u, 0x0300u, 0x0400u, 0x0500u, 0x0600u, 0x0700u,
	0x0800u, 0x0900u, 0x0a00u, 0x0b00u, 0x0c00u, 0x0d00u, 0x0e00u, 0x0f00u,
	0x1000u, 0x1100u, 0x1200u, 0x1300u, 0x1400u, 0x1500u, 0x1600u, 0x1700u,
	0x1800u, 0x1900u, 0x1a00u, 0x1b00u, 0x1c00u, 0x1d00u, 0x1e00u, 0x1f00u,
	0x2000u, 0x2100u, 0x2200u, 0x2300u, 0x2400u, 0x2500u, 0x2600u, 0x2700u,
	0x2800u, 0x2900u, 0x2a00u, 0x2b00u, 0x2c00u, 0x2d00u, 0x2e00u, 0x2f00u,
	0x3000u, 0x3100u, 0x3200u, 0x3300u, 0x3400u, 0x3500u, 0x3600u, 0x3700u,
	0x3800u, 0x3900u, 0x3a00u, 0x3b00u, 0x3c00u, 0x3d00u, 0x3e00u, 0x3f00u,
	0x4000u, 0x4100u, 0x4200u, 0x4300u, 0x4400u, 0x4500u, 0x4600u, 0x4700u,
	0x4800u, 0x4900u, 0x4a00u, 0x4b00u, 0x4c00u, 0x4d00u, 0x4e00u, 0x4f00u,
	0x5000u, 0x5100u, 0x5200u, 0x5300u, 0x5400u, 0x5540u, 0x5640u, 0x5740u,
	0x5840u, 0x5940u, 0x5a40u, 0x5b40u, 0x5c40u, 0x5d40u, 0x5e40u, 0x5f40u,
	0x6040u, 0x6140u, 0x6240u, 0x6340u, 0x6440u, 0x6540u, 0x6640u, 0x6740u,
	0x6840u, 0x6940u, 0x6a40u, 0x6b40u, 0x6c40u, 0x6d40u, 0x6e40u, 0x6f40u,
	0x7040u, 0x7140u, 0x7240u, 0x7340u, 0x7440u, 0x7540u, 0x7640u, 0x7740u,
	0x7840u, 0x7940u, 0x7a40u, 0x7b40u, 0x7c40u, 0x7d40u, 0x7e40u, 0x7f40u,
	0x8040u, 0x8140u, 0x8240u, 0x8340u, 0x8440u, 0x8540u, 0x8640u, 0x8740u,
	0x8840u, 0x8940u, 0x8a40u, 0x8b40u, 0x8c40u, 0x8d40u, 0x8e40u, 0x8f40u,
	0x9040u, 0x9140u, 0x9240u, 0x9340u, 0x9440u, 0x9540u, 0x9640u, 0x9740u,
	0x9840u, 0x9940u, 0x9a40u, 0x9b40u, 0x9c40u, 0x9d40u, 0x9e40u, 0x9f40u,
	0xa040u, 0xa140u, 0xa240u, 0xa340u, 0xa440u, 0xa540u, 0xa640u, 0xa740u,
	0xa840u, 0xa940u, 0xaa80u, 0xab80u, 0xac80u, 0xad80u, 0xae80u, 0xaf80u,
	0xb080u, 0xb180u, 0xb280u, 0xb380u, 0xb480u, 0xb580u, 0xb680u, 0xb780u,
	0xb880u, 0xb980u, 0xba80u, 0xbb80u, 0xbc80u, 0xbd80u, 0xbe80u, 0xbf80u,
	0xc080u, 0xc180u, 0xc280u, 0xc380u, 0xc480u, 0xc580u, 0xc680u, 0xc780u,
	0xc880u, 0xc980u, 0xca80u, 0xcb80u, 0xcc80u, 0xcd80u, 0xce80u, 0xcf80u,
	0xd080u, 0xd180u, 0xd280u, 0xd380u, 0xd480u, 0xd580u, 0xd680u, 0xd780u,
	0xd880u, 0xd980u, 0xda80u, 0xdb80u, 0xdc80u, 0xdd80u, 0xde80u, 0xdf80u,
	0xe080u, 0xe180u, 0xe280u, 0xe380u, 0xe480u, 0xe580u, 0xe680u, 0xe780u,
	0xe880u, 0xe980u, 0xea80u, 0xeb80u, 0xec80u, 0xed80u, 0xee80u, 0xef80u,
	0xf080u, 0xf180u, 0xf280u, 0xf380u, 0xf480u, 0xf580u, 0xf680u, 0xf780u,
	0xf880u, 0xf980u, 0xfa80u, 0xfb80u, 0xfc80u, 0xfd80u, 0xfe80u, 0xffc0u,
};

static inline uint8_t
clamp8(int v)
{
	return (uint8_t)(v < 0 ? 0 : v > 255 ? 255 : v);
}

static inline bool
src_valid(const struct oneios_camera_frame *h, const uint8_t *picture)
{
	return h != NULL && picture != NULL && h->width >= 2 && h->height >= 2 && h->stride >= h->width;
}

static inline void
store_le16(uint8_t *dst, uint16_t v)
{
	dst[0] = (uint8_t)v;
	dst[1] = (uint8_t)(v >> 8);
}

/* The window's top-left luma pixel and the matching CbCr pair, and its size (the whole frame without one). */
static bool
apply_window(const struct oneios_camera_frame *h, const struct oneios_camera_window *win, const uint8_t **picture, const uint8_t **src_c,
    uint32_t *src_w, uint32_t *src_h)
{
	if (win == NULL) {
		*src_w = h->width;
		*src_h = h->height;
		return true;
	}
	if (win->w < 2 || win->h < 2 || (win->x | win->y | win->w | win->h) & 1u || win->x > h->width - win->w ||
	    win->y > h->height - win->h || win->w > h->width || win->h > h->height) {
		return false;
	}
	*picture += (size_t)win->y * h->stride + win->x;
	*src_c += (size_t)(win->y / 2) * h->stride + win->x;
	*src_w = win->w;
	*src_h = win->h;
	return true;
}

static uint32_t
even_down(double v)
{
	return v <= 0 ? 0 : (uint32_t)v & ~1u;
}

int
oneios_camera_frame_window(uint32_t frame_w, uint32_t frame_h, double fmt_w, double fmt_h, double cx, double cy, double cw, double ch,
    uint32_t out_w, uint32_t out_h, struct oneios_camera_window *win)
{
	double k, ox, oy, x, y, w, hh, aspect;

	if (win == NULL || frame_w < 2 || frame_h < 2 || out_w < 1 || out_h < 1) {
		return -EINVAL;
	}
	if (!(fmt_w > 0) || !(fmt_h > 0)) {
		fmt_w = frame_w;
		fmt_h = frame_h;
	}
	/* the crop rectangle in the format, inside it (none: the whole format) */
	if (!(cw > 0) || !(ch > 0)) {
		cx = 0, cy = 0, cw = fmt_w, ch = fmt_h;
	}
	cx = cx < 0 ? 0 : cx > fmt_w ? fmt_w : cx;
	cy = cy < 0 ? 0 : cy > fmt_h ? fmt_h : cy;
	cw = cx + cw > fmt_w ? fmt_w - cx : cw;
	ch = cy + ch > fmt_h ? fmt_h - cy : ch;
	if (!(cw > 0) || !(ch > 0)) {
		cx = 0, cy = 0, cw = fmt_w, ch = fmt_h;
	}
	/* trimmed about its centre to the output's aspect: a picture is never stretched */
	aspect = (double)out_w / (double)out_h;
	if (cw / ch > aspect) {
		cx += (cw - ch * aspect) / 2;
		cw = ch * aspect;
	} else if (cw / ch < aspect) {
		cy += (ch - cw / aspect) / 2;
		ch = cw / aspect;
	}
	/* the format laid over the frame's centre at the largest scale that fits (the frame's other sides unused) */
	k = (double)frame_w / fmt_w < (double)frame_h / fmt_h ? (double)frame_w / fmt_w : (double)frame_h / fmt_h;
	ox = (frame_w - fmt_w * k) / 2;
	oy = (frame_h - fmt_h * k) / 2;
	x = ox + cx * k, y = oy + cy * k, w = cw * k, hh = ch * k;
	win->w = even_down(w + 0.5);
	win->h = even_down(hh + 0.5);
	win->w = win->w < 2 ? 2 : win->w > frame_w ? even_down(frame_w) : win->w;
	win->h = win->h < 2 ? 2 : win->h > frame_h ? even_down(frame_h) : win->h;
	win->x = even_down(x + (w - win->w) / 2 + 0.5);
	win->y = even_down(y + (hh - win->h) / 2 + 0.5);
	win->x = win->x > frame_w - win->w ? even_down(frame_w - win->w) : win->x;
	win->y = win->y > frame_h - win->h ? even_down(frame_h - win->h) : win->y;
	return 0;
}

/*
 * The stream's ZoomFactor (1..8) on a window: its middle 1/zoom across and down, about the same centre, sides even and
 * at least 2. A zoom of 1 or less (or not a number) leaves it. The ISP's zoom on an iPhone; the preview's pinch.
 */
void
oneios_camera_zoom_window(struct oneios_camera_window *win, double zoom)
{
	uint32_t w, h;

	if (win == NULL || !(zoom > 1.0001)) {
		return;
	}
	zoom = zoom > 8 ? 8 : zoom;
	w = even_down(win->w / zoom + 0.5);
	h = even_down(win->h / zoom + 0.5);
	w = w < 2 ? 2 : w;
	h = h < 2 ? 2 : h;
	win->x += even_down((win->w - w) / 2);
	win->y += even_down((win->h - h) / 2);
	win->w = w, win->h = h;
}

/*
 * The scalers' work, in bands of rows (2026-12-10, zm35: 21-48 ms a 2304x1650 preview frame and 707 ms a 12 MP one on
 * the hub's one thread). A job holds what every row needs (the window's planes, the destination's, the column maps);
 * each destination row reads the source row floor(row * src_h / height), the same row the old running sum picked, so
 * the bands write exactly what one pass wrote. A row that reads the same source row as the row above it (an upscale)
 * is a copy of that row. Outputs of at least SCALE_PARALLEL_PIXELS are split into bands that the caller's apply
 * function (the plug-in: dispatch_apply_f over the performance cores; oneios_camera_scale_set_apply) runs at once;
 * without one, or for smaller outputs, the bands are one, on the caller's thread.
 */
enum { JOB_NV12, JOB_10BIT, JOB_BGRA };

/*
 * A row's map as runs (2026-12-11, zm121's profile: 43 % of cameracaptured's samples were the nearest-neighbour loop
 * below, a byte at a time through the index table, 1920x1440 into 1800x1350). The map rises by one source byte a column
 * except where a source column is skipped or shown twice: 15 columns in 16 of that preview, 8 or 9 in a 1920 to 2152
 * widening. A run is a range of columns that reads consecutive source bytes, copied 16 bytes at a time (the copy may
 * run past the run's end inside the row: the next run writes those bytes again). Used when a run is 4 columns or more
 * on average and there are at most SCALE_RUNS_MAX, for the full-range 8-bit rows (plain copies). The 10-bit, the
 * video-range and the toned rows, and the maps whose runs are too short, go 16 samples at a time (the blocks below;
 * camera-lens19 took them column by column through a table). oneios_camera_scale_set_runs(false): no runs.
 */
#define SCALE_RUNS_MAX 1024u

struct scale_run {
	uint32_t dst, src, len;                 /* the first column, its source byte, the columns */
};

static bool scale_runs_on = true;

void
oneios_camera_scale_set_runs(bool on)
{
	scale_runs_on = on;
}

static uint32_t
runs_make(struct scale_run *r, const uint32_t *map, uint32_t n, uint32_t unit)
{
	uint32_t k = 0, start = 0;

	if (!scale_runs_on || map == NULL || n == 0) {
		return 0;
	}
	for (uint32_t x = 1; x <= n; x++) {
		if (x == n || map[x] != map[x - 1] + unit) {
			if (k == SCALE_RUNS_MAX) {
				return 0;
			}
			r[k++] = (struct scale_run){ start, map[start], x - start };
			start = x;
		}
	}
	return (uint64_t)k * 4 <= n ? k : 0;
}

/* The runs R of a row into DST (UNIT bytes a column, DST_BYTES in all) from SRC (SRC_BYTES readable). */
static inline void
runs_copy(uint8_t *dst, size_t dst_bytes, const uint8_t *src, size_t src_bytes, const struct scale_run *r, uint32_t n,
    uint32_t unit)
{
	for (uint32_t i = 0; i < n; i++) {
		size_t d = (size_t)r[i].dst * unit, s = r[i].src, len = (size_t)r[i].len * unit, whole = (len + 15) & ~(size_t)15;

		if (d + whole <= dst_bytes && s + whole <= src_bytes) {
			for (size_t o = 0; o < len; o += 16) {
				memcpy(dst + d + o, src + s + o, 16);
			}
		} else {
			memcpy(dst + d, src + s, len);
		}
	}
}

/*
 * A row 16 samples at a time (2026-12-12, camera-lens20; zm125 and zm127: the hand-outs at a lens switch took 12-75 ms
 * and the movie preview's 2152x1540 'x420' 4.6-7.7 ms a frame in 8 bands, each sample through a table and each band on
 * a thread of its own that has to be woken and given a CPU). A block is 16 destination bytes' worth of source: 16
 * luma columns or 8 CbCr pairs. Its source bytes are 16 consecutive ones (a load), or picked out of the next 16, 32, 48
 * or 64 source bytes through 16 indices (a table lookup: any ratio from an upscale to a reduction by 4), else read by
 * the map. The last block of a row starts 16 bytes before the row's end and writes the columns it shares with the one
 * before it again. The 16 samples then take the range tables' values by their arithmetic (struct scale_conv: base +
 * m1 * v + floor(v * m2 / 255) is every entry of the tables above) and the tone of a lens change's first frames
 * (struct scale_tone), and are stored: the same bytes as a sample at a time through the tables (tests/test_formats.c
 * compares the two for every source value). arm64 only (NEON); elsewhere, and with oneios_camera_scale_set_simd(false),
 * every row goes sample by sample as before.
 */
#if defined(__aarch64__) && !defined(ONEIOS_CAMERA_SCALE_PLAIN)
#include <arm_neon.h>
#define SCALE_SIMD 1
#else
#define SCALE_SIMD 0
#endif

#define SCALE_BLOCKS_MAX (SCALE_XMAP_MAX / 16u + 1u)
#define SCALE_ONE_PASS_PIXELS (9u * 1024u * 1024u)      /* up to here a job of quick rows is one pass on the caller's thread */

struct scale_blocks {
	uint32_t n, per, units;                 /* the blocks, the units (columns or pairs) each, the row's units */
	uint32_t src[SCALE_BLOCKS_MAX];         /* a block's first source byte */
	uint8_t span[SCALE_BLOCKS_MAX];         /* 0: 16 consecutive bytes; 1-4: idx picks from that many 16-byte parts; 5: by the map */
	uint8_t idx[SCALE_BLOCKS_MAX * 16u];
};

static bool scale_simd_on = SCALE_SIMD != 0, scale_one_pass_on = true;
static size_t scale_one_pass_bytes = SIZE_MAX;
static _Atomic uint64_t scale_one_pass_jobs, scale_banded_jobs, scale_work_total_ns;

void
oneios_camera_scale_set_simd(bool on)
{
	scale_simd_on = on && SCALE_SIMD != 0;
}

bool
oneios_camera_scale_simd(void)
{
	return scale_simd_on;
}

void
oneios_camera_scale_set_one_pass(bool on)
{
	scale_one_pass_on = on;
}

void
oneios_camera_scale_set_one_pass_bytes(size_t bytes)
{
	scale_one_pass_bytes = bytes;
}

uint64_t
oneios_camera_scale_work_ns(void)
{
	return atomic_exchange(&scale_work_total_ns, 0);
}

void
oneios_camera_scale_counts(uint64_t *one_pass, uint64_t *banded)
{
	*one_pass = atomic_exchange(&scale_one_pass_jobs, 0);
	*banded = atomic_exchange(&scale_banded_jobs, 0);
}

static inline uint32_t
block_col(const struct scale_blocks *k, uint32_t b)
{
	uint32_t col = b * k->per;

	return col + k->per > k->units ? k->units - k->per : col;
}

/* The blocks of a row of UNITS units of UNIT bytes each through MAP (NULL: 1:1) from SRC_BYTES source bytes; false: none. */
static bool
blocks_make(struct scale_blocks *k, const uint32_t *map, uint32_t units, uint32_t unit, uint32_t src_bytes)
{
	uint32_t per = 16u / unit;

	if (!scale_simd_on || units < per || units > SCALE_XMAP_MAX || src_bytes < 16) {
		return false;
	}
	k->per = per, k->units = units, k->n = (units + per - 1) / per;
	for (uint32_t b = 0; b < k->n; b++) {
		uint32_t col = block_col(k, b);
		uint32_t first = map != NULL ? map[col] : col * unit;
		uint32_t end = (map != NULL ? map[col + per - 1] : (col + per - 1) * unit) + unit;
		uint32_t parts = (end - first + 15) / 16, bytes = parts * 16, base = first;
		uint8_t *ix = k->idx + 16 * b;
		bool straight = true;

		k->src[b] = first;
		k->span[b] = 5;
		if (end > src_bytes || parts > 4 || bytes > src_bytes) {
			continue;
		}
		if (base + bytes > src_bytes) {
			base = src_bytes - bytes;       /* the row's last bytes: the part read ends with the row */
		}
		for (uint32_t i = 0; i < per; i++) {
			uint32_t s = (map != NULL ? map[col + i] : (col + i) * unit) - base;

			for (uint32_t u = 0; u < unit; u++) {
				ix[i * unit + u] = (uint8_t)(s + u);
				straight = straight && s + u == i * unit + u;
			}
		}
		k->src[b] = base;
		k->span[b] = straight ? 0 : (uint8_t)parts;
	}
	return true;
}

/* A sample's value from the source byte v: base + m1 * v + floor(v * m2 / 255), the range tables above exactly. */
struct scale_conv {
	uint16_t base;
	uint8_t m1, m2;
};

static const struct scale_conv conv_plain = { 0, 1, 0 }, conv_y8 = { 16, 0, 219 }, conv_c8 = { 16, 0, 224 },
    conv_full10 = { 0, 4, 3 }, conv_y10 = { 64, 3, 111 }, conv_c10 = { 64, 3, 131 };

static inline uint32_t
conv_value(const struct scale_conv *c, uint32_t v)
{
	uint32_t t = v * c->m2;

	return c->base + c->m1 * v + ((t + 1 + (t >> 8)) >> 8);
}

/*
 * The tone of the first frames of another camera of the HAL's (OneiOSCamera.h struct oneios_camera_tone): the luma
 * above black times gain_q12 / 4096 plus dy (camera-lens43), the chroma about its middle times the same plus an
 * offset, each clamped; made
 * with the row, not in a second pass over the buffer (camera-lens18 and 19 made that pass over the whole buffer, the
 * black around a placed picture too).
 */
struct scale_tone {
	bool on;
	uint32_t gain;                          /* x 4096, at most 32767 */
	int dcb, dcr;                           /* 8-bit steps */
	int dy;                                 /* the luma's, 8-bit steps */
};

static inline int64_t
floor_shift(int64_t v, unsigned n)
{
	return v >= 0 ? v >> n : -((-v + ((int64_t)1 << n) - 1) >> n);
}

static inline uint32_t
tone_y8(uint32_t w, uint32_t black, uint32_t gain, int dy)
{
	int64_t o = (int64_t)black + dy + ((((w > black ? w : black) - black) * gain) >> 12);

	return (uint32_t)(o < 0 ? 0 : o > 255 ? 255 : o);
}

static inline uint32_t
tone_c8(uint32_t w, uint32_t gain, int d)
{
	int64_t o = 128 + floor_shift(((int64_t)w - 128) * gain, 12) + d;

	return (uint32_t)(o < 0 ? 0 : o > 255 ? 255 : o);
}

/* The 10-bit formats: the 10-bit value W10 into the 16-bit sample (the value in its high bits). */
static inline uint32_t
tone_y16(uint32_t w10, uint32_t black10, uint32_t gain, int dy)
{
	uint32_t n = (((w10 > black10 ? w10 : black10) - black10) * gain) >> 6;
	int64_t o;

	n = n > 65535 ? 65535 : n;
	o = (int64_t)n + (int64_t)(black10 << 6) + dy * 256;
	return (uint32_t)(o < 0 ? 0 : o > 65535 ? 65535 : o);
}

static inline uint32_t
tone_c16(uint32_t w10, uint32_t gain, int d)
{
	int64_t o = 32768 + floor_shift(((int64_t)(w10 << 6) - 32768) * gain, 12) + d * 256;

	return (uint32_t)(o < 0 ? 0 : o > 65535 ? 65535 : o);
}

struct scale_job {
	int kind;
	const uint8_t *src_y, *src_c;
	size_t src_stride;
	uint32_t src_w, src_h, src_ch;          /* the window, and its chroma rows */
	uint8_t *y, *cbcr;                      /* BGRA: y only */
	size_t y_stride, c_stride;
	uint32_t width, height, c_rows, c_units; /* the destination; its chroma rows and CbCr pairs a row */
	bool video_range;
	struct scale_tone tone;
	struct scale_conv y_conv, c_conv;       /* the samples' values (the rows 16 at a time) */
	uint32_t black;                         /* the luma's black: 16 or 0 (8-bit), 64 or 0 (the 10-bit value) */
	const uint8_t *y8, *cb8, *cr8;          /* NV12, a sample at a time: the tables; NULL: the source byte */
	const uint16_t *y16, *cb16, *cr16;      /* 10-bit */
	const uint32_t *xmap, *cmap;            /* column -> source byte (cmap: of the CbCr pair); NULL: 1:1 */
	const struct scale_run *xruns, *cruns;  /* the maps as runs of consecutive source bytes; NULL: none */
	uint32_t n_xruns, n_cruns;
	const struct scale_blocks *xblocks, *cblocks;   /* the rows as blocks of 16 samples; NULL: none */
	bool quick;                             /* every row a copy or 16 samples at a time */
	unsigned bands;
};

static oneios_camera_apply_fn scale_apply;
static unsigned scale_bands_max = 1;

void
oneios_camera_scale_set_apply(oneios_camera_apply_fn apply, unsigned bands)
{
	scale_bands_max = apply == NULL || bands < 2 ? 1 : bands > SCALE_BANDS_MAX ? SCALE_BANDS_MAX : bands;
	scale_apply = scale_bands_max > 1 ? apply : NULL;
}

unsigned
oneios_camera_scale_bands_for(uint32_t width, uint32_t height)
{
	unsigned bands = scale_bands_max;

	if (scale_apply == NULL || (uint64_t)width * height < SCALE_PARALLEL_PIXELS) {
		return 1;
	}
	if (bands > height / SCALE_BAND_ROWS) {
		bands = height / SCALE_BAND_ROWS;
	}
	return bands < 1 ? 1 : bands;
}

static inline uint64_t
scale_now_ns(void)
{
#ifdef __APPLE__
	return clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
#else
	struct timespec t;

	clock_gettime(CLOCK_MONOTONIC, &t);
	return (uint64_t)t.tv_sec * 1000000000ull + (uint64_t)t.tv_nsec;
#endif
}

/*
 * The longest SCALE_STOP_ROWS rows of a job (2026-12-12, camera-lens21; zm130's worst hand-out: 236.9 ms, 236.5 of it
 * in a scaling that takes 12 ms there, with no fault, lock or wait of the plug-in's in it). Such rows take a few tenths
 * of a ms when their thread runs: one that took tens of ms says the thread was not run there (the host gave its CPU to
 * another, or held it), which the time of the whole job cannot. A clock read each SCALE_STOP_ROWS rows.
 */
#define SCALE_STOP_ROWS 16u
static _Atomic uint64_t scale_stop_max_ns;

static inline void
scale_stop_note(uint64_t *at)
{
	uint64_t now = scale_now_ns(), took = now - *at;

	*at = now;
	if (took > atomic_load_explicit(&scale_stop_max_ns, memory_order_relaxed)) {
		uint64_t was = atomic_load(&scale_stop_max_ns);

		while (took > was && !atomic_compare_exchange_weak(&scale_stop_max_ns, &was, took)) {
		}
	}
}

uint64_t
oneios_camera_scale_stop_ns(void)
{
	return atomic_exchange(&scale_stop_max_ns, 0);
}

/*
 * The scaler's own helpers (2026-12-12, camera-lens21). The bands were dispatch_apply_f's until camera-lens19: the
 * caller takes bands too, but returns only when every worker it asked for has run, so a worker woken late (zm125 and
 * zm127: woken threads ran up to 29.6 ms late) made the whole frame late: the worst scaling of a lens switch was
 * 12-34 ms of 1 ms jobs. camera-lens20 made the job one pass on the caller's thread: zm130's worst came down to 3-10 ms,
 * but every frame then took the whole job on one thread (the photo preview 2.0-2.3 ms where the bands took 0.8-1.2, the
 * movie's 2152x1540 'x420' 11-13 ms where they took 4.5-9.8; the rows' arithmetic was not what the time went to: the
 * buffers are not in the cache, which the bench of camera-lens20 did not show). Here the helpers are threads of the
 * scaler's that wait for a job; the caller wakes them and takes bands itself, one after another, and so do the
 * helpers that have woken; when no band is left the caller waits only for the bands a helper is in the middle of. A
 * helper that wakes late finds none and goes back to wait: nobody waits for it. So a job takes at most what one pass
 * takes (and a wake call), and less with each helper that comes in time. Jobs from two threads at once: the helpers
 * take the later one's bands, the earlier caller makes its own.
 */
#define SCALE_HELPERS_MAX 7u
#define SCALE_POOL_SPIN_NS 300000ull    /* the caller looks this long for a helper's last band before it sleeps */

struct pool_job {
	_Atomic size_t next, finished;
	size_t count;
	void *context;
	void (*work)(void *context, size_t index);
	_Atomic unsigned refs;          /* the caller's, and each helper's that took it */
};

static struct {
	pthread_mutex_t lock;
	pthread_cond_t wake, done;
	struct pool_job *job;           /* the job the helpers take bands of, or NULL */
	uint64_t gen;
	pthread_t thread[SCALE_HELPERS_MAX];
	unsigned n;
	bool quit;
} pool = { .lock = PTHREAD_MUTEX_INITIALIZER, .wake = PTHREAD_COND_INITIALIZER, .done = PTHREAD_COND_INITIALIZER };
static _Atomic uint64_t pool_by_caller, pool_by_helpers, pool_slept;

static void
pool_release(struct pool_job *j)
{
	if (atomic_fetch_sub(&j->refs, 1) == 1) {
		free(j);
	}
}

/* The bands of J not taken yet, one after another (each counted before it is said done: the caller's counts are whole
 * when its job is). A helper says the job's last band done. */
static void
pool_take(struct pool_job *j, bool helper)
{
	size_t i;

	while ((i = atomic_fetch_add(&j->next, 1)) < j->count) {
		j->work(j->context, i);
		atomic_fetch_add(helper ? &pool_by_helpers : &pool_by_caller, 1);
		if (atomic_fetch_add(&j->finished, 1) + 1 == j->count && helper) {
			pthread_mutex_lock(&pool.lock);
			pthread_cond_broadcast(&pool.done);
			pthread_mutex_unlock(&pool.lock);
		}
	}
}

static void *
pool_helper(void *arg)
{
	uint64_t seen = 0;

	(void)arg;
#ifdef __APPLE__
	(void)pthread_setname_np("oneios-camera-scale");
	(void)pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
#endif
	pthread_mutex_lock(&pool.lock);
	for (;;) {
		struct pool_job *j;

		while (!pool.quit && (pool.job == NULL || pool.gen == seen)) {
			pthread_cond_wait(&pool.wake, &pool.lock);
		}
		if (pool.quit) {
			break;
		}
		j = pool.job;
		seen = pool.gen;
		atomic_fetch_add(&j->refs, 1);  /* the caller holds its own until it has taken the job away, under this lock */
		pthread_mutex_unlock(&pool.lock);
		pool_take(j, true);
		pool_release(j);
		pthread_mutex_lock(&pool.lock);
	}
	pthread_mutex_unlock(&pool.lock);
	return NULL;
}

int
oneios_camera_scale_pool_start(unsigned helpers)
{
	int e = 0;

	helpers = helpers > SCALE_HELPERS_MAX ? SCALE_HELPERS_MAX : helpers;
	pthread_mutex_lock(&pool.lock);
	pool.quit = false;
	while (pool.n < helpers) {
		e = pthread_create(&pool.thread[pool.n], NULL, pool_helper, NULL);
		if (e != 0) {
			break;
		}
		pool.n++;
	}
	pthread_mutex_unlock(&pool.lock);
	return -e;
}

void
oneios_camera_scale_pool_stop(void)
{
	pthread_t thread[SCALE_HELPERS_MAX];
	unsigned n;

	pthread_mutex_lock(&pool.lock);
	n = pool.n;
	memcpy(thread, pool.thread, sizeof(thread));
	pool.n = 0;
	pool.quit = true;
	pthread_cond_broadcast(&pool.wake);
	pthread_mutex_unlock(&pool.lock);
	for (unsigned i = 0; i < n; i++) {
		pthread_join(thread[i], NULL);
	}
}

unsigned
oneios_camera_scale_pool_helpers(void)
{
	unsigned n;

	pthread_mutex_lock(&pool.lock);
	n = pool.n;
	pthread_mutex_unlock(&pool.lock);
	return n;
}

void
oneios_camera_scale_pool_counts(uint64_t *by_caller, uint64_t *by_helpers, uint64_t *slept)
{
	*by_caller = atomic_exchange(&pool_by_caller, 0);
	*by_helpers = atomic_exchange(&pool_by_helpers, 0);
	*slept = atomic_exchange(&pool_slept, 0);
}

void
oneios_camera_scale_pool_apply(size_t count, void *context, void (*work)(void *context, size_t index))
{
	struct pool_job *j = count > 1 ? malloc(sizeof(*j)) : NULL;
	uint64_t from;

	if (j == NULL) {
		for (size_t i = 0; i < count; i++) {
			work(context, i);
		}
		atomic_fetch_add(&pool_by_caller, count);
		return;
	}
	atomic_init(&j->next, 0);
	atomic_init(&j->finished, 0);
	atomic_init(&j->refs, 1);
	j->count = count, j->context = context, j->work = work;
	pthread_mutex_lock(&pool.lock);
	if (pool.n != 0) {
		pool.job = j;
		pool.gen++;
		pthread_cond_broadcast(&pool.wake);
	}
	pthread_mutex_unlock(&pool.lock);
	pool_take(j, false);
	/* the bands a helper is in the middle of: soon done, so looked for before a sleep (a wake-up here is late) */
	from = scale_now_ns();
	for (unsigned spins = 0; atomic_load(&j->finished) < count; spins++) {
		if ((spins & 63u) == 63u && scale_now_ns() - from > SCALE_POOL_SPIN_NS) {
			pthread_mutex_lock(&pool.lock);
			while (atomic_load(&j->finished) < count) {
				pthread_cond_wait(&pool.done, &pool.lock);
			}
			pthread_mutex_unlock(&pool.lock);
			atomic_fetch_add(&pool_slept, 1);
			break;
		}
#if defined(__aarch64__)
		__asm__ __volatile__("yield");
#elif defined(__x86_64__) || defined(__i386__)
		__asm__ __volatile__("pause");
#endif
	}
	pthread_mutex_lock(&pool.lock);
	if (pool.job == j) {
		pool.job = NULL;        /* no helper takes it from here on */
	}
	pthread_mutex_unlock(&pool.lock);
	pool_release(j);
}

void
oneios_camera_touch_pages(uint8_t *base, size_t bytes, size_t page, bool write)
{
	volatile uint8_t *p = base;

	if (base == NULL || bytes == 0 || page == 0) {
		return;
	}
	/* one access a page: a page whose mapping is gone faults here, on this one thread, not in a band */
	for (size_t at = 0; at < bytes; at += page) {
		uint8_t v = p[at];

		if (write) {
			p[at] = v;
		}
	}
	if (write) {
		p[bytes - 1] = p[bytes - 1];
	} else {
		(void)p[bytes - 1];
	}
}

/*
 * The same in bands (2026-12-11, zm81: a photograph's fresh 35 MiB buffer took 1.1 s to touch at one access each
 * 16 KiB on one thread, and its scaling 1.3 s more, the host's 4 KiB pages under each iOS page faulting in the bands):
 * up to the scaler's bands (oneios_camera_scale_set_apply) of at least 1 MiB each run at once, each touching its part.
 */
struct touch_job {
	uint8_t *base;
	size_t bytes, page;
	unsigned bands;
	bool write;
};

static void
touch_band(void *context, size_t index)
{
	const struct touch_job *j = context;
	size_t from, to;

	ocf_band(j->bytes, j->page, j->bands, (unsigned)index, &from, &to);
	if (to > from) {
		oneios_camera_touch_pages(j->base + from, to - from, j->page, j->write);
	}
}

unsigned
oneios_camera_touch_pages_bands(uint8_t *base, size_t bytes, size_t page, bool write)
{
	struct touch_job j = { .base = base, .bytes = bytes, .page = page, .bands = scale_bands_max, .write = write };

	if (base == NULL || bytes == 0 || page == 0) {
		return 0;
	}
	if (j.bands > bytes / TOUCH_BAND_MIN) {
		j.bands = (unsigned)(bytes / TOUCH_BAND_MIN);
	}
	if (scale_apply == NULL || j.bands < 2) {
		oneios_camera_touch_pages(base, bytes, page, write);
		return 1;
	}
	scale_apply(j.bands, &j, touch_band);
	return j.bands;
}

static void
build_map(uint32_t *map, uint32_t dst_w, uint32_t src_w, uint32_t scale)
{
	for (uint32_t x = 0; x < dst_w; x++) {
		map[x] = (uint32_t)((uint64_t)x * src_w / dst_w) * scale;
	}
}

static inline uint32_t
band_start(uint32_t rows, size_t band, unsigned bands)
{
	return (uint32_t)((uint64_t)rows * band / bands);
}

static inline uint32_t
src_row(uint32_t row, uint32_t src_rows, uint32_t rows)
{
	return (uint32_t)((uint64_t)row * src_rows / rows);
}

#if SCALE_SIMD
/* A block's 16 source bytes, in the order of its destination bytes. */
static inline uint8x16_t
block_bytes(const uint8_t *src, const struct scale_blocks *k, uint32_t b, const uint32_t *map, uint32_t unit)
{
	const uint8_t *s = src + k->src[b], *ix = k->idx + 16 * (size_t)b;

	switch (k->span[b]) {
	case 0:
		return vld1q_u8(s);
	case 1:
		return vqtbl1q_u8(vld1q_u8(s), vld1q_u8(ix));
	case 2: {
		uint8x16x2_t t = { { vld1q_u8(s), vld1q_u8(s + 16) } };

		return vqtbl2q_u8(t, vld1q_u8(ix));
	}
	case 3: {
		uint8x16x3_t t = { { vld1q_u8(s), vld1q_u8(s + 16), vld1q_u8(s + 32) } };

		return vqtbl3q_u8(t, vld1q_u8(ix));
	}
	case 4: {
		uint8x16x4_t t = { { vld1q_u8(s), vld1q_u8(s + 16), vld1q_u8(s + 32), vld1q_u8(s + 48) } };

		return vqtbl4q_u8(t, vld1q_u8(ix));
	}
	default: {
		uint8_t tmp[16];
		uint32_t col = block_col(k, b);

		for (uint32_t i = 0; i < k->per; i++) {
			uint32_t at = map != NULL ? map[col + i] : (col + i) * unit;

			for (uint32_t u = 0; u < unit; u++) {
				tmp[i * unit + u] = src[at + u];
			}
		}
		return vld1q_u8(tmp);
	}
	}
}

/* floor(v * m2 / 255) for 8 source bytes: t = v * m2, (t + 1 + (t >> 8)) >> 8. */
static inline uint16x8_t
conv_floor(uint8x8_t v, uint8x8_t m2)
{
	uint16x8_t t = vmull_u8(v, m2);

	return vshrq_n_u16(vsraq_n_u16(vaddq_u16(t, vdupq_n_u16(1)), t, 8), 8);
}

/* A row of an 8-bit plane: UNIT 1 the luma, 2 the CbCr pairs. */
static void
row8_simd(uint8_t *dst, const uint8_t *src, const struct scale_job *j, const struct scale_blocks *k, const uint32_t *map,
    uint32_t unit)
{
	const struct scale_conv *c = unit == 1 ? &j->y_conv : &j->c_conv;
	bool plain = c->m1 == 1 && c->m2 == 0 && c->base == 0, toned = j->tone.on;
	uint8x8_t m2 = vdup_n_u8(c->m2), base = vdup_n_u8((uint8_t)c->base);
	int16x8_t gain = vdupq_n_s16((int16_t)j->tone.gain), black = vdupq_n_s16((int16_t)j->black);
	int16x8_t lift = vdupq_n_s16((int16_t)((int)j->black + j->tone.dy));
	int16x8_t off = vreinterpretq_s16_u32(vdupq_n_u32((uint32_t)(uint16_t)(128 + j->tone.dcb) |
	    (uint32_t)(uint16_t)(128 + j->tone.dcr) << 16));

	for (uint32_t b = 0; b < k->n; b++) {
		uint8x16_t v = block_bytes(src, k, b, map, unit);

		if (!plain) {
			v = vcombine_u8(vadd_u8(vmovn_u16(conv_floor(vget_low_u8(v), m2)), base),
			    vadd_u8(vmovn_u16(conv_floor(vget_high_u8(v), m2)), base));
		}
		if (toned) {
			int16x8_t lo = vreinterpretq_s16_u16(vmovl_u8(vget_low_u8(v)));
			int16x8_t hi = vreinterpretq_s16_u16(vmovl_u8(vget_high_u8(v)));

			if (unit == 1) {
				/* black + dy + ((w - black) * gain >> 12), 0..255: (w - black) << 3 doubled, times gain, its high
				 * half */
				lo = vreinterpretq_s16_u16(vqsubq_u16(vreinterpretq_u16_s16(lo), vreinterpretq_u16_s16(black)));
				hi = vreinterpretq_s16_u16(vqsubq_u16(vreinterpretq_u16_s16(hi), vreinterpretq_u16_s16(black)));
				lo = vaddq_s16(vqdmulhq_s16(vshlq_n_s16(lo, 3), gain), lift);
				hi = vaddq_s16(vqdmulhq_s16(vshlq_n_s16(hi, 3), gain), lift);
			} else {
				/* 128 + floor((w - 128) * gain / 4096) + its offset, 0..255 */
				lo = vsubq_s16(lo, vdupq_n_s16(128));
				hi = vsubq_s16(hi, vdupq_n_s16(128));
				lo = vaddq_s16(vqdmulhq_s16(vshlq_n_s16(lo, 3), gain), off);
				hi = vaddq_s16(vqdmulhq_s16(vshlq_n_s16(hi, 3), gain), off);
			}
			v = vcombine_u8(vqmovun_s16(lo), vqmovun_s16(hi));
		}
		vst1q_u8(dst + (size_t)block_col(k, b) * unit, v);
	}
}

/* 8 samples of a 10-bit plane: the 10-bit values W into the 16-bit samples, toned or not. */
static inline uint16x8_t
tone16(uint16x8_t w, const struct scale_job *j, uint32_t unit, uint16x8_t black10, uint16x8_t black16, int32x4_t off)
{
	if (!j->tone.on) {
		return vshlq_n_u16(w, 6);
	}
	if (unit == 1) {
		uint16x4_t gain = vdup_n_u16((uint16_t)j->tone.gain);
		uint16x8_t t = vqsubq_u16(w, black10);
		uint16x4_t lo = vqshrn_n_u32(vmull_u16(vget_low_u16(t), gain), 6);
		uint16x4_t hi = vqshrn_n_u32(vmull_u16(vget_high_u16(t), gain), 6);
		int lift = (int)vgetq_lane_u16(black16, 0) + j->tone.dy * 256;

		/* the black and dy (camera-lens43) added, clamped to 0..65535 as a sample at a time */
		uint16x8_t n = vcombine_u16(lo, hi);

		lift = lift > 65535 ? 65535 : lift < -65535 ? -65535 : lift;
		return lift >= 0 ? vqaddq_u16(n, vdupq_n_u16((uint16_t)lift)) : vqsubq_u16(n, vdupq_n_u16((uint16_t)-lift));
	} else {
		int16x4_t gain = vdup_n_s16((int16_t)j->tone.gain);
		int16x8_t c = vreinterpretq_s16_u16(veorq_u16(vshlq_n_u16(w, 6), vdupq_n_u16(0x8000)));
		int32x4_t lo = vaddq_s32(vshrq_n_s32(vmull_s16(vget_low_s16(c), gain), 12), off);
		int32x4_t hi = vaddq_s32(vshrq_n_s32(vmull_s16(vget_high_s16(c), gain), 12), off);

		return vcombine_u16(vqmovun_s32(lo), vqmovun_s32(hi));
	}
}

/* A row of a 10-bit plane (16-bit samples): UNIT 1 the luma, 2 the CbCr pairs. */
static void
row16_simd(uint8_t *dst, const uint8_t *src, const struct scale_job *j, const struct scale_blocks *k, const uint32_t *map,
    uint32_t unit)
{
	const struct scale_conv *c = unit == 1 ? &j->y_conv : &j->c_conv;
	uint8x8_t m1 = vdup_n_u8(c->m1), m2 = vdup_n_u8(c->m2);
	uint16x8_t base = vdupq_n_u16(c->base), black10 = vdupq_n_u16((uint16_t)j->black);
	uint16x8_t black16 = vdupq_n_u16((uint16_t)(j->black << 6));
	int32x4_t off = vreinterpretq_s32_u64(vdupq_n_u64((uint64_t)(uint32_t)(32768 + j->tone.dcb * 256) |
	    (uint64_t)(uint32_t)(32768 + j->tone.dcr * 256) << 32));

	for (uint32_t b = 0; b < k->n; b++) {
		uint8x16_t v = block_bytes(src, k, b, map, unit);
		uint8x8_t vl = vget_low_u8(v), vh = vget_high_u8(v);
		uint16x8_t lo = vaddq_u16(vmlal_u8(base, vl, m1), conv_floor(vl, m2));
		uint16x8_t hi = vaddq_u16(vmlal_u8(base, vh, m1), conv_floor(vh, m2));
		uint8_t *d = dst + (size_t)block_col(k, b) * unit * 2;

		vst1q_u8(d, vreinterpretq_u8_u16(tone16(lo, j, unit, black10, black16, off)));
		vst1q_u8(d + 16, vreinterpretq_u8_u16(tone16(hi, j, unit, black10, black16, off)));
	}
}
#endif

static void
luma_rows(const struct scale_job *j, uint32_t r0, uint32_t r1)
{
	const uint8_t *last_dst = NULL;
	uint32_t last = UINT32_MAX;
	size_t row_bytes = (size_t)j->width * (j->kind == JOB_10BIT ? 2 : 1);
	uint64_t stop_at = scale_now_ns();

	for (uint32_t row = r0; row < r1; row++) {
		uint32_t sy = src_row(row, j->src_h, j->height);
		uint8_t *dst = j->y + (size_t)row * j->y_stride;
		const uint8_t *src = j->src_y + (size_t)sy * j->src_stride;
		const uint32_t *map = j->xmap;
		uint32_t w = j->width;

		if ((row - r0) % SCALE_STOP_ROWS == SCALE_STOP_ROWS - 1) {
			scale_stop_note(&stop_at);
		}
		if (sy == last) {
			memcpy(dst, last_dst, row_bytes);
			continue;
		}
		if (j->xruns != NULL) {
			runs_copy(dst, w, src, j->src_w, j->xruns, j->n_xruns, 1);
#if SCALE_SIMD
		} else if (j->xblocks != NULL && j->kind == JOB_10BIT) {
			row16_simd(dst, src, j, j->xblocks, map, 1);
		} else if (j->xblocks != NULL) {
			row8_simd(dst, src, j, j->xblocks, map, 1);
#endif
		} else if (j->kind == JOB_10BIT) {
			const uint16_t *lut = j->y16;

			if (map == NULL) {
				for (uint32_t x = 0; x < w; x++) {
					store_le16(dst + 2 * x, lut[src[x]]);
				}
			} else {
				for (uint32_t x = 0; x < w; x++) {
					store_le16(dst + 2 * x, lut[src[map[x]]]);
				}
			}
		} else if (map == NULL && j->y8 == NULL) {
			memcpy(dst, src, w);
		} else if (map == NULL) {
			for (uint32_t x = 0; x < w; x++) {
				dst[x] = j->y8[src[x]];
			}
		} else if (j->y8 == NULL) {
			uint32_t x = 0;

			for (; x + 4 <= w; x += 4) {
				dst[x] = src[map[x]];
				dst[x + 1] = src[map[x + 1]];
				dst[x + 2] = src[map[x + 2]];
				dst[x + 3] = src[map[x + 3]];
			}
			for (; x < w; x++) {
				dst[x] = src[map[x]];
			}
		} else {
			for (uint32_t x = 0; x < w; x++) {
				dst[x] = j->y8[src[map[x]]];
			}
		}
		last = sy;
		last_dst = dst;
	}
}

static void
chroma_rows(const struct scale_job *j, uint32_t r0, uint32_t r1)
{
	const uint8_t *last_dst = NULL;
	uint32_t last = UINT32_MAX;
	size_t row_bytes = (size_t)j->c_units * (j->kind == JOB_10BIT ? 4 : 2);
	uint64_t stop_at = scale_now_ns();

	for (uint32_t row = r0; row < r1; row++) {
		uint32_t sy = src_row(row, j->src_ch, j->c_rows);
		uint8_t *dst = j->cbcr + (size_t)row * j->c_stride;
		const uint8_t *src = j->src_c + (size_t)sy * j->src_stride;
		const uint32_t *map = j->cmap;
		uint32_t n = j->c_units;

		if ((row - r0) % SCALE_STOP_ROWS == SCALE_STOP_ROWS - 1) {
			scale_stop_note(&stop_at);
		}
		if (sy == last) {
			memcpy(dst, last_dst, row_bytes);
			continue;
		}
		if (j->cruns != NULL) {
			runs_copy(dst, (size_t)n * 2, src, (size_t)j->src_w & ~(size_t)1, j->cruns, j->n_cruns, 2);
#if SCALE_SIMD
		} else if (j->cblocks != NULL && j->kind == JOB_10BIT) {
			row16_simd(dst, src, j, j->cblocks, map, 2);
		} else if (j->cblocks != NULL) {
			row8_simd(dst, src, j, j->cblocks, map, 2);
#endif
		} else if (j->kind == JOB_10BIT) {
			for (uint32_t x = 0; x < n; x++) {
				uint32_t s = map != NULL ? map[x] : 2 * x;

				store_le16(dst + 4 * x, j->cb16[src[s]]);
				store_le16(dst + 4 * x + 2, j->cr16[src[s + 1]]);
			}
		} else if (map == NULL && j->cb8 == NULL) {
			memcpy(dst, src, (size_t)n * 2);
		} else if (j->cb8 == NULL) {
			for (uint32_t x = 0; x < n; x++) {
				uint16_t pair;

				memcpy(&pair, src + map[x], 2);
				memcpy(dst + 2 * x, &pair, 2);
			}
		} else {
			for (uint32_t x = 0; x < n; x++) {
				uint32_t s = map != NULL ? map[x] : 2 * x;

				dst[2 * x] = j->cb8[src[s]];
				dst[2 * x + 1] = j->cr8[src[s + 1]];
			}
		}
		last = sy;
		last_dst = dst;
	}
}

static void
bgra_rows(const struct scale_job *j, uint32_t r0, uint32_t r1)
{
	for (uint32_t row = r0; row < r1; row++) {
		uint32_t sy = src_row(row, j->src_h, j->height);
		const uint8_t *ys = j->src_y + (size_t)sy * j->src_stride;
		const uint8_t *cs = j->src_c + (size_t)(sy / 2) * j->src_stride;
		uint8_t *dst = j->y + (size_t)row * j->y_stride;
		const uint32_t *map = j->xmap;
		uint32_t last_ux = UINT32_MAX, w = j->width;
		int b_off = 0, g_off = 0, r_off = 0;

		for (uint32_t x = 0; x < w; x++) {
			uint32_t sx = map[x];
			uint32_t ux = sx & ~1u;

			if (ux != last_ux) {
				int cb = (int)cs[ux] - 128;
				int cr = (int)cs[ux + 1] - 128;

				/* BT.601 full range in 16.16 fixed point (matching runtime/bridges/camera/convert.rs). */
				b_off = (116130 * cb + 32768) >> 16;
				g_off = (22554 * cb + 46802 * cr + 32768) >> 16;
				r_off = (91881 * cr + 32768) >> 16;
				last_ux = ux;
			}
			int Y = ys[sx];

			dst[4 * x + 0] = clamp8(Y + b_off);
			dst[4 * x + 1] = clamp8(Y - g_off);
			dst[4 * x + 2] = clamp8(Y + r_off);
			dst[4 * x + 3] = 255;
		}
	}
}

static void
scale_band(void *context, size_t band)
{
	const struct scale_job *j = context;
	uint64_t from = scale_now_ns();

	if (j->kind == JOB_BGRA) {
		bgra_rows(j, band_start(j->height, band, j->bands), band_start(j->height, band + 1, j->bands));
	} else {
		luma_rows(j, band_start(j->height, band, j->bands), band_start(j->height, band + 1, j->bands));
		chroma_rows(j, band_start(j->c_rows, band, j->bands), band_start(j->c_rows, band + 1, j->bands));
	}
	/* the threads' time in the rows, all bands of all jobs (oneios_camera_scale_work_ns) */
	atomic_fetch_add_explicit(&scale_work_total_ns, scale_now_ns() - from, memory_order_relaxed);
}

/* The column maps on the stack up to SCALE_XMAP_MAX columns, else on the heap; false: no memory. */
struct scale_maps {
	uint32_t x[SCALE_XMAP_MAX], c[SCALE_XMAP_MAX];
	uint32_t *heap;
	struct scale_run xr[SCALE_RUNS_MAX], cr[SCALE_RUNS_MAX];
	struct scale_blocks xb, cb;
	uint8_t t8[3][256];                     /* a toned job's tables: luma, Cb, Cr */
	uint16_t t16[3][256];
};

/* The job's values: the tables a sample at a time reads (the range's own, or made with the tone) and the rows' forms. */
static void
values_make(struct scale_maps *m, struct scale_job *j)
{
	bool wide = j->kind == JOB_10BIT, toned = j->tone.on;

	if (wide) {
		j->y_conv = j->video_range ? conv_y10 : conv_full10;
		j->c_conv = j->video_range ? conv_c10 : conv_full10;
		j->black = j->video_range ? 64 : 0;
		j->y16 = j->video_range ? k_10bit_y_video : k_10bit_full;
		j->cb16 = j->cr16 = j->video_range ? k_10bit_c_video : k_10bit_full;
	} else {
		j->y_conv = j->video_range ? conv_y8 : conv_plain;
		j->c_conv = j->video_range ? conv_c8 : conv_plain;
		j->black = j->video_range ? 16 : 0;
		j->y8 = j->video_range ? k_nv12_y_video : NULL;
		j->cb8 = j->cr8 = j->video_range ? k_nv12_c_video : NULL;
	}
	if (!toned) {
		return;
	}
	for (uint32_t v = 0; v < 256; v++) {
		uint32_t y = conv_value(&j->y_conv, v), c = conv_value(&j->c_conv, v);

		if (wide) {
			m->t16[0][v] = (uint16_t)tone_y16(y, j->black, j->tone.gain, j->tone.dy);
			m->t16[1][v] = (uint16_t)tone_c16(c, j->tone.gain, j->tone.dcb);
			m->t16[2][v] = (uint16_t)tone_c16(c, j->tone.gain, j->tone.dcr);
		} else {
			m->t8[0][v] = (uint8_t)tone_y8(y, j->black, j->tone.gain, j->tone.dy);
			m->t8[1][v] = (uint8_t)tone_c8(c, j->tone.gain, j->tone.dcb);
			m->t8[2][v] = (uint8_t)tone_c8(c, j->tone.gain, j->tone.dcr);
		}
	}
	if (wide) {
		j->y16 = m->t16[0], j->cb16 = m->t16[1], j->cr16 = m->t16[2];
	} else {
		j->y8 = m->t8[0], j->cb8 = m->t8[1], j->cr8 = m->t8[2];
	}
}

static bool
maps_make(struct scale_maps *m, struct scale_job *j, uint32_t src_cw)
{
	uint32_t *x = m->x, *c = m->c;

	m->heap = NULL;
	if (j->width > SCALE_XMAP_MAX) {
		m->heap = malloc(sizeof(uint32_t) * ((size_t)j->width + j->c_units));
		if (m->heap == NULL) {
			return false;
		}
		x = m->heap;
		c = m->heap + j->width;
	}
	j->xmap = NULL;
	j->cmap = NULL;
	if (j->width != j->src_w || j->kind == JOB_BGRA) {
		build_map(x, j->width, j->src_w, 1u);
		j->xmap = x;
	}
	if (j->kind != JOB_BGRA && j->c_units != src_cw) {
		build_map(c, j->c_units, src_cw, 2u);
		j->cmap = c;
	}
	j->xruns = NULL, j->cruns = NULL, j->xblocks = NULL, j->cblocks = NULL;
	if (j->kind == JOB_BGRA) {
		return true;
	}
	values_make(m, j);
	if (j->kind == JOB_NV12 && j->y8 == NULL) {     /* the rows that are copies; a row through a table is not faster so */
		j->n_xruns = runs_make(m->xr, j->xmap, j->width, 1u);
		j->xruns = j->n_xruns != 0 ? m->xr : NULL;
		j->n_cruns = runs_make(m->cr, j->cmap, j->c_units, 2u);
		j->cruns = j->n_cruns != 0 ? m->cr : NULL;
		/* runs under 12 bytes on average are slower than the blocks (measured: 1920 into 2304 columns, runs of 6, took
		 * 0.49 ms a frame in runs and 0.34 ms in blocks; 1920 into 1800, runs of 16, 0.13 and 0.19 ms) */
		if (scale_simd_on && (uint64_t)j->n_xruns * 12 > j->width) {
			j->xruns = NULL;
		}
		if (scale_simd_on && (uint64_t)j->n_cruns * 12 > (uint64_t)j->c_units * 2) {
			j->cruns = NULL;
		}
	}
	/* the other rows 16 samples at a time; a 1:1 copy of an 8-bit row stays a memcpy */
	if (j->xruns == NULL && !(j->kind == JOB_NV12 && j->y8 == NULL && j->xmap == NULL) &&
	    blocks_make(&m->xb, j->xmap, j->width, 1u, j->src_w)) {
		j->xblocks = &m->xb;
	}
	if (j->cruns == NULL && !(j->kind == JOB_NV12 && j->cb8 == NULL && j->cmap == NULL) &&
	    blocks_make(&m->cb, j->cmap, j->c_units, 2u, j->src_w & ~1u)) {
		j->cblocks = &m->cb;
	}
	j->quick = (j->xruns != NULL || j->xblocks != NULL || (j->kind == JOB_NV12 && j->y8 == NULL && j->xmap == NULL)) &&
	    (j->cruns != NULL || j->cblocks != NULL || (j->kind == JOB_NV12 && j->cb8 == NULL && j->cmap == NULL));
	return true;
}

static int
scale_run(struct scale_job *j, uint32_t src_cw)
{
	struct scale_maps m;
	size_t out_bytes = j->y_stride * j->height + (j->cbcr != NULL ? j->c_stride * j->c_rows : 0);
	bool quick;

	if (j->tone.on) {
		j->tone.gain = j->tone.gain > 32767 ? 32767 : j->tone.gain;
		j->tone.dcb = j->tone.dcb < -127 ? -127 : j->tone.dcb > 127 ? 127 : j->tone.dcb;
		j->tone.dcr = j->tone.dcr < -127 ? -127 : j->tone.dcr > 127 ? 127 : j->tone.dcr;
		j->tone.dy = j->tone.dy < -127 ? -127 : j->tone.dy > 127 ? 127 : j->tone.dy;
	}
	if (!maps_make(&m, j, src_cw)) {
		return -ENOMEM;
	}
	/* rows that are copies or 16 samples at a time, of a small output: one pass here costs less than waking the bands'
	 * threads (zm130 and zm132: the photo preview's 3.6 MB in 1.7-2.5 ms; the movie preview's 9.9 MB took 11-13 ms) */
	quick = scale_simd_on && scale_one_pass_on && j->quick && (uint64_t)j->width * j->height <= SCALE_ONE_PASS_PIXELS &&
	    out_bytes <= scale_one_pass_bytes;
	j->bands = quick ? 1 : oneios_camera_scale_bands_for(j->width, j->height);
	if (j->bands > 1) {
		atomic_fetch_add(&scale_banded_jobs, 1);
		scale_apply(j->bands, j, scale_band);
	} else {
		atomic_fetch_add(&scale_one_pass_jobs, 1);
		scale_band(j, 0);
	}
	free(m.heap);
	return 0;
}

static struct scale_tone
tone_of(const struct oneios_camera_tone *t)
{
	if (t == NULL || (t->gain_q12 == 4096 && t->dcb == 0 && t->dcr == 0 && t->dy == 0)) {
		return (struct scale_tone){ false, 4096, 0, 0, 0 };
	}
	return (struct scale_tone){ true, t->gain_q12, t->dcb, t->dcr, t->dy };
}

int
oneios_camera_scale_nv12_tone(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool video_range, const struct oneios_camera_window *win,
    const struct oneios_camera_tone *tone)
{
	const uint8_t *src_c;
	uint32_t src_w, src_h;
	struct scale_job j;

	if (!src_valid(h, picture) || y == NULL || cbcr == NULL || width < 2 || height < 2 || y_stride < width || cbcr_stride < width) {
		return -EINVAL;
	}
	src_c = picture + (size_t)h->stride * h->height;
	if (!apply_window(h, win, &picture, &src_c, &src_w, &src_h)) {
		return -EINVAL;
	}
	j = (struct scale_job){ .kind = JOB_NV12, .src_y = picture, .src_c = src_c, .src_stride = h->stride, .src_w = src_w,
		.src_h = src_h, .src_ch = src_h / 2, .y = y, .cbcr = cbcr, .y_stride = y_stride, .c_stride = cbcr_stride,
		.width = width, .height = height, .c_rows = height / 2, .c_units = width / 2, .video_range = video_range,
		.tone = tone_of(tone) };
	return scale_run(&j, src_w / 2);
}

int
oneios_camera_scale_nv12_window(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool video_range, const struct oneios_camera_window *win)
{
	return oneios_camera_scale_nv12_tone(h, picture, y, y_stride, cbcr, cbcr_stride, width, height, video_range, win, NULL);
}

int
oneios_camera_scale_10bit_tone(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422, bool video_range, const struct oneios_camera_window *win,
    const struct oneios_camera_tone *tone)
{
	const uint8_t *src_c;
	uint32_t src_w, src_h;
	struct scale_job j;

	if (!src_valid(h, picture) || y == NULL || cbcr == NULL || width < 2 || height < 2 || y_stride < (size_t)width * 2 ||
	    cbcr_stride < (size_t)width * 2) {
		return -EINVAL;
	}
	src_c = picture + (size_t)h->stride * h->height;
	if (!apply_window(h, win, &picture, &src_c, &src_w, &src_h)) {
		return -EINVAL;
	}
	j = (struct scale_job){ .kind = JOB_10BIT, .src_y = picture, .src_c = src_c, .src_stride = h->stride, .src_w = src_w,
		.src_h = src_h, .src_ch = src_h / 2, .y = y, .cbcr = cbcr, .y_stride = y_stride, .c_stride = cbcr_stride,
		.width = width, .height = height, .c_rows = chroma_422 ? height : height / 2, .c_units = width / 2,
		.video_range = video_range, .tone = tone_of(tone) };
	return scale_run(&j, src_w / 2);
}

int
oneios_camera_scale_10bit_window(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422, bool video_range, const struct oneios_camera_window *win)
{
	return oneios_camera_scale_10bit_tone(h, picture, y, y_stride, cbcr, cbcr_stride, width, height, chroma_422, video_range, win,
	    NULL);
}

int
oneios_camera_scale_10bit_range(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422, bool video_range)
{
	return oneios_camera_scale_10bit_window(h, picture, y, y_stride, cbcr, cbcr_stride, width, height, chroma_422, video_range, NULL);
}

int
oneios_camera_scale_10bit(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool chroma_422)
{
	return oneios_camera_scale_10bit_window(h, picture, y, y_stride, cbcr, cbcr_stride, width, height, chroma_422, true, NULL);
}

int
oneios_camera_scale_bgra_window(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *bgra, size_t stride, uint32_t width,
    uint32_t height, const struct oneios_camera_window *win)
{
	const uint8_t *src_c;
	uint32_t src_w, src_h;
	struct scale_job j;

	if (!src_valid(h, picture) || bgra == NULL || width < 1 || height < 1 || stride < (size_t)width * 4) {
		return -EINVAL;
	}
	src_c = picture + (size_t)h->stride * h->height;
	if (!apply_window(h, win, &picture, &src_c, &src_w, &src_h)) {
		return -EINVAL;
	}
	j = (struct scale_job){ .kind = JOB_BGRA, .src_y = picture, .src_c = src_c, .src_stride = h->stride, .src_w = src_w,
		.src_h = src_h, .y = bgra, .y_stride = stride, .width = width, .height = height };
	return scale_run(&j, src_w / 2);
}

int
oneios_camera_scale_nv12(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height, bool video_range)
{
	return oneios_camera_scale_nv12_window(h, picture, y, y_stride, cbcr, cbcr_stride, width, height, video_range, NULL);
}

int
oneios_camera_scale_bgra(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *bgra, size_t stride, uint32_t width,
    uint32_t height)
{
	return oneios_camera_scale_bgra_window(h, picture, bgra, stride, width, height, NULL);
}

/*
 * A plane turned half a turn in place: its rows in reverse order and each row's units (unit_bytes each: 1 a Y8
 * sample, 2 a CbCr8 pair or a Y16 sample, 4 a CbCr16 pair or a BGRA pixel) in reverse order. Android's front
 * sensors are mounted at 270 degrees and iOS takes every buffer as a back camera's (90), so a front picture was
 * upside down (2026-12-10).
 */
int
oneios_camera_turn180(uint8_t *base, size_t stride, uint32_t units, uint32_t rows, uint32_t unit_bytes)
{
	if (base == NULL || units == 0 || rows == 0 || (unit_bytes != 1 && unit_bytes != 2 && unit_bytes != 4) ||
	    stride < (size_t)units * unit_bytes) {
		return -EINVAL;
	}
	for (uint32_t r = 0; r < (rows + 1) / 2; r++) {
		uint8_t *a = base + (size_t)r * stride, *b = base + (size_t)(rows - 1 - r) * stride;
		uint32_t n = a == b ? units / 2 : units;

		/* typed swaps: the planes of a CVPixelBuffer are aligned to their sample size */
		if (unit_bytes == 1) {
			for (uint32_t i = 0; i < n; i++) {
				uint8_t t = a[i];

				a[i] = b[units - 1 - i], b[units - 1 - i] = t;
			}
		} else if (unit_bytes == 2) {
			uint16_t *p = (uint16_t *)(void *)a, *q = (uint16_t *)(void *)b;

			for (uint32_t i = 0; i < n; i++) {
				uint16_t t = p[i];

				p[i] = q[units - 1 - i], q[units - 1 - i] = t;
			}
		} else {
			uint32_t *p = (uint32_t *)(void *)a, *q = (uint32_t *)(void *)b;

			for (uint32_t i = 0; i < n; i++) {
				uint32_t t = p[i];

				p[i] = q[units - 1 - i], q[units - 1 - i] = t;
			}
		}
	}
	return 0;
}
