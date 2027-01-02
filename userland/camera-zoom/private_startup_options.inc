// SPDX-License-Identifier: GPL-3.0-or-later
// Compose the entire PRIVATE request, not just the logical-option suffix.
// This fixed movie lane must opt out of RAW while preserving feedback,
// initial framing and dynamic shared NV12. No failed/old peer may downgrade
// it to the ordinary YUV or legacy copied-preview options.
static inline size_t oneios_private_startup_options(uint8_t *out, size_t capacity, bool eligible,
                                                     uint8_t role, const int wire[3], uint32_t milli) {
  if (!eligible || capacity < 32 || !(oneios_role_bit(role) & OneIOSLogicalRearRoles) ||
      !((wire[0] == 1920 && wire[1] == 1080) || (wire[0] == 3840 && wire[1] == 2160)) ||
      (wire[2] != 24 && wire[2] != 30 && wire[2] != 60)) return 0;
  size_t initial = oneios_initial_options_with_raw(out, true, role, wire, false);
  size_t logical = oneios_private_logical_offer(out, initial, capacity, true, milli);
  if (logical == initial) return 0;
  size_t shared = oneios_request_shared(out, logical, capacity, true);
  if (shared == logical) return 0;
  return shared;
}
