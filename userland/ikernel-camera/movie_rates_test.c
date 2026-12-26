// SPDX-License-Identifier: GPL-3.0-or-later
// Host fixture for the exact decision code compiled into the guest provider.
#include <assert.h>
#include "movie_rates.inc"
#include "movie_outputs.inc"

int main(void) {
  assert(oneios_has_movie_contract(true,true,true)); // separates Photo and named Video
  assert(!oneios_has_movie_contract(true,false,true)); // legacy can call shared Photo format "1080p30"
  assert(!oneios_has_movie_contract(true,true,false)); // dedicated still session
  assert(!oneios_has_movie_contract(false,true,true)); // unknown capabilities
  const unsigned fhd = 7u; // normal wide 1920x1080: 24/30/60, NOT 120
  assert(oneios_movie_capture_rate(1920,1080,25,true) == 24);
  assert(oneios_movie_capture_rate(1920,1080,25,false) == 25);
  assert(oneios_movie_capture_rate(1280,720,25,true) == 25);
  assert(oneios_movie_capture_rate(3840,2160,25,true) == 25);
  assert(oneios_movie_capture_rate(1920,1080,24,true) == 24);
  assert(oneios_movie_capture_rate(3840,2160,30,true) == 30);
  assert(oneios_movie_capture_rate(1920,1080,60,true) == 60);
  for (unsigned from = 0; from < 3; ++from) for (unsigned to = 0; to < 3; ++to)
    for (int minimumFirst = 0; minimumFirst <= 1; ++minimumFirst) {
      int current = oneios_movie_rates[from], target = oneios_movie_rates[to];
      struct OneIOSRateBounds b = {.min = current, .max = current};
      enum OneIOSRateSide a = minimumFirst ? OneIOSMinimum : OneIOSMaximum;
      enum OneIOSRateSide z = minimumFirst ? OneIOSMaximum : OneIOSMinimum;
      int intermediate = oneios_plan_movie_rate(&b, fhd, current, a, target);
      assert(intermediate == current || intermediate == target);
      int actual = oneios_plan_movie_rate(&b, fhd, intermediate, z, target);
      assert(actual == target && b.min == target && b.max == target && b.side == OneIOSNoBound);
      assert((intermediate != current) + (actual != intermediate) == (target != current));
      assert(oneios_plan_movie_rate(&b, fhd, actual, a, target) == actual);
    }

  // PAL is a separate nominal index at the Fig layer; actual 24 and the
  // alias both resolve to one physical FHD24 mode. Exercise the complete
  // paired min/max transition matrix including the alias in either order.
  const unsigned pal = fhd | (1u << 4);
  const int nominalRates[] = {24, 25, 30, 60};
  for (unsigned from = 0; from < 4; ++from) for (unsigned to = 0; to < 4; ++to)
    for (int minimumFirst = 0; minimumFirst <= 1; ++minimumFirst) {
      int current = nominalRates[from], target = nominalRates[to];
      struct OneIOSRateBounds p = {.min = current, .max = current};
      enum OneIOSRateSide a = minimumFirst ? OneIOSMinimum : OneIOSMaximum;
      enum OneIOSRateSide z = minimumFirst ? OneIOSMaximum : OneIOSMinimum;
      int intermediate = oneios_plan_movie_rate(&p, pal, current, a, target);
      assert(intermediate && oneios_plan_movie_rate(&p, pal, intermediate, z, target) == target);
      assert(p.min == target && p.max == target && p.side == OneIOSNoBound);
    }
  struct OneIOSRateBounds noPal = {.min = 30, .max = 30};
  assert(oneios_plan_movie_rate(&noPal, fhd, 30, OneIOSMaximum, 25) == 30);
  assert(!oneios_plan_movie_rate(&noPal, fhd, 30, OneIOSMinimum, 25));

  // A high upper ceiling is not a 120-fps request; an actual fixed 120 is
  // rejected in either order without moving the effective live rate.
  struct OneIOSRateBounds b = {.min = 30, .max = 30};
  assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMaximum, 120) == 30);
  assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMinimum, 120) == 0);
  assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMinimum, 60) == 60);
  b = (struct OneIOSRateBounds){.min = 30, .max = 30};
  assert(!oneios_plan_movie_rate(&b, fhd, 30, OneIOSMinimum, 120));
  assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMaximum, 120) == 30);
  assert(oneios_plan_movie_rate(&b, 3u, 30, OneIOSMinimum, 60) == 0); // same optic at 4K
  b = (struct OneIOSRateBounds){0};
  assert(oneios_plan_movie_rate(&b, 15u, 30, OneIOSMinimum, 120) == 120); // independently supported
  b = (struct OneIOSRateBounds){0};
  assert(oneios_plan_movie_rate(&b, fhd, 60, OneIOSMaximum, 30) == 30); // a lone ceiling takes effect
  assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMaximum, 0) == 30);  // release does not jump
  assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMinimum, 0) == 30);
  assert(!oneios_plan_movie_rate(&b, fhd, 30, OneIOSMaximum, NAN));
  assert(!oneios_plan_movie_rate(&b, fhd, 30, OneIOSMaximum, INFINITY));
  assert(!oneios_plan_movie_rate(&b, fhd, 30, OneIOSMinimum, -30));
  assert(!oneios_plan_movie_rate(&b, 0u, 30, OneIOSMinimum, 30));
  b = (struct OneIOSRateBounds){.min = 30, .max = 30};
  assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMinimum, 60) == 30 && b.side == OneIOSMinimum);
  assert(!oneios_plan_movie_rate(&b, fhd, 30, OneIOSMaximum, 24));
  assert(b.min == 30 && b.max == 30);
  // Fig reasserts FormatIndex while configuring a port. Dropping the first
  // deferred endpoint here used to acknowledge the second but stay at 30.
  const int targets[] = {24, 60};
  for (size_t i = 0; i < sizeof(targets)/sizeof(*targets); ++i) {
    int target = targets[i];
    enum OneIOSRateSide first = target < 30 ? OneIOSMaximum : OneIOSMinimum;
    enum OneIOSRateSide last = first == OneIOSMinimum ? OneIOSMaximum : OneIOSMinimum;
    b = (struct OneIOSRateBounds){.min = 30, .max = 30, .role = 1};
    assert(oneios_plan_movie_rate(&b, fhd, 30, first, target) == 30 && b.side == first);
    oneios_scope_movie_bounds(&b, 1, false); // same physical lens and index
    assert(oneios_plan_movie_rate(&b, fhd, 30, last, target) == target);
    assert(b.min == target && b.max == target);
  }
  // A replacement mode or another physical lens must NOT inherit the request.
  for (int lensChange = 0; lensChange <= 1; ++lensChange) {
    b = (struct OneIOSRateBounds){.min = 30, .max = 30, .role = 1};
    assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMinimum, 60) == 30);
    unsigned role = lensChange ? 4u : 1u;
    oneios_scope_movie_bounds(&b, role, !lensChange);
    assert(b.role == role && b.side == OneIOSNoBound && !b.min && !b.max && !b.deferred);
    assert(oneios_plan_movie_rate(&b, fhd, 30, OneIOSMaximum, 60) == 30);
  }
  unsigned ps = OneIOSPrimary | OneIOSStill;
  assert(oneios_movie_missing_only_still(ps, 1, false));
  assert(oneios_movie_missing_only_still(ps | OneIOSSecondary, 2, false));
  assert(!oneios_movie_missing_only_still(ps | OneIOSSecondary, 1, false)); // enabled recorder absent
  assert(!oneios_movie_missing_only_still(ps | OneIOSIntermediate, 1, false));
  assert(!oneios_movie_missing_only_still(ps, 0, false)); // no preview
  assert(!oneios_movie_missing_only_still(OneIOSStill, 1, true)); // shutter-only is not preview
  assert(!oneios_movie_missing_only_still(OneIOSSecondary | OneIOSStill, 1, false));
  assert(!oneios_movie_missing_only_still(ps | OneIOSSidecar, 1, false));
  assert(!oneios_movie_missing_only_still(ps, 1, true)); // bound still cannot count for primary
  assert(oneios_movie_realtime_ready(ps | OneIOSSecondary, 3, true)); // still joins after open
  assert(!oneios_movie_realtime_ready(ps | OneIOSSecondary, 2, true)); // recorder disappeared meanwhile
  assert(oneios_movie_realtime_ready(OneIOSPrimary | OneIOSSecondary, 2, false)); // still intentionally disabled
  assert(!oneios_movie_realtime_ready(OneIOSStill, 1, true));
  assert(!oneios_movie_realtime_ready(OneIOSPrimary | OneIOSSecondary, 1, false));
  assert(oneios_movie_realtime_ready(OneIOSSecondary, 1, false)); // a complete recorder-only graph is not preview
  assert(oneios_movie_realtime_ready(ps | OneIOSSidecar, 2, true));
  assert(!oneios_movie_realtime_ready(ps | OneIOSSecondary | OneIOSSidecar, 2, true));
  assert(!oneios_movie_realtime_ready(OneIOSSidecar | OneIOSStill, 1, true));
  assert(!oneios_movie_realtime_ready(ps | OneIOSMalformed, 2, true));
  return 0;
}
