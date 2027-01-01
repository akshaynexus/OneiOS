# Native GPU host and scanout

[Graphics and display](gpu.md) · [Device coverage](../README.md#devices)

Follow startup, rendering, fence ownership and presentation for iKernel. For [wake latency](#native-aod-input-and-wake-latency) check the display queue and input timing alongside [panel policy](hardware-power.md#s24-ultra-panel-policy-boot-35).

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## Native iKernel GPU startup and completions

The native runtime package contains the Reims library, matching guest graphics bundle, and a Turnip driver
with its loader shim and hooks. The GPU host can load components from the supported runtime layouts and
keeps the vendor Vulkan path on hardware Turnip cannot drive. A configured GPU host that exits before
readiness now fails setup so One UI can recover without launching an iKernel guest against a dead socket.

The initial S25 Ultra report ended after the scanout handshake and before the GPU host announced
its service. Its capture did not include the GPU host's startup error. The packaged Turnip source
includes the A830 KGSL chip ID `0x44050001`. A boot with the complete package still needs to show
which Vulkan driver was selected, the GPU host listening, guest connection, and continuing flips.

The GPU interrupt consumer reuses completion scratch space and wakes each reply waiter individually.
Boot 23 produced 26,512 sampled completions during hands-on testing. These changes passed host tests and
Android cross-checks. Scanout counters alone cannot establish whether visible flashing is resolved.

On the S24 Ultra, Boot 24's second capture recorded 24,213 successful GPU presents, eight
presents still in flight after 50 ms and no scanout release waits. BackBoard accounted for
26,159 sampled command-buffer completions. At 313517.254 the reported delivery upper bound
reached 26 ms at p95, with ten frames sent in the surrounding 1.01 seconds. These counters
do not isolate the cause of each delay.

The GPU host now counts every interrupt and wakes the service thread once per sleep. It
skips broadcasts when no client or surface reader is waiting. IOSurface retirement visits
only the retiring queue's outstanding writes up to the completed sequence number. The last
release pins the block while a CPU lock waits for writers and downloads by offset, closing
a race that could let a late download address a reused block.

Host tests cover completion delivery, multiple writers, failed downloads and concurrent
release. The fake device joins its interrupt thread before unmapping the rings, including
in parallel tests. Android arm64 compilation passed. These changes were **not booted**.
Stage the rebuilt `bin/ikernel-gpuhost` with its matching runtime. Compare `gpu-host: delivery`,
`still in flight after 50 ms`, `ikernel: scanout:` and `thermal:` during app switching and
check visually for stale frames on lock and wake.

Two upstream iDroid changes are now in the Rust port. IOSurface creation normalizes known
lossless formats to linear storage before allocation. Unknown compressed formats still return
`kIOReturnUnsupported`. GPU placement scans run at most twice per second during queue creation
bursts and reuse successful placements. Frame hints are now enabled by default in native takeover
(iDroid #3081, #3623): `ikernel-gpuhost` runs an off-frame-path worker over Android's
`performance_hint` service or directly over the vendor `IPower/default` HAL (`onehal::power`) when
`system_server` is stopped, ranks active vGPU workers ahead of sleeping queues within the 32-thread
cap, tracks iOS's compositor and SpringBoard/app main threads (`gpulink::FRAME_THREAD`, keeping the
newest SpringBoard slot alongside the compositor), guards against unexpected realtime promotion, and
closes sessions on `SIGHUP` (sent by `xnuhost` when return to One UI starts) and `SIGTERM`. Set
`ikernel-features=-frame-hint` to pass `--no-frame-hint` and suppress `FRAME_THREAD`. For Mali/PanVK
(`IDROID_VULKAN_DRIVER_NAME=libvulkan_panfrost.so`), `display_out.rs`'s `--display RELAY` path
unlocks `DisplayOut` while polling the acquire fence against a 500 ms monotonic deadline and waits
for active polls in `replace_reader` (iDroid #3591); `--scanout` DRM takeover forwards acquire
fences directly to `xnuhost` KMS without polling on the CPU. Host tests and Android arm64 checks
cover these changes (not yet phone-booted). Check wallpaper saving, Safari video, app transitions,
and `gpu-host: the frame hint:` lines on the phone.
See [linear surfaces](https://github.com/tiann/iDroid/pull/1050) and [thread selection](https://github.com/tiann/iDroid/commit/2578e0cbf5ba4a7b3e6709dd72a511e160aec3bf).

**Boot 38, S24 Ultra, 24B156.** SpringBoard repeatedly requested 1440 × 3120
`&8f0` snapshots. The previous four-format list rejected these before allocation.
Native iKernel now maps lossless `&8f0` and `&8v0` to linear `420f` and `420v`
respectively. It discards tile strides and size estimates, validates the chroma
geometry and allocates both NV12 planes with the negotiated alignment. This
happens once at creation without CPU conversion on presentation. Host tests
cover the observed size, odd sizes, 64 and 256 byte alignment, both ranges and
invalid geometry. Android arm64 compilation passed. Pending phone verification
with a rebuilt `ikernel` during lock, unlock and wallpaper preview.

Boot 38 showed active GPU queues for BackBoard, SpringBoard, PosterBoard and
MercuryPosterExtension. During preview, separate faults in vImage's ARGB8888
channel writer terminated MercuryPosterExtension. Check extension survival
and the displayed colors independently of the IOSurface creation result.

The next build pairs [the iKernel snapshot writer fix](port-handoff/g4.md#concurrent-snapshot-writers)
with [Reims image ownership and storage views](port-handoff/metal-wallpaper.md).
Rebuild `ikernel` and `libreims_vgpu.so`. These fixes retain the active Metal path.
Host verification covers a second worker's pending fault after restoration and
cross-format views through successive image moves. Neither result proves the
displayed wallpaper colors on hardware.

Reims groups padded texture transfer ranges into consecutive 4 KiB synchronization runs, tracking
reads and writes separately. Small row or image gaps no longer make a tall texture transfer
exhaust the range table and synchronize the whole buffer. Unbounded uses and transfers with more
than 64 disjoint runs on either side retain the existing fallback. Metal also checks the
device's threadgroup limit against dispatches that run at the guest's requested size. Direct
dispatches that the runtime implements with its own workgroups can now run on GPUs with a lower
limit, such as Mali. Metal's own limit still applies. These backports need phone verification.
See [padded texture transfers](https://github.com/tiann/iDroid/pull/1194) and
[threadgroup sizing](https://github.com/tiann/iDroid/pull/1132).

### Native screen recording shared events

BackBoard registers an IOSurface shared-event listener when screen recording starts. Reims now
delivers callbacks on the queue supplied to either a Metal or IOSurface listener. It checks for
Metal's queue getter before calling it and reads the queue only from a recognized IOSurface listener
with an object-typed ivar. An unavailable queue uses the existing default dispatch queue. The upstream
native test covers immediate and deferred signals for both listener classes. On the phone, start
and stop Screen Recording repeatedly and confirm the saved video plays and BackBoard stays alive.
See [iDroid #1326](https://github.com/tiann/iDroid/pull/1326).

### Native IOSurface write and present ordering

The host retains the latest outstanding writer fence per queue. Retiring a completed
write wakes CPU locks already waiting on it. Reims preserves successful in-place writes
when completion arrives before publication. A failed download keeps the surface dirty
and the lock returns an error. When a late present reply arrives, releasing its old
buffer leaves a newer frame on screen.

Host tests cover fence retirement, failed downloads and late present replies. The new
ordering still needs a phone check during app transitions and Liquid Glass animations.
[Switch IOSurface reference](https://github.com/brunostjohn/ios-on-switch-lmao/commit/1953396)

### Native shader reflection and compute cache

Metal variants with the same stage specialization share ordered reflection. The translator
drops evicted AIR graphs after releasing the cache lock. The compute cache classifies
lowerings, refusals, and partition markers from a single lookup and carries the original
request digest through a miss. Host tests cover the cache behavior. Shader compile time
and frame pacing still need a phone comparison.
[Switch shader cache reference](https://github.com/brunostjohn/ios-on-switch-lmao/commit/f3ff871)

### Native 10-bit HEVC surfaces

iKernel preserves the start of each IOSurface plane's backing and the offset of its visible pixels,
including explicit zero backing offsets. Layout checks protect both the declared plane sizes and the
visible rows from short or overlapping allocations. For a non-planar surface, the lock reply
preserves its visible offset while scanout still requires a zero-offset layout.

Reims imports format 505 as a 16-bit luma plane and an interleaved 16-bit chroma plane only for
two-plane `x420` (video range) or `xf20` (full range) surfaces. It uses the IOSurface matrix for
BT.601, BT.709, or BT.2020 and uses BT.601 when the matrix is absent. Metal's shader lowering
subtracts positive green chroma contributions to avoid the incorrect signed multiplication seen
with the Adreno 830 vendor driver. Devices lacking second-plane texture support keep the
existing refusal. This backport does not change the separate MediaCodec decode bridge's NV12 output.
Phone validation needs a visible Main10 video with reference colors and a lock/wake cycle during playback.
See [iDroid #1310](https://github.com/tiann/iDroid/pull/1310).

### Native HDR presentation

Boots 22 and 23 used 8-bit XB24 on the Galaxy S24 Ultra. The native direct window can now negotiate
10-bit AB30 and per-frame BT.2020 PQ or HLG signaling with `ikernel-hdr=1` on qualifying DRM connectors.
The default is SDR. Main10 video textures alone cannot trigger HDR. See [native HDR presentation](hdr.md)
for the final IOSurface tags, Vulkan and KMS requirements, rollback and phone checks. Host-tested only.

### Native ikernel KGSL idle boost

Boot 21 on the Galaxy S24 Ultra showed 200 panel flips per ten seconds during a quiet screen, while backboardd used
about 25 ms of GPU time per second. These 20 Hz flips renewed the hold, which kept both the KGSL floor and UI CPU
clamp elevated and triggered recurring thread scans.

The ikernel hold accepts unattended bursts with flip gaps of at most 25 ms, and gaps of at most 250 ms within
500 ms of touch or panel wake. A slower unattended flip can still start a boost at 10 percent GPU busy.
Boot 31 showed continuous 120 Hz redraws holding 1 GHz at 14 percent busy before a drag. After two seconds
of fast flips without recent input, the watchdog requires 20 percent busy to extend a hold
and 70 percent to raise a released floor. This hysteresis accounts for rising utilization at lower clocks.
Touch and panel wake still boost immediately. KGSL remains free to use peak clocks, and the thermal limits
are unchanged. Active thread scans are spaced at least five seconds apart.

In [S24 Ultra report 467](https://github.com/akshaynexus/OneiOS/issues/467), an otherwise continuous
120 Hz stream had individual gaps of 29–40 ms about four seconds apart. Each gap restarted the two-second
burst and the configured 1200 ms hold. The host now remembers the last fast flip for up to 250 ms. A late
flip within that interval retains the steady thresholds. Sustained slow ticks cannot extend that interval.
GPU-only renewals and steady re-entry release the UI CPU minima. An unavailable busy counter grants no
extension. These paths are host-tested with the reported gaps, including touch during a GPU-only hold.
The change has not been phone-booted. See the [comparison procedure](port-handoff/ikernel-power.md#validation).

The host regression replays the 50 ms idle flips and checks GPU and CPU boost release, then restores the boost with a
fast flip. On S24 Ultra Boot 33 the boost released at idle, with KGSL reaching 231 MHz
and returning to 1 GHz under touch. `oneios-tool phone ikernel bench --seconds 6` delivered
720 moves in 6016 ms. Six full scanout windows recorded 719 frames in 6.06 seconds,
roughly 112–121 frames/s per window, with zero reported drops or release waits.
This short run does not rule out visible stalls or establish sustained performance.

During lock on Boot 33 the power key went down at 318480.949. Its input path skipped the touch
boost. The 1200 ms animation hold expired at 318482.499, before the dimming step at 318482.982.
At 318483.029 surface 2 was still in flight after 50 ms. BackBoard's next delivery line reported
a 56 ms upper bound over two completions, including any gaps between command-buffer parts.
Scanout reported zero release waits and zero drops. The log establishes the gap in boost coverage,
but cannot attribute the entire stall to clock speed.

The native reader now requests a boost after delivering power-down on a lit display. The lock
transition gets up to two configured holds, capped at 2500 ms unless the ordinary hold is already
longer. This covers the second dimming burst for 2400 ms from key-down on the S24 Ultra.
Thermal checks still run within each ordinary hold interval. A wake from AOD gets one hold,
and full display-off cancels either request. Key-up, repeats and failed sends add no hold.
The 50 ms warning, Reims reply wait, surface lifetime and accelerated scanout are unchanged.

The host regression replays the Boot 33 timing with mock KGSL, including expiry, AOD wake and
display-off. Boot 34 still recorded a late present at 319578.119 with the boost active.
The 30-second unlocked gesture averaged 114.54 FPS over 28 complete windows. The lowest
window was 100.99 FPS. Two earlier drags without unlocking did not sustain animation.
Boots 33 and 34 both received two linear brightness targets 1 ms apart at the delayed
present. The native panel worker now coalesces that pair within 8 ms.

On the S24 Ultra, Boot 35 ran `oneios-tool phone ikernel bench --unlock --seconds 30` twice.
The first drag averaged 105.18 FPS over 27 complete windows (lowest 77.23), and the
repeat averaged 97.62 over 28 (lowest 87.00). Neither reported scanout drops or
release waits. The first lock produced no 50 ms warning. During the repeat, the SoC
reached 96.9 °C and thermal pressure became heavy. Six presents exceeded 50 ms
between 320029.334 and 320030.088 during the second lock. The two changes
[covering power-key transitions](https://github.com/akshaynexus/OneiOS/commit/27c2f8cf) and
[combining brightness writes](https://github.com/akshaynexus/OneiOS/commit/ad836718)
do not eliminate the stall. These runs had different thermal conditions and do
not isolate the performance effect of either change.

### Native AOD input and wake latency

The [Galaxy S23 Ultra report](https://github.com/akshaynexus/OneiOS/issues/470)
(SM-S918U1, iKernel 24C69, runtime 0.1.110) recorded 55–61 ms from power key
down to the UI boost summary for 226–239 threads. At 8685.407 the key woke
the phone from AOD. KGSL went from Warm to Full at 8685.408, the thread scan
finished at 8685.468 and the panel reported 120 Hz at 8685.734. The next
full scanout window had 20 frames in 1.02 s with zero drops or release
waits. MercuryPosterEx used 517.5 ms of GPU time over 15 completions.
The old log measures scan completion. It cannot establish when the first
display thread received its boost or attribute all lost frames to the scan.

The native worker previously collected every descendant thread before
applying the first CPU clamp. It now verifies the identity and ancestry of
cached display processes, applies the existing tiers as threads are found
and discovers the remaining tasks once. Posters retain their lower tier.
The rate-limited `ui uclamp: burst` line reports `first-display-us` to
the first verified display-tier write (`none` when absent) and `scan-us`
for the entire scan. The thermal limits, hold durations and idle restoration
from 0.1.111 still apply.

Host-tested and Android arm64 linted only, not booted. Stage the matching
runtime including `bin/xnuhost`. Lock, wait in AOD and wake with the side
key under comparable thermal conditions. Check the two scan timings,
`input: power key`, `panel power`, `gpu-host: the scanout:`, `SwapBegin`
timeouts, GPU delivery and `thermal:`. Confirm the GPU hold releases at
idle and One UI returns normally.

Boot 38 had 27 GPU hold releases during 127 seconds with just two clock
updates. Raw touch and pen contacts still reach iOS during AOD, but do not
start CPU or GPU holds there. The side key, double tap, accepted wake and
real animation still trigger boosts. The KGSL worker checks temperature
and applies or restores the floor before walking the thread list. An On
transition following an active side-key hold extends the hold without a
second wake poke. See [Boot 38 pacing](port-handoff/boot38-pacing.md)
for the host tests and phone checks. A refresh request alone cannot
establish panel cadence.

### Native display queue ordering after Boot 35

During the second lock, Reims reported 16 and 32 panel frames in successive
windows with zero drops and zero release waits. MercuryPosterEx completed 30
buffers in the first window. BackBoard reported 504.8 ms of GPU time over 37
completions and at most 5 ms from GPU end to host delivery. The 50 ms warning
measures the wait for a Reims reply after posting. It does not measure time
spent acquiring the host's present mutex. These logs show concurrent work but
cannot assign the six delays to individual Vulkan submissions.

The [native Metal scheduler overlay](../runtime/ikernel-gpuhost/patches/metal2vulkan/0013-prioritize-ready-display-and-stage-fence-updaters.patch)
compares newly ready work with queues that just regained submission room.
Previously any released hold beat a fresh display command. Now higher effective
priority wins and the held command wins ties. A fence waiter first sends its
required producer, following earlier holds if the producer has no staged group.
This prevents repeatedly selecting the waiter and trying to flush an empty group.
Event priority inheritance checks the event identity and signal value before
taking its mutex. Surface holds, reply timing, rendering and thermal limits are unchanged.

Host checks covered 71 GPU host tests and 19 scheduler, fence and event tests
on Mesa lavapipe without the Vulkan validation layer. **Not booted** for this
change. Rebuild with `oneios-tool build ikernel gpu --gpu-parts lib` and stage
the matching runtime with the new `gpu/lib/libreims_vgpu.so`. Keep the previous
library for rollback. Repeat both Boot 35 drags and locks at comparable starting
temperatures. Compare scanout FPS, drops, release waits, 50 ms warnings,
BackBoard delivery and thermal pressure. Check wallpaper, app transitions and
lock/wake for stale frames.

### Native Turnip compiler memory

The [Galaxy captures and test procedure](port-handoff/s26-compile.md)
document low memory during pipeline creation. On Android Turnip, the
background worker checks headroom while compiles run and after a burst.
It can ask bionic to return unused heap pages before the driver returns.
The periodic check disarms at idle. If Android refuses the optional worker,
a later compile can retry. Required workers retain their existing error
handling. There is no fixed compiler cap.

### Native scanout fence ownership after Boot 35

The first-flip host test waits on the actual readiness callback. The fake
display records the flip before returning to the worker, so its flip count
alone cannot establish that the callback has run. The test also joins the
worker before checking for a second signal. This fixes an intermittent
parallel-test failure without changing live display scheduling.

On the S24 Ultra, the first flip at 319894.204 reported `acquire_fence=yes`,
`out_fence=yes` and `release_fence=prev(sde_output_fence)`. The ten seconds
ending at 319924.390 had 1,105 flips with no skips, drops or busy retries.
In this path xnuhost duplicated each KMS output fence locally and later closed
that extra descriptor. Keeping the original on the displayed frame saves one
duplicate and one close per fenced flip. Scanout socket control data and the
single received descriptor now use stack storage.

An `EBUSY` retry stops polling a signaled fence but keeps it for `RELEASED`.
On Qualcomm command-mode panels the peer gets the outgoing frame's own
`PP_DONE` fence through `SCM_RIGHTS`. If the buffer was forgotten while on
screen, the original descriptor moves with it until retirement. Video-mode
DRM still releases the outgoing frame with the replacing commit's fence.

Host checks in `runtime/` (`cargo test --locked -p xnuhost --lib ikernel_host::scanout_link`)
cover descriptor identity, delayed retirement, malformed packets, busy retries,
video mode and lock/wake. All 15 scanout tests passed. The full xnuhost library
rerun passed with 617 tests and three ignored. Android arm64 `cargo check`
passed. **Not booted**. Stage the rebuilt `bin/xnuhost` in
the matching native runtime and keep the previous binary for rollback. Repeat
the drags and locks and compare the first flip, `ikernel: scanout:` totals,
`gpu-host: the scanout:` release waits and `thermal:` at similar temperatures.
Check visually for stale frames. This work scales with flips and does not
explain the system CPU spikes during long gaps between AOD updates.

### Radeon AIR shader reuse and persistent cache

The Xclipse/Radeon Metal add-on shares live vertex and fragment stages within one Gallium context when the lowered input NIR is identical. Pipeline state such as blending stays separate. Destroying a pipeline drops its reference; the last owner deletes the driver stage. The radeonsi ACO cache is enabled and uses a build ID derived from the Mesa pin, patches, and iOS toolchain. The plug-in prefers Metal's per-process cache container, then Darwin's cache directory, then a process directory under HOME. An existing `MESA_SHADER_CACHE_DIR` wins. `MESA_SHADER_CACHE_DISABLE=true` disables persistence and `RWA_DISABLE_STAGE_CACHE=1` disables stage sharing; neither is set by default. No Qualcomm/Turnip defaults change.

Adapted from [obviouslyvoid’s shader-cache work](https://github.com/obviouslyvoid/obviouslydarwin/commit/f182d8bb9fb4026449cd43e4843bb80ba2e73d8d). The [fork’s cold/warm S25 FE comparison](https://github.com/obviouslyvoid/obviouslydarwin/commit/8ed74243d) measured 194 s vs 142 s to the first frame; that is not a OneiOS result or evidence of an FPS gain. The host regression verifies the reused fragment stage survives destroying one pipeline. For device validation, stage the rebuilt matching Radeon add-on, compare cold and warm boots at the same starting temperature, and check the cache-location line, first command buffer and first presented frame. No Samsung boot was run for this change.

### Boot 24 compiler CPU on the S24 Ultra

At 1440×3120, 120 Hz the GPU host consumed 359.7% CPU over four seconds.
Three graphics workers each used 99–100% of a core. Two stack snapshots
26 seconds apart, resolved against Turnip build ID
`e46552755b80d9c0170f85490f58d43c04cd042c`, placed all three in
`nir_compare_deref_paths` under NIR variable copy propagation. The case
reached 46.2 °C when thermal pressure entered trapping. This measures
CPU compiler work and does not measure Adreno utilization.

Mesa overlay 0005 limits each linear copy-fact bucket to 128 entries.
When inserting a new fact into a full bucket, it forgets the old facts
after alias handling. Loads and stores stay in the shader unless the
optimizer can still prove them redundant. The compiler pool, rendering
backend and thermal protections are unchanged. The Android driver built
and the overlay test passed. Check the revised driver with
`phone ikernel diag --stacks`, `phone procs`, scanout and thermal logs
under comparable interaction. Restore the previous Turnip library with
`phone ikernel update --runtime-file lib/libvulkan_freedreno.so=PATH`
with iOS stopped to roll back.

Boot 25 used the first copy-propagation change alone. The S24 Ultra
recorded 1,197, 1,201 and 1,199 flips in consecutive ten-second windows.
These are panel flips, not application FPS. SoC samples still reached
95 °C. Three compiler workers spent over 90 CPU seconds each, now in
`nir_opt_dead_write_vars`, confirmed with Turnip build ID
`b7dcf0d3a15bfe1f4a5ec3d7c819081af766988a`. Overlay 0005 now also
forgets older dead-store candidates after checking a store against 128
candidates. Forgotten stores remain in the shader. The second change
built for Android arm64 and ran in Boot 26.

Boot 26 on the S24 Ultra presented Vulkan frames before the GPU host
received signal 9 at 315017.098. Jetsam had already shed background
processes with 569888 kB available. The sender of the signal is unknown.
BackBoard aborted building a render pipeline 4.36 seconds later. The
restarted compositor counted 2720 failed presents out of 2720 attempts.
Its framebuffer publications do not establish working acceleration.

Turnip overlay 0006 checks the cost of an explicit unroll hint before
duplicating a shader loop. Hints above 64 trips or 2048 estimated
instructions follow the usual backend heuristic, with a widened cost
product. This addresses a potential source of excessive compiler memory
use. It does not change the number of workers or the GPU clock policy.

Boot 27 (S24 Ultra, 24B156, 2026-12-14) loaded the revised driver
and queued the first panel frame directly from Vulkan. After 124 seconds
the compositor reported 11868 successful GPU presents, zero failed and
zero IDFB publications. The GPU host was still alive beyond Boot 26's
failure point. An eight-second drag injected 960 moves at 119.9 Hz,
with uneven output including 77 and 120 frames in separate one-second
intervals. The 120-second SoC sample was 76.4 °C and case 40.1 °C.
No GPU loss was forced to test recovery. Camera's post-demosaic dotFix
compute pipeline still reported a missing storage texture format.

### Native GPU host release fences

On the S24 Ultra, Boot 16 logged `release_fence=prev(sde_output_fence)`
and 59 releases in 1.02 seconds with no release waits. The GPU host
now keeps the single received fence inline, saving a heap allocation and
free per fenced release. The state lock holds the socket open through
each frame send, so the sender also avoids a pair of atomic reference
count updates. Fence timing and the wire format are unchanged.

In `runtime/ikernel-gpuhost`, `cargo test --locked` passed 74 tests,
including a socketpair check that surplus descriptors are rejected
and closed. The S24 Ultra test on 2026-12-15 booted the installed
0.1.88 runtime and then the same package with rebuilt `ikernel` and
`ikernel-gpuhost` on 24B156. Both reached `guest ready: first frame`.
With `oneios-tool phone ikernel bench --seconds 10 --hz 120` the eight
complete windows averaged 119.83 and 119.90 FPS respectively, both
with zero drops and release waits. The second drag began later and at
42.4 °C case versus 32.9 °C. This does not establish a speedup.
Lock/wake was not tested.

Before the second drag, `ikernel: scanout: 1196 frames flipped` in 10 s
coincided with backboardd GPU work of about 23 ms per second. A separate
five-second startup sample from `phone procs` showed SpringBoard using
108.5% CPU and ikernel-gpuhost 100.9% (100% is one core). The logs do
not establish whether the pre-gesture frames contained changing content.

### Native frame changes on the S24 Ultra, 2026-12-15

The GPU host now posts a present request from a fixed stack buffer and
avoids waking a copy waiter twice when the final response follows an
earlier copy acknowledgement. The iKernel swap resolver skips two
shared IPC lookups for the non-port release word `0x1`. These changes
preserve every present and leave the refresh policy alone.

`oneios-tool phone ikernel diag` also requests a bounded scanout comparison
on the direct gralloc window. See `oneios-tool phone log --grep 'RGB changes:'`.
The comparison takes up to 24 pairs with consecutive presentation sequence
numbers, ignoring unshown buffers. Exactly four workers compare visible RGB
in strips on the S24 Ultra after release fences signal and dma-buf read
access begins. They ignore alpha, X and stride padding. The log records
the second sequence of each pair and its count of differing pixels.
Only linear AB24 and XB24 are supported. A busy sampler skips incoming
buffers, and a fence timeout ends the sample. No comparison runs during
normal display. The 1% bucket describes area only. It cannot establish
whether a change matters to the user.

On 24B156 with the 0.1.88 package and rebuilt native binaries, a
1440 × 3120 pre-input sample showed 24 differing pairs out of 24,
peaking at 20,759 changed pixels. Two early drag samples peaked at
1,763 and 1,757 pixels. One other attempt had no usable fence.
During `phone ikernel bench --unlock --seconds 10 --hz 120`, 16 of 24
pairs changed at least 1%, peaking at 1,723,198 pixels. After the gesture,
seven pairs were identical and the remaining 17 changed at most 661
pixels each. The samples cannot identify the layer producing the changes.

A separate 10-second drag with sampling off averaged 75.81 FPS across
eight complete windows, with a low of 43.56 FPS, no drops and no waits
for release. Backboardd went from 19.7 ms of GPU execution in a one-second
window before motion to 755.8 ms in a one-second window during motion.
The case was 40.9 °C. These are different workloads from the earlier
near-120 FPS drags. No overall speedup can be inferred. Host tests
passed for iKernel (368) and the GPU host (78).

### Native motion timing on the S24 Ultra (2026-12-15)

The direct Vulkan path passes its window slot inline through retirement.
AImageReader retains its own release callback. A release wakes blocked senders
only when needed. The display link reports the time immediately after each
successful KMS commit. A zero timestamp counts as unshown. The interval
histogram spans reporting boundaries and resets on reconnection. A commit
does not prove that a different picture reached the eye. Use the RGB
comparison above separately to check content.

Patch 0014 preserves Vulkan DONT_CARE for a full, single-colour Reims
window pass that overwrites the target. Scratch textures, partial draws,
letterboxing, explicit clears and panel blanking retain their previous
load actions. The host present tests passed with lavapipe and validation
disabled. For a comparison with the earlier library, restore the backed-up
lib/libreims_vgpu.so with phone ikernel update --runtime-file.

The guest copies the swap counters under the queue lock and writes the
report after unlocking. With frame tracing disabled the worker skips the
extra timestamp read. The framebuffer report counts gaps over 12.5 ms
and the longest gap between eligible SwapEnd arrivals, including the gap
across a reporting boundary. Compare these with the downstream KMS
intervals during continuous motion. Idle intervals can be intentional.

On 24B156 at 1440×3120 and 120 Hz, each session used a 12 s unlock
benchmark, a 12 s drag and a 15 s drag. The table uses complete windows
from the final drag in each session. A used rebuilt native binaries with
the original GPU library. B added patch 0014. C added the swap queue
changes and temporarily ran WidgetRenderer at ordinary app priority.
Widget priority was restored because the long stalls persisted.

| Build | KMS FPS | Intervals | Over 12.5 ms | Over 20 ms | Max ms | Case start to end °C |
|---|---:|---:|---:|---:|---:|---:|
| A | 116.14 | 1521 | 19 | 13 | 54.676 | 39.0 to 39.1 |
| B | 116.45 | 1527 | 19 | 10 | 51.930 | 43.1 to 43.4 |
| C | 116.68 | 1531 | 14 | 9 | 54.673 | 41.2 to 42.1 |
| D | 116.74 | 1527 | 17 | 10 | 46.900 | 39.8 to 41.0 |

D retained the swap changes, restored the original widget scheduling and
added the clock and child notification changes in [native runtime](native-runtime.md).
Its 15 s drag logged 49.786 ms between guest SwapEnd calls, 46.900 ms
between KMS commits and zero unshown frames, drops or release waits.
The two clocks report separate windows. These maxima do not identify the
same frame. Long gaps already occur upstream of KMS. Its 30 s thermal
report during the drag measured 442% host CPU and 94.6 °C SoC.
Unlock remained worse at 139.664 ms maximum KMS interval. Starting
temperatures varied and the tests do not establish a causal speedup or
sustained 120 FPS. Local logs are in out/session-logs/motion-d3.log and
out/session-logs/motion-summaries-1215/. The final host runs passed
371 iKernel tests (five ignored) and 79 GPU host tests.

E kept D's GPU host, library and supervisor, and added the VM and IPC
changes described in [native runtime](native-runtime.md). F used exactly
E's four runtime hashes and changed only the installed Ultra Island dylib.

| Build | KMS FPS | Intervals | Over 12.5 ms | Over 20 ms | Max ms | Guest max ms | Case start to end °C |
|---|---:|---:|---:|---:|---:|---:|---:|
| E | 116.36 | 1520 | 17 | 11 | 53.050 | 60.264 | 38.5 to 40.2 |
| F | 116.89 | 1526 | 15 | 10 | 46.338 | 50.901 | 34.2 to 35.9 |

The larger difference came after motion stopped. SpringBoard fell from
175.9% to 1.9% of a core in five-second samples. The session fell from
276.5% to 152.3%. A later F sample showed SpringBoard at 1.0%,
backboardd at 58.3% and the GPU host at 45.7%. The display still
committed about 120 frames per second without touch. The 90 s thermal
samples were 95.0 °C SoC for E and 81.1 °C for F. F later measured
45.1 °C at 120 s and 65.2 °C at 150 s. These are snapshots at
different starting temperatures and phases of motion.

A fourth, separate 20 s drag on F drove the GPU to 97% busy at the end.
KMS averaged 87.71 FPS over 1,588 intervals with 471 over 12.5 ms and
122 over 20 ms. Several backboardd windows exceeded 800 ms of GPU
execution per second. No dropped buffers or release waits were reported.
This heavier GPU workload is not interchangeable with the earlier drags.
See the local motion-e3, motion-f3, motion-f4 and motion-f-settled logs.

### Direct scanout compression and swap timing (SM-S928B, 24B156)

Boot G adds the Qualcomm UBWC allocation bit for GPU-only direct RGBA8
windows on the S24 Ultra custom driver. The previous default allowed
compression but F allocated linear slots. G also wakes the iKernel swap
worker only on an empty-to-nonempty transition. Keep the presentation
reply and retire fences intact. Use `ikernel-scanout-ubwc=0` for linear
rollback or for the linear RGB comparison.

On the phone, the direct gralloc window reported 1440 × 3120, stride
5888, six buffers and modifier `0x0500000000000001`. The display log
reported `KMS ATOMIC_TEST_ONLY accepted modifier 0x0500000000000001 on
split planes L=93+R=144` followed by a committed flip with fences.
These logs verify import and commit. Visual fidelity was not assessed.

| Drag | KMS FPS | Intervals | >12.5 ms | >20 ms | Max ms | Guest max ms | Case °C |
|---|---:|---:|---:|---:|---:|---:|---|
| G3, 15 s | 116.77 | 1535 | 10 | 9 | 55.477 | 57.294 | 33.9 to 35.0 |
| G4, 20 s | 104.41 | 1894 | 237 | 47 | 31.413 | 41.931 | 34.2 to 34.3 |

G3 recorded six coalesced swaps, peak queue 5.485 ms and peak present
12.486 ms. G4 recorded 208, 15.681 ms and 37.156 ms respectively. KMS
reported zero unshown buffers in both. Independent report windows cannot
align individual stalls. G4 was faster than F4, though backboardd averaged
769 vs 803 ms of GPU execution in the last 18 delivery reports and the
two changes were tested together. The SoC read 86.0 °C at 90 s, 44.0 °C
at 120 s and 81.8 °C at 150 s. Sustained cool operation remains unproven.
Local logs are motion-g1 through motion-g4 in out/session-logs. Host tests
passed for iKernel (375), GPU host (79), supervisor ikernel_host (247)
and phone ikernel (55).

After G, the KGSL watchdog avoids repeat wake writes during continuous
input and scanout while keeping thermal checks. The benchmark now reports
host injection delays and accepts `--step` to vary direction changes at
a fixed input frequency. These follow-ups passed 248 supervisor and 57
phone CLI host tests. They have not been booted on the phone.

### Drag distance and short transitions

The S24 Ultra boot of [735e4095](https://github.com/akshaynexus/OneiOS/commit/735e4095726fa2f78d0e2e5e2521354e5c5170a4)
used the updated KGSL wake logic. Local motion-h2 and motion-h3 each
injected 1,800 moves in 15 seconds at 120 Hz with no host slots missed.
Step 18 produced 117.74 KMS FPS with seven intervals over 20 ms. Guest
peaks of 43–49 ms occurred in five one-second windows. Step 54 produced
104.48 FPS with 33 intervals over 20 ms and 111 coalesced swaps. The last
ten backboardd reports averaged 497 and 732 ms of GPU execution respectively.
The case rose from 34.0 to 35.6 °C and then 37.4 °C. These runs cannot
isolate drag direction from page content or GPU pressure.

The later transition benchmark uses compact [KMS timestamps](../runtime/ikernel-gpuhost/PROTOCOL.md)
and touch events on the same monotonic clock to score each opening and
closing independently. Fence closing and first-buffer logging happen
outside the scanout mutex. For the commands and guest verification see
[Building OneiOS](building.md).

### Native guest graphics backports

In the [second iDroid pass](port-handoff/idroid-next.md), iKernel tracks GPU
event sockets during connection and borrowing so a fork can close its inherited
copies. Large replies reuse per-thread storage with a per-call length limit.
See [fork ownership](https://github.com/tiann/iDroid/pull/2056) and
[reply storage](https://github.com/tiann/iDroid/pull/1758). The changes leave
the display connection and the separately pinned renderer in place.
IOSurface now supports cross-process keyed values, protects pending lookups
from concurrent release and normalizes linear `&20h` to `2C0h` (RG16Float).

With an xtool SDK and no offline Metal compiler, `oneios-tool build ikernel guest`
embeds the pinned shader source in `metaltri`, `metalsurf`, `metalblur`, `metalfetch`,
`metalroute` and `metalxr`. The tests call `newLibraryWithSource:options:error:` at runtime.
The [build options](building.md#native-runtime-build-ikernel-and-phone-ikernel)
still accept `IOS_METALLIB`. The S24 Ultra boot exercised the installed renderer.
The new guest tests are host-built only. `metalrecord` uses CoreVideo to check both
planes of a padded recording surface after a Metal store.
