// SPDX-License-Identifier: GPL-3.0-or-later
// Standalone host test: clang formats_test.m -framework Foundation -framework CoreMedia -framework CoreVideo
#import <Foundation/Foundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#include <assert.h>
#define ONEIOS_ROLE_WIDE 1u
#define ONEIOS_ROLE_FRONT 2u
#define ONEIOS_ROLE_ULTRAWIDE 3u
#define ONEIOS_ROLE_TELE3 4u
#define ONEIOS_ROLE_TELE5 5u
#include "movie_rates.inc"
#include "../camera-zoom/route_inventory.inc"
#include "../camera-zoom/route_metadata.inc"

struct StreamState {
  NSArray *supportedFormats;
  NSSet *videoFormatNames;
  NSMutableDictionary *properties;
  int width, height, fallbackVideoWidth, fallbackVideoHeight, fallbackVideoFPS;
  int formatIndex, videoWidth, videoHeight, videoFPS;
  int wireWidth, wireHeight, wireFPS;
  int control;
  BOOL pumping;
  bool separateVideoTransport, hasStillOutput, formatRestartPending, opening, fhd25Alias;
  uint64_t session;
  uint8_t role, physicalRole;
  uint16_t zoomVideoMode, standbyVideoModes;
  struct OneIOSZoomInventory zoomInventory;
  struct OneIOSRateBounds movieRateBounds;
};
#include "formats.inc"
#include "movie_rate_set.inc"

static NSDictionary *mode(int width, int height, int fps) {
  return @{@"SensorWidth": @(width), @"SensorHeight": @(height), @"MaxFrameRate": @(fps)};
}

static void test_all_named_modes_and_lower_rate(void) {
  NSDictionary *formats = @{
    @"4000x3000": mode(4000, 3000, 30),
    @"720p24": mode(1280, 720, 24), @"720p30": mode(1280, 720, 30), @"720p60": mode(1280, 720, 60), @"720p120": mode(1280, 720, 120),
    @"1080p24": mode(1920, 1080, 24), @"1080p30": mode(1920, 1080, 30), @"1080p60": mode(1920, 1080, 60), @"1080p120": mode(1920, 1080, 120),
    @"2160p24": mode(3840, 2160, 24), @"2160p30": mode(3840, 2160, 30), @"2160p60": mode(3840, 2160, 60), @"2160p120": mode(3840, 2160, 120)
  };
  NSMutableDictionary *deviceFormats = [NSMutableDictionary dictionaryWithObject:
      @{@"CaptureStreamFormat": @"4000x3000"} forKey:@"Photo"];
  for (NSString *name in @[@"720p24", @"720p30", @"720p60", @"720p120", @"1080p24", @"1080p30", @"1080p60", @"1080p120",
                            @"2160p24", @"2160p30", @"2160p60", @"2160p120"])
    deviceFormats[name] = @{@"CaptureStreamFormat": name};
  NSDictionary *presets = @{@"AVCaptureSessionPresetPhoto": @{@"DeviceFormat": @"Photo"}};
  NSSet *videoNames = nil;
  int fallbackWidth, fallbackHeight, fallbackFps;
  NSArray *supported = oneios_supported_formats(formats, deviceFormats, presets, 4000, 3000, false, &videoNames,
                                                  &fallbackWidth, &fallbackHeight, &fallbackFps, nil, NULL, false);
  assert(supported.count == 13);
  assert(videoNames.count == 12);

  assert([supported[(NSUInteger)oneios_default_format_index(supported, videoNames, 0)][@"FormatName"] isEqual:@"1080p30"]);
  int photoDefault = oneios_initial_mode_index(supported, videoNames, @"4000x3000", true, 0);
  assert([supported[(NSUInteger)photoDefault][@"FormatName"] isEqual:@"4000x3000"]);
  int videoDefault = oneios_initial_mode_index(supported, videoNames, @"4000x3000", false, 0);
  assert([supported[(NSUInteger)videoDefault][@"FormatName"] isEqual:@"1080p30"]);
  // Every advertised 720p/1080p/4K rate maps to its actual dimensions and rate.
  for (NSString *name in @[@"720p24", @"720p30", @"720p60", @"720p120", @"1080p24", @"1080p30", @"1080p60", @"1080p120",
                            @"2160p24", @"2160p30", @"2160p60", @"2160p120"]) {
    NSUInteger modeIndex = [supported indexOfObjectPassingTest:^BOOL(NSDictionary *format, NSUInteger idx, BOOL *stop) {
      (void)idx; (void)stop;
      return [format[@"FormatName"] isEqualToString:name];
    }];
    assert(modeIndex != NSNotFound);
    NSDictionary *format = supported[modeIndex];
    int expectedWidth = [name hasPrefix:@"720p"] ? 1280 : ([name hasPrefix:@"1080p"] ? 1920 : 3840);
    int expectedHeight = [name hasPrefix:@"720p"] ? 720 : ([name hasPrefix:@"1080p"] ? 1080 : 2160);
    int expectedFps = [[[name componentsSeparatedByString:@"p"] lastObject] intValue];
    assert([format[@"SensorWidth"] intValue] == expectedWidth);
    assert([format[@"SensorHeight"] intValue] == expectedHeight);
    CMVideoFormatDescriptionRef description = (CMVideoFormatDescriptionRef)format[@"FormatDescription"];
    assert(description != NULL);
    assert(CMVideoFormatDescriptionGetDimensions(description).width == expectedWidth);
    assert(CMVideoFormatDescriptionGetDimensions(description).height == expectedHeight);
    assert([format[@"VideoMinFrameRate"] doubleValue] == expectedFps);
    assert([format[@"VideoMaxFrameRate"] intValue] == expectedFps);
    assert([format[@"VideoMaxIntegrationTime"] intValue] == 1000000 / expectedFps);
  }

  struct StreamState state = {.supportedFormats = supported, .videoFormatNames = videoNames,
                              .fallbackVideoWidth = fallbackWidth, .fallbackVideoHeight = fallbackHeight,
                              .fallbackVideoFPS = fallbackFps, .properties = [NSMutableDictionary dictionary],
                              .width = 4000, .height = 3000};
  NSUInteger index = NSNotFound;
  for (NSUInteger i = 0; i < supported.count; i++)
    if ([supported[i][@"FormatName"] isEqual:@"720p24"]) index = i;
  assert(index != NSNotFound && oneios_select_format_locked(&state, (int)index, NULL));
  assert(state.formatIndex == (int)index && state.videoWidth == 1280 && state.videoHeight == 720 && state.videoFPS == 24);
  assert([state.properties[@"MinimumFrameRate"] intValue] == 24);
  assert([state.properties[@"MaximumFrameRate"] intValue] == 24);
  NSDictionary *outputs = state.properties[@"VideoOutputConfigurations"];
  assert([outputs[@"PrimaryScaler"][@"Width"] intValue] == 1280);
  assert([outputs[@"PrimaryScaler"][@"Height"] intValue] == 720);
  assert([outputs[@"StillImage"][@"Width"] intValue] == 4000);
  assert([outputs[@"StillImage"][@"Height"] intValue] == 3000);
  NSUInteger photoIndex = NSNotFound;
  for (NSUInteger i = 0; i < supported.count; i++)
    if ([supported[i][@"FormatName"] isEqual:@"4000x3000"]) photoIndex = i;
  assert(photoIndex != NSNotFound);
  NSDictionary *photoFormat = supported[photoIndex];
  CMVideoFormatDescriptionRef photoDescription = (CMVideoFormatDescriptionRef)photoFormat[@"FormatDescription"];
  assert(photoDescription != NULL);
  assert(CMVideoFormatDescriptionGetDimensions(photoDescription).width == fallbackWidth);
  assert(CMVideoFormatDescriptionGetDimensions(photoDescription).height == fallbackHeight);
  assert([photoFormat[@"VideoMinFrameRate"] doubleValue] == 2.0);
  assert([photoFormat[@"VideoMaxFrameRate"] intValue] == 30);
  assert([photoFormat[@"VideoMaxIntegrationTime"] intValue] == 1000000 / 15);
  assert(oneios_select_format_locked(&state, (int)photoIndex, NULL));
  NSDictionary *photoOutputs = state.properties[@"VideoOutputConfigurations"];
  assert(state.videoWidth == fallbackWidth && state.videoHeight == fallbackHeight);
  assert([photoOutputs[@"PrimaryScaler"][@"Width"] intValue] == fallbackWidth);
  assert([photoOutputs[@"PrimaryScaler"][@"Height"] intValue] == fallbackHeight);
  assert([photoOutputs[@"StillImage"][@"Width"] intValue] == 4000);
  assert([photoOutputs[@"StillImage"][@"Height"] intValue] == 3000);
  assert(state.properties[@"MinimumFrameRate"] == nil && state.properties[@"MaximumFrameRate"] == nil);
  state.control = 3;
  state.pumping = YES;
  state.session = 8;
  int retired;
  assert(oneios_select_format_locked(&state, (int)photoIndex, &retired));
  assert(retired == -1 && state.control == 3);
  assert(!oneios_select_format_locked(&state, -1, &retired));
  assert(state.formatIndex == (int)photoIndex && state.control == 3);
  assert(oneios_select_format_locked(&state, (int)index, &retired));
  assert(retired == 2 && state.control == 0 && state.formatRestartPending);
  assert(!oneios_can_emit(8, 8, state.control, false));
  assert(!oneios_restart_due_locked(&state, 8));
  NSDictionary *videoOutputs = state.properties[@"VideoOutputConfigurations"];
  assert([videoOutputs[@"PrimaryScaler"][@"Width"] intValue] == 1280);
  assert([videoOutputs[@"PrimaryScaler"][@"Height"] intValue] == 720);
  assert([videoOutputs[@"StillImage"][@"Width"] intValue] == 4000);
  // More writes while the pump drains replace the requested mode without
  // starting another connection or letting the previous session deliver.
  assert(oneios_select_format_locked(&state, (int)photoIndex, &retired));
  assert(retired == -1 && state.formatIndex == (int)photoIndex);
  assert(state.videoWidth == fallbackWidth && state.videoHeight == fallbackHeight);
  state.pumping = NO;
  assert(oneios_restart_due_locked(&state, 8));
  state.session++;
  assert(!oneios_restart_due_locked(&state, 8));
  [videoNames release];
}

static void test_movie_rate_writes_preserve_viewfinder_and_active_role(void) {
  NSDictionary *formats = @{@"Photo": mode(4000,3000,30), @"1080p24": mode(1920,1080,24),
    @"1080p30": mode(1920,1080,30), @"1080p60": mode(1920,1080,60),
    @"1080p120": mode(1920,1080,120), @"720p120": mode(1280,720,120)};
  NSMutableDictionary *deviceFormats = [NSMutableDictionary dictionary];
  for (NSString *name in formats) deviceFormats[name] = @{@"CaptureStreamFormat":name};
  struct StreamState s = {.role=1, .width=4000, .height=3000, .separateVideoTransport=true,
                          .properties=[NSMutableDictionary dictionary]};
  s.supportedFormats = oneios_supported_formats(formats, deviceFormats,
      @{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"Photo"}}, 4000,3000, true,
      &s.videoFormatNames, &s.fallbackVideoWidth, &s.fallbackVideoHeight, &s.fallbackVideoFPS, nil, NULL, false);
  int idx = oneios_default_format_index(s.supportedFormats,s.videoFormatNames, 0);
  assert(oneios_select_format_locked(&s,idx,NULL));
  s.zoomVideoMode = oneios_named_tuple(s.supportedFormats,s.videoFormatNames,s.formatIndex,s.fhd25Alias);
  s.zoomInventory.hasModeTable = true;
  s.zoomInventory.modes[1] = oneios_video_tuple(1920,1080,24) | oneios_video_tuple(1920,1080,30) |
      oneios_video_tuple(1920,1080,60) | oneios_video_tuple(1280,720,120);
  s.zoomInventory.modes[3] = oneios_video_tuple(1920,1080,120); // other lens is not a fallback
  s.control=12; s.pumping=true; s.wireWidth=1920; s.wireHeight=1080; s.wireFPS=30;
  NSDictionary *preview = @{@"PrimaryScaler":@{@"Width":@1280, @"Height":@720},
                             @"SecondaryScaler":@{@"Width":@640, @"Height":@360}};
  s.properties[@"VideoOutputConfigurations"] = preview;
  s.movieRateBounds = (struct OneIOSRateBounds){.min=30, .max=30, .role=s.role};
  int retired=-1;
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@60, OneIOSMinimum, &retired)==0);
  assert(retired==-1 && s.control==12 && s.videoFPS==30 && s.formatIndex==idx);
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@60, OneIOSMaximum, &retired)==0);
  assert(retired==11 && s.control==0 && s.formatRestartPending && s.videoFPS==60);
  assert(s.zoomVideoMode==oneios_video_tuple(1920,1080,60));
  assert(s.properties[@"VideoOutputConfigurations"]==preview);
  assert([s.properties[@"MinimumFrameRate"] intValue]==60 && [s.properties[@"MaximumFrameRate"] intValue]==60);
  // Simulated new live stream. 120 is advertised on a different optic and at
  // a different size, neither of which may replace this exact 1080p reader.
  s.control=17; s.wireFPS=60; s.formatRestartPending=false;
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@120, OneIOSMaximum, &retired)==0);
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@120, OneIOSMinimum, &retired)==-12784);
  assert(s.control==17 && retired==-1 && s.videoFPS==60 && !s.formatRestartPending);
  assert([s.properties[@"MaximumFrameRate"] intValue]==60 && s.properties[@"VideoOutputConfigurations"]==preview);
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@"60", OneIOSMaximum, &retired)==-12780);
  [s.videoFormatNames release];
}

static NSDictionary *fhd_device(int fps) {
  return @{@"Width":@1920,@"Height":@1080,@"CaptureStreamFormat":[NSString stringWithFormat:@"1080p%d",fps],
    @"MinFrameRate":@(fps),@"MaxFrameRate":@(fps),@"MaxFrameRateOverride":@(fps)};
}

static void test_fhd_pal_alias_is_nominal_only(void) {
  NSDictionary *formats = @{@"Photo":mode(4000,3000,30),@"1080p24":mode(1920,1080,24),
    @"1080p25":mode(1920,1080,25),@"1080p30":mode(1920,1080,30)};
  NSDictionary *devices = @{@"Photo":@{@"CaptureStreamFormat":@"Photo"},@"1080p24":fhd_device(24),
    @"1080p25":fhd_device(25),@"1080p30":fhd_device(30)};
  NSDictionary *presets = @{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"Photo"}};
  assert(oneios_valid_fhd25_alias(@YES,formats,devices,true));
  assert(!oneios_valid_fhd25_alias(@NO,formats,devices,true));
  assert(!oneios_valid_fhd25_alias(@1,formats,devices,true));
  assert(!oneios_valid_fhd25_alias(@YES,formats,devices,false));
  NSMutableDictionary *bad = [[formats mutableCopy] autorelease];
  bad[@"1080p25"] = mode(3840,2160,25);
  assert(!oneios_valid_fhd25_alias(@YES,bad,devices,true));
  [bad removeObjectForKey:@"1080p24"];
  assert(!oneios_valid_fhd25_alias(@YES,bad,devices,true));

  NSSet *legacyNames = nil;
  NSArray *legacy = oneios_supported_formats(formats, devices, presets, 4000,3000,true,&legacyNames,
      NULL,NULL,NULL,nil,NULL,false);
  assert(legacy.count==3 && ![legacyNames containsObject:@"1080p25"]);
  [legacyNames release];
  // Genuine legacy nominal25 does not become a new dedicated physical tuple,
  // and does not lose its ordinary shared stream/preview configuration.
  legacy = oneios_supported_formats(formats,devices,presets,4000,3000,false,&legacyNames,
      NULL,NULL,NULL,nil,NULL,false);
  assert(legacy.count==4 && [legacyNames containsObject:@"1080p25"]);
  [legacyNames release];
  struct StreamState s = {.role=1,.physicalRole=1,.width=4000,.height=3000,.separateVideoTransport=true,
      .properties=[NSMutableDictionary dictionary],.fhd25Alias=true};
  s.zoomInventory.hasModeTable = true;
  s.zoomInventory.modes[1] = oneios_video_tuple(1920,1080,24) | oneios_video_tuple(1920,1080,30);
  s.zoomInventory.modes[3] = oneios_video_tuple(1920,1080,30);
  s.supportedFormats = oneios_supported_formats(formats,devices,presets,4000,3000,true,&s.videoFormatNames,
      &s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS,nil,NULL,s.fhd25Alias);
  int native=-1, alias=-1;
  for (NSUInteger i=0; i<s.supportedFormats.count; ++i) {
    id name = s.supportedFormats[i][@"FormatName"];
    if ([name isEqual:@"1080p24"]) native=(int)i;
    if ([name isEqual:@"1080p25"]) alias=(int)i;
  }
  assert(native>=0 && alias>=0);
  assert([s.supportedFormats[(NSUInteger)alias][@"VideoMinFrameRate"] intValue]==25);
  assert([s.supportedFormats[(NSUInteger)alias][@"VideoMaxFrameRate"] intValue]==25);
  uint16_t actual = oneios_video_tuple(1920,1080,24);
  assert(oneios_named_tuple(s.supportedFormats,s.videoFormatNames,alias,true)==actual);
  assert(!oneios_valid_movie_tuple(oneios_named_tuple(s.supportedFormats,s.videoFormatNames,alias,false)));
  assert(oneios_named_tuple(s.supportedFormats,s.videoFormatNames,native,true)==actual);
  assert(oneios_can_open_movie_tuple(&s.zoomInventory,1,actual,0));
  assert(!oneios_can_open_movie_tuple(&s.zoomInventory,3,actual,0));
  assert(oneios_select_format_locked(&s,native,NULL));
  s.zoomVideoMode=actual;
  s.control=9; s.pumping=true; s.wireWidth=1920; s.wireHeight=1080; s.wireFPS=24;
  s.movieRateBounds=(struct OneIOSRateBounds){.min=24,.max=24,.role=1};
  assert(oneios_can_keep_transport_locked(&s,alias));
  int retired=-1;
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@25,OneIOSMinimum,&retired)==0);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@25,OneIOSMaximum,&retired)==0);
  assert(s.formatIndex==alias && s.videoFPS==25 && s.zoomVideoMode==actual && s.wireFPS==24);
  assert(s.control==9 && retired==-1 && !s.formatRestartPending);
  assert([s.properties[@"MinimumFrameRate"] intValue]==25 && [s.properties[@"MaximumFrameRate"] intValue]==25);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@24,OneIOSMaximum,&retired)==0);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@24,OneIOSMinimum,&retired)==0);
  assert(s.formatIndex==native && s.videoFPS==24 && s.control==9 && retired==-1 && !s.formatRestartPending);
  [s.videoFormatNames release];
}

static void test_fold5_graph(int width, int height) {
  NSDictionary *formats = @{@"Photo": mode(width, height, 30), @"1080p30": mode(1920, 1080, 30)};
  NSDictionary *devices = @{
    @"Photo": @{@"CaptureStreamFormat": @"Photo"},
    @"1080p30": @{@"CaptureStreamFormat": @"1080p30"},
    @"VGA": @{@"CaptureStreamFormat": @"Photo", @"Width": @640, @"Height": @480}
  };
  NSDictionary *presets = @{
    @"AVCaptureSessionPresetPhoto": @{@"DeviceFormat": @"Photo"},
    @"AVCaptureSessionPresetHigh": @{@"DeviceFormat": @"1080p30"},
    @"AVCaptureSessionPreset640x480": @{@"DeviceFormat": @"VGA", @"MaxFrameRate": @30}
  };
  struct StreamState state = {.width = width, .height = height, .properties = [NSMutableDictionary dictionary]};
  state.supportedFormats = oneios_supported_formats(formats, devices, presets, width, height, false, &state.videoFormatNames,
      &state.fallbackVideoWidth, &state.fallbackVideoHeight, &state.fallbackVideoFPS, nil, NULL, false);
  assert(state.supportedFormats.count == 2);
  int video = oneios_default_format_index(state.supportedFormats, state.videoFormatNames, 0);
  assert(video == 0);
  int photo = 1;
  assert(oneios_select_format_locked(&state, photo, NULL));
  state.wireWidth = state.videoWidth;
  state.wireHeight = state.videoHeight;
  state.control = 4;
  state.pumping = YES;
  for (NSNumber *index in @[@(video), @(photo)]) {
    assert(oneios_can_keep_transport_locked(&state, index.intValue));
    assert(oneios_select_format_locked(&state, index.intValue, NULL));
    NSDictionary *entry = state.supportedFormats[index.unsignedIntegerValue];
    CMVideoDimensions dims = CMVideoFormatDescriptionGetDimensions((CMVideoFormatDescriptionRef)entry[@"FormatDescription"]);
    assert(dims.width == 1920 && dims.height == 1080);
    assert(state.videoWidth == 1920 && state.videoHeight == 1080);
    NSDictionary *outputs = state.properties[@"VideoOutputConfigurations"];
    assert([outputs[@"StillImage"][@"Width"] intValue] == width);
    assert([outputs[@"StillImage"][@"Height"] intValue] == height);
    assert([entry[@"SupportedOutputs"][@"StillImage"][@"NativeWidth"] intValue] == width);
  }
  NSDictionary *graph = @{@"PrimaryScaler": @1, @"IntermediateTap": @2};
  graph = oneios_update_outputs(graph, @{@"SecondaryScaler": @3});
  assert(graph.count == 3 && [graph[@"PrimaryScaler"] intValue] == 1);
  graph = oneios_update_outputs(graph, @{@"IntermediateTap": [NSNull null]});
  assert(graph.count == 2 && !graph[@"IntermediateTap"]);
  assert(oneios_update_outputs(graph, @{}).count == 0);
  // On the S26 Ultra, Photo uses a 4:3 HAL stream even when the same
  // 1920x1080 wire size is used for fixed-rate video.
  // A shared transport can have a named format even while capturing a photo.
  state.zoomInventory.hasModeTable = true;
  state.zoomVideoMode = oneios_video_tuple(1920,1080,30);
  assert(!oneios_profiled_movie_locked(&state));
  state.separateVideoTransport = true;
  int retired;
  assert(oneios_select_format_locked(&state, video, &retired));
  assert(retired == 3 && state.formatRestartPending && state.videoFPS == 30);
  assert(!oneios_can_emit(2, 1, state.control, false));
  state.pumping = NO;
  assert(oneios_can_keep_transport_locked(&state, video));
  [state.videoFormatNames release];
}

static void test_legacy_photo_key_uses_video_preset_fallback(void) {
  NSDictionary *formats = @{@"4000x3000": mode(4000, 3000, 30)};
  NSDictionary *deviceFormats = @{
    @"Photo": @{@"CaptureStreamFormat": @"4000x3000", @"Width": @4000, @"Height": @3000},
    @"1080p30": @{@"CaptureStreamFormat": @"4000x3000", @"Width": @1920, @"Height": @1080,
                   @"MaxFrameRateOverride": @30},
    @"720p30": @{@"CaptureStreamFormat": @"4000x3000", @"Width": @1280, @"Height": @720,
                  @"MaxFrameRateOverride": @30}
  };
  NSDictionary *presets = @{
    @"AVCaptureSessionPresetPhoto": @{@"DeviceFormat": @"Photo"},
    @"AVCaptureSessionPreset1920x1080": @{@"DeviceFormat": @"1080p30", @"MinFrameRate": @30, @"MaxFrameRate": @30},
    @"AVCaptureSessionPreset1280x720": @{@"DeviceFormat": @"720p30", @"MinFrameRate": @24, @"MaxFrameRate": @24}
  };
  NSSet *videoNames = nil;
  int fallbackWidth, fallbackHeight, fallbackFps;
  NSArray *supported = oneios_supported_formats(formats, deviceFormats, presets, 4000, 3000, false, &videoNames,
                                                  &fallbackWidth, &fallbackHeight, &fallbackFps, nil, NULL, false);
  assert(supported.count == 1 && videoNames.count == 0);
  assert(fallbackWidth == 1920 && fallbackHeight == 1080 && fallbackFps == 30);
  NSDictionary *output = supported[0][@"SupportedOutputs"][@"PrimaryScaler"];
  assert([output[@"NativeWidth"] intValue] == 1920 && [output[@"NativeHeight"] intValue] == 1080);

  struct StreamState state = {.supportedFormats = supported, .videoFormatNames = videoNames,
                              .fallbackVideoWidth = fallbackWidth, .fallbackVideoHeight = fallbackHeight,
                              .fallbackVideoFPS = fallbackFps, .properties = [NSMutableDictionary dictionary],
                              .width = 4000, .height = 3000};
  assert(oneios_select_format_locked(&state, 0, NULL));
  assert(state.videoWidth == 1920 && state.videoHeight == 1080 && state.videoFPS == 30);
  assert(state.width == 4000 && state.height == 3000);
  assert(state.properties[@"MinimumFrameRate"] == nil);
  assert([state.properties[@"MaximumFrameRate"] intValue] == 30);
  state.properties[@"VideoOutputConfigurations"] = @{
    @"PrimaryScaler": @{@"Width": @1280, @"Height": @720, @"PixelFormat": @0x34323066},
    @"StillImage": @{@"Width": @4000, @"Height": @3000, @"PixelFormat": @0x34323066}
  };
  state.properties[@"MinimumFrameRate"] = @24;
  state.properties[@"MaximumFrameRate"] = @24;
  assert(oneios_select_format_locked(&state, 0, NULL));
  NSDictionary *selectedOutputs = state.properties[@"VideoOutputConfigurations"];
  assert([selectedOutputs[@"PrimaryScaler"][@"Width"] intValue] == 1280);
  assert([selectedOutputs[@"PrimaryScaler"][@"Height"] intValue] == 720);
  assert([state.properties[@"MinimumFrameRate"] intValue] == 24);
  assert([state.properties[@"MaximumFrameRate"] intValue] == 24);
}

static id make_test_pool(int width, int height) {
  CVPixelBufferPoolRef pool = NULL;
  NSDictionary *attrs = @{(id)kCVPixelBufferWidthKey:@(width), (id)kCVPixelBufferHeightKey:@(height),
                          (id)kCVPixelBufferPixelFormatTypeKey:@(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)};
  assert(CVPixelBufferPoolCreate(NULL, NULL, (CFDictionaryRef)attrs, &pool) == kCVReturnSuccess && pool);
  return [(id)pool autorelease];
}

static void test_movie_snapshot_geometry(void) {
  NSDictionary *formats = @{@"Photo":mode(4000,3000,30), @"720p30":mode(1280,720,30),
                             @"1080p30":mode(1920,1080,30), @"1080p60":mode(1920,1080,60)};
  NSMutableDictionary *devices = [NSMutableDictionary dictionary];
  for (NSString *key in formats) devices[key] = @{@"CaptureStreamFormat":key};
  struct StreamState s = {.width=4000,.height=3000,.separateVideoTransport=true,
                           .formatIndex=-1,.properties=[NSMutableDictionary dictionary]};
  s.supportedFormats = oneios_supported_formats(formats, devices,
      @{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"Photo"}}, s.width,s.height,true,
      &s.videoFormatNames,&s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS, nil, NULL, false);
  NSArray *names = [s.supportedFormats valueForKey:@"FormatName"];
  int photo=(int)[names indexOfObject:@"Photo"], hd=(int)[names indexOfObject:@"720p30"];
  int full=(int)[names indexOfObject:@"1080p30"], fast=(int)[names indexOfObject:@"1080p60"];
  for (NSNumber *n in @[@(photo), @(hd), @(full)]) {
    int i=n.intValue;
    assert(oneios_select_format_locked(&s,i,NULL));
    BOOL dedicated = oneios_movie_snapshot_locked(&s);
    assert(dedicated == (i != photo));
    NSDictionary *ports=s.supportedFormats[(NSUInteger)i][@"SupportedOutputs"];
    NSDictionary *cfg=s.properties[@"VideoOutputConfigurations"];
    for (NSString *k in @[@"StillImage", @"StillImageIntermediateTap"]) {
      assert([ports[k][@"NativeWidth"] intValue] == (dedicated ? s.videoWidth : s.width));
      assert([ports[k][@"NativeHeight"] intValue] == (dedicated ? s.videoHeight : s.height));
      if (dedicated || [k isEqual:@"StillImage"]) {
        assert([cfg[k][@"Width"] intValue] == [ports[k][@"NativeWidth"] intValue]);
        assert([cfg[k][@"Height"] intValue] == [ports[k][@"NativeHeight"] intValue]);
      }
    }
    assert(ports[@"StillImageRaw"] && ports[@"Depth"]); // passive capabilities were not removed
  }
  id pool = make_test_pool(640, 360);
  NSDictionary *base = @{@"Width":@1920, @"Height":@1080, @"PixelFormat":@0x34323066};
  NSDictionary *poolOnly = @{@"BufferPool":pool, @"RetainedBufferCount":@3};
  NSDictionary *resolved = oneios_movie_snapshot_readback(poolOnly,base);
  assert([resolved[@"Width"] intValue]==640 && [resolved[@"Height"] intValue]==360 && resolved[@"BufferPool"]==pool);
  assert([resolved[@"RetainedBufferCount"] intValue]==3 && !poolOnly[@"Width"]);
  // Late explicit writes are authoritative even if not native geometry:
  // readback cannot quietly change or discard a pool still used by the pump.
  NSDictionary *explicit = @{@"Width":@1280, @"Height":@720, @"BufferPool":pool};
  NSDictionary *explicitRead = oneios_movie_snapshot_readback(explicit,base);
  assert([explicitRead[@"Width"] intValue]==1280 && [explicitRead[@"Height"] intValue]==720 && explicitRead[@"BufferPool"]==pool);
  id latePool = make_test_pool(3840,2160);
  NSDictionary *late = oneios_movie_snapshot_readback(@{@"BufferPool":latePool},base);
  assert([late[@"Width"] intValue]==3840 && [late[@"Height"] intValue]==2160 && late[@"BufferPool"]==latePool);
  assert([oneios_movie_snapshot_readback(nil,base) isEqual:base]);
  NSDictionary *small=@{@"Width":@640, @"Height":@360, @"BufferPool":pool};
  s.properties[@"VideoOutputConfigurations"]=@{@"StillImage":small,@"StillImageIntermediateTap":small};
  for (NSNumber *n in @[@(fast),@(hd)]) {
    assert(oneios_select_format_locked(&s,n.intValue,NULL));
    for (NSString *k in @[@"StillImage",@"StillImageIntermediateTap"]) {
      NSDictionary *port=s.properties[@"VideoOutputConfigurations"][k];
      assert([port[@"Width"] intValue]==640 && [port[@"Height"] intValue]==360 && port[@"BufferPool"]==pool);
    }
  }
  assert(oneios_select_format_locked(&s,full,NULL));
  NSDictionary *tooLarge=@{@"BufferPool":make_test_pool(1920,1080)};
  s.properties[@"VideoOutputConfigurations"]=@{@"StillImage":tooLarge,@"StillImageIntermediateTap":tooLarge};
  assert(oneios_select_format_locked(&s,hd,NULL));
  for (NSString *k in @[@"StillImage",@"StillImageIntermediateTap"]) {
    NSDictionary *port=s.properties[@"VideoOutputConfigurations"][k];
    assert([port[@"Width"] intValue]==1280 && [port[@"Height"] intValue]==720 && port[@"BufferPool"]==nil);
  }
  // Restoring Photo cannot relabel a bound 640x360 movie pool as 4000x3000.
  s.properties[@"VideoOutputConfigurations"]=@{@"StillImage":poolOnly,@"StillImageIntermediateTap":poolOnly};
  assert(oneios_select_format_locked(&s,photo,NULL));
  NSDictionary *photoCfg = s.properties[@"VideoOutputConfigurations"];
  assert([photoCfg[@"StillImage"][@"Width"] intValue]==4000 && [photoCfg[@"StillImage"][@"Height"] intValue]==3000);
  assert(!photoCfg[@"StillImage"][@"BufferPool"] && !photoCfg[@"StillImageIntermediateTap"][@"BufferPool"]);
  [s.videoFormatNames release];
}

static void test_first_output_write_after_stop(void) {
  // The first property write after Stop gets a nil previous map. A tombstone
  // means remove this port, even when nothing was previously bound.
  NSDictionary *enabled = @{@"PrimaryScaler": @YES, @"StillImage": NSNull.null};
  NSDictionary *graph = oneios_update_outputs(nil, enabled);
  assert(graph.count == 1 && [graph[@"PrimaryScaler"] boolValue] && !graph[@"StillImage"]);
  assert(enabled[@"StillImage"] == NSNull.null);  // never mutate the caller's map
  assert(oneios_update_outputs(nil, @{@"StillImage": NSNull.null}).count == 0);
  assert(oneios_update_outputs(graph, @{}).count == 0);  // an empty update still clears all

  // Do not conflate an explicitly disabled port with a tombstone, drop
  // malformed flags, or clear nested per-port dictionaries (handlers/pools).
  id invalid = @[];
  NSDictionary *flags = oneios_update_outputs(graph, @{@"StillImage": @NO, @"SecondaryScaler": invalid,
                                                         @42: NSNull.null});
  assert(flags[@"StillImage"] && ![flags[@"StillImage"] boolValue]);
  assert(flags[@"SecondaryScaler"] == invalid && ![invalid respondsToSelector:@selector(boolValue)]);
  assert(flags[@42] == NSNull.null);  // validator can still reject a non-string key
  NSDictionary *binding = @{@"BufferPool": NSNull.null};
  NSDictionary *config = oneios_update_outputs(nil, @{@"PrimaryScaler": binding, @"StillImage": NSNull.null});
  assert(config[@"PrimaryScaler"] == binding && !config[@"StillImage"]);
}

static void test_multiple_photo_presets_do_not_become_video(void) {
  NSDictionary *formats = @{@"primary-still": mode(3264,2448,30), @"small-still": mode(2592,1936,30),
                            @"2160p120": mode(3840,2160,120)};
  NSDictionary *device = @{@"photo": @{@"CaptureStreamFormat": @"primary-still"},
                           @"photo-small": @{@"CaptureStreamFormat": @"small-still"},
                           @"movie": @{@"CaptureStreamFormat": @"2160p120"}};
  NSDictionary *presets = @{@"AVCaptureSessionPresetPhoto": @{@"DeviceFormat": @"photo"},
                            @"AVCaptureSessionPresetPhoto2592x1936": @{@"DeviceFormat": @"photo-small"}};
  NSSet *video = nil;
  NSArray *supported = oneios_supported_formats(formats, device, presets, 3264,2448, true, &video, NULL,NULL,NULL, nil, NULL, false);
  assert(video.count == 1 && [video containsObject:@"2160p120"]);
  int primary = oneios_initial_mode_index(supported, video, @"primary-still", true, 0);
  assert([supported[(NSUInteger)primary][@"FormatName"] isEqual:@"primary-still"]);
  [video release];
}

static void test_standby_uhd_graph_config_is_not_physical_capability(void) {
  NSDictionary *formats = @{ @"Photo":mode(4000,3000,30), @"1080p30":mode(1920,1080,30),
      @"2160p24":mode(3840,2160,24), @"2160p30":mode(3840,2160,30), @"2160p60":mode(3840,2160,60) };
  NSDictionary *devices = @{ @"Photo":@{@"CaptureStreamFormat":@"Photo"},
      @"1080p30":@{@"CaptureStreamFormat":@"1080p30"} };
  NSDictionary *presets = @{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"Photo"}};
  NSArray *declarations = @[@"2160p24", @"2160p30", @"2160p60"];
  struct StreamState s = {.width=4000,.height=3000,.role=ONEIOS_ROLE_TELE3,.physicalRole=ONEIOS_ROLE_TELE3,
      .separateVideoTransport=true,.formatIndex=-1,.properties=[NSMutableDictionary dictionary]};
  s.zoomInventory.hasModeTable = true;
  s.zoomInventory.present = oneios_role_bit(ONEIOS_ROLE_WIDE) | oneios_role_bit(ONEIOS_ROLE_TELE3);
  const uint16_t fhd = oneios_video_tuple(1920,1080,30);
  const uint16_t uhd = oneios_video_tuple(3840,2160,30);
  s.zoomInventory.modes[ONEIOS_ROLE_TELE3] = fhd;
  s.zoomInventory.modes[ONEIOS_ROLE_WIDE] = fhd | ONEIOS_STANDBY_UHD_MASK;
  s.supportedFormats = oneios_supported_formats(formats, devices, presets, s.width,s.height,true,
      &s.videoFormatNames,&s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS,
      declarations,&s.standbyVideoModes,false);
  assert(s.supportedFormats.count == 5 && s.videoFormatNames.count == 4);
  assert(s.standbyVideoModes == ONEIOS_STANDBY_UHD_MASK);
  NSArray *names = [s.supportedFormats valueForKey:@"FormatName"];
  int photo = (int)[names indexOfObject:@"Photo"], full = (int)[names indexOfObject:@"1080p30"];
  int ultra = (int)[names indexOfObject:@"2160p30"];
  assert(oneios_initial_mode_index(s.supportedFormats,s.videoFormatNames,@"Photo",true,s.standbyVideoModes)==photo);
  assert(oneios_default_format_index(s.supportedFormats,s.videoFormatNames,s.standbyVideoModes)==full);
  assert(oneios_default_format_index(@[s.supportedFormats[ultra]],s.videoFormatNames,s.standbyVideoModes)==-1);
  assert(oneios_can_configure_movie_tuple(&s.zoomInventory,s.role,s.physicalRole,uhd,s.standbyVideoModes,true,false));
  assert(!oneios_can_open_movie_tuple(&s.zoomInventory,s.role,uhd,s.standbyVideoModes));
  assert(oneios_can_open_movie_tuple(&s.zoomInventory,ONEIOS_ROLE_WIDE,uhd,s.standbyVideoModes));
  assert(!oneios_can_configure_movie_tuple(&s.zoomInventory,s.role,s.physicalRole,uhd,s.standbyVideoModes,true,true));
  assert(oneios_select_format_locked(&s,ultra,NULL));
  s.zoomVideoMode = uhd;
  assert([s.properties[@"MinimumFrameRate"] intValue]==30 && [s.properties[@"MaximumFrameRate"] intValue]==30);
  assert(s.videoWidth==3840 && s.videoHeight==2160 && s.videoFPS==30);
  s.movieRateBounds=(struct OneIOSRateBounds){.min=30,.max=30,.role=s.role};
  int retired=-1;
  assert(!oneios_set_movie_rate_locked(&s,(CFTypeRef)@24,OneIOSMaximum,&retired));
  assert(!oneios_set_movie_rate_locked(&s,(CFTypeRef)@24,OneIOSMinimum,&retired));
  assert(s.videoFPS==24 && retired==-1);
  assert(!oneios_set_movie_rate_locked(&s,(CFTypeRef)@60,OneIOSMinimum,&retired));
  assert(!oneios_set_movie_rate_locked(&s,(CFTypeRef)@60,OneIOSMaximum,&retired));
  assert(s.videoFPS==60 && retired==-1 && !oneios_can_open_movie_tuple(&s.zoomInventory,s.role,s.zoomVideoMode,s.standbyVideoModes));
  s.opening=true; assert(oneios_stream_busy_for_standby(&s)); s.opening=false;
  s.formatRestartPending=true; assert(oneios_stream_busy_for_standby(&s)); s.formatRestartPending=false;
  s.pumping=true; assert(oneios_stream_busy_for_standby(&s)); s.pumping=false;
  s.control=7; assert(oneios_stream_busy_for_standby(&s)); s.control=0;
  assert(!oneios_stream_busy_for_standby(&s));
  assert(oneios_select_format_locked(&s,full,NULL));
  assert(oneios_can_open_movie_tuple(&s.zoomInventory,s.role,fhd,s.standbyVideoModes));
  assert(!oneios_can_configure_movie_tuple(&s.zoomInventory,s.role,s.physicalRole,oneios_video_tuple(3840,2160,120),s.standbyVideoModes,true,false));
  assert(!oneios_can_configure_movie_tuple(&s.zoomInventory,s.role,s.physicalRole,uhd,s.standbyVideoModes,false,false));
  s.zoomInventory.hasModeTable=false;
  assert(!oneios_can_open_movie_tuple(&s.zoomInventory,s.role,uhd,s.standbyVideoModes));
  uint16_t invalid=0xffff;
  NSSet *videoNames=nil;
  NSArray *bad=oneios_supported_formats(formats,devices,presets,4000,3000,true,&videoNames,NULL,NULL,NULL,
      @[@"2160p30",@"2160p120"], &invalid, false);
  assert(invalid==0 && bad.count==2 && videoNames.count==1 && [videoNames containsObject:@"1080p30"]);
  [videoNames release];
  [s.videoFormatNames release];
}

int main(void) {
  @autoreleasepool {
    assert(!oneios_stream_geometry_ok(mode(16320,12240,30)));
    assert(!oneios_stream_geometry_ok((@{@"SensorWidth": @1920.5, @"SensorHeight": @1080})));
    assert(oneios_stream_geometry_ok(mode(3840,2160,120)));
    test_all_named_modes_and_lower_rate();
    test_standby_uhd_graph_config_is_not_physical_capability();
    test_movie_rate_writes_preserve_viewfinder_and_active_role();
    test_fhd_pal_alias_is_nominal_only();
    test_multiple_photo_presets_do_not_become_video();
    test_first_output_write_after_stop();
    test_movie_snapshot_geometry();
    test_fold5_graph(3648, 2736);
    test_fold5_graph(4080, 3060);
    test_legacy_photo_key_uses_video_preset_fallback();
  }
  return 0;
}
