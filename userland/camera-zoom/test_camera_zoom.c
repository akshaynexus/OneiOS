/* SPDX-License-Identifier: MIT */
#include "camera_zoom_mapping.h"

#include <assert.h>
#include <math.h>

int main(void)
{
    const double rear_factors[] = {1, 2, 4, 8, 16, 80};
    const double rear_display[] = {0.5, 1, 2, 4, 8, 40};
    double factors[6] = {0};
    double displays[6] = {0};

    assert(oneios_camera_zoom_map_rear_photo(rear_factors, 6, rear_display, 6, factors, displays));
    const double expected_factors[] = {1.2, 2, 4, 6, 10, 20};
    const double expected_displays[] = {0.6, 1, 2, 3, 5, 10};
    for (unsigned i = 0; i < 6; ++i) {
        assert(fabs(factors[i] - expected_factors[i]) < 1e-9);
        assert(fabs(displays[i] - expected_displays[i]) < 1e-9);
    }

    /* 4K120 video's three-stop array must pass through untouched. */
    const double video_factors[] = {1, 2, 3};
    const double video_displays[] = {1, 2, 3};
    assert(!oneios_camera_zoom_map_rear_photo(video_factors, 3, video_displays, 3, factors, displays));

    /* Similar-looking but unobserved layouts fail closed without touching outputs. */
    const double wrong_factors[] = {1, 2, 3, 8, 16, 80};
    for (unsigned i = 0; i < 6; ++i) factors[i] = displays[i] = -99;
    assert(!oneios_camera_zoom_map_rear_photo(wrong_factors, 6, rear_display, 6, factors, displays));
    for (unsigned i = 0; i < 6; ++i) assert(factors[i] == -99 && displays[i] == -99);
    const struct OneIOSPhotoZoomPoints optics = {.ultra=.5, .wide=1, .tele=3, .supertele=4.7, .groupWide=2};
    assert(oneios_camera_zoom_from_profile(rear_factors, 6, rear_display, 6, &optics, factors, displays));
    assert(displays[0] == .5 && factors[0] == 1 && displays[3] == 3 && displays[4] == 4.7 && factors[4] == 9.4);
    // S26 explicit display detents use the V54 ultra-origin client group;
    // 2× and 10× remain digital, not extra physical devices.
    const struct OneIOSPhotoZoomPoints s26 = {.ultra=.6, .wide=1, .tele=3, .supertele=5, .groupWide=1/.6,
        .groupUltra=1, .groupTele=3/.6, .groupLimit=20};
    assert(oneios_camera_zoom_from_profile(rear_factors, 6, rear_display, 6, &s26, factors, displays));
    for (unsigned i = 0; i < 6; ++i) {
        assert(fabs(displays[i] - expected_displays[i]) < 1e-9);
        assert(fabs(factors[i] - displays[i] / .6) < 1e-9);
    }
    // Legacy calibrated fields remain unchanged. Missing or
    // out-of-order optics must not be turned into imaginary 3x/5x buttons.
    struct OneIOSPhotoZoomPoints invalid = optics;
    invalid.supertele = 0;
    assert(!oneios_camera_zoom_from_profile(rear_factors, 6, rear_display, 6, &invalid, factors, displays));
    invalid = optics;
    invalid.groupWide = NAN;
    assert(!oneios_camera_zoom_from_profile(rear_factors, 6, rear_display, 6, &invalid, factors, displays));
    assert(!oneios_camera_zoom_from_profile(video_factors, 3, video_displays, 3, &optics, factors, displays));
    // Same publicly observed five displayed detents in ordinary Photo and Video.
    // Test the shape and coordinate pair (the screenshot alone does not establish
    // what the private factory passed), not a mode number, title, or OS build.
    for (unsigned n = 5; n <= 6; ++n) {
        for (unsigned origin = 0; origin < 2; ++origin) {
            double input[6];
            for (unsigned i = 0; i < 6; ++i) {
                input[i] = rear_display[i] * (origin ? s26.groupWide : 2.);
                factors[i] = displays[i] = -99;
            }
            assert(oneios_camera_zoom_profiled_detents(input, n, rear_display, n, &s26, factors, displays));
            for (unsigned i = 0; i < n; ++i) {
                assert(fabs(displays[i] - (i == 5 ? 12.0 : expected_displays[i])) < 1e-6);
                assert(fabs(factors[i] - displays[i] * s26.groupWide) < 1e-6);
            }
            if (n == 5) assert(factors[5] == -99 && displays[5] == -99);
        }
    }
    // Captured on 27.x: the Video factory uses the same five detents as
    // Photo, but its terminal display/group coordinates are 24/48, not 40/80.
    const double video24_displays[] = {.5, 1, 2, 4, 8, 24};
    const double video24_factors[] = {1, 2, 4, 8, 16, 48};
    struct OneIOSPhotoZoomPoints cap = s26;
    cap.groupLimit = 100;
    assert(oneios_camera_zoom_profiled_detents(video24_factors, 6, video24_displays, 6, &cap, factors, displays));
    for (unsigned i = 0; i < 6; ++i) {
        assert(fabs(displays[i] - (i == 5 ? 24.0 : expected_displays[i])) < 1e-6);
        assert(fabs(factors[i] - displays[i] * s26.groupWide) < 1e-6);
    }
    assert(oneios_camera_zoom_profiled_detents(video24_factors, 6, video24_displays, 6, &s26, factors, displays));
    assert(fabs(displays[5] - 12.0) < 1e-6 && fabs(factors[5] - s26.groupLimit) < 1e-6);

    // On the S26 Ultra, Camera can switch from a logical BackTriple stream to
    // a physical BackWide stream and back. On both, the displayed stock points
    // are identical, but a tap on the physical 0.5 selects another camera.
    // Reject that input without modifying either array; the following logical
    // call must still produce the calibrated detents. Do not fix a rejected
    // video mode by applying a virtual camera's coordinates to a physical one.
    for (unsigned step = 0; step < 3; ++step) {
        const bool physical = step == 1;
        const double *in = physical ? video24_displays : video24_factors;
        for (unsigned i = 0; i < 6; ++i) factors[i] = displays[i] = -99;
        bool mapped = oneios_camera_zoom_profiled_detents(in, 6, video24_displays, 6,
                                                          &s26, factors, displays);
        assert(mapped == !physical);
        for (unsigned i = 0; i < 6; ++i) {
            if (physical) {
                assert(factors[i] == -99 && displays[i] == -99);
            } else {
                double detent = i == 5 ? 12.0 : expected_displays[i];
                assert(fabs(displays[i] - detent) < 1e-6);
                assert(fabs(factors[i] - detent * s26.groupWide) < 1e-6);
            }
        }
    }

    // Partial/malformed profiles, unsupported shapes and coordinate mismatch pass
    // through unmodified. A fixed/short front or high-speed array stays untouched.
    for (unsigned i = 0; i < 6; ++i) factors[i] = displays[i] = -99;
    assert(!oneios_camera_zoom_profiled_detents(video_factors, 3, video_displays, 3, &s26, factors, displays));
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 5, rear_display, 6, &s26, factors, displays));
    assert(!oneios_camera_zoom_profiled_detents(wrong_factors, 5, rear_display, 5, &s26, factors, displays));
    double odd[6] = {.5,1,2,4,8,40};
    odd[3] = 3;
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 5, odd, 5, &s26, factors, displays));
    // Do not enable legacy, crossed, or unknown factory bounds (even pairs
    // with the right ratio). Rejection must leave both output arrays untouched.
    assert(!oneios_camera_zoom_map_rear_photo(video24_factors, 6, video24_displays, 6, factors, displays));
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 6, video24_displays, 6, &s26, factors, displays));
    assert(!oneios_camera_zoom_profiled_detents(video24_factors, 6, rear_display, 6, &s26, factors, displays));
    const double other_displays[] = {.5, 1, 2, 4, 8, 25};
    const double other_factors[] = {1, 2, 4, 8, 16, 50};
    assert(!oneios_camera_zoom_profiled_detents(other_factors, 6, other_displays, 6, &s26, factors, displays));
    struct OneIOSPhotoZoomPoints bad = s26;
    bad.groupWide = NAN;
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 5, rear_display, 5, &bad, factors, displays));
    bad = s26; bad.tele = 0;
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 5, rear_display, 5, &bad, factors, displays));
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 7, rear_display, 7, &s26, factors, displays));
    bad = s26; bad.groupUltra = .5;
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 5, rear_display, 5, &bad, factors, displays));
    bad = s26; bad.groupTele = NAN;
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 5, rear_display, 5, &bad, factors, displays));
    bad = s26; bad.groupLimit = 0;
    assert(!oneios_camera_zoom_profiled_detents(rear_factors, 6, rear_display, 6, &bad, factors, displays));
    for (unsigned i = 0; i < 6; ++i) assert(factors[i] == -99 && displays[i] == -99);
    bad = s26; bad.groupLimit = 100;
    assert(oneios_camera_zoom_profiled_detents(rear_factors, 6, rear_display, 6, &bad, factors, displays));
    assert(displays[5] == 40 && fabs(factors[5] - 40 * s26.groupWide) < 1e-6);
    return 0;
}
