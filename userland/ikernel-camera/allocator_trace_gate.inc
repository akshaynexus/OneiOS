// SPDX-License-Identifier: GPL-3.0-or-later
// A process-wide bounded window for camera graph diagnostics. Clock is supplied
// by the caller to keep the budget logic independent of Foundation and testable.
#define ONEIOS_ALLOC_PRE_LIMIT 48u
#define ONEIOS_ALLOC_EVENT_LIMIT 320u
#define ONEIOS_ALLOC_EPOCH_LIMIT 24u
#define ONEIOS_ALLOC_WINDOW_MS 250u
#define ONEIOS_ALLOC_TIME_MASK UINT64_C(0x0000ffffffffffff)
struct OneIOSAllocatorTraceGate {
  uint64_t window; // generation in high 16 bits, monotonic deadline in low 48 bits
  unsigned preEvents, events;
};
static unsigned oneios_alloc_begin(struct OneIOSAllocatorTraceGate *g, uint64_t now) {
  if (now > ONEIOS_ALLOC_TIME_MASK - ONEIOS_ALLOC_WINDOW_MS) return 0;
  uint64_t old = __atomic_load_n(&g->window, __ATOMIC_RELAXED);
  for (;;) {
    unsigned epoch = (unsigned)(old >> 48);
    if (epoch >= ONEIOS_ALLOC_EPOCH_LIMIT) return 0;
    uint64_t next = ((uint64_t)(epoch + 1) << 48) | (now + ONEIOS_ALLOC_WINDOW_MS);
    if (__atomic_compare_exchange_n(&g->window, &old, next, false, __ATOMIC_RELAXED, __ATOMIC_RELAXED))
      return epoch + 1;
  }
}
static bool oneios_alloc_reserve(unsigned *counter, unsigned limit) {
  unsigned n = __atomic_load_n(counter, __ATOMIC_RELAXED);
  while (n < limit) {
    if (__atomic_compare_exchange_n(counter, &n, n + 1, false, __ATOMIC_RELAXED, __ATOMIC_RELAXED)) return true;
  }
  return false;
}
static bool oneios_alloc_take(struct OneIOSAllocatorTraceGate *g, uint64_t now, unsigned *epoch) {
  uint64_t window = __atomic_load_n(&g->window, __ATOMIC_RELAXED);
  *epoch = (unsigned)(window >> 48);
  // A reserved initial allowance covers actual getter calls before FormatIndex.
  // Initial records never consume the separately reserved movie-event budget.
  if (!*epoch) return oneios_alloc_reserve(&g->preEvents, ONEIOS_ALLOC_PRE_LIMIT);
  if (now > (window & ONEIOS_ALLOC_TIME_MASK)) return false;
  return oneios_alloc_reserve(&g->events, ONEIOS_ALLOC_EVENT_LIMIT);
}
