// SPDX-License-Identifier: GPL-3.0-or-later
// Host fixture for the exact decision code compiled into the guest provider.
#include <assert.h>
#include <stdint.h>
#include "movie_rates.inc"
#include "movie_outputs.inc"

// Include the same legacy sender used by the generated provider. Recreate the
// order on a real Start: the new tuple is already on the wire when the pinned
// guest replays a previously stored Photo AE hint.
struct StreamState {
  int control, requestedMaxFps, videoFPS, maxFrameRate, wireFPS;
  bool hasModeTable, separateVideoTransport, namedVideo, wireNativeStart, photoStillRequested;
};
static bool oneios_profiled_movie_locked(const struct StreamState *s) {
  return oneios_has_movie_contract(s->hasModeTable, s->separateVideoTransport, s->namedVideo);
}
#define MIN(a,b) ((a) < (b) ? (a) : (b))
#define ONEIOS_OP_SET_FPS 0x25u
static unsigned sent, last;
static void oneios_send_u32_ctrl(int fd, unsigned opcode, uint32_t fps) {
  assert(fd == 3 && opcode == ONEIOS_OP_SET_FPS); ++sent; last = fps;
}
#include "legacy_rate_replay.inc"
#define ONEIOS_OP_SELECT_ROLE 0x10u
#define ONEIOS_OP_SET_SIZE 0x22u
#define ONEIOS_ROLE_WIDE 1u
#define ONEIOS_ROLE_FRONT 2u
#include <string.h>
#include "../camera-zoom/startup_options.inc"

static void shared_default_keeps_raw_and_native_lens(void) {
  int wire[3]={1920,1080,oneios_profiled_wire_rate(true,false,true,1920,1080,30)};
  uint8_t bytes[32]={0};
  assert(oneios_use_profiled_start(true,false,true)); // lens-local role negotiation
  size_t n=oneios_initial_options(bytes,true,ONEIOS_ROLE_WIDE,wire);
  size_t i=0;
  assert(bytes[i++]==4); // native lens options
  assert(bytes[i++]==ONEIOS_OP_SET_SIZE && bytes[i++]==8);
  uint32_t dims[2];memcpy(dims,bytes+i,sizeof(dims));i+=sizeof(dims);
  assert(dims[0]==1920 && dims[1]==1080);
  assert(bytes[i++]==3 && bytes[i++]==2); // RAW and feedback, not SET_FPS
  assert(bytes[i++]==ONEIOS_OP_SELECT_ROLE && bytes[i++]==1 && bytes[i++]==ONEIOS_ROLE_WIDE);
  assert(bytes[i++]==6 && i==n); // no fixed movie FPS or changed startup ABI
}


static void stale_photo_ae_must_not_override_movie_start(void) {
  struct StreamState s = {.control=4, .requestedMaxFps=30, .maxFrameRate=60,
                          .hasModeTable=true, .separateVideoTransport=true};
  send_target_fps_locked(&s);
  assert(sent == 1 && last == 30 && s.wireFPS == 30); // ordinary Photo
  s.namedVideo = true;
  const int rates[] = {60,24,30};
  for (unsigned i=0; i<sizeof(rates)/sizeof(*rates); ++i) {
    s.videoFPS = s.wireFPS = rates[i]; // accepted atomic Start
    send_target_fps_locked(&s);
    assert(sent == 1 && s.wireFPS == rates[i]);
  }
  s.namedVideo = false; s.videoFPS = s.wireFPS = 0; // next Photo Start
  send_target_fps_locked(&s);
  assert(sent == 2 && last == 30 && s.wireFPS == 30);
  send_target_fps_locked(&s);
  assert(sent == 2); // unchanged wire rate stays coalesced
  // New atomic Photo starts without fixed FPS; even before an optional ACK,
  // its cached 24..30 AE bounds must never generate a native SET_FPS command.
  s.wireNativeStart = true; s.photoStillRequested = true; s.wireFPS = 0;
  send_target_fps_locked(&s);
  assert(sent == 2 && s.wireFPS == 0);
  s.requestedMaxFps = 24;
  send_target_fps_locked(&s);
  assert(sent == 2 && s.wireFPS == 0);
  // Negotiation is per connection. The older physical/native-Photo startup
  // without marker12 keeps its existing AE hint behavior.
  s.photoStillRequested = false; s.requestedMaxFps = 30;
  send_target_fps_locked(&s);
  assert(sent == 3 && last == 30 && s.wireFPS == 30);
  s.namedVideo = true; s.separateVideoTransport = false; s.wireNativeStart = false; s.wireFPS = 0;
  send_target_fps_locked(&s);
  assert(sent == 4 && last == 30); // shared legacy Photo/Video still accepts AE
  s.wireNativeStart = true; s.wireFPS = 0;
  send_target_fps_locked(&s);
  assert(sent == 4 && s.wireFPS == 0); // native shared startup stays still-capable
}

int main(void) {
  stale_photo_ae_must_not_override_movie_start();
  shared_default_keeps_raw_and_native_lens();
  // Non-S26 shared default can be Photo, so no fixed Video socket.
  assert(!oneios_profiled_wire_rate(true,false,true,1920,1080,30));
  assert(!oneios_profiled_wire_rate(true,false,false,1920,1080,30));
  assert(oneios_profiled_wire_rate(true,false,true,1920,1080,60)==60);
  assert(oneios_profiled_wire_rate(true,false,true,3840,2160,30)==30);
  assert(oneios_profiled_wire_rate(true,true,true,1920,1080,30)==30);
  assert(!oneios_profiled_wire_rate(true,true,false,1920,1080,30));
  assert(!oneios_profiled_wire_rate(false,false,true,1920,1080,30));
  assert(oneios_has_movie_contract(true,true,true)); // separates Photo and named Video
  assert(!oneios_has_movie_contract(true,false,true)); // legacy can call shared Photo format "1080p30"
  assert(!oneios_has_movie_contract(true,true,false)); // dedicated still session
  assert(!oneios_has_movie_contract(false,true,true)); // unknown capabilities
  const unsigned fhd = 7u; // normal wide 1920x1080: 24/30/60, NOT 120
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

  // 25 and 100 never become fixed-rate requests. In either order a
  // bound may be accepted while retaining the current stream, but the
  // completed interval must be rejected rather than translated to 24/60.
  const int unsupported[] = {25,100};
  for (unsigned i = 0; i < sizeof(unsupported)/sizeof(*unsupported); ++i)
    for (int minimumFirst = 0; minimumFirst <= 1; ++minimumFirst) {
      struct OneIOSRateBounds b = {.min=30,.max=30};
      enum OneIOSRateSide first = minimumFirst ? OneIOSMinimum : OneIOSMaximum;
      enum OneIOSRateSide last = minimumFirst ? OneIOSMaximum : OneIOSMinimum;
      int a = oneios_plan_movie_rate(&b,fhd,30,first,unsupported[i]);
      int z = oneios_plan_movie_rate(&b,fhd,30,last,unsupported[i]);
      assert(a == 0 || a == 30);
      assert(z == 0 || z == 30);
      assert(!a || !z);
    }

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
