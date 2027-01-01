# Native guest behavior and recovery

[iOS userland](userland.md)

- [Persistent icon recovery](#persistent-icon-recovery)
- [Ambient clock recovery](#ambient-clock-recovery)

## Persistent icon recovery

For persistent placeholders or the same icon on unrelated apps, return to One UI.
Use matching host and staged Android tools. Run `oneios-tool phone ikernel rebuild-icons`
once on a stopped, verified V54 root and switch normally. The command takes the
preparation lock and moves the complete `com.apple.IconsCache` directory, index
and bitmaps together, from
`private/var/containers/Shared/SystemGroup/systemgroup.com.apple.lsd.iconscache/Library/Caches`
to `/data/local/tmp/oneios/icon-recovery/com.apple.IconsCache`. It refuses linked
paths, a custom root, interrupted firmware selection and an existing backup.
It leaves SpringBoard layouts, installed apps and GPU access untouched. Check
the affected icons after the next unlocked launch and again after a restart.

To roll back while stopped, run `oneios-tool phone ikernel rebuild-icons --restore`.
If iOS has already built a replacement this exchanges the two directories, so
the printed backup then holds the replacement. Keep that directory until the
restored cache is verified. This adapts [iDroid #4126](https://github.com/tiann/iDroid/commit/2a991cbc)
without its one-boot GPU restriction. A denied `iconservicesagent` device previously
left OneiOS with missing icons. The Linux phone suite passed 288 tests, four
ignored, including backup collision, atomic rollback, symlinks and unknown roots.
Host tested only, no claim that every rendering issue is a stale cache.

## Ambient clock recovery

Boot 29 on the S24 Ultra (24B156) recorded 38 PosterBoard assertions in ambient role setup.
All five ClockPoster configurations lacked `com.apple.posterkit.provider.descriptor.identifier`.
SQLite passed integrity and foreign key checks. None of the five clocks was selected. The
initial cause of the missing files is unknown.

With iOS stopped, `oneios-tool phone ikernel repair-ambient-clock` checks the last session log
for repeated `descriptors must have descriptorIdentifiers` failures matching a stored ambient UUID.
It refuses non-ambient configurations, existing descriptor sidecars and populated descriptor
directories. It moves only `com.apple.ClockPoster.ClockPosterExtension` into the printed private
backup directory. It does not inspect selection state or edit the poster database. Check selection
before using this on another root. To roll back with iOS stopped, move any regenerated extension
aside, then move the saved extension back under the native root's
`private/var/mobile/Library/Application Support/PRBPosterExtensionDataStore/61/Extensions/`.

On Boot 30 the system rebuilt five descriptors and all five identifier files. The repeated
assertion stopped through a power-key test. A separate chronod abort preceded first scanout.

### V54 rear camera on Boot 48

The 24B156 still coordinator accepts the primary stream and an optional
telephoto stream in the rear graph. Boot 47 passed a third preview source
to a missing still input. The [camera provider](../userland/ikernel-camera/still_ports.inc)
limits the still sink's source dictionary to the recognized inputs, leaving
the preview graph and unknown configurations unchanged.

The reverse occurs on the S22 Ultra. The coordinator has a telephoto output only
when the device has a telephoto stream and the session's sources include it, but
`isBravoVariant` alone makes the sink join that output, and `cameracaptured`
aborts with `Output can't be nil`. Where the two disagree, the provider hides the
telephoto stream from that one sink while it is built.

On SM-S928B, Boot 48 enumerated the four rear lenses and front camera.
The earlier `Input can't be nil` abort did not recur in the captured attempt.
The preview connection from `BWDockKitNode` to `BWPreviewStitcherNode`
then lacked a format for `SynchronizedSlaveFrame`. Graph construction
returned `-16401` before a rear stream opened. No rear photo was saved.

On 24C69 the SM-S928B reproduced this error on 240 graph builds in one session.
The [preview adapter](../userland/ikernel-camera/preview.inc) selects single-stream
processing for the rear preview and its zoom inset. The provider routes one physical
sensor at a time. There is no second frame to stitch. The adapter checks the exact
initializer signature and leaves other signatures and front-only graphs untouched.
The ISP looks up pixel pitch, focal length and f-number by selected role, including
the second telephoto on the shared V54 port. Aperture values describe the lens.

The provider maps smooth continuous focus to the Android video mode and ordinary
continuous focus to picture mode. An explicit near range on `AutoFocusRangeRestriction`
selects MACRO for the next single-shot scan. Reopening a stream restores the region
before starting a new single-shot scan. The bridge resolves unavailable modes per lens.
These translations have host coverage. Stock Camera does not expose every mode as a button.

The first single-stream run passed graph construction. At startup the shared
buffer allocator read a missing pixel format on a rear output and rejected the
`420f` pool. A second run resolved all eight named formats after aligning the
rear Fig stream geometry, but still hit this exception. The ISP now fills
missing rear preview and still configuration fields on readback, keeping the
explicit pool, format and dimensions supplied by the graph. Matching-size
NV12 copies use synchronous parallel strips before unlocking the pixel buffer.

The rear group keeps one active source, Back. The stream selector on 24C69
receives virtual zoom before the scaler applies its overscan adjustment.
For the multiplexed rear stream it keeps the current source, converts zoom
using the group's wide base, and requests the lens and remaining digital zoom
from the host. Later scaler writes cannot override that choice. Standalone
streams and unfamiliar selector signatures retain their original path.
See the [phone measurements](port-handoff/rear-hal.md).

When available, HAL feedback supplies the measured lens position, focus
scan and exposure search state. The ISP uses the measured compensation
in EV for EXIF. Before that reading it converts the requested Fig gain
to EV. A single-shot focus rectangle also meters exposure unless the
client set a separate exposure point. Returning to continuous autofocus
clears only the exposure point that followed focus.

### Native sensor still processing

The OneiOS V54 provider asks the host for unprocessed Bayer stills. It
receives the [RAW16 record](booter.md#native-camera-stream-changes) in
sensor coordinates. The preview continues to use a separate NV12 stream.
The provider writes a 4096-byte [DNG header](../userland/ikernel-camera/dng.inc)
ahead of the samples in memory. This single-image DNG has no JPEG preview.
It describes the sensor pattern, black and white levels, orientation,
neutral point and color calibration. It is not saved as a second photo.

The [system renderer](../userland/ikernel-camera/system_raw.inc) first
asks Apple's [CIRAWFilter](https://developer.apple.com/documentation/coreimage/cirawfilter?language=objc)
to develop the sensor data with its default adjustments. If no filtered
image is available, the provider tries the operating system's CIImage
DNG reader. Core Image frames the output for the selected zoom and Fig
pixel buffer. A completion acknowledgement requires a successful render.
The [guest fallback](../userland/ikernel-camera/raw.inc) uses parallel
CPU strips with vImage or software conversion if Apple cannot render
the DNG. These are distinct results in the host log. Devices without a
compatible RAW configuration retain the Android YUV still path.

The system Camera app still receives a processed still from the ISP and
controls the encoded photo. This does not publish an Apple ProRAW format,
implement an Apple sensor driver or enable Apple Neural Engine processing.

### Native phone artwork

The V54 firmware kit retains the original 3x product metadata on disk. In
memory, the 720x1560 at 2x conventional-notch mode uses artwork subtype 2340
and scale 2. The radius descriptor uses 75 pixels at scale 2. This keeps
the native backing size and touch axes while supplying UIKit with a screen
shape for the 360x780-point grid. The setting leaves the saved icon order
and widget positions alone. See [the boot settings](booter.md).

### Native GPS daemon selection

On the Mi A3 GSI with iOS 27.3 (`24C69`), the Android GNSS HAL lookup failed.
The stock `gpsd` tried to find Apple SPI hardware and asserted twice in
`GnssHalCommSpi.cpp` about eleven seconds apart. When xnuhost supplies a nonempty
`--gnss-socket` path, iKernel now runs the installed executable
`/usr/libexec/ikernel-gpsd` for launchd's `/usr/libexec/gpsd` request even if
the socket is absent. The stock file and launchd job stay intact. Without a
configured path, automatic discovery still requires an existing socket.

The [guest bridge](../userland/ikernel-gpsd/ikernel-gpsd.m) waits for a CoreGPS
`START` request before opening [the GNSS device](hardware.md#native-gnss-availability).
Each XPC connection owns its normal and emergency subscriptions. Replies
go to the requester. Idle clients receive no fixes and cannot keep the
device open. A failed read source closes the descriptor before reporting
unavailability. The helper samples read-only CoreLocation status during
active requests and discards stale results. Visibility of status and
appstatus under the existing `com.apple.coregps` entitlement still needs
device verification. A missing result keeps best accuracy.
Host tests passed with `runtime/ikernel/test-host.sh --bin ikernel -- gnss`.
On a phone, check for `ikernel-gpsd: listening on Mach service com.apple.gpsd`
and no repeated SPI assertion. A listening daemon alone does not confirm a location fix.

### Native cellular call services

On iPhone18,2 24B156, WirelessRadioManagerd retried roughly every 15 seconds
when AppleBaseband was absent. The S24 Ultra reports [#316](https://github.com/akshaynexus/OneiOS/issues/316)
and [#317](https://github.com/akshaynexus/OneiOS/issues/317) recorded 10 and 13
`Unable to communicate with AppleBaseband driver` exceptions. Before launchd starts,
iKernel now adds a `com.apple.WirelessRadioManager` disable to the prepared XML
`disabled.plist` only when there is no baseband socket and no existing override.
It records ownership in `/private/var/oneios/wireless-radio-manager-no-baseband`
and removes its own disable when the bridge returns or the guest profile changes.
Existing explicit overrides and binary plists are left alone. On a prepared root
this needs only the updated `bin/ikernel`. Host tests passed with
`cd runtime/ikernel && cargo test --locked baseband::`. The S24 Ultra boot with the bridge enabled logged
`baseband: guest QMUX iface 5 tx 256 rx 309`. The no-bridge path is host-tested only. Verify the
repeated exception stops with cellular off, then check normal radio manager
startup with the bridge enabled.

The Boot 33 launchd cache retained CommCenter but omitted the stock 24B156
`com.apple.telephonyutilities.callservicesd` job. This removed `com.apple.callkit.service`
and the phone call controller listeners. With `native-cellular=1`, run
`oneios-tool phone ikernel sync-v54` while iOS is stopped to restore the missing
job from the original cache without its launch events, keep-alive or automatic start.
The disabled policy applies again after syncing with cellular off. The migration
test covers both settings, a repeat sync and listener preservation. The updated
cache was staged for Boot 34. Listener availability alone proves neither modem
startup nor a working call.

Native cellular also restores `com.apple.imagent`, `com.apple.StatusKitAgent`
and `com.apple.cmfsyncagent`. Guest preparation seeds the missing Messages
migration build marker from the installed System version without replacing an
existing marker or other preferences; firmware upgrades apply it to the verified
Data copy. With cellular disabled, these jobs follow the disabled policy. On the
Galaxy S26 Ultra with iOS 27.3 (24C69), the owner confirmed SMS send and receive,
a lock-screen notification and a physical volume-chord return with the earlier
[#580](https://github.com/akshaynexus/OneiOS/pull/580) build. The updated policy
transitions and upgrade path are host-tested only.

On Boot 36 the restored daemon aborted while discovering displays. Both the
stock and prepared 24B156 launchd caches retain BackBoard's
`com.apple.CARenderServer` listener. The [first-launch wait](native-runtime.md#call-services-and-backboard-startup)
is in ikernel. It leaves CallKit listeners and cellular policy intact and
requires no further launchd migration on an already synced root.
### DeviceConfiguration services

The V54 iPhone launchd migration restores com.apple.deviceconfigurationd
and com.apple.DeviceConfigurationAgent on demand, including roots where
the previous policy suppressed them. The watch policy and UsageTrackingAgent
remain unchanged. Host migration tests cover previously disabled jobs.

### V54 camera profile

Rebuild from the original firmware profile so the Microphone device and
its audio presets survive when the installed driver has the input FIFO.
The wide camera gains supported 4:3 MultiCam formats. The profile clears
unsupported vision data delivery in device and common settings.
[Camera setup](building.md#6-on-the-phone) covers updating existing roots.

### Native setup preferences after migration

On a freshly prepared Mi A3 test root, the setup migrator left only the two-element
`lastPrepareLaunchSentinel` value. For this specific state, stop the guest and run
`oneios-tool phone ikernel repair-setup-seed --allow-treble`. The command backs up
the original, keeps the sentinel and reapplies the installer defaults. It refuses a
domain with additional keys. The backup path is printed on success.
