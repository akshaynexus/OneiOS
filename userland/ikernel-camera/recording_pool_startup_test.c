// SPDX-License-Identifier: GPL-3.0-or-later
#include <assert.h>
#include "recording_pool_startup.inc"
#include "private_primary_pool.inc"

static void test_private_primary(void) {
  const uintptr_t pool=123;
  const uint64_t revision=24;
  const size_t uhd=3840u*2160u*3u/2u;
  struct OneIOSPrivatePrimaryPool p={0};
  assert(!oneios_private_primary_retry(&p,true,true,pool,revision,11)); // no measured backing
  oneios_private_primary_observe(&p,pool,revision,11,uhd);
  assert(!oneios_private_primary_retry(&p,false,true,pool,revision,11)); // only typed current Record
  assert(!oneios_private_primary_retry(&p,true,false,pool,revision,11)); // no non-threshold retry
  assert(!oneios_private_primary_retry(&p,true,true,pool+1,revision,11));
  assert(!oneios_private_primary_retry(&p,true,true,pool,revision+1,11));
  assert(!oneios_private_primary_retry(&p,true,true,pool,revision,12));
  unsigned limit=oneios_private_primary_retry(&p,true,true,pool,revision,11);
  assert(limit==11);
  assert(p.bytes>=uhd && p.bytes%OneIOSPoolAlignment==0);
  assert((limit-OneIOSPoolBase)*p.bytes<=OneIOSPrivatePrimaryBudget);
  assert(p.grantedPool==pool && p.grantedRevision==revision);
  assert(oneios_private_primary_accept(&p,true,pool,revision,11,uhd));
  assert(!oneios_private_primary_accept(&p,false,pool,revision,11,uhd)); // Stop raced allocation
  assert(!oneios_private_primary_accept(&p,true,pool,revision+1,11,uhd));
  assert(!oneios_private_primary_accept(&p,true,pool,revision,12,uhd));
  assert(!oneios_private_primary_accept(&p,true,pool,revision,11,uhd+OneIOSPoolAlignment));
  // New graph must not grow a second extra pool in the same pump.
  oneios_private_primary_observe(&p,pool+1,revision+1,11,uhd);
  assert(!oneios_private_primary_retry(&p,true,true,pool+1,revision+1,11));
  assert(!oneios_private_primary_accept(&p,true,pool,revision,11,uhd));

  // Unstable geometry/declared minimum invalidates this revision permanently.
  p=(struct OneIOSPrivatePrimaryPool){0};
  oneios_private_primary_observe(&p,pool,revision,11,uhd);
  oneios_private_primary_observe(&p,pool,revision,11,uhd+OneIOSPoolAlignment);
  assert(p.poisoned&&!p.valid);
  oneios_private_primary_observe(&p,pool,revision,11,uhd);
  assert(!oneios_private_primary_retry(&p,true,true,pool,revision,11));
  oneios_private_primary_observe(&p,pool,revision+1,11,uhd);
  assert(oneios_private_primary_retry(&p,true,true,pool,revision+1,11)==11);

  p=(struct OneIOSPrivatePrimaryPool){0};
  oneios_private_primary_observe(&p,pool,revision,11,0);
  assert(!oneios_private_primary_retry(&p,true,true,pool,revision,11));
  assert(!oneios_private_primary_backing(uhd-1));
  assert(!oneios_private_primary_backing(OneIOSPrivatePrimaryMaxBacking+1));
  assert(!oneios_private_primary_backing(SIZE_MAX));
  p=(struct OneIOSPrivatePrimaryPool){0};
  oneios_private_primary_observe(&p,pool,revision,11,OneIOSPrivatePrimaryMaxBacking);
  assert(oneios_private_primary_retry(&p,true,true,pool,revision,11)==OneIOSPoolBase+4);

  // Enumerate all reasonable declared minima/backings; maximum is always
  // bounded by actual aligned-byte budget and native minimum.
  for(unsigned declared=1;declared<=30;++declared) {
    for(size_t bytes=uhd;bytes<=OneIOSPrivatePrimaryMaxBacking;bytes+=OneIOSPoolAlignment) {
      p=(struct OneIOSPrivatePrimaryPool){0};
      oneios_private_primary_observe(&p,pool,revision,declared,bytes);
      limit=oneios_private_primary_retry(&p,true,true,pool,revision,declared);
      if(declared<=OneIOSPoolBase) assert(!limit);
      else {
        assert(limit>OneIOSPoolBase && limit<=declared && limit<=OneIOSPrivatePrimaryCap);
        assert((limit-OneIOSPoolBase)*p.bytes<=OneIOSPrivatePrimaryBudget);
        assert(oneios_private_primary_accept(&p,true,pool,revision,declared,bytes));
      }
    }
  }
}

static void start_epoch(struct OneIOSPoolStartup *s,uint64_t session,uint64_t revision,uint64_t t) {
  oneios_pool_startup_recording(s,true,false,true,session,revision,t);
  assert(oneios_pool_startup_recording(s,true,true,true,session,revision,t));
}

int main(void) {
  test_private_primary();
  assert(oneios_pool_startup_contract(true, true, true, false, true));
  assert(!oneios_pool_startup_contract(false, true, true, false, true)); // non-S26U
  assert(!oneios_pool_startup_contract(true, false, true, false, true));
  assert(!oneios_pool_startup_contract(true, true, false, false, true)); // constituent
  assert(!oneios_pool_startup_contract(true, true, true, true, true)); // front
  assert(!oneios_pool_startup_contract(true, true, true, false, false)); // unavailable HD60
  struct OneIOSPoolStartup s = {0};
  const uint64_t t = 1000000, second = t + ONEIOS_POOL_WINDOW_NS;
  const size_t nv12 = 1920 * 1080 * 3 / 2;
  const uintptr_t pool = 1;
  assert(!oneios_pool_startup_recording(&s, false, true, true, 1, 2, t));
  assert(!s.armed && !s.recording);
  assert(!oneios_pool_startup_recording(&s, true, true, false, 1, 2, t));
  assert(s.recording && !s.armed);
  // A late duplicate write from the same recording cannot arm a new graph.
  assert(!oneios_pool_startup_recording(&s, true, true, true, 3, 4, t));
  assert(!s.armed);
  assert(!oneios_pool_startup_recording(&s, true, false, true, 3, 4, t));
  assert(oneios_pool_startup_recording(&s, true, true, true, 3, 4, t));
  assert(!oneios_pool_startup_retry(&s, true, true, 3, 4, t, pool, nv12)); // not a current frame yet
  oneios_pool_startup_frame(&s, true, 3, 4, t);
  assert(!oneios_pool_startup_retry(&s, true, false, 3, 4, t, pool, nv12));
  assert(!s.retries && !s.pool);
  assert(!oneios_pool_startup_retry(&s, true, true, 3, 4, t, pool, 0));
  assert(!oneios_pool_startup_retry(&s, true, true, 3, 4, t, pool, OneIOSPoolSampleBytes + 1));
  assert(oneios_pool_startup_retry(&s, true, true, 3, 4, t, pool, nv12) == OneIOSPoolBase + OneIOSPoolExtra);
  assert(s.sampleBytes >= nv12 && (OneIOSPoolExtra * s.sampleBytes) <= OneIOSPoolExtraBytes);
  assert(s.sampleBytes % OneIOSPoolAlignment == 0 && s.retries == 1);
  uint64_t oldEpoch = s.epoch;
  assert(oneios_pool_startup_accept(&s, oldEpoch, true, 3, 4, t, pool, nv12));
  assert(!oneios_pool_startup_recording(&s, true, true, true, 3, 4, t + 10));
  assert(s.since == t && s.retries == 1);
  // Refuse another pool, even with the same size, inside the original epoch.
  assert(!oneios_pool_startup_retry(&s, true, true, 3, 4, t, pool + 1, nv12));
  assert(!oneios_pool_startup_accept(&s, oldEpoch, true, 3, 4, t, pool, nv12));
  assert(!s.armed && s.recording);
  assert(!oneios_pool_startup_recording(&s, true, true, true, 3, 4, t + 20));
  // Explicit Stop/format invalidation clears only the allowance; false -> true is a new edge.
  start_epoch(&s,3,4,t);
  assert(s.epoch != oldEpoch);
  assert(!oneios_pool_startup_accept(&s, oldEpoch, true, 3, 4, t, pool, nv12));
  assert(s.armed); // old allocation must not invalidate a newer recording
  oneios_pool_startup_cancel(&s);
  assert(!oneios_pool_startup_recording(&s, true, true, true, 5, 6, t));
  assert(!s.armed);
  start_epoch(&s,5,6,t);
  oneios_pool_startup_frame(&s, true, 5, 6, t);
  assert(!oneios_pool_startup_retry(&s, true, true, 5, 7, t, pool, nv12));
  assert(!s.armed);
  start_epoch(&s,5,6,t);
  oneios_pool_startup_frame(&s, true, 5, 6, t);
  assert(!oneios_pool_startup_retry(&s, true, true, 7, 6, t, pool, nv12));
  assert(!s.armed);
  // The extra bytes cap is computed from aligned backing size, never a nominal FPS multiplier.
  start_epoch(&s,5,6,t);
  for (unsigned i = 0; i < OneIOSPoolFrames; ++i) {
    oneios_pool_startup_frame(&s, true, 5, 6, t);
    assert(oneios_pool_startup_retry(&s, true, true, 5, 6, t, pool, OneIOSPoolSampleBytes) ==
           OneIOSPoolBase + OneIOSPoolExtra);
  }
  assert(!oneios_pool_startup_retry(&s, true, true, 5, 6, t, pool, nv12));
  oneios_pool_startup_frame(&s, true, 5, 6, t);
  assert(!s.armed);
  start_epoch(&s,5,6,t);
  oneios_pool_startup_frame(&s, true, 5, 6, t);
  assert(!oneios_pool_startup_retry(&s, true, true, 5, 6, second, pool, nv12));
  assert(!s.armed); // strict monotonic deadline
  start_epoch(&s,5,6,t);
  oneios_pool_startup_frame(&s, true, 5, 6, t);
  assert(!oneios_pool_startup_retry(&s, false, true, 5, 6, t, pool, nv12));
  assert(!s.armed);
  oneios_pool_startup_recording(&s, true, false, true, 5, 6, t);
  assert(!oneios_pool_startup_recording(&s, true, true, true, 5, 6, 0)); // no clock
  start_epoch(&s,5,6,t);
  oneios_pool_startup_frame(&s, true, 5, 6, t);
  assert(oneios_pool_startup_retry(&s, true, true, 5, 6, t, pool, nv12));
  assert(!oneios_pool_startup_accept(&s, s.epoch, true, 5, 6, second, pool, nv12));
  assert(!s.armed);
  oneios_pool_startup_recording(&s, true, false, true, 5, 6, t);
  s.epoch = UINT64_MAX;
  assert(!oneios_pool_startup_recording(&s, true, true, true, 5, 6, t));
  return 0;
}
