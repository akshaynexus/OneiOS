/*
 * Hosted 0151 (osfmk/arm64/hosted/hosted_resident_around.h, extracted from the patch by kernel/tests/host.sh):
 * window cap, forward/downward stepping strictly inside [vme_start, vme_end), overflow/underflow bounds, and
 * protection/copy eligibility for file-only (0146) vs anonymous/IOSurface resident fault-around (0151).
 */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#include "hosted_resident_around.h"

static int failures;

#define CHECK(cond)                                                               \
	do {                                                                      \
		if (!(cond)) {                                                    \
			fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #cond); \
			failures++;                                               \
		}                                                                 \
	} while (0)

int
main(void)
{
	const uint64_t pg = 16384;

	/* cap: 0 stays 0, 1..=32 preserved, >32 capped to 32 */
	CHECK(hosted_resident_around_cap(0) == 0);
	CHECK(hosted_resident_around_cap(1) == 1);
	CHECK(hosted_resident_around_cap(16) == 16);
	CHECK(hosted_resident_around_cap(HOSTED_RESIDENT_AROUND_MAX) == HOSTED_RESIDENT_AROUND_MAX);
	CHECK(hosted_resident_around_cap(HOSTED_RESIDENT_AROUND_MAX + 1) == HOSTED_RESIDENT_AROUND_MAX);
	CHECK(hosted_resident_around_cap(UINT32_MAX) == HOSTED_RESIDENT_AROUND_MAX);

	/* downward detection requires an interior page, above mapped, below unmapped & resident */
	const uint64_t start = 0x100000000ULL;
	const uint64_t end = start + 8 * pg;
	CHECK(!hosted_resident_around_use_down(start, start, end, pg, true, false, true));           /* at start */
	CHECK(!hosted_resident_around_use_down(end - pg, start, end, pg, true, false, true));        /* at last page */
	CHECK(!hosted_resident_around_use_down(start + pg, start, end, pg, false, false, true));     /* above unmapped */
	CHECK(!hosted_resident_around_use_down(start + pg, start, end, pg, true, true, true));       /* below mapped */
	CHECK(!hosted_resident_around_use_down(start + pg, start, end, pg, true, false, false));     /* below absent */
	CHECK(hosted_resident_around_use_down(start + pg, start, end, pg, true, false, true));       /* valid down */
	CHECK(hosted_resident_around_use_down(end - 2 * pg, start, end, pg, true, false, true));     /* valid down */

	/* forward and backward stepping stay strictly inside [start, end) */
	uint64_t out = 0;
	CHECK(!hosted_resident_around_step_va(start + 2 * pg, 0, false, start, end, pg, &out));
	CHECK(hosted_resident_around_step_va(start + 2 * pg, 1, false, start, end, pg, &out) && out == start + 3 * pg);
	CHECK(hosted_resident_around_step_va(start + 2 * pg, 5, false, start, end, pg, &out) && out == start + 7 * pg);
	CHECK(!hosted_resident_around_step_va(start + 2 * pg, 6, false, start, end, pg, &out));       /* == end */
	CHECK(hosted_resident_around_step_va(start + 2 * pg, 1, true, start, end, pg, &out) && out == start + pg);
	CHECK(hosted_resident_around_step_va(start + 2 * pg, 2, true, start, end, pg, &out) && out == start);
	CHECK(!hosted_resident_around_step_va(start + 2 * pg, 3, true, start, end, pg, &out));        /* < start */

	/* underflow & overflow boundaries */
	CHECK(!hosted_resident_around_step_va(pg, 2, true, 0, 4 * pg, pg, &out));
	CHECK(hosted_resident_around_step_va(pg, 1, true, 0, 4 * pg, pg, &out) && out == 0);
	const uint64_t hi_end = UINT64_MAX - (UINT64_MAX % pg);
	const uint64_t hi_start = hi_end - 4 * pg;
	CHECK(hosted_resident_around_step_va(hi_end - 2 * pg, 1, false, hi_start, hi_end, pg, &out) && out == hi_end - pg);
	CHECK(!hosted_resident_around_step_va(hi_end - 2 * pg, 2, false, hi_start, hi_end, pg, &out));

	/* protection & copy-object gate: file-only (0146) vs anon (0151) */
	CHECK(hosted_resident_around_prot_ok(false, true, false, false, false));
	CHECK(hosted_resident_around_prot_ok(false, true, false, true, true));     /* 0146 allows read with copy */
	CHECK(!hosted_resident_around_prot_ok(false, true, true, true, false));    /* 0146 refuses write */
	CHECK(!hosted_resident_around_prot_ok(false, false, false, true, false));  /* must require read */

	CHECK(hosted_resident_around_prot_ok(true, true, false, false, false));    /* 0151 read RO */
	CHECK(hosted_resident_around_prot_ok(true, true, false, true, true));      /* 0151 read with copy -> mapped RO */
	CHECK(hosted_resident_around_prot_ok(true, true, true, true, false));      /* 0151 write RW, no copy */
	CHECK(!hosted_resident_around_prot_ok(true, true, true, false, false));    /* 0151 write on RO entry -> refused */
	CHECK(!hosted_resident_around_prot_ok(true, true, true, true, true));      /* 0151 write with vo_copy -> refused (no COW) */
	CHECK(!hosted_resident_around_prot_ok(true, false, true, true, false));     /* must include read */

	/* randomized stepping across 10,000 entries never leaves [s, e) */
	srand(151);
	for (int i = 0; i < 10000; i++) {
		uint64_t pages = 1 + (uint64_t)(rand() % 64);
		uint64_t s = ((uint64_t)(rand() & 0xffff) << 14);
		uint64_t e = s + pages * pg;
		uint64_t self = s + (uint64_t)(rand() % (int)pages) * pg;
		bool down = (rand() & 1) != 0;
		for (uint32_t step = 1; step <= HOSTED_RESIDENT_AROUND_MAX; step++) {
			uint64_t v = 0;
			if (hosted_resident_around_step_va(self, step, down, s, e, pg, &v)) {
				CHECK(v >= s && v < e && v != self);
				CHECK((v - s) % pg == 0);
			}
		}
	}

	if (failures != 0) {
		fprintf(stderr, "resident-fault-around: %d failure(s)\n", failures);
		return 1;
	}
	printf("resident-fault-around: ok\n");
	return 0;
}
