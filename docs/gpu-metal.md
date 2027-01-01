# Metal plug-in build and integration history

[Graphics and display](gpu.md) · [Device coverage](../README.md#devices)

These notes record the earlier plug-in, shader fixes and cache investigations. Check the [installed graphics path](gpu-paths.md) and [build guide](building.md) before using a command or assuming a default.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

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
in use only from commit to completion (`ONEIOS_SURFACE_USE`), implement `__waitUntilCompletedAsync:` for Swift async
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
| `libvulkan_freedreno.dylib` | `external/mesa-droidvm` cecc0e9 (Droid-VM/mesa, `droidvm`) + the 30 patches listed in Droid-VM-UniXNU `scripts/data/adreno-compiler-inputs.json` (`patches/mesa/`: `turnip-darwin-kmd`, `turnip-darwin-virtgpu`, ...), then this project's 13 patches (`userland/metal/`: `trace-turnip-init.patch`, `turnip-idle-bo-cache.patch`, `turnip-submit-split.patch`, `turnip-clear-unused-sp-xs-bases.patch`, `turnip-a8xx-no-fs-tex-prefetch.patch`, `turnip-a8xx-bindless-invalidate.patch`, `turnip-a830-double-pvtmem.patch` — Mesa `791d6d0f` QCTDD10982019 per-wave private memory doubling on `a8xx_gen1` / Adreno 830 only — `turnip-gmem-mutable-swap.patch` — including disabling `BLIT_EVENT_STORE_AND_CLEAR` on non-mutable swapped linear views — `turnip-darwin-lazy-mappable-and-ro.patch`, `turnip-descriptor-set-align.patch`, `turnip-dynamic-feedback-gmem.patch`, `turnip-a750-sysmem-clear-coherency.patch` — SYSMEM CCU flush before `tu7_emit_subpass_clear` and conditional `FD_CCU_CLEAN_BLIT_CACHE` at `tu6_sysmem_render_end` when `sysmem_blit_dirty` is set — and `turnip-a750-sysmem-prim-mode.patch` — dynamic `FLUSH_PER_OVERLAP` override on `TU_DRAW_STATE_PRIM_MODE_GMEM` for non-raster-order dynamic feedback/input-attachment draws on Adreno 750; appended to the staged list by `ios metal-stage-edit`, 43 patches total) | meson cross build, `-Dvulkan-drivers=freedreno -Dfreedreno-kmds=darwin`, release. Its 5633 weak flat-namespace imports are bound to the image itself (`macho-weak-self-binds.py`) |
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
