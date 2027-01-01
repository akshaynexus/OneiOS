# Launch and scheduling records

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

- [0060-ls-boot-state.patch (fix-boot-slow, 2026-11-13)](#0060-ls-boot-statepatch-fix-boot-slow-2026-11-13)
- [0061-ubt-count.patch (fix-wifi-late-2, 2026-11-13)](#0061-ubt-countpatch-fix-wifi-late-2-2026-11-13)
- [0062-iokit-hardware-probe-trace.patch (fixbt, 2026-11-13)](#0062-iokit-hardware-probe-tracepatch-fixbt-2026-11-13)
- [0066-free-page-runs.patch (hang, 2026-11-13)](#0066-free-page-runspatch-hang-2026-11-13)
- [0070-log-persist.patch (fix-wifi-join-2, 2026-11-14)](#0070-log-persistpatch-fix-wifi-join-2-2026-11-14)
- [0071-cache-maintenance-fault-read.patch (fix-webkit-icache, 2026-11-14)](#0071-cache-maintenance-fault-readpatch-fix-webkit-icache-2026-11-14)
- [0073-mac-exec-label-report.patch (2026-11-20; ported from Musicalista-OneiOS-A56)](#0073-mac-exec-label-reportpatch-2026-11-20-ported-from-musicalista-oneios-a56)
- [0075-host-overhead-per-cpu-stats-perf-hint.patch (fix-host-overhead, 2026-11-15)](#0075-host-overhead-per-cpu-stats-perf-hintpatch-fix-host-overhead-2026-11-15)
- [0089-smp-scheduler-init-completed.patch (fix-hosted-smp-scheduler-init, 2026-11-23)](#0089-smp-scheduler-init-completedpatch-fix-hosted-smp-scheduler-init-2026-11-23)
- [0091-edge-no-pullback-ipi-counts.patch (fix-fps-scheduler-migration, 2026-11-23)](#0091-edge-no-pullback-ipi-countspatch-fix-fps-scheduler-migration-2026-11-23)
- [0086-audio-tunings-actuator-chain.patch (fix-audio-volume-haptics, 2026-11-22)](#0086-audio-tunings-actuator-chainpatch-fix-audio-volume-haptics-2026-11-22)
- [0085-edge-e-to-p-spill.patch (fix-launch-control-center-fitness, 2026-11-22)](#0085-edge-e-to-p-spillpatch-fix-launch-control-center-fitness-2026-11-22)

## 0060-ls-boot-state.patch (fix-boot-slow, 2026-11-13)

The phone's boot of 2026-11-12 23:45 (kernel.kc through 0058, a Data store kept from earlier boots) built the lock
screen and the Home Screen piece by piece: the clock, the wallpaper, the icons, then the labels one by one. In the
first two minutes `oneios-cpu` had lsd at 90-92 % (+40 s, +58 s) and iconservicesagent at 115 % (+108 s).

**The two stores, read in 24A446** (CoreServices in the dyld cache; `/System/Library/CoreServices/iconservicesagent`):

- lsd keeps its database in its data container's `Library/Caches/com.apple.LaunchServices-33554481-v2.csstore`
  (beside it `SystemDataOnly-...csstore`, the system content's copy). `_LSDatabaseCreateFromPersistentStore` first
  looks for the recovery file `com.apple.LaunchServices.error`: when it is there lsd logs `_LSCreateStoreWithFileContents
  found a recovery file, so creating a new empty store` and registers everything again. When it is not, lsd makes it,
  loads the database, runs `_LSDatabaseClean` on it ("Cleaning new database object": it registers the CoreTypes bundle,
  the extension points, the canonical names and the frameworks' localized strings again, at every start, on a loaded
  database as on a new one) and only then removes the file. A database is also rebuilt when its header says the
  seeding did not complete (`Database seeding is incomplete, need to rebuild`; set when MobileInstallation answers with
  partial results) or names another build (`Local database thinks system build version is ...`). LaunchServices removes
  the recovery file itself when its sync marker `com.apple.LaunchServices.syncInterrupted` says a reboot cut the last
  save (`Previous sync was interrupted, presumably by a reboot. Removing any extant recovery file.`);
  `com.apple.LaunchServices.dirty` marks unsaved changes and goes at each save.
- iconservicesagent keeps the icons it drew in `systemgroup.com.apple.lsd.iconscache/Library/Caches/
  com.apple.IconsCache/<UUID>/` (`*.isdata`, `store.index`, `store-source-registry.map`, `__cache_info__`). At start
  (`-[ISMutableIconCache initWithURL:]`) it empties the folder unless `__cache_info__` holds this build's
  `ProductBuildVersion`, the folder is owned by `_iconservices` (uid 276) and has no ACL. Each icon carries a validation
  token, LaunchServices' database UUID and sequence number (`Generated image for icon %@ -- Validation token DB UUID %@
  seq No %llu`); one whose token no longer matches is drawn again (`Rejected cached image ... validation state`).

**What the PC showed** (qemu-aarch64, 8 vCPUs, 4 GiB, the PC image set; one Data store booted again and again, its
copies for the comparisons; boots 1-6 shared the box with two other agents' boots and kernel builds, load 13-24 on 4
CPUs; boot 7 had it alone; boots 8 and 9 (not in the table) were stopped before lsd started, 8 by its time limit at
load 16, 9 to keep to one boot at a time; 10 and 11 ran one at a time through the box's qemu queue, `flock
/tmp/oneios-qemu.lock`):

| Boot | Data store | Kernel | launchd | lsd | first frame | lsd / iconservicesagent CPU-s, 30 min from launchd |
|---|---|---|---|---|---|---|
| 1 | new | fpr2 (through 0058) | +874 s | +2050 s | +2096 s | 168 / 2 |
| 3 | after 1 (no database saved) | fpr2 | +531 s | +1392 s | none in 4067 s | lsd 137 to the end |
| 4 | after 3, its recovery file left | 0060 (first build) | +1088 s | +1272 s | +1613 s | 1298 / 1666 (60 min): lsd built and seeded the database |
| 5, 6 | after 4: database saved, 52 of 52 apps | 0060 / fpr2 | +515 s | +1508 / +1450 s | none in 3600 s | 27 / 0, 47 / 0 (60 min) |
| 7 | the same, alone on the box | 0060 | +229 s | +308 s | +679 s | 75 / 160 |
| 10 | a copy of the store after 6: the database (52 of 52 apps) and boot 6's recovery file | fpr2 | +310 s | +381 s | +1306 s | 57 / 0; containermanagerd 160 |
| 11 | another copy of the same | 0060 (merged tree, `kernel.kc` `22f8c09d`) | +413 s | +966 s | +1449 s | 71 / 277 |

**Before and after, the same store** (boots 10 and 11, one at a time; the box's load differed, so their times do not
compare). Both kernels' 0043 said `names 52 of 52 apps of /Applications: kept`. Boot 10 (no 0060), iOS's own log: lsd
`_LSCreateStoreWithFileContents found a recovery file, so creating a new empty store`, `result: (null)`, then `Seeding
database with UID: 501`: everything registered again, containermanagerd busy, and 45 minutes later the session was
killed with the new database not yet saved (on disk still the old one, with lsd's new recovery file beside it: the next
boot does it all again). Boot 11 (0060): `oneios-ls-state: ... com.apple.LaunchServices.error 0 bytes, modified 11065 s
ago: removed (0), lsd loads the database`; lsd made its own recovery file, `result: <private> options: 7` (the database
loaded), no seeding, removed the file, saved the database again; iconservicesagent served the 72 stored icons (2
`.isdata` rewritten, 70 untouched).

- **The database is kept and loaded** (boot 7's own log): `oneios-ls: ... names 52 of 52 apps of /Applications: kept`;
  lsd found no recovery file, loaded it (`result: <private> options: 7`), no `Seeding`, no rebuild. Before it removed
  its recovery file it ran `_LSDatabaseClean`: `Registering CoreTypes bundle` (`Error -50 registering path
  /System/Library/CoreServices/MobileCoreTypes.bundle`), 42 `Unable to create bundleRef`, `Registering extension
  points` (`Failed to create node for framework (null)`), canonical names, localized strings: 26.8 s of iOS's clock,
  about 5 min of real time on this PC (the guest's clock ran about 12 times slow here, below). On the phone, 10 or more
  times faster, that is about the first minute of lsd at 90 %: **the phone's lsd minute is most likely this per-start
  work, not a rebuild** (a guess for the phone: the next boot's log says).
- **A kill during that window throws the database away.** Under load (boots 5 and 6) lsd was still in it 35 minutes
  later, its recovery file in place, when the session was killed; boot 3 ended the same way. Every session here ends
  with the kernel killed (a return, a panic, xnuhost's exit), never with lsd's own shutdown, so the next lsd finds the
  file and starts empty: a full registration (boot 4's `Noting rebuild statistics`: 346 apps, 928 plug-ins,
  `systemContentScanTime` 1439 s, `totalRebuildTime` 1454.5 s) and a new database, whose new UUID makes every drawn
  icon's token stale. On the phone that is a return or a panic within lsd's first minute.
- **The icon store is kept and valid across boots** on the PC: `__cache_info__` is `{ProductBuildVersion: 24A446,
  language: en}`, the `<UUID>` folder is `_iconservices`' with no ACL (its parents carry the container ACL, which is not
  looked at). Boot 4 drew 72 icons on the CPU (no 3D GPU on the PC); boot 7 found them (`72 icons (.isdata)`) and wrote
  no new `.isdata`; its iconservicesagent (160 CPU-s) served them. So the phone's 115 % at +108 s is not the store being
  thrown away when the database was kept; a guess: the Metal path's own cost at each boot (metal2vulkan's pipeline
  cache, which the plug-in's client path puts in `_CS_DARWIN_USER_CACHE_DIR` or, failing that, the user temp folder that
  launchd's `dirs_cleaner` empties at every boot: `external/NativeMetal/NativeAdrenoMetalPlugin.mm` `clientDevice`).
  Not looked at on the phone.
- 0036's stamp and 0037's semaphore did what they say (`generation 1: kept`; no `Reboot detected, performing first
  boot work`).

**The change.** Before launchd, after 0043's keep or drop and 0036/0037:

- `oneios-ls-state:` one line per `com.apple.LaunchServices*` and `SystemDataOnly-*` entry of every lsd data container
  (the databases, the recovery file, `.syncInterrupted`, `.dirty`, `.InstallJournal`, the app protection store): size
  and age.
- A recovery file there is removed (`oneios-ls-recovery=0` keeps it). For lsd the kill of the whole kernel is a reboot,
  not its own crash, which is the case LaunchServices handles itself by removing the file; lsd makes the file again
  before it loads, so a database that crashes lsd is still thrown away at lsd's next start in the same session. 0043 has
  already checked that the database names every app.
- `oneios-icons-state:` one line per `com.apple.IconsCache` folder: the drawn icons (`.isdata`), `store.index`'s size
  and age, `__cache_info__`'s size (-1: missing, and iconservicesagent then starts the folder over).
- `oneios-store-report=0` turns the step off.

The lines on the PC (this patch before the merge of main, `kernel.kc` `06b06e68`, boot 7; the merged tree's
`22f8c09d` gave the same lines in boot 11):

```
oneios-ls: D1F3ECC9-8A4D-42E8-8A88-F6F96F1A8E6E/com.apple.LaunchServices-33554481-v2.csstore: 11448320 bytes, names 52 of 52 apps of /Applications: kept
oneios-ls-state: lsd D1F3ECC9-...: com.apple.LaunchServices.unregisteredtypes-501.db 12288 bytes, modified 6197 s ago
oneios-ls-state: lsd D1F3ECC9-...: com.apple.LaunchServicesAppProtectionStore.plist 264 bytes, modified 7289 s ago
oneios-ls-state: lsd D1F3ECC9-...: com.apple.LaunchServices-33554481-v2.csstore 11448320 bytes, modified 4614 s ago (the database)
oneios-ls-state: lsd D1F3ECC9-...: SystemDataOnly-com.apple.LaunchServices-33554481-v2.csstore 11200440 bytes, modified 6283 s ago (the system content's database)
oneios-icons-state: 15E09D24-AF82-354E-BECD-43DCC0B36EFC: 72 icons (.isdata) of 75 entries, store.index 720896 bytes (modified 6189 s ago), __cache_info__ 91 bytes
```

and with a recovery file left (boot 4's store; the first build said "lsd loads the database" there):
`oneios-ls-state: lsd D1F3ECC9-...: com.apple.LaunchServices.error 0 bytes, modified 4975 s ago: removed (0) (no
database here: lsd builds one)`.

**Not changed: what it costs** (the hosting's share; PC boot 1, lsd's busiest 30 s, lsd 78-92 %): 154,027 task traps
(5,125/s: 60,108 system calls, 88,431 faults, 5,488 interrupts); the hand-offs (trap to vCPU and back) 56.6 and 65.4 us
at the mean (10 us at p50), about 19 s of the 30 s summed over the vCPUs; on cpu0 and cpu1 45 % of the wall time was
kernel, 55 % an iOS thread's turn. lsd's calls are file system work, by kernel time: `madvise` 14,156 x 145 us,
`open_nocancel` 3,661 x 636 us, `open` 1,697 x 1,264 us, `workq_kernreturn` 3,151 x 586 us, `getdirentries64` 2,912 x
580 us, `getattrlist` 1,619 x 946 us, `mach_msg2` 6,123 x 333 us. These are qemu's times (about ten times the phone's);
the phone's earlier boot had syscall p99 1.3 ms, fault p99 0.4 ms and 40-45 % kernel on cpu0 and cpu1. So the work is
iOS's own (walking bundles, reading Info.plists and localizations, container queries), each step a trap the hosting
makes dearer; doing less of it at each start is worth more than a cheaper trap, and the part that could be cut is
Apple's `_LSDatabaseClean`, which this patch does not touch.

Also seen on the PC, not changed: the guest's wall clock (iOS's log times) ran about 12 times slower than real time
(boot 7: 109 `oneios-cpu` lines, 10 s apart on the console, span 91 s of iOS's log) and jumped between boots (launchd at
20:38 UTC in boot 1, 14:18 in boot 3); rapportd logged 221,791 lines in boot 3's first minutes
(`ServiceDiscovery:DiscoveryCache After pruning N records`), logd at 30-80 %; `oneios-tool`'s own APFS reader refuses
these Data stores (`short read at 1152903912689233920`: it reads block 0's container superblock, an old checkpoint
whose object map is gone) and falls back to apfs-fuse.

## 0061-ubt-count.patch (fix-wifi-late-2, 2026-11-13)

0026's user backtraces (`oneios-ubt=NAME,...`, `oneios-ubt-at=`, `oneios-ubt-every=`) as a sampler of a boot's first
minutes: `oneios-ubt-count=N` stops after N reports (default 0: no end, as before), and each report now starts with
`oneios-ubt: report K at +S s` (seconds after bsd_init's late start, where 0026's thread starts). Why: on the phone
(2026-11-13, main c1223f8) configd named en0 89 s after launchd with IOKit already quiet, and what its threads did in
those 89 s is not in xnuhost's log. For the next boot, in the image's `xnuhost.conf`: `oneios-ubt=configd,wifid,logd
oneios-ubt-at=20 oneios-ubt-every=10 oneios-ubt-count=18` (+20 s to +190 s); give each line's addresses to `oneios-tool
sym` (`docs/hardware.md` 3, "en0 late"). Compiled in the Linux PC's kernel (`HOSTED_OUT=fixwifi`) and prelinked (`kernel.kc` `84d3304c`: audit 0 failures, `stubs-check.py` 666 good). On the PC (2026-11-13, `oneios-ubt=configd oneios-ubt-at=850 oneios-ubt-every=45 oneios-ubt-count=6`): reports 1 to 6 at +850 to +1075 s, then `oneios-ubt: 6 reports, the last (oneios-ubt-count)`; what they showed is in `docs/hardware.md` 3. Not on the phone.

## 0062-iokit-hardware-probe-trace.patch (fixbt, 2026-11-13)

A debugging aid for a daemon that runs and never opens its hardware (bluetoothd on the phone, 2026-11-12 23:45: on,
no transport opened). For the processes of the boot argument `oneios-iokit=NAME[,NAME...]` (default
`bluetoothd,BlueTool`; `oneios-iokit=-` for none) the kernel logs one `oneios-iokit:` line per distinct request:

- IOKit matching (`io_service_get_matching_service(s)`): the matching dictionary on one line and what was found
  (`match {IONameMatch=bluetooth} -> IOPlatformDevice "bluetooth"`, `-> none (0x2c0)`), `match all` for an iterator;
- matching notifications (`io_service_add_notification*`: `notify IOServiceFirstMatch {...}`): a daemon that waits
  for a service shows what it waits for;
- registry paths (`io_registry_entry_from_path`, `_ool`);
- property reads (`io_registry_entry_get_property`, `_bytes`, `_recursively`, `_bin`/`_bin_buf`: what
  `IORegistryEntrySearchCFProperty` uses): name, plane, recursive or not, the entry, found or not;
- user client opens (`io_service_open_extended`): class, type, result;
- kernel controls looked up by name (`CTLIOCGINFO`, `bsd/kern/kern_control.c`): `kernel control
  "com.apple.uart.sk.bluetooth" -> id N` or `-> not registered (errno 2)`;
- `kern.hv_vmm_present` reads (`bsd/kern/hvg_sysctl.c`, after Droid-VM-UniXNU's `owner-hide-vmm`; added 2026-11-14):
  `sysctl kern.hv_vmm_present -> 1 (a virtual machine)` for a traced process, and for any process the boot argument
  `owner-hide-vmm=NAME,...` applied to (matched on `proc_best_name`, the long name), once per process:
  `-> 0 (the virtual machine hidden by owner-hide-vmm)`. A daemon that decides "virtual" with no such line asked
  something else (MobileGestalt's cached `IsVirtualDevice`, the device tree's `/defaults vmm-present`: the latter shows
  as a `property "vmm-present"` line).

A request is logged when first made, when its answer changes, and at its 16th, 64th, 256th, ... asking (a polling loop
shows with its count), at most 800 lines a boot. The property wrappers rename the original routines
(`hosted_impl_...`) and call them; nothing else changes. On 2026-11-29 `hosted_iokit_match` was tightened so
`OSDynamicCast(IORegistryEntry, ...)` and `"notify %s"` formatting run only after `hosted_iokit_traced()` confirms
`oneios-iokit=` is active for the caller (no unguarded IOKit cast or formatting in the call site). Built in
`HOSTED_OUT=fixbt` on 2026-11-13 (see `docs/hardware.md` 4 for what it showed on the PC); not run on the phone.

## 0066-free-page-runs.patch (hang, 2026-11-13)

**0058's give-back in long runs, and where its time goes.** On the phone (2026-11-12 23:45 boot) 0058 gave back 205
MiB as 52,602 runs in 822 batches: every run one 4 KiB page (this kernel's page) and one `ram_discard`. xnuhost spent
570 ms in those calls (11 us each); the guest's counter said 131,425 ms.

- **What the old counter was.** `hosted_fr_stats.ticks` ran from before the free queue's lock was taken to after the
  batch was back on the queue: the 1 s sleep between looks was never in it, but the lock wait, any time the utility
  thread was preempted (after every host call, when interrupts come back on) and interrupts handled on it were. Boot A
  below (0058's way, on the PC under load) shows what that time is: 49,144 ms by the clock, 1,567 ms on a CPU; 41,622
  ms of it was the host calls' stretch, and one hold of the free queue's lock lasted 772 ms (the mutex's holder was
  preempted). So the phone's 131 s was almost all the thread waiting for a CPU between its 52,602 calls [inference:
  the phone's line had no split; the PC's does], not work, and not the host.
- **What.** (`osfmk/vm/vm_resident.c`, `osfmk/arm64/hosted/free_report_runs.h`; all `#if XNU_HOSTED`, on 0058's code.)
  - Each cold page brings the free pages next to it in physical memory: up to `oneios-free-report-run` pages in one run
    (256 = 1 MiB; 1: none, 0058's way), ahead first, then behind, found through `vm_page_find_canonical` (O(1) in
    `vm_pages[]`) and taken only if on the regular free queue, held by the host (not given back) and from a colour
    queue still above its share of keep. Not with `HAS_MTE` (the free state is shared with the tagged classes there).
  - A batch is up to `oneios-free-report-batch` pages (1024 = 4 MiB, the most; 0058: 64), only as far as the free
    queues hold that much above keep, in whole slices; a small excess goes as before.
  - The free queue's lock is held for at most 128 pages at a time, taking or putting back, and taken in spin mode for
    the taking (preemption off: the hold is never the thread's wait for a CPU).
  - A batch is given back as its runs, heap-sorted by page and joined (`xh_fr_sorted_runs`), one host call each.
  - A fourth `oneios-mem:` line splits the time: `give-back time T ms: lock waits W, taking K (longest hold H us), host
    calls C, putting back P; on a CPU U ms; per MiB T/M us (U/M on a CPU); runs longest L pages, N neighbours`. "On a
    CPU" is the thread's own run time (`recount`); the guest cannot see a vCPU the host has descheduled, so that time
    is in it too. The start line adds `runs N pages`.
- **The decisions** (`xh_fr_sort`, `xh_fr_sorted_runs`, `xh_fr_batch_pages`, `xh_fr_neighbours`) are
  `free_report_runs.h`, the same file as `runtime/xnuhost/include/xnuhost/free_report_runs.h`; the host tests check
  they are one and test them (`tests/test_xnuhost.c`, "free report": the heap sort against 0058's insertion sort on 200
  orders up to 1024 pages, duplicates, the batch and neighbour rules).
- **Measured on the PC** (2026-11-13, qemu-aarch64, 8 vCPUs, `--ram 4G`, a fresh Data store each, `HOSTED_OUT=hang`,
  `kernel.kc` `5b823f11` for A, `62245ded` for B; boot arguments of `docs/building.md` 5 plus
  `oneios-free-report-stress=1 oneios-free-report-hysteresis=1`, which give back pages all the time; 960 s each, one
  after the other, the PC shared with other agents and swapping guest RAM: xnuhost's new line said 1,058 MiB of the
  guest's RAM swapped out by the PC at the end of A, 2,181 MiB at the end of B). A is `oneios-free-report-run=1
  oneios-free-report-batch=64` (0058's way; A's kernel also still took the lock as 0058 did, not in spin mode); B is
  the defaults. Both reached SpringBoard (A at 317 s, B at 305 s of the run), no panic. The last lines (MiB, ms, us):

  | | A (0058's way) | B (0066) |
  |---|---|---|
  | given back | 950 MiB in 3,894 batches | 1,093 MiB in 423 batches |
  | runs (host calls) | 233,969 (1.04 pages a run, longest 8) | 134,392 (2.08 pages a run, longest 615; 144,640 pages came as neighbours) |
  | xnuhost's time in the calls | 976 ms (1.03 ms per MiB) | 669 ms (0.61 ms per MiB) |
  | the guest's time by the clock | 49,144 ms (51.7 ms per MiB) | 45,497 ms (41.6 ms per MiB) |
  | of it: host calls / taking / putting back / lock waits | 41,622 / 2,982 / 4,528 / 2 | 35,348 / 3,013 / 7,131 / 1 |
  | the thread on a CPU | 1,567 ms (1,649 us per MiB) | 1,234 ms (1,129 us per MiB) |
  | longest hold of the free queue's lock | 772 ms | 711 ms |

  So per MiB 0066 costs the guest 32 % less of a CPU and xnuhost 41 % less, in a ninth of the batches; by the clock
  the thread waits for a CPU all the same (97 % of its clock time is not on a CPU, in both). On this PC the freed pages
  were mostly scattered (a run of two pages on average), so the runs were short; a bulk free (an app's exit) gives
  longer ones. The longest hold stayed at 0.7 s even in spin mode: the vCPU itself was off the PC's CPUs, or the
  `vm_page` entries it walked were in the PC's swap (2 GiB of the guest's RAM was) [inference]; the guest cannot
  prevent either. The clock time is not a cost to iOS (the pages of a batch are off the free queue meanwhile, 4 MiB at
  most, only far above the free target), but it is what the phone's 131 s were.
- **Not run on the phone.** What to read there: the fourth `oneios-mem:` line's per MiB on a CPU and by the clock, and
  `runs` against `batches` (0058's were 64 runs a batch).

## 0070-log-persist.patch (fix-wifi-join-2, 2026-11-14)

`oneios-log-persist=SUBSYSTEM[,SUBSYSTEM...]` (default: none, nothing written) keeps the info-level messages of those
log subsystems in the unified log: before launchd it writes `/private/var/preferences/Logging/Subsystems/SUBSYSTEM.plist`
on the Data volume (`/Library/Preferences` is a link to `../private/var/preferences` in 24A446's OS image), with
`DEFAULT-OPTIONS` `Level` `Enable` and `Persist` both `Info`, root 0644, and makes `Logging` and `Logging/Subsystems`
when missing. A file already there is left alone. The file stays in the Data store; delete it to go back. Why: CoreWiFi
says why `_CWFFilteredScanResults` drops a scan result (`[corewifi] Filtering based on maxAge (...)` and 15 other
reasons, subsystem `com.apple.WiFiManager`) only at the info level, and auto-join saw no result in the phone's boots of
2026-11-13 (`docs/hardware.md` 3, "Wi-Fi does not join"). For the next boot: `oneios-log-persist=com.apple.WiFiManager`
in the image's `xnuhost.conf`. Line: `oneios-logpersist: com.apple.WiFiManager: info kept (... written, 0)`, or `... is
there already: left alone`. [I] That logd honours the Data volume's file: `/Library/Preferences/Logging/Subsystems` is
the path iOS frameworks write their own overrides to (SafariShared, VoiceControl in 24A446's cache); not seen working
yet on the phone. **On the PC** (2026-11-14, `wifi=sim`, `kernel.kc` `552d08f1` from this branch, a fresh Data store): `oneios-logpersist: com.apple.WiFiManager: info kept (...)` before launchd, and iOS's log then held 14 info-level `com.apple.WiFiManager` entries of wifid (`[corewifi] ADDED LOCAL/DAEMON XPC CONNECTION ...`, `Mega WiFi profile is NOT installed`, ...); the system has no logging preference of its own for that subsystem (HomeKit and containermanager, whose info lines were kept too, have theirs), so logd honours the Data volume's file. Final build `kernel.kc` `bf31eb0d` (audit 0 failures, `prelink stubs-check` 666 good).

## 0067-ram-fixed.patch (fix-fixed-memory, 2026-11-13; in the series since fix-ram-fit, 2026-11-14)

**0058's give-back becomes the host's choice.** With xnuhost's `ram-giveback=0` the RAM is held fixed for the session
(`docs/booter.md` 2.2, "Fixed RAM"), and the host says so with `XH_FEATURE_RAM_FIXED` (bit 3 of `xh_info.features`, added
to the kernel's copy of `hostcall.h`). The patch: `hosted_fr_giveback`, set once in `hosted_free_report_start` from that bit
(`oneios-free-report-giveback=1` gives back anyway, `=0` never); the reporting loop runs only with it. The free queues keep
0058's order (freed pages first) and the `oneios-mem:` lines stay; with give-back off, their "given back" count is the
free pages never touched since boot (released at startup). A new start line: `oneios-mem: free pages given back to the
host: no (the host holds the RAM fixed); the free queues take the pages iOS freed first (0058)`.

- **State.** Written against `vm_resident.c` after 0066 and `hostcall.h` after 0003. Compiled on the Linux PC
  (2026-11-14, `HOSTED_OUT=fixram`, the series of main `f7bb1c3` plus 0067: `xnu.macho` `f9a4b99e`, 1541 s; no warning
  from it), prelinked (`kernel.kc` `e128c27b`: audit 0 failures, 2711 paired; `oneios-tool prelink stubs-check` 666 good,
  0 bad). Booted on the PC twice (`docs/booter.md` 2.2, "Fixed RAM", the A/B table): with `ram-giveback=1` the start
  line says `free pages given back to the host: yes (the host does not hold the RAM fixed)`, with `ram-giveback=0` `no
  (the host holds the RAM fixed)` and xnuhost counted no `ram_discard` call; no panic in 960 s each. Not run on the phone.
- **Without it** xnuhost's `ram-giveback=0` still works: the first `ram_discard` of 0058/0066 gets -EPERM and the kernel
  stops for the boot (`oneios-mem: ram_discard(...) failed: -1; free pages are no longer given back`); one batch's pages
  go back to the head of the free queue.
- **0058/0066 now (fix-ram-locked, 2026-11-15):** give-back is opt-in. xnuhost's default is `ram-giveback=0`, the RAM
  prefaulted and locked (`docs/booter.md` 2.2, "Fixed RAM"), so with this patch the kernel starts with `oneios-mem: free
  pages given back to the host: no (the host holds the RAM fixed)` and its reporting loop never runs (no CPU spent on
  give-back rounds; the `oneios-mem:` lines stay). Why: the phone's session of main `3233fed` (`ram-giveback=1`,
  `ram=auto` at a fitted 6,656 MiB) still had Linux swap iOS's RAM, 138 -> 604 MiB at up to 37.9 MB/s of swap-outs,
  with about 1.9 GB of other page cache there: a size that fits is not enough under Samsung's swappiness, only the
  lock is. `ram-giveback=1` gives 0058/0066's way back with one setting. No kernel change: 0067 already does what the
  new default needs.

## 0071-cache-maintenance-fault-read.patch (fix-webkit-icache, 2026-11-14)

**A cache maintenance fault is a read.** The phone's WebContent crash report (2026-11-14 06:03, main `9f6dc38`):
`KERN_PROTECTION_FAILURE`, "(Data Abort) byte write Permission fault", in `sys_icache_invalidate` of JSC's first JIT
thunk (`JSC::LLInt::createJSGateThunk`), on the read-execute alias of the JIT region. A `dc cvau` / `ic ivau` that
faults reports ESR ISS.WnR = 1 **and** ISS.CM = 1 (Linux passes the ESR of a user address on whole); 0002's trap path
read WnR alone: `hosted_trap_access` said `XH_PROT_WRITE`, `hosted_user_fill` refused it on the read-execute page, and
`hosted_trap_fault_esr` rebuilt the syndrome as a permission fault with WnR and no CM, which `inspect_data_abort`
(sleh.c: a write when WnR is set and either CM is clear or the fault is a permission fault) turned into a write
`vm_fault` on a read-execute entry. The patch, `osfmk/arm64/hosted/`:

- `hosted_user.c`: `hosted_esr_is_cache_maintenance` (EC 0x24 with CM); `hosted_trap_access` returns `XH_PROT_READ` for
  it before it looks at the stub's `access` (so a runtime older than the stub's own fix is covered too);
  `hosted_trap_fault_esr` gives it to XNU as the hardware reported it, CM and WnR kept, with the fault status an
  access flag fault (level 3) instead of a permission fault: XNU's CM rule makes it a read, and `arm_fast_fault` is
  still tried before `vm_fault` (it is for every fault that is not a translation fault; its `was_af_fault` argument is
  unused). Stores and loads are unchanged (a permission fault, WnR for a write).
- `hosted_machine.c`: the kernel's own faults (`hosted_exception_upcall`'s fill) take CM as a read too. (The kernel
  runs at EL0 on the host, so it can only run the cache maintenance EL0 may, all of which need read access only.)
- `hosted_selftest=1`: a new check, "a cache maintenance fault (CM, WnR) reaches XNU as a read with CM kept; a store as
  a write", on synthetic traps (the stub's old `XH_PROT_WRITE` included).

The runtime half is in the stub (`runtime/abi/src/stub.rs` `fault_access`, host test `fault_access_of_syndromes`):
either half alone fixes the crash. Tests: `docs/booter.md` 2.6 and 6 (`test_jit_icache`; qemu-user never faults on
cache maintenance, so only arm64 hardware runs the fault itself).

- **Built and booted on the PC (2026-11-14).** Written and built as 0070 and renamed to 0071 before the merge (0070 is
  fix-wifi-join-2's): the rename changed only the number in comments. `HOSTED_OUT=fixic` built in 844 s; the prelink's
  audit 0 failures, `stubs-check` 666 good. A PC boot (qemu-aarch64, 8 vCPUs, `--ram 4G`, a new data store,
  `hosted_selftest=1`, 1500 s): `hosted selftest: 29 passed, 0 failed` with the new check `ok`; SpringBoard and
  backboardd up (backboardd opened the framebuffer), no panic; the only exception was chronod's
  (`type=0xa`), which an earlier PC boot on main had too. No WebContent process ran (Safari is not opened on the PC),
  and qemu does not fault on cache maintenance, so the fix itself is proven on the phone only.

## 0073-mac-exec-label-report.patch (2026-11-20; ported from Musicalista-OneiOS-A56)

A debugging aid, off by default. When an exec's credential update is refused, the console has only the hook's error
(a launcher's `xpcproxy` exiting with a security-policy code, nothing naming the policy, and a daemon then waited on
forever). 0073 wraps `mac_cred_label_update_execve`'s two `mac_error_select` calls: one line per (executable, policy,
error), at most 200 per boot (`oneios-mac-exec: NAME: policy P refused the credential update (error E)`), and with
`oneios-mac-exec-skip=NAME[,NAME...]` a Sandbox refusal for those executables is ignored (they run unsandboxed).
Other policies are never skipped. Applies cleanly to xnu-12377.121.6 (checked with `patch -p1 --dry-run`); the kernel
is not rebuilt here, so the first boot with it proves it.

## gpu/: the blobs' kinds and ages, `oneios-cpu`'s span (hang, 2026-11-13; the archive, not a numbered patch)

No XNU source changes, so no patch in the series: `oneios-tool kernel gen gpu` compiles a staged
`DroidVMVirtioGpu3D.cpp` (`staged/gpu.rs` `GPU3D`: weak hooks at a blob's creation, deferred close and release), and
`gpu/OneiOSAdreno.cpp` keeps a table of the live blobs (24,576 at most) and prints `oneios-gpu-kinds:` and
`oneios-gpu-ages:` per client with the GPU report (`docs/gpu.md` 5.1: own blobs in the task or the kernel, mappable;
wired by the VM tag of the caller's mapping; sizes under 1 MiB; ages; closed blobs still held). `oneios-cpu:` now divides
by the time measured since its last walk and prints those seconds (it divided by the nominal 10 s: a late report in a
stall inflated every share). Built into the kernel of 0066's boot B and booted on the PC (no 3D there: the hooks are
never called, the table is never made; the `oneios-cpu` lines are). Not run on the phone.
Since 2026-11-14 (fix-thermal-log) an `oneios-cpu-sys:` line follows each `oneios-cpu:` line with the same processes'
kernel time (`docs/gpu.md` 5.1); compiled alone with the kernel build's own flags, not yet in a built kernel.
Since 2026-11-15 (fix-host-overhead) `oneios-cpu:`'s "all" is the processors' busy time (the span times the CPUs, less
the time they idled: hosted 0075's `hosted_processors_idle_mach`), and each process's share is capped at it
(`gpu/cpu_window.h`, the same file runtime/xnuhost's host tests check). The cause of a window over 800 % on 8 vCPUs,
besides the old nominal divisor: recount adds a thread's time to its task only when the thread changes state, so time
from earlier windows lands whole in the window where a long-running thread finally switched, and "all" was the sum of
those deltas with no bound. A process's lump can still land in one window, but never past what the CPUs did in it.
Since 2026-11-15 (fix-hapticd) the report thread also runs when no Metal accelerator is published (a host with no 3D:
the PC under qemu-aarch64), so a PC boot has `oneios-cpu:` lines too; its GPU lines stay quiet there (nothing submits).

## 0075-host-overhead-per-cpu-stats-perf-hint.patch (fix-host-overhead, 2026-11-15)

From the phone session of main 3233fed (30 s): `1021984 user stays; 684514 syscalls (bsd 473429, 26066040 us; mach
211370, 8850591 us ...); 330746 faults, 49701 filled from the tables (11417628 us), 281312 to vm_fault (6309604 us),
281229 refilled; ... pmap: user maps 331008, unmaps 414758 ... TLB lock taken 232732, 2775 waited (125098 us waiting
...)`. What the patch changes:

- **The counters are per vCPU.** `hosted_user_stats` (runs, syscalls, faults, ...), the audit tick (an atomic add on every
  return to user mode) and 0041's per-call counters (`hosted_perf`, atomics on shared lines) were written by every vCPU on
  every stay: about 34,000 stays a second on the phone, each taking the line from the vCPU that wrote it last. Now an array
  of one 128-byte-aligned set per vCPU; the report adds them up.
- **The fill's time is its own.** The fill runs with interrupts on, and the interrupt that ended the stay is often taken
  there, with its preemption: the thread then waited while other threads ran, and that was counted as the fill's. 49,701
  fills "took" 11.4 s per 30 s (fill_t also counts the 281,312 attempts that went on to vm_fault: 34 us each on average),
  against 22 us per vm_fault. A fill during which the thread was switched out (`thread->c_switch` moved) is now counted
  apart (`fills switched out N`) and not timed. Nothing in the fill's own work changed: the number is now honest.
- **A kernel entry made again unchanged maps nothing in the host.** `pmap_enter_options_addr` reads the kernel's leaf
  entry before and after the enter (`hosted_kernel_pte`); when it is the same valid entry, its host mapping exists (made by
  `hosted_kernel_enter` when the entry was made, and a flush maps a still valid entry again at once), so no `kernel_map`:
  each one is an mmap in xnuhost with its mmap_lock taken for writing, which holds every vCPU's page faults meanwhile. The
  PC's idle boot made 220,270 kernel maps per 30 s with 1,468 kernel unmaps. The count: `kernel entries made again
  unchanged N (no host map)`. Measured on the PC boot (2,900,519 kernel maps in 2,400 s): 0, so there the kernel maps are
  new entries and the guess was wrong; the check stays (one walk per kernel enter) for the phone's count.
- **The hosted CLPC's hint** (`hostcall.h` `perf_hint`, ABI unchanged: a reserved word of `struct xh_cpu`): before each
  user stay the kernel writes the class of the thread (`thread_get_perfcontrol_class`, darwin background from the task's
  policy): realtime, UI and above-UI floor 1024, user-initiated 768, utility and background (and darwin-background) no
  floor and, since 2026-11-16, no ceiling of ours (fix-host-overhead's 512 ceiling slowed chronod's widget extensions;
  the owner's no-caps rule ended it). xnuhost's `thread_run` turns it into the uclamp of the Linux thread that runs the user code
  (`docs/booter.md` 2.6a, 2.6b). RunningBoard's background and suspended roles reach it through the task's QoS clamp. The
  same word is the role of the submitting thread for host code on the vCPU (the GPU path, fix-gpu-perf). `perf hints N`
  counts the changes.
- **`hosted_processors_idle_mach`** for the oneios-cpu window (above).
- **The GPU path's CLPC signal** (fix-gpu-perf #42 declares both weak in `gpu/OneiOSAdreno.cpp`, this defines them):
  `oneios_clpc_thread_role(thread)`, the task's effective role (`TASK_POLICY_ROLE`, RunningBoard's), darwin background
  as `TASK_DARWINBG_APPLICATION`, a realtime thread of a task without a role as `TASK_GRAPHICS_SERVER`; and
  `oneios_clpc_frame_deadline(thread)`, the deadline of the thread's work interval as its last notify gave it
  (`kern_work_interval_notify` stores it in the interval, `wi_hosted_deadline`; 0 outside one). Compiled with the tree
  and built into the kernel; on the PC (no 3D) nothing calls them.

The report's new line: `oneios-perf:   0075: fills switched out N (not in the fill time); kernel entries made again
unchanged M (no host map); perf hints H`. Built and booted on the PC (qemu-aarch64; before/after in `docs/booter.md`
2.6c); not run on the phone. On the phone: the 0075 line, the fill time per fill against before, `kernel maps` in the
pmap line, and xnuhost's `perf:   queue:` and `thermal: 30 s: host CPU ... sys ...` lines.

## 0089-smp-scheduler-init-completed.patch (fix-hosted-smp-scheduler-init, 2026-11-23)

The fault: 0085's E -> P spill did nothing on the phone. From `oneios_board_late_start` it printed `oneios-edge: not all
CPUs are up yet: the edges stay XNU's`, long after all 8 vCPUs had entered the kernel; moved to the end of
`sched_cpu_init_completed` (main `6376994`), it printed nothing at all (the boot of 2026-11-23 02:16).

Cause: `sched_cpu_init_completed` never ran. XNU calls it through `ml_cpu_init_completed` once every CPU has been
registered (`ml_processor_register`) and booted (`processor_boot`). Its only arm64 caller is AppleARMSMP
(`iokit/Kernel/arm/AppleARMSMP.cpp`, all under `USE_APPLEARMSMP`), which this board (BCM2837's board config) does not
build. Here UniXNU's ArmCpu registers each vCPU, and `ml_processor_register` boots it itself (its `!USE_APPLEARMSMP`
branch). ArmCpu calls `ml_cpu_init_completed` only with its boot-arg `armcpu-edge=1`, which nothing sets (its
`processor_start` call is a no-op in this XNU, `processor_start_from_kext`). Apple's AppleARMPlatform imports the
function too, but its CPU driver does not run here. So `pcs_init_completed` stayed false all session, and the whole
completion step never ran: the Edge scheduler's default edges and each pset's `max_parallel_cores` and
`max_parallel_clusters` (`sched_edge_cpu_init_completed`), the realtime spill rules (`rt_init_completed`), the wait for
every CPU (`check_all_cpus_are_done_starting`), the `sched_update_powered_cores` thread, and 0085 at its end.

What the patch changes (`XNU_HOSTED`):

- `osfmk/arm64/machine_routines.c` `ml_processor_register`: after its `processor_boot`, `hosted_cpu_booted(processor)`
  (`osfmk/arm64/hosted/hosted_smp.c`) counts the boots. The last of `ml_get_topology_info()->num_cpus` starts a kernel
  thread (`oneios_cpu_init_completed`, `MAXPRI_KERNEL`) that calls `ml_cpu_init_completed`, as AppleARMSMP does after
  its `processor_boot` loop. A thread, not the caller: the caller is ArmCpu's start, which after `ml_processor_register`
  still sets the IOCPU's number and state, and the step waits for every vCPU to reach `processor_up`. It is not
  called when `machine_info.logical_cpu_max` differs from that count (`sched_cpu_init_completed` asserts that every one
  of `logical_cpu_max` CPUs is online), and not with `oneios-smp-complete=0` (the old way).
- `ml_cpu_init_completed`: exactly once. `hosted_cpu_init_completed_first` lets the first call through; a later one
  (ArmCpu's, with `armcpu-edge=1`) is one log line instead of the scheduler's `sched_cpu_init_completed called twice`
  panic.
- `osfmk/kern/processor.c`: `cpu_boot_timeout_secs` 10 s instead of 1. The completion step now waits for each vCPU
  (`processor_wait_for_start`) and panics on a timeout, as on an iPhone; a vCPU is a host thread that xnuhost makes at
  PSCI CPU_ON and One UI's scheduler runs beside its own load (under qemu-user, an emulated one). The boot-arg still
  sets it.

The assertions of the step hold here: all 8 processors are booted before it (the count), each is in
`pcs_effective.pcs_online_cores` once it ran `processor_up` (the wait comes before the asserts), `ml_cpu_can_exit` is
false for every CPU without `USE_APPLEARMSMP` (so `pcs_required_online_system` is all of them: no vCPU is ever powered
down), and no `processor_boot` comes after (`processor.c` asserts `!sched_is_cpu_init_completed()` there).
`sched_edge_config_verify` is advisory on this board (UniXNU's patch). What else changes once `pcs_init_completed` is
true: `sched_override_available_cores_for_sleep` no longer panics ("Attempting to sleep before all CPUS are
registered"), and the recommended cores are masked with the (full) powerdown-recommended set.

Lines: `oneios-smp: all 8 CPUs booted (the last cpu N): ml_cpu_init_completed (the scheduler's completion step) on
its own thread`, then 0085's `oneios-edge: E -> P migration and steal allowed on ...`, then `oneios-smp: the
scheduler's completion step done in M ms (every CPU running; pcs_init_completed 1)`. M is the margin against the
10 s timeout. A second call: `oneios-smp: ml_cpu_init_completed called again ...`.

Not folded into 0085: it is its own cause (the completion step), and it changes more than the spill (the Edge
defaults, the realtime rules, the powered-cores thread, the sleep path); 0085 stays the spill alone.

Tested (build laptop, 2026-11-23): written by the fix-hosted-smp-scheduler-init helper as 0088, renumbered 0089 (0088 is the
CMCapture model folder). `HOSTED_OUT=combo3 ONEIOS_CRYPTO=original kernel/build-hosted.sh` with 0084-0089: 174 patches, `xnu.macho`
sha256 `ae21dcbf...`, releasable; the prelink: `kernel.kc` sha256 `988c2a7b...`, audit 2711 paired, 93 on the stub, 0
failures; `prelink stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8; the `oneios-smp:` strings are in the kernel.
Not booted under qemu (the owner asked for the combined phone boot first); staged on the phone 2026-11-23 for that boot.

On the phone (2026-11-23 03:28, kernel `988c2a7b`): `oneios-smp: all 8 CPUs booted ...`, `oneios-edge: E -> P migration
and steal allowed on 6 edges ...`, `oneios-smp: the scheduler's completion step done in 10 ms (... pcs_init_completed
1)`. vCPU 2-7 carried work (22-38% idle where they were 80-99%), and the threads went back and forth between the
clusters: 0091.

## 0091-edge-no-pullback-ipi-counts.patch (fix-fps-scheduler-migration, 2026-11-23)

The fault: with 0089, page switches felt slower than in the boots before, and the host did far more work for the same
screens. xnuhost's lines of the 2026-11-23 03:28 boot against the boot before (0085 inactive), per 30 s: task traps
48.8k/s against 17-18k/s, `release: N iOS threads put with another vCPU's core (sched_setaffinity)` 70,200 against
about 15,000, `kick` 24,419 (mean 136 us, p99 3.7 ms) against about 950, vCPU futex sleeps 1.33 million against
about 130,000; the host at 567-711% of 800 with the SoC at 95 C (thermal "heavy" for 85 s). The work itself spread as
0085 meant (every `oneios-cpu:` line "all 800%" while apps started, the RPC round trip 645 us against 55,786 us, a woken
thread's wait for its IPI 4.2 ms against 345 ms); the moves and kicks did not have to.

Cause (`osfmk/kern/sched_clutch.c`, read in this tree): once the completion step has run, the Edge scheduler takes a
spilled thread back to its preferred cluster at once, in three places. An E CPU that goes idle and finds a P CPU
running a thread that prefers E sends that CPU a rebalance IPI (`sched_edge_balance`, from `processor_idle`; until it
does, `sched_edge_processor_idle` returns no thread instead of stealing); a P CPU's `csw_check` preempts such a thread
when the E cluster's load metric is 0 (`sched_edge_thread_avoid_processor`: "compaction") or when any cluster of its
preferred type has that load ("running rebalance"). With two E vCPUs that go idle and busy thousands of times a
second and 0085's weight 0 sending the threads to P again, a thread rarely ran twice on the same vCPU: 70,200 moves
against about 131,000 dispatches in the same 30 s (the `wake:` line's 52,376 plus 78,772 others). On an iPhone the IPI
and the move cost about a microsecond; here an IPI to a busy vCPU is a kick of the iOS thread it runs (a signal; the
`kick` line), each move a `sched_setaffinity` of that thread to the new vCPU's core (`release:`), and the thread
lands on an A520, about half an A720's speed.

What the patch changes (`XNU_HOSTED`; `oneios-edge-pullback=0`, the default):

- `sched_edge_balance`: an E CPU going idle sends no rebalance IPI; it counts the case when a spilled thread was there
  to take (`sched_edge_foreign_running_thread_available`, the lock-free scan XNU itself uses).
- `sched_edge_processor_idle`: an E CPU then goes on to steal by the edges' weights (XNU's P -> E edge: 64 us of
  scheduling latency, steal allowed) instead of returning no thread for the rebalance.
- `sched_edge_thread_avoid_processor`: a thread that prefers E, running on a P CPU, is not preempted by the
  compaction and running-rebalance rules; it runs until it blocks or its quantum ends, and its next wake-up places it
  by the edges again (E when E has room). The rules above them (a bound thread, an edge that no longer allows it, the
  shared-resource policies, realtime, stir-the-pot) are unchanged.
- A thread that prefers P and runs on E (the UI's threads when P was full) is still pulled to an idle P CPU: only
  the move from a P CPU to an E CPU is left out.
- `sched_ipi_action` (`osfmk/kern/sched_prim.c`): each IPI the scheduler sends is counted by its event (bound thread,
  preempt, SMT rebalance, spill, rebalance, realtime preempt) and by whether the CPU was idle or busy.
- `oneios-edge-pullback=1` is XNU's way (the IPIs and preemptions are made, and counted).

The line, every perf period (`osfmk/arm64/hosted/hosted_smp.c` `hosted_edge_report`, after 0081's): `oneios-perf:
0091: spilled threads kept on P: N pull-back IPIs not sent, M preemptions not made; pull-back IPIs sent K
(oneios-edge-pullback=0); scheduler IPIs to idle/busy CPUs: preempt a/b, spill a/b, rebalance a/b, realtime a/b, bound
a/b, other a/b`. The busy counts are the kicks the scheduler asked for; xnuhost's `kick` and `perf:   queue:` lines say
what they cost.

Not changed: 0085's weights (default and higher at 0: the spill that took the RPC round trip from 56 ms to 0.6 ms),
the steal of an idle P CPU from E, the UI's P preference. An A/B without a rebuild: `oneios-edge-pullback=1` against
the default in two boots with the same screens.

Tested (build laptop, 2026-11-23): `HOSTED_OUT=fps ONEIOS_CRYPTO=original kernel/build-hosted.sh` with 0084-0089 and 0091 (no 0090 in this tree), `xnu.macho`
sha256 `9a9e0a3c...`; the prelink: `kernel.kc` sha256 `ca1606e5a804383c426cc486756622779398d999699f583164434eca746fe966`, audit 2711
paired, 93 on the stub, 0 failures; `prelink stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8; the `0091:`
line and the `oneios-edge-pullback` boot-arg are in the kernel. `git apply --check` in a tree of 0001-0089 with the camera
helper's 0090 applied (`t3/camera-preview-stream-fix`, `0090-camera-plugin-boot-addon.patch`, only `bsd/kern/kern_exec.c`):
0091 applies after it. Numbered 0091 for that 0090. Not booted under qemu or on the phone yet. On the phone:
the `0091:` line (pull-backs not sent; preempt IPIs to busy CPUs), and xnuhost's `release:` and `kick` lines back near
the boot before 0089 (about 15,000 moves and 950 kicks in 30 s) while `perf: cpuN:` still shows vCPU 2-7 busy.

## 0086-audio-tunings-actuator-chain.patch (fix-audio-volume-haptics, 2026-11-22)

The fault: no haptic is felt. With 0078 audiomxd's haptic server starts and plays, and the Actuator device runs I/O,
but every period is silence (`ONEIOS HAPTIC: counters: ... 61920 periods (309600 ms), 0 with samples, 0 loud`;
audiomxd's `RTAID [ ... node=Actuator-Output ... ] -- [ rms:[-120.000000], peaks:[-240.000000] ]`). VirtualAudio
makes the Actuator's virtual stream with the DSP chain `d42_actuator_general` and finds no strips file for it:
`RoutingSettings_Aspen.cpp:700 Cannot find strips file oneios,xnuhost/VAD/d42_actuator_general`. The chain turns
the haptic synth's 2-channel stream into the actuator's one channel; the iPhone's is
`/Library/Audio/Tunings/AID8022/VAD/actuator_general.{austrip,dspg}` (in 2 -> AUHapticsProtection -> 1 ->
AUVolumeForHaptics -> out; AID8022 is the V54's `/product/audio acoustic-id`). `docs/hardware.md` section 5, "The
Actuator played silence".

What the patch changes (`bsd/kern/kern_exec.c`, `XNU_HOSTED`, in 0078's step before launchd):
`oneios_audio_tunings_folder()` makes `/private/var/oneios/addons/AudioTunings/oneios,xnuhost` a folder of links
instead of 0078's one link to the board (an existing link there is removed first; entries already there are kept):
- `Haptics -> ../V54/Haptics` (`../NAME/Haptics` with `oneios-audio-tunings=NAME`): the preset, as 0078;
- `VAD/d42_actuator_general.austrip -> ../../AID8022/VAD/actuator_general.austrip` and the same for `.dspg`
  (`oneios-audio-tunings-vad=0`: not made).
The links resolve in 0078's read-only union over `/Library/Audio/Tunings` to the sealed folders; nothing of Apple's is
copied. After the mount the step looks the strip up through `/Library/Audio/Tunings`. One line (replaces 0078's):
`oneios-audio-tunings: /private/var/oneios/addons/AudioTunings over /Library/Audio/Tunings: oneios,xnuhost/Haptics ->
V54/Haptics, oneios,xnuhost/VAD/d42_actuator_general -> AID8022/VAD/actuator_general (N entries made), the Actuator's
strip visible; stage 5, status 0 (...)`; an error: `oneios-audio-tunings: oneios,xnuhost's folder: error N (0078's
link, if there, kept)`. The first boot of a store with 0078's link says 5 entries made (the folder, Haptics, VAD and
the two strip links), later boots 0.

Numbered 0086 (0085 is the Edge spill patch): 0084 is the camera helper's MobileGestalt cache patch, which adds a function after 0078's; the two
apply in either order (checked with `patch --dry-run` on the 0083 tree, both orders).

Tested (Mac, 2026-11-23): `HOSTED_OUT=audio kernel/build-hosted.sh` applied the series with 0086 (962 s, `xnu.macho`
sha256 `dbf9fc9f...`, no warning in the new code); `KERNEL=out/kernel/current-hosted-audio/xnu.macho
OUT=out/kernel/audio-24A446 kernel/prelink/build.sh`: `kernel.kc` 96,845,824 bytes, sha256 `a50202ea0aa3a71c...`,
audit 2712 paired, 0 failures; `prelink stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8. Not on the phone. The
lines that prove it on the phone: the `oneios-audio-tunings:` line above with `the Actuator's strip visible`; in iOS's
log no `Cannot find strips file oneios,xnuhost/VAD/d42_actuator_general`, RTAID's `node=Actuator-Output` above -120 dB
while a haptic plays; `ONEIOS HAPTIC: counters: ... N with samples ... N requests to the motor` and xnuhost's
`haptics: 60 s: ... +N played` with N > 0.

## 0085-edge-e-to-p-spill.patch (fix-launch-control-center-fitness, 2026-11-22)

The owner's report (main `23561aa`, kernel 0082 + 0083 + codec): "we are close to 120 Hz but these laggy parts need
fixes": app opening animations lag, Control Center is laggy, Fitness opens to a black screen. iOS's log of the same
boot later (`s9b-ioslog`): SpringBoard 90 hangs (214.9 s in all, the longest 21.08 s, 29 over 1 s) and chronod 126
watchdog kills of widget extensions that did not answer in time (`getAllDescriptors`, timelines; 5 to 30 s of wall time).

What was found (`out/session-logs/2026-11-22/kbd-debug/xnuhost-s9.log`, `-s8-final`, `-s6-final`; `s9-ioslog`,
`s9b-ioslog`; the backboardd samples of `live10.log` with `oneios-tool log stacks --proc backboardd`):

- **The render server is not GPU-bound.** `gpu: 10 s level:` while it animates: 200-320 frames in 10 s, the frame
  interval 43-82 ms, GPU time at the top 1.4-5.6 ms (over the 8.3 ms budget only in a few frames); the display helper
  posts each frame in 10-13 ms (`display: 10 s:`).
- **Two vCPUs do the work and six wait.** xnuhost's `perf: cpuN:` lines, every 30 s period after the first frame, in
  all three boots: vCPU 0 and 1 (E, the A520s) 0% idle; vCPU 2 10-28%, 3 5-17%, 4 2-13%, 5 1-8%, 6 0-7%, 7 (the X4)
  0-5% busy, i.e. 85-99% idle, the fastest core the most idle of all.
- **Why.** The kernel is AMP (`droidvm-amp`: an E and a P processor set, the Edge scheduler). DroidVMCpufreq
  (`DroidVMCpufreq: thread groups prefer cluster 0 (E), classes 0x188 cluster 1 (P)`) gives every thread group the E
  cluster and only the UI, above-UI and realtime classes the P cluster. XNU's default edges
  (`osfmk/kern/sched_clutch.c` `sched_edge_cpu_init_completed`): P -> E `weighted_spill`, **E -> P `no_spill`** (no
  migration, no steal). On an iPhone CLPC changes the edges and the groups' clusters as the load changes; here no CLPC
  runs. So every default, user-initiated, utility and background thread stays on the two A520s however idle the P
  cores are: daemons and XPC services an app launch waits on, an app's workers, widget extensions, and in the render
  server metal2vulkan's GPU submission thread (a default-class thread, DroidVMCpufreq's own comment): the render thread
  waits for it every frame (`CA::OGL::MetalContext::flush` -> `dispatch_group_wait` in the plug-in, `live10.log`).

What the patch changes (`osfmk/arm64/hosted/hosted_smp.c` `hosted_sched_edge_spill`, called at the end
of `sched_cpu_init_completed` in `osfmk/kern/sched_prim.c`, `XNU_HOSTED`): once all CPUs are up
(`sched_is_cpu_init_completed`; until 2026-11-23 the call was in `oneios_board_late_start`, which on the phone ran before
that point: the boot of 2026-11-23 logged `oneios-edge: not all CPUs are up yet: the edges stay XNU's`, so the edges
were never opened; and on this board `sched_cpu_init_completed` itself ran only since 0089, so the 02:16 boot with
the call there printed nothing), `sched_edge_matrix_set` opens the E -> P edges: migration and steal allowed for the
fixed-priority, foreground, user-initiated and default buckets at weight 0, utility at 64 and background at 1000. The
weight is compared with the clusters' load, their average scheduling latency in us (0 with an idle CPU): a thread goes
to P when P has an idle CPU or waits less, background only when E's threads wait a millisecond longer (RunningBoard
clamps a widget extension or a suspended app to background QoS). A thread still starts on its preferred cluster when
that has a free core. P -> E and the realtime edges stay XNU's. `oneios-edge-spill=0` is the old way, `=1` keeps
background on E (an iPhone's rule), `=2` is the default. One line: `oneios-edge: E -> P migration and steal allowed on
6 edges (1 E and 1 P clusters): fixed-priority, foreground, user-initiated and default at weight 0, utility at 64,
background at 1000 (us of scheduling latency; oneios-edge-spill=2; XNU's default: none)`.

What it costs: background work may now run on the A720s and the X4 when the A520s are behind (more power and heat
than before; `thermal:` lines watch it, and xnuhost's thermal masks still apply).

Fitness is not a render failure (same logs): SpringBoard logs `scene content state changed: ready` for it (its first
frame was committed), the app is active (deactivation reasons 0) and in dark mode, and it logs `Waiting to show
onboarding until initial queries complete`. Its first screen waits for fitcored's Fitness+ queries
(`WorkoutPlanClient.queryActiveWorkoutPlan ended in 82.3 s`, `UpNextQueueClient.queryUpNextQueue ended in 80.4 s`,
`ServiceSubscriptionClient.fetchServiceSubscription ended in 93.3 s`), which go through AppleMediaServices' bag with no
network (`Network is down`, Wi-Fi joined 0) and no storefront (`AMSErrorDomain Code=205`); `CA Telemetry timedout after 20
seconds due to app launch has not reached all responsive milestones`; then the onboarding comes (`onboarding
coordinator phase did change: 1 ... is presenting onboarding: 1`). The services it looks up and does not find
(amsengagementd, itunescloudd's in-app messages, fairplayd) fail at once (`error = 3`); they are the daemon policy's
on purpose. This patch takes the CPU part out (fitcored and healthd are default and utility threads); the network part
stays until the guest is on Wi-Fi.

Tested (Mac, 2026-11-23): `HOSTED_OUT=anim kernel/build-hosted.sh` applied the series with 0085 and built `xnu.macho` in
447 s (25,646,672 bytes, sha256 `555a98d6...`; `_hosted_sched_edge_spill`, `_sched_edge_matrix_set` and the four
`oneios-edge:` texts are in it; no warning in the new code); no reference kernel (it does not link since 0074, see 0083).
`KERNEL=out/kernel/current-hosted-anim/xnu.macho OUT=out/kernel/anim-24A446 kernel/prelink/build.sh`: `kernel.kc`
96,845,824 bytes, sha256 `7b1057e2...`, audit 2,712 paired, 92 on the stub, 9 data unpaired, 0 failures; `prelink
stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8. Not booted yet. On the phone these lines prove it: the
kernel's `oneios-edge: E -> P migration and steal allowed on 6 edges (1 E and 1 P clusters) ...`; xnuhost's `perf:
cpuN:` lines with vCPU 2-7 busy whenever vCPU 0-1 are (not 85-99% idle beside two 0%-idle vCPUs); `gpu: 10 s level:`
during an app launch and Control Center with a frame interval near the GPU time (not 43-82 ms); `oneios-tool ioslog
health` with SpringBoard's hangs and chronod's watchdog kills far under 90 (214.9 s) and 126; `thermal:` lines for the
cost.
