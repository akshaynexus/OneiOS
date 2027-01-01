# Early system services and CPU patches

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

- [0034-syscall-failures.patch and 0035-staged-apps-on.patch (lead, 2026-11-11)](#0034-syscall-failurespatch-and-0035-staged-apps-onpatch-lead-2026-11-11)
- [0036-icon-store-generation.patch and 0037-lsd-first-boot.patch (lead, 2026-11-11)](#0036-icon-store-generationpatch-and-0037-lsd-first-bootpatch-lead-2026-11-11)
- [0040-0043: the CPU path's kernel side (perf, 2026-11-12)](#0040-0043-the-cpu-paths-kernel-side-perf-2026-11-12)
- [0045-0046: the TLB lock per task, the shared-region fan-out, fault-around (perf, 2026-11-12)](#0045-0046-the-tlb-lock-per-task-the-shared-region-fan-out-fault-around-perf-2026-11-12)
- [0050-0051: fault-around once per window, kernel_task's CPU (perf, 2026-11-12)](#0050-0051-fault-around-once-per-window-kernel_tasks-cpu-perf-2026-11-12)
- [0039-gpu-client-list-and-texts.patch (gpu, 2026-11-12)](#0039-gpu-client-list-and-textspatch-gpu-2026-11-12)
- [0038-proc-pid-declared.patch (mac-kernel, 2026-11-12)](#0038-proc-pid-declaredpatch-mac-kernel-2026-11-12)
- [0032-app-cryptex-authenticated.patch (amfi, 2026-11-11)](#0032-app-cryptex-authenticatedpatch-amfi-2026-11-11)
- [0047-systemos-authenticated.patch and 0048-feature-flags-off.patch (crashes, 2026-11-12)](#0047-systemos-authenticatedpatch-and-0048-feature-flags-offpatch-crashes-2026-11-12)
- [Written and never run](#written-and-never-run)
- [Not written (what remains before launchd)](#not-written-what-remains-before-launchd)
- [Requests to the booter (also on the board)](#requests-to-the-booter-also-on-the-board)

## 0034-syscall-failures.patch and 0035-staged-apps-on.patch (lead, 2026-11-11)

Found on the phone: SpringBoard reached the Home Screen with an empty Dock and no icon, the App Library was empty,
and on unlock SpringBoard died in an assertion of FrontBoardServices, `Invalid condition not satisfying:
processIdentity` (`+[FBSSceneClientIdentity identityForProcessIdentity:]` with nil, called from SpringBoard's scene
request for Spotlight while the lock screen's views appeared: named with `scripts/debug/dsc.py` (now `oneios-tool sym`) from the `sheng-exc`
backtrace).

- **0035.** The removable system apps (Camera, Photos, Safari, Messages, Weather, ...: 52 bundles) are not in the
  sealed `/Applications`. They ship in the OS volume's `/private/var/staged_system_apps`, and a restore's data
  migration installs them. The Data seed marks that migration done and carries no copy; UniXNU's kernel shows the
  folder over `/Applications` as a read-only union (`native_staged_apps_union`, bindfs, before Data covers
  `/private/var`), but only with `owner-staged-apps=1`, which its boards pass and xnuhost does not. Under
  `XNU_HOSTED` it is now on unless `owner-staged-apps=0`, and says how far it got:
  `oneios-apps: /private/var/staged_system_apps shown over /Applications: stage 5 of 5, status 0`.
  The LaunchServices database is already dropped at every boot (`native_ls_store_drop`, since 0031 made the addon
  path run), so lsd registers what the view shows.
  **Not shown by this:** why Settings, Phone and the other apps of the sealed `/Applications` were missing too
  (UniXNU's note for the same state is "the Home Screen showed Settings alone"), and whether the assertion goes
  with the apps there. Built; not run.
- **0034**, a debugging aid, off without its argument: `oneios-sysfail=NAME[,NAME...]` (`*`: every process) prints
  failed file system, MAC policy and code-signing calls for those processes. A file failure includes the path, as
  in `oneios-sysfail: installd[99] mkdir(/private/var/installd/Library) -> errno 13`. A failed `__mac_syscall`
  logs `oneios-errno: NAME[pid] __mac_syscall("POLICY", CALL) errno E` and uses `?` if the bounded policy-name
  copy fails. A code-signing failure includes the operation and buffer size, as in
  `oneios-errno: NAME[pid] csops_audittoken(ops OP, size BYTES) errno E`. The size helps identify the first,
  short-buffer query in a two-call sequence.
  `ENOENT` is left out unless `oneios-sysfail-enoent=1`. These lines share the `oneios-sysfail-max` budget (800).
  Argument decoding and the policy-name copy run after the process filter and budget check.
- **0034, `oneios-errno-summary=1`** (2026-11-29, ported from `YMGPwcca/OneiOS` `3b2406bf`/`43676bb5`; off by default,
  a `TUNABLE` read before anything else in the hook): every BSD call of every process that returns an errno, the ones
  without a path and `ENOSYS` too, counted by pid, call number and errno in a fixed table (1024 keys, 8 probes; no
  allocation, no user memory read, the result untouched). A line at a key's 64th, 128th, 256th, ... failure, and at an
  `ENOSYS` key's first; at most 512 a boot: `oneios-errno: cfprefsd[57] bsd 338 errno 2 count 4096`. A key with no slot
  is counted (`oneios-errno: overflow count N`, at powers of two). With `oneios-cpu-diag=1` and `oneios-perf`, 0114's
  report adds `oneios-errno: window: N failed BSD calls, M with no slot`. Off, the cost is one load and a branch per
  call. Host-tested (`kernel/tests/host.sh` checks the default and that the hook's gate comes first); not booted.

## 0036-icon-store-generation.patch and 0037-lsd-first-boot.patch (lead, 2026-11-11)

- **0036.** iconservicesagent keeps the icons it drew in
  `.../systemgroup.com.apple.lsd.iconscache/Library/Caches/com.apple.IconsCache/<UUID>/*.isdata`, keyed by build and
  language only: an icon drawn while its GPU open was refused (before 0033) or while no app was registered (before
  0035) stays blank. After iOSPlus10's `userland/metal/plugin/icon_store_rule.h`: a stamp `.oneios-generation-N` in
  that folder; when it is not `ONEIOS_ICON_GENERATION` (1) or `oneios-icons-generation=N`, every `.isdata` goes
  before launchd and the stamp is written. Raise the number only when what draws icons changes: redrawing some 500
  icons costs minutes. A store that does not exist yet is left alone. Console: `oneios-icons: the drawn-icon store
  had another generation: N icons removed, now generation 1`, then `... has generation 1: kept` on later boots.
- **0037.** lsd drops the apps of every volume but the system's own the first time it starts after a boot
  (`_LSServerCleanEphemeralMobileContainersForFirstBoot`), unless the POSIX semaphore `com.apple.lsd.firstboot`
  exists. The staged-apps view of 0035 is a volume of its own, so from the second boot of a Data store on its apps
  would be gone. The semaphore is made before launchd (Droid-VM's `DroidVMLaunchPolicy.c`,
  `mark_lsd_first_boot_done`), only while the view is on: `oneios-apps: lsd's first-boot semaphore made (0)`.

Both built; not run.

## 0040-0043: the CPU path's kernel side (perf, 2026-11-12)

- **0040, the idle cache flush off.** `cpu_idle` calls `platform_cache_idle_enter` (this board is not
  `APPLE_ARM64_ARCH_FAMILY`), which flushes L1 by set and way (`FlushPoU_Dcache`). Under xnuhost each `dc cisw` and each
  CLIDR, CSSELR and CCSIDR access is an undefined instruction at EL0 that xnuhost emulates with a signal: 6 traps per
  idle entry with `setway-skip` (1024 without), about 600 idle entries a second on an idle lock screen
  (`docs/hardware.md` 7d). A vCPU is a Linux thread; it never powers a core down, and Linux keeps the caches coherent,
  so the flush had no effect. Now the function is empty under `XNU_HOSTED` (in the built kernel: `bti c; ret`). In the
  phone log, the stop's `emulated: insn` lines should no longer list `0xd5087e42` (`dc cisw`) or the CLIDR/CSSELR/CCSIDR
  reads among the most frequent.
- **0041, `oneios-perf=SECONDS`** (default 30, 0 = off). A kernel thread prints, for each period: user stays, system
  calls by kind (BSD, Mach, platform) with the vCPU time each took (from the trap to the vCPU's next user entry or
  idle: the work up to the return or the block, not the wait), faults filled from the page tables (with the fill's
  time) and faults sent to `vm_fault` (with their time), refills, interrupts of user code, twins made and dropped; the
  pmap's user and kernel maps and unmaps; the TLB lock (`hosted_pmap.h`): times taken, times it was held by another
  CPU, the time spent waiting and held (and their share of one vCPU); copyio copies and faults; the 12 BSD system
  calls and 8 Mach traps with the most calls (`NUMBER CALLS xMEAN_US`; `bsd/kern/syscalls.master` and
  `osfmk/kern/syscall_sw.c` name them; Mach traps are negative). With xnuhost's `perf:` lines (`docs/booter.md`
  2.6a) this says which calls the kernel's share goes to, and whether the one TLB lock is a bottleneck.
- **0042, `oneios-iobusy`** (on unless `oneios-iobusy=0`): at 30, 60, 120, 240 and 480 s after bsd_init (the first
  phone boot printed all five at once: the guest's counter is the host's, which runs since the phone booted), the services
  that keep IOKit busy and have no busy child (`oneios-iobusy: 60 s: busy 1: NAME (class CLASS, id 0x...), inactive 0`)
  and the count. configd's InterfaceNamer waits up to 4 minutes for IOKit to go quiet before it names en0 (261 s
  after the Wi-Fi driver published it in prelink's session 2); these lines name what it waits for. **Read on the PC
  (2026-11-13):** the one busy service is the service root, `oneios,xnuhost (class IOPlatformExpertDevice)`, held by
  `StartIOKitMatching` until driverkitd sends its dexts' personalities (`KextLog: driverkitd is active`). InterfaceNamer
  waits for that only for an interface it does not know; the Wi-Fi nub now reserves en0's unit
  (`network-interface-unit-en`, `net/README.md` "en0's name"), so en0 no longer waits for it.
- **0043, the LaunchServices database is kept when it holds the apps.** The base's `native_ls_store_drop` deleted
  LaunchServices' database at every boot, on purpose (its comment: the staged apps are registered only by a rebuild,
  and a database saved before they were registered kept them out). So lsd registered every app again at every boot:
  6 to 11 minutes on the phone. In the diagnostic boot of 11:53 (kernel.kc 8eff915f) lsd ran from +82 s to +456 s;
  chronod started its own work at +466 s, and SpringBoard's main thread had waited in `kevent_id` under ChronoServices'
  `-[CHSWidgetDescriptorProvider initWithConnection:...]` for a queue whose thread was in a synchronous XPC to chronod
  (`-[CHSChronoServicesConnection _subscribeToExtensions]`), so no touch was handled until then. 0037's semaphore does
  not change that. Now (`oneios-ls-keep=2`, the default) a container's database is kept when its largest file names
  every `NAME.app` entry of `/Applications` (the system's and the staged view's) in its strings (a name ends at
  `.app` and starts after a `/` or a NUL); one that lacks any of them is dropped as before. `oneios-ls-keep=1` keeps
  every one, `0` drops every one. One line per container: `oneios-ls: CONTAINER/FILE: N bytes, names K of M apps of
  /Applications: kept` (or `dropped (...)`). If K stays 0 on a database that does hold the apps, the database does
  not store the names as plain text, and only `oneios-ls-keep=1` keeps it. The scan was tested on the Mac against
  sample bytes (a name across two 1 MiB chunks, `Notes.apps` against `Notes.app`); not on a real database.
- **0044, `oneios-enable-jobs`** (default `com.apple.analyticsd`; `-` for none). Before launchd, each listed job's
  `<true/>` in the Data store's `/private/var/db/com.apple.xpc.launchd/disabled.plist` becomes `<false/>` (enabled),
  and the file is written again (root's, 0644). The image's daemon policy disabled analyticsd (vphone's base27); then
  CoreAnalytics' clients retry each synchronous send with a new connection: in the same boot backboardd spun at 217%
  after a brightness change (`CoreAnalytics::Client::retryXpcMessageHelper_sync` and
  `__kernelrpc_mach_port_construct_trap`) and the brightness never reached the panel. `userland/config/daemons.toml`
  now keeps analyticsd, so a new seed has no such entry; 0044 fixes a Data store made from an older seed without a new
  one. One line per label: `oneios-jobs: com.apple.analyticsd: enabled in disabled.plist (it was disabled)` or `not
  disabled there`. The edit was tested on the Mac on a plistlib file.

Built on the Mac (`HOSTED_OUT=perf`, series through 0044, DEVELOPMENT and the RELEASE reference).

**First phone run** (combined boot of 2026-11-12 12:30, kernel.kc 1e297354, runtime 0.1.10-dev, 30 s windows):
- 0040: done (no idle flush). 0043: `names 52 of 52 apps of /Applications: kept`, lsd no longer rebuilds. 0044:
  `com.apple.analyticsd: enabled in disabled.plist`; analyticsd runs (15-30 % CPU), but backboardd's CoreAnalytics queue
  still loops in `retryXpcMessageHelper_sync` (the thread is runnable in every sample: each send fails at once and is
  sent again). Not solved.
- 0041: 150,000-240,000 system calls and 180,000-520,000 faults per 30 s. The top BSD calls by count: 75 `madvise` (35,000-45,000
  per 30 s, about 120 us each: the most kernel time of any call), 375 `kevent_id`, 368 `workq_kernreturn`, 478
  `bsdthread_ctl`, 153 `pread`, 305 `psynch_cvwait`, 220 `getattrlist` (250-350 us), 381 `__mac_syscall`; the top Mach
  traps: -47 `mach_msg2_trap` (about 90 us), -18 `mach_port_deallocate`, -14 `mach_vm_protect`, -12
  `mach_vm_deallocate` (100-130 us). malloc's `madvise` frees pages, which the pmap flushes one by one: a likely source
  of the many unmap orders below. Faults split about evenly between fills from the tables and
  `vm_fault`. The fills' own time was 77 ms per 30 s in the first window, then 44-572 s (summed over vCPUs and with the
  time a filling thread was switched out) once the TLB lock got busy: the one global lock was taken 0.3-1.9 million
  times per 30 s, held 38 % of a vCPU in the first window, and waited for 14 % of a vCPU in the first window and up to
  41-47 s per 30 s (one and a half vCPUs spinning) later. User unmaps rose to 140,000-500,000 per 30 s (more than the
  maps): a flush of the shared region (a nested pmap) sends an unmap order to every task, each a round trip of about
  30 us made with the global lock held. The next step: a lock per pmap, and a flush of a nested range sent only to the
  tasks that mapped in it.
- 0042: no result (the timing fault above; fixed).

## 0045-0046: the TLB lock per task, the shared-region fan-out, fault-around (perf, 2026-11-12)

- **0045, a TLB lock per user pmap.** The one global word (`hosted_tlb_lock`) ordered every task's fills, flushes and
  copies against every other's, and was held across task orders: on the first combined boot it was waited for up to
  41-47 s per 30 s. What the lock orders is per address space (a fill of P reads P's entry and maps in P's task; a
  flush of P unmaps in P's task; a copy reads P's entry and touches the page), so each user pmap now has its own word
  (`pmap->hosted_tlb_word`), taken the same way. The kernel pmap keeps the global word. A kernel fault inside a user
  copy no longer meets a held lock (a different word).
- **0045, the shared-region fan-out.** A flush of a nested pmap (the shared region) sent an unmap order to every task
  that nests it. Each user pmap now records the 32 MiB blocks of its nested region it filled pages in
  (`pmap->hosted_nested_seen`, 512 bits; the last means "beyond the 16 GiB covered"); the bit is set under the task's
  word before the map, and the fan-out reads it under the same word after the entry changed, so a task without the bit
  has no host mapping in that range and is skipped. A full flush of a task clears its bits. The commpage still goes to
  every task. pmaps_lock is still held across the remaining orders (it keeps the list; a pmap freed under the loop is the
  alternative).
- **madvise (item 3 of the plan): not batched.** arm's pmap strips `PMAP_OPTIONS_NOFLUSH` and makes each page
  operation complete its own flush (`sync_tlb_flush` before it returns; `pmap_flush` is empty), so unmap orders cannot be
  joined across pages without changing that contract. 0045's report line says where the unmaps come from instead:
  `oneios-perf:   user TLB words taken T, W waited (U us waiting); unmaps: A for a task's own flushes, F from N
  shared-region or commpage flushes, which skipped S tasks that never filled there; fault-around maps M`.
- **0046, `oneios-fault-around=N`** (pages, a power of two up to 16; off by default). After a fill, the other pages of
  the N-page aligned window whose entries already allow access (valid, reference bit set, in the RAM window) are mapped
  too, with what each entry allows, under the same lock and rule as the fill. A TLB may hold any entry the tables allow;
  a later change is flushed and unmapped as before. On the first phone boot half the faults were fills; each costs a
  trap and a release (about 40 us), a fault-around map one deferred mmap in the task (about 40 us). Worth it only when
  most neighbours get used: `filled from the tables` against `fault-around maps` in oneios-perf says.
- Built on the Mac (`HOSTED_OUT=perf`, series through 0046, DEVELOPMENT and the RELEASE reference). Not run: the hosted
  kernel cannot run in the Mac's container (no pointer authentication), so these are measured on the phone only.
- **Phone, round 2** (boot 14:12, kernel.kc 29bef797, `oneios-fault-around=8`): the user words were taken 0.7-1.1 million
  times per 30 s and waited for 1.7-6.7 s (the global word: 41-47 s before); unmaps: 234,435 for tasks' own flushes and
  4,400 from 49 shared-region flushes, which skipped 2,432 tasks. But a fill from the tables took about 2.1 ms (26,576
  fills, 56 s per 30 s) against 77 us for a vm_fault: fault-around made 500,000-930,000 maps per 30 s, three per
  fault, mostly the same windows again (each vm_fault's refill did its window again), and each fill's maps waited for
  the task's queue while another thread of the task carried out earlier maps (100-130 us a release). Fixed by 0050 and
  xnuhost's queue lock (below).

## 0050-0051: fault-around once per window, kernel_task's CPU (perf, 2026-11-12)

- **0050.** A window is faulted around once until the task's next flush of it (16 slots per pmap,
  `pmap->hosted_around`, cleared by `hosted_task_unmap_locked` for the windows a flush covers). A page of a done window
  that becomes valid later gets its own fault and fill of that page only. The report adds `windows done already W`.
- **xnuhost (same commit):** the map queue has its own lock (`task.qlock`); a `task_map` adds to it without waiting for a
  release whose thread is carrying out earlier maps (the task's order lock), which is what made the fills wait with the
  task's TLB word held. The order is unchanged: an order or a release takes both locks to take the queue.
- **0051.** oneios-perf adds `kernel_task: N threads, T us of CPU (P% of a vCPU); most: NAME T ... #ID@0xCONT T ... us`:
  the kernel's own threads (pager, compressor, IOKit work loops, thread calls, idle threads with the interrupts they
  take), by name or by their continuation (unslid; name it against the kernel). A stall showed kernel_task at 127 %. The
  kernel's work for a user trap is charged to the user thread, so it is not in this line.
- Expected per fill without fault-around: a walk and one queue add (a host call of about 1 us), 3-5 us (round 1's first
  window, before the global lock got busy: 77 ms for 27,605 fills, 2.8 us each); the page's mmap (about 30 us) is paid
  at the next release, as before. With `oneios-fault-around=8` and 0050: up to 8 queue adds, about 10 us, and at most
  7 extra maps per window per flush.
- Built on the Mac (series through 0051, with the other agents' 0047-0049, DEVELOPMENT and the RELEASE
  reference); not run.

## 0039-gpu-client-list-and-texts.patch (gpu, 2026-11-12)

- **One list for both gates of a Metal device.** A process other than backboardd gets a device only when the
  accelerator's grant (or its sandbox) lets it open the user client and the plug-in's `NativeAdrenoMetal.clients`
  (beside its bundle) names it. The grant's list was the kernel's (`droidvm-gpu-clients`, default in the GPU archive),
  the plug-in's the Data seed's (roottweak), so another list needed a new seed, and a new seed starts the Data store
  over. Now `native_gpu_addon_prepare` (`bsd/kern/kern_exec.c`, before the addon mount) writes the file into the mount's
  source folder at every boot from `oneios_gpu_plugin_client_list` (`gpu/OneiOSAdreno.cpp`): `oneios-gpu-plugin-clients`
  when given, else the grant's list. One line: `oneios-gpu-list: <path> "<list>": written (0)` (or `unchanged (-1)`,
  or `not written (errno)`). A kernel without the GPU archive's Metal side writes nothing.
- **The plug-in's text rows, one line a row.** The plug-in streams text as open types (`0x41477fff`/`0x41477ffe` start a
  row, `0x414770cc` appends a character): a client's reason for having no device, the render server's phase results.
  0031 logged each as an `oneios-gpu-open` line, one character a line, and the render server's rows used most of the
  boot's 400 lines. `hosted_gpu_open_note` (`iokit/Kernel/IOUserClient.cpp`) now keeps a row per process (8 at once) and
  prints it whole: `oneios-gpu-text: iconservicesagent[95] no-device device: Vulkan(VkResultCode(-3))`, at the next
  row or other marker of that process, at 63 characters, or from the GPU report thread once the row is quiet for a
  second. Telemetry types `0x41478000` and up are not logged. Rows do not count against the 400 lines (at most 2000).
- Built on the Mac with the series through 0039 and linked into `kernel.kc`; not yet run.

## 0038-proc-pid-declared.patch (mac-kernel, 2026-11-12)

`hosted_machine.c`'s thread dump (0009, 0012) calls `proc_pid()`, which `osfmk/vm/vm_protos.h` declares only
`#if DEVELOPMENT || DEBUG`. The DEVELOPMENT kernel compiled; the RELEASE reference of the prelink
(`XNU_FILESET_REFERENCE=1`) did not on the Mac: Xcode 27.2's clang makes an implicit declaration an error, and on
Linux `kernel/linux/clang-wrapper`'s `-w` hid it. The patch declares it at file scope, as `osfmk/kern/thread.c` and
`task.c` do. No code changes. The file is the hosted layer's own (`osfmk/arm64/hosted/`), so there is no
`#if XNU_HOSTED` around it. Built on the Mac (both kernels); not run.

## 0032-app-cryptex-authenticated.patch (amfi, 2026-11-11)

App cryptex daemons (`webinspectord`, `webbookmarksd`) crash-looped: AMFI's self constraint for their
trust cache category (1 or 2) needs the program on the root volume or on an authorized authapfs volume, and the App
volume is neither here (no personalized manifest, so APFS cannot authorize its root hash). The volume is read-only on
the block device xnuhost verifies chunk by chunk, which `oneios_cryptex_views` has just checked, so `VNOP_IOCTL`
answers `FSIOC_AUTH_FS` with success for that mount (`oneios_app_cryptex_authenticated` in
`bsd/kern/oneios_hosted_root.c`; compared by fsid, read-only, only when no vnode is passed to authenticate against).
User space cannot ask this ioctl. Other volumes go to APFS unchanged; AMFI still evaluates every other fact.
At the first answer the kernel logs
`OneiOS: AMFI launch constraints: App cryptex volume answered as authenticated (FSIOC_AUTH_FS)`. Full notes:
`kernel/prelink/README.md`, "AMFI and launch constraints". Run on the phone (boot of 2026-11-11 23:00, saved as
`c2`): the line came at +108 s; `webinspectord` and `webbookmarksd` started and the log has no crash line for them.

## 0047-systemos-authenticated.patch and 0048-feature-flags-off.patch (crashes, 2026-11-12)

Two loops of the boots of 2026-11-11/12 (`c2`, `diag`, `combo1` logs).

- **0047.** `SafariConfigurationSubscriber.xpc` (SafariFoundation, on the SystemOS volume) was killed at each launch:
  `AMFI: Launch Constraint Violation (enforcing), error info: c[4]p[1]m[1]e[0], (Constraint not matched)`. Its code
  signature carries a self launch constraint of its own (`ipsw macho info --sig`: `on-system-volume` or
  `on-authorized-authapfs-volume`, and `validation-category` 1; parent `is-init-proc`). The SystemOS volume is the upper
  layer of the root union, not the root mount (`MNT_ROOTFS` stays with os.img), and APFS cannot authorize it without a
  personalized manifest. `native_owner_cache_prepare` (kern_exec.c) checks that mount (read-only, APFS, on the device
  the image set names, which xnuhost verifies chunk by chunk) and now names it to `oneios_systemos_verified`;
  `oneios_app_cryptex_authenticated` answers `FSIOC_AUTH_FS` for it as for the App volume. First answer:
  `OneiOS: AMFI launch constraints: SystemOS volume answered as authenticated (FSIOC_AUTH_FS)`. Programs of the root
  volume are not affected (they meet `on-system-volume`), nor any other volume. Run on the phone: see `c3` below.
- **0048.** locationd crashed 17 times in one session, every time the same way: `pc=0x0`,
  `lr=_dispatch_lane_serial_drain+0x118` (`dsc.py --slide 0x124d8000`: `_dispatch_lane_invoke`,
  `_dispatch_root_queue_drain_deferred_wlh`, `_dispatch_workloop_worker_thread`), a serial queue bound to a workloop.
  At +0x118 libdispatch calls the item's `dx_invoke` (class word + 0x48). The item (`x25`/`x0`) lay at the same depth
  of another worker thread's stack in every crash, and its class word (`x28`) was that thread's TSD base (a saved
  `tpidrro_el0`), whose slot 9 (the semaphore cache) was 0, or once the port name `0x2c03` (`pc=0x2c03`). So the queue
  drained an item from a stack frame that had already returned: the shape of a `dispatch_sync` waiter that left early
  (inferred; the waiter was not caught). vphone-cli turns `CoreLocation/CLAutoCohort` off for iOS 27 guests
  (`patch-locationd-cohorting`, "Disable automatic CoreLocation cohort queues"), droidvm saw locationd's crash on a
  `Cohort:0` queue once a boot, and vphone's notes have 27.0's locationd failing with `EXC_ARM_PAC_FAIL` (the same item
  with PAC on). The flag is `FeatureComplete` in the root's `/System/Library/FeatureFlags/Domain/CoreLocation.plist`.
  The patch writes the override `/private/var/preferences/FeatureFlags/Domain/CoreLocation.plist` =
  `{CLAutoCohort = {Enabled = false}}` before launchd (that is `/Library/Preferences/FeatureFlags`, the override path
  libsystem_featureflags reads after the root's); the roottweak writes the same file into new seeds (docs/userland.md).
  `oneios-feature-off=DOMAIN/FLAG[,...]` (default `CoreLocation/CLAutoCohort`, `-` none). A file that names the flag
  is kept, another flag's file gets the entry, a binary file is left alone. Console:
  `oneios-features: CoreLocation/CLAutoCohort: off (written)`, later boots `... named there already: kept`. With the
  flag off CoreLocation logs `#Cohorting Process intended to sign up for auto cohorting but CoreLocation/CLAutoCohort=off`
  (user-space log, not on the console). What iOS loses: locationd's silos keep their own queues instead of shared
  cohort queues (an optimization of iOS 27; no feature depends on it as far as read). Run on the phone: see `c3`
  below.
- **0053** and the daemon policy's group `loops`: the speech audio units (`SiriAUSP`, `MacinTalkAUSP`, `MauiAUSP`,
  `KonaSynthesizer`, ExtensionKit extensions on the root volume, extension point `com.apple.AudioUnit-Speech`). In the
  14:12 session (`c3`, `sheng-exc-name` with their names) every one of 17 dumps is `exception type=0xa
  code=0x9000000`: EXC_CRASH for SIGKILL, from outside. They were started four at a time (four `xpcproxy` lines) and
  killed together 3-4 s later, wherever they were: most still in dyld (`mov x16, #0x126; svc` =
  `shared_region_check_np`, or dyld's fixups), one in libsystem. `oneios-sysfail` showed no failing file call of
  theirs. Bursts every 8-10 s for about 50 s. They are not refused by launch constraints (no AMFI violation, no
  constraint in their signatures, root volume). The four corpses at a time fill the kernel's corpse limit, so a crash
  in that window gets no report. iOS's own log of the sessions (`ios3-log.csv`) names both ends [F]: runningboardd
  launched all 84 of them for `osservice<com.apple.accessibility.axassetsd>:33` (axassetsd's TextToSpeech voice list:
  `Sending prepareUsing to managed extension`), and launchd killed each: `Extension is hanging on launch. Killing.`,
  `exited with exit reason (namespace: 7 code: 0x3) - XPC_EXIT_REASON_EXTENSION_CHECK_IN_TIMEOUT`: launchd's
  extension watchdog (`ExtensionWatchdog` in its built-in config) fires before a cold start under the hosted dyld has
  checked in. axassetsd then logs `Unable to acquire process assertion in beginUsing` and tries again. Settings'
  `Process[169] crashed: Preferences` is not theirs: the owner closed it from the app switcher, it did not exit within
  5 s, and SpringBoard ended it with `Watchdog Violation (0x8BADF00D)`; the corpse limit only took its report.
  The policy disables `com.apple.accessibility.axassetsd` (`daemons.toml`
  group `loops`); 0053 writes the same into a Data store made from an older seed: `oneios-disable-jobs=LABEL[,...]`
  (default `com.apple.accessibility.axassetsd`, `-` none), `<false/>` becomes `<true/>`, a missing entry is added,
  a missing file is written. Console: `oneios-jobs: com.apple.accessibility.axassetsd: disabled in disabled.plist
  (it was not)`, later boots `... disabled there already`. Cost: Accessibility's downloadable assets (more voices,
  Sound Recognition, Magnifier, Back Tap and image-caption models); the built-in voices stay. Settings' Spoken
  Content may still start the units when it lists voices. Built (HOSTED_OUT=crashes); the plist logic run on the Mac.
- **0053's default list, 2026-11-22**: `com.apple.accessibility.axassetsd,com.apple.aonsensed,com.apple.prngseedd`
  (the daemon policy's group `loops` has the same three; `docs/userland.md` 11). aonsensed: no AON sensing here (wifid
  and locationd log `AONSense.isAvailable,false`); it exits 0 and launchd starts it again as the publisher of
  `com.apple.proximity.launch`, every 10-20 s (21 starts in the session log of 2026-11-22 from 7790 s). prngseedd:
  `seputil --daemonize-reseed` (no SEP) is started again by its xpc activity about every 10 s (16 starts). Only the
  default string and the comment changed, line for line (the hunks' counts are the same; the changed hunk applies with
  no fuzz to a tree with the series, checked on the Mac). Not built yet: the phone's Data store gets the two entries
  at the first boot of a kernel built with it (console: `oneios-jobs: com.apple.aonsensed: disabled in disabled.plist
  (it was not)`).
- Checked in `c3` (kernel.kc 29bef797, with 0047 and 0048): `oneios-features: CoreLocation/CLAutoCohort: off
  (written)`; locationd ran as pid 59 for the whole session (570 s) with no exception; `SystemOS volume answered as
  authenticated` and SafariConfigurationSubscriber started.

## Written and never run

`hosted_user_fill`, `hosted_pmap_task`, the user and nested-pmap flushes, `hosted_copy_user_pages`: compiled,
no caller yet. `hosted_irq_upcall`: no interrupt arrived before the stop. Secondary CPUs: `hosted_cpu_start`
parks them.

## Not written (what remains before launchd)

1. The corecrypto POST stop above, then whatever `kernel_bootstrap_thread` hits next (IOKit start, ArmCpu's
   GIC and timer through xnuhost's emulation, `bsd_init`).
2. Return to user: `hosted_thread_exception_return` is a panic. To write: the `thread_run` loop
   (`arm64_thread_exception_return`, `thread_bootstrap_return`, AST handling as `return_to_user`), the
   `xh_user_state` <-> `arm_saved_state64` conversion, trap -> `sleh_synchronous` / `sleh_irq`, the thread's
   Linux twin (`thread_create`/`thread_destroy`, keyed by `pmap->hosted_seq`), a fill after each resolved
   user fault.
3. copyio (`osfmk/arm64/copyio.c`, the `_bcopyin` family) on `hosted_copy_user_pages` + `arm_fast_fault` /
   `vm_fault`.
4. Device memory mapped by IOKit at kernel addresses (not through `ml_io_map`): a kernel fault whose page
   table entry points into the I/O aperture has to be emulated by the host (open request 1 below).
5. Secondary CPUs (`cpu_start` / PSCI entry -> `arm_init_cpu`), the `timer_set` host call instead of trapped
   `CNTV_*`, user-address caps from `xh_info.user_va_limit`, `text_fixup` in `cs_text_fixup_page`
   (`bsd/kern/ubc_subr.c`: `hosted_text_fixup` exists, the call is not wired).
6. A standalone kernel leaves its one weak bind (`native_source_storage_start`) NULL; inside `kernel.kc`
   XnuPrelink resolves it. `kernel.kc` itself (the prelink) is still absent.

## Requests to the booter (also on the board)

Landed (commit `bbe3bcc`): `kernel_map` / `kernel_unmap` with `xh_info.kva_base/kva_size` and a raised
`vm.max_map_count`; PSCI `CPU_ON` entry with x1 = vector, x2 = the vCPU's `struct xh_cpu *`; the rule that an upcall
which migrated its thread ends with `frame_resume` on the current vCPU, and that host calls are made masked.

Open (all four answered by xnuhost `9bb0dca` and `242ee8f`; see the 0003 section below):

1. `mmio_emulate(cpu, frame, phys)`: emulate the load or store at `frame->pc` against a device address, for
   device pages IOKit maps at kernel addresses (not through `ml_io_map`).
2. `TPIDR_EL0` in user mode: iOS reads the CPU number from its low 12 bits (`MACHDEP_TPIDR_CPUNUM_MASK`,
   `_os_cpu_number()`); with the TSD base there, per-CPU indexing in libmalloc and libdispatch goes out of
   range. Suggest `text_fixup` also rewrites user `mrs xN, TPIDR_EL0` to `mov xN, #0`.
3. `xh_frame` has no signal number: a `brk` and an undefined instruction both arrive with `esr` 0 (the kernel
   reads the instruction to tell them apart).
4. `frame_resume` of an unmasked frame while the interrupt line is up: re-raise it, or the interrupt waits for
   the next unmask.
