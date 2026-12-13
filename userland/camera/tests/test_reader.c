// SPDX-License-Identifier: MIT
// Host test of the plug-in's reader against stand-ins for /dev/oneios-camera: a file that holds one
// frame as the node gives it (the header the kernel's own code makes, then the picture), and files
// that hold what must be refused.
#include "oneios_camera_reader.h"
#include "oneios_camera.h"             // the kernel's pure parts: the same header a real read gets
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

static int failures, checks;
#define CHECK(cond) do { checks++; if (!(cond)) { failures++; printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond); } } while (0)

static void put(const char *path, const void *a, size_t na, const void *b, size_t nb)
{
  int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
  if (fd < 0 || write(fd, a, na) != (ssize_t)na || (nb && write(fd, b, nb) != (ssize_t)nb)) abort();
  close(fd);
}

static uint64_t now_ns(void)
{
  struct timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

// The read on a thread of its own (the cover of a lens change), against a pipe: its read() waits for a frame as the
// kernel's does, and a frame is one write of under PIPE_BUF bytes.
static void wait_cases(const char *dir)
{
  enum { W = 16, H = 8 };
  static uint8_t msg[sizeof(struct oneios_camera_frame) + W * H * 3 / 2];
  struct oc_frame wire = { .magic = OC_FRAME_MAGIC, .sequence = 7, .timestamp_ns = 1, .width = W, .height = H, .stride = W,
                           .format = OC_FMT_NV12, .bytes = W * H * 3 / 2, .role = OC_ROLE_WIDE, .fps = 30 };
  struct oneios_camera_frame made, h;
  struct oneios_camera_reader_wait w;
  oneios_camera_reader r;
  const uint8_t *got = NULL;
  char path[300];
  bool fresh = false;
  uint64_t from;
  int e = 1, fd;

  memset(&w, 0, sizeof w);
  snprintf(path, sizeof path, "%s/pipe", dir);
  CHECK(mkfifo(path, 0600) == 0);
  CHECK(oneios_camera_reader_open(&r, path) == 0);     // O_RDWR: no writer needed to open, and no end of file
  fd = open(path, O_WRONLY);
  CHECK(fd >= 0);
  for (unsigned i = 0; i < W * H * 3 / 2; i++) msg[sizeof made + i] = (uint8_t)(i * 7 + 3);
#define SEND(seq) do { wire.sequence = (seq); oca_header(&made, &wire, OC_FACING_BACK, 1); memcpy(msg, &made, sizeof made); \
    CHECK(write(fd, msg, sizeof msg) == (ssize_t)sizeof msg); } while (0)

  // nothing asked: nothing to take, nothing to wait for
  CHECK(!oneios_camera_reader_wait_take(&w, 0, &h, &got, &e));
  oneios_camera_reader_wait_join(&w);
  oneios_camera_reader_wait_stop(&w);
  // asked with no frame there: a timed take gives up at its time and the read stays out
  CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && fresh && w.started && w.out);
  from = now_ns();
  CHECK(!oneios_camera_reader_wait_take(&w, 30000000ull, &h, &got, &e) && now_ns() - from >= 30000000ull && w.out);
  CHECK(!oneios_camera_reader_wait_take(&w, 0, &h, &got, &e));
  CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && !fresh);     // the same read, not a second
  // the frame comes: the take that waits has it well before its time
  SEND(8);
  from = now_ns();
  CHECK(oneios_camera_reader_wait_take(&w, 5000000000ull, &h, &got, &e) && e == 0 && h.sequence == 8 && h.width == W &&
        now_ns() - from < 2000000000ull && !w.out);
  CHECK(got != NULL && !memcmp(got, msg + sizeof made, W * H * 3 / 2));
  // a frame that is there before the ask: taken without a time
  SEND(9);
  CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && fresh);
  CHECK(oneios_camera_reader_wait_take(&w, ONEIOS_CAMERA_READER_WAIT_EVER, &h, &got, &e) && e == 0 && h.sequence == 9);
  // join: the read out is done after it, its frame kept for the next take; then the caller may use the reader itself
  CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && fresh);
  SEND(10);
  oneios_camera_reader_wait_join(&w);
  CHECK(w.out && oneios_camera_reader_wait_take(&w, 0, &h, &got, &e) && e == 0 && h.sequence == 10);
  SEND(11);
  CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && h.sequence == 11);
  // many in a row, each asked before its frame is sent
  for (unsigned i = 0; i < 200; i++) {
    CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && fresh);
    SEND(100 + i);
    CHECK(oneios_camera_reader_wait_take(&w, ONEIOS_CAMERA_READER_WAIT_EVER, &h, &got, &e) && e == 0 && h.sequence == 100 + i);
  }
  // a refused frame is the read's error, taken like a frame
  CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && fresh);
  CHECK(write(fd, "no frame", 8) == 8);
  CHECK(oneios_camera_reader_wait_take(&w, ONEIOS_CAMERA_READER_WAIT_EVER, &h, &got, &e) && e != 0);
  // stop with a read out: it ends with the read; the struct starts again after
  CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && fresh);
  SEND(12);
  oneios_camera_reader_wait_stop(&w);
  CHECK(!w.started && !w.out);
  CHECK(oneios_camera_reader_wait_ask(&w, &r, &fresh) && fresh && w.started);
  SEND(13);
  CHECK(oneios_camera_reader_wait_take(&w, ONEIOS_CAMERA_READER_WAIT_EVER, &h, &got, &e) && e == 0 && h.sequence == 13);
  oneios_camera_reader_wait_stop(&w);
#undef SEND
  close(fd);
  oneios_camera_reader_close(&r);
  unlink(path);
}

int main(void)
{
  enum { W = 64, H = 48, STRIDE = 80 };                       // a host picture with row padding
  const char *tmp = getenv("TMPDIR");
  char dir[256], path[300];
  static uint8_t picture[STRIDE * H * 3 / 2], y[H][72], cbcr[H / 2][96];
  if (!tmp || !tmp[0]) tmp = "/tmp";
  snprintf(dir, sizeof dir, "%s/oneios-reader-XXXXXX", tmp);
  if (!mkdtemp(dir)) return 2;
  snprintf(path, sizeof path, "%s/node", dir);
  for (unsigned i = 0; i < sizeof picture; i++) picture[i] = (uint8_t)(i % STRIDE < W ? i * 31 + i / STRIDE : 0xee);
  struct oc_frame wire = { .magic = OC_FRAME_MAGIC, .sequence = 41, .timestamp_ns = 5000000000ull, .width = W, .height = H, .stride = STRIDE,
                           .format = OC_FMT_NV12, .bytes = sizeof picture, .role = OC_ROLE_ULTRAWIDE, .orientation = 90, .fps = 30 };
  struct oneios_camera_frame made, h;
  oca_header(&made, &wire, OC_FACING_BACK, 777);
  put(path, &made, sizeof made, picture, sizeof picture);

  oneios_camera_reader r;
  const uint8_t *got = NULL;
  CHECK(oneios_camera_reader_open(&r, "/nonexistent/oneios-camera") == -ENOENT);
  CHECK(oneios_camera_reader_open(&r, path) == 0);
  CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && h.width == W && h.height == H && h.stride == STRIDE && h.sequence == 41 &&
        h.sensor == ONEIOS_CAMERA_ULTRAWIDE && h.orientation == 90 && h.facing == 1 && h.time == 777 && !memcmp(got, picture, sizeof picture));
  CHECK(r.frames == 1 && r.missed == 0);
  // Into planes with other strides: the picture's bytes, none of its padding, nothing outside the rows.
  memset(y, 0x11, sizeof y); memset(cbcr, 0x22, sizeof cbcr);
  CHECK(oneios_camera_copy_planes(&h, got, &y[0][0], 72, &cbcr[0][0], 96, W, H) == 0);
  int ok = 1;
  for (int row = 0; row < H; row++) if (memcmp(y[row], picture + row * STRIDE, W) || y[row][W] != 0x11) ok = 0;
  for (int row = 0; row < H / 2; row++) if (memcmp(cbcr[row], picture + (H + row) * STRIDE, W) || cbcr[row][W] != 0x22) ok = 0;
  CHECK(ok);
  CHECK(oneios_camera_copy_planes(&h, got, &y[0][0], 72, &cbcr[0][0], 96, W + 2, H) == -EINVAL);
  CHECK(oneios_camera_copy_planes(&h, got, &y[0][0], W - 1, &cbcr[0][0], 96, W, H) == -EINVAL);
  CHECK(oneios_camera_reader_next(&r, &h, &got) == -EAGAIN);  // the file's end stands for "no frame in time"
  CHECK(oneios_camera_reader_next_nowait(&r, &h, &got) == -EAGAIN);  // the same without waiting (the node waits anyway)
  oneios_camera_reader_close(&r);

  // The commands reach the node as the ABI's 24 bytes (including ONEIOS_CAMERA_TORCH with clamping to 1000).
  put(path, "", 0, NULL, 0);
  CHECK(oneios_camera_reader_open(&r, path) == 0 && oneios_camera_reader_select(&r, ONEIOS_CAMERA_FRONT, 1280, 720, 0) == 0 &&
        oneios_camera_reader_set_torch(&r, ONEIOS_CAMERA_WIDE, 1500) == 0 &&
        oneios_camera_reader_set_torch(&r, ONEIOS_CAMERA_WIDE, 0) == 0 &&
        oneios_camera_reader_set_zoom(&r, ONEIOS_CAMERA_WIDE, 3000) == 0 && oneios_camera_reader_set_zoom(&r, 0, 50) == 0 &&
        oneios_camera_reader_set_zoom(&r, ONEIOS_CAMERA_TELE5, 200000) == 0);
  oneios_camera_reader_close(&r);
  struct oneios_camera_command sent[8];
  int fd = open(path, O_RDONLY);
  CHECK(read(fd, sent, sizeof sent) == (ssize_t)sizeof sent);
  close(fd);
  CHECK(sent[0].command == ONEIOS_CAMERA_SENSOR && sent[0].a == ONEIOS_CAMERA_FRONT && sent[1].command == ONEIOS_CAMERA_FORMAT && sent[1].a == 1280 && sent[1].b == 720);
  // the capture result asked once after the first FORMAT (2026-12-11)
  CHECK(sent[2].command == ONEIOS_CAMERA_META && sent[2].a == ONEIOS_CAMERA_META_VERSION);
  CHECK(sent[3].command == ONEIOS_CAMERA_TORCH && sent[3].a == ONEIOS_CAMERA_WIDE && sent[3].b == 1000);
  CHECK(sent[4].command == ONEIOS_CAMERA_TORCH && sent[4].a == ONEIOS_CAMERA_WIDE && sent[4].b == 0);
  // ONEIOS_CAMERA_ZOOM: the ratio x1000, clamped to the kernel's 100..100000.
  CHECK(sent[5].command == ONEIOS_CAMERA_ZOOM && sent[5].a == ONEIOS_CAMERA_WIDE && sent[5].b == 3000 && sent[5].bytes == 0);
  CHECK(sent[6].command == ONEIOS_CAMERA_ZOOM && sent[6].a == 0 && sent[6].b == ONEIOS_CAMERA_ZOOM_MIN);
  CHECK(sent[7].command == ONEIOS_CAMERA_ZOOM && sent[7].a == ONEIOS_CAMERA_TELE5 && sent[7].b == ONEIOS_CAMERA_ZOOM_MAX);
  // And the kernel's command code takes them (including torch validation & role selection).
  struct oca_state state;
  struct oc_request req;
  oca_defaults(&state);
  CHECK(oca_command(&state, &sent[0]) == 0 && oca_command(&state, &sent[1]) == 0 && state.sensor == ONEIOS_CAMERA_FRONT && state.fps == 30);
  CHECK(oca_command(&state, &sent[2]) == 0 && state.meta && oca_header_bytes(&state, 1 << 20) == ONEIOS_CAMERA_HEADER_META_BYTES);
  CHECK(oca_command(&state, &sent[3]) == 0 && oca_command(&state, &sent[4]) == 0);
  oca_torch_request(&state, &sent[3], &req);
  CHECK(req.code == OC_CMD_TORCH && req.role == OC_ROLE_WIDE && req.width == 1000);
  struct oneios_camera_command default_torch = { .command = ONEIOS_CAMERA_TORCH, .a = 0, .b = 400 };
  oca_torch_request(&state, &default_torch, &req);
  CHECK(req.code == OC_CMD_TORCH && req.role == OC_ROLE_NONE && req.width == 400);  // front sensor active -> host default rear
  oca_torch_request(NULL, &default_torch, &req);
  CHECK(req.code == OC_CMD_TORCH && req.role == OC_ROLE_NONE && req.width == 400);
  // The zoom commands pass the kernel's check; role 0 becomes the session's camera (front here).
  CHECK(oca_command(&state, &sent[5]) == 0 && oca_command(&state, &sent[6]) == 0 && oca_command(&state, &sent[7]) == 0);
  oca_control_request(&state, &sent[5], &req);
  CHECK(req.code == OC_CMD_ZOOM && req.role == OC_ROLE_WIDE && req.width == 3000);
  oca_control_request(&state, &sent[6], &req);
  CHECK(req.code == OC_CMD_ZOOM && req.role == OC_ROLE_FRONT && req.width == 100);
  // A transient client: only the two control commands; without a user client (this build) iokit_only is -EBUSY and the
  // node is the only way (none on a host).
  CHECK(oneios_camera_control_transient(ONEIOS_CAMERA_SENSOR, 0, 1, 0) == -EINVAL);
  CHECK(oneios_camera_control_transient(ONEIOS_CAMERA_ZOOM, 0, 3000, 1) == -EBUSY);
  CHECK(oneios_camera_control_transient(ONEIOS_CAMERA_ZOOM, 0, 3000, 0) == -ENOENT);
  CHECK(oneios_camera_exposure_transient(0, -2000, 1, 1) == -EBUSY && oneios_camera_exposure_transient(0, -2000, 1, 0) == -ENOENT);
  CHECK(oneios_camera_exposure_transient(0, ONEIOS_CAMERA_EXPOSURE_MIN - 1, 1, 0) == -EINVAL);
  CHECK(oneios_camera_exposure_transient(0, -2000, 0, 0) == -EINVAL && oneios_camera_exposure_transient(0, -2000, 9, 0) == -EINVAL);

  // What is not a frame is refused: a short read, another magic, a raw-sensor frame, sizes that do not fit.
  struct oneios_camera_frame bad = made;
  CHECK(oneios_camera_header_check(&made, sizeof made + sizeof picture) == 0);
  CHECK(oneios_camera_header_check(&made, sizeof made + sizeof picture - (STRIDE - W)) == 0);    // without the last row's padding
  CHECK(oneios_camera_header_check(&made, sizeof made + sizeof picture - (STRIDE - W) - 1) == -EPROTO);
  CHECK(oneios_camera_header_check(&made, 100) == -EPROTO);
  bad.magic[0] = 'X'; CHECK(oneios_camera_header_check(&bad, sizeof made + sizeof picture) == -EPROTO);
  bad = made; bad.format = ONEIOS_CAMERA_RAW10; CHECK(oneios_camera_header_check(&bad, sizeof made + sizeof picture) == -EPROTO);
  bad = made; bad.width = 4000; bad.stride = 4000; CHECK(oneios_camera_header_check(&bad, sizeof made + sizeof picture) == -EPROTO);
  // 3840x2160 and the 4:3 12 MP frame are pictures; a side beyond the transport's is not
  bad = made; bad.width = bad.stride = 3840; bad.height = 2160; CHECK(oneios_camera_header_check(&bad, sizeof made + 3840u * 2160 * 3 / 2) == 0);
  bad = made; bad.width = bad.stride = 4032; bad.height = 3024; CHECK(oneios_camera_header_check(&bad, sizeof made + 4032u * 3024 * 3 / 2) == 0);
  bad = made; bad.width = bad.stride = OC_MAX_WIDTH + 2; bad.height = 16; CHECK(oneios_camera_header_check(&bad, sizeof made + (OC_MAX_WIDTH + 2u) * 24) == -EPROTO);
  bad = made; bad.height = 0xfffffffe; CHECK(oneios_camera_header_check(&bad, sizeof made + sizeof picture) == -EPROTO);
  bad = made; bad.stride = W - 2; CHECK(oneios_camera_header_check(&bad, sizeof made + sizeof picture) == -EPROTO);
  bad = made; bad.header_bytes = 64; CHECK(oneios_camera_header_check(&bad, sizeof made + sizeof picture) == -EPROTO);
  put(path, &bad, sizeof bad, picture, 100);
  CHECK(oneios_camera_reader_open(&r, path) == 0 && oneios_camera_reader_next(&r, &h, &got) == -EPROTO);
  oneios_camera_reader_close(&r);
  // A gap in the sequence is counted.
  CHECK(oneios_camera_reader_open(&r, path) == 0);
  r.frames = 1; r.last_sequence = 30;
  put(path, &made, sizeof made, picture, sizeof picture);
  CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && r.missed == 10);
  oneios_camera_reader_close(&r);

  // 2026-12-10: a still stream beside the stream (FORMAT's d) and a still asked (ONEIOS_CAMERA_STILL), as the kernel
  // takes them; a still's frame is not counted with the stream's.
  put(path, "", 0, NULL, 0);
  CHECK(oneios_camera_reader_open(&r, path) == 0 &&
        oneios_camera_reader_select_still(&r, ONEIOS_CAMERA_WIDE, 1920, 1440, 30, 4080, 3060) == 0 &&
        oneios_camera_reader_still(&r, 0, -2000, 7) == 0);
  CHECK(oneios_camera_reader_still(&r, 0, -2000, 0) == -EINVAL && oneios_camera_reader_still(&r, 0, 0, 0x10000) == -EINVAL);
  CHECK(oneios_camera_reader_still(&r, 0, ONEIOS_CAMERA_EXPOSURE_MIN - 1, 1) == -EINVAL);
  CHECK(oneios_camera_reader_select_still(&r, ONEIOS_CAMERA_WIDE, 1920, 1440, 30, 4081, 3060) == -EINVAL);
  oneios_camera_reader_close(&r);
  struct oneios_camera_command still_sent[4];
  fd = open(path, O_RDONLY);
  CHECK(read(fd, still_sent, sizeof still_sent) == (ssize_t)sizeof still_sent);
  close(fd);
  CHECK(still_sent[1].command == ONEIOS_CAMERA_FORMAT && still_sent[1].a == 1920 && still_sent[1].d == (4080u << 16 | 3060u));
  CHECK(still_sent[2].command == ONEIOS_CAMERA_META && still_sent[3].command == ONEIOS_CAMERA_STILL && still_sent[3].a == 0 &&
        (int32_t)still_sent[3].b == -2000 && still_sent[3].c == 7);
  oca_defaults(&state);
  CHECK(oca_command(&state, &still_sent[0]) == 0 && oca_command(&state, &still_sent[1]) == 0 && state.still_w == 4080 &&
        state.still_h == 3060 && oca_command(&state, &still_sent[2]) == 0 && oca_command(&state, &still_sent[3]) == 0);
  struct oc_frame still_wire = wire;
  struct oneios_camera_frame still_made;
  still_wire.format = oc_still_format(OC_FMT_NV12, 7);
  still_wire.sequence = 1;
  oca_header(&still_made, &still_wire, OC_FACING_BACK, 778);
  put(path, &still_made, sizeof still_made, picture, sizeof picture);
  CHECK(oneios_camera_reader_open(&r, path) == 0);
  r.frames = 1; r.last_sequence = 30;
  CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && h.still == (ONEIOS_CAMERA_STILL_FRAME | 7u) && r.missed == 0 &&
        r.stills == 1 && r.frames == 1 && r.last_sequence == 30);
  oneios_camera_reader_close(&r);

  // 2026-12-11 (zm71-zm73: every still lost): the copy asks the preview's room, and a still asked makes it ask the
  // whole scratch until the still is read, or until ONEIOS_CAMERA_READER_STILL_FRAMES stream frames went by.
  put(path, "", 0, NULL, 0);
  CHECK(oneios_camera_reader_open(&r, path) == 0);
  CHECK(oneios_camera_reader_copy_asked(&r) == r.scratch_bytes);      // no room yet: the whole scratch
  r.room = 4052 * 1024;
  CHECK(oneios_camera_reader_copy_asked(&r) == 4052 * 1024 && r.still_pending == 0);
  CHECK(oneios_camera_reader_still(&r, 0, 0, 0) == -EINVAL && r.still_pending == 0);   // refused: nothing pending
  CHECK(oneios_camera_reader_still(&r, 0, 0, 1) == 0 && r.still_pending == 1);
  CHECK(oneios_camera_reader_copy_asked(&r) == r.scratch_bytes);
  put(path, &made, sizeof made, picture, sizeof picture);                // a stream frame: still pending
  lseek(r.fd, 0, SEEK_SET);
  CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && h.still == 0 && r.still_pending == 1 && r.still_waited == 1);
  put(path, &still_made, sizeof still_made, picture, sizeof picture);    // the still: the room again
  lseek(r.fd, 0, SEEK_SET);
  CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && h.still != 0 && r.still_pending == 0 &&
        oneios_camera_reader_copy_asked(&r) == 4052 * 1024);
  CHECK(oneios_camera_reader_still(&r, 0, 0, 2) == 0 && r.still_pending == 1);
  r.still_waited = ONEIOS_CAMERA_READER_STILL_FRAMES;                    // the still never comes: the wait ends
  put(path, &made, sizeof made, picture, sizeof picture);
  lseek(r.fd, 0, SEEK_SET);
  CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && r.still_pending == 0 &&
        oneios_camera_reader_copy_asked(&r) == 4052 * 1024 && r.stills_cut == 0);
  oneios_camera_reader_close(&r);

  // 2026-12-11: the frame's capture result (ONEIOS_CAMERA_META): a header of 192 bytes, the kernel's block after the
  // 120, the picture at header_bytes. Made by the kernel's own code from a wire buffer with the host's block.
  {
    static uint8_t wbuf[OC_FRAME_DATA + sizeof picture + OC_FRAME_META_ROOM];
    struct oc_frame mw = wire;
    struct oc_frame_meta block = { .magic = OC_META_MAGIC, .version = OC_META_VERSION, .bytes = OC_META_BYTES_V1,
                                   .known = OC_META_SENSITIVITY | OC_META_BOOST | OC_META_EXPOSURE | OC_META_AE_STATE,
                                   .sensitivity = 100, .boost = 125, .exposure_ns = 16666667, .ae_state = 2 };
    struct oneios_camera_frame mh;
    struct oneios_camera_meta mm;
    uint32_t at = oc_frame_meta_offset(sizeof picture);
    mw.format |= OC_FRAME_META;
    memcpy(wbuf + OC_FRAME_DATA, picture, sizeof picture);
    memcpy(wbuf + at, &block, sizeof block);
    oca_header(&mh, &mw, OC_FACING_BACK, 900);
    mh.header_bytes = ONEIOS_CAMERA_HEADER_META_BYTES;
    oca_meta(&mm, &mw, wbuf + OC_FRAME_DATA, at + OC_META_BYTES_V1);
    CHECK(mm.known == block.known && mm.sensitivity == 100);
    uint8_t node[ONEIOS_CAMERA_HEADER_META_BYTES];
    memcpy(node, &mh, sizeof mh);
    memcpy(node + sizeof mh, &mm, sizeof mm);
    CHECK(oneios_camera_header_check(&mh, sizeof node + sizeof picture) == 0);
    CHECK(oneios_camera_header_check(&mh, sizeof node + sizeof picture - (STRIDE - W) - 1) == -EPROTO);
    CHECK(oneios_camera_header_check(&mh, sizeof mh) == -EPROTO);     // the 120 alone: not the 192 it says
    put(path, node, sizeof node, picture, sizeof picture);
    CHECK(oneios_camera_reader_open(&r, path) == 0);
    CHECK(oneios_camera_reader_meta(&r)->known == 0);
    CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && h.header_bytes == 192 && h.sequence == 41 && !memcmp(got, picture, sizeof picture));
    const struct oneios_camera_meta *rm = oneios_camera_reader_meta(&r);
    CHECK(rm->known == block.known && rm->sensitivity == 100 && rm->boost == 125 && rm->exposure_ns == 16666667 &&
          rm->ae_state == ONEIOS_CAMERA_AE_CONVERGED);
    // the next frame of 120 bytes (an older kernel): nothing known; a 192 header without the block's magic: nothing
    put(path, &made, sizeof made, picture, sizeof picture);
    lseek(r.fd, 0, SEEK_SET);
    CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && h.header_bytes == 120 && !memcmp(got, picture, sizeof picture) &&
          oneios_camera_reader_meta(&r)->known == 0);
    mm.magic = 0;
    memcpy(node + sizeof mh, &mm, sizeof mm);
    put(path, node, sizeof node, picture, sizeof picture);
    lseek(r.fd, 0, SEEK_SET);
    CHECK(oneios_camera_reader_next(&r, &h, &got) == 0 && oneios_camera_reader_meta(&r)->known == 0);
    oneios_camera_reader_close(&r);
    // asked once a reader: a second select does not send it again; a kernel that refused it is not asked again
    put(path, "", 0, NULL, 0);
    CHECK(oneios_camera_reader_open(&r, path) == 0 && oneios_camera_reader_select(&r, ONEIOS_CAMERA_WIDE, 640, 480, 30) == 0 &&
          r.meta_state == 1 && oneios_camera_reader_select(&r, ONEIOS_CAMERA_WIDE, 1280, 720, 30) == 0);
    r.meta_state = -1;
    CHECK(oneios_camera_reader_select(&r, ONEIOS_CAMERA_WIDE, 640, 480, 30) == 0);
    oneios_camera_reader_close(&r);
    struct oneios_camera_command twice[8];
    fd = open(path, O_RDONLY);
    CHECK(read(fd, twice, sizeof twice) == 7 * (ssize_t)sizeof twice[0]);
    close(fd);
    CHECK(twice[2].command == ONEIOS_CAMERA_META && twice[3].command == ONEIOS_CAMERA_SENSOR && twice[5].command == ONEIOS_CAMERA_SENSOR &&
          twice[6].command == ONEIOS_CAMERA_FORMAT);
  }

  unlink(path);
  wait_cases(dir);
  rmdir(dir);
  printf("camera reader: %d checks, %d failed\n", checks, failures);
  return failures ? 1 : 0;
}
