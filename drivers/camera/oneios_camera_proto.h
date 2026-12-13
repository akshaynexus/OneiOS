// SPDX-License-Identifier: MIT
// The OneiOS camera device: one virtio-mmio device ("oneios,camera" in /arm-io) that carries the
// phone's camera frames from the host helper (runtime/bridges/camera, bin/oneios-camera) to the
// guest driver (drivers/camera). Freestanding C, included unchanged by the kernel side, by xnuhost
// and by the helper.
//
// Queue 0 (control): one chain per command: a readable struct oc_request, then a writable
// struct oc_reply. The host answers at once from what it knows; a camera that fails to start is
// reported in a frame's status.
// Queue 1 (frames): the guest posts writable buffers of OC_FRAME_DATA + its frame room (see
// OC_CONFIG_FRAME_BYTES); the host fills one per frame: a struct oc_frame, then `bytes` of picture at
// offset OC_FRAME_DATA. A buffer with bytes == 0 and status != 0 says the camera stopped with that
// errno; one with bytes == 0 and status == 0 carries nothing (the guest posts it again).
// All values little-endian.
//
// Sizes (2026-12-10): the transport carries up to OC_MAX_WIDTH x OC_MAX_HEIGHT (4096x3072: 3840x2160 video and the
// 4:3 12 MP frames, 4080x3060 / 4032x3024 / 4000x3000). How large a frame really is depends on both ends, and an older
// end of either side keeps working at 1920x1080:
// - the host says in config offset OC_CONFIG_FRAME_BYTES the largest picture it will deliver (an older host: 0, read
//   as OC_FRAME_BYTES_LEGACY); the guest sizes its frame buffers from it;
// - the guest says in every START and INFO request (`room`) how many picture bytes its buffers hold (an older guest:
//   0, read as OC_FRAME_BYTES_LEGACY); the host never sends a larger picture and lists no larger camera size;
// - oc_fit() is the one rule for making a size fit a room: the same shape, scaled down, even.
#ifndef ONEIOS_CAMERA_PROTO_H
#define ONEIOS_CAMERA_PROTO_H

#include <stdint.h>

#define OC_VIRTIO_DEVICE_ID 0x4f43u      // not a registered VirtIO id; the guest matches the node, not the id
#define OC_PROTO_VERSION    1u
#define OC_QUEUE_CONTROL    0u
#define OC_QUEUE_FRAME      1u

// The largest picture the transport carries (NV12: 12 bits a pixel).
#define OC_MAX_WIDTH        4096u
#define OC_MAX_HEIGHT       3072u
#define OC_FRAME_DATA       64u          // the picture's offset in a frame buffer
#define OC_FRAME_BYTES_MAX  (OC_MAX_WIDTH * OC_MAX_HEIGHT * 3u / 2u)
#define OC_BUFFER_BYTES     (OC_FRAME_DATA + OC_FRAME_BYTES_MAX)
// What either end assumes of an older other end: frames of at most 1920x1080 (the limit until 2026-12-10).
#define OC_LEGACY_WIDTH     1920u
#define OC_LEGACY_HEIGHT    1080u
#define OC_FRAME_BYTES_LEGACY (OC_LEGACY_WIDTH * OC_LEGACY_HEIGHT * 3u / 2u)
#define OC_MAX_CAMERAS      8u

// The device's config space (registers 0x100 on): the protocol version, and the largest picture in bytes the host
// delivers (OC_FRAME_BYTES_LEGACY..OC_FRAME_BYTES_MAX; 0 from an older host = OC_FRAME_BYTES_LEGACY).
#define OC_CONFIG_VERSION     0u
#define OC_CONFIG_FRAME_BYTES 4u

// Which camera. The S24 Ultra's five: S5KHP2 wide, S5K3LU front, IMX564 ultra-wide, IMX754 3x, IMX854 5x.
enum { OC_ROLE_NONE = 0, OC_ROLE_WIDE = 1, OC_ROLE_FRONT = 2, OC_ROLE_ULTRAWIDE = 3, OC_ROLE_TELE3 = 4,
       OC_ROLE_TELE5 = 5, OC_ROLE_OTHER = 6 };
enum { OC_FMT_NV12 = 1 };                // Y plane, then interleaved CbCr at half size; rows `stride` apart
// oc_frame.format (2026-12-10, the photograph from a second stream): the low 8 bits the format (OC_FMT_NV12); bit
// OC_FRAME_STILL set on a picture of the still stream that OC_CMD_STILL asked for, its tag in the high 16 bits. A
// guest that never sends OC_CMD_STILL never gets such a frame.
#define OC_FMT_MASK        0xffu
#define OC_FRAME_STILL     0x100u
#define OC_STILL_TAG_MAX   0xffffu
// The frame's capture result (2026-12-11, docs/camera-pipeline.md gaps 8 and 9): bit OC_FRAME_META of oc_frame.format
// says a struct oc_frame_meta follows the picture at oc_frame_meta_offset(bytes) (OC_FRAME_DATA + bytes rounded up to
// 8), counted in the used length the host gives the buffer. The host writes it only where the guest's buffer has room
// (a guest posts its buffers OC_FRAME_META_ROOM bytes longer than its picture room; an older guest's buffer holds it
// only behind a picture smaller than the room). An older guest tests only the low 8 bits and OC_FRAME_STILL and never
// reads past the picture. A reader takes the block only when the flag is set, the used length covers it, its magic is
// OC_META_MAGIC and its `bytes` at least OC_META_BYTES_V1 (a later version only adds fields at the end: version 2's
// zoom_milli and physical, read only when `bytes` is at least OC_META_BYTES_V2 and the used length covers them).
#define OC_FRAME_META      0x200u
#define OC_FRAME_META_ROOM 128u
#define OC_META_MAGIC      0x314d434fu   // "OCM1"
#define OC_META_VERSION    2u
#define OC_META_BYTES_V1   72u
#define OC_META_BYTES_V2   80u   // 2026-12-12: zoom_milli, physical
// oc_frame_meta.known: the values the HAL's capture result gave for this frame (a value without its bit is 0).
#define OC_META_SENSITIVITY     0x001u   // SENSOR_SENSITIVITY
#define OC_META_BOOST           0x002u   // CONTROL_POST_RAW_SENSITIVITY_BOOST
#define OC_META_SENSITIVITY_MAX 0x004u   // SENSOR_INFO_SENSITIVITY_RANGE's upper end (the camera's, not the result's)
#define OC_META_EXPOSURE        0x008u   // SENSOR_EXPOSURE_TIME
#define OC_META_FRAME_DURATION  0x010u   // SENSOR_FRAME_DURATION
#define OC_META_APERTURE        0x020u   // LENS_APERTURE
#define OC_META_FOCAL           0x040u   // LENS_FOCAL_LENGTH
#define OC_META_AE_STATE        0x080u   // CONTROL_AE_STATE
#define OC_META_AF_STATE        0x100u   // CONTROL_AF_STATE
#define OC_META_AWB_STATE       0x200u   // CONTROL_AWB_STATE
#define OC_META_GAINS           0x400u   // COLOR_CORRECTION_GAINS
#define OC_META_CCT             0x800u   // a colour temperature (no standard tag: a HAL's vendor tag; none read yet)
#define OC_META_ZOOM            0x1000u  // the ratio the frame shows (v2): samsung.android.scaler.zoomRatio, else
                                         // CONTROL_ZOOM_RATIO x the active array's width / SCALER_CROP_REGION's
#define OC_META_PHYSICAL        0x2000u  // the physical camera it came from (v2): LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID
enum { OC_FACING_FRONT = 0, OC_FACING_BACK = 1, OC_FACING_EXTERNAL = 2 };

// TORCH and ZOOM are answered whether or not a stream runs. ZOOM: role OC_ROLE_NONE = the running (else the last)
// camera; the host keeps the last ratio per role, applies it to a running stream of that role at once (no restart)
// and to the next start of that role, clamped to the camera's own CONTROL_ZOOM_RATIO_RANGE.
// EXPOSURE (2026-12-10, Smart HDR's EV- frame): role as ZOOM's; width = the exposure bias in milli-EV as an int32
// (OC_EXPOSURE_BIAS_MIN..OC_EXPOSURE_BIAS_MAX, 0 = the AE's own), height = how many frames (1..OC_EXPOSURE_FRAMES_MAX).
// The running stream of that role takes the next `height` frames at the bias (the AE's exposure x 2^(bias/1000), the
// same ISO), then the AE's own again; each such frame says its bias in oc_frame.reserved (oc_exposure_pack). ENOTSUP
// from a host or camera that cannot; EAGAIN with no stream of that role.
// STILL (2026-12-10, a photograph beside the preview, as Android's own camera takes one): role as ZOOM's; width = the
// exposure bias in milli-EV as an int32 (as EXPOSURE's; 0 = the AE's own), height = a tag (1..OC_STILL_TAG_MAX). The
// running stream of that role, started with a still stream (START's still_width x still_height), takes one picture on
// it at the bias: one capture request for both streams, the stream itself goes on at its size and rate. The picture
// comes as a frame of its own with OC_FRAME_STILL and the tag in its format (oc_frame_still_tag), its exposure in
// reserved as any frame's, and is delivered before the stream's frames. ENOTSUP when the stream has no still stream
// (the host, the camera or START asked none); EAGAIN with no stream of that role yet.
// START2, STOP2 (2026-12-12, two cameras at once: a multi-camera session, docs/hardware.md "Two cameras at once"):
// START2 starts a second camera beside the stream START started, which goes on untouched: role (OC_ROLE_FRONT, beside
// a stream of OC_ROLE_WIDE: the pair the phone's HAL runs at once), width, height, fps and room as START's; no still
// stream. The host caps it (oc_second_cap: at most OC_SECOND_WIDTH x OC_SECOND_HEIGHT at OC_SECOND_FPS: two cameras
// cost power). Its frames come on queue 1 between the stream's, each with its camera in oc_frame.role and a sequence
// of its own. The answer says only whether it was asked: 0; ENOTSUP from a host or phone without it (an older host
// answers any unknown command so); EAGAIN with no stream running; EINVAL for another pair; EBUSY while the stream
// is larger than OC_SECOND_BESIDE_WIDTH x OC_SECOND_BESIDE_HEIGHT or faster than OC_SECOND_FPS. A second camera that
// fails to start or stops by itself is only said in the host's log: the guest sees no frame of its role (and falls
// back by its own time-out); the stream is never ended for it. START2 again: the second camera at the new size.
// STOP2 stops it (0 also when none runs). STOP stops the stream only; a START of another role than OC_ROLE_WIDE and
// a reset stop the second camera too. ZOOM and EXPOSURE of the second camera's role go to it; TORCH and STILL are the
// stream's.
enum { OC_CMD_INFO = 1, OC_CMD_START = 2, OC_CMD_STOP = 3, OC_CMD_TORCH = 4, OC_CMD_ZOOM = 5, OC_CMD_EXPOSURE = 6,
       OC_CMD_STILL = 7, OC_CMD_START2 = 8, OC_CMD_STOP2 = 9 };
#define OC_SECOND_WIDTH         1920u
#define OC_SECOND_HEIGHT        1440u
#define OC_SECOND_FPS           30u
#define OC_SECOND_BESIDE_WIDTH  2560u
#define OC_SECOND_BESIDE_HEIGHT 1440u
#define OC_EXPOSURE_BIAS_MIN   (-4000)
#define OC_EXPOSURE_BIAS_MAX   4000
#define OC_EXPOSURE_FRAMES_MAX 8u
struct oc_request {
  uint32_t code;                         // OC_CMD_*
  uint32_t role;                         // START / TORCH / ZOOM / EXPOSURE / STILL: OC_ROLE_*
  uint32_t width, height;                // START: picture asked for; TORCH: width = level in 0..1000 (0 = off);
                                         // ZOOM: width = ratio x1000 (100..100000; 1000 = 1x);
                                         // EXPOSURE: width = bias in milli-EV (int32), height = frames
                                         // STILL: width = bias in milli-EV (int32), height = the tag
  uint32_t fps;                          // START: 0 = 30
  uint32_t room;                         // START, INFO: picture bytes a guest frame buffer holds (0 = legacy)
  uint32_t still_width, still_height;    // START: the photograph's size, for a still stream beside the stream (0 = none;
                                         // the host picks the nearest it has within the room, or none); else 0
};

struct oc_camera {
  uint32_t role, facing;
  uint32_t orientation;                  // degrees the sensor is turned from the phone's upright position
  uint32_t max_width, max_height;        // the largest picture it gives within the transport's limit and the room
  uint32_t max_fps;                      // the highest rate it gives at any size (high-speed video included)
  uint32_t focal_um;                     // focal length in micrometres
  uint32_t equiv35_mm;                   // 35 mm equivalent focal length, 0 = not known
};

struct oc_reply {
  uint32_t status;                       // 0, or an errno
  uint32_t count;                        // INFO: cameras that follow
  struct oc_camera cameras[OC_MAX_CAMERAS];
};

#define OC_FRAME_MAGIC 0x3146434fu       // "OCF1"
struct oc_frame {
  uint32_t magic;
  uint32_t status;                       // 0, or the errno the camera stopped with (then bytes is 0)
  uint64_t sequence;                     // rises by one a frame the camera made (a gap = frames the guest missed); never 0
  uint64_t timestamp_ns;                 // the sensor's time for the frame (host CLOCK_BOOTTIME or MONOTONIC)
  uint32_t width, height, stride;        // stride: bytes from one row to the next, both planes
  uint32_t format;                       // OC_FMT_NV12, with OC_FRAME_STILL and a tag on a still (OC_CMD_STILL)
  uint32_t bytes;                        // stride * height * 3 / 2
  uint32_t role;
  uint32_t orientation;
  uint32_t fps;                          // what the camera was asked for
  uint32_t reserved[2];                  // the frame's exposure (2026-12-10; 0, 0 from an older host: not known):
                                         // [0] exposure time in microseconds, [1] oc_exposure_pack(iso, bias)
};
// The frame's capture result after its picture (OC_FRAME_META). The states are Android's values (CONTROL_AE_STATE:
// 0 inactive, 1 searching, 2 converged, 3 locked, 4 flash required, 5 precapture; CONTROL_AF_STATE: 0 inactive,
// 1 passive scan, 2 passive focused, 3 active scan, 4 focused locked, 5 not focused locked, 6 passive unfocused;
// CONTROL_AWB_STATE: 0 inactive, 1 searching, 2 converged, 3 locked).
struct oc_frame_meta {
  uint32_t magic;                        // OC_META_MAGIC
  uint16_t version;                      // OC_META_VERSION
  uint16_t bytes;                        // this block's size as the host wrote it (>= OC_META_BYTES_V1)
  uint32_t known;                        // OC_META_*
  uint32_t sensitivity;                  // ISO, the sensor's (analog and digital) gain
  uint32_t boost;                        // the ISP's gain after it, x100 (100 = none): the picture's ISO is
                                         // sensitivity x boost / 100
  uint32_t sensitivity_max;              // the camera's highest sensitivity
  uint64_t exposure_ns;
  uint64_t frame_ns;                     // the frame's duration (the longest exposure at its rate)
  uint32_t aperture_milli;               // f-number x 1000
  uint32_t focal_um;                     // focal length in micrometres
  uint32_t cct_k;                        // colour temperature, kelvin
  uint8_t ae_state, af_state, awb_state, reserved;
  uint32_t gains_milli[4];               // the white balance gains R, G even, G odd, B, x 1000
  uint32_t zoom_milli;                   // v2: the zoom ratio of the frame's field x 1000 (OC_META_ZOOM)
  uint32_t physical;                     // v2: the physical camera's id, a number (OC_META_PHYSICAL)
};

_Static_assert(sizeof(struct oc_request) == 32 && sizeof(struct oc_frame) == OC_FRAME_DATA &&
               sizeof(struct oc_reply) == 8 + 32 * OC_MAX_CAMERAS && sizeof(struct oc_frame_meta) == OC_META_BYTES_V2 &&
               OC_META_BYTES_V2 + 8 <= OC_FRAME_META_ROOM, "wire layout");

// Where a frame's struct oc_frame_meta begins in its buffer: after the picture of `bytes`, 8-aligned.
static inline uint32_t oc_frame_meta_offset(uint32_t bytes) { return OC_FRAME_DATA + ((bytes + 7u) & ~7u); }

// The picture bytes a room value stands for: 0 (an older end) is the legacy room; never above OC_FRAME_BYTES_MAX.
// oc_frame.reserved[1]: the frame's ISO (low 16 bits, 0 = not known) and the exposure bias it was asked at
// (OC_CMD_EXPOSURE; milli-EV as an int16 in the high 16 bits, 0 = the AE's own).
static inline uint32_t oc_exposure_pack(uint32_t iso, int32_t bias_milli) {
  if (iso > 0xffffu) iso = 0xffffu;
  if (bias_milli < OC_EXPOSURE_BIAS_MIN) bias_milli = OC_EXPOSURE_BIAS_MIN;
  if (bias_milli > OC_EXPOSURE_BIAS_MAX) bias_milli = OC_EXPOSURE_BIAS_MAX;
  return iso | ((uint32_t)(uint16_t)(int16_t)bias_milli << 16);
}
static inline uint32_t oc_exposure_iso(uint32_t packed) { return packed & 0xffffu; }
static inline int32_t oc_exposure_bias(uint32_t packed) { return (int16_t)(uint16_t)(packed >> 16); }
// A frame's format word: what a still (OC_CMD_STILL) of `tag` says, and the tag of a frame (0: a frame of the stream).
static inline uint32_t oc_still_format(uint32_t format, uint32_t tag) {
  return (format & OC_FMT_MASK) | OC_FRAME_STILL | (tag & OC_STILL_TAG_MAX) << 16;
}
static inline uint32_t oc_frame_still_tag(uint32_t format) {
  return (format & OC_FRAME_STILL) ? (format >> 16) & OC_STILL_TAG_MAX : 0;
}

static inline uint32_t oc_room(uint32_t room) {
  return room == 0 ? OC_FRAME_BYTES_LEGACY : room > OC_FRAME_BYTES_MAX ? OC_FRAME_BYTES_MAX : room;
}

// Makes *width x *height fit a box and an NV12 picture of at most `room` bytes: unchanged when it fits, else the same
// shape scaled down (to 1/1024 steps), each side even and at least 16. The box is OC_MAX_WIDTH x OC_MAX_HEIGHT, and
// 1920x1080 for a room of at most OC_FRAME_BYTES_LEGACY (an older host refuses a side beyond it). Integer only.
static inline void oc_fit(uint32_t *width, uint32_t *height, uint32_t room) {
  const uint64_t box_w = room <= OC_FRAME_BYTES_LEGACY ? OC_LEGACY_WIDTH : OC_MAX_WIDTH;
  const uint64_t box_h = room <= OC_FRAME_BYTES_LEGACY ? OC_LEGACY_HEIGHT : OC_MAX_HEIGHT;
  uint64_t w = *width, h = *height, scale = 1024, lo, hi;
  if (w < 16 || h < 16) return;          // nonsense: the caller's own check refuses it
  if (w <= box_w && h <= box_h && w * h * 3 / 2 <= room) return;
  if (w * scale > box_w * 1024) scale = box_w * 1024 / w;
  if (h * scale > box_h * 1024) scale = box_h * 1024 / h;
  // the largest scale s (0..scale) with (w*s/1024)*(h*s/1024)*3/2 <= room, by bisection
  for (lo = 0, hi = scale; lo < hi;) {
    uint64_t s = (lo + hi + 1) / 2, sw = (w * s / 1024) & ~1ull, sh = (h * s / 1024) & ~1ull;
    if (sw * sh * 3 / 2 <= room) lo = s; else hi = s - 1;
  }
  w = (w * lo / 1024) & ~1ull;
  h = (h * lo / 1024) & ~1ull;
  *width = (uint32_t)(w < 16 ? 16 : w);
  *height = (uint32_t)(h < 16 ? 16 : h);
}


// The second camera's cap (OC_CMD_START2): *fps at most OC_SECOND_FPS (0: that), the picture within the pixels of
// OC_SECOND_WIDTH x OC_SECOND_HEIGHT and the guest's room, the same shape scaled down (oc_fit). Returns the room the
// camera is started with: it never picks a larger picture.
static inline uint32_t oc_second_cap(uint32_t *width, uint32_t *height, uint32_t *fps, uint32_t room) {
  const uint32_t cap = OC_SECOND_WIDTH * OC_SECOND_HEIGHT * 3u / 2u;
  room = oc_room(room);
  if (room > cap) room = cap;
  if (*fps == 0 || *fps > OC_SECOND_FPS) *fps = OC_SECOND_FPS;
  oc_fit(width, height, room);
  return room;
}
// Whether a second camera may run beside a stream of `width` x `height` at `fps` (EBUSY otherwise).
static inline int oc_second_beside(uint32_t width, uint32_t height, uint32_t fps) {
  return (uint64_t)width * height <= (uint64_t)OC_SECOND_BESIDE_WIDTH * OC_SECOND_BESIDE_HEIGHT && fps <= OC_SECOND_FPS;
}

#endif
