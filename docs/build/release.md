# Package and publish a release

[Build guide](../building.md)

Run host tests separately. Use `oneios-tool release VERSION --skip-tests --build-only` for local validation. Publish only when requested.

- [8. Releases](#8-releases)
- [Public release notes](#public-release-notes)

## 8. Releases

See [release automation](../releases.md#ci-and-releases) for the current workflow. Local releases reuse plug-ins from `out/release-cache/NAME/KEY/` when inputs and toolchains match.

The local release and GitHub Actions use the same read-only boot add-on verifier. It checks the
archived companions against their CDHash lists and the kernel records against this checkout.
Local kernel overrides must be supplied as a pair: `ONEIOS_RELEASE_KERNEL_24A446` and
`ONEIOS_RELEASE_KERNEL_24B156` point to the two verified kernel output directories. The 24B156 kernel and
plug-ins occupy `kernel/` and `lib/guest/`; 24A446 occupies their `24A446/` subdirectories. Overrides do
not skip the package checks. The stricter local SAPD preflight rejects incomplete kits; see
[the SAPD build notes](../sapd.md) for which files are checked.

For an Android-only update, `oneios-tool release VERSION --skip-tests --apk-only --no-kit` publishes the
APK and checksum while keeping the previous runtime release marked latest on GitHub.

`oneios-tool release VERSION --skip-tests [--build-only]` builds the release on the build machine and runs
package and signing checks. It accepts only the full `com.akshaynexus.oneios` package and writes
`OneiOS-<app-version>-debug.apk` with its SHA-256 checksum. The old manager and probe IDs fail validation.
The APK, runtime preparation, SAPD kit, and Gunyah build lanes run concurrently
and reuse the host CLI. Packaging waits for Gunyah where required and does not run if its build fails.
Release defaults to the available CPU count; use `--jobs N` to limit build workers. Concurrent lanes split
the budget, and newly-started commands reuse the capacity of finished lanes. A running command keeps the
budget it started with. Gunyah's crosvm, EDK2, and host modules build in separate work directories.
A foreground terminal shows a live summary and one row per lane. The rows shorten to the terminal width, so a
portrait SSH session can show the current stage, known percent, elapsed time, and failures without wrapping.
Failures show a short reason and block release finalization; independent lanes can finish.
Full compiler output stays in `out/release-local/VERSION/logs/`; use `--progress text` to stream it instead.
For a background job, use `scripts/bg.sh` and plain-text logs. Use `--build-only` to generate the assets and
linked release notes without uploading them. The runtime
carries the Metal plug-in and the
capture plug-in, built from HEAD in the runtime lane
(`userland/metal/build.sh`, `userland/camera/build.sh`; `--metal-dir DIR` takes a built one, `--no-metal` leaves them
out), and the Galaxy A56's GPU plug-ins (`userland/metal-amd`, or `--metal-amd-dir DIR`, `--no-metal-amd`: releases.md); CI's runtime has neither, so a phone-made image with a CI runtime composites on the CPU. It signs the APK with the debug key CI uses, `secrets/oneios-debug.keystore`, which is git-ignored (releases.md,
"Releasing from a build machine" and "The debug key").
For a local Gunyah host build, install the pinned Rust toolchain and targets before the first release:

```sh
rustup toolchain install 1.85.1 --profile minimal --target aarch64-linux-android,aarch64-unknown-none-softfloat
```

Release preflight checks these targets before starting any build lanes. It does not install them automatically.
An APK-only release, an explicit prebuilt Gunyah host, or a release without Gunyah does not require this preflight.

On Arch Linux and derivatives such as CachyOS, the CLI checks the selected Gunyah build tools before starting.
For a local firmware, host-module, or guest-kit build it lists the missing packages and asks before running
`sudo pacman -S --needed`. CI and non-interactive shells get the manual command instead; the CLI never installs
packages without confirmation. A cached or prebuilt Gunyah host skips the host dependencies, but not checks for
explicitly requested EFI loaders or a native kernel seed. A custom `CLANG_BIN` must already contain the full
CLANGPDB toolchain. The default module builder checks Docker access without starting a service or granting
permissions. With `--no-docker` it uses the [verified DDK archives](../gunyah.md#the-build-in-order) instead.

The firmware build parallelizes submodule fetches and BaseTools within its job budget. See [Gunyah build
logs](../gunyah.md#the-build-in-order) if a checkout is slow or interrupted.

The release runtime supplies the Gunyah host files. `oneios-tool build all --profile BUILD --with-gunyah-guest-kit`
also builds that build's native template and the EFI loaders for [on-phone guest setup](../gunyah.md#on-phone-setup-with-the-guest-kit).
Without the guest kit, use the [manual Gunyah staging instructions](../gunyah.md#the-build-in-order).

`oneios-tool build package VERSION` builds the phone's `bin/oneios-tool` with `ONEIOS_VERSION=VERSION`: its `serve` hello's
`tool` is the release's version (up to v0.1.16 every release said the crate's `0.1.0`; issue 75).
The first release is [`v0.1.0`](https://github.com/akshaynexus/OneiOS/releases/tag/v0.1.0) (2026-11-10).

**The SAPD kit lane.** `oneios-tool release VERSION --skip-tests` also builds and publishes the SAPD kit the phone fetches
without a PC, as a lane of its own with its log in `out/release-local/VERSION/logs/kit.log`. The lane calls
`oneios-tool build kit VERSION --out out/release-local/VERSION/files --work out/release-local/VERSION/kit`, which
runs the existing builders (`build guest sapd --component ios,inject` for the phone signer and the inject and
compatibility dylibs: no host binary, and no Apple file, since the asset component is not selected; then
`build helpers core` for the signed arm64e `oneios-init`, and `oneios-oslog` when that build makes one), stages
`sapd-ios`, `oneios-anisetted`, `oneios-fairplayd` (built with `build guest fairplayd`), `lib/*.dylib`, `oneios-init`, `oneios-oslog` and `NOTICE`, checks that every program is a signed arm64
or arm64e Mach-O for iOS and that no Apple file is among the members, packs the stage with the Rust archive helper
and `zstd -19` as `sapd-kit-<VERSION>.tar.zst` with its `.sha256`, and verifies the archive with the phone's own
`kit-fetch` reader. Before publication, a release with both the kit and runtime add-ons compares the four
compatibility libraries, `oneios-anisetted` and `oneios-fairplayd` in every unpacked runtime add-on with the verified kit.
Any missing or different file stops the release, including a local `--build-only` run.
The same kit command is a lane of `oneios-tool build all` (`--no-kit`, or `--no-sapd`, leaves it
out), which packs what the guest and helpers lanes already built. The lane needs the iOS cross
toolchain of section 9 (`scripts/setup/ios-toolchain.sh`), `ldid`, `codesign_allocate`, and network access to the
pinned hakios inject sources and to Unicorn's 2.1.4 release tarball. With `--no-kit`, the phone cannot fetch a
kit for this version. When the kit is enabled, a build or upload failure stops the release. The CLI publishes
[`sapd-kit-<VERSION>`](../releases.md#the-sapd-kit) after the main release as a separate prerelease with its own notes.
This keeps `releases/latest` pointing to the runtime. See [SAPD](../sapd.md) for details.

### Public release notes

Write the main GitHub release body in `docs/changelogs/v<VERSION>.md`. Put only SAPD kit changes in
`docs/changelogs/sapd-kit-<VERSION>.md`. GitHub supplies each title. Lead with any important migration warning
or compatibility limit. Use one sentence case `##` heading per relevant topic and short, plain bullets.
Link the affected feature or action to its PR or commit. This example uses changes from 0.1.121.

```markdown
> Keep OneOS installed until you [import your settings](https://github.com/akshaynexus/OneOS/commit/082a4c2d)
> on first launch of OneiOS.

## Updates and storage

- iKernel on iOS 27.3 no longer asks for [Hosted XNU updates](https://github.com/akshaynexus/OneOS/commit/226675a5).

## Messages

- Restored [SMS alerts](https://github.com/akshaynexus/OneiOS/pull/580) after upgrades on cellular devices.
```

Skip duplicate headings, emojis, routine installation steps and matching kit reminders. Keep validation results,
phone status, test counts and logs in PRs, technical docs and handoffs. Leave checksums, build and CI metadata
and raw commit lists out of both public bodies.

The CLI links the full comparison from the main release. Use `--no-kit` to omit the companion link.
When the release includes an APK, the CLI also adds one line for the Android
updater, such as `versionName **0.5.259**, versionCode **388**`. Leave these generated details out of the curated
files. If a file is missing, the CLI generates a short summary grouped by topic for that release.
Use the [preview commands in section 10](tools.md#10-rust-tools-oneios-tool) to review each body before publishing.
