/* SPDX-License-Identifier: MIT */
#include "camera_zoom_mapping.h"

#include <math.h>

static bool near(double actual, double expected)
{
    return isfinite(actual) && fabs(actual - expected) <= 1e-6;
}

bool oneios_camera_zoom_map_rear_photo(const double *factors, size_t factor_count,
                                       const double *display_factors, size_t display_count,
                                       double mapped_factors[6], double mapped_display_factors[6])
{
    static const double expected_factors[6] = {1, 2, 4, 8, 16, 80};
    static const double expected_displays[6] = {0.5, 1, 2, 4, 8, 40};
    static const double target_factors[6] = {1.2, 2, 4, 6, 10, 20};
    static const double target_displays[6] = {0.6, 1, 2, 3, 5, 10};

    if (factor_count != 6 || display_count != 6) return false;
    for (size_t i = 0; i < 6; ++i) {
        if (!near(factors[i], expected_factors[i]) || !near(display_factors[i], expected_displays[i])) return false;
    }
    for (size_t i = 0; i < 6; ++i) {
        mapped_factors[i] = target_factors[i];
        mapped_display_factors[i] = target_displays[i];
    }
    return true;
}
int64_t oneios_camera_zoom_map_video_device(int64_t mode, int64_t device)
{
    enum {
        capture_mode_video = 1,
        capture_device_front_auto = 1,
        capture_device_back_wide = 2,
        capture_device_back_triple = 7,
    };

    if (mode != capture_mode_video || device < 0 || device > capture_device_back_triple ||
        device == capture_device_front_auto) return device;
    return capture_device_back_wide;
}
