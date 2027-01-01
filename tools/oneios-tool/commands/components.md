# Guest components and kits

[CLI reference](../README.md)

Select the component for the target build. Gunyah and native iKernel use different guest setup paths.

- [build guest sapd](#build-guest-sapd)
- [build guest anisette](#build-guest-anisette)
- [build guest fairplayd](#build-guest-fairplayd)
- [build gunyah: Galaxy S25 host runtime and guest setup](#build-gunyah-galaxy-s25-host-runtime-and-guest-setup)
- [build kit: the SAPD kit release archive (2026-12-10)](#build-kit-the-sapd-kit-release-archive-2026-12-10)

## build guest sapd

`oneios-tool build guest sapd --component host,ios` builds both signers without fetching storefront assets.
Pass `--flavor macos|android` (default `macos`, which fetches the AOSKit NAC slice alongside the four CoreFP
storefront files; `android` fetches and verifies the arm64-v8a `fp-engines` from Apple Music for Android,
executed at runtime by `sapd`'s Unicorn ARM64 ELF64 engine).
`oneios-tool sapd nac-fetch --out DIR [--ipsw URL|FILE] [--key-cache DIR]` extracts and SHA-256-verifies
macOS 27.0.1 (`26A434`) arm64e `AppleAccount` (`AppleAccount_26A434`, `4,771,992` B) from Apple's official
restore IPSW over HTTP Range (AEA1 HPKE -> APFS -> LZBITMAP -> split dyld shared cache v5 -> `__LINKEDIT`
export) for `sapd`'s `Arm64NacEngine`.
`oneios-tool sapd fairplay-fetch --out DIR [--ipsw URL|FILE] [--key-cache DIR]` extracts and verifies
macOS 27.0.1 (`26A434`) arm64e `fairplayd` (`fairplayd_26A434`, `17,389,744` B, SHA-256 `1e58d37e…`) and
exports `FairPlayIOKit` (`FairPlayIOKit_26A434`) from the IPSW's `kernelcache.release.mac13j` (`MH_FILESET`)
for `sapd`'s paired FairPlay Unicorn runtime (`POST /fairplay/mach`, `POST /fairplay/iokit`); `sapd kit-fetch`
and `sapd native` fetch and stage them automatically when available.
Linux x86-64 uses the pinned Unicorn wheel. The macOS and iOS builds share a verified Unicorn 2.1.4
source archive built with `-DUNICORN_ARCH=x86;aarch64`, with a separate extraction for each target. Supply a local archive via
`--unicorn-tarball FILE` or `UNICORN_TARBALL`. Set `--unicorn-src DIR` or `UNICORN_SRC` to override
`out/unicorn-src`. iOS patches `DIR/unicorn-2.1.4` and macOS uses `DIR/macos/unicorn-2.1.4` unchanged.
See [the SAPD build](../../../docs/sapd.md#the-build) for the complete kit.

## build guest anisette

`oneios-tool build guest anisette [--out FILE] [--cache-dir DIR] [--pagesize 4096|16384] [--no-sign]`
cross-compiles `oneios-anisetted` (`userland/anisette/`, `:6969` Anisette/ADI provider + in-process `fpdec`)
against pinned `apple-auth` v0.1.6 (with `apple-auth-store-v1-md.patch` from the `userland/anisette/AppleAuthStore`
submodule) and MbedTLS 3.6.2 into
`out/anisette/oneios-anisetted` by default, and ad-hoc signs it with `userland/anisette/entitlements.plist`.
`build guest all` and `build all` run it by default (`--no-anisette` opts out) and copy the binary into
`out/sapd/oneios-anisetted` when sapd is enabled so `build kit` and `image sapd-patch` stage it automatically.

## build guest fairplayd

`oneios-tool build guest fairplayd [--out FILE] [--cache-dir DIR] [--no-sign]`
cross-compiles `oneios-fairplayd` (`userland/fairplay/`, loopback `127.0.0.1:6968` offline FairPlay IPA
decrypt daemon, port of `tiann/iauth`'s `idroid_fairplayd`; GPL-3.0-or-later) against the MIT
iOSStore FairPlay engine submodule `userland/fairplay/iOSStore` into `out/fairplayd/oneios-fairplayd` by default and ad-hoc signs it
(`com.oneios.fairplayd`). The SAPD kit build (`build kit`), the release runtime lane and the native iKernel
staging carry the binary as `oneios-fairplayd` / `addons/oneios-fairplayd` and start it with a
`com.oneios.fairplayd` launchd job. See [SAPD](../../../docs/sapd.md#offline-fairplay-decryption-oneios-fairplayd-and-the-install-hooks).

## build gunyah: Galaxy S25 host runtime and guest setup

`oneios-tool build gunyah guest-kit` builds the reusable EFI loaders and a native kernel seed for each of iOS 27.3, 27.2.1 and 27.0.1
(`--build BUILD`: one only). To include them
through the complete builder, use `oneios-tool build all --profile BUILD --with-gunyah-guest-kit`.
On the phone, `oneios-tool build gunyah prepare --runtime /data/local/tmp/oneios/runtime` verifies the kit and
assembles and stages a guest over the installed iOS image (`--images DIR`, default `image/` beside the runtime), with
hard links and no download. It fetches iOS 27.3 only when no image is installed. [Gunyah setup](../../../docs/gunyah.md#on-phone-setup-with-the-guest-kit)

`oneios-tool build gunyah [--build BUILD] [--images DIR] [--kernel-kc FILE] [--addon FILE] [--serial SERIAL]
[--data-gb N] [--force] COMPONENT...` builds what the Gunyah runtime needs beside the runtime package. It is Cris's
(crisazas) build scripts, ported to Rust (Apache-2.0, `src/build_gunyah/`). Each pinned project is fetched into
`out/gunyah/src` at its commit, with the patches of `runtime/gunyah/patches/` applied, and built with its own tools.

| Component | Output | Needs |
|---|---|---|
| `crosvm` | `out/gunyah/host/crosvm` | the NDK, Rust 1.85.1, meson, libclang |
| `edk2` | `out/gunyah/host/edk2-gunyah.fd` | gcc-aarch64-linux-gnu, nasm, iasl, uuid-dev |
| `host-mods` | `out/gunyah/host/mods/*.ko` | Docker or `--no-docker` with verified 6.1, 6.6 and 6.12 DDK archives |
| `hugepage` | `out/gunyah/host/ksu/gh-hugepage-reserve` | Same DDK selection and the static arm64 ABI helper |
| `loaders` | `out/gunyah/efi/UniXNU.efi`, `DarwinBoot.efi` | Clang, `external/Droid-VM-UniXNU` |
| `policies` | `out/gunyah/verified-root/` (owner key, `RootAnchor.c`, `root-policies.bin`) | openssl, the image set |
| `adt` | `out/gunyah/efi/kernel.kc.adt`, `kernel.kc.trustcache` | `external/UniXNU-droidvm`, the kernel inputs |
| `disk` | `out/gunyah/droidvm-disk.img` | dosfstools, mtools, the prelinked kernel |
| `stage` | the images and the disk in `/data/local/tmp/oneos-ios` on the phone | adb, root |

`host` is `crosvm edk2 host-mods hugepage`. `all` is `host loaders policies adt disk`. `stage` runs only when named.

Use `oneios-tool build gunyah host --no-docker` to compile host modules directly on Linux.
`oneios-tool build all --profile 24C69 --with-gunyah-guest-kit --no-docker` and
`oneios-tool release VERSION --skip-tests --no-docker` use the same [native build](../../../docs/gunyah.md#the-build-in-order).
The flag preserves the selected components. It never enables Gunyah on its own.
Install `pahole` to retain module BTF in native builds. The tool skips that metadata step when it is absent.
`build package --with-gunyah` puts `out/gunyah/host` in the package's `lib/gunyah`. docs/gunyah.md section 9 gives the
order of the whole build. Exit status: 0; 1 for a failed component (`build gunyah: WHY`); 2 for a wrong command line.

## build kit: the SAPD kit release archive (2026-12-10)

`oneios-tool build kit VERSION [--out DIR] [--work DIR] [--sapd DIR] [--helpers DIR] [--jobs N]` builds, checks and
packs the SAPD kit the phone fetches without a PC (docs/releases.md, "The SAPD kit"): `sapd-kit-<VERSION>.tar.zst`
and its `.sha256` in `--out` (default `out/kit/<VERSION>`), with the builders' output, the stage, the members list
and the tar in `--work` (default `<out>/work`).

```sh
oneios-tool build kit 0.1.14 --out out/release-local/0.1.14/files --work out/release-local/0.1.14/kit
# [   0s] kit sapd
# [   0s] kit helpers
# [   0s] kit stage
# [   0s] kit check
# [   0s] kit pack
# [   0s] kit verify
# kit: sapd-kit-0.1.14.tar.zst, 10 files, SHA-256 <hex>
```

What it does, in order:

1. **The builders, as they always ran.** `build guest sapd --component ios,inject` (the phone signer and the
   inject and compatibility dylibs; no host binary and, above all, no Apple asset) and `build guest anisette`
   (`oneios-anisetted` + `fpdec`) into `WORK/sapd`, then
   `build helpers core` (the signed arm64e `oneios-init` and `oneios-oslog`) into `WORK/helpers`. Both are this
   executable, with the same `--jobs` and progress mode `build all` gives its lanes, so their phase, speed and ETA
   records reach whoever watches this command. `--sapd DIR` and `--helpers DIR` take the output of an earlier build
   of those two instead of building them again.
2. **The stage** (`WORK/stage`): the kit's own members, in the order `sapd kit-fetch` lists them (`sapd-ios`,
   `lib/libhakios-mescal.dylib`, `lib/libhakios-store.dylib`, `lib/liboneios-fairplay.dylib`,
   `lib/liboneios-appleid.dylib`, `lib/liboneios-activation.dylib`, `lib/liboneios-location.dylib`, `oneios-init`,
   `oneios-oslog` when the helpers build made one, `oneios-anisetted` when the guest build made one, `oneios-fairplayd`
   (reused from `--compat` or built with `build guest fairplayd`), `NOTICE`),
   the programs mode 0755 and the notice 0644. A member the build has not made is an error (`the sapd build has no lib/...`,
   `the helpers build has no oneios-init`), except `oneios-oslog` and `oneios-anisetted`.
3. **The checks.** Nothing of Apple's may be in the stage (`sapd-home/...`, `CommerceKit`, `CommerceCore`,
   `CoreFP`, `CoreFP.icxs`), no file that is not one of the kit's members, and every file but the notice is a
   signed arm64 or arm64e Mach-O for iOS (what the phone's `image sapd-patch` requires). The `image tweaks cdhash`
   line of each file is printed and kept in `WORK/cdhashes.txt`; the members are kept in `WORK/members`, in byte
   order.
4. **The pack.** `oneios-tool package archive STAGE MEMBERS <git log -1 --format=%ct> WORK/kit.tar` and
   `zstd -q -19` into `sapd-kit-<VERSION>.tar.zst`, then its `.sha256` (`<hex>  <name>`, checked against the file).
5. **The verification.** The archive is read again with the phone's own reader (`sapd kit-fetch`): its members must
   be the stage's files, and each must hold the staged bytes.

Exit status: 0; 1 for anything that stopped it (`build kit: WHY` on standard error); 2 for a wrong command line.
`VERSION` is `N.N.N`, `vN.N.N` or `sapd-kit-N.N.N` (what `sapd kit-fetch --release` takes).

**In `build all`.** The kit is a lane of `oneios-tool build all` (after the kernel, guest and helpers lanes,
beside the package lane) and takes `--package-version` as its version: it packs what the guest lane built into
`out/sapd` and what the helpers lane built into `out/userland/helpers`, and builds nothing again. The archive goes
to `out/kit/<version>/`. `--no-kit` leaves the lane out (a machine without the iOS cross toolchain, ldid and
codesign_allocate). `--no-sapd` leaves it out too, since there is nothing to pack. The `oneios-tool release`
kit lane runs this command with its files folder as `--out` and its kit folder as `--work`. It publishes
the archive as a separate prerelease with [kit-specific notes](release.md#preview-release-notes).
