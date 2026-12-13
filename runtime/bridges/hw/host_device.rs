// SPDX-License-Identifier: MIT
//! The host phone and its defaults (C: hw/host_device.c, include/bridges/host_device.h): which known phone xnuhost
//! (and each bridge's ctl tool) runs on, and that phone's defaults (docs/hardware.md, "The host device";
//! docs/architecture.md, "The host device table"). One tree, many phones: the table here is the one place that says
//! what differs per phone, and it holds only settings that already exist as options (an xnuhost setting KEY=VALUE, or
//! an environment variable a bridge reads).
//!
//! Detection reads, once at the start and read only:
//!   the properties ro.product.model, ro.product.device, ro.board.platform, ro.soc.model, ro.soc.manufacturer
//!     (bionic's property area; or a getprop dump given as a file: tests, a PC replaying a phone)
//!   and as fallbacks /sys/devices/soc0/machine, /sys/devices/soc0/soc_id (logged only) and /proc/device-tree/compatible
//!     (under a root folder that tests replace)
//! and matches, in this order: a model prefix (ro.product.model), a codename (ro.product.device), the SoC (ro.soc.model,
//! then soc0's machine), the platform (ro.board.platform), the device tree's compatible list. The first entry that
//! matches wins. No match: no entry (today's defaults) and a line that says the phone is unknown and what was read.
//!
//! Precedence (xnuhost's config; the ctl tools likewise): an explicit setting (the command line, the image set's
//! xnuhost.conf, an environment variable that is set) > the entry's default > the built-in default.
//! Settings: xnuhost `host-device=auto|none|NAME` (auto: detect; none: no entry, today's defaults; NAME: that entry,
//! whatever the phone says), `host-props=FILE`, `host-root=DIR`; the ctl tools ONEIOS_HOST_DEVICE, ONEIOS_HOST_PROPS,
//! ONEIOS_HOST_ROOT.

use super::hw_backend::HwSettings;
use crate::log::truncate;
use std::io::{BufRead, BufReader};

/// PROP_VALUE_MAX: a property's value is at most 91 bytes.
pub const HOST_VALUE: usize = 92;

/// One known phone.
#[derive(Debug, PartialEq, Eq)]
pub struct HostDevice {
    /// the host-device= name: "galaxy-s24-ultra"
    pub name: &'static str,
    /// "Galaxy S24 Ultra (SM-S928, SM8650)"
    pub label: &'static str,
    /// ro.product.model prefixes ("SM-S928": SM-S928B, SM-S928U, ...)
    pub models: &'static [&'static str],
    /// ro.product.device codenames, whole ("e3q")
    pub devices: &'static [&'static str],
    /// ro.soc.model / soc0's machine, whole, any case ("SM8650")
    pub socs: &'static [&'static str],
    /// ro.board.platform, whole, any case ("pineapple")
    pub platforms: &'static [&'static str],
    /// xnuhost settings KEY=VALUE (only keys xnuhost's config merges as device defaults)
    pub config: &'static [&'static str],
    /// environment defaults NAME=VALUE for the bridges (a variable already set wins)
    pub env: &'static [&'static str],
    /// session-mode=takeover (the opt-in "Android takeover" session, docs/booter.md 2.9d) is allowed on this phone.
    /// false: xnuhost refuses that mode at its start (exit 2) and `xnuhost --host-info` says takeover=no, which the
    /// OneOS switch reads before it stops anything. The default session (session-mode=hosted) never reads this.
    pub takeover: bool,
}

/// What was read of the phone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostFacts {
    pub model: String,
    pub device: String,
    pub platform: String,
    pub soc_model: String,
    pub soc_manufacturer: String,
    /// /sys/devices/soc0/machine, "" when absent
    pub machine: String,
    /// /sys/devices/soc0/soc_id, "" when absent
    pub soc_id: String,
    /// /proc/device-tree/compatible, its entries joined by ',' ... first ones only
    pub compatible: String,
    /// a property source was there (bionic's area or the file)
    pub props: bool,
}

const NONE: &[&str] = &[];

// ---- the table ------------------------------------------------------------------------------------------------------
// The one place that says what differs per host phone. Rules (docs/hardware.md, "The host device"):
//   - an entry holds only settings that already exist as options: an xnuhost setting that the config merges as a device
//     default (gpu, panel-fallback, hz, width/height/scale (one frame), return-graceful-ms, astc, pen, encoder,
//     session-mode, ram-gpu-reserve, ram-tasks, ram-tasks-awake, ram-task-cost, ram-session-reserve, ram-fit-rbin, host-provider-swap-max,
//     hw-backend*), or
//     an environment variable a bridge reads;
//   - the home device (the S24 Ultra) defaults pen=auto, encoder=auto, session-mode=takeover, ONEIOS_CPU_FAST_FIRST=1,
//     and ONEIOS_CPU_PIN_CORE_CTL=1 (Boot11 A/B-proved 2026-12-06);
//   - takeover: true allows session-mode=takeover on S23/S24/S25/S26 Snapdragon Galaxy flagships (docs/booter.md 2.9d);
//     explicit session-mode=hosted still opts out cleanly, and non-matching/unknown/Treble/Exynos rows keep hosted;
//   - a value the docs mark unverified on that phone is not set (today's default is the conservative one) and is said
//     here. Marks as in docs/s25.md: [F] read from the source named, [I] inferred, [U] unknown until a phone shows it.
// Match strings: the model prefixes and codenames are the phone gates' (scripts/port/verify-host.sh, docs/a56-oneos-fork.md);
// a SoC or platform match alone means "this SoC's entry" (the S24 and S24+ on SM8650 get the S24 Ultra's: pen=auto finds no pen there).
static TABLE: [HostDevice; 14] = [
    // The home device. [F] SM-S928*, e3q, SM8650 (verify-host.sh, the OneOS fork's gate); platform pineapple [F] (the
    // stock device tree, qcom/pineapple-v2.dts, docs/hardware.md). Defaults: pen=auto, encoder=auto (below).
    // The model prefix takes every S24 Ultra model number (docs/hardware.md 7h, "The S24 Ultra's models"; the record
    // profiles/host-galaxy-s24-ultra-sm8650.toml): SM-S928B (the owner's phone [F]), SM-S928U and SM-S928U1 (US),
    // SM-S928W (Canada, CSC XAC), SM-S928N (Korea), SM-S9280 (China).
    // The SM-S928W runs the US carrier model's bootloader and vendor partition under its own firmware (S928USQU6EZIF,
    // ro.product.vendor.model=SM-S928U [F per the OneOS fork's public issue 128]): nothing here reads either, so it is
    // matched by its own ro.product.model. e3q and SM8650 on the U, U1, W, N and 0 [I] (one hardware family; only the B
    // has booted iOS). The Japanese ones (SC-52E, SCG26) are not SM-S928 and their codename is [U]: they
    // get this entry by their SoC (SM8650, the SoC's entry), which has no defaults either.
    // takeover: session-mode=takeover is allowed and default on S24 Ultra (docs/booter.md 2.9d; explicit
    // session-mode=hosted still overrides cleanly, and bench / --no-input runs stay hosted).
    // config (2026-11-28, updated 2026-12-11): full GPU/CPU ramping on usage while keeping thermals in check —
    // pen=auto, encoder=auto, session-mode=takeover, display-ack=send, gpu-level=hold + gpu-anim-hold-ms=1200
    // (ramps Adreno 750 to 1000 MHz during active frames/animations and releases back to the governor at idle,
    // Boot 15k/15l settled at 30.2 C case / 3.8-4.3 ms frames), cpu-ui-hold-ms=250 (uclamp-rule=work ramps vCPUs
    // up under load and to 0 at idle with full hardware clocks available), sensors-hz=20, ram-session-reserve=2048M,
    // thermal-cap-uclamp-max=640 + thermal-cap-dwell-ms=30000 (keeps case safeguard without holding 43% for 2 min),
    // and hosted 0115/0117/0122/0125/prox/baro + oneios-fault-around=8 (Boot 15k showed 5.1M TLB fills/30s with
    // fault-around=0). Confirmed SM-S928 Takeover DRM also enables gpu-kgsl-ui-rb=1 via
    // xnuhost's host layer. Explicit xnuhost.conf or CLI settings always win.
    // env (2026-12-06, Boot11 S24 Ultra A/B proof): ONEIOS_CPU_FAST_FIRST=1 + ONEIOS_CPU_PIN_CORE_CTL=1 dropped first
    // frame 79 s -> 44 s (-44%), host IRQ CPU 47-64% -> 12-25%, active scroll hit 45-49 fps (p50 10.5 ms), touch read
    // avg 48-86 us, Wi-Fi ring-full drops 4 -> 0. Explicit cpu-fast-first=0 / cpu-pin-core-ctl=0 or =0 env wins.
    HostDevice {
        name: "galaxy-s24-ultra",
        label: "Galaxy S24 Ultra (SM-S928, SM8650)",
        models: &["SM-S928"],
        devices: &["e3q"],
        socs: &["SM8650"],
        platforms: &["pineapple"],
        config: &[
            "pen=auto",
            "encoder=auto",
            "session-mode=takeover",
            "display-ack=send",
            "gpu-level=hold",
            "gpu-anim-hold-ms=1200",
            "cpu-ui-hold-ms=250",
            "sensors-hz=20",
            "ram-session-reserve=2048M",
            "thermal-cap-uclamp-max=640",
            "thermal-cap-dwell-ms=30000",
            "boot-args-add=oneios-cpufreq-classes=0x3c8 oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1 oneios-fault-around=8",
        ],
        env: &["ONEIOS_CPU_FAST_FIRST=1", "ONEIOS_CPU_PIN_CORE_CTL=1"],
        takeover: true,
    },
    // docs/s25.md "Galaxy S25 Ultra", profiles/host-galaxy-s25-ultra-sm8750.toml. [F] SM-S938, pa3q, SM8750, platform sun
    // (YumikoHayamato/OneiOS s25-ultra-sm8750: the fork's SM-S938B, One UI 9.0, sessions 1-7 on 2026-11-19).
    // panel-fallback=1440x3120@120 [F]: QHD+ nt37801 panel (the display helper's SurfaceFlinger report still wins).
    // pen=auto [F]: sec_e-pen digitizer (event12, read-only, never grabbed; same S Pen bridge as galaxy-s24-ultra).
    // encoder=auto [I] (2026-11-30, issue #109): enables virtio-media hardware H.264/HEVC/VP9/AV1 via Android MediaCodec
    // (as on galaxy-s24-ultra and galaxy-s25-plus; without it video falls back to CPU software decode).
    // boot-args-add [I]: side keys and power key as built-in Consumer Control buttons with haptics (same SM8750 S25
    // family as galaxy-s25 and galaxy-s25-plus).
    // ONEIOS_THERMAL_SOC_TRIPS=1, ONEIOS_THERMAL_SOC_SAMPLES=3 [F] (the same sessions): the kernel's first passive trip on
    // the SoC zones is 105 C and the hot one 125 C, so the S24's SoC rule (HEAVY 95 C, TRAPPING 105 C, one reading) put
    // iOS in TRAPPING (its "too hot" screen) at every throttle: 20 level changes in 8 minutes, 5 into TRAPPING, on single
    // junction spikes (68 -> 104 -> 68 C between polls). With the trips (115/120 C) and the lowest of 3 readings (15 s)
    // the SoC rule stayed under them in sessions 3-7; the levels came from the case, as on the S24. The SoC rule takes no
    // step (only the case and the cell do): this changes what iOS is told, not what xnuhost runs.
    // Not set: the backlight (panel0-backlight max 12750 [F], One UI's manual top not measured on this phone: the S26's
    // 2300 is not assumed).
    // DriftCore647/OneiOS-S25-Ultra (2c07baaf, SM-S938B sessions 1-19 on 2026-11-29..12-01, backported on metal2vulkan-rt):
    // - ONEIOS_CPU_FAST_FIRST=1 [F]: XNU fills P vCPUs from the lowest index, so placing P vCPUs fastest-first puts the
    //   busiest UI vCPUs on the 4.47 GHz Oryon prime cores instead of 3.53 GHz cores.
    // - ONEIOS_CPU_PIN_CORE_CTL=1 [F]: keeps 1:1 per-vCPU core pins even when Qualcomm core_ctl is present; widening to
    //   cluster masks pushed host IRQ time to 98% and slowed syscalls 3-8x on SM8750, whereas single-core pins held cleanly.
    // - ONEIOS_CPU_ALL_P=1 [F] (session 19): eight P vCPUs with no Oryon cores lent as fake E vCPUs, eliminating
    //   20,000-28,000/30 s E/P spill preemptions and 13,000-20,000/30 s pull-back IPIs across homogeneous Oryon cores.
    // - oneios-malloc-reclaim=backboardd,SpringBoard [F] (hosted 0117) and oneios-disable-jobs-add=... [F] (hosted 0125):
    //   deferred libmalloc reclamation for UI servers plus disabling non-applicable background jobs (mediaanalysisd,
    //   intelligenceflowd, PerfPowerServices). Camera stays enabled (metal2vulkan-rt, not legacy 624bab3), native 120 Hz
    //   panel-fallback, S Pen, and hardware encoder stay enabled.
    // - oneios-fault-around=8 [F] (hosted 0046+0050; DriftCore 2c07baaf, 2026-12-07): maps up to 8 adjacent resident pages
    //   on a fill. Kept on after an A/B (docs/booter.md 2.2 "What fits on the S25 Ultra"): zm94 without it (2026-12-11)
    //   had the unreclaimable slab peak 1120 MiB (zm92 with it: 1503) but the lowest MemAvailable only 853 MiB (782), so
    //   ram=auto stayed 5376 MiB, and the camera's 140 MiB of photograph buffers took 14.4 s to touch (3.7 s), the Live
    //   Photo's valve 514 ms after the still (206) and its movie 12.9 fps (21.0). Its cost, measured before the A/B: zm32-zm92 (60 sessions): each 30 s at
    //   the boot made 0.7-1.3 million demand maps and 1.3-2.9 million fault-around maps, about 5 per table fill; under 2 %
    //   of maps joined the one before (`perf: queue: N joined`), so each is one 16 KiB mmap of the RAM memfd, one VMA
    //   (vm_area_struct 200 B + vma_lock 64 B + maple nodes) in the task. The unreclaimable slab rose 414 -> 1300-1550 MiB
    //   in the first 90 s with page tables 46 -> 480-650 MiB, and the trim never gave the slab back (zm64: page tables
    //   539 -> 275 MiB, slab 1319 -> 1196). The fills it saved: with it 31-37 % of faults were table fills, without it
    //   (the S24 Ultra, 2026-11-12) about half, so about 1 in 5 of its maps was used [estimate], under 0046's own bar
    //   ("worth it only when most neighbours get used") and under the map's cost against a trap's (8-38 us a map,
    //   userland/camera/README.md). zm94 ran without it from a build of 3164b6c1 (the row without it). A session
    //   config's boot-args-add comes before the row's and a key it names is not added again (Config::finish,
    //   add_boot_args), so `phone conf set boot-args-add=oneios-fault-around=0` turns it off for one session.
    // - oneios-fault-around-shared=0 [I] (hosted 0136, 2026-12-11; not booted): fault-around leaves the shared region's
    //   (the dyld shared cache's) windows to demand fills and keeps its windows elsewhere, so the camera's photograph
    //   buffers keep their 3.7 s; each map it does not make is one VMA less in the task for the task's life. A kernel
    //   without 0136 ignores the word. `oneios-perf:   0136: fault-around maps in the shared region N, windows left
    //   there M` says what it left. Rollback: `phone conf set boot-args-add=oneios-fault-around-shared=1`.
    // - oneios-ycbcr-share=1 oneios-ycbcr-narrow=1 [I] (2026-12-10, rt patch 0049, userland/metal/rt/RtSwitches.inc): the
    //   textures over one two-plane YCbCr surface share one converted image, and a code format's image is RGBA8/RGB10A2
    //   (half the bytes). zm47/zm48: cameracaptured's converted images grew with the frames (cv 25/734M, 60/1375M) and
    //   jetsam killed the Camera. Off on every other row (each texture its own RGBA16Float image, as before); the
    //   "OneiOS rt switches:" line of each process says ycbcr_share= ycbcr_narrow=. Not booted yet.
    // - oneios-camera-gpu-pool=1 [I] (2026-12-10, rt patch 0052, userland/metal/rt/RtSwitches.inc): cameracaptured alone rounds a
    //   GPU allocation longer than its 4 MiB unit up to one of 8 classes between two powers of two and keeps a freed one 1 s,
    //   up to 128 MiB a class, so the next frame's intermediate of another size takes it. zm55: a lens switch's zoom made and
    //   freed 125-361 host allocations a 10 s (2.7-4.8 ms each) and the preview fell to 1.5-6 fps for 4-6 s. Off on every
    //   other row (each long allocation its take's length, 250 ms and 16 MiB idle, as before); the "OneiOS rt switches:" line
    //   says long_steps=8 in cameracaptured. Not booted yet.
    // - oneios-camera-surface-copies=1 [I] (2026-12-10, rt patch 0053, userland/metal/rt/RtSwitches.inc): cameracaptured
    //   alone decodes a two-plane camera surface into its texture's image once per new picture (the surface's IOSurface seed
    //   moved, or a GPU write rt tracked), not at every submission that samples it. zm59/zm60: GT cp 1860-3970 decodes a 10 s
    //   for 9-30 pictures a second, the preview at 3-6.5 fps. Off on every other row (each submission decodes, as before); the
    //   "OneiOS rt switches:" line says surface_copies_kept=1 in cameracaptured. zm61 booted the first version: stale
    //   pictures (nothing announced, a copy settling another import's texture); zm62 with =0 was right. Fixed 2026-12-10
    //   (frontend surfaceImport, rt OverCopy::same_source), not booted; rollback oneios-camera-surface-copies=0.
    //   2026-12-11 (rt patch 0054, zm66: GT cp still 3-4 times the new pictures): the textures over one plane of a surface
    //   (R8/RG8 of a '420f' camera surface, BGRA) keep their copy by the same rule, under the same word; their own off
    //   switch is oneios-camera-plane-copies=0 (surface_planes_kept= in the line). Not booted yet.
    // - oneios-gpu-fence-waiter=1 [I] (2026-12-11, rt patch 0054, userland/metal/rt/RtSwitches.inc): every process waits for
    //   its GPU work on a thread of its own, one fence at a time, a kernel wait. rt's completion thread otherwise waits on
    //   its progress and wake semaphores together, and Turnip's emulated timeline semaphores answer a wait on several by
    //   polling each with no sleep (Mesa's __vk_sync_wait_many): zm66 had cameracaptured at 172-345 % CPU and backboardd
    //   at 87-162 % with 120-208 thousand mach_msg2 traps a 30 s each, and 3-4 ms of waitUntilCompleted for command
    //   buffers of 0.35 ms on the GPU. Off on every other row (the wait on several, as before); the "OneiOS rt switches:"
    //   line says fence_waiter=1 in every process, and a busy client's GV row wm 0 with fw counting. Not booted yet;
    //   rollback oneios-gpu-fence-waiter=0.
    // - oneios-heap-lazy=1 [I] (2026-12-11, the rt bridge's heaps, userland/metal/rt/RtSwitches.inc): an MTLHeap takes its
    //   memory at its first placement and gives it back 2 s after its last resource went (at once under memory pressure).
    //   zm113/zm115: cameracaptured made a 288 MiB heap at the camera's start or its first lens switch and a 384 MiB one
    //   later, nothing placed in either at any 60 s sample (GH heap 44/305M used 4M top 288/0), wired while the guest had
    //   1 MiB free and the first tele switch dropped 276 frames. Off on every other row (a heap takes its size at its
    //   making, as before); the "OneiOS rt switches:" line says lazy_heaps=1, and the GH row's heap bytes fall under its
    //   top heap's size. Not booted yet; rollback oneios-heap-lazy=0.
    // - oneios-surface-in-place=1 [I] (2026-12-11, rt patch 0057, userland/metal/rt/RtSwitches.inc): a texture over an
    //   IOSurface's plane or a no-copy buffer lies in place where Turnip's linear image takes its rows, with no image of
    //   its own and no copy in or back at each submission; render targets and two-plane (YCbCr) textures stay as they
    //   were. zm113: 72 MiB of such copies in cameracaptured, up to 216 MiB in backboardd. Off on every other row; the
    //   line says host_in_place=1. Not booted yet; rollback oneios-surface-in-place=0 (=2: render targets too, an A/B).
    // - oneios-ycbcr-narrow-converted=1 [I] (2026-12-11, rt patch 0058, userland/metal/rt/RtSwitches.inc): an 8-bit
    //   two-plane format read converted (YCBCR8_420_2P, what backboardd makes of the camera's preview surfaces) is held in
    //   RGB10A2Unorm, half the bytes of RGBA16Float (zm115: backboardd 8-15 images of 21 MiB, 169-324 MiB). Off on every
    //   other row; the "OneiOS rt switches:" line says ycbcr_narrow_converted=1. Not booted yet; rollback
    //   oneios-ycbcr-narrow-converted=0.
    // - oneios-ycbcr-ring=8 [I] (2026-12-11, the rt bridge's texture.rs, userland/metal/rt/RtSwitches.inc): in every
    //   process only the 8 surfaces used last (3 in backboardd) keep the converted RGBA image of their two-plane textures;
    //   an older one's goes once the command buffers made until then retired and is made again, at the same index, at the
    //   texture's next use (zm115: cameracaptured 23-24 images, 265-385 MiB, each surface in a frame once a pool's cycle).
    //   Off on every other row; the line says ycbcr_ring=8 (3 in backboardd), the GM row's cv stays near it and the
    //   "GY ring pk rm tb" row counts. Not booted yet; rollback oneios-ycbcr-ring=0.
    // - oneios-pool-wakes=1 [I] (2026-12-11, rt patch 0059, userland/metal/rt/RtSwitches.inc): the GPU runtime's memory
    //   pool wakes its block-maker thread at a take or a give-back of a block only where that leaves the thread something
    //   to do, not at each (zm118, the Camera's preview: backboardd 600 psynch_cvbroad, 1700 psynch_cvwait and 540
    //   psynch_mutexwait traps a second, 130-175 % of a CPU). Off on every other row; the line says pool_wakes=1 and the
    //   "GP ev N mk N" row has the thread's passes (mk) far under the pool's events (ev). Not booted yet; rollback
    //   oneios-pool-wakes=0.
    // - oneios-clock-counter=1 [I] (2026-12-11, rt patch 0060, userland/metal/rt/RtSwitches.inc): the GPU runtime reads
    //   its host clock from the CPU's counter (CNTVCT_EL0, placed on CLOCK_MONOTONIC by one reading of it a second), not
    //   by a clock_gettime at each read: with the 24 MHz virtual timebase on this phone's 19.2 MHz counter every
    //   mach_absolute_time is trap -3 through the SIGSYS stub, and clock_gettime(CLOCK_MONOTONIC) reaches it through
    //   gettimeofday (zm121, the Camera's preview, a profile of backboardd's task process: 11.8 % of its CPU samples
    //   under the runtime's clock reads, about ten at each texture Core Animation made). Off on every other row; the
    //   line says clock_counter=1 and the GP row's "ck calls/readings" has about one reading a second. Not booted yet;
    //   rollback oneios-clock-counter=0.
    // - Not on this row (opt-in boot words, 2026-12-12): oneios-camera-queue-yield=1 (rt 0062; zm157/zm158: harmless,
    //   no gain), oneios-camera-gpu-depth=N (rt 0063/0064; zm159: photographs stopped after the first) and
    //   oneios-camera-gpu-fast-lane=1 (rt 0068, with gpu-rings=2 in the phone's config; not booted). docs/gpu.md.
    // - oneios-gpu-free-trim-mib=128 [I] (2026-12-12, rt patch 0073, the bridge's nmb_device_set_memory_tight, the
    //   frontend's idle timer; docs/gpu.md "The GPU pool under low free memory"): every Metal process reads the guest's
    //   free pages every 2 s; under 128 MiB its pool keeps a surplus idle block at most 250 ms and 32 MiB of them a class
    //   (backboardd's is 2 s and 512 MiB here), its empty slabs and idle heap blocks go at once; back at 256 MiB free
    //   after 10 s at least. zm188/zm189 with no camera running (an Instagram launch, Spotlight and widgets): the guest
    //   at 95-253 MiB free with pageout at 46-48k page_protect flushes a 30 s, while the system's pressure level stayed
    //   normal, so the pressure trim (WARN/CRITICAL) never ran (with the Camera: 1-90 MiB free). Off on every
    //   other row; an older plug-in or bridge ignores the word. `native-metal: guest free N MiB under 128 MiB
    //   (oneios-gpu-free-trim-mib): GPU pool tight ...` and `... back to its keep after S s tight` in iOS's log. Not
    //   booted; rollback `phone conf set boot-args-add=oneios-gpu-free-trim-mib=0`.
    // - oneios-camera-live-photo=0 [I] (2026-12-11, the owner: Live Photo may be off; userland/camera/OneiOSCamera.c
    //   "Live Photo off"): the capture plug-in makes the Photo format without IrisSupported, so no client enables Live
    //   Photo capture and cameracaptured builds no staging node: no software JPEG of every preview frame (150-250 % of
    //   a CPU in photo mode, zm115 and zm116), no JPEG lanes, copies or reserve, no movie pools at the first photograph.
    //   A photograph is a still; the Camera's LIVE button stays, without effect. On every other row Live Photo is as
    //   CMCapture's format says; an older plug-in ignores the word. `live photo: off (oneios-camera-live-photo=0): ...`
    //   in iOS's log. Not booted yet; rollback `phone conf set boot-args-add=oneios-camera-live-photo=1`.
    // - oneios-camera-lens-hold=1 [I] (2026-12-11, the owner: a lens switch as smooth as an iPhone's; zm120, zm121;
    //   userland/camera/README.md "The look of a lens switch"): going to a wider lens the capture plug-in holds the
    //   old picture at what iOS shows until the HAL's wider camera gives its first frame (no black around a shrunk
    //   picture), eases to it over 200 ms, and eases another camera's brightness and colour in over 700 ms. Off on
    //   every other row; an older plug-in ignores the word. `lens: oneios-camera-lens-hold=1: ...` in iOS's log. Not
    //   booted yet; rollback `phone conf set boot-args-add=oneios-camera-lens-hold=0`.
    // - oneios-camera-second=1 [I] (2026-12-12, the owner: two cameras at once; Telegram's round video message, iOS's
    //   AVCaptureMultiCamSession of the wide and the front camera, the HAL's concurrent pair { 1 0 }): the capture
    //   plug-in asks the host for the session's second camera (OC_CMD_START2), which a second camera helper runs with a
    //   ring of its own (ONEIOS_CAMERA_SECOND=1 in this row's env; runtime/bridges/camera/README.md "Two cameras at
    //   once"). Off on every other row. Not booted yet; rollback `phone conf set camera-second=0` (both words off).
    // - memorystatus_reaper_minimum_age_seconds=60 memorystatus_reaper_threshold_mb=1536 [I] (2026-12-11, XNU's own
    //   boot-args, kern_memorystatus.c): the long-idle reaper. Below the reaper threshold XNU kills the idle band's
    //   processes (band 0, relaunch probability low or unknown) that have been there longer than the minimum age:
    //   daemons that ran at the boot or once and went idle, never an app on screen or a process with work in hand. On
    //   this guest (5.4-5.8 GiB, XNU's "medium" class) the defaults are 240 s and 20 % of the RAM (1111 MiB), so a
    //   Camera opened in a session's first four minutes, which a switch always is, met no reapable process: zm110's
    //   four sweeps at 973-1302 MiB available killed 0, and the Camera's buffers came from compressing 1.0-1.1 GiB of
    //   those daemons' memory (380-446 MiB of compressor in RAM, kernel_task at 100-250 % of a CPU, 796 MiB compressed
    //   in the 3 s of the first tele switch, 19 MiB free at its lowest). 1536 starts the sweeps as the Camera opens
    //   (available 2591 -> 1505 MiB in its first 30 s at zm110) instead of at its deepest. The proof: the oneios-mem
    //   jetsam line says "reaper 1536 MiB", `ioslog health`'s jetsam row counts "long-idle exit", and the kernel's
    //   "reaper sweep ended, N processes killed, M MB freed". Not booted yet; rollback: boot-args-add=
    //   memorystatus_reaper_minimum_age_seconds=240 memorystatus_reaper_threshold_mb=1111 in the session config.
    // - oneios-gpu-observer-threads (rt 0055) is NOT on this row (2026-12-11): zm72 booted it at 512 and the photo
    //   engine refused its setup (Fig assert "_constrainedRegDownsample2D.maxTotalThreadsPerThreadgroup >= 32 * 32",
    //   -12786/-16808): CMCapture needs 1024-thread threadgroups. The switch stays, off by default, for A/B only.
    // - com.apple.biomed and com.apple.modelcatalogd added to oneios-disable-jobs-add (2026-12-08, the owner's decision;
    //   [F] emiliauh's SM-S938 logs: biomed at 86-99% of one CPU for a whole session). The line passes 1023 bytes with
    //   them, so it needs a kernel with hosted 0130 (4096 bytes); on an older kernel xnuhost drops these two labels first
    //   (config::fit_old_kernel) and logs them. Not booted yet.
    // Heat & scaling (2026-12-08, issue #121's SM-S938B v0.1.64..v0.1.66 logs):
    // - width=1179 height=2556 scale=3 artwork-subtype=2556 corner-radius=19 hz=60: v0.1.65/v0.1.66's 880x1912 @2x
    //   paired artwork-scale-factor=2 with artwork-device-subtype=2868 (a @3x iPhone Pro Max subtype), shrinking the
    //   status-bar Wi-Fi/battery icons beside an oversized clock (issue #121). 1179x2556 @3x (393x852 pt, iPhone Pro
    //   native @3x subtype 2556, same 9:19.5 aspect ratio as 1440x3120) fixes status-bar metrics (as proven on iOS 27
    //   Galaxy S26) while keeping 33% fewer pixels than QHD+ at 60 Hz (66% fewer pixels/s than 1440x3120@120).
    //   Users can opt into full 1440x3120 or 120 Hz in OneOS -> Switches -> Display (display-resolution=native,
    //   display-hz=120) without editing xnuhost.conf by hand.
    // - gpu-level=deadline (the built-in default; was the S24 Ultra's hold + gpu-anim-hold-ms=1200): Adreno 830 drew
    //   a frame in 1.2-1.5 ms at its top 1200 MHz, yet hold kept every frame there ("frames 879, at the top 879").
    // - ONEIOS_THERMAL_SKIN=39,42,44,46,47 and thermal-cap-uclamp-max=320: the step (SLEEPING) from a 47 C case
    //   instead of 50 C (iOS's TRAPPING stays at 46 C) and a lower ceiling: at 448 the step held the policies at a
    //   mean 2.7-3.0 GHz and the case still rose 50.2 -> 55.7 C in five minutes (v0.1.66 held at 47.0-49.1 C).
    // Camera (2026-12-10, docs/hardware.md 7 "The webcam key in audiomxd"; built and host-tested, not booted):
    // - camera-model=V54AP [I]: with the default (ONEIOSV54AP; OneiOSAP until 2026-12-10) AVFCapture's AVGestalt has
    //   no row for the phone, and the Camera app showed no rear cameras (wide, ultra-wide, tele) nor their features;
    //   V54AP gives every camera client V54's answers. VirtualAudio's webcam key is answered false in audiomxd by hosted
    //   0135's liboneios-avgestalt.dylib (xnuhost adds oneios-avgestalt-audio=1); a kernel without 0135 or an addon
    //   without the dylib takes the row's name back to the default (config::camera_model_audio), so the row never
    //   stops the sound. camera-model=ONEIOSV54AP in the session config is the rollback.
    HostDevice {
        name: "galaxy-s25-ultra",
        label: "Galaxy S25 Ultra (SM-S938, SM8750)",
        models: &["SM-S938"],
        devices: &["pa3q"],
        socs: &["SM8750"],
        platforms: &["sun"],
        config: &[
            "panel-fallback=1440x3120@120",
            "width=1179",
            "height=2556",
            "scale=3",
            "artwork-subtype=2556",
            "corner-radius=19",
            "hz=60",
            // oneios-nano-madvise=warning (hosted 0145, 2026-12-13, not booted): backboardd and SpringBoard (named by
            // oneios-malloc-reclaim, whose MallocNanoZone=1 engages nano) give empty nano blocks back on a memory pressure
            // notice instead of one madvise trap a block (perf4: backboardd 15-30k madvise in 30 s). Rollback:
            // `phone conf set boot-args-add=oneios-nano-madvise=immediate`.
            "boot-args-add=oneios-hid-buttons-builtin=1 oneios-button-haptics=1 oneios-malloc-reclaim=backboardd,SpringBoard oneios-nano-madvise=warning oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd,com.apple.PerfPowerServices,com.apple.biomed,com.apple.modelcatalogd oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1 oneios-fault-around=8 oneios-fault-around-shared=0 oneios-ycbcr-share=1 oneios-ycbcr-narrow=1 oneios-camera-gpu-pool=1 oneios-camera-surface-copies=1 oneios-gpu-fence-waiter=1 oneios-heap-lazy=1 oneios-surface-in-place=1 oneios-ycbcr-narrow-converted=1 oneios-ycbcr-ring=8 oneios-pool-wakes=1 oneios-clock-counter=1 oneios-gpu-free-trim-mib=128 oneios-camera-live-photo=0 oneios-camera-lens-hold=1 memorystatus_reaper_minimum_age_seconds=60 memorystatus_reaper_threshold_mb=1536 oneios-camera-second=1",
            "pen=auto",
            "encoder=auto",
            "session-mode=takeover",
            "display-ack=send",
            // display-strips=1 (2026-12-12, not booted): the display helper scans and copies each frame in 4 row strips and
            // copies sustained full-screen motion without its per-tile hashes (oneios-display xhd::pool, OPTION_STRIPS).
            // zm188/zm189: its copy on one thread is confirmed a mean 1.9 ms after the send (worst 10 s period 9.2), its
            // maximum under 15 ms in 170 of 174 periods: a shorter copy, not more frames. Rollback: display-strips=0 (the session config).
            "display-strips=1",
            // decoder-av1-seq=1 (2026-12-13, phone-booted): of the sequence headers before an AV1 frame only the last is fed
            // (the guest puts the av1C's first; Instagram's frames carry their own, which differs). Without it
            // c2.qti.av1 gave no picture and Instagram's AV1 fell back to dav1d (18 of 58, avg 513 ms); with it
            // "decoded ... AV1 1957 of 1957 fed; decode time avg 7.5 ms". Rollback: decoder-av1-seq=0 (the session config).
            "decoder-av1-seq=1",
            "gpu-level=deadline",
            "cpu-ui-hold-ms=250",
            // cpu-pin-escape-ms=8 (2026-12-12, not booted): this row keeps each vCPU and its iOS thread on one core
            // (cpu-pin with core_ctl), and zm130-zm133 had that pair not run for 131-307 ms a few times a minute under
            // the Camera while the host had idle cores (perf: down 232.9 ms and kick 232.8 ms in one period, up =
            // kick = 131.5 ms; the audio thread woken 219-306 ms late). The stall watch (xnuhost's stall.rs) moves a
            // vCPU whose runnable thread has waited 8 ms for its core to the other cores until 50 ms after the stall (500 ms at most), and says each
            // stall (stall: lines). Rollback: cpu-pin-escape-ms=0 (the lines stay, from 40 ms).
            "cpu-pin-escape-ms=8",
            // gpu-kgsl-ui-rb=1 (2026-12-12): the render server (backboardd) and the front app at KGSL priority 4,
            // a ringbuffer above every other iOS context (8). At each photograph zm149's screen froze about 0.3 s: the
            // still jobs of cameracaptured shared backboardd's ringbuffer (both 8), where KGSL runs a context's
            // submission to its end before the next ("gpu: 10 s fences over 100 ms: xnu:backboardd 6 (max 255 ms),
            // xnu:cameracaptured 19 (max 413 ms)"); a higher ringbuffer preempts a lower one. The UI ringbuffer is One
            // UI's, which this row's takeover (session-mode=takeover, takeover-stops=strip) leaves unused. Rollback:
            // gpu-kgsl-ui-rb=0 (the session config).
            // gpu-kgsl-ui-rb=2 since 2026-12-13 (scroll1, host-tested, not booted): the render server alone at 4, the front app
            // at 8 with the camera's work. perf2's Instagram scroll had the app's 36-111 ms command buffers in backboardd's
            // ringbuffer (both at 4): "fences over 100 ms: xnu:backboardd 6 (max 175 ms), xnu:Instagram 9 (max 180 ms)", frame
            // interval p95 58.7 max 180.6 ms; now the render server's frames preempt the app's work. Rollback: gpu-kgsl-ui-rb=1.
            "gpu-kgsl-ui-rb=2",
            "sensors-hz=20",
            // sensors-batch-ms=50 (2026-12-12, not booted): the hub sends the motion sensors' samples in one report a
            // 50 ms (our sensors-hz=20 period), not one a sample: zm130 read 94614 accelerometer and as many gyroscope
            // reports a minute under the Camera (1920 Hz physical, another client's rate), 93463 of them dropped. A hub
            // that refuses the period streams as before (the bridge asks again without it). Rollback: sensors-batch-ms=0.
            "sensors-batch-ms=50",
            // 2026-12-11: ram-fit-rbin is off again in this row (the key stays, opt-in). With it and 1664M, zm110's
            // start (MemAvailable 9462 MiB) fitted 5881 MiB, 7 under the 5888 step: the guest got 5632 and starved the
            // Camera inside iOS (57 MiB free at the first tele switch, 19 at its lowest, 796 MiB compressed in 3 s)
            // while the host's lowest stayed at 608 MiB. 2048M without it is zm105's and zm106's row (5888 MiB, the
            // host's lowest 504 and 623); at zm110's start it fits 5896. Rollback: ram-fit-rbin=1
            // ram-session-reserve=1664M in the session config.
            // 2026-12-12 (not booted): ram-session-reserve=1024M (was 2048M; the phone's session config had 1664M). Since
            // xhmap and the provider's restart the host has room to spare beside a 6144 MiB guest while the guest starves:
            // zm188/zm189 (1664M, 6144 MiB locked from MemAvailable 9436/9455) had the host's lowest at 1342/1296 MiB, at
            // the Camera's launch, with 0 MiB of iOS swapped and host swap-ins under 1 MB/s, while iOS had 1-130 MiB free
            // for minutes and compressed 1.6 GiB. The strip leaves little to take: Android's processes held 319-377 MiB
            // of anonymous memory at the start (94 of it xnuhost's, the rest HALs a session uses), the strip freed 126.
            // ram=auto stays the fit from MemAvailable at the start (after the strip): (A - 1024 - 256 - 850) / 1.07 =
            // 6656 MiB from zm188's 9436 (6912 needs 896M), the host's lowest about 750 MiB [estimate: 1296-1342 less
            // 512 more guest and its 7 %], over the 400-500 MiB the Camera sessions needed (docs/booter.md 2.2). Rollback:
            // ram-session-reserve=1664M (or 2048M) in the session config; a session config's value wins over the row's.
            "ram-session-reserve=1024M",
            // 2026-12-13 (perf5, not booted): Android before iOS. perf2's valve opened at 253 MiB during the Instagram story
            // camera and 115-147 MiB of iOS's RAM stayed swapped through the stress after it. Under 768 MiB xnuhost first
            // drops the caches (the dma-buf heaps' pools among them), compacts zram and pages out the other processes'
            // anonymous memory (xnuhost relief.rs, `memory: relief:`); the valve, the last resort, at the lock's floor of
            // 128 MiB (under it the kernel's OOM killer ends xnuhost first, oom_score_adj 500, and the watcher returns).
            // Rollback: ram-relief-below=0 and ram-unlock-below=256M in the session config.
            "ram-relief-below=768M",
            "ram-unlock-below=128M",
            "thermal-cap-uclamp-max=320",
            "thermal-cap-dwell-ms=120000",
        "clocks-top=oneui",
            "camera-model=V54AP",
            // 2026-12-10: Samsung's camera provider kept 11 GiB (swap) of the sessions' cameras: restarted at the start.
            // 2026-12-11: at every start after a camera session (zm88-zm97: it kept 647-1657 MiB of swap from the last
            // one, and the starts without a restart had 250-320 MiB less MemAvailable); after one, the 19 vendor.samsung processes held 17 MiB of swap in all.
            "host-provider-swap-max=64M",
            // 2026-12-11: oneios_xhmap, one VMA per iOS task for the guest RAM's maps instead of one per map (about
            // 950 MiB of VMA slab in a session; runtime/xhmap/README.md). xhmap=off in the session config is the rollback.
            "xhmap=auto",
            // 2026-12-11: the Android takeover's strip list (oneios_switch.sh TAKEOVER_STRIP; the owner: strip Android as far
            // as the camera, the display and the bridges allow). Off after zm100 and zm102 (the return's failsafe: Gate A
            // requires installd, which the list had; fixed in e53ef52b, USB kept whatever happens in a3dcc91a); back since
            // zm104 and zm105 returned in place with USB up. takeover-stops=default in the session config is the rollback.
            "takeover-stops=strip",
            // 2026-12-12 (not booted): the return asks iOS to save the Data store before the stop (docs/booter.md "The
            // return"): with hosted 0138 the kernel waits for logd (at most 2 s), syncs every writable mount and halts,
            // so the wait ends with `return: iOS shut down in N ms`; a kernel without 0138 runs to the 8 s deadline (0106:
            // logd's log saved). Before, the stop took iOS's last writes in guest memory with it. Rollback:
            // return-graceful-ms=0 in the session config.
            "return-graceful-ms=8000",
        ],
        env: &[
            "ONEIOS_THERMAL_SOC_TRIPS=1",
            "ONEIOS_THERMAL_SOC_SAMPLES=3",
            "ONEIOS_THERMAL_SKIN=39,42,44,46,47",
            "ONEIOS_CPU_FAST_FIRST=1",
            "ONEIOS_CPU_PIN_CORE_CTL=1",
            "ONEIOS_CPU_ALL_P=1",
            // 2026-12-10: 3840x2160 video and the 4:3 12 MP frames (camera-frame=1080p is the rollback)
            "ONEIOS_CAMERA_FRAME=max",
            // 2026-12-12 ([I] not booted): a second camera beside the stream, run by a second camera helper with its own ring
            // (OC_CMD_START2: the front camera beside the wide one, at most 1920x1440 at 30 fps, beside a stream of at most
            // 2560x1440 at 30 fps). Rollback: `phone conf set camera-second=0`.
            "ONEIOS_CAMERA_SECOND=1",
            // 2026-12-11: the camera provider's anonymous memory paged out 10 s after a close (onecamera::provider; it kept
            // 1.3-2.0 GiB after each Camera session, zm89-zm106). camera-provider-pageout=0 in the session config is the
            // rollback.
            "ONEIOS_CAMERA_PROVIDER_PAGEOUT=10",
            // 2026-12-12 (runtime-post23, not booted): the camera helper keeps the 3x out of the HAL's ratio (capped at 2.9x)
            // while the subject is nearer than its 0.40 m or the light would need more than ISO 3200 of it, the 5x (4.9x,
            // 0.80 m) the same (runtime-post25: the caps under the lenses' own 3x and 5x, as zm142's 3.2x with the
            // jump target still started the 3x); the capture plug-in crops the rest (zm141: parallax, blur and a darker picture at each cut
            // on a plant 0.27 m away, where Samsung's app keeps the wide). camera-lens-guard=0 is the rollback.
            "ONEIOS_CAMERA_LENS_GUARD=3x:2.9:0.40:3.8,5x:4.9:0.80:4.0",
        ],
        takeover: true,
    },
    // docs/s25.md: [F] SM-S931B, pa1q, SM8750. panel-fallback=1080x2340@120 [F] (xaxaapple/s25ver's device profile and
    // xnuhost.h: a 1080x2340 panel): only the mode assumed where the panel cannot be read (the display helper's report
    // still wins); without it such a session drew 1440x3120, 1.78 times the pixels, scaled down at every flush. Its
    // Bluetooth HAL (HIDL or AIDL) and bridge node names are [U], as for the S25 Ultra. The SoC rule as the S25 Ultra's
    // [I] (same SM8750): the thresholds come from this phone's own trips, read at the bridge's start and logged
    // ("thermal: the SoC rule: ... the kernel's trips: ..."), never under 95/105 C.
    // Issue #149 / initialfox PR #151: on SM-S931B, the deadline/shorter hold and unchanged One UI CPU ceilings
    // lowered heat at the same workload. Apply the early skin/CPU clamp to this row only; keep resolution,
    // vendor protections and the switch/return policy unchanged. GPU startup and the reset are not verified fixed.
    HostDevice {
        name: "galaxy-s25",
        label: "Galaxy S25 (SM-S931, SM8750)",
        models: &["SM-S931"],
        devices: &["pa1q"],
        socs: &["SM8750"],
        platforms: &["sun"],
        config: &[
            "panel-fallback=1080x2340@120",
            // The panel's rounded corners: 34 dp in the stock ROM's own framework overlay (102 px at @3x; NoNameBuilder/OneiOS 120df342).
            "corner-radius=34",
            // Side keys and power key as built-in Consumer Control buttons (NoNameBuilder/OneiOS 23b9b85f) + flagship thermal/efficiency defaults.
            "boot-args-add=oneios-hid-buttons-builtin=1 oneios-button-haptics=1 oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1",
            // Case temperature from the stock android.hardware.thermal HAL (SKIN), with files as fallback (NoNameBuilder/OneiOS 9bed1282).
            "hw-backend-thermal=treble",
            "hw-backend-fallback=1",
            "encoder=auto",
            "session-mode=takeover",
            "display-ack=send",
            "clocks-top=oneui",
            "gpu-level=deadline",
            "gpu-anim-hold-ms=400",
            "cpu-ui-hold-ms=100",
            "sensors-hz=20",
            "ram-session-reserve=2048M",
            "thermal-cap-uclamp-max=320",
            "thermal-cap-dwell-ms=60000",
        ],
        env: &[
            "ONEIOS_THERMAL_SOC_TRIPS=1",
            "ONEIOS_THERMAL_SOC_SAMPLES=3",
            "ONEIOS_THERMAL_SKIN=39,42,44,46,47",
            "ONEIOS_CPU_FAST_FIRST=1",
            "ONEIOS_CPU_PIN_CORE_CTL=1",
        ],
        takeover: true,
    },
    // docs/s25.md "Galaxy S25+", profiles/host-galaxy-s25-plus-sm8750.toml. [F] SM-S936B, pa2q, SM8750; platform sun [I]
    // (Clysmic590/OneIOS-s25plus: the fork's S25+ and the OneOS app's S_PLUS_8750 profile, SM-S936* + pa2q + SM8750;
    // runtime 0.1.34 to 0.1.45, 2026-11). Before this row an S25+ matched the S25 Ultra's by its SoC.
    // panel-fallback=1440x3120@120 [F]: the S25+'s panel is QHD+ 1440x3120 at up to 120 Hz (the fork's docs/s25-plus.md;
    // the display helper's SurfaceFlinger report still wins). Not the base S25's 1080x2340, which the fork's row
    // assumed: such a session would draw at 0.56 times the panel's pixels and be scaled up at every flush. It is the
    // built-in fallback's mode too, said here so that this phone keeps it.
    // boot-args-add [I]: the side keys and power key as built-in Consumer Control buttons with their haptic, as on the
    // base S25 (NoNameBuilder/OneiOS 23b9b85f; the fork's 0.1.34 config adds oneios-hid-buttons-builtin=1 for this
    // phone). encoder=auto [I] (2026-11-29, issue #100): enables virtio-media hardware H.264/HEVC/VP9/AV1 via Android
    // MediaCodec (without it, v0.1.53 logged `ONEIOS CODEC: 0 virtio-media device(s), 0 up` and decoded video in
    // software on CPU). The SoC rule as the S25 Ultra's [I] (same SM8750, the fork's sessions keep it): the thresholds
    // come from this phone's own trips, never under 95/105 C.
    // Not taken from the fork: its RAM share (ram-percent 56 and a headroom step), its memory reaper and vm_compressor
    // settings (iOS's RAM is never swapped, docs/booter.md), its skin/battery thermal thresholds (one phone's tuning,
    // unmeasured here), and its 1080x2340 fallback. Backlight top, corner radius, Bluetooth HAL and node names [U].
    HostDevice {
        name: "galaxy-s25-plus",
        label: "Galaxy S25+ (SM-S936, SM8750)",
        models: &["SM-S936"],
        devices: &["pa2q"],
        socs: &["SM8750"],
        platforms: &["sun"],
        config: &[
            "panel-fallback=1440x3120@120",
            "boot-args-add=oneios-hid-buttons-builtin=1 oneios-button-haptics=1 oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1",
            "hw-backend-haptics=treble",
            "hw-backend-fallback=1",
            "encoder=auto",
            "session-mode=takeover",
            "display-ack=send",
            "gpu-level=hold",
            "gpu-anim-hold-ms=1200",
            "cpu-ui-hold-ms=250",
            "sensors-hz=20",
            "ram-session-reserve=2048M",
            "thermal-cap-uclamp-max=448",
            "thermal-cap-dwell-ms=120000",
        ],
        env: &[
            "ONEIOS_THERMAL_SOC_TRIPS=1",
            "ONEIOS_THERMAL_SOC_SAMPLES=3",
            "ONEIOS_CPU_FAST_FIRST=1",
            "ONEIOS_CPU_PIN_CORE_CTL=1",
        ],
        takeover: true,
    },
    // docs/s26.md, profiles/host-galaxy-s26-ultra-sm8850.toml, the port-sm8850 commits. [F] SM-S948B, m3q, SM8850, platform
    // canoe (YMGPwcca/OneiOS: the fork's SM-S948B, S948BXXS4BZIG, measured 2026-11-16; port-sm8850-s26, 2026-11-23).
    // ONEIOS_BRIGHT_MAX=2300 [F]: the fork's phone with One UI in control, screen_brightness 255 (One UI's manual top)
    // wrote 2300 to panel0-backlight, whose max_brightness is 12750 (brightness's test_sm8850_manual_brightness_cap).
    // Without it the iOS slider's top writes 12750, 5.5 times One UI's manual top (HBM territory: heat and current).
    // 2300 is the conservative value, not a claim about the panel's maximum.
    // ONEIOS_AUDIO_PROBE_PREFILL=1 [F]: on the fork's SM-S948B an AU_PROBE speaker stream started underfilled took 480 of
    // 576 frames and never moved FramesRead or gave a timestamp; filled with silence before requestStart it ran
    // (YMGPwcca/OneiOS 7cf70ce7, 4dd7242c; the audio helper's probe_prefill). Only the probe's stream.
    // takeover: session-mode=takeover is allowed [F: the phone YMGPwcca's root-only Framework-takeover experiment ran on,
    // 2026-11-20..22, with the native touchscreen grabbed]. Not through this tree's switch yet. touch-exclusive itself is
    // not a default here: session-mode=takeover turns it on (xnuhost's config), session-mode=hosted keeps it off on every
    // phone. The native-touchscreen priority (xnuhost's input::accept_touch) and the cpu-hw-trip-* exclusion (thermal)
    // already apply on every phone.
    // hz=60 and clocks-top=oneui [F YMGPwcca/OneiOS integration/sm8850-upstream, deploy/sm8850-upstream/README.md,
    // SM-S948B S948BXXS4BZIG, 2026-12-07; not booted with this row]: the fork's physical sessions of upstream's runtime
    // run the guest at hz=60 (its session.conf) with One UI's CPU ceilings kept through the takeover (2ced4b8a).
    // Session 27060: guest ready, two 1440x3120 scanouts, and its thermal guard still returned at a 91.1 C CPU zone
    // (cpu-1-1-1) with the stock ceilings; at 80% of them the guest ran 155.4 s to a normal in-place return (13584);
    // Metal ran in 22370 (26.6-31.2 guest frames/s at 1440x3120 @3x). The hardware tops (clocks-top=hardware: the
    // switch lifts One UI's caps) would run this phone hotter than any session it has had. hz=120 or
    // clocks-top=hardware in xnuhost.conf take them back. The fork's 80% ceiling has no key here (clocks-top=oneui
    // keeps One UI's, never under 60% of the top).
    HostDevice {
        name: "galaxy-s26-ultra",
        label: "Galaxy S26 Ultra (SM-S948, SM8850)",
        models: &["SM-S948"],
        devices: &["m3q"],
        socs: &["SM8850"],
        platforms: &["canoe"],
        config: &[
            "encoder=auto",
            "session-mode=takeover",
            "display-ack=send",
            "gpu-level=deadline",
            "s26-gpu-refresh-budget=1",
            "s26-gpu-blob-prep=1",
            "gpu-anim-hold-ms=1200",
            "cpu-ui-hold-ms=250",
            "sensors-hz=20",
            "ram-session-reserve=2048M",
            "thermal-cap-uclamp-max=448",
            "thermal-cap-dwell-ms=120000",
            "hz=60",
            "clocks-top=oneui",
            "boot-args-add=oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1",
        ],
        env: &[
            "ONEIOS_BRIGHT_MAX=2300",
            "ONEIOS_AUDIO_PROBE_PREFILL=1",
            "ONEIOS_CPU_FAST_FIRST=1",
            "ONEIOS_CPU_PIN_CORE_CTL=1",
        ],
        takeover: true,
    },
    // Galaxy S26 (base model, Snapdragon 8 Elite Gen 5 / SM8850; burugou05-wq/OneiOS e85405f1 + community S26 tuning
    // 2026-12-07/08). [F] SC-51G (docomo SM-S942D) & SM-S942U1, m1q, SM8850, platform canoe, One UI 9.0 / Android 17
    // (6.12.69, 4 KiB pages), 1080x2340@120 Hz panel (mMaxLuminance 1275.0), Oryon 8 cores, Adreno 840 KGSL +
    // /dev/udmabuf, thermal passive 105-114 C / hot 125 C. Placed after galaxy-s26-ultra so bare SM8850/canoe without a
    // model or device keeps matching galaxy-s26-ultra.
    // Guest frame 1179x2556 @3x (artwork-subtype=2556, corner-radius=39, hz=120) scales cleanly onto the 1080x2340
    // physical panel so iOS 27 SpringBoard keeps the modern status bar instead of clipping the clock into the rounded
    // corner. hw-backend-haptics=treble avoids evdev FF EINVAL errors on the S26 actuator; cpu-pin=1, display-ack=send,
    // brightness-hold-off=1, memory-class=auto, task-trim-idle=20, wifi-cell-if-no-wifi=1, cell-iradio=1 lock 120 Hz
    // pacing, 12 GB memory management, and cellular fallback. Real SM-S942U1 v0.1.66 telemetry (2026-12-08) dropped
    // 120 Hz battery temp from 51.0 C to 43.5 C (2.3-5.1 ms mean GPU frame times, 0 fence timeouts, 0 dropped frames)
    // with gpu-level=deadline, gpu-anim-hold-ms=400, cpu-ui-hold-ms=100, thermal-cap-uclamp-max=320,
    // thermal-cap-dwell-ms=60000, oneios-fault-around=8, and 14 vetted background daemon trims. Keep clocks-top=hardware
    // (do NOT set clocks-top=oneui: One UI idles policy6 at cpufreq_max_limit=1747200 / 1.75 GHz on S26).
    HostDevice {
        name: "galaxy-s26",
        label: "Galaxy S26 (SM-S942 / SM-S941 / SC-51G, SM8850)",
        models: &["SM-S942", "SM-S941", "SC-51G", "SCG36"],
        devices: &["m1q"],
        socs: &["SM8850"],
        platforms: &["canoe"],
        config: &[
            "panel-fallback=1080x2340@120",
            "width=1179",
            "height=2556",
            "scale=3",
            "hz=120",
            "artwork-subtype=2556",
            "corner-radius=39",
            "encoder=auto",
            "session-mode=takeover",
            "display-ack=send",
            "cpu-pin=1",
            "brightness-hold-off=1",
            "memory-class=auto",
            "ram-session-reserve=2048M",
            "task-trim-idle=20",
            "hw-backend-haptics=treble",
            "wifi-cell-if-no-wifi=1",
            "cell-iradio=1",
            "gpu-level=deadline",
            "gpu-anim-hold-ms=400",
            "cpu-ui-hold-ms=100",
            "sensors-hz=20",
            "thermal-cap-uclamp-max=320",
            "thermal-cap-dwell-ms=60000",
            "boot-args-add=oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd,com.apple.biomed,com.apple.modelcatalogd,com.apple.analyticsd,com.apple.photoanalysisd,com.apple.suggestd,com.apple.siriknowledged,com.apple.spotlightknowledged,com.apple.spotlightknowledged.updater,com.apple.tipsd,com.apple.triald,com.apple.tailspind,com.apple.followupd,com.apple.gamed,com.apple.parsec-fbf oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1 oneios-fault-around=8",
        ],
        env: &[
            "ONEIOS_BRIGHT_MAX=2300",
            "ONEIOS_THERMAL_SOC_TRIPS=1",
            "ONEIOS_THERMAL_SOC_SAMPLES=3",
            "ONEIOS_CPU_FAST_FIRST=1",
            "ONEIOS_CPU_PIN_CORE_CTL=1",
        ],
        takeover: true,
    },
    // Galaxy S26 (base model, Exynos 2600 / s5e9965, m1s; burugou05-wq/OneiOS e85405f1). No KGSL on Exynos
    // (Xclipse 960 on amdgpu), so gpu=2d and FHD+ 1080x2340@120 panel fallback until an m1s unit is captured and verified.
    // Asymmetric prime/big Exynos cluster gets ONEIOS_CPU_FAST_FIRST=1 (no Qualcomm core_ctl on Exynos); takeover stays false.
    // Haptics default to the Treble IVibrator HAL (with evdev fallback) until native FF is verified on m1s.
    HostDevice {
        name: "galaxy-s26-exynos",
        label: "Galaxy S26 (SM-S942 / SM-S941, s5e9965)",
        models: &["SM-S942", "SM-S941"],
        devices: &["m1s"],
        socs: &["s5e9965"],
        platforms: &["s5e9965", "erd9965"],
        config: &["gpu=2d", "panel-fallback=1080x2340@120", "hw-backend-haptics=treble", "hw-backend-fallback=1"],
        env: &["ONEIOS_CPU_FAST_FIRST=1"],
        takeover: false,
    },
    // docs/a56.md, profiles/ios-*-a56.toml, docs/a56-oneos-fork.md. [F] SM-A566E, a56x, s5e8855 (the fork's gate:
    // ro.soc.model); platform s5e8855 [I]. gpu=auto (2026-11-24, docs/a56-gpu.md 2; gpu=2d before): no KGSL (Xclipse 540
    // on amdgpu, /dev/dri/renderD128), so xnuhost takes its amdgpu renderer (gpu3d_amdgpu.rs) only when the kernel's
    // gpuaddon carries the A56's Metal plug-in (OneiOSRadeonMetal) and the renderer's self-test passes at the start;
    // otherwise the session is 2D as before, with a "gpu: 2D only: ..." line saying which (its 8 MiB GPU pool then
    // unused). gpu=2d in the image's xnuhost.conf or on the command line keeps it 2D. panel-fallback=1080x2340@120 [F] (the fork's docs/a56-guide.md), as for the
    // S25. Touch, battery and thermal node names on the A56 are [U]: samsung stays.
    // 2026-11-24 (port/a56-full, the fork Musicalista/OneiOS-A56 to c83b9ca): the guest frame 720x1560 @2x at 60 Hz [F]
    // (c83b9ca, e8747cc: the same 360x780 points as 1080x2340 @3x, 2.25x fewer pixels for its CPU compositor; the display
    // helper scales it to the panel); return-graceful-ms=4000 [F] (e8747cc: kernel 0106 sends logd SIGTERM in that window,
    // so iOS's log reaches the Data store); astc=0 (2026-11-25): ASTC on was measured on an Adreno phone only (UniXNU-zizhan, docs/switches.md), the
    // A56 keeps its device tree as before; haptics on the AIDL vibrator HAL [I] (the A56 has no FF_PERIODIC/FF_SINE
    // evdev device: "haptics: off: no force-feedback device ..." in issue 73's log; the fork found none either), back to
    // the evdev search if the HAL is not registered (hw-backend-fallback=1: haptics is the row's only treble bridge).
    HostDevice {
        name: "galaxy-a56",
        label: "Galaxy A56 (SM-A566, Exynos 1580)",
        models: &["SM-A566"],
        devices: &["a56x"],
        socs: &["s5e8855"],
        platforms: &["s5e8855"],
        config: &[
            "gpu=auto",
            "panel-fallback=1080x2340@120",
            "width=720",
            "height=1560",
            "scale=2",
            "hz=60",
            "return-graceful-ms=4000",
            "astc=0",
            "hw-backend-haptics=treble",
            "hw-backend-fallback=1",
        ],
        env: NONE,
        takeover: false,
    },
    // Galaxy A55 5G (SM-A556, a55x, Exynos 1480), docs/a55.md, profiles/host-galaxy-a55-s5e8845.toml. [F] the phone's
    // own kernel (6.1.162-android14-11, read in a chroot on 2026-12-05): /sys/devices/soc0/machine "Samsung A55X MEA
    // OPEN board based on S5E8845", the device tree's compatible samsung,s5e8845; the OneOS profile's probe of
    // 2026-11-08 (SM-A556B, a55x, s5e8845, one 1080x2340 panel on port 131, density 450, backlight panel max 761,
    // sec_touchscreen, composer3). [F] the DRM facts: /dev/dri/renderD128 reports the amdgpu UAPI, version 3.42.0,
    // device 0x73a0, family 147 (AMDGPU_FAMILY_XCLIPSE), 2 CUs, 1 shader engine; /dev/udmabuf 64 MiB / 1024 runs.
    // The panel: the DRM connector's modes 1080x2340@120/60 [F]. No KGSL (Xclipse 530 on sgpu/amdgpu).
    // gpu=2d [I] (2026-12-05, the first path): the 3D renderer is the A56's Xclipse 540 (GFX11) plug-in, untested on
    // this older GFX10.3 part, so the first A55 boot composites on the CPU. gpu=auto (or the image's xnuhost.conf)
    // can try the renderer later, once a phone has run its self-test.
    // The guest frame 720x1560 @2x at 60 Hz [I]: the A56's (the same 360x780 points as 1080x2340 @3x, 2.25x fewer
    // pixels for the CPU compositor; the display helper scales it to the panel). return-graceful-ms=4000 [I] (the
    // same hosted kernel 0106 window as the A56's); astc=0 (as the A56: ASTC was measured on an Adreno phone only).
    // ios16-serial=ONEIOS16A55: iOS 16.5's About shows this phone's serial, not the A56's ONEIOS16A56 (the default;
    // made up either way, never an Apple serial).
    // ram-heap=1 [F] (2026-12-06): the phone's sgpu calls dma_buf->ops->get_flags on every PRIME import
    // (amdgpu_dma_buf.c:361), which a udmabuf lacks (oops at NULL-4, docs/a55.md); the guest's RAM is 4 MiB dma-bufs of
    // /dev/dma_heap/system instead, which have the op (4 MiB: measured 2026-12-08, a late chunk's page map 5.2 us
    // against 11.4 us at 16 MiB).
    // Haptics: sec_vibrator_inputff is an evdev force-feedback device [F], so the default evdev search stays and the
    // A56's treble haptics is not set. Touch, battery and thermal node names [U]: samsung stays. ARMv8.2 with no PAC
    // [F] (cpuinfo has no paca/pacg), so non-pac-emu=auto turns on.
    HostDevice {
        name: "galaxy-a55",
        label: "Galaxy A55 (SM-A556, Exynos 1480)",
        models: &["SM-A556"],
        devices: &["a55x"],
        socs: &["s5e8845"],
        platforms: &["s5e8845"],
        config: &[
            "gpu=2d",
            "panel-fallback=1080x2340@120",
            "width=720",
            "height=1560",
            "scale=2",
            "hz=60",
            "return-graceful-ms=4000",
            "astc=0",
            "ios16-serial=ONEIOS16A55",
            "ram-heap=1",
        ],
        env: NONE,
        takeover: false,
    },
    // Xiaomi Mi A3 (laurel_sprout, SM6125 / Snapdragon 665 / Trinket; docs/laurel-sprout.md,
    // profiles/host-xiaomi-mi-a3-sm6125.toml). [F] Mi A3, laurel_sprout, SM6125/Trinket, platform trinket
    // (akshaynexus/iOSPlus10 laurel-sprout b2ffcac): 4x Kryo 260 Gold (0x51AF8002) + 4x Kryo 260 Silver (0x51AF8014),
    // ARMv8.0 only (no PAC/LSE/RCpc), 6 GB RAM (MemTotal 5738336 kB), Adreno 610 v1 KGSL (0x06010000; downstream 4.14
    // LineageOS 24 kernel typically lacks /dev/udmabuf so gpu=auto falls back cleanly to 2D), 720x1560@60 AMOLED
    // (s6e8fco/r692a9, 320 dpi @2x, DCS backlight max 2047 -> ONEIOS_BRIGHT_MAX=2047), Goodix/FocalTech evdev touch,
    // legacy 4.14 HIDL vendor HALs. First non-Samsung Project Treble test device: hw-backend=treble with fallback=1.
    // RAM fit terms [F] (2026-11-30, live Mi A3 MemTotal 5590 MiB, 219 live tasks, page tables 116 MiB / 507 KiB/task,
    // kernel stacks 38 MiB, 2D-only without /dev/udmabuf): ram-gpu-reserve=0, ram-tasks=200, ram-tasks-awake=100,
    // ram-task-cost=2M, ram-session-reserve=512M so ram=auto locks fixed RAM with mlock and 0 swap (~2.75-3.0 GiB
    // standalone, ~1.5 GiB beside Android) while keeping RAM_UNLOCK_MIN + RAM_VALVE_MARGIN headroom.
    // ram-gpu-reserve=1024M [F] (2026-12-01): since the KGSL SVM 3D renderer (gpu3d_kgsl_svm.rs) the GPU's buffers are
    // host memory outside the guest (one 256 MiB SVM slice per client, USE_CPU_MAP), not udmabufs over the guest's RAM
    // as RAM_GPU_RESERVE assumes; with 0 the standalone session locked 3840 MiB and the host hit `kernel_panic,oom`
    // 243 s in, as the home screen's GPU buffers grew (the earlier `tz-xpu-uio` reset followed GPU page faults in
    // the same phase). 1 GiB leaves the guest about 2.75 GiB.
    // sensors-hz=25 [F] (2026-12-01, session of 2026-11-30 19:33): the BMI160's 50 Hz frames became 150 HID reports a
    // second (accelerometer, gyroscope, compass) that no client asked for (`SPU channel opens 0`); backboardd woke once
    // per report and held 60% of an A73 with the display on. 25 Hz halves that; rotation uses the guest's orientation,
    // computed per frame. (The kernel's CPU class mask for this phone, hosted 0115, is added in xnuhost's config.)
    HostDevice {
        name: "xiaomi-mi-a3",
        label: "Xiaomi Mi A3 (laurel_sprout, SM6125)",
        models: &["Mi A3"],
        devices: &["laurel_sprout"],
        socs: &["SM6125", "Trinket"],
        platforms: &["trinket"],
        config: &[
            "gpu=auto",
            "panel-fallback=720x1560@60",
            "width=720",
            "height=1560",
            "scale=2",
            "hz=60",
            "return-graceful-ms=4000",
            "astc=0",
            "hw-backend=treble",
            "hw-backend-fallback=1",
            "ram-gpu-reserve=1024M",
            "ram-tasks=200",
            "ram-tasks-awake=100",
            "ram-task-cost=2M",
            "ram-session-reserve=512M",
            "sensors-hz=25",
        ],
        env: &["ONEIOS_BRIGHT_MAX=2047"],
        takeover: false,
    },
    // Galaxy Z Flip6, docs/flip6.md, profiles/host-galaxy-flip6-sm8650.toml. [F] SM-F741*, b6q, SM8650,
    // platform pineapple (probe on the owner's SM-F741B, 2026-12-08: F741BXXU4EZJC, Android 17 One UI 9,
    // kernel 6.1.162-android14-11 — the same kernel build as the S24 Ultra's record; root KernelSU).
    // panel-fallback=1080x2640@120 [F]: the main panel (DRM DSI-1) is 1080x2640 command mode at
    // 120/96/60/48/30/24/10 Hz; the cover panel (DSI-2, 720x748@60) is not a target. GPU: Adreno 750 v2
    // (/dev/kgsl-3d0, /dev/udmabuf present, CONFIG_UDMABUF=y), the same drm2kgsl path as the S24 Ultra.
    // CPU: Cortex-X4 x1 / A720 x5 / A520 x2 (the SM8650 topology), hardware PAC, so `non-pac-emu` stays off.
    // Input [F]: sec_touchscreen (main), sec_touchscreen2 (cover), a "flip" lid switch; the touch bridge
    // must take the main panel's device — which one it picks is [U] until a phone run.
    // Not set (all [U]): session-mode=takeover (first port: hosted only, takeover: false), encoder,
    // a backlight cap (panel0-backlight max 12750 [F], no cap assumed), the thermal trips.
    HostDevice {
        name: "galaxy-flip6",
        label: "Galaxy Z Flip6 (SM-F741, SM8650)",
        models: &["SM-F741"],
        devices: &["b6q"],
        socs: &["SM8650"],
        platforms: &["pineapple"],
        config: &[
            "panel-fallback=1080x2640@120",
            "hw-backend-fallback=1",
            "sensors-hz=20",
            "ram-session-reserve=2048M",
        ],
        env: &["ONEIOS_CPU_FAST_FIRST=1", "ONEIOS_CPU_PIN_CORE_CTL=1"],
        takeover: false,
    },
    // Galaxy S23 (base), docs/s23.md, profiles/host-galaxy-s23-sm8550.toml. [F] SM-S911*, dm1q, SM8550, platform
    // kalama (OneiOS issue #111: SM-S911B, board kalama/SM8550, Android 17 One UI 9 S911BXXUAGZIF, kernel
    // 5.15.197-android13, root DirtyFrag). The S23 family's base (dm1q = S23, dm2q = S23+, dm3q = S23 Ultra; the
    // OneOS app's s-8550 profile is SM-S911/dm1q/SM8550, matching this row).
    // panel-fallback=1080x2340@120 [F]: the S23's panel is FHD+ 1080x2340 at up to 120 Hz (the issue reads modes
    // 120/96/60/48/40/32/30/24/20/10); only the mode assumed where the panel cannot be read (the display helper's
    // SurfaceFlinger report still wins). GPU: Adreno 740 v2 (/dev/kgsl-3d0, /dev/dri/card0+renderD128), the same
    // drm2kgsl/KGSL-SVM path as the S24 — no new host GPU model (gpu3d.rs reads the chip generically).
    // CPU: Cortex-X3 x1 / A715 x2 / A710 x2 / A510 x3, all Arm implementer 0x41, so the bridges' topology rule
    // makes the A510 cluster E and the rest P (no Oryon exception); ARMv9 with hardware PAC, so `non-pac-emu` stays
    // off. No per-device cpufreq class mask needed (a normal big.LITTLE).
    // Not set (all [U] until an S23 runs): the SoC thermal rule's trips (the SM8750s' 105/125 C are not assumed),
    // pen (the S23 has no S Pen), a backlight cap, the corner radius, encoder=auto's codec path, the Bluetooth
    // HAL and the touch/thermal node names. Flagship Snapdragon Galaxy S-series defaults: session-mode=takeover
    // (takeover: true), ONEIOS_CPU_FAST_FIRST=1 (X3 prime first), and ONEIOS_CPU_PIN_CORE_CTL=1 (Qualcomm core_ctl).
    HostDevice {
        name: "galaxy-s23",
        label: "Galaxy S23 (SM-S911, SM8550)",
        models: &["SM-S911"],
        devices: &["dm1q"],
        socs: &["SM8550"],
        platforms: &["kalama"],
        config: &[
            "panel-fallback=1080x2340@120",
            "hw-backend-haptics=treble",
            "hw-backend-fallback=1",
            "session-mode=takeover",
            "display-ack=send",
            "gpu-level=hold",
            "gpu-anim-hold-ms=1200",
            "cpu-ui-hold-ms=250",
            "sensors-hz=20",
            "thermal-cap-uclamp-max=448",
            "thermal-cap-dwell-ms=120000",
            "boot-args-add=oneios-cpufreq-classes=0x3c8 oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-airfair-deadline=1 oneios-gpu-role=1 oneios-screenrec=1 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-prox=1 oneios-baro=1",
        ],
        env: &["ONEIOS_CPU_FAST_FIRST=1", "ONEIOS_CPU_PIN_CORE_CTL=1"],
        takeover: true,
    },
    // Galaxy S22+ (Snapdragon 8 Gen 1 / SM8450; live device extraction 2026-12-06). [F] SM-S906*, g0q, SM8450, platform taro.
    // Kernel 5.10 non-GKI (no /dev/udmabuf), Adreno 730v2 (gen7-0-1), 1080x2340@120 panel.
    // CPU: 1x X2 + 3x A710 + 4x A510, all Arm 0x41 -> topology rule makes A510 cluster E, rest P.
    // Risk: kernel.panic_on_rcu_stall=1, softdog.soft_panic=1 -> must leave a little core free for RCU.
    HostDevice {
        name: "galaxy-s22-plus",
        label: "Galaxy S22+ (SM-S906, SM8450)",
        models: &["SM-S906"],
        devices: &["g0q"],
        socs: &["SM8450"],
        platforms: &["taro"],
        config: &[
            "panel-fallback=1080x2340@120",
            "corner-radius=34",
            "gpu=auto",
            "session-mode=hosted",
        ],
        env: NONE,
        takeover: false,
    },
    HostDevice {
        name: "galaxy-a35",
        label: "Galaxy A35 5G (SM-A356B, Exynos 1380)",
        models: &["SM-A356B"],
        devices: &["a35x"],
        socs: &["s5e8835"],
        platforms: &["s5e8835", "erd8835"],
        config: &[
            "gpu=2d",
            "session-mode=hosted",
            "panel-fallback=1080x2340@120",
            "width=720",
            "height=1560",
            "scale=2",
            "hz=60",
            "return-graceful-ms=4000",
            "astc=0",
            "hw-backend-haptics=treble",
            "hw-backend-fallback=1",
        ],
        env: NONE,
        takeover: false,
    },
];

/// The table, in match order (the home device first).
pub fn host_table() -> &'static [HostDevice] {
    &TABLE
}

/// An entry by its name (any case).
pub fn host_find(name: &str) -> Option<&'static HostDevice> {
    TABLE.iter().find(|e| e.name.eq_ignore_ascii_case(name))
}

/// The names, comma-separated: "galaxy-s24-ultra, galaxy-s25-ultra, ...".
pub fn host_names() -> String {
    TABLE.iter().map(|e| e.name).collect::<Vec<_>>().join(", ")
}

// ---- reading --------------------------------------------------------------------------------------------------------
const PROP_NAMES: [&str; 5] =
    ["ro.product.model", "ro.product.device", "ro.board.platform", "ro.soc.model", "ro.soc.manufacturer"];

impl HostFacts {
    fn prop_slot(&mut self, i: usize) -> &mut String {
        match i {
            0 => &mut self.model,
            1 => &mut self.device,
            2 => &mut self.platform,
            3 => &mut self.soc_model,
            _ => &mut self.soc_manufacturer,
        }
    }

    fn prop(&self, i: usize) -> &str {
        match i {
            0 => &self.model,
            1 => &self.device,
            2 => &self.platform,
            3 => &self.soc_model,
            _ => &self.soc_manufacturer,
        }
    }

    fn set_prop(&mut self, key: &str, value: &str) {
        if let Some(i) = PROP_NAMES.iter().position(|n| *n == key) {
            *self.prop_slot(i) = truncate(value.trim_ascii(), HOST_VALUE - 1).to_owned();
        }
    }
}

/// A getprop dump: "[ro.product.model]: [SM-S928B]" (adb shell getprop) or "ro.product.model=SM-S928B" (build.prop).
fn props_from_file(f: &mut HostFacts, path: &str) -> std::io::Result<()> {
    let file = std::fs::File::open(path)?;
    for line in BufReader::new(file).split(b'\n') {
        let line = String::from_utf8_lossy(&line?).into_owned();
        if let Some(rest) = line.strip_prefix('[') {
            let Some(end) = rest.find(']') else { continue };
            let (key, after) = (&rest[..end], &rest[end + 1..]);
            let Some(open) = after.find('[') else { continue };
            let Some(close) = after[open..].rfind(']') else { continue };
            f.set_prop(key, &after[open + 1..open + close]);
        } else if let Some(eq) = line.find('=') {
            if line.starts_with('#') {
                continue;
            }
            let value = &line[eq + 1..];
            f.set_prop(&line[..eq], value.split(['\r', '\n']).next().unwrap_or(""));
        }
    }
    f.props = true;
    Ok(())
}

/// Bionic's property area (a property that is not there stays "").
#[cfg(target_os = "android")]
fn props_from_bionic(f: &mut HostFacts) {
    f.props = true;
    for (i, name) in PROP_NAMES.iter().enumerate() {
        let name = std::ffi::CString::new(*name).expect("no NUL in a property name");
        let mut value = [0 as libc::c_char; HOST_VALUE];
        // SAFETY: name is NUL-terminated and value holds PROP_VALUE_MAX bytes, as __system_property_get requires.
        let n = unsafe { libc::__system_property_get(name.as_ptr(), value.as_mut_ptr()) };
        if n > 0 {
            // SAFETY: __system_property_get NUL-terminates what it wrote into value.
            let text = unsafe { std::ffi::CStr::from_ptr(value.as_ptr()) };
            *f.prop_slot(i) = text.to_string_lossy().into_owned();
        }
    }
}

/// A small file under root: at most `size - 1` bytes, NULs (a device tree's string list) as ',' when `list`, the line
/// break dropped. "" when absent.
fn read_small(root: &str, rel: &str, size: usize, list: bool) -> String {
    let Ok(mut bytes) = xh_core::fs::read_bytes(format!("{root}{rel}"), size - 1) else { return String::new() };
    while bytes.last().is_some_and(|b| matches!(b, 0 | b'\n' | b'\r')) {
        bytes.pop();
    }
    if list {
        bytes.iter_mut().filter(|b| **b == 0).for_each(|b| *b = b',');
    }
    let end = bytes.iter().position(|b| matches!(b, b'\r' | b'\n' | 0)).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// Reads the facts. props_file: a getprop dump ("[key]: [value]" lines, or key=value) instead of the property area
/// ("": the property area on Android, none elsewhere). root: a folder that stands for "/" for the sysfs and proc
/// fallbacks ("": "/"). Err when props_file was given and cannot be read.
pub fn host_read(props_file: &str, root: &str) -> std::io::Result<HostFacts> {
    let mut f = HostFacts::default();
    if !props_file.is_empty() {
        props_from_file(&mut f, props_file)?;
    } else {
        #[cfg(target_os = "android")]
        props_from_bionic(&mut f);
    }
    f.machine = read_small(root, "/sys/devices/soc0/machine", 64, false);
    f.soc_id = read_small(root, "/sys/devices/soc0/soc_id", 32, false);
    f.compatible = read_small(root, "/proc/device-tree/compatible", 160, true);
    Ok(f)
}

// ---- matching -------------------------------------------------------------------------------------------------------
/// A compatible entry "vendor,NAME" whose NAME is the SoC or the platform (any case) [I]: the Linux convention
/// ("qcom,sm8650", "qcom,pineapple"); a board's own entries ("qcom,pineapple-mtp") do not match.
fn compatible_has(list: &str, name: &str) -> bool {
    let mut words = list.split(',');
    while let (Some(_vendor), Some(chip)) = (words.next(), words.next()) {
        if chip.eq_ignore_ascii_case(name) {
            return true;
        }
    }
    false
}

/// The entry the facts match and the fact that matched it: "ro.product.model=SM-S928B".
pub fn host_match(f: &HostFacts) -> Option<(&'static HostDevice, String)> {
    let any_case = |list: &[&str], value: &str| !value.is_empty() && list.iter().any(|s| s.eq_ignore_ascii_case(value));
    // A35 defaults are confined to the exact model and board verified by the contributor.
    if let Some(e) = TABLE.iter().find(|e| {
        e.name == "galaxy-a35"
            && any_case(e.models, &f.model)
            && any_case(e.devices, &f.device)
            && any_case(e.socs, &f.soc_model)
    }) {
        return Some((e, format!("ro.product.model={}", f.model)));
    }
    // Do not apply this unverified port to other SM8450 phones or the Exynos S22+.
    if let Some(e) = TABLE.iter().find(|e| {
        e.name == "galaxy-s22-plus"
            && e.models.iter().any(|m| f.model.starts_with(m))
            && any_case(e.devices, &f.device)
            && any_case(e.socs, &f.soc_model)
    }) {
        return Some((e, format!("ro.product.model={}", f.model)));
    }
    let candidates = || TABLE.iter().filter(|e| !matches!(e.name, "galaxy-s22-plus" | "galaxy-a35"));
    if !f.model.is_empty() {
        let model_matches = |e: &&HostDevice| e.models.iter().any(|m| f.model.starts_with(m));
        let hw_agrees = |e: &&HostDevice| {
            any_case(e.devices, &f.device)
                || (!f.soc_model.is_empty() && e.socs.iter().any(|s| s.eq_ignore_ascii_case(&f.soc_model)))
                || (!f.machine.is_empty() && e.socs.iter().any(|s| s.eq_ignore_ascii_case(&f.machine)))
                || any_case(e.platforms, &f.platform)
                || (!f.compatible.is_empty()
                    && (e.socs.iter().any(|n| compatible_has(&f.compatible, n))
                        || e.platforms.iter().any(|n| compatible_has(&f.compatible, n))))
        };
        if let Some(e) = candidates().filter(model_matches).find(hw_agrees).or_else(|| candidates().find(model_matches))
        {
            return Some((e, format!("ro.product.model={}", f.model)));
        }
    }
    if let Some(e) = candidates().find(|e| any_case(e.devices, &f.device)) {
        return Some((e, format!("ro.product.device={}", f.device)));
    }
    for e in candidates() {
        for soc in e.socs {
            if !f.soc_model.is_empty() && soc.eq_ignore_ascii_case(&f.soc_model) {
                return Some((e, format!("ro.soc.model={} (the SoC's entry)", f.soc_model)));
            }
            if !f.machine.is_empty() && soc.eq_ignore_ascii_case(&f.machine) {
                return Some((e, format!("soc0.machine={} (the SoC's entry)", f.machine)));
            }
        }
    }
    if let Some(e) = candidates().find(|e| any_case(e.platforms, &f.platform)) {
        return Some((e, format!("ro.board.platform={} (the SoC's entry)", f.platform)));
    }
    if !f.compatible.is_empty() {
        let has = |list: &[&str]| list.iter().any(|n| compatible_has(&f.compatible, n));
        if let Some(e) = candidates().find(|e| has(e.socs) || has(e.platforms)) {
            return Some((
                e,
                format!("the device tree's compatible {} (the SoC's entry)", truncate(&f.compatible, 120)),
            ));
        }
    }
    None
}

/// What was read, for the log: "ro.product.model=SM-S928B ro.product.device=e3q ro.board.platform=pineapple
/// ro.soc.model=SM8650 ro.soc.manufacturer=QTI" and, when present, "soc0.machine=... soc0.soc_id=... dt=...".
pub fn host_describe(f: &HostFacts) -> String {
    let mut out = if f.props {
        (0..PROP_NAMES.len())
            .map(|i| {
                let v = f.prop(i);
                format!("{}={}", PROP_NAMES[i], if v.is_empty() { "(none)" } else { v })
            })
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        "no property area".to_owned()
    };
    if !f.machine.is_empty() {
        out += &format!(" soc0.machine={}", f.machine);
    }
    if !f.soc_id.is_empty() {
        out += &format!(" soc0.soc_id={}", f.soc_id);
    }
    if !f.compatible.is_empty() {
        out += &format!(" dt={}", truncate(&f.compatible, 120));
    }
    out
}

/// The choice for a setting (auto or "": detect; none; a name): the entry (None: none or unknown), the facts (read
/// unless the setting is none) and why: "matched by ro.product.model=SM-S928B", "host-device=galaxy-a56 (forced)",
/// "host-device=none: detection off", "unknown phone". Err(why): a name that is not in the table, a property file
/// that cannot be read.
pub fn host_choose(
    setting: &str,
    props_file: &str,
    root: &str,
) -> Result<(Option<&'static HostDevice>, HostFacts, String), String> {
    if setting.eq_ignore_ascii_case("none") {
        return Ok((None, HostFacts::default(), "host-device=none: detection off".to_owned()));
    }
    let forced = !setting.is_empty() && !setting.eq_ignore_ascii_case("auto");
    let named = if forced {
        Some(host_find(setting).ok_or_else(|| format!("host-device={setting} is not a known phone"))?)
    } else {
        None
    };
    let f = host_read(props_file, root).map_err(|_| format!("cannot read the property file {props_file}"))?;
    if let Some(e) = named {
        return Ok((Some(e), f, format!("host-device={} (forced)", e.name)));
    }
    Ok(match host_match(&f) {
        Some((e, by)) => (Some(e), f, format!("matched by {by}")),
        None => (None, f, "unknown phone".to_owned()),
    })
}

// ---- the environment's defaults -------------------------------------------------------------------------------------
fn env_pairs(entry: &HostDevice) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> + '_ {
    entry.env.iter().filter_map(|pair| pair.split_once('=').map(|(name, value)| (*pair, name, value)))
}

fn env_set(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The entry's environment defaults, what each would do, for the log ("ONEIOS_BRIGHT_MAX=2300" taken, or
/// "ONEIOS_BRIGHT_MAX=2300 not taken (the environment's 1000)"), joined by ", ".
pub fn host_env_describe(entry: &HostDevice) -> String {
    env_pairs(entry)
        .map(|(pair, name, _)| match env_set(name) {
            Some(now) => format!("{pair} not taken (the environment's {})", truncate(&now, 40)),
            None => pair.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Sets the entry's environment defaults (a variable already set wins). Call it while the process has one thread.
pub fn host_env_apply(entry: &HostDevice) {
    for (_, name, value) in env_pairs(entry) {
        if env_set(name).is_none() {
            std::env::set_var(name, value);
        }
    }
}

// ---- the ctl tools --------------------------------------------------------------------------------------------------
/// The ctl tools (brightctl, batteryctl, thermalctl, bridgectl): ONEIOS_HOST_DEVICE, ONEIOS_HOST_PROPS, ONEIOS_HOST_ROOT,
/// detect, apply the entry's environment defaults, merge its hw-backend-* defaults under `hw` (which holds the
/// environment's own), and give the one line ("host: ..."). Err(line): a bad ONEIOS_HOST_DEVICE or ONEIOS_HOST_PROPS.
pub fn host_tool(hw: &mut HwSettings) -> Result<(Option<&'static HostDevice>, String), String> {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let setting = var("ONEIOS_HOST_DEVICE");
    let (entry, f, why) = host_choose(&setting, &var("ONEIOS_HOST_PROPS"), &var("ONEIOS_HOST_ROOT"))
        .map_err(|why| format!("host: {why} (ONEIOS_HOST_DEVICE: auto, none or one of {})", host_names()))?;
    if hw.has_auto() {
        let resolved = super::treble::resolve_auto_backend(&f, entry);
        hw.resolve_auto(resolved);
    }
    let Some(e) = entry else {
        let line = if setting.eq_ignore_ascii_case("none") {
            "host: detection off (ONEIOS_HOST_DEVICE=none): today's defaults".to_owned()
        } else {
            let mut haptics_default = false;
            if f.props
                && hw.all == super::hw_backend::Backend::Unset
                && hw.one[super::hw_backend::Bridge::Haptics as usize] == super::hw_backend::Backend::Unset
            {
                hw.one[super::hw_backend::Bridge::Haptics as usize] = super::hw_backend::Backend::Treble;
                if hw.fallback.is_none() {
                    hw.fallback = Some(true);
                }
                haptics_default = true;
            }
            if haptics_default {
                format!(
                    "host: unknown phone ({}): today's defaults, hw-backend-haptics=treble, hw-backend-fallback=1",
                    host_describe(&f)
                )
            } else {
                format!("host: unknown phone ({}): today's defaults", host_describe(&f))
            }
        };
        return Ok((None, line));
    };
    let env = host_env_describe(e);
    host_env_apply(e);
    // Its hw-backend-* defaults, under the environment's.
    let mut dev = HwSettings::default();
    let taken: Vec<&str> = e
        .config
        .iter()
        .copied()
        .filter(|pair| pair.starts_with("hw-backend"))
        .filter(|pair| pair.split_once('=').is_some_and(|(key, value)| dev.setting(key, value).is_ok()))
        .collect();
    let hwtext = taken.join(", ");
    hw.merge(&dev);
    let line = format!(
        "host: {}, {why}; read: {}; defaults: {}{}{hwtext}",
        e.name,
        host_describe(&f),
        if !env.is_empty() || !hwtext.is_empty() { env.as_str() } else { "none (today's)" },
        if !env.is_empty() && !hwtext.is_empty() { ", " } else { "" },
    );
    Ok((Some(e), line))
}
