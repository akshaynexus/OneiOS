# Guest service records

[iOS userland](userland.md)

## 12. Sandbox grants for the paravirtualized services — the MACF audit (2026-12-04)

Our kernel hosts services whose user clients guest processes open (`IOServiceOpen` + a class name). Since the
grant-decides hosted patch (0033, `kernel/patches/oneios-hosted/0033-gpu-grant-decides.patch`), the sandbox's
verdict on such an open is replaced for the processes the service names in `NativeSandboxGrantProcess`: a
comma-separated list of process names, each compared in full (16 characters, `proc_selfname`; a 17th-character
name is matched by its first 16 — how `com.apple.WebKit*` matches) against the caller's. A process the list names
skips `mac_iokit_check_open` on both the service and its user client; everyone else keeps the sandbox's verdict,
where Apple's profiles still decide as on a real iPhone. A publisher that names no grant relies on the profiles
of every caller naming the class — on a guest these are the iPhone's profiles, not this hardware's, so any
legitimate caller they miss is refused (`IOUC <class> failed MACF in process pid N, <name>`) and falls back,
silently, to a slower path.

The audit (fix-120fps-latency, 2026-12-04) walked every publisher and the newest boot
(`out/session-logs/2026-12-04-owner-new/xnuhost.log`):

| Service (user client) | Publisher | Grant today | Needs / evidence | Impact if refused | Fix |
|---|---|---|---|---|---|
| `IOPMrootDomain` (`RootDomainUserClient`) | Apple's `iokit/Kernel/IOPMrootDomain.cpp` (class set in init, no grant) | **none → set by 0120** | `IORegisterForSystemPower` for every daemon and app; the boot refused the browser: `IOUC RootDomainUserClient failed MACF in process pid 803, MobileSafari`, twice `pid 823, com.apple.Safari` | the browser misses all power/thermal notices; log noise | 0120: grant `backboardd,SpringBoard,MobileSafari,com.apple.Safari` |
| `AppleVideoToolboxParavirtualizationDriver` | `external/UniXNU-droidvm/package/DroidVMVTParavirt.cpp` (`staged/codec_paravirt.rs` edit 8) | `com.apple.WebKit*,videocodecd` (3178358a) | WebKit's GPU process decodes video; `IOUC AppleVideoToolboxParavirtualizationUserClient failed MACF in process pid 810, com.apple.WebKit` — Safari decoded in software (`WebKit.GPU` 102% CPU, heat) | software H.264/HEVC on every web video | fixed on this branch, awaits boot |
| `AGXAccelerator` (Metal/GL, `AGXDeviceUserClient`) | `package/DroidVMGpu.cpp` (grant from boot argument, default `backboardd`) | yes (0033) | backboardd and the render server; iconservicesagent was refused before 0033 (no icons) | no icons / no Metal | done |
| IO80211 interface (`wifid`,`wifip2pd`) | `net/OneiOSWifi.cpp` 1107 | `wifid,wifip2pd` | granted; the `0xe00002c2` (`kIOReturnBadArgument`) answers of the same boot (`ONEIOS WIFI: wifid[48] asks the interface for a user client of type 0x0`) are a plumbing gap of the type-0 open, not MACF — the net agents' file | retry noise; owned elsewhere | wifi agent's lane |
| AWDL event service | `net/OneiOSAwdl.cpp` 1065 | yes | occupancy counted each 60 s | — | done |
| speaker/microphone (`DroidVMAudioUserClient`) | `package/DroidVMAudio.cpp` 233 | none | coreaudiod's HAL enters: `speaker running, mic idle, 3 clients (hog 115)`; no refusal ever logged | none seen; a future profile change would silence audio | watch; grant only on evidence |
| motion (`AppleSPUHIDDeviceUserClient`) | `package/DroidVMMotionHid.inc` 158 | none | `SPU channel opens 0` every 60 s — CoreMotion feeds through the HID reports instead; no refusals | none seen | watch |
| `FairPlayIOKit` (`com_apple_driver_FairPlayIOKitUserClient`) | `fairplay/OneiOSFairPlay.cpp` 926 | none | starts in software; no guest UC open yet (the recurring `bluetoothd … IOClassNameOverride … 0xe00002f0` lines are property probes, not opens) | FPS-protected playback would refuse on first use | add `mediasmd`,`mediaremoted` grant with the first refusal's line as evidence |
| display framebuffer (`IOMobileFramebufferLegacy`, GOP presenter) | `NativeLegacyDisplay.cpp` / `NativeGOPPresenter.cpp` + `display/OneiOSDisplay.cpp` | none needed | backboardd renders through Apple's adopted chain; `oneios-display-report: clients 0` counts only this archive's swap-validating clients | — | none |
| touch/pen/buttons (`IOHIDEventServiceUserClient`) | `hid/OneiOSHidInput.cpp` (adopted `IOHIDFamily`) | none needed | `oneios-hid: buttons/touch/pen: 1 user client(s) … (pid 63, backboardd)` | — | none |
| camera, haptics (`Actuator`), key store (`AppleKeyStoreUserClient`) | the bridges, `keystore/OneiOSKeyStore.cpp` | none needed | `ONEIOS CAMERA: user client opened by cameracaptured`; `ONEIOS HAPTIC: … opened by audiomxd`; keybagd's selectors answered (selector 107's `0xe00002c7` is a feature gap, not a refusal) | — | none |

Rule for every future publisher: set `NativeSandboxGrantProcess` beside `IOUserClientClass` in the same edit that
publishes the user client, name at most the processes a refusal line proves (or the profiles demonstrably miss),
and keep every name within the 16 characters `native_sandbox_grant` compares. Host-checked per patch
(`kernel/tests/host.sh`, 0120); the codec's is `tools/oneios-tool` `staged/codec_paravirt.rs` `grant_edit_shape`.
Phone-proof so far: 0120 and the codec edit are built but **not yet phone-booted**; the next boot must show no
`failed MACF` line for `RootDomainUserClient` or the video toolbox, and the codec's
`IOUC … failed MACF` absence with `videocodecd` decoding.

### Native iPhone storefront jobs

Firmware preparation v16 restored stock account and store Mach services on demand.
Version 20 also keeps the stock `com.apple.adid` Mach service that `akd` calls for Anisette.
The S24 Ultra 24B156 sign-in log on 2026-12-16 recorded 52 failed `akd` lookups for
`com.apple.adid` (error 3), followed during sign-in by `AKAnisetteError` −8025 with
`AKUnderlyingADIErrors` −45017. The guest cache lacked the job and its disabled flag was true.
The SAPD listener was ready. Its readiness does not establish Apple Account sign-in.

On the next S24 Ultra boot, launchd logged `Successfully spawned adid` and the missing
lookup stopped. Sign-in still failed with `AKAuthenticationError` −7018, Anisette
−8001/−8004 and underlying ADI −43004. The same attempt logged a missing
`com.apple.ctkd.token-client` and reference-key creation failures (−26276).
Opening the App Store account page logged failed lookups for
`com.apple.xpc.amsengagementd` and `com.apple.jetpackassetd.xpc`, then
`JetEngine.DaemonError` 1 and a generic unavailable view.
Version 21 restores the firmware's on-demand `ctkd`, `amsengagementd` and
`jetpackassetd` jobs. The job changes do not supply Apple hardware keys or
establish successful authentication.

On the v21 S24 Ultra boot all four jobs started. CryptoTokenKit logged
`ACMContextCreate failed: -5` and reference key creation still failed.
The App Store requested its account page, JetPack cached the page assets, and
`GetAssetRequestHandler` failed with `APSPubSubErrorDomain` 100 after failed
`com.apple.apsd` lookups. The sheet reported `JetEngine.DaemonError` 5.
Version 22 restores the stock push service on demand, leaving its keep-alive and
notification triggers off. This does not establish push delivery or Apple sign-in.

Settings also reported `StorageShared` 4099 when requesting app sizes.
On native iPhone the registry omits the split-user `e-apfs` property. Version 22
removes the matching single `filesystems:e-apfs` condition from the stock
`spaceattributiond` job only, keeping both Mach listeners and any custom filters.
See [native volume accounting](native-runtime.md#native-iphone-storage-reporting).

The S24 Ultra v22 test on 2026-12-16 confirmed that the App Store account
sheet opened. The earlier JetPack and push-subscription errors were absent.
Apple Account sign-in still failed. AuthKit reported −7018, Anisette
−8001/−8004 and underlying ADI −43004. The same attempt logged failed
reference-key creation (−26276) and a missing `com.apple.corefollowup.agent`
lookup (4099). The storage service started but exited before serving app sizes.

Version 23 restores the firmware's `followupd` account-prompt listener on demand.
This addresses the missing lookup only. The logs do not show that it causes
the ADI error. No authentication response, device identity or hardware key
is supplied by this migration. The v24 boot launched `followupd`.

#### Native App Store and Music service audit

On 24B156 the stock cache contained 733 daemon entries. The S24 Ultra v22
cache omitted 153 and added two OneiOS jobs. It retained the stock Music,
StoreKit, installation and download listeners, but stripped their event
registrations. A client could still launch a daemon over XPC while a completed
background download could no longer wake it through its stock registration.

Version 24 includes the v23 change. Compared with v22, it restores the following
18 stock jobs on demand, with 126 Mach service names. In the captured session
1,003 failed lookups across all processes matched those names, including retries.
The counts below are from the old session and include lookups with flags.

| Area | Stock providers restored | Evidence |
|---|---|---|
| Account prompts and protection | `followupd`, `cdpd` | `akd` queried both during sign-in. CoreCDP reported 4099 when fetching protection status. |
| Identity and trust | `identityservicesd`, `transparencyd`, `devicecheckd` | 45 identity lookups including `appstored`, `itunescloudd` and `akd`. The stock transparency job exposes account and IDS support. `financed` requested DeviceCheck. |
| Shared account data | `cloudd`, `syncdefaultsd`, `homed` | 678 CloudKit and 24 key-value lookups. Media Services requested both, plus the Home multi-user listener. |
| Purchases, family and restrictions | `familycircled`, `askpermissiond`, `ScreenTimeAgent`, `ScreenTimeSettingsAgent`, `FamilyControlsAgent`, `ManagedSettingsAgent` | App Store queried both Screen Time agents. The firmware also registers App Store age exceptions, family age ranges and controls. |
| Games, network and library access | `gamed`, `symptomsd`, `privacyaccountingd` | App Store requested Game Center and network status. Music widgets and library services requested privacy accounting. |
| Protected content | `fairplayd.H2` | 93 failed lookups including `appstored`, `itunescloudd`, `atc` and App Store. The unmodified daemon still needs the underlying device support. |

[Event selection](../tools/oneios-tool/crates/oneios-fwprep/src/launchd/store_events.rs)
keeps 51 registrations across 12 jobs on this firmware. Five URL session completion
handlers cover the App Store, iTunes Store, media accounts, managed app distribution
and Wallet. Further registrations handle account, storefront, app installation,
Ask to Buy, subscription, library, artwork and offline-download changes. The
firmware supplies the full payload, including the actual notification name and
client identifier. No periodic maintenance, unlock, boot or keep-alive triggers
are added. Existing custom event dictionaries and replacement programs survive.

Shared jobs can service other apps too. Identity registration and CloudKit requests
can occur on demand under the guest's account settings. This policy leaves Messages,
device backup, telemetry, NFC and Watch pairing disabled. The
stock listeners do not supply a Secure Enclave, a license or proof of sign-in.
The v22 trace also recorded `itunesstored` reporting ADI −43004. No successful
Apple Account verification, Store download or protected Music playback was observed.

**S24 Ultra v24, 2026-12-16.** The installed 24B156 cache matched all 126
listeners and 51 selected events. The restored jobs had no missing lookups
in the first 165 seconds. App Store still stalled while loading. The captured
session contained 42,076 Screen Time connection attempts to the missing
`com.apple.dmd` service and 112 launches of `fairplayd.H2`. Apple Account
provisioning still logged ADI errors. See [native SAPD](sapd.md#native-ikernel).

**Version 25.** The S24 Ultra boot restored three `dmd` listeners on demand
with startup and scheduled triggers off. Screen Time connected once during
startup, with no missing `dmd` lookup. The retry policy for `fairplayd.H2`
had no effect. It exited 17 times with status 0 and launchd deferred each
restart by ten seconds. The App Store configuration request stalled before
the URL session could create a task.

**Version 26.** Return the H2 service to the earlier native iPhone policy.
Only remove a generated v24 or v25 entry matching the stock backup. Preserve
local replacements and explicit enables. No replacement service is supplied.
Keep the other account and media jobs, Screen Time dependency and selected
events. For rollback restore the runtime and launchd files together.

**S24 Ultra v26, 2026-12-16.** Only the phone tool and launchd cache changed
in the 32-file backup set. The native kernel was identical. The owner saw
the catalog load again. App Store logged two completed configuration loads
and 12 completed URL tasks. SAPD recorded eight successes with no failures.
There was no H2 respawn loop. Purchases, sign-in and protected playback
remain unverified.

**Version 27.** On the native iPhone, Settings could check space and select
27.3 but `softwareupdateservicesd` failed to load the update component with
`MobileSoftwareUpdateErrorDomain` 7. Launchd could not find
`com.apple.mobile.softwareupdated`. Restore that stock listener on demand
by default. Preserve the firmware's program, user and transaction settings,
omit its boot and cleanup triggers and respect later explicit disables.
On the [S24 Ultra](native-runtime.md#native-iphone-software-update), the
only launchd changes from v26 were the restored job and removal of its
disable override. The manual 27.3 request on 24B156 completed fetching
the update. Installation preparation failed at the root media lookup.

On the default V54 root, the updated phone tool restores a missing stock job during
`oneios-tool phone ikernel prepare-v54` when the runtime manifest changes. It clears the
old true override only on restoration. Later explicit disables survive.
For an existing 24B156 iPhone root run `oneios-tool phone ikernel sync-v54` with iOS stopped.
The migration reads the firmware's original launchd cache, retains local job edits and
leaves Watch and macOS policy unchanged. The fresh and migrated
job tests passed. An enabled local [SAPD kit](sapd.md#native-ikernel) adds a session-only
`org.oneios.sapd` job on native iPhone takeover. The installed launchd cache stays unchanged.

**Version 35 (`p1-2-v35`, 2026-12-30).** Keeps the stock
`com.apple.fairplayd.H2` job in the native launchd cache on demand instead of
deleting it on fresh roots and v24/v25 upgrades. The job registers
`com.apple.fairplayd.versioned` and `.xpc`; the injected
`liboneios-fairplay.dylib` companion handles an early H2 exit with the
fast-fail MIG serve loop (the 24C69 on-demand instances return from `main()`
in 0-22 ms and launchd pushes respawns out by 10 seconds, so without the
fast-fail the requests racing the exit are lost and every Apple-auth flow
stalls at loading). An explicit `disabled.plist` entry for
`com.apple.fairplayd.H2` is preserved, and local H2 job replacements are left
alone. `com.apple.lskdd` stays disabled because it exits 92 in a one-second
loop without SEP. Host-tested only, no protected playback claim: the
installed-app on-the-fly decryptor (`fpdec` and `oneios-anisetted`) decrypts
Mach-O pages from SINF/SUPF through `/dev/oneios_fp`; it has no FairPlay
Streaming/CKC key path, so this restores the Apple Music/AMS FairPlay service
and device-identity reachability rather than streaming key decryption.

**Version 34 (`p1-2-v34`, 2026-12-30).** Restores `com.apple.findmy.findmylocated`,
`com.apple.icloud.findmydeviced`, `com.apple.icloud.searchpartyd` (AirTags / Find My items), and
`com.apple.cloudpaird` (`audioaccessoryd`, hosting `com.apple.BTServer.cloudpairing`,
`com.apple.AudioAccessoryServices`, and `com.apple.HearingModeService` for AirPods MagicPairing and LE proximity)
strictly on demand via `RESTORE_ONCE` (no `RunAtLoad`, `KeepAlive`, or `LaunchEvents`; kept disabled on Watch OS,
while `com.apple.accessibility.heard` stays disabled). Existing iPhone roots migrate automatically on
`fwprep job` or `sync_ikernel_daemons`. Host-tested in `oneios-fwprep` (`54 passed`); phone boot pending.

#### Apple Music subscription lookup on the S24 Ultra

On 24C69 on 2026-12-30, separate sessions showed different failures. In an
earlier session Music received HTTP 403 responses. A subsequent session
reported no network route (`NSURLErrorDomain -1009`). Neither observation
identifies a specific track or license request.

In the 03:00:13 UTC session, `itunescloudd` reported an
expired token and declined a repeat silent sign-in after a recent attempt
(`ICError -7402`). At 03:00:17 it could not determine cloud capabilities
(`-7901`). At 03:01:20 and 03:02:25, subscription status failed with
`ICError -7403` and underlying `AMSErrorDomain 100` (authentication failed).
The same entries list two related errors. The account state did not allow
password reuse (AMS 2), and authentication failed for an unspecified reason
(AMS 0). At 03:01:20 `appstored` reported no cached subscriptions and
returned zero entitlements after the error. That result cannot establish
whether the account has a subscription.

Run `oneios-tool ioslog appleid ioslog.txt xnuhost.log` on one capture at a
time. The 03:00 capture has no Music process records. It establishes a failure
during subscription lookup and leaves the cause of the rejected session open.
It cannot confirm a missing request header or a FairPlay playback failure.

At 07:13:41 UTC the same phone reported an enabled individual subscription after
a library token change. Eight MusicKit responses returned HTTP 403 (40300).
Device registration returned HTTP 500 twice. Each time the cloud library
coordinator reported error 2022 and disabled sync with reason -3. These were
separate requests. The first 403 preceded the first registration failure.
The first change left URL session headers and media-token selection to iOS
in Music and `itunescloudd`.

The next 24C69 boot reached Music and Search. At 07:26:59 UTC AuthKit reported
server throttling (`-7120`). At 07:27:01 device registration declined another
silent authentication (`-7402`) and Cloud Library disabled sync. Six MusicKit
requests still returned 40300. This change did not establish playback.

In the 07:44 session, `phone pull-log --native --dyld-cache MAIN` recovered the
MusicUI and iTunesCloud records for 24C69. Home's `ListenNowPageIntent` received
HTTP 403 on the recommendations endpoint, while catalog suggestions got 200.
At 07:52:02 UTC, enabling the library started device registration. The service
returned HTTP 200 with a “Sign-In Required” dialog. After two retries, iOS
declined another silent sign-in and disabled sync. At 07:52:18,
`itunescloudd` reported `isAppleMusicSubscriber=1, cloudLibraryIsOn=0` even
though Music logged “Successfully enabled Cloud Library”. Check the resulting
library state before treating that message as success.

The [Apple ID library](sapd.md) now runs its Store/Music role in `Music` and
`itunescloudd` with native iOS User-Agent preserved for `buylite.itunes.apple.com` /
`/buy/v1/confirmBuy`, `client-api.itunes.apple.com`, `buy.itunes.apple.com/commerce/...`,
`genius-*.itunes.apple.com`, `librarydaap.itunes.apple.com`, and `xp.apple.com`,
while aligning `-[ICDeviceInfo fairPlayDeviceType]` (`dt:1`), `+[ICADIUtilities]`
Type-2 AMD headers, and store GUID.

Verified on the S24 Ultra (`SM-S928B`, iOS 27.3 `24C69`, 2026-12-30):
- **App Store:** Strava (`com.strava.stravaride`) Get -> Install reaches native
  authorization without the "not compatible with your Mac" rejection.
- **Apple Music browsing and Cloud Library:** Home, New, Radio, Search, Cloud
  Library (`cloudEnabled=YES`, Saga DAAP sync complete, `MediaLibrary.sqlitedb`
  populated to 4.43 MB), Playlists (`Favourite Songs`, `Internet Songs`,
  `Purchased Music`), and Favourite Songs load cleanly with zero `40300`,
  `ICFairPlayError`, or HTTP 403 errors.
- **Apple Music protected playback (hardware FairPlay boundary):** Subscription
  streaming (`subPlaybackDispatch`) and Radio `getTracks` fail with `ICError -7500`
  (`MPCEnginePlayerError Code=20 "Lease prevention error"`,
  `AVPersistableContentKeyRequest CoreMediaErrorDomain -19152`,
  `SonicKit.FairPlay.Error Code=10`). One OneiOS-side cause was traced and fixed
  from the 24C69 boots: `fairplayd.H2` looked the FairPlay driver up as
  Apple's virtual-platform class (`IOProviderClass = AvpFairPlayDriver`), found
  no service (the native iKernel published only
  `com_apple_driver_FairPlayIOKit`) and exited before opening a user client —
  `runtime/ikernel/src/iokit/fairplay.rs` now publishes the `AvpFairPlayDriver`
  spelling beside the main service, matching the hosted 0118 bridge. Evidence
  line: `appleid: fairplayd.H2[188] IOKit lookup failed: no service:
  ...AvpFairPlayDriver...` (gone after the fix). The daemon still returns from
  `main()` in 0-22 ms per on-demand spawn (launchd pushes respawns out by 10
  seconds), so `liboneios-fairplay.dylib`'s early-exit fast-fail fallback stays
  armed: releasing the ports on those exits loses the requests racing them
  (every Apple-auth flow stalls at loading — App Store, Music, AirPlay), while
  the instant `KERN_FAILURE` lets the Apple ID shim's dt:1 fallback recover.
  Protected playback itself still needs a phone boot to verify against Apple's
  servers. DRM-free Purchased Music
  redownload (`downloaddispatch.itunes.apple.com/r/redownload`) asks to confirm
  the Apple Account password (`MZCommerce.ASN.Redownload.BadPasswordToken_message`)
  when the session only has a silent PET cookie without a cached `passwordToken`.

### Chrono startup on V54

On S24 Ultra Boot 27, chronod aborted during early display enumeration
before the first Vulkan frame and then restarted. The installed 24B156
job already had RunAtLoad set to false. Boot 28 used the same launchd
cache hash and did not reproduce that abort in the first minute.
Removing RunAtLoad does not address this race. Keep the stock widget
services, event triggers and restart policy intact.
The first native launch waits for the first BackBoard swap for up to 18 seconds
on GPU-backed 24B156 and 24C69 iPhones. The 24C69 wait ends without restarting
BackBoard. See [Chrono startup](native-runtime.md#chrono-startup-on-native-iphones).

### Native extension exits

On S24 Ultra Boot 31 (24B156, 2026-12-14), `PassbookWidgetsExtension-iPhone` exited with
`host signal 9` at 317174.398 and 317187.529 (guest PIDs 133 and 158). There was no
matching `ikernel: jetsam:` line or further Passbook exit through 317761.117. This was
a pair of startup exits. The old log cannot identify the sender or establish whether
the extension timed out. Boot 26 separately recorded a pressure kill of PID 184 at
memory level 7.

Native iKernel now retains the first successful SIGKILL request through reaping.
After waitid confirms the signal, the parent can read the fixed namespace, code and
flags through `PROC_PIDEXITREASONBASICINFO` and `PROC_PIDEXITREASONINFO`. Variable
kcdata is unavailable. Direct requests use one bounded pidfd wait where supported.
Widget policy and memory thresholds are unchanged.

S24 Ultra Boot 32 recorded `SIGKILL requested by guest pid 26 (runningboardd)
namespace 20 code 0x3e9` at 318038.334 and 318051.501 for the two Passbook
widget instances (PIDs 127 and 158). This identifies the watchdog but does
not identify the call that timed out. Pressure kills retain the `ikernel: jetsam:`
line and unaccounted exits retain `ended without notice: host signal 9`.

### Native discovery and system services

The iPhone v19 policy introduced the stock on-demand `rapportd`, `deviceaccessd`,
`coreduetd`, `biomed`, `searchd` and [`intelligentroutingd`](port-handoff/media-routing.md)
jobs. The latter publishes the media route service queried by `mediaremoted`.
On 24B156, `searchd` owns
`com.apple.spotlight.IndexAgent`. Existing explicit disables of installed jobs
are preserved. Watch policy is unchanged. The [V54 update](building.md#6-on-the-phone)
restores jobs from the original cache and pairs the selected DNS helper with
the correct [DNS-SD owner](port-handoff/airplay-resolver.md). Boot 40 verified
the [pairing manager listener](port-handoff/airplay-services.md) and Bonjour discovery.

### Native Passbook widget services

The 24B156 widget uses `PKPassLibrary`, `PKAccountService` and FinanceKitUI's
`WalletCardsBalanceWidget`. Native preparation through v16 removed both jobs
that publish its seven declared PassKit and FinanceKit Mach services. Policy
v17 keeps `passd` and `financed` on demand on iPhone. It leaves Watch, NFC,
Secure Element, entitlements and watchdog policy unchanged. This does not
establish payment support.

For existing V54 roots, [sync with iOS stopped](building.md#6-on-the-phone).
Host checks passed with `cd tools/oneios-tool && cargo test -p oneios-fwprep -p oneios-phone`.
Offline migration of the saved Boot 26 cache with the stock 24B156 backup restored
only these two jobs, matching fresh preparation. A second run left the cache
byte-identical. S24 Ultra Boot 33 installed that cache. The Passbook widget, passd and
financed retained their process IDs across an 84.7 second AOD cycle. Neither Boot 32
watchdog kill recurred in the first four minutes. The log showed no NFC retry loop.
This does not establish payment or account functionality.
