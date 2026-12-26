// SPDX-License-Identifier: GPL-3.0-or-later
// Parsed once at creation. The video/zoom hot path does not allocate or read plists.
static void oneios_add_physical_route(struct OneIOSZoomInventory *inv, uint8_t role, NSDictionary *table) {
  uint8_t bit = oneios_role_bit(role);
  if (!bit) return;
  static const float nominal[] = {0, 1, 1, 0.5f, 3, 5};
  inv->present |= bit;
  inv->base[role] = nominal[role];
  if (![table isKindOfClass:[NSDictionary class]]) return;
  inv->hasModeTable = true;
  id record = table[[@(role) stringValue]];
  if (![record isKindOfClass:[NSDictionary class]]) return;
  id base = record[@"zoomFactor"];
  if ([base isKindOfClass:[NSNumber class]]) {
    float b = [base floatValue];
    if (isfinite(b) && b > 0 && b <= 100.0f) inv->base[role] = b;
  }
  id display = record[@"displayZoomFactor"];
  if ([display isKindOfClass:[NSNumber class]]) {
    float d = [display floatValue];
    if (isfinite(d) && d >= 0.01f && d <= 100.0f) inv->display[role] = d;
  }
  id state = record[@"inventoryState"];
  if (![@"partial" isEqual:state] && ![@"enumerated" isEqual:state]) return;
  id names = record[@"formats"];
  if (![names isKindOfClass:[NSArray class]]) return;
  const int heights[] = {720,1080,2160}, widths[] = {1280,1920,3840}, fps[] = {24,30,60,120};
  for (unsigned s = 0; s < 3; s++) for (unsigned r = 0; r < 4; r++) {
    if ([names containsObject:[NSString stringWithFormat:@"%dp%d", heights[s], fps[r]]])
      inv->modes[role] |= oneios_video_tuple(widths[s], heights[s], fps[r]);
  }
}

// Only the validated nominal alias can resolve to the real 24fps route bit.
static int oneios_format_capture_rate(NSDictionary *format, bool fhd25Alias) {
  int nominal = [format[@"VideoMaxFrameRate"] intValue];
  return oneios_movie_capture_rate([format[@"SensorWidth"] intValue], [format[@"SensorHeight"] intValue],
      nominal, fhd25Alias && [format[@"FormatName"] isEqual:@"1080p25"]);
}

static uint16_t oneios_named_tuple(NSArray *formats, NSSet *videoNames, int index, bool fhd25Alias) {
  if (index < 0 || (NSUInteger)index >= formats.count) return 0;
  NSDictionary *f = formats[(NSUInteger)index];
  if (![videoNames containsObject:f[@"FormatName"]]) return 0;  // ordinary photo/preview
  return oneios_video_tuple([f[@"SensorWidth"] intValue], [f[@"SensorHeight"] intValue],
                            oneios_format_capture_rate(f, fhd25Alias));
}
