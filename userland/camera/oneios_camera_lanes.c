/*
 * SPDX-License-Identifier: MIT
 *
 * The Live Photo's intermediate JPEGs encoded off the staging node's queue (plain C, host-testable; see
 * oneios_camera_lanes.h). One lock and two condition variables for the queue: the workers sleep on `work` until a job
 * is put, the callers of ocl_wait_room and ocl_drain on `done` until a job ends. No polling.
 */
#include "oneios_camera_lanes.h"

#include <pthread.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#ifdef __APPLE__
#include <pthread/qos.h>
#endif

enum slot_state { SLOT_QUEUED, SLOT_RUNNING, SLOT_DONE };

struct ocl_slot {
	enum slot_state state;
	void *job;
	void *result;
};

struct ocl_worker {
	struct ocl_pipe *pipe;
	unsigned index;
	void *encoder;
	pthread_t thread;
	bool started;
	char name[32];
};

struct ocl_pipe {
	const struct ocl_ops *ops;
	void *ctx;
	unsigned lanes, depth;
	enum ocl_tier tier;
	pthread_mutex_t lock;
	pthread_cond_t work, done;
	struct ocl_slot slot[OCL_SLOTS];
	unsigned head, count;   /* the oldest slot put and not taken back; how many are */
	unsigned in_flight;     /* queued or running */
	unsigned queued;
	bool quit;
	struct ocl_worker worker[OCL_MAX_LANES];
};

static uint64_t
now_ns(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

/* The oldest queued slot (the lock held; p->queued != 0). */
static struct ocl_slot *
oldest_queued(struct ocl_pipe *p)
{
	for (unsigned i = 0; i < p->count; i++) {
		struct ocl_slot *s = &p->slot[(p->head + i) % OCL_SLOTS];

		if (s->state == SLOT_QUEUED) {
			return s;
		}
	}
	return NULL;
}

static void *
worker_main(void *arg)
{
	struct ocl_worker *w = arg;
	struct ocl_pipe *p = w->pipe;

#ifdef __APPLE__
	pthread_setname_np(w->name);
	/* the tier's QoS (ocl_tier): default since zm112, below the preview's own work and beside the system's ordinary work */
	pthread_set_qos_class_self_np(p->tier == OCL_TIER_UTILITY ? QOS_CLASS_UTILITY :
	    p->tier == OCL_TIER_DEFAULT ? QOS_CLASS_DEFAULT : QOS_CLASS_USER_INITIATED, 0);
#endif
	pthread_mutex_lock(&p->lock);
	for (;;) {
		struct ocl_slot *s;
		void *job, *r;

		while (p->queued == 0 && !p->quit) {
			pthread_cond_wait(&p->work, &p->lock);
		}
		if (p->queued == 0) {
			break; /* quit, nothing left to do */
		}
		s = oldest_queued(p);
		job = s->job;
		s->job = NULL;
		s->state = SLOT_RUNNING;
		p->queued--;
		pthread_mutex_unlock(&p->lock);
		r = p->ops->run(p->ctx, w->index, w->encoder, job);
		pthread_mutex_lock(&p->lock);
		s->result = r;
		s->state = SLOT_DONE;
		p->in_flight--;
		pthread_cond_broadcast(&p->done);
	}
	pthread_mutex_unlock(&p->lock);
	return NULL;
}

const char *
ocl_tier_name(enum ocl_tier tier)
{
	return tier == OCL_TIER_UTILITY ? "utility" : tier == OCL_TIER_DEFAULT ? "default" :
	       tier == OCL_TIER_USER_INITIATED ? "user-initiated" : NULL;
}

struct ocl_pipe *
ocl_create(unsigned lanes, unsigned depth, void *const *encoders, const struct ocl_ops *ops, void *ctx, const char *name,
    enum ocl_tier tier)
{
	struct ocl_pipe *p;

	if (ocl_tier_name(tier) == NULL || lanes == 0 || lanes > OCL_MAX_LANES || depth < lanes || depth > OCL_MAX_DEPTH ||
	    encoders == NULL || ops == NULL || ops->run == NULL || ops->drop == NULL || ops->discard == NULL) {
		return NULL;
	}
	if ((p = calloc(1, sizeof(*p))) == NULL) {
		return NULL;
	}
	p->ops = ops;
	p->ctx = ctx;
	p->lanes = lanes;
	p->depth = depth;
	p->tier = tier;
	pthread_mutex_init(&p->lock, NULL);
	pthread_cond_init(&p->work, NULL);
	pthread_cond_init(&p->done, NULL);
	for (unsigned i = 0; i < lanes; i++) {
		struct ocl_worker *w = &p->worker[i];

		w->pipe = p;
		w->index = i;
		w->encoder = encoders[i];
		snprintf(w->name, sizeof(w->name), "%s-%u", name != NULL ? name : "ocl", i);
	}
	for (unsigned i = 0; i < lanes; i++) {
		struct ocl_worker *w = &p->worker[i];

		if (pthread_create(&w->thread, NULL, worker_main, w) != 0) {
			ocl_destroy(p);
			return NULL;
		}
		w->started = true;
	}
	return p;
}

bool
ocl_put(struct ocl_pipe *p, void *job)
{
	struct ocl_slot *s;

	if (p == NULL) {
		return false;
	}
	pthread_mutex_lock(&p->lock);
	if (p->in_flight >= p->depth || p->count >= OCL_SLOTS || p->quit) {
		pthread_mutex_unlock(&p->lock);
		return false;
	}
	s = &p->slot[(p->head + p->count) % OCL_SLOTS];
	s->state = SLOT_QUEUED;
	s->job = job;
	s->result = NULL;
	p->count++;
	p->in_flight++;
	p->queued++;
	pthread_cond_signal(&p->work);
	pthread_mutex_unlock(&p->lock);
	return true;
}

bool
ocl_get(struct ocl_pipe *p, void **result)
{
	bool got = false;

	*result = NULL;
	if (p == NULL) {
		return false;
	}
	pthread_mutex_lock(&p->lock);
	if (p->count != 0 && p->slot[p->head].state == SLOT_DONE) {
		*result = p->slot[p->head].result;
		p->slot[p->head].result = NULL;
		p->head = (p->head + 1) % OCL_SLOTS;
		p->count--;
		got = true;
	}
	pthread_mutex_unlock(&p->lock);
	return got;
}

bool
ocl_wait_room(struct ocl_pipe *p, uint64_t max_ns, uint64_t *waited_ns)
{
	uint64_t from = 0;
	bool room;

	if (waited_ns != NULL) {
		*waited_ns = 0;
	}
	if (p == NULL) {
		return false;
	}
	pthread_mutex_lock(&p->lock);
	if ((p->in_flight >= p->depth || p->count >= OCL_SLOTS) && max_ns != 0) {
		from = now_ns();
		if (max_ns == UINT64_MAX) {
			while (p->in_flight >= p->depth || p->count >= OCL_SLOTS) {
				pthread_cond_wait(&p->done, &p->lock);
			}
		} else {
			struct timespec until;
			uint64_t at;

			clock_gettime(CLOCK_REALTIME, &until);     /* the condition variable's clock */
			at = (uint64_t)until.tv_sec * 1000000000ull + (uint64_t)until.tv_nsec + max_ns;
			until.tv_sec = (time_t)(at / 1000000000ull);
			until.tv_nsec = (long)(at % 1000000000ull);
			while ((p->in_flight >= p->depth || p->count >= OCL_SLOTS) &&
			    pthread_cond_timedwait(&p->done, &p->lock, &until) == 0) {
			}
		}
		if (waited_ns != NULL) {
			*waited_ns = now_ns() - from;
		}
	}
	room = p->in_flight < p->depth && p->count < OCL_SLOTS;
	pthread_mutex_unlock(&p->lock);
	return room;
}

unsigned
ocl_drain(struct ocl_pipe *p)
{
	void *jobs[OCL_SLOTS], *results[OCL_SLOTS];
	unsigned njobs = 0, nresults = 0, dropped;

	if (p == NULL) {
		return 0;
	}
	pthread_mutex_lock(&p->lock);
	/* the queued ones are not run: their slots become done with no result */
	for (unsigned i = 0; i < p->count; i++) {
		struct ocl_slot *s = &p->slot[(p->head + i) % OCL_SLOTS];

		if (s->state == SLOT_QUEUED) {
			jobs[njobs++] = s->job;
			s->job = NULL;
			s->result = NULL;
			s->state = SLOT_DONE;
			p->queued--;
			p->in_flight--;
		}
	}
	while (p->in_flight != 0) {
		pthread_cond_wait(&p->done, &p->lock);
	}
	dropped = p->count;
	for (unsigned i = 0; i < p->count; i++) {
		struct ocl_slot *s = &p->slot[(p->head + i) % OCL_SLOTS];

		if (s->result != NULL) {
			results[nresults++] = s->result;
			s->result = NULL;
		}
	}
	p->head = 0;
	p->count = 0;
	pthread_mutex_unlock(&p->lock);
	for (unsigned i = 0; i < njobs; i++) {
		p->ops->discard(p->ctx, jobs[i]);
	}
	for (unsigned i = 0; i < nresults; i++) {
		p->ops->drop(p->ctx, results[i]);
	}
	return dropped;
}

void
ocl_destroy(struct ocl_pipe *p)
{
	if (p == NULL) {
		return;
	}
	(void)ocl_drain(p);
	pthread_mutex_lock(&p->lock);
	p->quit = true;
	pthread_cond_broadcast(&p->work);
	pthread_mutex_unlock(&p->lock);
	for (unsigned i = 0; i < p->lanes; i++) {
		if (p->worker[i].started) {
			pthread_join(p->worker[i].thread, NULL);
		}
	}
	pthread_cond_destroy(&p->work);
	pthread_cond_destroy(&p->done);
	pthread_mutex_destroy(&p->lock);
	free(p);
}

unsigned
ocl_lanes(const struct ocl_pipe *p)
{
	return p != NULL ? p->lanes : 0;
}

unsigned
ocl_depth(const struct ocl_pipe *p)
{
	return p != NULL ? p->depth : 0;
}

void *
ocl_encoder(const struct ocl_pipe *p, unsigned lane)
{
	return p != NULL && lane < p->lanes ? p->worker[lane].encoder : NULL;
}

unsigned
ocl_pending(struct ocl_pipe *p)
{
	unsigned n;

	if (p == NULL) {
		return 0;
	}
	pthread_mutex_lock(&p->lock);
	n = p->count;
	pthread_mutex_unlock(&p->lock);
	return n;
}

unsigned
ocl_in_flight(struct ocl_pipe *p)
{
	unsigned n;

	if (p == NULL) {
		return 0;
	}
	pthread_mutex_lock(&p->lock);
	n = p->in_flight;
	pthread_mutex_unlock(&p->lock);
	return n;
}
