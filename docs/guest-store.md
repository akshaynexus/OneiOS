# App Store and FairPlay records

[iOS userland](userland.md)

## 4a. App Store and FairPlay (the FairPlayIOKit bridge, `--patch-fairplay`)

What the App Store/FairPlay chain needs on this device, what is already there, and what the FairPlay
kit of 2026-12-03 does and does not change. Acceptance proxy (docs/plan.md): "one App Store app
installed from an IPA runs".

**Already there.** `fairplayd.H2` runs since 2026-11-23 (the owner: "App Store apps need it"; it left daemon
policy group hardware's list in the same change, 95889eee, and today has no group entry: its LaunchDaemon job
carries no `Disabled` key, so absent from disabled.plist it runs by its own state — daemons.toml, the
hardware-group note) [F, section 4]. It does NOT stay up: the pulled iOS log of 2026-12-04 shows launchd
spawning it 132 times, each `exited due to exit(0)` 0.2-1 s (one 10.8 s) after its containermanagerd lookup
(class 12, `container_system_path_for_identifier: success`), and it never opens the bridge — no
`oneios-fairplay: selector N from NAME` line in that boot. The KeepAlive respawn loop is the droidvm
no-kext shape with the bridge already running; chasing fairplayd.H2's exit guard is the next fairplay step
[kind note: the December session xnuhost.log files carry no guest syslog, which is how a check of them
(2026-12-04) wrongly concluded it never spawns — the pulled `phone pull-log` log is the evidence]. The
kernel's enabling list keeps the group's older jobs on for a Data store from an older seed (hosted 0092) —
on this store it is currently a no-op with a harmless outcome: launchd rewrites disabled.plist keeping only
entries that differ from the job's own state, so the 120 enable-list keys are gone (`oneios-jobs: 0 of 120
labels enabled in disabled.plist, 120 not disabled there (0092)`, 2026-12-04) and the list's jobs whose
cache entry has no `Disabled` key run anyway; none of the list's labels has `Disabled = true` in the 24A446
cache (checked 2026-12-04). The session of 2026-11-23 18:24
(`out/session-logs/2026-11-23-mac-s1824/`, before any bridge) shows it alive but restarting: 22 distinct
fairplayd.H2 PIDs in ~7 guest minutes, each re-unnesting the same `0x1e8a00000->0x1eaa00000` DYLD shared
region, at 17-18 % CPU in the busiest 10 s window — the same loop. **The bridge has now booted once on the
phone** (2026-12-04, the main1722 session's staged kernel): `oneios-fairplay: FairPlayIOKit started in
software (device root constant fallback (the Data store's node was not in the registry))` — the fallback
root, so per-phone identity keyed to the store is NOT in effect on this boot [F]. fairplayd drove none of
its selectors yet, so the selector map stays provisional (kernel/patches/oneios-hosted/fairplay/README.md
"The first staged boot").

**The blocker this kit fixes (its IOKit channel, not a Foundation library).** The kernel collection
carries **no FairPlayIOKit kext** — `com.apple.driver.FairPlayIOKit` is `FORCE_OUT` (obfuscated calls
through computed tables; kernel/prelink/README.md "Which kexts") [F]. fairplayd looks the service up
through IOKit and found nothing, and droidvm saw its services hang `lockdownd` and `accountsd` — the
apps behind them — without it (2026-11-23 handoff; the same shape here [U]).
`oneios-disable-jobs=` with 0053's three labels and `com.apple.fairplayd.H2` remains the off-switch
for a boot. It was never about Apple Music's `libCoreFP.so`: that library is Apple Music Android's
CoreFoundation port — an ARM64 **Android ELF** (BIND_NOW+SYMBOLIC) importing only 31 bionic `@LIBC`
functions and exporting `JNI_OnLoad` (`oneios-tool corefp deps`, reading the real file) [F] — which
iOS's dyld cannot load (Mach-O) and which contains no FairPlay key code.

**The kit (2026-12-03).** A hosted **FairPlayIOKit bridge** in the kernel, in the exact shape of the
software `AppleKeyStore` (keystore/, 0022). Its purpose is a **working FairPlay channel** on this boot:
fairplayd and the daemons behind it find the service, open it, and carry the software device-identity surface —
no content decryption, no playback licenses, no purchase bypass (those stay refused; "Honest limits"
below):

- `kernel/patches/oneios-hosted/fairplay/OneiOSFairPlay.cpp` + series **0118**: an `IOService` of
  class **`FairPlayIOKit`** (with the `CFBundleIdentifier` property `com.apple.driver.FairPlayIOKit`)
  in the exact shape of the software `AppleKeyStore` (keystore/0022). Its user client answers selectors
  0-5 as the open handshake and then the **device-identity provisioning** surface in software, under the
  RECOVERED wire shapes of the shipped fairplayd.H2 binary (ABI-fairplayd.md: `IOConnectCallStructMethod`
  only, 209 call sites; selectors 21/22/23/26 spilled as immediates) — the shapes are facts, the semantic
  assignment of our operations onto them is ours `[U]` until a staged boot maps the real per-operation
  numbers:
  - selector **21** (the recovered 552-byte in-place workhorse) scoped identity sign: a self-signed,
    per-device identity bound to a caller scope label — device root derived from the Data store's identity,
    so stable across boots and per phone; the `OFS1` blob is written at the frame's head, length by
    reference (published in the registry as `OneiOSFairPlayDeviceId`/`OneiOSFairPlaySelfSigned`);
  - selector **22** (recovered NULL-input/byref-out query) device identity: the self-signed `OFP1`
    certificate, 104 bytes;
  - selector **23** (recovered NULL-input/byref-out query) hardware info: the **NEW** operation the
    AppleMediaServices evidence demands — `AMSFairPlayGetHardwareInfo` copies a 24-byte kind-tagged struct,
    kind in 1..20, and the global FairPlay context refuses to initialize without it. The 24-byte `OHW1`
    record answers with **OneiOS's own kind allocation** (never an Apple number no evidence names);
  - selector **26** (recovered 16-byte in-place control op) device type: the OneiOS device-type code as the
    first word (first-word compatible with the bare-`uint32` `AMSFairPlayGetDeviceType` consumer), model
    prefix when a full frame is offered — OneiOS's own enum, never an Apple type code
    (`OneiOSFairPlayDeviceType(Model)` in the registry);
  - selectors **7** keyseed and **8** verify identity: the OneiOS numbers are kept [U] — their shapes (a
    32-byte per-device per-label key out; a whole presented blob in for verification) fit none of the
    recovered frames and no recovered immediate contradicts the small numbers;
  - every other selector: the 4-byte OneiOS version/status word and no key material, logged once per selector and
    process (since 2026-12-10; `0xe00002c7` "not answered by this service" before that),
    process (`oneios-fairplay: selector N from NAME: 0x...`) so the channel completes instead of
    hanging and the boot log maps what remains (the first table's provisional 6/9/10 are retired there —
    the bridge never booted, so no client ever used them). **Never `0xE00002BD`** on any path: a
    lockdownd-style struct-method wrapper treats it as reopen (ABI-identityd-lockdownd.md §2.1), so shape
    mismatches answer `kIOReturnBadArgument`/`kIOReturnNoSpace` and the happy-path handshake (0-5)
    succeeds unconditionally. A start self-test (RFC 4231 HMAC vector, derivation
    determinism, blob sign/verify, tamper rejection — identity blob, scoped blob and all twenty
    hardware-info kinds) starts nothing if it fails. All **three entitled user-client spellings** register
    as classes sharing the table (`com_apple_driver_FairPlayIOKitUserClient` served by default,
    `AvpFairPlayUserClient`, `com_apple_driver_TestIOKitUserClient` — identityd is entitled to all three
    and forks on `kern.hv_vmm_present` toward the AVP spelling; which one a client drove is logged once per
    spelling). Where the scoped-sign shape comes from: Apple's own Android client produces its FairPlay
    device identity in software with **no Secure Enclave and no platform keychain** — a self-contained
    local FPDI library self-signs device-local material with a bag-configured session, and the result
    rides Apple requests as `X-Apple-FPDISignature` (kernel/patches/oneios-hosted/fairplay/README.md "What
    Apple Music does on Android", from the 7.1.0-beta bundle);
- `oneios-tool kernel gen fairplay` (the archive, force-loaded like keystore), wired into
  `kernel/build-hosted.sh`; **on by default in this branch — `oneios-fairplay=0` disables it** (do not publish
  the default before its S24 Ultra A/B boot; `kernel/tests/host.sh` enforces the default, the disable gate,
  and that the gate precedes the identity crypto).
- **Honest limits — a working channel, not content decryption.** This is not a security boundary and not the
  real FairPlay. The goal is that fairplayd and the daemons behind it find `FairPlayIOKit`, open it, and carry
  the software device-identity surface (device identity, keyseed, verify, device type) — the channel works
  instead of hanging or restart-looping. **No content decryption, no playback-license emulation, no App Store
  purchase bypass**: the DRM key/attestation operations (content keys, playback licenses, the SEP/attestation)
  need Apple's server-issued keys for a recognized device — per-device key material sealed in a Secure Enclave
  this phone has no path to — so they are not claimed and answer the 4-byte version/status word with no key material,
  logged (`0xe00002c7` until 2026-12-10). The device certificate
  is self-signed, not Apple-issued, and there is no RSA keypair (kernel `rsa.h` is pub-only).

**Chain state on the store of 2026-12-04 (the owner's live Data store, image 27.2.1 24B156).** What runs
(pulled iOS log, that day's boot): appstored, itunesstored, amsaccountsd, accountsd, fairplaydeviceidentityd,
the App Store app itself; the bridge starts. What still breaks the store browse, each with its log line:

1. **fairplayd.H2's exit(0) loop** (above) — its device-identity provider is never resident; the next step
   is fairplayd-binary-level (the exit guard after the class-12 container lookup), not a policy or bridge
   change: the bridge is up and unanswered.
2. **The store has no OneiOS userland stage**: `OneiOS launch policy: no /private/var/oneios/bin/oneios-init
   in this seed: no service manager` — the owner's daily store predates the stage. `image sapd-patch --addon
   OUT.gpuaddon` can now add sapd's service files without replacing that store (hosted 0121, host-tested; see
   docs/sapd.md). The addon also carries a signed `oneios-init` by default, with a fourth read-only union for
   `/private/var/oneios/bin`; the phone boot must prove the manager and sapd together.
3. **No storefront**: the iTunesStore account is `username = local, storefront = (null)` and AMS refuses the
   chain — `AMSBagActiveAccountProvider ... The local account doesn't have a storefront` (itunescloudd),
   `AMSErrorDomain Code=7 "Account Not Found"` (fitcored/Fitness), `AMSErrorDomain Code=2` GUID-parameter
   failures on every AMS request encode. Even with sapd signing, a local account carries no storefront; the
   bag chain may answer once sapd is in, or the account must be seeded — unresolved by evidence here.
4. storekitd and sapd never appear in the log (sapd: item 2; storekitd: job state not examined).

**S24 Ultra follow-up (2026-12-05).** The 24B156 test boot with kernel collection `29a98642a4d0`
mounted all four OneiOS service directories, including the manager, and the guest CPU log recorded
`sapd-ios` running. FairPlayIOKit derived its device root from the existing Data store. The App Store
still showed loading, and `fairplayd.H2` kept exiting with status 0.

The App Store canceled JetEngine prewarm about 200 ms after sending it. `jetpackassetd` had received
the call and opened its SQLite cache about 105 seconds later. Its cache schema was already valid. A
separate App Store HTTPS request received HTTP 200. The GUID warnings came from the request encoder
running before it had a bag. The log shows no completed prewarm or end-to-end storefront session.

The local `sapd` startup code initialized a separate service object for warm-up and discarded its
signer. The listener now shares that state and reuses a successful warm-up on the first request.
The host build and tests passed. App Store browsing and Apple Music remain unverified on the phone.

**How the tooling installs it.** Local materials only, on by default in this branch with explicit opt-outs:

- kernel: build with the fairplay archive (series 0118; or the standalone kernel build that
  `image fairplay-patch --kernel` verifies).
- `oneios-tool build image --patch-fairplay` (make-image) and `oneios-tool image fairplay-patch SET`
  (an **already-built** set, in place): verify the local materials, inject
  `overlay/userland/corefp` (the overlay files the runtime hands to the guest —
  docs/image-format.md section 6) and the seed tree's `/private/var/oneios/corefp`, and with
  `--kernel /path/kernel.kc` verify + stage the fairplay kernel beside the set and print the phone
  swap commands (the repo's documented kernel-swap step; the old kernel's sha256 is kept in
  `phone sums`). Not a release payload; no S24 Ultra default changes.
- `oneios-tool corefp boot LOG` is the acceptance proxy between boots: from a text log of a staged
  boot (`phone log --save FILE`, a pulled ioslog.txt) it counts the chain — fairplayd spawn lines,
  fairplayd `error = 3`, `Hang detected` on lockdownd/accountsd, `AMSErrorDomain` (Code=205: no
  storefront/network), itunescloudd and amsengagementd — and it reports the bridge's own
  `oneios-fairplay: selector N from NAME: 0x...` lines as the **selector map** (the software
  surface's names when it is one of ours, else "not answered"). What a staged boot must show for the
  bridge: `oneios-fairplay: FairPlayIOKit started in software: ...`, then the selector lines (which of
  the recovered surface's selectors 21/22/23/26 + 7/8 fairplayd reaches and what else it asks), and the report free
  of fairplayd's `error = 3` and the lockdownd/accountsd hang.
- Everything above is host-tested (2026-12-03: `cargo test`, `kernel/tests/host.sh` incl. the 0118
  invariants for the selectors, self-test and mirrored table, `tools/oneios-tool/tests/corefp/run.sh`,
  on the real cores from Apple Music 7.1.0-beta (`inputs/corefp`, git-ignored) and a fake already-built
  set, plus a synthetic fairplay boot-log check); the kernel archive itself compiles inside a kernel build
  (`kernel gen fairplay`, the
  `iokit` record's flags) and **nothing is booted on a phone yet** [F]. The .so stays in git-ignored
  `inputs/`/`out/`; only the tooling and these docs are in git.

### 4b. The storefront-signing kit (`sapd`, `--patch-sapd`)

Administered **beside** the FairPlayIOKit bridge above: the kernel bridge keeps fairplayd's IOKit channel
complete, and `sapd` (docs/sapd.md) makes the `X-Apple-ActionSignature` the App Store / Weather chain's
requests must carry, by running Apple's x86-64 CoreFP under Unicorn **on the phone**. On the boot it
listens on `127.0.0.1:8099` (loopback only) and answers `POST /sign`, so storefront / catalog / Today /
Weather browse as content **without an Apple ID**. It is a OneiOS-native port (Rust, `tools/sapd`, built
by `scripts/sapd/build.sh` into `out/sapd`) of ipatool v2.7.0's SAP engine; hakios's `inject_mescal.m` /
`inject_store.c` (built from a pinned hakios commit) hook the AMS Mescal classes in the store/AMS
daemons and delegate signing to sapd, falling back to the phone's own path when sapd is absent. In a native iKernel
session `mescal_client` (`runtime/ikernel/src/proc.rs`) picks the programs by their exact path. `accountsd` is one of
them because App Store sign-in is signed inside it (`auth.itunes.apple.com/auth/v1/native`); iOS 27.3 (`24C69`) has it
at `Accounts.framework/accountsd`, without `Support/`, so runtime 0.1.120 left it out and the request went unsigned
(`Failed to add Mescal headers`, `AMSErrorDomain` 12).

- `oneios-tool build image ... --patch-sapd out/sapd`
  stages it from local materials: a `oneios-init` service
  (`oneios/services.d/sapd.conf` + `enabled/sapd`) under `/private/var/oneios` starts `sapd-ios` at boot;
  the binary, the four Apple files (under `sapd-home`, read-only) and the dylibs land in the seed tree /
  overlay. These builds leave the launchd cache intact. The separate `image sapd-patch --os-root DIR`
  command can update the daemon environment in a writable OS tree.
- **Boundary (docs/sapd.md): sapd signs; it does not decrypt or bypass.** The signature has no Secure
  Enclave and no Apple-issued per-device key; Apple's servers decide what it may buy. Content/install/
  streaming stay server-gated. This is the design, not a secret.
- Host-tested (2026-12-03): the Rust unit tests, the four pinned assets fetched + SHA-256 verified, and a
  **real signature against Apple's servers** (`scripts/sapd/host-test.sh`) — a 501-byte
  `X-Apple-ActionSignature`. The iOS cross-link and the inject dylib need the SDK/ld64/ldid (docs/sapd.md
  "The build"); nothing is booted on a phone yet [F]. Nothing of Apple's is committed (out/ is
  git-ignored).

### 4c. The device identity (`identity-*`, `oneios-tool phone identity`; 2026-12-05)

**Why: App Store and Weather stuck at "loading" (iOS's log of the 24B156 session of 2026-12-04 17:27Z-18:45Z,
`oneios-tool phone pull-log`).** Every `AMSBagNetworkTask` (bag.itunes.apple.com; Weather, AppStore, WeatherWidget,
gamed) encodes its request (`Skipping GUID ... bag was not provided`) and never sends it, and Weather's JWT path stops
at `[com.apple.weather:AuthService] About to request a signature`: both wait for Anisette (akd's one-time-password
headers), and Anisette provisioning never completes. The chain, with the lines:

| Step | iOS's log | Whose |
|---|---|---|
| adid has no provisioning file yet | `adid[228] Error A6: <private>` / `A7: 2` (ENOENT) / `A4: -45052` (275 times) | expected before the first provisioning |
| so akd provisions | `akd[169] ADIGetIDMSRouting failed! Error: -45059` (170), `Kicking off Anisette provisioning....` (85) | expected |
| Apple's server answers the start | `Start provisioning response code: 200`, `ADIProvisioningStart succeeded!` (56) | Apple: accepted |
| the device-local end fails, every time | `ADIProvisioningEnd failed. Error: -43004` (56 of 56; the HTTP answer before it was 200 each time), `Provisioning failed. No Anisette for you today!` (AKAnisetteError -8004) | **ours** (the device side; the exact check behind -43004 is inside CoreADI, unmapped [U]) |
| each waiting client starts it again | 85 provisionings from 17:28 to 18:40, up to 13 a minute | akd's own retry, made a storm by the failure above |
| Apple rate-limits the storm | `Start provisioning response code: 503`, `No response body for start provisioning request!` (29, from 17:30:45) | Apple's server decision, a consequence |

What adid reads while provisioning (its MobileGestalt lookups at `A26` / `A27 - 1`): `UniqueChipID`
(`re6Zb+zwFKJNlkQTUeT+/w`), `UniqueDeviceID` (`nFRqKto/RuQAV1P+0/qkBA`) with `missing value for property udid-version`
(also MobileGestaltHelper, 23 times), and `SerialNumber` (`VasUgeSzVyHdB27g2XpN0g`). The guest tree had none of an
iPhone's identity: no root `serial-number` or `mlb-serial-number` (24A446 DeviceTree.v54ap fills both from syscfg),
no `/product udid-version` (V54's is 2), no `/baseband device-imei`; `/chosen unique-chip-id` was a random 48-bit
value. Two more things of ours are in the same log and are **not** fixed by this section:
- **System containers are not mapped into the sandbox**: the kernel logs `Sandbox: no system container path found for
  ID "com.apple.adid"` (also `com.apple.akd`, `com.apple.appstored`, `com.apple.itunesstored`, `com.apple.apsd`,
  `com.apple.mobileactivationd`, locationd every 4 min: 51 lines, 26 IDs), adid then logs `Error A14: 2` right after its
  own `container_system_path_for_identifier`, and akd's sqlite finds no usable temporary folder (`Attempted temporary
  directory at path '/var/mobile/tmp/' with stat() errno 0 and access errno 1`, then `/var/tmp`, `/usr/tmp` (errno 2)):
  akd's own `akd` profile has no container `tmp`, and the others are denied. Sandbox.kext gets those paths from
  containermanagerd's `container_map` syscalls (its strings: `syscall_container_map when setting a container mapping`);
  why the mapping is missing remains open. On the 2026-12-05 24B156 S24 Ultra boot, the kernel loaded the Sandbox
  policy and later logged `oneios-errno: containermanagerd_system[105] bsd 381 errno 45 count 64` and
  `oneios-errno: containermanagerd_system[105] bsd 170 errno 34 count 64`. XNU's MAC authorization check and policy
  handler can each return the caller's errno. The logged `ENOTSUP` lacks the policy and selector needed to identify
  a mapping call. The code-signing blob and identity queries use `ERANGE` to report a short buffer, so the count
  alone gives no evidence that an entitlement was denied. The same boot logged SQLite's data protection fallback,
  which does not explain the missing mappings on its own. For the next boot, add
  `oneios-sysfail=containermanagerd_system,akd,adid` to `boot-args-add`. Hosted 0034 logs
  `oneios-errno: NAME[pid] __mac_syscall("POLICY", CALL) errno E` and
  `oneios-errno: NAME[pid] csops_audittoken(ops OP, size BYTES) errno E`. A successful provisioning run should
  reach `ADIProvisioningEnd` without a failure, and the log should be clear of
  `Sandbox: no system container path found for ID "com.apple.akd"` after akd starts [U].
- **FairPlay's device root was the constant fallback** (`oneios-fairplay: FairPlayIOKit started in software (device
  root constant fallback (the Data store's node was not in the registry))`): fixed in hosted 0118's archive
  (kernel/patches/oneios-hosted/fairplay/README.md, "The per-device identity"). adid **does** use this service:
  it opens FairPlayIOKit and calls selector **100** (`in=144 out=144`), and in a boot where the bridge answered
  `0xe00002c7` the Anisette provisioning ended `-43004`. Since 2026-12-10 the bridge answers selector 100 with
  the software device-identity certificate in the frame's payload (the same multiplexed RPC shape selector 21
  stages), so provisioning can complete; the honest boundary (no content key, no SEP) is unchanged. What a
  staged boot must show: `oneios-fairplay: selector 100 (provisioning (adid))` from `adid`, a `0x0` result, then
  `ADIProvisioningEnd` without `failed`. Not yet phone-booted.
- **What the 2026-12-10 S25 Ultra boot (v0.1.72, 24B156, with the Apple ID shim's ABI fix) showed.** The shim's
  hooks now install on 24B156 (no `Unexpected ABI` line), and `akd` reached `ADIProvisioningStart succeeded!`
  with Apple's `Start provisioning response code: 200`. `adid` logged the same lines as the 2026-12-06 boots:
  `Error A14: 2` (right after its own `container_system_path_for_identifier`), `Error A9: 0`,
  `Error A4`/`A5`/`A25: 4294922244` (`-45052`), then `A26`, `A27 - 1`, `A28`, `A30`, `A30 - 0`, `A33` between the
  start and the end. `akd` still ended `ADIProvisioningEnd failed. Error: -43004` with `AKAnisetteError Code=-8004`
  and `AKUnderlyingADIErrors Code=-43004`. `fairplayd.H2` still got `selector 21 -> 0xe00002c7` in that boot (the
  bridge refused it until 2026-12-10; since then such a frame is answered in place) and exited after
  about 257 ms, which is shorter than any exit recorded with the bridge present (2.7 to 5.5 s); the fast-fail stub
  of `tools/sapd/fairplay_serve.c` then serves `com.apple.fairplayd*` with `KERN_FAILURE`. The kernel line
  `Failed to handle the new encryption key. Error 0xe00002d8` is Apple's stock XNU (`bsd/kern/sys_generic.c`, the
  `kern.coredump_encryption_key` sysctl answering `kIOReturnNotReady` because no polled corefile is open): it is in
  every earlier boot log of this tree, nothing of OneiOS is on that path, and it has nothing to do with FairPlay or
  ADI. Three things follow for the next boot: **no log in this repository contains a selector-100 line**, so the
  pulled ioslog must be searched for `oneios-fairplay: selector 100 (provisioning (adid)) from adid (in=144
  out=144): 0x0` before the v0.1.72 answer can be called exercised; the repo's own next steps if `-43004` stays are
  the system-container mapping (hosted 0129, opt-in `oneios-container-fix=1`, default `0`, host-tested only) and
  `oneios-sysfail=containermanagerd_system,akd,adid`; and `AKAnisetteError Code=-8007` is not explained anywhere in
  this repository (it appears only in boot logs, after an `-8004`/`-43004` pair). `A5`, `A9`, `A25`, `A28`, `A30` and
  `A33` are likewise undocumented; only `A4`, `A6`, `A7`, `A14` and `A26`/`A27` are.
  The pulled logs of that boot (`xnuhost-24B156-v0.1.72.log`, `oneios-v0.1.72-24B156-errors-bundle.txt`, S25 Ultra
  SM-S938B, `boot-args-add: oneios-audio-curve=0 oneios-container-fix=1`, `identity-udid-version=2`) add three
  facts. **adid never opened the FairPlay user client**: the bridge logged `user client opened ... from
  fairplayd.H2`, from `fairplaydeviceidentityd` and from `lskdd` only, and no selector-100 line exists, so the
  v0.1.72 answer was not exercised in that boot at all. **The system-container mapping was already on**
  (`oneios-container-fix=1`), so `-43004` is not explained by it. **The shim's hooks installed**: no
  `Unexpected ABI` line in the xnuhost log, and `akd` got as far as Apple's 200.

**The profile.** Like a Hackintosh's SMBIOS: keys of the session config (`STAGE/config/xnuhost.conf`, docs/booter.md),
each unset by default (then the tree is byte for byte the one of before, and so is MobileGestalt's cache identity),
checked by one rule for xnuhost and oneios-tool (`runtime/switches/src/identity.rs`):

| Key | Rule | Where the guest gets it | Who reads it there |
|---|---|---|---|
| `identity-serial=` | 8-20 of A-Z 0-9 (the iPhone's is 10 since 2021) | root `serial-number`, NUL-padded to 32 bytes (Apple's `syscfg/SrNm/0x20`) | XNU's `IOPlatformExpertDevice::configureDefaults` -> `IOPlatformSerialNumber` -> MobileGestalt `SerialNumber` (adid, Settings > About) |
| `identity-mlb=` | 12-20 of A-Z 0-9 (17 on an iPhone) | root `mlb-serial-number`, 32 bytes | libMobileGestalt names `mlb-serial-number` (MLBSerialNumber) |
| `identity-imei=` | 15 digits, valid Luhn check digit | `/baseband device-imei`, the digits NUL-padded to 32 bytes; the node has nothing else (no compatible: no driver matches) | libMobileGestalt names `IODeviceTree:/baseband` and `device-imei` beside `InternationalMobileEquipmentIdentity` (its strings in 24B156's shared cache); whether it answers the IMEI from there or only from CommCenter is [U] |
| `identity-model=` | 6-15 of A-Z 0-9 `/`, starts `M`, ends `/A`, one slash (e.g. `MXYZ3HN/A`) | root `model-number`, NUL-padded to 32 bytes | MobileGestalt `ModelNumber` and the region of `RegionInfo` (the two letters before `/A`); Settings > General > About "Model Number" |
| `identity-ecid=` | hex, not 0 | `/chosen unique-chip-id` instead of the one kept with the Data store (`DATA/unique-chip-id`, which stays) | MobileGestalt `UniqueChipID` (adid), the UDID; the guest's MAC addresses follow it |
| `identity-udid-version=` | `2` (or `off`) | `/product udid-version` | MobileGestalt `UniqueDeviceID` = `00008150-<ECID in 16 hex>` (adid; the `missing value for property udid-version` line goes away) |
| `identity-production-fuses=` | `auto\|0\|1` (default `auto`; legacy `yes\|true\|on\|no\|false\|off` also accepted) | `/chosen` sets all five fuse keys (`certificate-production-status`, `effective-production-status-ap`, `certificate-security-mode`, `effective-security-mode-ap`, `effective-security-mode-sep`) to `1`, and root gets 32-byte NUL-padded `region-info` (`LL/A`) and `regulatory-model-number` (public model code, e.g. `A3257` for `iPhone18,2`, no personal serial/IMEI) | Guarded production-fused identity for Apple ID / App Store daemons (`docs/sapd.md`): `auto` enables production fuses **only** when all four safety gates pass — `sheng-gpu-addon=0` is not set, `oneios-appleid-compat=0` is not set, the kernel supports hosted 0124 (`oneios-appleid-compat`), and the loaded boot addon carries a non-empty `addons/liboneios-activation.dylib` — otherwise it stays dev-fused (`0`) so `mobileactivationd` hactivates natively and never traps `Setup.app` in `"Unable to Activate"` (issue #109). `0` forces dev fuses; `1` forces production fuses (with a `WARNING` log when any gate is unmet). Proof (`xnuhost.log`): `identity: production-fuses=<auto\|0\|1> -> <0\|1> (<reason>)` |

Each value is `off` or unset for "as before". The whole tree changes MobileGestalt's cache identity (`/chosen
oneios-identity`, hosted 0084 drops the cache once); `/baseband` is hashed only when present. A serial, MLB or model
is **never a real device's in this repo**: `phone identity generate` makes them at random on the owner's machine
(digits and consonants; the model is `M` + four + a region + `/A`, a real-looking but made-up part number), the IMEI
is the owner's phone's own, and the values live only in the phone's session config.
Whether Apple's servers accept a made-up serial is Apple's decision. Also fixed with it (2026-12-05): the loader wrote
the serial in the Mac's `IODTPlatformExpert` layout (bytes 13..21 then 0..3); ARM XNU reads the property as a C string
(`pexpert/arm/pe_init.c` -> `ConfigureIOKit` -> `configureDefaults`), so the iOS 16.5 serial `ONEIOS16A56` showed as
`A56`. It is the plain NUL-padded text now (not booted on the A56).

**Commands** (tools/oneios-tool/README.md "phone identity"): `oneios-tool phone identity show [--reveal]` (the
profile, the ECID and the UDID it gives, the phone's own IMEI; masked to the last four characters unless `--reveal`),
`phone identity generate [--force] [--no-udid]` (serial, MLB, model number, `identity-udid-version=2`), `phone identity imei
--from-phone` (Android's phone service as root: `service call iphonesubinfo 1`, getDeviceId, Luhn-checked; works
without a SIM) or `phone identity imei VALUE`, `phone identity clear`. They edit the session config like `phone conf
set` (no image restage, refused during a session). xnuhost logs one line each boot, masked: `identity: profile serial
******XXXX, mlb ..., imei ***********XXXX, ecid kept with the Data store, udid-version 2 (UDID ...XXXX)`.

**The proof boot** (not booted yet): `phone identity generate`, `phone identity imei --from-phone`, a switch with the
kernel of this change (hosted 0118's fairplay fix) and `oneios-sysfail=1` in `boot-args-add`. Lines: xnuhost's
`identity: profile serial ******...`; iOS's log: no `missing value for property udid-version` from adid; then either
`ADIProvisioningEnd` without `failed` and `AMSBagNetworkTask ... === Finished ===` / Weather `received response`, or (if
-43004 stays) the sysfail table's containermanagerd_system row and the `no system container path found` lines, which
then are the next fix. Host-tested: `cargo test -p oneios-switches -p xnuloader`, `cargo test -p xnuhost --lib config`,
`cargo test -p oneios-phone --lib identity`; `phone identity show` read the S24 Ultra's IMEI (Luhn-valid) and the
Data store's ECID on 2026-12-05 (read only).


### 4d. Reading an Apple ID failure (`oneios-tool ioslog appleid`, `ikernel: appleid:`; 2026-12-19)

**Why.** Issue #373 (S24 Ultra, 0.1.93, native iKernel takeover): Apple ID sign-in and verification fail, and the
report's `xnuhost.log` has no line about it. iOS logs the codes of a sign-in only in its unified log, which the
tracker's bundle does not carry, and native iKernel wrote nothing of the chain.

**What now records it.**
- The kernel (`runtime/ikernel/src/appleid.rs`, always on, one line per event): `ikernel: appleid: NAME[PID] IOKit
  lookup failed: no service: MATCHING` once per account process and matching dictionary, and `ikernel: appleid:
  NAME[PID] exit(STATUS)` at every exit of an account daemon. The account programs are akd, adid, accountsd,
  appleaccountd, appleidsetupd, amsaccountsd, fairplayd.H2, fairplaydeviceidentityd, mobileactivationd, ctkd,
  cdpd, followupd, itunesstored, appstored, AuthKitUIService, AppleIDSetupUIService, Preferences and Setup.
  `oneios-tool log summary` counts these lines as the `appleid` part, so the tracker bundle's summary shows them.
- `oneios-tool ioslog appleid` (tools/oneios-tool/README.md "appleid") reads iOS's log and `xnuhost.log` together
  and prints the step where the sign-in stopped, whose it is, what to check next, and every error's whole code
  chain with its meaning; `--json` for the app and scripts. `phone pull-log` writes it beside the other reports.

**What the evidence says, and what is not fixed.** On every recorded 24B156 sign-in (4c above, "Native iPhone
storefront jobs" below) Apple's server accepts Anisette provisioning start (HTTP 200), and CoreADI's
`ADIProvisioningEnd` then fails on the device with -43004, so AuthKit ends with `AKAuthenticationError` -7018 over
`AKAnisetteError` -8004. Provisioning end is where the device's FairPlay part of ADI runs. On hosted XNU adid opens
the 0118 software FairPlayIOKit bridge (selector 100). Native iKernel publishes its software `FairPlayIOKit`
(`runtime/ikernel/src/iokit/fairplay.rs`, attached in `iokit.rs`, both Apple driver spellings:
`com_apple_driver_FairPlayIOKit` and `AvpFairPlayDriver`); selector 40 (`fairplaydeviceidentityd`, 32-byte
in/out) now answers a stable per-device derived value instead of `0xe00002c7`. The bridge's answers are self-signed: they are not the FairPlay key operations that
Apple's provisioning answer is sealed for, so neither engine is expected to pass -43004 with them [U]. The keychain
step (`ACMContextCreate failed: -5`, -26276) needs the Secure Enclave and fails after it. No change here supplies
Apple's device keys, and sign-in still fails; the report makes the stopping step and its codes readable in one
command. Not phone-booted: host tests only (`cargo test` in runtime/ikernel `appleid`, tools/oneios-tool
`-p oneios-ioslog appleid`).

### 4e. The on-device Anisette provider and the injected-compat guards (`tools/sapd/compat`; 2026-12-25)

**Why.** The sign-in chain of 4c/4d stops at `ADIProvisioningEnd failed -43004` / `AKAnisetteError -8004`: CoreADI's
device-local half of Anisette provisioning cannot complete because the real FairPlay/SEP key operations are not
available. OneiOS now ships an on-device **Anisette provider** (`oneios-anisetted`, loopback `127.0.0.1:6969`, built by
Stream A) and the `tools/sapd/compat` shim relays AuthKit's Anisette-v3 providers to it, so AuthKit gets usable
one-time-password headers without CoreADI's device-local provisioning. Ported on top of OneiOS's existing bridge from
UniXNU/AppleAuthStore@ceacc01 (`compat/AppleAuthStoreCompat.mm`, SPDX MIT); the pure-C policy lives in
`tools/sapd/compat/compat_policy.h`, `oneios_anisette_http.h` and `fp_dead_xpc.h`, the ObjC++ glue in
`OneiOSAppleID.mm`.

- **Anisette-v3 provider relay (in akd/adid/accountsd/appleaccountd/Preferences).** The shim hooks
  `-[AKAnisetteProvisioningService attestationDataForRequestData:completion:]` and the iOS 27 internal
  `_attestationDataForRequestData:completion:` (both return an `AKBAAAttestationData` built from the provider's
  `X-Apple-I-MD`/`-M`/`-RINFO`), plus `attestationDataForDevice:withRequest:completion:`,
  `fetchAnisetteDataForContext:provisionIfNecessary:withCompletion:`,
  `fetchAnisetteDataAndProvisionIfNecessary:device:completion:`,
  the `AKNativeAnisetteService` `fetchAnisetteDataAndProvisionIfNecessary:withCompletion:` /
  `fetchAttestationDataForRequestData:completion:`, and the client-side `AKAnisetteProvisioningController` sync and
  async getters (`anisetteDataWithError:`, `anisetteDataForURLRequest:error:`,
  `fetchAnisetteDataAndProvisionIfNecessary:error:`, `_fetchAnisetteDataAndProvisionIfNecessary:error:`,
  `anisetteDataWithCompletion:`, `anisetteDataForURLRequest:completion:`,
  `fetchAnisetteDataAndProvisionIfNecessary:withCompletion:`,
  `_fetchAnisetteDataAndProvisionIfNecessary:withCompletion:`). It also relays provision, sync, erase, reset and
  legacy-DSID methods across `AKAnisetteProvisioningService`, `AKNativeAnisetteService` and
  `AKAnisetteProvisioningController` so when GSA returns `433` (Anisette reprovisioning required), AuthKit's
  erase/reset triggers `oneios-anisetted`'s `GET /reprovision` (rate-limited to once per 15 s via
  `oneios_anisette_reprov_cooldown_allow` in `oneios_anisette_http.h`, resetting the account backoff and refreshing
  cached web identity) instead of falling through to `adid` (`AKUnderlyingADIErrors -45062` / `AKAnisetteError -8004`).
  Every hook goes through OneiOS's ABI check (`oneios_replace_method`): a method whose encoding does not match is
  refused once with its encoding logged, never force-patched. Config: `ONEIOS_ANISETTE_URL` (default
  `http://127.0.0.1:6969`); Type-2 store AMD (`X-Apple-AMD`/`-M`, injected into `+[AMSAnisette
  _headersForRequest:account:type:]` for `type == 2`) from `ONEIOS_AMD_URL` (default `<base>/store`).
  Proof line on reprovision: `OneiOSAppleID: Anisette /reprovision (<reason>) -> status=200 ok=1`.
- **iCloud web sign-in.** The [AppleAuthStore callback fix](https://github.com/UniXNU/AppleAuthStore/pull/10)
  applies to `AKAppleIDServerResourceLoadDelegate signRequest:withCompletionHandler:`. The delegate receives
  a block taking `BOOL` and `NSError *`. The shim forwards both values on the original queue and leaves a
  missing completion alone. After a successful signature it can apply the device ID and client information
  from a valid provider response for up to 30 seconds. Only HTTPS requests to `icloud.com`, `icloud.com.cn`
  and their subdomains on port 443 qualify. A failed lookup clears the pair. The callback does no network
  I/O, saves no one-time tokens and never sends the private provider key names. The sign-in rollback
  `ONEIOS_APPLEID_SIGNIN_COMPAT=0` disables this hook. Host tests cover URL scope, header values and the
  block argument encoding. The arm64e library was built and checked against iOS 27 stubs, not phone-booted.
- **The store's machines (`OneiOSStoreMachine.mm`, GPL-3.0-or-later, from `tiann/iauth`).** The store knows a machine per
  device (type 2, `X-Apple-AMD`) and one per account (type 1, `X-Apple-MD`). When it does not know one, it answers with
  an action: provision (`SP`), sync (`SM`) or erase (`RP`). iOS runs those in CoreADI, which cannot finish a provisioning
  here, and only the type-2 headers came from the provider. In the store processes and the sign-in daemons, both kinds of
  headers and the two CoreADI steps of `-[AMSAnisetteProvisionTask performProvisioning]` now go to the provider
  (`/md`, `/store`, `/start`, `/finish`, `/erase`); iOS still sends the request between them. An erase is done at most
  every 15 s per type. Proof lines, in sapd's log: `store machine: type 1 start, provider 200, ok 1` and `store machine:
  type 1 finish, Apple's answer complete 1, provider 200`. Built, not phone-booted.
- **Sign-in deadlines ([#639](https://github.com/akshaynexus/OneiOS/issues/639)).** The
  [0.1.123 client](https://github.com/akshaynexus/OneiOS/blob/v0.1.123/tools/sapd/compat/OneiOSAppleID.mm#L3153-L3200)
  passed durations as absolute deadlines. After 20 seconds of uptime, Store machine requests,
  `/identity`, `/nac/sign` and `/note` all returned before opening a socket. The Galaxy S25
  (SM-S931U, native 24C69) report shows a Wi-Fi lease at about 12 seconds and requests to load
  the shim for Settings and App Store at 32 and 83 seconds. The 0.1.123 SAPD kit and the published
  0.1.123 and 0.1.124 runtime add-ons for 24C69 contain the same affected library. The report
  has no account error chain or provider response.
  The shim now starts each deadline on the monotonic clock when the request begins. Store machine
  operations get 250 ms on the main thread or 12 s in the background, identity gets 250 ms,
  background NAC gets 20 s and queued notes get 2 s. Only the background provider GET can retry
  a transient connect failure, once within its original deadline. The provider separately
  [counts failed TCP connects](https://github.com/akshaynexus/OneiOS/commit/e05f52fb5)
  toward four attempts in four seconds and skips previously tried addresses before URLSession fallback.
  Host-tested with a simulated clock and a local TCP listener in `kernel/tests/host.sh`.
  The arm64e shim passed `oneios-tool ios macho-check` against 24C69 and native staging selected
  it from the rebuilt runtime add-on. Native sessions refresh the Apple ID library from the
  matching runtime even with a complete kit. Install a runtime with the rebuilt add-on and start
  a fresh session. Look for `store machine: type 1 start, provider 200, ok 1` or `NAC <n> bytes -> sapd <n> bytes`
  with a nonzero reply when those steps run. The fix has not been booted on a phone.
- **Loopback-only by default.** A configured Anisette/AMD URL that is not `http://127.0.0.1:<port>` or
  `http://localhost:<port>` is refused (the shim logs it and does nothing) unless `ONEIOS_ANISETTE_ALLOW_REMOTE=1` is
  set; even then a remote request never runs on the main thread.
- **Hardened no-poll loopback client.** Account and Store provider lookups use HTTP/1.1 over blocking
  POSIX sockets with `TCP_CONNECTIONTIMEOUT`, `SO_SNDTIMEO` and `SO_RCVTIMEO`. They avoid `poll()` and
  `select()` because strict iOS Autobox profiles such as akd deny `SYS_poll` (230). Loopback requests
  never use NSURLSession or `dispatch_semaphore_wait`. Each provider lookup has a 250 ms main-thread
  budget and up to 12 s in the background. When `oneios-anisetted` is unavailable, the account and
  Store lookups back off independently for 2 to 16 s.
- **FairPlay dead-XPC guard.** When no `fairplayd` can ever answer — no kernel FairPlay bridge (the 0118 software
  `FairPlayIOKit` or real SEP hardware), and the `com.apple.fairplayd*` LaunchDaemons absent or disabled in
  `/private/var/db/com.apple.xpc.launchd/disabled.plist` — the shim interposes `xpc_connection_create_mach_service` and
  hands clients a cancelled XPC connection (`fp_dead_xpc.h`) so AMS/Music/App Store fail fast instead of hanging on a
  Mach service nobody serves. The decision uses the vendored IOKit tri-state classifier (`rw_fp_classify_hw_iokit`,
  IOResources reachability checked first so an unreachable registry is *indeterminate*, never a false "absent") and the
  pure-C `disabled.plist` parser (XML + Apple `bplist00`). It is **OFF by default** on OneiOS because the 0118 bridge is
  present; `ONEIOS_FP_DEAD_XPC=1`/`=0` forces it on/off. `tools/sapd/fairplay_serve.c` uses the same IOResources-first
  tri-state, so a transient IOKit miss at `fairplayd` startup no longer sends it into the fast-fail loop (it passes
  through with the 15 s exit-fallback armed) and a genuinely absent kext still fast-fails.
- **One machine per sign-in request (`OneiOSGsaIdentity.mm`).** The one-time password belongs to the machine the provider
  provisioned (its client info, device id, local user hash, serial number and OTP triplet, returned as `X-Redwood-GSA-*`,
  `X-Apple-I-MD*` and `X-Apple-I-SRL-NO`). Without this, AuthKit sent that password beside the iPhone's own description
  or `sapd`'s differently hashed NAC serial, which Apple's server can refuse with `ec -22410` or `433`
  (`AKAuthenticationServerError`, shown in Settings as an unknown error). The hooks on
  `-[AIASSession requestWithURL:data:clientInfo:...]` (the SRP requests: headers and the body's `cpd`, requiring
  `X-Apple-I-MD`, `X-Apple-I-MD-M` and `X-Apple-I-MD-RINFO` as well as client info/device id/local user hash), on
  `-[NSMutableURLRequest ak_add...]` (the sign-in web pages) and on
  `-[AKAppleIDSession URLSession:task:getAppleIDRequestOrHeadersForResponse:completionHandler:]` replace the description
  for `gsa.apple.com`, `gsas.apple.com` and `idmsa.apple.com` (`oneios_is_gsa_host_c`); App Store requests keep iOS's own
  headers, and GSA requests prefer `oneios-anisetted`'s `X-Apple-I-SRL-NO` while iCloud token-exchange requests keep
  `sapd`'s NAC serial. `-[AKAuthenticationServerResponse initWithSRPContext:]` and `initWithServerRepresentation:` also
  emit a zero-PII numeric status line via `oneios_signin_note` (`OneiOSSignIn: GSA srp: ec=... sub=... reprov=...
  retry=...`) so GSA error codes are visible without `<private>` redaction. Proof lines from akd:
  `OneiOSGsaIdentity: sign-in request uses the provider's machine (op=init cpd=1)` and
  `OneiOSSignIn: GSA srp: ec=...`. Adapted from `UniXNU/AppleAuthStore`. A provider that does not return
  `X-Redwood-GSA-*` leaves the requests unchanged. On an SM-S928B (native iKernel, iOS 27.3 `24C69`, 2026-12-26) the
  password and the two-factor code were accepted; on the same phone (2026-12-29), a stale Mac ADI profile
  auto-reprovisioned on GSA `433` (`OneiOSAppleID: Anisette /reprovision (apc_erase) -> status=200 ok=1`), auth mode
  fetch succeeded (`Fetched auth mode 1`), and SRP reached Apple's genuine account verdict
  (`OneiOSSignIn: GSA srp: ec=-20209(1) sub=0(1) reprov=0 retry=0`, Settings displayed "Apple Account Locked" instead of
  "Verification Failed -- An unknown error occurred.").
- **The iCloud token exchange (`OneiOSICloudSignIn.mm`).** After the code, AppleAccount trades the sign-in token for an
  iCloud one at `setup.icloud.com/setup/signin/v2/login`. In the same session that request got HTTP 400, twice, and
  Settings showed "could not communicate with the server": it described the iPhone although the token belongs to the
  provider's machine, and its NAC signature had failed (`Failed to initialize context: -42184`). The hooks on
  `-[AARequest urlRequest]`, its two login subclasses and `-[AAURLSessionContext URLSession:task:
  getAppleIDHeadersForResponse:completionHandler:]` describe the provider's machine, only for `setup.icloud.com` and
  `pNN-setup.icloud.com` (`oneios_is_icloud_setup_host_c`); the ones on `_additionalAbsintheHeadersForData:...` and
  `-[AAAbsintheSigner signatureForData:completion:]` take the signature from sapd (`POST /nac/sign`), and leave the
  header out when sapd has none. Proof lines, from Preferences: `OneiOSSignIn: iCloud token exchange:
  AALoginAccountRequest names the provider's machine 1, serial 1` and `OneiOSICloudSignIn: NAC <n> bytes -> sapd <n>
  bytes`. On the same phone, later that day, the machine and the signature were there (`NAC 676 bytes -> sapd 1205
  bytes`) and the answer changed to HTTP 409, `ICLOUD_UNSUPPORTED_DEVICE` in Settings. sapd had signed with the OS X
  10.9 AOSKit engine, the only one `sapd kit-fetch` installed; `tiann/iauth`
  gets HTTP 200 for this request with the arm64 AppleAccount engine, so `kit-fetch` now installs that one too
  (docs/sapd.md). The next boot signed with it (`NAC 676 bytes -> sapd 1077 bytes`) and still got the 409: sapd's
  handshake for that engine named the other engine's machine. It no longer does, and the answer on the next boot was
  the same 409.
- **The machine's serial number.** Each of those requests still named two machines: iOS 27.3's
  `-[AAURLSessionContext _additionalHeadersForRequest:withFlowID:completion:]` adds `X-Apple-I-SRL-NO` with this
  phone's own serial (12 characters, `/private/var/db/idroid/device-identity`), while the NAC signature is made with
  the serial derived for the provisioned machine (10 characters). sapd now serves the serial its engine signs with
  (`GET /identity`), `oneios_gsa_identity_headers` carries it, and the hooks above replace the phone's: always on the
  iCloud requests, and on AuthKit's (`-[NSMutableURLRequest ak_addDeviceSerialNumberHeader]`, the SRP headers and
  `cpd`) where iOS sends one. Whether that is what the 409 was about is [U]: the shims are built, not phone-booted. Proof
  line: `iCloud token exchange: iOS's own serial 1, replaced 1`.
- **iCloud's terms page.** An account with new terms gets HTTP 409 `MOBILEME_TERMS_OF_SERVICE_UPDATE` for the token
  exchange, and Settings opens Apple's page for them. On the SM-S928B (iOS 27.3 `24C69`, 2026-12-26) that page got HTTP
  401 twice and stayed on its spinner. AppleAccountUI loads it in a session whose context is AuthKit's
  `AKAppleIDSession`, not `AAURLSessionContext`, so its headers still described the phone. `-[AKAppleIDSession
  URLSession:task:getAppleIDRequestOrHeadersForResponse:completionHandler:]` is hooked too now, for iCloud's setup hosts
  only. Accepting the terms stays with the user. Proof line: `iCloud page: first request 0, headers 1, provider's machine
  1` with no `iCloud page: answered 401` after it. On the phone the page opened and the terms were accepted (SM-S928B,
  iOS 27.3 `24C69`, 2026-12-26). To reproduce the fault: sign in from Settings with an account that has never opened
  iCloud, enter the password and the code, and wait on the terms page.
- **Still refused: an account without iCloud.** With the terms accepted, the same account's next token request got HTTP
  409 `ICLOUD_UNSUPPORTED_DEVICE`. It had only been used on iCloud.com, and others report this code as "Cannot create
  another iCloud account with this device", so Apple may only refuse to create the iCloud account from here (a guess). An
  account that already has iCloud from an Apple device is not tested yet.
- **Apple's answers (`OneiOSSignInAnswer.mm`).** iOS logs them as `<private>`, and the last seconds of its log are lost
  when the session is stopped right after a failed sign-in. Both sign-ins now leave their steps and the answer in
  sapd's log too, which stays readable from One UI (`/private/var/tmp/oneios-sapd.log`, lines `note: iCloud token
  exchange: ...` and `note: store sign-in: ...`): `HTTP <n> bytes=<n> reason=<code> nac=<code> keys=[...] codes=[...]
  error=<domain/code < ...>`. Only the names of the body's keys and its error codes are written
  (`oneios_answer_code_is_loggable_c`), never another value.
- **Keychain and Store on-demand activation.** Beyond the explicit core daemon roster (`akd`, `adid`, `accountsd`,
  `cdpd`, `cloudd`, `apsd`, `com.apple.sbd`, `ProtectedCloudKeySyncing`, `TrustedPeersHelper`, `bird`, `cloudphotod`,
  `photolibraryd`, `dataaccessd`, `calaccessd`, `ckdiscretionaryd`, `fileproviderd`, `identityservicesd`, `Passwords`,
  `appleaccountd`, `Preferences`, `searchpartyd`, `audioaccessoryd`, `cloudpaird`, `appstored`, `itunesstored`,
  `itunescloudd`, `AppStore`, `Music`, `amsaccountsd`, `amsengagementd`, `storekitd`), native `ikernel` (`proc.rs`)
  inspects the Mach-O `LC_LOAD_*DYLIB` commands of system binaries at launch (excluding core boot/media/radio daemons
  and user-installed third-party apps) and injects `libhakios-mescal.dylib` / `liboneios-appleid.dylib` automatically
  when a binary links Apple Store, Media, Account, iCloud, Find My, or AirPods frameworks (covering Podcasts, AppleTV,
  Books, News, Fitness, Maps, Freeform, Journal, Mail, Health, Notes, Reminders, Home, and system view services).
  Inside `OneiOSAppleID.mm`, hooks activate on demand through `_dyld_register_func_for_add_image` only when those
  Objective-C framework classes are loaded.

Host-tested only, not phone-booted: `tools/sapd/compat/tests/test_compat_policy.c` and `test_compat_logic.c`
(`gcc -Wall -Wextra -Werror`, also ASan/UBSan; run by `kernel/tests/host.sh`); `OneiOSAppleID.mm`,
`OneiOSActivation.mm`, `OneiOSLocation.mm` and `fairplay_serve.c` compile clean against the on-host iOS SDK
(`clang -target arm64-apple-ios17.0 -isysroot iPhoneOS26.5.sdk -fsyntax-only -fobjc-arc -Wall -Wextra -Werror`); the
Darwin XPC regression test `test_fp_dead_xpc.m` syntax-checks against the SDK but must be run on a macOS host (it needs
libxpc at runtime).

**Offline FairPlay install (2026-12-29, host-tested only).** `oneios-fairplayd` (`userland/fairplay/`,
loopback `127.0.0.1:6968`, state `/private/var/oneios/fairplay`, log `/private/var/tmp/oneios-fairplayd.log`;
port of `tiann/iauth`'s `idroid_fairplayd`, GPL-3.0-or-later, on the MIT iOSStore FairPlay engine submodule)
imports an `IPATFPA1` `.fpauth` or a 16-byte credential, injects SINF, decrypts a downloaded IPA with the
`fairplay` engine, serves it as a Range asset and registers each decrypted Mach-O's SHA-256 for 15 minutes
(`docs/sapd.md`, "Offline FairPlay decryption"). `OneiOSFairPlayCompat.mm` (GPL-3.0-or-later, separate from the
BSD shim) hooks `appstored`'s `AppInstallDownloadTask`/`AppInstallInstallTask` to point the download at that
asset and `installd`'s `+[MICodeSigningVerifier _validateSignatureAndCopyInfoForURL:withOptions:error:]` to accept
a daemon-verified binary whose own signature check failed. `OneiOSAppleID.mm` (`oneios_store_finish_answer`) caches
the `songList` `sinfs` from `buyProduct` / `volumeStoreDownloadProduct` via `oneios_fairplay_cache_song_list` (sorted
by numeric `id` to match `SC_Info/Manifest.plist`'s `SinfPaths`) so `AppInstallDownloadTask` hands them to
`oneios-fairplayd` even when iOS 27.3 `appstored` omits `sinf` from `_package._propertyValues` (which previously
logged `sinfs=0` and failed with `decrypt: SINF manifest source is missing`). `installd` now has its own role
(`kOneiOSAppleIDRoleInstall`); without an imported key the hooks leave the old path unchanged. `fpdec`'s kernel
device path is now `/dev/oneios_fp` (matching the hosted pager patch); the native iKernel emulates that device and
decrypts registered `cryptid=1` pages in the loader, and answers `FairPlayIOKit` selector 40 with a stable
per-device value. Host tests: `sh userland/anisette/tests/host-test.sh` (now also runs
`userland/fairplay/tests/host-test.sh`) and `test_compat_logic.c`; the arm64 iOS cross-compile of
`oneios-fairplayd` passed. Not booted on a phone.

### 4f. The iOS-27 clean sign-in / sign-out hooks (`tools/sapd/compat/OneiOSSignInCompat.mm`; 2026-12-25)

**Why.** Even with usable Anisette (4e), iOS 27 sign-in/sign-out still stalls on a hosted-XNU phone that has no
Apple SEP, no hardware APNs registration and missing cloud/backup daemons: sign-in hangs ~180 s on
`IDSSignInController` waiting for APNs, `cdpd` loops its CloudKit repair, BAA attestation is demanded of a "VM",
and sign-out blocks on absent dataclass daemons or is refused with `ACErrorDeniedByPlugin`. The hooks here make
the no-Mac flow complete. They are **ported from `tiann/iauth@88c16e9` `src/auth_compat.mm` (GPL-3.0-or-later)**
and live in their own file `tools/sapd/compat/OneiOSSignInCompat.mm`, which keeps iauth's GPL-3.0 SPDX header —
the GPL code is **never merged into** the BSD-2-Clause-Patent `OneiOSAppleID.mm` (it only calls three thin
bridges there: OneiOS's ABI-checked method replacement and the on-device Anisette data).

On by default in the auth daemons, `cdpd`, `mobileactivationd`, `identityservicesd` and the Settings sign-out UI
(`oneios_appleid_wants_signin_compat_c`); `ONEIOS_APPLEID_SIGNIN_COMPAT=0` turns them off. Every hook is
class-gated (a no-op where the framework is absent) and goes through `oneios_replace_method` (refused-and-logged
once on an unexpected ABI, never force-patched). The check accepts a `V` (`oneway`) qualifier in front of the
method's return type, since it does not change the calling convention: iOS 27.3 declares
`refreshBAADeviceTokenWithCompletion:` (`Vv24@0:8@?16`) and
`shouldPerformSilentEscrowRecordRepairWithContext:usingCache:completion:` that way, and both were refused before:

- **Sign-in retry limits (opt-in)** ([iAuth #6](https://github.com/tiann/iauth/pull/6)). **Off by default**
  (`ONEIOS_APPLEID_SIGNIN_RETRY_LIMIT=1` enables them): pacing Anisette erase/sync completions by 1–16 s and
  returning `EAGAIN` after six calls stalled Apple ID sign-in on device and surfaced "An Unknown Error Occurred".
  When enabled, each native Anisette service in `akd` and `adid` shares a budget between erase and sync calls (first
  result immediate, repeats delayed 1, 2, 4, 8, 16 s, errors immediate, further calls return `EAGAIN` for 60 s), and
  `accountsd` caps explicitly silent Apple Account renewals at six per minute with `EAGAIN` while leaving interactive,
  forced, or ambiguous requests untouched. No credential or result is cached. Default-off gating and limits are
  host-tested in `kernel/tests/host.sh` and cross-built for arm64e.
- **BAA attestation exemption** — `AKDevice isStrongDeviceIdentitySupported` → NO,
  `AKStrongDeviceIdentitySigner _shouldExcludeBAAForProcessName:requestHostName:completion:` → excludes,
  `AKNativeAnisetteService _isProcessExemptedFromVMBAA` → YES, `AKBAAAttestationData`
  `updateFromAnisetteData:`/`encodeWithCoder:`/`allHeaders` (filled from the provider), and the
  `refreshBAADeviceTokenWithCompletion:` no-ops on `AKAnisetteProvisioningService`/`Controller`.
- **cdpd repair-loop prevention (opt-in rollback: `ONEIOS_APPLEID_SKIP_CDP=1`)** — off by default so real CoreCDP
  Octagon / iCloud E2EE enrollment (Settings > Resume Data Sync, trusted-device passcode / recovery key) runs instead
  of leaving CKKS stuck in `waitfortrust`. Setting `ONEIOS_APPLEID_SKIP_CDP=1` re-enables the `CDPDClientHandler`
  short-circuits (`handleCloudDataProtectionState…`/`repairCloudDataProtectionState…`/`repairPDPState…` -> success,
  `shouldPerform{,Authenticated,SilentEscrowRecord}Repair…` -> NO) and `CDPDStateMachine shouldAllowCDPEnrollment` -> NO.
- **APNs stall kill** — `IDSSignInController signInTimeout` capped at ≤5 s, and the two `signInUsername:…waitUntilRegistered:…`
  entry points forced to `waitUntilRegistered=NO`.
- **Find-My veto override** — `ACDAccountNotifier canRemoveAccount:inStore:error:` turns a Find-My
  `ACErrorDeniedByPlugin` (com.apple.accounts 17) for an AppleAccount into success.
- **Fast legacy sign-out path** — `+[AAFeatureFlags isBetterSignOutEnabled]` → NO,
  `+[AAUIFeatureFlags isSignOutRedesignEnabled]` → NO, `-[AAUISignOutController _dataclassOptions]` → `@{}`.
- **mobileactivationd local activation** — `DeviceType should_hactivate` → YES and
  `MobileActivationDaemon getActivationStateWithCompletionBlock:` → `Activated`.

Host-tested only (not phone-booted): `OneiOSSignInCompat.mm` and `OneiOSAppleID.mm` compile clean against the
on-host iOS SDK (`-fobjc-arc -Wall -Wextra -Werror`) via `oneios-tool build compat`; the process roster is
covered by `test_compat_logic.c` (`oneios_appleid_wants_signin_compat_c`). `oneios_appleid_activate_signin_compat`
captures any first ABI-refusal `NSError` in a `__strong` local outside its `@autoreleasepool` and assigns `*error`
after the pool drains (preventing the ARC dangling-pointer `SIGSEGV` in `objc_retain` when an ABI mismatch occurs in
`Preferences`, `cdpd`, or `akd`), and `oneios_appleid_activate_anisette` shares `oneios_appleid_lock` and `oneios_try_hook` so all remaining AuthKit
Anisette hooks still install after any single ABI refusal, `oneios_xpc_connection_create_mach_service` carries
`XPC_RETURNS_RETAINED` under `-fobjc-arc` (preventing `objc_autoreleaseReturnValue` over-releases of every XPC
connection in `AppStore`, `akd`, and `Preferences`, #550/#608), and `oneios_build_ak_*` uses
`NS_RETURNS_RETAINED`/`ns_consumed` `objc_msgSend` casts for dynamic `alloc`/`init`. The actual hook effect needs a
phone boot.
