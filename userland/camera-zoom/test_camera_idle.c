// SPDX-License-Identifier: MIT
#include "camera_idle_policy.h"
#include <assert.h>
static void accumulate(struct CamIdleLease *l,uint64_t t,uint64_t end,uint64_t g) {
    for (;t<end;t+=1000) assert(!cam_idle_due(l,t,g,true));
}
int main(void) {
    struct CamIdleLease l={0};
    accumulate(&l,0,60000,11);
    assert(!cam_idle_due(&l,59999,11,true));
    assert(cam_idle_due(&l,60000,11,true));
    // Finger held even without UIKit events, a second finger, recent system
    // touch, stale host, read failed or no proof: never consume a dismissal.
    for (uint64_t t=60000;t<120000;t+=1000) {
        assert(cam_idle_due(&l,t,11,true));
        assert(!cam_idle_claim(&l,11,true,false));
    }
    // On the first positive host proof after the physical release interval,
    // immediately eligible; do not wait a second minute unnecessarily.
    assert(cam_idle_due(&l,120000,11,true));
    assert(cam_idle_claim(&l,11,true,true));
    assert(!cam_idle_claim(&l,11,true,true)); assert(!cam_idle_due(&l,121000,11,true));
    // When both start together a single 60s interval suffices.
    l=(struct CamIdleLease){0}; accumulate(&l,0,60000,12);
    assert(cam_idle_due(&l,60000,12,true) && cam_idle_claim(&l,12,true,true));
    // A short gallery/record round-trip between two ticks resets the UI clock.
    l=(struct CamIdleLease){0}; accumulate(&l,0,59000,1);
    accumulate(&l,59000,119000,3); assert(cam_idle_due(&l,119000,3,true));
    assert(!cam_idle_claim(&l,4,true,true)); // delegate changed while reading host proof
    assert(!cam_idle_claim(&l,3,false,true)); // paused/finishing since last observation
    // Can't accrue idle seconds while viewing photos/paused movie/foreground unknown.
    for (uint64_t i=0;i<130000;i+=1000) assert(!cam_idle_due(&l,i,4,false));
    accumulate(&l,130000,190000,4); assert(cam_idle_due(&l,190000,4,true));
    assert(cam_idle_claim(&l,4,true,true));
    // Long observation gap, time rollback, epoch saturation.
    l=(struct CamIdleLease){0}; accumulate(&l,0,59000,7);
    assert(!cam_idle_due(&l,120000,7,true)); assert(!cam_idle_claim(&l,7,true,true));
    assert(!cam_idle_due(&l,500,7,true)); assert(!cam_idle_due(&l,501,UINT64_MAX,true));
    struct CamIdleTokens requests={0},rolls={0};
    cam_idle_mark(&requests,9,true);cam_idle_mark(&requests,9,true);assert(requests.count==1);
    cam_idle_mark(&requests,10,true);cam_idle_mark(&requests,9,false);
    cam_idle_mark(&requests,42,false);assert(!cam_idle_empty(&requests)); // overlapping save
    cam_idle_mark(&requests,10,false);assert(cam_idle_empty(&requests));
    cam_idle_mark(&rolls,1,true);assert(!cam_idle_empty(&rolls));
    cam_idle_mark(&rolls,1,false);assert(cam_idle_empty(&rolls));
    for (uintptr_t k=1;k<=CAM_IDLE_MAX_TOKENS+1;k++) cam_idle_mark(&requests,k,true);
    for (uintptr_t k=1;k<=CAM_IDLE_MAX_TOKENS+1;k++) cam_idle_mark(&requests,k,false);
    assert(!cam_idle_empty(&requests)); // never assume an untracked request completed
    cam_idle_mark(&rolls,0,true);assert(!cam_idle_empty(&rolls));
}
