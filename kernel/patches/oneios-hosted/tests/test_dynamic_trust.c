/*
 * Host unit test of hosted 0137's TrustCache v2 module validator
 * (oneios_trust_module_valid, extracted directly from
 * 0137-dynamic-trust-cache-and-adhoc-install.patch by kernel/tests/host.sh).
 */
#include <assert.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ONEIOS_TRUST_MODULE_HEADER_BYTES 24u
#define ONEIOS_TRUST_MODULE_ENTRY_BYTES  24u
#define ONEIOS_TRUST_MODULE_HASH_BYTES   20u
#define ONEIOS_TRUST_MODULE_MAX_BYTES    (1024u * 1024u)
#define ONEIOS_TRUST_MODULE_MAX_ENTRIES  40000u

#include "trust_valid.h"

static void
put_le32(uint8_t *p, uint32_t v)
{
	p[0] = (uint8_t)(v & 0xffu);
	p[1] = (uint8_t)((v >> 8) & 0xffu);
	p[2] = (uint8_t)((v >> 16) & 0xffu);
	p[3] = (uint8_t)((v >> 24) & 0xffu);
}

static uint8_t *
make_module(uint32_t version, uint32_t count, size_t *len_out)
{
	size_t len = ONEIOS_TRUST_MODULE_HEADER_BYTES + (size_t)count * ONEIOS_TRUST_MODULE_ENTRY_BYTES;
	uint8_t *buf = (uint8_t *)calloc(1, len);
	assert(buf != NULL);
	put_le32(buf, version);
	for (size_t i = 0; i < 16; ++i) {
		buf[4 + i] = (uint8_t)(0xa0u + i);
	}
	put_le32(buf + 20, count);
	for (uint32_t i = 0; i < count; ++i) {
		uint8_t *entry = buf + ONEIOS_TRUST_MODULE_HEADER_BYTES + (size_t)i * ONEIOS_TRUST_MODULE_ENTRY_BYTES;
		/* Strictly increasing 20-byte big-endian counter in bytes 16..19. */
		entry[16] = (uint8_t)((i >> 24) & 0xffu);
		entry[17] = (uint8_t)((i >> 16) & 0xffu);
		entry[18] = (uint8_t)((i >> 8) & 0xffu);
		entry[19] = (uint8_t)(i & 0xffu);
		entry[20] = 2u; /* hash_type = SHA-256 */
		entry[21] = 0u; /* flags */
		entry[22] = 0u; /* constraint_category */
		entry[23] = 0u; /* reserved */
	}
	if (len_out != NULL) {
		*len_out = len;
	}
	return buf;
}

int
main(void)
{
	uint32_t entries = 0;

	/* Valid 1-entry module (with and without entries_out). */
	size_t len = 0;
	uint8_t *m1 = make_module(2, 1, &len);
	assert(oneios_trust_module_valid(m1, len, &entries) == true && entries == 1);
	assert(oneios_trust_module_valid(m1, len, NULL) == true);
	free(m1);

	/* Valid 128-entry module, including metadata bytes differing in reverse order. */
	uint8_t *m128 = make_module(2, 128, &len);
	m128[24 + 20] = 0xffu;
	m128[24 + 24 + 20] = 0x00u;
	entries = 0;
	assert(oneios_trust_module_valid(m128, len, &entries) == true && entries == 128);

	/* Duplicate adjacent 20-byte hashes must be rejected (even if metadata bytes differ). */
	memcpy(m128 + 24 + 24, m128 + 24, 20);
	m128[24 + 24 + 20] = 0x01u;
	assert(oneios_trust_module_valid(m128, len, &entries) == false);

	/* Out-of-order (descending) hashes must be rejected. */
	m128[24 + 0] = 0x02u;
	m128[24 + 24 + 0] = 0x01u;
	assert(oneios_trust_module_valid(m128, len, &entries) == false);
	free(m128);

	/* Difference only in byte 19 (last byte of cdhash) must still be recognized as strictly increasing. */
	uint8_t *m2 = make_module(2, 2, &len);
	memset(m2 + 24, 0x55, 20);
	memset(m2 + 48, 0x55, 20);
	m2[24 + 19] = 0x10u;
	m2[48 + 19] = 0x11u;
	assert(oneios_trust_module_valid(m2, len, &entries) == true && entries == 2);
	/* Swap byte 19 -> descending -> rejected. */
	m2[24 + 19] = 0x12u;
	assert(oneios_trust_module_valid(m2, len, &entries) == false);
	free(m2);

	/* NULL / short / oversized buffers. */
	uint8_t small[24] = {0};
	put_le32(small, 2);
	put_le32(small + 20, 0);
	assert(oneios_trust_module_valid(NULL, 48, &entries) == false);
	assert(oneios_trust_module_valid(small, 0, &entries) == false);
	assert(oneios_trust_module_valid(small, 23, &entries) == false);
	assert(oneios_trust_module_valid(small, 24, &entries) == false); /* 0 entries */
	assert(oneios_trust_module_valid(small, ONEIOS_TRUST_MODULE_MAX_BYTES + 1u, &entries) == false);

	/* Wrong version (0, 1, 3). */
	const uint32_t bad_versions[] = {0u, 1u, 3u, 0xffffffffu};
	for (size_t i = 0; i < sizeof(bad_versions) / sizeof(bad_versions[0]); ++i) {
		uint8_t *badv = make_module(bad_versions[i], 1, &len);
		assert(oneios_trust_module_valid(badv, len, &entries) == false);
		free(badv);
	}

	/* Length mismatch: trailing byte or truncated byte. */
	uint8_t *m3 = make_module(2, 3, &len);
	uint8_t *m3_plus = (uint8_t *)malloc(len + 1);
	assert(m3_plus != NULL);
	memcpy(m3_plus, m3, len);
	m3_plus[len] = 0;
	assert(oneios_trust_module_valid(m3, len - 1, &entries) == false);
	assert(oneios_trust_module_valid(m3_plus, len + 1, &entries) == false);
	/* Claiming count > 40000 in header. */
	put_le32(m3 + 20, ONEIOS_TRUST_MODULE_MAX_ENTRIES + 1u);
	assert(oneios_trust_module_valid(m3, len, &entries) == false);
	/* Claiming count = 0xffffffff (overflow attempt). */
	put_le32(m3 + 20, 0xffffffffu);
	assert(oneios_trust_module_valid(m3, len, &entries) == false);
	free(m3_plus);
	free(m3);

	/* Maximum allowed count (40000 entries -> 960024 bytes <= 1 MiB) passes cleanly. */
	uint8_t *mmax = make_module(2, ONEIOS_TRUST_MODULE_MAX_ENTRIES, &len);
	assert(len == 24u + 40000u * 24u && len <= ONEIOS_TRUST_MODULE_MAX_BYTES);
	entries = 0;
	assert(oneios_trust_module_valid(mmax, len, &entries) == true && entries == ONEIOS_TRUST_MODULE_MAX_ENTRIES);
	free(mmax);

	puts("0137: oneios_trust_module_valid: all cases passed");
	return 0;
}
