#!/bin/sh
# Hosted 0138 (the return saves the Data store): the patch's own code, compiled on the host with stubs for the kernel's
# calls. Checks: the logd wait ends when the signalled pids are gone (launchd's new logd is not waited for) or at 2 s,
# every writable mount (and no read-only one) is synced with MNT_WAIT before the halt, the halt is XH_HALT_OFF, a second
# ask starts no second thread, and oneios-return-sync=0 keeps 0106 alone (no thread, no halt). Run by kernel/tests/host.sh.
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
patch="$ROOT/kernel/patches/oneios-hosted/0138-return-data-sync.patch"
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
# The new text of kern_sig.c from 0138's defines to the end of oneios_power_work (context and added lines).
awk '/^\+#define ONEIOS_POWER_LOGD_MAX/ { on = 1 }
     on && /^[+ ]\/\* Overrides the bridge/ { exit }
     on && /^[+ ]/ { print substr($0, 2) }' "$patch" > "$t/power.inc"
grep -q '^oneios_power_sync_thread' "$t/power.inc" || { echo "return-sync: 0138's code not found in $patch" >&2; exit 1; }
cat > "$t/check.c" <<'C'
#include <assert.h>
#include <setjmp.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <strings.h>

#define __unused __attribute__((unused))
typedef int pid_t_;
#define pid_t pid_t_
typedef struct fake_proc { char p_comm[17]; int pid; int alive_checks; } *proc_t;
typedef struct fake_mount { int rdonly; int synced; int waitfor; } *mount_t;
typedef void *thread_call_t, *thread_call_param_t, *thread_t, *vfs_context_t;
typedef int wait_result_t;
typedef void (*thread_continue_t)(void *, wait_result_t);
#define PROC_NULL ((proc_t)0)
#define THREAD_NULL ((thread_t)0)
#define PROC_RETURNED 0
#define PROC_ALLPROCLIST 1
#define VFS_RETURNED 0
#define MNT_WAIT 1
#define KERN_SUCCESS 0
#define SIGTERM 15
#define NSEC_PER_MSEC 1000000ull

static struct fake_proc procs[4];
static int nprocs, signalled, never_end, return_sync = 1, threads, halted = -1, halt_count;
static struct fake_mount mounts[3];
static uint64_t now_ns;
static char out[2048];
static jmp_buf halt_jump;

static int printf_(const char *f, ...) {
    va_list a; va_start(a, f);
    size_t n = strlen(out);
    vsnprintf(out + n, sizeof(out) - n, f, a);
    va_end(a);
    return 0;
}
#define printf printf_
static void psignal(proc_t p, int sig) { assert(sig == SIGTERM); (void)p; signalled++; }
static int proc_pid(proc_t p) { return p->pid; }
static int proc_iterate(int flags, int (*cb)(proc_t, void *), void *arg, void *f, void *fa) {
    (void)flags; (void)f; (void)fa;
    for (int i = 0; i < nprocs; i++) cb(&procs[i], arg);
    return 0;
}
static proc_t proc_find(int pid) {
    for (int i = 0; i < nprocs; i++)
        if (procs[i].pid == pid) {
            if (never_end || procs[i].alive_checks-- > 0) return &procs[i];
            return PROC_NULL;
        }
    return PROC_NULL;
}
static void proc_rele(proc_t p) { (void)p; }
static int vfs_isrdonly(mount_t mp) { return mp->rdonly; }
static vfs_context_t vfs_context_kernel(void) { return 0; }
static int VFS_SYNC(mount_t mp, int waitfor, vfs_context_t c) {
    (void)c; assert(halted < 0); mp->synced++; mp->waitfor = waitfor; return 0;
}
static int vfs_iterate(int flags, int (*cb)(mount_t, void *), void *arg) {
    (void)flags;
    for (int i = 0; i < 3; i++) cb(&mounts[i], arg);
    return 0;
}
static uint64_t mach_absolute_time(void) { return now_ns; }
static void absolutetime_to_nanoseconds(uint64_t t, uint64_t *ns) { *ns = t; }
static int PE_parse_boot_argn(const char *name, void *v, int size) {
    assert(!strcmp(name, "oneios-return-sync") && size == 4);
    *(uint32_t *)v = (uint32_t)return_sync;
    return 1;
}
static void hosted_halt(uint32_t reason, uint32_t code) {
    halted = (int)reason; halt_count++; (void)code; longjmp(halt_jump, 1);
}
static void delay_(int usec) { now_ns += (uint64_t)usec * 1000; }
#define delay delay_
static int kernel_thread_start(thread_continue_t fn, void *arg, thread_t *t) {
    threads++; *t = (thread_t)1;
    if (!setjmp(halt_jump)) fn(arg, 0);
    return KERN_SUCCESS;
}
static void thread_deallocate(thread_t t) { (void)t; }

#include "power.inc"

static void setup(int logd, int checks) {
    nprocs = 0;
    const char *names[] = { "launchd", "logd", "logd", "Camera" };
    for (int i = 0; i < 4; i++) {
        if (!strcmp(names[i], "logd") && logd-- <= 0) continue;
        strcpy(procs[nprocs].p_comm, names[i]);
        procs[nprocs].pid = 100 + i;
        procs[nprocs].alive_checks = checks;
        nprocs++;
    }
    mounts[0] = (struct fake_mount){ .rdonly = 1 };   /* the verified root */
    mounts[1] = (struct fake_mount){ 0 };             /* Data */
    mounts[2] = (struct fake_mount){ 0 };             /* xarts or another writable volume */
}

int main(int argc, char **argv) {
    int c = argc > 1 ? argv[1][0] - '0' : 0;
    if (c == 0) {          /* two logd, gone after 3 looks: waited, synced, halted with XH_HALT_OFF */
        setup(2, 3);
        oneios_power_work(0, 0);
        assert(signalled == 2 && threads == 1 && halted == 0 && halt_count == 1);
        assert(mounts[0].synced == 0 && mounts[1].synced == 1 && mounts[1].waitfor == MNT_WAIT && mounts[2].synced == 1);
        assert(strstr(out, "return asked: SIGTERM to logd (2 process(es))"));
        assert(strstr(out, "logd ended in 60 ms (2 of 2)"));
        assert(strstr(out, "the Data store synced: 2 writable mounts in 0 ms; halting the guest"));
        oneios_power_work(0, 0);   /* a second ask: no second thread, no second halt */
        assert(threads == 1 && halt_count == 1);
    } else if (c == 1) {   /* logd never ends: 2 s at most, then the sync all the same */
        setup(1, 0);
        never_end = 1;
        oneios_power_work(0, 0);
        assert(halted == 0 && mounts[1].synced == 1);
        assert(strstr(out, "logd still running after 2000 ms (0 of 1)"));
    } else if (c == 2) {   /* oneios-return-sync=0: 0106 alone */
        setup(1, 0);
        return_sync = 0;
        oneios_power_work(0, 0);
        assert(signalled == 1 && threads == 0 && halted < 0 && mounts[1].synced == 0);
    } else {               /* no logd: nothing to wait for */
        setup(0, 0);
        oneios_power_work(0, 0);
        assert(strstr(out, "logd ended in 0 ms (0 of 0)") && halted == 0);
    }
    return 0;
}
C
"${CC:-cc}" -std=gnu11 -Wall -Wextra -Werror -Wno-unused-function -Wno-unused-variable -I"$t" "$t/check.c" -o "$t/check"
for c in 0 1 2 3; do "$t/check" "$c"; done
echo "hosted 0138: logd waited for (bounded), every writable mount synced with MNT_WAIT before the XH_HALT_OFF halt, one thread, opt-out"
