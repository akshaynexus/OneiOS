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
    int fps = oneios_movie_rates[r];
    uint16_t tuple = oneios_video_tuple(state->videoWidth, state->videoHeight, fps);
    const uint8_t effective = oneios_group_intended_role(state, tuple);
    if (!oneios_can_configure_movie_tuple(&state->zoomInventory, effective, state->physicalRole,
        tuple, state->standbyVideoModes, state->separateVideoTransport, oneios_stream_busy_for_standby(state)) &&
        !oneios_can_try_group_for_missing_physical(state, state->zoomGroupMask, effective, tuple) &&
        !oneios_prepare_private_master_shape(state,effective,tuple)) continue;
    for (NSUInteger i = 0; i < state->supportedFormats.count; ++i) {
      // Only select a real rate at the CURRENT dimensions. A bound alone
      // never changes the resolution or switches optics to satisfy a request.
      if (oneios_named_tuple(state->supportedFormats, state->videoFormatNames, (int)i) == tuple) {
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
    state->zoomVideoMode = oneios_named_tuple(state->supportedFormats, state->videoFormatNames, index);
  }
  state->movieRateBounds = next;
  return 0;
}
