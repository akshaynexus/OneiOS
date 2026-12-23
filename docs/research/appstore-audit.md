# Native `iKernel` Apple Account & App Store Audit (`24B156` / `SM-S931B`)

**Baseline checkout:** `5ca05ecc` (`main`)
**Reference phone bundle:** `oneios-report-20261222-185352-300277768746023838.zip` (`SM-S931B`, `pa1q`, `SM8750`, Galaxy S25; runtime `0.1.114`, guest `iOS 27.2.1 24B156 format 1`, OneOS `versionCode 350`, **`engine=ikernel`**)
**Scope:** Native `iKernel` (`runtime/ikernel`, `runtime/xnuhost/src/ikernel_host`, `tools/oneios-tool/crates/oneios-sapd`, `tools/sapd/compat`, `userland/store`). Hosted XNU (`kernel/patches/oneios-hosted/*`) is intentionally left untouched.

---

## 1. Findings from the Samsung S931B `iKernel` Session Log

The attached phone report contains `summary.txt`, `redaction-manifest.txt`, and `xnuhost-session.log` (13,447 lines; no separate guest unified `ioslog.txt` was captured in this bundle). Five concrete root causes explain why Apple Account sign-in and App Store downloads could not complete in that session:

1. **No SAPD kit was staged on the phone (`xnuhost-session.log:28`):**
   - `ikernel: sapd: off (no staged SAPD kit in /data/image/kernel.kc.gpuaddon, /data/image/overlay/userland/sapd, or /data/sapd-kit)`
   - Phone-built `iKernel` sets have no `kernel.kc.gpuaddon`. Unless `oneios-tool sapd kit-fetch --out /data/sapd-kit` (or the OneOS app's SAPD kit fetch) stages `/data/sapd-kit`, `xnuhost` skips starting `sapd` and sets `ONEIOS_NATIVE_SAPD=0` (`runtime/xnuhost/src/ikernel_host/sapd.rs:64-156`, `runtime/xnuhost/src/ikernel_host/run.rs:797`).
2. **`IOPlatformExpertDevice` was missing from `IOService` on runtime `0.1.114` (`xnuhost-session.log:361,364,608,612,1028,7473`):**
   - `amsaccountsd[113]`, `akd[116]`, `appstored[119]`, `itunesstored[143]`, `Preferences[207]`, and `accountsd[29]` all failed `IOServiceMatching("IOPlatformExpertDevice")`.
   - Without `IOPlatformExpertDevice`, `AMSDevice` (`deviceGUID` / `serialNumber`), `AKDevice`, and `ISSDevice` obtain `nil` hardware identity fields.
   - Commit `3d066a8b` (landed after `0.1.114`) added `iokit::inject_platform_identity` (`runtime/ikernel/src/main.rs:628`, `runtime/ikernel/src/iokit.rs:283-408`), promoting `dt_root` (`device-tree`) into `IOPlatformExpertDevice` (`planes |= 1`). However, pre-existing `registry.bin` files still lacked in-memory healing for missing root `region-info`, `regulatory-model-number`, `model-number`, and `/product` `udid-version = 2` / `V54` `product-id`.
3. **`ctkd` `SIGTRAP` (`brk`) crash loop every 10 s + `Preferences` 105 s `0x8BADF00D` hang (`xnuhost-session.log:568..12747, 6375`):**
   - On `0.1.114`, `AppleKeyStore` selector `43` (`kAksRefKeyOperation`) returned `0` with an empty output struct, causing `ctkd` to abort at `pc 0x187eefa30` (`Unexpected aks_key_type 0`) 20 times during the session and stalling `identityservicesd` and `Preferences`.
   - Commit `381650dd` (merged to `main` after `0.1.114`) fixed `AppleKeyStore` selector `43` on phone profiles (`runtime/ikernel/src/iokit.rs`) to return `kIOReturnUnsupported`, unblocking software fallback.
4. **`com_apple_driver_FairPlayIOKit` is absent in native `iKernel` (`xnuhost-session.log:5023`):**
   - `ikernel: appleid: fairplaydeviceid[277] IOKit lookup failed: no service: <dict><key>IOProviderClass</key><string>com_apple_driver_FairPlayIOKit</string></dict>`
   - Hosted XNU has `OneiOSFairPlay.cpp` (patch `0118`), whereas `runtime/ikernel/src/iokit.rs` had **no** `FairPlayIOKit` service or user client. `tools/oneios-tool/crates/oneios-ioslog/src/appleid.rs:214` explicitly marks this as the Step 3 (`fairplay`) blocker on native `iKernel`.
5. **Even at `HEAD` (`5ca05ecc`), `liboneios-appleid.dylib` and its companion shims were never staged or injected on native `iKernel`:**
   - The published `sapd-kit-<VERSION>.tar.zst` (`tools/oneios-tool/crates/oneios-sapd/src/kit.rs:123-132`) already ships signed iOS `arm64e` Mach-Os for `sapd-ios`, `lib/libhakios-mescal.dylib`, `lib/libhakios-store.dylib`, `lib/liboneios-fairplay.dylib`, `lib/liboneios-appleid.dylib`, `lib/liboneios-activation.dylib`, and `lib/liboneios-location.dylib`.
   - Yet `tools/oneios-tool/crates/oneios-sapd/src/native.rs:124` staged **only** `sapd-ios`, `lib/libhakios-mescal.dylib`, and the 4 Apple assets into `<scratch>/native-sapd/payload` (`/private/var/oneios/native-sapd`), and `runtime/ikernel/src/proc.rs:815-855` injected **only** `libhakios-mescal.dylib` (which hooks `AMSMescal` for signed-out catalog browse, **not** `SSVFairPlaySAPSession`, `SecItemAdd`/`SecItemUpdate`/`ACDKeychain`, `ISAMSBagShim`, or `AMSURLSession`).

---

## 2. Component Readiness Matrix (`5ca05ecc` Audit Baseline vs Native `iKernel`)

Status levels follow `docs/sapd.md` and `docs/changelogs/v0.1.72.md`:
`implemented` -> `host-tested` -> `staged` -> `booted` -> `phone-verified`.

| Subsystem / Artifact | Exact Location (`file:line`) | Hosted XNU (`5ca05ecc`) | Native `iKernel` (`5ca05ecc` before this work) | Native `iKernel` Gap Addressed Here |
|---|---|---|---|---|
| Persistent device identity (`serial`, `uuid`, `mlb`, `ecid`) | `runtime/ikernel/src/device_id.rs:34-184`, `runtime/ikernel/src/main.rs:621-629` | `booted` (`machine.rs`) | `host-tested` (`3d066a8b`; post-`0.1.114`) | Heal missing root `region-info`, `regulatory-model-number`, `model-number`, and `/product` `udid-version=2` + `V54` `product-id` in `iokit.rs` |
| `IOPlatformExpertDevice` in `IOService` plane | `runtime/ikernel/src/iokit.rs:336-366` | `phone-verified` | `host-tested` (`3d066a8b`; missing in `0.1.114` log) | Keep `dt_root` in `IOService \| IODeviceTree` (`planes \|= 1`) with full `V54` properties |
| `AppleCredentialManager` (`acm`) no-passcode stand-in | `runtime/ikernel/src/iokit/acm.rs:1-342`, `iokit.rs:2200-2202` | `not present` (`-5` on Hosted) | `host-tested` (published on phone profiles) | Already present on `iKernel`; answers selectors `0, 2, 7, 8, 12, 16` |
| `AppleKeyStore` selector `43` (`ctkd` SEP ref-key probe) | `runtime/ikernel/src/iokit.rs` (`381650dd`) | `booted` (`0115`/`0120`) | `host-tested` (crashed `ctkd` 20x in `0.1.114`) | Fixed on `main` (`381650dd`); pair with nested keychain + opt-in `SecKeyCreateRandomKey` fallback |
| `FairPlayIOKit` software device-identity bridge (`OFP1`/`OFS1`/`OHW1` + sel `100`) | `kernel/patches/oneios-hosted/fairplay/OneiOSFairPlay.cpp:1-700` | `host-tested` & `staged` (`0118`; sel `100` not yet phone-booted per `v0.1.72.md:8`) | **Missing** (`fairplaydeviceid[277]` lookup failed in S931B log) | Add `runtime/ikernel/src/iokit/fairplay.rs` publishing `com_apple_driver_FairPlayIOKit` (`selectors 0..5, 7, 8, 21, 22, 23, 26, 100`) |
| Native SAPD host/guest broker (`sapd` + `/private/var/oneios/sapd.sock`) | `runtime/xnuhost/src/ikernel_host/sapd.rs:1-215`, `oneios-sapd/src/native.rs:1-190` | `phone-verified` (`vsock:4099` catalog browse) | `host-tested` (off in S931B log because `/data/sapd-kit` absent) | Stage optional compat shims (`liboneios-{appleid,activation,location,fairplay}.dylib`) + `oneios-ipa` in `native.rs` |
| Exec-time shim injection (`akd`, `adid`, `accountsd`, `appstored`, `itunesstored`, `amsaccountsd`, `AppStore`, `mobileactivationd`, `locationd`, `fairplayd.H2`) | `runtime/ikernel/src/proc.rs:814-989` | `staged` (`0124` `oneios-appleid-compat=1`) | **Missing** (only `libhakios-mescal.dylib` injected) | Extend `proc.rs` to merge colon-joined `DYLD_INSERT_LIBRARIES` per daemon when shims exist under `/private/var/oneios/native-sapd/lib` |
| Guarded production fuses (`effective-production-status-ap = 1` + `liboneios-activation.dylib`) | `oneios-fwprep/src/registry.rs:544-560`, `ikernel_host/run.rs:793-802` | `host-tested` (`resolve_production_fuses`) | **Missing** (always `effective-production-status-ap = 0`) | Gate `ONEIOS_IKERNEL_PROD_FUSES=1` on active `sapd`, `compat != 0`, `identity-production-fuses != 0`, and staged `liboneios-activation.dylib` |
| `OneiOSAppleID.mm` iOS 27 `reversePushSamplingPercentageForTask:` (`APSR` disable) | `tools/sapd/compat/OneiOSAppleID.mm:1927-1940`, `docs/sapd.md:361` | **Broken on iOS 27** (hooked `"d"`, iOS 27 returns `"@"` `AMSBagValue *`) | **Broken on iOS 27** + never injected | Support both `"@"` (`AMSBagValue *` frozen `0.0`) and `"d"` (`double` `0.0`) |
| `OneiOSAppleID.mm` nested Keychain attributes & opt-in software SEP key | `tools/sapd/compat/OneiOSAppleID.mm:111-235` | Top-level `akpu`/ACL only | Not injected | Recursively downgrade `kSecPrivateKeyAttrs`/`kSecPublicKeyAttrs`; add opt-in `ONEIOS_APPLEID_SOFT_SEP_KEY=1` on `SecKeyCreateRandomKey` |
| Opt-in App Store download path (`STDRDL` / `STDQ` -> `volumeStoreDownloadProduct`) | `tools/sapd/compat/OneiOSAppleID.mm:1245-1790` (`ONEIOS_STORE_DOWNLOAD=1`) | `implemented` & `host-tested` (no boot-arg wiring) | **Not wired** | Add opt-in `oneios-store-download=1` switch -> `ONEIOS_STORE_DOWNLOAD=1` scoped strictly to the 5 store processes |
| Local IPA installer (`oneios-ipa`) on native `iKernel` | `userland/store/oneios_adhocsign.m:48-68`, `userland/store/oneios_ipa.m:1341-1370` | `implemented` (calls `kern.oneios_trust_load`; binds `0.0.0.0:8098`) | **Fails on `ENOENT`** (`no kern.oneios_trust_load`); binds `0.0.0.0` | Treat missing `kern.oneios_trust_load` (`ENOENT`/`ENOTSUP`) as non-fatal on `iKernel`; bind `127.0.0.1` by default (`--bind` opt-in) |
| FairPlay-encrypted App Store Mach-O handling (`LC_ENCRYPTION_INFO_64` `cryptid != 0`) | `runtime/ikernel/src/loader.rs:1535-1697` | Kernel requires `mremap_encrypted` / Apple keys | **Silent crash** (maps ciphertext -> `SIGILL`) | Detect `LC_ENCRYPTION_INFO` / `LC_ENCRYPTION_INFO_64` (`cryptid != 0`), log explicit diagnostic, and fail cleanly with `ENOEXEC` |

---

## 3. Answers to the 12 Mandatory Audit Questions

1. **Where are `libhakios-mescal.dylib`, `liboneios-appleid.dylib`, `liboneios-activation.dylib`, and `liboneios-location.dylib` built, signed, staged, and injected on Native `iKernel`?**
   - **Built & ad-hoc signed:** `tools/sapd/build-ios.sh` (invoked by `oneios-tool sapd kit-pack` in `tools/oneios-tool/crates/oneios-sapd/src/kit.rs:123-175`) cross-compiles and ad-hoc signs all six guest dylibs plus `sapd-ios` into `sapd-kit-<VERSION>.tar.zst`.
   - **Staged on Native `iKernel`:** `xnuhost` calls `oneios_sapd::native::prepare` (`runtime/xnuhost/src/ikernel_host/sapd.rs:124`, `tools/oneios-tool/crates/oneios-sapd/src/native.rs:88-165`), copying verified binaries from `/data/sapd-kit` (or `/data/image/overlay/userland/sapd`) into `<scratch>/native-sapd/payload`, which `ikernel` bind-mounts at `/private/var/oneios/native-sapd`. At `5ca05ecc`, `native.rs:124` only copied `libhakios-mescal.dylib`; after our change it stages `liboneios-{appleid,activation,location,fairplay}.dylib` (and `bin/oneios-ipa` if present).
   - **Injected on Native `iKernel`:** `runtime/ikernel/src/proc.rs` merges `DYLD_INSERT_LIBRARIES` at `posix_spawn` / `execve` (`copy_env_strings`). AMFI call `90` in `runtime/ikernel/src/bsd.rs:2958` returns `0x3ff`, allowing `DYLD_INSERT_LIBRARIES` and `__DATA,__interpose`, and `runtime/ikernel/src/bsd/sandbox.rs:391-420` leaves `/private/var/oneios/native-sapd` readable to containerized daemons and apps.

2. **Is `ONEIOS_STORE_DOWNLOAD=1` wired anywhere in `runtime/`, `userland/`, or launchd overlays?**
   - At `5ca05ecc`, **no** — `ONEIOS_STORE_DOWNLOAD` existed only inside `tools/sapd/compat/OneiOSAppleID.mm:100` (`store_download_enabled()`) and `docs/sapd.md:331`. Nothing in `runtime/` or `oneios-fwprep` ever passed it.
   - We wire it as an explicit opt-in switch `boot-args-add=oneios-store-download=1` (default `0`), forwarded by `xnuhost` as `ONEIOS_IKERNEL_STORE_DOWNLOAD=1` and injected by `runtime/ikernel/src/proc.rs` as `ONEIOS_STORE_DOWNLOAD=1` **only** into `accountsd`, `appstored`, `itunesstored`, `amsaccountsd`, and `AppStore`.

3. **How does `OneiOS` currently install third-party apps on Native `iKernel`, and what is missing for `oneios-ipa`?**
   - Native `iKernel` currently prepares `/usr/libexec/idroid-installd` (`dev.idroid.installd` in `tools/oneios-tool/crates/oneios-fwprep/src/launchd.rs:1013`), which scans host-staged bundles at boot, and leaves stock `/usr/libexec/installd` (`com.apple.mobile.installd`) + `installcoordinationd` enabled for `IXAppInstallCoordinator` / `LSApplicationWorkspace`.
   - `userland/store/oneios-ipa` (`oneios_ipa.m`, `oneios_adhocsign.m`, `oneios_ipainstall.m`) implements full ZIP extraction, framework/PlugIn traversal, `CMSDecoder` entitlements preservation, SHA-256 `CodeDirectory` v2.4 ad-hoc signing, and `IXAppInstallCoordinator` -> `LSApplicationWorkspace` fallback. On Native `iKernel`, it had two bugs: `load_trustcache_sysctl` failed hard when `sysctlbyname("kern.oneios_trust_load", ...)` returned `ENOENT` (even though `iKernel` executes ad-hoc signed Mach-Os without a kernel TrustCache), and `oneios-ipa watch` bound `0.0.0.0:8098` instead of `127.0.0.1:8098`.

4. **Why did `fairplaydeviceid` fail on S931B, and what does `FairPlayIOKit` actually solve vs not solve?**
   - On S931B (`xnuhost-session.log:5023`), `IOServiceMatching("com_apple_driver_FairPlayIOKit")` returned `no service` because `runtime/ikernel/src/iokit.rs` never registered `FairPlayIOKit`.
   - Adding `runtime/ikernel/src/iokit/fairplay.rs` provides a deterministic per-device software `FairPlayIOKit` service (`OFP1` 104-byte device certificate, `OFS1` 140-byte scoped signature, `OHW1` 24-byte hardware info slots `1..=20`, keyseed selector `7`, device-type selector `26`, and `adid` selector `100` 144-byte provisioning frame).
   - **Honest limit:** A software `FairPlayIOKit` unblocks `fairplaydeviceid` and `AMSUserAgent` local IOKit queries without hanging or crashing, and answers `adid` selector `100` with `0x0`. It **cannot** synthesize Apple factory-provisioned FairPlay private keys or decrypt FairPlay content/app keys (552-byte obfuscated DRM frames on selector `21` honestly return `kIOReturnUnsupported` `0xe00002c7`). Whether Apple's server-side `CoreADI` (`ADIProvisioningEnd`) accepts software selector `100` on `24B156` or still returns `-43004` requires a live phone boot verification (`docs/changelogs/v0.1.72.md:8`).

5. **What caused `ACMContextCreate failed: -5` / `Error Domain=AKAuthenticationError Code=-7066` in earlier OneiOS logs, and how does Native `iKernel` behave?**
   - On Hosted XNU (`docs/sapd.md:389-407`), `AppleCredentialManager` is absent (`-5`), and without `AppleKeyStore` selector `43` returning `kIOReturnUnsupported` or keychain `akpu`/ACL downgrade, `akd` falls into SEP/biometric token paths (`LAError -1000` -> `AKAuthenticationError -7066`).
   - Native `iKernel` **already** publishes a software `AppleCredentialManager` (`runtime/ikernel/src/iokit/acm.rs:1-342`) for unlocked no-passcode phone profiles (`selectors 0, 2, 7, 8, 12, 16`) and returns `kIOReturnUnsupported` on `AppleKeyStore` selector `43` (`381650dd`). Combining that with `liboneios-appleid.dylib` keychain downgrade (including nested `kSecPrivateKeyAttrs`/`kSecPublicKeyAttrs` and opt-in `ONEIOS_APPLEID_SOFT_SEP_KEY=1`) addresses the local SEP/passcode keychain failure modes.

6. **Why did `+[AMSPurchaseProtocolHandler reversePushSamplingPercentageForTask:]` fail to hook on iOS 27 (`24A446`/`24B156`)?**
   - `tools/sapd/compat/OneiOSAppleID.mm:1933` required Objective-C return type `"d"` (`double`, from iOS 16). On iOS 27 (`docs/sapd.md:361`), Apple changed that class method's signature to `@24@0:8@16` — returning an `AMSBagValue *` (`"@"`), not a `double`! Because `oneios_hook_method_checked` refused the type mismatch, APSR reverse-push sampling stayed enabled, risking 30 s IDS push timeouts (`Code=501` / `failureType=5002`) during `buyProduct`. Hooking `"@"` (returning `[AMSBagValue frozenBagValueWithKey:@"aps-sampling-percentage" value:@(0.0) valueType:2]`) alongside `"d"` resolves this ABI change.

7. **How is the production-fuse vs `mobileactivationd` hactivation conflict resolved on Native `iKernel`?**
   - `oneios-fwprep` (`registry.rs:555`) writes `effective-production-status-ap = 0` in `/chosen` so `mobileactivationd` hactivates without SEP/baseband activation tickets. However, Apple Account / Media Services expect production fuses (`1`) plus retail `region-info` (`LL/A`) and `regulatory-model-number` (`A3257`).
   - When `liboneios-activation.dylib` is staged and injected into `mobileactivationd` (forcing `CertificateProductionStatus=0` and `EffectiveProductionStatusAp=0` **only** inside `mobileactivationd` via `MGCopyAnswer` interposition), `xnuhost` sets `ONEIOS_IKERNEL_PROD_FUSES=1` and `iKernel` promotes `/chosen` `effective-production-status-ap` to `1` in-memory while keeping dev-fused `0` whenever the activation shim is absent or disabled.

8. **Which device-tree / MobileGestalt properties were missing or mismatched for `iPhone18,2` (`V54`) on Native `iKernel`?**
   - Pre-built `registry.bin` roots could miss `region-info` (`LL/A\0`), `regulatory-model-number` (`A3257\0`), or `model-number` (`MYW33\0`), and `/product` could miss `udid-version = 2` (needed for `CHIPID-ECID` UDID formatting) and the 20-byte `V54` `product-id` (`198f22780020de24b092bead6616e6f88085e33c`, `MGIsDeviceOfType`). Healing these in `runtime/ikernel/src/iokit.rs` (`apply_platform_identity`) fixes existing image sets without forcing the user to rebuild `os.img` from IPSW.

9. **Why is `iTunes/12.6.5 (Macintosh; OS X 10.15.7) ...` bound together with SAP (`setup_cert_bytes` / `SSVFairPlaySAPSession`) and `volumeStoreDownloadProduct`?**
   - As documented in `docs/sapd.md:310-375` and `DenialOfGravity/ios-redfin` (`phone/store/README.md`), `sapd` executes macOS `CoreFP` mode `200` / `210` (the macOS iTunes `sign-sap-setup-cert` contract). Apple's `MZAuth` / `MZFinance` endpoints validate the SAP prime/exchange flavor against the `User-Agent` (`iTunes/12.6.5`), normalize macOS storefront suffix `,32` back to iOS `,29`, and serve DRM-free / account-bound re-downloads (`STDRDL`) and free-item claims (`STDQ`) via `MZFinance.woa/wa/volumeStoreDownloadProduct`.

10. **What happens after `appstored` downloads an IPA from the App Store on Native `iKernel` (`LC_ENCRYPTION_INFO_64`)?**
    - This is the most important architectural distinction to state honestly:
      - **Local / developer / ad-hoc / unencrypted IPAs (`cryptid=0`)** installed via `oneios-ipa` (or `IXAppInstallCoordinator`) map and execute cleanly on Native `iKernel`.
      - **App Store binaries delivered with FairPlay Mach-O page encryption (`LC_ENCRYPTION_INFO_64` with `cryptid=1`)**: on real Apple silicon or macOS iTunes/Apple Configurator workflows, FairPlay segments are decrypted only when authorized `fairplayd` + kernel `mremap_encrypted` keys exist (unless the endpoint delivers unencrypted pages or `cryptid=0`). Native `iKernel` (`runtime/ikernel/src/loader.rs`) has no FairPlay decryption keys and **must not** attempt DRM circumvention. Previously, `map_macho` mapped `cryptid=1` ciphertext directly into executable memory, causing an opaque `SIGILL` crash; we add explicit `LC_ENCRYPTION_INFO` / `LC_ENCRYPTION_INFO_64` detection in `loader.rs` so `iKernel` logs `FairPlay-encrypted (cryptid=...)` clearly and returns `ENOEXEC`.

11. **Are any launchd daemons required by Apple Account / App Store disabled by `oneios-fwprep` on Native `iKernel`?**
    - Audited `tools/oneios-tool/crates/oneios-fwprep/src/launchd.rs`: `akd`, `adid`, `accountsd`, `amsaccountsd`, `amsengagementd`, `appstored`, `itunesstored`, `itunescloudd`, `installd`, `installcoordinationd`, `fairplayd.H2`, `passd`, `nsurlsessiond`, `trustd`, and `securityd` are **all kept enabled**. Only hardware/daemon crash loops unrelated to Store/Account (`biokitaggdd`, `nfcd`, `seld`, `NearField`, telemetry uploaders) are disabled.

12. **What security invariants and CI gates govern these changes?**
    - Zero Apple binaries, certificates, keys, or `.py` scripts in git (`.github/scripts/check-tracked-files.sh`, `.github/scripts/check-invariants.sh`).
    - Zero logging or persistence of Apple ID passwords, 2FA codes, cookies, `X-Apple-HB-Token`, PETs, or `authorization.fpauth`.
    - `oneios-store-download` defaults to `0` (strictly opt-in).
    - `oneios-ipa watch` binds `127.0.0.1` by default (never `0.0.0.0` without explicit `--bind`).
