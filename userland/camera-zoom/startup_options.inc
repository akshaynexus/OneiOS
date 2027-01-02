// SPDX-License-Identifier: GPL-3.0-or-later
// All fields are little-endian on the arm64 guest/host wire. The final byte
// commits the complete v2 request: a split write must never open a transient
// stream using the previous/default lens. Legacy clients still omit markers.
static bool oneios_use_profiled_start(bool hasInventory, bool separateVideo, bool namedVideo) {
  return hasInventory && (separateVideo || namedVideo);
}

static size_t oneios_initial_options_with_raw(uint8_t out[32], bool v2, uint8_t role,
                                              const int wire[3], bool raw) {
  size_t n = 0;
  if (v2) out[n++] = 4; // Native lens-local zoom; begin options
  if (wire[0] > 0 && wire[1] > 0) {
    out[n++] = ONEIOS_OP_SET_SIZE; out[n++] = 8;
    uint32_t dims[] = {(uint32_t)wire[0], (uint32_t)wire[1]};
    memcpy(out+n, dims, 8); n += 8;
  }
  if (wire[2] > 0) {
    out[n++] = ONEIOS_OP_SET_FPS; out[n++] = 4;
    uint32_t fps = (uint32_t)wire[2];
    memcpy(out+n, &fps, 4); n += 4;
  }
  if (raw) out[n++] = 3; // independent sensor RAW still lane (not PRIVATE)
  out[n++] = 2; // preview feedback, required even for PRIVATE
  if (v2 || (role != ONEIOS_ROLE_FRONT && role != ONEIOS_ROLE_WIDE)) {
    out[n++] = ONEIOS_OP_SELECT_ROLE; out[n++] = 1; out[n++] = role;
  }
  if (v2) out[n++] = 6; // options complete
  return n;
}


static size_t oneios_initial_options(uint8_t out[32], bool v2, uint8_t role, const int wire[3]) {
  return oneios_initial_options_with_raw(out, v2, role, wire, true);
}
