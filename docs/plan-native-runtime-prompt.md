# Prompt: the native runtime (an ikernel-style port for OneiOS)

Give this whole file to the agent (or lead agent) that does the port. It is self-contained. Written 2026-12-12 from
the measurements of PR #274 (`perf/s24-session-headroom`) and a read of `tiann/iDroid` and `AFK-surf/xnulinux`.

---

## 0. Who you are and what you are doing

You are porting OneiOS from **hosted XNU** (`runtime/xnuhost`: Apple's XNU run as one Linux process, every iOS system
call, Mach trap, page fault, IPI and timer relayed through Linux signals, futexes and `mmap`) to a **native runtime**:
iOS user space runs as ordinary Linux processes on One UI's own kernel, and a OneiOS-owned user-space kernel
personality answers iOS's system calls in-process, the design `tiann/iDroid`'s `ikernel` proved (iOS 27.2.1 to the
Home Screen and apps at 100-108 FPS page drags on a 120 Hz Adreno 840 phone, no root, no hypervisor).

The goal is **native performance on the full hardware of the Galaxy S24 Ultra (SM-S928B, SM8650, Adreno 750, 1440x3120
at 120 Hz, 8 cores, 12 GB)** while **keeping every hardware integration OneiOS already has** (Wi-Fi as a real `en0`
that wifid manages, cellular, Bluetooth, audio, camera, haptics, sensors, battery, brightness, thermal, touch, pen,
the encoder, AWDL, the keystore, the device identity iPhone18,2 / iOS 27.0.1 `24A446`). You rewrite the runtime's
core (CPU, memory, IPC, scheduling, GPU, display); you **reuse** the hardware bridges (`runtime/bridges/*`), which are
host-side Rust and already speak to the real hardware.

You do not finish this in one sitting. Work in the phases of section 6, each one ending in a phone-proven state, and
never leave the tree in a state where the existing hosted-XNU session no longer works.

## 1. Read first (in this order)

1. `CLAUDE.md` (the owner's rules: every rule there applies; section 3 repeats the ones that matter most here).
2. `README.md` (status), `docs/architecture.md`, `docs/booter.md`, `docs/gpu.md`, `docs/hardware.md`,
   `docs/userland.md`, `docs/switches.md`, `oneos/interface.md` (the switch ABI with the OneOS app), `docs/building.md`.
3. The reference designs, read-only, cloned outside the tree (never vendored into OneiOS):
   - `https://github.com/tiann/iDroid` (GPL-3.0): `docs/architecture.md`, `gpu/README.md`, `kernel/trap.{h,cpp}`,
     `kernel/entry.S` (`idroid_fast_svc_entry`), `kernel/loader.cpp` (`patch_shared_cache_fast_svc`,
     `emit_svc_trampoline`), `kernel/ipc.cpp`, `kernel/mig.cpp`, `kernel/vm.cpp`, `kernel/memobj.cpp`,
     `kernel/iokit.cpp`, `kernel/iosurface.cpp`, `kernel/kevent.cpp`, `kernel/threads.cpp`, `kernel/signals.cpp`,
     `kernel/shm.cpp`, `kernel/display_link.h`, `gpu/host/frame_hint.hpp`, `tools/fwprep/cache.go`, `KNOWN-ISSUES.md`.
   - `https://github.com/AFK-surf/xnulinux` (for its GPU split and channels only: `gpu/xnu-m2v-remote/README.md`,
     `gpu/xnu-drm/`, `kexts/XnuChan`). Its CPU design (XNU as a Linux kernel module driving the MMU) is **out of
     scope** on this phone.
4. The measurements this port must beat (section 2), and the session logs in `out/session-logs/` (open with `rg -a`:
   they contain NUL bytes): `ab-perf7-1/`, `ab-perf7-2/`, `ab-perf9-1/`, `1796972397.log` (the fastest Wi-Fi minute).

## 2. Baseline (hosted XNU, measured on the phone, 2026-12-12)

| What | Hosted XNU now | Where measured |
|---|---|---|
| Apps benchmark FPS (KMS-confirmed) | 31.99 / 32.09 | `ab-perf7-{1,2}` (`oneios-tool phone benchmark run OUT apps 38 92 62 92 --app-dwell-ms 4000`) |
| Worst-window p95 / p99 frame interval | 101-117 ms / 183-200 ms | same |
| Case / SoC peak | 48.6-50.1 C / 95-97 C | same |
| Syscall hand-off (SIGSYS, futex to the vCPU, back) | about 22 us plus XNU's work (12 us p50, 64 us mean) | `perf:` lines, `ab-perf7-1` |
| Page fault ("maps by release") | 49 us p50, 77 us mean; 633k per 30 s, 485k of 593k guest faults refills | `perf:`, `0101:` lines |
| Wake to IPI | 1.8 ms mean; Mach RPC round trip 0.8 ms | `wake:`, `rpc:` lines |
| Host CPU | 627% of 800%, of which Linux sys 305% | `thermal: 30 s` line |
| Display | CPU copy of every frame (about 1 GB/s), GPU blit never starts | `display: drm damage` line |
| iOS RAM | 5,324 of 11,084 MiB (`ram=auto`: 2,048 headroom, 850 task page tables, 256 GPU, 7%) | the `ram=auto` line |
| Wi-Fi download | about 120 Mb/s peak (ring drops, guest per-packet CPU) | `wifi: 60 s` lines; `oneios-tool phone wifi speed` |

**Targets of the native runtime:** 120 FPS on the Home Screen page drag and app launches at the native mode
1440x3120@120 (never a lower resolution or refresh rate to get there); p95 frame interval under 16.7 ms in the same
workloads; iOS RAM: everything but the measured headroom of the way back; Wi-Fi 300-400 Mb/s on fast.com; case
temperature no higher than hosted XNU's at the same workload.

## 3. Guardrails (the owner's rules, and the port's own). Breaking one is a failed task.

### 3.1 The owner's rules that bind every step
- **Fix, do not only probe.** Every attempt (a commit, a phone boot, a helper's task) is a fix, or a fix plus a lasting
  tool. Never a change that only adds log lines to look at on the next boot. Start from logs already there, trace to
  the cause in code, fix the cause, and say what changed, how it was tested, and which phone lines prove it. A lasting
  tool (an `oneios-tool` command, a cheap log line that stays on) is fine. Give this rule to every helper you start.
- **iOS's RAM is never swapped.** Locked, unswapped memory at the most that fits, all CPU cores, no caps of ours on the
  GPU; keep only the headroom the way back needs (`ram-session-reserve`). In the native runtime this means: iOS's
  processes in their own cgroup (v2) with `memory.swap.max=0` (One UI's zram is swap), `memory.min` at iOS's working
  set, no zram for them, and jetsam emulated by OneiOS (section 5.4), never by the kernel's OOM killer or lmkd.
- **The way back to One UI must always work.** The runtime and its helpers never grab the side keys (event0, event2,
  event4), never run realtime threads (no `SCHED_FIFO`/`SCHED_RR`/`SCHED_DEADLINE`), never leave their namespace or
  cgroup, never lower their OOM score below One UI's floor, never write under `/sys/power`, never reboot. The return
  (`runtime/scripts/oneios_return.sh`, `oneos/interface.md`) must bring One UI back from any state: a crashed runtime,
  a hung iOS process, a full disk, a GPU fault. Phone tools run as root beside One UI and restore what they change.
- **No sleep, no until/for wait loops** in your own commands. Start long jobs (builds, host tests, copies) as background
  tasks and wait for their completion notice; follow live logs with `oneios-tool phone log --follow` under a filter.
- **No qemu boots.** Fast host tests (`runtime/host-tests.sh`, unit tests), build, then test on the phone attached
  (`adb devices -l`). If no phone is attached, say "not booted" and list what to stage and the proof lines.
- **The test phone is `R5CX315X6FT` (USB).** `192.168.1.50:5555` on adb is the owner's iPhone: never use it. Pin
  `ANDROID_SERIAL=R5CX315X6FT` (or `--serial`) on every phone command and script.
- **No unbooted S24 Ultra default flips in releases**, and **owner approval before disabling a capability or
  downgrading a backend**. The native runtime ships as a new backend beside hosted XNU (section 4.1); it becomes the
  S24 Ultra default only after an A/B phone comparison of `frame:`, `touch:` and `thermal:` lines, and with the owner's
  yes. Hosted XNU stays buildable and selectable until the owner retires it.
- **Improvements ship enabled on update**, with an off switch or documented rollback for risky ones; never relax
  thermal or recovery safeguards (the 55 C case stop of the benchmark, the CPU cap policy, the thermal lines).
- **Never single-threaded GPU or frame-path work.** No full-frame CPU scans, tile hashing, blits or format conversions
  on the frame path; do it on the GPU, or split across worker threads when CPU work is unavoidable.
- **One Rust build interface.** Every build step lives in `tools/oneios-tool` (`oneios-tool build native-runtime`,
  included in `oneios-tool build all` with a documented opt-out); no Bash, Python or second build entry point. **No
  Python** anywhere. Pinned third-party internals (Mesa, metal2vulkan) may keep their own build inside their checkout.
- **Rust is the language** of the new runtime (as `runtime/` already is), with assembly only for the trap entry and
  context switches. Run `cargo fmt --all` after every Rust edit and verify `cargo fmt --all --check`.
- **No Apple files in git or releases.** IPSWs, the shared cache, kernelcaches, the image set, anything built from them
  stay in `out/` and `inputs/`. A patched shared cache is built on the phone or into `out/`, never committed.
- **Docs in the same commit.** Use the table in `CLAUDE.md` ("Keep the docs up to date"). A new
  `docs/native-runtime.md` describes the design, the ABI with the bridges, the switches, what is tested and what is
  not; mark guesses as guesses. No emojis in docs.
- **Commits:** pathspec only (`git commit -- <paths>`), never `git add -A`, never another agent's hunks; branch from
  `main` (`native-runtime/<part>`), pull --rebase before pushing. Every update to the owner carries a categorized
  changelog with commit/PR links and says what was phone-booted versus host-tested.
- **Diagnostics in kernel patches** stay guarded before any dereference (applies to the hosted-XNU tree you keep).
- **Apple binaries:** summarize symbol and selector chains concisely; no long disassembly dumps, no EL2/RKP framing.
- **Privacy:** never send the owner's email address or personal details to any service; no Apple file, email or
  personal detail to the iOSOnAnd tracker; ask before posting any image there.

### 3.2 Licensing (a gate, decided by the owner before any code is written)
`iDroid` is **GPL-3.0**; OneiOS is **MIT**. Do not copy, translate line by line, or paste iDroid code into the OneiOS
tree. Ask the owner to choose one, and record the choice in `docs/native-runtime.md` and `docs/references.md`:
1. **Clean-room in Rust (recommended):** read iDroid's docs and code for the design only, write OneiOS's own code under
   MIT, credit iDroid in `docs/references.md` for each idea taken (the fast-svc trampolines, the shared arena, the
   frame hint session, the zero-copy present).
2. **A GPL fork as a separate program:** fork iDroid into its own repository (`external/ikernel-oneios`, GPL-3.0,
   pinned in `scripts/setup/get-references.sh`), run it as a separate executable that OneiOS's MIT runtime starts and
   talks to over a documented ABI (mere aggregation). No GPL source enters the MIT tree; releases ship its source.

### 3.3 Guardrails of the port itself
- **Hosted XNU keeps working at every commit.** `oneios-tool build all`, `runtime/host-tests.sh`, and a hosted session
  on the phone must pass as they do today. The native runtime is additive until the owner switches.
- **Same image set, same identity.** iPhone18,2, iOS 27.0.1 `24A446`, built by `oneios-tool build image` from
  `inputs/`. Shared cache patches are chosen by the cache's UUID and refuse an unknown cache, with one line naming it.
  No change of the firmware the owner chose without asking.
- **Patching iOS code** (the shared cache's `svc #0x80` sites, `mrs tpidr_el0`, PAC forms) is done ahead of the boot
  into a copy in `out/` or on the phone's stage, verified (every patched site listed with its old and new word and
  counted), and reversible. Never patch a page a running process has mapped.
- **PAC:** turn the iOS processes' PAC keys off with `prctl(PR_PAC_SET_ENABLED_KEYS)` (One UI's kernel is 6.1; check
  it at start and refuse with one line if missing), as iDroid does; never disable PAC for One UI's processes.
- **Isolation:** every iOS process is a child of the runtime, in one mount namespace and one cgroup of its own, with
  a seccomp filter that traps `svc #0x80` (and only lets through the Linux system calls the runtime's own code
  makes, keyed on the instruction's address range). iOS code can never reach a Linux system call directly.
- **Sandbox and code signing are not dropped silently.** Where the native runtime cannot enforce what XNU enforced
  (the sandbox profiles, AMFI, entitlements), it logs the gap once per kind and says so in `docs/native-runtime.md`.
  A process the runtime cannot run correctly is refused with a line, never half-run.
- **Every subsystem has a counter line** that stays on (cheap, once per 10 s or 60 s), in the style of today's
  `perf:`, `gpu:`, `display:`, `wifi:` lines, so a phone boot proves or disproves a change without a new probe.
- **No polling without a sleep, no busy loops** anywhere: waits are futexes, eventfds, poll(2) or condition variables;
  a timed wait has a reason in its comment.
- **Thermal:** the runtime reads the same thermal zones and applies the same S24 Ultra cap policy
  (`runtime/scripts/oneios_switch.sh` `s24u-hot`, `s24-case-cpu-cap`), and the benchmark's 55 C case stop stays.
- **Parallel helpers** work on the same branch with disjoint file ownership (CLAUDE.md "Several agents"); a helper that
  stops early archives its uncommitted diff before its worktree is removed.

## 4. The architecture to build

### 4.1 Where it sits
- A new backend `session-mode=native` beside `hosted` (`runtime/xnuhost/src/config.rs`, `docs/switches.md`), chosen per
  device profile; hosted stays the default until the A/B gate. The switch script (`runtime/scripts/oneios_switch.sh`)
  and the OneOS app ABI (`oneos/interface.md`) start whichever backend the config names; the takeover of the display,
  touch and the way back are unchanged.
- New crate(s) under `runtime/`: `native/` (the kernel personality: traps, Mach, BSD, IOKit, VM, threads, signals,
  kevent, workqueue), `native/stub` (the per-process entry, trampolines, assembly), and the reuse of `runtime/bridges`
  through a new in-process transport (4.6).

### 4.2 CPU and system calls (the biggest win: 22 us to about 0.1 us per call)
- Each iOS process is a Linux process forked by the runtime; each iOS thread is a Linux thread. Linux's own scheduler
  (EAS, uclamp, the `top-app`-style cgroups) runs them: no vCPUs, no IPIs, no futex hand-off to another process.
- **Fast path:** ahead of boot, rewrite each `svc #0x80` in `libsystem_kernel.dylib` and in-cache `dyld` into a branch
  to a per-image trampoline that saves the scratch registers and calls the runtime's entry in the same thread (iDroid
  `emit_svc_trampoline`, `idroid_fast_svc_entry`; more than 99% of traps). **Slow path:** any other `svc #0x80`
  (JIT'd or unpatched code) arrives as SIGSYS from the seccomp filter and goes to the same dispatcher.
- The dispatcher answers BSD calls by mapping them to Linux calls where the semantics match (files, sockets, time,
  mmap of anonymous memory), and by its own implementation where they do not (Mach traps, `proc_info`, `sysctl`,
  `csops`, `kqueue`/`kevent`, the pthread workqueue, `ulock`, `psynch`, `bsdthread_*`, `__mac_syscall`).
- `TPIDR_EL0`: iOS's TSD and the runtime's thread state coexist as iDroid does (rewrite `mrs xN, tpidr_el0` in the
  libraries that read it; keep the runtime's per-thread pointer reachable from the entry).
- QoS: iOS's QoS classes and `PRIO_DARWIN_BG` map to nice, uclamp and cgroup placement; user-interactive work (backboardd
  render threads, the frontmost app's main thread) gets the top-app treatment. Never a realtime class.
- Frame-critical threads (backboardd's render server, the GPU submitters) report to an Android performance hint session
  where the Power HAL offers one (iDroid `gpu/host/frame_hint.hpp`); otherwise uclamp.min on those threads only.

### 4.3 Mach IPC and kernel state
- Ports, rights, messages, port sets, MIG routines of kernel objects, the process table, memory entries and IOSurfaces
  live in one shared memory arena mapped into every iOS process and the runtime (iDroid `shm.cpp`), with lock-free or
  futex-based queues: a `mach_msg` from one process to another is a copy into the arena and a futex wake of the
  receiver, no runtime round trip. Out-of-line memory moves by sharing pages (memfd), not by copying.
- Target: a Mach RPC round trip under 30 us (hosted: 813 us mean), measured by a lasting `rpc:` line.

### 4.4 Memory: full RAM, native faults, never swapped
- iOS memory is Linux memory: `vm_allocate`, `mach_vm_map`, `mmap` become Linux `mmap` of anonymous or memfd-backed
  memory; faults are Linux's own (1-2 us). No guest-physical RAM block, no pmap, no refault storm.
- The iOS cgroup: `memory.swap.max=0`, `memory.min` sized from the session's working set, `memory.max` = MemTotal
  less the measured headroom of the way back (start from today's `ram-session-reserve` 2048M, lower it only after a
  boot shows the return works with less). The runtime prefaults and `mlock`s what XNU wired (GPU memory, IOSurfaces,
  the shared cache's hot pages) and nothing must reach zram.
- **Jetsam**: iOS's per-process limits (`com.apple.jetsamproperties` plists, the Supplemental overlay OneiOS already
  writes) enforced by the runtime from the cgroup's PSI and per-process RSS: a process over its limit gets iOS's own
  jetsam exit (reason and limit logged, `memorystatus` answers as XNU would), never a Linux OOM kill.
- `memorystatus_control`, `task_info`, `vm_statistics64` answer from real Linux numbers so iOS's own memory pressure
  logic behaves.

### 4.5 GPU: full acceleration, native driver, no translation inside a hosted kernel
Preferred design (most native): **Metal runs in the iOS process on the real GPU.**
- The Metal driver bundle (`userland/metal/rt`, metal2vulkan-rt) links a Turnip built with Mesa's **KGSL backend**
  (`external/mesa-droidvm`), which talks to `/dev/kgsl-3d0` directly: its ioctls are Linux system calls made from the
  driver's own code range (allowed by the seccomp filter by address, never from iOS code). One Vulkan device per
  process, as Metal on an iPhone has one device per process. No virtio-gpu, no drm2kgsl, no guest Turnip over IOKit.
- Fallback design (if a per-process KGSL device proves unworkable: memory per context, the GPU's context limit, or
  sandboxing): one native **gpu-host** process (iDroid's model, xnulinux `xnu-m2v-remote`'s cut) runs metal2vulkan-rt
  on Turnip-KGSL or on Qualcomm's Vulkan driver, and the bundle in iOS only serializes Metal's calls over the arena
  (objects named by the caller, no reply unless a value comes back, buffers' changed pages only).
- Keep the capability flags and the Mesa patch set of `docs/gpu.md` (do not disable a working capability without the
  owner's yes). Shader and pipeline caches persist on the phone's data.
- GPU memory (IOSurfaces, MTLBuffers, textures) is KGSL memory exported as dma-buf so the display and the encoder take
  it with no copy.

### 4.6 Display: zero copy at 120 Hz
- The takeover stays (surfaceflinger stopped, DRM master on `/dev/dri/card0`, the same KMS mode 1440x3120@120).
- backboardd's final framebuffer is an IOSurface whose memory is a KGSL dma-buf; the runtime imports it with
  `PRIME_FD_TO_HANDLE` + `ADDFB2` once per buffer and flips it with an atomic commit per frame: **direct scanout, no
  CPU copy, no GPU blit, no tile hash** (today: about 1 GB/s CPU copy). Keep the CPU copy only as a logged fallback
  when an atomic test-commit refuses the buffer (format, pitch, modifier), and say why in one line.
- Present pacing from the KMS vblank/flip events (as today's `drm_events_main`); the `display:` and `frame:` lines stay
  with the same fields so the A/B compares like with like.

### 4.7 The hardware: keep everything, through IOKit services the runtime provides
The runtime's IOKit registry is built from OneiOS's device tree and identity (as `runtime/loader` builds the hosted one
today), and each service the hosted kernel's drivers (`kernel/patches/oneios-hosted/*`, `drivers/*`) publish now is
published by the runtime instead, backed by the existing bridge in `runtime/bridges`:

| Area | Today (hosted XNU) | Native runtime |
|---|---|---|
| Wi-Fi (`en0`, wifid) | `OneiOSWifi.cpp` (IO80211 classes, Apple80211 requests) -> virtio-net -> `runtime/bridges/wifi` (nl80211, supplicant, AF_PACKET) | The same IO80211/Apple80211 surface answered by the runtime (scan, join, link, RSSI, power) from `runtime/bridges/wifi`'s station and supplicant code, so wifid shows Wi-Fi, joins and scans as now. **Data path:** iOS sockets become Linux sockets on wlan0's network (native throughput, no virtio ring, no AF_PACKET copy); `en0`'s addresses, routes and DNS as iOS sees them mirror wlan0's. Target 300-400 Mb/s on `oneios-tool phone wifi speed` |
| AWDL / AirDrop (Wonder) | `OneiOSAwdl*`, Wonder bridge | Same protocol engine (`drivers/net/awdl`), published as `awdl0` by the runtime, frames through the Wonder bridge |
| Cellular / baseband, SIM | `runtime/bridges/{cell,baseband}` | Unchanged bridges; the runtime publishes the services CommCenter reads |
| Bluetooth | `runtime/bridges/bt` | Unchanged bridge |
| Audio, haptics (Actuator) | IOAudio2 archive, `runtime/bridges/{audio,haptics}` | The runtime publishes the audio devices; PCM through a shared ring (no syscall per period) |
| Camera | `drivers/camera`, `runtime/bridges/camera` | Same bridge; frames as dma-buf IOSurfaces, no copy |
| Touch, pen, buttons | hid patches, NativeHidInput | evdev of `sec_touchscreen` and the pen read by the runtime, HID event services as today; never grab event0/2/4 |
| Sensors, battery, brightness, thermal, keystore, encoder | `runtime/bridges/*` | Unchanged bridges behind runtime-published services |

The bridges keep their logic and tests; only their transport to iOS changes (from virtio and hostcalls to the
runtime's in-process service table). Each bridge's `60 s` line stays.

### 4.8 What is not carried over (say so, do not hide it)
Hosted-XNU-only work that has no meaning in the native runtime (the task trim, `ram=auto`'s page-table budget, the vCPU
scheduler patches 0081/0091, the fault-around, virtio devices) stays in the hosted backend. List in
`docs/native-runtime.md` what each native subsystem replaces. Open questions to answer before claiming parity:
FairPlay-encrypted App Store apps (today's `sapd` path, `docs/sapd.md`), the sandbox, code-signing enforcement,
`launchd`'s kernel interfaces, kexts that iOS expects but OneiOS does not yet provide.

## 5. Proof: how each phase is measured on the phone
- Host tests first: `runtime/host-tests.sh`, `cargo test` of the new crates (trap decoding, the trampoline emitter
  against a fixture cache, Mach message layout against XNU's headers, the arena's queues under contention, the jetsam
  policy, the KMS import's checks). No qemu.
- Phone: `oneios-tool phone stage runtime-asis DIR`, `phone conf set session-mode=native`, `phone switch`, then:
  - `oneios-tool phone benchmark run OUT apps 38 92 62 92 --app-dwell-ms 4000` (FPS, p95/p99, case/SoC peaks);
  - `oneios-tool phone wifi speed OUT` (fast.com in Safari, wlan0 Mb/s per second, the result's screenshot);
  - `oneios-tool phone pull-log`, `oneios-tool ioslog health`, `oneios-tool log summary`;
  - the return: `oneios-tool phone return`, then `phone status` shows One UI back; repeat from a crashed runtime.
- A/B against hosted XNU on the same day, same phone, same temperature start, plugged in, Safari and Messages in the
  dock: `frame:`, `touch:`, `thermal:` lines side by side. Report both and the deltas.

## 6. Phases (each ends in a phone-proven state and a commit with its docs)

| Phase | Done when |
|---|---|
| 0. Gate | Owner chose the license route (3.2); `docs/native-runtime.md` has the design; the baseline of section 2 re-measured |
| 1. Loader and traps | `launchd` of the 24A446 image starts under the native runtime with the fast-svc path (count of patched sites logged, slow-path SIGSYS counted); `syscalls: 10 s` line shows fast/slow counts and mean cost |
| 2. Mach, BSD, kevent, workqueue | launchd brings up the daemons that the hosted boot brings up (compare `ioslog health`); `rpc:` line under 30 us mean |
| 3. Memory and jetsam | iOS's cgroup with swap 0 and the RAM target met (`mem:` line: limit, RSS, PSI, jetsam exits); no Linux OOM kill in a 30-minute session |
| 4. IOKit and the bridges | touch, buttons, display, audio, battery, sensors, Wi-Fi control (scan, join, RSSI) and the rest of 4.7 working, each with its bridge line |
| 5. GPU | Metal on Turnip-KGSL in-process (or the gpu-host fallback); backboardd and SpringBoard drawing on the GPU; `gpu:` line |
| 6. Display | direct scanout at 1440x3120@120: `display:` shows 0 bytes CPU-copied; benchmark at or above hosted's FPS |
| 7. Wi-Fi data path and the rest | iOS sockets on wlan0; fast.com 300-400 Mb/s; AWDL, camera, cellular, encoder |
| 8. A/B and the switch | the A/B table of section 5 at or above target; owner's yes before `session-mode=native` becomes the S24 Ultra default; release notes with links and the booted/host-tested split |

At each phase: commit with docs, push, a short changelog to the owner with links, and what is left. If a phase
uncovers that the design cannot work (for example, the GPU's per-process contexts), stop, write the evidence and the
alternative in `docs/native-runtime.md`, and ask the owner before changing course.

## 7. Things to never do
- Never disable PAC, SELinux, or any protection for One UI's own processes; changes are confined to iOS's processes.
- Never load a kernel module, patch the running Linux kernel, or touch the hypervisor or EL2. The native runtime is
  user space on One UI's stock kernel.
- Never remove the hosted backend, its switches or its tests without the owner's explicit yes.
- Never claim a target met from host tests: only the phone's lines prove FPS, temperatures, Wi-Fi speed and the return.
- Never update the iOSOnAnd tracker from a host-only result; ask before posting any image there.

## 8. References (all of them, with what each is for)

Clone references outside the tree, or pin them in `scripts/setup/get-references.sh` and `docs/references.md` with
their commit. Never vendor GPL code into the MIT tree (3.2).

### 8.1 The designs this port follows
| Reference | Pin seen | License | Take |
|---|---|---|---|
| [tiann/iDroid](https://github.com/tiann/iDroid) | `2340844` (2026-12-12) | GPL-3.0 | The whole user-space kernel design: `kernel/` (26,424 lines C++, map in 9.1), `kernel/entry.S`, `tools/fwprep/cache.go` (shared cache rebase at slide 0, thread-pointer and PAC rewrites, `codePatches` by cache UUID), `gpu/host/` (`gpu-host.cpp`, `display_out.hpp`, `frame_hint.hpp`, `vulkan_shim.c`), `guest/{audio,camera,dns}`, `docs/architecture.md`, `docs/gpu/` (driver workaround notes: Adreno 740 Turnip, attachment feedback loops, TwoPlaneBlend), `KNOWN-ISSUES.md` (what still breaks: the network in some apps, Wi-Fi shown off) |
| [AFK-surf/xnulinux](https://github.com/AFK-surf/xnulinux) | `1b3b8f8` | per file: APSL-2.0, GPL-2.0, MIT, BSD-2-Clause-Patent (`LICENSES/`) | `gpu/xnu-m2v-remote/` (Metal-level remoting: caller-named objects, no reply unless a value returns, changed pages only), `gpu/xnu-drm/xnudrmd.c` (Venus/virgl bridge), `kexts/XnuChan` (rings with no polling), `docs/smp.md`, `docs/hosted-service.md` |
| [steelbrain/reims-vgpu](https://github.com/steelbrain/reims-vgpu) | iDroid pins `abc5591f` | see repo | The paravirtual Metal device iDroid uses (guest bundle + host library); the serialization protocol if the gpu-host fallback (4.5) is chosen |
| [steelbrain/metal2vulkan](https://github.com/steelbrain/metal2vulkan) | ours: `d8735b75` + `userland/metal/rt/patches`; iDroid: `ea3ae5c0` | see repo | The Metal to Vulkan translator (already ours as metal2vulkan-rt) |
| [bylaws/libadrenotools](https://github.com/bylaws/libadrenotools) | iDroid pins `8fae8ce2` | BSD-2-Clause | Loading a custom Vulkan driver (Turnip) in an Android process; only for the gpu-host fallback |
| Mesa ([freedesktop](https://gitlab.freedesktop.org/mesa/mesa)), Turnip with the KGSL backend | ours: `external/mesa-droidvm` (`droidvm`, `cecc0e9`) + `userland/metal` Mesa patches (46); iDroid: `fe24cbae` | MIT | The Vulkan driver on `/dev/kgsl-3d0` directly (4.5) |

### 8.2 OneiOS's own code that the native runtime reuses (do not rewrite)
| Path | Reuse |
|---|---|
| `runtime/bridges/{wifi,cell,baseband,bt,audio,haptics,camera,sensors,battery,brightness,thermal,encoder,cpu,hw,hal,net}`, `runtime/bridges/keystore.rs` | Every hardware bridge, its tests and its 60 s lines; only the transport to iOS changes |
| `runtime/bridges/wifi/{station,supplicant,nl,wlan,awdl,wonder,traffic}.rs` | Wi-Fi control (scan, join, RSSI, power, scans while joined) behind the runtime's IO80211 answers; AWDL |
| `drivers/net/awdl/*.c`, `drivers/net/oneios_wifi_proto.h`, `kernel/patches/oneios-hosted/net/OneiOSWifi.cpp` | The Apple80211 request and event semantics wifid expects (port the semantics to Rust, not the IOKit C++) |
| `runtime/xnuhost/src/display.rs`, `display/` | KMS takeover, atomic commits, flip events, the mode 1440x3120@120, `export_buffer`, `udmabuf_for_scanout`; extend with PRIME import + `ADDFB2` for direct scanout |
| `runtime/xnuhost/src/gpu3d_kgsl.rs`, `external/virglrenderer` `drm2kgsl` | KGSL ioctl knowledge (contexts, gpuobj, timestamps, fences) for in-process Turnip-KGSL |
| `userland/metal/rt/`, `RtSwitches.inc`, `bridge/src/abi/device.rs` | metal2vulkan-rt, its per-process GPU memory budgets and capability flags |
| `runtime/loader`, the device tree, `tools/oneios-tool` image crates (`oneios-image`, `oneios-imagebuild`, `oneios-tweaks`) | The IOKit registry source, the 24A446 image set, root tweaks, `daemons.toml` jetsam policy, the launchd overlay |
| `userland/helpers/` (`oneios-init`, `oneios-oslog`, `oneios-thermal`, ...) | Guest helpers keep running as iOS processes |
| `runtime/scripts/oneios_switch.sh`, `oneios_return.sh`, `oneos/interface.md` | The switch and the way back, unchanged in contract |
| `tools/oneios-tool` phone commands (`benchmark`, `wifi speed`, `pull-log`, `log summary`, `ioslog`) | The proof tools of section 5 |
| `tools/sapd`, `docs/sapd.md` | Apple ID and store services; the FairPlay question (4.8) |

### 8.3 Apple open source (headers and ABIs to implement against; APSL-2.0, read for the ABI)
| Source | For |
|---|---|
| [apple-oss-distributions/xnu](https://github.com/apple-oss-distributions/xnu) (the release matching iOS 27's kernel) | `bsd/kern/syscalls.master` (BSD numbers), `osfmk/mach/*.defs` and `mach/message.h` (Mach message layout, MIG), `osfmk/mach/arm/traps`, `libsyscall/` (what `libsystem_kernel` expects of each trap), `bsd/sys/event.h` (kevent), `bsd/pthread/workqueue_*.h`, `bsd/sys/ulock.h`, `osfmk/arm/cpu_capabilities.h` + `commpage` (the commpage layout, `USER_TIMEBASE`), `bsd/kern/kern_memorystatus.c` (jetsam semantics), `iokit/IOKit/*.h` (user client ABI) |
| [apple-oss-distributions/libpthread](https://github.com/apple-oss-distributions/libpthread) | `bsdthread_register`, workqueue and kevent-workloop ABI, `psynch` |
| [apple-oss-distributions/libdispatch](https://github.com/apple-oss-distributions/libdispatch) | What the workqueue must deliver (QoS buckets, overcommit, workloops) |
| [apple-oss-distributions/dyld](https://github.com/apple-oss-distributions/dyld) | Shared cache format (`dyld_cache_format.h`), the cache's image list for the trampoline patcher |
| [apple-oss-distributions/IOKitUser](https://github.com/apple-oss-distributions/IOKitUser), [IOHIDFamily](https://github.com/apple-oss-distributions/IOHIDFamily), [IONetworkingFamily](https://github.com/apple-oss-distributions/IONetworkingFamily) (`bb910e2`, already used) | IOKit registry/user-client calls, HID event services, `en0`'s ioctls |
| [apple-oss-distributions/Libc](https://github.com/apple-oss-distributions/Libc), [libplatform](https://github.com/apple-oss-distributions/libplatform), [libmalloc](https://github.com/apple-oss-distributions/libmalloc) | `os_unfair_lock`, `os_once` and malloc's kernel calls (deferred reclaim, `mach_vm_*` patterns) |

### 8.4 Linux interfaces the runtime is built on (One UI's 6.1 kernel)
`seccomp(2)` (`SECCOMP_RET_TRAP` keyed on instruction pointer ranges), `prctl(PR_PAC_SET_ENABLED_KEYS)` (Linux 5.13+),
`futex(2)` and `futex_waitv` (5.16+), `memfd_create` + `MFD_HUGETLB`/THP, `mmap`/`mremap`/`madvise(MADV_POPULATE_*)`,
`mlock2(MLOCK_ONFAULT)`, cgroup v2 (`memory.min/max/swap.max/events`, `cpu.uclamp.*`, `cpuset`), PSI
(`memory.pressure` triggers), `sched_setattr` (uclamp, never RT), `pidfd_open`/`pidfd_send_signal`, `epoll` (kevent's
backing), `io_uring` where the kernel allows it (file I/O batching), KGSL uapi (`include/uapi/linux/msm_kgsl.h`), DRM
KMS uapi (atomic, `PRIME_FD_TO_HANDLE`, `ADDFB2`, `IN_FENCE_FD`), `udmabuf`, dma-buf sync (`DMA_BUF_IOCTL_SYNC`,
`EXPORT_SYNC_FILE`), Android's `APerformanceHint` (through the Power HAL's AIDL `IPower.createHintSession` while One
UI's framework is stopped; check it exists before relying on it).

## 9. What to port to Rust, file by file, and how to make each fast

### 9.1 The kernel personality (`runtime/native/`), from iDroid's `kernel/` (sizes in C++ lines)
| iDroid file (lines) | Rust module | What it does | Speed notes (the reason it is fast) |
|---|---|---|---|
| `entry.S` (241), `trap.cpp` (132), `loader.cpp` (939) | `native/stub/entry.S`, `trap.rs`, `loader.rs`, `patch.rs` | Trap entry, dispatch, Mach-O/dyld/shared-cache mapping, the `svc #0x80` trampolines and `tpidr_el0` rewrites | The fast-svc path: a branch, not a signal (about 0.1 us against our 22 us); the cache mapped once from the prepared file so every process shares its physical pages |
| `isa_compat.cpp` (261) | `isa.rs` | PAC/LSE/RCpc/FP16 forms the CPU lacks | SM8650 has LSE, RCpc and PAuth: keep only what this CPU needs; our `stub/src/main.rs` `emulate_in_stub` already has the decoders |
| `commpage.cpp` (138), `darwin.cpp` (315), `identity.cpp` (95) | `commpage.rs`, `identity.rs` | The commpage, sysctl identity (iPhone18,2) | `USER_TIMEBASE` set so `mach_absolute_time` never traps (hosted XNU traps it under a scaled timebase) |
| `bsd.cpp` (2002), `bsd_fd.cpp` (73), `bsd_fs.cpp` (1446), `bsd_lock.cpp` (73), `bsd_misc.cpp` (607), `bsd_proc.cpp` (174), `bsd_sysctl.cpp` (439), `path.cpp` (246) | `bsd/{mod,fd,fs,lock,misc,proc,sysctl,path}.rs` | BSD system calls on Linux | Pass straight through where semantics match (no copy, no lookup); a flat fd table; path translation cached per process |
| `bsd_net.cpp` (1322), `bsd_if.cpp` (510) | `bsd/{net,ifnet}.rs` | Sockets, `ioctl(SIOC*)`, routes, `en0` as iOS sees it | Sockets are Linux sockets on wlan0's network: the Wi-Fi data path at native speed (300-400 Mb/s target) with no virtio ring; `en0`/`awdl0` facts from the Wi-Fi bridge |
| `proc.cpp` (1356), `threads.cpp` (474), `signals.cpp` (729) | `proc.rs`, `thread.rs`, `signal.rs` | fork/exec/posix_spawn, threads, signals, exceptions | posix_spawn as `clone3` + exec of the runtime's loader; no per-thread runtime thread |
| `kevent.cpp` (1627) | `kevent.rs` | kqueue/kevent, workloops | Backed by `epoll` + futexes; workloop threads are the workqueue's |
| `ipc.cpp` (2688), `mig.cpp` (815), `mach.cpp` (340), `shm.cpp` (242) | `mach/{ipc,mig,traps,arena}.rs` | Ports, rights, messages, port sets, timers, MIG of kernel objects, the shared arena | Messages copied once into the arena, futex wake of the receiver; out-of-line memory by page sharing; target RPC under 30 us |
| `vm.cpp` (443), `memobj.cpp` (1646) | `vm.rs`, `memobj.rs` | `mach_vm_*`, memory entries, copy-on-write, purgeable | Linux `mmap` of memfd; faults native; THP for large heaps; jetsam and `memorystatus` from cgroup numbers (4.4) |
| `iokit.cpp` (3033) | `iokit/{registry,user_client,services}.rs` | The registry from the device tree and every service's user client | Each OneiOS hardware service (4.7) is a Rust service object backed by its bridge |
| `iosurface.cpp` (572) | `iosurface.rs` | IOSurfaces | Backed by KGSL dma-buf (GPU) or memfd (CPU); the display scans them out and the encoder reads them without a copy |
| `gpu.cpp` (816) | `gpu.rs` | The accelerator's user clients (iDroid: relayed to gpu-host) | Preferred: none needed, Turnip-KGSL in-process (4.5); fallback: the arena-based Metal call relay |
| `codesign.cpp` (338) | `codesign.rs` | `csops`, code directory answers | Answer from the image's own signatures; no per-page hashing at runtime |
| `hostlink.cpp` (1191), `display_link.h` | `bridges.rs` (the service table to `runtime/bridges`) | iDroid's link to the Android app | Replaced by in-process calls into the existing Rust bridges (no socket hop) |
| `battery.cpp` (153), `torch.cpp` (627) | services over `runtime/bridges/{battery,camera}` | Battery and flash | Reuse the bridges |
| `log.cpp` (95), `main.cpp` (226) | `log.rs`, `main.rs` | Logging, start | One lasting counter line per subsystem (section 3.3) |
| `gen/mig_names.inc`, `gen/trap_names.inc` (iDroid makes them with Python) | build.rs in Rust, or `oneios-tool` | Names of MIG routines and traps from the xnu headers | Generated by Rust from the xnu headers at build time (no Python) |

### 9.2 Around the kernel personality
| iDroid part | OneiOS equivalent | Notes |
|---|---|---|
| `tools/fwprep` (Go, 8,669 lines): `cache.go`, `registry.go`, `data.go`, `launchd.go`, `identity.go`, `install.go`, `image.go` | `tools/oneios-tool` crates: a new `oneios-tool native prep` (cache patching, registry, launchd job cache) beside the existing image build | Rust only. The image set is ours already (24A446, iPhone18,2); port only the cache patcher and the job-cache writer |
| `gpu/host/` (`gpu-host.cpp`, `display_out.hpp`, `frame_hint.hpp`, `vulkan_shim.c`) | `runtime/native/gpu_host/` only if the fallback is chosen; `frame_hint` as `runtime/native/hint.rs` either way | The hint session matters in both designs |
| `guest/audio` (iOS audio plugin), `guest/camera`, `guest/dns` | OneiOS's IOAudio2 semantics as runtime services; `runtime/bridges/camera`; DNS from the Wi-Fi bridge's DHCP/DNS | Keep iOS's own audio server and camera stack seeing the devices they see today |
| `app/` (Android app: PanelView, links) | Not needed: OneiOS takes over the display (KMS) and input directly | The OneOS switch app stays the launcher |

### 9.3 The speed techniques, in order of measured cost on this phone
1. **No signal per system call** (fast-svc trampolines): about 1.4M hand-offs per 30 s at about 22 us today.
2. **Native memory**: no pmap, no unmap/refault (485k refills per 30 s at 49-77 us today), THP, the shared cache's
   pages shared by every process, prefault + `mlock` of what XNU wired, never swapped.
3. **One scheduler**: iOS threads are Linux threads; wakes are futex wakes (1.8 ms mean today); QoS to uclamp/cgroups.
4. **Mach IPC in shared memory**: copy once, futex wake (0.8 ms RPC today).
5. **Zero-copy display**: direct scanout of backboardd's IOSurface (1 GB/s CPU copy today).
6. **GPU in-process on KGSL**: no virtio-gpu, no drm2kgsl hop, no blob creation in the frame path (5-6.5 ms stalls
   10-24 times a second today); pipeline caches on disk; the hint session for the render threads.
7. **Sockets on wlan0**: Wi-Fi at the radio's speed (about 120 Mb/s today).
8. **Time without traps**: commpage `USER_TIMEBASE`.
9. **Counters that stay on** so each of the above is proven or disproven by the next boot without a probe.
