// SPDX-License-Identifier: GPL-3.0-or-later
static void send_target_fps_locked(struct StreamState *state) {
  // The pinned provider calls this after publishing Start as well as on a rate write.
  // A previous Photo maximum is an AE hint, not an override for a named movie tuple.
  if (!state->control || !state->requestedMaxFps || oneios_profiled_movie_locked(state)) return;
  // Normal native Photo already negotiated its still-capable session (including
  // an optional logical group). A standalone SET_FPS would renegotiate that
  // contract and the host would close a committed logical stream. AE bounds
  // remain cached for Fig; never send this hint, even before the group ACK.
  if (state->photoStillRequested) return;
  // The native shared 1080p30 startup deliberately chose a still-capable
  // reader. A standalone SET_FPS after its atomic startup is not a new
  // movie contract and can invalidate the native peer before its header.
  if (state->wireNativeStart && !state->separateVideoTransport) return;
  int cap = state->videoFPS > 0 ? state->videoFPS : (state->maxFrameRate >= 60 ? 60 : 30);
  int fps = MIN(state->requestedMaxFps, cap);
  if (fps <= 0 || fps == state->wireFPS) return;
  oneios_send_u32_ctrl(state->control - 1, ONEIOS_OP_SET_FPS, (uint32_t)fps);
  state->wireFPS = fps;
}
