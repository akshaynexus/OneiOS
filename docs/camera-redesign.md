# The Camera on the S25 Ultra: a design review (2026-12-11)

A review, not a fix: nothing here was built or booted. It reads the logs of zm104 to zm116
(`out/session-logs/zmNNN/`), `userland/camera/README.md` (zm104-zm115), `docs/gpu.md`, `runtime/bridges/camera/README.md`
and the working tree of branch `s25u-camera-120fps` at `c8204f74` (with the GPU helper's uncommitted lazy heaps and rt
patch 0057, and the host helper's uncommitted `backend_hal.rs`). **[F]** is read in a log or the code (named),
**[G]** is a guess to be checked on the phone.

The goal: the iOS Camera as smooth as on an iPhone (preview, lens switches with no dropped frame, photo, Live Photo,
video on every sensor) without memory starvation.

## 1. The finding: it is not the lens switch

Twelve boots tuned the lens switch (pool bounds, reserves, buffers made ahead, covers of gaps: about 60
`oneios-camera-*` switches now). The logs say the lens switch itself has worked since zm111:

- **Four of five switches drop 0 frames in every boot** (zm111 five of five; zm112, zm115, zm116 the four after the
  first) [F: the `lens switch to` lines]. Their cost lines say 0 new graph buffers, 52-220 Metal allocations in 1-31 ms.
- **The one that fails is always the first telephoto switch, and in every boot it is the same moment** [F,
  `zmNNN-xnuhost.log`]:

  | Boot | Guest kernel start | Camera opened | First tele switch | First photograph | `oneios-cpu` then |
  |---|---|---|---|---|---|
  | zm111 | 6175 s | about 6245 s | 6276.8 s (0 dropped) | just after | all 800% |
  | zm112 | 6853 s | about 6915 s | 6947.1 s (235 dropped) | just after | all 800% |
  | zm115 | 12222 s | about 12300 s | 12366.9 s (276 dropped) | 4 s after the master change | all 792-800% |
  | zm116 | 13201 s | 13259.8 s | 13292.7 s (288 dropped) | 13301.0 s | all 800% |

  So the "first telephoto switch" is: 90-145 s after the guest kernel started (SpringBoard, iconservicesagent,
  PosterBoard, chronod, locationd, the widgets still launching), 33 s after the Camera's cold start, and with the
  first photograph inside its 11 s window (zm115: the still asked 20:03:26, the switch line 20:03:34 with `4
  photographs'`). It measures three ramps at once, none of them the lens.
- **Every guest CPU is busy for the whole camera session** [F]: zm116's `oneios-cpu` says `(all 787-800%)` in every
  line from 13242 s to 13580 s, with `kernel_task` at 113-329% (pageout and the compressor) and cameracaptured at
  88-252%. It falls to 167-402% only when the Camera closes (13600 s). The preview's hub thread, the graph, the
  software JPEG lanes, the pageout thread and the launch storm share 8 CPUs that are all taken.
- **The memory is not out, it is slow to come** [F, zm116 `oneios-mem` at 13294 s, the first tele switch]: free 28 MiB
  but file-backed 1606 MiB, compressor 0, `memorystatus available 1634 MiB`. The pageout thread keeps
  `vm_page_free_target` = 8000 pages of 4 KiB = 31 MiB free (`VM_PAGE_FREE_TARGET_LIMIT` 2000 x 16 KiB,
  `osfmk/vm/vm_pageout.c`: an iPhone's figure). A burst (wired 2182 -> 2813 -> 3306 MiB in 60 s, anonymous 1085 ->
  1613 MiB) outruns it, and each allocation waits for a stolen page. An iPhone refills 31 MiB in a moment; here a
  first touch is about 170 us a 16 KiB page (`userland/camera/README.md` "Lens switches": 60 ms for 5.5 MiB), so
  1.1 GiB of new wired memory is about 12 s of CPU in faults alone, on CPUs that are already full.
- **iOS's pressure never fires because by its own count there is none** [F]: `oneios-pressure: level normal ...
  warning below 910, critical below 242 MiB`; the least `available` of zm116 is 822 MiB (13566 s, video), and 1513-1798
  MiB through the photo session. File-backed pages count as available. One `vm-compressor-thrashing` kill (13324 s).

**Conclusion.** The lens-switch buffer work is done; more pool and reserve tuning will keep moving the same 30-140
MiB between the first seconds and the first switch (zm112 -> zm114 -> zm115 did exactly that). What is left is (a)
the bytes the camera's start wires, (b) the CPU the steady state burns, (c) the test, which always puts the first
switch and the first photograph into the launch storm. Sections 2 and 3 are the bytes and the CPU.

## 2. Where the bytes are (zm116, `oneios-tool log mem`)

Wired, MiB (`oneios-wired`; the owners add up):

| Time | Wired | GPU own | GPU imported | IOKIT | IOSurface kext | MLOCK | Compressor |
|---|---|---|---|---|---|---|---|
| 13201 (boot) | 278 | 0 | 0 | 70 | - | - | 0 |
| 13263 (camera 3 s old) | 2182 | 1197 | 313 | 1392 | 198 | 58 | 0 |
| 13326 (after the first tele switch) | 3306 | 1463 | 970 | 1980 | 395 | 253 | 345 |
| 13566 (video, the least available) | 4105 | 1828 | 1010 | 2507 | 606 | 347 | 455 (holding 1246) |

By process, the Metal runtime's own rows (`GM`, `GH`) [F]:

| What | cameracaptured | backboardd | Needed |
|---|---|---|---|
| MTLHeaps (`GH heap`) | 295-299 MiB, **0-3 MiB placed** (`top 288/0`: FigMetalAllocatorBackend-Shared-PhotonicEngine, 260 MiB asked) | 46 MiB, 3-34 placed | what is placed |
| Converted RGBA images of two-plane surfaces (`GM cv`) | 18-24 images, 265-385 MiB | 8-10 images, 191-205 MiB | 2-3 a process: only the surfaces in a frame |
| Plain textures (`GH tex` less cv) | 81-137 MiB (72 MiB of them copies of surface planes, zm113) | 204-325 MiB (up to 216 MiB copies of surfaces) | no copies |
| Own GPU memory (`oneios-gpu-clients` own) | 411 -> 848 MiB at the first tele switch | 188 before the Camera, **602 from its start** | - |
| Imported surfaces, wired for the GPU | 145 -> 509 MiB (33 -> 80 surfaces) at the first tele switch | 106-137 MiB | the pools' bounds |

The plug-in's own wired memory (`MLOCK 218-347 MiB`, `userland/camera/README.md` zm113-zm115): the photograph's 4
buffers made, wired and touched ahead (139.6 MiB, kept between photographs), the Live Photo reserve (22), the JPEG
lanes' copies (16), the still slots (38), the frame copy (4). Other processes: MercuryPosterExtension 105+35 MiB of
GPU memory while the Camera is in front.

CMCapture's pools are declared at 768-806 MiB in 22-25 pools (`memory: pool ...` lines) and made when used: the
photograph's (StillImage 139.5, SoftISP 163, PhotonicEngine 81, Deep Fusion 38), the Live Photo's
(BWPhotoDecompressorNode 114, VIS in photo mode 47.5), the preview's (2 x 32.6, the stitcher's 43).

An iPhone has none of the three biggest rows: its GPU samples a two-plane IOSurface in place (no RGBA image, no
copy), a heap's pages are taken at first touch, and the ISP, not a CPU, scales and compresses.

## 3. Every approach considered

Gain is MiB of wired memory or CPU; effort is for one helper; risk says what can break.

### A. The GPU runtime (the largest, and the most certain)

| # | Approach | Gain | Effort | Risk | Evidence and state |
|---|---|---|---|---|---|
| A1 | Lazy heaps: a heap takes its block at its first placement and gives it back 2 s after the last (`oneios-heap-lazy=1`, `bridge/src/abi/memory.rs` `HeapInner::enter`) | 288-384 MiB in cameracaptured, about 40 in backboardd | done in the working tree | a placement that cannot get its block returns nil | `GH heap 23/295M used 0M top 288/0` in every sample of zm113-zm116. **Uncommitted, not built, not booted** |
| A2 | Textures over one plane of a surface in place (rt patch 0057, `oneios-surface-in-place=1`) | 72 MiB in cameracaptured, up to 216 in backboardd, and their copies at every submission (`GT cp`) | done in the working tree | Turnip's linear layout rules (pitch, 4-row padding); a half-drawn surface if render targets go in place (`=2`, not the default) | zm113's census. **Uncommitted, not booted** |
| A3 | Bound the converted images: a small ring a process (LRU, 3 in backboardd, 6-8 in cameracaptured), decoded again on a miss | 150-265 MiB in cameracaptured, about 140 in backboardd | 2-3 h (rt: `ycbcr::SharedImages`, `DeviceOptions::surface_copies_kept`; the image is already decoded at a surface's each new content) | a texture sampled by a later command buffer with its image evicted must decode again (count it: `GV dy`); a render target's encode back must finish before eviction | `GM cv 24/385M t 47` beside pools whose surfaces are each written once a cycle: the image of a surface that is not in the current frame holds nothing the next decode does not rewrite |
| A4 | Converted formats (500, `YCBCR8_420_2P`) held in `RGB10A2Unorm` or `RGBA8Unorm`, not `RGBA16Float`, where the source is 8-bit and the use is a sample | half of backboardd's cv (about 100 MiB), part of cameracaptured's | 1-2 h (rt 0049's narrow rule extended) | banding in extended-range or 10-bit content: only for 8-bit sources, never a render target | backboardd's 9 images are 21 MiB each (1180x2556 x 8 bytes): the preview layer, 8-bit '420f' |
| A5 | True zero copy: one `G8_B8R8_2PLANE_420_UNORM` image over the import, sampled with `VkSamplerYcbcrConversion` or as two plane reads in the translated shader | all of cv (460-590 MiB in the two processes) and the decode's GPU time a frame | days: the bindless arrays take no immutable sampler (`docs/gpu.md` "The boot-args read whole"), so each sample site of a two-plane texture must be lowered in the translator; blits, views, `getBytes` and writes need routes | high; touches every pipeline | what an iPhone does. A2 gives the plane images in place that the lowering would read. Not for today; A3+A4 take most of its bytes first |
| A6 | Count and stop the churn: cameracaptured `made +352 gone +306` GPU objects in 10 s at the first tele switch (`oneios-gpu-kinds`), `2211 Metal allocations in 2059 ms` | CPU and faults in the window | 1-2 h to name the sizes (a lasting `GA` row by size class), then keep freed blocks of the hot sizes | more memory kept if the keep is too generous: bound it | zm115, zm116 cost lines |
| A7 | GPU memory accounting to iOS: report the runtime's own blocks in the task's footprint so jetsam and CMCapture's own pressure handlers see them | none directly; makes iOS's pressure fire at the truth | 2-4 h | may start jetsam kills of the Camera (zm47) before A1-A4 land | cameracaptured holds 848+829 MiB that `memorystatus available` does not charge to it. After A1-A4 |

### B. The camera plug-in and what CMCapture is told

| # | Approach | Gain | Effort | Risk | Evidence and state |
|---|---|---|---|---|---|
| B1 | The secondary lens gets no streaming frames while one HAL stream feeds every lens (photo mode asks the ultra-wide at ratio 1 with `StreamingOutputsEnabled` 1; the hub fills its PrimaryScaler with **the same picture** as the wide's) | 9 preview buffers (49 MiB) and their converted images (about 130 MiB), half the hub's scaling (1.5-2.5 ms a frame), the stitcher's registration of two identical pictures (`GQ FigRegToolbo 36/18`) | 1-2 h (`group_secondaries`, `ocf_share_streaming`; video mode already runs this way: ratio 10, outputs 0) | BWBravoStreamSelector or the preview stitcher may wait for a synchronized pair at a zoom-out transition: an A/B with a rollback word | `lens: Back Camera's frames carry the metadata of 0 secondary lens(es) (... BWBravoStreamSelector keeps the master, iOS crops it)`: iOS already runs on the master alone |
| B2 | The plug-in stops wiring ahead once A1-A4 freed the memory: the photograph's 4 buffers (139.6 MiB wired for the whole session), the reserve, the copies | 140-200 MiB of `MLOCK` | 1 h, mostly deleting defaults (`oneios-camera-still-early=0` exists) | the shutter pays 4 x 60 ms of first touches when memory is short again: this is the loop zm80-zm115 went round, so only after A1-A3 are booted | `MLOCK 218-347 MiB`; zm112's `2 of 4 ... in 20596 ms` |
| B3 | Live Photo off as the Camera's default setting (the user's toggle kept), until its JPEG is not software | about 1.5-2 CPUs in photo mode (2 lanes of 33-66 ms encodes a frame), the decompressor pool (114 MiB when used), VIS in photo mode (47.5), the reserve and copies (38) | 1 h (a default in `com.apple.camera`, not a capability) | the owner asked for Live Photo: **ask the owner first** (CLAUDE.md, capabilities) | cameracaptured at 150-250% in photo mode; zm115's `-11800` was the lanes starved |
| B4 | The Live Photo's JPEG on hardware | the same CPU, with Live Photo on | days: a JPEG bridge (kernel, xnuhost, host encoder); Android has no general hardware JPEG codec outside the camera HAL [G] | new bridge | `userland/camera/README.md` zm113-zm115 "Not done" |
| B5 | A simpler still: one HAL still (Samsung's own noise reduction) instead of Apple's 4-frame bracket fused by NRF | the 260 MiB heap's use, the SoftISP pools (163 MiB), 3 of 4 StillImage buffers (105 MiB), about 1.5 s of four HAL stills a photograph | 1-2 days: which frame statistics and capability keys make CMCapture pick a single-frame capture type (`docs/camera-pipeline.md` section 1) [G] | photo quality and the paths proven since zm63 | the bracket's four stills come 305-544 ms apart (zm115) with the preview's gaps of 102-332 ms between them |
| B6 | A smaller device profile (a model with two lenses or less RAM) | fewer streams and pools | weeks: the device identity, the device tree, the capture plist are one model's | everything | the costs above are the GPU runtime's and ours, not the model's: an iPhone18,2 runs this graph in about 3 GiB. Rejected |
| B7 | Capabilities off (Deep Fusion, semantic rendering, depth) | already taken: `Deep Fusion is answered off`, `capacities cut in 7 pools, 376 MiB less at most` | - | - | nothing large is left here except B3 and B5 |
| B8 | A fixed camera arena made at the session's start | none in bytes; moves the faults to the start | 1 day | it is what the reserves and the early buffers already are, and zm114 showed the cost of making more at the start (9678 ms on the maker queue, 555 frames dropped). Rejected: cut the bytes instead |
| B9 | The preview pool at the HAL's size (1920x1440, no CPU scaling) | 3.6-4.8 ms a frame of scaling, twice with two lenses (worst 168 ms) | [G] needs the format CMCapture takes its PrimaryScaler size from; else scale in the host helper (C2) | a preview of another shape than iOS lays out | `hub: ... scaling 3.6 ms`, zm115 |

### C. The host camera side

| # | Approach | Gain | Effort | Risk | Evidence and state |
|---|---|---|---|---|---|
| C1 | The HAL's lens change without a gap: Samsung's app ramps the zoom ratio through the lens threshold; we jump 0.60 -> 4.30 in one request and the HAL has no frame for 207-330 ms | the visible stall of every switch (the cover's copies hide part) | 1-2 h: ramp `CONTROL_ZOOM_RATIO` over 6-10 requests in `backend_hal.rs` `request_settings` when the ratio crosses a lens; the helper's work in flight (fewer requests in flight, the vendor's seamless tags, `backend_hal.rs` near line 900) is the same target | a ramp delays the lens by its length; S25 Ultra row only | zm111: `273 ms at 942 ms (299.9 ms: the HAL had no frame)`; `physical camera ... 590-620 ms after the zoom` |
| C2 | The host helper scales to the pool's size (NEON, native speed, no guest fault), the guest copies | the hub's scaling (B9's gain) without touching CMCapture | 2-3 h (`convert.rs` has no scaler yet; the size in `START`) | 4.1 -> 5.7 MB a frame through the ring | as B9 |
| C3 | The frame buffer mapped, not copied: `frame buffers not mapped (0xe00002c2): copied into 4052 KiB` on every boot since zm110 | one 4 MiB copy a frame and its faults (34-124 a read under pressure) | the kernel-address map is refused for `kernel_object` (kernel-ocd2: a physical range); zm119: that range began 12 KiB into a page and the reader died of SIGBUS (kernel-ocd3: whole 16 KiB pages; built, not booted; `drivers/camera/README.md`) | none | the hub's `10 s, the pages` line, zm115 |
| C4 | Camera frames straight from the HAL's dma-buf into guest IOSurfaces | two more copies a frame (about 8 MiB/frame) | weeks: guest RAM is one memfd; a gralloc buffer would have to be a device-memory window, an IOSurface over it, and a Turnip import by dma-buf instead of host pointer | high | the copies are 2-4 ms a frame; the bytes of section 2 are not here. Not now |

### D. The guest's memory and CPUs

| # | Approach | Gain | Effort | Risk | Evidence and state |
|---|---|---|---|---|---|
| D1 | A free cushion sized for this guest's fault cost: `kern.vm_page_free_target` (a read-write sysctl, `bsd/kern/kern_sysctl.c`) or a boot word in hosted patch 0058's file, 256-384 MiB instead of 31 | a burst's first 256-384 MiB come without waiting for pageout; taken from 1.5-2.7 GiB of file-backed pages | 1 h and a kernel build | more pageout work when idle; the README's 2026-11-12 decision "no change to XNU's free targets" was made for the give-back: **ask the owner** | free 28 MiB with 1606 MiB file-backed at the first tele switch; `103102 pages compressed meanwhile` |
| D2 | More guest RAM: `ram=auto` gives 6144 of 11112 MiB (1664 MiB headroom, 850 for tasks' page tables, 256 for KGSL) | 500-1000 MiB [G] | 1 h (`runtime/xnuhost` memory fit) | the way back to One UI needs its headroom (`ram-session-reserve`) | `xnuhost I memory: ram=auto ...`. A cushion, not a fix: the wired growth is what must fall |
| D3 | Huge pages or batched maps for large wired allocations | the 170 us a page of first touch | days (`docs/booter.md`: one map a 16 KiB page; xhmap already gives one VMA a task) | the VM's core path | 1.1 GiB of new wired memory is 12 s of faults. After the bytes are cut (2026-12-11: zm118 put most of it on the guest kernel pmap's global TLB lock, held 51 us a kernel map for an mmap in xnuhost; the kernel's range is now one VMA of oneios_xhmap with `xhmap=auto`, booter.md 2.2; built, not booted) |
| D4 | iOS's own pressure path: a warning to cameracaptured after a photograph, or lower thresholds | CMCapture and CoreImage purge caches | 2 h [G] | purges what the next photograph needs | pressure stays `normal` at 822-1798 MiB available. After A7 |
| D5 | The launch storm kept off the camera: the widgets', posters' and icon work at utility while an app with the camera is in front | CPUs in the first two minutes | [G], RunningBoard policy | background work delayed | `(all 800%)` with iconservicesagent 97%, MercuryPosterExtension 41%, PosterBoard 26% |

### E. The test itself

Every boot opens the Camera about 60 s after the guest kernel starts and taps the telephoto 33 s later with a
photograph behind it. A proof boot should say which ramp is which, at no cost (the lasting lines exist):

1. Wait until `oneios-cpu` says under 400% for two lines (about 3 minutes after the boot), then open the Camera.
2. Switch 0.5x, 1x, tele, 1x with no photograph; then a photograph at 1x; then the tele again with a photograph.
3. Read: each `lens switch to` line, `oneios-tool log mem` (the wired and GPU rows at the camera's start, +30 s,
   +60 s), `GH heap`, `GM cv`.

If the first tele switch is clean in step 2, the lens work is closed and the first photograph's ramp (A1, A3, B5) and
the launch storm (D5) are the open items.

## 4. What an iPhone does differently, and the cheap equivalent

| iPhone | Here | Cheap equivalent |
|---|---|---|
| The GPU and the display sample a two-plane IOSurface in place | An RGBA image a surface, in two processes (457-590 MiB) | A3 + A4 now, A5 later |
| A heap's pages are taken when touched | 288-384 MiB wired at `newHeap` | A1 |
| The ISP scales, the JPEG is hardware | CPU scaling (3.6-4.8 ms a frame, twice), 2 software JPEG lanes | B1, C2, B3/B4 |
| Each lens is a sensor with its own stream | One HAL stream copied into two lenses' buffers | B1 |
| A page fault is about 1.5 us of kernel time | 30-170 us | fewer new bytes (A, B2), D1's cushion |
| The lens change is the ISP's, with both sensors streaming | Samsung's HAL cold-switches on a jump of the ratio | C1 |

## 5. The plan for the next three hours

The budget this buys, from zm116's rows: cameracaptured about -290 (A1) -200 (A3) -72 (A2) -180 (B1), backboardd about
-140 (A3) -100 (A4) -150 (A2): **900-1100 MiB of wired memory less**, before the plug-in gives back its own 140-200
(B2). Target lines after it: `oneios-wired` under 2600 MiB 60 s after the camera's start (zm116: 3306), GPU own under
900 MiB (1463), compressor holding under 400 MiB (845), `oneios-cpu` with `kernel_task` under 60%.

**The single highest-leverage change: boot A1 + A2 (already written), then land A3.** They are the only items that
remove hundreds of MiB each with no change to what iOS is told.

| Helper | First (hour 1) | Then (hours 2-3) | Proof lines on the phone |
|---|---|---|---|
| GPU runtime (`userland/metal/rt`, the bridge) | Finish, host-test, commit and build A1 and A2 as one gpuaddon (both on the `galaxy-s25-ultra` row, rollbacks `oneios-heap-lazy=0`, `oneios-surface-in-place=0`) | A3: the converted images' ring (a count a process from a boot word, default 3 for the render server and 8 elsewhere on the S25 Ultra row; `GY` row gains the evictions and the decodes after a miss). A4 if time is left | `OneiOS rt switches: ... lazy_heaps=1 host_in_place=1`; `GH heap N/xM` with x near `used`; `GM cv` at most 8 (cameracaptured) and 3 (backboardd); `oneios-gpu-clients` cameracaptured own under 450 MiB at the first tele switch (zm116: 848), backboardd own under 350 (602) |
| Camera plug-in (`userland/camera`) | B1 behind `oneios-camera-secondaries=master` on by default for a group fed by one host stream, rollback `=config`; tests in `tests/test_formats.c` (`ocf_share_streaming` photo 1) | C3's guest half (the reader's map) with the host helper; then B2 as a second build (`out/camera-lean1`: `still-early`, the reserve and the copies off by default) to boot only after A1-A3 show free memory at the first photograph | `lens: group Back Triple Camera streams 1 of its 3 lenses` in photo; `graph buffers wired now` about 9; the hub's `scaling` halved; no `frame buffers not mapped`; `MLOCK` under 80 MiB in `oneios-wired` |
| Host camera (`runtime/bridges/camera`, `drivers/camera`) | C1: finish the work in flight on the HAL's lens change and add the ratio ramp across a lens threshold (S25 Ultra row, rollback word) | C3's kernel half (why selector 3's map is refused); C2's scaler if both are done | `hal: camera 0 frame N from physical camera ...` under 150 ms after the zoom (zm116: 603 ms for the ultra-wide); the hub's `a gap of ...` lines gone or under 100 ms; `0 copies of the last frame handed out` |

The coordinator: run the proof boot as section E; ask the owner about B3 (Live Photo off by default) and D1 (the
free target); do not start another reserve or pool-bound change until the boot with A1-A3 is read.

Not in the three hours, in this order afterwards: A7 with D4 (iOS's pressure sees the GPU's memory), B5 (the single
HAL still), A5 (zero copy), B4 (hardware JPEG), D3 (batched maps).

## 6. What this review did not check

- No code was run. A1 and A2 are read from the working tree's diff and its `docs/gpu.md` section 5.5, not tested.
- A3's premise (an image of a surface outside the current frame holds nothing needed) is read from the pools' use,
  not from rt's code path by path; the helper must check render targets and `surface_copies_kept`.
- B1's risk (the stitcher waiting for a pair) is not read in the binary.
- C1's ramp is how Android camera apps drive a logical camera in general; Samsung's HAL on this phone is not proven
  to switch without a gap under it [G].
- zm116's `ioslog.txt` is empty (0 bytes); its figures are from `zm116-xnuhost.log`, the plug-in's lines from zm115.
