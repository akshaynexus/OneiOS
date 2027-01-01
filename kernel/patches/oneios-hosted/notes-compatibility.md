# Device and firmware compatibility

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

- [0102-0106: the other Galaxy A56 fork's iOS 16.5 fixes (port/a56-full, 2026-11-24)](#0102-0106-the-other-galaxy-a56-forks-ios-165-fixes-porta56-full-2026-11-24)
- [0107-ios16-port-policy.patch (a56-full, 2026-11-24)](#0107-ios16-port-policypatch-a56-full-2026-11-24)
- [0108-a56-gpu-plugin.patch and the GPU archive's A56 accelerator (a56-gpu, 2026-11-24)](#0108-a56-gpu-pluginpatch-and-the-gpu-archives-a56-accelerator-a56-gpu-2026-11-24)
- [0109-ios16-arm64-slices.patch (fix/a56-ios16-faults, 2026-11-24)](#0109-ios16-arm64-slicespatch-fixa56-ios16-faults-2026-11-24)
- [0110-data-queue-shared-size.patch (2026-11-28)](#0110-data-queue-shared-sizepatch-2026-11-28)
- [0111-iogpu-role-client.patch (2026-11-29)](#0111-iogpu-role-clientpatch-2026-11-29)
- [0112-display-trim-layers.patch (2026-11-29)](#0112-display-trim-layerspatch-2026-11-29)
- [0113-necp-signing-identifier-retry.patch (2026-11-29)](#0113-necp-signing-identifier-retrypatch-2026-11-29)
- [0114-cpu-madvise-mach-diag.patch (2026-11-29)](#0114-cpu-madvise-mach-diagpatch-2026-11-29)
- [0115-cpufreq-classes.patch (fix-mia3-lsd-backboardd, 2026-12-01)](#0115-cpufreq-classespatch-fix-mia3-lsd-backboardd-2026-12-01)
- [0116-madvise-reusable-skip.patch (2026-12-02)](#0116-madvise-reusable-skippatch-2026-12-02)
- [0117: `oneios-malloc-reclaim=NAME[,NAME...]` — opt-in libmalloc deferred reclaim (2026-12-02)](#0117-oneios-malloc-reclaimnamename--opt-in-libmalloc-deferred-reclaim-2026-12-02)
- [storage/OneiOSHostedDisk.cpp: the `oneios-disk:` line (2026-11-29)](#storageoneioshosteddiskcpp-the-oneios-disk-line-2026-11-29)

## 0102-0106: the other Galaxy A56 fork's iOS 16.5 fixes (port/a56-full, 2026-11-24)

Taken from Musicalista/OneiOS-A56 (branch `main` to `c83b9ca`, its last push of 2026-11-22; OneiOS issue 73,
[docs/a56.md](../../../docs/a56.md) "The second port"), renumbered to the next free numbers (fork → here: 0078 → 0102,
0079 → 0103, 0080 → 0104, its change of 0043 → 0105, 0076 → 0106). None of them does anything for iOS 27: 0103-0105
act only on boot arguments that xnuhost adds for an image set of build 20F66 (`IOS16_BOOT_ARGS`,
`runtime/xnuhost/src/config.rs`), 0102 only on one nobody passes, 0106 only when xnuhost asks for a graceful return
(`return-graceful-ms` > 0: the galaxy-a56 host row only). Built into the release kernel
`xnu-12377.121.6-ios-27.0.1-24A446-16bd44f9d737` (branch `release-kernel-a56`: v0.1.22's series plus these five and 0107) and
prelinked with the audit's 0 failures; `git apply` on main's patched tree (to 0101) too. **Not booted** (no A56 here,
no qemu boot); the fork's own phone results are quoted below.

- **0102** `oneios-dq-head=N` (iokit/Kernel/IODataQueue.cpp, `sendDataAvailableNotification`): the first N entries at a
  data queue's head (0x20..0x800 bytes, 0x200 shown), in hex, one line per 32 bytes: `oneios-dq-head: I size 0xS @0xO:
  ...`. IOHIDFamily's event queues to backboardd write their entries without `IOSharedDataQueue::enqueue`; the
  notification goes out when a write made the queue non-empty, so its head is that write. A lasting tool, off without
  the argument. The fork's 0074 and 0075 (an `enqueue` dump that saw nothing of the HID queues, and notification
  counters) are not taken: 0102 is the one that found the cause.
- **0103** `oneios-hid16=1` (the same file): the A56's touch. iOS 27's IOHIDFamily writes a digitizer event as 0xa0
  bytes (x/y/z as doubles at 16/24/32, six words at 40..64, three doubles at 64..88, the orientation type at 88, six
  doubles at 96..144, three words at 144..156) and puts a 28-byte header before every child event; 20F66's IOKit
  (`IOHIDEventCreateWithBytes`, `IOHIDEventGetFloatValueWithOptions`, read by the fork in its shared cache) reads a
  0x68-byte event (x/y/z as IOFixed at 16/20/24, the words at 28..52, three floats at 52..64, the orientation type at
  64, six floats at 68..92, three words at 92..104) back to back after one header. So backboardd counted every touch
  and found no finger. At each "data available" notification the queue's unread elements made only of iOS 27
  digitizer events are rewritten in place (header kept, IOFixed and floats from the doubles' bits without floating
  point, the rest of the entry zeroed); a rewritten element no longer matches, so a second pass leaves it alone. An
  element written while the queue was not empty is rewritten at the next notification if still unread (else read
  unconverted: the fork's limit, kept). Lines: `oneios-hid16: digitizer events rewritten for iOS 16.5 (first: N
  events)`, then `oneios-hid16: N touch elements rewritten for iOS 16.5` every 1000. The fork's A56 (2026-11-21,
  kernel.kc `e831dec7`): touch works, 371 frames in the test session against about 10. `kernel/tests/host.sh` builds
  the patch's own conversion and runs it on an element made like the fork's dumped entry (`tests/test_hid16.c`: x
  0.50002 → 32769, y 0.43588 → 28565, finger, identity 2, mask 0x804, radius 5.0; a second pass, another event type,
  another sender, the edges).
- **0104** `oneios-grant=PROC:ENTITLEMENT[,...]` (iokit/Kernel/IOUserClient.cpp, `copyClientEntitlement`): when AMFI
  has no value for the entitlement and the process name (as `proc_name` gives it) and the entitlement match a listed
  pair, the answer is `kOSBooleanTrue`. 20F66's configd (InterfaceNamer) lacks
  `com.apple.networking.ionetworkstack.user-client`, which iOS 27's `IONetworkStackUserClient::initWithTask` wants, so
  the open failed (`0xe00002c2`), en0 was never named and wifid found no Wi-Fi interface ("Device manager not
  present"). Line once per pair: `oneios-grant: configd[N] given com.apple.networking.ionetworkstack.user-client`. The
  fork's A56 (kernel.kc `00d8b9cc`): the grant line, `ONEIOS WIFI: first naming (en0 attached ...) by configd`, en0 up
  and wifid's Apple80211 requests; no scan or join seen there.
- **0105** `oneios-ls-keep=3` (bsd/kern/kern_exec.c, 0043's code): 0043's test (`=2`, the default) with the
  /Applications bundles that have no `Info.plist` of their own left out. 20F66 has `DisplayCal.app`, a macOS bundle
  (`Contents/Info.plist`) that lsd never registers; counted, no database ever named every app, so every boot dropped
  it and SpringBoard's main thread waited about 66 s for lsd after the first frame (the fork's A56). The fork ran with
  `oneios-ls-keep=1` (keep every one); 3 keeps the drop of a database saved before the registration ended.
- **0106** (bsd/kern/kern_sig.c): `oneios_power_request()` over the bridge's weak default
  (`drivers/bridge/OneiOSBridge.c`): a thread call that sends every `logd` `SIGTERM` (what launchd sends it at a
  power-off), so its buffers reach the Data store before xnuhost's kill; launchd starts a new logd. Not a power-off:
  iOS keeps running to xnuhost's deadline. Line: `oneios-power: return asked: SIGTERM to logd (N process(es))`. The
  fork: iOS's log on the Data store held only the first ~40 s of each boot before it. A later clean power-off replaces
  this definition.

The fork's 0077 (`oneios-log-debug`, Debug logging profiles written before launchd) is not taken: a debugging aid of
its touch hunt, which 0102-0103 closed. Its series ends at 0080; every other patch of it is in this series (docs/a56.md).

## 0107-ios16-port-policy.patch (a56-full, 2026-11-24)

- **The fault** (OneiOS issue 73, the A56 user's logs of 2026-11-24 20:05 and 20:31: runtime 0.1.22/0.1.23, kernel
  `7d540ae9e518`, our 20F66 image): iOS 16.5 reached the lock screen, then SpringBoard died again and again (46 times
  in the second boot, which then hung at the Apple logo), and so did assistantd, coreduetd, contactsd, searchd,
  IMDPersistenceAgent and maild: `ERROR: [NAME:PID] EXC_GUARD AST: type=0x1 flavor=F ...`, then `FATAL exception:
  type=0xc reason=0x17`, then `[NAME: killed] exiting with signal 9`, and "Too many corpses being created" for the
  widgets after them. Not jetsam: "kills since boot 0", 2.3 GiB available. Two flavors only, in both boots (20 + 5
  of 0x42, 4 + 22 of 0x6):
  - `flavor=0x42 target=0x4010 code=0x2000004200004010`: kGUARD_EXC_INVALID_MPO_ENTITLEMENT. 0x4010 is
    `MPO_WEAK_REPLY_PORT` (0x4000, iOS 16's `MPO_PROVISIONAL_REPLY_PORT`) | `MPO_INSERT_SEND_RIGHT`: iOS 16's
    libraries construct provisional reply ports, and iOS 27's `mach_port_construct` wants an entitlement for that
    (osfmk/ipc/mach_port.c's entitlement step, `IPC_SEC_POLICY_DISALLOW_CONSTRUCT_WEAK_REPLY_PORT_WITHOUT_ENTITLEMENT`,
    enforced on iOS by `ipc_sec_policy_should_apply_weak_reply_port`, ipc_policy.c);
  - `flavor=0x6 target=0x1 subcode=0x22` (searchd): kGUARD_EXC_EXCEPTION_BEHAVIOR_ENFORCE, osfmk/kern/ipc_tt.c's
    `set_exception_behavior_violation`, by the tunable `thid_should_crash` (default true).
- **The fix**: with `oneios-ios16-port-policy=1` the weak reply port policy's callback says "not applied" (the
  construct goes on, as on iOS 16's own kernel) and `set_exception_behavior_violation` ignores the violation (as with
  `thid_should_crash=0`, for every task). Its default is the value of `oneios-legacy-registered-ports` (hosted 0068),
  which every 20F66 image's boot arguments carry (roottweak, 2026-11-21), so the A56 user only updates the kernel;
  iOS 27 has neither, and both policies stay as they are there. One line at boot, beside 0068's:
  `oneios-ios16-port-policy: on: weak reply port construct and exception behaviour not enforced (iOS 16 userland)`.
- **The proof on the A56**: that line; no `EXC_GUARD AST` with flavor 0x42 or 0x6 and no `FATAL exception: type=0xc
  reason=0x17` for SpringBoard and the daemons above; SpringBoard stays up past the lock screen. Built into the
  release kernel (docs/releases.md); not booted (no A56 here).

## 0108-a56-gpu-plugin.patch and the GPU archive's A56 accelerator (a56-gpu, 2026-11-24)

The guest kernel's half of the Galaxy A56's GPU Metal ([docs/a56-gpu.md](../../../docs/a56-gpu.md) 5 has the whole of
it: the fault, the rule, the sandbox, the lines).

- **The fault** (read from the code; the A56 has no amdgpu host yet). The start counted the host's 3D features
  alone and then published NativeAdreno's accelerator (`MetalPluginName` `NativeAdrenoMetal`) on any 3D host unless
  `oneios-gpu-metal=0`. On an amdgpu host that publish is wrong: Turnip needs an msm context, and on iOS 16.5 the
  accelerator handed backboardd a Metal device that could not draw. 20F66's `oneios-gpu-metal=0` hid this.
  The kernel itself sends no msm ccmd outside `vgpu-selftest=1`, whose staged form already branches on the context
  type. So there was no panic and no hang.
- **The fix, in the GPU archive** (`gpu/`, built by `oneios-tool kernel gen gpu`, no numbered patch):
  - `OneiOSGpu.cpp` reads the DRM capset's `context_type`.
  - `OneiOSAdreno.cpp` decides with `gpu/OneiOSGpuChoice.h`:
    - Adreno on an MSM capset (or none read), by the old rule;
    - nothing on a capset that is read and is not MSM;
    - the A56's accelerator with `oneios-gpu-amd=1` on an AMDGPU capset, whatever `oneios-gpu-metal` says;
    - never Adreno with `oneios-gpu-amd=1`.
  - The A56's accelerator is the same `AGXAccelerator`, with these differences:
    - `MetalPluginName` `OneiOSRadeonMetal`, `MetalPluginClassName` `OneiOSRadeonMetalDevice`, `OneiOSDrmContext`
      `amdgpu`;
    - only open type 0x4149 and the plug-in's markers;
    - Metal's and GL's discovery keys hidden from the processes of `oneios-gpu-amd-cpu` (by default backboardd,
      SpringBoard and the rest of Jesvi-iOS's "core renderers"), in `copyProperty` and in `serializeProperties`;
    - one line for each of the first 32 DRM contexts.
  - The staged edits are `staged/gpu.rs` `GPU`, `GPU3D` and `ACCELERATOR`.
  - **OpenGL ES** (the GL stage, 2026-11-25; docs/a56-gpu.md 4a and 5.3): with `oneios-gpu-amd-gl=1` (xnuhost adds it
    when the gpuaddon carries `OneiOSRadeonGL.bundle`) the A56's accelerator names `IOGLESBundleName` `OneiOSRadeonGL`
    for every process (`oneios_gpu_gles_bundle`, staged into `DroidVMGpu.cpp`'s `setProperty`; `AppleMetalGLRenderer`
    as before otherwise), and the `oneios-gpu-amd-cpu` processes see it: only the four Metal keys stay hidden
    (`OneiOSGpuChoice.h` `oneios_gpu_cpu_hides`), and `serializeProperties` removes each key by the same rule as
    `copyProperty`. Tested: `test_choice.c` (the bundle name for every kind and value, what the CPU-composition
    processes see), `cargo test --test golden` (15 of 15). Not built into a kernel here: **the A56 release kernel needs a
    rebuild** on top of release-kernel-a56 0888d97 with this archive.
- **0108** (kern_exec.c, kern_descrip.c: 0031's and 0039's code):
  - 0039's list file is named after the published `MetalPluginName` (the archive's `oneios_gpu_metal_plugin`, weak;
    `NativeAdrenoMetal` without it).
  - One `oneios-gpu-addon:` line says whether a plug-in other than NativeAdrenoMetal is visible under
    `/System/Library/Extensions`.
  - 0031's dyld lines name `OneiOSRadeon*` files.
- **The S24 Ultra and iOS 27 are unchanged:**
  - The capset is MSM and no `oneios-gpu-amd` is passed, so the decision is the old rule. `test_choice.c` checks it
    for every gpu state and `oneios-gpu-metal` value.
  - The names are the old literals, the hooks answer false, 0039's file is `NativeAdrenoMetal.clients`, and 0108's
    new line is not printed.
  - The one difference is two read-only capset queries at the start.
- **Tested:** `kernel/tests/host.sh` (the new `gpu: the accelerator's choice ...` case, `gpu/tests/test_choice.c`), `cargo
  test --test golden` in `tools/oneios-tool/crates/oneios-kernel` (15 of 15, with the edit lists on the real pinned
  sources), 0108 applied in order on main's series (190 patches) and on `release-kernel-a56`'s (183), and the hosted
  build below. **Not booted** (no A56 here, no qemu boot: qemu has no 3D).
- **The build** (build laptop, 2026-11-24): `HOSTED_OUT=a56gpu ONEIOS_CRYPTO=original kernel/build-hosted.sh`, 376 s:
  - `xnu-12377.121.6-ios-27.0.1-24A446-b14aa6445129`, `xnu.macho` 24,717,776 bytes, SHA-256 `39fba0f6bee80890267eaaedb7947da746e43cbb90e1330271c765776e86f878`;
  - 192 patches (main's series to 0108), releasable;
  - `kernel gen gpu`: no warning in any GPU archive object's log; `adreno/status.json` compiled and linked;
    `OneiOSAdreno.o` defines the new hooks, and `AGXAccelerator::serializeProperties` is in the archive.
  - The prelink, `KERNEL=out/kernel/current-hosted-a56gpu/xnu.macho OUT=out/kernel/24A446-a56gpu kernel/prelink/build.sh`
    (the 24A446 collection, which the A56's 20F66 image set also carries): `kernel.kc` 96,321,536 bytes, SHA-256
    `f090804df3460214c776a4d065692d5d9b3b494d81c04f7e7cd4b9517ce73693`, audit 2711 paired, 93 on the stub, 0 failures.
  - This is main's series, not the release branch's. It is not a release kernel.
- **The release branch, prepared, not published** (build laptop, 2026-11-24):
  - The branch: local `a56gpu/release-kernel-a56`, pushed to origin under that name. It is `release-kernel-a56`
    (`82fa3b0`) plus this change's kernel part (`b5e706a`: `gpu/`, 0108 and its series entry, the edit lists and
    their tests, `kernel/tests/host.sh`'s gpu case, this section).
  - The build: `HOSTED_OUT=a56gpu-rel ONEIOS_CRYPTO=original kernel/build-hosted.sh`, 442 s.
    `xnu-12377.121.6-ios-27.0.1-24A446-f8def7dad866`, `xnu.macho` 24,657,296 bytes, SHA-256
    `21bc9f9f2337cfd62cea9b66d96d777d7430fc9ec10c22626a4070b133528419`, 184 patches, releasable.
  - Its prelink: `kernel.kc` 96,272,384 bytes, `780ca6ec5efff7ebe1d3c29ae9eb854cbf76b88b0ab3130f2e49e2aefef04668`,
    audit 2711 paired, 93 on the stub, 0 failures.
  - Tests there: `kernel/tests/host.sh` 9 of 9, `cargo test --test golden` 15 of 15.
  - To release it, on the Mac's say:
    1. `git push origin a56gpu/release-kernel-a56:release-kernel-a56`.
    2. `kernel/publish.sh --hosted a56gpu-rel --upload` in that worktree
       (`/home/akshay/Documents/GitHub/OneiOS/out/a56gpu-relwt`).
    3. On main, `kernel/release-kernel.txt` gets
       `kernel-xnu-12377.121.6-ios-27.0.1-24A446-f8def7dad866 <the archive's SHA-256>`, and docs/releases.md its paragraph.
  - Not booted.
  - **Superseded, not published** (2026-11-24, fix/a56-ios16-faults): `release-kernel-a56` is now `0888d97`, this
    kernel part (`2786c3d`, the same change as `b5e706a`) plus 0109, published as
    `xnu-12377.121.6-ios-27.0.1-24A446-181d8bf2d60a` and pinned in `kernel/release-kernel.txt` (docs/releases.md): one
    A56 kernel with both. `f8def7dad866` was never uploaded, and the push above would no longer be a fast-forward.

## 0109-ios16-arm64-slices.patch (fix/a56-ios16-faults, 2026-11-24)

- **The fault** (OneiOS issue 73, the A56 user's boot of 2026-11-24 21:47: runtime 0.1.24, kernel `16bd44f9d737`, our
  20F66 image): webbookmarksd died 27 times in the boot, about every 10 s, `trap kind 2 signal 11 far 0x61f80001c0b0
  esr 0x92000004 ... pc 0x1dfc9056c` (the first one at pc 0x100a3b56c), and it was the only process with
  `shared_region: ... [216(webbookmarksd)] check_np(...) vm_shared_region_start_address() returned 0x1` (two lines,
  as from launchd before the first cache is mapped). 20F66 is iOS 16.5 of the iPhone X, an A11 without pointer
  authentication: its shared cache is `dyld_shared_cache_arm64` (no arm64e cache) and `/usr/lib/dyld` is arm64 only.
  Its App cryptex (`/System/Cryptexes/App`) is shared across iPhones, and `/System/Cryptexes/App/usr/libexec/
  webbookmarksd` is fat: arm64 and arm64e (caps PAC00). An A11's kernel grades arm64e 0 (its host subtype is
  ARM64_V8) and runs the arm64 slice. This kernel is arm64e: `ml_grade_binary` gave the arm64e slice 12 and the arm64
  one 9, so the arm64e slice ran, in a shared region of its own (the region is keyed by the CPU subtype) with no cache
  in it, and the first arm64e chained pointer nobody had resolved faulted (`far` = `x0` = 0x61f80001c0b0, a pointer
  with its fixup bits still in it). The 20F66 cache's slide and the slices were read on the build laptop
  (`oneios-tool sym find|callers`, `file`).
- **The fix**: with `oneios-arm64e-slices=0`, `grade_arm64e_binary` (bsd/dev/arm/kern_machdep.c) answers 0: a fat
  binary runs its arm64 slice, as on the iPhone X, and an arm64e-only one is refused at exec (it could not run on an
  arm64 userland anyway). The default is 0 when `oneios-legacy-registered-ports` (hosted 0068) is on, which every
  20F66 image's boot arguments carry (roottweak's 20F66 `xnuhost.conf`), and 1 otherwise: iOS 27 grades as before
  and the S24 Ultra's binaries (arm64e) run as they do. So the A56 user only updates the kernel. One line at boot:
  `oneios-arm64e-slices: off: fat binaries run their arm64 slice, arm64e-only ones are refused (iOS 16 userland, arm64
  shared cache)`. OneiOS's own guest helpers are arm64e builds for iOS 27; the A56's seed has none (`OneiOS launch
  policy: no /private/var/oneios/bin/oneios-init in this seed`), and the A56's Metal plug-in is arm64 (docs/a56-gpu.md).
- **The proof on the A56**: that line; no `check_np` line for webbookmarksd; no `trap ... far 0x61f80001c0b0` and no
  `Process[N] crashed: webbookmarksd`. Built into the release kernel `xnu-12377.121.6-ios-27.0.1-24A446-181d8bf2d60a` (`release-kernel-a56`
  `0888d97`, with 0108; prelink audit 0 failures; docs/releases.md); not booted (no A56 here, no
  qemu boot).

## 0110-data-queue-shared-size.patch (2026-11-28)

The S24 Ultra's first boot of v0.1.41 (`encoder=auto`, so iOS's paravirtualized VideoToolbox runs) panicked 2 s after
its first frame: `Kernel data abort` (`esr 0x96000007`, a translation fault) at `IODataQueue::sendDataAvailableNotification()+0x40`,
from `IOSharedDataQueue::enqueue` in `AppleVideoToolboxParavirtualizationUserClient::sendToGuest` (an `encoderList`
answer; `oneios-tool log stacks`, `out/session-logs/2026-11-28-v0141/xnuhost.log`). The cause is ours: 0102 and 0103 pass
`((IODataQueueInternal *) notifyMsg)->queueSize` to their tools at every notification, but `IOSharedDataQueue`
allocates `notifyMsg` as a bare `mach_msg_header_t` (`IOSharedDataQueue::initWithCapacity`), so the read was 4 bytes
past a 24-byte element: harmless while the next element was mapped (every HID event queue since 0102), a fault when the
element ended a page. Now the size is read only when `oneios-hid16` or `oneios-dq-head` is on (one boot-arg read each,
then two compares a notification), and for a shared queue from `IOSharedDataQueue::getQueueSize()` (protected: through a
static member of a subclass that is never made). Nothing changes with both off, which is every S24 Ultra session.
Tested: the series applies (`kernel/tests/host.sh`) and the kernel builds; the phone proof is a boot with `encoder=auto`
that passes SpringBoard and plays a Safari video, with no `Kernel data abort` in `IODataQueue`.

## 0111-iogpu-role-client.patch (2026-11-29)

Opt-in (`oneios-gpu-role=1`; default `0`, off), `#if XNU_HOSTED`, `iokit/Kernel/IOUserClient.cpp`
(`is_io_service_open_extended`). RunningBoard (`-[RBXNUWrapper init]`) looks up `IOGPU` (the GPU archive's
`AGXAccelerator`, which adopts `IOGPU`) and opens it with type `1 | options << 16`; `AGXAccelerator::newUserClient`
refuses that type (`0xe00002c7`), leaving a nil `IOGPUDevice` ref and logging
`setGPURole:pid: failed due to nil IOGPU device ref` on app transitions. With `oneios-gpu-role=1`, an open of
`AGXAccelerator` with IOGPU type `1` (`options < 0x100`) by a task holding `com.apple.private.set-gpu-role` gets
`OneiOSGPURoleUserClient` (adopting `IOGPUDeviceUserClient` once before the first instance), which answers
`IOGPUDeviceCreate`'s reads (selectors 0, 2, 4: `0x40`, `0x218`, `0x20` zero bytes) and `IOGPUDeviceSetAppGPURole`
(selector 33, scalars `{pid, role}`) with success; every other selector returns `kIOReturnUnsupported`. GPU
scheduling is unchanged. The boot-arg check runs first, before any pointer dereference or `getMetaClass()` call, so
with the default `0` the hook returns immediately. Not booted on the phone yet; `git apply --check` verified against
the patched XNU `IOUserClient.cpp` and checked by `kernel/tests/host.sh` and `.github/scripts/check-invariants.sh`.

## 0112-display-trim-layers.patch (2026-11-29)

Opt-in (`oneios-display-trim-layers=1`; default `0`, off), `#if XNU_HOSTED`, `iokit/Kernel/IOUserClient.cpp`
(`is_io_connect_method`, before `callExternalMethod`). `NativeLegacyDisplay` advertises `IOMFBNumLayers`
`MaxNumLayers = 1` and scans out only layer 0, but QuartzCore calls `swap_set_layer(1, NULL)` and
`swap_set_layer(2, NULL)` on frames with Metal/video layers, leaving surface ID `0` with both the updated and disabled
bits set. `IOMobileFramebufferLegacy::swap_submit` looks up every updated layer without skipping ID `0`, producing two
`SID: 0x0 ... not found` lines per swap. With `oneios-display-trim-layers=1`, empty disabled layers at or past
`MaxNumLayers` that have never carried a surface in the boot are cleared from the in-band `0x6e0`-byte swap's updated
and disabled masks before `callExternalMethod`, and logged at the 1st, 100th, 10,000th, and 1,000,000th trimmed swap
(`oneios-display: ... swap N disables layers 0x6 with no surface on a display of 1 layer ...: taken out of the swap`).
The boot-arg check runs first, before any pointer dereference, `getMetaClass()`, `getProvider()`, or `OSDynamicCast`
call, so with the default `0` the hook returns immediately. Not booted on the phone yet; `git apply --check` verified
against the patched XNU `IOUserClient.cpp` and checked by `kernel/tests/host.sh` and `.github/scripts/check-invariants.sh`.

## 0113-necp-signing-identifier-retry.patch (2026-11-29)

Ported from `brunostjohn/ios-on-switch-lmao` commit `0150b66424` (`BSD-2-Clause-Patent`), `#if XNU_HOSTED`,
`bsd/net/necp.h` and `bsd/net/necp.c`. On iOS 27 (`24A446` / `24B119`), `networkd` creates local-network NECP socket
policies carrying `NECP_KERNEL_CONDITION_SIGNING_IDENTIFIER` *without* `NECP_KERNEL_CONDITION_APP_ID`, paired with
`DROP` policies bearing drop flag `0x08` (`NECP_POLICY_DROP_FLAG_RETRY_SIGNING_IDENTIFIER`). Stock `xnu-12377.121.6`
evaluates `SIGNING_IDENTIFIER` only inside the `APP_ID` branch, omits it in `necp_kernel_socket_policy_is_unnecessary()`,
and ignores drop flag `0x08`, dropping `sharingd` / AirDrop local-network connections over `awdl0`. This patch:

- Defines `NECP_POLICY_DROP_FLAG_RETRY_SIGNING_IDENTIFIER` (`0x08`) and
  `NECP_KERNEL_POLICY_DROP_FLAG_RETRY_SIGNING_IDENTIFIER` in `bsd/net/necp.h`.
- Compares `NECP_KERNEL_CONDITION_SIGNING_IDENTIFIER` (null-safe) in `necp_kernel_socket_policy_is_unnecessary()`.
- Moves `NECP_KERNEL_CONDITION_SIGNING_IDENTIFIER` evaluation outside the `NECP_KERNEL_CONDITION_APP_ID` block in
  `necp_socket_check_policy()`, deferring standalone `SIGNING_IDENTIFIER` rules (`*skipped_signing_id = true`) until
  `check_signing_id` is set.
- Snapshots per-session evaluation state in `necp_socket_find_policy_match_with_info_locked()` and, when a matching
  `NECP_KERNEL_POLICY_RESULT_DROP` policy carries `NECP_KERNEL_POLICY_DROP_FLAG_RETRY_SIGNING_IDENTIFIER` after a
  deferred `SIGNING_IDENTIFIER` rule was seen, restores the session snapshot and rewinds the session with
  `check_signing_id = true`.

Not booted on the phone yet; `git apply --check` verified against the patched XNU `bsd/net/{necp.h,necp.c}` tree and
checked by `kernel/tests/host.sh`.

## 0114-cpu-madvise-mach-diag.patch (2026-11-29)

Ported from `YMGPwcca/OneiOS` `81617086`, `43676bb5` and `964c36af`'s 0083 (their `oneios-cpu-diag` and Mach result
attribution), with every gate moved first. `oneios-cpu-diag=1` (off by default, a `TUNABLE`: `hosted_cpu_diag`) counts,
by pid, selector and result, in a fixed table per kind (1024 keys, 16 probes, no allocation, no user memory read, no
result changed):

| kind | what | selector | result |
|---|---|---|---|
| 1 | `madvise` (`bsd/dev/arm/systemcalls.c`, in 0034's hook) | the advice | 0 or the errno (`last_len`: the length) |
| 2 | a Mach trap that returned an error (`osfmk/arm64/bsd_arm64.c` `mach_syscall`; an argument copy that failed too) | the trap number | the `kern_return_t`, all 32 bits |
| 3 | the same from a continuation (`osfmk/arm64/sleh.c` `thread_syscall_return`) | the trap number | the same |
| 4 | a trap number with no trap (out of the table or `kern_invalid`: an `EXC_SYSCALL` follows) | the number | 0 |
| 5, 6 | a trap that returns a port and returned `MACH_PORT_NULL` (direct, continuation) | the trap number | 0 |

A line at a key's 64th, 128th, 256th, ... event (kinds 4-6: also its first), at most 384 a kind:
`oneios-cpu-diag: kind=2 backboardd[53] selector=31 result=0x10004003 count=1024 last_len=0`. Mach receive and send
timeouts and `KERN_OPERATION_TIMED_OUT` are only counted (an IPC outcome, and the commonest). With `oneios-perf`, each
report (from 0101's block in `hosted_user.c`, only when `hosted_cpu_diag` is set) adds:

```text
oneios-cpu-diag: window: madvise N, mach errors N (continuation N), invalid traps N, null ports N (continuation N), with no slot N; mach timeouts receive/send/operation R/S/O (continuation R/S/O)
oneios-cpu-diag: madvise by advice: 5: N (K KiB, F failed), 7: ...
oneios-errno: window: N failed BSD calls, M with no slot          (with oneios-errno-summary=1, 0034)
```

**Gate first.** Every hook checks the gate before its call evaluates an argument: `if (hosted_diag_enabled()) ...`
around the `current_proc()`, `args[1]`/`args[2]` and `call_number` calls, and `hosted_mach_diag_return` checks it again
before it reads `mach_trap_table[]`; `thread_syscall_return` checks `hosted_cpu_diag` before it reads the saved
`x16`. The fork read `args[2]`, `mach_trap_table[]` and `current_proc()` with the switch off. Off, a trap or a call
costs one load and a branch. `kernel/tests/host.sh` checks every added call of these hooks for an earlier gate in
its function (and that the three switches of this work default to 0). The fork's `oneios-errno-summary` alias for
this switch is not taken: `oneios-errno-summary` is 0034's own switch.

Applies after 0113 (`systemcalls.c` is 0034's, `hosted_user.c`'s report block 0101's; `git apply` with no offset).
Built (`HOSTED_OUT=prb`); **not booted.**

## 0115-cpufreq-classes.patch (fix-mia3-lsd-backboardd, 2026-12-01)

**What the Mi A3 showed** (`out/logs/treble-mia3-0320`, the Treble standalone session of 2026-11-30 19:33, 24B156,
2.3 h): lsd at 100-155% (`oneios-cpu`, 2.3 h), almost all of it user time (`oneios-cpu-sys` lsd 0-3%). iOS's log:
lsd found no LaunchServices database (`oneios-ls-state:` only the app protection store; `_CSStoreCreateWithURL ...
no such file`, `result: (null) options: 7`), ran `_LSDatabaseClean` for 4.5 minutes and from 19:40:57 `Seeding database
with UID: 501`: by 21:25, 347 apps and 495 extensions (`TransactionLog ... registered app bundle|app extension`), each
about 6 s (`begin inspect` to `registered` about 3 s, then about 3 s to the next). The PC's count on 24A446 was 346 apps
and 928 plug-ins (above, "0060"), so the seeding needs about 3 h, longer than any Mi A3 session so far; a session that
ends before it saves leaves no database, and the next boot seeds again from the start (every `treble-slotb-*` and
`laurel*` log: `no LaunchServices database`). It is not a retry loop: each container's `set_data_protection ... 3→(72)
UNSUPPORTED` comes once (843 lines, 843 different containers), from containermanagerd's own check (`Data protection not
supported for containers at [...]`: the Data volume has no `MNT_CPROTECT`, as on the S24 Ultra; the class itself is kept
by 0022's `owner-dataprotect`), and MobileInstallation goes on (`registered app bundle`, `status = success`). The lsd
"crash" at 19:40:38 is a diagnostic corpse (`crossed memory high watermark (16 MB); EXC_RESOURCE`), not a death: lsd
kept pid 124.

**Where it ran.** xnuhost's `perf: qos:` (the iOS threads' turns by class per vCPU): default-class work 15-27% on each
E vCPU (cpu0-3, host CPUs 0-3: Kryo 260 Silver, Cortex-A53, capacity 572), 0-1% on the P vCPUs (cpu4-7, the Gold
A73s, capacity 1024), which were 34-77% idle. DroidVMCpufreq gives every thread group the E cluster and only the
realtime, UI and above-UI classes (`droidvm_cpufreq_classes`, 0x188) the P cluster; 0085's E -> P edges move a
thread only when E is loaded, and one lsd thread never loads four E vCPUs.

**The change** (`osfmk/arm64/oneios_host.c`, `XNU_HOSTED`): `oneios-cpufreq-classes=MASK` (bit N: perfcontrol class
N) replaces DroidVMCpufreq's mask in `oneios_board_late_start`, before `droidvm_cpufreq_attach` and the first thread
group; realtime (bit 3) always stays in it, bits 0-2 are dropped. The mask decides both the preferred cluster and the
frequency boost of a class. Without the boot argument nothing is read or written (the S24 Ultra's boot arguments do
not carry it); the variable is DroidVMCpufreq's (a weak reference: a kernel without the board archive logs that
nothing changed). xnuhost adds `oneios-cpufreq-classes=0x3c8` (realtime, non-UI (default), UI, above-UI and
user-initiated) for `host-device=xiaomi-mi-a3` only, after the boot-args-add (an explicit value wins). XNU's P -> E
spill takes what the P cluster cannot run. On the Mi A3 the host's governor already held both clusters at the top
(`thermal: 30 s clocks: ... at the top 100%`), so the boost costs no more frequency there.

Log: `oneios-cpufreq: classes on the P cluster and boosted 0x3c8 (was 0x188; oneios-cpufreq-classes)`, then
DroidVMCpufreq's own `thread groups prefer cluster 0 (E), classes 0x3c8 cluster 1 (P)`. What proves it on the phone:
`perf: qos:` default work on cpu4-7 instead of cpu0-3, and lsd's `registered app bundle` lines closer than 6 s apart.

Checked: `git apply --check` on `oneios_host.c` as 0026 leaves it, and the file compiled with the recorded DEVELOPMENT
compile command (`-fsyntax-only`, the `HOSTED_OUT=v0155-24b` tree's record). No kernel built; **not booted.**

## 0116-madvise-reusable-skip.patch (2026-12-02)

On hosted XNU, every `madvise(MADV_FREE_REUSABLE)` / `madvise(MADV_FREE)` clears referenced+modified bits in the pmap,
flushing the host mapping (`task_unmap` + synchronous `order: unmap` + `user TLB word` contention), and `libmalloc`
immediately touches ~95% of those pages again on the next frame (`fast fills` + `maps by release`). On the Galaxy S24
Ultra (`s24u-batch2-120hz`, 5888 MiB locked RAM, 2250-2660 MiB `memorystatus_available_pages`, 0 jetsam kills), 30 s of
swiping triggered 66,209 `madvise` calls (`backboardd` alone: 35,709 x 334 us = 11.93 s), 144,636 `refmod` unmaps,
134,744 `fast fills`, 18.94 s of `user TLB word` contention, 51.19 s of host `maps by release`, and 7.38 s of
synchronous `order: unmap`.

**The change** (`osfmk/vm/vm_map.c`, `osfmk/arm64/hosted/hosted_user.c`, under `#if XNU_HOSTED`): when
`oneios-madv-reusable-skip` (default `1`; `0` restores stock behavior) is enabled, advisory `MADV_FREE_REUSABLE`
(after `vm_map_range_sh_lock` validates the range) and `MADV_FREE` skip deactivating/unmapping pages when:
- the range is at most 4 MiB (large explicit reclaims still run),
- `memorystatus_available_pages >= 1024 MiB`, and
- if the map's `phys_footprint` ledger has a finite jetsam limit, `balance + bytes < limit / 2` (tight-limit daemons
  still reclaim normally).

Leaving pages dirty/non-reusable is spec-compliant for both `MADV_FREE_REUSABLE` and `MADV_FREE` with zero data-loss
risk (pageout compresses dirty pages normally if RAM ever tightens). `oneios-perf` reports skipped counts in
`oneios-perf:   0116: madvise skipped reusable R free F (oneios-madv-reusable-skip=V)`.

**Phone-booted (Galaxy S24 Ultra `s24u-batch3b-120hz`, 2026-12-02):** `madvise` mean latency dropped from 334 us to
12-24 us (`79,455-107,816` reusable calls skipped per 30 s), `backboardd` `fills`/`own unmaps` dropped from
84,843/89,359 to 1,404/2,198 (-98%), `user TLB word` wait dropped from 18.94 s to 0.12-0.59 s (-97%), boot dropped to
59.4 s, idle SoC dropped to 45.5 C, and Home Screen 120 Hz swipes jumped from 37.5 fps to **55.5-63.0 fps** (`interval
p50 = 10.5-12.6 ms`).

## 0117: `oneios-malloc-reclaim=NAME[,NAME...]` — opt-in libmalloc deferred reclaim (2026-12-02)

Ported from `DriftCore647/OneiOS-S25-Ultra@2c07baaf`. Even with `0116` skipping `MADV_FREE_REUSABLE` unmaps in the
kernel, `backboardd` still issues ~58,000 `madvise` syscalls per 30 s (~4 s of host trap overhead at ~70 us/syscall).
When `oneios-malloc-reclaim=NAME[,NAME...]` is set in boot-args (default empty: nothing added), `exec_extract_strings`
in `bsd/kern/kern_exec.c` adds `MallocNanoZone=1`, `MallocAllowInternalSecurity=1`, and `MallocDeferredReclaim=1` to
exact basename matches (preserving any already-present variable), letting `libmalloc`'s xzone batch freed pages in the
kernel's `vm_reclaim` ring. Logs `oneios-malloc: PATH gets libmalloc's deferred reclaim (N of 3 variables added;
oneios-malloc-reclaim)`. Host-tested (`kernel/tests/host.sh`); pending phone A/B boot.

## storage/OneiOSHostedDisk.cpp: the `oneios-disk:` line (2026-11-29)

After `YumikoHayamato/OneiOS` `0432e7df`'s disk counters (its disk part only; its chunk-hash timing has no
counterpart here: xnuhost checks the chunks). A lasting line, from the GPU archive's report thread (every
`oneios-gpu-report` seconds, 10 by default) for each disk that had requests since its last line:

```text
oneios-disk: 10 s: data +412 requests (0 timed out) 9216 KiB, device 61 ms (max 4210 us), flushes 3 (38 ms), gate 12 ms (max 3900 us)
```

`device` is the requests' own time (from the notify, inside which xnuhost serves the queue, to the answer; a late flush
is answered by xnuhost's flush thread), `flushes` the flushes and their part of it, `gate` the callers' wait for each
other's requests. Counted under the disk's gate (two `mach_absolute_time` reads a request and two a gate lock). The
report only tries the gate: a disk whose gate is held (a late flush sleeps up to a minute) prints at the next report,
whose seconds are then the time since its last line, so the report thread never waits for a disk. The GPU archive
calls `oneios_disk_report` through a weak symbol. Built (`HOSTED_OUT=prb`); **not booted.**

## storage/OneiOSHostedStorage.cpp + OneiOSHostedDisk.cpp: APFS / `IOBSD` AB-BA deadlock fix (2026-11-30)

`OneiOSHostedDisk`'s personality had no `IOResourceMatch`, so `AppleAPFSContainer::start` could finish `nx_mount`,
acquire `apfs_global_mtx`, see `apfs_iobsd_initialized == 0`, and block in
`IOService::waitForMatchingService(resourceMatching("IOBSD"), -1)` while holding `apfs_global_mtx`. Meanwhile
`com_apple_filesystems_apfs::start` ran on `IOResources`'s `IOConfigThread` (blocking `IOResources` from completing
`doServiceMatch` and delivering `gIOMatchedNotification`) and blocked on `apfs_global_mtx` (AB-BA deadlock).

Fix:
- `storage/OneiOSHostedStorage.cpp`: add `'IOResourceMatch' = IOBSD;` to `OneiOSHostedDisk`'s personality so
  `IOService::startCandidate` stalls disk start until `bsd_autoconf()` publishes `IOBSD`.
- `storage/OneiOSHostedDisk.cpp`: before `registerService()`, wait once for `IOResources` with
  `gIOResourceMatchedKey = gIOBSDKey` (the same idiom as `IOKitBSDInit.cpp`), closing the remaining window between
  `publishResource("IOBSD")` setting the property and `IOResources::doServiceMatch` completing
  `com_apple_filesystems_apfs::start`.

Host-tested (`kernel/tests/host.sh`, `.github/scripts/check-invariants.sh`), built and prelinked for `24B156`
(`HOSTED_OUT=laurel272-apfsfix`); **not booted** here.
