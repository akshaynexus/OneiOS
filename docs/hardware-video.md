# Video encode, decode and streaming

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Separate camera capture from the codec and receiver. Check [AV1 playback](#galaxy-s25-ultra-av1-playback), [video bursts](#ikernel-video-bursts) and [AirPlay recovery](#native-airplay-receiver-recovery) for native tests. See the [encoder bridge](../runtime/bridges/encoder/README.md) for implementation details.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 7g. Video encoder

The HEVC host and guest were built and booted on a PC on 15 November 2026. On 22 November the Mac build reached widgets on a phone. The initial run encoded no frames. Adding the iOS 27 tile session left the encode failure count at zero with no tile encoded. The 23 November P010, HEVC Main10 and binder thread changes were unbooted at the time.

The phone's hardware video encoder (Qualcomm's Codec2 `c2.qti.hevc.encoder` / `c2.qti.avc.encoder`) for iOS, so
VideoToolbox encodes HEVC and H.264 and **CMPhoto writes HEIC**: chronod's widget snapshots, screenshots, the photo
library and Live Photos (then the camera's recording, screen recording and FaceTime). Host side:
`runtime/bridges/encoder`; guest side: `kernel/patches/oneios-hosted/codec`.

**The fault (session 8644ae9, 2026-11-15).** Home-screen widgets rendered white: chronod logged 58 times `Error
[com.apple.imageio:chronod] writeImageAtIndex: *** CMPhotoCompressionSessionAddImage: err =
kCMBaseObjectError_UnsupportedOperation [-N] (codec: 'hvc1')`, then `finalizeDestination: session write failed`, and
WidgetRenderer then `Content load failed: unable to find or unarchive file for key: ...systemSmall...` for Weather,
Calendar, News and Maps, sending 50 `WidgetRendererErrorDomain/1` replies to SpringBoard. The owner chose real
HEVC/HEIC through the phone's encoder, not a JPEG fallback.

### The route [F the 24A446 cache, read on the Linux PC 2026-11-15]

VideoToolbox 3350.77.1.6 carries a whole **paravirtualized** encoder and decoder
(`ParavirtualizedVideoEncoder_CreateInstanceWithSpecification`, `..._EncodeFrame/EncodeTile`,
`paravirtualizedVideoEncoder_HandleMessageFromHost`; symbols in the cache) and uses them for every eligible codec
once `VTParavirtualizationIsRunningInGuest` — i.e. once the service **`AppleVideoToolboxParavirtualizationDriver`**
(string in `VideoToolboxParavirtualizationSupport` 71.0.14) is published. CMPhoto 488.22.4's HEIC path takes it:
`_CMPhotoSupportsHEVCHWEncode`'s block calls `VTSelectAndCreateVideoEncoderInstance` with
`kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder` = true and `kCFBooleanTrue`, and sets
`hwSupported` from whether an encoder is returned (disassembled at `0x1a676e924`). The paravirtualized encoder
answers `UsingHardwareAcceleratedVideoEncoder` true, so CMPhoto sees hardware HEVC and `AddImage(codec: 'hvc1')`
stops failing. [F] these cache reads; [I] that iOS 27's encode graph takes the device unchanged (the next session's
log confirms, `codec/README.md`).

**Route chosen: publish Apple's own paravirtualization service** (the guest kernel archive is UniXNU-droidvm's
`DroidVMVTParavirt.cpp` + `DroidVMVTHost.cpp` + `DroidVMVirtioMedia.c`, proven to the iPad home screen on iPadOS 27),
with the real encoding in the host over Android's MediaCodec. **Not** an AVE2 user-client emulation (the `ave`
device-tree node is `compatible = "ave2"`, `soc-id "t8150"`, and `AppleAVE2` 913.43.1's firmware command ABI is
Apple's, not serveable by another encoder) and **not** a `.videoencoder` bundle of ours (CMPhoto requires a
*hardware* encoder; a plain bundle registers as software). This is the route the code already supports: the Metal and
camera plug-ins are likewise iOS-side code built on Apple's own loaders.

### The host side (`runtime/bridges/encoder`)

**Switches (2026-11-23, docs/switches.md):** `encoder-10bit=8bit` (P010 taken, never Main10), `encoder-10bit=nv12`
(the device takes no P010: the guest sends NV12) and `encoder-warmup=0` (the helper starts at the first encode, no
warm-up open). xnuhost passes them to the helper as `oneios-encoder 3 [no-main10] [no-warmup]`.

A stateful V4L2 encoder device, `droidvm,virtio-media` (`/arm-io/virtio-media-0`), on xnuhost's transport: OUTPUT is
tightly packed NV12 (the IOSurfaces VideoToolbox gives, copied by `DroidVMVTHost` into the pool), CAPTURE is the
HEVC/H.264 bitstream (Annex-B NAL units, parameter sets). The real encoding runs in the **oneios-encoder helper**
(xnuhost is static, MediaCodec is a shared library, as with the camera and audio helpers); the helper runs the NDK's
`AMediaCodec` (`video/hevc` → `c2.qti.hevc.encoder`), one keyframe and constant quality for a still. The MMAP'd V4L2
buffers live in a 48 MiB **media pool** carved after the GPU pool, inside the 64 MiB the hosted kernel already lets a
task map (`0024-gpu-pool.patch`, so no new pmap patch). Off by default: `encoder=auto` turns it on, `encoder=sim` gives
the stand-in encoder (below).

- **Code [F]:** `runtime/bridges/encoder/`: `media_device.rs` (the device), `backend_ndk.rs` (MediaCodec), `backend_helper.rs` + `helper.rs` (the
  helper split), `backend_stub.rs` (the stand-in), `encctl.rs` (the phone test); C until 2026-11-23. The message layout and the V4L2 ioctl
  set are what `DroidVMVirtioMedia.c` and `DroidVMVTHost.cpp` issue.
- **Four faults of the device against the real guest, found by reading `DroidVMVirtioMedia.c` and fixed (hevc-guest,
  2026-11-15)** — each would have stopped the first encode on the phone, and the first host test's guest (written
  beside the device) had the same assumptions: MMAP answered the buffer's guest address where the guest expects its
  place in the pool (every buffer refused); CLOSE, which the guest sends with no buffer for an answer, was dropped (no
  session ever closed: the two slots were gone after the guest's start-up check and one encode); ENUM_FMT answered
  nothing; a coded unit larger than the guest's buffer came back as an error at every poll for the session's life.
  The device's worker also polled its backend 50 times a second for ever with nobody using it; it now sleeps until a
  command with no session open. Until 2026-11-25 it still asked an encoder session's backend every millisecond for
  2 s after each command; now the helper backend's receive thread wakes it with each coded unit (`Session::wakes`;
  50 ms guard), and `media: 30 s: worker woken N: by data ..., by the timeout N; 1 ms looks N` says its wake-ups
  (fix/codec-irq, not booted). `runtime/bridges/encoder/README.md` has each.
- **A hung helper, then a retry flood (issue #551, reports 73 and 93; fixed 2026-12-25, host-tested only, not
  booted) [F]:** in takeover on a POCO F7 and an RMX5070, `AMediaCodec_createCodecByName` for HEVC 96x96 (P010)
  waited in `__arm64_sys_nanosleep` until the helper was killed, twice; after `the helper hung 2 times: no more
  helpers this session` the iKernel codec link still asked the backend at every guest open and logged
  `codec: the mediacodec-helper encoder refused HEVC 96x96` each time (137 lines in 5.6 s, 110 in 30 s). Now
  `Backend::open_checked` says why an open was refused (`Refusal::Config`, `Hung`, `Busy`, `Off`). The codec link
  (`runtime/xnuhost/src/ikernel_host/codec_link.rs`) remembers a configuration (codec, input format, size; 64 at
  most) that was refused or hung in. It answers the same open at once, without the backend: a hung one with
  `kVTCouldNotFindVideoEncoderErr`, a refused one with `kVTVideoEncoderMalfunctionErr` as before. After the
  give-up it answers every encoder open at once with `kVTCouldNotFindVideoEncoderErr`. Each refusal is one line
  (`codec: the mediacodec-helper encoder refused HEVC 96x96 (P010) (hung in the open)...: the same open is answered
  at once now, the repeats counted`). The repeats are one line at the 60 s report and at the link's end:
  `codec: N encoder opens answered at once from this session's refusals (M in all; ...)`. A busy refusal (a killed
  helper not gone yet) is not remembered. The nanosleep is most likely libbinder's `getService`, which waits up to
  5 s in 1 s steps for a service that is not registered (a guess). The helper now asks servicemanager once at its
  start, with `AServiceManager_checkService` (never waits), for `media.resource_manager`, `media.player`,
  `media.metrics` and `android.hardware.media.c2.IComponentStore/software`. It logs
  `encoder: helper: media services: media.resource_manager=up|MISSING, ...` (an error line when one is missing) and
  sends them in its HELLO. A refusal line then adds `not registered when the helper started: ...`, and says when
  media.resource_manager is the one missing. Phone proof to look for: one `refused` line per configuration, the
  `answered at once` count, and the `media services:` line.
- **The stand-in encoder [F]:** for a host with no MediaCodec (the PC). It writes a real stream that decodes to the
  frame it was given: HEVC with every coding unit I_PCM (the frame's samples, raw, at the PCM bit depth that fits the
  guest's buffer, dithered), H.264 as I_PCM or a grey picture. xnuhost runs it in its own process with
  `encoder=auto` when the bridges are off (a PC boot, `--mode bench`), and with `encoder=sim` anywhere; never in a
  session on the phone otherwise.
- **Tested [F, Linux PC, the C build]:** `make test`: `test_standin` 173 checks and **ffmpeg decodes all 16 of its streams
  (64x64 to 1440x3120) to exactly the picture given**; `test_encoder` 214 checks, the device driven over xnuhost's
  real transport (`virtio.c`, now `xh_core::virtio`) by a guest of plain memory that does MMAP, CLOSE and ENUM_FMT as
  `DroidVMVirtioMedia.c` does, replaying `DroidVMVTHost`'s encoder sequence (OPEN, S_FMT HEVC+NV12,
  REQBUFS/QUERYBUF/MMAP, STREAMON, QBUF a NV12 test pattern, the coded DQBUF, ENCODER_CMD STOP → EOS, CLOSE, five more
  sessions), through the **real helper process** built for the host and with the stand-in in the device's process;
  the coded picture is read back and compared. The Android build (`oneios-encoder`, `encctl`, `liboneencoder.a`: the C's)
  builds with NDK r28c on the Linux PC; xnuhost links it; `runtime/build.sh` stages both and its ELF check passes.
- **Guess [I]:** NV12 as `COLOR_FormatYUV420SemiPlanar` ByteBuffer input to `c2.qti.hevc.encoder` (not yet run on the
  phone); the still-image CQ settings; that a frame's unit fits the guest's buffer. `encctl` checks the first two on
  the phone.

### The guest side (`kernel/patches/oneios-hosted/codec`)

`oneios-tool kernel gen codec` builds `liboneioscodec.a` between the two kernel passes (`kernel/build-hosted.sh`,
after `audio`): UniXNU-droidvm's `DroidVMVTParavirt.cpp` unchanged, `DroidVMVirtioMedia.c` (since 2026-11-25 its event queue on the
device's interrupt instead of a 1 ms poll, `oneios-codec-irq=0` the poll; `codec/README.md` "The transport on the
interrupt"), `DroidVMVTHost.cpp`
with four edits (the hvcC's level, below; iOS 27's tile session, a small HEVC session coded larger and cropped, `jcap`:
"On the phone, 2026-11-22" below), and `OneiOSCodec.c` (`oneios_codec_start`, which `oneios_drivers_start`
calls; a weak default in `drivers/bridge/OneiOSBridge.c` stands for a kernel without the archive). The hvcC edit: its
profile, tier and level bytes were copied from the SPS with its emulation prevention bytes in them, which every
HEVC SPS has there, so the hvcC carried `03` bytes as flags and level 0; they are taken without them.
`OneiOSCodec.c` prints the start line, the device's own line, and every 30 s while a figure moves the counters of
the three files (with the last message type the host has no case for) and the session lines `DroidVMVTHost.cpp`
keeps (`codec/README.md` has the lines and what each failed step means).

Limits [F from the code]: a session's buffers come from the 48 MiB pool, first fit (each of two sessions had a fixed half
until 2026-11-24), about 9 bytes a pixel for an encoder; four sessions at a time, encoders and decoders. The decoder:
"The video decoder" below.

### Built and booted on the Linux PC (hevc-guest, 2026-11-15)

- **Built [F]:** `HOSTED_OUT=hevc XNU_FILESET_REFERENCE=1 kernel/build-hosted.sh` on `origin/main` `fb4ec88` plus this
  work (716 s): `xnu.macho` `972b9132...`; `kernel.kc` `e4ffcabd1d95f25e...` (96,141,312 bytes), `audit: 2711 paired,
  93 functions on the stub, 9 data unpaired; 0 failures`, `prelink stubs-check` 666 good, 0 bad.
- **Booted [F], 40 s:** a PC boot with `--set encoder=auto` printed xnuhost's `encoder: on: stand-in backend, media
  pool 48 MiB at 0x20fbe04000 (2 session slots)`, and the guest's `ONEIOS CODEC: 1 virtio-media device(s), 1 up;
  VideoToolbox paravirtualization registered (stage 2)` and `ONEIOS CODEC: device 0: oneios-encoder caps 0x4004000
  out: NV12 cap: HEVC H264` (the guest transport's own OPEN, ENUM_FMT and CLOSE against the device). The boot was
  then ended: the owner stopped all work.
- **Not done:** that boot to the home screen and iOS's log from it (who opens the service, whether CMPhoto encodes;
  chronod's `hvc1` errors and WidgetRenderer's `Content load failed`, counted against a boot without `encoder=auto`).
  Three finished PC boots of other work have neither line at all, so the PC may not reach the widget snapshot
  without a GPU [I]. `codec/README.md` has the state and the next step.

### On main, built on the Mac (2026-11-22)

- PR #59 merged onto main with 0081 and 0082; `codec` is the last hosted force-load (`oneios-tool kernel
  hosted-archives`). `HOSTED_OUT=codec kernel/build-hosted.sh`: `xnu.macho` `baad8462...`; `kernel/prelink/build.sh`:
  `out/kernel/codec-24A446/kernel.kc` `5add18fab1cb64ce...` (96,845,824 bytes), audit 2712 paired, 92 on the stub,
  0 failures; `prelink stubs-check` 666 good, 0 bad; `_oneios_codec_start` and 0082's `_hosted_dyld_flags_init` in
  it. `runtime/host-tests.sh` passes; ffmpeg on the Mac decodes the 16 stand-in streams to the picture given.
- **Fixed [F]:** xnuhost read the image set's `encoder=` and then dropped it, and the OneOS app passes no `--set`:
  no phone session could have turned the encoder on. It applies now (`encoder_given`, then `config.c`, now `runtime/xnuhost/src/config.rs`; host-tested).
- **Not done:** a boot of this kernel. The phone is next (below).

### On the phone, 2026-11-22: iOS 27's tile session

- **The fault [F]:** main 203a9e7's kernel (`out/kernel/codec-24A446`) with `encoder=auto`: the host encoder worked
  (`encctl hevc`, `encctl h264 640 480` passed; `encoder: on: mediacodec-helper backend`; the device's line), and no
  frame was encoded: `ONEIOS CODEC: counters: ... messages 469 (unknown 117) ...; sessions 116, frames in 0 out 0`,
  3 sessions a second, each videocodecd `'+enc' 'ests' 'einv' '-enc'`. iOS's log: `ParavirtualizedVideoEncoder_
  StartTileSession: ... failed with error -12900 for 84 x 84`, and chronod's 116 `CMPhotoCompressionSessionAddImage:
  err = unknown error [-12900] (codec: 'hvc1')`: white widgets still.
- **The cause [F, 24A446's VideoToolbox]:** iOS 27's CMPhoto writes HEIC through VideoToolbox's **tile encoder**
  (`ests` StartTileSession, `epti`, `etil` EncodeTile, `ecti` CompleteTiles; the host's `TEsa`, `TEcd`, `TEem`).
  UniXNU-droidvm's host was recorded against macOS's and has none of them: `ests` got the unknown type's -12900, and
  VideoToolbox gave each session up. 24A446's own host and guest (both in its VideoToolbox) give each message's
  parameters (`codec/README.md`, "The tile session", has the table).
- **The fix [F host-tested]:** the staged `DroidVMVTHost.cpp` has the tile session (each tile copied from its part
  of the surface and coded as a key frame, handed over by `TEcd`/`TEem`, `ecti` answered as `ecfr`); an HEVC session
  below 96x96 (the 84x84 tiles: c2.qti codes nothing smaller) is coded at 96 and cropped back by its SPS's
  conformance window (`codec/OneiOSCodecPicture.h`: x265's and VideoToolbox's 96x96 streams cropped to 84x84 decode
  to the exact top-left of the picture in ffmpeg); `jcap` (the JPEG session's query) is answered -12908; the
  counters line names the last unknown type. `oneios-tool ioslog health`'s `encode-fail` now names `unknown error
  [-12900]` whole (it said `unknown`).
- **Built [F]:** `HOSTED_OUT=codecfix kernel/build-hosted.sh`, `xnu.macho` `1325991f...`; `kernel/prelink/build.sh`:
  `out/kernel/codecfix-24A446/kernel.kc` `852adb8be21b525d...` (96,845,824 bytes), audit 0 failures, `prelink
  stubs-check` 666 good, 0 bad. Host tests: `cargo test` (golden, ioslog), `kernel/tests/host.sh` 8 of 8.
- **Not done:** a phone boot of the new kernel (`codec/README.md`, "What a session on the phone must show").

### On the phone (first run 2026-11-22, above)

The runtime package carries `bin/oneios-encoder` and `bin/encctl` (built on the Linux PC or the Mac by
`runtime/build.sh`). As root, One UI running, then a session:

```sh
adb shell su -c 'cd /data/local/tmp/oneios/runtime/bin && ./encctl hevc'          # c2.qti.hevc.encoder, 256x256
adb shell su -c 'cd /data/local/tmp/oneios/runtime/bin && ./encctl h264 640 480'
# then a session with encoder=auto: the line encoder=auto in the staged image/overlay/userland/xnuhost.conf (its other
# lines kept), staged with kernel.kc and kernel.kc.hashes by `oneios-tool phone manifest DIR --stage`
```

(`runtime/bridges/encoder/README.md`, "On the phone", has the commands from a build tree and what `encctl` prints.)

- `xnuhost.log`: `encoder: on: mediacodec-helper backend, media pool 48 MiB at ...`; `ONEIOS CODEC: 1 virtio-media
  device(s), 1 up; VideoToolbox paravirtualization registered (stage 2)`; `ONEIOS CODEC: device 0: oneios-encoder
  ...`; `encoder: session N: HEVC WxH on mediacodec-helper` (96x96 for chronod's 84x84 tiles); `ONEIOS CODEC:
  counters:` with `sessions` growing slowly (not 3 a second), `frames in N out N` above 0, `errors 0`, `unknown` not
  growing; the message lines `'ests'`, `'etil'`, `'ecti'`.
- `oneios-tool phone pull-log DIR` (iOS's log): **no** `StartTileSession failed`; **no**
  `CMPhotoCompressionSessionAddImage ... (codec: 'hvc1')` (`encode-fail 0` in `ioslog-health.txt`); WidgetRenderer **without**
  `Content load failed`;
  `oneios-gpu-pixels: WidgetRenderer_ ... drawn`; a screenshot saved as HEIC (`....ftypheic`) [I: that iOS 27 saves
  one as HEIC]. `oneios-tool ioslog checks` counts these failure lines in its `heic` row: 0 is the proof.

**The freeze of 2026-11-23 (v0.1.16, two boots).** The helper backend's open waited for the helper's reply with no
limit, on the vCPU that answered the guest's `VIDIOC_STREAMON`, with the virtio-media device held. The helper never
answered (MediaCodec's open did not come back in it; where it waits is not known yet), so that vCPU took no interrupt
for 80-90 s, a stackshot's cross-call panicked the guest (`Debugger synch pending on cpu 1`), and xnuhost's main loop
waited for the same device and never ended the session ([booter.md](booter.md) 2.9c). Fixed in
`backend_helper.c`: the HELLO and each write 1 s, an open's reply 2.5 s; a helper that misses one is killed with a
line that says where it waited (`encoder: the helper (pid N) did not answer an open in 2500 ms (state S, waiting in
WCHAN): killed (1 of 2); the next open starts a new one`), the next open starts a new helper, and after two hangs the
encoder is off for the session (`encoder: the helper hung 2 times: no more helpers this session (VideoToolbox keeps
its software encoder)`). Host-tested (`test_hung_helper`); not yet on the phone. **Left:** the open still runs on the
vCPU (up to 2.5 s of a deaf vCPU, under the 5 s `debug-ack`); moving it to the device's worker would make STREAMON
return before the session is open, which the guest's V4L2 path does not expect today. Why MediaCodec's open hangs in
the helper is the next thing to find from the new line.

**The session of 2026-11-23 18:24 (runtime 0.1.18) and its fix (2026-11-23; built and host-tested, not yet booted on
the phone).** No tile was coded, for two reasons ([codec README](../kernel/patches/oneios-hosted/codec/README.md),
"The tile session on the phone" and "10-bit pictures and the helper's open"):
- six `DroidVMVTHost: stage 101 failed: 2019963440` (`'xf20'`): CMPhoto gave the wallpaper posters' tiles in 10-bit
  surfaces. The guest now takes `x420` and `xf20`, opens a tile session's device at its first tile with P010 for a
  10-bit tile, and xnuhost codes P010 as HEVC Main10 (`COLOR_FormatYUVP010`, `HEVCProfileMain10`) when the encoder
  offers it at that size, else as 8-bit from each sample's high byte. Each session's line says which
  (`encoder: session N: HEVC 96x96 on mediacodec-helper: 10-bit pictures as Main10 (P010)`), and `encoder: 60 s:
  coded 8-bit N, 10-bit as Main10 N, 10-bit as 8-bit N; opens refused N; sessions N` counts them every 60 s while any
  are coded; the guest's `ONEIOS CODEC: pictures: 8-bit N, 10-bit as P010 N, 10-bit as 8-bit N` counts the copies.
- six `encoder: backend mediacodec-helper refused 96x96`: not a refused size (`encctl hevc 96 96` passed on
  2026-11-22) but the helper's open that never came back (`did not answer an open in 2500 ms ... futex_wait_queue`,
  killed, twice, then no more helpers). The helper and `encctl` now start their binder threads (the camera helper's
  fault of 2026-11-17: a plain executable has none, and Codec2 calls its client back over binder) [I: that this was
  the hang], the helper starts at the boot's first virtio-media session and opens one HEVC encoder at once (`encoder:
  helper: warm-up: ...`, with the encoder's sizes from Android 16's codec store), and a slow open says which MediaCodec
  call it waits in (`encoder: helper: an open of HEVC 96x96 (NV12) has waited 1000 ms in AMediaCodec_configure`). A
  picture below the encoder's smallest size is coded at that size (the guest's SPS crop takes it back).
  `encctl caps` prints the encoders' sizes and Main10 support; `encctl hevc10 96 96` codes a P010 picture.
- **2026-11-28 (takeover session hangs in `AMediaCodec_configure` / `AMediaCodec_start`):** on the `v0.1.44-test` S24
  Ultra `session-mode=takeover` boot, `oneios-encoder` still timed out in `AMediaCodec_configure` / `AMediaCodec_start`
  (falling back to software video decode at 733% CPU and overheating the phone). Three root causes fixed:
  1. `runtime/bridges/camera/spawn.rs` `spawn_with_fd3` now sets `POSIX_SPAWN_SETSIGMASK` with an empty signal mask so
     `oneios-encoder` and `oneios-camera` do not inherit xnuhost's blocked `SIGRTMIN..=SIGRTMIN+3` signals.
  2. `app/switcher/assets/oneios_switch.sh` removed `mediametrics` from `TAKEOVER_DEFAULT` (kept in
     `TAKEOVER_STOPPABLE`), because `AMediaCodec` blocks in `libmediametrics` when `mediametrics` is held stopped.
  3. `runtime/bridges/encoder/backend_ndk.rs` + `helper.rs` mark the background `warm_up()` thread with
     `ignore_open_step_on_thread()` so warm-up calls cannot overwrite the main thread's global `OPEN_STEP` watchdog
     state. Not booted on the phone yet.

### Native AirPlay receiver recovery

When `avconferenced` reports the slices a receiver kept, the native encoder
requests a sync picture on the existing session. Even a report with no
slices triggers recovery. [Negotiated HEVC streams](port-handoff/airplay-codec.md#negotiated-hevc-frames)
carry the final flags byte expected by the AirPlay receiver. This applies
only to AVConference's HEVC stream. Its [screen rate and keyframes](port-handoff/airplay-codec.md#screen-rate-and-keyframes)
now follow the sender, starting at 60 fps and 10 Mbit/s when unspecified.
The [HEVC format description](port-handoff/airplay-codec.md#hevc-format-descriptions)
uses the bit depths and temporal layers in the actual coded stream, including
the 8-bit fallback on a phone that cannot encode P010.
The [codec test](port-handoff/airplay-codec.md#receiver-reports-of-missing-slices)
checks the refresh request, bitrate change, HEVC dependency flags and
both NV12 planes. Host-tested only, phone not booted. Check sustained
motion on the receiver and playback of a separately saved screen recording.

### The video decoder (fix/hw-decode, 2026-11-24; host-tested, built; not yet booted on the phone)

The Rust iKernel route uses its own codec socket and the same MediaCodec helper. Boot 23 advertised an
empty decode list because the native supervisor passed the codec server's empty default mask. It now
uses `decoder` and `decoder-codecs` from the session configuration. Check for a populated
`codec: listening … decode […]` line and a `codec: session N open: decode` line during playback.
The configuration fix is host-tested and Safari playback still needs phone validation.

**The fault [F, `out/session-logs/2026-11-24-mac-gpumem/live.log`].** YouTube in Safari lagged and the phone got hot.
The device was an encoder only (card `oneios-encoder`), so `decs` (videocodecd asked it at 108622 s) listed no
decoder, and iOS decoded the video on the CPU: `oneios-cpu` had com.apple.WebKit.Web at 91-142 %, videocodecd at
15-26 % and mediaplaybackd at 58 % during the video.

**What 24A446 does [F, its VideoToolbox, WebCore and VideoToolboxParavirtualizationSupport, `ipsw dyld extract` of
`out/ios27-cache`].** The paravirtualized decoder takes any codec type the host lists: `vtLoadParavirtualizedVideoDecoders`
registers each `decs` entry, and `VTIsHardwareDecodeSupported` creates a decoder with hardware required (VP9 only
behind `VTIsVP9DecodeEnabledForCurrentProcess`). The guest's messages are `decs +dec dsta dfrm dfin dinv -dec dset
dmul dcop dsup`, plus two that upstream's host did not answer:
- `dcap` (`vtCreateDecoderCapabilitiesDictionary`, in a guest: `,ver ,cod`, answer `,cda`). `VTCopyAV1DecoderCapabilitiesDictionary`
  and `VTCopyHEVCDecoderCapabilitiesDictionary` (WebCore's) send it. The dictionary: `VTSupportedProfiles` (profile
  numbers), `VTPerProfileSupport` (by the profile's number as a string: `VTIsHardwareAccelerated`,
  `VTMaxDecodeLevel`, `VTMaxPlaybackLevel`).
- `dcan` (`CanAcceptFormatDescription`, `,fds`, answer `,can`).
- The tile decoder (`dsts dtil dtfi`) exists too and is not answered (HEIC decoding stays in software).

**The route.** The guest's half is upstream's decoder in `DroidVMVTHost.cpp` (H.264 and HEVC), with staged edit 6
(`tools/oneios-tool/crates/oneios-kernel/src/staged/codec_decode.rs`): VP9 and AV1 (8-bit 4:2:0 only, by their `vpcC`
and `av1C`), `dcap` and `dcan` answered, the surface's kernel mapping kept for the session (upstream mapped and
unmapped about 3 MB of IOSurface per 1080p frame), a SOURCE_CHANGE while streaming taken, and decode counters. The
host's half is xnuhost's same virtio-media device, which now decodes too (`runtime/bridges/encoder/README.md`, "The
decoder"):
- The compressed frames go to the oneios-encoder helper over its socket.
- MediaCodec runs there in asynchronous mode (`decode_ndk.rs`: `video/avc`, `video/hevc`, `video/x-vnd.on2.vp9`,
  `video/av01`; ByteBuffer output asked as NV12).
- The helper writes each picture **straight into the guest's CAPTURE buffer**, in the media pool, which it maps from
  xnuhost's RAM memfd (sent by SCM_RIGHTS after the HELLO).
- The guest copies it once into the IOSurface.
- MediaCodec's callbacks drive the copy. The decoder and one reusable worker
  divide the luma and chroma rows between them by default. The worker blocks
  between pictures. The helper releases the output buffer after both finish.
  The host tests compare the visible bytes with the serial reference at two,
  three, four and eight threads. See the [decoder switches](../runtime/bridges/encoder/README.md#switches-2026-11-23-docsswitchesmd).

**The lines.**
- xnuhost: `decoder: on: mediacodec-helper backend, H.264, HEVC, VP9, AV1 (decoder-codecs=)`,
  `decoder: session N: VP9 1920x1080 on mediacodec-helper`, and
  `decoder: session N: pictures 1920x1080 at a stride of S`.
- The helper: `encoder: helper: decoder: VP9 1920x1080: c2.qti.vp9.decoder, opened in N ms` and
  `encoder: helper: decoder: VP9 1920x1080: output ..., taken`.
- Every 60 s while frames are decoded: `decoder: 60 s: decoded H.264 N, HEVC N, VP9 N, AV1 N of N fed; decode time
  avg A ms, max M ms; dropped N; sessions N, opens refused N (mediacodec-helper)`.
- The guest: `ONEIOS CODEC: decoded: avc1 N, hvc1 N, vp09 N, av01 N; dropped ...; dfrm to Demt avg N us, max N us
  (N frames)` at the codec report's 30 s cadence.

**Switches:** `decoder=auto|off`, `decoder-codecs=` (docs/switches.md).

**Tested [F, the build laptop].**
- `cargo test -p oneencoder`: the decoder's unit tests, and `tests/decoder.rs`. That test runs the guest's V4L2
  sequence over the real transport, through the helper process with a memfd pool (VP9, H.264, AV1) and in-process (AV1,
  HEVC), and checks `decoder=off`. It also runs `encctl decode` on an IVF and an Annex-B file.
- `cargo test -p oneios-kernel --test golden`: the edit on the pinned source.
- The kernel build and prelink (`out/kernel/hwdec-24A446/kernel.kc` `dfd8835e...`, audit 0 failures, stubs 666 good;
  `codec/README.md` has the hashes), and `runtime/build.sh` (elf-check 0 failures). Not booted (no qemu boots: the
  phone is the test).

**Guesses [I].**
- That WebCore offers VP9 and AV1 to YouTube once `dcap` answers.
- That c2.qti's decoders take the in-band parameter sets and give NV12 in ByteBuffer mode.
- That 1080p decodes in time.

`encctl decode FILE` checks the second and third on the phone, and a session's lines the first.

### Galaxy S25 Ultra AV1 playback

In [#666](https://github.com/akshaynexus/OneiOS/issues/666) on SM-S938B, runtime 0.1.125,
iKernel and iOS 27.3 (24C69), Qualcomm's AV1 decoder opened successfully. All 56 sessions
whose first frame began with adjacent sequence headers produced zero pictures from 130 inputs.
The eight sessions with a temporal delimiter between the headers returned all 3,146 pictures.
The log does not identify the application for each session.

The guest prepends the container's `av1C` configuration to the first sample. If that sample
already has a sequence header, the [helper](../runtime/bridges/encoder/README.md) keeps the
stream's header and preserves any temporal delimiter. After a drain it reinserts the cached
header after the delimiter when the next sample lacks a header.
The `galaxy-s25-ultra` profile selects `decoder-av1-seq=1` before either engine starts.
Explicit settings win. No image change is needed.

### Native iKernel VP9/AV1 WebM, odd display dimensions, and `vtpv` capability alignment (2026-12-30)

`runtime/ikernel/src/codec.rs` accepts WebM `vp09` (no `vpcC` atom), `vpcC` v0 (8-byte), WebM `av01`
(no `av1C` atom), and in-band `avc3` streams in `decodable_format` / `accept_format` / `handle_dsta`,
includes `VTDecoderCapabilities` in `handle_decs` and `,ver = 6` + `VTIsHDRAllowedOnDevice` in `handle_dcap`,
and logs refused `dsta` opens via `ikernel: codec: decode refused (...)`. `handle_dsta` also accepts odd
display dimensions within `96..=4096` (e.g. Find My `hvc1 1125x1100` at 3x scale), aligning the host
MediaCodec open up to even coded dimensions (`(dim + 1) & !1`, e.g. `1126x1100`) while preserving the
requested display dimensions in `Dpba` and `Session` and copying full `ceil(width / 2) * 2` NV12 chroma
rows in `copy_nv12_to_surface`. Verified by host `ikernel` `codec::` unit tests; not booted on phone yet.

From `runtime/`, `cargo test --locked -p xnuhost --lib s25_ultra_av1` checks the profile and
rollback. `cargo test --locked -p oneencoder` checks the helper input and restart order.
In a separate host replay, FFmpeg matched all 144 frame comparisons to the clean AV1 clips.
The fix has not been booted on a phone. Look for `only the last kept (decoder-av1-seq=1)`
followed by a nonzero picture count in `codec: session N closed: decode AV1, fed …, pictures …`.

### iKernel video bursts

The [same SM-S938B report](https://github.com/akshaynexus/OneiOS/issues/666) also showed
H.264 drops. One session logged `fed 2017, pictures 1573, dropped 444`. The counters alone
cannot tell how many drops came from a full pool.

In the native codec server, returning a private CAPTURE buffer immediately after copying
its picture let the helper deliver another picture while iKernel still held all eight
destinations. xnuhost now pairs each CAPTURE buffer with space in the client's isolated pool.
The guest's `MSG_RELEASE` makes room for the next picture. Releasing an old picture after
a format change frees its client slot without queuing a buffer in the new format.
Other sessions can keep decoding while one waits.

From `runtime/`, `cargo test --locked -p xnuhost --lib a_decode_burst` exercises a full pool
and checks that the final picture precedes end of stream. The 720×1280 case went from eight
pictures and one drop to nine pictures and zero drops. A separate host replay with synthetic
input delivered all 4,272 pictures across two H.264 sessions at 720×1280 and 1920×1080.
On a phone, compare `codec: session N closed: decode H.264, fed …, pictures …, dropped …`
for similar drained bursts. This change has only been tested on the host.
