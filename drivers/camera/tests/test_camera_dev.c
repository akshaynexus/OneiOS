// SPDX-License-Identifier: MIT
// Host test of the camera node's pure parts (../oneios_camera.h): the commands a reader writes, the
// request that goes to the host, which frames from the host are handed on, the header a reader gets.
#include "oneios_camera.h"
#include <stddef.h>
#include <stdio.h>
#include <string.h>

static int failures, checks;
#define CHECK(cond) do { checks++; if (!(cond)) { failures++; printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond); } } while (0)

int main(void)
{
  struct oca_state s;
  oca_defaults(&s);
  CHECK(s.sensor == ONEIOS_CAMERA_WIDE && s.width == 1280 && s.height == 720 && s.fps == 30 && !s.started && !s.restart);
  // The roles of the wire are the sensors of the ABI.
  CHECK((int)ONEIOS_CAMERA_WIDE == (int)OC_ROLE_WIDE && (int)ONEIOS_CAMERA_FRONT == (int)OC_ROLE_FRONT && (int)ONEIOS_CAMERA_ULTRAWIDE == (int)OC_ROLE_ULTRAWIDE &&
        (int)ONEIOS_CAMERA_TELE3 == (int)OC_ROLE_TELE3 && (int)ONEIOS_CAMERA_TELE5 == (int)OC_ROLE_TELE5);

  // Before the start a selection asks for no restart; after it, only a change does.
  struct oneios_camera_command c = { .command = ONEIOS_CAMERA_SENSOR, .a = ONEIOS_CAMERA_FRONT };
  CHECK(oca_command(&s, &c) == 0 && s.sensor == ONEIOS_CAMERA_FRONT && !s.restart);
  s.started = true;
  CHECK(oca_command(&s, &c) == 0 && !s.restart);
  c.a = ONEIOS_CAMERA_TELE5;
  CHECK(oca_command(&s, &c) == 0 && s.sensor == ONEIOS_CAMERA_TELE5 && s.restart);
  c.a = 0;
  CHECK(oca_command(&s, &c) == 19 && s.sensor == ONEIOS_CAMERA_TELE5);
  c.a = 6;
  CHECK(oca_command(&s, &c) == 19);
  s.restart = false;
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_FORMAT, .a = 1920, .b = 1080, .c = 60 };
  CHECK(oca_command(&s, &c) == 0 && s.width == 1920 && s.height == 1080 && s.fps == 60 && s.restart);
  s.restart = false;
  CHECK(oca_command(&s, &c) == 0 && !s.restart);
  c.c = 0;                                                   // 0 = 30 frames a second
  CHECK(oca_command(&s, &c) == 0 && s.fps == 30 && s.restart);
  static const uint32_t bad[][3] = { { OC_MAX_WIDTH + 2, 1080, 30 }, { 1920, OC_MAX_HEIGHT + 2, 30 }, { 0, 0, 30 }, { 641, 480, 30 }, { 640, 481, 30 }, { 640, 480, 241 }, { 14, 480, 30 } };
  for (unsigned i = 0; i < sizeof bad / sizeof bad[0]; i++) {
    c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_FORMAT, .a = bad[i][0], .b = bad[i][1], .c = bad[i][2] };
    CHECK(oca_command(&s, &c) == 22 && s.width == 1920 && s.height == 1080);
  }
  // What a raw-sensor reader sends is taken and does nothing.
  for (uint32_t ignored = ONEIOS_CAMERA_KEEP; ignored <= ONEIOS_CAMERA_MODE; ignored++) {
    if (ignored == ONEIOS_CAMERA_SENSOR) continue;
    struct oca_state before = s;
    c = (struct oneios_camera_command){ .command = ignored, .a = 1000, .b = 512 };
    CHECK(oca_command(&s, &c) == 0 && !memcmp(&before, &s, sizeof s));
  }
  c = (struct oneios_camera_command){ .command = 77 };
  CHECK(oca_command(&s, &c) == 22);

  // Torch commands: role 0 (default) or 1..=TELE5, level 0..=1000; never mutates streaming state.
  struct oca_state torch_before = s;
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_TORCH, .a = 0, .b = 750 };
  CHECK(oca_command(&s, &c) == 0 && !memcmp(&torch_before, &s, sizeof s));
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_TORCH, .a = ONEIOS_CAMERA_WIDE, .b = 1000 };
  CHECK(oca_command(&s, &c) == 0);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_TORCH, .a = ONEIOS_CAMERA_TELE5 + 1, .b = 500 };
  CHECK(oca_command(&s, &c) == 19);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_TORCH, .a = ONEIOS_CAMERA_WIDE, .b = 1001 };
  CHECK(oca_command(&s, &c) == 22);
  // Zoom commands: role 0..=TELE5, ratio x1000 in ONEIOS_CAMERA_ZOOM_MIN..MAX (0.1x..100x); never mutates streaming state.
  struct oca_state zoom_before = s;
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = 0, .b = 3000 };
  CHECK(oca_command(&s, &c) == 0 && !memcmp(&zoom_before, &s, sizeof s));
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = ONEIOS_CAMERA_WIDE, .b = 100 };
  CHECK(oca_command(&s, &c) == 0);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = ONEIOS_CAMERA_FRONT, .b = 100000 };
  CHECK(oca_command(&s, &c) == 0);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = ONEIOS_CAMERA_WIDE, .b = 99 };
  CHECK(oca_command(&s, &c) == 22);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = ONEIOS_CAMERA_WIDE, .b = 100001 };
  CHECK(oca_command(&s, &c) == 22);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = ONEIOS_CAMERA_WIDE, .b = 0 };
  CHECK(oca_command(&s, &c) == 22);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = ONEIOS_CAMERA_TELE5 + 1, .b = 1000 };
  CHECK(oca_command(&s, &c) == 19);
  CHECK(!memcmp(&zoom_before, &s, sizeof s));
  // Exposure commands (Smart HDR's EV- frame): role 0..=TELE5, bias in milli-EV -4000..4000, frames 0..8; no state.
  struct oca_state exposure_before = s;
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_EXPOSURE, .a = 0, .b = (uint32_t)-2000, .c = 1 };
  CHECK(oca_command(&s, &c) == 0 && !memcmp(&exposure_before, &s, sizeof s));
  c.b = (uint32_t)ONEIOS_CAMERA_EXPOSURE_MIN; CHECK(oca_command(&s, &c) == 0);
  c.b = (uint32_t)(ONEIOS_CAMERA_EXPOSURE_MIN - 1); CHECK(oca_command(&s, &c) == 22);
  c.b = ONEIOS_CAMERA_EXPOSURE_MAX + 1; CHECK(oca_command(&s, &c) == 22);
  c.b = 0; c.c = ONEIOS_CAMERA_EXPOSURE_FRAMES_MAX + 1; CHECK(oca_command(&s, &c) == 22);
  c.c = 0; c.a = ONEIOS_CAMERA_TELE5 + 1; CHECK(oca_command(&s, &c) == 19);
  CHECK(!memcmp(&exposure_before, &s, sizeof s) && oca_is_control(ONEIOS_CAMERA_EXPOSURE));
  struct oc_request r;
  CHECK(oca_is_control(ONEIOS_CAMERA_TORCH) && oca_is_control(ONEIOS_CAMERA_ZOOM) && !oca_is_control(ONEIOS_CAMERA_SENSOR) &&
        !oca_is_control(ONEIOS_CAMERA_FORMAT) && oca_is_control(ONEIOS_CAMERA_STILL) && !oca_is_control(11));
  c = (struct oneios_camera_command){ .command = 12 };   // 10 is META (2026-12-11), 11 SECOND (2026-12-12)
  CHECK(oca_command(&s, &c) == 22);
  // STILL (2026-12-10): a role, a bias in the exposure's range, a tag 1..0xffff; it changes no state.
  struct oca_state still_before = s;
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_STILL, .a = 0, .b = (uint32_t)-2000, .c = 1 };
  CHECK(oca_command(&s, &c) == 0 && !memcmp(&still_before, &s, sizeof s));
  c.c = ONEIOS_CAMERA_STILL_TAG_MAX; CHECK(oca_command(&s, &c) == 0);
  c.c = 0; CHECK(oca_command(&s, &c) == 22);
  c.c = ONEIOS_CAMERA_STILL_TAG_MAX + 1; CHECK(oca_command(&s, &c) == 22);
  c.c = 5; c.b = (uint32_t)(ONEIOS_CAMERA_EXPOSURE_MIN - 1); CHECK(oca_command(&s, &c) == 22);
  c.b = 0; c.a = ONEIOS_CAMERA_TELE5 + 1; CHECK(oca_command(&s, &c) == 19);
  CHECK(!memcmp(&still_before, &s, sizeof s));
  // FORMAT's d: the photograph's size for a still stream (none, or a picture the transport carries); a change restarts.
  {
    struct oca_state p = s;
    p.started = true; p.restart = false;
    c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_FORMAT, .a = p.width, .b = p.height, .c = p.fps, .d = 4080u << 16 | 3060u };
    CHECK(oca_command(&p, &c) == 0 && p.still_w == 4080 && p.still_h == 3060 && p.restart);
    p.restart = false;
    CHECK(oca_command(&p, &c) == 0 && !p.restart);
    c.d = 4081u << 16 | 3060u; CHECK(oca_command(&p, &c) == 22 && p.still_w == 4080);
    c.d = (OC_MAX_WIDTH + 2) << 16 | 3060u; CHECK(oca_command(&p, &c) == 22);
    c.d = 4080u << 16; CHECK(oca_command(&p, &c) == 22);
    oca_request(&p, OC_FRAME_BYTES_MAX, &r);
    CHECK(r.code == OC_CMD_START && r.still_width == 4080 && r.still_height == 3060);
    oca_request(&p, OC_FRAME_BYTES_LEGACY, &r);              // within the room, as the stream
    CHECK(r.still_width * r.still_height * 3 / 2 <= OC_FRAME_BYTES_LEGACY && r.still_width <= 1920 && r.still_width >= 1400);
    c.d = 0; CHECK(oca_command(&p, &c) == 0 && p.still_w == 0 && p.restart);
    oca_request(&p, OC_FRAME_BYTES_MAX, &r);
    CHECK(r.still_width == 0 && r.still_height == 0);
  }

  oca_request(&s, OC_FRAME_BYTES_MAX, &r);
  CHECK(r.code == OC_CMD_START && r.role == OC_ROLE_TELE5 && r.width == 1920 && r.height == 1080 && r.fps == 30 && r.room == OC_FRAME_BYTES_MAX);
  // 4K and the 12 MP 4:3 frame are accepted and asked as they are when the buffers hold them
  struct oca_state big = s;
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_FORMAT, .a = 3840, .b = 2160, .c = 60 };
  CHECK(oca_command(&big, &c) == 0 && big.width == 3840 && big.height == 2160 && big.fps == 60);
  oca_request(&big, OC_FRAME_BYTES_MAX, &r);
  CHECK(r.width == 3840 && r.height == 2160 && r.fps == 60);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_FORMAT, .a = 4032, .b = 3024, .c = 30 };
  CHECK(oca_command(&big, &c) == 0);
  oca_request(&big, OC_FRAME_BYTES_MAX, &r);
  CHECK(r.width == 4032 && r.height == 3024);
  // legacy buffers (an older host: room 0): the same shape within 1920x1080's bytes, as an older host takes
  oca_request(&big, 0, &r);
  CHECK(r.room == OC_FRAME_BYTES_LEGACY && r.width * r.height * 3 / 2 <= OC_FRAME_BYTES_LEGACY && r.width <= 1920 && r.height <= 1080 &&
        !(r.width & 1) && !(r.height & 1) && r.width * 3 >= r.height * 4 - 8 && r.width * 3 <= r.height * 4 + 8);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_FORMAT, .a = 3840, .b = 2160, .c = 30 };
  CHECK(oca_command(&big, &c) == 0);
  oca_request(&big, OC_FRAME_BYTES_LEGACY, &r);
  CHECK(r.width == 1920 && r.height == 1080);
  // oc_room and oc_fit at their edges
  CHECK(oc_room(0) == OC_FRAME_BYTES_LEGACY && oc_room(0xffffffffu) == OC_FRAME_BYTES_MAX && oc_room(1000) == 1000);
  uint32_t fw = 8160, fh = 6120;
  oc_fit(&fw, &fh, 0xffffffffu);
  CHECK(fw <= OC_MAX_WIDTH && fh <= OC_MAX_HEIGHT && fw >= 4000 && !(fw & 1) && !(fh & 1));
  fw = 8; fh = 4000;
  oc_fit(&fw, &fh, 100);
  CHECK(fw == 8 && fh == 4000);                 // nonsense is left for the caller's check

  // Torch request role selection: explicit role kept; role 0 picks active non-front sensor, else OC_ROLE_NONE.
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_TORCH, .a = ONEIOS_CAMERA_WIDE, .b = 500 };
  oca_torch_request(&s, &c, &r);
  CHECK(r.code == OC_CMD_TORCH && r.role == OC_ROLE_WIDE && r.width == 500);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_TORCH, .a = 0, .b = 800 };
  oca_torch_request(&s, &c, &r);
  CHECK(r.code == OC_CMD_TORCH && r.role == OC_ROLE_TELE5 && r.width == 800);
  struct oca_state front = s;
  front.sensor = ONEIOS_CAMERA_FRONT;
  oca_torch_request(&front, &c, &r);
  CHECK(r.code == OC_CMD_TORCH && r.role == OC_ROLE_NONE && r.width == 800);
  oca_torch_request(NULL, &c, &r);
  CHECK(r.code == OC_CMD_TORCH && r.role == OC_ROLE_NONE && r.width == 800);

  // Zoom request role selection: explicit role kept; role 0 picks the session's camera, front included, else NONE.
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = ONEIOS_CAMERA_ULTRAWIDE, .b = 600 };
  oca_zoom_request(&s, &c, &r);
  CHECK(r.code == OC_CMD_ZOOM && r.role == OC_ROLE_ULTRAWIDE && r.width == 600 && r.height == 0 && r.fps == 0);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_ZOOM, .a = 0, .b = 5000 };
  oca_zoom_request(&s, &c, &r);
  CHECK(r.code == OC_CMD_ZOOM && r.role == OC_ROLE_TELE5 && r.width == 5000);
  oca_zoom_request(&front, &c, &r);
  CHECK(r.code == OC_CMD_ZOOM && r.role == OC_ROLE_FRONT && r.width == 5000);
  oca_zoom_request(NULL, &c, &r);
  CHECK(r.code == OC_CMD_ZOOM && r.role == OC_ROLE_NONE && r.width == 5000);
  // oca_control_request picks the request by the command.
  oca_control_request(&front, &c, &r);
  CHECK(r.code == OC_CMD_ZOOM && r.role == OC_ROLE_FRONT && r.width == 5000);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_TORCH, .a = 0, .b = 300 };
  oca_control_request(&front, &c, &r);
  CHECK(r.code == OC_CMD_TORCH && r.role == OC_ROLE_NONE && r.width == 300);
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_EXPOSURE, .a = 0, .b = (uint32_t)-2000, .c = 0 };
  oca_control_request(&s, &c, &r);
  CHECK(r.code == OC_CMD_EXPOSURE && r.role == OC_ROLE_TELE5 && (int32_t)r.width == -2000 && r.height == 1 && r.fps == 0);
  c.a = ONEIOS_CAMERA_WIDE; c.c = 3;
  oca_control_request(NULL, &c, &r);
  CHECK(r.code == OC_CMD_EXPOSURE && r.role == OC_ROLE_WIDE && r.height == 3);
  // The still request and its frame: the tag both ways, a still is NV12 for the frame check, the header says it.
  c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_STILL, .a = 0, .b = (uint32_t)-2000, .c = 42 };
  oca_control_request(&s, &c, &r);
  CHECK(r.code == OC_CMD_STILL && r.role == OC_ROLE_TELE5 && (int32_t)r.width == -2000 && r.height == 42 && r.fps == 0);
  CHECK(oc_frame_still_tag(OC_FMT_NV12) == 0 && oc_frame_still_tag(oc_still_format(OC_FMT_NV12, 42)) == 42 &&
        (oc_still_format(OC_FMT_NV12, 0xffff) & OC_FMT_MASK) == OC_FMT_NV12 && oc_frame_still_tag(oc_still_format(OC_FMT_NV12, 0x1ffff)) == 0xffff);
  // The frame's exposure word: ISO and the bias, both ways, clamped.
  CHECK(oc_exposure_iso(oc_exposure_pack(125, -2000)) == 125 && oc_exposure_bias(oc_exposure_pack(125, -2000)) == -2000);
  CHECK(oc_exposure_bias(oc_exposure_pack(70000, -9000)) == OC_EXPOSURE_BIAS_MIN && oc_exposure_iso(oc_exposure_pack(70000, 0)) == 0xffff);
  CHECK(oc_exposure_bias(oc_exposure_pack(0, 1500)) == 1500 && oc_exposure_pack(0, 0) == 0);

  // Frames from the host: only one whose sizes agree with each other and with what was written.
  struct oc_frame f = { .magic = OC_FRAME_MAGIC, .sequence = 7, .timestamp_ns = 0x1122334455667788ull, .width = 1280, .height = 720, .stride = 1280,
                        .format = OC_FMT_NV12, .bytes = 1280 * 720 * 3 / 2, .role = OC_ROLE_FRONT, .orientation = 270, .fps = 30 };
  CHECK(oca_frame_ok(&f, OC_FRAME_DATA + f.bytes));
  CHECK(!oca_frame_ok(&f, OC_FRAME_DATA + f.bytes - 1) && !oca_frame_ok(&f, 10));
  struct oc_frame g = f;
  g.magic = 1; CHECK(!oca_frame_ok(&g, OC_BUFFER_BYTES));
  g = f; g.bytes++; CHECK(!oca_frame_ok(&g, OC_BUFFER_BYTES));
  g = f; g.width = OC_MAX_WIDTH + 2; g.stride = OC_MAX_WIDTH + 2; g.bytes = g.stride * 720 * 3 / 2; CHECK(!oca_frame_ok(&g, OC_BUFFER_BYTES));
  g = f; g.width = 3840; g.height = 2160; g.stride = 3840; g.bytes = 3840 * 2160 * 3 / 2; CHECK(oca_frame_ok(&g, OC_BUFFER_BYTES));
  CHECK(!oca_frame_ok(&g, OC_FRAME_DATA + OC_FRAME_BYTES_LEGACY));       // more than a legacy buffer holds
  g = f; g.height = 0x80000000u; CHECK(!oca_frame_ok(&g, OC_BUFFER_BYTES));        // sizes that wrap around
  g = f; g.stride = 640; g.bytes = 640 * 720 * 3 / 2; CHECK(!oca_frame_ok(&g, OC_BUFFER_BYTES));
  g = f; g.format = 9; CHECK(!oca_frame_ok(&g, OC_BUFFER_BYTES));
  g = (struct oc_frame){ .magic = OC_FRAME_MAGIC }; CHECK(!oca_frame_ok(&g, OC_FRAME_DATA));   // an empty buffer
  g = f; g.width = OC_MAX_WIDTH; g.height = OC_MAX_HEIGHT; g.stride = OC_MAX_WIDTH; g.bytes = OC_FRAME_BYTES_MAX; CHECK(oca_frame_ok(&g, OC_BUFFER_BYTES));

  struct oneios_camera_frame h;
  memset(&h, 0xee, sizeof h);
  oca_header(&h, &f, OC_FACING_FRONT, 123456789);
  CHECK(!memcmp(h.magic, ONEIOS_CAMERA_MAGIC, 8) && h.header_bytes == 120 && h.width == 1280 && h.height == 720 && h.stride == 1280 && h.format == ONEIOS_CAMERA_NV12);
  CHECK(h.orientation == 270 && h.facing == 0 && h.sequence == 7 && h.time == 123456789 && h.fps == 30 && h.sensor == ONEIOS_CAMERA_FRONT);
  CHECK(((uint64_t)h.host_time_hi << 32 | h.host_time_lo) == f.timestamp_ns && h.focus == ONEIOS_CAMERA_NO_FOCUS && h.gain == h.gain_unity && h.exposure_lines == 0 && h.sensor_w == 0);
  // The frame's exposure from the host: the time in mode, the ISO in gain, the bias in margin.
  g = f; g.reserved[0] = 2083; g.reserved[1] = oc_exposure_pack(125, -2000);
  oca_header(&h, &g, OC_FACING_BACK, 1);
  CHECK(h.mode == 2083 && h.gain == 320 && h.gain_unity == 256 && (int32_t)h.margin == -2000 && h.exposure_lines == 0);
  CHECK(oca_frame_ok(&g, OC_FRAME_DATA + g.bytes));
  oca_header(&h, &f, OC_FACING_BACK, 1);
  CHECK(h.mode == 0 && h.gain == 256 && h.margin == 0);
  // A still from the host (OC_CMD_STILL): handed on as any frame, its header says the still and its tag.
  g = f; g.format = oc_still_format(OC_FMT_NV12, 7);
  CHECK(oca_frame_ok(&g, OC_FRAME_DATA + g.bytes) && oca_frame_is_still(&g) && !oca_frame_is_still(&f));
  oca_header(&h, &g, OC_FACING_BACK, 1);
  CHECK(h.still == (ONEIOS_CAMERA_STILL_FRAME | 7) && h.format == ONEIOS_CAMERA_NV12);
  oca_header(&h, &f, OC_FACING_BACK, 1);
  CHECK(h.still == 0);
  g = f; g.format = OC_FRAME_STILL | 9u; CHECK(!oca_frame_ok(&g, OC_BUFFER_BYTES));   // a still of another format
  // The capture result (OC_FRAME_META, 2026-12-11). An older kernel's checks take the flag as nothing: the frame is
  // NV12, not a still, its used length longer than the picture.
  {
    static uint64_t buf[(OC_FRAME_DATA + 64 * 32 * 3 / 2 + OC_FRAME_META_ROOM) / 8];
    uint8_t *buffer = (uint8_t *)buf, *picture = buffer + OC_FRAME_DATA;
    struct oc_frame mf = { .magic = OC_FRAME_MAGIC, .sequence = 3, .width = 64, .height = 30, .stride = 66,
                           .format = OC_FMT_NV12 | OC_FRAME_META, .bytes = 66 * 30 * 3 / 2, .role = OC_ROLE_WIDE, .fps = 30 };
    uint32_t at = oc_frame_meta_offset(mf.bytes), end = at + OC_META_BYTES_V1;
    struct oc_frame_meta wm = { .magic = OC_META_MAGIC, .version = OC_META_VERSION, .bytes = OC_META_BYTES_V1,
                                .known = OC_META_SENSITIVITY | OC_META_BOOST | OC_META_EXPOSURE | OC_META_AE_STATE |
                                         OC_META_AF_STATE | OC_META_AWB_STATE | OC_META_GAINS | OC_META_APERTURE | 0x8000u,
                                .sensitivity = 100, .boost = 125, .sensitivity_max = 3200, .exposure_ns = 16666666,
                                .frame_ns = 33333333, .aperture_milli = 1700, .focal_um = 6300, .ae_state = 2, .af_state = 2,
                                .awb_state = 3, .gains_milli = { 2010, 1000, 1000, 1620 } };
    struct oneios_camera_meta mm;
    CHECK(at == OC_FRAME_DATA + 2976 && at % 8 == 0 && end <= sizeof buf);    // 2970 bytes of picture, rounded to 8
    memcpy(buffer + at, &wm, sizeof wm);
    CHECK(oca_frame_ok(&mf, end) && !oca_frame_is_still(&mf) && (mf.format & OC_FMT_MASK) == OC_FMT_NV12);
    oca_meta(&mm, &mf, picture, end);
    CHECK(mm.magic == ONEIOS_CAMERA_META_MAGIC && mm.known == (wm.known & ONEIOS_CAMERA_META_ALL) && mm.sensitivity == 100 && mm.boost == 125);
    CHECK(mm.sensitivity_max == 3200 && mm.exposure_ns == 16666666 && mm.frame_ns == 33333333 && mm.aperture_milli == 1700 && mm.focal_um == 6300);
    CHECK(mm.ae_state == ONEIOS_CAMERA_AE_CONVERGED && mm.af_state == ONEIOS_CAMERA_AF_PASSIVE_FOCUSED && mm.awb_state == ONEIOS_CAMERA_AWB_LOCKED);
    CHECK(mm.gains_milli[0] == 2010 && mm.gains_milli[3] == 1620 && mm.cct_k == 0);
    // not whole, not flagged, not one: nothing known
    oca_meta(&mm, &mf, picture, end - 1);
    CHECK(mm.magic == ONEIOS_CAMERA_META_MAGIC && mm.known == 0 && mm.sensitivity == 0);
    g = mf; g.format = OC_FMT_NV12;
    oca_meta(&mm, &g, picture, end);
    CHECK(mm.known == 0);
    wm.magic = OC_FRAME_MAGIC; memcpy(buffer + at, &wm, sizeof wm);
    oca_meta(&mm, &mf, picture, end);
    CHECK(mm.known == 0);
    wm.magic = OC_META_MAGIC; wm.bytes = OC_META_BYTES_V1 - 8; memcpy(buffer + at, &wm, sizeof wm);
    oca_meta(&mm, &mf, picture, end);
    CHECK(mm.known == 0);
    wm.bytes = OC_META_BYTES_V1 + 16; wm.version = 2; memcpy(buffer + at, &wm, sizeof wm);  // a later block: its v1 part
    oca_meta(&mm, &mf, picture, end);
    CHECK(mm.known != 0 && mm.sensitivity == 100);
    // version 2 (2026-12-12): the zoom the frame shows and its physical camera, only from a block and a used length
    // that hold them; an id above 254 is left out
    wm.bytes = OC_META_BYTES_V2; wm.known |= OC_META_ZOOM | OC_META_PHYSICAL; wm.zoom_milli = 4300; wm.physical = 6;
    memcpy(buffer + at, &wm, sizeof wm);
    CHECK(sizeof wm == OC_META_BYTES_V2 && at + OC_META_BYTES_V2 <= sizeof buf);
    oca_meta(&mm, &mf, picture, at + OC_META_BYTES_V2);
    CHECK((mm.known & (ONEIOS_CAMERA_META_ZOOM | ONEIOS_CAMERA_META_PHYSICAL)) == (ONEIOS_CAMERA_META_ZOOM | ONEIOS_CAMERA_META_PHYSICAL) &&
          mm.zoom_milli == 4300 && mm.physical == 6 && mm.sensitivity == 100);
    oca_meta(&mm, &mf, picture, end);            // a used length of version 1's block only
    CHECK(mm.sensitivity == 100 && !(mm.known & (ONEIOS_CAMERA_META_ZOOM | ONEIOS_CAMERA_META_PHYSICAL)) && mm.zoom_milli == 0);
    wm.bytes = OC_META_BYTES_V1; memcpy(buffer + at, &wm, sizeof wm);       // an older host's block, bits or not
    oca_meta(&mm, &mf, picture, at + OC_META_BYTES_V2);
    CHECK(!(mm.known & (ONEIOS_CAMERA_META_ZOOM | ONEIOS_CAMERA_META_PHYSICAL)) && mm.physical == 0);
    wm.bytes = OC_META_BYTES_V2; wm.physical = 300; memcpy(buffer + at, &wm, sizeof wm);
    oca_meta(&mm, &mf, picture, at + OC_META_BYTES_V2);
    CHECK((mm.known & ONEIOS_CAMERA_META_ZOOM) && !(mm.known & ONEIOS_CAMERA_META_PHYSICAL) && mm.physical == 0);
    wm.known &= ~(OC_META_ZOOM | OC_META_PHYSICAL); wm.bytes = OC_META_BYTES_V1; memcpy(buffer + at, &wm, sizeof wm);
    // a still with the block: both flags
    g = mf; g.format = oc_still_format(OC_FMT_NV12, 5) | OC_FRAME_META;
    CHECK(oca_frame_ok(&g, end) && oca_frame_is_still(&g) && oc_frame_still_tag(g.format) == 5);
    oca_meta(&mm, &g, picture, end);
    CHECK(mm.known != 0);
    // the opt-in: off at a session's start, on and off by ONEIOS_CAMERA_META; the header's size by it and the room
    struct oca_state ms;
    oca_defaults(&ms);
    CHECK(!ms.meta && oca_header_bytes(&ms, 1 << 20) == 120);
    c = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_META, .a = ONEIOS_CAMERA_META_VERSION };
    CHECK(oca_command(&ms, &c) == 0 && ms.meta && !ms.restart && !oca_is_control(ONEIOS_CAMERA_META));
    CHECK(oca_header_bytes(&ms, 1 << 20) == ONEIOS_CAMERA_HEADER_META_BYTES && oca_header_bytes(&ms, ONEIOS_CAMERA_HEADER_META_BYTES) == 192);
    CHECK(oca_header_bytes(&ms, 191) == 120);
    c.a = 7;                                     // a later version asked: this kernel's
    CHECK(oca_command(&ms, &c) == 0 && ms.meta);
    c.a = 0;
    CHECK(oca_command(&ms, &c) == 0 && !ms.meta && oca_header_bytes(&ms, 1 << 20) == 120);
    oca_command(&ms, &(struct oneios_camera_command){ .command = ONEIOS_CAMERA_META, .a = 1 });
    oca_defaults(&ms);
    CHECK(!ms.meta);
    // the two blocks' bits and sizes agree
    CHECK(OC_META_SENSITIVITY == ONEIOS_CAMERA_META_SENSITIVITY && OC_META_CCT == ONEIOS_CAMERA_META_CCT &&
          OC_META_GAINS == ONEIOS_CAMERA_META_GAINS && OC_META_AE_STATE == ONEIOS_CAMERA_META_AE_STATE &&
          OC_META_ZOOM == ONEIOS_CAMERA_META_ZOOM && OC_META_PHYSICAL == ONEIOS_CAMERA_META_PHYSICAL &&
          sizeof(struct oneios_camera_meta) == OC_META_BYTES_V1 && OC_FRAME_META != OC_FRAME_STILL && (OC_FRAME_META & OC_FMT_MASK) == 0 &&
          (OC_FRAME_META >> 16) == 0);
  }

  // Two cameras at once (ONEIOS_CAMERA_SECOND, 2026-12-12): the front camera beside a session of the wide one.
  {
    struct oca_state t;
    struct oc_request q;
    oca_defaults(&t);
    CHECK(t.second == 0 && !t.second_started && oca_second_due(&t) == OCA_SECOND_NONE);
    struct oneios_camera_command k = { .command = ONEIOS_CAMERA_SECOND, .a = ONEIOS_CAMERA_FRONT, .b = 1920, .c = 1440 };
    CHECK(oca_command(&t, &k) == 0 && t.second == ONEIOS_CAMERA_FRONT && t.second_w == 1920 && t.second_h == 1440 && t.second_fps == 30);
    CHECK(!oca_is_control(ONEIOS_CAMERA_SECOND));        // the session's command, never a client's without it
    // asked before the session's camera started: the START2 goes with the start
    CHECK(oca_second_due(&t) == OCA_SECOND_START);
    oca_second_request(&t, 0, &q);                       // an older host's room: within 1920x1080, the same shape
    CHECK(q.code == OC_CMD_START2 && q.role == OC_ROLE_FRONT && q.width == 1440 && q.height == 1080 && q.fps == 30 && q.room == OC_FRAME_BYTES_LEGACY);
    oca_second_request(&t, OC_FRAME_BYTES_MAX, &q);
    CHECK(q.width == 1920 && q.height == 1440 && q.still_width == 0 && q.still_height == 0);
    oca_second_done(&t, OCA_SECOND_START, 0);
    CHECK(t.second_started && oca_second_due(&t) == OCA_SECOND_NONE);
    // the same again: nothing; another size or rate: START2 again
    CHECK(oca_command(&t, &k) == 0 && oca_second_due(&t) == OCA_SECOND_NONE);
    k.d = 24;
    CHECK(oca_command(&t, &k) == 0 && t.second_fps == 24 && oca_second_due(&t) == OCA_SECOND_START);
    oca_second_done(&t, OCA_SECOND_START, 0);
    CHECK(oca_second_due(&t) == OCA_SECOND_NONE);
    // the session's camera restarts at another size: the second camera is not asked again (the host keeps it)
    t.started = true;
    struct oneios_camera_command f = { .command = ONEIOS_CAMERA_FORMAT, .a = 1920, .b = 1080, .c = 30 };
    CHECK(oca_command(&t, &f) == 0 && t.restart && oca_second_due(&t) == OCA_SECOND_NONE);
    // stopped: a STOP2, once
    k = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_SECOND };
    CHECK(oca_command(&t, &k) == 0 && t.second == 0 && oca_second_due(&t) == OCA_SECOND_STOP);
    oca_second_done(&t, OCA_SECOND_STOP, 0);
    CHECK(!t.second_started && oca_second_due(&t) == OCA_SECOND_NONE);
    CHECK(oca_command(&t, &k) == 0 && oca_second_due(&t) == OCA_SECOND_NONE);   // none runs: nothing to send
    // a host that refuses (an older one: ENOTSUP): not asked again
    k = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_SECOND, .a = ONEIOS_CAMERA_FRONT, .b = 1280, .c = 720, .d = 30 };
    CHECK(oca_command(&t, &k) == 0 && oca_second_due(&t) == OCA_SECOND_START);
    oca_second_done(&t, OCA_SECOND_START, 95);
    CHECK(t.second == 0 && !t.second_started && oca_second_due(&t) == OCA_SECOND_NONE);
    // only the front camera, only beside the wide one, only a picture the transport carries
    k.a = ONEIOS_CAMERA_ULTRAWIDE;
    CHECK(oca_command(&t, &k) == 22 && t.second == 0);
    k.a = ONEIOS_CAMERA_WIDE;
    CHECK(oca_command(&t, &k) == 22);
    k = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_SECOND, .a = ONEIOS_CAMERA_FRONT, .b = 1281, .c = 720 };
    CHECK(oca_command(&t, &k) == 22);
    k = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_SECOND, .a = ONEIOS_CAMERA_FRONT, .b = OC_MAX_WIDTH + 2, .c = 720 };
    CHECK(oca_command(&t, &k) == 22);
    k = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_SECOND, .a = ONEIOS_CAMERA_FRONT, .b = 1280, .c = 720, .d = 241 };
    CHECK(oca_command(&t, &k) == 22 && t.second == 0);
    struct oneios_camera_command front = { .command = ONEIOS_CAMERA_SENSOR, .a = ONEIOS_CAMERA_FRONT };
    k = (struct oneios_camera_command){ .command = ONEIOS_CAMERA_SECOND, .a = ONEIOS_CAMERA_FRONT, .b = 1280, .c = 720 };
    CHECK(oca_command(&t, &k) == 0);
    oca_second_done(&t, OCA_SECOND_START, 0);
    // the session moves to another camera than the wide one: the second camera goes (the host stops it at that START)
    CHECK(oca_command(&t, &front) == 0 && t.second == 0 && oca_second_due(&t) == OCA_SECOND_STOP);
    CHECK(oca_command(&t, &k) == 22);                    // and none beside the front camera
    // the reads: a frame is passed over only for a newer one of its own camera
    struct oc_frame wide = { .role = OC_ROLE_WIDE }, wide2 = { .role = OC_ROLE_WIDE }, selfie = { .role = OC_ROLE_FRONT };
    CHECK(oca_passes_over(&wide, &wide2) && !oca_passes_over(&wide, &selfie) && !oca_passes_over(&selfie, &wide));
    // the cap of the host: 1920x1440 at 30 at most, the same shape
    uint32_t w = 3840, h = 2160, fps = 60, room;
    room = oc_second_cap(&w, &h, &fps, OC_FRAME_BYTES_MAX);
    CHECK(room == OC_SECOND_WIDTH * OC_SECOND_HEIGHT * 3 / 2 && fps == 30 && w == 2216 && h == 1246 && (uint64_t)w * h * 3 / 2 <= room);
    w = 1080, h = 1440, fps = 0;
    room = oc_second_cap(&w, &h, &fps, OC_FRAME_BYTES_MAX);
    CHECK(w == 1080 && h == 1440 && fps == 30);
    w = 1920, h = 1440, fps = 24;
    CHECK(oc_second_cap(&w, &h, &fps, 0) == OC_FRAME_BYTES_LEGACY && w == 1440 && h == 1080 && fps == 24);
    CHECK(oc_second_beside(1920, 1080, 30) && oc_second_beside(2560, 1440, 30) && !oc_second_beside(3840, 2160, 30) && !oc_second_beside(1920, 1080, 60));
  }
  // The layout a NCFRAME1 reader expects (iOSPlus10 userland/camera/negronicam.h).
  CHECK(offsetof(struct oneios_camera_frame, width) == 12 && offsetof(struct oneios_camera_frame, stride) == 20 && offsetof(struct oneios_camera_frame, format) == 24 &&
        offsetof(struct oneios_camera_frame, sequence) == 40 && offsetof(struct oneios_camera_frame, time) == 48 && offsetof(struct oneios_camera_frame, sensor) == 92 &&
        offsetof(struct oneios_camera_frame, mode) == 100);
  printf("camera node: %d checks, %d failed\n", checks, failures);
  return failures ? 1 : 0;
}
