/* SPDX-License-Identifier: MIT */
#import <Foundation/Foundation.h>
#import <dispatch/dispatch.h>
#import <objc/runtime.h>
#import <mach-o/dyld.h>
#include <dlfcn.h>
#include <math.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

#include "camera_zoom_mapping.h"

typedef id (*ZoomPointsIMP)(id, SEL, id, id, id);
static _Atomic(ZoomPointsIMP) originalZoomPoints;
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

// Use the profile, factory ABI and point data as the compatibility contract.
// Neither camera role nor capture mode is inferred from a private enum.
static BOOL hasProfileZoomTable;
static BOOL qualifiedLegacyPhoto;
static BOOL explicitDisplayProfile;
static BOOL legacyCalibratedProfile;
static BOOL profileDisablesFraming;
enum ZoomUIProfile { ZoomUIUnknown, ZoomUILegacy, ZoomUIProfiled };
static enum ZoomUIProfile uiProfile;
static struct OneIOSPhotoZoomPoints profilePoints;

// Match firmware preparation's target/board precedence. Never use another board's
// calibration just because it contains our keys. A future unrecognized layout is stock.
static id activeCameraProfile(void)
{
    NSString *base = @"/System/Library/PrivateFrameworks/CMCapture.framework";
    NSString *identity = [NSString stringWithContentsOfFile:@"/System/Library/Caches/idroid/identity"
                                                    encoding:NSUTF8StringEncoding error:NULL];
    NSArray *lines = [identity componentsSeparatedByCharactersInSet:NSCharacterSet.newlineCharacterSet];
    NSMutableOrderedSet<NSString *> *targets = [NSMutableOrderedSet orderedSet];
    NSCharacterSet *invalid = [[NSCharacterSet characterSetWithCharactersInString:
                                  @"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"] invertedSet];
    for (NSString *prefix in @[@"target_type=", @"board="]) {
        for (NSString *line in lines) {
            if (![line hasPrefix:prefix]) continue;
            NSString *s = [[[line substringFromIndex:prefix.length]
                            stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] uppercaseString];
            if (!s.length || s.length > 32 || [s rangeOfCharacterFromSet:invalid].location != NSNotFound) continue;
            [targets addObject:s];
            for (NSString *suffix in @[@"AP", @"DEV"])
                if (s.length > suffix.length && [s hasSuffix:suffix])
                    [targets addObject:[s substringToIndex:s.length - suffix.length]];
        }
    }
    [targets addObjectsFromArray:@[@"V54", @"V68", @"D27"]];
    for (NSString *target in targets) {
        NSString *file = [[base stringByAppendingPathComponent:target] stringByAppendingPathComponent:@"AVCaptureSession.plist"];
        NSData *data = [NSData dataWithContentsOfFile:file];
        if (!data) continue;
        return [NSPropertyListSerialization propertyListWithData:data options:NSPropertyListImmutable format:NULL error:NULL];
    }
    return nil;
}

// The zoom factory's optional sixth slot has also been observed as a terminal
// bound. Do not invent a 10x digital "lens": use the lowest shared format limit.
static double commonGroupLimit(NSDictionary *camera)
{
    id multi = camera[@"MultiStream"];
    if (![multi isKindOfClass:NSDictionary.class]) return 0;
    id formats = multi[@"AVCaptureDeviceFormats"];
    if (![formats isKindOfClass:NSDictionary.class]) return 0;
    double limit = INFINITY;
    for (id key in formats) {
        if ([key isEqual:@"Common"]) continue;
        id row = formats[key];
        double maximum;
        if (![row isKindOfClass:NSDictionary.class] ||
            !numericValue(row[@"VideoMaxZoomFactor"], &maximum) || maximum <= 0) return 0;
        limit = fmin(limit, maximum);
    }
    return isfinite(limit) ? limit : 0;
}

static void readProfileZoomPoints(void)
{
    id profile = activeCameraProfile();
    if (![profile isKindOfClass:NSDictionary.class]) return;
    id devices = profile[@"AVCaptureDevices"];
    if (![devices isKindOfClass:NSArray.class]) return;
    // The old framing workaround changes process-wide getters. Retain it only on
    // a legacy profile in which EVERY camera (also front) explicitly rejects framing.
    BOOL sawCamera = NO, allDisableFraming = YES;
    for (id d in devices) {
        if (![d isKindOfClass:NSDictionary.class] || ![d[@"mediaType"] isEqual:@"vide"]) continue;
        sawCamera = YES;
        allDisableFraming &= [d[@"CenterStageSupported"] isEqual:@NO] &&
            [d[@"CinematicFramingSupported"] isEqual:@NO] && [d[@"SmartFramingSupported"] isEqual:@NO];
    }
    profileDisablesFraming = sawCamera && allDisableFraming;
    unsigned legacyRoles = 0;
    for (id d in devices) {
        if (![d isKindOfClass:NSDictionary.class]) continue;
        id roleValue = d[@"iDroidCameraRole"];
        if ([roleValue isKindOfClass:NSNumber.class]) {
            int r = [roleValue intValue];
            if (r >= 1 && r <= 5) legacyRoles |= 1u << r;
            if (r == 4 && [d[@"iDroidTele5LensProperties"] isKindOfClass:NSDictionary.class]) legacyRoles |= 1u << 5;
        }
        id routes = d[@"iDroidVideoModesByRole"];
        if (!routes) continue;
        hasProfileZoomTable = YES; // partial/malformed/inapplicable inventory: leave Apple layout alone
        if (![routes isKindOfClass:NSDictionary.class]) continue;
        id bases = d[@"synchronizedStreamsClientBaseZoomFactorsByPortType"];
        if (![bases isKindOfClass:NSDictionary.class] || !bases[@"PortTypeBackSuperWide"] ||
            !bases[@"PortTypeBackTelephoto"]) continue;
        NSArray<NSString *> *roles = @[@"3", @"1", @"4", @"5"];
        double stops[4], groupWide;
        BOOL complete = YES;
        unsigned labels = 0;
        for (unsigned i = 0; i < 4; ++i) {
            id row = routes[roles[i]];
            // Recent profiles label their physical detent separately from HAL/EXIF
            // optics. Legacy profiles have only their calibrated field to display.
            if (![row isKindOfClass:NSDictionary.class]) { complete = NO; break; }
            labels += row[@"displayZoomFactor"] != nil;
            if (!numericValue(row[@"displayZoomFactor"] ?: row[@"zoomFactor"], &stops[i])) {
                complete = NO;
                break;
            }
        }
        if (complete && numericValue(bases[@"PortTypeBack"], &groupWide)) {
            // Never silently mix missing labels with optical EXIF values. A partly
            // generated inventory is neither an explicit nor a legacy profile.
            if (labels && labels != 4) return;
            explicitDisplayProfile = labels == 4;
            legacyCalibratedProfile = labels == 0;
            double groupUltra = 0, groupTele = 0;
            if (explicitDisplayProfile &&
                (!numericValue(bases[@"PortTypeBackSuperWide"], &groupUltra) ||
                 !numericValue(bases[@"PortTypeBackTelephoto"], &groupTele))) {
                explicitDisplayProfile = NO;
                return;
            }
            profilePoints = (struct OneIOSPhotoZoomPoints){
                .ultra=stops[0], .wide=stops[1], .tele=stops[2], .supertele=stops[3], .groupWide=groupWide,
                .groupUltra=groupUltra, .groupTele=groupTele, .groupLimit=explicitDisplayProfile ? commonGroupLimit(d) : 0
            };
            return;
        }
    }
    const unsigned fourRear = (1u<<1) | (1u<<3) | (1u<<4) | (1u<<5);
    qualifiedLegacyPhoto = (legacyRoles & fourRear) == fourRear;

}

static BOOL mapRearArrays(id factors, id displayFactors, NSArray **mappedFactors, NSArray **mappedDisplayFactors)
{
    if (![factors isKindOfClass:NSArray.class] || ![displayFactors isKindOfClass:NSArray.class]) return NO;
    const NSUInteger count = [(NSArray *)factors count];
    if ((count != 6 && !(uiProfile == ZoomUIProfiled && count == 5)) ||
        [(NSArray *)displayFactors count] != count) return NO;
    double inputFactors[6], inputDisplays[6], outputFactors[6], outputDisplays[6];
    for (NSUInteger i = 0; i < count; ++i) {
        id factor = ((NSArray *)factors)[i];
        id display = ((NSArray *)displayFactors)[i];
        if (!numericValue(factor, &inputFactors[i]) || !numericValue(display, &inputDisplays[i])) return NO;
    }
    BOOL mapped = NO;
    if (uiProfile == ZoomUIProfiled) {
        mapped = explicitDisplayProfile &&
            oneios_camera_zoom_profiled_detents(inputFactors, count, inputDisplays, count, &profilePoints,
                                                outputFactors, outputDisplays);
    } else if (uiProfile == ZoomUILegacy) {
        mapped = hasProfileZoomTable
            ? oneios_camera_zoom_from_profile(inputFactors, count, inputDisplays, count, &profilePoints, outputFactors, outputDisplays)
            : qualifiedLegacyPhoto && oneios_camera_zoom_map_rear_photo(inputFactors, count, inputDisplays, count, outputFactors, outputDisplays);
    }
    if (!mapped) return NO;

    NSMutableArray *factorArray = [NSMutableArray arrayWithCapacity:count];
    NSMutableArray *displayArray = [NSMutableArray arrayWithCapacity:count];
    for (NSUInteger i = 0; i < count; ++i) {
        [factorArray addObject:numericObject(outputFactors[i], ((NSArray *)factors)[i])];
        [displayArray addObject:numericObject(outputDisplays[i], ((NSArray *)displayFactors)[i])];
    }
    *mappedFactors = factorArray;
    *mappedDisplayFactors = displayArray;
    return YES;
}

static id hookedZoomPoints(id self, SEL cmd, id factors, id displayFactors, id customLensGroup)
{
    ZoomPointsIMP original = atomic_load_explicit(&originalZoomPoints, memory_order_acquire);
    NSArray *mappedFactors = nil;
    NSArray *mappedDisplayFactors = nil;
    BOOL mapped = mapRearArrays(factors, displayFactors, &mappedFactors, &mappedDisplayFactors);
    // Log only bounded numeric shapes, never lens-group objects, app paths or capture data.
    // A later matching invocation must be visible even if an earlier one was rejected.
    if (uiProfile == ZoomUIProfiled) {
        static atomic_uint seen;
        NSUInteger n = [displayFactors isKindOfClass:NSArray.class] ? [(NSArray *)displayFactors count] : 0;
        NSUInteger f = [factors isKindOfClass:NSArray.class] ? [(NSArray *)factors count] : 0;
        double last = 0;
        BOOL videoBound = n == 6 && numericValue(((NSArray *)displayFactors)[5], &last) && fabs(last - 24) <= 1e-6;
        unsigned shape = n == 5 ? 1 : videoBound ? 2 : n == 6 ? 3 : 4;
        unsigned bit = 1u << ((mapped ? 0u : 4u) + shape - 1u);
        if (!(atomic_fetch_or_explicit(&seen, bit, memory_order_relaxed) & bit)) {
            double d[6], v[6];
            for (NSUInteger i = 0; i < 6; ++i) {
                double val;
                d[i] = i < n && numericValue(((NSArray *)displayFactors)[i], &val) ? val : -1;
                v[i] = i < f && numericValue(((NSArray *)factors)[i], &val) ? val : -1;
            }
            NSLog(@"oneios-camera-zoom: %@ display[%lu]=%.4g,%.4g,%.4g,%.4g,%.4g,%.4g "
                  @"factors[%lu]=%.4g,%.4g,%.4g,%.4g,%.4g,%.4g",
                  mapped ? @"mapped" : @"unchanged", (unsigned long)n,
                  d[0], d[1], d[2], d[3], d[4], d[5], (unsigned long)f, v[0], v[1], v[2], v[3], v[4], v[5]);
            if (mapped) {
                for (NSUInteger i = 0; i < 6; ++i) {
                    double val;
                    d[i] = i < n && numericValue(mappedDisplayFactors[i], &val) ? val : -1;
                    v[i] = i < f && numericValue(mappedFactors[i], &val) ? val : -1;
                }
                NSLog(@"oneios-camera-zoom: output display[%lu]=%.4g,%.4g,%.4g,%.4g,%.4g,%.4g "
                      @"factors[%lu]=%.4g,%.4g,%.4g,%.4g,%.4g,%.4g",
                      (unsigned long)n, d[0], d[1], d[2], d[3], d[4], d[5],
                      (unsigned long)f, v[0], v[1], v[2], v[3], v[4], v[5]);
            }
        }
    }
    return original(self, cmd,
                              mapped ? mappedFactors : factors,
                              mapped ? mappedDisplayFactors : displayFactors,
                              customLensGroup);
}

// Test the call ABI, not Clang's layout offsets or quoted class names.
static BOOL objectType(const char *t)
{
    return t && t[0] == '@' && (t[1] == '\0' || t[1] == '"');
}

static BOOL hasFactoryEncoding(Method method)
{
    if (!method || method_getNumberOfArguments(method) != 5) return NO;
    char t[128] = {0};
    method_getReturnType(method, t, sizeof(t));
    if (!objectType(t)) return NO;
    for (unsigned i = 0; i < 5; i++) {
        method_getArgumentType(method, i, t, sizeof(t));
        if (i == 1 ? strcmp(t, ":") != 0 : !objectType(t)) return NO;
    }
    return YES;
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


// Only mutate selectors declared by CameraUI itself, never a method inherited
// from someone else's class in the same process.
static BOOL ownsCameraUIMethod(Class cls, SEL selector)
{
    const char *image = class_getImageName(cls);
    if (!image || !strstr(image, "/CameraUI.framework/")) return NO;
    Class parent = class_getSuperclass(cls);
    Method m = class_getInstanceMethod(cls, selector);
    return m && (!parent || m != class_getInstanceMethod(parent, selector));
}

static void installFalseBoolMethod(Class cls, SEL selector)
{
    Method method = class_getInstanceMethod(cls, selector);
    const char *encoding = method ? method_getTypeEncoding(method) : NULL;
    if (ownsCameraUIMethod(cls, selector) && method_getNumberOfArguments(method) == 2 && encoding &&
        (encoding[0] == 'B' || encoding[0] == 'c') &&
        method_getImplementation(method) != (IMP)returnNO) {
        method_setImplementation(method, (IMP)returnNO);
    }
}

static void installNoopSetter(Class cls, SEL selector)
{
    Method method = class_getInstanceMethod(cls, selector);
    const char *encoding = method ? method_getTypeEncoding(method) : NULL;
    char argument[16] = {0};
    if (method && method_getNumberOfArguments(method) == 3)
        method_getArgumentType(method, 2, argument, sizeof(argument));
    if (ownsCameraUIMethod(cls, selector) && encoding && encoding[0] == 'v' &&
        (!strcmp(argument, "B") || !strcmp(argument, "c")) &&
        method_getImplementation(method) != (IMP)ignoreBoolSetter) {
        method_setImplementation(method, (IMP)ignoreBoolSetter);
    }
}


static void installCameraFeatureHooks(void)
{
    if (!NSClassFromString(@"CAMZoomPoint")) return;
    if (atomic_flag_test_and_set_explicit(&featureHookLock, memory_order_acquire)) return;
    static const char *const falseBoolSelectors[] = {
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

// Stock graph diagnostics only. Each getter is called JUST as Camera requested.
// Return its original result unmodified; do not reinterpret private enum values,
// call a second getter, manufacture a connection or switch a lens.
typedef int64_t (*GraphScalarIMP)(id, SEL);
static _Atomic(GraphScalarIMP) graphOriginal[4];
static _Atomic int64_t graphLast[4] = {INT64_MIN,INT64_MIN,INT64_MIN,INT64_MIN};
static atomic_uint graphCount[4];

static int64_t observeGraphGetter(unsigned slot, id receiver, SEL selector)
{
    GraphScalarIMP original = atomic_load_explicit(&graphOriginal[slot], memory_order_acquire);
    int64_t value = original(receiver, selector);
    // Avoid log spam even if Camera repeatedly queries the same state at 120 Hz.
    if (atomic_load_explicit(&graphCount[slot], memory_order_relaxed) < 24 &&
        atomic_exchange_explicit(&graphLast[slot], value, memory_order_relaxed) != value &&
        atomic_fetch_add_explicit(&graphCount[slot], 1, memory_order_relaxed) < 24)
        NSLog(@"oneios-camera-graph: stage=%@ getter=%@ value=%lld unchanged",
              slot < 2 ? @"capture-config" : @"graph-config", slot % 2 ? @"device" : @"mode", (long long)value);
    return value;
}

static int64_t captureMode(id r, SEL s) { return observeGraphGetter(0, r, s); }
static int64_t captureDevice(id r, SEL s) { return observeGraphGetter(1, r, s); }
static int64_t graphMode(id r, SEL s) { return observeGraphGetter(2, r, s); }
static int64_t graphDevice(id r, SEL s) { return observeGraphGetter(3, r, s); }

static void observeGraphClasses(void)
{
    static const GraphScalarIMP hooks[] = {captureMode, captureDevice, graphMode, graphDevice};
    static unsigned noted[2];
    for (unsigned i = 0; i < 2; i++) {
        Class cls = NSClassFromString(i ? @"CAMCaptureGraphConfiguration" : @"CAMCaptureConfiguration");
        if (!cls) continue; // another add-image callback may deliver the class
        unsigned installed = 0;
        for (unsigned getter = 0; getter < 2; getter++) {
            unsigned slot = 2*i+getter;
            if (atomic_load_explicit(&graphOriginal[slot], memory_order_acquire)) { installed++; continue; }
            SEL selector = sel_registerName(getter ? "device" : "mode");
            Method m = class_getInstanceMethod(cls, selector);
            if (!m || method_getNumberOfArguments(m) != 2 ||
                m == class_getInstanceMethod(class_getSuperclass(cls), selector)) continue;
            char ret[32] = {0}, selfType[32] = {0}, cmd[32] = {0};
            method_getReturnType(m, ret, sizeof(ret));
            method_getArgumentType(m, 0, selfType, sizeof(selfType));
            method_getArgumentType(m, 1, cmd, sizeof(cmd));
            if (strcmp(ret, "q") != 0 || !objectType(selfType) || strcmp(cmd, ":") != 0) continue;
            IMP old = method_getImplementation(m);
            if (!old || old == (IMP)hooks[slot]) continue;
            atomic_store_explicit(&graphOriginal[slot], (GraphScalarIMP)old, memory_order_release);
            method_setImplementation(m, (IMP)hooks[slot]);
            installed++;
        }
        if (noted[i] != installed+1) {
            noted[i] = installed+1;
            NSLog(@"oneios-camera-graph: stage=%@ observable-getters=%u/2",
                  i ? @"graph-config" : @"capture-config", installed);
        }
    }
}

// Register only public AVFoundation notification symbols that are actually
// present. Do not load extra frameworks, retain sessions, query camera data,
// include an error description, or assert which private graph emitted an event.
static NSString *loadedNotification(const char *symbol)
{
    NSString * __unsafe_unretained const *p = (NSString * __unsafe_unretained const *)dlsym(RTLD_DEFAULT, symbol);
    return p ? *p : nil;
}

// Error codes and known domain names are enough to correlate Fig failures.
// An arbitrary NSError description or userInfo may contain media/user data.
static NSString *safeErrorDomain(NSError *error)
{
    NSString *domain = error.domain;
    for (NSString *known in @[@"AVFoundationErrorDomain", @"NSOSStatusErrorDomain",
                               @"NSPOSIXErrorDomain", @"NSMachErrorDomain", @"NSCocoaErrorDomain"])
        if ([domain isEqualToString:known]) return known;
    return @"other";
}

static void observeSessionEvents(void)
{
    static bool installed[3];
    static atomic_uint counts[3];
    const char *symbols[] = {"AVCaptureSessionDidStartRunningNotification",
                             "AVCaptureSessionDidStopRunningNotification",
                             "AVCaptureSessionRuntimeErrorNotification"};
    for (unsigned i = 0; i < 3; i++) {
        if (installed[i]) continue;
        NSString *name = loadedNotification(symbols[i]);
        if (!name) continue;
        installed[i] = true;
        [[NSNotificationCenter defaultCenter] addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *note) {
            if (atomic_fetch_add_explicit(&counts[i], 1, memory_order_relaxed) >= 24) return;
            NSString *errorKey = i == 2 ? loadedNotification("AVCaptureSessionErrorKey") : nil;
            id error = errorKey ? note.userInfo[errorKey] : nil;
            if ([error isKindOfClass:NSError.class]) {
                NSError *outer = (NSError *)error;
                // Keep the outer numeric code first for existing log readers.
                id cause = outer.userInfo[NSUnderlyingErrorKey];
                if ([cause isKindOfClass:NSError.class])
                    NSLog(@"oneios-camera-graph: av-session=error code=%ld domain=%@ underlying-code=%ld underlying-domain=%@",
                          (long)outer.code, safeErrorDomain(outer),
                          (long)[(NSError *)cause code], safeErrorDomain((NSError *)cause));
                else
                    NSLog(@"oneios-camera-graph: av-session=error code=%ld domain=%@", (long)outer.code, safeErrorDomain(outer));
            } else
                NSLog(@"oneios-camera-graph: av-session=%@", i == 0 ? @"started" : i == 1 ? @"stopped" : @"error");
        }];
    }
}

static void installCameraZoomFactory(void)
{
    static dispatch_once_t profileOnce;
    dispatch_once(&profileOnce, ^{
        if (NSProcessInfo.processInfo.operatingSystemVersion.majorVersion != 27) return;
        readProfileZoomPoints();
        // A partial/inapplicable new inventory is not a legacy camera.
        if (explicitDisplayProfile) uiProfile = ZoomUIProfiled;
        else if ((!hasProfileZoomTable && qualifiedLegacyPhoto) ||
                 (legacyCalibratedProfile && profilePoints.groupWide > 0)) uiProfile = ZoomUILegacy;
        NSLog(@"oneios-camera-ui-v27-v1: profile=%@",
              uiProfile == ZoomUIProfiled ? @"explicit" :
              uiProfile == ZoomUILegacy ? @"legacy" : @"incomplete; leaving stock points");
    });
    if (uiProfile == ZoomUIUnknown) return;
    if (atomic_flag_test_and_set_explicit(&installLock, memory_order_acquire)) return;

    if (uiProfile == ZoomUIProfiled) {
        observeGraphClasses();
        observeSessionEvents();
    }
    Class pointClass = NSClassFromString(@"CAMZoomPoint");
    SEL selector = sel_registerName("zoomPointsWithFactors:displayZoomFactors:customLensGroup:");
    Method method = pointClass ? class_getClassMethod(pointClass, selector) : NULL;
    Class parent = pointClass ? class_getSuperclass(pointClass) : Nil;
    // Never replace a superclass implementation if Apple moves the factory.
    BOOL compatible = method && (!parent || method != class_getClassMethod(parent, selector)) &&
        hasFactoryEncoding(method);
    if (!pointClass && uiProfile == ZoomUIProfiled) {
        static atomic_flag waiting = ATOMIC_FLAG_INIT;
        if (!atomic_flag_test_and_set_explicit(&waiting, memory_order_relaxed))
            NSLog(@"oneios-camera-zoom: waiting for CameraUI zoom factory");
    }
    if (pointClass && !compatible && uiProfile == ZoomUIProfiled) {
        static atomic_flag logged = ATOMIC_FLAG_INIT;
        if (!atomic_flag_test_and_set_explicit(&logged, memory_order_relaxed))
            NSLog(@"oneios-camera-zoom: stock factory absent or incompatible; not installed");
    }
    if (compatible && uiProfile == ZoomUILegacy && profileDisablesFraming) installCameraFeatureHooks();
    if (compatible && method_getImplementation(method) != (IMP)hookedZoomPoints) {
        IMP original = method_getImplementation(method);
        if (original) {
            // Install is deferred, so Camera can already be calling the factory.
            // Publish the continuation before any caller can reach our replacement.
            atomic_store_explicit(&originalZoomPoints, (ZoomPointsIMP)original, memory_order_release);
            method_setImplementation(method, (IMP)hookedZoomPoints);
            if (uiProfile == ZoomUIProfiled) NSLog(@"oneios-camera-zoom: stock factory installed");
        }
    }
    atomic_flag_clear_explicit(&installLock, memory_order_release);
}

// dyld can invoke this callback under its loader lock, including for every
// already-loaded image at registration. Do not enumerate classes/read files there.
static atomic_bool installScheduled;

static void runCameraZoomInstall(void *context)
{
    (void)context;
    atomic_store_explicit(&installScheduled, false, memory_order_release);
    @autoreleasepool {
        if (supportedCameraProcess()) installCameraZoomFactory();
    }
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
    _dyld_register_func_for_add_image(scheduleCameraZoomInstall);
}
