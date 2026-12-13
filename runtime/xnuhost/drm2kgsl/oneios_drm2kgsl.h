// SPDX-License-Identifier: MIT
// What drm2kgsl/patches add to Droid-VM's drm2kgsl_renderer.c for xnuhost (src/gpu3d_kgsl.c). The patches are applied
// to a copy of the file at build time (Makefile); external/virglrenderer stays at its pin.
#ifndef ONEIOS_DRM2KGSL_H
#define ONEIOS_DRM2KGSL_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

struct virgl_context;

// set_guest_blob_fd() for a blob whose pages come as `n` dma-bufs in the blob's order, `sizes[i]` bytes each (whole
// pages): parked for the get_blob() that follows, which imports each into KGSL and binds them one after another at
// the BO's GPU address. Takes the fds, also when it fails. With n == 1 it is set_guest_blob_fd(). 0 or a negative errno.
int drm2kgsl_renderer_set_guest_blob_chunks(struct virgl_context *ctx, uint64_t blob_id, const int *fds, const uint64_t *sizes, unsigned n);
// attach_resource() for a resource made of `n` dma-bufs by another context or by the display: this context imports
// each and knows them as `res_id` (bound when the guest sends GEM_SET_IOVA). The fds stay the caller's. Nothing
// happens when the context already has the resource. 0 or a negative errno.
int drm2kgsl_renderer_attach_chunks(struct virgl_context *ctx, uint32_t res_id, const int *fds, const uint64_t *sizes, unsigned n);
// patch 0005: how often the render server's clock hold started, and the keep-alive submissions it made, since the start.
void drm2kgsl_renderer_hold_stats(uint64_t *holds, uint64_t *keepalives);
// patch 0008/0015: the GPU's level from xnuhost's policy (oneios_gpu_policy.h). `set_tier`: 0 = Governor, 1 = Interactive Mid
// (L3 boost + uclamp 384, no PWR_MAX keep-alives), 2 = Turbo Top (PWR_MAX + L3 boost + keep-alives, uclamp 640).
// `set_level(top)` is a shorthand for `set_tier(top ? 2 : 0)`. Once called, 0002-0006's rules are off.
void drm2kgsl_renderer_set_tier(int tier);
void drm2kgsl_renderer_set_level(int top);
// patch 0008: a context's class (enum og_class: its queues' KGSL priority when they are made) and, for a background context,
// whether its queues carry KGSL's lowest level (PWR_MIN) from their next submission.
void drm2kgsl_renderer_set_class(struct virgl_context *ctx, unsigned cls, bool lowest);
// patch 0007: KGSL's imports since the start, those whose flags were read back (the first 256, then every 64th), and of
// those: asked IO-coherent and kept it, asked and lost it (KGSL dropped it), asked without it, flags not readable.
void drm2kgsl_renderer_import_stats(uint64_t *imports, uint64_t *checked, uint64_t *kept, uint64_t *dropped, uint64_t *plain,
                                    uint64_t *unreadable);
// patch 0019, the import cache (gpu-blob-cache): before a guest blob's dma-buf is made, take a freed import of exactly
// these pages (k1, k2: hashes of the page list; size; gen: xnuhost's discard generation): 1 when it now stands for the
// dma-buf (none is to be set), 0 when not (k1 0: no key). set: the most entries (0: off, emptied) and bytes. stats:
// takes, hits, parked, evicted, stale, refused, entries, bytes, aged, one-off, freed by its thread, freed inline (v2).
// rows: per context since the last read, 24-byte names and takes, hits, parked, entries; drain: the queue freed now
// (age_all: every entry aged out first; tests).
int drm2kgsl_renderer_blob_cache_take(struct virgl_context *ctx, uint64_t k1, uint64_t k2, uint64_t gen, uint64_t size);
void drm2kgsl_renderer_blob_cache_set(uint32_t max_n, uint64_t max_bytes);
void drm2kgsl_renderer_blob_cache_stats(uint64_t out[12]);
int drm2kgsl_renderer_blob_cache_rows(char *names, uint64_t *counts, int max);
void drm2kgsl_renderer_blob_cache_drain(int age_all);
// patch 0020, a blob make by step (xnuhost's `gpu: 10 s blob makes:` line) and the import outside the front lock
// (gpu-blob-helpers): steps: imports, their ns, those of them outside the lock, their ns, binds, their ns. import_args:
// the context's KGSL descriptor and the flags get_blob() imports guest blob `blob_id` with (-ENOENT: no such object of
// `size` bytes waits). import: GPUOBJ_IMPORT without the lock (the KGSL id, 0: failed); import_free: one no get_blob
// took. pending: the import cache's keys a take left for the coming get_blob (k1, k2, generation, recurring); park: those
// keys given back and, with dmabuf_fd >= 0, an import of it parked as a cache hit is (takes the fd).
void drm2kgsl_renderer_blob_steps(uint64_t out[6]);
// patch 0021 (gpu-free-async; glue/oneios_glue.c): a freed object's release (its maps, its KGSL object on a dup of
// kgsl_fd, its descriptor) queued for the release thread, outside the front lock; 0: off, or not queued (release it in
// the call). set: on or off. stats: queued, released, their ns, the longest ns since the last call, refused, queued now.
// flush: waits until the queue is empty.
void oneios_d2k_release_set(int on);
int oneios_d2k_release_on(void);
int oneios_d2k_release_later(int kgsl_fd, uint32_t mem_id, void *map, size_t map_size, void *map2, size_t map2_size,
                             int fd);
void oneios_d2k_release_stats(uint64_t out[6]);
void oneios_d2k_release_flush(void);
int drm2kgsl_renderer_blob_import_args(struct virgl_context *ctx, uint64_t blob_id, uint64_t size, int *kgsl_fd,
                                       uint32_t *kgsl_flags);
uint32_t drm2kgsl_renderer_blob_import(int kgsl_fd, int dmabuf_fd, uint32_t kgsl_flags);
void drm2kgsl_renderer_blob_import_free(int kgsl_fd, uint32_t mem_id);
void drm2kgsl_renderer_blob_pending(struct virgl_context *ctx, uint64_t keys[4]);
int drm2kgsl_renderer_blob_park(struct virgl_context *ctx, const uint64_t keys[4], int dmabuf_fd, uint32_t mem_id,
                                uint32_t kgsl_flags);
#endif
