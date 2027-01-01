# Early boot and machine layer

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

- [November 2026 build record](#november-2026-build-record)
- [What the patch does (files, functions)](#what-the-patch-does-files-functions)
- [iOS 16.5 userland on the Galaxy A56 (port-a56, 2026-11-21; docs/a56.md)](#ios-165-userland-on-the-galaxy-a56-port-a56-2026-11-21-docsa56md)

## November 2026 build record

These commands reproduce an earlier build layout. For current work use the [kernel guide](../../../docs/build/kernel.md).

```sh
scripts/bg.sh kernel-hosted env HOSTED_OUT=lead kernel/build-hosted.sh     # -> out/kernel/current-hosted/xnu.macho
```

Linux (stock clang and xnu-linux-toolchain) or macOS (Xcode's clang and iphoneos SDK; `ALLOW_XCODE=1` for an Xcode
other than the pin): [kernel/README.md](../../README.md) "Build", [docs/building.md](../../../docs/building.md) 2.

`build-hosted.sh` does not touch the VM kernel's build: own output root (`out/kernel-hosted`), own copy of
`kernel/device` (as committed) with `series` of this directory added to the board's patch series, defconfig
`kernel/device/configs/oneios_hosted_defconfig` (`CONFIG_XNU_HOSTED=y`, which reaches C and assembly as
`-DXNU_HOSTED=1` through `makedefs/MakeInc.def`). Every change in the patch is under `#if XNU_HOSTED`, but the
patch has **not** been built with the flag off: it is not in the board's series, so `kernel/build-linux.sh` is
unchanged.

The kernel needs the `kernel_map` / `kernel_unmap` host calls and `xh_info.kva_base/kva_size`, which the booter
landed in `runtime/xnuhost` (commit `bbe3bcc`). `hostcall.h` in the patch is my copy from before that: the same
structures, older comments; replace it with the booter's when the patch is next regenerated. Run (STAGE from
`runtime/build.sh STAGE`; checked with the committed xnuhost and a kernel built from scratch by `build-hosted.sh`):

```sh
qemu-aarch64 -cpu cortex-a710 STAGE/bin/xnuhost --mode bench --image IMG --kernel out/kernel/current-hosted/xnu.macho \
  --data DATA --cpus 1 --ram 1G --display none --no-input --no-tasks --width 64 --height 64 \
  --boot-args "debug=0x14e serial=3 -v kt_fixed_zones=120 -no_slto_panic ml-timeout-lock-panic-scale=40 tlto_us=0 \
armcpu-self-ipi=1 armcpu-spi-ipi=1 use_contiguous_hint=0 interrupt-masked-debug-mode=0 sched_preemption_disable_debug_mode=0 wdt=-1"
```

`-cpu cortex-a710`, not qemu's default `max`: `max` has a 512-byte `DC ZVA` block and XNU's `bzero` assumes
the 64 bytes every Arm core (and the S24 Ultra's) has; with `max` the first large `bzero` wipes its own stack.

## How far it boots (qemu-aarch64 -cpu cortex-a710, 8 vCPUs, 4 GiB, `kernel.kc`, the real image set)

The S24 Ultra [24C69 Home Screen result](../../../docs/native-runtime.md#staged-native-273-upgrade)
on 2026-12-16 used native iKernel. The hosted XNU kernel, image profile
and boot results in this section are unchanged.

The [Mi A3 24C69 boot](../../../docs/laurel-sprout.md) also used native iKernel on
a flashed Treble GSI. On 2026-12-21 the owner confirmed the Lock Screen and
swiped through to the Home Screen using the uncompressed Turnip preset.

Seen on 2026-11-11 with series 0001-0015 and a collection from `kernel/prelink` (277 original kernel functions still
on the panic stub). In order, with the console in xnuhost's log:

1. `arm_init` to `kernel_bootstrap_thread`, corecrypto's POST (the sealed kernel), IOKit, 8 CPUs through PSCI.
2. The collection's kexts: AppleImage4 (with the software IOAESAccelerator of 0008), AMFI, Seatbelt, the trust caches,
   APFS; the root mount from xnuhost's verified disks; `bsd_init` complete; the SystemCryptex mount.
3. The Data volume's first start (0004): `/sbin/newfs_apfs` runs as pid 2. It is the first user process of the boot,
   so its dyld registers the signature of every shared cache file and `cs_native4k_prepare` reads and hashes all of
   them (5.8 GiB; 0014 does it on 8 threads: about 3 minutes here). The cache maps and slides (0013: 8 GiB region).
   (Since 2026-11-24 it runs as `newfs_apfs -e -x -v Data`, and again without `-x` when it exits 64, usage: iOS 16.5's
   `newfs_apfs` (20F66, the Galaxy A56, issue 73) has no `-x`, and the first A56 boot of our image panicked with
   `newfs_apfs failed: wait status 0x4000`, then `offline scratch Data mount failed: 5`.)
   Then `OneiOS Data: /dev/disk8s3 on /dev/disk4 (new)`, the mount, `seed verified: 6024 files (1216961847 bytes),
   14813 folders` (61 s). On a second start of the same store the volume is mounted as it is and launchd is the
   process that pays for the hashing.
4. `/sbin/launchd`: `hello, launchd`, every early boot task (fsck, mount-phase-1/2, data-protection, keybag,
   usermanagerd, MobileAssetEarlyBootTask, the user-space FIPS POST: all tests PASSED, tzinit, launchd_cache_loader,
   ...), `Early boot complete. Continuing system boot.`, then the daemons: about 125 processes in 5 minutes.
5. `SpringBoard` is started and exits with signal 5 each time (7 times in that run); `liveactivitiesd` traps (`brk`).

What that run showed is wrong or missing (none of it fixed yet unless a later line says so):

- `hosted: kernel fault inside the fault handler` ended the run during a daemon's copyout of the loaded-kext list.
  Fixed by 0015 (the count was per CPU; the handler sleeps).
- No IOMobileFramebuffer and no digitizer in the guest: only the 2D virtio-gpu console. backboardd cannot bring up
  a display, which is the likely reason SpringBoard does not stay (not proven: no user-space log was read yet).
- `MKB_INIT: FATAL KEYBAG ERROR: failed to load system bag` and launchd's `failed to find AppleKeyStore service`:
  UniXNU's AppleKeyStoreState stand-in is not built for this kernel. Fixed by 0022 (section below): the keybag
  boot task ends with `DONE MKB_INIT`.
- `Text page corruption detected for pid N` (3 processes), one `dyld` assertion (`!sMemoryManagerInitialized`), one
  `xpcproxy` fatal exception: user pages that fail their code-signature check or change under a process.
  **Fixed by 0025 and a change in xnuhost's task layer** (`0025-README.md`): two iOS processes could get one
  Linux process (task creation raced between vCPUs), xnuhost's waits ended early, and the host's text fixup made a
  page fail its hash the second time it was validated. With them: 14 minutes past "Early boot complete", 129
  processes, none of these lines.
- mount-phase-2: `failed to create overprovisioning volume` (ignored by the task); `DT_get_fstab_entries: failed to
  get filesystem entry at: /filesystems/fstab`.
- `OneiOS launch policy: no /private/var/oneios/bin/oneios-init in this seed: no service manager`.

- Later runs: `Debugger synch pending on cpu 0` at the first stackshot (fixed by 0017); once,
  `hosted: thread_create in task 85 failed (-110)` and a panic in `hosted_user.c:383` (xnuhost's wait counted
  interrupted futex calls, not time: fixed with 0025's commit).
- Why SpringBoard exits: `+[FBDisplayManager sharedInstance]` traps in FrontBoardServices (no main display), and
  chronod aborts in QuartzCore's `query_displays`: backboardd offers no display. The display stand-in is the board's
  Q4a.
- With the display (0020 and `display/`, its README): the framebuffer starts about ten seconds into the boot
  (`oneios-display: late probe: stage 10`), the console reaches `display.sock` through the guest's virtio scanout,
  and thermalmonitord, backboardd and MobileGestaltHelper open the framebuffer (`status 0`). No swap yet: in the
  one run that got there backboardd died 4.5 minutes later in `_pthread_wqthread_setup` (a new workqueue thread's
  first system call returned -1) and the kernel then stopped with `Console I/O from interrupt-disabled context`
  from a `printf` in `hosted_user_loop` (seen twice; the printf is fixed by 0023). The system call is 372,
  `thread_selfid`, which cannot fail in the kernel: the -1 is what the host returns for a `svc` it executes
  itself, so that thread's `svc` was not trapped, or it ran in another process's memory. Both ways are closed by
  0025 and its xnuhost change; in the first long run with them backboardd was still alive 7 minutes after it
  opened the framebuffer. Whether it then swaps is not known (no user-space log read).

- Touch and buttons (`hid/`, section below): the guest has a Digitizer / Touch Screen service and a buttons service;
  backboardd opens both and gets their events queued. No frame yet, so nothing can be seen to react.
- With series 0001-0025 (the display 0020, the key store 0022, 0023, the task layer's fixes with 0025) and a
  collection with 214 originals on the stub: a 1000 s run ends at its time limit with no panic; 123 services
  spawned, about 190 processes, `backboardd` and `SpringBoard` alive to the end, only `chronod` dead (abort in
  QuartzCore's `query_displays`, 40 s after backboardd opened the framebuffer). `display.sock` shows one flat colour,
  about two flushes a second; no swap from backboardd, no `session/ready`.

- **The first phone boot (S24 Ultra, 2026-11-11)** got through the kernel, the root mount, the cryptexes, the
  shared cache's hashing (5791 MiB in 23 s), 8 CPUs, the GPU, the HID devices, and stopped at the first user
  process: `newfs_apfs failed: wait status 0xb`, `panic: offline scratch Data mount failed: 5`. With
  `sheng-exc-name=newfs_apfs` in `IMAGE/xnuhost.conf`: a permission fault at `0x81f8d4ed30` in libobjc's
  `realizeClassWithoutSwift` (from `map_images`), which takes a class's signed isa with a constant mask (`and x0,
  x8, #0x7fffffffff8`). The phone's Linux has 39-bit user addresses, so the CPU's authentication code starts at
  bit 39 and four bits of it survive that mask; under qemu-user (48 bits) and on an iPhone (47) none does. **0027**:
  on a host narrower than 47 bits iOS user space runs without pointer authentication (`arm_user_jop_disabled()`
  is true: the kernel signs nothing for user space; every task thread runs with its keys off through
  `PR_PAC_SET_ENABLED_KEYS`). Built and booted on the PC, where it changes nothing (47 bits); **not yet run on the
  phone**, and the PC cannot run the keys-off mode (qemu-user has no such prctl).

Not reached: a swap from backboardd, a frame from SpringBoard, `session/ready`. Nothing here has run on the phone.

## What the patch does (files, functions)

New, `osfmk/arm64/hosted/`:

| File | What |
|---|---|
| `hostcall.h` | xnuhost's ABI header plus the proposed `kernel_map`, `kernel_unmap`, `kva_base/kva_size` |
| `hosted.h` | the conventions: `x18` = `struct xh_cpu *` of the vCPU, `TPIDR_EL0` = current thread, the interrupt mask as single loads and stores through `x18`, `HOSTED_FN`/`hosted_hc` for calling the vector's unsigned addresses from arm64e code |
| `hosted_asm.s` | `hosted_start` (entry: x0 boot_args, x1 vector, x2 vCPU), `hosted_cpu_start`, `hosted_hc`, the upcall entries, `hosted_call_on_stack` |
| `hosted_machine.c` | `hosted_init` (facts, upcalls), console (`hosted_console_putc`), `hosted_panic`, `hosted_irq_upcall` / `hosted_irq_poll` / `hosted_interrupt` (what `fleh_irq` and `return_to_kernel` are), `hosted_exception_upcall` (kernel faults: software-TLB fill, else `sleh_synchronous` on a synthesized `arm_context_t`), `hosted_cpu_idle`, `hosted_io_map`, `hosted_text_fixup` |
| `hosted_pmap.h` | included at the end of `pmap.c`: the host mapping as the pmap's TLB. `hosted_walk`, `hosted_kernel_fill` / `hosted_kernel_enter` (kernel_map), `hosted_user_fill` (task_map), `hosted_tlb_flush_region` / `hosted_tlb_flush_pmap` (kernel_unmap, task_unmap, nested pmaps), `hosted_pmap_task` / `hosted_pmap_destroy` (task_create, task_destroy), `hosted_copy_user_pages` (copyio through the window), `hosted_mmu_kvtop` |

Changed (all `#if XNU_HOSTED`):

- `start.s` `_start` -> `hosted_start`; `arm_init.c`: `hosted_apply_chained_fixups`, load-command slide, no TCR,
  scheduling-hygiene timeouts off.
- `mach/arm/vm_param.h`: `VM_MIN_KERNEL_ADDRESS` `0x2000000000`, `VM_MAX_KERNEL_ADDRESS` `0x3bffffffff` (XNU's
  -128..-16 GiB layout modulo 2^38, so the T1SZ = 26 table indices are unchanged), pointer strip for low
  addresses. `arm_vm_init.c`: the window is image and physical aperture at once (`physmap_base = gVirtBase`),
  `dynamic_memory_begin = xh_info.kva_base`, no low-globals alias. `pmap.c`: kernel pmap bounds, flush entry
  points, eager kernel mapping in `pmap_enter_options_addr`, no TTBR switch; `pmap.h`: `hosted_task`,
  `hosted_seq`. `tlb.h`: no `tlbi`. `io_map.c`: `ml_io_map` through the `io_map` host call.
- Low kernel addresses: `pmap_data.h` (`PVH_POINTER_BITS`), `zalloc.c` (`zone_pva_t` page bit),
  `mach/vm_param.h` (`vm_unpack_pointer`), `smr_hash.h`.
- Interrupt mask and current thread: `cpu_data.h`, `asm.h` (`TPIDR_EL1` -> `TPIDR_EL0` in assembly),
  `machine_routines_common.c` (`ml_set_interrupts_enabled_with_debug`), `machine_routines.c`,
  `preemption_disable.c`, `pmap_internal.h`, `cpu.c` (idle through `cpu_idle`), `cswitch.s`
  (`set_thread_registers`, no EL1 PSTATE fields), `machine_routines_asm.s` (`mmu_kvtop`, `set_mmu_ttb`,
  `set_tcr`, `ml_pac_safe_interrupts_*`, `CHECK_THREAD_STATE_INTERRUPTS`).
- `pe_serial.c`: the host console; `debug.c`: `panic` -> xnuhost's log and `halt(XH_HALT_PANIC)`.
- `kalloc.c`: a kernel with no fixed or variable type views (stock clang, no kext) no longer asserts.

## iOS 16.5 userland on the Galaxy A56 (port-a56, 2026-11-21; docs/a56.md)

Not built or run here — host-tested only (the series resolves, the staged and golden tests pass). The fork
(`Musicalista/OneiOS-A56`) booted 20F66 to the lock screen on the A56 with these, on this XNU pin; 27 on the
S24 Ultra takes none of the new paths by default (since the 0068 fix of 2026-11-21; before it, 0068 broke every iOS 27
boot: below).

- `0068-hosted-ios16-registered-ports.patch` (`hosted_task_ios16.defs`, `osfmk/mach/Makefile`, `osfmk/conf/files`,
  `ipc_kobject.c`, `ipc_tt.c`): the 16.5 Mach user ABI carries the registered ports in one OOL descriptor; compat
  shims translate to the 3-port kernel RPCs. **Opt-in since 2026-11-21: `oneios-legacy-registered-ports=1`**
  (roottweak writes it for a 20F66 image). As ported it changed `task.defs`' kernel server form, and the 16.5
  routines are the same mig ids (3403, 3404) as 27's `_kernelrpc_mach_ports_register3`/`lookup3`: iOS 27's launchd
  got an OOL reply, `mach_ports_lookup() failed: -300` (MIG_TYPE_ERROR), and the boot ended with the panic
  `initproc exited` (PC boot, 2026-11-21, 184 s in; every kernel built from `main` after the A56 merge `b2fa083`).
  Now `task.defs` is stock, the 16.5 form is its own MIG file (`hosted_task_ios16_server.c`), and `mig_init` swaps
  its two stubs into the dispatch table only with the boot argument (it logs `hosted: mig ids 3403-3404 answer in
  the iOS 16 registered-ports form`).
- `0077-hosted-ios16-bootstrap-replies.patch` (`ipc_policy.c`): `oneios-legacy-bootstrap-replies=1` accepts
  ordinary MIG reply ports at the bootstrap port; default 0 keeps the 27 defense.
- `0072-iomfb-ios16-swap-record.patch` (`IOUserClient.cpp`): rewrites 20F66's 0x46c swap record, 1-scalar
  frame info, 0xa68 surface infos and 0x18 limits into 24A446's shapes and back. Default on but
  size-triggered, so inert for 27 clients. `oneios-iomfb-swap16=0` turns it off.
- `0073-mac-exec-label-report.patch` (`mac_vfs.c`): logs which MAC policy refuses `mac_cred_label_update_execve`
  (at most 200 lines); `oneios-mac-exec-skip=NAME,...` ignores a Sandbox refusal for named executables.
- `0074-hosted-shared-cache-volume.patch` (`vm_unix.c`): the shared-cache volume check passes when the SystemOS
  union sits above the verified OS mount.
- `0004` gains `oneios_hosted_amdgpu_probe` (`oneios-amdgpu-probe=1` only); `0029` logs scalar/struct sizes.
  `ONEIOS_CRYPTO=original` (`kernel/build-hosted.sh`, `optional/original-corecrypto-only.patch`,
  `kernel/patches/unixnu/0003`) links no source corecrypto; default `source`. The owner's licence call stands
  (kernel/README.md "Releases and licences").
