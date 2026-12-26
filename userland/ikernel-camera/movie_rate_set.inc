// SPDX-License-Identifier: GPL-3.0-or-later
static bool oneios_profiled_movie_locked(const struct StreamState *state) {
  return oneios_has_movie_contract(state->zoomInventory.hasModeTable, state->separateVideoTransport,
                                   state->zoomVideoMode != 0);
}

// Called with the stream lock held, on profiled named Video formats only.
static int oneios_set_movie_rate_locked(struct StreamState *state, CFTypeRef value,
                                        enum OneIOSRateSide side, int *retired) {
  *retired = -1;
  if (value == kCFNull) value = NULL;
  if (value && CFGetTypeID(value) != CFNumberGetTypeID()) return -12780;
  double v = value ? [(NSNumber *)value doubleValue] : 0;
  if (!oneios_role_bit(state->role) || !oneios_profiled_movie_locked(state)) return -12784;
  int indices[ONEIOS_MOVIE_RATE_COUNT];
  unsigned available = 0;
  for (unsigned r = 0; r < ONEIOS_MOVIE_RATE_COUNT; ++r) {
    indices[r] = -1;
    int nominal = oneios_movie_rates[r];
    int actual = oneios_movie_capture_rate(state->videoWidth, state->videoHeight, nominal, state->fhd25Alias);
    if (!actual) continue;
    uint16_t tuple = oneios_video_tuple(state->videoWidth, state->videoHeight, actual);
    if (!oneios_can_configure_movie_tuple(&state->zoomInventory, state->role, state->physicalRole,
        tuple, state->standbyVideoModes, state->separateVideoTransport, oneios_stream_busy_for_standby(state))) continue;
    for (NSUInteger i = 0; i < state->supportedFormats.count; ++i) {
      // Nominal24 and PAL25 share the transport but remain distinct selections
      // at the Fig API; never return the wrong named mode for a bound.
      if ([state->supportedFormats[i][@"VideoMaxFrameRate"] intValue] == nominal &&
          oneios_named_tuple(state->supportedFormats, state->videoFormatNames, (int)i, state->fhd25Alias) == tuple) {
        indices[r] = (int)i;
        available |= 1u << r;
        break;
      }
    }
  }
  oneios_scope_movie_bounds(&state->movieRateBounds, state->role, false);
  struct OneIOSRateBounds next = state->movieRateBounds;
  int fps = oneios_plan_movie_rate(&next, available, state->videoFPS, side, v);
  if (!fps) {
    // A refused pair cannot poison the next, independent graph transaction.
    state->movieRateBounds.side = OneIOSNoBound;
    state->movieRateBounds.deferred = 0;
    return -12784;
  }
  if (fps != state->videoFPS) {
    int index = -1;
    for (unsigned r = 0; r < ONEIOS_MOVIE_RATE_COUNT; ++r)
      if (oneios_movie_rates[r] == fps) index = indices[r];
    if (index < 0 || !oneios_select_format_locked(state, index, retired)) return -12784;
    state->zoomVideoMode = oneios_named_tuple(state->supportedFormats, state->videoFormatNames, index, state->fhd25Alias);
  }
  state->movieRateBounds = next;
  return 0;
}
