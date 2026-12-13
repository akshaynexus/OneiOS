# The Metal bridge on metal2vulkan-rt (port in progress)

The owner's decision of 2026-11-23: "We need to refactor our patches on top of the new upstream." The add-on moves
from metal2vulkan `624bab3` (2026-10-29) to the newest `development` of
[steelbrain/metal2vulkan](https://github.com/steelbrain/metal2vulkan), where the runtime was rewritten as
`metal2vulkan-runtime` 0.2 ("rt": one path for every device, no vendor identity, no environment gate). Our work is
carried as a new, smaller patch set on top. Since v0.1.38 `rt` is the release default (`scripts/release/release.sh`
builds `METAL_RUNTIME=rt` by default and refuses publishing legacy `624bab3` without `ONEIOS_ALLOW_LEGACY_METAL=1`);
the old add-on (624bab3, standalone `userland/metal/build.sh` with `METAL_RUNTIME` unset) stays as the fallback
(docs/switches.md, the add-on row).

Pin of this port: `development` **d8735b75** (2026-12-02). It includes upstream’s fixed
uniform-array range sizing, high-word carry for biased buffer offsets, and its general render
offset/push-delta fast path. Patch 0024 now carries only the word-bound shader variant integration
and its regression assertion; the generic offset code comes from upstream. Patch 0038, based on
[iDroid #374](https://github.com/tiann/iDroid/pull/374), preserves compressed texture sampling when
a Metal descriptor also supplies a render-target hint; an actual color attachment still fails
validation. This is a targeted upgrade, not a switch to iDroid’s newer runtime or GPU service.

**Build entry point:** `oneios-tool build guest metal-rt source|check|test` and
`oneios-tool build guest metal-rt ios --out OUT.a`. The full plug-in is `oneios-tool build guest metal`.
`userland/metal/rt/build.sh` is only a compatibility launcher for those Rust actions. Normal guest builds do
not run the test actions. `JOBS=N` or top-level `--jobs N` bounds compilation; Turnip and the iOS bridge split
one budget when built in parallel.

What is here:

| Path | What |
|---|---|
| `patches/NNNN-*.patch` | Our changes to rt, applied in name order to the pin (`git apply`); each starts with a one-line reason |
| `bridge/src/driver.rs` | The Vulkan driver opened with no loader (Turnip's dylib on iOS; ANV or lavapipe on Linux) |
| `bridge/src/indices.rs` | The texture and sampler indices rt asks the consumer to number (rt's "Set 1 and index grants") |
| `bridge/src/census.rs` | A library's census: every function's constants dictionary read, every kernel and the library's vertex/fragment pairs made into pipeline states (specialized, constants zero, when they declare any); with `--census-threads`, each kernel's whole and partial threadgroup pipelines at that size too |
| `bridge/src/bin/m2v-rt-check.rs` | A lasting tool for the build laptop: the floor check, one compute dispatch, the census |

## Large render constants (Flocon wallpapers)

Patch 0010 routes large indexed tables to the constant blob. In identity render stages, however,
the old backing was a shader-private array limited to 64 KiB. Flocon has tables around 192 KiB.
Patch 0036 uses one immutable Vulkan buffer per affected vertex or fragment stage and retains
it with the render pipeline until queued work retires. The shader checks offsets against the
padded buffer size; the buffer is uploaded at pipeline creation, not per draw or per invocation.
The 64 KiB private limit and existing compute behavior are unchanged. The separate render buffer
path is capped at 1 MiB per stage. No wallpaper or watchdog settings are changed.

`oneios-tool build guest metal-rt test` runs the runtime unit tests and the targeted translator
regression. The latter requires `llvm-as` and `spirv-val` and fails if they are missing.
It assembles Flocon-sized tables for both stages, verifies descriptor-free SPIR-V, and
round-trips the pipeline cache. The runtime test checks allocation sizes and padding.
On device, verify that Flocon compiles and draws through lock/wake before attributing any temperature or
frame-rate improvement to the change.

## Milestone 2: no Vulkan loader on iOS (done, tested on the laptop)

iOS has no Khronos loader. rt's `Instance::new` and `Instance::with_drivers` both load a loader
(`ash::Entry::load_from`), and `with_drivers` also needs `VK_LUNARG_direct_driver_loading`, which only a loader
offers. **Patch 0001** adds `Instance::from_driver(entry, extensions)`: the driver's own instance entry
(`vk_icdGetInstanceProcAddr`, else `vkGetInstanceProcAddr`) is the instance's entry, with no loader. Turnip's iOS
dylib exports both (`llvm-nm` of `out/userland/NativeAdrenoMetal.bundle/libvulkan_freedreno.dylib`); ANV exports
only the first. The bridge `dlopen`s the driver, calls `vk_icdNegotiateLoaderICDInterfaceVersion` (7) where the driver
exports it, and never closes the library.

**Patch 0002** makes `VK_KHR_surface` and `VK_KHR_swapchain` optional. Turnip for iOS is built with
`-Dplatforms=macos`, and `tu_wsi.h` defines `TU_USE_WSI_PLATFORM` only for Wayland, XCB, Xlib and display, so it lists
neither; rt never calls them (only a consumer's swapchain does), and our frontend presents through its own scanout.
Upstream's guards of the floor (the README table, `profiles/runtime-floor.json`, the error text) are updated in the
same patch.

Tested on the build laptop (2026-11-23), `m2v-rt-check` built with the pin + 0001 + 0002:

```
$ out/m2v-rt/target/release/m2v-rt-check /usr/lib/libvulkan_intel.so
driver /usr/lib/libvulkan_intel.so: entry vk_icdGetInstanceProcAddr
Intel(R) Iris(R) Xe Graphics (ADL GT2): above the floor
compute: 1000 of 1000 outputs right
```

and rt's unit tests: `cargo test -p metal2vulkan-runtime --lib`, 188 passed, 0 failed, 2 ignored (before the guards
were updated: the same 185 and the 3 guards failing).

## The Adreno 750 against rt's floor (Turnip over Mesa's noop DRM shim)

Turnip of `external/mesa-droidvm` cecc0e9 with every patch of `adreno-compiler-inputs.json`, built for Linux x86-64
(`-Dvulkan-drivers=freedreno -Dfreedreno-kmds=msm -Dtools=drm-shim`, in `out/m2v-rt/mesa`), run as an Adreno 750 by the
noop shim (`FD_CHIP_ID=0x43051401 LD_PRELOAD=.../libfreedreno_noop_drm_shim.so`). The answers come from Turnip's
own tables for the A750 (`fd_dev_info`), not from hardware; the memory types come from the msm kernel driver, not
the darwin one (below).

```
Turnip Adreno (TM) 750: above the floor
  float16 true storage_read_without_format true int64 atomics buffer true shared false float64 false
  maximal_reconvergence false subgroup_uniform_control_flow true texel_offset_operand true attachment_reads true feedback_loop true
  indirect command buffers (VK_EXT_device_generated_commands): no: refused (IndirectCommandsKind::Extension)
```

- Every required feature, limit (update-after-bind: 131,072 images, 24,000 samplers, ...), the queue family and the
  time domains pass (with patch 0002).
- **`VK_EXT_device_generated_commands`: Turnip does not have it, so rt refuses every Metal indirect command buffer**
  (`IndirectCommandsKind::Extension`). The old runtime ran them on a host step. Known gap; WebKit's WebGPU render
  bundles use them (Droid-VM 0038's notes); the system's own clients were not seen using them (not checked on the
  phone).
- Memory: Shared needs a host-visible, coherent and cached type. Turnip's darwin backend has it when the host's capset
  says `has_cached_coherent` (`tu_knl_darwin_virtgpu.cc`), and drm2kgsl answers 1
  (`external/virglrenderer/src/drm/drm2kgsl/drm2kgsl_renderer.c:3034`). Read from the source, not run.
- The compute dispatch runs through Turnip's compiler and submit (the shim executes nothing, so the outputs are
  zeros: "999 of 1000 outputs wrong" is the expected answer there).

## The census of the guest's own libraries (Turnip a750, noop shim)

`m2v-rt-check DRIVER --census out/m2v-rt/metallibs/*.metallib`, the 26 metallibs of 24A446's QuartzCore, CoreImage,
RenderBox, IconRendering, VectorKit and CoreUI (copied out of `os.img` with `oneios-tool image apfs-copy`; Apple files,
kept in `out/`):

| Library | Kernels | Vertex/fragment pairs | Time (x86, this laptop) |
|---|---|---|---|
| QuartzCore `default.metallib` (249 functions) | 38 ok, 3 failed, 13 tile functions not tried | 13 ok, 8 failed | 164 ms |
| CoreImage `default.metallib` | 60 ok | - | 71 ms |
| CoreImage `ci_ubershader.metallib` | 90 ok | - | 212 ms |
| VectorKit `default.metallib` | 3 ok | - | 2 ms |
| the `*_bin.metallib` and `archive.metallib` files | not libraries (binary archives: `Container(BadMagic)`) | | |

The failures:

- QuartzCore's 3 `variable_blur_*_compute` kernels: "unsupported: IdentityDomains (an encoder value the function reads
  as TextureLevels(...))": rt's identity domains do not lower a texture's level count read by the shader yet
  (`metal2vulkan/src/lower/select.rs`, `identity_refusal`). An upstream gap; to fix (a patch) or to wait for.
- `path_blit_vert_lp[fh]` + `path_blit_frag_lp[fh]`: "ColorAttachment { index: 2, metal: NilWithError }": the
  fragment function reads color 2 and the census gives one attachment. This is Droid-VM 0015's case (QuartzCore makes
  these pipelines for passes without that attachment); still needed, to port.
- 6 pairs "VertexAttribute { attribute: 0 }": the census gives no vertex descriptor to vertex functions with
  `[[stage_in]]`. The census's own limit, not a translator failure.

### At a threadgroup size (`--census-threads WxHxD`, Turnip a830)

`m2v-rt-check DRIVER --census LIB... --census-threads 1024x1x1` also asks each kernel's state for the pipelines of
that threadgroup size a dispatch runs (`ComputePipelineState::prepare_dispatch`): one whole threadgroup
(`Threadgroups`) and a partial one (`Threads` one short in x, the partial-threadgroups variant with its emulated SIMD
groups). The line `at WxHxD: N made, R refused by the driver, K with no pipeline of their own at that size` follows
each library, and each refusal is listed as `its whole|partial pipeline at WxHxD was not made`. A kernel whose
`[[stage_in]]` the consumer's helper fills is not made there (`prepare_dispatch`'s stage-bound refusal) and counts
as having no pipeline of its own. With `LD_PRELOAD=<build>/src/freedreno/drm-shim/libfreedreno_noop_drm_shim.so
FD_CHIP_ID=0x44050000` the driver is Turnip's Adreno 830 (0x44050001, the phone's KGSL id, is not in the shim's
table), so ir3's barrier rule (`ir3-cs-barrier-waves-refuse.patch`) refuses here what it refuses on the phone, with
its `MESA: error: Compute shader ...` line on stderr. 2026-12-11, the pinned Mesa with every OneiOS patch, a Linux
debug build: without `ir3-wave-uniform-branches.patch`, NRFV4, CMImaging and CMCapture at 1024x1x1 made all but
the partial pipelines of NRFV4's `MPPGainMapMax`, `MPPLogGainMapMinMax`, `MPPComponentMax` and CMImaging's
`fpdu_combineRows` (branch stack 36-37), and all at 512x1x1; with it, all 804 at 1024x1x1, 512x1x1, 256x1x1 and
32x32x1 (docs/gpu.md "zm72/zm73"). Such a debug build
also aborts in ir3's register allocation check on NRFV4's `createStackedTileKernel` ("ra validation fail: wrong
definition reaches source", a predicate register), which a release build does not run: not investigated.

The first-boot cost on the phone (every pipeline translated, lowered and compiled again, since rt's cache keys are
new) is not measured. On this laptop the census of the libraries above took 0.45 s; the phone's cores are slower and
the real clients make many more variants. To be measured with the bridge's self-test on the phone.

## Milestone 1: the inventory of our stack on 624bab3

The stack on 624bab3, as `userland/metal/build.sh` builds it today:

1. **NativeMetal's bridge** (`external/NativeMetal/bridge`, b0d6a07): `NativeMetalBridge.rs` (364 lines, the
   self-test) and `NativeMetalObjects.rs` (3,371 lines): 183 C functions (`NativeMetalBridge.h`,
   `NativeMetalObjects.h`) over the old runtime, called by the frontend `NativeBridgeMetalFrontend.mm` (5,460 lines)
   and the plug-in `NativeAdrenoMetalPlugin.mm`.
2. **NativeMetal's 24 patches** (`bridge/patches/0001..0024`).
3. **Droid-VM-UniXNU's 28 patches** (`patches/metal2vulkan/0011..0038`, 62d0b11), applied after NativeMetal's by its
   `scripts/build-adreno-metal-bridge.py`.
4. **OneiOS's** `userland/metal/patches/metal2vulkan/0101..0103` (staged as 9xxx; never applied: the base's script
   applies a fixed list) and `trace-metal-vulkan-init.patch` (applied by `ios metal-stage-edit`).
5. **`m2v-spare-command-pools.patch`** (branch `fix/gpu-blobs` 50873fe, not on `main`).

On the new tip (6462199fa), `git apply --check`: of the 56 patches, 4 apply (NativeMetal 0009, OneiOS 0101, 0102 and
0103's file but not its hunk: 0103 fails), the rest fail; 41 of them change a file that is gone.

Decisions: **upstream** (the new tip does it), **bridge** (the consumer's job in rt's design: the bridge does it),
**port** (still needed: a patch here), **drop** (old-runtime internals or diagnostics with no counterpart),
**check** (unknown: the census or a phone boot decides; ported only on evidence).

### NativeMetal bridge patches

| Patch | What it did | On rt | Becomes |
|---|---|---|---|
| 0001 optional-constant-output-members | SCCP: an unsupplied optional function constant's aggregate members undef alone | file exists, hunk fails | check |
| 0002 resource-wait-storage-dependencies | which resources a command buffer uses, for the frontend's waits | file gone | bridge (the bridge records what each command buffer binds) |
| 0003 cache-device-entry-point-priming | shader priming by device entry points | gone; rt's `pipeline_cache_dir` and stage entries | drop |
| 0004 fold-constant-global-field-loads | folds loads of constant globals' fields | gone | check |
| 0005 skip-draws-without-a-pipeline | a draw whose pipeline the driver refused binds nothing | gone | bridge (skip the draw, count it) |
| 0006 batch-barriers-and-key-hash-neutral-maps | old runtime's batch internals | gone | drop |
| 0007 optional-shader-cache-directory | a cache directory a sandboxed process may not write | `pipeline_cache_dir: Option`, a failed write is a miss | upstream |
| 0008 llvm-bitreverse | `llvm.bitreverse` | `metal2vulkan-air/src/intrinsics/llvm.rs` | upstream |
| 0009 patch-with-no-control-points | `[[patch(quad, 0)]]` | still applies; upstream still refuses 0 | **rt 0007** (applies as it was) |
| 0010 core-image-kernel-libraries | Core Image kernel libraries (file type 1) | `FunctionInfo` names them; the census parses CoreImage's | upstream |
| 0011 two-plane-shadow-as-memory-lies | a two-plane surface's shadow | gone; rt's `Surface`/`PlaneSpec` | bridge (over rt's surfaces) |
| 0012 srgb-extended-range-blend-rounded-model | extended-range sRGB blends (Astronomy wallpaper) | gone; rt has extended-range lowering | check |
| 0013 growing-memory-blocks | pooled blocks from 4 MiB | 16 MiB units, idle allocations freed after 250 ms, one reserve per class | upstream |
| 0014, 0015 in-place written textures | textures over surfaces and host pages written in place | gone / fails; rt's textures over imports read their memory's bytes | **port, not done**: rt makes a texture over imported host memory an optimal image of its own, copied in and back once a submission (every IOSurface); to measure on the phone first |
| 0016 refuse-rebinds | no call logs for rebinds | gone | drop |
| 0017 heap-texture-size-a-multiple-of-its-alignment | heap texture answers rounded to their alignment | heaps are the consumer's in rt | bridge (round the answer) |
| 0018 memory-census-bytes | live device memory by kind | rt's `Gauges` | upstream (the bridge maps `nmb_device_memory_counts`) |
| 0019 allocation-sites | call stacks of 4 MiB+ allocations | rt's `SiteAllocations` (8 sites) | drop (rt's sites instead) |
| 0020 | not applied | | drop |
| 0021 spare-image-blocks-and-room-keeper | spare dedicated image blocks, a room keeper thread | rt's texture blocks keep one empty, idle frees | upstream |
| 0022, 0024 stage trace, diagnostics switch | each command buffer's stages, the `sheng-diag` switch | gone | drop for now (the frontend's `nmb_stage_ring_read` answers no records; rt's `Metrics` instead) |
| 0023 quality-of-service-on-ios | rt threads at user-interactive on iOS | rt sets no QoS (4 threads per device, `device.rs` `spawn`) | **rt 0004** (`m2v-submit`, `m2v-complete` user-interactive; the rest user-initiated) |

### Droid-VM-UniXNU patches (62d0b11)

| Patch | What it did | On rt | Becomes |
|---|---|---|---|
| 0011 rotated-turns-on-the-2d-engine | rotated framebuffer textures through Turnip's 2D engine | rt has no rotated textures | check (the iPhone's framebuffer may not be rotated) |
| 0012 queue-global-priority | `METAL2VULKAN_QUEUE_PRIORITY` for the render server | rt takes no queue priority (README) | **rt 0006** (`DeviceOptions::queue_global_priority`; the bridge reads the plug-in's variable, retries at the default where the driver says `NOT_PERMITTED`) |
| 0013 trim-kept-memory | frees kept empty blocks on request | idle frees after 250 ms | upstream |
| 0014 quarter-turn-plane-row | a quarter-turned texture over a plane | no rotated textures | check (with 0011) |
| 0015 unattached-color-reads | `[[color(n)]]` with no attachment reads zero | census: still refused (`path_blit`) | **rt 0003** (also lets `color_inputs_attached` pass: upstream refuses on purpose, as macOS's Metal does; iOS's makes them). Census: QuartzCore's 2 `path_blit` pairs made |
| 0016 specialized-name-links | `specializedName` links | `LinkedFunction::with_specialized_name` | upstream |
| 0017 spares-within-the-address-space | spares held to 1/16 of the GPU VA | no spares | drop |
| 0018 specialized-linked-functions-closed | linked functions with constants | `LinkedFunction.constants` | check |
| 0019 pooled-block-size-from-the-environment | 16 MiB blocks | rt's unit is 16 MiB | upstream |
| 0020 hold-back-memory-under-pressure | no kept room under pressure | rt keeps one 16 MiB reserve per class | drop (bridge: nothing to hold back but its own pools) |
| 0021, 0023, 0024 Turnip DontCare stores | Metal's DontCare/MultisampleResolve stores as `DONT_CARE` (37 ms -> 9 ms a pass of 64 blended draws) | rt stores them (`pass.rs`: `STORE`) | **rt 0005** (`DeviceOptions::dont_care_stores`), **off by default since 2026-11-28**: not sound where rt splits a pass (below, "DontCare stores and split passes"); the A/B is the switch `oneios-dont-care=1` |
| 0022 trim-spare-command-pools | spare command pools trimmed | rt's reaper frees pools past the idle ones it keeps | upstream (per the other helper; to confirm by the GPU blob count on the phone) |
| 0025 full-barriers-switch | a diagnostic | | drop |
| 0026 copy-back-drops-carried-shadows | shadow copy-back | rt's own shadows | check |
| 0027 keep-room-cap | `METAL2VULKAN_KEEP_ROOM_MIB` | no keep-room | drop |
| 0028 placement-sites | a diagnostic | rt's `SiteAllocations` | drop |
| 0029 memoryless-backings-cover | memoryless backings shared | **rt does not build Memoryless textures** (`Gap::MemorylessTexture`) | bridge (memoryless as Private textures, shared per size and format) |
| 0030 idle-merge-scratch-spares | shadows' scratches freed when idle | rt's shadows | check |
| 0031 backing-cover-switch-and-pool-report | diagnostics | | drop |
| 0032..0035 resident uses, shared maps, encoder residency, wide pointers | backports of upstream's series (2026-11-03..05) | upstream since | upstream |
| 0036 words-indexed-from-one-address | psb word index from one address | `psb::split`-style code upstream (`lower/access`) | check |
| 0037 plain-cube-directions | cube directions skip Metal's tie handling where they may | rt's sampler lowering (`face::metal_ties`) | check |
| 0038 settled-gpu-writes-read-at-commit | ICB records read at commit | ICBs refused on Turnip (no DGC) | drop until ICBs run |

### OneiOS's own

| Patch | What it did | On rt | Becomes |
|---|---|---|---|
| 0101 large-indexed-constants-to-blob | large run-time-indexed constants read from the constant blob | applies | check (never applied before; ported only on a census or phone failure) |
| 0102 blob-constant-gep-pointers | GEP constants into the blob | applies | check (with 0101) |
| 0103 block-bytes-per-process | `M2V_BLOCK_MB` per process | rt's 16 MiB unit | drop |
| `trace-metal-vulkan-init.patch` | `ONEIOS_VK_INIT` lines of the instance's making | file gone | bridge (the bridge logs its own driver open and floor answer) |
| `m2v-spare-command-pools.patch` (fix/gpu-blobs) | spare pools follow recent use | see Droid-VM 0022 | upstream (to confirm on the phone: the plug-in's weak `m2v_command_pool_census` answers nothing on rt, so the CP row stays silent) |

### The other effort's fixes (`fix/m2v-update`, on 624bab3, not committed when this was written)

The owner, 2026-11-24: the two metal2vulkan efforts are one stack on rt; the 624bab3 add-on stays only as the fallback.

| Its change | On rt | Becomes |
|---|---|---|
| `m2v-idle-memory.patch`: the idle trim frees the old runtime's spare dedicated image blocks (`METAL2VULKAN_IDLE_SPARES`, boot word `oneios-idle-spares=0`) | rt keeps no spare image blocks: an idle allocation goes after 250 ms, one 16 MiB reserve per class (rt README, "Memory blocks and buffers") | unnecessary on rt (the switch does nothing there) |
| `turnip-idle-bo-cache.patch`: Turnip's freed-BO cache trimmed after 60 s idle (boot word `oneios-bo-cache-idle=0`) | Turnip is the same in both add-ons | shared: `userland/metal/build.sh stage` builds the same Mesa for both runtimes, so it reaches the rt add-on once it is on `main` |
| `turnip-submit-split.patch` (Droid-VM/UniXNU fb9fb47): a kernel submission ends only where a command buffer begins (the GPU hang at a render server's start), no switch | Turnip is the same in both add-ons | shared, as the row above |
| The frontend edit of NativeMetal 3c46b5e: a compute pipeline rebuilt with its unset constants zero keeps its function until the reflection is read (cameracaptured's crash), no switch | the frontend is the same in both add-ons (`ios metal-stage-edit` edits it with or without `--rt`) | shared |
| The GPU memory row (`CommandPoolRow.inc`'s `GM` line, weak `m2v_memory_census`) | rt has the figures in its gauges | the bridge answers `m2v_memory_census` from rt's gauges (`abi/device.rs`; words in its comment); `s` (spares) is 0 on rt |
| The render-pass split counters (the `RP` line) | rt counted no splits | **rt 0008**: `Metrics::render_pass_splits` and `render_pass_barrier_splits`; the bridge counts the render encoders |

### Vulkan pipeline cache checkpoints

The pinned runtime already stores validated, driver-specific pipeline cache blobs and writes on device
drop. An iOS guest process can exit without that drop. Previously, growth below the normal one-eighth
write threshold would stay unwritten indefinitely unless a later compilation made the blob large enough.
Patch 0037 lets the existing reaper save observed small growth once it is quiet, at least five seconds
later. The delay scales with the whole blob size (2 MiB/s budget for small-growth writes); substantial
growth follows the existing policy. Unchanged, read-only, or unavailable caches do not schedule writes.
This keeps the same cache directory, driver header, checksum, and atomic replacement. Drivers that do not
report Vulkan pipeline cache growth are unaffected. This does not enable a new driver disk cache.

The shutdown-loss case was highlighted by [iDroid #22](https://github.com/tiann/iDroid/pull/22);
OneiOS checkpoints in its existing guest Vulkan runtime rather than using iDroid's Android GPU-host
shutdown hook.

Its findings that hold for rt too: the pipeline cache and preprocess-pool commits do not matter on Turnip (no
`VK_EXT_device_generated_commands`, so rt refuses indirect command buffers there). The posters'
`OutOfMemory(Device)` it saw on the old runtime is to be checked on the phone with the rt add-on.

## Milestones 4 to 6

**4, our fixes, on rt** (`patches/`, each with its one-line reason at the top):

| Patch | Is | Test (build laptop, 2026-11-24) |
|---|---|---|
| 0001 instance-from-a-driver | the loader-free instance | ANV through it: compute, render and the IOSurface path right |
| 0002 presenting-is-optional | surface and swapchain optional | the floor's guards updated; rt unit tests |
| 0003 unattached-color-reads | Droid-VM 0015 | census: QuartzCore pairs 13 -> 15 of 21 (`path_blit_vert_lp[fh]`); the translator's tests of the touched areas: 224 passed, 3 failed before the tests were updated (the one that pinned the refusal now pins the zero read, the inputs encoding takes the new field, a tessellation test's spirv-val temp-file race passes alone); those 3 pass after |
| 0004 quality-of-service-on-apple | NativeMetal 0023 | builds for arm64e; not run (Linux sets nothing) |
| 0005 dont-care-stores | Droid-VM 0021, off by default (2026-11-28) | `tests::pass` checks both mappings |
| 0006 queue-global-priority | Droid-VM 0012 | ANV refuses high (`NOT_PERMITTED`): the bridge makes the device at the default; Turnip (noop shim) takes it |
| 0007 patch-with-no-control-points | NativeMetal 0009 | applies as it was |
| 0008 render-pass-split-counts | the other effort's RP counters | `abi_smoke`'s census check |
| 0009 complete-poll-device-lost | poll `vkWaitSemaphores` every 100 ms while GPU work is in flight so Turnip's `vk_device_check_status` detects KGSL GPU resets instead of hanging forever | rt unit tests (`build.sh test`) |
| 0010 adreno-large-constants-to-blob | port OneiOS 0101 + 0102: large indexed constant globals (>4 KiB) go to the constant blob and `blob_ptr` resolves constant pointer casts / GEPs | rt + translator unit tests (`build.sh test`) |
| 0011 ycbcr-two-plane-textures | GPU compute conversion of all 27 two-plane YCbCr/RGB formats (`YCBCR8_420_2P`, `_sRGB`, `RGB8_420_2P`, `RGB8_444_2P`, 10-bit unpacked/packed, 4:2:0/4:2:2/4:4:4) over IOSurface buffers into optimal `RGBA16Float` images on submission (`over::record_side`); keeps `SHADER_WRITE` on `stored_desc` so views get Set 1 binding 1 storage descriptors and updates conversion flags on `new_ycbcr_texture_view` | rt unit tests (`build.sh test`) + `abi_smoke` on Intel Vulkan (`YCBCR8_420_2P`, `RGB8_420_2P`, `YCBCR8_420_2P_sRGB`, YCbCr sRGB view GPU conversion) |
| 0012 xr-extended-range-textures | GPU compute decode/encode of Apple's extended-range forms (`BGR10_XR`, `BGRA10_XR`, two-plane `RGB10A8_2P_XR10`, `_sRGB` twins) over buffers/surfaces into optimal `RGBA16Float` images, with `new_xr_texture_view` updating `encoding.srgb` on views | rt unit tests (`xr::tests`) + `abi_smoke` on Intel Vulkan (`BGR10_XR` decode/encode, `BGRA10_XR` CPU bytes, `BGR10_XR` -> `_sRGB` view decode, `RGB10A8_2P_XR10` two-plane decode) |
| 0013 undef-poison-pointer-phis | Lower `undef`/`poison` pointer operands in arena, blob, and handle phis (ported from ios-on-switch-lmao `33168dc2` onto `89fb42079`, preserving null-word thread arenas) | `metal2vulkan` `lower::access` unit tests (3 passed) + rt unit tests |
| 0014 identity-texture-swizzle | Fast path in `with_border` and `reads_unswizzled` for default identity texture swizzle (Droid-VM/macOS-DroidVM `3d247c4`) | `metal2vulkan` `metal::texel_format` unit tests (8 passed) |
| 0015 compute-storage-texture-format-variants | Resolve `NeedsInput(StorageTextureFormat)` for compute imageblock-slice kernels (e.g. `cameracaptured` `rwppCornerResponseShort`) with formatless `Sint` default at pipeline creation and cached `Uint` variant selection at dispatch time, and admit `RuntimeFact::StorageTextureNumericType` in `lower::select::identity_unsourced()`, and accept it at the kernel interface only for valid kernel texture slots | rt (`interface_tests`) + `metal2vulkan` `lower::select` / `identity` unit tests |
| 0016 render-pass-1d-attachments | Allow `Type1D` / `Type1DArray` attachments in `texture.rs::attachment_view` (`TYPE_1D` / `TYPE_1D_ARRAY` image views), fixing `cameracaptured` `RenderPassKind::TextureType` | rt unit tests + `abi_smoke` 1D render target clear + readback |
| 0017 over-view-conversion-key | Key `OverCopy`/`Overs`/`Batch` by conversion parameters (`ycbcr.flags` and `xr.encoding`) rather than texture id / `VkImage` alone, so parent + `_sRGB` view uses of a shared YCbCr or XR10 image flush/re-decode instead of aliasing stale pixels | rt unit tests + `abi_smoke` `BGR10_XR` + `BGR10_XR_sRGB` view read in the same CB (`linear=0x3800`, `srgb=0x32d9`) |
| 0018 render-word-bound-buffers | On-demand `word_bound_buffers` render pipeline variants for 4-byte-aligned buffer offsets below declared 8/16-byte alignment (fixes the 62 live `v0.1.48` `backboardd` buffer-index-9 refusals); `draw_reaches`, `draw_aliases`, `ends_rendering`, and `overs_after` read the active variant's `draws` (`self.facts.variant.as_deref().unwrap_or(&state.inner.compiled).draws`) | rt unit tests + `abi_smoke` |
| 0019 client-memory-footprint | Process-wide pool footprint (`Footprint::parse`/`set`, read by `abi/device.rs` from `METAL2VULKAN_BLOCK_MIB` 1..=64 default 16 and `METAL2VULKAN_FREE_RESERVE_MS` default 0): when `> 0`, skips eager `stock()`/`ahead()`, frees last idle reserve after `FREE_RESERVE_MS` ms, returns the last empty `Places` texture block, scales `StagingRegion` to `block_len.min(16 MiB)` lazily on first copy, and frees idle staging regions via `Work::idle_region` | rt unit tests (`build.sh test`, 225/225) + `abi_smoke` on Intel Vulkan (80 MiB default -> 12 MiB with `BLOCK_MIB=4 FREE_RESERVE_MS=300`) + 50/50 `--cfg m2v_gpu` pool/places/staging tests |
| 0020 render-texture-barrier | `RenderCommandEncoder::texture_barrier()` (bridge export `nmb_encoder_texture_barrier`): clears shadowed attachments after draws and marks feedback barrier `owed` without calling `ordered()` / splitting the render pass on prior buffer writes | rt unit tests + `--cfg m2v_gpu` barrier split test + `oneios-ios` frontend tests |
| 0021 swizzle-unknown-usage-and-over | Non-default swizzle with `MTLTextureUsageUnknown` (`0`) takes `SHADER_READ \| PIXEL_FORMAT_VIEW` instead of failing `TextureSwizzleWithWrites`; converted XR/YCbCr textures keep identity swizzle on their internal storage write view and apply caller swizzle on sampled views, and unknown-usage XR/YCbCr textures receive read usage instead of write-only | rt unit tests (`swizzle_usage`) + 85/85 `--cfg m2v_gpu` swizzle/over/texture/barrier tests |
| 0022 optional-calibrated-timestamps-and-narrow-storage | Move `VK_EXT_calibrated_timestamps` to optional (enabled only when listed and both `TIME_DOMAINS` calibrate; monotonic completion-time span fallback when absent) and `storageBuffer16BitAccess`/`storageBuffer8BitAccess` to `OPTIONAL` (Adreno 610 / 6xx compatibility; Adreno 750/830 unchanged) | rt unit tests (`build.sh test`) |
| 0023 dynamic-feedback-loop-and-inpass-barrier | Probe and enable `VK_EXT_attachment_feedback_loop_dynamic_state` (`attachmentFeedbackLoopDynamicState`, omitting static `COLOR_ATTACHMENT_FEEDBACK_LOOP_EXT` on render pipelines and calling `vkCmdSetAttachmentFeedbackLoopEnableEXT` per draw so Turnip keeps GMEM on non-feedback passes) and `VK_KHR_dynamic_rendering_local_read` (`dynamicRenderingLocalRead`, emitting an in-renderpass `BY_REGION` feedback barrier instead of splitting dynamic rendering only for same-pixel reads — `[[color(n)]]` `draws.fetched` or `draws.own_pixel` — when `found.reads && self.owed && !self.wrote && !found.cross_pixel_reads`, splitting via `self.ordered()?` on cross-pixel texture feedback reads and updating `ends_rendering`) | rt unit tests (`build.sh test`: 232/232) + Turnip A750 noop shim (`feedback_loop_dynamic true dynamic_rendering_local_read true`) + Intel Vulkan `abi_smoke` (57/57) + `--cfg m2v_gpu` draw/fetch/held_loop_reads/texture_barrier/visibility tests (61/61); initial `0023` **phone-booted on S24 Ultra (24B156, 2026-12-02):** `backboardd` barrier splits `+28437` -> `+0`, `iconservicesagent` `+361` -> `+0`, `backboardd` GPU frame time `16.0-16.6 ms` -> `4.3-6.3 ms` mean (`83.5% < 8 ms`); `cross_pixel_reads` guard **host-tested only, not yet phone-booted** |
| 0024 local-vertex-offset-update | Port upstream `steelbrain/metal2vulkan` PR #23 (`9826aa708b`): reuse retained buffer borrows for offset-only vertex/fragment buffer binds (`dirty_offsets`), patch changed push words and vertex offsets locally via `OffsetLayout` (including `0018`'s `facts.variant` word-bound variants), and submit minimal word-aligned push-constant deltas via `Building::push_draw` | rt unit tests (`build.sh test`: 230/230, including `offset_tests` and `draws_push_only_words_between_the_first_and_last_change`) + Intel Vulkan `abi_smoke` (57/57) + `--cfg m2v_gpu` `draws_from_the_same_buffers_with_new_offsets`; **phone-booted on S24 Ultra (24B156, 2026-12-02)** with `0023` |
| 0025 pre-feedback-layout-and-deferred-over-after | Eliminate the remaining non-barrier render-pass splits (`backboardd` `+1564/1966` enc, `iconservicesagent` `+588/1187` enc after `0023+0024`): (1) when both `feedback_loop_dynamic` and `dynamic_rendering_local_read` are active, looped `RenderTarget`-only textures use `ATTACHMENT_FEEDBACK_LOOP_OPTIMAL_EXT` as their home layout (zero start/home barriers), and unique looped single-subresource colour attachments with `SHADER_READ_ONLY_OPTIMAL` or `GENERAL` home (XR10 display IOSurfaces, `MTLTextureUsageUnknown`) pre-transition directly to `ATTACHMENT_FEEDBACK_LOOP_OPTIMAL_EXT` in `begin()` and back in `end()`, routing `clear_owed` through `feedback_barrier_plan` (in-pass `BY_REGION` for same-pixel `[[color(n)]]` / `own_pixel` reads, `self.ordered()?` split for cross-pixel texture feedback reads; Turnip keeps GMEM on non-feedback passes via dynamic aspect mask `0`); (2) defer `building.overs_after(pass_overs, false)` from `begin()` to `end()` after `vkCmdEndRendering` so in-flight over-buffer render attachments do not force `overs_ahead() == true` or trigger mid-pass `reads_unbound` copy-back splits | rt unit tests (`build.sh test`: 237/237) + Intel Vulkan `abi_smoke` + `--cfg m2v_gpu` (0 splits on all `[[color(n)]]` `tests::fetch` passes) + Turnip A750 noop shim; initial `0025` **phone-booted on S24 Ultra (24B156, 2026-12-02):** `backboardd` (`10,773` enc) and `SpringBoard` (`65` enc) hit **0 render-pass splits and 0 barrier splits** across the entire boot; normal Home Screen `backboardd` GPU dropped to `2.9–3.1 ms` p50 / `3.7–4.2 ms` p95 (`3.48 ms` GPU time at top clock during sustained swipes); `single_subresource` guard for `SHADER_READ_ONLY_OPTIMAL` **host-tested only, not yet phone-booted** |
| 0026 configurable-pool-idle-age | Add configurable `Footprint::idle_age_nanos` (`Footprint::parse_with_idle`, `next_due_with_idle`, wired from `METAL2VULKAN_IDLE_MS` clamped `50..=60000` ms when nonzero; default keeps `IDLE_AGE_NANOS = 250 ms`) so surplus and long (`> block_len`) GPU allocations (e.g. `backboardd`'s 32–40 MiB Liquid Glass targets and `WidgetRenderer_`'s 8–16 MiB textures) stay warm past 250 ms during animations instead of churning `vkFreeMemory -> udmabuf/KGSL map` every 250 ms (`149–211` blobs/10 s in Batch 4). `RtSwitches.inc` sets `METAL2VULKAN_IDLE_MS=5000` (with opt-in `oneios-bb-idle-ms=`) and raises `backboardd` `TU_DARWIN_BO_CACHE_MB` from `48/12` to `96/16` (`turnip-idle-bo-cache.patch` still trims after 30 s idle), `SpringBoard` `METAL2VULKAN_IDLE_MS=15000`, `WidgetRenderer*` `4 MiB / 5000 ms / 5000 ms`, `iconservicesagent` `2 MiB / 300 ms / 100 ms` + `TU_DARWIN_BO_CACHE_MB=4/2`, and other daemons `4 MiB / 1000 ms` with default 250 ms idle age | rt unit tests (`build.sh test`, `tests::footprint`) + Intel Vulkan `abi_smoke`; initial `0026` **phone-booted on S24 Ultra (24B156, 2026-12-02, Batch 5):** `blobs made` during sustained swipes dropped from `149–211` -> **`11`** (`mean 571 us`); `iconservicesagent` / daemon `RtSwitches.inc` split **phone-booted in Batch 7** (`tuc 0M`, exposing the 28 MiB set-1 pool BO fixed by `0027`) |
| 0027 compact-descriptor-pool | Compact set-1 bindless descriptor arrays (`floor.rs` + compiler `pipeline/link.rs` `IDENTITY_TEXTURES` / `IDENTITY_SAMPLERS`) from `65_536` textures / `65_536` level elements / `4_000` samplers / `4_000` sampler variants (~24.4–28 MiB Turnip BO per Metal process at `vkCreateDevice`) to `16_384` textures / `4_096` level elements / `2_560` samplers (covering `maxArgumentBufferSamplerCount = 2048` + constexpr samplers) / `1_024` sampler variants (~5.4 MiB Turnip BO, saving ~19–22 MiB per Metal client so `iconservicesagent` fits under its 15 MiB `InactiveHard` jetsam limit). Bumps `SEMANTICS_VERSION` (`2308 -> 2309`) to invalidate cached SPIR-V handle masks and updates `README.md`, `runtime-floor.json`, and floor/arrays/identity tests | rt unit tests (`build.sh test`: 232/232) + compiler `engine_identity` tests (63/63) + bridge unit tests (7/7) + Intel Vulkan `abi_smoke` (57/57) + `--cfg m2v_gpu` (69/69); **phone-booted on S24 Ultra (24B156, 2026-12-02, Batch 8):** `iconservicesagent` dropped from `<32 1` (28 MiB, 3× jetsam kills in 30 s) to `<32 0, <8 1`, ran 258 s continuously (`drawn 7, zero 0, flat 0`) with 0 crash loops |
| 0028 feedback-cross-pixel-and-unslotted-ordering | Close the two remaining `metal2vulkan-rt` vs legacy `624bab3` dynamic-feedback ordering gaps in `render_encoder.rs`: (1) track `cross_pixel_owed: bool` (set unconditionally after every draw so consecutive cross-pixel Liquid Glass feedback draws also flush CCU, cleared only on full global splits `ordered`, `feedback_moves`, `execution_counts`, never in in-pass `BY_REGION` `feedback_in_pass_barrier`) so cross-pixel sampled attachment reads on `0025` pre-moved attachments always emit a full render-pass split (`feedback_barrier_owed`) after prior draws even without an explicit `textureBarrier` or after an intervening `[[color(0)]]` draw; (2) track `Declarations::attachment_read` for colour attachments declared via `useResource:`/`useHeap:` so `reads_unbound` / ICB (`commands`) draws enable dynamic attachment feedback loop (`VK_IMAGE_ASPECT_COLOR_BIT`, disabling Turnip GMEM so idle autotuner transitions cannot corrupt argument-buffer reads) and pay owed cross-pixel splits while keeping `Declarations::held` (`Metric::UnslottedAttachmentReads`) and `TARGET_WALKS == 0` unchanged | rt unit tests (`build.sh test`: 237/237, including `feedback_barrier_owed_triggers_split_for_cross_pixel_and_unslotted_reads`) + compiler `engine_identity` (63/63) + bridge unit tests (9/9) + Intel Vulkan `m2v-rt-check` & `abi_smoke` (0 failed); initial `0028` **phone-booted in Batch 9b**; unconditional `cross_pixel_owed = true` **host-tested only, not yet phone-booted** |
| 0029 protect-active-pass-attachments-from-over-copy | Fix the `0025` deferred-`overs_after` + `over.rs` active-attachment overwrite & layout-corruption bug exposed in Batch 9b ("more glitchy between screen updates"): (1) add `Overs::before_skipping()` and `Building::overs_owed_skipping()` so `render_encoder.rs::draw_reaches` skips active open-pass attachment/resolve `vk::Image`s in `uses()` and `backs()` *before* mutating `buffer_stale`, `image_stale`, `ahead`, or `backed` — preventing an in-pass `writes_unbound` draw followed by a feedback/`useResource` draw from running `over::record_side` mid-pass (which overwrote the live render target with stale pre-frame IOSurface bytes and left it in `copy.home` instead of `t.layout`) and preventing a `reads_unbound` draw inside a re-opened pass from falsely clearing `buffer_stale` / recording an unexecuted copy-back; (2) in `over.rs::Overs::after`, clear `image_stale = false` whenever a `copied_shared` texture is marked written (`mark_texture_written`, keeping `!(buffer_stale && image_stale)` across `unbound` writes too) so Pass 2 in the same command buffer does not overwrite Pass 1's rendered IOSurface via `copies.into` | rt unit tests (`build.sh test`: 237/237, including `over::tests::writing_a_copied_texture_clears_image_stale_set_by_prior_unbound_draw` and `over::tests::before_skipping_preserves_active_attachment_state_while_copying_others`) + Intel Vulkan `--cfg m2v_gpu` (78/78 draw/fetch/held_loop_reads/lost_writes/texture_barrier/visibility/arrays/over); initial `0029` **phone-booted in Batch 10b** (`backboardd` GPU mean `7.66 ms` -> `3.30 ms`, `2.79 ms` at top clock, `2/890` over budget); `before_skipping` state-preservation refinement **host-tested only, not yet phone-booted** |
| 0030 rasterization-order-attachment-access | Probe and optionally enable `VK_EXT_rasterization_order_attachment_access` (`rasterizationOrderColorAttachmentAccess`, kept out of `shader_enables()` so the translator's `DeviceProfile` and shader cache stay unchanged) in `floor.rs` and `device.rs`, and set `VK_PIPELINE_COLOR_BLEND_STATE_CREATE_RASTERIZATION_ORDER_ATTACHMENT_ACCESS_BIT_EXT` in `render.rs` on render pipelines with color attachments whose fragment shader fetches `[[color(n)]]` (`!draws.fetched.is_empty()`). Paired with `userland/metal/turnip-a750-sysmem-prim-mode.patch` (`FLUSH_PER_OVERLAP` on Adreno 750 dynamic feedback / input-attachment draws on non-raster-order pipelines) | rt unit tests (`build.sh test`: 238/238) + `--cfg m2v_gpu`; **phone-booted in Batch 11** |
| 0031 schedule-after-vk-queue-submit | Fire `cb.scheduled()` and `addScheduledHandler:` strictly **after `vkQueueSubmit2` returns `Ok(())`** for ALL non-error command buffers (not only `pending.gpu.presents()`): stops `submit.rs::hold()` and `stage()` from firing `didSchedule` before submission or while held for room (which caused 71–106 premature `RESOURCE_FLUSH` calls/10 s snapshotting Frame N-1's `gSubmittedOrder`), defers empty CBs joined to an open group until `submit()`, and calls `self.send()` in `CommandBuffer::wait_until_scheduled()` when off the completion thread so waiting on a held CB flushes its submission immediately | rt unit tests (`build.sh test`: 238/238) + `--cfg m2v_gpu` `every_device_runs_scheduled_handlers_only_after_vk_queue_submit`; **phone-booted in Batch 12** (`retired -> flush` dropped `5.2–8.4 ms` -> `0.3 ms`; idle/10 fps hit `0` no-GPU flushes) |
| 0032 a8unorm-fetch-no-double-swizzle | Skip `alpha_in_red()` in `metal2vulkan/src/lower/fragment/color.rs::value()` when `[[color(n)]]` is lowered through Set 1 `texture_fetches` (whose `A8Unorm` image view already carries component swizzle `(0, 0, 0, R)` — applying `alpha_in_red` a second time extracted `.r` (`0.0`) into `.a` and collapsed every `A8Unorm` fetch to `(0, 0, 0, 0)`). Bumps `SEMANTICS_VERSION` (`2309 -> 2310`) so cached `A8Unorm` fetch shaders recompile | compiler `alpha_in_red` (3/3) + `engine_identity` (63/63) + rt unit tests (`build.sh test`: 238/238); **phone-booted in Batch 12** |
| 0033 footprint-surplus-idle-cap | Add per-class surplus-idle byte cap (`Footprint::idle_max_bytes`, `Footprint::parse_full(block_mib, free_reserve_ms, idle_ms, idle_max_mib)`, `next_due_with_idle_and_cap`, `State::aging_surplus_bytes`, wired in `abi/device.rs` from `METAL2VULKAN_IDLE_MAX_MIB` 0..=2048 MiB, 0 = unlimited). When surplus idle bytes exceed `idle_max_bytes`, `Pool::rule()` frees the oldest surplus idle allocation immediately (once its GPU `Wait` retires) instead of waiting `idle_age_nanos` — curbing Batch 12's `backboardd` `35–37` idle blocks (`550–580 MiB`) and `WidgetRenderer`/`WebKit.GPU` idle spikes. `RtSwitches.inc` sets `backboardd` `2000 ms / 96 MiB` (boot-arg `oneios-bb-idle-max-mib=`), `WebKit.GPU` `16 MiB / 5000 ms / 3000 ms / 48 MiB` + `32/8 MiB` BO cache (updated 2026-12-06 from boot13), `MobileSafari` `4 / 2000 / 2000 / 16`, `SpringBoard` `8 / 15000 / 15000 / 32`, `WidgetRenderer*` `4 / 5000 / 5000 / 16`, `iconservicesagent` `2 / 300 / 100 / 4`, `*Poster*` `4 / 500 / 200 / 4` + `8/4 MiB` BO cache, and default daemons `4 / 1000 / (250 ms) / 16` | rt unit tests (`build.sh test`: 238/238, including `the_surplus_idle_cap_parses_clamps_and_evicts_excess_immediately`) + bridge unit tests (9/9) + Intel Vulkan `m2v-rt-check --selftest`, `abi_smoke` (0 failed), and `--cfg m2v_gpu` (10/10); **host-tested only, not yet phone-booted** |
| 0034 reflection-rate-map-data | Handle `constant metal::rasterization_rate_map_data &` in `reflection/derive.rs` (`size_align` and `pointee`), whose AIR metadata omits `air.arg_type_size` and `air.arg_type_align_size`, reflecting it as a read-only constant buffer binding (`DataType::None`, alignment 4, size 0) instead of refusing the entire pipeline reflection (`WeatherPoster` `custom_mesh_vert` / `particle_quad_vert` on boot11) | `reflection_accepts_rasterization_rate_map_data_buffer` unit test (awaiting host test run and boot12 verification) |
| 0035 texture-view-1d-and-ms-array-casts | Extract `view_type_check` in `texture.rs` and allow `Type1D <-> Type1DArray` and `Type2DMultisample <-> Type2DMultisampleArray` texture view casts (plus `Type2DMultisampleArray` slice subranges and `slice_count == 1` checks for `Type1D`/`Type2DMultisample`), fixing `WeatherPoster` `a texture view that changes TextureType is not built` refusals on boot11 | `texture_view_type_casts_allow_1d_and_multisample_array_pairs` unit test (awaiting host test run and boot12 verification) |

0044 to 0067 were 0036 to 0059 on the `s25u-camera-120fps` branch until its merge with `main` of 2026-12-12, whose
own 0036 to 0039 and 0043 (described at the top of this file) came first on the new pin `d8735b75`: each was rebuilt on that pin and renumbered by
8 (0036 -> 0044, ..., 0054 -> 0062, 0058 -> 0066, 0059 -> 0067); only the patch numbers in their comments changed.
The branch's 0060 fast-lane, made after that merge on the old pin, came in with the merge of `s25u-appstore-ipa` as 0068
and did not apply there (conflicts in `buffer.rs`, `complete.rs`, `device.rs`, `submit.rs`, each beside a renumbered
comment); it is rebuilt on 0001 to 0067 with the same code, its own comments renumbered (0060 -> 0068, 0046 -> 0054,
0054 -> 0062, 0055 -> 0063, 0057 -> 0065, 0058 -> 0066), and the series applies whole with plain `git apply` again.
Commit messages and boot notes before the merge (zm1 to zm163) cite the old numbers.

| 0044 absent-texture-in-heap-merge | A `[[texture(n)]]` parameter a function constant removed, merged by a `phi` or `select` with an argument buffer's texture, is the heap's null handle (element 0) instead of a static candidate: `memory::handles::heap_roots` admits a removed single texture parameter beside `Dynamic` (`absent_texture`), `HeapGroups::link` takes it as null, a heap `select` operand takes `NULL_HANDLE` (`access::handle::merge_operand`), and a heap phi's incoming copy stores `NULL_HANDLE`, never the static `ABSENT_HANDLE` (u32::MAX, no heap element; `access::pointer::absent_into_heap`). A present texture merged with a heap handle, a removed table and a removed sampler stay refused. Fixes CMImaging's `StyleEngine::Apply` (cameracaptured's Photographic Styles, constant `crg` true: `crgTextures.input.m_texture` merged with the removed `input` at the edge of the valid region): `ArgumentBufferTextures; needs NotImplemented ... block 130, instruction 1130`, then `CMIStyleEngineApplyStyle.m:524 Error compiling shaders (err=-73465)` | `tests::engine_absent_heap_merge` 3/3 (phi, select, interpreter on lavapipe reads the null element); translator lib 2732 passed, 24 failed, all 24 failing alike without 0044 (Mac: no `metal-as`, expectations from 0022/0027); rt unit tests 240/240; translator CLI with the phone's constants: `StyleEngine::Apply` compiles in all 512 bool combos (128 refused before), spirv-val clean; plug-in built on the Mac 2026-12-10 (NativeAdrenoMetal CDHash `04f5906e983dd637c3476efbddb7511a3b5e4e66`); host-tested only, not phone-booted |
| 0045 blob-addresses-merged | A `phi` or `select` of `constant` tables placed in the constant blob is a merge of their blob offsets: `phis::Incoming::blob_constants` notes whether every defined constant incoming value is a blob address (`blob::const_offset`: a global, a cast of one, a constant GEP into one), `blob::note_phi` records each one's offset (`AccessPlan::blob_constants`), the phi's incoming copy stores it (`access::pointer::phi_incoming`), and `BlobStrategy::Select` takes address operands. Any other constant into the blob (a null) stays refused. Fixes the NRFV4 video processor's `lanczos3_half4_sqr2` (cameracaptured's still resampling, a `switch` over coefficient tables): `Lowering(Access); needs NotImplemented ... block 5, instruction 16` | `tests::engine_blob_phi` 2/2 (phi and select compile and validate wherever the one-table control does, on every committed profile and the identity domains; the interpreter on lavapipe reads each `sel`'s own table); both fail without 0045 |
| 0046 struct-copy-into-thread-memory | A new canon pass, `struct_copy` (before `forward`), rewrites a byte copy (`llvm.memcpy`, or `memmove` from another space) of a struct holding handles into one thread `alloca` as the moves of its members, when the copy has a constant length, starts and ends at member boundaries and takes at most 256 moves (padding moved as bytes), a copy out of thread memory only when an earlier rewritten copy filled its source (stack objects their own stores filled keep the forwarding cells' moves); each handle field is then one store of the member's handle, which `forward` reads back as the member's own load. `pieces` takes the source's space and the copy's alignment (`table_copy` gives thread memory and 1). A copy through the middle of a handle stays refused. Fixes NRFV4's `RawDFSyntheticReferenceCRG::kernelRawDFDeepShadowRecovery` (cameracaptured's still deep-shadow recovery; `CRG::texture2d` and band samplers passed by value out of an argument buffer and between stack objects): `Lowering(Access) (air.sample_texture_2d.v4f16); needs NotImplemented ... block 1, instruction 48` | `tests::engine_struct_copy` 3/3 (copy out of the argument buffer and a thread-to-thread chain compile and validate wherever the member read does; a copy through a handle stays `Lowering(Access)`; the interpreter on lavapipe reads the member's texels at the copied origin), the first two fail without 0046, the third passes alike (the copy is refused either way) |
| 0047 switched-imageblock-slice | `air.write_imageblock_slice_to_texture_2d` to one of several texture slots (a texture table at a run-time index) is a switch at the use, as a texture write's is: one slice write per candidate slot (`slice::select`), a removed argument's write dropped, the null handle and any other value writing nothing (`texture.imageblock_slice[_guarded].switch`). A shared slice needs uniform operands, the handle among them, so its barrier stays uniform. A slice to the null handle alone or a removed texture alone stays refused. Fixes NRFV4's `convertNetworkInputTileToRGBAKernel` (a loop writing the imageblock to each plane of a texture table): `Imageblocks (air.write_imageblock_slice_to_texture_2d.i16.v4f16); needs NotImplemented ... block 5, instruction 59` | `tests::engine_slice_switch` 1/1 (compiles wherever the one-slot control does; the interpreter, both scheduling orders, writes the cells to the selected texture and leaves the other), failing without 0047. For 0045 to 0047 together: translator lib 2738 passed, 24 failed, the same 24 failing without the three patches (2733 passed, 29 failed there: the 24 and five of the six new tests; Mac: no `metal-as`); rt unit tests 240/240 with and without; translator CLI on iOS 27 NRFV4.bundle `default.metallib`: `lanczos3_half4_sqr2`, `convertNetworkInputTileToRGBAKernel`, and both `kernelRawDFDeepShadowRecovery` (CRG and plain) in all four bool combos of constants 0 and 1 compile, spirv-val clean (vulkan1.2, vulkan1.4); the census of NRFV4's 571 kernels (every constant zero) goes from 561 to 563 compiled, none lost; host-tested only, not phone-booted |

| 0048 ycbcr-rendered-textures | A pass renders into a two-plane YCbCr texture over a surface: `Buffer::new_ycbcr_texture` gives its `RGBA16Float` image the attachment usage where the format is one `ycbcr_renders` names (unpacked 8- and 10-bit codes read converted or as codes, `RGB10_420_2P` 543 and `RGB8_420_2P` 540 among them, and the 4:4:4 `_sRGB` twins) and the planes' offsets and rows are whole words (any other such texture loses the render target usage, so a pass refuses it), and its copy back encodes the image into the planes by a second compute shader (`ycbcr_encode.comp`, `ycbcr_encode_spv.rs`: BT.709 `Y'PbPr`, chroma the mean of the texels a pair covers, video or full range; the inverse of 0011's read rules, not Metal's measured store, which no rule states yet). Read-only textures' copies back stay dropped. `RenderCommandEncoder::attachment_formats` names both sides' formats for a `DrawKind::AttachmentFormats` refusal (the bridge appends it to the draw's error), and `Gauges::converted_images` / `converted_image_bytes` count the YCbCr and XR images (the `GM ... cv N/NM` row). The bridge renders a pipeline's colour of such a format into `RGBA16Float` (`abi::attachment_format`), not the translator's `R32G32B32A32_SFLOAT` candidate, which no image had: VideoStabilizationV2's output 'x420' surface as `RGB10_420_2P` refused every draw (zm42-zm45, each frame a VIS -12782 drop, the movie solid green) | `ycbcr::tests` (the encode within a code of Metal's read over 8- and 10-bit, video and full range codes; the 4CC note; whole-word planes), rt unit tests 243/243 (2 ignored), bridge check-build; phone-booted on the S25 Ultra only (zm47, zm48; not booted on the S24 Ultra): 0 `AttachmentFormats is not built`, 0 VIS drops, the encoder coding real pictures (`frames in 38, coded 38`, 3318 KiB in 10 s; zm45 coded 3 KiB of green) |
| 0049 ycbcr-shared-narrow-images | The textures over one two-plane YCbCr surface share one converted image: `YcbcrSpec::surface` (the bridge passes the address the surface is mapped at) and `ycbcr::SharedImages` (weak references, the textures keep the image) give a new texture over the same surface, planes and image descriptor a live texture's image; each texture keeps its own index and decodes the planes at its own uses, and only a new image is moved home. A code format's image (`RGB8_420_2P` 540, `RGB10_420_2P` 543, ...) is `RGBA8Unorm` or `RGB10A2Unorm` (`ycbcr::held_format`, every code exact, half the bytes) where the device holds it directly with a storage view: the decode's storage image is declared without a format (`StorageImageWriteWithoutFormat`, a floor feature; `ycbcr_spv.rs` edited with `spirv-dis`/`spirv-as`, `spirv-val` clean) and the encode reads the sampled element by texel. `converted_images` counts each image once (`ConvertedCount`, `Under::Converted`), `converted_textures` the textures over them (the `GM ... cv N/NM t M` row). Both opt-in, off by default as before: `DeviceOptions::ycbcr_share` (bridge `METAL2VULKAN_YCBCR_SHARE=1`, boot word `oneios-ycbcr-share=1`) and `ycbcr_narrow` (`METAL2VULKAN_YCBCR_NARROW=1`, `oneios-ycbcr-narrow=1`); the `galaxy-s25-ultra` host row adds both words, so only the S25 Ultra has them, and the `OneiOS rt switches:` line says `ycbcr_share=` `ycbcr_narrow=`. Why: a capture pipeline makes a new texture over a pooled surface for each frame (CoreVideo's texture cache); zm47 held 25 images (734 MiB) and zm48 60 (1375 MiB) over about 19 surfaces before jetsam killed the Camera | `ycbcr::tests::holds_code_formats_in_half_the_bytes`, rt unit tests 244/244 (2 ignored), bridge unit tests 9/9 and check-build; host-tested only, not phone-booted; zm51 (S25 Ultra) booted it on: narrow halved the bytes (87 images, 1058 MiB), and no texture shared, each over a surface of its own (rt 0050) |
| 0050 ycbcr-surface-census | The surfaces under the two-plane converted images, counted: `SharedImages` keeps every image of a texture over a named surface (`YcbcrSpec::surface` not 0), shared or not, and `Device::ycbcr_surfaces` answers (the distinct surfaces under the live images, those images); `Metrics::converted_images_freed` counts each image freed. The bridge names a surface by its IOSurface ID (`nmb_buffer_set_surface_id`, the frontend's `textureOnSurface`; bit 63 set) and passes words 17-20 for the `GY cv N s S t T h H f F` row. Why: zm51's `GM cv 87/1058M t 87` could not say whether the images were one to a surface or ever freed; the camera's texture line showed one texture to a surface (64 surfaces, 64 textures) | `tests::swizzle_usage` (lavapipe, `--cfg m2v_cpu_icd`): (1, 1) while a texture over a named surface lives, (0, 0) and one freed after; rt unit tests 244 (2 ignored); host-tested only, not phone-booted |
| 0051 shared-heap-textures | A texture placed in a Shared heap lies in its Shared block where the optimal image takes the Shared memory type (`heap_fit` asks the block's class; before, `heap_source` refused every Shared block with `Gap::HeapTexture`); an exported block stays refused. On every device; `DeviceOptions::shared_heap_textures_refused` (bridge `METAL2VULKAN_SHARED_HEAP_TEXTURES=0`, boot word `oneios-shared-heap-textures=0`) refuses them again, and the switches line says `shared_heap_textures=`. Why: zm51's photographs placed NRF's fusion pyramids in CMImaging's 260 MiB Shared heap and got nil (`returned retTex is nil`, -73465, every photograph -12780) | `tests::heap` (lavapipe): a Shared heap's texture placed and its bytes read back, a texture for views likewise; the refusal surface test; host-tested only, not phone-booted |
| 0052 long-allocation-classes | A take longer than the pool's unit rounds its length up to the next of `DeviceOptions::long_steps` classes between two powers of two (`memory::long_class`: the next multiple of p / steps, p the largest power of two not past the length; 8 steps make it at most 12.5% longer), so an idle long allocation serves every later take of its class, not only one of exactly its length (`Allocation::serves`). 0, the default, keeps each long allocation at its take's length, as before. The bridge reads `METAL2VULKAN_LONG_STEPS` (a power of two, 2-16; 0 or unset off), which `RtSwitches.inc` sets to 8 in cameracaptured alone under the boot word `oneios-camera-gpu-pool=1` (with `METAL2VULKAN_IDLE_MS=1000` and `METAL2VULKAN_IDLE_MAX_MIB=128`); the `galaxy-s25-ultra` host row adds the word, so only the S25 Ultra has it, and the `OneiOS rt switches:` line says `long_steps=`. The bridge's `m2v_work_census` gives the GA row its counters (allocations and their time, frees, long reuses, block bytes, rt's own command buffers and their GPU time, over-copies). Why: a lens switch's zoom made the camera's stitcher and Core Image intermediates a new size every frame, each a long allocation of its own freed at once past the 16 MiB idle cap; zm55 made and freed 125-361 host allocations a 10 s at 2.7-4.8 ms each and the preview fell to 1.5-6 fps | `tests::memory::a_long_take_rounds_up_to_its_class`, lavapipe `every_device_takes_a_long_block_of_its_class_again_with_long_steps` (one allocation and a long reuse with 8 steps, two allocations with 0) and `every_device_takes_a_long_block_given_back_again_at_once`, rt unit tests 245/245 (2 ignored), bridge unit tests 10/10 (`long_steps_parse_to_a_power_of_two_or_off`); host-tested only, not phone-booted |
| 0053 surface-copies-kept | With `DeviceOptions::surface_copies_kept` a two-plane texture over a named surface (`YcbcrSpec::surface` not 0) keeps the exported block's rule (`over::ExportedOvers`): it decodes into its image at its first use and again only after a change of its bytes (a submitted write rt tracked, an unbound write once an address of the import went out, a view of another conversion on the shared image, or `Buffer::host_writes_done`), not at every submission that uses it; `ExportedOvers::takes` weighs every live texture over a shared image (rt 0049), imported blocks carry the `addressed` flag, and a use that needs no decode counts in `Metrics::over_copies_kept`. The work lock's contended takes count in `Metrics::work_lock_waits` and `work_lock_wait_nanos` (`try_lock` first: an uncontended take costs nothing more). Off by default. The bridge reads `METAL2VULKAN_SURFACE_COPIES_KEPT=1`, which `RtSwitches.inc` sets in cameracaptured alone under the boot word `oneios-camera-surface-copies=1` (the `galaxy-s25-ultra` host row adds it; the `OneiOS rt switches:` line says `surface_copies_kept=`), and exports `nmb_buffer_host_writes_done`, which the frontend calls at a commit for each surface it uses unless the surface's IOSurface seed is unchanged and was seen to move before (stage edit `surface_copies_frontend_edits`); `m2v_work_census` adds words 10-17 (kept copies, work-lock waits, queue-lock and pool-lock waits, upload waits, first-use waits, commit-to-submission time) for the GT `kp` and the GL row, and 18-23 (the submit thread's submissions and its milliseconds closing them, running scheduled handlers, submitting, in `vkQueueSubmit2`, recording the copies in: `Metrics::submission_close_nanos`, `submission_handler_nanos`, `submission_work_nanos`, `copy_in_record_nanos`) for the GS row. A copy is kept only where the image's last copy in made the same conversion of the same bytes (`OverCopy::same_source`). Why: zm59/zm60 decoded 1860-3970 two-plane surfaces a 10 s (GT `cp`) for 9-30 camera pictures a second, each picture about ten times, and the preview ran at 3-6.5 fps; zm61 (the first version) showed the wide camera's preview with the ultra-wide's pictures, one copy settling the textures over another import of the surface (and the frontend announcing nothing) | lavapipe `every_device_copies_a_surface_texture_in_only_after_its_bytes_change` (with the option: one decode at the first use, none while the bytes stay, one after `host_writes_done`, one after a submitted fill; without it one a submission), `every_device_copies_a_shared_surface_image_in_again_after_another_import_decoded` (fails without `same_source`), 21 more copy-over, exported, aliased-encoder and surface device tests pass (9 others need a newer `llvm-as` than the host's LLVM 18 for their fixture and did not run), rt unit tests 245/245 (2 ignored), bridge unit tests 10/10; host-tested only, not phone-booted |
| 0054 surface-planes-kept-and-fence-waiter | Three parts (zm66). `Buffer::surface_import` names a buffer a surface's import whose host writes the consumer announces; with `DeviceOptions::surface_copies_kept` each texture made over it afterwards in an image of its own (a plane's `R8Unorm`/`RG8Unorm`/`BGRA8Unorm`, an extended-range form's) keeps the exported block's rule as rt 0053's two-plane ones do (cameracaptured's camera textures are plane textures: `cp` stayed 3-4 times the new pictures). `Metrics::over_copies_in_ycbcr`, `over_copies_in_xr` and `over_copies_in_plain` count the copies in by form. `DeviceOptions::fence_waiter`: a thread `m2v-fence` waits for the lowest progress value in flight, one semaphore at a time, and wakes the completion thread, which then waits on its wake semaphore alone while work is in flight and no event is watched; without it the completion thread's wait on several semaphores (`Metrics::completion_waits_many`) is a poll with no sleep on a driver that emulates timelines (Mesa's `__vk_sync_wait_many`, Turnip on Darwin). Both off by default. The bridge calls `surface_import` for every texture over a surface unless `METAL2VULKAN_SURFACE_PLANES_KEPT=0` (boot word `oneios-camera-plane-copies=0`) and reads `METAL2VULKAN_FENCE_WAITER=1` (boot word `oneios-gpu-fence-waiter=1`, every process; the `galaxy-s25-ultra` host row adds it; the switches line says `fence_waiter=` and `surface_planes_kept=`); `m2v_work_census` adds words 24-28 for the `GV` row. Tests: lavapipe `every_device_copies_a_plane_texture_over_a_surface_import_in_only_after_its_bytes_change`, `every_device_retires_through_the_fence_waiter` | host-tested 2026-12-11, not booted |
| 0055 observer-threads-cap | `DeviceOptions::observer_threads_cap` (0, the default: none): the state of a kernel that observes its threadgroups (`Form::Sized`) and whose descriptor requires no size answers at most the cap as `maxTotalThreadsPerThreadgroup` (`ComputePipelineState::max_total_threads_per_threadgroup`) and makes its ahead-of-time pipeline for a declared bound at most that wide; a dispatch of a larger threadgroup, within the translator's answer, is taken as before. For a driver whose compiler cannot run every shader at the limit it reports: Turnip's ir3 runs a workgroup barrier only where all waves of the workgroup are live at once, which the branch stack bounds (512 threads always on the Adreno 830, 1024 reported), and ended the process past it (zm70: cameracaptured in the photo fusion; `userland/metal/ir3-cs-barrier-waves-refuse.patch` fails that pipeline instead). The bridge reads `METAL2VULKAN_OBSERVER_THREADS_CAP=N` (64-1024; boot word `oneios-gpu-observer-threads=512`, every process; the `galaxy-s25-ultra` host row adds it; the switches line says `observer_threads=`). Test: lavapipe `every_device_answers_an_observing_kernel_s_threads_under_the_cap` (written, not run on the build PC: its fixture needs a newer `llvm-as`) | unit tests 2026-12-11, not booted |
| 0056 readback-between-dispatches | A compute encoder copies a texture into a buffer and a buffer into a buffer between its dispatches (`ComputeCommandEncoder::copy_texture_to_buffer`, `copy_buffer_to_buffer`: the blit encoder's copies, made free functions of `blit.rs`, recorded in the compute encoder's command buffer with the same barriers), and says what its last dispatch reaches (`dispatch_resources`: each bound texture and buffer the kernel's interface names, with its slot and whether it reads or writes it); `Texture::copy_element` gives the Vulkan format and texel size a copy moves. For the GPU readback tool (the bridge's `stat.rs`, docs/gpu.md "The GPU readback tool"), which reads what a named kernel left before the next dispatch overwrites it; nothing calls them otherwise. Test: lavapipe `every_device_copies_between_two_dispatches` (a buffer and an 8x8 RGBA8 texture copied between two dispatches hold the first dispatch's values); the blit tests unchanged (28 passed with it) | lavapipe 2026-12-11, not booted |
| 0057 host-imports-in-place | With `DeviceOptions::host_imports_in_place` (false, the default: as before) a texture over a buffer in host memory's one import (`Device::import_host_memory`: an IOSurface's plane, a no-copy buffer) lies in place: `check_over` answers `Laid::Host`, the image is made for `HOST_ALLOCATION_EXT`, bound in the import at the texture's place and moved home from the preinitialized layout with no acquire. The consumer states by it that its driver keeps the bytes (Turnip: a linear image is its memory's bytes in every layout). `make`'s fits stay (pitch, render reach, alignment, memory), with two more ways in for host imports: an image of an explicit layout in the linear DRM format modifier at the texture's own row pitch where the device's linear pitch is another (`modifier_extent` asks the external query first), and an image that passes the import's end by its last rows' padding alone for a texture that is no render target (`ends_with_its_rows`). Render targets and textures of no stated usage only with `DeviceOptions::host_render_targets_in_place`. The bridge sets them from `METAL2VULKAN_HOST_IN_PLACE=1\|2` on Turnip (boot word `oneios-surface-in-place`, the `galaxy-s25-ultra` host row's `=1`; docs/gpu.md 5.5). zm113: 72 MiB of such copies in cameracaptured, up to 216 MiB in backboardd | `every_device_holds_a_texture_over_a_host_import_in_place_where_the_consumer_says_so` (lavapipe; Intel ANV also through the explicit layout), `a_linear_image_ends_with_its_rows_up_to_its_last_rows_padding`; not booted |
| 0058 ycbcr-narrow-converted | With `DeviceOptions::ycbcr_narrow_converted` (false, the default: as before) an unpacked 8-bit two-plane format read converted (`YCBCR8_420_2P`, `YCBCR8_422_2P`, `YCBCR8_444_2P`) is held in `RGB10A2Unorm`, not `RGBA16Float` (`ycbcr::held_format_with`, exported as `ycbcr_held_format_with` for the bridge's attachment formats): its values, steps of 1/2048 in [0, 1], rounded to the nearest of 1023 steps, at most 1/2046 off; the 10-bit and packed formats and the `_sRGB` twins stay `RGBA16Float`, the code formats keep 0049's rule. Bridge `METAL2VULKAN_YCBCR_NARROW_CONVERTED=1`, boot word `oneios-ycbcr-narrow-converted=1`, the `galaxy-s25-ultra` host row (zm115/zm118: backboardd's 8-15 preview images of 21 MiB). Test `every_device_holds_an_8_bit_converted_texture_narrow_within_its_rounding` (lavapipe, Intel ANV: the worst channel 0.000489 off). docs/gpu.md 5.6. |
| 0059 pool-wakes-where-due | With `DeviceOptions::pool_wakes_where_due` (false, the default: as before) the pool wakes its block-maker thread at a take or a give-back only where that leaves the thread something to do before its wait ends (`Pool::stir`: no wholly free unit where the reserve is kept, an idle allocation due now, or one due before `State::sleep_until`), not at each; releases held for work in flight, imported and loose memory, asks and the stop wake it as before, and a held release is looked at again after 50 ms at most (doubled to 3.2 s). With and without it: notifies after the lock is dropped, `State::poke` for changes made while the thread ran with the lock dropped, and the awaiting flag stored before the rounds are read again. `Metrics::pool_events` and `maker_passes` (the `GP` row). The bridge sets it from `METAL2VULKAN_POOL_WAKES_DUE=1` (boot word `oneios-pool-wakes=1`, the `galaxy-s25-ultra` host row). zm118/zm120: backboardd 450-620 `psynch_cvbroad`, 1300-1800 `psynch_cvwait`, 400-570 `psynch_mutexwait` traps a second under the Camera's preview. Test `every_device_leaves_the_block_maker_asleep_at_takes_with_nothing_for_it` (lavapipe: 800 events, 0 passes; 355 without). `docs/gpu.md` 5.8. |
| 0060 host-time-from-counter | With `DeviceOptions::host_time_from_counter` (false, the default: as before; AArch64 only) `host_time()` is the CPU's virtual counter (`CNTVCT_EL0` in nanoseconds of `CNTFRQ_EL0`) plus an offset `times::Anchor` takes from one reading of the system's clock between two of the counter, again once a second: the same clock (`HOST_DOMAIN` does not change), with no call into the system at a read. A reading that took over 100 us is not placed by (the next is tried 50 ms later), the first placing takes the shortest of three, and no value is below one given before. `host_time_reads()` gives the clock's calls and the readings of the system's clock they made (the `GP` row's `ck`). The option is the process's. The bridge sets it from `METAL2VULKAN_HOST_TIME_COUNTER=1` (boot word `oneios-clock-counter=1`, the `galaxy-s25-ultra` host row). zm121, a profile of backboardd under the Camera's preview: 11.8 % of its CPU samples under the runtime's `clock_gettime` calls (each a trap with the 24 MHz virtual timebase), about ten at each texture made. Tests `tests/host_clock.rs` (8; the real counter against the real clock on an AArch64 host). `docs/gpu.md` 5.9. |
| 0061 held-releases-in-one-pass | With `DeviceOptions::pool_wakes_where_due` (0059's option; false, the default: as before) a release held for work in flight (`Pool::release`: a texture's or a sampler state's index, views, image or sampler) wakes the block-maker thread only as the queue's first entry or where it waits for nothing, and the thread hands on every release whose wait is over in one pass (`hand_on`: the queue taken out once, a commit mark asked of the work once for the entries that share it, the indices vacated in their order, then the objects to the reaper with one wake, `Reaper::give_all`). Before, each release broadcast and the thread took one entry a pass. zm122/zm123, the Camera's preview with 0059 on: backboardd `GP ev 61182 mk 68538` a 10 s, `psynch_cvbroad` 650-820, `psynch_cvwait` 1600-2300 and `psynch_cvsignal` 950-1500 traps a second. Test: `tests/argument_tier.rs` `every_device_hands_on_the_releases_held_for_work_in_flight_in_one_pass` (lavapipe: 600 releases held, 4 passes at the releases and 1 once the work retired; 236 and 601 without the option). `docs/gpu.md` 5.11 |
| 0062 queues-that-yield | With `DeviceOptions::queue_yield_run` (None, the default: as before) a queue yields while the consumer lowered it (`CommandQueue::set_lowered`; the bridge's `nmb_queue_set_gpu_priority`, from the frontend's per-queue `setGPUPriority:`) or its expected GPU run is past the option's nanoseconds (`u64::MAX`: the lowered ones alone): its command buffers join no held group, each is a submission of its own, and one goes only while no yielding queue's submission is unseen complete (`Fifo::room`, `WorkState::yield_marks`, `blocked_by`), so another queue's command buffer waits behind one of them at most on the device's one `VkQueue`; a host wait and the teardown still send a held group at once. `Metrics::in_flight_depths`, `in_flight_ahead_nanos`, `grouped_submissions`, `grouped_members`, `yield_submissions`, `held_to_yield` count every device's submissions by the submissions in flight as each went (the `GD` row). zm152/zm153: the Camera's preview waited 261-306 ms behind cameracaptured's own photograph work. `METAL2VULKAN_QUEUE_YIELD_MS` (boot word `oneios-camera-queue-yield=1`, the `galaxy-s25-ultra` row, cameracaptured alone). |
| 0063 in-flight-bound | With `DeviceOptions::in_flight_bound` (None, the default: as before) at most that many submissions of the device's queues together are not yet seen complete, and the places that free go to the queues with work ready whose share of the device's one `VkQueue` begins first, counted in the expected GPU runs of what each sent (`capped`, `Fifo::capped`, `QueueInner::served`, `WorkState::served`), the one committed first among equals; a host wait and the teardown still send a held group at once, and work the bound holds with nothing in flight goes (`WorkState::stalled`). `Metrics::held_to_bound`, `bound_lifted` (the `GB` row). zm157: cameracaptured's 12 queues, 41 submissions of a 10 s sent behind four or more, the preview 468 ms behind them. `METAL2VULKAN_IN_FLIGHT_MAX` (boot word `oneios-camera-gpu-depth=2`, the `galaxy-s25-ultra` row, cameracaptured alone). |
| 0064 host-waits-within-the-bound | With `DeviceOptions::in_flight_bound` (0063) a group a host waits for (`Work::send`: `waitUntilCompleted`, `waitUntilScheduled`) goes once the bound leaves its queue a place, not at once: it is ready whatever its queue's own room, and `Fifo::goes` sends it only where it is not `capped`. A wait made on the completion thread (`Fifo::urgent_through`) and the teardown send it at once, as before; without the bound nothing changes. `Metrics::sent_past_bound` (the `GB` row's `past`). zm158: `GB h 39 lift 0` beside `GD ... 4:57`, `GW wc 4000`: the photograph's work, committed and waited for at once on several queues, went past the bound of 2. |
| 0065 bound-by-the-gpus-progress | 0063's bound counts the submissions the GPU has not ended, not those the completion thread has not seen: the fence-waiter thread (0054) records each progress value its wait saw reached (`Done::reached`) and wakes the submit thread where the bound holds work (`Work::reached`, `Work::wake_reached`, `WorkState::reached`), so held work, a host-waited command buffer included (0064), goes as the GPU ends a submission, whatever handler the completion thread runs. Without the fence-waiter thread the count is the completion thread's and a host's wait sends its group at once, as before 0064. zm159 (0063 and 0064): one photograph of four, then 6.5 guest frames a second with two command buffers held: a handler waiting for a thread that waited for a held command buffer. |
| 0066 lane-census | Counts, as each submission goes, where it would go with a second, lower `VkQueue` (`crate::lane`, `Metrics::lane_census`, 16 words; the bridge's work census words 48 to 63, the `GN` row): low where its queue is bulk (a command buffer expected to run 1 ms or longer, or none retired yet), it is plain (no event, copy over a buffer, copy-in, present, fence, heap block or aliased placement) and no object it keeps was last used by a first-lane submission the GPU has not ended; a first-lane submission that uses an object of a low one in flight counts as a wait for the low lane. Every submission still goes to the one `VkQueue` in the same order: no behaviour change. zm158: the preview's 0.3 ms command buffers behind 450 ms of a photograph's work; zm159, zm161: holding work in the runtime stalled the Camera. |
| 0067 fast-lane-census | The census asked the other way (zm162: of a photograph's 1383 ms of bulk work only 403 ms is plain, so the long work cannot move): where each submission would go with a second, higher `VkQueue` for the short work (`crate::lane::Fasts`, `Metrics::lane_fast`, 16 words; the bridge's work census words 64 to 79, the `GU` rows). Fast where its queue's command buffers are known to run under 1 ms, it is plain and none of its objects is in use by a first-lane submission in flight; else the first lane, counted by why (kept by an object; not plain, by kind); and the first-lane submissions that would wait for fast work. No behaviour change. Tests: `lane::tests` (2 more), the device test `every_device_counts_where_a_submission_would_go_with_a_low_lane` (the short fill kept behind the bulk one on its buffer). |
| 0068 fast-lane | With `DeviceOptions::fast_lane` (`FastLane::Off`, the default: as before; `Queue`: the family's last `VkQueue`; `Shared`: both lanes on the one queue, for the device tests) the short batches go to a second queue and retire as they complete; nothing is held. A batch goes fast (`lane::route`) where its Metal queue's command buffers are known to run under 1 ms and its own sum to 4 ms at most (`lane::FAST_RUN`), it is whole and carries no event, fence, heap block, placed resource, present or Managed copy, and none of the bytes it reaches (`lane::Key`: an image, or a span of a memory block, so two textures over one IOSurface are one; reads and writes apart, `lane::Accesses`, `lane::Uses`) is written, or read against its write, by first-lane work in flight; the copies between a buffer and the texture over it travel with it. The fast lane has a timeline (`Done::fast`), a fence-waiter thread and an in-flight list of its own; a first-lane submission that uses what fast work in flight used waits on the fast timeline in its submit; uploads leading a first-lane batch go ahead as a fast submission where free; the completion thread retires fast submissions out of order, `completed` stays the ordered prefix (`lane::prefix`), `Core::wait_progress` waits on both. Off with one queue, `in_flight_bound`, `queue_yield_run`, or Shared memory not host-coherent. `Metrics::lane_sent` (16 words; the bridge's work census words 80 to 95, state in 96: the `GX` rows). Tests: `lane::tests` (4 more), `tests::fast_lane` (3 device tests). zm164: `GU f 2/1 np 300/75 c298`, every preview submission carries copies over its IOSurfaces. |
| 0069 packed-10-bit-codes | The packed 10-bit two-plane code formats are held: `RGB10_420_2P_PACKED` (546), `RGB10_422_2P_PACKED` (547) and `RGB10_444_2P_PACKED` (548) over a packed surface (`p420`, `pf20`, `p422`, ...: three 10-bit codes to a little-endian 32-bit word at its bits 0, 10 and 20). `YCbCrCodes::of` answers them (it answered the packed formats read converted and through the sRGB curve, and the unpacked code formats), so `Buffer::new_ycbcr_texture` makes the texture with the decode that was there (`ycbcr_spv.rs` unchanged: its packed read, flags bit 3, and its code output, bits 4-5): a texel is (`Cr`, `Y`, `Cb`) / 1023 and alpha 1 after the format's chroma filter, as `RGB10_420_2P` reads an unpacked surface; held in `RGB10A2Unorm` (every code exact, 4 bytes a texel) with `DeviceOptions::ycbcr_narrow` and in `RGBA16Float` without. Apple's read of the three is not measured: the upstream model measured the packed layout with the converted formats and the code output with the unpacked ones. A pass into one is refused as the other packed formats' (`ycbcr_pass_refused`), a function's writes are dropped, the linear filter is `RGB10A2Unorm`'s. No switch (a texture that was refused is made). Why: iOS 27's Camera in front video mode previews 10-bit HLG, cameracaptured's `BWPreviewStitcherNode:PrimaryFormat` pool is 1180x2556 `p420`, and backboardd's HDR processor asks for `RGB10_420_2P_PACKED` over each surface; zm184: 1461 times `texture over surface refused: ycbcr texture over a surface: no texture of RGB104202PPACKED is made on this device for the usage`, the viewfinder black (every other preview is `420f`) | `tests::copy_over::every_device_reads_the_packed_10_bit_codes_of_a_two_plane_texture` on lavapipe (`--cfg m2v_cpu_icd`: all 161 texels of a 23x7 texture over packed planes of varied codes equal the rule computed on the CPU, in `RGBA16Float` and, narrow, in `RGB10A2Unorm`); `ycbcr::tests::holds_code_formats_in_half_the_bytes`; the translator's format tables (`the_model_converts_the_measured_layouts_alone`, `refused_formats_are_exactly_the_documented_set` 85, the held and pass-refused lists); `abi_smoke`'s `RGB10_420_2P_PACKED over 'p420' reads its codes` (16 texels, with and without `METAL2VULKAN_YCBCR_NARROW=1`); host-tested only, not phone-booted (docs/gpu.md 5.15) |
| 0073 tight-pool-under-low-free-memory | `Device::set_memory_tight(on)` (the bridge's `nmb_device_set_memory_tight`): while the consumer says its system is short of memory, the pool keeps a surplus idle allocation at most 250 ms (`IDLE_AGE_NANOS`) and at most 32 MiB of them a class, whatever its footprint says (`memory::idle_terms`), and the block-maker thread weighs its idle allocations again at once; off (the default), the footprint's rule as before. The OneiOS frontend sets it from the guest's free pages under `oneios-gpu-free-trim-mib=` (the `galaxy-s25-ultra` row: 64; `docs/gpu.md` 5.16). Tests: `tests/footprint.rs` (the terms, the word). 2026-12-12, not booted |
| 0074 library-parse-known | `Library::parse_trusted`: a metallib's functions keep their own `HASH` as their content hash, not verified against their bitcode (Metal does not check it either), and the library's content hash (a compile key's identity of a dynamic library) is the SHA-256 of the length, the bytes outside the bitcode section and the functions' hashes: no bitcode is read at the make (rt's `parse` hashes every byte twice: each function's `HASH` verified, the whole file's content hash beside it, on a thread of its own from 1 MiB). A Core Image kernel library's functions are hashed as before. The bridge's `nmb_library_new` uses it. Laptop (release, the guest's camera metallibs): NRFV4 6.3 MB 7.7 to 4.8 ms, CMImaging 2.8 MB 4.1 to 2.7 ms, NRFV2 2.2 MB 4.0 to 2.0 ms, the small ones 4-6 times faster; the rest is the copy. Also `Library::quick_key`, `function_hashes` and `parse_known` (a parse again with kept hashes; no consumer now). hang1 (2026-12-13): Instagram's story camera made 39 libraries, 8.1 s, at the first story start of a process, 14 (3.5 s) after a relaunch (`native-metal: slow library make`, the lasting line). Tests: `tests/library_known.rs` (`M2V_LIBRARY_BENCH=DIR` times each metallib under DIR). Built as `out/metal-ig5`, not booted |
| 0075 library-bytes-kept-by-the-consumer | `LibraryStorage` and `Library::parse_trusted_shared`: a plain metallib parsed from bytes the consumer keeps (the bridge's read-only mapping of the library file, `nmb_library_new_file`), kept as the library's bytes, not copied; `Library::bytes_shared` says which. Anything but a plain metallib gives `None` (parsed with a copy as before). trap2/blob0 (2026-12-13): Instagram's 4935 KiB makes took 247-688 ms of copy and parse with +5000-11000 task faults, the bridge's read and the parse's copy some 2400 fresh pages. Tests: `tests/library_shared.rs`. Built as `out/metal-lib2`, not booted |
Bridge and frontend only, no rt patch (2026-12-11, `docs/gpu.md` 5.12): `nmb_buffer_host_bytes_moved(buffer, limit)` answers whether an import's bytes differ from those at the last call for it (a 64-bit mark kept with the import; 1 at the first call, without a mapping, or past `limit` bytes). With `METAL2VULKAN_SURFACE_BYTES_COMPARED=1` (the A/B boot word `oneios-render-surface-copies=1`, backboardd alone, which also sets `METAL2VULKAN_SURFACE_COPIES_KEPT=1` there) the frontend's `oneiosAnnounceSurfaceWrites` asks it for a surface of up to 256 KiB it would announce, and does not announce one whose bytes stand.

With all sixty-nine: rt's unit tests (`build.sh test`), bridge unit tests, `oneios-ios` tests, and Intel Vulkan `m2v-rt-check --selftest` / `abi_smoke` / `--cfg m2v_gpu` cover the full patch stack (`0034` and `0035` added 2026-12-06, awaiting host test run and boot12 verification; `0044` to `0053` added 2026-12-10, `0054` to `0061` 2026-12-11, `0062` to `0065` 2026-12-12 (`0062` phone-booted zm157, `0063` zm158, `0064` zm159 and `0065` zm161, both stalling the Camera with the bound on; their boot words are on no host row and `oneios-camera-gpu-depth` is not to be used; `0066` host-tested only; `0068` rebuilt on the merged stack and `0069` added 2026-12-12, host-tested only); `0048` phone-booted zm47/zm48 and `0049` zm51, `0058` zm120, `0059` zm122 and `0060` zm123; `0057` was built into the phone's add-on from zm118 on but off there until `out/metal-mem6`, `docs/gpu.md` 5.10; the others host-tested only).

**The two-plane line (bridge, 2026-12-12, no rt patch).** The first two-plane texture of each Metal format over each
surface 4CC a process makes is said once (16 pairs at most): `native-metal: two-plane texture: format 546 over a
'p420' surface, 1180x2556, held in RGB10A2Unorm` (`stat.rs`'s `two_plane_made`, from
`nmb_texture_new_on_surface_swizzle`). The plug-in gives the bridge its `os_log` writer in every process now
(`RtSwitches.inc`'s `gpuStatSwitches`; before, only with a `oneios-gpu-stat-*` word). zm184 had 1461 refusals of
format 546 over `p420` and no line of what the render server did get (rt 0069). Bridge unit test
`the_two_plane_line_names_the_format_the_surface_and_the_image`; `abi_smoke` prints the lines to standard error.
Host-tested only. docs/gpu.md 5.15.

**Lazy heaps (bridge, 2026-12-11, no rt patch).** With `METAL2VULKAN_LAZY_HEAPS=1` (boot word `oneios-heap-lazy=1`, the
`galaxy-s25-ultra` host row) `nmb_heap_new` takes no block: the heap's block is taken at its first placement
(`HeapInner::enter`) and given back by `nmb_device_trim_memory` once no resource made in it is left and none was made
for the trim's idle time (the frontend's 2 s timer; at once under memory pressure). zm113/zm115: cameracaptured's
288 and 384 MiB heaps with nothing placed in them. `heap_census`'s bytes count only heaps that hold a block. Off: a
heap takes its block at its making, as before. Bridge unit tests `a_lazy_heap_without_a_block_holds_no_memory`,
`an_empty_lazy_heap_gives_its_block_back_after_the_idle_time`, `heaps_are_lazy_only_where_switched_on`; `abi_smoke`'s
heap check with and without the variable (lavapipe, Intel ANV). docs/gpu.md 5.5.

**The two-plane ring (bridge, 2026-12-11, no rt patch).** With `METAL2VULKAN_YCBCR_RING=N` (boot word
`oneios-ycbcr-ring=N`, the `galaxy-s25-ultra` host row's 8; the render server takes 3) a two-plane texture over a
surface is a ring texture (`texture.rs`, `Ringed`): the frontend's `NmbTexture` stays, but rt's texture and the
surface's converted image only while the surface is among the N used last in the process. Every use takes rt's
texture through `NmbTexture::rt()` (a bind, `useResource`, an attachment, a blit, the byte reads and writes, an
argument encoder's write), which makes it again at the same index (`Buffer::new_ycbcr_texture`) where it was let go;
one let go waits in a limbo for the retire gate (`after_retire`) and is taken back by a use before that. A texture a
view was made of is never let go. `m2v_memory_census` words 21-23 count the let go, the made again and the taken
back (the frontend's `GY ring pk rm tb` row). Bridge unit tests `the_ring_lets_the_least_recently_used_surfaces_go`,
`the_ring_has_a_capacity_only_where_one_is_given`; `abi_smoke`'s ring check (six surfaces read twice each) with
rings of 0, 1, 2, 3 and 8 on lavapipe and Intel ANV. docs/gpu.md 5.6.

**`setImageblockWidth:height:` reaches rt (bridge, 2026-12-11, no rt patch).** The bridge exports
`nmb_compute_set_imageblock_size(encoder, width, height)` (rt's `ComputeCommandEncoder::set_imageblock_size`; Metal's
refusals), and the frontend's compute encoder calls it (stage edit `imageblock_frontend_edits`). Before, the frontend
had no such method, the protocol's signature let `forwardInvocation:` drop the call silently, and every kernel's
explicit imageblock ran 1 by 1: NRF's `LTM` wrote one texel of each 32x32 block and zm73-zm75's photographs were green
(`docs/gpu.md` "zm73-zm75: the green photograph"). Test: `abi_smoke` (32x32 taken, 3x5 and 64x32 refused, a dispatch
after 16x16 runs); not booted.

**The GPU readback tool (bridge `src/stat.rs` over rt 0056, 2026-12-11).** Off unless a boot word names kernels or
command buffer labels (`oneios-gpu-stat-kernels=`, `oneios-gpu-stat-labels=`; `RtSwitches.inc` sets
`METAL2VULKAN_GPU_STAT_*` and gives the bridge its `os_log` writer through `nmb_gpu_stat_sink`). The frontend's
`NBCommandBuffer` passes its label (`nmb_command_buffer_set_label`, stage edit `label_frontend_edits`); a render state
keeps its fragment function's name. After a matching dispatch the compute encoder copies a grid of each texture and
buffer it reaches into a Shared block of its own (rt 0056); after a matching render pass a blit encoder copies its colour
attachments; the completed handler says one `gpu-stat:` line a resource (`docs/gpu.md` "The GPU readback tool").
Tests: the bridge's unit tests (statistics, sample rows, chroma bands), `abi_smoke` (the labelled command buffer's
`scale_and_offset` output mean 382.5, the `colored_fragment` pass a quarter red).

To check a kernel with the constants a client gives it (the census specializes every constant zero), the translator's
own CLI takes them: `cargo build --release -p metal2vulkan --features cli --bin metal2vulkan` in the patched tree, then
`metal2vulkan LIB.metallib OUT.spv --profile crates/metal2vulkan-validation/profiles/lavapipe.json --function NAME
--constant INDEX:bool:true ...`. The phone's `native-metal: compute pipeline refused: NAME k=...` line lists them as
`#INDEX:TYPE:HEX` or `NAME:TYPE:HEX` (TYPE 53 is `MTLDataTypeBool`). CMImaging's `default.metallib` is in `os.img`
(`/System/Library/PrivateFrameworks/CMImaging.framework`, `oneios-tool image apfs-copy`; an Apple file, kept in `out/`), and
the still photo's video processors are in `/System/Library/VideoProcessors/*.bundle/default.metallib` (0045 to 0047
are NRFV4.bundle's kernels).

**Note on `Dim::SubpassData` local-read input attachments (tested and reverted, 2026-12-02):** Lowering `[[color(n)]]` framebuffer fetch to `VK_DESCRIPTOR_TYPE_INPUT_ATTACHMENT` via `VK_KHR_dynamic_rendering_local_read` + `VK_KHR_push_descriptor` (tested as `0027` in S24 Ultra Batch 5 `out/session-logs/2026-12-02/s24u-batch5-120hz/xnuhost-settled.log`) regressed Adreno 750 GPU time **3.6–4.2×** on the same `evdev-swipe` workload (`3,484 us` -> `12,455–14,741 us`, `submit->retired mean 7,307 us` -> `18,832–19,946 us`, `over budget +624 of 658 frames`). In pinned Turnip `cecc0e9`, `dynamic_input_attachments_used` forces `FLUSH_PER_OVERLAP_AND_OVERWRITE` (`tu_pipeline.cc:3783`, `tu_cmd_buffer.cc:5541`) plus `TU_CMD_FLAG_CACHE_INVALIDATE | TU_CMD_FLAG_BLIT_CACHE_CLEAN | TU_CMD_FLAG_WAIT_FOR_IDLE` (`tu_cmd_buffer.cc:8443`) on dynamic input-attachment draws, serializing multi-layer `1440×3120` passes under `TU_DEBUG=nocb`. Reverted so `0023`–`0026` stay on the proven `3.48 ms` path.

**Batch 6/7 feedback-loop visual corruption fixes (2026-12-02; phone-booted in S24 Ultra Batch 7):**
1. **Cross-pixel feedback barrier guard (`rt 0023` + `0025`, `render_encoder.rs`)**: `VK_DEPENDENCY_BY_REGION_BIT` only orders same-pixel reads (`[[color(n)]]` `draws.fetched` and `draws.own_pixel`), not cross-pixel sampled attachment reads (Liquid Glass refraction/blur, backdrop filters). `AttachmentReads` now tracks `cross_pixel_reads` and `feedback_barrier_plan` takes `FeedbackBarrierPlan::Split` (`self.ordered()?`) whenever `cross_pixel_reads` is true (both for `self.owed` and `0025`'s `clear_owed`, and in `ends_rendering`), keeping all `[[color(n)]]` framebuffer fetch passes at 0 splits (`tests::fetch` 4/4 on Intel Vulkan). **Proven on S24 Ultra Batch 7:** completely eliminated the speckled/stippled noise dots inside Lock Screen Liquid Glass clock digits (`backboardd RP enc +13423 inst +14976 split +1553 barrier +1553`).
2. **Turnip A750 dynamic feedback-loop GMEM early-exit bug (`userland/metal/turnip-dynamic-feedback-gmem.patch`, `userland/metal/build.sh`)**: On Adreno 750 (`has_coherent_ubwc_flag_caches == true`), `tu_emit_draw_state()` skips `TU_DYNAMIC_STATE_PRIM_MODE_SYSMEM` (`tu_pipeline.cc:4325`), so `vkCmdSetAttachmentFeedbackLoopEnableEXT(COLOR)` dirties `cmd->vk.dynamic_graphics_state.dirty` without setting `dynamic_draw_state_dirty` or `cmd->state.dirty`. When a later draw in the same pass reuses pipeline, vertex buffers, and push constants (elided by `rt 0024`), `tu6_draw_common()` (`tu_cmd_buffer.cc:8545`) returned early before updating LRZ, setting `cmd->state.rp.disable_gmem = true` (line 8631), or clearing `dynamic_graphics_state.dirty`, allowing a feedback-loop draw to execute in GMEM while sampling stale/unflushed SYSMEM. Guarded the early exit with `BITSET_IS_EMPTY(cmd->vk.dynamic_graphics_state.dirty)`.
3. **`iconservicesagent` jetsam cap (`RtSwitches.inc`)**: Dedicated `iconservicesagent` settings (`BLOCK_MIB=2`, `FREE_RESERVE_MS=300`, `IDLE_MS=100`, `TU_DARWIN_BO_CACHE_MB=4`, `TU_DARWIN_BO_CACHE_SMALL_MB=2`), dedicated `WidgetRenderer*` (`4 / 5000 / 5000`), and `4 / 1000` (default 250 ms idle age) for other daemons keep freed BO caches at `tuc 0M` while preserving `backboardd` (`5000 ms`, `96/16 MiB` BO cache) and `SpringBoard` (`8 / 15000 / 15000`).
4. **`--cfg m2v_gpu` test build fix (`rt 0015`)**: Initialize `format_slots: 0` in the `#[cfg(any(m2v_gpu, m2v_cpu_icd))]` `PipelineInner` helper in `pipeline.rs`.

**Batch 7/8 follow-up fixes for RenderBox path geometry and `iconservicesagent` jetsam (2026-12-03; phone-booted in S24 Ultra Batch 8):**
1. **Mid-screen horizontal static band (`y ≈ 1560`) across split feedback renderpasses (`userland/metal/turnip-dynamic-feedback-gmem.patch`)**: Folded `UniXNU/UniXNU` PR #332's `tu_renderpass_begin()` fix (`tu_cmd_buffer.cc:3148`) into `turnip-dynamic-feedback-gmem.patch`: `tu_cmd_render` clears `cmd->state.rp.disable_gmem` at renderpass end while `cmd->vk.dynamic_graphics_state.feedback_loops` persists across renderpasses in the same command buffer.
2. **Broken `RenderBox` vector/path geometry (Lock Screen `10:17` filled `0`/hourglass `:`/`7` wedge, `Clock` icon 12 black radial spokes to `(0, 0)`, `Safari` compass icon) (`userland/metal/rt/bridge/src/abi/shader.rs`)**: Disassembling `RenderBox-default.metallib` showed `path_interior_vertex` emits triangles `(origin, p1, p2)` and `path_interior_fragment` uses `gl_FrontFacing` to additively write `+1.0` (front) and `-1.0` (back) into `RG16Float` coverage so spokes and inner holes cancel `1 - 1 = 0`. In `NativeBridgeMetalFrontend.mm:4946` (`newDepthStencilStateWithDescriptor:`), `face(MTLStencilDescriptor *s)` reads properties directly off a `nil` `MTLStencilDescriptor *`, packing all zeros (`MTLCompareFunctionNever` instead of `Always`). `abi/shader.rs::stencil()` now maps an all-zero `NmbStencil` to `StencilDescriptor::default()` while preserving explicit `Never` descriptors with non-zero masks. **Batch 8 phone result:** Lock Screen clock rendered cleanly on initial display and tap, while turning blurry/broken when idle (fixed in Batch 9 below).
3. **`iconservicesagent` 28 MiB startup footprint (`rt 0027`)**: **Proven on S24 Ultra Batch 8:** `iconservicesagent` dropped from `<32 1` (`28 MiB`, 3× jetsam kills in 30 s) to `<32 0, <8 1`, running 258 s continuously (`drawn 7, zero 0, flat 0`) with 0 crash loops.

**Batch 9 fixes for remaining `metal2vulkan-rt`-only visual glitches (`y ≈ 1536` mid-screen band & idle Lock Screen clock corruption; 2026-12-03, host-tested only, not yet phone-booted):**
Diffing clean legacy `624bab3` (classic `VkRenderPass` + `InPlaceWrites` + per-read snapshot copies) against `metal2vulkan-rt` (`vkCmdBeginRendering`/`tu_CmdEndRendering2EXT` + `Form::Copied` + `0023`/`0025` dynamic feedback loop) identified four dynamic-rendering / feedback-loop bugs absent in `624bab3`:
1. **`tu_CmdEndRendering2EXT` dropped `renderpass_cache.pending_flush_bits` (`userland/metal/turnip-dynamic-feedback-gmem.patch`)**: Classic `tu_CmdEndRenderPass2` (`tu_cmd_buffer.cc:9886`) propagates `cmd_buffer->state.cache.pending_flush_bits |= cmd_buffer->state.renderpass_cache.pending_flush_bits` after `tu_cmd_render()`, whereas dynamic `tu_CmdEndRendering2EXT` (`tu_cmd_buffer.cc:9946`, used for 100% of `metal2vulkan-rt` render passes) omitted this line before `tu_reset_render_pass()`, discarding deferred cache cleans/invalidates accumulated inside dynamic rendering before subsequent `vkCmdCopyImageToBuffer` display scanout and follow-up passes.
2. **Dynamic rendering skipped `feedback_invalidate` BLIT-cache/UCHE flush (`userland/metal/turnip-dynamic-feedback-gmem.patch`)**: Classic `VkRenderPass` sets `subpass->feedback_invalidate` to emit `TU_CMD_FLAG_CACHE_INVALIDATE | TU_CMD_FLAG_BLIT_CACHE_CLEAN | TU_CMD_FLAG_WAIT_FOR_IDLE` before feedback-loop reads of 2D-blit `LOAD_OP_CLEAR` targets; dynamic rendering (`tu_flush_dynamic_input_attachments`, `tu_cmd_buffer.cc:8430`) checked only `fs->fs.dynamic_input_attachments_used` and missed `cmd->vk.dynamic_graphics_state.feedback_loops != 0`. Also hardened `tu6_draw_common()` (`tu_cmd_buffer.cc:8624`) to disable GMEM whenever `feedback_loops && !cmd->state.rp.disable_gmem` unconditionally. Verified all 40 Mesa patches apply cleanly on `mesa-droidvm cecc0e9`.
3. **Missing cross-pixel barrier after `0025` pre-moved attachments (`rt 0028`)**: With `0025` pre-moving colour attachments into `ATTACHMENT_FEEDBACK_LOOP_OPTIMAL_EXT` at `begin()`, `found.moves` is empty on the first cross-pixel read (Liquid Glass blur/refraction), so prior writes without an explicit `textureBarrier` (or after an in-pass `BY_REGION` barrier) left Adreno 750 CCU unflushed / UCHE stale across pixels. Added `cross_pixel_owed` + `feedback_barrier_owed()`.
4. **Unslotted argument-buffer / ICB attachment reads kept Turnip GMEM enabled (`rt 0028`)**: When a pass declared a colour attachment via `useResource:`/`useHeap:` and drew with `reads_unbound` or an ICB, `reads_attachment` stayed `false` (`vkCmdSetAttachmentFeedbackLoopEnableEXT(0)`), letting Turnip's autotuner flip that pass from SYSMEM to GMEM when idle (causing the Lock Screen clock to start normal, turn blurry/broken when idle, and snap back on tap) and skipping owed cross-pixel splits. Added `Declarations::attachment_read` to enable dynamic feedback loop (`COLOR`) and emit owed cross-pixel splits for `unslotted_read` draws.

**Batch 10b audit & follow-up fixes for `Clock`/`Safari` icons and intra-draw Liquid Glass overlap (`rt 0030` + `rt 0029` refinement; 2026-12-03, host-tested only, not yet phone-booted):**
1. **Missing `VK_EXT_rasterization_order_attachment_access` on color-fetching pipelines (`rt 0030`, `m2v-rt-check.rs`)**: Unlike legacy `624bab3`, `metal2vulkan-rt` never enabled `VK_EXT_rasterization_order_attachment_access` (`rasterizationOrderColorAttachmentAccess`) and left `VkPipelineColorBlendStateCreateInfo::flags = 0`. On Adreno 750 (`has_coherent_ubwc_flag_caches == true`), Turnip (`tu_pipeline.cc:4325,4395-4439`, `tu_cmd_buffer.cc:1186-1198`) reuses `pipeline->prim_order.state_gmem` for both GMEM and SYSMEM and emits `GRAS_SC_CNTL.single_prim_mode = FLUSH_PER_OVERLAP` only when `VK_PIPELINE_COLOR_BLEND_STATE_CREATE_RASTERIZATION_ORDER_ATTACHMENT_ACCESS_BIT_EXT` is set (otherwise `NO_FLUSH`). `RenderBox` (`uber_fragment`, `uber_resolve_fragment`, `spill_fragment` — `Clock` icon in `SpringBoard`, `Safari` icon in `iconservicesagent`, Lock Screen clock) and `QuartzCore` (`fc_framebuffer_fetch` — Liquid Glass in `backboardd`) fetch `[[color(0)]]` (`Draws::fetched`) across overlapping primitives within a single draw call; without `FLUSH_PER_OVERLAP`, Adreno 750 executes overlapping primitives out of order against stale UCHE/unflushed CCU. `0030` probes and enables `VK_EXT_rasterization_order_attachment_access` (kept out of `shader_enables()` so `DeviceProfile` and shader caches stay unchanged) and sets the color-blend flag strictly on pipelines with color attachments and `!draws.fetched.is_empty()`.
2. **`0029` active-attachment `Overs` state preservation (`rt 0029`)**: Replaced post-hoc `over::strip_active_images()` with `Overs::before_skipping()` + `Building::overs_owed_skipping()` so active open-pass attachment images are skipped in `uses()` and `backs()` *before* mutating `buffer_stale`, `image_stale`, `ahead`, or `backed` (fixing re-opened passes where a `reads_unbound` draw falsely cleared `buffer_stale` and recorded an unexecuted copy-back).

**Batch 12 Track A fixes (Metal-rt + Bridge + Turnip A750 + BO-cache sizing; 2026-12-03, host-tested only, not yet phone-booted):**
1. **Schedule strictly after `vkQueueSubmit2` (`rt 0031`)**: Eliminates 71–106 premature `RESOURCE_FLUSH` calls per 10 s caused by `submit.rs` firing `didSchedule` before submission / while held for room on `!presents()` IOSurface CBs.
2. **Fix `A8Unorm` `[[color(n)]]` double-swizzle (`rt 0032`)**: Skips `alpha_in_red()` on Set 1 `texture_fetches` (view already swizzles `(0, 0, 0, R)`) and bumps `SEMANTICS_VERSION` (`2309 -> 2310`).
3. **`render_encoder.rs` ordering & variant fixes (`rt 0018`, `0025`, `0028`)**: Read active word-bound variant `draws` in `draw_reaches`/`draw_aliases`/`ends_rendering`/`overs_after` (`0018`), require `single_subresource` for `SHADER_READ_ONLY_OPTIMAL` in `pre_feedback_move()` (`0025`), and unconditionally set `self.cross_pixel_owed = true` after every draw (`0028`).
4. **Bridge resource-alias tracking & `useResource` flags (`abi/{memory,texture,command}.rs`)**: `Used` now tracks underlying `MemoryKey` (`Root` inherited across views, overlapping `Host` IOSurface VA ranges, and `Block` buffer/heap ranges) plus depth/stencil resolve textures so `nmb_command_buffer_uses_{buffer,texture}` catches aliased IOSurfaces/views; `nmb_encoder_use_resource` preserves `SAMPLE` alongside `READ`/`WRITE`.
5. **Turnip Adreno 750 SYSMEM clear coherency and `FLUSH_PER_OVERLAP` prim-mode (`turnip-a750-sysmem-clear-coherency.patch`, `turnip-a750-sysmem-prim-mode.patch`, cleanly regenerated on `mesa-droidvm cecc0e9` for Batch 13; **host-tested and built only, not yet phone-booted**; the `BLIT_EVENT_STORE_AND_CLEAR` part stays in `turnip-gmem-mutable-swap.patch`)**:
   - `turnip-a750-sysmem-clear-coherency.patch`: flushes CCU before SYSMEM `tu7_emit_subpass_clear`, tracks `sysmem_blit_dirty` on `tu_cmd_state` (set on actual clears/blits, cleared on `TU_CMD_FLAG_BLIT_CACHE_CLEAN` and `tu_reset_render_pass`) so `tu6_sysmem_render_end` emits `FD_CCU_CLEAN_BLIT_CACHE` only on passes that actually dirtied the BLIT cache (avoiding overhead on `LOAD_OP_LOAD` and split passes), and records `TU_ACCESS_BLIT_WRITE_GMEM` + `blit_cache_cleaned = false` on `renderpass_cache` in `tu_clear_attachments_generic`, `tu7_generic_clear_attachment`, and `tu_emit_blit`.
   - `turnip-a750-sysmem-prim-mode.patch`: on Adreno 750 (`has_coherent_ubwc_flag_caches == true`), UBWC main and flag caches are hardware-coherent, so emitting A6xx's `FLUSH_PER_OVERLAP_AND_OVERWRITE` in Batch 12 regressed `backboardd` GPU time 3.5× (`3.3 ms -> 11.4 ms`, `over budget +203`). Rewritten to emit **`FLUSH_PER_OVERLAP`** (`0x3`) on `TU_DRAW_STATE_PRIM_MODE_GMEM` only for dynamic feedback-loop or dynamic input-attachment draws on pipelines without `raster_order_attachment_access` (leaving `rt 0030` pipelines on their built-in `FLUSH_PER_OVERLAP` and non-feedback draws on `NO_FLUSH`). **All 42 Mesa patches verified `git apply --check` in order on clean `cecc0e9` and compiled into `libvulkan_freedreno.dylib` (`16,738,224` bytes)**.
6. **Memory bloat, `WebKit.GPU` `udmabuf` churn, `GM` census, and shader deadline (`rt 0033`, `abi/{device,shader}.rs`, `RtSwitches.inc`, **host-tested and built only, not yet phone-booted**)**:
   - `rt 0033` + `RtSwitches.inc`: caps surplus idle pool bytes per class (`METAL2VULKAN_IDLE_MAX_MIB=96` / `2000 ms` in `backboardd` vs Batch 12's `35–37` idle blocks / `550–580 MiB` overhang; `48 MiB` in `WebKit.GPU`; `32 MiB` in `SpringBoard`; `16 MiB` in `WidgetRenderer*` / `MobileSafari` / default daemons; `4 MiB` in `iconservicesagent`) and raises `WebKit.GPU` `METAL2VULKAN_BLOCK_MIB` from `4 -> 16` so its `4–16 MiB` web tiles and WebGL targets pack into pooled `16 MiB` units instead of churning `145–187` dedicated `udmabuf` allocations per 10 s (`mean 2.3–3.7 ms`).
   - `abi/device.rs`: fixes `m2v_memory_census` word `[2]` (`GM u`) to sum `shared_placed_bytes + private_take_bytes + texture_block_bytes` instead of double-counting `texture_block_bytes` inside `private_placed_bytes`.
   - `abi/shader.rs`: raises translation deadline from `Budget::standard()` (20 s) to 60 s (`COMPILE_DEADLINE`) so complex QuartzCore/WebGL shaders (`fixed_vert_lph_spc`/`fixed_frag_lph_cph`) are not refused under multi-process CPU contention.

**Turnip descriptor-set alignment fix (2026-12-02, `userland/metal/turnip-descriptor-set-align.patch`, upstream Mesa `cd38201d`; phone-booted on S24 Ultra Batch 5):**
- Adreno hardware ignores the low 6 bits of bindless descriptor set base addresses (`TU_DESCRIPTOR_SET_ALIGNMENT = 64`), whereas pinned `mesa-droidvm cecc0e9` initialized `tu_descriptor_pool::bo_heap` at `TU_POOL_HEAP_OFFSET = 32` with size `bo_size + TU_POOL_HEAP_OFFSET`, allocated with alignment `1`, and left `alloc_high = true` after `tu_ResetDescriptorPool`, producing misaligned bindless descriptor sets (glitched app icons and glass clock digits on `metal2vulkan-rt` across Adreno 750 and 830). Wired into `userland/metal/build.sh` and `tools/oneios-tool/crates/oneios-ios/src/metal.rs` (39 Mesa patches total; verified on S24 Ultra Batch 5: `oneios-icons: 230 icons removed, now generation 2` redrew cleanly with `libvulkan_freedreno.dylib` CDHash `88ce5bf7`).

**Post-v0.1.54 S24 Ultra thermal & idle-thrash fixes (2026-11-29, host-tested; not yet booted on the phone):**
1. **Honor `idle_ms` in `nmb_device_trim_memory` (`abi/memory.rs`, `abi/device.rs`)**: `watchIdleMemory()` (kept alive under ARC since v0.1.47 `19713f13`) fires every 2 s calling `nmb_device_trim_memory(gDevice, 2000)`, which previously ignored `_idle_ms` and unconditionally freed every empty 256 KiB slab via `SmallPools::trim()` even between active frames. `SmallPools` now tracks per-slab `empty_since` and `trim_idle(idle_ms)` only evicts slabs idle for at least `idle_ms` (`0` remains immediate for memory pressure).
2. **Stop 2-second interactive reserve teardown and 20 s / 15 s BO cache churn (`RtSwitches.inc`, `CommandPoolRow.inc`)**: `RtSwitches.inc` gives `SpringBoard` `METAL2VULKAN_BLOCK_MIB=8` + `METAL2VULKAN_FREE_RESERVE_MS=15000` and other non-`backboardd` clients `4` + `5000` (keeping `iconservicesagent` well inside jetsam limits while avoiding synchronous `udmabuf`/KGSL alloc-free storms on 2-second reading pauses); `CommandPoolRow.inc` restores `30 s` idle BO cache trim (`sleep(30)`, `cacheTrim(30000)`).
3. **Scope `preExistingAnimation()` to `SpringBoard` (`DisplayLinks.inc`)**: restricts the unmarked pre-existing `CADisplayLink` 120 Hz fallback to `SpringBoard` alone so Safari, Photos, PosterBoard, and video players do not have unmarked 30/60 Hz links forced to 120 Hz fixed.

**Post-v0.1.49 fixes (2026-11-29, host-tested; not yet booted on the phone):**
1. **Per-process client GPU memory footprint (`rt 0019`, `abi/device.rs`, `RtSwitches.inc`)**: Live `v0.1.49` hit 698 GPU blobs / 2088 MiB peak (1572 MiB guest own, 25 MiB free RAM) and jetsam-killed `iconservicesagent` (`InactiveHard 15 MB` at `24.6 MB`, logging `GM p 2/80M u 18M e 2/32M`) because every Metal process eagerly allocated and kept forever a 16 MiB Private reserve, a 16 MiB Shared reserve, a 16 MiB `Places` empty texture block, and a 16 MiB `StagingRegion`. `rt 0019` adds `Footprint::parse`/`set` (wired in `abi/device.rs` from `METAL2VULKAN_BLOCK_MIB` clamped 1..=64 default 16 and `METAL2VULKAN_FREE_RESERVE_MS` default 0, preserving runtime purity for `tests::one_path`) and updates `m2v_memory_census` to divide idle units by the runtime's `block_len()`. `RtSwitches.inc` sets `METAL2VULKAN_BLOCK_MIB=4` (unless `/private/var/ngpu/debug/block-mib` exists) and `METAL2VULKAN_FREE_RESERVE_MS=2000` (`overwrite=0`) for all non-`backboardd` processes, keeping `backboardd` at `16 MiB` + warm reserve. On Intel Vulkan `abi_smoke`, allocation at the same checkpoint drops from 80 MiB to 12 MiB.
2. **Render-target `texture_barrier` without pass splitting (`rt 0020`, `abi/command.rs`, `metal.rs`)**: Live `v0.1.49` `backboardd` logged `RP enc +27941 inst +69671 split +41730 barrier +22229` because `textureBarrier` and `MTLBarrierScopeRenderTargets`-only `memoryBarrierWithScope:` called `RenderCommandEncoder::memory_barrier()`, which called `self.ordered()` on any prior buffer write. Added `RenderCommandEncoder::texture_barrier()` and weak C ABI export `nmb_encoder_texture_barrier`, routed from `NBRenderEncoder::textureBarrier` and render-targets-only (`(s & ~4) == 0`) `memoryBarrierWithScope:` (falling back to `nmb_encoder_memory_barrier` if weak symbol is null; empty scope is a no-op; buffer/texture scopes, `memoryBarrierWithResources:`, and compute stay on `nmb_encoder_memory_barrier`).
3. **Swizzle with `MTLTextureUsageUnknown` and converted XR/YCbCr textures (`rt 0021`)**: `usage_taken()` expanded `usage == 0` to include `SHADER_WRITE | RENDER_TARGET`, causing `own_checks()` to refuse any swizzled unknown-usage texture (`TextureSwizzleWithWrites`), and `new_xr_texture`/`new_ycbcr_texture` added internal `SHADER_WRITE` before `own_checks()` (and dropped read usage when caller usage was 0). Now unknown usage with a swizzle takes `SHADER_READ | PIXEL_FORMAT_VIEW`, converted textures check caller usage separately and keep identity swizzle on the internal storage write view, and unknown-usage XR/YCbCr textures retain read usage.
4. **Early `CAEnableIOSurfaceCompression=false` and full compression debug-option sweep (`RtSwitches.inc`)**: `CADeviceUseCompression` ignores `CA_DISABLE_*` debug options and checks `CFPreferences` `CAEnableIOSurfaceCompression` once per process (`CADeviceIsVirtualized=0` leaves it on otherwise, and `iconservicesagent`'s home is `/var/empty` with volatile per-user prefs). `RtSwitches.inc` now holds `CAEnableIOSurfaceCompression=false` (and `CAEnableFramebufferCompression=false` in `backboardd`) in the library constructor (only writing when not already false), sweeps every `CA_DISABLE_*` option containing `COMPRESS` or `LOSSY` (`LOSSY_TEXTURES`, `COMPRESSED_CG_IMAGES`, `FRAMEBUFFER_COMPRESSION`), and logs `block_mib`, `free_reserve_ms`, `ca_disable=N(names)`, and `iosurface_compression=off|on?` in `OneiOS rt switches:`.
5. **Idle 98 fps fix, `tuc` on `GM` rows, `mesa-work` patch stamp, and `native-metal-encode` QoS (`DisplayLinks.inc`, `CommandPoolRow.inc`, `userland/metal/build.sh`, `metal.rs`)**: `DisplayLinks.inc::preExistingAnimation()` now requires `min >= 20`, `max >= 120`, and `30 <= preferred < 120` so SpringBoard's idle `10..120/10` and `15..120/15` links keep their asked rate instead of redrawing a still home screen at 98 fps (`240% backboardd CPU`, `95 C`). `CommandPoolRow.inc` appends `tuc %lluM` to `GM` rows (splitting into two `GM` rows if > 63 chars for `streamText`) so Turnip's BO cache is visible on `rt`. `userland/metal/build.sh` hashes `adreno-compiler-inputs.json` and all Mesa patches into `build/mesa-patches.stamp` and auto-resets `mesa-work` on change. `metal.rs` removes `|| isRenderServer()` from `encodePriorityWanted()` so `backboardd`'s `native-metal-encode` runs at `QOS_CLASS_USER_INTERACTIVE` instead of fixed-priority `SCHED_RR` 54 (fixing XNU's 1 s fixed-priority spin fail-safe; `/private/var/ngpu/debug/encode-priority` still opts in).

**Post-v0.1.54 S25 Ultra / Adreno 830 fixes (issue #109 / backport `2c07baaf`; host-tested only on `metal2vulkan-rt`):**
1. **A8XX bindless descriptor invalidation (`userland/metal/turnip-a8xx-bindless-invalidate.patch`, `tools/oneios-tool/crates/oneios-tool/src/build_metal.rs`, `tools/oneios-tool/crates/oneios-ios/src/metal.rs`)**: On gen8 (`CHIP >= A8XX`), `SP_UPDATE_CNTL` (`0xab1f`) dropped its `CS_BINDLESS`/`GFX_BINDLESS` bitfields in favor of `SP_CS_BINDLESS_INVALIDATE` (`0xa9c0`) and `SP_GFX_BINDLESS_INVALIDATE` (`0xab08`), so `SP_UPDATE_CNTL(A8XX, .gfx_bindless = 0xff)` in `tu6_emit_descriptor_sets`, `tu_init_hw`, and `r3d_common` silently emitted `0` and failed to invalidate cached bindless descriptors across icon/glyph/texture switches on Adreno 830. Now emits `A6XX_SP_{GFX,CS}_BINDLESS_INVALIDATE(1)` on `CHIP >= A8XX` (preserving exact 2-dword draw-state size in `tu6_emit_descriptor_sets`, zero impact on S24 Ultra Adreno 750 / `A7XX`).
2. **A830 per-wave private memory doubling (`userland/metal/turnip-a830-double-pvtmem.patch`, backported from `2c07baaf` / upstream Mesa `791d6d0f`, `QCTDD10982019`; `tools/oneios-tool/crates/oneios-tool/src/build_metal.rs`, `tools/oneios-tool/crates/oneios-ios/src/metal.rs`)**: On `a8xx_gen1` (Adreno 830 only, `has_double_pvtmem_size_quirk = True`), hardware computes per-wave private memory addresses as if every wave were wave128, so `tu_setup_pvtmem` doubles `pvtmem_bo->per_sp_size` when `per_wave` is set (preventing waves on one SP from overwriting each other's register spills and local arrays, which caused glass clock block noise and missing/spiked Home Screen icon glyphs on SM-S938B). Strictly scoped to `a8xx_gen1` (zero impact on S24 Ultra Adreno 750 / `a7xx` or `a8xx_gen2`); `metal2vulkan-rt` stays the default bridge (43 Mesa patches total, all verified clean `git apply` on `mesa-droidvm cecc0e9`).

**Post-v0.1.48 stability & icon/graphics fixes (2026-11-28, host-tested; not yet booted on the phone):**
1. **Forward `MTLTextureDescriptor.swizzle` (`abi/texture.rs`, `metal.rs`)**: `24B156` `RenderBox` unconditionally sets `MTLTextureDescriptor.swizzle` (`{R,G,B,1}`, `{R,R,R,R}`, `{R,R,R,1}`, `{R,R,R,G}`) on icons, masks, glyphs, and ASTC assets, and the frontend previously dropped it. Added weak C ABI entry points (`nmb_texture_new_swizzle`, `nmb_texture_new_on_buffer_swizzle`, `nmb_texture_new_on_surface_swizzle`, `nmb_texture_new_linear_swizzle`, `nmb_heap_new_texture_swizzle`) so `NativeMetalObjects.h` stays ABI-compatible with the 624bab3 fallback while forwarding `d.swizzle` to `rt::TextureDescriptor.swizzle` across all texture creation paths (including `newTextureWithBytesNoCopy:`).
2. **Block-row `replaceRegion:`/`getBytes:` & 1D zero-stride (`metal.rs`, `abi/texture.rs`)**: `NBTexture::replaceRegion:` and `getBytes:` computed `length = row * r.size.height` (texel height), reading 4× past malloc allocations on 4×4 block-compressed textures (`ASTC_4x4_LDR` format 204 icons); now computes block rows `(height + bh - 1) / bh` via `dvmBlockFormat`. Also handles 1D `bytesPerRow == 0` in `abi/texture.rs` (`effective_length`) from exact `width * texel_bytes`.
3. **Turnip GMEM correctness patch + BO-cache teardown safety & memory cap (`turnip-gmem-mutable-swap.patch`, `turnip-idle-bo-cache.patch`, `CommandPoolRow.inc`, `RtSwitches.inc`, `build.sh`, `metal.rs`)**: Added `turnip-gmem-mutable-swap.patch` to the Mesa patch stack (fixing linear `view->is_mutable`, `tu_gmem_transfer_swap_fixup` on GMEM loads/stores, `tu_copy_image_to_image` `dst_image->layout[0].is_mutable`, `tu_attachment_unpadded`, and lazy-BO GMEM preference); serialized `darwin_stats_{state,dev}` with `darwin_stats_lock` before `dw_close_connection()` in `turnip-idle-bo-cache.patch`; fixed `CommandPoolRow.inc` skipping `GM`/`RP` rows on `rt` (`== 6` instead of `!= 6 continue`) and tightened idle BO cache trim to every 20 s (15 s idle age); bounded `backboardd`'s freed-BO cache to `48 + 12 MiB` in `RtSwitches.inc` (`TU_DARWIN_BO_CACHE_MB=48`, `TU_DARWIN_BO_CACHE_SMALL_MB=12`) to curb host KGSL `udmabuf` growth.
4. **Disable Apple-GPU QuartzCore compression (`RtSwitches.inc`, `abi/device.rs`)**: Because `CADeviceIsVirtualized=0` leaves `CADeviceUseCompression` on, `RtSwitches.inc` now sets `CA_DISABLE_LOSSY_TEXTURES=1` and `CA_DISABLE_COMPRESSED_CG_IMAGES=1` (via `setenv` and build-independent `CAGetDebugOptionEnvVariableName`/`CASetDebugOption`), and `abi/device.rs` answers `supportsLossyCompression=false` and `maxFramebufferStorageBits=512`.
5. **`cameracaptured` `rwppCornerResponseShort` + view aliasing + bridge fixes (`rt 0015`, `rt 0017`, `abi/shader.rs`, `indices.rs`)**: Admitted `RuntimeFact::StorageTextureNumericType` under `IdentityDomains` in `rt 0015` (clearing the second refusal on `rwppCornerResponseShort`); fixed `YCbCr`/`XR` parent-vs-view conversion aliasing in `rt 0017`; fixed `MTLBufferLayoutStrideDynamic` (`u64::MAX` -> `None`, not `Some(u32::MAX)`) in `abi/shader.rs`; fixed `Indices::sampler_ids` lock-drop race/leak and zero-caching on exhaustion in `indices.rs`.
6. **Shader priming log hygiene (`metal.rs`)**: `NBLOG` now honors `tQuietProblems`, and `PrimeShaders.h` skips `MH_MAGIC_64` Apple-GPU binary archives (`*_bin.metallib`) and `tile_*` functions, eliminating the 35 bogus `backboardd` priming refusal lines in `ioslog`.

**Post-v0.1.46 fixes (2026-11-28, host-tested; not yet booted on the phone):**
1. **YCbCr texture view storage descriptor fault & view format flags (`rt 0011`, `abi/texture.rs`)**: `Buffer::new_ycbcr_texture` previously stored `d.usage` without `SHADER_WRITE`, so any view of a YCbCr texture received no Set 1 binding 1 storage descriptor while `copied_over` still dispatched `ycbcr.dispatch` `imageStore` to `view.index` (a NULL/stale storage descriptor causing KGSL GPU page faults/resets). `stored_desc.usage` now keeps `SHADER_WRITE`, `copied_over` guards with `inner.stores()`, and `new_ycbcr_texture_view` updates `named.ycbcr` conversion flags when a view switches between `Converted`, `Srgb`, and `Codes`.
2. **XR10 texture views (`rt 0012`, `abi/texture.rs`)**: `new_xr_texture_view` now updates `named.xr`'s `encoding.srgb` when viewing a linear XR texture as `_sRGB` (or vice versa), `abi/texture.rs` propagates `xr_over` onto XR views, and `nmb_texture_replace`/`nmb_texture_get_bytes` refuse two-plane `RGB10A8_2P_XR10` CPU accesses cleanly instead of falling through to 8-byte `RGBA16Float`.
3. **Default Turnip mode `TU_DEBUG=nocb` (`RtSwitches.inc`)**: Reverted the forced `TU_DEBUG=sysmem,nocb` default on 8-bit displays back to `TU_DEBUG=nocb` (Turnip autotuner selecting GMEM or sysmem per pass with `turnip-gmem-mutable-swap.patch`), avoiding `sysmem,nocb`'s documented stale runs and garbled composited layers on Adreno 750. `oneios-sysmem=1` remains as an A/B override (`sheng-tu-debug=` overrides both).
4. **All 6 private device answers + 3D `depth_plane` + `cameracaptured` fixes (`abi/device.rs`, `abi/command.rs`, `rt 0015`, `rt 0016`, `metal.rs`)**: Answered `gpuCoreCount` (8), `maxVertexAmplificationCount` (4), `maxComputeThreadgroupMemory`, `isLargeMRTSupported`, `supportsComputeCompressedTextureWrite` (false), and `supportsConditionalLoadStore` (false) (`abi_smoke`: 79 answered, 0 refused); passed `slot.depth_plane` directly for 3D color attachments in `nmb_render_encoder_new`; added dynamic `StorageTextureFormat` compute variants (`rt 0015`, fixing `rwppCornerResponseShort`) and 1D/1DArray render pass attachments (`rt 0016`, fixing `RenderPassKind::TextureType`); added missing frontend selectors (`NBComputeEncoder globalTraceObjectID`, `NBFunction returnType`/`arguments`, `NBTexture isCompressed`).
5. **SpringBoard pre-existing animation display links (`DisplayLinks.inc`) & frontend/Mesa stability fixes (`metal.rs`, `turnip-clear-unused-sp-xs-bases.patch`)**: `DisplayLinks.inc` now raises unmarked pre-existing ProMotion animation links (`min >= 10`, `max >= 120`, `0 < preferred < 120`) to the panel rate while leaving 1 Hz clocks and fixed low-rate links (`32..32`) untouched. Staged frontend fixes in `metal.rs`: static `dispatch_source_t timer` in `watchIdleMemory()` (ARC was cancelling the idle trim timer immediately), per-command `IOSurfaceIncrementUseCount` for two-plane YCbCr surfaces in `backboardd`, `__waitUntilCompletedAsync:` for Swift async waits, `iosurfaceReadOnlyTextureAlignmentBytes` answering 16 (`iosurfaceTextureAlignmentBytes`) instead of 128, and `PrimeShaders.h::buildId()` keyed by Turnip's `-Dtu-build-id` (`OneiOSTurnipBuild.h`) instead of the dylib's per-link `LC_UUID`. Added Mesa gen8 patch `turnip-clear-unused-sp-xs-bases.patch` (`CHIP >= A8XX`, zero impact on S24 Ultra A750).

**v0.1.45 fixes (2026-11-28, host-tested; phone verification next):**
1. **Two-plane YCbCr / RGB video surfaces (`rt 0011`, `abi/texture.rs`, `abi/device.rs`)**: `backboardd` (2,011 `YCBCR84202P` refusals) and `CollectionsPoster` (538 `RGB84202P` refusals) still asked for two-plane YCbCr/RGB Metal textures over decoded video IOSurfaces even with `supportsYCBCRFormats=0`, leaving video black. Patch `0011` adds a self-contained Vulkan 1.3 compute shader (`ycbcr.rs`, `ycbcr_spv.rs`) matching Apple Silicon's 4:2:0 (9/3/3/1) / 4:2:2 (3/1) / 4:4:4 (1/1) chroma filtering and fixed-point BT.601/BT.709/BT.2020 video/full-range conversion, dispatched during `over::record_side` into an optimal `RGBA16Float` image. `supportsYCBCRFormats` and `supportsYCBCRPackedFormats` now answer `1` (PQ/XR/12-bit remain `0`), and `nmb_texture_new_view` maps YCbCr view formats to the `RGBA16Float` backing format.
2. **Intra-encoder memory barriers (`abi/command.rs`, `oneios-ios/src/metal.rs`)**: `NativeBridgeMetalFrontend.mm` implemented `NBComputeEncoder::memoryBarrierWithScope:` as a no-op and left `NBRenderEncoder`'s `memoryBarrierWithScope:afterStages:beforeStages:`, `memoryBarrierWithResources:count:afterStages:beforeStages:`, and `textureBarrier` unimplemented (silently swallowed by `NBObject::forwardInvocation:`). After a render pass's first `feedback_moves` transition, subsequent backdrop/composite draws reading the render target never set `self.owed`, omitting `vkCmdPipelineBarrier2` between color writes and fragment reads on Adreno 750 (`sysmem` CCU cache-line corruption during Home Screen/Settings/Safari page swipes), and compute encoders dropped intra-encoder barriers. `nmb_encoder_memory_barrier` now forwards all five selectors to `rt`'s `RenderCommandEncoder::memory_barrier()` and `ComputeCommandEncoder::memory_barrier()`.
3. **Sandbox-safe `RtSwitches.inc`**: `rtSwitches()` now still applies `TU_DEBUG=sysmem,nocb` when `sysctlbyname("kern.bootargs", ...)` is blocked by an app/daemon sandbox, and logs one `os_log` line (`OneiOS rt switches: ...`) recording the active `TU_DEBUG`, `dont_care`, and `queue_priority` values.

### DontCare stores and split passes (2026-11-28)

The owner's boot of v0.1.40 (2026-11-27, rt add-on, `oneios-dont-care=1`, then the default): garbage in the middle of
the screen while SpringBoard, Settings and Safari change pages. Read in rt's code at the pin:

- `pass.rs` `Target::info` fixes each attachment's store op as `vkCmdBeginRendering` records, and gives a rendering
  begun again (`resumed`) the load op `LOAD`. Its module documentation (lines 7-12) says why rt stores every action:
  "a pass may end its rendering before the encoder ends and begin it again, loading what it stored".
- `render_encoder.rs` `interrupt` ends the rendering, records, and begins it again with `resumed` true. Its callers:
  `ordered` (a memory barrier after a draw that wrote memory, or the barrier an attachment read owes), `feedback_moves`
  (a draw that reads its own attachment through a texture: the backdrop and blur reads of a compositor),
  `shadow_copies` (the same without the feedback loop), `results_owed` (a visibility result's copies) and
  `draw_reaches` (copies of a texture over a buffer, `crate::over`, before a draw that samples it). None of them is
  known as the rendering begins.
- rt 0005 made `DontCare` and `MultisampleResolve` stores `DONT_CARE`. On Turnip a `DONT_CARE` store writes no tile
  back to memory, so at a split the rendering before it is lost and the next one loads stale memory: the attachment
  holds garbage where the earlier draws were (for a stencil or depth attachment, the later draws test against
  garbage; for a multisampled one, the next resolve resolves stale samples over them). Whether the 624bab3 runtime's
  Droid-VM 0021 has the same fault at its own splits was not checked (that add-on is not the one releases ship).

Since Vulkan takes the store op at the beginning and rt cannot know there whether the encoder will split, the only
sound choice is to store: the bridge sets `dont_care_stores` only for `METAL2VULKAN_DONT_CARE_STORES=1` (boot word
`oneios-dont-care=1`, an A/B of the speed). The resolve itself is unchanged either way (`Target::info` names the resolve
view and mode whatever the store op). What it costs is Droid-VM 0021's figure, a 4x attachment's samples stored per
tile (37 ms against 9 ms for 64 blended full-screen 4x draws in gfxprobe); a 1x attachment's store is one tile write,
as every `Store` pass does. Keeping `DONT_CARE` soundly needs a rendering whose begin is recorded after its end is
known (each segment's draws in a secondary command buffer, the begin chosen at `interrupt` or `endEncoding`): not done.
`turnip-submit-split.patch` splits Turnip's kernel submissions only where a command buffer begins, never a pass.

Proof on the phone: the same transitions with no garbage band on the default (`oneios-dont-care=0` in xnuhost's
`switches:` line), and the band back with `boot-args-add=oneios-dont-care=1`; iOS's log (`oneios-tool phone pull-log`)
`oneios-gpu-text: backboardd[N] RP enc +E inst +I split +S barrier +B` with `S` above 0 shows that the render server's
passes do split. Not booted yet.

Not ported (with why): the in-place textures over host imports (NativeMetal 0014/0015: rt's copies of every
IOSurface's bytes; a larger change to rt's `over` path, to do once the phone shows its cost), the rotated textures
(Droid-VM 0011/0014: the iPhone's framebuffer may not be rotated; check), and the "check" rows above (on evidence only).

**5, the build.** `METAL_RUNTIME=rt userland/metal/build.sh` builds the same plug-in with this bridge: `stage` passes
`--rt` to `oneios-tool ios metal-stage-edit` (the plug-in script links the library `userland/metal/rt/build.sh ios` puts
in `build/adreno-metal-bridge/ios27` instead of building the old one) and appends `RtSwitches.inc`; its folders are
`out/metal-rt` and `out/userland-rt`. The plug-in imports the old runtime's telemetry weakly, so the bridge defines
`m2v_command_pool_census`, `m2v_placement_sites` and `m2v_pool_report` (answering nothing) and `m2v_memory_census`
(above). One boot add-on with the camera plug-in: `oneios-tool ios addon OUT --metal out/userland-rt/NativeAdrenoMetal.bundle
--camera out/userland/camera`.

The first-boot cost of re-translation (rt's cache keys are all new, so every pipeline is lowered and compiled again
once, then kept in the plug-in's cache directory): not measured on the phone. On the laptop (x86, one thread) the census
of QuartzCore and two CoreImage libraries took 0.11 + 0.05 + 0.14 s through Turnip's compiler (noop shim); the phone's
cores are slower and the real clients make many more variants than one per function.

**6, the fallback.** Both add-ons are kept: the rt one (release default since v0.1.38 in `scripts/release/release.sh`)
and the 624bab3 fallback (`--metal-legacy`, or standalone `userland/metal/build.sh` with `METAL_RUNTIME` unset); the Mac
stages either with `oneios-tool phone addon FILE` (docs/switches.md, "The Metal add-on").

## Milestone 3: the bridge on rt (tested on the laptop; in the rt add-on since milestone 5)

`bridge/src/abi/` implements all 184 C functions of NativeMetal's `NativeMetalBridge.h` and `NativeMetalObjects.h`
(b0d6a07) on rt, the ABI unchanged: `nm` of the static library against the headers' list, 184 and 184, none missing or
extra. The frontend's other bridge calls (`nmb_slowest_pass`, `nmb_memory_row`, `nmb_memory_top`, `m2v_placement_sites`,
`m2v_pool_report`) are weak in the plug-in or defined by the frontend itself.

What the bridge does that the old runtime did (rt's README, "What the consumer implements"):

| Piece | How |
|---|---|
| The driver | `driver.rs`: `dlopen` of Turnip's dylib, its `vk_icdGetInstanceProcAddr`, `Instance::from_driver` (rt 0001) |
| Indices | `indices.rs`: rt asks the consumer to number every texture and sampler (1..65,535 and 1..3,999), constexpr samplers one index per state |
| The retire gate | `abi/device.rs` `RetireGate`: what a released object leaves (an index, a small buffer's slot, a heap range) is handed out again only once every command buffer made before the release retired (rt's rule for indices; the bridge's for its own ranges) |
| Buffers | `abi/memory.rs`: more than 32 KiB, a block of its own; up to 32 KiB, a slot of a 256 KiB slab of one power-of-two size (256 B..32 KiB), so small buffers do not take rt's 64 KiB granule each; no-copy buffers are `import_host_memory` with Metal's deallocator as the import's release |
| Heaps | one block per heap and the bridge's first-fit placement for automatic heaps; heap textures' size answers rounded up to their alignment (NativeMetal 0017) |
| Textures | rt's, at the bridge's indices; Memoryless storage as Private (rt builds no Memoryless texture); the options word, rotation, framebufferOnly, isDrawable and purgeable state kept by the handle |
| Argument encoders | the translator's `ArgumentBufferLayout`, written by the bridge through the buffer's mapping (8 bytes an argument) |
| Reflection | the translator's, as the old bridge's JSON (the same code) |
| Binary archives | their additions make the state (rt's pipeline cache directory keeps it); a serialized archive is an empty file |
| Device answers | the old runtime's answers on the Adreno 750 (dumped on the laptop: 28 counts, 23 flags, the public queries), the Vulkan limits read where they depend on the device; `supportsFamily:` true for Apple1-3 and Common1-2 as before |
| Telemetry rows | rt's `Metrics` and `Gauges` where they count the same thing; the stage ring, allocation sites and no-copy remaps answer nothing |

Not made by this bridge (each call fails with its reason in `nmb_last_error`): 12-bit / PQ / XR YCbCr textures over a surface
(`supportsYCBCRFormats12`, `PQ`, `XR` answer NO; 8-bit and 10-bit SDR two-plane YCbCr/RGB formats are converted on the GPU by
rt 0011 (one image per surface, a code format's RGBA8 or RGB10A2, with rt 0049's opt-in words: the S25 Ultra's row) and rendered into by rt 0048 (unpacked codes; a packed one's pass is refused), and
Apple's extended-range RGB forms, the two-plane `RGB10A8_2P_XR10` among them, by rt 0012), CPU bytes
(`replaceRegion`, `getBytes`) of a two-plane `RGB10A8_2P_XR10` texture, sparse heaps, a tessellation factor scale other than 1, patches drawn with a
control point index buffer, blit option `RowLinearPVRTC`, pipeline states' resource IDs (0; rt refuses indirect command
buffers on Turnip anyway).

Tests on the build laptop (2026-11-24), `userland/metal/rt/build.sh check`, the Intel GPU through ANV and the direct path:

```
$ out/m2v-rt/target/release/abi_smoke /usr/lib/libvulkan_intel.so     # 35 checks through NativeMetal's headers
... 0 failed
$ out/m2v-rt/target/release/m2v-rt-check /usr/lib/libvulkan_intel.so --selftest --qc out/m2v-rt/metallibs/QuartzCore-default.metallib
selftest 0x0 (142 ms): compute_bad 0 render_bad 0 import_bad 0 qc functions 249 kernels 38 ok 3 failed, pairs 13 ok 8 failed
```

`abi_smoke` covers: the device answers (69 answered, 6 without an answer as before), small, large and no-copy buffers
(its deallocator runs once rt frees the import), the fixture's kernel and quad through the ABI's descriptors, getBytes and
replaceRegion, a view, a heap with a buffer and a texture, a sampler, a depth/stencil state, an argument encoder, a shared
event a command buffer signals, a fence, blits, the memory counts. The arm64e-apple-ios static library builds
(nightly-2026-11-03, `-Z build-std`, 1 min 36 s, 34 MB); it has not run on the phone.

Beyond NativeMetal's ABI (2026-12-09, the S25 Ultra camera, `docs/gpu.md`): `nmb_function_constant_count` and
`nmb_function_constant_at` (`abi/shader.rs`) answer a function's declared constants (name, `MTLDataType`, index,
required) from rt's `function_constants_dictionary`, read once a function; the frontend's `functionConstantsDictionary`
is made from them and declares them weak. `abi_smoke` checks them on the `fcfold` fixture, and the census reads every
function's dictionary (a refusal is a failure) and makes a function that declares constants specialized with each zero.

Known performance gap found while porting: rt makes a texture over imported host memory (every IOSurface: the render
server's client surfaces) an optimal image of its own and copies the bytes in and back once a submission (rt README,
`Buffer::new_texture`), which NativeMetal 0014/0015 had removed on the old runtime. To port (milestone 4).

## Issue #81: backboardd's blur over a wide-colour attachment (2026-11-27)

v0.1.36 was the first release made with `--metal-rt`, so it shipped this add-on. On an SM-S928B (issue #81, OneOS
0.5.97) backboardd aborted three times a boot ("Metal failed to build render pipeline"), launchd rebooted iOS
("critical process crashes: backboardd"), and xnuhost ended with a kernel panic. The refusal, cut in the crash report
at "at metada", read whole on the build laptop with the new `--pair` mode (Turnip a750, noop shim):

```
$ m2v-rt-check libvulkan_freedreno.so --pair metallibs/QuartzCore-default.metallib downsample_blur_vert_lph alpha_threshold_lph \
    BGRA8Unorm BGRA8Unorm_sRGB RGBA16Float A8Unorm R8Unorm R16Float BGR10_XR BGRA10_XR BGRA10_XR_sRGB BGR10_XR_sRGB RGBA8Unorm_sRGB
pair downsample_blur_vert_lph+alpha_threshold_lph MTLPixelFormatBGR10_XR (554) over: the translator made no pipeline of
  downsample_blur_vert_lph, alpha_threshold_lph: unsupported: Format; needs NotImplemented at metadata of entry
  alpha_threshold_lph, color attachment 0
  (the same for BGRA10_XR, BGRA10_XR_sRGB, BGR10_XR_sRGB)
pair downsample_blur_vert_lph+alpha_threshold_lph: 40 of 44 attachments made (each format plain, blended, alpha-masked, colour-masked)
```

rt refuses **every blend into Apple's extended-range forms** (`BGR10_XR`, `BGRA10_XR`, `RGB10A8_2P_XR10` and their
`_sRGB` twins) on every device (`metal2vulkan/src/lower/stage_io/extended_color.rs`, `plan`: "not implemented on any
device"), and every blend into its padded 10-bit forms (`RGB10A2Unorm_sRGB`, `R10Unorm_X6`, `RG10Unorm_X12`, their
`_sRGB` twins: `FramebufferFetch`); it makes no texture of them at all (`Gap::TextureFormat`). The 624bab3 add-on
blended them in the shader (NativeMetal 0012).

**The fix (the bridge, 2026-11-27): the rt add-on holds those forms in formats rt renders and blends**
(`bridge/src/abi/mod.rs`, `stored`): `BGR10_XR`(`_sRGB`) and `BGRA10_XR`(`_sRGB`) in `RGBA16Float` (`BGR10_XR` was in
`RG11B10Float` until 2026-11-28, which drops negatives), `RGB10A2Unorm_sRGB` in `RGB10A2Unorm`, `R10Unorm_X6`(`_sRGB`) in
`R16Unorm`, `RG10Unorm_X12`(`_sRGB`) in `RG16Unorm`. Textures, views, render pipeline attachments and the linear alignment go
through it; `nmb_texture_describe` answers the format asked for. The values are kept (floats keep values past 1), not
Apple's bytes. **That held only for the render server** (2026-11-28): the frontend withholds
`supportsExtendedXR10Formats` from backboardd but keeps it for the poster extensions (`MercuryPosterExtension`, ...),
so their lock-screen and wallpaper surfaces were XR IOSurfaces in Apple's bytes, read by backboardd through these
formats (and the two-plane `b3a8` ones refused): the S24 Ultra's glitches in transitions with this add-on on
v0.1.40-v0.1.44 (`oneios-dont-care=0` did not end them), none with the 624bab3 add-on, which decodes XR. v0.1.45
answered `supportsExtendedXR10Formats` false to every process as a stopgap; rt patch 0012 (below, "Apple's
extended-range bytes") converts those surfaces and answers it true again. On the laptop (Turnip a750, noop shim):

```
$ m2v-rt-check libvulkan_freedreno.so --pair metallibs/QuartzCore-default.metallib downsample_blur_vert_lph alpha_threshold_lph \
    BGR10_XR BGR10_XR_sRGB BGRA10_XR BGRA10_XR_sRGB RGB10A2Unorm_sRGB R10Unorm_X6 R10Unorm_X6_sRGB RG10Unorm_X12 RG10Unorm_X12_sRGB BGRA8Unorm
pair downsample_blur_vert_lph+alpha_threshold_lph: 40 of 40 attachments made (...)
$ ... the same with --raw (rt alone)
pair downsample_blur_vert_lph+alpha_threshold_lph: 29 of 40 attachments made (...)
```

the QuartzCore census unchanged (kernels 38 of 41, pairs 15 of 21), `abi_smoke` over ANV 0 failed, the bridge's unit
test of the mapping (`abi::tests`). v0.1.37 shipped the 624bab3 add-on while this was open; the next `--metal-rt`
release carries the fix. Not booted on a phone yet: the proof is backboardd with no `sheng-exit ... Metal failed to
build render pipeline` and SpringBoard (9 of 9).

`--pair LIB VERTEX FRAGMENT [FORMAT...] [--raw]` (a lasting tool): one vertex/fragment pair, which the name-matched census
never makes, built with a vertex descriptor from the vertex function's own `[[attribute(n)]]` list (buffer 30). Each
format (a Metal name with or without `MTLPixelFormat`, or its number; none given: all 301) is tried plain, with Core
Animation's premultiplied "over" blend, alpha-masked and colour-masked, held as the plug-in holds it (`--raw`: as rt is
asked), and every refusal is printed whole.

## Apple's extended-range bytes (rt 0012, 2026-11-28)

The owner: support XR, do not withhold it. v0.1.45's stopgap (`supportsExtendedXR10Formats` false to every process)
hid the format; **rt patch `0012-xr-extended-range-textures.patch` converts it.** A texture of an extended-range form
over a buffer or a surface (`Buffer::new_xr_texture`, from the bridge's `over_buffer_xr`: `nmb_texture_new_on_buffer`,
`nmb_texture_new_linear` and `nmb_texture_new_on_surface`, the two-plane `b3a8` with its plane 1 as `XrPlanes`) holds its
texels in an optimal `RGBA16Float` image of its own with a storage view (it takes a shader-write index), and where rt's
copies over buffers (`crate::over`) would copy bytes, a compute pass (`xr.rs`, `xr_convert.comp`, precompiled to
`xr_spv.rs`) **decodes** Apple's bytes into the image before the GPU reads it and **encodes** the image back after a
command wrote it (at the segment's end, and before a command that reaches the buffer), so CoreGraphics, the CPU and every
other process see Apple's encoding. The copy back now dispatches too: `over::record` and the two copy-back sites of
`command.rs` forget the bound compute pipeline and push constants after it.

The encodings (`xr.rs`'s header; rt's own `metal::format::ExtendedRange` table of Metal's answers, and Apple's
`MTLPixelFormat` reference for the bit order):

| Form | Bytes | Value |
|---|---|---|
| `BGR10_XR` | one LE word: blue bits 0-9, green 10-19, red 20-29; 30-31 unread, written as ones | colour `(c - 384) / 510`: 384 → 0.0, 894 → 1.0, 0 → -0.752941, 1023 → 1.252941 (Apple quotes 1.25098, code 1022); alpha 1 |
| `BGRA10_XR` | four LE 16-bit fields blue, green, red, alpha, each code in bits 6-15, bits 0-5 written 0 | colour as above; alpha's code clamped to [384, 894], [0, 1] |
| `RGB10A8_2P_XR10` | plane 0 of `BGR10_XR` words, plane 1 of alpha bytes (`b / 255`) | colour as above |
| `_sRGB` twins | as their twin | the colour value is extended sRGB: read to linear by the sRGB transfer of its magnitude, sign kept; written back the other way |

A write clamps the value to `[-384/510, 639/510]` (NaN as 0) and stores `roundEven(v * 510) + 384`; every code of each
channel goes through the image's `half` and back to itself (`xr::tests`, all 1024 codes, sRGB too). `stored` holds
`BGR10_XR` in `RGBA16Float` now (negatives kept), as the converted image is, so pipelines' attachments and views agree.
A GPU texture of `BGR10_XR`/`BGRA10_XR` (`_sRGB`) takes and gives Apple's bytes on the CPU too: the bridge's
`replaceRegion`/`getBytes` decode them into the halves rt holds and encode them back (`xr_replace`, `xr_get`; over a
buffer they write and read the buffer itself), and `requiredLinearTextureBytesPerRow` counts Apple's texel (4 or 8 bytes).
The device answers `supportsExtendedXR10Formats` true again; the frontend still withholds it from backboardd, whose
framebuffer is 8-bit.

Tested on the build laptop: `build.sh test` (rt's unit tests with `xr::tests`: the known codes, every code's round trip
through the image, the texels' bytes, `half` rounding), `build.sh check` and `abi_smoke` over ANV (a `BGR10_XR` texture
over a buffer of Apple's bytes reads (1.0, 0.0, -0.752941, 1.0); a blit into it leaves codes 384/894/639 in the buffer;
a `BGRA10_XR` GPU texture's `replaceRegion` and `getBytes` return the same Apple bytes), `m2v-rt-check --selftest`, the
bridge's unit tests. **Not booted on a phone.** What proves it there: `supportsExtendedXR10Formats` true for the poster
extensions, no `extended-range texture over a buffer` refusals in `ioslog`, the `b3a8` surfaces made (no `RGB10A8_2P_XR10
... not made` line), and page transitions and the lock screen with no garbage. Left: a blit between an XR texture and a
buffer copies the `RGBA16Float` rt holds, not Apple's bytes (no caller seen). Views of an XR texture over a buffer
propagate `xr_over` and update `encoding.srgb` (`19713f13`), and two-plane `RGB10A8_2P_XR10` CPU `replaceRegion`/`getBytes`
refuse cleanly.

## Issue #86: the same abort on v0.1.38, from the image's old plug-in (2026-11-28)

The reporter of #81 booted v0.1.38 (git `686ac41`, the bridge's fix above) on the same SM-S928B and 24A446 image, and
backboardd aborted three times with the same cut message (`... alpha_threshold_lph: unsupported: Format; needs
NotImplemented at metada`). **The cause was not rt or the bridge: the plug-in that ran was v0.1.36's.** An image keeps
the plug-in its Data seed was made with (`/private/var/oneios/addons/Extensions`), and nothing replaced it: the log has
`oneios-gpu-addon: boot addon: -1 files (-1 none)`, the same `data.seed` (1202 MiB, checkpoint xid 15) as the #81
boots, and a Data store carried on from them (xid 300 then 420; a new seed starts the store over, image-format.md 5).
v0.1.38's plug-in builds this pair for every format the bridge holds (`--pair` over all 301 formats, Turnip a750,
noop shim, 2026-11-28): the only refusals of the `needs NotImplemented at metadata` kind left are the "over" blend into
`RGB10A8_2P_XR10` and `RGB10A8_2P_XR10_sRGB` (two planes, not mapped by `stored`), which backboardd's 8-bit
framebuffer has no reason to use [I: not seen in any log].

**The fix** (xnuhost and the release, gpu.md "A runtime update brings its plug-in"): the release packs each plug-in
also as the runtime's boot addon (`kernel/gpuaddon`, `kernel/24B156/gpuaddon`), and xnuhost gives it to the kernel
when the image set has none of its own and the plug-in's `oneios-target` names the set's build, so the kernel writes
the runtime's plug-in over the seed's at every boot.

**v0.1.42 boot on SM-S928B (2026-11-28, iOS 27.2.1 24B156, takeover):** the boot addon worked (`gpuaddon:
/data/runtime/kernel/24B156/gpuaddon: 9517872 bytes, 2 CDHashes trusted`, `oneios-gpu-addon: boot addon: 5 files, 5
written`), making this the first boot where the 24B156 image ran `metal2vulkan-rt`. `backboardd` still aborted three
times on `spec=Pb3a8BsovXmw_TaltA3Xhf_Isrc` (`downsample_blur_vert_lph` + `alpha_threshold_lph`: `unsupported: Format;
needs NotImplemented at metada`), and `launchd` triggered shutdown at +66.8 s. `'b3a8'` is `MTLPixelFormatRGB10A8_2P_XR10`
(the exact two-plane XR10 format `abi::stored` had skipped above). `abi::stored` now also maps `RGB10A8_2P_XR10` /
`RGB10A8_2P_XR10_sRGB` to `RGBA16Float` (same 8 bytes/texel as rt's `R32G32_UINT`, with hardware blending and alpha)
and `R16Bfloat`/`RG16Bfloat`/`RGBA16Bfloat` to `R16Float`/`RG16Float`/`RGBA16Float`; `nmb_device_linear_bytes_per_row`
reads `pixel_format_info` of the stored format; and `nmb_texture_new_on_surface` allows single-plane views (such as
NV12 video planes) over 2-plane IOSurfaces instead of rejecting whenever `chroma_bytes_per_row != 0`.

**v0.1.43 boot on SM-S928B (2026-11-28, iOS 27.2.1 24B156, takeover):** `backboardd` no longer aborted, `SpringBoard`
started, and `oneios-display` accepted swaps 1..129, **but every frame was all black** (`backboardd fences 1`, then `0`
thereafter). `ioslog` showed three bridge bugs:
1. **`minimumLinearTextureAlignmentForPixelFormat:` returned Turnip's 512-byte linear image pitch rounding** (`abi/device.rs`),
   so `backboardd` logged `Failed to allocate MTLTexture from IOSurface 0x2. Row bytes (5888) not 512 aligned` and
   `IOSurface 0x1. Row bytes (5760) not 512 aligned` on every frame and never rendered into its display framebuffer.
   `rt`'s `Buffer::new_texture` takes any whole-texel pitch (and uses its optimal-image over-copy path for every
   `import_host_memory` IOSurface anyway); the bridge now answers 16 bytes for every uncompressed colour format (matching
   Apple Metal and the old runtime) and refuses compressed/depth/stencil formats.
2. **`reached()` gave texture indices to depth/stencil `RENDER_TARGET`-only textures** (`abi/texture.rs`), which `rt`
   refuses (`a texture no shader reaches takes no index`) — 932,353 refusals across `iconservicesagent` (554k),
   `SpringBoard` (347k, causing hangs and a crash), `CollectionsPoster` (30k), `MapKit` (whose missing depth target then
   failed `AttachmentFormats`), and `MercuryPosterExtension`. `reached(pf, usage)` now excludes depth/stencil formats when
   only `RENDER_TARGET` is set, matching `rt`.
3. **`no_copy` failed when `length` was not a multiple of 4096** (`abi/memory.rs`, e.g. `iconservicesagent` importing
   52224 and 210944 bytes in 16 KiB pages). `no_copy` now rounds the `import_host_memory` window out to 4096-byte
   boundaries (strictly within the OS pages `[pointer, pointer + length)` already occupies) and places the `rt::Buffer`
   at the exact `(offset, length)`.

**v0.1.44-test boot on SM-S928B (2026-11-28, iOS 27.2.1 24B156, takeover, `display=drm`):** the three fixes above ended
the black screen (`guest ready: first frame with content`, up to 101.3 fps, `p50` 8.4 ms, 0 alignment/fmt-260/no-copy
errors, 0 `backboardd` crashes), and exposed four more runtime/bridge faults fixed here:
1. **Stuck screen after KGSL GPU reset (`rt 0009`)**: at +297.7 s `backboardd` queue 1 hit a KGSL reset
   (`kgsl_note_reset: queue 1: the GPU was reset with this context guilty`; `GPU_COMMAND failed: Resource deadlock would
   occur`). `complete::run` called `vkWaitSemaphores(..., u64::MAX)`, so Mesa's `vk_common_WaitSemaphores` never returned
   to call `vk_device_check_status()`, `DeviceLost` (code 11) never reached `endRenderServerAfterGpuLoss()`, and
   `backboardd` stayed frozen instead of restarting. `0009-complete-poll-device-lost.patch` waits `LOSS_POLL` (100 ms)
   while GPU work is in flight (still sleeping on `Condvar` when idle).
2. **`iconservicesagent` 15-crash loop (`abi/device.rs`, `abi/shader.rs`)**: `supportsFloat16BCubicFiltering` answered
   `true` while `rt` refuses `SamplerMinMagFilter::Cubic` (`Gap::CubicSampler`, 18 refusals). The bridge now answers
   `false` to `supportsFloat16BCubicFiltering` and clamps `SamplerMinMagFilter::Cubic` to `Linear` in `nmb_sampler_new`.
3. **1,013 `YCBCR84202P` refusals during Safari video playback (`abi/device.rs`)**: `supportsYCBCRFormats12` answered
   `false`, leaving `_MTLDevice`'s `supportsYCBCRFormats` / `supportsYCBCRPackedFormats` / `PQ` / `XR` answering `YES`
   for `Apple3`. All six selectors now answer `false` so CoreAnimation uses separate `R8Unorm` + `RG8Unorm` planes.
4. **Center-of-screen glitch on 8-bit BGRA page transitions (`RtSwitches.inc`) & Adreno large constants (`rt 0010`)**:
   `RtSwitches.inc` now sets `TU_DEBUG=sysmem,nocb` on 8-bit BGRA displays (when `oneios-display-wide=1` and
   `oneios-gmem=1` are not set, still overridable by `sheng-tu-debug=`), avoiding Turnip GMEM tile/feedback-loop
   corruption on Adreno 750; `0010-adreno-large-constants-to-blob.patch` ports OneiOS's Adreno fixes `0101`/`0102`
   (runtime-indexed constant tables > 4 KiB to the constant blob, and cast/constant-GEP blob pointers) into `rt`.

Not the cause either: the conformance list's `padded-fetch-*` refusals (`known-gaps-rt.tsv`, "at metadata of entry
pfx_fetch_read, argument 1": a fragment function that reads its padded attachment). `alpha_threshold_lph` does not read
its attachment (its refusal names no argument), and through the bridge the padded forms are held in `R16Unorm`,
`RG16Unorm` and `RGB10A2Unorm` (`stored`) [I: a fetching pair over them not tried]; those rows stay rt's own gaps.
