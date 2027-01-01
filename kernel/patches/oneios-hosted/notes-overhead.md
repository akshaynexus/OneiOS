# Job policy and resource costs

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

- [0092-enable-jobs-policy.patch (enable-jobs, 2026-11-23)](#0092-enable-jobs-policypatch-enable-jobs-2026-11-23)
- [0093-telemetry-jobs-off.patch (telemetry-jobs-off, 2026-11-23)](#0093-telemetry-jobs-offpatch-telemetry-jobs-off-2026-11-23)
- [0094-osanalytics-agent-off.patch (osanalytics-agent-off, 2026-11-23)](#0094-osanalytics-agent-offpatch-osanalytics-agent-off-2026-11-23)
- [0095-thread-call-cpu.patch (thread-call-cpu, 2026-11-23)](#0095-thread-call-cpupatch-thread-call-cpu-2026-11-23)
- [0096-telemetry-jobs-switch.patch (integration-switches, 2026-11-23)](#0096-telemetry-jobs-switchpatch-integration-switches-2026-11-23)
- [0097-wired-owners-pressure-order.patch (fix/wired-names, 2026-11-23)](#0097-wired-owners-pressure-orderpatch-fixwired-names-2026-11-23)
- [0098-disable-allowed.patch (fix/disable-allowed, 2026-11-24)](#0098-disable-allowedpatch-fixdisable-allowed-2026-11-24)
- [0100-kill-reason-line.patch (fix/disable-allowed, 2026-11-24)](#0100-kill-reason-linepatch-fixdisable-allowed-2026-11-24)
- [0101-unmap-fanout.patch (fix/unmap-fanout, 2026-11-24)](#0101-unmap-fanoutpatch-fixunmap-fanout-2026-11-24)

## 0092-enable-jobs-policy.patch (enable-jobs, 2026-11-23)

**Why.** The daemon policy (`userland/config/daemons.toml`) disabled vphone's lists: the groups base (126 jobs),
extra (4) and signin (2), and fairplayd.H2. On the phone's Rust-runtime boot of 2026-11-23 "Add New Wallpaper" loaded
forever: PosterBoard's `ATXFaceSuggestionClient` looks up `com.apple.proactive.FaceSuggestions.xpc` (duetexpertd's),
launchd answers `No such process`, PosterBoard logs `_pushFaceGalleryConfigurationUpdate: no gallery received? Erroring
out` (07:38:51 UTC) and never asks again. The same boot's other failed lookups were the same kind: `kvsd` (syncdefaultsd)
50 times, `replicatorservices` 30, `mobilemail.services.xpc` 27, `proactive.infoSuggestion.xpc` 10, `nfcd.hwmanager` 127.
The owner asked for every job but the crash loops. Since then the three groups are off by default, duetexpertd is in
`[keep]` and fairplayd.H2 left the hardware group; a new seed disables only the replace jobs, aned and the loops.

**What.** A Data store made from an older seed still has those 134 jobs in its `disabled.plist`. 0044's
`oneios_jobs_enable` gets a built-in default list (`oneios_jobs_enable_default`: analyticsd and navd as before, then the
134, 3.4 KiB; the buffer is a static 4096 bytes, since the function runs once before launchd's exec). `oneios-enable-jobs=`
still replaces the list (`-` for none). It logs one line per job it enables and one summary line, not one line per label:

```text
oneios-jobs: com.apple.duetexpertd: enabled in disabled.plist (it was disabled)
oneios-jobs: 134 of 136 labels enabled in disabled.plist, 2 not disabled there (0092)
```

The next boot after that shows `0 of 136 ... 136 not disabled there` (118 and 120 since 0093 took the telemetry
jobs out of the list). 0053's disable list runs after it, so the
crash loops stay off. `tools/oneios-tool/crates/oneios-tweaks/tests/roottweak.rs`
(`policy_the_kernels_enable_list_is_what_the_policy_runs_again`) checks that the list is the policy's.

**Watch in its first boot:** fairplayd.H2 (droidvm saw its services hang lockdownd and accountsd on the iPad without the
FairPlayIOKit kext; this kernel does not carry it either), and `oneios-cpu` / `oneios-mem` for the jobs that run again.
A job that loops goes back with `boot-args-add=oneios-disable-jobs=` (0053's list and it) and then into the policy's
loops group.

## 0093-telemetry-jobs-off.patch (telemetry-jobs-off, 2026-11-23)

**Why.** In the session of 2026-11-23 18:24 (kernel 0092, `out/session-logs/2026-11-23-mac-s1824/`) the host ran at
700-735% of 800 and every guest CPU was busy (`oneios-cpu: ... (all 800%)`). After the Wi-Fi join osanalyticshelper
used 55-103% of a CPU for minutes (`oneios-cpu`; `oneios-top: osanalyticshelper[259] cpu 82%, 95384 traps 13753485 us:
vm_fault 70895 (10449945 us)`), after a `brk` trap (`tasks: pid 26474 ... insn 0xd4200020` at 83764.8; which process is
not in that log) and ReportCrashService. 0092 had enabled the analytics and telemetry uploaders of vphone's base list
too. The owner: turn off what a session does not need, analytics and crash-report submission.

**What.** The daemon policy has a new group, `telemetry`, on by default (`userland/config/daemons.toml`: osanalyticshelper,
out of `[keep]`, and 16 analytics, telemetry and diagnostics jobs out of base). For a Data store from an older seed:
0053's default disable list (`oneios_jobs_disable_default`, 0.6 KiB in a static buffer of 1024) is the loops and the
telemetry group, and 0092's enable list loses the 16 (otherwise 0092 enabled them and 0053 disabled them again: two
writes of `disabled.plist` at each boot). ReportCrash stays: it writes a crash's `.ips` itself (24A446's OSAnalytics:
`+[OSALog createForSubmission:metadata:options:error:writing:]` with a writing block does not go through
osanalyticshelper). `oneios-disable-jobs=` still replaces the list. The first boot logs:

```text
oneios-jobs: 118 of 120 labels enabled in disabled.plist, 2 not disabled there (0092)
oneios-jobs: com.apple.osanalytics.osanalyticshelper: disabled in disabled.plist (it was not)
oneios-jobs: com.apple.analyticsagent: disabled in disabled.plist (it was enabled there)
```

`tools/oneios-tool/crates/oneios-tweaks/tests/roottweak.rs` checks both lists against the policy
(`policy_the_kernels_enable_list_is_what_the_policy_runs_again`, `policy_the_kernels_disable_list_is_the_loops_and_the_telemetry`).
Built on the Linux laptop with `ONEIOS_CRYPTO=original` (xnu.macho `22bf1532...`, 471 s) and prelinked (`kernel.kc`
`40eb1263...`: audit 0 failures, stubs-check 666 good, 0 bad), with the Wi-Fi signal change of `net/`; not booted
yet. **Watch in its first boot:** no
osanalyticshelper in `oneios-cpu`; a crash still leaves an `.ips` under `/private/var/mobile/Library/Logs/CrashReporter`.

## 0094-osanalytics-agent-off.patch (osanalytics-agent-off, 2026-11-23)

**Why.** The session of 2026-11-23 20:23 ran 0093 (`kernel.kc 40eb12633c45`, `out/session-logs/2026-11-23-mac-s2023/`):
`oneios-jobs: com.apple.osanalytics.osanalyticshelper: disabled there already`, and still `osanalyticshelper[268]` at
15-49% of a CPU from about 91120 to the return (`oneios-cpu: ... osanalyticshelper[268] 49%`; `oneios-top:
osanalyticshelper[268] ... 55341 traps ... vm_fault 29005`). 24A446 has two jobs that run
`/System/Library/CoreServices/osanalyticshelper` (all 661 plists of `os.img`'s `/System/Library/LaunchDaemons` read with
`oneios-tool image apfs-copy` and `plistutil`): `com.apple.osanalytics.osanalyticshelper` (`server-init`, the Mach
services) and `com.apple.osanalytics.osanalyticshelper.agent` (`agent-init`, `LaunchEvents` `com.apple.notifyd.matching`
`com.apple.trial.NamespaceUpdate.STEEL_ROSE_CHECK_IN_COHORT`: a Trial namespace update, which comes after the network is
up). 0093 disabled only the first.

**What.** 0093's `oneios_jobs_disable_default` gets `com.apple.osanalytics.osanalyticshelper.agent` (0.6 KiB of its
1024), and the daemon policy's telemetry group has it (18 labels; `userland/config/daemons.toml`), so a new seed's
`disabled.plist` has it too. `roottweak.rs` reads 0094's added label with 0093's list and checks them against the policy.
Tested: `cargo test -p oneios-tweaks` on the laptop. **Watch in its first boot:** `oneios-jobs:
com.apple.osanalytics.osanalyticshelper.agent: disabled in disabled.plist (it was not)`, and no osanalyticshelper in
`oneios-cpu` after the Wi-Fi join.

## 0095-thread-call-cpu.patch (thread-call-cpu, 2026-11-23)

**Why.** 0051's `kernel_task` line names threads, and a thread call thread runs any callout of its group. In the session
of 2026-11-23 20:23 (`out/session-logs/2026-11-23-mac-s2023/`) the top of it was `thread call high #2 26553870` us in a
30 s period (88% of a vCPU; `thread call high #1 14734207` in another, `thread call high #2 27749056` in the 18:24
session), with every vCPU busy. The high group runs every `thread_call_allocate()`d callout: Mach timers (`mk_timer`),
BSD `timeout()`, IOKit power management, the kexts' own calls. Nothing named the one that used the CPU.

**What.** `thread_call_thread` (`osfmk/kern/thread_call.c`) takes the thread's CPU time (`recount_current_thread_time_mach`,
read with interrupts masked: `hosted_tc_cpu_now`) and the wall time around each callout and adds them to the callout
function's slot (256, open addressing on the unslid address, lock-free counters; `table full` in the line when a function found no slot). The oneios-perf report prints,
after 0051's line:

```text
oneios-perf:   thread calls: 91234 callouts, 26553870 us of CPU (88% of a vCPU), 30 functions; most: 0xfffffff007a1b2c4 81234 x 310 us (wall 320, max 9000) ...
oneios-perf:   thread calls, more: 0xfffffff00ac32420 21 x 124 us (wall 145, max 882) ...
```

Each line stays under 240 characters (the console copies a printf through a 256-byte buffer); the functions that do not
fit go on `thread calls, more:` lines, 2 or 3 lines in all. The 8 functions with the most CPU in the period: the count, the mean CPU, the mean wall (above the CPU: the callout
blocks), the longest callout's CPU. Name an address with `oneios-tool sym kernel --kc kernel.kc --kernel xnu.macho
--slide 0 ADDR` (the address is unslid). Cost: two clock reads, two masks of interrupts (a store to the hosted CPU's
word each, no host call) and four atomic adds per callout. **Watch in its first boot:** the line every 30 s; the
function behind `thread call high #2`, then a fix of that cause.

**The panic of its first version (fixed 2026-11-23, fix/tc-recount-ints).** The first 0095 read the CPU time right
after `enable_ints_and_unlock()`, and `recount_current_thread_time_mach()` asserts interrupts off (recount.c:753: an
interrupt between its read of the thread's total and of the CPU's last snapshot makes the sum wrong). The phone,
2026-11-23 22:16 (kernel.kc `72a3e56f`, the integration build, takeover mode), 7 s after xnuhost's start, on cpu0:
`panic(cpu 0 caller 0xfffffff00b4e2bf8): recount.c:753 Assertion failed: ml_get_interrupts_enabled() == FALSE`;
`oneios-tool sym kernel --return` on its frames: `recount_current_thread_time_mach+0x194 (recount.c:753)` called from
`thread_call_thread+0x210 (thread_call.c:1921)`, 0095's first read. The same kernel under qemu-aarch64 (docs/building.md
section 5) panicked the same way 1.8 s into the boot. The fix: `hosted_tc_cpu_now()` masks, reads and restores, as
0066's `hosted_fr_cpu_now()` does. `kernel/tests/host.sh` now refuses an added line of any hosted patch that calls one
of recount's current-thread readers (`_time_mach`, `_times`, `_usage`, `_perf_level_usage`, `_energy_nj`) without a
mask in the 4 lines before it or `interrupts off` written on the line; it catches the first 0095.

**The second fault, behind the first.** With the read masked, the same qemu boot stopped 1.6 s in: `PAC failure from
kernel with IA key while authing x16` at `thread_call_thread+0x288` (`hosted_tc_count`, inlined). The first 0095 took
the function's address with `ptrauth_strip(func, ptrauth_key_function_pointer)` on the typed `thread_call_func_t`:
clang strips it (`xpaci`), then turns the result into an integer by authenticating it with the type's discriminator
(`autia x16` with `0x73d8`), and a stripped pointer never authenticates. The fix: `ptrauth_strip(ptrauth_nop_cast(void *,
func), ...)`, the raw bits then a strip; one `xpaci` and no authentication (the host clang with the kernel's PAC flags
shows both code sequences). `kernel/tests/host.sh` also refuses an added `ptrauth_strip(..., ptrauth_key_function_pointer)`
whose argument is neither `(void *)` nor `ptrauth_nop_cast(`; it catches the first 0095 too.

**The cut line.** With both fixed, the qemu boot ran 25 minutes without a panic, and 25 of its 49 `thread calls:` lines
ended at character 255 with no newline, the next `oneios-perf:   rpc:` line run into them. The console copies a
printf through `SERIAL_CONS_BUF_SIZE` (256 bytes, osfmk/console/serial_protos.h), and the first 0095 printed up to
900. Now the summary and the functions go out on lines under 240 characters (`thread calls, more:` for the rest).

Tested (2026-11-23, the Linux PC): `kernel/tests/host.sh` (10 passed; both new checks fail on the first 0095);
`kernel/build-hosted.sh` with `HOSTED_OUT=tcrec ONEIOS_CRYPTO=original` (`releasable`) and `oneios-tool prelink
build` (`stubs: 666 good, 0 bad`; `audit: f4aa58e63c554784: 2711 paired, 93 functions on the stub, 9 data unpaired; 0
failures`). Under qemu-aarch64 (docs/building.md section 5's command, a new Data volume, 8 vCPUs, 4 GiB, the runtime
of the integration build): kernel.kc `72a3e56f` panics at recount.c:753 1.8 s in; `39bbcfb1` (the mask only) at the
PAC failure 1.6 s in; `863495f2` (both) runs 25 minutes with no panic, its lines cut; `f4aa58e6` (all three) runs 25
minutes with no panic: `hello, launchd` at +186 s, SpringBoard at +217 s, 49 `thread calls:` lines and 94 `thread
calls, more:` lines, none over 254 characters. The busiest callouts there, named with `oneios-tool sym kernel --slide
0`: `workq_add_new_threads_call` (top in 36 of 49 periods), `IOTimerEventSource::timeoutAndRelease`,
`delayed_event_delivery`, `filt_timerexpire`; at most 2% of a vCPU. Logs: `out/session-logs/2026-11-23-pc-tcrec/`.
Not tested: a phone boot (the takeover mode, the high group's 88% of a vCPU). Seen and not fixed: 0051's `kernel_task:`
line is cut at 255 characters too when its threads' names are long, and the next line (0095's) then runs onto it.

## 0096-telemetry-jobs-switch.patch (integration-switches, 2026-11-23)

**Why.** The owner (2026-11-23): every change of a test boot has a switch, so a fault can be pinned by turning one
off (`docs/switches.md`). 0093 and 0094 change which jobs run; their only way back was a full `oneios-disable-jobs=`
list, and that leaves a store that 0093 changed with the telemetry jobs still disabled (0092's enable list no longer has
them).

**What.** Boot-arg `oneios-telemetry-jobs=1` (in the image's `xnuhost.conf`: `boot-args-add=oneios-telemetry-jobs=1`):
`oneios_jobs_disable` starts from 0053's three loops instead of 0093's list, and `oneios_jobs_enable` (0092) gets
the telemetry labels after its own (0093's list less the loops, read from it: one list to keep). One line:
`oneios-jobs: oneios-telemetry-jobs=1: the telemetry group is enabled (0093 and 0094 off)`. Default 0: 0093 and 0094 as
they are. An explicit `oneios-disable-jobs=` still replaces the disable list. The enable list with the telemetry labels
is 3.5 KiB of its 4 KiB buffer; a cut list says so (`the enable list is cut at 4096 bytes (0096)`).

Tested: `git apply --check` after 0095 on the patched tree; built and prelinked with the series (docs/switches.md has
the build). Not booted with `oneios-telemetry-jobs=1`.

## 0097-wired-owners-pressure-order.patch (fix/wired-names, 2026-11-23)

**Why.** The session of 2026-11-23 22:19-22:30 (integration build 74c56ef, kernel `b5f5378a`;
`out/session-logs/2026-11-23-mac-int/live2.log`) had `oneios-mem: free 25 MiB ... wired 3195` of 5302 MiB, the pageout
scan at 7-17 s of CPU in each 30 s, and no line naming who held the wired pages. Read from that log: the wired count
follows the GPU's blob totals, line for line (`oneios-gpu-memory: ... own 2044 (2044 MiB), wired 629`). At 97907 s
wired was 3133 MiB with 2172 + 370 MiB of blobs, at 98040 s 3195 with 2044 + 629. Every blob is wired guest RAM: the
gpu archive's own pages are `prepare()`d in the client's task until the blob goes, and an imported range is wired the
same way. So about 2.0-2.7 GiB of the 3.2 GiB was GPU memory of every client (backboardd 917+300, WebKit's GPU process
475+267, the widget renderer 179, MapKit 115, iconservicesagent 104, SpringBoard 93, cameracaptured 88 MiB), not
backboardd's 1.2 GiB alone. About 0.5 GiB was the rest. The same log has `memorystatus available` at 816-875 MiB, just
above the warning line (795 MiB), and `long-idle-exit 8`: the level reached warning (the long-idle kills come only
there) and fell back.

At a rise XNU notifies one process at a time, 250 ms apart, the least important band first, the largest first within a
band. Apple's privileged listeners go before all (`vm_pressure_select_optimal_candidate_to_notify`). The processes that
hold the GPU memory are the most important ones, so they were last. A round over 150-300 listeners takes 40-75 s. A level
that falls back before the round reaches them (the long-idle kills free a little) ends it there. Core Animation's pooled
textures, metal2vulkan's kept and spare blocks (the base's 0019-0031 patches, `release_spare`) and NativeMetal's held
imports (`watchImportPressure`) all wait for that note (docs/gpu.md, "Who keeps a blob").

**What.**
- `oneios-wired` lines every `oneios-wired-log` seconds (60; 0: never), from the free-page thread's `oneios-mem` report
  (`vm_resident.c`). The numbers are XNU's own accounting by site, what `zprint` reads (`vm_page_diagnose`), plus the
  gpu archive's blob totals (`droidvm_virtgpu_live`, weak):

  ```text
  oneios-wired: 3195 MiB: kernelcache 96, boot 223 (stolen 40, booter 12), zones 180 of a 512 MiB map; compressor 269 apart; GPU blobs: own 2044, imported 629 (counted with their owners too)
  oneios-wired: owners (MiB): IOKIT 2690, ZONE 180, RESERVED 150, kext com.apple.iokit.IOSurface 120, ..., rest 40, unnamed 12
  oneios-wired: zones in use (MiB): VM.objects 40, ...
  ```

  (The numbers in the sample are made up; the format is the build's.) "owners" are the 10 largest sites that add to the
  wired count: a tag (`VM_KERN_MEMORY_*` without the prefix), a kext by its identifier, or a kernel site by its unslid
  address (`oneios-tool sym kernel` names it). The hosted drivers are kernel code, so their wired pages (the GPU's blob
  pages, the display's, the disks') come under `IOKIT`, and the GPU's own totals in the first line say how much of
  `IOKIT` is the GPU's. "unnamed" is the wired count less every site's. "compressor ... apart": the compressor's pages
  are not in XNU's wired count. Cost: one `vm_page_diagnose` a minute (a few hundred KiB buffer, freed again, and one
  pass over the zones).
- An `oneios-pressure` pair after them (`kern_memorystatus_notify.c`, `hosted_pressure_report`): the level, the
  `memorystatus_level`, the available pages against the warning, normal-again (115%) and critical lines. Then, since the
  last pair, the rises and falls, the notes sent by level and how many the rule below picked, the longest round (from
  the first note at a level to the last listener that wanted it), and the newest four notes (name[pid], level W/C/N,
  footprint, how long ago).
- **The fix, `oneios-pressure-big=MB`** (512; `0` is XNU's order, the behaviour before 0097; one boot-arg,
  `boot-args-add=oneios-pressure-big=0` in the image's `xnuhost.conf`, docs/switches.md). At a rise, a process whose
  footprint is at least that many MiB and that was not yet notified at that level is picked first, the largest first.
  So the render server and the apps that draw hear of the warning in the first 250 ms steps of the round, not after
  150-300 smaller processes. Privileged listeners still go first, each process is still notified once per level, and
  nothing else in the order, the delays or the levels changes. Whether a GPU client's footprint counts its blob pages
  (they are purgeable memory the client owns) is not checked yet: the last-notes column shows the footprints.

Tested: `git apply --check` after 0096 on the patched tree; built release-style (`ONEIOS_CRYPTO=original`) and
prelinked (docs/switches.md has the build). First built with the series less 0095 (its `recount.c:753` panic was
fixed apart); merged 2026-11-24 after the fixed 0095 and built with the whole series (`HOSTED_OUT=wired`, 182 patches,
`xnu.macho` `32f88a27`, releasable), prelinked (`kernel.kc` `e79886d9`, audit 0 failures, stubs 666 good). Under
qemu-aarch64 (docs/building.md section 5, a new Data volume, 8 vCPUs, 4 GiB, the integration build's runtime) it ran
the 20 minutes of its timeout with no panic: `hello, launchd` at +209 s, SpringBoard at +247 s, 39 `thread calls:`
lines, 20 `oneios-wired` reports (one a minute; wired 178 MiB at the start, 529 at the end: `ZONE` 136, `PTE` 120,
`RESERVED` 87, `SECURITY` 63, IOSurface 35, `unnamed` 45; GPU blobs 0, qemu has no KGSL) and 20 `oneios-pressure`
pairs (level normal throughout, 2804 MiB available at the end, no rise), each line under 240 characters. Logs:
`out/session-logs/2026-11-24-pc-wiredm/`. Not tested: a pressure rise (so `big first`), a GPU client's blobs in the
counts, a phone boot. **Watch in its first boot:** the `oneios-wired` lines (`IOKIT` near the GPU's own +
imported, `unnamed` small), and in `oneios-pressure` a warning round whose first notes are backboardd and the other
large GPU clients (`big first` above 0), then `oneios-gpu-memory` own bytes falling within seconds of the rise.

## 0098-disable-allowed.patch (fix/disable-allowed, 2026-11-24)

**Why.** In the session of 2026-11-24 01:17 (`out/session-logs/2026-11-24-mac-gpumem/live.log`, kernel `e79886d9` with
0093, 0094 and 0096) the boot logged `oneios-jobs: com.apple.osanalytics.osanalyticshelper: disabled there already`
and `...osanalyticshelper.agent: disabled in disabled.plist`, and still `osanalyticshelper[263]` ran at 31-77% of a CPU
from the first crash on (ReportCrash[259] at 108542.6, the helper right after), crossed its 15 MB limit (`process
osanalyticshelpe [263] crossed memory high watermark (15 MB); EXC_RESOURCE`), was started again as `[441]` and ran at
54-85%. **The cause** is in the sealed root, not in disabled.plist: 24A446's
`/System/Library/LaunchDaemons/com.apple.jetsamproperties.V54.plist` marks 19 jobs `DisableAllowed = false`, and
launchd (`Ignoring disabled state because DisableAllowed=false: %s`, a string of 24A446's `/sbin/launchd`) runs such a
job whatever disabled.plist says. The 19: ReportCrash, ReportCrash.Root, ReportCrashService, osanalyticshelper and its
`.agent`, analyticsd, diagnosticextensionsd, symptomsd-diag, OTATaskingAgent, mobile.softwareupdated, logd, logd_helper,
logd_reporter, mobileactivationd, mobile.obliteration, DumpPanic, sysdiagnose, sysdiagnose_helper, pluginkit.pkd (read
with `oneios-tool image apfs-copy` from `out/image/24A446/os.img` and plistutil). Of them the daemon policy disables
osanalyticshelper, its agent, diagnosticextensionsd, symptomsd-diag (telemetry), OTATaskingAgent and softwareupdated
(replace): all six could run. The image tool knew (`tweaks.rs`, the contract's `DisableAllowed` line); only the `rw`
layout could act on it (vphone's `patch-jetsam-disable-allowed`). So 0094 (the agent label) was not the missing piece.

**What.** Before launchd, in `native_gpu_addon_prepare` before 0031's daemons mount: the sealed plist (binary, 129739
bytes) is read, every key string object `DisableAllowed` (marker `0x5e` and 14 bytes; the plist's writer did not unique
them: 19 copies) becomes `OneiOSDisAllow`, of the same length, so no offset of the plist moves and every other property
(priorities, memory limits) stays. The copy is written to `/private/var/ngpu/daemons` (only when it differs), which
0031 already shows over `/System/Library/LaunchDaemons` as a read-only union (the sealed files stay visible beside it).
launchd then honours disabled.plist for every job; no job is disabled that disabled.plist does not name. Switch
`oneios-disable-allowed` (docs/switches.md): `1` (default, product type V54), `NAME` (another product type's plist), `0`
(nothing written, an earlier boot's copy removed: iOS's rule again). One line, after the mount:

```text
oneios-disable-allowed: com.apple.jetsamproperties.V54.plist: 19 DisableAllowed marks renamed (written 0; -1: the same
    as before), launchd sees 19 renamed through /System/Library/LaunchDaemons (daemons mount stage 4, status 2)
```

Stage 4 status 2 is expected: the union is mounted and shows the sealed `com.apple.backboardd.plist`; 0031's own probe
(`org.blu-sharky.adrenoprobed.plist`) is not there. Not done when `sheng-gpu-addon=0` (0031's function returns first).

Tested: `kernel/tests/host.sh` builds `oneios_disable_allowed_marks_in` from the patch's own lines with
`tests/test_disable_allowed.c` (made-up plists: 3 marks renamed in place, a longer string, the bare bytes and a key at
the end left alone, an XML plist refused). The same rename of the real 24A446 plist (sed on a copy in the scratch
folder): 266 bytes changed (19 x 14), plistutil reads it, its XML is the original's with only the key renamed.
`git apply --check` after 0097 on the patched tree; built and prelinked (see "0100"). **Not booted.** Watch in the first boot: the
line above with 19 and 19; no `osanalyticshelper` in `oneios-cpu`; in iOS's log (`phone pull-log`) no `Ignoring disabled
state because DisableAllowed=false` and `JetsamProperties loaded from path`; a crash still leaves an `.ips`. **Risk:**
if launchd refused a plist from the union, it would run without jetsam properties (no priorities or limits): its
`JetsamProperties not loaded` in iOS's log says so; `oneios-disable-allowed=0` takes the copy away.

## 0100-kill-reason-line.patch (fix/disable-allowed, 2026-11-24)

**Why.** In the same session PosterBoard's wallpaper extensions were started again every 7-22 s with no touch in
between (MercuryPosterExtension 409, 417, 420, 429, 436 between 108666 and 108726; Collections, Aegir, Rhizome, Weather,
Unity2025 likewise), at 50-206% of a CPU each. xnuhost logged no trap of theirs, `oneios-mem` no jetsam kill and no
`crossed memory high watermark` of theirs: nothing said who ended them or why.

**What.** A lasting line (no switch: logging) when a process ends another with a reason (`terminate_with_payload`, what
`terminate_with_reason` calls: runningboardd, FrontBoard, launchd's extension watchdog) or sends another single process
SIGKILL with kill(2), at most 600 lines a boot:

```text
oneios-kill: KILLER[pid] -> TARGET[pid]: namespace N code 0xC flags 0xF: "the caller's text, its first 80 bytes"
oneios-kill: KILLER[pid] -> TARGET[pid]: SIGKILL (kill)
```

The namespace and code are XNU's `os_reason` ones (`sys/reason.h`: 15 RunningBoard, 10 SpringBoard, 7 libxpc, 20
watchdog); the text is copied in only for the line. A process ending itself is not counted. In `kern_sig.c`, no other
patch's file. Numbered 0100: 0099 is left to the audio fix (fix/audio-late).

Tested: `git apply --check` after 0098 on the patched tree. Built with 0098 on the laptop (`HOSTED_OUT=disallow
ONEIOS_CRYPTO=original`, 184 patches, 367 s): `xnu.macho` `7ecd6622`, releasable; prelinked to
`out/kernel/24A446-disallow/kernel.kc` `a07f5426` (`.hashes` `80688378`), audit 0 failures, stubs-check 666 good 0 bad;
the lines of 0098 and 0100 are in it (`strings`). **Not booted** (no phone boot yet; no qemu boot: the owner's rule of
2026-11-24). Watch in the first boot: `oneios-kill` lines naming the posters' killer and reason (FrontBoard's scene
watchdog, RunningBoard's, or launchd's), which decides the next fix.

Merged with fix/audio-late (`oneios-audio-rt`, the audio archive) and built again from the merged tree (`HOSTED_OUT=disallow
ONEIOS_CRYPTO=original`, 184 patches, releasable): `xnu.macho` `0f51c0e3`; `out/kernel/24A446-merged/kernel.kc` `af1321f7`
(`.hashes` `ef107ec1`), audit 0 failures, stubs-check 666 good 0 bad; `kernel/tests/host.sh` 11 of 11. Not booted.

## 0101-unmap-fanout.patch (fix/unmap-fanout, 2026-11-24)

**Why.** The phone, 2026-11-24 01:17-01:22 (kernel.kc `e79886d9`, xnuhost `35f74348`, takeover mode;
`out/session-logs/2026-11-24-mac-gpumem/live.log`), ran at 620-724% host CPU (sys 243-387%) at 94-96 C. Per 30 s:
`pmap: user maps 843359-970500, unmaps 11139390-12352829`, and in the 0045 line `unmaps: 492823-983077 for a task's
own flushes, 10316293-11860063 from 37017-42548 shared-region or commpage flushes`. So the unmaps were 12-13 times the
maps, and 90% of them came from about 1,400 shared-region flushes a second, each sent to the 240-290 tasks whose 32 MiB
block bit (0045) was set. Nearly every task has filled a page in libsystem's blocks, and almost none had the flushed
page. Each order took the task's TLB word and queued a `task_unmap` in xnuhost (`task_unmap 11647376 queued`). In the
same periods `VM_pageout_scan` used 14.7-18.1 s of CPU per 30 s and 408,000-550,000 faults went to vm_fault's path
(45-49 s of CPU). What issues them, read from the code: the pageout's reference clear (`arm_force_fast_fault`, an
unmap: the page then waits for its access-flag fault), then at the next touch `arm_fast_fault` -> `arm_clear_fast_fault`,
which sets the bit back on every mapping of the page and flushed each one again (for the shared region, again to every
task of the block), and which ran on the exception path (sleh's `handle_user_abort`, the return, the refill).

**The change, three parts, each behind a boot-arg (docs/switches.md):**

1. `oneios-nested-exact=1` (0: 0045's block bits only). A task that fills a page of the shared region first gets a
   bitmap of that page's 32 MiB block (1 KiB, 8192 bits; `hosted_nested_prepare`, in thread context before the fill's
   locks; a table of 511 pointers per task). The fill sets the page's bit under the task's TLB word, as 0045 set the
   block bit. A shared-region flush sends `task_unmap` only to a task with a bit set in its range and clears those bits
   after the unmap (`hosted_nested_forget`, also on a task's own flushes). A block with no bitmap (the allocation
   failed) keeps 0045's rule. The bitmaps go with the task.
2. `oneios-upgrade-flush=0` (1: the flush as before). An entry changed to the same page with no less access needs no
   host unmap: the host maps no more than the old entry allowed (every change that takes access away flushes), so an
   access the host refuses faults and is filled from the new entry. `arm_clear_fast_fault` (the reference or modified
   fault taken) and `pmap_enter_pte` (the same page entered again with write added or wired) keep the tasks' host
   mappings (`hosted_upgrade_only`). The kernel pmap keeps its flush (it maps its entries again at once).
3. `oneios-fill-fast-fault=1` (0: the exception path as before). When a user fault's fill fails only because the entry
   waits for its reference fault (no access flag) or modified fault (read-only, was writable), the trap path calls
   `arm_fast_fault` itself and fills the page at once (`hosted_user_fill_trap`). On an iPhone this is the cheap
   access-flag fault.

The modified bit stays exact (docs/gpu.md 2.5 item 4): a clear of it still takes write away in the host (an unmap).
The referenced bit stays exact too: its clear still unmaps the page in every task that has it, now only those.

**Lines (lasting).** Each `oneios-perf` period, two lines under 240 characters:

```text
oneios-perf:   0101: flushes/task unmaps: remove F/U, protect F/U, page_protect F/U, refmod F/U
oneios-perf:   0101: upgrade F/U, enter F/U, tables F/U, other F/U; kept mapped K; fast fills N (not M); nested exact=1: B KiB
```

F is the user, shared-region and commpage flushes by cause (`hosted_flush_why`, set at each flush site of pmap.c:
`remove` pmap_remove, `protect` pmap_protect, `page_protect` pmap_page_protect, `refmod` the reference/modified clears,
`upgrade` arm_clear_fast_fault, `enter` pmap_enter replacing an entry, `tables` table frees, nest and unnest), U the
task unmaps they gave. `kept mapped`: entries changed with no unmap (part 2). `fast fills`: faults filled on the fill
path (part 3); `not`: the fast fault ran but the fill still failed (the access needs vm_fault). `B KiB`: the bitmaps and
tables alive (part 1's memory). Cost: two loads and a store per flush, the counts per vCPU.

**Tested.** `git apply --check` after 0100 on the patched tree; built release-style (`HOSTED_OUT=unmap
ONEIOS_CRYPTO=original`) and prelinked (the build is in docs/switches.md "Tests"). `kernel/tests/host.sh`. Two qemu
boots of the first build (then numbered 0098, the same code) ran side by side for about 23 minutes each, with the same
binaries: one with all four switches of this change off (`oneios-nested-exact=0 oneios-upgrade-flush=1
oneios-fill-fast-fault=0`, xnuhost `timer-coalesce=0`), one at the defaults. They were stopped there by the owner's rule
of 2026-11-24 (no qemu boots to check a change), so they are not a full boot test, but both reached launchd and
SpringBoard with no panic. Summed over the same span (logs `out/session-logs/2026-11-24-pc-unmap/`):

| | switches off | defaults |
|---|---|---|
| user maps / unmaps | 2,725,593 / 1,180,885 | 2,745,122 / 598,940 |
| `upgrade` flushes / task unmaps | 492,909 / 492,909 | 0 / 0 (485,134 kept mapped) |
| `page_protect` flushes / task unmaps | 1,129 / 33,141 | 1,182 / 3,947 |
| shared-region flushes / task unmaps (0045 line) | 1,338 / 35,586 | 1,342 / 3,455 |
| faults filled on the fill path / to vm_fault's path | 1,487,701 / 1,235,340 | 1,970,826 / 772,566 (436,286 fast fills, 17 not) |
| xnuhost `timer_set` / `timer_settime` | 4,433,745 / 4,207,380 | 4,455,773 / 2,950,554 (1,271,656 kept, 338,051 re-armed) |
| bitmaps | - | 25,383 KiB at the end |

qemu-user makes few shared-region flushes (the pageout hardly runs in 4 GiB); the phone made 30 times as many, so
part 1 is measured there. Part 1's memory is the cost to watch: 25 MiB of bitmaps under qemu (about 80 blocks per task
[from the totals]); on the phone with 300-400 tasks perhaps 30-50 MiB [guess]. `oneios-nested-exact=0` frees it.
**Not booted on the phone.** Watch in its first boot: the 0045 line's `from N shared-region ... flushes` unmaps near N
times a few, not times 250; `pmap: ... unmaps` near the maps; `0101: ... fast fills` near the old `to vm_fault` count
and `to vm_fault (us)` a fraction of 45-49 s; `refmod` the largest cause left; `nested exact=1: B KiB` against the
wired count.

**2026-11-29: rebased on 0080's runs, and hardened** (the three defensive fixes of `YMGPwcca/OneiOS` `9d0aa6ed`'s 0084,
which carries this patch's code; its other parts not taken):

- 0080's flush is now one or several `PMAP_UPDATE_TLBS` (the runs): `HOSTED_WHY(PROTECT)` is set before each one,
  since each flush takes the cause and puts it back to `OTHER`.
- `hosted_upgrade_only` keeps a host mapping only for a strict upgrade: both entries valid, the same page, that page in
  the RAM window, and the entries different only in the access flag, the access permissions and the software write bit
  (a change of the memory type, execute, the wired bit or any other bit flushes as before). Before, any same-page change
  with no less host access qualified.
- `hosted_user_fill_trap`'s fast fault (part 3) is taken only for a data access on the current map's pmap: an
  instruction fetch, and a fault on any other pmap, go the exception path as before.
- The cause's per-vCPU slot names the thread that set it (`hosted_flush_why` masks interrupts while it writes the
  thread and the cause; `hosted_take_why` takes it only for that thread): a thread preempted between its `HOSTED_WHY`
  and its flush no longer gives its cause to another thread's flush on that vCPU (that one counts `OTHER`). The cause is
  a report only; no flush depends on it.

`git apply` of the whole series with no offset; `kernel/tests/host.sh`; built (`HOSTED_OUT=prb`). **Not booted.**
