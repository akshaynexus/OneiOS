# runtime/bridges/camera: the Galaxy S24 Ultra's cameras for iOS

Owner: fable-camera. The whole path: `docs/hardware.md` section 7. Kernel side: `drivers/camera`. iOS user space:
`userland/camera`.

**State (2026-11-11): built, host-tested; one phone run, which listed the cameras and opened one but got no frame**
("The first phone run" below: the cause found in the sources, fixed, the fix not yet run on the phone). The HAL back
end has never run. Facts from sources are marked [F], inference [I], what must be tried [U].

The crate `onecamera` (Rust, in the runtime's workspace; `runtime/RUST.md`): a port of the C camera bridge, one module
per C file, log lines byte for byte (2026-11-23). The phone runs below were of the C build; **the Rust camera has not
run on a phone yet**.

```sh
cd runtime
cargo test -p onecamera     # 87 unit tests, the helper process and the device (tests/camera.rs, 3), the headers
                            # against a C probe (2) and the NDK's (1); no phone, no Apple files
./build.sh STAGE            # STAGE/bin/oneios-camera and STAGE/bin/camctl (dynamic), with the rest of the runtime
cargo build --release --target aarch64-linux-android -p onecamera --bins   # the two alone: target/aarch64-linux-android/release/
tests/host.sh               # the whole workspace; CI runs it
```

## What it is

```
 camera HAL (Samsung's provider, One UI's kernel)                      guest (XNU in xnuhost)
        |  binder                                                              ^
 oneios-camera  -- NV12 frames -->  memfd ring  -->  xnuhost: oneios,camera  --+-- drivers/camera -> /dev/oneios-camera
 (helper process)  <-- START/STOP -- SOCK_SEQPACKET --  (virtio-mmio device)        -> userland/camera (IOSurfaces)
```

| Module | What |
|---|---|
| `helper.rs` -> `bin/oneios-camera.rs` -> `oneios-camera` | the helper process: xnuhost is static, Android's camera libraries are shared, so (like `oneios-audio`) a small dynamic executable opens the camera. It holds a camera only between START and STOP |
| `backend_ndk.rs` | Camera2 NDK (`ACameraManager`, `AImageReader`, YUV_420_888) through cameraserver; starts the process's binder threads (`android.rs`); a logical camera's hidden physical cameras (the telephotos) as physical streams; every callback counted and printed |
| `backend_hal.rs`, `backend_hal/ffi.rs` | the provider HAL (`android.hardware.camera.provider.ICameraProvider/*`, AIDL) discovered from VINTF manifests (`internal/0` first, then VINTF instances, then `legacy/0`, `default`, `external/0`; `ONEIOS_CAMERA_PROVIDER` overrides; `docs/treble.md`), called over binder the way cameraserver calls it: libbinder_ndk's C API (`ffi.rs`), parcels written by hand to the AIDL files (over a `Parcel` trait, host-tested), our own gralloc buffers (`AHardwareBuffer`) |
| `android.rs` | the platform symbols found with `dlsym` (`platform_symbol`), the binder thread pool (`binder_threads`) |
| `core.rs` | one stream: the back end's picture converted to NV12 straight into the ring; the test back end (a moving picture) |
| `ring.rs` | the frame ring: a memfd, 4 places of the largest picture (`camera-frame=`: 1920x1080 by default, 4096x3072 on the S25 Ultra's row) in NV12, a lock per place so a reader never takes a torn frame |
| `convert.rs` | three-plane YUV to NV12 (planar, NV12 and NV21 layouts, row padding), NV12 to RGB/BGRA (BT.601 full range), PNG |
| `meta.rs` | Android's `camera_metadata` buffer read without its library; which camera is which lens; size and rate choice |
| `link.rs`, `virtio_camera.rs` | xnuhost's end (the library, linked statically into xnuhost): starts the helper, maps the ring read-only (`Camera::helper`, `list`, `start`, `stop`, `frame`, `close`), and the `oneios,camera` device on xh-core's virtio transport (commands answered at once; each frame copied once, ring to guest buffer) |
| `camctl.rs` -> `bin/camctl.rs` -> `camctl` | the phone test |
| `proto.rs`, `msg.rs` | the mirrors of `drivers/camera/oneios_camera_proto.h` and `oneios_camera_abi.h` (checked against the headers by `tests/headers.rs`), the socket's messages |

A frame: NV12, at most the host's limit (`camera-frame=`, below; 1920x1080 by default) and the guest's room, with the sensor's timestamp, a sequence number that rises by one per frame the
camera made (a gap = frames nobody read), the camera's role and how it is turned. Selection: camera by role (`wide`,
`front`, `ultrawide`, `tele3`, `tele5`; assigned from each camera's facing and 35 mm equivalent focal length), picture
size (the same if the camera has it, else the smallest of the same shape above it unless that has more than twice the
pixels and a smaller one two thirds of them, else the largest below it; a shape the camera lacks is asked in its
largest size's shape; within the limit and the guest's room, "Sizes and rates" below), frames a second (the camera's fixed range at that rate, else the nearest; above the
size's own top rate, a constrained high-speed session when the HAL lists one for that size, "Sizes and rates" below). A role goes first to a camera listed by itself, then to a logical camera, last
to a physical camera that is only reached through its logical camera.

## The first phone run (2026-11-11), the cause and the fix

SM-S928B, Android 17 (`CP2A.260605.016.S928BXXU6EZIF`), fork 0.4.75, runtime 0.1.1, root through KernelSU, One UI
running:

```
$ camctl --backend ndk list
back end: ndk, 4 cameras
 0  id 0  wide      back  6.30 mm (35 mm equivalent 22)  sensor 4080x3060  turned 90   logical
 1  id 1  front     front 3.30 mm (25)                   sensor 4000x3000  turned 270
 2  id 2  ultrawide back  2.20 mm (14)                   sensor 4000x3000  turned 90
 3  id 3  other     front 3.30 mm (30)                   sensor 3392x2544  turned 270
 (YUV sizes up to 1920x1080; fps ranges 15-15 24-24 15-30 30-30 15-60 60-60)
$ camctl --backend ndk --camera wide --frames 90 capture
oneios-camera: ndk: camera 0 (wide) 1280x720 at 30-30 fps
camera: id 0 (wide), asked 1280x720 at 30 fps, got 1280x720 at 30 fps
no frame arrived
```

So with One UI running a root client is let in: the camera opened, the session was configured and the repeating
request accepted, with no error. The 3x and 5x are not cameras of their own: they sit behind logical camera 0.

**Cause [F AOSP `android17-release`, I that it is the only one]: the process had no binder threads.** Everything
cameraserver sends a client comes as a binder call *into* the client: the device callbacks (`ICameraDeviceCallbacks`:
capture started, result, error, idle; `frameworks/av/camera/ndk/impl/ACameraDevice.cpp`, `ServiceCallback`) and the
pictures themselves, because the `AImageReader`'s buffer queue lives in the client and cameraserver's request thread
calls its `dequeueBuffer`/`queueBuffer`. An app gets binder threads from zygote. A plain executable has none, and
neither `libcamera2ndk` nor `libmediandk` starts any (no `startThreadPool` in `camera/ndk/impl/` or
`media/ndk/NdkImageReader.cpp`). `openCamera`, `createCaptureSession` and `setRepeatingRequest` still succeed:
cameraserver's calls back *during* a call of ours are served on the calling thread. After that cameraserver's first
`dequeueBuffer` waits for a thread that never comes: no frame, and no error either, since the error callback is a
binder call too. That is exactly the run above. The old code also passed no capture callbacks and printed no session
callback, so nothing showed where it stopped.

What was read and ruled out as the cause [F the same branch, `services/camera/libcameraservice/CameraService.cpp`,
`utils/AttributionAndPermissionUtils.cpp`]:

- uid state: `UidPolicy::isUidActiveLocked` returns true for every uid below 10000 ("Non-app UIDs are considered
  always active"). A root client is never held for not being the top app. An idle uid is not starved of frames
  anyway: cameraserver disconnects it with `ERROR_CAMERA_DISABLED`.
- app-ops: a native client with a uid below 10000 is a "system native client" and gets no `AppOpsManager`
  (`BasicClient`'s constructor), so no camera op is checked or started.
- the camera privacy switch and device policy refuse at `openCamera` (`ERROR_DISABLED`); the open succeeded.
- the reader: `AImageReader_new` already asked for YUV_420_888 with the CPU-read usage; the request already was
  `TEMPLATE_PREVIEW` with the reader's window as its target. Not the cause.
- [I] Samsung's cameraserver may add a policy of its own for native clients. Nothing in the run points to it, and
  it cannot be read; the callbacks now print whatever it sends.

**The fix (the C's `backend_ndk.c` and `backend_hal.c: cam_binder_threads`; in Rust `backend_ndk.rs` and `android.rs: binder_threads`):**

- the binder thread pool is started before the camera manager is made (`ABinderProcess_setThreadPoolMaxThreadCount(4)`,
  `ABinderProcess_startThreadPool`: platform symbols of `libbinder_ndk`, found with `dlsym` as the HAL back end
  already did for itself). Ordinary threads: no realtime class, no nice value;
- the repeating request carries capture callbacks (started, completed, failed with its reason, sequence ended or
  aborted, buffer lost); the session's (active, ready, closed) and the device's (disconnected, error with its code's
  name) are printed; every NDK status is printed with its name; a failed frame-rate entry is no longer ignored;
- at the stop, when no picture came (or with `-v`), one line with all the counters and a `stopped at:` line that
  names the stage;
- the reader is made with `AImageReader_newWithUsage(..., AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN, 4)` (the same usage
  as before, now said). Callback threads: the NDK's own (the camera manager's looper for the device and capture
  callbacks, the reader's looper for pictures); the binder pool feeds both.

**Telephotos:** `ndk_list` adds, after cameraserver's list, each logical camera's physical cameras that are not
listed by themselves (`ACameraMetadata_isLogicalMultiCamera`, i.e. `ACAMERA_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS`; their
characteristics by `ACameraManager_getCameraCharacteristics` on the physical id). They get roles like any camera
(`tele3` below 90 mm equivalent, `tele5` above) and the list shows `physical camera of id 0`. Capturing one opens
the logical camera and makes the stream with `ACaptureSessionPhysicalOutput_create(window, <physical id>)`; the
request is the logical camera's preview template with that window as the target. [U] whether Samsung's HAL gives a
physical YUV stream alone; if `createCaptureSession` refuses it (`ERROR_STREAM_CONFIGURE_FAIL`), the second way is
the logical camera with a zoom ratio: `camctl --camera wide --zoom 3` (or `5`) puts `ACAMERA_CONTROL_ZOOM_RATIO`
into the request and cameraserver picks the lens. Since 2026-12-10 `--zoom` goes through `Core::set_zoom`, as iOS's
zoom does, for every back end (`--backend hal --zoom 3` is the session's way; section "Zoom from iOS").

**If frames still do not arrive with binder threads:** the `stopped at:` line and the callbacks say where. Then the
HAL back end is the route with One UI running too (`--backend hal`, the Experimental rows of the fork's screen); it
has never run, so its first run decides.

## Which route, and why

Both are built; `auto` picks **the NDK while system_server runs, the provider HAL when it does not**.

- **Camera2 NDK through cameraserver does not work in a session** [F AOSP android15-release, I for Samsung's build].
  `CameraService::validateClientPermissionsLocked` (frameworks/av, `CameraService.cpp`) refuses every caller outside
  cameraserver's own process unless `checkPermissionForPreflight(android.permission.CAMERA)` passes; that is
  `PermissionChecker` (frameworks/native `libs/permission`), which asks the `permission_checker` binder service. The
  service is in system_server. With it gone `getService()` waits 10 s, gives up, and `checkPermission` returns
  `PERMISSION_HARD_DENIED`: `ERROR_PERMISSION_DENIED` for uid 0 too. The other two checks would pass: the uid-state
  check (`UidPolicy::isUidActiveLocked`: "Non-app UIDs are considered always active", and "if activity manager is
  unreachable, assume everything is active"), and app-ops (no `AppOpsManager` for a system native client, uid below
  10000 with no package name). The vendor-facing `android.frameworks.cameraservice.service.ICameraService/default`
  ends in the same `connectDevice`, so it is no way round.
- **The provider HAL directly needs nothing of system_server**: it is what cameraserver itself talks to, and what a
  GSI's framework reaches on Samsung's vendor half. Cost: cameraserver does not know the camera is open (it is idle in
  a session, and the return restarts it), and the parcels are ours (interface versions 1 to 3, later fields skipped
  by each parcelable's size).
- With One UI running the NDK is the polite way (cameraserver keeps its book, the privacy indicator shows), and it is
  the cross-check for the HAL back end: the same camera, the same picture.

## Into xnuhost (done: `runtime/xnuhost/src/session/bridges.rs`, `runtime/loader`)

`Camera::helper("<runtime>/bin/oneios-camera", backend)` then `onecamera::virtio_camera::create(base, spi, Some(camera))` ->
`XL_DEV_CAMERA`, node `/arm-io/camera`, compatible `oneios,camera`. `Camera::close` at the stop (explicit: the device holds the camera). Environment:
`ONEIOS_CAMERA=0` leaves the device out; `ONEIOS_CAMERA_BACKEND=auto|ndk|hal|test`; `ONEIOS_CAMERA_VERBOSE=1`.
`runtime/build.sh` stages `bin/oneios-camera` and `bin/camctl`. `test` gives the guest a moving picture with no camera.

The device tree's camera nodes (2026-11-22, `docs/hardware.md` 7, "The camera nodes"): before it builds the tree,
xnuhost waits for the helper's list with `camera.list(OC_MAX_CAMERAS, 3 s)` (`Bridges::describe_cameras`) and tells the loader
which roles there are (`Machine::cameras`: a back one, the front one). `Camera::list` sleeps on a condition
variable that the receive thread signals when the list (or the helper's end) comes; until then it was a 5 ms
sleep-and-look loop. On the phone the list came 170 ms after the helper's start. Line: `camera: iOS is told of a rear
camera and a front camera (3 cameras from the helper)`.

The session: the helper starts with xnuhost and ends with it (its socket closes; `PR_SET_PDEATHSIG`; it is in the
session's cgroup). It opens no input device, asks for no realtime class or nice value, writes nothing under `/sys`,
and never blocks xnuhost: commands to it are non-blocking sends, a full socket drops a frame note, not a frame.
SIGKILL is enough for xnuhost; for the HAL see "In a session", point 4.

## On the phone: camctl (root, One UI running)

```sh
cd /home/akshay/Documents/GitHub/OneiOS && runtime/build.sh STAGE
adb -s R5CX315X6FT push STAGE/bin/camctl STAGE/bin/oneios-camera /data/local/tmp/
adb -s R5CX315X6FT shell chmod 755 /data/local/tmp/camctl /data/local/tmp/oneios-camera

# 1. The cameras: by cameraserver, then by the HAL (the HAL lists more ids: every sensor and Samsung's hidden ones).
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend ndk list'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend hal list'"

# 2. 90 frames from the wide camera, one written as a PNG, the frame rate reported. Both back ends.
#    -v: the steps and the session's callbacks. -vv: every capture callback and every picture.
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -v --backend ndk --camera wide --frames 90 capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -v --backend hal --camera wide --frames 90 --out /data/local/tmp/oneios-camera-wide-hal.png capture'"
adb -s R5CX315X6FT pull /data/local/tmp/oneios-camera-wide.png
adb -s R5CX315X6FT pull /data/local/tmp/oneios-camera-wide-hal.png

# 3. The other cameras, 1920x1080, 60 fps. A role the list does not show: use --camera id:<id> from the list.
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend hal --camera front --size 1920x1080 capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend hal --camera ultrawide capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend hal --camera tele3 capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend hal --camera tele5 capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend hal --camera wide --fps 60 --frames 180 capture'"

# 3a. The telephotos through cameraserver: physical cameras of logical camera 0 (the list shows them after the
#     four listed cameras, with their roles). If the physical stream is refused: the logical camera with a zoom ratio.
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -v --backend ndk list'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -v --backend ndk --camera tele3 capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -v --backend ndk --camera tele5 capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -v --backend ndk --camera wide --zoom 3 --out /data/local/tmp/oneios-camera-zoom3.png capture'"
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -v --backend ndk --camera wide --zoom 5 --out /data/local/tmp/oneios-camera-zoom5.png capture'"

# 4. Through the helper process, as xnuhost uses it (socket, ring descriptor, frame notes).
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --camera wide helper /data/local/tmp/oneios-camera'"

# No camera at all: the transport alone.
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl --backend test capture'"
```

### When no frame arrives: the diagnostic run

Everything at once: every callback and picture from camctl (`-vv`), cameraserver's own state while the stream should
run (`dumpsys media.camera`: the client, the stream, its buffer counts), and the log. Three files to send back:

```sh
adb -s R5CX315X6FT shell "su -c '/data/local/tmp/camctl -vv --backend ndk --camera wide --frames 90 capture > /data/local/tmp/camctl-ndk.txt 2>&1 & sleep 6; dumpsys media.camera > /data/local/tmp/camctl-dumpsys.txt 2>&1; wait; logcat -d -t 20000 > /data/local/tmp/camctl-logcat.txt'"
adb -s R5CX315X6FT pull /data/local/tmp/camctl-ndk.txt
adb -s R5CX315X6FT pull /data/local/tmp/camctl-dumpsys.txt
adb -s R5CX315X6FT pull /data/local/tmp/camctl-logcat.txt
```

On the phone alone (a root shell, the staged runtime's `bin/camctl` or `/data/local/tmp/camctl`), the same line
without `adb ... shell "su -c '...'"`. `camctl-ndk.txt` ends, when no picture came, with for example:

```
oneios-camera: ndk: callbacks: session active 1, ready 0, closed 0; captures started 0, completed 0, failed 0; buffers lost 0; device errors 0; images 0 (unreadable 0)
oneios-camera: ndk: stopped at: the session went active but the sensor started no capture (the HAL holds the request)
```

| `stopped at:` | Meaning |
|---|---|
| `no callback at all after setRepeatingRequest` | cameraserver's calls do not reach this process (the state of the first run), or it never began the request: `camctl-dumpsys.txt` shows whether the client and its stream exist |
| `the session went active but the sensor started no capture` | the request is with the HAL and no shutter came back |
| `captures fail or lose their buffer` | the `capture failed` / `picture buffer lost` lines above it have the frame and the reason |
| `captures start but no result and no picture comes back` | the HAL started the sensor and returns nothing |
| `results arrive without pictures` | the reader's buffer queue: format, usage or size |
| `the device error above` | `device N: error ...` has the code: `ERROR_CAMERA_DISABLED` is a policy (this uid, the privacy switch), `ERROR_CAMERA_DEVICE` the HAL, `ERROR_CAMERA_SERVICE` cameraserver |

A good run prints `frames: 90 read, 0 missed`, `fps: 30.00 by the sensor's time`, `picture: 1280x720 NV12 ... mean luma
<not near 0>` and `wrote /data/local/tmp/oneios-camera-wide.png`; exit code 0. Options: `--camera wide|front|ultrawide|
tele3|tele5|id:ID|INDEX`, `--size WxH` (default 1280x720), `--fps N` (30), `--frames N` (60), `--out FILE.png`,
`--nv12 FILE` (the same frame raw), `--zoom RATIO` (every back end; `list` shows each camera's `zoom LO-HI`), `-v`,
`-vv`. The diagnostic lines go to stderr with the prefix `oneios-camera:`; the result lines on stdout are unchanged. Close One UI's Camera app first: one client per
camera. For the helper inside xnuhost: `ONEIOS_CAMERA_VERBOSE=1` is `-v`, `ONEIOS_CAMERA_VERBOSE=2` is `-vv`.

What can go wrong, and what it means:

| Line | Meaning |
|---|---|
| `no frame arrived`, and `ndk: stopped at: ...` before it | the table under "When no frame arrives" |
| `ndk: no binder threads (...)` | this Android's `libbinder_ndk` lacks `ABinderProcess_startThreadPool`: no callback and no picture can arrive |
| `ndk: device 0: disconnected ...` or `ndk: device 0: error N ...` | cameraserver took the camera away, with the reason |
| `ndk: ACaptureSessionPhysicalOutput_create failed` or `createCaptureSession failed ... ERROR_STREAM_CONFIGURE_FAIL` for `tele3`/`tele5` | the HAL gives no physical stream alone: `--camera wide --zoom 3` |
| `ndk: openCamera failed ... status -10013 ERROR_PERMISSION_DENIED`, after 10 s | cameraserver could not ask system_server: expected in a session, not with One UI running |
| `hal: no service android.hardware.camera.provider.ICameraProvider/internal/0` | another instance name on this build: `adb shell service list \| grep camera.provider` |
| `hal: ...ICameraProvider/internal/0 was not registered at the start (restarting?): there after N ms` | the provider was ending or starting when the helper started (xnuhost's `host-provider-swap-max` ends it at a session's start; init starts it again); the helper waited for it (2026-12-12, at most 15 s, `PROVIDER_WAIT`), and xnuhost waits for the helper's list up to 18 s after such a restart (`camera: the helper's list (N cameras) came N ms after the camera provider's restart`) |
| `hal: ...internal/0 is declared but not registered in 15 s: the next provider`, then `hal: using camera provider .../external/0` and `hal: 0 cameras` | the declared provider did not come back in time: no camera this session (zm129 had this before the wait: the provider ended 3.5 s before the helper started, `external/0` taken with 0 cameras) |
| `hal: open: exception -8, camera status 2` | camera in use (One UI's Camera app, face unlock) |
| `hal: camera N: the start failed (...; K in a row): the next start goes to the HAL W ms after this` | the HAL refused the start; the guest asks again at once, so the next start is held 250 ms, then twice as long each time, at most 5 s (runtime-post14, `StartBackoff`; zm131 asked every 100 ms all session after the HAL's device was left broken: restart the provider from One UI) |
| `hal: configureStreams ... status 1` or `4` | The HAL refused an advertised stream. The helper tries the largest smaller mode of the same aspect ratio on the same lens once, if one is advertised. If both modes fail, send the `-v` output. |
| frames start, then `no frame arrived` with the hal back end | the HAL's calls back into camctl are refused: `adb shell su -c dmesg \| grep avc` |
| `mean luma` near 0, `(black ...)` | the lens is covered, or the stream is not what it says |

### In a session on the S25 Ultra (SM-S938B, 2026-12-09): the HAL waits for the sensor service

Samsung's provider (`vendor.samsung.hardware.camera.provider-service_64`) opens and configures the streams for a
client that is not cameraserver, then one of its threads waits for
`android.frameworks.sensorservice.ISensorManager/default`, once a second and for ever (logcat `Waited one second for
android.frameworks.sensorservice.ISensorManager/default`). That service lives in system_server, which a session
stops, so no result and no frame ever came (`camctl --backend hal --camera wide` in a session: the same).

`backend_hal/ffi.rs` (`stand_in_sensor_manager`) now registers, once per process and only when the name is not
served, a stand-in `ISensorManager/default` with no sensors (every call answers the service-specific error
`RESULT_NOT_EXIST`, 1; `getInterfaceVersion`/`getInterfaceHash` like a stub). Its binder dies with the helper, so at
the return One UI's own sensorservice registers the name again. Lasting line: `hal:
android.frameworks.sensorservice.ISensorManager/default is not running (system_server is stopped): a stand-in with no
sensors is registered (status 0)` (or `was refused (status N)`).

Phone proof (2026-12-09 23:04, runtime 0.1.71 with this branch's xnuhost, `oneios-camera` and `camctl`): the line
above with status 0, then `hal: camera 1 (front) 1920x1080 at 30-30 fps`, `camera: on: 1920x1080 at 30 fps`; iOS:
`stream Front Ultra Wide Camera: the first frame: 1920x1080, camera 2, turned 270`, `PrimaryScaler: the first picture
given (884x1178 '420f' from 1920x1080)`, `BWImageQueueSinkNode (Displayed Frames) First frame`, and the Camera app
shows a live front-camera picture. The provider's `WriteToResultMetadataQueue ... failed: Function not implemented`
warnings are expected (we take no result queue; results come in the parcel).

Still seen after this: a crash of the provider (`Camera FWK Server Binder is dead`, SIGABRT) when the helper's earlier
session died with the camera held; the provider's init restarts it.

A hung provider (2026-12-10, `out/session-logs/cam8`): in one boot the provider never answered the open. Its threads
waited in `fastrpc_wait_for_completion` (CamX ML init on the cDSP, last logcat line `libbitml_nsp_79na_skel.so`), so
there was no `camera: on` and iOS said only `no frame: Resource temporarily unavailable`. `setprop ctl.restart
sec-camera-provider` from One UI cleared it, and the next boot had frames. `core.rs` now says it (lasting lines):
`camera N: the camera service has not answered the open for 10 s (a hung HAL: ...)`, and `camera N: the open was
answered after S s` when the answer is late (booted: cam9, cam10).

The cause (cam9, 2026-12-10): both hangs came after an earlier session had streamed. At the end of a session xnuhost
shut the helper's socket and exited about 0.5 s later without waiting; the helper was inside the HAL's flush and
`close` (the last lines were `hal: error 3/4 for frame N`, never a close), and the session's cgroup ended it there.
The provider then hung in the next open. `link.rs` (`Camera::close`) now waits up to 3 s for the helper, on a pidfd
(`spawn::reap_within`, no loop), and says `the camera helper closed the camera and ended in N ms` (or that it had
not ended); the helper says `the camera is closed (N ms): the end`. Host-tested (`cargo test -p onecamera`, a
`reap_within` test). Booted 2026-12-10 (cam10): `the camera helper closed the camera and ended in 15 ms` at the return.

The back camera's hang (cam10, 2026-12-10): a fresh provider, no session before, and the rear open still waited.
The provider's binder table (`/dev/binderfs/binder_logs/proc/PID`) showed its own outgoing call to cameraserver (code
2, the torch status: the rear cameras have a flash, the front ones none) waiting 95 s. cameraserver runs on in a
session whose switch does not stop it (the OneOS app installed here wrote no `Android takeover: stopped` line), and
without system_server its binder threads wait for ever. `setprop ctl.stop cameraserver` in the session ended the call:
`camera 0: the open was answered after 183 s`, `hal: camera 0 (wide) 1920x1080 at 30-30 fps`, and the Camera app
showed the back camera, upright, with 1x and 2x. `backend_hal/ffi.rs` now does it: when system_server is gone (no
`ISensorManager`), it stops a running cameraserver for the session and starts it again at the helper's end (the
return's zygote restart list restarts it too). Lines: `hal: cameraserver runs without system_server (a session):
stopped for the session ...`, `hal: cameraserver started again (status 0)`. Built for Android, not booted.

## In a session (system_server stopped): still to check [U]

A quick stand-in for a session, over USB adb only: `adb -s R5CX315X6FT shell "su -c stop"` stops zygote and
system_server (also surfaceflinger, audioserver and netd: the screen goes dark; cameraserver and the HALs stay);
`adb -s R5CX315X6FT shell "su -c start"` brings One UI back. Between the two, or in a real session:

1. `camctl --backend ndk --camera wide capture`: expected `permission denied` after about 10 s. If it captures,
   Samsung's cameraserver differs from AOSP here and the NDK route works everywhere.
2. `camctl -v --backend hal --camera wide capture`, then `front` and `ultrawide`: the route a session uses. The
   first run on the phone decides whether Samsung's HAL takes a plain YCbCr_420_888 stream with empty session
   parameters from a client that is not cameraserver, and whether it manages buffers itself (`-v` prints it).
3. `camctl list` with no `--backend` must say `back end: hal`; `camctl helper /data/runtime/bin/oneios-camera` in the
   session's namespace.
4. Kill the helper while it streams (`kill -9`), then capture again. If the camera stays "in use", the provider
   kept our session: its init service must then be restarted at the return (oneos asked for the name on the board;
   `adb shell getprop | grep -i 'init.svc.*camera'`).
5. After the return to One UI: the Camera app opens and shows a picture.
6. The sensor's timestamps: whether `fps by the sensor's time` is right for all five (the time base differs per HAL).

## Zoom from iOS (2026-12-10; host-tested and built, not booted)

The zoom ratio follows the torch's path: the plug-in's `oneios_camera_reader_set_zoom` or
`oneios_camera_control_transient(ONEIOS_CAMERA_ZOOM, ...)` (`userland/camera`), the kernel's `ONEIOS_CAMERA_ZOOM = 8`
(`drivers/camera/README.md`, "Zoom"), `OC_CMD_ZOOM = 5` on queue 0 (role in `role`, ratio x1000 in `width`; outside
100..=100000 or a role above `OC_ROLE_OTHER`: EINVAL, answered by `virtio_camera.rs` itself), `Kind::Zoom = 8` to the
helper (`link.rs` `Camera::set_zoom`; `a` = role, `b` = ratio x1000, 0 = forget; `a = ZOOM_ALL_ROLES` forgets every
role, which a guest reset sends), then `Core::set_zoom` (`core.rs`).

- **The core keeps the last ratio per role** (role 0 = the running, else the last camera, else the wide one). A running
  stream of that role gets it at once through `Backend::set_zoom` (a default no-op for a back end without a zoom);
  every start passes the role's ratio (0 = none) to `Backend::set_zoom` before the open, so a restart (size, rate)
  or a camera switch and back begins at it.
- **HAL** (`backend_hal.rs` `zoom_ratio`, `request_settings`; `backend_hal/ffi.rs`): the ratio is clamped to the
  camera's `CONTROL_ZOOM_RATIO_RANGE` (characteristics tag 0x1002e, `CamInfo::zoom_range`, read in `meta.rs`);
  a camera without that range gets no zoom tag. At the open it goes into the preview template as
  `CONTROL_ZOOM_RATIO` (0x1002f, float; `meta::set_f32` adds the entry when the template has none, as cameraserver's
  `ZoomRatioMapper` does, growing a full buffer by one entry and keeping a sorted one sorted). While streaming the
  request thread's next settings are the template with the torch's flash mode and the new ratio (`WAKE`), so the
  repeating request changes without a restart and Samsung's logical camera 0 switches lenses itself (S25 Ultra:
  `CAM_AUTO_NORMAL_UW_W_T_MCX`, 0.6x ultra-wide, 1x wide, 3x and 5x teles). The same ratio again sends nothing;
  a forgotten ratio goes back to 1x. Torch and zoom patches both start from the template, so neither undoes the other.
- **NDK** (`backend_ndk.rs`): the ratio goes into the next start's request (`ACAMERA_CONTROL_ZOOM_RATIO`), not into a
  running one; a session uses the HAL.
- **Log lines** (helper, `oneios-camera:` prefix): `hal: camera 0 zoom 3.00 at the open (range 0.60-100.00)` at a
  start with a ratio; `hal: camera 0 zoom 3.00 (range 0.60-100.00)` for a change while streaming, at most one a
  second (a pinch sends many); `hal: camera 0 has no zoom ratio range: zoom 3000/1000 not set`; on a refused
  message `zoom role R ratio N/1000: <errno>`. Nothing per frame.
- **The guest's camera list** (`OcCamera`) does not carry the range: the entry is 32 bytes with no spare field and
  the plug-in copies that layout, so a wider entry would not be backward compatible. `camctl list` shows it.
- **Phone check** (not run yet): `camctl --backend hal --camera wide --zoom 0.6` (then `3`, `5`) `capture` from One UI,
  and the lines above in `xnuhost.log` (`oneios-tool phone log --grep zoom`) in a session while pinching in the
  Camera app.

## Exposure from iOS (2026-12-10, Smart HDR's EV- frame, zm57; host-tested and built, not booted)

A photograph's EV- frame (`userland/camera/README.md`, "The photograph's EV- frame and its LTM metadata") takes the
zoom's path: the plug-in's `oneios_camera_exposure_transient`, the kernel's `ONEIOS_CAMERA_EXPOSURE = 1`
(`drivers/camera/README.md`, "Exposure"), `OC_CMD_EXPOSURE = 6` on queue 0 (role in `role`, bias in milli-EV as an i32
in `width`, frames in `height`; outside -4000..=4000, 1..=8 frames or a role above `OC_ROLE_OTHER`: EINVAL from
`virtio_camera.rs`), `Kind::Exposure = 9` to the helper (`link.rs` `Camera::set_exposure`; `a` role, `b` bias, `c`
frames), then `Core::set_exposure` (EINVAL, ENODEV, EAGAIN without a running stream of that role, else
`Backend::set_exposure`, whose default is ENOTSUP: the NDK and test back ends). Sent, not waited for: the frames say
what they got.

- **Each frame's exposure** goes to the sink with the picture (`FrameSink::frame_exposed`, `core::Exposure`) and into
  `OcFrame::reserved` (`[0]` the exposure time in microseconds, `[1]` `proto::exposure_pack(iso, bias)`); the guest
  driver puts them in the NCFRAME1 header (`mode`, `gain`, `margin`).
- **HAL** (`backend_hal.rs` `ExposurePlan`, `exposure_settings`, `result_ae`; `backend_hal/ffi.rs`): results'
  metadata is read (`read_results` with `want_meta`) for every frame while the stream runs (2026-12-11; until then
  only while the plan wanted the AE's values, so after about frame 22 every frame and still went out with exposure 0
  and ISO 0, zm71-zm73; "The frame's capture result" below). An ask clears the AE's values and waits
  for fresh ones (`SENSOR_EXPOSURE_TIME`, `SENSOR_SENSITIVITY`, `SENSOR_FRAME_DURATION` of a result; never a biased
  frame's own); the next request then carries the stream's own settings (torch, zoom) with `CONTROL_AE_MODE` OFF,
  `SENSOR_EXPOSURE_TIME` = the AE's x 2^(bias/1000) (at least 1 us, at most the frame duration), the AE's
  `SENSOR_SENSITIVITY` and `SENSOR_FRAME_DURATION` (`meta::set_one` adds an entry a template has not got, an int64
  one at the end of the data part); further frames repeat those settings, and the request after them carries the
  stream's own again (the AE on). That frame's picture goes to the sink with the values asked and the bias; the
  frames near it with the AE's latest values. A high-speed batch answers ENOTSUP. No AE values within 30 requests
  (results only by the FMQ, which the helper does not read): the ask is dropped and said.
- **Log lines** (helper): `hal: result metadata inline from frame N (B bytes)` or `hal: frame N's result metadata by
  the FMQ (B bytes): no AE values until it comes inline` once a stream; `hal: camera 0 exposure -2.00 EV asked for 3
  frame(s) from request N`; the proof `hal: frame N exposed at -2.00 EV: 2.083 ms ISO 125 (the AE's 8.333 ms ISO 125),
  luma mean L against L0 of frame M` (the mean of every 16th pixel of every 16th row of the biased picture against the
  latest unbiased one, measured only around an ask); `hal: exposure -2.00 EV not taken: no AE values in 30 requests
  (results by the FMQ?)`; on a refused message `exposure role R bias B milli-EV for N frames: <errno>`.
- **Tests:** `backend_hal.rs` `exposure_bias`, `luma`, `results_and_returns`; `meta.rs` `set_manual_exposure`;
  `core.rs` `exposure_to_the_running_camera`; `proto.rs` `exposure_words`; `tests/headers.rs` against the C headers.

## A still stream beside the stream (2026-12-10, Live Photo; host-tested and built, not booted)

A photograph without switching the stream, as Android's camera takes one: a second HAL output at the photograph's size
is configured beside the preview at the open, and each still the guest asks is one capture request that targets both
outputs. The preview keeps its size and rate (zm63-zm65: the stream was switched to 4080x3060 for each photograph,
about 11 fps, Iris's movie -11800, and the EV- frame came 3 s after its ask).

- **Asked by the guest** (`drivers/camera/README.md` "A still stream beside the stream"): START's
  `oc_request.still_width`/`still_height`, then `OC_CMD_STILL` (role, bias, tag) per still. `virtio_camera.rs` passes
  them to `link.rs` (`start_with_still`, `request_still`; `Msg::Start.status` = still w << 16 | h, `Kind::Still = 10`
  with `a` role, `b` bias, `c` tag; `State.seq` gives back the still size the camera took, 0 for none).
- **Core** (`core.rs`): `start_with_still` picks the still size within the frame limit and the guest's room
  (`pick_size_within`) only when the host takes still streams (`still_enabled`: `ONEIOS_CAMERA_STILL` not `0` and a
  frame limit above 1920x1080, the S25 Ultra's row), the session is an ordinary one, the still is larger than the
  stream and gives the stream's rate. Else `camera X: no still stream for a WxH photograph: <why>`. `Backend::set_still`,
  `still_size`, `request_still` (default ENOTSUP); `FrameSink::still` writes the ring's still lane.
- **The ring's still lane** (`ring.rs`): `CAM_RING_STILL_SLOTS` (1) places after the stream's slots, their own
  `still_latest` (header offset 32; `still_slots` at 20), so a still never takes a stream slot and the stream never
  overwrites a still. The memfd's pages are made only when written.
- **xnuhost** (`link.rs`, `virtio_camera.rs`): a still waits in the lane until a guest buffer is posted and goes before
  the stream's frame (`deliver_still`). Line: `camera: still TAG to the guest: WxH at B milli-EV, exposure U us, ISO I, a capture
  result from the HAL, N ms after the ask` (ISO and the capture result since 2026-12-11).
- **HAL** (`backend_hal.rs` `write_session_configuration`'s `still`, `write_still_request`, `read_hal_streams`,
  `StillPlan`; `backend_hal/ffi.rs`): `configureStreams` with two outputs: id 0 the stream, id 1 (`STILL_STREAM`)
  YCbCr_420_888 at the still size, CPU-read. A HAL that refuses the pair gets the stream alone:
  `hal: camera N: configureStreams refused a still stream WxH beside WxH: the stream alone (photographs from the
  stream)`. The still stream gets at most 2 buffers of its own (`STILL_BUFFERS`); with the HAL's own buffer management
  `requestStreamBuffers` hands out only that stream's buffers for it. Line at the open: `hal: still stream WxH beside the
  preview WxH (N buffers, format F, the HAL's at most M)`. A still asked (`hal: camera N still TAG at -2.00 EV asked at
  request R`) is armed when a still buffer is free. It asks the exposure plan for one frame (at 0 EV too since
  2026-12-11, below), and goes with that manual request, or with the next one once the exposure is dropped. The
  request carries both buffers
  (`processCaptureRequest` with two `StreamBuffer`s). The still's picture goes to `FrameSink::still` with its tag and
  exposure. A still buffer back without a picture says `hal: still TAG lost: ...`. The stream's picture of that request
  carries the bias too, so the guest's preview skips it.
- **The stills' exposure (2026-12-11; host-tested and built, not booted).** zm77 to zm79 (a dark room at night): the
  stills at 0 EV went under the AE, the HAL reporting 29.994 ms ISO 4085, and came out at mean Y 2 (the plug-in's
  line), while the -2 EV still, manual at 7.499 ms ISO 4085, came out at mean Y 4 (`hal: frame 869 exposed at -2.00
  EV: ... luma mean 7 against 2 of frame 868`): at night the HAL's manual frame at the AE's ISO and a quarter of its
  time is brighter than its AE frames, so the photograph's EV- frame was brighter than its EV0 ones and NRF fused a dark
  bracket. In daylight (zm75, zm76: 19.98 ms ISO 92) the -2 EV frame was as a quarter of the light should be (luma 46
  against 90). Now every still is a manual request the exposure plan makes: at 0 EV the AE's latest values with the AE
  off, at -2 EV the same ISO and a quarter of the time, so the bracket's frames differ by their bias alone
  (`StillPlan::asks_exposure`, `manual_ev0`). The request after a manual one gives the AE back even when the next
  still's ask already waits for fresh AE values (`ExposurePlan::next_request`): the HAL never repeats the manual
  settings, and no manual frame's result passes for the AE's. Each still waits for a fresh AE result (a few frames).
  Lines: at the open `hal: still stream WxH beside the preview WxH (...); stills at 0 EV manual at the AE's values
  (ONEIOS_CAMERA_STILL_EV0=ae: under the AE)`; per still `hal: frame N exposed at +0.00 EV: T ms ISO I (the AE's T ms
  ISO I), luma mean L against M of frame N-1` (the stream's picture of that request against the AE's before it) and
  `hal: still TAG as the HAL gave it (WxH): mean Y Cb Cr; N bright samples (Y 64+, every 2nd pixel of every 4th row)
  Cb Cr` (`still_means`; the plug-in's `the photograph is given (...; mean ...; N bright samples (Y 64+) Cb Cr)` samples
  its NV12 copy the same way: the lamps' colour before the guest and in it). Rollback: `ONEIOS_CAMERA_STILL_EV0=ae` in
  the helper's environment (0 EV stills under the AE, as before). Test: `backend_hal.rs` `still_bracket_exposure`,
  `luma`.
- **The EV- frame on the lamps' flicker grid (2026-12-11, zm104; host-tested, not booted):** indoors at 30 ms ISO
  1502 (tele) and ISO 2951 (wide) the -2 EV still went at 7.5 ms and the same ISO, a quarter of the 10 ms period of
  50 Hz mains lamps: its picture was banded, and NRF refused the bracket (`FusionRemixStage` -73367 at `:1924`, its
  flicker and grey-ghost test against the EV0 frames; then `DenoiseFusePipelineV4.m:1725`, -73461, the photograph
  -12780 and the Camera app -11800). In daylight (zm96-zm99: 5 ms at ISO 18-64) it worked. Now `biased_values`:
  when the AE's time stands on a flicker period (`flicker_period_ns`: a whole number of 10 ms or 8.333 ms, within
  2%), a negative bias keeps the time a whole number of periods (the one at or above the quarter: 10 ms) and lowers
  the ISO by the rest (7.4985 ms x 1502 = 10 ms x 1126), so the frame takes the same light without the bands. The time
  alone as before when the ISO would fall under 50, for a positive bias, an AE off the grid (bright light), or with
  `ONEIOS_CAMERA_EVM_FLICKER=off` in the helper's environment (the rollback). Line: `hal: frame N exposed at -2.00
  EV: 10.000 ms ISO 1126 on the lamps' 10.000 ms flicker grid (the AE's 29.994 ms ISO 1502), ...`. Proof: no
  `FusionRemixStage` `err=-73367` in iOS's log, `Delivering still image ... err:0` for an indoor photograph. Test:
  `backend_hal.rs` `exposure_bias`, `still_bracket_exposure`.
- **Rollback:** xnuhost's `camera-still=0` (`ONEIOS_CAMERA_STILL=0`): no still stream, photographs switch the stream
  as before. The plug-in's own: `oneios-camera-still-stream=0`.
- **Tests:** `backend_hal.rs` `a_still_stream_beside_the_preview`, `still_bracket_exposure`; `ring.rs`
  `still_lane_is_apart`; `core.rs` `a_still_beside_the_stream`; `tests/headers.rs` against the C headers.

## The frame's capture result (2026-12-11; host-tested, not booted)

The HAL's values of each frame go to the guest beside its picture, for the plug-in's ISO, BrightnessValue, exposure
time, f-number, focal length and the AE, AF and AWB flags (`userland/camera/README.md` "The host's exposure in each
frame"; the wire: `drivers/camera/README.md` "The frame's capture result").

- **HAL** (`backend_hal.rs` `result_frame_meta`, `ResultMetas`, `result_tags_line`; `backend_hal/ffi.rs`
  `result_meta`): every result's inline metadata is read while the stream runs (70 to 150 KB a result on the S25
  Ultra, zm73: the tags are found in one pass over its entries, `meta::find_many`). Of it: `SENSOR_SENSITIVITY`,
  `CONTROL_POST_RAW_SENSITIVITY_BOOST`, `SENSOR_EXPOSURE_TIME`, `SENSOR_FRAME_DURATION`, `LENS_APERTURE`,
  `LENS_FOCAL_LENGTH`, `CONTROL_AE_STATE`, `CONTROL_AF_STATE`, `CONTROL_AWB_STATE`, `COLOR_CORRECTION_GAINS`, and the
  camera's highest sensitivity (`SENSOR_INFO_SENSITIVITY_RANGE` of its characteristics, `CamInfo::sensitivity_max`, or
  of the result). Partial results of a frame are merged by their `known` bits; a picture takes its own frame's result,
  else the newest of the 4 frames before it (`RESULT_NEAR`: a buffer may come back before its frame's final result).
  The values also fill the frame header's exposure words when the exposure plan has none (the fix of exposure 0, ISO
  0). The colour temperature has no standard tag: none is sent (the HAL's vendor tags are not read; the line counts
  them). The NDK back end sends none (its frames have no `OC_FRAME_META`).
- **The zoom the frame shows and its lens** (2026-12-12, block version 2, 80 bytes; `OC_META_ZOOM` 0x1000
  `zoom_milli`, `OC_META_PHYSICAL` 0x2000 `physical`; host-tested, not booted): with the Samsung style's ramp the
  plug-in cannot know which step a frame shows (it assumed the ratio asked, 4 frames after the send). Each result now
  gives it: Samsung's `samsung.android.scaler.zoomRatio` result (the ratio as the HAL applied it; zm122's watch: the
  `RES:` values lag and smooth the `REQ:` ones, and below 1x `CONTROL_ZOOM_RATIO` says 1), else `CONTROL_ZOOM_RATIO`
  (1 when not given) x the active array's width / `SCALER_CROP_REGION`'s (`result_zoom_milli`), and
  `LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID` as a number of 0-254 (S25 Ultra, zm127: 2 ultra-wide, 5 wide, 6 3x, 7 5x).
  A picture that borrows an earlier frame's result (`RESULT_NEAR`) gets its AE values without these two bits: the zoom
  and the lens are the frame's own or not known. Whether this HAL gives `samsung.android.scaler.zoomRatio` in our
  session's results is not seen yet; the result tags line says (`Samsung's zoom ratio` among what it gives or lacks).
- **Ring** (`ring.rs`): the block (`proto::OcFrameMeta`, 80 bytes; 72 up to 2026-12-11's version 1) sits in a place's first page after the header
  (`OFF_META` 72), written under the place's lock, said by `OC_FRAME_META` in the header's format
  (`commit_meta`, `commit_still_meta`; `read_for_role_meta`, `read_still_meta`). A helper from before leaves the page's
  zeros and no flag.
- **xnuhost** (`virtio_camera.rs` `put_frame`, `place_meta`): the block goes after the picture at
  `proto::frame_meta_offset` when the guest's posted buffer has room for it (a kernel from 2026-12-11 posts 128 bytes
  more); the used length then ends after it. Else the flag is taken off and the frame is as before. A buffer with
  room for version 1 only gets version 1's 72 bytes without the zoom and lens bits (`meta_for_room`); a helper from
  before writes 72 bytes with `bytes` 72, which the guest kernel takes as version 1.
- **Log lines** (helper, once a stream at its first inline result): `hal: frame N's capture result gives sensitivity,
  boost, exposure, frame duration, aperture, focal length, AE state, AF state, AWB state, gains to the guest; lacks
  sensitivity range, ...; V vendor tags not read (CCT: none, no standard tag)`.
- **Tests:** `backend_hal.rs` `the_capture_result_for_the_guest`; `meta.rs` `many_entries_in_one_pass`; `ring.rs`
  `the_capture_result_in_the_place`; `proto.rs` `the_capture_result_block`; `virtio_camera.rs`
  `the_capture_result_only_where_it_fits`; `tests/headers.rs` against the C headers (layouts of `struct oc_frame_meta`
  and `struct oneios_camera_meta`, the NDK's tag numbers).

## Sizes and rates: up to 4096x3072 and high speed (2026-12-10; 4080x3060 at 30 fps booted on the S25 Ultra, zm28)

- **The limit.** `ONEIOS_CAMERA_FRAME` (the helper's environment; xnuhost sets it from `camera-frame=`): unset or
  `1080p` 1920x1080 (as before), `4k` 3840x2160, `max` 4096x3072 (`OC_MAX_WIDTH` x `OC_MAX_HEIGHT`), or `WxH`. The
  `galaxy-s25-ultra` row sets `max`; the S24 Ultra and the other rows keep 1920x1080. The ring's places, the sizes the
  list announces and the starts are within it (`meta::frame_limit`, `Core::with_limit`, `CamInfo::to_wire_within`).
- **The guest's room.** The kernel says how large its frame buffers are (`oc_request.room`; 0 from an older kernel:
  1920x1080) and the host fits the list and every start into it (`proto::fit`, `virtio_camera.rs`, `pick_within`).
  The host's own limit is in config offset 4 (`OC_CONFIG_FRAME_BYTES`), so the kernel sizes its buffers for it
  (`drivers/camera/README.md`, "Frame sizes up to 4096x3072").
- **The size for an ask (2026-12-10; host-tested, not booted).** `CamInfo::pick_size_within`: the same size when the
  HAL lists it; else, of the same shape (to 1%), the smallest not smaller, unless it has more than twice the pixels
  asked and a smaller one has at least two thirds of them (then that one); else the largest smaller. A shape the HAL
  does not list (a photo format's 1.4:1 preview, 2304x1650) is asked in the shape of the camera's largest size, the
  whole field of view, with the asked size inside it (`cover_in_shape`: 2304x1728 of 4:3). So the plug-in's preview ask
  (`userland/camera/README.md`, "The preview at the ISP's size") gets 1920x1440 on the S25 Ultra and its ISP scales the
  frames in hardware, where it got the 4080x3060 frame (the largest size) before and scaled it on the guest's CPU, 101
  ms a frame (zm31). A photograph's ask (4080x2920, 4096x2932 from an older plug-in) still gets 4080x3060; an exact
  size (1920x1080, 3840x2160, 4032x3024) is unchanged; with the S24 Ultra's 1920x1080 limit both asks give the same
  size as before. Test: `meta::tests::preview_sizes_at_the_isp` (the S25 Ultra's list of zm31).
- **Rates per size.** `meta.rs` reads `SCALER_AVAILABLE_MIN_FRAME_DURATIONS` (each size's top rate) and
  `CONTROL_AVAILABLE_HIGH_SPEED_VIDEO_CONFIGURATIONS` (width, height, fps range, batch). A start above the size's own top
  rate with a high-speed entry for that size (1080p120 and 1080p240, 4K120 where the HAL lists them) opens a constrained
  high-speed session (`backend_hal`: operation mode 1, the RECORD template, an `IMPLEMENTATION_DEFINED` stream for the
  video encoder with CPU reads, the session parameters, and the requests sent in batches of the entry's size). A back
  end without it (the NDK one) gets the size's ordinary rate. The list's `max_fps` counts the high-speed rates.
- **Lines** (stay on): the helper's `camera N (role) modes: YUV WxH@fps ...; fps lo-hi ...; high speed
  WxH@lo-hi/batch ...; limit WxH` per camera at its start; `hal: camera N (role) WxH at lo-hi fps[, high-speed
  session, batches of B] (asked WxH at F, room R)` per start; `hal: constrained high-speed session WxH at lo-hi fps:
  batches of B (asked B), N in flight, stream format 0x..` when one opens; xnuhost's `camera: frames up to WxH
  (camera-frame=, ONEIOS_CAMERA_FRAME)`.
- **Cost.** 4K NV12 is 12.44 MB a frame and 4096x3072 18.87 MB: the ring is 4 places (75.5 MB at `max`), and xnuhost
  copies each frame once into the guest buffer: 373 MB/s at 4K30, 746 MB/s at 4K60 (the guest's plug-in then maps it,
  no second copy). At 1920x1080 nothing changes.
- **Guess [I]:** that Samsung's HAL accepts our high-speed session as built (not run on a phone); that a high-speed
  stream's `IMPLEMENTATION_DEFINED` buffers with CPU reads are NV12 the converter takes (the line's `stream format`
  says what came).
- **Tests:** `cargo test -p onecamera` (`frame_limits`, `video_modes`, `core_limits_and_rooms`,
  `a_high_speed_configuration_and_batch`, `fit_and_room`, the device tests in `tests/camera.rs`). Not run on a phone.


## The frame rate, at each step (2026-12-10, zm29: lasting lines)

Every 10 s of a stream, three lines name where frames are lost:

- the helper (`backend_hal/ffi.rs`, `rate_note`): `hal: 10 s: N pictures copied (F fps) of WxH, M ms a copy (at most X);
  the longest wait for the HAL's next picture G ms, L over 50 ms; E error messages`: the HAL's pictures converted into
  the ring, the longest time between two preview pictures coming from the HAL (since 2026-12-11: a gap the guest sees
  with G near 33 ms began after the HAL), and the HAL's non-fatal error messages;
- xnuhost (`virtio_camera.rs`, `rate_line`): `camera: 10 s (role R): N frames to the guest (F fps), D made while it had
  no buffer posted, P of them handed out at its next post, T torn copies`: D high means the guest is slow to give its
  frame buffers back; P (since 2026-12-11) the frames and stills that went into a buffer at its post ("Frames at the
  guest's post" below);
- the plug-in (`userland/camera`, the hub): `hub (camera R): 10 s: ...` (its README).

zm29 (S25 Ultra, 4080x3060): `hal: 10 s: 303 pictures copied (30.2 fps) of 4080x3060, 7.7 ms a copy (at most 37.6); 0
error messages` and `camera: 10 s (role 1): 10 frames to the guest (0.9 fps), 321 made while it had no buffer posted, 0
torn copies`: the host keeps 30 fps, the guest takes about one frame a second.

zm31 (5.4 GiB of guest RAM): `hal: 10 s: 302 pictures copied (30.2 fps) of 4080x3060, 9.2 ms a copy`, `camera: 10 s (role
1): 136 frames to the guest (13.6 fps), 166 made while it had no buffer posted, 0 torn copies`, the hub 8.9 fps with
101 ms of scaling a frame: the guest kept its buffers while it scaled 12 MP frames into a 2304x1650 preview. Fixed by
asking the preview's size (the ISP scales; "Sizes and rates" above, `userland/camera/README.md` "The preview at the
ISP's size"); built, not booted. Expected: the three lines at about 30 fps of 1920x1440, D near 0.

## Samsung's camera provider keeps each session's memory (2026-12-10)

After a day of camera sessions (about 30 boots, zm1-zm30) the S25 Ultra's `vendor.samsung.hardware.camera.provider-
service_64` (running 12 h 24 min) held 11.1 GiB of swap in 171046 mappings: all of the phone's 12 GiB of swap, 2.4 GiB
of real RAM in zram (`zram0: 11151 MiB of pages in 2434 MiB of RAM`; xnuhost's `processes by anonymous memory:
vendor.samsung. x19 5 (swap 10890 ...)`). ram=auto then gave iOS 2816 MiB, and with the camera open iOS wired 2.0-2.2 GiB
of it (IOSurfaces 574 MiB, IOKit 1.1 GiB): 20 MiB free, 500k page faults (45 s of fault time) every 30 s, 566 jetsam
kills, and the preview at about 1 fps (the frame-rate lines above: the hub spent 12-90 s handing out one frame while the
host made 30 a second). One restart of the provider (init starts it again at once) gave the host back 3 GiB:
MemAvailable 4.3 -> 7.3 GiB, zram's RAM 2.8 -> 0.3 GiB, swap free 0.1 -> 11.8 GiB.

xnuhost now does this at each start before it sizes the guest's RAM: `host-provider-swap-max` (the S25 Ultra row:
64M since 2026-12-11, 1024M before; 0 is off) restarts every camera provider holding more swap than that, waits up to 3 s for its memory, and says so
(`memory: a camera provider held more than 1024 MiB of swap (host-provider-swap-max): pid N with M MiB of swap: ended,
its memory freed; init starts it again`). Built and host-tested (`hostmem::tests`, `config::tests::host_device`), not
booted as such. zm31 (after the restart by hand): `memory: ram=auto: host MemTotal 11113 MiB, MemAvailable 9044 MiB; the
guest gets 5376 MiB` (2816 before), the guest's compressor at 0 when the camera opened, and `camera: 10 s (role 1): 136
frames to the guest (13.6 fps)` (0.6-0.9 fps in zm29-zm30, same 4080x3060 frames); VIDEO showed a live preview. After that
one session the new provider held 49 MiB of swap in 4961 mappings: what makes it keep memory over a day is not known yet.

2026-12-11: each camera session leaves the provider 647-1657 MiB of swap at the next start (zm88-zm97), so at 1024M the
restart ran at every other start, and the starts without it had 250-320 MiB less MemAvailable (8805-8977 MiB against
9071-9143). After a restart the 19 `vendor.samsung.` processes held 17 MiB of swap in all, so the row's threshold is
now 64M: a restart at every start after a camera session (`memory: a camera provider held more than 64 MiB of swap
...`). Rollback: `oneios-tool phone conf set host-provider-swap-max=1024M`. Built and host-tested, not booted
(docs/booter.md 2.2, "What changes the start").

2026-12-12: the restart raced the session's camera. The helper starts 3.5-5.3 s after the restart; Samsung's provider
registers again about 3.5-3.7 s after it ends. In zm108 and zm129 the helper started 3.50 and 3.46 s after the restart,
found no `internal/0`, took `external/0` with 0 cameras, and iOS had no camera all session (no Camera icon); the other
50 starts with a restart (3.66 s and later) had 5 cameras. Now the helper waits up to 15 s for a declared `internal/0`
(`PROVIDER_WAIT` in `provider.rs`, `AServiceManager_waitForService` on a thread of its own), and xnuhost, after a
restart, waits for the helper's list up to 18 s instead of 3 s (`camera_list_wait`, woken the moment the list comes),
with one line: `camera: the helper's list (N cameras) came N ms after the camera provider's restart (waited 18 s at
most)`. The restart still runs before the RAM is sized, so `ram=auto` keeps counting what the provider held.
Host-tested only.

## The same session kept (2026-12-11, zm90-zm95; built as `out/runtime-lens1`, booted zm95 without effect; the held-back stop built as `out/runtime-lens2`, booted zm97: it keeps the session)

iOS's Photo to Video switch stops and starts the guest's stream with another preview size (2304x1650, then 2152x1540).
Both pick the same HAL session: 1920x1440 at 30 fps with the 4080x3060 still stream. `Core::start_with_still` still
closed the camera and opened it again: the HAL's flush errors, then about 0.44-0.5 s to `camera: on`, plus the first
frame's latency (zm90 138496.97, zm91 138888.107, zm92 139784.118, zm94 142475.084 in the helper's lines). zm91 also
lost the zoom: 1.54 was sent, then `zoom 1.00 at the open`.

Now a start on the running camera that picks the same picture size, rate range and still stream (not a high-speed
session) keeps the stream. The ring, the frame callbacks and the zoom stay as they are, and the helper answers the
start at once. Any other start (another size, rate, still size or camera, or a start after a stop) closes and opens
as before. The open's pick is recorded in `Core` (`Session`) and forgotten at `stop`. The unit test is
`core::tests::the_same_session_kept`.

- Line: `camera N: kept streaming WxH at LO-HI fps and the still stream SWxSH for a start asking AxB at F: the same
  session, not closed and opened again (ONEIOS_CAMERA_RESTART=always: it is)`.
- Proof in the next boot: at the Photo to Video switch, that line, no `hal: error 3`/`error 4` flush lines and no
  `zoom 1.00 at the open` (xnuhost still says `camera: on`: it is the helper's answer to the start).
- Rollback: `ONEIOS_CAMERA_RESTART=always` in the helper's environment (inherited from xnuhost's): every start closes
  and opens the camera again, as before.

**zm95: no effect, because the kernel's restart is a stop and a start.** zm95 booted this (`stage-lens1`). The Photo
to Video switch still closed and opened the camera: `hal: error 3/4 for frame 285-288`, `zoom 1.00 at the open`, and
`camera 0 (wide) 1920x1440 at 30-30 fps (asked 2152x1540 ...)` at 144620. No `kept streaming` line was logged. The
plug-in's new ask goes through the kernel's `ocd_next` (`drivers/camera/oneios_camera_dev.c`): with `restart` set, it
sends `OC_CMD_STOP`, then `OC_CMD_START`. So the helper saw a stop first and forgot the session.

**The stop held back** (`Core::stop_soon`, `STOP_HOLD` 500 ms; built as `out/runtime-lens2`, host-tested, not booted):

- **The stop.** The helper answers the guest's stop at once: xnuhost is told that no stream runs (`Core::running`
  says no) and no frame goes into the ring after it. The camera itself stays open for up to 500 ms. A start of the same session in that time keeps the camera
  open.
- **Another start, or nothing.** Any other start closes and opens as before. If no start comes, `poll(2)` waits only
  until the deadline (one timed wait, no loop) and `Core::end_park` closes the camera.
- **Torch and errors.** A torch request closes a held-back camera first. A stream that ends by itself while held back
  is closed without a second state message.
- **Rollback.** `ONEIOS_CAMERA_RESTART=always` also turns the hold off.
- **Test.** `core::tests::the_same_session_kept` covers the hold (kept, another session, the time up, a zero hold).

Lines:

- `camera N: kept streaming ... for a start asking AxB at F after the guest's stop, held back: the same session ...`
- `camera N: closed: no start of the same session within 500 ms of the stop` (a real stop).

So the camera of a session that really ends stays open 500 ms longer.

**zm97** (`out/runtime-lens2` booted, 2026-12-11): Photo to Video kept the session. The `hal: error 3/4 for frame ...`
lines came at the two real closes, when the Camera went to the Photos app. The close's `flush` answers each request
still in flight (5 here) with ERROR_REQUEST/RESULT/BUFFER, as the HAL interface asks, and the helper logged each one as
an error. `zoom 1.00 at the open` is the reopen when the Camera came back. Now (`backend_hal/ffi.rs`, built as
`out/runtime-lens3`, not booted) an error other than a device error that comes after the stop is counted. The count is
said once after the close: `hal: N error messages for the requests in flight at the stop, as the close's flush answers
them (ERROR_REQUEST/RESULT/BUFFER): not a fault`. These errors no longer count in the next session's `10 s: ... error
messages`.

**The guest's zoom changes stamped** (`virtio_camera.rs`, `ZOOM_AT_US` and `ZOOMS`, 2026-12-11): each accepted zoom
command (a lens switch, or a step of the zoom dial) records its time and count. xnuhost's `frame: camera zoom:` line
(`src/frame_path.rs`, docs/gpu.md 2.5a) measures the display from the first one until 2 s after the last.

## The provider's memory between cameras, and the lens switch line (2026-12-11; host-tested, not booted)

**What the host pays for a camera (zm89-zm106).** Opening logical camera 0 (1920x1440 with the 4080x3060 still
stream) took host MemAvailable from 2,326 to 1,470 MiB in zm106 within 30 s, the zoom across lenses (0.6x, 4.3x, 9x) to
978, and the close gave 690 MiB back. Every Camera session's lowest had Samsung's `system` dma-buf key at 518-540 MiB
(72 at the start) and `RbinAlloced` at 382-394 of 400 (docs/booter.md 2.2, "zm104 and the Rbin term"): the HAL's own
pipelines for the sensors it streams, not our buffers (ours: the preview's and two still buffers). The provider's
anonymous memory grows too and stays: at the next session's start it held 1,335-2,011 MiB of swap after two or three
opens (`memory: a camera provider held more than 64 MiB of swap`), 78 MiB after a session without the Camera; at zm99's
lowest it had 790 MiB of it in RAM and 691 in swap. The kernel pages it out only once the host is already short (zm104:
the valve opened and iOS's RAM was swapped).

**The page-out (`provider.rs`).** When no camera has been open for `ONEIOS_CAMERA_PROVIDER_PAGEOUT` seconds (the S25
Ultra's row: 10; xnuhost's `camera-provider-pageout=S` wins, 0 is off), the helper asks the kernel to page out every
camera provider's private anonymous memory (`process_madvise(MADV_PAGEOUT)` over its `/proc/PID/maps` ranges with no
file: the heap, `[anon:...]`, scudo; never a dma-buf, a device's or the stack), once per close, on a thread of its own
so a start never waits for it. zram keeps about a third; the next open faults back what it touches. Nothing happens
while a camera is open: the lens switches and the photographs are not touched. Lines:

- `provider: the camera opened|closed: pid P anon A MiB swap S MiB` at each open and close (a lasting measure of what
  each open adds);
- `provider: no camera open for 10 s: its memory paged out (pid P: N ranges, M MiB advised; anon A -> A' MiB, swap S
  -> S' MiB) in T ms (ONEIOS_CAMERA_PROVIDER_PAGEOUT=10; 0: off)`, or `pid P: refused: <errno>` where the kernel or
  SELinux says no.

Proof on the phone: the second line with anon falling by hundreds of MiB, xnuhost's next `memory: host MemAvailable`
line higher by about two thirds of that, and the next open's `camera: on` time (xnuhost) and first frame no slower than
before. Rollback: `oneios-tool phone conf set camera-provider-pageout=0`. Tests: `provider::tests`.

**The lens switch line (`backend_hal/ffi.rs` `lens_switch`).** Every result's `LOGICAL_MULTI_CAMERA_ACTIVE_PHYSICAL_ID`
(0x1a0002) is read; when it changes: `hal: camera 0 frame F from physical camera TO (was FROM): G ms after frame F-1 by
the sensor's timestamps, Z ms after the zoom to R`. zm106 measured 92-167 ms between the frames iOS got around a switch, against
107-152 ms by the sensors' own timestamps: the HAL's sensor change, which this line now shows host-side for each switch,
beside the memory lines above, so a change to the streams can be judged on both. Test:
`backend_hal::tests::the_lens_switch_line`.

**Not changed, and why.** One HAL session streams at a time (one logical camera); the logical camera switches its
physical sensors itself, which is what keeps a lens switch at the HAL's 92-167 ms instead of a close and open (about
0.5 s plus the first frame). The still stream stays configured beside the preview (zm63-zm65: switching the stream for
each photograph cost 11 fps and the Live Photo). Both are where the HAL's dma-buf and Rbin peaks come from; cutting them
costs the switch or the photograph, so they wait for the lines above to say what each costs.

## Frames at the guest's post, stills off the result thread (2026-12-11; host-tested, built as `out/runtime-post1`, not booted)

**What zm111-zm115 showed.** The helper copied 30 pictures a second throughout (`hal: 10 s: 300 pictures copied`), and
the HAL's sensor timestamps went on 33.3 ms apart across every lens switch (`hal: camera 0 frame 766 from physical camera
2 (was 5): 33.3 ms after frame 765`). The plug-in's gaps were spent in its reads with the sensor's own interval 3-4 times
a frame: `a gap of 257 ms between two real frames (the sensor's own 100.0 ms): 255 ms in the reads`, and at photographs
`a gap of 332 ms ... (the sensor's own 133.4 ms) ... (a photograph)`, `still 2 came: 305 ms and 3 stream frames after the
ask`. Meanwhile xnuhost counted 10-122 frames in 10 s `made while it had no buffer posted`. Two host-side causes:

- **A frame made while the guest had no buffer posted waited for the next one.** The frame queue is the device's own
  (`Info::manual`); its kick did nothing, so the buffer the guest posted back stayed empty until the helper's next frame
  (up to 33 ms later), and the frame made meanwhile was never handed out. Now `CameraDevice::kick` hands the newest frame
  not handed out yet (and a still waiting in the still lane) into the buffer at its post, on the vCPU that posts it (one
  copy, 2-3 ms for 1920x1440; nothing at all when there is nothing new: one look at the ring's newest sequence). The
  guest's poll posts its older buffers back while it walks the used ring, so it finds that frame in the same pass.
  Test: `tests/camera.rs` `virtio_device` (a buffer posted while a frame waits is back before the post returns; it fails
  with `ONEIOS_CAMERA_POST_DELIVER=0`).
- **A still's copy held up the preview.** The HAL hands its results one after the other on its callback; a 4080x3060
  still (18 MiB of NV12 and its means) was converted there, under the stream's lock that every preview frame's copy
  takes too, four times a photograph. The preview pictures behind it then came at once and all but the newest were
  passed over. Now `buffer_done` gives a still's copy to one thread of its own (`oneios-cam-still`, an ordinary thread,
  the stills in order) and `FrameSink::still` (`core.rs`) converts outside the stream's lock (`still_gate` keeps one
  still written at a time; the lane has one place).

Lines (lasting):

- xnuhost: `camera: 10 s (role R): N frames to the guest (F fps), D made while it had no buffer posted, P of them handed
  out at its next post, T torn copies`;
- the helper: `hal: 10 s: ... the longest wait for the HAL's next picture G ms, L over 50 ms; ...` (whether a gap began at
  the HAL), and `hal: still N as the HAL gave it (...): ...; copied in C ms on the still thread, the HAL's result thread
  free meanwhile`.

Expected in the next boot: P near D, D lower, the plug-in's gaps around photographs with the sensor's own interval near
their length, `still N came: ... and M stream frames after the ask` with M near the ask's time / 33 ms, G near 33-40 ms
outside the lens switches. Rollback (xnuhost's environment, the helper inherits it): `ONEIOS_CAMERA_POST_DELIVER=0`
(buffers wait for the next frame), `ONEIOS_CAMERA_STILL_THREAD=0` (stills copied on the HAL's result thread; the
conversion stays outside the stream's lock).

## A zoom change ahead of the requests in flight, a ramp and an in-flight cap to A/B, the vendor tags (2026-12-11; host-tested, built as `out/runtime-post2`, not booted)

**What zm111-zm116 showed.** A lens button's zoom (0.60 -> 4.30, or back to 0.60) reached the HAL with the next request
sent, behind every request already in flight (5: the session's stop answers 10 error messages, 2 a request), so about
165 ms at 30 fps before the HAL even saw it. The telephotos' first frame then came 204-301 ms after the zoom, the
ultra-wide's 587-650 ms (`hal: camera 0 frame F from physical camera 2 (was 5): ... 603 ms after the zoom to 0.60`), and
the HAL had no frame of the new lens for 207-330 ms (`docs/camera-redesign.md` C1).

- **The zoom overtakes the requests in flight** where the camera offers it: `CONTROL_AVAILABLE_SETTINGS_OVERRIDES` (in
  the characteristics, `meta.rs` `CamInfo::zoom_override`) with ZOOM. Then the stream's settings carry
  `CONTROL_SETTINGS_OVERRIDE` OFF, a zoom change's request ZOOM (the HAL applies its ratio to the requests already in
  flight, Android 14's HAL 3.9 contract, tag 65588), and the request after it OFF again, as cameraserver sends ZOOM only
  with a change (`submit`: settings left empty would repeat the ZOOM). Default on; `ONEIOS_CAMERA_ZOOM_OVERRIDE=0`:
  not. A camera that does not offer it changes nothing. Line at each open: `hal: camera 0: a zoom change overtakes the
  requests in flight (CONTROL_SETTINGS_OVERRIDE ZOOM; ...)`, or `waits behind the requests in flight (the camera offers
  no CONTROL_SETTINGS_OVERRIDE ZOOM)`.
- **A ramp across a lens (an A/B switch, off by default):** `camera-zoom-ramp=N` in the session config (`ONEIOS_CAMERA_ZOOM_RAMP=N`) sends a zoom jump of 1.5x or
  more as N requests whose ratios climb geometrically to the one asked (`backend_hal.rs` `ZoomRamp`), as Samsung's
  camera app moves through a lens's threshold. A guess about Samsung's HAL (that it starts the next lens's sensor while
  the ramp crosses the threshold); the ramp delays the final ratio by N frames. Any other settings change (the torch)
  ends a ramp at the ratio asked; a step an exposure bias took is sent with a later request.
- **The cap on requests in flight (an A/B switch):** `camera-inflight=N` in the session config (`ONEIOS_CAMERA_INFLIGHT=N`; 0: the HAL's bound) keeps at most N requests in flight (at
  least 2, never above the HAL's own bound; a high-speed session keeps the HAL's) so any change reaches the HAL sooner.
  Not set: the HAL's bound, as before, until a phone A/B shows the frame rate holds with fewer. Line at each open:
  `hal: camera 0: R requests in flight at most (the HAL's M; camera-inflight=N)`; the frame rate is the
  `hal: 10 s: N pictures copied (F fps)` line's.
  **zm123 (S25 Ultra, `camera-inflight=3`): the HAL fell to 20.9-22.1 fps, with 73-75 waits over 50 ms for its next
  picture every 10 s. The cap is out: leave it unset (the HAL's bound) on the S25 Ultra.** Samsung's own lens switch
  (below) starts the lens early instead.
- **The provider's vendor tags (a lasting tool):** once a helper, `hal: the provider's vendor tags: T in S sections; L
  of the lens switch's words listed` and the names (section.name id) of those with zoom, multi, lens, switch, physical,
  standby, warm, seamless, transition or dualcam in them, 8 to a line (`camera-vendor-tags=all`: every one), each
  `section.name 0xID:t` with its type letter (i int32, b byte, f float, l int64). zm119's provider gave the sections and
  ids without names (`com.qti.chi.multicamerainfo. 0x80f10000`): the first line now counts the tags without a name and
  they show as `section.?`; `oneios-tool phone camera tags` reads the names from cameraserver's `dumpsys media.camera`
  in One UI. Whether the empty names are the provider's or our parcel's is not known (the ids, the sections and the
  parcel layout read right; a phone run of `phone camera tags` beside the helper's line settles it).
- **What Samsung's own Camera app sends across a lens switch (a lasting tool, 2026-12-11):** `oneios-tool phone camera
  watch [--seconds 30]` in One UI starts cameraserver's tag monitor (`cmd media.camera watch start -m ...`) over the
  zoom ratio, the active physical camera, the crop, the settings override and every vendor tag of the lens switch's
  words, while the owner zooms across the lenses in Samsung's Camera app; then it prints each tag's values in requests
  and in results. A vendor tag the app sends goes into an A/B with `camera-vendor-set=`.
- **Vendor settings from the session config (an A/B switch, none by default):** `camera-vendor-set=0xID:i|b|l|f:VALUE,...`
  (`ONEIOS_CAMERA_VENDOR_SET`) puts those vendor tags (0x80000000 and up) in the stream's base settings, so every
  request carries them; a tag the template holds with another type is refused, not changed. Lines at each open:
  `hal: camera 0: the template's lens-switch vendor settings: 0xID=V ...` (the HAL's own defaults of the lens switch's
  sections) and `hal: camera 0: vendor settings: 0xID=V in every request, N refused by the template's type
  (camera-vendor-set=)`, or `none`. No tag is known yet to start the next lens early; this is how one found by `phone
  camera watch` is tried without a rebuild.

Tests: `backend_hal.rs` `zoom_ramps`, `zoom_override_entry`, `vendor_tags` (a getVendorTags answer parsed, unnamed tags),
`vendor_settings_from_the_session_config`,
`requests_in_flight`; `meta.rs` `zoom_override_offered`.

Expected in the next boot: the open's `a zoom change overtakes the requests in flight` line (if Samsung offers it), then
`hal: camera 0 frame F from physical camera ... Z ms after the zoom` with Z lower than zm116's (telephoto 204-301 ms,
ultra-wide 587-650 ms) by up to the 5 requests' 165 ms. Not done: keeping the target lens's sensor streaming ahead of
the zoom (a second stream on the logical camera's physical camera, `put_stream`'s `physical_camera_id`), which costs a
stream's buffers and the sensor's power the whole session; the vendor tags' list is the next step's input.

### Samsung's own lens switch (2026-12-11, `camera-zoom-style=samsung|samsung-client`, off by default; built as `out/runtime-post6`, its tag check fixed in `out/runtime-post8`; zm125 booted post7 with it: fell back, see "The tag check"; zm127 booted post9; its ramp cap and tag parse in `out/runtime-post10`)

**How Samsung's Camera app switches lenses.** Sources: its APK (`SamsungCamera.apk` of the phone's S938BXXUCDZIF firmware, read with the
SDK's `dexdump`: `MakerPublicKey`, `p8.n1.e`, `x8.p.n`, `te.o1.t`) and its logcat over zm122's taps and dial drags
(`out/zm122-sam/`, not in git). The app opens the logical camera 20 with one preview stream (no physical sub-stream)
and:
- never sets `android.control.zoomRatio` itself. Every frame of its zoom animation, about every 16 ms, it sends
  `samsung.android.scaler.zoomRatio` (0x812d0010, float) with `android.scaler.cropRegion`. The crop region is the
  4080x3060 array cropped to 1/zoom, or the whole array below 1x. cameraserver gives the HAL a control ratio of at
  least 1 with the whole array instead. The watch shows `android.control.zoomRatio: [1.68316829]`,
  `android.scaler.cropRegion: [1 1 4079 3059]` and `samsung.android.scaler.zoomRatio: [1.68200004]` in one request,
  and from 0.6x to 1x only Samsung's ratio changes.
- on a lens button, it first sets `samsung.android.control.zoomJumpTargetRatio` (0x81290026) to the lens's ratio. 20 ms
  later it sets `transientAction` (0x81290025) to 1 and ramps geometrically: 1x to 3x in 22 steps over 367 ms, 3x to
  5x the same way, 1x to 0.6x in 9 steps over 143 ms. 500 ms after the ramp it sets both back to 0. Below 1x it also
  sets `lensDistortionCorrectionMode` to 1.
- passes the session parameters `shootingMode` 1 (AUTO) and `cameraClient` 0 (SAMSUNG_DEFAULT) with 14 other values.
  The HAL's log then reads `InitSATConfig() ... numPhysicalCameras(4) shootingMode(1) isSamsungCamera(1)
  cameraAllowedCnt(4) cameraClient(0)`.

**What the HAL does with it** (its `[SAT_DBG] [frame] [zoom] A: [uw:w:t3:t5], M : master` lines):
- At 1x only the wide streams (`A: [0:1:0:0]`).
- The first request with a jump target starts the target lens while the zoom is still 1.00. On a tap to 3x, the
  tele starts 22 ms after the tap (`[426] [1.00] A: [0:1:1:0], M : 1`). On a tap to 0.6x, the ultra-wide starts
  24 ms after it.
- The master moves to the new lens only as the ramp crosses its threshold, so the preview never waits for a lens to
  start.
- A pinch or dial drag starts the next lens before its threshold: the tele at 2.15x, the 5x at 5.27x.
- A lens left idle is stopped about 3 s later (`[376]` to `[426]`, `[785]` to `[835]`).

Ours sent the new ratio in one request, so the HAL started the lens then and the preview waited 194-600 ms.

**The switch.** `camera-zoom-style=` in the session config (`ONEIOS_CAMERA_ZOOM_STYLE`), for the logical camera only
and not for a high-speed session:
- `samsung`: each zoom goes as `put_samsung_zoom` puts it. That is Samsung's ratio, `CONTROL_ZOOM_RATIO` = max(ratio, 1)
  and the whole active array as the crop region, plus the ultra-wide's distortion correction below 1x. A jump of 1.5x
  or more carries its target ratio and `transientAction` 1 from its first request. Since runtime-post19 a zoom out
  sends the target ratio at its first request and a zoom in eases its ratio over the capture plug-in's ease of what is
  shown less 4 requests (`samsung_ramp_steps`: 0.6x -> 1x 4 requests, 1x -> 4.3x 15; a half cosine in the log of the
  ratio; "What the guest sees through a switch" below). post17 eased every jump to the next lens over about 300 ms and
  sent a jump past a lens at once; post15 sent every jump at once; post10-post14 ramped 3-6 requests geometrically, up
  to post9 3-30; `camera-zoom-ramp=N` still makes a ramp of N. A jump that cuts a ramp in starts from the ratio last sent,
  not the cut ramp's target. The target is held 500 ms after the jump's last request, then a request with 0.0 and 0 ends it; any other zoom
  change also ends it.
- `samsung-client`: as `samsung`, and `shootingMode` 1 and `cameraClient` 0 go in the request settings and as the
  session parameters of `configureStreams` (`write_session_configuration_with`).
- `android` or not set: `CONTROL_ZOOM_RATIO`, as before.

**The tag check (fixed in runtime-post8).** The provider's list has no names, so the tags are looked up by id, which
this HAL fixes. zm125 (post7, `camera-zoom-style=samsung-client`) fell back with `the provider has no
samsung.android.scaler tag 0x812d0010 of type f`, although cameraserver lists `0x812d0010 (zoomRatio) with type 2
(float)`. The cause: the helper's reading of the provider's answer gave all 1339 tags no name and no known type (the
`hal: vendor tags:` lines' `:?`), and the check also wanted the type. Now a tag's type refuses the style only when it
was read as a known type other than the one expected (another HAL build that reused the id); a type word outside
0-5 is taken on the id.

The parse (fixed in runtime-post10): `VendorTag`'s id is an int32 (`int tagId; String tagName; CameraMetadataType
tagType`). Read as an int64, it took the name's length as its high half; the name then failed on its first two UTF-16
characters taken as a length, and the type word was the next two. zm127 proves it: 0x812d0010 (zoomRatio) gave
7143535 = 0x006d006f, "om", in a parcelable of 36 bytes (size, id, length, 9 characters and a nul, type); 0x804c0000
(PerFrameInfo) gave 0x00460072, "rF", in 44. post10 reads the names and types, so the check by type applies again.

Lines (a lasting tool):
- `hal: the provider's vendor tags: ... N with a type word outside 0-5 (the first, 0xID: W, its parcelable B bytes)`
  gives the raw word and size, so the next boot shows why the names and types are not read.
- At each open with the style, `hal: camera N: zoom style X: the provider's tags: 0x812d0010
  samsung.android.scaler.? type word W (f expected), B bytes, ...` for the jump's three tags.
- A HAL without them gets the Android style and `zoom style X: the provider has no tag 0x... (section)`, or `... is of
  type T, not U`.

Line at each open: `hal: camera 20: zoom style samsung: samsung.android.scaler.zoomRatio with CONTROL_ZOOM_RATIO of at
least 1 and the crop region 4080x3060 at 0,0; a lens jump: its target and transientAction 1, a ramp of 3-6 requests by
the jump (...), held 500 ms; session values ...`.

Proof on the phone (a lasting tool): `oneios-tool phone camera sat [--save FILE]` reads logcat's `[SAT_DBG]`,
`InitSATConfig`, `[HAL][SESSION]` lines (and the app's taps). With the switch, a session's lens tap must show the
target lens in `A:` at a frame whose zoom is still the old one. With `samsung-client`, `InitSATConfig` must read
`isSamsungCamera(1) ... cameraClient(0)`. The lens switch line `hal: camera 0 frame F from physical camera ... Z ms
after the zoom` then measures from the ramp's start.

**zm127 (post9, `samsung-client`, 2026-12-12; `out/session-logs/zm127/sat.txt`).** The style was active, at 30 fps,
with 0 photo errors.
- The target was taken. The 1.51x to 0.6x jump started the ultra-wide at the ramp's first request, at a ratio far
  from its threshold (`[1323] [1.36] A: [1:1:0:0], M : 1`). The master moved at the ramp's last request
  (`[1333] [0.60] ... M : 0`), 330 ms later. In Samsung's own app (zm122) the same step took 419 ms (`[293]` to
  `[300]`, 0.63x), so the HAL's part is not slower in ours.
- The long ramp held the switch back. 0.6x to 4.3x was a ramp of 20 requests (667 ms at 30 fps). The switch came from
  the wide 555 ms after the zoom and from the 3x 981 ms after it (two hops). In zm125, with the ratio set at once, it
  took 211-270 ms. Fix (runtime-post10): at most 6 requests.
- A jump that cut a ramp in started from the cut ramp's target. The guest's 0.6x, then 6.09x, then 4.30x gave the HAL
  5.82x, 4.76x, 6.59x, 5.93x, 5.32x (`[2055]`-`[2060]`). Fix (runtime-post10): the new ramp starts from the ratio last
  sent (`ZoomRamp::current`).
- `InitSATConfig` reads `isSamsungCamera(0)` in ours and `(1)` in Samsung's app. The app sets this with its camera
  parameter string, not a vendor tag (`setCameraParameter`; the HAL logs `uni_set_parameters: ...
  samsungcamera=true;...;shootingmode=1;...`). It reaches the HAL through the session's `ISehCameraDeviceSession` extension (below; runtime-post13
  sent it, the HAL refused it in zm131, runtime-post14 does not). Whether it changes the lens switch is not known yet; the app's ultra-wide switch was not faster.
- Proof for post10: `[SAT_DBG]` shows the master moving within 6 requests of the target lens's start. The switch line
  should read about 200-300 ms after the zoom for the 3x from the ultra-wide.

**How Samsung's app reaches `isSamsungCamera(1)` (2026-12-12, read from the APK, zm122's log and the phone's
libraries; sent by runtime-post13, refused by the HAL in zm131 and taken out again in runtime-post14).**
- The app builds the parameter string (`SemCameraParameter`: `first-entrance`, `samsungcamera`, `factorytest`,
  `shootingmode`, ...) and passes it by reflection to `CustomInterfaceHelper.setSamsungParameter(CameraDevice,
  String)` in `/system/framework/scamera_sdk_util.jar`.
- cameraserver then calls the HAL itself: zm122 shows `AidlCamera3-Device: CameraPerf: setParameters E` and, on one
  of the provider's binder threads in the same millisecond, `uni_set_parameters: set_parameters : first-entrance=true;
  samsungcamera=true;...`. It does so 150 ms after the open (`first-entrance=true`, `shootingmode=0`) and again 18 ms
  later, before `configureStreams` (`first-entrance=false`, `shootingmode=1`). It is not a vendor tag (none of the
  provider's 1339 tags carries it) and not a request or session setting.
- The interface (read-only pulls of the S25 Ultra's `/system/bin/cameraserver`, which links libcameraservice
  statically, and `/system/lib64/vendor.samsung.hardware.camera.device-V1-ndk.so`, 2026-12-12): cameraserver takes
  `vendor.samsung.hardware.camera.device.ISehCameraDeviceSession` with `AIBinder_getExtension` on the
  `ICameraDeviceSession` binder the HAL's `open` returns. Its one method is `setParameters(String)`, transaction 1
  (`BpSehCameraDeviceSession::setParameters`). The provider registers only the standard `ICameraProvider/internal/0`
  (`service list`); Samsung's provider extension `ISehCameraProvider` has `getCameraIdListAll` only.
- runtime-post13 (`camera-zoom-style=samsung-client`) took the same extension after the open and sent the app's two
  lines before `configureStreams`. zm131: both were refused (`ISehCameraDeviceSession.setParameters: exception -8,
  camera status 6`, the HAL's internal error), `configureStreams` was then refused (status 1, with and without the
  still stream), and every later open of that session failed at `constructDefaultRequestSettings` (status 1) until the
  provider was restarted: a refused call left the HAL's device broken. Why the HAL refused (a caller check, the
  Samsung callback extension cameraserver sets on its own callback and ours lacks, or the moment) is not known: the
  HAL's log was not taken. runtime-post14 does not make the call; `samsung-client` is `samsung` plus the client
  session values again. The descriptor, the string (`seh_session_parameters`) and this note stay for a later try
  with the HAL's log beside it.

**Where the 300-630 ms after the zoom goes (2026-12-12, zm130: post11, `samsung-client`, 5 cameras;
`out/session-logs/zm130/sat.txt`).** The `[SAT_DBG]` frame numbers are the HAL's. The helper's switch line names
the same frame 5 lower (2591/2596, 6844/6849), so the `M` change is the frame the guest sees from the new lens.
- **The master moves 6-17 frames after the target lens starts, and only once the ratio is past the threshold.**
  1x -> 0.6x: the ultra-wide started at the ramp's first request `[2586] [0.90]`, master at `[2596] [0.60]`
  (10 frames, 342 ms; the helper's 394 ms). 0.6x -> 1x: the wide had been stopped 3 s after the last switch
  (`[2688] A: [1:0:0:0]`), started at `[2988] [0.66]`, master at `[3005] [1.00]` (17 frames; the helper's 634 ms).
  9x -> 1x: the wide started at `[2165]`, master at `[2171]` (6 frames). 1x -> 9x: the 3x started at `[1758]`, master
  at `[1766]` (8 frames, 307 ms).
- **A lens already streaming switches at once.** In a fast swipe the 3x was started at `[7235] [2.71]`; the jump to
  6.35x moved the master at `[7247]`, 19 ms after the zoom (the "odd" 19 ms). That is the floor: about one frame.
- **4.30x -> 949 ms** is the HAL's own choice: at 4.30x it kept the 3x as master (`[7258]`) and moved back to the
  wide 17 frames later (`[7275]`), with no zoom change between.
- **Samsung's app does not keep a neighbour running either (corrected 2026-12-12 by the capture below).** zm122's
  `[361] A: [1:1:0:0]` and `[426] A: [0:1:1:0]` were the starts of the owner's next lens taps (1x at `[361]`, its
  master `[376]` 15 frames later; 3x at `[426]`), not lenses kept warm. zm130: after 3 s only the master streamed
  (`[2261]`, `[2688]`, `[3096]`, `[4649]` with one lens each), so every switch after a pause started a cold sensor, as
  in Samsung's app. Samsung's app's 1x -> 0.6x in zm122 took 7 frames at about 16 fps (419 ms): the same cold start,
  counted in frames.
- So the time goes to a cold sensor's start and the HAL's wait for it to be ready, not to our ramp or the requests
  in flight, in Samsung's app as in ours.
- Showing the new lens's physical stream before the master moves (a physical sub-stream per lens) would not help a
  cold lens: its stream starts at the same frame the HAL starts the sensor, and its first frames are the ones the
  HAL waits on (exposure and focus not settled). It only helps a lens already streaming, where the HAL already
  switches within a frame. Not built.

**zm132 (post13 binaries, `camera-zoom-style=samsung`, 2026-12-12; `out/session-logs/zm132/sat.txt`).** No FocusEnhancer
errors (adaptiveLensMode sent), 5 cameras after the provider's restart, 8 switches without a dropped frame. The master
moved 248-402 ms after the zoom.
- **The target lens was never streaming before the zoom.** Each switch began from one lens: 3 s (91-92 frames) after
  every switch the HAL stopped all but the master (`[539] [0.60] A: [1:0:0:0]`, `[998]`, `[1464]`, `[1935]`, `[2404]`,
  `[2881]`, `[3341]`, `[3807]`, `[4258]`, `[5049]`, `[5337]`). The `[1:1:0:0]` and `[0:1:1:x]` lists were all inside a
  switch, so `adaptiveLensMode` did not keep a neighbour running at rest, and neither does Samsung's app (below).
- **The master moved 6-10 frames after its lens started, not at the ramp's end.** 1x -> 0.6x: start `[440]`, master
  `[447]` (7); `[2783]`/`[2789]` (6); `[4951]`/`[4957]` (6). 0.6x -> 1x: `[896]`/`[906]` (10), `[3239]`/`[3249]`
  (10), `[5237]`/`[5246]` (9). 1x -> 4.3x: the 3x at `[1365]`, master `[1372]` (7). 4.3x -> 9x: the 5x at `[1836]`,
  master `[1843]` (7). The ramp ended 4-5 frames before these: the wait is the cold sensor's (the wide's 200 MP sensor
  the longest), not the 500 ms hold or the ramp's last request.
- **The ramp hopped through the lens between.** 9.01x -> 1x: the HAL starts the lenses the ratio asked needs, not the
  jump target's: the 3x started at the ramp's 6.25x `[2307]`, the wide at its 3.00x `[2309]`; at 1.00x the 3x was
  ready first and became the master `[2313] M : 2` (the guest got the 3x's picture at the 1x zoom: the helper's frame 2308, its numbers 5-6 below the HAL's,
  from physical camera 6, 260 ms), the wide two frames later `[2315]` (332 ms), and the wide's sensor then skipped 148.5 ms
  (the helper's frame 2315, 529 ms after the zoom): the 321 ms hand-out at 24 fps. Fix (runtime-post15): a jump sends its target
  ratio at the first request, with the jump target and `transientAction` (`samsung_jump`), so the needed lens starts
  at once and no lens between is passed. Every other ramp had started its target at the first step anyway, so they
  lose nothing. `camera-zoom-ramp=6` is the rollback.
- **The floor left is the cold start: 6-10 frames (200-330 ms at 30 fps).** Only a lens already running switches
  faster (zm130's 19 ms), and the HAL keeps none running at rest, for Samsung's app too.

**Samsung's own app, captured (2026-12-12, after zm132, One UI; `out/zm-sam2/`: `sat.txt`, `watch-dump.txt`,
`watch-times.txt`).** The app opened at 1x, sat 10 s, then took the taps 0.6, 1x, 3x, 1x 5 s apart (`input tap` on its
lens buttons), indoors at night (about 16 fps).
- At rest it streams the master alone, as ours does: 3 s after each switch `[902] [0.60] A: [1:0:0:0]`,
  `[984] [1.00] A: [0:1:0:0]`, `[1074] [3.00] A: [0:1:0:0]`, `[1157] [1.00] A: [0:1:0:0]`. No tag of its keeps a
  neighbour running; there is nothing to copy for that.
- It starts the target lens at the tap's first request and sends `zoomJumpTargetRatio` there (held 650-850 ms, then
  0.0), as ours does: 1x -> 0.6x tap 24.688, the ultra-wide `[835]` 24.721, master `[842]` 25.142 (454 ms, 7 frames);
  0.6x -> 1x tap 29.738, the wide `[919]` 29.753, master `[934]` 30.657 (919 ms, 15 frames); 1x -> 3x: the 3x
  started `[1004]` but the HAL kept the wide as master at 3.00x (the light), and dropped the 3x 3 s later.
- So our switches (zm132: 248-402 ms at 30 fps, 6-10 frames) are as fast as the app's or faster, frame for frame;
  the cold start is the HAL's floor for both.
- cameraserver's tag monitor keeps only its last events (the dump held frames 1162-1164 of the app's results), so a
  whole request cannot be read that way; nothing here needed it.

**What the guest sees through a switch (2026-12-12, runtime-post17; host-tested, not booted).** The latency is the
HAL's cold start (above), so what an iPhone does in those 250-400 ms is what counts: it zooms the old lens's picture
smoothly (about 300 ms, eased) and cuts to the new lens at the same framing.
- post15 sent a jump's target ratio at its first request. On a zoom in the old lens's crop then went to the target in
  one frame (1x -> 3x: the wide cropped 3x at once, 7 frames before the 3x took over); on a zoom out the old lens cannot
  widen, so the picture held and jumped at the cut. The zoom changes in zm130-zm133 came from the guest as one value
  a tap (`1 zoom changes from the guest` in the frame lines), so the easing has to be ours.
- post17: a jump to the next lens keeps its jump target and `transientAction` from the first request (the HAL starts
  the target lens there, as for Samsung's app: the ultra-wide at the tap's first request with the ratio still 1.00)
  and eases the ratio over about 300 ms of the sensor's frames (9 requests at 30 fps, 5 at 16 fps; a half cosine in
  the log of the ratio: 1x -> 3x at most 21% a frame mid-way, under 5% at both ends). The master still moves when the
  new lens is ready, 6-10 frames, by then near the end of the ramp. A jump past a lens (9x -> 1x) still goes at once:
  a ramp would make the lens between the master (zm132).
- **A lasting line** gives what the guest got, from each frame's own capture result (the zoom and physical camera of
  block version 2): for 1.2 s after a lens button's jump, `hal: zoom 1.00 -> 0.60: N frames in 1200 ms, the result zoom
  1.00 -> 0.60; the largest frame-to-frame step of the field of view X% (frame F), B steps back; lens changes: frame F
  physical 5 -> 2 (Y%)` (`SwitchWatch`). Y is the result zoom's step at the cut; whether the pictures match at the cut
  (the HAL's alignment of the two lenses) is not in the result, only in the frames.
- What to read on the phone: with `camera-zoom-style=samsung`, X about 21% at most for 1x <-> 3x and 9% for 1x <-> 0.6x
  at 30 fps (the ramp's steepest frame) plus the step at the cut, B 0,
  and the switch lines' time after the zoom no longer than post15's.

**What the guest sees, eased by the plug-in (2026-12-12, runtime-post19 with camera-lens22; zm134; host-tested, not
booted).** zm134 (post17, camera-lens21) measured both sides. The HAL's results: 1x <-> 0.6x at most 9.3% a frame
(the cut 1.5-4.6%); 1x <-> 4.3x 28.8% a frame just before the cut and 21-27% at the cut; 9.01x -> 1x 801% in one frame
(the 5x's frames said 9.01 until the wide's first said 1.00). The plug-in's picture lines: iOS jumps its own zoom at a
lens button (its stream selector went 1.775 -> 7.634 in one decision), so a zoom in showed the new zoom from the new
master's first frame (the HAL's ramp hidden under the crop), and a zoom out showed the hold's 200 ms ease: 2.07 and
1.83 times between two frames. And the ease delayed the HAL's cut for 0.6x -> 1x to 492-519 ms after the zoom
(post15: 332-402): the ratio reached the wide's 1x only at the ramp's end.
- What is shown is now the plug-in's (userland/camera `ocf_zoom_ease_step`, camera-lens22): at most 9% a frame
  (`SHOWN_STEP`), from rest in 3 frames and back, never wider than the HAL's picture. 1x -> 4.3x takes 19 frames, 633
  ms at 30 fps (317 ms at 60, an iPhone's lens button at 60 fps); 1x <-> 0.6x 8 frames; 9x -> 1x 28. An iPhone does
  1x -> 5x in about 350-450 ms at 60 fps, about 7% a frame: at 30 fps that is 14% a frame, so the 9% cap makes ours
  longer at 30 fps; at 60 fps it is the same.
- A zoom out goes to the HAL at once: the old lens cannot widen, so a ramp only delayed the cut; at once the HAL cuts as
  soon as the wider lens is ready (zm125, zm132: 211-289 ms), and the plug-in eases from the old field to the new one
  on the new lens's frames (a digital zoom out of the wider picture, as an iPhone does).
- A zoom in keeps a ramp, because the HAL's result is the widest the plug-in can show: a ramp `SAMSUNG_RAMP_LEAD` (4)
  requests shorter than the plug-in's ease keeps the result at or below the ease at every frame (the result follows a
  request 6-8 frames later; the test `samsung_jumps_follow_the_shown_ease` checks it with 6 for 0.6x -> 1x, 1x -> 3x,
  1x -> 4.3x, 0.6x -> 4.3x, 4.3x -> 9x, 0.6x -> 10x and 1x -> 1.6x), and reaches the new lens's ratio 4 requests
  sooner, so the cut lands inside the ease. A zoom in past a lens (0.6x -> 4.3x) ramps too, through the wide: at once,
  the result would jump to the target at the cut (as zm134's 9x -> 1x did) and the plug-in would have to show it.
- `ShownEase` is the plug-in's stepping in Rust, for the ramps' lengths and the test; the two count the same frames
  (19, 28, 8 in both tests).
- Built as `out/runtime-post19` from 835cad73 (post18's runtime with this): `xnuhost` sha256 `5ef6bb8b72639eb7...`,
  `oneios-camera` `a4ff6a87875789ce...`, `camctl` `dad4f1146832bea9...`; with `out/camera-lens22`. `cargo test -p
  onecamera` 81 passed, clippy (host and `aarch64-linux-android`, `-D warnings`) clean. Not booted.
- The HAL's line (`hal: zoom A -> B: ... the largest frame-to-frame step of the field of view X%`) is the HAL's result,
  no longer what is shown: on a zoom in X is the shorter ramp's (about 17% for 1x -> 4.3x, 22% for 0.6x -> 1x), on a zoom out the jump at
  the cut. What is shown is the plug-in's picture line (userland/camera/README.md, camera-lens22).
- What to read on the phone: the switch lines' time after the zoom (`frame N from physical camera ... T ms after the
  zoom`): 0.6x -> 1x under post17's 492-519 ms, a zoom out about post15's (211-289 ms to the ultra-wide); and the
  plug-in's picture line (camera-lens22).

**The focus enhancer's tag (2026-12-12, runtime-post12).** zm127's HAL logged `[SAT_DBG_FB] Unsupport FocusEnhancer
- Failed to get adaptiveLensMode Vendor Tag.` for every frame (5515 lines, 30 a second); Samsung's app's session in
zm122 logged none. The app sends `samsung.android.control.adaptiveLensMode` (0x8129001c, int32) in its requests:
its FOCUS_ENHANCER_MODE setting, 0 off or 1 on (`SemCaptureRequest`, `te.u0.a`). The Samsung styles now send 1 in
every request (`SAMSUNG_ADAPTIVE_LENS_ON`), and the tag check requires it. The app's default for the setting was not
found in the APK, so on is a guess. On, the HAL may pick another lens for a close subject the tele cannot focus on.
Proof: no `Unsupport FocusEnhancer` lines in `phone camera sat`. The Android style still sends nothing.

**A cold 5x (2026-12-12, read from zm122 and zm127; no change).** The HAL chooses when the 5x becomes the master,
and in these scenes it keeps the 3x long past 5x. Samsung's own app (zm122) kept the 3x as master at 5.00x and at
7.85x with the 5x already running (`[1125] [7.85] A: [0:0:1:1], M : 2`), and moved to the 5x only at 19.85x. Ours
(zm127) did the same: the 5x started at 4.76x, and the 3x stayed master at 6.23x. In the Samsung style a jump's
target starts the 5x at the jump's first request, so its start overlaps the ramp and the 3x's crop. Keeping the 5x
running all the time (a physical stream of it in the requests) would add a sensor's power and heat. It would not move
the master sooner where the HAL prefers the 3x, so nothing is added for it. zm125's 501 ms (6 -> 7 at 9.01x, Android
style) was a jump without a target. The measure to take with the Samsung style: a tap to 5x or 10x in daylight, its
switch line and the sensor-gap lines.

Tests: `backend_hal.rs` `samsung_lens_switch`; `meta.rs` `set_values` through it.

**Where the 100-320 ms without a frame is (2026-12-11, read from zm120-zm125; a lasting line in `out/runtime-post9`,
not booted).**
- **The switch line.** At the change of active physical camera, the host's switch line (`frame F from physical camera
  ... G ms after frame F-1 by the sensor's timestamps`) gives 33.3 ms, one frame, at 59 of 69 switches in zm120-zm125.
  Shorter at 2 (21.1, 24.8). Longer at 8: zm121 100.0 (6->5); zm123 (`camera-inflight=3`) 66.6 three times, 99.9 and
  53.9; zm125 128.8 (6->7, the 5x at 9.01x, 501 ms after the zoom) and 66.6.
- **The rate line.** The host's 10 s `longest wait for the HAL's next picture` never exceeded 157 ms in zm120-zm122
  and zm125.
- **The plug-in.** Its hub's gap line in zm121, `a gap of 169 ms between two real frames (the sensor's own 166.6 ms
  ...)`, came about 0.67 s after the master changed.

So at the change of active physical camera the HAL keeps its frames, and the 100-320 ms gap is somewhere else: later
in the HAL's change (the plug-in README: the frames' focal length changed 0.4-0.7 s after the switch), or between the
host and the guest. Which one is not known from these lines.

The new line puts the host's sensor times beside the plug-in's:
`hal: camera C frame F: G ms after frame F-1 by the sensor's timestamps (the interval before I ms; physical camera P),
Z ms after the zoom to R`. It is said when an interval is over 50 ms and over 1.75 times the one before, at most once
in 200 ms.
- If it shows the plug-in's gaps, the HAL left them, and the Samsung style (its lens started at the tap, before the
  zoom crosses the threshold) is what can remove them: compare with `camera-zoom-style=samsung-client`.
- If it does not, the frames were lost between the host and the guest.

In One UI the HAL had the target lens streaming at the tap (`[SAT_DBG]`, 22-24 ms) and moved the master only as the
ramp crossed the threshold, so a warm sensor was there at the change. zm122's logcat has no per-frame line to show a
gap in Samsung's own preview. Tests: `backend_hal.rs` `sensor_gaps`.

The host side of video recording (`runtime/bridges/encoder`): no movie in zm111-zm117 went through the host encoder (no
`encoder: session` line in any xnuhost.log of them; the Live Photo movies are the plug-in's own lanes, `userland/camera`),
so no host-side stall of video recording is in the logs to fix.

## The lens guard: no cut to a lens that cannot serve the subject (2026-12-12, runtime-post23, booted zm142; runtime-post25 host-tested, not booted)

zm141 (camera-lens24) showed each cut moving the picture (parallax: 14.8% of the picture at wide -> 3x, 36-41% at 3x
-> 5x), softening it, and darkening it. The scene was a plant 25-30 cm away in a dark room. The S25 Ultra's 3x focuses
from 40 cm and its 5x from 80 cm, and in that light they get about 2 stops less than the wide (ISO/N^2: the 3x 0.26 of
the wide's light). Samsung's Camera app keeps the wide there (zm-sam2: master the wide at 3.00x; zm122: the 3x only by
5x, the 5x at 19.85x). We let the HAL cut at 3.3x and 5.7x.

- **What it does.** `LensGuard` (`backend_hal.rs`) reads each frame's capture result: `LENS_FOCUS_DISTANCE` (newly in
  `RESULT_TAGS`, diopters, `meta::CAM_TAG_LENS_FOCUS_DISTANCE`; nearer than 20 m only) and the ISO (sensitivity x
  boost). A lens is unfit when the subject is nearer than its minimum focus, or when the ISO it would need is over
  3200: the frame's ISO x its `LIGHT` / the current lens's. While a lens is unfit, the ratio sent to the HAL
  (`send_zoom`, from `set_zoom` and from the result) is capped at that lens's `CAP`. iOS's zoom past it is cropped by
  the capture plug-in (`lens_place` with k < 1). The device iOS is told it is on is unchanged. Only the HAL's master
  stays.
- **Hysteresis.** 4 frames unfit to keep a lens out, 15 frames fit to let it back. While a lens is kept out its limits
  are 1.25 times stricter (nearer than min focus x 1.25, ISO over 3200 / 1.25). A lens's own focus distance pins at its
  nearest, so a frame on that lens at 1.05 x its minimum focus or nearer counts as near. When it clears, the HAL gets
  the asked ratio and cuts.
- **The setting.** `ONEIOS_CAMERA_LENS_GUARD=NAME:CAP:MIN_FOCUS_M:LIGHT,...` in ascending caps (the helper's
  environment). The galaxy-s25-ultra row sets `3x:2.9:0.40:3.8,5x:4.9:0.80:4.0` (runtime-post25; post23 had caps of
  3.2 and 5.5); other rows set none (off). The
  session config's `camera-lens-guard=` overrides it (`0`: off, the rollback; `phone conf set camera-lens-guard=0`).
- **Lines (runtime-post25: every change, and a capped zoom once until it is under the cap again):** at the helper's
  first open `lens guard: keeps out the 3x (the HAL given at most 2.90x) while the subject is nearer than 0.40 m or it
  would need over ISO 3200 (3.8 times the wide's), the 5x ...; a capped zoom goes without Samsung's jump target; 4
  frames to keep a lens out, 15 to let it back (...)` (or `lens guard: off (...)` and why); `lens: kept the wide at
  4.00x (the HAL given 2.90x, the rest cropped): subject at 0.27 m (3.70 D, the frame's focus distance), the 3x focuses
  from 0.40 m (ONEIOS_CAMERA_LENS_GUARD; camera-lens-guard=0: off)`, or `...: ISO 2400 here, the 3x would need 9120 (over 3200) ...`, and `lens: the HAL's
  lenses free again at 4.00x (the last kept out: the subject was at 0.27 m, 3.70 D)`.
- **zm142 (runtime-post23): capped, but the 3x came all the same.** `hal: camera 0 zoom 3.20` at each 4x tap, the
  plug-in's trace `cam 6 ... own 3.20x`: the guard held the HAL at the 3x's cap. Still, 1x -> 4x and 0.5x -> 4x cut to
  the 3x, with the parallax jump. In Samsung's zoom style the capped zoom still went as a lens jump
  (`zoomJumpTargetRatio` 3.20, `transientAction` 1), and the HAL starts a jump's target lens at once. 3.20 is also above
  the 3x's own ratio. No `lens:` line was said: a change at 1x was below the cap, and the cap at the next lens button
  was silent. The focus distance was read correctly (diopters, 1/m; `result_focus_m`).
  - runtime-post25 sends a capped zoom without the jump target (`send_zoom`: no `Transition`) and lowers the row's caps
    under the lenses' own ratios (2.9 and 4.9).
  - It says every change, says a capped zoom once, and says one line at the first open.
  - The distances are given in metres and diopters.
- **Tests:** `backend_hal.rs` `lens_guard` (the parse, entry and clear frames, the near and dark cases, the hysteresis,
  the lines); `the_capture_result_for_the_guest` lists the focus distance among the tags read. Not yet: the HAL's own
  alignment at the cuts that remain (`phone camera sat` now keeps `ARC_SAT`, `ARC_CTL`, `MCXCore` and `WarperGPU`
  lines to read it).

Built as `out/runtime-post23` (f25d4e00: xnuhost sha256 `07644dc373435a8e...`, `oneios-camera` `264cd91bbde03ac9...`); host tests:
`runtime/host-tests.sh` (workspace with `onebridges` 221 after the host row test fix, lint, lint-android, port,
takeover-strip, links, package 32), 0 failed. **Not booted.**
It runs with camera-lens25 (`userland/camera/README.md`, "zm141").

runtime-post25: see the "Built" line in `userland/camera/README.md`, "zm142" (it runs with camera-lens26).

### zm143-zm172: the telephotos were never used; the guard's light rule kept them out (2026-12-12, runtime-post31; host-tested, not booted)

Every boot since the guard came (zm143 to zm172, 30 boots) had only physical cameras 2 (2.2 mm) and 5 (6.3 mm):
`hal: camera 0 frame N from physical camera 6|7` is in none of them, and in each of zm132-zm142 before it (the same
zoom style, no guard: the HAL cut to 6 at about 3.3x and to 7 at about 5.7x). The HAL session is not at fault. The
ratio it is given never passes 2.90x: `lens: kept the wide at 4.30x (the HAL given 2.90x, the rest cropped): ISO 2968
here, the 3x would need 11278 (over 3200)` in every one of them, first at 1x a few frames after the open (`ISO 1741
here, the 3x would need 6616`). iOS's 2x, 4x and 8x were crops of the wide.

- **The room is dim to the sensor.** The wide ran at ISO 1700-1950 and 30.0 ms at f/1.7 at 1x (2700-3300 when zoomed
  in, zm170-zm172): about 14 lux by the exposure equation (250 N^2 / (t ISO)). The scale checks against zm122 and
  zm132-zm142: One UI's light sensor said 2 lux, and the wide at its ceiling (ISO 4085, mean Y 33-38 against 73 here)
  would have needed about ISO 10000, which gives 2.4 lux.
- **Each lens has an ISO ceiling at 30 fps** (the values that repeat in every boot): the ultra-wide 1510 (f/1.9), the
  wide 4085 (f/1.7), the 3x 2089 (f/2.4), the 5x about 4922 (f/3.4). A lens needs the wide's ISO x (its f-number /
  1.7)^2: the ultra-wide 1.25, the 3x 1.99, the 5x 4.0 times. In this room the ultra-wide needs 2100-2400 and has 1510:
  its picture is darker (mean Y 73 to 47 at each 1x -> 0.5x of zm171, 0.64; the ceilings give 0.71). The 3x would need
  3400-5900 and has 2089: 0.62 of the wide's brightness at best, 0.35 when zoomed in. The 5x: 0.72 to 0.41. zm139-zm142
  measured it in the darker room: mean Y 33 to 16 at each wide -> 3x.
- **So the guard did what it was made for**, and what Samsung's own app does in the dark (zm122: master the wide at
  3.00x, the 3x from 5x, the 5x from 19.85x) and an iPhone does in low light (the wide cropped). The telephotos come
  by themselves where the wide is under ISO 842 at 30 ms (about 29 lux by the same equation; let back under 674).
  Whether this room should use them all the same is the owner's choice (a guess: an iPhone crops the wide here too).
- **A setting for that choice: `LIGHT` 0** in a lens's entry means no light rule for it; the near rule stays
  (`camera-lens-guard=3x:2.9:0.40:0,5x:4.9:0.80:0`; needs runtime-post31, where xnuhost's config takes the value too).
  With the present runtime only `camera-lens-guard=0` lets them in, without the near rule. Expected in this room either
  way: `hal: camera 0 frame N from physical camera 6 (was 5)` at iOS's 3.1x and above, `7 (was 6)` from about 5.3x,
  `cam 6 7.9 mm` and `cam 7 18.6 mm` in the plug-in's switch frames, and a darker picture on them (above). The default
  row is unchanged.
- **Fixed: the ultra-wide's frames were read as the wide's.** `guard_current` knows the wide, the 3x and the 5x. Below
  1x the frame's ISO (the ultra-wide's, at its ceiling 1510 wherever the wide is over about 1200) went into the rule
  with the wide's factor: `ISO 1510 here, the 3x would need 5738` (zm166, zm167, zm171, zm172 after a 0.6x). After a
  visit to 0.5x the 3x was kept out from a wide ISO of 674 instead of 842, and stayed out (the stricter limits of a
  lens kept out). `guard_reads`: frames below 1x leave the guard as the wide's last frames left it.
- **Which Samsung lens is iOS's telephoto.** iOS's telephoto stream is 4.30x of the wide (7.63422 / 1.7754), its 8x
  8.6x. Past 3.0x on the wide and 5.0x on the telephoto the plug-in sends the HAL iOS's whole zoom
  (`oneios_camera_ios_zoom`, placed), so the HAL's own cuts decide: iOS 4x is Samsung's 3x (7.9 mm) cropped 1.43 times
  (the 5x cannot show a field that wide), iOS 8x is Samsung's 5x (18.6 mm) cropped 1.72 times. That is the nearest to
  an iPhone 17 Pro Max, whose 8x is its 4x lens cropped 2 times. camera-lens53's group zoom does not change it: it only
  concerns the sends that are not placed (the lens's own field: 1.00x for the wide, 4.30x for the telephoto).
- **Tests:** `backend_hal.rs` `lens_guard` (frames below 1x not read; `LIGHT` 0: nothing kept out at the ceilings 2968,
  2089, 4922, a near subject still is; a mixed row), `config/tests.rs` (the value is taken). `cargo test -p onecamera`
  82, 0 failed.
- **Built** as `out/runtime-post31` (`oneios-tool build runtime`; xnuhost sha256 `5c0af96a4f7e5b73...`, `oneios-camera`
  `644aa1c14a9985c7...`); `cargo test --workspace --locked` in `runtime`: 893 passed, 0 failed; `cargo fmt --all
  --check` clean. It runs with camera-lens53. **Not booted.**

## Frames scaled on the host to the guest's pool (2026-12-11, `ONEIOS_CAMERA_SCALE=1`, off by default; host-tested, built as `out/runtime-post3`, not booted)

**What zm115 showed.** The plug-in's hub took the camera's 1920x1440 frames and scaled each into its 2304x1650 preview
pool (`PrimaryScaler: 2304x1650 '420f'`) in the guest: `hub (camera 1): 10 s: ... a frame: scaling 9.4 ms`, 3.6-9.4 ms
a frame with 41-610 page faults, twice with two lenses (`docs/camera-redesign.md` B9, C2).

**What changes, with the switch on.** A START asking a size the camera does not give (even, within the transport's
limit and the guest's frame buffer `room`, not a high-speed session) gets its frames at exactly that size. The helper
still opens the camera at its nearest size (the same session, sensor mode and rate as before), and in the conversion's
one pass takes the largest centred window of the asked aspect (`convert.rs` `centre_window`: 1920x1440 into 2304x1650
is the window 1920x1374 at 0,32) and scales it bilinearly into the ring (`yuv_scale_to_nv12`: each output row blends its
two source rows across the window in one vectorized loop, then takes its columns). Every frame's header says the asked
size, and so does the START's answer (`Core::delivered`). A start asking a size the camera has, an odd size or one over
the room: the picture as it is. Off (not set): as before. Lines: the start's `hal: camera 0 (wide) 1920x1440 at 30-30 fps
(asked 2304x1650 at 30, room R), scaled on the host to 2304x1650 from its centre 1920x1374 at 0,32
(ONEIOS_CAMERA_SCALE=1)` (or `kept streaming ...` with the same words), and the helper's `hal: 10 s: ... pictures copied
(F fps) of WxH, C ms a copy` whose C is the conversion and the scaling together.

Cost: 3.5 ms a frame for 1920x1440 into 2304x1650 on the build PC's x86 core in a release build (the plain conversion
0.2 ms), at native speed and with no page faults; the phone's figure is the `C ms a copy` above (not measured yet). The
ring carries 5.7 MB a frame instead of 4.1.

**What the plug-in has to do (its helper's part, `userland/camera/README.md` "Frames scaled on the host"):** ask its pool's
size in FORMAT (the PrimaryScaler's, e.g. 2304x1650) instead of the camera's, and skip its scaling when a frame already
has the buffer's size (copy it, or better fill the buffer from it as is); keep its own window when CMCapture gives a
CropRect other than the whole picture (the host's window is the centre only) and its own half turn for the front camera.

Tests: `convert.rs` `the_centre_window`, `scaling_at_the_same_size_is_the_conversion` (equal to `yuv_to_nv12` byte for
byte), `scaling_up_and_down` (a ramp stays a ramp from black to white in every row, the chroma constant; planar and
interleaved CbCr give the same frame); `core.rs` `scaled_on_the_host` (`scale_target`'s limits, then with the test
camera: off, the camera's size in the frames; on, the asked size in the START's answer and in the ring's frames, the
session kept).

## Two cameras at once (2026-12-12; host-tested, not booted)

**What it is for.** Telegram's round video message (and any other app) uses iOS's `AVCaptureMultiCamSession` with
the back wide camera and the front camera at once; flipping only switches its outputs. With one camera on the host
the camera the session does not run gave black frames (camera-lens65). The S25 Ultra's HAL lists the concurrent pairs
`{ 1 0 } { 3 0 }` (the front camera 1 beside the back logical camera 0).

**How.** The second camera is run by a second process of the same helper, with a ring of its own; the
`oneios,camera` device merges both helpers' frames onto its one frame queue, each frame with its camera in
`oc_frame.role` and a sequence of its own (`drivers/camera/oneios_camera_proto.h` START2/STOP2).

- `link.rs`: `Camera::second()` starts, at the first ask, a sibling helper with the arguments `3 BACKEND second`
  (BACKEND: the first helper's, else `$ONEIOS_CAMERA_BACKEND`, else `auto`) and keeps it; it only spawns
  (posix_spawn) and returns. A sibling whose helper is gone is started again at the next ask (`camera: the second
  camera's helper (pid N) had ended: it is started again`). `Camera::close()` closes the sibling first, with the same
  bounded wait. `Camera::delivering()` is what the helper's last state said it delivers (width, height, fps).
- `helper.rs` with `second`: one line `second: this helper runs the second camera of a multi-camera session` after
  the camera list (no `modes:` lines a second time); no provider page-out (the first helper's; paging the provider
  out while the other camera streams would stall it); a STOP closes the camera at once (the first helper may open it
  next); its end closes the camera only (the torch and cameraserver are the first helper's). The HAL back end's
  stand-in sensor manager and the cameraserver stop are skipped by themselves in it: `checkService` finds the first
  helper's stand-in (`backend_hal/ffi.rs` `stand_in_sensor_manager`).
- `virtio_camera.rs`: `OC_CMD_START2` (role, width, height, fps, room): ENOTSUP with the switch off; EINVAL unless
  the role is `OC_ROLE_FRONT` (and the sizes within `OC_MAX_*`); EAGAIN with no stream started; EINVAL unless the
  stream is `OC_ROLE_WIDE`; EBUSY unless `second_beside` of what the first helper said it delivers (what START asked
  before it said so); then `second_cap` (at most 1920x1440 at 30 fps, within the guest's room) and the sibling's
  start, no still stream; EIO when the sibling cannot be started. `OC_CMD_STOP2` stops it (0 also when none runs).
  `STOP` stops the stream only; a `START` of another role than the wide camera, and a reset, stop the second camera
  too. `ZOOM` and `EXPOSURE` of the second camera's role go to the sibling, a reset's zoom forgetting to both; TORCH
  and STILL are the stream's. The second camera's frames go into posted buffers the same way as the stream's
  (`deliver_lane`: the stream's path and lines unchanged), counted on their own; the guest's post of a buffer tries
  the stream first, then the second camera. Its end (a state with an errno, the helper gone) is never handed to the
  guest as an error frame (the guest's driver would take it for the stream's end): it is said and the second camera
  is marked stopped.
- **The switch** (the S25 Ultra only): the `galaxy-s25-ultra` host row's environment word `ONEIOS_CAMERA_SECOND=1` and
  its boot argument `oneios-camera-second=1` (the capture plug-in's). xnuhost's `camera-second=0|1` wins over both
  (`session/bridges.rs` sets `ONEIOS_CAMERA_SECOND` before the helper starts; `config.rs` puts
  `oneios-camera-second=0|1` in the boot arguments before the row's word, which is then not added). The device reads
  `ONEIOS_CAMERA_SECOND` once, at its creation: `1` on, anything else or unset off (every other phone and the S24
  Ultra as before). Rollback: `oneios-tool phone conf set camera-second=0`.

**Lines** (xnuhost.log):

```text
camera: a second camera beside the stream: on|off (camera-second=, ONEIOS_CAMERA_SECOND)
camera: the second camera's helper PATH (pid N)
camera: second camera: role R asked WxH at F fps (capped to WxH at F), beside role P at WxH at F fps
camera: second camera: role R refused (EBUSY): the stream of role P is WxH at F fps
camera: the second camera's helper has N cameras
camera: second camera on: WxH at F fps
camera: 10 s (role R, the second camera): N frames to the guest (X fps), M made while it had no buffer posted, K of them handed out at its next post, T torn copies
camera: second camera (role R) stopped: STOP2 | the stream changed to role R | the guest reset the device
camera: second camera (role R) ended: <strerror>
oneios-camera: second: this helper runs the second camera of a multi-camera session
oneios-camera: the second camera's helper closed the camera and ended in N ms
```

With no second camera asked the single camera's path and lines are as before.

**Tests:** `proto.rs` `the_second_camera` (`second_cap`, `second_beside`); `tests/headers.rs` (`OC_CMD_START2`,
`OC_CMD_STOP2`, `OC_SECOND_*`, `ONEIOS_CAMERA_SECOND` and `oc_second_cap` / `oc_second_beside` against the C on
eight cases); `tests/camera.rs` `second_camera` (the `test` back end: the switch off gives ENOTSUP and starts no
helper; EAGAIN, EINVAL and EBUSY; the wide stream and the front camera interleaved, each with its role, size and
rising sequence, from two helper processes; a front zoom; STOP2 leaving the stream running; START2 again reusing the
helper; a START of the ultra-wide stopping the second camera); `bridges/hw/test_hw_backend.rs` (the words on the S25
Ultra's row only); `xnuhost` `config::tests::camera_second_switch` (the key, the boot word on the S25 Ultra, the key
winning over the row, nothing on the S24 Ultra unless asked). `cargo test -p onecamera`: 87 + 3 + 3 passed; `onebridges`
237 passed; `xnuhost --lib` 406 passed; clippy (host and `aarch64-linux-android`, `-D warnings`) clean. Built as
`out/rt-dual1` (`oneios-tool build runtime out/runtime-dual1`, its `bin/` over a copy of `out/rt-zm188`; xnuhost sha256
`b5fb0bc577a724c6...`, `oneios-camera` `eeba31188b2f4ae7...`). **Not booted.**

## Not done

- Stills above 4096x3072 (the 200 MP sensor's full size): the transport carries at most 4096x3072 (the 4:3 12 MP
  frame, 4032x3024 or the sensor's own 4:3 size, fits); a photograph is the stream's frame, not a second still stream.
- Exposure and focus controls from iOS (the HAL's own auto modes run). The zoom ratio is done ("Zoom from iOS"
  above), and the torch (below).
- Two cameras at once beyond the S25 Ultra's front-beside-wide pair ("Two cameras at once" above; not booted).
- The microphone for video is the audio bridge's.

## The Rust port (`onecamera`, 2026-11-23; runtime/RUST.md)

One Rust module per C file (the table above; the C is gone from the tree): the C's `br_camera_*` calls are `link.rs`'s
`Camera` methods, `br_camera_create` is `virtio_camera::create`. Log lines are the C's, byte for byte. The commands
are at the top of this file.

- The two programs are dynamic on Android: `build.rs` links libcamera2ndk, libmediandk, libbinder_ndk and
  libnativewindow into the bins only (`rustc-link-arg-bins`); xnuhost links the library statically and needs none of
  them (checked: a static aarch64 program over `link` and `virtio_camera` links and runs under qemu-aarch64). Both
  programs, stripped, pass `runtime/package/elf-check.sh` (2026-11-23).
- `tests/headers.rs` compiles a probe of the C headers with the host's `cc`, and one of the NDK's headers with the
  NDK's clang (static, run under qemu-aarch64) for every NDK number the back ends use; each skips with a line when its
  compiler (or qemu) is not there.
- The HAL back end's parcel layouts are functions over a `Parcel` trait, tested on the host against a fake parcel; the
  NDK back end's names and its `stopped at:` diagnosis are plain functions, tested too. The binder and camera calls
  themselves have not run on the phone in Rust.
- Changes from the C, on purpose: the helper sleeps in poll(2) until a message, a stream error (an eventfd) or a
  signal (the C woke every 200 ms); the ring's seqlock has the reader's acquire fence (including retrying on torn
  `header.bytes` before reporting `TooBig`) and `has_new_for_role`/`read_for_role` so camera switches discard stale
  frames from a prior role without consuming a guest buffer; `Camera::close` is explicit (the device holds the bridge);
  the HAL's stream lock is never held across a binder call or across `AHardwareBuffer_lockPlanes`/NV12 conversion/unlock
  (with plane stride checks, one-shot drop logging on `AHardwareBuffer_lockPlanes`/plane failure, a `monotonic_ns()`
  fallback when a result arrives before its shutter notify, and teardown waiting on in-flight copies).
- **AIDL v2 HAL fixes (2026-12-03, host-tested + Android cross-built, not yet phone-booted):**
  - `meta.rs`: `ANDROID_INFO_SUPPORTED_BUFFER_MANAGEMENT_VERSION` (`0x150002`) enables camera-wide HAL buffer management
    only for `HIDL_DEVICE_3_5` (`0`), not `SESSION_CONFIGURABLE` (`1`, AIDL v2+), where `HalStream.enableHalBufferManager`
    from `configureStreams()` decides per stream (previously any presence of tag `0x150002` forced `hal_buffers = true`,
    sending `bufferId = 0` even when the HAL expected client-managed buffers).
  - `backend_hal.rs` / `backend_hal/ffi.rs`: `resolve_alloc_format()` falls back to `YCbCr_420_888` (`0x23`) when
    `HalStream.overrideFormat` is `0`, and `AHardwareBuffer_allocate` retries with `YCbCr_420_888` / `CAMERA_OUTPUT |
    CPU_READ_OFTEN` if a vendor override format or private usage bit is rejected, logging the exact status/format/usage
    on failure. In `session-mode=takeover` on S24 Ultra, `takeover-stops=default` already stops `cameraserver` and keeps
    `sec-camera-provider` (`ICameraProvider/internal/0`) running, so `oneios-camera` uses `HalBackend` directly (`hal: 5
    cameras` -> `the helper has 3 cameras`).
- **Torch / Flashlight support (2026-12-03, host-tested + Android cross-built, not yet phone-booted):**
  - Protocol & transport: `OC_CMD_TORCH = 4` (`proto.rs`, `virtio_camera.rs`), `Kind::Torch = 7` (`msg.rs`, `link.rs`,
    `helper.rs`), `Core::set_torch` (`core.rs`), and `camctl torch off|1..100` (`camctl.rs`, with `camctl list` showing
    `flash(1..N)` from `ANDROID_FLASH_INFO_AVAILABLE` / `ANDROID_FLASH_INFO_STRENGTH_MAXIMUM_LEVEL`).
  - `backend_hal.rs` / `backend_hal/ffi.rs`: calls AIDL v2 `ICameraDevice::turnOnTorchWithStrengthLevel` (method 7,
    vtable-verified in S24 Ultra `camx.device-impl.so`) or `setTorchMode` (method 6) when idle (resolving physical
    sub-cameras to their parent logical camera), patches `ANDROID_FLASH_MODE` (`0x40002`) in capture request settings
    when the rear camera is streaming, and falls back to Qualcomm `pm8350c-flash-led`
    (`/sys/class/leds/led:torch_{0..3}/brightness`, `torch-light0`) or `/sys/class/camera/flash/rear_flash`.
  - Logical multi-camera physical sub-camera discovery (`2026-12-07`, host-tested, not yet phone-booted): `meta.rs`
    parses `ANDROID_LOGICAL_MULTI_CAMERA_PHYSICAL_IDS` (`0x1a0000`, `CamInfo::physical_ids()`), `backend_hal/ffi.rs`
    queries `getPhysicalCameraCharacteristics` (method 1) for hidden physical sub-cameras, opens them through their
    parent logical camera with `write_configuration_for(..., physical_camera_id)`, and routes torch control through the
    parent logical camera.
  - Stuck-ON failsafe & cleanup guarantee: `force_sysfs_torch_off()` sweeps `led:torch_{0..3}`, `torch-light0`,
    `led:switch_{0..1}`, and `rear_flash` whenever AIDL `setTorchMode(off)` fails (in `set_torch(..., 0)` or
    `HalBackend::drop`), `NdkBackend::drop`, `Core::drop`, `helper.rs` exit, `virtio_camera::reset`, and
    `runtime/scripts/oneios_return.sh` (`torch_off`) all turn torch OFF so returning to One UI never leaves the
    flashlight stuck on.
    Since 2026-12-08 (issue #121) both leave `led:torch_N/brightness` alone where a `led:switch_N` node exists: on a
    Qualcomm flash driver the switch lights the LED and `torch_N` holds the torch current One UI's camera HAL set (10
    with the torch off on an SM-S938B), and zeroing it left One UI's flashlight dead until a restart. The switch saves
    every flash node in `control/base/torch` and the return writes One UI's values back (`torch: ... -> 10 (One UI's
    value)` in `return.log`); a lit switch node or `rear_flash` is still zeroed, and `torch_N` only on a phone without
    switch nodes. Host-tested (`force_sysfs_torch_off_at_keeps_torch_current_beside_a_switch`, the return's
    `torch_off` on a fake sysfs); not booted.
