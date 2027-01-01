# Guest layout and daemon policy

[iOS userland](userland.md)

- [1. How to run it](#1-how-to-run-it)
- [2. Layouts](#2-layouts)
- [3. The tweaks](#3-the-tweaks)
- [4. Daemons: keep, idle, replace, disable (`userland/config/daemons.toml`)](#4-daemons-keep-idle-replace-disable-userlandconfigdaemonstoml)

## 1. How to run it

The image build runs it (`oneios-tool build image` calls the userland hook, hook API 1 of
`docs/image-format.md` section 6). Since 2026-11-21 the tweaks are Rust, `oneios-tool image tweaks` (crate
`tools/oneios-tool/crates/oneios-tweaks`, the port of `userland/roottweak` and `userland/image-hook`; the same seed
and overlay byte for byte: `tools/oneios-tool/README.md` "image tweaks"), and the builder runs that hook by default;
on the phone the OneOS app runs the same code (`oneios-tool serve`, request `tweaks`). By hand:

```sh
oneios-tool image tweaks apply --root OS_TREE --data DATA_TREE --out OUT   # --layout sealed; --scale 2 for the 2x UI
oneios-tool image tweaks apply --root-image out/image/24A446/os.img --data DATA_TREE --out OUT   # the OS volume without a mount
oneios-tool image tweaks daemons                                           # the daemon policy as text
oneios-tool image tweaks cdhash FILE...                                    # CDHash of signed Mach-O files
oneios-tool image tweaks boot-check --data DATA_VOLUME [--root OS_TREE]    # after a boot: section 10
cargo test --release --manifest-path tools/oneios-tool/Cargo.toml -p oneios-tweaks   # the root tweaks' 38 cases
userland/tests/host.sh                                                     # the guest helpers' C, built for this machine
```

For a new iOS 27 camera image on which HEIC/HEVC capture is not usable, pass
`oneios-tool build image` the separate arguments
`--tweak-arg --camera-most-compatible`, or pass `--camera-most-compatible` directly to
`oneios-tool image tweaks apply` with `--camera-plugin DIR`. This seeds Camera's Most Compatible
(JPEG/H.264) preference only if the guest has no saved format, and prevents CameraUI's first-launch
migration from undoing the seed. It is available for 24A446, 24B156 and 24C69. It does not change
encoder capabilities, fix a preview or capture-graph failure, or modify a live Data store.
The interoperability idea is from [iDroid #231](https://github.com/tiann/iDroid/pull/231).

The Python original (`userland/roottweak`, `userland/tweak`, `userland/image-hook` and its tests
`test_roottweak.py`, `fakeroot.py`) was deleted on 2026-11-21 (the owner's decision: no Python of ours in the
repository), after the port gave the same seed and overlay byte for byte; `roottweak` in this document now means
`oneios-tool image tweaks` (its commands and options are roottweak's). The guest helpers' host tests
(`test_helpers.py`, 11 cases) are `userland/tests/host.sh` since the same day: POSIX shell, the same cases (89
checks), CI runs it with the other `*/tests/host.sh`; the seed archives it unpacks are written by `oneios-tool debug
mktar`, the bytes Python's tarfile wrote for the old test. The config
(`userland/config/*.toml`) is read from the checkout by build.sh (`--repo`), and built into the binary for the
phone: rebuild the tool after an edit there.

Output in `OUT` (the hook puts it in the image set's `overlay/userland/`):

| File | For | Content |
|---|---|---|
| `boot-contract.json` | booter, kernel | device tree identity, display, launch policy, mounts, kernel features (section 6) |
| `xnuhost.conf` | xnuhost | `scale=3` or `scale=2`: the UI scale this image was made for (section 5.1) |
| `owner-trust.json` | kernel build | CDHashes of our own binaries for the owner trust cache; `oneios-tool phone addon` adds a boot addon's CDHashes to the staged one (hosted 0090) |
| `tweaks.manifest.json` | image build | every path changed, with the owner and mode the guest needs |
| `report.txt`, `report.json` | people | one line per item: `applied`, `kept`, `not-found`, `off`, `contract` |

The build is not root, so owners are recorded, not set; the hook writes them to `$ONEIOS_OWNERS`.
A second run over the same trees changes nothing. A preference file that is not a property list stops the
run instead of being written over. A root of a build the device profile lists in `[builds]` (`userland/config/device-iphone18,2.toml`:
`"24A446" = "27.0.1"`, `"24B156" = "27.2.1"`, `"24C69" = "27.3"`) with that ProductVersion is taken as the profile's ("kept",
a line that says which); [device] version stays the first one's. 24B156's IPSW device tree for v54ap differs from 24A446's
in four values none of which this profile states [F: `xnuloader-inspect adt` of both]. Any other root that is not listed is refused (`--any-version`), except iOS 16.5
(20F66), the Galaxy A56's userland (docs/a56.md, 2026-11-23): its tweaks apply with a line that says so, and its
`xnuhost.conf` carries the 16.5 boot arguments (the 16.5 shims, `oneios-gpu-metal=0`, and since 2026-11-23
`oneios-mac-exec-skip=mediaserverd,TVRemoteConnectionService`, kernel 0073), the keybagd fixup (only for 20F66's own
`keybagd`, by its SHA-256) and the QuartzCore vsync fixup. Since 2026-11-24 its boot arguments also carry hosted 0103-0105's switches
(`oneios-hid16=1`, configd's `oneios-grant`, `oneios-ls-keep=3`) and `oneios-disable-jobs` with the other A56 fork's idle
jobs (suggestd, spotlightknowledged, corespotlightservice, siriknowledged, tipsd, gamed, followupd, tailspind) beside
0053's three; xnuhost adds the same words to an older 20F66 image ([booter.md](booter.md), "iOS 16.5's kernel switches"). On the 20F66 root of 2026-11-23 the report says 6 launchd jobs
disabled (most of the policy's labels are not in 16.5) and no jetsam properties for V54 (the root has D22's).

## 2. Layouts

| | `sealed` (default, what image-build ships) | `rw` |
|---|---|---|
| OS volume | Apple's image, unchanged, hash-checked. Nothing is written to it | a root we write ourselves |
| Model | UniXNU: verified root, original trust caches | iOSPlus10 and vphone: edited launchd cache |
| Tweaks land in | the Data seed (`/private/var`), `overlay/`, the boot contract | the root as well |
| Needs from the kernel | the launch policy and mounts of section 6 | `launchd_unsecure_cache=1` |

`rw` exists because it is the only way to change what a sealed root cannot (section 4, last column). It is
tested on the fake root and not used by the image build.

## 3. The tweaks

The staged-app tweak exposes stock bundles under `/Applications`. During an iOS upgrade, Apple's System
App Migrator also needs its writable staging directory on Data. Hosted patch 0123 provides that directory
when an upgrade is requested. The desktop GUI and CLI can also request a LaunchServices cache rebuild using
the visible stock bundles. See the [system app upgrade and recovery steps](building.md#system-apps-after-an-ios-upgrade).

Sources: **UniXNU** = https://github.com/UniXNU/UniXNU, **droidvm** = https://github.com/Droid-VM/UniXNU-droidvm,
**ownervisor** = https://github.com/Droid-VM/ownervisor, **iOSPlus10** = https://github.com/akshaynexus/iOSPlus10
(with ios-sweet's tools it vendors), **vphone** = vphone-android (`android/vphone-native`, `android/create/installer`)
and vphone-cli 2.14.2's `Research/Guest` notes, which were measured on iOS 27.0/27.0.1 guests.

| Tweak | What it does | From |
|---|---|---|
| `version` | Reads the build from `SystemVersion.plist`; refuses another iOS version | - |
| `launchd-jobs` | Disables the jobs of the daemon policy (section 4): `db/com.apple.xpc.launchd/disabled.plist` = `{label: true}`, root:wheel 0644, with the empty `disabled.migrated` beside it. Labels the root does not have are reported, not written (the real root has all 142). launchd reads the file once per boot, after the boot task `finish-demo-restore`, and only when uid 0 owns it and neither group nor others can write it (read in `/sbin/launchd` of 24A446; section 10). `rw`: also takes them out of `System/Library/xpc/launchd.plist` | vphone-cli `GuestServiceProfile.swift`, `service_trimming.md`; droidvm `package/DroidVMLaunchPolicy.c`, `scripts/seed-data-disable-jobs.py`; UniXNU `scripts/check-launchd-watchdog-policy.py` (launchd honours the file only when root owns it) |
| DisableAllowed | iOS 27 marks some jobs `DisableAllowed = false` in `com.apple.jetsamproperties.V54.plist`; launchd runs them although disabled. `sealed`: the affected labels are named in the report and the contract, and the hosted kernel answers it (0098, `oneios-disable-allowed`, 2026-11-24): before launchd it renames the mark in a copy of the plist that 0031 shows over `/System/Library/LaunchDaemons`; 24A446 marks 19 jobs, osanalyticshelper among them, which ran at 31-85 % of a CPU although disabled (session of 2026-11-24 01:17). `rw`: the mark is removed | vphone-cli `service_trimming.md` "iOS 27 and DisableAllowed" (`patch-jetsam-disable-allowed`) |
| Jetsam limits | Metal-using daemons (`com.apple.iconservices.iconservicesagent`, `com.apple.MapKit.SnapshotService`) exceed iOS's stock 15 MB per-process daemon limit once `NativeAdrenoMetal` + Turnip load (`JETSAM_REASON_MEMORY_PERPROCESSLIMIT` kills at 16–29 MB in v0.1.44/v0.1.46 phone logs). `daemons.toml` `[[jetsam]]` raises their `ActiveSoftMemoryLimit` and `InactiveHardMemoryLimit` floors to 128 MB: on `sealed` roots via the iOS 27 Supplemental cryptex jetsam overlay at `oneios/preboot/Cryptexes/Supplemental/System/Library/JetsamProperties/com.apple.jetsamproperties.cryptex.plist` (root:wheel 0644; exposed at `/private/preboot/Cryptexes/Supplemental/...` by hosted 0004's union mount and recorded under `launch_policy.jetsam_overrides`); on `rw` roots in-place in `com.apple.jetsamproperties.*.plist` without lowering higher stock values | phone v0.1.44/v0.1.46 `ioslog.txt`; iOS 27 `SupplementalJetsamProperties` |
| `launchd-crash-policy` | `rw` only: `_PanicOnCrash` renamed, `RecoverOnCrash` removed for backboardd, SpringBoard, configd, runningboardd, so a crash loop does not restart the guest during bring-up | iOSPlus10 `scripts/laurel/ios26-root-spec.py`, `docs/laurel_sprout/ios26-backboardd.md` |
| `host-services` | Places `/private/var/oneios`: `bin/` (helpers), `services.d/*.conf`, `enabled/`, `identity.expect`. `sealed`: the kernel starts `bin/oneios-init`. `rw`: a launchd job `com.oneios.init` | ownervisor (the manager outside launchd), droidvm `add-ownervisor-data.py`; job keys from iOSPlus10 `scripts/net/root-add-ssh.py` |
| `metal-plugin` | Places a built plugin bundle with `<Name>.clients` (who gets the device) and `<Name>.publish`. `sealed`: `/private/var/oneios/addons/Extensions`, shown over `/System/Library/Extensions` by a kernel bind mount. `rw`: in `/System/Library/Extensions` | UniXNU `scripts/add-gpu-plugin-data.py`, `patches/xnu-12377/zzy-native-gpu-addon-mount.patch`; droidvm `build-droidvm-data-seed.py` (client list); iOSPlus10 `scripts/laurel/root-add-metal-ios26.sh` |
| `camera-plugin` | Places the capture plug-in (`userland/camera/build.sh`, `--camera-plugin DIR`) where CMCapture 27 loads it for the kernel's `AppleH9CamIn`. `sealed`: `/private/var/oneios/addons/MediaCapture/H9ISP.mediacapture`, shown over `/System/Library/MediaCapture` by hosted 0056 (`addon_mounts`). `rw`: in `/System/Library/MediaCapture`. Its CDHash goes to the owner trust list; the contract's `camera` says what the kernel must publish | read in CMCapture of the 24A446 cache (`fcc_probeCameraDriverService`, `FigCaptureGetCaptureDeviceCreateFunction`); HakiOS/iOSPlus10 for the device object |
| `app-cryptex` | `sealed`: nothing copied; the contract asks the kernel to mount the image set's `app.img` at `/private/preboot/Cryptexes/App`. The kernel answers `FSIOC_AUTH_FS` for that mount, so its programs pass AMFI's launch constraints (`0032-app-cryptex-authenticated.patch`). With `--appos DIR` the files are carried on Data as droidvm does | droidvm `scripts/add-app-cryptex-data.py`, UniXNU `zzyb-native-cryptex-os-view.patch` |
| `staged-apps` | The removable system apps stay in `/private/var/staged_system_apps`; the kernel shows them in `/Applications` (hosted `0035`: on unless `owner-staged-apps=0`; before it nothing did, and the phone's Home Screen was empty). `rw`: moved there | droidvm `ipados27-bringup.patch` (owner-staged-apps); iOSPlus10 `scripts/ios16/root-finish.sh` |
| `preferences` | Section 3.1 | see there |
| `data-layout` | `containers/{Bundle,Data/System,Shared/SystemGroup,Temp}`, `keybags` (0700, empty), `mobile/tmp`, `tmp` (1777), `run`, `vm` (root 0755: XNU's compressor swaps to `/private/var/vm/swapfileN` and never makes the folder; without it every swap file failed, 2026-11-12; an older store gets it from the kernel, hosted 0057); logd's stores `db/{diagnostics,uuidtext,diagnostics/timesync}` with `.migrated`, owner 272. Removes a MobileGestalt cache carried in the seed | UniXNU `scripts/make-data-seed.py`, `prepare-owner-data-fixture.py`; ios-sweet `mkiosroot.sh`, `sweet-root-tweaks.py`; iOSPlus10 notes (stale cache) |
| `keybag` | Off: `keybags/` stays empty, which is what the kernel's key store expects (`kernel/patches/oneios-hosted/keystore`: UniXNU's AppleKeyStoreState, system keybag handle 0 always loaded, no passcode; launchd's keybag task then ends with `DONE MKB_INIT`). `--plain-keybag` writes ios-sweet's plain `systembag.kb` for a kernel that reads one | UniXNU `scripts/probe-keybag-bypass.py`; ios-sweet `mkiosroot.sh` |
| `feature-flags` | Both layouts: `CoreLocation/CLAutoCohort` off in the Data volume's override `preferences/FeatureFlags/Domain/CoreLocation.plist` (XML, root 0644; `/Library/Preferences/FeatureFlags` on the guest, read after the root's defaults): with CoreLocation's automatic cohort queues locationd crash-looped, 17 times a session (pc 0 from `_dispatch_lane_serial_drain`; `kernel/patches/oneios-hosted/README.md`, 0048). Cost: locationd's silos keep their own queues. A Data store made from an older seed gets the entry from the kernel (hosted 0048). `rw` only: ExtensionKit `enforce_xpc_cache_code_signing` off, or installd and lsd refuse every app extension once the extension cache's signature no longer holds | vphone-cli `patch-locationd-cohorting` (iOS 27); droidvm `PROGRESS.md` 11-02 (Cohort:0 queue); iOSPlus10 `scripts/ios16/root-tweaks-extra.py` |
| `identity` | Writes the device tree identity and the display into the contract; checks the root has jetsam properties for the target type | UniXNU `docs/guide/mobilegestalt.md`; droidvm `ipados27/scripts/make-droidvm-adt.py` |
| `kernel-features` | `sealed`: lists what the kernel must do, by UniXNU's switch names | droidvm `package/DroidVMBootArgs27.c`, `ipados27/board.toml` |

### 3.1 Preferences (`userland/config/prefs.toml`)

Written as files before the first boot (mobile's 501:501 0600). `--no-GROUP` leaves a group out.

| Group | Domain: keys | Why | From |
|---|---|---|---|
| setup | `com.apple.purplebuddy`: SetupDone, SetupFinishedAllSteps, SetupVersion 11, daemonizeNeedsToRun false; `.notbackedup`: the seven mini-buddy flags false; `com.apple.managedconfiguration.notbackedup` | Lock screen instead of Setup Assistant | UniXNU `scripts/seed-data-skip-setup.py`; vphone-cli `setup_assistant_skip.md` (the three keys alone give the home screen on 27.0) |
| migration | `com.apple.migration`: LastSystemVersion = build, DMUserDataDisposition, DMLastMigrationResults | Initial seed records its build. Carrying an existing store to a new build still runs iOS data migration. | UniXNU; iOSPlus10 `ios26-root-spec.py` |
| watchdogs | `com.apple.springboard`, `com.apple.frontboard`, `com.apple.PosterBoard`: `BKNoWatchdogs = true`, `FBLaunchWatchdogScale = 4.0`, and `FBLaunchWatchdogExceptions` (`com.apple.purplebuddy` on SpringBoard, plus `com.apple.WallpaperKit.CollectionsPoster`, `com.apple.MercuryPoster`, `com.apple.NanoUniverse.AegirProxyApp.AegirPoster`, and `com.apple.Posters.WeatherPosterApp.WeatherPoster` = 100.0 on all three); since 2026-12-08 also `BKNoWatchdogs = true` in mobile's `.GlobalPreferences` (24B156's `-[FBProcess _shouldWatchdogWithDeclineReason:]` reads it with `CFPreferencesGetAppBooleanValue(..., kCFPreferencesCurrentApplication)`, whose search ends in the global domain; the PosterBoard file alone left 65-76 scene-create kills a first boot on two S25 Ultras, issue #121; a Data store made from an older seed does not get it) | Slow first launches and Lock Screen poster scene creation are not killed: SpringBoard ignored `scene-create` 10 s watchdogs because of `BKNoWatchdogs`, whereas `PosterBoard` had no preference file and killed `CollectionsPoster` 5x with `0x8BADF00D` (v0.1.44/v0.1.46 phone logs, 2026-11-28), and `AegirPoster` (Astronomy) / `WeatherPoster` hit 10 s `0x8BADF00D` `scene-create`/`scene-update` kills in S24 Ultra boot11 (2026-12-06) | UniXNU; vphone `prefs.rs` (scale 4); iOSPlus10 (scale 3, and why not 20); phone v0.1.44/v0.1.46 & boot11 `ioslog.txt` |
| awake | `com.apple.springboard`: SBDisableAutoDim, SBDontDimOrLockOnAC, SBDisableIdleSleep, SBMinimumLockscreenIdleTime | The screen stays on while input may not work yet. `--no-awake` once it does | UniXNU `--no-auto-dim`; vphone-cli `lock_screen_idle_timer.md` (27.0: the lock screen goes dark after 6 s) |
| coreanimation | CAEnableDeepFramebuffer, CAEnableFramebufferCompression, CAEnableIOSurfaceCompression false in `com.apple.backboardd` and `.GlobalPreferences` of mobile and root and in the any-user file; CAEnableMedina false in `com.apple.coreanimation` | The render server otherwise picks a 10-bit compressed framebuffer the host cannot show; with Medina on, SpringBoard aborted on the camera-indicator layer | UniXNU `add-gpu-plugin-data.py`; vphone `prefs.rs`; droidvm `build-droidvm-data-seed.py` |
| dictation | `com.apple.assistant.support`: `Offline Dictation Status` = `{}` | AssistantServices caches the installed offline dictation languages of this key and posts "availability changed" each time it fills the cache; with no value (assistantd, which writes it, is disabled) the cache stays nil and the keyboard dock asks again on each post: a main-thread loop in every app with a keyboard when there is no network (Spotlight 105% and no keyboard, Settings busy 389 s while typing, 2026-11-22). A store from an older seed gets it from the kernel (hosted 0083). `--no-dictation` leaves it out | read in AssistantServices and UIKitCore of 24A446 (`kernel/patches/oneios-hosted/README.md`, 0083) |
| visuals | `com.apple.Accessibility`: ReduceMotionEnabled, EnhancedBackgroundContrastEnabled | Only with `--lighter-visuals`, for CPU rendering | vphone `prefs.rs` |

The 24A446 → 24B156 upgrade on S24 Ultra stopped while AirTraffic loaded the AirFair media sync bundle.
Hosted 0122 adds an opt-in deadline for AirFair's synchronous Mach calls inside the migration wrapper.
With `oneios-airfair-deadline=1`, the real server can complete each request and a stalled call returns a normal
Mach timeout. iOS continues to own the migration and its results. See the
[baseline, timings and next-boot proof lines](migration-24b156-2026-12-04.md).

Not ported, with the reason: droidvm's `BKForceMirroredOrientation=portrait` (for an iPad display that does not
rotate its scanout); iOSPlus10's jetsam floors, Bold Text, InterfaceNamer timeout, status-bar provider,
CA_HEARTBEAT_RATE, MediaToolbox recorder and activation data ark (each works around its own kernel's missing
piece, or edits a file of the OS volume; the first boot's log decides which return); the Mi A3 shared-cache
lowering and PAC stripping (the S24 Ultra has PAC: board note of 2026-11-10).

### Ultra Dynamic Island on native iKernel

On supported Galaxy Ultra profiles with 24B156, the [SpringBoard tweak](../userland/ultra-island/README.md)
applies the companion's settings to the two sensor covers and optional primary view. Off hides idle
content with a transparent mask so SpringBoard can complete opacity transitions. Privacy indicators
always keep stock presentation. Live Activities expand unless the user disables expansion. Punch Dot
changes compact geometry and Standard restores the stock layout.

[S24 Ultra boot 40](port-handoff/island-boot39.md#boot-40-on-s24-ultra) confirmed discovery of both
covers and exposed repeated opacity updates after charging dismissal. The [Punch Dot follow-up](../userland/ultra-island/README.md#idle-container-and-the-frame-rate-assertion-loop) kept the idle primary at stock geometry when a compact sensor cover was attached. It reduced measured post-drag SpringBoard CPU on the S24 Ultra. Off remains host-tested only.

## 4. Daemons: keep, idle, replace, disable (`userland/config/daemons.toml`)

The file holds every label with its reason; `roottweak daemons` prints it. Summary:

| Class | Count | What | Where it was measured |
|---|---|---|---|
| keep | 59 | Never disabled: the boot chain (SpringBoard, backboardd, runningboardd, lsd, containermanagerd, cfprefsd, notifyd, configd, powerd, securityd, AMFI, keybagd, mobileactivationd, logd, cryptexd, ...), installs and debugging, and the jobs that make things worse when off: sleepd, CommCenter and its helpers, cloudd, nanoregistryd, siriactionsd, passd, financed, generativeexperiencesd, bluetoothd, navd (2026-11-22: the Maps widget reconnects to it with no back-off), duetexpertd (2026-11-23: PosterBoard's Add New Wallpaper gallery waits on it), email.maild (2026-11-29, out of group base: without it MobileMail's EMRemoteConnection retried without end, about 300,000 log lines in one session on YumikoHayamato/OneiOS take18; a store from an older seed gets it enabled by the kernel, hosted 0092) | vphone-cli `neverDisable`, iPhone guest, iOS 27.0; vphone-android `services.rs`; droidvm (bluetoothd) |
| idle | 11 | Run without their hardware and must rest: CommCenter (no baseband node), bluetoothd (virtual transport), cameracaptured, locationd, keybagd (key-store stand-in), biometrickitd, thermalmonitord, wifid, audiomxd | reasons per label in the file |
| replace | 5 | Disabled; the host does the job: watchdogd (no watchdog device; the switch has its dead-man timer), the four OTA jobs (updates are a new image set) | UniXNU `docs/guide/skip-setup.md`; droidvm |
| group base (off by default since 2026-11-23) | 109 | Siri and intelligence, Find My, Wallet/NFC/SE, Watch, Home, Maps background, iCloud and iMessage sync, ads, accessory firmware (its 16 analytics and telemetry jobs went to the group telemetry): they run; `--group base` disables them again | vphone-cli `base27`: -29 % memory, -26 % idle CPU, -60 % idle writes, "no feature lost" (not so here: the wallpaper gallery, `kvsd`, Mail's and the widgets' services were missing on the phone, 2026-11-23) |
| groups extra and signin (off by default since 2026-11-23), disable: hardware | 4 + 2, 1 | momentsd, coreduetd, modelcatalogd, mstreamd and the sign-in prompts run; aned (no Neural Engine) stays disabled. fairplayd.H2 runs since 2026-11-23 (the owner: App Store apps need it; it left the hardware group's list in the same change and runs by its own job default - daemons.toml's hardware-group note) and exit(0)-loops without reaching the FairPlayIOKit bridge (2026-12-04, section 4a) | vphone-android; droidvm `DroidVMBootArgs27.c`; iOSPlus10 |
| disable: loops | 3 | aonsensed and prngseedd (respawn loops, 2026-11-22: section 11); axassetsd: it lists the speech synthesis audio units (SiriAUSP, MacinTalkAUSP, MauiAUSP, KonaSynthesizer), which were started four at a time and killed by SIGKILL 3-4 s later, still in dyld, every 8-10 s; their corpses filled the kernel's limit. Cost: Accessibility's downloadable assets. A Data store from an older seed gets it from the kernel (hosted 0053) | this phone, 2026-11-12 (`kernel/patches/oneios-hosted/README.md`, 0053) |
| disable: telemetry (on by default since 2026-11-23) | 18 | osanalyticshelper (out of keep) and its second job osanalyticshelper.agent (its "agent-init", started by a Trial notification after the network comes up: with only the first disabled it still ran at 15-49% of a CPU, 2026-11-23 20:23; hosted 0094) and the analytics, telemetry and diagnostics uploaders of vphone's base list (analyticsagent, audio, ecosystem, geo, input and wifi analytics, wirelessinsightsd, cloud, hang, USB and SQLite telemetry, diagnosticextensionsd, diagnosticspushd, symptomsd-diag, rtcreportingd, perfpowermetricd). In the session of 2026-11-23 18:24 osanalyticshelper used 55-103 % of a CPU for minutes after the Wi-Fi join (70895 page faults in 10.4 s of its 13.7 s), every guest CPU busy. ReportCrash stays: a crash still gets its `.ips` (OSALog with a writing block does not use the helper); nothing is submitted. A Data store from an older seed gets it from the kernel (hosted 0093, 0053's list; 0092's enable list no longer has them). Both osanalyticshelper jobs, diagnosticextensionsd and symptomsd-diag are `DisableAllowed = false` (row DisableAllowed above): on the sealed root launchd ran them although disabled until hosted 0098 (osanalyticshelper at 31-85 % in the session of 2026-11-24 01:17, with 0093 and 0094 in) | this phone, 2026-11-23 (`kernel/patches/oneios-hosted/README.md`, 0093) |
| off by default | store 2, fewest 8, bringup-26 9 | Each costs a feature or is unverified on 27; `--group NAME` | vphone; iOSPlus10 iOS 26 |

On [first V54 preparation](building.md#first-ikernel-switch-on-iphone182-24b156)
the runtime installs its Reims bundle, builds the native registry and identity,
and applies native launchd policy before publishing the root. OneOS also updates
existing default roots with a matching V54 DeviceTree on the next iKernel switch.
It stages the DNS and GPS executables, the audio driver and plist, and the ISP provider
with the DNS-SD job changes. The AirPlay clock default and Camera format only fill
missing choices. A HAL inventory failure retains the current camera profile.
The updater saves replaced files until the group is installed and rolls them back
on a write error. It writes the digest of the runtime checksum list last. A matching
digest skips the next update. An interrupted `.ikernel-guest-update` is preserved
for inspection. The manual guest kit is still used for optional Island controls.

Native iPhone roots keep `duetexpertd` and `mobileassetd` on demand for PosterBoard. The v14 launchd policy
preserves `com.apple.proactive.FaceSuggestions.xpc` and lets the MobileAsset service prepare DuetExpertCenter's
data vault. Both start on demand, following the [iDroid wallpaper fix](https://github.com/tiann/iDroid/commit/1fb39fb78295bc339d283f1c2b3d5c9e28b08e0d).
Older roots can migrate with
`oneios-tool phone ikernel sync-v54` using the stock cache backup. The watch policy is unchanged.
Host tests cover fresh and migrated caches. Boot23 recorded PosterBoard exits during display restarts,
but its host log did not capture the gallery lookup. Verify on the phone by opening Add New Wallpaper
and checking for a FaceSuggestions peer connection followed by `Pushing … descriptors to gallery controller`.

The v15 native iPhone launchd policy keeps `wifip2pd` on demand for AirDrop. It preserves the stock Mach service
definitions and removes the old disabled override. Firmware preparation and `oneios-tool phone ikernel sync-v54`
restore the job from the stock launchd cache on existing V54/V68 roots. Upgrading the v14 cache preserves local
job edits. The Wi-Fi driver advertises AWDL when the Wonder backend is available. The watch policy continues
to disable the job.

On existing native V54 roots, `oneios-tool phone ikernel sync-v54 --oneios-app DIR` installs the
guest companion. SpringBoard layout updates append one page if the app is absent from a saved
layout. A second sync leaves an existing icon in place, including in the Dock or a folder. The
command preserves the plist format and file permissions and skips a layout that changed after
it was read. SpringBoard handles first-boot placement if no layout exists.

27 labels are disabled by default since the evening of 2026-11-23 (the replace 5, aned, the loops 3, the telemetry 18; 9 that morning, 143 before: the owner asked for every job but the crash loops, then for analytics and crash-report submission off. A Data store from an older seed gets the other 118 enabled by the kernel, hosted 0092 through 0044's list, and the loops and telemetry disabled, hosted 0053 and 0093. Before that: axassetsd added on 2026-11-12, aonsensed and prngseedd on 2026-11-22, group `loops`; navd moved to keep on 2026-11-22: without it GeneralMapsWidget reconnected ~28000 times in one session, 54-103% CPU with geod and launchd beside it, and a store from an older seed gets it enabled by the kernel, hosted 0083 through 0044). analyticsd moved from base to keep on 2026-11-12: without it CoreAnalytics'
clients retry each synchronous send with a new connection (backboardd at 217% after a brightness change, on the
phone); a Data store made from an older seed gets it enabled by the kernel (hosted 0044). One open disagreement: droidvm disables **CommCenter** on the (Wi-Fi) iPad,
vphone keeps it on the iPhone because SpringBoard reconnects to it every second without it. It is kept. If
it crash-loops without a baseband, `--disable com.apple.CommCenter` (with its two helpers) is the fallback.

On a sealed root, a disabled job marked `DisableAllowed = false` may still run (launchd has the line
`Ignoring disabled state because DisableAllowed=false`). The iPhone's `V54` file marks the same five as
vphone's iPad guest of 24A446: analyticsd, OTATaskingAgent, diagnosticextensionsd, mobile.softwareupdated and
symptomsd-diag [F, the report of the real root]. In the PC boot of 2026-11-11 none of the five was started in
the 7 minutes after launchd came up, launchd logged no such line, and backboardd's lookup of
`com.apple.analyticsd` found no service; whether one of them starts later is [U].
