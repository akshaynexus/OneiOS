// SPDX-License-Identifier: GPL-3.0-or-later
#include <assert.h>
#include "recording_state.inc"

int main(void) {
  struct OneIOSRecordingState s = {0};
  assert(oneios_recording_current(&s, true, 0, 0) == OneIOSRecordingUnknown);
  assert(!oneios_recording_observe(&s, false, false, true, 0, 0)); // untyped value
  assert(!oneios_recording_observe(&s, true, false, false, 0, 0)); // pre-Start/standby
  assert(oneios_recording_current(&s, true, 0, 0) == OneIOSRecordingUnknown);
  assert(oneios_recording_observe(&s, true, false, true, 0, 0)); // typed false, live
  assert(s.sequence == 1 && oneios_recording_current(&s, true, 0, 0) == OneIOSRecordingPreview);
  assert(oneios_recording_observe(&s, true, false, true, 0, 0)); // fresh typed duplicate
  assert(s.sequence == 2);
  assert(oneios_recording_observe(&s, true, true, true, 0, 0));
  assert(s.sequence == 3 && oneios_recording_current(&s, true, 0, 0) == OneIOSRecordingActive);
  assert(!oneios_recording_observe(&s, true, false, false, 0, 0)); // standby cannot clear live recording
  assert(oneios_recording_current(&s, true, 0, 0) == OneIOSRecordingActive);
  assert(oneios_recording_observe(&s, true, false, true, 0, 0));
  assert(s.sequence == 4 && oneios_recording_current(&s, true, 0, 0) == OneIOSRecordingPreview);
  assert(oneios_recording_current(&s, false, 0, 0) == OneIOSRecordingUnknown);
  assert(oneios_recording_current(&s, true, 1, 0) == OneIOSRecordingUnknown); // new transport
  assert(oneios_recording_current(&s, true, 0, 1) == OneIOSRecordingUnknown); // new output contract
  assert(oneios_recording_observe(&s, true, true, true, 1, 0));
  assert(s.sequence == 1 && oneios_recording_current(&s, true, 1, 0) == OneIOSRecordingActive);
  assert(oneios_recording_observe(&s, true, true, true, 1, 1));
  assert(s.sequence == 1 && oneios_recording_current(&s, true, 1, 1) == OneIOSRecordingActive);
  s.sequence = UINT64_MAX;
  assert(!oneios_recording_observe(&s, true, false, true, 1, 1));
  assert(oneios_recording_current(&s, true, 1, 1) == OneIOSRecordingUnknown);
  assert(!oneios_recording_observe(&s, true, false, true, 1, 1));
  return 0;
}
