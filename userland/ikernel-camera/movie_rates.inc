// SPDX-License-Identifier: GPL-3.0-or-later
#include <math.h>
#include <stdbool.h>
#include <stdlib.h>

// Fig may write the two scalar limits separately, in either order. Keep its
// requested interval separate from the effective rate returned by GetProperty.
// A shared Photo/Video profile can name its default "1080p30" even when
// taking stills. Only the profile's dedicated movie transport proves intent.
static bool oneios_has_movie_contract(bool hasModeTable, bool separateVideo, bool namedVideo) {
  return hasModeTable && separateVideo && namedVideo;
}

// 25 is an optional FHD PAL UI alias backed by physical 24; its bit is
// appended so existing actual-rate masks remain unchanged.
static const int oneios_movie_rates[] = {24, 30, 60, 120, 25};
#define ONEIOS_MOVIE_RATE_COUNT (sizeof(oneios_movie_rates)/sizeof(*oneios_movie_rates))

// Convert only a declared full-HD alias. Physical mode masks and the camera
// wire protocol never acquire a 25fps bit, and input timestamps stay real.
static int oneios_movie_capture_rate(int width, int height, int nominal, bool fhd25Alias) {
  // Unmarked legacy/shared transports retain their prior rate handling.
  return nominal == 25 && fhd25Alias && width == 1920 && height == 1080 ? 24 : nominal;
}
enum OneIOSRateSide { OneIOSNoBound, OneIOSMinimum, OneIOSMaximum };
struct OneIOSRateBounds {
  double min, max, deferred; // zero releases that bound; not a request for 0 fps
  enum OneIOSRateSide side;  // first half of a shift across the previously accepted interval
  unsigned role;             // bounds belong to one physical lens
};

// Fig may reassert FormatIndex between separate writes to the two frame-rate
// endpoints. An unchanged index is not a new transaction. A different format
// or physical lens is: do not apply a pending bound from the previous mode.
static void oneios_scope_movie_bounds(struct OneIOSRateBounds *bounds, unsigned role, bool changedFormat) {
  if (changedFormat || bounds->role != role)
    *bounds = (struct OneIOSRateBounds){.role = role};
}

static int oneios_choose_movie_rate(unsigned available, int current, double min, double max) {
  int best = 0;
  for (unsigned i = 0; i < ONEIOS_MOVIE_RATE_COUNT; ++i) {
    int fps = oneios_movie_rates[i];
    if (!(available & (1u << i)) || fps < min || (max > 0 && fps > max)) continue;
    if (!best || abs(fps - current) < abs(best - current)) best = fps;
  }
  return best;
}

// Returns 0 on refusal, otherwise the selected rate (including an unchanged
// rate while waiting for the other half). No caller-visible mutation on refusal.
static int oneios_plan_movie_rate(struct OneIOSRateBounds *bounds, unsigned available, int current,
                                  enum OneIOSRateSide side, double value) {
  if ((side != OneIOSMinimum && side != OneIOSMaximum) || !isfinite(value) || value < 0) return 0;
  bool lower = side == OneIOSMinimum;
  if (!oneios_choose_movie_rate(available, current, lower ? value : 0, lower ? 0 : value)) return 0;
  struct OneIOSRateBounds next = *bounds;
  bool paired = next.side != OneIOSNoBound && next.side != side;
  if (paired) {
    if (next.side == OneIOSMinimum) next.min = next.deferred;
    else next.max = next.deferred;
  }
  if (lower) next.min = value;
  else next.max = value;
  int selected = oneios_choose_movie_rate(available, current, next.min, next.max);
  if (!selected) {
    // A legitimate endpoint can cross the OLD opposite endpoint (e.g.
    // [30,30] -> set min=60 -> set max=60). Keep the live session intact.
    // Reject a completed empty interval rather than substituting another rate.
    if (paired || !next.max || next.min <= next.max) return 0;
    bounds->side = side;
    bounds->deferred = value;
    return current;
  }
  next.side = OneIOSNoBound;
  next.deferred = 0;
  *bounds = next;
  return selected;
}
