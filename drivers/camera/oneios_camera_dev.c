/*
 * SPDX-License-Identifier: MIT
 *
 * /dev/oneios-camera: the node the capture plug-in reads (oneios_camera_abi.h: the NCFRAME1 layout
 * of iOSPlus10's /dev/negronicam and HakiOS's /dev/hakios-camera, with finished NV12 pictures).
 * The frames come from the host through oneios_camera.c; this file is the BSD side: one client,
 * read() = the newest frame, write() = which camera and what size.
 *
 * read() copies the picture out of the transport's buffer (mmap of a character device gives ENODEV
 * in this XNU, kern_mman.c); the buffer goes back to the host after the copy, so a picture is never
 * torn. The plug-in puts it into an IOSurface (userland/camera). The IOKit user client also reads without that copy
 * (oneios_camera_session_read_held): the reader maps the frame buffers read-only and keeps the newest one until its next
 * read, while the host fills the other two.
 *
 * The node's work is also the session API of oneios_camera.h (oneios_camera_session_*): the IOKit
 * user client of AppleH9CamIn (OneiOSCameraService.cpp) uses it, because cameracaptured's sandbox
 * lets that process open AppleH9CamInUserClient and not, as far as is known, a /dev node. One
 * client at a time, whichever way it comes.
 */
#include <sys/param.h>
#include <sys/systm.h>
#include <sys/errno.h>
#include <sys/conf.h>
#include <sys/uio.h>
#include <sys/fcntl.h>
#include <sys/proc.h>
#include <sys/vnode.h>                  /* IO_NDELAY */
#include <miscfs/devfs/devfs.h>
#include <kern/locks.h>
#include <kern/clock.h>
#include "oneios_camera.h"

#define OCD_FIRST_MS    6000            /* the camera opens: sensor power, the HAL's pipeline */
#define OCD_NEXT_MS     1000
#define OCD_TICK_MS     10              /* the reader looks this often even without the interrupt */
#define OCD_NONE        0xffffffffu     /* no buffer held */

static LCK_GRP_DECLARE(ocd_grp, "oneios_camera");
static LCK_MTX_DECLARE(ocd_lock, &ocd_grp);

static struct {
	bool open;
	bool first;                     /* no frame since the start: the long wait applies */
	void *node;
	struct oca_state state;
	uint32_t ncameras;
	struct oc_camera cameras[OC_MAX_CAMERAS];
	uint64_t frames;
	uint32_t held;                  /* the frame buffer a held read gave the reader (OCD_NONE: none) */
} d = { .held = OCD_NONE };

static void ocd_unhold(void);

static uint32_t
ocd_facing(uint32_t role)
{
	for (uint32_t i = 0; i < d.ncameras; i++) {
		if (d.cameras[i].role == role) {
			return d.cameras[i].facing;
		}
	}
	return role == ONEIOS_CAMERA_FRONT ? OC_FACING_FRONT : OC_FACING_BACK;
}

/* The host's list: asked again while it is empty (the helper may list its cameras after the guest started). */
static void
ocd_list(void)
{
	struct oc_request ask = { .code = OC_CMD_INFO, .room = oneios_camera_room() };
	struct oc_reply reply;

	if (d.ncameras == 0 && oneios_camera_up() && oneios_camera_command(&ask, &reply) == 0 && reply.status == 0 &&
	    reply.count <= OC_MAX_CAMERAS) {
		memcpy(d.cameras, reply.cameras, sizeof(d.cameras));
		d.ncameras = reply.count;
	}
}

/*
 * A control command (oca_is_control: TORCH, ZOOM, EXPOSURE, STILL) in two steps (2026-12-11, zm111). The request is made
 * from the session's state with ocd_lock held (ocd_control_request; it does not require d.open: role 0 is the open
 * session's camera when there is one), and sent to the host after ocd_lock is dropped (ocd_control_send:
 * oneios_camera_command serializes the commands under its own lock). The round trip was made with ocd_lock held: the
 * host answers in its trap handler, and the guest waits for the answer up to 200 ms (oneios_camera_command), so every
 * read meanwhile, the capture plug-in's read that does not wait included (its cover of the HAL's lens change), waited
 * for a zoom, an exposure or a still ask; zm111's lens switches had gaps of 207-295 ms between frames with the cover
 * armed and no copy, and the host made 13-36 frames with no buffer of the guest posted.
 */
static int
ocd_control_request(const struct oneios_camera_command *command, struct oc_request *req)
{
	if (!oneios_camera_up()) {
		return ENXIO;
	}
	oca_control_request(d.open ? &d.state : NULL, command, req);
	return 0;
}

/* Called without ocd_lock: the request to the host and its verdict. */
static int
ocd_control_send(const struct oc_request *req)
{
	struct oc_reply reply;

	if (oneios_camera_command(req, &reply)) {
		return EIO;
	}
	return (int)reply.status;
}

/*
 * The second camera (ONEIOS_CAMERA_SECOND, 2026-12-12), with ocd_lock held and the session's camera started: what the
 * state asks of the host now (oca_second_due) is sent, a START2 or a STOP2. 0, or the host's errno for a START2 (the
 * second camera is then not asked any more: oca_second_done). The host answers at once (it starts the camera by
 * itself); the command is one a session sends a few times, not per frame.
 */
static int
ocd_second_sync(void)
{
	enum oca_second_do what = oca_second_due(&d.state);
	struct oc_request req = { .code = OC_CMD_STOP2 };
	struct oc_reply reply;
	int e;

	if (what == OCA_SECOND_NONE) {
		return 0;
	}
	if (what == OCA_SECOND_START) {
		oca_second_request(&d.state, oneios_camera_room(), &req);
	}
	e = oneios_camera_command(&req, &reply) ? EIO : (int)reply.status;
	oca_second_done(&d.state, what, e);
	return what == OCA_SECOND_START ? e : 0;
}

static void
ocd_stop(void)
{
	struct oc_request stop = { .code = OC_CMD_STOP };
	struct oc_reply reply;

	if (d.state.started) {
		(void)oneios_camera_command(&stop, &reply);
		d.state.started = false;
	}
	d.state.restart = false;
}

static int
ocd_start(void)
{
	struct oc_request start;
	struct oc_reply reply;
	struct oc_frame stale;
	const uint8_t *picture;
	unsigned buffer;
	uint32_t written;

	/* Frames of the stream before, if any, are not this one's. */
	while (oneios_camera_poll(&stale, &picture, &buffer, &written) == 0) {
		oneios_camera_release(buffer);
	}
	ocd_list();
	oca_request(&d.state, oneios_camera_room(), &start);
	if (oneios_camera_command(&start, &reply)) {
		return EIO;
	}
	if (reply.status) {
		return (int)reply.status;
	}
	d.state.started = true;
	d.state.restart = false;
	d.first = true;
	(void)ocd_second_sync();          /* the second camera asked before this start, or again after a restart */
	return 0;
}

int
oneios_camera_session_open(void)
{
	int e = 0;

	lck_mtx_lock(&ocd_lock);
	if (d.open) {
		e = EBUSY;
	} else if (!oneios_camera_up()) {
		e = ENXIO;
	} else {
		d.open = true;
		oca_defaults(&d.state);
	}
	lck_mtx_unlock(&ocd_lock);
	return e;
}

void
oneios_camera_session_close(void)
{
	lck_mtx_lock(&ocd_lock);
	ocd_unhold();
	d.state.second = 0;
	if (d.state.started) {
		(void)ocd_second_sync();  /* the second camera is closed with it */
	} else if (d.state.second_started) {
		struct oc_request stop2 = { .code = OC_CMD_STOP2 };
		struct oc_reply reply;

		(void)oneios_camera_command(&stop2, &reply);
		d.state.second_started = false;
	}
	ocd_stop();                     /* the camera is closed on the host: no light, no power */
	d.open = false;
	lck_mtx_unlock(&ocd_lock);
}

/* The buffer a held read left with the reader: back to the host (called with ocd_lock held). */
static void
ocd_unhold(void)
{
	if (d.held != OCD_NONE) {
		oneios_camera_release(d.held);
		d.held = OCD_NONE;
	}
}

/*
 * The newest frame, waiting as read() does (called with ocd_lock held): 0 with its header, picture and buffer (the
 * caller gives it back or keeps it), else the errno.
 */
static int
ocd_next(bool nowait, struct oc_frame *frame, const uint8_t **picture, unsigned *buffer, uint32_t *written)
{
	int e = 0, waited = 0;

	if (!d.open) {
		return ENXIO;
	}
	ocd_unhold();                   /* what the reader held is done with: the host may fill it */
	if (d.state.restart) {
		ocd_stop();
	}
	if (!d.state.started) {
		e = ocd_start();
	}
	while (!e) {
		e = oneios_camera_poll(frame, picture, buffer, written);
		if (e != EAGAIN) {
			break;                  /* a frame (0), or the camera stopped */
		}
		if (nowait) {
			break;
		}
		if (waited >= (d.first ? OCD_FIRST_MS : OCD_NEXT_MS)) {
			break;                  /* EAGAIN: the reader may try again */
		}
		struct timespec ts = { 0, OCD_TICK_MS * 1000 * 1000 };
		e = msleep(&oneios_camera_event, &ocd_lock, PZERO | PCATCH, "ocamrd", &ts);
		e = e == EWOULDBLOCK ? 0 : e;
		waited += OCD_TICK_MS;
		if (!d.open || !d.state.started) {
			e = e ? e : EIO;
		}
	}
	if (e && e != EAGAIN && e != EINTR && e != ERESTART) {
		d.state.started = false;        /* the host closed the camera: the next read starts it again */
	}
	if (!e) {
		d.first = false;
		d.frames++;
	}
	return e;
}

int
oneios_camera_session_read(oneios_camera_copy_fn copy, void *ctx, size_t room, bool nowait, size_t *given)
{
	struct oneios_camera_frame header;
	struct oneios_camera_meta meta;
	struct oc_frame frame;
	const uint8_t *picture = NULL;
	unsigned buffer = 0;
	uint32_t written = 0;
	int e;

	*given = 0;
	if (room < sizeof(header)) {
		return EINVAL;
	}
	lck_mtx_lock(&ocd_lock);
	e = ocd_next(nowait, &frame, &picture, &buffer, &written);
	if (!e) {
		/* the capture result after the header when the reader asked for it (ONEIOS_CAMERA_META, 2026-12-11) */
		size_t at = oca_header_bytes(&d.state, room);
		size_t bytes = MIN((size_t)frame.bytes, room - at);

		oca_header(&header, &frame, ocd_facing(frame.role), mach_absolute_time());
		header.header_bytes = (uint32_t)at;
		e = copy(ctx, &header, sizeof(header), 0);
		if (!e && at > sizeof(header)) {
			oca_meta(&meta, &frame, picture, written);
			e = copy(ctx, &meta, sizeof(meta), sizeof(header));
		}
		if (!e && bytes > 0) {
			e = copy(ctx, picture, bytes, at);
		}
		if (!e) {
			*given = at + bytes;
		}
		oneios_camera_release(buffer);
	}
	lck_mtx_unlock(&ocd_lock);
	return e;
}

int
oneios_camera_session_read_held(struct oneios_camera_frame *header, struct oneios_camera_meta *meta, bool nowait,
    uint32_t *buffer, uint64_t *offset, uint32_t *bytes)
{
	struct oc_frame frame;
	const uint8_t *picture = NULL;
	uintptr_t first = 0;
	uint64_t span = 0;
	unsigned held = 0, count = 0;
	uint32_t written = 0;
	int e;

	lck_mtx_lock(&ocd_lock);
	e = ocd_next(nowait, &frame, &picture, &held, &written);
	if (!e && !oneios_camera_frames(&first, &span, &count)) {
		oneios_camera_release(held);
		e = ENXIO;
	}
	if (!e) {
		oca_header(header, &frame, ocd_facing(frame.role), mach_absolute_time());
		if (meta != NULL && d.state.meta) {
			header->header_bytes = ONEIOS_CAMERA_HEADER_META_BYTES;
			oca_meta(meta, &frame, picture, written);
		}
		d.held = held;
		*buffer = held;
		*offset = (uint64_t)((uintptr_t)picture - first);
		*bytes = frame.bytes;
	}
	lck_mtx_unlock(&ocd_lock);
	return e;
}

int
oneios_camera_session_command(const struct oneios_camera_command *command)
{
	struct oc_request req = { 0 };
	bool send = false;
	int e;

	lck_mtx_lock(&ocd_lock);
	e = oca_command(&d.state, command);
	if (!e && command->command == ONEIOS_CAMERA_SENSOR) {
		ocd_list();
		if (d.ncameras) {               /* known cameras: one the host does not have is refused now */
			bool have = false;

			for (uint32_t i = 0; i < d.ncameras; i++) {
				have = have || d.cameras[i].role == command->a;
			}
			e = have ? 0 : ENODEV;
		}
	} else if (!e && command->command == ONEIOS_CAMERA_SECOND) {
		if (d.open && d.state.started) {
			e = ocd_second_sync();          /* else with the session's start (ocd_start) */
		}
	} else if (!e && oca_is_control(command->command)) {
		e = ocd_control_request(command, &req);
		send = e == 0;
	}
	lck_mtx_unlock(&ocd_lock);
	if (send) {
		e = ocd_control_send(&req);     /* without ocd_lock: the reads go on meanwhile */
	}
	return e;
}

int
oneios_camera_session_control(const struct oneios_camera_command *command)
{
	struct oc_request req = { 0 };
	int e;

	if (!oca_is_control(command->command)) {
		return EINVAL;
	}
	lck_mtx_lock(&ocd_lock);
	e = oca_command(&d.state, command);       /* validation only: a control command changes no state */
	if (!e) {
		e = ocd_control_request(command, &req);
	}
	lck_mtx_unlock(&ocd_lock);
	if (!e) {
		e = ocd_control_send(&req);     /* without ocd_lock: the reads go on meanwhile */
	}
	return e;
}

int
oneios_camera_session_torch(uint32_t role, uint32_t level_milli)
{
	struct oneios_camera_command command = {
		.command = ONEIOS_CAMERA_TORCH,
		.a = role,
		.b = level_milli,
	};

	return oneios_camera_session_control(&command);
}

uint32_t
oneios_camera_session_cameras(struct oc_camera *cameras, uint32_t max)
{
	uint32_t n;

	lck_mtx_lock(&ocd_lock);
	ocd_list();
	n = MIN(d.ncameras, max);
	memcpy(cameras, d.cameras, n * sizeof(cameras[0]));
	lck_mtx_unlock(&ocd_lock);
	return n;
}

static int
ocd_open(dev_t dev __unused, int flags __unused, int devtype __unused, struct proc *p __unused)
{
	return oneios_camera_session_open();
}

static int
ocd_close(dev_t dev __unused, int flags __unused, int devtype __unused, struct proc *p __unused)
{
	oneios_camera_session_close();
	return 0;
}

/* read() in order: `at` is where the uio already is. */
static int
ocd_uio_copy(void *ctx, const void *src, size_t bytes, size_t at __unused)
{
	return uiomove((const char *)src, (int)bytes, (struct uio *)ctx);
}

static int
ocd_read(dev_t dev __unused, struct uio *uio, int ioflag)
{
	size_t given;

	if (uio_resid(uio) < (user_ssize_t)sizeof(struct oneios_camera_frame)) {
		return EINVAL;
	}
	return oneios_camera_session_read(ocd_uio_copy, uio, (size_t)uio_resid(uio), (ioflag & IO_NDELAY) != 0, &given);
}

static int
ocd_write(dev_t dev __unused, struct uio *uio, int ioflag __unused)
{
	/* Zeroed: uiomove fills it, but Xcode 27.2's clang cannot see that (-Wuninitialized-const-pointer, -Werror). */
	struct oneios_camera_command command = { 0 };
	int e;

	if (uio_resid(uio) < (user_ssize_t)sizeof(command)) {
		return EINVAL;
	}
	if ((e = uiomove((char *)&command, (int)sizeof(command), uio)) != 0) {
		return e;
	}
	return oneios_camera_session_command(&command);
}

static const struct cdevsw ocd_cdevsw = {
	.d_open = ocd_open,
	.d_close = ocd_close,
	.d_read = ocd_read,
	.d_write = ocd_write,
	.d_ioctl = eno_ioctl,
	.d_stop = eno_stop,
	.d_reset = eno_reset,
	.d_ttys = NULL,
	.d_select = eno_select,
	.d_mmap = eno_mmap,
	.d_strategy = eno_strat,
	.d_type = 0,
};

void
oneios_camera_dev_attach(void)
{
	int major = cdevsw_add(-1, &ocd_cdevsw);

	if (major < 0) {
		printf("ONEIOS CAMERA: cdevsw_add failed: no /dev/oneios-camera\n");
		return;
	}
	/* root:mobile 0660, as iOSPlus10's node: the media server runs as mobile (uid, gid 501). */
	d.node = devfs_make_node(makedev(major, 0), DEVFS_CHAR, UID_ROOT, 501, 0660, "oneios-camera");
	if (!d.node) {
		printf("ONEIOS CAMERA: devfs_make_node failed: no /dev/oneios-camera\n");
	}
}
