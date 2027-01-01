# Hosted XNU rendering and memory

[Graphics and display](gpu.md) · [Device coverage](../README.md#devices)

Follow a submit through the virtual GPU and the host renderer. For a failed import, compare the kernel, allocation size and device with the matching KGSL notes. The early measurements describe the renderer used for those tests.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## Original hosted renderer, November 2026

The original plug-in used Turnip and the virtio GPU DRM native context. On the host,
Droid-VM's drm2kgsl served that protocol on `/dev/kgsl-3d0`.

On 11 November, runtime 0.1.3 opened KGSL and created a context. The first buffer import
failed with ENOMEM. See the [first device run](gpu-kernel.md#41-the-first-run-on-the-phone-and-its-cause)
for the Samsung driver issue. At that point, the PC tests covered IOKit matching and
opening the user client. They could not exercise KGSL under QEMU. Later phone runs used
the [Rust host](../runtime/RUST.md).

## 1. The path

```
iOS process: Metal -> NativeAdrenoMetal.bundle (NativeMetal, metal2vulkan, Turnip)          userland/metal, built, not run
   | IOKit: AGXAccelerator -> AGXDeviceUserClient, open type 0x4149, DROIDVM_VIRTGPU_*       gpu/ archive, opens on the PC
hosted XNU: DroidVMVirtioGpu3D.cpp (droidvm_virtgpu_call) -> DroidVMVirtioGpu.cpp            0005, builds
   | virtio-mmio: /arm-io/virtio-gpu, control queue
xnuhost: src/virtio_gpu.rs (the device) -> src/gpu3d.rs -> src/gpu3d_kgsl.rs                 Rust, tested on the PC
   | function calls, same process
drm2kgsl (external/virglrenderer src/drm/drm2kgsl, linked in) -> ioctl on /dev/kgsl-3d0      ran on the phone (2026-11-23)
```

## 2. Host side (`runtime/xnuhost`)

The [frame handoff changes](idroid-frame-handoff.md) retain disjoint DRM damage and publish simultaneous virtio-GPU fence completions with one queue notification. They do not change render resolution.

The host side is Rust since 2026-11-23 (branch `rust-runtime`; until then the same files in C: `src/virtio_gpu.c`,
`src/gpu3d.h`/`.c`, `src/gpu3d_kgsl.c`, `tools/gpuctl.c`, built by `runtime/xnuhost/Makefile`). Every behaviour, log
line and test case was kept ([runtime/RUST.md](../runtime/RUST.md)); the Rust GPU path first ran on the phone on
2026-11-23 (SpringBoard's and the posters' contexts through drm2kgsl, `gpu: context N ...` lines; docs/booter.md 2.6a).

| File | What |
|---|---|
| `src/virtio_gpu.rs` | The device. 2D as before (the first frame still comes through it). With a renderer: features VIRGL, RESOURCE_BLOB, CONTEXT_INIT, CREATE_GUEST_HANDLE; one capset (6, DRM); `CTX_CREATE/DESTROY`, `CTX_ATTACH/DETACH_RESOURCE`, `RESOURCE_CREATE_BLOB`, `RESOURCE_MAP_BLOB` (answered `MAP_INFO_POOL` + the offset in the pool), `RESOURCE_UNMAP_BLOB`, `SUBMIT_3D`, `SET_SCANOUT_BLOB` |
| `src/gpu3d.rs` | What the device asks of a renderer (the `Gpu3d` trait), so the tests can put a recording one there; guest physical segments of the RAM memfd as dma-bufs (`UDMABUF_CREATE_LIST`), one where the blob fits udmabuf's limits, several in a row ("chunks") where it does not |
| `src/gpu3d_kgsl.rs` | The renderer: drm2kgsl, with what virglrenderer.c and crosvm's rutabaga are around it in a DroidVM; the chunk lists of resources made of several udmabufs, the stats, the log lines |
| `src/gpu3d_kgsl/policy.rs` | The GPU's per-process policy as pure functions: each context's class, its KGSL priority, the level by frame deadline (section 2.2b); tests in `policy/tests.rs` |
| `src/gpu3d_kgsl_svm.rs`, `src/gpu3d_kgsl_svm/{uapi.rs,fences.rs}` | Automatic pure-Rust KGSL SVM (`USE_CPU_MAP`) fallback renderer for Linux 4.14/4.19 hosts without `/dev/udmabuf` or `KGSL_MEMFLAGS_VBO` (section 2.4e) |
| `drm2kgsl/` (crate `drm2kgsl-sys`) | `build.rs` builds the renderer's C from `external/virglrenderer` (below) and a small glue; `src/` is the safe Rust front (one lock over the renderer's tables) |
| `drm2kgsl/config.h` | The `config.h` of the virglrenderer sources `build.rs` compiles (`-imacros`) |
| `drm2kgsl/patches/*.patch` | This project's changes to `drm2kgsl_renderer.c` (section 2.1) and, from 0010, `drm_context.c`. Each patch names its one file on its `+++ b/` line; `build.rs` applies them, in name order, to a copy of that file in cargo's `OUT_DIR` and compiles the copy; `external/virglrenderer` stays at its pin |
| `drm2kgsl/oneios_drm2kgsl.h` | The functions the patches add for the renderer's front |
| `drm2kgsl/oneios_gpu_policy.h` | The C policy header the patched renderer still includes for its own two uses (`og_class_name`, `og_kgsl_priority`); `policy.rs` is the policy, and its test `the_renderers_header_agrees` checks the two say the same |
| `drm2kgsl/glue/oneios_glue.c`, `.h` | Only what Rust cannot reach: virglrenderer's C structures with function pointers (read and called by id) and the three variadic or `va_list` functions the sources expect of their surroundings (Android's liblog and mesa's `os_misc.c`), which go to xnuhost's log |
| `drm2kgsl/glue/oneios_sys.c`, `.h` | Host builds only: every `open` and `ioctl` of the renderer through a table the tests set (the stand-in KGSL), instead of the C tests' `-Wl,--wrap` |
| `drm2kgsl/glue/oneios_kgsl_layout.c` | Host builds only: the sizes and offsets of drm2kgsl's `msm_kgsl.h` that the tests' stand-in KGSL mirrors in Rust (`src/gpu3d_kgsl/tests/kgsl.rs`), checked by `layout_matches_msm_kgsl_h` |
| `drm2kgsl/host_c11.h` | Only for the host build of those sources (mesa's C11 threads shim beside a new glibc) |
| `src/gpu3d_amdgpu.rs`, `src/gpu3d_amdgpu/` | The Galaxy A56's renderer: the amdgpu native context (Mesa's protocol) on an amdgpu render node by raw ioctls, its self-test, and the choice between it, KGSL's and 2D (a host with `/dev/kgsl-3d0` keeps this path unchanged): [a56-gpu.md](a56-gpu.md) 2 |
| `tools/gpuctl.rs` | The renderer alone, for the phone (section 4); the bin `gpuctl` |

**drm2kgsl is linked in, statically. There is no helper process.** `runtime/xnuhost/drm2kgsl/build.rs` compiles
sixteen sources of
`external/virglrenderer` (Droid-VM's fork at the pin of `scripts/setup/get-references.sh`): the renderer, the DRM
context and fence code, the context and resource tables and the mesa utilities under them. `virglrenderer.c` itself
is left out: it needs the GL renderer (epoxy, EGL) and libdrm, which a static Android binary has not. The three
symbols it wants from Android's liblog and mesa's `os_misc.c` are in `glue/oneios_glue.c` and go to xnuhost's log.
Without `external/virglrenderer` the crate still builds (`drm2kgsl_sys::AVAILABLE` false, a cargo warning) and xnuhost is the 2D-only one, which says so at start (`gpu: 2D only: this build has no drm2kgsl`); `runtime/build.sh` refuses such a stage unless `XNUHOST_2D_ONLY=1`.

**Memory.**
- The RAM memfd is now created sealable and sealed against shrinking (`src/mem.rs`): udmabuf takes no other memfd.
- Guest pages: every buffer object is the guest's own memory (`MSM_BO_GUEST_ALLOC`, a `HOST3D_GUEST` blob with
  `CREATE_GUEST_HANDLE`). The device checks the segments (guest RAM, whole 4 KiB pages, at least the blob's size),
  the renderer makes udmabufs of them, hands them to the context and KGSL imports each and binds them at the GPU
  address the guest chose. Nothing is copied.
- **udmabuf's limits.** The kernel caps one udmabuf at `size_limit_mb` MiB and `list_limit` runs of adjacent pages:
  64 and 1024 on the S24 Ultra (the kernel's defaults). A guest blob can be 256 MiB of single pages
  (`MaxBlobEntries` in `DroidVMVirtioGpu3D.cpp`, 65532 entries), which the device takes since 2026-11-23 (section
  2.4b: an 80 MiB blob is 20480 entries and 20 udmabufs), and an 18 MiB framebuffer of scattered 16 KiB pages is
  already 1152 runs. So `gpu3d::udmabufs` cuts a blob into chunks, in the blob's order: adjacent segments are joined, and a chunk
  ends where the next page would pass either limit (a run is cut in the middle when the chunk is full). Each chunk is
  one udmabuf and one KGSL object; drm2kgsl binds them one after another at the blob's GPU address with a single
  `BIND_RANGES`. A blob that fits is one udmabuf, as before. The limits used are the kernel's
  (`/sys/module/udmabuf/parameters`), but never more than 64 MiB and 1024, so the PC splits as the phone does; not
  readable means the defaults. xnuhost logs them at start (`guest pages in udmabufs of up to 64 MiB and 1024 runs`).
  Nothing in the kernel is changed for this (section 4.2 has why not).
  **When the kernel refuses one with ENOMEM** (2026-11-22, ported from `YumikoHayamato/OneiOS` 51124a6): a kernel before
  6.10 keeps a udmabuf's page array in one kmalloc, 8 bytes a page, so a 64 MiB udmabuf needs 128 KiB of contiguous
  memory (order 5); under fragmentation that fails although RAM is free (dmesg `page allocation failure: order:5`).
  The S25 Ultra's 6.6 kernel did it to `gpuctl large`. Then the size limit halves (down to 4 MiB, for the rest of the
  process) and the blob is split again: more chunks, which the chunked path above already takes. One line each time:
  `xnuhost: gpu: udmabuf: the kernel refused a 64 MiB udmabuf (ENOMEM: its page array needs contiguous memory);
  udmabufs of at most 32 MiB from now on`. Every phone (the S24 Ultra's 6.1 too); nothing changes until a refusal.
  Host test (`src/virtio_gpu/tests.rs`, `test_xnuhost` in the C): a stand-in kernel that refuses lists over 16 MiB gets 72 MiB as 16 + 16 + 16 + 16 + 8, the limit
  stays 16 MiB, and another error (EINVAL) is returned as it is with the limit kept.
  Since 2026-11-29 (ported from `Clysmic590/OneIOS-s25plus` `ac99845f`/`11064837`; host-tested, not yet booted):
  `gpu3d.rs` keeps a persistent `/dev/udmabuf` `OwnedFd` (`OnceLock<OwnedFd>`) across blobs instead of opening and
  closing `/dev/udmabuf` per blob and sizes `UdmabufList` to `entries.len().min(max_runs)`; `gpu3d_kgsl.rs` moves a
  single-chunk blob's `OwnedFd` directly into `resource_dmabuf` / `set_guest_blob_chunks` instead of cloning and closing
  the original; and `tools/gpuctl.rs` checks `rsp_size <= SHMEM_BYTES - rsp_at` before copying shmem responses.
- A resource made of several udmabufs: virglrenderer's resource holds one fd (the first chunk's); the whole list is
  kept by `gpu3d_kgsl.rs` under the resource id until the resource is gone, and a second context that attaches the
  resource (`CTX_ATTACH_RESOURCE`: an IOSurface shared between processes, the display's surface) imports every chunk
  again. Cost: one fd per chunk in xnuhost plus one per chunk in each context that uses the resource.
- The pool: 8 MiB of the memfd between the kernel's window and the boot framebuffer (`src/session/board.rs` `GPU_POOL_BYTES`),
  named to the guest as `/arm-io/virtio-gpu` `drm-host-pool` (base, size) and to drm2kgsl as its arena. It holds each
  context's 16 KiB response buffer; drm2kgsl keeps its first 2 MiB unused. The kernel's window is 8 MiB smaller
  for it unless `--gpu 2d`.

- **No separate GPU pool (fix-fixed-memory, 2026-11-13: asked for, not built, and why).** The owner asked for a
  preallocated host pool (1.0-1.3 GiB, `gpu-pool=`) serving the guest's blobs as udmabufs over pool ranges. Read end to
  end, there is no per-blob host allocation to pool: every Turnip BO is `HOST3D_GUEST` / `MSM_BO_GUEST_ALLOC`
  (`DroidVMVirtioGpu3D.cpp` `createBlob`: `taskPages`/`guestPages` from XNU's own VM; drm2kgsl's `gem_new` refuses any
  other: "this host allocates no BO backing"), and the udmabufs are over **the guest's RAM memfd**. backboardd's
  936 MiB of "own task" blobs in the c2d281a session were part of the guest's 6,254 MiB in the host's RAM, not beside
  it. A host pool would be memory iOS cannot use unless the guest kernel driver carved its BOs from a host range
  (Droid-VM's `--pre-alloc drm-guest-mb` with a guest-side buddy allocator): a change in `DroidVMVirtioGpu3D.cpp`, the
  widgets agent's IOSurface path, a larger `0024` pool range (64 MiB today, and pool pages fail `copyin`), and nothing
  of it runs on the PC (no KGSL). So the GPU's memory is held fixed by holding the RAM fixed (`ram-giveback=0`, the
  default since fix-ram-locked, 2026-11-15;
  [booter.md](booter.md) 2.2): the blobs' pages are prefaulted and locked with the rest and never given back. What stays
  per blob on the host is KGSL's and udmabuf's own kernel memory (page arrays, sg tables, IOMMU tables: about 1 % of the
  blob bytes [estimate]); the fixed-RAM `memory:` line prints KGSL's per-process files for xnuhost so the next phone boot
  shows whether that grows. The cost per blob (udmabuf, import, bind: `blobs made N, mean X us`) is unchanged.

### 2.1 The drm2kgsl patch (`drm2kgsl/patches/0001-vbo-headroom-and-chunked-guest-blobs.patch`)

Two changes to Droid-VM's `drm2kgsl_renderer.c` at the pin, marked `ONEIOS` in the code:

1. **The VBO leaves room.** drm2kgsl reserves the guest's GPU address range as one virtual buffer object, the
   largest of 1 TiB, 256, 192, 128, 64, 16, 4 GiB the kernel grants. It now takes a size only if a second
   reservation of `DRM2KGSL_VBO_HEADROOM_GB` (default 32; 0 turns the check off) fits beside one of that size, and
   steps down otherwise. Both are tried first as reservations without the zero page mapped
   (`KGSL_MEMFLAGS_VBO_NO_MAP_ZERO`) and released, then the VBO is made. Section 4.1 has why: on this phone the
   256 GiB size is exactly KGSL's whole range.
2. **Chunked guest blobs.** `drm2kgsl_renderer_set_guest_blob_chunks` (several dma-bufs parked for the `get_blob`
   that follows, which imports each and binds them in a row) and `drm2kgsl_renderer_attach_chunks` (a second context
   importing such a resource). A chunked object is mapped for `GEM_UPLOAD` as its chunks in one view, rebound by
   `GEM_SET_IOVA` as a whole, and freed chunk by chunk (unbind, free, close). With one dma-buf everything goes the
   way it went.

### 2.2 `drm2kgsl/patches/0002-power-constraint-at-the-start-of-a-burst.patch`

drm2kgsl runs a compositor queue's submissions at the GPU's highest level (a KGSL power constraint) while it submits at
`DRM2KGSL_PWR_CONSTRAINT_MIN_RATE` a second (60; upstream). iOS's render server draws sparse frames for a touch or a clock tick,
and with that rule alone each ran at the governor's idle clock: 22-31 ms from submission to done. Constraining every submission
(`MIN_RATE=0`, phone, 2026-11-11) gave 8-10 ms, but also held the top clock through a steady 40-50 frames a second that a still
lock screen kept drawing (section 5.1), with the SoC at 68 C. The patch adds: the first `DRM2KGSL_PWR_CONSTRAINT_BURST` (2)
submissions after a pause of 100 ms or more are constrained too. So a touch's first frames and a sparse update run at the top
clock, a sustained animation at 60 a second or more as upstream, and anything slower and steady is the governor's. The rate
rule's hysteresis (it stays on down to half its rate) follows the rate rule's own answer, not a burst's, or a burst would have
kept a 45 fps redraw constrained. `MIN_RATE=0` still constrains every submission; `BURST=0` is upstream's rule alone. Only
queues that ask are constrained (the render server's: `context N: constrained ...` in the log). drm2kgsl's matching vCPU
clamp looked for threads named `crosvm_vcpu*` (xnuhost's are `xnu-cpuN`: `vCPU uclamp.min 1024: 0 of 0 threads`); since 2026-11-15 its
patch 0008 hands the value to xnuhost (`drm2kgsl_vcpu_uclamp`). Since 2026-11-23 xnuhost only stores it and gives it, at
each release, to the frame's threads (a UI, above-UI, realtime or user-initiated thread, or one whose vCPU the guest asked
for its top) and their vCPU threads with them; before, every vCPU thread and every iOS thread but background ones carried
it through each animation (`docs/booter.md` 2.6e).

### 2.2a `drm2kgsl/patches/0005-clock-held-between-frames.patch` (2026-11-12)

**Since 2026-11-15 the rule below is `gpu-level=hold` only; by default xnuhost decides the level per frame (section 2.2b)
and drives this hold itself. 2.2's burst and rate rules and 0006's follow rule apply only before xnuhost sets a level
(gpuctl).**

On the phone with every app drawing (diagnostic session of 2026-11-12, clocks uncapped) the render server's frames took
5-18 ms from submission to done at 231 MHz with the owner swiping, KGSL 15 % busy: the burst rule constrained a
frame's own submission, KGSL dropped the constraint about 80 ms (its idle timer) after it, and the governor, seeing
10-20 % busy, kept the lowest level, so every frame started at the bottom and the clock ramped inside it. A sustained
animation (whose submissions keep the constraint alive) ran the same frames in about 2 ms (2026-11-11). Now:

- every submission of the render server's queue carries the constraint (`DRM2KGSL_PWR_CONSTRAINT_MIN_RATE` default 0;
  the burst rule stays for a non-zero rate);
- while that queue submits and for `DRM2KGSL_PWR_HOLD_MS` (150; 0 turns it off) after its last submission, a thread
  of the renderer submits 4 `CP_NOP`s every 40 ms on a KGSL context of its own (its own `/dev/kgsl-3d0` file, kernel
  timestamps) that carries the same constraint, so KGSL renews it and the next frame starts at the top level; then
  KGSL drops it and the governor decides as before;
- KGSL's thermal limit (`thermal_pwrlevel`) still caps the level the constraint asks for.
- `0006-hold-follows-every-client.patch`: within `DRM2KGSL_PWR_FOLLOW_MS` (1000; 0 turns it off) of the render
  server's last submission, any other context's submission extends the hold too. On the phone (14:12 boot,
  2026-11-12) the hold made the render server's frames 2.9-4.0 ms, but opening Settings its frames took 25 ms with the
  hold started 3 times in 10 s: the app's own GPU work, which the render server waits for, ran at 231 MHz. A client
  that keeps submitting with the screen still does not hold the clock past that second.

Log: once `drm2kgsl: clock hold: the top level from the render server's submissions to 150 ms after them` (or
`clock hold: off (reason)`), and in the 10 s host line `clock held +N times, keep-alives +M` (a hold is a run from
the first frame after a pause to 150 ms after the last; M about 25 per second of holding). What to expect: KGSL
`gpuclk` at the top level while the screen moves and for 150 ms after, the governor's level otherwise; the host
line's `submit->retired` near 2 ms. Heat: the GPU at the top level whenever iOS draws (a still screen draws nothing);
the thermal agent's caps apply. Host tests pass with it (they do not drive a deadline queue, so the hold itself is
not exercised off the phone); not yet run on the phone.

### 2.2b The level by deadline, and each context's priority by its owner (fix-gpu-perf, 2026-11-15)

**Switches (2026-11-23, docs/switches.md):** `gpu-down=bottom` judges the way down at KGSL's lowest clock (the rule
before 3b36ff0); `gpu-blob-entries=16384` gives back the blob limit before 78c4b86; `uclamp-rule=all` sends drm2kgsl's
animation clamp to every vCPU thread again (before 03d85ac).

**What the path did until now (from the code).** The render server's (backboardd's) Turnip queue asks drm2kgsl for a
deadline queue (`DRM2KGSL_SUBMITQUEUE_DEADLINE`); drm2kgsl made its KGSL context with `KGSL_CONTEXT_PWR_CONSTRAINT` and,
with 0005's `MIN_RATE=0`, set KGSL's highest level (`KGSL_CONSTRAINT_PWR_MAX`) on it at **every** submission; 0005's hold
kept a keep-alive context renewing that constraint to 150 ms after each render-server submission, and 0006 let any other
context's submission within a second of one extend the hold (WidgetRenderer, iconservicesagent and the poster extensions
included). The phone's log says it: `context 4: power constraint at the highest level`, `context 5: constrained while it
submits at an animation's rate`, `clock hold: the top level from the render server's submissions to 150 ms after them`.
So the GPU sat at its top clock for every frame the render server drew, needed or not (a still lock screen redrawing at
40-50 a second: the whole time), and background work kept it there. Every queue had the same KGSL priority (drm2kgsl
offers one timeline, so `KGSL_CONTEXT_PRIORITY_UNDEF`, the kernel's default), so a background context's work queued
level with the front app's and the render server's. On a real iPhone the AGX firmware picks the GPU's clock per frame from
Core Animation's work-interval deadlines; nothing of that reached KGSL here.

**Now** (`src/gpu3d_kgsl/policy.rs`, `src/gpu3d_kgsl.rs`, `drm2kgsl/patches/0008-deadline-level-and-class-priority.patch`; the C header `drm2kgsl/oneios_gpu_policy.h`, the policy's first form, is still included by the patched renderer for two functions):

- **The level follows the frame's deadline.** xnuhost decides it for every GPU submission (a SUBMIT_3D with a
  `GEM_SUBMIT`) of the render server, and of any other non-background context within a second of a render-server frame.
  The budget is the work interval's deadline when the guest sends one (the CPU agent's signal, below), otherwise the frame
  cadence: 8.3 ms (120 Hz) for a frame after a pause, the render server's average frame interval during a burst, at most
  16.7 ms. A frame's GPU time is measured on the host from its submission (or the ring's previous retirement, if later) to
  its KGSL timestamp's retirement, and averaged per level (top, governor's, the first frame after a pause). A frame gets
  the top level (`PWR_MAX` on the deadline queue, and the keep-alive hold to 150 ms after it) only if it would take more
  than 80 % of its budget at the governor's clock: after a pause, its time there if known, else its time at the top times
  KGSL's clock ratio (`/sys/class/kgsl/kgsl-3d0/gpu_available_frequencies`, read once: top over lowest, 4.0 if unreadable);
  during a burst at the governor's, as soon as one frame (nearly) misses. At the top it comes back to the governor after 8
  frames in a row that would fit at the governor's clock in a burst (32, then up to 64, after a frame missed at the
  governor's): their time at the top times what the governor's clock cost this work when its frames last ran there
  (`gov_x16`, learned from each burst frame at the governor's, bounded by KGSL's top over lowest), or twice it before
  that is measured. Since 2026-11-29 (issue #100), a one-time governor miss (e.g. a 37 ms boot spike that pins
  `gov_x16` to `ratio_x16` and `gov_us > fit`) no longer locks `Level::Top` and `uclamp.min 1024` for the whole session:
  after 256 consecutive fast frames at TOP (`fast_at_top`), `gov_x16` decays back toward `DOWN_GUESS_X16` (1 step per 8
  fast frames) even when `misses > 0`, and stepping down clears stale `gov_us > fit` so the next burst frame actually
  runs at `Level::Governor` to re-measure the governor's current clock. Until 2026-11-23 this used KGSL's top over lowest, x12.50 on the S24 Ultra (80-1000 MHz): only a
  frame under 0.53 ms at the top could fit at 120 Hz, so the level never came down (the session of 2026-11-23 20:23:
  `frames 548, at the top 548; up +0 down +0`, frames 2.3 ms at the top and 1.8 ms at the governor's), and every
  vCPU and iOS thread carried drm2kgsl's `uclamp.min 1024` for most of the session (section 2.2: it follows the
  constraint).
  In deadline mode, a cold render-server frame that exceeds the Governor fit margin is also
  remembered separately from the cold moving average. The next cold start can request Mid (or
  Top if there is no Mid) without an earlier idle history hiding that miss. After eight cold
  renders fitting at a boosted level, the miss is forgotten and normal cold prediction can
  retry Governor. This does not change `gpu-level=hold` or `gpu-level=governor`.
  The 10 s line says the ratio in use: `the governor's N us (xR of the top's, measured|guessed)`. Easy frames
  (clock ticks, a still screen's redraws, typing, light animations) leave the clock to KGSL's governor; heavy ones (a
  120 Hz scroll of 3 ms frames) keep the top for as long as they come. Nothing new is written anywhere: KGSL's own
  `KGSL_PROP_PWR_CONSTRAINT` as before, on our own KGSL contexts, inside KGSL's thermal limit.
- **Background contexts at the lowest level at a still screen, and only when nobody waits for it** (`og_lowest_for`,
  fix-gpu-widgets). Their queues are made with `KGSL_CONTEXT_PWR_CONSTRAINT` and carry `KGSL_CONSTRAINT_PWR_MIN` from
  their next submission once no counted frame came for 500 ms, `NONE` again otherwise (an ioctl only at a change). KGSL's
  lowest level is the whole GPU's, so it is not asked while any non-background context has a fence not yet retired (that
  work would run at the lowest clock too: a widget renderer drawing at a still screen counts no frame), while another
  process reads the context's surfaces, or once the context's own oldest fence has waited 50 ms (`bg_bound_us`; aging:
  that work runs at the governor's clock and is done well inside Metal's 100 ms wait slice). A submission of any
  non-background context within 200 ms of a background lowest level gets the top level once (the render server's first
  frame did already): KGSL keeps a constraint until it expires and lets only a faster one end it sooner. KGSL takes a
  constraint only if it is faster than the one in force, so this never slows the render server's top level. Background
  contexts never start or extend the hold. `gpu-priority=0` turns the lowest level off.
- **Each context's KGSL priority is its owner's class**, given when its queue is made (DRAWCTXT_CREATE's priority bits;
  KGSL cannot change it later): the render server and the front app 4 (the second ringbuffer, which preempts the third),
  everything else 8, background included. From #42 to fix-gpu-widgets background was 12 (the fourth ringbuffer): KGSL runs
  a lower ringbuffer only while every higher one is empty, so those fences had no bound, and a queue keeps the class its
  context had when the queue was made (by name, or by the role at the context's creation) for good. Within one
  ringbuffer KGSL takes its contexts in turn: that is a background context's minimum share now. None takes the first
  ringbuffer (0-3, Android's compositor's). A priority this KGSL refuses: the queue is made without one, and said once.
- **The class** (`og_class_of`), in order: the name `xnu:backboardd` (the render server); the name `SpringBoard` (front);
  **whether the render server reads the context's surfaces**: xnuhost notes the first guest page of every blob a context
  makes over guest pages (`og_pages`, a cache of 8192 entries); when the render server's context makes a blob over the
  same first page as another process's (an IOSurface it imports, as the guest's `oneios-gpu-pixels` "pages of another
  process's surfaces" matches them), that context is `shown` and never background again, whatever its name or role says
  (`gpu: context N xnu:NAME: the render server reads its surfaces: default now, not background`); then **process names**
  that never draw what the user sees: `photoanalysisd`, `mediaanalysisd`, `assetsd`, `searchd`, `analyticsd`, `suggestd`
  (background; each one's reason is in `src/gpu3d_kgsl/policy.rs`), replaceable with `ONEIOS_GPU_BACKGROUND=` /
  `ONEIOS_GPU_FRONT=` in xnuhost's environment; then **the guest's hint**: the submitting task's effective role
  (`TASK_POLICY_ROLE`, which RunningBoard sets: foreground, control, graphics server, user-init -> front; background,
  throttle, non-UI, DarwinBG -> background), the thread's DarwinBG and its QoS (maintenance, background, utility ->
  background). The hint comes with every fenced submission, so an app sent to the background stops counting for the level
  at once. An older guest sends none: the name decides. Until fix-gpu-widgets the name list also held `WidgetRenderer*`,
  `*Widget*`, `*Poster*`, `iconservices*` and `*Thumbnail*`: home-screen, lock-screen, Today and StandBy widgets, the lock
  screen's poster and the icons, all of which the user sees, ran at priority 12 and at the lowest level.
- **The hint's channel** (guest: `gpu/OneiOSAdreno.cpp` `oneios_gpu_hint`, called from the staged
  `DroidVMVirtioGpu3D.cpp` on the client's own thread, `tools/oneios-tool/crates/oneios-kernel/src/staged/gpu.rs`): CTX_CREATE's
  `context_init` bits 8-23 (beside the capset id) and the SUBMIT_3D header's three padding bytes: [0] `0x80` | `0x40`
  DarwinBG | role, [1] QoS, [2] time to the frame's deadline in 250 us units. The host reads them in `virtio_gpu.rs` and
  hands them to the renderer (`Gpu3d::hint`). **The CPU agent's signal** (fix-host-overhead's hosted CLPC: thread groups,
  work intervals, RunningBoard roles) is read through two weak functions in `OneiOSAdreno.cpp`, whose defaults say "not
  known": `int oneios_clpc_thread_role(thread_t)` (the thread group's role as a `task_role_t`, or -1) and `uint64_t
  oneios_clpc_frame_deadline(thread_t)` (the work interval's deadline in mach absolute time, or 0). A strong definition in
  that work replaces them; nothing else changes (docs/agents.md).
- **Switches** (xnuhost.conf or `--set`): `gpu-level=deadline` (default), `=hold` (0005/0006's rule: every render-server
  frame at the top, to 150 ms after it), `=governor` (never asked); `gpu-priority=0` (the queues' priority as the guest asks,
  upstream's rule, and no queue made able to carry the lowest level, so neither applies). drm2kgsl's own `DRM2KGSL_PWR_HOLD_MS` (150) still sets the hold's length. Before xnuhost sets a level
  (gpuctl) drm2kgsl keeps 0002-0006's rules.

Log lines (xnuhost's log):

```
gpu: level: by deadline (the top only for a frame that would miss 8.3 ms at 120 Hz, or its work interval's deadline, at the governor's clock); KGSL's clocks 231-903 MHz (top/lowest x3.87); priority by the owner's class on (render server and front 4, default and background 8; background at the lowest level at a still screen); background by name (never on screen): photoanalysisd,mediaanalysisd,assetsd,searchd,analyticsd,suggestd
drm2kgsl: clock hold: the top level only for frames that need it (xnuhost's deadline policy), to 150 ms after them
drm2kgsl: context 5: a deadline queue: at the top level only for frames that would miss their deadline (xnuhost's policy)
drm2kgsl: queue 7 of xnu:photoanalysisd: background, KGSL priority 8
gpu: context 12 xnu:photoanalysisd: background (by name; role 0, QoS 4), KGSL priority 8
gpu: context 24 xnu:WidgetRenderer_Default: background (by the guest's role; role 6, QoS 5), KGSL priority 8
gpu: context 24 xnu:WidgetRenderer_Default: the render server reads its surfaces: default now, not background
gpu: 10 s level: frames 610, at the top 40; up +2 down +2; missed at the governor's +0, over budget +1; GPU time at the top 900 us, the governor's 2100 us, after a pause 2600 us; frame interval 8400 us; background submissions at the lowest +35 (kept off it: others' work queued, surfaces read, or waited 50 ms +12; ended by others' work +3)
gpu: 10 s fences over 100 ms (each one of the guest's fence timeouts): xnu:photoanalysisd 2 (max 130 ms; background), xnu:Foo 0 (max 0 ms, one waiting now 240 ms; default)
drm2kgsl: context 9: power constraint at the lowest level
```

The `drm2kgsl:` facts above are `xnuhost I` lines. drm2kgsl prints them at virglrenderer's WARNING level (so that
the library's threshold passes them); until 2026-11-22 xnuhost mapped WARNING to `xnuhost E`, and all 28 `E` lines of
a session were such facts. Only `drm_err` (ERROR) is an `xnuhost E` line now (`gpu3d_kgsl.rs`, docs/booter.md 2.9b).

(examples, not from a run.) `gpu: context` comes once per context (two per process) and when its class changes: a
process whose contexts keep coming back is making Metal devices again and again. The 10 s line says how much of the
render server's work needed the top; `over budget` is frames that took longer than their budget at any level (jank).
A frame interval far above the GPU time is not the GPU's: on 2026-11-22 (s9) the render server drew at 43-82 ms intervals
with 1.4-5.6 ms of GPU time at the top, because its render thread waits every frame for metal2vulkan's submission thread
(`CA::OGL::MetalContext::flush` -> `dispatch_group_wait` in the plug-in), a default-class thread that the Edge scheduler
kept on the two saturated E vCPUs; hosted `0085` lets it run on the P cores (kernel/patches/oneios-hosted/README.md,
"0085"; xnuhost's `perf: cpuN:` lines show the clusters' load).
**`gpu: 10 s fences over 100 ms`** (fix-gpu-widgets, a lasting line, only when there are any) names the processes whose
fences took 100 ms or more from submission to retirement on the host in those 10 s (count, longest, class), and any
whose oldest fence has been waiting that long now. Metal's runtime waits for a fence in slices of 100 ms and waits again
after each (`metal2vulkan` `command_buffer/completion.rs` `WAIT_SLICE`; a wait never fails on time, it only counts); the
tunnel counts each slice that runs out as one of `oneios-gpu-report`'s `fence timeouts`. So that guest figure is "fences
over 100 ms", and this line says whose.

**The widgets' GPU starvation (fix-gpu-widgets, 2026-11-15).** On the phone (main 8644ae9 with the v0.1.9 runtime,
`ram=10G pen=auto`): `gpu: context 24 xnu:WidgetRenderer_Default: background (by name (STOPGAP list); role 1, QoS 6),
KGSL priority 12` and `drm2kgsl: queue 9 of xnu:WidgetRenderer_Default: background, KGSL priority 12`; `gpu: 10 s host:
backboardd fences 84, submit->retired mean 6654 us max 49783 us; ... other fences 85, mean 181112 us`; the guest's
`oneios-gpu-report: ... fence timeouts +5`; no KGSL fault, reset or crash. The guest's role was foreground (1) at QoS
user-interactive (6), so the name list alone made it background. From the code: priority 12 is the fourth ringbuffer,
run only while the other three are empty; and the screen was still, so every submission of WidgetRenderer_Default (and of
the other listed processes) put the whole GPU at KGSL's lowest level for KGSL's expiry after it, while its own six
surfaces' work queued behind itself. Proven from the counts: the fences of every process but the render server took
181 ms on average and five of Metal's 100 ms wait slices ran out. Not proven: how much of the 181 ms each rule caused
(the host's line gave no per-process figure then; the new `fences over 100 ms` line does). The white widgets themselves
have another cause (chronod cannot save widget snapshots without an HEVC encoder: `fix-widget-snapshots`); this fix is
the starvation and the fence timeouts. The fix: the name list keeps only daemons that never draw what the user sees, a
context whose surfaces the render server reads is never background, no class is put under the default's ringbuffer, and
the lowest level is not asked while anyone else's work is queued, while someone reads the context's surfaces, or after its
own fence has waited 50 ms (above). The phone lines that will prove it: `gpu: context N xnu:WidgetRenderer_Default:
default` or `... the render server reads its surfaces: default now, not background`, `drm2kgsl: queue N of
xnu:WidgetRenderer_Default: default, KGSL priority 8`; `gpu: 10 s host: ... other fences N, mean` in single-digit ms
(below 10000 us); the guest's `oneios-gpu-report: ... fence timeouts +0`; no `gpu: 10 s fences over 100 ms` line naming
WidgetRenderer_Default.

**Tested on the PC** (no KGSL; the C tests of 2026-11, ported to Rust on 2026-11-23, section 3): `tests/test_gpu_policy.c` (now `src/gpu3d_kgsl/policy/tests.rs`; 166 checks: classes from
names, hints and `shown`, priorities, the surface table, the level for each kind of stream, deadlines, background, the
lowest level's rules, the follow window, the three modes, and the starvation model below) runs here. Its last part runs the same frame streams under `gpu-level=hold` and `=deadline` (frames at the governor's
lowest clock taken as 4 times their top-level time, the hold 150 ms), the share of time the clock is held at the top:

| Stream (10 s) | hold (before) | deadline (now) | frames over budget, both |
|---|---|---|---|
| still lock screen redrawing, 45 frames/s of 0.4 ms | 100 % | 3.1 % | 0 |
| clock tick, 1 frame/s of 0.3 ms | 15 % | 1.5 % | 0 |
| typing, a key every 150 ms: 3 frames of 1 ms at 120 Hz | 100 % | 1.7 % | 0 |
| scrolling, 120 frames/s of 3 ms | 100 % | 100 % | 0 |
| a light animation, 60 frames/s of 0.8 ms | 100 % | 2.7 % | 0 |

These are the model's numbers, not the phone's. **The starvation model** (fix-gpu-widgets, `starvation()` in the same
test): a GPU in 50 us ticks with KGSL's rules as the model takes them (ringbuffers by strict priority, a higher one
preempting; in a ringbuffer a job runs to its end and the contexts take turns, up to 5 jobs each; the top clock while a
`PWR_MAX` holds, 4 times slower while a `PWR_MIN` holds (80 ms after the submission that set it), 2 times slower at the
governor's: assumptions, not measurements). A still home screen, 10 s: once a second WidgetRenderer_Default (a non-UI
process at utility QoS to the guest, the worst its hint can say) redraws 6 surfaces, one fence each, and 2 ms after the
last the render server composites 3 frames of it; photoanalysisd computes all the time (8 ms jobs). Under #42's rules
(widget background by name, priority 12, the lowest level whenever the screen is still) and now:

| Case | WidgetRenderer fences: mean / max, #42 -> now | over 50 ms | over 100 ms | photoanalysisd max | time at the lowest |
|---|---|---|---|---|---|
| small widgets (1 ms a surface) | 34.6 / 83.5 ms -> 8.7 / 19.4 ms | 10 -> 0 | 0 -> 0 | 51.0 -> 32.0 ms | 45.9 % -> 44.2 % |
| heavy widgets (5 ms a surface) | 88.1 / 154.2 ms -> 19.5 / 38.9 ms | 50 -> 0 | 22 -> 0 | 105.5 -> 32.0 ms | 43.2 % -> 42.1 % |
| heavy, SpringBoard draws a frame too | 26.5 / 44.9 ms -> 22.2 / 41.9 ms | 0 -> 0 | 0 -> 0 | 36.1 -> 34.0 ms | 41.9 % -> 41.8 % |

(In the third case SpringBoard's frame, a counted one, ended the lowest level under #42's rules too.) The heavy case
under #42's rules is the phone's pattern (a mean near 90 ms, fences over Metal's 100 ms slice); the time the GPU spends
at its lowest level hardly changes, so the power it saves stays. `test_xnuhost` (now `three_d`): CTX_CREATE's hint bits and SUBMIT_3D's
padding reach the renderer. `test_drm2kgsl`'s policy scenarios (now `classes` and `shown_surfaces` in `src/gpu3d_kgsl/tests.rs`) run on this PC with a stand-in for `/dev/udmabuf` (a
memfd per UDMABUF_CREATE_LIST: `/dev/udmabuf` is root:kvm here) and on the Mac's container with the real one: queue
priorities by class (the render server 4 with its constraint flag, iconservicesagent 8 without it, an app 4 in front,
8 with the flag sent to the background, photoanalysisd 8 with the flag; 13 checks), and a context whose surfaces the
render server reads (WidgetRenderer_Default non-UI: background, a queue with the flag; after the render server's blob
over its surface's first page: `default now, not background`, its next queues without the flag, also after a new hint;
two contexts of one process over the same pages change nothing; 17 checks). The memory scenarios still need the real
`/dev/udmabuf`. fix-gpu-widgets on this PC: `test_gpu_policy` 166 checks, `test_drm2kgsl` 13 + 17, `test_xnuhost` 14032 (on main 03591b6),
`test_imageset` 37, `test_display_mode`, `check-arm64` (the Android xnuhost booting the test kernel under qemu-aarch64)
all pass; `test_gpu_leaks` is skipped (no `/dev/udmabuf`). No PC boot for it: qemu has no KGSL, so no GPU context, class,
fence or level of this code runs there. **Not run on the phone.** The guest side (from fix-gpu-perf; fix-gpu-widgets
changes no guest code, so `kernel.kc` stays as it is): `HOSTED_OUT=fixgpu` built
(`xnu.macho` 55ea1a18..., `_oneios_gpu_hint` and the two weak CLPC functions in it), prelinked (audit 0 failures, 2711
paired; `stubs-check` 666 good; `kernel.kc` 49f718cb...), and booted on the PC (qemu-aarch64, `--ram 4G`,
`oneios-gpu-metal=1 oneios-adreno-selftest=1`, `--set gpu-level=deadline --set gpu-priority=1`): the accelerator at stage 5,
both self-test lines as before, launchd at +282 s, SpringBoard and backboardd at +364 s, 10 minutes with no panic, stopped
by hand. qemu has no 3D, so no context, hint or level ran there. **Not run on the phone.** The phone test is in
`docs/newtodo.md` (update of 2026-11-15).

### 2.3 `drm2kgsl/patches/0004-gpu-address-room-by-process.patch`

Every GPU context gets its own part of the VBO's GPU addresses (a KGSL page table is per process, and every guest
process shares xnuhost's). Upstream cut the VBO into 32 equal slices: 6 GiB each here, so 32 contexts. Every iOS
process that draws with Metal holds two (phone, 2026-11-12: backboardd, WidgetRenderer_Default and
iconservicesagent, `contexts +2` each), so that was 16 processes, too few once every process may have a device. The
patch cuts slices of two sizes from the VBO in 1 GiB units as contexts come, first fit: a context whose name (the
guest's `xnu:<process>`) is in `DRM2KGSL_VA_RENDER_NAMES` (default `xnu:backboardd`) gets `DRM2KGSL_VA_RENDER_GB`
(12; the render server maps every client's surfaces into its own addresses, and an iPadOS one used 1.8 GB of a 2 GB
slice at an idle home screen), any other `DRM2KGSL_VA_CLIENT_GB` (2, upstream's minimum: Turnip takes the size as
the context's whole budget). On this phone's 192 GiB: the render server's two and 84 others, 42 processes. A
context with no room is not made: one log line (`context xnu:NAME: no room for 2 GiB of GPU addresses (N contexts
hold M of 192 GiB): not made`), the device answers `CTX_CREATE` with `ERR_OUT_OF_MEMORY`, the guest's context init
fails, the plug-in reports no device and the process draws without the GPU (the path an unlisted process takes).
Each context's own line: `context xnu:NAME: GPU addresses [base, +N GB); N contexts hold M of 192 GiB`
(drm2kgsl's debug log). Host tests: `test_drm2kgsl` and `test_gpu_leaks` (now `src/gpu3d_kgsl/tests.rs`) pass with it; not yet run on the phone.

### 2.4 `drm2kgsl/patches/0007-import-coherence-read-back.patch` (widgets, 2026-11-13)

Nothing in the guest cleans or invalidates a cache for GPU memory: the guest's pages are imported into KGSL
`KGSL_MEMFLAGS_IOCOHERENT` (upstream drm2kgsl's `kgsl_guest_memflags`, with `DRM2KGSL_NONCOHERENT` unset), so the GPU snoops the
CPUs' caches, and an IOSurface one process's GPU writes is the same memory another process's GPU or CPU reads (the
plug-in's own `sys_dcache_flush` of a surface is off on iOS 27: `NativeBridgeMetalFrontend.mm` `kSurfaceFlush`). KGSL
drops that flag without saying so where its MMU has no IO coherence (`kgsl_memdesc_init`); then a CPU write can stay in
a cache the GPU never reads, and a GPU write can be overwritten later by an older line a CPU writes back (a surface the
guest's kernel zeroed with the CPU and an app then drew with the GPU would go blank again). Whether this KGSL keeps it
has never been looked at. The patch reads each import's flags back (`GPUOBJ_INFO`: the first 256 imports, then every
64th) and counts the outcomes: kept IO coherence, dropped by KGSL, imported without it as asked (drm2kgsl's attach of
another context's dma-buf asks flags 0), not readable. Log: one drm2kgsl line for the first import of each outcome
(`guest import: KGSL kept IO coherence: asked flags 0x8c000000, now 0x... (cache mode 3)`, or `... DROPPED IO coherence
...`), and in the 10 s host report, the first time and again whenever a non-coherent count moves:

```
gpu: KGSL imports N, read back C: IO-coherent K, coherence dropped by KGSL D, not coherent as asked P, not readable U
```

`D` above 0 on the phone means guest memory is not coherent with the GPU: the fix would then be cache maintenance where
the guest hands memory to the GPU (or `DRM2KGSL_NONCOHERENT` turned the other way), not more counters. Host test:
`test_drm2kgsl`'s third scenario (now `coherence`; the stand-in KGSL keeps or, as an MMU without IO coherence would, drops the flag; an
attach asks none): built on the Linux PC (2026-11-13), not run there (no access to `/dev/udmabuf`, section 3); the Mac's
container runs it. Not yet run on the phone.

### 2.4a `drm2kgsl/patches/0009-id-0-is-no-key.patch` (2026-11-23)

A guest request that names id 0 ended xnuhost. Mesa's hash tables reserve the NULL key, and drm_context's resource and
blob tables and drm2kgsl's queue table use the guest's id as the key, so a search for 0 is `hash_table.c:311:
hash_table_search: Assertion "!key_pointer_is_reserved(ht, key)" failed` (abort). The phone did it at 13:51 on
2026-11-23 (`out/session-logs/2026-11-23/boot-jobs/xnuhost-final.log`, the wallpaper gallery open): two
`RESOURCE_CREATE_BLOB` refused (`command 10c response 1205`), two `RESOURCE_UNREF` of the ids the host never made
(`command 102 response 1203`), then the abort. The host test below reproduces that line, and its backtrace is
`kgsl_ccmd_gem_set_iova` -> `kgsl_object_from_res_id` -> `drm_context_get_object_from_res_id(0)`: a guest BO whose
blob was refused has no resource id, and the guest still clears its GPU address with `GEM_SET_IOVA` of res_id 0. The
device's own commands were never the path: `virtio_gpu.rs` refuses resource and context 0 itself, and
virglrenderer's resource and context tables (`util_hash_table_get`) answer key 0 with "not found".

The patch makes 0 "no such id" before each of drm2kgsl's searches: `kgsl_object_from_res_id` (GEM_SET_IOVA,
GEM_UPLOAD, the BOs of GEM_SUBMIT, attach, export), `kgsl_object_from_blob_id` (also a blob id above 32 bits, which
`drm_context_retrieve_object_from_blob_id` asserts), `get_blob`'s res_id check, GEM_SUBMIT's queue lookup and
`SUBMITQUEUE_CLOSE`. Each answers with its usual error (`Could not lookup obj: res_id=0 (ignored, not escalated)`, `No
obj: res_id=0`, `unknown submitqueue: 0`, `-EINVAL`). Host test: `zero_ids` in `src/gpu3d_kgsl/tests.rs` (section 3)
aborted with the phone's assertion before the patch and passes with it. Not yet run on the phone.

Why the two blobs were refused (`INVALID_PARAMETER`): the guest logs only the response, and `virtio_gpu.rs` said
nothing. Since this change each refused `RESOURCE_CREATE_BLOB` is one line with the check that failed (the first 32,
then every 1024th; the answer is unchanged). The 18:24 session's lines then named the entry count (section 2.4b):

```
virtio-gpu: blob R of context C refused (K so far): mem M flags F, S bytes, E entries: entry I at A, L bytes, is not guest RAM
```

The other checks it names: no such blob memory; the size or entry count (at most 65532, the guest driver's
`MaxBlobEntries`, section 2.4b; guest memory needs entries); the request holds fewer entry bytes than it says; an entry
that is not whole 4 KiB pages; entries that hold less than the blob. Host test: `virtio_gpu::tests::three_d` (its
not-guest-RAM case checks the line). Every `gpu: 10 s: host blobs` line ends with `refused R`, the refused blobs since
the start (2026-11-23).

### 2.4b `drm2kgsl/patches/0010-object-without-res-id.patch` and the guest's blob sizes (2026-11-23)

0009 was not the whole fix. The phone ended again with the same `hash_table.c:311` line at 84283.8 s in the 18:24
session (runtime 0.1.18 with 0009, `out/session-logs/2026-11-23-mac-s1824/xnuhost-final.log`). Before it the device
refused 20 blobs of one wallpaper, Unity2025Poster (contexts 83 and 87), all with the entry-count check:
`virtio-gpu: blob 9814 of context 83 refused (1 so far): mem 3 flags 0x9, 83886080 bytes, 20480 entries: size or
entry count (at most 16384; guest memory needs entries)` (one was 75022336 bytes, 18316 entries).

**Two causes.**
- **The limit.** `virtio_gpu.rs` `MAX_BLOB_ENTRIES` was 16384, `DroidVMVirtioGpu.h` `MaxEntries`: the display's limit
  for a 2D surface. The guest's 3D blobs have their own, `DroidVMVirtioGpu3D.cpp` `MaxBlobEntries =
  (HugeRequest - sizeof(CreateBlob)) / sizeof(Entry)` = (1 MiB - 56) / 16 = **65532** (one entry a page, up to 256 MiB
  of ordinary wired pages, `droidvm_virtgpu_contiguous = 0`). The device now takes that (the request is the 1 MiB
  `command` already accepts). `udmabufs` makes an 80 MiB blob of 20480 single pages into 20 udmabufs of 1024 pages;
  drm2kgsl binds them in one `BIND_RANGES` (section 2.1). `MAX_BACKING` (2D) and the display's `DIRECT_SEGS` stay
  16384: they are the display's `MaxEntries` (a blob with more segments is copied, not posted).
- **The abort.** The guest's `GEM_NEW` makes the BO with its blob id first (drm2kgsl puts it in the context's blob
  table). The device refused the `CREATE_BLOB`, so the renderer never gave the BO a res_id: it stayed in the blob
  table with res_id 0. At the context's end `drm_context_deinit` frees what is in the blob table (`free_blob` ->
  `drm_context_free_object` -> `drm_context_remove_object`), and `remove_object` searched the resource table for
  res_id 0: mesa's reserved key. The host test's backtrace is exactly that, from `ctx_destroy`
  (`virgl_context_remove` -> `kgsl_renderer_destroy` -> `drm_context_deinit`). 0009 patched only
  `drm2kgsl_renderer.c`; this is in `drm_context.c`, which `build.rs` now patches too.

**The patch** (`drm_context.c`): `drm_context_remove_object` returns for an object with res_id 0 (in no resource
table); `drm_context_get_object_from_res_id(0)` is NULL; `drm_context_res_id_unused(0)` is false (0 is never free to
take); `drm_context_retrieve_object_from_blob_id` answers blob id 0, or one over 32 bits, with NULL (its assert is
gone). So no res_id or blob id of the guest's reaches a search with the reserved key in `drm_context.c`; 0009 covers
the queue table in `drm2kgsl_renderer.c`. The refused BO is freed at its context's end as before (KGSL keeps nothing:
the test checks only the VBO is left).

**Host tests** (section 3): `gpu3d_kgsl::tests::refused_blob_then_context_end` is the guest's sequence (`GEM_NEW`
with a blob id, no `CREATE_BLOB`, the unref of the refused resource, `GEM_SET_IOVA` and a submit naming res_id 0, the
context's end, then a new context's first buffers and submits, and a second refused BO beside another context). It
aborted with the phone's `hash_table.c:311` line before the patch and passes with it. `virtio_gpu::tests::
blob_entries_of_the_guest_driver`: blobs of 20480, 18316 and 65532 entries are made, 65533 is refused with its line;
`three_d`'s `udmabufs_here` splits the 20480 single pages into 20 udmabufs of 1024 pages.

**On the phone** (not booted yet): no `hash_table.c` line, no `virtio-gpu: blob ... refused` line for the 80 MiB
blobs, and `gpu: 10 s: host blobs N (M MiB), made +A unref'd +B, refused 0`. The guest's `command 10c response 1205`
lines for them go; a `command 102 response 1203` is then only an unref of an id the host never made.

To change it: edit a copy of the pinned file, `diff -u` against the original into `drm2kgsl/patches/` (one file a patch, named on its `+++ b/` line), then `cargo build -p xnuhost` (`drm2kgsl/build.rs` applies the series again).
A new pin of virglrenderer that the patch no longer applies to stops the build (`patch -F0`).

**Threads and fences.** With a renderer the control queue is served by one thread of the device, never by a vCPU's
trap handler. A command fenced on a context's ring (`FLAG_FENCE | FLAG_RING_IDX`) is answered at once but its chain
goes back to the guest only when the ring passes the fence (drm2kgsl's timeline threads call back); a fence on the
device's own ring is returned at once. A context that is destroyed returns its held commands. A device reset
destroys the contexts and blobs on the device's thread and drops what was held.

**Two lanes** (2026-11-12). The queue's thread serves the render server's contexts (named `xnu:backboardd` at
`CTX_CREATE`), context creation and every command of no context (the display's flush, the 2D commands) at once; every
other context's commands go, in their order, to a second thread, the slow lane. A mutex makes the two take turns at the
device's tables and the renderer, so the render server's frame waits for at most one of an app's blobs (1-30 ms each on
the phone, 64-102 per 10 s while Settings opened), not for all of them. Since 2026-11-21 that bound holds: the slow
lane starts no blob while the queue's thread has commands to serve (`fast_waiting`). Before, the mutex was not fair:
the slow lane's thread, unlocking and locking it again on its own CPU between blobs, mostly won it back, and between
the lane choice of an app's next blob and the render server's submit it took the next blob's turn, so a frame could
wait for several blobs. A fast-lane command that names a resource the
slow lane has not made yet (an app's surface the render server attaches, the unref of an app's blob) waits for the slow
lane's commands that came before it and runs again. The count of those commands is read only then, under the lock that wait takes (2026-11-28, from YMGPwcca/OneiOS
`8be9ec18`: only the queue's thread queues slow-lane commands, so it is the count at the command's place), not before
every fast command: a lock and unlock fewer per command. The slow worker has a separate wakeup for new work and for
its turn. The fast worker is signaled only when the particular resource was created or its FIFO cutoff was reached,
instead of waking and reacquiring the lane lock after every slow completion. This applies the targeted-wakeup idea
from [iDroid #110](https://github.com/tiann/iDroid/pull/110) to OneiOS's own dependency wait. Shutdown wakes both lanes.
The fence retirement order does not change. A device reset drops the slow lane's chains of the old queue. Test:
`test_virtio_gpu3d` (now `three_d`; all its contexts are the slow lane's now, and one case holds two of an app's blobs: the render
server's submission is answered before both, or right after the first when the slow lane had started it, never after
the second; 8 runs green with every core of the PC busy, where the old one-blob check failed 2 of 3: it asked for the
submission before the one blob, which the slow lane may rightly have started first; the test's `driver_send_at` puts
the third outstanding chain at descriptor 2, clear of the other two). The test cannot force the scheduling that showed the unfair mutex; that part of the fix is from the
code. Not yet run on the phone.

**Display.** `SET_SCANOUT_BLOB` makes a guest blob the scanout; `RESOURCE_FLUSH` copies its rows from the guest's
pages to the display (a CPU copy per frame: crosvm's zero-copy import to the compositor is not done here).
Since 2026-11-12 the copy goes straight from the guest's pages into the display's buffer, walking the blob's segments
once per flush; before, each of the 3120 rows went through a row buffer and searched the segment list from its start
(about 1100 segments of 16 KiB pages for a 1440x3120 frame). On an M4, for that frame: 4.2-10.6 ms before, 2.0-3.3 ms
after (a stand-alone copy of both loops; not measured on the phone). Since 2026-11-28 a scanout whose layout is the display's
(B,G,R,X/A onto B,G,R,X, half floats onto half floats) is copied byte for byte per segment, without the per-segment
conversion call and the split-pixel carry (YMGPwcca/OneiOS `8be9ec18`; host-tested, not measured on the phone); since
2026-11-29 full-width rects (`x == 0`, `w == d.width`) with matching layout and stride (`scan.stride == d.stride`) copy
all rows in one contiguous pass per guest segment while leaving out the last row's trailing stride padding (ported from
`Clysmic590/OneIOS-s25plus` `e5b1ccdc`; host-tested in `virtio_gpu::tests::full_width_contiguous_rows_into`, not yet
booted on a phone). xnuhost logs the copy every 10 s while frames
come: `display: 10 s: flushes N, copy mean X us max Y us (Z MiB)`, together with `display-damage: mono_ms=M window_ms=W
blob_full=F blob_partial=P blob_invalid_or_empty=I` reusing the copy's monotonic start/end timestamps (ported 2026-11-29
from `YMGPwcca/OneiOS` `45e51953`; host-tested in `virtio_gpu::tests::flush_note_reuses_timestamps_and_logs_display_damage`,
not yet booted). DRM damage tracking hashes 64x64 scanout tiles (`virtio_gpu::blob_tile_hashes`, row padding excluded)
and splits eligible frames into tile-row bands across the four copy-pool threads. With a valid baseline, identical
hashed frames skip both copy and flip; changed frames copy their damaged tiles (`display/damage.rs`), and each buffer
takes the union of damage since its last write. If a valid diff marks at least half the frame dirty at a gap under
40 ms, up to 24 subsequent frames bypass hashing and take the whole-frame copy path, even if identical. A gap of
40 ms or more resumes hashing immediately. Bypassed frames invalidate the baseline; the first successful hashed frame
afterward copies whole to rebuild it. A sync (console/2D/Camera) frame, or
the fallback to `DIRTYFB`, invalidates the tile baseline so the repair is a whole frame; `DIRTYFB` copies the disjoint
tiles, only synchronous writers keep one rectangle. The same line ends with `damage: N% copied, M frames skipped`.
The fast lane's thread does the copy, so the render server's
next commands wait behind it. The guest's `oneios-display-report` `done=` of a swap (128-211 ms on the phone,
2026-11-12) runs from the swap's validation to its transfer: the frame's GPU work, then this flush, each behind
whatever the device thread is doing (blob creations: 0.8 ms each, up to 45 ms in a storm).

**Display.** `SET_SCANOUT_BLOB` makes a guest blob the scanout. At `RESOURCE_FLUSH` its rows go from the guest's pages
to the display in one CPU copy: made by the helper from guest RAM (direct frames, `docs/booter.md` 2.8), with the flush
answered when the frame is in the layer; without a direct helper xnuhost copies them into the memfd, walking the
blob's segments once per flush (before, each of the 3120 rows went through a row buffer and searched the segment list
from its start: about 1100 segments of 16 KiB pages for a 1440x3120 frame). On an M4, for that frame: 4.2-10.6 ms
before, 2.0-3.3 ms after (a stand-alone copy of both loops; not measured on the phone). Not zero copies: see 2.8 for
why. xnuhost logs the copy every 10 s while frames come (`display: 10 s: flushes N, copy mean X us max Y us (Z MiB)`;
the direct path's own 10 s line is in 2.8).
The guest side is `kernel/patches/oneios-hosted/display/` (its README): iOS's framebuffer hands each of
`backboardd`'s surfaces to this device, as a guest blob with a renderer and as a 2D resource over the surface's
pages without one (the PC). What the 3D path still needs from the display is listed there.

**Options.** `--gpu auto` (default: 3D when `/dev/kgsl-3d0`, `/dev/udmabuf` and `/dev/dma_heap/system` open and
KGSL takes the probe, or via the automatic KGSL SVM fallback on Linux 4.14/4.19 hosts where `/dev/kgsl-3d0` opens
without `/dev/udmabuf` or `KGSL_MEMFLAGS_VBO`, section 2.4e), `--gpu 3d` (or do not start), `--gpu 2d`. The reason for 2D is in the log (`gpu: 2D only: ...`).
The default is the host phone's when its table entry has one (`docs/hardware.md` 7h: the Galaxy A56, which has no KGSL and no
Xclipse 3D path here (`docs/a56.md`, "The Xclipse host half": the other fork's AMDGPU renderer left iOS's UI black),
is `2d`); the command line and the image set's `gpu=` win over it.
drm2kgsl's own switches are environment variables it reads (`DRM2KGSL_PRIORITIES`, `CROSVM_DRM2KGSL_DIAG=1`).

**Open files.** Every guest BO is an fd per udmabuf chunk in xnuhost and one more in each context that imports it,
and every Metal client is a KGSL fd and a dma-heap fd. The renderer's start raises the soft `RLIMIT_NOFILE` to the
hard limit (no privilege needed; `gpu: open files: soft limit N -> M` in the log when it changed). Droid-VM's crosvm
ran out of fds under GFXBench before it did the same.

**The host's share of a frame.** The guest's GPU report times a render-server frame from submission to the fence it
sees (9-11 ms on the phone on 2026-11-12, with KGSL 7 % busy). `gpu3d_kgsl.rs` times the host's part, one line per 10 s
while fences retire: `gpu: 10 s host: backboardd fences N, submit->retired mean X us max Y us; submit calls mean X us max
Y us; other fences N, mean X us; blobs made N, mean X us max Y us (udmabufs X us of it); clock held +N times, keep-alives +M`. "blobs made" is the host's part of each guest BO
(udmabufs of its pages, drm2kgsl's import and bind): every Turnip BO is one (a process drawing icons held 1335 under 1 MiB). "submit->retired" runs from the fence reaching the renderer to drm2kgsl's retire
callback (the GPU's work and KGSL's wake-up); "submit calls" is the time spent in drm2kgsl's submit. What the guest
sees beyond that is the virtio round trip and the guest's own wake-ups. The render server's contexts are those named
`xnu:backboardd`. Not yet run on the phone.

**Session rules** (`docs/booter.md` 2.9): nothing new outside the process. KGSL contexts, the VBO and the dma-bufs
are descriptors of xnuhost and go with it at SIGKILL; drm2kgsl's fence threads are ordinary threads.

### 2.4c `drm2kgsl/patches/0013-sync-file-fences-without-the-export-table.patch` (2026-11-29)

Ported from `Clysmic590/OneIOS-s25plus` (Galaxy S25+, SM8750, Adreno 830; runtime 0.1.31 `b3468b72` and 0.1.36
`a7ce15d9`, the fork's `drm2kgsl/disable-fence-export.patch`). It touches only the sync-file fence path
(`TIMESTAMP_EVENT(FENCE)`, `NCTX_NO_WAITTS=1`, patch 0007's A/B on the Adreno 830); the default on every GPU (the S24
Ultra's Adreno 750 and the A830 alike) is `WAITTIMESTAMP_CTXTID`, which this patch does not reach.

The cause: `drm_timeline_submit_fence` registered each sync file in `virgl_fence.c`'s process-wide table with
`virgl_fence_set_fd(fence_id, fd)`. Nothing in xnuhost reads that table (fences retire through each timeline's
`fence_retire` callback; there is no `virgl_fence_get_fd` caller), and it cost on every fence: a sync_wait (a `poll`,
a syscall, ~70 us here) of every fence the table held (up to 64) and one more `dup`; and its key is the guest's fence
id alone, so two contexts that both submit fence 1 collided (`-EBUSY`, an error line `virgl_fence_set_fd: failed
err=-16` per collision on the fork's S25+). `drm_fence_create` also dup'd the timeline's descriptor and closed the
original: one dup and one close per fence.

Now: the call is gone, `virgl_fence.c` is no longer built (`drm2kgsl/build.rs`) nor its table initialised
(`glue/oneios_glue.c`; [s25.md](s25.md)'s `virgl_fence_table_init` of 2026-11-21 is undone), and `drm_fence_create`
takes the timeline's descriptor as it is when it is close-on-exec (KGSL's sync file is), duplicating only one that is
not; the original is closed only when it was duplicated. Host test: `drm2kgsl-sys`'s `sys::tests::fence_timelines`
(`glue/oneios_fence_check.c`, host builds only): two contexts' timelines with the same fence id each retire on their
own descriptor's signal, a close-on-exec descriptor is reused (still open, `FD_CLOEXEC`) and another duplicated (its
original closed); and `gpu3d_kgsl`'s 22 scenarios (`a830`'s `NCTX_NO_WAITTS` submit among them) pass as before.
Not booted: on the phone the proof is an `NCTX_NO_WAITTS=1` session on an SM8750 with no `virgl_fence_set_fd` line.

### 2.4d `drm2kgsl/patches/0014-release-vcpu-boost-when-idle.patch` & `fence_retired` step-down (2026-11-29)

Two host-side idle-boost leaks kept `GPU_VCPU_BOOST` (`vCPU uclamp.min = 1024`) and KGSL's `PWR_MAX` hold armed after
an animation, swipe, or boot burst ended:

1. **`fence_retired` did not push `Level::Top -> Level::Governor` to drm2kgsl:** `Policy::frame_done()` stepped
   `self.level` down to `Level::Governor` without syncing `self.told` or calling `d2k::set_level(false)`, leaving the
   150 ms KGSL `PWR_MAX` keepalive active until a future submission arrived. `Policy::take_step_down()` now consumes
   that transition in `gpu3d_kgsl.rs::fence_retired` and calls `d2k::set_level(false)` outside `ST`.
2. **`kgsl_vcpu_animating()` leaked `vCPU uclamp.min 1024` across idle:** `kgsl_vcpu_animating(-1)` only ran when a
   *subsequent* submission on the same constrained context saw `want == false` (or `oneios_lowest == true`), so any
   burst ending at `Level::Top` — or stepping down on its last frame with no following frame while the screen was still
   — left `GPU_VCPU_BOOST = 1024` pinned for the entire idle period. Patch `0014` adds `g_vcpu_idle` (lock order
   `g_hold.lock -> g_vcpu_lock`) so `drm2kgsl_renderer_set_level(0)` drops `vCPU uclamp.min` to `0` immediately,
   `oneios_hold_thread` drops it automatically when the hold expires idle (even if KGSL keepalive setup is off or
   `DRM2KGSL_PWR_HOLD_MS=0`), and `oneios_hold_extend()` resumes it on the next top-level burst.

Host-tested only (`gpu3d_kgsl::policy::tests::take_step_down_consumes_top_to_governor_transition`,
`gpu3d_kgsl::tests::idle_releases_vcpu_boost`, all 25 `gpu3d_kgsl` tests green); not yet booted on a phone.

### 2.4e Linux 4.14/4.19 KGSL SVM fallback renderer (2026-11-30)

Older Treble Adreno kernels (Linux 4.14/4.19, such as Xiaomi Mi A3 / SM6125 Adreno 610) lack `/dev/udmabuf`,
`/dev/dma_heap/system`, and `KGSL_MEMFLAGS_VBO`, so `drm2kgsl` cannot import guest pages or reserve a VBO.
`gpu3d::kgsl_open` now provides an automatic pure-Rust KGSL SVM fallback (`runtime/xnuhost/src/gpu3d_kgsl_svm.rs`,
`runtime/xnuhost/src/gpu3d_kgsl_svm/uapi.rs`, `runtime/xnuhost/src/gpu3d_kgsl_svm/fences.rs`):

- **S24 / S25 / S26 Ultra unchanged:** `gpu3d::kgsl_open` still tries `gpu3d_kgsl::open` (`drm2kgsl` + zero-copy
  `/dev/udmabuf` + `KGSL_MEMFLAGS_VBO`) first and returns immediately on success with zero overhead.
- **Automatic fallback:** only when `gpu3d_kgsl::open` fails (or `drm2kgsl` is absent from the build) and
  `/dev/kgsl-3d0` exists does `kgsl_open` try `gpu3d_kgsl_svm::open`. On success it logs
  `gpu: drm2kgsl unavailable (<err>); using KGSL SVM (USE_CPU_MAP) 3D renderer`; if the fallback also fails, both
  reasons are returned (`<d2k_err>; kgsl-svm fallback: <svm_err>`).
- **How it works:** allocates per-BO KGSL objects with `IOCTL_KGSL_GPUMEM_ALLOC_ID(KGSL_MEMFLAGS_USE_CPU_MAP)` and
  places each at its guest-chosen GPU address via fixed-address `mmap` (SVM, `gpuaddr == cpuaddr`), synchronizes guest
  RAM pages around submits, and retires virtio-gpu fences via KGSL draw-context timestamps/fences without requiring
  `/dev/udmabuf` or VBOs.
- **`gpuctl` coverage:** `gpuctl routes` reports a pass when `udmabuf`/VBO is absent but the raw KGSL SVM
  (`USE_CPU_MAP` + `CP_MEM_WRITE`) probe succeeds; `gpuctl probe`, `gpuctl submit`, and `gpuctl large` automatically
  exercise the fallback through `gpu3d::kgsl_open`, adapting VA-size formatting and `large`'s buffer offsets for
  256 MiB SVM context slices while keeping `>= 1 GiB` VBO offsets unchanged.

**Status (2026-12-01):** **phone-booted on Xiaomi Mi A3 (`laurel_sprout`, SM6125 Adreno 610v1, Linux 4.14.357)** in
zero-LineageOS standalone Project Treble mode (`scripts/treble/build-gsi.sh`, slot `_b`, iOS 27.2.1 `24B156`):
`gpu: kgsl-svm on /dev/kgsl-3d0: chip 0x6010000 (gpu id 610), SVM 0x700000000 + 4.00 GiB (16 x 256 MiB slices)`,
`droidvm-gpu: Metal accelerator stage 5 status 0`, `backboardd[65]` and `cameracaptured[63]` loaded
`NativeAdrenoMetal` + `libvulkan_freedreno.dylib` (`AGXDeviceUserClient`, `0` refusals, `0` fence timeouts;
`cameracaptured 53+4 MiB, backboardd 82+9 MiB`, `drawn 1`). S24/S25/S26 Ultra `drm2kgsl` path untouched.

**Never let the GPU read an address the host did not back (2026-12-01; host-tested, not booted).** On the Mi A3 a
GPU translation fault is not recoverable: KGSL printed `GPU PAGE FAULT: addr = 71505A900 ... (read translation
fault) FAULTING BLOCK: UCHE: SP`, nearby `[0x712EE3000 - 0x7133E3000] <- fault` and, 15 ms later, `77A5A6000` with
nothing mapped from `0x741C26000` up (slice 7 empty), and TrustZone reset the phone 12 s later
(`sys.boot.reason=reboot,tz-xpu-uio`). The next boot ended in `kernel_panic,oom` 243 s in (shmem 3.98 GB, page tables
359 MB, every process at `oom_score_adj -1000`), and the boot after it reached `MemAvailable 182 MiB` with KGSL's
`page_alloc` at 426 MB by 216 s: every SVM buffer is host memory beside the locked guest RAM (the `ram-gpu-reserve`
and `oom_score_adj` side is in [treble.md](treble.md)). The renderer's part of the cause: when a KGSL allocation or
the fixed-address `mmap` of a BO failed (`create_blob`, `GEM_SET_IOVA`, or an address outside the client's slice),
the guest had already chosen that GPU address (`GEM_NEW`) and kept naming it in command streams, and the next
`GEM_SUBMIT` still went to KGSL; and a fence wait that ended without KGSL saying the timestamp retired (5 s timeout,
`EDEADLK`) was treated as retired, freeing BOs the GPU could still read. Now (`gpu3d_kgsl_svm.rs`,
`gpu3d_kgsl_svm/fences.rs`, this renderer only):
- A BO the host cannot back is recorded with its range in the client's context (`Context::unbacked`); while any is
  left, the context's `GEM_SUBMIT`s never reach KGSL: the async error and the fault counter (`MSM_PARAM_FAULTS`) go up
  so Turnip reports a lost device, and the fence retires at once. A range goes when the guest drops that BO
  (`GEM_SET_IOVA 0`, a detach, the resource's unref) or maps another BO over it.
- Before each SVM allocation the host's `MemAvailable` is checked (read again after 32 MiB of allocations or 1 s):
  an allocation that would leave under 128 MiB is refused with `ENOMEM` (the BO is then unbacked as above), so one
  client loses its GPU device instead of the host running out of memory.
- A fence wait retries `ETIMEDOUT` up to 12 x 5 s (`fences::wait_retired`); a timestamp still not proven retired keeps
  that submit's buffers, and the context's retired ones, mapped for the rest of the session (the quarantine) and skips
  their download. The parked-submit flush (`ctx_destroy`, `SUBMITQUEUE_CLOSE`, VA reuse) does the same.
- A BO's map at its fixed GPU address (`mmap_svm_retrying`, 2026-12-18, issue 389): KGSL refuses a range it still
  holds with `EEXIST`, or with `ENOMEM` on some kernels (`kgsl_iommu_set_svm_region`, seen on the Galaxy Fold5's SM8550).
  On either errno the map flushes the context and tries again, then flushes every context, then waits 1, 2, 4 and 8 ms
  between four more tries. Only the last refusal makes the blob `has no GPU memory`. A map that needed the flush of
  every context or a wait logs `gpu: kgsl-svm: context N: 0x.. + K KiB mapped after T more tries (E)`. Before, only
  `EEXIST` had one try after the context's flush.
- Lasting log lines: `gpu: kgsl-svm: context N (name): blob R at 0x.. + K KiB has no GPU memory (E); its submits are
  refused until the guest drops it`, `gpu: kgsl-svm: context N (name): submit K refused: ...` (the 1st and every 100th),
  `gpu: kgsl-svm: host MemAvailable X MiB: a K KiB GPU buffer refused ...`, `gpu: kgsl-svm: context N: timestamp T
  of draw context D not retired ...; B buffers (M MiB) stay mapped`, and the 10 s line now ends with `kgsl M MiB held;
  unbacked BOs U, submits refused R, not retired W (Q MiB kept mapped), buffers refused for host memory F`.
Host tests: `a_blob_the_host_cannot_back_keeps_the_context_off_the_gpu`, `held_va_is_mapped_after_retries`,
`a_failed_set_iova_refuses_submits_until_the_guest_drops_the_address`,
`buffers_of_a_submit_that_never_retires_stay_mapped`, `fences::tests::wait_retired_retries_timeouts_and_reports_the_rest`,
`fences::tests::a_job_that_never_retires_runs_on_done_false`. The phone's proof: no `GPU PAGE FAULT` in `dmesg` and no
`tz-xpu-uio` reset past the home screen, the `kgsl M MiB held` figure in the 10 s line, and, if memory runs short, the
refusal lines above instead of a reset.

**No write-back into guest pages a BO no longer owns (2026-12-01; host-tested, not booted).** The boot after that
(`mia3fix-boot3`, xnuhost `48ff85a4`, without the change above) ran 4 min past the lock screen, then a user task
faulted at `far 0xff000008` with `x0 0xf000000ff000000`, `x8 0xff000000ff000000`, and 4 ms later iOS panicked: `Invalid
ticket lock 0x2236d8f850 <0xff000000 0xff000000 0xff000000 0xff000000>`. Guest RAM (a zone's lock, a heap) held
opaque-black ARGB pixels. The 10 s lines before it show many BOs freed during GPU work (`made +67 unref'd +47`, `download
55533 KiB`). The cause: after a submit retires, the renderer writes back (SVM -> guest RAM, page diff) every mappable
or shared BO of the context, because Darwin Turnip names only the IB1 BOs in `GEM_SUBMIT`. That includes BOs this
submit never used, which the guest may unref while the submit is still running. The write-back then copied the
BO's stale GPU pixels into the page list it captured at submit time, after the guest had freed those pages and reused
them. Now each context's BO has a write-back ownership (`BoLife`, an `RwLock<bool>`):
- A write-back holds the read lock while it copies.
- The unref, the detach, a `GEM_SET_IOVA` that moves or drops the mapping, and `ctx_destroy` end the ownership (they
  take the write lock, so they wait for a write-back that is copying). The guest gets its unref answered, and frees
  the pages, only after that.
- Write-backs of ended BOs are skipped and counted. The 10 s line ends with `write-backs skipped for dropped BOs N
  (K KiB)`.

Host tests: `no_write_back_into_guest_pages_of_a_bo_the_guest_dropped` (a BO unref'd mid-submit whose pages the
guest reuses keeps the guest's word; a live BO still gets the GPU's pixels) and
`bo_life_end_waits_for_a_write_back_in_progress`. The phone's proof: no `Invalid ticket lock` or other guest panic
with `0xff000000` words, and a non-zero `write-backs skipped for dropped BOs` once the home screen frees BOs. Left as
is: a CPU write to a mappable BO while an unrelated submit runs is still reverted by that submit's page-diff
write-back. The BO still owns those pages, so this is not memory corruption but a lost update. The fix is to write
back only pages the GPU changed, which needs a per-page record of what was uploaded.
**Done the same day: page fingerprints.** Each SVM mapping keeps a 64-bit fingerprint per 4 KiB page (`page_hash`, 8
bytes per page) of the page as last synchronized; 0 means not known yet.
- An upload reads only the guest page, and copies it when its fingerprint differs. Before, it byte-compared the guest
  page against the SVM copy, two reads.
- A write-back reads only the SVM page. It copies the page back only when the SVM fingerprint differs from the stored
  one, that is, when the GPU wrote it. A page the GPU did not write is left alone, so the guest CPU's writes during
  the submit stand. That lost-update bug is fixed, and is a guess for part of the Metal glitching.
- Pages not known yet (a new mapping, `GEM_UPLOAD`) and pieces of pages take the byte compare once, then are
  fingerprinted.

The 10 s line shows `scan X KiB (unchanged Y KiB)`. Still a full scan of every mappable BO per submit: Darwin Turnip
names only IB1 BOs in `GEM_SUBMIT`, so the submit's BO list cannot replace it, and nothing tells the host which guest
pages the CPU wrote.
Host tests: `page_hash_sees_every_byte_and_is_never_zero`,
`a_cpu_write_during_a_submit_survives_the_write_back_of_pages_the_gpu_did_not_write`,
`unchanged_pages_are_neither_uploaded_nor_written_back`.

**The repeated GPU page faults at fixed addresses (2026-12-01; root cause not found, containment host-tested, not
booted).** With the change above staged, the console again showed `GPU PAGE FAULT` five times (673.39 s to 682.0 s)
at exactly the first reset's addresses:
- `0x71505A900`: in backboardd's slice 1, about 28 MiB past the 5 MiB BO `[0x712EE3000, 0x7133E3000)`, which is the
  same BO as the first boot.
- `0x77A5A6000`: in slice 7, where no client existed (only slices 0-4 were in use).

Every fault was a UCHE/SP read. The renderer's counters were all 0 (unbacked BOs, refused submits, not retired), and
no `kgsl-svm:` error line appeared, so these addresses were never a BO the renderer knew. The addresses are the same
on every boot because Turnip's VA allocation is the same on every boot. A guess: a shader reads a pointer it computed
or loaded from descriptor data, not from a host mapping that went away. Not yet explained.

The reset in that console (`reboot,tz-xpu-uio`) came about 400 s after the last fault, in a later xnuhost session,
with no kernel line before it. So the faults may not be what TrustZone reacts to directly.

The `kgsl-svm-faults` thread reads this process's GPU page-fault records from `/dev/kmsg`. By default it
cuts off contexts with work in flight and the faulting slice's owner: future submits are refused and pending
fences retire. This remains the behavior on the Mi A3 (SM6125) and all other chip IDs except `0x43050a00`.

**Galaxy S23 exception ([#195](https://github.com/akshaynexus/OneiOS/pull/195)).** On the Adreno 740 variant
with chip ID `0x43050a00`, the SVM renderer logs `contexts kept alive` and still forwards subsequent submits.
It can map guards above the normal SVM window, up to but not including `0x80_0000_0000` (512 GiB).
The lower bound, overlap checks and 16-guard cap are unchanged; other chips still use their normal SVM window.

The contributor reported a short boot to the UI on a Galaxy S23 `SM-S911B` with iOS 27.2.1 (`24B156`),
the PR runtime and v0.1.71 kernel and Metal components. That session showed no submit cutoff, GPU reset,
or backboardd respring after the reported faults. Long sessions, screen-off/on, and slice exhaustion
were not tested. This is containment, not a fix for the underlying GPU page faults.

Host regression tests cover the chip-specific submit policy, guards above the ordinary window, and both
exclusive upper bounds. They use simulated KGSL devices, not an additional phone run.

Read-only checks on the phone (2026-12-01): `ft_pagefault_policy=0x0` (no GPU halt on a fault), `ft_policy=0xC2`, and
`snapshot/snapshot_crashdumper=1`. Not changed. A guess still to test: KGSL's recovery snapshot (the crash dumper) may
touch an XPU-protected region.

**Guard mappings (2026-12-01; host-tested, not booted).** The next console (`ramoops-r4`, 234 s into the boot) had a
single fault, again at `0x77A5A6000` (the nearest mapping `[0x744CE6000, 0x744CE8000)`), and the reset followed
46 s later. Containing a fault after it happens is not enough, so:
- At the start the renderer maps a zero-filled KGSL buffer, a guard of up to 1 MiB, over each known fault address
  (`KNOWN_FAULT_VAS`: `0x71505A900`, `0x77A5A6000`). The GPU's read there returns zeros instead of a translation
  fault.
- A BO that needs the range takes it: the guard is dropped (`gpu: kgsl-svm: guard [..] given to a BO at 0x..`).
- Before each `GPU_COMMAND`, a known address that neither a guard nor a BO covers gets its guard back (`... mapped
  again for 0x..`).
- The watcher attempts to guard new faults within the allowed range, in the largest window free of other mappings:
  1 MiB, 64 KiB, or the page. At most 16 guards.

At start the log line is `gpu: kgsl-svm: guards at GPU addresses read with no BO there: [0x715000000, +1024 KiB),
[0x77a500000, +1024 KiB)`. What reads these addresses (and what then uses the zeros) is still not known.
Host tests: `guards_cover_known_fault_addresses_yield_to_bos_and_come_back`, `a_fault_gets_a_guard_in_a_window_free_of_bos`.

**Reused GPU addresses on KGSL SVM (S23, `0x43050a00`).**
- The guest can give the address of a BO it has not released yet to a new BO. KGSL still held the range, so the
  new BO could be left without GPU memory and the context's submits refused. The renderer now flushes the context,
  writes the old BO back and unmaps it: `gpu: kgsl-svm: va-reuse N: context C: res R unmapped, ...`.
- Lasting diagnostics: `va-diag` names the holders of an address a BO could not get (first 100 failures);
  `sync-diag` (10 s) gives the sync pool's lock waits, busy time and CPU time.
- Tested: host tests. On an S23 `SM-S911U1`, iOS `24B156`, `va-reuse` fired twice in a session of about 380 s with
  no `has no GPU memory` line and no backboardd exit. Sessions of 15 minutes or more are not tested.
