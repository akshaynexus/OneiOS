// SPDX-License-Identifier: MIT
#ifndef ONEIOS_CAMERA_IDLE_POLICY_H
#define ONEIOS_CAMERA_IDLE_POLICY_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Time two independent facts concurrently, not consecutively. CameraUI owns
// "no recording or review" below. iKernel separately attests panel-idle >=60s.
// Neither alone authorizes a dismissal.
enum { CAM_IDLE_MS = 60000, CAM_IDLE_MAX_SAMPLE_GAP_MS = 2500 };
struct CamIdleLease { uint64_t start, last, generation; bool armed, requested; };

static inline bool cam_idle_due(struct CamIdleLease *l, uint64_t now, uint64_t generation, bool ui_free) {
    if (!ui_free || generation == UINT64_MAX) { *l = (struct CamIdleLease){0}; return false; }
    if (!l->armed || generation != l->generation || now < l->last || now - l->last > CAM_IDLE_MAX_SAMPLE_GAP_MS) {
        *l = (struct CamIdleLease){.start=now, .last=now, .generation=generation, .armed=true};
        return false;
    }
    l->last = now;
    return !l->requested && now - l->start >= CAM_IDLE_MS;
}
static inline bool cam_idle_claim(struct CamIdleLease *l, uint64_t generation, bool free_now, bool physical_60s) {
    if (!l->armed || l->requested || l->generation!=generation || !free_now || !physical_60s ||
        l->last-l->start < CAM_IDLE_MS) return false;
    l->requested=true; // never hammer UIKit after a rejected dismissal
    return true;
}

// Intervals may overlap (e.g. one request is still saving, another starts).
// Opaque identities only; never retain private media or infer idle on overflow.
enum { CAM_IDLE_MAX_TOKENS = 32 };
struct CamIdleTokens { uintptr_t ids[CAM_IDLE_MAX_TOKENS]; size_t count; bool lost; };
static inline void cam_idle_mark(struct CamIdleTokens *s, uintptr_t key, bool begin) {
    if (!key || s->lost) { s->lost = true; return; }
    for (size_t i=0;i<s->count;i++) if (s->ids[i]==key) {
        if (!begin) s->ids[i]=s->ids[--s->count];
        return;
    }
    if (!begin) return; // a completion for a request predating observer installation
    if (s->count == CAM_IDLE_MAX_TOKENS) { s->lost = true; return; }
    s->ids[s->count++] = key;
}
static inline bool cam_idle_empty(const struct CamIdleTokens *s) { return !s->lost && !s->count; }
#endif
