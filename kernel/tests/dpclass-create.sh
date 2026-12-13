#!/bin/sh
# Hosted 0139 (a class asked at creation on the unencrypted Data volume): the patch's own code, compiled on the host
# with stubs for the kernel's calls. Checks: a class 1-7 asked on the unencrypted Data volume is taken out of what APFS
# is asked to create and kept on the new file through vnode_setattr (0022's attribute), one line at the first, a
# failed keep is said (at most 8 times) and is not an open failure; no class, class 0, a class over 7, another volume
# and oneios-dpclass-create=0 leave the request to APFS untouched. Run by kernel/tests/host.sh.
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
patch="$ROOT/kernel/patches/oneios-hosted/0139-dpclass-create-attribute.patch"
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
# The added helpers of vfs_vnops.c, from the class limit to the end of oneios_dpclass_keep.
awk '/^\+#define ONEIOS_DPCLASS_MAX/ { on = 1 }
     on && /^\+#endif \/\* XNU_HOSTED \*\// { exit }
     on && /^\+/ { print substr($0, 2) }' "$patch" > "$t/dpclass.inc"
grep -q '^oneios_dpclass_keep' "$t/dpclass.inc" || { echo "dpclass-create: 0139's code not found in $patch" >&2; exit 1; }
# The call site must take the class before vn_open_auth_do_create and give it back after.
awk '/^\+.*oneios_dpclass_take\(dvp, vap, &oneios_dpclass\)/ { take = NR }
     /^ .*error = vn_open_auth_do_create\(ndp, vap, fmode, &did_create, &did_open, ctx\);/ { call = NR }
     /^\+.*oneios_dpclass_keep\(vp, oneios_dpclass, ctx\)/ { keep = NR }
     END { exit !(take && call > take && keep > call) }' "$patch" ||
  { echo "dpclass-create: the class is not taken before the create and kept after it" >&2; exit 1; }
cat > "$t/check.c" <<'C'
#include <assert.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef struct fake_vnode { int unencrypted; uint32_t kept; int setattr_error; } *vnode_t;
typedef void *vfs_context_t;
struct vnode_attr { uint64_t va_active; uint32_t va_dataprotect_class; };
#define VNODE_ATTR_va_dataprotect_class (1ull << 3)
#define VATTR_INIT(v) ((v)->va_active = 0)
#define VATTR_SET(v, a, x) ((v)->a = (x), (v)->va_active |= VNODE_ATTR_##a)
#define VATTR_IS_ACTIVE(v, a) (((v)->va_active & VNODE_ATTR_##a) != 0)
#define VATTR_CLEAR_ACTIVE(v, a) ((v)->va_active &= ~VNODE_ATTR_##a)
#define MAXCOMLEN 16
#define os_atomic_inc_orig(p, m) ((*(p))++)

static int boot_arg = -1;
static char out[2048];
static int printf_(const char *f, ...) {
    va_list a; va_start(a, f);
    size_t n = strlen(out);
    vsnprintf(out + n, sizeof(out) - n, f, a);
    va_end(a);
    return 0;
}
#define printf printf_
static int PE_parse_boot_argn(const char *n, void *v, int s) {
    assert(strcmp(n, "oneios-dpclass-create") == 0 && s == 4);
    if (boot_arg < 0) return 0;
    *(uint32_t *)v = (uint32_t)boot_arg;
    return 1;
}
static bool oneios_data_volume_unencrypted(vnode_t vp) { return vp->unencrypted; }
static int vnode_setattr(vnode_t vp, struct vnode_attr *va, vfs_context_t ctx) {
    (void)ctx;
    assert(VATTR_IS_ACTIVE(va, va_dataprotect_class));
    if (vp->setattr_error) return vp->setattr_error;
    vp->kept = va->va_dataprotect_class;
    return 0;
}
static void proc_selfname(char *b, int n) { snprintf(b, (size_t)n, "assetsd"); }
static int proc_selfpid(void) { return 324; }

#include "dpclass.inc"

int main(int argc, char **argv) {
    int c = argc > 1 ? argv[1][0] - '0' : 0;
    struct fake_vnode data = { .unencrypted = 1 }, other = { 0 }, file = { 0 };
    struct vnode_attr va;
    uint32_t class = 0;
    if (c == 0) {          /* class 2 on Data: taken from APFS's request, kept on the new file, one line */
        VATTR_INIT(&va); VATTR_SET(&va, va_dataprotect_class, 2);
        assert(oneios_dpclass_take(&data, &va, &class) && class == 2 && !VATTR_IS_ACTIVE(&va, va_dataprotect_class));
        oneios_dpclass_keep(&file, class, NULL);
        assert(file.kept == 2);
        assert(strstr(out, "oneios-dpclass: a new file's class 2 kept as an attribute on the unencrypted Data volume "
                           "(first: assetsd[324])"));
        size_t n = strlen(out);
        oneios_dpclass_keep(&file, 6, NULL);   /* the second: no line */
        assert(file.kept == 6 && strlen(out) == n);
    } else if (c == 1) {   /* left to APFS: no class, class 0, class 8, another volume */
        VATTR_INIT(&va);
        assert(!oneios_dpclass_take(&data, &va, &class));
        VATTR_SET(&va, va_dataprotect_class, 0);
        assert(!oneios_dpclass_take(&data, &va, &class) && VATTR_IS_ACTIVE(&va, va_dataprotect_class));
        VATTR_SET(&va, va_dataprotect_class, 8);
        assert(!oneios_dpclass_take(&data, &va, &class) && VATTR_IS_ACTIVE(&va, va_dataprotect_class));
        VATTR_SET(&va, va_dataprotect_class, 3);
        assert(!oneios_dpclass_take(&other, &va, &class) && VATTR_IS_ACTIVE(&va, va_dataprotect_class));
        assert(!oneios_dpclass_take(&data, NULL, &class));
    } else if (c == 2) {   /* oneios-dpclass-create=0: APFS gets the class as before */
        boot_arg = 0;
        VATTR_INIT(&va); VATTR_SET(&va, va_dataprotect_class, 2);
        assert(!oneios_dpclass_take(&data, &va, &class) && VATTR_IS_ACTIVE(&va, va_dataprotect_class));
    } else {               /* a keep that fails is said, at most 8 times */
        file.setattr_error = 45;
        for (int i = 0; i < 10; i++) oneios_dpclass_keep(&file, 2, NULL);
        int lines = 0;
        for (const char *p = out; (p = strstr(p, "not kept on a new file of assetsd[324]: errno 45")); p++) lines++;
        assert(lines == 8 && file.kept == 0);
    }
    return 0;
}
C
"${CC:-cc}" -std=gnu11 -Wall -Wextra -Werror -Wno-unused-function -I"$t" "$t/check.c" -o "$t/check"
for c in 0 1 2 3; do "$t/check" "$c"; done
echo "hosted 0139: a class asked at creation on the unencrypted Data volume is kept as 0022's attribute, not sent to APFS; opt-out"
