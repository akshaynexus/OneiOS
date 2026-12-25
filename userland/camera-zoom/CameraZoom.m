/* SPDX-License-Identifier: MIT */
#import <Foundation/Foundation.h>
#import <dispatch/dispatch.h>
#import <objc/runtime.h>
#import <mach-o/dyld.h>
#import <os/log.h>
#include <math.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>

#include "camera_zoom_mapping.h"

typedef id (*ZoomPointsIMP)(id, SEL, id, id, id);
typedef int64_t (*CaptureScalarGetterIMP)(id, SEL);
static ZoomPointsIMP originalZoomPoints;
static CaptureScalarGetterIMP originalCaptureConfigurationDevice;
static CaptureScalarGetterIMP originalCaptureConfigurationMode;
static CaptureScalarGetterIMP originalGraphConfigurationDevice;
static CaptureScalarGetterIMP originalGraphConfigurationMode;
static atomic_flag installLock = ATOMIC_FLAG_INIT;
static atomic_flag featureHookLock = ATOMIC_FLAG_INIT;

static BOOL supportedCameraProcess(void)
{
    return [NSBundle.mainBundle.bundleIdentifier isEqualToString:@"com.apple.camera"]
        && [NSProcessInfo.processInfo.processName isEqualToString:@"Camera"];
}

static BOOL numericValue(id item, double *value)
{
    if ([item isKindOfClass:NSNumber.class]) {
        *value = [item doubleValue];
        return isfinite(*value);
    }
    if (![item isKindOfClass:NSString.class]) return NO;
    const char *text = [(NSString *)item UTF8String];
    if (!text || !*text) return NO;
    char *end = NULL;
    double parsed = strtod(text, &end);
    if (end == text || *end != '\0' || !isfinite(parsed)) return NO;
    *value = parsed;
    return YES;
}

static id numericObject(double value, id prototype)
{
    if ([prototype isKindOfClass:NSString.class]) return [NSString stringWithFormat:@"%.15g", value];
    return @(value);
}

static BOOL mapRearPhotoArrays(id factors, id displayFactors, NSArray **mappedFactors, NSArray **mappedDisplayFactors)
{
    if (![factors isKindOfClass:NSArray.class] || ![displayFactors isKindOfClass:NSArray.class]
        || [(NSArray *)factors count] != 6 || [(NSArray *)displayFactors count] != 6) return NO;

    double inputFactors[6], inputDisplays[6], outputFactors[6], outputDisplays[6];
    for (NSUInteger i = 0; i < 6; ++i) {
        id factor = ((NSArray *)factors)[i];
        id display = ((NSArray *)displayFactors)[i];
        if (!numericValue(factor, &inputFactors[i]) || !numericValue(display, &inputDisplays[i])) return NO;
    }
    if (!oneios_camera_zoom_map_rear_photo(inputFactors, 6, inputDisplays, 6, outputFactors, outputDisplays)) {
        return NO;
    }

    NSMutableArray *factorArray = [NSMutableArray arrayWithCapacity:6];
    NSMutableArray *displayArray = [NSMutableArray arrayWithCapacity:6];
    for (NSUInteger i = 0; i < 6; ++i) {
        [factorArray addObject:numericObject(outputFactors[i], ((NSArray *)factors)[i])];
        [displayArray addObject:numericObject(outputDisplays[i], ((NSArray *)displayFactors)[i])];
    }
    *mappedFactors = factorArray;
    *mappedDisplayFactors = displayArray;
    return YES;
}

static id hookedZoomPoints(id self, SEL cmd, id factors, id displayFactors, id customLensGroup)
{
    NSArray *mappedFactors = nil;
    NSArray *mappedDisplayFactors = nil;
    BOOL mapped = mapRearPhotoArrays(factors, displayFactors, &mappedFactors, &mappedDisplayFactors);
    return originalZoomPoints(self, cmd,
                              mapped ? mappedFactors : factors,
                              mapped ? mappedDisplayFactors : displayFactors,
                              customLensGroup);
}

static BOOL hasFactoryEncoding(Method method)
{
    const char *encoding = method ? method_getTypeEncoding(method) : NULL;
    return encoding && strcmp(encoding, "@40@0:8@16@24@32") == 0;
}
static BOOL hasScalarGetterEncoding(Method method)
{
    const char *encoding = method ? method_getTypeEncoding(method) : NULL;
    return method && method_getNumberOfArguments(method) == 2 && encoding && encoding[0] == 'q';
}

static BOOL supportsVideoDeviceRouting(void)
{
    char build[32] = {0};
    size_t length = sizeof(build);
    return sysctlbyname("kern.osversion", build, &length, NULL, 0) == 0 &&
        length > 0 && length <= sizeof(build) && build[length - 1] == '\0' &&
        strcmp(build, "24C69") == 0;
}

static int64_t hookedCaptureConfigurationDevice(id self, SEL cmd)
{
    int64_t device = originalCaptureConfigurationDevice(self, cmd);
    int64_t mode = originalCaptureConfigurationMode(self, sel_registerName("mode"));
    return oneios_camera_zoom_map_video_device(mode, device);
}

static int64_t hookedGraphConfigurationDevice(id self, SEL cmd)
{
    int64_t device = originalGraphConfigurationDevice(self, cmd);
    int64_t mode = originalGraphConfigurationMode(self, sel_registerName("mode"));
    return oneios_camera_zoom_map_video_device(mode, device);
}

static void installVideoDeviceHook(NSString *className, IMP hook,
                                   CaptureScalarGetterIMP *originalDevice,
                                   CaptureScalarGetterIMP *originalMode)
{
    Class cls = NSClassFromString(className);
    Method device = cls ? class_getInstanceMethod(cls, sel_registerName("device")) : NULL;
    Method mode = cls ? class_getInstanceMethod(cls, sel_registerName("mode")) : NULL;
    if (*originalDevice || !hasScalarGetterEncoding(device) || !hasScalarGetterEncoding(mode)) return;
    IMP deviceIMP = method_getImplementation(device);
    IMP modeIMP = method_getImplementation(mode);
    if (!deviceIMP || !modeIMP || deviceIMP == hook) return;
    *originalMode = (CaptureScalarGetterIMP)modeIMP;
    *originalDevice = (CaptureScalarGetterIMP)deviceIMP;
    method_setImplementation(device, hook);
    os_log(OS_LOG_DEFAULT, "oneios-video: BackWide routing installed for %{public}@", className);
}

static BOOL returnNO(id self, SEL cmd)
{
    (void)self;
    (void)cmd;
    return NO;
}

static void ignoreBoolSetter(id self, SEL cmd, BOOL value)
{
    (void)self;
    (void)cmd;
    (void)value;
}


static void installFalseBoolMethod(Class cls, SEL selector)
{
    Method method = class_getInstanceMethod(cls, selector);
    const char *encoding = method ? method_getTypeEncoding(method) : NULL;
    if (method && method_getNumberOfArguments(method) == 2 && encoding &&
        (encoding[0] == 'B' || encoding[0] == 'c') &&
        method_getImplementation(method) != (IMP)returnNO) {
        method_setImplementation(method, (IMP)returnNO);
    }
}

static void installNoopSetter(Class cls, SEL selector)
{
    Method method = class_getInstanceMethod(cls, selector);
    const char *encoding = method ? method_getTypeEncoding(method) : NULL;
    if (method && method_getNumberOfArguments(method) == 3 && encoding &&
        (encoding[0] == 'v' || encoding[0] == 'V') &&
        method_getImplementation(method) != (IMP)ignoreBoolSetter) {
        method_setImplementation(method, (IMP)ignoreBoolSetter);
    }
}


static void installCameraFeatureHooks(void)
{
    if (!NSClassFromString(@"CAMZoomPoint")) return;
    if (atomic_flag_test_and_set_explicit(&featureHookLock, memory_order_acquire)) return;
    static const char *const falseBoolSelectors[] = {
        "isAspectRatioCropSupported",
        "isSmartFramingSupported",
        "isSmartFramingAutoZoomSupported",
        "isSmartFramingAutoRotationSupported",
        "isCenterStageSupported",
        "centerStageSupported",
        "smartFramingAutoZoomEnabled",
        "smartFramingAutoRotationEnabled",
    };
    static const char *const noopSetters[] = {
        "setSmartFramingAutoZoomEnabled:",
        "setSmartFramingAutoRotationEnabled:",
    };
    int capacity = objc_getClassList(NULL, 0);
    if (capacity <= 0) {
        atomic_flag_clear_explicit(&featureHookLock, memory_order_release);
        return;
    }
    Class *classes = (Class *)malloc(sizeof(Class) * (size_t)capacity);
    if (!classes) {
        atomic_flag_clear_explicit(&featureHookLock, memory_order_release);
        return;
    }
    int count = objc_getClassList(classes, capacity);
    if (count > capacity) count = capacity;
    for (int i = 0; i < count; ++i) {
        Class cls = classes[i];
        for (size_t j = 0; j < sizeof(falseBoolSelectors) / sizeof(falseBoolSelectors[0]); ++j) {
            installFalseBoolMethod(cls, sel_registerName(falseBoolSelectors[j]));
        }
        for (size_t j = 0; j < sizeof(noopSetters) / sizeof(noopSetters[0]); ++j) {
            installNoopSetter(cls, sel_registerName(noopSetters[j]));
        }
    }
    free(classes);
}

static void installCameraZoomHooks(void)
{
    installCameraFeatureHooks();
    if (atomic_flag_test_and_set_explicit(&installLock, memory_order_acquire)) return;

    if (supportsVideoDeviceRouting()) {
        installVideoDeviceHook(@"CAMCaptureConfiguration", (IMP)hookedCaptureConfigurationDevice,
                               &originalCaptureConfigurationDevice, &originalCaptureConfigurationMode);
        installVideoDeviceHook(@"CAMCaptureGraphConfiguration", (IMP)hookedGraphConfigurationDevice,
                               &originalGraphConfigurationDevice, &originalGraphConfigurationMode);
    }

    Class pointClass = NSClassFromString(@"CAMZoomPoint");
    SEL selector = sel_registerName("zoomPointsWithFactors:displayZoomFactors:customLensGroup:");
    Method method = pointClass ? class_getClassMethod(pointClass, selector) : NULL;
    if (hasFactoryEncoding(method) && method_getImplementation(method) != (IMP)hookedZoomPoints) {
        originalZoomPoints = (ZoomPointsIMP)method_setImplementation(method, (IMP)hookedZoomPoints);
    }
    atomic_flag_clear_explicit(&installLock, memory_order_release);
}

/*
 * Dyld invokes add-image callbacks while holding its loader lock. Keep this callback limited to
 * coalescing an asynchronous request: Foundation and Objective-C runtime queries can re-enter
 * dyld, and doing them here can deadlock image loading (notably through ObjC block IMP setup).
 */
static atomic_bool installScheduled = ATOMIC_VAR_INIT(false);

static void runCameraZoomInstall(void *context)
{
    (void)context;
    atomic_store_explicit(&installScheduled, false, memory_order_release);
    if (supportedCameraProcess()) installCameraZoomHooks();
}

static void scheduleCameraZoomInstall(const struct mach_header *header, intptr_t slide)
{
    (void)header;
    (void)slide;
    bool expected = false;
    if (atomic_compare_exchange_strong_explicit(&installScheduled, &expected, true,
                                                memory_order_acq_rel, memory_order_relaxed)) {
        dispatch_async_f(dispatch_get_main_queue(), NULL, runCameraZoomInstall);
    }
}

__attribute__((constructor))
static void initializeCameraZoom(void)
{
    /*
     * The runtime inserts this dylib only into Camera.app. Do not query Foundation in the
     * constructor: dyld may still be holding its loader lock during image initialization.
     */
    _dyld_register_func_for_add_image(scheduleCameraZoomInstall);
}
