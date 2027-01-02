// SPDX-License-Identifier: GPL-3.0-or-later
// Standalone host test: clang formats_test.m -framework Foundation -framework CoreMedia -framework CoreVideo
#import <Foundation/Foundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <os/log.h>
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
  bool wireMovieOnly;
  int control;
  BOOL pumping;
  bool separateVideoTransport, hasStillOutput, formatRestartPending, opening;
  uint64_t session, outputRevision;
  bool outputsChanged;
  unsigned shuttersPending;
  bool highresDelivering;
  uint8_t role, physicalRole, zoomGroupMask, logicalRoles, photoHiresMask, photoDefaultHires;
  float groupWideBase, requestedDisplay, requestedOptical, zoomFactor;
  bool front, standbyPort;
  uint16_t privateLogicalModes;
  uint16_t zoomVideoMode, standbyVideoModes;
  struct OneIOSZoomInventory zoomInventory;
  struct OneIOSRateBounds movieRateBounds;
};
static bool g_oneios_logical_mux_ready;
#include "formats.inc"
#include "movie_rate_set.inc"

// No Fig/CMCapture plugin on the host: model the outputs observed at the two
// startup lock acquisitions. Exercise the production graph-policy helper.
static NSArray *stream_outputs(NSDictionary *props, bool *still, bool starting) {
  *still = [props[@"TestStillBound"] boolValue];
  NSUInteger count = [props[starting ? @"TestStrictCount" : @"TestLooseCount"] unsignedIntegerValue];
  NSMutableArray *bound = [NSMutableArray array];
  for (NSUInteger i = 0; i < count; ++i) [bound addObject:@(i)];
  return bound;
}
#include "movie_outputs.inc"

static void test_current_graph_after_open(void) {
  struct StreamState s = {.separateVideoTransport=true,.properties=[NSMutableDictionary dictionary]};
  s.zoomInventory.hasModeTable = true;
  s.properties[@"TestStrictCount"] = @1;
  s.properties[@"VideoOutputsEnabled"] = @{@"PrimaryScaler": @YES};
  bool still = false, deferred = false;
  assert(oneios_initial_graph_locked(&s,&still,&deferred,false)); // initially Photo
  // Format and enabled outputs changed while device open released the lock.
  s.zoomVideoMode = oneios_video_tuple(1920,1080,30);
  s.properties[@"VideoOutputsEnabled"] = @{@"PrimaryScaler": @YES, @"SecondaryScaler": @YES};
  assert(!oneios_initial_graph_locked(&s,&still,&deferred,true)); // missing recorder
  s.properties[@"TestStrictCount"] = @2;
  assert(oneios_initial_graph_locked(&s,&still,&deferred,true));
  // The opposite transition is valid with a complete Photo graph.
  s.zoomVideoMode = 0;
  s.properties[@"TestStrictCount"] = @1;
  assert(oneios_initial_graph_locked(&s,&still,&deferred,true));
  s.properties[@"TestStrictCount"] = @0;
  assert(!oneios_initial_graph_locked(&s,&still,&deferred,true));
}

static void test_exact_hires_declaration(void) {
  NSDictionary *a = @{@"Width":@5712,@"Height":@4284};
  NSDictionary *b = @{@"Width":@8160,@"Height":@6120};
  assert(oneios_photo_hires_mask(@[a,b]) == 3);
  assert(oneios_photo_default_hires(a));
  assert(!oneios_photo_default_hires(b));
  assert(!oneios_photo_default_hires(@{@"Width":@5712,@"Height":@4284,@"extra":@YES}));
  assert(oneios_photo_hires_mask(@[a]) == 1);
  assert(oneios_photo_hires_mask(@[b]) == 2);
  assert(!oneios_photo_hires_mask(@[a,a]));
  assert(!oneios_photo_hires_mask(@[a,@{@"Width":@8160.5,@"Height":@6120}]));
  assert(!oneios_photo_hires_mask(@[a,@{@"Width":@"8160",@"Height":@6120}]));
  assert(!oneios_photo_hires_mask(@[a,@{@"Width":@8160,@"Height":@6120,@"Other":@YES}]));
  int w=0,h=0;
  assert(oneios_photo_binding_size(a,1,false,&w,&h) && w==5712 && h==4284);
  assert(!oneios_photo_binding_size(b,1,false,&w,&h));
  NSDictionary *n48=@{@"Width":@8064,@"Height":@6048};
  assert(oneios_photo_native_mask(@[a,n48])==3 && !oneios_photo_hires_mask(@[a,n48]));
  NSDictionary *ordinary=@{@"Width":@4000,@"Height":@3000};
  assert(!oneios_photo_native_mask(@[ordinary,n48])); // stale mixed source row
  assert(!oneios_photo_native_mask(@[ordinary,b]));
  assert(!oneios_photo_native_mask(@[a,b]));
  assert(!oneios_photo_binding_size(b,3,false,&w,&h));
  assert(oneios_photo_binding_size(n48,3,false,&w,&h) && w==8064 && h==6048);
  assert(!oneios_photo_binding_size(a,0,false,&w,&h));
  assert(!oneios_photo_hires_geometry(3,4284,5712));
}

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
                                                  &fallbackWidth, &fallbackHeight, &fallbackFps, nil, NULL,0);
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
  uint64_t oldRevision = state.outputRevision;
  assert(oneios_select_format_locked(&state, (int)index, &retired));
  assert(state.outputRevision != oldRevision && state.outputsChanged);
  assert(!oneios_can_emit_revision(8, 8, 3, state.outputRevision, oldRevision));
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
      &s.videoFormatNames, &s.fallbackVideoWidth, &s.fallbackVideoHeight, &s.fallbackVideoFPS, nil, NULL,0);
  int idx = oneios_default_format_index(s.supportedFormats,s.videoFormatNames, 0);
  assert(oneios_select_format_locked(&s,idx,NULL));
  s.zoomVideoMode = oneios_named_tuple(s.supportedFormats,s.videoFormatNames,s.formatIndex);
  s.zoomInventory.hasModeTable = true;
  s.zoomInventory.modes[1] = oneios_video_tuple(1920,1080,24) | oneios_video_tuple(1920,1080,30) |
      oneios_video_tuple(1920,1080,60) | oneios_video_tuple(1280,720,120);
  s.zoomInventory.modes[3] = oneios_video_tuple(1920,1080,120); // other lens is not a fallback
  s.control=12; s.pumping=true; s.wireWidth=1920; s.wireHeight=1080; s.wireFPS=30; s.wireMovieOnly=true;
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
  s.control=17; s.wireFPS=60; s.wireMovieOnly=true; s.formatRestartPending=false;
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@120, OneIOSMaximum, &retired)==0);
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@120, OneIOSMinimum, &retired)==-12784);
  assert(s.control==17 && retired==-1 && s.videoFPS==60 && !s.formatRestartPending);
  assert([s.properties[@"MaximumFrameRate"] intValue]==60 && s.properties[@"VideoOutputConfigurations"]==preview);
  assert(oneios_set_movie_rate_locked(&s, (CFTypeRef)@"60", OneIOSMaximum, &retired)==-12780);
  [s.videoFormatNames release];
}

static void test_only_real_movie_rates_are_routable(void) {
  NSDictionary *formats = @{
    @"Photo":mode(4000,3000,30), @"1080p24":mode(1920,1080,24), @"1080p30":mode(1920,1080,30),
    @"1080p60":mode(1920,1080,60), @"2160p24":mode(3840,2160,24), @"2160p30":mode(3840,2160,30),
    @"2160p60":mode(3840,2160,60), @"1080p25":mode(1920,1080,25), @"2160p100":mode(3840,2160,100),
    @"1080p120":mode(3840,2160,120), // named dimensions disagree
  };
  NSMutableDictionary *devices = [NSMutableDictionary dictionary];
  for (NSString *name in formats) devices[name] = @{@"CaptureStreamFormat": name};
  NSDictionary *presets = @{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"Photo"}};
  NSSet *legacyNames = nil;
  // Legacy shared profiles do not reinterpret a nominal PAL row as physical24.
  oneios_supported_formats(formats,devices,presets,4000,3000,false,&legacyNames,NULL,NULL,NULL,nil,NULL,0);
  assert([legacyNames containsObject:@"1080p25"]);
  [legacyNames release];

  struct StreamState s = {.role=1,.physicalRole=1,.width=4000,.height=3000,.separateVideoTransport=true,
      .properties=[NSMutableDictionary dictionary]};
  s.zoomInventory.hasModeTable = true;
  s.zoomInventory.modes[1] = oneios_video_tuple(1920,1080,24) | oneios_video_tuple(1920,1080,30) |
      oneios_video_tuple(1920,1080,60) | ONEIOS_STANDBY_UHD_MASK;
  s.supportedFormats = oneios_supported_formats(formats,devices,presets,4000,3000,true,&s.videoFormatNames,
      &s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS,nil,NULL,0);
  NSArray *names = [s.supportedFormats valueForKey:@"FormatName"];
  assert(names.count==7 && s.videoFormatNames.count==6);
  assert(![names containsObject:@"1080p25"] && ![names containsObject:@"2160p100"] && ![names containsObject:@"1080p120"]);
  int native=(int)[names indexOfObject:@"1080p24"], uhd=(int)[names indexOfObject:@"2160p24"];
  uint16_t fhd24=oneios_video_tuple(1920,1080,24), uhd24=oneios_video_tuple(3840,2160,24);
  assert(oneios_named_tuple(s.supportedFormats,s.videoFormatNames,native)==fhd24);
  assert(oneios_named_tuple(s.supportedFormats,s.videoFormatNames,uhd)==uhd24 && fhd24!=uhd24);
  assert(oneios_select_format_locked(&s,native,NULL));
  s.zoomVideoMode=fhd24;
  s.control=9; s.pumping=true; s.wireWidth=1920; s.wireHeight=1080; s.wireFPS=24; s.wireMovieOnly=true;
  int retired=-1;
  s.movieRateBounds=(struct OneIOSRateBounds){.min=24,.max=24,.role=1};
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@25,OneIOSMinimum,&retired)==0);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@25,OneIOSMaximum,&retired)==-12784);
  assert(s.formatIndex==native && s.videoFPS==24 && s.zoomVideoMode==fhd24 && s.control==9 && retired==-1);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@100,OneIOSMaximum,&retired)==0);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@100,OneIOSMinimum,&retired)==-12784);
  assert(s.formatIndex==native && s.videoFPS==24 && s.zoomVideoMode==fhd24 && s.control==9 && retired==-1);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@120,OneIOSMaximum,&retired)==0);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@120,OneIOSMinimum,&retired)==-12784);
  assert(s.formatIndex==native && s.videoFPS==24 && s.zoomVideoMode==fhd24 && s.control==9 && retired==-1);
  assert(oneios_set_movie_rate_locked(&s,(CFTypeRef)@30,OneIOSMinimum,&retired)==0);
  assert(s.videoWidth==1920 && s.videoHeight==1080 && s.videoFPS==30 && s.zoomVideoMode==oneios_video_tuple(1920,1080,30));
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
      &state.fallbackVideoWidth, &state.fallbackVideoHeight, &state.fallbackVideoFPS, nil, NULL,0);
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
  // A shared default 1080p30 is still-capable and may freely reuse Photo.
  assert(oneios_can_keep_transport_locked(&state, video));
  assert(oneios_select_format_locked(&state, video, NULL));
  assert(oneios_can_keep_transport_locked(&state, photo));
  // A previously dedicated/fixed reader must never service Photo at the
  // same preview dimensions, even when the nominal FPS is still 30.
  state.wireMovieOnly = true; state.wireFPS = 30;
  assert(!oneios_can_keep_transport_locked(&state, photo));
  state.wireMovieOnly = false; state.wireFPS = 0;
  assert(oneios_select_format_locked(&state, photo, NULL));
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
                                                  &fallbackWidth, &fallbackHeight, &fallbackFps, nil, NULL,0);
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

static void test_exact_hires_binding_does_not_expand_other_outputs(void) {
  NSDictionary *formats = @{@"Photo":mode(4000,3000,30), @"1080p30":mode(1920,1080,30)};
  NSDictionary *devices = @{@"Photo":@{@"CaptureStreamFormat":@"Photo"},
                            @"1080p30":@{@"CaptureStreamFormat":@"1080p30"}};
  NSDictionary *presets = @{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"Photo"}};
  struct StreamState s={.width=4000,.height=3000,.photoHiresMask=3,.separateVideoTransport=true,
                        .formatIndex=-1,.properties=[NSMutableDictionary dictionary]};
  s.supportedFormats=oneios_supported_formats(formats,devices,presets,s.width,s.height,true,&s.videoFormatNames,
      &s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS,nil,NULL,0);
  NSArray *names=[s.supportedFormats valueForKey:@"FormatName"];
  int photo=(int)[names indexOfObject:@"Photo"], movie=(int)[names indexOfObject:@"1080p30"];
  assert(photo>=0&&movie>=0);
  assert(oneios_select_format_locked(&s,photo,NULL));
  id pool=make_test_pool(5712,4284);
  NSDictionary *saved=@{@"Width":@5712,@"Height":@4284,@"BufferPool":pool,@"PixelFormat":@0x34323066};
  NSMutableDictionary *outputs=[[s.properties[@"VideoOutputConfigurations"] mutableCopy] autorelease];
  outputs[@"StillImage"]=saved;
  s.properties[@"VideoOutputConfigurations"]=outputs;
  assert(oneios_select_format_locked(&s,photo,NULL));
  NSDictionary *current=s.properties[@"VideoOutputConfigurations"];
  assert([current[@"StillImage"] isEqual:saved]);
  assert([current[@"PrimaryScaler"][@"Width"] intValue]==s.fallbackVideoWidth);
  assert([current[@"StillImageRaw"][@"Width"] intValue]==s.fallbackVideoWidth);
  assert(oneios_select_format_locked(&s,movie,NULL));
  current=s.properties[@"VideoOutputConfigurations"];
  assert([current[@"StillImage"][@"Width"] intValue]==1920 && !current[@"StillImage"][@"BufferPool"]);
  assert(oneios_select_format_locked(&s,photo,NULL));
  current=s.properties[@"VideoOutputConfigurations"];
  assert([current[@"StillImage"][@"Width"] intValue]==4000 && !current[@"StillImage"][@"BufferPool"]);
  int w=0,h=0;
  assert(!oneios_photo_binding_size(@{@"Width":@8160,@"Height":@6120,@"BufferPool":pool},3,false,&w,&h));
}

static void test_group_photo24_exact_native_row(void) {
  NSDictionary *native=@{@"SensorWidth":@4000,@"SensorHeight":@3000,@"MaxFrameRate":@30,
                         @"iDroidDefaultPhotoStillSize":@{@"Width":@5712,@"Height":@4284}};
  NSDictionary *native48=@{@"SensorWidth":@8064,@"SensorHeight":@6048,@"MaxFrameRate":@30,
                         @"iDroidNativePhoto48StillSize":@{@"Width":@8064,@"Height":@6048}};
  NSDictionary *format=@{@"CaptureStreamFormat":@"4000x3000",@"Width":@4000,@"Height":@3000,
                         @"HighResStillImageDimensions":@[@{@"Width":@5712,@"Height":@4284}]};
  NSDictionary *format48=@{@"CaptureStreamFormat":@"8064x6048",@"Width":@8064,@"Height":@6048,
                           @"HighResStillImageDimensions":@[@{@"Width":@8064,@"Height":@6048}]};
  NSDictionary *formats=@{@"4000x3000":native,@"Photo24":native, // reject obsolete duplicate
                           @"8064x6048":native48,@"1080p30":mode(1920,1080,30)};
  NSDictionary *devices=@{@"4000x3000":format,@"8064x6048":format48,@"1080p30":@{@"CaptureStreamFormat":@"1080p30"}};
  NSDictionary *presets=@{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"4000x3000"}};
  struct StreamState s={.width=4000,.height=3000,.photoHiresMask=3,.photoDefaultHires=1,
                        .separateVideoTransport=true,.formatIndex=-1,.properties=[NSMutableDictionary dictionary]};
  s.supportedFormats=oneios_supported_formats(formats,devices,presets,s.width,s.height,true,&s.videoFormatNames,
      &s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS,nil,NULL,0);
  NSArray *names=[s.supportedFormats valueForKey:@"FormatName"];
  int photo=(int)[names indexOfObject:@"4000x3000"], movie=(int)[names indexOfObject:@"1080p30"];
  int large=(int)[names indexOfObject:@"8064x6048"];
  assert(names.count==3 && photo>=0 && movie>=0 && large>=0 && ![names containsObject:@"Photo24"]);
  assert(![s.videoFormatNames containsObject:@"4000x3000"] && [s.videoFormatNames containsObject:@"1080p30"]);
  assert(oneios_initial_mode_index(s.supportedFormats,s.videoFormatNames,@"4000x3000",true,0)==photo);
  NSDictionary *row=s.supportedFormats[photo];
  assert(oneios_photo48_backing(native48,devices));
  assert(!oneios_photo48_backing(native,devices));
  NSDictionary *row48=s.supportedFormats[large];
  assert(oneios_photo48_native_format(row48));
  assert([row48[@"SensorWidth"] isEqual:@8064] && [row48[@"SensorHeight"] isEqual:@6048]);
  assert([row48[@"SupportedOutputs"][@"StillImage"][@"NativeWidth"] isEqual:@8064]);
  assert([row48[@"SupportedOutputs"][@"StillImage"][@"NativeHeight"] isEqual:@6048]);
  assert([row48[@"SupportedOutputs"][@"PrimaryScaler"][@"NativeWidth"] isEqual:@1440]);
  assert([row48[@"SupportedOutputs"][@"PrimaryScaler"][@"NativeHeight"] isEqual:@1080]);
  assert([row48[@"SupportedOutputs"][@"StillImageRaw"][@"NativeWidth"] isEqual:@4000]);
  assert(oneios_initial_mode_index(s.supportedFormats,s.videoFormatNames,@"8064x6048",true,0)==photo);
  assert(![s.videoFormatNames containsObject:@"8064x6048"]);
  assert(oneios_photo24_native_format(row) && [row[@"SensorWidth"] isEqual:@4000] && [row[@"SensorHeight"] isEqual:@3000]);
  for (NSString *key in @[@"PrimaryScaler",@"SecondaryScaler",@"IntermediateTap"]) {
    NSDictionary *preview=row[@"SupportedOutputs"][key];
    assert([preview[@"NativeWidth"] isEqual:@1440] && [preview[@"NativeHeight"] isEqual:@1080]);
  }
  CMVideoDimensions description=CMVideoFormatDescriptionGetDimensions((CMVideoFormatDescriptionRef)row[@"FormatDescription"]);
  assert(description.width==1440 && description.height==1080);
  assert([s.supportedFormats[movie][@"SupportedOutputs"][@"PrimaryScaler"][@"NativeWidth"] isEqual:@1920]);
  assert([row[@"SupportedOutputs"][@"StillImage"][@"NativeWidth"] isEqual:@5712]);
  assert([row[@"SupportedOutputs"][@"StillImage"][@"NativeHeight"] isEqual:@4284]);
  assert([row[@"SupportedOutputs"][@"StillImageRaw"][@"NativeWidth"] isEqual:@4000]);
  s.photoDefaultHires=0;
  assert(!oneios_select_format_locked(&s,photo,NULL));
  s.photoDefaultHires=1;
  // Cold native FormatIndex chooses the canonical 4000x3000 row and repeats.
  assert(oneios_select_format_locked(&s,photo,NULL));
  assert(oneios_select_format_locked(&s,photo,NULL));
  assert(s.videoWidth==1440 && s.videoHeight==1080 && s.zoomVideoMode==0);
  assert([s.properties[@"VideoOutputConfigurations"][@"StillImage"][@"Width"] isEqual:@5712]);
  assert([s.properties[@"VideoOutputConfigurations"][@"StillImage"][@"Height"] isEqual:@4284]);
  s.role=s.physicalRole=ONEIOS_ROLE_WIDE;
  s.zoomGroupMask=s.zoomInventory.calibrated=s.zoomInventory.present=OneIOSLogicalRearRoles;
  s.zoomInventory.hasModeTable=true;s.groupWideBase=1;
  g_oneios_logical_mux_ready=true;
  assert(oneios_group_photo_candidate(&s));
  s.standbyPort=true;assert(!oneios_group_photo_candidate(&s));s.standbyPort=false;
  g_oneios_logical_mux_ready=false;
  assert(oneios_select_format_locked(&s,movie,NULL));
  id highPool=make_test_pool(5712,4284), previewPool=make_test_pool(1440,1080);
  NSMutableDictionary *early=[[s.properties[@"VideoOutputConfigurations"] mutableCopy] autorelease];
  early[@"StillImage"]=@{@"BufferPool":highPool}; // actual native binding may precede FormatIndex
  early[@"PrimaryScaler"]=@{@"BufferPool":previewPool};
  early[@"SecondaryScaler"]=@{@"BufferPool":make_test_pool(1920,1080)};
  s.properties[@"VideoOutputConfigurations"]=early;
  assert(oneios_select_format_locked(&s,photo,NULL));
  NSDictionary *cfg=s.properties[@"VideoOutputConfigurations"];
  assert([cfg[@"StillImage"][@"Width"] isEqual:@5712] && cfg[@"StillImage"][@"BufferPool"]==highPool);
  assert([cfg[@"PrimaryScaler"][@"Width"] isEqual:@1440] && cfg[@"PrimaryScaler"][@"BufferPool"]==previewPool);
  assert([cfg[@"SecondaryScaler"][@"Width"] isEqual:@1440] && !cfg[@"SecondaryScaler"][@"BufferPool"]);
  early=[[cfg mutableCopy] autorelease];early[@"StillImage"]=@{@"BufferPool":highPool};
  early[@"PrimaryScaler"]=@{@"BufferPool":previewPool};
  s.properties[@"VideoOutputConfigurations"]=early;
  assert(oneios_select_format_locked(&s,photo,NULL));
  cfg=s.properties[@"VideoOutputConfigurations"];
  assert([cfg[@"StillImage"][@"Width"] isEqual:@5712] && cfg[@"StillImage"][@"BufferPool"]==highPool);
  assert([cfg[@"PrimaryScaler"][@"Width"] isEqual:@1440] && cfg[@"PrimaryScaler"][@"BufferPool"]==previewPool);
  // Actual 12 is preserved as evidence, never relabelled as highres; the
  // failure-ticket predicate (shared_transport_test.c) gates logical use.
  id pool12=make_test_pool(4000,3000);
  early=[[cfg mutableCopy] autorelease];early[@"StillImage"]=@{@"BufferPool":pool12};
  s.properties[@"VideoOutputConfigurations"]=early;
  assert(oneios_select_format_locked(&s,photo,NULL));
  assert([s.properties[@"VideoOutputConfigurations"][@"StillImage"][@"Width"] isEqual:@4000]);
  assert(s.properties[@"VideoOutputConfigurations"][@"StillImage"][@"BufferPool"]==pool12);
  id wide50=make_test_pool(8064,6048);int w=0,h=0;
  assert(oneios_photo_binding_size(@{@"BufferPool":wide50},3,false,&w,&h) && w==8064 && h==6048);
  assert(!oneios_photo_binding_size(@{@"BufferPool":wide50},1,false,&w,&h));
  assert(!oneios_photo_binding_size(@{@"Width":@5712,@"BufferPool":wide50},3,false,&w,&h));
  // Row switch must reject any pending exclusive capture before retiring.
  s.control=4;s.pumping=true;s.wireWidth=1440;s.wireHeight=1080;s.wireFPS=0;
  assert(!oneios_can_keep_transport_locked(&s,large));
  s.shuttersPending=1;
  int retired=-1;
  assert(!oneios_select_format_locked(&s,large,&retired) && retired==-1 && s.control==4);
  s.shuttersPending=0;s.highresDelivering=true;
  assert(!oneios_select_format_locked(&s,large,&retired) && s.control==4);
  s.highresDelivering=false;
  assert(oneios_select_format_locked(&s,large,&retired) && retired==3);
  cfg=s.properties[@"VideoOutputConfigurations"];
  assert([cfg[@"StillImage"][@"Width"] isEqual:@8064] && !cfg[@"StillImage"][@"BufferPool"]);
  assert(s.videoWidth==1440 && s.videoHeight==1080);
  // Fig's fresh bound native48 pool is retained only by native48 mode.
  s.pumping=false;s.formatRestartPending=false;
  early=[[cfg mutableCopy] autorelease];early[@"StillImage"]=@{@"BufferPool":wide50};
  s.properties[@"VideoOutputConfigurations"]=early;
  assert(oneios_select_format_locked(&s,large,NULL));
  cfg=s.properties[@"VideoOutputConfigurations"];
  assert([cfg[@"StillImage"][@"Width"] isEqual:@8064] && cfg[@"StillImage"][@"BufferPool"]==wide50);
  // 48->24 must drop the immutable 48 pool and return to native24.
  s.control=4;s.pumping=true;
  assert(!oneios_can_keep_transport_locked(&s,photo));
  assert(oneios_select_format_locked(&s,photo,&retired) && retired==3);
  cfg=s.properties[@"VideoOutputConfigurations"];
  assert([cfg[@"StillImage"][@"Width"] isEqual:@5712] && !cfg[@"StillImage"][@"BufferPool"]);
  s.pumping=false;s.formatRestartPending=false;
  s.photoHiresMask=1;
  assert(!oneios_select_format_locked(&s,large,NULL));
  s.photoHiresMask=3;s.physicalRole=ONEIOS_ROLE_ULTRAWIDE;
  assert(!oneios_select_format_locked(&s,large,NULL));
  s.physicalRole=ONEIOS_ROLE_WIDE;
  assert(oneios_select_format_locked(&s,large,NULL));
  s.control=4;s.pumping=true;
  assert(!oneios_can_keep_transport_locked(&s,movie)); // 48->Movie uses fresh transport
  assert(oneios_select_format_locked(&s,movie,&retired) && retired==3);
  assert([s.properties[@"VideoOutputConfigurations"][@"StillImage"][@"Width"] isEqual:@1920]);
  NSDictionary *standby48=@{@"SensorWidth":@8064,@"SensorHeight":@6048,@"MaxFrameRate":@30,
                              @"iDroidStandbyPhoto48":@YES};
  NSDictionary *ordinaryDevices=@{@"4000x3000":format};
  assert(oneios_photo48_standby_backing(standby48,ordinaryDevices));
  assert(!oneios_photo48_standby_backing(standby48,devices));
  NSArray *standbyRows=oneios_supported_formats(@{@"4000x3000":native,@"8064x6048":standby48},ordinaryDevices,presets,
      s.width,s.height,true,NULL,NULL,NULL,NULL,nil,NULL,0);
  assert(standbyRows.count==2);
  NSDictionary *dormant=standbyRows[1];
  assert(oneios_photo48_standby_format(dormant) && !oneios_photo48_native_format(dormant));
  assert([dormant[@"SupportedOutputs"][@"StillImage"][@"NativeWidth"] isEqual:@5712]);
  struct StreamState dormantState={.width=4000,.height=3000,.supportedFormats=standbyRows,.formatIndex=-1,
      .photoHiresMask=1,.photoDefaultHires=1,.separateVideoTransport=true,.physicalRole=ONEIOS_ROLE_ULTRAWIDE,
      .properties=[NSMutableDictionary dictionary]};
  assert(oneios_select_format_locked(&dormantState,1,NULL)); // idle graph shape; Start rejects unless standby.
  dormantState.control=1;dormantState.pumping=true;
  assert(!oneios_select_format_locked(&dormantState,0,NULL));
  // Old/malformed metadata is not qualified by a symbolic key or marker alone.
  NSDictionary *stale=@{@"5712x4284":format};
  assert(!oneios_photo24_backing(@"4000x3000",native,stale));
  assert(!oneios_photo24_backing(@"Photo24",native,devices));
  NSArray *ordinary=oneios_supported_formats(@{@"4000x3000":mode(4000,3000,30)},devices,presets,
      s.width,s.height,true,NULL,NULL,NULL,NULL,nil,NULL,0);
  assert(ordinary.count==1 && !oneios_photo24_native_format(ordinary[0]));
  assert([ordinary[0][@"SupportedOutputs"][@"StillImage"][@"NativeWidth"] isEqual:@4000]);
}

static void test_private_fhd_secondary_defaults(void) {
  NSDictionary *formats=@{@"Photo":mode(4000,3000,30),@"1080p60":mode(1920,1080,60),
                           @"2160p30":mode(3840,2160,30),@"2160p60":mode(3840,2160,60)};
  NSMutableDictionary *devices=[NSMutableDictionary dictionary];
  for (NSString *name in formats) devices[name]=@{@"CaptureStreamFormat":name};
  NSDictionary *presets=@{@"AVCaptureSessionPresetPhoto":@{@"DeviceFormat":@"Photo"}};
  uint16_t private60=oneios_video_tuple(3840,2160,60);
  struct StreamState s={.width=4000,.height=3000,.separateVideoTransport=true,.formatIndex=-1,
                          .privateLogicalModes=private60,.properties=[NSMutableDictionary dictionary]};
  s.supportedFormats=oneios_supported_formats(formats,devices,presets,s.width,s.height,true,&s.videoFormatNames,
      &s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS,nil,NULL,private60);
  NSArray *names=[s.supportedFormats valueForKey:@"FormatName"];
  int photo=(int)[names indexOfObject:@"Photo"], hd=(int)[names indexOfObject:@"1080p60"];
  int uhd30=(int)[names indexOfObject:@"2160p30"],uhd60=(int)[names indexOfObject:@"2160p60"];
  assert(photo>=0&&hd>=0&&uhd30>=0&&uhd60>=0);
  NSDictionary *fast=s.supportedFormats[uhd60][@"SupportedOutputs"];
  assert([fast[@"SecondaryScaler"][@"NativeWidth"] intValue]==1920);
  assert([fast[@"SecondaryScaler"][@"NativeHeight"] intValue]==1080);
  for (NSString *key in @[@"PrimaryScaler",@"IntermediateTap",@"StillImage",@"Depth",@"SecureSurfaces"]) {
    assert([fast[key][@"NativeWidth"] intValue]==3840 && [fast[key][@"NativeHeight"] intValue]==2160);
  }
  assert([s.supportedFormats[uhd30][@"SupportedOutputs"][@"SecondaryScaler"][@"NativeWidth"] intValue]==3840);
  assert([s.supportedFormats[hd][@"SupportedOutputs"][@"SecondaryScaler"][@"NativeWidth"] intValue]==1920);
  assert([s.supportedFormats[photo][@"SupportedOutputs"][@"SecondaryScaler"]
      isEqual:s.supportedFormats[photo][@"SupportedOutputs"][@"PrimaryScaler"]]);
  CMVideoDimensions primary=CMVideoFormatDescriptionGetDimensions((CMVideoFormatDescriptionRef)s.supportedFormats[uhd60][@"FormatDescription"]);
  assert(primary.width==3840&&primary.height==2160);
  assert(!oneios_private_fhd_secondary(true,true,0,@"2160p60",3840,2160,@60));
  assert(!oneios_private_fhd_secondary(false,true,private60,@"2160p60",3840,2160,@60));
  assert(!oneios_private_fhd_secondary(true,false,private60,@"2160p60",3840,2160,@60));
  assert(!oneios_private_fhd_secondary(true,true,private60,@"2160p30",3840,2160,@60));
  assert(!oneios_private_fhd_secondary(true,true,private60,@"2160p60",1920,1080,@60));
  assert(!oneios_private_fhd_secondary(true,true,private60,@"2160p60",3840,2160,@30));
  NSArray *off=oneios_supported_formats(formats,devices,presets,s.width,s.height,true,NULL,NULL,NULL,NULL,nil,NULL,0);
  assert([off[uhd60][@"SupportedOutputs"][@"SecondaryScaler"][@"NativeWidth"] intValue]==3840);

  // Fresh 4K60 and 30/60 cadence-only switches seed and restore only the
  // unbound Secondary default, never the wire geometry or other outputs.
  assert(oneios_select_format_locked(&s,uhd60,NULL));
  NSDictionary *config=s.properties[@"VideoOutputConfigurations"];
  assert([config[@"SecondaryScaler"][@"Width"] intValue]==1920);
  assert([config[@"PrimaryScaler"][@"Width"] intValue]==3840);
  assert([config[@"IntermediateTap"][@"Width"] intValue]==3840);
  assert(s.videoWidth==3840&&s.videoHeight==2160&&s.videoFPS==60);
  assert(oneios_select_format_locked(&s,uhd30,NULL));
  assert([s.properties[@"VideoOutputConfigurations"][@"SecondaryScaler"][@"Width"] intValue]==3840);
  assert(oneios_select_format_locked(&s,uhd60,NULL));
  config=s.properties[@"VideoOutputConfigurations"];
  assert([config[@"SecondaryScaler"][@"Width"] intValue]==1920);
  NSDictionary *defaults=oneios_private_secondary_defaults_locked(&s);
  assert([defaults[@"Width"] intValue]==1920&&[defaults[@"Height"] intValue]==1080);
  assert([oneios_movie_snapshot_readback(nil,defaults) isEqual:defaults]);

  // A real Fig pool with a different geometry remains bound and receives the
  // actual-pool fallback path. No property rewrite on same-geometry switch.
  id pool=make_test_pool(2944,1656);
  NSDictionary *bound=@{@"Width":@2944,@"Height":@1656,@"BufferPool":pool,@"PixelFormat":@0x34323066};
  NSMutableDictionary *changed=[[config mutableCopy] autorelease];changed[@"SecondaryScaler"]=bound;
  s.properties[@"VideoOutputConfigurations"]=changed;
  assert(oneios_select_format_locked(&s,uhd30,NULL));
  assert(s.properties[@"VideoOutputConfigurations"][@"SecondaryScaler"]==bound);
  assert(oneios_select_format_locked(&s,uhd60,NULL));
  assert(s.properties[@"VideoOutputConfigurations"][@"SecondaryScaler"]==bound);
  NSDictionary *readback=oneios_movie_snapshot_readback(@{@"BufferPool":pool},defaults);
  assert(readback[@"BufferPool"]==pool&&[readback[@"Width"] intValue]==2944&&[readback[@"Height"] intValue]==1656);
  NSDictionary *explicitConfig=@{@"Width":@1472,@"Height":@828};
  changed[@"SecondaryScaler"]=explicitConfig;
  assert(oneios_select_format_locked(&s,uhd30,NULL));
  assert(s.properties[@"VideoOutputConfigurations"][@"SecondaryScaler"]==explicitConfig);
  assert(oneios_select_format_locked(&s,uhd60,NULL));
  assert(s.properties[@"VideoOutputConfigurations"][@"SecondaryScaler"]==explicitConfig);
  assert(oneios_select_format_locked(&s,photo,NULL));
  assert(oneios_private_secondary_defaults_locked(&s)==nil);
  [s.videoFormatNames release];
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
      &s.videoFormatNames,&s.fallbackVideoWidth,&s.fallbackVideoHeight,&s.fallbackVideoFPS, nil, NULL,0);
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
      assert(([ports[k][@"SupportedPixelFormats"] isEqual:@[@0x34323076, @0x34323066]]));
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
  NSArray *supported = oneios_supported_formats(formats, device, presets, 3264,2448, true, &video, NULL,NULL,NULL, nil, NULL,0);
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
      declarations,&s.standbyVideoModes,0);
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
  // A PRIVATE graph-only 2160p60 must now have an AV row so
  // CMCapture can resolve it through the triple constituents, while the
  // guest still refuses an unqualified standalone physical Start.
  NSMutableDictionary *privateAV = [devices mutableCopy];
  privateAV[@"2160p60"] = @{@"CaptureStreamFormat":@"2160p60",@"Width":@3840,@"Height":@2160,
      @"MinFrameRate":@60,@"MaxFrameRate":@60,@"MaxFrameRateOverride":@60};
  assert(oneios_private_backing_row_ok(@"2160p60",formats[@"2160p60"],privateAV,presets));
  NSMutableDictionary *withPhysicalPreset=[presets mutableCopy];
  withPhysicalPreset[@"AVCaptureSessionPreset2160p60"]=@{@"DeviceFormat":@"2160p60"};
  assert(!oneios_private_backing_row_ok(@"2160p60",formats[@"2160p60"],privateAV,withPhysicalPreset));
  [withPhysicalPreset release];
  privateAV[@"Alias"]=privateAV[@"2160p60"];
  assert(!oneios_private_backing_row_ok(@"2160p60",formats[@"2160p60"],privateAV,presets));
  [privateAV removeObjectForKey:@"Alias"];
  NSDictionary *right=privateAV[@"2160p60"];
  privateAV[@"2160p60"]=@{@"CaptureStreamFormat":@"2160p60"};
  assert(!oneios_private_backing_row_ok(@"2160p60",formats[@"2160p60"],privateAV,presets));
  privateAV[@"2160p60"]=right;
  uint16_t privateStandby=0;
  NSSet *privateNames=nil;
  uint16_t uhd60=oneios_video_tuple(3840,2160,60);
  NSArray *privateFormats=oneios_supported_formats(formats,privateAV,presets,4000,3000,true,
      &privateNames,NULL,NULL,NULL,declarations,&privateStandby,uhd60);
  assert(privateStandby==ONEIOS_STANDBY_UHD_MASK &&
      [privateNames containsObject:@"2160p60"] && privateFormats.count==5);
  s.zoomInventory.hasModeTable=true;
  assert(!oneios_can_open_movie_tuple(&s.zoomInventory,ONEIOS_ROLE_TELE3,uhd60,privateStandby));
  [privateNames release]; [privateAV release];
  uint16_t invalid=0xffff;
  NSSet *videoNames=nil;
  NSArray *bad=oneios_supported_formats(formats,devices,presets,4000,3000,true,&videoNames,NULL,NULL,NULL,
      @[@"2160p30",@"2160p120"], &invalid,0);
  assert(invalid==0 && bad.count==2 && videoNames.count==1 && [videoNames containsObject:@"1080p30"]);
  [videoNames release];
  [s.videoFormatNames release];
}

int main(void) {
  @autoreleasepool {
    test_exact_hires_declaration();
    test_exact_hires_binding_does_not_expand_other_outputs();
    test_group_photo24_exact_native_row();
    assert(!oneios_stream_geometry_ok(mode(16320,12240,30)));
    assert(!oneios_stream_geometry_ok((@{@"SensorWidth": @1920.5, @"SensorHeight": @1080})));
    assert(oneios_stream_geometry_ok(mode(3840,2160,120)));
    test_current_graph_after_open();
    test_all_named_modes_and_lower_rate();
    test_standby_uhd_graph_config_is_not_physical_capability();
    test_movie_rate_writes_preserve_viewfinder_and_active_role();
    test_only_real_movie_rates_are_routable();
    test_multiple_photo_presets_do_not_become_video();
    test_first_output_write_after_stop();
    test_movie_snapshot_geometry();
    test_private_fhd_secondary_defaults();
    test_fold5_graph(3648, 2736);
    test_fold5_graph(4080, 3060);
    test_legacy_photo_key_uses_video_preset_fallback();
  }
  return 0;
}
