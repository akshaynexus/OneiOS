/*
 * SPDX-License-Identifier: MIT
 *
 * Host test of the Live Photo JPEG lanes (oneios_camera_lanes.c, camera-jpeg3): a queue served by LANES workers that
 * the caller never waits on. Checks the results come back in the order the jobs were put (a failed one as NULL in its
 * turn), workers encode at once with their own encoders, a put is refused at DEPTH jobs in flight (the caller leaves its
 * frame out), ocl_get and ocl_put never wait, ocl_wait_room waits for a job's end within its bound, and drain and
 * destroy discard the queued jobs and drop every result not taken back. Plain C with pthreads; run under ASan/UBSan.
 */
#include "oneios_camera_lanes.h"

#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static int failures;

#define CHECK(cond)                                                                                                    \
	do {                                                                                                           \
		if (!(cond)) {                                                                                         \
			fprintf(stderr, "%s:%d: CHECK(%s) failed\n", __FILE__, __LINE__, #cond);                       \
			failures++;                                                                                    \
		}                                                                                                      \
	} while (0)

struct job {
	unsigned frame;
	unsigned sleep_ms;
	bool fail;
};

struct result {
	unsigned frame;
	unsigned lane;
	void *encoder;
};

static _Atomic int running, most_running, results_alive, jobs_alive, discarded;

static uint64_t
now_ns(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

static void
sleep_ms(unsigned ms)
{
	struct timespec ts = { (time_t)(ms / 1000), (long)(ms % 1000) * 1000000L };

	while (nanosleep(&ts, &ts) != 0) {
	}
}

static void *
run(void *ctx, unsigned lane, void *encoder, void *job_)
{
	struct job *job = job_;
	struct result *r = NULL;
	int now = atomic_fetch_add(&running, 1) + 1, most = atomic_load(&most_running);

	(void)ctx;
	while (now > most && !atomic_compare_exchange_weak(&most_running, &most, now)) {
	}
	sleep_ms(job->sleep_ms);
	if (!job->fail && (r = calloc(1, sizeof(*r))) != NULL) {
		r->frame = job->frame;
		r->lane = lane;
		r->encoder = encoder;
		atomic_fetch_add(&results_alive, 1);
	}
	atomic_fetch_sub(&running, 1);
	free(job);
	atomic_fetch_sub(&jobs_alive, 1);
	return r;
}

static void
drop(void *ctx, void *r)
{
	(void)ctx;
	free(r);
	atomic_fetch_sub(&results_alive, 1);
}

static void
discard(void *ctx, void *j)
{
	(void)ctx;
	free(j);
	atomic_fetch_sub(&jobs_alive, 1);
	atomic_fetch_add(&discarded, 1);
}

static const struct ocl_ops ops = { run, drop, discard };

static struct job *
job(unsigned frame, unsigned ms, bool fail)
{
	struct job *j = calloc(1, sizeof(*j));

	j->frame = frame;
	j->sleep_ms = ms;
	j->fail = fail;
	atomic_fetch_add(&jobs_alive, 1);
	return j;
}

/* Waits (in the test only) until the oldest job is done and takes it back. */
static struct result *
get_waiting(struct ocl_pipe *p)
{
	void *r = NULL;

	for (unsigned i = 0; i < 2000 && !ocl_get(p, &r); i++) {
		sleep_ms(1);
	}
	return r;
}

/*
 * LANES workers, DEPTH in flight, FRAMES frames of MS each put every GAP ms: every put either taken or refused at once;
 * the results come back in the order put, each from the worker that encoded it with its own encoder; the calls never
 * wait for an encode.
 */
static void
order(unsigned lanes, unsigned depth, unsigned frames, unsigned ms, unsigned gap)
{
	int encoders[OCL_MAX_LANES];
	void *enc[OCL_MAX_LANES];
	struct ocl_pipe *p;
	unsigned put = 0, refused = 0, handed = 0, last = 0;
	bool any = false;
	uint64_t slowest = 0;

	for (unsigned i = 0; i < OCL_MAX_LANES; i++) {
		enc[i] = &encoders[i];
	}
	atomic_store(&most_running, 0);
	p = ocl_create(lanes, depth, enc, &ops, NULL, "test-lane", OCL_TIER_USER_INITIATED);
	CHECK(p != NULL);
	CHECK(ocl_lanes(p) == lanes && ocl_depth(p) == depth);
	for (unsigned n = 0; n < frames; n++) {
		uint64_t from = now_ns(), took;
		void *r;
		struct job *j = job(n, ms, false);

		if (ocl_get(p, &r)) {
			struct result *res = r;

			CHECK(res != NULL);
			if (res != NULL) {
				CHECK(!any || res->frame > last);
				CHECK(res->encoder == enc[res->lane]);
				last = res->frame;
				any = true;
				handed++;
				drop(NULL, res);
			}
		}
		if (ocl_put(p, j)) {
			put++;
		} else {
			refused++;
			free(j);
			atomic_fetch_sub(&jobs_alive, 1);
		}
		took = now_ns() - from;
		if (took > slowest) {
			slowest = took;
		}
		CHECK(ocl_in_flight(p) <= depth);
		sleep_ms(gap);
	}
	/* the calls never waited for an encode */
	CHECK(slowest < (uint64_t)ms * 1000000ull / 2 || ms < 4);
	/* the rest, in order */
	while (ocl_pending(p) != 0) {
		struct result *res = get_waiting(p);

		CHECK(res != NULL);
		if (res != NULL) {
			CHECK(!any || res->frame > last);
			last = res->frame;
			any = true;
			handed++;
			drop(NULL, res);
		}
	}
	CHECK(handed == put);
	CHECK(put + refused == frames);
	if (lanes > 1 && frames > lanes && ms >= 20 && gap < ms) {
		CHECK(atomic_load(&most_running) == (int)lanes); /* the workers encode at once */
	}
	CHECK(ocl_drain(p) == 0);
	ocl_destroy(p);
	CHECK(atomic_load(&results_alive) == 0);
	CHECK(atomic_load(&jobs_alive) == 0);
}

/*
 * Two workers of 40 ms jobs, depth 3, a frame every 10 ms (100 fps given, 50 fps of encodes): about half the frames
 * refused, none waited for, the workers busy all the time (about 50 a second handed back).
 */
static void
throughput(void)
{
	int e0, e1;
	void *enc[2] = { &e0, &e1 };
	/* user-initiated: macOS gives a utility thread's sleeps a timer leeway, so the 40 ms jobs ran long and fewer than 10
	 * came back in 600 ms (the Mac, 2026-12-11); the count is about the lanes, not the QoS */
	struct ocl_pipe *p = ocl_create(2, 3, enc, &ops, NULL, "test-lane", OCL_TIER_DEFAULT);
	unsigned put = 0, handed = 0;
	uint64_t from = now_ns(), took;

	CHECK(p != NULL);
	for (unsigned n = 0; n < 60; n++) {
		void *r;
		struct job *j = job(n, 40, false);

		if (ocl_get(p, &r)) {
			handed++;
			if (r != NULL) {
				drop(NULL, r);
			}
		}
		if (ocl_put(p, j)) {
			put++;
		} else {
			free(j);
			atomic_fetch_sub(&jobs_alive, 1);
		}
		sleep_ms(10);
	}
	took = now_ns() - from;
	/* 600 ms or more: two workers of 40 ms make about 15; at least 10 handed back, at most what was put */
	CHECK(handed >= 10 && handed <= put);
	CHECK(put < 60 && put >= handed);
	CHECK(took >= 590ull * 1000000ull);
	ocl_destroy(p);
	CHECK(atomic_load(&results_alive) == 0);
	CHECK(atomic_load(&jobs_alive) == 0);
}

/* A failed encode is handed back as NULL in its turn; the jobs after it keep their order. */
static void
failure(void)
{
	int e0, e1;
	void *enc[2] = { &e0, &e1 }, *r;
	struct ocl_pipe *p = ocl_create(2, 4, enc, &ops, NULL, "test-lane", OCL_TIER_DEFAULT);
	struct result *res;

	CHECK(p != NULL);
	CHECK(!ocl_get(p, &r) && r == NULL);   /* nothing put */
	CHECK(ocl_put(p, job(0, 30, false)));
	CHECK(ocl_put(p, job(1, 1, true)));
	CHECK(ocl_put(p, job(2, 1, false)));
	/* frame 0 is still running: nothing handed back yet, although 1 and 2 may be done */
	CHECK(!ocl_get(p, &r));
	res = get_waiting(p);
	CHECK(res != NULL && res->frame == 0);
	if (res != NULL) {
		drop(NULL, res);
	}
	/* frame 1 failed: NULL in its turn */
	for (unsigned i = 0; i < 2000 && !ocl_get(p, &r); i++) {
		sleep_ms(1);
	}
	CHECK(r == NULL);
	res = get_waiting(p);
	CHECK(res != NULL && res->frame == 2);
	if (res != NULL) {
		drop(NULL, res);
	}
	CHECK(ocl_pending(p) == 0);
	ocl_destroy(p);
	CHECK(atomic_load(&results_alive) == 0);
	CHECK(atomic_load(&jobs_alive) == 0);
}

/* At DEPTH in flight a put is refused; ocl_wait_room waits within its bound for a job's end, no longer. */
static void
room(void)
{
	int e0;
	void *enc[1] = { &e0 }, *r;
	struct ocl_pipe *p = ocl_create(1, 2, enc, &ops, NULL, "test-lane", OCL_TIER_UTILITY);
	uint64_t waited;
	struct job *j;

	CHECK(p != NULL);
	CHECK(ocl_wait_room(p, 0, &waited) && waited == 0);
	CHECK(ocl_put(p, job(0, 80, false)));
	CHECK(ocl_put(p, job(1, 80, false)));
	j = job(2, 1, false);
	CHECK(!ocl_put(p, j));                       /* refused: still the caller's */
	CHECK(!ocl_wait_room(p, 0, &waited) && waited == 0);
	CHECK(!ocl_wait_room(p, 10000000, &waited)); /* 10 ms: frame 0 still running */
	CHECK(waited >= 9000000 && waited < 60000000);
	CHECK(ocl_wait_room(p, UINT64_MAX, &waited)); /* frame 0 ends */
	CHECK(ocl_put(p, j));
	CHECK(ocl_in_flight(p) == 2 && ocl_pending(p) == 3);
	/* drain: frame 2 queued is discarded (not run), 1 waited for, 0, 1 and 2 dropped */
	atomic_store(&discarded, 0);
	CHECK(ocl_drain(p) == 3);
	CHECK(atomic_load(&discarded) == 1);
	CHECK(ocl_pending(p) == 0 && ocl_in_flight(p) == 0);
	CHECK(!ocl_get(p, &r));
	/* after a drain it starts over */
	CHECK(ocl_put(p, job(3, 1, false)));
	ocl_destroy(p); /* drops the one put after the drain */
	CHECK(atomic_load(&results_alive) == 0);
	CHECK(atomic_load(&jobs_alive) == 0);
}

int
main(void)
{
	int e;
	void *enc[1] = { &e }, *r;
	const struct ocl_ops no_discard = { run, drop, NULL };

	CHECK(ocl_create(0, 1, enc, &ops, NULL, "x", OCL_TIER_DEFAULT) == NULL);
	CHECK(ocl_create(OCL_MAX_LANES + 1, OCL_MAX_DEPTH, enc, &ops, NULL, "x", OCL_TIER_DEFAULT) == NULL);
	CHECK(ocl_create(1, 0, enc, &ops, NULL, "x", OCL_TIER_DEFAULT) == NULL);
	CHECK(ocl_create(1, OCL_MAX_DEPTH + 1, enc, &ops, NULL, "x", OCL_TIER_DEFAULT) == NULL);
	CHECK(ocl_create(1, 1, enc, &no_discard, NULL, "x", OCL_TIER_DEFAULT) == NULL);
	/* the tiers (zm112: default the default, utility and user-initiated the rollbacks): each named, no other one taken */
	CHECK(strcmp(ocl_tier_name(OCL_TIER_UTILITY), "utility") == 0 && strcmp(ocl_tier_name(OCL_TIER_DEFAULT), "default") == 0);
	CHECK(strcmp(ocl_tier_name(OCL_TIER_USER_INITIATED), "user-initiated") == 0);
	CHECK(ocl_tier_name((enum ocl_tier)(OCL_TIER_USER_INITIATED + 1)) == NULL && ocl_tier_name((enum ocl_tier)-1) == NULL);
	CHECK(ocl_create(1, 1, enc, &ops, NULL, "x", (enum ocl_tier)(OCL_TIER_USER_INITIATED + 1)) == NULL);
	CHECK(!ocl_put(NULL, NULL));
	CHECK(!ocl_get(NULL, &r) && r == NULL);
	CHECK(!ocl_wait_room(NULL, 0, NULL));
	CHECK(ocl_drain(NULL) == 0);
	ocl_destroy(NULL);
	order(1, 1, 10, 2, 5);
	order(2, 3, 1, 2, 1);
	order(2, 3, 20, 20, 33);   /* the preview's rate, encodes within it: none refused */
	order(2, 3, 20, 50, 10);   /* encodes far slower than the frames: refused, never waited */
	order(3, 4, 15, 20, 5);
	throughput();
	failure();
	room();
	if (failures != 0) {
		fprintf(stderr, "lanes: %d failures\n", failures);
		return 1;
	}
	printf("lanes: ok\n");
	return 0;
}
