// OneiOS: the switches of the bridge on metal2vulkan-rt (userland/metal/rt, docs/switches.md), read once as the plug-in
// loads, before any device is made. Appended to the staged NativeAdrenoMetalPlugin.mm by userland/metal/build.sh `stage`
// with METAL_RUNTIME=rt only (the 624bab3 build has none of these).
//   boot-args-add=oneios-blur-render-pass=1  A/B: use QuartzCore render-pass blur in backboardd only.
//   boot-args-add=oneios-dont-care=1      Metal's DontCare stores as DONT_CARE (rt 0005 on, an A/B of the speed only: it
//                                         loses the draws before a split pass's split; the bridge reads
//                                         METAL2VULKAN_DONT_CARE_STORES=1). Without it they store, the default.
//   boot-args-add=oneios-queue-priority=0 no global queue priority (rt 0006 off; the plug-in's variable is
//                                         METAL2VULKAN_QUEUE_PRIORITY=default, which the bridge takes as none)
//   boot-args-add=oneios-ycbcr-share=1    the textures over one two-plane YCbCr surface share one converted image (rt 0049;
//                                         METAL2VULKAN_YCBCR_SHARE=1). Without it each makes its own, as before. The
//                                         galaxy-s25-ultra host row adds it; off on every other device.
//   boot-args-add=oneios-ycbcr-narrow=1   a code format's two-plane image (RGB8_420_2P, RGB10_420_2P, ...) in RGBA8Unorm
//                                         or RGB10A2Unorm, half the bytes, every code exact (rt 0049;
//                                         METAL2VULKAN_YCBCR_NARROW=1). Without it RGBA16Float, as before. The
//                                         galaxy-s25-ultra host row adds it; off on every other device.
//   Both show on the "OneiOS rt switches:" line of each process (ycbcr_share= ycbcr_narrow=).
//   boot-args-add=oneios-shared-heap-textures=0  textures placed in a Shared MTLHeap refused again, nil to the caller (rt
//                                         0051 off, as before it; METAL2VULKAN_SHARED_HEAP_TEXTURES=0). Without it they
//                                         lie in the heap's Shared block, the default on every device (zm51: the camera's
//                                         photo pyramids). The line's shared_heap_textures=.
//   boot-args-add=oneios-camera-gpu-pool=1  cameracaptured's pool keeps what a lens switch's zoom makes and frees every
//                                         frame (rt 0052): a take longer than the unit rounds up to one of 8 classes between
//                                         two powers of two, so an idle long allocation serves the next frame's take of
//                                         another size (METAL2VULKAN_LONG_STEPS=8), kept idle 1 s (METAL2VULKAN_IDLE_MS=1000)
//                                         and up to 128 MiB a class (METAL2VULKAN_IDLE_MAX_MIB=128) where the default
//                                         client keeps 250 ms and 16 MiB. zm55: 125-361 host allocations made and freed a
//                                         10 s at 2.7-4.8 ms each, the preview at 1.5-6 fps for 4-6 s after each switch. The
//                                         galaxy-s25-ultra host row adds it; every other device and process as before. The
//                                         line's long_steps=.
//   boot-args-add=oneios-camera-surface-copies=1  cameracaptured decodes a two-plane camera surface into its texture's
//                                         image once per new picture, not at every submission that samples it (rt 0053,
//                                         METAL2VULKAN_SURFACE_COPIES_KEPT=1): the image is copied in again only after the
//                                         surface's IOSurface seed moved (the hub's write lock; the frontend announces it,
//                                         nmb_buffer_host_writes_done, and every surface whose seed never moved) or a GPU
//                                         write rt tracked, and an image is kept only for the bytes it last decoded (zm61's
//                                         stale pictures, fixed 2026-12-10). zm59/zm60: 1860-3970
//                                         decodes a 10 s (GT cp) for 9-30 pictures a second. The galaxy-s25-ultra host row
//                                         adds it; every other device and process as before. The line's
//                                         surface_copies_kept=.
//   boot-args-add=oneios-render-surface-copies=1  backboardd keeps its copies of the surfaces whose bytes stand still
//                                         (METAL2VULKAN_SURFACE_COPIES_KEPT=1 there, with
//                                         METAL2VULKAN_SURFACE_BYTES_COMPARED=1): a texture over a surface that Turnip
//                                         does not lay in place (GO pitch: rows not whole 64 bytes) is copied in again
//                                         only after the surface's bytes changed, by a mark of the bytes the frontend
//                                         takes at each commit for a surface of up to 256 KiB, and by rt 0053's seed
//                                         rule for a bigger one. zm124: GV dp 3073-3325 a 10 s in backboardd, about 8
//                                         a frame. An A/B word, on no host row; absent: as before. The line's
//                                         bytes_compared=.
//   boot-args-add=oneios-memoryless-shared=1  the memoryless textures of one descriptor share one image (a second one
//                                         only for a pass naming two of them; METAL2VULKAN_MEMORYLESS_SHARED=1; spike1:
//                                         backboardd 485 -> 965 MiB at app switches). Without it every memoryless texture
//                                         is a Private texture of its own, as before, on every device. The GL row counts
//                                         them.
//   boot-args-add=oneios-camera-plane-copies=0  with oneios-camera-surface-copies=1, the textures over one plane of a
//                                         surface (R8/RG8 of a '420f' camera surface, a BGRA one) and its extended-range
//                                         forms copy in at every submission again, as before rt 0054
//                                         (METAL2VULKAN_SURFACE_PLANES_KEPT=0); the two-plane ones stay decode-once. The
//                                         off switch of rt 0054's plane part (zm66: cp 3-4 times the new pictures). The
//                                         line's surface_planes_kept=.
//   boot-args-add=oneios-gpu-fence-waiter=1  every process waits for its GPU work on a thread of its own, one fence at a
//                                         time (rt 0054, METAL2VULKAN_FENCE_WAITER=1): rt's completion thread otherwise
//                                         waits on several timeline semaphores at once, which Turnip emulates and
//                                         answers by polling every pending fence with no sleep (zm66: cameracaptured at
//                                         170-280 % CPU, backboardd 87-162 %, 12-18 thousand Mach calls a second; the GV
//                                         row's wm). The galaxy-s25-ultra host row adds it; every other device as
//                                         before. The line's fence_waiter=.
//   boot-args-add=oneios-gpu-observer-threads=512  every process: a compute state whose kernel observes its
//                                         threadgroups (threadgroup memory, a barrier) answers at most 512 as its
//                                         maxTotalThreadsPerThreadgroup (rt 0055, METAL2VULKAN_OBSERVER_THREADS_CAP=512).
//                                         Turnip reports 1024 threads a workgroup, and its compiler cannot run a
//                                         barrier shader of deep branches past 512 on the Adreno 830 (zm70: it ended
//                                         cameracaptured in the photo fusion; ir3-cs-barrier-waves-refuse.patch now
//                                         fails that pipeline). A dispatch that asks more is taken as before. No
//                                         host row adds it (2026-12-11): zm72 booted it and CMCapture's photo setup
//                                         asserted on it (_constrainedRegDownsample2D needs 32x32); the refused
//                                         kernels were ir3's inflated wave-pair branch stack, which
//                                         ir3-wave-uniform-branches.patch fixes. An A/B switch only. The line's
//                                         observer_threads=.
//   boot-args-add=oneios-heap-lazy=1      every process: an MTLHeap takes its memory at its first placement, not at its
//                                         making, and gives it back once nothing has been placed in it for the idle
//                                         trim's 2 s (at once under memory pressure); the bridge's
//                                         METAL2VULKAN_LAZY_HEAPS=1. Without it a heap takes its whole size at its making
//                                         and keeps it to its release, as before. zm113/zm115: cameracaptured made a
//                                         288 MiB heap at the camera's start or its first lens switch (a 384 MiB one
//                                         later) with nothing placed in it at any sample (GH heap 44/305M used 4M top
//                                         288/0), wired while the guest had 1 MiB free. The galaxy-s25-ultra host row
//                                         adds it; off on every other device. Rollback: oneios-heap-lazy=0 in the
//                                         session's boot-args-add. The line's lazy_heaps=; the GH row's heap bytes then
//                                         count only the heaps that hold memory (top still names the biggest by size).
//   boot-args-add=oneios-surface-in-place=1  every process: a texture over one plane of an IOSurface or over a no-copy
//                                         buffer (a host memory import) lies in place where Turnip's linear image takes
//                                         its rows (64-byte row steps, a 64-byte aligned first texel), with no image
//                                         of its own and no copy in or back at each submission (rt 0057,
//                                         METAL2VULKAN_HOST_IN_PLACE=1). A render target stays a copy, written back
//                                         once its pass ended; oneios-surface-in-place=2 lays those in place too
//                                         (only where their rows are whole blocks of 4), an A/B: the pass then draws
//                                         into the surface's bytes as it runs.
//                                         Without it every such texture is an image of its own and a copy, as before
//                                         (zm113: 72 MiB of them in cameracaptured, up to 216 MiB in backboardd beside
//                                         the surfaces). Two-plane (YCbCr) textures stay converted images. The
//                                         galaxy-s25-ultra host row adds it; off on every other device. Rollback:
//                                         oneios-surface-in-place=0 in the session's boot-args-add. The line's
//                                         host_in_place=; the GT row's over copies fall, and GH tex by the copies' bytes.
//   boot-args-add=oneios-ycbcr-narrow-converted=1  every process: an 8-bit two-plane format read converted
//                                         (YCBCR8_420_2P, what the render server makes of the camera's preview surfaces)
//                                         is held in RGB10A2Unorm, half the bytes of RGBA16Float (rt 0058,
//                                         METAL2VULKAN_YCBCR_NARROW_CONVERTED=1; zm115: backboardd 15 images of 21 MiB).
//                                         Its values, steps of 1/2048, round to the nearest of 1023 steps; 10-bit
//                                         formats and the _sRGB twins stay RGBA16Float. Without it RGBA16Float, as
//                                         before. The galaxy-s25-ultra host row adds it; rollback
//                                         oneios-ycbcr-narrow-converted=0. The line's ycbcr_narrow_converted=.
//   boot-args-add=oneios-pool-wakes=1     every process: the runtime's memory pool wakes its block-maker thread at a
//                                         take or a give-back of a block only where that leaves the thread something to
//                                         do (a reserve unit to make, an idle allocation due), not at each (rt 0059,
//                                         METAL2VULKAN_POOL_WAKES_DUE=1; zm118, the Camera's preview: backboardd 600
//                                         psynch_cvbroad, 1700 psynch_cvwait and 540 psynch_mutexwait traps a second).
//                                         The galaxy-s25-ultra host row adds it; rollback oneios-pool-wakes=0. The
//                                         line's pool_wakes=; the GP row's mk (the thread's passes) against its ev.
//   boot-args-add=oneios-clock-counter=1  every process: the runtime reads its host clock from the CPU's counter
//                                         (CNTVCT_EL0, placed on CLOCK_MONOTONIC by one reading of it a second), not by
//                                         a clock_gettime at each read (rt 0060, METAL2VULKAN_HOST_TIME_COUNTER=1; zm121,
//                                         the Camera's preview: 11.8 % of backboardd's CPU samples were under those
//                                         reads, about ten at each texture made, each a trap with the 24 MHz virtual
//                                         timebase). The same clock, so no time the runtime gives moves. The
//                                         galaxy-s25-ultra host row adds it; rollback oneios-clock-counter=0. The
//                                         line's clock_counter=; the GP row's ck calls/readings.
//   boot-args-add=oneios-surface-align=64  every process: the device answers 64 (not 16) to iosurfaceTextureAlignmentBytes,
//                                         iosurfaceReadOnlyTextureAlignmentBytes and minimumLinearTextureAlignmentFor-
//                                         PixelFormat: (128 and 256 for 8- and 16-byte texels): Turnip's rule for a linear
//                                         image of explicit rows (fd6_layout.c), so surfaces sized by those answers can be
//                                         laid in place (METAL2VULKAN_SURFACE_ROW_ALIGN=64, the bridge's device.rs; perf1:
//                                         backboardd copied 27,000 textures over surfaces a 10 s in an Instagram feed, the
//                                         GO pitch rows A8 labels and icons). An A/B on no host row (default off; whether
//                                         Core Animation sizes its surfaces by the answers is what it tests). The line's
//                                         surface_align=; the GV row's dp, the GO pitch rows, the GK row's co.
//   boot-args-add=oneios-ycbcr-ring=N     every process: only the N surfaces used last keep the converted RGBA image of
//                                         their two-plane textures (the bridge's texture.rs, METAL2VULKAN_YCBCR_RING=N,
//                                         1..=256); an older surface's image goes once the command buffers made until
//                                         then retired, and its textures make it again (and decode it) at their next
//                                         use, at the same index. The render server takes 3 of an N above 3, or
//                                         oneios-ycbcr-ring-server=M. Textures a view was made of keep their image.
//                                         Without it, or with 0, every texture keeps its image while the process holds
//                                         it, as before (zm115: cameracaptured 23-24 images, 265-385 MiB; backboardd
//                                         8-15, 169-324 MiB). The galaxy-s25-ultra host row adds oneios-ycbcr-ring=8;
//                                         rollback oneios-ycbcr-ring=0. The line's ycbcr_ring=; the GM row's cv near N
//                                         and the "GY ring pk rm tb" row.
//   boot-args-add=oneios-gpu-stat-kernels=NAME,PREFIX*  the GPU readback tool (rt 0056, the bridge's stat.rs; docs/gpu.md "The GPU
//                                         readback tool"): after each compute dispatch whose Metal function, or render pass
//                                         whose pipeline's fragment (else vertex) function, is listed (a trailing * is a
//                                         prefix), a 64x64 grid of what it reaches is copied and said once its command buffer
//                                         completes, one `gpu-stat:` line a texture or buffer (METAL2VULKAN_GPU_STAT_KERNELS).
//   boot-args-add=oneios-gpu-stat-labels=LABEL,PREFIX*  the same for every compute dispatch and render pass of the first
//                                         command buffer whose label is listed (METAL2VULKAN_GPU_STAT_LABELS);
//                                         oneios-gpu-stat-label-count=N the first N such command buffers (default 1).
//   boot-args-add=oneios-gpu-stat-max=N   at most N dispatches and passes read back a process (default 256);
//                                         oneios-gpu-stat-grid=N the grid's side (4..256, default 64);
//                                         oneios-gpu-stat-process=NAME only that process (default every process).
//                                         oneios-gpu-stat-from=NAME,PREFIX* from the first dispatch or pass of one of
//                                         these on, every one (METAL2VULKAN_GPU_STAT_FROM; alone it turns the tool on);
//                                         oneios-gpu-stat-trail=N at the first one read back, the names of up to N before
//                                         it (default 0, at most 200; METAL2VULKAN_GPU_STAT_TRAIL).
//                                         No word: off, and each command buffer, encoder and dispatch pays one load. A
//                                         debugging tool: take the words out after the boot that needs them. The line's gpu_stat=.
//   boot-args-add=oneios-sysmem=1         force Turnip system-memory rendering (TU_DEBUG=sysmem,nocb) as an A/B;
//                                         the default on 8-bit BGRA displays is TU_DEBUG=nocb (Turnip's autotuner
//                                         choosing GMEM or sysmem per pass with turnip-gmem-mutable-swap.patch,
//                                         avoiding sysmem's stale runs and garbled composited layers on Adreno 750;
//                                         sheng-tu-debug= still overrides).
//   boot-args-add=oneios-bb-block-mib=N   opt-in backboardd METAL2VULKAN_BLOCK_MIB (clamped 1..=64; unset by default;
//                                         /private/var/ngpu/debug/block-mib still wins).
//   boot-args-add=oneios-bb-reserve-ms=N  opt-in backboardd METAL2VULKAN_FREE_RESERVE_MS (>0; unset by default).
//   boot-args-add=oneios-bb-idle-ms=N     opt-in backboardd METAL2VULKAN_IDLE_MS (clamped 50..=60000; default 2000).
//   boot-args-add=oneios-bb-idle-max-mib=N opt-in backboardd METAL2VULKAN_IDLE_MAX_MIB (0..=2048; default 96;
//                                         512 with oneios-camera-gpu-pool=1 unless oneios-render-gpu-pool=0).
//   boot-args-add=oneios-render-gpu-pool=0  where the host row has oneios-camera-gpu-pool=1 (the galaxy-s25-ultra row),
//                                         backboardd keeps 512 MiB of idle blocks a class (not 96) and rounds its long
//                                         takes up to 8 classes (METAL2VULKAN_LONG_STEPS=8, rt 0052); this word turns
//                                         that off (zm127, video mode: 20-57 host blobs made and freed a 10 s at the
//                                         96 MiB cap). The line's idle_max_mib= and long_steps=.
//   boot-args-add=oneios-camera-queue-yield=1  cameracaptured's Metal queues that iOS lowered (setGPUPriority: 2 and up;
//                                         it asks 4 of a queue, zm153) and those whose expected GPU run is past 16 ms
//                                         keep one submission in flight between them, each command buffer a submission
//                                         of its own (rt 0062, METAL2VULKAN_QUEUE_YIELD_MS=16; =N for N ms, 2..=1000;
//                                         =lowered for the lowered queues alone; =0 or no word: as before). Opt-in, on no
//                                         host row (zm157, zm158: no gain). zm152/zm153: at each photograph the preview's
//                                         command buffers waited 261-306 ms behind the process's own photograph work on
//                                         its one GPU queue and the screen froze 270-455 ms. The line's queue_yield_ms=;
//                                         the GD row (CommandPoolRow.inc) counts what went and what was in flight.
//   boot-args-add=oneios-camera-gpu-depth=2  cameracaptured keeps at most 2 submissions of its Metal queues together in
//                                         flight on its one GPU queue, and a place that frees goes to the queue served
//                                         least, not the one that committed first (rt 0063,
//                                         METAL2VULKAN_IN_FLIGHT_MAX=2; =N for 1..=16; =0 or no word: each queue up to
//                                         three of its own, as before). Opt-in, on no host row (zm159). zm157: 12
//                                         queues, 41 submissions of a 10 s sent behind four or more ("GD ... 4:41"),
//                                         the preview 468 ms behind them at a photograph. The line's in_flight_max=;
//                                         the GB row (CommandPoolRow.inc) counts what the bound held.
//   boot-args-add=oneios-camera-gpu-fast-lane=1  cameracaptured sends its short submissions (a Metal queue's command
//                                         buffers known to run under 1 ms, whole, no event, fence, heap or Managed
//                                         copy, nothing of theirs in use by first-queue work in flight) to a second,
//                                         higher GPU queue and retires them as they complete; every other submission
//                                         goes to the first queue at once, nothing is held (rt 0060,
//                                         METAL2VULKAN_FAST_LANE=1 with TU_DARWIN_FAST_QUEUE=1, Turnip's fast queue).
//                                         Needs xnuhost's gpu-rings=2 (the host then offers two priorities): without
//                                         it Turnip gives one queue and the lane is off ("GX lane asked, not made").
//                                         Opt-in, on no host row. zm162/zm164: the preview's 300 submissions of
//                                         0.25 ms a 10 s wait 300-550 ms behind each photograph on the process's one
//                                         queue. The line's fast_lane=; the GX rows (CommandPoolRow.inc) count what
//                                         went where.
//   boot-args-add=oneios-bb-bo-cache-mb=N opt-in backboardd TU_DARWIN_BO_CACHE_MB (clamped 4..=128; small budget
//                                         clamp(N/6, 2..=16); default 48/12 when unset).
//   boot-args-add=oneios-native-fp16=1    every process: opt-in native 16-bit float lowering on profiles with
//                                         shaderFloat16 and without the full VK_KHR_shader_float_controls triplet
//                                         (rt 0070, ONEIOS_NATIVE_FP16=1). Off by default (0) so S24 Ultra and existing
//                                         behavior are unchanged. The line's native_fp16=.
#include <CoreFoundation/CoreFoundation.h>
#include <dlfcn.h>
#include <os/log.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>
#include <unistd.h>

namespace oneios_rt {

// Whether the kernel's boot-args hold `word` as a whole word.
static bool bootWord(const char *args, const char *word) {
    const size_t length = strlen(word);
    for (const char *at = strstr(args, word); at; at = strstr(at + 1, word)) {
        const char end = at[length];
        if ((at == args || at[-1] == ' ') && (end == 0 || end == ' ')) return true;
    }
    return false;
}

// Parses an unsigned decimal integer from a whole boot-arg word `<key><N>`.
static bool bootUInt(const char *args, const char *key, unsigned long *out) {
    const size_t length = strlen(key);
    for (const char *at = strstr(args, key); at; at = strstr(at + 1, key)) {
        if (at != args && at[-1] != ' ') continue;
        const char *val = at + length;
        if (*val < '0' || *val > '9') continue;
        char *end = nullptr;
        const unsigned long parsed = strtoul(val, &end, 10);
        if (end != val && (*end == 0 || *end == ' ')) {
            *out = parsed;
            return true;
        }
    }
    return false;
}

// The value of a whole boot-arg word `<key><value>` into `out` (at most `size` - 1 bytes); false where no such word.
static bool bootValue(const char *args, const char *key, char *out, size_t size) {
    const size_t length = strlen(key);
    for (const char *at = strstr(args, key); at; at = strstr(at + 1, key)) {
        if (at != args && at[-1] != ' ') continue;
        const char *val = at + length;
        size_t n = strcspn(val, " ");
        if (!n) continue;
        if (n >= size) n = size - 1;
        memcpy(out, val, n);
        out[n] = 0;
        return true;
    }
    return false;
}

// The GPU readback tool's lines (the bridge's stat.rs), one os_log line each.
extern "C" void nmb_gpu_stat_sink(void (*)(const char *)) __attribute__((weak));
static void gpuStatLine(const char *line) { os_log(OS_LOG_DEFAULT, "%{public}s", line); }

// The readback tool's boot words as METAL2VULKAN_GPU_STAT_* (none: the tool stays off); `oneios-gpu-stat-process=` keeps
// them to one process.
static void gpuStatSwitches(const char *args, const char *name) {
    char value[1024];
    // Always, in every process: the bridge's lasting lines go through it too (the first two-plane texture of each format
    // over each surface 4CC, stat.rs's two_plane_made); the readback tool itself says nothing without its words.
    if (nmb_gpu_stat_sink) nmb_gpu_stat_sink(gpuStatLine);
    if (bootValue(args, "oneios-gpu-stat-process=", value, sizeof value) && (!name || strcmp(name, value))) return;
    static const char *const words[][2] = {
        {"oneios-gpu-stat-kernels=", "METAL2VULKAN_GPU_STAT_KERNELS"}, {"oneios-gpu-stat-labels=", "METAL2VULKAN_GPU_STAT_LABELS"},
        {"oneios-gpu-stat-label-count=", "METAL2VULKAN_GPU_STAT_LABEL_COUNT"}, {"oneios-gpu-stat-max=", "METAL2VULKAN_GPU_STAT_MAX"},
        {"oneios-gpu-stat-grid=", "METAL2VULKAN_GPU_STAT_GRID"}, {"oneios-gpu-stat-from=", "METAL2VULKAN_GPU_STAT_FROM"},
        {"oneios-gpu-stat-trail=", "METAL2VULKAN_GPU_STAT_TRAIL"}};
    for (const auto &word : words)
        if (bootValue(args, word[0], value, sizeof value)) setenv(word[1], value, 0);
}

// Turn off every QuartzCore compression path that lays pixels out for Apple's GPU, which Turnip cannot decode (app icons
// drawn as horizontal stripes, sliced or blocky). NativeAdrenoMetalPlugin.mm holds CADeviceIsVirtualized at 0, so
// ___CADeviceUseCompression_block_invoke (iPhone18,2 24A446 cache 77BC8C63, out/ios27-cache: 0x1845406b4) answers
// "ChipID not in its no-compression table": on, unless the CFPreferences boolean CAEnableIOSurfaceCompression (CFString
// 0x1e90252e0, read with an exists flag) says false. The answer is taken once per process, so the preference is written
// here, as the plug-in loads, and not only in clientDevice() later; only when it does not already read false (no cfprefsd
// write per launch). CAEnableFramebufferCompression (CADeviceUseFramebufferCompression) matters in the render server only.
// The debug options are a second, separate gate: CAGetDebugOptionEnvVariableName is bounds-checked (NULL above option
// 292 in 24A446; 24B156 has 300 options, hooks/iPhone18,2-24B156.json) and CASetDebugOption stores a bool byte in
// _ca_debug_options, so every CA_DISABLE_* option whose name says COMPRESS or LOSSY is set by name (both builds have
// CA_DISABLE_LOSSY_TEXTURES, CA_DISABLE_COMPRESSED_CG_IMAGES and CA_DISABLE_FRAMEBUFFER_COMPRESSION), even when
// QuartzCore's init_debug read the environment before this plug-in loaded. An option set to 0 in the environment is left
// alone (an A/B). `names` gets the options set, without their CA_DISABLE_ prefix.
static bool prefIsFalse(CFStringRef key) {
    CFPropertyListRef value = CFPreferencesCopyAppValue(key, kCFPreferencesCurrentApplication);
    const bool isFalse = value && CFGetTypeID(value) == CFBooleanGetTypeID() && !CFBooleanGetValue((CFBooleanRef)value);
    if (value) CFRelease(value);
    return isFalse;
}
static void holdPrefFalse(CFStringRef key) {
    if (!prefIsFalse(key)) CFPreferencesSetAppValue(key, kCFBooleanFalse, kCFPreferencesCurrentApplication);
}
static bool compressionOption(const char *name) {
    return !strncmp(name, "CA_DISABLE_", 11) && (strstr(name, "COMPRESS") || strstr(name, "LOSSY"));
}
static unsigned disableAppleCompression(bool renderServer, char *names, size_t size) {
    names[0] = 0;
    holdPrefFalse(CFSTR("CAEnableIOSurfaceCompression"));
    if (renderServer) holdPrefFalse(CFSTR("CAEnableFramebufferCompression"));
    static const char *const known[] = {"CA_DISABLE_LOSSY_TEXTURES", "CA_DISABLE_COMPRESSED_CG_IMAGES",
                                        "CA_DISABLE_FRAMEBUFFER_COMPRESSION"};
    for (const char *name : known) setenv(name, "1", 0);
    auto nameFn = reinterpret_cast<const char *(*)(unsigned)>(dlsym(RTLD_DEFAULT, "CAGetDebugOptionEnvVariableName"));
    auto setOption = reinterpret_cast<void (*)(unsigned, bool)>(dlsym(RTLD_DEFAULT, "CASetDebugOption"));
    if (!nameFn || !setOption) {
        strlcpy(names, "(no CASetDebugOption)", size);
        return 0;
    }
    unsigned found = 0;
    for (unsigned option = 0; option < 1024; ++option) {
        const char *text = nameFn(option);
        if (!text || !compressionOption(text)) continue;
        const char *env = getenv(text);
        if (env && !strcmp(env, "0")) continue;
        setenv(text, "1", 0);
        setOption(option, true);
        if (found++) strlcat(names, ",", size);
        strlcat(names, text + 11, size);
    }
    return found;
}

// iDroid found that a full-screen emulated imageblock made compute blur expensive on Adreno.
// Select QuartzCore's alternate implementation, not a different resolution or a disabled effect.
static void useRenderPassBlur() {
    static const char key[] = "CA_DISABLE_COMPUTE_BLUR";
    // Honor an explicit environment choice. Also set the live option when QuartzCore has initialized early.
    if (setenv(key, "1", 0) != 0) return;
    const char *value = getenv(key);
    if (!value || strcmp(value, "1")) return;
    auto nameFn = reinterpret_cast<const char *(*)(unsigned)>(dlsym(RTLD_DEFAULT, "CAGetDebugOptionEnvVariableName"));
    auto setOption = reinterpret_cast<void (*)(unsigned, bool)>(dlsym(RTLD_DEFAULT, "CASetDebugOption"));
    if (nameFn && setOption) {
        for (unsigned option = 0; option < 1024; ++option) {
            const char *name = nameFn(option);
            if (name && !strcmp(name, key)) {
                setOption(option, true);
                os_log(OS_LOG_DEFAULT, "OneiOS rt: Core Animation render-pass blur option set");
                return;
            }
        }
    }
    os_log(OS_LOG_DEFAULT, "OneiOS rt: Core Animation render-pass blur requested in environment only");
}

__attribute__((constructor)) static void rtSwitches() {
    const char *name = getprogname();
    const bool renderServer = name && !strcmp(name, "backboardd");
    char compression[160];
    const unsigned disabled = disableAppleCompression(renderServer, compression, sizeof compression);
    char args[4096] = {}; // the kernel takes 4095 bytes of boot-args; the S25 Ultra's are past 1100 (zm50)
    size_t size = sizeof(args) - 1;
    const bool haveArgs = (sysctlbyname("kern.bootargs", args, &size, nullptr, 0) == 0);
    if (renderServer && haveArgs && bootWord(args, "oneios-blur-render-pass=1")) useRenderPassBlur();
    if (haveArgs && bootWord(args, "oneios-dont-care=1")) setenv("METAL2VULKAN_DONT_CARE_STORES", "1", 1);
    // The plug-in sets "high" later in the render server without overwriting: "default" set here first stays.
    if (haveArgs && bootWord(args, "oneios-queue-priority=0")) setenv("METAL2VULKAN_QUEUE_PRIORITY", "default", 1);
    // rt 0049's two-plane YCbCr images, opt-in (off: as before, one RGBA16Float image per texture): shared by the textures
    // over one surface, and a code format's in RGBA8/RGB10A2. The galaxy-s25-ultra host row adds both words
    // (runtime/bridges/hw/host_device.rs); no other device's default changes.
    if (haveArgs && bootWord(args, "oneios-ycbcr-share=1")) setenv("METAL2VULKAN_YCBCR_SHARE", "1", 1);
    if (haveArgs && bootWord(args, "oneios-ycbcr-narrow=1")) setenv("METAL2VULKAN_YCBCR_NARROW", "1", 1);
    // rt 0051's off switch: textures in a Shared heap refused again, as before it.
    if (haveArgs && bootWord(args, "oneios-shared-heap-textures=0")) setenv("METAL2VULKAN_SHARED_HEAP_TEXTURES", "0", 1);
    // On 8-bit BGRA displays, default to TU_DEBUG=nocb (no concurrent binning; Turnip's autotuner selects GMEM or
    // sysmem per pass with turnip-gmem-mutable-swap.patch, matching NativeAdrenoMetalPlugin.mm). Forcing sysmem,nocb
    // left stale runs and garbled composited layers on Adreno 750 once several apps had run; keep oneios-sysmem=1 as
    // an A/B override. overwrite=0 so sheng-tu-debug= and /private/var/ngpu/tu_debug still win.
    if (!haveArgs || !strstr(args, "sheng-tu-debug=")) {
        const bool wantSysmem = haveArgs && bootWord(args, "oneios-sysmem=1");
        setenv("TU_DEBUG", wantSysmem ? "sysmem,nocb" : "nocb", 0);
    }
    // Keep backboardd's active working set warm for 2 s (rt 0026 METAL2VULKAN_IDLE_MS=2000) while capping
    // surplus idle pool memory at 96 MiB (rt 0033 METAL2VULKAN_IDLE_MAX_MIB=96, preventing Batch 12's 35-37 idle
    // blocks / 550-580 MiB burst overhang from starving host MemAvailable) and its Turnip freed-BO cache at
    // 48 + 12 MiB; turnip-idle-bo-cache.patch still trims after 30 s idle. Clients keep 16 + 8 MiB BO cache
    // (NativeAdrenoMetalPlugin.mm) and bound both idle age and idle surplus bytes. overwrite=0 so explicit
    // overrides still win.
    if (renderServer) {
        unsigned long v = 0;
        if (haveArgs && bootUInt(args, "oneios-bb-block-mib=", &v)) {
            if (v < 1) v = 1;
            if (v > 64) v = 64;
            if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) {
                char buf[24];
                snprintf(buf, sizeof buf, "%lu", v);
                setenv("METAL2VULKAN_BLOCK_MIB", buf, 0);
            }
        }
        if (haveArgs && bootUInt(args, "oneios-bb-reserve-ms=", &v) && v > 0) {
            char buf[24];
            snprintf(buf, sizeof buf, "%lu", v);
            setenv("METAL2VULKAN_FREE_RESERVE_MS", buf, 0);
        }
        if (haveArgs && bootUInt(args, "oneios-bb-idle-ms=", &v) && v > 0) {
            if (v < 50) v = 50;
            if (v > 60000) v = 60000;
            char buf[24];
            snprintf(buf, sizeof buf, "%lu", v);
            setenv("METAL2VULKAN_IDLE_MS", buf, 0);
        } else {
            setenv("METAL2VULKAN_IDLE_MS", "2000", 0);
        }
        // The S25 Ultra's render pool (2026-12-12, zm121/zm125/zm127): in the Camera's video mode backboardd made and
        // freed 20-57 long allocations a 10 s (GA al 38-57 fr 42-56, 850-1130 MiB made, each a host blob, mean 0.7-1.9 ms
        // and up to 14 ms on the host, `gpu: 10 s host ... blobs made`), while its kept empty blocks stood at the 96 MiB
        // cap (GM e 6/90M-8/114M; 2/32M in photo mode): the cap freed the oldest idle block at once and the next frame's
        // pass made it again. Where the host row's GPU pool word is on (oneios-camera-gpu-pool=1, the galaxy-s25-ultra
        // row; iOS may take any RAM there), backboardd keeps up to 512 MiB idle a class, still 2 s at most, and its long
        // takes round up to 8 classes (rt 0052, as cameracaptured's) so a block of a near size serves the next take.
        // Off: oneios-render-gpu-pool=0 (96 MiB, exact lengths, as before). oneios-bb-idle-max-mib=N still wins.
        const bool renderPool = haveArgs && bootWord(args, "oneios-camera-gpu-pool=1") &&
                                !bootWord(args, "oneios-render-gpu-pool=0");
        if (renderPool) setenv("METAL2VULKAN_LONG_STEPS", "8", 0);
        if (haveArgs && bootUInt(args, "oneios-bb-idle-max-mib=", &v)) {
            if (v > 2048) v = 2048;
            char buf[24];
            snprintf(buf, sizeof buf, "%lu", v);
            setenv("METAL2VULKAN_IDLE_MAX_MIB", buf, 0);
        } else {
            setenv("METAL2VULKAN_IDLE_MAX_MIB", renderPool ? "512" : "96", 0);
        }
        if (haveArgs && bootUInt(args, "oneios-bb-bo-cache-mb=", &v)) {
            if (v < 4) v = 4;
            if (v > 128) v = 128;
            unsigned long small = v / 6;
            if (small < 2) small = 2;
            if (small > 16) small = 16;
            char buf[24], smallBuf[24];
            snprintf(buf, sizeof buf, "%lu", v);
            snprintf(smallBuf, sizeof smallBuf, "%lu", small);
            setenv("TU_DARWIN_BO_CACHE_MB", buf, 0);
            setenv("TU_DARWIN_BO_CACHE_SMALL_MB", smallBuf, 0);
        } else {
            setenv("TU_DARWIN_BO_CACHE_MB", "48", 0);
            setenv("TU_DARWIN_BO_CACHE_SMALL_MB", "12", 0);
        }
    } else if (name && !strcmp(name, "SpringBoard")) {
        // SpringBoard stays resident and draws on every gesture, notification, and transition: 8 MiB units and a
        // 15 s idle reserve + surplus idle age (capped at 32 MiB idle) keep interactive pauses from freeing and
        // re-allocating Private/Shared/Staging udmabufs while still releasing idle blocks on a still screen.
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "8", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "15000", 0);
        setenv("METAL2VULKAN_IDLE_MS", "15000", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "32", 0);
    } else if (name && !strcmp(name, "iconservicesagent")) {
        // iconservicesagent has a tight 15 MiB InactiveHard jetsam limit and renders icons in short bursts before
        // going inactive: holding 5 s pool reserves/surplus blocks or a 16+8 MiB Turnip freed-BO cache triggered
        // JETSAM_REASON_MEMORY_PERPROCESSLIMIT kills (93.5 MiB / 27.0 MiB in Batch 6). Keep 2 MiB blocks, fast
        // reserve/surplus eviction (300 ms / 100 ms / 4 MiB idle cap), and a 4+2 MiB Turnip BO cache so it returns
        // below 15 MiB immediately after icon generation.
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "2", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "300", 0);
        setenv("METAL2VULKAN_IDLE_MS", "100", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "4", 0);
        setenv("TU_DARWIN_BO_CACHE_MB", "4", 0);
        setenv("TU_DARWIN_BO_CACHE_SMALL_MB", "2", 0);
    } else if (name && !strncmp(name, "WidgetRenderer", 14)) {
        // WidgetRenderer extensions re-render live widgets across Home Screen swipes: 4 MiB blocks, 5 s
        // reserve/surplus idle age, and a 16 MiB idle cap avoid 250 ms udmabuf churn during animations without
        // letting idle widgets hold 56 MiB spikes (Batch 12) or affecting jetsam-capped system daemons.
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "4", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "5000", 0);
        setenv("METAL2VULKAN_IDLE_MS", "5000", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "16", 0);
    } else if (name && strstr(name, "WebKit.GPU")) {
        // WebKit.GPU renders web tiles, canvases, and WebGL targets whose allocations cluster in 4-16 MiB (Batch 12
        // showed 145-187 blobs/10s @ 2.3-3.7 ms when block_mib=4 forced every >4 MiB tile into exact-size long
        // allocations). Boot 13 (YouTube Music) still showed 19 blobs in 16-32 MiB and 68-89 blobs made/gone per 10 s
        // (5.7-5.9 ms mean) when Turnip's default 16+8 MiB client BO cache (`tuc 16M`) could not cache >16 MiB long
        // allocations or >1 16 MiB pool block across 1-2 s pauses. Keep 16 MiB pooled units and a 48 MiB surplus idle
        // cap, widen reserve/surplus idle age to 5 s / 3 s, and raise Turnip's BO cache to 32+8 MiB (still reclaimed
        // after 30 s idle by `tu_darwin_bo_cache_trim_idle`).
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "16", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "5000", 0);
        setenv("METAL2VULKAN_IDLE_MS", "3000", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "48", 0);
        setenv("TU_DARWIN_BO_CACHE_MB", "32", 0);
        setenv("TU_DARWIN_BO_CACHE_SMALL_MB", "8", 0);
    } else if (name && !strcmp(name, "MobileSafari")) {
        // MobileSafari's UI process uses modest GPU memory (~14 MiB; heavy web/WebGL rendering runs in WebKit.GPU):
        // keep 4 MiB blocks, 2 s reserve/idle age, and a 16 MiB idle cap.
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "4", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "2000", 0);
        setenv("METAL2VULKAN_IDLE_MS", "2000", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "16", 0);
    } else if (name && strstr(name, "Poster")) {
        // Wallpaper gallery and Lock Screen poster processes (PosterBoard, MercuryPosterExtension, WeatherPoster,
        // AegirPoster, CollectionsPoster, etc.) run 6-9 concurrent Metal clients during gallery browsing under
        // 130-150 MiB per-process jetsam limits. In boot11, holding the generic 1 s reserve / 16 MiB per-class idle
        // cap + 16+8 MiB Turnip freed-BO cache across concurrent posters drove host GPU blobs from 1,314 -> 2,583 MiB
        // (1,834 MiB wired IOKIT, 124 MiB free RAM, 208 jetsam kills, 176% kernel_task, and 0x8BADF00D watchdog kills
        // on AegirPoster and WeatherPoster). Keep 4 MiB blocks, tighter reserve/surplus eviction (500 ms / 200 ms /
        // 4 MiB idle cap), and an 8+4 MiB Turnip BO cache so finished gallery previews return wired RAM promptly.
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "4", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "500", 0);
        setenv("METAL2VULKAN_IDLE_MS", "200", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "4", 0);
        setenv("TU_DARWIN_BO_CACHE_MB", "8", 0);
        setenv("TU_DARWIN_BO_CACHE_SMALL_MB", "4", 0);
    } else if (name && !strcmp(name, "cameracaptured") && haveArgs && bootWord(args, "oneios-camera-gpu-pool=1")) {
        // rt 0052 on the S25 Ultra's host row (oneios-camera-gpu-pool=1): the camera's preview stitcher and Core Image
        // intermediates change size every frame of a lens switch's zoom; with 4 MiB units each was a long allocation of
        // its own length, which serves only a take of that length, and freed at once past the default 16 MiB idle cap, so
        // every frame made its own (zm55: 125-361 host allocations made and freed a 10 s, 2.7-4.8 ms each, the preview at
        // 1.5-6 fps). Long takes round up to 8 classes between two powers of two (at most 12.5% longer), and a freed one
        // stays 1 s, up to 128 MiB a class, for the next frame's take of its class. The rest as the default client.
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "4", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "1000", 0);
        setenv("METAL2VULKAN_IDLE_MS", "1000", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "128", 0);
        setenv("METAL2VULKAN_LONG_STEPS", "8", 0);
    } else {
        // Default client/daemon pooled GPU memory (rt 0019 + 0026 + 0033): 4 MiB blocks, 1 s reserve age, default
        // 250 ms surplus idle age, and a 16 MiB idle cap so memory-capped background daemons (cameracaptured,
        // extensions) release idle GPU allocations promptly and stay below per-process jetsam limits; backboardd
        // keeps 16 MiB, 2 s idle / 96 MiB idle cap, and 48/12 MiB BO cache. overwrite=0, and
        // /private/var/ngpu/debug/block-mib (the plug-in's boundPooledBlocks(), which runs later with overwrite=0
        // too) still wins when present.
        if (access("/private/var/ngpu/debug/block-mib", R_OK) != 0) setenv("METAL2VULKAN_BLOCK_MIB", "4", 0);
        setenv("METAL2VULKAN_FREE_RESERVE_MS", "1000", 0);
        setenv("METAL2VULKAN_IDLE_MAX_MIB", "16", 0);
    }
    // The bridge's memoryless textures share an image per descriptor (texture.rs `Lanes`) only with oneios-memoryless-shared=1.
    if (haveArgs && bootWord(args, "oneios-memoryless-shared=1")) setenv("METAL2VULKAN_MEMORYLESS_SHARED", "1", 0);
    if (name && !strcmp(name, "cameracaptured") && haveArgs && bootWord(args, "oneios-camera-surface-copies=1")) {
        // rt 0053 on the S25 Ultra's host row: a camera surface decoded once per picture, kept while its bytes stay.
        setenv("METAL2VULKAN_SURFACE_COPIES_KEPT", "1", 0);
        // rt 0054: the plane and extended-range textures over the surface too, unless oneios-camera-plane-copies=0.
        if (bootWord(args, "oneios-camera-plane-copies=0")) setenv("METAL2VULKAN_SURFACE_PLANES_KEPT", "0", 0);
    }
    if (name && !strcmp(name, "backboardd") && haveArgs && bootWord(args, "oneios-render-surface-copies=1")) {
        // An A/B word, on no host row: the render server keeps its copies of the surfaces whose bytes stand still (rt
        // 0053 and 0054 as in cameracaptured, and the frontend compares the bytes of a surface of up to 256 KiB with
        // those of its last look before it announces it as written).
        setenv("METAL2VULKAN_SURFACE_COPIES_KEPT", "1", 0);
        setenv("METAL2VULKAN_SURFACE_BYTES_COMPARED", "1", 0);
    }
    if (haveArgs && bootWord(args, "oneios-gpu-fence-waiter=1")) {
        // rt 0054 on the S25 Ultra's host row: GPU completions waited for one fence at a time, never polled.
        setenv("METAL2VULKAN_FENCE_WAITER", "1", 0);
    }
    if (haveArgs && bootWord(args, "oneios-gpu-observer-threads=512")) {
        // rt 0055, an A/B switch on no host row: an observing kernel is told 512 threads a threadgroup.
        setenv("METAL2VULKAN_OBSERVER_THREADS_CAP", "512", 0);
    }
    if (haveArgs && bootWord(args, "oneios-heap-lazy=1")) {
        // The bridge's lazy heaps, on the S25 Ultra's host row: a heap's memory from its first placement to 2 s after
        // its last resource went (zm115: 288-384 MiB of empty heaps in cameracaptured).
        setenv("METAL2VULKAN_LAZY_HEAPS", "1", 0);
    }
    if (haveArgs && bootWord(args, "oneios-surface-in-place=2")) {
        // rt 0057 with render targets in place too, an A/B on no host row.
        setenv("METAL2VULKAN_HOST_IN_PLACE", "2", 0);
    } else if (haveArgs && bootWord(args, "oneios-surface-in-place=1")) {
        // rt 0057 on the S25 Ultra's host row: textures over host imports (IOSurface planes) in place, no copies.
        setenv("METAL2VULKAN_HOST_IN_PLACE", "1", 0);
    }
    if (haveArgs && bootWord(args, "oneios-ycbcr-narrow-converted=1")) {
        // rt 0058 on the S25 Ultra's host row: 8-bit converted two-plane images in RGB10A2Unorm, half the bytes.
        setenv("METAL2VULKAN_YCBCR_NARROW_CONVERTED", "1", 0);
    }
    if (haveArgs && bootWord(args, "oneios-pool-wakes=1")) {
        // rt 0059 on the S25 Ultra's host row: the pool's block-maker thread woken only where it has something to do.
        setenv("METAL2VULKAN_POOL_WAKES_DUE", "1", 0);
    }
    if (haveArgs && bootWord(args, "oneios-clock-counter=1")) {
        // rt 0060 on the S25 Ultra's host row: the runtime's host clock from the CPU's counter, no trap a read.
        setenv("METAL2VULKAN_HOST_TIME_COUNTER", "1", 0);
    }
    if (haveArgs && bootWord(args, "oneios-surface-align=64")) {
        // An A/B (2026-12-13, on no host row): the IOSurface and linear row alignment answers at Turnip's 64 bytes.
        setenv("METAL2VULKAN_SURFACE_ROW_ALIGN", "64", 0);
    }
    if (haveArgs && bootWord(args, "oneios-native-fp16=1")) {
        // rt 0070, opt-in (default 0): native 16-bit float lowering + half_hold on profiles with shaderFloat16
        // without the full VK_KHR_shader_float_controls triplet (Turnip on Adreno 830).
        setenv("ONEIOS_NATIVE_FP16", "1", 0);
    }
    char yield[16];
    if (name && !strcmp(name, "cameracaptured") && haveArgs &&
        bootValue(args, "oneios-camera-queue-yield=", yield, sizeof yield)) {
        // rt 0062, opt-in (1): the queues iOS lowered, and those whose GPU runs are past 16 ms, keep
        // one submission in flight, so the preview's command buffers wait behind one photograph job at most.
        const long ms = strtol(yield, nullptr, 10);
        if (!strcmp(yield, "lowered")) setenv("METAL2VULKAN_QUEUE_YIELD_MS", "0", 0);
        else if (ms == 1) setenv("METAL2VULKAN_QUEUE_YIELD_MS", "16", 0);
        else if (ms >= 2 && ms <= 1000) {
            snprintf(yield, sizeof yield, "%ld", ms);
            setenv("METAL2VULKAN_QUEUE_YIELD_MS", yield, 0);
        }
    }
    char depth[16];
    if (name && !strcmp(name, "cameracaptured") && haveArgs &&
        bootValue(args, "oneios-camera-gpu-depth=", depth, sizeof depth)) {
        // rt 0063 to 0065, opt-in (2): the process's submissions in flight bounded, the queue served least
        // first, so the preview's command buffers wait behind two of the photograph's jobs at most.
        const long count = strtol(depth, nullptr, 10);
        if (count >= 1 && count <= 16) {
            snprintf(depth, sizeof depth, "%ld", count);
            setenv("METAL2VULKAN_IN_FLIGHT_MAX", depth, 0);
        }
    }
    if (name && !strcmp(name, "cameracaptured") && haveArgs && bootWord(args, "oneios-camera-gpu-fast-lane=1")) {
        // rt 0060, opt-in: the short submissions on Turnip's fast queue (the host's second priority, gpu-rings=2),
        // retired as they complete, so the preview's command buffers do not wait behind the photograph's work.
        // Both or neither: without the runtime's lane the family's second queue would be its presenting queue.
        setenv("METAL2VULKAN_FAST_LANE", "1", 0);
        setenv("TU_DARWIN_FAST_QUEUE", "1", 0);
    }
    char ring[16];
    if (haveArgs && bootValue(args, "oneios-ycbcr-ring=", ring, sizeof ring)) {
        // The two-plane textures' ring, on the S25 Ultra's host row (8): the surfaces used last keep their converted
        // image. The render server shows one surface of a layer a frame: 3, or its own word's count.
        long count = strtol(ring, nullptr, 10);
        char server[16];
        if (renderServer) {
            if (count > 3) count = 3;
            if (bootValue(args, "oneios-ycbcr-ring-server=", server, sizeof server)) count = strtol(server, nullptr, 10);
        }
        if (count >= 1 && count <= 256) {
            snprintf(ring, sizeof ring, "%ld", count);
            setenv("METAL2VULKAN_YCBCR_RING", ring, 0);
        }
    }
    if (haveArgs) gpuStatSwitches(args, name);
    const char *tu = getenv("TU_DEBUG");
    const char *dc = getenv("METAL2VULKAN_DONT_CARE_STORES");
    const char *qp = getenv("METAL2VULKAN_QUEUE_PRIORITY");
    const char *block = getenv("METAL2VULKAN_BLOCK_MIB");
    const char *reserve = getenv("METAL2VULKAN_FREE_RESERVE_MS");
    const char *idle = getenv("METAL2VULKAN_IDLE_MS");
    const char *idleMax = getenv("METAL2VULKAN_IDLE_MAX_MIB");
    const char *share = getenv("METAL2VULKAN_YCBCR_SHARE");
    const char *narrow = getenv("METAL2VULKAN_YCBCR_NARROW");
    const char *sharedHeap = getenv("METAL2VULKAN_SHARED_HEAP_TEXTURES");
    const char *longSteps = getenv("METAL2VULKAN_LONG_STEPS");
    const char *kept = getenv("METAL2VULKAN_SURFACE_COPIES_KEPT");
    const char *bytesCompared = getenv("METAL2VULKAN_SURFACE_BYTES_COMPARED");
    const char *fence = getenv("METAL2VULKAN_FENCE_WAITER");
    const char *planes = getenv("METAL2VULKAN_SURFACE_PLANES_KEPT");
    const char *observer = getenv("METAL2VULKAN_OBSERVER_THREADS_CAP");
    const char *lazyHeaps = getenv("METAL2VULKAN_LAZY_HEAPS");
    const char *inPlace = getenv("METAL2VULKAN_HOST_IN_PLACE");
    const char *narrowConverted = getenv("METAL2VULKAN_YCBCR_NARROW_CONVERTED");
    const char *ringCount = getenv("METAL2VULKAN_YCBCR_RING");
    const char *poolWakes = getenv("METAL2VULKAN_POOL_WAKES_DUE");
    const char *clockCounter = getenv("METAL2VULKAN_HOST_TIME_COUNTER");
    const char *queueYield = getenv("METAL2VULKAN_QUEUE_YIELD_MS");
    const char *inFlightMax = getenv("METAL2VULKAN_IN_FLIGHT_MAX");
    const char *fastLane = getenv("METAL2VULKAN_FAST_LANE");
    const char *fastQueue = getenv("TU_DARWIN_FAST_QUEUE");
    const char *statKernels = getenv("METAL2VULKAN_GPU_STAT_KERNELS");
    const char *statLabels = getenv("METAL2VULKAN_GPU_STAT_LABELS");
    const char *nativeFp16 = getenv("ONEIOS_NATIVE_FP16");
    const char *surfaceAlign = getenv("METAL2VULKAN_SURFACE_ROW_ALIGN");
    os_log(OS_LOG_DEFAULT,
           "OneiOS rt switches: TU_DEBUG=%{public}s dont_care=%{public}s queue_priority=%{public}s block_mib=%{public}s "
           "free_reserve_ms=%{public}s idle_ms=%{public}s idle_max_mib=%{public}s ca_disable=%u(%{public}s) "
           "iosurface_compression=%{public}s bootargs=%d(%zu bytes) ycbcr_share=%{public}s ycbcr_narrow=%{public}s "
           "shared_heap_textures=%{public}s long_steps=%{public}s surface_copies_kept=%{public}s fence_waiter=%{public}s "
           "surface_planes_kept=%{public}s observer_threads=%{public}s gpu_stat=%{public}s|%{public}s "
           "lazy_heaps=%{public}s host_in_place=%{public}s ycbcr_narrow_converted=%{public}s ycbcr_ring=%{public}s "
           "pool_wakes=%{public}s clock_counter=%{public}s bytes_compared=%{public}s queue_yield_ms=%{public}s "
           "in_flight_max=%{public}s fast_lane=%{public}s|%{public}s native_fp16=%{public}s surface_align=%{public}s",
           tu ? tu : "(unset)", dc ? dc : "0", qp ? qp : "(default)", block ? block : "(default)",
           reserve ? reserve : "(default)", idle ? idle : "(default)", idleMax ? idleMax : "(default)",
           disabled, compression, prefIsFalse(CFSTR("CAEnableIOSurfaceCompression")) ? "off" : "on?", haveArgs ? 1 : 0,
           haveArgs ? size : (size_t) 0, share ? share : "0", narrow ? narrow : "0",
           sharedHeap && !strcmp(sharedHeap, "0") ? "0" : "1", longSteps ? longSteps : "0",
           kept && !strcmp(kept, "1") ? "1" : "0", fence && !strcmp(fence, "1") ? "1" : "0",
           kept && !strcmp(kept, "1") && !(planes && !strcmp(planes, "0")) ? "1" : "0", observer ? observer : "0",
           statKernels ? statKernels : "-", statLabels ? statLabels : "-",
           lazyHeaps && !strcmp(lazyHeaps, "1") ? "1" : "0", inPlace ? inPlace : "0",
           narrowConverted && !strcmp(narrowConverted, "1") ? "1" : "0", ringCount ? ringCount : "0",
           poolWakes && !strcmp(poolWakes, "1") ? "1" : "0", clockCounter && !strcmp(clockCounter, "1") ? "1" : "0",
           bytesCompared && !strcmp(bytesCompared, "1") ? "1" : "0",
           queueYield ? (!strcmp(queueYield, "0") ? "lowered" : queueYield) : "off", inFlightMax ? inFlightMax : "off",
           fastLane && !strcmp(fastLane, "1") ? "1" : "0", fastQueue && !strcmp(fastQueue, "1") ? "1" : "0",
           nativeFp16 && !strcmp(nativeFp16, "1") ? "1" : "0",
           surfaceAlign && !strcmp(surfaceAlign, "64") ? "64" : "16");
}

}  // namespace oneios_rt
