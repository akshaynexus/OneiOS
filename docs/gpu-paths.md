# Graphics engines and device requirements

[Graphics and display](gpu.md) · [Device coverage](../README.md#devices)

Use the [engine guide](architecture.md#engine-selection) to identify the runtime before reading the matching device notes. Hardware eligibility, first frame and sustained presentation each require separate evidence.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## Automatic profile graphics

Unlisted phones using an automatic profile take the native iKernel path. The guest's Reims Metal bundle
connects to `ikernel-gpuhost` through `--gpu @oneios-ikernel-gpu`. The GPU host can use bundled Turnip
on compatible Adreno hardware or the device's Vulkan driver. Reims patch 0029 requires an integrated or
discrete hardware device and rejects CPU, virtual and known software drivers. The supervisor needs a
live DRM link and the [hardware readiness message](../runtime/ikernel-gpuhost/PROTOCOL.md) before
launching iKernel. Failure ends setup and the normal return path restores Android.

The [Camera2 preview service](https://github.com/tiann/iDroid/commit/826e0b9e)
uses the identity of the process that answered the Reims handshake. Closing
the handshake socket leaves the preview available. If that process exits,
IOKit stops advertising `AppleCamera/iDroidCamera` while the supervisor
returns to Android. NativeMetal and sessions without a GPU host keep
their existing discovery behavior. Host tests covered peer exit and registry
lookup. The effect on a live camera session is unverified.

**GPU not supported** means the current GPU and driver cannot supply the hardware Metal features
the automatic profile requires. On the [Galaxy A34](https://github.com/akshaynexus/OneiOS/issues/614),
the Mali-G68 MC4 driver lacked `shaderOutputLayer` and allowed 512 compute workgroup invocations
where Metal2Vulkan requires 1024. The [Galaxy Tab A9](https://github.com/akshaynexus/OneiOS/issues/613)
reported Vulkan 1.3 and still failed the check. A Vulkan version alone cannot establish support.

OneiOS checks known models and codenames before setup. The automatic runtime profile also
rejects the [Galaxy A07](https://github.com/akshaynexus/OneiOS/issues/620) (`SM-A075F`, `a07`)
and [Galaxy A24](https://github.com/akshaynexus/OneiOS/issues/640) (`SM-A245F`, `a24`)
before launching the GPU host. Other variants still get a hardware check.
The runtime flags confirmed incompatibilities with `ONEIOS_GPU_UNSUPPORTED` while Android
is still running. Follow [Mali support in #549](https://github.com/akshaynexus/OneiOS/issues/549)
for these refusals. If a helper is missing or the check times out, investigate that error separately.

On the [Snapdragon S22](s22.md#galaxy-s22-vulkan-checks), Android's Vulkan 1.1
declaration describes the system driver. On SCG13 and SM-S9010 with matching SM8450 hardware the app
defers to the live Metal check because iKernel can use the bundled Turnip driver.

Check for `reims-vgpu: hardware Metal via Vulkan on`, `gpu-host: hardware Metal ready on @oneios-ikernel-gpu`
and `ikernel: scanout: first flip committed`. A GPU node or a standalone self-test cannot prove a working
guest display. On the Galaxy S25 Ultra (`SM-S938B`), a macOS iKernel boot reached the visible desktop; WindowServer
started, the first KMS flip committed, and the scanout log reported 0 dropped frames. This does not validate the S24
Ultra or establish a performance baseline.

The native GSI scanout window reserves eight callback slots after the standard
64-bit ANativeWindow operations. Unsupported vendor queries return `-ENOSYS`.
The host layout test checks the callback offset and total size. An OEM loader
calling these slots still needs validation on that device.

`phone screenshot` requests one GPU readback from the native Reims SDR compositor.
It works with compressed scanout buffers because Reims draws into a separate readback target.
The CLI converts the returned BGRA8 pixels to an opaque sRGB PNG. The capture precedes
DRM panel calibration and runs only when requested. See the [GPU host protocol](../runtime/ikernel-gpuhost/PROTOCOL.md#one-shot-screen-snapshot).
On the Galaxy S24 Ultra (SM-S928B) with iOS 27.2.1, a 1440x3120 capture showed
the blue Apple Account accent. The optimized host CLI saved the PNG in 1.44 seconds.

## Hosted XNU graphics

**Hosted XNU build recorded on 20 December 2026: `UniXNU/NativeMetal` (`NativeAdrenoMetalV2`, 2026-12-20).**
`oneios-tool build guest metal`, `build all`, and `release` defaulted to
[UniXNU/NativeMetal](https://github.com/UniXNU/NativeMetal) (`24d15979`) for hosted XNU (`xnuhost`),
replacing `metal2vulkan-rt` + Turnip as the default hosted bundle (`--metal-rt` / `--metal-runtime rt`
keeps `metal2vulkan-rt` + Turnip as an explicit fallback). `NativeAdrenoMetalV2` compiles Apple AIR
directly to Adreno 740/750 IR3 via static Mesa NIR/IR3 archives (`external/mesa-unixnu`, `85fda3b36405`),
emits Adreno PM4 directly (`cpp/pm4-a740`), and submits over OneiOS's hosted `AGXDeviceUserClient`
`0x4149` (`DROIDVM_VIRTGPU_*` + `MSM_CCMD_*` -> `xnuhost` `drm2kgsl` -> `/dev/kgsl-3d0`) via
`userland/metal/nativemetal/patches/0001-xnuhost-virtgpu-transport.patch`. No `metal2vulkan`,
`libvulkan_freedreno.dylib`, or `libLLVM` is linked. See [userland/metal/nativemetal/README.md](../userland/metal/nativemetal/README.md).
Host-tested (`oneios-tool build guest nativemetal test`, including Adreno 750 `VirtGpuChannel` unit
tests, and `arm64e-apple-ios27.0` `24B156` cross-build + `ios macho-check`: 603/603 symbols bound,
18,503,056 bytes, CDHash `8994b73d70c1dd73c968bd731ec0e93041f48b65`); **not yet phone-booted** on an S24
Ultra (an A/B phone boot comparing `frame:`, `touch:`, and `thermal:` lines is required before tagging a
release with this default).

## Native iKernel graphics

**Native iKernel opt-in `UniXNU/NativeMetal` (`ikernel-gpu-engine=nativemetal`).**
Native iKernel keeps Metal2Vulkan + Reims (`reims-graphics.bundle` + `ikernel-gpuhost`) as the main
default (`ikernel-gpu-engine=reims`), while every `--with-ikernel` build, runtime package, release, and
`prepare-v54` run mandatorily includes a verified [UniXNU/NativeMetal](https://github.com/UniXNU/NativeMetal)
bundle alongside `reims-graphics.bundle` so users can switch freely between engines without rebuilding.
On supported Adreno 740/750 GPUs (SM8550/SM8650), setting `ikernel-gpu-engine=nativemetal` (exposed in
OneOS -> Switches -> iKernel GPU engine) opts into `UniXNU/NativeMetal` directly inside `ikernel`: `xnuhost` probes
`/dev/kgsl-3d0` `KGSL_PROP_DEVICE_INFO` and verifies that the guest bundle is staged in `ikernel-root`,
then starts `ikernel --gpu-engine nativemetal` without `ikernel-gpuhost`. `ikernel` publishes
`AGXAccelerator` (`MetalPluginName = NativeAdrenoMetal`, `MetalPluginClassName = NativeAdrenoMetalDevice`)
and serves `NativeAdrenoABI` v2 (open type `0x4147`, tunnel magic `0x4E544E4C`) directly over
`/dev/kgsl-3d0` with 32 GiB VBO headroom probing and zero-copy `/dev/udmabuf` IOSurface imports
(parallel CPU shadow sync fallback for non-IOSurface buffers). Unsupported GPUs/models fall back
automatically to `reims`. Check the engine selection with
`ikernel: gpu engine: nativemetal (Adreno 740|750, chip_id=0x...)` and
`ikernel: gpu engine nativemetal ready (...)`, or
`ikernel: gpu engine: nativemetal requested but unavailable (...); falling back to reims`.

**NativeMetal display startup.** Both [Galaxy S24 Ultra #597](https://github.com/akshaynexus/OneiOS/issues/597)
(Adreno 750, reported image 24B156) and [Galaxy S23 Ultra #598](https://github.com/akshaynexus/OneiOS/issues/598)
(Adreno 740, reported image 24C69) reached engine readiness on v0.1.120. The crash stack runs through
`oneiosInitBLControl` in the loaded Metal bundle and CoreBrightness's legacy `handleCADisplay:`
path before the `context.display` assertion. iKernel now lets CoreBrightness select its own
[window-server brightness path](../drivers/brightness/README.md#native-ikernel-display-discovery).
The default remains `reims`.

Host-tested only, not booted with the fix. Stage the updated `bin/ikernel` with the existing bundle.
With `ikernel-gpu-engine=nativemetal`, check for `guest ready: first frame` with visible content
and advancing `ikernel: panel frames` counts without a `backboardd` restart. Check the brightness
slider, touch and return to One UI on both devices.

For native iKernel, [guest IOSurface ownership](port-handoff/wallpaper-guest.md)
describes how process teardown releases abandoned mappings while preserving
surviving clients and Mach rights.
For a [bulk-only surface](../runtime/ikernel/PORTING.md#iosurface-attachment-publication),
QuartzCore can copy an empty attachment dictionary before the first keyed
write. Native iKernel also parses, validates and returns
`IOSurfacePlaneExtendedPixelsOn{Left,Right,Top,Bottom}` for planar and
non-planar surfaces in the create and lookup replies (`+0x88..+0x94` per plane
record, matching iDroid #2732 and #2838) so `videocodecd` and `ImageIO` keep
the 8-pixel-aligned HEIC tile border padding across cross-process `IOSurface`
lookup. The Rust IOSurface and IOKit host suites passed. Not booted.

When Camera exports [panorama frames](https://github.com/tiann/iDroid/commit/27741987)
under one write lock, each Mach port handoff advances the GPU host's generation
for a clean in-place surface. The public seed changes on writable unlock. Pending
device writes, downloads and releases keep their own ordering. The lock trap pins
its mapping and backing even if the client releases it concurrently. Linux host
tests covered successive exports, invalid requests, busy blocks and release races.
The pinned Reims wire check passed. The guest `metalsurf --publish` case is unbooted.

On the Xiaomi Mi A3 the iDroid graphics bundle uses the wire v3 Reims GPU host.
The flashed GSI with the staged Turnip driver defaults to iDroid's
`TU_DEBUG=sysmem,noubwc` on this profile. Both one-shot tests reached Home on 24C69.
Explicit `TU_DEBUG` values take precedence. Set `ikernel-turnip-uncompressed=0`
to restore `nocb,sysmem` or `TU_DEBUG=nocb` in the supervisor environment for
automatic tile selection. The earlier compressed system-memory run reached
SpringBoard launch and Setup, then the phone reset with
`TZ-xpu-uio`. The reset cause remains open. UniXNU's native PM4 path described above
targets other GPU generations and uses a different transport.

With the rollback setting, `phone gsi service start --turnip-sysmem-once`
requests iDroid's `TU_DEBUG=sysmem,noubwc` preset. This prevents Turnip from choosing
UBWC for internal images and leaves Metal and Vulkan acceleration enabled. It also
omits `nocb`, so this comparison cannot isolate compression as the cause of a reset.

For a one-launch comparison, `phone gsi service start --turnip-auto-once`
selects iDroid's `TU_DEBUG=noubwc` on the stopped Mi A3 GSI on B. The same
Turnip driver can choose GMEM or system memory for each pass. This does not
force tiling or change the persistent preset. Compare a sustained drag's
guest SwapEnd gaps and KMS intervals with the same input and panel settings.

Standalone GSIs with a staged driver now use the same unfenced SwapBegin
pacing as the S24 Ultra. It bounds work before rendering when a previous
frame is still queued. Event-bearing swaps keep their fence handling.
Compare `SwapBegin` paced and timed-out counts, coalesced swaps and KMS
intervals. Use `ikernel-swap-pacing=0` to restore unrestricted submission.

When the GPU host is not showing the front buffer, a two-buffer compositor can
need the front back before its next render fence can fire. Within 100 ms of a
presentation attempt, the native swap worker can retire that front before waiting
on superseded evented swaps. It requires a valid replacement layout, preserves
fence order and notifies a reader that missed the front during retirement.
Host scanout, blank barriers and ordinary unfenced swaps keep their existing path.

For a cold foreground app, iKernel sends `FRAME_THREAD` kind 2 after any
suspended start. The GPU host verifies the peer's main thread and requests
ADPF headroom on the hint worker. The 100 ms guest minimum ends early once
the new app supplies a measured frame. Requests are rate limited to one per
100 ms. `ikernel-features=-frame-hint` suppresses the request.

With HomeCores active, that app's main thread can use the faster cores in
its current cpuset for up to 1.5 seconds. Clones and forked children retain
the original mask. Explicit program affinity takes precedence. Disable
this placement with `ikernel-features=-home-cores`. Thermal limits and
the return guard stay in effect. Host tests cover these paths. Cold start
latency on a phone remains unmeasured.

**Astronomy.** The native GPU host translates AegirPoster's BGR10_XR_sRGB
requests (555) to BGR10_XR (554) for texture descriptors, views and render
attachments before Reims processes them. This keeps the packed XR layout
and uses the supported GPU render path for Calliope. Transfer is linear,
so colors can differ from Apple's sRGB rendering. Other clients keep their
requested formats.

**Idle wallpaper producers.** After one second with the display off or in
always-on mode, a system wallpaper extension can wait up to 100 ms after
publishing a GPU queue. The shared display power state wakes those producers
on screen-on. The wait happens after returning the GPU connection to its pool.
It does not apply to backboardd, PosterBoard, event handlers or completion reads.

For native iKernel on the S24 Ultra, see the [CoreVideo and IOKit backports](port-handoff/idroid-60c27551.md).
Boot 48 reported a 256-byte CoreVideo default and committed the first 1440×3120
Vulkan frame. The alignment setting alone gives no measure of frame pacing.

**Native iKernel framebuffer fetch.** [Metal overlay 0015](../runtime/ikernel-gpuhost/patches/metal2vulkan/0015-fetch-two-plane-render-targets.patch)
lets a fragment read the current pixel of an `RGB8_444_2P` (542) or `RGB8_420_2P` (540)
render target. Both use an RGBA32Float image until the GPU stores its values in the
two planes. The fetch uses that image as an input attachment or through Vulkan's
feedback loop. Other two-plane formats keep their previous checks.

The host test `fetch_two_plane_codes_reads_the_render_target` reproduced the format
refusal in [#319](https://github.com/akshaynexus/OneiOS/issues/319) and checked the
stored luma and chroma after a draw on Mesa lavapipe without validation layers.
On 2026-12-15 the S24 Ultra with this library on 24B156 queued its first direct
Vulkan frame at 1440×3120 and passed 1,700 swaps. The log did not establish that
WidgetRenderer used format 542. The separate camera compute pipeline
`postDemosaicProcStage_dotFix` still requested a storage format for texture slot 3.
The S25 Ultra has not been booted with this fix. Check WidgetRenderer for the
format 542 refusal and verify that widgets draw after lock and wake. The report
does not establish that this pipeline caused the separate backboardd abort.
To roll back, omit overlay 0015 and rebuild with `oneios-tool build ikernel gpu --gpu-parts lib`.

**Native iKernel on Android Turnip.** The [driver](port-handoff/turnip-loop-expansion.md)
keeps expensive indirectly indexed loops intact when unrolling them is optional.
Reims [checks memory pressure](port-handoff/s26-compile.md) before speculative
render finishes, including the first one. Workers share a sample for 100 ms.
Low headroom leaves those variants to Metal's first-use path, counted as
`render-finishes-deferred`. A separate [large shader check](port-handoff/turnip-scratch.md)
coordinates cold graphics compiles across first draws and speculative finishes.
Ordinary shaders, warm cache hits, compute and submission stay parallel.
Turnip also reduces excess scratch space for large shaders and preserves
valid buffer ownership when a memory allocation or cache lookup fails.

A deferred variant can take longer on first use. One large compile can still
exhaust memory. Repeat the Flocon wallpaper launch and lock/wake test with
the extension enabled. Compare scanout, private RSS, allocation failures
and return to One UI. See the [phone checks and rollback](port-handoff/s26-compile.md).

**Native iKernel render constants.** [Large read-only tables](port-handoff/turnip-scratch.md#shared-render-tables)
in vertex and fragment shaders can share one GPU buffer per stage. The
translator counts dynamically indexed arrays together and moves tables
above 16 KiB through 1 MiB out of per-invocation storage. The runtime
uploads their bytes once per compiled pipeline. Small tables, writable
thread-local memory and compute keep their existing paths. This change
has host coverage only.

**Native iKernel present replies.** In [#463, item 1](https://github.com/akshaynexus/OneiOS/issues/463),
Report #60 recorded 13 frames in 1.02 seconds at 17017.073. The longest
gap between guest SwapEnd calls was 282.843 ms. The longest present took
2.454 ms. At 17043.889 those numbers were 1,225.153 ms and 35.693 ms.
Both windows had zero scanout release waits. Much of the delay occurred
before frames reached the display worker.

MediaRemoteUI used ordinary queue priority. Its 49 ms median was an upper
bound across 35 completions in 100.6 seconds. It includes any waits between
parts of a split command buffer. The host's 50 ms present warning runs on
the display caller. The interrupt thread waits for device notifications
without a timer. The heap purge logged at 17044.813 ran on the separate
reclaim worker. These observations cannot identify the cause of the
MediaRemoteUI delay or the SpringBoard restart.

The fake device reproduced a separate stall. A full control submit ring
could leave a presenter holding the lock needed to deliver earlier replies.
The GPU host now serializes submissions separately, registers replies
before publishing the record and rechecks the surface before blanking.
Host tests cover delivery while the ring remains full and rejection of a
frame during blanking. Report #60 does not establish ring occupancy.

Host-tested only, not booted. Stage the matching `xnuhost` and
`ikernel-gpuhost` binaries. Play Safari video with audio, swipe Home and
repeatedly expand Now Playing. Compare `SwapEnd`, `present`, `gpu-host: delivery`,
`the scanout:` and `thermal: bg backoff` over the same interval. On the
default S25 Ultra profile, a SoC-only heavy reading needs confirmation
after one second to trigger the background clamp. Trapping still acts
immediately. Five seconds below heavy release the SoC clamp. Check that
SpringBoard stays responsive and the return to One UI works.

**Native iKernel memory reclaim.** The S25 Ultra running 0.1.91 in
[#324](https://github.com/akshaynexus/OneiOS/issues/324) reported failed
graphics pipeline creation, `mmap` and `mprotect` errors and failed allocations
as small as 1,224 bytes before GPU host signal 6. That build predates the
Android GPU host's memory pressure worker. The worker now opens
`/proc/meminfo` once and rereads its first 4 KiB into a stack buffer on
each PSI notification. This keeps the headroom check independent of heap
allocation. Missing or incomplete fields skip the purge. Without permission
to arm PSI, Turnip's independent compile-time reclaim remains available.

The worker passed host tests and an Android compile check. The SM-S928B
boot of 0.1.92 logged `memory pressure: PSI reclaim armed`. That line
confirms registration. No forced out-of-memory test was performed.
On the S25 Ultra, verify `memory pressure: PSI reclaim armed`, repeat the
Settings launch and close, and check for continued successful presents
without allocation failures. This change has not been shown to resolve #324.

The separate [native power controls](port-handoff/ikernel-power.md) use guest
display activity and thread QoS to release Android GPU and CPU boosts.
These changes were host-tested separately from the graphics library boot.

If the GPU listener stops accepting connections, iKernel [spaces out new
connection attempts](port-handoff/gpu-host-reconnect.md) after a refusal.
Existing connections stay available. The retry change was host-tested separately
after the S24 Ultra run.

> **The Galaxy A56 (Xclipse 540, iOS 16.5)** has its own GPU port, Metal on Mesa radeonsi without Vulkan: [a56-gpu.md](a56-gpu.md) (2026-11-24). The **Galaxy A55 (Xclipse 530)** shares the amdgpu render node but not yet the renderer: its first path is 2D (`gpu=2d`, [a55.md](a55.md)).

## Gunyah guest plug-in

**iOS 27.3 (24C69)** (2026-12-19; `userland/metal/hooks/iPhone18,2-24C69.json`, cache UUID
`5ECB9505-32B9-32AF-BB5B-EEE0FF200944`): the two option numbers match 24B156 and
`CA_FP16_MIN_HEADROOM` is `debug_values[83]` (81 before). Only the Gunyah guest kit carries this plug-in. Built, the
hooks file checked against the pinned plug-in source; **not run in a guest**.
