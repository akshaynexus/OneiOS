# Hosted XNU machine and loader

[Boot guide](booter.md) · [Engine selection](architecture.md#engine-selection) · [Runtime settings](switches.md)

The host maps a kernel collection into a Linux process. vCPU threads execute guest code.
Host handlers service interrupts, timers and traps. Native iKernel uses a
[separate supervisor path](booter-native.md).

[Loader](#21-loader-runtimeloader) · [Memory](#22-memory) · [Host calls](#23-two-contexts-host-calls) · [Interrupts](#24-interrupts-and-the-timer) · [Traps](#25-what-is-emulated-from-traps) · [Thermal control](#25a-the-thermal-step) · [Tasks](#26-tasks-the-trap-and-service-layer)

## 2. Architecture

```text
One UI's Linux kernel (unchanged; 39-bit user addresses, 4 KiB pages, PAC, seccomp)
├─ xnuhost                         one process = "the machine"
│   ├─ RAM: one memfd (or, ram-heap=1, 4 MiB dma-heap dma-bufs), mapped once; its address is also its physical address
│   ├─ vCPU threads               run the kernel's code natively; SIGRT+1/+2 are the interrupt line and timer
│   ├─ SIGSEGV on the I/O aperture -> device emulation (GICv3, PL011, virtio-mmio block/input/GPU)
│   ├─ SIGILL                      -> EL1 system registers, PSCI, WFI, TLBI emulated
│   └─ host threads               main (stop signals), factory reader, display socket, evdev reader
├─ xnuhost-tasks (factory)         forked before any thread or RAM mapping; never execs
└─ one process per iOS task        fork of the factory; only the stub (3 KB) inside
    ├─ service thread             carries out map / unmap / protect / new-thread orders
    └─ one Linux thread per iOS thread; every svc (seccomp -> SIGSYS) and fault (SIGSEGV...) stops it
       in the stub's handler, which hands its registers to xnuhost through a shared page
```

### 2.1 Loader (`runtime/loader`)

A port of DarwinBoot with no firmware under it (C until 2026-11-23, now the crate `xnuloader`, `runtime/loader/src/`):

- `macho.rs`: arm64/arm64e `MH_EXECUTE` and `MH_FILESET` (`LC_FILESET_ENTRY`, `com.apple.kernel` checked against
  the collection's segments), every offset bounds-checked; a symbol lookup. Fixups are **not** applied: XNU
  rebases and signs its own chains after entry, as under DarwinBoot.
- `adt.rs`: Apple device tree in memory: build, parse, edit, flatten.
- `machine.rs`: the tree of xnuhost's board, a port of UniXNU-droidvm's `make-droidvm-adt.py`: `/chosen` (256
  seed bytes, CHRP NVRAM proxy, dram, security properties, root matching, MAC addresses), `/cpus`, `/psci`,
  `/defaults` (with the iPhone18,2's I/O throttle since 2026-11-22: `kern.io_throttle_period_tier1` 5,
  `_tier2` 15, `_tier3` 20 and `kern.io_throttle_window_tier3` 100 ms; the hosted disks answer DKIOCISSOLIDSTATE 0, so
  XNU had used its rotating-disk table, 40/85/200 ms periods in 25/100/500 ms windows, `docs/userland.md` 11),
  `/options`, `/product` (copied from the identity tree, minus exclaves; APPLE2 and MTL2,2 of `graphics-featureset-fallbacks`
  only with `astc=0`, `Machine::astc`, 2026-11-25; `artwork-scale-factor` is the UI scale), `/buttons`, `/bluetooth`, `/arm-io` with the GICv3, `wlan`, `uart0` and one node per virtio window
  under the names and `compatible` strings UniXNU's drivers match; `/chosen/xnuhost` for a hosted kernel.
  **The cameras (2026-11-22, `Machine::cameras`, only with an `oneios,camera` device):** `/arm-io/isp` with
  `camera-rear` = 1 when the camera helper lists a back camera (wide, ultra-wide or a telephoto) and `camera-front` = 1
  when it lists the front one (u32, the iPhone18,2's values; no `compatible`, no `device_type`: no driver matches it),
  an empty `/product/camera`, and `/product unique-model` = `Machine::unique_model` (xnuhost's `camera-model=`;
  None: an identity tree's own value, else `machine::CAMERA_MODEL` "ONEIOSV54AP"; the C's `xl_machine.unique_model` and
  `XL_CAMERA_MODEL`; "V54AP" from 2026-11-22 to
  2026-11-23, which stopped all audio: [hardware.md](hardware.md) 7). What 24A446's libMobileGestalt reads them for: `rear-facing-camera` = isp `camera-rear`,
  `front-facing-camera` = isp `camera-front`, `still-camera` (Camera.app's `SBAppTags`; SpringBoard shows the app
  only with it) = either, `video-camera` = `/product/camera` is there, and `HWModelDescriptionForCamera` (also
  `...ForAnalytics`, `...ForAudio`, `...ForPowerPerf`, `...ForAutomatedTesting`: the same answer) = `unique-model`,
  which CMCapture takes less "AP" as the folder of its per-model tables (`CMCapture.framework/ONEIOSV54/` with the default since 2026-12-10, `CMCapture.framework/OneiOS/` before it: hosted
  0088's link to the sealed `V54/`). xnuhost waits
  for the helper's list before it builds the tree, asleep on the bridge's condition variable, at most 3 s (the phone:
  170 ms after the helper's start); `camera: iOS is told of a rear camera and a front camera (3 cameras from the
  helper)`. Without the camera device, or with an empty list, the tree is as before.
  With a camera listed xnuhost also hides the VM from cameracaptured (`camera-vm=`, the options table).
  **`/chosen oneios-identity` (`machine::identity`, 2026-11-22):** 8 bytes, FNV-1a 64 of what MobileGestalt can
  read that stays the same from boot to boot: the root's own properties, the `/product`, `/arm-io`, `/buttons` and
  `/bluetooth` subtrees, `/chosen`'s own properties and `/chosen/xnuhost`'s `display-*` ones; not `random-seed`,
  `dram-base`, `dram-size`, the GPU and media pools, the memory map, xnuhost's vector (its ASLR) or `/defaults` (its
  limits follow the RAM). xnuhost writes it on the finished tree (after a shipped tree's nodes). Hosted 0084 keeps
  MobileGestalt's cache while it stays the same and removes it once when it changes ([userland.md](userland.md),
  "MobileGestalt's cache follows the tree"). xnuhost logs it: `identity: <16 hex digits> (/chosen oneios-identity: ...)`.
  **`/product device-perf-memory-class` (`Machine::memory_class`, 2026-11-29, opt-in):** CoreUI's memory performance
  class, from `YumikoHayamato/OneiOS` take23 (`d851adef`; take19's whole-GiB rule `01a98305` is not taken). Off by
  default: the tree, and so the identity hash, is as before (an identity tree's own value stays; a tree without one
  has none). `memory-class=` in `xnuhost.conf` (or `--set memory-class=...`, or `ONEIOS_MEMORY_CLASS` in xnuhost's
  environment, which wins when set) turns it on (`MemoryClass::from_env`, read by
  `Machine::default`, and `board.rs` applying `config.memory_class`): `auto` writes the largest of CoreUI's classes (`machine::MEMORY_CLASSES`, its
  `_gThemeMemoryPerformanceClasses` in 24A446's shared cache: 0 512 MB, 1 1 GB, 15 1.5 GB, 2 2 GB, 4 3 GB, 3 4 GB, 6 6 GB,
  8 8 GB, 9 9 GB, 12 12 GB, 16 16 GB; the value is not the GiB) whose size the RAM the device is said to have holds
  (`view_size`, `ram-view=`, else the kernel's window `dram_size`), at most Apple's own class by size (the identity
  tree's, else the iPhone18,2's 12); a number of the table writes that class, at most Apple's; `off`, empty or any other
  text: nothing. Written in the width of the identity's property (4 bytes without one). Host tests: `xnuloader`'s
  `machine::memory_class_tests` (every tier, parse, the tree with and without an identity, off leaves the hash). Not
  booted: on the phone `ONEIOS_MEMORY_CLASS=auto` changes the identity hash once (MobileGestalt's cache is rebuilt).
- `boot.rs`: `boot_args` (1024-byte command line of Darwin 23+, the 608-byte one, or the 4096-byte one of a hosted kernel with patch 0130, chosen when the collection exports `_oneios_boot_line_length`; its `bootFlags` and `memSizeActual` then sit at 0x1070 and 0x1078 and the tree starts 8 KiB after `boot_args`), the sidecar checks
  (trust caches, packed RAM disk `DBRDISK1`, GPU addon, root policies) and the placement in DarwinBoot's
  order: kernel, `boot_args`, tree, RAM disk, trust caches, addon, policies; memory-map entries filled.
  `RAMDisk1` mirrors `RAMDisk` (same address and size) only when the tree names it: iOS 16 userlands look for the
  ramdisk under that name too (port-a56, docs/a56.md). xnuhost names it exactly when the image set's build is
  20F66; a 27 kernel's tree is byte-identical to before.
- iOS 16.5's kernel switches (2026-11-24, docs/a56.md "The second port"): for an image set of build 20F66, xnuhost
  adds to the guest's boot arguments each word of `IOS16_BOOT_ARGS` (`runtime/xnuhost/src/config.rs`) they do not
  name already: `oneios-hid16=1` (hosted 0103, touch), `oneios-grant=configd:com.apple.networking.ionetworkstack.user-client`
  (0104, Wi-Fi's en0), `oneios-ls-keep=3` (0105) and `oneios-disable-jobs=...` (0053: its three defaults and eight idle
  jobs of the other A56 fork). An image made before them needs no remake (roottweak writes the same words for a new
  one; a test keeps the two lists equal). One line: `ios16: image set 20F66: added to the boot arguments: oneios-hid16
  oneios-grant oneios-ls-keep oneios-disable-jobs` (or `... name every iOS 16.5 switch already`). Any other build: nothing.
- iOS 16.5's product, serial number and CoreImage fixup (2026-11-24, fix/a56-ios16-faults, docs/a56.md "The faults of
  the v0.1.24 boot"): for an image set of build 20F66 xnuhost also sets the loader's `Machine::product_id` to
  `IOS16_PRODUCT_ID` (the iPhone X's `/product product-id`, MobileGestalt 16.5's product key) and
  `Machine::serial_number` to `IOS16_SERIAL` (`ONEIOS16A56`, made up; `ios16-serial=` or a host row may name another:
  the Galaxy A55's row sets `ONEIOS16A55`). The loader writes `/product product-id` and
  `product-description` (= `product-name`, "OneiOS guest") only without an identity tree, and the root's
  `serial-number` as the text NUL-padded to 32 bytes (Apple's `syscfg/SrNm/0x20`), which ARM XNU's
  `IOPlatformExpertDevice::configureDefaults` (`pe_init.c` -> `ConfigureIOKit`) publishes as `IOPlatformSerialNumber`
  (`machine::serial_number_property`: 8 to 20 characters of A-Z and 0-9; until 2026-12-05 the Mac's
  `IODTPlatformExpert` layout, bytes 13..21 then 0..3, which ARM read as the last three characters only). An
  `identity-serial=` (below) replaces `IOS16_SERIAL`.
  Line: `ios16: /product product-id fd079b29... (the iPhone X's, MobileGestalt's product), serial-number ONEIOS16A56`.
  And it appends `config::ios16_fixups` to `/chosen text-fixups` (after the image's own): `+[CIContext
  internalGLContextWithOptions:]` answers no context (docs/gpu.md, "iOS 16.5 without a Metal device"); line `ios16: 1
  text fixup(s) added: ...`. `--set ios16-fixup=0` (or `ios16-fixup=0` in the image's `xnuhost.conf`) leaves it out.
- iOS 27's product (2026-12-06, `product-id=auto|off`, default auto): any other build without an identity tree gets
  `Machine::product_id` = `IOS27_PRODUCT_ID` (the iPhone18,2's `/product product-id`, 24B156's `DeviceTree.v54ap`):
  MobileGestalt's `MGIsDeviceOfType` compares it, and CoreMotion finds its platform and motion sensors only through it
  (docs/hardware.md 7i). Line: `identity: /product product-id 198f2278... (the iPhone18,2's) (product-id=auto;
  MobileGestalt's MGIsDeviceOfType, CoreMotion's platform)`, or with `off` `none: every MGIsDeviceOfType is NO, ...`.
  Guard (2026-12-07): if `oneios-motion` is enabled and the loaded `kernel.kc` still contains the pre-`6cc8538f`
  trailing `{0xff0c, 3}` Wake Gesture HID descriptor (`06 0c ff 09 03 a1 01 c0`, as in the Dec 1 release kernels
  `f0de0d88fa28`/`7a5d4b40cdfd`), `xnuhost` skips `product-id` and logs `skipped: kernel still advertises {0xff0c, 3}
  Wake Gesture beside oneios-motion ...` so an older kernel does not hit SpringBoard's `CMWakeGestureManager` 3×
  `SIGABRT` / `initproc exited` reboot loop.
  With the A56's OpenGL ES (since 2026-11-25: xnuhost found `OneiOSRadeonGL.bundle` in the gpuaddon of the amdgpu
  renderer it picked, and the boot arguments' first `oneios-gpu-amd-gl=` word is `=1`: `config::ios16_gl_driver`) the
  fixup is left out, because the bundle answers CoreImage's EAGLContext. Line: `ios16: CoreImage's GL fallback fixup
  left out: oneios-gpu-amd-gl=1, OneiOSRadeonGL answers its EAGLContext`.
  Any other build: nothing, and the tree is byte for byte as before. No image remake: the runtime alone.
- The device-identity profile (2026-12-05, docs/userland.md 4c): `identity-serial=`, `identity-mlb=`, `identity-imei=`,
  `identity-model=`, `identity-ecid=`, `identity-udid-version=` (session config; `oneios-tool phone identity`). xnuhost (`session/board.rs`)
  gives the loader `Machine::serial_number` (replacing `IOS16_SERIAL`), `mlb_serial_number` (root `mlb-serial-number`,
  `machine::mlb_property`), `imei` (`/baseband device-imei` alone, `machine::imei_property`), `model_number` (root
  `model-number`, `machine::model_number_property`; MobileGestalt ModelNumber/RegionInfo), `udid_version`
  (`/product udid-version`, in both `/product` branches) and, with `identity-ecid=`, `chip_id` instead of
  `DATA/unique-chip-id`. Each unset: the tree as before; `machine::identity_hash` takes `/baseband` only when it is
  there, so an S24 Ultra tree without the profile keeps its `oneios-identity`. Line: `identity: profile serial ...`
  (masked, `Config::identity_line`). Tests: `machine_identity_profile` (loader), `identity_profile_from_the_session_config`
  (xnuhost config), `runtime/switches` `identity` unit tests.

The difference from a firmware loader is one parameter: `virt_base`. DarwinBoot passes the kernel's link
base and the kernel maps itself there. xnuhost passes the address where the window **already is**, a
multiple of 2 MiB away from the link base, which is the slide the kernel finds when it rebases itself.

### 2.2 Memory

- One memfd is the guest's RAM (its size: section 1, `ram=auto`); with `ram-heap=1` dma-bufs of
  `/dev/dma_heap/system` instead (the Galaxy A55, section 1), 4 MiB each (`mem.rs` `RAM_CHUNK_SHIFT`): the system
  heap's `mmap` walks its scatter-gather list from the buffer's start, page by page (4 KiB pages after Android has
  run), so one big buffer makes every guest page's map cost O(offset), measured at 3.9 us at its start against
  1.1 ms 1 GiB in. xnuhost maps the chunks once at `0x2000000000 + (link base mod 2 MiB)` (retrying higher),
  read-write-execute. **Physical address = that address** (`boot_args.physBase == virtBase`):
  one number names a byte for the kernel's pointers, its physical addresses (DMA addresses in virtqueues,
  page tables it may still write) and, minus the base, the offset a task maps. A task's map and `kernel_map` split a
  range at the chunk boundaries: the stub reads the chunk descriptors from `XS_RAM_FDS_OFF` (a page after its config,
  `runtime/abi/src/stub.rs`) and maps each part from its own dma-buf.
- The top of the RAM file, outside the kernel's window, is the boot framebuffer (`boot_args.Video`); the main
  loop shows it until the guest presents a frame of its own (not later: from then on the frames are the guest's). The guest's display driver maps it too (`kernel_map` takes any page of
  the RAM file; kernel `0020`) and presents it itself through the virtio GPU.
- The board's device windows are a `PROT_NONE` reservation at their physical addresses
  (`0x08000000..0x0b000000`), so a device register's physical address is also its pointer and every access
  traps.
- **What follows the RAM's size** (checked for `ram=auto` by the test kernel, `check-arm64.sh check`'s second boot): the
  window is the RAM less the boot framebuffer and the GPU's pool (8 MiB, the renderer's response buffers; fixed: the
  GPU's blobs are guest pages, udmabufs of the window, and grow with it); `boot_args.memSize`, `/chosen dram-size` and
  `xh_info.ram_size` all name the window; `kern.maxvnodes` in `/defaults` is the window / 64 KiB + 1024. The kernel's
  own range below starts at the next GiB after the RAM, so a larger guest leaves it less: 102 GiB with 9.5 GiB of RAM
  (107 GiB with 4 GiB). XNU sizes its zone map and its kernel ranges from `memSize` inside that range. Run on the PC (2026-11-12, the
  Linux-built kernel under qemu): `ram=auto` gave 14,080 MiB and the kernel booted through launchd to SpringBoard with
  no panic (`zones` 24G there and at 2 GiB; `kmem_ptr_range_0` and the two data ranges 18G each); 9.5 GiB, which is less,
  was not run on its own.
- **Free pages back to the host (kernel 0058, 2026-11-12).** The goal: iOS keeps all of its ram=auto memory; the host
  gets back only pages iOS has freed. The kernel gives back pages on XNU's own free queue (never cached, compressed or
  wired ones) with `ram_discard`: `discard::ram_discard_fd` (`src/discard.rs`) punches a hole in the memfd
  (`FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE`, allowed under the GPU's shrink seal), only inside the kernel's window
  (never the boot framebuffer or the GPU's pool above it), host-page aligned, else -EINVAL; the range then reads as
  zero in every mapping and the host holds nothing for it until it is touched again (a read through a shared mapping
  fills it too). xnuhost counts calls, bytes, failures and time for the `memory:` line. The kernel's side (what is
  given back, when, in what order) is in `kernel/patches/oneios-hosted/README.md`, 0058; its decisions are
  `include/xnuhost/free_report.h`, which the kernel carries as a copy (`runtime/abi/tests/headers.rs` checks they are one file and that `runtime/abi/src/free_report.rs` mirrors it). Run on
  the PC at `ram=auto` (14,080 MiB): the host held 4,973 MiB after 16.5 min instead of 12,266 MiB, with XNU's own
  view of its memory unchanged. A task that still has the page mapped (an unmap xnuhost has queued, 2.6) loses it in
  the punch and cannot run before the queue is carried out (test kernel). Not run on the phone. With `ram-giveback=0`
  (below) every `ram_discard` is refused with -EPERM.
- **What fits (`ram=auto`, fix-ram-fit, 2026-11-14; on by default, `ram-fit=0` turns it off).** The phone's session of
  2026-11-14 (main `9f6dc38`, MemTotal 11,084 MiB, `ram=auto` = 9,472 MiB, `ram-giveback=1`): Linux swapped iOS's RAM
  out to zram and the UI froze (Settings showed no Wi-Fi list updates; Preferences' threads in the same places 10 s
  apart; iOS's own log, `oneios-tool ioslog checks`: `[app<com.apple.Preferences>:327] Failed to terminate gracefully
  after 5.0s!`, then `Watchdog Violation (0x8BADF00D)`: Preferences hung and was killed by iOS's watchdog while the host
  had 2.1 GiB of iOS's RAM swapped out). At +5491: `host MemAvailable 860 MiB`, `holds 7263 of 9472 MiB`, `2126 MiB swapped out by the host`, `host
  swap 2882 of 12287 MiB`, `page tables 575 MiB`, while iOS saw `memorystatus available 5461 MiB`. Every swapped page
  iOS touches is a fault and a decompression; at +6060 the host swapped 12,190 pages in and 10,291 out in 5 s (about
  9.5 MB/s in, 8 MB/s out) at 800 % CPU (226 % sys): **the swap was also the main heat source, so a RAM that fits and is
  held fixed is the thermal fix too.** Outside the guest the host used about 11,084 - 860 - (7,263 - 2,126) = 5,087 MiB,
  zram's compressed pool and the 575 MiB of page tables included. So `ram=auto` now also takes no more than what fits:
  - Since 2026-11-23 (the terms below, "The terms of 2026-11-23"): `fit = (MemAvailable - ram-session-reserve -
    ram-gpu-reserve - tasks) / (1 + (ram-hold-percent + ram-pagetable-percent) / 100)`, where `tasks` is
    `ram-tasks-awake * ram-task-cost + (ram-tasks - ram-tasks-awake) * ram-task-idle-cost` with the trim (the default
    since 2026-11-23, "The trim" below) and `ram-tasks * ram-task-cost` without it. Since 2026-11-29 (issue #100,
    `Config::refresh_ram_auto` + `mem::grow`), when `ram=auto` was used xnuhost re-reads `ram-meminfo` once more right
    after `display::init` connects and before `mem::map` — if Android finished reclaiming stopped services during that
    window and `MemAvailable` rose by at least one 256 MiB step, the shrink-sealed RAM memfd is grown via `ftruncate`
    and `memory: ram=auto refreshed after display connect:` is logged (grows only, never shrinks, never overrides an
    explicit `ram=SIZE`). The rest of this point and the next
    ones are the history of the terms. As of 2026-11-14:
    `fit = (MemAvailable - ram-session-reserve - ram-gpu-reserve) / (1 + ram-pagetable-percent / 100)` (`config::ram_fit`,
    `config.rs`), MemAvailable read at xnuhost's start, which is after the fork stopped One UI's zygote and
    system_server (`oneos/interface.md` 4) and before the guest takes anything.
  - The page tables: every iOS task is a Linux process with its own page tables over the memfd, and the same pages are
    mapped by many tasks (the shared cache, the shared region): 575 MiB for 7,263 MiB held, 7.9 %, so 8 % of the guest.
    Almost all of it is the tasks' (fix-ram-hugepages, below: xnuhost's own window costs size / 512, 14 MiB at 7 GiB),
    so 2 MiB host pages do not change this term (`config.ram_lock_fit` is the locked size that fits, in 256 MiB steps).
  - The GPU: KGSL's own memory for xnuhost (contexts, ringbuffers, the import tables and IOMMU tables of the blobs, about
    1 % of the blobs' bytes [estimate]): 256 MiB. The `memory: fixed RAM` line prints KGSL's per-process files, so the
    next phone boot gives the steady figure.
  - The headroom (`ram-session-reserve`): 768 MiB where the lock can work (the default since fix-ram-locked, below), else
    1 GiB: surfaceflinger and the composer, the helpers, the iOS tasks' kernel memory (each iOS thread is a Linux thread),
    a working page cache for the host, the way back; unlocked also zram's pool and working set for the guest's pages.
  - **For this phone** (as written on 2026-11-14; the 2026-11-15 session measured 8,561 MiB at the start, and the lock's
    figure is below): the session's start MemAvailable is not in the notes. For 8.5 GiB at the start [assumed] what
    fits is (8,704 - 1,024 - 256) / 1.08 = 6,874 -> **6,656 MiB**; for 8 GiB, 6,400; for 9 GiB, 7,168. The check from the
    other side, the session itself: without swap the host's use outside the guest is about 5,087 - 1,000 (zram's pool
    [guess]) = 4,087 MiB at a 9.2 GiB guest, so a guest that is never swapped is at most about 11,084 - 4,087 - 512
    (the kernel's watermarks and a working page cache) = 6,485 MiB, which agrees within one 256 MiB step. The next phone
    boot's `ram=auto` line prints the real figure (`what fits beside the session's needs: F MiB (MemAvailable A MiB ...)`).
  - The session of 2026-11-15 (main `3233fed`, `ram=auto`, `ram-giveback=1`) gave the start figure: `ram=auto ...
    MemAvailable 8561 MiB; the guest gets 6656 MiB` ((8,561 - 1,024 - 256) / 1.08 = 6,741 -> 6,656). Linux still swapped
    iOS's RAM: `the host swaps iOS's RAM: 138 MiB (host MemAvailable 2452 MiB) ... swap-outs 37.9 MB/s`, then 370 MiB
    (1,485) and 604 MiB (873). The host's `/proc/meminfo` at 370 MiB: MemAvailable 2,298,532 kB, Cached 7,278,352,
    Shmem 5,379,532, AnonPages 100,192, Mlocked 4,596, SwapFree 11,711,604 of 12,582,908. So Linux swapped the shmem
    memfd while about 1.9 GB of other page cache (Cached - Shmem) was there, by Samsung's swappiness
    (`/proc/sys/vm/swappiness` is not readable even as root): a size that fits is not enough, only the lock stops it.
    The heat came with it: SoC 59.4 C at the start, 70.6 C at the first swap, 83.8 C later (host sys 200 %, swap in 179
    out 2,364 KiB/s, xnuhost 171 %). Hence the next point.
  - **With the lock (fix-ram-locked, 2026-11-15; the default).** A locked RAM is neither swapped nor reclaimed, so the
    bound is MemAvailable at the start less what the session needs outside the guest; the page cache in MemAvailable is
    taken (the host reclaims cache, never the locked RAM). The terms: page tables 8 % of the guest (575 MiB for 7,263 MiB
    held on 2026-11-14, 7.9 %); KGSL 256 MiB [estimate]; the headroom 768 MiB = the valve's 256 MiB and 512 MiB for what
    else grows (the iOS threads' kernel stacks and task structures, the tasks' mappings, surfaceflinger's and the display
    helper's buffers, a working page cache for the host's own code and the image files, the fork's watcher and the stop).
    No zram term: the guest's pages are never in zram. What the 2026-11-15 meminfo says about the rest [estimate]: at
    the start the host used 11,084 - 8,561 = 2,523 MiB that MemAvailable does not count; at 370 MiB swapped it was
    11,084 - 2,245 - 5,253 (Shmem, the guest's resident pages and a little other shmem) = 3,586 MiB, of which zram's pool
    for 851 MiB of swap is about 300 MiB [guess at about 3:1] and the page tables of a 5.6 GiB mapped guest about 445 MiB
    [7.9 %], which leaves about 320 MiB for KGSL, the kernel and surfaceflinger: inside the 256 + 512 MiB the fit leaves.
    **On this phone:** (8,561 - 768 - 256) / 1.08 = 6,978 -> **6,912 MiB** (one 256 MiB step more than 6,656). With it
    locked, at a like point of the session the host keeps about 8,561 - 6,912 - 553 (page tables) - 320 = 776 MiB of
    MemAvailable, 520 MiB above the valve. Where the lock cannot work (no CAP_IPC_LOCK and a finite RLIMIT_MEMLOCK: the
    PC) the headroom stays 1 GiB and `ram=auto` gives what it did. The `ram=auto` line says which: `less 768 MiB headroom
    with the lock` or `(the lock is not expected to work here)`.
  - **The next phone boot** (the owner's: `ram=auto ram-giveback=0 ram-prefault=1 ram-lock=1`, which is now also the
    default). Whether the phone can lock [inference]: xnuhost runs as root in KernelSU's domain with its full capability
    set, so CAP_IPC_LOCK lifts RLIMIT_MEMLOCK, and KernelSU's policy allows the `ipc_lock` capability. The lines to read:
    the facts line's `CAP_IPC_LOCK yes`; `ram=auto: ... the guest gets 6912 MiB ... less 768 MiB headroom with the lock`
    (for a start MemAvailable of about 8.5 GiB); `memory: the guest's RAM is held: N MiB prefaulted in T ms, locked
    (mlock: the host cannot swap it)`; `memory: fixed RAM: held and locked; ... locked N MiB`; no `memory: the host swaps
    iOS's RAM` line; the kernel's `oneios-mem: free pages given back to the host: no`; host MemAvailable staying above
    256 MiB (no `unlocked for the rest of the session`); the `thermal: 30 s:` line with `swap in 0 out 0 KiB/s` or near
    it; and `stopping:` right after the return's SIGTERM.
  - **The terms of 2026-11-23 (fix/ram-auto-sizing; the default).** Two phone sessions ran out of host memory with the
    terms above and the image's `ram-session-reserve=2G` (written on 2026-11-16 after a kill): 18:24 and 19:04 (runtime
    0.1.19; `out/session-logs/2026-11-23-mac-s1824/xnuhost-final.log`, `.../2026-11-23-mac-s1904/xnuhost.log`).
    `ram=auto` gave 5632 MiB both times (what fits 5686 and 5793 MiB from MemAvailable 8445 and 8561). The host's
    MemAvailable fell to 1077-1265 MiB, it swapped in and out at 31-42 MB/s, and at 19:06 xnuhost ended without a line
    (the kernel's OOM killer fits [guess]; section 2.9 records how it ends since df485a0). What the logs measure:
    - **Holding the RAM**: MemAvailable at the start less the guest less MemAvailable once it is held and locked: 8561 -
      5632 - 2540 = 389 MiB and 8445 - 5632 - 2480 = 333 MiB, 5.9-6.9 % of the guest. `ram-hold-percent=7`. Measured
      at one size; that it scales with the size is a guess.
    - **The tasks**: after the lock MemAvailable fell 1463 and 1321 MiB to the end while the host swapped out 277 and
      369 MiB more (zram: about 2/3 of that is RAM it freed, at 3:1 [guess]), so the session took 1648 and 1567 MiB
      beside the guest with 353 and 342 live tasks (`tasks: 60 s: ... live N`). The host's page tables were 728 and
      683 MiB of it (60 -> 788 and 743 MiB), 2.0-2.1 MiB a task: every iOS task is a Linux process mapping the memfd
      (2.6), so they follow the tasks, not the guest's size (the old 8 % of the guest counted 450 MiB). The rest, about
      900 MiB, is what no line named [guess: the tasks' kernel memory: the VMAs of their many small maps, 2.6, and
      their threads' stacks; the pressure line below names it on the next boot]. Less the 256 MiB of
      `ram-gpu-reserve`: 3.8-3.9 MiB a task. `ram-task-cost=4M` for `ram-tasks=400` (the most at once was 354 and 346),
      1600 MiB. `ram-pagetable-percent` is 0 now (kept for configs that set it: a share of the guest on top).
    - **The GPU**: no term of its size. Every blob is a udmabuf over the guest's memfd ([gpu.md](gpu.md) 2, "No
      separate GPU pool"): the 1633 MiB of `gpu: 10 s: host blobs` at 19:06 (3133 MiB at 18:28) were KGSL's
      `imported_mem` 1640 MiB, the guest's own pages, and KGSL's own kernel memory was 1.7 MiB. So the guest's size
      bounds the GPU's memory and nothing of ours caps it (the owner's rule); `ram-gpu-reserve=256M` stays for KGSL's
      tables over the blobs (about 1 % [estimate]) and the helpers.
    - **The headroom** (`ram-session-reserve`, what the host keeps at the peak): the host swapped in 31-42 MB/s at
      MemAvailable 1077-1265 MiB and under 0.2 MB/s from 1503 MiB up (the `memory:` and `thermal: 30 s:` lines). With
      the lock 1536 MiB (was 768 MiB); unlocked 1792 MiB (was 1 GiB).
    - **On this phone**: (8561 - 1536 - 256 - 1600) / 1.07 = 4830 -> **4608 MiB** (and 4722 -> 4608 from 8445), 1024
      MiB less than these sessions. With the measured needs (holding scaled to 4608: 318 MiB; the tasks 1648 MiB) the
      host keeps about 8561 - 4608 - 318 - 1648 = 1988 MiB at the peak, 452 MiB above the headroom; the old 5632 MiB
      left 893 MiB without the swap. The `ram=auto` line now ends `... 400 tasks at 4096 KiB (1600 MiB: their page
      tables and kernel memory) and 7% of the guest for holding it); the host keeps about 1774 MiB at the peak` (the
      model's own estimate). **The image's `ram-session-reserve=2G` must go** (`overlay/userland/xnuhost.conf`): kept,
      it gives 4352 MiB, because the 2 GiB counted what the tasks' term counts now. Host tests:
      `config::tests::ram_fit_sessions_2026_11_23` (both logs' numbers), `ram_config`, `ram_arithmetic`. On the phone
      (2026-11-23 20:23, the session the Mac copies to `out/session-logs/2026-11-23-mac-s2023/`): a window of 4534 MiB,
      host swap near 0 (`thermal: 30 s: ... swap in 16-27 out 0 KiB/s`), but iOS starved: `oneios-mem: free 1 MiB ...
      wired 2443-2570, compressor 162-244 MiB holding 571-832 MiB`, `jetsam: available 846-880 MiB`. The owner: far too
      slow. Hence the trim (next point), which cuts the tasks' term at its cause.
  - **The trim (2026-11-23, fix/task-trim; the default, `task-trim=1`).** What each task costs the host, from the
    2026-11-23 logs: every page the kernel fills for a task is an `mmap` of one 16 KiB page of the memfd in that task's
    Linux process (`task_map`, 2.6). The kernel's `oneios-perf:   pmap:` line counts 1,556,799-1,697,416 user maps per
    30 s at the start of the 19:40 session (`out/session-logs/2026-11-23-mac-wifi/`). Two pages merge into one VMA only
    when they are next to each other both in the address and in the memfd, which the guest's free pages seldom are, so
    each map is about one VMA and one share of 4 KiB page tables, held for the task's whole life, busy or idle. The
    `memory:` lines: page tables 558 MiB for 204 live tasks (2.7 MiB a task) and 818 MiB at 19:43; 728 and 683 MiB for
    353 and 342 tasks at 19:06 and 18:30 (2.0-2.1 MiB). The other 900 MiB no line named is, by this arithmetic, their
    VMAs [inference: 2 MiB of page tables is 512 tables of 2 MiB of address each; at about 16 mapped pages a table that
    is 8,000 VMAs of about 250 bytes, 2 MiB; the 30 s line now prints the unreclaimable slab, where VMAs live, to show
    it]. These mappings are the pmap's TLB (2.6), so a task none of whose threads has run for `task-trim-idle` (30) s
    gets one unmap of its whole iOS range from its service thread, and Linux frees its VMAs and page tables there at
    once; what the task touches again it faults in (one fill each, as after any flush). An iOS session has a few busy
    tasks and hundreds of daemons that sleep for minutes, so most of the tasks' term goes back to the host. The trim
    has a pressure mode: with host MemAvailable under the headroom (`ram-session-reserve`, `TRIM_PRESSURE_MARGIN = 0`),
    tasks idle 10 s (`TASK_TRIM_IDLE_PRESSED`) are trimmed — with a per-task re-trim cooldown of `task-trim-idle` (30 s)
    so a task that wakes and refaults is not hammered repeatedly — and 30 s again 128 MiB above the headroom
    (`PRESSURE_CALM_MARGIN`). Until 2026-11-29 the margin was 512 MiB (2048 MiB over the 1536 MiB locked headroom) and
    the pressed idle time 2 s: on v0.1.49 Galaxy S24 Ultra (5632 MiB locked, steady-state MemAvailable 1818-2237 MiB)
    pressure mode tripped immediately and re-trimmed active tasks in a tight loop (+857 to +1324 trims/min, 687k page
    faults/30 s, SpringBoard hangs). Section 2.6, "The trim", has the code's side.
    - **What fits with it**: of `ram-tasks` (400), `ram-tasks-awake` (150) at `ram-task-cost` (4 MiB) and the rest at
      `ram-task-idle-cost` (1 MiB): 850 MiB instead of 1600. Both numbers are estimates: no log yet counts the tasks
      that ran in 30 s (the trim's own line does from now on), and 1 MiB for a trimmed task (its threads' kernel stacks,
      its stub region, its mm: about 0.3 MiB [estimate]) keeps room in case part of the 900 MiB is not the VMAs.
      `task-trim=0` counts all 400 at 4 MiB again.
    - **On this phone**: (8561 - 1536 - 256 - 850) / 1.07 = 5531 -> **5376 MiB** (and 5423 -> 5376 from 8445), 768 MiB
      more than the 4608 MiB above; the model leaves 8561 - 5376 - 376 - 256 - 850 = 1702 MiB at the peak, 166 above
      the headroom. The `ram=auto` line: `... 400 tasks, 150 awake at 4096 KiB and 250 trimmed at 1024 KiB (850 MiB:
      their page tables and kernel memory) and 7% of the guest for holding it); the host keeps about 1702 MiB at the
      peak`.
    - **The lines** (all lasting and cheap): at the start `tasks: trim: a task with no thread released for 30 s has its
      host mappings dropped (task-trim=1): ...`; once `tasks: trim: the first: pid N after T s with no release: page
      tables K KiB -> k KiB (VmPTE), the unmap U us`; every 60 s `tasks: trim: 60 s: +N trimmed (+P under pressure, F
      failed), page tables M MiB given back (K KiB a task, k KiB left), the unmaps T ms (U us a task, most V ms); now L
      live: A awake (a release in the last 30 s; most B since the last line), R trimmed` (B is the figure
      `ram-tasks-awake` stands for); on each change of the pressure mode `tasks: trim: host MemAvailable N MiB: under
      the headroom (H MiB): tasks idle 10 s are trimmed` or `... tasks idle 30 s are trimmed again`. The 30 s
      `memory: the guest's RAM:` line now ends `page tables P MiB (xnuhost's own X MiB; K KiB a live task (L live)); 2
      MiB pages: ...; unreclaimable slab S MiB, kernel stacks K MiB`.
    - **What it costs**: a trimmed task's next run faults its working set in again: one fill per page (about 4 us on the
      test kernel's bench, 2.6a; a fault on the phone costs about 30 us, CLAUDE.md), so a daemon that wakes after a
      minute and touches 300 pages spends about 10 ms more. The unmap itself is one `munmap` in the task, on a nice-10
      thread of xnuhost (`xnuhost-trim`), never on a vCPU. Fewer VMAs on the memfd also make every task's `mmap` and
      `munmap` cheaper: each takes the memfd's `i_mmap_rwsem` and inserts into or removes from its interval tree of all
      the tasks' VMAs [inference from Linux 6.1's mm; not measured].
    - **Holding the RAM** (`ram-hold-percent=7`): 389, 333 and 409 MiB at 5632 MiB on 2026-11-23 (8535 - 5632 - 2494
      at 19:40). Not the 4 KiB pages: xnuhost's own page tables over the window are 11 MiB (the 2 MiB pages point
      below). A new line, once when the prefault is done, names it by user: `memory: holding the guest's RAM: host
      MemAvailable A -> B MiB for N MiB held, +C MiB beyond it (P % of it; ram-hold-percent 7); by user since the start
      (MiB): free -..., the guest's RAM +..., page cache ..., the rest ...`. The term stays 7 % until that line says
      what it is.
    - **The guest's wired 2.5 GiB** (`oneios-mem: ... wired 2443-2570`): mostly the GPU's buffers, which are guest
      pages wired by IOSurface and IOGPU (`oneios-gpu-memory: ... live 1931-2044: own 1001-1284 MiB, wired 164-172
      MiB` at 19:42-19:45, up to 2305 + 918 MiB at 18:30). Not changed here (the GPU path, [gpu.md](gpu.md)); the
      kernel's zones were not measured apart.
    - Tested: host tests `task::tests::the_trim_takes_only_idle_tasks_once`, `task::tests::the_trim_line`,
      `config::tests::ram_fit_with_the_trim` (5376 MiB from both starts), `config::tests::ram_config` (the defaults,
      `task-trim=0`, the keys by hand), `config::tests::host_change_by_user`; the test kernel's fifth boot under
      qemu-aarch64 (`check-arm64.sh check`: `task-trim-idle=1`, boot argument `testkernel-trim`: a task's code and data
      pages mapped and loaded, 4 s idle, then its run faults at its pc, filled faults at the data page, filled reads
      what the kernel wrote since; `tasks: trim: the first: ...`). **Not run on the phone.**
  - A size given by hand (`ram=`) is used as given; if it is more than fits, an error line says so: `memory: ram=N MiB is
    more than this host can hold without swapping it (F MiB fit): the host will swap iOS's RAM; give ram=auto or ram=..M`.
  - When the host does swap iOS's RAM (held less resident, every 5 s), a plain line, once past 64 MiB and again at each
    further 256 MiB: `memory: the host swaps iOS's RAM: N MiB (host MemAvailable M MiB); host swap-ins I pages/s (X MB/s),
    swap-outs O pages/s (Y MB/s)` (the rates are the host's, all processes, `/proc/vmstat` pswpin and pswpout over the
    last 5 s). Heat has its own line (fix-thermal-log); this one is only about iOS's RAM.
  - **The host's pressure (2026-11-23, `MemoryWatch::pressure_watch`, `config::Pressure`).** Every 5 s the main loop
    reads `/proc/meminfo` and `/proc/vmstat` once. When MemAvailable falls under `ram-session-reserve`, or the host
    swaps in 4 MiB/s or more over the 5 s, one error line, once per event:
    `memory: the host is short of memory: WHY; its RAM by user (MiB): the guest's RAM 5632, page tables 788, ...; page
    tables K KiB for each of N live tasks; GPU blobs B MiB, inside the guest's RAM; host swap S MiB used; xnuhost's
    oom_score O (oom_score_adj 500: the kernel's OOM killer ends the highest first)`. The users, largest first: the
    guest's RAM (the memfd's held bytes), page tables, the unreclaimable slab (SUnreclaim: the tasks' VMAs are there),
    kernel stacks, anonymous memory, the page cache (Cached less Shmem), other shmem, the reclaimable slab, zram's pool
    (`/sys/block/zram*/mm_stat`), KGSL's own (`/sys/class/kgsl/kgsl/proc/PID/kernel`) and the rest that meminfo does not
    name (drivers' pages, dma-bufs, vmalloc). When it has been calm for 30 s (MemAvailable at least the headroom and
    128 MiB, swap-ins under 1 MiB/s): `memory: the host's shortage is over after T s: lowest MemAvailable M MiB,
    swap-ins X MiB in all; now MemAvailable A MiB`. Nothing in between: the `memory:` lines every `host-mem-log`
    seconds go on. `oneios-tool log summary` shows a pressure line with no "over" after it as `host short of memory at
    the end`. The zram, KGSL and OOM score reads happen only when a line is written. Host tests:
    `config::tests::host_pressure` (the 19:04 session's MemAvailable and swap figures), `oneios-log`'s
    `summary_says_how_xnuhost_ended`.
  - **The OOM score (task 3 of 2026-11-23, read, not changed).** xnuhost's `oom_score_adj` is 500 (as read on the phone,
    [hardware.md](hardware.md); xnuhost does not set it and never lowers it, CLAUDE.md) and its RSS holds the whole locked RAM, so the kernel's OOM killer ends xnuhost
    before any One UI service that is left: that is the session's end and the way back, by design ("The way back",
    below). The pressure line prints `oom_score` and `oom_score_adj` as read, so a log shows it. The fix is the size:
    enough room that the OOM killer has no reason to run.
  - **The host's breakdown (takeover-ram, 2026-11-23, `src/hostmem.rs`; lasting, read only).** The takeover session of
    2026-11-23 21:11 had MemTotal 11,084 MiB and MemAvailable 8,458 MiB at xnuhost's start, and no line said what held
    the other 2,626 MiB. Two lines now do. At the start, before the guest's RAM is held: `memory: the host at the start
    (before the guest's RAM is held; MiB): MemTotal T, MemFree F, MemAvailable A; anonymous .., page cache .. (dirty ..),
    shmem .., mlocked .., unevictable ..; the kernel's: unreclaimable slab .., reclaimable slab .., kernel stacks ..,
    page tables .., vmalloc .., per-CPU ..; swap U of S used (swap cache ..); other keys: KEY N, ...; zramN: P MiB of
    pages in R MiB of RAM (compressed .., most .. MiB; same pages ..), backing_dev ..; dma-buf heap pools .. MiB; KGSL
    (MiB): page_alloc .., ...; min_free_kbytes .., watermark_scale_factor .., swappiness .., the zones' high watermarks
    .. MiB; processes by anonymous memory (MiB): NAME[ xCOUNT] ANON[ (swap .., shmem ..)], ... (14 names); all N
    processes: anonymous .. MiB, swap .. MiB`. `other keys` is every /proc/meminfo key the line does not name otherwise
    with 1 MiB or more, as the kernel names it (CMA, Samsung's `Rbin*`, `ION_*`, a vendor's GPU keys). The processes are
    grouped by name (the iOS tasks share one), largest anonymous memory and swap first: the kept services of a takeover
    and their swapped pages, surfaceflinger, the composer, the display helper. At the stop, for the session's lowest
    MemAvailable (the pressure watch's 5 s look, a new look at each 64 MiB further down, the processes walked at most
    once a minute): `memory: the host at its lowest MemAvailable (M MiB, T s after the start; MiB): ...` with the same
    parts. Cost: a few small files per look, a handful of looks in a session, one /proc walk at the start and at most
    one a minute while MemAvailable falls. Host tests: `hostmem::tests` (the meminfo part with CMA and RBIN keys, zram's
    mm_stat, the zones' high marks, processes by name).
  - **On demand (`ram-ondemand=1`, option C, takeover-ram 2026-11-23; off by default, for the owner to choose, against
    the rule of 2026-11-15 that iOS's RAM is fixed).** The owner's goal of 2026-11-23 ("at least 10 GB of RAM for iOS")
    is more than fits locked on this phone (section 2.9d, "More RAM in the takeover"). This option lets a guest be
    larger than what fits: `ram-giveback=1`'s way (not prefaulted, no `XH_FEATURE_RAM_FIXED`, iOS's free pages given back
    by 0058's reporting) with the whole window locked on fault (`ramfix::lock_on_fault`: `mlock2(MLOCK_ONFAULT)`, the raw
    system call; bionic has `mlock2` only from API 30). A page iOS touches comes in locked, so the host never swaps a
    page it holds; a page never touched costs nothing; a page given back (a hole punched) is freed, and comes back
    locked when touched again. What stops a shmem page of the memfd from going to zram is the lock alone: the memfd's
    pages are shmem, which Linux swaps like anonymous memory; `oneios_session` has no `memory.swap.max` (the facts line
    prints `-`), and xnuhost writes no cgroup file. What happens when iOS fills it: iOS keeps few free pages (its file
    cache takes the rest: the 21:11 session's 4.3 GiB guest had free 677 MiB 69 s after the start and 31 MiB at 132 s,
    with 1.7-2.7 GiB of file pages), so a guest larger than what fits is filled within minutes of use. Then, in order: the host's MemAvailable
    falls, the trim's pressure mode trims every task idle 2 s, the pressure line names the users, the host reclaims
    page cache and swaps the kept services; under `ram-unlock-below` the valve unlocks the RAM once (from there the host
    may swap iOS's pages: against the rule, but the way back fits); past that the kernel's OOM killer ends xnuhost (the
    largest RSS, `oom_score_adj` 500) and the watcher returns to One UI, as for any end of xnuhost. `ram=auto` with it is
    still what fits; the size above that is `ram=SIZE` by hand, and the start says so: `memory: ram=N MiB with
    ram-ondemand=1 is X MiB more than fits locked beside the session's needs (F MiB): ...`. Lines: `memory: ram-ondemand=1
    (option C, against the fixed-RAM rule): the guest's RAM, N MiB (X MiB of it more than fits locked beside the
    session), is faulted in as iOS uses it and each page is locked as it comes in ...`, and the `memory: fixed RAM:` line
    says `on demand, each page locked as it comes in, free pages given back (ram-ondemand=1)` (`on demand, unlocked by
    the valve` after it opened); its `in the host's RAM` is a mincore of the whole RAM. Host tests:
    `ramfix::tests::lock_on_fault_takes_pages_as_touched` (a real `MLOCK_ONFAULT` memfd on the build laptop: nothing in
    before a touch, two touches bring two pages, a punched hole frees one, the valve's munlock), `config::tests::ram_config`
    (the setting, the image set's, the locked headroom, a size above what fits taken). **Not run on a phone.** The
    measured alternative inside the rule is `ram-view=` (above): iOS is told 10-12 GiB over the locked RAM and its own
    compressor holds the rest.
- **Fixed RAM (`ram-giveback=0`, `src/ramfix.rs`, fix-fixed-memory, 2026-11-13; the default since fix-ram-locked,
  2026-11-15, the owner's rule that iOS's RAM is never swapped; `ram-giveback=1` turns it off).** The owner's requirement:
  iOS's RAM must not grow and shrink during a session. The phone's c2d281a session showed why: the memfd was faulted in
  bit by bit (4,904 -> 6,010 -> 6,254 MiB), 527 MiB of free pages given back in 22,688 calls, then 669 MiB of it swapped
  out by the host (zram) with the host's MemAvailable at 842 MiB: every step a fault in a vCPU or a task. With
  `ram-giveback=0`:
  - xnuhost sets `XH_FEATURE_RAM_FIXED` in `xh_info.features` and refuses `ram_discard` (-EPERM, counted). A kernel
    without 0067 stops giving back after the first refusal (0058's "free pages are no longer given back"); 0067 (in the series
    since 2026-11-14) never asks and keeps 0058's free-queue order (freed pages first: it costs nothing, and where the
    lock fails it keeps iOS on pages the host has kept resident).
  - A thread `xnuhost-ram` (SCHED_OTHER, nice 19, never realtime) prefaults the whole memfd in 16 MiB steps from the
    moment it is mapped, while the boot goes on: `mlock` of each step (which faults it in and locks it). On the first
    failure (EPERM: no CAP_IPC_LOCK; ENOMEM: RLIMIT_MEMLOCK or no memory) the errno is logged, **the prefault stops**
    and the rest is faulted in as iOS uses it; the boot goes on. What was locked before the failure stays locked
    (fix-ram-locked, re-checked: until then it was unlocked again, "all or nothing", which only made those pages
    prefaulted and unlocked, the very pages the host swaps first; the valve covers a partial lock as a whole one). Where
    the lock fails at the first step (EPERM, or an RLIMIT_MEMLOCK under one 16 MiB step: the PC's 8 MiB) nothing is
    locked and nothing is prefaulted, the clean fallback: `not locked (mlock: ...), so not prefaulted: the guest's RAM is
    faulted in as iOS uses it` (the RAM stays fixed: free pages are not given back; boots C and D below found that giving
    them back instead where the lock fails changes nothing on the PC). Before each step the prefault reads MemAvailable: under `ram-unlock-below` it stops there
    (`stopped at N MiB: host MemAvailable M MiB is under ram-unlock-below`). The
    lock is tried only if the RAM is within what fits (above); if it is not, nothing is prefaulted. Why not prefault
    without the lock (fix-ram-fit, 2026-11-14): a prefaulted page iOS has not used is the coldest page there is and the
    first the host swaps; the PC boot B below swapped 841 MiB of a prefaulted, unlocked 4 GiB guest in 15 minutes, boot A
    (faulted in as used) 6 MiB. Only `ram-lock=0` with `ram-prefault=1` still prefaults unlocked (one read per host page:
    a read of a hole through the shared mapping allocates a zeroed page; not `fallocate`, whose pages stay "not up to
    date" and are not counted by `mincore`).
  - The valve: while locked, the main loop reads MemAvailable once a second; under `ram-unlock-below` (256 MiB) it
    unlocks the RAM once (the host may swap it again, 0058's way; nothing is given back) and logs it. On the main thread
    (nice 0) since fix-ram-locked: before, the prefault's thread ran it at nice 19, which eight busy vCPUs at nice 0 can
    starve for seconds, exactly when the valve is wanted; the thread now ends with the prefault (and no longer wakes ten
    times a second). With the lock the valve is always on: `ram-unlock-below` under 128 MiB (0 included) is raised to
    128 MiB with a line, and what fits leaves at least the valve's level plus 256 MiB (`ram-session-reserve` is raised
    to that), so the valve does not open in a normal session and the way back still fits when it does.
  - **The way back (safety).** xnuhost runs as root in cgroup `oneios_session` with `oom_score_adj` 500 (unchanged). If
    the host runs short with the RAM locked, the kernel first reclaims the other processes (file cache, then their
    anonymous pages to zram: surfaceflinger, the HALs, the fork's watcher may slow down; daemons at -1000 are never
    killed); lmkd has no registered process to kill once system_server is gone; the kernel's OOM killer then picks the
    largest badness, xnuhost (the whole RAM is its RSS, plus adj 500), and the watcher returns to One UI, the existing
    safe failure. The valve is there so that this thrash phase is not reached in the first place. The return frees
    everything at once: the memfd's last mapping and descriptor go with xnuhost, the task factory and the tasks (the
    exit or the cgroup kill; mlock ends with the mapping), before the watcher's wait returns (the host test kills a
    child holding 256 MiB and checks Shmem falls back). Nothing is written outside the process: no rlimit, no cgroup
    file (`memory.swap.max` of `oneios_session` would be a fork-side backup), no sysctl.
  - Log: `memory: the guest's RAM is held for the session: N MiB, prefaulted on a thread at nice 19 ..., locked as it goes
    (mlock)|why not; RLIMIT_MEMLOCK .., CAP_IPC_LOCK .., cgroup .. (memory.max .., memory.high .., memory.swap.max ..)`,
    then `memory: the guest's RAM is held: N MiB prefaulted in T ms, locked (mlock: the host cannot swap it)|L MiB of it
    locked (mlock: ERRNO past that; ...)|not locked (mlock: ERRNO), so not prefaulted: ...`, and every host-mem-log
    seconds a third `memory:` line: `memory: fixed RAM:
    held and locked|held, locked in part|...; prefaulted N of N MiB, locked L MiB (VmLck; host Mlocked M MiB); give-back refused C calls; since the
    last line: host swap-ins +I, swap-outs +O pages, xnuhost major faults +F[; KGSL: name value, ...]` (KGSL's files under
    `/sys/class/kgsl/kgsl/proc/PID`, as KGSL prints them: the host's own GPU memory for xnuhost). At the stop:
    `memory: the guest's RAM: N MiB held to the end, L MiB of it locked; the exit gives all of it back to the host`.
  - **Cheap checks (fix-ram-locked).** The 5 s swap check and the host-mem-log lines read nothing they do not need:
    while the whole RAM is locked the 5 s check reads nothing at all (before: `/proc/self/status`, `/proc/meminfo`,
    `/proc/vmstat` twice, `/proc/self/stat`, an `fstat` and a `mincore` over the whole RAM, every 5 s); the mincore
    covers only the part that is not locked, in both places (none while all of it is locked and `VmLck` covers it);
    the host-mem-log lines read `/proc/meminfo` once (before five times) and `/proc/vmstat` once (before twice).
    Measured on the PC: a `mincore` over 2 GiB of resident memfd 4.8 ms, so about 16 ms for 6.9 GiB (more on the
    phone's cores [inference]), every 5 s and again every 30 s; a read of `/proc/meminfo` 9.5 us.
  - Tested: the host tests (`test_ramfix`: prefault keeps every byte; a lock failing part way with ENOMEM keeps what is
    locked and stops, and the valve then unlocks it; at once with EPERM a clean fallback with nothing prefaulted; the
    valve as the main loop runs it (not before the prefault is done, once, from a meminfo file); the prefault stopping
    short when MemAvailable is under the valve's level; a real lock within the PC's 8 MiB RLIMIT_MEMLOCK shows in VmLck
    and the valve undoes it; past the limit a clean fallback; the thread, the refusal, the return. `test_config`: the
    new defaults, the lock's 768 MiB headroom where the lock can work and 1 GiB where it cannot, the fit with the
    2026-11-15 numbers (8,561 MiB -> 6,912 MiB locked, 6,656 MiB unlocked), the valve's floor and margin, one setting
    back to 0058's way; `xh_proc_values` on meminfo and vmstat files; C tests of 2026-11-15, ported 1:1 to the tests in `src/ramfix.rs` and `src/config/tests.rs`, with `xh_core::fs::proc_values`), and the test kernel under qemu-aarch64
    (`check-arm64.sh check`'s second boot; on 2026-11-15 the C Makefile's `make check-arm64`; it runs with the defaults: the refusal, the prefault, the sizing line, and on the PC the
    clean fallback, `not locked (mlock: Out of memory), so not prefaulted`: RLIMIT_MEMLOCK 8 MiB, no root). **Not
    run:** the phone (where xnuhost is root: the lock itself).
  - **PC boots, before and after** (fix-ram-fit, 2026-11-14; qemu-aarch64, 8 vCPUs, `--ram 4G`, `out/image-pc/24A446`, a
    fresh Data store each, the kernel of main `f7bb1c3` plus 0067 (`kernel.kc` `e128c27b`), boot arguments of
    `docs/building.md` 5, 960 s each through `/tmp/oneios-qemu.lock`, the PC shared with other agents). A is
    `ram-giveback=1` (the default), B `ram-giveback=0`. The PC cannot lock (RLIMIT_MEMLOCK 8 MiB, no CAP_IPC_LOCK), and
    this xnuhost (before the change above) then prefaulted the rest unlocked:

    | | A (ram-giveback=1) | B (ram-giveback=0, prefaulted, not locked) |
    |---|---|---|
    | kernel 0067's start line | `free pages given back to the host: yes (the host does not hold the RAM fixed)` | `no (the host holds the RAM fixed)`; no `ram_discard` call (`give-back refused 0 calls`) |
    | prefault | none | 4,096 MiB in 2,120 ms; `not locked (mlock: Out of memory)` |
    | launchd, SpringBoard (s after the start) | 689, 744 | 302, 353 |
    | held by the host at 300 / 600 / 900 s (MiB) | 311 / 1,174 / 2,667 | 4,096 / 4,096 / 4,066 |
    | swapped out by the host at 300 / 600 / 900 s (MiB) | 0 / 0 / 6 | 0 / 0 / 790 |
    | `the host swaps iOS's RAM` lines | none | at 87, 347, 597, 841 MiB (+625 to +945 s), swap-outs 2,662-4,412 pages/s (11-18 MB/s) |
    | page tables at 900 s (MiB) | 115 | 297 |
    | host MemAvailable at the end (MiB) | 9,345 | 4,020 (other agents' jobs took 3 GiB of shared memory meanwhile) |
    | given back | 0 MiB (nothing above keep in 16 min) | none (refused: 0 calls) |

    Neither panicked. The boot times differ by load (A ran right after another agent's boot), not by the setting
    [inference]. A stopped on SIGTERM in 0.65 s (`held to the end ... the exit gives all of it back`); B's log ends 2 s
    before the TERM with no `stopping:` line, and `timeout`'s KILL ended it 10 s later: cause not known (the PC was
    swapping 18 MB/s then); the fork's way back kills after 20 s either way, and a phone boot should check that
    `stopping:` follows the return's SIGTERM. What the PC shows: with no lock, holding the RAM fixed does not keep it
    in RAM; hence the change above (no prefault without the lock).

    **Boots C and D (fix-ram-locked, 2026-11-15)**: the same PC, `--ram 4G`, 8 vCPUs, a fresh Data store each, a kernel
    of main's series (`kernel.kc` `4fb7be43`, built from `1b5fb9f`; `e128c27b` with today's runtime panicked at +62 s in
    `oneios_native_legacy_display_late_probe` -> `~NativeLegacyDisplay` -> `OSMetaClass::~OSMetaClass`, a kernel and
    runtime of different days, not this change), 960 s each. C ran the new defaults: the lock failed at the first step
    and the RAM was held fixed, faulted in as used (`oneios-mem: free pages given back to the host: no`). D ran a trial
    fallback to give-back where the lock fails (`free pages given back to the host: yes`; not kept, below):

    | | C (held fixed, not locked) | D (give-back) |
    |---|---|---|
    | launchd, SpringBoard (s after the start) | 270, 313 | 273, 316 |
    | held by the host at 300 / 600 / 900 s (MiB) | 2,431 / 4,066 / 4,053 | 2,431 / 4,067 / 4,054 |
    | swapped out by the host at 300 / 600 / 900 s (MiB) | 0 / 0 / 910 | 0 / 20 / 961 |
    | `the host swaps iOS's RAM` lines | 82, 332, 579, 859 MiB from +710 s, swap-outs 8-19 MB/s | 67, 329, 606, 842, 1,098 MiB from +725 s, swap-outs 15-20 MB/s |
    | given back | refused, 0 calls | 0 MiB in 0 calls (nothing above the kernel's keep) |
    | page tables at 900 s (MiB) | 323 | 321 |

    Neither panicked. The host's MemAvailable was 3.6-4.6 GiB during the swapping (other agents' jobs), and the host
    swapped iOS's RAM the same way in both: give-back gave nothing back (iOS kept its pages in use, mostly file cache:
    `oneios-mem: ... file-backed 3215` MiB in C, 3211 in D, near the end), so where the lock fails it does not matter whether the RAM is held
    fixed, and the default stays as asked (`ram-giveback=0`; the lock's line says it failed). On the PC only the lock
    would help, which needs root. The logs end abruptly at `timeout`'s TERM (C: no `stopping:` line; D: `stopping:
    signal 15`, then nothing): `timeout` sends the TERM to its whole process group, so the task factory and every iOS
    task (each its own process) get it at the same moment as xnuhost [inference: the cause]; a SIGTERM to xnuhost
    alone (the test kernel under the same qemu, `ram-giveback` 0 or 1) gives `stopping: signal 15` and a clean exit.
    The phone's check stays: `stopping:` right after the return's SIGTERM.

    `ram-giveback=0` became the default with
    fix-ram-locked (2026-11-15, the owner's rule) before the phone has shown `locked (mlock: the host cannot swap it)`:
    the owner's next boot sets the same settings explicitly, and the phone's 3233fed session showed that without the
    lock Linux swaps iOS's RAM even at a size that fits.
- **2 MiB pages (`ram-huge`, fix-ram-hugepages, 2026-11-15; on by default).** What changed:
  - **The memfd's layout.** The window starts at `0x2000000000 + (link base mod 2 MiB)`, `0x...4000`, and until now the
    memfd's offset 0 was that byte, so address and offset never agreed modulo 2 MiB and Linux could not map any 2 MiB
    page of it with one entry. Now the memfd is 2 MiB longer, its offset 0 is at the 2 MiB boundary below the window
    (`fd_phys` in `src/mem.rs`, 16 KiB below; that head is mapped, never guest RAM), and every offset is `address - fd_phys`
    (the tasks' maps, `kernel_map`, `ram_discard`, the GPU's udmabufs). Measured natively on the PC (a 64 MiB memfd
    mapped `MAP_SHARED` with `MADV_HUGEPAGE`, `shmem_enabled` advise): at offset 0 `ShmemPmdMapped 65536 kB`, VmPTE
    56 kB; at offset `0x4000`, today's layout, `ShmemPmdMapped 0 kB`, VmPTE 176 kB.
  - **The choice** (`ramfix::huge_choose`, `ramfix.rs`; read only, named files, once): `shmem_enabled` (a memfd is on the
    kernel's internal shmem mount, which that file governs), `hpage_pmd_size`, and `/proc/meminfo`'s `HugePages_Free`
    and `Hugepagesize`. With `advise`, `always`, `within_size` or `force` and 2 MiB PMD pages, xnuhost's window gets
    `madvise(MADV_HUGEPAGE)` before the first touch; the prefault and `mlock` then fault it 2 MiB at a time (16 MiB
    steps, eight pages each). Not with `ram-giveback=1` (a give-back's pieces would split every page) or `ram-huge=0`.
    `never` (Linux's default) or `deny`: 4 KiB pages, and the line says the OneOS fork's switch would have to write
    `advise` and its return the old value (`oneos/interface.md` 4); xnuhost writes no global setting. hugetlb
    (`MFD_HUGETLB`) is not used: each of its mmaps must be 2 MiB-aligned, which a task's 16 KiB page is not, and GKI
    6.1's `gki_defconfig` (android14-6.1) has no `CONFIG_HUGETLBFS`; it has `CONFIG_TRANSPARENT_HUGEPAGE=y` and
    `CONFIG_TRANSPARENT_HUGEPAGE_MADVISE=y`. The phone's `shmem_enabled` has not been read (no session log here):
    Linux 6.1's default is `never` [so 4 KiB pages until the fork sets `advise`: inference].
  - **What it gains, and what it does not.** xnuhost's window (every access of the kernel, every vCPU) is mapped with
    2 MiB entries: 512 times the TLB reach, and the window's own page tables (size / 512: 14 MiB at 6,912 MiB, 20 MiB at
    10 GiB) gone. The iOS tasks map the same folios 16 KiB at a time, with 4 KiB entries (Linux maps a 2 MiB shmem
    folio with one entry only where a mapping covers the whole aligned 2 MiB), so their page tables and their TLB misses
    stay as they are. They are nearly all of the page tables: on the PC (boot E below) xnuhost's own were 6 MiB of
    the host's 93 MiB at 900 s and the boot's task processes' 49 MiB; the phone's 575 MiB at 7,263 MiB held are
    therefore the tasks' (each task is a Linux process with its own tables for the shared region it maps). So the
    page-table term of what fits (8 %) stays: 2 MiB pages give iOS about 14 MiB of it, under one 256 MiB step.
    A guess about the rest: page tables shared between processes exist in Linux only for hugetlb (PMD sharing),
    which the tasks' 16 KiB maps exclude.
  - **Log.** At the start `memory: 2 MiB host pages: yes, the window is mapped with MADV_HUGEPAGE (shmem THP)|no
    (...); shmem_enabled S, hpage_pmd_size N, hugetlb pool F free of K KiB pages; the memfd's offset 0 is at A, 16 KiB
    below the window`; when the prefault is done and at the stop `memory: 2 MiB pages: xnuhost maps N of M MiB of the
    guest's RAM with 2 MiB entries (ShmemPmdMapped; FilePmdMapped .., AnonHugePages .. MiB); its page tables P MiB
    (VmPTE; 4 KiB entries for the whole window would be W MiB)` (`/proc/self/smaps_rollup` walks every mapping of the
    process, so not periodically); every host-mem-log seconds the second `memory:` line adds `(xnuhost's own V MiB);
    2 MiB pages: host ShmemHugePages H MiB, ShmemPmdMapped P MiB` and the fixed-RAM line `minor +m` faults.
  - **PC boot E** (2026-11-15, 960 s, `--ram 4G`, 8 vCPUs, `kernel.kc` `4fb7be43`, the new layout): launchd at +526 s,
    SpringBoard at +680 s (the PC shared with other agents' boots, and the host swapping 1.7 GiB of iOS's RAM with
    9.5 GiB available), no panic: the moved offsets work for the tasks' maps and `kernel_map`. qemu-user refuses
    `MADV_HUGEPAGE` (`madvise(MADV_HUGEPAGE) on the RAM: Invalid argument`, also for a static test program), so no PC
    boot can show the 2 MiB pages themselves, and under qemu `/proc/self/stat`'s minor faults read 0.
  - **On the phone (2026-11-23, three sessions):** `2 MiB host pages: yes ... shmem_enabled advise, hpage_pmd_size
    2097152`, then `xnuhost maps 0 of 5632 MiB of the guest's RAM with 2 MiB entries`, `ShmemHugePages 0 MiB` all
    session, and the prefault's `minor +1448977` faults: one per 4 KiB of 5632 MiB. So shmem gave no 2 MiB folio at all.
    Linux 6.1's `shmem_is_huge` says no for a process with `MMF_DISABLE_THP` (PR_SET_THP_DISABLE, inherited across fork
    and exec) while `madvise(MADV_HUGEPAGE)` still succeeds; a failed allocation would have given some. A guess at the
    cause, so two things (fix/task-trim): `mem::map` reads `THP_enabled` in `/proc/self/status` and, when it is 0, turns
    it on again for xnuhost alone (`prctl(PR_SET_THP_DISABLE, 0)`, with a line: `memory: this process had transparent
    huge pages turned off (THP_enabled 0, PR_SET_THP_DISABLE from its parent): turned on again for xnuhost (prctl)`);
    and when the prefault is done with none, a line says why: `memory: 2 MiB pages: none: THP_enabled 0|1; since the
    start the host's thp_file_alloc +A, thp_file_fallback +F (tried, no free 2 MiB block|never tried|some given);
    defrag D`. What 2 MiB pages would save is small for the RAM (xnuhost's own page tables, 11 MiB at 5632 MiB) and
    larger for the vCPUs' TLB; the tasks' page tables do not change (they map 16 KiB at a time). Not run on the phone.
  - With the RAM more than fits (`ram=` by hand) the `memory: fixed RAM` line said `held, prefault running` for the
    whole session (no prefault was started); now `held, not locked`.
- **iOS's own compressor and the memory view (`ram-view=`, fix-ios-compressor, 2026-11-15; off by default).** The phone's
  session of main 3233fed logged `oneios-mem: free 277 MiB ..., compressor 0 MiB holding 0 MiB` with many jetsam lines.
  What the code says (xnu-12377 as built here, every file under `osfmk/` or `bsd/`):
  - **The compressor is on, in RAM, as on an iPhone18,2 (proven).** `vm_compressor_mode` is a `TUNABLE_DT` of
    `/defaults kern.vm_compressor` with the default `VM_PAGER_FREEZER_WITH_SWAP` (32) for `CONFIG_FREEZE`
    (`vm_pageout.c`); `vm_config_init` makes 32 compressor active, general swap off, freezer swap on. The PC's log says
    `vm: "vm_compressor_mode" is 32`; 24A446's own DeviceTree has `kern.vm_compressor` = 32 too. No boot argument of
    xnuhost's (`config.rs`) or of the PC's sets `vm_compressor`, and no hosted patch touches the compressor or the pageout
    daemon (only 0057, the swap folder, and 0058/0066/0067, which move free pages and change no count the daemon reads).
    Swap is only the freezer's, a file on iOS's own Data volume (`/private/var/vm`, 0057), as on the phone: never the host's.
  - **What feeds it (proven, `vm_pageout.c`).** Only the pageout daemon (when `vm_page_free_count` falls under
    `vm_page_free_target`, about 31 MiB with the hosted 4 KiB pages) and the freezer. The daemon takes file-backed pages
    while there are more than 2.5 x jetsam's critical threshold of them (`vps_choose_victim_page`,
    `vm_pageout_memorystatus_fb_factor_nr/dr` 5/2), and anonymous pages (which it compresses) below that, or when the
    inactive file pages are under half the file pages. So a guest with a large file cache compresses nothing: on the PC
    (2 GiB and 4 GiB, idle) free sits at the target, the file cache at 1.6-3.2 GiB (the shared cache's files) and
    anonymous memory at 50-400 MiB, `compressor 0 MiB`. Not a hosted fault, the stock policy.
  - **Jetsam (proven, `kern_memorystatus.c`).** It compares `memorystatus_available_pages` (free + file-backed:
    `VM_CHECK_MEMORYSTATUS`; compressed memory is not in it) with thresholds that are shares of `max_mem`: critical 4 %
    above 6 GiB, idle 2x, soft 3x, reaper 19/4x (24A446's DeviceTree gives the reaper 2343 MB of its 12 GiB, the same
    share). The free 277 MiB of the phone's line means the daemon had nothing to do at that moment.
  - **The "jetsam lines" were most likely not kills (proven on the PC, a guess for the phone).** `ioslog checks` counts
    every line with `jetsam` in it (`checks.rs`: `memorystatus: killing|JetsamEvent|jetsam`). On the PC boot A below it
    counted 383 while the kernel's own counters said `kills since boot 0`: 370 were 0076's new lines, the other 13 all
    runningboardd's (`... is not RunningBoard jetsam managed`, `Ignoring jetsam update ...`, and one error, next item).
    The phone's 486 (before 0076) were [guess] the same kind; its next log's `oneios-mem: jetsam: kills since boot` says.
  - **iOS had no jetsam properties (proven on the PC; the phone's image is built the same way).** runningboardd logged
    `Can't find jetsamproperties ('/System/Library/LaunchDaemons/com.apple.jetsamproperties' | '' | 'plist')`: it names the
    file by the device tree root's `target-type`, which the generated tree had only from an identity tree (no image set
    has one, section 1). 24A446's DeviceTree has `target-type` V54 and the OS volume has
    `com.apple.jetsamproperties.V54.plist` (129,739 bytes): its bands and memory limits for apps and daemons were not
    applied. **Fixed:** the loader gives the root `target-type` V54 without an identity tree (`runtime/loader/src/machine.rs`, `src/session/board.rs`).
  - **What the guest lacked (proven).** The guest's `/defaults` had none of the iPhone18,2's per-process limits
    (`kern.max_task_pmem` 3376, `kern.entitled_max_task_pmem` 6144, `kern.entitled_dev_max_task_pmem` 6656 MB in 24A446's
    DeviceTree): a task without a limit of its own (launchd's or RunningBoard's) had none (`task_init`). Since this change
    the loader always gives `kern.max_task_pmem` 3376 (`runtime/loader/src/machine.rs`); a footprint counts the task's
    compressed pages too (`phys_footprint`), so the limit is on what the compressor holds of it as well.

  **Can `hw.memsize` be more than the RAM? No (proven).** On iOS `hw.memsize` is `max_mem` (`kern_mib.c`; macOS reports
  `max_mem_actual` there), and `max_mem` is `mem_size` from `boot_args.memSize` (`arm_vm_init.c`: `gPhysSize = mem_size`,
  `max_mem = mem_size`), every page of which `vm_page_bootstrap` (`vm_resident.c`) puts on the free lists: a bigger
  `memSize` hands XNU pages above the locked RAM, which the host would have to back and could swap (refused, the owner's
  rule). What the code does support: `boot_args.memSizeActual` larger than `memSize` (a real iPhone's DRAM less its
  carve-outs): `mem_actual` and `max_mem_actual` (`hw.memsize_physical`; `scale_setup`'s task and thread limits in
  `startup.c`; `ml_get_booter_memory_size`'s boot-stolen count) follow it, and nothing allocates from it. The jetsam
  thresholds stay shares of `max_mem`, the real RAM, which is right: they measure free and file pages of that RAM. The
  per-process limits are absolute megabytes from `/defaults` (and the jetsam properties' bands from launchd), so they can
  be a 12 GiB device's. The room for the excess is the compressor's: `vm_compressor_set_size` caps the pages it holds at
  its pool (`max_mem`) times `kern.compressor_pool_multiplier` (1 on an iOS above 2 GiB), so at most the RAM's own size
  of original pages; past 98 % of that `vm_compressor_low_on_space` makes jetsam kill (`vm-compressor-space-shortage`).

  **`ram-view=SIZE` (`auto` = 12 GiB), the owner's mode:** the RAM is `ram=` as before (with `ram=auto` and the lock, the
  default, the most that fits locked: `config.ram_lock_fit`, 6.9 GiB on the phone); xnuhost then sets
  `boot_args.memSizeActual` = SIZE (`hw.memsize_physical`), `/defaults` the three per-process limits of an iPhone18,2
  scaled by SIZE / 12 GiB (12 GiB: its own), and `kern.compressor_pool_multiplier` = SIZE / RAM rounded up (2 for 12 GiB
  over 6.9 GiB), so the compressor may hold that much. Lines: `memory: ram-view: iOS is told N MiB of DRAM ... over M MiB
  of RAM ...; its compressor may hold up to K x the RAM's pages`, and an error line when the RAM under the view is not all
  locked (the host could swap it). How much app memory the 6.9 GiB then holds rests wholly on the compression ratio
  (`oneios-mem: compressor: ... ratio R`): about 6.9 - wired - the file floor - the compressor's own pages, plus R times
  those pages. Measured on the PC: below.
  **PC boots (2026-11-15, this Linux PC under qemu-aarch64; load average 33-40 from other agents' builds the whole time,
  so a boot took 50 min to SpringBoard and the app script's taps opened [as far as the logs show] no app).** Same image
  set (`out/image-pc/24A446`), fresh Data store, `--ram 1536M`, `runtime/xnuhost/tools/input-apps.script` with its first
  wait 40 min, 6000 s each:
  - **A (no view; the kernel with 0076, xnuhost with `kern.max_task_pmem` and not yet `target-type`):** `Limiting task physical memory footprint to
    3376 MB`; SpringBoard at 51 min; for the last 50 min `oneios-mem: free 10-14 MiB ... speculative 1068-1131 ...
    compressor 0 MiB holding 0 MiB`, file-backed 1,040-1,218 MiB, anonymous 36-166 MiB, `oneios-mem: compressor: holds 0
    MiB of pages in 0 MiB of RAM ...; room for 2973 MiB of pages, low on space no`, `oneios-mem: jetsam: available
    1050-1356 MiB; at critical 75, idle 151, soft 226, reaper 302 MiB; task limit 3376 MB, entitled 0 MB; hw.memsize 1510
    MiB, memsize_physical 1510 MiB`, `kills since boot 0 (idle-exit 0)`. `ioslog checks`: `jetsam 383` (above). The free
    pages sat at the daemon's target with over 1 GiB of file pages to take first, so nothing was compressed: no ratio.
  - **B (`--set ram-view=2688M`, 1.75 x the RAM as 12 GiB is of 6.9 GiB; stopped at 24 min by hand to rerun it with a
    longer timeout, then not rerun: the queue for the PC):** `memory: ram-view: iOS is told 2688 MiB of DRAM
    (hw.memsize_physical, and an iPhone18,2's per-process limits for it) over 1510 MiB of RAM (hw.memsize); its
    compressor may hold up to 2 x the RAM's pages`, the error line `ram-view over a RAM that is not all locked (1536 MiB
    asked, 0 MiB fits locked)` (no lock on this PC: RLIMIT_MEMLOCK 8 MiB), and in iOS `oneios-mem: jetsam: ... task limit
    738 MB, entitled 1344 MB; hw.memsize 1510 MiB, memsize_physical 2688 MiB` (3376 and 6144 x 2688 / 12288). At this size
    XNU's own multiplier is 2 already (an iOS of 2 GiB or less), so `room for 2973 MiB` is the same as A's: on the phone
    (6.9 GiB, multiplier 1) the view doubles it.
  - Not measured here: a compression ratio (no compressed page in any PC boot), and jetsam kills or apps kept under an app
    load (no kill in any PC boot). The phone's next session gives both from the new lines.
  - A first try of A panicked 30 s in, in the display's late probe (`NativeLegacyDisplay::~NativeLegacyDisplay` from
    `oneios_native_legacy_display_late_probe`, `LegacyDisplayProbe.cpp:644`, a data abort in `OSMetaClass::~OSMetaClass`
    after `virtio-gpu: scanout refresh 0 Hz (EDID 0 Hz)`): not this change's code; the rerun passed it.

- **The kernel's own address space** outside the window (zones, kalloc, stacks, IOKit buffers) is a
  no-access reservation from the end of the RAM, rounded up to 1 GiB, to `0x3c00000000`
  (`xh_info.kva_base/kva_size`). `kernel_map(va, size, prot, phys)` maps RAM pages into it and
  `kernel_unmap` makes a range fault again. The kernel's page tables stay its source of truth; the host
  mapping plays the TLB (map on a fault the table allows, unmap on an invalidation). Tasks work the same
  way through `task_map/unmap`. This makes many small mappings, so xnuhost raises `vm.max_map_count` to
  1048576 at start when it may (it logs the value either way, also in `--selftest`).
- An iOS task starts with an empty address space (the stub unmaps everything but its own 1 GiB region at
  `0x7e00000000`). XNU's pmap fills it with `task_map(va, size, prot, phys)`: an `mmap(MAP_SHARED|MAP_FIXED)`
  of the RAM memfd in the task (ram-heap: one `mmap` of each 4 MiB dma-buf chunk the range covers). Shared memory
  between tasks, the shared region at `0x180000000` and the commpage at `0xFFFFFC000` are all the same call.
  `task_unmap`, `task_protect`, `ram_discard` (hole punch) are the rest of a pmap.
- **Address space**: the S24 Ultra's kernel gives user space 39 bits. The kernel must run in the low half
  (it does: it runs where the window is mapped) and iOS's task map must end below `xh_info.user_va_limit`
  (`0x7e00000000`, 504 GiB).
- **16 KiB pages on a 4 KiB host**: nothing to do in the host. Linux maps at 4 KiB granularity, so XNU may
  use 4 KiB or 16 KiB pages for a task; `host_page_size` is in `xh_info` and a host with pages larger than
  16 KiB is refused by `--selftest`.

### 2.3 Two contexts, host calls

Kernel code keeps its own `TPIDR_EL0` and `x18`; xnuhost's own code needs bionic's. Every host call goes through
an assembly thunk (`src/arch.rs`, `global_asm!`; `arch_aarch64.S` in the C) that saves the kernel's two registers, loads the host's, switches to
a per-CPU host stack, calls the Rust function of the same name in `src/hostcalls.rs` (`extern "C"`), and switches back. Signals enter through a thunk that finds
the vCPU from the signal stack's address (stacks are 1 MiB aligned blocks; the first word is the vCPU)
and does the same swap. So the kernel may keep its current-thread pointer in `TPIDR_EL0`, which lets
Apple's kexts' inlined `mrs xN, TPIDR_EL1` be rewritten to `mrs xN, TPIDR_EL0` in place at prelink.

The contract is one header, `runtime/xnuhost/include/xnuhost/hostcall.h` (freestanding C, ABI 1): entry
registers, `struct xh_cpu`, `struct xh_vector` (32 calls; additions are appended and `vector->size` says which exist; the 32nd, `irq_take`, since fix-mach-rpc 2026-11-15), `struct xh_upcalls`, `struct xh_info`, frames
and traps. The header stays C (the kernel's machine layer includes it unchanged); xnuhost uses its Rust mirror,
`runtime/abi/src/hostcall.rs` (crate `xnuhost-abi`, no_std, `XhCpu`, `XhVector`, `XhInfo`, ...), which
`runtime/abi/tests/headers.rs` checks against the header: every constant, every struct's size and every field's offset.
The task stub's ABI (`stub_abi.h` in the C, the trap page, the deferred queue, the fault rules) has no C header any more:
it is `runtime/abi/src/stub.rs`, shared by the stub and xnuhost.

### 2.4 Interrupts and the timer

- The mask is a flag: the kernel stores 1 or 0 to `cpu->irq_masked` (or executes `msr daifset/daifclr`,
  which is emulated to the same flag).
- The line is `cpu->irq_pending`. A device, another CPU's SGI or the CPU's timer raises it and wakes the
  thread: a futex wake if it idles, `SIGRT+1` if it runs.
- If the vCPU runs kernel code unmasked, the signal handler copies the interrupted registers (integer and
  vector) into a `struct xh_frame` **on the interrupted kernel stack**, masks, and makes the signal return
  into `upcalls->irq(cpu, frame)`. The handler's own stack is free again at once, so the kernel may block or
  switch threads inside the upcall. When the upcall returns, `frame_resume` builds a Linux signal frame
  from the `xh_frame` and calls `rt_sigreturn`, which restores every register and the signal mask in one step.
- If the vCPU is inside a host call, the interrupt is only noted and delivered when the call returns.
- A kernel that moves the interrupted thread to another vCPU inside the upcall does not return from it:
  it calls `frame_resume(the vCPU the thread is on now, frame)` itself, and makes its host calls with
  interrupts masked (the return path of a host call belongs to the vCPU the call started on).
- The timer is CNTVCT_EL0 (the kernel and iOS tasks read it directly; `/cpus` timebase = CNTFRQ_EL0) with a
  per-CPU POSIX timer (`SIGEV_THREAD_ID`) for the deadline; its line is INTID 27, a level, as ArmCpu takes it.
- **24 MHz virtual timebase on non-24 MHz hosts (2026-11-28, `config.rs`, `cpu.rs`, `stub/src/main.rs`):** Qualcomm
  SM8650 runs CNTVCT_EL0 at 19.2 MHz while iOS userland frameworks (`CoreAudio` / `audiomxd` / `mediaserverd`) assume
  Apple Silicon's 24 MHz `mach_absolute_time` rate (causing a 0.8000x audio clock ratio, `Deadline is prior to Start
  time` and `SafetyViolationOccurred` audio glitching). When `host_hz != 24_000_000`, `xnuhost` now automatically appends
  `droidvm-timebase-hz=24000000` (unless already set or `=0`), scales HID timestamps (`guest_counter()` /
  `guest_timebase_hz()`), and handles `MACH_ARM_TRAP_ABSTIME` (`-3`) and `MACH_ARM_TRAP_CONTTIME` (`-4`) inside the
  seccomp `SIGSYS` stub fast-path (`XsConfig.timebase_num/den`, exact 5/4 rational scaling matching XNU's
  `droidvm_virtual_timebase()`), logging `timebase: 19200000 Hz host -> 24000000 Hz guest (5/4)` at boot.
  Apple's `libsystem_kernel` loads the trap number with a 32-bit `movn w16, #2/#3` (x16 = `0xffff_fffd`), and XNU's
  `handle_svc` reads it as `(int32_t)x16`; the stub's old 64-bit compare never matched, so the fast path never fired.
  The stub now compares `(int32_t)x16` **on non-PAC hosts only** (`non_pac_emu != 0`, e.g. the Mi A3; owner's call
  2026-12-01). Hardware-PAC hosts (the Galaxy S24 Ultra) keep the old compare, and with it the kernel round-trip,
  until an A/B phone boot there. Host-tested only, not booted.
- **The host timer is armed only when the deadline comes earlier** (`timer-coalesce=1`, the default since
  fix/unmap-fanout, 2026-11-24; `cpu.rs` `timer_set`, `timer_signal`). XNU sets a new deadline at nearly every dispatch
  (the next thread's quantum), each one later than the last: on the phone (2026-11-24 01:17) 497,376 sets per 30 s,
  495,092 of them a `timer_settime`. A deadline later than the one the host timer is armed for (`timer_host_at`), or a
  cancel, leaves the host timer as it is. When it fires before the deadline (or after a cancel), the signal arms it for
  the deadline and raises nothing: one `timer_settime` per early signal, no interrupt, and the line still rises exactly
  at the deadline (`timer_due`). An earlier deadline arms the host timer at once, as before. `perf: ... timer_set N (M to
  the host timer, K kept it; R early signals armed it again)`. `timer-coalesce=0`: every new deadline and cancel is a
  `timer_settime` and every signal raises the line (before). Since 2026-11-29 (ported from `YMGPwcca/OneiOS` `96372fd7`,
  keeping cancel coalescing unchanged; host-tested in `cpu::tests::timer_coalesce_and_wake_exhaustive` and
  `timer_signal_exclusion_drain_loop`, not yet booted on a phone): `timer_set` serializes against same-thread
  asynchronous `SIG_TIMER` delivery via `timer_programming` / `timer_signal_pending` (`timer_drain_pending`), `arm_host`
  checks `SYS_timer_settime`'s return code before recording `timer_host_at`, the same-future fast path requires
  `timer_host_at != 0` (`timer_same_future_skip`), and `timer_can_coalesce` / `timer_wake_action` are extracted pure
  helpers.
- The controller is a GICv3 model (`src/gic.rs`): distributor and redistributor frames by trapped MMIO, the CPU
  interface by trapped `ICC_*` registers, or the `irq_ack/irq_take/irq_eoi/irq_enable/ipi` host calls (the hosted
  kernel uses `ipi`, `irq_take` and `irq_eoi` for IPIs and the timer since hosted 0081; ArmCpu's trapped registers for
  devices' interrupts: 2.6d).

### 2.5 What is emulated from traps

So that unchanged code keeps working while the kernel's hot paths move to host calls:

| Instruction | Emulation (`src/sysreg.rs`) |
| --- | --- |
| `mrs/msr TPIDR_EL1` | `cpu->tpidr_el1` |
| `msr daifset/daifclr`, `mrs/msr DAIF`, `mrs CurrentEL` | the mask flag; EL1 |
| `CNTV_CTL_EL0`, `CNTV_CVAL_EL0`, `CNTV_TVAL_EL0` | the vCPU's timer |
| `ICC_IAR1/EOIR1/PMR/IGRPEN1/SGI1R/SRE/...` | the GIC model |
| `hvc #0`, `smc #0` | PSCI 1.0: `CPU_ON` (a new vCPU thread at a physical entry), `CPU_OFF`, `SYSTEM_OFF`, `SYSTEM_RESET` |
| `wfi`, `wfe` | idle until the line rises; nothing |
| `tlbi`, `at`, EL1 `dc`/`ic` | nothing (`dc` by set/way: the loop is ended, below) |
| any other EL1/EL2 register (and `TPIDRRO_EL0` writes) | a per-CPU shadow: reads return what was written |

Each emulated instruction is a signal round trip on the vCPU's thread. xnuhost counts them by instruction word and
logs the twelve most frequent at the stop and on SIGQUIT (`emulated: insn 0x... N times (first at pc 0x...)`, `sysreg.rs`
`stats_log`): the first thing to read when an idle guest keeps its vCPUs busy (`docs/hardware.md` 7d).
`dc isw/csw/cisw` (set/way) with `setway-skip` (on by default; `setway-skip=0` in `--set` or `xnuhost.conf` turns it
off) sets its register to the last set and way of its level, so XNU's set/way loop ends after one trap: the guest's
`cpu_idle` flushes L1 by set/way at every idle entry, 1024 traps each, and that alone kept an idle lock screen at 310%
CPU in the vCPU threads (233% with the skip; phone, 2026-11-12).

The shadow does **not** give a write its hardware meaning: page tables, vectors and PAC key registers
have no effect. Loads and stores on the I/O aperture are decoded (xh-core's `runtime/core/src/insn.rs`: register, immediate, pre/post
index, pairs, sign extension) and run against the device models.

### 2.5a The thermal step

`runtime/bridges/thermal` reads the phone's temperatures every 5 s from the start. Since fix-ram-locked (2026-11-15; the
owner's rule: all CPU cores) it gives one step, at a critical temperature only: the case (lrp) at 50 C or the cell at
50 C (before, steps 1-3 from heavy pressure up: the case at 44 C, the SoC at 95 C). Then `src/session/bridges.rs`' `thermal_step`
narrows the vCPU threads' affinity (`CpuPlan::cap` of `runtime/bridges/cpu/topology.rs`, step 2: only the slowest P domain and the E cores, cpu0-1 and
5-6 here) and bumps `task::PLACE_EPOCH`, so
`thread_run` places each iOS thread again at its next run (`task.rs`). Only xnuhost's own threads and its tasks' are
changed, nothing outside the process: a SIGKILL leaves nothing to restore. `ONEIOS_THERMAL_CAP=0` turns the step off.
Since 2026-11-13 a step keeps the CPUs it adds of the other kind (step 2: the P vCPUs on cpu5-6 and the E cores, `0x63`;
before, `0x60`), and cpu-pin pins a vCPU to one core only while each vCPU of its kind has a core of the step's mask to
itself, else the vCPUs share the whole mask (before, six P vCPUs went three to a core at step 2: the phone's hang of
2026-11-13 ran there; `runtime/bridges/thermal/README.md`, "Fixed 2026-11-13").

**The step still stops the guest (2026-12-05 session, 22:57-00:15 IST), and the opt-in clock step.** With the step's
mask shared (eight vCPUs and the iOS threads they run on `0x63`), each of the six 30 s steps of the last 13 minutes
all but stopped iOS: the four cores ran 100 % busy at their top clocks (`thermal: 30 s clocks: policy0 ... busy 100%,
policy5 ... busy 100%`), yet `perf: 30.1 s: ... task traps` fell from 35,000-47,000/s to 5,500-15,800/s and each vCPU
spent 86-95 % of its wall time in XNU, 3-8 % in an iOS thread's turn and 51-59 % waiting for a host CPU (`perf: cpu2:
... 86% kernel, 6% an iOS thread's turn ... waited for a host CPU 51%`): vCPUs spinning in the kernel on locks and IPI
answers of vCPUs the host had preempted. iOS's 10 s `oneios-cpu-sys` lines came 17-25 s apart, a swap took 4.3 s
(`oneios-display-report: W44944 ... offer=2207ms done=4315ms`), Safari's video `dfrm to Demt ... max 1478575 us`,
112 touch reports dropped. Set `thermal-cap-uclamp-max=N` (1..1023) in the session config, or use
`ONEIOS_THERMAL_CAP_UCLAMP_MAX` if the key is omitted. An explicit 0 selects the original cores step.
A nonzero value
makes the step a clock one instead: every vCPU keeps its cores and its pin, and while the step stands the vCPU
threads get uclamp.max N at once (`sched_setattr` UTIL_CLAMP_MAX alone, so the cpufreq device's UTIL_CLAMP_MIN keeps
it) and every iOS thread at its next release (`cpu::THERMAL_UCLAMP_MAX`, the min/max pair `thread_run` already sets;
min never above max, `cpu::thread_clamp`); step 0 gives them 1024 again. Linux's governor then clocks the cores lower
for xnuhost's work. Lines: `thermal: the step keeps every core and sets uclamp.max N ...` at the start and
`thermal: step 2 (sleeping): every vCPU keeps its host CPUs; uclamp.max N on 8 vCPU threads ...` at each step.
Tests: `cargo test -p xnuhost --lib cpu::tests::thermal_ceiling_and_thread_clamp`. Not run on the phone: whether
WALT honours uclamp.max enough to cool the case like the cores step is for an A/B (448 the first value to try; the
proof: `thermal: 30 s clocks` means under the top while the step stands, `perf: 30.1 s` task traps near their usual
35,000/s, `oneios-cpu-sys` lines 10 s apart, and how long the case takes to fall under 48 C against the cores step's
30 s).

The same reading goes to the guest on the bridge's channel 6 (`drivers/thermal`). Detail:
`runtime/bridges/thermal/README.md`.

### 2.6 Tasks: the trap and service layer

- **Factory.** Forked from xnuhost before it has threads or the RAM mapped; it never execs, and neither do
  the tasks it forks. So xnuhost and every task hold the **same PAC keys**, which is what arm64e's shared
  cache needs (a pointer the kernel signs authenticates in any task). `--selftest` checks it on the host.
- **Stub** (`runtime/xnuhost/stub/src/main.rs`, a no_std crate for `aarch64-unknown-none`; xnuhost's Cargo build script links it at 0 with `stub.ld` into a position-independent blob with no data, no relocations, no panic path and no libc, which `src/arch.rs` embeds; `stub/stub.c` until 2026-11-23). In a new task it
  unmaps the whole address space but its region, installs the handlers and the seccomp filter, optionally
  drops to another uid, and becomes the service thread.
- **System calls.** The filter returns `SECCOMP_RET_TRAP` for every system call whose instruction pointer is
  outside the stub's text, and inside it allows only the twelve calls the stub makes (`mmap` only on the RAM (its
  one memfd, or the whole run of `ram-heap` dma-buf descriptors, two instructions), the trap memfd, or anonymous
  memory). iOS's `svc #0x80` therefore never reaches Linux: the thread gets SIGSYS, the stub's
  handler copies its registers (x0-x30 with x16 intact, sp, pc, NZCV, v0-v31, FPSR, FPCR, the thread
  register) to the thread's trap page, wakes xnuhost and waits. Seccomp user notification is not used: it
  carries the Linux number and six arguments, not x16.
- **One Linux process per kernel address space, and nothing shared between two.** `task_create` runs one at
  a time (the wait for the factory's answer gives the table lock up: two vCPUs once got the same table
  entry and the same answer, and two iOS processes shared one Linux process). A destroyed task's slots
  (pages of the trap memfd its process has mapped) go back to the pool only when the factory has reported
  the process dead, and a destroyed thread's slot only when Linux has cleared its tid: a thread of the old
  process that still waits on the page would take the next owner's orders or register state. Every such
  wait is by the clock (`CLOCK_MONOTONIC`); the vCPU threads get signals all the time, and a wait counted
  in interrupted `futex`/`usleep` calls ends in milliseconds. An order that is not answered in 10 s, or a
  thread that does not exit, is logged with each Linux thread's state and system call from `/proc`.
- **Faults, undefined instructions, breakpoints, FP exceptions** arrive the same way as SIGSEGV/SIGBUS,
  SIGILL, SIGTRAP, SIGFPE, with the fault address and Linux's ESR when it gives one. **A SIGTRAP never has an ESR
  of its own:** Linux sends every SIGTRAP (brk, single step, watchpoint) through `send_user_sigtrap()`, which leaves
  `thread.fault_code` alone, and `fault_code` is written only when a fault signal is delivered; the signal frame's
  `esr_context` is then the thread's last fault's. xnuhost passes no ESR with a SIGTRAP, in the kernel's upcall
  (`cpu.rs`: the kernel reads the `brk` at pc, `hosted_kernel_esr`) and in a task's trap (the stub: `esr` 0 and the
  instruction in `insn`, for 0002's `hosted_trap_esr`). Before that (phone, 2026-11-12 23:15), a UBSan soft trap in
  `tcp_input` (`compute_iaj_meat`'s `cur_iaj_dev * cur_iaj_dev`, a signed multiply of a wrapped `uint32_t`
  difference) came with a software-TLB fill's data abort and panicked iOS: "Unexpected fault in kernel physical
  aperture"; an app's `brk` (Swift traps, `__builtin_trap`) reached iOS as that fault too, not as `EXC_BREAKPOINT`.
- **A cache maintenance fault is a read** (fix-webkit-icache, 2026-11-14). A `dc cvau`, `dc cvac`, `dc civac`,
  `dc cvap` or `ic ivau` (the cache maintenance by address EL0 may run; Linux sets SCTLR_EL1.UCI and traps them only
  for Cortex-A53 r0p0-r0p2 errata, not on the SM8650's cores) runs natively in the task process. On a page the
  task's Linux process has not mapped (the hosted pmap maps a page into the task only when it faults) it takes a
  data abort whose ESR has **ISS.WnR = 1 and ISS.CM = 1**; Linux treats it as a read (`is_write_abort` is WnR without
  CM), finds no VMA and sends SIGSEGV with that ESR whole in `esr_context` (`set_thread_esr` sanitizes kernel
  addresses only). The stub (`xs_fault_access`, then in `stub/stub_abi.h`, now `fault_access` in `runtime/abi/src/stub.rs`) used to read WnR alone and said `XH_PROT_WRITE`;
  the kernel's software TLB then refused to fill the read-execute page, and its ESR (a permission fault with WnR, no
  CM) made `inspect_data_abort` ask `vm_fault` for write on a read-execute entry: KERN_PROTECTION_FAILURE. That was
  WebKit's crash loop (phone, 2026-11-14 06:03): every WebContent process died in `sys_icache_invalidate` of its first
  JIT thunk (`JSC::LLInt::createJSGateThunk`), on the read-execute alias of its JIT region, "byte write Permission
  fault". Now the stub says `XH_PROT_READ` for CM, and hosted 0071 does the same on the kernel's side (also with an
  older stub, and for the kernel's own faults) and hands XNU the fault with CM and WnR kept as the hardware set them
  and an access flag fault (XNU's rule: CM with WnR is a write only for a permission fault). The fill maps the page
  read-execute (`hosted_pte_prot`: AP read-only and UXN clear = `XH_PROT_READ | XH_PROT_EXEC`, the stub's
  `PROT_READ | PROT_EXEC` of the RAM memfd), so the retried `dc cvau` reads a mapped page and goes on. qemu-user
  runs these instructions as no-ops that never fault, so a PC boot cannot show the fault (section 6).
- **Running a thread.** `thread_run(thread, state, trap)` releases the thread with the given registers (the
  handler returns through `rt_sigreturn`) and blocks the vCPU until the thread traps again: the vCPU "is in
  user mode". If the vCPU's interrupt line rises meanwhile, xnuhost signals the thread and it stops with
  `XH_TRAP_INTERRUPT`. The kernel's side is a loop: run, handle the trap as `sleh_synchronous` would, run.
- **copyin/copyout**: `task_read`/`task_write` (`process_vm_readv/writev`), or the kernel's own walk of its
  pmap to the RAM.
- **The thread register.** iOS reads its TSD base from `TPIDRRO_EL0`, which Linux keeps 0 and user space
  cannot write. The host keeps the base in `TPIDR_EL0` (`xh_user_state.tsd`) and `text_fixup()` rewrites
  `mrs xN, TPIDRRO_EL0` to `mrs xN, TPIDR_EL0` in a page before it is mapped executable (after the kernel
  validated its signature). The call matches 32-bit patterns and must see a page once, so the kernel
  (`osfmk/arm64/hosted/hosted_text.c`, patch 0025) calls it only for a file's page that is being entered
  with execute permission (never for data or link-edit pages, which are validated too), records every word
  it changed, and hashes the page with the original words when XNU validates it again. Risks: a data word
  inside a code page with one of the encodings; code that writes `TPIDR_EL0`.
- **Plain arm64 binaries**: `thread_set_pac(thread, 0)` turns the keys off for that thread
  (`PR_PAC_SET_ENABLED_KEYS`).
- **A task's end.** `task_destroy` sends the factory `M_KILL`, sends the process `SIGKILL` and waits (asleep, on the
  vCPU, up to 20 s) until the factory reports its exit, so that no page the kernel frees is still mapped in a process
  that runs. A death that takes 250 ms or more is a line: `tasks: pid N took T ms to die (the kill to the factory's
  report; its vCPU waited)` (fix-widget-kill-loop, 2026-11-15). iOS's own exit watchdogs count that time: WidgetKit
  gives a widget extension a few seconds after chronod asks RunningBoard to end it (5 s, read in 24A446's WidgetKit, not
  proven to be that timer) before it logs `Extension process termination watchdogged
  pid (N) after Ns` in chronod's log.
- **The trim** (`task-trim`, default 1; `task.rs`, fix/task-trim, 2026-11-23). A task's host mappings are the pmap's
  TLB: dropping them is always allowed, and a page the task touches again faults and is filled from the tables, as
  after the kernel's own flush of a whole pmap (`hosted_tlb_flush_pmap`, which unmaps `[0, user_va_limit)` too). Each
  release stamps the task (`last_release`, one store); a thread `xnuhost-trim` (nice 10, never realtime) looks every 5 s
  (every second when `task-trim-idle` is under 5 s) and orders a task none of whose threads is released (`running` 0),
  whose last release is `task-trim-idle` s old (10 s in the pressure mode, 2.2), whose `VmPTE` exceeds 64 KiB
  (`TRIM_MIN_PTE_BYTES`: stub-only tasks at ~12–14 KiB are marked trimmed without issuing `XS_OP_UNMAP`), and whose last
  trim is at least its per-task re-trim cooldown old (`task-trim-idle` s initially, backing off exponentially to
  60/120/240 s calm or 60/120 s under pressure when a periodic daemon wakes within `2 * task-trim-idle` s of a trim,
  resetting after staying idle `>= 4 * task-trim-idle` s) one `XS_OP_UNMAP` of `[0, the stub
  region)` through its service thread, like any order: under the task's order lock, after the maps and unmaps queued
  before it (which it undoes). Linux frees the task's VMAs and page tables there; the stub region (threads' slots,
  signal stacks, the service page) stays. `trim_one` re-checks `running == 0` and `last_release` after reading
  `/proc/{pid}/status` so a task woken during that read is not unmapped; `trimmed` is set before the order and cleared
  by the next release, so a task is trimmed once per idle spell, and a release that comes while the unmap runs only
  faults, as after a flush. The
  kernel needs no change: it never assumes a host mapping is there (fills on every fault the tables allow; `task_read`
  and `task_write` fail and are filled on a missing page; `task_protect` is not called), and its own bookkeeping only
  gets more conservative (0045's nested-region bits stay set, so a flush still goes to the task; 0050's fault-around
  windows, off by default, stay marked done). The orders' time is the trim's own line, not the vCPUs' perf steps.
  Lines and numbers: 2.2, "The trim".

## 3. What each XNU subsystem gets from the host

| XNU needs | From the host | By |
| --- | --- | --- |
| Entry, `boot_args`, device tree, trust caches, root policies | the loader | `x0` = `boot_args`, `x1` = vector, `x2` = `xh_cpu` |
| Physical memory | the window; `ram_discard` to give pages back | `boot_args`, `xh_info` |
| Kernel address space | already mapped; kernel VA = PA + 0 inside the window | no page tables |
| pmap for tasks | `task_map/unmap/protect` | host calls |
| Exception vectors: system calls, aborts from user | `thread_run` returns an `xh_trap` + `xh_user_state` | host call |
| Aborts in kernel mode (copyio faults) | `upcalls->exception(cpu, frame)`; may change `frame->pc` | upcall |
| Interrupts, IPIs, timer | `irq_masked`/`irq_pending`, `upcalls->irq`, `irq_ack/eoi/enable`, `ipi`, `timer_set`, or the GIC and `CNTV_*` registers | flag, upcall, host calls, traps |
| Idle | `cpu_idle` (or `wfi`) | host call, trap |
| Secondary CPUs | `cpu_start` (`upcalls->cpu_entry`), or PSCI `CPU_ON` | host call, trap |
| Context switch | the kernel's own (callee-saved registers and stack); `frame_resume` for a full frame | kernel code, host call |
| current thread | `TPIDR_EL0` in kernel context (or emulated `TPIDR_EL1`) | register |
| Time | CNTVCT_EL0, `timebase_hz`, `wall_time` | register, host call |
| PAC | the process's keys: the same in the kernel and every task; key-register writes are ignored | fork |
| Console, panic, shutdown | `console_write` / PL011; `halt(reason, code)` or PSCI | host call, trap |
| Disks, input, display | virtio-mmio windows; `io_map`, `mmio_read/write` as the fast path | traps, host calls |
| Signed-text changes (`TPIDRRO_EL0`) | `text_fixup` | host call |
