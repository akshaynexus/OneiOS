# oneios_xhmap: one VMA per iOS task

A Linux kernel module for the phone's own kernel (Galaxy S25 Ultra, SM-S938B, kernel build `S938BXXUCDZIF`, Linux
6.6.127 GKI android15-6.6). Source: `xhmap.c` (GPL-2.0 OR MIT). Built and booted: built, not booted yet.

## Why

Each page XNU maps for an iOS task was an `mmap` of one 16 KiB page of the guest RAM memfd in the task's Linux process
(`task_map`, docs/booter.md 2.6). Two maps merge into one VMA only when they are next to each other in the address and
in the memfd, which the guest's free pages seldom are: about one VMA per map, ~8,000 per task, about 950 MiB of
`vm_area_struct` slab for a session's tasks (docs/booter.md 2.2, "The VMAs themselves"). The trim gives back an idle
task's, but not a busy one's.

## What it does

- `/proc/oneios_xhmap` (root, 0600). xnuhost opens it and binds the RAM memfd to it (`XH_BIND`).
- Each task's stub maps the file once, `MAP_SHARED`, over its whole iOS range `[XS_XHMAP_LO, base)` (64 KiB up to the
  stub region): one `VM_PFNMAP` VMA, which cannot be split, moved, copied into a child or made executable as a whole.
- A map (`XH_MAP`) clears the range's page table entries and puts each 4 KiB page of the memfd in with the order's
  protection (`vmf_insert_pfn_prot`); the module takes a reference on each memfd page the first time it maps it and
  keeps it until the session ends. An executable page gets the cache maintenance `set_pte_at` gives a normal page
  (once a folio, `PG_dcache_clean`). An unmap or a protect (`XH_ZAP`) clears the entries: what the task touches
  again faults and XNU fills it again, as after the trim. All under the task's `mmap_lock`, written: one order at a
  time, as mmap had them.
- A touch where no entry is gives SIGSEGV with the hardware's syndrome, as a hole in the address space did before.
- A protect to read-only (`XH_ZAP` carrying a protection with read and not write: the guest kernel's 0149,
  `oneios-protect-keep-read=1`) puts the range's present entries back with that protection instead of clearing them
  (`xh_keep`: 64 pages a batch, the pfns read with `follow_pte`, the batch cleared, each put in again), so the pages
  stay mapped for reading. Any other protect clears the entries as before; an older module clears them too (the flush:
  safe with a new kernel). Built 2026-12-13 as `out/xhmap-keep1/oneios_xhmap.ko`; not booted.
- `XH_STATS`: pages held, maps, zaps, live VMAs, failed orders (xnuhost's `xhmap:` line every 60 s with the tasks').
- `/proc/PID/mem` reads the VMA through the module (`access`): `get_user_pages` cannot read a `VM_PFNMAP` VMA, so
  xnuhost's task reads (`log stacks`' return addresses, `vm_rw`) fall back to it when `process_vm_readv` says EFAULT.
- No user memory is read or written by the ioctls: every argument is in the ioctl's two registers
  (`runtime/abi/src/stub.rs` `xhmap_cmd`, `xhmap_arg`, kept in step with `xhmap.c`).

The stub's seccomp filter lets it mmap and ioctl only this one file besides the two memfds (`task.rs` `filter`).

## The switch

`xhmap=off|auto|tasks` (docs/switches.md). `auto` on the S25 Ultra row; off everywhere else. With `auto`, xnuhost loads
`<runtime>/lib/oneios_xhmap.ko` with `finit_module` at the start (unless `/proc/oneios_xhmap` is there already),
opens and binds it, and logs one line:

    xhmap: on: oneios_xhmap loaded from /data/runtime/lib/oneios_xhmap.ko, the guest RAM memfd bound to /proc/oneios_xhmap: one VMA per task for its maps (rollback: xhmap=off)

Anything that stops it (no module file, the kernel refusing it, `ram-giveback=1`, `non-pac-emu` active) leaves the
session mapping as before, with `xhmap: off (WHY); each map is an mmap, as before`. A task whose stub cannot map the
file maps as before by itself. The return (`oneios_return.sh`, after Gate A) unloads it (`xhmap: oneios_xhmap
unloaded`). Rollback: `oneios-tool phone conf set xhmap=off`.

xnuhost's own kernel range (2026-12-11; built and host-tested, not booted): with `auto`, xnuhost also maps the
module's file once over the guest kernel's address range in its own process (`mem::kva_xhmap`), and the kernel pmap's
maps and unmaps there become `XH_MAP`/`XH_ZAP` ioctls instead of an mmap each (zm118: 51 us a kernel map under the
guest's global TLB lock, about 100,000 VMAs in xnuhost). The module is unchanged; its `maps`, `zaps` and `VMAs`
counters now include xnuhost's own. One line at the start:

    xhmap: the kernel's range 0x2200000000..0x3c00000000 is one VMA of the module: each kernel map and unmap writes its page table entries (rollback: xhmap=tasks)

or `xhmap: the kernel's range: an mmap a map, as before (WHY)` (`xhmap=tasks`, the RAM memfd grown after the bind,
host pages other than 4 KiB, the mmap of the file refused). `xhmap=tasks` keeps only the tasks' maps on the module.

Requirements of the module: `ram-giveback=0` (it holds every page it maps), unsigned modules allowed (MODULE_SIG
without MODULE_SIG_FORCE; the phone's `modules_disabled` 0), only symbols GKI leaves to unsigned modules
(`gki_module_unprotected.h`; the build checks), the kernel build's exact CRCs (`kabi/S938BXXUCDZIF.txt`).

## Building

    oneios-tool build xhmap [--kheaders KHEADERS.ko] [--kabi FILE] [OUT]

Default `OUT` `out/xhmap`, default headers `out/xhmap/kheaders.ko`: the phone's own kernel headers, the tarball inside
its `kheaders.ko` (read-only from the phone: `adb exec-out su -c 'cat $(ls /system_dlkm/lib/modules/kheaders.ko /vendor_dlkm/lib/modules/kheaders.ko 2>/dev/null | head -n 1)' >
out/xhmap/kheaders.ko`; there is no `oneios-tool phone` command for it yet). The build unpacks them, compiles
`xhmap.c` with Kbuild's arm64 flags for this kernel (kCFI, x18 kept, pac-ret; LLVM from `LLVM_BIN`, the NDK or PATH),
writes the `mod.c` modpost would (vermagic, `__this_module`, `__versions` from the kabi file whose vermagic is the
headers' kernel), links with the arm64 module linker script and checks the result. `oneios-tool build all` builds it
when `out/xhmap/kheaders.ko` is there (`--no-xhmap` leaves it out).

A new kernel build of the phone needs its own kabi file: its vermagic (`modinfo` of any vendor module) and each
symbol's CRC (from the vendor modules' `__versions`, or from the kernel image's `__kcrctab` at the index of the
symbol's `__ksymtab` entry). The build names any symbol that has none.

## Not in the runtime package

`oneios-tool build package` refuses `*.ko` (a Linux kernel module is GPL-bound; the runtime package is MIT). The module
is staged beside a test runtime by hand (`runtime/lib/oneios_xhmap.ko` in the stage dir, with an entry in its
`runtime.json` `files`: `phone stage runtime-asis` copies only the files listed there); a release without it runs
with `xhmap: off (...: No such file or directory)`. Shipping it in releases is the owner's decision.
