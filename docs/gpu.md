# GPU: virtio-gpu 3D on the phone's Adreno

> **The Galaxy A56 (Xclipse 540, iOS 16.5)** has its own GPU port, Metal on Mesa radeonsi without Vulkan: [a56-gpu.md](a56-gpu.md) (2026-11-24). The **Galaxy A55 (Xclipse 530)** shares the amdgpu render node but not yet the renderer: its first path is 2D (`gpu=2d`, [a55.md](a55.md)).

Owner: fable-gpu. Date: 2026-11-10. The Metal path of OneiOS, as Droid-VM runs it on the same SoC: the guest's
Metal plug-in runs Turnip, Turnip speaks the drm/msm protocol over virtio-gpu's DRM native context, and the host
serves that protocol on `/dev/kgsl-3d0` with Droid-VM's `drm2kgsl`.

**State, plainly (2026-11-10; the host side is Rust since 2026-11-23, section 2, and that build has not run on the
phone).** The host side is written, builds for Android and passes its tests on the PC. On the phone only
`gpuctl` has run (2026-11-11, runtime 0.1.3, as root from the fork's Hardware checks): KGSL opened, the context and
`GET_PARAM` worked, and the first buffer import failed with ENOMEM. The cause was found in Samsung's KGSL source and is
fixed here (section 4.1); the fix has **not** run on the phone yet, `gpuctl` of the next runtime release shows whether
it holds. The guest's kernel
driver builds into the hosted kernel. Metal's kernel side is linked (2026-11-11, native-adreno; section 5):
NativeAdreno's `AGXAccelerator` under the collection's `IOAcceleratorES` and its `AGXDeviceUserClient` over
`droidvm_virtgpu_call`. On the PC it registers, IOKit matches it and the Metal plug-in's connection opens from
inside the kernel; qemu has no KGSL, so no 3D context, blob or submit has run anywhere. The Metal plug-in is built on
the PC for the iPhone18,2 24A446 shared cache and placed by the image hook (section 7); no boot has loaded it.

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

### 2.1b `drm2kgsl/patches/0019-import-cache.patch`: freed blob imports reused (`gpu-blob-cache`, 2026-12-13)

**Why.** Every guest BO the guest allocates costs the host a udmabuf over its pages, a `GPUOBJ_IMPORT` and a bind,
and Metal frees and makes BOs over the same guest pages all the time. In perf2 and ig5, the app launch and close
spam made 293-864 blobs in 10 s at a mean of 0.4-5.4 ms each, max 16 ms (`gpu: 10 s host: ... blobs made 514, mean
2525 us max 15786 us (udmabufs 1131 us of it)`). The render server's blobs all run on its command lane: its context is
the fast one (`virtio_gpu.rs` `slow_lane`), and only the slow lane makes udmabufs outside the lane
(`prepare_blob`). That is why some blobs never took the off-lane udmabuf step.

**What it does.** With `gpu-blob-cache=N` (0, the default, is off), a freed guest BO's import is kept, unbound, under
a key, and the next blob of the same context over exactly the same pages takes it. Such a blob costs no udmabuf and
no import, only the bind at its new iova.
- **The key.** xnuhost's `gpu3d_kgsl.rs` `blob_key`: two independent 64-bit hashes of the exact page list (every
  entry's address and length, in order, and the count) and the size.
- **The lookup.** `create_blob_now` calls `d2k::blob_cache_take` before it makes any udmabuf. On a hit, the cached
  import stands for the blob's dma-buf, and `get_blob` binds it. A udmabuf already made outside the lane for that
  blob is closed.
- **What is kept** (`kgsl_blob_cache_park`, at the free, after the unbind):
  - the context unbinds freed BOs, the unbind succeeded, and the context is not going away;
  - one dma-buf, no host mapping, imported IO-coherent and still so (`GPUOBJ_INFO`), so no cache maintenance is owed.

  Anything else is freed as before.
- **When an entry goes stale.** A hole punched in iOS's RAM (free-page reporting, `discard.rs`) moves
  `discard::GENERATION` once the punch is done, before the host call answers. An entry made before is then stale: it
  is freed and never reused, because its udmabuf holds the old pages. On the S25 Ultra the RAM is held fixed, so
  nothing is punched.
- **KGSL flags.** A hit whose KGSL flags differ from the new BO's is imported again from the same dma-buf.
- **Bounds.** N entries and 256 MiB (`BLOB_CACHE_BYTES`), oldest out first. A context's end frees its entries before
  its KGSL fd goes.
- **Rollback.** `gpu-blob-cache=0`.

**Lasting lines.**
- `gpu: blob import cache on (gpu-blob-cache=N): ...` at the open.
- Every 10 s while on: `gpu: 10 s blobs reused R of M (cache N, X MiB); kept +K, evicted +E, stale +S, not kept +F`.
- The proof is `blobs made ..., mean` falling in the 10 s host line.

**Tests.** `gpu3d_kgsl::tests::blob_cache` (on the stand-in KGSL; it runs with the stand-in udmabuf too). It checks
that the same pages reuse the import (no new import, a bind at the new iova), that other pages, another context, a
dropped coherence and a punch since each get their own import, that the count bound evicts the oldest, and that the
contexts' ends leave no KGSL object. Host-tested, not booted.

**nano1 (2026-12-13, the first boot with `gpu-blob-cache=256`): a net loss; off again.**
- **Reuse was low.** 17.4% overall, and 0 of 104 right before the home run (`reused 0 of 104 (cache 256, 51 MiB);
  kept +364, evicted +364`). The cache sat at its 256 cap from the first minute, with about 1,000 evictions per 10 s
  late in the boot.
- **Evictions cost the render server.** An eviction frees the oldest entry inside the trap that parks the new one,
  under drm2kgsl's one front lock: the teardown line showed 136-397 frees per 10 s taking 215-344 ms, the longest
  10.8-15.5 ms.
- **The kept blobs held 51-132 MiB of host memory.**
- **The home scenarios regressed.** It is the most likely cause, with 0145's `nano=warning`. The next boot turns both
  off.

**A policy that could make it a net win (written after nano1; built as v2, below).**
1. **Free off the caller's trap.** An eviction, a stale entry and a context's end hand the KGSL free and the udmabuf
   close to a background thread (drm2kgsl's lock taken per object, released between them), so no trap waits for a
   free it did not cause.
2. **Keep only what recurs.** A per-context table of the sizes (or page-list keys) freed and made again within a
   short window. An entry is parked only when its key or size class has been made again before (seen twice), so
   one-off blobs (app launches, the close burst) go straight to the free. Most of nano1's evictions were such
   one-offs.
3. **Per-context caps, backboardd first.** A small budget per context (for example 32 entries or 16 MiB), and a
   larger one only for the render-server context, whose recurring blobs (the same layer and surface backings, frame
   after frame) are the ones worth keeping. A closing app's entries never push out backboardd's.
4. **Evict by age, not only by count.** An entry not taken within a second or two is freed by the background thread,
   so the cache holds the working set, not the history.
5. **Proof before it ships.** The 10 s line split by context (`reused R of M` for the render server and for the
   rest), and the host line's `blobs made ..., mean` for backboardd falling. With items 1 and 2 alone the cost of a
   miss is the same as without the cache, so the A/B can only show a gain or nothing.

**v2 (rt-blob2, 2026-12-13; host-tested, not booted).** Built from the policy written after nano1. The setting is
still `gpu-blob-cache=N`, default 0 (off).
1. **Frees off the caller's trap.** An entry that is evicted, aged or stale goes to a reap queue (1024 slots). The
   cache's own thread (`kgsl_blob_cache_reaper`, started at the first `gpu-blob-cache=N` above 0) does the KGSL free
   and the udmabuf close, with the cache's lock released. A context's end still frees its own entries and queued
   frees at once, before its KGSL fd goes, and waits for any free of the thread's on that fd (`reaping`). A full queue
   falls back to the free in the call (counted).
2. **Only recurring keys.** A freed BO is kept only when its pages recur. A free that is not kept leaves a ghost of
   its key (1024 ghosts, 10 s). A blob made again over a ghost's pages, or over a stale entry's, or taken from the
   cache, is marked recurring and kept at its free. A one-off blob (an app launch, the close burst) is freed as
   without the cache, so a miss costs what it cost before.
3. **Per-context bounds.** The render server's context (`OG_CLASS_RENDER`) may hold up to N entries and the 256 MiB.
   Any other context may hold N/8 (at least 4) and 32 MiB. A context over its bound gives up its own oldest entry.
   The global bound takes the oldest entry of another context first, and the render server's only when no other is
   left.
4. **Age.** An entry not taken within 1.5 s is freed by the thread, which looks every 250 ms.

**v2's lasting line**, every 10 s while on:

    gpu: 10 s blobs reused R of M (cache N, X MiB); kept +K, evicted +E, aged +A, stale +S, not kept +F, one-off +O; freed by the cache's thread +T, in the call +C; by process: backboardd r/m, Instagram r/m

The by-process part lists the contexts that looked up the most blobs, at most 4.

**v2's proof on the phone.**
- backboardd's `r/m` a fair share;
- `in the call` 0;
- the teardown line's `resources freed` time not rising;
- backboardd's `blobs made ..., mean` in the 10 s host line falling against a boot with `gpu-blob-cache=0`.

**v2's tests.** `gpu3d_kgsl::tests::blob_cache`, rewritten for v2:
- one-off, recurring, a hit, other pages and another context;
- stale, the bound with the queue drained, the per-process rows, age, a dropped coherence;
- the contexts' ends.

`blob_cache_line_text` checks the line.

### 2.1c `drm2kgsl/patches/0020-blob-steps-import-unlocked.patch`: a blob make by step, and blobs made on helpers (`gpu-blob-helpers`, 2026-12-13)

**Why.** A guest blob's make costs a lot on the context's command lane. nano1 and all1, in busy 10 s windows:
- the mean make was 2.8-5.9 ms (backboardd makes 100-300 per 10 s, up to about 0.8 s of its lane per 10 s);
- the udmabufs were about 45% of that;
- the rest was not split up: the KGSL import, the bind, and drm2kgsl's one front lock.

The guest does not wait for a make: `DroidVMVirtioGpu3D` sends GEM_NEW and CREATE_BLOB detached (`async_create`). But
everything later on that lane waits behind it in FIFO order, including the render server's frame submit. And the KGSL
import ran under the front lock, so the other lanes' submits also waited behind it.

**The breakdown (lasting, always on).** Patch 0020 times every GPUOBJ_IMPORT and every bind that get_blob does. It
also times the imports made outside the lock. The renderer counts how long the blob calls wait for and hold the front
lock. xnuhost adds the import cache's takes. One line every 10 s, as means per make:

    gpu: 10 s blob makes: N made, per make udmabufs U us, KGSL imports I us (E outside drm2kgsl's lock), binds B us, cache takes T us; drm2kgsl's lock waited W us and held H us per make[; on K helpers: +J made off the lanes, +F failed after the answer; the lanes waited for them +Q times, X ms (the longest Y ms)]

The host line's `blobs made N, mean X us (udmabufs U us of it)` is unchanged; tools parse it. X minus the steps is
the rest (tables, dup).

**`gpu-blob-helpers=N`** (0, the default: as before; at most 8; KGSL only). With N set, a context's guest blob goes
to one of N helper threads (`xh-gpu-blob0..`), started as needed.
- **The lane's part.** The lane checks what it can answer at once: the context exists, and the resource id is
  neither made nor queued. Then it answers the guest and goes on to its next command.
- **The helper's make:**
  - the cache's take, and on a hit its get_blob, in one hold of the front lock;
  - the udmabuf;
  - for a blob of one dma-buf, the KGSL import outside the front lock (`blob_import_args` reads the context's KGSL
    descriptor and the flags get_blob would use);
  - then, in one hold of the lock, the cache's keys given back, the import parked as a cache hit is (`blob_park`),
    and get_blob, which binds it.
- **Blobs of several dma-bufs** import in get_blob, as before.
- **Why one hold of the lock.** The renderer's per-context pending slots (a parked fd, a cache hit, the cache's keys)
  must not be split by another blob of the same context made at the same time. That is why the calls are combined
  (`blob_cache_take_get`, `guest_blob_get`, `guest_blob_chunks_get`).
- **Ordering.** Every later command that may name a blob first waits for that blob's job:
  - submit, submit_fence, ctx_destroy and attach wait for the context's jobs;
  - map_blob, attach, unref and a new blob of the same resource id wait for the resource's job;
  - shutdown waits for all jobs.

  A context therefore lives through its jobs, and its KGSL descriptor stays open for the unlocked import. The wait
  costs only an atomic load when nothing is queued.
- **A make that fails after the answer** leaves no resource; later commands naming it get EINVAL. It is logged (the
  first 32, then every 1024th) and counted (`+F failed after the answer`).

**Expected effect (a guess until a boot shows it).**
- A burst of blobs on one lane is made in parallel, up to N at a time; only the binds serialize under the lock.
- Other lanes' submits stop waiting behind another lane's imports.
- The lane pays only for what its next command actually waits for (`the lanes waited for them`).

**Proof on the phone.** Run an A/B of `gpu-blob-helpers=2` against 0, with the same rest:
- `the lanes waited for them` well under what the jobs cost (`made off the lanes` x the mean make);
- `drm2kgsl's lock ... held` per make falling by about the import's share;
- `+F failed after the answer` at 0;
- backboardd's frame lines (`frame:`, its submit->retired) no worse;
- the stress bench's home and app-spam numbers.

Rollback: `gpu-blob-helpers=0`.

**Tests.**
- `gpu3d_kgsl::tests::blob_helpers`, on the stand-in KGSL: four blobs answered at once, then made by the context's
  next command, each imported outside the lock and bound; a blob without its GEM_NEW fails after its answer and is
  counted; a resource id in use is refused; no context is refused; the cache's hit on a helper needs no new import;
  every import is freed at the end.
- `blob_steps_line_text` checks the line.

Built as rt-blob3 on rt-blob2: `out/rt-blob3/bin/xnuhost` sha256
`db84f969f63cf2416bed9e28e46447d212e7105048a1b7e22b99876f57c6b8a0`. Workspace host tests pass. Not booted.

### 2.1d `drm2kgsl/patches/0021-free-objects-off-the-lock.patch`: freed objects released off the lock (`gpu-free-async`, rt-spam1, 2026-12-13; off by default, not booted)

**Why (blob3, H4, extreme app spam: an app opened and closed 4 times in 2 s).** Only 31 new pictures a second; guest
frames 80.4/s, then 46.0/s. In the slow 10 s, the `frame:` line's "flush -> the next frame's first GPU submission (the
render server's CPU and its waits)" was p95 100.7 ms, max 110 ms; the GPU's own work was p95 14.7 ms. In the same 10 s
the teardown line said `resources freed 229 in 316.4 ms (the longest 10.3 ms)`, and the 10 s before it `173 in 163.9
ms`. Over the whole run that was 35,506 frees in 14.0 s.

An unref (ctx-0 `CMD_RESOURCE_UNREF`) runs on the command lane under the device's core lock and drm2kgsl's front lock.
In it, `kgsl_renderer_free_object` unbinds the object's range, then calls GPUOBJ_FREE (the GPU's page table), munmaps
its host mapping and closes its dma-buf (the last close releases the udmabuf's pinned pages). The glue then closes the
resource's own descriptor. An app's close frees its blobs in a burst, and the render server's next commands on the
lane queue behind it. The line's `submits waited behind them 0 times` counts only waits for drm2kgsl's lock. The lane's
own queue is not counted.

**What changes with `gpu-free-async=1`.**
- The object is taken out of the tables, and its range unbound, in the call as before.
- Its release (GPUOBJ_FREE on a `dup` of the context's KGSL descriptor, then the munmaps, then the close) is queued
  for one thread of ours, `xh-gpu-free` (`glue/oneios_glue.c`, `oneios_d2k_release_later`). It runs them in order,
  outside every lock.
- The resource's own descriptor (`virgl_resource.fd`) goes the same way (`oneios_d2k_unref`).
- A chunked object queues each chunk's free and close, and its mapping.
- With a full queue (4096) or a refused `dup`, the release is made in the call, as before.
- The dup keeps the KGSL descriptor valid when the context goes first. KGSL's ids are per process.
- Nothing can reach a queued object: it is out of the tables, and its VBO range is unbound. The only change is that
  its memory goes back a little later.

**Lasting counts.** The 10 s teardown line ends with `; released off the lock (gpu-free-async=1) D in Y ms (the longest
Z ms), queued Q, in the call C, waiting W` while the switch is on (`gpu3d_kgsl.rs` `release_tail`).

**Tested.** `gpu3d_kgsl::tests::free_async_releases_after_the_unref` (on the stand-in KGSL: two unrefs are freed by the
thread, each after its own unbind, and the counts match; off again, the free is in the call).
`gpu3d_kgsl::tests::release_tail_text`. `drm2kgsl-sys` `release_thread_closes_what_it_is_given`: 64 descriptors
queued, closed by the thread, the counts and an empty queue after `release_flush`. Every scenario before passes
unchanged with the switch off. Not booted.

**Boot check.** `oneios-tool phone conf set gpu-free-async=1`, then the extreme app-spam run. Proof:
- the teardown line's `resources freed N in X ms` falls to a fraction (only the unbind is left in the call), and its
  tail shows the releases;
- the `frame:` line's "flush -> the next frame's first GPU submission" p95 is lower than blob3's 100.7 ms, with more
  guest frames a second and more new pictures in the screen recording;
- `frame:`, `touch:` and `thermal:` are no worse.

Rollback: `phone conf unset gpu-free-async`.

### 2.1e `drm2kgsl/patches/0022-share-live-imports.patch`: live imports shared by their pages (`gpu-blob-share`, rt-spam2, 2026-12-13; off by default, not booted)

**Why (blob3, H4, extreme app spam).** backboardd made 200-305 guest blobs per 10 s at a mean of 2.1-3.1 ms each. The
mean is fully accounted for by the steps of the make, which all slow down under load. In the two windows of H4 with
both lines:
- `blobs made 19, mean 3057 us`: udmabufs 975 + imports 895 + binds 505 + cache takes 167 + lock wait 620 = 3162 us;
- `blobs made 202, mean 2914 us`: udmabufs 1176 + imports 1204 + binds 422 + takes 23 + lock wait 38 = 2863 us.

So no hidden 1-2 ms is lost outside the steps. The udmabuf (pinning the guest pages) and the KGSL import (walking
them) cost about 1 ms each once the CPUs are busy, against 142 and 241 us in a quiet window. A cheaper make means not
making them at all.

Many of these makes cannot be helped by the import cache (0019, 18% reused). The render server composites other
processes' IOSurfaces: the guest's `oneios-gpu-pixels` line shows backboardd holding 3-7 surfaces whose pages belong
to another process (MercuryPosterEx, WidgetRenderer, SpringBoard). For each one it makes its own blob over pages that
another context imported and still holds. The other import is alive, in another context, so the cache, which only
keeps freed imports, never sees it.

**What changes with `gpu-blob-share=1`.**
- KGSL's ids belong to the process, and every context's KGSL descriptor is xnuhost's. After a successful bind, a
  single-dma-buf guest BO's import is registered in a table of 2048 entries under 0019's key: the page list's two
  hashes, the size and the discard generation. This applies to contexts that unbind freed BOs.
- A later blob of any context over exactly those pages, with the same KGSL flags, takes that import. It gets a `dup`
  of its dma-buf for the resource and one more ref, and only the bind into its own slice of the VBO runs: no udmabuf,
  no GPUOBJ_IMPORT. The lookup comes first in `create_blob_now`, before the udmabuf, as the cache's take does.
- One object per context and import, at most 8 contexts an import: an object's free unbinds its child over its
  context's whole VBO slice, so a second blob of the same context over the same live pages imports its own.
- Each object unbinds its own range at its free. Only the last ref frees the KGSL object (on the release thread with
  `gpu-free-async=1`). The importer's context may go first: its objects drop their refs and the object lives on.
- If the flags differ, the import is made anew (and the ref is given back). If KGSL refuses the bind of a shared
  import, the object falls back to an import of its own, counted as `binds refused`.
- The import cache comes first: a freed import of the same pages is taken before a live one is looked for.
- **Assumption, unchecked on the phone:** KGSL keeps a process's memory entries until its last descriptor closes, so
  an import may outlive the context whose descriptor made it. The stand-in KGSL is per process too. `binds refused`
  and the GPU's own faults are the check.

**Lasting counts.**
- With the switch on, every 10 s: `gpu: 10 s blobs shared S of L looked up (the render server R); imports shareable +I,
  freed with their last ref +F, live N; table full +T, binds refused +B` (`gpu3d_kgsl.rs` `blob_share_line`).
- Whatever the switch says, the 10 s blob-makes line ends with `; the render server's over pages another context holds
  live X of Y`. This counts backboardd's makes whose first page another live context had made a blob over (xnuhost's
  `og_pages`, as `shown` uses it), so a boot with the switch off already says what sharing would save.

**Tested.**
- `gpu3d_kgsl::tests::blob_share` on the stand-in KGSL:
  - the app's import is registered;
  - the render server's blob over the same pages makes no import and binds the app's object at its own iova;
  - other pages are imported;
  - a second blob of the render server over the same live pages imports its own;
  - the app's free unbinds without freeing, and the render server's free (the last) frees the object after its unbind;
  - the importer's context destroyed first leaves the object alive until the render server's free;
  - off, each context imports its own;
  - the new count goes up for a make over live pages.
- `blob_steps_line_text` covers the new tail. Every scenario before passes unchanged with the switch off. Not booted.

**Boot check.** `oneios-tool phone conf set gpu-blob-share=1` (with `gpu-free-async=1`), then the extreme app-spam
run. Proof:
- the share line shows the render server's shares at a fair share of its lookups, with `binds refused` 0;
- backboardd's `blobs made N, mean` in the 10 s host line falls against blob3's 2073-3057 us;
- the blob-makes line's udmabufs and imports per make fall;
- `frame:`, `touch:` and `thermal:` are no worse, with no GPU fault in `xnuhost.log`.

Rollback: `phone conf unset gpu-blob-share`.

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
  Which of the two: `gpu-kgsl-ui-rb` (default 0: every class 8, out of One UI's UI ringbuffer; 1: the render server and
  the front app 4). The galaxy-s25-ultra row sets 1 (2026-12-12, not booted): zm149's screen froze about 0.3 s at each
  photograph while cameracaptured's still jobs shared backboardd's ringbuffer (`gpu: 10 s fences over 100 ms:
  xnu:backboardd 6 (max 255 ms), xnu:cameracaptured 19 (max 413 ms)`), where a submission runs to its end before the
  next context's; at 4 the render server's work preempts theirs. The row's takeover strips One UI, so its UI ringbuffer
  is free. Proof: `gpu: context N xnu:backboardd: render server ..., KGSL priority 4` and backboardd's count on the
  `fences over 100 ms` line near 0 while photographs are taken. Rollback: `gpu-kgsl-ui-rb=0`.
  **`gpu-kgsl-ui-rb=2`** (2026-12-13, scroll1, drm2kgsl patch 0018; host-tested, not booted): the render server alone at
  4, the front app at 8 with the default and background classes. The galaxy-s25-ultra row sets 2 since then. perf2's
  Instagram scroll (s3) had the app's own command buffers in backboardd's ringbuffer (both at 4, `drm2kgsl: queue 14 of
  xnu:Instagram: front, KGSL priority 4`), up to 83-111 ms each (`GT cb 80 gpu 2337/111ms`, an unlabelled queue of 64
  command buffers taking 1653 ms), and the render server's frames queued behind them: `gpu: 10 s fences over 100 ms:
  xnu:backboardd 6 (max 175 ms, behind its own queue's earlier work at most 132 ms; render server), xnu:Instagram 9 (max
  180 ms)`, `frame: interval 8.4/58.7/180.6` (p50/p95/max). Within one ringbuffer a submission runs to its end before
  the next context's; a higher ringbuffer preempts a lower one, so the render server now composites the app's last
  finished frame while the app's long work runs below it. A queue asking above its process's default (patch 0016,
  `gpu-rings` 2 or 3) still runs at the render server's 4. Proof on the phone: `drm2kgsl: queue N of xnu:Instagram:
  front, KGSL priority 8`, backboardd's count on the `fences over 100 ms` line near 0 and the `frame:` p95 back near
  8-15 ms through the same scroll. Rollback: `gpu-kgsl-ui-rb=1` in the session config.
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
gpu: 10 s fences over 100 ms (each one of the guest's fence timeouts): xnu:photoanalysisd 2 (max 130 ms, behind its own queue's earlier work at most 90 ms; background), xnu:Foo 0 (max 0 ms, behind its own queue's earlier work at most 0 ms, one waiting now 240 ms; default)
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
over 100 ms", and this line says whose. Since 2026-12-12 it also says the most of one such fence spent behind its own queue's earlier work
(its ring's previous retirement minus its submission): all of a process's Metal queues share one in-order KGSL queue
(metal2vulkan-rt sends every Metal queue to one `VkQueue`, and turnip has one submit queue a process), and zm152's photograph
freeze (screen gaps 272-455 ms, `xnu:cameracaptured 31 (max 459 ms)`, backboardd off the line, no CPU lock waits by
backboardd) reads as cameracaptured's preview waiting behind its own still jobs (`GQ - 390/1365`, longest command
buffer 92 ms): backboardd has no new preview frame to draw. A `behind` near the max confirms it; near 0, the job
itself or other contexts took the time. zm153 (post28) confirmed it: `xnu:cameracaptured 12 (max 388 ms, behind
its own queue's earlier work at most 306 ms)` and `20 (max 303 ms, ... at most 261 ms)`. **Next step (not done; scoped
2026-12-12 from the code, nothing built):** the guest needs more than one submit queue a process, and that is more than
a `queueCount` in turnip. What stands in the way, in order:
1. Turnip's Darwin backend has one submit queue a process, not one a `VkQueue` (`tu_knl_darwin_virtgpu.cc`: the
   process-wide `dwv.queue_id`, `dwv.ring`, `dwv.submit_fence`; `darwin_submitqueue_new` makes none and only raises
   that one's priority). Every fence in `tu_knl_darwin.cc` is a bare 32-bit number of that one ring: a sync's
   (`vk_darwin_sync.fence`), a freed BO's (`dw.last_fence`, the retire list and the BO cache), the in-flight bound
   (`dw.inflight`), `darwin_wait_idle`, and `WaitFence` (`{dwv.ring, 0, fence}`). A wait on another submission's sync
   is not waited for on the CPU ("met by the ring itself"), which holds only with one ring. With N queues each of
   these becomes (queue, fence): a BO waits for the last fence of every queue, and a submission that waits on another
   queue's sync must wait for that fence before it is sent.
2. The fence number turnip keeps is the guest kernel driver's reply (`droidvm_virtgpu_execbuffer_reply.fence`), not
   the msm sequence number it sends. Read in the driver (`UniXNU-droidvm` `package/DroidVMVirtioGpu3D.cpp`): it
   numbers fences a ring (`nextFence[MaxRings]`, `completed[MaxRings]`, 64 rings; turnip opens its context with 64)
   and `WAIT_FENCE` takes the ring. No kernel change is needed; a fence is (ring, number).
3. On the host, drm2kgsl already makes a KGSL context for each `SUBMITQUEUE_NEW`, but the fences of one ring retire in
   order on one thread (`drm_timeline`, ring = msm priority + 1). Two queues at one priority would run interleaved in
   KGSL and still have the preview's fence retire behind the still jobs'. Each queue needs a ring of its own:
   `gpu-rings=2|3` (`DRM2KGSL_PRIORITIES`; the S25 Ultra's boots say `1 priorities`) and the queues at different msm
   priorities. With the class priorities on (`ONEIOS_GPU_PRIORITY`, the default) the msm priority then picks only
   the ring.
4. `tu_device.cc`: the graphics family's `queueCount` under a switch, and the note there on
   `nir_opt_acquire_release_barriers()`'s scope with several queues.
5. **The runtime has one `VkQueue` (the largest part).** The add-on's runtime is metal2vulkan-rt (pin `89fb4207`,
   `out/m2v-rt/src`), not the `624bab3` tree in `external/metal2vulkan` whose `queue_plan` deals a family's queues
   round robin. rt's `Device::create` takes the family's first queue for every Metal queue (`Queues { runtime,
   present }`, the second only for presenting; the same at upstream `development` d899f5bd2, 2026-12-09), one submit
   thread sends every command buffer in commit order, and its correctness rests on that one order: `fence.rs`
   ("the device's one queue order and the barriers already give" a fence's order), the uploads and copy-ins that go
   ahead of the next submission, the image layouts. A second queue in rt needs what the old runtime had in
   `tracker.rs` (which command buffers share a resource, and a wait on the other queue's timeline for those alone);
   without it every submission must wait for the other queue's earlier ones, which is today's order again. So more
   queues in turnip change nothing until rt has that.
Which Metal queue is the preview's: iOS says it itself. cameracaptured calls `setGPUPriority:4` on a queue 1.5 s
after the plug-in loads (zm153: `native-metal: setGPUPriority:4 (given to the driver for the process)`; a new queue
reports 1, background 3; backboardd asks 0). A guess, not seen: the queues it lowers are its still work and the others, the
preview's among them, stay at 1; only a process's first ask is logged, so a line a queue is needed to know. The frontend (`NBQueue setGPUPriority:`) logs only a process's first ask and gives
it to the driver for the whole process; a queue of its own needs the ask kept a queue. turnip's `emulate_second_queue` shares the first
queue's submit queue and does not help. This is a guest image
change and needs an A/B boot. It helps only where the preview and the still jobs use different Metal queues. Within
one KGSL ringbuffer, a job already running still runs to its end (cameracaptured's longest was 92 ms).

**A first step inside the one queue (2026-12-12; rt patch 0062, the bridge, the frontend; host-tested, built as
`out/metal-q1`, not booted).** It needs no second submit queue, costs no picture quality and no GPU work, and gives the
lines that say what the wait is made of. Three parts:
- *Each Metal queue's own priority.* A stage edit (`queue_priority_frontend_edits`, `oneios-ios` `metal.rs`) keeps each
  `NBQueue`'s last `setGPUPriority:` and `setBackgroundGPUPriority:`, logs every changed ask with the queue and its
  label (`native-metal: setGPUPriority:4 of queue 0x... (label), its ask before -1`; iOS's log, at most 64 lines a
  process; the process's first-ask line and the process-wide forward to turnip stay) and gives it to the rt bridge
  (`nmb_queue_set_gpu_priority`, weak). The bridge marks a queue asked 2 or more as lowered
  (`rt::CommandQueue::set_lowered`; a new queue reports 1, the render server asks 0).
- *Queues that yield (rt 0062).* With `DeviceOptions::queue_yield_run` (`METAL2VULKAN_QUEUE_YIELD_MS`; the boot word
  `oneios-camera-queue-yield=1` on the `galaxy-s25-ultra` host row, cameracaptured alone, 16 ms; `=N` for N ms,
  `=lowered` for the lowered queues alone, `=0` off) a queue yields while iOS lowered it or its expected GPU run is past
  the bound. A yielding queue's command buffers join no held group, each is its own submission, and one goes only
  while no yielding queue's submission is in flight. Before, each queue kept up to three submissions in flight and a
  held group took up to 16 command buffers, so a preview command buffer committed during a photograph waited behind all
  of them on the one `VkQueue`; now it waits behind one photograph job at most (the longest seen was 92 ms). The other
  queues are scheduled as before; a host wait (`waitUntilCompleted`) still sends a held group at once. It does not help
  where the preview and the photograph work share one Metal queue (the `GD` row's `q` and the per-queue lines say), and
  a job already on the GPU still runs to its end: the rest is the several-queues work above.
- *The `GD` row* (lasting, with the GT rows, every process with a bridge of rt 0062; `m2v_work_census` words 33 to
  44): `GD 0:41 1:160 2:22 3:4 4:0 ah 2310 q 6/1 y 14/9 g 3/8`: the 10 s's submissions by how many of the device's
  submissions were in flight as each went (none to four or more), `ah` the expected GPU runs of those in flight summed
  over the 10 s's submissions in ms, `q` the process's Metal queues / those lowered, `y` the yielding queues'
  submissions / their command buffers held behind one, `g` the submissions of several command buffers / the command
  buffers in them. It answers zm153's open question: a long fence beside many submissions at depths 2 to 4 and a high
  `ah` is several jobs in flight (what 0062 bounds); beside depths 0 and 1 it is one long job or another context's work.

Tests: rt `a_queue_yields_where_lowered_or_long_and_waits_for_the_other_yielding_queues` and, on a device (lavapipe,
`--cfg m2v_cpu_icd`, `METAL2VULKAN_TEST_UNVALIDATED=1`), `every_device_keeps_the_lowered_queues_to_one_submission_in_flight`;
the bridge's `queue_yield_run_reads_milliseconds_and_a_priority_of_2_lowers` and `abi_smoke`'s census words;
`oneios-ios` `the_frontend_edits_fit_the_pinned_frontend`; `onebridges` `test_hw_backend`. Phone proof (next boot, at
photographs): cameracaptured's `OneiOS rt switches: ... queue_yield_ms=16`; the per-queue `setGPUPriority:` lines in
iOS's log; `GD` rows with `q N/M` (M at least 1 if the guess above holds) and `y` above 0; xnuhost's `fences over 100
ms: xnu:cameracaptured ... behind its own queue's earlier work at most` near one job's length, not 261-306 ms; screen
gaps at a photograph under about 100 ms. Rollback: `oneios-tool phone conf set boot-args-add=oneios-camera-queue-yield=0`.
With an older xnuhost staged (no word on the row), `boot-args-add=oneios-camera-queue-yield=1` turns it on.

**zm157 (metal-q1, `oneios-camera-queue-yield=1`): not better, and why.** Screen gaps at the four photographs 205,
291, 477 and 354 ms; `xnu:cameracaptured 31 (max 473 ms, behind its own queue's earlier work at most 468 ms)` and `11
(max 495 ms, ... at most 426 ms)`. The `GD` rows answer the open question: `GD 0:297 1:17 2:8 3:3 4:41 ah 4905 q 12/1
y 19/3 g 9/28` and `0:294 1:25 2:9 3:2 4:30 ah 1543 q 12/1 y 8/0 g 16/48` beside `GT cb 417 gpu 851/92ms` and `GQ -
354/834`. cameracaptured holds 12 Metal queues and iOS lowered one; 30-41 submissions of a 10 s went with four or more
already in flight; the work is many short jobs (about 2.4 ms of GPU each) of many queues, none of them lowered and
few past 16 ms, so 0062 held 3 command buffers. The per-queue lines: the `setGPUPriority:4` queues are unlabelled (one
in cameracaptured), `com.apple.VideoToolbox.VTMetalTransferSession` and `com.apple.CoreImage` queues ask 1, and most
queues ask only `setBackgroundGPUPriority:2`. So the guess above was wrong: the photograph's work is not on the queue
iOS lowers, and no label or priority tells the preview's queue from the others.

**The bound on the submissions in flight (2026-12-12; rt patch 0063; host-tested, built as `out/metal-q2`, not
booted).** What makes the wait is that each queue keeps up to three submissions of its own in flight whatever the
others hold, and that a place goes to whoever committed first. Both are the runtime's, so the fix is there, with no
queue to identify. With `DeviceOptions::in_flight_bound` (`METAL2VULKAN_IN_FLIGHT_MAX`; the boot word
`oneios-camera-gpu-depth=2` on the `galaxy-s25-ultra` host row, cameracaptured alone; `=N` 1 to 16, `=0` off):
- at most N submissions of the process's queues together are in flight; the rest is held in the runtime (a held queue
  groups its command buffers, up to 16 ms of expected run a submission, as before);
- a place that frees goes to the queue with work ready whose share of the GPU queue begins first, counted in the
  expected GPU runs of what each queue sent (start-time fair queuing: `QueueInner::served`, `WorkState::served`,
  `capped`), the one committed first among equals. A queue that sends little, as the preview's, goes at the next
  completion, ahead of everything the busy queues committed before it. Where two go in one pass their commit order
  stays (`goes_before`).
The preview then waits behind N submissions, plus one turn of each other queue that was as idle as it, not behind the
whole backlog. Why 2 and not 1: with 1 the GPU idles between jobs for the completion's way back to the submit thread
(traps of about 70 us each) and every job of about 2 ms would pay it; with 2 the next job is already queued. A host
wait (`waitUntilCompleted`) and the teardown still send held work at once; work the bound holds with nothing in
flight goes (`stalled`, counted as `lift`). The photograph's own work is not slower on the GPU, only later behind the
preview; it is the same work. 0062 stays on beside it.

Why not the several-queues work now: with one submit queue the order is ours to choose, and choosing it costs one
patch; several KGSL queues would add only that a job already running can be preempted, and the longest job seen is 92
ms against gaps of 205-477 ms. If the boot shows the gaps near the longest job's length, that is what remains for it.

The `GB` row (lasting, only where not all zero; `m2v_work_census` words 45 and 46): `GB h 212 lift 0`, the command
buffers scheduled while the bound held them, and the times it was lifted. Tests: rt
`the_bound_gives_its_places_to_the_queues_served_least` and, on a device (lavapipe),
`every_device_keeps_its_queues_to_the_bound_and_serves_the_one_served_least`; the bridge's
`in_flight_bound_reads_a_count`, `abi_smoke`; `onebridges` `test_hw_backend`. Phone proof (at photographs):
cameracaptured's `OneiOS rt switches: ... in_flight_max=2`; `GD` with `3:` and `4:` at or near 0 (the depth counted is
before the submission, so `2:` is the most with a bound of 2); `GB h` above 0 with `lift 0`; xnuhost's `fences over
100 ms: xnu:cameracaptured` gone or near one job's length; screen gaps at a photograph under about 100 ms. Watch the
photograph's own time (shutter to saved) against zm157. Rollback: `oneios-tool phone conf set
boot-args-add=oneios-camera-gpu-depth=0`; with an older xnuhost staged, `boot-args-add=oneios-camera-gpu-depth=2`
turns it on.

**zm158 (metal-q2, the bound of 2): the bound held work and host waits sent it past (rt patch 0064, 2026-12-12;
host-tested, built as `out/metal-q3`, not booted).** Four normal photographs, the freeze unchanged: gaps 273-479 ms,
`xnu:cameracaptured 42 (max 483 ms, behind its own queue's earlier work at most 468 ms)`. cameracaptured's line says
`in_flight_max=2` and `GB h 39 lift 0`, yet `GD 0:289 1:32 2:9 3:4 4:57 ah 10649 q 12/1 y 39/22 g 19/53`. Checked:
- One runtime device a process (the frontend makes one; one `OneiOS rt switches:` line of cameracaptured), and the
  `GD` row is that device's, so it is not several devices each with a bound of its own.
- The depth is the runtime's own count of its submissions not yet seen complete; the host adds nothing to it.
- What goes past: in the runtime a host wait to come for a command buffer (`Work::send`, from `waitUntilCompleted`
  and `waitUntilScheduled`) sent its group at once, whatever was in flight; 0063 kept that. The same window's `GW`
  row: `wc 4000 ws 185`, 4 s of the process's threads inside waitUntilCompleted in the 10 s against 688 ms in a
  preview-only window. The photograph's work is committed and waited for at once, by several threads on several
  queues, so nearly all of it went past the bound. Read from the code and the `GW` row; no counter said it (0064 adds
  one).
0064: with the bound, a group a host waits for goes once the bound leaves its queue a place (the wait lasts until the
work is done either way; the places free as submissions in flight complete, which no waiting thread holds up). A wait
made on the completion thread, which sees no completion while it waits, still sends its group at once, and so does
the teardown. Without the bound nothing changes. The `GB` row gains `past`: the submissions that still went with no
place (expected near 0). Test, on a device: `every_device_holds_a_host_wait_to_the_bound`; `abi_smoke` also run with
`METAL2VULKAN_IN_FLIGHT_MAX=2 METAL2VULKAN_QUEUE_YIELD_MS=16`. Phone proof: `GD` with `3:` and `4:` near 0 at a
photograph, `GB h N lift 0 past` near 0, the fence line and the gaps as above. To watch: the photograph's time from
shutter to saved (its jobs now take turns with the preview's), and `lift` (a wait the bound held with nothing in
flight). assetsd shows the same line at a photograph (`xnu:assetsd 5 (max 438 ms ...)`); the word is cameracaptured's
alone. If the gaps then sit near one job's length (92 ms the longest), what remains is a running job that cannot be
interrupted: the several-queues work above.

**zm159 (metal-q3, the bound with host waits inside it): a regression; both words off the host row; rt patch 0065
(2026-12-12; host-tested, built as `out/metal-q4`, not booted).** One photograph of four presses, then `frame: 10 s:
66 guest frames (6.5/s)` while the camera gave 30 fps, and no `fences over 100 ms` line: nothing waited on the GPU.
cameracaptured's rows of that 10 s: `GB h 2 lift 0 past 0`, `GD 0:69 1:12 2:0 3:0 4:0`, `GW ... wc 209 ws 234`, 81
submissions against 395 in zm158's photograph window. So two command buffers were held and the whole process stood
still: a wait on itself, not a queue. The cause, read from the code (the phone's lines fit it, none names it): 0063's
bound counted a submission as in flight until the completion thread *saw* it complete, and that thread sees nothing
while it runs a handler; 0064 then held a host's wait to that count. A completion handler that waits for a thread
which itself waits for a held command buffer (`waitUntilScheduled`, which the submit thread answers, not the
completion thread) never returns, because the place the command buffer waits for frees only when the completion
thread looks again. Before 0064 the wait sent the command buffer at once. 0064's own device test asserted exactly
that hold with a handler parked; it tested the stall in.
- `oneios-camera-gpu-depth=2` and `oneios-camera-queue-yield=1` are off the `galaxy-s25-ultra` row again (commit
  bde48cf6); both are opt-in boot words. **Do not use `oneios-camera-gpu-depth` with `out/metal-q3`.**
- 0065: the bound counts by the GPU's own progress. The fence-waiter thread (rt 0054, `oneios-gpu-fence-waiter=1`, on
  the `galaxy-s25-ultra` row), which waits on the GPU alone and runs no handler, records each progress value it saw
  reached (`Done::reached`) and wakes the submit thread where the bound holds work (`Work::reached`). What the bound
  holds, a waited command buffer included, goes as soon as the GPU ends a submission in flight, whatever the
  completion thread is in: it is held no longer than those submissions run. Without the fence-waiter thread the count
  is the completion thread's, as in 0063, and a host's wait sends its group at once, as before 0064.
- Tests, on a device (lavapipe): `every_device_sends_a_host_wait_as_the_gpu_frees_a_place_of_the_bound` (a completed
  handler parked, the waited command buffer scheduled all the same, within the bound; with 0064 alone it stays held
  until the handler returns) and `every_device_sends_a_host_wait_at_once_under_the_bound_without_a_fence_waiter`;
  `abi_smoke` also with `METAL2VULKAN_FENCE_WAITER=1 METAL2VULKAN_IN_FLIGHT_MAX=2 METAL2VULKAN_QUEUE_YIELD_MS=16`.
- For an A/B boot only (`boot-args-add="oneios-camera-queue-yield=1 oneios-camera-gpu-depth=2"` with `out/metal-q4`):
  first that four presses give four photographs and `frame:` stays near 30-45/s; then the lines of the section above
  (`GD` `3:`/`4:` near 0, `GB ... lift 0 past` near 0, the fence line, the gaps). If photographs stall again, or the
  gaps stay, the bound is not the way and the several-queues work (preemption on the host's rings, nothing held in
  the runtime) is.

**zm161 (metal-q4, 0065, both words, the fence waiter on): the same stall; the bound is given up (2026-12-12).** Four
presses 4.3 s apart, one photograph (its four stills at 32447.46-32448.30), then `frame: 10 s: 77 guest frames (7.6/s)`
and 24.1/s only from 32478; no `fences over 100 ms` line. cameracaptured: `GW cpu 0 sub 38 sy 4 tx 535 wc 285 ws 630`,
`GB h 2 lift 0 past 0`, `GD 0:65 1:9 2:5 3:0 4:0 ah 93`. So 0065 did not remove the stall, and the cause written above
(a completion handler waiting on a held command buffer) is not it, or not all of it. What the rows do say: the process
was slow, not dead (it drew 7 frames a second and came back), and `GB h` counts only command buffers that signal an
event and were held for room (`hold()`), two of them. Not found: which wait kept them. A guess, not shown: a place of
the bound given to a queue whose head waits for an event that a held queue's command buffer signals. Whatever it is,
two boots stalled the Camera with work held in the runtime, so `oneios-camera-gpu-depth` stays off every row and is
**not to be used with `out/metal-q3` or `out/metal-q4`**; rt 0063 to 0065 stay in the series, off without the word.
What zm158's rows add about the freeze itself (the bound off in effect): in a still preview cameracaptured commits
about 30 command buffers a second on unlabelled queues, each sent with nothing in flight (`GD 0:293 1:1`, `GQ -
291/92`: 0.3 ms of GPU each) and each waited for (`wc 688`); in a 10 s with four photographs it has 1788 ms of GPU work
(`GT cb 520 gpu 1788/92ms`, `GQ - 416/1744`), about 450 ms a photograph, queued four and more deep. The preview's
0.3 ms job waits behind that on the process's one KGSL queue. The next step is the several-queues work: nothing held
in the runtime, the backlog on a KGSL queue the preview's queue runs ahead of.

**The lane census (2026-12-12; rt patch 0066, the `GN` row; host-tested, built as `out/metal-q5`, not booted).** The
plan for two GPU queues a process ("lanes"), nothing held in the runtime: the long work goes to a second, lower
`VkQueue` with a KGSL queue and a fence ring of its own (turnip, `gpu-rings=2`), and the first lane, where the preview
stays with everything the runtime's one order serves today (IOSurface copies, events, fences, presents), runs ahead of
it. A submission may go low only where its Metal queue is bulk (a command buffer of it expected to run 1 ms or longer,
or none retired yet), it is plain (none of those order-bound things), and none of the textures and buffers it keeps
is in use by a first-lane submission in flight; one that depends on work in flight on one lane goes to that lane, so
the queue's own order is the dependency and nothing waits in the runtime. Whether that pays depends on how much of a
photograph's 450 ms is plain bulk work, and on whether the preview's command buffers would use what low work in flight
wrote. 0066 counts exactly that and changes no behaviour: every submission goes to the one queue as before. The row,
with the GT rows (every process with a bridge of rt 0066, `m2v_work_census` words 48 to 63):
`GN n 420/1790 b 130/1500 lo 96/1320 led 12/90 k 3 np 31 e5 c20 p0 o9 x 14/2`
- `n` the 10 s's submissions / their expected GPU runs summed, ms (a run not known counts 0); `b` those of bulk queues.
- `lo` those that would go to the low lane; `led` of them those led by uploads the process owed, which would stay on
  the first lane and may keep what reads them there: the low share lies between `lo` less `led` and `lo`.
- `k` bulk plain ones kept on the first lane by an object in use there; `np` bulk ones not plain, and why: `e` an event
  wait or signal, `c` a copy between a buffer and a texture over it (an IOSurface) or a copy-in, `p` a present, `o` a
  fence, a heap's block or aliased placements.
- `x` first-lane submissions that would wait for low work in flight / those of them of queues not bulk. The second
  number is the preview's kind: each is a command buffer the split would still leave behind the photograph.
What to read at a photograph: the split pays where `lo`'s ms is most of `n`'s and `x`'s second number is near 0. If
`np` holds most of the ms, its letters say which mechanism the low lane would have to carry. Not seen by the census, so
`lo` is an upper bound: two objects whose bytes alias in a heap count as two, and the uploads above.

**zm162 (2026-12-12, `out/metal-q5`): the long work cannot move; the plan turns to a fast lane for the short work (rt
patch 0067, the `GU` row, `turnip-darwin-fast-queue.patch`; host-tested, not booted).** Four photographs, all taken,
the freeze as before (`xnu:cameracaptured 45 (max 508 ms, behind its own queue's earlier work at most 468 ms)`).
cameracaptured's `GN` rows: idle preview `n 266/428 b 49/368 lo 21/245 led 20/245 k 5 np 23 e0 c23 p0`; the
photographs' two 10 s `n 330/366 b 44/281 lo 4/20 led 0/0 k 4 np 36 e0 c25 p0 o17` and `n 364/1465 b 88/1383 lo 10/403
led 0/0 k 8 np 70 e0 c46 p0 o` (the rows were cut at the row buffer's 63 characters, so `x` and part of `o` are lost;
the row is now two rows). Of the photograph's 1383 ms of bulk work at most 403 ms (28 %) is plain: 46 of 88 bulk
submissions carry copies between buffers and textures over them (IOSurfaces) or copy-ins, the rest fences and heaps.
A low lane would have to carry all of that, with every order those mechanisms have today, to move the work. It is not
built.

The work that is small is the preview: 364 - 88 = 276 submissions of 82 ms in that 10 s. So the split is turned over:
the process's queue stays as it is with all the long work, and a second, **higher** queue (the fast lane) takes only
short submissions that depend on nothing in flight on the first: their Metal queue's command buffers known to run
under 1 ms, plain, none of their textures and buffers last used by a first-lane submission still in flight. Anything
else goes to the first lane as today (the queue's order is the dependency), and a first-lane submission that uses what
fast work in flight used waits for the fast lane's fence, which is short work running ahead. Nothing is held in the
runtime. On the host the fast queue is a submit queue above the process's lowest priority: with `gpu-rings=2` it has a
fence ring of its own, and drm2kgsl's patch 0016 runs it at the render server's KGSL priority (4 with
`gpu-kgsl-ui-rb=1` or `2`), a ringbuffer that preempts the default one (8) where the photograph's work is.

- **0066's census did not count kinds for short submissions**, so zm162 does not say how many of the 276 are plain.
  rt patch 0067 counts it (`crate::lane::Fasts`, `Metrics::lane_fast`, the bridge's work census words 64 to 79), two
  rows: `GU f F/ms led N k K/ms np P/ms` and `GU eE cC pP oO x X`. `f` would go fast (`led`: of them, led by uploads
  the process owed); `k` short and plain but kept on the first lane by an object in use there; `np` short and not
  plain, by kind as in `GN`; `x` first-lane submissions that would wait for fast work. `f + k + np` is `n` less `b`.
  The fast lane pays where `f` is most of them during a photograph; a large `np c` means the preview's own copies
  (IOSurface-backed textures) have to be carried by the fast lane, keyed by the bytes they reach. No behaviour change.
- **Turnip (`userland/metal/turnip-darwin-fast-queue.patch`, last in `MESA_PATCHES`).** With `TU_DARWIN_FAST_QUEUE=1`
  in the process's environment and a host of two priorities or more, the graphics queue family reports one more queue,
  its last; a device made with it gets a second host submit queue one msm priority above the first, on that priority's
  fence ring. Its fences carry bit 31, so a fence names its ring; the fences in flight, the last fence a freed BO waits
  for and the idle wait are kept for each queue; a wait on the other queue's fence is made on the CPU before the
  submission is sent, with the submit lock released. Without the switch, with `gpu-rings=1`, or on the non-virtio
  transport no queue is added and nothing changes. The boot word `oneios-camera-gpu-fast-lane=1` sets it, with the
  runtime's routing (rt 0060, below).
- **The host path, read in the code:** `gpu-rings=N` (`runtime/xnuhost/src/config.rs`, 1 to 3, default 1) becomes
  `DRM2KGSL_PRIORITIES` (`session/board.rs`); `kgsl_queue_priority` (`gpu3d_kgsl/policy.rs`, drm2kgsl patch 0016)
  gives a queue whose msm priority is above the lowest the front application's KGSL priority, any other its class's.
  Its line: `drm2kgsl: queue N of xnu:cameracaptured: ..., KGSL priority 4 (the guest's queue priority 0 of 2)`. No
  host change is needed; `gpu-rings=2` is set in the phone's config for the boot that tests the routing, and stays off
  every host row until an A/B boot.
- **zm164 (`out/metal-q6`), the `GU` rows:** idle preview `GU f 0/0 led 0 k 0/0 np 267/66`, a photograph's 10 s
  `GU f 2/1 led 1 k 0/0 np 300/75` with `GU e0 c298 p0 o2 x 1`. Every preview submission carries a copy between a
  buffer and a texture over it (its IOSurfaces), so a lane for plain work alone would take none of them: the fast lane
  has to carry the batch's own copies, keyed by the bytes they reach.

**The fast lane (2026-12-12; rt patch 0060, the `GX` rows, `oneios-camera-gpu-fast-lane=1` with `gpu-rings=2`;
host-tested, built as `out/metal-q7`, not booted).** The routing itself. Opt-in, on no host row, cameracaptured alone.
- **What goes fast.** A whole batch (every command buffer of a commit, never part of one) of a Metal queue whose
  command buffers are known to run under 1 ms, the batch's expected runs summed 4 ms at most (`lane::FAST_RUN`), with
  no event wait or signal, no fence, no heap block or placed resource, no present, no Managed copy, on a device whose
  Shared memory is host-coherent (the copies between a buffer and the texture over it are then in place and travel with
  the batch). Decided as the batch closes, before it has a progress value, so nothing waits for the decision.
- **Hazards are bytes, not objects.** Each batch's accesses are kept by what they reach: an image the runtime owns
  (`Key::Image`), or a span of a memory block (`Key::Span`: a buffer, an import, a texture in place over an
  IOSurface, a copy's Managed image with the span it copies). Two textures over one IOSurface are one span. Reads and
  writes are kept apart, so two readers of one camera frame do not hold each other; a write against anything, or a
  read against a write, in flight on the other lane keeps the batch on the first lane (`GX k o`). A use the runtime
  cannot name (an unbound argument, an address outside the batch's resources) makes the batch reach everything
  (`GX np s`). A later batch of a Metal queue with a first-lane submission in flight stays on the first lane
  (`GX k q`): a queue's command buffers complete in its order.
- **Nothing is held.** A batch that may not go fast goes to the first queue at once, as before. A first-lane
  submission that uses what fast work in flight used carries a wait on the fast timeline in its `vkQueueSubmit2`
  (`GX x N/us`): the submission is sent, the GPU orders it. Uploads the process owed that lead a first-lane batch go
  ahead alone as a fast submission where nothing on the first lane uses their bytes (`GX up`), so a preview batch's
  uploads do not pin it behind the photograph.
- **Two timelines.** The fast lane has a progress timeline, a fence-waiter thread (`m2v-fence-fast`) and an in-flight
  list of its own. The completion thread retires a fast submission as its value is reached, ahead of first-lane work
  in flight (`GX a`), and its handlers run then; `completed` stays the ordered prefix of both lanes, and
  `wait_progress` (a host's `waitUntilCompleted`) waits on both. A fast submission of a device with sparse imports
  waits for the last bind.
- **The driver.** `FastLane::Queue` takes the family's last queue (Turnip's fast queue with `TU_DARWIN_FAST_QUEUE=1`);
  with three queues the second stays the presenting one. The lane is off (state 1, `GX lane asked, not made`) where
  the driver gives one queue, with `METAL2VULKAN_IN_FLIGHT_MAX` or `METAL2VULKAN_QUEUE_YIELD_MS`, or where Shared
  memory is not host-coherent. The boot word sets both switches or neither: Turnip's second queue without the
  runtime's lane would become the runtime's presenting queue.
- **The rows** (`m2v_work_census` words 80 to 96, only with the lane made): `GX lane on` once, then with the `GT` rows
  `GX f 262/71 led 4 a 240 up 9 x 31/420` and `GX k o3 q2 u1 np 9 e0 m0 p0 o2 s7`: `f` sent fast / their expected ms,
  `led` of them with uploads, `a` retired ahead of first-queue work in flight, `up` first-queue submissions whose
  uploads went ahead fast, `x` first-queue submissions that waited for the fast timeline / the microseconds of their
  submit calls; `k` short ones kept by `o` bytes in use, `q` their queue's order, `u` their uploads; `np` short ones
  that need the first queue's order: `e` event, `m` Managed copy, `p` present, `o` fence, heap or placed resource, `s`
  shape.
- **Tests (host):** `lane::tests` (routing, spans, read/write, the prefix and wait targets); three lavapipe device
  tests, one a process, with `FastLane::Shared` (both lanes on the one `VkQueue`, the first lane's progress signals
  given by the test): a fast submission retired ahead of first-lane work in flight and the ordered prefix;
  a first-lane submission ordered after fast work not known complete (the cross wait), `wait_progress` over both, the
  uploads led ahead; a read of bytes another texture over the same memory writes kept on the first lane. The whole
  device suite (607 tests, one a process, 8 at a time, lavapipe of LLVM 20.1.2, `METAL2VULKAN_LLVM_AS` an LLVM 22
  `llvm-as`: the laptop's LLVM 18 cannot read 256 tests' fixtures) with and without 0060: 561 pass with it, the three
  new ones among them, and 46 fail, each of which fails without it too (35 `timed out waiting for llvmpipe` in the
  held-group, fence and Managed tests, 11 of lavapipe's pipeline-cache blobs, capacity fills and headless present;
  without 0060 the same 46 and, under that load, `every_device_carries_each_form_of_surface`, which passes alone); with
  LLVM 18's `llvm-as` 291 fail on both, the same tests. rt's unit tests (265), the bridge's (33) and `abi_smoke` twice:
  with no lane (the lane's words 0, state 0) and with `METAL2VULKAN_FAST_LANE=1` on lavapipe's one queue (state 1,
  nothing sent by a lane not made). The logs: `out/m2v-rt-q7-tests/`, `out/m2v-rt-q7-check.log`.
  **Not tested off the phone:** two real queues (lavapipe has one), Turnip's
  cross-queue wait, the KGSL priorities.
- **The boot:** `out/metal-q7` (`NativeAdrenoMetal.gpuaddon` sha256
  `b2408d7f9aa0be81e2afd1d06417c7f87b2785a6233d9aacccd476200188163d`;
  CDHashes `0bb4872d25771dd7901d9f98759d6bed552511af` NativeAdrenoMetal, `6a0a06d45ac6be22456b7de1ae5171998b533778`
  libvulkan_freedreno.dylib, the same Turnip as `out/metal-q6`, built with `turnip-darwin-fast-queue.patch`),
  `boot-args-add=oneios-camera-gpu-fast-lane=1` and `gpu-rings=2` in the phone's config.
  Proof: `fast_lane=1|1` on cameracaptured's `OneiOS rt switches:` line; Turnip's `dwv: fast submit queue: status 0x0
  ...`; xnuhost's `drm2kgsl: queue N of xnu:cameracaptured: ..., KGSL priority 4 (the guest's queue priority 0 of 2)`;
  `GX lane on`; at a photograph `GX f` near the short submissions with `a` near `f`, `k` and `np` small, and the
  frame gaps (`xnu:cameracaptured ... behind its own queue's earlier work`) gone. Rollback: take the word out
  (`gpu-rings` may stay). With `gpu-rings=2` a process that asks a HIGH queue priority gets ring 1 whatever the word.
- **What it does not move, by design:** a host's flush of uploads alone stays on the first lane; a regular texture
  with an image of its own counts as written by any batch that renders or copies to it and read otherwise; an
  upload's block counts whole. The `GX k` and `np` letters say which of these a boot meets.

**The host's side of several queues (2026-12-12; host-tested, not booted).** Each guest `SUBMITQUEUE_NEW` already gets a
KGSL draw context of its own, so a guest with several queues gets several KGSL queues. In zm152 and zm153 every process
shows two contexts with the same queue id (cameracaptured's 18 and 19: `queue 6` at 21512.026 and .035). KGSL reuses a
freed id, so that is one queue closed and another made, not two queues shared. The guest transport
(`tu_knl_darwin_virtgpu.cc`, `dwv`) makes one submit queue a process and replaces it when a Vulkan queue asks a higher
priority or a deadline. It rides one fence ring, and its fences are one increasing sequence. So there is no host-only
split: the host cannot tell the preview's submissions from the stills', and the guest waits for its fences in order. Two
host pieces make the guest change work. **`gpu-rings=N`** (1-3, default 1) offers the guest N submit-queue priorities,
each its own fence ring (`DRM2KGSL_PRIORITIES`), so queues of different priorities do not wait for each other's fences.
**Patch 0016** (`og_kgsl_queue_priority`): a queue asking above its process's default priority runs at the render
server's KGSL priority (the front app's until 2026-12-13; the same 4 with `gpu-kgsl-ui-rb=1`). With `gpu-kgsl-ui-rb=1` or `2` that is 4, so cameracaptured's preview queue preempts its still jobs at 8. The
render server's stays 4, and none takes the first ringbuffer. With one ring nothing changes. The default stays 1: with
today's guest, the render server asks HIGH (`oneios-queue-priority=1`) and would move to another ring, which needs an A/B
boot. The guest side is to put the preview on its own queue at `VK_QUEUE_GLOBAL_PRIORITY_HIGH` (msm priority 1 of 3).
Proof: `drm2kgsl: queue N of xnu:cameracaptured: default, KGSL priority 4 (the guest's queue priority 1 of 3)` beside a
queue at `KGSL priority 8 (... 2 of 3)`, and in the fences line `behind its own queue's earlier work` well under 100 ms.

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

**The room is the process's GPU heap; the camera daemon's on the S25 Ultra (2026-12-10; booted zm40-zm42).** Booted
(`out/session-logs/zm40`-`zm42`): the open line read `a process's GPU address room (its GPU heap's bound) 12 GiB for
xnu:backboardd,xnu:cameracaptured, 2 GiB for any other`; cameracaptured went past 2 GiB (`oneios-gpu-clients:
cameracaptured 2155+715` and `2343+642 MiB`) with no `vkAllocateMemory failed` and no `turnip: GPU memory refused` in
the three boots. The next limit is the guest's RAM (the blobs are its pages): jetsam closed the Camera
(`vm-pageshortage`, `memorystatus available 148 MiB`), which the camera plug-in has to fit. The
guest's Turnip takes the room as its one memory heap's bound: `tu_get_system_heap_size` is the smaller of 3/4 of the
guest's RAM (`hw.memsize` 5556 MiB: 4167 MiB) and `va_size` (`MSM_PARAM_VA_SIZE`, this room), and `tu_add_to_heap` /
`tu_AllocateMemory` refuse every allocation past it, an IOSurface's import (`VK_EXT_external_memory_host`) included.
A client's heap was therefore 2 GiB. zm38/zm39: taking a photo, cameracaptured's Photonic engine (Smart HDR) grew to
`oneios-gpu-clients: cameracaptured 1443+600 MiB` (zm38) and `1425+584 MiB` (zm39), 2 GiB, and from then on every
allocation failed: `native-metal: texture over surface refused: ycbcr texture over a surface: vkAllocateMemory failed`,
`surface import refused: no-copy buffer: vkAllocateMemory failed`, zm38's `newBufferWithIOSurface: the import of surface
9 (18301312 bytes) refused` and `small buffer slab: vkAllocateMemory failed`; UB's `_outputAsMTLBuffer` assert, the photo
-12780. Nothing else refused: the host made every blob (`gpu: 10 s: ... refused 0`), the guest kernel's blob path
logged nothing, and Turnip's own `darwin: no GPU address range` note never came (the heap check is first). On the
galaxy-s25-ultra host row xnuhost now sets `DRM2KGSL_VA_RENDER_NAMES=xnu:backboardd,xnu:cameracaptured` before the first
context (`gpu3d_kgsl::set_va_rooms`, from `session/board.rs`; an environment that already sets it keeps its own), so
the camera daemon's two contexts get the render server's 12 GiB and its heap is the RAM share (about 4 GiB): 48 of the
phone's 192 GiB for the two daemons, 72 client contexts (36 processes) left. Other phones keep drm2kgsl's default (the
S24 Ultra unbooted with it). Rollback: the previous runtime's `xnuhost`. The open's line now names the rooms:
`gpu: drm2kgsl on /dev/kgsl-3d0: ... a process's GPU address room (its GPU heap's bound) 12 GiB for
xnu:backboardd,xnu:cameracaptured, 2 GiB for any other`. A refusal for the heap's size is now in iOS's log
(`userland/metal/turnip-heap-refusal-note.patch`, the first four of a process, then every 64th): `turnip: GPU memory
refused (N so far): H MiB held + A MiB asked > the heap's S MiB, this process's GPU address room (GPU address room R
MiB; RAM share M MiB of T MiB)`, or `the RAM share` when that is the smaller bound. Host tests: `va_room_tests` and
`gpu3d_kgsl::tests` (17 passed). Proof lines for the next boot: the open's line above; a photo with
`oneios-gpu-clients: cameracaptured` past 2048 MiB and no `vkAllocateMemory failed` from cameracaptured; no `turnip: GPU
memory refused` from cameracaptured (one there names the RAM share, about 4167 MiB, as the next bound).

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
code. Booted 2026-12-13 (gem2 with it, gem3 without, docs/booter.md protect-defer): neutral within one run's noise; stays off. With `gpu-frame-offload=1` and opt-in `gpu-flush-yield=1` (default `0`), `work_blob_flush`
drops `fast_waiting` via an RAII guard while its off-core display copy/post runs (and reclaims it before locking `core`
again), so `slow_worker` can execute queued app `SUBMIT_3D` and `CREATE_BLOB` commands concurrently during the 1-4 ms
display transfer instead of waiting on `slow_cv`.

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

**BOs above 128 MiB, made of pieces (`userland/metal/turnip-darwin-virtgpu-large-bo.patch`, 2026-12-10; built, not
booted).** One guest blob holds at most 65532 pages, so Turnip's Darwin virtio-gpu backend (`tu_knl_darwin_virtgpu.cc`,
"dwv") refused any `BoAlloc` above `1 << NativeAdrenoAbiMaxBoBytesShift` (256 MiB) with `kIOReturnBadArgument`.
On iOS 27, cameracaptured's FigMetalAllocator makes one 260 MiB shared heap for the still-image graph. ph10 logged
`cameracaptured ... dwv: method 2 (in 16, out 8) failed: 0xFFFFFFFFE00002C2`, followed by FigMetalAllocator failures.

How it works now:
- A `BoAlloc` above 128 MiB gets zero-filled pages of the process's own (`vm_allocate`, tagged IOAccelerator).
- `BoMap` makes one user blob and one `GEM_NEW` per 128 MiB of those pages, at consecutive GPU addresses. This is the
  path `BoImport` (`VK_EXT_external_memory_host`) already took, once per piece.
- The CPU view (`dwv_map`) is the allocation itself.
- A submission's command buffer names the piece that holds it (`dwv_piece_at`).
- `BoFree` closes every piece, then returns the pages.
- A `BoImport` above 128 MiB is made of pieces the same way. BOs up to 128 MiB are unchanged (one kernel blob).
- `Query` reports 4 GiB, Turnip's `maxMemoryAllocationSize` (0xFFFFFFFF).

The pages of such a BO count in the process's own footprint, as a `BoImport`'s do.

Proof lines for the next boot:
- no `dwv: method 2 ... 0xFFFFFFFFE00002C2` from cameracaptured;
- no FigMetalAllocator failure after it;
- no `dwv: a BO of ... in N pieces could not be made` and no `dwv: submit refused ... pieces N`.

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
- Lasting log lines: `gpu: kgsl-svm: context N (name): blob R at 0x.. + K KiB has no GPU memory (E); its submits are
  refused until the guest drops it`, `gpu: kgsl-svm: context N (name): submit K refused: ...` (the 1st and every 100th),
  `gpu: kgsl-svm: host MemAvailable X MiB: a K KiB GPU buffer refused ...`, `gpu: kgsl-svm: context N: timestamp T
  of draw context D not retired ...; B buffers (M MiB) stay mapped`, and the 10 s line now ends with `kgsl M MiB held;
  unbacked BOs U, submits refused R, not retired W (Q MiB kept mapped), buffers refused for host memory F`.
Host tests: `a_blob_the_host_cannot_back_keeps_the_context_off_the_gpu`,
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

### 2.5 One frame end to end, and the way to 120 fps (fix-fps-scheduler-migration, 2026-11-23)

At 120 Hz a frame has 8.3 ms. The numbers below are from the phone's boot of 2026-11-23 03:28 (main `b99dcfe` with
SM-S928W, kernel `988c2a7b`: hosted 0084-0089, 0085's spill active), xnuhost's own lines, unless another source is
named. "Active" is the 10 s periods with page switches (30023-30047 in that log), "still" the clock-only periods
after them (about 100 frames in 10 s).

| Step of a frame | Line | Still | Active |
|---|---|---|---|
| frame interval of the render server | `gpu: 10 s level: ... frame interval` | 95-99 ms (only the clock) | 13.7-23.4 ms (43-73 fps) |
| GPU time of a frame at the top clock | `gpu: 10 s level: ... GPU time at the top` | 1.4-1.7 ms | 2.3-8.2 ms |
| the render server's fence, submit -> retired | `gpu: 10 s host: backboardd fences` | 1.6 ms (max 2-4 ms) | 7.6-11.9 ms (max 34-90 ms) |
| metal2vulkan's submit call in drm2kgsl | `... submit calls mean` | 49-51 us | 23-48 us |
| the display helper's answer to a frame | `display: 10 s: ... (posted to in the layer: mean` (since 2026-11-23 `(its answer: mean`) | 5.1-5.2 ms | 8.2-9.1 ms (max 30-40 ms) |
| the same, split (an older helper, 2026-11-22 `kbd-debug/display-s3.log`, still screen) | `oneios-display: 10 s: ...` | guest pages read 5.5 ms, buffer wait 4.1 ms, copy 0.2 ms | not logged |
| the render server's own CPU | `oneios-top: backboardd` (30 s) | 28% | 158%, 98,068 vm_faults (4.1 s in vm_fault), 158,612 own unmaps |
| the host | `thermal: 30 s` | 567% of 800 | 711% of 800, SoC 95 C ("heavy" for 85 s) |

The boot before (kernel `81b85dd4`, 0085 not active) had the same GPU figures (fences 5.9-13.4 ms active, 1.6 ms
still) and active frame intervals of 15-35 ms; the GPU is not where the newest boot lost time. What the frame waits
for, in order:

1. **The display helper's answer (fixed here).** The guest's display driver posts its next frame only after xnuhost
   answers its flush (`DroidVMVirtioGpuDisplay.cpp`), and xnuhost answers when the helper says `done`. Until this
   change the helper said it after `ANativeWindow_lock` (which waits for a free buffer, to the panel's vsync when the
   queue is full), the fill and the post, though the frame was in the helper's own snapshot before all three. The helper
   now answers as soon as a changed frame is in its snapshot (`runtime/display/src/jni.rs`, the C's `jni.c` then; `runtime/display/README.md`,
   "Frames"). What it removes from the guest's path: the buffer wait (4.1 ms mean in the 2026-11-22 log) and the fill.
   What stays: the read of the guest's pages into the snapshot (5.5 ms then). Phone lines that prove it: xnuhost's
   `display: 10 s: ... (its answer: mean X ms ...)` against the 5.1-9.1 ms above, and the helper's `oneios-display:
   10 s: ... guest pages read ... buffer wait ...` (`phone pull-log` or `control/display.log`): the answer should be
   about the read.
2. **The read itself: a CPU copy of up to 18 MB a frame** (1440x3120x4; the helper hashes each tile and copies the
   changed ones). 5.5 ms of one core for a still screen, more when the host is busy (8-9 ms active above, with every
   core taken). The fix is not a faster copy but none: a GPU copy into the layer's buffer (KGSL can import both the
   compositor's surface, a udmabuf of guest pages it has already, and the gralloc buffer, a dma-buf), or a scanout
   of the guest's surface itself. Not done; it needs the gralloc buffer's dma-buf on xnuhost's side (the helper is
   another process: the fd over `display.sock`) and a KGSL blit of drm2kgsl's. [guess: a blit of 18 MB at the GPU's
   bandwidth is well under 1 ms.]
3. **The fence path under load.** Active, the render server's fences took 7.6-11.9 ms from submission to retirement
   for 2.3-8.2 ms of GPU time: the rest is other contexts' work ahead on the GPU and the host's way back (KGSL's
   timestamp wake, drm2kgsl's fence thread, the guest's interrupt, backboardd's wake), on a host with every core busy.
   Next: split the line into queue wait, GPU run and the way back (a lasting part of `gpu: 10 s host`), then act on
   the largest.
4. **The render server's faults.** 98,068 vm_faults (4,114 ms in vm_fault) and 158,612 unmaps of its own in the 30 s
   in which it drew 767 frames (167 + 279 + 321 in the `gpu: 10 s level` lines): about 128 faults, 207 unmaps and 5.4
   ms of fault time per frame, spread over its threads (how much of it is on the render thread's path is not known).
   This is the largest CPU cost per frame in these lines. Next: find which mappings it makes and drops per frame
   (`oneios-tool log stacks`, the 0080 `oneios-top` line; an IOSurface mapped and unmapped per frame is a guess) and keep
   them mapped.
   **Read from the same session's `oneios-top` lines (2026-11-23, build laptop; not a fix yet).** The guess of a
   per-frame IOSurface map is not what the lines show. backboardd's top calls in that 30 s: `-47` (mach_msg2) 41,409,
   `478` (bsdthread_ctl) 37,218, **`75` (madvise) 32,255**, `-18` (mach_port_deallocate) 20,313; no mach_vm_map or
   munmap among the six. Idle (17-18% CPU) it is 7,380 madvise calls, 16,363 faults and 32,782 own unmaps per 30 s.
   The faults follow the madvise calls at about 0.5 per own unmap, and the kernel's `oneios-perf` rows count nearly
   every vm_fault as `refilled` (a page that was there before). That fits libmalloc giving back freed pages with
   `madvise(MADV_FREE_REUSABLE)` [guess: the advice is not logged]. XNU then clears the pages' referenced and modified
   bits (`deactivate_pages_in_object`, `DEACTIVATE_KILL`: `pmap_clear_refmod_options`). On an iPhone that costs one
   cheap access-flag fault at the next touch. In the hosted pmap, clearing the bits flushes the host mapping
   (`task_unmap`, counted as "own unmaps"), so the next touch is a full fault of 30-40 us. What is left to do: (a) a
   lasting count of madvise by advice in the `oneios-top` line, to prove the guess; (b) in the hosted pmap, a clear of
   the referenced bit alone that keeps the host mapping (the page counts as referenced: only the pageout's LRU order
   loses precision), and a clear of the modified bit that write-protects the host page instead of unmapping it, so
   reads after the madvise do not fault. The modified bit must stay exact: a clean internal page with no compressor
   copy is freed by the pageout, so a write that leaves no fault would lose data.
   **Hosted 0101 (fix/unmap-fanout, 2026-11-24) does part of (b).** The clear still unmaps (the referenced bit stays
   exact), but the touch after it no longer takes the full fault: the fill path sees an entry that waits for its
   reference or modified fault, takes it there (`arm_fast_fault`) and maps the page at once (`oneios-fill-fast-fault`), and
   setting the bit again unmaps nothing (`oneios-upgrade-flush`). Its `oneios-perf:   0101:` lines count both (`fast fills`,
   `kept mapped`) and the flushes by cause (`refmod` is this one). Not done: the write-protect instead of the unmap for a
   clear of the modified bit alone. Not run on the phone yet.
5. **The host's CPU time.** With 0085 and 0089 all eight vCPUs carry iOS's work, so the display helper and xnuhost's
   GPU threads share the cores with it; at 711% and a 95 C SoC the phone also slows its clocks. Hosted `0091` and
   xnuhost's direct kick (`docs/booter.md` 2.6a, "The kick") remove the host work of the thread moves and of the
   kicks (70,200 moves and 24,419 kicks in that 30 s period, 136 us each). Phone lines: `perf:   release:`, `kick`,
   `perf:   queue: ... (N of them by a kick of the iOS thread ...)` and the kernel's `oneios-perf:   0091:` line.

The order to work in, by the size of each cost per frame against the 8.3 ms: 4 (5.4 ms of faults), 2 (5.5 ms of copy
on the CPU), 3 (5-9 ms of fence time beyond the GPU's work), then 5. 1 and the host work of 5 are done in this change
(not yet booted on the phone). The Rust runtime (branch rust-runtime, 2026-11-23) has both: xnuhost's line
`display: 10 s: ... (its answer: mean X ms ...)` in `runtime/xnuhost/src/display.rs` and the direct kick in
`src/task.rs` `kick` (check-arm64's boots passed under qemu-aarch64; not on the phone).

### 2.5a One frame's stages in one line, and the helper's two threads (fix/frame-path, 2026-11-24)

The owner (2026-11-24): app open and close animations run at 10 fps or worse; the goal is the panel's 120. What the
newest session said (`out/session-logs/2026-11-24-mac-gpumem/live.log`, kernel `e79886d9`, takeover): 8-454 frames
per 10 s in `display: 10 s:` (1-45 fps), the helper's answer 7-18 ms mean (max 25-52 ms), backboardd's fences 5-19 ms
for 2-6 ms of GPU time at the top, backboardd 94-120% of a vCPU, every vCPU 0% idle and 35-44% waiting for a host CPU,
the host at 691-737% of 800 with a 95 C SoC. The 10 s means mix still and moving periods, and nothing said how a frame
splits between the render server's CPU, the GPU and the way to the panel.

**The `frame:` line (lasting, xnuhost's log, `src/frame_path.rs`).** Every 10 s while the guest draws, p50/p95/max in
milliseconds of each stage, from events xnuhost already sees: the render server's fenced submissions and their
retirement (`gpu3d_kgsl.rs`), the guest's flush of its scanout (`virtio_gpu.rs`), the helper's answer (`display.rs`)
and the touch frames sent to the guest (`input.rs`):

```text
frame: 10 s: 137 guest frames (13.7/s), 120 of them under 0.5 s apart; ms p50/p95/max: interval 8.4/33.0/120.0;
  flush -> the next frame's first GPU submission (the render server's CPU and its waits) 5.0/20.0/60.0; first
  submission -> flush 3.0/9.0/20.0, of it GPU (submission -> retired, 119 fences) 2.0/6.0/18.0 and retired -> the
  guest's flush 1.0/4.0/10.0; the helper's answer 6.0/12.0/40.0; touch -> next flush 20.0/60.0/90.0 (45 touches);
  3 flushes with no GPU work before them; motion (both neighbours under 100 ms) 118 intervals 8.4/12.6/60.0, over
  20 ms 3, over 50 ms 1
```

(the numbers are an example, not a run; one line in the log.) A frame is the span between two flushes. "flush -> the
next frame's first GPU submission" is what the render server did before its GPU work: CoreAnimation's commit, the
layout and encoding, and its waits (for the vsync tick, a Mach reply from an app, a CPU). "first submission -> flush" is
its GPU work and the guest's way back to the swap (the fence's interrupt, the display driver's wake,
`DroidVMVirtioGpuDisplay.cpp`); "retired -> the guest's flush" is that way back alone. "the helper's answer" is how
long the guest's flush waited for the display helper. Only intervals under 0.5 s count (a frame after a pause is no
frame rate). How to read it in an app-open: the stage whose p50 is near the interval's p50 is where the frame goes.
If "flush -> first submission" is most of it, the render server's CPU is (the kernel cost of its faults and calls, the
unmap-storm work; `oneios-top: backboardd`); if "GPU" is, the GPU level and the queue (2.2b); if "retired -> flush",
the guest's interrupt and scheduling; if the helper's answer, the copy. Host tests: `frame_path::tests::stages` (a
stream of frames with known stages gives those stages back, a pause is no interval, a flush with no GPU work is
counted), `period` (the 10 s period and what spans two). Cost: a lock and a few stores per event, nothing when idle.

The camera zoom window (2026-12-11, zm97; host-tested, not booted): `frame: camera zoom: N zoom changes from the guest
(a lens switch or the zoom dial), F display frames in T ms (R/s); interval ms p50/p95/max ...; over 8.4 ms (a beat
missed at 120 Hz) A, over 16.7 ms B, over 33.4 ms C`. It is one line for each window. A window runs from the guest's
first zoom command (`onecamera::virtio_camera::ZOOM_AT_US`, `ZOOMS`) until 2 s after its last, and counts the intervals
between flushes in it. A lens switch must lose no display frame (the owner's bar, 2026-12-11), and the 10 s line mixes
a switch with the seconds around it. The plug-in's `hub (camera N): lens switch to ...` line is the camera's side of
the same switch (`userland/camera/README.md`, "zm97: ..."). Host test: `frame_path::tests::camera_zoom_window`.

The motion clause (2026-12-09): an interval counts as motion when the intervals on both sides of it are under 100 ms
(the screen animated before and after it), with the counts over 20 ms (a missed beat at 60 Hz, two at 120 Hz) and over
50 ms. The plain interval also takes idle redraws under 0.5 s apart: on the Home Screen the Clock icon's second hand
redraws about 7.5 times a second (134 ms intervals), which put an S25 Ultra stutter run's interval p95 at 100 ms in
windows whose animations ran at 8.4/10.5/15.4 ms. `phone benchmark report` sums the motion counts over its window
(hitches and stalls per 100 motion frames) as the A/B figure. Host test: `frame_path::tests::motion` (a hitch inside an
animation counts, its end and the idle redraws do not, a pause forgets the neighbours).

**S25 Ultra stutter runs (2026-12-09, SM-S938B, `24B156`; runtime 0.1.71 with this branch's xnuhost; `phone benchmark
run DIR stutter 84.2 72.4`, Settings opened and closed between Home Screen swipes; every run started at or under 38 C
case and on the charger).** Raw logs stay local (`out/bench/`).

| Run | Config | FPS mean | Interval p50/p95 (median window) | Hitches >20 ms / 100 | Stalls >50 ms / 100 | Case / SoC peak |
|---|---|---:|---|---:|---:|---|
| A | row default (`hz=60`) | 43.51 | 16.8/100.7 | (no motion clause yet) | | 39.7 / - C |
| B | `display-hz=120` | 77.31 | 8.4/41.9 | 6.08 | 1.46 | 39.2 / 88.0 C |
| C | B + `gpu-anim-hold-ms=1500` | 71.28 | 8.4/41.9 | 7.33 | 1.63 | stopped at 40 C, SoC 104.6 C |
| D | B + `gpu-anim-hold-ms=1500` + WALT `sched_min_task_util_for_uclamp`/`_boost` 0 (written by hand, put back to 51) | 77.84 | 8.4/29.4 | 5.28 | 1.53 | 37.4 / 80.7 C |

- 120 Hz is the one clear win: the frame interval median halves and the case peak is no higher over a 2-minute run (B
  against A). Longer sessions were not measured, so the row's `hz=60` (chosen for heat) is left as it is; users opt in
  with `display-hz=120`.
- `gpu-anim-hold-ms=1500` (C) held the GPU at the top for 96.9% of frames and made the motion figures worse, not
  better, with the SoC at 104.6 C: the GPU is not the limit (GPU time at the top 1.4-1.9 ms a frame).
- The limit is the render server's CPU: backboardd at 70-120% of a core (about 8 ms of CPU per 120 Hz frame, the Metal
  plug-in's translation running in its process), the stalls all in the `flush -> next first GPU submission` stage (up
  to 441 ms, at app launches), while the prime pair ran at 2.5-2.7 of 4.47 GHz and at the top 0% of the time even
  with iOS's UI threads at uclamp.min 1024. WALT ignores uclamp.min for a task whose own util is under
  `sched_min_task_util_for_uclamp` (51/1024), and iOS's threads run in 49 us atoms (about 6.6% of a core each). Lowering
  it to 0 (D) put the prime pair at the top 4-23% of two 30 s windows, then 0% again once the SoC passed about 80 C (the
  kernel's own thermal limits, never written by OneiOS). D's figures mix this with C's hold, so they do not separate
  the two; nothing of it ships.
- Not the cause: fence timeouts (one `timed out fence` per boot, at boot) and the `wake:` line's `made runnable -> IPI
  sent` mean (291 us), which charges a thread to whichever IPI its CPU took last. A 1 Hz `oneios-ubt=backboardd`
  sample (run E, 75 reports) caught a thread running in 30 of 2271 samples, too few for a profile.

**Fixed: the helper's answer waited for the post before it.** The helper ran one loop: read a frame into its snapshot,
answer, lock a buffer of the layer (to the panel's vsync when the queue is full), fill, post, and only then look at the
socket again. A frame that came while the loop waited for the buffer or filled it was read late: the helper's line of
2026-11-23 19:06 (`out/session-logs/2026-11-23-mac-s1904/return.log`) has the read starting 5.5 ms after xnuhost sent
the frame, the read 6.8 ms, the buffer wait 3.6 ms; xnuhost's answer 7-18 ms mean is about that sum. The guest's
display driver posts its next frame only after that answer (it lands the frame in flight first), so the late start was
on the path of every frame. Now the read and the post are two threads (`runtime/display/src/xhd/run.rs`; README,
"Frames"): the reader answers as soon as the frame is in the snapshot, the poster posts the newest picture. What it
removes from the answer: the late start (5.5 ms mean in that line). What stays: the read itself (6.8 ms there), a CPU
copy of up to 18 MB, which only a copy on the GPU or a scanout of the guest's surface removes (2.5 item 2). The run
loop is portable now and host-tested (`test_run_answers_before_the_post`, `test_run_ends`, `test_run_serial`).
Switch: `display-post=serial` (docs/switches.md). Proof on the phone: `display: 10 s: ... (its answer: mean X ms` down
from 7-18 ms toward the read's time, the helper's `oneios-display: 10 s: ... from Y ms after xnuhost sent the frame`
under 1 ms, and its new `posted mean Z ms ... after the read's answer` (the buffer wait and fill, now off the guest's
path); the `frame:` line's "the helper's answer". Not run on the phone.

**Scanout row reads (2026-11-24; not measured on the S24 Ultra).** `Snapshot::update` now calls the guest-memory
walker once for each full scanline, then hashes up to 24 smaller tiles from that cached row (60 pixels each at the
S24 Ultra's 1440-pixel width; four tiles remain for small frames). The previous path revisited the row's segment list
for each of its four tiles. This lowers repeated mapping-table traversal and makes localized buffer updates narrower;
it still scans every guest row and does not remove the CPU copy. The next phone measurement is the existing
`oneios-display: 10 s` read timing alongside xnuhost's `frame:` stages; no new timing-only instrumentation was added.

### 2.5b The animation rate, ASTC and the pools' room (fix/s24-fps-heat-camera, 2026-11-25)

From the gpumem session of 2026-11-24 (`docs/s24-fps-heat-camera.md`: free memory 1-36 MiB, 2-3 GiB of it GPU blobs,
the pageout and the unmap storm on every core) and UniXNU-zizhan's measured changes. Each is one switch
(docs/switches.md); none has run on a phone.

- **The animation rate.** The in-process animation manager (AnimationKit's in iOS 27, `oneios-tool sym cstr`) asks its
  CADisplayLink for 20..120 a second, 30 preferred, and the guest's display offered 24..120 Hz: light animations ran
  at 24-40 Hz on a panel that refreshes at 120 whatever is drawn. `userland/metal/DisplayLinks.inc` gives that
  manager's links the display's own rate and has a SpringBoard-only fallback for links without a recorded target class:
  valid interactive ranges (`min >= 20`, `30 <= preferred < 120`, `min < max`, `preferred <= max`), including ranges
  capped below 120 Hz, and legacy numeric requests from 40 through 119 fps. Idle clock ranges, fixed low-rate ranges,
  and known non-manager targets keep their requested rate. It is ported from zizhan 42629e5 (their moving fps 56.7-58.4
  -> 95.3), switch
  `oneios-dl-full=0`.
  The S24 Ultra's guest requests a fixed 120 Hz range by default (`sheng-vsync-fixed=1`); a variable range applies only
  when explicitly opting out with `sheng-vsync-fixed=0` (`kernel/patches/oneios-hosted/display/README.md`).
- **ASTC.** xnuhost's `astc=1` (default) keeps APPLE2 and MTL2,2 in `/product graphics-featureset-fallbacks`, so
  MobileGestalt answers DeviceSupportsASTC and CoreUI and Core Animation give ASTC images to the GPU instead of
  decoding them with ImageIO on the CPU (zizhan 46.9 -> 88.6 moving fps). NativeMetal's frontend lays the blocks out
  itself (`DVMLinearTextureLayout`, a watermark refuses another GPU's layout) and the Adreno samples ASTC LDR. Both
  were dropped because SplashBoard then wrote app snapshots as ATX (blank app-switcher cards, and seconds of CPU per
  snapshot); `userland/metal/SnapshotFormat.inc` (from ios-garnet) keeps SpringBoard's snapshots JPEG or PNG. Switches
  `astc=0`, `oneios-snapshot-astc=1`. The A56 keeps `astc=0` (its host table entry).
- **The pools' room.** metal2vulkan kept a free range of half a block (32 MiB) in each pool and made a new 64 MiB block
  whenever no block had that range in one piece: backboardd's GM row `p 13/440M u 264M`, 176 MiB of wired guest RAM
  unplaced. `userland/metal/KeepRoom.inc` sets `METAL2VULKAN_KEEP_ROOM_MIB` (Droid-VM patch 0027) to 8 in every
  client; a placement past it makes its block when it is placed, as before. Switch `oneios-keep-room=MIB` (0: the half
  block). 624bab3 add-on only. Proof: the GM rows' `p` nearer `u`, `oneios-mem: free` higher, fewer
  `VM_pageout_scan` and `VM_compressor` us in `oneios-perf: kernel_task`.
- **The compile deadline.** metal2vulkan's `Budget::standard` (20 s) failed cameracaptured's compute pipelines
  (`Compile(Budget(Time))`) with every core busy. `userland/metal/m2v-compile-deadline.patch` reads
  `METAL2VULKAN_COMPILE_DEADLINE_S` (1-600), which `CompileDeadline.inc` sets to 120 in every client but backboardd
  (a frame of the render server waits for its compiles; another client waits at its pipeline's creation, off the frame
  path). Switch `oneios-compile-s=0`. 624bab3 add-on only.
- **The display helper's buffers write-only** (the second round, from `docs/ports-2026-11-25-gpu.md` G1). The window's
  buffers are CPU-cached, and each `ANativeWindow_lock` and post cleaned and invalidated the CPU's caches over the whole
  18 MB buffer (YumikoHayamato/OneiOS cdb297bbf measured 85% of the helper's time in that maintenance on the S25, the
  copy 10%). xnuhost's `display-present=ahb` (default) has the helper post three `CPU_WRITE_RARELY` AHardwareBuffers on
  a child of its layer with ASurfaceTransaction, falling back to the window by itself (`runtime/display/README.md`
  "Write-only buffers"). Switch `display-present=window`. Step 1 of the zero-copy panel pool.
- **Turnip's kernel submissions cut at command buffers** (Droid-VM/UniXNU fb9fb47, `userland/metal/turnip-submit-split.patch`).
  A list of more than 128 buffers was cut every 128, sometimes inside a command buffer; the later chunk then ran on BV
  as well as BR with no thread control of its own and the GPU hung (`gmu: GPU hang detected`, the guest stalled 1-2 s;
  Droid-VM: 5-10% of backboardd's starts, 0 in 80 after). Now a submission ends before a buffer whose first packet is
  a CP_THREAD_CONTROL. No switch (a hang fix). Both add-ons (the same Turnip). Proof: no GPU hang or `gpu:` fault line
  at a render server start; the one-time line `darwin: N command buffers' streams with no beginning among them` should
  not appear.
- **cameracaptured's crash in the reflection** (Droid-VM/NativeMetal 3c46b5e, a frontend edit in `frontend_camera_edits`):
  a compute pipeline rebuilt with its unset function constants zero kept the rebuilt function only inside the retry's
  block; ARC freed it there, and `nmb_compute_pipeline_reflection` read a released function (SIGSEGV at 0 during
  cameracaptured's CCPortrait precompilation on Droid-VM, every boot). The function now lives to the end of the call.
  No switch (a crash fix). Proof: no cameracaptured crash report naming `nmb_compute_pipeline_reflection`.

Read and found right already: our guest display waits for the fence taken at the swap (`DroidVMVirtioGpuDisplay.cpp`
reads `droidvm_virtgpu_submitted()` at the offer), the fix zizhan made in 49dee66. Not done: the CPU copy of the frame
itself (2.5 item 2; the write-only buffers take its cache maintenance away, not the copy); the plan of a zero-copy
panel pool is in `docs/s24-fps-heat-camera.md` "The zero-copy panel pool".

### Frame pacing to 120 Hz (opt-in switches, perf-s24u-120fps 2026-12-03, not booted)

The limiter the 2026-12-03 S24 Ultra logs name (out/session-logs/2026-12-03, batches 11/12; runtime 0.1.57 already
had the batch-13 input/KGSL work): in interactive segments the compositor's frame interval sits at **two** 8.33 ms
beats (p50 16.8 ms) although every stage of one frame alone fits a beat - the GPU's submission->retired
3.1/3.7/8.8 ms (p50/p95/max), the helper's answer 1.3-3.7 ms, the render server's CPU 0.5-8 ms in the good segments;
the best segment (a scroll) still reached only 94.8 fps (p95 25.2 ms, max 109.6). Inside the frame loop, the guest's
scanout flush is answered only after the display helper confirmed the frame in its layer - the copy's 1.3-3.7 ms is
paid in every beat - and the guest's vsync tick (the work-loop timer standing in for the panel's vblank) restarted
its cadence from the late time after every late fire, moving the phase CoreAnimation smooths deadlines over.

Two pacing controls. The generic default is `done`; the S24 Ultra host row selects `display-ack=send` from its Boot 15k/15l configuration. The vsync grid is added when `send` is active:

- `display-ack=send` (xnuhost conf; default `done` = the old behaviour): the guest's direct-path flush is answered as
  soon as the frame is queued to the display helper (`DisplayBackend::Shm`, while at most `DIRECT_SLOTS - 1` frames are
  out unconfirmed) or to `xh-drm-copy` (`DisplayBackend::Drm`, while the copy mailbox is empty) — the compositor draws
  its next frame while the copy runs beside it; falling behind takes the `done` behaviour back
  (runtime/xnuhost/src/display.rs, `docs/switches.md` "display-ack"). With `sheng-vsync` above 60 Hz it also puts
  `sheng-vsync-grid=1` on the boot args.
- `sheng-vsync-grid=1` (guest boot-arg, `staged/display.rs` VSYNC in the display archive): the vsync tick's next
  beat rejoins the tick's absolute 1/hz grid after a late fire (whole missed beats skipped, no notification burst)
  and is scheduled before the client notifications go out, so the intervals stay a constant 1/hz apart
  (kernel/patches/oneios-hosted/display/README.md, "The tick's grid").
- `gpu-anim-hold-ms=N` (`0..=10000`, default `0` = off; also `ONEIOS_GPU_ANIM_HOLD_MS`): opt-in animation-window GPU
  residency floor wired to touch activity (`touch_activity`) and foreground app launches (`hint()` entering
  `Class::Front`). Holds `Level::Top` and the 120 Hz `8333 us` budget across the animation/launch window (e.g.
  `1500` ms) so spawn-fault stalls (`interval_us > 35 ms`) past the 500 ms touch hold do not double the budget to
  `16667 us` and step `Top -> Mid -> Governor` mid-animation; steps down normally once the window expires and clears
  on `display_off` / `quiesce`.

**2026-12-03 FPS-reality audit (`out/session-logs/2026-12-03-addon24446/xnuhost3.log`, runtime `0.1.58-perf0119`):**
- `display-ack=send` was ignored by that older binary (`ignoring unknown key display-ack`), `sheng-vsync-grid=1` was
  absent from boot-args, and `9da5d2fd` had only wired `display-ack=send` into `Shm` (`post_locked`), missing the
  `Drm` (`drm_post`) KMS path S24 Ultra actually boots (fixed here).
- Across all 12 active `gpu: 10 s level` windows (`frames >= 10`, 3,327 frames): 5/12 windows (41.7%, 1,560 frames;
  97.8% during pre-touch lock wallpaper) ran `<= 10 ms` (~120 fps), 2/12 (16.7%, 532 frames) ran `10-18 ms`, and 5/12
  (41.7%, 1,235 frames) ran `> 18 ms` (24-62 ms). Window p50 = `12.77 ms`, p90 = `61.81 ms`, frame-weighted mean =
  `23.32 ms` (`42.9` effective fps). In `frame: 10 s:`, 0/7 post-touch windows hit `8.4 ms` p50 (app opens: `12.6-16.8 ms`
  p50, `83.9-134.2 ms` p95; late idle/poster windows: `50.3 ms` p50).
- Animation slowness is driven by (1) CPU/page-fault saturation during app/poster spawn storms (`725-741%` of `800%`
  host CPU, `22-43%` vCPU runnable-not-running wait, `551k-933k` faults/30 s, `VM_compressor` + `tasks: trim` pressure),
  (2) GPU clock-ladder thrashing (`up +87 / down +85`, `missed +81`, `over budget +257`, `mid 7.6-68.9 ms`) as
  launch-stall intervals > `35 ms` relaxed the budget after 500 ms, and (3) `drm_post` holding the guest flush across
  the `1.6-5.7 ms` CPU copy. Thermal hit `trapping` (`46.0-47.8 C` case, `95-96 C` SoC) with 0 xnuhost CPU caps
  (`step 2` = 0, CPU clocks 97-100% of top), so `thermal-cap-dwell-ms` would not change this session.

What the A/B measures: the `frame:` line's interval p50 (16.8 -> 8.4 ms is the target), the helper's answer stage
(the 10 s `display:` line), `touch -> next flush`, and the guest's `oneios-display-report=10` counters (vsync
`late=` per 10 s). Parameters the firmware numbers tune (`docs/s24u-firmware-mining.md`):

- The present-answer bound (`DIRECT_SLOTS - 1` unconfirmed, and `DIRECT_TIMEOUT_MS` = 100 ms): the panel's own
  budget is `mdp-transfer-time-us` 7533 µs at wqhd120hs, and stock's motion-smoothness tolerance for a vsync'd
  present is `vsyncMove=3 ms, early=1 ms, late=6 ms` (`smomo_setting.xml`) - the send-answer's added present slack
  (at most one frame) sits inside that window; if the A/B shows a torn or stale band, tighten the bound (fewer
  unconfirmed) before giving the switch up.
- The tick's catch-up (how many missed beats are jumped, here unbounded one-way grid snapping): the panel's
  `qsync-mode-min-refresh-rate` 105 at wqhd120hs says the DDIC fades the LTPO range below 105 only under QSync;
  while iOS is told a fixed 120 (`sheng-vsync-fixed=1`) the grid has no coarser step to reconcile - a firmware-tuned
  middle rate (96 hs) exists if a future A/B prefers an idle step-down with the grid kept.
- Rate headroom by heat: stock's `thermallevel_to_fps.xml` maps thermal levels 1-2 to 144, 3-4 to 120, 5-7 to 90,
  8-10 to 60 - a mapping for the thermal agent's caps and a ceiling for any future auto-refresh policy (this
  switch keeps 120 fixed and leaves heat to the thermal bridge).

### S24 Ultra frame pacing during the 24B156 upgrade (2026-12-04)

The SM-S928B capture is `out/session-logs/2026-12-04-airfix/post-upgrade/fps-current.log`. Its
`versions:` line identifies runtime `0.0.0-dev` (`1e33e8fa99ff` dirty) and kernel.kc
`f4ad3c260fe0`. The DRM mode is 1440×3120 at 120 Hz with hardware LTPO LFD reporting 10–120 Hz
(lines 34–37). Timestamps below use the host log clock. Report periods for `frame:`, `display:`,
`gpu:`, and `thermal:` start independently, so use adjacent rows as corroboration and avoid
subtracting their counts or percentiles.

| Window | Guest flushes/s | Flush interval p50/p95 | Flush to next first GPU submit p50/p95 | GPU fence retirement p50/p95 |
|---|---:|---:|---:|---:|
| 70089.853, setup/migration, line 3332 | 119.1 | 8.4/12.6 ms | 6.3/10.5 ms | 2.6/3.1 ms |
| 70492.158, setup with input, line 7590 | 69.6 | 10.5/50.3 ms | 6.3/50.3 ms | 2.1/6.3 ms |
| 70585.017, quiet interval between gestures, line 8832 | 19.0 | 50.3/83.9 ms | 50.3/67.1 ms | 2.1/7.3 ms |
| 70595.087, hot GPU stall, line 8976 | 16.3 | 67.1/117.4 ms | 8.4/67.1 ms | 58.7/117.4 ms |
| 71053.395, touch-heavy, line 14058 | 79.7 | 10.5/29.4 ms | 6.3/25.2 ms | 5.2/10.5 ms |
| 71095.915, touch-heavy, line 14722 | 62.6 | 10.5/41.9 ms | 7.3/33.6 ms | 5.2/12.6 ms |
| 71105.921, touch-heavy, line 14872 | 50.8 | 14.7/50.3 ms | 10.5/50.3 ms | 10.5/16.8 ms |
| 71614.904, idle, line 20331 | 10.1 | 100.7/134.2 ms | 100.7/117.4 ms | 2.6/11.2 ms |

- **Setup/migration.** Guest output ran at 111.7–119.1 fps from the report at 69949.693 through
  70390.275, before the first recorded gesture at 70441.577. Near the peak, `oneios-cpu:`
  reported backboardd at 137%, installcoordinationd at 77%, lsd at 48%, and migration at 25%
  (line 3342). The host used 738% of 800, had 0% guest idle on the sampled vCPUs and substantial
  host runqueue wait, and logged 98–100% top CPU residency near the peak (lines 3223–3234).
  The nearby KMS window queued 1,190 frames, replaced 13 before commit and observed 1,177
  completions with 8.4/10.5 ms p50/p95 inter-retire timing. No copies waited for a buffer and no
  flip exceeded 50 ms (line 3331). Commit-to-retire p50 was 16.8 ms. The pipelined path can
  sustain near-120 output with roughly two beats of display latency.
- **Touch and heat.** The later touch-heavy reports above contain 142, 228 and 331 touch-to-flush
  samples, with p95 values of 41.9, 50.3 and 50.3 ms. These are delivered input samples and
  include multiple events per gesture. The broad tail usually opens before the first submission,
  with an additional sustained GPU cost in the 71105.921 window. The host GPU log shows
  459 backboardd fences and 322 other fences, all policy samples requesting Top, and no
  governor misses (lines 14867–14868). Top is a request. These rows do not identify actual GPU
  clock residency or distinguish GPU execution from queue/fence wait. The helper's answer p95
  was 0.2 ms in all three touch-heavy reports. Adjacent KMS windows show no buffer waits
  or flips after 50 ms (lines 14170, 14720, 14870). The slow 70595.087 window follows a
  quiet window and occurs before the 70603.248 thermal affinity restriction. The GPU retirement
  spike was already present with Top requested and no governor misses in the adjacent report
  (line 8986). While the case was in thermal `sleeping`, touch scans still arrived around 8 ms,
  but guest input buffers backed up and events merged (e.g. lines 9095–9107 and 9212).
  The P-vCPU mask returned from `0x63` to `0xfc` at 70633.399 (line 9232).
- **Idle / VRR.** The final no-touch stretch is stable at about 10 guest fps. KMS follows it
  with about 100 completions per report and zero replacements, buffer waits, or late flips.
  The 100.7 ms pre-submission median is expected idle cadence, consistent with the panel's
  available LFD range. Exclude this stretch and other untouched windows from the interaction
  baseline. The earlier owner capture (`2026-12-04-owner-new/xnuhost.log`) also shows long
  idle stretches and 50.3 ms pre-submission medians. Those medians alone do not identify a cold
  core, timer slip, or runqueue delay.

**CPU hold configuration fix.** The saved session file requested `cpu-ui-hold-ms=250` and
`frame-gap-probe=1`. The staged r3 binary contains both option names, and its SHA-256 matches
the saved preboot sums. xnuhost parsed both keys but omitted them from `GIVEN_KEYS`; the
merge from the session file therefore left both at zero. The capture has no `frame-gap:` lines.
The normal file merge now applies both settings and still gives explicit CLI settings priority.
Both effective values appear early in the startup `switches:` line. `display-ack=send`,
`sheng-vsync-grid=1`, and the 1500 ms GPU animation hold already have separate evidence in the
captured boot (lines 23, 147 and 60).

The opt-in probe now differences cumulative activity counters and uses the same counter clock
for wall, busy and idle. It samples flush-to-flush across vCPUs and reports host runqueue wait
separately. The residual includes work outside guest turns and idle, and the turn and idle
counters are credited when those spans end. Use these as aggregate context for the independent
`frame:` pre-submission metric. Each sample reads schedstat per vCPU on the flush path. Use the
same probe setting on both A/B legs, and check the result once with the probe off if the active
difference is small.

**Phone A/B for the configuration fix.** On the phone operator's machine, use the current
24B156 image and a runtime stage rebuilt from this change. After migration and Setup activity
settle, return to One UI, stage with `oneios-tool phone stage runtime-asis STAGE` and set
`oneios-tool phone conf set frame-gap-probe 1` and `oneios-tool phone conf set cpu-ui-hold-ms 0`.
Use `phone switch --version-code N` with the installed app's code. Confirm the two effective
values in the runtime's `switches:` line, then capture 30 s untouched, 30 s of repeated swipes
in the same screen, and the same app opens. Save `phone log --save BASELINE` and
`phone pull-log BASELINE_DIR`. Return to One UI, change only `cpu-ui-hold-ms` to `250` with
`phone conf set`, and repeat with the same starting thermal state and interaction timing.
Save separate logs, then unset both experimental keys.

Compare active-window guest flushes/s, interval and pre-submission p95, GPU p95 and
touch-to-next-flush p95. Use KMS completion counts and intervals for presentation, and the
`perf:` runqueue and `thermal:` rows for placement, clock residency and cap state. A useful
hold effect improves active pre-submission and touch tails without raising idle cadence or
causing earlier thermal restriction. The 2D-only host build passed 268 xnuhost library tests,
including configuration precedence and counter deltas. Phone validation is pending.



### Native DRM Takeover: experimental Vulkan damage copy

`display-drm-gpu-blit=1` asks the Android build's dynamic `bin/oneios-drm-blit` worker to copy the
damaged part of the scanout, without downscaling. The main `xnuhost` stays static. A private socket
passes the guest DMA-BUF and KMS PRIME buffer once per import, then only slot IDs and geometry;
pixels never traverse the socket. This only applies to native-size 32-bit atomic DRM Takeover
on a Qualcomm Vulkan driver with DMA-BUF import support for both buffers.
The worker uses the visible pixel span for the Vulkan buffer and the exported DMA-BUF length for
its backing allocation. If Vulkan requires more bytes than the DMA-BUF provides, it reports the
source or destination slot, span, actual allocation, required bytes and alignment, then falls back.

An oversized 32-bit guest scanout (for example 1290×2796 on the Galaxy S26's
1080×2340 panel) is fitted on the CPU into the unchanged native KMS mode
instead of dropping frames. The guest size and panel refresh are unchanged.
Fitted scanouts update one guest-sized shadow before redraw: a partial update
therefore preserves pixels from the previous frame. The async copy thread and
Vulkan worker remain available for non-fitted modes only.
`display: DRM CPU fit` identifies this path; a transfer-only GPU copy cannot
resize, so it should report zero GPU bytes here. `display: DRM fit:` reports
successful panel writes, visible CPU bytes, and total fit/copy time separately
from guest flush counts. This fallback does not claim
hardware scaling or a performance improvement.

xnuhost waits for transfer completion before queuing the buffer to KMS and answering the guest
flush. If startup, import, or a safely completed copy fails, it uses the existing CPU path. If
a transfer might still be writing, the session stops rather than letting the CPU or KMS reuse
the buffer. GPU blit defaults to on only for Galaxy S24 Ultra (`SM-S928`) in DRM Takeover.
That profile also defaults `gpu-kgsl-ui-rb=1`; both switches default to `0` elsewhere (the galaxy-s25-ultra row sets
`gpu-kgsl-ui-rb=2`), and
explicit config values (including `0`) take precedence. On a phone, verify a nonzero `GPU copied` count in the
DRM damage log and measure presented frame gaps as well as copy time. The log separates CPU and GPU bytes;
its damage percentage includes both. Host tests cover copy
geometry and the wire format; actual phone support, FPS and temperature gains are unverified.

Takeover keeps the old front and pending KMS buffers out of the copy pool
until a matching flip event or a positive sync-file completion status proves
they can be recycled. A readable fence that completed with an error is not proof. The 50 ms late count is diagnostic only; after 1 s without
completion the runtime returns to Android. This is the same ownership
rule motivated by [iDroid #149](https://github.com/tiann/iDroid/pull/149),
applied to KMS rather than Android's image reader. Legacy single-buffer
`DIRTYFB` remains an in-place fallback for drivers that reject flips and
mode sets; a busy mode set is retried rather than switching to in-place
writes. This does not change `display-ack` or the guest-to-host copy protocol.

## 3. Tests on the PC

`cd runtime && cargo test -p xnuhost -p drm2kgsl-sys` (also part of `runtime/host-tests.sh` and `runtime/build.sh
--test`). These are the C tests of `runtime/xnuhost/tests/` ported case for case on 2026-11-23 (commit `c61e7a5`: 34
tests pass with drm2kgsl and in the 2D-only build); the numbers of checks below are the C tests' unless said:

- `three_d` in `src/virtio_gpu/tests.rs` (`test_virtio_gpu3d` of `tests/test_xnuhost.c` in the C), the device against a
  recording renderer: capsets, contexts, the three kinds of blob with good and bad segments, `MAP_BLOB`'s pool answer,
  `SUBMIT_3D` bytes reaching the renderer whole, fences held and retired in order per ring, a context destroyed with a
  command held, a blob as the scanout, the 2D commands beside them (`two_d`), a device reset, the two lanes. Then a
  generated stream: 4000 commands of every type and of none, with random lengths, ids, flags and segments; each gets
  exactly one answer or error (the C ran it under ASan and UBSan). `XNUHOST_TEST_SEED=N` changes the stream (144 seeds
  were run with the C).
- `blob_entries_of_the_guest_driver`, same file: `CREATE_BLOB`s of 20480, 18316 and 65532 entries (the guest's
  `MaxBlobEntries`) are made, 65533 is refused with its line (section 2.4b).
- `gpu3d::udmabuf` against the real `/dev/udmabuf` of the PC: three segments of a sealed memfd read back in order
  through the dma-buf, a write seen in the memfd, an unsealed memfd refused.
- The split, same file, real udmabufs read back page by page: with the limits set to 8 pages and 3 runs
  (`gpu3d::udmabuf_set_limits`), 20 pages in one run become 8 + 8 + 4, seven separate pages 3 + 3 + 1, two joined
  segments and a third are cut where the first udmabuf is full, exactly the limit is one udmabuf and one page more
  is not; with the limits as on the phone, 72 MiB in one run become 64 + 8 MiB (the second begins where the
  first ends), 1100 separate pages 1024 + 76, and 20480 separate pages (an 80 MiB blob, section 2.4b) 20 udmabufs of
  1024 pages. The PC's own limit is 2147483647 MiB, and setting it to 64 needs root,
  so the kernel *refusing* a 65 MiB udmabuf was not seen here; the phone's `gpuctl nodes` printed 64. The ENOMEM
  halving against a stand-in `UDMABUF_CREATE_LIST` (section 2). Without `/dev/udmabuf` these say so and are skipped.
- `src/gpu3d_kgsl/tests.rs` (`tests/test_drm2kgsl.c` in the C; built when `external/virglrenderer` is there, else each
  scenario prints `skipped (no drm2kgsl in this build)`): the renderer with the patched drm2kgsl on the PC against a
  stand-in for KGSL's memory ioctls (`src/gpu3d_kgsl/tests/kgsl.rs`, reached through `drm2kgsl-sys`'s open/ioctl hooks,
  `glue/oneios_sys.c`; the C wrapped them at link time), the udmabufs real; each scenario runs in a child process of the
  test binary, as the C's did. The stand-in gives GPU addresses as Samsung's driver does (section 4.1): one range of
  256 GiB, a VBO as large as the range allowed, every object an address of its own. `whole_range`: with the room
  check off the VBO is 256 GiB and the first import fails with drm2kgsl's `GPUOBJ_IMPORT failed` ENOMEM, the phone's
  result; `with_room`: the VBO is 192 GiB, a 16 KiB buffer is one import and one range, 72 MiB two imports bound in a
  row by one call (64 + 8 MiB at the right offsets), 1100 pages two (1024 + 76), a blob shorter than its segments
  is bound only to its size, one longer is refused with nothing left imported, a second context imports both chunks
  and binds them at its own address on `GEM_SET_IOVA`, and at the end every chunk is unbound and freed (only the
  VBO is left). `a830` is the base S25's Adreno 830 (chip 0x44050000, gpu_id 6850, 12 MiB gmem, 192 GiB of
  VA): the 256 GiB rung then leaves no import room and the renderer takes the 128 GiB one, and a GEM_SUBMIT on a queue
  shows the default is the WAITTIMESTAMP_CTXTID path (no TIMESTAMP_EVENT) while `NCTX_NO_WAITTS` asks for
  TIMESTAMP_EVENT(FENCE) (patch 0007's A/B switch). Also `coherence` (patch 0007's read-back, section 2.4), `classes`
  and `shown_surfaces` (section 2.2b), and `zero_ids` (patch 0009, section 2.4a: every device entry point and msm
  request with resource, context, blob or queue id 0 is refused, and the context still makes a buffer and submits), and
  `refused_blob_then_context_end` (patch 0010, section 2.4b: a BO whose blob the device refused, then its context's
  end, and new contexts' first submits). The C had 36 checks in the memory scenarios (3 + 23 + 10). It models KGSL from
  its source; it is not KGSL. `layout_matches_msm_kgsl_h` checks the stand-in's mirror of `msm_kgsl.h` against the header
  (`glue/oneios_kgsl_layout.c`).
- `leaks` in the same file (`tests/test_gpu_leaks.c` in the C, which ran under LeakSanitizer): the same renderer and
  stand-in through 30 cycles each of 72 MiB, 16 KiB and 1100-page context blobs (create, upload, attach to a second
  context, its own GPU address there, detach, unref), display blobs in two contexts, contexts destroyed with their own,
  others' and display resources attached, blobs whose `get_blob` fails, and a reset; open fds and live KGSL objects
  must come back each time, and in place of LeakSanitizer a second round of the cycles must leave the heap where the
  first did (2026-11-23: +128 bytes). The C test found two leaks (fixed by
  `drm2kgsl/patches/0003-free-objects-of-a-failed-get-blob.patch`): a `get_blob` that failed after taking its object
  out of the blob table left the object, its KGSL objects and its udmabufs reachable from nowhere (+2 fds and 2 KGSL
  objects for a chunked blob, +1 and 1 single; a guest reaches it with a GEM_NEW at a GPU address outside its range or a
  size unlike the blob's), and a context destroyed with a dma-buf still parked for a `get_blob` kept that fd (956 checks
  in the C). `CYCLES=N` for more. Not covered off the phone: KGSL itself, submits and fences, the guest's driver and Metal.
- `src/gpu3d_kgsl/policy/tests.rs` (`tests/test_gpu_policy.c` in the C): the policy of section 2.2b alone, no KGSL and
  no udmabuf, so it runs on every host; it prints the before/after table of section 2.2b. `the_renderers_header_agrees`
  checks `drm2kgsl/oneios_gpu_policy.h`'s two functions against the Rust policy.
- The loader's `drm-host-pool` property (`runtime/loader/tests/loader.rs`).
- `runtime/xnuhost/check-arm64.sh check`: the static Android xnuhost with the 3D code linked still boots the test kernel
  under `qemu-aarch64` (2D: no KGSL there).

Not tested on the PC: anything the GPU does (submits, fences), and KGSL itself. That is `gpuctl`.

## 4. `gpuctl`: the check on the phone

Built by `runtime/build.sh STAGE` as `STAGE/bin/gpuctl` (static; the bin `gpuctl` of the crate `xnuhost`,
`runtime/xnuhost/tools/gpuctl.rs`, the port of `tools/gpuctl.c` with the same steps, lines and verdicts; the Rust one
has not run on the phone yet). As root on the S24 Ultra:

```sh
adb push STAGE/bin/gpuctl /data/local/tmp/gpuctl
adb shell su -c 'chmod 755 /data/local/tmp/gpuctl; /data/local/tmp/gpuctl'        # nodes, routes, probe, submit, large
adb shell su -c '/data/local/tmp/gpuctl routes'                                   # one step alone: nodes|routes|probe|submit|large
adb shell su -c '/data/local/tmp/gpuctl submit -v'                                # with drm2kgsl's own log lines
```

The fork's Hardware checks screen runs it with no argument. On the Galaxy A56 (no KGSL) `gpuctl amdgpu [NODE] [-v]`
runs the amdgpu renderer's self-test instead (not part of the run of all): the steps and lines of
[a56-gpu.md](a56-gpu.md) section 2, last line `ok` or `FAILED at: ...`. The steps:

- `gpuctl nodes` opens the three device nodes, prints udmabuf's limits and the limits xnuhost splits by.
- `gpuctl routes` asks KGSL directly, by raw ioctls and without drm2kgsl, in processes of its own. First each way
  memory could reach the GPU, 1 MiB each, one line each with `PASS` or `FAIL <step>: <error> (<errno>)` per step:
  a **udmabuf** of memfd pages imported (`GPUOBJ_IMPORT`; what xnuhost does), a **`/dev/dma_heap/system`** buffer
  imported, a **`/dev/dma_heap/qcom,system`** buffer imported, KGSL's own **`GPUOBJ_ALLOC`** mapped; for each also
  the bind into a 4 GiB VBO and a CPU mapping written and read. Then the **address room**: a 64 KiB udmabuf imported
  beside a VBO of each size drm2kgsl tries, largest first, until one passes
  (`VBO of 256 GiB at 0x4000000000: granted; a udmabuf import beside it FAIL: Out of memory (12)`, then
  `VBO of 192 GiB ...: PASS`). Its summary line names the size that fills the range and the one that leaves room.
  Between the two, for a kernel with neither VBO nor udmabuf (Linux 4.14 KGSL, the Xiaomi Mi A3), one `SVM import at
  0xADDR` line per candidate address: memfd pages mapped there in two out-of-order halves through a second open of the
  memfd (closed at once, so KGSL finds no descriptor of them), imported by address (`KGSL_USER_MEM_TYPE_ADDR`) with
  `USE_CPU_MAP` (+ `IOCOHERENT`), then without; `PASS GPU address = CPU address` would be a route that needs no
  udmabuf. On the Mi A3 (2026-11-30, LineageOS 24, 4.14.357) all eight addresses answer `EINVAL` for every flag set
  ([laurel-sprout.md](laurel-sprout.md) 7): KGSL there cannot take guest RAM (a memfd), so 3D needs a kernel with
  `CONFIG_UDMABUF` or KGSL's VBO. (The probe's first version opened that second view but mapped the memfd itself;
  fixed the same day, same result.)
  Alone, its last line is `ok` or `FAILED at: routes: ...` (the udmabuf route or the room failed); in a whole run it
  only reports (`routes: FAIL: ...`) and the run goes on.
- `gpuctl probe` opens KGSL through drm2kgsl and prints the capset a guest would get (expect chip `0x43051400`, the
  Adreno 750, and on this phone `GPU addresses 0x4000000000 + 192 GiB`, not 256).
- `gpuctl submit` does what one guest context does: the context, its response buffer from the pool, `GET_PARAM`
  answered there, a submit queue, 16 KiB of its own "guest" memory imported through udmabuf and bound at a GPU
  address, one command buffer of 32 `CP_NOP`s run by the GPU, and its fence retired without a new GPU fault.
- `gpuctl large` does the same with buffers one udmabuf cannot hold, split as xnuhost splits them: **96 MiB** in one
  run of pages (two udmabufs of 64 and 32 MiB) with commands run from its first 256 bytes and from its last 64 KiB,
  and **1100 separate pages** (4.4 MiB, two udmabufs of 1024 and 76 runs) with commands run from its last page. A
  chunk bound at the wrong place leaves the GPU reading KGSL's zero page there: a fault, and the step fails. Each
  line prints the size, the count of udmabufs and the GPU address. It pins about 100 MiB while it runs.

The last line is `ok` or `FAILED at: <step>: <reason>`. It leaves nothing behind: the KGSL objects and the memory go
with the process.

What a failure means:

| Step | Likely cause |
|---|---|
| a node does not open | SELinux domain or permissions of the shell; run it from the session's domain |
| `udmabuf over the RAM memfd` | the kernel's udmabuf refuses the memfd (seal) or `list_limit`/`size_limit_mb` |
| `KGSL refused the probe` | no `KGSL_MEMFLAGS_VBO` on this kernel: drm2kgsl cannot place buffers at guest addresses |
| `the buffer's pages`, "Out of memory" | KGSL has no GPU address left for the object: the VBO fills its range (section 4.1). `routes`' address-room lines say which size does |
| `the buffer's pages`, another error | the udmabuf itself (`gpu: udmabuf over ...` in the lines above: seal, limits), or the bind into the VBO; `routes` shows the same steps without drm2kgsl |
| `routes`: udmabuf `FAIL GPUOBJ_IMPORT` with a small VBO, a heap `PASS` | this KGSL does not take udmabufs: the guest-pages design does not work here, see section 4.2 for the other route |
| `large` fails where `submit` passes | the split: a later udmabuf not imported, or bound at the wrong offset (`-v` shows drm2kgsl's lines) |
| `the fence retiring` | the command did not run, or this KGSL lacks the timestamp wait drm2kgsl uses |

### 4.1 The first run on the phone, and its cause

2026-11-11, SM-S928B, kernel `6.1.162-android14-11`, runtime 0.1.3, as root (KernelSU) from the fork's app:

```
/dev/kgsl-3d0 opens, /dev/udmabuf opens, /dev/dma_heap/system opens
/sys/module/udmabuf/parameters/list_limit    1024
/sys/module/udmabuf/parameters/size_limit_mb 64
gpu: drm2kgsl on /dev/kgsl-3d0: chip 0x43051400 (gpu id 6770), GPU addresses 0x4000000000 + 256 GiB, 1 priorities; pool 8 MiB
context 1: response buffer at pool offset 0x200000 (cache mode 1), responses from byte 16
GET_PARAM: gpu id 6770, chip 0x43051400, this context's GPU addresses 0x4000000000 + 8 GiB
  ERROR drm2kgsl: kgsl_import_dmabuf:818: GPUOBJ_IMPORT failed: Out of memory
FAILED at: the buffer's pages (udmabuf -> KGSL import -> bind): Out of memory
```

`dmesg` for the whole import: one line, `kgsl kgsl-3d0: Skipped access check`.

**The cause** [I, from the source below and these lines; `gpuctl routes` confirms or refutes it on the phone]: the
VBO drm2kgsl reserved took every GPU address KGSL has for the process, and the import had none left. In Samsung's
`graphics-kernel` ([android_kernel_samsung_sm8650-modules@3e11ddc](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650-modules/tree/3e11ddcb2b63ce5af65e229e4f340ba6221bddee/qcom/opensource/graphics-kernel),
the same in `487d9a6`; Qualcomm's `gfx-kernel.lnx.15.0`/`16.0` agree):

- `kgsl_iommu.h`: a 64-bit process's objects get addresses from `KGSL_IOMMU_VA_BASE64 0x4000000000` to
  `KGSL_IOMMU_VA_END64 0x8000000000`: 256 GiB. A VBO may be as large as that range (`gpumem_max_va_size`), which is
  why 1 TiB was refused and 256 GiB granted, at `0x4000000000`: the whole range.
- `kgsl_ioctl_gpuobj_import` -> `kgsl_setup_dma_buf`: attach, map (udmabuf's `dma_map_sgtable`), then
  `verify_secure_access`, which prints `Skipped access check` for a buffer that is not from Qualcomm's mem-buf
  exporter **and returns 0**. So the udmabuf was attached and mapped; that line is not a refusal.
- then `kgsl_mem_entry_attach_and_map` -> `kgsl_mem_entry_attach_to_process` -> `kgsl_mmu_get_gpuaddr`: every object
  gets a GPU address of its own in that same range, whether it will be bound into a VBO or not.
  `_get_unmapped_area` finds no gap and returns `-ENOMEM`; nothing is logged.

A dma-heap buffer or a `GPUOBJ_ALLOC` takes the same path to the same ENOMEM, so the exporter was not the problem
and another exporter would not have helped. Why Droid-VM's phones do not hit this is not known (a guard page on
their kernels would make the 256 GiB rung fail and leave 192; a guess). The other places that can return ENOMEM
silently on this path are the SMMU mapping of the object at its own address (`_kgsl_iommu_map`: nothing mapped, or
no guard page); `routes` tells them apart: an import with only a 4 GiB VBO passes if the cause is the address range.

**The fix**: drm2kgsl takes a VBO size only if 32 GiB of addresses remain beside it (section 2.1), which on this
phone gives a 192 GiB VBO (32 contexts of 6 GiB) and 64 GiB for the objects' own addresses. Each imported object
uses its size there (aligned to 1 MiB from 1 MiB up), so 64 GiB is far more than a guest's RAM.

### 4.2 The routes considered

| Route | Verdict |
|---|---|
| **Guest pages through udmabuf, chunked** (chosen) | What the guest driver, Turnip and drm2kgsl already do (`MSM_BO_GUEST_ALLOC`); no copy; no kernel setting changed. Needs the VBO fix above and the split for udmabuf's limits. Unproven until `gpuctl` passes on the phone |
| **Host-allocated memory** (KGSL `GPUOBJ_ALLOC`, or a `/dev/dma_heap/system` / `qcom,system` buffer imported), mapped into the guest as a host blob (`BLOB_MEM_HOST3D`, `MAP_BLOB`) | Not built. It would not have avoided the failure (same address allocation). drm2kgsl at this pin has no host allocator for buffer objects (`GEM_NEW` without `MSM_BO_GUEST_ALLOC` is refused with ENOTSUP; `kgsl_alloc_thp_bo` and `kgsl_alloc_arena_bo` are left in the file uncalled), the guest's Turnip and `DroidVMVirtioGpu3D.cpp` allocate from guest RAM, and under xnuhost a host buffer would have to be placed in the guest's physical window, which is the RAM memfd (today only the 8 MiB pool is). It is the route to build **if `gpuctl routes` shows the udmabuf import failing with a small VBO while a heap or `GPUOBJ_ALLOC` passes**: `routes` tests all three so that run decides |
| **Raising `size_limit_mb` and `list_limit` as root** | Possible, not used. Both are `module_param(..., 0644)` in `drivers/dma-buf/udmabuf.c` ([Samsung's kernel@809f7ed](https://github.com/samsung-sm8650/android_kernel_samsung_sm8650/blob/809f7edaad95be2f60ce09f577fe5104d8940214/drivers/dma-buf/udmabuf.c)), so root can write `/sys/module/udmabuf/parameters/*` on a built-in udmabuf (not tried on the phone; SELinux may still refuse the write). It is a system-wide setting that lets every process with `/dev/udmabuf` (crw-rw-rw- here) pin more unevictable shmem per buffer; xnuhost can be killed, so the restore would have to be the fork's stop path on every exit; and `list_limit` would have to be 65536 for a 256 MiB blob of single pages. The split needs none of that |
| One udmabuf of all guest RAM, bound by offset | Refused by the kernel (several GiB against 64 MiB); it would also pin all of guest RAM |

## 5. Guest kernel (`kernel/patches/oneios-hosted`)

Delivered in the hosted kernel, not as a kext:

- `0005-gpu-3d.patch`: under `#if XNU_HOSTED`, `oneios_board_late_start` calls `oneios_gpu3d_start` (weak default).
- `oneios-tool kernel gen gpu`: a board archive of the hosted build only (`kernel/build-hosted.sh` adds it to the board's
  archives of the build's device repository and `liboneiosgpu.a` to the force-loaded archives; was `gpu/build-oneios-gpu.py`). It compiles `gpu/OneiOSGpu.cpp`
  and, unchanged from `external/UniXNU-droidvm/package/`, `DroidVMVirtioGpu.cpp` (the transport) and
  `DroidVMVirtioGpu3D.cpp` (contexts, blobs over guest pages, fenced submissions, `droidvm_virtgpu_call`).
- The transport is compiled with `DROIDVM_VIRTIO_GPU_DYNAMIC=1`: its queues and command buffers (about 9 MB) are one
  wired allocation at start, not kernel bss. With them in bss the kernel's `__DATA` was 10.4 MB and did not fit the
  collection's stock layout (fable-prelink); it is 1.6 MB now.
- Boot arguments: `vgpu-3d=0` leaves the 3D half off; `vgpu-selftest=1` runs one context through the host at boot
  and logs the stage it reached (`oneios-gpu: selftest stage 8 ...` is the whole way: capset, context, response
  buffer mapped from the pool, `GET_PARAM(GPU_ID)` answered).

Checked: `HOSTED_OUT=gpu kernel/build-hosted.sh` from scratch builds and seals the kernel with the archive
(`_oneios_gpu3d_start`, `_droidvm_virtgpu_call`, `DroidVMVirtioGpu::start` defined in `xnu.macho`).

### 5.1 Metal's kernel side: NativeAdreno (native-adreno, 2026-11-11)

In the same archive (`liboneiosgpu.a`; `ONEIOS_GPU_ADRENO=0` in the build's environment leaves it out and only
compiles it; `build/oneios-gpu/adreno/status.json` says which). No kernel patch links it: `oneios_gpu3d_start` calls
`oneios_adreno_start`. `0024-gpu-pool.patch` is the one kernel change (below).

| Object | From | What |
|---|---|---|
| `NativeAdrenoPublish`, `NativeAdrenoUserClient`, `NativeAdrenoSubmit`, `NativeAdrenoMemory`, `NativeAdrenoCpu`, `AdrenoPM4.kit` | `external/NativeAdreno`, `external/AdrenoPM4`, built by Droid-VM's `build-droidvm-gpu.py` run up to its accelerator step (its edits to Publish and Memory included) | `AGXDeviceUserClient` (the user client), the published `NativeAdrenoGpu` service, execbuf and memory |
| `DroidVMGpu` | `external/UniXNU-droidvm/package/DroidVMGpu.cpp`, from a staged copy with four changes (`staged/gpu.rs` of `oneios-tool kernel gen gpu`) | NativeAdreno's hardware classes never attached; the publish; the accelerator's registration |
| `NativeAdrenoAccelerator.late` | `external/NativeAdreno/NativeAdrenoAccelerator.cpp` with `external/NativeMetal/OriginalAcceleratorABI.h`, staged since a56-gpu (2026-11-24, `staged/gpu.rs` `ACCELERATOR`: the A56 accelerator's open types and CPU-composition filter, hooks that answer false for the Adreno one) | `AGXAccelerator`, a subclass of the collection's `IOAcceleratorES`; its static initializer is out of `__mod_init_func` and runs after IOGPUFamily has loaded |
| `IOAcceleratorES-bindings`, `IOAcceleratorES-originals` | generated from `gpu/IOAcceleratorES-24A446-v54.json` | the parent's constructor and base destructor as stubs `bti c; b <name>.original`, its metaclass as an absolute symbol |
| `OneiOSAdreno` | `gpu/OneiOSAdreno.cpp`, `gpu/OneiOSGpuChoice.h` | the start (since a56-gpu, 2026-11-24: which accelerator, from the DRM capset's context type and `oneios-gpu-amd`: [a56-gpu.md](a56-gpu.md) 5), the bound-parent check, the superclass slide, the self-test, weak stand-ins for sheng's display hand-off and log export |

**The binding.** Apple's `AGXG18P` is not in the collection, so the names `AGXAccelerator` and `AGXDeviceUserClient`
are free. The parent is `IOAcceleratorES` of `com.apple.iokit.IOGPUFamily` (a root of `kernel.kc`), read from the
iPhone18,2 kernelcache by `oneios-tool prelink classes`: metaclass `0xfffffe000b976c78`, 136 bytes, 168 slots of which
only 0, 1 and 7 are its own (so a plain `IOService`, as `OriginalAcceleratorABI.h` declares and as on the iPad);
the protected constructor at `0xfffffe000a04bc50` and the base destructor at `0xfffffe000a04bcc0` (0x78 and 8
before the complete destructor; read from the code: the constructor calls IOService's with the caller's metaclass
and stores the vtable, the destructor is `bti c; b IOService::~IOService`). The build refuses a class of another
shape. XnuPrelink retargets the two stubs (`kernel.kc.prelink.json`, `native_original_branches`, owner
`com.apple.iokit.IOGPUFamily`). The metaclass symbol's value is the link address, so under xnuhost's slide
`OneiOSAdreno.cpp` checks that the live `IOAcceleratorES` is the bound one and gives `AGXAccelerator`'s metaclass the
slid superclass before `OSMetaClass::postModLoad` (as `aes/` and `display/` do). The three XNU hooks Droid-VM's
board needs are already in this kernel's board series: `OSMetaClassAdoptSuperclass` (the accelerator's chain becomes
`AGXAccelerator -> IOGPU -> IOAcceleratorES`, the user client's `AGXDeviceUserClient -> IOGPUDeviceUserClient`, so the
sandbox profiles match them as Apple's), the sandbox grant (`NativeSandboxGrantProcess`), `native_pmap_user_mappings`.

**The start.** `oneios_board_late_start` (bsd_init) -> `oneios_gpu3d_start` -> `oneios_adreno_start` ->
`sheng_gpu_power_probe` (DroidVMGpu.cpp), which publishes NativeAdreno, loads IOGPUFamily and registers
`AGXAccelerator` on the platform expert with `MetalPluginName = NativeAdrenoMetal`,
`MetalPluginClassName = NativeAdrenoMetalDevice`, `IOGLESBundleName = AppleMetalGLRenderer` and
`NativeSandboxGrantProcess`. It runs on bsd_init's thread, not on a thread of its own as in Droid-VM: registering a
class holds OSMetaClass's lock until `postModLoad`, which takes the kext lock, and a kext load on another thread
holds the kext lock and waits for the class lock. With the display archive loading IOMobileGraphicsFamily right
after this start, the first boot of the two together hung at accelerator stage 2. (Every archive that registers a
class this way, `aes/`, `keystore/`, `display/` and this one, has that window against a kext load on some other
thread; none was seen.) Boot arguments:

| Argument | |
|---|---|
| `oneios-gpu-metal=0` / `=1` | never / always publish (the Adreno accelerator). Not given: published when the host's virtio GPU offers 3D (`oneios_gpu3d_state` 3), so not on the PC. Since a56-gpu (2026-11-24) the start reads the DRM capset's context type: one that is read and is not MSM (the A56's AMDGPU) never gets this accelerator, whatever this argument says (`oneios-adreno: no Metal accelerator: the host's DRM context type is 2 (AMDGPU), not MSM; ...`), nor does a boot with `oneios-gpu-amd=1`; on an MSM capset the rule is unchanged. Droid-VM's `droidvm-gpu-metal` is read when this one is absent. iOS 16.5 (20F66) sessions pass `=0` (docs/a56.md): that build's stock Metal opens the accelerator as an IOGPU device client (type 1), which NativeAdreno refuses (`0xe00002c7`), and backboardd had a Metal device that could not draw. Without the accelerator the panel is still black for another reason: iOS 27's IOMobileGraphicsFamily refuses 20F66's swap record (kernel 0072). **2D sessions (2026-11-30):** the default boot arguments carry `droidvm-gpu-metal=1` (publish whatever the host offers), so a session that opened no renderer (`gpu=2d`, or `gpu=auto` falling back: no udmabuf on a 4.14 kernel, KGSL refused) gave every Metal client a device that refused its opens; xnuhost now adds `oneios-gpu-metal=0` then (`config::two_d_metal_off`, line `gpu: 2D: oneios-gpu-metal=0: no Metal accelerator; CoreAnimation composites on the CPU`) unless the boot arguments name `oneios-gpu-metal` already. A 3D session (the S24 Ultra's default) never reaches it. Phone-booted on the Xiaomi Mi A3 ([laurel-sprout.md](laurel-sprout.md) 7) |
| `droidvm-gpu-clients=a,b,...` or `*` | the processes besides `backboardd` that get a Metal device: the grant of the user client (DroidVMGpu.cpp `grantedProcesses`) and, since `0039`, the plug-in's `NativeAdrenoMetal.clients`, which the kernel writes beside the bundle at every boot from the same list (`oneios_gpu_client_list` in `gpu/OneiOSAdreno.cpp`). Forms: a name, `X*`, `*X*`, `@apps`, `*`. Not given: `*`, every process (since 2026-11-12, the owner's decision; before: `WidgetRenderer_Default,*Poster*,iconservicesagent,SBRendererService`, and SpringBoard, the apps, the keyboard and WebKit drew on the CPU). The default is in the kernel, not in xnuhost's boot arguments: the image's `overlay/userland/xnuhost.conf` carries its own `boot-args`, which replace xnuhost's default, so only a kernel default reaches every image without a new image or seed; empty: `backboardd` alone |
| `oneios-gpu-plugin-clients=...` | a test: the plug-in's list alone (the processes it names ask for a device; the grant decides for the names it holds, the sandbox for the rest). Not given: the list above |
| `vgpu-3d=1` | what `GETPARAM(DEFAULT_3D)` answers the plug-in (DroidVMVirtioGpu3D.cpp reads it with default 0; `vgpu-3d=0` also turns the driver off) |
| `oneios-gpu-read-wait=1` | a test switch (widgets, 2026-11-13; off by default): the render server's command buffers wait, as they name the IOSurfaces they sample, for other processes' GPU work begun before them that writes those surfaces (the driver's own `awaitWriters`, at most 100 ms: what a newer plug-in asks for and this pin does not). One line at the render server's first surface ticket: `oneios-gpu-read-wait: on ...` or `off`; its waits are `oneios-gpu-sync`'s "reads that waited for writers" |
| `oneios-adreno-selftest=1` | after the publish: IOKit's match of `IOAcceleratorES`, an in-kernel open with type `0x4149`, `GETPARAM(ABI_VERSION)` through the tunnel; two `oneios-adreno: selftest:` lines |
| `oneios-gpu-amd=1` | (a56-gpu, 2026-11-24; xnuhost adds it when, and only when, it picks its amdgpu renderer) with 3D and an AMDGPU DRM capset: the Galaxy A56's accelerator instead of the Adreno one: the same `AGXAccelerator` with `MetalPluginName` `OneiOSRadeonMetal`, `MetalPluginClassName` `OneiOSRadeonMetalDevice`, `OneiOSDrmContext` `amdgpu`, serving open type `0x4149` (and the plug-in's markers) alone; published whatever `oneios-gpu-metal` says (20F66's `=0` is against the Adreno accelerator only). With anything else (no 3D, an MSM capset): nothing, never the Adreno accelerator. Not given or `=0`: the rule above. [a56-gpu.md](a56-gpu.md) 5, `gpu/OneiOSGpuChoice.h` |
| `oneios-gpu-amd-cpu=a,b,...` | the processes that keep CPU composition on the A56's accelerator: its five discovery keys (`MetalPluginName`, `MetalPluginClassName`, `IOGLESBundleName`, `IOGLESMetalBundleName`, `IOGLESDefaultUseMetal`) read as absent there, as Jesvi-iOS's kernel does for its "incompatible core renderers". Not given: `backboardd,SpringBoard,mediaserverd,PosterBoard,CollectionsPoster,WeatherPoster,SBRendererService,MobileSlideShow`; empty: none (the test of backboardd on that Metal); `X*` a prefix, `*` every process. One `oneios-gpu-amd: NAME[PID] kept off the Metal plug-in: KEY hidden (oneios-gpu-amd-cpu); ...` line for each of the first 32 processes. With `oneios-gpu-amd-gl=1` they see `IOGLESBundleName` (only the four Metal keys hidden). No effect on the Adreno accelerator |
| `oneios-gpu-amd-gl=1` | (the A56 GPU port's GL stage, 2026-11-25; [a56-gpu.md](a56-gpu.md) 4a) on the A56's accelerator: `IOGLESBundleName` `OneiOSRadeonGL` (the A56's OpenGL ES, `userland/metal-amd/gl`) for every process instead of `AppleMetalGLRenderer`, and the `oneios-gpu-amd-cpu` processes see it, so backboardd's CoreAnimation composites on OpenGL ES (no Metal device: its GL renderer). xnuhost adds it with `oneios-gpu-amd=1` when the gpuaddon carries `OneiOSRadeonGL.bundle`; `=0` or not given: as before. Rule: `gpu/OneiOSGpuChoice.h` `oneios_gpu_gles_bundle_for`, `oneios_gpu_cpu_hides` (`test_choice.c`). No effect on the Adreno accelerator |

**How iOS finds the plug-in (`0031-gpu-addon-mount.patch`).** Metal loads
`/System/Library/Extensions/<MetalPluginName>.bundle`. That folder is on the sealed system volume, so UniXNU's
`native_gpu_addon_prepare` shows a Data folder over it as a read-only bindfs union, after the Data seed is unpacked and
before launchd. Before 0031 that never happened here: the mount wanted `sheng-gpu-addon=1`, which no session passes, and
looked in `/private/var/ngpu/addons`, while the image hook places the bundle in `/private/var/oneios/addons/Extensions`.
Nothing logged it, so `backboardd` simply had no Metal device and CoreAnimation composited on the CPU (phone, 2026-11-11:
no `AGX*` user-client call from backboardd). Now:

- The mount is on by default in the hosted kernel; `sheng-gpu-addon=0` turns it off.
- The source is the Data seed's folder, or `/private/var/ngpu/addons` if a GPU addon was handed to this boot:
  `kernel.kc.gpuaddon` beside the kernel (`userland/metal/build.sh addon` makes it as
  `out/userland/NativeAdrenoMetal.gpuaddon` with its `.cdhashes` list, xnuhost passes it on — or falls back to
  the runtime's `kernel/<build>/gpuaddon`, else `kernel/gpuaddon`, with its `.cdhashes`, when the image set has none
  and every plug-in in it names the set's build in its `oneios-target` (`runtime/xnuhost/src/addon.rs`) — and
  `native_ram_block_gpu_addon` in `gpu/OneiOSAdreno.cpp` finds it). The kernel writes its files into Data first, so a
  rebuilt plug-in needs no new seed. Its CDHashes must still be in the image's `overlay/userland/owner-trust.json` (or
  folded in from `<runtime>/kernel/gpuaddon.cdhashes` on the runtime fallback).
- The grant was not the gate for `backboardd`: `grantedProcesses` always names it. The other Metal clients are granted by default too (table below). Naming them was not enough: with both class chains adopted the sandbox decides the open, and the iPhone's profiles refused `iconservicesagent` every open (`0xe00002e2`, the home screen without icons). `0033-gpu-grant-decides.patch`: the grant decides for the processes it names; the rest are the sandbox's, as before.

Log lines (always on):

```
oneios-gpu-addon: boot addon: -1 files (-1 none), 0 written, 0 unchanged, 0 failed, last error 0
oneios-gpu-addon: /private/var/oneios/addons/Extensions over /System/Library/Extensions: stage 5, status 0 (...)
oneios-gpu-plugin: backboardd[53] code signature of NativeAdrenoMetal: error 0
oneios-gpu-plugin: backboardd[53] library validation of NativeAdrenoMetal: error 0
oneios-gpu-open: backboardd[53] AGXAccelerator type 0x4149 -> 0x0, AGXDeviceUserClient
```

Since `0039` (gpu, 2026-11-12; built, not yet run), three more:

```
oneios-gpu-list: /private/var/oneios/addons/Extensions/NativeAdrenoMetal.clients "WidgetRenderer_Default,...": written (0)
oneios-gpu-text: iconservicesagent[95] no-device device: Vulkan(VkResultCode(-3))
oneios-gpu-askers: backboardd 3, SpringBoard 2, iconservicesagent 1, ...
```

`oneios-gpu-list` is the plug-in's list as the kernel wrote it for this boot (`unchanged (-1)` when the file already
held it). `oneios-gpu-text` is one text row a process's plug-in streamed (its reason for having no device, the render
server's phase lines), whole; before 0039 each character was an `oneios-gpu-open` line of type `0x414770cc`.
`oneios-gpu-askers` (with the GPU report, when it changes) names the processes that read the accelerator's
`MetalPluginName`, the first twelve, with counts: who asked for a Metal device. A process that asked and has no line in
`oneios-gpu-clients` got no device (the list did not name it, the open was refused, or the device failed: its
`oneios-gpu-text` line says which).

**The boot addon carries more than the Metal plug-in (hosted 0090, 2026-11-23).** `oneios-tool ios addon OUT --metal
out/userland/NativeAdrenoMetal.bundle --camera out/userland/camera` writes one sidecar with both (`addons/...` and
`camera/MediaCapture/H9ISP.mediacapture`) and `OUT.cdhashes`; `oneios-tool phone addon OUT` stages it as
`image/kernel.kc.gpuaddon` with the phone's `owner-trust.json` plus those CDHashes. 0031 now takes
`/private/var/ngpu/addons` only when the addon has files under `addons/` (before 0090: any addon), so a camera-only addon
leaves the seed's Metal plug-in in place; `oneios-camera-addon: boot addon: N files (-1 none), C of the capture plug-in
(camera/), M of the Metal plug-in (addons/)` says what this boot's addon held. `phone addon --remove` takes it away.

**An image made on the phone gets the Metal plug-in from the runtime (2026-11-24).** Before this, the phone's Make
iOS image (`serve make-image`) placed no plug-in (the app gives none, the runtime carried none), and iOS composited
on the CPU unless a developer staged the boot add-on from the Mac. Now a release's runtime carries the bundle and
the capture plug-in in `lib/guest/` (`scripts/release/release.sh` builds them from HEAD; `runtime/package.sh`
`METAL_DIR`, `CAMERA_DIR`; [releases.md](releases.md)), and `make-image` seeds the staged runtime's into the image
when the bundle's `oneios-target` is the image's, with their CDHashes in `owner-trust.json`
([image-format.md](image-format.md), "The Metal plug-in of an image made on the phone"). The same log lines as
above prove it on such an image: `oneios-gpu-addon: ... stage 5`, `oneios-gpu-plugin: backboardd[N] code signature
of NativeAdrenoMetal: error 0`, `oneios-gpu-open: backboardd[N] AGXAccelerator type 0x4149 -> 0x0,
AGXDeviceUserClient`.

**A runtime update brings its plug-in to an image made before it (issue #86, 2026-11-28).** Before this, an image kept
the plug-in its Data seed was made with, whatever runtime booted it: on an SM-S928B an image made on v0.1.36 (whose
metal2vulkan-rt plug-in refused the blur over `BGR10_XR`, issue #81) and booted by v0.1.38 (whose plug-in has the
fix) still ran v0.1.36's plug-in (`oneios-gpu-addon: boot addon: -1 files (-1 none)`: nothing replaced the seed's;
the same seed and a Data store carried on from the #81 boots), and backboardd aborted three times with `Metal failed
to build render pipeline`. xnuhost had a fallback to the runtime's `kernel/gpuaddon` (v0.1.39), but no release
carried one. Now `scripts/release/release.sh` packs each plug-in it builds also as the runtime's boot addon
(`runtime/package.sh` `METAL_BOOT_ADDON=1`: the default build's `NativeAdrenoMetal.gpuaddon` as `kernel/gpuaddon`,
24A446's as `kernel/24A446/gpuaddon`, each with its `.cdhashes`; about 9.5 MB each), and xnuhost, when the image set
has no `kernel.kc.gpuaddon`, takes `kernel/<the set's build>/gpuaddon`, else `kernel/gpuaddon`, only when every
`addons/*.bundle/oneios-target` in it names the set's build; its CDHashes join this boot's trust cache
(`imageset.rs` `trustcaches_trusting`), so the image's `owner-trust.json` is not rewritten. The kernel writes the
addon's files into the Data store at every boot and mounts them instead of the seed's (0031, 0090). An image of
another build (the A56's 20F66) keeps its own plug-in. Log lines (xnuhost, always on):

```
gpuaddon: /data/runtime/kernel/gpuaddon: N bytes, 2 CDHashes trusted, plug-ins for iPhone18,2 24A446 (the runtime's; the image set has no kernel.kc.gpuaddon): they replace the Data store's
gpuaddon: .../kernel/gpuaddon: its NativeAdrenoMetal plug-in is for "iPhone18,2 24A446", the image set is build 20F66: the runtime's add-on left out (the image's own plug-in stays)
```

and in the guest `oneios-gpu-addon: boot addon: N files ...` (N > 0, written or unchanged) and `oneios-camera-addon: ... M of the Metal plug-in
(addons/)` with M > 0. Host-tested (`addon::tests`, `runtime/package/test.sh`); not booted on a phone yet: the proof on
an image made by v0.1.36-v0.1.38 is the lines above and backboardd with no `sheng-exit ... Metal failed to build render
pipeline`, SpringBoard 9 of 9.

**What the camera needs (fix-camera-preview-stream, 2026-11-23).** cameracaptured's capture graph (CMCapture,
CMImaging) is a Metal client; on the phone (main 44d9c49) two answers of the frontend at b0d6a07 stopped it, and
cameracaptured crashed (SIGSEGV) about 2 s later, again at each restart. Both are fixed as text edits of the staged
frontend (`oneios-tool ios metal-stage-edit`, `frontend_camera_edits` in `crates/oneios-ios/src/metal.rs`; build.sh's
stage step prints one `metal: staged ...` line for each):
- `native-metal: heap refused: resource options: ... UndefinedValue { ty: "MTLResourceOptions", raw: 6291968 }`, then
  `Fig assert: "_heap" ... Failed to allocate metal heap` (FigMetalAllocator.m:878): FigMetalAllocator's heaps set bits
  21 and 22 (0x600000 over `0x200`, tracked), which metal2vulkan's `ResourceOptions::from_raw` refuses (it takes only
  bits 0-9 and the private bit 24). The frontend now takes such bits off for heaps, heap buffers, buffers, no-copy
  buffers, texture descriptors and heap size queries (`nbKnownOptions`), and says each new set once:
  `native-metal: heap options 0x600200: bits 0x600000 are not Metal's known ones; made without them`. [U] what the
  two bits ask Apple's driver for; the heap works without them.
- `native-metal: missing NBLibrary newFunctionWithName:constantValues:pipelineLibrary:error: (answered nil)` and
  `Fig assert: "function" ... function is nil` (FigMetalContext.m:565): CMImaging's `-[FigMetalContext
  computePipelineStateFor:constants:additionalPipelineOptions:reflection:]` (read in the 24A446 cache) makes each compute
  function with that selector when it has a pipeline library. NBLibrary answers it (and its `completionHandler:` form)
  with the function `newFunctionWithName:constantValues:error:` makes; the pipeline library is not used.
- (2026-11-25, fix/s24-fps-heat-camera, ported from Droid-VM/NativeMetal 3c46b5e, MIT) A SIGSEGV at 0 in
  `nmb_compute_pipeline_reflection` (`Function::clone`): `newComputePipelineStateWithDescriptor:options:reflection:error:`
  retries a kernel that reads an unset function constant with those constants zero, but held the rebuilt function in
  the retry's block alone; ARC freed it at the block's end and the reflection read it. Droid-VM's cameracaptured died
  so at its CCPortrait precompilation every boot. The eleventh edit declares the rebuilt function before the block.
  That it is our "cameracaptured restarted" of 2026-11-23 is a guess: ReportCrash's log names the function if so.
Tested: the edits' unit test (`cargo test -p oneios-ios`), and on the build laptop `userland/metal/build.sh` staged all ten
edits (one `metal: staged ...` line each). **Built:** the laptop's Mesa step stopped before the frontend was
compiled (2026-11-23), in `ir3_lexer.c` (`use of undeclared identifier 'Dl_info'`, `disk_cache.h:86`): the laptop's flex 2.6.10 writes
`#define _POSIX_C_SOURCE 1` into the lexer, and Darwin's `dlfcn.h` then hides `Dl_info` and `dladdr` (`_DARWIN_C_SOURCE`
would show them). Not caused by these edits. Fixed since (031edda: Mesa's cross c, cpp and objc args get
`-D_DARWIN_C_SOURCE`, a `metal: staged ...` line): on 2026-11-24 the laptop built the whole bundle from main c62f974
in 7 minutes with its work in `out/metal` (Turnip set up again; CDHashes `acba1d3c...` NativeAdrenoMetal,
`1078358a...` libvulkan_freedreno.dylib), and the capture plug-in after it.
The stage step also stopped at once in a fresh `METAL_WORK` (the Turnip trace patch was applied before the Mesa
clone); `build.sh` applies it after the clone now.

**What the camera needs, on the S25 Ultra (2026-12-09; phone-booted, see below).** On 24B156 (`cam4`,
`out/session-logs/cam4`) the preview runs but three Metal answers of the frontend stop CMCapture and CMImaging. They are
fixed as more text edits of the staged frontend (`camera_capture_edits` in `crates/oneios-ios/src/metal.rs`, one
`metal: staged ...` line each), with two new bridge calls:
- `SoftISPKernelWithFunctionConstants.m:508`, `H13FastDemosaicShaders.m:52`, `H13FastRawScaleStage.m:275` and
  `SoftISP signalled err=-73633`: before it gives a function constant a value, SoftISP reads the function's
  `functionConstantsDictionary` and checks each constant's type and index (read in the 24B156 cache). NBFunction did
  not answer it, so every SoftISP kernel was refused before it was made. NBFunction now answers it with
  `MTLFunctionConstant`s (name, type, index, required) from rt's reflection, through the bridge's
  `nmb_function_constant_count` and `nmb_function_constant_at` (`abi/shader.rs`; the frontend declares them weak, so
  the legacy bridge still links and answers nil, said once). The dictionary is cached on the function.
- `CMIStyleEngineProcessor.m:508 "_textureCache" - Unable to create a metal texture cache`: CMImaging's
  `CMIMetalResourceCache` makes an `MTLResidencySet` (`newResidencySetWithDescriptor:error:`) at init and gives up
  without one; the device did not answer it. `NBResidencySet` keeps its allocations (a weak table: add, remove,
  contains, count, allocatedSize); committing and requesting residency do nothing, since every allocation of this
  bridge is resident. Queues and command buffers take residency sets and do nothing with them.
- `FigMetalContext.m:565 "function is nil"` (the portrait prewarm's `_downscaleGaussian3x3`, `_gaussianFilter3x3`) came
  with no runtime line: three refusals of `newFunctionWithName:constantValues:error:` before the runtime sees the
  function (the constant values' ABI, a constant type the frontend does not size) were silent. Each is now said
  (`native-metal: specialized function NAME refused: WHY`, 64 times at most); the runtime's own refusals already were.
  Its cause is not known yet: the next boot's line names it.

Tested: the edits' unit tests (`cargo test -p oneios-ios`: they apply once each to the pinned frontend), `oneios-tool
build guest metal-rt check` and `abi_smoke` (the fixture `fcfold` answers one constant `mode`, int, index 0, required;
a function without constants answers none; index 1 is refused), and the census, which now reads every function's
dictionary and makes a function that declares constants specialized with each zero (`m2v-rt-check --census` prints
`constants: N declare, M dictionaries refused`). Census of 24B156's QuartzCore (from `systemos.img`, Intel ANV),
before and after: kernels 41 ok, pairs 15 ok and 6 failed (the census's own `VertexAttribute` limit), the same; after,
8 of its 249 functions declare constants and no dictionary is refused; DesignLibrary's `SiriWaveArchive` kernel
declares one and is made specialized. Built on the Mac (`oneios-tool build guest metal --build 24B156 --component
stage,turnip,plugin,finish`, NativeAdrenoMetal CDHash `634e2d1f...`). SoftISP's own metallib (CMCapture, in `os.img`)
was not at hand for its census. Expected on the phone: none of the four asserts above; a `native-metal: function
constants of NAME refused: ...` line would name a function rt cannot reflect. Left: TARR's `EntryNotFound` (Vision's
Espresso library, 4 entries), a separate cause.

**The still photo's output buffer (2026-12-10; booted on the S25 Ultra, zm32).** At the first photo of zm31 (S25 Ultra, 24B156)
cameracaptured died: `-[CMMTLDevice newBufferWithIOSurface:]: unrecognized selector`, from NRFV4's
`-[UBProcessorV4 setOutput:]` (`-[BWNRFProcessorController _prepareProcessorForProcessingType:]`), through CMImaging's
`CMMTLDevice`, which forwards what it does not answer to the device. `newBufferWithIOSurface:` is Metal's SPI for a
buffer over a surface's memory. `camera_capture_edits` now adds it to the device: the surface's pages are imported the
way its textures already are (`surfaceBuffer`, the same cached import, so a buffer and a texture of one surface share
memory), page-rounded; a surface without a mapping, or an import the bridge refuses, is said in the log
(`native-metal: newBufferWithIOSurface: refused ...`) and answers nil. Tested: `cargo test -p oneios-ios --lib metal`
(15 passed; the edit applies once and the staged frontend has the method). zm32 (NativeAdrenoMetal CDHash `6409cb8a...`): no
`unrecognized selector` and no crash at the shutter; the photo reached NRF (`Processor set up for processing type '7'`,
`Add frame`). It stops next at `LearnedHRNRProcessor addFrame: bindTexture is nil`: the texture over the still frame (our
pool's 4224x3024 `420f`) is refused, `a texture at offset 512, rows 4224 bytes apart, does not lie in whole texels`.

**The surfaces the render server counts in use (2026-12-10; phone-booted on the S25 Ultra, zm38).** In the Camera's
VIDEO mode (`Video/BackTriple(1080p30_HDR10_AutoFPS,...)`: HDR10 video with an extended-range preview) backboardd's GPU
memory grew without bound until memorystatus killed the Camera and cameracaptured for `vm-pageshortage` and the recording
was lost. Two S25 Ultra boots show it: zm35 (`oneios-gpu-clients` backboardd 553+136 -> 1273+536 -> 1697+755 -> 1977+880
MiB in 30 s) and zm36 (522+120 -> 1174+503 -> 1545+693, Camera killed at 13:31:25). In both the growth starts with
`-[MSRHDRProcessing init] ... platform=0x6F726967` in backboardd. `oneios-gpu-kinds` then gains about 3 wired IOSurfaces
a second, each about 11.5 MiB (1180x2556 at 4 bytes a pixel), and as many own-task blobs of about 23 MiB (the
RGBA16Float image rt keeps for an extended-range texture, rt patch 0012). Everything goes back once
`-[HDRProcessor releaseResources]` runs (zm36 13:31:32). The cause, read in 24B156's QuartzCore:
`CA::HDRProcessorInternal::create_surface_with_forward_dm` tone-maps each video frame into a surface of its own pool. Its
pool walk skips every pooled surface for which `IOSurfaceIsInUse` answers yes (and any still referenced). It frees the
spare free ones, reuses a free one of the same format, size and protection, and makes a new surface when none is free.
The frontend (NativeMetal b0d6a07's `countUse`) counted every surface textured in backboardd in use for the texture's
whole life. A surface whose texture QuartzCore keeps therefore stayed in use for ever: the pool never reused it, never
freed it, and made a new one each time. Apple's driver does no such thing: `-[IOGPUMetalTexture
initWithDevice:descriptor:iosurface:plane:...]` only retains the surface. It does not count it in use. The pool relies
on that.

The fix (`SURFACE_USE_ONEIOS` and its pairs in `frontend_camera_edits`, `crates/oneios-ios/src/metal.rs`): a surface
import (`NBBuffer`) records `gpuWritten` once a commit's `writtenSurfaces` holds a texture of it (a render target, a
blit's destination, a shader write, a `useResource` write). Such a surface is one the render server makes and reuses
itself, as the HDR pool's are. From that commit on, every texture of it that a command buffer uses is counted in use only
from commit to completion, like the two-plane YCbCr surfaces since NativeMetal 0003. Its lifetime count is given back
only after the commit has taken its own, so the surface never drops out of use while earlier work of the queue still
reads it. A texture made later over such a surface starts out counted by command. Surfaces another process draws (an
app's layers) keep the lifetime count, because the render server only reads them. This changes no capability, format or
EDR setting. It is on by default on every device. Rollback: the boot argument `oneios-surface-use=ycbcr` (only the
YCbCr rule, as before), or `ONEIOS_SURFACE_USE` in a process's environment (`written`, `ycbcr`, `all`, `life`).

The lasting line (iOS's log, backboardd), every 10 s while a figure other than the textures made moved:
`native-metal: surface use (written): imports N (+made -freed), held H: in use U, GPU-written W; textures +T (by command
+C), lifetime counts given back +G`. The leak shows as `held` and `in use` growing together, with `oneios-gpu-kinds`
backboardd's wired IOSurface count. The proof on the phone: in VIDEO mode `held` and backboardd's `oneios-gpu-clients`
stay flat, `in use` stays at a few, `GPU-written` counts the pool's surfaces, and no `vm-pageshortage` kill comes. If
`held` still grows while `GPU-written` does not, the tone-mapper writes its surfaces some other way (the CPU, or a buffer
over the surface, which `writtenSurfaces` does not see). Tested: `cargo test -p oneios-ios --lib metal` (15 passed).
The edits apply once each to the pinned frontend, and `trace-metal-surfaces.patch` still applies after them with no
fuzz (`patch -F 0 --dry-run`, a new check in `the_frontend_edits_fit_the_pinned_frontend`). The bundle was built on the
Mac (`oneios-tool build guest metal --build 24B156 --out out/metal-surfuse`, NativeAdrenoMetal CDHash `602ff8ec...`,
libvulkan_freedreno `015e631a...`; the frontend has the line). Phone-booted in zm38 (S25 Ultra, `out/session-logs/zm38`): in VIDEO mode backboardd
stayed at `oneios-gpu-clients` 577+132 to 680+227 MiB (zm35 and zm36 climbed to 1977+880), the new line read
`native-metal: surface use (written): imports 19 (+0 -0), held 13: in use 4, GPU-written 13; textures +594 (by command
+594)` and stayed flat, no jetsam kill named the Camera for vm-pageshortage, and a 26 s video was recorded and saved
(its playback showed no picture yet, a separate problem). Not yet A/B-booted on the S24 Ultra.

**Phone-booted (S25 Ultra, 2026-12-09, `out/session-logs/cam5` and `cam6`).** With that plug-in (and the camera plug-in
of 12747c11) the four SoftISP asserts, `err=-73633` and the texture-cache failure are gone (0 lines each, against
dozens per boot before), and the preview still runs. The new line named the last refusal: `native-metal: specialized
function downscaleGaussian3x3 refused: constant kWeights2DRow0_half3 #0: type 43 is not qualified` (the same for
`gaussianFilter3x3`): CMImaging gives that weight row as `MTLDataTypeUShort3`, and the frontend's `constantBytes`
sized no 3-component vector. It now sizes them packed, as the bridge's `constant_bytes` reads them (types 5, 31, 35:
12 bytes; 18, 39, 43: 6; 47, 51, 55: 3; 83, 87: 24; one more `camera_capture_edits` pair). Booted (`cam6`): `function
is nil` 0 (8 before), no `specialized function ... refused`. With every camera function made, cameracaptured's GPU
memory grew to 279+66 MiB (`oneios-gpu-clients`) and memorystatus killed it at its stock 150 MB inactive limit every
~14 s (docs/userland.md, jetsam limits). Left: the photo (the Photonic engine's resource coordinator still fails, with
`BWInferenceNode ... err:-31710`), Vision's TARR `EntryNotFound`, `pixelSum.c:418` (353 a boot, from the 884-wide
preview).

**The photo's Photographic Styles kernel (2026-12-10; built and host-tested, not phone-booted).** On the S25 Ultra
boot of 2026-12-10 (`out/session-logs/2026-12-10/jetsam-0131/ioslog/ioslog.txt`) the still pipeline gave no photo:
`native-metal: compute pipeline refused: StyleEngine::Apply k=... StyleEngine::crg:53:01 ...: unsupported:
ArgumentBufferTextures; needs NotImplemented at function StyleEngine::Apply, block 130, instruction 1130` (36 lines),
then `CMIStyleEngineApplyStyle.m:524 - Error compiling shaders (err=-73465)`, `CMIStyleEngineProcessor.m:686`,
`CMISoftwareFlashRenderingStyleTransferV2.m:183` and `MIWB.m:284/396` with the same error. Cause, read from CMImaging's
`default.metallib` (24B156 `os.img`) and reproduced with the translator's CLI under the phone's constants: with
`crg` true the kernel reads its input from the argument buffer `crgTextures` (`input.m_texture`), and the plain
`[[texture(0)]] input` is declared only under `notCRG`, so it is removed; a `phi` at the edge of the valid region still
merges the member's handle with `input`. The translator called that a static candidate beside a heap handle and
refused the pipeline. rt patch 0044 makes a removed texture in such a merge the heap's null handle (Metal gives a read
through a removed argument no value), with the null element's index stored in the merge, never the static absent
handle. Of the 512 combinations of `StyleEngine::Apply`'s nine bool constants, 128 were refused before and none
after (lavapipe profile, `spirv-val` clean for the phone's set and for all-true). Tests:
`tests::engine_absent_heap_merge` (new) and the suites in `userland/metal/rt/README.md` (row 0044). Expected on the
phone: no `compute pipeline refused ... ArgumentBufferTextures`, no `Error compiling shaders (err=-73465)`, no
`MIWB.m:284` assert. Built on the Mac 2026-12-10 as `out/metal-ab/NativeAdrenoMetal.gpuaddon` (rt id
`c7007c736fce23deed851d94c896f716`, NativeAdrenoMetal CDHash `04f5906e983dd637c3476efbddb7511a3b5e4e66`).

**The movie's stabilized frames: drawing into a two-plane YCbCr surface (2026-12-10; phone-booted on the S25 Ultra
only, zm47 and zm48; not booted on the S24 Ultra).** zm42-zm45 (`out/session-logs/zm4*/ioslog.txt`, cameracaptured): every frame VideoStabilizationV2 draws
ended `native-metal: command buffer refused: drawIndexedPrimitives: indexed draw: a draw with AttachmentFormats is not
built` (zm44 869, zm45 796), each a `VIS: N. error -12782 ... generating drop`, and zm45's movie played solid green: the
frames VIS hands on were never drawn. The target is its output surface, `'x420' 1920x1080 plane 0 as format 543`
(`RGB10_420_2P`, 10-bit codes read as codes, the camera's zm45 `memory: Metal textures over IOSurfaces` line). Cause:
rt patch 0011 holds a texture over a two-plane surface in an `RGBA16Float` image of its own, decoded from the planes,
with no attachment usage and no copy back, while the bridge asked the pipeline's colour of format 543 as the
translator's `R32G32B32A32_SFLOAT` (`FormatEmulation::YCbCrRendered`, whose store into the planes the translator says
is not implemented): the pass's and the pipeline's formats differ, and rt refuses every draw. rt patch 0048 (row in
`userland/metal/rt/README.md`): such a texture of a format a pass renders (`ycbcr_renders`: unpacked 8- and 10-bit,
converted or codes, `RGB10_420_2P` 543 and `RGB8_420_2P` 540 among them) over planes of whole words gets the
attachment usage, and its copy back after a pass encodes the image into the planes with a second compute shader
(`ycbcr_encode.comp`: BT.709, chroma the mean of the 2x2 texels, video or full range; the inverse of 0011's read rules
within a code, not Metal's own store, which no rule states yet); the bridge makes the pipeline's colour of such a format
`RGBA16Float` (`abi::attachment_format`). A read-only texture's copy back stays dropped, so sampled camera frames are
not rewritten. The refusal line keeps a lasting detail: a draw refused for its formats now ends `(pipeline colors [..]
depth .. stencil .. samples N; pass colors [RGBA16_SFLOAT over 'x420' (10-bit 4:2:0, codes, video range)] ...)`. And
the `GM` row's `cv N/NM` counts the images rt converts (count and MiB per process, section 7's rows): zm45 named
`'420f' 2304x1650` as format 540 (29.0 MiB each) and `'x420' 1920x1080` as 543 (15.8 MiB each). Host tests: rt unit
tests 243 passed (2 ignored), `ycbcr::tests` 3 (the encode within a code of Metal's read, 8- and 10-bit, both ranges);
bridge check-build; the encode's SPIR-V `spirv-val` clean (vulkan1.3). Proof lines for the boot: no `a draw with
AttachmentFormats is not built` and no `VIS: ... error -12782` from cameracaptured while recording; `encoder: session N:
10 s: frames in` about 300 (30 fps) and a movie that is not green; `oneios-gpu-text: cameracaptured[..] GM ... cv N/NM`. Built on the Mac 2026-12-10 as
`out/metal-ycbcr-render/NativeAdrenoMetal.gpuaddon` (rt id `4d74e9d5c52d2cc3ca32d0460ad942f3`, NativeAdrenoMetal
CDHash `5f7b947e39a46ec85839851f1a37e1ae26935fee`, with the Turnip heap note). Booted zm47 and zm48
(`out/session-logs/zm47`, `zm48`, with the camera-nrf helper): 0 `AttachmentFormats is not built`, 0 VIS drops, and the
encoder coded real pictures (zm48 `encoder: session 3: 10 s: frames in 38, coded 38 (keyframes 2), 3318 KiB`; zm45
coded 3 KiB of green). The Camera was then killed by jetsam both times, by the converted images (next paragraph).
rt 0048 is on for every device: it fixes draws that were refused outright, and changes nothing for a texture no pass
renders into; the S24 Ultra has not booted it yet.

**One converted image per surface, half the bytes for code formats (2026-12-10; S25 Ultra only; built and
host-tested, not phone-booted).** zm47: jetsam killed the Camera (vm-pageshortage) 20 s after a photo was asked, cameracaptured at
2435+760 MiB, with `GM p 14/1069M u 1061M` and `GM cv 25/734M`; zm48 (video only): `GM cv 43/1263M` at startup and
`cv 60/1375M` while recording, the encoder down to 3 frames in 10 s, then the Camera and cameracaptured killed. The
movie pool is 8 surfaces and VIS's output pool 11, and zm47's `memory: Metal textures over IOSurfaces` lines show one
texture per surface import (64 surfaces, 64 textures of `'420f' 2304x1650` as 540): CoreVideo's texture cache makes a
new MTLTexture over a pooled surface each frame, and rt 0011 gave each texture an `RGBA16Float` image of its own, kept
until that texture went. (The GM `p` bytes are every rt pool allocation, Shared and Private, and `u` holds the
converted images, which are pooled: zm47's 1069 MiB were the 734 MiB of `cv` plus about 272 MiB of the camera's
FigMetalAllocator heaps and some buffers, not 14 allocations; `p`'s count is the 16 MiB units, and a 29 MiB image is a
long allocation of its own.) rt patch 0049 (row in `userland/metal/rt/README.md`): the textures over one surface with
the same planes, format, usage and swizzle share one image while one of them lives (`YcbcrSpec::surface`, the address
the bridge's import maps the surface at; `ycbcr::SharedImages` keeps weak references), each texture still decoding
the planes at its own uses, so the images follow the surfaces, not the frames; and a code format's image
(`RGB8_420_2P` 540, `RGB10_420_2P` 543: the texel is the planes' codes) is `RGBA8Unorm` or `RGB10A2Unorm`, every code
exact, half the bytes (a `'420f' 2304x1650` image 14.5 MiB, not 29; converted formats such as 500 stay `RGBA16Float`,
whose 1/2048 grid they need). The decode writes its storage image without a declared format and the encode reads the
sampled element by texel, so one pipeline each serves every held format; the bridge makes a pipeline's colour of such
a format the same held format. Both are opt-in boot words (docs/switches.md): `oneios-ycbcr-share=1` and
`oneios-ycbcr-narrow=1`, which the `galaxy-s25-ultra` host row adds (`runtime/bridges/hw/host_device.rs`); every other
device, the S24 Ultra first, keeps one `RGBA16Float` image per texture as before (rt's `DeviceOptions::ycbcr_share` and
`ycbcr_narrow` default off). Each Metal process's `OneiOS rt switches: ...` line ends `ycbcr_share=1 ycbcr_narrow=1`
where they are on (`0` where not). Rollback on the S25 Ultra: `boot-args-add=oneios-ycbcr-share=0
oneios-ycbcr-narrow=0` in the session's xnuhost.conf (a boot argument already named is not added again,
`config::add_boot_args`, so the row's `=1` words are left out; not booted).

**The boot-args read whole (2026-12-10, zm50).** zm50 booted the scoped build and every Metal process said
`OneiOS rt switches: ... bootargs=0 ... ycbcr_share=0 ycbcr_narrow=0` (9 processes), and the converted images grew
again (`GM cv 64/1578M t 64`): the S25 Ultra's boot-args are 1113 bytes (`xnuhost I boot-args: 1113 bytes`), and
the readers of `kern.bootargs` in the Metal add-on asked for at most 1023 (`char args[1024]`, two of them 1100), so
`sysctlbyname` failed with ENOMEM and every boot word of the add-on read as absent: on the S25 Ultra the host row's
words past that length (`oneios-ycbcr-share=1 oneios-ycbcr-narrow=1`, and any switch set in xnuhost.conf) were
ignored. The readers (`RtSwitches.inc`, `CommandPoolRow.inc`, `CompileDeadline.inc`, `DisplayLinks.inc`,
`DisplayWide.inc`, `KeepRoom.inc`, `PrewarmSwitches.inc`, `ScreenRecord.inc`, `ShaderFix.inc`, `SnapshotFormat.inc`,
and `userland/helpers/oneios-oslog.m`) now take 4096 bytes, all the kernel keeps (4095); the camera plug-in already
read it whole. The same day the readers that `oneios-tool ios metal-stage-edit`
(`tools/oneios-tool/crates/oneios-ios/src/metal.rs`) writes or edits in the pinned NativeMetal sources take 4096 too:
the render server's surface-use switch (`oneios-surface-use=`, `surfaceUseMode`), the plug-in's `ca-triple-buffer=1`,
`bootArgSet` (its QuartzCore branch switches) and `sheng-tu-debug=`, and the frontend's `sheng-gpu-sample=1`
(`boot_args_plugin_edits`, `boot_args_frontend_edits`; each asked for 1023 or 1099). The brightness driver's
`drivers/brightness/BacklightMode.inc` (`oneios-bl-mode=0`, `oneios-bl-sync=1`, appended to the same plug-in) takes
4096 too. Still 1023 (listed, not changed here): the metal-amd backend (`userland/metal-amd/gl/gl_core.c`, three readers in
`userland/metal-amd/plugin/redwoodmetal.m`). A device whose boot-args are under 1024 bytes reads the same words as
before. The line now says the
length: `bootargs=1(1113 bytes)`. Not done: sampling the planes with no copy at all (a multi-planar `VkImage`
and `VkSamplerYcbcrConversion`): a YCbCr conversion needs an immutable sampler in the pipeline layout, and every
translated pipeline reads textures through set 1's shared bindless arrays (`crate::arrays`), which take no immutable
samplers; a per-plane view with the conversion in the translated shader is translator work (each sample site of a
two-plane texture lowered to two plane reads and the 0011 rules), not made today. Nor lazy heap backing: a heap is one
rt block of its whole size (`nmb_heap_new`), and placing resources in pages as they come needs sparse binding (whether the A830's Turnip offers it
here is not checked); the `GH` rows below say first whether heaps are the cost. Lasting lines: the
`GM` row's `cv N/NM t M` (N the images, M the textures over them: M far above N is sharing at work, M growing while N
stays is textures not released), and the `GH` rows (kinds of the pooled bytes: heaps, the three biggest, textures,
buffers). Host tests: rt unit tests 244 passed (2 ignored), `ycbcr::tests::holds_code_formats_in_half_the_bytes`;
bridge unit tests 9 and check-build; the decode's edited SPIR-V and the encode's `spirv-val` clean (vulkan1.3). Proof
lines for the boot: `OneiOS rt switches: ... ycbcr_share=1 ycbcr_narrow=1` in cameracaptured's log; its `GM cv N/NM t M` with N about the surfaces in use (tens, not growing with the
frames) and MiB about half per image (`'420f' 2304x1650` 14.5 MiB); no jetsam kill of the Camera while recording or
after a photo; `encoder: session N: 10 s: frames in` near 300; still 0 `AttachmentFormats is not built` and 0 VIS drops;
`GH heap ...` and `GH tex ... pbuf ... sbuf ...` beside each `GM` row. Built on the Mac 2026-12-10 as
`out/metal-ycbcr-share/NativeAdrenoMetal.gpuaddon` (both on by default on every device; booted as zm49), then, with
the words opt-in, as `out/metal-ycbcr-s25u/NativeAdrenoMetal.gpuaddon` (all 41 rt patches; rt id
`68e9991f532d9beda6086f74fa3dbd3e`, NativeAdrenoMetal CDHash `6422f9ffa7bad1f41771cfff3653a9247cdfd56e`, gpuaddon
sha256 `5c89e699a21d91f3ebb12e987ff98a85e6a11042581655b7ebd8d28677f8eb63`), which needs an xnuhost with the host row's
words (`out/runtime-ycbcr-row/bin/xnuhost`, sha256
`3760ff286a6e2491b1292b751be29f19ec6789bf5e5492e4aa3d0e1f94e71c6d`).

**The surfaces under the converted images (2026-12-10, zm51).** zm51 booted `out/metal-bootargs` (the switches read:
`bootargs=1(1114 bytes) ycbcr_share=1 ycbcr_narrow=1` in every Metal process; 0 refusals, 0 VIS drops) and the
converted images still grew with the textures, one each: cameracaptured `GM cv 24/353M t 24`, then `cv 87/1058M t 87`
in the Camera's VIDEO mode (narrow halved the bytes: 87 images in 1058 MiB), recording at 38 then 3 frames in 10 s.
What the log shows (iOS's log of zm51): the camera plug-in's texture line counts each IOSurface ID once and every
texture made, and said `'x420' 2152x1540 plane 0 as format 543 ...: N surfaces, N textures` at N = 1, 2, 4, ... 64
between 17:41:02 and 17:41:34, with textures equal to surfaces each time: every texture was over a surface no texture
had been made over before, and no surface got a second texture. So there was nothing to share, and the share key (the
import's address) was not what failed: the frontend keeps one import per surface (`surfaceBuffer`, keyed by ID,
address and size). rt 0049's premise, a new texture over a pooled surface each frame, does not hold for these textures;
the textures are one per surface, and the surfaces are new. The 2152x1540 'x420' surfaces are
`Back_PrimaryScaler_BufferPool`'s (made at 17:41:02 at the switch to VIDEO, 8 buffers, 75.9 MiB), filled by the camera
plug-in's hub, which takes them with `CVPixelBufferPoolCreatePixelBuffer` (`ocp_acquire`) and skipped no busy one
(`stream Back Camera: stopped (... 0 in-use skips)`): 64 IDs from a pool of 8 in 32 s means CoreVideo's pool made at
least 64 buffers, so buffers were not given back to it (held downstream: by the recording's encoder backlog at 3
frames in 10 s, or by whoever keeps the Metal textures over them), or it freed and made them again. Which of the two is
not in the log (a guess either way); the camera plug-in's pool line ("the pools 1629 MiB in 51") counts pools made, not
the buffers each pool made, and the camera side can say it (a count of new surface IDs per pool). Each new surface's
texture keeps its image (and, through its import, the surface) until its owner releases the texture. Fixed and added
here, the same day: the frontend names a two-plane surface's import by its IOSurface ID (`textureOnSurface` calls the
rt bridge's `nmb_buffer_set_surface_id`, weak; `oneios-tool ios metal-stage-edit`'s `surface_heap_frontend_edits`), and
the bridge keys rt 0049's shared images on it (bit 63 set, apart from addresses; the mapped address where no ID was
given), so two imports of one surface at two addresses share too. rt patch 0050 counts what the row could not say:
`Device::ycbcr_surfaces` (the distinct surfaces under the live two-plane images, and those images) and
`Metrics::converted_images_freed`; the bridge's census words 17-20 carry them with the textures the process holds
(made, not released). The lasting row, after each `GM` row: `GY cv 87 s 87 t 87 h 87 f 12` (`CommandPoolRow.inc`): cv
the images over named surfaces, s their surfaces (s == cv: one image to a surface, all the sharing there can be), t the
textures over them, h those the process still holds (t > h: released textures still in rt's work), f the images freed
so far (f still while cv grows: images never freed, their textures kept). Host tests: rt unit tests 244 passed (2
ignored); `tests::swizzle_usage` on lavapipe (`--cfg m2v_cpu_icd`, without the validation layer, which this laptop
lacks): a texture over a named surface is (1 surface, 1 image) while it lives and (0, 0) and one more freed after;
bridge unit tests 9; `oneios-ios` 37 + 2 + 1 (the frontend edits apply once each to the pinned frontend and
`trace-metal-surfaces.patch` still applies after them). Not booted. Proof lines: `GY cv N s S t T h H f F` in
cameracaptured, and the camera's `N surfaces, N textures`.

**Textures in a Shared heap (2026-12-10, zm51).** zm51's photographs failed: NRF's
`-[DenoiseFusePipeline allocateCoallesedFusionInputPyramidsForWidth:height:levels:frames:]` places an R16Float
`textureY` and an RG16Float `textureUV` per pyramid level (usage read, write and render target) through CMImaging's
FigMetalAllocator, whose backend is a 260 MiB Shared `MTLHeap` ('FigMetalAllocatorBackend-Shared-PhotonicEngine');
`-[MTLHeap newTextureWithDescriptor:offset:]` returned nil (`returned retTex is nil`, 17:39:52.672), then
`DenoiseFusePipelineV4.m:741` asserted, addFrame answered -73465 and the photograph failed -12780. Cause: the bridge
makes a non-Private heap a Shared rt block (`nmb_heap_new`), and rt's `Device::heap_source` refused every texture in a
Shared block (`Gap::HeapTexture`, "no recorded stream makes a Shared heap"); the frontend said so only under log-gpu.
Fixed (rt patch 0051): a texture placed in a Shared heap lies in the heap's Shared block where the optimal image takes
the Shared memory type (`heap_fit` asks the image's `memoryTypeBits` for the block's class; Turnip lists every type for
an optimal image), else it is the gap as before; an exported block stays refused. The image's bytes are the GPU's alone
(the host reaches them by copies), and the heap's buffers stay host-visible. On every device (a refusal that only broke
callers; the camera's photograph path is the same on every phone), with an off switch, `oneios-shared-heap-textures=0`
(`METAL2VULKAN_SHARED_HEAP_TEXTURES=0`, `DeviceOptions::shared_heap_textures_refused`; the switches line's
`shared_heap_textures=`). The frontend now says a placed texture's refusal always (`native-metal: placed heap texture
refused, nil to the caller (N so far): ...`, the first 8 and every 256th). Host tests: `tests::heap` on lavapipe (`a
Shared heap's texture placed`, its bytes written and read back; a texture for views likewise), the refusal surface
test, rt unit tests. Not booted. Proof lines: no `returned retTex is nil`, `nrfp_addFrame: Added frame number 1 of 4`,
`Delivering still image ... err:0`, and no `placed heap texture refused`. Both built on the Mac 2026-12-10 as
`out/metal-surfheap/NativeAdrenoMetal.gpuaddon` (all 43 rt patches; rt id `f2434cfd942f5172d3eec18b5196b21c`,
NativeAdrenoMetal CDHash `d9263d0f408bb6177951860fb5faf57f52acc137`, gpuaddon sha256
`34d9fc3b6d4107644143b0c14bb5eb19a25f51f7a00b9528614564ea5f6fe81c`), staged with the xnuhost of
`out/runtime-ycbcr-row` (the host row's ycbcr words).

**A lens switch's allocations, and where a client's GPU time goes (2026-12-10, zm55; S25 Ultra only; built and
host-tested, not phone-booted).** zm55 (a6906664) held the hub at 28-30 fps through every lens switch, but the preview
iOS displayed fell to 1.5-6 fps for 4-6 s after each switch (`BWImageQueueSinkNode ... Preview metrics failure. Average
frame rate: 2.49 fps. Average latency: 0.650 sec`) and the hub said `221-345 not made, 76-311 frames dropped for want of
a buffer` a 10 s: the graph held its buffers. Steady preview between switches was 28-30 fps, the GPU not saturated
(xnuhost's other fences about 95/s at 2.4 ms). In each switch's window xnuhost's `gpu: 10 s host` lines gave
cameracaptured 130-307 blobs made (1-7 between switches) at 2.7-4.8 ms each, and `oneios-gpu-kinds: cameracaptured ...
made +186 gone +172` (+125/+124, +361/+318); the census showed the stitcher and Core Image making textures of a new size
every frame of the zoom (BGRA 2202x1652, 2202x1626, 2204x1506, 1344x1630, 1106x758, ...). Cause: cameracaptured's
pool (the default client's: 4 MiB units, 250 ms and 16 MiB idle) gave every take longer than the unit an allocation of
its own length, which serves only a take of exactly that length, and the 16 MiB idle cap freed it at once: each frame's
intermediates were new host blobs, zeroed by the guest, on the graph's threads. Fixed in two parts:
- rt patch 0052 (`userland/metal/rt/patches/0052-long-allocation-classes.patch`): `DeviceOptions::long_steps` rounds a
  take longer than the unit up to the next of that many classes between two powers of two (8: at most 12.5% longer), so
  an idle long allocation serves the next frame's take of another size. 0 (the default) is as before.
- The boot word `oneios-camera-gpu-pool=1` (`userland/metal/rt/RtSwitches.inc`), which only the `galaxy-s25-ultra` host
  row adds: in cameracaptured alone, `METAL2VULKAN_LONG_STEPS=8`, `METAL2VULKAN_IDLE_MS=1000` and
  `METAL2VULKAN_IDLE_MAX_MIB=128` (the rest as the default client). Every other process and device as before; the
  `OneiOS rt switches:` line says `long_steps=`. Rollback on the S25 Ultra: `boot-args-add=oneios-camera-gpu-pool=0` in
  the session's xnuhost.conf (a boot argument already named is not added again, `config::add_boot_args`).

The lasting measurement, so the next boot says which part of a client's frame takes the time: the GT, GA and GQ rows
(`userland/metal/CommandPoolRow.inc`, the `gpu-time-row` thread; the frontend's window `native_bridge_metal_gpu_window`
from the stage edit `gpu_time_frontend_edits` in `tools/oneios-tool/crates/oneios-ios/src/metal.rs`; rt's counters
from the bridge's `m2v_work_census`), every 10 s in a client busy on the GPU (1000 ms of GPU time or 30 allocations in
the window; not the render server; 150 rows a process at most; off with `oneios-gpu-time-rows=0`):
- `GT cb N gpu S/Mms enc Ems cp C`: command buffers completed, their GPU milliseconds by the runtime's timestamps and
  the longest one's, their making-to-commit milliseconds, and the copies between a texture over a buffer and its image
  (a two-plane surface's decode is one).
- `GA al N/Tms fr F re R BM rt Gms L8`: allocations made on the client's own threads and their milliseconds, the idle
  ones freed, the takes a long allocation served again, the MiB made for blocks, the GPU milliseconds of rt's own
  command buffers (uploads and decodes), the long steps.
- `GQ label n/ms ...`: the three labels of the most GPU time.
Proof lines on the next boot (S25 Ultra, Camera, lens switches 1 -> 0.5 -> 1 -> 4): cameracaptured's `OneiOS rt
switches: ... idle_ms=1000 idle_max_mib=128 ... long_steps=8`; `GA` with `al` near 0-30 and `re` rising in a switch's
window; xnuhost's `gpu: 10 s host` blobs made for cameracaptured at 1-30 in the switches; `oneios-gpu-kinds:
cameracaptured ... made +N gone +M` small; no `Preview metrics failure`; the hub's `not made` and `dropped` near 0; UI
`frame: 10 s` 600+ during the Camera. Where the preview still falls, `GT`/`GQ` name the command buffers and labels that
take it, and `GA rt`/`cp` the decodes' share (the per-group decode of a two-plane surface, judged on that boot). Host
tests: rt unit tests 245/245 (2 ignored; `a_long_take_rounds_up_to_its_class`), lavapipe
`every_device_takes_a_long_block_of_its_class_again_with_long_steps` and
`every_device_takes_a_long_block_given_back_again_at_once`, bridge unit tests 10/10
(`long_steps_parse_to_a_power_of_two_or_off`), `oneios-ios` metal tests 16/16 (the edits fit the pinned frontend),
`oneios-phone` host tests, the runtime's `host_device`. Built on the Mac 2026-12-10 as
`out/metal-preview/NativeAdrenoMetal.gpuaddon` (all 44 rt patches; rt id `c80c8ec9bf8b1bef3ea99ce4727f4d35`,
NativeAdrenoMetal CDHash `a32b046abd6e8b874fcfd0ab195742e4ca30cc9d`, gpuaddon sha256
`afba6e02fae927c714f080b7851c3978cb534a31fb3e67a1e22e427586c5a3a6`); it needs the xnuhost of this commit (the row's
new word) or `boot-args-add=oneios-camera-gpu-pool=1` in the session's xnuhost.conf.

**The preview's decodes and its commits' waits (2026-12-10, zm59/zm60; S25 Ultra only; built and host-tested, not
phone-booted).** zm60 (rt 0052's pool on: `GA al 58-149/309-578ms re 34-56`) still showed the preview at `Average frame
rate: 3.00 fps` / `4.13 fps` while the hub made 29.5-30 fps, and cameracaptured's rows said where the time went:
`GT cb 574 gpu 228/4ms enc 3312ms cp 2659`, `cb 868 gpu 347/4ms enc 29767ms cp 3970`. The GPU's own time was small
(0.2-0.4 s a 10 s); the copies (`cp`) were 1860-3970 a 10 s for 9-30 pictures a second, and making-to-commit (`enc`)
summed 1.1-29.8 s a 10 s. Cause of the copies: rt copies a texture over a buffer that has an image of its own (a
two-plane surface's decode into RGBA) in the leading upload of every submission that uses it, so each picture the
preview's command buffers sampled was decoded about ten times, each decode recorded on the submit thread and run on
the GPU ahead of the work that waited for it. Fixed in three parts:
- rt patch 0053 (`userland/metal/rt/patches/0053-surface-copies-kept.patch`): with
  `DeviceOptions::surface_copies_kept`, a two-plane texture over a named surface decodes at its first use and again
  only after a change of its bytes (a submitted write rt tracked, an unbound write once an address of the import went
  out, a view of another conversion on the shared image, or `Buffer::host_writes_done`); a use that needs none counts
  in `Metrics::over_copies_kept`. Off by default.
- The frontend (stage edit `surface_copies_frontend_edits` in `tools/oneios-tool/crates/oneios-ios/src/metal.rs`):
  at each commit, each surface it uses is announced to rt as written (`nmb_buffer_host_writes_done`) unless its
  IOSurface seed is the one the last commit saw and was seen to move before (the hub writes each frame under a write
  lock, `CVPixelBufferLockBaseAddress(pb, 0)`, whose unlock moves the seed). An import's first commit announces, and a
  surface whose seed never moved is announced at every commit (it decodes at every use, as without 0053). zm61 showed
  this paragraph's first version wrong; see below.
- The boot word `oneios-camera-surface-copies=1` (`userland/metal/rt/RtSwitches.inc`,
  `METAL2VULKAN_SURFACE_COPIES_KEPT=1` in cameracaptured alone), which only the `galaxy-s25-ultra` host row adds; the
  `OneiOS rt switches:` line says `surface_copies_kept=`. Every other process and device as before. Rollback on the S25
  Ultra: `boot-args-add=oneios-camera-surface-copies=0` in the session's xnuhost.conf.
Known limit (a guess, not measured): a surface whose writer once moved the seed and later writes it without (another
process's GPU, a write with no lock) keeps its last decode; a surface no writer ever moved the seed of decodes at every
use.

Where `enc` waits was not in any line, so the rows now split it (lasting, the same `gpu-time-row` thread, 250 rows a
process at most, shown also when the 10 s held 3 s of making-to-commit):
- `GT ... cp C kp K`: `kp` the copies a submission did not make (rt 0053).
- `GW cpu A sub B sy C tx D wc E ws F rw G` (ms of the 10 s, summed over threads): the encoding thread's CPU of the
  command buffers GT counts (made and committed on one thread; `enc` minus `cpu` is their waits), the runtime half of
  commits (the seed checks and rt's commit), `surfacesync::begin` (the kernel's surface tickets: two IOConnect calls a
  commit), making textures over IOSurfaces, `waitUntilCompleted`, `waitUntilScheduled`, resource waits.
- `GL lag L wl N/W q Q pl P up U fu F an A/C` (ms unless a count): commit-to-submission spans summed (the submit
  thread's backlog, the decodes' recording in it), rt's work lock taken while another thread held it (a new lasting
  counter, `Metrics::work_lock_waits`: `try_lock` first, so an uncontended take costs nothing) / its ms, the submit
  thread's queue-lock waits, the pool takes' lock waits, uploads that waited for staging room, first-use pipeline
  waits, and the surfaces announced as written / checked.
Not a cause: the kernel's IOSurface lock waits for GPU tickets were 0-10 a 10 s at a few ms in zm60
(`oneios-gpu-sync: ... waited +10, mean 3324 us`), and the frontend's per-commit cache flush of surfaces is compiled
out on iOS 27 (`kSurfaceFlush=false`). The leading copies are recorded by the submit thread outside rt's work lock, so
they lengthen `lag` and the GPU's queue before each completion (the waits a `waitUntilCompleted` caller sees), not the
commits' lock waits.
Proof lines on the next boot (S25 Ultra, Camera, preview held then lens switches): cameracaptured's `OneiOS rt
switches: ... long_steps=8 surface_copies_kept=1`; `GT ... cp C kp K` with `cp` near the pictures a 10 s (about
90-300 for two streams at 9-30 fps) and `kp` the rest; `GA rt` (rt's own GPU ms) down from 590-666 ms; `GL ... an A/C`
with `A` near `cp`; the preview's `Average frame rate:` up from 3-6.5 fps; and `GW`/`GL` naming what `enc` still
waits on. Host tests: lavapipe `every_device_copies_a_surface_texture_in_only_after_its_bytes_change` (with the
option: one decode at the first use, none while the bytes stay, one after `host_writes_done`, one after a submitted
fill; without it one a submission), 21 more copy-over, exported, aliased-encoder and surface device tests (9 others
need a newer `llvm-as` than the host's LLVM 18 for their shader fixture and did not run), rt unit tests 245/245 (2
ignored), bridge unit tests 10/10, `oneios-ios` metal tests 16/16 (the edits fit the pinned frontend, and the trace
patch still applies with no fuzz), `oneios-phone` host tests, the runtime's `host_device`. Built on the Mac 2026-12-10
as `out/metal-preview2/NativeAdrenoMetal.gpuaddon` (all 45 rt patches; rt id `20c3fec9ecfd565d8f54ada2e379b0af`,
NativeAdrenoMetal CDHash `3f9d5dcaf89123d216e735f169edac1d87c8bb3b`, gpuaddon sha256
`6738bd579e5a93bb40e932a24cdab1823d811faa648db0b88e0a969a7d374932`); it needs the xnuhost of this commit (the row's
new word) or `boot-args-add=oneios-camera-surface-copies=1` in the session's xnuhost.conf.

**zm61/zm62: decode-once showed stale pictures; fixed (2026-12-10; built and host-tested, not phone-booted).** zm61
(the build above, `oneios-camera-surface-copies=1`) showed the 1x preview (master Back Camera, HAL 1.00) shrunk to
about 1/1.78 inside black, the ultra-wide's picture, and 4x/8x smeared; zm62, the same build with `=0`, was right. Its
rows: `GL ... an 0/0` in every window, `GT cb 738 ... cp 2775 kp 659`, `GW cpu 0 ...` everywhere. Three causes, each
fixed:
- **Nothing was announced.** The announcer read the surface's import through `texture.buffer`, and NBTexture's
  `-buffer` answers nil for a texture over a surface (`- (id<MTLBuffer>)buffer {return _surface?nil:...}`), so every
  surface was skipped before it was counted: no announcement, and rt kept each image while the hub wrote new pictures
  into the pool's surfaces. The import is `surfaceImport` (the surface-use edit's accessor).
- **One copy settled the textures over another import of the surface.** rt 0049 shares one image among the textures
  over a surface (keyed by its IOSurface ID), and `ExportedOvers::takes` cleared every texture's owed copy with the one
  copy made, and let the image's last decode stand for any texture of the same conversion. A texture over a second
  import of the surface (a pool's surface imported again) then showed the first import's picture. rt 0053 now keeps a
  copy only where the image's last copy in made the same conversion of the same bytes (`OverCopy::same_source`:
  buffer, span, range, region, the planes' addresses and rows).
- **When in doubt, decode.** The frontend announces each surface a commit uses unless its seed is the one the last
  commit saw and was seen to move before: an import's first commit announces, and a surface whose writer never moves
  the seed (another process's GPU, a write with no lock) is announced at every commit, so it decodes at every use as
  without 0053.
`GW cpu 0` is the clock: the frontend's `threadCpuUs` reads `thread_info`'s basic times, which recount moves only as a
thread changes state, so a command buffer made and committed without blocking reads 0. It stays so: the first fix
(77c8a65a, `out/metal-preview3`) read the thread clock, `clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)`, syscall 482,
in every process, and zm64 crash-looped backboardd every ~10 s (`Sandbox: backboardd(62) deny(1) syscall-unix 482`,
`OS_REASON_SANDBOX`), iOS never came up. Reverted in `out/metal-preview4`; the stage edits' test
`no_stage_edit_makes_a_call_a_sandbox_denies` and `.github/scripts/check-invariants.sh` (M-3) now refuse a CPU clock
or usage read by syscall in the stage edits and under `userland/metal`. Read `GW cpu` as a lower bound.
Where the submit thread's time goes was not in any line (zm61: `GL lag` 0.5-2.6 s a 10 s with GPU 0.1-0.4 s; zm62 with
the switch off, `lag 538-635`, `wc 1.4-2.7 s`, `ws 0.5-0.8 s`, so the waits are not 0053's), so a new lasting row splits
it (rt metrics `submission_close_nanos`, `submission_handler_nanos`, `submission_work_nanos`, `copy_in_record_nanos`;
census words 18-23):
- `GS n N cl C sh H sb B vk V ci I` (ms of the 10 s): the submit thread's submissions, its time closing them under the
  work lock, running the scheduled handlers of their command buffers before them (the consumer's blocks, run inline:
  no submission goes meanwhile), the submissions themselves, of which inside `vkQueueSubmit2` and recording the
  copies in (the decodes).
Proof lines on the next boot (S25 Ultra, Camera, preview held then lens switches at 0.5x/1x/2x/4x/8x): the 1x preview
full screen after a switch (as zm58/zm62), 4x/8x sharp; `GL ... an A/C` with `C` about the surfaces the commits used and
`A` near the pictures a 10 s; `GT ... cp C kp K` with `cp` down from zm62's 1253-3985; iOS up, no `deny(1) syscall-unix` line for backboardd; `GS` naming the submit thread's time (a large `sh` puts the lag on the consumer's
scheduled handlers, a large `vk` on the driver's submit, a large `ci` on the decodes). Host tests: lavapipe
`every_device_copies_a_shared_surface_image_in_again_after_another_import_decoded` (two imports of one surface sharing
an image: after the second decoded, the first decodes again and shows its own picture; without `same_source` the
second's first use kept the first's picture), `every_device_copies_a_surface_texture_in_only_after_its_bytes_change`, 8
copy-over and 17 exported, surface and import device tests (the 5 draw, 1 fetch and 1 surface tests that need a newer
`llvm-as` did not run), rt unit tests 245/245 (2 ignored), bridge unit tests 10/10, `oneios-ios` tests 38/38 (the edits
fit the pinned frontend, the trace patch still applies, no edit adds a call a sandbox denies), check-invariants ok.
Built on the Mac as `out/metal-preview4/NativeAdrenoMetal.gpuaddon` (all 45 rt patches; rt id
`46570cbd7f1338d5ef790e985645ec7e`, NativeAdrenoMetal CDHash `a0bf4ee87547b87363e7b7e1b6180863246e72fc`,
gpuaddon sha256 `7ccecb36bbe4a978191612ec027d4849f4141eb95255ec61238c032773933b50`); `out/metal-preview3`
(77c8a65a) must not be staged. The S25 Ultra row keeps `oneios-camera-surface-copies=1`; rollback
`boot-args-add=oneios-camera-surface-copies=0` in the session's xnuhost.conf.

**zm66/zm68: the copies that were left, the completion thread's poll, the photo path's selectors (2026-12-11; S25 Ultra
only where a switch; built and host-tested, not phone-booted).** zm66 (`out/metal-preview4`, `oneios-camera-gpu-pool=1
oneios-camera-surface-copies=1`) had the right pictures, and the preview still at `Average frame rate: 3.49, 5.06, 3.00,
8.89, 2.74, 7.50, 9.17 fps` after the lens switches while the hub made 29-30 fps. Its rows a 10 s: `GT cb 594 gpu
210/4ms enc 3737ms cp 2547 kp 178`, `GW ... tx 346 wc 2391 ws 939`, `GL lag 809 ... fu 21 an 667/1658`, `GS n 564 cl 5
sh 8 sb 522 vk 300 ci 11` (the others alike: cp 1683-3255, kp 57-210, an 630-870, wc 1182-2391, gpu 210-393 ms).
Three causes found, two fixed here:
- **The copies were not the two-plane decodes.** cameracaptured reads and writes its camera surfaces through textures
  over one plane: the camera plug-in's census (`memory: Metal textures over IOSurfaces '420f' 2304x1650 plane 0 as
  format 10`, `plane 1 as format 30`, `'BGRA' ... as format 80`) shows `R8Unorm`, `RG8Unorm` and `BGRA8Unorm` textures,
  no two-plane form. rt 0053 kept only two-plane textures, so each plane texture still copied in at every submission
  that used it (cp 3-4 times `an`, kp small). rt patch 0054
  (`userland/metal/rt/patches/0054-surface-planes-kept-and-fence-waiter.patch`) adds `Buffer::surface_import`: the bridge
  names every surface's import (`nmb_texture_new_on_surface_swizzle`, and `nmb_texture_new_on_buffer_swizzle` with its
  surface flag), and with `DeviceOptions::surface_copies_kept` each texture made over it in an image of its own (a
  plane's, an extended-range form's) keeps the exported block's rule: a copy in at its first use, after the frontend's
  announcement (`oneiosAnnounceSurfaceWrites`, by the surface's whole import, which every texture over the surface
  shares), after a submitted write of its bytes or another texture's copy back over them. Under the same word,
  `oneios-camera-surface-copies=1`; the plane part alone goes off with `boot-args-add=oneios-camera-plane-copies=0`
  (`METAL2VULKAN_SURFACE_PLANES_KEPT=0`; the switches line's `surface_planes_kept=`). A surface this process only
  renders into never moves its seed, so it is announced at every commit and copies in as before (no gain, no risk).
  Known limit, as rt 0053's: a surface whose writer once moved the seed and later writes it without a lock from
  another process or outside rt keeps its last copy.
- **The completion thread polled.** rt's completion thread waits with `VK_SEMAPHORE_WAIT_ANY_BIT` on its progress
  semaphore, each watched event's and its wake semaphore: two or more whenever work is in flight. Turnip's Darwin
  backend emulates timeline semaphores (`device->timeline_type = vk_sync_timeline_get_type(&vk_darwin_sync_type)`,
  `tu_knl_darwin.cc`), a timeline has no `wait_many`, and Mesa's `__vk_sync_wait_many` (`src/vulkan/runtime/vk_sync.c`)
  then polls each sync with a timeout of 0 in a loop with no sleep until one is reached ("nothing better we can do than
  spin"): each round one tunnel `WAIT_FENCE` call for the pending submission and one timed-out condition wait for the
  wake semaphore. zm66's `oneios-top` a 30 s: `cameracaptured[60] cpu 280% ... calls -47 179050 ... 305 8786`,
  `backboardd[62] cpu 131% ... calls -47 170750 ... 305 42804` (trap -47 is `mach_msg2`, the IOConnect calls; 305
  `psynch_cvwait`), 120-208 thousand `mach_msg2` traps a 30 s in each, in every window with GPU work; `oneios-cpu`
  gave cameracaptured 172-345 % and backboardd 87-162 % a 10 s. A `waitUntilCompleted` took 3-4 ms (wc 1.2-2.4 s for
  about 600 command buffers) for 0.35 ms on the GPU, 0.9 ms in the submission (`sb`) and 1.4 ms of lag. rt 0054's
  second part, `DeviceOptions::fence_waiter` (`METAL2VULKAN_FENCE_WAITER=1`): a thread of its own, `m2v-fence`, waits
  for the lowest progress value in flight, one semaphore at a time (a kernel wait on that fence, which sleeps on the
  device's interrupt), and wakes the completion thread at each; the completion thread then waits on its wake semaphore
  alone (a condition wait) while work is in flight and no shared event is watched. The boot word
  `oneios-gpu-fence-waiter=1` sets it in every process; only the `galaxy-s25-ultra` host row adds it. Rollback:
  `boot-args-add=oneios-gpu-fence-waiter=0`. What it costs: one more thread wake between a fence and its retirement
  (a blocked call's way back is about 0.27 ms here, `oneios-perf`'s "blocked ... us each"); what it frees: a core in
  each process with GPU work, and the kernel's IOKit path that the polls kept busy. Whether `wc` falls is for the
  boot to say; already true before 0054: a `waitUntilCompleted` sends its command buffer's held group at once
  (`CommandBuffer::send`), and the copies in go in the submission that uses them, not one of their own.
- **Not fixed: `tx`, `fu`, `enc`.** `tx` (0.15-0.54 s) is `newTextureWithDescriptor:iosurface:plane:` over surfaces of a
  new size at every frame of a zoom (the census's BGRA 2240x1664, 2240x1600, 2304x1088, ... each once): a host import
  of the surface's pages and an image of its own each. `fu` (up to 1.4 s in one window) is pipelines compiled at their
  first use after a switch. `enc` sums each command buffer's making-to-commit span, so one made and held by CMCapture
  through a photograph counts its whole life (zm68: `enc 26546ms`); `GW cpu` reads 0 (see above), so its waits are
  only what `tx`, `fu` and `wl` name.

The lasting measurement, a seventh row (`userland/metal/CommandPoolRow.inc`, census words 24-28):
- `GV dy D dx X dp P wm W fw F`: of `cp`, the copies into a two-plane texture's image (decodes), an extended-range
  form's, and any other texture's over a buffer (the plane textures); the rest of `cp` are copies back. `wm` the
  completion thread's waits on several semaphores (each a poll on Turnip), `fw` the values the fence thread saw
  reached.

zm68's photo path (frontend stage edits, `tools/oneios-tool/crates/oneios-ios/src/metal.rs`):
- `native-metal: missing NBTexture compressionFeedback (answered nil)` and `missing NBComputeEncoder
  insertCompressedTextureReinterpretationFlush (answered nil)` (CMCapture's photo fusion; the rows showed `missing
  NBTexture ~sionFeedback` and `NBComputeE~etationFlush`). `-[NBTexture compressionFeedback]` answers 0 (no flag: rt's
  images carry no lossless compression Metal could report on); `-[NBComputeEncoder
  insertCompressedTextureReinterpretationFlush]` does nothing (a Vulkan view of another format reads the image's bytes
  as written; there is nothing to flush).
- A problem row now names a missing selector whole (`problem missing compressionFeedback`: the class and "(answered
  nil)" dropped, iOS's log keeps them) and shows up to 55 characters; one shown whole sends no `problemN` parts.
- `problem specialized functi~lphaMask", available: 233 }` (also `_radialGradient`, `_blurredrect`,
  `_previewStitcherTwoY`, `_previewStitcherAdjustGamma`, `_previewStitcherComputeGamma`, `_cubicDown...`, and `problem
  function TARR_TARR~_f16_pack4", available: 4`): the whole text is `specialized function NAME: function: invalid
  descriptor: EntryNotFound { requested: "NAME", available: 233 }`. Core Image asks one library of 233 functions for
  each kernel by name, CMCapture's own kernels among them, and rt answers that the library has no function of that
  name; the frontend answers nil with an error, as Metal does for a name a library lacks, and Core Image goes on (the
  preview and the filters draw; for the names it minds iOS says so itself: `CoreImage Metal library does not contain
  function for name: sparserendering_xhlrb_scan`). So they are not refusals of ours. What was ours: each took 3-4 text
  rows (zm66: 79 `problem specialized` rows, of the 250 a process has and the kernel's 2000 a boot). A function absent
  from its library is now one line in iOS's log (`native-metal: function NAME is not in its library: nil, as Metal
  answers (...)`, the first 24) and no row; every other refusal is a row as before. The plain `newFunctionWithName:` path (`problem
  function TARR_...`) is unchanged: the pinned plug-in script owns that line.
  Not checked: which library the 233 are (the journal's `L` line would say; it is off).
- `JPEGDecompressSurface : Picture decode failed: FFFFFFFFE00002CD` is `kIOReturnNotOpen` from the hardware JPEG
  decoder's user client (AppleJPEGDriver, which this phone has no device for), not the GPU path; not changed here.

Proof lines on the next boot (S25 Ultra, Camera, lens switches 0.5x/1x/2x/4x/8x, then a photograph), against zm66:
every process's `OneiOS rt switches: ... fence_waiter=1 surface_planes_kept=0`, cameracaptured's `...
surface_copies_kept=1 fence_waiter=1 surface_planes_kept=1`; cameracaptured's `GV dy 0-few dx 0 dp P wm 0 fw F` with `fw`
near `GS n` and `wm` 0 (above 0 only while a shared event is watched); `GT ... cp C kp K` with `cp` near `an` plus the
copies back (zm66: cp 1683-3255 for an 630-870; expected under about 1500, kp above 1000); `GA rt` (rt's own GPU ms)
down from 359-561; `oneios-top`'s `calls -47` for cameracaptured and backboardd down from 120-208 thousand a 30 s
(expected under about 60 thousand: one wait a fence, not a poll loop) and their `oneios-cpu` down (cameracaptured
172-345 %, backboardd 87-162 %); `GW wc` per command buffer down from 3-4 ms; `Preview metrics failure` fewer and
above 9 fps; the pictures right at every lens (a stale or smeared plane is the plane part: `oneios-camera-plane-copies=0`);
UI `frame: 10 s` as before or better (the fence waiter is in backboardd too: a regression there is
`oneios-gpu-fence-waiter=0`). In a photograph: no `native-metal: missing` line for the two selectors, no `problem
specialized function` rows, `native-metal: function ... is not in its library` lines instead.

**zm70: ir3 ended cameracaptured in every photograph (2026-12-11; built and host-tested, not phone-booted).** The
plug-in's exit line (`exit: the process ends ... called from ...`, `out/session-logs/zm70/ioslog.txt`) resolves in
`out/metal-preview4`'s `libvulkan_freedreno.dylib` to `ir3_get_reg_independent_max_waves` (`src/freedreno/ir3/ir3.c`):
`exit(1)` after `mesa_loge("Compute shader (%s) which has workgroup barrier cannot be used because it's impossible to
have enough concurrent waves.")`, about 1 s into the photo fusion's compute kernels; the app got -11819.
- **The rule in ir3.** Every wave of a workgroup must be live at a barrier, and a shader's branch stack bounds the
  waves that run at once: `max_waves = min(info->max_waves, branchstack_size / branchstack)`. The Adreno 830's row
  (`freedreno_devices.py`: `threadsize_base` 64 and `max_waves` 16 by default, `wave_granularity` 2, no double
  threadsize, `has_dual_wave_dispatch` so `branchstack_size` 512; the branch stack counts at most 64): a workgroup of N
  threads needs `2 * ceil(N / 128)` waves, and a shader of branch stack 34-64 runs 15-8 of them. So every barrier
  shader compiles at 512 threads or fewer, and one of deep branches does not at 513-1024. Turnip reports
  `maxComputeWorkGroupInvocations` 1024 all the same. By this arithmetic zm70's kernel had a workgroup barrier, a
  branch stack of 34 or more and a `LocalSize` of more than 512 threads (which kernel, and its size, no line said:
  ir3's own went to stderr).
- **Where the size came from.** rt bakes a kernel's `LocalSize` as specialization constants from the dispatch's
  `threadsPerThreadgroup` only for a kernel that observes its threadgroups (`Form::Sized`: threadgroup memory, a
  barrier, a simdgroup function); every other kernel runs in rt's own workgroups (`GRID_TILE_THREADS` a tile, 16x16 for an
  image-only one), whatever the client asks. An observing kernel's state answered `maxTotalThreadsPerThreadgroup`
  1024 (the device's limit under Metal's 1024), and rt also makes a pipeline of `[N, 1, 1]` ahead of the dispatches where the state declares a bound N.
  So rt told the client more than ir3 runs for such a kernel: ours. A client that then asks more than the state
  answered is the client's.
- **Fix 1, Mesa (`userland/metal/ir3-cs-barrier-waves-refuse.patch`, in `MESA_PATCHES`).** Both exits (this one and
  its twin, "requires forward progress but uses more than 8 waves", which the Adreno 830 has no erratum for) mark the
  variant (`ir3_shader_variant::cs_waves_unrunnable`) and return; `compile_variant` fails it; `tu_shader_create`
  answers `VK_ERROR_INVALID_SHADER_NV` where it dereferenced the missing variant; `vkCreateComputePipelines` fails and
  rt refuses the dispatch or the state with an error. The lasting line, one a variant, in iOS's log:
  `ir3: compute shader NAME refused: a workgroup barrier and local size XxYxZ needs W waves, at most M can run
  (branchstack B, ...)`.
- **Fix 2, rt patch 0055 (`userland/metal/rt/patches/0055-observer-threads-cap.patch`).**
  `DeviceOptions::observer_threads_cap`: the state of an observing kernel whose descriptor requires no size answers at
  most the cap as its `maxTotalThreadsPerThreadgroup` and makes its ahead-of-time pipeline at most that wide. A
  dispatch that asks more, within the translator's answer, is taken as before (a client that hardcodes 32x32 and ran
  keeps running; one ir3 cannot run now fails its pipeline and no longer the process). The bridge reads
  `METAL2VULKAN_OBSERVER_THREADS_CAP=N` (64-1024), `RtSwitches.inc` sets 512 in every process under the boot word
  `oneios-gpu-observer-threads=512`, which only the `galaxy-s25-ultra` host row adds (the Adreno 750 of the S24 Ultra
  has the same rule with other numbers, `branchstack_size` 256: not changed unbooted). Rollback: a session without the
  word.
- **Why the barrier is there: not determined.** A workgroup barrier in the SPIR-V is the kernel's own
  `threadgroup_barrier`, or one the translator places (its simdgroup emulation and lockstep lowerings turn a
  simdgroup's barrier or function into workgroup barriers: `lower/sync/barrier.rs` `is_workgroup_barrier`,
  `lower/simd/workgroup.rs`). Which it was for zm70's kernel needs the kernel's name: the ir3 line of the next boot,
  if a kernel is still refused, and the journal's `K` lines.
- **Tests.** rt's unit tests (245) and the bridge's (12, with `observer_threads_cap_parses_to_a_bound_or_none`) pass.
  The device test `every_device_answers_an_observing_kernel_s_threads_under_the_cap` is written and compiles; it did
  not run on the build PC (its fixture needs an `llvm-as` newer than the host's 18). No host test reaches ir3
  (lavapipe is no Adreno, and the tree has no offline ir3 compile of a SPIR-V kernel wired to our tests): the Mesa
  patch is compiled into the bundle and untested until the boot.
- **Proof lines on the next boot** (a photograph in Camera): every process's `OneiOS rt switches: ...
  observer_threads=512`; no `exit: the process ends` line from cameracaptured during the photograph and the same
  cameracaptured pid after it; either no `ir3: compute shader ... refused` line (the client sized its threadgroups by
  the 512 it was told: the fusion runs), or that line with the local size and the branch stack, followed by rt's
  refusal of that dispatch (then the client hardcodes its size and that kernel is the next thing to fix, by its name).

Both blocks (zm66/zm68 and zm70) are built on the Mac as `out/metal-preview5/NativeAdrenoMetal.gpuaddon` (all 47 rt
patches and the 48 Mesa patches; rt id `760fa869cf3fb7a6204596be11508cd1`, Turnip pipeline cache id
`56edad4348156ff71517e78d23a93d9657c8697b`, NativeAdrenoMetal CDHash `bccfce6d9c945585a4588b7ea1f2e2fe8e09a656`,
`libvulkan_freedreno.dylib` CDHash `ad0ec0c13872f4a7fda6a4c25dd99cd049fc97e1`, gpuaddon sha256
`c237ef92babcb352c4a21e551cfe43fff731f8a98796138168aeb8e684f02c9b`). Not booted. The `galaxy-s25-ultra` row's new
words (`oneios-gpu-fence-waiter=1 oneios-gpu-observer-threads=512`) come with the xnuhost of this commit; with an
older xnuhost, put them in the session's `boot-args-add`.

**zm72/zm73: the 512 cap broke the photo setup; ir3's wave-pair branch stack fixed instead (2026-12-11; built and
host-tested, not phone-booted).** zm72 (`out/metal-preview5`, the row with `oneios-gpu-observer-threads=512`):
CMCapture's photo setup asserted on the cap (`Fig assert: "_constrainedRegDownsample2D.maxTotalThreadsPerThreadgroup
>= 32 * 32"`, then -12786/-16808): the photo engine needs 1024-thread threadgroups, so the cap is no fix. zm73 (the
word taken out): `ir3: compute shader ? refused: a workgroup barrier and local size 1024x1x1 needs 16 waves, at most
13 can run (branchstack 37 ...)`, then `native-metal: command buffer refused: dispatch: dispatch: vkCreateComputePipelines
failed: ERROR_INVALID_SHADER_NV` in the gain map stage, and the photograph saved without its gain map (green).
- **Which kernels, found on the laptop.** `m2v-rt-check --census LIB --census-threads 1024x1x1` (new: each kernel's
  whole and partial threadgroup pipelines at a size, `userland/metal/rt/README.md`) on Turnip's Adreno 830 under
  drm-shim (`FD_CHIP_ID=0x44050000`), the pinned Mesa with every OneiOS patch: the partial-threadgroups pipelines of
  NRFV4's `MPPGainMapMax`, `MPPLogGainMapMinMax`, `MPPComponentMax` (the gain map stage's) and CMImaging's
  `fpdu_combineRows` are refused with branch stack 36-37, exactly the phone's line; every whole pipeline, and every
  pipeline at 512x1x1, is made. A dispatch with a partial last threadgroup runs rt's partial variant, whose
  simdgroup operations are emulated through threadgroup memory; its reduction over the threadgroup's simdgroups is a
  loop unrolled into 32 nested branches on the number of simdgroups (the same for the whole workgroup).
- **The cause: ir3 counted workgroup-uniform branches as wave-pair divergent.** On a dual-wave device ir3 computes
  the branch stack in a wave-pair pass first and keeps it (upstream c6a4b8e9, MR 39442), and that pass took every
  two-way branch as divergent, "We don't have info from nir about shader level divergence vs wave level divergence".
  So the 32 uniform branches each opened a reconvergence point. Not the translator's barrier and not the device's
  limits: a8xx has no double threadsize (option a), upstream main has the same Adreno 830 table and the same
  refusal (`max_waves` 16, `branchstack_size` 512; checked 2026-12-11 through gitlab.freedesktop.org's API; only the
  Adreno 840/829 rows changed, ae269c12).
- **Fix: Mesa patch `userland/metal/ir3-wave-uniform-branches.patch`** (last in `MESA_PATCHES`). For a compute shader
  on a dual-wave device ir3 runs NIR's divergence analysis with `nir_divergence_across_subgroups` first, marks each
  branch whose condition is uniform across the workgroup (`ir3_block::wave_uniform_condition`), and the wave-pair
  pass skips those; the ordinary per-thread analysis then runs as before. Result on the laptop: all 804 kernels of
  NRFV4, CMImaging and CMCapture made at 1024x1x1, 512x1x1, 256x1x1 and 32x32x1; the largest branch stack of a
  1024-thread barrier kernel 11. Kernels of 512 threads or fewer cannot be refused by this rule (8 waves fit any
  branch stack up to 64) and are made before and after. That a wave pair holds waves of one workgroup only is ir3's
  own model (`waves_per_wg` rounds up to `wave_granularity`), not measured.
- **The kernel's name in the log.** Turnip's ir3 names a shader by its SPIR-V's source file, which the translator
  does not write, hence `?`. The bridge now keeps each compute state's Metal function name (`NmbComputePipeline`) and
  the encoder's current one, and a refused dispatch's error reads `dispatch of NAME (threads|threadgroups XxYxZ,
  threadgroup AxBxC): ...` in the frontend's existing `command buffer refused` line (no new log line, no call on any
  path).
- **The 512 word taken out** of the `galaxy-s25-ultra` row (`runtime/bridges/hw/host_device.rs`,
  `tools/oneios-tool/crates/oneios-phone/src/host.rs`, their tests); rt 0055 stays as an A/B switch, off.
- Not fixed, seen on the laptop only: a debug build of ir3 aborts in its register allocation check on NRFV4's
  `createStackedTileKernel` (a predicate register's reaching definition); a release build does not run the check.

**zm73-zm75: the green photograph is the compute encoder's dropped `setImageblockWidth:height:` (2026-12-11; built
and host-tested, not phone-booted).** zm73 to zm75 delivered photographs whose fused `420f` surface was Y 0, Cb 0, Cr 0
(encoder session 3 `input Y 0 Cb 15 Cr 15`, the thumbnail `Y 0 Cb 9 Cr 10`), green with speckles. The decoded zm73
picture (`out/photos/zm73`) has one bright luma texel on a grid of 33.6 pixels: the scaler's 1.05 zoom of a 32-pixel
grid in the fused surface, so the fused picture had one valid luma texel of each 32x32 block.
- **The cause.** NRF's tone mapping (`-[ToneMappingStage performLTM:...]`) sets `setImageblockWidth:32 height:32`
  and dispatches the `LTM` kernel at threadgroups of 16x16 over the chroma plane: each thread stores its 2x2 luma in
  the kernel's explicit imageblock, a threadgroup barrier, then thread 0 writes the imageblock's slice of
  `get_imageblock_width() x get_imageblock_height()` to the luma plane at its position (its AIR:
  `air.write_imageblock_slice_to_texture_2d.f16` with the explicit-size flag and the imageblock's extent). The
  frontend's `NBComputeEncoder` had no `setImageblockWidth:height:`; it declares `MTLComputeCommandEncoder`, so the
  protocol gave the selector its signature, `missingSignature` never saw it (no `native-metal: missing` line) and
  `forwardInvocation:` dropped the call. rt then ran the imageblock 1 by 1, Metal's size for an encoder that never
  sets one: the cells past (0, 0) are dropped and the slice is one texel, the block's first. Every other texel of the
  output stays as the pool gave it, 0. NRFV4 calls the setter at 119 sites and CMImaging at 84 (the fusion's
  `stationaryFusion`, the pyramid's `fuse*PyrBandKernel`, the warps, `LTM`, ...; 150 of NRFV4's 593 kernels have an
  explicit imageblock), so the fusion's own stages lost the same texels before the tone mapping.
- **Fix.** The rt bridge exports `nmb_compute_set_imageblock_size(encoder, width, height)` (rt's
  `ComputeCommandEncoder::set_imageblock_size`, which existed: a pipeline is specialized per size, Metal's refusals),
  and the stage edit `imageblock_frontend_edits` (`oneios-tool ios metal-stage-edit`) gives `NBComputeEncoder`
  `setImageblockWidth:height:` (weak: an older bridge refuses the command buffer). Every process, every device: a pure
  fix, no switch.
- **The lasting line.** A selector an object lacks whose signature its protocol gave is now said once a process:
  `native-metal: dropped CLASS SELECTOR (no method; answered 0)` (`oneiosNoteDropped` in `answerMissing`; a mutex and
  a set, no system call after the first).
- **Tests.** `oneios-ios` `the_frontend_edits_fit_the_pinned_frontend` checks the compute encoder's setters against
  the pinned frontend (fails without the edit: `NBComputeEncoder: - (void)setImageblockWidth:...`); `abi_smoke` sets
  32x32, is refused 3x5 and 64x32, and runs a dispatch after 16x16 (lavapipe: 60 ok); rt's three `tests::imageblock`
  device tests pass on lavapipe (`METAL2VULKAN_TEST_UNVALIDATED=1 ... -- --test-threads 1`: the laptop has no
  validation layer). Not booted. Proof lines of the next photograph: encoder session 3's `input Y`
  near the scene's (about 100 for a lit room, not 0); no `native-metal: dropped NBComputeEncoder setImageblockWidth:height:`.
  A risk not checked per kernel: a 32x32 imageblock (cells of up to 32 bytes, 32 KiB) beside a kernel's own
  threadgroup memory may not fit the Adreno's; such a dispatch would be refused (a `native-metal: command buffer
  refused` line naming the dispatch) instead of writing one texel per block.

**Preview after lens switches: what zm72/zm73 say about rt 0054.** The `Average frame rate:` lines of 3-9 fps are
the dips of the `Displayed Frames` monitor (2 s intervals): zm66 (`out/metal-preview4`, no fence waiter, plane copies
not kept) fell to 2.7-5.3 fps for 2-4 s at each lens switch and ran 28-30 fps between; zm72/zm73 (`out/metal-preview5`,
`oneios-gpu-fence-waiter=1`, plane copies kept) fell to 13-24 fps at a lens switch (zm72 23:33:47-49, zm73
23:39:28-34 and 23:40:07, 23:40:27). zm73's 0-3.8 fps from 23:38:56 to 23:39:04 is the photograph, not a lens switch:
the photo engine's processing began at 23:38:53 (`BWNRFProcessorController`, `VideoDeviceDroppedFrame` drops), its
pipelines compiled at first use (`GL fu 2699` and `fu 4842` ms in the two windows), the gain map refused at 23:39:08,
the still delivered at 23:39:12. What rt 0054 changed, from the rows:
- **Fence waiter: kept.** cameracaptured's `mach_msg2` traps (-47 in `oneios-top`) went from 87-179 thousand a 30 s
  (zm66) to 17-28 thousand (zm72/zm73), backboardd's from 170-208 to 22-53 thousand; backboardd's CPU from 87-162 %
  to 56-112 % (`oneios-cpu`). cameracaptured's CPU did not fall (zm66 247-345 %, zm72/zm73 220-364 % in the busy
  windows): its time is elsewhere (160-220 thousand page faults a 30 s at 2.5-3.2 s, `madvise` (trap 75) 28-76
  thousand). A `waitUntilCompleted` still takes 2.6-4.9 ms a command buffer (`GW wc` over `GT cb`, unchanged): the
  wait is the round trip itself (`GL lag` 0.5-1.5 ms a command buffer, `GS sb` 0.5-1.4 ms, 0.3-0.5 ms on the GPU),
  not a poll. Turnip's Darwin backend's fence waits are kernel waits in 100 ms slices (`dw_wait_fence_raw`), so no
  poll is left to remove there; cutting the round trip is not done.
- **Plane copies kept: kept.** `kp` 450-1562 a 10 s (zm66: 7-210), copies made a command buffer (`cp` / `cb`) down
  from 4.1-4.4 to 2.4-3.3, while the process made more command buffers a 10 s (up to 1046 from 755). `GV dy` (two-plane
  decodes) 0.6 an announced write: one per new camera picture, not repeated.
- Neither hurt; nothing reverted. A/B lens boot (S25 Ultra, Camera, hold then switch 1x/0.5x/2x/5x three times,
  no photograph): A, the row as it is; B, the session's `boot-args-add` with `oneios-gpu-fence-waiter=0
  oneios-camera-plane-copies=0` added. Compare the `Displayed Frames` `Interval frames N, fps F` lines at each
  switch, cameracaptured's `GT cp/kp`, `GW wc`, and `oneios-top` -47 counts.

Tests: the census above (Linux laptop, fake Adreno 830); rt unit tests 245/245 (2 ignored); bridge unit tests 12/12;
`oneios-ios` 38+3; `oneios-phone` host tests 5; the runtime's `hw::` tests 27; `check-invariants.sh` ok. No host test
runs ir3 on a GPU: whether the fused photograph is right is for the boot.

Built on the Mac 2026-12-11 as `out/metal-preview6/NativeAdrenoMetal.gpuaddon` (all 47 rt patches, the 49 Mesa
patches; rt id `760fa869cf3fb7a6204596be11508cd1`, Turnip pipeline cache id `42da4000b207680dd2bd36e3c548b9f5ece9a1b5`,
NativeAdrenoMetal CDHash `22ad9524b9df6c825ed987f4ce76150d13530a95`, `libvulkan_freedreno.dylib` CDHash
`ffd3876450d227e40f0e506317cf38de10ecd822`, gpuaddon sha256
`44524281a963eda2b6b0c4104cc86315b84e4d25659010c71aed667e063e7c57`). Not booted. With an xnuhost older than this
commit the row still carries `oneios-gpu-observer-threads=512`: take it out of the session's `boot-args-add`.

Proof lines on the next boot (`out/metal-preview6`, the xnuhost of this commit; a photograph in Camera): no
`ir3: compute shader ... refused` line; no `command buffer refused` line in the gain map stage (if one comes, it now
names its kernel and sizes); `Delivering still image ... err:0` with a gain map (a photograph that is not green);
`OneiOS rt switches: ... observer_threads=0` (or the word's absence) in every process; cameracaptured alive through
the photograph.

Reading them, in order: `oneios-gpu-addon` stage 5 means iOS can see the plug-in; `oneios-gpu-plugin` is dyld loading it (no
line: nobody tried, or the vnode had no name; an error on the first line is the trust cache, on the second AMFI's library
validation); `oneios-gpu-open` with `0x41476800` is the plug-in's code running in that process.

Stages of the mount: 1 source found, 2 mounting, 3 mounted, 4 the sealed `AGXMetalG18P.bundle` visible through it, 5 the
plug-in's `Info.plist` visible too. `oneios-gpu-open` is one line per open of an `AGX*` service, at most 400 per boot. The
plug-in's progress markers arrive the same way, as open types `0x4147xxxx` answered unsupported by design: `0x6800` entered,
`0x6801` Turnip found, `0x6802` device made, `0x6803` handed to Metal's discovery, `0x68f1` no Turnip, `0x68f2` no device.
One Apple open is answered in spite of the refusal (0119, 2026-12-03, the backboardd crash-loop hotfix): the escaped
device open `0x41476e20..0x41476e23` of the shader-graph compiler — the only refusal a client died on (backboardd's
`DG::GenerateFunctionDigraph` path took a translation fault on the nil connection, the same instant, every life, until
runningboardd brought SpringBoard into the loop; `out/session-logs/2026-12-03-sbcrash`). The kernel re-enters the same
service with the device surface that works (`0x4149`, `AGXDeviceUserClient`) and says so honestly, once per type:

```
oneios-gpu-open-answer: backboardd[63] AGXAccelerator type 0x41476e23 -> answered as 0x4149 (this bridge's software AGX device surface, AGXDeviceUserClient)
```

Boot argument `oneios-gpu-open-answer=0` restores the plain refusal. Every other `0x4147xxxx` value keeps its
by-design unsupported answer (the plug-in reads its own markers back); the audit lives in
`kernel/patches/oneios-hosted/gpu/tests/test_open_answer.c` (kernel/tests/host.sh).

**The plug-in and the image must be of one iOS build** (2026-12-04). The S24 Ultra was staged with a kernel collection
and a Metal plug-in built for iOS 27.2.1 (`24B156`) while its `os.img`, `systemos.img` and `app.img` were still iOS
27.0.1's (`24A446`: the phone's manifest named them). The plug-in loaded in every process (`code signature` and
`library validation ... error 0`), the shader-graph compiler's open was answered as above, and the same instant
`backboardd` took `EXC_BAD_ACCESS` on a read of an unmapped page at the end of the shared cache
(`sheng-exc: backboardd[64] exception type=0x1 code=0x2 subcode=0x1fe91ebdc`, `far page 0x0`), every life, until
launchd said `Too many corpses being created`; SpringBoard went with each respawn
(`out/session-logs/2026-12-04-migration-final/boot-r3`). Every boot in the session logs that mixed builds this way
crashed at that line, and every one whose plug-in was built for the image's build went on. So `oneios-tool build
all`'s defaults are one build end to end (`--profile 24B156`: the kernel, the plug-in and the image), and a phone is
staged with the whole set of that build, not only its kernel: `oneios-tool phone manifest SET --stage` takes the
images, hash lists and trust caches of `SET` and renames the OS in the phone's manifest (leave the phone's own
`data.seed` out of the folder: a new seed makes the kernel start the Data store over, docs/releases.md v0.1.31).

**Is CoreAnimation drawing on the GPU?** (`gpu/OneiOSAdreno.cpp`, `report`). `oneios-iouc` cannot say: it prints the first
call of each class and selector only, stops at 600 lines, and every Turnip op goes through one selector with the op in the
payload. The tunnel's own counters (`DroidVMVirtioGpu3D.cpp`) are printed instead, every `oneios-gpu-report` seconds
(default 10, `0` off) while one changed:

```
oneios-gpu-report: 10 s: submits +612 (fenced +600); frames +598 mean 3100 us max ever 41000 us; <1/<2/<4/<8/<16/<32 ms +0/+12/+400/+150/+30/+6 longer +0; fence timeouts +0; refusals +0 (op 0 0x0)
oneios-gpu-memory: blobs +14 closed +9 (deferred +2, waiting 3); live 210: own 150 (64 MiB), wired 60 (32 MiB); contexts +0 clients 3
oneios-gpu-clients: backboardd 40+20 MiB, iconservicesagent 16+0 MiB
oneios-gpu-sizes: backboardd <1 120, <2 30, <4 12, <8 4, <16 2, <32 6, <64 0, 64+ 3 MiB blobs
```

Three lines because IOLog cuts a line at 256 bytes: the first phone runs lost the memory figures that way. "own" blobs are
pages the driver allocated (Turnip's buffers and textures): memory that exists for that client. "wired" blobs are the caller's
own pages wired for the GPU (`CREATE_BLOB_USER`: an IOSurface or a no-copy buffer imported, often another process's window
surface); those pages belong to the surface and are counted again wherever it is imported. The clients line gives own+wired
MiB per process; the memory line comes whenever the live counts change, the clients line too.

**Who keeps a still screen drawing.** `oneios-cpu: 10 s: backboardd[53] 62%, SpringBoard[30] 35%, ... (all 140%)`, every
report: the eight busiest processes in the interval, as a percentage of one CPU, from each task's recorded user and system time,
over the time measured since the last report (its seconds start the line; before 2026-11-13 the nominal 10 s, which a
late report in a stall inflated: 1,440 % on eight vCPUs). `kernel_task` likely includes its idle threads [inference: `oneios-perf`'s
`kernel_task: ... most:` counts them as kernel_task's, 198 of 206 s on the PC; this line was not seen on the PC, which
has no GPU report]: a high share there is not work until `most:` names a thread that is not `idle`.
Since 2026-11-14 a second line follows it, `oneios-cpu-sys: 10 s: backboardd[52] 180%, ... (kernel time of the same
processes)`: each one's system time (TASK_POWER_INFO `total_system`) over the same span, so a process's share splits into
kernel work (system calls, faults, IOKit calls: the framebuffer swap's CPU copy or half-float conversion is
backboardd's) and its own code (`docs/hardware.md` 7d, "It runs damn hot"). Compiled alone with the kernel's flags,
not yet in a booted kernel.
The phone's run of 2026-11-11 drew 40-58 frames a second for ten minutes with nobody touching the lock screen, from the lock
screen's first frame until the first SpringBoard (pid 30) aborted; after its restart the same screen drew 0 a second and
frames came only with touches. Before iconservicesagent had a GPU device (an earlier boot) the screen idled. Which process
drives those frames is what this line shows: a client that commits (SpringBoard busy beside backboardd) or the render server
alone running an animation of its own.

Reading a leak: "own" or the live count rising across screens that come back to the same state, while "closed" lags "blobs".
The sizes line (one per client, with the clients line) counts live blobs by size: metal2vulkan's pooled blocks are 64 MiB
buffers, so growth in "64+" is the runtime's pools (empty blocks it keeps, trimmed after 2 s idle, `NativeBridgeMetalFrontend.mm`
`watchIdleMemory`) and growth below it is resources (windows, textures). The plug-in's own pool report (`/private/var/ngpu/debug/client-mem`)
writes `m2v-mem.txt` in the process's temporary folder on the guest's Data volume, which nothing reads out of a phone session yet.
(The runtime's pooled blocks start at 4 MiB and double with the pool up to 64 MiB, NativeMetal `bridge/patches/0013`, so a
pool's first blocks are in the 4-32 MiB columns too.)

**Who keeps a blob, and who frees it** (read 2026-11-13, hang). A blob's life, from the top:

| Holder | What it keeps | When it lets go |
|---|---|---|
| Core Animation (backboardd's render server) and the app | its `MTLTexture`s, `MTLBuffer`s, render targets, its own texture caches; the `IOSurface`s of every window it composites | its own policy: on memory pressure (iOS's, inside the guest), when the layer goes |
| NativeMetal (`NativeBridgeMetalFrontend.mm`) | every imported IOSurface while anything in the process still retains it (`gHeldImports`) | the next import, a command buffer's completion, or a memory-pressure rise (`watchImportPressure`) |
| metal2vulkan (`memory.rs` pools) | the blocks resources are placed in (dedicated allocations for large ones) and up to two empty blocks a pool; a dedicated image block whose image went, as a spare for 10 s | an empty block after 2 s (`watchIdleMemory`), every kept block on a pressure rise; never while placements live in it; a spare past its 10 s at the next return or take, and since 2026-11-23 also at the 2 s idle trim (`m2v-idle-memory.patch`, "The idle memory" below) |
| metal2vulkan (`recycle.rs`) | images and buffers it made, parked as their last holder goes for the next of the same making (at most 32 images and 128 MiB, 64 buffers and 64 MiB), each with its placement | past their second at the next park or take; since 2026-11-23 also at the 2 s idle trim (`m2v-idle-memory.patch`) |
| metal2vulkan (`spares.rs`) | spare command pools, each with every command buffer it made and, in Turnip, the last command stream BO of each of their streams (8-64 KiB each; Turnip's reset keeps it); spare descriptor pools (at most 256 of each list) | a pool spare for 20 s, all but the 8 newest (`watchIdleMemory`); all but 2 on a pressure rise; since 2026-11-23 also a pool given back that holds more than 8 command buffers past the most one command buffer used of it in the last 10 s (`userland/metal/m2v-spare-command-pools.patch`, below) |
| Turnip (`tu_knl_darwin.cc`) | a freed BO until its fence is done (the retire queue), then in its BO cache: at most 16 MiB of BOs up to 1 MiB and 96 MiB of larger ones (`TU_DARWIN_BO_CACHE_SMALL_MB`, `TU_DARWIN_BO_CACHE_MB`; 8 and 16 MiB in every process but the render server) | past the budgets, oldest first: the close below; all at a pressure rise; since 2026-11-23 a BO no allocation took for 30 s, every 60 s (`turnip-idle-bo-cache.patch`) |
| the kernel (`DroidVMVirtioGpu3D.cpp`) | a closed blob while the client still has fenced work made before the close ("deferred", "waiting") | at the client's next method or fence wait once that work is done (`reapPending`); every blob at the connection's close |
| xnuhost (`virtio_gpu.rs`, `gpu3d_kgsl.rs`, drm2kgsl) | the resource, its udmabufs and KGSL's import of them | at `RESOURCE_UNREF`: detached from every context (drm2kgsl unbinds and frees the GPU object), the chunks closed |

**Every blob is wired guest RAM, and the holders let go only when they hear of memory pressure (2026-11-23 22:19,
hosted 0097).** The session's `oneios-mem` wired count (3195 of 5302 MiB) followed `oneios-gpu-memory`'s own + wired
bytes line for line (2044 + 629 MiB at the end). That is the GPU memory of every client, not the render server's alone
(backboardd 917+300, WebKit's GPU process 475+267, the widget renderer 179, MapKit 115 MiB, ...): about 2.0-2.7 GiB.
About 0.5 GiB was the rest. Every holder in the table above gives its memory back at a pressure rise. XNU tells
processes of a rise one at a time, 250 ms apart, the least important first, so the GPU clients came last in a round of
40-75 s, and a level that fell back could end the round before them. Hosted 0097 names the wired owners every 60 s
(`oneios-wired`), says who heard of each rise (`oneios-pressure`) and, with `oneios-pressure-big=512` (docs/switches.md),
notifies a process of 512 MiB or more first. A 16 MiB pooled block (`METAL2VULKAN_BLOCK_MIB`) was not tried again: the
plug-in's own note says it hung the render server's GPU context on 3 of 5 app cycles on the iPadOS guest.

So "blobs +N closed +M" with N far above M (the phone, 2026-11-12 23:45: backboardd +182, closed +17 in 10 s) means the
client has not closed them: the holder is in the process (Core Animation, NativeMetal, metal2vulkan or Turnip's cache, the
last bounded at 112 MiB), not the kernel or the host. Two lines per client name which of its memory it is (2026-11-13; the
gpu archive's staged `DroidVMVirtioGpu3D.cpp`, `tools/oneios-tool/crates/oneios-kernel/src/staged/gpu.rs` `GPU3D`, and
`OneiOSAdreno.cpp` `blobs::`), printed with the sizes lines for each client that made or let go of a blob in the interval
or still has closed ones held:

```
oneios-gpu-kinds: backboardd own task 900 (700 MiB), kernel 2 (1), mappable 650; wired IOSurface 80 (140 MiB), malloc 3 (2), other 1 (1); made +182 gone +17
oneios-gpu-ages: backboardd <16K 600, <64K 300, <256K 200, <1M 92; age <10 s 120, <1 min 300, <10 min 500, older 72; held closed 3 (1 MiB, oldest 2 s)
```

- "own task" / "kernel": this driver's pages for the blob (Turnip's BOs), in the client's task or (where that failed) the
  kernel's map; "mappable": those made with the blob flag `USE_MAPPABLE`, what the CPU writes (command streams, shared and
  staging buffers, descriptor sets) against GPU-only images.
- "wired": the caller's own pages (`CREATE_BLOB_USER`) by the VM tag of its mapping at that address: `IOSurface`
  (`VM_MEMORY_IOSURFACE`, an imported surface), `malloc` (a no-copy buffer over malloc'd memory) and the rest.
- The small sizes (under 1 MiB, where the phone's growth was), the ages of every live blob (from its creation), and "held
  closed": blobs closed while the client's work was in flight, with the oldest such wait. Up to 24,576 live blobs are
  followed (`table full` says when more are not counted).
- How to read them: small "own task" blobs, mostly mappable and growing in the older columns, are kept BOs (command streams
  or descriptor pools the runtime keeps, or Turnip's cache past its budget: a bug there); unmappable ones of a few MiB are
  textures Core Animation keeps; "wired IOSurface" growing is surfaces kept imported; "held closed" with an oldest age of
  minutes is GPU work that never finishes (a fence lost). A burst that the next quiet 10 s returns ("gone" catching up with
  "made", the counts falling) is a busy UI, not a leak.

**The command pools held the render server's small blobs (2026-11-23).** Sessions s1824, s1904 and s2023: backboardd
held 2,149-3,391 blobs under 1 MiB (`oneios-gpu-sizes` `<1`), all "own task" and mappable, 1,432 of them under 16 KiB,
1,077 under 64 KiB, most 1-10 minutes old, `held closed 0`. They grew by 200-630 in each 10 s an app opened (`made +632 gone
+13`) and stayed at idle; they fell by 500-660 at once only at a memory pressure rise (`made +4 gone +664`), which is the
trim of the spare command pools to their 2 newest. Turnip's command buffers keep the last BO of each of their 7 streams
across resets (`tu_cs_reset`, reset flags not read: 8 KiB tile-store and sub streams, 16 KiB and up the others), and
metal2vulkan's spare pools keep every command buffer they made (a secondary for each pass of the largest command buffer
they served), so each pool in the rotation kept its largest frame forever; the idle trim never reached the newest 8. Not
measured per BO name (no such line yet): the sizes and the drops at the pressure trims are what tie them to the pools.
The fix (`userland/metal/m2v-spare-command-pools.patch`, metal2vulkan `spares.rs`, applied after the trace patch by
`ios metal-stage-edit`): a pool given back counts the most command buffers one command buffer used of it in a 10 s
window; at the first give-back past the window, a pool holding more than that plus 8 is released (its BOs go to Turnip's
cache, past its budget to the host) and the next taker makes one. A pool that serves the same command buffers each frame
is never released, so a steady screen makes no pools. Host tests: the runtime's `tests::spares` (12, 4 new: the slack,
the window, steady use, the census). Switch: the boot argument `oneios-pool-cut=0` (`boot-args-add=oneios-pool-cut=0` in
the image set's `xnuhost.conf`) keeps the pools as before (the plug-in sets `METAL2VULKAN_POOL_USE_WINDOW_S=0`; the
runtime reads 1-3600 s, default 10). The bytes are another matter: backboardd's 0.8-1.8 GiB were mostly 5-21 blobs of 64
MiB and more (pooled blocks of its textures), which fell only when Core Animation let textures go at a pressure rise;
this fix does not change them.

A lasting line, each Metal client's command pools (`userland/metal/CommandPoolRow.inc`, appended to the plug-in), every
60 s when the command buffers moved by 32 or more or a pool went:

```
oneios-gpu-text: backboardd[64] CP 9/120 cut +2/80 idle +1/12 tuc 11M
```

Live pools / the command buffers made from them; `cut`: pools released since the last row for holding past their use,
/ their command buffers; `idle`: pools the idle trim released, / theirs; `tuc`: Turnip's cache of freed BOs now. With the
fix, backboardd's command buffers should stay in the low hundreds at a still screen and its `<1` blobs should fall back
after an app closes (the `oneios-gpu-kinds` `gone` moving without a pressure rise).

**The idle memory (2026-11-23, fix/m2v-update).** Session mac-int (2026-11-23 22:20,
`out/session-logs/2026-11-23-mac-int/live2.log`): at the end the Metal clients' own GPU blobs were 1.7-2.4 GiB
(`oneios-gpu-memory` own 2,358-2,662), backboardd 917 MiB own + 300 wired, WebKit's GPU process 475 + 267, and the
poster extensions got `no-device device: OutOfMemory(Device)`. backboardd's bytes were mostly 7 blobs of 64 MiB and more
and 11 of 32-64 MiB (`oneios-gpu-sizes`), WebKit's 5 and 2; backboardd's Turnip cache held `tuc 78M`. Three holders
that let go only when something else happened, never at a still screen, read in the code:

- metal2vulkan's recyclers (`recycle.rs`) park an image or a buffer it made as its last holder goes, for the next of the
  same making, up to 32 images and 128 MiB and 64 buffers and 64 MiB, "none parked longer than a second"; but the second
  is checked only as another object is parked or taken. A process that went still kept all of them, each a placement
  that keeps its block (a 64 MiB image a whole dedicated block).
- the spare dedicated image blocks (`memory.rs`, NativeMetal bridge patch 0021): an image's dedicated block kept 10 s
  for the next image of its size; aged only as a placement is returned or a dedicated image is made.
- Turnip's cache of freed BOs (`tu_knl_darwin.cc`): emptied only past its budgets or at a pressure rise.

The fix: `userland/metal/m2v-idle-memory.patch` (metal2vulkan `memory.rs`, `recycle.rs`, `work_counts.rs`, applied
after the pool patch): the plug-in's idle trim (`trim_kept_memory`, every 2 s, `watchIdleMemory`) also frees the parked
images and buffers past their second and the spares past their 10 s. And `userland/metal/turnip-idle-bo-cache.patch`
(Turnip `tu_knl_darwin.cc`, appended to the Mesa list after the trace patch): `tu_darwin_bo_cache_trim_idle(age_ms)`
gives back the cached BOs no allocation took for that long; the plug-in's row thread calls it every 60 s with 30000. A
busy process takes its parked objects and cached BOs back within the spans, so both reach a still one only. Switches:
`boot-args-add=oneios-idle-spares=0` (the plug-in sets `METAL2VULKAN_IDLE_SPARES=0`) and `oneios-bo-cache-idle=0` (no
call), `docs/switches.md`.

Two lasting rows with the command pool row (`userland/metal/CommandPoolRow.inc`), from `m2v_memory_census` (the
runtime's census as of its last idle trim):

```
oneios-gpu-text: backboardd[64] GM p 7/448M u 210M e 2/128M d 11/400M cv 3/150M t 9 sh 0M bo -78M tuc 78M
oneios-gpu-text: cameracaptured[60] GH heap 9/272M used 180M top 64/12 64/3 32/32
oneios-gpu-text: cameracaptured[60] GH tex 380M pbuf 96M sbuf 40M
oneios-gpu-text: backboardd[64] RP enc +36000 inst +36100 split +100 barrier +0
```

`GM` (every 60 s when a figure, `tuc` included, moved by 8 MiB, or the trim gave BOs back): `p` pooled blocks with a placement / MiB, `u`
MiB placed in them, `e` kept empty pooled blocks / MiB, `d` dedicated blocks / MiB, `cv` the images metal2vulkan-rt converts a texture over a buffer into and back / MiB (2026-12-10, rt 0048's gauges: a two-plane YCbCr surface's texture is an `RGBA16Float` image of the surface's whole size, 8 bytes a pixel, rt 0011, and an extended-range one's, rt 0012; before, this place was `s`, the old runtime's spare image blocks, always 0 on rt; with rt 0049's boot words, on the S25 Ultra only, the textures over one surface share one image and a code format's is RGBA8 or RGB10A2), `t` the textures over those images (views not among them; rt 0049: `t` against `cv`'s count is how many share each image, a `t` that grows while `cv` stays is textures not released), `sh` MiB of rt's attachment shadows, `bo`
MiB of Turnip's cache given back since the last row, `tuc` Turnip's cache of freed BOs now (also carried on `GM` since 2026-11-29 because `rt`'s `m2v_command_pool_census` returns 0 so `CP` never prints; if a wide row would exceed `streamText`'s 63-character limit, it splits into `GM p ... d ...` and `GM cv ... t ... sh ... bo ... tuc ...`). `GH` (with each `GM` row, 2026-12-10, `m2v_memory_kinds`): `heap` the process's live MTLHeaps / MiB (each takes its whole size from rt at its making), `used` MiB placed in them, `top` the three biggest heaps' MiB size/placed; `tex` MiB of textures in rt's texture blocks (the converted images among them), `pbuf`/`sbuf` MiB of Private and Shared buffers (a buffer placed in a heap counts again). The bridge knows no labels (the frontend keeps them), so the rows name kinds and sizes. So `p` far above `u` is room in pooled blocks (the 64 MiB block size
and the room kept ahead, below), `d` is large images, `cv` part of `u` (the converted images are pooled). `RP` (every 5 minutes while encoders end): render
encoders ended, their render pass instances, the splits, of them at the program's memory barriers (section 7,
"Mobile"). `GH heap N/xM used yM top a/b ...`: the live MTLHeaps and the MiB they hold, the MiB placed in them, and
the three biggest as size/placed; with `oneios-heap-lazy=1` (5.5) a heap nothing is placed in holds none, so `x` can be
under the biggest heap's size.

Tested: metal2vulkan's own runtime tests on the build laptop on the patched stack (624bab3 + the 51 bridge patches +
the trace and pool patches + this one): the lib suite 1148 passed, the same 4 failing as on the stack without it
(`buffer_texture` x2, `exit_guard` x2); the device tests (`--cfg m2v_gpu`, Intel Iris Xe, ANV) 1397 passed, 15
failing, and the stack without it 13 failing in a parallel run: 10 in both (`buffer_texture` x2, `exit_guard` x2,
`completion_here` x2, `recorded_at_the_call`, `render_stage_digests::a_second_device...`, `ycbcr_device`,
`pipeline_wait_order`), the other 5 and 3 timing tests that failed in one run only; those 8 (and 2 neighbours) run one at a time all pass with
the patch (on the stack without it `teardown_threads` fails); the new `tests::idle_spares` makes a 4096x4096
render target (a 64 MiB dedicated block), drops it, and checks that a trim within the second keeps the parked image,
one past it frees it into a spare, one within 10 s keeps the spare and one past it frees it, and the census words.
Turnip's change is built for the phone; no host test reaches the darwin backend. Built on the build laptop
(`userland/metal/build.sh all`, own `METAL_WORK`): `NativeAdrenoMetal` CDHash `4b2f5d98...`, `libvulkan_freedreno.dylib`
`e674f5ee...` (both export the new entry points); with the camera plug-in (`fda818f2...`) the add-on
`combined.gpuaddon` is 12,327,696 bytes, sha256 `fa8e8c3a...`. Not booted. The proof on the
phone: the `GM` rows' `s` and `bo` at a still screen; backboardd's and WebKit's `oneios-gpu-kinds` own-task MiB falling
at a still screen with `gone` moving and no pressure rise (`oneios-mem`), and `tuc` near 0 in the `CP` rows of a still
process; frames no slower (`oneios-gpu-report` means).

The host's side, in xnuhost's log every 10 s while it changes (`virtio_gpu.rs`, the blob note): `gpu: 10 s: host blobs N (M
MiB), made +A unref'd +B`. N against the guest's `oneios-gpu-memory` live count says whether the host keeps blobs the guest
let go (N larger by more than the display's few 2D surfaces: a host leak); equal, the holding is the guest's.

**Where a surface's pixels go** (widgets, 2026-11-13). On the phone (2026-11-12 23:45) every widget was blank or white
while `WidgetRenderer_Default[174]` had a Metal device (`library validation of NativeAdrenoMetal: error 0`,
`libvulkan_freedreno.dylib: error 0`, `AGXAccelerator` opened 4 times, `WidgetRenderer_ 28+3 MiB` in the clients line).
How a widget reaches the screen, read in 24A446 and in the plug-in (not seen running): `WidgetRenderer_Default` is a
hidden app (`com.apple.chrono.WidgetRenderer-Default`, `WidgetRenderer.framework`) that hosts each widget's archived
SwiftUI view in a scene SpringBoard shows; SwiftUI draws through RenderBox (`RenderBox hosting configured - async? %d,
opaque: %d` in its log, or `RenderBox hosting disabled`), which renders with Metal in the widget renderer's own process
into IOSurfaces (RenderBox's CAMetalLayer path; NativeMetal presents a drawable when its command buffer completes) or
lets Core Animation draw; the render server (backboardd) then composites those IOSurfaces with its own Metal device. The
plug-in makes a texture over an IOSurface by importing the surface's mapping in the process
(`newTextureWithDescriptor:iosurface:plane:` -> a no-copy buffer -> `CREATE_BLOB_USER`, the caller's pages wired), so
each process imports the same physical pages as a blob of its own (a resource of its own on the host, its own udmabufs
over the same RAM memfd range, its own KGSL import): nothing is copied anywhere on this path, and nothing on it zeroes
or clears a surface. The steps where the image can be lost, and the line that shows each (the staged driver's hooks,
`staged/gpu.rs` `GPU3D`, `OneiOSAdreno.cpp` `trail::`, printed with the GPU report while they change):

| Step | Line | What says the image went missing there |
|---|---|---|
| The widget renderer draws with Metal at all | `oneios-gpu-surfaces: WidgetRenderer_ submits +N; writes +W ...` | `submits` 0 (no GPU work); submits but `writes +0` (it renders into no IOSurface: private textures only, or Core Animation draws it) |
| Its GPU work into a surface finishes | the same line: `done +D (closed +C)` | `done` far below `writes`, or only `closed` (the command buffers never complete) |
| The pages of the surface get the pixels | `oneios-gpu-pixels: WidgetRenderer_ S surfaces (M MiB): zero Z, white W, flat F, drawn D; changed X` | its surfaces `zero` (the GPU wrote elsewhere, or not into a format the pages show: a texture the runtime keeps apart and never copies back), `white` (what it drew is white) |
| The render server imports the same pages | `oneios-gpu-pixels: backboardd ...; pages of another process's surfaces N (WidgetRenderer_)` | `N` 0 while the widget renderer has surfaces: the render server never textures them, or gets other pages |
| The render server reads the surface after the write | `oneios-gpu-surfaces: WidgetRenderer_ ... on S surfaces: R since read by another (backboardd), U by none, T read while written` | `R` 0 (no GPU read of them), `T` high (it samples them while the widget's GPU work is still writing: on KGSL the render server's queue runs first, and this plug-in pin never asks the kernel's `SurfaceAwaitWriters` wait) |
| CPU access to GPU-drawn surfaces | `oneios-gpu-locks: 10 s: NAME n (GPU-written g, read-only r)` and `oneios-gpu-sync: ... CPU locks +L ... waited +A, gave up +B` | a snapshotter reading them (`gave up`: the lock waited 500 ms for GPU work that did not end) |
| The host keeps the GPU coherent with the CPUs | `gpu: KGSL imports ... coherence dropped by KGSL D` (xnuhost, section 2.4) | `D` above 0 |

The lines (examples, not from a run):

```
oneios-gpu-sync: 10 s: tickets +40 ended +40 (closed +0, not kept +0); CPU locks +12 (read-only +10, no wait +0): waited +2, gave up +0, mean 900 us, max ever 4000 us; reads that waited for writers +0, gave up +0, max ever 0 us
oneios-gpu-surfaces: WidgetRenderer_ submits +40; writes +24 done +24 (closed +0) on 6 surfaces: 5 since read by another (backboardd), 1 by none, 0 read while written; reads +2: others' +0 (while written +0), with no GPU writer +2
oneios-gpu-pixels: WidgetRenderer_ 6 surfaces (5 MiB): zero 0, white 1, flat 0, drawn 5; changed 3; pages of another process's surfaces 0 (-)
oneios-gpu-pixels: backboardd 40 surfaces (90 MiB): zero 2, white 4, flat 3, drawn 31; changed 9; pages of another process's surfaces 33 (SpringBoard)
oneios-gpu-locks: 10 s: SpringBoard 12 (GPU-written 3, read-only 10); other processes 0; surfaces forgotten for room 0
```

- `oneios-gpu-sync` is the tunnel's own IOSurface counters (`DroidVMVirtioGpu3D.cpp` `surfaceAccess`, `surfaceTrap`,
  `awaitWriters`), which nothing printed before: tickets (one per command buffer that names surfaces) begun and ended,
  ended because the connection closed, uses not kept (its table of 4096 full); CPU locks of IOSurfaces
  (`IOSurfaceLock`) and how many waited for GPU work, gave up after `droidvm_surface_wait_ms` (500), their mean wait;
  the render server's waits for other processes' writers (only a plug-in that asks for them: this pin does not).
- `oneios-gpu-surfaces`, one line per client that submitted or named a surface since the last report, by IOSurface ID
  (from what each command buffer names as it commits: NativeMetal's surfacesync, the surfaces it renders into and those
  it samples): its submissions; its writes begun and ended; the distinct surfaces whose last write ended in the
  interval, and of those how many another client read since (and who), none did, or another read while a write was in
  flight; its own reads of other clients' surfaces (and of surfaces no GPU wrote: a CPU-drawn backing store).
- `oneios-gpu-pixels`, one line per client whose figures changed, by blob: each IOSurface the client imported for the
  GPU (`CREATE_BLOB_USER` over a mapping tagged `VM_MEMORY_IOSURFACE`: the "wired IOSurface" of `oneios-gpu-kinds`),
  read here from its guest pages (`phystokv`, the identity on the RAM window): 8 pages spread over the surface and 16
  pixels in each, all zero, white (every byte 0xf0 or more), one other value, or drawn; "changed" is the import whose
  pixels differ from the last report's; "pages of another process's surfaces" is the import whose first page is the
  first page of an IOSurface another client imported (one physical range seen by both), with the client most of them
  share with. Up to 1536 imports are followed (`table full: some imports not read` when more are not).
- `oneios-gpu-locks`: who locked GPU-used surfaces with the CPU in the interval (the first eight processes).

A client slot is reused when its connection closes and another opens: a line names the slot's current process. What was
checked (Linux PC, 2026-11-13): `kernel gen gpu` in a hosted kernel build compiled `OneiOSAdreno.cpp` with no warning
and the staged driver with the hooks of the trail, and linked `liboneiosgpu.a`; the staged driver with the
`oneios-gpu-read-wait` hook too, compiled alone with the build's own command for an iokit source (it was added after
that build's tool was made); `cargo test -p oneios-kernel --test golden` 10 of 10. **Not done** (the work was paused):
the whole kernel's link, the prelink (`kernel.kc`, audit, stubs check) and a PC boot with these hooks; qemu has no 3D, so
a PC boot would only show that the kernel boots with them, none of these lines. Not yet run on the phone.

**The next phone boot (widgets, 2026-11-13).** The kernel and runtime of this change, the image's `xnuhost.conf`
`boot-args` as the baseline's plus `oneios-iouc=WidgetRenderer_Default,chronod` (0029: every IOSurface user-client call
those two make whose answer changes, so a refused lookup or create shows). Unlock, look at a home screen page with
widgets for a minute (add one from the gallery if none), swipe to it and away twice, and return. From xnuhost's log:
`oneios-gpu-surfaces`, `oneios-gpu-pixels`, `oneios-gpu-locks`, `oneios-gpu-sync` (all of them), `oneios-gpu-clients`,
`oneios-gpu-kinds` and `oneios-gpu-sizes` for `WidgetRenderer_` and `backboardd`, `oneios-gpu-text` and
`oneios-gpu-open`/`oneios-gpu-plugin` for `WidgetRenderer_Default`, `oneios-iouc: WidgetRenderer_Default` and
`chronod`, drm2kgsl's `guest import: KGSL ...` and the host's `gpu: KGSL imports ...`. From iOS's own log
(`oneios-tool phone pull-data data.img`, then):

```
oneios-tool ioslog show data.img --boot last --proc WidgetRenderer_Default --type error,fault
oneios-tool ioslog show data.img --boot last --proc WidgetRenderer_Default --grep 'native-metal|refused|Unsupported|444|_RB4|MTL|Metal|IOSurface|drawable'
oneios-tool ioslog show data.img --boot last --proc WidgetRenderer_Default --grep 'RenderBox|Rendering view|placeholder|Placeholder|Archive was nil|Content load failed|Snapshot|archive'
oneios-tool ioslog show data.img --boot last --proc chronod --grep 'placeholder|timeline|archive|snapshot|extension|reload|fail|error'
oneios-tool ioslog show data.img --boot last --proc backboardd --grep 'native-metal|refused|Unsupported|IOSurface|surface import'
oneios-tool ioslog show data.img --boot last --proc SpringBoard --grep 'widget|Widget|WidgetRenderer|scene|placeholder'
oneios-tool ioslog show data.img --boot last --subsystem com.apple.chrono
oneios-tool ioslog checks data.img --boot last
```

What each would mean, as guesses to test: `native-metal: ... Unsupported ... 444` or `_RB4` in the widget renderer is
RenderBox drawing widgets into its own two-plane 4:4:4 IOSurfaces, which NativeMetal does not render into (Droid-VM's
note in `build-adreno-metal-plugin.py`: the iPad's Weather widget showed rows of stray colour until RenderBox was told
`MTLGPUFamilyApple2` by the caller's image path), with `oneios-gpu-pixels: WidgetRenderer_ ... zero` beside it; then
the fix is the plug-in's (built on the Mac, a new trust list and image seed). `placeholder` / `Archive was nil` /
`Content load failed` is the widget's content never reaching the renderer (chronod and the widget extensions: no GPU
cause). Drawn widget surfaces (`drawn`) that backboardd shares the pages of and reads after the write, while the screen
shows white, put the loss in the render server's composition. If `read while written` is well above 0, a second
session with `oneios-gpu-read-wait=1` added says whether the order of the two processes' GPU work is the cause
(widgets drawn with it, blank without). For the keyboard hang (`docs/newtodo.md` 11, 12): the image's
`xnuhost.conf` `boot-args` as the baseline's, with its `oneios-ubt...` part replaced by

```
oneios-ubt=Spotlight,kbd,backboardd oneios-ubt-at=300 oneios-ubt-every=10 oneios-ubt-count=150 oneios-iouc=kbd,Spotlight oneios-sysfail=kbd,Spotlight
```

(`oneios-ubt-count` is 0061's, on `fix-wifi-late-2`: without it the samples go on every 10 s to the end). Then unlock,
open Settings > Wi-Fi, tap a network and type its password for a minute, and return. From xnuhost's log, the lines
from 2 minutes before the keyboard to the return: `oneios-gpu-memory`, `oneios-gpu-clients`, `oneios-gpu-sizes`,
`oneios-gpu-kinds`, `oneios-gpu-ages` (backboardd, Spotlight, kbd, Preferences), `gpu: 10 s: host blobs`, `gpu: 10 s
host:`, `display: ... flushes`, `oneios-cpu:`, `oneios-perf:` (all of its lines, with `kernel_task: ... most:`),
`oneios-mem:` (four lines), both `memory:` lines, `thermal:`, `input: touch:`, `oneios-ubt:` (each report's lines;
name a thread's addresses with `oneios-tool sym ADDR...`, then `--slide`), `oneios-iouc: kbd`/`Spotlight`,
`oneios-sysfail: kbd`/`Spotlight`. From iOS's own log (`oneios-tool phone pull-data data.img`, then, with `--boot last`
and `--since`/`--until` around the keyboard):

```
oneios-tool ioslog show data.img --boot last --proc kbd --type error,fault
oneios-tool ioslog show data.img --boot last --proc kbd --grep 'ANE|Espresso|E5RT|e5rt|[Nn]eural|LanguageModel|[Mm]odel|timeout|retry'
oneios-tool ioslog show data.img --boot last --proc Spotlight --type error,fault
oneios-tool ioslog show data.img --boot last --proc Spotlight --grep 'ANE|Espresso|E5RT|MTL|Metal|GPU|embedding|query|index|timeout|retry'
oneios-tool ioslog show data.img --boot last --proc InputUI --grep '[Kk]eyboard|session|timeout|fail'
oneios-tool ioslog show data.img --boot last --proc SpringBoard --grep 'UIKeyboard|RemoteKeyboard|[Kk]eyboardArbiter|InputUI|focus'
oneios-tool ioslog show data.img --boot last --proc Preferences --grep '[Kk]eyboard|password|join|timeout'
oneios-tool ioslog show data.img --boot last --proc backboardd --grep '[Kk]eyboard|IOSurface|texture|memory|watchdog|hang|stall'
oneios-tool ioslog show data.img --boot last --subsystem com.apple.TextInput
oneios-tool ioslog show data.img --boot last --proc kernel --grep 'memorystatus|jetsam|idle_demotion|stuck'
oneios-tool ioslog checks data.img --boot last
```

The phone's numbers before this split (backboardd 20 -> 383 -> 431 -> 460 -> 543 -> 925 MiB in 16 min, 2026-11-11) mixed both
kinds; the steps at 543 and 925 came after SpringBoard restarts (it aborted on `processIdentity`, not a GPU fault). The
plug-in keeps each imported surface while anything else in backboardd still retains it and lets it go at the next import, a
command buffer's completion or memory pressure (`NativeBridgeMetalFrontend.mm`, `surfaceBuffer`), and trims the runtime's
empty blocks every 2 s; whether a dead SpringBoard's windows are let go is what "wired" after a restart will show.

"render server frames" are backboardd's fenced submissions (the tunnel counts the compositor's, `droidvm_virtgpu_rs_fences`):
one or more for every frame CoreAnimation draws with Metal, with the time from submission to the GPU being done. While the
screen changes (swipe on the lock screen) they should grow by about the frame rate; if the swaps grow and they do not,
CoreAnimation draws on the CPU. A device that was made but never used shows contexts and blobs with no submits.

`0xe00002d6` (`kIOReturnTimeout`) from the tunnel is mostly not a stall. Turnip's Darwin backend polls fences with a timeout of
0 (`dw_wait_fence_raw(dev, fence, 0)` as it sweeps its retired buffers, and `vkGetFenceStatus`), and the tunnel answers an
unsignalled fence that way; those are not counted. A real wait runs in 100 ms slices and sleeps on the device's interrupt, and
only one that runs out is counted, as "fence timeouts" in the report. In `oneios-iouc` the polls show as status changes
between `0x0` and `0xe00002d6` on the one tunnel selector.

The plug-in's own path in backboardd, by its markers (`oneios-gpu-open` types `0x4147xxxx`): `6800`, `6801`, `6A..` (what the
render server reads for its framebuffer format), `681x` (which cache folder served), `6802` device made, `6803` handed to
Metal; 3 s later its scanout thread opens type `0x4148` (`6700`, `6701`, `6702`). So an open of type `0x4148` by
backboardd already means the device was made.

**The user-client interface** (what `NativeAdrenoMetal.bundle` and Turnip's vdrm backend call; nothing here differs
from Droid-VM's, the header is `external/NativeAdreno/DroidVMVirtgpuABI.h`):

1. `IOServiceGetMatchingService(IOServiceMatching("IOAcceleratorES"))`; the service's class is `AGXAccelerator`.
   Metal's own discovery reads `MetalPluginName` and loads `/System/Library/Extensions/NativeAdrenoMetal.bundle`,
   class `NativeAdrenoMetalDevice`.
2. `IOServiceOpen(service, mach_task_self(), 0x4149, &connection)`: an `AGXDeviceUserClient` for virtgpu alone (one
   connection is one DRM context). Type `0x4147` (NativeAdreno's own KGSL-style client) is refused here: there is no
   hardware behind it. Type `0x4148` (display hand-off) opens and answers through the display archive's presenter.
   Types `0x4147xxxx` with nonzero `xxxx` are progress markers, not connections (`kIOReturnUnsupported` by design).
3. Every call is `IOConnectCallStructMethod(connection, any selector, in, inSize, out, &outSize)` with `in` =
   `{uint32 'NTNL' (0x4e544e4c), uint32 method}` followed by the op's record, `method = 0x7200 + op`
   (`DROIDVM_VIRTGPU_GETPARAM` 0 ... `CREATE_BLOB_USER` 9, and DroidVMVirtioGpu3D.cpp's two after them), and `out`
   exactly the op's reply size. Input over 4096 bytes arrives as a memory descriptor (the same header first; at most
   65536 + 64 bytes).
4. `MAP` returns an address in the caller's task: the context's response buffer (from the host's pool) or a blob's
   guest pages. `EXECBUFFER` with `DROIDVM_VIRTGPU_EXEC_FENCE` answers a fence number, `WAIT_FENCE` waits for it.
5. Closing the connection (or the process dying) destroys the context and unmaps what it mapped.

**`0024-gpu-pool.patch`.** The pool (`/arm-io/virtio-gpu` `drm-host-pool`) is 8 MiB of the host's RAM object between
the kernel's window and the boot framebuffer. The driver maps a context's response buffer from it with
`IOMemoryDescriptor::withPhysicalAddress`, into the client's task and (self-test) at a kernel address. The hosted
pmap handed only window pages to the host's `task_map` / `kernel_map`; the patch adds the pool's range
(`hosted_pa_in_gpu_pool`: from the end of the window to the boot framebuffer, at most 64 MiB), as `0020` did for
the boot framebuffer. copyin/copyout on a pool page still fail (it is not behind `phystokv`).

**Tested on the PC** (`HOSTED_OUT=adreno`, the series through `0024`, display and key store archives linked,
`kernel.kc` from `kernel/prelink/build.sh`, `qemu-aarch64`, 8 vCPUs, boot arguments `oneios-gpu-metal=1
oneios-adreno-selftest=1`):

```
oneios-gpu: the host offers no 3D (features 0x100000000): display only
droidvm-gpu: published for the virtio GPU
droidvm-gpu: Metal accelerator stage 5 status 0
oneios-adreno: selftest: IOKit matched IOAcceleratorES: class AGXAccelerator (parent IOGPU), 136 bytes, MetalPluginName NativeAdrenoMetal, registered 1, chains 5
oneios-adreno: selftest: user client AGXDeviceUserClient opened with type 0x4149; GETPARAM(ABI_VERSION) through the tunnel: status 0, value 1 (the 3D device is not there: gpu state 2)
```

Stage 5 is "registered"; chains 5 is both class chains adopted. The same boot went on through the display's start
and the key store to `hello, launchd` (7 minutes; stopped there by its timeout, before `backboardd`). The kernel
booted had the series through `0022` and the pool patch; the full series with the lead's `0023` and `0024` was
then built from scratch and not booted. **Not tested:** anything past `GETPARAM`
(`CONTEXT_INIT`, blobs, `MAP`, `EXECBUFFER`, fences: they need the host's renderer, and qemu has no KGSL); the pool
mapping of `0024` (no pool property without a renderer); an open from a user process (the sandbox's verdict, the
grant, the user client's method filter); the accelerator's destructor path; anything on the phone. The static
member `AGXAccelerator::superClass` keeps the parent's unslid link address (nothing read it in this boot).

### 5.2 iOS 16.5 without a Metal device: CoreImage's OpenGL ES fallback (fix/a56-ios16-faults, 2026-11-24)

**The fault (the Galaxy A56, OneiOS issue 73, boot of 2026-11-24 21:47, v0.1.24):** after the user turned Bold Text on
(Settings > Accessibility > Display & Text Size; iOS restarts SpringBoard for it), SpringBoard died at every start, 9
times: `trap kind 2 signal 11 far 0x0 esr 0x82000005 access 4; pc 0x0 lr 0x1c261c58c ... x0 0x0 x1 0xb71`, status 0xb.
Read in 20F66's `dyld_shared_cache_arm64` on the build laptop (`out/ios16-cache`; the shared region's slide 0x2db08000,
from the `oneios-srprot` lines' `vm_protect 0x203478000-0x208960000`, which is the `.27.dylddata` mapping
0x1d5970000 + 0x54e8000, slid; `oneios-tool sym --slide 0x2db08000`, `sym find`, `sym callers`, `ipsw dyld a2s`):

- lr = `CI::GLContext::init() + 0xcc`: `blr x8` with `x8` = the GL dispatch table's glDisable and `w1` = 0xb71
  (`GL_DEPTH_TEST`). The table comes from `GetMacroContext` -> `wrapGetMacroContext`, which zeroes 712 bytes and fills
  them only when `-[EAGLContext getMacroContextPrivate]` answers; there was no EAGL context, so the table stayed zero.
- How it got there: `-[CIContext initWithOptions:]` (0x19497ef1c unslid) makes a Metal context when
  `CIMetalCopyDefaultDevice` has a device, and otherwise calls `+[CIContext internalGLContextWithOptions:]`
  (0x1949bd62c), which tail-calls `internalContextWithEAGLContext:nil options:` -> `CI::GLContext(ShareContextInfo,
  ...)` -> `init`. `kCIContextUseSoftwareRenderer` (`software_renderer`) does not avoid it, `CIGLIsUsable` is
  `mov w0, #1` (`wrapGLIsUsable`), and iOS 16's CoreImage has no CPU renderer. The A56 has no Metal device on iOS
  16.5 (`oneios-adreno: no Metal accelerator ...`, gpu=2d) and no OpenGL ES driver of any kind.
- Who asked: with Bold Text, UIKit's styled images, `+[CUIShapeEffectStack sharedCIContext]` -> `contextWithOptions:`
  (the owner's iOSPlus10 port found the same fault on 20H392, its `docs/boldtext-crash.md`, with a whole backtrace:
  the same `CI::GLContext::init() + 204`). Any app that reaches a CIContext without Metal can die the same way.

**The fix:** a text fixup xnuhost adds for an image set of build 20F66 (`config::ios16_fixups`,
`runtime/xnuhost/src/config.rs`): `dyld_shared_cache_arm64.07,a162c,e30302aa88512490,000080d2c0035fd6`, the first two
instructions of `internalGLContextWithOptions:` (`mov x3, x2; adrp x8, ...`) become `mov x0, #0; ret`. The GL
fallback answers no context, `initWithOptions:` returns nil (its own path when the GL context is NULL), and CoreUI's
`_newFlattenedImageFromShapeCGImage:...` sends `render:toBitmap:...` to nil: the styled image is a blank bitmap instead
of a crash [I: read in the code, not seen]. A Metal device is taken before the fallback, so the A56's Metal plug-in
(docs/a56-gpu.md) is not affected when it is there, and no other caller of the fallback exists in the cache (`sym
callers`). `--set ios16-fixup=0` leaves it out (the A/B switch). The runtime alone: no image remake, no kernel.

**What it does not do:** draw. With Bold Text on, glyphs or symbols that UIKit styles through CoreUI may show blank
[I]. The full fix is a GL that works without a GPU or a Metal device: iOSPlus10's `userland/negronigl` (EAGL on
Mesa: freedreno, or softpipe on the CPU, with the GLI dispatch slots CoreImage reads) is that, written for 20H392
(its GLI table offsets are 20H392's, its route for apps untested on a phone there): a port to 20F66 and to the A56
(softpipe, or radeonsi with the Metal work) is a separate job, not done. iOSPlus10's other stop-gap, Bold Text kept
off in the root, is not taken: a fresh 20F66 Data store has the switch off already, and the user's own choice stays.
**The proof on the A56:** `ios16: 1 text fixup(s) added: ...` and `text fixups: 3 for /chosen text-fixups`, the kernel's
`text-fixup: dyld_shared_cache_arm64.07+0xa162c (8 bytes) applied`, and with Bold Text on no `trap ... pc 0x0 lr
0x1c261c58c` (the lr moves with the slide: `CI::GLContext::init + 0xcc`) and no `crashed: SpringBoard`.

**With the A56's OpenGL ES** ([a56-gpu.md](a56-gpu.md) 4a, 2026-11-25) the fixup is left out. That holds when xnuhost
picked the amdgpu renderer, found `OneiOSRadeonGL.bundle` in the same gpuaddon, and the guest's boot arguments say
`oneios-gpu-amd-gl=1` (`config::ios16_gl_driver`). The bundle answers CoreImage's EAGLContext: on radeonsi, or on
softpipe when radeonsi does not open in that process (every process but backboardd). So CoreImage draws Bold Text's
styled images instead of a blank bitmap: the full fix this section names. Its line is `ios16: CoreImage's GL fallback
fixup left out: oneios-gpu-amd-gl=1, OneiOSRadeonGL answers its EAGLContext`. A hand-written `oneios-gpu-amd-gl=1`
without the bundle keeps the fixup (the kernel would name a bundle that is not there). `oneios-gpu-amd-gl=0` in the
conf keeps it too. Test: `ios16_coreimage_fixup_is_left_out_only_with_the_a56_gl_driver`.

### 5.3 The GPU readback tool (rt 0056 and the bridge's `stat.rs`, 2026-12-11; built and host-tested, not booted)

A lasting debugging tool: what a named Metal kernel or render pass left in the textures and buffers it reaches, read
back on the phone without a capture. It exists for the photograph's colour (zm80: neutral input stills, green
midtones in the coded picture), where the stage that makes the green is one of NRF's fragment and compute passes.

- **Off by default, nothing paid.** No boot word: each command buffer, encoder, dispatch and `setLabel:` reads one
  `OnceLock` and goes on. No system call, no allocation, no copy (invariant M-3).
- **Boot words** (`boot-args-add=`, `userland/metal/rt/RtSwitches.inc` turns them into `METAL2VULKAN_GPU_STAT_*`):
  - `oneios-gpu-stat-kernels=A,B,PREFIX*`: the compute functions, and the render pipelines' fragment functions (the
    vertex function where a state has none), to read after every dispatch or pass. A trailing `*` is a prefix.
  - `oneios-gpu-stat-labels=LABEL,PREFIX*`: every compute dispatch and render pass of the first command buffer whose
    `label` is listed. `oneios-gpu-stat-label-count=N` takes the first N such command buffers (default 1).
  - `oneios-gpu-stat-max=N`: at most N dispatches and passes a process (default 256).
  - `oneios-gpu-stat-grid=N`: the grid's side, 4 to 256 (default 64).
  - `oneios-gpu-stat-process=NAME`: only that process (default: every process that matches).
  - `oneios-gpu-stat-from=NAME,PREFIX*` (2026-12-11, zm82): from the first dispatch or pass of one of these on, every
    dispatch and pass of the process, up to `max`. Alone it turns the tool on. Line `gpu-stat: cb N from NAME on, every
    compute dispatch and render pass read back`.
  - `oneios-gpu-stat-trail=N` (2026-12-11, zm82): at the first dispatch or pass read back, the names of up to N before
    it, oldest first, in one line (default 0, at most 200): `gpu-stat: the N dispatches and passes before cb M NAME: cb
    K name; ...`. zm82 found the photograph's green already in NRF's coarsest fused chroma (`FuseChromaTopBand_Frag`
    252x189: `mean -0.208 -0.254`, every sample below zero for a neutral scene), so the stages before the fusion, which
    build each frame's chroma pyramid, are next; their names were not known. A render pass with no colour attachment
    is not in the trail.
- **What it does.** After a matching dispatch the compute encoder copies, before its next dispatch, `grid` rows of each
  texture the kernel's interface names (level 0, slice 0) and samples of each buffer (all of it up to 1 MiB, else
  `grid` pieces of 256 bytes) into one Shared block of its own. rt 0056 records those copies in the encoder with the
  blit encoder's barriers, so the next dispatch cannot overwrite what is read. After a matching render pass a blit
  encoder of its own copies the colour attachments the same way. Once the command buffer completes, before its waiters
  wake, each resource is decoded by the Vulkan format the copy moved (unorm, snorm, integers, half and float, the 10-
  and 11-bit packed formats), `grid` points a row, and said as one line through `os_log`. A texture of more than
  32 MiB of rows is named without a read.
- **The lines** (`oneios-tool phone pull-log` and grep `gpu-stat:` in cameracaptured):
  - `gpu-stat: on (kernels [...], labels [...], 1 labelled command buffers, at most 256 reads, grid 64)` once a
    process, the first time it makes a command buffer.
  - `gpu-stat: cb 12 "LABEL": every compute dispatch and render pass read back` when a label takes a command buffer.
  - A texture: `gpu-stat: cb 12 "LABEL" #3 compute NAME (threadgroups 63x47x1, threadgroup 32x32x1): w tex 1 RG8Unorm
    2016x1512 R8G8_UNORM: mean 0.502 0.498 min 0.443 0.451 max 0.561 0.553 (64x64 points, NaN 0, inf 0, zero 0)`.
    The access is `r`, `w` or `rw` from the kernel's interface; `att N` is a render pass's colour attachment.
  - A buffer: `... r buf 2 len 4096 at 0 (4096 bytes read): f32 mean ... min ... max ... (finite N, NaN N, inf N),
    zero words N` (the words read as `float`).
  - Chroma by luma: for each two-channel texture of a dispatch or pass that also reaches a one-channel one, the
    two-channel means by the one-channel value's quarter at the same places: `... w tex 1 by r tex 0's value: [0,.25) 3000 at
    0.500 0.500; [.25,.5) ...`. Over the photograph this is the luma-banded green directly.
  - `the command buffer failed (...); its reads below are not to be trusted` where the command buffer ended in an error.
  - `OneiOS rt switches: ... gpu_stat=KERNELS|LABELS` in every process (`-|-` when off).
- **Cost when on.** One Shared allocation and a few copies a matching dispatch (64 rows of a 4032-wide RGBA16F texture
  are 2 MiB); the decode runs on rt's completion thread. Keep the lists short and take the words out after the boot
  that needs them: it is a probe of what the GPU computed, not a setting.
- **Tests.** The bridge's unit tests, 18 with six of `stat` (patterns, the switch off and bounded, texel decoding,
  sample rows and buffer pieces, statistics with NaNs, chroma banded by luma); rt's unit tests 245 (2 ignored); rt's lavapipe test
  `every_device_copies_between_two_dispatches` (a buffer and a texture copied between two dispatches hold the first
  dispatch's values; the 27 blit tests unchanged); `abi_smoke` on lavapipe (the command buffer labelled `abi-smoke`:
  `scale_and_offset`'s output `f32 mean 382.500 min 0.000 max 765.000`; the `colored_fragment` pass:
  `RGBA8Unorm 8x8 R8G8B8A8_UNORM: mean 0.250 0.050 0.750 1.000`); `oneios-ios` `the_frontend_edits_fit_the_pinned_frontend`
  (`check_label`). Not booted.
- **For the green photograph (next boot).** NRF's fusion bands are fragment passes and its tone mapping a compute
  kernel, so one word covers both:
  `oneios-gpu-stat-kernels=FuseChromaTopBand_Frag,FuseChromaBand_Frag,FuseLumaTopBand_Frag,FuseLumaBand_Frag,DenoiseRemixLumaChroma_frag,DenoiseLumaDenoiseRemixChroma_frag,DenoiseChroma_frag,defringe_still,LTM oneios-gpu-stat-process=cameracaptured`.
  Where each stage's chroma leaves 0.5 by luma quarter (`by ... value:`) is the stage that makes the green; a stage
  whose input is neutral and output green is the one to read in the translator.
- **What it found (zm84, metal-preview10).** The green photograph is not a translator fault. The tool read NRF's pyramid
  kernel (`kernelRec709DownsampleCbCrFilterOrder2`: biased `0.501 0.502` in, signed `0.006 0.001` out, as its AIR
  says), `correctGTC` (signed chroma taken as biased: `0.217 0.165` out, which its AIR's arithmetic gives exactly) and
  the fusion bands (`-0.204 -0.247` at 252x189): every pass computed what its own code says, and the mismatch is NRF's
  `inputColorSpace` 1, made by the camera plug-in's metadata (no `BlackLevel`). Fixed in the plug-in
  (`userland/camera/README.md` "The photograph's green: NRF's input colour space 2"; `docs/camera-pipeline.md` gap
  1b). rt's handling of mip levels, level views, LOD sampling and `generateMipmaps` was not read further: no stage on
  this path uses them (NRF's pyramids are compute kernels writing each level's own texture), so no mistranslation there
  is proven or ruled out. Not done: reading the textures bound to a render pass's fragment and vertex stages (only its
  colour attachments are read) and blits in the trail.
- **Built** on the Mac 2026-12-11 as `out/metal-preview8/NativeAdrenoMetal.gpuaddon` (all 48 rt patches; rt id
  `a03375e399d7110c3679c62eea1b3a48`, Turnip pipeline cache id `42da4000b207680dd2bd36e3c548b9f5ece9a1b5` (unchanged),
  NativeAdrenoMetal CDHash `94dfd687e0e8a43a133df1bb52bd7d8880face96`, `libvulkan_freedreno.dylib` CDHash
  `ffd3876450d227e40f0e506317cf38de10ecd822` (unchanged), gpuaddon sha256
  `b70d6b962c4dc4b2260ba29ab6752b7ee0d3bde2f669c2566286adf594779d37`). Without a `oneios-gpu-stat-*` word it behaves
  as `out/metal-preview7`. Not booted.

### 5.4 Held surface imports go when their surface is gone, every 2 s (2026-12-11; built as out/metal-mem1, not booted)

zm111 (the S25 Ultra): after the Camera closed, cameracaptured kept 408 MiB of IOSurfaces wired for the GPU to the end
of the log, minutes later: `oneios-gpu-text: cameracaptured[60] GH tex 0M pbuf 0M sbuf 408M` (no textures, no pools)
and `oneios-gpu-kinds: cameracaptured own task 132 (26 MiB) ... wired IOSurface 44 (408 MiB)` at 6561, 6591 and
6621 s (`oneios-tool log mem` shows it). The frontend holds a surface's import (`gHeldImports`, NativeMetal's
`surfaceBuffer`) while anything else in the process still retains the surface, and let go of the held imports whose
surface only the import retained at three times only: the next import, a command buffer's completion
(`trimHeldImports(false)` in `-finish`) and memory pressure. A process whose GPU work stopped before its surfaces were
released (cameracaptured after the Camera closed: its last command buffers completed while the capture graph still
held its pools) never got there, so its imports kept the surfaces and their pages wired (the import's `CFRetain`
keeps the IOSurface; CREATE_BLOB_USER wires its pages) until the Camera opened again. memorystatus never reached the
pressure level in zm110 or zm111 (available 973-1300 MiB, above the 833 MiB soft threshold), so the pressure
handler never ran either.

The fix (`oneios-tool ios metal-stage-edit`, the frontend edit of the idle timer in
`tools/oneios-tool/crates/oneios-ios/src/metal.rs`): the idle timer that trims the runtime's empty blocks every 2 s
(`watchIdleMemory`, in every Metal process) also calls `trimHeldImports(false)`, so a held import whose surface is
gone goes within 2 s however the process's GPU work stands. A live surface is never let go (the same test of the
retain count as at a completion), and the cost is one pass over the held imports under their lock every 2 s (tens
of entries). Every device and every Metal process get it (a leak fix, no switch); rollback: stage the previous
`NativeAdrenoMetal.gpuaddon`.

Tested: `cargo test -p oneios-ios` (`the_frontend_edits_fit_the_pinned_frontend` applies every edit to the pinned
NativeMetal b0d6a07 and checks the timer's text). Built on the Mac 2026-12-11 as
`out/metal-mem1/NativeAdrenoMetal.gpuaddon` (`oneios-tool build guest metal --build 24B156 --out out/metal-mem1`, the
rt tree of `out/metal-preview10`, `out/m2v-rt-photo`; the edit is in the staged frontend): NativeAdrenoMetal CDHash
`a2be7fa7b469efdab771bc7d5e37bd206ba923af`, `libvulkan_freedreno.dylib` CDHash
`2447ebd7143d845564e60896cc40f8b014a74dcb` (relinked; its Turnip pipeline cache id
`42da4000b207680dd2bd36e3c548b9f5ece9a1b5` unchanged, so the shader caches stay valid), gpuaddon sha256
`067aabc14c77f8d179823a79f082c1bce90af77b7d068827c6cdc424a16dc111`. Otherwise as `out/metal-preview10`. Not booted.
What proves it on the phone, with the Camera opened and closed: within 2 s of the Camera's last
`GH tex 0M` row, cameracaptured's `GH ... sbuf` near 0 (not 408M) and `oneios-gpu-kinds: cameracaptured ... wired
IOSurface` near 0, the `oneios-wired` IOSurface owner falling by the same amount, and `oneios-tool log mem`'s
`shared_buf` column for cameracaptured at 0 between Camera sessions.

### 5.5 Heaps take memory when used, and textures over surfaces lie in place (2026-12-11; built as out/metal-mem2, booted zm118)

What held the guest's RAM in the camera (the S25 Ultra, `oneios-tool log mem`): zm113's least available sample
(1373 MiB of 5886, 34 MiB free) had 3340 MiB wired, 1363 of it GPU memory of the processes' own and 862 imported
surfaces; cameracaptured 550+710 MiB, backboardd 586+138. zm115 (out/metal-mem1): at the first tele switch (276
frames dropped) the guest had 1 MiB free, wired went 2580 -> 3376 MiB in 30 s and cameracaptured's rows went from
`GM p 15/343M`, `GM cv 18/265M`, `GH heap 4/2M used 0M`, `GH tex 318M ... sbuf 142M` to `GM p 20/775M`,
`GM cv 23/370M`, `GH heap 44/305M used 4M top 288/0 2/2 2/1`, `GH tex 442M ... sbuf 403M`. Of the 432 MiB its pool
grew by: 288 MiB is one MTLHeap with nothing placed in it, 105 MiB five more converted images (the new lens's
surfaces), the rest plain textures; the 261 MiB more of `sbuf` are the new lens's surfaces imported. The same empty
heap stood in zm113's first session (`GH heap 22/293M used 0M top 288/0 1/0 1/0`), and a 384 MiB one later in zm115
(`GH heap 18/389M used 1M top 384/0`).

**Lazy heaps (the rt bridge, `userland/metal/rt/bridge/src/abi/memory.rs`).** The bridge made a heap by taking one
block of its whole size from rt at `newHeapWithDescriptor:` and kept it to the heap's release, whatever was placed in
it; every block is wired guest memory. With `METAL2VULKAN_LAZY_HEAPS=1` (boot word `oneios-heap-lazy=1`,
`userland/metal/rt/RtSwitches.inc`; the `galaxy-s25-ultra` host row adds it) a heap takes its block at its first
placement (`HeapInner::enter`, from `nmb_heap_new_buffer` and `nmb_heap_new_texture_swizzle`) and gives it back once
no resource made in it is left (each counted until it went through the retire gate, `HeapInner::gone`) and none has
been made for the idle trim's time: the frontend's 2 s timer (`nmb_device_trim_memory(.., 2000)`, so 2-4 s after the
last resource went) or at once under memory pressure (`.., 0`). A heap used for each photograph keeps its block
between photographs taken within that time. The heap answers its size (rounded up to rt's 64 KiB granule, as a
block's length is) and its placements as before; `useHeap:` of a heap with no block uses nothing. If the block cannot
be taken at a placement the resource comes back nil (before, the heap did). Off (every other device): as before.
Rollback: `phone conf set boot-args-add=oneios-heap-lazy=0`.

**Textures over host imports in place (rt patch 0057).** Every texture over an IOSurface's plane or a no-copy buffer
was an image of its own plus a copy in (and back) at the submissions that use it (`OverCause::HostMemory`): the
runtime found no Vulkan rule that keeps the bytes of an image made for imported host memory. zm113's census:
cameracaptured made such textures over each '420f' 2304x1650 camera surface's planes (format 10 R8, 30 RG8, 13/23
their Uint forms, 53 R32Uint) and over its 'BGRA' surfaces (format 80), 72 MiB of `GH tex` beside its converted
images; backboardd's `GH tex` was 408-475 MiB with 190 MiB converted, the rest plain textures, those over the apps'
and the camera's surfaces among them. With `DeviceOptions::host_imports_in_place`
(`METAL2VULKAN_HOST_IN_PLACE=1`, boot word `oneios-surface-in-place=1`, the `galaxy-s25-ultra` host row; Turnip
only) such a texture is a linear image made for `HOST_ALLOCATION_EXT` and bound in the import at its place, as the
old runtime (624bab3) had it: no image memory, no copy. Turnip's linear images are their memory's bytes in every
layout and its layout moves write nothing, which is what the option states. A texture lies in place where:

- its first texel is at a multiple of 64 bytes in the import (Turnip's linear `base_align`);
- its rows are Turnip's own linear pitch (the width rounded up to 64 texels), or, through an image of an explicit
  layout in the linear DRM format modifier (`VkImageDrmFormatModifierExplicitCreateInfoEXT`), any pitch of whole
  64 bytes, which is IOSurface's row alignment (a 1180-texel BGRA row is 4736 bytes, not Turnip's 4864);
- its image ends in the import, or passes it by the padding of its last rows alone (Turnip rounds a linear image's
  rows up to 4 for its attachment blits; an 825-row chroma plane is 828 rows to it, past the surface's end);
- it is no render target (and has a stated usage): a pass in place would draw into the surface's bytes while it
  runs, where the copy back wrote them once it ended, and another process reading the surface before the pass's
  command buffer completed would see it half drawn. `oneios-surface-in-place=2` lays render targets in place too
  (those whose rows are whole blocks of 4, `OverCause::RenderReach` otherwise), an A/B, on no host row.

Any other is the counted copy as before, under its cause (`GT` row). A write through a texture in place counts as a
write of the surface's bytes (`in_place_span`), so a converted image over the same surface is decoded again after
it, as after a copy back. Two-plane (YCbCr) textures stay converted images (`GM cv`): the code formats' planes
(540, `RGB8_420_2P`) could be sampled as one `G8_B8R8_2PLANE_420_UNORM` image over the import, but that needs every
other use of such a texture (blits, views, `getBytes`, shader writes) refused or routed around, and the converted
formats (500, `YCBCR8_420_2P`) need the sampler conversion that set 1's bindless arrays cannot hold; not done.
Rollback: `phone conf set boot-args-add=oneios-surface-in-place=0`.

Both words are in the `galaxy-s25-ultra` host row from this commit's xnuhost on; with an older runtime staged,
`oneios-tool phone conf set boot-args-add="oneios-heap-lazy=1 oneios-surface-in-place=1"` turns them on for the
session (a session's `boot-args-add` comes before the row's).

Tested (this PC): rt's unit tests (`cargo test -p metal2vulkan-runtime --lib`, 246 pass); on lavapipe
(`--cfg m2v_cpu_icd`, without the validation layer) `every_device_holds_a_texture_over_a_host_import_in_place_where_
the_consumer_says_so`: a texture over a host import at the device's pitch is in place, a read shows the bytes the
host wrote after its making with no copy counted, a blit into it lands in the host's bytes with no copy back, one
past the pitch and a render target are the counted copy; the same on Intel ANV (`--cfg m2v_gpu`, Iris Xe), where
the texture past the device's pitch is in place too through the explicit layout and reads the host's rows;
`a_linear_image_ends_with_its_rows_up_to_its_last_rows_padding`; the bridge's unit tests
(`a_lazy_heap_without_a_block_holds_no_memory`, `an_empty_lazy_heap_gives_its_block_back_after_the_idle_time`,
`heaps_are_lazy_only_where_switched_on`, `host_in_place_is_a_level_or_off`) and `abi_smoke` on lavapipe and Intel ANV
with and without `METAL2VULKAN_LAZY_HEAPS=1`, whose new check reads the heap bytes of the `GH` row
(`m2v_memory_kinds`): lazy, an 8 MiB heap holds 0 at its making, 8 MiB with a buffer, 0 after the buffer went and a
trim, 8 MiB again with a texture; not lazy, 8 MiB throughout. The other lavapipe device tests of textures over
buffers and imports (`tests::over`, `over_causes`, `import`, `import_overs`, `imported_aliases`, `copy_over`,
`swizzle_usage`, `texture`, each in a process of its own): 27 pass; 9 more need shader fixtures this PC's `llvm-as`
(18.1) cannot assemble and did not run. Turnip itself was read, not run: the host-import image's bind
(`tu_image_bind`, no size check), the explicit layout (`fdl6_layout`, 64-byte pitch) and the external query
(`tu_get_external_image_format_properties`, host allocations importable, not dedicated).

Built on the Mac 2026-12-11 as `out/metal-mem2/NativeAdrenoMetal.gpuaddon` (`oneios-tool build guest metal --build
24B156 --out out/metal-mem2`, the rt tree `out/m2v-rt-photo` at the pin and the forty-nine patches): NativeAdrenoMetal
CDHash `5c7a29d0b6c77b289c06eb3c2a377633878b373f`, `libvulkan_freedreno.dylib` CDHash
`2447ebd7143d845564e60896cc40f8b014a74dcb` (as `out/metal-mem1`: Turnip is unchanged, so the shader caches stay
valid), gpuaddon sha256 `cd345f671b0bea5319f7cd89303defcd5476bfdcf45061143b356b282416f356`. Otherwise as
`out/metal-mem1` (5.4's held imports included). Not booted.

What proves it on the phone: every process's `OneiOS rt switches: ... lazy_heaps=1 host_in_place=1`; in the Camera,
cameracaptured's `GH heap N/xM used yM top 288/0 ...` with `x` far under the top heap's 288 (the heap's bytes count
only heaps that hold memory; before, `44/305M`), `GM p` and `oneios-gpu-clients` own 288 MiB lower at the first
lens switch than zm115's `20/775M`; `GH tex` close to `GM cv`'s MiB in cameracaptured (zm115: 442 against 370) and
lower by the surface copies in backboardd (zm115: 408-540 with cv 158-324); the `GT` row's over copies (`cp`) near
the converted images' decodes alone; `oneios-mem` free above 100 MiB through the first tele switch and
`oneios-wired` IOKIT under zm115's 2057 MiB there.

**zm118 (2026-12-11, `out/metal-mem2` booted on the S25 Ultra; `out/session-logs/zm118/`).** Both words were on
(`OneiOS rt switches: ... lazy_heaps=1 host_in_place=1` in cameracaptured and backboardd). The first ultra-wide and
telephoto switches dropped 124 and 122 frames (zm115-zm117: 276-301), the four later ones 0. Against zm115's rows:

- Lazy heaps do what they were made for: cameracaptured's first Camera sample is `GH heap 22/5M used 0M top 260/0`
  (zm115: `44/305M used 4M top 288/0`), the 260 MiB heap holding nothing through both first lens switches. A minute
  later it is `26/270M used 3M top 260/0 2/2 2/0`: the heap held its block with nothing placed in it at that
  instant (the 3 MiB are the small heaps'). Photographs were being taken then (the first asked 20:46:41, 39 s after
  the camera's start), and this is the heap CMImaging places a photograph's pyramids in (zm51), so it takes its
  block for a photograph and gives it back 2 s after the last resource went; the later samples have it gone
  (`0/0M`, `4/2M`). How much of the 260 MiB a photograph places is not in any row (the row has no peak).
- `GM p` at the samples: 402, 1142, 141, 359, 68 MiB (zm115: 343, 775, 872, 338, 492, 813). The 1142 sample is
  `GH tex 773M` with `GM cv 27/413M` (360 MiB of other textures, with the heap's 270): not lower at its highest,
  lower after.
- (Corrected 2026-12-11, 5.10: the textures in place were not on in this boot or any before metal-mem6. The
  bridge's Turnip test read the device's name, and the Adreno 830's has no "Turnip" in it. What follows is that
  boot's reading with every texture over a surface still a copy.)
  Textures in place gave less than hoped. cameracaptured's `GH tex` over its `GM cv`: 50 MiB at the first sample
  (zm115: 72). backboardd's: 217-272 MiB (385-540 with cv 168-324; zm115: 216-250), unchanged: backboardd holds
  `GH tex 194-196M` with no camera at all (`GM cv 0/0M`), so those textures are not copies of camera planes. What
  they are is not read yet (no row says a process's textures by kind).
- The converted images were as before (cameracaptured `GM cv 22/323M`, `27/413M`; backboardd `8/168M` to `15/324M`):
  5.6's subject.

### 5.6 Converted images: half the bytes for the preview's, and only for the surfaces in use (2026-12-11; built as out/metal-mem3, booted zm120)

What is left after 5.5 is the converted RGBA images of two-plane surfaces (`GM cv`): zm115's cameracaptured 18 -> 23-24
images, 265 -> 385 MiB (14.5 MiB each: '420f' 2304x1650 as `RGB8_420_2P`, 540, held in `RGBA8Unorm` since rt 0049),
105 MiB more at each new lens; backboardd 8 -> 15 images, 169 -> 324 MiB (21 MiB each: 1920x1440 in `RGBA16Float`, the
camera's preview surfaces as the render server's layer contents). An iPhone samples the two planes in place and has
none of them. The processes hold a texture a surface of their pools (CoreVideo's texture cache, CoreAnimation's
image cache: `GY cv 24 s 24 t 47 h 47`), each surface is in a frame once a pool's cycle, and its image holds nothing
between two of its frames that the next decode does not write again.

**8-bit converted formats in `RGB10A2Unorm` (rt patch 0058).** With `DeviceOptions::ycbcr_narrow_converted`
(`METAL2VULKAN_YCBCR_NARROW_CONVERTED=1`, boot word `oneios-ycbcr-narrow-converted=1`, the `galaxy-s25-ultra` host
row) a texture of `YCBCR8_420_2P`, `YCBCR8_422_2P` or `YCBCR8_444_2P` is held in `RGB10A2Unorm` (`ycbcr::
held_format_with`), 4 bytes a texel, not 8. Its texels are steps of 1/2048 in [0, 1] (Metal's fixed-point
conversion, `bind::ycbcr_convert`), which the image holds rounded to the nearest of 1023 steps: at most 1/2046 off,
a quarter of the step of the 8-bit codes they come of; alpha is 1. The 10-bit formats, the packed ones and the `_sRGB`
twins (a grid of 1/8192, which 10 bits do not hold in the dark tones) stay `RGBA16Float`; the code formats keep rt
0049's rule. A pipeline's colour attachment of such a format is the same format (the bridge's `attachment_format`),
so a pass that renders into one renders into the narrower image, clamped to [0, 1] as the encode into the planes
clamps. One loss is known: an `_sRGB` view of such a texture (`YCBCR8_420_2P` viewed as `YCBCR8_420_2P_sRGB`) decodes
linear values into the 10-bit image, coarse in the shadows; if the preview's dark tones band, that is it, and the
rollback is `phone conf set boot-args-add=oneios-ycbcr-narrow-converted=0`. A device that does not store
`A2B10G10R10_UNORM_PACK32` keeps `RGBA16Float` (and a draw into such a texture is then refused with both formats
named, as for the code formats).

**The ring (the rt bridge, `userland/metal/rt/bridge/src/abi/texture.rs`).** With `METAL2VULKAN_YCBCR_RING=N` (boot
word `oneios-ycbcr-ring=N`; the `galaxy-s25-ultra` host row's `=8`, of which the render server takes 3, or
`oneios-ycbcr-ring-server=M`) a two-plane texture over a surface is a ring texture (`Ringed`): the frontend's handle
lives as long as the process holds its MTLTexture, but rt's texture, and with it the surface's image, only while the
surface is among the N used last in the process (a use: a bind, `useResource`, an attachment, a blit, `getBytes`,
`replaceRegion`, an argument encoder's `setTexture`; the textures over one surface share an image, rt 0049, and
count once). The surface used longest
ago is let go: its rt textures move to a limbo until every command buffer made so far has retired (the retire gate),
where a use takes them back (a command buffer made earlier may still bind one, and one in flight reads its index);
then they are dropped and rt frees the image. A later use makes rt's texture again at the same index
(`Buffer::new_ycbcr_texture`), so the `gpuResourceID` in argument buffers stays true, and its first use decodes
the planes, as a new texture's does. In a camera pool's cycle each surface has a new picture at each use, so that
decode is the one the frame needed anyway; the ring's cost is one image made and freed a frame a process (an image
from rt's pooled blocks, whose empty blocks are kept for the idle reserve's time, so the same blocks go round). A
render target may be let go too: by the gate its pass's copy back has encoded the image into the planes, which the
next decode reads. A texture a view was made of keeps its image (the view holds it). Off (no word, or 0): every
texture keeps its image while the process holds it, as before. Rollback: `phone conf set
boot-args-add=oneios-ycbcr-ring=0`.

What it should take off, from zm115's rows: cameracaptured's 23-24 images of 14.5 MiB become 8 and those in limbo
(about 116-145 MiB, not 265-385); backboardd's 8-15 of 21 MiB become 3 of 10.5 MiB (about 32-45 MiB, not 169-324).

Both words are in the `galaxy-s25-ultra` host row from this commit's xnuhost on; with an older runtime staged,
`oneios-tool phone conf set boot-args-add="oneios-heap-lazy=1 oneios-surface-in-place=1
oneios-ycbcr-narrow-converted=1 oneios-ycbcr-ring=8"`.

Tested on this PC (2026-12-11): rt's unit tests (`cargo test -p metal2vulkan-runtime --lib`, 246 pass, with
`holds_code_formats_in_half_the_bytes`'s new rule); rt 0058's device test
`every_device_holds_an_8_bit_converted_texture_narrow_within_its_rounding` on lavapipe and on Intel ANV (a
`YCBCR8_420_2P` texture over '420f' and '420v' planes of every luma code and varied chroma, read with and without the
option: 512 texels, 859-893 distinct values, the worst channel 0.000489 off, which is 1/2046); the two-plane and
surface device tests on lavapipe one in a process (22 pass; 2 need shader fixtures this PC's `llvm-as` 18.1 cannot
assemble); the bridge's unit tests (25 pass, with `the_ring_lets_the_least_recently_used_surfaces_go` and
`the_ring_has_a_capacity_only_where_one_is_given`); `abi_smoke` on lavapipe and Intel ANV in 7 settings each
(narrow 0/1, ring 0/1/2/3/8, with and without the S25 Ultra row's `METAL2VULKAN_YCBCR_SHARE`, `_YCBCR_NARROW`,
`_SURFACE_COPIES_KEPT` and `_LAZY_HEAPS`), 0 failed in each. Its new ring check makes six `RGB8_420_2P` textures over
six surfaces and reads each twice: `the two-plane ring of 2: 6 surfaces read twice each, 17 let go, 12 made again, 0
taken back` (ring 1: 18/12; ring 3: 16/12; ring 8 and no ring: 0/0), every read its own surface's texels both times
and every resource id unchanged; its narrow check reads `YCBCR8_420_2P`'s video white as `0xffffffff` and the
`_sRGB` view's grey as 219 of 1023. `cargo test -p onebridges --lib hw::` (27 pass) and `cargo test -p oneios-phone
host` (5 pass) hold the row's words; `cargo fmt --all --check` in `runtime` and `tools/oneios-tool`, rustfmt on the
bridge's files. Not run: Turnip (the ring's cost a frame, the image's making and the decode at 2304x1650, is not
measured anywhere); no test takes a texture back from the limbo (`tb` was 0 in every run: the smoke test waits for
each command buffer), and none binds a ring texture through an argument buffer alone (a `gpuResourceID` a client
writes into a buffer itself, with no `useResource`, is a use the ring does not see).

Built on the Mac 2026-12-11 as `out/metal-mem3/NativeAdrenoMetal.gpuaddon` (`oneios-tool build guest metal --build
24B156 --out out/metal-mem3`, the rt tree `out/m2v-rt-photo` at the pin and the fifty patches): NativeAdrenoMetal
CDHash `67b23dcc012fef450a9fe0bb6fa6b4b276e3df1f`, `libvulkan_freedreno.dylib` CDHash
`2447ebd7143d845564e60896cc40f8b014a74dcb` (as `out/metal-mem1` and `out/metal-mem2`: Turnip is unchanged, so the
shader caches stay valid), gpuaddon sha256 `9f93f35d6bd11052c8244a81a29dac0585f22a6ea4087c54177d67a8c32ce05e`.
Otherwise as `out/metal-mem2`.

**Booted as zm120** (with `oneios-ycbcr-narrow-converted=1 oneios-ycbcr-ring=8` added to the session by hand;
`out/session-logs/zm120/`). Both processes' lines say `ycbcr_narrow_converted=1`, `ycbcr_ring=8` (cameracaptured)
and `ycbcr_ring=3` (backboardd). In the preview: cameracaptured `GM cv 8/77M`, `10/134M`, `9/117M` (zm118 `22/323M`,
`27/413M`), backboardd `3/25M`, `4/37M`, `3/37M` (zm118 `8/168M` to `15/324M`: 12 MiB an image now, not 21). The ring
in backboardd lets one image go and makes one again about every frame (`GY ring pk 391 rm 385 tb 0`, then 2077/2058,
3824/3789, 4886/4839 a minute apart: its 3 are fewer than the preview's surfaces in rotation), in cameracaptured
almost never (`pk 16 rm 9 tb 5`). The re-made images cost no host allocation: backboardd's GPU blobs made are
`made +10` to `+48` a 10 s for about 280 re-makes, as zm118's without the ring (`+2` to `+63`), since an 11 MiB
image is placed in a texture block the pool holds; its CPU (113-163 %) and trap mix are zm118's. Two samples are
above the ring: cameracaptured `cv 27/271M t 51` with `pk 471 rm 28 tb 400` in that minute (27 surfaces in use
inside one retirement window, each let go and taken back: photographs), and backboardd `cv 7/155M` to `9/168M`
(22 MiB an image: `RGBA16Float`, so not the 8-bit converted format, or textures a view pins; the `GK` and `GO` rows
of 5.7 will name them). Not looked at here: colours (an `_sRGB` view over the 10-bit image).



What proves it on the phone: every process's `OneiOS rt switches: ... ycbcr_narrow_converted=1 ycbcr_ring=8` (3 in
backboardd); in the Camera, cameracaptured's `GM cv` at about 8-10 images and under 150 MiB (zm115: `23/370M`,
`24/385M`), backboardd's at about 3-5 and under 60 MiB (`15/324M`), with `GM p` and `oneios-gpu-clients` own lower by
the same; a `GY ring pk N rm M tb K` row in both with `rm` rising by about the frames shown; the preview and the
photographs as before (a stale or black preview frame would be a use the ring does not see: `oneios-ycbcr-ring=0`);
the `lens switch to` lines with no more late frames than zm115's later switches, and `Metal allocations meanwhile`
no longer than before (the ring's makes are in it).

**Not done: sampling the two planes in place** (no RGBA image at all, and no decode pass), which is what an iPhone
does and what the owner asked for. `VkSamplerYcbcrConversion` needs an immutable sampler, which set 1's arrays do
not take; the other way is to read the two planes in the translated shader (an `R8` and an `RG8` image in place over
the import, which rt 0057 gives, a second array element for the chroma plane, the chroma filter and, for the
converted formats, the matrix), in every path of the translator that lowers a sample, a read or a gather
(`crates/metal2vulkan/src/lower/texture`, `lower/sampler`: about 11 thousand lines that model such a texture as one
RGBA element on Metal's measured grid), with the variant chosen at the draw, and routes for blits, `getBytes`, views
and render targets. It is several sessions' work and cannot be tried on Turnip here; `docs/gpu-direct-ycbcr.md` is
its design (a slot variant like the extended-range textures', the chroma plane in a second image array, the
converted image kept only for render targets, blits and argument-buffer binds) and its test plan.

### 5.7 Lasting rows: a process's textures by kind, and the render server's commit times (2026-12-11; built as out/metal-mem4, booted zm122: 5.10)

Two things zm118 could not say. backboardd held `GH tex 194-196M` with no camera running (and 217-272 MiB beside the
converted images with one), and no row said whether those were render targets, layer contents or copies of
surfaces. And under the Camera's preview backboardd ran at 130-175 % of a CPU (34-42 % of it kernel time, 7500
traps a second: `psynch_cvwait` 1700, `psynch_cvsignal` 1000, `psynch_cvbroad` 500-600, `mach_msg2` 1200, `madvise`
600 a second, for 38 frames and about 100 submissions a second) with no GT/GW/GS row, as the render server printed
none.

- `GK` rows after each `GH` row (`userland/metal/CommandPoolRow.inc`; `m2v_texture_kinds` in the bridge's
  `device.rs`, the handles counted in `texture.rs`):
  `GK rt 14/120M tx 420/61M ob 30/75M hp 0/0M yc 8` and `GK vw 12 big 6/96M co 9 sh 2/34M hd 240M sp 16M`. Each
  `n/MiB` is the live texture handles of a kind and their bytes by their descriptors: `rt` textures of their own
  memory that are render targets, `tx` those that are none, `ob` textures over a buffer or one plane of a surface
  (in place they hold nothing; `co` counts those that are images of their own, copied in and back), `hp` textures
  placed in heaps, `yc` two-plane textures over surfaces, `vw` views, `big` the `rt` and `tx` ones of 8 MiB and
  more, `sh` the shadows of attachments a pass reads, `hd` the MiB of texture blocks held (`GH tex` is what is
  placed in them), `sp` of those the blocks under a quarter placed.
- The render server prints the GT, GW, GL, GS, GV and GA rows too, only in the 10 s windows in which it decoded a
  two-plane surface (`GV dy` above 0: a camera preview or a video on the screen) and at most 140 rows a boot.
- `GO` rows with each GM row (`m2v_over_kinds`, rt's `Counters::over_copy_kinds`): each kind of texture over a
  buffer or a surface's plane that rt holds as an image of its own and copies in and back, once, as it is first
  copied (at most 4 a row time and 40 a process): `GO host f10 2304x1650 u4`, the cause (`host` a host import not in
  place, a render target at `oneios-surface-in-place=1` among them; `reach` a render target whose rows Turnip
  rounds past its plane; `pitch`, `align`, `imgmem` the import's layout), the Metal pixel format, the size and the
  `MTLTextureUsage` bits (1 read, 2 write, 4 render target, 16 view); a two-plane texture's converted image lists
  as `linear` under the format it is held in (115, 90 or 70). zm118: with `oneios-surface-in-place=1`
  cameracaptured still copied 110-780 plane textures in and 650-800 back a 10 s (`GV dp`, `GT cp`), and no row said
  which textures or why; these rows say whether they are the render targets (which level 2 of the word lays in
  place, an A/B on no row) or textures the in-place rule refuses.

Tested: the bridge's unit tests (25 pass), `abi_smoke` on lavapipe and Intel ANV (its new check: `m2v_texture_kinds:
7 two-plane handles of 896 bytes, 1 after six went`, and `m2v_over_kinds`: the kinds listed once, none again to a
reader that passes its count), rustfmt. `oneios-tool log mem` reads the GK, GO, GP and GH top rows since 2026-12-11
(its kinds, copies and pool tables and their notes; `tools/oneios-tool/README.md`). Built into `out/metal-mem4`
with 5.8's fix.

### 5.8 The pool wakes its block-maker thread only where it has something to do (2026-12-11; rt patch 0059, built as out/metal-mem4, booted zm122: 5.10)

zm118 and zm120, the Camera's preview: backboardd at 130-175 % of a CPU (34-42 % of it kernel time) and 7100-7900
traps a second, of them `psynch_cvwait` 1300-1800, `psynch_cvsignal` 900-1150, `psynch_cvbroad` 450-620 and
`psynch_mutexwait` 400-570 a second (`oneios-top`: `calls 305 53400 x33 ... 304 34865 x23 303 18540 x20 ... 301 17064
x22` a 30 s), for 38 frames and about 100 submissions a second. A trap costs about 70 us here, 20-30 times an
iPhone's.

One source read in the code: rt's memory pool (`memory.rs`) called `notify_all` on its condition variable at every
take and every give-back of a block, mostly with the pool's lock held. Each was a broadcast, a wake of the
block-maker thread that met the lock held, a pass over the pool (the work lock for the staging region, the queues,
the idle rule of both classes) and a wait again, with nothing to make or free. How many of the 450-620 broadcasts a
second are the pool's is a guess (Rust's `Condvar::notify_all` is `pthread_cond_broadcast`; CoreAnimation mostly
signals); the `GP` row below says it from the next boot on.

**rt patch 0059** (`DeviceOptions::pool_wakes_where_due`, `METAL2VULKAN_POOL_WAKES_DUE=1`, boot word
`oneios-pool-wakes=1`, the `galaxy-s25-ultra` host row; off elsewhere, as before). `Pool::stir` decides at a take
and at a give-back whether the thread has something to do before its wait ends: the class holds no wholly free unit
where the pool keeps its reserve (backboardd), an idle allocation is due to be freed now (the idle age, the surplus
cap, a spilled one just emptied), or one is due before the time the thread sleeps to (`State::sleep_until`). A take
or a give-back never moves a deadline the thread sleeps to earlier than this rule sees, so no sleep is too long.
Releases held for work in flight, imported and loose memory given back, asks and the stop wake it as before. With
the option, while a release holds for work in flight the thread sleeps 50 ms at most (doubled at each such sleep up
to 3.2 s), for a wait that is over with no retirement round after it.

With and without the option (three things the wake at every take had hidden): the notifies are made after the lock
is dropped; a call that needs the thread sets `State::poke`, which the thread reads before it waits, so a change
made while it ran with the lock dropped is not slept through; and the thread stores that it awaits a retirement
round before it reads the rounds again, not after.

**The `GP` row** (lasting, with the GT rows, `m2v_work_census` words 29 and 30): `GP ev 5400 mk 310`, the pool's
takes, give-backs and held releases in the 10 s (`pool_events`: each a wake before) and the block-maker thread's
passes (`maker_passes`).

Tested (this PC): rt's unit tests (246 pass); on lavapipe the new device test
`every_device_leaves_the_block_maker_asleep_at_takes_with_nothing_for_it` (400 blocks taken from a unit and given
back with one held: `where due true: 800 pool events, 0 block-maker passes`, `where due false: 800 pool events, 355
block-maker passes`) and the pool's 60 other device tests (the idle age, the surplus cap, the reserve made once no
unit is whole, the frees under steady commits, the ring's blocks, the heaps, the places), which pass with the rule
on for every device (run so before the option existed) and with it off; one more, `pool_reach`, fails for a shader
fixture this PC's `llvm-as` 18 cannot assemble, as before. The bridge's unit tests (26, with
`pool_wakes_due_is_on_only_for_1`); `abi_smoke` on lavapipe and Intel ANV with the option off and on in four
settings each and in cameracaptured's footprint (4 MiB units, a 1 s reserve), 0 failed; `cargo test -p onebridges
--lib hw::` and `cargo test -p oneios-phone host` for the row.

Built on the Mac 2026-12-11 as `out/metal-mem4/NativeAdrenoMetal.gpuaddon` (`oneios-tool build guest metal --build
24B156 --out out/metal-mem4`, the rt tree `out/m2v-rt-photo` at the pin and the fifty-one patches; with 5.7's rows):
NativeAdrenoMetal CDHash `50672dda8bc7aacffdff6dd7cc1be5bd1c08e55f`, `libvulkan_freedreno.dylib` CDHash
`2447ebd7143d845564e60896cc40f8b014a74dcb` (unchanged: the shader caches stay valid), gpuaddon sha256
`7e02054b48bd410aa35b1a31b6e702e6b63356d5f5a0e9d17be9fa21ee3c57db`. Not booted.

Rollback: `oneios-tool phone conf set boot-args-add=oneios-pool-wakes=0`. With an older xnuhost staged (no row
word), `boot-args-add=oneios-pool-wakes=1` turns it on for the session.

One cost found after the build (zm121's profile, 5.9): `Pool::stir` reads the host clock once at each take and
give-back for the idle rule, and a read of that clock is a trap in an iOS process here. rt 0060 (metal-mem5) makes
the read free; with 0059 alone it is one trap more a pool event.

What proves it on the phone: every process's `OneiOS rt switches: ... pool_wakes=1`; in the Camera's preview
`GP ev N mk M` in cameracaptured and backboardd with `mk` far under `ev`; backboardd's `oneios-top` `303`, `305` and
`301` counts a 30 s under zm120's (16036-18540, 39778-53400, 12353-17064) and its `oneios-cpu-sys` share under
34-42 %; `GM p`, `GH`, the idle frees (`GA fr`) and the lens switch lines no worse than zm120 (an allocation freed
late would show as `GM p` e/d staying up after the Camera closes: zm120's cameracaptured went to `p 0/0M` within a
minute).

### 5.9 The runtime's clock reads: the host clock from the CPU's counter (2026-12-11; rt patch 0060, built as out/metal-mem5, booted zm123)

zm121 (metal-mem3, the Camera's preview) took two `phone profile` captures, 8 s at 2000 Hz each
(`out/session-logs/zm121/prof-busiest1-6231.raw`, `prof-busiest2-6155.raw`). Which process each is, and where the
images outside the shared cache lie, was read from the captures themselves:

- The hottest return addresses name with `oneios-tool sym` at slide `0x91b4000` (39 of 40 and 40 of 40 follow a
  call): 6231 is backboardd (`CA::WindowServer::IOMFBServer::vsync_callback`, `render_for_time`, `CA::OGL`), 6155
  cameracaptured (`BWPipelineStage`, `BWPreviewStitcherNode`, `VTMetalTransferSession`).
- An image outside the cache is placed by the base at which its sampled return addresses follow a call instruction
  in the booted file: NativeAdrenoMetal (metal-mem3) at `0x11bd70000` and Turnip at `0x117d70000` in backboardd
  (521 of 567 and 157 of 186; the next best base 63 and 8), `H9ISP.mediacapture` (camera-lens16) at `0x100705000` in
  cameracaptured (45 of 48; a base on a 4 KiB boundary, not 16). The runtime's local symbols come from the link map
  of the Mac's build (`NativeAdrenoMetal.map`), matched through the exported symbols on both sides.

A capture sees the task process only: the traps xnuhost serves (psynch, Mach messages) run in xnuhost. backboardd's
task process ran at about 46 % of a core in its 8 s (7433 samples) beside `oneios-cpu`'s 87-126 %, cameracaptured's
at about 13 % (2059 samples) beside 38-72 %.

**backboardd** (shares of its task process's samples):

| Where | Share |
|---|---|
| The host kernel (the SIGSYS stub's traps: seccomp 5.4, signal delivery 6.7, sigreturn 3.4; futex 6.2) | 28.5 % |
| NativeAdrenoMetal, self (no function above 0.7 %: `render_encoder` 2.7, the bridge's ABI 2.3, the frontend 2.1, `texture` 1.7, the lowering library 1.4, `submit` 1.2) | 17.5 % |
| QuartzCore, self | 14.8 % |
| Turnip, self | 8.1 % |
| malloc 5.9, `memmove` 3.2, libobjc 5.4, CoreFoundation 2.1, pthread 2.0 | |
| Inclusive: the frontend's encode thread | 23.1 % |
| Inclusive: Core Animation making a surface (`ImagingNode::retain_surface`, `Context::create_surface`, `MetalContext::create_surface_with_properties`): a heap texture 8.5, its memoryless textures 7.1 | 17.2 % |
| Inclusive: releasing textures | 4.9 % |
| Inclusive: rt's completion thread 8.4, its submit thread 2.9 | |
| Inclusive: `clock_gettime` called by the runtime | 11.8 % |

The last row is the finding. rt's `host_time()` is `clock_gettime(CLOCK_MONOTONIC)` on iOS, and the runtime reads
it around its Vulkan calls for its own time rows. The sampled call sites: `texture::image_view` 4.1 %,
`texture::make` 3.2 %, the shadow arrays 1.8 %, the pool's take 1.65 %, the two-plane path 0.65 %: about ten reads
at each texture made. In an iOS process here that call is not a read of a page. With the 24 MHz virtual timebase
(`droidvm-timebase-hz=24000000` on a 19.2 MHz counter, docs/booter.md) the commpage has no user timebase, every
`mach_absolute_time` is trap -3 through the SIGSYS stub (`_mach_absolute_time_kernel`: 12.8 % inclusive in this
capture, 1 % of it from callers other than the runtime), and `clock_gettime(CLOCK_MONOTONIC)` reaches it through
`_mach_boottime_usec` and `gettimeofday`. Of the 15.6 % that making Core Animation's textures costs, about 11
points are these reads. Turnip's own `clock_gettime` calls were 0.2 %.

**rt patch 0060** (`DeviceOptions::host_time_from_counter`, `METAL2VULKAN_HOST_TIME_COUNTER=1`, boot word
`oneios-clock-counter=1`, the `galaxy-s25-ultra` host row; off elsewhere, as before; AArch64 only). `host_time()`
is the CPU's virtual counter (`mrs cntvct_el0`, in nanoseconds of `cntfrq_el0`: the registers the SIGSYS stub and
the kernel read) plus an offset. `times::Anchor` takes the offset from one reading of the system's clock between
two readings of the counter, the counter placed at the middle of the span, and takes it again once a second, so the
values stay `CLOCK_MONOTONIC`'s own: the host time domain the GPU's clock is calibrated against, and every time the
runtime gives Metal, do not move. A reading that took longer than 100 us (the thread was interrupted in it) is not
placed by; the old offset serves and the next is tried 50 ms later. The first placing takes the shortest of up to
three readings. No value is below one handed out before, on any thread. Where the counter's frequency reads 0 or
the first reading of the clock fails, the call reads the clock as before. The option is the process's: the first
device made with it turns it on.

This also takes back what rt 0059 added: its `Pool::stir` reads the clock once at each take and give-back of a
block (for the idle rule), one trap more a pool event in metal-mem4.

**The `GP` row's `ck`** (lasting, `m2v_work_census` words 31 and 32, rt's `host_time_reads()`): `GP ev 5400 mk 310
ck 61200/10`, the calls of the runtime's host clock in the process in the 10 s and the readings of the system's
clock they made: each call one without the switch, about one a second with it.

What it does not change: every other `mach_absolute_time` of the process (Core Animation's, libdispatch's; 1 % of
backboardd's samples here), and the bridge's and std's own `Instant::now()` (a `clock_gettime(CLOCK_UPTIME_RAW)`,
one trap; the bridge's slab and heap ages, not seen in the capture).

**cameracaptured** (shares of its task process's samples): 43.2 % is one function of the camera plug-in,
`scale_band` (`userland/camera/oneios_camera_scale.c`), in the loops at `+0x348` and `+0x5a8`: a nearest-neighbour
copy a byte at a time through an index table, four a turn, run in bands by `dispatch_apply_f` under `give_frame`
-> `oneios_camera_scale_nv12_window` -> `scale_run`. That is the plug-in's (docs/hardware.md), not the GPU
runtime's. The rest: the host kernel 7.8 %, CMCapture 12.9 % (`PixelSumASM` 6.6 %, the scene stability monitor),
CoreFoundation 9.7 %, NativeAdrenoMetal about 3.4 %, Turnip 1.2 %, the runtime's clock reads 0.2 %. In
cameracaptured the GPU runtime is not where the CPU goes.

Tested: rt's unit tests on this PC (253 pass; `tests/host_clock.rs`: the scaling, one reading a period, the
clock's corrections followed with no value going back, an interrupted reading left out, the first placing, a
counter or a clock that cannot be read, the counts) and on the Mac's AArch64 host, where the eighth runs
(`the_cpu_s_counter_reads_the_host_clock`: 200000 values of the real counter in order, within a millisecond of
`clock_gettime`); on lavapipe the 58 device tests of the times and the pool (`stamps`, `gpu_span`, `import_time`,
`completion_orders`, `memory`, `maker_yield`, `heap`, `places`; the option off, as on this x86 PC it changes
nothing); the bridge's unit tests (27, with `host_time_counter_is_on_only_for_1`); `abi_smoke` on lavapipe and
Intel ANV with `METAL2VULKAN_HOST_TIME_COUNTER` and `METAL2VULKAN_POOL_WAKES_DUE` 0 and 1 in three settings each (12
runs, 0 failed; its new check reads `m2v_work_census`'s clock words: 1069-1234 calls a run, each a reading here);
`cargo test -p onebridges --lib hw::` (27) and `cargo test -p oneios-phone host` (5) for the row; `cargo fmt --all
--check` in `runtime` and `tools/oneios-tool`. The counter read itself (`mrs cntvct_el0` in an iOS task) ran on
macOS only: the phone is the test.

Built on the Mac 2026-12-11 as `out/metal-mem5/NativeAdrenoMetal.gpuaddon` (`oneios-tool build guest metal --build
24B156 --out out/metal-mem5`, the rt tree `out/m2v-rt-photo` at the pin and the fifty-two patches; with 5.7's rows
and 5.8's fix): NativeAdrenoMetal CDHash `34ea0566c412c744dd0d87eb7d9fe3e4f8187939`, `libvulkan_freedreno.dylib`
CDHash `2447ebd7143d845564e60896cc40f8b014a74dcb` (unchanged: the shader caches stay valid), gpuaddon sha256
`f3ea76e64957ab0e63e459f47245174e184ec077f1384ae7eabb771101d33a58`. Not booted.

Rollback: `oneios-tool phone conf set boot-args-add=oneios-clock-counter=0`. With an older xnuhost staged (no row
word), `boot-args-add=oneios-clock-counter=1` turns it on for the session.

What proves it on the phone: every process's `OneiOS rt switches: ... clock_counter=1`; in the Camera's preview
`GP ev N mk M ck C/R` in backboardd and cameracaptured with `R` about 10 a row beside a `C` in the thousands
(without the switch `R` equals `C`); a `phone profile` of backboardd's task process like zm121's with no
`clock_gettime` under NativeAdrenoMetal, `_mach_absolute_time_kernel` near 1 % inclusive (12.8 % in zm121), the
host kernel's share under 28.5 % and `create_surface_with_properties` near 6 % (17.2 %); the camera's GPU times
(`GT gpu`, `GA rt`) and xnuhost's `frame:` and `gpu:` lines no different in kind from zm120's (a clock that
disagreed with Turnip's would show as GPU times of 0 or of seconds). If a process of the session dies with an
illegal instruction at its first Metal device (the counter not readable in a task: not expected, the SIGSYS stub
reads it there), the rollback word is the fix.

**zm123 (2026-12-11, `out/metal-mem5` booted on the S25 Ultra; `out/session-logs/zm123/`).** The counter reads in an
iOS task: `clock_counter=1` in the 12 processes that opened a device, none died. backboardd under the Camera's
preview: `GP ev 61182 mk 68538 ck 440187/10` and `ev 62243 mk 70940 ck 490012/10` (a 10 s): 44000-49000 clock calls
a second answered by one reading a second. Against zm122 (metal-mem4, the same preview): `oneios-cpu` 55-61 % of a
CPU (87-88 %); the profile of its task process 3972 samples in 8 s at 2000 Hz (7474), 16.9 % of them in the host
kernel (30.0 %); `GT enc` 1362-1434 ms a 10 s (2619-2881). The GPU times are of zm122's kind (`GT gpu 760/4ms`,
`GA rt 702ms`; zm122 `811/3ms`, `738ms`). Its `psynch` traps did not move (`cvwait` 49175-64691, `cvsignal`
28186-40019, `cvbroad` 19843-24676 a 30 s): 5.11's held releases.

### 5.10 zm122's rows, and the Turnip test that kept the textures in place off (2026-12-11; built as out/metal-mem6, booted zm124)

**zm122 (2026-12-11, `out/metal-mem4` booted on the S25 Ultra; `out/session-logs/zm122/`).** 5.7's rows and 5.8's
fix ran (`OneiOS rt switches: ... pool_wakes=1` in every process). What they read:

- **The textures in place (5.5) were never on.** backboardd with no camera: `GH tex 170M`, `GK rt 11/104M tx 3/0M ob
  27/59M hp 5/0M yc 0` and `GK vw 0 big 6/103M co 27 sh 0/0M hd 216M sp 0M`: every one of its 27 textures over a
  surface is an image of its own (`co 27`), 59 MiB. In the Camera `ob 114/100M co 117` rising to `ob 160/257M co
  162` (`hd` 296-541 MiB), and `GT cp 9834` copies in a 10 s. The `GO` rows name them: `GO host f80 1179x2556 u1`,
  `host f115 669x267 u1`, `host f1 84x39 u1`, `host f70 46x46 u1`: read-only layer contents, which 5.5's rule lays in
  place. cameracaptured's the same (`GO host f10 2556x1180 u1`, `u2`, `host f30 1278x590 u1`: the preview's planes;
  `ob 16/35M co 24`, `GT cp 1357-1563` a 10 s).
- **Why.** The bridge turned `DeviceOptions::host_imports_in_place` on only where the Vulkan device's name begins
  with "Turnip" (`userland/metal/rt/bridge/src/abi/device.rs`). Turnip names a device "Turnip Adreno (TM) 750" only
  where freedreno's own name of the GPU begins with "FD" (`tu_device.cc`; `freedreno_devices.py` has "FD750" and
  "Adreno (TM) 830"), so the S25 Ultra's device is "Adreno (TM) 830 (raytracing disabled)" (zm122's iOS log, Vision's
  `MLGPUComputeDevice` line) and the option was off in every process, zm118 to zm122, while the switches line printed
  `host_in_place=1` (it prints the environment). 5.5's "gave less than hoped" was this: nothing lay in place.
  rt 0005's `oneios-dont-care=1` had the same test (not in the row).
- **backboardd's textures with no camera** (the 194-196 MiB of zm118, `GH tex 170-172M` here): six render targets
  of 8 MiB and more, 103 MiB (`big 6/103M`: Core Animation's own surfaces at the screen's size, which the Metal
  layer does not choose), the 59 MiB of copies above, and under 10 MiB of the rest.
- **5.8's fix did not lower backboardd's traps.** `oneios-top` a 30 s of the Camera's preview: `psynch_cvwait`
  54806-69702, `psynch_cvsignal` 33725-45122, `psynch_cvbroad` 19511-24583, `psynch_mutexwait` 13372-18079 (zm120:
  39778-53953, 26322-34865, 13458-19417, 12353-17064); the profile of its task process 30.0 % host kernel of 7474
  samples (zm121: 28.5 % of 7433). Its `GP ev 74749 mk 80475` (a 10 s; 63524-80043 with 71629-91749 in the other
  windows) has more passes than events: the block-maker thread is woken by the releases held for work in flight
  (`Pool::release`: each queues, sets the thread's flag and broadcasts; the thread hands each on in a pass of its
  own), which 0059 left as they were, and backboardd releases several thousand objects a second under work in flight
  (the textures Core Animation makes and drops each frame, an index, the views and an image each). cameracaptured's
  rows are small (`GP ev 37-373 mk 28-445`). Not fixed yet: the next rt patch.
- **cameracaptured's 260 MiB heap** held its block from the photographs at 18684 s to the sample at 18760 s with
  under 1 MiB placed (`GH heap 24/266M used 1M top 260/0 1/0 1/0` at 18700 and `25/267M` at 18760; `22/5M` before
  and at 18820): something small of a photograph stays in it, and a lazy heap (5.5) keeps its whole block while
  anything is placed. Not fixed yet (a heap's block in pieces).
- The guest at the Camera: 4-242 MiB free of 5886, 2624-2820 MiB wired (GPU memory of the processes' own 883-1426,
  imported 500-731), the compressor 124-355 MiB; backboardd 87-134 % and cameracaptured 36-78 % of a CPU.

**The fix (the bridge, `driver::is_turnip`).** Turnip is known by its driver's ID
(`VkPhysicalDeviceDriverProperties::driverID == VK_DRIVER_ID_MESA_TURNIP`), or by such a name where a driver answers
no ID. The S24 Ultra's device is Turnip by both, so nothing changes there (and its row has neither word). On the S25
Ultra `oneios-surface-in-place=1`, in the row since 5.5, now does what 5.5 describes, for the first time: rt 0057's
path has run on lavapipe and Intel ANV only (5.5's tests), Turnip's side (a linear image of an explicit layout bound
in a host import, `fd6_layout.c`'s 64-byte rows for it) is what the old runtime (624bab3) used. Expected: the
copies' images go (59 MiB in backboardd idle, 100-257 MiB in the Camera, about 35 MiB in cameracaptured), `GT cp`
falls to the render targets' and the converted images' copies, and with them their part of backboardd's encode and
GPU time. A texture the rule does not take is the counted copy as before, under its cause (`GO pitch`, `align`,
`imgmem`, `reach`; `host` now only a render target or a texture of no stated usage).

Tested: the bridge's unit tests (28 pass; the new `turnip_is_known_by_its_driver_id_whatever_the_device_is_named`),
`abi_smoke` on lavapipe and Intel ANV, 12 runs with `METAL2VULKAN_HOST_IN_PLACE` 0 and 1 (0 failed; neither is
Turnip, so both are as before), rustfmt. No test here runs Turnip. Built on the Mac 2026-12-11 as
`out/metal-mem6/NativeAdrenoMetal.gpuaddon` (metal-mem5 plus this; the rt tree at the pin and the fifty-two
patches): sha256 `cc6393712c7fa5effa04cc02c5c21a8aac17e3f74064afa003b32519ffd29d92`, NativeAdrenoMetal CDHash
`e15d83beaf2fd6c1accfe72e3f2c19dcd1a8f671`, `libvulkan_freedreno.dylib` CDHash
`2447ebd7143d845564e60896cc40f8b014a74dcb` (unchanged). Not booted.

Rollback: `oneios-tool phone conf set boot-args-add=oneios-surface-in-place=0` (the textures over surfaces are
copies again, as in every boot so far; nothing else changes).

What proves it on the phone: backboardd's `GK ... ob N/xM ... co M` with `co` far under `ob` (zm122: equal) and
`GH tex` lower by about `ob`'s MiB (zm122: 170-172 MiB with no camera, 239-258 in the Camera); its `GT cp` far
under zm122's 9834 a 10 s; no `GO host ... u1` or `u2` row in any process (only `u4`, `u5`, `u7`, `u23` ones, and
`pitch`, `align` or `imgmem` rows for what Turnip's layout does not take); `oneios-wired` `gpu_own` under zm122's
883-1426 MiB at the Camera; the screen, the wallpaper, the app switcher and the Camera's preview drawn as before
(a wrong pitch would show as sheared layer contents: then the rollback word, and the `GO` rows of that boot).

**zm124 (2026-12-11, metal-mem6; phone-booted, `out/session-logs/zm124/`).** The textures over surfaces lie in
place for the first time on this phone: no `GO host ... u1` or `u2` row in any process (the `host` rows left are
`u4`, `u5`, `u7` and `u23`: render targets), and the screens are drawn as in zm123 (the Camera, its controls,
Photos; no sheared layer). Against zm122, the same moments:

| | zm122 (copies) | zm124 (in place) |
|---|---|---|
| backboardd, no camera | `GH tex 170M`, `GK ob 27/59M ... co 27` | `GH tex 146M`, `ob 27/71M ... co 16` |
| backboardd, the Camera's preview | `GH tex 248M`, `ob 116/100M ... co 119` | `GH tex 195M`, `ob 117/101M ... co 69` |
| backboardd, later (Photos) | `GH tex 383M`, `ob 132/238M ... co 133` | `GH tex 286M`, `ob 173/212M ... co 109` |
| cameracaptured, the preview | `GH tex 183M`, `GK ... co 29 ... hd 194M` | `GH tex 142M`, `co 11 ... hd 150M` |
| backboardd's copies a 10 s (680-810 command buffers) | `GT cp` 6961-9834, `GV dp` 5049-8281 | `cp` 4293-4703, `dp` 3073-3325 |

So 24-97 MiB less in backboardd and 41 MiB less in cameracaptured, and the copies into textures over surfaces
(`dp`) about halved. The guest's wired memory was 2639 MiB (zm123: 2832) and its compressor 160 MiB (299), the
least available 1735 MiB (the boot's summary; zm124 ran zm123's settings, `camera-inflight=3` among them). The
psynch traps are as in zm123 (`305` 59240-67536, `304` 34579-37693, `303` 23432-29839 a 30 s; `GP ev 68660 mk
77009`): 5.11's fix is not in this boot.

What still copies, 40-60 % of the textures over surfaces (`co 69` of 117), is under `GO pitch` (backboardd: 27
kinds, A8 `f1` masks of 143x59 to 419x263, RGBA8 and BGRA8 ones, the 1179x2556 wallpaper), `align` (3) and
`imgmem` (1). Turnip lays an explicit layout only with rows of whole 64 bytes (`fdl6_layout_image`:
`align(pitch0, 64) != pitch0` fails), which a surface made with IOSurface's own row alignment has (5.5) and these
do not: their makers give the row length themselves (a guess from the sizes: Core Animation's 16-byte rows; the
`GO` row does not print the row length yet). Each is copied in again at every submission that reads it (`dp`
3073-3325 a 10 s, about 8 a frame; `GA rt` 239-774 ms of GPU time a 10 s for the runtime's own command buffers
against `GT gpu` 759-1005 ms for Core Animation's). Left: the keep rule of rt 0053 (a copy is made again only
once the surface's seed moved) runs in cameracaptured alone (`GL an 0/0` in backboardd); in backboardd it would
drop the copies of surfaces drawn under a lock that do not change, an A/B for a boot, not a default.

### 5.11 The releases held for work in flight: no wake for each, handed on in one pass (2026-12-11; rt patch 0061, built as out/metal-mem7, booted in out/metal-mem8 as zm127: 5.13)

zm122 and zm123 (5.9, 5.10): with rt 0059 on, backboardd under the Camera's preview still made 8000-9500 traps a
second, of them `psynch_cvwait` 1600-2300, `psynch_cvsignal` 950-1500, `psynch_cvbroad` 650-820 and
`psynch_mutexwait` 350-600, and its block-maker thread made more passes than the pool had events (`GP ev 61182 mk
68538`, `ev 74749 mk 80475` a 10 s).

**What it was.** An index, a view, an image or a sampler released while work is in flight waits in the pool's queue
until the command buffers committed before it retired (`Pool::release`, `Wait`). Each such release counted as a pool
event, set the block-maker thread's flag and broadcast on the pool's condition variable: 0059's rule covers takes
and give-backs, not these. The thread woke, found the wait not over and slept again. Once the work retired it took
one entry a pass (the pool's lock twice and the work's lock once for each) and woke the reaper thread for each
object. Core Animation makes and drops textures each frame (5.9's profile: `create_surface_with_properties`), each
an index, its views and an image: several thousand such releases a second.

**The fix (rt patch 0061, under 0059's option, `oneios-pool-wakes=1`).**

- A release wakes the thread only as the queue's first entry, or where it waits for nothing. Behind an entry that
  already waits, the thread knows of the queue: it sleeps with `awaiting` set, so the completion thread's next
  retirement round wakes it, and it looks again after `HELD_RECHECK` (50 ms, doubling to 3.2 s) whatever happens;
  this entry's wait is over no sooner than the ones before it.
- The thread hands on every release whose wait is over in one pass (`hand_on`): the queue is taken out and the
  pool's lock dropped once (a release made meanwhile queues behind, and none goes past to the reaper:
  `State::handing`), a commit mark is asked of the work once for the entries that share it (one frame's releases
  do), the indices are vacated on the thread in their order, then the objects go to the reaper in theirs with one
  wake (`Reaper::give_all`). What is not over goes back to the head of the queue.

Nothing is freed earlier or later than before: an entry was never due before its work retired, and the round that
retires it is the wake. Off (every other device, and `oneios-pool-wakes=0`): as before.

**A lasting row with it: `GH top`** (`userland/metal/CommandPoolRow.inc`, `m2v_memory_kinds` words 12 to 14, the
bridge's `HeapInner::reach`): after the `GH tex` row, where the process's biggest heap is 32 MiB or more,
`GH top p n 14 r 96M`: `a` an automatic heap or `p` a placement heap (the program names each resource's offset, and
`GH heap`'s `used` counts none of them), `n` the resources made in it and not yet gone, `r` the MiB up to the
furthest end of any resource ever made in it. For 5.10's 260 MiB heap: it says whether the heap's resources are at
offsets of the program's, how many hold the block, and how much of the 260 MiB a photograph ever reaches, which
decides whether the block can be taken in pieces.

Tested: rt's unit tests (253 pass); on lavapipe `every_device_hands_on_the_releases_held_for_work_in_flight_in_one_
pass` (300 textures at indices released under a command buffer that waits on an event: 600 releases held; with the
option 4 passes of the thread at the releases and 1 once the work retired, nothing left waiting and every texture
gone; without it 236 and 601), the two older tests of held releases, 0059's test (800 pool events, 0 passes), and
the device tests of `memory`, `maker_yield`, `stamps`, `completion_orders`, `heap`, `places`, `import`, `texture`,
`sampler`, `over` (89 pass; the 16 that fail need shader fixtures this PC's `llvm-as` 18.1 cannot assemble, as
before). The same modules again with the option forced on in every device the tests make (a test build only): 87
pass, and the 9 that fail are of those 16. The `command` module's tests behind busy work time out here after 60 s
with the patch and on the tree before it alike (all 20 of them), so they say nothing of it. The bridge's unit tests (29 pass, the new `a_heap_s_reach_is_the_furthest_end_placed_in_it`) and
`abi_smoke` on lavapipe and Intel ANV (its new check: a placement heap of 64 MiB with one buffer at 16 MiB reads
`placement 1, 1 live, reach 16781312`). Built on the Mac 2026-12-11 as `out/metal-mem7/NativeAdrenoMetal.gpuaddon`
(metal-mem6 plus this; the rt tree at the pin and the fifty-three patches): sha256
`cfb45b1f297585226dfa2248d44ecd8ba1d5d1b767f74a7a35b011ffa89d5646`, NativeAdrenoMetal CDHash
`37d513aace541526626817a251300491123f4d12`, `libvulkan_freedreno.dylib` CDHash
`2447ebd7143d845564e60896cc40f8b014a74dcb` (unchanged). Not booted.

Rollback: `oneios-tool phone conf set boot-args-add=oneios-pool-wakes=0` (0059 and this off together).

What proves it on the phone: in the Camera's preview backboardd's `GP ev N mk M` with `mk` far under `ev` (zm123:
`ev 61182 mk 68538`); its `oneios-top` counts a 30 s under zm123's (`305` 49175-64691, `304` 28186-40019, `303`
19843-24676, `301` 10716-15731) and its trap total under 204130-287163; `oneios-cpu` backboardd under zm123's
55-61 %; nothing left waiting: backboardd's and cameracaptured's `GM p`, `GH tex` and `GK` rows no higher than
zm124's a minute into the preview, and cameracaptured back to `GM p 0/0M` within a minute of the Camera closing;
in cameracaptured during a photograph a `GH top a|p n N r RM` row.

### 5.12 The render server's copies of surfaces only once their bytes changed, an A/B word; and what the 64-byte rows allow (2026-12-11; built as out/metal-mem8, booted with the word off as zm126 and zm127, the word itself not booted)

zm124 (5.10): what Turnip does not lay in place, backboardd copies in again at every submission that reads it:
`GV dp 3073-3325` a 10 s under the Camera's preview, about 8 a frame, and each camera picture decoded 2.5 times
(`dy 474-534` for cameracaptured's 193-210 pictures). rt 0053 and 0054 keep such a copy while the surface's bytes
stand, but only in cameracaptured (`RtSwitches.inc`), and only by the IOSurface seed: a surface is trusted once
its seed was seen to move, so one drawn before the render server first looked and never again (a label, a mask, an
icon) is announced as written at every commit, for ever (`GL an 0/0`, `GT kp 0` in backboardd).

**`boot-args-add=oneios-render-surface-copies=1`** (an A/B word, on no host row; absent: nothing changes). In
backboardd alone it sets `METAL2VULKAN_SURFACE_COPIES_KEPT=1` (rt 0053, 0054 as in cameracaptured) and
`METAL2VULKAN_SURFACE_BYTES_COMPARED=1`: the frontend, at a commit, for a surface it would announce (its seed
moved, is new, or was never seen to move), asks the bridge whether the import's bytes differ from those at its
last look (`nmb_buffer_host_bytes_moved`, a 64-bit mark of the bytes kept with the import: four lanes of a
multiply and a turn, read from the mapping with no lock) and does not announce one whose bytes are the same. Up
to 256 KiB of surface (the masks, labels and icons of 5.10's `GO pitch` rows are 8-300 KiB); a bigger one stays
with the seed rule (a camera picture is kept between the hub's writes; the wallpaper, 12 MiB, is copied as
before). The mark is exact in what matters: equal bytes give an equal mark, and a surface that changed gives
another but once in 2^64, whoever wrote it (the CPU under a lock, or another process's GPU, which moves no seed:
the frontend takes no lock for a GPU write). A write under way at the look gives a mark of its own and the next
commit's differs again, so the copy is made again, as today.

What it can gain: GPU time and the submit thread's copies, no memory (the image stays). zm124: the runtime's own
command buffers, the copies in and back, took `GA rt` 239-774 ms of GPU a 10 s against `GT gpu` 759-1005 ms for
Core Animation's. What it costs: reading the compared surfaces at each commit (their bytes, at memory speed; a
texture in place over a small surface is read too, though nothing is copied for it: left as it is for the A/B).
What it can break: a stale layer, if a surface over 256 KiB whose seed once moved is later written by a GPU
(rt 0053's rule; not seen in cameracaptured since zm62). Hence the word and a boot of its own.

Proof lines: backboardd's `OneiOS rt switches: ... surface_copies_kept=1 ... bytes_compared=1`; its `GL an A/C`
with `A` well under `C`; `GT ... kp N` above 0 and `GV dp` well under zm124's 3073-3325 a 10 s with `dy` near
the new pictures; `GA rt` under zm124's; and the screen: labels, the zoom control, the shutter, the Photos grid
and an app drawn by Metal (Maps) all current, none frozen. Rollback: take the word out.

Tested: the bridge's unit tests (30 pass; `a_mark_of_bytes_moves_with_any_byte`), `abi_smoke` on lavapipe and
Intel ANV (a no-copy import: 1 at the first look, 0 while its bytes stand, 1 after one byte moved, 1 past the
limit), `cargo test -p oneios-ios metal` (17 pass: the frontend edit compares after the seed rule and before the
announcement), rustfmt. Built on the Mac 2026-12-11 as `out/metal-mem8/NativeAdrenoMetal.gpuaddon` (metal-mem7
plus this): sha256 `2717d546ebae01341fea8698ae17cce42b100bcb979cf7e1368e5754fe7ed7ad`, NativeAdrenoMetal CDHash
`680f5dc182fc1db9a08db35724e9f2b1653f63c0`, `libvulkan_freedreno.dylib` CDHash
`2447ebd7143d845564e60896cc40f8b014a74dcb` (unchanged). Without the word it is metal-mem7 in what it does. Not
booted.

**The rows that are not whole 64 bytes: what is feasible.**

- *In place as they are: no.* The Adreno lays a linear image's rows in whole 64 bytes: Turnip's explicit layout
  refuses any other (`fdl6_layout_image`), its 2D engine's pitch registers count 64-byte units, and its own
  buffer-to-image copy goes row by row on an A6xx where the rows or the address are not whole 64 bytes
  (`tu_copy_buffer_to_image`), with a buffer source of its own on an A7xx (`r2d_src_buffer_unaligned`), not a
  texture. Nothing in the runtime can make such an image sample a 16-byte-aligned surface.
- *Rows padded to 64 at allocation: not in our layers.* The row length is stated by the surface's maker (Core
  Animation and CoreGraphics inside iOS's processes: 16-byte rows by every size in zm124's `GO pitch` rows; a
  guess from the sizes, the row prints no row length) to Apple's own IOSurface kext, which the guest runs as it
  is (`com.apple.iokit.IOSurface`); a surface made with no row length gets the kext's 64 (the camera's, 5.5).
  Rounding it in the hosted kernel would mean rewriting the properties of IOSurface's create call under Apple's
  kext and trusting every maker to read the row length back from the surface; one that draws with its own row
  length shears its layer. A kernel patch against Apple's ABI, with a boot to find each maker that does: not
  proposed.
- *A copy only on change: yes,* this section's word. It removes the repeated copies, not the image's memory.
- *The bigger part of the same memory is the render targets*, not these: backboardd's `GK big 6/103M` are six
  Core Animation targets over display-sized surfaces (`GO host f80 1179x2556 u5`), each drawn into an image of
  its own and copied back to its surface at the end of every pass. `oneios-surface-in-place=2` (5.5; in every
  build since metal-mem6, on no host row) lays those in place where their rows are whole 64 bytes and their
  height whole blocks of 4: about 100 MiB less in backboardd and no copy back. Its risk is a surface read by
  another process before the pass's command buffer completed (a half-drawn frame on the panel). Booted as zm126
  (2026-12-12): a regression, the render server's frames stopped reaching the GPU and its targets piled up to the
  task's limit (5.13). Not to be booted again until the refusal is named.

### 5.13 zm126: render targets in place stop the render server's frames; zm127: rt 0061 holds; the GF row (2026-12-12; row and notes host-tested, not built, not booted)

**zm126** (`out/metal-mem8`, its word off, with `boot-args-add=oneios-surface-in-place=2`): a regression. From
`xnuhost.log` alone (iOS's log of that boot was not pulled):

- The render server's frames did not reach the GPU. `oneios-gpu-report: 10 s: ... frames +N` is 0 in nearly every
  10 s from 22345 to 22761 s (the others +46, +2, +15, +218, +13, +28) while the display flushed 43-1195 guest
  frames a 10 s; `gpu: 10 s host: backboardd fences 0` in the same windows; `oneios-gpu-surfaces: backboardd ...
  writes +2332 done +2332` (surface tickets begun at a commit and ended with no submission: the frontend's refused
  or failed command buffer path). zm124 with `=1`: frames +335 of 322 display frames.
- Its render targets piled up to the task's limit: `GK rt` 1346 (22379 s), 2310, 3113 (22499 s), 15979/2703M
  (22563 s); `GM p 198/3372M u 3261M` against `task limit 3376 MB`; `oneios-gpu-kinds: backboardd own task 6
  (38 MiB)` to `255 (3391 MiB)`. `GK rt` counts the handles the process holds (dropped at `NBTexture dealloc`),
  not releases held in the runtime. That Core Animation keeps a frame's targets after an errored command buffer
  is a guess.
- Of the `GO` kinds backboardd has only `linear f90 1179x2556 u3`, `linear f90 1180x2556 u3` and
  `pitch f80 194x237 u1`: the framebuffer was in place and the passes that draw the UI (zm124: `host f80
  1179x2556 u5` and 30-40 `pitch` kinds) never ran. The shots: black screens with a small picture, then the
  preview with no controls. After 22761 s frames are submitted again (540-1174 a 10 s), still with no UI.
- No GPU fault or error line on the host, and backboardd kept its pid.

Which check refuses is not known: the frontend's `native-metal: command buffer refused: ...` lines are in iOS's
log only. To name it: `oneios-tool ioslog boots` on the store, `oneios-tool phone pull-log out/session-logs/zm126
--boot <UUID>`, then the `command buffer refused` and `texture .* refused` lines. A test of rt's own path does not
show it: on lavapipe a render target in place over host memory (`host_imports_in_place` with
`host_render_targets_in_place`, RGBA8 and BGRA8, a Clear pass then a Load pass) renders and reads back right with
no copy (a test in the scratch tree `out/m2v-rt-mem2`, in no patch). So the refusal is Turnip's, the pass shape's
(rt's `Gap::LinearPlanePass` notes a lost device on a linear colour attachment beside depth or stencil) or the
frontend's. **Do not boot `oneios-surface-in-place=2` again until it is named.** What it could gain is unchanged
(5.12: about 100 MiB in backboardd and every copy back).

**zm127** (the same build, the row's `=1`): rt 0061 (5.11) is not the cause, and it does what 5.11 says.
backboardd `GK rt` 11-84, `oneios-gpu-kinds own task` 188-649 MiB (zm124 188-498), `GM p 7-12/255-553M`, no
`command buffer refused` line in iOS's log. The pool: `GP ev 51293-98932 mk 1280-2891` a 10 s (zm124 `ev 68660 mk
77009`). backboardd's traps a 30 s under the preview: `303` 8271-15293 (zm124 25642-32483), `305` 41924-52013
(65011-72248), `304` 30532-35610 (36590-39724), `301` 13394-16631 (14140-15051). The least available 1725 MiB
(zm124 1735), wired 2835, the compressor 288.

**cameracaptured's 260 MiB heap** is a placement heap made anew for each capture graph: `GH top p n 191 r 158M`
(zm126), `p n 390 r 158M` (zm127), and between photographs `p n 0 r 0M` with `GH heap 22/5M` (the lazy heaps of
5.5 hold nothing then). It holds its 260 MiB only while a photograph's resources live in it, and they reached
158 MiB of it in both boots: about 100 MiB to win for those seconds, by a first block of the reach learned from
the heaps of that size before it. Not in the tree: a draft under an off-by-default word (`oneios-heap-reach=1`;
the bridge's unit tests and `abi_smoke` on lavapipe and Intel ANV pass with it, not built for the phone) is kept
in `out/worktree-archive-20261212/gpu-helper.diff`.

**The GF row** (a lasting line; `userland/metal/CommandPoolRow.inc`, the stage edit `refusal_frontend_edits` in
`tools/oneios-tool/crates/oneios-ios/src/metal.rs`): in every Metal process, every 10 s in which the count moved,
at most 40 rows a process,

```
oneios-gpu-text: backboardd[62] GF rf 293 <the first reason of the 10 s, its first 47 characters>
```

`rf` the command buffers that ended without their work done: the frontend refused them (`-refuse:`: an encoder
the runtime did not make, a commit it did not take), or the runtime completed them with an error
(`nmb_command_buffer_error`). zm126 had no line for seven minutes of it. `oneios-tool log mem` reads it and adds
two notes: `NAME: N command buffers ended without their work done (GF rf), the first row at T: REASON`, and, where
a process held 1000 render targets of its own memory or more at a `GK rt` row, `NAME held N render targets of its
own memory (M MiB) at T ...`; its biggest-heap note now takes the row where the heap reached furthest (the last
row of a boot is often an empty heap).

Tested: `cargo test -p oneios-log` (25 + 14 pass; `mem_tables` with a `GK rt 15979/2703M` row and two `GF rf`
rows), `cargo test -p oneios-ios metal` (17 pass: the three frontend edits fit the pinned frontend, the note is
called once from each of the two ends), `cargo fmt --all --check`; `oneios-tool log mem` on zm126 (`backboardd held
15983 render targets of its own memory (2704 MiB) at 22624.145`), zm124 (no such note) and zm127. The frontend
edit and the row are Objective-C++ and have not been compiled: no build has them yet (the next `oneios-tool build
guest metal` on the Mac is their first), not booted. What proves the row on the phone: no `GF` row in a boot with
the row's `=1`; under a fault like zm126's, a `GF rf N REASON` row in backboardd within 10 s of the first refused
frame.

### 5.14 The preview's long gaps outside lens switches: the video encoder's per-picture kernel maps (2026-12-12; built, not booted)

Traced in zm121, zm125 and zm127 (S25 Ultra, Camera) from cameracaptured's own `FigCaptureFrameRateMonitor ...
(Displayed Frames)` lines (every 2 s: fps, the frame period's min/max) against xnuhost's 30 s `perf:`, `thermal:` and
the guest's `oneios-cpu-sys` lines:

- Photo mode, preview held (zm127 23:09:12-23:10:52): 29.5-30.1 fps, periods at most 43-63 ms (a 30 fps picture on a
  120 Hz panel is 25-42 ms apart), `frame:` interval p50 33.6 ms; the render server's GPU work 4-6 ms a frame. Not
  the GPU, the runtime or the display helper. The two gaps there (626 and 336 ms) are the two photographs.
- Video mode and recording (zm127 23:11:30-23:13:27, zm125, zm121's recordings): 14-25 fps with periods of 160-690 ms
  every few seconds, while the HAL gave 30. In each such 30 s: xnuhost `perf: kernel maps` 1.1-2.2 GiB (4 KiB maps,
  as much unmapped; 3-200 MiB without a recording), the longest 15-84 ms under the guest's TLB lock; kernel_task
  50-130 % of a vCPU; host CPU 670-715 % of 800 and each vCPU `waited for a host CPU` 25-35 %; `perf: up (trap->vCPU)
  max` 570 ms. The windows match the encoder's 1080p sessions one for one (`encoder: session N: HEVC 1920x1080`), and
  the photographs' HEIC tile sessions (512x512) give the same in small (465 MiB in zm121's photo window).
- Cause: the codec archive's `feedFrame` (UniXNU-droidvm's `DroidVMVTHost.cpp`) wired, mapped into the kernel and
  unmapped the frame's whole surface for every picture, on a kernel thread. Fixed by edit 11 of the codec archive
  (`kernel/patches/oneios-hosted/codec/README.md` "The encoder's surface mappings kept"): one mapping per surface per
  session, as the decoder already did. A kernel change (`kernel.kc`), not the Metal runtime's.

The video mode's GPU object churn (2026-12-12, from zm121, zm125 and zm127's rows): the steady part is backboardd's
own pool, not cameracaptured. In video mode backboardd's `GA` rows read `al 38-57 fr 42-56 re 250-560`, 850-1130 MiB
made a 10 s (photo mode: `al 0-8`, `re 0`), each allocation a host blob (xnuhost `gpu: 10 s host ... blobs made
74-202, mean 0.7-1.9 ms, max 10-14 ms`), and its `GM` row's kept empty blocks stood at the 96 MiB idle cap
(`e 6/90M`, `7/106M`, `8/114M`; `2/32M` in photo mode). The cap (rt 0033, `METAL2VULKAN_IDLE_MAX_MIB=96` for
backboardd, set for the S24 Ultra's host memory) freed the oldest idle block at once, and a later pass of the frame
made it again; long takes had to match a block's exact length (`long_steps=0`). cameracaptured's video-mode
allocations grow and stay (`fr 0-16`). Fix (`userland/metal/rt/RtSwitches.inc`, S25 Ultra only): where the host row's
`oneios-camera-gpu-pool=1` is on, backboardd keeps up to 512 MiB idle a class (still 2 s at most) and rounds its long
takes up to 8 classes (rt 0052); off with `oneios-render-gpu-pool=0` (`docs/switches.md`). No new xnuhost: the word is
already on the row. Proof on the next boot: backboardd's `OneiOS rt switches: ... idle_max_mib=512 ... long_steps=8`,
its video-mode `GA al` under 10 a 10 s, `gpu: 10 s host ... blobs made` under 20, `GM e` above 96 MiB while recording
and back under it 2 s after the Camera closes. Built on the Mac 2026-12-12 as `out/metal-mem10/NativeAdrenoMetal.gpuaddon` (mem9 plus this; sha256
`954b69e34c5ada237ad3a4a727d6f4a06ae02a4ccfba8a34b81fa7f79769f481`, NativeAdrenoMetal CDHash
`f9a4c7d868b7d9ae59f83fb23742c4e4f3c2ea55`), not booted.

zm130 (2026-12-12, S25 Ultra: kernel-gpu9meta, mem10): edit 11 works (`surface maps kept 27, pictures through a kept
map 1167, mapped alone 0`); mem10 is on in backboardd (`idle_max_mib=512 ... long_steps=8`, its `GA al 0-7` a 10 s, was
38-57), and the preview held 29.6-30.4 fps with gaps of 56-87 ms in the recording's first 14 s. The 10945 and 2130 MiB
`perf: kernel maps` windows were the boot's first minute (xnuhost 2516-2576 s, before the Camera opened), not the
camera. The recording's own windows were 852 and 603 MiB: its 1080p HEVC was coded at 116 Mbit/s (`encoder: session 7:
10 s: ... 145302 KiB`, about 520 KiB a picture), and the codec archive took two buffers of a picture's size from
`IOMalloc` for each (270 kernel page maps a picture, `oneios-perf: pmap: ... kernel maps 211726` in 30 s). Fixed by edit
12 of the codec archive (`kernel/patches/oneios-hosted/codec/README.md`, "The coded picture's buffers kept"), built as
`out/kernel-gpu12-stage`, not booted. Two things left: the 116 Mbit/s itself (the encoder bridge asks MediaCodec for VBR
at about 8.3 Mbit/s for a 1080p30 recording, `runtime/bridges/encoder/backend_ndk.rs`; why it codes 14 times that is not
named by any line: the session's MediaCodec parameters are not logged) (found 2026-12-12 from zm149's 101 Mbit/s: the guest's frame
numbers were given to MediaCodec as seconds, one picture a second to its rate control; fixed in post26b,
`runtime/bridges/encoder/README.md` "The movie's bitrate"), and the phone's heat: case 41.1 C 20 s after
the boot, thermal `sleeping` (step 2, `uclamp.max 320` on every vCPU) from 2604 s, before the Camera, so the whole camera
session ran capped with each vCPU waiting for a host CPU 34-40 % of its time. The recording's two long gaps (851 ms at
00:33:08, 587 ms at 00:33:28) sit in the window with an unmap of 506 ms (`unmaps ... longest 506512.2 us`) and
`kernel: interrupt max 508378.5 us`: a vCPU that held the guest's TLB lock and was not running on the host, a guess from
those two lines.

**Where the heat and the preview's CPU go (zm127 profiles, zm130 lines; 2026-12-12, read from logs, no change booted).**
The boot's first minute (zm130, xnuhost 2516-2580 s) is iOS's own start: 673 tasks made, the guest's `oneios-perf` 889635
faults to `vm_fault` (20.2 s of vCPU time) and 988261 system calls in the first 30 s, `oneios-cpu` kernel_task 94 %,
then SpringBoard 77-83 %, iconservicesagent 72 %, chronod 46 %; its 2.8 million kernel page maps (10.9 GiB) cost the
host 2.4 s of 30 (`maps ... in 2440 ms`), not the heat. The phone started the session hot and charging (case 37.4 C,
SoC 96.5 C at the switch; `Charging` in every `thermal:` line). In the steady photo preview (2610-2670 s) the host is
at 541-547 % of 800 while the eight vCPUs' `perf: cpuN` add up to about 65 % and xnuhost's own threads 68-74 %: most
of the phone's CPU is One UI's side (the camera provider; the sensor hub ran its accelerometer and gyroscope at 1920
Hz physical for our 30 Hz request, 94614 samples a minute each, 93463 of them dropped: `sensors: 60 s` at 2639 s). In
the guest, `oneios-tool phone profile --from` (fixed for `/proc/oneios_xhmap`, tools/oneios-tool/README.md "Where a
task's host CPU goes") on zm127's two records: backboardd's 8 s are NativeAdrenoMetal 24.3 %, QuartzCore 21.4 %,
Turnip 10.7 %, the host kernel 10.2 %, malloc 9.7 %, objc 8.3 %, memmove 4.4 % (the rt part is spread over many
functions; their names need the dSYM, which the Metal build now keeps beside the bundle: `out/metal-mem10/` has
mem10's); cameracaptured's are 33.7 % in the camera plug-in's CPU scaler (`scale_band` of `oneios_camera_scale.c`, via
`give_frame` and `oneios_camera_scale_nv12_window`) and 15.9 % in CMCapture's `PixelSumASM`. backboardd's rows in the
preview (zm130): `GV dp 3588-4212` copies in a 10 s for `dy 596-697` decodes of about 295 camera pictures (2.2 a
picture), `GA rt 903-1055 ms` of the runtime's own GPU work a 10 s, and the ring letting an image go about once a
picture (`GY ring pk` +1780 a minute): 5.12's `oneios-render-surface-copies=1`, built into every metal-mem since mem8
and never booted, is the word aimed at the copies in.
zm133's record (backboardd under the Camera, metal-mem10, named with its dSYM: NativeAdrenoMetal at 0x11adf0000, the
cache slide 0x1EB28000, which is backboardd's own `OneiOS screenrec: ... slide` less 0x10000 here and in zm127):
NativeAdrenoMetal 22.6 % of the samples by self, spread over many calls, none above 1.3 % (`completed` 1.2 %, the
ABI's `catch_unwind` guards, `nmb_encoder_set_texture`, `heap_texture_size_and_align`, `texture::make`); by
thread, the frontend's encode thread (`EncodeBatch::run`) 20.7 % inclusive, rt's submit thread 7.3 %, its completion
thread 4.1 %; `drawIndexedPrimitives` 3.9 %, `newTextureWithDescriptor` 1.8 %. No one function to cut: the cost is
the number of calls a frame (Core Animation's draws and texture binds, each through a guarded ABI call).

Built for the next boot (2026-12-12, not booted): `out/kernel-gpu9-stage` (`kernel.kc` `0617fecf07d03297...`, edit 11) and
`out/metal-mem9/NativeAdrenoMetal.gpuaddon` (sha256 `a86247563c511d25d3d3a72ed0a89aa923c228f32ed30cd15c7d5a1bc4e1b2b3`,
NativeAdrenoMetal CDHash `c49fe33aa270c75108686376d2a3d8eef5f19d9a`): metal-mem8 plus the GF row of 5.13, whose
Objective-C++ compiled there for the first time (its `GF rf` text is in the binary).

### 5.15 The front video viewfinder: a texture over a packed 10-bit surface (2026-12-12; rt patch 0069, built as out/metal-hdr1; booted zm186)

**Booted zm186 (2026-12-12 18:12 and 18:22, addon out/addon-zm186 = the phone's store add-on with camera-lens63 and metal-hdr1):** the front video viewfinder shows the picture (out/shots/zm186/front_video.png); `RGB104202PPACKED` refusals 0 in both boots (zm184: 1461); backboardd `native-metal: two-plane texture: format 546 over a 'p420' surface, 1180x2556, held in RGB10A2Unorm` once a boot.

**The fault (zm184, `out/session-logs/zm184/`).** In the Camera's front video mode the viewfinder is black; the front
photo preview and the rear video preview draw, and the front movie records. Only in that mode backboardd logged, 1461
times in the session, `native-metal: texture over surface refused: ycbcr texture over a surface: no texture of
RGB104202PPACKED is made on this device for the usage`, the first one 1 ms after its HDR processor's `ContentType:
HLG`. The surfaces are not the plug-in's `x420` buffers: the front video format (the 1920x1920 HDR10 one,
camera-lens60) makes cameracaptured's preview 10-bit, `pool 'BWPreviewStitcherNode:PrimaryFormat' 1180x2556 'p420' x
9`, where every other mode's is `420f`. `p420` is the packed 10-bit layout: three codes to a little-endian 32-bit
word, at its bits 0, 10 and 20. The render server asks for `RGB10_420_2P_PACKED` (Metal 546) over each: the codes
themselves, which its HDR shader converts.

**The cause.** rt's two-plane textures (`Buffer::new_ycbcr_texture`, rt 0011) are made for the layouts
`metal2vulkan::bind::YCbCrCodes::of` answers. It answered the packed 10-bit formats read converted or through the
sRGB curve (`YCBCR10_420_2P_PACKED` 508, ...) and the unpacked formats read as codes (`RGB10_420_2P` 543, ...), not
the packed ones read as codes (546, 547, 548): upstream holds a family once Apple's reads of it are measured, and
these three were not. The decode shader (`ycbcr_spv.rs`) already has both halves, the packed read (flags bit 3) and
the code output (bits 4-5).

**The fix (rt patch 0069).** `YCbCrCodes::of` answers the three packed code formats. A texel is (`Cr`, `Y`, `Cb`) /
1023 and alpha 1, the chroma after the format's filter (4:2:0: 9/3/3/1), as `RGB10_420_2P` reads an unpacked surface
of the same codes. The image is `RGB10A2Unorm` with the narrow code images (`oneios-ycbcr-narrow=1`, the
`galaxy-s25-ultra` host row: 11.5 MiB for a 1180x2556 surface) and `RGBA16Float` without (23 MiB), shared by surface
and kept by the two-plane ring as the other two-plane textures are (5.6). A render pass into one is refused as the
other packed formats' is, and a function's writes are dropped. There is no switch: a texture that was refused is
made, on every device. **A guess, not measured:** that Apple reads these formats as the unpacked code formats read
theirs (the model measured the packed layout and the code output apart).

**Tests (host).** rt `tests::copy_over::every_device_reads_the_packed_10_bit_codes_of_a_two_plane_texture` on
lavapipe (`--cfg m2v_cpu_icd`): all 161 texels of a 23x7 texture over packed planes of varied codes equal the rule
computed on the CPU, in `RGBA16Float` and in `RGB10A2Unorm`. rt's unit tests 270 passed (2 ignored); the translator's
format tests 67 passed (`refused_formats_are_exactly_the_documented_set` now 85). `abi_smoke` (`oneios-tool build
guest metal-rt check`, lavapipe): `RGB10_420_2P_PACKED over 'p420' reads its codes`, 16 texels, with and without
`METAL2VULKAN_YCBCR_NARROW=1`. The same run rebuilt rt 0068 (the fast lane) on the merged stack: `lane::tests` and
the three `tests::fast_lane` device tests pass. Not run on this PC: `metal2vulkan --test render_constants` (no
`spirv-val` here).

**Not known.** Who writes the `p420` surfaces. cameracaptured's `memory: Metal textures over IOSurfaces` lines name no
texture over one in zm184, and the plug-in's software M2M (`oneios_camera_m2m.c`) has no `p420` layout. If the
viewfinder is still black with the refusals gone, the surfaces' bytes are the next thing to read.

**A lasting line.** The bridge says the first two-plane texture of each Metal format over each surface 4CC a process
makes (16 pairs at most a process; `stat.rs`'s `two_plane_made`, called where `nmb_texture_new_on_surface_swizzle`
made one): `native-metal: two-plane texture: format 546 over a 'p420' surface, 1180x2556, held in RGB10A2Unorm`. It
goes through the readback tool's `os_log` writer, which the plug-in now gives the bridge in every process
(`RtSwitches.inc`'s `gpuStatSwitches`; before, only with a `oneios-gpu-stat-*` word; the tool itself still says
nothing without its words). Bridge unit test `the_two_plane_line_names_the_format_the_surface_and_the_image`.

**The boot.** `out/metal-hdr1` (`NativeAdrenoMetal.gpuaddon` sha256
`ded36ecbfc80e066ffd68e7b35a608cd78a5fb8fc934a03b838a43d48fbb9e32`; CDHashes
`d54670a0caef572af60e6f2208e4a1def7a87631` NativeAdrenoMetal, `6a0a06d45ac6be22456b7de1ae5171998b533778`
libvulkan_freedreno.dylib, the same Turnip as `out/metal-q6` and `out/metal-q7`), built on the Mac with `oneios-tool
build guest metal --build 24B156 --out out/metal-hdr1`. It is the first plug-in built from the series after the merge
with `main`: beside 0069 and the line it carries the new rt pin `d8735b75`, main's 0036 to 0039 and 0043, and 0068 (the
fast lane, off without `oneios-camera-gpu-fast-lane=1`); the add-ons up to `out/addon-zm185` carry `out/metal-q6` (the old pin, 0001 to 0059 by
the old numbers), so a boot of it tests those too. Made into `out/addon-hdr1/kernel.kc.gpuaddon` (sha256
`85716b4ae6e46b55207f6439d7c04cf5deabe785de4c29210ae08de32994cf15`): `out/addon-zm185`'s files (camera-lens63, the
compatibility dylibs, the jetsam floors) with this plug-in in place of `out/metal-q6`'s; staged with `oneios-tool phone
addon out/addon-hdr1/kernel.kc.gpuaddon` (a newer camera plug-in first: `oneios-tool ios addon OUT --merge
out/addon-hdr1/kernel.kc.gpuaddon --camera out/camera-lensN --replace`). The
translator changed, so the shader cache's key changes and the first boot compiles the render server's pipelines again
(`shader cache ...: N found` low once). Proof in iOS's log, front video mode: no `no texture of RGB104202PPACKED`
line; backboardd's `native-metal: two-plane texture: format 546 over a 'p420' surface, 1180x2556, held in RGB10A2Unorm`;
the `GM` row's `cv` count one higher per preview surface in use; the viewfinder shows the picture. Rollback: stage
the add-on the phone had (`out/addon-zm185`).

### 5.16 The GPU pool under low free memory: tight from the guest's free pages, not the pressure level (2026-12-12; rt patch 0073, host-tested, built for iOS 2026-12-13, not booted)

**What the logs show (zm188/zm189, no camera running).** The camera-free hitches come at app launches and home-screen
work: zm188 71911-71953 (an Instagram launch; SpringBoard, WidgetRenderer) and zm189 73146-73192 (Spotlight, widgets,
SpringBoard), 19-41 motion intervals over 20 ms and 4-28 over 50 ms a 10 s against 0-3 in the quiet periods beside them
(zm188 71731-71801: 1 of 341). In those periods the render server's own time (flush -> its next GPU submission) was p95
84-101 ms, max 300-390 ms, while the GPU's was p95 7.3 ms; the `page_protect` flushes of hosted 0101 (pageout) were
46-48k a 30 s against 3-37 in the quiet ones, and the time from a thread made runnable to its IPI was a mean 576-674 us,
max 544-641 ms, against 3-27 us. The guest had 95-253 MiB free at the 30 s samples (`oneios-mem: free`), its compressor
growing 101 -> 333 MiB; Instagram's 20,903 faults took 892 ms (43 us each). XNU's memorystatus level stayed normal
(compressible pages count as available), so the frontend's only trim on pressure (`watchImportPressure`, WARN or
CRITICAL) never ran, while backboardd's pool keeps up to 512 MiB a class for 2 s (`oneios-camera-gpu-pool=1`'s
render pool, RtSwitches.inc, on in every session of the row; GM `p 11/496M u 370M e 4/64M`). With the Camera open
the same goes further (1-90 MiB free for minutes, the compressor 1.6 GiB).

**The change.** rt 0073 adds `Device::set_memory_tight(on)`: while on, the pool's idle rule keeps a surplus idle
allocation at most 250 ms and at most 32 MiB of them a class (`memory::idle_terms`), and the block-maker thread weighs
its idle allocations at once. The bridge's `nmb_device_set_memory_tight` sets it and, at the change to on, gives back
its empty slabs and idle heap blocks. The frontend's idle timer (2 s, every Metal process; stage edit in `oneios-ios`
`metal.rs`, `nbFreeTrimTick`) reads the guest's free pages (free less speculative, one `host_statistics64`, about one
trap a 2 s a process) and sets the word under `oneios-gpu-free-trim-mib=N` MiB, clears it at 2 N after 10 s at least,
and frees what stayed idle 250 ms each tick in between. The `galaxy-s25-ultra` row says 128 (the guest's free target is
8000 pages, 31 MiB: 128 catches the launches' dips before pageout runs, and back at 256 leaves the quiet home screen, 250-400 MiB free, untouched); every other row has no word and nothing changes. The pre-2026-12-12 keep (96 MiB, 250 ms) gave
backboardd allocation churn in the Camera's video mode (zm121), so the tight keep applies only while free memory is
that low. **Expected effect [estimate]:** 64-190 MiB back to the guest at a launch's low (backboardd's 64 MiB of
empty blocks, the other processes' surplus; the unplaced room inside used blocks stays), against the launches' swing: it
shortens the compressor's work, it does not remove it; the larger lever is the guest's RAM (`docs/booter.md` 2.2,
`ram-session-reserve=1024M`, 6656 MiB).

**Tests.** rt: `tests/footprint.rs` (`a_tight_system_keeps_surplus_idle_memory_250_ms_and_32_mib_a_class`,
`the_tight_word_says_when_it_changes`), 277 passed with 0001-0073; the bridge checked against it; `oneios-ios`: the
edit applies once to the pinned frontend and sits before the idle timer. Built on the Mac 2026-12-13 (`oneios-tool build
guest metal --build 24B156 --out out/metal-gpuopt2`, all 73 rt patches and 5.17's line; NativeAdrenoMetal CDHash
`fc227f4473fc8a669f4078e359706292cef412ce`, libvulkan_freedreno `8c384a0df69e72aea1d9efa70f83801cddac3eed`) and merged
onto the dual1 add-on (out/addon-dual1) (`oneios-tool ios addon OUT --merge BASE --metal BUNDLE --replace`: its store, IPA and camera
plug-in files kept).

**Staging and proof.** Build the add-on (`oneios-tool build guest metal`), stage it with the runtime; iOS's log:
`native-metal: guest free N MiB under 128 MiB (oneios-gpu-free-trim-mib): GPU pool tight (idle 250 ms, 32 MiB a class),
K slabs and heap blocks freed` and `... GPU pool back to its keep after S s tight (lowest free L MiB)` once per change
in each process; the GM row's `e` near 0 while tight; `oneios-mem: free` at the Camera's launch against zm188's. A/B:
`phone conf set boot-args-add=oneios-gpu-free-trim-mib=0` (the session config's word comes first and wins).

### 5.17 The GPU path's own kernel calls: where backboardd's traps come from (2026-12-13; a lasting line, host-tested, not booted)

**What the logs show (camera-free).** Each system call and Mach trap of an iOS task is handed to a vCPU thread and back
(`perf:` up 5-6.6 us, down 6-8 us on the S25 Ultra), so a call the kernel answers in under a microsecond still costs
about 13 us. backboardd's `oneios-top` (xnuhost.log, 30 s periods): zm188 at rest and in short swipes `mach_msg2` (-47)
10-13 thousand and `bsdthread_ctl` (478) 5.8-7.3 thousand a period; zm189 under Spotlight and widgets (73163) 33,860
and 32,106, 478 at a mean under 1 us (`x0`), with 75 (`madvise`, libmalloc) 2.7-27 thousand and -18
(`mach_port_deallocate`) 2.9-11 thousand. Traced in our code:
- **Syscall 478: no per-frame call of the GPU path's code (code reading and rates; the line below checks it).** It is
  libdispatch's and libpthread's QoS and voucher calls (`BSDTHREAD_CTL_SET_SELF` as a work-queue thread takes a block of
  another priority or voucher, `QOS_OVERRIDE_DISPATCH`/`RESET`). Our frontend and runtime set a thread's QoS once per
  thread (`NativeMetalBridgePhase.h` serveScanout, `PrimeShaders.h`), and hop to a dispatch queue only for
  completion handlers (to the client's completion queue, or the early completion of the render server's thread);
  backboardd's 478 kept its rate with 12-37 submissions a second (`GN n`), 5.8 thousand a period with backboardd at
  3 % CPU (zm188 71853). By that reading it is iOS's own (CoreAnimation, backboardd's HID and
  display queues), which we do not change (no iOS daemon edits).
- **The GPU path's Mach messages are a few per submission.** Per commit: a display hold taken and ended
  (`displayhold::call`, display-thread commits), a surface ticket begun and ended (`surfacesync::call`, a commit using
  IOSurfaces), Turnip's submission (`DROIDVM_VIRTGPU_EXECBUFFER`) and its fence waits. At backboardd's 12-37
  submissions a second that is about 70-220 of the 1,100 `mach_msg2` a second of zm189's Spotlight period. The thread
  clock (`thread_info`, a Mach message, at each command buffer's making and commit and each wait) is already read only
  under sheng-diag: `trace-metal-surfaces.patch` makes `threadCpuUs()` answer 0 unless `traceWanted()`.
- Nothing in the GPU path repeats a call per frame that a cache or a batch could take away without changing what the
  kernel learns: each hold and ticket is one command buffer's (the kernel's display and IOSurface lock rules wait on
  them), and the surfaces of one ticket already go in one call (256 a call).

**The line (lasting, every Metal process, iOS's log, only when a count moved).** The stage edit counts the frontend's
own calls where it makes them and says them on the idle timer's fifteenth tick (30 s), beside the period's
`oneios-top`:
`native-metal: 30 s own kernel calls: display holds H, surface tickets S, completion hops C`. H and S are IOConnect
calls (one `mach_msg2` each); C are `dispatch_async` hops (a work-queue thread's wake, `workq_kernreturn` 368, and for
a thread of another QoS or voucher its 478). Read with xnuhost's `oneios-top: backboardd[..] ... calls -47 N ... 478
M` of the same 30 s: H+S of N is the frontend's share, C bounds its share of M. Code: `OWN_CALLS_ONEIOS` and the four
counting edits in `tools/oneios-tool/crates/oneios-ios/src/metal.rs`; `the_frontend_edits_fit_the_pinned_frontend`
(each anchor once in the pinned frontend, the counters before `namespace displayhold`, and
`trace-metal-surfaces.patch` still applying with no fuzz), `the_camera_edits_apply_once_each`.

**Proof on the next boot.** The line in backboardd's iOS log every 30 s while it draws; H near 2 a display-thread
commit and S near 2 a commit with surfaces; against the same period's `oneios-top`, H+S a small part of `-47` and C a
small part of `478` (if C were near 478's count, the hops would be the lever, and a hop with
`DISPATCH_BLOCK_NO_VOUCHER` the next change).


### 5.18 A Metal call that holds its thread: the slow line (2026-12-13; a lasting line, host-tested, not booted)

**Why.** ig2 and chk1 (2026-12-12) have Instagram's main thread held 1.1 s at a story recording's start (28.875 to
30.005 UTC in ig2; its `_willRunDeferredStart` handled only then); Core Image's queues are made inside that second
(`native-metal: setGPUPriority:1 of queue ... (com.apple.CoreImage)`, 29.27-29.52), and no line said whether a Metal
library, function or pipeline make (MSL/AIR to SPIR-V to Turnip), a shader compile, or a `waitUntilCompleted` or
resource wait held it: the per-process `T pipeline` timings reach only the render server's telemetry, and the
pipeline notes only a `SHENG_DIAG` build.

**The line.** A stage edit (`slow_work_frontend_edits`, `oneios-ios` `metal.rs`) hooks the frontend's `Timed::add`,
which every such call already goes through: one that took at least 30 ms on the main thread, or 100 ms on another, is
said in iOS's log, `native-metal: slow pipeline make: 312 ms on the main thread (3 so far)` (the kinds: `pipeline make`,
`library make`, `function make`, `shader compile`, `waitUntilCompleted`, `waitUntilScheduled`, `resource wait`,
`surface flush`); the first 40 of a process, then every 100th. It is `os_log` alone (not a problem row) and costs
nothing for a fast call.

**Reading it.** `grep 'Instagram\[.*native-metal: slow' ioslog.txt` over the recording's start: main-thread lines that
add up to most of the stall name the Metal work to move off it or make faster (the shared pipeline cache, rt 0071;
compiles in the background); none means the stall is elsewhere (the kernel's `oneios-hang-proc=` sampler,
`kernel/patches/oneios-hosted/README.md` 0141).

**Built.** On the Mac 2026-12-13 (`oneios-tool build guest metal --build 24B156 --out out/metal-slow1`, all 73 rt
patches and 5.17's line; NativeAdrenoMetal CDHash `82b5c4444727ae75214e992cd740e3c7df8ed356`, libvulkan_freedreno
`860a336e641844fe49e9cce4ec657a51171732a7`, Turnip build id `09441ef1bfb1` as before, so the shader cache is kept) and
merged onto the perf1 add-on (`oneios-tool ios addon out/addon-slow1/kernel.kc.gpuaddon --merge
.../addon-perf1/kernel.kc.gpuaddon --metal out/metal-slow1/NativeAdrenoMetal.bundle --replace`: its store, IPA,
camera and service files kept). Not booted.

### 5.19 perf1: the tight pool only with the compressor, and the host imports line (2026-12-13; host-tested, not booted)

**What perf1 showed** (`out/rt-perf1` + kernel-mic1 + `out/addon-perf1`, 6656 MiB guest, the owner's Instagram feed
scroll 23:45:55-23:46:20 UTC; logs `perf1/xnuhost.log`, `ioslog.txt`). The guest's free pages stayed at 25-104 MiB
through the whole session, while XNU counted 2.4-3.0 GiB available and the compressor held nothing (0 MiB at every
30 s sample up to the Instagram story camera; it held 281-684 MiB only after it): free pages are what the file
cache leaves (file-backed 2.4-3.2 GiB), not pressure. 5.16's word took free pages alone, so every Metal process
was tight from its first 2 s tick (backboardd 23:42:49-23:44:59 and 23:45:35 to the end; Instagram 292 s, "lowest
free 1 MiB"). In the feed backboardd's `GA al` was 10942 and 11000 a 10 s (2.7-3.1 s of its threads in
`vkAllocateMemory`) with `fr 0 re 0` and 0-16 MiB of blocks, `GT enc 4298-4709ms` for 602-669 command buffers (7 ms
a frame) and `GV dp 27140-27742`; the frame lines p50 14.3 ms, 29 intervals over 50 ms in 19.7 s. ig2, zm188,
zm189 and chk1 (no tight keep) had at most 2608 a 10 s. 5.16 already noted the cost of a short keep (zm121: the
96 MiB / 250 ms keep gave backboardd allocation churn in the Camera's video mode). The surface use line moved +1 to
+3 a 10 s in the feed, so the allocations are not surface imports; which they are (no-copy imports, takes, the
copies' images) no line said.

**The change (frontend stage edits, `oneios-ios` `metal.rs`).**

- `nbFreeTrimTick` reads the compressor too (`vm.compressor_page_count` of the same `host_statistics64` call: no
  new trap). The pool goes tight only with free under N MiB **and** the compressor holding 2 N MiB of RAM or more
  (N = `oneios-gpu-free-trim-mib`, 128 on the S25 Ultra row: 256 MiB; zm188's Camera launch had 1.6 GiB), and goes
  back to its keep at 2 N MiB free **or** under N MiB of compressor, after 10 s at least. Both lines name the
  compressor: `native-metal: guest free 52 MiB under 128 MiB, compressor 410 MiB (oneios-gpu-free-trim-mib): GPU
  pool tight ...` and `native-metal: guest free 230 MiB, compressor 90 MiB: GPU pool back to its keep after S s
  tight (lowest free L MiB)`. The word, rt 0073 and the bridge are unchanged; `=0` still turns it all off.
- A lasting line beside 5.17's, every 30 s when a count moved: `native-metal: 30 s host imports: no-copy buffers +N
  (freed +F), surfaces +S (freed +R)`, from the frontend's own counters (`gNoCopyAll`, `gNoCopyReleased`,
  `gSurfaceImportsMade`, `gSurfaceImportsReleased`). Each import is one `vkAllocateMemory` of host memory (a host
  blob, 0.2-0.3 ms on the caller's thread), so beside `GA al` it says whose the allocations are.

**Expected [estimate]:** in a feed or on the home screen with the compressor empty, no tight line at all and
backboardd's `GA al` back to the hundreds a 10 s, `GT enc` near 1-2 ms a command buffer; the Camera and the
Instagram story camera, when the compressor holds 256 MiB or more, tight as before.

**Tests.** `cargo test -p oneios-ios` (47 pass): the edits apply once to the pinned frontend, the new tight and
back conditions are in and the old one is gone, the import counters are declared before the report.
`trace-metal-surfaces.patch` is untouched. Not booted.

**Built.** On the Mac 2026-12-13 (`oneios-tool build guest metal --build 24B156 --out out/metal-perf2` at feec93d0,
all 73 rt patches, 5.17 and 5.18's lines; NativeAdrenoMetal CDHash `0526f0899e8d66f421b21e770d59dde3c323bad7`,
libvulkan_freedreno `8c384a0df69e72aea1d9efa70f83801cddac3eed`, gpuopt2's, not slow1's `860a336e...`: the shader cache
may be rebuilt once) and merged onto the zoom1 add-on (slow1 plus camera-zoom1) as `out/addon-perf2/kernel.kc.gpuaddon`
(`oneios-tool ios addon out/addon-perf2/kernel.kc.gpuaddon --merge out/addon-zoom1/kernel.kc.gpuaddon --metal
out/metal-perf2/NativeAdrenoMetal.bundle --replace`; sha256 `9c5778b442ab2b2e5e73bdf79c3a22a6259134c1f23f7815b628126ea29ec7d5`).

**Proof on the next boot.** No `GPU pool tight` line while the `oneios-mem:` lines show `compressor 0 MiB`;
backboardd's `GA al` in an Instagram feed scroll under perf1's 10942-11000 a 10 s; the frame lines' p50 and the
intervals over 50 ms against perf1's (feed: p50 14.3 ms, 29 over 50 ms in 19.7 s); the `30 s host imports` line
naming the allocations that remain. Rollback: `phone conf set boot-args-add=oneios-gpu-free-trim-mib=0`.

**Where the guest's wired memory went under Instagram (perf1, measured; no change made).** The `oneios-wired` owner
IOKIT (710 -> 1138 MiB) is the GPU blobs (own 594-737 + imported 154-346 MiB): by `oneios-gpu-clients` backboardd
385-425+147-184, Instagram 154+126, MercuryPosterExt 101+35 (all session), cameracaptured 25-178+0-59 (story camera
open), WidgetRenderer 27-35, SpringBoard 20-68, MapKit 10-44. The pools' unplaced room is small (backboardd `GM p
11/344M u 260M`, Instagram `p 10/146M u 126M`: about 100 MiB in all); the imports are live surfaces (held while CA
holds them); the camera's photograph pools are made when used, not ahead. The 4080x3060 still stream is the host's
(xnuhost's camera helper, `camera-still=`), not guest memory: host MemAvailable fell 1801 -> 908 MiB (lowest 805) at
each camera start for the whole camera session, with no A/B of the still stream's share; Instagram's story camera
asked one still (`still 1 to the guest`, a 3352x1886 StillImage output), so the stream is used there. backboardd's
copies (`GK ob 387/139M co 240`, `GV dp` 27k a 10 s in the feed) are textures over surfaces whose rows Turnip will
not lay in place: `GO pitch` A8 labels and f70/f115 icons; Turnip's explicit linear layout wants a 64-byte row pitch
for formats of 4 bytes or less (`fd6_layout.c`), while the bridge answers `iosurfaceTextureAlignmentBytes` 16
(`device.rs`, a capability default under the phone-A/B rule). Answering 64 might let CA lay those surfaces in place;
whether CA reads that answer for its label surfaces is not known, so it is an A/B for the owner, not a default.

### 5.20 The surface row alignment at Turnip's 64 bytes: an A/B switch (2026-12-13; host-tested, not booted)

**Why.** 5.19's last paragraph: backboardd's copies in an Instagram feed (`GV dp` 27,000 a 10 s, `GK ob 387/139M co
240`) are textures over surfaces whose rows Turnip will not lay in place (`GO pitch` rows: A8 labels 475x54, 852x54,
348x263, f70/f115 icons 114x114). Turnip makes a linear image of explicit rows only at a pitch of 64 bytes for a texel
of 4 bytes or less, 128 for 8, 256 for 16 (`fd6_layout.c`: `pitchalign + 6`, `cpp_shift - 2` above 4 bytes); the
bridge answered 16 to every row alignment selector.

**The change (owner-approved A/B, 2026-12-13).** A boot word, `oneios-surface-align=64`, on no host row (default
off everywhere; the S24 Ultra and every other row unchanged), sets `METAL2VULKAN_SURFACE_ROW_ALIGN=64`
(`userland/metal/rt/RtSwitches.inc`, every Metal process). With it the bridge (`userland/metal/rt/bridge/src/abi/device.rs`
`surface_row_align`, `turnip_linear_row_align`) answers 64 to `iosurfaceTextureAlignmentBytes` and
`iosurfaceReadOnlyTextureAlignmentBytes` (the frontend's read-only answer forwards to the first), and Turnip's rule to
`minimumLinearTextureAlignmentForPixelFormat:` and `requiredLinearTextureBytesPerRowForDescriptor:`
(`nmb_device_linear_bytes_per_row`). Without it: 16 everywhere, as before. The switches line says
`surface_align=64` or `16`.

**What the A/B tests.** Whether Core Animation sizes its label and icon surfaces by these answers: if it does, the
`GO pitch` rows and most of `GV dp` go, and with them their images (139 MiB of `ob` in backboardd) and their copy
passes. The risk: where Core Animation checks an existing surface's rows against the answer, a surface of 16-byte
rows may be refused (an answer of 512 once had backboardd refuse every framebuffer surface: `device.rs`'s note on
`linear_texture_alignment`; the framebuffers' 5760 and 5888-byte rows are 64-byte multiples). Look for a black or
missing layer, `CA` or `backboardd` errors about IOSurface alignment, and app content drawn by the CPU.

**Tests.** The bridge's `surface_row_align_is_64_or_off_and_follows_turnip` (64 only for exactly `64`; Turnip's rows
by texel size; the bridge's 43 lib tests pass on the Mac); `abi_smoke` (`userland/metal/rt/bridge/tests/abi_smoke.c`,
lavapipe on the PC) checks the answers both ways and passes both ways: without the variable 16, 16 and R8Unorm 475 ->
480 bytes a row; with `METAL2VULKAN_SURFACE_ROW_ALIGN=64` 64, RGBA16Float 128 and 475 -> 512. `metal-rt check` built on
the Mac (the PC's llvm-as 18 cannot assemble the pinned fixtures).

**Built.** On the Mac 2026-12-13 (`oneios-tool build guest metal --build 24B156 --out out/metal-perf3`; NativeAdrenoMetal
CDHash `0cb8bc093f8daa6211ad713a72a2ab66e7a0556e`, libvulkan_freedreno `8c384a0d...` as perf2) and merged onto perf2
as `out/addon-perf3/kernel.kc.gpuaddon` (`oneios-tool ios addon out/addon-perf3/kernel.kc.gpuaddon --merge
out/addon-perf2/kernel.kc.gpuaddon --metal out/metal-perf3/NativeAdrenoMetal.bundle --replace`; sha256
`8c850bf297ede77cc894edddc738e2d06b0ec9ff78087cf7e0bcc1bd33d525a0`). Without the word it behaves as perf2. Not booted.

**A/B on the phone.** On: add the word `oneios-surface-align=64` to the session config's `boot-args-add=` line
(`oneios-tool phone conf show`, then `phone conf set boot-args-add="<its words> oneios-surface-align=64"`: the line
replaces the session's whole line, so keep its other words, e.g. `thid_should_crash=0`; they are added to the host
row's); off: the same line without the word. Compare one Instagram feed scroll each: `GV dp`, the `GO pitch` rows, `GK ... co`, `GA al`, `GT enc`, and the
frame lines (p50, intervals over 50 ms), against perf2's.

### 5.21 hang1: a metallib made without hashing its bitcode (rt 0074), and the busy samples (0142) (2026-12-13; built, not booted)

**What hang1 showed** (S25 Ultra, kernel-hang1, addon-slow1, `oneios-hang-proc=Instagram`): the first story camera of
each Instagram process gave a still photo, the next ones a video. The `native-metal: slow` lines (5.18) at each story
start: `slow library make` 39 times, 8.1 s in all, in the first process (36-78 ms each on the main thread, up to
462-548 ms on others) and 14 times, 3.5 s, after a relaunch; one `slow pipeline make` (34 ms) and one
`waitUntilScheduled` (47 ms). The libraries are made again in each process: nothing of a parse was kept. rt's parse of
a metallib hashes every byte twice (each function's `HASH` verified, the content hash of the file beside it) and copies
the bytes. The pipelines are rt 0071's shared cache's already (one slow pipeline make in hang1).

The main thread's 5163 ms blocked stall, symbolized with `oneios-tool sym` (slide 0x1f134000): `mach_msg2_trap`,
`mach_msg2_internal`, `mach_msg_overwrite`, `mach_msg`, `__CFRunLoopServiceMachPort`, `__CFRunLoopRun`,
`_CFRunLoopRunSpecificWithOptions`, `GSEventRunModal`, `UIApplicationMain`: the run loop idle, waiting for an event.
The stalls that matter are the busy ones (2.3-3 s running or runnable at each first story start).

**What changes.** rt 0074 (`userland/metal/rt/README.md`): `Library::parse_trusted` takes each function's `HASH` as its
content hash, as Metal does (it does not check it), and the library's content hash from the bytes outside the bitcode
section and the functions' hashes: no bitcode is read or hashed at the make, and no hashing thread is started. The
bridge's `nmb_library_new` uses it for every metallib (a Core Image kernel library's functions are still hashed: their
`HASH` is no SHA-256). The first parse of a process is the fast one: nothing is kept between processes, there is
nothing left to keep (b309e089's records in the app's `Library/Caches` are gone; rt's `parse_known` and `quick_key`
stay, unused). Measured on the laptop (release, the guest's camera metallibs, `M2V_LIBRARY_BENCH=DIR`): NRFV4 6.3 MB
7.7 to 4.8 ms, CMImaging 2.8 MB 4.1 to 2.7 ms, NRFV2 2.2 MB 4.0 to 2.0 ms, the small ones 4-6 times faster. What is
left is the copy of the bytes (`Library::bytes`): on the phone its page faults (the source's and the copy's, some 30
us each) are most of what remains; borrowing the frontend's mapping instead needs the library to hold it (not done).
Kernel 0142 (`kernel/patches/oneios-hosted/README.md`): a busy stall's samples say where the thread enters the kernel.

**Built.** On the Mac 2026-12-13 in a tree with feec93d0's frontend (5.18, 5.19), d20a8147 (5.20's
`oneios-surface-align`, off) and rt 0074: `oneios-tool build guest metal --build 24B156 --out out/metal-ig5`
(NativeAdrenoMetal CDHash `a41b5fc6f60e9322b58dd78ec535c584ae40b182`; its libvulkan_freedreno replaced by perf3's,
`8c384a0df69e72aea1d9efa70f83801cddac3eed`, the same Mesa patches built in another tree, so Turnip's shader cache
stays; rt's pipeline cache is rebuilt once, the translator changed), merged onto perf3 (`oneios-tool ios addon
out/addon-ig5/kernel.kc.gpuaddon --merge out/addon-perf3/kernel.kc.gpuaddon --metal
out/metal-ig5/NativeAdrenoMetal.bundle --replace`; sha256 `79095f0c6445cdd35d3f7bd121a80f5f106ee5c9dd4e5e10e3def15dc5cae740`;
only NativeAdrenoMetal differs from perf3). Kernel: `oneios-tool build kernel --profile 24B156 --out hang2`
(kernel-hang1 plus 0142; `kernel.kc` sha256 `feaee634e9b3a594de62012f494f8d4cfbea9da282b33e51201adbd3b21910d3`).
Host tests: rt's `library_known` (6), the container tests (27), the bridge's lib tests (43), `kernel/tests/host.sh`
(46). Not booted.

**Proof on the next boot.** At the first story camera after boot and after a relaunch of Instagram: fewer
`native-metal: slow library make` lines, none near hang1's 100-548 ms (the per-library ms are in the line); the first
story a video, not a still. With `oneios-hang-proc=Instagram`: after `main thread on after N ms busy`, up to four `busy
sample N/M` lines to symbolize with `oneios-tool sym`.

### 5.22 perf2: the tight pool only while the compressor works (2026-12-13; host-tested, not booted)

**What perf2 showed** (rt-perf1, kernel-hang1, addon-perf2; the owner's high-pace stress, `oneios-tool phone inject
seq` with `bench/{home,appspam,instagram,telegram}.seq`). 5.19's gate fixed the feed (backboardd `GA al` 1764 -> 62 a
10 s, feed scroll p50 8.5 ms), but what the compressor holds stays after a Camera session: 485-487 MiB of RAM through
the whole stress (`oneios-mem:` 88594-88655, memorystatus available 2266-2443 MiB, nothing compressed in between). So
free under 128 MiB (the file cache) with 2 N MiB held kept sending processes tight in bursts through the app launches
and the Telegram scroll (00:23:33-41 backboardd and Telegram, 00:24:29-55, 00:25:30-36 WidgetRenderer, backboardd,
SpringBoard, cameracaptured, MobileNotes): almost every transition `0 slabs and heap blocks freed`, the tight keep's
churn (blocks given back 250 ms after their use and made again) for nothing.

**The change (frontend stage edits, `oneios-ios` `metal.rs`, `nbFreeTrimTick`).** Tight needs the compressor at work
now, not what it holds: `vm.compressions` of the same `host_statistics64` call (no new trap), as MiB a second since the
last 2 s tick; tight at free under N MiB **and** N/4 MiB a second compressed or more (32 MiB/s on the S25 Ultra row; a
Camera launch compresses well over that), back at 2 N MiB free **or** 10 s after the last such tick, after 10 s tight
at least. The lines: `native-metal: guest free F MiB under 128 MiB, compressing C MiB/s (oneios-gpu-free-trim-mib):
GPU pool tight ...` and `native-metal: guest free F MiB, compressing C MiB/s: GPU pool back to its keep after S s
tight (lowest free L MiB)`. The word, rt 0073 and the bridge are unchanged; `=0` still turns it all off.

**Tests.** `cargo test -p oneios-ios` (47 pass): the new tight and back conditions are in, `compressor_page_count` is
gone, the edits apply once to the pinned frontend. Not booted.

**Built.** On the Mac 2026-12-13 (`oneios-tool build guest metal --build 24B156 --out out/metal-perf4` at c9c2c88b plus
this change: feec93d0, d20a8147 and rt 0074 as in ig5; NativeAdrenoMetal CDHash
`fbaed80778323b21162b3e50764c281bb7734a89`, libvulkan_freedreno `8c384a0d...` unchanged) and merged onto the zoom2
add-on (ig5 plus camera-zoom2) as `out/addon-perf4/kernel.kc.gpuaddon` (`oneios-tool ios addon
out/addon-perf4/kernel.kc.gpuaddon --merge out/addon-zoom2/kernel.kc.gpuaddon --metal
out/metal-perf4/NativeAdrenoMetal.bundle --replace`; sha256
`2b82a78f8c21b875b5f2022de39b7cfc8e7feda7c22cb76236ef554bcd46df61`; only NativeAdrenoMetal differs from zoom2).

**Proof on the next boot.** In the stress after a Camera session, no `GPU pool tight` line while the `oneios-mem:`
lines show the compressor's RAM unchanged; at the Camera's or the story camera's launch, tight lines with `compressing
N MiB/s` of 32 or more. Rollback: `phone conf set boot-args-add=...oneios-gpu-free-trim-mib=0` (keeping the other
words).

### 5.23 ig5: a library's bytes read in large requests before the make's copy (2026-12-13; built, not booted)

**What ig5 showed** (kernel-hang2, addon-ig5 with rt 0074's trusted parse). The parse change did not shorten the phone's
makes: 36 `native-metal: slow library make` lines in Instagram (pid 413 from 00:40:45, bursts at 00:41:27 and
00:43:09-10; pid 465 at 00:45:18-19), 101-511 ms each on other threads, four at once ending at 19.047, .137, .191 and
.226 s. The parse is 2-5 ms on the PC. The make is `nmb_library_new` alone, and the runtime copies the whole metallib
into its own bytes. A library file (`newLibraryWithFile:`, which `newLibraryWithURL:` and `newDefaultLibrary...` call)
is opened as a mapping (`NSDataReadingMappedIfSafe`), so that copy faulted the file in a page at a time. In the story
camera's 10 s the system volume served 32250 requests of about 5 KiB (`oneios-disk: 10 s: systemos +32250 requests ...
158784 KiB, ... gate 506 ms`), and Instagram took 106487 page faults (2.5 s) in 30 s (`oneios-top`). The main thread's
busy samples at each Instagram start (0142, 1111-1719 ms) are mostly data aborts (`esr class 0x24`) in the shared
cache's code: the same paging, not a Metal call.

**The change (frontend stage edit `library_read_frontend_edits`, `oneios-ios` `metal.rs`).** Both makes go through
`oneiosLibraryNew`. A file of 64 KiB or more is read with `pread` into a buffer that the make copies, then freed. The
file's mapping stays the library's storage, read later only for a Core Image tag or a function's bitcode. Bytes handed
in as data are asked in ahead with `madvise(MADV_WILLNEED)` before the copy, so the kernel reads a mapped file in
clusters. If the read fails or the file's first 64 bytes differ from the mapping's, the make copies from the mapping as
before. `oneios-library-read=0` in the boot arguments turns it off.

**Tests.** `cargo test -p oneios-ios` (47 pass): the edits apply once to the pinned frontend, and no library make calls
`nmb_library_new` directly on the data or file path.

**Built.** On the Mac 2026-12-13 (`oneios-tool build guest metal --build 24B156 --out out/metal-ig6`, metal.rs at 4b2b809e
plus this change; NativeAdrenoMetal CDHash `f446c03811926bcf18460b64102fb8207aae0418`; the bundle's libvulkan_freedreno
replaced by perf4's `8c384a0d...`). Merged with camera-zoom3 onto perf4 as `out/addon-ig6/kernel.kc.gpuaddon`
(`oneios-tool ios addon out/addon-ig6/kernel.kc.gpuaddon --merge out/addon-perf4/kernel.kc.gpuaddon --metal
out/metal-ig6/NativeAdrenoMetal.bundle --camera out/camera-zoom3 --replace`; sha256
`e910e541391e9075b716a26d86789f92596fb6ad489e1a4eb42513d1c65a00d4`). Against perf4 only NativeAdrenoMetal and H9ISP
differ. perf4's own H9ISP was still ig5's `ed45a784...`, without camera-zoom2.

**Proof on the next boot.** At the story camera's start: `slow library make` lines few and under 100 ms, `oneios-disk`
systemos requests far fewer for the same KiB, and fewer of Instagram's `vm_fault` in `oneios-top`. Rollback:
`oneios-library-read=0` in `boot-args-add`.

### 5.24 perf4: a tight entry that frees nothing is undone (2026-12-13; built, not booted)

**What perf4 showed** (kernel-hang2, addon-perf4, the owner's extreme stress). There were 31 `GPU pool tight` periods,
inside appspam, extreme-home and extreme-appspam too, and most were entered with `0 slabs and heap blocks freed`. The
process had nothing idle to give back. Its tight keep then made the pools give back each block 250 ms after its use and
make it again, for 10-80 s.

**The change (`nbFreeTrimTick`, `oneios-ios` `metal.rs`).** If the tight entry frees nothing
(`nmb_device_set_memory_tight` reports 0), the keep is set back at once and tight is not tried again for 10 s. The next
tight line counts those entries: `... N slabs and heap blocks freed (K tight entries with nothing to free undone
since)`. The word, the bridge and `=0` are unchanged.

**Tests.** `cargo test -p oneios-ios` (47 pass): the edits apply once to the pinned frontend, and the new check is in.
**Built.** On the Mac 2026-12-13: `oneios-tool build guest metal --build 24B156 --out out/metal-perf6`, with `metal.rs`
at 0bc443ce. The NativeAdrenoMetal CDHash is `c82c1fd4b917c446e113e52bdddac064d919b8e2`. The bundle's
libvulkan_freedreno is perf4's `8c384a0d...`. It was merged onto ig6 as `out/addon-perf6/kernel.kc.gpuaddon`
(`oneios-tool ios addon out/addon-perf6/kernel.kc.gpuaddon --merge out/addon-ig6/kernel.kc.gpuaddon --metal
out/metal-perf6/NativeAdrenoMetal.bundle --replace`; sha256
`e93296a93ceff0605f0f30bb5c9f1d805b3a7428f1d57e7bf537b0e039032955`). Against ig6, only NativeAdrenoMetal differs: H9ISP
(camera-zoom3) and Turnip are ig6's.

**Proof on the next boot.** Fewer `GPU pool tight` lines. Each remaining one frees at least one slab or heap block and
carries the count of undone entries.

### 5.25 The app-close half of app spam: teardown timing (2026-12-13; host-tested, not booted)

**What the logs had.** Nothing timed an app's close. perf4 shows its traces only indirectly:
- backboardd's `oneios-top` "own unmaps" jumped to 5,000-31,183 in a period (with 45,234 vm_faults), against 100-2,300
  in the others.
- `tasks: 60 s` counted about 361 processes ended by the kernel each minute.
- No `took N ms to die` line appeared, so no kill waited 250 ms or more. Shorter waits were not counted.

**What was found in the code.**
- Every drm2kgsl call takes one front lock (`drm2kgsl/src/renderer.rs`). A closing app's context destroy (its
  drawctxts, its slice unbind, every object's `GPUOBJ_FREE` and close, patch 0012) and each resource's unref hold that
  lock, while the render server's submits on its own lane wait for it.
- `task::destroy` holds the vCPU that runs the kernel's `pmap_destroy`, with interrupts masked, until the factory
  reports the process dead.

**Lasting lines, always on.**
- `gpu: 10 s teardown: contexts destroyed N in X ms (the longest Y ms), resources freed M in Z ms (the longest W ms);
  submits waited behind them K times, V ms (the longest U ms)`: the submits counted are the ones that came to the lock
  while a destroy or unref held it.
- `gpu: context N (xnu:NAME) destroyed in X ms under drm2kgsl's lock (its drawctxts, slice unbind, objects freed)` for
  a destroy of 4 ms or more.
- The 60 s `tasks:` line ends with `the vCPUs waited X ms on the ended ones' deaths (the longest Y ms)`.

These lines show which part of a close to move off the critical path. A destroy outside the front lock would need
patch 0012's ordering kept. A destroy that does not wait for the exit would need the factory's report before the
pages are reused. Neither was changed unmeasured.

**Tests.** `gpu3d_kgsl::tests::blob_cache` checks the teardown counts, and `task::tests::tasks_health_line` checks the
new end of the line. Not booted.

### 5.26 ig7 and ig8: where a slow library make's time goes (2026-12-13; built, not booted)

**What all1 showed** (rt-ig6, kernel-fault1 with `oneios-vm-fault-around=16`, addon-ig6). ig6's `pread` did not shorten
the makes: Instagram still had 59 `native-metal: slow library make` lines, the slowest 701, 492, 428, 380 and 318 ms.
In story 3 (the press at 01:29:45.748 UTC) the makes were 30 and 54 ms on the main thread and 101-285 ms on other
threads, several ending together. The slow line gives only the total, so it cannot tell a slow read from a slow copy
and parse, or a parse that waited (page faults, a runnable thread) from one that worked.

The same story shows why it became a photo. The finger stayed down until the drag began (the touch moves reach
Instagram again from 47.775). Instagram added the microphone and started its audio capture session at 46.136, and
cameracaptured had it running by 46.18. Instagram's own `startRunning` returned only at 46.790, 1 ms after a 0.76 s
main-thread hang ended (hangtracer). At 46.794 Instagram stopped that session, and at 46.807 cameracaptured was asked
for a still (`hub (camera 1): still 1 asked`). The main thread's busy samples in the hang are page faults:
`esr class 0x24` in vImage's premultiplied blend under CoreGraphics, in `objc_lookUpImpOrForward` and in `memmove`,
plus `esr class 0x20` in Instagram's own code. The two main-thread makes (84 ms) are part of the hang. In the 30 s
around the story, Instagram took 197,070 traps (1.40 s), of which 62,476 were vm_faults (310 ms in the kernel): 42,291
zero fills and 29,861 resident. 0143's fault-around tried 250,964 neighbours and mapped 70. The cost of the hang is
the per-trap hand-off and the zero fills, not the kernel's fault work.

**The change (frontend stage edit `library_read_frontend_edits`, `oneios-ios` `metal.rs`).** `oneiosLibraryNew` times its
parts. A make that took 30 ms on the main thread or 100 ms on another adds a line. Like the slow line, it is printed
for the first 40 makes of a process, then every 100th:

`native-metal: library make T ms on another thread, K KiB from a file read: read R ms, make (copy and parse) M ms;
thread cpu C ms; task faults +F, page-ins +P (N so far)`

The source is one of `a file read` (ig6's `pread`), `a mapped file` (the read failed or was switched off), `data asked
ahead` (`MADV_WILLNEED`) or `data` (under 64 KiB, or `oneios-library-read=0`). `thread cpu` is the thread's user and system
time from `thread_info(THREAD_BASIC_INFO)` on `mach_thread_self()` over the read and the make (ig8; ig7 read the thread
clock, which backboardd's sandbox denies, see below). The faults and page-ins are `TASK_EVENTS_INFO` deltas for the whole task, so they include
other threads' faults. How to read the line:
- `read` close to `T`: the disk.
- `make` close to `T` and `thread cpu` close to `make`: the runtime's copy and parse itself.
- `make` close to `T` and `thread cpu` well below it: the thread waited (faults or runnable).

A fast make costs two `thread_info` and one `task_info` calls. Nothing else changed.

**Tests.** `cargo test -p oneios-ios` (47 pass). `the_frontend_edits_fit_the_pinned_frontend` checks that the edits
apply to the pinned frontend and that the one timing call and the line's format are in the staged file.

**Built.** On the Mac 2026-12-13 with `oneios-tool build guest metal --build 24B156 --out out/metal-ig7 --component
stage,plugin,finish,addon`, with PATH holding `/opt/homebrew/bin` and `/opt/homebrew/opt/llvm/bin` (`llvm-as` for the
RT fixtures). Turnip was not rebuilt, and the bundle keeps perf6's `libvulkan_freedreno` `8c384a0d...`. Turnip was
skipped because a Turnip step now regenerates Mesa's meson build, which fails: the only meson is Homebrew's, under
Python 3.15, which has no `mako`. NativeAdrenoMetal CDHash `1061494e6ea42ca063b4688950d23ba054d150f8`. It was merged
onto perf6 as `out/addon-ig7/kernel.kc.gpuaddon` with `oneios-tool ios addon out/addon-ig7/kernel.kc.gpuaddon --merge
out/addon-perf6/kernel.kc.gpuaddon --metal out/metal-ig7/NativeAdrenoMetal.bundle --replace` (sha256
`4acfbfa7b96e7f29bba6353c1e43117b0dc4a9d97652a994e12b4a46ab9f4b48`). Against perf6, only NativeAdrenoMetal differs
(`c82c1fd4...` to `1061494e...`).

**ig8: no thread clock (2026-12-13).** ig7 must not be staged. Its thread CPU time came from
`clock_gettime(CLOCK_THREAD_CPUTIME_ID)`, the system call (`syscall-unix 482`) that backboardd's sandbox denies: in zm64
it ended backboardd at each call and iOS never came up. `check-invariants.sh` rule M-3 caught it. The edit was also
missing from `no_stage_edit_makes_a_call_a_sandbox_denies`'s list; the test now checks the slow-work and library-read
edits too. ig8 reads `thread_info(THREAD_BASIC_INFO)` on `mach_thread_self()` (user plus system time; the port
reference is given back) and nothing else changed. The bundle's imports are the same set as perf6's (`nm -u`, no
difference). Built the same way as `out/metal-ig8` (NativeAdrenoMetal CDHash
`d1f7c536c7de63643179f461e7978b20d3426875`), merged onto perf6 as `out/addon-ig8/kernel.kc.gpuaddon` (sha256
`8108932bf1b57cfb299bc47d8aca9654d11ccb70813da377e46fafef40331419`; against perf6 only NativeAdrenoMetal differs).
`bash .github/scripts/check-invariants.sh`: ok.

**Proof on the next boot.** At the story camera's start, look for `native-metal: library make` lines beside the slow
lines, and use the rules above to see which part each make spends its time in.

### 5.27 lib1: a library made once in a process is given again (2026-12-13; built, not booted)

**What trap2 and blob0 showed.** Instagram's library makes are its remaining Metal stall. A 4935 KiB make took 300-706
ms. The read took 5-30 ms; the make itself (copy and parse) took 247-688 ms, with 130-408 ms of thread CPU and +5000
to +11000 task faults each. The same libraries (749, 1656, 2276, 2986 and 4935 KiB) were made again in every Instagram
process, several times each: the 4935 KiB one six times in pid 467 alone. On the laptop the parse of such a library
is 2-8 ms (rt 0074). On the phone a fault costs about 30 us, and each make faults in a fresh copy of every byte plus
the parse's allocations.

**The change.**
- **Bridge (`userland/metal/rt/bridge/src/abi/shader.rs`).** A library the process has made is kept by its length and
  `Library::quick_key` (rt 0074: the SHA-256 of the length, the header with every function's own SHA-256, and 32 bytes
  of every 64 KiB after it). A `Library` is shared (`Arc`), so a later make of the same bytes is given the kept one,
  with no read, copy or parse. New entry points:
  - `nmb_library_find(device, bytes, length)`: the kept library or null. Only the bytes' header and one sample per
    64 KiB are read.
  - `nmb_library_keep(library)`: keeps a library just made.
  - `nmb_library_cache_counts(out, count)`: given, not found, kept, kept bytes, let go.
- **The keep's limits.** Libraries under 64 KiB, Core Image kernel libraries and universal files have no key and are
  not kept. At most 64 MiB of libraries are kept, a library over a quarter of that is never kept, and the least
  recently given goes first. A kept library stays in memory after the app releases it.
- **Frontend (stage edit `library_read_frontend_edits`).** `oneiosLibraryNew` asks `nmb_library_find` first, before
  ig6's `pread`. On a hit, that is the make. After a real make it calls `nmb_library_keep`. The entry points are weak,
  so an older bridge simply makes every time. The ig7 line now ends with the cache's counts:

  `...; task faults +F, page-ins +P (N so far); the process's library cache: on, H given, M not found, K kept (X MiB),
  E let go`

  A hit is printed as `from the process's kept library` when it is slow.

**Rollback.** The boot argument `oneios-library-cache=0` makes the frontend call neither entry point: every make copies
and parses as before. The line then says `off`.

**What it does not do.** Each process's first make of a library still costs what it did. Nothing is shared between
processes: rt's `Library` has no serialized form, and the cost to remove next is that first make's copy and
allocations.

**Tests.** `cargo test -p oneios-ios` (47 pass): `the_frontend_edits_fit_the_pinned_frontend` checks that the find comes
before the read, the keep after the make, and that the line has the counts. The bridge's
`the_library_cache_gives_kept_libraries_and_lets_the_oldest_go` (44 bridge lib tests pass on the Mac). The bundle's
imports are the same set as ig8's (`nm -u`): no new call, so nothing a sandbox could deny.
`bash .github/scripts/check-invariants.sh`: ok.

**Built** on the Mac with `oneios-tool build guest metal --build 24B156 --out out/metal-lib1 --component
stage,plugin,finish,addon` (Turnip not rebuilt; `libvulkan_freedreno` `8c384a0d...` as before). NativeAdrenoMetal
CDHash `d036e7f622a351923271d9e81021730efb7e4415`. Merged onto zoom6 as `out/addon-lib1/kernel.kc.gpuaddon` (sha256
`6452deb8bed8ec83b26a2c6aa7f49a5dc101b1695bbf2b726d192186cc7657c3`). Against addon-zoom6, only NativeAdrenoMetal
differs. Not booted.

**Proof on the phone.** In iOS's log, Instagram's `native-metal: library make` lines end with `the process's library
cache: on, H given, ...`, with H growing over a story session. There should be far fewer `slow library make` lines
for the 749-4935 KiB libraries after a process's first make of each.

### 5.28 lib2: the first make from the file's mapping, and a smaller cache for libraries made once (2026-12-13; built, not booted)

**The first make.** lib1 gives a process's later makes of a library; its first make still cost what trap2 and blob0
measured. A 4935 KiB file was read into a fresh buffer (ig6's `pread`, about 1200 pages), and the parse copied that
buffer into the library's own bytes (about 1200 more), at about 30 us a fault. rt patch 0075 lets a `Library` keep
bytes someone else owns (`LibraryStorage`, `Library::parse_trusted_shared`). The bridge's new `nmb_library_new_file`
maps the file read-only and private (`open`, `fstat`, `mmap`), checks that the size and the first 64 bytes are what the
frontend has, and parses from the mapping. The parse reads the header and the function list where they lie. A
function's bitcode is faulted in from the page cache only when a pipeline compiles that function. The mapped pages
are clean file pages, which the kernel can take back. In the frontend, a file's make asks for this after lib1's cache
and before the read. A universal file, a bare module or a Core Image kernel library gives null, and the make reads
and copies as before.

**Per function.** The bridge no longer copies every function's name at each make. The count and the names are read
from the library when asked. The parse's own function table, one entry per function, stays.

Each function is not parsed lazily. The parse's per-function work is its table entry; translation was already per
function, when a pipeline asks for it. The copies were the large fault cost. The line now gives the split:

`...; the process's library cache: on, H given, M not found, K kept (X MiB), E let go; functions asked A of F made;
makes from a file's mapping P, copied C`

`F` counts the functions in the libraries this process made (not those given from the cache). `A` counts the
functions any pipeline or function lookup asked for.

**The cache's size (the lead's RAM concern).** A library made once is kept only while everything kept stays within 16
MiB (`LIBRARY_ONCE_BYTES`), and one over 4 MiB is not kept the first time. A library made again may take the cache
to 64 MiB: its key was seen before, because it was kept, given, or is among the last 256 keys made and let go. A
library that has been given is not let go to make room for one made once. An app that makes each library once keeps
at most 16 MiB. One that repeats (Instagram) keeps what it repeats. With lib2 a kept library mostly holds file pages,
not a copy.

**Rollback.** `oneios-library-map=0`: read and copied as before (lib1's cache stays). `oneios-library-cache=0`: no
cache. `oneios-library-read=0` turns off ig6's read and the mapping with it.

**Tests.**
- rt's `tests/library_shared.rs`: a metallib parsed from a kept storage equals `parse_trusted`'s library, and its bytes
  are the storage's own pointer (no copy), also after the parse's library is dropped. A universal file, bare bitcode
  and a truncated file are left to the copy, or refused.
- The bridge's `the_library_cache_keeps_what_is_made_again` covers the once bound, the made-again bound, ghosts, and a
  given library never let go for a library made once.
- The bridge's `a_library_file_is_mapped_at_its_size_and_start` covers another size, another start and a missing
  file. A bare AIR file is left to the copy.
- `cargo test -p oneios-ios`: the frontend asks for the mapping before the read, and the line has the new counts.
- On the Mac: rt `library_shared` 2 pass and `library_known` 6 pass; the bridge's lib tests 45 pass; `oneios-ios` 47 pass.
  The bundle imports the same set of calls as lib1's (`nm -u`): `open`, `fstat`, `mmap` and `munmap` were already
  imported, so nothing new reaches a sandbox. `check-invariants.sh`: ok.

**Built** on the Mac with `oneios-tool build guest metal --build 24B156 --out out/metal-lib2 --component
stage,plugin,finish,addon` (rt patch 0075 applied; Turnip not rebuilt). NativeAdrenoMetal CDHash
`3ea3abb02434d2803d22bc03111356a27303c649`. Merged onto lib1 as `out/addon-lib2/kernel.kc.gpuaddon` (sha256
`dc963481b70656679c8bc90007bcc9f8019f1324bfd1f9d11a8022a67c090f79`). Against addon-lib1, only NativeAdrenoMetal
differs. Not booted.

**Proof on the phone.** In Instagram's `native-metal: library make` lines, `from the file's mapping` on first makes,
with `read 0 ms` and a make well under lib1's 247-688 ms. The task faults should drop by some 2400 per 4.9 MB make.
The line should show `makes from a file's mapping P` growing, and `functions asked A of F made` with A well below F.

### 5.29 ml1: memoryless textures of one descriptor share one image (2026-12-13; built, not booted)

**What spike1 showed.** At app switches backboardd's own GPU memory went from 485 to 965 MiB for about 10 s. The
16-32 MiB blobs went from about 21 to 47-48, some 26 more full-screen textures. Free memory fell to 28-244 MiB, and
SpringBoard went into pageout bursts. On metal2vulkan-rt the bridge gave every memoryless texture a Private texture of
its own (`Options::storage_mode`; rt builds no Memoryless storage, `Gap::MemorylessTexture`), and Core Animation's
attachments are memoryless.

**The fix (the bridge's `texture.rs` `Lanes`, `command.rs` `nmb_render_encoder_new`).** A memoryless texture keeps
nothing outside its render pass, because Metal allows it no load and no store. rt runs every pass of a process on its
one runtime queue, after every earlier command (each pass's first barrier, each command buffer's end barrier,
`render_encoder.rs`). So all memoryless textures of one device and one descriptor (type, format, size, depth, levels,
samples, layers, usage, swizzle) render into one image, lane 0, held by the handles and let go with the last one. Only
inside one pass do two of them need two images. The nth distinct texture of a descriptor that a pass names renders into
lane n, which is made at the first such pass and kept with the others. The same texture named again (a depth and
stencil texture) keeps its lane. Each handle is counted in the GK rows with no bytes; the lanes' bytes are on the new GL
row.

**The switch.** `oneios-memoryless-shared=1` (`METAL2VULKAN_MEMORYLESS_SHARED=1`, `RtSwitches.inc`) turns sharing on.
It is off by default on every device, so the S24 Ultra and other defaults are unchanged: without it each memoryless
texture is a Private texture of its own, as before. The S25 Ultra test conf adds the boot word.

**The lasting count.** `m2v_memoryless_counts` (9 words) feeds the GL row of `CommandPoolRow.inc` (only where sharing
is on and a memoryless texture was made), every 60 s per
process:

    oneios-gpu-text: backboardd[62] GL ml 26/416M in 3/48M made 812 shared 790 lanes+ 1 kept 0

- `ml`: the live memoryless textures, and the MiB they would hold each on its own.
- `in`: the images they share, and their MiB.
- `made` and `shared`: the textures made, and those that took an image already there.
- `lanes+`: the extra lanes made for passes that name two textures of one descriptor.
- `kept`: attachments that load or store a memoryless texture. Metal allows neither; such an attachment keeps only what
  its lane keeps.

**Tested.**
- The bridge's unit tests: 46 pass on the Mac (`memoryless_textures_share_unless_switched_off`: the switch, and the key
  by device, size and swizzle).
- `abi_smoke` on Linux lavapipe: 0 failed. Its memoryless checks: three textures share one image; a pass naming two of
  them completes, with the second on lane 1; a pass naming one again makes no lane, and its store is counted; the last
  release lets the lanes go.
- `check-invariants`: ok.

**Built.** Built as `out/metal-ml1` (NativeAdrenoMetal CDHash `05b0c044b224796fc1724dba2c9309440f8ea225`; its imports the
same as lib2's, `nm -u`) and merged onto addon-lib2 as `out/addon-ml1` (`kernel.kc.gpuaddon` sha256
`0bc06cea1e3685b226557d8ec80f94b8264e97437926235dba7dc0c0ca9f61d2`). Against addon-lib2, only NativeAdrenoMetal
differs. Not booted.

**Proof on the phone.**
- With `oneios-memoryless-shared=1` in the conf: backboardd's `GL` row shows `ml` well above `in`, and `in`'s MiB a small
  part of `ml`'s.
- At an app switch, its GPU memory (`GM`/`GH` rows) stays near 485 MiB instead of 965.
- Free memory at switches stays above spike1's 28-244 MiB.
- `lanes+` stays small; `kept 0`.
- No rendering faults at switches (blurs, folder and app transitions) on a screen recording.

## 6. Not done

1. **Anything on the phone.** Run `gpuctl` first; then `xnuhost --gpu 3d` with a kernel that has `0005` and
   `vgpu-selftest=1` in the boot arguments.
2. **The Metal user client in the kernel: linked and opened in the kernel on the PC** (section 5.1). Left: an open
   from a user process, and every call that needs the host's renderer. The seven kernel imports of the kexts on Metal's path
   that were on the panic stub are paired (2026-11-11, fable-prelink, `kernel/prelink/README.md`): IOGPUFamily's
   `thread_set_allocation_name`, `IOMemoryMap::wireRange` (also IOMobileGraphicsFamily's) and
   `IOSharedDataQueue::withEntries`; IOSurface's `IOMemoryDescriptor::ktraceEmitPhysicalSegments` and
   `IOMultiMemoryDescriptor::withDescriptors`; IOMobileGraphicsFamily's
   `IOFilterInterruptEventSource::filterInterruptEventSource` and `PEGetModelName`. Paired from the import order
   and the code; no caller has reached them in a boot yet. IOGPUFamily, IOSurface and IOMobileGraphicsFamily have
   no import on the stub now.
   NativeAdreno itself calls kext code only through the two bound stubs; the plug-in's
   IOSurface use and IOGPUFamily's own user clients can reach the others.
3. **The Metal plug-in running.** It is built and placed (section 7); nothing has loaded it. The kernel side publishes
   `MetalPluginName = NativeAdrenoMetal`, `MetalPluginClassName = NativeAdrenoMetalDevice`; the interface and the
   boot arguments are in section 5.1.
4. **Hosted mappings of the pool and of guest blobs.** The driver maps the pool with
   `IOMemoryDescriptor::withPhysicalAddress` and blobs into tasks; under the hosted pmap these are pages of the RAM
   memfd outside the kernel's window (the pool: allowed by `0024-gpu-pool.patch`) and ordinary pages (blobs). Not run.
5. **Zero-copy scanout**, EDID (refresh rate), cursor: not done; the display is one row copy per flush, by the helper
   (direct frames). A GPU blit would need a host Vulkan or KGSL path that imports a udmabuf; not done.
6. **`gpuctl` passing on the phone** with the VBO fix and the split (section 4.1): not run yet. Until it does,
   whether this KGSL binds several imported udmabufs in a row and runs commands from them is unproven.

## 7. The Metal plug-in (`userland/metal`)

**Build notes (2026-11-23, integration-switches; shader fixes enabled 2026-11-24).**
`build.sh turnip` removes `build/mesa-tu-ios27` when the inputs of its cross file changed (the SDK, the compilers,
the base script), since an existing directory only gets `meson configure`. The `9xxx` copies of
`patches/metal2vulkan`: since 2026-11-25 90101, 90102 and the switch 90110 are in the bridge's list (`ios
metal-stage-edit`), **on by default since the merge into main (2026-11-25)**, `oneios-m2v-shader-fix=0` turns them off (docs/switches.md, the
plug-in's `ShaderFix.inc` sets `METAL2VULKAN_SHADER_FIX=1` unless it says 0); 90103 is in none (it does not apply on the bridge's
stack). With the switch, a run-time-indexed constant table past 4 KiB is read from the constant blob (an Adreno backs a
thread's private copy per fiber) and constant GEP and cast pointers into that blob are lowered; the device profile's
fingerprint takes the switch, so the shader cache never serves a translation of the other setting. Ported from
orumanayurpanjayat-ux/OneiOS `d157b43`, which applied both in every build; not booted with the switch on (the first boot
with it on translates each shader again: the profile's fingerprint changed).

**metal2vulkan's upstream (2026-11-23, fix/m2v-update): the pin stays 624bab3.** Upstream `development` at
`6462199fa` (2026-11-23) is 9,217 commits newer. It is a new runtime: `metal2vulkan-rt`, written from 2026-11-17
(`28b6b0b9d`), replaced the runtime this build uses (`5d725aeec`, 2026-11-20, "Delete metal2vulkan-runtime") and took
its name; its `src` has 177 files where the pin's has 562. Tried on the build laptop (`git apply --check` of the base's
recorded list in order): 1 of the 51 bridge patches applies (NativeMetal 0009), and 68 of the 120 files they touch are
gone. The bridge (`bridge/NativeMetalObjects.rs`, `NativeMetalBridge.rs`, 3,735 lines) names 47 runtime types the new
one has not (among them `Heap`, `HeapDescriptor`, `BinaryArchive`, `ArgumentEncoder`, `IoSurfacePlane`, `HostMemory`,
`PurgeableState`, `ShaderCacheOptions`, `DynamicLibrary`, `Function`, the GPU family rows, `MessageSink`): its README's
"What the consumer implements" makes heaps, archives, reflection and labels the consumer's, over its `Block` and
`HeapRange`. Its `Instance` loads a Vulkan loader by name, or the consumer's drivers through a loader with
`VK_LUNARG_direct_driver_loading`; iOS has no loader (the bridge opens Turnip's dylib itself). Its floor (Vulkan 1.3
and the README's list): Turnip's descriptor and compute limits in `tu_device.cc` meet it (read, not run). So the update
is a port, not a rebase. What is left for it: (1) an `Instance` over Turnip's `vkGetInstanceProcAddr` without a loader
(a patch, or Khronos's loader built for iOS); (2) the bridge's heaps, archives, argument encoders, IOSurface imports,
purgeable states and functions written over the new API; (3) each of the 51 patches judged again (most mend code paths
the new runtime does not have); (4) a phone boot of every Metal client (backboardd, SpringBoard, WebKit, the camera,
the posters). Several days of work and boots; started as the rt port (next paragraph), built only with `METAL_RUNTIME=rt`.

**Upstream commits looked at for our faults** (named in the task, then `git log 624bab3..5d725aeec~1` of the old
runtime: 2,981 commits on its sources, 995 with words of memory, blocks, pools, spares, free, idle, release or cache in
their subject; those below are the ones about memory held at rest):

| Commit | What | Taken | Why |
|---|---|---|---|
| `50196ba82`, `d20c812be` | the preprocess pool holds nothing at rest; its 64 MiB bound and quarter-second free | no | new runtime; and the pool is `VK_EXT_device_generated_commands`' preprocess memory, which Turnip does not offer: never reached on Adreno |
| `3674f98a6` | a pooled block that holds no place goes back | no | the validation crate's replay player (a test tool) of the new runtime |
| `4c808ffa6` | every free of device memory on the block-maker thread | no | new runtime; the old one's free thread (`b8ed1b818`, 2026-11-03) is not in the pin and conflicts in 5 files |
| `39b0efc6e` | a release waits for the command buffers committed before it | no | new runtime; in the pin a committed command buffer holds every resource it uses until it completes (`texture.rs` `Drop for Image`), and freed memory waits for the batches in flight (`freed_memory.rs`) |
| `91fed9449`, `015ece492` | the pipeline cache bound (128 MiB) and its counters | no | new runtime's one cache; the pin keeps one `VkPipelineCache` per record family, at most `LIVE` (`shader_cache/driver.rs`) |
| `c03422017` | private memory past 16 KiB in the runtime's arena | no | new runtime (`arena.rs`); whether our clients' kernels use that much private memory is not measured (Turnip gives each such pipeline a private memory BO of its own) |
| `89483d65c` (2026-11-12, old runtime) | an idle device lets go of its kept empty blocks and parked objects | ported | the same fault as "The idle memory" (section 5.1): its idle-sweep thread needs the free thread and the 11-08..11-11 block changes (8 files conflict); `userland/metal/m2v-idle-memory.patch` does the same from the plug-in's 2 s trim |
| `ac9e2adf6`, `011434681`, `5ef0971b1`, `01207df53` (2026-11-09..13, old runtime) | spare command pools follow their recent use | no | the same fault and cure as `m2v-spare-command-pools.patch`, which stays (still applies, still needed); `ac9e2adf6` conflicts with Droid-VM 0022 in `spares.rs` and needs `6ee9db2b6`'s pending audit (12 files conflict) |
| `e1d9d034b`, `05dcfce04`, `074d8e762` ... (2026-11-08..09) | pooled blocks made ahead | no | more memory held, not less; for desktop GPUs whose block making stalls submissions |
| `2483178f5`, `186d327fe`, `6be762136` (2026-11-08) | emptied blocks kept within a heap budget | no | keeps more empty blocks than the pin's two a pool; the pin's 1 s plus the plug-in's 2 s trim is less |
| `653060d6e`, `930e3aa49`, `6346da260` (2026-11-09..11) | image blocks of 68 MiB so four quarter-block images fit | no | the same size question as the 16 MiB blocks below; not measured on the phone |

**Mobile (a tiler: Adreno pays for each attachment load and store), read in the pin's runtime:**

- Load and store actions map one to one (`render_target.rs` `load_op`, `store_op`): `Load`/`Clear`/`DontCare` to
  `LOAD`/`CLEAR`/`DONT_CARE`; `DontCare` and `MultisampleResolve` stores to `DONT_CARE` on Turnip (Droid-VM 0021,
  `DriverFact::DontCareStoreIsOneOfMetals`; 0024's per-class mask). Nothing to add. **On the rt add-on (what releases
  ship since v0.1.36) the same mapping, rt 0005, is off by default since 2026-11-28**: rt fixes a store as a rendering
  begins and begins a split pass's next rendering with `LOAD` (`render_encoder.rs` `interrupt`: memory barriers,
  attachment reads' feedback moves and shadow copies, copies of textures over buffers), so a `DONT_CARE` store lost the
  draws before each split on Turnip (read in the code as the cause of v0.1.40's garbage band in page transitions;
  `userland/metal/rt/README.md`, "DontCare stores and split passes"; the A/B is `oneios-dont-care=1`).
- Memoryless textures: `TRANSIENT_ATTACHMENT` usage and the `LAZILY_ALLOCATED` type first (`image_plan.rs`,
  `memory.rs` `candidates`); Turnip's darwin backend offers that type (`has_lazy_bos`, `TU_DARWIN_LAZY_BOS`), its memory
  made only where a pass renders in system memory. A pass that splits renders a memoryless color into a backing image
  (`attachment_stand_in.rs`; Droid-VM 0029 shares them). Nothing to add.
- Passes: one Vulkan render pass per Metal render encoder, split only where Metal's order needs it (the program's
  memory barriers, tile dispatches, attached reads, feedback, shape changes: `work_counts.rs` `instance_splits_*`);
  each split stores and loads every attachment. Consecutive encoders on the same attachments are not merged (Metal's
  own driver does not merge them either); merging a `Store` then `Load` pair with nothing between is a possible tiler
  win, not done: the new `RP` row (above) first says how often passes split on the phone.
- Barriers: Turnip folds a barrier's stages into three (CP, BV, BR; `tu_flush_for_stage` in `tu_cmd_buffer.cc`) and
  waits for idle whenever the source stage is not before the destination, with the cache flushes its access bits ask;
  between two passes (fragment or compute to the next pass's reads) that wait comes whatever the masks say, so a
  narrower stage mask saves little there (read in the code, not measured). The full-barrier switch (Droid-VM 0025) is a
  diagnostic and stays off.
- The GPU block size: 64 MiB (`BLOCK_BYTES`) on the legacy `624bab3` runtime. 16 MiB (`METAL2VULKAN_BLOCK_MIB`, Droid-VM 0019, from
  `/private/var/ngpu/debug/block-mib`) hung the render server's GPU context in 3 of 5 app open and close cycles (0 of 5
  at 64; NativeMetal `NativeAdrenoMetalPlugin.mm` `boundPooledBlocks`). On `metal2vulkan-rt` (`rt 0019` + `RtSwitches.inc`,
  2026-11-29), the default unit is 16 MiB with warm reserves in `backboardd` for zero-alloc frame latency, `SpringBoard`
  uses `METAL2VULKAN_BLOCK_MIB=8` and `METAL2VULKAN_FREE_RESERVE_MS=15000` (warm across interactive pauses, freed once
  idle 15 s), and other non-`backboardd` clients default to `METAL2VULKAN_BLOCK_MIB=4` and
  `METAL2VULKAN_FREE_RESERVE_MS=5000` (lazy/evictable reserves, empty texture blocks, and staging region, avoiding both
  `iconservicesagent`'s `InactiveHard 15 MB` jetsam kill and 2-second interactive reserve thrash). The `GM` row now says
  how much of the pooled bytes hold placements, empty reserves, and Turnip's `tuc` BO cache.
- Turnip's own knobs: the plug-in sets `TU_DEBUG=nocb` in every Metal process (concurrent binning off: BV ran ahead
  of BR and the two stopped waiting on each other inside a pass, int-261p, int-262, int-265), and `sysmem,nocb` with
  `sheng-fb-bgra=1`. In `metal2vulkan-rt`'s `RtSwitches.inc`, the default on 8-bit BGRA displays is `TU_DEBUG=nocb`
  (Turnip's autotuner selects GMEM or sysmem per pass with `turnip-gmem-mutable-swap.patch`; forcing `sysmem,nocb` left
  stale runs and garbled composited layers on Adreno 750; `oneios-sysmem=1` remains as an A/B override and
  `sheng-tu-debug=` overrides both). Must stay off in a normal boot:
  `TU_DEBUG=gmem`, `forcebin`, `nolrz`, `noubwc`, any `FD_MESA_DEBUG`,
  `IR3_SHADER_DEBUG` or `MESA_SHADER_CACHE_DISABLE`-style switch beyond what the plug-in sets, and `TU_DARWIN_BO_CACHE=0`.
  The base's Turnip build drops every `TU_`, `FD_MESA_`, `IR3_`, `NIR_` and `MESA_SHADER_` variable of the build host.

**The first boot after this add-on.** The translator's records (`v1/<build>/`) are keyed by the translator's source,
which did not change, so nothing is translated again. Turnip's `pipelineCacheUUID` is the build's `-Dtu-build-id`, a
hash of the Mesa revision and the source diff (`build-turnip-darwin.py`), and `turnip-idle-bo-cache.patch` changes the
diff (so does `turnip-submit-split.patch`, 2026-11-25: the add-on after it recompiles once more): every pipeline's driver record misses once, and Turnip compiles it again (NIR to ir3) at its first use. How long
that takes on the phone is not measured (no line times it); each app's first opening after the add-on pays for its own
pipelines, and later boots hit.

**The port to metal2vulkan-rt (2026-11-23, active):** [`userland/metal/rt/README.md`](../userland/metal/rt/README.md). Upstream rewrote the runtime
(`metal2vulkan-runtime` 0.2); the inventory of our 56 patches on it, the loader-free instance (rt patch 0001, run on
the laptop through ANV: 1000 of 1000 outputs right), Turnip as an Adreno 750 against rt's floor (above it with rt
patch 0002; no `VK_EXT_device_generated_commands`, so rt refuses Metal indirect command buffers there) and a census
of the guest's own metallibs. `METAL_RUNTIME=rt userland/metal/build.sh` builds the plug-in with the bridge rewritten on
rt (all 184 functions of NativeMetal's C ABI plus `nmb_encoder_memory_barrier` / `nmb_encoder_texture_barrier` for
intra-encoder compute/render barriers and `nmb_*_swizzle` texture creation entry points forwarding
`MTLTextureDescriptor.swizzle`, all 81 device
queries answered including `maxFramebufferStorageBits=512` and `supportsLossyCompression=false`, dynamic vertex stride
`MTLBufferLayoutStrideDynamic` (`u64::MAX` -> `None`), atomic `Indices::sampler_ids`, 1D zero-stride `replaceRegion`/
`getBytes`, and 3D color attachment `depth_plane` forwarded) and rt patches 0001-0021
(including `0009` 100 ms `vkWaitSemaphores` polling while GPU work is in flight so KGSL resets surface
`VK_ERROR_DEVICE_LOST`, `0010` porting OneiOS's large indexed constant blob fixes `0101`/`0102`, `0011` GPU compute
conversion for two-plane YCbCr/RGB IOSurface video textures with storage descriptors and conversion flags preserved on
views, `0012` Apple's extended-range forms over a buffer or a surface, `BGR10_XR`, `BGRA10_XR`, the two-plane
`RGB10A8_2P_XR10` and their `_sRGB` twins, decoded from Apple's bytes into an `RGBA16Float` image and encoded back by a
compute pass with `_sRGB` view updates, `0013` lowering `undef`/`poison` pointer operands in arena/blob/handle phis,
`0014` identity texture swizzle fast path, `0015` dynamic `StorageTextureFormat` compute variants plus admitting
`StorageTextureNumericType` under `IdentityDomains` for `cameracaptured`'s `rwppCornerResponseShort`, `0016`
`Type1D`/`Type1DArray` render pass attachments, `0017` keying `OverCopy`/`Overs`/`Batch` by conversion parameters
so parent and `_sRGB` views of a shared YCbCr/XR10 image do not alias stale pixels, `0018` on-demand
`word_bound_buffers` render pipeline variants for 4-byte-aligned buffer offsets below declared 8/16-byte alignment,
fixing the 62 live `v0.1.48` `backboardd` buffer-index-9 command buffer refusals, `0019` per-process pool footprint
(`METAL2VULKAN_BLOCK_MIB`, `METAL2VULKAN_FREE_RESERVE_MS`: lazy/evictable reserves, empty `Places` texture blocks, and
scaled/evictable `StagingRegion`), `0020` `RenderCommandEncoder::texture_barrier()` avoiding render-pass splits on
render-target-only barriers after buffer writes, and `0021` allowing non-default swizzles with `MTLTextureUsageUnknown`
and converted XR/YCbCr textures while preserving read usage on unknown-usage XR/YCbCr;
userland/metal/rt/README.md), in `out/metal-rt`; the 624bab3
build stays as fallback (docs/switches.md, "The Metal add-on"). `RtSwitches.inc` sets
`CAEnableIOSurfaceCompression=false` (plus `CAEnableFramebufferCompression=false` in `backboardd`) early in its
constructor before QuartzCore's `dispatch_once` `CADeviceUseCompression` check, sweeps all `CA_DISABLE_*COMPRESS*`/
`*LOSSY*` QuartzCore debug options (`LOSSY_TEXTURES`, `COMPRESSED_CG_IMAGES`, `FRAMEBUFFER_COMPRESSION`) via both
`setenv` and `CAGetDebugOptionEnvVariableName`/`CASetDebugOption`, sets `METAL2VULKAN_BLOCK_MIB=8` /
`METAL2VULKAN_FREE_RESERVE_MS=15000` for `SpringBoard` and `METAL2VULKAN_BLOCK_MIB=4` /
`METAL2VULKAN_FREE_RESERVE_MS=5000` for other non-`backboardd` clients, and bounds `backboardd`'s freed-BO cache to
`48 + 12 MiB` while `CommandPoolRow.inc` trims idle cached BOs every 30 s (30 s age) and reports `tuc` directly on
`GM` rows (splitting into two rows above `streamText`'s 63-char cap). `nmb_device_trim_memory` (`abi/device.rs`,
`abi/memory.rs`) honors `idle_ms` via per-slab `empty_since` timestamps so `watchIdleMemory()`'s 2 s timer does not
evict active between-frame slabs. Staged frontend
edits (`oneios-tool ios metal-stage-edit`) route `NBRenderEncoder::textureBarrier` and render-targets-only
`memoryBarrierWithScope:` to weak `nmb_encoder_texture_barrier`, keep `backboardd`'s `native-metal-encode` thread on
`QOS_CLASS_USER_INTERACTIVE` by default instead of fixed-priority `SCHED_RR` 54 (fixing XNU's 1 s fixed-priority spin
fail-safe; `/private/var/ngpu/debug/encode-priority` still opts in), forward `MTLTextureDescriptor.swizzle` to the weak `nmb_*_swizzle` entry
points, compute block-row lengths in `replaceRegion:`/`getBytes:` (fixing the 4× OOB read on 4×4 ASTC format 204
icons), retain `watchIdleMemory`'s dispatch timer statically under ARC, count two-plane YCbCr surfaces in `backboardd`
in use only from commit to completion, and since 2026-12-10 every surface its own GPU writes too (`oneios-surface-use=`,
`ONEIOS_SURFACE_USE`; "The surfaces the render server counts in use" above), implement `__waitUntilCompletedAsync:` for Swift async
waits, answer `iosurfaceReadOnlyTextureAlignmentBytes` as 16 (`iosurfaceTextureAlignmentBytes`), answer
`cameracaptured`'s `NBComputeEncoder globalTraceObjectID` / `NBFunction returnType`/`arguments` / `NBTexture
isCompressed`, honor `tQuietProblems` in `NBLOG`, skip `MH_MAGIC_64` Apple-GPU binary archives and `tile_*` kernels in
`PrimeShaders.h`, and key `PrimeShaders.h::buildId()` by Turnip's `-Dtu-build-id` (`OneiOSTurnipBuild.h`) rather than
the dylib's per-link `LC_UUID`.
`DisplayLinks.inc` matches AnimationKit's animation manager through its class hierarchy. For unclassified SpringBoard
display links it promotes valid interactive ranges (`min >= 20`, `30 <= preferred < 120`, `min < max`, `preferred <= max`) even when
the requested maximum is capped below 120 Hz, and legacy numeric requests from 40 through 119 fps. Idle 10..120/10
and 15..120/15 links, fixed low-rate ranges, and known non-manager targets keep their asked rates; other processes are untouched. This source
change needs a built plug-in and phone boot before it is considered verified.

Host-tested 2026-11-29 (`rt` lib
tests 225/225, bridge unit tests 4/4, `abi_smoke` 56/56 on Intel Vulkan with 80 MiB default -> 12 MiB client footprint,
`--cfg m2v_gpu` 50/50 pool/places/staging + 85/85 barrier/swizzle/over tests on Intel Iris Xe, `oneios-ios` 24 unit +
3 integration tests including pinned `NativeBridgeMetalFrontend.mm` verification); not yet booted on the phone.

Built with the toolchain of [building.md](building.md) section 9: Xcode's on macOS, the cross toolchain on Linux. The
same command on both; every link is against this guest's own iOS 27 stubs (`out/ios27-tbd`).

```sh
scripts/bg.sh metal userland/metal/build.sh      # stage, turnip, plugin, finish, addon (each also runs alone)
```

**What it builds**, all for `arm64e-apple-ios27.0`:

| Piece | Source | Notes |
|---|---|---|
| `libvulkan_freedreno.dylib` | `external/mesa-droidvm` cecc0e9 (Droid-VM/mesa, `droidvm`) + the 30 patches listed in Droid-VM-UniXNU `scripts/data/adreno-compiler-inputs.json` (`patches/mesa/`: `turnip-darwin-kmd`, `turnip-darwin-virtgpu`, ...), then this project's 17 patches (`userland/metal/`: `trace-turnip-init.patch`, `turnip-idle-bo-cache.patch`, `turnip-submit-split.patch`, `turnip-clear-unused-sp-xs-bases.patch`, `turnip-a8xx-no-fs-tex-prefetch.patch`, `turnip-a8xx-bindless-invalidate.patch`, `turnip-a830-double-pvtmem.patch` — Mesa `791d6d0f` QCTDD10982019 per-wave private memory doubling on `a8xx_gen1` / Adreno 830 only — `turnip-gmem-mutable-swap.patch` — including disabling `BLIT_EVENT_STORE_AND_CLEAR` on non-mutable swapped linear views — `turnip-darwin-lazy-mappable-and-ro.patch`, `turnip-descriptor-set-align.patch`, `turnip-dynamic-feedback-gmem.patch`, `turnip-a750-sysmem-clear-coherency.patch` — SYSMEM CCU flush before `tu7_emit_subpass_clear` and conditional `FD_CCU_CLEAN_BLIT_CACHE` at `tu6_sysmem_render_end` when `sysmem_blit_dirty` is set — and `turnip-a750-sysmem-prim-mode.patch` — dynamic `FLUSH_PER_OVERLAP` override on `TU_DRAW_STATE_PRIM_MODE_GMEM` for non-raster-order dynamic feedback/input-attachment draws on Adreno 750 — then `turnip-darwin-device-va-refresh.patch` and `turnip-darwin-live-va-diagnostic.patch` (emiliauh/OneiOS `fa97c5b76`), `turnip-darwin-virtgpu-large-bo.patch` — dwv BOs above 128 MiB made of pieces — and `turnip-heap-refusal-note.patch` — a refusal for the heap's size names its bound (section 2.3); and `ir3-cs-barrier-waves-refuse.patch` — a compute shader with a barrier and more waves than can run fails its pipeline, where upstream ir3 ended the process (zm70); appended to the staged list by `ios metal-stage-edit`, 48 patches total) | meson cross build, `-Dvulkan-drivers=freedreno -Dfreedreno-kmds=darwin`, release. Its 5633 weak flat-namespace imports are bound to the image itself (`macho-weak-self-binds.py`) |
| `libadreno_metal_bridge.a` | `external/metal2vulkan` 624bab3 + NativeMetal `bridge/patches` 0001-0024 (without 0020) + Droid-VM-UniXNU `patches/metal2vulkan` 0011-0038 + this project's `userland/metal/trace-metal-vulkan-init.patch`, `m2v-spare-command-pools.patch` and `m2v-idle-memory.patch` (appended to the bridge script's list by `ios metal-stage-edit`) + `userland/metal/patches/metal2vulkan/` 0101, 0102 and 0110 (staged as 9xxx and appended after those, the Adreno-generic shader-translation fixes of hakios-arm64e-dada and their switch, off without `oneios-m2v-shader-fix=1`; 0103 staged but in no list; `0104…NEEDS-REBASE` stays out, and the Mesa/nativemetal sets stay out as the wrong tree), behind `bridge/NativeMetalBridge.rs` | Rust 1.98.0, target `arm64e-apple-ios`, std built from `rust-src`, fat LTO. No `Cargo.lock` is pinned upstream: the crates are the newest that fit at build time |
| `NativeAdrenoMetal` | `external/NativeMetal` b0d6a07 (`NativeAdrenoMetalPlugin.mm`, `NativeBridgeMetalFrontend.mm`), `external/AdrenoPM4`, the bridge | The Rust objects' callback imports go through `RustPacBoundary.c`; their indirect branches through its trampolines (`rust-pac-rewrite.py`) |

The steps are the kernel base's own scripts (`build-turnip-darwin.py`, `build-adreno-metal-bridge.py`,
`build-adreno-metal-plugin.py`, `--target ios27`), run from a staged copy of its tree in `out/metal/root` with
`userland/metal/shim/` first in `PATH`: `xcrun`'s clang is `scripts/ios/ios-clang` (so the links go through `ios-ld`
and the stubs), `codesign` is `oneios-tool ios codesign` (over `ios sign`), `strip` and `nm` are the linker's siblings; on macOS every
other `xcrun` question, and any about another SDK (rustc's `--sdk macosx` for the crates' build scripts), goes to
Xcode's `xcrun`, and `SDKROOT` is left unset so those build scripts link for the Mac. The staged copies differ from
upstream in the lines `stage` prints: meson's build-machine compiler, ninja's job count, `-D_DARWIN_C_SOURCE` in Mesa's
cross `c_args`, `cpp_args` and `objc_args` (flex 2.6.10, on the build laptop since 2026-11, writes `#define
_POSIX_C_SOURCE 1` into each scanner it makes, and Darwin's `dlfcn.h` then hides the `Dl_info` that `ir3_lexer.c` gets from
`disk_cache.h`; macOS's flex 2.6.4 writes no such line, so the Mac never saw it; a file that sets no POSIX level of
its own is at Darwin's full level already, so the define changes nothing for it), a longer limit for the Rust build,
no `TurnipReplay.h` (it is recorded by a Mac-only host simulation; the plug-in includes it only when it
exists, so the prefix-replay diagnostic is absent), and, only when the compiler knows the warning (clang 23 on the
Linux PC, not Xcode 27.2's clang 21), `-Wno-error=unused-but-set-global`. Also not made:
`build/prime-list.txt` (the image's `.metallib` paths for shader priming; the plug-in primes nothing without it).
The script's probe daemon `adrenoprobed` is built beside the bundle (`out/metal/root/build/adreno-metal-plugin27/`)
and not placed.

**The bundle** (`out/userland/NativeAdrenoMetal.bundle`): `Info.plist` (`org.blu-sharky.NativeAdrenoMetal`, principal
class `NativeAdrenoMetalDevice`, MinimumOSVersion 27.0), `NativeAdrenoMetal`, `libvulkan_freedreno.dylib` (opened by
path by the plug-in), `oneios-target`. Both binaries are signed by `oneios-tool ios sign` (through the `codesign` shim);
`NativeAdrenoMetal.build.json` beside the bundle records the SDK, the stubs' cache, the source pins, sizes and CDHashes.

**Appended for backboardd and clients** (`stage`, after the address check): `drivers/brightness/BacklightMode.inc` (BLControl,
`docs/hardware.md` 7a), `userland/metal/DisplayWide.inc` (`oneios-display-wide=1`: sets `CA_FORCE_FP16_FRAMEBUFFER=1` and
writes `_ca_debug_options` + option offset for `RGhA` half-float framebuffers, logging `OneiOS display: half-float framebuffer asked (...)`),
`userland/metal/ScreenRecord.inc` (opt-in CPU scaler for screen recording, below), and `userland/metal/PrewarmSwitches.inc`
(opt-in boot arguments for pipeline prewarm and async archive compilation, below).

**Opt-in screen recording CPU scaler (`userland/metal/ScreenRecord.inc`, `oneios-screenrec=1`, default OFF; 2026-11-29).**
Ported from `YumikoHayamato/OneiOS` (`5da0d970`, `64cf85c3`, `d80d0198`) and generalized for both `24A446` and `24B156`.
When `replayd` creates a virtual clone display, `backboardd`'s `IOMFBDisplay::copy_surface` falls back to a GPU copy path
that fails on this guest (`failed to copy main layer`; `replayd` times out at `-5833`) because no `AppleM2Scaler*` IOKit
service exists. With `boot-args-add=oneios-screenrec=1` (default OFF on S24 Ultra; completely inert without the boot
argument), `ScreenRecord.inc` redirects `IOSurfaceAccelerator{Create,GetRunLoopSource,TransformSurface}` in `backboardd`
to a 4-band CPU scaler (`BGRA`/`RGhA` -> `BGRA`/`420v`/`420f`/`x420`/`xf20`, BT.709, 2×2 box filter on exact halving,
honouring shared events and asynchronous run-loop completions) and opens QuartzCore's `CA::ScalerUtil::get_io_service()`
gate only while a display has a `cloneMaster`. It includes `64cf85c3`'s arm64 `libdispatch` quiescent-counter check
(`(token & 3) == 2` already means done) and `d80d0198`'s per-600-copy timing breakdown (`waits`, `locks`, `copy`, and
copies/s per recording). The target's `CA::ScalerUtil::get_io_service()` token, value, and three `adrp`+`ldr`/`str`
verification pairs live in `userland/metal/hooks/iPhone18,2-{24A446,24B156}.json` (`"scaler"`) and are emitted as
`ONEIOS_CA_SCALER_*` defines by `oneios-tool ios metal-stage-edit`; on any target without `"scaler"` (or non-arm64e),
`ScreenRecord.inc` skips installation cleanly without patching `IOSurfaceAccelerator`. Host unit test:
`userland/metal/tests/screenrec-core-test.cc`. Phone proof lines (with `oneios-screenrec=1`):
`OneiOS screenrec: CPU scaler installed (...)`, `OneiOS screenrec: scaler path on (1 clone display)`,
`OneiOS screenrec: first copy ...`, and every 600 copies `OneiOS screenrec: N copies, ... of the average: waits W us, locks L us, copy C us; ...`.

**Opt-in render pipeline prewarm, opt-in async binary-archive compile, shader-cache proof line, and persistent client
cache fallback (`PrewarmSwitches.inc`, `tools/oneios-tool/crates/oneios-ios/src/metal.rs`; 2026-11-29).**
Ported onto `NativeMetal b0d6a07` and `metal2vulkan-rt` from `YumikoHayamato/OneiOS` (`5da0d970`, `6b8d8b4d`, `d80d0198`,
`72dc37cb`, `3d3e37f2`) plus `NoNameBuilder` `6f875ea6`:
- **Opt-in render pipeline prewarm (`oneios-prewarm=1`, default OFF; `oneios-prewarm-max=N`, default `1024`)**: in
  `backboardd`, caches compiled `MTLRenderPipelineState` objects by full descriptor key (`SOURCE@SPECIALIZED` via
  `NBFunction.sourceName` so specialized Core Animation functions like `VfxU10Xh` reconstruct cleanly via
  `newFunctionWithDescriptor:`), journals descriptors to `<cache>/prewarm2.log`, and 20 s after the first render pipeline
  replays them on a `QOS_CLASS_UTILITY` queue (pausing while the render server creates pipelines of its own, 4 ms spacing,
  compacting `prewarm2.log` past 1 MiB). Phone proof line (with `oneios-prewarm=1`):
  `native-metal: prewarm: N of M descriptors made in S ms (K refused, D already kept)`.
- **Opt-in async binary-archive compile (`oneios-prewarm-archive=1`, default OFF)**: in `backboardd`, answers
  `MTLPipelineOptionFailOnBinaryArchiveMiss` from kept states when present, or refuses as before and compiles a copy
  (with `binaryArchives = nil`) asynchronously on a serial `QOS_CLASS_UTILITY` queue (`oneios.prewarm.archive`), removing
  succeeded keys from the queued set so they are not double-counted against `ONEIOS_PREWARM_MAX`. Phone proof line (with
  `oneios-prewarm-archive=1`): `native-metal: archive asks (...): A asked, H answered from the kept states, M made in the background (F failed), ...`.
- **Always-on shader-cache proof line**: 60 s after `backboardd`'s first render pipeline (and again at the end of a boot
  prewarm pass), logs `native-metal: shader cache (<when>): F found, N not found, W written; kept by translator T, Turnip U`
  from `nmb_device_work_stats`, `nmb_runtime_build()`, and `OneiOSTurnipBuild.h` (`-Dtu-build-id`, persisted in
  `build/mesa-tu-ios27/oneios-tu-build-id.txt` and restored in `build.sh plugin()` across re-stages).
- **Always-on persistent client shader-cache fallback (`$HOME/Library/Caches/<app>/m2v`, escape hatch
  `oneios-client-cache=temp`)**: `clientDevice()` in `NativeAdrenoMetalPlugin.mm` tries `$HOME/Library/Caches/<folder>/m2v`
  before `confstr` cache/temp when the temp directory is emptied at boot (`/private/var/mobile/tmp/`, `/var/tmp/`, `/tmp/`)
  or empty/unwritable under a sandbox, leaving writable app-container temp directories untouched. Clients that open this
  persistent path report `oneios-gpu-text: <proc>[pid] cache Library/Caches/<folder>/m2v`.
- **Vulkan pipeline cache checkpoint**: the RT reaper also checkpoints small observed Vulkan cache
  growth after a size-scaled idle delay, so a guest process that exits without device teardown can
  reuse more of its driver cache next time. Unchanged or read-only caches do not schedule writes;
  driver keys, corruption fallback, and cache limits are unchanged. This is separate from the
  translator's shader cache. See [RT checkpoints](../userland/metal/rt/README.md#vulkan-pipeline-cache-checkpoints).
- **Non-arm64e `_MTLDevice` ABI size (`NoNameBuilder 6f875ea6`)**: `native_bridge_metal_open` accepts any non-null
  `_MTLDevice` class on non-`__arm64e__` builds as it already did on `__arm64e__`, unblocking iOS 16.5 (`20F66`,
  528-byte `_MTLDevice` vs iPadOS 17.7.11's 536 bytes) with zero effect on arm64e iOS 27.

All new prewarm/archive/screenrec switches stay OFF by default on S24 Ultra (`RtSwitches.inc` and `abi/device.rs` defaults
unchanged). Host-tested and cross-compiled on Linux for `METAL_RUNTIME=rt` (`24A446` and `24B156`); **not yet booted on a phone**.

**Wallpaper gallery slowdown & Astronomy (`AegirPoster`) / `WeatherPoster` fixes (2026-12-06, from `boot11` S24 Ultra
logs; awaiting host test verification & boot12 A/B phone boot):**
1. **Non-render sub-frame isolation in GPU level policy (`runtime/xnuhost/src/gpu3d_kgsl/policy.rs`, `gpu3d_kgsl.rs`):**
   In `boot11`, browsing the Add New Wallpaper gallery ran 207–573 short submits/10 s from poster/widget extensions
   (`PosterBoard`, `MercuryPosterExtension`, `WeatherPoster`, `AegirPoster`) alongside 10–15 ms `backboardd` frames.
   `Policy::frame_done()` averaged those sub-ms submits into `top_us`/`mid_us`/`gov_us` (pulling `top_us` down to
   `648–845 us`, 11–15× below `backboardd`'s real 9.65–9.96 ms) and incremented `easy`/`mid_easy`, tripping `Top ->
   Mid -> Governor` 4–9 times per 10 s; non-render submits bridging a `>= idle_us` render-server pause also poisoned
   `interval_us` to `229 ms`. `Frame` now carries `render: bool` (`cls == Class::Render`): non-render submits still
   escalate on misses and reset step-down progress when heavy, but never drag `top_us`/`mid_us`/`gov_us` downward or
   accumulate easy step-down frames, and `interval_us` ignores render gaps `>= idle_us`.
2. **Poster process GPU memory-footprint profile & 10 s Turnip BO-cache trim (`userland/metal/rt/RtSwitches.inc`,
   `userland/metal/CommandPoolRow.inc`):** In `boot11`, 6–9 concurrent `*Poster*` processes under the generic client
   profile drove host GPU blobs from `1,314 -> 2,583 MiB` (`1,834 MiB` wired IOKIT, `124 MiB` free RAM, 208 jetsam
   kills, `kernel_task` 176%, `PosterBoard` 208k faults, starving `AegirPoster` into a 10 s `0x8BADF00D` `scene-create`
   watchdog kill). `*Poster*` processes (`strstr(name, "Poster")`) now use `METAL2VULKAN_BLOCK_MIB=4`,
   `FREE_RESERVE_MS=500`, `IDLE_MS=200`, `IDLE_MAX_MIB=4`, `TU_DARWIN_BO_CACHE_MB=8`, `TU_DARWIN_BO_CACHE_SMALL_MB=4`
   (`overwrite=0`), and `CommandPoolRow.inc` trims idle Turnip BOs every 10 s (10 s idle age) for `*Poster*` processes
   while keeping the 60 s `GM` log cadence and 30 s trim for all other processes. (**S24 Ultra default change: requires
   boot12 A/B verification before any tagged release.**)
3. **`WeatherPoster` Metal RT patches (`userland/metal/rt/patches/0034-reflection-rate-map-data.patch`,
   `0035-texture-view-1d-and-ms-array-casts.patch`):** Reflect `constant metal::rasterization_rate_map_data &`
   parameters (`custom_mesh_vert` / `particle_quad_vert`) and allow `1D <-> 1DArray` and `2DMultisample <->
   2DMultisampleArray` texture view casts in `texture.rs::view_type_check`. (An observed `WeatherPoster`
   `particle_quad_frag` translator refusal on `air.sample_texture_cube.v4f16` remains documented for AIR bitcode
   inspection.)

**Safari / YouTube Music lag, Sandbox denial storm & GPU clock ping-pong fixes (2026-12-06, from `boot13` S24 Ultra
logs `out/boot13-ytmusic-{xnuhost,ioslog}.log`; host-tested only, awaiting boot14 A/B phone boot):**
1. **Guard Metal frontend tracing/journal syscalls (`userland/metal/trace-metal-surfaces.patch`):** In `boot13`,
   `NativeBridgeMetalFrontend.mm` called `threadCpuUs()` (`thread_info` Mach MIG RPC = `syscall-mig 254`),
   `threadIdLow()` (`pthread_threadid_np`), and `traceNote()` unconditionally on every `NBCommandBuffer` `init`,
   `commit`, `waitUntilCompleted` (x2), and `waitUntilScheduled` (x2) even though `tracePush()` discards all records
   when `traceWanted()` (`SHENG_DIAG` && `backboardd`) is false, and called `NBCost::now()` (`mach_thread_self` =
   `syscall-mach 27`, `thread_info`, `mach_port_deallocate`, `task_info`) unconditionally at the start of every
   `newRenderPipelineStateWithDescriptor:` even when `gJournalPath` is empty. In `com.apple.WebKit.GPU[433]` this
   caused **1,863 `syscall-mig 254` and 46 `syscall-mach 27` Sandbox denials** (plus 17 in `MapKit.SnapshotService`),
   driving `WebKit.GPU` to `24,452` `-47` (`mach_msg2_trap`) calls/30 s and `logd`/`oneios-oslog` to 17–18% CPU even at
   1 fps, while adding 4–6 dead syscalls per command buffer in every Metal client (`backboardd`, `MobileSafari`,
   `SpringBoard`). `threadCpuUs()`, `threadIdLow()`, and `traceNote()` now short-circuit on `!traceWanted()`, and
   `NBCost::now()` is skipped when `gJournalPath.empty()`.
2. **KGSL clock policy stale `gov_x16` & 1 Hz playback ping-pong (`runtime/xnuhost/src/gpu3d_kgsl/policy.rs`):** In
   `boot13`, Safari hit `up +10..11 down +10..11; missed at the governor's +7..8, over budget +7..12` during both active
   browsing (`[134412..134423]`) and 1 Hz YouTube Music playback (`[134434..134454]`). Two bugs drove this: (a) a stale
   low `gov_x16` (`x1.12 = 18/16`, measured on light warm-governor frames) fell below `mid_hw_x16` (`25/16`, 629 MHz),
   so `at_governor_from_mid()` clamped `scale == mid_r` (`1.0x`) and dropped 5–6 ms Safari frames from `Mid` to
   `Governor` (80 MHz) where they immediately missed without raising `gov_x16`; (b) across 1 Hz playback gaps
   (`1000 ms >= quiet_us`), `interval_us` stayed frozen at `9239 us` (from an earlier 120 Hz swipe), grading
   `WebKit.GPU`'s 13.9 ms 1 Hz follow-up draw against an 8.33 ms 120 Hz budget and bouncing `Mid -> Top -> Mid` every
   second. `at_governor_from_mid()` now floors `gov_r` at `DOWN_GUESS_X16`, Governor misses lift stale `gov_x16 < guess`
   to `guess`, genuine `>= quiet_us` idle gaps (without touch/anim hold) advance stale fast `interval_us` to `idle_us`
   (restoring 120 Hz immediately on touch/anim hold or the fast-frame snap), and brief `100..500 ms` stalls keep `Top`
   when already escalated with active miss backoff (`down_need > down_frames`).
3. **`WebKit.GPU` BO-cache & idle-window tuning (`userland/metal/rt/RtSwitches.inc`):** `boot13` showed `WebKit.GPU`
   holding `GM p 14/302M u 226M e 1/16M tuc 16M` (226 MiB actively placed, only 16 MiB idle pool) alongside 19 blobs in
   `16–32 MiB` and `made +68..89 gone +68..97` (`blobs made 100–126 @ 5.7–5.9 ms mean`), because Turnip's default
   `16+8 MiB` client BO cache could not cache `>16 MiB` long allocations or `>1` 16 MiB block across 1–2 s pauses.
   `RtSwitches.inc` now sets `WebKit.GPU` `FREE_RESERVE_MS=5000`, `IDLE_MS=3000`, `IDLE_MAX_MIB=48`,
   `TU_DARWIN_BO_CACHE_MB=32`, and `TU_DARWIN_BO_CACHE_SMALL_MB=8` (reclaimed after 30 s idle by
   `tu_darwin_bo_cache_trim_idle`). (**S24 Ultra default change: requires boot14 A/B verification before any tagged
   release.**)
4. **Hardware decoder & `WebKit.WebContent` faults verified from `boot13`:** `ONEIOS CODEC` registered cleanly
   (`H264, HEVC, VP9, AV1`), `WebKit.GPU[433]` opened it without sandbox denials (`'decs'` / `'dcap'`, 0 errors), and
   YouTube Music played audio-only Opus after detaching a 20 s `vp09` preview element before decoding frames (no video
   software-decode fallback). `WebKit.WebContent[442]`'s `38,794` `vm_fault`s (`fills 822`) reflect VM-compressor
   decompression and JS heap churn under `2,859 MiB` guest wired memory (`1,961 MiB` compressed, `95 MiB` free) plus
   host `task-trim=1`.

**Lasting debug tooling, off by default** (`stage`): `userland/metal/trace-turnip-init.patch` (into
`patches/mesa/` and the staged mesa-work tree, and appended to `adreno-compiler-inputs.json`),
`trace-metal-vulkan-init.patch` (into `patches/metal2vulkan/`), and `trace-metal-surfaces.patch` (into `patches/`,
applied to the staged frontend after the upstream replacements). Each only logs when its environment variable is
set (`ONEIOS_VK_INIT`, `ONEIOS_SURFACE_TRACE`), so a normal build is unchanged.

**The shared cache addresses.** Upstream's plug-in writes QuartzCore's options at fixed addresses of the iPad17,3
24A446 cache, relative to `CARenderServerStart`. They were re-found in this guest's cache
(`out/image/24A446/systemos.img`, cache UUID `77BC8C63-93DA-3E9B-BB9C-0BE2AF0C0E17`) and are recorded in
`userland/metal/hooks/iPhone18,2-24A446.json`; `stage` rewrites the staged `NativeAdrenoMetalPlugin.mm` from that file
and refuses to go on if the arm64e code holds an address the file does not name.

| What | iPad17,3 (upstream) | iPhone18,2 |
|---|---|---|
| `_CARenderServerStart` (the anchor) | `0x1846dce88` | `0x1846dce88` |
| `CA::WindowServer::IOMFBDisplay::framebuffer_pixel_format`; its `tbnz w8, #0` (word `0x37000608`) | `0x184461838`; `0x184461928` | the same |
| `debug_values[21]` (`CA_DISPLAY_EDR_HEADROOM`) | `0x1e7021014` | `0x1e7025014` |
| `debug_values[81]` (`CA_FP16_MIN_HEADROOM`) | `0x1e7021104` | `0x1e7025104` |
| `_ca_debug_options` (+128 force FP16, +156 EDR mirroring) | `0x1e702116c` | `0x1e702516c` |
| `CADeviceIsVirtualized::is_virtualized` | `0x1e701bdd9` | `0x1e701fdd9` |
| `CADeviceIsVirtualized::once` | `0x1e7020780` | `0x1e7024780` |
| the constant CFString of that query (a diagnostic note) | `0x1e9021680` | `0x1e9025680` |

**iOS 27.2.1 (24B156)** has its own hooks file, `userland/metal/hooks/iPhone18,2-24B156.json` (cache UUID
`78B55CFF-20F4-3A39-81AF-B6530B7E9789`, read 2026-11-25 from 24B156's SystemOS cryptex with `image apfs-copy`, then
`oneios-tool sym find`, `sym find --no-index` for the data symbols and `sym dis` of the three functions; no `ipsw`).
Everything moved, and two of QuartzCore's bool debug options got other numbers (300 options, 24A446 has 293), so the
hooks file also has `"options"`: `oneios-tool ios metal-stage-edit` rewrites every `_ca_debug_options + N` of the
plug-in with the build's N and puts the build's constants at the top of the staged plug-in as `#define`s
(`ONEIOS_CA_RENDER_SERVER_START`, `ONEIOS_CA_DEBUG_OPTIONS`, `ONEIOS_CA_OPTION_<NAME>`) for the OneiOS files appended
to it (`DisplayWide.inc` uses them; it has no address of its own any more). Built with
`ONEIOS_METAL_TARGET="iPhone18,2 24B156" userland/metal/build.sh` (output `out/userland-24B156`, or `METAL_OUT`).
Built and checked on the build laptop 2026-11-25 (the Turnip and plug-in checks PASS); **not run in a guest**.

| What | 24A446 (iPhone18,2) | 24B156 (iPhone18,2) |
|---|---|---|
| `_CARenderServerStart` (the anchor) | `0x1846dce88` | `0x1845ce544` |
| `framebuffer_pixel_format`; its `tbnz w8, #0` (word `0x37000608`) | `0x184461838`; `0x184461928` | `0x18434cff4`; `0x18434d0e4` |
| `debug_values[21]` (`CA_DISPLAY_EDR_HEADROOM`) | `0x1e7025014` | `0x1edf3e474` |
| `debug_values[81]` (`CA_FP16_MIN_HEADROOM`) | `0x1e7025104` | `0x1edf3e564` |
| `_ca_debug_options` (force FP16, EDR mirroring) | `0x1e702516c` (+128, +156) | `0x1edf3e5cc` (+129, +159) |
| `CADeviceIsVirtualized::is_virtualized` | `0x1e701fdd9` | `0x1edf390c1` |
| `CADeviceIsVirtualized::once` | `0x1e7024780` | `0x1edf3a908` |
| the constant CFString of that query | `0x1e9025680` | `0x1e2280290` |
| `CA::ScalerUtil::get_io_service` (`once`; `scaler_service`) | `0x1e7020ae0`; `0x1e7020ae8` | `0x1edf39ea0`; `0x1edf39ea8` |

QuartzCore's code is at the same addresses in both caches; its `__DATA_DIRTY` and the CFString are 0x4000 higher in
the iPhone's. Placed as upstream builds it, the plug-in would have written the headroom, the threshold, the option
byte and the once token 16 KiB below their places in backboardd. How they were found (with blacktop's `ipsw`
program, a reverse-engineering tool installed by hand from its releases: no script of this project needs it since
2026-11-21, when `scripts/fetch/get-ipsw-cli.sh` went; `oneios-tool image apfs-copy out/image/24A446/systemos.img
System/Library/Caches/com.apple.dyld out/ios27-cache` makes the cache's copy without a mount):

```sh
apfs-fuse -o ro out/image/24A446/systemos.img MNT       # the cache: MNT/root/System/Library/Caches/com.apple.dyld/
C=out/ios27-cache/dyld_shared_cache_arm64e              # (a copy of that folder; ipsw reads it much faster)
out/bin/ipsw dyld symaddr $C -i QuartzCore              # the cache has QuartzCore's local symbols:
#   0x1846dce88 _CARenderServerStart                     0x184461838 __ZN2CA12WindowServer12IOMFBDisplay24framebuffer_pixel_formatEv
#   0x184541f10 ___CADeviceIsVirtualized_block_invoke    0x1844eef00 __ZL10init_debugPv
#   0x1e7024fc0 __ZL12debug_values    0x1e702516c _ca_debug_options
#   0x1e701fdd9 __ZZ21CADeviceIsVirtualizedE14is_virtualized    0x1e7024780 __ZZ21CADeviceIsVirtualizedE4once
out/bin/ipsw dyld disass $C --vaddr 0x184461838          # framebuffer_pixel_format reads exactly these:
#   0x184461888 ldr s8, [0x1e7025000 + 0x104]     0x1844618c4 ldrb [.. + 0x1ec]    0x1844618d0 ldrb [.. + 0x208]
#   0x184461914 ldr x8, [0x1e7024000 + 0x780]     0x184461924 ldrb [0x1e701f000 + 0xdd9]
#   0x184461928 08 06 00 37  tbnz w8, #0, 0x1844619e8
out/bin/ipsw dyld disass $C --vaddr 0x184541f10          # adrp/add x0 = 0x1e9025680; strb w0, [0x1e701fdd9]
```

`debug_values[21]` is read by `CA::WindowServer::Display::edr_headroom` (0x18441f638, which that function calls):
`0x18441f660 ldr s0, [0x1e7025000 + 0x14]`. **RenderBox, WebGPU, ANGLE:** the frontend tells each a GPU
family by the caller's image path (`dladdr`), no address: all three images are in this cache under the paths the
code tests. The frontend's `quartzCoreCallers` diagnostic still holds offsets of the iOS 17 QuartzCore, as upstream
has it on the iPad; it only reads inside QuartzCore's image.

**Verified** (2026-11-11, SDK 26.5 headers, iOS 27 stubs): the bundle builds; `scripts/ios/macho-check.py` passes for
both binaries (every library has a stub of 24A446 and every bound import is exported by it; Turnip's 5633 weak
entrypoints are bound to itself); the image hook places the bundle and `owner-trust.json` lists both CDHashes
(sizes and hashes: `out/userland/NativeAdrenoMetal.build.json`).
**Built on the Mac** (2026-11-12, Xcode 27.2: SDK 27.2, Apple clang 21.0.0, ld-27106.1; Rust 1.98.0; stubs of
cache `77BC8C63`, 4723 stubs): `scripts/bg.sh metal userland/metal/build.sh`, 6 minutes 12 seconds with the Rust crates
already fetched (Turnip about 4 minutes, the bridge and the plug-in about 2). `macho-check.py` passes for both binaries
(259 of Turnip's 5892 imports bound to 24A446 stubs, 5633 weak ones bound to itself).

| File | Linux PC (2026-11-11, SDK 26.5, clang 23, ld64-956.6) | Mac (2026-11-12, SDK 27.2, Apple clang 21, Xcode's ld) |
|---|---|---|
| `NativeAdrenoMetal` | 19,091,344 bytes, CDHash `18535d2ab99e64fc2afa989e5000fc02c9e46f61` | 18,894,416 bytes, CDHash `efcefba302d65696438ff061c0a2c298aab86bff` |
| `libvulkan_freedreno.dylib` | 16,738,288 bytes, CDHash `23299678fa1606669218773f458e53c2583f3bc4` | 16,871,920 bytes, CDHash `2899d180e9da5beea0aa7220a12c4f2af39064d9` |

They differ because the compilers, the linkers and the SDK headers differ (the sources and the stubs are the same).
A set built from either lists its own two CDHashes in `owner-trust.json`; the plug-in of one set does not run
under the other's trust list. `ios-sign.py` is not a cause: it writes what Apple's codesign writes (Turnip's dylib
re-signed by both: the same bytes).

**Not verified:** anything at run time. No guest has loaded the bundle: until `0031-gpu-addon-mount.patch` no kernel
showed it to iOS (section 5.1), and that patch has compiled but not run. Whether dyld and AMFI of this guest accept the binaries, whether the
writes above have the effect they have on the iPad, and whether MetalCheck passes are all open.

### S25 Ultra 120 Hz frame-path work (2026-12-12, host-tested only, not phone-booted)

Five commits (3931f052..a545a065) and an audit the same day that kept, gated or removed each part. Nothing here has
been booted.

**What the logs before it show (zm188, zm189, runtime 0.1.71).** The guest already draws at 120 Hz. In the Camera
scene the frame rate is 120.0-120.2 for over 60 s: interval p50 8.4 ms, p95 14.7 ms, none over 50 ms; the render
server's CPU time (flush to its next submission) p50 5.2-6.3 ms, p95 10.5 ms; the GPU (submit to retired) p50 3.1-3.7
ms, p95 5.2 ms. In the UI the rate is 93-105 with p95 14.7-29 ms and slow frames of 130-470 ms, almost all in the
render server's CPU and wait time ("iOS thread released did not start for 13-53 ms" lines: 106 in zm188). The GPU uses
3-4 ms of the 8.33 ms budget and the display copy is confirmed a mean 1.9 ms after the send. So the limit is the
render server's CPU time and the vCPUs' scheduling, not the GPU nor the display copy; a claim of "118-120 fps in the
UI, 110-120 with heavy blurs" is a target, not a measurement.

| Part | Where | State after the audit | Expected effect |
|---|---|---|---|
| Row strips and the motion copy | `runtime/display/src/xhd/{pool,snapshot,mod}.rs` | Kept behind `display-strips` (the galaxy-s25-ultra row: 1; other hosts 0, the one-thread scan); `docs/switches.md` | about 1-2 ms less copy and lock hold, not more frames |
| Stats and wakes outside `pipe.lock()` | `runtime/display/src/xhd/run.rs` | Kept (all hosts; no change of order) | small |
| Direct copy into the buffer in motion frames | `runtime/display/src/xhd/{direct,run}.rs` | Removed: on `ESTALE` it posted a half-written buffer as whole damage, the reader waited for the poster's buffer, and it ran on every `display-present=ahb` host (the S24 Ultra's default) with no switch | - |
| Blob preparation on by default | `runtime/xnuhost/src/session/board.rs` | Kept (galaxy-s25-ultra only; `s26-gpu-blob-prep=0` off) | blobs are rare (3-4 in 10 s, under 1 ms): small |
| KGSL sysfs worker (`xh-gpu-sysfs`) | `runtime/xnuhost/src/gpu3d_kgsl.rs` | Kept, with a fix: a later probe replaced the record of a written `min_pwrlevel` floor (or with none dropped it), so the end could leave the mid level written or restore the mid level as One UI's; now the record and One UI's level are kept (test `a_later_probe_keeps_the_restore_of_a_written_floor`) | sysfs writes off the submit and input threads |
| Encoder-local `Used` | `userland/metal/rt/bridge/src/abi/command.rs` | Kept | small CPU |
| `RetireGate` as a `VecDeque` | `userland/metal/rt/bridge/src/abi/device.rs` | Kept (no capability flag changed) | small CPU |
| Segment-table cache | `runtime/xnuhost/src/display.rs` | Kept; it still compares every entry, so it saves the encoding, not the walk | about 0 |
| Native FP16 (rt 0070) | `oneios-native-fp16=1`, default 0 | Kept, opt-in | unmeasured |
| UI hold floor in `own_uclamp_active` | `runtime/xnuhost/src/cpu.rs` | Kept (acts only with `cpu-ui-hold-ms`, which only the galaxy-s25-ultra row sets, 250) | unproven; watch `thermal:` |
| `stall::HOLD_MS` 500 to 100 ms | `runtime/xnuhost/src/stall.rs` | Reverted to 500: the escape row (zm130-zm133) was chosen with 500, and a vCPU moved back to a core still busy stalls again | - |
| Pipeline-cache shared read (rt 0071) | rt | Kept (Turnip's cache locks itself) | about 0 |
| `MTLEvent` watch and asleep-gated wakes (rt 0072) | rt | Kept, with a fix: a shared event with no host listener or waiter is never watched, so its pending values grew by one a frame for good; an unwatched event now keeps the newest 64 (`UNWATCHED_PENDING`, test `unwatched_shared_event_keeps_a_bounded_backlog`) | fewer `psynch` traps (about 8 us each; cvwait 79k and cvsignal 64k a 30 s at baseline, about 4% of a core) |
| `EncodeThread` wakes | `tools/oneios-tool/crates/oneios-ios/src/metal.rs` | Kept only the conditional wakes (`workerWaiting`, `drainWaiters`); the batch of 256 and the removed flush at `endEncoding` are reverted (the worker would start an encoder later; the frontend is the S24 Ultra's too) | fewer `psynch` traps |
| Feedback-loop usage on linear images (rt 0073) | rt | Removed: it changed the default path on every device (FEEDBACK_LOOP and SAMPLED usage on every linear image, `attachment_reads` kept for in-place textures) to help an opt-in mode (`oneios-surface-in-place=2`) | - |
| Adreno 830 on the FENCE path (drm2kgsl 0007) | `runtime/xnuhost/drm2kgsl/patches/0007-*` | Reverted: the default is `WAITTIMESTAMP_CTXTID` on every GPU again (the FENCE path segfaulted userspace on the S25, 2.4c); `NCTX_NO_WAITTS=1` still forces FENCE for an A/B | - |
| Bounded `poll()` in `thread_sync` | `drm2kgsl/patches/0017-bounded-sync-file-poll.patch` (was a second `0014`) | Kept (only the FENCE path uses it) | teardown can no longer hang on a stuck fence |
| `ONEIOS_WALT_UCLAMP_MIN_UTIL` | `runtime/scripts/oneios_{switch,return}.sh` | Removed: nothing set it, and a `/proc/sys/walt` value written by the switch script is one more thing the way back has to restore | - |

**Wave 6, `oneios-dont-care=1` through secondary command buffers (not done).** Render passes split by `interrupt` were
2.4% (606 of 24902) and 4.8% (1018 of 21379) of backboardd's in zm188/zm189, and a DONT_CARE store in a Core Animation
frame is rare (stencil, MSAA). A store of 3-15 MB at about 60-77 GB/s is 0.05-0.25 ms of GPU time, in a frame whose
GPU part is 3-4 ms and is not the limit: about 0 frames a second, under 5% of GPU energy, against secondary command
buffers on every pass and the garbage band of 2026-11-28 back at risk. Not worth it now.

**Proof lines for an A/B boot (display-strips=1 against display-strips=0, the same scene):** `frame: 10 s` (interval
p95, over 20 ms), `display: 10 s ... copies confirmed after: mean, max`, the helper's `display-strips on` and its stats'
`N motion-bypass`, `thermal: 30 s` (clocks, SoC), `touch:`, and the rt switches line.

**Where the UI's slow frames come from (zm188/zm189, read 2026-12-12).** In xnuhost's `frame: 10 s` lines the slow
frames sit in "flush -> the next frame's first GPU submission" (the render server's CPU and its waits), never in the
GPU (p95 4-7 ms) or the display (helper answer under 3 ms):
- The 130-470 ms frames: 5 of the 7 largest (292, 343, 415, 457, 467 ms) came within 1 s of a camera stream's start
  (`camera: on: ...`, a camera opened or a lens switched), the render server not submitting meanwhile; the others with
  app and extension launches (zm188 71917: WidgetRenderer and the poster extension started, `rpc: ... max 801817 us`;
  the Camera's launch 72213-72300: 340767 faults a 30 s, the launching apps' `vm_fault` 20-36 us each against 4-8 in
  steady use, 132622 unmaps from 2651 shared-region flushes, 156 ms of TLB-lock waits).
- The 30 fps windows (zm188 71971-72202, zm189 73202-73407) are a camera preview's own rate (`frame interval`
  33.6 ms, GPU 3 ms), not slow frames.
- At 120 Hz (zm189 73427-73477: 120.0-120.2 fps, interval p95 14.7 ms, 0-3 frames over 20 ms a 10 s) the render
  server's CPU p95 is 10.5 ms of the 8.33 ms budget. backboardd then takes 102-107 % of a vCPU, 16-17 % of it in the
  kernel: 14.2 thousand traps a second (118 a frame, 1.08 ms of trap time a frame: `mach_msg2` 25 x 15 us,
  `psynch_cvwait` 24 x 7 us, `psynch_cvsignal` 21 x 8 us, `madvise` 9.5 x 3 us, `psynch_mutexwait`/`mutexdrop` 9 + 8 x
  8-9 us). Each trap's hand-off to the vCPU and back is `up` p50 5 us + `down` p50 6 us of it.
- vCPU stalls (`stall:` lines, 13-53 ms, a few a minute) are not the long hitches; see docs/booter.md 2.6f for what
  the moves off a core did and the change of 2026-12-12.

### Radeon AIR shader reuse and persistent cache

The Xclipse/Radeon Metal add-on shares live vertex and fragment stages within one Gallium context when the lowered input NIR is identical. Pipeline state such as blending stays separate. Destroying a pipeline drops its reference; the last owner deletes the driver stage. The radeonsi ACO cache is enabled and uses a build ID derived from the Mesa pin, patches, and iOS toolchain. The plug-in prefers Metal's per-process cache container, then Darwin's cache directory, then a process directory under HOME. An existing `MESA_SHADER_CACHE_DIR` wins. `MESA_SHADER_CACHE_DISABLE=true` disables persistence and `RWA_DISABLE_STAGE_CACHE=1` disables stage sharing; neither is set by default. No Qualcomm/Turnip defaults change.

Adapted from [obviouslyvoid’s shader-cache work](https://github.com/obviouslyvoid/obviouslydarwin/commit/f182d8bb9fb4026449cd43e4843bb80ba2e73d8d). The [fork’s cold/warm S25 FE comparison](https://github.com/obviouslyvoid/obviouslydarwin/commit/8ed74243d) measured 194 s vs 142 s to the first frame; that is not a OneiOS result or evidence of an FPS gain. The host regression verifies the reused fragment stage survives destroying one pipeline. For device validation, stage the rebuilt matching Radeon add-on, compare cold and warm boots at the same starting temperature, and check the cache-location line, first command buffer and first presented frame. No Samsung boot was run for this change.
