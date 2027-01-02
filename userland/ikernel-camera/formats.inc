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
// Exact processed still declarations are independent of bounded sensor/preview
// geometry. Never infer from a marketing pixel count or enable RAW/Quadra.
static bool oneios_photo_hires_geometry(uint8_t mask, double w, double h) {
  return ((mask & 1) && w == 5712 && h == 4284) ||
         ((mask & 2) && w == 8160 && h == 6120);
}

static bool oneios_photo_native_geometry(uint8_t mask, double w, double h) {
  return ((mask & 1) && w == 5712 && h == 4284) ||
         ((mask & 2) && w == 8064 && h == 6048);
}

static uint8_t oneios_photo_geometry_mask(id rows, bool native) {
  if (![rows isKindOfClass:[NSArray class]] || ![rows count] || [rows count] > 2) return 0;
  uint8_t mask = 0;
  for (id row in rows) {
    if (![row isKindOfClass:[NSDictionary class]] || [row count] != 2) return 0;
    id w = row[@"Width"], h = row[@"Height"];
    if (![w isKindOfClass:[NSNumber class]] || ![h isKindOfClass:[NSNumber class]]) return 0;
    bool (*geometry)(uint8_t,double,double)=native?oneios_photo_native_geometry:oneios_photo_hires_geometry;
    uint8_t bit = geometry(1,[w doubleValue],[h doubleValue]) ? 1 :
                  geometry(2,[w doubleValue],[h doubleValue]) ? 2 : 0;
    if (!bit || (mask & bit)) return 0;
    mask |= bit;
  }
  return mask;
}
static uint8_t oneios_photo_hires_mask(id rows) { return oneios_photo_geometry_mask(rows,false); }
static uint8_t oneios_photo_native_mask(id rows) {
  return oneios_photo_geometry_mask(rows,true);
}

// Qualified Photo24 uses the sole real 4000x3000 sensor format. StillImage
// resolution is independently negotiated; duplicate identical sensor rows
// cannot reliably select a different native capture graph.
static bool oneios_photo_default_hires(id row) {
  if (![row isKindOfClass:[NSDictionary class]] || [row count]!=2) return false;
  id w=row[@"Width"],h=row[@"Height"];
  return [w isKindOfClass:[NSNumber class]] && [h isKindOfClass:[NSNumber class]] &&
         oneios_photo_hires_geometry(1,[w doubleValue],[h doubleValue]);
}

static bool oneios_photo24_backing(id name, id row, id deviceFormats) {
  if (![@"4000x3000" isEqual:name] || !oneios_stream_geometry_ok(row) ||
      ![row[@"SensorWidth"] isEqual:@4000] || ![row[@"SensorHeight"] isEqual:@3000] ||
      ![row[@"MaxFrameRate"] isEqual:@30] || !oneios_photo_default_hires(row[@"iDroidDefaultPhotoStillSize"]) ||
      ![deviceFormats isKindOfClass:[NSDictionary class]]) return false;
  id native=deviceFormats[@"4000x3000"];
  return [native isKindOfClass:[NSDictionary class]] && [native[@"CaptureStreamFormat"] isEqual:name] &&
         [native[@"Width"] isEqual:@4000] && [native[@"Height"] isEqual:@3000] &&
         (oneios_photo_native_mask(native[@"HighResStillImageDimensions"]) == 1);
}
// 48MP has its own exact Fig sensor identity. This is the only exception
// to the bounded ordinary/video geometry: no 48MP streaming preview or RAW.
static bool oneios_photo48_geometry(id row) {
  return [row isKindOfClass:[NSDictionary class]] && [row[@"SensorWidth"] isEqual:@8064] &&
      [row[@"SensorHeight"] isEqual:@6048] && [row[@"MaxFrameRate"] isEqual:@30];
}
static bool oneios_photo48_backing(id row, id deviceFormats) {
  if (!oneios_photo48_geometry(row) || ![deviceFormats isKindOfClass:[NSDictionary class]] ||
      row[@"iDroidStandbyPhoto48"]) return false;
  id native=deviceFormats[@"8064x6048"], size=row[@"iDroidNativePhoto48StillSize"];
  return [native isKindOfClass:[NSDictionary class]] && [native[@"CaptureStreamFormat"] isEqual:@"8064x6048"] &&
      [native[@"Width"] isEqual:@8064] && [native[@"Height"] isEqual:@6048] &&
      [size isKindOfClass:[NSDictionary class]] && [size count]==2 &&
      [size[@"Width"] isEqual:@8064] && [size[@"Height"] isEqual:@6048] &&
      [native[@"HighResStillImageDimensions"] isEqual:@[@{@"Width":@8064,@"Height":@6048}]];
}
static bool oneios_photo48_standby_backing(id row,id deviceFormats) {
  return oneios_photo48_geometry(row) && [deviceFormats isKindOfClass:[NSDictionary class]] &&
      !deviceFormats[@"8064x6048"] && !row[@"iDroidNativePhoto48StillSize"] &&
      [row[@"iDroidStandbyPhoto48"] isEqual:@YES];
}
static bool oneios_photo48_native_format(id row) {
  return [row isKindOfClass:[NSDictionary class]] && [row[@"FormatName"] isEqual:@"8064x6048"] &&
      [row[@"iDroidNativePhoto48StillSize"] isEqual:@{@"Width":@8064,@"Height":@6048}];
}
static bool oneios_photo48_standby_format(id row) {
  return [row isKindOfClass:[NSDictionary class]] && [row[@"FormatName"] isEqual:@"8064x6048"] &&
      [row[@"iDroidStandbyPhoto48"] isEqual:@YES];
}
static bool oneios_photo48_format(id row) {
  return oneios_photo48_native_format(row) || oneios_photo48_standby_format(row);
}
static bool oneios_photo24_native_format(id row) {
  return [row isKindOfClass:[NSDictionary class]] && [row[@"FormatName"] isEqual:@"4000x3000"] &&
      oneios_photo_default_hires(row[@"iDroidDefaultPhotoStillSize"]);
}

// A placeholder is still a movie format for Fig's cadence/output configuration.
static bool oneios_uhd_format_name(id name) {
  return [name isEqual:@"2160p24"] || [name isEqual:@"2160p30"] || [name isEqual:@"2160p60"];
}
// Exact separate list; malformed/duplicate/legacy marker does not enable PRIVATE.
static uint16_t oneios_private_movie_mask(id list) {
  if (![list isKindOfClass:[NSArray class]] || [list count]<1 || [list count]>6) return 0;
  uint16_t mask=0;
  for(id name in list) {
    uint16_t bit=[name isEqual:@"1080p30"]?oneios_video_tuple(1920,1080,30):
      [name isEqual:@"1080p60"]?oneios_video_tuple(1920,1080,60):
      [name isEqual:@"2160p30"]?oneios_video_tuple(3840,2160,30):
      [name isEqual:@"2160p60"]?oneios_video_tuple(3840,2160,60):
      [name isEqual:@"1080p24"]?oneios_video_tuple(1920,1080,24):
      [name isEqual:@"2160p24"]?oneios_video_tuple(3840,2160,24):0;
    if(!bit || (mask&bit))return 0;
    mask|=bit;
  }
  return mask;
}
static uint16_t oneios_valid_standby_row(id name,id row,uint16_t privateModes) {
  if(!oneios_stream_geometry_ok(row))return 0;
  int w=[row[@"SensorWidth"] intValue],h=[row[@"SensorHeight"] intValue];
  id value=row[@"MaxFrameRate"];
  if(![value isKindOfClass:[NSNumber class]])return 0;
  double rate=[value doubleValue];
  if((rate!=24 && rate!=30 && rate!=60) || ![name isEqual:[NSString stringWithFormat:@"%dp%d",h,(int)rate]])return 0;
  uint16_t bit=oneios_video_tuple(w,h,(int)rate);
  if(!oneios_valid_movie_tuple(bit))return 0;
  return ((bit&privateModes) || (oneios_uhd_format_name(name) && w==3840 && h==2160))?bit:0;
}

// Dedicated Video is an exact wire tuple; do not resurrect obsolete PAL
// aliases, unsupported rates, or malformed rows as Photo fallback entries.
static bool oneios_named_movie_name(id name) {
  return [name isKindOfClass:[NSString class]] &&
      ([name hasPrefix:@"720p"] || [name hasPrefix:@"1080p"] || [name hasPrefix:@"2160p"]);
}

static bool oneios_valid_dedicated_video_row(id name, id row) {
  if (!oneios_named_movie_name(name) || !oneios_stream_geometry_ok(row)) return false;
  id value = row[@"MaxFrameRate"];
  if (![value isKindOfClass:[NSNumber class]]) return false;
  double rate = [value doubleValue];
  if (rate != 24 && rate != 30 && rate != 60 && rate != 120) return false;
  int w = [row[@"SensorWidth"] intValue], h = [row[@"SensorHeight"] intValue];
  return oneios_valid_movie_tuple(oneios_video_tuple(w, h, (int)rate)) &&
      [name isEqual:[NSString stringWithFormat:@"%dp%d", h, (int)rate]];
}

// A graph-only physical backing row may be present in the AV format
// dictionary, but must not be selectable through a physical device preset.
// Require canonical name, exact sensor tuple and no alias to the same stream.
static bool oneios_private_backing_row_ok(id name,id stream,id formats,id presets) {
  if (![formats isKindOfClass:[NSDictionary class]] ||
      ![presets isKindOfClass:[NSDictionary class]] ||
      ![name isKindOfClass:[NSString class]]) return false;
  id row=formats[name];
  if (![row isKindOfClass:[NSDictionary class]] || ![row[@"CaptureStreamFormat"] isEqual:name]) return false;
  int width=[stream[@"SensorWidth"] intValue],height=[stream[@"SensorHeight"] intValue],fps=[stream[@"MaxFrameRate"] intValue];
  NSArray *keys=@[@"Width",@"Height",@"MinFrameRate",@"MaxFrameRate",@"MaxFrameRateOverride"];
  int expected[]={width,height,fps,fps,fps};
  for(unsigned i=0;i<5;++i) {
    id value=row[keys[i]];
    if (![value isKindOfClass:[NSNumber class]] || [value doubleValue]!=expected[i]) return false;
  }
  for(id key in formats) {
    id candidate=formats[key];
    if (![key isEqual:name] && [candidate isKindOfClass:[NSDictionary class]] &&
        [candidate[@"CaptureStreamFormat"] isEqual:name]) return false;
  }
  for(id preset in [presets allValues])
    if ([preset isKindOfClass:[NSDictionary class]] && [preset[@"DeviceFormat"] isEqual:name]) return false;
  return true;
}

// Only the explicit logical PRIVATE UHD60 named mode gets the stock-like
// FHD secondary preview ceiling. This never changes the primary sensor/wire
// geometry or an unqualified legacy/physical format.
static BOOL oneios_private_fhd_secondary(bool separateVideo, bool videoMode,
                                          uint16_t privateModes, id name,
                                          int width, int height, id maxRate) {
  return separateVideo && videoMode && (privateModes & oneios_video_tuple(3840,2160,60)) &&
      [name isEqual:@"2160p60"] && width==3840 && height==2160 &&
      [maxRate isKindOfClass:[NSNumber class]] && [maxRate doubleValue]==60.0;
}

static NSArray *oneios_supported_formats(NSDictionary *formats, NSDictionary *deviceFormats, NSDictionary *presets,
                                         int stillWidth, int stillHeight, bool separateVideo, NSSet **outVideoNames,
                                         int *outFallbackWidth, int *outFallbackHeight, int *outFallbackFps,
                                         id standbyDeclarations, uint16_t *outStandbyModes, uint16_t privateModes) {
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
  bool photo24Backing = separateVideo && oneios_photo24_backing(@"4000x3000", formats[@"4000x3000"], deviceFormats);
  if (photo24Backing) [photoNames addObject:@"4000x3000"];
  bool photo48Backing=separateVideo && oneios_photo48_backing(formats[@"8064x6048"],deviceFormats);
  bool photo48Standby=photo24Backing && oneios_photo48_standby_backing(formats[@"8064x6048"],deviceFormats);
  if (photo48Backing || photo48Standby) [photoNames addObject:@"8064x6048"];
  NSMutableSet *videoNames = [NSMutableSet set];
  if (photoStreamName && [deviceFormats isKindOfClass:[NSDictionary class]]) {
    for (id value in deviceFormats.allValues) {
      if (![value isKindOfClass:[NSDictionary class]]) continue;
      id name = value[@"CaptureStreamFormat"];
      if ([name isKindOfClass:[NSString class]] && [formats[name] isKindOfClass:[NSDictionary class]] &&
          ![photoNames containsObject:name]) {
        if (separateVideo && !oneios_valid_dedicated_video_row(name, formats[name])) continue;
        [videoNames addObject:name];
      }
    }
  }
  // Do not confuse an unsupported secondary's graph geometry with a photo
  // sensor. The actual physical route table remains the authority for Start.
  if (separateVideo && photoStreamName && [standbyDeclarations isKindOfClass:[NSArray class]] &&
      [standbyDeclarations count] <= (privateModes?6:3) && outStandbyModes) {
    NSMutableSet *standbyNames = [NSMutableSet set];
    uint16_t standbyModes = 0;
    for (id name in standbyDeclarations) {
      uint16_t tuple = [name isKindOfClass:[NSString class]] ? oneios_valid_standby_row(name,formats[name],privateModes) : 0;
      // CMCapture resolves triple modes against each constituent's AV
      // device format as well as its Fig stream. Only explicit PRIVATE graph
      // rows may overlap the AV declaration and standby marker. They still
      // lack independent physical evidence in iDroidVideoModesByRole.
      bool declaredPrivate = (tuple & privateModes) != 0 &&
          oneios_private_backing_row_ok(name,formats[name],deviceFormats,presets);
      if (!tuple || (standbyModes & tuple) || [photoNames containsObject:name] ||
          ([videoNames containsObject:name] && !declaredPrivate)) {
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
    // Named video rows cannot be used as Photo sensor fallback, including
    // leftover/malformed PAL or unsupported graph-only rows.
    if (separateVideo && oneios_named_movie_name(name) && ![videoNames containsObject:name]) continue;
    NSDictionary *entry = value;
    // Reject the obsolete duplicate, even if a stale installed profile retains it.
    if (separateVideo && [name isEqual:@"Photo24"]) continue;
    bool photo48=[name isEqual:@"8064x6048"] && (photo48Backing || photo48Standby);
    if (!photo48 && !oneios_stream_geometry_ok(entry)) continue;
    int width = [entry[@"SensorWidth"] intValue], height = [entry[@"SensorHeight"] intValue];
    NSMutableDictionary *format = [NSMutableDictionary dictionaryWithCapacity:8];
    format[@"FormatName"] = name;
    format[@"SensorWidth"] = @(width);
    format[@"SensorHeight"] = @(height);
    // Fig matches the named sensor mode above. The continuous sample
    // description must instead match PrimaryScaler, including in Photo.
    BOOL videoMode = [videoNames containsObject:name];
    BOOL photo24 = photo24Backing && [name isEqual:@"4000x3000"];
    if (photo24) format[@"iDroidDefaultPhotoStillSize"] = entry[@"iDroidDefaultPhotoStillSize"];
    if (photo48) {
      if (photo48Backing) format[@"iDroidNativePhoto48StillSize"]=entry[@"iDroidNativePhoto48StillSize"];
      else format[@"iDroidStandbyPhoto48"]=@YES;
    }
    // Photo24 and Photo48 use the qualified 4:3 continuous wire geometry, not FHD video.
    int previewWidth = videoMode ? width : (photo24 || photo48) ? 1440 : fallbackWidth;
    int previewHeight = videoMode ? height : (photo24 || photo48) ? 1080 : fallbackHeight;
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
#ifdef ONEIOS_CAMERA_BGRA
      @"SupportedPixelFormats" : @[ @0x34323076, @0x34323066, @(kCVPixelFormatType_32BGRA) ]
#else
      @"SupportedPixelFormats" : @[ @0x34323076, @0x34323066 ]
#endif
    };
    NSDictionary *secondaryOutput = oneios_private_fhd_secondary(separateVideo,videoMode,privateModes,
                                                                    name,width,height,maxRate)
        ? @{ @"NativeWidth":@1920, @"NativeHeight":@1080,
             @"SupportedPixelFormats":videoOutput[@"SupportedPixelFormats"] }
        : videoOutput;
    NSDictionary *rawOutput = @{
      @"NativeWidth" : @(photo48 ? stillWidth : width), @"NativeHeight" : @(photo48 ? stillHeight : height),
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
    // The BGRA converter is preview-only; never negotiate a BGRA StillImage pool.
    NSDictionary *processedStill = separateVideo && videoMode
        ? @{ @"NativeWidth" : @(previewWidth), @"NativeHeight" : @(previewHeight),
             @"SupportedPixelFormats" : stillOutput[@"SupportedPixelFormats"] }
        : stillOutput;
    NSDictionary *nativeStill = photo48 && photo48Backing
        ? @{@"NativeWidth":@8064, @"NativeHeight":@6048, @"SupportedPixelFormats":stillOutput[@"SupportedPixelFormats"]}
        : (photo24 || photo48) // standby has no 48MP capture output
        ? @{@"NativeWidth":@5712, @"NativeHeight":@4284, @"SupportedPixelFormats":stillOutput[@"SupportedPixelFormats"]}
        : processedStill;
    format[@"SupportedOutputs"] = @{
      @"PrimaryScaler" : videoOutput,
      @"IntermediateTap" : videoOutput,
      @"SecondaryScaler" : secondaryOutput,
      @"Depth" : videoOutput,
      @"StillImage" : nativeStill,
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
    if (!(standbyModes & tuple) && ![value[@"FormatName"] isEqual:@"Photo24"] && !oneios_photo48_format(value)) return (int)index;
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
      if (oneios_photo48_format(formats[index])) continue; // never default to 48
      if ([name isEqual:photoName]) return (int)index;
      if (firstStill < 0 && ![name isEqual:@"Photo24"]) firstStill = (int)index;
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

// A genuine rear-group master is the only Fig namespace allowed to try an
// unbound stream. The parent must advertise the exact Video tuple; this is
// permission to *ask*, not proof of the requested optic or HAL capability.
// Explicit group-only profile mode. Never let a partial group or standalone
// Wide use an experimental graph row as physical transport evidence.
static bool oneios_private_group_mode(const struct StreamState *st, uint8_t members, uint16_t mode) {
  return oneios_valid_movie_tuple(mode) && (st->privateLogicalModes&mode) && members == OneIOSLogicalRearRoles &&
         st->physicalRole == ONEIOS_ROLE_WIDE;
}
// CMCapture may set a constituent's FormatIndex before publishing the
// group mask. The Wide graph-only placeholder may be prepared while idle,
// but neither this test nor its row authorizes a socket Start without the group.
static bool oneios_prepare_private_master_shape(const struct StreamState *st, unsigned role,uint16_t mode) {
  return oneios_valid_movie_tuple(mode) && (st->privateLogicalModes&mode) && st->separateVideoTransport && !st->front &&
      st->physicalRole == role && (st->standbyVideoModes & mode) &&
      !oneios_stream_busy_for_standby(st);
}
static bool oneios_complete_group_master(const struct StreamState *st, uint8_t members, unsigned role) {
  return __atomic_load_n(&g_oneios_logical_mux_ready, __ATOMIC_ACQUIRE) &&
      st->separateVideoTransport && !st->front && !st->standbyPort &&
      st->physicalRole == ONEIOS_ROLE_WIDE && st->groupWideBase > 0 &&
      members == OneIOSLogicalRearRoles && (members & oneios_role_bit(role)) &&
      (st->zoomInventory.present & members) == members && st->zoomInventory.hasModeTable;
}
static bool oneios_group_photo_candidate(const struct StreamState *st) {
  return (st->zoomInventory.calibrated & OneIOSLogicalRearRoles) == OneIOSLogicalRearRoles &&
      oneios_complete_group_master(st, st->zoomGroupMask, st->role);
}
static bool oneios_group_movie_candidate(const struct StreamState *st, uint8_t members,
                                         unsigned role, uint16_t mode) {
  return oneios_complete_group_master(st, members, role) && oneios_valid_movie_tuple(mode) && ((st->zoomInventory.modes[ONEIOS_ROLE_WIDE] & mode) ||
      oneios_private_group_mode(st,members,mode));
}

// On a logical socket role is the fixed transport owner (Wide), not a
// fallback candidate or an observation. Preserve the user's actual field of
// view across a *format restart*. Do not carry it through a true Stop, into
// a new namespace, or from Video into Photo.
static uint8_t oneios_group_intended_role(const struct StreamState *st, uint16_t mode) {
  if (!st->logicalRoles || !mode) return st->role;
  if (!oneios_logical_zoom_allowed(&st->zoomInventory, st->zoomGroupMask, st->logicalRoles, st->requestedDisplay))
    return 0;
  return oneios_choose_zoom_role(&st->zoomInventory, st->zoomGroupMask, 0, st->requestedDisplay);
}

static bool oneios_preserve_movie_zoom_for_restart(struct StreamState *st) {
  if (!st->formatRestartPending || !st->zoomVideoMode) return false;
  uint8_t role = oneios_group_intended_role(st, st->zoomVideoMode);
  float display = st->requestedDisplay;
  if (!oneios_group_movie_candidate(st, st->zoomGroupMask, role, st->zoomVideoMode) || !(display > 0)) return false;
  float optical = oneios_optical_for_display(&st->zoomInventory, st->zoomGroupMask, display);
  float base = oneios_optical_base(&st->zoomInventory, role);
  if (!(base > 0 && optical > 0) || !isfinite(optical)) return false;
  st->role = role;
  st->requestedOptical = optical;
  st->zoomFactor = fminf(20.f, fmaxf(1.f, optical / base)); // accurate physical decline path
  return true;
}

// A refusal before first frame may leave this socket closed, never silently
// start Wide or downgrade the mode. A *live* physical stream is not retired
// on a speculative group capability; a positive ACK is scoped to its tuple.
static bool oneios_can_try_group_for_missing_physical(const struct StreamState *st, uint8_t members,
                                                      unsigned role, uint16_t mode) {
  if (!oneios_group_movie_candidate(st, members, role, mode)) return false;
  // Unlike a speculative mode-table union, an explicit experimental
  // profile can configure a new graph even from active normal Video. The
  // normal FormatIndex transaction retires the old transport, and the
  // replacement socket must receive a PRIVATE-specific ACK before pixels.
  if (oneios_private_group_mode(st,members,mode)) return true;
  if (st->logicalRoles)
    return st->logicalRoles == members && st->control &&
        oneios_video_tuple(st->wireWidth, st->wireHeight, st->wireFPS) == mode;
  // No current logical UHD60/high-speed evidence. An independently real
  // physical tuple can still be opened (and may offer logical negotiation).
  uint16_t unproven = oneios_video_tuple(1280,720,120) | oneios_video_tuple(1920,1080,120) |
      oneios_video_tuple(3840,2160,120) | oneios_video_tuple(3840,2160,60);
  return !st->control && !st->pumping && !(mode & unproven);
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

// outputsChanged is a wakeup flag consumed by the pump. A queued callback
// must also compare the revision; another frame can clear the wakeup flag.
static bool oneios_can_emit_revision(uint64_t currentSession, uint64_t session, int control,
                                    uint64_t currentRevision, uint64_t snapshotRevision) {
  return oneios_can_emit(currentSession, session, control, currentRevision != snapshotRevision);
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
  if (state->formatIndex>=0 && (NSUInteger)state->formatIndex<state->supportedFormats.count) {
    id prior=state->supportedFormats[(NSUInteger)state->formatIndex];
    if (oneios_photo24_native_format(prior)!=oneios_photo24_native_format(format) ||
        oneios_photo48_format(prior)!=oneios_photo48_format(format)) return NO; // immutable still arena.
  }
  NSDictionary *primary = format[@"SupportedOutputs"][@"PrimaryScaler"];
  bool named = [state->videoFormatNames containsObject:format[@"FormatName"]];
  int fps = named ? [format[@"VideoMaxFrameRate"] intValue] : state->fallbackVideoFPS;
  bool profiled = state->zoomInventory.hasModeTable &&
      (state->separateVideoTransport || state->videoFormatNames.count != 0);
  bool nextMovieOnly = oneios_profiled_wire_rate(profiled, state->separateVideoTransport, named,
      [primary[@"NativeWidth"] intValue], [primary[@"NativeHeight"] intValue], fps) > 0;
  // A true Photo contract cannot reuse a live fixed Movie socket, even if
  // both graph rows have identical 1920x1080 geometry and nominal 30 fps.
  if (state->wireMovieOnly != nextMovieOnly) return NO;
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

static BOOL oneios_continuous_preview_port(NSString *key) {
  return [key isEqualToString:@"PrimaryScaler"] || [key isEqualToString:@"SecondaryScaler"] ||
         [key isEqualToString:@"IntermediateTap"];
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

// Preserve only a matching explicit binding on repeated Photo selection. A
// high-resolution pool never changes preview/RAW dimensions or movie snapshots.
static BOOL oneios_photo_binding_size(id config, uint8_t mask, bool allow12, int *width, int *height) {
  id w=config[@"Width"], h=config[@"Height"], pool=config[@"BufferPool"];
  if (pool) {
    if (CFGetTypeID((CFTypeRef)pool)!=CVPixelBufferPoolGetTypeID()) return NO;
    NSDictionary *attrs=(NSDictionary *)CVPixelBufferPoolGetPixelBufferAttributes((CVPixelBufferPoolRef)pool);
    id pw=attrs[(id)kCVPixelBufferWidthKey], ph=attrs[(id)kCVPixelBufferHeightKey];
    if ((w && ![w isEqual:pw]) || (h && ![h isEqual:ph])) return NO;
    w=pw; h=ph;
  }
  if (![w isKindOfClass:[NSNumber class]] || ![h isKindOfClass:[NSNumber class]]) return NO;
  double x=[w doubleValue], y=[h doubleValue];
  if (!oneios_photo_native_geometry(mask,x,y) && !(allow12 && x==4000 && y==3000)) return NO;
  *width=(int)x; *height=(int)y;
  return YES;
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
  id pool=config[@"BufferPool"];
  if (pool) {
    // The target is either the bounded ordinary row or the exact qualified
    // Photo24 row. A matching Fig pool may precede its FormatIndex write.
    NSDictionary *attrs=CFGetTypeID((CFTypeRef)pool)==CVPixelBufferPoolGetTypeID()
        ? (NSDictionary *)CVPixelBufferPoolGetPixelBufferAttributes((CVPixelBufferPoolRef)pool) : nil;
    if (![attrs[(id)kCVPixelBufferWidthKey] isEqual:@(w)] || ![attrs[(id)kCVPixelBufferHeightKey] isEqual:@(h)])
      [config removeObjectForKey:@"BufferPool"];
  }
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

// Called with the selected StreamState locked. Keep declaration and
// unbound default in agreement. Existing Fig-owned output bindings remain
// authoritative, even when Fig elects to use a different pool geometry.
static NSDictionary *oneios_private_secondary_defaults_locked(const struct StreamState *state) {
  if (state->formatIndex<0 || (NSUInteger)state->formatIndex>=state->supportedFormats.count)
    return nil;
  NSDictionary *format=state->supportedFormats[(NSUInteger)state->formatIndex];
  if (!oneios_private_fhd_secondary(state->separateVideoTransport,
          [state->videoFormatNames containsObject:format[@"FormatName"]],state->privateLogicalModes,
          format[@"FormatName"],[format[@"SensorWidth"] intValue],
          [format[@"SensorHeight"] intValue],format[@"VideoMaxFrameRate"])) return nil;
  NSDictionary *secondary=format[@"SupportedOutputs"][@"SecondaryScaler"];
  if ([secondary[@"NativeWidth"] intValue]!=1920 || [secondary[@"NativeHeight"] intValue]!=1080)
    return nil;
  return @{@"Width":@1920,@"Height":@1080,@"PixelFormat":@0x34323066};
}

static BOOL oneios_select_format_locked(struct StreamState *state, int index, int *retired) {
  if (retired) *retired = -1;
  if (index < 0 || (NSUInteger)index >= state->supportedFormats.count) return NO;
  if (state->pumping && index == state->formatIndex) return YES;
  NSDictionary *format = state->supportedFormats[(NSUInteger)index];
  NSNumber *width = format[@"SensorWidth"], *height = format[@"SensorHeight"];
  if (![width isKindOfClass:[NSNumber class]] || ![height isKindOfClass:[NSNumber class]]) return NO;
  BOOL samePhotoRow = state->formatIndex == index;
  BOOL wasMovie = oneios_movie_snapshot_locked(state);
  BOOL wasPrivateSecondary=oneios_private_secondary_defaults_locked(state)!=nil;
  bool photo24Row = oneios_photo24_native_format(format);
  bool photo48Row = oneios_photo48_native_format(format);
  bool photo48Standby = oneios_photo48_standby_format(format);
  bool hiresRow=photo24Row || photo48Row || photo48Standby;
  id prior=state->formatIndex >= 0 && (NSUInteger)state->formatIndex < state->supportedFormats.count
      ? state->supportedFormats[(NSUInteger)state->formatIndex] : nil;
  bool wasHires=oneios_photo24_native_format(prior) || oneios_photo48_format(prior);
  // A selected capture remains owned by its immutable arena until it is
  // delivered. Never let a mode switch cancel and replay a pending shutter.
  if (index!=state->formatIndex && (hiresRow || wasHires) && (state->shuttersPending || state->highresDelivering)) return NO;
  if (photo24Row && !(state->photoDefaultHires && (state->photoHiresMask&1))) return NO;
  if (photo48Row && (!(state->photoHiresMask&2) || state->front || state->physicalRole!=ONEIOS_ROLE_WIDE)) return NO;
  // Fig may resolve the dormant constituent FormatIndex before group
  // activation. It carries no socket or native 48MP AV choice.
  if (photo48Standby && (state->front || state->physicalRole==ONEIOS_ROLE_WIDE || oneios_stream_busy_for_standby(state))) return NO;
  int stillW=photo48Row?8064:(photo24Row || photo48Standby)?5712:state->width;
  int stillH=photo48Row?6048:(photo24Row || photo48Standby)?4284:state->height;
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
  if (state->formatIndex != index) {
    ++state->outputRevision;
    state->outputsChanged = true;
  }
  state->formatIndex = index;
  BOOL videoMode = [state->videoFormatNames containsObject:format[@"FormatName"]];
  BOOL preserveLegacyConfiguration = !videoMode && state->videoFormatNames.count == 0 &&
      state->fallbackVideoFPS > 0;
  state->videoWidth = videoMode ? [width intValue] : hiresRow ? 1440 : state->fallbackVideoWidth;
  state->videoHeight = videoMode ? [height intValue] : hiresRow ? 1080 : state->fallbackVideoHeight;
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
  if (state->control) return YES;
  NSDictionary *secondaryBase=oneios_private_secondary_defaults_locked(state);
  if (sameMovieGeometry) {
    // A cadence-only switch preserves every real binding. Only replace the
    // prior unbound default when crossing the qualified UHD60 shape.
    BOOL isPrivateSecondary=secondaryBase!=nil;
    if (wasPrivateSecondary!=isPrivateSecondary) {
      id rawPrior=state->properties[@"VideoOutputConfigurations"];
      NSDictionary *prior=[rawPrior isKindOfClass:[NSDictionary class]]?rawPrior:nil;
      id saved=prior[@"SecondaryScaler"];
      if (![saved isKindOfClass:[NSDictionary class]] || !saved[@"BufferPool"]) {
        id binding=[saved isKindOfClass:[NSDictionary class]]?saved:nil;
        int x=oneios_output_dim(binding[@"Width"]),y=oneios_output_dim(binding[@"Height"]);
        int oldW=wasPrivateSecondary?1920:state->videoWidth;
        int oldH=wasPrivateSecondary?1080:state->videoHeight;
        if (![saved isKindOfClass:[NSDictionary class]] || (!x && !y) || (x==oldW && y==oldH)) {
          NSMutableDictionary *next=[saved isKindOfClass:[NSDictionary class]]
              ? [[saved mutableCopy] autorelease] : [NSMutableDictionary dictionary];
          next[@"Width"]=secondaryBase?secondaryBase[@"Width"]:@(state->videoWidth);
          next[@"Height"]=secondaryBase?secondaryBase[@"Height"]:@(state->videoHeight);
          if (!next[@"PixelFormat"]) next[@"PixelFormat"]=@0x34323066;
          NSMutableDictionary *outputs=prior?[[prior mutableCopy] autorelease]:[NSMutableDictionary dictionary];
          outputs[@"SecondaryScaler"]=next;
          if (![prior isEqual:outputs]) {
            ++state->outputRevision;
            state->outputsChanged=true;
            state->properties[@"VideoOutputConfigurations"]=outputs;
          }
        }
      }
    }
    return YES;
  }
  NSMutableDictionary *outputs = [state->properties[@"VideoOutputConfigurations"] isKindOfClass:[NSDictionary class]]
      ? [[state->properties[@"VideoOutputConfigurations"] mutableCopy] autorelease] : [NSMutableDictionary dictionary];
  for (NSString *key in @[@"PrimaryScaler", @"SecondaryScaler", @"IntermediateTap", @"Depth",
                          @"StillImageRaw", @"Raw", @"StillImageQuadra", @"StillImageIntermediateTap",
                          @"HueMap", @"FrontEndPyramidScale0", @"FrontEndPyramidScale1", @"SecureSurfaces"]) {
    NSMutableDictionary *config = [outputs[key] isKindOfClass:[NSDictionary class]]
        ? [[outputs[key] mutableCopy] autorelease] : [NSMutableDictionary dictionary];
    if (secondaryBase && [key isEqualToString:@"SecondaryScaler"]) {
      // Seed only an unbound default. Never resize/relabel a Fig-owned pool
      // or drop its binding; the pump uses the actual allocated dimensions.
      int x=oneios_output_dim(config[@"Width"]),y=oneios_output_dim(config[@"Height"]);
      int oldW=wasPrivateSecondary?1920:oldPreviewW,oldH=wasPrivateSecondary?1080:oldPreviewH;
      if (!config[@"BufferPool"] && ((!x && !y) || (x==oldW && y==oldH))) {
        config[@"Width"]=secondaryBase[@"Width"];
        config[@"Height"]=secondaryBase[@"Height"];
      } else {
        outputs[key]=oneios_movie_snapshot_readback(config,secondaryBase);
        continue;
      }
    } else if ((hiresRow || wasHires) && oneios_continuous_preview_port(key)) {
      NSDictionary *base = @{@"Width":@(state->videoWidth), @"Height":@(state->videoHeight),
                              @"PixelFormat":@0x34323066};
      // Preserve actual same-row bindings, including pool-only writes.
      // A different row may retire a stale incompatible pool, never relabel it.
      if (samePhotoRow) {
        outputs[key] = oneios_movie_snapshot_readback(config,base);
        continue;
      }
      oneios_return_photo_geometry(config,state->videoWidth,state->videoHeight);
    } else if (videoMode && state->separateVideoTransport && oneios_processed_still_port(key)) {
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
  if (!samePhotoRow && (photo48Row || oneios_photo48_native_format(prior))) {
    int x=0,y=0;
    // An incompatible old crop rectangle must not clamp the new native pool.
    // Preserve an exact pool already installed by Fig before FormatIndex.
    if (!oneios_photo_binding_size(still,photo48Row?2:1,false,&x,&y) || x!=stillW || y!=stillH) {
      [still removeObjectForKey:@"BufferPool"];
      [still removeObjectForKey:@"CropRect"];
    }
  }
  if (videoMode && state->separateVideoTransport)
    oneios_movie_snapshot_geometry(still, state->videoWidth, state->videoHeight, oldStillW, oldStillH);
  else if (wasMovie)
    oneios_return_photo_geometry(still, stillW, stillH);
  else if (state->photoHiresMask) {
    int pw=0,ph=0;
    uint8_t rowMask=state->photoHiresMask & (photo48Row ? 2u : 1u);
    if (samePhotoRow && oneios_photo_binding_size(still,rowMask,!photo48Row,&pw,&ph)) {
      // A pool-only binding is as authoritative as explicit dimensions.
      // A real 12MP binding is evidence, not permission for logical fallback.
      // Start must authenticate the failed24 ticket on a fresh native binding.
      still[@"Width"]=@(pw); still[@"Height"]=@(ph);
    } else if (!(samePhotoRow && hiresRow && (still[@"Width"] || still[@"Height"] || still[@"BufferPool"]))) {
      // A changed row starts at its native default. Leave inconsistent explicit
      // Photo24 bindings untouched on repeat, so Start refuses rather than
      // relabeling an unsupported pool as the required high-resolution output.
      oneios_return_photo_geometry(still,stillW,stillH);
    }
  } else {
    still[@"Width"] = @(state->width);
    still[@"Height"] = @(state->height);
  }
  if (![still[@"PixelFormat"] isKindOfClass:[NSNumber class]]) still[@"PixelFormat"] = @0x34323066;
  outputs[@"StillImage"] = still;
  // A repeated FormatIndex outside the pump may still replace a pool.
  if (![state->properties[@"VideoOutputConfigurations"] isEqual:outputs]) {
    ++state->outputRevision;
    state->outputsChanged = true;
  }
  state->properties[@"VideoOutputConfigurations"] = outputs;
  return YES;
}

