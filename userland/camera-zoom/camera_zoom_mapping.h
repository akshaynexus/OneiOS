/* SPDX-License-Identifier: MIT */
#ifndef ONEIOS_CAMERA_ZOOM_MAPPING_H
#define ONEIOS_CAMERA_ZOOM_MAPPING_H

#include <stdbool.h>
#include <stddef.h>

/* Match only the observed 24B156 rear-photo six-stop layout. */
bool oneios_camera_zoom_map_rear_photo(const double *factors, size_t factor_count,
                                       const double *display_factors, size_t display_count,
                                       double mapped_factors[6], double mapped_display_factors[6]);

/* Reuse only the observed Photo layout. Internal factors use the actual
 * virtual group's zoom origin; display factors are in rear-wide units. */
struct OneIOSPhotoZoomPoints {
    double ultra, wide, tele, supertele, groupWide;
    // Explicit inventory only. Client (logical device) units; 0 means unknown.
    double groupUltra, groupTele, groupLimit;
};
bool oneios_camera_zoom_from_profile(const double *factors, size_t count,
                                     const double *displays, size_t display_count,
                                     const struct OneIOSPhotoZoomPoints *points,
                                     double out[6], double out_displays[6]);
/* Inventory-backed S26. Both ordinary Photo and Video can publish the same rear
 * detents. Do not infer mode from array length: qualify the numeric layout,
 * its internal coordinate system, and explicit front-independent rear profile.
 * Outputs keep exactly the input cardinality (five icons, optionally an
 * additional terminal bound, capped by the generated format limits). False always means output buffers are untouched. */
bool oneios_camera_zoom_profiled_detents(const double *factors, size_t count,
                                         const double *displays, size_t display_count,
                                         const struct OneIOSPhotoZoomPoints *profile,
                                         double out[6], double out_displays[6]);
#endif
