// SPDX-License-Identifier: GPL-3.0-or-later
// Trusted role numbers come from the camera-link wire contract, not CameraUI enums.
// Q: which physical optic can produce this exact output? Only roles that
// really have a stream are added. A legacy profile can keep its old modes.
struct OneIOSZoomInventory {
  float base[6];                // native optical field relative to the rear wide
  float display[6];             // optional client detent in rear-wide units; NOT a HAL crop
  uint16_t modes[6];            // verified ordinary video tuples; not high-speed session modes
  uint8_t present, calibrated; // explicit optical + display mapping, not fallback defaults
  bool hasModeTable;
};

static uint8_t oneios_role_bit(unsigned role) {
  return role > 0 && role < 6 ? (uint8_t)(1u << role) : 0;
}

static uint16_t oneios_video_tuple(int w, int h, int fps) {
  int s = w == 1280 && h == 720 ? 0 : w == 1920 && h == 1080 ? 1 : w == 3840 && h == 2160 ? 2 : -1;
  int r = fps == 24 ? 0 : fps == 30 ? 1 : fps == 60 ? 2 : fps == 120 ? 3 : -1;
  return s >= 0 && r >= 0 ? (uint16_t)(1u << (4*s+r)) : (uint16_t)0x8000;
}

// Spare bit 15 denotes an invalid tuple, never a camera mode. The graph-only
// exception is deliberately restricted to 4K at 24/30/60, not high-speed or Photo.
#define ONEIOS_STANDBY_UHD_MASK ((uint16_t)((1u << 8) | (1u << 9) | (1u << 10)))
static bool oneios_valid_movie_tuple(uint16_t mode) {
  return mode && !(mode & (mode - 1u)) && (mode & 0x0fffu);
}

static bool oneios_role_supports_movie(const struct OneIOSZoomInventory *routes,
                                      unsigned role, uint16_t mode) {
  if (!mode) return true; // Photo has no fixed movie tuple.
  if (!routes->hasModeTable) return true; // Legacy graphs keep their contract.
  return oneios_valid_movie_tuple(mode) && oneios_role_bit(role) && (routes->modes[role] & mode);
}

static bool oneios_is_standby_constituent(unsigned role) {
  return role == ONEIOS_ROLE_ULTRAWIDE || role == ONEIOS_ROLE_TELE3 || role == ONEIOS_ROLE_TELE5;
}

// BW configures all constituent ports before it marks the secondary as standby.
// An unsupported actual role may accept only a marked UHD graph row on its own
// idle secondary stream. Never retire an active transport for that exception.
static bool oneios_can_configure_movie_tuple(const struct OneIOSZoomInventory *routes,
    unsigned role, unsigned physicalRole, uint16_t mode, uint16_t standbyModes,
    bool dedicated, bool active) {
  if (!mode) return true;
  if (!routes->hasModeTable) return !(mode & standbyModes);
  if (oneios_role_supports_movie(routes, role, mode)) return true;
  return dedicated && !active && role == physicalRole && oneios_is_standby_constituent(physicalRole) &&
      oneios_valid_movie_tuple(mode) && (mode & standbyModes & ONEIOS_STANDBY_UHD_MASK);
}

// Called only for a real socket open, not a group's no-op standby Start. A
// graph-only declaration may never substitute for independent route evidence.
static bool oneios_can_open_movie_tuple(const struct OneIOSZoomInventory *routes,
    unsigned role, uint16_t mode, uint16_t standbyModes) {
  if (mode && (mode & standbyModes) && !routes->hasModeTable) return false;
  return oneios_role_supports_movie(routes, role, mode);
}

// A logical group uses the same Fig telephoto port for both Samsung tele
// lenses. Only a group echo can preserve the already selected 5x lens.
static uint8_t oneios_effective_group_role(unsigned currentRole, unsigned requestedRole, bool grouped) {
  if (!oneios_role_bit(requestedRole)) return 0;
  return grouped && currentRole == ONEIOS_ROLE_TELE5 && requestedRole == ONEIOS_ROLE_TELE3
      ? ONEIOS_ROLE_TELE5 : (uint8_t)requestedRole;
}

static bool oneios_group_movie_route_allowed(const struct OneIOSZoomInventory *routes,
    uint8_t members, unsigned role, uint16_t mode, uint16_t standbyModes) {
  return oneios_role_bit(role) && (routes->present & members & oneios_role_bit(role)) &&
      oneios_can_open_movie_tuple(routes, role, mode, standbyModes);
}

static float oneios_optical_base(const struct OneIOSZoomInventory *routes, unsigned role) {
  return (routes->present & oneios_role_bit(role)) ? routes->base[role] : 0;
}

// Legacy and non-profiled devices express every client zoom directly in optical
// units. A profiled detent is a separate coordinate: e.g. the 0.6× button is
// the native 13/23 field, not a request to digitally crop it to 0.6.
static float oneios_display_base(const struct OneIOSZoomInventory *routes, unsigned role) {
  float optical = oneios_optical_base(routes, role);
  return optical > 0 && routes->display[role] > 0 ? routes->display[role] : optical;
}

static bool oneios_at_detent(float wanted, float anchor) {
  return fabsf(wanted - anchor) <= anchor * 0.00001f;
}

// Interpolate between native fields in the current device's coordinate system
// (dual, dual-wide and triple have different members). At the four stops this
// returns the actual optic; between stops it avoids a framing jump when the
// physical lens changes. No fabrication of an unavailable fifth rear lens.
static float oneios_optical_for_display(const struct OneIOSZoomInventory *routes,
                                        uint8_t members, float wanted) {
  float low = 0, high = 0, lowOptical = 0, highOptical = 0;
  bool calibratedDisplay = false;
  if (!isfinite(wanted) || wanted <= 0 || wanted > 100) return 0;
  for (unsigned role = 1; role < 6; ++role) {
    if (role == ONEIOS_ROLE_FRONT || !(members & oneios_role_bit(role))) continue;
    float d = oneios_display_base(routes, role);
    if (!(d > 0)) continue;
    float optical = oneios_optical_base(routes, role);
    calibratedDisplay |= routes->display[role] > 0;
    if (oneios_at_detent(wanted, d)) return routes->display[role] > 0 ? optical : wanted;
    if (d < wanted && d > low) { low = d; lowOptical = optical; }
    if (d > wanted && (!high || d < high)) { high = d; highOptical = optical; }
  }
  if (!calibratedDisplay) return wanted;
  if (low && high) return lowOptical + (highOptical-lowOptical) * ((wanted-low)/(high-low));
  if (low) return lowOptical * (wanted/low);
  if (high) return highOptical * (wanted/high);
  return 0;
}

// BW consumes one logical Back port. Its effective base must be in CLIENT
// units and apply to the lens that delivered the buffer, not the requested
// one. Thus BW's totalZoom/base and the provider's per-frame crop agree during
// asynchronous physical switches as well as at native and digital detents.
static float oneios_feedback_client_base(const struct OneIOSZoomInventory *routes,
                                          unsigned role, float display, float optical) {
  float base = oneios_optical_base(routes, role);
  if (!(base > 0)) return 0;
  if (!(routes->display[role] > 0)) return base; // unmodified optical client coordinate
  if (display > 0 && display <= 100 && optical > 0) return display / fmaxf(1.0f, fminf(20.0f, optical / base));
  return oneios_display_base(routes, role);
}

// A switchable group may crop a wider member between detents. A button for a
// known physical member is never such a crop when its current video tuple is
// unavailable. Keep this check at the BW setter boundary, not only in routing.
static bool oneios_refuses_detent(const struct OneIOSZoomInventory *routes, uint8_t members,
                                  uint16_t mode, float wanted) {
  if (!mode || !routes->hasModeTable || !isfinite(wanted) || wanted <= 0) return false;
  for (unsigned role = 1; role < 6; ++role) {
    if (role == ONEIOS_ROLE_FRONT || !(members & routes->present & oneios_role_bit(role))) continue;
    float d = routes->display[role];
    if (d > 0 && oneios_at_detent(wanted, d) && !(routes->modes[role] & mode)) return true;
  }
  return false;
}

static uint8_t oneios_choose_zoom_role(const struct OneIOSZoomInventory *routes,
                                       uint8_t members, uint16_t mode, float wanted) {
  if (!(wanted > 0) || !isfinite(wanted) || oneios_refuses_detent(routes, members, mode, wanted)) return 0;
  float bestBase = 0, minBase = 0;
  uint8_t best = 0, smallest = 0;
  for (uint8_t role = 1; role < 6; role++) {
    if (role == ONEIOS_ROLE_FRONT || !(members & oneios_role_bit(role))) continue;
    float base = oneios_display_base(routes, role);
    if (!(base > 0)) continue;
    if (!smallest || base < minBase) { smallest = role; minBase = base; }
    if (mode && routes->hasModeTable && !(routes->modes[role] & mode)) continue;
    if ((base < wanted || oneios_at_detent(wanted, base)) && base > bestBase) { best = role; bestBase = base; }
  }
  if (best) return best;
  // Clamp below the physical lower end only if that lens itself can do the
  // requested mode. A tele-only tuple must not pretend to be a wider view.
  if (smallest && (!mode || !routes->hasModeTable || (routes->modes[smallest] & mode))) return smallest;
  return 0;
}

// Confirmed unbound logical Video at this fd's exact tuple. The rear mask is
// topology, NOT a claim which lens served this zoom nor a per-lens mode table.
enum { OneIOSLogicalRequest = 9, OneIOSLogicalReady = 7,
       OneIOSPrivateLogicalRequest = 11, OneIOSPrivateLogicalReady = 8,
       OneIOSPhotoLogicalRequest = 13, OneIOSPhotoLogicalReady = 11, OneIOSPhotoStillRole = 12,
       OneIOSAppliedZoomRequest = 14, OneIOSAppliedZoomFrame = 13,
       OneIOSLogicalRearRoles = (1u << ONEIOS_ROLE_WIDE) | (1u << ONEIOS_ROLE_ULTRAWIDE) |
                                (1u << ONEIOS_ROLE_TELE3) | (1u << ONEIOS_ROLE_TELE5) };
static inline size_t oneios_logical_offer(uint8_t *opts, size_t n, size_t cap, bool eligible) {
  if (eligible && n > 1 && n < cap && opts[0] == 4 && opts[n-1] == 6) {
    opts[n-1] = OneIOSLogicalRequest; opts[n++] = 6;
  }
  return n;
}

// Keep every byte below 0x10 and outside previous controls. An older reader
// must ignore a non-neutral offer entirely, never ACK its default 1x instead.
// The explicit seven base-4 digits encode milli zoom, including between stops.
static inline size_t oneios_logical_zoom_suffix(uint8_t *opts,size_t n,size_t cap,
                                                bool eligible,uint32_t milli,uint8_t request) {
  if (!eligible || milli < 600 || milli > 5000 || n < 2 || n > cap ||
      cap-n < 8 || opts[0] != 4 || opts[n-1] != 6) return n;
  opts[n-1] = request;
  for (int shift = 12; shift >= 0; shift -= 2) opts[n++] = (uint8_t)(12u+((milli >> shift) & 3u));
  opts[n++] = 6;
  return n;
}

static inline size_t oneios_logical_offer_zoom(uint8_t *opts,size_t n,size_t cap,
                                              bool eligible,uint32_t milli) {
  return milli == 1000 ? oneios_logical_offer(opts,n,cap,eligible)
                       : oneios_logical_zoom_suffix(opts,n,cap,eligible,milli,10);
}

// Required PRIVATE group uses an independent option and ACK, even at 1x.
static inline size_t oneios_private_logical_offer(uint8_t *opts,size_t n,size_t cap,
                                                  bool eligible,uint32_t milli) {
  return oneios_logical_zoom_suffix(opts,n,cap,eligible,milli,OneIOSPrivateLogicalRequest);
}
// Optional outside the complete logical zoom digit suffix, immediately before READY.
// Older hosts ignore marker 14 and retain their existing logical image records.
static inline size_t oneios_offer_applied_zoom(uint8_t *opts, size_t n, size_t cap, bool logical) {
  if (logical && n > 1 && n < cap && opts[0] == 4 && opts[n-1] == 6) {
    opts[n-1] = OneIOSAppliedZoomRequest; opts[n++] = 6;
  }
  return n;
}

enum { OneIOSZoomWireUnknown, OneIOSZoomWireLegacy, OneIOSZoomWireApplied };
static inline bool oneios_valid_applied_zoom(uint32_t milli) {
  return !milli || (milli >= 600 && milli <= 5000);
}
// A new record is a one-image credit, never a live control or a stale hint.
// A Photo shutter may insert only its exact role record before its image.
static inline bool oneios_applied_zoom_record_allowed(uint8_t tag, bool offered, bool logical,
                                                      unsigned wire, int pending) {
  bool image = tag == 0 || tag == 1 || tag == 5 || tag == 6 || tag == 17;
  if (tag == OneIOSAppliedZoomFrame)
    return offered && logical && wire != OneIOSZoomWireLegacy && pending < 0;
  if (pending >= 0) return image || tag == OneIOSPhotoStillRole;
  return wire != OneIOSZoomWireApplied || (!image && tag != OneIOSPhotoStillRole && tag != 3);
}

static inline bool oneios_logical_ack_matches(uint8_t tag, bool privateRequested, bool photoRequested) {
  return !(privateRequested && photoRequested) &&
      tag == (privateRequested ? OneIOSPrivateLogicalReady : photoRequested ? OneIOSPhotoLogicalReady : OneIOSLogicalReady);
}

// PRIVATE is S26U-only; both preview and requested snapshots require a lease.
static inline bool oneios_private_payload_allowed(uint8_t tag,bool shared,bool ack,
                                                  bool arena,unsigned pending) {
  return ack && arena && shared && (tag==0 || (tag==1 && pending>0));
}
static inline bool oneios_logical_ack_valid(const uint8_t ack[2], bool offered, bool active) {
  return offered && !active && ack[0] == OneIOSLogicalRearRoles && (oneios_role_bit(ack[1]) & ack[0]);
}

// High-resolution Photo keeps the exact per-image role and applied ratio.
static inline bool oneios_hires_role_allowed(bool wide50, uint8_t role) {
  return (wide50 ? oneios_role_bit(ONEIOS_ROLE_WIDE) : OneIOSLogicalRearRoles) & oneios_role_bit(role);
}
static inline bool oneios_hires_applied_allowed(bool wide50, bool knownRequired, int milli) {
  return milli >= 0 && oneios_valid_applied_zoom((uint32_t)milli) &&
      (milli ? (!wide50 || milli==1000) : !knownRequired);
}

static inline uint32_t oneios_logical_milli(float display) {
  if (!isfinite(display) || display < .59999f || display > 100.f) return 0;
  return (uint32_t)lroundf(fminf(5.f, display) * 1000.f);
}

static inline bool oneios_logical_zoom_allowed(const struct OneIOSZoomInventory *routes,
                                        uint8_t members, uint8_t negotiated, float display) {
  if (negotiated != OneIOSLogicalRearRoles || !oneios_logical_milli(display)) return false;
  // The stock group contract is for its complete rear set, not a dual-only
  // group that happens to reuse Back's socket. Do not cross group namespaces.
  return (routes->present & members & negotiated) == OneIOSLogicalRearRoles;
}
