# Frame pacing and display timing

[Graphics and display](gpu.md) · [Device coverage](../README.md#devices)

Compare application frames, compositor submissions and panel flips over the same interval. Check the [upgrade measurements](#s24-ultra-frame-pacing-during-the-24b156-upgrade-2026-12-04) for the impact of background work. For native pacing use [scanout measurements](gpu-measurements.md#s24-ultra-swap-pacing).

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 2.5 One frame end to end, and the way to 120 fps (fix-fps-scheduler-migration, 2026-11-23)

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
  3 flushes with no GPU work before them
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
  (`Compile(Budget(Time))`) with every core busy, and on slower GPUs (Adreno 730, Galaxy S22+ SM-S906U1, issue #485)
  `backboardd` pipelines can also exceed 20 s. Both `userland/metal/rt/patches/0076-compile-deadline-from-env.patch`
  (`metal2vulkan-rt`) and `userland/metal/m2v-compile-deadline.patch` (legacy `624bab3`) read
  `METAL2VULKAN_COMPILE_DEADLINE_S` (1-600). `CompileDeadline.inc` sets it to 120 s in non-`backboardd` clients by
  default while keeping `backboardd` at 20 s (preserving S24 Ultra's default frame-path behavior). Passing an explicit
  `boot-args-add=oneios-compile-s=SECONDS` (1-600) applies to all Metal clients including `backboardd`;
  `oneios-compile-s=0` keeps 20 s everywhere. The Galaxy S22+ host table row (`galaxy-s22-plus`,
  `runtime/bridges/hw/host_device.rs`) adds `oneios-compile-s=120` by default (issue #551): the S22+ boot on main
  `ffc5e6ed` in #485 logged `backboardd` exiting "Metal failed to build render pipeline" (`budget exceeded: Time` on
  the lock screen's `spec=PBGRAXmw_A3S1Xhfu` pipeline) four times, backboardd[63] -> [411] -> [554] -> [689], each
  respawn taking SpringBoard with it. A user's own `boot-args-add=oneios-compile-s=N` still wins; the S24 Ultra and
  every other row keep `backboardd` at 20 s. Host-tested only (not phone-booted). Proof on an S22+: no
  `Compile(Budget(Time))` among `backboardd`'s `oneios-gpu-text` lines and no `sheng-exit: backboardd` respawns.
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
That profile also defaults `gpu-kgsl-ui-rb=1`; both switches default to `0` elsewhere, and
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

## Native IOMobileFramebuffer frame timing

The native 24B156 display bridge reports the swap ID and Mach handoff time through
type 3 frame-info notifications. See [the native runtime notes](native-runtime.md#lock-screen-frame-info-on-24b156)
for the selector contract and lock-screen validation steps. Host-tested only.
