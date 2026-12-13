/*
 * SPDX-License-Identifier: MIT
 *
 * The reader of the kernel's camera for the capture plug-in: the user client of AppleH9CamIn when built with
 * ONEIOS_CAMERA_IOKIT (the iOS build: cameracaptured's sandbox lets it open that user client), else
 * /dev/oneios-camera (drivers/camera/oneios_camera_abi.h). Both give the same frame:
 * selects a camera and a picture size, and reads one frame straight into the two planes of the
 * caller's pixel buffer (an IOSurface's, with its own bytes per row). Plain C: the host test runs it
 * against a file that stands in for the node.
 */
#ifndef ONEIOS_CAMERA_READER_H
#define ONEIOS_CAMERA_READER_H

#include <pthread.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "oneios_camera_abi.h"

/* Torch control command (a = role [0 = rear wide], b = level in 0..=1000 milli-units, 0 = off). */
#ifndef ONEIOS_CAMERA_TORCH
#define ONEIOS_CAMERA_TORCH 7u
#endif
/* Zoom command (a = role [0 = the selected camera], b = ratio x1000, 100..100000; 1000 = 1x). */
#ifndef ONEIOS_CAMERA_ZOOM
#define ONEIOS_CAMERA_ZOOM 8u
#endif
#ifndef ONEIOS_CAMERA_ZOOM_MIN
#define ONEIOS_CAMERA_ZOOM_MIN 100u
#define ONEIOS_CAMERA_ZOOM_MAX 100000u
#endif

typedef struct {
	int fd;                         /* the node, or -1 */
	unsigned connect;               /* the user client (io_connect_t), or 0 */
	uint8_t *scratch;               /* one frame as the node gives it: header, then the picture */
	size_t scratch_bytes;
	uint64_t last_sequence;
	uint64_t frames, missed;        /* read; made by the camera and never read (gaps in the sequence) */
	uint64_t stills;                /* stills read (ONEIOS_CAMERA_STILL; not in frames or missed) */
	/* the second camera (oneios_camera_reader_second): its role (0: none), its frames read and missed, by its own sequence */
	uint32_t second;
	uint64_t second_last_sequence, second_frames, second_missed;
	const uint8_t *map;             /* the kernel's frame buffers, mapped read-only (user client memory 0), or NULL */
	size_t map_bytes;
	int mapped;                     /* 0 not tried yet, 1 reading without a copy, -1 an older kernel: the copy */
	/*
	 * Set by the caller after open: the frame buffers' mapping is wired (mlock) when it is made, so its pages keep their
	 * mappings in the task (hosted XNU drops a page's mapping when the pageout clears its referenced bit, and the next
	 * read of it faults again, about 30 us a 16 KiB page). map_wired: 0 not asked or not mapped yet, 1 wired, -errno.
	 */
	int wire_map;
	int map_wired;
	/*
	 * The copy (selector 2, when the frame buffers cannot be mapped). zm37 (2026-12-10): the map was refused (the hub's
	 * line: "frame buffers not mapped"), so every frame came through the copy, which asked the kernel for the whole
	 * scratch (18.9 MB); the kernel prepares (wires) the caller's buffer for each read and lets it go after
	 * (OneiOSCameraService.cpp, selector 2): 1,152 pages a frame for a 4 MB picture. room: the bytes asked, the last
	 * frame's size rounded up to a page (0: the whole scratch; a larger frame is read again with the whole scratch).
	 * With wire_map the asked part of the scratch is wired too (scratch_wired bytes, or -errno in scratch_wire_error),
	 * so the pageout cannot take its pages between frames. map_error: the kern_return_t of the refused map (0: not
	 * refused). regrown: reads done again with the whole scratch after a larger frame.
	 */
	size_t room;
	size_t scratch_wired;
	int scratch_wire_error;
	int map_error;
	/*
	 * A map the kernel gave and this process cannot read (2026-12-11, zm119: the first kernel whose map came back good
	 * gave a physical range no read of which could be served; the first byte of the first picture, an in-bounds
	 * `ldrb`, was EXC_BAD_ACCESS KERN_PROTECTION_FAILURE, and cameracaptured died at each of the boot's 16 camera
	 * starts). The map's ends, and each picture's ends the first time a frame lies at a new place of it, are read
	 * through the kernel first (oneios_camera_reader_map_check: an error there is a return value, not a fault). A
	 * failed check unmaps the buffers and the copy is read from then on: map_unreadable 1, map_error the read's
	 * kern_return_t, map_prot the protection of the region at the failed byte (-1: no region there).
	 */
	int map_unreadable;
	int map_prot;
	size_t map_checked[8];          /* the picture offsets already checked (0: free) */
	uint64_t regrown;
	unsigned room_over;              /* frames in a row smaller than room (copy_room) */
	/*
	 * A still asked (oneios_camera_reader_still) and not read yet (2026-12-11, zm71-zm73: every still the host sent
	 * was lost): the copy asks the whole scratch while one is pending, since the kernel hands a frame once and a still
	 * (18.7 MB at 4080x3060) cut by a room of the preview's size (4 MB) cannot be read again. still_waited: the
	 * stream's frames read since (the wait ends after ONEIOS_CAMERA_READER_STILL_FRAMES). stills_cut: stills that came
	 * cut all the same (lost: 0 is the proof of the fix).
	 */
	unsigned still_pending, still_waited;
	uint64_t stills_cut;
	/*
	 * The frame's capture result (2026-12-11, ONEIOS_CAMERA_META): asked once at the first select (meta_state 1; -1 an
	 * older kernel refused it: none comes), then each header is followed by it. meta: the last frame read's (known 0:
	 * none for it).
	 */
	int meta_state;
	struct oneios_camera_meta meta;
} oneios_camera_reader;

/* The stream's frames a still asked may take before the copy asks the preview's room again (above the hub's own wait,
 * OCF_STILL_LANE_WAIT). */
#define ONEIOS_CAMERA_READER_STILL_FRAMES 120u
/* The bytes the copy asks of the kernel for the next frame: the room, or the whole scratch (no room yet, or a still
 * pending). */
size_t oneios_camera_reader_copy_asked(const oneios_camera_reader *r);
#ifdef __APPLE__
/*
 * Whether the first and the last byte of [at, at + bytes) can be read by this task, asked of the kernel
 * (vm_read_overwrite of one byte each: a page that cannot be served is an error returned, not a fault taken). 0, or
 * the failed read's kern_return_t with *prot the protection of the region at that byte (-1: no region).
 */
int oneios_camera_reader_map_check(const void *at, size_t bytes, int *prot);
#endif

/*
 * Opens the camera: `path` a node or a file that stands in for one; NULL: AppleH9CamIn's user client (iOS build),
 * then ONEIOS_CAMERA_DEVICE. 0, or -errno (-EBUSY: another client has the camera).
 */
int  oneios_camera_reader_open(oneios_camera_reader *r, const char *path);
void oneios_camera_reader_close(oneios_camera_reader *r);
/* Which camera (ONEIOS_CAMERA_WIDE ...) and what picture (up to OC_MAX_WIDTH x OC_MAX_HEIGHT; a kernel from before
 * 2026-12-10 is asked the same shape within 1920x1080); fps 0 = 30. The camera starts with the next read. */
int  oneios_camera_reader_select(oneios_camera_reader *r, uint32_t sensor, uint32_t width, uint32_t height, uint32_t fps);
/*
 * The same with a still stream beside it (2026-12-10, a photograph beside the preview): STILL_W x STILL_H (even, 16 up,
 * at most OC_MAX_WIDTH x OC_MAX_HEIGHT; 0 x 0: none) goes in FORMAT's d. The host configures it when it can (a kernel
 * or host without still streams takes the stream alone: oneios_camera_reader_still then says so). -EINVAL for a size
 * outside those.
 */
int  oneios_camera_reader_select_still(oneios_camera_reader *r, uint32_t sensor, uint32_t width, uint32_t height, uint32_t fps,
    uint32_t still_w, uint32_t still_h);
/*
 * Asks one picture of the still stream (ONEIOS_CAMERA_STILL) of ROLE's running stream (0: the selected camera) at
 * BIAS_MILLI milli-EV (0: the AE's own), tagged TAG (1..ONEIOS_CAMERA_STILL_TAG_MAX): a later read gives it, its header's
 * still ONEIOS_CAMERA_STILL_FRAME | TAG, while the stream goes on. -EINVAL outside the ranges or from an older kernel;
 * the host's -ENOTSUP (no still stream) and -EAGAIN (no stream of the role).
 */
int  oneios_camera_reader_still(oneios_camera_reader *r, uint32_t role, int32_t bias_milli, uint32_t tag);
/* Sets the rear camera torch / flashlight level (0 = off, 1..=1000 = on; role 0 = default rear wide). */
int  oneios_camera_reader_set_torch(oneios_camera_reader *r, uint32_t role, uint32_t level_milli);
/*
 * Sets the zoom ratio, x1000 (1000 = 1x, 600 = 0.6x, 3000 = 3x), clamped to ONEIOS_CAMERA_ZOOM_MIN..MAX. role: the
 * camera (ONEIOS_CAMERA_WIDE ...), 0 = the one the kernel's session selected (else the host's running or last one).
 * The host keeps it per role: a running stream of that camera follows at once without a restart (on a logical rear
 * camera the phone's HAL switches lenses itself), and the next start of it begins there; the host clamps it to the
 * camera's own range. 0, or -errno (-EINVAL from a kernel without the command).
 */
int  oneios_camera_reader_set_zoom(oneios_camera_reader *r, uint32_t role, uint32_t ratio_milli);
/*
 * Two cameras at once (ONEIOS_CAMERA_SECOND, a multi-camera session): starts ROLE (ONEIOS_CAMERA_FRONT, beside a
 * selection of ONEIOS_CAMERA_WIDE) as a second camera at width x height and fps, or with ROLE 0 stops it. Its frames
 * come through the same reads as the selected camera's, header.sensor = ROLE; they are counted apart (second_frames,
 * second_missed). 0: asked (a second camera that does not start gives no frame); -ENOTSUP from a host or phone
 * without it, -EINVAL from an older kernel or for another pair, -EBUSY beside a selection too large or fast.
 */
int  oneios_camera_reader_second(oneios_camera_reader *r, uint32_t role, uint32_t width, uint32_t height, uint32_t fps);
/*
 * Sends one control command (ONEIOS_CAMERA_TORCH or ONEIOS_CAMERA_ZOOM, value clamped as by the setters above) through
 * a client of its own that is opened and closed around it, without a frame buffer: AppleH9CamIn's user client
 * (iOS build), which passes it to the host without taking the camera from whoever streams; else, unless
 * `iokit_only`, the node (which is exclusive: -EBUSY while another client has it). -EBUSY when `iokit_only` and
 * there is no user client; -EINVAL for another command.
 */
int  oneios_camera_control_transient(uint32_t command, uint32_t role, uint32_t value, int iokit_only);
/*
 * The same for ONEIOS_CAMERA_EXPOSURE (2026-12-10, Smart HDR's EV- frame): the next FRAMES frames (1..8) of ROLE's
 * running stream (0: the running camera) exposed at BIAS_MILLI milli-EV; each says it in its header's margin. -EINVAL
 * outside ONEIOS_CAMERA_EXPOSURE_MIN..MAX or the frames; the host's ENOTSUP (a back end that cannot) and EAGAIN (no
 * stream of the role) as negative errnos; an older kernel answers 0 and its frames say margin 0.
 */
int  oneios_camera_exposure_transient(uint32_t role, int32_t bias_milli, uint32_t frames, int iokit_only);
/*
 * Reads the newest frame (waits as the node does). 0 with *header and the picture at *picture, good until the next
 * call: in the kernel's frame buffer itself, mapped read-only, where the user client has READ_MAPPED (no copy; the
 * kernel keeps that buffer from the host until the next read), else in the reader's own memory. -EAGAIN when no frame
 * came in time; -errno.
 */
int  oneios_camera_reader_next(oneios_camera_reader *r, struct oneios_camera_frame *header, const uint8_t **picture);
/*
 * The same without waiting (2026-12-11, the cover of a lens change): -EAGAIN at once when no frame is there. The user
 * client's reads take it (selector 2 and 3's first input); the node's read() (the host test) waits as before.
 */
int  oneios_camera_reader_next_nowait(oneios_camera_reader *r, struct oneios_camera_frame *header, const uint8_t **picture);
/*
 * A read on a thread of its own (2026-12-12, camera-lens20: the cover of a lens change). The caller asks for the next
 * frame, then takes it within a time of its choice: the read itself waits in the kernel as oneios_camera_reader_next
 * does, on the thread, and its return wakes the caller at once, so the caller neither polls nor sleeps past a frame.
 * One caller thread; one read at a time. While a read is out (asked and not taken) the caller makes no other call on
 * the reader: oneios_camera_reader_wait_join first. Zero the struct before the first call.
 */
#define ONEIOS_CAMERA_READER_WAIT_EVER UINT64_MAX
struct oneios_camera_reader_wait {
	pthread_mutex_t lock;
	pthread_cond_t ask, done;
	pthread_t thread;
	bool started, quit;
	bool asked, ready;              /* under lock: a read is asked (or under way, or done and not taken); it is done */
	bool out;                       /* the caller's own: it asked a read and did not take it yet */
	oneios_camera_reader *r;
	struct oneios_camera_frame header;
	const uint8_t *picture;
	int e;
};
/* Asks for the next frame unless a read is out already (*fresh: asked by this call). The thread is made at the first
 * call; false when it cannot be (the caller reads itself). */
bool oneios_camera_reader_wait_ask(struct oneios_camera_reader_wait *w, oneios_camera_reader *r, bool *fresh);
/* Waits at most WAIT_NS (0: not at all; ONEIOS_CAMERA_READER_WAIT_EVER: until it is done) for the read asked. True
 * with what oneios_camera_reader_next gave (*e its result; the picture good until the next ask); false: still out. */
bool oneios_camera_reader_wait_take(struct oneios_camera_reader_wait *w, uint64_t wait_ns, struct oneios_camera_frame *header,
    const uint8_t **picture, int *e);
/* Waits until the read that is out, if any, is done; its result stays for the next take. */
void oneios_camera_reader_wait_join(struct oneios_camera_reader_wait *w);
/* The same, then the thread ends (before oneios_camera_reader_close). The struct can be used again. */
void oneios_camera_reader_wait_stop(struct oneios_camera_reader_wait *w);
/*
 * Copies a frame's picture into a two-plane 4:2:0 pixel buffer of the same size: luma rows to `y`
 * (y_stride bytes apart), CbCr rows to `cbcr`. 0, or -EINVAL when the sizes do not agree.
 */
int  oneios_camera_copy_planes(const struct oneios_camera_frame *header, const uint8_t *picture, uint8_t *y, size_t y_stride,
    uint8_t *cbcr, size_t cbcr_stride, uint32_t width, uint32_t height);
/*
 * The host's cameras (the kernel's list, struct oc_camera of drivers/camera/oneios_camera_proto.h): how many were
 * written to `out` (at most `max`); 0 when the reader is a node (the node has no such call) or the list is empty.
 */
struct oc_camera;
unsigned oneios_camera_reader_cameras(oneios_camera_reader *r, struct oc_camera *out, unsigned max);
/*
 * The capture result of the frame the last oneios_camera_reader_next gave (2026-12-11): the HAL's ISO, exposure,
 * aperture, focal length, AE, AF and AWB states and white balance gains, each with its bit in known (0: none came:
 * an older kernel or host, a back end that reads none, or the result had not come yet).
 */
const struct oneios_camera_meta *oneios_camera_reader_meta(const oneios_camera_reader *r);
/* 0 when the header describes a picture this reader can hand on (header_bytes 120, or 192 with the capture result after
 * it; `got` counts the header_bytes and the picture). */
int  oneios_camera_header_check(const struct oneios_camera_frame *header, size_t got);

#endif
