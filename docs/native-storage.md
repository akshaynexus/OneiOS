# Native storage and software updates

[Native iKernel runtime](native-runtime.md)

- [Native iPhone storage reporting](#native-iphone-storage-reporting)
- [Native iPhone passcode state](#native-iphone-passcode-state)
- [Native iPhone Software Update](#native-iphone-software-update)

## Native iPhone storage reporting

The default 24B156 guest shares Android `/data`. Passing through the whole host
capacity made unrelated One UI files count as iOS usage. While stopped, the phone
tool counts allocated blocks in `ikernel-root`, including the OS and user data.
It counts hard links once, skips other filesystems and does not follow symlinks.
Automatic capacity is that usage plus available space above a 2 GiB One UI reserve.
A custom whole-GiB total can reduce this amount. If host space changes, preparation
clamps the effective total between usage and the current maximum.

The tool records the measurement and requested total in
`System/Library/Caches/idroid/oneios-storage`. At launch, iKernel logs
`ikernel: storage:` and uses one pool of free space. The v3 record tracks
System, Preboot, Hardware, xART and Update separately. Data is the remaining
allocation. Each volume contributes its own `ATTR_VOL_SPACEUSED` once.
The phone tool refreshes older records at stopped preparation and preserves
the selected limit. OneOS and the CLI include the auxiliary volumes in System.
The whole `disk0` media has an `IOBlockStorageDevice` provider, so a client
can follow the boot volume's parents and find the same disk capacity.
On a native iPhone with a valid storage record, iKernel sets the boolean
`EmbeddedDeviceTypeRoot` on this provider. The partition library can match
the device directly and find the same property from a volume's parents.
Only the boot disk's provider receives the property. This also applies to
existing installations when iKernel loads the saved registry.
CacheDelete subtracts System usage from
the shared capacity to size Data. Giving it the whole guest for both volumes
previously left no room for app data in that calculation. The registry's Data
and active Update volumes use the same total as the filesystem calls.
Free space tracks shared host availability, so changes
made by Android during a session can affect the live estimate. Preparation refreshes
the measurement after a session. Without a valid record the old host view remains.
The [OneOS and CLI controls](building.md#native-ios-storage) change the reported
capacity. They do not reserve blocks, enforce a write quota, repartition the phone
or truncate files.

Free space alone does not establish support for installing an iOS update in
Settings. This native port targets a verified 24B156 image. The size check in
`softwareupdateservicesd` runs separately from that installer.

### File-reference URLs

iKernel shares its bounded inode-to-path cache across guest processes. A file
reference obtained by one process can therefore be resolved by another through
`fsgetpath` or `openbyid_np`. Entries are checked against the requested volume
and inode, and callers still validate the resolved file. Cache misses use the
existing bounded directory search. Paths longer than 511 bytes are uncached.

The Safari photo-picker investigation on a Galaxy S25 Ultra found a registered
PNG whose file-provider handoff failed with Cocoa error 256 and item-provider
error -1000. Cross-process cache coverage is tested on the host.

Bank vouchers snapshot the original holder's identity when created. Forwarding
updates the immediate sender in the transmitted copy and leaves the retained
voucher unchanged. Persona tokens and PID queries can report both identities
after either process exits. Modifying the bank persona leaves both identities
intact. On Mach message receive, iKernel also applies
XNU's bank persona adoption rule. A task in a default persona retains its own
persona when it cannot adopt the sender's. System and system-proxy personas
can adopt a compatible persona. The receive path retains the original holder.

**Galaxy S25 Ultra, 2026-12-29.** The owner confirmed that selecting a photo
and confirming it in Safari attached it to the Google AI composer on the
updated iKernel. The earlier filesystem change alone did not resolve the
failure. The voucher and receive-path regression tests passed on Linux.

**S24 Ultra verification, 2026-12-16.** The OneOS root command and host CLI
shared a 32 → 36 → 32 GiB limit. Both 1 and 999 GiB were rejected. Automatic
was restored before switching. The v22 boot logged 27,177,525,248 bytes used
and 21,710,426,112 available. Settings showed approximately 27.3 GB used of
49 GB. Its app list stayed on Sizing. Software Update requested 3,798,085,632
bytes and reported zero shared free bytes even though CacheDelete logged
21,640,368,128 free bytes.

**S24 Ultra v24.** The 24B156 CacheDelete daemon reads shared free
space via `APFSIOC_ENTITLED_RESERVE`. Its query now reports the live shared
pool after the One UI reserve and custom limit. Dedicated reservations are
zero and requests to change them return `ENOTSUP`. On F2FS and ext4, where
file clones are independent copies, the app size service can query volume roles
and enumerate an empty clone map. Reflink filesystems do not advertise this
map. Software Update reported 21,391,163,392 bytes of shared free space.
`spaceattributiond` stayed up but could not locate the containing block
device. Its app sizer reported 26,968,502,272 bytes used and zero capacity.
It also counted host usage at Preboot and skipped directories after
unsupported directory statistics calls. Settings remained on Sizing.

**v25 follow-up.** As well as the provider and volume split, the native phone
answers the 24B156 v3 directory statistics GET on copy-backed volumes using
allocated blocks. Walks stay below the mount root, skip symlink targets and
count hard links once per walk. They stop at 64 directory levels, 32,768
entries per request or 262,144 entries per process per five-second window.
Incomplete walks return an error. SET and persistent indexes remain unsupported.

**S24 Ultra v25, 2026-12-16.** The runtime reported 48,758,226,944 bytes
of capacity and 21,399,728,128 available at boot. The guest's app sizer
reported the same capacity, 374,801,615 bytes for visible apps and positive
system data in 1.29 seconds. Some paths still requested unsupported SET.
These totals do not confirm that every app appeared in Settings.

## Native iPhone passcode state

An experimental, opt-in native iKernel screen passcode library is built with
`oneios-tool build ikernel guest --guest-parts passcode --out out/ikernel-passcode`.
It stores a salted software verifier under
`/private/var/mobile/Library/Preferences/org.oneios.passcode` and injects into
SpringBoard and Settings on iPhone iOS 27. On 2× notched profiles, SpringBoard
keeps its split status bar when passcode or Face ID support is installed.
An explicit library override still takes precedence over the split bar.
The guest's AppleKeyStore remains
passcode-free. Its private method compatibility, repeated lock, Settings flow,
and notification delivery have not been independently verified on a phone.
The owner reported that passcode use works on the Galaxy S25 Ultra. With the iOS
session stopped, `oneios-tool phone passcode reset` removes the verifier from
the default native guest root. Do not rely on this experimental build to secure data.

The opt-in `face-id` guest part builds a Settings/SpringBoard library and
`oneios-faceunlockd`. It adapts ios-hyper's enrollment and lock-screen hooks
and uses AVFoundation's front camera with Vision faceprints. The daemon runs
only when both files are installed. A launchd job updates the MobileGestalt
cache's `PearlIDCapability` answer when the cache is created or replaced, as
Settings selects its pane from that cached answer. Build it together with `passcode` using
`oneios-tool build ikernel guest --guest-parts passcode,face-id`.
The passcode shim explicitly starts the Face ID hooks on the main queue.
This avoids relying on initialization of an early inserted library.
For a complete local runtime package, use
`oneios-tool build all --with-ikernel --with-ikernel-passcode --with-ikernel-face-id`.
Face unlock requires a successful passcode unlock since SpringBoard started.
This is experimental camera-based matching, without TrueDepth or a verified
liveness check. Camera access, enrollment and repeated unlock require phone
validation. The front camera working in Camera.app alone does not establish
daemon access or Vision faceprint availability.

Without the experimental library, the native software guest has no device passcode facility. Its read-only
AppleKeyStore device state and extended state now report the same configuration
as its existing lock-state query. The structured queries previously returned
zero-filled buffers. On the S24 Ultra v24, SpringBoard reported
`hasPasscodeSet: YES`, ManagedConfiguration could not read public passcode
metadata and Software Update asked for a device passcode. On the 2026-12-16
v25 boot, SpringBoard reported `hasPasscodeSet: NO` and CommCenter reported
`isPasscodeSet:false`. The public metadata file was still absent. The owner
confirmed the passcode prompt was gone. The owner's 27.3 download attempt
failed while loading the update service with `MobileSoftwareUpdateErrorDomain`
7 and an invalid XPC connection. Launchd recorded failed lookups for the
disabled `com.apple.mobile.softwareupdated` installer. No Android lock setting, Apple Account
verification or update authorization is changed. Use a supported OneiOS
image for upgrades.

## Native iPhone Software Update

Firmware preparation v27 restores `com.apple.mobile.softwareupdated` on
demand by default. The previous failure occurred during `loadUpdateBrainWithMAOptions`
before an update payload was confirmed. Stopped-root migration needs the
original launchd cache. It changes no update preferences and issues no update
request. Automatic Updates and other iOS clients can still request work.
The supported native boot path checks a 24B156 device tree and matching
image hashes. In-place preparation of 27.3 failed on the S24 Ultra.
Keep automatic updates off during testing.

**S24 Ultra, 2026-12-16, firmware preparation v27.** On 24B156, one
manual **Update Now** request for 27.3 (24C69) recorded acceptance of the
terms and displayed **Update Requested**. Settings showed Automatic
Updates on. Launchd started `softwareupdated` and the service reported
`loadUpdateBrainWithMAOptions | SUCCESS`. A size query logged error 9
(`missing InstallationSize`), then `MSUPreflightUpdate | SUCCESS` followed.
At 04:31:38 UTC, `mobileassetd` returned `MADownloadSuccessful` for
`com.apple.MobileAsset.SoftwareUpdate` with `downloadSize:3422552064`.
The update service recorded `DownloadingSU` → `DownloadSucceeded` and
finished fetching additional assets at 04:32:12 UTC (100% fetching,
50% overall).

**Preparation failed.** The updater reported 17.1 GB available on Data,
then waited 30 seconds for `EmbeddedDeviceTypeRoot`. The I/O service
lookup failed. At 04:32:43 UTC the updater reported
`failed to init update partition. error 1`. At 04:35:01 UTC
`softwareupdateservicesd` returned `MobileSoftwareUpdateErrorDomain` 7,
Settings received `downloadDidFail:withError:` and the service logged
`[SUSUIDownloadFailedAlertItem] willPresentAlert`. The separate recovery
service timeout was logged as non-fatal. The phone remained on 24B156.

**Root device lookup.** The original [storage model](#native-iphone-storage-reporting)
published the Update volume and its capacity, but omitted the root
property on the block device. A regression test reproduced the empty
match using the 24B156 partition library's query. With the fix it finds
exactly one provider, including when the provider already exists.
The native guest still uses files on Android storage. Its sparse APFS
container for filesystem checks is separate from the guest files.
The fix changes no disk image, capacity setting or Android partition.

**S24 Ultra retry, 2026-12-16.** Only the iKernel binary changed in the
32-file backup. At 04:57:01 UTC the 27.3 updater resolved
`Using device path /dev/disk0 for EmbeddedDeviceTypeRoot` in 367 µs.
It then skipped the container, VM and system snapshot, ending with
`ran out of registry entries without finding a leaf media object`.
The update service reported the same error 7 during partition preparation.
The cleanup service also reported error 62 while looking for Preboot.

**APFS media scan.** On the native iPhone, iKernel now fills in the
physical store's missing `Content Hint` from its APFS type, exposes the
container's `IOPartitionScheme` superclass, and marks the childless system
snapshot as a leaf. These are the fields used by the partition walk.
The change runs as the existing registry loads. It preserves explicit
metadata and supplies no new disk nodes or mount operations.

The regression test failed on a registry generated from the 24B156
device tree before this change and passed afterward. To run with a local
registry, set `ONEIOS_TEST_V54_REGISTRY` to its absolute path when running
`cargo test --manifest-path runtime/ikernel/Cargo.toml native_apfs_partition_scan`.
The default test uses a small registry fixture.

**APFS phone verification, 2026-12-16.** The S24 Ultra booted 24B156
with the [partition metadata fix](https://github.com/akshaynexus/OneiOS/commit/8cb35f176e042fdfbbbdcf09004e61b9761f4e44).
At 05:11:07 UTC the cleanup service logged `device is APFS formatted`.
It located Preboot on `disk0s1s3` and reported the Update partition
already mounted. A manual retry of 27.3 finished fetching at 05:18:15 UTC.
At 05:18:16 UTC the update service logged `Done creating folder hierarchy
for update partition`. This verifies partition discovery in the guest.
The guest mount calls still use the existing Android directory tree.

**Directory lookup.** At 05:18:25 UTC the 24C69 verifier reported
`expected a directory` for `source/` with mode 41471 (a symlink).
Software Update wrapped error 7 in `MSU_ERR_CONTENT_HASHES` (21).
The host regression reproduced that file type. Metadata queries now
resolve the directory before a final slash inside the guest. Without
the slash, `lstat` still reports the link. Tests cover absolute and
relative targets, descriptor-relative lookups, non-directories, missing
targets, loops and the Darwin `/.nofollow/` prefix. The change leaves
mutating operations and package verification unchanged.

**Verified on the S24 Ultra, 2026-12-16.** The next manual download
finished at 05:42:54 UTC. The verifier got past `source/` and reached
`Verifying with the pre.bom`. At 05:43:33 UTC, error 3 reported
`'./.file' is missing` on the installed root and recommended a full
replacement. The previous extractor omitted this APFS entry. Fresh
extraction now retains the actual entry and the guest's mode and ownership
on Linux and Android. The host fixture checks the zero-byte file, mode
0000 and owner 0:80. This change postdates the 24C69 phone installation.
The guest also has a modified launchd cache and a prepared dyld cache. A stock
delta requires the original system files. There is no native OTA
snapshot or restore handoff to apply it to the extracted directory.

### Staged native 27.3 upgrade

The [V54 staging commands](building.md#stage-a-native-273-upgrade) take
build and archive member pins from a verified hardware profile. The
24C69 recovery kept the 24B156 image set, default
profile and hosted XNU installation unchanged. The phone builds a
separate root and APFS metadata disk, then copies the stopped guest's
`private/var` and `private/xarts` locally. The original remains the
rollback copy. Changes after selection belong to the selected root.

Before changing registration or copying the new guest into place, the
updater compares the two Data trees to their stopped originals. It checks
directory entries, file bytes, links, Unix permissions and ownership. On
Android and Linux it also checks `user.*` attributes, including guest
ownership and document IDs. The installer verifies all four OneiOS app
members against the staged runtime and checks the root again after migration.

Selection records the identities of the active and staged root and disk
directories in `.v54-exchange` under the stage lock. It syncs the filesystem
before exchange on Android and Linux. Removing the journal commits the
verified change. Normal preparation recovers an interrupted selection to the
original pair. Unrecognized identities stop recovery. Host fixtures covered
each interrupted state and refused a missing or altered app, changed file
contents and an incorrect link. Full OneOS migration still needs phone testing.

The selected device tree and SystemVersion build must agree. The V54
compositor uses fixed QuartzCore addresses only for the matching cache
UUID and original instruction words. New layouts keep the native Metal path.

**SM-S928B, 2026-12-16.** The first boot reported
`BootedOSVersion = 24C69` while all display swaps decoded as surface 0.
Selector 5 supplied 2096 bytes. The corrected iKernel decoded swap 1,
surface 2, BGRA and reported `guest ready: first frame (it has content)`
at 498517.168. The iOS log again confirmed 24C69. The original Data
stayed on the phone. Returning to the old root requires restoration of
the offloaded firmware folders. This test used the full restore firmware.

**Transfer cleanup.** A published root runs from its extracted files. The
[cleanup command](building.md#stage-a-native-273-upgrade) verifies the
selected firmware profile, installed tree and both copies of the encrypted
SystemOS transfer before removing the phone's staging copy. On this S24
Ultra the command reclaimed 2,483,027,968 bytes while iOS was running.
Available space rose from 4.95 to 7.43 GB with the 2 GiB reserve unchanged.
A second check found no duplicate. The next 24C69 boot reported 7.50 GB
available. The host source, old guest Data and rollback archive remain.
