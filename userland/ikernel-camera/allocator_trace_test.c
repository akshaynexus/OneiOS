// SPDX-License-Identifier: GPL-3.0-or-later
#include <assert.h>
#include <stdint.h>
#include <stdbool.h>
#include "allocator_trace_gate.inc"
int main(void) {
  struct OneIOSAllocatorTraceGate gate = {0};
  unsigned epoch;
  for (unsigned i = 0; i < ONEIOS_ALLOC_PRE_LIMIT; i++) assert(oneios_alloc_take(&gate, 10, &epoch) && epoch == 0);
  assert(!oneios_alloc_take(&gate, 10, &epoch));
  assert(oneios_alloc_begin(&gate, 100) == 1);
  assert(oneios_alloc_take(&gate, 101, &epoch) && epoch == 1);
  assert(oneios_alloc_take(&gate, 350, &epoch) && epoch == 1);
  assert(!oneios_alloc_take(&gate, 351, &epoch));
  assert(oneios_alloc_begin(&gate, 500) == 2);
  for (unsigned i = 2; i < ONEIOS_ALLOC_EVENT_LIMIT; i++) assert(oneios_alloc_take(&gate, 600, &epoch) && epoch == 2);
  assert(!oneios_alloc_take(&gate, 600, &epoch));
  for (unsigned i = 3; i <= ONEIOS_ALLOC_EPOCH_LIMIT; i++) assert(oneios_alloc_begin(&gate, 1000 + i) == i);
  assert(oneios_alloc_begin(&gate, 2000) == 0);
  assert(oneios_alloc_begin(&gate, UINT64_MAX) == 0);
  assert(!oneios_alloc_take(&gate, 1200, &epoch));
  return 0;
}
