# Reims overlays for Android

[iDroid PR 4631](https://github.com/tiann/iDroid/pull/4631) pins
[Reims 3b899cbd](https://github.com/steelbrain/reims-vgpu/commit/3b899cbdf39314775630789ea9969b660c89e82a).
The GPU builder enables Linux configuration sites for Android, applies all 55 patches
in [iDroid manifest order](https://github.com/tiann/iDroid/blob/1a7bdada05131e92e64c99215f5cbeb6381c6528/gpu/patches/reims-vgpu/series),
then the numbered patches here, then the three
[userland patches](../../../../userland/metal/ikernel-patches/reims-vgpu).
The gaps in the numbering keep earlier patch references stable. The [December 26 replay](../../../../docs/port-handoff/gpu-patches.md)
keeps the local queue policy and precompile budgets. Warm-up waits on Reims' shared idle
condition and supplies the library marker sequence when replaying shader dependencies.

[0029](0029-android-require-hardware-metal.patch) handles automatic profiles with
`ONEIOS_REQUIRE_METAL=1`. Reims filters Vulkan candidates before selecting a
device and confirms hardware device creation to the GPU host through
`rvg_android_hardware_gpu_opened`. The GPU host checks that result during the
[startup handshake](../../PROTOCOL.md#automatic-profile-startup). The existing
Vulkan capabilities and queue requirements still apply. Build both components
with `oneios-tool build ikernel gpuhost gpu --gpu-parts sources,lib`.

| Previous OneiOS patch | Where the change now lives |
| --- | --- |
| [0008](https://github.com/akshaynexus/OneiOS/commit/94dbe309) | Manifest entry 20 tracks copied buffers in runs of sync chunks. It also preserves pending Managed range indices through a refused commit and retry. |
| [0009](https://github.com/akshaynexus/OneiOS/commit/28466cb0) | Manifest entry 21 delivers IOSurface shared-event notifications on the registered queue, including the listener tests. |
| [0010](https://github.com/akshaynexus/OneiOS/commit/217a6cfc) | Reims implements Main10 sampling and checks Metal's recorded bounds. The remaining local patch requires exactly two planes for format 505 and tests full-range BT.709 and malformed surfaces. |
| [0020](https://github.com/akshaynexus/OneiOS/commit/e3f99e25) | Reims already uses 64-bit allocation IDs throughout the pool and fault records, including an atomic 64-bit test allocator. It also uses the surface constructor and staging-region counters. |

Patches 0003 and 0013 retain KMS refresh and the per-draw transfer tag. Patch
[0002](0002-ios-withhold-xr10-from-render-server.patch) withholds `supportsExtendedXR10Formats`
only from `backboardd` (keeping the render server off two-plane XR10 blends on Turnip while
allowing `Weather`, poster extensions, and other apps to use supported XR10 formats; host-tested
only, not phone-booted). Patches 0006 and
0007 preserve the guest queue count and the host's extra command-buffer slots for all priority
classes. Upstream thread initialization runs before OneiOS assigns `rgfx-*` names and CFS
priorities to Android control, queue and lane workers. The frame scheduler uses those names to
distinguish compositor work from shader compilation. Patches 0016 through 0019 and 0021
preserve Turnip heap reclamation and speculative compile limits alongside the new host memory
limit and wake-path scheduling hooks.

Patch [0022](0022-ios-preflight-private-xr-srgb-textures.patch) asks the host about
private, device-placed BGR10_XR_sRGB scratch images before allocating an object.
For a cached IOSurface that needs a storage image it checks both the backing
image and the alternate buffer view. Both must be refused before returning nil.
At this pin the heap query and standalone create share the same format conversion
gate. Revisit this check if dedicated images gain support independently of heaps.
Only explicit refusals are cached for creation. The key includes the descriptor
and the cache belongs to the device serializer.

Patch [0023](0023-ios-decode-xr-capture.patch) handles a refused single-plane
`w30r` wallpaper capture in SpringBoard. It reads the packed XR codes and
uses Metal2Vulkan's signed sRGB lookup values in a GPU compute pass, producing
a private half-float texture before filtering. The consumer's command buffer
orders this work after its earlier waits and writers. The shared surface is
still the source. A failed pipeline creation leaves the original refusal intact.

Patch [0024](0024-apply-queue-policy-after-decoder-hints.patch) keeps the
upstream decoder priority hint for untagged work. Tagged lanes apply the
queue priorities from 0007 after the hint, including on worker restart.

Patch [0025](0025-android-turn-the-direct-window.patch) turns the guest's
picture 90 or 270 degrees clockwise in the direct window's existing
full-viewport pass with turned texture coordinates, adding no pass, copy or CPU
work. The host sets the turn with `rvg_android_set_panel_turn` before it
creates the device, and the window's layout and the mode offered the guest
exchange their sides. Without a turn every path is as before.

Patch 0003 of the [userland patches](../../../../userland/metal/ikernel-patches/reims-vgpu) keeps one
OneiOS choice on top of [iDroid #3422](https://github.com/tiann/iDroid/pull/3422). Upstream shows a
present once its writers are submitted to the GPU on every device. On Android, OneiOS does so
only where xnuhost sets `IKERNEL_QUEUE_DISPLAY=1`. Since the December 19 update it does on every
phone, unless `ikernel-features` has `-queued-present`. The upstream change replaces the earlier
OneiOS 0003, which queued window reads behind accepted GPU writers. The Rust GPU host now sends the
frame signal (`RgfxPresentSurfaceWait`), which the patch's own comment still calls unused. Patches 0013, 0016 and 0018 were rebased onto the 19 new
manifest entries, and 0017 merges one import line. The others needed fresh context only.

Source preparation from the iDroid ab9709aa pin produced tree `360128a9dc36742aa85f364e3ad8c3daf0426d2a`
after the manifest and `da97ad8c9d8fab8f788aee65d82845512cf8026b` after all 78 patches.
The 225b97ce pin adds eight manifest entries. Our patches apply unchanged, and all 87 end at tree
`9682cce0678d011060a02c8fac348ed2b3dd61dc`.
The replay checks source preparation only. See [GPU validation](../../../../docs/gpu.md)
for device results.

The December 21 manifest supplies both halves of [iDroid #4099](https://github.com/tiann/iDroid/pull/4099).
Reims entry 56 replaces local 0026, paired with Metal entry 90 in place of 0032.
0010 retains the Main10 two-plane checks and 0013 scopes the KMS transfer to the actual draw.
0027 checks the swapchain format suffix. 0028 verifies the host-memory fallback by checking
the copy and both directions of a blit. Host-tested with isolated Vulkan tests on Radeon, not booted.

[0034](0034-android-selective-pipeline-warmup.patch) bounds the optional
pipeline journal's recording queue and replaces the GPU host's force/full-journal
replay with one request-scoped, deadline-bounded pass over an explicit
`hot.list`. It validates replay dependencies, reports skipped/deferred work
separately from fully finished creates and optionally records keyed first-use
waits. See [opt-in iKernel pipeline warmup](../../../../docs/booter.md#opt-in-ikernel-pipeline-warmup).

### Experimental wallpaper poster admission (Android iKernel)

[0037](0037-android-opt-in-poster-admission.patch) tests an alternative to letting a
busy wallpaper producer start a burst of whole command buffers while SpringBoard or
BackBoard is drawing. Existing 0006/0007 part budgets and queue priorities stay in
place. **Off by default on all phones.** To opt in, set `REIMS_VGPU_POSTER_PACING=1`
in the iKernel GPU host's launch environment (inherited from the supervisor).
Unset it and restart the session to revert. No guest image or cache change is needed.
The GPU-host log prints `experimental poster admission enabled` once per graphics
device when the option is active; this is not proof a guest used a tagged queue.

Only the native host's tagged poster queue is paced, per lane: the minimum interval
between admissions is 33 ms, or 100 ms if a tagged compositor job started in the
last 250 ms. Compositor activity is not an input or gesture signal. The first job
does not wait. Workers recheck eligibility before dequeue and release the FIFO
lock while waiting. Closed lanes and a device in reset or settle drain without
new pacing waits. A worker already sleeping rechecks after at most one configured
interval, rather than adding an interval per queued job.
The service thread, including its no-worker fallback, never sleeps for poster pacing.
Command-buffer admissions are not displayed frames. A live wallpaper can look less
fluid, and a compositor depending on that wallpaper's output can still stall.

This is a contention experiment prompted by S26 Ultra reports, not a measured
wallpaper FPS fix. For a device comparison, keep the runtime, wallpaper and starting
temperature matched; repeat the same marked gesture with the option off/on. Compare
foreground frame deadlines separately from visible wallpaper motion, and verify a
static-wallpaper control and normal session return.

### Select changed GPU writeback bytes eight at a time

[Patch 0041](0041-select-changed-bytes-in-one-word.patch)

Reims compares eight bytes together when reconciling copied buffers.
It writes only the changed bytes that the other side has left untouched.

### Distribute large GPU writebacks across disjoint Android memory ranges

[Patch 0042](0042-join-large-writebacks-on-disjoint-page-ranges.patch)

For contiguous file mappings, Android merges runs of at least 256 KiB
on the completion thread and up to three helpers. All ranges finish before
the baseline lock is released. Potentially aliased mappings stay ordered.

### Merge only writable buffer slots on Metal compute dispatch

[Patch 0043](0043-merge-only-writable-compute-slots.patch)

Compute dispatches use the shader's writable slots to limit writeback
within a shared allocation. Unbound writes still cover every slot.
A host regression with a 4 KiB output reduced completion comparisons
from 270,336 bytes to 4,096 bytes.

### Android memory pressure

[0038](0038-android-reclaim-idle-memory-and-jemalloc.patch) exports the optional
`uint32_t rvg_android_reclaim_unused(void)` from the Android arm64 and x86-64
library. Call it from the GPU host's pressure worker. The return value has two
independent bits.

| Bit | Set when |
| --- | --- |
| 0 (1) | The existing device accepted a new [Metal2Vulkan idle pass](../metal2vulkan/README.md#idle-memory-under-host-pressure). The pass runs asynchronously. |
| 1 (2) | The library's own prefixed jemalloc returned success for `arena.4096.purge` (all arenas). |

The call skips missing, busy or closing devices and leaves pending passes alone.
It drops the device and pool locks before purging jemalloc, even when no pass
was queued. The allocator call can take time. Neither bit measures bytes freed.
The host still purges bionic separately for the Android driver. This call cannot
enlarge the guest's shared region or release live allocations.

Rebuild with `oneios-tool build ikernel gpuhost gpu --gpu-parts sources,lib`.
In the prepared Reims tree on Linux x86-64, run
`RVG_COMMITTED_METALLIBS=1 cargo test --locked --lib --no-default-features -p reims-vgpu-c -p reims-vgpu-vulkan pressure_ -- --test-threads=1`
to check the no-device purge and the unopened and busy device paths.
An isolated Linux x86-64 test on lavapipe returned 2 before opening the device,
3 with the device open and 2 after release. The Android arm64 debug library
linked with the export and a local `_rjem_mallctl`. A subsequent SM-S928B boot logged idle trim requests and purges of both allocators under load.

### Sparse region for single-display iKernel

[0039](0039-android-opt-in-to-a-wide-shared-region.patch) gives the Android GPU
host a 2 GiB shared address range for an arm64 guest with one display when
`ONEIOS_GPU_WIDE_REGION=1` at device creation. Reims uses 1 GiB for every
other value, including an unset variable, and for all other layouts. Restart
with `ONEIOS_GPU_WIDE_REGION=0` in the host environment to revert. Check
`gpu-host: wire 3, region 2048 MiB` or `region 1024 MiB` at startup.

The extra space lets a contiguous grant cross 1 GiB. Only devices with an
actual BAR 5 classify its range as secondary scanout memory. The memfd stays
sparse until pages are touched or pinned. Live allocations can still exhaust
RAM or fragment the region. Surface RAM, Metal capabilities, the working set
and buffer size limits are unchanged.

Rebuild the library with `oneios-tool build ikernel gpu --gpu-parts sources,lib`.
In the prepared Reims tree on Linux x86-64, run
`RVG_COMMITTED_METALLIBS=1 cargo test --locked --lib --no-default-features -p reims-vgpu -- wide_region a_buffer_s_bytes_are_named --test-threads=1`.
The fake device grants 573,734,912 bytes across the old boundary and imports
a 16 KiB buffer above it. This verifies the host layout. Only a phone run
can show whether Geekbench completes the affected workloads on the driver.

### 0040 keeps the original region cache budget

The guest retains dedicated Shared and Managed slabs up to one sixteenth of
the source capacity. A larger sparse address window does not add RAM. Use
the original 1 GiB region less the same reserved prefix for this cache
calculation. Smaller regions and other slab sources keep their existing
limits. Live allocations can still span the wider window. Rebuild the
guest with `oneios-tool build ikernel gpu --gpu-parts bundle`.
