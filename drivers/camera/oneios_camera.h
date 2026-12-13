/*
 * SPDX-License-Identifier: MIT
 *
 * OneiOS camera, kernel side: the transport's API (oneios_camera.c, Mach universe) for the device
 * node (oneios_camera_dev.c, BSD universe), and the node's pure parts, which the host test runs
 * (tests/test_camera_dev.c).
 */
#ifndef ONEIOS_CAMERA_H
#define ONEIOS_CAMERA_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "oneios_camera_abi.h"
#include "oneios_camera_proto.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Brings up the "oneios,camera" device and makes /dev/oneios-camera. Called by oneios_drivers_start(). */
void oneios_camera_start(void);

/* ---- the transport (frames: one caller at a time, the node holds its lock; commands: their own lock) ---- */
bool oneios_camera_up(void);
/* One command and its answer, one at a time (its own lock: a control command is sent without the node's). 0, or EIO (no
 * answer); the host's own verdict is reply->status. */
int  oneios_camera_command(const struct oc_request *request, struct oc_reply *reply);
/*
 * The newest frame the host has delivered: 0 with its header, its picture, the buffer's number
 * (give it back with oneios_camera_release) and the bytes the host wrote into it (the header, the picture and a
 * capture result after it, oca_meta); EAGAIN when there is none; else the errno the camera
 * stopped with. Older frames that arrived are given back to the host on the way.
 */
int  oneios_camera_poll(struct oc_frame *frame, const uint8_t **picture, unsigned *buffer, uint32_t *written);
void oneios_camera_release(unsigned buffer);
/* Picture bytes a frame buffer holds (0 while the device is not up): what START and INFO tell the host. */
uint32_t oneios_camera_room(void);
/*
 * The frame buffers, for a read-only mapping into the reader (AppleH9CamInUserClient's memory type 0): kernel address
 * of the first, bytes from one to the next, how many. False while the device is not up. Buffer i's picture is at
 * i * span + OC_FRAME_DATA.
 */
bool oneios_camera_frames(uintptr_t *address, uint64_t *span, unsigned *count);
/* The kernel's page (arm64 iOS: 16 KiB): the frame buffers start on one and span whole ones (oc_memory, 2026-12-11). */
#define OC_PAGE 16384u
/*
 * The first frame buffer's physical address (the region is physically contiguous: kmem_alloc_contig), 0 while the device
 * is not up: memory type 0 maps the buffers as a physical range (2026-12-11).
 */
uint64_t oneios_camera_frames_pa(void);
/* What a waiting reader sleeps on: the device's interrupt wakes it. */
extern int oneios_camera_event;
void oneios_camera_dev_attach(void);

/*
 * ---- the session: one client of the camera at a time (oneios_camera_dev.c) ----
 * The BSD node /dev/oneios-camera and the IOKit user client of AppleH9CamIn (OneiOSCameraService.cpp)
 * both go through these. open: 0, EBUSY (another client), ENXIO (no camera device). read: the newest
 * frame as the node gives it (struct oneios_camera_frame, then as much of the picture as fits in
 * `room`), through `copy` (src, bytes, offset from the start); waits as the node does unless `nowait`;
 * 0 with *given, EAGAIN on a time-out, else the errno. command: oneios_camera_abi.h's commands.
 * cameras: the host's list (at most `max`).
 */
typedef int (*oneios_camera_copy_fn)(void *ctx, const void *src, size_t bytes, size_t at);
int      oneios_camera_session_open(void);
void     oneios_camera_session_close(void);
int      oneios_camera_session_read(oneios_camera_copy_fn copy, void *ctx, size_t room, bool nowait, size_t *given);
/*
 * read without a copy: the newest frame's header, and where its picture is in the frame buffers
 * (oneios_camera_frames): *buffer, *offset from the first buffer, *bytes. The buffer stays the reader's (the host does
 * not write it) until its next read of either kind, or the close; waits and errors as read. With `meta` (not NULL)
 * and ONEIOS_CAMERA_META asked, *meta is the frame's capture result and the header's header_bytes says so
 * (ONEIOS_CAMERA_HEADER_META_BYTES); else header_bytes is 120.
 */
int      oneios_camera_session_read_held(struct oneios_camera_frame *header, struct oneios_camera_meta *meta, bool nowait,
    uint32_t *buffer, uint64_t *offset, uint32_t *bytes);
int      oneios_camera_session_command(const struct oneios_camera_command *command);
/*
 * control: a command for the host that needs no stream (oca_is_control: TORCH, ZOOM, EXPOSURE, STILL), validated and sent at once
 * without taking the session (d.open): a client that does not stream may send it while another one does. torch: the
 * same for ONEIOS_CAMERA_TORCH.
 */
int      oneios_camera_session_control(const struct oneios_camera_command *command);
int      oneios_camera_session_torch(uint32_t role, uint32_t level_milli);
uint32_t oneios_camera_session_cameras(struct oc_camera *cameras, uint32_t max);
/* AppleH9CamIn: the IOKit service CMCapture's probe matches (OneiOSCameraService.cpp). */
void     oneios_camera_service_start(uint32_t cameras);

/* ---- pure parts ---- */
struct oca_state {
	uint32_t sensor, width, height, fps;    /* what the next start asks for */
	uint32_t still_w, still_h;              /* and the photograph's size for a still stream beside it (FORMAT's d; 0: none) */
	bool started;                           /* a START was sent and no STOP since */
	bool restart;                           /* the selection changed: stop and start with the next read */
	bool meta;                              /* the reader asked for the capture result after each header (ONEIOS_CAMERA_META) */
	/* the second camera asked beside it (ONEIOS_CAMERA_SECOND, 2026-12-12; second 0: none) and its picture and rate */
	uint32_t second, second_w, second_h, second_fps;
	bool second_started;                    /* a START2 was sent and no STOP2 since */
	bool second_restart;                    /* its size or rate changed since: START2 again */
};

static inline void
oca_defaults(struct oca_state *s)
{
	s->sensor = ONEIOS_CAMERA_WIDE;
	s->width = 1280;
	s->height = 720;
	s->fps = 30;
	s->still_w = 0;
	s->still_h = 0;
	s->started = false;
	s->restart = false;
	s->meta = false;
	s->second = s->second_w = s->second_h = s->second_fps = 0;
	s->second_started = false;
	s->second_restart = false;
}

/* Applies a command from write(). 0, or an errno. */
static inline int
oca_command(struct oca_state *s, const struct oneios_camera_command *c)
{
	switch (c->command) {
	case ONEIOS_CAMERA_KEEP:
	case ONEIOS_CAMERA_FOCUS:
	case ONEIOS_CAMERA_MODE:
		return 0;
	case ONEIOS_CAMERA_SENSOR:
		if (c->a < ONEIOS_CAMERA_WIDE || c->a > ONEIOS_CAMERA_TELE5) {
			return 19;              /* ENODEV */
		}
		if (c->a != s->sensor) {
			s->sensor = c->a;
			if (c->a != ONEIOS_CAMERA_WIDE) {
				s->second = 0;  /* a second camera runs beside the wide one only: the host stops it at that START */
			}
			s->restart = s->started;
		}
		return 0;
	case ONEIOS_CAMERA_FORMAT: {
		uint32_t sw = c->d >> 16, sh = c->d & 0xffffu;

		if (c->a < 16 || c->b < 16 || (c->a & 1) || (c->b & 1) || c->a > OC_MAX_WIDTH || c->b > OC_MAX_HEIGHT || c->c > 240) {
			return 22;              /* EINVAL */
		}
		/* the photograph's size (2026-12-10): none, or a picture the transport carries */
		if ((sw || sh) && (sw < 16 || sh < 16 || (sw & 1) || (sh & 1) || sw > OC_MAX_WIDTH || sh > OC_MAX_HEIGHT)) {
			return 22;
		}
		if (c->a != s->width || c->b != s->height || (c->c ? c->c : 30) != s->fps || sw != s->still_w || sh != s->still_h) {
			s->width = c->a;
			s->height = c->b;
			s->fps = c->c ? c->c : 30;
			s->still_w = sw;
			s->still_h = sh;
			s->restart = s->started;
		}
		return 0;
	}
	case ONEIOS_CAMERA_TORCH:
		if (c->a > ONEIOS_CAMERA_TELE5) {
			return 19;              /* ENODEV */
		}
		if (c->b > 1000) {
			return 22;              /* EINVAL */
		}
		return 0;
	case ONEIOS_CAMERA_ZOOM:
		if (c->a > ONEIOS_CAMERA_TELE5) {
			return 19;              /* ENODEV */
		}
		if (c->b < ONEIOS_CAMERA_ZOOM_MIN || c->b > ONEIOS_CAMERA_ZOOM_MAX) {
			return 22;              /* EINVAL */
		}
		return 0;
	case ONEIOS_CAMERA_EXPOSURE:
		if (c->a > ONEIOS_CAMERA_TELE5) {
			return 19;              /* ENODEV */
		}
		if ((int32_t)c->b < ONEIOS_CAMERA_EXPOSURE_MIN || (int32_t)c->b > ONEIOS_CAMERA_EXPOSURE_MAX ||
		    c->c > ONEIOS_CAMERA_EXPOSURE_FRAMES_MAX) {
			return 22;              /* EINVAL */
		}
		return 0;
	case ONEIOS_CAMERA_STILL:
		if (c->a > ONEIOS_CAMERA_TELE5) {
			return 19;              /* ENODEV */
		}
		if ((int32_t)c->b < ONEIOS_CAMERA_EXPOSURE_MIN || (int32_t)c->b > ONEIOS_CAMERA_EXPOSURE_MAX || c->c == 0 ||
		    c->c > ONEIOS_CAMERA_STILL_TAG_MAX) {
			return 22;              /* EINVAL */
		}
		return 0;
	case ONEIOS_CAMERA_SECOND:
		/* two cameras at once (2026-12-12): the front camera beside a session of the wide one; a = 0 stops it */
		if (c->a == 0) {
			s->second = 0;
			return 0;
		}
		if (c->a != ONEIOS_CAMERA_FRONT || s->sensor != ONEIOS_CAMERA_WIDE) {
			return 22;              /* EINVAL: not a pair the phone runs at once */
		}
		if (c->b < 16 || c->c < 16 || (c->b & 1) || (c->c & 1) || c->b > OC_MAX_WIDTH || c->c > OC_MAX_HEIGHT || c->d > 240) {
			return 22;
		}
		if (c->a != s->second || c->b != s->second_w || c->c != s->second_h || (c->d ? c->d : 30) != s->second_fps) {
			s->second = c->a;
			s->second_w = c->b;
			s->second_h = c->c;
			s->second_fps = c->d ? c->d : 30;
			s->second_restart = s->second_started;
		}
		return 0;
	case ONEIOS_CAMERA_META:
		/* the capture result after each header (2026-12-11): any version asked gets this kernel's (1); 0 none */
		s->meta = c->a != 0;
		return 0;
	default:
		return 22;
	}
}

/*
 * The START of the selection, for frame buffers of `room` picture bytes (oneios_camera_room(): the host's largest
 * frame, else 1920x1080's): a picture asked beyond the room is asked at oc_fit's size (the same shape, scaled down),
 * so an older host, which refuses more than 1920x1080, never sees it; a newer host also picks within `room`.
 */
static inline void
oca_request(const struct oca_state *s, uint32_t room, struct oc_request *r)
{
	*r = (struct oc_request){ .code = OC_CMD_START, .role = s->sensor, .width = s->width, .height = s->height, .fps = s->fps,
		.room = oc_room(room), .still_width = s->still_w, .still_height = s->still_h };
	oc_fit(&r->width, &r->height, r->room);
	if (r->still_width && r->still_height) {
		oc_fit(&r->still_width, &r->still_height, r->room);      /* the photograph within the room, as the stream */
	}
}

/*
 * What the second camera needs of the host now (ONEIOS_CAMERA_SECOND), once the session's camera is started: a START2
 * (asked and not started, or asked again at another size), a STOP2 (started and no longer asked), or nothing.
 */
enum oca_second_do { OCA_SECOND_NONE = 0, OCA_SECOND_START = 1, OCA_SECOND_STOP = 2 };

static inline enum oca_second_do
oca_second_due(const struct oca_state *s)
{
	if (s->second != 0) {
		return !s->second_started || s->second_restart ? OCA_SECOND_START : OCA_SECOND_NONE;
	}
	return s->second_started ? OCA_SECOND_STOP : OCA_SECOND_NONE;
}

/* The START2 of the second camera, for frame buffers of `room` picture bytes (as oca_request). */
static inline void
oca_second_request(const struct oca_state *s, uint32_t room, struct oc_request *r)
{
	*r = (struct oc_request){ .code = OC_CMD_START2, .role = s->second, .width = s->second_w, .height = s->second_h,
		.fps = s->second_fps, .room = oc_room(room) };
	oc_fit(&r->width, &r->height, r->room);
}

/* What the host answered a START2 (0, or its errno: the second camera is then not asked any more) or a STOP2. */
static inline void
oca_second_done(struct oca_state *s, enum oca_second_do what, int status)
{
	if (what == OCA_SECOND_START) {
		s->second_started = status == 0;
		s->second_restart = false;
		if (status != 0) {
			s->second = 0;
		}
	} else if (what == OCA_SECOND_STOP) {
		s->second_started = false;
		s->second_restart = false;
	}
}

/* Torch command to the host: role 0 selects the active non-front sensor, else OC_ROLE_NONE (host default rear). */
static inline void
oca_torch_request(const struct oca_state *s, const struct oneios_camera_command *c, struct oc_request *r)
{
	uint32_t role = c->a;

	if (role == 0 && s != NULL && s->sensor >= ONEIOS_CAMERA_WIDE && s->sensor <= ONEIOS_CAMERA_TELE5 &&
	    s->sensor != ONEIOS_CAMERA_FRONT) {
		role = s->sensor;
	}
	*r = (struct oc_request){ .code = OC_CMD_TORCH, .role = role, .width = c->b };
}

/*
 * Zoom command to the host: role 0 selects the session's camera (front included: its own range applies), else
 * OC_ROLE_NONE (the host's running or last camera). width: the ratio x1000.
 */
static inline void
oca_zoom_request(const struct oca_state *s, const struct oneios_camera_command *c, struct oc_request *r)
{
	uint32_t role = c->a;

	if (role == 0 && s != NULL && s->sensor >= ONEIOS_CAMERA_WIDE && s->sensor <= ONEIOS_CAMERA_TELE5) {
		role = s->sensor;
	}
	*r = (struct oc_request){ .code = OC_CMD_ZOOM, .role = role, .width = c->b };
}

/*
 * Exposure command to the host (2026-12-10): role as the zoom's; width: the bias in milli-EV (int32 bits), height: the
 * frames (0 = 1).
 */
static inline void
oca_exposure_request(const struct oca_state *s, const struct oneios_camera_command *c, struct oc_request *r)
{
	struct oc_request zoom;

	oca_zoom_request(s, c, &zoom);
	*r = (struct oc_request){ .code = OC_CMD_EXPOSURE, .role = zoom.role, .width = c->b, .height = c->c ? c->c : 1 };
}

/*
 * Still command to the host (2026-12-10, a photograph beside the preview): role as the zoom's; width: the bias in
 * milli-EV (int32 bits), height: the tag.
 */
static inline void
oca_still_request(const struct oca_state *s, const struct oneios_camera_command *c, struct oc_request *r)
{
	struct oc_request zoom;

	oca_zoom_request(s, c, &zoom);
	*r = (struct oc_request){ .code = OC_CMD_STILL, .role = zoom.role, .width = c->b, .height = c->c };
}

/* A command for the host that needs no stream and no session: it goes to the host at once. */
static inline bool
oca_is_control(uint32_t command)
{
	return command == ONEIOS_CAMERA_TORCH || command == ONEIOS_CAMERA_ZOOM || command == ONEIOS_CAMERA_EXPOSURE ||
	       command == ONEIOS_CAMERA_STILL;
}

/* The host request of a control command (oca_is_control). */
static inline void
oca_control_request(const struct oca_state *s, const struct oneios_camera_command *c, struct oc_request *r)
{
	if (c->command == ONEIOS_CAMERA_ZOOM) {
		oca_zoom_request(s, c, r);
	} else if (c->command == ONEIOS_CAMERA_EXPOSURE) {
		oca_exposure_request(s, c, r);
	} else if (c->command == ONEIOS_CAMERA_STILL) {
		oca_still_request(s, c, r);
	} else {
		oca_torch_request(s, c, r);
	}
}

/*
 * Whether a frame from the host is a still (OC_CMD_STILL): a reader gets it before the stream's frames, and it is never
 * passed over for a newer one (oneios_camera_poll).
 */
static inline bool
oca_frame_is_still(const struct oc_frame *f)
{
	return oc_frame_still_tag(f->format) != 0;
}

/*
 * Whether the frame a reader would get may be passed over for a newer one (oneios_camera_poll): only for one of the
 * same camera. With two cameras at once (OC_CMD_START2) the frames of both come on the one queue, and each camera's
 * newest is given, in the order the host made them. With one camera every frame is its own: as before.
 */
static inline bool
oca_passes_over(const struct oc_frame *held, const struct oc_frame *newer)
{
	return held->role == newer->role;
}

/* Whether a frame from the host may be handed to a reader: its sizes agree and fit the buffer. */
static inline bool
oca_frame_ok(const struct oc_frame *f, uint32_t written)
{
	return f->magic == OC_FRAME_MAGIC && (f->format & OC_FMT_MASK) == OC_FMT_NV12 && f->width >= 2 && f->height >= 2 &&
	       f->width <= OC_MAX_WIDTH && f->height <= OC_MAX_HEIGHT && f->stride >= f->width && f->stride <= OC_MAX_WIDTH &&
	       f->bytes == f->stride * f->height * 3 / 2 && f->bytes <= OC_FRAME_BYTES_MAX && written >= OC_FRAME_DATA &&
	       f->bytes <= written - OC_FRAME_DATA;
}

/*
 * The header a reader gets for a frame. facing: of the camera, from the host's list. The frame's exposure (2026-12-10,
 * oc_frame.reserved; 0 from an older host): mode = the exposure time in microseconds, gain = ISO x 256 / 100, margin =
 * the bias it was asked at (ONEIOS_CAMERA_EXPOSURE), milli-EV as an int32. A still (OC_CMD_STILL): still =
 * ONEIOS_CAMERA_STILL_FRAME | its tag.
 */
static inline void
oca_header(struct oneios_camera_frame *h, const struct oc_frame *f, uint32_t facing, uint64_t now)
{
	*h = (struct oneios_camera_frame){
		.magic = { 'N', 'C', 'F', 'R', 'A', 'M', 'E', '1' }, .header_bytes = sizeof(*h), .width = f->width, .height = f->height,
		.stride = f->stride, .format = ONEIOS_CAMERA_NV12, .orientation = f->orientation, .facing = facing, .sequence = f->sequence,
		.time = now, .gain = 256, .gain_unity = 256, .gain_max = 256, .fps = f->fps, .host_time_lo = (uint32_t)f->timestamp_ns,
		.host_time_hi = (uint32_t)(f->timestamp_ns >> 32), .sensor = f->role, .focus = ONEIOS_CAMERA_NO_FOCUS,
	};
	if (oc_exposure_iso(f->reserved[1]) != 0) {
		h->gain = oc_exposure_iso(f->reserved[1]) * 256u / 100u;
	}
	h->margin = (uint32_t)oc_exposure_bias(f->reserved[1]);
	h->mode = f->reserved[0];
	if (oca_frame_is_still(f)) {
		h->still = ONEIOS_CAMERA_STILL_FRAME | oc_frame_still_tag(f->format);
	}
}

/*
 * The capture result a reader gets after the header (ONEIOS_CAMERA_META, 2026-12-11): the host's block after the
 * picture (OC_FRAME_META; `picture` is the frame's picture, `written` the bytes the host wrote into the buffer from its
 * header on), copied field by field; known = 0 when the frame has none (an older host, or a buffer without room for
 * it), a block that is not whole or not one (magic, bytes) included.
 */
static inline void
oca_meta(struct oneios_camera_meta *m, const struct oc_frame *f, const uint8_t *picture, uint32_t written)
{
	uint32_t at = oc_frame_meta_offset(f->bytes);
	const struct oc_frame_meta *w;

	*m = (struct oneios_camera_meta){ .magic = ONEIOS_CAMERA_META_MAGIC };
	if (!(f->format & OC_FRAME_META) || f->bytes > OC_FRAME_BYTES_MAX || written < at || written - at < OC_META_BYTES_V1) {
		return;
	}
	w = (const struct oc_frame_meta *)(const void *)(picture + (at - OC_FRAME_DATA));     /* 8-aligned */
	if (w->magic != OC_META_MAGIC || w->version < 1 || w->bytes < OC_META_BYTES_V1) {
		return;
	}
	m->known = w->known & (ONEIOS_CAMERA_META_ALL & ~(ONEIOS_CAMERA_META_ZOOM | ONEIOS_CAMERA_META_PHYSICAL));
	m->sensitivity = w->sensitivity;
	m->boost = w->boost;
	m->sensitivity_max = w->sensitivity_max;
	m->aperture_milli = w->aperture_milli;
	m->exposure_ns = w->exposure_ns;
	m->frame_ns = w->frame_ns;
	m->focal_um = w->focal_um;
	m->cct_k = w->cct_k;
	m->ae_state = w->ae_state;
	m->af_state = w->af_state;
	m->awb_state = w->awb_state;
	for (unsigned i = 0; i < 4; i++) {
		m->gains_milli[i] = w->gains_milli[i];
	}
	/* version 2 (2026-12-12): the zoom and the physical camera, when the block and the used length hold them */
	if (w->bytes >= OC_META_BYTES_V2 && written - at >= OC_META_BYTES_V2) {
		uint32_t both = ONEIOS_CAMERA_META_ZOOM | ONEIOS_CAMERA_META_PHYSICAL;

		m->known |= w->known & both;
		m->zoom_milli = (w->known & ONEIOS_CAMERA_META_ZOOM) ? w->zoom_milli : 0;
		if ((w->known & ONEIOS_CAMERA_META_PHYSICAL) && w->physical <= 254) {
			m->physical = (uint8_t)w->physical;
		} else {
			m->known &= ~ONEIOS_CAMERA_META_PHYSICAL;
		}
	}
}

/* The header's size a reader gets: with the capture result when it asked for it and its read has room for both. */
static inline uint32_t
oca_header_bytes(const struct oca_state *s, size_t room)
{
	return s->meta && room >= ONEIOS_CAMERA_HEADER_META_BYTES ? ONEIOS_CAMERA_HEADER_META_BYTES :
	       (uint32_t)sizeof(struct oneios_camera_frame);
}

#ifdef __cplusplus
}
#endif
#endif
