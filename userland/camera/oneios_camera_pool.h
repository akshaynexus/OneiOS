/*
 * SPDX-License-Identifier: MIT
 *
 * Frame buffer pool lifecycle and monotonic timestamp helpers for OneiOSCaptureDevice (plain C, host-testable).
 */
#ifndef ONEIOS_CAMERA_POOL_H
#define ONEIOS_CAMERA_POOL_H

#include <stdbool.h>
#include <stdint.h>

#define OCP_HELD      3
#define OCP_MAX_TRIES 8

struct ocp_ops {
	void *(*create)(void *ctx);
	bool (*is_in_use)(void *ctx, void *buf);
	void (*release)(void *ctx, void *buf);
};

struct ocp_held {
	void *slots[OCP_HELD];
	unsigned next;
};

/*
 * Acquires a buffer from the pool that is not currently in use by a consumer (e.g. IOSurfaceIsInUse).
 * Any in-use buffers returned by create() are kept aside during retries so the pool does not hand the
 * same buffer straight back, and released before returning. When create() returns NULL, at most idle
 * (not-in-use) held slots are released to free a pool buffer; in-use held buffers are never evicted.
 * Returns NULL if no idle buffer is available.
 */
void *ocp_acquire(struct ocp_held *held, const struct ocp_ops *ops, void *ctx, unsigned max_tries, unsigned *skipped_in_use);

/* Retains `buf` in `held`, displacing an empty or idle slot first (falling back to the oldest slot). */
void ocp_hold(struct ocp_held *held, const struct ocp_ops *ops, void *ctx, void *buf);

/* Releases all held buffers and resets the ring cursor. */
void ocp_release_all(struct ocp_held *held, const struct ocp_ops *ops, void *ctx);

/*
 * The most buffers the hub lets a graph's pool make for a streaming output (2026-12-10, zm52): the pool's own
 * MinimumBufferCount (what CMCapture sized it for, as an ISP's fixed ring of buffers) and the OCP_HELD the hub keeps
 * after a frame. 0 (no bound) for a pool that names no count.
 */
unsigned ocp_pool_bound(unsigned minimum_count);

/*
 * The Live Photo reserve (2026-12-11, zm88): with Live Photo on, CMCapture's BWIrisStagingNode compresses every preview
 * frame into an intermediate JPEG inside -renderSampleBuffer:forInput: (CMPhoto's software encoder here: no JPEG
 * hardware) and asks its input for no retained or delayed buffers (it keeps its 1.5 s as JPEGs), so CMCapture sizes
 * the preview pool as if the frame came back at once. Each preview buffer is then held by the preview's GPU path and
 * by the staging node's encode at the same time, and the bounded pool ran dry. OCP_LIVE_RESERVE more buffers of the
 * pool's own kind, made ahead in a pool of their own, are given when the graph's pool has none: the graph holds at
 * most ocp_pool_bound(MinimumBufferCount) + OCP_LIVE_RESERVE of a preview's buffers, never more.
 */
#define OCP_LIVE_RESERVE 4

/* The reserve beside a streaming output's pool of MINIMUM_COUNT buffers: OCP_LIVE_RESERVE while a Live Photo staging node
 * compresses the preview (live_jpeg), else 0; 0 for a pool that is not bounded (no count). */
unsigned ocp_live_reserve(unsigned minimum_count, bool live_jpeg);

/*
 * A frame's buffer: the graph's pool first (ops, ctx: ocp_acquire), then the reserve (reserve_ops, reserve_ctx; none when
 * either is NULL), whose create refuses once all of its buffers are out. from_reserve (may be NULL) says which gave it.
 */
void *ocp_acquire_reserved(struct ocp_held *held, const struct ocp_ops *ops, void *ctx, const struct ocp_ops *reserve_ops,
    void *reserve_ctx, unsigned max_tries, unsigned *skipped_in_use, bool *from_reserve);

/* Returns a strictly increasing host-time timestamp (falls back to `now_time` when `raw_time` is 0). */
uint64_t ocp_next_pts(uint64_t raw_time, uint64_t now_time, uint64_t *last_pts);

#endif
