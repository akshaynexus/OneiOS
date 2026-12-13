/*
 * SPDX-License-Identifier: MIT
 *
 * /dev/oneios-camera: the phone's cameras for iOS. What the capture plug-in (userland/camera) reads.
 *
 * The layout is the one of iOSPlus10's /dev/negronicam (userland/camera/negronicam.h there), which is
 * the one of HakiOS's /dev/hakios-camera (HakiOS userland/src/hakios.camera.h, MIT License, Copyright
 * (c) 2025-2026 the HakiOS authors): a 120-byte frame header with the magic "NCFRAME1", then the
 * frame, and a 24-byte command. So a reader written for those devices fits. What differs: the frames
 * are finished pictures (format 2, NV12: One UI's camera HAL has done the ISP's work), the fields of a
 * raw sensor are 0, and the commands select one of five cameras and a picture size.
 *
 *   open()   one client at a time (EBUSY). No camera is opened.
 *   read()   the first read starts the selected camera; each read waits (6 s for the first frame, 1 s
 *            after) for the newest frame not read yet and gives the header, then as many of the
 *            picture's bytes as fit. EAGAIN on a time-out, ENODEV when the host has no such camera,
 *            EIO or the host's errno when the camera stopped.
 *   write()  one struct oneios_camera_command. SENSOR, FORMAT: the camera restarts with the next read.
 *            (FORMAT's d, the photograph's size, too: the stream then has a still stream beside it.)
 *            KEEP, FOCUS, MODE: accepted and ignored (the HAL exposes and focuses).
 *            TORCH, ZOOM, EXPOSURE, STILL: go to the host at once, with or without a stream (no restart).
 *            META: the headers carry the frame's capture result after them (struct oneios_camera_meta).
 *            SECOND: a second camera beside the selected one (two cameras at once); its frames come through the same reads.
 *   close()  stops the camera.
 */
#ifndef ONEIOS_CAMERA_ABI_H
#define ONEIOS_CAMERA_ABI_H

#include <stdint.h>

#define ONEIOS_CAMERA_DEVICE    "/dev/oneios-camera"
#define ONEIOS_CAMERA_MAGIC     "NCFRAME1"

enum { ONEIOS_CAMERA_RAW10 = 1, ONEIOS_CAMERA_NV12 = 2 };

struct oneios_camera_frame {
	char            magic[8];       /* ONEIOS_CAMERA_MAGIC */
	uint32_t        header_bytes;   /* the picture's offset: 120, or ONEIOS_CAMERA_HEADER_META_BYTES after ONEIOS_CAMERA_META */
	uint32_t        width, height;  /* pixels */
	uint32_t        stride;         /* bytes from one row to the next, in both planes */
	uint32_t        format;         /* ONEIOS_CAMERA_NV12: Y rows, then interleaved CbCr rows of half height; full range, BT.601 */
	uint32_t        orientation;    /* (bayer) degrees the sensor is turned clockwise from the phone's upright position */
	uint32_t        facing;         /* (black) 0 front, 1 back */
	uint64_t        sequence;       /* rises by one a frame the camera made: a gap is frames nobody read */
	uint64_t        time;           /* when the frame reached the kernel, in mach_absolute_time()'s units */
	uint32_t        exposure_lines; /* 0 (mode holds the exposure time) */
	uint32_t        line_ns;        /* 0 */
	uint32_t        gain;           /* the frame's ISO x 256 / 100 (256 = ISO 100); 256 when not known */
	uint32_t        gain_unity;     /* 256 */
	uint32_t        gain_max;       /* 256: no gain to set */
	uint32_t        fps;            /* (frame_lines) the rate the camera was asked for */
	uint32_t        host_time_lo;   /* (frame_lines_min) the sensor's own time for the frame, nanoseconds: low ... */
	uint32_t        host_time_hi;   /* (frame_lines_max) ... and high half. For the interval between frames */
	uint32_t        margin;         /* the exposure bias the frame was taken at (ONEIOS_CAMERA_EXPOSURE), milli-EV as an int32; 0 = the AE's own */
	uint32_t        sensor;         /* which camera: ONEIOS_CAMERA_WIDE ... */
	uint32_t        focus;          /* ONEIOS_CAMERA_NO_FOCUS: the HAL focuses */
	uint32_t        mode;           /* the frame's exposure time in microseconds; 0 = not known (an older host) */
	uint32_t        still;          /* (focus_min) 0: a frame of the stream; a photograph ONEIOS_CAMERA_STILL asked for: ONEIOS_CAMERA_STILL_FRAME | its tag */
	uint32_t        focus_max;      /* 0 */
	uint32_t        sensor_w, sensor_h;     /* 0: the whole sensor */
};
_Static_assert(sizeof(struct oneios_camera_frame) == 120, "the frame header is 120 bytes (NCFRAME1)");

#define ONEIOS_CAMERA_NO_FOCUS 0xffffffffu

/* The values of drivers/camera/oneios_camera_proto.h's OC_ROLE_*. 1 is the rear main camera, as in NCFRAME1. */
enum {
	ONEIOS_CAMERA_WIDE = 1,         /* S5KHP2, rear main */
	ONEIOS_CAMERA_FRONT = 2,        /* S5K3LU */
	ONEIOS_CAMERA_ULTRAWIDE = 3,    /* IMX564 */
	ONEIOS_CAMERA_TELE3 = 4,        /* IMX754, 3x */
	ONEIOS_CAMERA_TELE5 = 5,        /* IMX854, 5x */
};

enum {
	ONEIOS_CAMERA_EXPOSURE = 1,     /* a: camera role (0 = selected), b: exposure bias in milli-EV as an int32 (ONEIOS_CAMERA_EXPOSURE_MIN..MAX), c: frames (1..8, 0 = 1) */
	ONEIOS_CAMERA_KEEP = 2,         /* ignored */
	ONEIOS_CAMERA_SENSOR = 3,       /* a: which camera (ONEIOS_CAMERA_WIDE ...); ENODEV for another value */
	ONEIOS_CAMERA_FOCUS = 4,        /* ignored */
	ONEIOS_CAMERA_MODE = 5,         /* ignored */
	ONEIOS_CAMERA_FORMAT = 6,       /* a: width, b: height, c: frames a second (0: 30); at most OC_MAX_WIDTH x OC_MAX_HEIGHT (4096 x 3072);
	                                   d: the photograph's size, width << 16 | height (0: none), for a still stream beside the stream */
	ONEIOS_CAMERA_TORCH = 7,        /* a: camera role (0 = selected), b: torch level 0..1000 (0 = off) */
	ONEIOS_CAMERA_ZOOM = 8,         /* a: camera role (0 = selected), b: zoom ratio x1000, ONEIOS_CAMERA_ZOOM_MIN..MAX */
	ONEIOS_CAMERA_STILL = 9,        /* a: camera role (0 = selected), b: exposure bias in milli-EV as an int32, c: tag (1..0xffff) */
	ONEIOS_CAMERA_META = 10,        /* a: the capture result block's version wanted (ONEIOS_CAMERA_META_VERSION; 0 = none) */
	ONEIOS_CAMERA_SECOND = 11,      /* a: the second camera (ONEIOS_CAMERA_FRONT; 0: stop it), b: width, c: height, d: frames a second (0: 30) */
};

/*
 * ONEIOS_CAMERA_META (2026-12-11, docs/camera-pipeline.md gaps 8 and 9): a reader that knows struct oneios_camera_meta
 * asks for it once a session (the session's first open forgets it). From then on every frame's header is
 * ONEIOS_CAMERA_HEADER_META_BYTES long: the 120 bytes of struct oneios_camera_frame with header_bytes =
 * ONEIOS_CAMERA_HEADER_META_BYTES, then struct oneios_camera_meta, then the picture (a read with room for less gets
 * the plain 120-byte header). The user client's READ_MAPPED gives both in its structure output when it has room for
 * them. An older kernel refuses the command (EINVAL): its headers stay 120 bytes. A reader that never asks gets 120-byte
 * headers as before.
 */
#define ONEIOS_CAMERA_META_VERSION      1u
#define ONEIOS_CAMERA_META_MAGIC        0x314d434eu     /* "NCM1" */
#define ONEIOS_CAMERA_HEADER_META_BYTES 192u            /* 120 + sizeof(struct oneios_camera_meta) */

/* oneios_camera_meta.known: what the host's camera gave for this frame (the same bits as the wire's OC_META_*). */
#define ONEIOS_CAMERA_META_SENSITIVITY     0x001u
#define ONEIOS_CAMERA_META_BOOST           0x002u
#define ONEIOS_CAMERA_META_SENSITIVITY_MAX 0x004u
#define ONEIOS_CAMERA_META_EXPOSURE        0x008u
#define ONEIOS_CAMERA_META_FRAME_DURATION  0x010u
#define ONEIOS_CAMERA_META_APERTURE        0x020u
#define ONEIOS_CAMERA_META_FOCAL           0x040u
#define ONEIOS_CAMERA_META_AE_STATE        0x080u
#define ONEIOS_CAMERA_META_AF_STATE        0x100u
#define ONEIOS_CAMERA_META_AWB_STATE       0x200u
#define ONEIOS_CAMERA_META_GAINS           0x400u
#define ONEIOS_CAMERA_META_CCT             0x800u
#define ONEIOS_CAMERA_META_ZOOM            0x1000u  /* 2026-12-12: zoom_milli, the ratio the frame shows */
#define ONEIOS_CAMERA_META_PHYSICAL        0x2000u  /* 2026-12-12: physical, the lens it came from */
#define ONEIOS_CAMERA_META_ALL             0x3fffu

/* The camera's states, Android's values (CONTROL_AE_STATE, CONTROL_AF_STATE, CONTROL_AWB_STATE). */
enum {
	ONEIOS_CAMERA_AE_INACTIVE = 0, ONEIOS_CAMERA_AE_SEARCHING = 1, ONEIOS_CAMERA_AE_CONVERGED = 2,
	ONEIOS_CAMERA_AE_LOCKED = 3, ONEIOS_CAMERA_AE_FLASH_REQUIRED = 4, ONEIOS_CAMERA_AE_PRECAPTURE = 5,
};
enum {
	ONEIOS_CAMERA_AF_INACTIVE = 0, ONEIOS_CAMERA_AF_PASSIVE_SCAN = 1, ONEIOS_CAMERA_AF_PASSIVE_FOCUSED = 2,
	ONEIOS_CAMERA_AF_ACTIVE_SCAN = 3, ONEIOS_CAMERA_AF_FOCUSED_LOCKED = 4, ONEIOS_CAMERA_AF_NOT_FOCUSED_LOCKED = 5,
	ONEIOS_CAMERA_AF_PASSIVE_UNFOCUSED = 6,
};
enum {
	ONEIOS_CAMERA_AWB_INACTIVE = 0, ONEIOS_CAMERA_AWB_SEARCHING = 1, ONEIOS_CAMERA_AWB_CONVERGED = 2,
	ONEIOS_CAMERA_AWB_LOCKED = 3,
};

/* The frame's capture result, after the header (ONEIOS_CAMERA_META). A value without its bit in `known` is 0. */
struct oneios_camera_meta {
	uint32_t        magic;          /* ONEIOS_CAMERA_META_MAGIC */
	uint32_t        known;          /* ONEIOS_CAMERA_META_*; 0: the host gave none (an older host) */
	uint32_t        sensitivity;    /* ISO, the sensor's gain */
	uint32_t        boost;          /* the ISP's gain after it, x100 (100 = none): the picture's ISO = sensitivity x boost / 100 */
	uint32_t        sensitivity_max;        /* the camera's highest sensitivity */
	uint32_t        aperture_milli; /* f-number x 1000 */
	uint64_t        exposure_ns;
	uint64_t        frame_ns;       /* the frame's duration: the longest exposure at its rate */
	uint32_t        focal_um;       /* focal length in micrometres */
	uint32_t        cct_k;          /* colour temperature in kelvin */
	uint8_t         ae_state, af_state, awb_state;
	uint8_t         physical;       /* ONEIOS_CAMERA_META_PHYSICAL: the logical camera's physical camera of this frame,
	                                   Android's id as a number, 0-254 (S25 Ultra in zm127: 2 ultra-wide, 5 wide, 6 3x,
	                                   7 5x); was reserved */
	uint32_t        gains_milli[4]; /* white balance gains R, G even, G odd, B, x 1000 */
	uint32_t        zoom_milli;     /* ONEIOS_CAMERA_META_ZOOM: the zoom ratio the frame shows x 1000, from the HAL's own
	                                   capture result (a ramp's step as applied, not as asked); was reserved2 */
};
_Static_assert(sizeof(struct oneios_camera_meta) == 72 &&
    120 + sizeof(struct oneios_camera_meta) == ONEIOS_CAMERA_HEADER_META_BYTES, "the capture result block is 72 bytes");

/*
 * ONEIOS_CAMERA_ZOOM's ratio, x1000: 1000 is 1x, 600 the ultra-wide end (0.6x), 3000 and 5000 the teles of a logical
 * rear camera (the phone's HAL picks the lens itself). Outside these: EINVAL. The host clamps it to the camera's own
 * CONTROL_ZOOM_RATIO_RANGE, keeps the last one per role and applies it at the next start too.
 */
#define ONEIOS_CAMERA_ZOOM_MIN  100u
#define ONEIOS_CAMERA_ZOOM_MAX  100000u

/*
 * ONEIOS_CAMERA_EXPOSURE (2026-12-10): the next c frames of the role's running stream are exposed at the bias b (the
 * AE's exposure time x 2^(b/1000) at the same ISO: Smart HDR's EV- frame), then the AE's own again. Each such frame
 * says its bias in the header's margin. EINVAL outside the range, ENOTSUP from a host that cannot, EAGAIN without a
 * stream of the role. An older kernel accepts and ignores it (its frames then say margin 0).
 */
#define ONEIOS_CAMERA_EXPOSURE_MIN  (-4000)
#define ONEIOS_CAMERA_EXPOSURE_MAX  4000
#define ONEIOS_CAMERA_EXPOSURE_FRAMES_MAX 8u

/*
 * ONEIOS_CAMERA_STILL (2026-12-10, a photograph beside the preview): the role's running stream, started with a still
 * stream (FORMAT's d), takes one picture on it at the bias b (as EXPOSURE's; 0 = the AE's own), in one capture request
 * with the stream, which goes on at its own size and rate. The picture comes as a frame of its own: a read gives it
 * before the stream's frames and never passes over it, and its header's `still` is ONEIOS_CAMERA_STILL_FRAME | c.
 * ENOTSUP when the stream has no still stream, EAGAIN without a stream of the role, EINVAL from an older kernel.
 */
#define ONEIOS_CAMERA_STILL_FRAME   0x80000000u
#define ONEIOS_CAMERA_STILL_TAG_MAX 0xffffu

/*
 * ONEIOS_CAMERA_SECOND (2026-12-12, two cameras at once: a multi-camera session). The session's camera goes on as it
 * is; a second one, a (ONEIOS_CAMERA_FRONT beside a session of ONEIOS_CAMERA_WIDE: the pair the phone runs at once),
 * is started beside it at b x c and d frames a second, as soon as the session's camera is started (with the next read
 * when it is not yet), and again after each restart of it. Its frames come through the same reads, in the order the
 * host made them: header.sensor says whose a frame is, and a frame is never passed over for one of the other camera.
 * The host caps the second camera's size and rate (oc_second_cap) and gives it no still stream. 0: asked (the host
 * starts it by itself: a second camera that does not start gives no frame, which the reader sees by its own time-out);
 * ENOTSUP from a host or phone without it, EINVAL from an older kernel or for another pair, EBUSY while the session's
 * camera is too large or fast for one beside it. a = 0 stops the second camera (0 also when none runs). The close
 * stops it. It is the session's command: the client that reads the frames sends it.
 */
struct oneios_camera_command {
	uint32_t        command;
	uint32_t        bytes;          /* of what follows this structure (0) */
	uint32_t        a, b, c, d;
};
_Static_assert(sizeof(struct oneios_camera_command) == 24, "the command is 24 bytes (NCFRAME1)");

#endif
