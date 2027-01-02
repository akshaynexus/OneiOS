// SPDX-License-Identifier: GPL-3.0-or-later
// PRIVATE UHD60's native PrimaryScaler is configured with a CoreVideo pool
// minimum above the old global six-buffer ceiling. Permit only a bounded
// retry against that graph's declared minimum, after measuring actual backing.
// No authority for a second pool in the same pump after a grant.
enum {
  OneIOSPrivatePrimaryCap = 11,
  OneIOSPrivatePrimaryBudget = 64 * 1024 * 1024,
  OneIOSPrivatePrimaryMaxBacking = 16 * 1024 * 1024,
  OneIOSPrivatePrimaryMinBacking = 3840 * 2160 * 3 / 2,
};

struct OneIOSPrivatePrimaryPool {
  uintptr_t pool;
  uint64_t revision;
  size_t bytes;
  unsigned declared;
  bool valid, poisoned;
  uintptr_t grantedPool;
  uint64_t grantedRevision;
};

static size_t oneios_private_primary_backing(size_t bytes) {
  if (bytes<OneIOSPrivatePrimaryMinBacking || bytes>OneIOSPrivatePrimaryMaxBacking) return 0;
  return (bytes + OneIOSPoolAlignment - 1) / OneIOSPoolAlignment * OneIOSPoolAlignment;
}

static void oneios_private_primary_observe(struct OneIOSPrivatePrimaryPool *s,uintptr_t pool,
                                             uint64_t revision,unsigned declared,size_t bytes) {
  bytes=oneios_private_primary_backing(bytes);
  if (!pool) return;
  if (s->pool!=pool || s->revision!=revision) {
    s->pool=pool; s->revision=revision; s->declared=declared; s->bytes=bytes;
    s->poisoned=!declared || !bytes; s->valid=!s->poisoned;
  } else if (!declared || !bytes || s->declared!=declared || s->bytes!=bytes) {
    // Never derive a larger allowance from an unstable backing or declaration.
    s->valid=false; s->poisoned=true;
  }
}

// Called only after base CoreVideo allocation reports the exact threshold error.
// Grant is bound to a single measured pool/revision for the pump, even if the
// retry fails, so graph churn cannot accumulate multiple extra allocations.
static unsigned oneios_private_primary_retry(struct OneIOSPrivatePrimaryPool *s,bool recording,
                                               bool threshold,uintptr_t pool,uint64_t revision,
                                               unsigned declared) {
  if (!recording || !threshold || !pool || !s->valid || s->poisoned ||
      s->pool!=pool || s->revision!=revision || s->declared!=declared ||
      declared<=OneIOSPoolBase || !s->bytes)
    return 0;
  if (s->grantedPool && (s->grantedPool!=pool || s->grantedRevision!=revision)) return 0;
  unsigned extra=(unsigned)(OneIOSPrivatePrimaryBudget/s->bytes);
  unsigned limit=OneIOSPoolBase+extra;
  if (limit>declared) limit=declared;
  if (limit>OneIOSPrivatePrimaryCap) limit=OneIOSPrivatePrimaryCap;
  if (limit<=OneIOSPoolBase) return 0;
  s->grantedPool=pool; s->grantedRevision=revision;
  return limit;
}

static bool oneios_private_primary_accept(const struct OneIOSPrivatePrimaryPool *s,bool recording,
                                            uintptr_t pool,uint64_t revision,unsigned declared,
                                            size_t actualBytes) {
  return recording && pool && s->valid && !s->poisoned &&
         s->pool==pool && s->revision==revision && s->declared==declared &&
         s->grantedPool==pool && s->grantedRevision==revision &&
         s->bytes==oneios_private_primary_backing(actualBytes);
}
