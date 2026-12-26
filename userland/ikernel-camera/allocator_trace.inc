// SPDX-License-Identifier: GPL-3.0-or-later
// Observe only dynamically dispatched CMCapture allocation-related selectors.
// Direct-call private helpers need not appear in the Objective-C method table;
// absent observations are deliberately not interpreted as false or unsupported.
#include <time.h>
static struct OneIOSAllocatorTraceGate oneios_alloc_gate;
static bool oneios_alloc_now(uint64_t *now) {
  struct timespec t;
  if (clock_gettime(CLOCK_MONOTONIC, &t) != 0 || t.tv_sec < 0) return false;
  *now = (uint64_t)t.tv_sec * UINT64_C(1000) + (uint64_t)t.tv_nsec / UINT64_C(1000000);
  return true;
}
static void oneios_allocator_trace_arm_locked(const struct StreamState *st, uint16_t mode) {
  if (!mode || st->front || !st->separateVideoTransport || !st->zoomInventory.hasModeTable) return;
  uint64_t now;
  if (!oneios_alloc_now(&now)) return;
  unsigned epoch = oneios_alloc_begin(&oneios_alloc_gate, now);
  if (epoch)
    os_log(OS_LOG_DEFAULT, "oneios-allocator: arm epoch=%{public}u role=%{public}u size=%{public}dx%{public}d fps=%{public}d", epoch, (unsigned)st->role, st->videoWidth, st->videoHeight, st->videoFPS);
}
static bool oneios_allocator_take(unsigned *epoch) {
  uint64_t window = __atomic_load_n(&oneios_alloc_gate.window, __ATOMIC_RELAXED);
  if (window >> 48) {
    if (__atomic_load_n(&oneios_alloc_gate.events, __ATOMIC_RELAXED) >= ONEIOS_ALLOC_EVENT_LIMIT) return false;
  } else if (__atomic_load_n(&oneios_alloc_gate.preEvents, __ATOMIC_RELAXED) >= ONEIOS_ALLOC_PRE_LIMIT) return false;
  uint64_t now;
  return oneios_alloc_now(&now) && oneios_alloc_take(&oneios_alloc_gate, now, epoch);
}
static void oneios_allocator_number(id self, Class owner, SEL cmd, uint64_t value) {
  unsigned epoch;
  if (!oneios_allocator_take(&epoch)) return;
  os_log(OS_LOG_DEFAULT, "oneios-allocator: epoch=%{public}u owner=%{public}s class=%{public}s instance=%{public}p selector=%{public}s value=%{public}llu (0x%{public}llx)", epoch, class_getName(owner), object_getClassName(self), (void *)self, sel_getName(cmd), (unsigned long long)value, (unsigned long long)value);
}
static unsigned oneios_allocator_output_index(id key) {
  if (![key isKindOfClass:[NSString class]]) return 0;
  static NSString *const names[] = { @"PrimaryScaler", @"SecondaryScaler", @"IntermediateTap", @"StillImage", @"Depth", @"Raw", @"SecureSurfaces", @"StillImageRaw", @"StillImageIntermediateTap", @"StillImageQuadra", @"HueMap", @"FrontEndPyramidScale0", @"FrontEndPyramidScale1" };
  for (unsigned i = 0; i < sizeof(names) / sizeof(names[0]); ++i)
    if ([key isEqualToString:names[i]]) return i + 1;
  return 0;
}
static void oneios_allocator_outputs(id self, Class owner, SEL cmd, id value) {
  unsigned epoch;
  if (!oneios_allocator_take(&epoch)) return;
  // Don't publish private descriptions or arbitrary objects. Only recognize
  // the provider's own finite output-name vocabulary, and preserve its return.
  bool map = [value isKindOfClass:[NSDictionary class]];
  bool collection = map || [value isKindOfClass:[NSArray class]] || [value isKindOfClass:[NSSet class]] || [value isKindOfClass:[NSOrderedSet class]];
  unsigned mask = 0, unknown = 0;
  NSUInteger count = collection ? [value count] : 0;
  // Unexpected collection sizes get a class/count-only observation.
  if (collection && count <= 64) for (id key in value) {
    unsigned i = oneios_allocator_output_index(key);
    if (i) mask |= 1u << (i - 1);
    else unknown++;
  }
  os_log(OS_LOG_DEFAULT, "oneios-allocator: epoch=%{public}u owner=%{public}s class=%{public}s instance=%{public}p selector=%{public}s resultClass=%{public}s count=%{public}lu decoded=%{public}d primary=%{public}d secondary=%{public}d tap=%{public}d mask=%{public}x unknown=%{public}u", epoch, class_getName(owner), object_getClassName(self), (void *)self, sel_getName(cmd), value ? object_getClassName(value) : "nil", (unsigned long)count, collection && count <= 64, !!(mask & 1), !!(mask & 2), !!(mask & 4), mask, unknown);
  if (map && count <= 64) {
    for (NSString *key in @[@"PrimaryScaler", @"SecondaryScaler", @"IntermediateTap"]) {
      id details = value[key];
      if (![details isKindOfClass:[NSDictionary class]]) continue;
      id w = details[@"NativeWidth"], h = details[@"NativeHeight"];
      id minScale = details[@"MinScaleFactor"], maxScale = details[@"MaxScaleFactor"];
      id downscale = details[@"MaxDownscaleFactor"], align = details[@"OutputWidthAlignmentRequirement"];
      id formats = details[@"SupportedPixelFormats"];
      unsigned pf = 0;
      if ([formats isKindOfClass:[NSArray class]] && [formats count] <= 64) {
        if ([formats containsObject:@0x34323076]) pf |= 1;
        if ([formats containsObject:@0x34323066]) pf |= 2;
      }
#define ONEIOS_ALLOC_NUM(v) ([v isKindOfClass:[NSNumber class]] ? [v doubleValue] : -1.0)
      os_log(OS_LOG_DEFAULT, "oneios-allocator: epoch=%{public}u instance=%{public}p output=%{public}s native=%{public}gx%{public}g minScale=%{public}g maxScale=%{public}g maxDown=%{public}g align=%{public}g NV12mask=%{public}u", epoch, (void *)self, [key UTF8String], ONEIOS_ALLOC_NUM(w), ONEIOS_ALLOC_NUM(h), ONEIOS_ALLOC_NUM(minScale), ONEIOS_ALLOC_NUM(maxScale), ONEIOS_ALLOC_NUM(downscale), ONEIOS_ALLOC_NUM(align), pf);
#undef ONEIOS_ALLOC_NUM
    }
  }
}
static void oneios_allocator_candidate(id self, Class owner, SEL cmd, id outputID, bool value) {
  unsigned epoch;
  if (!oneios_allocator_take(&epoch)) return;
  os_log(OS_LOG_DEFAULT, "oneios-allocator: epoch=%{public}u owner=%{public}s class=%{public}s instance=%{public}p selector=%{public}s outputIndex=%{public}u value=%{public}d", epoch, class_getName(owner), object_getClassName(self), (void *)self, sel_getName(cmd), oneios_allocator_output_index(outputID), value);
}
enum OneIOSAllocatorSelectorKind { OneIOSAllocBool, OneIOSAllocInt, OneIOSAllocOutputs, OneIOSAllocCandidate };
static const struct {
  const char *name; enum OneIOSAllocatorSelectorKind kind;
} oneios_allocator_selectors[] = {
  {"previewOutputEnabled", OneIOSAllocBool},
  {"videoCaptureOutputEnabled", OneIOSAllocBool},
  {"secondaryPreviewOutputEnabled", OneIOSAllocBool},
  {"secondaryVideoCaptureOutputEnabled", OneIOSAllocBool},
  {"supportedOutputs", OneIOSAllocOutputs},
  {"smartStyleOnPreviewOutputEnabled", OneIOSAllocBool},
  {"smartStyleOnSecondaryPreviewOutputEnabled", OneIOSAllocBool},
  {"smartStyleOnSecondaryVideoCaptureOutputEnabled", OneIOSAllocBool},
  {"primaryScalerDeprioritized", OneIOSAllocBool},
  {"geometricDistortionCorrectionOnVideoCaptureOutputEnabled", OneIOSAllocBool},
  {"clientVideoFormat", OneIOSAllocInt},
  {"geometricDistortionCorrectionOnPreviewOutputEnabled", OneIOSAllocBool},
  {"sensorRawOutputEnabled", OneIOSAllocBool},
  {"depthOutputEnabled", OneIOSAllocBool},
  {"sensorRawStillImageOutputEnabled", OneIOSAllocBool},
  {"secureVideoOutputEnabled", OneIOSAllocBool},
  {"optimizeBandwidthForPreviewOutput", OneIOSAllocBool},
  {"RGBIRStereoFusionEnabled", OneIOSAllocBool},
  {"depthType", OneIOSAllocInt},
  // These private helpers were direct-called in 24C69; hook only if a future
  // compatible build exposes them in its dynamic method path. No invocation.
  {"_primaryScalerIsAvailable", OneIOSAllocBool},
  {"_secondaryScalerIsAvailable", OneIOSAllocBool},
  {"_isVideoCaptureOutputSupportedByOutputID:", OneIOSAllocCandidate},
  {"_smartStyleApplyRequiresOutputID:", OneIOSAllocCandidate},
  {"_preferIntermediateTapOverSecondaryScalerForPreviewOutputBasedOnBandwidth", OneIOSAllocBool},
  {"_preferPrimaryScalerOverIntermediateTapForVideoOutputBasedOnBandwidth", OneIOSAllocBool},
};
static IMP oneios_allocator_wrapper(Class owner, Method m, enum OneIOSAllocatorSelectorKind kind) {
  SEL cmd = method_getName(m);
  IMP original = method_getImplementation(m);
  const char *enc = method_getTypeEncoding(m);
  if (!enc || !original) return NULL;
  // Only exact ARM64 ABI encodings. Each block captures its own original
  // implementation, including when a subclass calls an instrumented super.
#define ONEIOS_WRAP_NUMBER(type, encoding) if (!strcmp(enc, encoding)) return imp_implementationWithBlock(^type(id self) { type value = ((type (*)(id, SEL))original)(self, cmd); oneios_allocator_number(self, owner, cmd, (uint64_t)value); return value; })
  if (kind == OneIOSAllocBool && method_getNumberOfArguments(m) == 2) {
    ONEIOS_WRAP_NUMBER(BOOL, "B16@0:8");
    ONEIOS_WRAP_NUMBER(signed char, "c16@0:8");
  } else if (kind == OneIOSAllocInt && method_getNumberOfArguments(m) == 2) {
    ONEIOS_WRAP_NUMBER(int, "i16@0:8");
    ONEIOS_WRAP_NUMBER(unsigned int, "I16@0:8");
    ONEIOS_WRAP_NUMBER(long long, "q16@0:8");
    ONEIOS_WRAP_NUMBER(unsigned long long, "Q16@0:8");
  } else if (kind == OneIOSAllocOutputs && method_getNumberOfArguments(m) == 2 && !strcmp(enc, "@16@0:8")) {
    return imp_implementationWithBlock(^id(id self) {
      id value = ((id (*)(id, SEL))original)(self, cmd);
      @try { oneios_allocator_outputs(self, owner, cmd, value); } @catch (NSException *exception) { (void)exception; }
      return value;
    });
  } else if (kind == OneIOSAllocCandidate && method_getNumberOfArguments(m) == 3 && !strcmp(enc, "B24@0:8@16")) {
    return imp_implementationWithBlock(^BOOL(id self, id outputID) {
      BOOL value = ((BOOL (*)(id, SEL, id))original)(self, cmd, outputID);
      @try { oneios_allocator_candidate(self, owner, cmd, outputID, value); } @catch (NSException *exception) { (void)exception; }
      return value;
    });
  }
#undef ONEIOS_WRAP_NUMBER
  return NULL;
}
static void oneios_install_allocator_trace(void) {
  static const char *const names[] = {
    "BWMultiStreamCameraSourceNodeConfiguration", "BWMultiStreamCameraSourceNode",
    "BWFigVideoCaptureStream", "BWFigVideoCaptureDevice", "FigCaptureSourceVideoFormat"
  };
  static bool scanned[sizeof(names) / sizeof(names[0])];
  static pthread_mutex_t installLock = PTHREAD_MUTEX_INITIALIZER;
  pthread_mutex_lock(&installLock);
  const unsigned selectorCount = sizeof(oneios_allocator_selectors) / sizeof(oneios_allocator_selectors[0]);
  static unsigned seen[sizeof(oneios_allocator_selectors) / sizeof(oneios_allocator_selectors[0])] = {0};
  static unsigned found[sizeof(oneios_allocator_selectors) / sizeof(oneios_allocator_selectors[0])] = {0};
  bool newlyScanned = false;
  for (unsigned i = 0; i < sizeof(names) / sizeof(names[0]); ++i) {
      if (scanned[i]) continue;
      Class owner = objc_getClass(names[i]);
      const char *image = owner ? class_getImageName(owner) : NULL;
      if (!image || (!strstr(image, "/CMCapture.framework/") && !strstr(image, "/CMCaptureCore.framework/"))) continue;
      scanned[i] = true;
      newlyScanned = true;
      unsigned methodCount = 0;
      // class_copyMethodList contains declarations belonging to this class,
      // not inherited methods, and therefore never changes Foundation getters.
      Method *methods = class_copyMethodList(owner, &methodCount);
      for (unsigned j = 0; j < methodCount; ++j) {
        const char *methodName = sel_getName(method_getName(methods[j]));
        for (unsigned k = 0; k < selectorCount; ++k) {
          if (strcmp(methodName, oneios_allocator_selectors[k].name)) continue;
          seen[k]++;
          IMP wrapper = oneios_allocator_wrapper(owner, methods[j], oneios_allocator_selectors[k].kind);
          if (wrapper) { method_setImplementation(methods[j], wrapper); found[k]++; }
          break;
        }
      }
      free(methods);
    }
  if (newlyScanned) for (unsigned k = 0; k < selectorCount; ++k)
    os_log(OS_LOG_DEFAULT, "oneios-allocator: install selector=%{public}s seen=%{public}u ABI-matched=%{public}u", oneios_allocator_selectors[k].name, seen[k], found[k]);
  pthread_mutex_unlock(&installLock);
}
