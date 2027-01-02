/* SPDX-License-Identifier: MIT */
#include "camera_zoom_mapping.h"

#include <math.h>

static bool near(double actual, double expected)
{
    return isfinite(actual) && fabs(actual - expected) <= 1e-6;
}

static bool known_rear_photo_layout(const double *factors, size_t factor_count,
                                       const double *display_factors, size_t display_count)
{
    static const double expected_factors[6] = {1, 2, 4, 8, 16, 80};
    static const double expected_displays[6] = {0.5, 1, 2, 4, 8, 40};
    if (factor_count != 6 || display_count != 6) return false;
    for (size_t i = 0; i < 6; ++i) {
        if (!near(factors[i], expected_factors[i]) || !near(display_factors[i], expected_displays[i])) return false;
    }
    return true;
}

bool oneios_camera_zoom_from_profile(const double *factors, size_t count,
                                     const double *displays, size_t display_count,
                                     const struct OneIOSPhotoZoomPoints *p,
                                     double out[6], double out_displays[6])
{
    if (!p || !known_rear_photo_layout(factors,count,displays,display_count)) return false;
    // Two slots (2x, 10x) on this legacy UI are *digital crops*, not additional optics.
    const double stops[6] = {p->ultra, p->wide, 2, p->tele, p->supertele, 10};
    if (!near(p->wide, 1) || !isfinite(p->groupWide) || p->groupWide <= 0) return false;
    for (size_t i = 0; i < 6; ++i) {
        if (!isfinite(stops[i]) || stops[i] <= 0 || (i && stops[i] <= stops[i-1])
            || !isfinite(p->groupWide * stops[i])) return false;
    }
    for (size_t i = 0; i < 6; ++i) {
        out_displays[i] = stops[i];
        out[i] = stops[i] * p->groupWide;
    }
    return true;
}

bool oneios_camera_zoom_map_rear_photo(const double *factors, size_t count,
                                       const double *displays, size_t display_count,
                                       double out[6], double out_displays[6])
{
    // Pre-inventory V54/S26 compatibility only, never used to advertise a
    // missing optic in a profile with an explicit capability table.
    const struct OneIOSPhotoZoomPoints legacy = {.ultra=.6, .wide=1, .tele=3, .supertele=5, .groupWide=2};
    return oneios_camera_zoom_from_profile(factors,count,displays,display_count,&legacy,out,out_displays);
}

bool oneios_camera_zoom_profiled_detents(const double *factors, size_t n,
                                         const double *displays, size_t dn,
                                         const struct OneIOSPhotoZoomPoints *p,
                                         double out[6], double out_displays[6])
{
    if (!p || !factors || !displays || !out || !out_displays ||
        (n != 5 && n != 6) || n != dn) return false;
    // This inventory path uses ONLY the explicit values from the current SM-S948 profile.
    // A mismatched or partial profile isn't permission to invent a rear lens.
    if (!near(p->ultra, .6) || !near(p->wide, 1) || !near(p->tele, 3) ||
        !near(p->supertele, 5) || !near(p->groupWide * p->ultra, 1) ||
        !near(p->groupUltra, 1) || !near(p->groupTele, p->tele * p->groupWide)) return false;
    // The observed final slot may be a maximum/ramp bound, not a sixth
    // selectable optic. Preserve a compatible stock bound, clamped only to
    // a maximum reported by every format on this logical camera.
    if (n == 6 && (!isfinite(p->groupLimit) || p->groupLimit <= p->groupWide * p->supertele))
        return false;

    const double currentWide = factors[1];
    // The stock (2x) or profile-corrected triple-camera origin are known.
    // A front/wide-only, mixed, or unrelated coordinate system is not.
    if (!near(currentWide, 2.0) && !near(currentWide, p->groupWide)) return false;
    // Both observed six-slot shapes share five detents; Video ends at 24x,
    // Photo at 40x. Require the matching factor in the same group coordinate
    // system below. Do not accept an arbitrary final bound or raise a 24x cap.
    const double stock[] = {0.5, 1, 2, 4, 8, n == 6 && near(displays[5], 24) ? 24 : 40};
    for (size_t i = 0; i < n; ++i) {
        if (!near(displays[i], stock[i]) || !near(factors[i], stock[i] * currentWide)) return false;
    }
    const double dst[] = {p->ultra, p->wide, 2, p->tele, p->supertele,
                          n == 6 ? fmin(stock[5], p->groupLimit / p->groupWide) : 0};
    for (size_t i = 0; i < n; ++i) {
        out_displays[i] = dst[i];
        out[i] = dst[i] * p->groupWide;
    }
    return true;
}
