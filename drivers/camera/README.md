# Camera (kernel side)

Owner: fable-camera. The whole path: `docs/hardware.md` section 7. Host: `runtime/bridges/camera`. iOS user space:
`userland/camera`.

**State (2026-11-12): compiles with the kernel's own compile records (`oneios-tool kernel drivers --check`, 16 sources) and is
in the kernel of `HOSTED_OUT=cam`; never run.** The 2026-11-11 phone run had the transport up (`ONEIOS CAMERA: on: 3
cameras`) and nothing in iOS reading it (`userland/camera/README.md`, "Where the camera broke").

| File | What |
|---|---|
| `oneios_camera_proto.h` | the `oneios,camera` virtio device's protocol, shared with xnuhost and the helper: a command queue (`INFO`, `START` role/size/rate, `STOP`), a frame queue of whole-frame buffers (64-byte header, NV12 up to `OC_MAX_WIDTH` x `OC_MAX_HEIGHT` = 4096x3072 since 2026-12-10; a buffer's room is agreed at start, "Frame sizes" below) |
| `oneios_camera.c` (Mach universe) | the transport, after `../bridge/OneiOSBridge.c`: three contiguous frame buffers (taken once at start, only when the device is there; sized by the host's largest picture, 3 x 3.1 MB for 1920x1080, 3 x 18.9 MB for 4096x3072, falling back to 1920x1080 when that much contiguous memory is not there), commands answered in place, the newest frame handed on and older ones given back |
| `oneios_camera_dev.c` (BSD universe) | `/dev/oneios-camera` (root:mobile 0660): one streaming client; the first read starts the camera, each read gives the newest frame; write selects camera, size, torch or zoom; close stops the camera. Its work is the session API of `oneios_camera.h` (`oneios_camera_session_*`), including `oneios_camera_session_control()` (and its wrapper `oneios_camera_session_torch()`) so the control commands (`oca_is_control`: `ONEIOS_CAMERA_TORCH`, `ONEIOS_CAMERA_ZOOM`, `ONEIOS_CAMERA_EXPOSURE`, `ONEIOS_CAMERA_STILL`) work without acquiring the exclusive streaming lock (`d.open`). Since 2026-12-11 (zm111) a control command is made into its host request under the node's lock and sent after it is dropped: the host's answer (up to 200 ms) never holds up a frame read, the plug-in's read that does not wait included; `oneios_camera_command` serializes the commands under its own lock (`oc_cmd_lock`) |
| `OneiOSCameraService.cpp` (IOKit universe) | `AppleH9CamIn` on `IOService:/IOResources/oneios-camera`: the class CMCapture 27's probe matches, so that it loads `/System/Library/MediaCapture/H9ISP.mediacapture` (the plug-in). Its user client `AppleH9CamInUserClient`, which `cameracaptured`'s sandbox profile allows: selector 0 the host's cameras (lock-free w.r.t. `d.open`), 1 a command (`struct oneios_camera_command`; standalone `ONEIOS_CAMERA_TORCH`, `ONEIOS_CAMERA_ZOOM` or `ONEIOS_CAMERA_EXPOSURE` when `!fOpen` routes straight to `oneios_camera_session_control()` without taking `d.open` or returning `-EBUSY`), 2 the newest frame into the caller's buffer (scalar out: bytes), 3 the newest frame without a copy (2026-12-10: header out, scalars buffer, offset, bytes into the frame buffers the client maps read-only with memory type 0, `clientMemoryForType`; the buffer stays the reader's until its next read or close). Boot argument `oneios-camera-plugin=0`: not published |
| `oneios_camera_abi.h` | what a reader sees: the 120-byte `NCFRAME1` header and 24-byte command of iOSPlus10's `/dev/negronicam` and HakiOS's `/dev/hakios-camera`, with format 2 (NV12) and five sensors |
| `oneios_camera.h` | the transport's API and the node's pure parts (command handling, `oca_torch_request`, `oca_zoom_request`, `oca_exposure_request`, `oca_control_request`, frame checks, the header with the frame's exposure), which `tests/test_camera_dev.c` runs on the host (130 checks), and `oca_meta`, the frame's capture result after the header (2026-12-11) |

Why a character device first, and then an IOKit service too: iOS finds cameras through Apple's ISP driver and its firmware
protocol, which cannot be imitated; the camera enters through a plug-in in the capture server
(`userland/camera/README.md`): CMCapture 27 loads it itself for the class `AppleH9CamIn`, which `OneiOSCameraService.cpp` publishes. The node stays for `camctl`-style tests and for a reader outside the sandbox; inside `cameracaptured` the plug-in reads through the user client, which its sandbox profile allows.
`OB_CH_CAMERA` of the bridge channel stays reserved and unused: the camera has its own device.

- Device tree: `/arm-io/camera`, `compatible = "oneios,camera"`, `reg`, `droidvm,intid` (or `interrupts`); made by
  xnuhost (`XL_DEV_CAMERA`). Without the node: `ONEIOS CAMERA: off: no /arm-io/camera in the device tree` and no
  `/dev/oneios-camera`.
- Started by `oneios_drivers_start()`. Boot argument `oneios-camera=0` leaves it off.
- Console: `ONEIOS CAMERA: on: N cameras from the host so far, 3 frame buffers of B bytes (the host's frames: H bytes at most), interrupt|polling` (B = 3110464 and H = 3110400 with a 1920x1080 host or an older one with H = 0; B = 18874432, H = 18874368 with a 4096x3072 host),
  then `ONEIOS CAMERA: AppleH9CamIn published: ...`, and `ONEIOS CAMERA: user client opened by NAME` (the first 20).
- The frame's `time` is `mach_absolute_time()` when the reader took it; the sensor's own time (host clock) is in
  `host_time_lo/hi` for intervals.
- Build: in `../sources.txt`; `oneios-tool kernel drivers --check` compiles all three. Test: `tests/host.sh` (CI).

## Frame sizes up to 4096x3072 (2026-12-10; booted on the S25 Ultra, zm28)

The frame limit was 1920x1080 everywhere (`OC_MAX_WIDTH`/`OC_MAX_HEIGHT`, the three buffers, the host's ring). A 4K
recording (3840x2160) and the 4:3 photo frame (4032x3024) need more, so the limit is now 4096x3072 and the size of a
buffer is agreed between the two sides without a new protocol version (`OC_PROTO_VERSION` stays 1):

- The host says its largest picture in config offset 4 (`OC_CONFIG_FRAME_BYTES`; an older host reads 0 there:
  1920x1080, `OC_FRAME_BYTES_LEGACY`). The kernel sizes its buffers by it (`oc_memory`, `oc_room`).
- The kernel says its buffers' room in every `INFO` and `START` (`oc_request.room`, the old `reserved[0]`; an older
  kernel sends 0: 1920x1080). The host fits every camera's largest size and every started size into it (`oc_fit`: the
  same shape, scaled down, even sides, at most 1920x1080 for the legacy room) and never sends a bigger frame.
- `oca_request` fits a `START` into the room the same way; `oca_frame_ok` refuses a frame larger than the buffer.
- Cost: 4K NV12 is 12.44 MB a frame, 4096x3072 18.87 MB. The host copies each frame once from its helper's ring into
  the guest buffer (373 MB/s at 4K30, 746 MB/s at 4K60); the user client's selector 3 hands the buffer to the plug-in
  mapped, without the second copy of selector 2.

Together: a 4K frame needs the new kernel (`kernel.kc`), the new runtime (xnuhost, `oneios-camera`) with
`camera-frame=` above 1080p (the `galaxy-s25-ultra` row sets `max`), and the new plug-in. Any older one of the three
keeps 1920x1080: an older plug-in asks 1080p at most and reads with selector 2; a newer plug-in on an older kernel falls
back to a size that fits (`oneios_camera_reader_select`) and to selector 2 (selector 3 answers unsupported).

## Zoom (2026-12-10; host-tested, kernel built, not booted)

`ONEIOS_CAMERA_ZOOM = 8` (`oneios_camera_abi.h`): `a` the camera role (0 = the session's selected camera, the front
one included), `b` the zoom ratio x1000 (`ONEIOS_CAMERA_ZOOM_MIN` 100 .. `ONEIOS_CAMERA_ZOOM_MAX` 100000; 1000 = 1x,
600 = 0.6x). `oca_command` refuses another ratio with EINVAL and a role above `ONEIOS_CAMERA_TELE5` with ENODEV, and
changes no session state (no restart). Like the torch it goes to the host at once, with or without a stream:
`OC_CMD_ZOOM = 5` (`oneios_camera_proto.h`), the ratio in `oc_request.width`, the role in `role` (`oca_zoom_request`:
role 0 becomes the open session's sensor, else `OC_ROLE_NONE`, which the host reads as its running, else last,
camera). The host keeps the last ratio per role, applies it to a running stream of that role without a restart and to
the next start of that role, clamped to the camera's `CONTROL_ZOOM_RATIO_RANGE` (`runtime/bridges/camera/README.md`,
"Zoom"). On Samsung's logical rear camera 0 the HAL then switches between the ultra-wide, wide and teles itself.
The camera list (`struct oc_camera`, selector 0) does not carry the zoom range: its 32 bytes have no spare field, and
the plug-in has its own copy of the layout, so a wider entry would break an older plug-in.

## Exposure (2026-12-10, Smart HDR's EV- frame, zm57; host-tested, kernel built, not booted)

`ONEIOS_CAMERA_EXPOSURE = 1` (`oneios_camera_abi.h`; until now accepted and ignored): `a` the camera role (0 = the
session's selected camera), `b` the exposure bias in milli-EV as an int32 (`ONEIOS_CAMERA_EXPOSURE_MIN` -4000 ..
`ONEIOS_CAMERA_EXPOSURE_MAX` 4000), `c` the frames (1..8, 0 = 1). It is a control command (`oca_is_control`) like the
torch and the zoom: validated by `oca_command` (EINVAL, ENODEV; no session state), sent at once as `OC_CMD_EXPOSURE = 6`
(`oca_exposure_request`: the role as the zoom's, the bias in `oc_request.width`, the frames in `height`), and passed by
the user client without the session (`AppleH9CamInUserClient` selector 1 when `!fOpen`). The host exposes that many
frames of the running stream at the AE's exposure time x 2^(bias/1000) at the same ISO (`runtime/bridges/camera/README.md`,
"Exposure from iOS"), or answers ENOTSUP (a back end that cannot) or EAGAIN (no stream of that role).

Each frame now says its exposure, in `oc_frame.reserved` (0, 0 from an older host): `[0]` the exposure time in
microseconds, `[1]` `oc_exposure_pack(iso, bias)` (the ISO in the low 16 bits, the bias as an int16 in the high ones).
`oca_header` puts them in the NCFRAME1 header: `mode` the exposure time in microseconds, `gain` the ISO x 256 / 100
(256 = ISO 100, as `gain_unity`), `margin` the bias in milli-EV as an int32. The plug-in's photograph takes its EV-
frame by `margin` (`userland/camera/README.md`, "The photograph's EV- frame and its LTM metadata"). An older kernel
answers 0 to the command and its frames say margin 0: the plug-in then tags an EV0 frame (said as not confirmed).
`tests/test_camera_dev.c` covers the command, the request and the header (87 checks).

## A still stream beside the stream (2026-12-10, Live Photo; host-tested, kernel built, not booted)

The way Android's own camera takes a photograph: the preview keeps its size and rate, and the still comes from a
second output of the camera, configured beside it at the open, in a capture request that targets both.

- **The still size.** `ONEIOS_CAMERA_FORMAT`'s `d` (0 until now) is the photograph's size, `width << 16 | height`
  (0: none; else even, 16 up, at most `OC_MAX_WIDTH` x `OC_MAX_HEIGHT`, EINVAL otherwise). A change restarts the
  stream, as a size does. It goes to the host in `oc_request.still_width`/`still_height` (`reserved[2]` until now; 0 from
  an older kernel), fitted to the frame buffers' room (`oc_fit`).
- **A still.** `ONEIOS_CAMERA_STILL = 9`: `a` the role (0: the selected camera), `b` the bias in milli-EV as an int32
  (as EXPOSURE's), `c` the tag (1..`ONEIOS_CAMERA_STILL_TAG_MAX` 0xffff). A control command (`oca_is_control`, the user
  client passes it without the session), sent as `OC_CMD_STILL = 7` (`oca_still_request`: bias in `width`, tag in
  `height`). The host answers ENOTSUP without a still stream, EAGAIN without a stream of the role. An older kernel
  answers EINVAL: the plug-in then takes its photographs the old way.
- **The still's frame.** The host marks it in `oc_frame.format`: `OC_FMT_NV12 | OC_FRAME_STILL (0x100) | tag << 16`
  (`oc_still_format`, `oc_frame_still_tag`; `oca_frame_ok` checks `format & OC_FMT_MASK`). `oca_header` puts
  `ONEIOS_CAMERA_STILL_FRAME | tag` in the NCFRAME1 header's `still` (`focus_min` until now, always 0). A read gives the
  still before the stream's newer frames and never passes over it (`oneios_camera_poll` stops after taking one).

`tests/test_camera_dev.c` covers the commands, the request, the frame's format and the header (109 checks). The
plug-in's side: `userland/camera/README.md` "The photograph from a still stream"; the host's:
`runtime/bridges/camera/README.md` "A still stream beside the stream".

## The frame's capture result (2026-12-11; host-tested, kernel not built, not booted)

zm71-zm73: every frame and still said ISO 0 and exposure 0 after the first second (`camera: still 1 to the guest:
4080x3060 at 0 milli-EV, exposure 0 us`), and the plug-in had nothing of the HAL's AE, AF and AWB states. The host now
sends the HAL's capture result of each frame, versioned, and the reader asks for it; every old/new pairing works.

- **Host to kernel.** `oc_frame.format` bit `OC_FRAME_META` (0x200): a `struct oc_frame_meta` ("OCM1", version 1, 72
  bytes) follows the picture at `oc_frame_meta_offset(bytes)` (`OC_FRAME_DATA` + the picture rounded up to 8), inside the
  used length. Its `known` bits (`OC_META_*`) say which values the HAL gave: sensitivity, post-raw boost, the camera's
  highest sensitivity, exposure time, frame duration, f-number x 1000, focal length in micrometres, the AE, AF and AWB
  states (Android's values), the white balance gains x 1000, the colour temperature (never given: no standard tag). Version 2
  (2026-12-12, `OC_META_VERSION` 2, `OC_META_BYTES_V2` 80) adds at the end `zoom_milli` (`OC_META_ZOOM` 0x1000: the
  zoom ratio the frame shows x 1000, from the HAL's capture result) and `physical` (`OC_META_PHYSICAL` 0x2000: the
  logical camera's physical camera of the frame, Android's id as a number). A reader takes them only when the block's
  `bytes` and the used length hold 80 bytes; a version 1 block (72) is read as before. An
  older kernel tests only `format & 0xff` and `OC_FRAME_STILL` and reads nothing past the picture: it ignores the
  block. This kernel posts its buffers `OC_FRAME_META_ROOM` (128) bytes longer than the picture room (the transport's
  span grows only within its page rounding), and the host writes the block only where the posted buffer has room for
  it (an older kernel's full-size picture gets none, the flag taken off).
- **Kernel to reader.** `ONEIOS_CAMERA_META = 10` (`a` the version wanted, 0 = none) turns it on for the session (an
  older kernel answers EINVAL). From then on the header's `header_bytes` is 192 (`ONEIOS_CAMERA_HEADER_META_BYTES`): the
  120 bytes, then `struct oneios_camera_meta` ("NCM1", the same values and bits, `oca_meta`: `known` 0 when the frame
  has no whole block), then the picture at `header_bytes`. Since 2026-12-12 `ONEIOS_CAMERA_META_ZOOM` (0x1000) gives
  `zoom_milli` (was `reserved2`) and `ONEIOS_CAMERA_META_PHYSICAL` (0x2000) gives `physical` (the `uint8_t` that was
  `reserved`, ids 0-254); `ONEIOS_CAMERA_META_ALL` is 0x3fff. The block's size and version are unchanged: a reader
  built before masks the new bits off with its own `ONEIOS_CAMERA_META_ALL` and never reads the two fields. Selector 2 and the node's read do this when the reader's
  room holds 192 bytes; selector 3 writes the 192 bytes when the caller's structure has room for them, else the 120.
  A reader that never asks gets the exact 120-byte header as before.

`tests/test_camera_dev.c` covers the block (parsed, refused when cut, unflagged, of another magic or too small; a later
version's v1 part taken; version 2's zoom and lens only from a block and a used length of 80 bytes, an id above 254 left
out), the opt-in, both header sizes and that an older kernel's checks ignore the flag (135 checks).
The host's side: `runtime/bridges/camera/README.md` "The frame's capture result"; the reader's:
`userland/camera/README.md` "The host's exposure in each frame".

## The frame buffers' map (2026-12-11; built as `out/kernel-ocd2-stage`, kernel.kc sha256 7bf97d86db1f1568, not booted)

Every boot since zm110 the plug-in's map of memory type 0 failed: `frame buffers not mapped (0xe00002c2): copied into
4052 KiB` (the hub's pages line), so selector 3 was never used and every frame was copied once more in the guest, with
its faults. 0xe00002c2 is `kIOReturnBadArgument`, which `IOConnectMapMemory64` answers for any map that fails after
`clientMemoryForType`. That gave a descriptor of the frame buffers' kernel addresses (`withAddressRange(..., kernel_task)`)
over memory of `kmem_alloc_contig(KMA_KOBJECT)`; mapping it into a task makes a named entry of the kernel map's range,
which the VM refuses for the kernel's own object: the kernel's line is in the same logs at each camera start,
`60[cameracaptured]: rejecting attempt to extract from kernel_object` (`_vm_map_remap_check_not_kernel` in
`vm_map_remap_extract`; zm116: 4 in `ioslog.txt` and `xnuhost.log`). Now memory type 0 is a physical-range
descriptor (`withPhysicalAddress`, `oneios_camera_frames_pa()`: the region is physically contiguous), mapped into the
task as virtio-gpu's pool buffers are (`0024-gpu-pool`). Line once a client: `AppleH9CamIn: memory type 0: 3 frame
buffers of B bytes as a physical range` (or `as a kernel address range`, `: no descriptor`). Boot argument
`oneios-camera-map=0`: the kernel-address descriptor, as before.

Built on the Mac build host in the kernel-ocd1 tree with only these three files changed (`oneios-tool build kernel
--profile 24B156 --out kernel-ocd2`): `out/kernel-ocd2-stage/kernel.kc` (sha256 7bf97d86db1f1568...) and its
`kernel.kc.hashes` (60a61533402693b9...); kernel-ocd1 (7954c93cc54b5200...) is the one to stage back. Proof in the boot
that stages it: no `frame buffers not mapped` line in the plug-in's log, and the hub's pages line naming the map
(the plug-in's side, `userland/camera/oneios_camera_reader.c`, needs no change: it maps memory type 0 and reads with
selector 3 once the map works). If the map still fails, the plug-in copies as before.

### zm119: the physical range was 12 KiB into a page (2026-12-11; fixed, built as `out/kernel-ocd3-stage`, not booted)

Built on the Mac build host in the kernel-ocd1 tree with only the three driver files changed (`oneios-tool build
kernel --profile 24B156 --out kernel-ocd3`, the tree restored after): `out/kernel-ocd3-stage/kernel.kc` (sha256
908b3573c228bbfd...) and its `kernel.kc.hashes` (fb4936d1647f576f...); kernel-ocd2 (7bf97d86db1f1568...) or
kernel-ocd1 (7954c93cc54b5200...) is the one to stage back.

zm119 (runtime-post3, kernel-ocd2) printed the new line, `memory type 0: 3 frame buffers of 18878464 bytes as a
physical range`, had no `rejecting attempt to extract from kernel_object`, and cameracaptured died of SIGBUS at its
first read of a picture at each of the 16 camera starts (the first five: pids 60, 436, 441, 445, 450 in `ioslog.txt`,
21:01:34-21:01:52):
`sheng-exc: cameracaptured[60] exception type=0x1 code=0x2 subcode=0x12561C040`, `esr=0x9200000F` (a read),
`x1=0x3F4800 x2=0x1000` (the reader touching one byte a 4 KiB page of a 4 MiB picture), `far page 0x0 managed=-1`.
`code=0x2` is `KERN_PROTECTION_FAILURE` from `vm_fault`, which `ux_exception` makes SIGBUS, and the guest's page table
had no entry: the map was made and nothing came in behind it. Memory type (caching, alignment of the reads) is not the
cause: the host maps every guest page as normal memory, whatever its WIMG bits.

The cause, read in the 24B156 XNU source: the frame buffers began after the two rings and the command page, at 12 KiB
into the region, so the range started inside a 16 KiB page. For a physical descriptor `memoryReferenceCreate` stores
the memory entry's offset as `offset + trunc_page(pa) - pa`, here -12 KiB, and `memoryReferenceMap` looks up offset 0
among entries that start above it; the GPU pool's physical ranges (`0024-gpu-pool`), which map and read fine, always
start on a page. The span (18878464 bytes, rounded to 4 KiB, for the 18874432 bytes a buffer holds) was not a whole
number of 16 KiB pages either.

The fix (`oneios_camera.c` `oc_memory`): the rings and the command page share the region's first 16 KiB page
(`OC_PAGE`), the buffers start at the second, and each buffer's span is a whole number of 16 KiB pages (the S25 Ultra's
span becomes 18890752, the region 40 KiB larger); the host sees only the descriptors' addresses, so nothing else changes. `clientMemoryForType`
takes the physical range only when the address, the span and the kernel address are on whole pages, else the
kernel-address descriptor, with the line ending `(not on whole pages)`. Rollback `oneios-camera-map=0` as before.
Proof in the boot that stages it: the `as a physical range` line, no `sheng-exc: cameracaptured` and no SIGBUS, no
`frame buffers not mapped` in the plug-in's log, and the hub's pages line naming the map.

### zm121: still `not on whole pages` (2026-12-11; fixed, built as `out/kernel-ocd4-stage`, not booted)

Built on the Mac in the kernel-ocd1 tree with only the three driver files changed (`--out kernel-ocd4`, the tree
restored after): `kernel.kc` sha256 d340b2662bb160e1..., `kernel.kc.hashes` e6db4b46a82ffc47...; kernel-ocd3
(908b3573c228bbfd...) is the one to stage back.

zm121 booted kernel-ocd3: no SIGBUS, and `memory type 0: 3 frame buffers of 18890752 bytes as a kernel address range
(not on whole pages)`. The span is 1153 pages of 16 KiB, so the address was off: the buffers began one 16 KiB page into
the region by its kernel address, and the check also looked at that kernel address and the physical one, none of which
the logs gave. What decides IOKit's physical map is the physical address alone. Now `oc_memory` takes one page more
and starts the buffers at the first 16 KiB boundary of physical memory after the rings (12 KiB), and
`clientMemoryForType` checks the physical address and the span only (the kernel address does not enter a physical
descriptor). Two lasting lines say what was taken: at the device's start `ONEIOS CAMERA: frame region of N bytes at
0xVA (physical 0xPA), the buffers from +0xOFF (physical 0xPB)`, and at the first map `AppleH9CamIn: memory type 0: 3
frame buffers of B bytes as a physical range at physical 0xPB` (or `... as a kernel address range (not on whole pages:
physical 0xPB)`). Which of the two addresses was off in zm121 is not known; the region line says it in the next boot.

## Two cameras at once (2026-12-12; built as `out/kernel-dual1`, kernel.kc sha256 b4a876b4a8270bb1, booted as dual1: `docs/hardware.md` "Two cameras at once")

A multi-camera session of iOS (Telegram's video message) streams the back and the front camera at once; the Galaxy S25
Ultra's HAL runs that pair (`userland/camera/README.md` "Two cameras at once"). The transport stays one device, one
frame queue and one session:

- **Wire** (`oneios_camera_proto.h`): `OC_CMD_START2 = 8` starts a second camera (`OC_ROLE_FRONT`, beside a stream of
  `OC_ROLE_WIDE`) with START's role, size, rate and room and no still stream; `OC_CMD_STOP2 = 9` stops it. The host
  answers at once whether it was asked (0; ENOTSUP from an older host or a phone without it; EAGAIN with no stream;
  EINVAL for another pair; EBUSY beside a stream above 2560x1440 or 30 fps) and caps it (`oc_second_cap`: within
  1920x1440's pixels, 30 fps). Its frames come on queue 1 between the stream's, `oc_frame.role` its camera, a sequence
  of its own. A second camera that fails to start or ends is said only in the host's log: the stream is never ended
  for it.
- **The node** (`oneios_camera_abi.h`): `ONEIOS_CAMERA_SECOND = 11` (a: `ONEIOS_CAMERA_FRONT`, or 0 to stop it; b, c:
  the picture; d: frames a second). The session's command: kept in its state and sent as START2 once the session's
  camera is started (at once when it is; else with the first read's START), again only when its size or rate changes;
  a restart of the session's camera leaves it running on the host. The close stops it. A session that moves to
  another camera than the wide one drops it.
- **The reads** (`oneios_camera_poll`): a frame is passed over for a newer one only of its own camera
  (`oca_passes_over`); a newer frame of the other camera ends the poll and stays in the used ring for the next one, so
  each camera's newest frame is given, in the order the host made them. With one camera every frame is that
  camera's: as before.

Host test: `tests/test_camera_dev.c` (164 checks): the command's checks, START2 before and after the start, again at
another size, STOP2 once, a refusing host, the pass-over rule, the cap. Built on the Mac with `oneios-tool build kernel
--profile 24B156 --out return-sync` on top of `out/kernel-igprops`'s tree (`PATH=/opt/homebrew/bin:$PATH`: the pinned
UniXNU scripts need Python 3.11's `tomllib`).
