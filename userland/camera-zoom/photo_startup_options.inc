// SPDX-License-Identifier: GPL-3.0-or-later
// Atomic normal Photo, never a fixed movie. Keep RAW capability byte 3: the host
// decides whether RAW is actually selected, in which case it must not ACK logical Photo.
enum { OneIOSPhotoMaxPending = 16 }; // host still request queue depth
static inline size_t oneios_photo_startup_options_with_raw(uint8_t *out, size_t capacity, uint8_t role,
    const int wire[3], bool offerGroup, uint32_t milli, bool *groupRequested, bool raw) {
  *groupRequested = false;
  if (capacity < 32 || wire[2] || !oneios_role_bit(role)) return 0;
  size_t initial = oneios_initial_options_with_raw(out, true, role, wire, raw);
  size_t n = oneios_logical_zoom_suffix(out, initial, capacity-2, offerGroup && role != ONEIOS_ROLE_FRONT,
                                        milli, OneIOSPhotoLogicalRequest);
  *groupRequested = n != initial;
  out[n-1] = OneIOSSharedOptIn; out[n++] = OneIOSSharedPhotoOptIn; out[n++] = 6;
  return n;
}

static inline size_t oneios_photo_startup_options(uint8_t *out, size_t capacity, uint8_t role,
    const int wire[3], bool offerGroup, uint32_t milli, bool *groupRequested) {
  return oneios_photo_startup_options_with_raw(out,capacity,role,wire,offerGroup,milli,groupRequested,true);
}

// In a proven logical Photo session a single role byte describes only the
// immediately following shutter, never a preview or a later capture.
static inline bool oneios_photo_record_allowed(uint8_t tag, bool logical, int stillRole) {
  bool still = tag == 1 || tag == OneIOSSharedStill || tag == OneIOSHighresStill;
  if (stillRole >= 0) return still;
  if (tag == OneIOSPhotoStillRole) return logical;
  return !logical || (!still && tag != 3);
}
