# Hosted devices, display and input

[Boot guide](booter.md) · [Engine selection](architecture.md#engine-selection) · [Runtime settings](switches.md)

Use this reference for the hosted virtio path. For native iKernel see
[direct scanout](booter-native.md#native-direct-scanout-on-sm-s928).
For a device-specific report, first confirm the engine and runtime build.

[Virtual hardware](#27-devices) · [Display and input](#28-display-and-input-the-choice)

## 2.7 Devices

All devices are virtio-mmio version 2 windows (xh-core's `runtime/core/src/virtio.rs`: split queues, indirect descriptors, the status
and feature handshake) at `0x0a000000 + n * 0x1000`, SPI `32 + n`, in this order: the disks, input, GPU.

| Device | File | Backed by | Guest driver it is written for |
| --- | --- | --- | --- |
| Block, read-only (`F_RO`) | `src/virtio_blk.rs`, `src/blk.rs` | `os.img`, `systemos.img`, `app.img`, a tar `data.seed` | UniXNU `NativeVirtioBlock` (node `virtio-mmio-N`, `compatible` `virtio,mmio`) |
| Block, writable | same | `<data>/data.img`, sparse, 32 GiB logical, flush = `fdatasync`, on the disk's flush thread ("Disks" below), timed (`disk NAME: 30 s: reads .., writes .., flushes N in T ms (max X ms)` every 30 s per busy disk, `since the start` at the stop, `disk NAME: a flush took N ms` for the first 16 of 500 ms or more: a flush holds every other request of the guest to that disk) | the Data store window (node `data-store`) |
| Input (and, with `sensors=auto\|ssc`, the motion device: "Sensors" in 2.8) | `src/virtio_input.rs`, `src/input.rs`, `src/motion.rs` | `/dev/input/event*`: the multitouch events of the one device that is the screen (`INPUT_PROP_DIRECT`; a multitouch pointer device such as the S24 Ultra's `sec_touchpad` is not taken; the log line gives the screen's x and y ranges) and the three side keys, unchanged evdev codes, the panel's own axis ranges | UniXNU-droidvm `DroidVMVirtioInput.c` |
| GPU, 2D scanout | `src/virtio_gpu.rs`, `src/display.rs` | the display back end | UniXNU-droidvm `DroidVMVirtioGpuDisplay.cpp` under IOMobileFramebufferLegacy: `kernel/patches/oneios-hosted/display/` (a 2D resource per surface, up to 16384 backing entries each) |
| Console | `src/uart.rs` | the log | XNU's PL011 console (`uart0`) |
| Bridge channel, network, sound | `runtime/bridges` (the bridges agent's; `docs/hardware.md`) | haptics and Bluetooth HCI; a tap with built-in DHCP; an AAudio helper process | `drivers/bridge`, `DroidVMVirtioNet.c`, `DroidVMVirtioSnd.c` |
| CPU frequency | `runtime/bridges` | a plain MMIO window per vCPU at `0x09000000` (`/arm-io/cpufreq`) | `DroidVMCpufreq.c` |

Interrupts: a chain returned on the used ring sets the interrupt status (0x60) and raises the device's SPI, whatever the
driver's `VIRTQ_AVAIL_F_NO_INTERRUPT`; the driver's acknowledgement (0x64) lowers it. A device model may name queues
whose flag the transport honours (`Device::quiet_queues`, 2026-11-25; none by default): a return there with the flag
set raises nothing. Only the media device names any (both its queues): the codec's transport polls the command queue,
which xnuhost answers inside the guest's notify, and waits on the event queue's interrupt
(`kernel/patches/oneios-hosted/codec/README.md`, "The transport on the interrupt"). The media device's own worker thread
(the event queue's producer, `runtime/bridges/encoder/media_device.rs`) sleeps on a condition variable until a command,
a kick of the event queue, a decoder's result or an encoder's coded unit wakes it (the helper backend's socket receive
thread wakes it with each unit, `Session::wakes`, since 2026-11-25; before, it looked every 1 ms for 2 s after each
command), 50 ms at most while an encoder session is open or an event waits for a guest buffer; it says its wake-ups in
`media: 30 s: worker woken N: by data ..., by the timeout N; 1 ms looks N` (`runtime/bridges/encoder/README.md`, "The
worker waits for the encoder").

A task trap that no page-in can resolve is logged by xnuhost itself with the registers (`tasks: pid N (tid T):
trap kind K signal S far ... esr ... insn ...; pc ... lr ... sp ... fp ... x0 ...`): a fault address outside what an
iOS task may use (below 4 GiB or at and above the stub region), an undefined instruction, a breakpoint; the first 64
of a run. It shows a process's fatal fault when the kernel does not log that process (`sheng-exc-name`).

Read-only images are checked on read (`src/imageset.rs`, `Verify::range`): each 1 MiB chunk is read whole and its
SHA-256 compared with `<image>.hashes` the first time a read touches it. The chunk is read and hashed outside the
image's lock, in a buffer of the reading thread, so several vCPUs check different chunks at once (the guest reads
the 5.8 GiB shared cache on all of them before its first process runs); the lock covers only the checked bits. The
hash uses the CPU's SHA-256 instructions when `AT_HWCAP` has `HWCAP_SHA2` (`is_aarch64_feature_detected!("sha2")`), plain code otherwise. Tested: the C `make test` (2026-11)
(the host build in plain C, the arm64 build's test image under `qemu-aarch64 -cpu cortex-a710`, which has SHA2), and the Rust `src/imageset/tests.rs` (every check of the C test, plus the static test binary under `qemu-aarch64 -cpu max`: the SHA2 path); not
measured on the phone.

The bridges are linked in (the crates `onebridges`, `onecamera`, `oneencoder`; `src/session/bridges.rs` sets them up) and come after the GPU in the window order: `bridge`, `net`,
`virtio-snd`. They are on in a takeover session and off in `--mode bench` (`--set bridges=0|1`). With them,
`/cpus` gets the host's cluster types (E vCPUs first), each vCPU thread is put on one host CPU of its cluster
(`cpu-pin=1`, section 2.6a; `cpu-pin=0`: any CPU of its cluster), and so is the iOS thread a vCPU runs (when the vCPU
changes). The speaker's output latency (since 2026-11-15, fix-audio-latency): once virtio-snd has the AAudio helper,
xnuhost asks it for its measured latency before the guest boots (`AudioBackend::probe_latency` of `runtime/bridges/audio/backend.rs`, at most 2 s: the helper
opens the speaker in silence, which then lingers for iOS's first sound) and adds `oneios-audio-latency=FRAMES` to the
boot arguments, unless they have one (`audio: speaker latency N frames (N ms) measured by the helper:
oneios-audio-latency=N`, or `audio: output latency N frames (N ms): the boot arguments' oneios-audio-latency, not
measured`, or `audio: speaker latency not measured (...): the kernel's default output latency`); the guest publishes
it as the speaker's output latency ([hardware.md](hardware.md) section 6). `ONEIOS_AUDIO_PROBE=0` in the environment
leaves the probe out. Bluetooth (`--bluetooth`,
`bluetooth=` in `xnuhost.conf`): `hidl` bridges the phone's controller (`/bluetooth` transport-encoding 1 =
bluetoothd's H4 UART transport, which on iOS 27 is a Skywalk pipe: [hardware.md](hardware.md) section 4; transport-speed 3000000, the address of `/mnt/vendor/efs/bluetooth/bt_addr`);
`virtual` gives iOS none (encoding 10, the guest driver hides the nub); the default `auto` is `hidl` when the bridges
are on and hwservicemanager returns `android.hardware.bluetooth@1.x::IBluetoothHci/default` at the start (asked once
and let go; the HAL is opened only when bluetoothd connects), else `virtual`. `sim` (a boot with no phone, the PC):
a stand-in controller (`runtime/bridges/bt/hci_sim.rs`) behind the same bridge channel and the same `/bluetooth` node
(transport-encoding 1, the made-up address of `/chosen mac-address-bluetooth0`); with the bridges off xnuhost makes a
bridge device that serves only it. One log line says which:
`bluetooth: on: the phone's controller through its HAL 1.1, address ...`, `bluetooth: on: a stand-in controller
(bluetooth=sim), address ...` or `bluetooth: off (...)` with the reason. Boot arguments whose `owner-hide-vmm=` list
names bluetoothd get an error line (`boot arguments: owner-hide-vmm names bluetoothd: ...`) and are left as they are:
24A446's bluetoothd crashes in a loop with the virtual machine hidden ([hardware.md](hardware.md) 4). Likewise,
`owner-hide-vmm=` lists naming `audiomxd` or `mediaplaybackd` get error lines (Batch 12 on SM-S928B proved hiding the VM
from `audiomxd` skips `HapticServerManager` / `com.apple.audio.hapticd` startup, causing 1,104 CoreHaptics XPC timeouts,
and hiding it from `mediaplaybackd` forces a Buffered AirPlay PTP media clock that stalls Safari playback). When Wi-Fi
is up (`wifi=auto`), hosted xnuhost automatically adds `wifip2pd` and `airplayd` to `owner-hide-vmm=` so AirDrop/AWDL XPC and
AirPlay discovery stay enabled. The guest's
Bluetooth driver changes the nub's transport-encoding from 1 to 10 when the host serves a controller, and the kernel
adds `BT_HCI_TRANSPORT=H4:POSIX` to bluetoothd's environment (hosted 0087; since 2026-11-23): in a VM bluetoothd powers
on only with 10, and the variable keeps its HCI on the H4 transport ([hardware.md](hardware.md) 4, "Bluetooth powers
on"). So boot arguments that give bluetoothd `bt-transport-override=N` with N other than 10, read as bluetoothd reads
it, get an error line (`boot arguments: bt-transport-override=N: bluetoothd's power init passes only with 10 in a VM,
...`); `=10` gets an information line (it is what the driver gives already; with `oneios-bt-hci=0` it is bluetoothd's
own simulated controller: "The virtual transport is bluetoothd's own").
Haptics (`haptics=` in `xnuhost.conf`, `--set haptics=...`; 2026-11-13): `auto`, the default, opens the phone's
force-feedback device (`haptics: on: /dev/input/eventN ...`) when the bridges are on; `off` gives iOS no actuator
(`haptics: off (haptics=off)`: no Actuator audio device, no `/product/haptics`); `sim` (a boot with no vibrator,
the PC) is a stand-in actuator (`runtime/bridges/haptics/haptic.rs`) that takes, counts and logs every request
(`haptics: on: a stand-in actuator (haptics=sim)`), behind the same bridge channel; with the bridges off xnuhost
makes a bridge device that serves only the stand-ins (with `bluetooth=sim` one device serves both). Each played
effect is logged for the first 8, then at 16, 32, ...; `haptics: counters: ...` at those points and at the end, and
`haptics: 60 s: +N requests ...` every 60 s when they moved (section 2.9b)
([hardware.md](hardware.md) section 5). With `haptics-native-impacts=1` (the table above; ported from the S26 Ultra fork's session opt-in, 2026-11-21) the
start says `haptics: native impacts asked for (...)` and the bridge `haptics: native impacts enabled ...` once the HAL
has the three presets; without them the bridge stays on VIB/STOP.
The video encoder (`encoder=` in the image set's `xnuhost.conf` or its `overlay/userland/xnuhost.conf`, `--set
encoder=...`, the command line wins; hevc-encoder and hevc-guest, 2026-11-15; until 2026-11-22 the image set's
`encoder=` was read and then dropped, so only `--set` turned it on):
`off`, the built-in default, gives the guest no device (the S24 Ultra's host-table row gives `auto` since 2026-11-28, under the command line and the image set: docs/hardware.md 7h); `auto` carves the 48 MiB media pool
between the GPU pool and the boot framebuffer (both inside the 64 MiB the hosted kernel lets a task map), makes the
`droidvm,virtio-media` device `/arm-io/virtio-media-0` with its `media-host-pool`, and adds `droidvm-vt-paravirt=1`
to the guest's boot arguments, so the kernel's codec archive publishes iOS's paravirtualized VideoToolbox driver.
With the bridges on (a session) the encoder is the phone's MediaCodec through `bin/oneios-encoder` (`encoder: on:
mediacodec-helper backend, media pool 48 MiB at 0x... (4 sessions)`, then `decoder: on: mediacodec-helper backend, H.264, HEVC, VP9, AV1 (decoder-codecs=)` or `decoder: off ...`; `encoder: off: no bin/oneios-encoder in
the runtime (the MediaCodec helper)` when the runtime has none). With the bridges off (a PC boot) it is the stand-in
encoder inside xnuhost (`encoder: on: stand-in backend, ...`, then `encoder: the stand-in encoder (encoder=auto with
the bridges off: no phone): no MediaCodec; every frame is coded as it is (I_PCM), no compression`); `sim` is the
stand-in always, also in a session. `encoder: session N: HEVC WxH on <backend>` at each encoder session, and every
30 s while the device's worker wakes `media: 30 s: worker woken N: ...; 1 ms looks N` (2026-11-25; `log summary`'s
encoder part) ([hardware.md](hardware.md) section 7g, `runtime/bridges/encoder/README.md`).
The network (`wifi=` in `xnuhost.conf`, `--set wifi=...`): `auto`, the default, makes the phone's wlan0 the guest's
en0 (`wlan::prepare` of `runtime/bridges/wifi/wlan.rs`, [hardware.md](hardware.md) section 3): the `net` window's virtio-net device carries wlan0's
address in its configuration, its frames go to and from wlan0 by AF_PACKET, and the guest driver's station messages
(frames of type 0x88b5) go to nl80211 and the vendor's supplicant. It keeps what it changes on wlan0 (GRO,
`disable_ipv6`) in `/data/session/wifi.state`. No wlan0: one line (`wifi: off: no wlan0 ...`) and no `net` window.
`off` makes no network device; `tap` is the old route (a tap and `bin/oneios-net.sh`'s NAT), for a bench; `sim` is a
made-up radio for a boot with no phone (it also works with the bridges off): two networks, "OneiOS open" and "OneiOS
WPA2" (passphrase `password`), that the guest can scan and join, and no frames (`runtime/bridges/wifi/sim.rs`).
A bridge whose Linux side is missing logs one line and is left out. At a stop the motor is stopped, the Wi-Fi
bridge leaves its network and gives wlan0's settings back (`wlan::close`), and with `wifi=tap`
`bin/oneios-net.sh down` removes the tap's rules. Every virtio node carries its SPI as `interrupts` and as
`droidvm,intid` (the name UniXNU-droidvm's transports read).

Where UniXNU's RamBlock keeps the Data seed in RAM and changed pages in a store window, xnuhost has
Linux's page cache and a sparse file: the store is a raw image.

**Disks: where a request is served** (`src/virtio_blk.rs`; fix-widget-kill-loop, 2026-11-15). The guest's driver
(`kernel/patches/oneios-hosted/storage/OneiOSHostedDisk.cpp`) sends one request at a time per disk and polls for the
answer, and xnuhost serves reads and writes inside the notify, on the vCPU that wrote the register (a `pread` or
`pwrite` of the image: Linux's page cache). A **flush** was served the same way: `fdatasync(2)` of the 32 GiB
`data.img` ran on the vCPU until the phone's file system had written every dirty page of the store out, and every
APFS transaction, `F_FULLFSYNC` and `F_BARRIERFSYNC` of iOS (SQLite's commits, the atomic plist writes of cfprefsd,
chronod's timeline and snapshot archives) sends one; meanwhile the vCPU ran nothing else and took no interrupt. Now a
writable disk offers `VIRTIO_BLK_F_LATE_FLUSH` (bit 23, OneiOS's own: the top device-specific bit, which virtio-blk
leaves unused); a driver that accepts it gets its flushes served by the disk's flush thread (`xh-blk-flush`, a normal
thread), completed from there into the used ring, and waits for them asleep (`IOSleep(1)` between looks, 60 s before
it resets the disk; reads and writes keep the 10 us spin of a notify that answers at once). A reset of the device drops
a flush in progress. `blk-late-flush=0` (`--set`, `xnuhost.conf`) does not offer the bit: the flush on the vCPU, as
before; a kernel from before this change does not accept it, so it gets that too. The start line says which:
`disk: a flush of a writable disk runs on the disk's flush thread when the guest's driver asks for that (blk-late-flush=1)`.
What the flush itself costs is the same either way (the same `fdatasync`); what changes is that the guest keeps the
vCPU while it runs.

A lasting line per disk, once a minute while it is used: `disk N: 60 s: reads R (M MiB, T ms, slowest S ms), writes W
(M MiB, T ms, slowest S ms), flushes F (on its thread|on the vCPU: T ms, mean A ms, slowest S ms)` (N as in the start
line `disk N: PATH, ...`). Reads and writes are the time the vCPUs spent in the host for them (a read-only image's
includes its chunk checks), the flushes the `fdatasync`'s own time. On the phone the Data store's line says how often
iOS flushes and how long the phone's storage takes for it. A second, coarser line comes from `src/blk.rs` itself: every 30 s
per disk with requests, `disk NAME: 30 s: reads R (M MiB), writes W (M MiB), flushes F in T ms (max S ms)`, at the stop
the same `since the start`, and the first 16 flushes of 500 ms or more as they happen (`disk NAME: a flush took N ms`).
The `blk.rs` flush counts and times count every `fdatasync`, whichever side (vCPU or flush thread) ran it.

## 2.8 Display and input: the choice

- **Default `shm`.** In a OneOS takeover session One UI's surfaceflinger and composer keep running and
  hold the panel (`oneos/interface.md` section 4), so KMS is not available and the only way to the glass is
  a root SurfaceControl layer, which needs the framework's classes (OneOS draws its boot status that way,
  with a dex run by `app_process`). xnuhost therefore keeps the frame in a memfd and serves it on
  `<session>/display.sock` (`SOCK_SEQPACKET`): `hello {"XHD1", width, height, stride, format}`
  with the memfd as `SCM_RIGHTS`, then `flush {"XHDF", x, y, w, h}` per changed rectangle. The helper sends one
  message the other way, straight after it connects: `panel {"XHDP", width, height, hz, flags}`. The helper that
  owns the layer and copies from the memfd is `runtime/display` (`bin/oneios-display`, started by the fork's
  switch on One UI's side; its README has the phone test).
- **Direct frames: one copy a frame on the host, not two.** The guest's display driver scans out the compositor's
  own surface (`SET_SCANOUT_BLOB` of a guest blob, then a whole-frame `RESOURCE_FLUSH`; its swap statistics count
  these as `copy`, but the guest copies nothing). Before, xnuhost copied that surface into the memfd (18 MB a frame
  at 1440x3120) and the helper copied the memfd into its layer's buffer. A helper that sets `flags` bit 0 (the
  current one does, `--no-direct` turns it off) is sent `memory {"XHDM", RAM bytes low, high, slots, slot bytes}`
  with the RAM memfd and a table memfd once the RAM is mapped, and maps both read-only. Each flush of a blob
  scanout in B,G,R,X/A is then `frame {"XHDS", slot, seq low, seq high, 0}`: that slot of the table (4 of them) has
  the frame's offset, stride, size, changed rectangle and its segments as RAM memfd offsets, and the helper copies
  the rows from the guest's pages straight into the layer's buffer. xnuhost copies nothing. The guest's flush is
  answered when the helper sends `done {"XHDA", seq low, seq high, flags, 0}`: once the frame is in the helper's own
  snapshot, before it posts the buffer (since 2026-11-23; after the post before, `docs/gpu.md` 2.5), so the guest
  does not draw into a surface that is still being read (`virtio_gpu.rs` holds the reply on the fence list, as the
  display's: ctx 0). A helper that does not answer within 100 ms is answered for. One that leaves, or a newer
  helper, has its frames answered at once. `done` flags bit 0 (a frame it could not copy) turns direct frames off
  for that helper. 2D resources, a scanout outside RAM or of another format, and a helper without the flag use the
  memfd copy as before. `display-direct=0` (command line or `xnuhost.conf`) turns direct frames off for xnuhost.
  Every 10 s with frames the log has `display: 10 s: N frames copied by the helper from guest RAM (its
  answer: mean X ms, max Y ms; ...), T not answered within 100 ms, C flushes of xnuhost's own copy` (until 2026-11-23
  "posted to in the layer: mean X ms", the same measure: the frame sent to the helper's `done`). The segments'
  offsets are offsets in the RAM memfd, counted from the file's offset 0: the session (`src/session/board.rs`) gives `display::set_ram` the
  address of offset 0 (`fd_phys`, `src/mem.rs`) and the file's length up to the window's end (`head + size`).
  The window starts `head` bytes into the file (16 KiB on the phone, fix-ram-hugepages), so it is not
  `phys`. Until 2026-11-22 the C `main.c` passed `g_mem.phys`: the helper read every page of a frame 16 KiB too
  low, from another guest page, and the screen showed narrow stripes of other memory that flickered (runtime 0.1.13
  to 0.1.15; the direct path was written on 11-11, before the head existed, and merged on 11-20 without a phone run).
  Fixed and checked on the phone on 2026-11-22: the picture is correct, and the helper's 10 s line shows only the
  changed rows copied (24-43% of the rows while iOS moves, 15 of 99 frames unchanged on a still screen; before the
  fix 100% of the rows of every frame, because the wrong pages kept changing). Since 2026-11-22 the helper reads a
  frame's pages once, as soon as `XHDS` comes: each tile into the cache, hashed there, and copied on into its own
  snapshot of the picture only when it changed (`Snapshot`, `runtime/display/src/xhd/snapshot.rs`; `struct xhd_snapshot` of `xhd.h` in the C). Then it waits
  for surfaceflinger's buffer and fills it from the snapshot. Since 2026-11-24 (fix/frame-path) the two are threads of their own
  (`runtime/display/src/xhd/run.rs`): a reader takes the messages, reads each frame into the snapshot and answers at
  once, and the poster waits for the buffer, fills it from the snapshot and posts the newest picture; before, one loop
  read the next frame only after the post (its start 5.5 ms late on the phone, 2026-11-23). `display-post=serial`
  (docs/switches.md) gives the old timing back: xnuhost sends `options {"XHDO", flags, 0, 0, 0}` after the hello with
  bit 0 set, and the reader reads nothing more until the last change is posted; a helper older than the message
  ignores it. Bit 1 (`OPTION_PRESENT_AHB`, `display-present=ahb`, the default since 2026-11-25, so the message now goes at
  every start unless `display-present=window` and `display-post=apart`): the poster posts into three write-only
  AHardwareBuffers on a child of its layer instead of locking the layer's window (`runtime/display/src/xhd/present.rs`,
  `runtime/display/README.md` "Write-only buffers"); a helper older than that bit keeps the window. `XHDS`'s fifth word is xnuhost's send time (the low 32
  bits of `CLOCK_MONOTONIC` in us), and the helper's 10 s line says how long after it the read began. The guest does
  not draw into a surface while the helper reads it: the guest's display driver completes the swap for the
  compositor once the flush is posted (`DroidVMVirtioGpuDisplay.cpp` `droidvm_virtio_complete_on_post`), but it
  lands that frame (waits for the flush's answer, held here until `done`) before it posts the next one, and the
  compositor needs that next swap before it draws into the surface again. The glitch seen on UI changes on
  2026-11-22 ("it glitches and updates") was Android's copy-back, not the read: the helper locked only the changed
  rectangle, and `Surface::lock` copies back from the last buffer a region that loses changes once the queue has
  three buffers or more (`runtime/display/README.md`, "The layer's buffers"). xnuhost's own copy never had it,
  because the guest flushes its whole surface and every post was whole. Now the helper locks the whole buffer and
  fills what that buffer lacks itself. Why not zero
  copies: surfaceflinger takes `AHardwareBuffer`s, and the NDK cannot wrap a udmabuf of guest pages as one (a
  gralloc handle would have to be forged), and the guest's surfaces cannot be made gralloc buffers either, since the
  guest allocates them in its own RAM. Droid-VM's host does one GPU blit instead, with a Vulkan dma-buf import that
  needs the Turnip driver its app ships (`plans/DISPLAY_PIPELINE_DECOUPLING.md`); this phone's own Vulkan driver is
  not known to import a udmabuf. Tested on the PC (the C `tests/test_display_mode.c` with the helper's `xhd.c` on the
  other end, `tests/test_display.c`, the held flush in `test_xnuhost.c`; in Rust `src/display/tests.rs` with `oneios-display`'s xhd on the other end, `runtime/display/src/xhd/tests.rs`, `src/virtio_gpu/tests.rs`); not yet run on the phone.
  switch on One UI's side; its README has the phone test). Not run on a phone yet.
- **The frame's pixels** (`display-format=`, `--display-format`; `include/xnuhost/pixels.h`, kept for the kernel's C; xnuhost and the helper use its mirror `xh_core::pixels`, `runtime/core/src/pixels.rs`, which a test checks against the header; the C helper
  included it too):

  | `display-format` | hello `format` | Bytes a pixel | What the numbers are |
  |---|---|---|---|
  | `bgrx` (default) | 1 | 4 | B,G,R,X, 8 bits, sRGB-encoded, sRGB primaries: iOS's `BGRA` framebuffer (QuartzCore composites this display in sRGB, so Display P3's colours are clipped in the guest) |
  | `rgba16f` | 2 | 8 | R,G,B,A IEEE half floats, linear light, sRGB primaries, extended range (below 0 and above 1: colours outside sRGB, EDR): iOS's `RGhA` framebuffer, Android's `RGBA_FP16` with the dataspace `SCRGB_LINEAR` |

  With `rgba16f` xnuhost adds `oneios-display-wide=1` to the kernel's boot arguments (unless they have it), and the
  guest's display hands half-float surfaces to the virtio scanout as they are, in xnuhost's own scanout format
  `XH_VIRTIO_GPU_FORMAT_RGBA16F` (`0x52476841`, IOSurface's `RGhA`: virtio-gpu has no half-float format). The device
  takes that format in `RESOURCE_CREATE_2D` and `SET_SCANOUT_BLOB` (8 bytes a pixel, the stride a whole number of
  them) beside the eight 8-bit ones, and writes every flush in the frame's own format: half floats copied, 8-bit
  pixels (the boot console) decoded to linear light, and on a `bgrx` frame half floats encoded to sRGB and clamped.
  The log says `display: the frame's pixels: ...`. `rgba16f` needs `--display shm` (KMS takes 32-bit pixels), and
  `oneios-tool kernel display-capture` (PC) reads both (a half-float frame as sRGB, clamped). Host-tested (the C `make test`, now `src/virtio_gpu/tests.rs`: the 2D and blob paths, a pixel split
  between two blob segments); not run on a phone. Whether iOS then renders half floats is the Metal plug-in's
  (`userland/metal/DisplayWide.inc`, built on the Mac).
- **The mode is the one surfaceflinger runs the panel in.** The guest's frame (the boot framebuffer, the virtio-gpu
  scanout, `display.sock`'s hello, the touch range) is decided in this order, and each configured value wins on its own:
  1. `--width`, `--height`, `--hz`, else `width=`, `height=`, `hz=` in the image set's `xnuhost.conf` or its
     `overlay/userland/xnuhost.conf`. With all three given, the panel is not asked at all.
  2. In a session on the `shm` back end, the helper's `panel` report: xnuhost listens first, waits up to 10 s for the
     helper to connect and 8 s for the report, and only then makes the frame. The helper's `--takeover` asks for the
     panel's native mode first, so this is that mode, or the active one if surfaceflinger refused. The S24 Ultra in
     QHD+: 1440x3120 at 120 Hz.
  3. The largest mode of the connected built-in panel's connector in `/dev/dri/card0` (LVDS, eDP, DSI or DPI only).
     The Virtual (writeback) connectors report "connected" with modes up to 5120x2560, and DSI-1's list need not hold
     the mode One UI runs, so this is a fallback.
  4. `panel-fallback=WxH[@HZ]` where given, else 1440x3120 at 120 Hz (the S24 Ultra's), also what a bench run (whose host
     display is a monitor) assumes, without waiting. On a phone with another panel (the S25's, A56's and A55's 1080x2340) the
     S24 default made a frame of 1.78 times the panel's pixels, scaled down at every flush for the whole session; the
     device's own `panel-fallback=` makes it the panel's size. A rate-less report takes the fallback's rate.

  The log says which: `display: the mode is the configured one ...`, `display: the display helper reports the panel at
  1440x3120, 120 Hz`, `display: the built-in panel's largest DRM mode is ...`, or `... were not read (...): 1440x3120 at
  120 Hz assumed` (with `(panel-fallback=)` or `(the S24 Ultra's; panel-fallback= sets another phone's)` after it), then `display: shm, guest frame 1440x3120 at 120 Hz, @3x (480x1040 points)`. The stride of the frame
  is the width times 4 (5760 bytes; 8 with `display-format=rgba16f`); the `stride` in the helper's `first frame posted` line is the layer buffer's, in
  pixels, and is whatever gralloc aligned the width to. Tested on the PC against a stand-in helper
  (the C `tests/test_display_mode.c`, now `src/display/tests.rs`); not yet run on the phone.
- **The UI scale** is `scale`: 3 (default, 480x1040 points) or 2 (720x1560 points), from `--scale`/`--set
  scale=`, else `xnuhost.conf` of the image set, else its `overlay/userland/xnuhost.conf` (the userland hook's),
  else 3. The pixels are the same either way. One value goes to every place that states it:

  | Place | What reads it |
  |---|---|
  | `/chosen display-scale` (and `display-rotation` 0) | MobileGestalt's `main-screen-scale`; the display driver checks it |
  | `/product artwork-scale-factor` | the artwork scale (the identity tree's 3 is replaced) |
  | `/chosen/xnuhost display-width`, `display-height`, `display-scale`, `display-hz` | the mode as xnuhost has it, for the hosted kernel |
  | boot arguments `offline-legacy-unit-scale=N`, `sheng-vsync=HZ`, `sheng-vsync-fixed=1` (when `hz > 60`) | the display driver: its scale policy; the vsync tick and the refresh properties. Added unless the command line has them (`sheng-vsync-fixed=0` explicitly opts into `sheng-vsync-min..HZ`) |
  | `/chosen text-fixups` | for 3 only, and only for builds 24A446 and 24B156 (`config::SCALE_FIXUPS_3X`, the same function at each build's offset): two fixups of QuartzCore's `-[CADisplayMode preferredScale]`, which answers 2 on its own (`kernel/patches/oneios-hosted/display/README.md` "Scale"). `--set scale-fixup=0` leaves them out; `--text-fixup FILE,OFFSET,ORIGINAL,REPLACEMENT` (repeatable) adds others |

  `/product artwork-device-subtype` stays the identity's (2868). The Data seed's `identity.expect` holds the
  scale the image was built with; a `--set scale=` that differs from the image's makes `oneios-mg` report it.
- **`drm`.** Direct KMS: DRM master on `/dev/dri/card0`, the connected panel's largest mode (then the fastest, then
  the preferred one; up to 256 modes read, since the kernel copies none of a list that does not fit), up to four dumb
  buffers (buffers 2 and 3 are optional spares, so 2- and 3-buffer drivers still work), an initial synchronous atomic
  modeset (`DRM_CLIENT_CAP_UNIVERSAL_PLANES` + `DRM_CLIENT_CAP_ATOMIC`, `DRM_IOCTL_MODE_CREATEPROPBLOB` for `MODE_ID`,
  and `DRM_IOCTL_MODE_ATOMIC | DRM_MODE_ATOMIC_ALLOW_MODESET` binding connector `CRTC_ID`, CRTC `ACTIVE=1` + `MODE_ID`,
  and the primary plane's `FB_ID`/`CRTC_ID`/`SRC_*`/`CRTC_*` — plus normalizing Qualcomm connector
  `frame_trigger_mode = default` (`0`, matching One UI on S24 Ultra so `prepare_for_kickoff` always waits for prior
  `PP_DONE` instead of `posted_start` overlapping mid-transfer) when present — falling back to legacy `SETCRTC` if
  atomic modeset is unavailable), and then pipelined non-blocking atomic commits (`Present::Atomic`).
  On the Galaxy S26 Ultra in iKernel mode, a final atomic `E2BIG` triggers one CRTC reset, active mode
  readback and plane-only retry. If that fails, initialization tries legacy `SETCRTC`. Both paths require
  verified exclusive use of the CRTC. A shared CRTC or incomplete connector inventory stops recovery.
  On Qualcomm
  `msm_drm` command-mode 2-LM panels (`E3_S6E3HAF_AMB679FN01`, `1440x3120x120xcmdHS`, `qcom,lm-split = <720 720>`,
  `has_src_split=1`), two hardware constraints gate `120 Hz` (`8.32 ms` TE): (1) SM8650's max MDP `core_clk` is
  `514 MHz`, so a single SSPP fetching `1440x3120` at 1 px/clk takes `8.64 ms` (`320 us` past TE #2, hitting
  `wr_ptr_line_count [3015 / 3120]` and forcing every active frame to `16.64 ms` / `60 Hz`); (2) DSI
  `qcom,mdss-mdp-transfer-time-us` is `7,533 us` out of `8,333 us` (only `800 us` margin before the next TE). Matching
  Samsung/QTI HWC (`libsdmcore.so` `SrcSplitConfig` + `libsdedrm.so`), `probe_atomic_modeset` inspects CRTC/plane
  `capabilities` blobs (`DRM_IOCTL_MODE_GETPROPBLOB`) and, when `has_src_split=1` and width is even `>= 1024`, pairs
  two independent physical SSPP planes (skipping SmartDMA virtual slaves with `primary_smart_plane_id=` and duplicate
  `xin_id`s, validated via `ATOMIC_TEST_ONLY | ATOMIC_ALLOW_MODESET`) covering `0..w/2` and `w/2..w` (`720+720`,
  normalizing `zpos`, `alpha`, `blend_op = opaque`, `multirect_mode = none`, `rotation = rotate-0`) so `wr_ptr_irq ->
  ctl_done_irq` drops to `~6.65 ms` (`1.67 ms` ahead of TE #2). Combined with `frame_trigger_mode = default` (`0`)
  during modeset and pipelined
  `DRM_MODE_ATOMIC_ALLOW_MODESET | DRM_MODE_ATOMIC_NONBLOCK` (`0x600`) updating both planes' `FB_ID` + Qualcomm CRTC
  `output_fence` (`CRTC_PROP_OUTPUT_FENCE`, signaling at `ctl_done_irq` / `PP_DONE` once SDE SSPP has completely
  finished reading the buffer into DDIC GRAM — tear-free buffer release without `RETIRE_FENCE`'s premature `wr_ptr_irq`
  wakeup, with `RETIRE_FENCE` as fallback; `max_inflight = 2`, NO `OUT_FENCE_PTR` and NO `PAGE_FLIP_EVENT`), Commit N+1
  enters hardware ahead of TE while Commit N transfers so scanout sustains `120 Hz` (`8.33 ms`). Using
  `ATOMIC_ALLOW_MODESET` on Qualcomm `msm_drm` requests the 120 Hz mode when One UI left the panel in a 30 Hz or
  60 Hz mode. If `/sys/class/lcd/panel/vrr` still reports a lower configured rate
  after the first modeset (for example if DRM's cached CRTC mode already matched via `drm_mode_equal`), `drm_init`
  performs a same-resolution alternate-rate bounce (`bounce -> target`) so `dsi_display_set_mode` reprograms the DDIC to
  the target refresh rate. On non-Qualcomm atomic drivers without connector `RETIRE_FENCE`, `Present::Atomic` falls back
  to CRTC `OUT_FENCE_PTR` (`ATOMIC_NONBLOCK`, `max_inflight = 1`) or `ATOMIC_NONBLOCK | PAGE_FLIP_EVENT`
  (`max_inflight = 1`). All KMS commit ioctls (`ATOMIC`, `PAGE_FLIP`, `SETCRTC`) run on `xh-drm-flip`
  (`drm_events_main`) **without holding `Mutex<Drm>`** (reserving the buffer as `Chain.submitting` while unlocked),
  polling `Arc<OwnedFd>` `sync_file` fences / `drm_fd` alongside `drm_wake` with zero fd leaks and zero timer wakeups
  while idle; `xh-drm-copy` only picks a free buffer, runs the 4-strip parallel copy (~2 ms), marks it `ready`, wakes
  `xh-drm-flip` when a commit slot is open, and returns immediately so the guest's flush never stalls behind `msm_drm`
  commit waits. With 4 buffers (`front` + up to 2 pipelined in-flight commits + 1 `ready`/free copy buffer),
  `xh-drm-copy` never waits for a buffer (`waited == 0`). If atomic capabilities,
  plane/property lookup, or a commit fails permanently (non-`EBUSY`), it logs once and steps down cleanly to legacy
  `PAGE_FLIP` with `DRM_MODE_PAGE_FLIP_EVENT` (where `xh-drm-flip` polls `drm_fd` for `DRM_EVENT_FLIP_COMPLETE`), then
  `SETCRTC`, then `DIRTYFB`. A frame written while one is ready
  replaces it (a mailbox: that one is never shown). Each buffer
  copies the frame's damage plus whatever it missed while the others were written (`display.rs` `Chain`). A
  B,G,R,X/A blob scanout's frame is handed to the
  copy thread (`xh-drm-copy`; `display::post`, as a direct display helper is handed one): the GPU device's command
  lane holds the flush's answer and goes on with the next commands (the render server's submissions) while `xh-drm-copy`
  copies the rows from the guest's pages straight into the buffer and answers. For large BGRX rectangles (`h >= 256` and
  `w * h >= 262,144` pixels, such as full `1440x3120` frames with mismatched strides), `blob_rows_bgrx` fans out across
  a persistent zero-allocation 4-strip copy pool (`xh-drm-copy` plus three worker threads `xh-drm-cp1..3`, all
  non-realtime `SCHED_OTHER` with the UI `uclamp.min = 384` hint, matching One UI Hyper `UCLAMP_MIN_BOOST` 350-400), falling back to single-threaded copies for small
  dirty rects. A half-float scanout and the 2D device
  are copied on the lane, also straight into the buffer (`display::scanout_write`). Synchronous DRM writes
  (`scanout_write` and `display::flush`) serialize on `drm_write` and bump a monotonic queue generation in `DrmQueue`,
  superseding any untaken or in-flight-popped older `DrmJob` (keeping its damage rect and retiring its flush) so an
  older BGRA UI frame can never flash over a newer half-float (Camera/HDR) or 2D frame. One copy a frame either way,
  and the flush never waits for a vblank. Since 2026-12-10 the copy thread also hashes the guest's scanout in 64x64
  tiles (`virtio_gpu::blob_tile_hashes`, excluding row padding and splitting eligible frames across the four copy-pool
  threads). If the frame cannot be split across workers, the display takes the whole-frame copy path without hashing.
  The guest's flush rectangle is only a hint. With a valid baseline, an identical hashed frame is neither
  copied nor flipped (its flush is still answered and counted as skipped); local changes copy only their tiles
  (`display/damage.rs`). Each target buffer takes the union of damage since it was last written. If at least half the
  frame is dirty and the gap is under 40 ms, the next 24 close-spaced frames bypass hashing and take the whole-frame
  path even if their pixels are identical. A gap of 40 ms or more ends the bypass early. The first successful hashed
  frame after bypass is copied whole to rebuild the baseline before the next tile comparison. A
  synchronous `drm_sync_frame` (console, 2D, Camera) bumps `Drm::damage_epoch` and costs the next copied frame one
  whole-frame copy; so does the last step down to `DIRTYFB`, because the frame that step drops was never shown. The
  same 10 s line ends with `damage: N% copied, M frames skipped`, and `DIRTYFB` copies the stale set rectangle by
  rectangle instead of as one bounding box (only `scanout_write`/`flush` keep one rectangle). On the guest side (`OneiOSDisplay.cpp`), `droidvm_virtio_complete_on_post`
  now defaults to `0` (`oneios-complete-on-post=1` opts back in) because live S24 Ultra logs showed `backboardd`
  rotates 2 framebuffer surfaces (not 3), so retiring on post let the GPU overwrite Surface 0 while `xh-drm-copy` was
  mid-copy; `droidvm_virtio_present_pipeline` stays on, so Surface 1 still renders in parallel at 120 Hz, and
  `staged/display.rs` guards the scanout worker's idle `IOLockSleep` with `&& !inFlight` so an un-retired posted frame
  immediately loops back to `land()` (~2 ms) instead of deadlocking `IOMFB::swap_wait_gated` for 5 s. The copy's
  line is `display: 10 s: flushes N, copy mean X us max Y us (Z MiB)`, and `drm_copy_main` reports its copy+flip
  answer time into `frame: 10 s:` (`the helper's answer`). With two buffers a frame waits for the flip before it, as
  before. Each `PAGE_FLIP` tags `user_data` with a monotonic sequence number and `xh-drm-flip` ignores stale
  `DRM_EVENT_FLIP_COMPLETE` events with nonmatching `user_data`. A flip without completion at 50 ms is counted as
  late but keeps both the previous front buffer and the target pinned. If there is still no completion at 1 s,
  or the event source fails, the runtime returns to Android without reusing either. An EBUSY (a commit of the driver's own, which sends no event) leaves the frame ready and retries after 4 ms (or sooner
  if a prior flip event arrives), and `drm_show` wakes `xh-drm-flip` whenever a flip is queued so its deadline is
  always armed. On Samsung LTPO panels, `drm_init` reads `/sys/class/lcd/panel/{vrr,vrr_lfd}` once for the
  initial mode and normal LFD policy (`display: panel VRR:`). The control link's `display.vrr` is true for a
  variable normal range, false for a fixed one and unknown without a valid mode and range. Neither field
  measures physical refresh. The [SM-S928 block format](hardware.md#s24-ultra-panel-policy-boot-35)
  stays read-only, including during AOD and wake. Only a single legacy inline `client=disp, scope=normal`
  divider row with zero scalability and valid mode and range is eligible for automatic cap clearing.
  After a successful write the cached range is invalid and `display::close` restores the saved request.
  `ONEIOS_DISPLAY_VRR=off` or `display-vrr=off` disables those legacy writes. On
  `display::close`, `Drm.closed` is set before `DROP_MASTER` and `xh-drm-flip` is woken to exit cleanly so neither the
  flip nor copy thread issues KMS ioctls after master hand-back. Only a flip
  the driver refuses for good steps down, once and logged: to a `SETCRTC` a frame (a whole commit, which a
  command-mode panel needs [I]), then to one buffer with `DIRTYFB`. `display: KMS WxH@HZ on connector C, crtc K (N
  buffers: ...)` at the start. The periodic KMS line lists queued copies, successful commit calls, driver
  completions, replaced frames, stale/unsolicited flip events, wait counts and the actual window in seconds.
  Estimate DRM presentation FPS from completions divided by that window, not from queued copies or successful
  commits. Only matching flip events or signalled out-fences are counted; timeouts, fence poll errors,
  SETCRTC and DIRTYFB provide no confirmed count. A fence/event is a driver signal, not an optical measurement.
  For experiments on Qualcomm DRM, set `ONEIOS_DISPLAY_SCALE=1` in the xnuhost environment to let the atomic
  primary plane scale an independently configured, smaller guest frame of the panel's exact aspect ratio
  (for example, 720×1560 to 1080×2340). This does not select a smaller guest resolution or change the refresh
  rate. With the flag unset or when the driver refuses the atomic setup, the normal centered frame is retained.
  This option still copies pixels; experimental DMA-BUF scanout from guest pages is not included. The PR's
  Samsung S25 test kernel rejected that import, and guest buffer ownership through KMS retirement was unverified.
  The commit p50/p95/max is the time in the unlocked KMS ioctl; flip/interval timing helps detect pacing stalls
  (interval p50/p95/p99). Also note that
  `gpu3d_kgsl/policy.rs` only widens the frame budget above `8333 us` (120 Hz) when the render interval exceeds
  `SLOW_INTERVAL_US` (`35 ms`, ~28 fps idle/still screens) so active 44-63 fps swipes stay at TOP clock instead of
  dropping to Governor mid-swipe.
  Until 2026-11-28 the flush copied the guest's rows into xnuhost's frame, then the frame into the back buffer, and
  first waited for the flip before it, all on the GPU device's command lane under its lock: the render server's
  next submissions, queued behind the flush, waited for two 17.9 MB copies and up to a vblank (v0.1.40 session of
  2026-11-27: "flush -> the next frame's first GPU submission" 16.8 ms at the median, 23-34 frames a second on the
  120 Hz panel). Host-tested (`cargo test -p xnuhost --lib`: `display::tests::kms_chain_*`, `kms_copy_frame_rect`,
  the KMS case of `virtio_gpu::tests::three_d`), not yet booted. For a session in which surfaceflinger and the composer are stopped
  (`session-mode=takeover`, `display=drm`). Until 2026-11-27 the first EBUSY (two flushes inside one vblank) turned
  flipping off for good and left only `DIRTYFB` into the scanned buffer; and `config::Config::finish_with` dropped
  `display=` (and `display-present=`, and `touch-exclusive=0` in takeover) read from the image's `xnuhost.conf` /
  `overlay/userland/xnuhost.conf`, so a takeover boot with `display=drm` in `xnuhost.conf` stayed on `shm` while the
  switch skipped `oneios-display` (black panel; `display: no helper connected within 10 s`). `display::init` also now
  passes the KMS mode's refresh rate (`vrefresh`, else `clock / (htotal * vtotal)`) instead of 0. Both fixes are
  host-tested (`cargo test --lib config::`, `cargo test --lib display::`), not yet booted.
  What is still open (atomic commits, panel power, a boot picture, the real vsync):
  [plan-ios-first-session.md](plan-ios-first-session.md) section 2.1.
- **`none`.** Frame in memory only.
- **Input** is read from evdev directly and not grabbed, so the switch's Volume Up + Volume Down watcher
  keeps working beside it. The guest's side is `kernel/patches/oneios-hosted/hid` (`docs/hardware.md` 7b).
  - **Scan time.** The touch device's events are read on `CLOCK_MONOTONIC` (`EVIOCSCLOCKID`, which is a property of
    xnuhost's open file only). Before each touch frame's `SYN_REPORT` xnuhost sends `EV_MSC` / `MSC_TIMESTAMP`: the low
    32 bits of the frame's kernel time, as ticks of `CNTVCT_EL0` (the guest's `mach_absolute_time`). The guest stamps
    the frame's HID report with it. `--input-script` sends the time each frame is sent.
  - **`SYN_DROPPED`** (the kernel's buffer for xnuhost overflowed): the events up to the next `SYN_REPORT` are dropped,
    the device's state is read again (`EVIOCGMTSLOTS`, `EVIOCGKEY`, the current slot), and the difference from what the
    guest was sent goes to it: first a frame of the lifts, then a frame with the contacts that are down. Before this a
    lift lost in the drop left a finger down in iOS. Log line: `input: touch: events dropped by the kernel ...`.
  - **Backlog motion coalescing and swipe-start preservation** (`src/virtio_input.rs`, ported 2026-11-29 from
    `Clysmic590/OneIOS-s25plus` `b927befa`/`58d61195`; host-tested in `test_input_coalescing`, not yet booted): when the
    guest falls behind and >1 complete report is queued, two consecutive complete multitouch motion reports coalesce
    (keeping the newer) only when both have identical event codes in the same order, identical `ABS_MT_SLOT` values, and
    exclusively motion fields (`ABS_MT_POSITION_X/Y`, `ABS_MT_PRESSURE`, `ABS_MT_TOUCH_MAJOR`, `MSC_TIMESTAMP`). Key
    events (`BTN_TOUCH`, side keys), contact down/lift lifecycles, partially drained reports, S Pen / motion-sensor
    reports, and the first motion report after touch-down (`first_motion_end`, so edge-swipe start is never lost) stay
    strict FIFO.
  - **Batched virtio-input report interrupts & input reader priority** (`runtime/core/src/virtio.rs`,
    `src/virtio_input.rs`, `src/input.rs`; host-tested in `drain_batches_full_report_before_single_interrupt`, not yet
    booted): `drain()` writes every event of a report (through `SYN_REPORT`) into the used ring with `push_quiet()` and
    raises a single queue interrupt via `signal_queue(0)` at the end of the batch so the guest never wakes mid-report,
    and the `xh-input` reader thread runs at normal CFS nice `-5` (never realtime) to avoid multi-millisecond evdev read
    delays under vCPU saturation.
  - **Power-key autorepeat dropped** (`src/input.rs`, ported 2026-11-29 from `Clysmic590/OneIOS-s25plus` `e5b1ccdc`;
    host-tested in `power_key_autorepeat_dropped`, not yet booted): Linux `KEY_POWER` autorepeat events (`value == 2`)
    are dropped rather than forwarded to iOS; press (`1`) and release (`0`) pass unchanged.
  - **Timing log**, one line when the last finger lifts: `input: touch: N frames in T ms, C contacts, a frame every
    a..b ms; read x/y/z us after the scan (min/avg/max)`, then `; K frames waited for the guest's buffers` when the guest
    had posted no buffers at a frame's end, `; merged M` for queued motion reports coalesced during the gesture, and,
    for a touch-down after 100 ms without a guest frame, `; the guest's next frame F ms after the touch-down` (the end is
    `input::frame_shown`, called by `display::flush`).
  - The filter (`feed`, `src/input.rs`) is portable and has its own host tests (`filter`, `power_key_autorepeat_dropped`,
    `touch_log_reports_merged_counter` in `src/input/tests.rs`): the events that pass, power-key autorepeat filtering,
    scan time, the resync of slots and keys after `SYN_DROPPED`, the still-screen timing, and the `merged` counter.
- **The touch IC's power state** is the brightness bridge's (`runtime/bridges/brightness/README.md`, "The touch IC
  follows the display"): Samsung's IC is off while the panel is blank and One UI's input HAL, which wakes it, is
  not there in a session. The bridge writes `/sys/class/sec/tsp*/enabled` (`sec_touchscreen` only): `2,0`, `2,1`
  at its start, at every iOS display on (after the backlight), at every press of the power key (`input.rs` calls
  the hook `input::set_power_key` gives it, which `src/session/bridges.rs` points at the bridge's `Bright::key`), and at the stop; `1,0`, `1,1` before the
  backlight when iOS turns its display off (its framebuffer's power request, `OB_BRIGHT_POWER`, hosted `0069`). A
  brightness of 0 no longer sleeps it (since 2026-11-14). `touch-sleep=0` (`--set touch-sleep=0`, or the
  image's `xnuhost.conf`) keeps the IC awake at a display off (it sets `ONEIOS_TSP_OFF=0` for the bridge). After a SIGKILL of xnuhost
  the IC is woken by One UI's own input HAL when the return brings the framework back.
- **Hardware double-tap to wake**: supported OLED Samsung Takeover profiles (S23, S24 Ultra, S25/S25+/S25 Ultra,
  and Snapdragon S26/S26 Ultra) forward the selected native `sec_touchscreen`'s `KEY_WAKEUP` press only when that
  evdev node advertises it and the guest display is off. The physical model, board and SoC must match the profile;
  the established SM-S928B path tolerates missing board/SoC details. The bridge does not look for taps in normal
  touch events or turn on firmware gestures. It sends one power-key press/release to wake, not unlock, the guest.
  None of the touch controller's existing sleep/wake operations change. Use `touch-wake-gesture=0` to disable the
  bridge; forcing the switch on cannot add a missing hardware capability. For other profiles or Hosted sessions it
  stays off. The log's native touchscreen wake-support line proves the bridge armed, not that the controller
  emitted a wake event; that requires locking and tapping on the phone.
- **`--input-script FILE`** (`input-script=FILE`; `src/input_script.rs`, whose head has the format): touches and
  key presses from a text file, on the same virtio-input device, for a host with no touchscreen (the PC under
  qemu) and for repeatable checks. `abs` lines give the device its axes before the guest starts (a device
  without `ABS_MT_POSITION_X/Y` is not a touch screen to the guest), `ready` waits for the guest's driver
  (the virtio transport's `ready`: DRIVER_OK), then `tap`, `swipe`, `key`, `ev`, `wait`, `repeat`.
  `tools/input-demo.script` is a 1440 x 3120 panel with a tap, a swipe from the bottom edge and the three side
  keys, repeated. It runs beside the evdev reader, or alone with `--no-input`. Its events go through the panel's filter
  (`input.rs` `feed`): each frame's end gets `EV_MSC` / `MSC_TIMESTAMP` with the time it is sent, and each scripted
  gesture gets the `input: touch:` line with its touch-to-frame time, so the latency can be measured without a finger.
  The filter passes the three side keys, and Home (`KEY_HOMEPAGE`) and the ringer (`KEY_MUTE`) for a host that has them.
- **`session/ready` (the ready rule, since 2026-11-15)** is created at the guest's first frame of its own **that
  shows something**, or `ready-content-wait` seconds (default 120, `--set ready-content-wait=N`, 0 to 480, or the
  image's `xnuhost.conf`) after its first frame of its own when every frame was black, or by the `ready` host call.
  The guest's display driver also presents the boot framebuffer (the console, and later a blank or CPU-copied frame
  drawn there): a flush of a resource whose backing starts at `boot_args.Video`'s address is shown but never counts,
  lit or not (`virtio_gpu.rs` `frame_shown`). "Shows something" is `xh_core::pixels::lit` (`runtime/core/src/pixels.rs`; `xh_pixels_lit` of `include/xnuhost/pixels.h` in the C): a grid
  of every 16th pixel of every 16th row (90 x 195 = 17,550 pixels at 1440x3120, not the 18 MB frame) with one of R, G,
  B above 16 of 255 (half floats through the clamp to 8-bit sRGB); a lit 16x16 area is always seen. A frame the display
  helper copies itself (the direct path) is sampled on the same grid where it lies, in the guest's pages (`blob_lit`,
  2026-11-22): before that the check read the display's own buffer, which a direct frame never reaches, and every
  session with direct frames waited the whole `ready-content-wait` (section 2.9b). The check runs on
  each frame of the guest's own until ready, on the device's thread, before the frame goes to the display helper (so
  `session/ready` is there when the helper sees the frame); the timeout is checked by the main loop's 100 ms tick, so
  an iOS that draws one black frame and nothing more is still ready. `ready-content-wait=0` is the rule before
  2026-11-15 (ready at the first frame of its own).
  **Why:** the first frames of the guest's own are backboardd's and black. On the phone (main 3233fed, 2026-11-15)
  `guest ready: first frame` came at +133 s with such a frame, the OneOS boot screen ended, and the panel stayed
  black, as if off, until iOS drew its Apple logo. Together with the display helper's hold (its first post waits for
  `session/ready`: `runtime/display/README.md`, "The OneOS boot screen and this layer") the boot screen now stays
  until iOS shows its logo.
  Log lines: `display: the guest's first frame of its own: all black; session/ready waits for one with content (up
  to N s)` (the time the old rule was ready), then one of `guest ready: first frame (it has content)`, `guest ready:
  first frame with content, T s and N frames after the guest's first (black) frame`, `guest ready: first frame, all
  black: no frame with content in N s after the guest's first (F frames); ready all the same (ready-content-wait)`,
  `guest ready: first frame (ready-content-wait=0: content not waited for)`, `guest ready: first frame (the kernel's
  ready call)`. All begin with `guest ready: first frame`, the marker the fork's boot stages, its Session logs
  screen and `oneios-tool` look for. Host tests (C names; in Rust `lit_frames` in `runtime/core/src/pixels.rs`, `ready_rule` in `src/ready.rs`, `two_d` in `src/virtio_gpu/tests.rs`): `test_pixels_lit` (an all-black frame with and without the X byte,
  a console's rows of text, one lit pixel on the grid, one off it, the level at and above 16, a 16x16 block at
  every place, half floats), `test_ready_rule` (lit at once, black then lit, the timeout by a frame and by the tick,
  0, the host call, once only, the key's range) and `test_virtio_gpu` (the console lit and not counted, the guest's
  black frame asked before its flush and asked again, a lit pixel, no question once ready).
  The main loop's copy of the boot framebuffer ends at the guest's first frame of its own, as before (it used to end
  at ready, which was that frame).
  **PC boot (2026-11-15, `--display shm`, qemu-aarch64, kernel.kc bf31eb0d, the PC image set, a seeded Data store,
  `display-capture.py` (now `oneios-tool kernel display-capture`) beside it):** its first picture, at +0.5 s, is the empty memfd, black: what
  the display helper posted before this fix, a second after it connected, over the boot screen. Then 2742 flushes
  of the black boot framebuffer (not counted). backboardd opened the framebuffer at +534.7 s, swap 1 at +576.2 s,
  `guest ready: first frame (it has content)` at +576.3 s, and the capture's next picture (577.1 s after its hello,
  26 colours) is the Apple logo on black. Under qemu the guest's first frame is already the logo, so the old
  rule and the new one were ready at the same frame there; the black frames before the logo are the phone's (its
  frames come through the GPU's blobs). The timeout path has run in the host tests only.

- **The pen** (`src/pen.rs`, spen 2026-11-15; `docs/hardware.md` 7f). Settings: **`pen=off`** (the built-in default; the S24 Ultra's host-table row gives
  `pen=auto` since 2026-11-28, under the command line and the image set: `docs/hardware.md` 7h) or `pen=auto`; `pen-rotate=auto|0|90|180|270` (the digitizer's frame turned clockwise onto the
  panel's; auto: 0 when the digitizer and the panel are both portrait, else 90, a guess for such a device; the S24 Ultra's IC is portrait, so 0: Samsung's driver reports the IC's frame unturned, `docs/hardware.md` 7f); `pen-mirror=1` (then mirrored
  left to right). These three settings come from the command line, else from the image set's `xnuhost.conf` or its
  `overlay/userland/xnuhost.conf`; until 2026-11-22 the image set's were read and then dropped (the C `xh_config_finish` did
  not copy them), so the phone's `pen=auto` never turned the pen on and no session had a `pen:` line. With `pen=auto`,
  xnuhost (with `input` on) calls `pen::lookup`: the default, `pen::lookup_evdev`,
  opens each `/dev/input/event0..63` read only and takes the best device with `BTN_TOOL_PEN`, `ABS_X/Y` and
  `ABS_PRESSURE` (more for `ABS_TILT_X`, `BTN_STYLUS`, `ABS_DISTANCE` and a name with "pen" in it, such as Samsung's
  `sec_e-pen`); never one with a side key or multitouch positions; never grabbed. Another hardware backend replaces the
  lookup with `pen::set_lookup` and its own function (a `LookupFn`; nothing else names a Samsung device). When a pen
  is found, or the input script has `pen-` lines, the board gets a **second virtio-input device, `/arm-io/input-1`**,
  named "OneiOS pen" (`BTN_TOOL_PEN`, `BTN_TOOL_RUBBER`, `BTN_TOUCH`, `BTN_STYLUS`; `ABS_X/Y` 0..32767, `ABS_PRESSURE`
  0..4095, `ABS_DISTANCE` 0..255, `ABS_TILT_X/Y` -90..90 degrees; `INPUT_PROP_DIRECT`), and `oneios-pen=1` is added to
  the guest's command line unless it has an `oneios-pen=` (so `--boot-args "... oneios-pen=0"` keeps the guest's side
  off). The pen's descriptor is read on `input.rs`' thread beside the others; its filter (`Source::feed`) turns each evdev
  frame into one sample in those units (in range, tip, side button, eraser end; pressure only while the tip is down; a
  hover height never 0, half way for a device without `ABS_DISTANCE`; tilt by its resolution in units per radian, else
  as degrees within +-90, else its range's end as 90; at most +-89), sends only the fields that changed and nothing for
  a frame like the last, and reads the state again after `SYN_DROPPED`. **Coalesced to the panel's rate** (spen-lag,
  2026-11-22: the S Pen sent about 480 frames a second, each a HID report and a stylus event, and backboardd took 100 to
  160 % of a CPU while drawing): an edge (in range or out, the tip down or up, the eraser end, the side button) goes at
  once with the newest position; any other frame goes when 8.33 ms (`XH_PEN_PERIOD_NS`, 120 Hz) have passed since the
  last send, by the frames' own kernel times (the read's time when a frame's is not within the last second); until then the newest is held and `input.rs`' poll wakes for it when its
  time comes (`Source::due`, `Source::tick`); the pressure sent is the most of the frames folded together while the tip
  was down. Hover motion within one guest pixel (`Source::set_panel`, the guest frame) is suppressed only while height
  and tilt remain unchanged. No `MSC_TIMESTAMP` on the pen's device (the
  guest's scan-time code is the touch screen's). Log lines: `pen: /dev/input/eventN "NAME": read only, not grabbed; x
  A..B, y ..., pressure ..., distance ..., tilt x ... (res R); keys: ...; turned D degrees (why)`, or `pen: none found:
  why`; `pen: the guest's pen device is /arm-io/input-1 (the host's pen); oneios-pen=1`; `pen: the first event from
  NAME`; per time in range `pen: in range T ms: F frames (H hovering, C touching), S strokes, pressure up to P/4095,
  height a..b/255 hovering, tilt x a..b y c..d degrees, the side button pressed B times; U unchanged frames not sent, C coalesced (at most one
  frame per 8.3 ms but the edges), K hovering frames moved under a pixel; N sent`;
  `; SW_PEN_INSERT V (Samsung: ...)` at the end of the device line and `pen: SW_PEN_INSERT V: the pen taken out of / put
  back in its garage` at each change (Samsung's driver: 1 with the pen out); once, `pen: key N from the pen's IC, not a
  pen key: its screen-off (AOP) mode ...` (the IC asleep; such keys are never passed on). With the host's pen xnuhost
  sets `ONEIOS_PEN_IC=1` before the brightness bridge opens: the bridge then wakes and sleeps the pen's IC
  (`/sys/class/sec/sec_epen/enabled`) with the touch IC (`runtime/bridges/brightness/README.md`). The script's lines
  (`pen-abs`, `pen-ev`, `pen-syn`, `pen-hover`, `pen-stroke`, `pen-button`, `pen-out`: the head of `input_script.rs`) go
  through the same filter; `tools/input-demo.script` has a hover, two strokes (a pressure ramp; a tilted even one) and
  the side button. Host tests: `src/pen/tests.rs` (`test_pen` of `tests/test_xnuhost.c` in the C).
- **Sensors** (`src/motion.rs`, `runtime/bridges/sensors`, fix/sensors-als 2026-11-25; `docs/hardware.md` 7i). Settings:
  `off` (no socket opened, as before), **`sensors=auto`** (the default since 2026-11-25, the owner: every new fix on; with no hub it is the old path) or `ssc`; `sensors-hz=5..200` (50: the
  accelerometer's and gyroscope's rate; the magnetometer's at most 25); `sensors-light=auto|0..7` (which of the hub's
  light sensors). From the command line, else the image set's `xnuhost.conf` (`overlay/userland/xnuhost.conf` on the
  phone). With the bridges on and sensors not off, after the pen and before the GPU, the board opens the phone's sensor
  hub (`sensors::Hub::open`: QRTR's name server for QMI service 400, then each sensor's SUID and attributes, at most
  1.5 s per answer; discovery sockets close before the stream clients open). With an accelerometer and a kernel
  collection that has no `com.apple.driver.AppleSPU` member (`motion_allowed`, `session/board.rs`: with it in the collection v0.1.29 panicked
  at kernel start, "class AppleSPUHIDDevice is a duplicate"; `prelink roots` leaves it out since 2026-11-25, and v0.1.30
  gave no motion device at all; the line `sensors: motion: the kernel's AppleSPUHIDDevice (...)` or `sensors: motion:
  not given to the guest: KERNEL has com.apple.driver.AppleSPU, ...` says which), the board gets a **virtio-input device after the touch
  screen and the pen, `/arm-io/input-N`**, "OneiOS motion sensors" (`INPUT_PROP_ACCELEROMETER`, no keys; `ABS_X/Y/Z` the
  gravity vector, 256 per g, +-16 g; `ABS_RX/RY/RZ` 16 per degree per second, +-2000; `ABS_HAT0X/HAT0Y/HAT1X` 16 per
  microtesla with a magnetometer), and `oneios-motion=7` (15 with a magnetometer) is added to the guest's command line
  unless it has an `oneios-motion=`; with a light sensor `oneios-als-spu=1` likewise. The bridges then start the hub's
  thread: one frame per accelerometer sample to that device, rate-limited to `sensors-hz` (default 50 Hz, `motion::RateLimiter`,
  `MIN_INTERVAL_NS = 20 ms`, so a 200+ Hz sensor hub such as SM-S928B SSC's 236 Hz does not flood the shared
  virtio-input IRQ/worker and lowering `sensors-hz` takes effect even when the hub ignores the requested ODR; host-tested in `rate_limiter_caps_high_rate_hub_to_50hz` and `motion_rate_limiter_honors_sensors_hz`) and none while more
  than 60 events wait for the guest's buffers (counted as dropped), each light reading to the brightness bridge (`Bright::als_feed`; the evdev `als_rear` is
  then not opened); the streams stop while iOS's display is off (the bridge device's `OB_BRIGHT_POWER`) and at the stop
  (`Bridges::close`, first). No hub (no QRTR, no service 400, no answer): `sensors=auto` boots as with `off` (one line);
  `sensors=ssc` too, but with no light sensor at all (the rear one gives 0 lux on the S24). Log lines: `sensors: on: ssc
  (sensors=auto): service 400 version V at node N port P; accelerometer SUID "name" (vendor), streaming ...; motion device
  /arm-io/input-N at 50 Hz, the light for the brightness bridge, on change; oneios-motion=15 oneios-als-spu=1`, or
  `sensors: off: source old (sensors=auto): WHY: no motion device, the rear light sensor as before`; `sensors: light N:
  ...: used`; `sensors: streaming: ...`; `sensors: paused: ...` / `sensors: resumed: ...`; every 60 s `sensors: 60 s:
  accelerometer N, gyroscope N, magnetometer N samples; N motion frames to the guest, N dropped (the guest had no
  buffers); light N readings, last N.NNN lux; paused N s`. The guest's side: `kernel/patches/oneios-hosted/hid/README.md`.
  Host tests: `src/motion.rs`, `config/tests.rs` (the settings, the image set's, the switches line), `session::board::tests::motion_only_without_the_spu_kext`,
  `cargo test -p onebridges sensors::`. **Not booted.**
- `session/ready` is created at the guest's first presented frame (or by the `ready` host call). The guest's
  display driver also presents the boot framebuffer (the console, and later a blank or CPU-copied frame drawn
  there): a flush of a resource whose backing starts at `boot_args.Video`'s address is shown but is not that
  first frame (`virtio_gpu.rs` `frame_shown`).
