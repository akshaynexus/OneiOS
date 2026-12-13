/*
 * Hosted 0148 (osfmk/arm64/hosted/hosted_miss.h, taken out of the patch by kernel/tests/host.sh): the drop words a
 * user pmap's flushes note, the miss class a failed fill gets from them, and the miss carried in hosted_refill
 * without touching the page or the access bits the refill uses.
 */
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#include "hosted_miss.h"

static int failures;

#define CHECK(cond)                                                     \
	do {                                                            \
		if (!(cond)) {                                          \
			fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #cond); \
			failures++;                                     \
		}                                                       \
	} while (0)

int
main(void)
{
	const uint64_t page = 1ull << HOSTED_DROP_PAGE_SHIFT;
	const uint64_t va = 0x1234560000ull;

	/* a word names its page, and only its page */
	uint64_t w = hosted_drop_word(va + 0x123, HOSTED_MISS_WHY_PAGE_PROTECT, true);
	CHECK(hosted_drop_is(w, va));
	CHECK(hosted_drop_is(w, va + page - 1));
	CHECK(!hosted_drop_is(w, va + page));
	CHECK(!hosted_drop_is(w, va - page));
	CHECK(!hosted_drop_is(0, 0));
	CHECK(hosted_drop_slot(va) != hosted_drop_slot(va + page));
	CHECK(hosted_drop_slot(va) == hosted_drop_slot(va + (uint64_t)HOSTED_DROP_SLOTS * page));
	for (unsigned why = 0; why < 8; why++) {
		for (int k = 0; k < 2; k++) {
			uint64_t x = hosted_drop_word(va, why, k != 0);
			CHECK(((x >> HOSTED_DROP_WHY_SHIFT) & 0xf) == why);
			CHECK(((x & HOSTED_DROP_KERNEL) != 0) == (k != 0));
		}
	}

	/* no entry */
	CHECK(hosted_miss_class(false, false, 0) == HOSTED_MISS_UNSEEN);
	CHECK(hosted_miss_class(false, false, hosted_drop_word(va, HOSTED_MISS_WHY_PAGE_PROTECT, true)) == HOSTED_MISS_KERNEL_DROP);
	CHECK(hosted_miss_class(false, false, hosted_drop_word(va, HOSTED_MISS_WHY_REFMOD, true)) == HOSTED_MISS_KERNEL_DROP);
	CHECK(hosted_miss_class(false, true, hosted_drop_word(va, HOSTED_MISS_WHY_PAGE_PROTECT, false)) == HOSTED_MISS_TASK_DROP);
	CHECK(hosted_miss_class(false, false, hosted_drop_word(va, HOSTED_MISS_WHY_REMOVE, true)) == HOSTED_MISS_REMOVED);
	CHECK(hosted_miss_class(false, false, hosted_drop_word(va, HOSTED_MISS_WHY_REMOVE, false)) == HOSTED_MISS_REMOVED);
	CHECK(hosted_miss_class(false, false, hosted_drop_word(va, HOSTED_MISS_WHY_TABLE, false)) == HOSTED_MISS_OTHER_DROP);
	CHECK(hosted_miss_class(false, false, hosted_drop_word(va, HOSTED_MISS_WHY_PROTECT, false)) == HOSTED_MISS_OTHER_DROP);
	/* a valid entry */
	CHECK(hosted_miss_class(true, true, hosted_drop_word(va, HOSTED_MISS_WHY_PROTECT, false)) == HOSTED_MISS_RO_PROTECT);
	CHECK(hosted_miss_class(true, true, hosted_drop_word(va, HOSTED_MISS_WHY_PAGE_PROTECT, true)) == HOSTED_MISS_RO_PAGE);
	CHECK(hosted_miss_class(true, true, 0) == HOSTED_MISS_RO_UNSEEN);
	CHECK(hosted_miss_class(true, true, hosted_drop_word(va, HOSTED_MISS_WHY_REMOVE, false)) == HOSTED_MISS_RO_UNSEEN);
	CHECK(hosted_miss_class(true, false, hosted_drop_word(va, HOSTED_MISS_WHY_PROTECT, false)) == HOSTED_MISS_OTHER);
	CHECK(hosted_miss_class(true, false, 0) == HOSTED_MISS_OTHER);

	/* the refill word keeps its page and access bits; every class goes and comes back */
	srand(148);
	for (int i = 0; i < 20000; i++) {
		uint64_t at = ((uint64_t)rand() << 20 ^ (uint64_t)rand() << 4) & ~(page - 1);
		uint64_t refill = at | (uint64_t)(rand() & 7);
		unsigned miss = (unsigned)rand() % HOSTED_MISS_N;
		uint64_t put = hosted_miss_put(refill, miss);
		CHECK((put & ~(page - 1)) == at);
		CHECK((put & 7) == (refill & 7));
		CHECK(hosted_miss_get(put) == miss);
		CHECK(hosted_miss_get(hosted_miss_put(put, HOSTED_MISS_NONE)) == HOSTED_MISS_NONE);
	}
	CHECK(hosted_miss_get(hosted_miss_put(va, 99)) == HOSTED_MISS_OTHER);
	CHECK(hosted_miss_get(0xfull << 3) == HOSTED_MISS_NONE);
	CHECK(HOSTED_MISS_N <= 16);

	if (failures != 0) {
		fprintf(stderr, "miss-class: %d failure(s)\n", failures);
		return 1;
	}
	printf("miss-class: ok\n");
	return 0;
}
