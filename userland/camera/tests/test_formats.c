// SPDX-License-Identifier: MIT
// Host test of the plug-in's stream formats (oneios_camera_formats.c: CMCapture 24A446's resolver rule) and of its
// scalers (oneios_camera_scale.c). The named formats are the numbers of V54's AVCaptureSession.plist stream formats
// (iPhone18,2, 24A446), written out by hand: no Apple file is read.
#include "oneios_camera_formats.h"
#include "oneios_camera_abi.h"
#include "oneios_camera_pool.h"
#include "OneiOSCamera.h"
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static int failures, checks;
#define CHECK(cond) do { checks++; if (!(cond)) { failures++; printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond); } } while (0)

// V54's Back Camera stream formats that failed on the phone on 2026-11-23 ("failed to resolve format ..."), and companions
static const struct { const char *name; struct ocf_params p; } named[] = {
  { "Video-16by9-Binned-60", { .sensor_w = 2112, .sensor_h = 1188, .binned = true, .max_fps = 60, .sifr = true } },
  { "Video-16by9-Binned-FES-60", { .sensor_w = 2112, .sensor_h = 1188, .binned = true, .fes = true, .fes_w = 1536, .fes_h = 864,
                                   .max_fps = 60, .sifr = true } },
  { "Video-4by3-Low-Resolution", { .sensor_w = 4224, .sensor_h = 3024, .fes = true, .fes_w = 1440, .fes_h = 1080, .max_fps = 60,
                                   .sifr = true, .sifr_bf = 2 } },
  { "Video-4by3-Medium-Resolution", { .sensor_w = 4224, .sensor_h = 3024, .fes = true, .fes_w = 2464, .fes_h = 1764, .max_fps = 60,
                                      .sifr = true, .sifr_bf = 2 } },
  { "Photo", { .sensor_w = 4224, .sensor_h = 3024, .max_fps = 60, .sifr = true } },
  // Photo[UltraHighResCompanionFormat]: Photo's keys with the companion's over them
  { "Photo[UltraHighResCompanionFormat]", { .sensor_w = 8448, .sensor_h = 6048, .fes = true, .fes_w = 2464, .fes_h = 1764, .max_fps = 30,
                                            .sifr = true, .qbf = 1 } },
  { "Video-30[MidFrameSynchronizationOptimizedCompanionFormat]", { .sensor_w = 4224, .sensor_h = 2376, .max_fps = 30, .sifr = true,
                                                                   .mid_sync = true } },
  { "HDR", { .sensor_w = 4224, .sensor_h = 2376, .hdr = true, .max_fps = 30 } },
};
enum { N = sizeof named / sizeof named[0] };

static void formats(void)
{
  struct ocf_format f[N];
  for (int i = 0; i < N; i++) {
    ocf_format_for(&named[i].p, &f[i]);
    CHECK(ocf_matches(&named[i].p, &f[i]));
  }
  // each name resolves to its own format: the binned FES one is not the binned one, the medium FES not the low one
  for (int i = 0; i < N; i++) {
    int at = ocf_resolve(&named[i].p, f, N);
    if (at != i) printf("FAIL: %s resolves to %d (%s)\n", named[i].name, at, at >= 0 ? named[at].name : "none");
    CHECK(at == i);
  }
  // the formats of 2026-11-23: no front-end scaler output, no SIFR factor (the plist's keys copied as they were)
  struct ocf_format old = f[1];
  old.fes_out_w = old.fes_out_h = 0;
  CHECK(!ocf_matches(&named[1].p, &old));                   // FES asked, the format had none
  old = f[0];
  old.sifr_bf = 0;
  CHECK(!ocf_matches(&named[0].p, &old));                   // binned SIFR: factor 2 asked, the format said 1
  old = f[2];
  old.sifr_bf = 0;
  CHECK(!ocf_matches(&named[2].p, &old));
  // the compares one by one
  struct ocf_format g = f[4];
  g.max_fps = 30;
  CHECK(!ocf_matches(&named[4].p, &g));                     // MaxFrameRate 60 asked
  struct ocf_params any = named[4].p;
  any.max_fps = 0;
  CHECK(ocf_matches(&any, &g));                             // no MaxFrameRate: any rate
  g = f[4];
  g.experimental = true;
  CHECK(!ocf_matches(&named[4].p, &g));                     // an experimental format is skipped
  CHECK(ocf_resolve(&(struct ocf_params){ .sensor_w = 4224, .sensor_h = 3024, .max_fps = 60, .sifr = true, .unsupported = true }, f, N) == -1);
  g = f[5];
  g.qbf = 0;
  CHECK(!ocf_matches(&named[5].p, &g));                     // quadra binning 1 asked, none given
  struct ocf_params q2 = named[4].p;
  q2.qbf = 0;
  g = f[4];
  g.qbf = 2;
  CHECK(ocf_matches(&q2, &g));                              // a format's factor 2 is what a name without one means
  g = f[7];
  g.hdr_mode = 0;
  CHECK(!ocf_matches(&named[7].p, &g));                     // HDR asked, SensorHDRMode 0
  g = f[6];
  g.mid_sync = false;
  CHECK(!ocf_matches(&named[6].p, &g));
  g = f[4];
  g.signing = true;
  CHECK(!ocf_matches(&named[4].p, &g));                     // SensorSigningEnabled against SecureSigningFaceIDSupported
  struct ocf_params fes_any = { .sensor_w = 4224, .sensor_h = 3024, .fes = true, .max_fps = 30 };
  ocf_format_for(&fes_any, &g);
  CHECK(ocf_matches(&fes_any, &g));                         // FES with no size: any scaler output
  CHECK(!ocf_same(&f[0], &f[1]) && ocf_same(&f[0], &f[0]));
}

// The companions as CMCapture 24A446 makes them (ocf_companion_rule), on V54's Back Camera numbers written out by hand.
static struct ocf_params marked(struct ocf_params p) { ocf_mark(&p); return p; }

static struct ocf_params companion_of(const char *key, struct ocf_params parent, struct ocf_params comp)
{
  struct ocf_params out;
  const struct ocf_companion *c = ocf_companion_rule(key);
  CHECK(c != NULL);
  if (c == NULL) return parent;
  ocf_companion_params(c, &parent, &comp, &out);
  return out;
}

// The plug-in's companion before the fix of 2026-11-23's boot: the companion's keys laid over the parent's, nothing else
// (by hand: ocf_companion_params is the rule under test).
static struct ocf_params laid_over(struct ocf_params parent, struct ocf_params comp)
{
  if (comp.has & OCF_HAS_SENSOR_W) parent.sensor_w = comp.sensor_w;
  if (comp.has & OCF_HAS_SENSOR_H) parent.sensor_h = comp.sensor_h;
  if (comp.has & OCF_HAS_FES) parent.fes = comp.fes;
  if (comp.has & OCF_HAS_FES_W) parent.fes_w = comp.fes_w;
  if (comp.has & OCF_HAS_FES_H) parent.fes_h = comp.fes_h;
  if (comp.has & OCF_HAS_MAX_FPS) parent.max_fps = comp.max_fps;
  if (comp.has & OCF_HAS_SIFR_BF) parent.sifr_bf = comp.sifr_bf;
  if (comp.has & OCF_HAS_QBF) parent.qbf = comp.qbf;
  return parent;
}

static bool same_params(const struct ocf_params *a, const struct ocf_params *b)
{
  return a->sensor_w == b->sensor_w && a->sensor_h == b->sensor_h && a->fes == b->fes && a->fes_w == b->fes_w && a->fes_h == b->fes_h &&
         a->binned == b->binned && a->hdr == b->hdr && a->max_fps == b->max_fps && a->sifr == b->sifr && a->sifr_bf == b->sifr_bf &&
         a->qbf == b->qbf && a->mid_sync == b->mid_sync && a->signing == b->signing;
}

static void companions(void)
{
  // V54 Back Camera (24A446 AVCaptureSession.plist), the keys the resolver reads
  const struct ocf_params photo = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 3024, .max_fps = 60, .sifr = true });
  const struct ocf_params video30 = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 2640, .max_fps = 30, .sifr = true, .sifr_bf = 2 });
  const struct ocf_params full_fes30 = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 3024, .fes = true, .fes_w = 2464, .fes_h = 1764,
                                                                  .max_fps = 30, .sifr = true, .sifr_bf = 2 });
  const struct ocf_params fes60 = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 2640, .fes = true, .fes_w = 2464, .fes_h = 1540,
                                                             .max_fps = 60, .sifr = true, .sifr_bf = 2 });
  const struct ocf_params none = { 0 };
  const struct ocf_params fes_comp = marked((struct ocf_params){ .max_fps = 30, .fes_w = 2464, .fes_h = 1764 });
  const struct ocf_params mid_comp = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 2640, .fes = true, .fes_w = 2464, .fes_h = 1540 });
  const struct ocf_params action_comp = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 3024 });
  const struct ocf_params depth_comp = marked((struct ocf_params){ .fes = true, .fes_w = 1920, .fes_h = 1440 });

  // Photo[FESCompanionFormat]: FES set (the companion names only its size and rate), the rate the companion's
  struct ocf_params p = companion_of("FESCompanionFormats", photo, fes_comp);
  struct ocf_params want = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 3024, .fes = true, .fes_w = 2464, .fes_h = 1764,
                                                      .max_fps = 30, .sifr = true });
  CHECK(same_params(&p, &want));
  struct ocf_format old, now;
  struct ocf_params old_p = laid_over(photo, fes_comp);
  ocf_format_for(&old_p, &old);
  CHECK(!ocf_matches(&p, &old));                            // 2026-11-23: "failed to resolve format 'Photo[FESCompanionFormat]'"
  ocf_format_for(&p, &now);
  CHECK(ocf_matches(&p, &now));
  // an FES companion without a rate takes the parent's away (nil set): any rate then
  p = companion_of("FESCompanionFormats", photo, marked((struct ocf_params){ .fes_w = 2496, .fes_h = 2496 }));
  CHECK(p.max_fps == 0 && !(p.has & OCF_HAS_MAX_FPS) && p.fes);

  // Video-30[MidFrameSynchronizationOptimizedCompanionFormat]: an empty companion; OptimizedForMidFrameSynchronization set
  p = companion_of("MidFrameSynchronizationOptimizedCompanionFormat", video30, none);
  want = video30;
  want.mid_sync = true;
  CHECK(same_params(&p, &want));
  old_p = laid_over(video30, none);
  ocf_format_for(&old_p, &old);
  CHECK(!ocf_matches(&p, &old));                            // 2026-11-23: the plug-in's was Video-30's own format
  // Video-FullSensor-FES-30[MidFrame...]: the companion's sensor and scaler sizes, the parent's rate and SIFR factor
  p = companion_of("MidFrameSynchronizationOptimizedCompanionFormat", full_fes30, mid_comp);
  want = marked((struct ocf_params){ .sensor_w = 4224, .sensor_h = 2640, .fes = true, .fes_w = 2464, .fes_h = 1540, .max_fps = 30,
                                    .sifr = true, .sifr_bf = 2, .mid_sync = true });
  CHECK(same_params(&p, &want));
  old_p = laid_over(full_fes30, mid_comp);
  ocf_format_for(&old_p, &old);
  CHECK(!ocf_matches(&p, &old));
  CHECK(ocf_companion_rule("MidFrameSynchronizationOptimizedCompanionFormat")->skip_unsupported);

  // Video-FES-60[ActionCameraCompanionFormat]: the full sensor, FES taken away
  p = companion_of("ActionCameraCompanionFormat", fes60, action_comp);
  CHECK(!p.fes && p.sensor_h == 3024 && p.max_fps == 60 && p.sifr_bf == 2);
  // Photo[FullBinSIFRCompanionFormat]: SIFR factor 2
  p = companion_of("FullBinSIFRCompanionFormat", photo, none);
  CHECK(p.sifr && p.sifr_bf == 2 && p.max_fps == 60);
  // Photo[DepthCompanionFormat]: FES with the companion's size, the parent's rate
  p = companion_of("DepthCompanionFormat", photo, depth_comp);
  CHECK(p.fes && p.fes_w == 1920 && p.fes_h == 1440 && p.max_fps == 60 && p.sensor_w == 4224);
  p = companion_of("FSDNetCompanionFormat", photo, depth_comp);
  CHECK(p.fes && p.fes_w == 1920);
  // NonSIFR: SIFR off and its factor gone; FES, its size and the rate are the companion's (none: gone)
  p = companion_of("NonSIFRCompanionFormat", fes60, none);
  CHECK(!p.sifr && p.sifr_bf == 0 && !p.fes && p.fes_w == 0 && p.max_fps == 0 && p.sensor_w == 4224);
  // StereoVideo: no FES
  p = companion_of("StereoVideoCompanionFormat", fes60, none);
  CHECK(!p.fes && p.fes_w == 0 && p.max_fps == 60);
  // FaceID and the sensor HDR flag
  p = companion_of("FaceIDCompanionFormat", photo, none);
  CHECK(p.signing);
  const struct ocf_companion *hdr = ocf_companion_rule("HasSensorHDRCompanionFormat");
  CHECK(hdr != NULL && hdr->flag && strcmp(hdr->suffix, "[SensorHDRCompanionFormat]") == 0);
  p = companion_of("HasSensorHDRCompanionFormat", photo, none);
  CHECK(p.hdr);
  // the names CMCapture logs
  CHECK(strcmp(ocf_companion_rule("FESCompanionFormats")->suffix, "[FESCompanionFormat]") == 0);
  CHECK(ocf_companion_rule("UltraHighResCompanionFormat") == NULL);   // not one CMCapture resolves there
  CHECK(ocf_key_bit("FESWidth") == OCF_HAS_FES_W && ocf_key_bit("SensorCropWidth") == 0);

  // The plug-in's way: one format per distinct set of compared keys, the named ones then the companions; every name resolves
  const struct ocf_params all[] = {
    photo, video30, full_fes30, fes60,
    companion_of("FESCompanionFormats", photo, fes_comp),
    companion_of("MidFrameSynchronizationOptimizedCompanionFormat", video30, none),
    companion_of("MidFrameSynchronizationOptimizedCompanionFormat", full_fes30, mid_comp),
    companion_of("ActionCameraCompanionFormat", fes60, action_comp),
    companion_of("FullBinSIFRCompanionFormat", photo, none),
    companion_of("DepthCompanionFormat", photo, depth_comp),
  };
  enum { NA = sizeof all / sizeof all[0] };
  struct ocf_format fs[NA];
  int n = 0;
  for (int i = 0; i < NA; i++) {
    struct ocf_format f;
    bool known = false;
    ocf_format_for(&all[i], &f);
    for (int k = 0; k < n && !known; k++) known = ocf_same(&fs[k], &f);
    if (!known) fs[n++] = f;
  }
  for (int i = 0; i < NA; i++) {
    int at = ocf_resolve(&all[i], fs, n);
    if (at < 0) printf("FAIL: companion %d resolves to none\n", i);
    CHECK(at >= 0);
  }
}

// The front stream: V54's front devices keep their named formats in their device info bases, and every device on the
// PortTypeFrontSuperWide port resolves its own against the one stream (numbers written out by hand).
static void front_devices(void)
{
  // FrontUltraWideCamera-DeviceInfoBase.plist and the session plist's own entry of "Front Ultra Wide Camera" (ProRes RAW)
  const struct ocf_params fuw_16x10_fes30 = { .sensor_w = 4896, .sensor_h = 4896, .fes = true, .fes_w = 2496, .fes_h = 2496, .max_fps = 30,
                                              .sifr = true, .sifr_bf = 2 };
  const struct ocf_params fuw_photo = { .sensor_w = 4896, .sensor_h = 4896, .fes = true, .fes_w = 4608, .fes_h = 4608, .sifr = true };
  const struct ocf_params fuw_binned30 = { .sensor_w = 2448, .sensor_h = 2448, .binned = true, .fes = true, .fes_w = 2448, .fes_h = 2448,
                                           .max_fps = 30, .sifr = true };
  const struct ocf_params fuw_raw30 = { .sensor_w = 4896, .sensor_h = 4896, .fes = true, .fes_w = 4224, .fes_h = 3024, .max_fps = 30,
                                        .sifr = true, .sifr_bf = 2 };
  // FrontVirtualCamera-DeviceInfoBase.plist ("Front Camera", the Camera app's front camera)
  const struct ocf_params fv_fes60 = { .sensor_w = 3072, .sensor_h = 4896, .fes = true, .fes_w = 1320, .fes_h = 2112, .max_fps = 60 };
  const struct ocf_params fv_photo = { .sensor_w = 4896, .sensor_h = 4896, .fes = true, .fes_w = 4032, .fes_h = 4032, .sifr = true };
  // FrontMetadataCamera-DeviceInfoBase.plist
  const struct ocf_params meta_binned30 = { .sensor_w = 2448, .sensor_h = 2448, .binned = true, .max_fps = 30, .sifr = true };
  const struct ocf_params *every[] = { &fuw_16x10_fes30, &fuw_photo, &fuw_binned30, &fuw_raw30, &fv_fes60, &fv_photo, &meta_binned30 };
  enum { NE = sizeof every / sizeof every[0] };
  struct ocf_format fs[NE], raw_only;
  for (int i = 0; i < NE; i++) ocf_format_for(every[i], &fs[i]);
  // 2026-11-23: the stream had the session plist's ProRes RAW formats only ("failed to resolve format 'Video-16x10-FES-30'",
  // and every format of "Front Camera")
  ocf_format_for(&fuw_raw30, &raw_only);
  CHECK(ocf_resolve(&fuw_16x10_fes30, &raw_only, 1) == -1 && ocf_resolve(&fv_fes60, &raw_only, 1) == -1);
  // the three devices' formats on the one stream: each name resolves to its own, "Photo" of each device to its own scaler size
  for (int i = 0; i < NE; i++) {
    int at = ocf_resolve(every[i], fs, NE);
    if (at != i) printf("FAIL: front format %d resolves to %d\n", i, at);
    CHECK(at == i);
  }
}

static void white_balance(void)
{
  // CMCapture reads each gain as an integer with 12 fraction bits; AVFoundation's gains are 1 and above
  CHECK(ocf_wb_gain(OCF_WB_GAIN_ONE) == 1.0);
  CHECK(ocf_wb_gain(2 * OCF_WB_GAIN_ONE + OCF_WB_GAIN_ONE / 2) == 2.5);
}

// An apply function that runs the bands last to first (each band must stand alone) and counts the calls.
static unsigned applied;
static void reverse_apply(size_t count, void *context, void (*work)(void *, size_t))
{
  applied++;
  for (size_t i = count; i-- > 0;) {
    work(context, i);
  }
}

// One windowed scale of a big frame, a sample at a time in one pass, in bands with the rows in runs and 16 samples at a
// time, and as the plug-in runs it (a quick job of at most 9 MP in one pass): the same bytes, and the nearest source
// pixel for each.
static void band_case(uint32_t fw, uint32_t fh, struct oneios_camera_window win, uint32_t w, uint32_t h, int kind)
{
  bool video = kind == 3;       // 3: NV12 into video range
  kind = kind == 3 ? 0 : kind;
  struct oneios_camera_frame f = { .width = fw, .height = fh, .stride = fw };
  size_t src_bytes = (size_t)fw * fh * 3 / 2, bpp = kind == 1 ? 2 : kind == 2 ? 4 : 1;
  size_t ys = ((size_t)w * bpp + 63) & ~(size_t)63, cs = ((size_t)w * (kind == 1 ? 2 : 1) + 63) & ~(size_t)63;
  size_t y_bytes = ys * h, c_bytes = kind == 2 ? 0 : cs * (h / 2);
  uint8_t *pic = malloc(src_bytes), *a = malloc(y_bytes + c_bytes + 1), *b = malloc(y_bytes + c_bytes + 1);
  uint8_t *c = malloc(y_bytes + c_bytes + 1);
  int ra, rb, rc;

  if (pic == NULL || a == NULL || b == NULL || c == NULL) {
    CHECK(0);
    free(pic), free(a), free(b), free(c);
    return;
  }
  for (size_t i = 0; i < src_bytes; i++) {
    pic[i] = (uint8_t)(i * 2654435761u >> 13);
  }
  memset(a, 0x5a, y_bytes + c_bytes + 1);
  memset(b, 0xa5, y_bytes + c_bytes + 1);
  memset(c, 0xc3, y_bytes + c_bytes + 1);
  oneios_camera_scale_set_apply(NULL, 1);
  oneios_camera_scale_set_runs(false);  // the one pass column by column, the bands in runs and blocks: the same bytes
  oneios_camera_scale_set_simd(false);
  ra = kind == 0 ? oneios_camera_scale_nv12_window(&f, pic, a, ys, a + y_bytes, cs, w, h, video, &win)
     : kind == 1 ? oneios_camera_scale_10bit_window(&f, pic, a, ys, a + y_bytes, cs, w, h, false, true, &win)
     : oneios_camera_scale_bgra_window(&f, pic, a, ys, w, h, &win);
  oneios_camera_scale_set_apply(reverse_apply, 8);
  oneios_camera_scale_set_runs(true);
  oneios_camera_scale_set_simd(true);
  oneios_camera_scale_set_one_pass(false);
  applied = 0;
  rb = kind == 0 ? oneios_camera_scale_nv12_window(&f, pic, b, ys, b + y_bytes, cs, w, h, video, &win)
     : kind == 1 ? oneios_camera_scale_10bit_window(&f, pic, b, ys, b + y_bytes, cs, w, h, false, true, &win)
     : oneios_camera_scale_bgra_window(&f, pic, b, ys, w, h, &win);
  CHECK(applied == 1);
  oneios_camera_scale_set_one_pass(true);
  applied = 0;
  rc = kind == 0 ? oneios_camera_scale_nv12_window(&f, pic, c, ys, c + y_bytes, cs, w, h, video, &win)
     : kind == 1 ? oneios_camera_scale_10bit_window(&f, pic, c, ys, c + y_bytes, cs, w, h, false, true, &win)
     : oneios_camera_scale_bgra_window(&f, pic, c, ys, w, h, &win);
  // rows 16 samples at a time (arm64) of at most 9 MP: one pass on this thread, no band
  CHECK(applied == (oneios_camera_scale_simd() && kind != 2 && (uint64_t)w * h <= 9u * 1024 * 1024 ? 0u : 1u));
  oneios_camera_scale_set_apply(NULL, 1);
  CHECK(ra == 0 && rb == 0 && rc == 0);
  for (uint32_t r = 0; r < h && ra == 0 && rc == 0; r++) {
    if (memcmp(a + r * ys, c + r * ys, (size_t)w * bpp) != 0) {
      CHECK(!"the one quick pass's luma row differs from the one pass a sample at a time");
      break;
    }
  }
  for (uint32_t r = 0; kind != 2 && r < h / 2 && ra == 0 && rc == 0; r++) {
    if (memcmp(a + y_bytes + r * cs, c + y_bytes + r * cs, (size_t)w * (kind == 1 ? 2 : 1)) != 0) {
      CHECK(!"the one quick pass's chroma row differs from the one pass a sample at a time");
      break;
    }
  }
  for (uint32_t r = 0; r < h && ra == 0 && rb == 0; r++) {
    if (memcmp(a + r * ys, b + r * ys, (size_t)w * bpp) != 0) {
      CHECK(!"a band's luma row differs from the one pass");
      break;
    }
  }
  for (uint32_t r = 0; kind != 2 && r < h / 2 && ra == 0 && rb == 0; r++) {
    if (memcmp(a + y_bytes + r * cs, b + y_bytes + r * cs, (size_t)w * (kind == 1 ? 2 : 1)) != 0) {
      CHECK(!"a band's chroma row differs from the one pass");
      break;
    }
  }
  if (kind == 0 && !video && ra == 0) {
    // the nearest source pixel: column x * win.w / w, row y * win.h / h of the window (and so for the CbCr pairs)
    for (uint32_t r = 0; r < h; r += 97) {
      for (uint32_t x = 0; x < w; x += 89) {
        uint32_t sx = win.x + (uint32_t)((uint64_t)x * win.w / w), sy = win.y + (uint32_t)((uint64_t)r * win.h / h);
        CHECK(a[r * ys + x] == pic[(size_t)sy * fw + sx]);
      }
    }
    for (uint32_t r = 0; r < h / 2; r += 61) {
      for (uint32_t x = 0; x < w / 2; x += 53) {
        uint32_t sx = win.x / 2 + (uint32_t)((uint64_t)x * (win.w / 2) / (w / 2));
        uint32_t sy = win.y / 2 + (uint32_t)((uint64_t)r * (win.h / 2) / (h / 2));
        CHECK(a[y_bytes + r * cs + 2 * x] == pic[(size_t)fw * fh + (size_t)sy * fw + 2 * sx]);
        CHECK(a[y_bytes + r * cs + 2 * x + 1] == pic[(size_t)fw * fh + (size_t)sy * fw + 2 * sx + 1]);
      }
    }
  }
  CHECK(b[y_bytes + c_bytes] == 0xa5 && c[y_bytes + c_bytes] == 0xc3);   // nothing written past the buffer
  free(pic);
  free(a);
  free(b);
  free(c);
}

// One scale with a tone (kind 0 '420f', 1 '420v', 2 'xf20', 3 'x420', 4 'x422'): the rows 16 samples at a time and a
// sample at a time give the same bytes, and each sample is the untoned one through the tone's rule.
static void tone_case(uint32_t fw, uint32_t fh, uint32_t w, uint32_t h, int kind, uint32_t gain, int dcb, int dcr,
    int dy)
{
  bool wide = kind >= 2, video = kind == 1 || kind >= 3, c422 = kind == 4;
  struct oneios_camera_frame f = { .width = fw, .height = fh, .stride = fw + 6 };
  struct oneios_camera_tone tone = { gain, dcb, dcr, dy };
  size_t src_bytes = (size_t)f.stride * fh * 3 / 2, bps = wide ? 2 : 1, ys = (size_t)w * bps + 10, cs = ys;
  uint32_t c_rows = c422 ? h : h / 2, c_units = w / 2;
  size_t y_bytes = ys * h, bytes = y_bytes + cs * c_rows;
  uint8_t *pic = malloc(src_bytes), *a = malloc(bytes + 1), *b = malloc(bytes + 1), *u = malloc(bytes + 1);
  int ra, rb, ru, bad = 0;

  if (pic == NULL || a == NULL || b == NULL || u == NULL) {
    CHECK(0);
    free(pic), free(a), free(b), free(u);
    return;
  }
  for (size_t i = 0; i < src_bytes; i++) {
    pic[i] = (uint8_t)((i * 2654435761u >> 11) ^ (i >> 3));
  }
  memset(a, 0x5a, bytes + 1), memset(b, 0xa5, bytes + 1), memset(u, 0x3c, bytes + 1);
  oneios_camera_scale_set_apply(NULL, 1);
  oneios_camera_scale_set_simd(true);
  ra = wide ? oneios_camera_scale_10bit_tone(&f, pic, a, ys, a + y_bytes, cs, w, h, c422, video, NULL, &tone)
            : oneios_camera_scale_nv12_tone(&f, pic, a, ys, a + y_bytes, cs, w, h, video, NULL, &tone);
  oneios_camera_scale_set_simd(false);
  rb = wide ? oneios_camera_scale_10bit_tone(&f, pic, b, ys, b + y_bytes, cs, w, h, c422, video, NULL, &tone)
            : oneios_camera_scale_nv12_tone(&f, pic, b, ys, b + y_bytes, cs, w, h, video, NULL, &tone);
  ru = wide ? oneios_camera_scale_10bit_tone(&f, pic, u, ys, u + y_bytes, cs, w, h, c422, video, NULL, NULL)
            : oneios_camera_scale_nv12_tone(&f, pic, u, ys, u + y_bytes, cs, w, h, video, NULL, NULL);
  oneios_camera_scale_set_simd(true);
  CHECK(ra == 0 && rb == 0 && ru == 0);
  for (uint32_t r = 0; r < h && !bad; r++) {
    bad = memcmp(a + r * ys, b + r * ys, (size_t)w * bps) != 0;
  }
  for (uint32_t r = 0; r < c_rows && !bad; r++) {
    bad = memcmp(a + y_bytes + r * cs, b + y_bytes + r * cs, (size_t)c_units * 2 * bps) != 0;
  }
  CHECK(!bad);    // 16 samples at a time: the bytes of a sample at a time
  for (uint32_t r = 0; r < h && !bad; r++) {
    for (uint32_t x = 0; x < w && !bad; x++) {
      if (!wide) {
        long s = u[r * ys + x], black = video ? 16 : 0;
        long e = black + dy + (((s > black ? s : black) - black) * (long)gain >> 12);

        bad = b[r * ys + x] != (e < 0 ? 0 : e > 255 ? 255 : e);
      } else {
        long s = (u[r * ys + 2 * x] | u[r * ys + 2 * x + 1] << 8) >> 6, black = video ? 64 : 0;
        long n = ((s > black ? s : black) - black) * (long)gain >> 6;
        long e = (black << 6) + dy * 256 + (n > 65535 ? 65535 : n);

        bad = (b[r * ys + 2 * x] | b[r * ys + 2 * x + 1] << 8) != (e < 0 ? 0 : e > 65535 ? 65535 : e);
      }
    }
  }
  CHECK(!bad);    // the luma above its black times the gain, plus its offset, clamped
  for (uint32_t r = 0; r < c_rows && !bad; r++) {
    for (uint32_t x = 0; x < c_units * 2 && !bad; x++) {
      int d = x & 1 ? dcr : dcb;

      if (!wide) {
        double e = 128 + floor((u[y_bytes + r * cs + x] - 128.0) * gain / 4096.0) + d;

        bad = b[y_bytes + r * cs + x] != (e < 0 ? 0 : e > 255 ? 255 : e);
      } else {
        double s = u[y_bytes + r * cs + 2 * x] | u[y_bytes + r * cs + 2 * x + 1] << 8;
        double e = 32768 + floor((s - 32768.0) * gain / 4096.0) + d * 256;

        bad = (b[y_bytes + r * cs + 2 * x] | b[y_bytes + r * cs + 2 * x + 1] << 8) != (e < 0 ? 0 : e > 65535 ? 65535 : e);
      }
    }
  }
  CHECK(!bad);    // the chroma about its middle times the gain, plus its offset, clamped
  CHECK(a[bytes] == 0x5a && b[bytes] == 0xa5 && u[bytes] == 0x3c);
  free(pic), free(a), free(b), free(u);
}

static void bands(void)
{
  // zm35's preview (an upscale), its photograph (4224 columns: past the old 4096-column map) and a 12 MP frame's preview
  band_case(1920, 1440, (struct oneios_camera_window){ 0, 32, 1920, 1374 }, 2304, 1650, 0);
  band_case(4080, 3060, (struct oneios_camera_window){ 0, 70, 4080, 2920 }, 4224, 3024, 0);
  band_case(4080, 3060, (struct oneios_camera_window){ 0, 68, 4080, 2922 }, 2304, 1650, 0);
  band_case(1920, 1080, (struct oneios_camera_window){ 0, 0, 1920, 1080 }, 1920, 1080, 0);
  band_case(1920, 1440, (struct oneios_camera_window){ 0, 180, 1920, 1080 }, 1920, 1080, 1);
  band_case(1920, 1440, (struct oneios_camera_window){ 240, 0, 1440, 1440 }, 1080, 1080, 2);
  // the runs (zm121's profile): the photo preview 16 to 15, the movie preview's widening in 10 bits, video range, a
  // photograph in 10 bits, and maps with runs too short to use (a 7.6 times crop, a 2.3 times reduction)
  band_case(1920, 1440, (struct oneios_camera_window){ 0, 0, 1920, 1440 }, 1800, 1350, 0);
  band_case(1920, 1440, (struct oneios_camera_window){ 0, 0, 1920, 1440 }, 1800, 1350, 3);
  band_case(1920, 1440, (struct oneios_camera_window){ 0, 32, 1920, 1374 }, 2152, 1540, 1);
  band_case(1920, 1440, (struct oneios_camera_window){ 0, 32, 1920, 1374 }, 2152, 1540, 3);
  band_case(4080, 3060, (struct oneios_camera_window){ 0, 0, 4080, 3060 }, 4032, 3024, 1);
  band_case(1920, 1440, (struct oneios_camera_window){ 834, 626, 250, 188 }, 1800, 1350, 0);
  band_case(4080, 3060, (struct oneios_camera_window){ 0, 0, 4080, 3060 }, 1800, 1350, 0);
  band_case(1922, 1442, (struct oneios_camera_window){ 2, 4, 1916, 1436 }, 1802, 1352, 0);
  // the blocks of 16 samples (zm125, zm127): a held picture's 1.7 times upscale in 8 and 10 bits, a 1.5, a 3.4 and a 5.3
  // times reduction (indices over 2 and 4 parts, and by the map), widths that are not whole blocks, a 1:1 10-bit row
  band_case(1920, 1440, (struct oneios_camera_window){ 404, 304, 1110, 832 }, 1800, 1350, 0);
  band_case(1920, 1440, (struct oneios_camera_window){ 404, 304, 1110, 832 }, 1800, 1350, 3);
  band_case(1920, 1440, (struct oneios_camera_window){ 336, 252, 1248, 936 }, 2152, 1540, 1);
  band_case(1920, 1440, (struct oneios_camera_window){ 0, 0, 1920, 1440 }, 1280, 960, 1);
  band_case(4080, 3060, (struct oneios_camera_window){ 0, 0, 4080, 3060 }, 1202, 902, 3);
  band_case(4080, 3060, (struct oneios_camera_window){ 0, 0, 4080, 3060 }, 1202, 902, 1);
  band_case(4080, 3060, (struct oneios_camera_window){ 0, 0, 4080, 3060 }, 770, 1362, 1);
  band_case(1930, 1090, (struct oneios_camera_window){ 0, 0, 1930, 1090 }, 1930, 1090, 1);
  band_case(1930, 1090, (struct oneios_camera_window){ 0, 0, 1930, 1090 }, 1930, 1090, 3);
  // a tone made with the scaling, every source value, each format: 1.5 stops up with offsets, half, the most
  for (int kind = 0; kind < 5; kind++) {
    tone_case(1920, 1440, 1800, 1350, kind, 6144, 3, -2, 0);
    tone_case(700, 520, 1210, 898, kind, 2048, -24, 24, 0);
    tone_case(640, 480, 640, 480, kind, 16384, 24, -24, 0);
    tone_case(1920, 1440, 560, 420, kind, 32767, -127, 127, 0);
    tone_case(260, 64, 262, 66, kind, 4097, 0, 0, 0);
    tone_case(64, 48, 14, 10, kind, 5000, 1, 1, 0);    // narrower than a block: a sample at a time
    // camera-lens43's luma offset: up and down, past both ends, alone
    tone_case(1920, 1440, 1800, 1350, kind, 2867, 2, -3, 14);
    tone_case(700, 520, 1210, 898, kind, 6000, 0, 0, -40);
    tone_case(640, 480, 640, 480, kind, 32767, 0, 0, 127);
    tone_case(1920, 1440, 560, 420, kind, 1024, 0, 0, -127);
    tone_case(260, 64, 262, 66, kind, 4096, 0, 0, 1);
    tone_case(64, 48, 14, 10, kind, 3000, 0, 0, -9);
  }
  // small outputs stay on the caller's thread; the band count follows the rows
  oneios_camera_scale_set_apply(reverse_apply, 8);
  CHECK(oneios_camera_scale_bands_for(640, 480) == 1);
  CHECK(oneios_camera_scale_bands_for(2304, 1650) == 8);
  CHECK(oneios_camera_scale_bands_for(8192, 256) == 4);
  oneios_camera_scale_set_apply(reverse_apply, 1);
  CHECK(oneios_camera_scale_bands_for(2304, 1650) == 1);
  oneios_camera_scale_set_apply(NULL, 8);
  CHECK(oneios_camera_scale_bands_for(2304, 1650) == 1);
  {
    // the page touch reads or writes back each page and leaves the bytes as they were
    uint8_t page[3 * 64 + 5];

    for (size_t i = 0; i < sizeof page; i++) {
      page[i] = (uint8_t)i;
    }
    oneios_camera_touch_pages(page, sizeof page, 64, true);
    oneios_camera_touch_pages(page, sizeof page, 64, false);
    oneios_camera_touch_pages(NULL, 10, 64, true);
    CHECK(page[0] == 0 && page[64] == 64 && page[sizeof page - 1] == (uint8_t)(sizeof page - 1));
  }
}

static void scalers(void)
{
  enum { W = 8, H = 4 };
  static uint8_t picture[W * H * 3 / 2];
  struct oneios_camera_frame h = { .width = W, .height = H, .stride = W };
  memset(picture, 255, W * H);                              // white luma
  memset(picture + W * H, 128, W * H / 2);                  // grey chroma
  picture[0] = 0;                                           // one black pixel
  // x420: 16-bit samples, the 10 bits at the top, video range
  static uint8_t y16[H][2 * W], c16[H][2 * W];
  CHECK(oneios_camera_scale_10bit(&h, picture, &y16[0][0], 2 * W, &c16[0][0], 2 * W, W, H, false) == 0);
  CHECK((y16[0][0] | y16[0][1] << 8) == 64 << 6);           // black: 64
  CHECK((y16[0][2] | y16[0][3] << 8) == 940 << 6);          // white: 940
  CHECK((c16[0][0] | c16[0][1] << 8) == (64 + 128 * 896 / 255) << 6);
  CHECK((c16[1][2] | c16[1][3] << 8) == (64 + 128 * 896 / 255) << 6);
  // x422: a chroma row for every luma row
  memset(c16, 0, sizeof c16);
  CHECK(oneios_camera_scale_10bit(&h, picture, &y16[0][0], 2 * W, &c16[0][0], 2 * W, W, H, true) == 0);
  CHECK((c16[H - 1][0] | c16[H - 1][1] << 8) == (64 + 128 * 896 / 255) << 6);
  CHECK(oneios_camera_scale_10bit(&h, picture, &y16[0][0], W, &c16[0][0], 2 * W, W, H, false) == -22);    // a stride too small
  // NV12 (420v levels) and BGRA, as before the move
  static uint8_t y8[H][W], c8[H / 2][W], bgra[H][4 * W];
  CHECK(oneios_camera_scale_nv12(&h, picture, &y8[0][0], W, &c8[0][0], W, W, H, true) == 0);
  CHECK(y8[0][0] == 16 && y8[0][1] == 235 && c8[0][0] == 16 + 128 * 224 / 255);
  CHECK(oneios_camera_scale_bgra(&h, picture, &bgra[0][0], 4 * W, W, H) == 0);
  CHECK(bgra[0][0] == 0 && bgra[0][4] == 255 && bgra[0][3] == 255);

  // xf20 / xf22: 10-bit full range (0..1023 in top 10 bits)
  memset(y16, 0, sizeof y16);
  memset(c16, 0, sizeof c16);
  CHECK(oneios_camera_scale_10bit_range(&h, picture, &y16[0][0], 2 * W, &c16[0][0], 2 * W, W, H, false, false) == 0);
  CHECK((y16[0][0] | y16[0][1] << 8) == 0);
  CHECK((y16[0][2] | y16[0][3] << 8) == 1023 << 6);
  CHECK((c16[0][0] | c16[0][1] << 8) == (128u * 1023u / 255u) << 6);
  CHECK(oneios_camera_scale_10bit_range(&h, picture, &y16[0][0], 2 * W, &c16[0][0], 2 * W, W, H, true, false) == 0);
  CHECK((c16[H - 1][0] | c16[H - 1][1] << 8) == (128u * 1023u / 255u) << 6);

  // 1:1 full-range fast path and DDA non-power-of-two scaling match exact integer formula
  enum { SW = 10, SH = 6, SS = 12, DW = 6, DH = 4 };
  static uint8_t src[SS * SH * 3 / 2], dst_y[DH][DW], dst_c[DH / 2][DW], dst_y1[SH][SW], dst_c1[SH / 2][SW];
  struct oneios_camera_frame hs = { .width = SW, .height = SH, .stride = SS };
  for (unsigned row = 0; row < SH; row++) {
    for (unsigned col = 0; col < SW; col++) src[row * SS + col] = (uint8_t)(row * 31 + col * 7);
  }
  for (unsigned row = 0; row < SH / 2; row++) {
    for (unsigned col = 0; col < SW; col++) src[(SH + row) * SS + col] = (uint8_t)(100 + row * 13 + col * 3);
  }
  CHECK(oneios_camera_scale_nv12(&hs, src, &dst_y1[0][0], SW, &dst_c1[0][0], SW, SW, SH, false) == 0);
  bool exact = true;
  for (unsigned row = 0; row < SH; row++) {
    if (memcmp(dst_y1[row], src + row * SS, SW) != 0) exact = false;
  }
  for (unsigned row = 0; row < SH / 2; row++) {
    if (memcmp(dst_c1[row], src + (SH + row) * SS, SW) != 0) exact = false;
  }
  CHECK(exact);
  CHECK(oneios_camera_scale_nv12(&hs, src, &dst_y[0][0], DW, &dst_c[0][0], DW, DW, DH, false) == 0);
  exact = true;
  for (unsigned row = 0; row < DH; row++) {
    for (unsigned col = 0; col < DW; col++) {
      if (dst_y[row][col] != src[(row * SH / DH) * SS + (col * SW / DW)]) exact = false;
    }
  }
  for (unsigned row = 0; row < DH / 2; row++) {
    for (unsigned col = 0; col < DW / 2; col++) {
      unsigned sy = row * (SH / 2) / (DH / 2), sx = col * (SW / 2) / (DW / 2);
      if (dst_c[row][2 * col] != src[(SH + sy) * SS + 2 * sx] || dst_c[row][2 * col + 1] != src[(SH + sy) * SS + 2 * sx + 1]) exact = false;
    }
  }
  CHECK(exact);

  // Null pointers and invalid source geometry are refused with -EINVAL
  struct oneios_camera_frame bad = { .width = 8, .height = 4, .stride = 4 };
  CHECK(oneios_camera_scale_nv12(NULL, picture, &y8[0][0], W, &c8[0][0], W, W, H, false) == -EINVAL);
  CHECK(oneios_camera_scale_nv12(&bad, picture, &y8[0][0], W, &c8[0][0], W, W, H, false) == -EINVAL);
  CHECK(oneios_camera_scale_nv12(&h, picture, NULL, W, &c8[0][0], W, W, H, false) == -EINVAL);
  CHECK(oneios_camera_scale_10bit_range(&bad, picture, &y16[0][0], 2 * W, &c16[0][0], 2 * W, W, H, false, false) == -EINVAL);
  CHECK(oneios_camera_scale_bgra(&bad, picture, &bgra[0][0], 4 * W, W, H) == -EINVAL);
}

struct fake_buf {
  int id;
  bool checked_out;
  bool in_use;
};

struct fake_pool {
  struct fake_buf bufs[16];
  unsigned count;
  unsigned cursor;
  unsigned releases;
};

static void *fake_create(void *ctx)
{
  struct fake_pool *p = ctx;
  for (unsigned i = 0; i < p->count; i++) {
    unsigned idx = (p->cursor + i) % p->count;
    if (!p->bufs[idx].checked_out) {
      p->bufs[idx].checked_out = true;
      p->cursor = (idx + 1) % p->count;
      return &p->bufs[idx];
    }
  }
  return NULL;
}

static bool fake_in_use(void *ctx, void *buf)
{
  (void)ctx;
  return ((struct fake_buf *)buf)->in_use;
}

static void fake_release(void *ctx, void *buf)
{
  struct fake_pool *p = ctx;
  struct fake_buf *b = buf;
  b->checked_out = false;
  p->releases++;
}

static void pool_lifecycle(void)
{
  static const struct ocp_ops ops = { fake_create, fake_in_use, fake_release };
  struct fake_pool p = { .count = 4 };
  for (unsigned i = 0; i < p.count; i++) p.bufs[i].id = (int)i;
  struct ocp_held held = { 0 };
  unsigned skipped = 0;

  // Buffers still marked IOSurfaceIsInUse are skipped and set aside so the pool yields an idle buffer.
  p.bufs[0].in_use = true;
  p.bufs[1].in_use = true;
  struct fake_buf *got = ocp_acquire(&held, &ops, &p, OCP_MAX_TRIES, &skipped);
  CHECK(got == &p.bufs[2] && skipped == 2);
  // The two in-use buffers that were set aside must have been released back to the pool.
  CHECK(!p.bufs[0].checked_out && !p.bufs[1].checked_out && p.bufs[2].checked_out);

  // Hold buf 2 (idle), buf 3 (in_use), and exhaust remaining buffers to verify eviction skips in-use slots.
  ocp_hold(&held, &ops, &p, got);
  p.bufs[0].in_use = true;
  p.bufs[1].in_use = true;
  p.bufs[2].in_use = true;
  p.bufs[3].in_use = true;
  skipped = 0;
  CHECK(ocp_acquire(&held, &ops, &p, OCP_MAX_TRIES, &skipped) == NULL);
  CHECK(held.slots[0] == &p.bufs[2] && p.bufs[2].checked_out);  // in-use held slot was NOT evicted

  // Once held buf 2 becomes idle while pool's others remain in_use, acquire evicts only the idle held slot.
  p.bufs[2].in_use = false;
  p.bufs[0].checked_out = true;
  p.bufs[1].checked_out = true;
  p.bufs[3].checked_out = true;
  got = ocp_acquire(&held, &ops, &p, OCP_MAX_TRIES, &skipped);
  CHECK(got == &p.bufs[2] && held.slots[0] == NULL);
  fake_release(&p, got);

  // ocp_release_all clears every held slot.
  p.bufs[0].checked_out = false;
  p.bufs[1].checked_out = false;
  p.bufs[0].in_use = false;
  p.bufs[1].in_use = false;
  ocp_hold(&held, &ops, &p, fake_create(&p));
  ocp_hold(&held, &ops, &p, fake_create(&p));
  ocp_release_all(&held, &ops, &p);
  CHECK(held.slots[0] == NULL && held.slots[1] == NULL && held.slots[2] == NULL);

  // A streaming output's pool is bounded at its MinimumBufferCount and the buffers the hub holds; a pool without a
  // count is not bounded.
  CHECK(ocp_pool_bound(6) == 6 + OCP_HELD && ocp_pool_bound(1) == 1 + OCP_HELD && ocp_pool_bound(0) == 0);

  // The Live Photo reserve (zm88): only beside a bounded pool, only while a staging node compresses the preview.
  CHECK(ocp_live_reserve(6, true) == OCP_LIVE_RESERVE && ocp_live_reserve(6, false) == 0 && ocp_live_reserve(0, true) == 0);
  {
    // The preview's pool at its bound (6 + 3 = 9 buffers: the fake pool never makes more) and a reserve of 4. A graph
    // that lags and keeps every buffer it got (zm52) gets 13 and then none: the reserve is a hard ceiling, not growth.
    struct fake_pool graph = { .count = ocp_pool_bound(6) }, reserve = { .count = ocp_live_reserve(6, true) };
    struct fake_buf *got13[13] = { NULL };
    struct ocp_held h = { 0 };
    bool from = true;
    unsigned sk = 0, from_graph = 0, from_reserve = 0;

    for (unsigned i = 0; i < 13; i++) {
      got13[i] = ocp_acquire_reserved(&h, &ops, &graph, &ops, &reserve, OCP_MAX_TRIES, &sk, &from);
      CHECK(got13[i] != NULL);
      if (got13[i] == NULL) break;
      if (from) from_reserve++; else from_graph++;
      CHECK(from == (i >= 9));  // the graph's pool first, the reserve only once it has none
    }
    CHECK(from_graph == 9 && from_reserve == OCP_LIVE_RESERVE);
    CHECK(ocp_acquire_reserved(&h, &ops, &graph, &ops, &reserve, OCP_MAX_TRIES, &sk, &from) == NULL && !from);
    // a reserve buffer the graph gave back is given again (no new one), and a graph buffer given back is preferred
    fake_release(&reserve, got13[10]);
    CHECK(ocp_acquire_reserved(&h, &ops, &graph, &ops, &reserve, OCP_MAX_TRIES, &sk, &from) == got13[10] && from);
    fake_release(&graph, got13[3]);
    fake_release(&reserve, got13[11]);
    CHECK(ocp_acquire_reserved(&h, &ops, &graph, &ops, &reserve, OCP_MAX_TRIES, &sk, &from) == got13[3] && !from);
    // without a reserve (rollback oneios-camera-live-reserve=0, or no Live Photo) the pool's bound alone
    CHECK(ocp_acquire_reserved(&h, &ops, &graph, NULL, NULL, OCP_MAX_TRIES, &sk, &from) == NULL && !from);
  }

  // Monotonic PTS: falls back to now_time on 0 and strictly increases on duplicate or backwards timestamps.
  uint64_t last = 0;
  CHECK(ocp_next_pts(0, 500, &last) == 500 && last == 500);
  CHECK(ocp_next_pts(500, 600, &last) == 501 && last == 501);
  CHECK(ocp_next_pts(400, 700, &last) == 502 && last == 502);
  CHECK(ocp_next_pts(900, 800, &last) == 900 && last == 900);
}

// ISPMotionData as CMCapture 24B156 reads it (FigMotionISPMotionDataFromCFData): version 0, one 40-byte entry, the
// frame's host time first, an identity quaternion (w first, Q30) and gravity (Q16) whose z (the last word) is 0.
static void isp_motion(void)
{
  unsigned char d[OCF_ISP_MOTION_SIZE];
  unsigned long long t = 0x0123456789abcdefull, got = 0;

  ocf_isp_motion_data(d, t);
  CHECK(OCF_ISP_MOTION_SIZE == 48);
  CHECK(ocf_isp_motion_count(d, sizeof(d)) == 1);
  CHECK(ocf_isp_motion_count(d, sizeof(d) - 1) == -1);
  for (int i = 7; i >= 0; i--) got = got << 8 | d[8 + i];
  CHECK(got == t);
  CHECK(d[8 + 12] == 0 && d[8 + 13] == 0 && d[8 + 14] == 0 && d[8 + 15] == 0x40); // w = 1 << 30
  CHECK(d[8 + 32] == 0 && d[8 + 33] == 0 && d[8 + 34] == 0xff && d[8 + 35] == 0xff); // gravity y = -1.0
  CHECK(d[8 + 36] == 0 && d[8 + 37] == 0 && d[8 + 38] == 0 && d[8 + 39] == 0);   // gravity z = 0
  d[0] = 1;
  CHECK(ocf_isp_motion_count(d, sizeof(d)) == -1);                                  // only version 0
}


// The exposure and readout iOS's motion code reads per frame (README "The movie's video stabilization"): estimated
// when the host gives none, from the header when it does, always within the frame interval.
static void motion_times(void)
{
  struct ocf_motion_times m;

  ocf_motion_times(30, 0, 0, 0, &m);                      // today's frames: no exposure, no line time
  CHECK(m.exposure_estimated && m.skew_estimated);
  CHECK(m.exposure_s > 0.01666 && m.exposure_s < 0.01667); // half of 1/30 s
  CHECK(m.skew_us == 25000);                                // three quarters of 33333 us
  ocf_motion_times(0, 0, 0, 0, &m);                         // no rate: 30
  CHECK(m.skew_us == 25000);
  ocf_motion_times(120, 0, 0, 0, &m);
  CHECK(m.skew_us == 6250 && m.exposure_s > 0.00416 && m.exposure_s < 0.00417);
  ocf_motion_times(10, 0, 0, 0, &m);                        // a slow rate: the readout at most 33 ms
  CHECK(m.skew_us == 33000 && m.exposure_s == 0.05);
  ocf_motion_times(30, 1000, 10000, 3000, &m);              // the host's: 1000 lines of 10 us, 3000 rows
  CHECK(!m.exposure_estimated && !m.skew_estimated);
  CHECK(m.exposure_s == 0.01 && m.skew_us == 30000);
  ocf_motion_times(30, 100000, 10000, 100000, &m);          // never longer than the frame interval
  CHECK(m.exposure_s > 0.0333 && m.exposure_s < 0.0334 && m.skew_us == 33333);
  ocf_motion_times(30, 1, 1, 1, &m);                        // never 0
  CHECK(m.exposure_s > 0 && m.skew_us == 1);
  // CMCapture's PTS offset from the readout: our rects start at row 0, so 0; no RawSensorHeight is its -12780
  CHECK(ocf_pts_offset_s(0, 0, 25000, 3024) == 0);
  CHECK(ocf_pts_offset_s(1512, 0, 25000, 3024) == 0.0125);
  CHECK(ocf_pts_offset_s(0, 0, 25000, 0) == -1);
}

/* The window an output reads (the cam6 boot: a 1920x1080 frame, format 34 2112x2112, CropRect 264,0 1584x2112, an
 * 884x1178 PrimaryScaler buffer) and a windowed copy. */
static void windows(void)
{
  struct oneios_camera_window w;

  /* the square format on the frame's centre 1080x1080 (x 420), the crop 3:4 inside it: 810x1080 at x 555 */
  CHECK(oneios_camera_frame_window(1920, 1080, 2112, 2112, 264, 0, 1584, 2112, 884, 1178, &w) == 0);
  CHECK(w.y <= 2 && w.h >= 1076 && w.y + w.h <= 1080 && (w.w == 810 || w.w == 808) && w.x >= 554 && w.x <= 556 && (w.x & 1) == 0);
  /* no crop, a 16:9 output of a 16:9 frame: the whole frame */
  CHECK(oneios_camera_frame_window(1920, 1080, 1920, 1080, 0, 0, 0, 0, 1280, 720, &w) == 0);
  CHECK(w.x == 0 && w.y == 0 && w.w == 1920 && w.h == 1080);
  /* no crop, a 4:3 output of a 16:9 frame: the centre 1440x1080 */
  CHECK(oneios_camera_frame_window(1920, 1080, 0, 0, 0, 0, 0, 0, 640, 480, &w) == 0);
  CHECK(w.x == 240 && w.y == 0 && w.w == 1440 && w.h == 1080);
  /* a crop rectangle past the format is clamped; a bad call refused */
  CHECK(oneios_camera_frame_window(1920, 1080, 1920, 1080, 1800, 900, 400, 400, 100, 100, &w) == 0);
  CHECK(w.x + w.w <= 1920 && w.y + w.h <= 1080 && w.w == w.h);
  CHECK(oneios_camera_frame_window(1920, 1080, 1920, 1080, 0, 0, 0, 0, 0, 10, &w) == -EINVAL);

  /* a windowed 1:1 copy reads the window's pixels and its CbCr */
  {
    enum { W = 8, H = 4 };
    uint8_t pic[W * H + W * H / 2], y[4 * 2], cbcr[4 * 1];
    struct oneios_camera_frame h = { .width = W, .height = H, .stride = W };
    struct oneios_camera_window win = { 2, 2, 4, 2 }, odd = { 1, 0, 4, 2 };

    for (int i = 0; i < W * H; i++) {
      pic[i] = (uint8_t)i;
    }
    for (int i = 0; i < W * H / 2; i++) {
      pic[W * H + i] = (uint8_t)(100 + i);
    }
    CHECK(oneios_camera_scale_nv12_window(&h, pic, y, 4, cbcr, 4, 4, 2, false, &win) == 0);
    CHECK(y[0] == 2 * W + 2 && y[3] == 2 * W + 5 && y[4] == 3 * W + 2);
    /* CbCr row 1 (luma row 2), bytes 2-5 */
    CHECK(cbcr[0] == 100 + W + 2 && cbcr[3] == 100 + W + 5);
    CHECK(oneios_camera_scale_nv12_window(&h, pic, y, 4, cbcr, 4, 4, 2, false, &odd) == -EINVAL);
  }
  {
    /* the stream's ZoomFactor: the middle 1/zoom of the window, same centre, even sides */
    struct oneios_camera_window z = { 240, 0, 1440, 1080 };

    oneios_camera_zoom_window(&z, 1.0);
    CHECK(z.x == 240 && z.y == 0 && z.w == 1440 && z.h == 1080);
    oneios_camera_zoom_window(&z, 2.0);
    CHECK(z.w == 720 && z.h == 540 && z.x == 600 && z.y == 270);
    z = (struct oneios_camera_window){ 0, 0, 1920, 1080 };
    oneios_camera_zoom_window(&z, 3.0);
    CHECK(z.w == 640 && z.h == 360 && z.x == 640 && z.y == 360);
    CHECK(z.x % 2 == 0 && z.y % 2 == 0);
    z = (struct oneios_camera_window){ 0, 0, 1920, 1080 };
    oneios_camera_zoom_window(&z, 100.0); /* clamped to 8 */
    CHECK(z.w == 240 && z.h == 134 && z.x == 840 && z.y == 472);
    oneios_camera_zoom_window(&z, 0.0 / 0.0);
    CHECK(z.w == 240);
    oneios_camera_zoom_window(NULL, 2.0);
  }
  {
    /* half a turn in place: rows and units reversed (front sensors at 270) */
    uint8_t p[3 * 6] = { 1, 2, 3, 4, 0, 0, 5, 6, 7, 8, 0, 0, 9, 10, 11, 12, 0, 0 };
    uint16_t c[2 * 4] = { 1, 2, 3, 4, 5, 6, 7, 8 }; /* 2 rows of 2 CbCr pairs */
    uint32_t q[3] = { 1, 2, 3 };

    CHECK(oneios_camera_turn180(p, 6, 4, 3, 1) == 0);
    CHECK(p[0] == 12 && p[3] == 9 && p[6] == 8 && p[7] == 7 && p[9] == 5 && p[12] == 4 && p[15] == 1);
    CHECK(p[4] == 0 && p[10] == 0 && p[16] == 0); /* the stride's padding is left */
    CHECK(oneios_camera_turn180((uint8_t *)c, 8, 2, 2, 4) == 0);
    CHECK(c[0] == 7 && c[1] == 8 && c[2] == 5 && c[3] == 6 && c[4] == 3 && c[6] == 1 && c[7] == 2);
    CHECK(oneios_camera_turn180((uint8_t *)q, 12, 3, 1, 4) == 0);
    CHECK(q[0] == 3 && q[1] == 2 && q[2] == 1);
    CHECK(oneios_camera_turn180(p, 3, 4, 3, 1) == -EINVAL);
    CHECK(oneios_camera_turn180(p, 6, 4, 3, 3) == -EINVAL);
  }
}

/* What the hub asks: the preview at about its own size, the photograph at the format's (zm31: 101 ms a frame scaling 12 MP) */
static void hub_asks(void)
{
  struct ocf_hub_asks a;

  /* zm31: format 19 (4096x2932 in the box), a 2304x1650 PrimaryScaler, the S25 Ultra's 4080x3060 camera */
  ocf_hub_asks(4928, 3528, 2304, 1650, 4080, 3060, 4096, 3072, &a);
  CHECK(a.full_w == 4080 && a.full_h == 2920);
  CHECK(a.preview_w == 2304 && a.preview_h == 1650);
  /* the camera unknown: the transport's box alone (as before) */
  ocf_hub_asks(4928, 3528, 2304, 1650, 0, 0, 4096, 3072, &a);
  CHECK(a.full_w == 4096 && a.full_h == 2932);
  /* the S24 Ultra's 1920x1080 transport: both asks the same shape in it, the same (no restart for a photograph) */
  ocf_hub_asks(4928, 3528, 2304, 1650, 1920, 1080, 1920, 1080, &a);
  CHECK(a.full_w == 1508 && a.full_h == 1080);
  CHECK(a.preview_w == 1508 && a.preview_h == 1080);
  /* no streamed output, or one larger than the format: the full picture */
  ocf_hub_asks(1920, 1080, 0, 0, 4080, 3060, 4096, 3072, &a);
  CHECK(a.preview_w == 1920 && a.preview_h == 1080 && a.full_w == 1920 && a.full_h == 1080);
  ocf_hub_asks(1920, 1080, 3840, 2160, 4080, 3060, 4096, 3072, &a);
  CHECK(a.preview_w == 1920 && a.preview_h == 1080);
  /* a video format: 1920x1080 for a 1920x1080 output, exact (the ISP gives it, the hub copies) */
  ocf_hub_asks(3840, 2160, 1920, 1080, 4080, 3060, 4096, 3072, &a);
  CHECK(a.full_w == 3840 && a.full_h == 2160 && a.preview_w == 1920 && a.preview_h == 1080);
  /* no size in the format: 1920x1080; odd and tiny sides: even, at least 16 */
  ocf_hub_asks(0, 0, 0, 0, 0, 0, 4096, 3072, &a);
  CHECK(a.full_w == 1920 && a.full_h == 1080);
  ocf_hub_asks(1921, 1081, 9, 7, 0, 0, 4096, 3072, &a);
  CHECK(a.full_w == 1920 && a.full_h == 1080 && a.preview_w == 16 && a.preview_h == 16);

  /* the photograph's frame: the first one of another size than the preview's, after the full picture is asked */
  CHECK(ocf_still_frame_ok(true, false, 0, 1920, 1440, 1920, 1440));
  CHECK(!ocf_still_frame_ok(false, false, 0, 4080, 3060, 1920, 1440));
  CHECK(!ocf_still_frame_ok(false, true, 1, 1920, 1440, 1920, 1440));
  CHECK(ocf_still_frame_ok(false, true, 2, 4080, 3060, 1920, 1440));
  CHECK(ocf_still_frame_ok(false, true, OCF_STILL_WAIT_FRAMES, 1920, 1440, 1920, 1440));
}

/* zm35-zm51: the Triple camera's secondaries (StreamingOutputsEnabled 0) got no frame, so the master carried none of their
 * metadata and BWBravoStreamSelector never switched to the telephoto. Each must reach the master at least every
 * OCF_SHARE_EVERY frames, in every share of frames CMCapture may set (one in 1 to 60, outputs on or off). */
/* PinholeCameraFocalLength (zm52: BWPreviewGyroStabilization.m:946 without it): the wide camera's 24 mm over a
 * 4224x3024 frame is about 2881 px, a lens 4.3 times as long 4.3 times that, and no size none. */
static void
pinhole(void)
{
  double wide = ocf_pinhole_focal_px(OCF_WIDE_EQUIV35_MM, 4224, 3024);

  CHECK(wide > 2875 && wide < 2887);
  CHECK(fabs(ocf_pinhole_focal_px(OCF_WIDE_EQUIV35_MM * 4.3, 4224, 3024) - 4.3 * wide) < 0.01);
  CHECK(ocf_pinhole_focal_px(OCF_WIDE_EQUIV35_MM, 0, 3024) == 0 && ocf_pinhole_focal_px(0, 4224, 3024) == 0);
  // zm188: each back lens's own field of view (VideoFieldOfView), not the wide's 78 for all: V54's base zooms
  // (ultra-wide 1, wide 1.7754, telephoto 7.63422) give the ultra-wide about 110 degrees and the telephoto about 21
  {
    double uw = ocf_lens_fov_deg(OCF_WIDE_FOV_DEG, 1 / 1.7754), tele = ocf_lens_fov_deg(OCF_WIDE_FOV_DEG, 7.63422 / 1.7754);

    CHECK(uw > 109.5 && uw < 111 && tele > 20.8 && tele < 21.8);
    CHECK(ocf_lens_fov_deg(OCF_WIDE_FOV_DEG, 1) == OCF_WIDE_FOV_DEG && ocf_lens_fov_deg(OCF_WIDE_FOV_DEG, 0) == OCF_WIDE_FOV_DEG &&
          ocf_lens_fov_deg(OCF_WIDE_FOV_DEG, -2) == OCF_WIDE_FOV_DEG && ocf_lens_fov_deg(OCF_WIDE_FOV_DEG, 1e6) == OCF_WIDE_FOV_DEG);
    CHECK(ocf_lens_fov_deg(0, 0.5) == 0 && ocf_lens_fov_deg(180, 0.5) == 0);
    // the ultra-wide's tangent is the wide's times its zoom (the base zooms' crops match the fields)
    CHECK(fabs(tan(uw / 2 * 3.14159265358979323846 / 180) - 1.7754 * tan(39 * 3.14159265358979323846 / 180)) < 1e-9);
  }
  // the front (no Quadra tuning in V54) says 0, so NRF asks its DefaultUBModeParameters; the back keeps 1
  CHECK(ocf_frame_quadra_binning(false) == 0 && ocf_frame_quadra_binning(true) == 1);
  // zm107: the front's landscape movie formats share the portrait 10x16 stream format; their crop turns, the portrait
  // ones, the squares and a crop that would not fit (the back's 2464x1764 FES) do not
  CHECK(ocf_crop_turns(1920, 1080, 1560, 2496, 2496, 2496));
  CHECK(ocf_crop_turns(1280, 720, 1560, 2496, 0, 0));
  CHECK(!ocf_crop_turns(1080, 1920, 1560, 2496, 2496, 2496));
  CHECK(!ocf_crop_turns(1920, 1080, 2496, 1560, 2496, 2496));
  CHECK(!ocf_crop_turns(1440, 1440, 1560, 2496, 2496, 2496));
  CHECK(!ocf_crop_turns(1920, 1080, 2496, 2496, 2496, 2496));
  CHECK(!ocf_crop_turns(1080, 1920, 2464, 1540, 2464, 1764));
  CHECK(!ocf_crop_turns(0, 0, 1560, 2496, 2496, 2496));
  // zm179: the front's square Video-FES-30 formats (1920x1920 1080p30, 3840x3840 UHD30) share it too: their crops are
  // made square (2496x2496 in the FES output, 4896x4896 on the sensor); oblong outputs, square crops and a long side
  // past the space are left
  CHECK(ocf_crop_squares(1920, 1920, 1560, 2496, 2496, 2496));
  CHECK(ocf_crop_squares(1920, 1920, 3060, 4896, 4896, 4896));
  CHECK(ocf_crop_squares(1280, 1280, 2496, 1560, 0, 0));
  CHECK(!ocf_crop_squares(1920, 1080, 1560, 2496, 2496, 2496));
  CHECK(!ocf_crop_squares(1080, 1920, 1560, 2496, 2496, 2496));
  CHECK(!ocf_crop_squares(1920, 1920, 2496, 2496, 2496, 2496));
  CHECK(!ocf_crop_squares(1920, 1920, 1540, 2464, 2464, 1764));
  CHECK(!ocf_crop_squares(0, 0, 1560, 2496, 2496, 2496));
  // zm181: CMCapture drops a device format wider than its stream format's FES crop; the shared portrait crops of the
  // front's square FES outputs open to the output (1920x1920 and 3840x3840 then fit); the back's oblong FES output,
  // square crops and a crop past the output are left
  CHECK(ocf_fes_crop_opens(2496, 2496, 1560, 2496));
  CHECK(ocf_fes_crop_opens(2496, 2496, 2496, 1560));
  CHECK(ocf_fes_crop_opens(4608, 4608, 2880, 4608));
  CHECK(!ocf_fes_crop_opens(2464, 1764, 2464, 1540));
  CHECK(!ocf_fes_crop_opens(2496, 2496, 2496, 2496));
  CHECK(!ocf_fes_crop_opens(2496, 2496, 1560, 2600));
  CHECK(!ocf_fes_crop_opens(0, 0, 1560, 2496));
  // zm182: the front video's 2112x1320 PrimaryScaler in its square 2112x2112 buffer fills that part; a square output,
  // an output as large as its buffer, an oblong buffer (the back's) and an output past the buffer keep the buffer
  {
    int w = 0, h = 0;
    CHECK(ocf_output_region(2112, 2112, 2112, 1320, &w, &h) && w == 2112 && h == 1320);
    CHECK(ocf_output_region(2112, 2112, 1188, 2112, &w, &h) && w == 1188 && h == 2112);
    CHECK(ocf_output_region(2112, 2112, 1321, 743, &w, &h) && w == 1320 && h == 742);
    CHECK(!ocf_output_region(2112, 2112, 2112, 2112, &w, &h) && w == 2112 && h == 2112);
    CHECK(!ocf_output_region(2152, 1540, 1920, 1080, &w, &h) && w == 2152 && h == 1540);
    CHECK(!ocf_output_region(2112, 2112, 2400, 1320, &w, &h) && w == 2112 && h == 2112);
    CHECK(!ocf_output_region(2112, 2112, 0, 0, &w, &h) && w == 2112 && h == 2112);
  }
  // zm184 (camera-lens63): the region engaged, the front video's viewfinder stayed black and its movie regressed (a
  // green band over the left quarter), so it is off by default: off, the front video's 2112x1320 in 2112x2112 (and
  // every other output) is filled whole, as in camera-lens60; on (oneios-camera-output-region=1), the region; no
  // configured size keeps the buffer either way
  {
    int w = 0, h = 0;
    CHECK(!ocf_output_fill(false, 2112, 2112, 2112, 1320, &w, &h) && w == 2112 && h == 2112);
    CHECK(!ocf_output_fill(false, 2112, 2112, 1188, 2112, &w, &h) && w == 2112 && h == 2112);
    CHECK(!ocf_output_fill(false, 2152, 1540, 1920, 1080, &w, &h) && w == 2152 && h == 1540);
    CHECK(ocf_output_fill(true, 2112, 2112, 2112, 1320, &w, &h) && w == 2112 && h == 1320);
    CHECK(!ocf_output_fill(true, 2112, 2112, 0, 0, &w, &h) && w == 2112 && h == 2112);
    CHECK(!ocf_output_fill(true, 2152, 1540, 1920, 1080, &w, &h) && w == 2152 && h == 1540);
  }
}

/* zm55: the telephoto's frames were the HAL's whole 1x picture while the wide was the master (preview registration
 * failed, BWAdaptiveCorrectionPreviewRegistration.m:1463, 1.5 a second): each lens shows the HAL's picture at its own
 * field. Wide master at 1x: the telephoto crops 4.3, the ultra-wide places at 1/1.78; the HAL's 4.3x: the telephoto
 * whole, the wide placed at 1/4.3; the ultra-wide's 0.60 against 0.563 is whole; no field, whole. */
static void
lens_places(void)
{
  double tele = 7.63422 / 1.7754, uw = 1 / 1.7754;

  CHECK(ocf_lens_place(1, 1) == 1);
  CHECK(fabs(ocf_lens_place(1, tele) - 1 / tele) < 1e-9 && ocf_lens_place(1, tele) < 0.24);
  CHECK(fabs(ocf_lens_place(1, uw) - 1.7754) < 1e-9);
  CHECK(ocf_lens_place(tele, tele) == 1 && fabs(ocf_lens_place(tele, 1) - tele) < 1e-9);
  CHECK(ocf_lens_place(0.6, uw) == 1 && ocf_lens_place(0.6, 1) < 0.61);
  CHECK(ocf_lens_place(0, tele) == 1 && ocf_lens_place(2, 0) == 1);
}

static void
member_shares(void)
{
  for (uint64_t t = 0; t < 100; t++) {
    CHECK(ocf_member_do(true, true, 15, t, true) == OCF_MEMBER_GIVE);
    CHECK(ocf_member_do(false, true, 1, t, false) == OCF_MEMBER_NONE);   /* the rollback: zm34's hub */
  }
  CHECK(ocf_member_do(false, false, 10, 20, true) == OCF_MEMBER_GIVE && ocf_member_do(false, false, 10, 25, true) == OCF_MEMBER_SHARE);
  CHECK(ocf_member_do(false, false, 10, 21, true) == OCF_MEMBER_NONE && ocf_member_do(false, true, 10, 20, true) == OCF_MEMBER_SHARE);
  for (unsigned every = 1; every <= 60; every++) {
    for (int off = 0; off <= 1; off++) {
      uint64_t last = 0, gap = 0;

      for (uint64_t t = 1; t < 400; t++) {
        if (ocf_member_do(false, off, every, t, true) != OCF_MEMBER_NONE) {
          gap = t - last > gap ? t - last : gap;
          last = t;
        }
      }
      CHECK(gap >= 1 && gap <= OCF_SHARE_EVERY);
    }
  }
}

/* Two cameras at once: which Start makes the front the second camera, and when the second camera is given up. */
static void
second_camera(void)
{
  const uint64_t s = 1000000000ull;

  /* Telegram's video message on the S25 Ultra: the back starts, then the front: the front joins as the second camera */
  CHECK(ocf_second_how(true, false, true, true, true, false) == OCF_SECOND_JOIN);
  /* the front first, then the back: the back takes the hub, the front's streams become the second camera's */
  CHECK(ocf_second_how(true, false, true, false, false, true) == OCF_SECOND_SWAP);
  /* no second camera on this phone, or it failed in this session, or no stream of the hub's is wanted: as before */
  CHECK(ocf_second_how(false, false, true, true, true, false) == OCF_SECOND_NO);
  CHECK(ocf_second_how(true, true, true, true, true, false) == OCF_SECOND_NO);
  CHECK(ocf_second_how(true, false, false, true, true, false) == OCF_SECOND_NO);
  /* the hub on a back camera that is not the wide one (a phone whose lenses are cameras of their own): not a pair */
  CHECK(ocf_second_how(true, false, true, true, false, false) == OCF_SECOND_NO);
  CHECK(ocf_second_how(true, false, true, false, true, false) == OCF_SECOND_NO);       /* two back streams: members */
  /* not asked yet: never late; asked: the first frame within OCF_SECOND_FIRST_NS, then one every OCF_SECOND_STALL_NS */
  CHECK(!ocf_second_late(0, 0, 100 * s));
  CHECK(!ocf_second_late(10 * s, 0, 10 * s + OCF_SECOND_FIRST_NS) && ocf_second_late(10 * s, 0, 10 * s + OCF_SECOND_FIRST_NS + 1));
  CHECK(!ocf_second_late(10 * s, 11 * s, 11 * s + OCF_SECOND_STALL_NS) && ocf_second_late(10 * s, 11 * s, 11 * s + OCF_SECOND_STALL_NS + 1));
  /* asked again (a new hub): a frame from before the ask does not count */
  CHECK(!ocf_second_late(20 * s, 11 * s, 21 * s) && ocf_second_late(20 * s, 11 * s, 20 * s + OCF_SECOND_FIRST_NS + 1));
  CHECK(!ocf_second_late(10 * s, 0, 9 * s));    /* a clock read before the ask */
}

/* A multi-camera session's stream of the camera the phone does not run (tg1: Telegram's video message). */
static void
dark_streams(void)
{
  uint64_t given = 0, in_second = 0;

  /* a member not given back is wanted by its graph: tg1's back stream; not a flip's old stream (given back first) */
  CHECK(ocf_dark_keeps(true, false) && !ocf_dark_keeps(true, true));
  CHECK(!ocf_dark_keeps(false, false) && !ocf_dark_keeps(false, true));      /* oneios-camera-multicam-dark=0 */
  /* the front keeps or takes the camera, whichever Start comes first (tg1: the back's, then the front's) */
  CHECK(ocf_dark_takes(true, false) && !ocf_dark_takes(false, true));
  CHECK(ocf_dark_takes(false, false) && ocf_dark_takes(true, true));        /* never asked: one camera, one hub */
  /* each of the first frames (a node that holds frames passes the configuration on with them), then one in fifteen */
  for (uint64_t tick = 100; tick < 100 + OCF_DARK_FIRST; tick++) {
    CHECK(ocf_dark_due(given, tick, OCF_DARK_EVERY));
    given++;
  }
  for (uint64_t tick = 200; tick < 230; tick++) {
    if (ocf_dark_due(given, tick, OCF_DARK_EVERY)) {
      given++;
      in_second++;
    }
  }
  CHECK(in_second == 2);    /* ticks 210 and 225: two black frames a second at 30 fps */
  for (uint64_t tick = 0; tick < 30; tick++) {
    CHECK(ocf_dark_due(OCF_DARK_FIRST, tick, 0) && ocf_dark_due(OCF_DARK_FIRST, tick, 1));
    CHECK(ocf_dark_due(OCF_DARK_FIRST, tick, 30) == (tick == 0));
  }
}

static void
still_plans(void)
{
  struct ocf_still_frame f[OCF_STILL_FRAMES_MAX];
  const bool streaming[3] = { false, false, true };
  const int32_t exposure[3] = { 0, 2, -1 };

  /* no bracket: one untagged frame on StillImage, as before */
  CHECK(ocf_still_plan(false, false, 0, NULL, NULL, NULL, f, OCF_STILL_FRAMES_MAX) == 1);
  CHECK(f[0].sequence == -1 && !f[0].pre_bracket && !f[0].on_streaming);
  /* zm34's request: a pre-bracket frame on the streaming outputs (number 0), the bracket numbered from 1 */
  CHECK(ocf_still_plan(true, true, 3, streaming, exposure, NULL, f, OCF_STILL_FRAMES_MAX) == 4);
  CHECK(f[0].sequence == 0 && f[0].pre_bracket && f[0].on_streaming);
  CHECK(f[1].sequence == 1 && !f[1].pre_bracket && !f[1].on_streaming && f[1].exposure == 0);
  CHECK(f[2].sequence == 2 && f[2].exposure == 2);
  CHECK(f[3].sequence == 3 && f[3].on_streaming);
  /* a bracket alone; more frames than room: cut at the room */
  CHECK(ocf_still_plan(false, false, 2, NULL, NULL, NULL, f, OCF_STILL_FRAMES_MAX) == 2 && f[0].sequence == 1 && !f[0].pre_bracket);
  CHECK(ocf_still_plan(true, false, 3, streaming, exposure, NULL, f, 2) == 2 && f[1].sequence == 1);
  CHECK(ocf_still_plan(true, false, 0, NULL, NULL, NULL, f, 0) == 0);
}

/* Smart HDR's EV- frame: the bracket's last StillImage frame when CMCapture asked none; the slot takes only its kind. */
static void
still_evm(void)
{
  struct ocf_still_frame f[OCF_STILL_FRAMES_MAX];
  const bool streaming[5] = { false, false, false, false, false }, last_streaming[3] = { false, false, true };
  const int32_t types[5] = { 0, 0, 0, 0, 0 }, asked[3] = { 0, -1000, 0 };
  unsigned n;

  /* zm57: a pre-bracket frame on the streaming outputs and four EV0 frames: the fourth becomes the EV- one */
  n = ocf_still_plan(true, true, 4, streaming, types, NULL, f, OCF_STILL_FRAMES_MAX);
  CHECK(n == 5 && f[4].bias_milli == 0);
  CHECK(ocf_still_evm(f, n, OCF_EVM_BIAS_DEFAULT) == 4 && f[4].bias_milli == -2000 && f[4].sequence == 4);
  CHECK(f[0].bias_milli == 0 && f[1].bias_milli == 0 && f[3].bias_milli == 0);
  CHECK(ocf_still_evm(f, n, OCF_EVM_BIAS_DEFAULT) == -1);      /* one there now */
  /* CMCapture's own EV- frame (MainExposureBias): kept, none added */
  n = ocf_still_plan(false, false, 3, NULL, NULL, asked, f, OCF_STILL_FRAMES_MAX);
  CHECK(n == 3 && f[1].bias_milli == -1000 && ocf_still_evm(f, n, -2000) == -1 && f[2].bias_milli == 0);
  /* the last frame shown in the preview: the one before it */
  n = ocf_still_plan(false, false, 3, last_streaming, NULL, NULL, f, OCF_STILL_FRAMES_MAX);
  CHECK(ocf_still_evm(f, n, -2000) == 1 && f[1].bias_milli == -2000 && f[2].bias_milli == 0);
  /* one frame, no bracket, no bias, no plan: none */
  n = ocf_still_plan(false, false, 1, NULL, NULL, NULL, f, OCF_STILL_FRAMES_MAX);
  CHECK(ocf_still_evm(f, n, -2000) == -1);
  n = ocf_still_plan(false, false, 0, NULL, NULL, NULL, f, OCF_STILL_FRAMES_MAX);
  CHECK(ocf_still_evm(f, n, -2000) == -1);
  n = ocf_still_plan(false, false, 3, NULL, NULL, NULL, f, OCF_STILL_FRAMES_MAX);
  CHECK(ocf_still_evm(f, n, 0) == -1 && ocf_still_evm(NULL, n, -2000) == -1);

  CHECK(ocf_still_take(0, 0, 0, OCF_EVM_WAIT_FRAMES) == OCF_STILL_TAKE);
  CHECK(ocf_still_take(0, -2000, 99, OCF_EVM_WAIT_FRAMES) == OCF_STILL_WAIT);   /* a dark frame never in an EV0 slot */
  CHECK(ocf_still_take(-2000, -2000, 0, OCF_EVM_WAIT_FRAMES) == OCF_STILL_TAKE);
  CHECK(ocf_still_take(-2000, -1000, 3, OCF_EVM_WAIT_FRAMES) == OCF_STILL_TAKE);
  CHECK(ocf_still_take(-2000, 0, OCF_EVM_WAIT_FRAMES - 1, OCF_EVM_WAIT_FRAMES) == OCF_STILL_WAIT);
  CHECK(ocf_still_take(-2000, 0, OCF_EVM_WAIT_FRAMES, OCF_EVM_WAIT_FRAMES) == OCF_STILL_TAKE_UNCONFIRMED);
  CHECK(ocf_still_take(-2000, 1000, 0, OCF_EVM_WAIT_FRAMES) == OCF_STILL_WAIT);
  CHECK(ocf_still_take(1000, 1000, 0, OCF_EVM_WAIT_FRAMES) == OCF_STILL_TAKE);
}

static unsigned
u16_at(const uint8_t *p, size_t i)
{
  return p[2 * i] | (unsigned)p[2 * i + 1] << 8;
}

/* The photograph's input frames' mean (zm78: which stage darkens the photograph), on an NV12 picture */
// camera-lens50 (zm168-zm169: every photograph lost, NRF's fusion err -73367 at FusionRemixStage's line 1924): the
// photograph's EV- frame through the plug-in's still path, as on the phone (hub_still: ocf_nv12_mean of the HAL's EV0
// and EV- stills, ocf_evm_level and ocf_evm_tone_gain of the levelled mean; deliver_locked: the EV- still scaled into
// CMCapture's 4032x3024-like 'xf20' buffer with the level as the scaler's tone). The HAL's EV- frame at the EV0 / EV-
// mean Y ratios of the boots (zm164 kept 2.23-2.31, zm169 lost 2.32, zm168 lost 2.40-2.45): after the level every row's
// mean Y is the EV0 row's over 2 (NRF's _getRelativeBrightness at -2 EV for a gamma-2 frame: the square root of the
// exposure x gain ratio 4) within 3%, where as the HAL gave it every row was 10-18% darker; the LTM gain the bias's 4.
static void
still_evm_level(void)
{
  enum { FW = 408, FH = 306, W = 400, H = 300 };
  static uint8_t ev0[FW * FH * 3 / 2], evm[FW * FH * 3 / 2];
  static uint8_t out[W * 2 * H + W * 2 * H / 2], raw[W * 2 * H + W * 2 * H / 2];
  const double ratios[] = { 2.23, 2.31, 2.32, 2.40, 2.45 };
  struct oneios_camera_frame f = { .width = FW, .height = FH, .stride = FW };

  CHECK(ocf_evm_level(79, 34, 0) == 1.0 && ocf_evm_level(79, 3, -2000) == 1.0);   // EV0, or no usable means
  CHECK(fabs(ocf_evm_level(79, 34, -2000) - 79.0 / 34.0 / 2.0) < 1e-9);          // zm169's: 1.162
  CHECK(ocf_evm_level(200, 20, -2000) == 2.0 && ocf_evm_level(20, 200, -2000) == 0.5);
  CHECK(ocf_evm_levelled_y(34, 79.0 / 34.0 / 2.0) == 40 && ocf_evm_levelled_y(200, 2.0) == 255);
  for (size_t n = 0; n < sizeof(ratios) / sizeof(ratios[0]); n++) {
    double r = ratios[n], g, gain;
    unsigned m0[OCF_MEANS], m1[OCF_MEANS], worst_raw = 0, worst = 0;
    bool measured = false;

    // a scene: a brightness by rows (a lamp's band, a wall, a dark floor) and across, its colour by rows
    for (uint32_t y = 0; y < FH; y++) {
      for (uint32_t x = 0; x < FW; x++) {
        double v = 40 + 150.0 * y / FH + 40.0 * x / FW + (y > FH / 3 && y < FH / 2 ? 30 : 0);

        ev0[y * FW + x] = (uint8_t)(v > 245 ? 245 : v);
        evm[y * FW + x] = (uint8_t)lround(ev0[y * FW + x] / r);
      }
    }
    for (uint32_t y = 0; y < FH / 2; y++) {
      for (uint32_t x = 0; x < FW; x += 2) {
        int cb = 128 - 30 + (int)(60 * y / (FH / 2)), cr = 128 + 20 - (int)(40 * x / FW);

        ev0[FW * FH + y * FW + x] = (uint8_t)cb, ev0[FW * FH + y * FW + x + 1] = (uint8_t)cr;
        evm[FW * FH + y * FW + x] = (uint8_t)lround(128 + (cb - 128) / r);
        evm[FW * FH + y * FW + x + 1] = (uint8_t)lround(128 + (cr - 128) / r);
      }
    }
    CHECK(ocf_nv12_mean(ev0, sizeof(ev0), FW, FH, FW, m0) && ocf_nv12_mean(evm, sizeof(evm), FW, FH, FW, m1));
    g = ocf_evm_level(m0[0], m1[0], -2000);
    gain = ocf_evm_tone_gain(m0[0], ocf_evm_levelled_y(m1[0], g), -2000, &measured);
    CHECK(measured && fabs(gain - 4.0) < 0.25);
    CHECK(fabs(g - r / 2) < 0.03);
    // deliver_locked's scale of the still: untoned (as before) and with the level
    struct oneios_camera_tone tone = { (uint32_t)lround(4096.0 * g), 0, 0, 0 };

    CHECK(oneios_camera_scale_10bit_tone(&f, evm, raw, W * 2, raw + W * 2 * H, W * 2, W, H, false, false, NULL, NULL) == 0);
    CHECK(oneios_camera_scale_10bit_tone(&f, evm, out, W * 2, out + W * 2 * H, W * 2, W, H, false, false, NULL, &tone) == 0);
    for (uint32_t y = 0; y < H; y++) {
      uint32_t sy = (uint32_t)((uint64_t)y * FH / H);
      double want = 0, have = 0, have_raw = 0;

      for (uint32_t x = 0; x < W; x++) {
        uint32_t sx = (uint32_t)((uint64_t)x * FW / W);

        want += ev0[sy * FW + sx] / 2.0;
        have += (out[y * W * 2 + 2 * x] | out[y * W * 2 + 2 * x + 1] << 8) / 256.0;
        have_raw += (raw[y * W * 2 + 2 * x] | raw[y * W * 2 + 2 * x + 1] << 8) / 256.0;
      }
      unsigned off = (unsigned)lround(fabs(have / want - 1) * 1000), off_raw = (unsigned)lround(fabs(have_raw / want - 1) * 1000);

      worst = off > worst ? off : worst, worst_raw = off_raw > worst_raw ? off_raw : worst_raw;
    }
    if (getenv("REPLAY_DEBUG") != NULL) {
      printf("evm level: ratio %.2f: means %u / %u, level %.3f, LTM x%.2f; rows off at most %.1f%% (as the HAL gave it "
             "%.1f%%)\n", r, m0[0], m1[0], g, gain, worst / 10.0, worst_raw / 10.0);
    }
    CHECK(worst <= 30);                     // within 3% of the EV0 row over 2
    CHECK(worst_raw >= 90);                 // the HAL's own: every row 9% or more darker
    // the chroma about its middle by the same gain: a coloured row's Cb as far from 128 as the EV0's over 2
    double c0 = 0, c1 = 0;

    for (uint32_t x = 0; x < W / 2; x++) {
      c0 += (ev0[FW * FH + 10 * FW + 2 * (x * FW / W)] - 128) / 2.0;
      c1 += ((out[W * 2 * H + 10 * W * 2 + 4 * x] | out[W * 2 * H + 10 * W * 2 + 4 * x + 1] << 8) / 256.0) - 128;
    }
    CHECK(fabs(c1 / c0 - 1) < 0.06);
  }
}

static void
nv12_mean(void)
{
  enum { W = 96, H = 64, STRIDE = 128 };
  static uint8_t pic[STRIDE * H + STRIDE * H / 2];
  unsigned m[OCF_MEANS] = { 9, 9, 9, 9, 9, 9 };

  memset(pic, 0, sizeof(pic));
  for (unsigned y = 0; y < H; y++) {
    memset(pic + STRIDE * y, y < H / 2 ? 20 : 60, W); /* top half 20, bottom half 60: mean 40 */
  }
  for (unsigned y = 0; y < H / 2; y++) {
    for (unsigned x = 0; x < W; x += 2) {
      pic[STRIDE * H + STRIDE * y + x] = 100;     /* Cb */
      pic[STRIDE * H + STRIDE * y + x + 1] = 150; /* Cr */
    }
  }
  CHECK(ocf_nv12_mean(pic, sizeof(pic), W, H, STRIDE, m) && m[0] == 40 && m[1] == 100 && m[2] == 150);
  CHECK(m[3] == 0 && m[4] == 0 && m[5] == 0); /* no bright sample */
  /* the padding past the width is never read */
  memset(pic + W, 255, STRIDE - W);
  CHECK(ocf_nv12_mean(pic, sizeof(pic), W, H, STRIDE, m) && m[0] == 40);
  /* a lamp: rows 8 to 15, columns 0 to 15 at Y 200, its chroma (rows 4 to 7) Cb 90 Cr 170; sampled at rows 8 and 12,
   * columns 0, 2, ... 14: 16 bright samples, the whole picture's chroma moved by them */
  for (unsigned y = 8; y < 16; y++) {
    memset(pic + STRIDE * y, 200, 16);
  }
  for (unsigned y = 4; y < 8; y++) {
    for (unsigned x = 0; x < 16; x += 2) {
      pic[STRIDE * H + STRIDE * y + x] = 90;
      pic[STRIDE * H + STRIDE * y + x + 1] = 170;
    }
  }
  CHECK(ocf_nv12_mean(pic, sizeof(pic), W, H, STRIDE, m));
  CHECK(m[3] == 16 && m[4] == 90 && m[5] == 170);
  /* 768 samples: 16 at 200 among the top's 384 at 20; the 16 chroma samples of chroma rows 4 and 6 at Cb 90 Cr 170 */
  CHECK(m[0] == (16 * 200 + 368 * 20 + 384 * 60) / 768 && m[1] == (16 * 90 + 752 * 100) / 768);
  CHECK(m[2] == (16 * 170 + 752 * 150) / 768);
  CHECK(!ocf_nv12_mean(pic, sizeof(pic) - 1, W, H, STRIDE, m) && !ocf_nv12_mean(NULL, 99, 2, 2, 2, m));
  CHECK(!ocf_nv12_mean(pic, sizeof(pic), W, H, W - 1, m) && !ocf_nv12_mean(pic, sizeof(pic), 1, 1, 1, m));
}

/* The neutral LTM metadata, as NRFV4's _getLTMCurvesFromMetadataWithKeys and the _getLTM_* readers take it. */
static void
neutral_ltm(void)
{
  static uint8_t blob[OCF_LTM_BYTES];
  uint8_t curve[OCF_TONE_CURVE_BYTES];
  float avg[OCF_AVERAGE_LTM_POINTS];
  size_t n = ocf_ltm_neutral(blob, sizeof(blob), 4032, 3024);

  CHECK(n == OCF_LTM_BYTES && n <= 0x1b018);                     /* NRF copies at most 0x1b018 bytes */
  CHECK(u16_at(blob, 0) == 4 && u16_at(blob, 1) == 16 && u16_at(blob, 2) == 12);
  CHECK(u16_at(blob, 3) == 16 * 66 && u16_at(blob, 4) == 66);   /* bytes a row of curves, a curve */
  CHECK(u16_at(blob, 5) == 0 && u16_at(blob, 6) == 0 && u16_at(blob, 7) == 0 && u16_at(blob, 8) == 0);
  CHECK(u16_at(blob, 9) == 252 && u16_at(blob, 10) == 252 && u16_at(blob, 11) == 33);
  /* CMCapture's v4 size rule: countY x bytesPerRow + 0x18 */
  CHECK(n >= (size_t)u16_at(blob, 2) * u16_at(blob, 3) + 0x18);
  /* every curve the square root (oneios-camera-photo-tone=0: with identity global curves the inverse of the LTM kernel's
   * square, photo_tone): 65535 sqrt(e / 32), the square of each the identity */
  CHECK(u16_at(blob, 12) == 0 && u16_at(blob, 12 + 2) == 16384 && u16_at(blob, 12 + 8) == 32768);
  CHECK(u16_at(blob, 12 + 16) == 46340 && u16_at(blob, 12 + 32) == 65535);
  CHECK(u16_at(blob, (n - 2) / 2) == 65535 && u16_at(blob, (n - 2) / 2 - 32) == 0);
  {
    int inverse = 1;

    for (unsigned e = 0; e < 33; e++) {
      double v = u16_at(blob, 12 + 33 * 100 + e) / 65535.0; /* tile 100's curve */

      inverse &= fabs(v * v * 32.0 - e) < 0.01;
    }
    CHECK(inverse);
  }
  CHECK(ocf_ltm_neutral(blob, sizeof(blob) - 1, 4032, 3024) == 0 && ocf_ltm_neutral(NULL, 99999, 1, 1) == 0);
  n = ocf_ltm_neutral(blob, sizeof(blob), 4000, 3000);
  CHECK(u16_at(blob, 9) == 250 && u16_at(blob, 10) == 250 && 16 * 250 >= 4000 && 12 * 250 >= 3000);
  n = ocf_ltm_neutral(blob, sizeof(blob), 1920, 1080);
  CHECK(u16_at(blob, 9) == 120 && u16_at(blob, 10) == 90);
  CHECK(ocf_tone_curve_neutral(curve, sizeof(curve)) == 516 && sizeof(curve) < 0x205);
  CHECK(u16_at(curve, 0) == 257 && u16_at(curve, 1) == 0 && u16_at(curve, 129) == 32768 && u16_at(curve, 257) == 65535);
  CHECK(ocf_tone_curve_neutral(curve, sizeof(curve) - 1) == 0);
  ocf_average_ltm_neutral(avg);
  CHECK(avg[0] == 0.0f && avg[32] > 32767.0f && avg[32] < 32768.0f && avg[64] == 65535.0f);
  /* the soft LTM's gains (zm65: "ispDGain is nil"): 8.8 fixed point, the header's ISO x 256 / 100 as AGC */
  CHECK(OCF_GAIN_UNITY == 256 && ocf_agc(0) == 256 && ocf_agc(255) == 256 && ocf_agc(256) == 256);
  CHECK(ocf_agc(125 * 256 / 100) == 320 && ocf_agc(3200 * 256 / 100) == 8192 && ocf_agc(0x123456) == 0xffff);
  /* the global CCM (zm68 "Missing or incorrect global CCM"): 36 bytes, the identity in row order */
  {
    uint8_t ccm[OCF_CCM_BYTES + 4];
    float m[OCF_CCM_FLOATS];

    CHECK(OCF_CCM_BYTES == 36 && ocf_ccm_identity(ccm, sizeof(ccm)) == 36 && ocf_ccm_identity(ccm, 35) == 0);
    memcpy(m, ccm, sizeof(m));
    CHECK(m[0] == 1.0f && m[4] == 1.0f && m[8] == 1.0f && m[1] == 0.0f && m[3] == 0.0f && m[5] == 0.0f && m[7] == 0.0f);
  }
  /* the black level (zm82-zm84, the green photograph): 0 for full range YCbCr (NRF's inputColorSpace 2), none otherwise */
  CHECK(ocf_black_level(0x78663230u) == 0 && ocf_black_level(0x34323066u) == 0 && ocf_black_level(0x78663232u) == 0);
  CHECK(ocf_black_level(0x34323266u) == 0 && ocf_black_level(0x34343466u) == 0 && ocf_black_level(0x78663434u) == 0);
  CHECK(ocf_black_level(0x34323076u) == -1 && ocf_black_level(0x78343230u) == -1 && ocf_black_level(0x78343232u) == -1);
  CHECK(ocf_black_level(0x42475241u) == -1 && ocf_black_level(0x4c303038u) == -1 && ocf_black_level(0) == -1);
  /* the frame's exposure for EXIF and the gain map (docs/camera-pipeline.md 3.3, 3.5): ISO, APEX Bv, 35 mm focal length */
  CHECK(ocf_iso(0) == 0 && ocf_iso(256) == 100 && ocf_iso(320) == 125 && ocf_iso(3200 * 256 / 100) == 3200 && ocf_iso(128) == 50);
  CHECK(OCF_ISO_BASE == 100 && OCF_AWB_GAIN_UNITY == 4096 && OCF_AWB_GAIN_UNITY <= 0xffff && OCF_METERING_PATTERN == 5);
  {
    /* f/1.7, 1/100 s, ISO 100: Av 1.531 + Tv 6.644 - Sv 5 = 3.175; a stop less light each way is a stop less Bv */
    double bv = ocf_brightness_value(0.01, 256, 1.7);

    CHECK(bv > 3.17 && bv < 3.18);
    CHECK(fabs(ocf_brightness_value(0.02, 256, 1.7) - (bv - 1.0)) < 1e-9 && fabs(ocf_brightness_value(0.01, 512, 1.7) - (bv - 1.0)) < 1e-9);
    CHECK(fabs(ocf_brightness_value(0.01, 256, 1.7 * 1.4142135623730951) - (bv + 1.0)) < 1e-9);
    /* f/1, 1 s, ISO 3.125 is Bv 0 by definition (gain 8 = ISO 3.125) */
    CHECK(fabs(ocf_brightness_value(1.0, 8, 1.0)) < 1e-9);
    /* not known: the Bv of the 400 lux the frames say; out of range: kept within the bounds */
    CHECK(ocf_brightness_value(0.0, 256, 1.7) == OCF_BV_OF_LUX_400 && ocf_brightness_value(0.01, 0, 1.7) == OCF_BV_OF_LUX_400 &&
          ocf_brightness_value(0.01, 256, 0.0) == OCF_BV_OF_LUX_400 && ocf_brightness_value(-1.0, 256, 1.7) == OCF_BV_OF_LUX_400);
    CHECK(ocf_brightness_value(1e-12, 1, 64.0) == OCF_BV_MAX && ocf_brightness_value(1e9, 0xffffffffu, 0.01) == OCF_BV_MIN);
    CHECK(fabs(ocf_lux_of_bv(OCF_BV_OF_LUX_400) - 400.0) < 1e-6 && fabs(ocf_lux_of_bv(-5.0) - 2.5) < 1e-9);
  }
  CHECK(ocf_focal_35mm(24.0) == 24 && ocf_focal_35mm(OCF_FRONT_EQUIV35_MM) == 26 && ocf_focal_35mm(13.51) == 14 &&
        ocf_focal_35mm(0.0) == 0 && ocf_focal_35mm(-3.0) == 0 && ocf_focal_35mm(1e9) == 0);
  /* the still lane: a larger, transportable still beside the preview */
  CHECK(ocf_still_lane_on(4080, 3060, 1920, 1440) && ocf_still_lane_on(4080, 3060, 2304, 1650));
  CHECK(!ocf_still_lane_on(1920, 1440, 1920, 1440) && !ocf_still_lane_on(1280, 720, 1920, 1080));
  CHECK(!ocf_still_lane_on(4081, 3060, 1920, 1440) && !ocf_still_lane_on(8192, 6144, 1920, 1440) &&
        !ocf_still_lane_on(4080, 3060, 0, 0) && !ocf_still_lane_on(0, 0, 1920, 1080));
}

/* 2026-12-11: the frame's capture result from the host (struct oneios_camera_meta) as the frame metadata uses it */
static void capture_results(void)
{
  struct oneios_camera_meta m = { .magic = ONEIOS_CAMERA_META_MAGIC,
                                  .known = ONEIOS_CAMERA_META_SENSITIVITY | ONEIOS_CAMERA_META_BOOST | ONEIOS_CAMERA_META_EXPOSURE |
                                           ONEIOS_CAMERA_META_APERTURE | ONEIOS_CAMERA_META_FOCAL | ONEIOS_CAMERA_META_AE_STATE |
                                           ONEIOS_CAMERA_META_AF_STATE | ONEIOS_CAMERA_META_AWB_STATE | ONEIOS_CAMERA_META_GAINS,
                                  .sensitivity = 100, .boost = 125, .exposure_ns = 16700000, .aperture_milli = 1700, .focal_um = 6300,
                                  .ae_state = ONEIOS_CAMERA_AE_CONVERGED, .af_state = ONEIOS_CAMERA_AF_PASSIVE_FOCUSED,
                                  .awb_state = ONEIOS_CAMERA_AWB_CONVERGED, .gains_milli = { 2010, 1000, 1000, 1620 } };
  struct ocf_frame_exposure e;
  char line[400];

  ocf_frame_exposure(&m, &e);
  CHECK(e.known && e.iso == 125 && e.sensitivity == 100 && e.boost == 125 && fabs(e.exposure_s - 0.0167) < 1e-12);
  CHECK(fabs(e.f_number - 1.7) < 1e-9 && fabs(e.focal_mm - 6.3) < 1e-9 && e.frame_s == 0.0);
  CHECK(e.ae_stable && !e.ae_locked && !e.ae_limits && e.af_stable && !e.af_locked && e.awb_stable && !e.awb_locked);
  ocf_frame_exposure_line(line, sizeof(line), &m);
  CHECK(!strcmp(line, "the host's exposure: ISO 125 (sensitivity 100 x boost 125%), 16.7 ms, f/1.7, 6.3 mm, AE converged, "
                      "AF passive focused, AWB converged, gains R 2.01 G 1.00 B 1.62, CCT none"));
  /* the states: searching is not stable; locked is stable and locked; inactive (a set exposure, a fixed focus) stable */
  m.ae_state = ONEIOS_CAMERA_AE_SEARCHING; m.af_state = ONEIOS_CAMERA_AF_PASSIVE_SCAN; m.awb_state = ONEIOS_CAMERA_AWB_SEARCHING;
  ocf_frame_exposure(&m, &e);
  CHECK(!e.ae_stable && !e.af_stable && !e.awb_stable && !e.ae_locked && !e.af_locked && !e.awb_locked);
  m.ae_state = ONEIOS_CAMERA_AE_LOCKED; m.af_state = ONEIOS_CAMERA_AF_FOCUSED_LOCKED; m.awb_state = ONEIOS_CAMERA_AWB_LOCKED;
  ocf_frame_exposure(&m, &e);
  CHECK(e.ae_stable && e.ae_locked && e.af_stable && e.af_locked && e.awb_stable && e.awb_locked);
  m.ae_state = ONEIOS_CAMERA_AE_INACTIVE; m.af_state = ONEIOS_CAMERA_AF_INACTIVE; m.awb_state = ONEIOS_CAMERA_AWB_INACTIVE;
  ocf_frame_exposure(&m, &e);
  CHECK(e.ae_stable && !e.ae_locked && e.af_stable && !e.af_locked && e.awb_stable && !e.awb_locked);
  m.af_state = ONEIOS_CAMERA_AF_NOT_FOCUSED_LOCKED;
  ocf_frame_exposure(&m, &e);
  CHECK(!e.af_stable && !e.af_locked);
  m.af_state = ONEIOS_CAMERA_AF_PASSIVE_UNFOCUSED;
  ocf_frame_exposure(&m, &e);
  CHECK(!e.af_stable);
  /* AE limits: the flash wanted, or the highest sensitivity with the frame's whole duration */
  m.ae_state = ONEIOS_CAMERA_AE_FLASH_REQUIRED;
  ocf_frame_exposure(&m, &e);
  CHECK(e.ae_stable && e.ae_limits);
  m.ae_state = ONEIOS_CAMERA_AE_CONVERGED;
  m.known |= ONEIOS_CAMERA_META_SENSITIVITY_MAX | ONEIOS_CAMERA_META_FRAME_DURATION;
  m.sensitivity = 3200; m.sensitivity_max = 3200; m.frame_ns = 33333333; m.exposure_ns = 32000000;
  ocf_frame_exposure(&m, &e);
  CHECK(e.ae_limits && e.iso == 4000);
  m.exposure_ns = 16000000;
  ocf_frame_exposure(&m, &e);
  CHECK(!e.ae_limits);
  m.exposure_ns = 33333333; m.sensitivity = 1600;
  ocf_frame_exposure(&m, &e);
  CHECK(!e.ae_limits);
  m.sensitivity = 3200; m.known &= ~ONEIOS_CAMERA_META_SENSITIVITY_MAX;
  ocf_frame_exposure(&m, &e);
  CHECK(!e.ae_limits);
  /* nothing given (an older kernel or host): the constants; a boost not given is none */
  struct oneios_camera_meta none = { 0 };
  ocf_frame_exposure(&none, &e);
  CHECK(!e.known && e.iso == 0 && e.ae_stable && e.af_stable && e.awb_stable && !e.ae_locked && !e.ae_limits);
  ocf_frame_exposure(NULL, &e);
  CHECK(!e.known);
  none.known = ONEIOS_CAMERA_META_SENSITIVITY; none.sensitivity = 400;
  ocf_frame_exposure(&none, &e);
  CHECK(!e.known);  // no magic: nothing
  none.magic = ONEIOS_CAMERA_META_MAGIC;
  ocf_frame_exposure(&none, &e);
  CHECK(e.known && e.iso == 400 && e.boost == 100);
  ocf_frame_exposure_line(line, sizeof(line), &none);
  CHECK(!strcmp(line, "the host's exposure: ISO 400 (sensitivity 400 x boost 100%, boost not given), exposure not given, "
                      "f-number not given, focal length not given, AE not given, AF not given, AWB not given, gains not given, CCT none"));
  ocf_frame_exposure_line(line, sizeof(line), NULL);
  CHECK(!strncmp(line, "the host's exposure: none given", 31));
  /* the states' word: a change of any state, or of whether it is given */
  CHECK(ocf_exposure_states(&none) == 0 && ocf_exposure_states(NULL) == 0);
  uint32_t a = ocf_exposure_states(&m);
  m.af_state = ONEIOS_CAMERA_AF_PASSIVE_FOCUSED;
  CHECK(ocf_exposure_states(&m) != a && ocf_exposure_states(&m) == ocf_exposure_states(&m));
  CHECK(!strcmp(ocf_ae_state_name(9), "unknown") && !strcmp(ocf_af_state_name(6), "passive unfocused") &&
        !strcmp(ocf_awb_state_name(3), "locked"));
  /* the frame's focal length is the lens's within 15%; Bv from the frame's own ISO */
  CHECK(ocf_focal_matches(6.3, 6.3) && ocf_focal_matches(6.9, 6.3) && !ocf_focal_matches(6.3, 2.2) && !ocf_focal_matches(0.0, 6.3) &&
        !ocf_focal_matches(6.3, 0.0));
  CHECK(fabs(ocf_brightness_value_iso(0.01, 100.0, 1.7) - ocf_brightness_value(0.01, 256, 1.7)) < 1e-12 &&
        ocf_brightness_value_iso(0.01, 0.0, 1.7) == OCF_BV_OF_LUX_400);
}


// The still lane's slots, its next still and the bands of a page touch (2026-12-11, zm81: stills given off the hub).
static void still_slots(void)
{
  struct ocf_still_slots r = { 0 };
  unsigned slot = 99;
  size_t from, to, sum = 0;

  // none made: the hub gives the still itself, and may always ask
  CHECK(ocf_still_slot_take(&r, 100) == OCF_STILL_SLOT_NONE && ocf_still_slot_can_ask(&r));
  r = (struct ocf_still_slots){ .n = 2, .bytes = 1000, .ready = true };
  CHECK(ocf_still_slot_take(&r, 1001) == OCF_STILL_SLOT_NONE);   // larger than a slot
  CHECK(ocf_still_slot_take(&r, 0) == OCF_STILL_SLOT_NONE);
  CHECK(ocf_still_slot_take(&r, 1000) == 0 && ocf_still_slot_can_ask(&r));
  CHECK(ocf_still_slot_take(&r, 10) == 1 && !ocf_still_slot_can_ask(&r));
  CHECK(ocf_still_slot_take(&r, 10) == OCF_STILL_SLOT_BUSY);
  ocf_still_slot_give_back(&r, 0);
  CHECK(ocf_still_slot_can_ask(&r) && ocf_still_slot_take(&r, 10) == 0);
  ocf_still_slot_give_back(&r, 1);
  ocf_still_slot_give_back(&r, 0);
  ocf_still_slot_give_back(&r, -1);
  CHECK(r.busy == 0);
  r.ready = false;      // let go at the hub's end: none taken
  CHECK(ocf_still_slot_take(&r, 10) == OCF_STILL_SLOT_NONE && ocf_still_slot_can_ask(&r));

  // the photograph's buffers made before the shutter (zm86-zm90): only for an enabled StillImage output with a
  // handler, CMCapture's still pool record of a size and a format the plug-in fills, and no pool of ours yet; taken at
  // the shutter only when own_pool would make the same pool
  const uint32_t xf20 = 0x78663230u, f420 = 0x34323066u;
  CHECK(ocf_still_early_want(true, true, 4032, 3024, xf20, false));
  CHECK(!ocf_still_early_want(false, true, 4032, 3024, xf20, false));     // StillImage not enabled (a video graph)
  CHECK(!ocf_still_early_want(true, false, 4032, 3024, xf20, false));     // no handler
  CHECK(!ocf_still_early_want(true, true, 4032, 3024, 0, false));         // the record names no format we fill
  CHECK(!ocf_still_early_want(true, true, 0, 3024, xf20, false) && !ocf_still_early_want(true, true, 4033, 3024, xf20, false) &&
        !ocf_still_early_want(true, true, 32768, 3024, xf20, false));
  CHECK(!ocf_still_early_want(true, true, 4032, 3024, xf20, true));       // a pool of ours already
  CHECK(ocf_still_early_fits(4032, 3024, xf20, 4032, 3024, xf20));
  CHECK(!ocf_still_early_fits(4032, 3024, xf20, 3352, 1886, xf20));       // the 16:9 picture: a pool of its size
  CHECK(!ocf_still_early_fits(4032, 3024, xf20, 4032, 3024, f420));       // the configuration named another format
  CHECK(!ocf_still_early_fits(0, 0, 0, 0, 0, 0) && !ocf_still_early_fits(4032, 3024, 0, 4032, 3024, 0));
  CHECK(OCF_STILL_EARLY_AFTER > 30u && OCF_STILL_EARLY_BUFFERS == 4u);

  // buffers made ahead only while the guest has the memory (zm92, zm94): the estimate of a buffer's bytes, then room for
  // it and the headroom
  const uint32_t x420 = 0x78343230u, x422 = 0x78343232u;
  CHECK(ocf_pixel_bytes(4032, 3024, xf20) == 4032ull * 3024 * 3);              // 34.9 MiB, as zm94's 139.6 for 4
  CHECK(ocf_pixel_bytes(2304, 1650, f420) == 2304ull * 1650 * 3 / 2);          // 5.4 MiB (the pool's 5.5 aligned)
  CHECK(ocf_pixel_bytes(2152, 1540, x420) == 2152ull * 1540 * 3);              // 9.5 MiB ('x420' 38.7 MiB for 4)
  CHECK(ocf_pixel_bytes(1920, 1080, x422) == 1920ull * 1080 * 4);
  CHECK(ocf_pixel_bytes(0, 1080, f420) == 0);
  const uint64_t MiB = 1ull << 20, still = 35 * MiB;
  CHECK(ocf_make_room(598 * MiB, still));                                       // zm94's first: free 598 MiB
  CHECK(!ocf_make_room(78 * MiB, still));                                       // zm92: free 78 MiB, none made ahead
  CHECK(!ocf_make_room(OCF_MAKE_HEADROOM + still - 1, still) && ocf_make_room(OCF_MAKE_HEADROOM + still, still));
  // the photograph's buffers made before the shutter: decided once, from the free memory at the job's start (zm112)
  CHECK(ocf_still_early_count(0, 1200 * MiB, still) == OCF_STILL_EARLY_BUFFERS);       // zm112: 1200 MiB free, all 4
  CHECK(ocf_still_early_count(0, 543 * MiB, still) == OCF_STILL_EARLY_BUFFERS);        // zm110: 543 MiB, all 4 (was 1)
  CHECK(ocf_still_early_count(0, 330 * MiB, still) == 2);                              // 74 MiB above the headroom
  CHECK(ocf_still_early_count(0, 72 * MiB, still) == 0);
  CHECK(ocf_still_early_count(2, 228 * MiB, still) == 2);                              // a top-up that finds no room
  CHECK(ocf_still_early_count(2, 300 * MiB, still) == 3 && ocf_still_early_count(1, 4096 * MiB, still) == 4);
  CHECK(ocf_still_early_count(5, 0, still) == OCF_STILL_EARLY_BUFFERS && ocf_still_early_count(1, 4096 * MiB, 0) == 1);
  // zm120: a pool left at 1 of 4 with 282 MiB free and 1989 MiB file-backed, the compressor still: one more a look
  CHECK(ocf_top_up_count(1, 282 * MiB, 1989 * MiB, 0, still) == 2);
  CHECK(ocf_top_up_count(3, 139 * MiB, 1721 * MiB, 255, still) == 4);
  CHECK(ocf_top_up_count(4, 139 * MiB, 1721 * MiB, 0, still) == OCF_STILL_EARLY_BUFFERS);
  CHECK(ocf_top_up_count(1, 4096 * MiB, 0, 1u << 20, still) == 4);                     // the free memory holds them all
  CHECK(ocf_top_up_count(2, 300 * MiB, 0, 1u << 20, still) == 3);                      // as ocf_still_early_count
  CHECK(ocf_top_up_count(1, 282 * MiB, 1989 * MiB, 256, still) == 1);                  // the compressor at work: none
  CHECK(ocf_top_up_count(1, 282 * MiB, 1989 * MiB, UINT64_MAX, still) == 1);           // the first look: not known
  CHECK(ocf_top_up_count(1, 95 * MiB, 1989 * MiB, 0, still) == 1);                     // the free queue under its target
  CHECK(ocf_top_up_count(1, 96 * MiB, 706 * MiB, 0, still) == 1);                      // too little file-backed memory
  CHECK(ocf_top_up_count(1, 96 * MiB, 708 * MiB, 0, still) == 2);
  CHECK(ocf_top_up_count(0, 282 * MiB, 1989 * MiB, 0, still) == 1 && ocf_top_up_count(1, 282 * MiB, 1989 * MiB, 0, 0) == 1);
  {
    // the look of a lens switch: each camera's widest field learned, a frame's field not wider than its camera gives
    struct ocf_sensors sn;
    memset(&sn, 0, sizeof(sn));
    CHECK(ocf_sensor_field(&sn, 6300, 0.56) == 0.56);                                  // a camera not seen yet: as asked
    for (int i = 0; i < 29; i++) ocf_sensor_seen(&sn, 6300, 1.0);
    CHECK(ocf_sensor_field(&sn, 6300, 0.56) == 0.56);                                  // 29 frames: not steady yet
    ocf_sensor_seen(&sn, 6300, 1.0);
    CHECK(ocf_sensor_field(&sn, 6300, 0.56) == 1.0);                                   // the wide's picture stays 1.00x
    CHECK(ocf_sensor_field(&sn, 6300, 2.5) == 2.5 && ocf_sensor_field(&sn, 2200, 0.56) == 0.56);
    CHECK(ocf_sensor_field(&sn, 0, 0.56) == 0.56 && ocf_sensor_field(&sn, 6300, 0) == 0);
    for (int i = 0; i < 40; i++) ocf_sensor_seen(&sn, 7900, 4.3);
    CHECK(ocf_sensor_field(&sn, 7900, 1.0) == 4.3);
    for (int i = 0; i < 40; i++) ocf_sensor_seen(&sn, 7900, 3.0);                      // a wider steady field: learned
    CHECK(ocf_sensor_field(&sn, 7900, 1.0) == 3.0);
    for (int i = 0; i < 40; i++) ocf_sensor_seen(&sn, 7900, 3.5);
    CHECK(ocf_sensor_field(&sn, 7900, 1.0) == 3.0);                                    // a narrower one changes nothing
    for (int i = 0; i < 20; i++) { ocf_sensor_seen(&sn, 18600, 5.0); ocf_sensor_seen(&sn, 18600, 6.0); }
    CHECK(ocf_sensor_field(&sn, 18600, 1.0) == 1.0);                                   // a field that moves: not learned
    for (uint32_t f = 1; f <= 8; f++) for (int i = 0; i < 30; i++) ocf_sensor_seen(&sn, 100000 + f, 2.0);
    CHECK(ocf_sensor_field(&sn, 100004, 1.0) == 2.0 && ocf_sensor_field(&sn, 100005, 1.0) == 1.0);   // 6 cameras kept
    {
      // zm136/zm137 (camera-lens23): the telephoto seen steady only at 4.30x, then the 0.6x -> 4.3x zoom's cut to it at
      // 3.3x: that frame and the next are its own fields, not 4.30x (a forced 1.20 and 1.31 times step before)
      struct ocf_sensors s2;
      memset(&s2, 0, sizeof(s2));
      for (int i = 0; i < 40; i++) ocf_sensor_seen(&s2, 6300, 1.0);
      for (int i = 0; i < 40; i++) ocf_sensor_seen(&s2, 7900, 4.3);
      for (int i = 0; i < 40; i++) ocf_sensor_seen(&s2, 2200, 0.6);
      CHECK(ocf_sensor_field(&s2, 7900, 3.3) == 4.3);
      ocf_sensor_seen(&s2, 2200, 0.8);
      ocf_sensor_seen(&s2, 6300, 1.1);                                                 // the cut to the wide
      CHECK(ocf_sensor_field(&s2, 6300, 1.1) == 1.1);
      ocf_sensor_seen(&s2, 6300, 2.9);
      ocf_sensor_seen(&s2, 7900, 3.3);                                                 // the cut to the telephoto
      CHECK(ocf_sensor_field(&s2, 7900, 3.3) == 3.3);
      ocf_sensor_seen(&s2, 7900, 3.6);
      CHECK(ocf_sensor_field(&s2, 7900, 3.6) == 3.6 && ocf_sensor_field(&s2, 7900, 2.0) == 3.3);
      // a zoom out: the HAL says 1.00x while the telephoto still makes the frames (clamped, nothing learned), then
      // the wide's first frame at 1.00x (its own base, unchanged)
      for (int i = 0; i < 40; i++) ocf_sensor_seen(&s2, 7900, 4.3);
      ocf_sensor_seen(&s2, 7900, 1.0);
      CHECK(ocf_sensor_field(&s2, 7900, 1.0) == 3.3);
      ocf_sensor_seen(&s2, 7900, 1.0);
      ocf_sensor_seen(&s2, 6300, 1.0);
      CHECK(ocf_sensor_field(&s2, 6300, 1.0) == 1.0 && ocf_sensor_field(&s2, 7900, 1.0) == 3.3);
      // 1x -> 0.6x: the wide's frame that says 0.60x stays 1.00x; the ultra-wide's first is 0.60x
      ocf_sensor_seen(&s2, 6300, 0.6);
      CHECK(ocf_sensor_field(&s2, 6300, 0.6) == 1.0);
      ocf_sensor_seen(&s2, 2200, 0.6);
      CHECK(ocf_sensor_field(&s2, 2200, 0.6) == 0.6 && ocf_sensor_field(&s2, 6300, 0.6) == 1.0);
    }
    // each frame's field from its own zoom (ocf_zoom_field)
    {
      struct ocf_zoom_track zt = { 0 };
      bool lim = true;
      CHECK(ocf_zoom_field(&zt, 3.0, 3.0, 3.0, 6, &lim) == 3.0 && !lim);              // what was asked: the target
      CHECK(ocf_zoom_field(&zt, 0, 3.0, 3.0, 6, &lim) == 3.0 && ocf_zoom_field(&zt, 3.0, 0, 2.5, 6, &lim) == 2.5 &&
            ocf_zoom_field(&zt, 3.0, 3.0, 0, 6, &lim) == 0);                           // nothing shown, asked or aimed at
      // the android style: 1x asked from 3x where the HAL stood for long, its 7 frames of lag at 3x, then 1x
      for (int i = 0; i < 100; i++) (void)ocf_zoom_field(&zt, 3.0, 3.0, 3.0, 6, &lim);
      for (int i = 0; i < 7; i++) CHECK(fabs(ocf_zoom_field(&zt, 3.0, 1.0, 1.0, 6, &lim) - 3.0) < 1e-9 && !lim);
      CHECK(ocf_zoom_field(&zt, 1.0, 1.0, 1.0, 5, &lim) == 1.0 && !lim && zt.lo == 0 && zt.hi == 0);
      // the Samsung style's ramp to the ultra-wide: each step as it is, the cameras as they come
      static const double ramp[] = { 0.90, 0.81, 0.73, 0.66, 0.60 };
      for (unsigned i = 0; i < 5; i++) {
        CHECK(fabs(ocf_zoom_field(&zt, ramp[i], 0.563, 0.563, i < 3 ? 5 : 2, &lim) - ramp[i]) < 1e-9 && !lim);
      }
      // the HAL ends at 0.60: 5 more frames there are still 0.60, the sixth is the limit and the field asked
      for (int i = 0; i < 4; i++) CHECK(fabs(ocf_zoom_field(&zt, 0.60, 0.563, 0.563, 2, &lim) - 0.60) < 1e-9 && !lim);
      CHECK(ocf_zoom_field(&zt, 0.60, 0.563, 0.563, 2, &lim) == 0.563 && lim && zt.lo == 0.60);
      CHECK(ocf_zoom_field(&zt, 0.60, 0.563, 0.563, 2, &lim) == 0.563 && lim);
      // back to 1x and to the ultra-wide again: each frame as it is, the limit known at its first frame
      CHECK(ocf_zoom_field(&zt, 0.60, 1.0, 1.0, 2, &lim) == 0.60 && !lim);
      CHECK(ocf_zoom_field(&zt, 1.0, 1.0, 1.0, 5, &lim) == 1.0 && !lim);
      CHECK(fabs(ocf_zoom_field(&zt, 0.80, 0.563, 0.563, 5, &lim) - 0.80) < 1e-9 && !lim);
      CHECK(ocf_zoom_field(&zt, 0.60, 0.563, 0.563, 2, &lim) == 0.563 && lim);
      // a lens's own ZoomFactor: 8.6 asked for the telephoto's field cropped by 2; a frame still at 4.3 is twice as wide
      CHECK(fabs(ocf_zoom_field(&zt, 4.3, 8.6, 4.3, 6, &lim) - 2.15) < 1e-9 && !lim);
      CHECK(ocf_zoom_field(&zt, 8.6, 8.6, 4.3, 6, &lim) == 4.3 && !lim);
      // the upper end the same way: 100 asked, the HAL stays at 30 after it moved
      for (int i = 0; i < 5; i++) (void)ocf_zoom_field(&zt, 30.0, 100.0, 100.0, 7, &lim);
      CHECK(!lim && zt.hi == 0);
      // camera-lens28 (zm144): there the picture keeps its own field, the rest a digital crop of it
      CHECK(fabs(ocf_zoom_field(&zt, 30.0, 100.0, 100.0, 7, &lim) - 30.0) < 1e-9 && lim && zt.hi == 30.0);
      // the lens guard: the wide at 2.90x for 4.30x, and for the telephoto's own 9.01x (its field 4.30 cropped 2.095)
      struct ocf_zoom_track zg = { 0 };
      for (int i = 0; i < 60; i++) CHECK(fabs(ocf_zoom_field(&zg, 2.90, 4.30, 4.30, 5, &lim) - 2.90) < 1e-9);
      CHECK(lim && zg.hi == 2.90);
      for (int i = 0; i < 60; i++) CHECK(fabs(ocf_zoom_field(&zg, 2.90, 9.01, 9.01, 5, &lim) - 2.90) < 1e-9 && lim);
      // a HAL that says 1x for its ultra-wide's frames: nothing moves, but the camera changes: the limit at once there
      struct ocf_zoom_track zb = { 0 };
      for (int i = 0; i < 8; i++) CHECK(fabs(ocf_zoom_field(&zb, 1.0, 0.563, 0.563, 5, &lim) - 1.0) < 1e-9 && !lim);
      CHECK(ocf_zoom_field(&zb, 1.0, 0.563, 0.563, 2, &lim) == 0.563 && lim && zb.lo == 1.0);
      // a HAL that stands still without a change of camera: not a limit before OCF_ZOOM_LIMIT_STEADY frames
      struct ocf_zoom_track zs = { 0 };
      for (unsigned i = 0; i + 1 < OCF_ZOOM_LIMIT_STEADY; i++) {
        CHECK(fabs(ocf_zoom_field(&zs, 2.0, 1.0, 1.0, 5, &lim) - 2.0) < 1e-9 && !lim);
      }
      CHECK(ocf_zoom_field(&zs, 2.0, 1.0, 1.0, 5, &lim) == 1.0 && lim && zs.lo == 2.0);
      // it was a slow HAL: the first frame beyond the limit forgets it and is placed as it is
      CHECK(fabs(ocf_zoom_field(&zs, 1.5, 1.0, 1.0, 5, &lim) - 1.5) < 1e-9 && !lim && zs.lo == 0);
      CHECK(ocf_zoom_field(&zs, 1.0, 1.0, 1.0, 5, &lim) == 1.0 && !lim && zs.lo == 0);
      struct ocf_zoom_track zf = { 0 };
      for (int i = 0; i < 50; i++) (void)ocf_zoom_field(&zf, 1.0, 1.0, 1.0, 5, &lim);
      for (unsigned i = 0; i < OCF_ZOOM_LIMIT_STEADY; i++) (void)ocf_zoom_field(&zf, 1.0, 3.0, 3.0, 5, &lim);
      CHECK(lim && zf.hi == 1.0);
      CHECK(ocf_zoom_field(&zf, 3.0, 3.0, 3.0, 6, &lim) == 3.0 && !lim && zf.hi == 0);
      // a new ask starts the count again: 5 frames of one ask and 5 of the next are no limit
      struct ocf_zoom_track zn = { 0 };
      (void)ocf_zoom_field(&zn, 1.0, 1.0, 1.0, 5, &lim);
      (void)ocf_zoom_field(&zn, 2.0, 2.0, 2.0, 5, &lim);
      for (int i = 0; i < 5; i++) (void)ocf_zoom_field(&zn, 2.0, 5.0, 5.0, 5, &lim);
      for (int i = 0; i < 5; i++) CHECK(fabs(ocf_zoom_field(&zn, 2.0, 6.0, 6.0, 5, &lim) - 2.0) < 1e-9 && !lim);
      CHECK(zn.hi == 0);
      // and a lower one seen later replaces a limit
      (void)ocf_zoom_field(&zs, 1.5, 1.0, 1.0, 5, &lim);
      for (int i = 0; i < 6; i++) (void)ocf_zoom_field(&zs, 1.2, 1.0, 1.0, 5, &lim);
      CHECK(zs.lo == 1.2 && lim);
    }

    // the hold: wide to ultra-wide, the wide's picture placed at 1/1.78 while iOS's crop goes 1.78 -> 1.0
    struct ocf_hold hd = { .m = 1 };
    const uint64_t ms = 1000000ull;
    CHECK(ocf_hold_step(&hd, 1.0, 1.0, 1 * ms) == 1.0 && ocf_hold_step(&hd, 1.78, 1.78, 2 * ms) == 1.0);
    double m1 = ocf_hold_step(&hd, 1.78, 1.40, 35 * ms), m2 = ocf_hold_step(&hd, 1.78, 1.0, 300 * ms);
    CHECK(fabs(m1 - 1.78 / 1.40 * OCF_HOLD_OVERSCAN) < 1e-9 && fabs(m2 - 1.78 * OCF_HOLD_OVERSCAN) < 1e-9);
    CHECK(1.78 / m2 < 1.0);                                                            // the picture fills the frame
    // the ultra-wide's first frame: the framing starts where it was held and eases out over 200 ms
    double a0 = ocf_hold_step(&hd, 1.0, 1.0, 600 * ms), a1 = ocf_hold_step(&hd, 1.0, 1.0, 700 * ms);
    double a2 = ocf_hold_step(&hd, 1.0, 1.0, 799 * ms), a3 = ocf_hold_step(&hd, 1.0, 1.0, 800 * ms);
    CHECK(fabs(a0 - m2) < 1e-9 && a1 < a0 && a1 > 1.0 && fabs(a1 - sqrt(m2)) < 1e-6 && a2 < a1 && a2 > 1.0 && a3 == 1.0);
    CHECK(ocf_hold_step(&hd, 1.0, 1.0, 900 * ms) == 1.0 && !hd.anim);
    // a placed zoom (the master at iOS's crop): nothing held; a crop under 1: taken as 1
    CHECK(ocf_hold_step(&hd, 3.0, 3.0, 1000 * ms) == 1.0 && ocf_hold_step(&hd, 3.0, 3.2, 1001 * ms) == 1.0);
    CHECK(fabs(ocf_hold_step(&hd, 1.78, 0.5, 1002 * ms) - 1.78 * OCF_HOLD_OVERSCAN) < 1e-9);
    // a camera that never comes: the true placement after 1.5 s, eased
    (void)ocf_hold_step(&hd, 1.0, 1.0, 1500 * ms);
    (void)ocf_hold_step(&hd, 1.0, 1.0, 1800 * ms);
    CHECK(ocf_hold_step(&hd, 4.3, 1.0, 2000 * ms) > 4.3 && ocf_hold_step(&hd, 4.3, 1.0, 3499 * ms) > 4.3);
    double o0 = ocf_hold_step(&hd, 4.3, 1.0, 3500 * ms), o1 = ocf_hold_step(&hd, 4.3, 1.0, 3600 * ms);
    CHECK(o0 > 4.3 && o1 < o0 && o1 > 1.0 && ocf_hold_step(&hd, 4.3, 1.0, 3700 * ms) == 1.0);
    CHECK(ocf_hold_step(&hd, 4.3, 1.0, 5000 * ms) == 1.0);                             // and it stays placed
    CHECK(ocf_hold_step(&hd, 1.0, 1.0, 5100 * ms) == 1.0 && ocf_hold_step(&hd, 1.78, 1.0, 5200 * ms) > 1.78);

    // the ease of what is shown (camera-lens22, zm134): at most 9% a frame, gentle at both ends, the HAL's floor kept
    {
      struct ocf_zoom_ease ez = { 0 };
      bool forced = false;
      uint64_t t = 1 * ms;
      double was, now, step_max = 1;
      int frames = 0;

      CHECK(ocf_zoom_ease_step(&ez, 1.0, 1.0, t, &forced) == 1.0 && !forced);   // the first frame: at once
      // 1x -> 4.3x (iOS's jump to the telephoto; the HAL's picture still the wide's 1x): 19 frames, never past 9%
      was = 1.0;
      for (int i = 0; i < 40; i++) {
        now = ocf_zoom_ease_step(&ez, 4.3, 1.0, t += 33 * ms, &forced);
        CHECK(!forced && now >= was && now / was <= OCF_EASE_STEP + 1e-9);
        step_max = now / was > step_max ? now / was : step_max;
        if (i == 0) CHECK(now / was < 1.03);                                         // from rest
        if (now != was) frames = i + 1;
        was = now;
      }
      CHECK(frames == 19 && was == 4.3 && step_max > 1.08);
      // zm134's 9.01x -> 1x: the 5x's picture (9.28x with the hold's 3%) until the wide's first frame, then eased out
      ez = (struct ocf_zoom_ease){ 0 };
      was = ocf_zoom_ease_step(&ez, 9.28, 9.28, t += 33 * ms, &forced);
      for (int i = 0; i < 7; i++) CHECK(fabs(ocf_zoom_ease_step(&ez, 1.0, 9.28, t += 33 * ms, &forced) - 9.28) < 1e-9);
      frames = 0;
      for (int i = 0; i < 40; i++) {
        now = ocf_zoom_ease_step(&ez, 1.0, 1.0, t += 33 * ms, &forced);
        CHECK(!forced && now <= was && was / now <= OCF_EASE_STEP + 1e-9);
        if (now != was) frames = i + 1;
        was = now;
      }
      CHECK(frames == 28 && was == 1.0);
      // 1x -> 0.6x: 8 frames; a late frame (66 ms) is one step, no larger
      ez = (struct ocf_zoom_ease){ 0 };
      was = ocf_zoom_ease_step(&ez, 1.0, 1.0, t += 33 * ms, &forced);
      frames = 0;
      for (int i = 0; i < 20; i++) {
        now = ocf_zoom_ease_step(&ez, 0.6, 0.6, t += (i == 3 ? 66 : 33) * ms, &forced);
        CHECK(was / now <= OCF_EASE_STEP + 1e-9);
        if (now != was) frames = i + 1;
        was = now;
      }
      CHECK(frames == 8 && fabs(was - 0.6) < 1e-12);
      // a HAL picture narrower than the ease: shown at it (no black), counted as forced past 9%
      now = ocf_zoom_ease_step(&ez, 0.6, 0.62, t += 33 * ms, &forced);
      CHECK(!forced && fabs(now - 0.62) < 1e-9);
      CHECK(fabs(ocf_zoom_ease_step(&ez, 0.6, 0.8, t += 33 * ms, &forced) - 0.8) < 1e-9 && forced);
      // no frame for half a second (a restart): at once
      CHECK(ocf_zoom_ease_step(&ez, 4.3, 0.5, t += 600 * ms, &forced) == 4.3 && !forced);
    }

    // the means of the middle of an NV12 picture, and the blend of another camera's first frames
    enum { PW = 320, PH = 240 };
    uint8_t *pic = malloc(PW * PH * 3 / 2);
    memset(pic, 40, PW * PH);
    for (int r = 60; r < 180; r++) memset(pic + r * PW + 80, 200, 160);
    for (int i = 0; i < PW * PH / 2; i += 2) { pic[PW * PH + i] = 110; pic[PW * PH + i + 1] = 150; }
    struct ocf_means mm;
    ocf_picture_means(pic, PW, PW, PH, 1.0, &mm);
    CHECK(fabs(mm.y - (40 + 160.0 * (8 * 10) / (15 * 20))) < 1e-9 && mm.cb == 110 && mm.cr == 150);   // one sample in 16
    ocf_picture_means(pic, PW, PW, PH, 0.5, &mm);
    CHECK(mm.y == 200 && mm.cb == 110);
    ocf_picture_means(pic, PW, PW, PH, 0.01, &mm);
    CHECK(mm.y == 0 && mm.cb == 128);                                                  // too small a middle: none
    ocf_picture_means(NULL, PW, PW, PH, 1.0, &mm);
    CHECK(mm.y == 0);
    free(pic);
    struct ocf_blend bl = { 0 };
    struct ocf_tone tn;
    struct ocf_means ref = { 100, 120, 140, 0 }, dark = { 50, 124, 134, 0 };
    CHECK(!ocf_blend_step(&bl, &dark, 0, &tn) && tn.gain_q12 == 4096);                 // no change of camera: nothing
    ocf_blend_start(&bl, &ref, 1000 * ms);
    CHECK(ocf_blend_step(&bl, &dark, 1000 * ms, &tn) && tn.gain_q12 == 8192 && tn.dcb == 0 && tn.dcr == 0);
    CHECK(ocf_blend_step(&bl, &dark, 1350 * ms, &tn) && tn.gain_q12 > 4096 && tn.gain_q12 < 8192);
    CHECK(fabs(tn.gain_q12 / 4096.0 - sqrt(2.0)) < 0.01);                              // half way: half the stops
    CHECK(!ocf_blend_step(&bl, &dark, 1700 * ms, &tn) && tn.gain_q12 == 4096 && !bl.on);
    struct ocf_means dim = { 10, 128, 128, 0 }, black = { 2, 128, 128, 0 }, tint = { 100, 128, 128, 0 };
    ocf_blend_start(&bl, &ref, 0);
    CHECK(ocf_blend_step(&bl, &dim, 0, &tn) && tn.gain_q12 == 4 * 4096);               // at most 2 stops
    CHECK(!ocf_blend_step(&bl, &black, 1 * ms, &tn) && bl.on);                         // a black frame: left alone
    CHECK(ocf_blend_step(&bl, &tint, 0, &tn) && tn.gain_q12 == 4096 && tn.dcb == -8 && tn.dcr == 12);
    struct ocf_means far = { 100, 30, 230, 0 };
    CHECK(ocf_blend_step(&bl, &far, 0, &tn) && tn.dcb == OCF_BLEND_CHROMA_MAX && tn.dcr == -OCF_BLEND_CHROMA_MAX);

    // the tone made with the scaling: a gain above black and offsets on the chroma, 8-bit video range and the 10-bit
    // formats' 16-bit samples (source luma 98 is 100 in video range, 0 is black; chroma 117 and 151 are 118 and 148)
    uint8_t src[32 * 6], ty[32 * 4], tc[32 * 2];
    struct oneios_camera_frame tf = { .width = 32, .height = 4, .stride = 32 };
    struct oneios_camera_tone two = { 8192, 3, -2, 0 }, none = { 4096, 0, 0, 0 }, wide_tone = { 6144, 2, -2, 0 };
    for (int i = 0; i < 32 * 4; i++) src[i] = (uint8_t)(i < 64 ? 0 : 98);
    for (int i = 0; i < 32 * 2; i += 2) { src[32 * 4 + i] = 117; src[32 * 4 + i + 1] = 151; }
    CHECK(oneios_camera_scale_nv12_tone(&tf, src, ty, 32, tc, 32, 32, 4, true, NULL, &two) == 0);
    CHECK(ty[0] == 16 && ty[127] == 184 && tc[0] == 111 && tc[1] == 166 && tc[62] == 111 && tc[63] == 166);
    CHECK(oneios_camera_scale_nv12_tone(&tf, src, ty, 32, tc, 32, 32, 4, false, NULL, &two) == 0);
    CHECK(ty[0] == 0 && ty[127] == 196 && tc[0] == 109 && tc[1] == 172);               // full range: 98 x 2, 128 - 22 + 3
    CHECK(oneios_camera_scale_nv12_tone(&tf, src, ty, 32, tc, 32, 32, 4, false, NULL, &none) == 0);
    CHECK(ty[0] == 0 && ty[127] == 98 && tc[0] == 117 && tc[1] == 151);                // nothing to do: the picture
    uint16_t wy[32 * 4], wc[32 * 2];
    CHECK(oneios_camera_scale_10bit_tone(&tf, src, (uint8_t *)wy, 64, (uint8_t *)wc, 64, 32, 4, false, true, NULL, &wide_tone) == 0);
    // 10-bit video range: luma 98 is 400 (64 + 3 x 98 + 42), 64 + 336 x 1.5 = 568; chroma 117 is 475 and 151 is 594
    CHECK(wy[0] == 64 << 6 && wy[127] == 568 << 6);
    CHECK(wc[0] == 32768 + (475 - 512) * 96 + 512 && wc[1] == 32768 + (594 - 512) * 96 - 512);
  }
  // the lenses' preview buffers warmed: the pool's MinimumBufferCount, at most OCF_LENS_WARM_MAX, within the free memory
  CHECK(ocf_lens_warm_count(6, 2048 * MiB, 6 * MiB) == 6);                      // the 2304x1650 '420f' preview pool
  CHECK(ocf_lens_warm_count(12, 4096 * MiB, 6 * MiB) == OCF_LENS_WARM_MAX);
  CHECK(ocf_lens_warm_count(8, 4096 * MiB, ocf_pixel_bytes(2152, 1540, x420)) == 5);    // OCF_LENS_WARM_BYTES: 5 of 'x420'
  CHECK(ocf_lens_warm_count(6, 4096 * MiB, ocf_pixel_bytes(2304, 1650, f420)) == 6);
  CHECK(ocf_lens_warm_count(8, 300 * MiB, 10 * MiB) == 4);                      // 44 MiB above the headroom: 4 of 'x420'
  CHECK(ocf_lens_warm_count(8, 260 * MiB, 10 * MiB) == 0);
  CHECK(ocf_lens_warm_count(8, 0, 10 * MiB) == 0 && ocf_lens_warm_count(8, 4096 * MiB, 0) == 0);
  CHECK(ocf_lens_warm_count(0, 4096 * MiB, 6 * MiB) == 0);
  CHECK(OCF_LENS_WARM_AFTER > OCF_STILL_EARLY_AFTER && OCF_LENS_WARM_EVERY > 0);
  // the Live Photo reserve only after JPEGs of this configuration's graph (zm91: a video graph got two)
  CHECK(!ocf_jpeg_since(1446, 1446) && !ocf_jpeg_since(1446 + OCF_LIVE_JPEGS - 1, 1446));
  CHECK(ocf_jpeg_since(1446 + OCF_LIVE_JPEGS, 1446));
  /* zm112: the group's photo graph asks at the start, before a JPEG; nothing is asked inside a switch window */
  CHECK(ocf_reserve_ask_now(false, true, false) && ocf_reserve_ask_now(true, false, false));
  CHECK(!ocf_reserve_ask_now(false, false, false));
  CHECK(!ocf_reserve_ask_now(true, true, true) && !ocf_reserve_ask_now(true, false, true));
  CHECK(!ocf_switch_open(0, 5) && ocf_switch_open(1000, 1000));
  /* a maker-queue job waits for a switch's end, never past the window's own limit (zm116) */
  CHECK(ocf_maker_wait(true, false, 0) && ocf_maker_wait(false, true, 5) && ocf_maker_wait(true, true, 1));
  CHECK(!ocf_maker_wait(false, false, 0) && ocf_maker_wait(true, true, OCF_RESERVE_SWITCH_MAX_NS - 1));
  CHECK(!ocf_maker_wait(true, true, OCF_RESERVE_SWITCH_MAX_NS) && !ocf_maker_wait(false, false, 99));
  /* the stall's threads (zm114: 590-602 dropped of 300 frames read a 10 s; zm115: 444 of 278, not 174 of 277) */
  CHECK(ocf_stall_report(300, 590) && ocf_stall_report(301, 602) && ocf_stall_report(278, 444));
  CHECK(ocf_stall_report(285, 322) && !ocf_stall_report(277, 174) && !ocf_stall_report(298, 0));
  CHECK(!ocf_stall_report(OCF_STALL_FRAMES - 1, 5000) && ocf_stall_report(OCF_STALL_FRAMES, OCF_STALL_FRAMES));
  CHECK(!ocf_stall_report(0, 0) && !ocf_stall_report(133, 132));
  CHECK(ocf_switch_open(1000, 1000 + OCF_RESERVE_SWITCH_MAX_NS - 1));
  CHECK(!ocf_switch_open(1000, 1000 + OCF_RESERVE_SWITCH_MAX_NS) && !ocf_switch_open(1000, 999));
  // a lens switch measured on the hub: the first frame, the worst, the slow and dropped ones, the longest gap, steady
  // from the last of them once OCF_SWITCH_STEADY frames in a row were in time (zm97: the 60-frame window ended early)
  {
    struct ocf_switch w;
    const uint64_t ms = 1000000ull, at = 1000 * ms;
    bool done = false;
    unsigned i;

    ocf_switch_begin(&w, at);
    CHECK(!ocf_switch_frame(&w, at + 30 * ms, at + 36 * ms, 0, 1));            // the first frame, 36 ms after the switch
    CHECK(w.first_ns == 36 * ms && w.slow == 0 && w.fresh == 1 && w.run == 1 && w.gap_max_ns == 0);
    CHECK(!ocf_switch_frame(&w, at + 66 * ms, at + 179 * ms, 2, 1));           // 113 ms with 2 drops (zm66's worst)
    CHECK(w.max_ns == 113 * ms && w.slow == 1 && w.drops == 2 && w.steady_ns == 179 * ms && w.run == 0);
    CHECK(w.gap_max_ns == 143 * ms);
    // zm106: the late frame kept with its time, gap and hand-out (the switch line's `late at ...`)
    CHECK(w.n_late == 1 && w.late[0].at_ms == 179 && w.late[0].gap_ms == 143 && w.late[0].took_ms == 113 && w.late[0].drops == 2);
    for (i = 0; i < OCF_SWITCH_STEADY && !done; i++) {
      uint64_t t = at + 179 * ms + (i + 1) * 33 * ms;

      done = ocf_switch_frame(&w, t, t + 3 * ms, 0, 0);
      CHECK(done == (i == OCF_SWITCH_STEADY - 1));
    }
    CHECK(done && w.steady && w.frames == 2 + OCF_SWITCH_STEADY && w.slow == 1 && w.steady_ns == 179 * ms && w.fresh == 2);
    CHECK(!ocf_switch_frame(&w, at, at + 200 * ms, 9, 9) && w.drops == 2);       // complete: no more counted
    CHECK(w.n_late == 1);
    {
      struct ocf_switch many;

      ocf_switch_begin(&many, at);
      for (i = 0; i < 2 * OCF_SWITCH_LATE; i++) {
        (void)ocf_switch_frame(&many, at + i * 60 * ms, at + i * 60 * ms + 40 * ms, 0, 0);
      }
      CHECK(many.slow == 2 * OCF_SWITCH_LATE && many.n_late == OCF_SWITCH_LATE && many.late[1].gap_ms == 60);
    }
    // the group's one preview pool's bound counts its lenses (zm98: wide and ultra-wide share a graph pool; 3 lenses had 18)
    CHECK(ocf_share_bound(9, 3, 2, 0) == 27 && ocf_share_bound(9, 1, 2, 0) == 18 && ocf_share_bound(9, 0, 0, 0) == 9);
    // zm104: capped at the lenses CMCapture streams at once (27 and 33 for three lenses -> 18 and 22)
    CHECK(ocf_share_bound(9, 3, 2, OCF_SHARE_STREAMING) == 18 && ocf_share_bound(11, 3, 2, OCF_SHARE_STREAMING) == 22);
    CHECK(ocf_share_bound(9, 1, 1, OCF_SHARE_STREAMING) == 9 && ocf_share_bound(9, 0, 0, OCF_SHARE_STREAMING) == 9);
    // the cover of the HAL's sensor change: which camera a zoom takes, when a copy is due
    CHECK(ocf_cover_class(560) == 0 && ocf_cover_class(1000) == 1 && ocf_cover_class(2999) == 1 && ocf_cover_class(3000) == 2 &&
          ocf_cover_class(4300) == 2 && ocf_cover_class(5000) == 3);
    CHECK(ocf_cover_crosses(1000, 4300) && ocf_cover_crosses(1000, 560) && ocf_cover_crosses(4300, 5200) &&
          !ocf_cover_crosses(1000, 2500) && !ocf_cover_crosses(0, 4300) && !ocf_cover_crosses(4300, 4300));
    // camera-zoom1 (perf1): placed from 3x, back below 2.76x, no change within 500 ms of the last
    CHECK(!ocf_place_decide(false, 2.99, 3.0, 0, 1) && ocf_place_decide(false, 3.0, 3.0, 0, 1));
    CHECK(ocf_place_decide(true, 2.80, 3.0, 0, 1) && !ocf_place_decide(true, 2.75, 3.0, 0, 1));
    CHECK(ocf_place_decide(true, 1.0, 3.0, 1000000000ull, 1400000000ull) && !ocf_place_decide(true, 1.0, 3.0, 1000000000ull, 1500000000ull));
    CHECK(!ocf_place_decide(false, 3.5, 3.0, 1000000000ull, 1100000000ull) && ocf_place_decide(false, 3.5, 3.0, 1000000000ull, 1600000000ull));
    CHECK(ocf_place_decide(false, 5.0, 5.0, 0, 7) && ocf_place_decide(true, 4.7, 5.0, 0, 7));
    CHECK(ocf_cover_interval_ns(30) == 33333333ull && ocf_cover_interval_ns(60) == 16666666ull && ocf_cover_interval_ns(0) == 33333333ull);
    // zm106's 133 ms gap at 30 fps: copies due 78 and 111 ms after the last frame; the real one at 133 ms ends it
    CHECK(ocf_cover_due(1000, 0, 33333333ull) == 1000 + 77777777ull && ocf_cover_due(0, 1, 33333333ull) == 111111110ull);
    CHECK(ocf_cover_due(0, 2, 33333333ull) > 133000000ull);
    // zm110: the hub's own late reads (60-65 ms, the sensor at 23-33 ms) get no copy; the HAL's 107 ms gap gets one
    CHECK(ocf_cover_due(0, 0, 33333333ull) > 65000000ull && ocf_cover_due(0, 0, 33333333ull) < 107000000ull);
  // a copy the hub comes late for: the whole frame times past its due are copies not handed out
  CHECK(ocf_cover_late(1000, 1000, 100) == 0 && ocf_cover_late(1000, 900, 100) == 0 && ocf_cover_late(1000, 1099, 100) == 0);
  CHECK(ocf_cover_late(1000, 1100, 100) == 1 && ocf_cover_late(1000, 1350, 100) == 3 && ocf_cover_late(1000, 5000, 0) == 0);
  CHECK(ocf_cover_late(0, UINT64_MAX, 1) == 1000);
  // zm130: the last frame read at 0, its hand-out 145 ms; the copy due at 77.8 ms is 2 frame times late at 150 ms: the
  // third copy's time (144.4 ms) is the one that has come
  CHECK(ocf_cover_late(ocf_cover_due(0, 0, 33333333), 150000000, 33333333) == 2 &&
        ocf_cover_due(0, 2, 33333333) <= 150000000 && ocf_cover_due(0, 3, 33333333) > 150000000);
    // the lenses streaming now: photo 2 of 3 (one off), video 1 (two off), none seen yet 2, never 0 or over the cap
    CHECK(ocf_share_streaming(3, 1) == 2 && ocf_share_streaming(3, 2) == 1 && ocf_share_streaming(0, 0) == OCF_SHARE_STREAMING);
    /* photo mode's secondary with StreamingOutputsEnabled 1, one host stream: off, the group streams 1 (zm116, B1) */
    CHECK(ocf_secondary_off(false, true, true, true) && ocf_secondary_off(true, true, true, false));
    CHECK(!ocf_secondary_off(false, true, true, false) && !ocf_secondary_off(false, false, true, true));
    CHECK(!ocf_secondary_off(false, true, false, true) && ocf_secondary_off(true, false, false, false));
    {
      /* the triple camera in photo: the wide the primary, the ultra-wide asked streaming, the telephoto not */
      unsigned offs = (ocf_secondary_off(false, false, true, true) ? 1u : 0u) + (ocf_secondary_off(false, true, true, true) ? 1u : 0u) +
                      (ocf_secondary_off(true, true, true, true) ? 1u : 0u);
      unsigned config_offs = (ocf_secondary_off(false, true, true, false) ? 1u : 0u) + (ocf_secondary_off(true, true, true, false) ? 1u : 0u);

      CHECK(offs == 2 && ocf_share_streaming(3, offs) == 1 && ocf_share_bound(9, 3, 2, ocf_share_streaming(3, offs)) == 9);
      CHECK(config_offs == 1 && ocf_share_streaming(3, config_offs) == 2);
    }
    CHECK(ocf_share_streaming(3, 3) == 1 && ocf_share_streaming(3, 0) == OCF_SHARE_STREAMING && ocf_share_streaming(2, 0) == 2);
    // zm110's video graph: 11 a pool and one lens streaming: 11, not 22
    CHECK(ocf_share_bound(11, 3, 2, ocf_share_streaming(3, 2)) == 11 && ocf_share_bound(9, 3, 2, ocf_share_streaming(3, 1)) == 18);
    // the fill of a placed picture's black: every unit and phase byte-equal to the sample-at-a-time loop
    {
      static const uint8_t pats[3][4] = { { 0x10, 0, 0, 0 }, { 0x00, 0x10, 0, 0 }, { 0, 0, 0, 0xff } };
      static const unsigned units[3] = { 1, 2, 4 };
      uint8_t got[96], want[96];
      bool same = true;

      for (unsigned p = 0; p < 3; p++) {
        for (unsigned off = 0; off < 8; off += units[p]) {
          for (unsigned len = 0; len + off <= 80; len += units[p]) {
            memset(got, 0xAA, sizeof(got));
            memset(want, 0xAA, sizeof(want));
            ocf_fill_pattern(got + off, len, pats[p], units[p]);
            for (unsigned b = 0; b + units[p] <= len; b += units[p]) {
              memcpy(want + off + b, pats[p], units[p]);
            }
            same = same && memcmp(got, want, sizeof(got)) == 0;
          }
        }
      }
      CHECK(same);
    }
    // the optical centre's offset: one physical pixel in the active format's pixels (binned 2x: half a pixel), never 0
    {
      double dx, dy;

      ocf_optical_centre_offset(2016, 1512, 4032, 3024, &dx, &dy);
      CHECK(dx == 0.5 && dy == 0.5);
      ocf_optical_centre_offset(4032, 3024, 4032, 3024, &dx, &dy);
      CHECK(dx == 1.0 && dy == 1.0);
      ocf_optical_centre_offset(0, 0, 0, 0, &dx, &dy);
      CHECK(dx == 1.0 && dy == 1.0);
    }
    struct ocf_switch none = { 0 };
    CHECK(!ocf_switch_frame(&none, at, at + ms, 0, 0) && none.frames == 0);      // no switch begun
    // a gap of two frame times (a frame the hub never got) is a hitch even with no drop and a quick hand-out
    ocf_switch_begin(&w, at);
    CHECK(!ocf_switch_frame(&w, at + 10 * ms, at + 12 * ms, 0, 0));
    CHECK(!ocf_switch_frame(&w, at + 76 * ms, at + 78 * ms, 0, 0) && w.slow == 1 && w.gap_max_ns == 66 * ms);
    // never steady: complete after OCF_SWITCH_MAX frames, steady false (a drop every 10th frame, as zm97's 10 s lines)
    ocf_switch_begin(&w, at);
    for (i = 0, done = false; i < OCF_SWITCH_MAX + 5 && !done; i++) {
      uint64_t t = at + (i + 1) * 33 * ms;

      done = ocf_switch_frame(&w, t, t + 2 * ms, i % 10 == 9, 0);
    }
    CHECK(done && !w.steady && w.frames == OCF_SWITCH_MAX && w.drops == OCF_SWITCH_MAX / 10 && w.slow == OCF_SWITCH_MAX / 10);
  }
  // the photograph's pool of each lens (zm95: the tele's photograph in '420f' at the format's size, -17401)
  {
    const uint32_t xf20 = 0x78663230u, f420 = 0x34323066u;
    const struct ocf_still_rec back43 = { 4032, 3024, xf20 }, back169 = { 3352, 1886, xf20 }, none = { 0 };
    const struct ocf_still_rec own_nopf = { 4032, 3024, 0 }, uw = { 3352, 1886, f420 };
    struct ocf_still_rec r;

    CHECK(ocf_still_pick(&back43, &none, 4032, 3024, &r) == OCF_STILL_OWN && r.w == 4032 && r.pf == xf20);  // the main lens
    // the Back Telephoto Camera with no record of its own: the group's Back record, 4:3 or 16:9, in 'xf20'
    CHECK(ocf_still_pick(&none, &back43, 4032, 3024, &r) == OCF_STILL_SIBLING && r.w == 4032 && r.h == 3024 && r.pf == xf20);
    CHECK(ocf_still_pick(NULL, &back169, 4032, 3024, &r) == OCF_STILL_SIBLING && r.w == 3352 && r.h == 1886);
    // no record at all (a front camera alone): the format's size, 10-bit; a record without a pixel format: 10-bit
    CHECK(ocf_still_pick(&none, &none, 3264, 2448, &r) == OCF_STILL_FORMAT && r.w == 3264 && r.pf == OCF_STILL_PF_DEFAULT);
    CHECK(ocf_still_pick(&own_nopf, &back169, 0, 0, &r) == OCF_STILL_OWN && r.w == 4032 && r.pf == OCF_STILL_PF_DEFAULT);
    CHECK(ocf_still_pick(&none, &uw, 0, 0, &r) == OCF_STILL_SIBLING && r.pf == f420);     // a record's own format kept
    CHECK(ocf_still_pick(&none, &none, 0, 0, &r) == OCF_STILL_NONE && r.w == 0);
    CHECK(OCF_STILL_PF_DEFAULT == xf20);
    // the sibling ports: the same facing, the group's first port first, never the port itself
    CHECK(strcmp(ocf_still_sibling_port("BackTelephoto", 0), "Back") == 0);
    CHECK(strcmp(ocf_still_sibling_port("BackTelephoto", 1), "BackSuperWide") == 0);
    CHECK(ocf_still_sibling_port("BackTelephoto", 2) == NULL);
    CHECK(strcmp(ocf_still_sibling_port("BackSuperWide", 0), "Back") == 0);
    CHECK(strcmp(ocf_still_sibling_port("BackSuperWide", 1), "BackTelephoto") == 0);
    CHECK(strcmp(ocf_still_sibling_port("Back", 0), "BackSuperWide") == 0);
    CHECK(strcmp(ocf_still_sibling_port("FrontSuperWide", 0), "Front") == 0 && ocf_still_sibling_port("FrontSuperWide", 1) == NULL);
    CHECK(strcmp(ocf_still_sibling_port("Front", 0), "FrontSuperWide") == 0);
    CHECK(ocf_still_sibling_port("Unknown", 0) == NULL && ocf_still_sibling_port(NULL, 0) == NULL);
    // one preview pool for the lenses: the same size, format and bound (zm95: all 2304x1650 '420f', bound 9)
    CHECK(ocf_pool_shareable(2304, 1650, f420, 9, 2304, 1650, f420, 9));
    CHECK(!ocf_pool_shareable(2304, 1650, f420, 9, 2152, 1540, f420, 9));
    CHECK(!ocf_pool_shareable(2304, 1650, f420, 9, 2304, 1650, xf20, 9));
    CHECK(!ocf_pool_shareable(2304, 1650, f420, 9, 2304, 1650, f420, 8));
    CHECK(!ocf_pool_shareable(0, 0, 0, 0, 0, 0, 0, 0));
  }

  // the next still asked: the slot after those in flight; none when all wanted are in flight
  CHECK(ocf_still_lane_next(4, 0, 3, &slot) && slot == 3);
  CHECK(ocf_still_lane_next(4, 1, 3, &slot) && slot == 4);
  CHECK(ocf_still_lane_next(4, 3, OCF_STILL_FRAMES_MAX - 1, &slot) && slot == 2);
  CHECK(!ocf_still_lane_next(4, 4, 0, &slot) && !ocf_still_lane_next(0, 0, 0, NULL));

  // the bands cover [0, bytes) once, in page multiples
  for (unsigned bands = 1; bands <= 9; bands++) {
    size_t bytes = 35u * 1024 * 1024 + 4096 * 3 + 17, end = 0;

    sum = 0;
    for (unsigned i = 0; i < bands + 2; i++) {
      ocf_band(bytes, 4096, bands, i, &from, &to);
      CHECK(from == end && to >= from && to <= bytes);
      CHECK(to == bytes || to % 4096 == 0);
      sum += to - from;
      end = to;
    }
    CHECK(sum == bytes);
  }
  ocf_band(0, 4096, 8, 0, &from, &to);
  CHECK(from == 0 && to == 0);
  ocf_band(100, 4096, 8, 0, &from, &to);
  CHECK(from == 0 && to == 100);
  ocf_band(100, 4096, 8, 1, &from, &to);
  CHECK(from == 100 && to == 100);

  {
    // the banded touch leaves the bytes as they were, in bands of 1 MiB or more, each byte of every page reached
    size_t bytes = 5u * 1024 * 1024 + 123;
    uint8_t *p = malloc(bytes);

    CHECK(p != NULL);
    if (p != NULL) {
      for (size_t i = 0; i < bytes; i++) {
        p[i] = (uint8_t)(i * 7);
      }
      oneios_camera_scale_set_apply(reverse_apply, 8);
      applied = 0;
      CHECK(oneios_camera_touch_pages_bands(p, bytes, 4096, true) == 5 && applied == 1);
      CHECK(oneios_camera_touch_pages_bands(p, 4096, 4096, true) == 1 && applied == 1);   // under 2 MiB: one pass
      oneios_camera_scale_set_apply(NULL, 1);
      CHECK(oneios_camera_touch_pages_bands(p, bytes, 4096, false) == 1);
      CHECK(oneios_camera_touch_pages_bands(NULL, bytes, 4096, false) == 0);
      CHECK(p[0] == 0 && p[4096] == (uint8_t)(4096 * 7) && p[bytes - 1] == (uint8_t)((bytes - 1) * 7));
      free(p);
    }
  }
}

/*
 * A model of NRFV4 24B156's LTM kernel (ToneMappingStage's "LTM", applyLTM in its AIR; README "The photograph's tone")
 * on a neutral grey Y, as the photograph runs it: inputIsLinear 0 (the RGB squared), scaleInput, ltmHardGain and
 * exposureBiasFactor 1, the identity CCM, no haze, highlight compression or spatial CCM, the UTM factors 0 (so the
 * background curves, a copy of ltc when a frame has no ...WithoutFaceBoost keys), gtcFinal applied (outputMode 0). The
 * kernel's halves are rounded to 11 significant bits; the textures are sampled with linear filtering at its texel
 * coordinates ((W - 1) x + 0.5). Not modelled: the GPU's filtering precision. LTC: the darkest frame's curve (N entries),
 * RATIO its GlobalLTMLookUpTable, FINAL the EV0 frame's GlobalToneCurveLookUpTable (257 values each, 65535 = 1).
 */
static double
half_of(double x)
{
  int e;
  double m;

  if (x == 0.0) {
    return 0.0;
  }
  m = frexp(x, &e);
  return ldexp(nearbyint(ldexp(m, 11)), e - 11);
}

static double
sat(double x)
{
  return x < 0.0 ? 0.0 : x > 1.0 ? 1.0 : x;
}

/* A 1D linear sample of V (N values) at texel coordinate U, clamped to the edge. */
static double
sample(const unsigned *v, unsigned n, double u)
{
  double x = u - 0.5, f;
  unsigned i;

  if (x <= 0.0) {
    return v[0] / 65535.0;
  }
  if (x >= n - 1) {
    return v[n - 1] / 65535.0;
  }
  i = (unsigned)x;
  f = x - i;
  return (v[i] * (1.0 - f) + v[i + 1] * f) / 65535.0;
}

static double
ltm_kernel_grey(const unsigned *ltc, unsigned n, const unsigned *ratio, const unsigned *final, double y)
{
  /* the Rec709 weights as halves (0x32d1, 0x39b8, 0x2c9c) and the kernel's constants 2^-10 and 0x1c04 (1/255) */
  const double w709 = 0.2130127 + 0.7148438 + 0.0720215, floor_l = 1.0 / 1024.0, floor_ratio = 0.0039215088;
  double lin = half_of(y * y), l, v, c1, c2, c3;

  l = half_of(half_of(half_of(lin * w709) - lin) * 0.5 + lin);
  l = sat(l);
  l = l > floor_l ? l : floor_l;
  v = half_of(sample(ltc, n, (n - 1) * l + 0.5));                           /* ltc (and the background curve) */
  c1 = sat(half_of(lin * half_of(v / l)));
  c2 = sat(half_of(c1 * half_of(sample(ratio, 257, half_of(256.0 * v) + 0.5) / (v > floor_ratio ? v : floor_ratio))));
  c3 = sat(half_of(sample(final, 257, half_of(256.0 * c2) + 0.5)));       /* per channel: all three the same */
  return c3;
}

/* The tables as NRF reads them: the first tile's curve of an LTM blob (its entry count in the header), a global curve's
 * 257 values. */
static void
ltm_curve_of(const uint8_t *blob, unsigned *out)
{
  for (unsigned e = 0; e < u16_at(blob, 11); e++) {
    out[e] = u16_at(blob, 12 + e);
  }
}

/*
 * The ltc texture NRFV4 24B156 fills from the darkest frame's LTM blob (zm89: a black photograph): -[ToneMappingCurves
 * setToneCurvesWithLTC:GTC:...] binds a 33-entry table as the texture -updateToneCurveAllocationsWithLTC: makes at a
 * fixed 33 x 8 x 6, and a 65- or 129-entry one as one of entries x validWidth x validHeight; then replaceRegion: writes
 * entries x validWidth x validHeight into it. True when that region fits the texture (else nothing usable is there).
 */
static int
ltc_texture_fits(const uint8_t *blob)
{
  unsigned entries = u16_at(blob, 11), w = u16_at(blob, 1) - u16_at(blob, 7) - u16_at(blob, 8);
  unsigned h = u16_at(blob, 2) - u16_at(blob, 5) - u16_at(blob, 6);
  unsigned tw = entries, th = entries == 33 ? 8 : w, td = entries == 33 ? 6 : h;

  if (entries != 33 && entries != 65 && entries != 129) {
    return 0;    /* "LTM curves have unsupported number of points" */
  }
  return entries <= tw && w <= th && h <= td;
}

static void
global_curve_of(const uint8_t *curve, unsigned out[OCF_TONE_CURVE_POINTS])
{
  for (unsigned i = 0; i < OCF_TONE_CURVE_POINTS; i++) {
    out[i] = u16_at(curve, 1 + i);
  }
}

/* The photograph's tone (zm88: neutral but darker than its preview; README "The photograph's tone"). */
static void
photo_tone(void)
{
  static uint8_t blob[OCF_LTM_GAIN_BYTES];
  uint8_t curve[OCF_TONE_CURVE_BYTES];
  unsigned ltc1[OCF_LTM_GAIN_ENTRIES], ltcg[OCF_LTM_GAIN_ENTRIES], ltcs[OCF_LTM_CURVE_ENTRIES];
  unsigned toe[OCF_TONE_CURVE_POINTS], root[OCF_TONE_CURVE_POINTS], ident[OCF_TONE_CURVE_POINTS];
  bool measured = false;
  double g, worst = 0.0, last = 0.0;
  int rising = 1;

  /* the EV- frame's gain: zm88's stills, EV0 mean Y 68 and EV- 39 at -2 EV, (68 / 39)^2; zm63's 86 / 41 is above the
   * bias's 4 and kept to it; no means: 4^(1 / 1.2); no bias: 1 */
  g = ocf_evm_tone_gain(68, 39, -2000, &measured);
  CHECK(measured && fabs(g - (68.0 / 39.0) * (68.0 / 39.0)) < 1e-9);
  CHECK(fabs(ocf_evm_tone_gain(86, 41, -2000, &measured) - 4.0) < 1e-9 && measured);
  CHECK(fabs(ocf_evm_tone_gain(68, 0, -2000, &measured) - pow(4.0, 1.0 / 1.2)) < 1e-9 && !measured);
  CHECK(ocf_evm_tone_gain(40, 50, -2000, &measured) == 1.0 && measured);      /* brighter than EV0: never below 1 */
  CHECK(ocf_evm_tone_gain(68, 39, 0, &measured) == 1.0 && !measured && ocf_evm_tone_gain(0, 0, 1000, NULL) == 1.0);

  /* the shoulder: the identity up to the knee, slope 1 there, 1.0 at GAIN (l = 1), rising, and the identity at gain 1 */
  CHECK(ocf_tone_shoulder(0.1, g) == 0.1 && ocf_tone_shoulder(OCF_TONE_KNEE, g) == OCF_TONE_KNEE);
  CHECK(fabs((ocf_tone_shoulder(OCF_TONE_KNEE + 1e-6, g) - OCF_TONE_KNEE) / 1e-6 - 1.0) < 1e-3);
  CHECK(ocf_tone_shoulder(g, g) == 1.0 && ocf_tone_shoulder(g - 1e-3, g) < 1.0 && ocf_tone_shoulder(0.9, 1.0) == 0.9);
  CHECK(ocf_tone_shoulder(1.2, 1.0) == 1.0 && ocf_tone_shoulder(-1.0, g) == 0.0);

  /* the tables' bytes */
  CHECK(OCF_LTM_GAIN_BYTES == 24984 && OCF_LTM_GAIN_BYTES <= 0x1b018);         /* NRF copies at most 0x1b018 bytes */
  CHECK(ocf_ltm_gain(blob, sizeof(blob), 4032, 3024, 1.0) == OCF_LTM_GAIN_BYTES && u16_at(blob, 11) == 65);
  CHECK(u16_at(blob, 0) == 4 && u16_at(blob, 1) == 16 && u16_at(blob, 2) == 12 && u16_at(blob, 3) == 16 * 130);
  CHECK(u16_at(blob, 4) == 130 && u16_at(blob, 9) == 252 && u16_at(blob, 10) == 252);
  ltm_curve_of(blob, ltc1);
  CHECK(ltc1[0] == 0 && ltc1[1] == 1024 && ltc1[32] == 32768 && ltc1[64] == 65535);     /* x1: the identity */
  CHECK(u16_at(blob, (OCF_LTM_GAIN_BYTES - 2) / 2) == 65535);                           /* the last tile's end */
  /* zm89: the 33-entry tables of 16 x 12 tiles fall outside NRF's 33 x 8 x 6 texture; the 65-entry ones fit */
  CHECK(ltc_texture_fits(blob));
  CHECK(ocf_ltm_gain(blob, sizeof(blob) - 1, 4032, 3024, 2.0) == 0 && ocf_ltm_gain(NULL, 99999, 1, 1, 2.0) == 0);
  CHECK(ocf_ltm_gain(blob, sizeof(blob), 4032, 3024, g) == OCF_LTM_GAIN_BYTES && ltc_texture_fits(blob));
  ltm_curve_of(blob, ltcg);
  CHECK(ltcg[4] == (unsigned)(65535.0 * g * 4.0 / 64.0 + 0.5) && ltcg[64] == 65535 && ltcg[48] < 65200);
  CHECK(ocf_global_ltm_toe(curve, sizeof(curve)) == OCF_TONE_CURVE_BYTES && ocf_global_ltm_toe(curve, 515) == 0);
  global_curve_of(curve, toe);
  CHECK(u16_at(curve, 0) == 257 && toe[0] == 512 && toe[1] == 257 && toe[2] == 512 && toe[3] == 768 && toe[256] == 65535);
  CHECK(ocf_tone_curve_sqrt(curve, sizeof(curve)) == OCF_TONE_CURVE_BYTES && ocf_tone_curve_sqrt(NULL, 999) == 0);
  global_curve_of(curve, root);
  CHECK(u16_at(curve, 0) == 257 && root[0] == 0 && root[1] == 4096 && root[64] == 32768 && root[256] == 65535);
  CHECK(ocf_tone_curve_neutral(curve, sizeof(curve)) == OCF_TONE_CURVE_BYTES);
  global_curve_of(curve, ident);
  CHECK(ocf_ltm_neutral(blob, sizeof(blob), 4032, 3024) == OCF_LTM_BYTES);
  ltm_curve_of(blob, ltcs);
  CHECK(!ltc_texture_fits(blob));         /* the rollback's 33-entry tables: used only by the soft LTM's path then */

  /* The kernel, zm88's photograph: the fused frame at the EV- level, its mean luma 0.157 (the EV- pyramid 0.155, the
   * EV0 0.267, the stills' Y 68 / 255 = 0.267). With the EV- frame's tables at (68 / 39)^2 it comes out
   * sqrt(g) x 0.157 = 0.274, the EV0 frames' level (the preview's), within the halves' rounding. */
  {
    double out = ltm_kernel_grey(ltcg, 65, toe, root, 0.157);

    CHECK(fabs(out - sqrt(g) * 0.157) < 0.002 && fabs(out - 0.267 * 0.157 / 0.155) < 0.006);
  }
  /* every grey below the knee (Y up to sqrt(0.25 / g) = 0.287 in the EV- frame) at sqrt(g) Y, within 1.5 %; the
   * highlights kept: rising to 1.0 at Y = 1 (the shoulder ends near Y 0.9), the EV0 frames' white (Y 1 / sqrt(g) =
   * 0.574 here) at 0.87, not clipped, a lamp of Y 0.8 at 0.99 */
  for (double y = 0.08; y < 0.285; y += 0.005) {
    double d = fabs(ltm_kernel_grey(ltcg, 65, toe, root, y) / (sqrt(g) * y) - 1.0);

    worst = d > worst ? d : worst;
  }
  CHECK(worst < 0.015);
  for (unsigned i = 0; i <= 1000; i++) {
    double out = ltm_kernel_grey(ltcg, 65, toe, root, i / 1000.0);

    rising &= out >= last - 0.001;  /* the halves: one step of 1/2048 at most */
    last = out;
  }
  CHECK(rising && last > 0.998);
  {
    double white = ltm_kernel_grey(ltcg, 65, toe, root, 1.0 / sqrt(g)), lamp = ltm_kernel_grey(ltcg, 65, toe, root, 0.8);

    CHECK(white > 0.85 && white < 0.9 && lamp > white + 0.1 && lamp < 0.995);
  }
  /* an EV0 darkest frame (no EV- frame: oneios-camera-hdr-evm=0): x1 tables, Y out = Y in from gtcFinal's first step
   * (1/256 linear, Y 0.0625) up, and within -11 % and +8 % from the kernel's floor (Y 0.031) to it: the toe entries */
  worst = 0.0;
  for (double y = 0.07; y <= 1.0; y += 0.01) {
    double d = fabs(ltm_kernel_grey(ltc1, 65, toe, root, y) - y);

    worst = d > worst ? d : worst;
  }
  CHECK(worst < 0.004);
  {
    double lo = 1.0, hi = -1.0;

    for (double y = 0.032; y <= 0.0625; y += 0.0005) {
      double d = ltm_kernel_grey(ltc1, 65, toe, root, y) / y - 1.0;

      lo = d < lo ? d : lo;
      hi = d > hi ? d : hi;
    }
    CHECK(lo > -0.12 && hi < 0.09);
  }
  /* gtcRatio's floor: with the plain identity global LTM a linear value below 1/255 is squared once more (Y 0.04 ->
   * 0.010, 0.05 -> 0.026) */
  CHECK(ltm_kernel_grey(ltc1, 65, ident, root, 0.04) < 0.012 && ltm_kernel_grey(ltc1, 65, ident, root, 0.05) < 0.027);
  /* the rollback's tables (square root in 33 entries, identity global curves; NRF's soft LTM replaced them anyway):
   * between the entries the chord, so the mid-tones darker (0.157 -> 0.139) and the shadows lost (0.05 -> 0.014) */
  CHECK(fabs(ltm_kernel_grey(ltcs, 33, ident, ident, 0.157) - 0.139) < 0.002);
  CHECK(ltm_kernel_grey(ltcs, 33, ident, ident, 0.05) < 0.016);
}

// The scaler's own helpers (oneios_camera_scale_pool_*): every band made once whoever takes it, the caller never
// waiting for a helper that has not come, jobs from two threads at once, and the scalers' bytes through them.
struct pool_case {
  _Atomic unsigned made[64];
  _Atomic unsigned in, most;
  unsigned slow_us;
};

static void pool_work(void *context, size_t index)
{
  struct pool_case *c = context;
  unsigned in = atomic_fetch_add(&c->in, 1) + 1, most = atomic_load(&c->most);

  while (in > most && !atomic_compare_exchange_weak(&c->most, &most, in)) {
  }
  if (c->slow_us != 0) {
    struct timespec t = { 0, (long)c->slow_us * 1000 };

    nanosleep(&t, NULL);
  }
  atomic_fetch_add(&c->made[index], 1);
  atomic_fetch_sub(&c->in, 1);
}

static void *pool_caller(void *arg)
{
  struct pool_case *c = arg;

  for (int i = 0; i < 200; i++) {
    oneios_camera_scale_pool_apply(8, c, pool_work);
  }
  return NULL;
}

static void scale_helpers(void)
{
  static struct pool_case c, two[2];
  uint64_t by_caller, by_helpers, slept;
  pthread_t t[2];

  // no helper: every band on the caller's thread
  CHECK(oneios_camera_scale_pool_helpers() == 0);
  oneios_camera_scale_pool_apply(8, &c, pool_work);
  oneios_camera_scale_pool_apply(1, &c, pool_work);
  oneios_camera_scale_pool_apply(0, &c, pool_work);
  oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
  CHECK(by_caller == 9 && by_helpers == 0 && slept == 0 && atomic_load(&c.most) == 1);
  for (int i = 0; i < 8; i++) CHECK(atomic_load(&c.made[i]) == (i == 0 ? 2u : 1u));
  // three helpers: 500 jobs of 8 bands, each band once; bands that take a while are shared out
  CHECK(oneios_camera_scale_pool_start(3) == 0 && oneios_camera_scale_pool_helpers() == 3);
  CHECK(oneios_camera_scale_pool_start(3) == 0 && oneios_camera_scale_pool_helpers() == 3);     // again: no more
  memset(&c, 0, sizeof c);
  for (int i = 0; i < 500; i++) {
    oneios_camera_scale_pool_apply(8, &c, pool_work);
  }
  for (int i = 0; i < 8; i++) CHECK(atomic_load(&c.made[i]) == 500);
  oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
  CHECK(by_caller + by_helpers == 4000 && by_caller >= 500);            // the caller takes at least its first band
  memset(&c, 0, sizeof c);
  c.slow_us = 2000;
  for (int i = 0; i < 10; i++) {
    oneios_camera_scale_pool_apply(16, &c, pool_work);
  }
  for (int i = 0; i < 16; i++) CHECK(atomic_load(&c.made[i]) == 10);
  oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
  CHECK(by_caller + by_helpers == 160 && by_helpers != 0 && atomic_load(&c.most) >= 2 && atomic_load(&c.most) <= 4);
  // two callers at once: each job's bands once, whoever the helpers follow
  memset(two, 0, sizeof two);
  CHECK(pthread_create(&t[0], NULL, pool_caller, &two[0]) == 0 && pthread_create(&t[1], NULL, pool_caller, &two[1]) == 0);
  pthread_join(t[0], NULL);
  pthread_join(t[1], NULL);
  for (int k = 0; k < 2; k++) {
    for (int i = 0; i < 8; i++) CHECK(atomic_load(&two[k].made[i]) == 200);
  }
  // the scalers through them: the bytes of one pass (band_case's a, b and c with the helpers as the apply function)
  {
    struct oneios_camera_frame f = { .width = 1920, .height = 1440, .stride = 1920 };
    struct oneios_camera_window win = { 0, 32, 1920, 1374 };
    size_t src_bytes = 1920 * 1440 * 3 / 2, ys = 2152 * 2, bytes = ys * 1540 + ys * 770;
    uint8_t *pic = malloc(src_bytes), *a = malloc(bytes), *b = malloc(bytes);

    for (size_t i = 0; i < src_bytes; i++) {
      pic[i] = (uint8_t)(i * 2654435761u >> 13);
    }
    memset(a, 0x5a, bytes);
    memset(b, 0xa5, bytes);
    oneios_camera_scale_set_apply(NULL, 1);
    oneios_camera_scale_set_one_pass(true);
    CHECK(oneios_camera_scale_10bit_window(&f, pic, a, ys, a + ys * 1540, ys, 2152, 1540, false, true, &win) == 0);
    oneios_camera_scale_set_apply(oneios_camera_scale_pool_apply, 8);
    oneios_camera_scale_set_one_pass(false);
    (void)oneios_camera_scale_stop_ns();
    oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
    for (int i = 0; i < 20; i++) {
      memset(b, 0xa5, bytes);
      CHECK(oneios_camera_scale_10bit_window(&f, pic, b, ys, b + ys * 1540, ys, 2152, 1540, false, true, &win) == 0);
      CHECK(memcmp(a, b, bytes) == 0);
    }
    oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
    CHECK(by_caller + by_helpers == 160 && by_caller >= 20);
    CHECK(oneios_camera_scale_stop_ns() != 0 && oneios_camera_scale_stop_ns() == 0);     // the longest 16 rows, then cleared
    // one pass only up to a size of output: this job's 9.9 MB in bands under a 4 MiB limit, a small one in one pass
    {
      uint64_t one, banded;
      static uint8_t small[640 * 480 * 3 / 2];

      oneios_camera_scale_set_one_pass(true);
      oneios_camera_scale_set_one_pass_bytes(4u << 20);
      (void)oneios_camera_scale_work_ns();
      oneios_camera_scale_counts(&one, &banded);
      memset(b, 0xa5, bytes);
      CHECK(oneios_camera_scale_10bit_window(&f, pic, b, ys, b + ys * 1540, ys, 2152, 1540, false, true, &win) == 0);
      CHECK(memcmp(a, b, bytes) == 0);
      oneios_camera_scale_counts(&one, &banded);
      CHECK(one == 0 && banded == 1);
      CHECK(oneios_camera_scale_nv12_window(&f, pic, small, 640, small + 640 * 480, 640, 640, 480, false, &win) == 0);
      oneios_camera_scale_counts(&one, &banded);
      CHECK(one == 1 && banded == 0);
      oneios_camera_scale_set_one_pass_bytes(SIZE_MAX);
      CHECK(oneios_camera_scale_10bit_window(&f, pic, b, ys, b + ys * 1540, ys, 2152, 1540, false, true, &win) == 0);
      oneios_camera_scale_counts(&one, &banded);
      CHECK(one == (oneios_camera_scale_simd() ? 1u : 0u) && one + banded == 1);
      CHECK(oneios_camera_scale_work_ns() != 0 && oneios_camera_scale_work_ns() == 0);
      oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
    }
    oneios_camera_scale_set_apply(NULL, 1);
    oneios_camera_scale_set_one_pass(true);
    free(pic), free(a), free(b);
  }
  // stopped: joined, and a job after it is the caller's own; started again
  oneios_camera_scale_pool_stop();
  CHECK(oneios_camera_scale_pool_helpers() == 0);
  memset(&c, 0, sizeof c);
  oneios_camera_scale_pool_apply(8, &c, pool_work);
  oneios_camera_scale_pool_counts(&by_caller, &by_helpers, &slept);
  CHECK(by_caller == 8 && by_helpers == 0);
  CHECK(oneios_camera_scale_pool_start(100) == 0 && oneios_camera_scale_pool_helpers() == 7);
  oneios_camera_scale_pool_apply(8, &c, pool_work);
  for (int i = 0; i < 8; i++) CHECK(atomic_load(&c.made[i]) == 2);
  oneios_camera_scale_pool_stop();
}

// iOS's own zoom, frame by frame (camera-lens24, zm140's screen recording): the ring of the zoom iOS said for each frame
// time, and the lens switches zm140 recorded, replayed with iOS's ramp as the crop the screen applies.
#define RAMP_BASE_UW 1.0
#define RAMP_BASE_WIDE 1.775
#define RAMP_BASE_TELE 7.634

// iOS's zoom of frame I of a ramp from Z0 to Z1 over N frames (smoothstep in log; i < 0: Z0)
static double ramp_zoom(double z0, double z1, int n, int i)
{
  double x = i <= 0 ? 0 : i >= n ? 1 : (double)i / n;

  return z0 * pow(z1 / z0, x * x * (3 - 2 * x));
}

// camera-lens40/41: the ease spreads a skip of iOS's ramp (the plug-in's, with the lens hold); off: camera-lens39's
static bool ramp_skip;

struct replay {
  double step_max, cover_min, shown_end;
  int forced;
  // camera-lens30: what an iPhone shows (iOS's own zoom of each frame, the wide's units) against what is shown: the
  // largest ratio of the two, the largest step over what iOS's own step allows (OCF_EASE_FOLLOW of it, at least
  // OCF_EASE_STEP), and the frames from the end of iOS's ramp until what is shown is within 1% of it for good
  double ios_ratio, over_ios;
  int frames, ios_moved, off, settle;
  double last_screen, last_ios;
};

static void replay_note(struct replay *r, double screen, double ios)
{
  if (r->frames > 0 && r->last_screen > 0 && r->last_ios > 0) {
    double st = screen > r->last_screen ? screen / r->last_screen : r->last_screen / screen;
    double is = ios > r->last_ios ? ios / r->last_ios : r->last_ios / ios;

    r->over_ios = fmax(r->over_ios, st / fmax(pow(is, OCF_EASE_FOLLOW), OCF_EASE_STEP));
    if (is > 1.001) r->ios_moved = r->frames;
  }
  r->ios_ratio = fmax(r->ios_ratio, screen > ios ? screen / ios : ios / screen);
  if ((screen > ios ? screen / ios : ios / screen) > 1.01) r->off = r->frames;
  r->settle = r->off > r->ios_moved ? r->off - r->ios_moved : 0;
  r->last_screen = screen, r->last_ios = ios;
  r->frames++;
}

// A switch to a master of base BASE (field OF_WIDE of the wide's): iOS ramps Z0 -> Z1 over N frames, the HAL's picture
// has field FIELD(i) (the wide's); the screen shows the buffer under iOS's crop of each frame. PLACE: 0 the target as
// the crop (camera-lens23), 1 iOS's own zoom of the frame, 2 the ring's guess one frame ahead (ocf_ios_ramp_extrapolate).
static struct replay replay_switch(double before, double base, double z0, double z1, int n, double (*field)(int),
    int frames, int place)
{
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  p.ease.capped = getenv("REPLAY_CAPPED") != NULL;
  struct ocf_ios_ramp ring = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const int64_t period = 33333333;
  double of_wide = base / RAMP_BASE_WIDE, last = before;
  uint64_t t = 1000000000ull;

  // the master at rest before: iOS said its zoom for the frames before the switch
  for (int i = -3; i < 0; i++) ocf_ios_ramp_frame(&ring, 1000000000 + i * period, z0);
  (void)ocf_master_place(&p, before / of_wide, of_wide, before / of_wide, before / of_wide, true, t - 34000000, &(double){ 0 },
      &(double){ 0 }, &(bool){ false }, &(bool){ false });
  for (int i = 0; i < frames; i++) {
    double zoom = ramp_zoom(z0, z1, n, i), k = ocf_lens_place(field(i), of_wide), f = k * of_wide, z, m, shown, out, crop = zoom / base, screen;
    bool narrow, forced, own = place != 0;
    int64_t pts = 1000000000 + (int64_t)i * period;

    if (place == 0) z = z1 / base;
    else if (place == 1) z = crop;
    else {
      double at;
      unsigned ahead = ocf_ios_ramp_ahead(&ring, pts);

      CHECK(!ocf_ios_ramp_at(&ring, pts, &at) && ahead == 1);
      z = ocf_ios_ramp_extrapolate(&ring, ahead, z1) / base;
    }
    out = ocf_master_place(&p, k, of_wide, z, z, own, t += 33333333, &m, &shown, &narrow, &forced);
    ocf_ios_ramp_frame(&ring, pts, zoom);                  // iOS computes this frame's zoom once it has it
    screen = ocf_shown_field(f, out, crop);
    replay_note(&r, screen, zoom / RAMP_BASE_WIDE);
    r.step_max = fmax(r.step_max, screen > last ? screen / last : last / screen);
    r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("  %d: zoom %.3f crop %.3f z %.3f field %.2f k %.3f m %.3f shown %.3f out %.3f screen %.3f%s%s\n", i, zoom, crop, z,
          f, k, m, shown, out, screen, forced ? " forced" : "", narrow ? " narrow" : "");
    r.forced += forced;
    last = screen;
  }
  r.shown_end = last;
  if (getenv("REPLAY_DEBUG") != NULL)
    printf(" = place %d: step %.3f cover %.3f forced %d end %.3f\n", place, r.step_max, r.cover_min, r.forced, r.shown_end);
  if (getenv("REPLAY_DEBUG") != NULL)
    printf("   vs iOS: ratio %.3f, steps %.3f of iOS's, settled %d frames after its ramp\n", r.ios_ratio, r.over_ios, r.settle);
  return r;
}

static double field_wide_then_uw(int i) { return i < 7 ? 1.0 : 0.6; }          // zm140: the UW's first frame 259 ms
static double field_wide_then_tele(int i)                                      // the HAL's own zoom, zm140 1x -> 4x
{
  static const double ms[] = { 0, 210, 227, 291, 347, 419, 483, 551, 741 }, own[] = { 1, 1, 1.02, 1.15, 1.44, 1.92, 2.60,
      3.38, 4.30 };
  double t = i * 33.333;

  for (int j = 1; j < 9; j++)
    if (t < ms[j]) return own[j - 1] * pow(own[j] / own[j - 1], (t - ms[j - 1]) / (ms[j] - ms[j - 1]));
  return 4.30;
}
static double field_tele_to_5x(int i)                                          // zm140 4x -> 8x: 3x camera, then the 5x
{
  return i < 7 ? 4.30 : i < 9 ? 4.46 : fmin(5.73 * pow(1.08, i - 9), 9.01);
}
static double field_tele_then_wide(int i) { return i < 7 ? 9.01 : 1.0; }        // zm140 8x -> 1x: the wide at 230 ms


// zm141 8x -> 1x (camera-lens25): the crop iOS applied to each frame (its zoom; the trace's crops x 1.775, the frames
// it did not say filled in), the 5x's picture (9.01, the wide's) until the wide's at 232 ms. iOS crops each frame by
// the zoom its model computed DELAY frames before (BWZoomDelayBuffer) and has reached AHEAD frames behind the one
// placed. MODE 0: camera-lens24 (the said ring's last steps carried on, placed for them); 1: camera-lens25
// (ocf_ios_zoom_guess, the delay learned (PRIMED: on a switch before), the handler asked when HANDLER, a guess's
// lower bound covered).
static const double zm141_tele_wide[] = { 16.0, 15.2, 14.06, 12.69, 8.63, 6.50, 4.93, 3.9, 3.11, 2.6, 2.36, 2.2, 2.09,
    2.05, 2.02, 2.01, 2.0 };
#define ZM141_N (int)(sizeof(zm141_tele_wide) / sizeof(zm141_tele_wide[0]))

// the last crop placed (the buffer's units) of the replay running: G->strict as the plug-in sets it (camera-lens34)
static double rz, rh;
static bool roomy(double field, double of_wide) { (void)of_wide; return rz > 0 && field * OCF_IOS_STRICT_ROOM < rz; }

// zm151 (camera-lens35): the direct 0.5x -> 8x, the telephoto the master from the tap (its field 4.30 of the wide's),
// iOS's crops of it (the trace's, its base's units) at the trace's times, the HAL's picture the ultra wide's and the
// wide's at their own zooms (cam 2, then cam 5 from 480 ms). Gives the least of the field asked shown (M) and the
// largest step of the screen; NO_COVER_IN: camera-lens34 (0.18 of it on the phone)
static const struct { unsigned ms; double crop, own; } zm151_in[] = {
    { 24, 0.32, 0.563 }, { 90, 0.94, 0.563 }, { 130, 1.22, 0.563 }, { 142, 1.34, 0.563 }, { 171, 1.55, 0.563 },
    { 244, 1.83, 0.57 }, { 329, 2.00, 0.64 }, { 367, 2.03, 0.69 }, { 427, 2.07, 0.87 }, { 480, 2.08, 1.06 },
    { 534, 2.09, 1.42 }, { 602, 2.09, 1.87 }, { 663, 2.10, 2.36 }, { 731, 2.10, 2.75 }, { 796, 2.10, 2.90 } };

static double replay_zm151(bool no_cover_in, double *step_max)
{
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  double m_min = 10, last = 0, m, shown, out, screen;
  bool narrow, forced;
  const double of_wide = 4.30;

  p.no_cover_in = no_cover_in;
  *step_max = 1;
  for (int i = 0; i < 10; i++)                               // the ultra wide shown at 0.5x before the tap
    (void)ocf_master_place(&p, ocf_lens_place(0.563, of_wide), of_wide, 0.563 / of_wide, 0.563 / of_wide, true,
        1000000000ull + (uint64_t)i * 33333333ull, &m, &shown, &narrow, &forced);
  last = 0.563;
  for (size_t i = 0; i < sizeof(zm151_in) / sizeof(zm151_in[0]); i++) {
    double z = zm151_in[i].crop, f = zm151_in[i].own;

    out = ocf_master_place(&p, ocf_lens_place(f, of_wide), of_wide, z, z, true,
        1000000000ull + 10 * 33333333ull + zm151_in[i].ms * 1000000ull, &m, &shown, &narrow, &forced);
    screen = ocf_shown_field(f, out, z);
    m_min = fmin(m_min, m);
    *step_max = fmax(*step_max, screen > last ? screen / last : last / screen);
    last = screen;
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("  zm151 %u ms: crop %.2f own %.2f M %.3f shown %.3f out %.3f screen %.3f%s\n", zm151_in[i].ms, z, f, m,
          shown, out, screen, forced ? " forced" : "");
  }
  return m_min;
}

static double zm141_applied(int i) { return i < 0 ? 16.0 : i >= ZM141_N ? 2.0 : zm141_tele_wide[i]; }

static struct replay replay_zm141(int delay, int ahead, bool handler, bool primed, int mode)
{
  rz = 0, rh = 0;
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  p.ease.capped = getenv("REPLAY_CAPPED") != NULL;
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const int64_t period = 33333333;
  const double base = RAMP_BASE_WIDE;
  double last = 0;
  int learned = primed ? delay : -1, pushed = -40;
  uint64_t t = 1000000000ull;

  for (int i = -30; i < 50; i++) {
    int64_t pts = 2000000000 + (int64_t)i * period;
    double target = i < 0 ? 16.0 : 2.0, f = i < 6 ? 9.01 : 1.0, k = ocf_lens_place(f, 1.0), z, z_lo, m, shown, out, screen;
    bool narrow, forced;
    struct ocf_ios_guess g;

    // iOS has computed the frames up to AHEAD before this one: the model's zoom, the crop applied, the delay learned
    for (; pushed <= i - ahead; pushed++) {
      int64_t at = 2000000000 + (int64_t)pushed * period;
      int d;

      ocf_ios_ramp_frame(&model, at, zm141_applied(pushed + delay));
      ocf_ios_ramp_frame(&said, at, zm141_applied(pushed));
      if ((d = ocf_ios_delay_match(&model, zm141_applied(pushed))) >= 0) learned = d;
    }
    if (mode == 0) {
      z = ocf_ios_ramp_extrapolate(&said, ocf_ios_ramp_ahead(&said, pts), target) / base;
      z_lo = z;
    } else {
      ocf_ios_zoom_guess(&said, &model, true, learned, pts, target, &g);
      if (g.predict != 0) {
        // the handler's own model, G->predict frames past its last (0: not ramping, -1: none)
        double now = zm141_applied(i - ahead + delay), then = zm141_applied(i - ahead + delay + (int)g.predict);

        g.strict = roomy(f, 1.0);

        g.steady = rh > 0 && fabs(f / rh - 1) < 0.01;
        ocf_ios_zoom_predicted(&g, !handler ? -1 : then != now ? then : 0, target);
      }
      CHECK(g.zoom > 0);
      z = g.zoom / base;
      z_lo = ocf_ios_place_lo(&g, base, z);
    }
    out = ocf_master_place(&p, k, 1.0, z, z_lo, true, t += 33333333, &m, &shown, &narrow, &forced);
    rz = fmax(z, 1) * 1.0;
    rh = f;
    screen = ocf_shown_field(f, out, zm141_applied(i) / base);
    if (i >= -1) replay_note(&r, screen, zm141_applied(i) / base);
    if (i >= -1) {
      if (last > 0) r.step_max = fmax(r.step_max, screen > last ? screen / last : last / screen);
      r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
      r.forced += forced;
    }
    if (getenv("REPLAY_DEBUG") != NULL && getenv("REPLAY_FRAMES") != NULL && i >= -1 && i < 20)
      printf("  %d: how %d learned %d crop %.3f placed %.3f lo %.3f field %.2f out %.3f screen %.3f%s\n", i, mode ? (int)g.how : -1, learned, zm141_applied(i) / base, z, z_lo,
          f, out, screen, screen < f * 0.995 ? " BLACK" : "");
    last = screen;
  }
  r.shown_end = last;
  if (getenv("REPLAY_DEBUG") != NULL)
    printf(" = zm141 delay %d ahead %d handler %d primed %d mode %d: step %.3f cover %.3f forced %d end %.3f\n", delay, ahead, handler, primed,
        mode, r.step_max, r.cover_min, r.forced, r.shown_end);
  if (getenv("REPLAY_DEBUG") != NULL)
    printf("   vs iOS: ratio %.3f, steps %.3f of iOS's, settled %d frames after its ramp\n", r.ios_ratio, r.over_ios, r.settle);
  return r;
}
// zm147 8x -> 1x (camera-lens31, the lens guard: the wide's 2.90x until its 1x at 236 ms): iOS's crops of the frames (the
// trace's, in the wide's units), its delay 2 frames (learned before). The first 2 frames of the switch placed 4 frames past
// iOS's last said (the handler asked), the rest within its delay. The handler's prediction LEAD frames ahead of iOS's crop
// (zm147: 7.87 and 4.02 where iOS cropped 9.01 and 8.59); BOUND: camera-lens32's bound (ocf_ios_zoom_predicted)
static const double zm147_tele_wide[] = { 9.01, 8.59, 6.35, 4.86, 4.22, 2.78, 2.16, 1.75, 1.40, 1.16, 1.127 };
#define ZM147_N (int)(sizeof(zm147_tele_wide) / sizeof(zm147_tele_wide[0]))

// zm150 (camera-lens33): the same switch, iOS's crops 9.01, 7.92, 6.35, 5.58, 3.66, 2.78 (the trace's), the handler's
// 8.57 and 4.02 at the first two (2-3 frames ahead)
static const double zm150_tele_wide[] = { 9.01, 7.92, 6.35, 5.58, 3.66, 2.78, 2.16, 1.75, 1.40, 1.16, 1.127 };
// zm155 (camera-lens36): the same switch, iOS's crops 9.01 (28 ms), 7.92 (99 ms, after a 70 ms gap), 6.35, 4.86, 3.66,
// 2.78 ... (the trace's); the delay learned 0 at the last ramp's end (its crops snap to the target with the model), 2
// again 3 frames in. Z147_LEARN0 >= 0: that delay at the start, then learned from each frame as the plug-in does
// (ocf_ios_delay_match); -1: the delay known (2)
static const double zm155_tele_wide[] = { 9.01, 7.92, 6.35, 4.86, 3.66, 2.78, 2.16, 1.75, 1.40, 1.24, 1.127 };
static int z147_learn0 = -1;
static const double *z147 = zm147_tele_wide;

static double zm147_applied(int i) { return i < 0 ? 9.01 : i >= ZM147_N ? 1.127 : z147[i]; }

static struct replay replay_zm147(int lead, bool bound)
{
  rz = 0, rh = 0;
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  p.ease.capped = getenv("REPLAY_CAPPED") != NULL;
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const int64_t period = 33333333;
  const int delay = 2;
  double last = 0;
  int pushed = -40, learned = z147_learn0 >= 0 ? z147_learn0 : delay;
  uint64_t t = 1000000000ull;

  for (int i = -30; i < 40; i++) {
    int64_t pts = 2000000000 + (int64_t)i * period;
    int ahead = i >= 0 && i < 2 ? 4 : delay;
    double target = i < 0 ? 9.01 : 1.127, f = i < 5 ? 2.90 : 1.0, k = ocf_lens_place(f, 1.0), z, z_lo, m, shown, out, screen;
    bool narrow, forced;
    struct ocf_ios_guess g;

    for (; pushed <= i - ahead; pushed++) {
      int64_t at = 2000000000 + (int64_t)pushed * period;

      ocf_ios_ramp_frame(&model, at, zm147_applied(pushed + delay));
      ocf_ios_ramp_frame(&said, at, zm147_applied(pushed));
      if (z147_learn0 >= 0 && pushed >= 0) {
        int d = ocf_ios_delay_match(&model, zm147_applied(pushed));

        learned = d >= 0 ? d : learned;
      }
    }
    ocf_ios_zoom_guess(&said, &model, true, learned, pts, target, &g);
    if (!bound) g.bounded = false;
    if (g.predict != 0) {
      double now = zm147_applied(i - ahead + delay), then = zm147_applied(i - ahead + delay + (int)g.predict + lead);

      g.strict = bound && roomy(f, 1.0);                     // the switch off: neither (ios_zoom_for)

      g.steady = rh > 0 && fabs(f / rh - 1) < 0.01;
      ocf_ios_zoom_predicted(&g, then != now ? then : 0, target);
    }
    CHECK(g.zoom > 0);
    z = g.zoom;
    z_lo = ocf_ios_place_lo(&g, 1.0, z);
    out = ocf_master_place(&p, k, 1.0, z, z_lo, true, t += 33333333, &m, &shown, &narrow, &forced);
    rz = fmax(z, 1);
    rh = f;
    screen = ocf_shown_field(f, out, zm147_applied(i));
    if (i >= -1) {
      replay_note(&r, screen, zm147_applied(i));
      if (last > 0) r.step_max = fmax(r.step_max, screen > last ? screen / last : last / screen);
      r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
      r.forced += forced;
    }
    if (getenv("REPLAY_DEBUG") != NULL && getenv("REPLAY_FRAMES") != NULL && i >= -1 && i < 14)
      printf("  %d: how %d crop %.3f placed %.3f lo %.3f field %.2f out %.3f screen %.3f%s\n", i, (int)g.how,
          zm147_applied(i), z, z_lo, f, out, screen, screen < f * 0.995 ? " BLACK" : "");
    last = screen;
  }
  r.shown_end = last;
  if (getenv("REPLAY_DEBUG") != NULL)
    printf(" = zm147 lead %d bound %d: step %.3f cover %.3f forced %d end %.3f\n   vs iOS: ratio %.3f, steps %.3f of iOS's, "
        "settled %d frames after its ramp\n", lead, bound, r.step_max, r.cover_min, r.forced, r.shown_end, r.ios_ratio,
        r.over_ios, r.settle);
  return r;
}
// zm149 (camera-lens33): the video's 4x, the telephoto the master, the HAL's wide held at 2.90x by the lens guard. iOS's
// handler called without the applied zoom (the said ring alone fed: iOS's crop of each frame, 4.14 -> 7.9 of the group's
// over 8 frames), the model's last the photo mode's 2.00. STALE_NOW: the model's stale zooms taken as current (camera-lens32
// did: its last time was not compared). The screen shows the buffer under iOS's crop.
static struct replay replay_zm149(bool stale_now)
{
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  p.ease.capped = getenv("REPLAY_CAPPED") != NULL;
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const int64_t period = 33333333;
  const double base = 7.63, of_wide = 4.30, field = 2.90, k = ocf_lens_place(field, of_wide);
  double last = 0;
  uint64_t t = 1000000000ull;

  for (int i = -20; i < -10; i++) ocf_ios_ramp_frame(&model, 2000000000 + (int64_t)i * period, 2.00);
  for (int i = -10; i < 0; i++) ocf_ios_ramp_frame(&said, 2000000000 + (int64_t)i * period, 4.14);
  for (int i = 0; i < 30; i++) {
    int64_t pts = 2000000000 + (int64_t)i * period;
    double crop = i >= 8 ? 7.9 : 4.14 * pow(7.9 / 4.14, (i + 1) / 9.0), z, m, shown, out, screen;
    bool narrow, forced;
    struct ocf_ios_guess g;

    if (stale_now) ocf_ios_ramp_frame(&model, pts - period, 2.00);
    ocf_ios_zoom_guess_sent(&said, &model, true, 0, pts, 7.9, NULL, NULL, &g);
    if (g.predict != 0) ocf_ios_zoom_predicted(&g, 0, 7.9);                   // the handler: not ramping
    z = g.zoom > 0 ? g.zoom / base : 1;
    out = ocf_master_place(&p, k, of_wide, z, g.zoom > 0 ? ocf_ios_place_lo(&g, base, z) : z, true, t += 33333333, &m,
        &shown, &narrow, &forced);
    ocf_ios_ramp_frame(&said, pts, crop);                                       // iOS computes it once it has the frame
    screen = ocf_shown_field(of_wide * k, out, crop / base);
    replay_note(&r, screen, of_wide * crop / base);
    if (last > 0) r.step_max = fmax(r.step_max, screen > last ? screen / last : last / screen);
    r.cover_min = fmin(r.cover_min, screen < field ? screen / field : 1);
    if (getenv("REPLAY_DEBUG") != NULL && getenv("REPLAY_FRAMES") != NULL && i < 12)
      printf("  %d: how %d crop %.3f placed %.3f out %.3f screen %.3f%s\n", i, (int)g.how, crop / base, z, out, screen,
          screen < field * 0.995 ? " BLACK" : "");
    last = screen;
  }
  r.shown_end = last;
  if (getenv("REPLAY_DEBUG") != NULL)
    printf(" = zm149 stale %d: step %.3f cover %.3f end %.3f\n   vs iOS: ratio %.3f, steps %.3f of iOS's, settled %d frames "
        "after its ramp\n", stale_now, r.step_max, r.cover_min, r.shown_end, r.ios_ratio, r.over_ios, r.settle);
  return r;
}

// camera-lens27: the same, for any of the zm143 ramps (CROP, N frames, iOS's own crops in the units of base
// RAMP_BASE_WIDE), the HAL's picture's field FIELD(i), iOS's model DELAY frames ahead of the crop, and the delay the
// plug-in uses: USED >= 0 a delay kept that is wrong (not learned again: zm142-zm143's "delay learned last kept"),
// -2 learned (ocf_ios_delay_match), primed with the right one; -3 learned from crops 0.4% off the model's, a frame long first.
static const double *ramp_crop;
static int ramp_n;
static double ramp_at(int i) { return ramp_crop[i < 0 ? 0 : i >= ramp_n ? ramp_n - 1 : i]; }

static struct replay replay_ramp(const double *crop, int n, double (*field)(int), int delay, int used, int ahead,
    bool handler)
{
  rz = 0, rh = 0;
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  p.ease.capped = getenv("REPLAY_CAPPED") != NULL;
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const int64_t period = 33333333;
  double last = 0;
  int learned = used >= 0 ? used : used == -3 ? delay + 1 : delay, pushed = -40;
  uint64_t t = 1000000000ull;

  ramp_crop = crop, ramp_n = n;
  for (int i = -30; i < 50; i++) {
    int64_t pts = 2000000000 + (int64_t)i * period;
    double target = ramp_at(n), f = field(i), k = ocf_lens_place(f, 1.0), m, shown, out, screen;
    bool narrow, forced;
    struct ocf_ios_guess g;

    for (; pushed <= i - ahead; pushed++) {
      int64_t at = 2000000000 + (int64_t)pushed * period;
      int d;

      ocf_ios_ramp_frame(&model, at, ramp_at(pushed + delay));
      ocf_ios_ramp_frame(&said, at, ramp_at(pushed));
      // -3: iOS's crop 0.4% off its model's (zm142-zm143), the delay kept a frame long before the ramp
      if (used <= -2 && (d = ocf_ios_delay_match(&model, ramp_at(pushed) * (used == -3 ? 1.004 : 1))) >= 0) learned = d;
    }
    ocf_ios_zoom_guess(&said, &model, true, learned, pts, i < 0 ? ramp_at(0) : target, &g);
    if (g.predict != 0) {
      double now = ramp_at(i - ahead + delay), then = ramp_at(i - ahead + delay + (int)g.predict);

      g.strict = roomy(f, 1.0);

      g.steady = rh > 0 && fabs(f / rh - 1) < 0.01;
      ocf_ios_zoom_predicted(&g, !handler ? -1 : then != now ? then : 0, target);
    }
    out = ocf_master_place(&p, k, 1.0, g.zoom / RAMP_BASE_WIDE,
        ocf_ios_place_lo(&g, RAMP_BASE_WIDE, g.zoom / RAMP_BASE_WIDE), true, t += 33333333, &m, &shown,
        &narrow, &forced);
    rz = fmax(g.zoom / RAMP_BASE_WIDE, 1);
    rh = f;
    screen = ocf_shown_field(f, out, ramp_at(i) / RAMP_BASE_WIDE);
    if (i >= -1) replay_note(&r, screen, ramp_at(i) / RAMP_BASE_WIDE);
    if (i >= -1) {
      if (last > 0) r.step_max = fmax(r.step_max, screen > last ? screen / last : last / screen);
      r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
      r.forced += forced;
    }
    if (getenv("REPLAY_DEBUG") != NULL && getenv("REPLAY_FRAMES") != NULL && i >= -1 && i < 20)
      printf("  %d: how %d learned %d crop %.3f placed %.3f lo %.3f field %.2f out %.3f screen %.3f%s\n", i, (int)g.how,
          learned, ramp_at(i) / RAMP_BASE_WIDE, g.zoom / RAMP_BASE_WIDE, g.lo / RAMP_BASE_WIDE, f, out, screen,
          screen < f * 0.995 ? " BLACK" : "");
    last = screen;
  }
  r.shown_end = last;
  if (getenv("REPLAY_DEBUG") != NULL)
    printf(" = ramp n %d delay %d used %d ahead %d handler %d: step %.3f cover %.3f forced %d end %.3f\n", n, delay, used,
        ahead, handler, r.step_max, r.cover_min, r.forced, r.shown_end);
  if (getenv("REPLAY_DEBUG") != NULL)
    printf("   vs iOS: ratio %.3f, steps %.3f of iOS's, settled %d frames after its ramp\n", r.ios_ratio, r.over_ios, r.settle);
  return r;
}

// zm143 8x -> 1x with the lens guard: the wide at the HAL's 2.90x to the cut, then at 1x (iOS's crops: zm141's ramp)
static double field_wide29_then_wide(int i) { return i < 6 ? 2.90 : 1.0; }
// zm143 1x -> 0.5x the second time: the wide to the ultra wide's first frame 282 ms late (frame 14), then the ultra wide
static double field_wide_late_uw(int i) { return i < 14 ? 1.0 : 0.55; }
// its crops (the trace's at 33, 132, 162, 198, 225 and 259 ms; the frames between and after them a guess)
static const double zm143_wide_uw[] = { 2.0, 1.97, 1.86, 1.66, 1.47, 1.32, 1.21, 1.13, 1.07, 1.03, 1.01, 1.0 };

// zm144 (camera-lens28): the lens guard keeps the HAL on the wide at 2.90x (the 3x camera's light too low) while iOS
// shows 4.30x, then 9.01x, on its telephoto (base 4.3, its crops 1 and 2.095), then 8x -> 1x on the wide (zm141's
// crops; the wide's 2.90x for 6 frames, then its 1x). The field of each frame as the plug-in takes it
// (ocf_zoom_field, from the frame's own 2.90x), the screen from its true one. FIX false: the upper limit taken for the
// field asked (camera-lens27: the steady 4x and 8x the HAL's 2.90x uncropped, the 8x -> 1x's first step 3.4 times).
// STEADY_STEP: the largest step at rest (4x and 8x), the rest in R.
static struct replay replay_guard(bool fix, double *steady_step, double *at4, double *at8)
{
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  p.ease.capped = getenv("REPLAY_CAPPED") != NULL;
  struct ocf_zoom_track zt = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const double tele = 4.3, cap = 2.90;
  double last = 0;
  uint64_t t = 1000000000ull;
  bool lim;

  *steady_step = 1;
  for (int i = 0; i < 60 + 15 + 60 + 40; i++) {
    // 0-59 at 4.30x; 60-74 iOS's ramp to 9.01x; 75-134 at 9.01x; 135- 8x -> 1x on the wide
    int j = i - 135;
    bool wide = j >= 0, rest = i < 60 || (i >= 75 && j < 0);
    double asked = wide ? 1.0 : i < 60 ? 4.30 : 9.01, truth = wide && j >= 6 ? 1.0 : cap, of_wide = wide ? 1.0 : tele;
    double crop = wide ? zm141_applied(j) / RAMP_BASE_WIDE : i < 60 ? 1.0 : ramp_zoom(4.30, 9.01, 15, i - 60) / tele;
    double belief = ocf_zoom_field(&zt, truth, asked, asked, 5, &lim), m, shown, out, screen, step;
    bool narrow, forced;

    if (!fix && lim && asked > truth) belief = asked;      // camera-lens27: the limit's picture taken for the field asked
    out = ocf_master_place(&p, ocf_lens_place(belief, of_wide), of_wide, crop, crop, !rest, t += 33333333, &m, &shown,
        &narrow, &forced);
    screen = ocf_shown_field(truth, out, crop);
    replay_note(&r, screen, of_wide * crop);
    step = last > 0 ? (screen > last ? screen / last : last / screen) : 1;
    if (rest && i != 0 && i != 75) *steady_step = fmax(*steady_step, step);
    else r.step_max = fmax(r.step_max, step);
    r.cover_min = fmin(r.cover_min, screen < truth ? screen / truth : 1);
    r.forced += forced;
    if (i == 59) *at4 = screen;
    if (i == 134) *at8 = screen;
    if (getenv("REPLAY_DEBUG") != NULL && getenv("REPLAY_FRAMES") != NULL && (i % 10 == 0 || (j >= -1 && j < 20)))
      printf("  %d: asked %.2f truth %.2f belief %.2f crop %.3f out %.3f screen %.3f%s\n", i, asked, truth, belief, crop,
          out, screen, screen < truth * 0.995 ? " BLACK" : "");
    last = screen;
  }
  r.shown_end = last;
  if (getenv("REPLAY_DEBUG") != NULL)
    printf(" = guard fix %d: 4x %.3f 8x %.3f steady step %.3f, switches' step %.3f cover %.3f forced %d end %.3f\n", fix,
        *at4, *at8, *steady_step, r.step_max, r.cover_min, r.forced, r.shown_end);
  if (getenv("REPLAY_DEBUG") != NULL)
    printf("   vs iOS: ratio %.3f, steps %.3f of iOS's, settled %d frames after its ramp\n", r.ios_ratio, r.over_ios, r.settle);
  return r;
}

// zm145 (camera-lens29): the direct 4x -> 0.5x on the guarded wide. The ultra wide is the master from the tap, iOS's
// crop of it ramps 8.0 -> 1.0 (its base 1.0: 4.5x -> 0.56x of the wide) over 8 of the frames it gets, the HAL's picture
// the wide's 2.90x for 5 of them, then the ultra wide's. The slots in DROPPED (4, as zm145's hand-over) are frames
// dropped for want of a buffer: iOS never gets them, its model and crops step once a frame it gets. iOS's model DELAY
// ahead of its crop, said AHEAD frames behind the one placed. USE_DROPS: the plug-in takes the dropped frames off its
// count (ocf_ios_zoom_guess_drops); false as camera-lens28 (by time alone).
// zm148 (camera-lens33): iOS's crops of the same switch's frames, a frame each 33 ms (the trace's said at 28, 96, 131,
// 240, 266, 300, 332, 362, 430 and 497 ms, the others between them by time), the ultra wide's from 240 ms (the 7th
// frame); DROP_TABLE replaces the ramp, DROP_LEAD frames the handler's prediction ahead of iOS's crop, DROP_AHEAD_FIRST
// the first 3 frames placed that far past the last said
static const double zm148_uw[] = { 8.00, 7.50, 7.03, 5.64, 4.30, 3.30, 2.47, 1.92, 1.56, 1.33, 1.18, 1.11, 1.05, 1.03,
    1.01, 1.00 };
static const double *drop_table;
static int drop_table_n, drop_lead, drop_uw_j = 5, drop_ahead_first;
static bool drop_unbound;
// zm151 (camera-lens35): the field last placed before the tap (the telephoto master's 4.45x: its crop 1.04 of its base
// 4.30, the wide's units; camera-lens34 took 1.04 in the ultra wide's, 0.59, and was not strict); 0: the ultra wide's
// own. DROP_EARLY: the most the screen was off iOS on the first 3 frames (placed past the last said)
static double drop_pre_field, drop_early;
// zm153 (camera-lens36): the same switch with a frame not had after the first (40 ms, then 99 ms): iOS's crops 8.00, 7.03,
// 5.64 (the trace's)
static const double zm153_uw[] = { 8.00, 7.03, 5.64, 4.30, 3.30, 2.47, 1.92, 1.56, 1.33, 1.18, 1.11, 1.05, 1.03, 1.01,
    1.00 };
static const int gap_zm153[] = { 1 };
// zm155 (camera-lens38): DROP_LEARN0 >= 0, the delay that at the tap (0: learned at the last ramp's end), then learned
// from each frame (ocf_ios_delay_match); -1: DELAY known
static int drop_learn0 = -1;
// zm155's 8x -> 0.5x: iOS's crops of the ultra wide 16.00 (27 ms), 13.93 (100 ms, after the gap), 10.93, 8.11, 5.83,
// 4.14 (the trace's), then on to 1.0; the handler's 6.55 at the second (camera-lens36: 1.72 tighter)
static const double zm155_8uw[] = { 16.00, 13.93, 10.93, 8.11, 5.83, 4.14, 2.90, 2.10, 1.60, 1.30, 1.12, 1.04, 1.01, 1.00 };


static double drop_crop(int j)
{
  if (drop_table != NULL) return j <= 0 ? drop_table[0] : j >= drop_table_n ? 1.0 : drop_table[j];
  return j <= 0 ? 8.0 : j >= 8 ? 1.0 : ramp_zoom(8.0, 1.0, 8, j);
}

static const int drops_zm145[] = { 1, 2, 4, 6 }, gap_zm146[] = { 0, 3 };
static const int *drop_slots = drops_zm145;
static unsigned drop_n = 4;
static bool drop_gaps;                                       // the slots are gaps: no frame at all, no drop to note

// MODE 0: the frames past the last said counted by time (camera-lens28); 1: the drops noted taken off (camera-lens29);
// 2: the frames given counted (camera-lens31), the slots of DROP_SLOTS no frame at all (a gap, not noted)
static struct replay replay_drops(int mode, int delay, int ahead)
{
  rz = 0, rh = 0, drop_early = 1;
  struct ocf_ios_drops sent = { 0 };
  struct ocf_master_place p = { 0 };
  p.ease.skip = ramp_skip;
  p.ease.capped = getenv("REPLAY_CAPPED") != NULL;
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  struct ocf_ios_drops drops = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const int64_t period = 33333333;
  const double of_wide = 0.563;
  int64_t got_pts[128];
  int got_j[128], got = 0, pushed = 0, j = -1, learned = drop_learn0 >= 0 ? drop_learn0 : delay;
  double last = 0;

  for (int i = -20; i < 60; i++) {
    int64_t pts = 2000000000 + (int64_t)i * period;
    bool drop = false, narrow, forced;
    double truth, k, out, m, shown, screen, z;
    struct ocf_ios_guess g;

    for (unsigned d = 0; d < drop_n; d++) drop = drop || drop_slots[d] == i;
    if (drop) {
      if (mode == 1 && !drop_gaps) ocf_ios_drop_note(&drops, pts);
      continue;
    }
    j = i < 0 ? i : j < 0 ? 0 : j + 1;                     // the frames iOS got, counted from the tap
    // iOS has done the frames it got up to AHEAD before this one: their model's zooms and their crops said
    int at = drop_ahead_first > 0 && j >= 0 && j < 3 ? drop_ahead_first : ahead;

    for (; pushed <= got - at; pushed++) {
      ocf_ios_ramp_frame(&model, got_pts[pushed % 128], drop_crop(got_j[pushed % 128] + delay));
      ocf_ios_ramp_frame(&said, got_pts[pushed % 128], drop_crop(got_j[pushed % 128]));
      if (drop_learn0 >= 0 && got_j[pushed % 128] >= 0) {
        int d = ocf_ios_delay_match(&model, drop_crop(got_j[pushed % 128]));

        learned = d >= 0 ? d : learned;
      }
    }
    got_pts[got % 128] = pts, got_j[got % 128] = j, got++;
    ocf_ios_zoom_guess_sent(&said, &model, true, learned, pts, 1.0, mode == 2 ? &sent : NULL, mode == 1 ? &drops : NULL, &g);
    ocf_ios_drop_note(&sent, pts);
    if (drop_unbound) g.bounded = false;
    if (g.predict != 0 && pushed > 0) {
      // the handler's model steps once a frame iOS got, too
      int jl = got_j[(pushed - 1) % 128];
      double now = drop_crop(jl + delay), then = drop_crop(jl + delay + (int)g.predict + drop_lead);

      g.strict = !drop_unbound && roomy(j < drop_uw_j ? 2.90 : 0.563, of_wide);

      g.steady = rh > 0 && fabs((j < drop_uw_j ? 2.90 : 0.563) / rh - 1) < 0.01;
      ocf_ios_zoom_predicted(&g, then != now ? then : 0, 1.0);
    }
    truth = j < drop_uw_j ? 2.90 : 0.563;
    k = ocf_lens_place(truth, of_wide);
    z = g.zoom > 0 ? g.zoom : drop_crop(j);
    out = ocf_master_place(&p, k, of_wide, z, g.zoom > 0 ? ocf_ios_place_lo(&g, 1.0, z) : z, true,
        1000000000ull + (uint64_t)(i + 20) * 33333333ull, &m, &shown, &narrow, &forced);
    rz = j < 0 && drop_pre_field > 0 ? drop_pre_field : fmax(z, 1) * of_wide;
    rh = truth;
    screen = ocf_shown_field(truth, out, drop_crop(j));
    if (j >= 0 && j < 3) {
      double ios = of_wide * drop_crop(j);

      drop_early = fmax(drop_early, screen > ios ? screen / ios : ios / screen);
    }
    if (j >= -1) replay_note(&r, screen, of_wide * drop_crop(j));
    if (j >= -1) {
      if (last > 0) r.step_max = fmax(r.step_max, screen > last ? screen / last : last / screen);
      r.cover_min = fmin(r.cover_min, screen < truth ? screen / truth : 1);
      r.forced += forced;
    }
    if (getenv("REPLAY_DEBUG") != NULL && getenv("REPLAY_FRAMES") != NULL && j >= -1 && j < 16)
      printf("  slot %d j %d: how %d crop %.3f placed %.3f field %.2f out %.3f screen %.3f%s\n", i, j, (int)g.how,
          drop_crop(j), z, truth, out, screen, screen < truth * 0.995 ? " BLACK" : "");
    last = screen;
  }
  r.shown_end = last;
  if (getenv("REPLAY_DEBUG") != NULL)
    printf(" = drops mode %d slots %u delay %d ahead %d: step %.3f cover %.3f forced %d end %.3f\n", mode, drop_n, delay, ahead, r.step_max,
        r.cover_min, r.forced, r.shown_end);
  if (getenv("REPLAY_DEBUG") != NULL)
    printf("   vs iOS: ratio %.3f, steps %.3f of iOS's, settled %d frames after its ramp\n", r.ios_ratio, r.over_ios, r.settle);
  return r;
}

// camera-lens40: zm157's 8x -> 1x (07:45:23.29, the trace `lens switch to Back Camera, its frames 1/5..5/5`), frame by
// frame: the time, the crop the frame was placed for (`placed for`, else iOS's), iOS's crop of it (the screen's,
// checked against the screen recording zm157b frames 881-914: 0.875 0.785 0.868 0.638 0.809 0.873 1.112), the HAL
// picture's field (own 2.90x until the HAL's zoom out at 248 ms). Frames the trace did not say (within 10% of the one
// before) at 30 fps between, iOS's crop taken between its neighbours.
static bool cut_glide;   // camera-lens44's glide in the replays (zm157, zm160)
static bool cut_glide_next;   // camera-lens44/45's gliding frames placed for the next crop (camera-lens46: a switch)
static bool cut_glide_far;    // camera-lens47's glide from any distance to the edge
static const struct { double ms, placed, crop, field; } zm157_8to1[] = {
  { 37, 8.58, 9.01, 2.90 }, { 66, 8.58, 8.45, 2.90 }, { 96, 8.58, 7.92, 2.90 }, { 136, 6.35, 6.35, 2.90 },
  { 168, 5.45, 5.58, 2.90 }, { 196, 3.55, 3.66, 2.90 }, { 248, 2.69, 2.78, 1.00 }, { 268, 2.78, 2.44, 1.00 },
  { 308, 1.56, 1.61, 1.03 }, { 340, 1.46, 1.46, 1.03 }, { 370, 1.33, 1.33, 1.03 }, { 406, 1.25, 1.25, 1.03 },
  { 442, 1.18, 1.18, 1.03 }, { 477, 1.16, 1.16, 1.03 }, { 512, 1.14, 1.14, 1.03 }, { 542, 1.13, 1.13, 1.03 },
  { 572, 1.13, 1.13, 1.03 }, { 608, 1.13, 1.13, 1.03 }, { 645, 1.13, 1.13, 1.03 }, { 680, 1.13, 1.13, 1.03 },
  { 713, 1.13, 1.13, 1.03 }, { 746, 1.13, 1.13, 1.03 }, { 780, 1.13, 1.13, 1.03 }, { 813, 1.13, 1.13, 1.03 },
};

// the screen's steps: the largest, any back the other way (a zoom in inside the zoom out), and the frame it ends at iOS
static struct replay replay_zm157_8to1(void)
{
  struct ocf_master_place p = { 0 };
  p.glide = cut_glide;
  p.glide_next = cut_glide_next;
  p.glide_far = cut_glide_far;
  p.target = 1.13;
  p.ease.skip = ramp_skip;
  struct replay r = { .step_max = 1, .cover_min = 1 };
  uint64_t t0 = 5000000000ull;
  double last = 9.01 / 1.02, back = 1;
  const int n = (int)(sizeof(zm157_8to1) / sizeof(zm157_8to1[0]));

  // the telephoto's 9x before: the wide's at rest, said
  (void)ocf_master_place(&p, 2.90, 1, 9.01, 9.01, true, t0 - 30000000, &(double){ 0 }, &(double){ 0 }, &(bool){ false },
      &(bool){ false });
  for (int i = 0; i < n; i++) {
    double m, shown, out, screen, f = zm157_8to1[i].field;
    bool narrow, forced;

    double z = zm157_8to1[i].placed;

    p.z_next = i + 1 < n ? zm157_8to1[i + 1].crop : 0;      // camera-lens44: the glide's, the frame after's crop
    out = ocf_master_place(&p, f, 1, z, z, true,
        t0 + (uint64_t)(zm157_8to1[i].ms * 1e6), &m, &shown, &narrow, &forced);
    screen = ocf_shown_field(f, out, zm157_8to1[i].crop);
    replay_note(&r, screen, zm157_8to1[i].crop);
    r.step_max = fmax(r.step_max, screen > last ? screen / last : last / screen);
    if (i > 0) back = fmax(back, screen / last);   // the zoom out shown tighter than the frame before
    r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("  zm157 8->1 %3.0f ms: placed for %.2f, iOS %.2f: m %.3f out %.3f screen %.3f (step %.3f)%s%s\n",
          zm157_8to1[i].ms, zm157_8to1[i].placed, zm157_8to1[i].crop, m, out, screen, screen / last,
          forced ? " forced" : "", narrow ? " narrow" : "");
    last = screen;
  }
  r.shown_end = last;
  r.forced = (int)(back * 1000);                // here the largest step back, in thousandths
  return r;
}

// zm160 (camera-lens44): the 1x -> 0.5x, the trace's second (08:40:46.9): the ultra-wide the master from the tap (its
// field 1 / 1.775 of the wide's), iOS's crops of it (the trace's, the frames it did not say between their neighbours),
// the HAL's picture the wide's (1.0) until the ultra-wide's (0.60) at 223 ms. NEXT: the screen crops each frame by
// iOS's crop of the frame after it (the recording's black: 0.90-0.92 of the screen at the hold's first frame, rising a
// step of iOS's ramp a frame, where the trace said 0.98-0.99). Gives the least of the screen the picture covers
// (cover_min), the largest step, the largest step back (in, during the zoom out: forced, thousandths), the time the
// screen stood within 1% before the cut (frames, ms)
static uint64_t zm160_learned;   // the glide's time to the cut it learned
static const struct { double ms, crop, field; } zm160_1to05[] = {
  { 26, 2.00, 1.0 }, { 59, 1.88, 1.0 }, { 92, 1.76, 1.0 }, { 127, 1.66, 1.0 }, { 158, 1.47, 1.0 },
  { 192, 1.32, 1.0 }, { 223, 1.26, 0.6 }, { 254, 1.13, 0.6 }, { 288, 1.08, 0.6 }, { 321, 1.06, 0.6 },
  { 355, 1.03, 0.6 }, { 388, 1.02, 0.6 }, { 414, 1.01, 0.6 }, { 448, 1.00, 0.6 }, { 481, 1.00, 0.6 },
  { 514, 1.00, 0.6 }, { 548, 1.00, 0.6 }, { 581, 1.00, 0.6 }, { 614, 1.00, 0.6 }, { 648, 1.00, 0.6 } };
#define ZM160_N (int)(sizeof(zm160_1to05) / sizeof(zm160_1to05[0]))

static struct replay replay_zm160_1to05(bool next)
{
  struct ocf_master_place p = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const double of_wide = 1 / RAMP_BASE_WIDE;
  uint64_t t0 = 5000000000ull;
  double last = 2.0 * of_wide, back = 1, still = 0;
  int cut = -1;     // the ultra-wide's first frame

  p.ease.skip = true;
  p.glide = cut_glide;
  p.glide_next = cut_glide_next;
  p.glide_far = cut_glide_far;
  // the ultra-wide master at iOS's 1x (its crop 2.00, the screen 1.13x: the trace's first frame), at rest
  (void)ocf_master_place(&p, ocf_lens_place(1.0, of_wide), of_wide, 2.0, 2.0, true, t0 - 7000000, &(double){ 0 },
      &(double){ 0 }, &(bool){ false }, &(bool){ false });
  for (int i = 0; i < ZM160_N; i++) {
    double m, shown, out, screen, f = zm160_1to05[i].field, k = ocf_lens_place(f, of_wide);
    double crop = zm160_1to05[i].crop, seen = next && i + 1 < ZM160_N ? zm160_1to05[i + 1].crop : crop, step;
    bool narrow, forced;

    p.target = 1.0;
    p.z_next = i + 1 < ZM160_N ? zm160_1to05[i + 1].crop : 0;       // camera-lens44: the frame after's crop
    out = ocf_master_place(&p, k, of_wide, crop, crop, true, t0 + (uint64_t)(zm160_1to05[i].ms * 1e6), &m, &shown,
        &narrow, &forced);
    f = k * of_wide;        // the picture's field as placed (the ultra-wide's own: 0.563, its 0.60 within the slack)
    screen = ocf_shown_field(f, out, seen);
    replay_note(&r, screen, crop * of_wide);
    step = screen > last ? screen / last : last / screen;
    r.step_max = fmax(r.step_max, step);
    if (i > 0) back = fmax(back, screen / last);
    if (step < 1.01 && cut < 0 && i > 0) still += zm160_1to05[i].ms - zm160_1to05[i - 1].ms;
    if (cut < 0 && f < 0.9) cut = i;
    r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("  zm160 1->.5 %s %3.0f ms: iOS %.2f (seen %.2f) field %.2f: m %.3f out %.3f screen %.3f (step %.3f)"
          "%s%s\n",
          cut_glide ? "glide" : "lens43", zm160_1to05[i].ms, crop, seen, f, m, out, screen, last / screen,
          forced ? " forced" : "", narrow ? " narrow" : "");
    last = screen;
  }
  r.shown_end = last;
  r.forced = (int)(back * 1000);
  r.frames = (int)still;
  zm160_learned = p.glide_hold_ns;
  return r;
}

static void ios_ramp(void)
{
  struct ocf_ios_ramp r = { 0 };
  const int64_t ms = 1000000;
  double z = 0;

  CHECK(ocf_ios_ramp_ahead(&r, 5 * ms) == 0 && !ocf_ios_ramp_at(&r, 5 * ms, &z));
  CHECK(ocf_ios_ramp_extrapolate(&r, 1, 2.0) == 2.0);                            // nothing said: the target
  ocf_ios_ramp_frame(&r, 1000 * ms, 1.775);
  ocf_ios_ramp_frame(&r, 1033 * ms, 1.775);
  CHECK(ocf_ios_ramp_at(&r, 1034 * ms, &z) && z == 1.775 && !ocf_ios_ramp_at(&r, 1050 * ms, &z));
  CHECK(ocf_ios_ramp_ahead(&r, 1066 * ms) == 1 && ocf_ios_ramp_ahead(&r, 1100 * ms) == 2);
  CHECK(ocf_ios_ramp_ahead(&r, 1040 * ms) == 0);                                 // within 40% of a frame: said
  CHECK(ocf_ios_ramp_extrapolate(&r, 1, 1.0) == 1.775);                          // at rest: the last said
  ocf_ios_ramp_frame(&r, 1066 * ms, 1.6);
  ocf_ios_ramp_frame(&r, 1066 * ms + 200000, 1.5);                               // the same time again: its last zoom
  CHECK(r.n == 3 && ocf_ios_ramp_at(&r, 1066 * ms, &z) && z == 1.5);
  z = ocf_ios_ramp_extrapolate(&r, 1, 1.0);
  CHECK(fabs(z - 1.5 * 1.5 / 1.775) < 1e-9);                                     // the last step's rate
  CHECK(ocf_ios_ramp_extrapolate(&r, 8, 1.0) == 1.0);                            // not past the target
  CHECK(ocf_ios_ramp_extrapolate(&r, 1, 2.0) == 1.5);                            // moving away: the last
  for (int i = 0; i < 200; i++) ocf_ios_ramp_frame(&r, (2000 + 33 * i) * ms, 1 + i / 100.0);
  CHECK(r.n == OCF_IOS_RAMP_N && ocf_ios_ramp_at(&r, (2000 + 33 * 199) * ms, &z) && z == 2.99);
  CHECK(ocf_ios_ramp_at(&r, (2000 + 33 * 110) * ms, &z) && fabs(z - 2.1) < 1e-12);
  CHECK(!ocf_ios_ramp_at(&r, (2000 + 33 * 100) * ms, &z));                       // aged out of the ring
  CHECK(ocf_shown_field(1.0, 1.0, 1.0) == 1.0 && ocf_shown_field(1.0, 0.25, 0.5) == 4.0);
  CHECK(fabs(ocf_shown_field(4.3, 2.04, 1.11) - 4.3 / 2.04 * 1.11) < 1e-12 && ocf_shown_field(0, 1, 1) == 0);
  {
    // camera-zoom2: iOS's crop in steps of two frames (perf2's story D), guessed on the pairs' beat
    struct ocf_ios_ramp p = { 0 };
    const double stairs[] = { 3.05, 3.05, 2.99, 2.99, 2.92, 2.92, 2.86, 2.86, 2.80, 2.80, 2.74, 2.74 };
    unsigned misses = 0;
    for (unsigned i = 0; i < 12; i++) {
      if (i >= 4) {
        double g = ocf_ios_ramp_extrapolate(&p, 1, 1.0);  // the next frame's crop, guessed
        misses += fabs(g / stairs[i] - 1) > 0.005;
      }
      ocf_ios_ramp_frame(&p, (5000 + 33 * (int64_t)i) * ms, stairs[i]);
    }
    CHECK(misses == 0);
    // two frames ahead after a repeat: one step; after a step: one step too
    CHECK(fabs(ocf_ios_ramp_extrapolate(&p, 2, 1.0) - 2.74 * 2.74 / 2.80) < 1e-9);
    ocf_ios_ramp_frame(&p, (5000 + 33 * 12) * ms, 2.68);
    CHECK(ocf_ios_ramp_extrapolate(&p, 1, 1.0) == 2.68);                          // a step just made: the pair's twin
    CHECK(fabs(ocf_ios_ramp_extrapolate(&p, 2, 1.0) - 2.68 * 2.68 / 2.74) < 1e-9);
    CHECK(ocf_ios_ramp_extrapolate(&p, 1, 2.68) == 2.68);                         // at the target: no further
    // camera-zoom3: a step every third frame (ig5's story 2: 2.4% every 100 ms for 9 s), in and then out
    for (int way = 0; way < 2; way++) {
      struct ocf_ios_ramp t = { 0 };
      double stair[24];
      unsigned missed = 0;
      for (unsigned i = 0; i < 24; i++) stair[i] = way ? 2.0 / pow(1.024, i / 3) : 1.0 * pow(1.024, i / 3);
      for (unsigned i = 0; i < 24; i++) {
        if (i >= 7) {
          double g = ocf_ios_ramp_extrapolate(&t, 1, way ? 1.0 : 3.0);
          missed += fabs(g / stair[i] - 1) > 0.002;
          // two and three frames ahead too
          if (i + 2 < 24) missed += fabs(ocf_ios_ramp_extrapolate(&t, 3, way ? 1.0 : 3.0) / stair[i + 2] - 1) > 0.002;
        }
        ocf_ios_ramp_frame(&t, (20000 + 33 * (int64_t)i) * ms, stair[i]);
      }
      CHECK(missed == 0);
    }
    // a hold longer than OCF_IOS_STAIR_MAX after the steps: the last said, no step guessed
    {
      struct ocf_ios_ramp h = { 0 };
      const double held[] = { 1.0, 1.0, 1.0, 1.024, 1.024, 1.024, 1.048, 1.048, 1.048, 1.048, 1.048 };
      for (unsigned i = 0; i < 11; i++) ocf_ios_ramp_frame(&h, (30000 + 33 * (int64_t)i) * ms, held[i]);
      CHECK(ocf_ios_ramp_extrapolate(&h, 1, 3.0) == 1.048);
    }
    // a ramp of a step every frame: as before
    struct ocf_ios_ramp q = { 0 };
    for (int i = 0; i < 6; i++) ocf_ios_ramp_frame(&q, (9000 + 33 * i) * ms, 3.0 - 0.06 * i);
    CHECK(fabs(ocf_ios_ramp_extrapolate(&q, 1, 1.0) - 2.70 * 2.70 / 2.76) < 1e-9);
  }
  {
    // camera-zoom2: a hold's end eased over OCF_HOLD_END_NS, not in two frames
    for (int pass = 0; pass < 2; pass++) {
      struct ocf_zoom_ease e = { 0 };
      bool forced = false;
      double shown = 0, largest = 0, before;
      uint64_t t = 1000000000ull;
      e.own = true;
      e.end_ease = pass == 1;
      ocf_zoom_ease_step(&e, 3.0, 3.21, t, &forced);  // held by the HAL's picture, 1.07 over what iOS asks
      for (int i = 0; i < 4; i++) {
        t += 33333333;
        ocf_zoom_ease_step(&e, 3.0, 3.21, t, &forced);
      }
      before = 3.21;
      int frames = 0;
      for (int i = 0; i < 30; i++) {
        t += 33333333;
        shown = ocf_zoom_ease_step(&e, 3.0, 1.0, t, &forced);  // the wider picture came: no floor above
        largest = fmax(largest, before / shown);
        frames += shown > 3.0 * 1.001;
        before = shown;
      }
      CHECK(fabs(shown - 3.0) < 1e-6);                                            // gets there
      if (pass == 0) {
        CHECK(largest > 1.025);                                                   // as before: a few frames' steps
      } else {
        CHECK(largest < 1.01 && frames >= 10 && frames <= 13);                    // about 400 ms of even steps
      }
    }
  }

  // zm140 1x -> 0.5x: the ultra-wide master at once, iOS's crop 1.775 -> 1 over 7 frames, the wide's picture until
  // the 8th. camera-lens23 placed for the target: the first frame 1.5-1.8 times tighter on the screen (recorded >1.52)
  struct replay a = replay_switch(1.0, RAMP_BASE_UW, 1.775, 1.0, 7, field_wide_then_uw, 40, 0);
  CHECK(a.step_max > 1.5);
  for (int place = 1; place <= 2; place++) {
    a = replay_switch(1.0, RAMP_BASE_UW, 1.775, 1.0, 7, field_wide_then_uw, 40, place);
    CHECK(a.over_ios <= (place == 1 ? 1.005 : 1.06) && a.cover_min >= (place == 1 ? 0.995 : 0.96) &&
        a.forced == 0);
    CHECK(fabs(a.shown_end - 0.563) < 0.01);                                      // the UW's 0.6: its own field
  }
  // zm140 4x -> 8x on the 3x camera: iOS's crop 1 -> 2.10 over 9 frames, the HAL's 3x then its 5x. camera-lens23: the
  // 4.3x picture at half the screen, black around it (recorded frame 677)
  a = replay_switch(4.30, RAMP_BASE_TELE, 7.634, 16.0, 9, field_tele_to_5x, 40, 0);
  CHECK(a.cover_min < 0.6);
  for (int place = 1; place <= 2; place++) {
    a = replay_switch(4.30, RAMP_BASE_TELE, 7.634, 16.0, 9, field_tele_to_5x, 40, place);
    CHECK(a.cover_min >= 0.995 && a.over_ios <= (place == 1 ? 1.005 : 1.06) && fabs(a.shown_end - 9.01) < 0.05);
  }
  // zm140 8x -> 1x: the wide master at once, iOS's crop 9.01 -> 1 over 14 frames, the 5x's picture until the wide's
  // at 230 ms. camera-lens23: 9.28 x iOS's crop on the screen (recorded: a close-up, then 15-35% steps and the cut)
  a = replay_switch(9.01, RAMP_BASE_WIDE, 16.0, 1.775, 14, field_tele_then_wide, 50, 0);
  CHECK(a.step_max > 1.5);
  for (int place = 1; place <= 2; place++) {
    a = replay_switch(9.01, RAMP_BASE_WIDE, 16.0, 1.775, 14, field_tele_then_wide, 50, place);
    CHECK(a.over_ios <= (place == 1 ? 1.005 : 1.06) && a.cover_min >= (place == 1 ? 0.995 : 0.96) &&
        a.forced == 0);
    CHECK(fabs(a.shown_end - 1.0) < 0.01);
  }
  // zm140 1x -> 4x: the 3x master at once, iOS's zoom 1.775 -> 7.634 over 10 frames (under the 3x's base: shown
  // whole), the HAL's own ramp to 4.3x
  for (int place = 0; place <= 2; place++) {
    a = replay_switch(1.0, RAMP_BASE_TELE, 1.775, 7.634, 10, field_wide_then_tele, 40, place);
    CHECK(a.over_ios <= 1.005 && a.cover_min >= 0.995 && fabs(a.shown_end - 4.30) < 0.02);
    if (a.over_ios > 1.005 || a.cover_min < 0.995 || a.forced)
      printf("  1x -> 4x place %d: step %.3f cover %.3f forced %d end %.3f\n", place, a.step_max, a.cover_min, a.forced,
          a.shown_end);
  }
  // camera-lens25: the model's zooms, the delay between them and the crop, a guess's lower bound
  {
    struct ocf_ios_ramp mo = { 0 }, sa = { 0 };
    struct ocf_ios_guess g;

    CHECK(ocf_ios_delay_match(&mo, 16.0) == -1);
    ocf_ios_ramp_frame(&mo, 1000 * ms, 16.0);
    CHECK(ocf_ios_delay_match(&mo, 16.0) == -1);                                            // a lone entry: nothing
    ocf_ios_ramp_frame(&mo, 1033 * ms, 16.0);
    ocf_ios_ramp_frame(&mo, 1066 * ms, 15.2);
    ocf_ios_ramp_frame(&mo, 1100 * ms, 14.06);
    CHECK(ocf_ios_delay_match(&mo, 15.2) == 1 && ocf_ios_delay_match(&mo, 14.06) == 0);
    CHECK(ocf_ios_delay_match(&mo, 16.0) == -1 && ocf_ios_delay_match(&mo, 3.0) == -1);   // at rest: several; none
    CHECK(ocf_ios_ramp_back(&mo, 3, &z) && z == 16.0 && !ocf_ios_ramp_back(&mo, 4, &z));
    CHECK(fabs(ocf_ios_zoom_floor(16, 2, 1) - (2 + 14 * OCF_IOS_GUESS_SHARE)) < 1e-12 && ocf_ios_zoom_floor(16, 2, 0) == 16);
    CHECK(ocf_ios_zoom_floor(2, 16, 3) == 2 && ocf_ios_zoom_floor(16, 0, 3) == 16);        // a zoom in: none
    // the crops said up to 1033 ms (the model 2 frames ahead of them): 1066 and 1100 known, 1133 asked of the handler
    ocf_ios_ramp_frame(&sa, 1000 * ms, 16.0);
    ocf_ios_ramp_frame(&sa, 1033 * ms, 16.0);
    ocf_ios_zoom_guess(&sa, &mo, true, 2, 1033 * ms, 2.0, &g);
    CHECK(g.how == OCF_IOS_SAID && g.zoom == 16.0 && g.lo == 16.0);
    ocf_ios_zoom_guess(&sa, &mo, true, 2, 1066 * ms, 2.0, &g);
    CHECK(g.how == OCF_IOS_KNOWN && g.zoom == 15.2 && g.lo == 14.06 && g.predict == 0);  // bound: a frame newer
    CHECK(ocf_ios_place_lo(&g, 16.0, 15.2 / 16.0) == 14.06 / 16.0);                    // under 1: kept
    CHECK(ocf_ios_place_lo(&g, 10.0, 1.52) == 1.52);                                     // over 1: none
    ocf_ios_zoom_guess(&sa, &mo, true, 2, 1100 * ms, 2.0, &g);
    CHECK(g.how == OCF_IOS_KNOWN && g.zoom == 14.06);
    ocf_ios_zoom_guess(&sa, &mo, true, 2, 1133 * ms, 2.0, &g);
    CHECK(g.how == OCF_IOS_GUESS && g.predict == 1 && g.rest == 14.06 && g.lo < g.zoom && g.zoom < 14.06);
    ocf_ios_zoom_predicted(&g, 12.69, 2.0);
    CHECK(g.how == OCF_IOS_PREDICTED && g.zoom == 12.69 && g.lo == 12.69);
    ocf_ios_zoom_guess(&sa, &mo, true, 2, 1133 * ms, 2.0, &g);
    ocf_ios_zoom_predicted(&g, 0, 2.0);                                                    // not ramping: its last
    CHECK(g.how == OCF_IOS_GUESS && g.zoom == 14.06 && fabs(g.lo - (2 + 12.06 * OCF_IOS_GUESS_SHARE)) < 1e-9);
    ocf_ios_zoom_guess(&sa, &mo, true, -1, 1066 * ms, 2.0, &g);                            // the delay not known
    CHECK(g.how == OCF_IOS_GUESS && g.predict == 0 && g.zoom == 16.0 && fabs(g.lo - (2 + 14 * OCF_IOS_GUESS_SHARE)) < 1e-9);
    ocf_ios_zoom_guess(&sa, &mo, false, -1, 1066 * ms, 2.0, &g);                           // no delay: the handler's
    CHECK(g.how == OCF_IOS_GUESS && g.predict == 1);
    // a delay longer than the model ring (camera-lens26: its crop asked of the handler one frame on, not 2^32 frames)
    struct ocf_ios_ramp one = { 0 };
    ocf_ios_ramp_frame(&one, 1033 * ms, 16.0);
    ocf_ios_zoom_guess(&sa, &one, true, 5, 1066 * ms, 2.0, &g);
    CHECK(g.how == OCF_IOS_GUESS && g.predict == 1);
    ocf_ios_zoom_guess(&(struct ocf_ios_ramp){ 0 }, &mo, true, 2, 1066 * ms, 2.0, &g);
    CHECK(g.how == OCF_IOS_NONE && g.zoom == 0);                                           // nothing said
  }
  // zm141 8x -> 1x: camera-lens24 guessed the crops ahead from the last steps: black around the 5x's picture (recorded
  // 88% and 78% of the width). camera-lens25: the crops of the frames within iOS's delay known, the ones past it the
  // handler's: none; without a handler the guess's bound
  for (int delay = 1; delay <= 3; delay++) {
    for (int ahead = 1; ahead <= 3; ahead++) {
      const double end = 2.0 / RAMP_BASE_WIDE;

      a = replay_zm141(delay, ahead, true, true, 0);
      CHECK(a.cover_min < 0.92);
      for (int primed = 0; primed <= 1; primed++) {
        for (int handler = 0; handler <= 1; handler++) {
          a = replay_zm141(delay, ahead, handler, primed, 1);
          CHECK(fabs(a.shown_end - end) < 0.01);
          if (primed && (handler || ahead <= delay)) {
            // the delay learned on a switch before: each crop known (or the handler's), no black, 9% a frame; 2 frames
            // past the delay, before the handler ramps, the guess's bound (a frame 15% tighter)
            CHECK(a.cover_min >= 0.995 && a.over_ios <= (ahead <= delay + 1 ? 1.005 : 1.07));
          } else if (handler) {
            // the first switch, before the delay is learned: the guesses' bound, a few frames tighter
            CHECK(a.cover_min >= 0.98 && a.over_ios <= 1.15);
          }
        }
      }
    }
  }
  // zm143 (camera-lens26): 8x -> 1x on the wide alone (the guard) and 1x -> 0.5x with the ultra wide late; the delay
  // learned (or kept) a frame off iOS's. camera-lens27: no black whatever the delay used
  for (int delay = 0; delay <= 2; delay++) {
    for (int used = -3; used <= 3; used++) {
      if (used == -1) continue;
      for (int ahead = 1; ahead <= 2; ahead++) {
        // a delay learned (even from crops a little off the model's): 9% a frame; one kept wrong: no black
        a = replay_ramp(zm141_tele_wide, ZM141_N, field_wide29_then_wide, delay, used, ahead, true);
        CHECK(a.cover_min >= 0.995 && (used >= 0 && used != delay ? a.over_ios < 1.4 : a.over_ios <= (used == -3 ? 1.01 : 1.005)));
        a = replay_ramp(zm143_wide_uw, 12, field_wide_late_uw, delay, used, ahead, true);
        CHECK(a.cover_min >= 0.995 && a.over_ios <= 1.005);
        CHECK(fabs(a.shown_end - 1.0 / RAMP_BASE_WIDE) < 0.01);
      }
    }
  }
  // zm144 (camera-lens28): with the lens guard the steady 4x and 8x show 4.30 and 9.01 (the wide's 2.90x cropped 1.48
  // and 3.11), not the HAL's 2.90x (camera-lens27); iOS's ramp to 8x and the 8x -> 1x at most 9% a frame, no black
  {
    double steady, at4, at8;

    a = replay_guard(false, &steady, &at4, &at8);
    CHECK(fabs(at4 - 2.90) < 0.02 && fabs(at8 - 2.90) < 0.02 && steady > 1.45 && a.step_max > 3);
    a = replay_guard(true, &steady, &at4, &at8);
    CHECK(fabs(at4 - 4.30) < 0.01 && fabs(at8 - 9.01) < 0.01 && steady < 1.005);
    CHECK(a.over_ios <= 1.005 && a.cover_min >= 0.995 && !a.forced && fabs(a.shown_end - 2.0 / RAMP_BASE_WIDE) < 0.01);
  }
  // zm145 (camera-lens29): the direct 4x -> 0.5x with 4 frames dropped in the hand-over
  for (int delay = 1; delay <= 2; delay++) {
    for (int ahead = 1; ahead <= 2; ahead++) {
      a = replay_drops(1, delay, ahead);
      CHECK(a.over_ios <= 1.005 && a.cover_min >= 0.995 && fabs(a.shown_end - 0.563) < 0.01);
    }
  }
  // camera-lens30: what is shown follows iOS's own ramp (an iPhone's animation) where the picture covers it; behind it
  // (the wide's 2.90x until the ultra wide's comes) at most a tenth faster than iOS moves, then the ease. camera-lens29
  // (the ease of 9% a frame alone): 4.38 times off iOS, 17 frames after iOS's ramp ended
  a = replay_drops(1, 1, 1);
  CHECK(a.ios_ratio < 2.0 && a.settle <= 6);
  {
    double steady, at4, at8;

    // the guarded 8x -> 1x: with iOS from its first frame. camera-lens40 (RAMP_SKIP): iOS's skip of its ramp (5.58 ->
    // 3.66) spread over the frames after: at most 1.16 behind it, its largest step 1.37 (1.52 followed as it came)
    for (int sk = 0; sk <= 1; sk++) {
      ramp_skip = sk;
      a = replay_guard(true, &steady, &at4, &at8);
      CHECK(sk ? a.ios_ratio < 1.2 && a.settle == 0 && a.step_max < 1.4 : a.ios_ratio < 1.06 && a.settle == 0);
    }
  }
  for (int sk = 0; sk <= 1; sk++) {                          // camera-lens40: zm141's 12.69 -> 8.63 a skip
    ramp_skip = sk;
    a = replay_ramp(zm141_tele_wide, ZM141_N, field_wide29_then_wide, 1, -2, 1, true);
    CHECK(sk ? a.ios_ratio < 1.2 && a.settle == 0 && a.step_max < 1.4 : a.ios_ratio < 1.05 && a.settle == 0);
  }
  ramp_skip = false;
  drop_unbound = true;                                       // camera-lens34's bound alone takes it near
  a = replay_drops(0, 1, 1);
  drop_unbound = false;
  CHECK(a.over_ios > 1.2);                                   // camera-lens28: placed for crops iOS had not reached
  // zm147 (camera-lens32): the handler's prediction 2 frames ahead of iOS's crop at the switch (8x -> 1x under the
  // guard): placed for it, the picture 1.5 times tighter, then back; bounded by the model's own steps: with iOS
  for (int lead = 0; lead <= 2; lead++) {
    for (int sk = 0; sk <= 1; sk++) {
      ramp_skip = sk;
      a = replay_zm147(lead, true);
      CHECK(a.cover_min >= 0.995 && a.over_ios <= 1.005 && fabs(a.shown_end - 1.127) < 0.01 &&
          (sk ? a.ios_ratio < 1.2 && a.step_max < 1.4 : a.ios_ratio < 1.06));
    }
  }
  // camera-lens40: zm157's 8x -> 1x: lens39 (no RAMP_SKIP) stepped 1.52 at 196 ms (the recording's frame 893) and
  // back 1.14 at 308 ms (frame 906); with it no step over 1.4, none back, at 1.13 by 542 ms as iOS
  for (int sk = 0; sk <= 1; sk++) {
    ramp_skip = sk;
    struct replay z = replay_zm157_8to1();

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("zm157 8->1 skip %d: step %.3f, back %.3f, end %.3f, ios ratio %.3f\n", sk, z.step_max, z.forced / 1000.0,
             z.shown_end, z.ios_ratio);
    if (sk)
      CHECK(z.step_max < 1.4 && z.forced / 1000.0 < 1.005 && z.ios_ratio < 1.2 && fabs(z.shown_end - 1.13) < 0.01 &&
            z.settle == 0);
    else
      CHECK(z.step_max > 1.5 && z.forced / 1000.0 > 1.1 && z.ios_ratio > 1.7 && fabs(z.shown_end - 1.13) < 0.01);
  }
  ramp_skip = false;
  a = replay_zm147(2, false);
  CHECK(a.over_ios > 1.3);
  // zm150 (camera-lens34): its model 2 frames into the ramp, camera-lens33's bound (2 times its steps a frame
  // predicted) let 4.02 through where iOS cropped 7.92 (1.61 tighter); one model step on the guarded wide: with iOS
  z147 = zm150_tele_wide;
  for (int lead = 0; lead <= 3; lead++) {
    for (int sk = 0; sk <= 1; sk++) {
      ramp_skip = sk;
      a = replay_zm147(lead, true);
      CHECK(a.cover_min >= 0.995 && a.over_ios <= 1.01 && fabs(a.shown_end - 1.127) < 0.01 &&
          (sk ? a.ios_ratio < 1.2 && a.step_max < 1.4 : a.ios_ratio < 1.03));
    }
  }
  ramp_skip = false;
  a = replay_zm147(3, false);
  CHECK(a.over_ios > 1.3);
  // with RAMP_SKIP (camera-lens40) that, a step past the ramp's, is spread as a skip: within 1.4 a frame
  ramp_skip = true;
  a = replay_zm147(3, false);
  CHECK(a.step_max < 1.4);
  ramp_skip = false;
  // zm155: the delay learned 0 at the ramp's start (the last ramp's end)
  z147 = zm155_tele_wide, z147_learn0 = 0;
  for (int lead = 0; lead <= 3; lead++) {
    a = replay_zm147(lead, true);
    CHECK(a.cover_min >= 0.995 && a.over_ios <= 1.02 && a.ios_ratio < 1.05 && fabs(a.shown_end - 1.127) < 0.01);
  }
  z147_learn0 = -1;
  z147 = zm147_tele_wide;
  // zm148 (camera-lens33): the direct 4x -> 0.5x, the handler 2 frames ahead at its first frames (3.65 where iOS
  // cropped 7.03), the wide's 2.90x until 240 ms: bounded (camera-lens32: 4 times the model's steps, the handler's
  // prediction covered: 1.45 tighter, then 0.54 back), steps within iOS's. Not fixed: behind the wide's 2.90x the picture
  // 1.56 tighter than iOS on the ultra wide's first frame, caught up a tenth faster than iOS moves (zm148's 1.62 to 1.47)
  drop_table = zm148_uw, drop_table_n = 16, drop_uw_j = 6, drop_ahead_first = 4, drop_n = 0;
  for (int lead = 0; lead <= 2; lead++) {
    drop_lead = lead;
    a = replay_drops(2, 2, 2);
    CHECK(a.cover_min >= 0.995 && a.over_ios <= 1.005 && a.ios_ratio < 1.65 && a.settle <= 1 && fabs(a.shown_end - 0.563) < 0.01);
  }
  // zm151 (camera-lens35): the telephoto's 4.45x before the tap, in the wide's units: strict from the first frame,
  // within a step of iOS on the first 3 (camera-lens34 took it in the ultra wide's: its first frame not strict)
  drop_lead = 2;
  drop_pre_field = 1.04 * 4.30;
  a = replay_drops(2, 2, 2);
  CHECK(a.cover_min >= 0.995 && drop_early < 1.10);
  // zm153 (camera-lens36): the gap after the first frame, no worse
  drop_table = zm153_uw, drop_table_n = 15, drop_uw_j = 5, drop_slots = gap_zm153, drop_n = 1, drop_gaps = true;
  for (int lead = 0; lead <= 3; lead++) {
    drop_lead = lead;
    a = replay_drops(2, 2, 2);
    CHECK(a.cover_min >= 0.995 && drop_early < 1.10 && a.over_ios <= 1.01);
  }
  // zm155 (camera-lens38): the 4x -> 0.5x with the delay learned 0 at the tap (camera-lens36: 4.23 where iOS cropped 7.03)
  drop_learn0 = 0;
  for (int lead = 0; lead <= 3; lead++) {
    drop_lead = lead;
    a = replay_drops(2, 2, 2);
    CHECK(a.cover_min >= 0.995 && drop_early < 1.10 && a.over_ios <= 1.02);
  }
  drop_table = zm155_8uw, drop_table_n = 14, drop_uw_j = 7;
  for (int lead = 0; lead <= 3; lead++) {
    drop_lead = lead;
    a = replay_drops(2, 2, 2);
    CHECK(a.cover_min >= 0.995 && drop_early < 1.10 && a.over_ios <= 1.02);
  }
  drop_table = zm153_uw, drop_table_n = 15, drop_uw_j = 5;
  drop_learn0 = -1;
  drop_lead = 2, drop_table = zm148_uw, drop_table_n = 16, drop_uw_j = 6, drop_n = 0;
  drop_slots = drops_zm145, drop_gaps = false;
  drop_pre_field = 0;
  drop_unbound = true;
  a = replay_drops(2, 2, 2);
  CHECK(a.over_ios > 1.15);
  drop_table = NULL, drop_lead = 0, drop_uw_j = 5, drop_ahead_first = 0, drop_unbound = false;
  drop_slots = drops_zm145, drop_n = 4, drop_gaps = false;
  // zm151 (camera-lens35): the direct 0.5x -> 8x shown at least 95% of the field iOS asks (camera-lens34: 0.18)
  {
    double step;

    CHECK(replay_zm151(false, &step) >= 0.95 - 1e-9);
    CHECK(replay_zm151(true, &step) < 0.3);
  }
  // zm153 (camera-lens36): the frame after the 60 ms gap of the 4x -> 0.5x, the trace's numbers: iOS said 8.00 (not yet
  // moving), the model's last 5.64 after its 7.03 (a step of 0.22), a frame predicted, the handler's 4.23 where iOS
  // cropped 7.03; the HAL's picture the guarded wide's 2.90x, as the frame before: at most 1.05 a frame past the said
  // under 8.00 (1.02 off iOS). Not steady (camera-lens35's): bounded about the model's 5.64 alone, 1.25 off as on the phone
  // camera-lens38: with no delay learned (zm155: 0, unbounded) the same; the guarded wide's room off: 1.25 off
  for (int strict = 0; strict <= 1; strict++) {
    for (int bounded = 0; bounded <= 1; bounded++) {
      struct ocf_ios_guess g = { .how = OCF_IOS_GUESS, .predict = 1, .bounded = bounded, .rest = 5.64,
          .step = log(7.03 / 5.64), .said = 8.00, .ahead = 3, .strict = strict, .steady = true, .zoom = 4.23 };

      ocf_ios_zoom_predicted(&g, 4.23, 1.0);
      CHECK(strict && bounded ? g.zoom > 7.03 / 1.05 && g.zoom <= 8.00 && g.lo <= g.zoom : 7.03 / g.zoom > 1.2);
    }
  }
  // zm149 (camera-lens33): the video's 4x with the model not fed: placed for iOS's said crops, no black; the stale
  // model taken (camera-lens32): placed for 0.26 where iOS crops 1.04 (on the phone, the hold shrank the picture on black)
  a = replay_zm149(false);
  CHECK(a.cover_min >= 0.995 && a.ios_ratio < 1.25 && a.settle <= 2 && fabs(a.shown_end - 4.30 * 7.9 / 7.63) < 0.02);
  a = replay_zm149(true);
  CHECK(a.ios_ratio > 1.4 && a.settle > 15);
  // camera-lens31 (zm146): the frames given counted; the zm145 drops (not noted) and zm146's gap at the master change
  // (no frame at all); counted by time and with the drops alone, the gap's frame placed a frame too far on
  for (int delay = 1; delay <= 2; delay++) {
    for (int ahead = 1; ahead <= 2; ahead++) {
      a = replay_drops(2, delay, ahead);
      CHECK(a.over_ios <= 1.005 && a.cover_min >= 0.995 && a.ios_ratio < 2.0 && fabs(a.shown_end - 0.563) < 0.01);
    }
  }
  drop_slots = gap_zm146, drop_n = 2, drop_gaps = true;                      // the master change's gap, and one in the ramp
  for (int delay = 1; delay <= 2; delay++) {
    for (int ahead = 1; ahead <= 2; ahead++) {
      a = replay_drops(2, delay, ahead);
      CHECK(a.over_ios <= 1.005 && a.cover_min >= 0.995 && fabs(a.shown_end - 0.563) < 0.01);
    }
  }
  a = replay_drops(1, 1, 1);
  // camera-lens30: the gap taken for a step (1.046 of iOS's); camera-lens34: within the bound of one model step
  CHECK(a.over_ios <= 1.005);
  drop_slots = drops_zm145, drop_n = 4, drop_gaps = false;
  {
    struct ocf_ios_drops s = { 0 };
    unsigned n = 0;

    CHECK(!ocf_ios_sent_ahead(&s, 1000000000, 1100000000, &n) && !ocf_ios_sent_ahead(NULL, 1, 2, &n));
    for (int i = 0; i < 5; i++) ocf_ios_drop_note(&s, 1000000000 + i * 33333333);
    // said up to the second; the frames given after it: the 3rd and 4th, then this one (the 5th's time)
    CHECK(ocf_ios_sent_ahead(&s, 1033333333, 1133333332, &n) && n == 3);
    CHECK(ocf_ios_sent_ahead(&s, 1033333333, 1200000000, &n) && n == 4);           // a gap after the 5th: no step
    CHECK(!ocf_ios_sent_ahead(&s, 900000000, 1200000000, &n));                     // the ring not back to it
  }
  // ocf_ios_drops_between: the drops after the last said and before the frame placed
  {
    struct ocf_ios_drops d = { 0 };

    CHECK(ocf_ios_drops_between(&d, 0, 100) == 0 && ocf_ios_drops_between(NULL, 0, 100) == 0);
    for (int i = 1; i <= 20; i++) ocf_ios_drop_note(&d, i * 10);
    CHECK(ocf_ios_drops_between(&d, 150, 200) == 4 && ocf_ios_drops_between(&d, 0, 1000) == OCF_IOS_DROPS_N);
    ocf_ios_drop_note(&d, 0);
    CHECK(ocf_ios_drops_between(&d, 0, 1000) == OCF_IOS_DROPS_N);
  }
}

// camera-lens37: the cut's alignment. A textured picture and the same shifted by (SX, SY) pixels of 960x720 (the new
// camera's subject SX to the right of the old's): ocf_thumb_match gives the window's shift that brings it back
// value noise in cells of 24 pixels, blended (no period: a scene, not a pattern)
static double al_cell(int cx, int cy) { return (double)((((uint32_t)cx * 73856093u) ^ ((uint32_t)cy * 19349663u)) * 2654435761u >> 24); }

static uint8_t al_pic(int x, int y)
{
  int cx = (int)floor(x / 24.0), cy = (int)floor(y / 24.0);
  double fx = x / 24.0 - cx, fy = y / 24.0 - cy;
  double v = al_cell(cx, cy) * (1 - fx) * (1 - fy) + al_cell(cx + 1, cy) * fx * (1 - fy) + al_cell(cx, cy + 1) * (1 - fx) * fy +
      al_cell(cx + 1, cy + 1) * fx * fy;
  return (uint8_t)(v < 0 ? 0 : v > 255 ? 255 : v);
}

static void al_thumb(int sx, int sy, int gain, uint8_t *thumb)
{
  static uint8_t img[720 * 960];

  for (int y = 0; y < 720; y++)
    for (int x = 0; x < 960; x++) {
      int v = al_pic(x - sx, y - sy) + gain;
      img[y * 960 + x] = (uint8_t)(v < 0 ? 0 : v > 255 ? 255 : v);
    }
  ocf_luma_thumb(img, 960, 960, 720, thumb);
}

static void test_cut_align(void)
{
  static uint8_t a[OCF_THUMB_W * OCF_THUMB_H], b[OCF_THUMB_W * OCF_THUMB_H];
  struct ocf_thumb_found m;

  al_thumb(0, 0, 0, a);
  al_thumb(29, -14, 18, b);                                     // 3% right, 2% up, the new camera 18 levels brighter
  CHECK(ocf_thumb_match(a, b, 1, &m) && fabs(m.dx - 29.0 / 960) < 0.004 && fabs(m.dy + 14.0 / 720) < 0.004);
  al_thumb(-45, 20, 0, b);
  CHECK(ocf_thumb_match(a, b, 1, &m) && fabs(m.dx + 45.0 / 960) < 0.004 && fabs(m.dy - 20.0 / 720) < 0.004);
  al_thumb(0, 0, 0, b);                                         // no step: no shift
  CHECK(ocf_thumb_match(a, b, 1, &m) ? fabs(m.dx) < 0.002 && fabs(m.dy) < 0.002 : m.dx == 0 && m.dy == 0);
  al_thumb(150, 0, 0, b);                                       // past the search (15%, 12% of the width): none
  CHECK(!ocf_thumb_match(a, b, 1, &m) && m.dx == 0 && m.dy == 0 && m.why != NULL);
  memset(a, 90, sizeof(a)), memset(b, 90, sizeof(b));           // a flat picture: none
  CHECK(!ocf_thumb_match(a, b, 1, &m) && m.why != NULL && strcmp(m.why, "a flat picture") == 0);
  for (size_t i = 0; i < sizeof(b); i++) b[i] = (uint8_t)((i * 2654435761u) >> 24);   // another picture: none
  al_thumb(0, 0, 0, a);
  CHECK(!ocf_thumb_match(a, b, 1, &m) && m.ncc < OCF_ALIGN_NCC);
  al_thumb(0, 0, 0, b);                                         // fields too far apart: none
  CHECK(!ocf_thumb_match(a, b, 2.5, &m) && m.dx == 0);
  {
    // the whole frame (no spare field): made smaller about its middle, shifted, inside the frame, even
    uint32_t x = 0, y = 0, w = 1920, h = 1440;

    ocf_align_window(1920, 1440, &x, &y, &w, &h, 0.03, -0.02);
    CHECK(x + w <= 1920 && y + h <= 1440 && w >= (uint32_t)(1920 / OCF_ALIGN_ZOOM_MAX) - 2 && x % 2 == 0 && y % 2 == 0 &&
        w % 2 == 0 && h % 2 == 0 && x == 112 && y == 16 && w == 1804 && h == 1354);
    // a window with spare field: shifted, not made smaller
    x = 240, y = 180, w = 1440, h = 1080;
    ocf_align_window(1920, 1440, &x, &y, &w, &h, 0.03, -0.02);
    CHECK(w == 1440 && h == 1080 && x == 240 + 42 && y == 180 - 22);
    // more than OCF_ALIGN_ZOOM_MAX allows: clamped at the edge, never past it
    x = 0, y = 0, w = 1920, h = 1440;
    ocf_align_window(1920, 1440, &x, &y, &w, &h, -0.5, 0.5);
    CHECK(x == 0 && y + h <= 1440 && w < 1920);
  }
}

// camera-lens39: zm156's 8 cuts between the ultra-wide (the HAL's camera 2) and the wide (5), as the log gave them: each
// thumbnail's field (the placed picture's zoom: the HAL picture's own, or the buffer's when it is cropped), the HAL
// camera's own zoom (how coarse its noise is once scaled), the mean luma. The scene: value noise of two sizes (the
// ultra-wide's finer one softer), a parallax shift, sensor noise per HAL pixel. Guesses, marked: the noise, contrast
// and parallax, picked so lens38's matcher gives zm156's "difference" range (0.46-1.32, none matched).
static double z6_vn(double x, double y, double cell, uint32_t salt)
{
  double gx = x / cell, gy = y / cell;
  int cx = (int)floor(gx), cy = (int)floor(gy);
  double fx = gx - cx, fy = gy - cy;

  return (al_cell(cx + (int)salt, cy) * (1 - fx) * (1 - fy) + al_cell(cx + 1 + (int)salt, cy) * fx * (1 - fy) +
             al_cell(cx + (int)salt, cy + 1) * (1 - fx) * fy + al_cell(cx + 1 + (int)salt, cy + 1) * fx * fy) / 255.0;
}

#define Z6_W 900
#define Z6_H 675
// the placed picture at zoom Z (the wide's 1x: 1) of a camera at its own zoom F, shifted by (PX, PY) of its width/height
static void z6_render(uint8_t *img, double z, double f, double px, double py, double mean, double amp, double sharp,
    double sigma, uint32_t seed)
{
  double up = Z6_W / 1920.0 * z / f;   // the buffer's pixels a HAL pixel

  up = up < 1 ? 1 : up;
  for (int y = 0; y < Z6_H; y++)
    for (int x = 0; x < Z6_W; x++) {
      double sx = ((x + 0.5) / Z6_W - 0.5 - px) / z, sy = ((y + 0.5) / Z6_H - 0.5 - py) * 0.75 / z;
      double v = 0.4 * z6_vn(sx, sy, 1 / 5.0, 104729) + 0.35 * z6_vn(sx, sy, 1 / 20.0, 0) +
          0.25 * (0.5 + sharp * (z6_vn(sx, sy, 1 / 80.0, 7919) - 0.5));
      uint32_t h = ((uint32_t)(int)floor(x / up) * 73856093u) ^ ((uint32_t)(int)floor(y / up) * 19349663u) ^ (seed * 83492791u);
      double n = ((double)((h * 2654435761u) >> 8) / 16777216.0 - 0.5) * 3.4641 * sigma;   // uniform, std SIGMA
      double l = mean + amp * (v - 0.5) * 2 + n;

      img[y * Z6_W + x] = (uint8_t)(l < 0 ? 0 : l > 255 ? 255 : l + 0.5);
    }
}

// lens38's match, kept here to show why zm156's cuts found none: a 2x2 point a cell, the mean absolute difference over
// +-8%, rejected past 0.5 of the picture's own spread, at the search's edge or not 0.8 of no shift's
static bool z6_lens38(const uint8_t *a, const uint8_t *b, double *score)
{
  uint8_t ta[OCF_THUMB_W * OCF_THUMB_H], tb[OCF_THUMB_W * OCF_THUMB_H];
  const int rx = 8, ry = 6;
  double best = 1e18, zero = 0, flat = 0, mean = 0;
  int bx = 0, by = 0, n = 0;

  for (int ty = 0; ty < OCF_THUMB_H; ty++)
    for (int tx = 0; tx < OCF_THUMB_W; tx++) {
      int r = (ty * 2 + 1) * Z6_H / (OCF_THUMB_H * 2), c = (tx * 2 + 1) * Z6_W / (OCF_THUMB_W * 2);

      ta[ty * OCF_THUMB_W + tx] = (uint8_t)((a[r * Z6_W + c] + a[r * Z6_W + c + 1] + a[(r + 1) * Z6_W + c] + a[(r + 1) * Z6_W + c + 1] + 2) / 4);
      tb[ty * OCF_THUMB_W + tx] = (uint8_t)((b[r * Z6_W + c] + b[r * Z6_W + c + 1] + b[(r + 1) * Z6_W + c] + b[(r + 1) * Z6_W + c + 1] + 2) / 4);
    }
  for (int y = ry; y < OCF_THUMB_H - ry; y++)
    for (int x = rx; x < OCF_THUMB_W - rx; x++) mean += ta[y * OCF_THUMB_W + x], n++;
  mean = (int)(mean / n);
  for (int y = ry; y < OCF_THUMB_H - ry; y++)
    for (int x = rx; x < OCF_THUMB_W - rx; x++) flat += fabs(ta[y * OCF_THUMB_W + x] - mean);
  flat /= n;
  for (int sy = -ry; sy <= ry; sy++)
    for (int sx = -rx; sx <= rx; sx++) {
      double ma = 0, mb = 0, d = 0;

      for (int y = ry; y < OCF_THUMB_H - ry; y++)
        for (int x = rx; x < OCF_THUMB_W - rx; x++) ma += ta[y * OCF_THUMB_W + x], mb += tb[(y + sy) * OCF_THUMB_W + x + sx];
      ma = (int)(ma / n), mb = (int)(mb / n);
      for (int y = ry; y < OCF_THUMB_H - ry; y++)
        for (int x = rx; x < OCF_THUMB_W - rx; x++) d += fabs((ta[y * OCF_THUMB_W + x] - ma) - (tb[(y + sy) * OCF_THUMB_W + x + sx] - mb));
      d /= n;
      zero = sx == 0 && sy == 0 ? d : zero;
      if (d < best) best = d, bx = sx, by = sy;
    }
  *score = best / flat;
  return !(flat < 4 || bx == -rx || bx == rx || by == -ry || by == ry || best > 0.5 * flat || best > 0.8 * zero);
}

static void test_cut_align_zm156(void)
{
  // zm156's cuts in order: the HAL's camera before and after, each thumbnail's field (the trace's shown / crop, at least
  // the HAL picture's own zoom: zm156 07:17:38 "0.99x, crop 1.21, ... cam 5 ..., black: 99%" -> "0.97x, crop 1.13,
  // ... cam 2": the wide's whole picture 1.00, the ultra-wide's cropped to 0.858), the HAL cameras' own zooms, the
  // trace's Y; the cell spread of the screen recording's frames at those Y (zm156a: 17.5, 10.5, 6); the parallax a
  // guess (the recording's 5 -> 2 pairs best matched 6% along the lenses' side, the 2 -> 5 ones -3%)
  static const struct { int from, to; double zo, zn, fo, fn, y, spread, px, py, logged; } cut[8] = {
    { 5, 2, 1.00, 0.858, 1.00, 0.60, 37, 17.5, 0.06, 0.01, 0.85 }, { 2, 5, 1.00, 1.00, 0.93, 1.00, 19, 10.5, -0.03, -0.005, 0.71 },
    { 5, 2, 1.00, 0.858, 1.00, 0.60, 37, 17.5, 0.06, 0.01, 0.86 }, { 2, 5, 4.42, 4.31, 0.63, 1.06, 15, 6, -0.06, -0.01, 0.46 },
    { 5, 2, 1.00, 0.884, 1.00, 0.60, 37, 17.5, 0.06, 0.01, 0.78 }, { 2, 5, 4.29, 4.29, 0.63, 1.06, 14, 6, -0.06, -0.01, 0.58 },
    { 5, 2, 1.00, 0.563, 1.00, 0.60, 37, 17.5, 0.06, 0.01, 1.32 }, { 2, 5, 1.00, 1.00, 0.93, 1.00, 19, 10.5, -0.03, -0.005, 0.72 },
  };
  static uint8_t a[Z6_W * Z6_H], b[Z6_W * Z6_H];
  uint8_t ta[OCF_THUMB_W * OCF_THUMB_H], tb[OCF_THUMB_W * OCF_THUMB_H];
  struct ocf_thumb_found m;
  double score;

  for (int i = 0; i < 8; i++) {
    double amp = cut[i].spread / 0.24, sharp_o = cut[i].from == 2 ? 0.35 : 1, sharp_n = cut[i].to == 2 ? 0.35 : 1;
    double fields = cut[i].zn / cut[i].zo;

    z6_render(a, cut[i].zo, cut[i].fo, 0, 0, cut[i].y, amp, sharp_o, 8, 1 + 2 * (uint32_t)i);
    z6_render(b, cut[i].zn, cut[i].fn, cut[i].px, cut[i].py, cut[i].y, amp * 0.85, sharp_n, 8, 2 + 2 * (uint32_t)i);
    // lens38: none, its difference about the phone's (0.46-1.32)
    CHECK(!z6_lens38(a, b, &score) && score > 0.6 && score < 1.4);
    ocf_luma_thumb(a, Z6_W, Z6_W, Z6_H, ta);
    ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
    // lens39: the shift within 0.5% of the picture, at the fields as placed
    CHECK(ocf_thumb_match(ta, tb, fields, &m) && fabs(m.dx - cut[i].px) < 0.005 && fabs(m.dy - cut[i].py) < 0.005);
    if (getenv("REPLAY_DEBUG"))
      printf("zm156 cut %d (%d -> %d, fields %.3f): lens38 %.2f (the phone's %.2f); lens39 %.2f%% %.2f%% (%.2f %.2f) ncc %.2f "
          "unshifted %.2f\n", i + 1, cut[i].from, cut[i].to, fields, score, cut[i].logged, m.dx * 100, m.dy * 100,
          cut[i].px * 100, cut[i].py * 100, m.ncc, m.unshifted);
    if (fields < 0.8) {
      // the fields taken as the same (lens37/38): the narrower old picture against the whole new one, none
      CHECK(!ocf_thumb_match(ta, tb, 1, &m));
    }
  }
  // what must stay unmatched: another scene, sensor noise alone (the ultra-wide's at 4.4x: coarse), past the search
  z6_render(a, 1, 1, 0, 0, 37, 17.5 / 0.24, 1, 8, 1);
  ocf_luma_thumb(a, Z6_W, Z6_W, Z6_H, ta);
  z6_render(b, 1, 1, 0.3, 0.2, 37, 17.5 / 0.24, 1, 8, 2);                  // the same scene 30% / 20% away: another
  ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
  CHECK(!ocf_thumb_match(ta, tb, 1, &m) && m.dx == 0 && m.dy == 0);
  z6_render(b, 1, 1, 0.15, 0, 37, 17.5 / 0.24, 1, 8, 2);                   // 15% along the side: past the search
  ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
  CHECK(!ocf_thumb_match(ta, tb, 1, &m) && m.why != NULL && strcmp(m.why, "at the search's edge") == 0);
  for (uint32_t seed = 0; seed < 12; seed++) {
    double sigma = seed < 6 ? 8 : 40;                                       // zm156's guess; noise past the flat rule

    z6_render(a, 4.42, 0.63, 0, 0, 15, 0, 1, sigma, 10 + seed);
    z6_render(b, 4.31, 1.06, 0, 0, 15, 0, 1, sigma, 30 + seed);
    ocf_luma_thumb(a, Z6_W, Z6_W, Z6_H, ta);
    ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
    CHECK(!ocf_thumb_match(ta, tb, 4.31 / 4.42, &m));
    if (getenv("REPLAY_DEBUG"))
      printf("zm156 noise alone %u: %s ncc %.2f unshifted %.2f\n", seed, m.why ? m.why : "MATCHED", m.ncc, m.unshifted);
  }
}

// camera-lens43 (zm158's 0.5x -> 1x, the owner: "a bit of a sudden jump"): a synthetic cut from the ultra-wide (dark,
// violet, soft, noisy) to the wide (twice as bright, more contrast, sharp) whose subject is larger than the model says
// (zm158's 1.17 where iOS moved 1.03) and shifted. The scaled search finds the scale and the shift; the spread match
// brings the new frames' mean and spread to the old's; the dissolve leaves no step of the whole between two frames.
static void l43_nv12(uint8_t *img, double z, double f, double px, double py, double mean, double amp, double sharp,
    double sigma, uint32_t seed, int cb, int cr)
{
  z6_render(img, z, f, px, py, mean, amp, sharp, sigma, seed);
  for (int i = 0; i < Z6_W * (Z6_H / 2); i += 2)
    img[Z6_W * Z6_H + i] = (uint8_t)cb, img[Z6_W * Z6_H + i + 1] = (uint8_t)cr;
}

static double l43_mad(const uint8_t *a, const uint8_t *b)
{
  double d = 0;

  for (int i = 0; i < Z6_W * Z6_H; i++) d += abs(a[i] - b[i]);
  return d / (Z6_W * Z6_H);
}

// camera-lens45 (zm162): the kept frame laid through the windows while the new frames' window grows (the zoom out after
// the cut, 1.6 to 1.0 of the HAL's frame), shifted by the cut's match (4% of the window) and kept within the frame
#define L45_FW 320
#define L45_FH 240
#define L45_W 160
#define L45_H 120
static double l45_scene(double x, double y)
{
  return 128 + 50 * sin(x * 0.21) * cos(y * 0.17) + 30 * sin((x + 2 * y) * 0.05);
}

// the picture made from WIN (x, y, w, h of the HAL's frame) at the buffer's whole
static void l45_render(const double win[4], double out[L45_H][L45_W])
{
  for (int y = 0; y < L45_H; y++)
    for (int x = 0; x < L45_W; x++)
      out[y][x] = l45_scene(win[0] + (x + 0.5) * win[2] / L45_W, win[1] + (y + 0.5) * win[3] / L45_H);
}

static double l45_at(double img[L45_H][L45_W], double x, double y)
{
  int x0 = (int)floor(x - 0.5), y0 = (int)floor(y - 0.5);
  double fx = x - 0.5 - x0, fy = y - 0.5 - y0;

  if (x0 < 0 || y0 < 0 || x0 + 1 >= L45_W || y0 + 1 >= L45_H) return -1;
  return (img[y0][x0] * (1 - fx) + img[y0][x0 + 1] * fx) * (1 - fy) +
      (img[y0 + 1][x0] * (1 - fx) + img[y0 + 1][x0 + 1] * fx) * fy;
}

static void test_cut_lens45(void)
{
  static double kept[L45_H][L45_W], now[L45_H][L45_W];
  const double pic[4] = { 0, 0, L45_W, L45_H }, dx = 0.04;
  const uint32_t keep[4] = { 0, 0, L45_W, L45_H };
  double win0[4], worst_new = 0, worst_old = 0;

  for (int i = 0; i <= 6; i++) {
    double z = 1.6 * pow(1.0 / 1.6, i / 6.0), win[4] = { 0, 0, L45_FW / z, L45_FH / z }, mad = 0, mad44 = 0;
    uint32_t dst[4];
    double src[4];
    int n = 0, n44 = 0;

    // the window about the middle, shifted by DX of its width, kept within the frame (ocf_align_window's bound)
    win[0] = fmin(fmax((L45_FW - win[2]) / 2 + dx * win[2], 0), L45_FW - win[2]);
    win[1] = (L45_FH - win[3]) / 2;
    if (i == 0) {
      memcpy(win0, win, sizeof(win0));
      l45_render(win, kept);
    }
    l45_render(win, now);
    CHECK(ocf_dissolve_place(win0, pic, win, pic, keep, L45_W, L45_H, dst, src));
    for (uint32_t y = dst[1] + 1; y + 1 < dst[1] + dst[3]; y++)
      for (uint32_t x = dst[0] + 1; x + 1 < dst[0] + dst[2]; x++) {
        double k = l45_at(kept, src[0] + (x + 0.5 - dst[0]) * src[2] / dst[2],
            src[1] + (y + 0.5 - dst[1]) * src[3] / dst[3]);

        if (k >= 0) mad += fabs(k - now[y][x]), n++;
      }
    // camera-lens44's: the field's ratio about the buffer's middle
    {
      double r = win0[2] / win[2];

      for (int y = 1; y < L45_H - 1; y++)
        for (int x = 1; x < L45_W - 1; x++) {
          double k =
              l45_at(kept, L45_W / 2.0 + (x + 0.5 - L45_W / 2.0) / r, L45_H / 2.0 + (y + 0.5 - L45_H / 2.0) / r);

          if (k >= 0) mad44 += fabs(k - now[y][x]), n44++;
        }
    }
    mad = n ? mad / n : 99, mad44 = n44 ? mad44 / n44 : 99;
    worst_new = fmax(worst_new, mad), worst_old = fmax(worst_old, mad44);
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens45 dissolve frame %d: window %.0f+%.0f wide, laid %u+%u from %.1f+%.1f: MAD %.2f (lens44 %.2f)\n", i,
          win[0], win[2], dst[0], dst[2], src[0], src[2], mad, mad44);
  }
  // through the windows the kept frame stays on the new one's content (the bilinear's own error); camera-lens44's
  // field about the middle drifts off it as the window's shift grows and meets the frame's edge
  CHECK(worst_new < 1.5 && worst_old > 6);
  // the first frame: in place, whole
  {
    uint32_t dst[4];
    double src[4];

    CHECK(ocf_dissolve_place(win0, pic, win0, pic, keep, L45_W, L45_H, dst, src) && dst[0] == 0 && dst[2] == L45_W &&
        fabs(src[0]) < 1e-9 && fabs(src[2] - L45_W) < 1e-9);
    // a kept picture placed smaller (the hold's black around it): only it
    CHECK(ocf_dissolve_place(win0, pic, win0, pic, (const uint32_t[4]){ 20, 10, 120, 100 }, L45_W, L45_H, dst, src) &&
        dst[0] == 20 && dst[2] == 120 && dst[1] == 10 && dst[3] == 100);
  }
}

// zm163 (camera-lens46): the 8x -> 0.5x at 09:31:37 (the recording's frames 2519-2560): the ultra-wide the master from
// the tap, the HAL's picture the wide's at 2.90x until the ultra-wide's at 273 ms; iOS's crops (the trace's, a frame
// between two 60-80 ms apart at their geometric mean). camera-lens45 placed the gliding frames for the next crop, shown
// a ramp step (15-32%) tighter: 3.17, 3.69, 4.20, 3.97 times, where the screen crops each frame by its own
struct zrow { double ms, crop, field; };
static const struct zrow zm163_8to05[] = {
  { 30, 8.00, 2.90 }, { 70, 7.50, 2.90 }, { 109, 7.03, 2.90 }, { 130, 5.64, 2.90 }, { 162, 3.75, 2.90 },
  { 192, 3.25, 2.90 }, { 220, 2.83, 2.90 }, { 247, 2.47, 2.90 }, { 273, 1.92, 0.6 }, { 299, 1.43, 0.6 },
  { 331, 1.30, 0.6 }, { 364, 1.18, 0.6 }, { 397, 1.11, 0.6 }, { 430, 1.05, 0.6 }, { 465, 1.03, 0.6 },
  { 500, 1.01, 0.6 }, { 533, 1.00, 0.6 }, { 566, 1.00, 0.6 }, { 600, 1.00, 0.6 }, { 636, 1.00, 0.6 },
  { 668, 1.00, 0.6 }, { 700, 1.00, 0.6 }, { 733, 1.00, 0.6 }, { 767, 1.00, 0.6 }, { 800, 1.00, 0.6 },
  { 835, 1.00, 0.6 }, { 868, 1.00, 0.6 }, { 900, 1.00, 0.6 }, { 941, 1.00, 0.6 }, { 975, 1.00, 0.6 },
  { 1008, 1.00, 0.6 }, { 1041, 1.00, 0.6 }, { 1075, 1.00, 0.6 }, { 1108, 1.00, 0.6 } };

// T's N frames from rest at T[0]'s crop and field, a zoom out to iOS's 0.5x (the ultra-wide's crop 1), each placed
// for its own crop; NEXT: the screen crops each by the crop of the frame after it. Gives the least of the screen the
// picture covers, the largest step, the largest step back (thousandths), the step into the cut's frame (shown_end:
// the last shown), and in FRAMES the frames whose step back is over 0.5%
static double rows_cut_step;
// before the cut: the largest step, and the frames that stood (moved under 1%) after the first that moved
static double rows_pre_max;
static int rows_pre_stood;
static struct replay replay_rows(const struct zrow *t, int n, bool next, const char *name)
{
  struct ocf_master_place p = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const double of_wide = 1 / RAMP_BASE_WIDE;
  uint64_t t0 = 5000000000ull;
  double last = t[0].crop * of_wide, back = 1, last_f = t[0].field;
  int cut = -1, backs = 0;

  p.ease.skip = true;
  p.glide = cut_glide;
  p.glide_next = cut_glide_next;
  p.glide_far = cut_glide_far;
  (void)ocf_master_place(&p, ocf_lens_place(t[0].field, of_wide), of_wide, t[0].crop, t[0].crop, true, t0 - 7000000,
      &(double){ 0 }, &(double){ 0 }, &(bool){ false }, &(bool){ false });
  rows_cut_step = 1;
  rows_pre_max = 1;
  rows_pre_stood = 0;
  for (int i = 0; i < n; i++) {
    double m, shown, out, screen, f = t[i].field, k = ocf_lens_place(f, of_wide), crop = t[i].crop;
    double seen = next && i + 1 < n ? t[i + 1].crop : crop, step;
    bool narrow, forced;

    p.target = 1.0;
    p.z_next = i + 1 < n ? t[i + 1].crop : 0;
    out = ocf_master_place(&p, k, of_wide, crop, crop, true, t0 + (uint64_t)(t[i].ms * 1e6), &m, &shown, &narrow,
        &forced);
    f = k * of_wide;
    screen = ocf_shown_field(f, out, seen);
    replay_note(&r, screen, crop * of_wide);
    step = screen > last ? screen / last : last / screen;
    r.step_max = fmax(r.step_max, step);
    back = fmax(back, screen / last);
    backs += screen > last * 1.005;
    if (cut < 0 && i > 0 && f < last_f * 0.9) {
      cut = i;
      rows_cut_step = last / screen;
    }
    if (cut < 0 && i > 0) {
      rows_pre_max = fmax(rows_pre_max, step);
      rows_pre_stood += rows_pre_max > 1.01 && step < 1.01;
    }
    last_f = f;
    r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("  %s %s %4.0f ms: iOS %.2f (seen %.2f) field %.2f: m %.3f out %.3f screen %.3f (step %.3f)%s%s\n", name,
          !cut_glide ? "hold" : cut_glide_next ? "next" : cut_glide_far ? "far" : "own", t[i].ms, crop, seen, f, m,
          out, screen,
          last / screen, forced ? " forced" : "", narrow ? " narrow" : "");
    last = screen;
  }
  r.shown_end = last;
  r.forced = (int)(back * 1000);
  r.frames = backs;
  return r;
}

// camera-lens46 (zm163): iOS's delay by the way its zoom goes; a said crop another frame's; the gliding frames placed
// for their own crops
static void test_cut_lens46(void)
{
  const int64_t ms = 1000000;

  // the way of the model's zoom at the entry the applied one equals, and the delay a frame takes
  {
    struct ocf_ios_ramp out = { 0 }, in = { 0 };
    static const double down[] = { 2.0, 2.0, 1.95, 1.86, 1.66, 1.47 }, up[] = { 1.0, 1.0, 1.05, 1.15, 1.3, 1.5 };
    const int way[2] = { 0, 2 }, none[2] = { -1, -1 };

    for (int i = 0; i < 6; i++) {
      ocf_ios_ramp_frame(&out, (1000 + 33 * i) * ms, down[i]);
      ocf_ios_ramp_frame(&in, (1000 + 33 * i) * ms, up[i]);
    }
    CHECK(ocf_ios_delay_match(&out, 1.86) == 2 && ocf_ios_ramp_way(&out, 2) == 1);   // 1.86 then 1.66, 1.47
    CHECK(ocf_ios_delay_match(&in, 1.5) == 0 && ocf_ios_ramp_way(&in, 0) == 0);
    CHECK(ocf_ios_ramp_way(&out, -1) == -1 && ocf_ios_ramp_way(&out, 4) == -1 && ocf_ios_ramp_way(&out, 5) == -1);
    CHECK(ocf_ios_delay_for(0, way, 1.0, 2.0) == 2 && ocf_ios_delay_for(2, way, 2.0, 1.0) == 0);
    CHECK(ocf_ios_delay_for(1, way, 2.0, 2.0) == 1 && ocf_ios_delay_for(0, none, 1.0, 2.0) == 0 &&
        ocf_ios_delay_for(3, way, 0, 2.0) == 3);
  }
  // zm163's ultra-wide frames 14 ms apart after a 46 ms gap: the second not taken for said with the first's crop
  {
    struct ocf_ios_ramp said = { 0 }, model = { 0 };
    struct ocf_ios_drops sent = { 0 };
    struct ocf_ios_guess g;
    static const double crops[] = { 1.56, 1.47, 1.32, 1.21 }, zooms[] = { 1.32, 1.21, 1.17, 1.10 };
    static const int64_t at[] = { 1000, 1033, 1066, 1112 };

    for (int i = 0; i < 4; i++) {
      ocf_ios_ramp_frame(&said, at[i] * ms, crops[i]);
      ocf_ios_ramp_frame(&model, at[i] * ms, zooms[i]);
      ocf_ios_drop_note(&sent, at[i] * ms);
    }
    ocf_ios_drop_note(&sent, 1126 * ms);
    ocf_ios_zoom_guess_sent(&said, &model, true, 2, 1126 * ms, 1.0, NULL, NULL, &g);
    CHECK(g.how == OCF_IOS_SAID && g.zoom == 1.21);                 // without the frames given: as before
    ocf_ios_zoom_guess_sent(&said, &model, true, 2, 1126 * ms, 1.0, &sent, NULL, &g);
    CHECK(g.how == OCF_IOS_KNOWN && g.zoom == 1.17);                // the model's of 2 frames before: 1 ahead
    ocf_ios_zoom_guess_sent(&said, &model, true, 2, 1112 * ms, 1.0, &sent, NULL, &g);
    CHECK(g.how == OCF_IOS_SAID && g.zoom == 1.21);                 // its own
  }
  // the glide: zm160's 1x -> 0.5x and zm163's 8x -> 0.5x, each frame cropped by its own crop: camera-lens45 steps
  // back in, camera-lens46 never; neither black; the cut's step at most 10%
  {
    struct replay a, b, c, d, e;

    cut_glide = true;
    cut_glide_next = true;
    a = replay_zm160_1to05(false);
    d = replay_rows(zm163_8to05, (int)(sizeof(zm163_8to05) / sizeof(zm163_8to05[0])), false, "zm163 8->.5");
    cut_glide_next = false;
    b = replay_zm160_1to05(false);
    c = replay_zm160_1to05(true);
    e = replay_rows(zm163_8to05, (int)(sizeof(zm163_8to05) / sizeof(zm163_8to05[0])), false, "zm163 8->.5");
    cut_glide = false;
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens46: zm160 1->.5 next-placed back %.3f, own-placed cover %.3f step %.3f back %.3f end %.3f (the "
          "screen a frame late: cover %.3f); zm163 8->.5 next-placed back %.3f (%d frames), own-placed cover %.3f "
          "step %.3f back %.3f cut %.3f end %.3f\n", a.forced / 1000.0, b.cover_min, b.step_max, b.forced / 1000.0,
          b.shown_end, c.cover_min, d.forced / 1000.0, d.frames, e.cover_min, e.step_max, e.forced / 1000.0,
          rows_cut_step, e.shown_end);
    CHECK(a.forced > 1040 && d.forced > 1100 && d.frames >= 2);
    CHECK(b.cover_min > 0.999 && b.forced <= 1001 && b.step_max < 1.095 && fabs(b.shown_end - 1 / RAMP_BASE_WIDE) <
        0.002);
    CHECK(c.cover_min > 0.96);
    CHECK(e.cover_min > 0.999 && e.forced <= 1001 && e.frames == 0 && rows_cut_step < 1.10 &&
        fabs(e.shown_end - 1 / RAMP_BASE_WIDE) < 0.002);
  }
}

// zm165 (camera-lens47): the 8x -> 0.5x at 10:00:35 (the recording's frames 2500-2519): the wide's picture at 2.90x
// until the ultra-wide's at 263 ms; the trace's crops (165, 198 and 231 ms not in it: at even steps between 5.64 and
// 1.92, a guess), then 1.0 to 0.83 s
static const struct zrow zm165_8to05[] = {
  { 29, 8.00, 2.90 }, { 66, 7.50, 2.90 }, { 104, 7.03, 2.90 }, { 132, 5.64, 2.90 }, { 165, 4.31, 2.90 },
  { 198, 3.29, 2.90 }, { 231, 2.51, 2.90 }, { 263, 1.92, 0.6 }, { 297, 1.56, 0.6 }, { 330, 1.33, 0.6 },
  { 363, 1.18, 0.6 }, { 396, 1.11, 0.6 }, { 429, 1.05, 0.6 }, { 462, 1.02, 0.6 }, { 495, 1.01, 0.6 },
  { 528, 1.00, 0.6 }, { 562, 1.00, 0.6 }, { 596, 1.00, 0.6 }, { 629, 1.00, 0.6 }, { 662, 1.00, 0.6 },
  { 696, 1.00, 0.6 }, { 729, 1.00, 0.6 }, { 763, 1.00, 0.6 }, { 796, 1.00, 0.6 }, { 827, 1.00, 0.6 },
  { 860, 1.00, 0.6 }, { 893, 1.00, 0.6 }, { 926, 1.00, 0.6 }, { 960, 1.00, 0.6 }, { 993, 1.00, 0.6 },
  { 1026, 1.00, 0.6 }, { 1060, 1.00, 0.6 }, { 1093, 1.00, 0.6 } };

// iOS's delay as CMCapture 24B156 sets it: a zoom in crops by the model's own zoom, a zoom out by the model's of D
// frames before, D 2 over ZONE and 1 under it (zm165's 1x -> 0.5x: 2 at the start, 1 by the end). Two zoom outs
// 2 -> 1 with a zoom in between; each frame placed one past the last said, as the plug-in learns (by the way, and
// with MAP by the zoom too). Gives the frames of the second zoom out placed for a crop more than 2% off iOS's, and in
// WORST the largest error
static int l47_delays(bool map_on, double zone, double *worst)
{
  enum { N = 60 };
  double mz[N], crop[N];
  int way_of[N];
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  struct ocf_ios_delay_map map;
  int way_d[2] = { -1, -1 }, last = -1, off = 0;
  const int64_t ms = 1000000;

  memset(&map, 0, sizeof(map));
  *worst = 0;
  for (int i = 0; i < N; i++) {
    // rest 2.0 (0-3), out over 10 frames (4-13), rest 1.0 (14-19), in over 8 (20-27), rest 2.0 (28-33), out (34-43)
    int k = i < 4 ? 0 : i < 14 ? i - 3 : i < 20 ? 10 : i < 28 ? 10 - (i - 19) * 10 / 8 : i < 34 ? 0 : i < 44 ? i - 33 :
        10;

    mz[i] = 2.0 * pow(0.5, k / 10.0);
    if (i >= 20 && i < 28) mz[i] = 1.0 * pow(2.0, (i - 19) / 8.0);
    way_of[i] = i > 0 && mz[i] < mz[i - 1] - 1e-9 ? 1 : i > 0 && mz[i] > mz[i - 1] + 1e-9 ? 0 : -1;
  }
  for (int i = 0; i < N; i++) {
    int d = way_of[i] == 0 ? 0 : mz[i] > zone ? 2 : 1;

    crop[i] = mz[i - d >= 0 ? i - d : 0];
  }
  for (int i = 0; i < N; i++) {
    int64_t pts = (1000 + 33 * (int64_t)i) * ms;
    double target = i < 20 ? 1.0 : i < 34 ? 2.0 : 1.0, now = 0;

    if (i > 1) {
      struct ocf_ios_guess g;

      (void)ocf_ios_ramp_back(&said, 0, &now);
      ocf_ios_zoom_guess_map(&said, &model, true, map_on ? &map : NULL, ocf_ios_delay_for(last, way_d, target, now),
          pts, target, NULL, NULL, &g);
      if (i >= 34 && i < 48 && g.how == OCF_IOS_KNOWN) {
        double e = fabs(g.zoom / crop[i] - 1);

        off += e > 0.02;
        *worst = fmax(*worst, e);
        if (getenv("REPLAY_DEBUG") != NULL)
          printf("  lens47 delays %s frame %d: model %.3f crop %.3f placed for %.3f\n", map_on ? "map" : "way", i,
              mz[i], crop[i], g.zoom);
      }
    }
    ocf_ios_ramp_frame(&said, pts, crop[i]);
    ocf_ios_ramp_frame(&model, pts, mz[i]);
    {
      int d = ocf_ios_delay_match(&model, crop[i]);

      if (d >= 0) {
        int w = ocf_ios_ramp_way(&model, d);

        last = d;
        if (w >= 0) {
          way_d[w] = d;
          ocf_ios_delay_map_note(&map, w, mz[i], d);
        }
      }
    }
  }
  return off;
}

// camera-lens47 (zm165): iOS's delay by its zoom; the glide from any distance to the edge
static void test_cut_lens47(void)
{
  // the map: a band's own, else the nearest learned, else LAST; the text
  {
    struct ocf_ios_delay_map m;
    char t[160];

    memset(&m, 0, sizeof(m));
    CHECK(ocf_ios_delay_map_at(&m, 1, 2.0, 7) == 7 && ocf_ios_delay_map_at(NULL, 1, 2.0, 5) == 5);
    ocf_ios_delay_map_text(&m, 1, t, sizeof(t));
    CHECK(strcmp(t, "none") == 0);
    ocf_ios_delay_map_note(&m, 1, 1.86, 2);
    ocf_ios_delay_map_note(&m, 1, 1.66, 2);
    ocf_ios_delay_map_note(&m, 1, 1.2, 1);
    ocf_ios_delay_map_note(&m, 1, 1.1, 1);
    ocf_ios_delay_map_note(&m, 0, 1.5, 0);
    CHECK(ocf_ios_delay_map_at(&m, 1, 1.87, 7) == 2 && ocf_ios_delay_map_at(&m, 1, 2.0, 7) == 2 &&
        ocf_ios_delay_map_at(&m, 1, 1.1, 7) == 1 && ocf_ios_delay_map_at(&m, 1, 0.6, 7) == 1 &&
        ocf_ios_delay_map_at(&m, 0, 8.0, 7) == 0 && ocf_ios_delay_map_at(&m, -1, 1.5, 7) == 7);
    ocf_ios_delay_map_text(&m, 1, t, sizeof(t));
    if (getenv("REPLAY_DEBUG") != NULL) printf("lens47 map: out %s\n", t);
    CHECK(strcmp(t, "1.92-1.61 2, 1.24-1.09 1") == 0);
    ocf_ios_delay_map_note(&m, 1, 1.66, 1);        // learned again: the latest
    CHECK(ocf_ios_delay_map_at(&m, 1, 1.66, 7) == 1);
  }
  // two zoom outs, iOS's delay 2 then 1 past 1.4: by the way alone the second's first frames placed with the first's
  // last delay (zm165's placed for 1.79 where iOS cropped 2.00); by the zoom, each frame with its own
  {
    double w46, w47;
    int o46 = l47_delays(false, 1.45, &w46), o47 = l47_delays(true, 1.45, &w47);

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens47 delays: the second zoom out by the way %d off (worst %.3f), by the zoom %d (worst %.3f)\n", o46,
          w46, o47, w47);
    CHECK(o46 >= 2 && w46 > 0.05 && o47 == 0 && w47 < 0.005);
  }
  // the glide: zm165's and zm163's 8x -> 0.5x; camera-lens46 follows iOS's first steps (12-25%) and stands at the
  // edge; camera-lens47 glides from the first step, no frame standing, none back, none black
  {
    const int n165 = (int)(sizeof(zm165_8to05) / sizeof(zm165_8to05[0]));
    const int n163 = (int)(sizeof(zm163_8to05) / sizeof(zm163_8to05[0]));
    struct replay a, b, c, d;
    double a_pre, b_pre, c_pre, d_pre, b_cut, d_cut;
    int a_stood, b_stood, c_stood, d_stood;

    cut_glide = true;
    a = replay_rows(zm165_8to05, n165, false, "zm165 8->.5");
    a_pre = rows_pre_max, a_stood = rows_pre_stood;
    c = replay_rows(zm163_8to05, n163, false, "zm163 8->.5");
    c_pre = rows_pre_max, c_stood = rows_pre_stood;
    cut_glide_far = true;
    b = replay_rows(zm165_8to05, n165, false, "zm165 8->.5");
    b_pre = rows_pre_max, b_stood = rows_pre_stood, b_cut = rows_cut_step;
    d = replay_rows(zm163_8to05, n163, false, "zm163 8->.5");
    d_pre = rows_pre_max, d_stood = rows_pre_stood, d_cut = rows_cut_step;
    cut_glide = cut_glide_far = false;
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens47 glide: zm165 8->.5 lens46 before the cut largest %.3f stood %d (cover %.3f step %.3f); lens47 "
          "largest %.3f stood %d, cover %.3f step %.3f back %.3f cut %.3f end %.3f; zm163 lens46 %.3f stood %d, "
          "lens47 %.3f stood %d cover %.3f step %.3f back %.3f cut %.3f end %.3f\n", a_pre, a_stood, a.cover_min,
          a.step_max, b_pre, b_stood, b.cover_min, b.step_max, b.forced / 1000.0, b_cut, b.shown_end, c_pre, c_stood,
          d_pre, d_stood, d.cover_min, d.step_max, d.forced / 1000.0, d_cut, d.shown_end);
    // camera-lens46: a step of 27% (iOS's) before the cut and 3 frames standing at the edge (the recording's 15%,
    // 26%, a stand of 3 frames, then 30% over two)
    CHECK(a_pre > 1.15 && a_stood >= 2 && c_pre > 1.15 && c_stood >= 2);
    // camera-lens47: at most 6% a frame to the cut, none standing; after it the speed gathered (at most 16%, iOS's
    // own steps then 17-23%), none back, none black
    CHECK(b_pre < 1.07 && b_stood == 0 && b.step_max < 1.16 && b.step_max < a.step_max && b.cover_min > 0.999 &&
        b.forced <= 1001 && b.frames == 0 && b_cut < 1.10 && fabs(b.shown_end - 1 / RAMP_BASE_WIDE) < 0.002);
    CHECK(d_pre < 1.07 && d_stood == 0 && d.step_max < c.step_max && d.cover_min > 0.999 && d.forced <= 1001 &&
        d.frames == 0 && d_cut < 1.10 && fabs(d.shown_end - 1 / RAMP_BASE_WIDE) < 0.002);
  }
  // the glide from any distance where camera-lens46's began near the edge (zm160's 1x -> 0.5x, 1.09 from it): as
  // camera-lens46 (no black, none back, at most 9.5% a frame); zm157's 8x -> 1x on the wide's 2.90x: none black, none
  // back, no step over camera-lens46's
  {
    struct replay a, b, c, d;

    cut_glide = true;
    ramp_skip = true;
    a = replay_zm160_1to05(false);
    c = replay_zm157_8to1();
    cut_glide_far = true;
    b = replay_zm160_1to05(false);
    d = replay_zm157_8to1();
    cut_glide = cut_glide_far = ramp_skip = false;
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens47 glide far: zm160 1->.5 cover %.3f step %.3f back %.3f end %.3f (lens46 step %.3f); zm157 8->1 "
          "cover %.3f step %.3f back %.3f end %.3f (lens46 step %.3f back %.3f)\n", b.cover_min, b.step_max,
          b.forced / 1000.0, b.shown_end, a.step_max, d.cover_min, d.step_max, d.forced / 1000.0, d.shown_end,
          c.step_max, c.forced / 1000.0);
    CHECK(b.cover_min > 0.999 && b.forced <= 1001 && b.step_max < 1.095 && fabs(b.shown_end - 1 / RAMP_BASE_WIDE) <
        0.002);
    CHECK(d.cover_min >= c.cover_min && d.forced <= c.forced && d.step_max <= c.step_max + 1e-9);
  }
}


// camera-lens48 (zm166): iOS's fudge. CMCapture's _applyFudgeToZoomFactor: as on the S25 Ultra's lenses: the first
// closed range holding Z mapped linearly, else Z as it is (float, as the handler's)
static double l48_cmc_fudge(void *ctx, double z)
{
  static const float r[][4] = { { 2.0f, 8.0f, 1.7754f, 7.63422f }, { 8.0f, 16.0f, 7.63422f, 16.0f } };
  float zf = (float)z;

  (void)ctx;
  for (unsigned i = 0; i < sizeof(r) / sizeof(r[0]); i++)
    if (zf >= r[i][0] && zf <= r[i][1]) return r[i][2] + (r[i][3] - r[i][2]) * (zf - r[i][0]) / (r[i][1] - r[i][0]);
  return zf;
}
static double l48_identity(void *ctx, double z) { (void)ctx; return (float)z; }
static double l48_none(void *ctx, double z) { (void)ctx; (void)z; return -1; }
static struct ocf_ios_fudge l48_fudge;

// a switch's frames: the model's (unfudged) zoom of each and the HAL picture's field (the wide's units)
struct urow { double ms, unf, field; };

// zm166's third 1x -> 0.5x (10:24:08.18, the recording's frames 523-575): the ultra-wide the master, the wide's picture
// until 227 ms. The trace's zooms at 37 ms (2.00) and from 227 ms (1.21 to 1.00); between them the recording's own
// steps of the frames 531-542 while the screen followed iOS (1.107, 1.100, 1.024, 0.949 of the 1x before: the model's
// 1.97, 1.95, 1.82, 1.69), 202 ms between (a guess)
static const struct urow zm166_1to05[] = {
  { -66, 2.00, 1.0 }, { -33, 2.00, 1.0 }, { 4, 2.00, 1.0 }, { 37, 2.00, 1.0 }, { 70, 1.97, 1.0 }, { 103, 1.95, 1.0 },
  { 136, 1.82, 1.0 }, { 169, 1.69, 1.0 }, { 202, 1.43, 1.0 }, { 227, 1.21, 0.6 }, { 260, 1.15, 0.6 },
  { 292, 1.10, 0.6 }, { 325, 1.07, 0.6 }, { 365, 1.04, 0.6 }, { 395, 1.02, 0.6 }, { 425, 1.01, 0.6 },
  { 458, 1.005, 0.6 }, { 490, 1.00, 0.6 }, { 523, 1.00, 0.6 }, { 556, 1.00, 0.6 }, { 590, 1.00, 0.6 },
  { 623, 1.00, 0.6 }, { 656, 1.00, 0.6 }, { 690, 1.00, 0.6 }, { 723, 1.00, 0.6 }, { 756, 1.00, 0.6 },
  { 790, 1.00, 0.6 }, { 823, 1.00, 0.6 }, { 856, 1.00, 0.6 } };

// zm166's first 0.5x -> 1x (10:24:04.81, the recording's frames 330-400): the wide the master from the tap, the
// ultra-wide's picture (0.6; 0.78 at 298 ms, the HAL's own zoom) until the wide's at 374 ms. The trace's crops times
// the wide's base (0.62 ... 1.11 at 374 ms, 1.13 at rest: the model's 1.10 ... 1.97, 2.00)
static const struct urow zm166_05to1[] = {
  { -66, 1.00, 0.6 }, { -33, 1.00, 0.6 }, { 0, 1.00, 0.6 }, { 32, 1.10, 0.6 }, { 64, 1.26, 0.6 }, { 94, 1.40, 0.6 },
  { 128, 1.56, 0.6 }, { 157, 1.64, 0.6 }, { 186, 1.72, 0.6 }, { 230, 1.83, 0.6 }, { 264, 1.88, 0.6 },
  { 298, 1.92, 0.78 }, { 336, 1.95, 0.78 }, { 374, 1.97, 1.0 }, { 407, 1.99, 1.0 }, { 440, 2.00, 1.0 },
  { 473, 2.00, 1.0 }, { 506, 2.00, 1.0 }, { 540, 2.00, 1.0 }, { 573, 2.00, 1.0 }, { 606, 2.00, 1.0 },
  { 640, 2.00, 1.0 }, { 673, 2.00, 1.0 }, { 706, 2.00, 1.0 }, { 740, 2.00, 1.0 }, { 773, 2.00, 1.0 } };

// the replay of T's N frames on a master of BASE toward iOS's TARGET (fudged, as the selector's): the screen crops each
// by its model's zoom fudged (l48_fudge); AWARE (camera-lens48) places each for that and never against the way to the
// target, else (camera-lens47) for the model's zoom itself. Gives the least cover, the largest step; l48_back the
// largest step against the way (1: none) and l48_backs the frames of one over 0.5%; l48_first the step into the first
// frame iOS's model moved off its rest
static double l48_back, l48_first;
static int l48_backs;
static bool l48_send;   // camera-lens49: the glide timed from the send (at 0 ms)
static struct replay replay_l48(const struct urow *t, int n, double base, double target, bool aware, const char *name)
{
  struct ocf_master_place p = { 0 };
  struct replay r = { .step_max = 1, .cover_min = 1 };
  const double of_wide = base / RAMP_BASE_WIDE;
  uint64_t t0 = 5000000000ull;
  double seen0 = ocf_ios_fudge_apply(&l48_fudge, t[0].unf) / base, placed0 = aware ? seen0 : t[0].unf / base;
  double last = 0, to;
  bool moved = false;

  p.ease.skip = true;
  p.glide = p.glide_far = true;
  p.no_back = aware;
  p.target = target / base;
  p.glide_send = l48_send;
  p.send_ns = t0 + 100000000ull;
  to = of_wide * p.target;
  l48_back = 1, l48_backs = 0, l48_first = 1;
  for (int i = 0; i < n; i++) {
    double m, shown, out, screen, k = ocf_lens_place(t[i].field, of_wide), f = k * of_wide;
    double seen = ocf_ios_fudge_apply(&l48_fudge, t[i].unf) / base, placed = aware ? seen : t[i].unf / base;
    double back;
    bool narrow, forced;

    (void)placed0;
    p.z_next = i + 1 < n ? (aware ? ocf_ios_fudge_apply(&l48_fudge, t[i + 1].unf) : t[i + 1].unf) / base : 0;
    out = ocf_master_place(&p, k, of_wide, placed, placed, true, t0 + (uint64_t)((t[i].ms + 100) * 1e6), &m, &shown,
        &narrow, &forced);
    screen = ocf_shown_field(f, out, seen);
    if (i > 0) {
      double step = screen > last ? screen / last : last / screen;

      // against the way: tighter in a zoom out (the target wider than the start), wider in a zoom in
      back = to < seen0 * of_wide ? screen / last : last / screen;
      r.step_max = fmax(r.step_max, step);
      l48_back = fmax(l48_back, back);
      l48_backs += back > 1.005;
      if (!moved && fabs(t[i].unf / t[i - 1].unf - 1) > 1e-6) {
        moved = true;
        l48_first = screen / last;
      }
    }
    r.cover_min = fmin(r.cover_min, screen < f ? screen / f : 1);
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("  %s %s %4.0f ms: model %.3f, iOS's crop %.3f, placed for %.3f, field %.2f: m %.3f out %.3f screen %.3f"
          "%s%s\n", name, aware ? "lens48" : "lens47", t[i].ms, t[i].unf, seen, placed, f, m, out, screen,
          forced ? " forced" : "", narrow ? " narrow" : "");
    last = screen;
  }
  r.shown_end = last;
  return r;
}

// the guess of a zoom in toward the wide (zm166's 0.5x -> 1x): iOS's delay 0 in a zoom in, the zoom out's learned by
// its zoom (zm166's map: 1.54-1.48 2, 1.09-1.00 1); each frame placed one past the last said, the selector's target
// 1.775 (fudged) as it is (camera-lens47) or unfudged (AWARE). Gives the frames placed for a crop more than 2% under
// their own (the screen wider than iOS shows: black at the cut), and in WORST the largest shortfall
static int l48_zoom_in(bool aware, double *worst)
{
  const int n = (int)(sizeof(zm166_05to1) / sizeof(zm166_05to1[0]));
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  struct ocf_ios_delay_map map;
  const int way_d[2] = { 0, 1 };
  const int64_t ms = 1000000;
  int off = 0;

  memset(&map, 0, sizeof(map));
  ocf_ios_delay_map_note(&map, 1, 1.52, 2);
  ocf_ios_delay_map_note(&map, 1, 1.02, 1);
  *worst = 0;
  for (int i = 0; i < n; i++) {
    int64_t pts = (1000 + (int64_t)zm166_05to1[i].ms) * ms;
    double target = aware ? ocf_ios_fudge_remove(&l48_fudge, 1.775) : 1.775, now = 0;

    if (i > 1) {
      struct ocf_ios_guess g;
      double e;

      (void)ocf_ios_ramp_back(&said, 0, &now);
      ocf_ios_zoom_guess_map(&said, &model, true, &map, ocf_ios_delay_for(0, way_d, target, now), pts, target, NULL,
          NULL, &g);
      e = g.zoom > 0 ? 1 - g.zoom / zm166_05to1[i].unf : 0;
      // from the fourth frame of the ramp on (before it the guess has no steps of iOS to carry on: 1.10 placed for 1.00)
      if (zm166_05to1[i].ms >= 128) {
        off += e > 0.02;
        *worst = fmax(*worst, e);
      }
      if (getenv("REPLAY_DEBUG") != NULL)
        printf("  lens48 zoom in %s %4.0f ms: model %.3f placed for %.3f (%s)\n", aware ? "unfudged target" :
            "the selector's", zm166_05to1[i].ms, zm166_05to1[i].unf, g.zoom, g.how == OCF_IOS_KNOWN ? "known" : "guess");
    }
    ocf_ios_ramp_frame(&said, pts, zm166_05to1[i].unf);
    ocf_ios_ramp_frame(&model, pts, zm166_05to1[i].unf);
  }
  return off;
}

static void test_cut_lens48(void)
{
  // the fudge learned from CMCapture's ranges: exact at and about the jump, the ranges' ends, past them
  {
    struct ocf_ios_fudge id;
    static const double at[] = { 0.6, 1.0, 1.5, 1.99, 1.9999, 2.0, 2.0001, 3.0, 4.0, 7.9, 8.0, 12.0, 16.0, 20.0, 40.0 };

    CHECK(ocf_ios_fudge_learn(&l48_fudge, l48_cmc_fudge, NULL) && l48_fudge.n > 100);
    for (size_t i = 0; i < sizeof(at) / sizeof(at[0]); i++) {
      double want = l48_cmc_fudge(NULL, at[i]), got = ocf_ios_fudge_apply(&l48_fudge, at[i]);

      if (fabs(got - want) > 2e-5 * want) printf("lens48 fudge at %.4f: %.6f, CMCapture's %.6f\n", at[i], got, want);
      CHECK(fabs(got - want) <= 2e-5 * want);
    }
    CHECK(fabs(ocf_ios_fudge_apply(&l48_fudge, 4.0) - 3.728) < 0.001);        // the selector's 2x
    CHECK(fabs(ocf_ios_fudge_min(&l48_fudge, 1.9, 2.5) - 1.7754) < 1e-4);     // the jump inside
    CHECK(fabs(ocf_ios_fudge_min(&l48_fudge, 1.2, 1.9) - 1.2) < 1e-6);
    CHECK(fabs(ocf_ios_fudge_remove(&l48_fudge, 1.775) - 2.0) < 1e-3);        // the selector's 1x: the wide's 2.0
    CHECK(fabs(ocf_ios_fudge_remove(&l48_fudge, 3.728) - 4.0) < 1e-3 && fabs(ocf_ios_fudge_remove(&l48_fudge, 1.0) -
        1.0) < 1e-9 && fabs(ocf_ios_fudge_remove(&l48_fudge, 16.0) - 16.0) < 1e-3);
    // the identity: no knots, Z as it is; a handler that answers nothing: not learned
    CHECK(ocf_ios_fudge_learn(&id, l48_identity, NULL) && id.n == 0 && ocf_ios_fudge_apply(&id, 3.3) == 3.3 &&
        ocf_ios_fudge_remove(&id, 1.775) == 1.775);
    CHECK(!ocf_ios_fudge_learn(&id, l48_none, NULL) && id.n == 0);
    // a guess's bound across the jump: the least of it
    {
      struct ocf_ios_guess g = { .zoom = 2.0, .lo = 1.95 };

      ocf_ios_guess_fudge(&l48_fudge, &g);
      CHECK(fabs(g.zoom - 1.7754) < 1e-4 && fabs(g.lo - 1.7754) < 1e-4);
      g = (struct ocf_ios_guess){ .zoom = 1.5, .lo = 1.4 };
      ocf_ios_guess_fudge(&l48_fudge, &g);
      CHECK(fabs(g.zoom - 1.5) < 1e-6 && fabs(g.lo - 1.4) < 1e-6);
      ocf_ios_guess_fudge(NULL, &g);
      CHECK(fabs(g.zoom - 1.5) < 1e-6);
    }
  }
  // zm166's 1x -> 0.5x: camera-lens47 placed each frame for the model's zoom, the wide's 1x for 2.00 where iOS cropped
  // 1.7754: the screen stepped 11-12% in at iOS's first step (1.97, not fudged); camera-lens48 stands there, then
  // only outward; no black; 0.5x at the end
  {
    const int n = (int)(sizeof(zm166_1to05) / sizeof(zm166_1to05[0]));
    struct replay a = replay_l48(zm166_1to05, n, 1.0, 1.0, false, "zm166 1->.5");
    double a_back = l48_back, a_first = l48_first;
    int a_backs = l48_backs;
    struct replay b = replay_l48(zm166_1to05, n, 1.0, 1.0, true, "zm166 1->.5");

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens48 zm166 1->.5: lens47 first step %.3f, back %.3f (%d frames), cover %.3f; lens48 first %.3f back "
          "%.3f (%d), cover %.3f, step %.3f, end %.3f\n", a_first, a_back, a_backs, a.cover_min, l48_first, l48_back,
          l48_backs, b.cover_min, b.step_max, b.shown_end);
    CHECK(a_first > 1.10 && a_back > 1.10);
    CHECK(l48_back <= 1.005 && l48_backs == 0 && b.cover_min > 0.999 && fabs(b.shown_end - 1 / RAMP_BASE_WIDE) < 0.01);
  }
  // zm165's and zm163's 8x -> 0.5x with iOS's crops fudged (the trace's are the model's: 8.00 is 7.63, 7.03 is 6.69):
  // none back, none black, 0.5x at the end
  {
    static struct urow r165[64], r163[64];
    const int n165 = (int)(sizeof(zm165_8to05) / sizeof(zm165_8to05[0]));
    const int n163 = (int)(sizeof(zm163_8to05) / sizeof(zm163_8to05[0]));
    struct replay a, b;
    double a_back;

    for (int i = 0; i < n165; i++) r165[i] = (struct urow){ zm165_8to05[i].ms, zm165_8to05[i].crop, zm165_8to05[i].field };
    for (int i = 0; i < n163; i++) r163[i] = (struct urow){ zm163_8to05[i].ms, zm163_8to05[i].crop, zm163_8to05[i].field };
    a = replay_l48(r165, n165, 1.0, 1.0, true, "zm165 8->.5");
    a_back = l48_back;
    b = replay_l48(r163, n163, 1.0, 1.0, true, "zm163 8->.5");
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens48 8->.5: zm165 back %.3f cover %.3f step %.3f end %.3f; zm163 back %.3f cover %.3f step %.3f end "
          "%.3f\n", a_back, a.cover_min, a.step_max, a.shown_end, l48_back, b.cover_min, b.step_max, b.shown_end);
    CHECK(a_back <= 1.005 && a.cover_min > 0.999 && fabs(a.shown_end - 1 / RAMP_BASE_WIDE) < 0.01);
    CHECK(l48_back <= 1.005 && b.cover_min > 0.999 && fabs(b.shown_end - 1 / RAMP_BASE_WIDE) < 0.01);
  }
  // zm166's 0.5x -> 1x: the guess. With the selector's target as it is (1.775), the model's 1.78-2.00 under it is a
  // zoom out: a zoom out's delay of 2 (its map's), placed for the crop of 2 frames before (zm166: for 1.00 and 1.08
  // where iOS cropped 1.08 and 1.11); unfudged (2.0) a zoom in, no frame placed more than 2% wide
  {
    double w47, w48;
    int o47 = l48_zoom_in(false, &w47), o48 = l48_zoom_in(true, &w48);

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens48 zoom in: the selector's target %d frames placed over 2%% wide (worst %.3f); unfudged %d (worst "
          "%.3f)\n", o47, w47, o48, w48);
    CHECK(o47 >= 2 && w47 > 0.03 && o48 == 0 && w48 < 0.02);
  }
  // zm166's 0.5x -> 1x placed: camera-lens47 followed iOS's overshoot (the model's 1.99 is 1.12 of the wide) and stepped
  // back 12% to its 2.0 (1.00); camera-lens48 never past the target, no black, 1x (the wide's whole picture) at the end
  {
    const int n = (int)(sizeof(zm166_05to1) / sizeof(zm166_05to1[0]));
    struct replay a = replay_l48(zm166_05to1, n, RAMP_BASE_WIDE, 1.775, false, "zm166 .5->1");
    double a_back = l48_back;
    struct replay b = replay_l48(zm166_05to1, n, RAMP_BASE_WIDE, 1.775, true, "zm166 .5->1");

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens48 zm166 .5->1: lens47 back %.3f cover %.3f end %.3f; lens48 back %.3f (%d) cover %.3f step %.3f "
          "end %.3f\n", a_back, a.cover_min, a.shown_end, l48_back, l48_backs, b.cover_min, b.step_max, b.shown_end);
    CHECK(a_back > 1.10 && l48_back <= 1.005 && l48_backs == 0 && b.cover_min > 0.999 && fabs(b.shown_end - 1.0) < 0.01);
  }
}
// camera-lens49 (zm167): CMCapture's fudge as the S25 Ultra's boot learned it ("1.022 -> 1.017 to 15.657 -> 15.641"):
// three ranges end to end, [1, 2] -> [1, 1.7754], [2, 8] -> [1.7754, 7.634], [8, 16] -> [7.634, 16]
static double l49_cmc_fudge(void *ctx, double z)
{
  static const float r[][4] = { { 1.0f, 2.0f, 1.0f, 1.7754f }, { 2.0f, 8.0f, 1.7754f, 7.63422f },
                                { 8.0f, 16.0f, 7.63422f, 16.0f } };
  float zf = (float)z;

  (void)ctx;
  for (unsigned i = 0; i < sizeof(r) / sizeof(r[0]); i++)
    if (zf >= r[i][0] && zf <= r[i][1]) return r[i][2] + (r[i][3] - r[i][2]) * (zf - r[i][0]) / (r[i][1] - r[i][0]);
  return zf;
}
static struct ocf_ios_fudge l49_fudge;

// iOS's chain over a zoom out of N frames: its model's zooms Z (unfudged), its crop of each frame the model's of D
// frames before (BWZoomDelayBuffer); the handler gives the plug-in each frame's model zoom fudged and the applied one
// both ways. The plug-in turns the model's into its units (TABLE: the fudge learned; else over the last frame's ratio,
// camera-lens24 to 48), learns the delay (ocf_ios_delay_match) and places each frame from them before iOS crops it
// (ocf_ios_zoom_guess_map). Gives the frames placed for a crop more than 2% off iOS's, the worst in WORST, and in
// L49_WRONG the frames whose delay was matched wrong (none matched counted apart in L49_NONE)
static int l49_wrong, l49_none;
static int l49_chain(const double *z, int n, int d, double base, bool table, double *worst, const char *name)
{
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  const int64_t period = 33333333, t0 = 1000000000;
  double ratio = 1;
  int learned = -1, off = 0;

  *worst = 0;
  l49_wrong = l49_none = 0;
  for (int i = 0; i < n; i++) {
    int64_t pts = t0 + i * period;

    // the plug-in places frame I (iOS has had the frames before it)
    if (i > 2 && learned >= 0) {
      struct ocf_ios_guess g;
      double now = 0, c_p, c_a = ocf_ios_fudge_apply(&l49_fudge, z[i - d >= 0 ? i - d : 0]) / base, e;

      (void)ocf_ios_ramp_back(&said, 0, &now);
      ocf_ios_zoom_guess_map(&said, &model, true, NULL, learned, pts, 1.0, NULL, NULL, &g);
      c_p = g.zoom > 0 ? ocf_ios_fudge_apply(&l49_fudge, g.zoom) / base : 0;
      e = c_p > 0 ? fabs(c_p / c_a - 1) : 0;
      off += e > 0.02;
      *worst = fmax(*worst, e);
      if (getenv("REPLAY_DEBUG") != NULL)
        printf("  lens49 %s %s frame %2d: model %.3f, iOS's crop %.3f, placed for %.3f (%s, delay %d)\n", name,
            table ? "table" : "ratio", i, z[i], c_a, c_p, g.how == OCF_IOS_KNOWN ? "K" : "-", learned);
    }
    // iOS crops it: the handler's calls
    {
      double returned = ocf_ios_fudge_apply(&l49_fudge, z[i]), applied = z[i - d >= 0 ? i - d : 0];
      int m;

      ocf_ios_ramp_frame(&model, pts, ocf_ios_unfudge(table ? &l49_fudge : NULL, returned, ratio));
      m = ocf_ios_delay_match(&model, applied);
      if (m >= 0) {
        learned = m;
        l49_wrong += m != d;
      } else if (i > d && z[i - d] != z[i - d - 1]) {
        l49_none++;
      }
      ocf_ios_ramp_frame(&said, pts, applied);
      ratio = ocf_ios_fudge_apply(&l49_fudge, applied) / applied;
    }
  }
  return off;
}

// zm167's 8x -> 1x (10:08:28.6, the trace's crops of the wide, its HAL picture 2.90x until the cut at 233 ms) placed
// with the glide timed from iOS's first step (the 238 ms the 1x -> 0.5x cuts taught, camera-lens47) or from the zoom's
// send (camera-lens49, OCF_GLIDE_CUT_NS). Gives the largest step, and in L49_CUT the step into the first frame after
// the cut and the one after it, the larger
static double l49_cut, l49_cover, l49_end;
static double l49_glide(bool send)
{
  static const struct zrow r[] = { { 24, 9.01, 2.90 }, { 57, 9.01, 2.90 }, { 94, 7.87, 2.90 }, { 127, 6.23, 2.90 },
    { 156, 4.67, 2.90 }, { 190, 3.48, 2.90 }, { 233, 2.61, 1.0 }, { 271, 1.79, 1.0 }, { 302, 1.47, 1.0 },
    { 334, 1.27, 1.0 }, { 373, 1.15, 1.0 }, { 404, 1.08, 1.0 }, { 434, 1.04, 1.0 }, { 470, 1.02, 1.0 },
    { 503, 1.0, 1.0 }, { 536, 1.0, 1.0 }, { 570, 1.0, 1.0 }, { 603, 1.0, 1.0 }, { 636, 1.0, 1.0 }, { 670, 1.0, 1.0 },
    { 703, 1.0, 1.0 }, { 736, 1.0, 1.0 }, { 770, 1.0, 1.0 } };
  const int n = (int)(sizeof(r) / sizeof(r[0]));
  struct ocf_master_place p = { 0 };
  const uint64_t t0 = 5000000000ull;
  double last = 0, step_max = 1;

  p.ease.skip = true;
  p.glide = p.glide_far = p.no_back = true;
  p.target = 1.0;
  p.glide_hold_ns = 238000000ull;       // zm167's line: "glide: 3 cuts, 238 ms"
  p.glides = 3;
  p.glide_send = send;
  p.send_ns = t0 + 100000000ull;        // the switch at 0 ms
  l49_cut = 1, l49_cover = 1;
  for (int i = 0; i < n; i++) {
    double m, shown, out, screen, k = ocf_lens_place(r[i].field, 1.0), f = k;
    bool narrow, forced;

    p.z_next = i + 1 < n ? r[i + 1].crop : 0;
    out = ocf_master_place(&p, k, 1.0, r[i].crop, r[i].crop, true, t0 + (uint64_t)((r[i].ms + 100) * 1e6), &m, &shown,
        &narrow, &forced);
    screen = ocf_shown_field(f, out, r[i].crop);
    if (i > 0) {
      double st = screen > last ? screen / last : last / screen;

      step_max = fmax(step_max, st);
      if (r[i].field < 2 && (r[i - 1].field > 2 || (i > 1 && r[i - 2].field > 2))) l49_cut = fmax(l49_cut, st);
    }
    l49_cover = fmin(l49_cover, screen < f ? screen / f : 1);
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("  lens49 8->1 %s %4.0f ms: iOS's crop %.2f, field %.2f: m %.3f out %.3f screen %.3f%s\n", send ? "send" :
          "first step", r[i].ms, r[i].crop, f, m, out, screen, narrow ? " narrow" : "");
    last = screen;
  }
  l49_end = last;
  return step_max;
}

// camera-lens50 (zm169's video mode): iOS's video frames come with updateZoomModelForNextFrameWithPTS:captureID:
// alone (no applied zoom), each cropped by its model's own zoom. camera-lens33 to 49 kept "delayed" from the photo
// mode's first AndApplied call on, so in video the guess took the stale photo model's path, never asked the handler
// (zm169: 31 of 31 guessed, 0 predicted, 6 placed for a crop 3-7% off). The call kinds by time, and the guess of a
// zoom out's frames before iOS said them: delayed (as before) from the last steps (over a real ramp 3 frames over 2%,
// the worst 11%), not delayed the handler's own prediction (here the ramp itself: the handler's model is iOS's crop in
// video mode, its prediction its model carried on; not checked on the phone)
static void test_video_predict(void)
{
  const uint64_t s = 1000000000ull;
  // iOS's model zooms of a 1x -> 0.5x a frame apart (zm166_1to05's, the same handler), the photo mode's model
  // stale from 2 s before
  static const double c[] = { 2.00, 2.00, 2.00, 2.00, 1.97, 1.95, 1.82, 1.69, 1.43, 1.21, 1.15, 1.10, 1.07, 1.04, 1.02,
    1.01, 1.005, 1.0, 1.0, 1.0 };
  const int n = (int)(sizeof(c) / sizeof(c[0]));
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  int off_old = 0, off_new = 0, asked_old = 0, asked_new = 0;
  double worst_old = 0, worst_new = 0;

  CHECK(!ocf_ios_delayed_now(0, 0) && !ocf_ios_delayed_now(0, 5 * s));            // no AndApplied call yet
  CHECK(ocf_ios_delayed_now(s, 0) && ocf_ios_delayed_now(s, s - 1000));          // photo mode
  CHECK(ocf_ios_delayed_now(s, s + 33000000ull));                                // both a frame (never ends it)
  CHECK(ocf_ios_delayed_now(s, s + OCF_IOS_DELAYED_GONE_NS - 1));
  CHECK(!ocf_ios_delayed_now(s, s + OCF_IOS_DELAYED_GONE_NS));                   // video mode's plain calls alone
  CHECK(ocf_ios_delayed_now(3 * s, s + OCF_IOS_DELAYED_GONE_NS));                // back in photo mode
  for (int k = 0; k < 4; k++) {
    ocf_ios_ramp_frame(&model, (int64_t)(k * 33333333), 2.0);                    // photo mode's last zooms, 2 s old
  }
  for (int i = 0; i < n; i++) {
    int64_t pts = (int64_t)(2 * s + (uint64_t)i * 33333333ull);
    struct ocf_ios_guess old, now;

    if (i >= 2) {
      // the frame placed before iOS says its zoom: the last said is the frame before
      ocf_ios_zoom_guess_map(&said, &model, true, NULL, 2, pts, 1.0, NULL, NULL, &old);
      ocf_ios_zoom_guess_map(&said, &model, false, NULL, 2, pts, 1.0, NULL, NULL, &now);
      asked_old += old.predict != 0, asked_new += now.predict != 0;
      ocf_ios_zoom_predicted(&old, c[i], 1.0);
      ocf_ios_zoom_predicted(&now, c[i], 1.0);
      double eo = fabs(old.zoom / c[i] - 1), en = fabs(now.zoom / c[i] - 1);

      off_old += eo > 0.02, off_new += en > 0.02;
      worst_old = fmax(worst_old, eo), worst_new = fmax(worst_new, en);
      if (getenv("REPLAY_DEBUG") != NULL)
        printf("  video %2d: iOS's crop %.3f; delayed: %.3f (%s), video: %.3f (%s)\n", i, c[i], old.zoom,
            old.how == OCF_IOS_PREDICTED ? "P" : "G", now.zoom, now.how == OCF_IOS_PREDICTED ? "P" : "G");
    }
    ocf_ios_ramp_frame(&said, pts, c[i]);
  }
  if (getenv("REPLAY_DEBUG") != NULL)
    printf("video predict: delayed %d frames over 2%% (worst %.1f%%), handler asked %d; video %d (worst %.1f%%), asked %d\n",
        off_old, 100 * worst_old, asked_old, off_new, 100 * worst_new, asked_new);
  CHECK(asked_old == 0 && off_old >= 3);        // zm169's: never asked, the last steps 3% and more off
  CHECK(asked_new == n - 2 && off_new == 0 && worst_new < 1e-9);
}

// camera-lens51 (zm170's video 2x -> 8x): the handler's prediction 0 at every frame of a lens button's ramp, each
// frame placed for the last said zoom, a frame behind. ocf_ios_zoom_predicted_video keeps the last steps carried on:
// over a geometric ramp of 1.25 a frame, the last said is 20% behind the frame's crop, the carried steps within 2%
static void test_video_guess(void)
{
  struct ocf_ios_ramp said = { 0 }, model = { 0 };
  double worst_old = 0, worst_new = 0, z = 2.0;

  for (int i = 0; i < 12; i++) {
    int64_t pts = (int64_t)(1000000000ll + (int64_t)i * 33333333ll);
    double next = fmin(z * 1.25, 8.0);

    if (i >= 3) {
      struct ocf_ios_guess old, now;

      ocf_ios_zoom_guess_map(&said, &model, false, NULL, -1, pts, 8.0, NULL, NULL, &old);
      now = old;
      CHECK(old.how == OCF_IOS_GUESS && old.predict == 1);
      ocf_ios_zoom_predicted(&old, 0, 8.0);                     // camera-lens50: the last said
      ocf_ios_zoom_predicted_video(&now, 0, 8.0, true);         // camera-lens51
      worst_old = fmax(worst_old, fabs(old.zoom / next - 1)), worst_new = fmax(worst_new, fabs(now.zoom / next - 1));
      if (getenv("REPLAY_DEBUG") != NULL)
        printf("  video guess %2d: iOS's crop %.3f; last said %.3f, carried %.3f\n", i, next, old.zoom, now.zoom);
      {
        struct ocf_ios_guess p = now;                            // a real prediction wins as before

        ocf_ios_zoom_guess_map(&said, &model, false, NULL, -1, pts, 8.0, NULL, NULL, &p);
        ocf_ios_zoom_predicted_video(&p, next, 8.0, true);
        CHECK(p.how == OCF_IOS_PREDICTED && fabs(p.zoom - next) < 1e-9);
      }
    }
    z = i == 0 ? 2.0 : next;
    ocf_ios_ramp_frame(&said, pts, z);
  }
  if (getenv("REPLAY_DEBUG") != NULL)
    printf("video guess: the last said off by %.1f%% at worst, the steps carried on %.1f%%\n", 100 * worst_old,
        100 * worst_new);
  CHECK(worst_old > 0.15 && worst_new < 0.02);
}

// camera-lens51v (zm170, "the 1x looks very zoomed in" in video mode): iOS's ISP zoom at the wide's 1x and what the
// HAL is asked; the field of the wide the movie's 1920x1080 shows, as the boot ran (the wide at 1.54x) and now
static void test_group_zoom(void)
{
  const double base = 1.7754, reserve = 0.153;          // the wide's base; zm170: 1.7754 / 1.54
  double isp = ocf_ios_isp_zoom(base, reserve);         // the model's zoom at the 1x button (the fudged 2.0)
  struct oneios_camera_window w;

  CHECK(fabs(isp - 1.54) < 0.005);                      // `lens: zoom 1.54x of the wide (Back Camera 1.54, ZoomFactor)`
  CHECK(fabs(ocf_ios_isp_zoom(1.0, reserve) - 1) < 1e-12);      // the ultra-wide's 0.5x: never under 1
  CHECK(fabs(ocf_ios_isp_zoom(base, 0) - base) < 1e-12);
  // a group's stream: the lens's own field; the rollback and a lens alone: the number, a crop
  CHECK(ocf_group_lens_zoom(isp, true, false) == 1);
  CHECK(ocf_group_lens_zoom(4.11, true, false) == 1 && ocf_group_lens_zoom(0.5, true, false) == 1);
  CHECK(ocf_group_lens_zoom(isp, true, true) == isp && ocf_group_lens_zoom(isp, false, false) == isp);
  CHECK(ocf_group_lens_zoom(0.5, false, false) == 1 && ocf_group_lens_zoom(1, true, true) == 1);
  // the HAL's 1920x1440 into video mode's 2152x1540 PrimaryScaler buffer (no CropRect: the boot's window 1920x1374 at
  // 0,32); iOS's stabilizer then takes 1920x1080 of the buffer
  CHECK(oneios_camera_frame_window(1920, 1440, 0, 0, 0, 0, 0, 0, 2152, 1540, &w) == 0);
  CHECK(w.w == 1920 && w.h == 1374 && w.x == 0 && w.y == 32);
  {
    double long_side = (double)w.w / 1920 * 1920 / 2152, short_side = (double)w.h / 1440 * 1080 / 1540;
    double was = ocf_group_lens_zoom(isp, true, true), now = ocf_group_lens_zoom(isp, true, false);

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("video 1x: the movie shows %.3f x %.3f of the wide's field at the HAL's %.2fx, %.3f x %.3f at %.2fx\n",
          long_side / was, short_side / was, was, long_side / now, short_side / now, now);
    // zm170's movie against its 12 MP photograph: 1080 across 0.45 of the wide's short side, 1920 across 0.60
    CHECK(fabs(short_side / was - 0.45) < 0.03 && fabs(long_side / was - 0.60) < 0.03);
    // now iOS's own cut alone: the 16:9 of the 4:3 (0.75) and the stabilizer's 1920 of 2152 (0.892)
    CHECK(fabs(long_side / now - 0.892) < 0.001 && fabs(short_side / now - 0.75 * 0.892) < 0.001);
  }
}

static void test_cut_lens49(void)
{
  CHECK(ocf_ios_fudge_learn(&l49_fudge, l49_cmc_fudge, NULL) && l49_fudge.n > 100);
  // the fudge learned as the boot said it: its first range's start, its last's end; removed exactly where it is
  // continuous (each zoom's segment holds its fudged one)
  {
    static const double at[] = { 1.022, 1.3, 1.5, 1.99, 2.0, 2.01, 3.0, 4.0, 7.9, 8.0, 8.1, 12.0, 15.657 };

    CHECK(fabs(ocf_ios_fudge_apply(&l49_fudge, 1.022) - 1.017) < 0.0005);
    CHECK(fabs(ocf_ios_fudge_apply(&l49_fudge, 15.657) - 15.641) < 0.0005);
    for (size_t i = 0; i < sizeof(at) / sizeof(at[0]); i++) {
      double y = l49_cmc_fudge(NULL, at[i]), x = ocf_ios_fudge_remove(&l49_fudge, y);

      if (fabs(x - at[i]) > 1e-5 * at[i]) printf("lens49 remove(%.5f): %.6f, the zoom %.6f\n", y, x, at[i]);
      CHECK(fabs(x - at[i]) <= 1e-5 * at[i]);
    }
    // without a table the ratio, as before
    CHECK(fabs(ocf_ios_unfudge(NULL, 1.7754, 1.7754 / 2.0) - 2.0) < 1e-9 && ocf_ios_unfudge(NULL, 1.5, 0) == 1.5);
    CHECK(fabs(ocf_ios_unfudge(&l49_fudge, 1.7754, 0.5) - 2.0) < 1e-4);
  }
  // iOS's chain over zm167's 1x -> 0.5x (the ultra-wide's crops: rest 1.78, 1.59 at 137 ms, 1.13 at 268 ms, 1.00) and
  // 8x -> 1x (the wide's: 9.01 ... 1.00), delay 2: the model's zooms over the last frame's ratio are 1.6-3% off, the
  // crops placed from them 2-4% off iOS's (zm167's "placed for 1.55 K" where 1.51, "6.10 K" where 6.23) and the
  // delay matched a frame off or not at all; with the fudge removed exactly, none
  {
    static const double c05[] = { 1.7754, 1.7754, 1.7754, 1.7754, 1.76, 1.72, 1.66, 1.59, 1.50, 1.40, 1.30, 1.21, 1.13,
      1.08, 1.04, 1.02, 1.01, 1.0, 1.0, 1.0, 1.0 };
    static const double c81[] = { 9.01, 9.01, 9.01, 9.01, 7.87, 6.23, 4.67, 3.48, 2.61, 1.79, 1.47, 1.27, 1.15, 1.08,
      1.04, 1.02, 1.0, 1.0, 1.0, 1.0 };
    const int n05 = (int)(sizeof(c05) / sizeof(c05[0])), n81 = (int)(sizeof(c81) / sizeof(c81[0]));
    double z05[32], z81[32], w[4];
    int o[4], wrong[4], none[4];

    for (int i = 0; i < n05; i++) z05[i] = ocf_ios_fudge_remove(&l49_fudge, c05[i]);
    for (int i = 0; i < n81; i++) z81[i] = ocf_ios_fudge_remove(&l49_fudge, c81[i] * RAMP_BASE_WIDE);
    o[0] = l49_chain(z05, n05, 2, 1.0, false, &w[0], "1->.5"), wrong[0] = l49_wrong, none[0] = l49_none;
    o[1] = l49_chain(z05, n05, 2, 1.0, true, &w[1], "1->.5"), wrong[1] = l49_wrong, none[1] = l49_none;
    o[2] = l49_chain(z81, n81, 2, RAMP_BASE_WIDE, false, &w[2], "8->1"), wrong[2] = l49_wrong, none[2] = l49_none;
    o[3] = l49_chain(z81, n81, 2, RAMP_BASE_WIDE, true, &w[3], "8->1"), wrong[3] = l49_wrong, none[3] = l49_none;
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens49 chain: 1->.5 ratio %d frames over 2%% (worst %.3f; delay wrong %d, none %d), table %d (%.4f; %d, "
          "%d); 8->1 ratio %d (%.3f; %d, %d), table %d (%.4f; %d, %d)\n", o[0], w[0], wrong[0], none[0], o[1], w[1],
          wrong[1], none[1], o[2], w[2], wrong[2], none[2], o[3], w[3], wrong[3], none[3]);
    CHECK(w[0] > 0.015 && w[2] > 0.02);
    CHECK(o[1] == 0 && w[1] < 0.002 && wrong[1] == 0 && o[3] == 0 && w[3] < 0.002 && wrong[3] == 0);
  }
  // zm167's 8x -> 1x: the glide timed from iOS's first step reaches the edge 105 ms after the cut came, then steps of
  // 27-34%; timed from the send: smaller steps, none back, no black, 1x at the end
  {
    double a = l49_glide(false), a_cut = l49_cut, b = l49_glide(true);

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens49 8->1 glide: from iOS's first step the largest step %.3f (at the cut %.3f); from the send %.3f "
          "(%.3f), cover %.3f, end %.3f\n", a, a_cut, b, l49_cut, l49_cover, l49_end);
    // iOS's own largest step there: 2.61 to 1.79 (1.458)
    CHECK(a > 1.5 && b < a && b < 1.458 * 1.02 && l49_cover > 0.999 && fabs(l49_end - 1.0) < 0.01);
  }
  // the 1x -> 0.5x and the 8x -> 0.5x with the glide timed from the send: none back, no black, the steps no larger
  // than camera-lens48's
  {
    static struct urow r165[64];
    const int n165 = (int)(sizeof(zm165_8to05) / sizeof(zm165_8to05[0]));
    const int n05 = (int)(sizeof(zm166_1to05) / sizeof(zm166_1to05[0]));
    struct replay a, b, c, d;

    for (int i = 0; i < n165; i++) r165[i] = (struct urow){ zm165_8to05[i].ms, zm165_8to05[i].crop, zm165_8to05[i].field };
    a = replay_l48(r165, n165, 1.0, 1.0, true, "zm165 8->.5");
    l48_send = true;
    b = replay_l48(r165, n165, 1.0, 1.0, true, "zm165 8->.5 send");
    CHECK(l48_back <= 1.005 && b.cover_min > 0.999 && b.step_max <= a.step_max * 1.001 &&
        fabs(b.shown_end - 1 / RAMP_BASE_WIDE) < 0.01);
    l48_send = false;
    c = replay_l48(zm166_1to05, n05, 1.0, 1.0, true, "zm166 1->.5");
    l48_send = true;
    d = replay_l48(zm166_1to05, n05, 1.0, 1.0, true, "zm166 1->.5 send");
    l48_send = false;
    if (getenv("REPLAY_DEBUG") != NULL)
      printf("lens49 send: zm165 8->.5 step %.3f (lens48 %.3f), cover %.3f; zm166 1->.5 step %.3f (lens48 %.3f), back "
          "%.3f, cover %.3f\n", b.step_max, a.step_max, b.cover_min, d.step_max, c.step_max, l48_back, d.cover_min);
    CHECK(l48_back <= 1.005 && d.cover_min > 0.999 && d.step_max <= c.step_max * 1.001);
  }
}

// camera-lens58 (zm176): the HAL's ultra-wide zooming itself before its cut to the wide, each frame cropped to 1.00x
static void test_lens_place_exact(void)
{
  // zm176's wide master frames before the cut: own 0.60, 0.65, 0.78, 0.93, then the wide's 1.00 (shown = own / k)
  static const double own[] = { 0.60, 0.65, 0.78, 0.93, 1.00 };
  double shown_was = 0, step_max = 1;

  for (int i = 0; i < 5; i++) {
    double k = ocf_lens_place_exact(own[i], 1.0), shown = own[i] / k;

    if (shown_was > 0)
      step_max = fmax(step_max, fmax(shown / shown_was, shown_was / shown));
    shown_was = shown;
  }
  CHECK(step_max < 1.0001);
  // before: the 0.93x frame within the slack, whole: 7% wider than the wide's next
  CHECK(ocf_lens_place(0.93, 1.0) == 1 && fabs(ocf_lens_place_exact(0.93, 1.0) - 0.93) < 1e-12);
  // a narrower picture within the slack still whole (the ultra-wide's 0.60 for its 0.563), wider past it placed
  CHECK(ocf_lens_place_exact(0.60, 1 / 1.7754) == 1 && ocf_lens_place_exact(1.0, 1 / 1.7754) > 1.7 &&
      ocf_lens_place_exact(0, 1) == 1);
}

// camera-lens57 (zm175): the ultra-wide at the HAL's 0.60x limit placed toward its true field over iOS's ramp
static void test_limit_place(void)
{
  // zm175's 0.5x -> 1x: the ultra-wide (0.5633 of the wide) given the HAL's 0.60x, taken as its whole field (k 1); iOS's
  // crop ramps 1 -> 1.7754, then the wide's frames show 1.00x. Before: 0.60 x 1.7754 = 1.065 then 1.00 (-6.4%).
  const double of_wide = 1 / 1.7754, own = 0.60, z_end = 1.7754;
  double was = 0, step_max = 1, last = 0;
  bool black = false, back = false;

  for (int i = 0; i <= 40; i++) {
    double z = exp(log(z_end) * i / 40.0), k = ocf_limit_place(1, of_wide, own, z, z_end);
    // the picture placed at 1/k of the buffer, shown OWN x Z / K (the wide's units)
    double shown = own * z / k;

    black = black || k > z * 1.000001;
    if (last > 0) {
      step_max = fmax(step_max, shown / last);
      back = back || shown < last;
    }
    last = shown;
    if (i == 0)
      was = shown;
  }
  CHECK(fabs(was - 0.60) < 1e-9 && fabs(last - 1.0) < 0.002 && !black && !back);
  // the step at the hand-over to the wide's 1.00x: none (was 1.065)
  CHECK(fabs(last / 1.0 - 1) < 0.002);
  // each of iOS's 40 steps (1.44%) shown a little smaller, none larger
  CHECK(step_max < exp(log(z_end) / 40.0));
  // a picture at its field, a wider one, or a ratio past the bound: K as it was
  CHECK(ocf_limit_place(1, of_wide, of_wide, 1.5, z_end) == 1 && ocf_limit_place(1, of_wide, 0.5, 1.5, z_end) == 1 &&
      ocf_limit_place(1, of_wide, 0.8, 1.5, z_end) == 1 && ocf_limit_place(1.78, of_wide, 1.0, 1.5, z_end) == 1.78);
  // past the hand-over: the true field (k 1.065)
  CHECK(fabs(ocf_limit_place(1, of_wide, own, 2.5, z_end) - own / of_wide) < 1e-9);
}

// camera-lens56 (zm174): the frames' times paced by the sensor, not by when they were read
static void test_sensor_pts(void)
{
  // zm174's reads: the sensor every 33.3 ms, read 4-17 ms later; the times given are the sensor's pace exactly once the
  // least delay was seen, never later than the read
  static const double late[] = { 12, 9, 4, 17, 6, 13, 5, 16, 8, 4, 11, 15, 5, 9, 14, 4, 7, 12 };
  struct ocf_sensor_pts p = { 0 };
  uint64_t t0 = 5000000000ull, given[18];
  bool paced = true, early = true;

  for (int i = 0; i < 18; i++) {
    uint64_t sensor = t0 + (uint64_t)(i * 33333333.0), arrival = sensor + (uint64_t)(late[i] * 1e6) + 777;
    uint64_t lag = ocf_sensor_pts_lag(&p, sensor, arrival);

    given[i] = arrival - lag;
    early = early && lag <= arrival - sensor;
  }
  for (int i = 3; i < 17; i++) {
    double dt = (double)(given[i + 1] - given[i]) / 1e6;

    paced = paced && fabs(dt - 33.333) < 0.25;  // the drift's 20 us a frame, given back at the next least delay
  }
  CHECK(paced && early && p.resets == 0);
  // the sensor's time back, a gap: a new start, the read's own time
  CHECK(ocf_sensor_pts_lag(&p, t0, t0 + 30000000) == 0 && p.resets == 1);
  CHECK(ocf_sensor_pts_lag(&p, t0 + 900000000ull, t0 + 990000000ull) == 0 && p.resets == 2);
  // no sensor time: the read's
  CHECK(ocf_sensor_pts_lag(&p, 0, 123) == 0);
  // a read 200 ms late (past OCF_PTS_LAG_MAX_NS): a new start
  {
    struct ocf_sensor_pts q = { 0 };

    (void)ocf_sensor_pts_lag(&q, 1000000000ull, 1005000000ull);
    CHECK(ocf_sensor_pts_lag(&q, 1033333333ull, 1238333333ull) == 0 && q.resets == 1);
  }
}

// camera-lens55 (zm172): video's 10-bit preview (x420) matched and dissolved at a cut as the 8-bit one is
static void test_cut_10bit(void)
{
  enum { W = 192, H = 144 };
  static uint8_t p8[W * H], p16[W * H * 2], t8[OCF_THUMB_W * OCF_THUMB_H], t16[OCF_THUMB_W * OCF_THUMB_H], hi[W];

  // the thumbnail of a 16-bit plane is the 8-bit one of its high bytes
  for (int y = 0; y < H; y++)
    for (int x = 0; x < W; x++) {
      uint8_t v = (uint8_t)(16 + (x * 7 + y * 3 + (x * y) % 23) % 220);
      uint16_t s = (uint16_t)(((v << 2) | (x & 3)) << 6);  // ten bits at the top

      p8[y * W + x] = v;
      p16[2 * (y * W + x)] = (uint8_t)s, p16[2 * (y * W + x) + 1] = (uint8_t)(s >> 8);
    }
  ocf_luma_thumb(p8, W, W, H, t8);
  ocf_luma_thumb16(p16, W * 2, W, H, t16);
  CHECK(memcmp(t8, t16, sizeof(t8)) == 0);
  ocf_high_bytes(hi, p16 + 2 * W * 5, W);
  CHECK(memcmp(hi, p8 + W * 5, W) == 0);
  // the dissolve over a 16-bit plane: the 8-bit one's weights (within a level of 1024), the low six bits zero
  {
    uint8_t d8[8 * 6], d16[8 * 6 * 2], o[8 * 6];
    bool same = true, low = true;

    for (int i = 0; i < 8 * 6; i++) {
      uint16_t s = (uint16_t)((40 << 2) << 6);

      d8[i] = 40, o[i] = 200, d16[2 * i] = (uint8_t)s, d16[2 * i + 1] = (uint8_t)(s >> 8);
    }
    ocf_dissolve_feather(d8, 8, o, 8, 8, 6, 1, 2, OCF_SIDE_LEFT | OCF_SIDE_TOP, 179);
    ocf_dissolve_feather16(d16, 16, o, 8, 8, 6, 1, 2, OCF_SIDE_LEFT | OCF_SIDE_TOP, 179);
    for (int i = 0; i < 8 * 6; i++) {
      unsigned s = d16[2 * i] | d16[2 * i + 1] << 8;

      same = same && abs((int)(s >> 6) - d8[i] * 4) <= 4;
      low = low && (s & 0x3f) == 0;
    }
    CHECK(same && low);
    // CbCr pairs, and none laid at alpha 0
    memset(d16, 0, sizeof(d16));
    ocf_dissolve_feather16(d16, 16, o, 8, 4, 6, 2, 2, 0, 256);
    CHECK(d16[1] == 200 && d16[3] == 200 && d16[2 * 8 * 6 - 1] == 200);
    memset(d16, 0, sizeof(d16));
    ocf_dissolve_feather16(d16, 16, o, 8, 4, 6, 2, 2, 0, 0);
    CHECK(d16[1] == 0);
  }
}

// camera-lens44 (zm160): the cut's dissolve only over the old frame's picture, eased in from its sides; the glide
static void test_cut_lens44(void)
{
  // the feathered dissolve: no sides the plain one; a side's first pixel 1/(2F) of alpha, the whole from F on
  {
    uint8_t d[2][8 * 6], o[8 * 6];

    for (int i = 0; i < 8 * 6; i++) d[0][i] = d[1][i] = 0, o[i] = 200;
    ocf_dissolve(d[0], 8, o, 8, 8, 6, 128);
    ocf_dissolve_feather(d[1], 8, o, 8, 8, 6, 1, 4, 0, 128);
    CHECK(memcmp(d[0], d[1], sizeof(d[0])) == 0 && d[0][0] == 100);
    memset(d[1], 0, sizeof(d[1]));
    ocf_dissolve_feather(d[1], 8, o, 8, 8, 6, 1, 4, OCF_SIDE_LEFT | OCF_SIDE_RIGHT | OCF_SIDE_TOP | OCF_SIDE_BOTTOM,
        256);
    // row 0: 1/8 of it at each column (the top's); row 2 (5/8 at most) col 0 1/8, col 1 3/8, cols 2-5 5/8 (of 200)
    CHECK(d[1][0] == 25 && d[1][3] == 25 && d[1][2 * 8 + 0] == 25 && d[1][2 * 8 + 1] == 75 && d[1][2 * 8 + 2] == 125 &&
        d[1][2 * 8 + 3] == 125 && d[1][2 * 8 + 4] == 125 && d[1][2 * 8 + 7] == 25 && d[1][5 * 8 + 3] == 25);
    // the left side alone: the right column the whole
    memset(d[1], 0, sizeof(d[1]));
    ocf_dissolve_feather(d[1], 8, o, 8, 8, 6, 1, 2, OCF_SIDE_LEFT, 256);
    CHECK(d[1][0] == 50 && d[1][1] == 150 && d[1][2] == 200 && d[1][7] == 200 && d[1][5 * 8 + 7] == 200);
    // CbCr pairs: a pixel's two bytes the same weight
    memset(d[1], 0, sizeof(d[1]));
    ocf_dissolve_feather(d[1], 8, o, 8, 4, 6, 2, 2, OCF_SIDE_LEFT, 256);
    CHECK(d[1][0] == 50 && d[1][1] == 50 && d[1][2] == 150 && d[1][3] == 150 && d[1][4] == 200 && d[1][7] == 200);
  }
  // the glide: zm160's 1x -> 0.5x as the screen showed it (each frame cropped by the crop of the frame after it):
  // with lens43 the picture 0.91 of the screen at the hold (black around it) and a step back of 1.06; with the glide
  // no black, no frame standing, no step back, none over 9%, and the cut's time learned
  {
    struct replay a, b, c;

    cut_glide = false;
    a = replay_zm160_1to05(true);
    cut_glide = true;
    cut_glide_next = true;  // camera-lens46: camera-lens44's placement, oneios-camera-cut-glide-next=1
    b = replay_zm160_1to05(true);
    c = replay_zm160_1to05(false);
    cut_glide = cut_glide_next = false;

    if (getenv("REPLAY_DEBUG") != NULL)
      printf("zm160 1->.5: lens43 cover %.3f back %.3f still %d; glide cover %.3f step %.3f back %.3f still %d, "
          "learned %.0f ms; the screen this frame's crop: cover %.3f step %.3f back %.3f\n", a.cover_min,
          a.forced / 1000.0,
          a.frames, b.cover_min, b.step_max, b.forced / 1000.0, b.frames, zm160_learned / 1e6, c.cover_min, c.step_max,
          c.forced / 1000.0);
    CHECK(a.cover_min < 0.95 && a.forced > 1050);
    CHECK(b.cover_min > 0.999 && b.forced <= 1001 && b.frames == 0 && b.step_max < 1.095 && fabs(b.shown_end - 1 /
        RAMP_BASE_WIDE) < 0.002 && fabs(zm160_learned / 1e6 - 230) < 5);
    CHECK(c.cover_min > 0.999 && c.step_max < 1.14 && c.forced < 1060);
  }
  // zm157's 8x -> 1x: shown far from the telephoto picture's edge (past OCF_GLIDE_ROOM), no glide: as before
  for (int sk = 0; sk <= 1; sk++) {
    ramp_skip = sk;
    cut_glide = false;
    struct replay a = replay_zm157_8to1();
    cut_glide = true;
    struct replay b = replay_zm157_8to1();
    cut_glide = false;
    CHECK(a.step_max == b.step_max && a.forced == b.forced && a.shown_end == b.shown_end && a.ios_ratio == b.ios_ratio);
  }
  ramp_skip = false;
}


// camera-zoom4 (all1's story 2): the HAL's own zoom ramp, its results 1.33, 1.37, 1.40, 1.52, 1.56, 1.62 while one
// frame's picture was already at the zoom the next one says: that frame placed at the zoom its picture shows, every
// other one as its result says, and no step of the placed zooms against the pictures' past 1.5%
static void test_own_check_zoom4(void)
{
  static uint8_t img[Z6_W * Z6_H];
  uint8_t th[OCF_THUMB_W * OCF_THUMB_H];
  static const double said[] = { 1.00, 1.00, 1.33, 1.37, 1.40, 1.52, 1.56, 1.62, 1.68 };
  static const double shows[] = { 1.00, 1.00, 1.33, 1.37, 1.52, 1.52, 1.56, 1.62, 1.68 };   // frame 4 a frame early
  struct ocf_own_check c;
  const uint32_t cam = 0x80000005u;
  double placed[9];

  memset(&c, 0, sizeof c);
  CHECK(!ocf_own_check_wanted(&c, 1.0, 1.0, cam));                 // settled: no thumbnail
  CHECK(ocf_own_check_wanted(&c, 1.0, 3.02, cam));                 // asked away from the said: the HAL's zoom moves
  CHECK(!ocf_own_check_wanted(&c, 1.0, 3.02, 0));                  // no camera known: none
  for (int i = 0; i < 9; i++) {
    z6_render(img, shows[i], 1.0, 0, 0, 100, 60, 1, 3, 40 + (uint32_t)i);
    ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, th);
    CHECK(ocf_own_check_wanted(&c, said[i], 3.02, cam));
    placed[i] = said[i] * ocf_own_check_frame(&c, th, said[i], cam);
    if (getenv("REPLAY_DEBUG"))
      printf("zoom4 frame %d: said %.2f shows %.2f placed %.3f (ncc %.2f, scale %.3f)\n", i, said[i], shows[i], placed[i],
          c.found.ncc, c.found.scale);
    CHECK(fabs(placed[i] / shows[i] - 1) < 0.015);
    CHECK(i == 4 ? placed[i] != said[i] : placed[i] == said[i]);    // the right ones left as they say
  }
  CHECK(c.fixed_frames == 1 && c.checked == 7);                     // the first two: the same zoom, the reference
  // a result that keeps lagging (every picture a frame ahead of its result): no reference shows it, but the error
  // moves by less than OCF_OWN_CHECK_MIN a frame (frame 4, its lag 2.2% -> 8.6%, brought back to the lag around it)
  memset(&c, 0, sizeof c);
  double err_before = 0;
  for (int i = 2; i < 9; i++) {
    double ahead = i + 1 < 9 ? said[i + 1] : said[i] * 1.04;
    z6_render(img, ahead, 1.0, 0, 0, 100, 60, 1, 3, 60 + (uint32_t)i);
    ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, th);
    double p = said[i] * ocf_own_check_frame(&c, th, said[i], cam);
    if (getenv("REPLAY_DEBUG"))
      printf("zoom4 lag %d: said %.2f shows %.2f placed %.3f (scale %.3f)\n", i, said[i], ahead, p, c.found.scale);
    CHECK(i == 2 || fabs((ahead / p) / err_before - 1) < OCF_OWN_CHECK_MIN);
    err_before = ahead / p;
  }
  // another camera: the reference again, nothing checked; a frame not wanted forgets the one before
  memset(&c, 0, sizeof c);
  z6_render(img, 1.40, 1.0, 0, 0, 100, 60, 1, 3, 70);
  ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, th);
  CHECK(ocf_own_check_frame(&c, th, 1.40, cam) == 1);
  z6_render(img, 1.52, 1.0, 0, 0, 100, 60, 1, 3, 71);
  ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, th);
  CHECK(ocf_own_check_frame(&c, th, 1.40, cam + 1) == 1 && c.checked == 0);
  CHECK(ocf_own_check_frame(&c, NULL, 1.44, cam + 1) == 1 && !c.have);
  // a flat picture (noise alone): no match, as said
  memset(&c, 0, sizeof c);
  z6_render(img, 1.40, 1.0, 0, 0, 100, 0, 1, 3, 72);
  ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, th);
  (void)ocf_own_check_frame(&c, th, 1.37, cam);
  z6_render(img, 1.52, 1.0, 0, 0, 100, 0, 1, 3, 73);
  ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, th);
  CHECK(ocf_own_check_frame(&c, th, 1.40, cam) == 1 && c.checked == 1);
}


// camera-zoom6 (blob0's three stories, trap2's first): at the HAL's cut from the wide to its 3x camera the new camera's
// second frame was shown 7.3-8.5% larger than the frames around it, its result saying the zoom of the first. zoom4's
// check (only a moving zoom, and starting over at the camera change) never looks at it: the 8% stands. The frames
// after a cut checked each (EVERY): that frame placed at the zoom its picture shows, the others as said
static void test_cut_follow_zoom6(void)
{
  static uint8_t img[Z6_W * Z6_H];
  uint8_t th[OCF_THUMB_W * OCF_THUMB_H];
  // the last wide frame, then the 3x camera's: its first (the cut's own match), its second at the next one's zoom
  static const double said[] = { 1.00, 1.00, 1.00, 1.02, 1.05, 1.07 }, shows[] = { 1.00, 1.00, 1.08, 1.02, 1.05, 1.07 };
  static const uint32_t cam[] = { 0x80000005u, 0x80000006u, 0x80000006u, 0x80000006u, 0x80000006u, 0x80000006u };

  for (int every = 0; every <= 1; every++) {
    struct ocf_own_check c;
    double worst = 0;

    memset(&c, 0, sizeof c);
    c.every = every;
    for (int i = 0; i < 6; i++) {
      z6_render(img, shows[i], 1.0, 0, 0, 100, 60, 1, 3, 120 + (uint32_t)i);
      ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, th);
      double placed = said[i] * ocf_own_check_frame(&c, th, said[i], cam[i]);
      if (getenv("REPLAY_DEBUG"))
        printf("zoom6 every %d frame %d: said %.2f shows %.2f placed %.3f (ncc %.2f, scale %.3f)\n", every, i, said[i],
            shows[i], placed, c.found.ncc, c.found.scale);
      worst = fmax(worst, fabs(placed / shows[i] - 1));
      if (every)
        CHECK(i == 2 ? placed != said[i] : placed == said[i]);   // the right ones left as they say
      else if (i <= 2)
        CHECK(placed == said[i]);    // not checked: its result's zoom (and the frame after it then matched to that)
    }
    // without EVERY: blob0's 8% (the second frame not checked: its zoom said as the one before's; the next ones then
    // "fixed" against it, 5.6% off); with it: none
    CHECK(every ? worst < 0.015 : worst > 0.07);
    CHECK(every ? c.fixed_frames == 1 : c.fixed_frames == 3);
  }
}
// camera-zoom5: the thumbnail in bands and the match's scales as jobs on the scaler's helpers give what one pass gives,
// and the check run on them places all1's ramp the same
static void test_own_check_pool_zoom5(void)
{
  static uint8_t img[Z6_W * Z6_H], img2[Z6_W * Z6_H];
  uint8_t t1[OCF_THUMB_W * OCF_THUMB_H], t2[OCF_THUMB_W * OCF_THUMB_H], t3[OCF_THUMB_W * OCF_THUMB_H];
  static const double said[] = { 1.00, 1.33, 1.37, 1.40, 1.52, 1.56 }, shows[] = { 1.00, 1.33, 1.37, 1.52, 1.52, 1.56 };
  struct ocf_own_check serial, pooled;
  struct ocf_thumb_found m1, m2;

  CHECK(oneios_camera_scale_pool_start(3) == 0 && oneios_camera_scale_pool_helpers() == 3);
  z6_render(img, 1.0, 0.6, 0, 0, 20, 30, 0.35, 8, 81);
  z6_render(img2, 1.06, 1.0, 0.03, -0.01, 40, 60, 1, 3, 82);
  ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, t1);
  ocf_luma_thumb_apply(img, Z6_W, Z6_W, Z6_H, t2, oneios_camera_scale_pool_apply);
  CHECK(memcmp(t1, t2, sizeof t1) == 0);
  ocf_luma_thumb16(img, Z6_W, Z6_W / 2, Z6_H, t1);     // the 16-bit samples' (the frame's bytes as 450 of them a row)
  ocf_luma_thumb16_apply(img, Z6_W, Z6_W / 2, Z6_H, t2, oneios_camera_scale_pool_apply);
  CHECK(memcmp(t1, t2, sizeof t1) == 0);
  ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, t1);
  ocf_luma_thumb(img2, Z6_W, Z6_W, Z6_H, t3);
  for (int scaled = 0; scaled <= 1; scaled++) {
    bool f1 = ocf_thumb_match_scaled(t1, t3, 1, scaled, &m1), f2 = ocf_thumb_match_scaled_apply(t1, t3, 1, scaled, &m2,
        oneios_camera_scale_pool_apply);
    CHECK(f1 == f2 && m1.scale == m2.scale && m1.dx == m2.dx && m1.dy == m2.dy && m1.ncc == m2.ncc);
  }
  CHECK(fabs(m2.scale - 1.06) < 0.015);
  memset(&serial, 0, sizeof serial);
  memset(&pooled, 0, sizeof pooled);
  pooled.apply = oneios_camera_scale_pool_apply;
  for (int i = 0; i < 6; i++) {
    z6_render(img, shows[i], 1.0, 0, 0, 100, 60, 1, 3, 90 + (uint32_t)i);
    ocf_luma_thumb(img, Z6_W, Z6_W, Z6_H, t1);
    ocf_luma_thumb_apply(img, Z6_W, Z6_W, Z6_H, t2, pooled.apply);
    double a = ocf_own_check_frame(&serial, t1, said[i], 6), b = ocf_own_check_frame(&pooled, t2, said[i], 6);
    CHECK(a == b && (i == 3 ? fabs(said[i] * b / shows[i] - 1) < 0.015 : b == 1));
  }
  oneios_camera_scale_pool_stop();
  CHECK(oneios_camera_scale_pool_helpers() == 0);
}
static void test_cut_lens43(void)
{
  enum { BYTES = Z6_W * Z6_H * 3 / 2 };
  static uint8_t a[BYTES], b[BYTES], t[BYTES], shown[7][BYTES];
  uint8_t ta[OCF_THUMB_W * OCF_THUMB_H], tb[OCF_THUMB_W * OCF_THUMB_H];
  static const double scales[] = { 0.85, 0.88, 0.93, 1.0, 1.06, 1.12, 1.135, 1.17 };
  struct ocf_thumb_found m, m1;
  const uint64_t ms = 1000000ull;

  // the scale's search: each scale within 1.5%, the shift within 0.6% of the picture (the ultra-wide's frame against
  // the wide's at the model's same field)
  for (size_t i = 0; i < sizeof(scales) / sizeof(scales[0]); i++) {
    double s = scales[i], px = i % 2 ? -0.03 : 0.04, py = i % 3 ? 0.01 : -0.015;

    z6_render(a, 1.0, 0.6, 0, 0, 20, 30, 0.35, 8, 1 + (uint32_t)i);
    z6_render(b, 1.0 * s, 1.0, px, py, 40, 60, 1, 3, 20 + (uint32_t)i);
    ocf_luma_thumb(a, Z6_W, Z6_W, Z6_H, ta);
    ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
    CHECK(ocf_thumb_match_scaled(ta, tb, 1, true, &m) && fabs(m.scale - s) < 0.015 && fabs(m.dx - px) < 0.006 &&
        fabs(m.dy - py) < 0.006);
    (void)ocf_thumb_match(ta, tb, 1, &m1);
    CHECK(m1.scale == 1 && (fabs(s - 1) < 0.03 || m.ncc > m1.ncc));       // translation alone: a poorer match
    if (getenv("REPLAY_DEBUG"))
      printf("lens43 scale %.3f shift %.3f %.3f: found x%.3f %.3f %.3f ncc %.2f (translation alone: %s, ncc %.2f)\n", s,
          px, py, m.scale, m.dx, m.dy, m.ncc, m1.why ? m1.why : "matched", m1.ncc);
  }
  // fields as placed and a scale: the two together (the old picture held at 1.0x, the new cropped to 0.86x)
  z6_render(a, 1.0, 0.6, 0, 0, 30, 40, 0.35, 6, 3);
  z6_render(b, 0.86 * 1.08, 1.0, 0.02, 0, 36, 50, 1, 3, 4);
  ocf_luma_thumb(a, Z6_W, Z6_W, Z6_H, ta);
  ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
  CHECK(ocf_thumb_match_scaled(ta, tb, 0.86, true, &m) && fabs(m.scale - 1.08) < 0.015 && fabs(m.dx - 0.02) < 0.006);
  // past the scale's search (1.3): none; another scene, noise alone: none, as without the scale
  z6_render(b, 1.3, 1.0, 0, 0, 40, 60, 1, 3, 5);
  ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
  CHECK(!ocf_thumb_match_scaled(ta, tb, 1, true, &m) && m.dx == 0 && m.dy == 0);
  z6_render(b, 1, 1, 0.3, 0.2, 37, 17.5 / 0.24, 1, 8, 2);
  ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
  CHECK(!ocf_thumb_match_scaled(ta, tb, 1, true, &m));
  for (uint32_t seed = 0; seed < 8; seed++) {
    z6_render(a, 4.42, 0.63, 0, 0, 15, 0, 1, seed < 4 ? 8 : 40, 10 + seed);
    z6_render(b, 4.31, 1.06, 0, 0, 15, 0, 1, seed < 4 ? 8 : 40, 30 + seed);
    ocf_luma_thumb(a, Z6_W, Z6_W, Z6_H, ta);
    ocf_luma_thumb(b, Z6_W, Z6_W, Z6_H, tb);
    CHECK(!ocf_thumb_match_scaled(ta, tb, 4.31 / 4.42, true, &m));
  }

  // the window made the found scale larger about its middle, as far as the frame has room; smaller at most 1.12
  {
    uint32_t x = 160, y = 120, w = 1600, h = 1200;

    ocf_scale_window(1920, 1440, &x, &y, &w, &h, 1.12);
    CHECK(w == 1792 && h == 1344 && x == 64 && y == 48);
    x = 160, y = 120, w = 1600, h = 1200;
    ocf_scale_window(1920, 1440, &x, &y, &w, &h, 1.3);                     // past the room: the whole frame
    CHECK(w == 1920 && h == 1440 && x == 0 && y == 0);
    x = 0, y = 0, w = 1600, h = 1200;
    ocf_scale_window(1920, 1440, &x, &y, &w, &h, 1.1);                     // no room on its near side: as it was
    CHECK(w == 1600 && h == 1200 && x == 0 && y == 0);
    x = 160, y = 120, w = 1600, h = 1200;
    ocf_scale_window(1920, 1440, &x, &y, &w, &h, 0.9);
    CHECK(w == 1440 && h == 1080 && x == 240 && y == 180);
    x = 160, y = 120, w = 1600, h = 1200;
    ocf_scale_window(1920, 1440, &x, &y, &w, &h, 0.5);
    CHECK(w == 1428 && h == 1070 && x + w / 2 == 960 && y % 2 == 0);
  }

  // the spread match: the wide's first frame toned to the ultra-wide's last mean, spread and colour (within 1.5 levels,
  // 8% of the spread), eased to none over OCF_BLEND_SPREAD_NS; the mean's ratio alone (lens20) leaves the spread
  l43_nv12(a, 1.0, 0.6, 0, 0, 20, 30, 0.35, 8, 7, 135, 134);
  l43_nv12(b, 1.0, 1.0, 0, 0, 40, 60, 1, 3, 8, 126, 129);
  {
    struct ocf_means ma, mb, mt;
    struct ocf_blend bl = { 0 };
    struct ocf_tone tn;
    struct oneios_camera_frame fr = { .width = Z6_W, .height = Z6_H, .stride = Z6_W };

    ocf_picture_means(a, Z6_W, Z6_W, Z6_H, 1, &ma);
    ocf_picture_means(b, Z6_W, Z6_W, Z6_H, 1, &mb);
    bl.spread = true, bl.ns = OCF_BLEND_SPREAD_NS;
    ocf_blend_start(&bl, &ma, 1000 * ms);
    CHECK(ocf_blend_step(&bl, &mb, 1000 * ms, &tn) && tn.dy != 0);
    {
      struct oneios_camera_tone st = { tn.gain_q12, tn.dcb, tn.dcr, tn.dy };

      CHECK(oneios_camera_scale_nv12_tone(&fr, b, t, Z6_W, t + Z6_W * Z6_H, Z6_W, Z6_W, Z6_H, false, NULL, &st) == 0);
    }
    ocf_picture_means(t, Z6_W, Z6_W, Z6_H, 1, &mt);
    CHECK(fabs(mt.y - ma.y) < 1.5 && fabs(mt.sy - ma.sy) < 0.08 * ma.sy && fabs(mt.cb - ma.cb) < 1.5 &&
        fabs(mt.cr - ma.cr) < 1.5);
    if (getenv("REPLAY_DEBUG"))
      printf("lens43 tone: old Y %.1f spread %.1f, new %.1f %.1f, toned %.1f %.1f (gain %.3f, offset %d, Cb %d, "
          "Cr %d)\n",
          ma.y, ma.sy, mb.y, mb.sy, mt.y, mt.sy, tn.gain_q12 / 4096.0, tn.dy, tn.dcb, tn.dcr);
    CHECK(ocf_blend_step(&bl, &mb, 1250 * ms, &tn) && tn.gain_q12 > 4096 * 0.5 && tn.gain_q12 < 4096);
    CHECK(!ocf_blend_step(&bl, &mb, 1500 * ms, &tn) && tn.gain_q12 == 4096 && tn.dy == 0 && !bl.on);
    bl = (struct ocf_blend){ 0 };                                            // lens20's: the mean's ratio, no offset
    ocf_blend_start(&bl, &ma, 0);
    CHECK(ocf_blend_step(&bl, &mb, 0, &tn) && tn.dy == 0 &&
        abs((int)tn.gain_q12 - (int)lround(ma.y / mb.y * 4096)) <= 1);
    bl = (struct ocf_blend){ .spread = true };                               // a flat picture: the mean's ratio
    {
      struct ocf_means fa = ma, fb = mb;

      fa.sy = 1, fb.sy = 1;
      ocf_blend_start(&bl, &fa, 0);
      CHECK(ocf_blend_step(&bl, &fb, 0, &tn) && tn.dy == 0);
    }
  }

  // the dissolve: 0.7 of the old frame at the cut, eased to none over 180 ms; at 30 frames a second no frame more
  // than a quarter of the way from one picture to the other
  CHECK(ocf_dissolve_alpha(0) == 179 && ocf_dissolve_alpha(OCF_DISSOLVE_NS) == 0 && ocf_dissolve_alpha(1000 * ms) == 0);
  for (uint64_t f = 0; f < 8; f++) {
    unsigned now = ocf_dissolve_alpha(f * 33333333ull), next = ocf_dissolve_alpha((f + 1) * 33333333ull);

    CHECK(next <= now && now - next <= 64);
  }
  {
    uint8_t d[8] = { 100, 100, 0, 255, 7, 7, 7, 7 }, o[8] = { 200, 100, 255, 0, 9, 9, 9, 9 };

    ocf_dissolve(d, 4, o, 4, 4, 2, 179);
    CHECK(d[0] == 170 && d[1] == 100 && d[2] == 178 && d[3] == 77 && d[4] == 8);
    ocf_dissolve(d, 4, o, 4, 4, 2, 0);
    CHECK(d[0] == 170);
    ocf_dissolve(d, 4, o, 4, 4, 2, 256);
    CHECK(memcmp(d, o, 8) == 0);
  }

  // the cut as shown: the old frame, then six of the new camera's (toned, the old dissolved over them). The largest
  // change between two frames shown, as a mean absolute difference of the luma: lens42's (the new frames as they come)
  // against lens43's
  {
    struct ocf_means ma, mb;
    struct ocf_blend bl = { .spread = true, .ns = OCF_BLEND_SPREAD_NS };
    struct oneios_camera_frame fr = { .width = Z6_W, .height = Z6_H, .stride = Z6_W };
    double raw = 0, made = 0;

    l43_nv12(a, 1.0, 0.6, 0, 0, 20, 30, 0.35, 8, 9, 135, 134);
    l43_nv12(b, 1.0, 1.0, 0, 0, 40, 60, 1, 3, 10, 126, 129);
    ocf_picture_means(a, Z6_W, Z6_W, Z6_H, 1, &ma);
    ocf_picture_means(b, Z6_W, Z6_W, Z6_H, 1, &mb);
    ocf_blend_start(&bl, &ma, 0);
    memcpy(shown[0], a, BYTES);
    raw = l43_mad(a, b);
    for (int k = 1; k < 7; k++) {
      uint64_t at = (uint64_t)(k - 1) * 33333333ull;
      struct ocf_tone tn;

      (void)ocf_blend_step(&bl, &mb, at, &tn);
      {
        struct oneios_camera_tone st = { tn.gain_q12, tn.dcb, tn.dcr, tn.dy };

        uint8_t *sk = shown[k];

        int rc = oneios_camera_scale_nv12_tone(&fr, b, sk, Z6_W, sk + Z6_W * Z6_H, Z6_W, Z6_W, Z6_H, false, NULL, &st);

        CHECK(rc == 0);
      }
      ocf_dissolve(shown[k], Z6_W, a, Z6_W, Z6_W, Z6_H * 3 / 2, ocf_dissolve_alpha(at));
      made = fmax(made, l43_mad(shown[k - 1], shown[k]));
    }
    // the rest of the way after the six: the tone's ease, a step of a few levels at most
    CHECK(made < 0.45 * raw);
    if (getenv("REPLAY_DEBUG"))
      printf("lens43 cut: the largest change between two frames shown %.1f levels (as they come: %.1f)\n", made, raw);
  }
}

int main(void)
{
  ios_ramp();
  test_cut_align();
  test_cut_align_zm156();
  test_cut_lens43();
  test_own_check_zoom4();
  test_cut_follow_zoom6();
  test_cut_lens44();
  test_cut_10bit();
  test_sensor_pts();
  test_limit_place();
  test_lens_place_exact();
  test_cut_lens45();
  test_cut_lens46();
  test_cut_lens47();
  test_cut_lens48();
  test_cut_lens49();
  test_video_predict();
  test_video_guess();
  test_group_zoom();
  still_plans();
  capture_results();
  still_evm();
  neutral_ltm();
  photo_tone();
  still_evm_level();
  nv12_mean();
  lens_places();
  member_shares();
  dark_streams();
  second_camera();
  pinhole();
  hub_asks();
  windows();
  formats();
  companions();
  front_devices();
  white_balance();
  scalers();
  bands();
  scale_helpers();
  test_own_check_pool_zoom5();       // after the pool's own test: it starts and stops the helpers too
  still_slots();
  pool_lifecycle();
  isp_motion();
  motion_times();
  printf("%s: %d formats, scalers and pool checks, %d failed\n", failures ? "FAILED" : "ok", checks, failures);
  return failures != 0;
}
