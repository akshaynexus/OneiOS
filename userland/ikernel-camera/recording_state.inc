// SPDX-License-Identifier: GPL-3.0-or-later
#include <stdbool.h>
#include <stdint.h>

// This tracker observes typed Fig writes; it is not a prediction from FPS,
// Video mode, encoder traffic, a default getter, or a dormant standby port.
// Only an explicit false on the current live output revision may be considered
// preview evidence. Unknown and recording both deny an inactivity pause.
enum OneIOSRecordingObservation {
  OneIOSRecordingUnknown = 0,
  OneIOSRecordingPreview = 1,
  OneIOSRecordingActive = 2,
};

struct OneIOSRecordingState {
  uint64_t session, revision, sequence;
  enum OneIOSRecordingObservation observation;
  bool valid;
};

// Called under the stream lock with a transport-owned session+revision.
static bool oneios_recording_observe(struct OneIOSRecordingState *s, bool typed,
                                     bool recording, bool live,
                                     uint64_t session, uint64_t revision) {
  if (!typed || !live) return false;
  if (!s->valid || s->session != session || s->revision != revision) {
    *s = (struct OneIOSRecordingState){.session = session, .revision = revision, .valid = true};
  }
  enum OneIOSRecordingObservation next = recording ? OneIOSRecordingActive : OneIOSRecordingPreview;
  if (s->sequence == UINT64_MAX) {
    // Exhaustion cannot alias an old event; remain unknown for this identity.
    s->observation = OneIOSRecordingUnknown;
    return false;
  }
  ++s->sequence;
  // A duplicate typed write is still fresh evidence. The idle lease extends
  // only on a phase change, not on repeated preview observations.
  s->observation = next;
  return true;
}

static enum OneIOSRecordingObservation oneios_recording_current(const struct OneIOSRecordingState *s,
                                                                  bool live, uint64_t session,
                                                                  uint64_t revision) {
  if (!live || !s->valid || s->session != session || s->revision != revision)
    return OneIOSRecordingUnknown;
  return s->observation;
}
