/*
 * SPDX-License-Identifier: MIT
 *
 * The Live Photo's intermediate JPEGs encoded off the staging node's queue (plain C, host-testable; OneiOSCamera.c
 * "The Live Photo's intermediate JPEGs on lanes"). A queue served by LANES workers, each with an encoder of its own:
 * the caller puts a job without waiting (refused when DEPTH jobs are queued or running), and takes back, also without
 * waiting, the result of the oldest job put once that one is done, so the results come back in the order the jobs
 * were put. The caller's thread so never waits for an encode (since camera-jpeg3, zm97: a frame the lanes have no room
 * for is left out by the caller instead), and up to LANES jobs are encoded at once, each by its own worker's encoder.
 */
#ifndef ONEIOS_CAMERA_LANES_H
#define ONEIOS_CAMERA_LANES_H

#include <stdbool.h>
#include <stdint.h>

#define OCL_MAX_LANES 3
#define OCL_MAX_DEPTH 6         /* jobs queued or running at most */
#define OCL_SLOTS     16        /* jobs put and not taken back yet (queued, running or done) at most */

struct ocl_ops {
	/* Encodes JOB with ENCODER on worker LANE's thread and gives up JOB; returns the result or NULL. */
	void *(*run)(void *ctx, unsigned lane, void *encoder, void *job);
	/* Lets go of a result that is never taken back (ocl_drain, ocl_destroy). */
	void (*drop)(void *ctx, void *result);
	/* Lets go of a job that is never run (queued at ocl_drain, ocl_destroy). */
	void (*discard)(void *ctx, void *job);
};

struct ocl_pipe;

/*
 * The lanes' scheduling tier (2026-12-11, zm112). UTILITY (camera-jpeg3 to camera-lens11): below every default-QoS
 * thread, so with the guest's 8 CPUs full (zm112: "all 800%", widgets and daemons starting beside the camera) an
 * encode took 257 ms to 7.5 s and the Live Photo movie had 9.59 fps. DEFAULT (the default now): beside the system's
 * ordinary work and still below the preview's (the hub is user-interactive, CMCapture's graph user-initiated or
 * above). USER_INITIATED (camera-jpeg1/2): beside the graph's own work.
 */
enum ocl_tier { OCL_TIER_UTILITY, OCL_TIER_DEFAULT, OCL_TIER_USER_INITIATED };
/* The tier's name for the lines ("utility", "default", "user-initiated"), or NULL for no tier. */
const char *ocl_tier_name(enum ocl_tier tier);

/*
 * A queue of LANES (1..OCL_MAX_LANES) workers, worker i with ENCODERS[i], taking at most DEPTH (LANES..OCL_MAX_DEPTH)
 * jobs queued or running; each worker a thread named NAME-i at the QoS of TIER (on Apple; worker_main). NULL on failure
 * (a TIER past OCL_TIER_USER_INITIATED included).
 */
struct ocl_pipe *ocl_create(unsigned lanes, unsigned depth, void *const *encoders, const struct ocl_ops *ops, void *ctx,
    const char *name, enum ocl_tier tier);

/* Puts JOB at the end of the queue; false (JOB not taken, still the caller's) when DEPTH jobs are queued or running. */
bool ocl_put(struct ocl_pipe *p, void *job);

/*
 * Takes back the result of the oldest job put when that one is done: true and *RESULT (NULL if its encode failed);
 * false when no job is put or the oldest is still queued or running. Never waits.
 */
bool ocl_get(struct ocl_pipe *p, void **result);

/*
 * Waits at most MAX_NS (UINT64_MAX: as long as it takes) until fewer than DEPTH jobs are queued or running; true then.
 * *WAITED_NS the time waited. One bounded wait on the queue's condition variable, no polling.
 */
bool ocl_wait_room(struct ocl_pipe *p, uint64_t max_ns, uint64_t *waited_ns);

/* Discards the queued jobs, waits for the running ones and drops every result not taken back; returns how many. */
unsigned ocl_drain(struct ocl_pipe *p);

/* ocl_drain, then stops and joins the workers' threads and frees the queue. */
void ocl_destroy(struct ocl_pipe *p);

unsigned ocl_lanes(const struct ocl_pipe *p);
unsigned ocl_depth(const struct ocl_pipe *p);
void *ocl_encoder(const struct ocl_pipe *p, unsigned lane);

/* Jobs put and not taken back yet (queued, running, or done waiting for their turn). */
unsigned ocl_pending(struct ocl_pipe *p);

/* Jobs queued or running. */
unsigned ocl_in_flight(struct ocl_pipe *p);

#endif
