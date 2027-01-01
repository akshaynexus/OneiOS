# Device graphics tests and regressions

[Graphics and display](gpu.md) · [Device coverage](../README.md#devices)

Compare only runs with matching device, build and workload. See [S24 Ultra swap pacing](#s24-ultra-swap-pacing), [release evidence](#s24-ultra-release-check-on-15-december-2026) or the [Maps regression](#ikernel-maps-rendering-464-and-468) for individual investigations.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## Native Android GPU port, 26 December 2026

The native GPU stack now follows the [iDroid 1a7bdada lock](https://github.com/tiann/iDroid/blob/1a7bdada05131e92e64c99215f5cbeb6381c6528/gpu/sources.lock).
[Reims 3b899cbd](https://github.com/steelbrain/reims-vgpu/commit/3b899cbdf39314775630789ea9969b660c89e82a)
and [Metal2Vulkan 2d78d33a](https://github.com/steelbrain/metal2vulkan/commit/2d78d33a4aeacb7a25ba39c3d42dea265a008d6a)
build together. The [patch inventory](port-handoff/gpu-patches.md) records which Android
changes moved upstream and which still apply after each manifest. The Vulkan shim now
links the [adapter](https://github.com/tiann/iDroid/pull/1550), and the Turnip build
takes iDroid's Gralloc and autotune submission fixes before the eleven OneiOS Mesa patches.

Check the Rust host against the exact Reims headers used by the guest and host library.

```sh
oneios-tool build ikernel gpu --gpu-parts sources
REIMS_VGPU_SRC="$PWD/out/ikernel-cache/gpu/src/reims-vgpu" \
  cargo test --locked --manifest-path runtime/ikernel-gpuhost/Cargo.toml --test wire -- --ignored
```

If using `IDROID_GPU_SRC`, point `REIMS_VGPU_SRC` at its `reims-vgpu` directory.
The 120-byte graphics callback table includes the optional scanout notification.
OneiOS keeps its DMA-BUF and fence path for KMS. The Rust host can query texture
sizes directly and uses the control ring when the new query is unavailable or fails.
Blocked waits observe client disconnects through epoll where supported.

The [Reims overlays](../runtime/ikernel-gpuhost/patches/reims-vgpu) preserve queue
priorities, KMS refresh, Main10 validation and Turnip memory management.
The [Metal overlays](../runtime/ikernel-gpuhost/patches/metal2vulkan-base) keep
driver workarounds in the device table, device-loss handling on both completion
paths, attachment ordering and two-plane fetches. The separate hosted XNU bridges
are unchanged. Keep the host, library, compiler, driver, shim and signed guest
bundle together for deployment and rollback.

The [S24 Ultra validation](port-handoff/gpu-patches.md#s24-ultra-validation) caught a
missing 48-byte buffer create in the Rust host's batch table. After that fix,
camera shader prewarming ran without the previous assertion, iOS completed two
Control Center cycles and the final framebuffer sample showed 3,099 successful
presents. The existing camera texture format refusal remains.

#### S24 Ultra measurements before the patch series was separated

These results cover the GPU work in [e3f99e25](https://github.com/akshaynexus/OneiOS/commit/e3f99e25501cfbf48997af294ecdea26645857ac).
Before the GPU update, motion-i on the S24 Ultra recorded 60.00/57.08 KMS FPS
opening/closing Control Center at 850 ms spacing. The thermal check stopped
the run after four pairs at 38.9 °C case and 96.2 °C SoC. The six alternating
Clock and Settings pairs averaged 63.06/81.39 FPS launching/returning.
SpringBoard reversed all five observed Control Center openings, including
the earlier 1100 ms trial. A layout round trip alone cannot establish a
completed animation. Check the guest presentation state and the 600 ms
gesture windows separately.

The first updated build (motion-j) reached the S24 Ultra's
`first flip committed` with acquisition and release fences. Two spaced
Control Center openings reached `presented` after 1.59 and 1.50 s. All
six rapid opens were interrupted. Rapid opening/closing averaged
56.11/25.28 KMS FPS. One second of backboardd delivery included 946 ms
of GPU work, with up to 114 coalesced swaps in a framebuffer report.
The first Clock launch had a 289 ms gap. SwapEnd later reported a 545 ms
gap while the GPU executed just 28 ms of backboardd work over 1.3 s.
A warm app run stopped at 39.6 °C case and 95.4 °C SoC.

The follow-up retains the global dependency for cross-pixel sampling
and marks the local dependency after each draw on a feedback attachment.
A same-pixel sample then orders earlier colour writes by region.
Native overlay 0016 limits the **estimated** time batched into one
submission to 4 ms instead of 16 ms. A long command buffer still runs
whole. See [the booter](booter.md) for the GPU cache fallback.

On the follow-up S24 Ultra boot (motion-k, guest 24B156) the first
content flip had acquire and release fences. The first three app pairs
averaged 32.22/13.33 KMS FPS (launch/Home), with a 344.896 ms launch gap
and a 515.210 ms Home gap. Two later pairs averaged 45.00/82.50 FPS.
Guest layouts confirm four complete round trips and the last Settings
launch. The final return was absent from the captured guest log.

At 2000 ms spacing both Control Center openings reached presented and
both dismissals completed (58.33/59.17 KMS FPS). At 850 ms both opens
were interrupted (80.83/46.67 FPS). The thermal guard stopped after two
pairs at 40.2 °C case and 95.7 °C SoC. The case later reached 41.0 °C.
Temperatures, launch order and run lengths differed across boots. These
samples do not establish a speedup, visual correctness of the top blur
region, shader cache reuse across boots or sustained 120 FPS.
The updated build passed 320 Metal runtime tests, 249 supervisor tests,
218 phone-tool tests and 10 GPU build tests. No tagged release was made.

#### Native Turnip shader cache

On the S24 Ultra the native GPU host opts into Mesa's disk shader cache for
the staged Vulkan driver. Reims also keeps its own Vulkan pipeline blob.
Run `oneios-tool phone ikernel status` with `ANDROID_SERIAL` set to compare
the two caches before and after a boot. Disk usage shows persistence only.
Check guest presentation events and KMS intervals independently. The
[GPU child environment](booter.md) documents the opt-out.

S24 Ultra, 24B156, motion-l (2026-12-15): the Turnip cache was absent
before boot and occupied 5,325 KiB after returning to One UI. Reims had
one pipeline blob, 3,301,534 bytes before and 3,723,862 after. The first
flip had both fences. Four alternating Clock and Settings cycles at 850 ms
spacing all returned Home in the guest log. KMS averaged 67.08 FPS on
launch and 88.33 FPS returning, with maximum gaps of 85.655 and 54.422 ms.
Both spaced Control Center openings and closings completed (2,000 ms,
82.50/47.50 FPS). All four rapid openings were interrupted (850 ms,
64.17/42.92 FPS). At monotonic 424125.723 s the framebuffer reported 52
coalesced swaps and a 91.703 ms maximum present despite a 12.027 ms
maximum SwapEnd interval. The case sample held at 30.4 °C across the
rapid runs while SoC samples rose from 38.3 to 81.0 °C. The phone began
cooler than motion-k. This run does not isolate a speedup or establish
cache hits, visual correctness or sustained 120 FPS.

Motion-m repeated the test on [5af86cb1](https://github.com/akshaynexus/OneiOS/commit/5af86cb168bba558d92092a32f4f5e7e459336e1)
with this cache change. All 40 rebuilt native runtime files matched the staged
SHA-256 values before boot, including the newer Turnip driver. Motion-l had
used the installed 0.1.88 Turnip driver. All four rapid Clock and Settings
round trips completed (67.08/88.75 KMS FPS). The two spaced Control Center
cycles completed (79.17/55.00 FPS). All four rapid openings were interrupted
and all four dismissals completed (68.33/48.33 FPS). Rapid-run samples reached
36.1 °C case and 93.8 °C SoC. At 424645.794 s backboardd used 892.4 ms
of GPU time over one second. The framebuffer reported 77 coalesced swaps
and 99.658 ms maximum present. The worst rapid close gap was 132.309 ms.
Different driver builds produced separate Reims blobs, so these boots
cannot establish warm-cache performance with a single driver.

Motion-n repeated that sequence with Turnip's `TU_AUTOTUNE_FLAGS=tune_small`
on the same driver. All four rapid app pairs completed (70.00/90.00 FPS).
Both spaced Control Center cycles completed (65.83/53.33 FPS). Rapid
Control Center fell to 52.92/25.83 FPS. All four openings and one dismissal
were interrupted. Across the eight backboardd reports following the first
rapid Control Center gesture, GPU time totalled 5,122.7 ms against 4,399.1 ms
in motion-m. The framebuffer coalesced 485 swaps against 304. The case
started warmer and the shader caches persisted, so this is not an isolated
driver comparison. The small-pass override was removed. One UI returned in
place with SELinux enforcing and the original runtime hashes matched.

Motion-o tested skipping a local feedback barrier when the sampled
region, including helper pixels, lay outside the prior draws. The
host library and its compiler changed. The guest bundle and Turnip
matched motion-m. The Metal runtime passed 321 tests with two ignored.
All four rapid app round trips completed (63.75/89.17 KMS FPS).
Both spaced Control Center pairs completed (68.33/53.33 FPS). All four
rapid openings were interrupted and all four dismissals completed
(57.08/22.50 FPS). The eight rapid Control Center windows reported
5,057 ms of backboardd GPU work and 486 coalesced swaps. At 426176.452 s
the longest present took 131.515 ms and the longest SwapEnd gap was
15.260 ms. Rapid samples reached 37.3 °C case and 88.8 °C SoC.
Temperature and cache state differed across boots. The experiment was
removed for lack of a demonstrated gain. One UI returned with SELinux
enforcing and the restored hashes matched.

#### S24 Ultra swap pacing

On the native iPhone18,2 guest, IOMobileFramebuffer selector 5 supplies
the SwapEnd layout by byte count. The 1760-byte layout has its swap ID
at 0x98. The 2096-byte layout moves the ID, layer list and event port
tables forward 64 bytes. Event values stay at their original offsets.
Both layouts have host tests. On SM-S928B, 24C69 on 2026-12-16, the
larger record decoded a valid surface and produced a first frame at
498517.168. The earlier decoder saw only surface zero. The shared cache
on this build keeps its own compositor code.

**Post-upgrade Hello animation, December 16.** SpringBoard logged
`[CursiveHello] setup adopted to display SB-main`. After the first
20 seconds, the four successive ten-second scanout reports showed
8, 7, 10 and 46 flips. One present took 1.525 seconds while all 27
SwapBegin waits timed out. The GPU ran for 59.86 seconds in a minute.
The display reported no dropped flips. Extending the wait when two
unfenced frames had accumulated gave 93, 70, 85 and 81 flips in the
corresponding windows. At 499227.850, 13 of 25 waits still timed out
and 13 swaps were coalesced. Restricting the format check to private
textures left 978 invalid-resource failures in the first minute.

With the [cached surface preflight](../runtime/ikernel-gpuhost/patches/reims-vgpu/0022-ios-preflight-private-xr-srgb-textures.patch)
and the longer wait after a slow present, the next run showed 187, 182,
194 and 207 flips across those four windows. At the end of the sample
2,376 of 2,395 swaps reached GPU presentation with zero failed presents.
The invalid-resource errors stopped. The owner still saw lag. SpringBoard
kept retrying a 480 by 1040 `w30r` wallpaper capture with Core Video error
`-6684`. SpringBoard used about 95% of the available GPU time.

The [GPU capture decoder](../runtime/ikernel-gpuhost/patches/reims-vgpu/0023-ios-decode-xr-capture.patch)
and [historical shader change](port-handoff/gpu-patches.md#xr-filter-arithmetic)
booted together on 24C69. The next guest trace showed Glass Cursive startup
and no BGRA creation errors. The same windows had 167, 156, 176 and 168 flips.
From 20 to 60 seconds after first frame, the 95th percentile KMS interval
fell from 116.6 to 91.3 ms. The median rose from 49.9 to 58.3 ms.
Case temperature differed between the runs (42.1–43.6 and 45.8–47.1 °C).

In the longer run at 502094.370 the worker presented for 903 ms. Fifteen
of 17 producer waits timed out and 13 swaps were coalesced. The following
change lets the producer wait out an expensive present, with the bounded
deadline described in [native runtime](native-runtime.md). The GPU completion
thread used 68% of a core over six seconds. Its Turnip stack ran through
`vk_common_WaitSemaphores`, `__vk_sync_wait_many`, `vk_sync_timeline_wait`
and the timed condition wait. [Mesa 0011](port-handoff/gpu-patches.md#verification)
lets that thread block between readiness checks.

These are display commits during Setup Assistant. They do not measure
unique animation frames, ordinary lock screen gestures or visual fidelity.

**Normal iOS after Setup Assistant, 24C69.** With Mesa 0011 and the
bounded producer recovery, the first frame appeared at 503061.873.
The Lock Screen delivered 1,200 flips in each of two consecutive ten-second
windows with no skipped, dropped or busy flips. The busiest GPU host thread
used 8% of a core over six seconds. At 503931.607, on Home, the case sensor
read 38.2 °C and BackBoard used about 49 ms of GPU time in a second.
The earlier 47.7 °C reading was during the animated greeting. The scenes
and initial temperatures differ, so this comparison cannot isolate the
driver's effect on case temperature or on greeting frame rate.

Three Settings taps and Home swipes, spaced 1,450 ms apart, averaged
92.78 and 73.33 KMS commits/s over the first 600 ms of each gesture.
Six launch intervals and 13 return intervals exceeded 20 ms. The longest
return gap was 158.55 ms. Guest events recorded three Settings activations,
two complete returns to Home and Settings leaving the foreground on the
third return before the trace cut. The Home screenshot confirmed that
the main icon grid moved inward while the Dock retained its width.

**Home and Settings, S24 Ultra, 24C69, 2026-12-16.** On the next
corrected boot the Home Screen measured 204 px icons and 342 px between
centers, with a 105 px left margin instead of 165 px. The Dock stayed
in the same position. SpringBoard logged `pitch 100.67 -> 114.00` in
points. The guest reported no memory-limit conversion errors after
the [RunningBoard fix](native-runtime.md#timer-and-message-costs).

The first three Settings transitions averaged 94.44 KMS commits/s
opening and 80.56 returning, with a worst return interval of 87.13 ms.
The repeat recorded 97.22 and 88.89, with a 45.27 ms worst return
interval. Case samples rose from 40.3 to 41.1 °C. The captured guest
events verified the first four complete round trips. The other two
windows measure display commits only. These measurements used the
earlier graphics pin and do not establish sustained 120 FPS.

With [iDroid a4b53295](https://github.com/tiann/iDroid/commit/a4b532956f19be170cee739098eeb21a9b85e693)
and [queue priorities restored](https://github.com/akshaynexus/OneiOS/commit/7b56d29dbcf96421fd9d626ff00a44402dea8f9b),
the SM-S928B booted 24C69 again. SpringBoard reported 114 pt spacing.
The first three Settings opens and returns averaged 62.78 and 57.22 KMS
commits/s. The longest launch gap was 387.46 ms. The next three averaged
96.67 and 82.78, with a 148.23 ms gap on one return. The guest log
recorded six Settings activations and five complete returns. A screenshot
confirmed Home after the last gesture. Case readings ranged from 37.0
to 39.2 °C during the two runs. Jitter remains on both runs.

Motion-p on SM-S928B (24B156, 2026-12-15) used the motion-m driver,
Reims and guest files with [bounded SwapBegin waits](native-runtime.md).
The runtime was built from [5af86cb1](https://github.com/akshaynexus/OneiOS/commit/5af86cb168bba558d92092a32f4f5e7e459336e1)
with the local cache and pacing changes. All 40 staged hashes matched.
Host tests passed for the supervisor (650), iKernel (372) and loader
fixtures (6). The S24 Ultra committed the first flip with both fences.

Four Clock and Settings round trips and four Control Center pairs per
run, 850 ms apart, measured over 600 ms after each touch. FPS counts
KMS commits. The last two columns count gaps across both directions.

| Run | Launch / Home FPS | Open / close FPS | App gaps >20 ms | Control Center gaps >20 ms |
|---|---:|---:|---:|---:|
| Motion-p, first rapid run | 92.08 / 105.00 | 110.42 / 102.50 | 17 | 0 |
| Motion-p, repeat | 100.42 / 115.00 | 109.17 / 103.33 | 8 | 0 |

The first rapid Control Center run had a 12.790 ms maximum present
and a 17.467 ms maximum KMS gap. The repeat had 12.191 and 17.581 ms.
Neither rapid workload coalesced swaps or timed out at SwapBegin.
Motion-m coalesced 154 app swaps and 304 Control Center swaps. Warmth
and cache contents differed. The worst launch gaps were 80.393 and
33.702 ms. Across rapid runs, samples reached 39.5 °C case and 85.3 °C SoC.
Both 2,000 ms Control Center pairs completed (102.50/103.33 FPS).
Guest evidence confirms all eight rapid app round trips and eight
completed dismissals, with all eight rapid openings interrupted by
the next gesture. This leaves visible blur correctness, sustained
120 FPS and cool operation unverified. One UI returned in place with
SELinux enforcing and the original runtime hashes matched.

#### S24 Ultra release check on 15 December 2026

The [0.1.92 package](https://github.com/akshaynexus/OneiOS/releases/tag/v0.1.92)
ran through the OneOS switch on an SM-S928B with 24B156. The guest log
recorded Home, two Control Center appearances, two completed openings,
two completed closings and two dismissals. Only the initial Home layout
was present. The offline evidence command reports visibility and animation
sequences separately so they can be checked without double-counting a
layout event. The earlier fast run still yields nine app layout cycles
and six Control Center layout cycles, with two fully corroborated
Control Center animations.

With two-second gesture spacing the release averaged 100.00 KMS commits/s
opening and 95.00 closing. The longest interval was 83.334 ms. The two
gesture-window samples measured 33.3 °C case and 93.9–94.6 °C SoC. During
the full capture the case reached 35.7 °C and the SoC reached 95.4 °C,
triggering the heavy thermal state. This short run does not establish
sustained 120 FPS or a speed benefit from an individual change. One UI
returned in place with SELinux enforcing after 75 seconds.

#### Reims display submission on the S24 Ultra

Native Reims overlay 0003 lets the Android window queue a read after
Vulkan accepts the exact GPU writer on the shared queue. It tracks
queue and sequence together, drops records on completion or reset,
and leaves guest completion and surface retirement unchanged. CPU and
video sources, pending fills and missing submission notifications keep
the completion wait. See the [supervisor overrides](booter.md#native-direct-scanout-on-sm-s928).

Motion-q added this change to [swap pacing](https://github.com/akshaynexus/OneiOS/commit/a9f8cc6d31b418be5ce81f09f2f05ef902507b0a)
on SM-S928B, 24B156. Both sets of four rapid app round trips completed.
KMS launch / Home averaged 89.58 / 112.92 FPS and 102.08 / 112.92 FPS.
Rapid Control Center open / close averaged 110.42 / 103.75 FPS and
111.25 / 102.92 FPS. The spaced pairs completed. Rapid gestures
interrupted openings and two dismissals. The worst launch gap was
123.467 ms. Rapid samples reached 39.3 °C case and 87.2 °C SoC.
The owner preferred this build in use. The measurements do not establish
a consistent gain over pacing alone, sustained 120 FPS or blur correctness.
One UI and the original files were restored. All 40 runtime hashes matched
on rebuild and 41 Reims presentation tests passed serially.

### Upright display on a sideways panel (Galaxy Z Fold5 inner screen, issue 396)

The Fold5's inner panel scans 2176x1812 while the phone is upright at 1812x2176,
so an unturned iKernel picture is rotated 90 degrees against the touchscreen.
`panel-rotate=auto|0|90|270` (xnuhost.conf / `--set`, see [booter](booter.md))
names the clockwise turn of iOS's picture on a panel whose KMS mode is wider than
tall; a portrait mode is never turned. `auto` leaves a phone's own value, and the
`galaxy-fold5` row sets `panel-rotate=270` (90 degrees counter-clockwise; the
cover screen stays unturned).

xnuhost gives iOS the upright panel size (the scanout link still carries the
panel's own KMS mode) and starts `ikernel-gpuhost` with `--scanout-turn 270`.
`ikernel-gpuhost` passes the turn to Reims overlay
[0025](../runtime/ikernel-gpuhost/patches/reims-vgpu/0025-android-turn-the-direct-window.patch)
through `rvg_android_set_panel_turn` before it creates the graphics device. The
present pass then uses turned texture coordinates in the one full-viewport draw,
so there is no extra pass, copy or CPU work; the window layout and the mode
offered the guest exchange their sides. Without a turn every path is unchanged.

Host-tested only (unit tests for the size, command line and corner coordinates
pass; the runtime and the Reims patch are built by the release): not yet
phone-booted on the Fold5, so the Fold5 default is pending a boot A/B of
`frame:`, touch and `thermal:` lines.

### iKernel Maps rendering (#464 and #468)

The [route fixes](https://github.com/tiann/iDroid/commit/479a4068) pull scaled vertex attributes where
fixed-function input lacks the format and use feedback for multisample reads on affected PowerVR builds
([manifest](port-handoff/gpu-patches.md) entries 88 and 89, formerly 0030 and 0031).
[XR10 feedback](https://github.com/tiann/iDroid/commit/484c6744) needs both Metal entry 90
and Reims entry 56, formerly Metal 0032 and Reims 0026. The later swizzle overlay retains
the surface exception. Metal 0033 keeps an input-capable
optimal image for a sampled 2D buffer target when linear placement would remove input attachments from
the whole pass. Required in-place aliases stay strict. The PowerVR patch keeps its enum and test additions
separate from the Mali ordering change in sibling patch 0029. Reims 0027 and 0028 cover the swapchain
diagnostic and copied host views.

The December 21 rebase supersedes Metal 0034 (shader cache semantics 2493).
OneiOS 0018 uses semantics 2533 and artifact format 649 after iDroid's 2532 and 648, invalidating stale pipeline refusals.
Entry 88 includes the scaled-attribute regression previously carried as 0036.

0035 preserves input support if the driver rejects the requested pitch after its format query succeeds.
The indexed regression forces that refusal with a sampled buffer-backed target beside two render-only
targets. It now checks the pitched output byte for byte after two draws, covering reads of both the
clear and the first draw.

On drivers supporting both ordered inputs and attachment feedback, including the bundled Turnip,
userland Metal 0003 now selects each feedback layout **before** creating the Vulkan render pass.
Previously the pass could specify `GENERAL` while the barriers and descriptors used the feedback
layout. Manifest entry 73 matches the in-pass barrier to the subpass's feedback flags and
shader read mask. Metal 0037 retains the second indexed draw regression.
0038 resolves two-plane RGB8 fetches through the target's descriptor. The internal RGBA16Float image
has no index of its own.

At the [December 21 rebase](https://github.com/tiann/iDroid/pull/4215), userland 0006
leaves aliasable buffer images and unified images in `GENERAL` through a clear.
An actual feedback draw can switch layouts. This preserves vertex dependencies and
avoids a redundant barrier pair. Userland 0007 checks the extra XR10 descriptor when
feedback samples an alpha plane. Userland 0008 resets the test recorder's submission
history for recycled Vulkan device handles. [Screen capture](https://github.com/tiann/iDroid/pull/4075)
stores both planes of explicit YCbCr targets. The [mirroring change](https://github.com/tiann/iDroid/pull/4136)
reduces arithmetic width where the YCbCr range permits it.

Metal 0039 handles an explicit buffer read that overlaps a render target backed by a separate image.
The GPU copies the live image back between renderings and restores its current layout. This lets
vertex data see the clear or preceding draw while keeping the final store and userland 0004's
protection against uploads over live pixels. In the [host regression](../runtime/ikernel-gpuhost/patches/metal2vulkan/README.md#maps-rendering-xr10-alpha-and-buffer-backed-framebuffer-fetch)
the stale vertex colours produced black instead of white. A disjoint buffer in the same allocation
requires no interruption.

Metal 0040 tests the exact ordering and copy counts for each attachment path. A clear before a
same-pixel read still needs a barrier when the layout is ready at pass start. A subsequent read
of another pixel still requires global ordering. Both the 35 focused tests and the overlapping
57-test suite passed on hardware Vulkan and Mesa lavapipe with no Vulkan validation errors.

Host-tested only. The SM-S948B v0.1.110 log shows Maps GPU deliveries with zero rejected placements.
The first minute, including Maps, recorded 26,097 in-pass barriers and 41,039 in-place reads across
all apps. The `Draw-FetchedAttachment` for `primitive_gradient_fragment` falls outside the Maps windows,
so the log cannot identify that draw as the Colosseum glitch. With the updated iKernel GPU runtime on
24C69, revisit the Colosseum in 3D, pan and rotate, and check the geometry and shading. Check
`gpu-host: delivery` for Maps, `GPU presents` failures and any new `Draw-FetchedAttachment` lines.
Check XR10 translucency after surface reuse.

The ADPF worker creates both sessions with three quarters of the panel period and caps each roster at
31 threads. Only the guest report can grow to reflect measured CPU time on an active app main thread.
The compositor and SpringBoard are excluded from this measurement. The worker rotates through candidates
and keeps one schedstat descriptor open.

Before changing the host session the worker checks that each selected thread
still belongs to the GPU host and fills vacated slots from the next live candidates.
If a guest request fails, the worker checks guest names and membership once more.
It retries a changed selection at full size before reducing the thread count,
retains a matching session and closes an empty session
([iDroid #4143](https://github.com/tiann/iDroid/pull/4143)).
In a host test a guest app exited during creation. All nine remaining threads
joined the session despite an advertised limit of five. To verify on device,
compare `gpu-host: the frame hint:` session sizes and refusals while switching
apps, and check that return to One UI closes both sessions.

At GPU startup, CPU placement combines the affinity masks of live threads and intersects the
result with online CPUs. The scan stops when every online CPU is covered. A pinned leader
cannot hide a wider sibling. If no thread mask is readable, the host falls back to the process
status mask, then to the online list. With no online list it scans all the tasks.
This carries over [iDroid's CPU discovery changes](https://github.com/tiann/iDroid/commit/74917edc8738b4752c5c040e499995782de09186).
The [GPU host](../runtime/ikernel-gpuhost/src/host/affinity.rs) refreshes its placement
plan at most once every 500 ms on queue creation ([iDroid #4032](https://github.com/tiann/iDroid/commit/f8bb52b4)).
A changed CPU set invalidates previous placements. Requests inside the interval
reuse the result without reading thread masks. In a 64-thread test the unrestricted
case needed one affinity read and the restricted case needed all 64. No task scan
runs on present. Placement thresholds, normal scheduling and hint limits are unchanged.

Host-tested only. Compare frame hint session sizes, frame intervals, Maps delivery times and thermal
lines during identical pans. The report alone does not establish a frame rate improvement.

### Red and blue swapped on in-place XR reads (Galaxy S26 Ultra)

Since v0.1.112 the Galaxy S26 Ultra showed red and blue swapped in some scenes. The
Metal-to-Vulkan update in that release brought upstream
[6ebf7be](https://github.com/steelbrain/metal2vulkan/commit/6ebf7be88fca9adfddb23dc0d1239b1c6bf84a6c).
It exchanges red and blue on every in-place read of a single-plane XR colour, which is a read through
an input attachment or a tile image. `BGRA10_XR` already takes that exchange from
`InPlaceSwizzle::SwapRb`, so its in-place reads exchanged twice and returned red and blue swapped.
A device reads a colour in place only on that path, so other phones may not show it.
[Userland 0009](../userland/metal/ikernel-patches/metal2vulkan/0009-exchange-bgra10-xr-in-place-reads-once.patch)
keeps the colour input exchange for `BGR10_XR` and its sRGB twin only, and raises
`SEMANTICS_VERSION` so cached pipelines compile again. The translator test
`an_in_place_xr_colour_exchanges_red_and_blue_once` counts three exchanges before the patch and two
after it for a `BGRA10_XR` fetch blend. Host-tested only, not booted. On the S26 Ultra, compare the
screens that showed swapped colours, then check XR content such as HDR photos, the Weather app and
Lock Screen wallpapers on the S24 Ultra and the S25.

### In-place colour reads and texture tests on Turnip

Three translator patches cut fragment work on Turnip. Each has its own switch, read from the GPU
host's environment, and is off unless a device row sets it.

- [Userland 0010](../userland/metal/ikernel-patches/metal2vulkan/0010-skip-texture-tests-no-binding-needs.patch),
  `METAL2VULKAN_PLAIN_TEXTURES=1`: a pipeline leaves out the extended-range and pixel-coordinate
  tests when no texture or sampler the draw binds needs them.
- [Userland 0011](../userland/metal/ikernel-patches/metal2vulkan/0011-read-a-colour-input-once.patch),
  `METAL2VULKAN_FETCH_ONCE=1`: a pass's own colour is read once for the uses that read dominates.
- [Userland 0012](../userland/metal/ikernel-patches/metal2vulkan/0012-order-every-pipeline-of-an-ordered-subpass.patch),
  `METAL2VULKAN_RASTER_ORDER=all`: every pipeline of an ordered subpass is ordered, so only a
  rendering's first in-place read waits on a barrier.
- [Userland 0013](../userland/metal/ikernel-patches/metal2vulkan/0013-copy-linear-bgra-attachments-on-turnip.patch):
  on the Adreno 730 with Turnip a BGRA8 render target that its own pass may read is drawn as an optimal image and copied,
  not laid linear in place. Without it, iOS screenshots on the Galaxy S22 Ultra had red and blue exchanged
  outside glass. This one has no setting. Other Turnip devices keep the linear image.

The `galaxy-s22-ultra` row sets all three. On SM-S908U1 (Adreno 730, 1440x3088) they cut the mean GPU
time of a heavy job by 6% in the Today View, 7% while opening apps and 8% while swiping, in an
off, on, on, off run on 2026-12-20. That was on the previous translator base; this one is not measured.

### GPU role and utilization

iKernel answers the IOGPU device client's background-role query (trap 13).
RgfxAccelerator exposes the KGSL busy percentage in PerformanceStatistics
for both single and aggregate property reads. The shared sample is cached
for 200 ms so two readers do not separately reset the hardware interval.

In-place GPU blocks up to 4 MiB can be returned asynchronously when the
allocator has headroom. At most eight returns are outstanding. Free stays
in submission order and a worker reclaims only device-confirmed releases.
Pressure or a missing worker keeps the synchronous path.

### IOSurface release

The iKernel guest keeps a last-released in-place surface out of the free
list while its GPU block is busy. Releases and allocations retry up to 16
ranges with a single host query. The guest thread can return to the
deallocator that still owes the host a block release. Registration pins
the mapping until the reply. A lost reply also requires the original
client to drain before reuse. The host and guest still support legacy
synchronous SurfaceGone. Host tests cover mixed busy/free batches and
claim rotation. Device timing has not been validated.

A successful active-screen direct present also reports work to ADPF, including when the
device answers without a copy notice. Only an explicit copy notice contributes
to the swap-to-picture statistics. Refused, blank and AOD presents supply no hint.
In the SM-S918U1 capture a sparse clock frame at 8333.499 selected an interactive
thread roster at 8333.503. AOD now sends zero as the optional hint period,
preserving timestamps, fences and scanout. The next active frame restores its
ordinary budget. Host-tested only. Check that minute ticks no longer restart
`the frame hint` sessions or KGSL boosts.

### Galaxy S23 Ultra notification shade (#469)

The [SM-S918U1 report](https://github.com/akshaynexus/OneiOS/issues/469)
ran v0.1.110 at 120 Hz. At 7763.908 s the host sent 34 frames in one
second. BackBoard used 733.1 ms of GPU time for 40 completions. At
7804.943 s it used 871.5 ms for 47 completions and the host sent 41
frames. Neither window showed dropped frames or waits for scanout buffer
release. The minute ending at 7772.358 s recorded 73,222 in-place reads
and 37,739 in-pass barriers. These counters cover all applications. The
capture has no gesture markers to identify the shade precisely.

Turnip advertises rasterization-order colour attachment access. The
`unordered-fetch-within-draw` precision note also covers a shader's
sampled fallback. An input read in an ordered subpass can still use the
hardware ordering. [Upstream Metal2Vulkan](port-handoff/gpu-patches.md) now includes the behavior from local patch 0041. It
uses the pipeline's colour write masks to avoid a barrier when foreground
draws leave a backdrop untouched. A later read of the foreground still
orders those writes. Loading a target, restarting rendering and sampling
another pixel retain their existing synchronization.

Host-tested only. The [Vulkan regression](../runtime/ikernel-gpuhost/patches/metal2vulkan/README.md#ordered-input-barriers-on-the-galaxy-s23-ultra)
reduced eight barriers to two for nine ordered reads with both textures
pixel-exact. The phone was not booted. Stage the matching iKernel runtime
including `libreims_vgpu.so`, repeat shade pulls at comparable temperatures
and check the backdrop visually. Compare `reims-vgpu: passes`,
`gpu-host: delivery` for BackBoard, `the scanout:` intervals and `thermal:`.
The host test does not establish a phone frame rate.

[Metal 0042](../runtime/ikernel-gpuhost/patches/metal2vulkan/0042-test-visibility-on-ordered-input-and-feedback-paths.patch)
checks visibility queries across ordered input and sampled feedback. Both
paths must return the same two sample counts (192 and 64), even though they
split queries at different barriers. The 142-test runs on software and
desktop hardware Vulkan passed, as did the reduced-capability runs.

### Direct scanout on exynos-drm (Galaxy S24 Exynos, 24B156)

The native direct window and KMS scanout on the Xclipse 940 and `exynos-drm` (2026-12-20, details and numbers in
[s24-exynos.md](s24-exynos.md)). Samsung's gralloc refused the direct window's first allocation ("incompatible scanout
buffer format or geometry"): `ikernel-gpuhost` now asks a refused buffer again as a CPU-readable linear one, which
gralloc gives with 64-pixel-aligned rows (stride 4352 for 1080). The DPP then reads a linear framebuffer at width x 4
bytes a row whatever its pitch, so the `galaxy-s24-exynos` row's `ONEIOS_SCANOUT_FB_WIDTH_FROM_PITCH=1` makes the
framebuffer as wide as the pitch (1088) and lets the plane's 1080-wide source rectangle crop the padding. Before the
modeset the row also turns off the CRTC and the planes One UI's composer left on it. Phone-booted on an SM-S921B:
a clean picture at 120 Hz.
