/*
 * SPDX-License-Identifier: MIT
 *
 * liboneios-avgestalt.dylib: audiomxd's answer to AVGestalt's webcam key (docs/hardware.md 7, "The webcam key in
 * audiomxd"). With /product unique-model V54AP (xnuhost's camera-model=, the S25 Ultra's default from 2026-12-10)
 * AVFCapture's AVGestalt finds V54 in its table (`AVGestaltGetDeviceFeatures(FigCaptureGetModelSpecificName())`) and
 * every camera client sees V54's rear cameras and features. Every row of that table also answers the webcam key
 * AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY YES, and in audiomxd VirtualAudio.plugin (/Library/Audio/Plug-Ins/HAL, outside the
 * shared cache) then builds a webcam-recording subport (RoutingSettings_N71.cpp:1195) whose DSP list exists only with
 * input processing, which VirtualAudio turns off for this product: its precondition fails, `VA Init Status: 1`, and
 * iOS has no sound, no volume and no haptics.
 *
 * VirtualAudio asks AVGestalt only that key (two call sites) through its own GOT (`AVFoundation/_AVGestaltGetBoolAnswer`),
 * so dyld's interposing reaches it: this library answers that one key NO, as with no model name (before 2026-11-22, and
 * the OneiOSAP default), and passes every other key to AVFCapture. Hosted 0135 inserts it into audiomxd only
 * (DYLD_INSERT_LIBRARIES at exec, boot-arg oneios-avgestalt-audio=1, which xnuhost adds with a camera-model= other
 * than OneiOSAP); 0031 shows it at /System/Library/Extensions from the boot addon's addons/. Nothing is cached outside
 * the process: AVGestalt builds its tables per process, and MobileGestalt's answers are not touched.
 *
 * One line in iOS's log the first time the key is asked: `OneiOSAVGestalt: <process>: webcam key
 * AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY answered NO (AVGestalt's table: YES|NO)`, and one at load.
 */
#include <CoreFoundation/CoreFoundation.h>
#include <os/log.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdlib.h>

/* AVFCapture's, re-exported by AVFoundation (the names VirtualAudio binds). */
extern bool AVGestaltGetBoolAnswer(CFStringRef key);
extern const CFStringRef AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY;

static atomic_bool oneios_avgestalt_said;

static bool oneios_avgestalt_is_webcam(CFStringRef key)
{
    if (key == NULL) {
        return false;
    }
    return key == AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY || CFEqual(key, AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY);
}

static bool oneios_avgestalt_get_bool_answer(CFStringRef key)
{
    /* Inside an interposing library a call goes to the original (dyld does not interpose the interposer's own binds). */
    bool answer = AVGestaltGetBoolAnswer(key);
    if (!oneios_avgestalt_is_webcam(key)) {
        return answer;
    }
    if (!atomic_exchange(&oneios_avgestalt_said, true)) {
        os_log(OS_LOG_DEFAULT,
               "OneiOSAVGestalt: %{public}s: webcam key AVGQ3J3FEVOOCNOKKTK3XQPUQ47DYY answered NO (AVGestalt's table: "
               "%{public}s)",
               getprogname(), answer ? "YES" : "NO");
    }
    return false;
}

__attribute__((used)) static const struct {
    const void *replacement;
    const void *original;
} oneios_avgestalt_interpose[] __attribute__((section("__DATA,__interpose"))) = {
    {(const void *)oneios_avgestalt_get_bool_answer, (const void *)AVGestaltGetBoolAnswer},
};

__attribute__((constructor)) static void oneios_avgestalt_start(void)
{
    /* What audiomxd starts must not inherit the insert (it is set for audiomxd alone). */
    unsetenv("DYLD_INSERT_LIBRARIES");
    os_log(OS_LOG_DEFAULT, "OneiOSAVGestalt: loaded in %{public}s: AVGestalt's webcam key answers NO here",
           getprogname());
}
