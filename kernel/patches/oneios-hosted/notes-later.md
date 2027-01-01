# Later patch records

[Hosted XNU patches](README.md)

These are historical patch records. Check the [active series](series) for inclusion and order.

## 0118-fairplayiokit.patch + fairplay/ (2026-12-03)

The opt-in **FairPlayIOKit bridge** (docs/userland.md 4a "App Store and FairPlay"; folder README has the details).
The real kext `com.apple.driver.FairPlayIOKit` is FORCE_OUT (obfuscated computed tables); without a
service of that name fairplayd's IOKit channel had nothing to connect to, and droidvm saw its services hang
`lockdownd` and the apps behind it. The archive of `fairplay/` (`oneios-tool kernel gen fairplay`,
`kernel/build-hosted.sh` adds it to the link like keystore) stands the service back up in software — the pattern
of the software `AppleKeyStore` (`keystore/`, 0022): an `IOService` of class **`FairPlayIOKit`** with a user
client whose `externalMethod` answers selectors 0-5 as the open/init handshake, answers the **device-identity
provisioning** surface in software under the RECOVERED wire shapes of the shipped fairplayd.H2 binary
(`kernel/patches/oneios-hosted/fairplay/ABI-fairplayd.md`: `IOConnectCallStructMethod` only, 209 call sites;
21 the 552-byte in-place workhorse, 22/23 NULL-input/byref-out queries, 26 the 16-byte control op) — selector
21 scoped identity sign (the `OFS1` blob: a self-signed, per-device certificate whose root is derived from the
Data store's identity, bound to a caller scope label and optional request, mode byte 0 basic / 1 full); selector
22 device identity (the `OFP1` certificate); selector 23 hardware info (the **new** operation the
AppleMediaServices evidence demands: a 24-byte kind-tagged record, kind in 1..20, `OHW1`, OneiOS's own kind
allocation); selector 26 device type (the OneiOS code first-word, model prefix in the 16-byte frame); selectors
7 keyseed and 8 verify identity keep their OneiOS numbers (shapes fitting no recovered frame) — and logs every
other selector once per selector and process (`oneios-fairplay: selector N from NAME: 0x...`). Until 2026-12-10 an
unimplemented selector returned `0xe00002c7` "not answered by this service"; since then (owner: no refusal by
design) it is answered with the 4-byte OneiOS version/status word and no key material, and a selector-21 frame
that is not OneiOS's `[mode][scope]` shape is answered in place like selector 100's frame. **Never**
`0xE00002BD`/`kIOReturnUnsupported` on any path: a lockdownd-style wrapper treats it as reopen. The three entitled user-client spellings
(`com_apple_driver_FairPlayIOKitUserClient` served by default, `AvpFairPlayUserClient`,
`com_apple_driver_TestIOKitUserClient`) register as classes sharing the table, per identityd's entitlement list
(`ABI-identityd-lockdownd.md` §1.1-1.2), and each spelling's open is logged once.
A start self-test (RFC 4231 HMAC vector, derivations repeat and differ, blob sign/verify and tamper rejection —
identity, scoped and all twenty hardware-info kinds) starts nothing if it fails; the identity is published in
the registry (`OneiOSFairPlayDeviceId`, `OneiOSFairPlayDeviceType(Model)` etc.).

- **Recovered shapes, assignments `[U]`**: the wire shapes 21/22/23/26 are facts from the shipped binaries, but
  which operation rides each number is OneiOS's own until a staged boot's `oneios-fairplay: selector N from
  fairplayd` lines map the real per-operation numbers (7/8 keep theirs uncontradicted); the tool mirrors the
  table (`tools/oneios-tool/crates/oneios-corefp/src/selectors.rs`) and `kernel/tests/host.sh` checks the two
  agree — and enforces the never-`0xE00002BD` doctrine and the three-leaf registration.
- **Default on in this branch**: `oneios-fairplay=0` disables it. Do not publish the default in a tagged release
  before its S24 Ultra A/B boot; host.sh enforces the branch default and the explicit disable gate.
- Not a security boundary and **not the real FairPlay**: its purpose is a **working FairPlay channel** (the
  service is present, opens, and answers the software device-identity surface), not content decryption — the
  DRM key/attestation operations (content keys, playback licenses, SE attestation, any purchase bypass) need
  Apple's server-issued keys for a recognized device (no SEP here), so they are not claimed and answer the 4-byte
  version/status word with no key material, logged (refused with `0xe00002c7` until 2026-12-10); the device certificate is self-signed, not
  Apple-issued, and there is no RSA keypair (kernel `rsa.h` is pub-only); the extracted `libCoreFP.so` /
  `libAMSKit.so` / `libFPDIFor3P.so` (Apple Music Android) are the staged audit artifacts of the mapping, not
  the crypto (they name the client-side device-identity interface, not the kernel ABI).
- Host-tested: `kernel/tests/host.sh` (archive in the build list and defconfig force-loads, the call from
  `oneios_board_late_start`, the gate before allocation **and before the identity crypto**, the branch default and disable gate, the
  in-series entry, the selector constants, the self-test and the mirrored tool table), `cargo test` of the
  generator wiring and the `corefp boot` selector report, `tools/oneios-tool/tests/corefp/run.sh` (synthetic
  fairplay boot-log checks). The archive itself compiles inside a kernel build (`kernel gen fairplay`, the
  `iokit` record's flags), against the kernel headers; **not booted here**: what a staged boot must show is the
  start line, the selector map, `OneiOSFairPlayDeviceId` in the registry, and `corefp boot LOG` free of
  fairplayd's `error = 3` and the lockdownd/accountsd hang.
- **The device root, fixed 2026-12-05.** The first phone boot with the bridge (24B156, 2026-12-04 17:27Z) logged
  `device root constant fallback (the Data store's node was not in the registry)`: `storeRoot` looked only for a
  *registered* service with `oneios,role = "data"`, which found none at `oneios_board_late_start` (likely
  because the `/arm-io` nubs are not registered yet then [U]), so every phone had the same root. It now reads `oneios,volume-uuid` and `oneios,sha256` from the
  device-tree plane's `/arm-io/data-store` (`IORegistryEntry::fromPath(..., gIODTPlane)`, there from `InitIOKit`)
  first, the service lookup second. `kernel/tests/host.sh` checks the order. Not booted: the proof is the start line
  `device root derived from the Data store's identity`. (adid's Anisette **does** use this service: it opens
  FairPlayIOKit and calls selector 100, `docs/userland.md` 4c and the 2026-12-10 entry below; the earlier claim
  here that it does not was corrected on 2026-12-10.)

## 0119-gpu-open-answer-as.patch (2026-12-03, the backboardd crash-loop hotfix)

Apple's shader-graph compiler in `backboardd` (`DG::GenerateFunctionDigraph`, `E5DB::GetE5FunctionInformation`,
`DG::AddTensorLabel` in the 27.2.1 cache's shapes) opens `AGXAccelerator` with its escaped device type
`0x41476e2x`, one open type the NativeAdreno bridge never served (`native_adreno_new_user_client` answers every
type that is not `0x4149`/`0x4148`/the markers with `kIOReturnUnsupported`). The refusal was fatal: the compiler
ran on the nil connection (x0=0, x1=0x200000003, x2=0x5080001513, the base `0x41476e20` twice in the faulting
thread's registers) and took a translation fault (`esr=0x9200000f`, far page `managed=-1`, e.g. `0x1f6faebdc`,
then `0x1e2826bdc` from the re-spawn) **in the same instant as the refusal**, every life of the process
(`out/session-logs/2026-12-03-sbcrash/xnuhost.log`: refusals 61659.267 pid 63 → exit 61659.267; 61701.611 pid 246
→ exit 61701.909; re-spawns 246, 318). `runningboardd` then killed SpringBoard and the widget extensions
(Interactive resistance) and the loop restarted — the reason the phone sat in a backboardd crash loop.

What changed (`iokit/Kernel/IOUserClient.cpp`, in `is_io_service_open_extended` right after the service's
`newUserClient`): when the service is the accelerator, the open came back `kIOReturnUnsupported` with no client,
and the type is in the audited range **0x41476e20..0x41476e23** (the low nibble is that one client's
privilege/channel bits), the kernel re-enters the SAME service with the device surface that already works
(open type `0x4149`, `AGXDeviceUserClient`) and answers the caller with its result:

- `oneios-gpu-open-answer: backboardd[63] AGXAccelerator type 0x41476e23 -> answered as 0x4149 (this bridge's
  software AGX device surface, AGXDeviceUserClient)` — once per type per boot; the 0031 `oneios-gpu-open` line
  then shows the true final answer.
- `oneios-gpu-open-answer=0` restores the plain refusal.
- The answer is honest: the caller gets this boot's software AGX device surface (the same full connection the
  Metal plug-in holds), not Apple's original escaped semantics, which this bridge does not implement.

Audited against every client that died on a refusal (the whole boot log): only `0x41476e23` correlates with a
death, exactly, both times, with no other refusal nearer than seconds. All the other refusals keep their answers:
the plug-in's progress markers (their unsupported verdict is DATA — `NativeAdrenoMetalPlugin.mm` branches on it),
its text rows (0039), IOGPU's type 1 (0111's opt-in surface, tolerated with a warning), and the already-served
`0x4148`/`0x4149` never reach the hook (`*res` must be exactly unsupported with no client).

Tests: `kernel/tests/host.sh` extracts the marked table fragment out of the patch (`oneios_gpu_open_answer_types_begin/_end`)
and compiles it against `gpu/tests/test_open_answer.c` — the whole `0x4147xxxx` space walks to exactly the four
answers, both sides of the range refuse, the coarse stride over all of 32 bits answers nothing stray, and the
refusal audit of the sbcrash boot stands; the general guarded-hook check covers the new hook. Incremental build
into the display work's tree: `HOSTED_OUT=s24u-frames120-24a kernel/build-hosted.sh` (joins `sheng-vsync-grid`
and `display-ack=send` in the same `kernel.kc`).

## 0120-root-domain-grant.patch (fix-120fps-latency, 2026-12-04, the MACF audit of the user-client publishers)

Every service a guest process opens through a user client must either sit where the sandbox's verdict admits the
caller or publish `NativeSandboxGrantProcess` (0033's grant: a comma list of process names, each held to 16
characters and compared exactly against `proc_selfname`; a listed open skips `mac_iokit_check_open` both on the
service and on the user client). `docs/userland.md`, "Sandbox grants for the paravirtualized services", holds the
audit table. The gap the audit's boot proved: the root domain (`IOPMrootDomain.cpp` sets `RootDomainUserClient`
beside no grant), whose power-notification open Safari's processes lost —

    IOUC RootDomainUserClient failed MACF in process pid 803, MobileSafari
    IOUC RootDomainUserClient failed MACF in process pid 823, com.apple.Safari   (twice)

(out/session-logs/2026-12-04-owner-new/xnuhost.log 5934.833, 5941.550/555). `IORegisterForSystemPower` refused
means the browser misses every power and thermal notice the system broadcasts. 0120 sets the grant on the root
domain beside its user client class: `backboardd,SpringBoard,MobileSafari,com.apple.Safari` (names ≤ 16
characters; the render server and home screen are admitted by their profiles anyway — with the grant their opens
skip the sandbox hop — and the browser family is the one the profiles refused). Every other process and every
other service's open keeps the sandbox's verdict; the property is set before `registerService()`, so every later
open sees it (remove the property's line to revert).

Tests: `kernel/tests/host.sh` asserts the patch's grant line, its `#if XNU_HOSTED` gate, that the grant stands
beside the user client class inside the init (the function's `registerService()` follows), and the 16-character
bound on each granted name; the patch applies to the pristine xnu
feed at its pin (checked on the build host, xnu-12377.121.6 / ac9718f). The next phone boot must show no
`IOUC RootDomainUserClient failed MACF` lines. Not yet phone-booted.

## 0121-oneios-service-boot-addon.patch (sapd on an existing Data store, 2026-12-04)

The sapd seed layout is useful only to a new Data store: an older store never sees a newly built `data.seed`'s
`oneios/services.d/sapd.conf`, `oneios/enabled/sapd`, daemon, assets or inject dylibs. 0121 gives that exact layout a
narrow boot-addon namespace, without replacing the seed and without editing the sealed OS or launchd cache:

- `oneios/services.d/NAME.conf`, `oneios/enabled/NAME`, regular payload files below `oneios/sapd/`, and exactly
  `oneios/bin/oneios-init` are the only accepted service paths. Service names and payload components are checked byte
  by byte; configurations must be non-empty mode 0644, enabled markers empty mode 0644, payload mode 0644 or 0755, and
  the manager non-empty mode 0755. The tool also requires every manager slice to be a signed arm64e Mach-O and emits
  its CDHash in `OUTPUT.cdhashes`. Any other `oneios/bin` file, unknown OneiOS path, traversal, absolute path, unsafe
  mode or duplicate path is refused; the kernel repeats the path/mode/size checks for the whole sidecar before its
  first write.
- `native_gpu_addon_install` still writes only below `/private/var/ngpu`. For service files it additionally checks each
  existing directory with `VNODE_LOOKUP_NOFOLLOW`, before and after creating missing parents, so a symlink or regular
  file in an old Data store cannot redirect the write. Any service-file write failure suppresses all service mounts.
- Four independent read-only bindfs unions show `/private/var/ngpu/oneios/{services.d,enabled,bin,sapd}` over exactly
  `/private/var/oneios/{services.d,enabled,bin,sapd}`. Existing services, enabled markers and other seed binaries remain
  visible beside the addon's. The bin union is made only when the sidecar carries the manager, so a manager-less addon
  does not create an empty or duplicate bin mount; with a manager addon there is still exactly one union and the lower
  store is not overwritten. No union is made over `/System`, `/usr`, launchd, or the whole `/private/var/oneios` root,
  and `oneios-init` keeps its existing root-ownership and non-group/world-writable configuration checks. After a
  complete install, enabled markers absent from the current sidecar are pruned only from the addon-owned upper enabled
  directory; a stale marker therefore cannot re-enable sapd when another service still needs that union. A read,
  overflow or unlink failure suppresses the mounts instead.
- The mounts are **on by default when a service addon is present**. `oneios-service-addon=0` is the boot-time opt-out.
  The addon builder's `--disable-sapd` instead omits only `enabled/sapd`, leaving its payload and configuration
  available but not started. Metal (`addons/`) and camera (`camera/`) retain 0090's separate successful-file counts and
  mount decisions, so a service-only or merged addon cannot displace either.

Build and stage the migration (the second command also merges every Mach-O CDHash into owner-trust.json through the
existing trust path):

```sh
oneios-tool image sapd-patch --sapd-dir out/sapd --no-launchd --addon out/sapd-service.gpuaddon
oneios-tool phone addon out/sapd-service.gpuaddon
```

The addon command discovers `out/userland/helpers/oneios-init` by default. `--service-manager FILE` selects another
build; `--no-service-manager` is the explicit choice for a Data store that already has the manager. A missing default
is a clear error rather than an addon that can never start sapd. `--merge EXISTING.gpuaddon` keeps all non-sapd files
of an existing sidecar while replacing prior sapd entries and, when supplied, its previous manager; with
`--no-service-manager`, an existing addon manager is kept. The lower-level `oneios-tool ios addon OUT --service-tree
TREE [--metal BUNDLE] [--camera DIR] [--merge OLD]` composes the same service namespace with the existing Metal/camera
builder. No phone staging was run for this patch.

Host coverage: `oneios-ios` tests NGPUADD2 round trips, duplicate and malformed records, truncated/trailing bytes,
service names, refusal of arbitrary bin files (only `oneios/bin/oneios-init` and `oneios/bin/oneios-oslog` are
accepted), helper architecture/mode/signature validation and CDHash emission, and merge preservation; `oneios-sapd`
tests manager-less migration, helper trust, default discovery and clear refusal of a missing manager, `oslog` service
staging (`bootstrap=1`), default enablement, `--disable-sapd`, and replacement/preservation during merges. The
userland host test models both manager-less and existing-manager unions and runs their services beside the seed's.
`kernel/tests/host.sh` checks the series and hosted-patch invariants. Phone-verified on S24 Ultra (2026-12-06,
24B156): all four `oneios-service-addon:` mounts reached `stage 5, status 0`, `oneios-init` started both `sapd` and
`oneios-oslog` once `TASK_BOOTSTRAP_PORT` arrived, and Metal/camera addon mounts stayed intact.

## 0122-airfair-migration-deadline.patch (2026-12-04)

On the 24B156 upgrade from 24A446, AirTraffic's last plugin log was the start of the AirFair sync bundle load.
AirFair's Mach client uses untimed sends and receives. With `oneios-airfair-deadline=1` (default off), the
hosted kernel bounds those calls in the migration wrapper to 30 seconds per IPC phase, matching the message ID
and both sizes. A responding server completes the real operation. A stalled call returns the normal timeout.
The matcher passed host tests. On the 2026-12-04 S24 Ultra upgrade boot, the deadline was applied to
AirFair MIG 1203, AirTraffic completed in 61 seconds, and iOS completed Data migration in 479 seconds.
See [the migration note](../../../docs/migration-24b156-2026-12-04.md) for the phone evidence.

## 0123-stage-system-apps-upgrade.patch (2026-12-04)

In the 24B156 upgrade log, the read-only app view mounted successfully over `/Applications`. Apple's
System App Migrator still reported missing staged bundles for Safari, Camera, and App Store and created
demoted placeholders. It needs a writable copy on Data before launchd. With `oneios-app-stage=1`, the
kernel copies the stock apps from the OS booted in this session and publishes the tree at
`/private/var/staged_system_apps` after the copy succeeds. An interrupted copy stays in a private directory
scoped to the OS version. If Apple's destination already exists, the kernel leaves it in place.

`oneios-app-stage=2` removes the per-user and system-content LaunchServices database caches after verifying
that the stock app view mounted. On the next boot LaunchServices can register the visible bundles again.
This action changes only those caches. See [the phone workflow](../../../docs/building.md#system-apps-after-an-ios-upgrade)
for the CLI, desktop GUI, and phone verification.

The hosted 24B156 kernel compiled, linked, and prelinked. The three CLI actions passed nine stand-in
checks and the desktop GUI passed `cargo check --locked`. On the S24 Ultra, the existing 24B156 Data
store booted with mode 2, logged `registration rebuild removed 2 LaunchServices caches`, and iOS
reported successful registration for Safari, Camera, and App Store. Upgrade preparation on a
pre-upgrade Data store and launching the restored apps still need verification.

## 0124-sapd-dyld-inject.patch (sapd Mescal hook + FairPlay fast-fail stub on the addon path, 2026-12-05/06)

The storefront-signing kit (`sapd`, docs/sapd.md) runs on the phone, and on the existing-Data addon path
(`oneios-tool image sapd-patch --no-launchd --addon`) Apple's launchd compiled cache is never rewritten.
This patch adds `DYLD_INSERT_LIBRARIES` at exec time in the kernel instead, and marks the gated image
`CS_GET_TASK_ALLOW` (clearing `CS_RESTRICT`) right after its signature is validated so dyld honours the
insert for Apple's platform binaries. Signature checks are unchanged; this is a deliberate, named
relaxation for a personal guest, on the same footing as 0032/0047, scoped to the named targets.

**What the 2026-12-05 phone boot (`0d073864…`, pulled `ioslog.txt`) proved and what changed on 2026-12-06:**
1. **dyld honoured `DYLD_INSERT_LIBRARIES` 7/7** on the first boot (for `accountsd`, `amsaccountsd`,
   `jetpackassetd`, `itunescloudd`, `appstored`, `itunesstored`, `weatherd`) — `CS_GET_TASK_ALLOW` +
   `~CS_RESTRICT` worked without any AMFI dyld-policy patch.
2. **Sandbox and System Policy blocked `/private/var/oneios/sapd/lib/libhakios-mescal.dylib`** in all 7
   daemons (`Sandbox: deny(1) file-read-metadata` / `file-read-data` in 5 daemons; `System Policy: deny(1)
   file-map-executable` in `accountsd` and `itunescloudd`). Both dylibs now ride in the addon's `addons/`
   directory so 0031 union-mounts them at `/System/Library/Extensions/` (where Sandbox, System Policy, and
   AMFI trust-cache validation already allow every app and daemon to read and map executables).
3. **`fairplayd.H2` kept exit(0)-looping** while launchd held its MachService ports, causing every
   `AMSBagNetworkTask` in `AppStore`, `Weather`, `Music`, `amsaccountsd`, `itunescloudd`, `gamed`,
   `watchlistd`, and `fitcored` to hang forever in `AMSURLRequestEncoder` (`_AMSFairPlayGetDeviceType`)
   before sending a single bag request. `fairplayd.H2` now gets
   `/System/Library/Extensions/liboneios-fairplay.dylib` (`tools/sapd/fairplay_serve.c`, patterned after
   hakios's `inject_fairplay.c` serve mode): it checks in to `com.apple.fairplayd` and
   `com.apple.fairplayd.versioned` and answers every MIG call with `KERN_FAILURE` so AMS fails fast instead
   of blocking forever and launchd stops the 10 s respawn loop.
4. **In-process apps were missing**: `Weather`, `WeatherWidget`, `AppStore`, and `Music` authenticate and
   sign in-process (`Weather` logged `This is a weather process so authenticate in process`). The Mescal
   target list now matches hakios's proven store/AMS/Weather/media daemons and apps (excluding `locationd`,
   which deadlocks on `libhakios-mescal.dylib`'s constructor).

Gate: `oneios_sapd_inject_target()` checks the boot-arg kill-switch `oneios-sapd-inject` (default on,
`=0` turns the whole hook off) **before** reading any image field, then matches the executable leaf
(returning `1` for the Mescal hook or `2` for `fairplayd.H2`), then — only for a match — does a one-time,
positively-cached `vnode_lookup` of `/private/var/oneios/enabled/sapd` (0121's enabled marker). A negative
lookup is never cached, so an early exec before 0121's mount is up cannot latch the hook off for the boot.
On a store without sapd the marker is absent and the patch is inert; no S24 Ultra default changes for a
non-sapd boot.

Proof line: each gated exec logs `OneiOS sapd-inject: <leaf> gets DYLD_INSERT_LIBRARIES=/System/Library/Extensions/...`
to the kernel console (`xnuhost.log`). Host-tested (`kernel/tests/host.sh`, `oneios-sapd` unit tests) and
phone-verified on S24 Ultra (2026-12-06, 24B156): `liboneios-fairplay.dylib` stayed resident in `fairplayd.H2`,
`libhakios-mescal.dylib` signed live through `sapd` (501-byte signatures), Weather loaded forecasts, and App Store
loaded Today/catalog with zero crashes.

## 0125-disable-jobs-add.patch (2026-12-06, ported from S25 Ultra `2c07baaf`)

**Why.** `oneios-disable-jobs=` replaces 0053's disable list, whose default (the loops and the telemetry group) is about
0.6 KiB: a phone's host row cannot repeat it beside the other boot-args (1024 bytes in all), so it could not turn off
a job of its own without turning the default's back on.

**What.** `oneios-disable-jobs-add=LABEL[,LABEL...]` (512 bytes) is appended to whichever list 0053 took (the default,
0096's loops-only one, or an explicit `oneios-disable-jobs=`); `-` or an empty list takes the added labels alone; empty
names are skipped; a label that would not fit whole is left out with the rest (`oneios_jobs_list_add`). Absent or empty
(the default): nothing is added. One console line: `oneios-jobs: oneios-disable-jobs-add: N labels added to the disable
list (...)`, then 0053's usual `oneios-jobs: LABEL: disabled in disabled.plist` lines. The S25 Ultra's host row adds
mediaanalysisd (and its service), intelligenceflowd and PerfPowerServices.

**Tested:** `kernel/tests/host.sh` builds `oneios_jobs_list_add` from the patch with `tests/test_jobs_add.c` (7 cases)
and `git apply --check` applies cleanly on top of 0001-0124. **Not booted.**
## 0126: Preserve hosted mappings when pages become reusable

`oneios-reusable-keep=1` makes `MADV_FREE_REUSABLE` retain an installed mapping when an internal
page first becomes reusable, with its normal reusable attribute and ledger updates. VM can clear its own dirty
flag during deactivation, so pmap conservatively reports the page modified on disconnect. Pageout can compress
it in guest RAM and retain writes made through the existing mapping. Such pages can take more compressor
space than stock reusable pages. Until explicit reuse or unmap, a write can leave the page accounted as reusable.

When enabled, this path takes precedence over 0116's early return for `MADV_FREE_REUSABLE`.
`MADV_FREE` still uses 0116, and the kernel default `oneios-reusable-keep=0` keeps 0116's existing behavior
for both advice values. The enabled path reports `oneios-perf:   0126: reusable pages kept mapped N`.
Compare that line, refmod flushes, resident/compressed memory, and frame intervals on the same S25 Ultra
workload with the option on and off. The backport requires a phone boot and memory-pressure validation.
[Fork patch and measurements](https://github.com/DriftCore647/OneiOS-S25-Ultra/commit/2c07baaf9b9b4c6682d9db0b2d1648ab2d9b14d6)

## 0127-data-vfs-protection-ops.patch (2026-12-07, clean-room Data volume VFS content-protection ops)

**Why.** On the hosted guest, the writable APFS Data volume has no per-file hardware content-protection keys
(`MNT_CPROTECT` clear; `0022-keystore.patch` keeps protection classes in an extended attribute via
`owner-dataprotect=1`). Backup, cloud, and system daemons issue raw-encrypted opens (`FENCRYPTED` /
`CN_RAW_ENCRYPTED`), `APFSIOC_VOLUME_CLASSKB_OP` (`_IOW('J', 90, ...)` / `0x80284a5a`), and
`F_ASSERT_BG_ACCESS` / `F_RELEASE_BG_ACCESS` against files on Data, which unencrypted APFS rejects.

**What (clean-room `#if XNU_HOSTED` implementation from XNU's APSL VFS sources).**
- `oneios_data_volume_unencrypted(vnode_t vp)` in `bsd/vfs/kpi_vfs.c` (declared in `bsd/sys/vnode_internal.h`):
  returns true only when `owner-dataprotect` is active (default 1), the vnode's mount is writable APFS, and
  `MNT_CPROTECT` is clear (volumes with APFS per-file encryption or read-only volumes are untouched).
- Strips `CN_RAW_ENCRYPTED` in `VNOP_LOOKUP` (`bsd/vfs/kpi_vfs.c`, restoring after lookup so cross-mount symlinks
  retain caller flags) and skips `NS_GETRAWENCRYPTED` in `lookup_handle_rsrc_fork` (`bsd/vfs/vfs_lookup.c`).
- Clears `FENCRYPTED` (and `CN_RAW_ENCRYPTED`) in `vn_open_auth` (`bsd/vfs/vfs_vnops.c`) across
  `vn_open_auth_do_create`, `VNOP_COMPOUND_OPEN`, and `VNOP_OPEN` so `*fmodep` does not carry `FENCRYPTED` into
  subsequent `vn_read` (`IO_ENCRYPTED`) calls.
- Answers `APFSIOC_VOLUME_CLASSKB_OP` (`0x80284a5a`, verified by `_Static_assert`) in `fsctl_internal`
  (`bsd/vfs/vfs_syscalls.c`) on the unencrypted Data volume: op `5` (`WAIT_UNLOCKED`) -> `0`, op `4`
  (`WAIT_LOCKED`) or other ops -> `ENOTSUP`.
- Answers `F_ASSERT_BG_ACCESS` and `F_RELEASE_BG_ACCESS` with `0` in `sys_fcntl_nocancel`
  (`bsd/kern/kern_descrip.c`) on the unencrypted Data volume only after XNU's existing platform-binary,
  `DTYPE_VNODE`, regular-file, read-authorization, and `copyin` checks pass.

**Tested:** `git apply --check` clean on top of `0001..0126`, all five modified `bsd/` translation units
cross-compiled cleanly with arm64e kernel `clang-23`, and `kernel/tests/host.sh` passes. **Host-tested only, not
phone-booted.**

## 0128-display-relbuf-info.patch & AppleKeyStore iOS 27 selectors (2026-12-07)

**Display `relbuf_info` (opt-in `oneios-display-relbuf=1`, default `0`).** Ported from
`brunostjohn/ios-on-switch-lmao` (`SwitchRelbufInfo.h`, `NativeLegacyDisplay.cpp`, `BSD-2-Clause-Patent`, commits
`e4b1b52919` and `a7bb323b42`) to support 24B156's `IOMobileFramebufferRelbufInfo` (`SupportRelbufInfoCb`,
notification type `7`, `EnableNotifications` selector `72`, lock-free 5-word
`{swapId, time1_lo, time1_hi, time2_lo, time2_hi}` delivered via `sendAsyncResult64WithOptions(..., kIOUserNotifyOptionCanDrop)`
right after `completeCurrentSwap()`). Because OneiOS runs on arm64e with PAC, client notification-port, enable, and
close/free hooks are wired through guarded `#if XNU_HOSTED` checks in `iokit/Kernel/IOUserClient.cpp`
(`0128-display-relbuf-info.patch`, checking `hosted_display_relbuf == 1` before any dereference) rather than
cloning unsigned user-client vtables. S24 Ultra defaults stay unchanged (`oneios-display-relbuf=0`) until an A/B
phone boot compares `frame:`, `touch:`, and `thermal:` lines. Proof line when enabled:
`oneios-display: relbuf_info enabled (oneios-display-relbuf=1, SupportRelbufInfoCb=1)`.

**FairPlay selector 100 — adid's Anisette provisioning (2026-12-10, from a live S24 Ultra issue report).** A boot
where App Store and Weather browsed but Apple ID sign-in failed (`Verification Failed. An unknown error occurred.`)
logged `adid` calling FairPlayIOKit selector **100** `(in=144 out=144)`; the bridge's `0xe00002c7` made
`ADIProvisioningEnd` fail `-43004`. On boot 24A446 that bridge log line was never in the pulled ioslog (fairplayd
never reached a selector there), so this is the first client-side evidence of a high selector, and it fixes the
claim in `docs/userland.md` 4c that "adid does not use this service". The 144-byte buffer is the multiplexed FairPlay
RPC frame selector 21 stages (`[u32 handler/sub-op][u8 hdr[20]][u8 payload N][u32 payloadLen][i32 status]`), so
`OneiOSFairPlay.cpp` now answers it in place: the self-signed `OFP1` identity certificate into the payload, then the
consumed length and a success status at the tail; a smaller query (>= 4 bytes) gets the 4-byte version/status word.
Serviceable with the software identity, so it is answered rather than refused; content keys stay refused. `fetchplay`
selector 100 is published in the registry (`OneiOSFairPlayProvisioningSelector`). Host-tested (`kernel/tests/host.sh`
pins the number, the dispatch, the frame and the registry property; `cargo test -p oneios-corefp` pins the mirrored
table). **Not phone-booted**: the proof line is `oneios-fairplay: selector 100 (provisioning (adid)) from adid: 0x0`
then `ADIProvisioningEnd` without `failed`. The static ABI pass (`fairplay/ABI-fairplayd.md`) could not read it
because selectors above the four spilled immediates are obfuscator-computed.

**AppleKeyStore (`keystore/OneiOSKeyStoreSelectors.inc`, `OneiOSKeyStore.cpp`, `build_oneios_keystore.rs`).** Ported
from `brunostjohn/ios-on-switch-lmao` (`AKSSelectors.h`, `NativeKeyStoreEvents.cpp`, `BSD-2-Clause-Patent`, commit
`9f681c3358`): adds iOS 27 selectors `8` (`aks_lock_device`), `23` (`aks_get_bag_uuid`, stable per-device RFC 9562
v8 16-byte UUID derived from `/arm-io/data-store` with `kRoot` fallback), `31` (`aks_get_configuration` ->
`0xe00002f0`), `32` (`aks_lock_device_now`), `40` (`aks_generation` -> `[0]`), `100` (`aks_assert_promote`),
`102`/`103` (`aks_notify_state_set`/`_is_set` latch), `107` (`aks_se_support_in_rm_is_set` -> `[0]`), `115`
(`aks_prewarm`), and `139` (`aks_memento_get_state` -> `0xe00002f0`), plus the async wake-port send-right leak fix
(`releaseAsyncReference64(args->asyncReference)` when `rc == kIOReturnSuccess && args->asyncWakePort != MACH_PORT_NULL`).

**Tested:** `kernel/tests/host.sh` (including `keystore/tests/selectors.cpp` and `display/tests/test_relbuf_info.cpp`),
`cargo test -p oneios-kernel`, `.github/scripts/check-invariants.sh`, `git apply --check`, and arm64e kernel
`clang-23` compile checks across all modified sources. **Host-tested only, not phone-booted.**

## 0129-container-map-and-dataprotect.patch (System container mapping, MNT_CPROTECT visibility & __mac_syscall ENOTSUP diag, 2026-12-07)

Ported from `emiliauh/OneiOS@10fc36d8d9` (originally `0127` there, renumbered and rebased cleanly on top of
`0127-data-vfs-protection-ops.patch` and `0128-display-relbuf-info.patch`).

**Why.** On booted 24B156 sessions, `containermanagerd_system[105]` fails `__mac_syscall("Sandbox", ...)` (`bsd 381 errno 45`, `ENOTSUP`) and 26 daemons (including `com.apple.adid`, `com.apple.akd`, `fairplayd.H2`, `appstored`, `apsd`, `mobileactivationd`, `locationd`) hit `Sandbox: no system container path found for ID`. Tracing XNU VFS against `0004` and `0022` shows `/private/var` (user-mounted APFS Data without `-R`) lacks `MNTK_SYSTEM | MNTK_SYSTEMDATA` (`MNT_EXT_ROOT_DATA_VOL`), does not expose `MNT_CPROTECT` in userland `statfs`/`ATTR_VOL_MOUNTFLAGS` despite `0022` xattr protection-class emulation, and lacks `/private/var/tmp` on upgraded Data stores (causing `akd` SQLite temp-dir probes to hit `EPERM` on `/var/mobile/tmp/` and `ENOENT` on `/var/tmp`). Default `0034` summaries also omit the `__mac_syscall` policy string and op number on `ENOTSUP`.

**What 0129 changes (opt-in `oneios-container-fix=1`, default `0` preserves S24 Ultra behavior):**
- Marks the verified rw APFS `/private/var` mount with `vfs_setmntsystem` + `vfs_setmntsystemdata` (`MNTK_SYSTEM | MNTK_SYSTEMDATA`, exposing `MNT_EXT_ROOT_DATA_VOL` `0x1` in `f_flags_ext` and `ATTR_VOL_MOUNTEXTFLAGS`).
- Exposes `MNT_CPROTECT` via `oneios_cp_emul_visflags()` on all userland flag readbacks (`vfs_get_statfs64`, `munge_statfs` 64/32, `VFS_CTL_STATFS64` 64/32, `ATTR_VOL_MOUNTFLAGS`) when both `oneios-container-fix=1` and `owner-dataprotect != 0` hold, while leaving `mp->mnt_flag` itself clear so `apfs.kext` never attempts SEP key wrapping and `0127`'s `oneios_data_volume_unencrypted()` continues to work identically.
- Runs `oneios_container_dirs()` before `launchd` to idempotently ensure `/private/var/tmp` (`0:0 01777`), `/private/var/mobile`, `/private/var/mobile/tmp`, `/private/var/containers/{Bundle,Data,Data/System,Shared,Shared/SystemGroup,Temp}`, and `/private/var/keybags` exist without altering existing container ownership or contents.
- Adds a lasting bounded `ENOTSUP` logger (`oneios_log_mac_syscall_enotsup` in `security/mac_base.c`, gated on `error == ENOTSUP` before evaluating caller args, capped at 32 lines per boot, zero output when no `ENOTSUP` occurs, opt-out `oneios-mac-enotsup=0`) reporting `oneios-mac-syscall: <proc>[<pid>] __mac_syscall("<policy>", <call>) -> ENOTSUP (<stage>)`.

**Tested:** `kernel/tests/host.sh` (`tests/test_container_fix.c` + invariants), `.github/scripts/check-invariants.sh`, and zero-offset `git apply --check` against XNU `12377.121.6` + `0001..0128`. **Host-tested only, not phone-booted.**

## 0130-boot-line-4096.patch (a 4096-byte boot-args line, 2026-12-08)

**Why.** Apple's arm64 `boot_args` carries a 1024-byte command line. The S25 Ultra's host row already used about 1000
bytes, so its job list had no room for `com.apple.biomed` (86-99% of one CPU for a whole session in emiliauh's SM-S938
logs) and `com.apple.modelcatalogd`. The owner asked for at least four times the room.

**What it changes.** Under `XNU_HOSTED`, `BOOT_LINE_LENGTH` in `pexpert/pexpert/arm64/boot.h` is 4096. `struct
boot_args` grows to 0x1080 bytes, with `bootFlags` at 0x1070 and `memSizeActual` at 0x1078. genassym's
`BA_BOOT_FLAGS`/`BA_MEM_SIZE` (`start.s`), `PE_boot_args()`, `kern.bootargs` (a 4 KiB buffer on the sysctl's stack),
stackshot's copy and IONVRAM's size check all take the new size from the header. `static_if_init` and
`PE_parse_boot_argn` read the line up to its NUL. `pexpert/arm/pe_bootargs.c` exports `const uint32_t
oneios_boot_line_length = BOOT_LINE_LENGTH`, which nothing in the kernel reads. xnuhost (`runtime/xnuhost/src/session/board.rs`)
looks the symbol up in the collection and asks the loader for the 4096-byte layout (`BootRequest::long_boot_args`).
Without the symbol (an older kernel) it keeps the 1024-byte layout and `config::fit_old_kernel` drops labels from the
end of the last `oneios-disable-jobs-add=` list until the line fits (docs/booter.md 1). 0125's `more[512]` and 0093's
`labels[1024]` still bound that list: the S25 Ultra's list is 185 bytes, and the default list plus it is about 0.8 KiB.

**Tested:** `git apply --check` against xnu-12377.121.6's `boot.h` and `pe_bootargs.c`, which no earlier patch in
the UniXNU or hosted series touches; host tests (`runtime/host-tests.sh`: loader layouts at 608, 1024 and 4096,
`config::tests::old_kernel_line`; `kernel/tests/host.sh`). **Not built into a kernel yet, not booted.**

## 0134-ios273-launch-constraint-data.patch (iOS 27.3 / 24C69 AMFI launch constraint data, 2026-12-20)

Ported from `kernel/native-vm/gunyah/oneios/oneos-gunyah-launch-constraint-data.patch` under `#if XNU_HOSTED`.

**Why.** iOS 27.3 (`24C69`) AMFI's `mac_proc_check_launch_constraints` hook imports three new launch-constraint
accessors (`launch_constraint_data_is_exec`, `launch_constraint_data_caller_is_platform`,
`launch_constraint_data_caller_is_launchd`). Without them, the hosted `24C69` kernel collection cannot bind AMFI.

**What it changes.** Under `#if XNU_HOSTED`, extends `struct launch_constraint_data` (keeping `launch_type` at offset 0
for 24A446/24B156 compatibility), sets `IMGPF2_CALLER_PLATFORM` / `IMGPF2_CALLER_LAUNCHD` in `posix_spawn` and `execve`
(`kern_exec.c`), fills `is_exec` / `caller_is_platform` / `caller_is_launchd` in `mac_proc_check_launch_constraints`
(`security/mac_process.c`), and exports the three accessors (`bsd/kern/kern_cs.c`, `bsd/sys/codesign.h`).

**Tested:** compiled into `xnu-12377.121.6-ios-27.3-24C69-ded473287616` (`oneios-tool build kernel --profile 24C69`),
prelinked and audited against `out/kernel-inputs/24C69/kernelcache.macho` (2712 paired, 666 good stubs, 0 audit
failures), plus `kernel/tests/host.sh` (39/39) and `.github/scripts/check-invariants.sh`. **Host-tested and audited
only; not yet phone-booted.**

## 0135-hosted-halt-restart.patch (2026-12-21)

In [#459](https://github.com/akshaynexus/OneiOS/issues/459) on the Galaxy S26 Ultra, SpringBoard requested
power-off (`reboot(2)` flags `0x8`). The r58 log shows `launchd quiesce complete`, Data unmount, the verified
read-only root exception from 0132, `vfs_unmountall(system) end` and `CPU halted`. One core stayed busy in
`kernel_task` until `Halt/Restart Timed Out` 30 seconds later. The resulting panic correctly produced `exit 4`.

ARM64 prints `CPU halted` **before** calling `PEHaltRestart`. The hosted board has no `PE_halt_restart` callback.
After PM returns, the default platform expert returns -1 and `halt_all_cpus` spins with the watchdog armed.
Under `XNU_HOSTED`, 0135 calls `hosted_halt` once `handlePlatformHaltRestart` returns. This keeps the watchdog
active through driver notifications and PM quiescence. Restart sends `XH_HALT_RESTART`, and power-off (including
UPS delay, as on the default platform) sends `XH_HALT_OFF`. Panic callouts and the panic reboot fallback bypass
this branch.

**Host-tested only, not booted.** The 24B156 and 24C69 series applied to pinned XNU `ac9718fb1af6`, and
`IOPlatformExpert.cpp` compiled for arm64e with each profile's build flags. `kernel/tests/host.sh` passed all
39 tests and `.github/scripts/check-invariants.sh` passed. A local harness
exercised the patched function with mocked PM and platform calls, including a stalled driver and panic restart.
For phone validation, stage the rebuilt `kernel.kc` and `kernel.kc.hashes` with `oneios-tool phone manifest DIR --stage`.
After the final unmount, check for `reason 0, code 0` and `exit 0` on power-off. A guest restart outside a return
request should log `reason 1, code 0` and `the guest asked for a restart: starting again`.

## AppleAuthStore integration: 0136-0139 + fairplay-pager/ (2026-12-25)

Four separate hosted patches (adapted from UniXNU/AppleAuthStore@`ceacc01`, MPL-2.0 for the XNU patches, MIT for
the pager) that let unmodified Apple ID / store / iCloud / APNs daemons and ad-hoc re-signed App Store binaries
run beside OneiOS's own `sapd` and the FairPlayIOKit bridge (0118). Each ships **on by default** with a
documented off switch. **Host-tested only (`git apply --check`, `kernel/tests/host.sh`,
`.github/scripts/check-invariants.sh`); not yet phone-booted.** No tagged release before an S24 Ultra A/B boot.

## 0136-auth-store-amfi-inject.patch (2026-12-25)

Complements 0124. 0124 already injects `libhakios-mescal.dylib` / `liboneios-appleid.dylib` into its own
daemon/app list and marks those images get-task-allow so `dyld` honours the insert. 0136 adds the two pieces
0124 lacks, both additive and gated `oneios-auth-compat=` / `oneios-store-compat=` (default on):

- **`security/mac_base.c` (after 0129):** an AMFI `__mac_syscall("AMFI", call 90)` allowlist. `dyld` asks AMFI
  whether an inserted library is permitted for a platform binary; for exactly the gated,
  code-signing-identity-matched Apple daemons (the full auth + store identity set, `com.apple.cdpd`,
  `com.apple.cloudd`, `com.apple.apsd` among them) 0136 ORs the insertion-allowed policy bits (`0xbf`) into the
  reply. `CS_PLATFORM_BINARY` and the signature are untouched. Both boot-arg kill-switches are read **first**, so
  the code-signature blob (`csproc_get_blob`) is never fetched or dereferenced when both are off (CLAUDE.md guard
  rule).
- **`bsd/kern/kern_exec.c` (after 0124):** adds
  `DYLD_INSERT_LIBRARIES=/System/Library/Extensions/liboneios-appleid.dylib` for the auth/store/cdpd/cloudd/apsd
  daemon leaf names 0124's lists omit (`cdpd`, `cloudd`, `apsd`, `identityservicesd`, `fileproviderd`,
  `installd`, `passd`, `nehelper`, `Passwords`, the setup-flow apps, ...), reusing 0124's `oneios_exec_leaf()`
  and `ONEIOS_APPLEID_INJECT_ENV`, and upgrades 0124's `mobileactivationd` injection to colon-join
  `liboneios-activation.dylib:liboneios-appleid.dylib` when `oneios-auth-compat` is on so the sign-in/activation
  compat hooks load without duplicating `DYLD_INSERT_LIBRARIES`. The leaf set is disjoint from 0124's, so no
  daemon gets two `DYLD_INSERT_LIBRARIES` entries. The gate is evaluated before any `imgp` field is read.

Allowlists OneiOS's **split** dylibs (`liboneios-appleid.dylib`), never AppleAuthStore's combined
`libunixnu_apple_auth_store.dylib`.

## 0137-csops-entitlements-teamid.patch (2026-12-25)

Serves `CS_OPS_ENTITLEMENTS_BLOB` and `CS_OPS_TEAMID` from the validated embedded XML entitlements
(`bsd/kern/kern_proc.c`) when AMFI does not populate `csb_os_entitlements` / `cd_teamid` on ad-hoc re-signed
user application bundles. Entirely additive under `#if XNU_HOSTED`: stock (non-hosted) `csops` behaviour is
byte-for-byte unchanged, and `CS_PLATFORM_BINARY` is never overridden. The team id is taken from
`com.apple.developer.team-identifier`, else the prefix of `application-identifier` before the first `.`. Every
embedded-blob dereference is guarded by an explicit NULL / length check before the pointer is read (the
entitlements length is validated against the `CS_GenericBlob` header, the XML scan is bounded by `end`).

## 0138-fairplay-pager.patch + fairplay-pager/ (2026-12-25)

The in-kernel FairPlay pager driver (`kernel/patches/oneios-hosted/fairplay-pager/`, vendored MIT from
AppleAuthStore `kernel-pager/FairPlayPager.c` + `FairPlayPagerCore.h`, renamed `unixnu`->`oneios`). It hooks
`text_crypter_create` so `apple_protect_pager` transparently decrypts registered `cryptid=1` pages per page on
page-in, letting unmodified App Store binaries execute from RAM while the on-disk ciphertext,
`LC_ENCRYPTION_INFO_64.cryptid=1`, signature and entitlements stay intact. Keys are registered by root through
`/dev/oneios_fp` ioctls (`ONEIOS_FP_IOC_{REGISTER,UNREGISTER,FLUSH_ALL,GET_STATS}`, `copyin` outside the rwlock,
work keys wiped); read-only counters are at `sysctl kern.oneios_fp_stats`. The hot path is lock-free, 0-alloc,
0-printf, pure-integer AES-128 + MD5 + AES-128-CBC.

**On by default** in this branch: `oneios-fp-pager` defaults to 1 and installs the `text_crypter_create` hook;
`oneios-fp-pager=0` disables the hook (the control device and sysctl stay available either way). As with 0118
the strong `oneios_fairplay_pager_init()` lives in the compiled `fairplay-pager/` archive; 0138 adds only the
weak stub and the `oneios_board_late_start` call, so the kernel links and runs the hook before the first user
process whether or not the archive is included. The gate and all device/ioctl privilege checks run inside the
archive, before any registry or crypto work. Orchestrator build wiring (archive compile/link, outside
`kernel/patches/oneios-hosted/`) is listed in `docs/research/stream-D-notes.md`.

## 0139-vm-apple-protect-decrypt-err.patch (2026-12-25)

Pairs with 0138. On a FairPlay pager decrypt failure, `osfmk/vm/vm_apple_protect.c` honors `KERN_MEMORY_ERROR`
as a fatal fault (clean SIGBUS) instead of the stock `KERN_ABORTED`, which XNU retries forever -- an unkillable
spin on a `cryptid=1` page that cannot be decrypted. Guarded by `#if XNU_HOSTED`; any other failure keeps the
stock `KERN_ABORTED`, and stock (non-hosted) behaviour is unchanged.
