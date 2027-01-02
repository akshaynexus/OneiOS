// SPDX-License-Identifier: GPL-3.0-or-later
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// This is a *temporary*, single-pool allocation allowance, not an encoder
// queue and not a frame cache. Keep the steady-state CoreVideo limit at six.
enum {
  OneIOSPoolBase = 6,
  OneIOSPoolExtra = 8,
  OneIOSPoolFrames = 24,
  OneIOSPoolExtraBytes = 32 * 1024 * 1024,
  OneIOSPoolSampleBytes = 4 * 1024 * 1024,
  OneIOSPoolAlignment = 16384,
};
#define ONEIOS_POOL_WINDOW_NS UINT64_C(400000000)

struct OneIOSPoolStartup {
  bool recording, armed;
  uint64_t session, revision, since, epoch;
  unsigned frames, retries;
  uintptr_t pool;
  size_t sampleBytes;
};

// Immutable property contract. At this source revision fwprep sets the
// dedicated transport marker only for S26U; the enumerated Wide tuple proves
// the scope without depending on the currently selected photo/video format.
static bool oneios_pool_startup_contract(bool dedicated, bool inventory, bool physicalWide,
                                         bool front, bool wideHD60) {
  return dedicated && inventory && physicalWide && !front && wideHD60;
}

// Do not clear the recording edge latch on invalidation. A duplicate true
// from a graph being replaced must not grant a fresh allocation allowance.
static void oneios_pool_startup_cancel(struct OneIOSPoolStartup *s) {
  s->armed = false;
}

// Called under the stream mutex. The caller must only grant eligible=true to
// the live, profiled HD60 movie stream that owns delivery.
static bool oneios_pool_startup_recording(struct OneIOSPoolStartup *s, bool typed, bool value,
                                          bool eligible, uint64_t session, uint64_t revision, uint64_t now) {
  if (!typed) return false;
  if (!value) {
    s->recording = false;
    oneios_pool_startup_cancel(s);
    return false;
  }
  if (s->recording) return false;
  uint64_t epoch = s->epoch;
  bool arm = eligible && now != 0 && epoch < UINT64_MAX;
  if (epoch < UINT64_MAX) ++epoch; // Never alias an outstanding allocation.
  *s = (struct OneIOSPoolStartup){.recording = true, .armed = arm,
                                 .session = session, .revision = revision, .since = now, .epoch = epoch};
  return s->armed;
}

static bool oneios_pool_startup_live(struct OneIOSPoolStartup *s, bool eligible,
                                     uint64_t session, uint64_t revision, uint64_t now) {
  if (s->armed && (!eligible || s->session != session || s->revision != revision ||
                   !now || now < s->since || now - s->since >= ONEIOS_POOL_WINDOW_NS))
    oneios_pool_startup_cancel(s);
  return s->armed;
}

static void oneios_pool_startup_frame(struct OneIOSPoolStartup *s, bool eligible,
                                       uint64_t session, uint64_t revision, uint64_t now) {
  if (oneios_pool_startup_live(s, eligible, session, revision, now) &&
      s->frames++ >= OneIOSPoolFrames)
    oneios_pool_startup_cancel(s);
}

static size_t oneios_pool_startup_reserve(size_t actualBytes) {
  if (!actualBytes || actualBytes > OneIOSPoolSampleBytes) return 0;
  return (actualBytes + OneIOSPoolAlignment - 1) / OneIOSPoolAlignment * OneIOSPoolAlignment;
}

// Call only after a BASE allocation fails with WouldExceedAllocationThreshold.
// Every retry is a single bounded allocation attempt; no spin, sleep, wait,
// duplicate frame or fallback allocation for non-threshold failures.
static unsigned oneios_pool_startup_retry(struct OneIOSPoolStartup *s, bool eligible, bool threshold,
                                           uint64_t session, uint64_t revision, uint64_t now,
                                           uintptr_t pool, size_t actualBytes) {
  if (!oneios_pool_startup_live(s, eligible, session, revision, now) || !threshold ||
      !pool || !s->frames || s->frames > OneIOSPoolFrames || s->retries >= OneIOSPoolFrames)
    return 0;
  size_t reserved = oneios_pool_startup_reserve(actualBytes);
  if (!reserved) return 0;
  if (s->pool && (s->pool != pool || s->sampleBytes != reserved)) {
    oneios_pool_startup_cancel(s);
    return 0;
  }
  s->pool = pool;
  s->sampleBytes = reserved;
  unsigned extra = (unsigned)(OneIOSPoolExtraBytes / reserved);
  if (extra > OneIOSPoolExtra) extra = OneIOSPoolExtra;
  if (!extra) return 0;
  ++s->retries;
  return OneIOSPoolBase + extra;
}

// The retry allocation runs outside the lock. Never pass an allocation from an
// invalidated window or a prior recording edge to that recording's handler.
// Recheck immediately before normal revision admission, too.
static bool oneios_pool_startup_accept(struct OneIOSPoolStartup *s, uint64_t epoch, bool eligible,
                                        uint64_t session, uint64_t revision, uint64_t now,
                                        uintptr_t pool, size_t actualBytes) {
  if (s->epoch != epoch || !oneios_pool_startup_live(s, eligible, session, revision, now))
    return false;
  if (!pool || s->pool != pool || s->sampleBytes != oneios_pool_startup_reserve(actualBytes)) {
    oneios_pool_startup_cancel(s);
    return false;
  }
  return true;
}
