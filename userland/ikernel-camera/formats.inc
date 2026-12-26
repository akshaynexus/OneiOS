// SPDX-License-Identifier: GPL-3.0-or-later
// Fig's named stream modes are sourced only from the loaded camera profile.
// Only Photo/shared transport has a separate full-size still. Named dedicated
// movie modes take a snapshot of the same movie frame (no high-res still).
// Included by build_ikernel_guest.rs after StreamState.
// The wire carries bounded NV12/readout buffers, not the sensor's marketing
// pixel count. Validate before any narrowing cast or configuring a pool.
static BOOL oneios_stream_geometry_ok(id format) {
  if (![format isKindOfClass:[NSDictionary class]]) return NO;
  id w = format[@"SensorWidth"], h = format[@"SensorHeight"];
  if (![w isKindOfClass:[NSNumber class]] || ![h isKindOfClass:[NSNumber class]]) return NO;
  double width = [w doubleValue], height = [h doubleValue];
  return width >= 1 && width <= 4096 && height >= 1 && height <= 3072 &&
         width == (int)width && height == (int)height;
}

// The fwprep-only marker names graph placeholders, not physical AV device
// formats. Validate the exact row and reject any malformed or conflicting marker.
// A placeholder is still a movie format for Fig's cadence/output configuration.
static bool oneios_uhd_format_name(id name) {
  return [name isEqual:@"2160p24"] || [name isEqual:@"2160p30"] || [name isEqual:@"2160p60"];
}
static uint16_t oneios_valid_standby_row(id name, id row) {
  if (!oneios_uhd_format_name(name) || !oneios_stream_geometry_ok(row) ||
      [row[@"SensorWidth"] intValue] != 3840 || [row[@"SensorHeight"] intValue] != 2160) return 0;
  id value = row[@"MaxFrameRate"];
  if (![value isKindOfClass:[NSNumber class]]) return 0;
  double rate = [value doubleValue];
  if ((rate != 24 && rate != 30 && rate != 60) || ![name isEqual:[NSString stringWithFormat:@"2160p%d", (int)rate]]) return 0;
  return oneios_video_tuple(3840, 2160, (int)rate);
}

static bool oneios_exact_number(id value, int expected) {
  return [value isKindOfClass:[NSNumber class]] && [value doubleValue] == expected;
}

// The marker alone cannot create a mode. Verify both native24 and nominal25
// Device/StreamFormat rows before exposing the PAL alias to Fig, and require
// the current physical role's native24 capability (checked by the caller).
static bool oneios_valid_fhd25_alias(id marker, id formats, id deviceFormats, bool dedicated) {
  if (!dedicated || marker != (id)kCFBooleanTrue || ![formats isKindOfClass:[NSDictionary class]] ||
      ![deviceFormats isKindOfClass:[NSDictionary class]]) return false;
  for (int fps = 24; fps <= 25; ++fps) {
    NSString *name = [NSString stringWithFormat:@"1080p%d", fps];
    id fig = formats[name], device = deviceFormats[name];
    if (![fig isKindOfClass:[NSDictionary class]] || ![device isKindOfClass:[NSDictionary class]] ||
        !oneios_exact_number(fig[@"SensorWidth"], 1920) || !oneios_exact_number(fig[@"SensorHeight"], 1080) ||
        !oneios_exact_number(fig[@"MaxFrameRate"], fps) ||
        !oneios_exact_number(device[@"Width"], 1920) || !oneios_exact_number(device[@"Height"], 1080) ||
        ![device[@"CaptureStreamFormat"] isEqual:name] || !oneios_exact_number(device[@"MinFrameRate"], fps) ||
        !oneios_exact_number(device[@"MaxFrameRate"], fps) || !oneios_exact_number(device[@"MaxFrameRateOverride"], fps))
      return false;
  }
  return true;
}

static NSArray *oneios_supported_formats(NSDictionary *formats, NSDictionary *deviceFormats, NSDictionary *presets,
                                         int stillWidth, int stillHeight, bool separateVideo, NSSet **outVideoNames,
                                         int *outFallbackWidth, int *outFallbackHeight, int *outFallbackFps,
                                         id standbyDeclarations, uint16_t *outStandbyModes, bool fhd25Alias) {
  if (outVideoNames) *outVideoNames = nil;
  if (outStandbyModes) *outStandbyModes = 0;
  __block int fallbackWidth = stillWidth > 1920 ? 1920 : stillWidth;
  __block int fallbackHeight = stillHeight > 1080 ? 1080 : stillHeight;
  __block int fallbackFps = 0;
  if (outFallbackWidth) *outFallbackWidth = fallbackWidth;
  if (outFallbackHeight) *outFallbackHeight = fallbackHeight;
  if (outFallbackFps) *outFallbackFps = 0;
  if (![formats isKindOfClass:[NSDictionary class]] || formats.count == 0) return @[];
  __block NSString *photoStreamName = nil;
  __block NSString *photoDeviceFormatName = nil;
  __block NSString *chosenPhotoPreset = nil;
  NSMutableSet *photoNames = [NSMutableSet set];
  if ([presets isKindOfClass:[NSDictionary class]] && [deviceFormats isKindOfClass:[NSDictionary class]]) {
    [presets enumerateKeysAndObjectsUsingBlock:^(id preset, id value, BOOL *stop) {
      (void)stop;
      if (![preset isKindOfClass:[NSString class]] || ![value isKindOfClass:[NSDictionary class]] ||
          [(NSString *)preset rangeOfString:@"Photo" options:NSCaseInsensitiveSearch].location == NSNotFound) return;
      id deviceFormatName = value[@"DeviceFormat"];
      NSDictionary *deviceFormat = [deviceFormatName isKindOfClass:[NSString class]] ? deviceFormats[deviceFormatName] : nil;
      id streamName = [deviceFormat isKindOfClass:[NSDictionary class]] ? deviceFormat[@"CaptureStreamFormat"] : nil;
      if ([deviceFormatName isKindOfClass:[NSString class]] &&
          [streamName isKindOfClass:[NSString class]] && [formats[streamName] isKindOfClass:[NSDictionary class]]) {
        [photoNames addObject:streamName];
        // V54 can carry Photo plus several still-resolution presets. Pick the
        // canonical Photo deterministically and never classify the others as video.
        NSString *canonical = @"AVCaptureSessionPresetPhoto";
        if (!chosenPhotoPreset || [preset isEqualToString:canonical] ||
            (![chosenPhotoPreset isEqualToString:canonical] && [preset compare:chosenPhotoPreset] == NSOrderedAscending)) {
          chosenPhotoPreset = preset;
          photoStreamName = streamName;
          photoDeviceFormatName = deviceFormatName;
        }
      }
    }];
  }
  NSMutableSet *videoNames = [NSMutableSet set];
  if (photoStreamName && [deviceFormats isKindOfClass:[NSDictionary class]]) {
    for (id value in deviceFormats.allValues) {
      if (![value isKindOfClass:[NSDictionary class]]) continue;
      id name = value[@"CaptureStreamFormat"];
      if ([name isKindOfClass:[NSString class]] && [formats[name] isKindOfClass:[NSDictionary class]] &&
          ![photoNames containsObject:name]) {
        if (separateVideo && [name isEqual:@"1080p25"] && !fhd25Alias) continue;
        [videoNames addObject:name];
      }
    }
  }
  // Do not confuse an unsupported secondary's graph geometry with a photo
  // sensor. The actual physical route table remains the authority for Start.
  if (separateVideo && photoStreamName && [standbyDeclarations isKindOfClass:[NSArray class]] &&
      [standbyDeclarations count] <= 3 && outStandbyModes) {
    NSMutableSet *standbyNames = [NSMutableSet set];
    uint16_t standbyModes = 0;
    for (id name in standbyDeclarations) {
      uint16_t tuple = [name isKindOfClass:[NSString class]] ? oneios_valid_standby_row(name, formats[name]) : 0;
      if (!tuple || (standbyModes & tuple) || [photoNames containsObject:name] || [videoNames containsObject:name]) {
        [standbyNames removeAllObjects];
        standbyModes = 0;
        break;
      }
      standbyModes |= tuple;
      [standbyNames addObject:name];
    }
    *outStandbyModes = standbyModes;
    [videoNames unionSet:standbyNames];
  }
  // Only legacy profiles share the sensor entry for every video preset. With
  // named modes, VGA can still share Photo and must not shrink its preview.
  if (photoStreamName && !videoNames.count && [presets isKindOfClass:[NSDictionary class]] &&
      [deviceFormats isKindOfClass:[NSDictionary class]]) {
    __block long long bestArea = -1;
    [presets enumerateKeysAndObjectsUsingBlock:^(id preset, id value, BOOL *stop) {
      (void)stop;
      if (![preset isKindOfClass:[NSString class]] || ![value isKindOfClass:[NSDictionary class]] ||
          [(NSString *)preset rangeOfString:@"Photo" options:NSCaseInsensitiveSearch].location != NSNotFound) return;
      id deviceFormatName = value[@"DeviceFormat"];
      NSDictionary *deviceFormat = [deviceFormatName isKindOfClass:[NSString class]] ? deviceFormats[deviceFormatName] : nil;
      id streamName = [deviceFormat isKindOfClass:[NSDictionary class]] ? deviceFormat[@"CaptureStreamFormat"] : nil;
      if (![deviceFormatName isKindOfClass:[NSString class]] ||
          ![streamName isKindOfClass:[NSString class]] || ![streamName isEqualToString:photoStreamName] ||
          [deviceFormatName isEqualToString:photoDeviceFormatName]) return;
      int width = [deviceFormat[@"Width"] intValue], height = [deviceFormat[@"Height"] intValue];
      if (width <= 0 || height <= 0 || width > 4096 || height > 3072) return;
      id rate = value[@"MaxFrameRate"] ?: deviceFormat[@"MaxFrameRateOverride"];
      int fps = [rate isKindOfClass:[NSNumber class]] ? [rate intValue] : 0;
      long long area = (long long)width * height;
      if (area > bestArea || (area == bestArea && fps > fallbackFps)) {
        bestArea = area;
        fallbackWidth = width;
        fallbackHeight = height;
        fallbackFps = fps;
      }
    }];
  }
  if (outFallbackWidth) *outFallbackWidth = fallbackWidth;
  if (outFallbackHeight) *outFallbackHeight = fallbackHeight;
  if (outFallbackFps) *outFallbackFps = fallbackFps;
  NSArray *names = [[formats allKeys] sortedArrayUsingSelector:@selector(compare:)];
  NSMutableArray *result = [NSMutableArray arrayWithCapacity:names.count];
  NSDictionary *stillOutput = @{
    @"NativeWidth" : @(stillWidth), @"NativeHeight" : @(stillHeight),
    @"SupportedPixelFormats" : @[ @0x34323076, @0x34323066 ]
  };
  for (id name in names) {
    id value = formats[name];
    if (![name isKindOfClass:[NSString class]] || ![value isKindOfClass:[NSDictionary class]]) continue;
    // An undeclared PAL row is not a fallback Photo sensor, even if an older
    // profile has left it behind. Only the validated FHD alias is allowed.
    if (separateVideo && [name isEqual:@"1080p25"] && (!fhd25Alias || ![videoNames containsObject:name])) continue;
    // An unrecognized/unreferenced graph-only UHD row cannot masquerade as
    // Photo, including on an old profile with stale/malformed marker metadata.
    if (separateVideo && oneios_uhd_format_name(name) && ![videoNames containsObject:name] &&
        ![photoNames containsObject:name]) continue;
    NSDictionary *entry = value;
    if (!oneios_stream_geometry_ok(entry)) continue;
    int width = [entry[@"SensorWidth"] intValue], height = [entry[@"SensorHeight"] intValue];
    NSMutableDictionary *format = [NSMutableDictionary dictionaryWithCapacity:8];
    format[@"FormatName"] = name;
    format[@"SensorWidth"] = @(width);
    format[@"SensorHeight"] = @(height);
    // Fig matches the named sensor mode above. The continuous sample
    // description must instead match PrimaryScaler, including in Photo.
    BOOL videoMode = [videoNames containsObject:name];
    int previewWidth = videoMode ? width : fallbackWidth;
    int previewHeight = videoMode ? height : fallbackHeight;
    CMVideoFormatDescriptionRef description = NULL;
    if (CMVideoFormatDescriptionCreate(NULL, 0x34323066u, previewWidth, previewHeight, NULL, &description) == noErr &&
        description != NULL) {
      format[@"FormatDescription"] = (id)description;
      CFRelease(description);
    }
    format[@"VideoMinFrameRate"] = @2.0;
    format[@"VideoMaxIntegrationTime"] = @(1000000 / 15);
    id maxRate = entry[@"MaxFrameRate"];
    if ([maxRate isKindOfClass:[NSNumber class]] && [maxRate intValue] > 0) {
      format[@"VideoMaxFrameRate"] = maxRate;
      if (videoMode) {
        // This named tuple is requested as fixed-rate on the wire. A 120 Hz
        // entry cannot advertise a 2 Hz floor or a 66.7 ms exposure.
        format[@"VideoMinFrameRate"] = maxRate;
        format[@"VideoMaxIntegrationTime"] = @(1000000 / [maxRate intValue]);
      }
    }
    NSDictionary *videoOutput = @{
      @"NativeWidth" : @(previewWidth), @"NativeHeight" : @(previewHeight),
      @"SupportedPixelFormats" : @[ @0x34323076, @0x34323066 ]
    };
    NSDictionary *rawOutput = @{
      @"NativeWidth" : @(width), @"NativeHeight" : @(height),
      @"SupportedPixelFormats" : @[ @0x62766338, @0x62786338, @0x62676734, @0x72676734,
                                     @0x67627234, @0x67726234, @0x62677032, @0x62703136,
                                     @0x34323066, @0x34323076 ]
    };
    NSDictionary *hueOutput = @{
      @"NativeWidth" : @(previewWidth), @"NativeHeight" : @(previewHeight),
      @"SupportedPixelFormats" : @[ @0x4c303038, @0x34323066, @0x34323076, @0x42475241 ]
    };
    // StillImage uses the movie frame's pixels and PTS, not the Photo reader;
    // its passive IntermediateTap reports the same negotiated ceiling.
    NSDictionary *processedStill = separateVideo && videoMode ? videoOutput : stillOutput;
    format[@"SupportedOutputs"] = @{
      @"PrimaryScaler" : videoOutput,
      @"IntermediateTap" : videoOutput,
      @"SecondaryScaler" : videoOutput,
      @"Depth" : videoOutput,
      @"StillImage" : processedStill,
      @"StillImageRaw" : rawOutput,
      @"Raw" : rawOutput,
      @"StillImageQuadra" : rawOutput,
      @"StillImageIntermediateTap" : processedStill,
      @"HueMap" : hueOutput,
      @"FrontEndPyramidScale0" : videoOutput,
      @"FrontEndPyramidScale1" : videoOutput,
      @"SecureSurfaces" : videoOutput
    };
    format[@"SensorRawPixelFormat"] = @0x62766338;
    [result addObject:format];
  }
  if (outVideoNames) *outVideoNames = [videoNames copy];
  return [[result copy] autorelease];
}

static int oneios_default_format_index(NSArray *formats, NSSet *videoNames, uint16_t standbyModes) {
  // Sorting names puts "1080p120" before "1080p30". Never start a camera
  // at 120 merely because we added that mode. Prefer ordinary 1080p30,
  // then a supported 30/24/60/120 mode; do not manufacture a default.
  int bestIndex = -1, bestRank = 999;
  for (NSUInteger index = 0; index < formats.count; index++) {
    id value = formats[index];
    id name = [value isKindOfClass:[NSDictionary class]] ? value[@"FormatName"] : nil;
    if (![name isKindOfClass:[NSString class]] || ![videoNames containsObject:name]) continue;
    int w = [value[@"SensorWidth"] intValue], h = [value[@"SensorHeight"] intValue];
    int fps = [value[@"VideoMaxFrameRate"] intValue];
    if (standbyModes & oneios_video_tuple(w, h, fps)) continue;
    int rateRank = fps == 30 ? 0 : fps == 24 ? 1 : fps == 60 ? 2 : fps == 120 ? 3 : 4;
    int sizeRank = w == 1920 && h == 1080 ? 0 : w == 1280 && h == 720 ? 1 : 2;
    int rank = 3 * rateRank + sizeRank;
    if (rank < bestRank) { bestRank = rank; bestIndex = (int)index; }
  }
  if (bestIndex >= 0) return bestIndex;
  // Malformed/no Photo profiles must not initialize a physical stream to an
  // unsupported graph-only slot, even when it is the first/only sorted row.
  for (NSUInteger index = 0; index < formats.count; index++) {
    id value = formats[index];
    if (![value isKindOfClass:[NSDictionary class]]) continue;
    uint16_t tuple = oneios_video_tuple([value[@"SensorWidth"] intValue], [value[@"SensorHeight"] intValue],
                                       [value[@"VideoMaxFrameRate"] intValue]);
    if (!(standbyModes & tuple)) return (int)index;
  }
  return -1;
}

// On hardware where a named Video mode opens a still-less session, an app
// that simply starts the camera must get Photo by default. Only a subsequent
// explicit Video FormatIndex may opt into a recording-only reader.
static int oneios_initial_mode_index(NSArray *formats, NSSet *videoNames, id photoName, bool separateVideo, uint16_t standbyModes) {
  if (separateVideo) {
    int firstStill = -1;
    for (NSUInteger index = 0; index < formats.count; index++) {
      id name = formats[index][@"FormatName"];
      if (![name isKindOfClass:[NSString class]] || [videoNames containsObject:name]) continue;
      if ([name isEqual:photoName]) return (int)index;
      if (firstStill < 0) firstStill = (int)index;
    }
    if (firstStill >= 0) return firstStill;
  }
  return oneios_default_format_index(formats, videoNames, standbyModes);
}

// A graph-only configuration exception is never safe during Start/open,
// a live pump, or its deferred format-restart handoff.
static bool oneios_stream_busy_for_standby(const struct StreamState *state) {
  return state->control || state->pumping || state->opening || state->formatRestartPending;
}

// Photo and Video can share the same NV12 transport. A pump draining
// after Stop cannot accept a new mode, even if its dimensions match.
static bool oneios_reuse_transport(bool pumping, int control, bool separateVideo, int width, int height, int fps,
                                   int nextWidth, int nextHeight, int nextFPS) {
  return pumping && control != 0 && width == nextWidth && height == nextHeight &&
         (!separateVideo || (fps > 0) == (nextFPS > 0)) &&
         (fps > 0 ? fps : 30) == (nextFPS > 0 ? nextFPS : 30);
}

static bool oneios_can_emit(uint64_t currentSession, uint64_t session, int control, bool outputsChanged) {
  return currentSession == session && control != 0 && !outputsChanged;
}

// Closing the duplicate control fd wakes the pump via shutdown. Retain the
// graph and let its one existing pump reopen after it releases the old pools.
// A real Stop cancels this handoff and advances session, even during open().
static int oneios_retire_transport_locked(struct StreamState *state) {
  if (!state->control || !state->pumping) return -1;
  int fd = state->control - 1;
  state->control = 0;
  state->hasStillOutput = false;
  state->formatRestartPending = true;
  return fd;
}

static bool oneios_restart_due_locked(const struct StreamState *state, uint64_t session) {
  return state->formatRestartPending && !state->pumping && !state->control && state->session == session;
}

static BOOL oneios_can_keep_transport_locked(const struct StreamState *state, int index) {
  if (index < 0 || (NSUInteger)index >= state->supportedFormats.count) return NO;
  if ((!state->pumping && state->control == 0) || index == state->formatIndex) return YES;
  NSDictionary *format = state->supportedFormats[(NSUInteger)index];
  NSDictionary *primary = format[@"SupportedOutputs"][@"PrimaryScaler"];
  int fps = [state->videoFormatNames containsObject:format[@"FormatName"]]
      ? oneios_format_capture_rate(format, state->fhd25Alias) : state->fallbackVideoFPS;
  return oneios_reuse_transport(state->pumping, state->control, state->separateVideoTransport,
                                state->wireWidth, state->wireHeight,
                                state->wireFPS, [primary[@"NativeWidth"] intValue],
                                [primary[@"NativeHeight"] intValue], fps);
}

// Fig writes one port at a time. Replace each supplied binding in full so
// a removed pool or handler cannot survive in that port. An empty map clears all.
static NSDictionary *oneios_update_outputs(NSDictionary *previous, NSDictionary *update) {
  if (!update.count) return update;
  // The first write after Stop has no base, but Fig can already send
  // per-port removals in it. Never publish NSNull as an enabled flag or binding.
  NSMutableDictionary *merged = [previous isKindOfClass:[NSDictionary class]]
      ? [[previous mutableCopy] autorelease] : [NSMutableDictionary dictionaryWithCapacity:update.count];
  for (id key in update) {
    id value = update[key];
    // Only named ports have deletion semantics. Leave malformed keys and all
    // other values visible to the graph validator rather than accepting them.
    if (value == [NSNull null] && [key isKindOfClass:[NSString class]]) [merged removeObjectForKey:key];
    else merged[key] = value;
  }
  return merged;
}

// Processed movie-frame snapshot and its passive tap only, never RAW.
static BOOL oneios_processed_still_port(NSString *key) {
  return [key isEqualToString:@"StillImage"] || [key isEqualToString:@"StillImageIntermediateTap"];
}

static BOOL oneios_movie_snapshot_locked(const struct StreamState *state) {
  return state->separateVideoTransport && state->formatIndex >= 0 &&
      (NSUInteger)state->formatIndex < state->supportedFormats.count &&
      [state->videoFormatNames containsObject:state->supportedFormats[(NSUInteger)state->formatIndex][@"FormatName"]];
}

static int oneios_output_dim(id value) {
  if (![value isKindOfClass:[NSNumber class]]) return 0;
  double n = [value doubleValue];
  return n >= 1 && n <= 4096 && n == (int)n ? (int)n : 0;
}

static BOOL oneios_pool_size(id pool, int *w, int *h) {
  if (!pool || CFGetTypeID((CFTypeRef)pool) != CVPixelBufferPoolGetTypeID()) return NO;
  NSDictionary *attrs = (NSDictionary *)CVPixelBufferPoolGetPixelBufferAttributes((CVPixelBufferPoolRef)pool);
  *w = oneios_output_dim(attrs[(id)kCVPixelBufferWidthKey]);
  *h = oneios_output_dim(attrs[(id)kCVPixelBufferHeightKey]);
  return *w && *h;
}

// A pool is immutable. Never report a new Width/Height while handing back
// the old pool. Fig also writes pool-only bindings without Width or Height.
static void oneios_movie_snapshot_geometry(NSMutableDictionary *config, int w, int h, int oldW, int oldH) {
  int x = oneios_output_dim(config[@"Width"]), y = oneios_output_dim(config[@"Height"]);
  id pool = config[@"BufferPool"];
  int pw = 0, ph = 0;
  BOOL validPool = oneios_pool_size(pool, &pw, &ph) && pw <= w && ph <= h &&
      (!config[@"Width"] || pw == x) && (!config[@"Height"] || ph == y);
  if (pool && !validPool) [config removeObjectForKey:@"BufferPool"];
  // An unbound old default is not an explicit negotiation: grow it with
  // the next mode. This only retires stale bindings at a real geometry transition.
  BOOL negotiated = x > 0 && y > 0 && x <= w && y <= h && (x != oldW || y != oldH);
  config[@"Width"] = @(validPool ? pw : negotiated ? x : w);
  config[@"Height"] = @(validPool ? ph : negotiated ? y : h);
}

static void oneios_return_photo_geometry(NSMutableDictionary *config, int w, int h) {
  int pw = 0, ph = 0;
  if (config[@"BufferPool"] && (!oneios_pool_size(config[@"BufferPool"], &pw, &ph) || pw != w || ph != h))
    [config removeObjectForKey:@"BufferPool"];
  config[@"Width"] = @(w);
  config[@"Height"] = @(h);
}

static NSDictionary *oneios_movie_snapshot_readback(id saved, NSDictionary *base) {
  NSMutableDictionary *config = [saved isKindOfClass:[NSDictionary class]]
      ? [[saved mutableCopy] autorelease] : [NSMutableDictionary dictionary];
  // Read-only: a new pool explicitly supplied *after* selection is the actual
  // binding used by the pump. Never hide or discard it, even if it is larger
  // than the native movie. Only supply missing fields in a partial dictionary.
  int pw = 0, ph = 0;
  BOOL pooled = oneios_pool_size(config[@"BufferPool"], &pw, &ph);
  if (!config[@"Width"]) config[@"Width"] = pooled ? @(pw) : base[@"Width"];
  if (!config[@"Height"]) config[@"Height"] = pooled ? @(ph) : base[@"Height"];
  if (![config[@"PixelFormat"] intValue]) config[@"PixelFormat"] = base[@"PixelFormat"];
  return config;
}

static BOOL oneios_select_format_locked(struct StreamState *state, int index, int *retired) {
  if (retired) *retired = -1;
  if (index < 0 || (NSUInteger)index >= state->supportedFormats.count) return NO;
  if (state->pumping && index == state->formatIndex) return YES;
  NSDictionary *format = state->supportedFormats[(NSUInteger)index];
  NSNumber *width = format[@"SensorWidth"], *height = format[@"SensorHeight"];
  if (![width isKindOfClass:[NSNumber class]] || ![height isKindOfClass:[NSNumber class]]) return NO;
  BOOL wasMovie = oneios_movie_snapshot_locked(state);
  int oldStillW = wasMovie ? state->videoWidth : state->width;
  int oldStillH = wasMovie ? state->videoHeight : state->height;
  // IntermediateTap's prior shared default is the preview, not the still.
  int oldPreviewW = state->videoWidth, oldPreviewH = state->videoHeight;
  BOOL sameMovieGeometry = state->separateVideoTransport &&
      [state->properties[@"VideoOutputConfigurations"] isKindOfClass:[NSDictionary class]] &&
      state->formatIndex >= 0 && (NSUInteger)state->formatIndex < state->supportedFormats.count &&
      [state->videoFormatNames containsObject:state->supportedFormats[(NSUInteger)state->formatIndex][@"FormatName"]] &&
      [state->videoFormatNames containsObject:format[@"FormatName"]] &&
      state->videoWidth == [width intValue] && state->videoHeight == [height intValue];
  if (state->control && !oneios_can_keep_transport_locked(state, index)) {
    if (!retired || !state->pumping) return NO;
    *retired = oneios_retire_transport_locked(state);
  }
  state->formatIndex = index;
  BOOL videoMode = [state->videoFormatNames containsObject:format[@"FormatName"]];
  BOOL preserveLegacyConfiguration = !videoMode && state->videoFormatNames.count == 0 &&
      state->fallbackVideoFPS > 0;
  state->videoWidth = videoMode ? [width intValue] : state->fallbackVideoWidth;
  state->videoHeight = videoMode ? [height intValue] : state->fallbackVideoHeight;
  NSNumber *rate = videoMode && [format[@"VideoMaxFrameRate"] isKindOfClass:[NSNumber class]]
      ? format[@"VideoMaxFrameRate"] : nil;
  state->videoFPS = rate ? [rate intValue] : state->fallbackVideoFPS;
  state->properties[@"FormatIndex"] = @(index);
  if (videoMode && state->videoFPS > 0) {
    state->properties[@"MinimumFrameRate"] = @(state->videoFPS);
    state->properties[@"MaximumFrameRate"] = @(state->videoFPS);
  } else if (state->videoFPS > 0) {
    if (!state->properties[@"MaximumFrameRate"]) state->properties[@"MaximumFrameRate"] = @(state->videoFPS);
  } else if (state->videoFormatNames.count > 0) {
    [state->properties removeObjectForKey:@"MinimumFrameRate"];
    [state->properties removeObjectForKey:@"MaximumFrameRate"];
  }
  // Compatible live switches keep Fig's pool sizes and bindings. It sends
  // updates for individual outputs separately as the graph changes.
  // A cadence-only restart must keep the negotiated preview dimensions, pools,
  // handlers and recording output. They need not be the sensor dimensions.
  if (state->control || sameMovieGeometry) return YES;
  NSMutableDictionary *outputs = [state->properties[@"VideoOutputConfigurations"] isKindOfClass:[NSDictionary class]]
      ? [[state->properties[@"VideoOutputConfigurations"] mutableCopy] autorelease] : [NSMutableDictionary dictionary];
  for (NSString *key in @[@"PrimaryScaler", @"SecondaryScaler", @"IntermediateTap", @"Depth",
                          @"StillImageRaw", @"Raw", @"StillImageQuadra", @"StillImageIntermediateTap",
                          @"HueMap", @"FrontEndPyramidScale0", @"FrontEndPyramidScale1", @"SecureSurfaces"]) {
    NSMutableDictionary *config = [outputs[key] isKindOfClass:[NSDictionary class]]
        ? [[outputs[key] mutableCopy] autorelease] : [NSMutableDictionary dictionary];
    if (videoMode && state->separateVideoTransport && oneios_processed_still_port(key)) {
      oneios_movie_snapshot_geometry(config, state->videoWidth, state->videoHeight, oldPreviewW, oldPreviewH);
    } else if (wasMovie && !videoMode && oneios_processed_still_port(key)) {
      oneios_return_photo_geometry(config, state->videoWidth, state->videoHeight);
    } else {
      if (videoMode || !preserveLegacyConfiguration || ![config[@"Width"] isKindOfClass:[NSNumber class]])
        config[@"Width"] = @(state->videoWidth);
      if (videoMode || !preserveLegacyConfiguration || ![config[@"Height"] isKindOfClass:[NSNumber class]])
        config[@"Height"] = @(state->videoHeight);
    }
    if (![config[@"PixelFormat"] isKindOfClass:[NSNumber class]]) config[@"PixelFormat"] = @0x34323066;
    outputs[key] = config;
  }
  NSMutableDictionary *still = [outputs[@"StillImage"] isKindOfClass:[NSDictionary class]]
      ? [[outputs[@"StillImage"] mutableCopy] autorelease] : [NSMutableDictionary dictionary];
  if (videoMode && state->separateVideoTransport)
    oneios_movie_snapshot_geometry(still, state->videoWidth, state->videoHeight, oldStillW, oldStillH);
  else if (wasMovie)
    oneios_return_photo_geometry(still, state->width, state->height);
  else {
    still[@"Width"] = @(state->width);
    still[@"Height"] = @(state->height);
  }
  if (![still[@"PixelFormat"] isKindOfClass:[NSNumber class]]) still[@"PixelFormat"] = @0x34323066;
  outputs[@"StillImage"] = still;
  state->properties[@"VideoOutputConfigurations"] = outputs;
  return YES;
}

