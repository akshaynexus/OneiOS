/*
 * SPDX-License-Identifier: MIT
 *
 * The reader of the kernel's camera. oneios_camera_reader.h.
 */
#include "oneios_camera_reader.h"
#include "oneios_camera_proto.h"
#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#ifdef __APPLE__
#include <pthread/qos.h>
#endif

/* The node opened when none is named: the kernel's, or a host test's stand-in (tests/host-mac.sh). */
#ifndef ONEIOS_CAMERA_NODE_PATH
#define ONEIOS_CAMERA_NODE_PATH ONEIOS_CAMERA_DEVICE
#endif

/* The transport's largest picture (3840x2160 video, the 4:3 12 MP frames); a kernel or host that gives less is fine. */
#define MAX_WIDTH  OC_MAX_WIDTH
#define MAX_HEIGHT OC_MAX_HEIGHT

#ifdef ONEIOS_CAMERA_IOKIT
/*
 * AppleH9CamIn's user client (drivers/camera/OneiOSCameraService.cpp): 0 INFO (out: count, reserved, the
 * cameras), 1 COMMAND (in: struct oneios_camera_command), 2 READ (in: scalar "do not wait"; out: the frame into the
 * structure buffer, scalar 0 the bytes given), 3 READ_MAPPED (in: as READ; out: the header, scalars buffer, offset
 * and bytes of the picture in memory type 0, the frame buffers mapped read-only: no copy).
 */
#include <IOKit/IOKitLib.h>

struct uc_info {
	uint32_t count, reserved;
	struct oc_camera cameras[OC_MAX_CAMERAS];
};

static int
uc_errno(kern_return_t k)
{
	switch (k) {
	case KERN_SUCCESS: return 0;
	case kIOReturnTimeout: return EAGAIN;
	case kIOReturnBusy: case kIOReturnExclusiveAccess: return EBUSY;
	case kIOReturnNoDevice: return ENODEV;
	case kIOReturnNotAttached: return ENXIO;
	case kIOReturnBadArgument: return EINVAL;
	case kIOReturnAborted: return EINTR;
	case kIOReturnNotPermitted: case kIOReturnNotPrivileged: return EPERM;
	default: return EIO;
	}
}

static int
uc_open(oneios_camera_reader *r)
{
	io_service_t service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleH9CamIn"));
	io_connect_t connect = 0;
	kern_return_t k;

	if (!service) {
		return -ENOENT;
	}
	k = IOServiceOpen(service, mach_task_self(), 0, &connect);
	IOObjectRelease(service);
	if (k != KERN_SUCCESS) {
		return -(uc_errno(k) == EIO ? EPERM : uc_errno(k));
	}
	r->connect = connect;
	return 0;
}
#endif

int
oneios_camera_reader_open(oneios_camera_reader *r, const char *path)
{
	memset(r, 0, sizeof(*r));
	r->scratch_bytes = ONEIOS_CAMERA_HEADER_META_BYTES + MAX_WIDTH * MAX_HEIGHT * 3 / 2;
	r->scratch = malloc(r->scratch_bytes);
	if (!r->scratch) {
		return -ENOMEM;
	}
	r->fd = -1;
#ifdef ONEIOS_CAMERA_IOKIT
	if (path == NULL && uc_open(r) == 0) {
		return 0;
	}
#endif
	r->fd = open(path ? path : ONEIOS_CAMERA_NODE_PATH, O_RDWR | O_CLOEXEC);
	if (r->fd < 0) {
		int e = errno;

		free(r->scratch);
		r->scratch = NULL;
		return -e;
	}
	return 0;
}

void
oneios_camera_reader_close(oneios_camera_reader *r)
{
	if (r->scratch) {
#ifdef ONEIOS_CAMERA_IOKIT
		if (r->connect) {
			if (r->map) {
				IOConnectUnmapMemory64(r->connect, 0, mach_task_self(), (mach_vm_address_t)(uintptr_t)r->map);
			}
			IOServiceClose(r->connect);     /* the kernel stops the camera */
		}
#endif
		if (r->fd >= 0) {
			close(r->fd);           /* the kernel stops the camera */
		}
		if (r->scratch_wired) {
			(void)munlock(r->scratch, r->scratch_wired);   /* a freed block may stay in malloc's cache */
		}
		free(r->scratch);
	}
	memset(r, 0, sizeof(*r));
	r->fd = -1;
}

static int
command_d(oneios_camera_reader *r, uint32_t what, uint32_t a, uint32_t b, uint32_t c, uint32_t d)
{
	struct oneios_camera_command cmd = { .command = what, .a = a, .b = b, .c = c, .d = d };
	ssize_t n;

#ifdef ONEIOS_CAMERA_IOKIT
	if (r->connect) {
		return -uc_errno(IOConnectCallStructMethod(r->connect, 1, &cmd, sizeof(cmd), NULL, NULL));
	}
#endif
	n = write(r->fd, &cmd, sizeof(cmd));

	return n == (ssize_t)sizeof(cmd) ? 0 : n < 0 ? -errno : -EIO;
}

static int
command(oneios_camera_reader *r, uint32_t what, uint32_t a, uint32_t b, uint32_t c)
{
	return command_d(r, what, a, b, c, 0);
}

int
oneios_camera_reader_select(oneios_camera_reader *r, uint32_t sensor, uint32_t width, uint32_t height, uint32_t fps)
{
	return oneios_camera_reader_select_still(r, sensor, width, height, fps, 0, 0);
}

int
oneios_camera_reader_select_still(oneios_camera_reader *r, uint32_t sensor, uint32_t width, uint32_t height, uint32_t fps,
    uint32_t still_w, uint32_t still_h)
{
	uint32_t d = 0;
	int e;

	if (still_w != 0 || still_h != 0) {
		if (still_w < 16 || still_h < 16 || still_w > OC_MAX_WIDTH || still_h > OC_MAX_HEIGHT || (still_w & 1) ||
		    (still_h & 1)) {
			return -EINVAL;
		}
		d = still_w << 16 | still_h;
	}
	e = command(r, ONEIOS_CAMERA_SENSOR, sensor, 0, 0);
	if (e) {
		return e;
	}
	e = command_d(r, ONEIOS_CAMERA_FORMAT, width, height, fps, d);
	if (e == -EINVAL && (width > OC_LEGACY_WIDTH || height > OC_LEGACY_HEIGHT)) {
		/* a kernel from before 2026-12-10 takes 1920x1080 at most: the same shape within it */
		oc_fit(&width, &height, OC_FRAME_BYTES_LEGACY);
		e = command(r, ONEIOS_CAMERA_FORMAT, width, height, fps);
	}
	if (e == 0 && r->meta_state == 0) {
		/* the frames' capture results, once a session (an older kernel refuses the command: none come) */
		r->meta_state = command(r, ONEIOS_CAMERA_META, ONEIOS_CAMERA_META_VERSION, 0, 0) == 0 ? 1 : -1;
	}
	return e;
}

/* A control command's value as the kernel takes it: the torch level up to 1000, the zoom ratio within its range. */
static uint32_t
control_value(uint32_t what, uint32_t value)
{
	if (what == ONEIOS_CAMERA_TORCH) {
		return value > 1000u ? 1000u : value;
	}
	if (value < ONEIOS_CAMERA_ZOOM_MIN) {
		return ONEIOS_CAMERA_ZOOM_MIN;
	}
	return value > ONEIOS_CAMERA_ZOOM_MAX ? ONEIOS_CAMERA_ZOOM_MAX : value;
}

int
oneios_camera_reader_set_torch(oneios_camera_reader *r, uint32_t role, uint32_t level_milli)
{
	return command(r, ONEIOS_CAMERA_TORCH, role, control_value(ONEIOS_CAMERA_TORCH, level_milli), 0);
}

int
oneios_camera_reader_set_zoom(oneios_camera_reader *r, uint32_t role, uint32_t ratio_milli)
{
	return command(r, ONEIOS_CAMERA_ZOOM, role, control_value(ONEIOS_CAMERA_ZOOM, ratio_milli), 0);
}

int
oneios_camera_reader_second(oneios_camera_reader *r, uint32_t role, uint32_t width, uint32_t height, uint32_t fps)
{
	int e = command_d(r, ONEIOS_CAMERA_SECOND, role, width, height, fps);

	if (role == 0 || e != 0) {
		r->second = 0;
	} else if (r->second != role) {
		r->second = role;
		r->second_frames = r->second_missed = r->second_last_sequence = 0;
	}
	return e;
}

int
oneios_camera_reader_still(oneios_camera_reader *r, uint32_t role, int32_t bias_milli, uint32_t tag)
{
	if (bias_milli < ONEIOS_CAMERA_EXPOSURE_MIN || bias_milli > ONEIOS_CAMERA_EXPOSURE_MAX || tag == 0 ||
	    tag > ONEIOS_CAMERA_STILL_TAG_MAX) {
		return -EINVAL;
	}
	int e = command(r, ONEIOS_CAMERA_STILL, role, (uint32_t)bias_milli, tag);

	if (e == 0) {
		/* the still is larger than the preview's room: the copy asks the whole scratch until it is read */
		r->still_pending = 1;
		r->still_waited = 0;
	}
	return e;
}

size_t
oneios_camera_reader_copy_asked(const oneios_camera_reader *r)
{
	return r->room != 0 && r->still_pending == 0 ? r->room : r->scratch_bytes;
}

/* One command through a client of its own (oneios_camera_control_transient, oneios_camera_exposure_transient). */
static int
transient(uint32_t what, uint32_t a, uint32_t b, uint32_t c, int iokit_only)
{
	oneios_camera_reader tmp;
	int e;

	memset(&tmp, 0, sizeof(tmp));          /* no frame buffer: only command() is used */
	tmp.fd = -1;
#ifdef ONEIOS_CAMERA_IOKIT
	if (uc_open(&tmp) == 0) {
		e = command(&tmp, what, a, b, c);
		IOServiceClose(tmp.connect);    /* never opened the session: nothing stops */
		return e;
	}
#endif
	if (iokit_only) {
		return -EBUSY;
	}
	tmp.fd = open(ONEIOS_CAMERA_NODE_PATH, O_RDWR | O_CLOEXEC);
	if (tmp.fd < 0) {
		return -errno;
	}
	e = command(&tmp, what, a, b, c);
	close(tmp.fd);
	return e;
}

int
oneios_camera_control_transient(uint32_t what, uint32_t role, uint32_t value, int iokit_only)
{
	if (what != ONEIOS_CAMERA_TORCH && what != ONEIOS_CAMERA_ZOOM) {
		return -EINVAL;
	}
	return transient(what, role, control_value(what, value), 0, iokit_only);
}

int
oneios_camera_exposure_transient(uint32_t role, int32_t bias_milli, uint32_t frames, int iokit_only)
{
	if (bias_milli < ONEIOS_CAMERA_EXPOSURE_MIN || bias_milli > ONEIOS_CAMERA_EXPOSURE_MAX || frames == 0 ||
	    frames > ONEIOS_CAMERA_EXPOSURE_FRAMES_MAX) {
		return -EINVAL;
	}
	return transient(ONEIOS_CAMERA_EXPOSURE, role, (uint32_t)bias_milli, frames, iokit_only);
}

unsigned
oneios_camera_reader_cameras(oneios_camera_reader *r, struct oc_camera *out, unsigned max)
{
#ifdef ONEIOS_CAMERA_IOKIT
	if (r->connect) {
		struct uc_info info;
		size_t size = sizeof(info);
		unsigned n;

		memset(&info, 0, sizeof(info));
		if (IOConnectCallStructMethod(r->connect, 0, NULL, 0, &info, &size) != KERN_SUCCESS || size < 8) {
			return 0;
		}
		n = info.count < max ? info.count : max;
		n = n < OC_MAX_CAMERAS ? n : OC_MAX_CAMERAS;
		memcpy(out, info.cameras, n * sizeof(out[0]));
		return n;
	}
#endif
	(void)r;
	(void)out;
	(void)max;
	return 0;
}

int
oneios_camera_header_check(const struct oneios_camera_frame *h, size_t got)
{
	if (got < sizeof(*h) || memcmp(h->magic, ONEIOS_CAMERA_MAGIC, 8) != 0 ||
	    (h->header_bytes != sizeof(*h) && h->header_bytes != ONEIOS_CAMERA_HEADER_META_BYTES) || got < h->header_bytes) {
		return -EPROTO;
	}
	if (h->format != ONEIOS_CAMERA_NV12 || h->width < 2 || h->height < 2 || (h->width & 1) || (h->height & 1) ||
	    h->width > MAX_WIDTH || h->height > MAX_HEIGHT || h->stride < h->width || h->stride > MAX_WIDTH) {
		return -EPROTO;
	}
	/* The last chroma row may end at the picture's width, not the stride. */
	if (got - h->header_bytes < (size_t)h->stride * (h->height * 3 / 2 - 1) + h->width) {
		return -EPROTO;
	}
	return 0;
}

/* The capture result after a good header of header_bytes 192 at `after` (else none known). */
static void
reader_meta(oneios_camera_reader *r, const struct oneios_camera_frame *header, const void *after)
{
	memset(&r->meta, 0, sizeof(r->meta));
	if (header->header_bytes == ONEIOS_CAMERA_HEADER_META_BYTES && after != NULL) {
		memcpy(&r->meta, after, sizeof(r->meta));
		if (r->meta.magic != ONEIOS_CAMERA_META_MAGIC) {
			memset(&r->meta, 0, sizeof(r->meta));
		}
		r->meta.known &= ONEIOS_CAMERA_META_ALL;
	}
}

const struct oneios_camera_meta *
oneios_camera_reader_meta(const oneios_camera_reader *r)
{
	return &r->meta;
}

/* The count of frames read and missed, from a good header. A still (header->still) is a frame of its own lane, with its
 * own sequence: not counted. */
static void
reader_count(oneios_camera_reader *r, const struct oneios_camera_frame *header)
{
	if (header->still != 0) {
		r->stills++;
		r->still_pending = 0;
		return;
	}
	if (r->second != 0 && header->sensor == r->second) {
		/* the second camera's frame (oneios_camera_reader_second): its own sequence, its own counts */
		if (r->second_frames && header->sequence > r->second_last_sequence + 1) {
			r->second_missed += header->sequence - r->second_last_sequence - 1;
		}
		r->second_last_sequence = header->sequence;
		r->second_frames++;
		return;
	}
	if (r->still_pending != 0 && ++r->still_waited > ONEIOS_CAMERA_READER_STILL_FRAMES) {
		r->still_pending = 0;   /* it never came: the preview's room again */
	}
	if (r->frames && header->sequence > r->last_sequence + 1) {
		r->missed += header->sequence - r->last_sequence - 1;
	}
	r->last_sequence = header->sequence;
	r->frames++;
}

#ifdef __APPLE__
#include <mach/mach.h>

int
oneios_camera_reader_map_check(const void *at, size_t bytes, int *prot)
{
	const uintptr_t ends[2] = { (uintptr_t)at, (uintptr_t)at + (bytes ? bytes - 1 : 0) };
	unsigned i;

	*prot = -1;
	for (i = 0; i < 2; i++) {
		uint8_t byte = 0;
		vm_size_t got = 0;
		kern_return_t k = vm_read_overwrite(mach_task_self(), (vm_address_t)ends[i], 1, (vm_address_t)&byte, &got);

		if (k != KERN_SUCCESS || got != 1) {
			vm_address_t region = (vm_address_t)ends[i];
			vm_size_t size = 0;
			vm_region_basic_info_data_64_t info;
			mach_msg_type_number_t count = VM_REGION_BASIC_INFO_COUNT_64;
			mach_port_t object = MACH_PORT_NULL;

			if (vm_region_64(mach_task_self(), &region, &size, VM_REGION_BASIC_INFO_64, (vm_region_info_t)&info, &count,
			    &object) == KERN_SUCCESS) {
				if (region <= (vm_address_t)ends[i]) {
					*prot = (int)info.protection;
				}
				if (object != MACH_PORT_NULL) {
					mach_port_deallocate(mach_task_self(), object);
				}
			}
			return k != KERN_SUCCESS ? (int)k : KERN_FAILURE;
		}
	}
	return 0;
}
#endif

#ifdef ONEIOS_CAMERA_IOKIT
/* The map is given back and the copy read from now on: a part of it could not be read (map_check). */
static int
map_unreadable(oneios_camera_reader *r, int error, int prot)
{
	IOConnectUnmapMemory64(r->connect, 0, mach_task_self(), (mach_vm_address_t)(uintptr_t)r->map);
	r->map = NULL;
	r->map_bytes = 0;
	r->map_wired = 0;
	r->map_unreadable = 1;
	r->map_error = error;
	r->map_prot = prot;
	return -ENOTSUP;
}

/*
 * READ_MAPPED: the header, and the picture where it lies in the frame buffers the kernel mapped read-only into this
 * process (the buffer stays ours until the next read). -ENOTSUP when the kernel has no such read or mapping.
 */
static int
mapped_next(oneios_camera_reader *r, struct oneios_camera_frame *header, const uint8_t **picture, uint64_t nowait)
{
	uint64_t out[3] = { 0, 0, 0 };
	uint32_t outputs = 3;
	struct {
		struct oneios_camera_frame header;
		struct oneios_camera_meta meta;
	} got;                          /* the capture result after the header when ONEIOS_CAMERA_META was taken */
	size_t size = r->meta_state > 0 ? sizeof(got) : sizeof(got.header);
	kern_return_t k;
	int e, prot = -1;
	unsigned i;

	if (!r->map) {
		mach_vm_address_t at = 0;
		mach_vm_size_t bytes = 0;

		k = IOConnectMapMemory64(r->connect, 0, mach_task_self(), &at, &bytes, kIOMapAnywhere | kIOMapReadOnly);
		if (k != KERN_SUCCESS || at == 0 || bytes == 0) {
			r->map_error = k != KERN_SUCCESS ? (int)k : -1;
			return -ENOTSUP;
		}
		r->map = (const uint8_t *)(uintptr_t)at;
		r->map_bytes = (size_t)bytes;
		if ((e = oneios_camera_reader_map_check(r->map, r->map_bytes, &prot)) != 0) {
			return map_unreadable(r, e, prot);
		}
		r->mapped = 1;
		if (r->wire_map) {
			r->map_wired = mlock(r->map, r->map_bytes) == 0 ? 1 : -errno;
		}
	}
	do {
		k = IOConnectCallMethod(r->connect, 3, &nowait, 1, NULL, 0, out, &outputs, &got, &size);
	} while (k == kIOReturnAborted);
	if (k == kIOReturnUnsupported) {
		return -ENOTSUP;
	}
	if (k != KERN_SUCCESS) {
		return -uc_errno(k);
	}
	if (outputs < 3 || size < sizeof(*header) || out[1] > r->map_bytes || out[2] > r->map_bytes - out[1]) {
		return -EPROTO;
	}
	*header = got.header;
	if (header->header_bytes > size) {
		return -EPROTO;
	}
	if ((e = oneios_camera_header_check(header, header->header_bytes + (size_t)out[2])) != 0) {
		return e;
	}
	/* a picture at a place of the map not read before: its ends through the kernel first (the frame is lost if they
	 * cannot be read: the next comes by the copy) */
	for (i = 0; i < sizeof(r->map_checked) / sizeof(r->map_checked[0]) && r->map_checked[i] != (size_t)out[1]; i++) {
		if (r->map_checked[i] == 0) {
			if (out[2] != 0 && (e = oneios_camera_reader_map_check(r->map + out[1], (size_t)out[2], &prot)) != 0) {
				return map_unreadable(r, e, prot);
			}
			r->map_checked[i] = (size_t)out[1];
			break;
		}
	}
	reader_meta(r, header, header->header_bytes > sizeof(*header) ? (const void *)&got.meta : NULL);
	reader_count(r, header);
	*picture = r->map + out[1];
	return 0;
}

/* The copy's frame is good in its header but shorter than its picture: the room asked was too small. */
static bool
copy_cut(const uint8_t *scratch, size_t given)
{
	struct oneios_camera_frame h;

	memcpy(&h, scratch, sizeof(h));
	return oneios_camera_header_check(&h, SIZE_MAX) == 0 && oneios_camera_header_check(&h, given) != 0;
}

/* Frames smaller than the room asked, in a row, before the room shrinks to them (a photograph's larger frames come and
 * go: the room stays large while they do). */
#define ROOM_SHRINK_FRAMES 30u

/* After a good copy: the room the next read asks (this frame's size, rounded up to a page), wired with wire_map. */
static void
copy_room(oneios_camera_reader *r, const uint8_t *scratch)
{
	struct oneios_camera_frame h;
	size_t page = (size_t)getpagesize(), need;

	memcpy(&h, scratch, sizeof(h));
	need = h.header_bytes + (size_t)h.stride * h.height * 3 / 2;
	need = (need + page - 1) / page * page;
	if (need > r->scratch_bytes) {
		need = r->scratch_bytes;
	}
	if (need >= r->room) {
		r->room_over = 0;
	}
	if (need == r->room || (need < r->room && ++r->room_over < ROOM_SHRINK_FRAMES)) {
		return;
	}
	r->room_over = 0;
	r->room = need;
	if (!r->wire_map) {
		return;
	}
	if (r->scratch_wired) {
		(void)munlock(r->scratch, r->scratch_wired);
		r->scratch_wired = 0;
	}
	if (mlock(r->scratch, need) == 0) {
		r->scratch_wired = need;
		r->scratch_wire_error = 0;
	} else {
		r->scratch_wire_error = -errno;
	}
}
#endif

static int
reader_next(oneios_camera_reader *r, struct oneios_camera_frame *header, const uint8_t **picture, uint64_t nowait)
{
	ssize_t n;
	int e;

	(void)nowait;            /* the node's read() waits */

#ifdef ONEIOS_CAMERA_IOKIT
	if (r->connect && r->mapped >= 0) {
		e = mapped_next(r, header, picture, nowait);
		if (e != -ENOTSUP) {
			return e;
		}
		r->mapped = -1;         /* a kernel without READ_MAPPED: the copy, from now on */
	}
	if (r->connect) {
		uint64_t given = 0;
		uint32_t outputs = 1;
		size_t asked = oneios_camera_reader_copy_asked(r), room;
		kern_return_t k;

		for (;;) {
			room = asked;
			do {
				k = IOConnectCallMethod(r->connect, 2, &nowait, 1, NULL, 0, &given, &outputs, r->scratch, &room);
			} while (k == kIOReturnAborted);
			if (k != KERN_SUCCESS) {
				return -uc_errno(k);
			}
			/* a frame larger than the room asked came cut: the next one is read with the whole scratch */
			if (asked < r->scratch_bytes && given >= sizeof(*header) && copy_cut(r->scratch, (size_t)given)) {
				struct oneios_camera_frame cut;

				/* the kernel gave this frame once: a cut still is lost (the hub falls back for it) */
				memcpy(&cut, r->scratch, sizeof(cut));
				if (cut.still != 0) {
					r->stills_cut++;
				}
				asked = r->scratch_bytes;
				r->regrown++;
				continue;
			}
			break;
		}
		n = (ssize_t)given;
		if (n >= (ssize_t)sizeof(*header) && oneios_camera_header_check((const void *)r->scratch, (size_t)n) == 0) {
			copy_room(r, (const void *)r->scratch);
		}
	} else
#endif
	do {
		n = read(r->fd, r->scratch, r->scratch_bytes);
	} while (n < 0 && errno == EINTR);
	if (n < 0) {
		return -errno;
	}
	if (n == 0) {
		return -EAGAIN;
	}
	memcpy(header, r->scratch, (size_t)n < sizeof(*header) ? (size_t)n : sizeof(*header));
	if ((e = oneios_camera_header_check(header, (size_t)n)) != 0) {
		return e;
	}
	reader_meta(r, header, r->scratch + sizeof(*header));
	reader_count(r, header);
	*picture = r->scratch + header->header_bytes;
	return 0;
}

int
oneios_camera_reader_next(oneios_camera_reader *r, struct oneios_camera_frame *header, const uint8_t **picture)
{
	return reader_next(r, header, picture, 0);
}

int
oneios_camera_reader_next_nowait(oneios_camera_reader *r, struct oneios_camera_frame *header, const uint8_t **picture)
{
	return reader_next(r, header, picture, 1);
}

static uint64_t
wait_now_ns(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

static void *
wait_worker(void *arg)
{
	struct oneios_camera_reader_wait *w = arg;

#ifdef __APPLE__
	pthread_setname_np("oneios-camera-read");
	(void)pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);     /* the hub's own class: it waits for this */
#endif
	pthread_mutex_lock(&w->lock);
	for (;;) {
		struct oneios_camera_frame h;
		const uint8_t *picture = NULL;
		int e;

		while (!w->quit && !(w->asked && !w->ready)) {
			pthread_cond_wait(&w->ask, &w->lock);
		}
		if (w->quit) {
			break;
		}
		pthread_mutex_unlock(&w->lock);
		memset(&h, 0, sizeof(h));
		e = oneios_camera_reader_next(w->r, &h, &picture);
		pthread_mutex_lock(&w->lock);
		w->header = h, w->picture = picture, w->e = e;
		w->ready = true;
		pthread_cond_signal(&w->done);
	}
	pthread_mutex_unlock(&w->lock);
	return NULL;
}

bool
oneios_camera_reader_wait_ask(struct oneios_camera_reader_wait *w, oneios_camera_reader *r, bool *fresh)
{
	*fresh = false;
	if (!w->started) {
		pthread_mutex_init(&w->lock, NULL);
		pthread_cond_init(&w->ask, NULL);
		pthread_cond_init(&w->done, NULL);
		w->r = r;
		w->quit = w->asked = w->ready = w->out = false;
		if (pthread_create(&w->thread, NULL, wait_worker, w) != 0) {
			pthread_cond_destroy(&w->done);
			pthread_cond_destroy(&w->ask);
			pthread_mutex_destroy(&w->lock);
			return false;
		}
		w->started = true;
	}
	if (!w->out) {
		pthread_mutex_lock(&w->lock);
		w->asked = true;
		pthread_cond_signal(&w->ask);
		pthread_mutex_unlock(&w->lock);
		w->out = true;
		*fresh = true;
	}
	return true;
}

bool
oneios_camera_reader_wait_take(struct oneios_camera_reader_wait *w, uint64_t wait_ns, struct oneios_camera_frame *header,
    const uint8_t **picture, int *e)
{
	uint64_t from = wait_ns != ONEIOS_CAMERA_READER_WAIT_EVER ? wait_now_ns() : 0;
	bool got;

	if (!w->started || !w->out) {
		return false;
	}
	pthread_mutex_lock(&w->lock);
	while (!w->ready) {
		if (wait_ns == ONEIOS_CAMERA_READER_WAIT_EVER) {
			pthread_cond_wait(&w->done, &w->lock);
		} else {
			uint64_t passed = wait_now_ns() - from, left;
			struct timespec ts;

			if (passed >= wait_ns) {
				break;
			}
			left = wait_ns - passed;
#ifdef __APPLE__
			ts = (struct timespec){ (time_t)(left / 1000000000ull), (long)(left % 1000000000ull) };
			(void)pthread_cond_timedwait_relative_np(&w->done, &w->lock, &ts);
#else
			clock_gettime(CLOCK_REALTIME, &ts);     /* the host test's: the condition's clock */
			left += (uint64_t)ts.tv_nsec;
			ts.tv_sec += (time_t)(left / 1000000000ull), ts.tv_nsec = (long)(left % 1000000000ull);
			(void)pthread_cond_timedwait(&w->done, &w->lock, &ts);
#endif
		}
	}
	got = w->ready;
	if (got) {
		*header = w->header, *picture = w->picture, *e = w->e;
		w->ready = false;
		w->asked = false;
	}
	pthread_mutex_unlock(&w->lock);
	if (got) {
		w->out = false;
	}
	return got;
}

void
oneios_camera_reader_wait_join(struct oneios_camera_reader_wait *w)
{
	if (!w->started || !w->out) {
		return;
	}
	pthread_mutex_lock(&w->lock);
	while (!w->ready) {
		pthread_cond_wait(&w->done, &w->lock);
	}
	pthread_mutex_unlock(&w->lock);
}

void
oneios_camera_reader_wait_stop(struct oneios_camera_reader_wait *w)
{
	if (!w->started) {
		return;
	}
	oneios_camera_reader_wait_join(w);
	pthread_mutex_lock(&w->lock);
	w->quit = true;
	pthread_cond_signal(&w->ask);
	pthread_mutex_unlock(&w->lock);
	(void)pthread_join(w->thread, NULL);
	pthread_cond_destroy(&w->done);
	pthread_cond_destroy(&w->ask);
	pthread_mutex_destroy(&w->lock);
	w->started = false, w->out = false;
}

int
oneios_camera_copy_planes(const struct oneios_camera_frame *h, const uint8_t *picture, uint8_t *y, size_t y_stride, uint8_t *cbcr,
    size_t cbcr_stride, uint32_t width, uint32_t height)
{
	if (h->width != width || h->height != height || y_stride < width || cbcr_stride < width) {
		return -EINVAL;
	}
	for (uint32_t row = 0; row < height; row++) {
		memcpy(y + row * y_stride, picture + (size_t)row * h->stride, width);
	}
	const uint8_t *chroma = picture + (size_t)h->stride * height;

	for (uint32_t row = 0; row < height / 2; row++) {
		memcpy(cbcr + row * cbcr_stride, chroma + (size_t)row * h->stride, width);
	}
	return 0;
}
