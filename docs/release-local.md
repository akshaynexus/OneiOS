# Local release build reference

[Release guide](releases.md) · [Release checklist](agent-workflows.md#releases) · [Public notes](building.md#public-release-notes)

Start with the [publication checklist](releases.md#cutting-a-release).
Use `--build-only` for a local test. Confirm the selected runtime and app commits,
then inspect the matching lane log before retrying a failed build.

[Tracker configuration](#the-tracker-key) · [APK signing](#the-debug-key) · [Device report evidence](#device-test-graphics-evidence)

## Releasing from a build machine

With `--skip-tests`, the runtime, APK and kit lanes share the host CLI.
The runtime package also builds the Android CLI. Logs are in `out/release-local/VERSION/logs/`.
Run the host test suite separately before release.

- **runtime**: the Metal plug-in and the capture plug-in built from HEAD (`userland/metal/build.sh` with
  `METAL_OUT=out/release-local/VERSION/guest`, its work in `out/metal`; `userland/camera/build.sh`), then
  `oneios-tool build package` with them (`METAL_DIR`, `CAMERA_DIR`, `REQUIRE_METAL=1`) and the kernel pinned in
  `kernel/release-kernel.txt` (downloaded and checked as CI does, cached in `out/release-local/kernel/`), then CI's
  package checks (drm2kgsl, `elf-check.sh`, the members, `check-phone-tool.sh`) and the bundle in runtime.json
  (its target and CDHashes are in `runtime.json`);
- **apk**: `app/` as it is checked out, signed with the debug key below, then `check-apk.sh`, plus a check that
  the APK's signer is that key and that it carries the tracker key ("The tracker key" below). The content scan
  checks every entry across the available CPUs. Set `JOBS` to limit the scan and Gradle workers.
- **kit**: builds and verifies the SAPD kit.

When all enabled lanes pass, the tool checks every `.sha256` and renders the
[public changelogs](building.md#public-release-notes). It uses `docs/changelogs/v<VERSION>.md` for the main
release and `docs/changelogs/sapd-kit-<VERSION>.md` for the companion. With no matching file it groups a
short selection of changes since the previous release. Technical evidence stays in the PR and build logs.
The main notes link the full comparison and include the Android updater fields once when the APK ships.
Use `oneios-tool release-notes VERSION --no-kit` to preview a runtime without a companion.

The publisher verifies remote checksums on the drafts before making them public at HEAD. The SAPD kit has
a separate draft and tag. If publishing fails after draft creation, inspect the drafts before retrying.
The tag workflow skips a release already published by the local tool.

```sh
git submodule update --init --recursive
cargo build --release --locked --manifest-path tools/oneios-tool/Cargo.toml -p oneios-tool
tools/oneios-tool/target/release/oneios-tool release VERSION --skip-tests --build-only
# To publish after the separate host tests pass, omit --build-only.
# Add --gunyah-guest-kit if the optional Gunyah guest kernel seed is needed.
```

Add `--no-docker` to the release command for [native Gunyah module builds](gunyah.md#the-build-in-order)
from [PR #561](https://github.com/akshaynexus/OneiOS/pull/561). It skips Docker checks and runs the pinned DDK
directly, with a separate host cache key. A previously built host can also be supplied with
`--gunyah-host-dir out/gunyah/host`, which bypasses the module build entirely. Both paths keep the host
payload and package checks. The default compiler still uses Docker on a cache miss.

The CLI exports `ANDROID_HOME` as the SDK it found, `~/Android/Sdk` included. Gradle reads the SDK from that
variable or from `local.properties` only. A run under tmux started from ssh had neither, and v0.1.21's first run
failed in the guest's build with "SDK location not found". It also puts `~/.cargo/bin` first in `PATH` when rustup
is there: the Metal bridge's build runs `cargo +1.98.0`, which only rustup's proxy takes, and under tmux from ssh
`/usr/bin/cargo` came first (v0.1.24's first run: "error: no such command: `+1.98.0`" in the runtime lane).

Options:
- Use `--apk-only --no-kit` for just the Android app and its checksum. The CLI passes `--latest=false`
  when creating **and publishing** the draft so `releases/latest` keeps serving the runtime.
  Use `--runtime-only` to omit the APK.
- `--skip-tests` skips the host tests lane and Gradle unit tests. Package contents and APK signing checks still run.
- By default the runtime lane builds the hosted Metal plug-in on `UniXNU/NativeMetal` (`NativeAdrenoMetalV2`,
  `NativeAdrenoMetal.runtime = nativemetal`, zero `metal2vulkan`/Turnip linkage; see
  `userland/metal/nativemetal/README.md`). `--metal-rt` explicitly selects the `metal2vulkan-rt` + Turnip fallback,
  and `--metal-legacy` builds the legacy `624bab3` fallback instead. Releases with `--metal-rt` or `--metal-legacy`
  say so in their notes. `runtime.json` names the Metal runtime of every release.
- `--metal-dir DIR` packs a Metal plug-in built before (`userland/metal/build.sh`'s output folder; `DIR/camera/` with
  `H9ISP.mediacapture` packs the capture plug-in too) instead of building one; `--metal-more-dir DIR` (with `--metal-dir`,
  repeatable) adds another iOS build's (`lib/guest/<build>/`); without `--metal-dir` the runtime lane builds every target
  of `METAL_TARGETS` (iPhone18,2 24B156, then 24A446) itself; `--no-metal` makes a local-only runtime without
  them (requires `--build-only`). The Metal build needs the
  iOS cross toolchain and the guest's stubs ([building.md](building.md) section 9: `scripts/setup/ios-toolchain.sh`
  says "ok"); on the build laptop it took 7 minutes on 2026-11-24 with `out/metal` from an earlier build. A runtime
  that CI builds (`release.yml`) takes its hosted guest files and GPU sidecars from the maintainer-built,
  checksum-pinned source release. It preserves their build records and notices and records the seed tag and commit
  in the job summary. CI builds native Reims separately. After building hosted guest changes on the build machine, point
  `.github/release-guest-pin.txt` to that release's tag, runtime archive SHA-256, and manifest commit in that order.
  Until then, do not list source-only hosted guest changes as shipped in the Actions build.
- The Galaxy A56's GPU plug-ins (since 2026-11-25; [a56-gpu.md](a56-gpu.md) 6) go beside the Adreno one: built from HEAD
  in the runtime lane (`userland/metal-amd/build.sh all` and `air/build.sh plugin` with `METAL_AMD_OUT=OUT/guest-a56`: Mesa
  radeonsi, the Metal and the OpenGL ES layers; about 10 minutes and 1.5 GB the first time; it needs `out/ios16-tbd`,
  `external/mesa-droidvm` and `external/Jesvi-iOS`), or `--metal-amd-dir DIR` packs ones built before (userland/metal-amd's
  output folder, `out/metal-amd`: `OneiOSRadeonMetal.bundle`, `gl/OneiOSRadeonGL.bundle`, `libdrm-2.4.133/`), or
  `--no-metal-amd` leaves them out (an A56 then stays on 2D). The lane checks `runtime.json`'s `metal_a56` and the notes
  name its target and CDHashes. Not run as a whole release yet: the package with them is tested by
  `runtime/package/test.sh` (part 6, made-up signed Mach-Os), and `--metal-amd-dir out/metal-amd` is the tested path.

The CLI refuses:
- uncommitted changes to tracked files, in OneiOS or in `app/`;
- publishing a HEAD that is not on `origin/main`; `--build-only` can test a clean, committed PR branch;
- an `app/` commit that is not on the fork's `origin/oneios`;
- a tag or release that already exists;
- publishing a legacy `624bab3` Metal plug-in (via `--metal-legacy` or a `--metal-dir` whose `NativeAdrenoMetal.runtime`
  is `624bab3`) unless `ONEIOS_ALLOW_LEGACY_METAL=1` is explicitly set (prevents silent downgrades from
  `metal2vulkan-rt`, as happened in v0.1.37);
- stale `app/app-android/app/src/full/assets/kb/` or `kb-24B156/` prelink pairing files relative to `kernel/prelink/`
  (`.github/scripts/check-invariants.sh` M-2, added 2026-12-07 after issue #134; refresh with `oneios-tool app kb 24A446`
  / `oneios-tool app kb 24B156`).

Notes on the build:
- Unlike CI, the APK is built from the commit checked out in `app/`, not from the head of `oneios`. `git -C app
  pull` first if you want the branch head. The APK lane records the exact OneOS commit in its log.
- Follow the [long job guidance](agent-workflows.md#long-jobs) for progress and logs.
- Tested on the Linux PC (20 cores) on 2026-11-22 with `scripts/release/release.sh 0.1.14 --build-only` at `e1b55be`,
  `app/` at `5ffc71c`. All three lanes passed in 240 s, with Gradle's and cargo's caches warm. The files: the runtime
  package (12,938,612 bytes, 26 members, kernel in), `oneios-tool-0.1.14-android-arm64`, and
  `OneOS-oneios-0.5.49-debug.apk` (no `.py`, signer `8b3be966…`, the key below). The publish was tried with v0.1.14 (below, "Released").

## The tracker key

The OneOS app files OneiOS reports (`POST /api/reports`) and the opt-in session performance telemetry
(`POST /api/telemetry`) on the iOSOnAnd tracker with an API key of scope `report:write`, built into the APK as
`BuildConfig.ONEIOS_TRACKER_KEY` (the fork's `app/build.gradle.kts`: `-Poneios.trackerKey`, `ONEIOS_TRACKER_KEY`, or
`~/.oneios-tracker-key`). An APK without it only offers "Copy & open GitHub": every APK up to v0.1.80 was built that
way, and the tracker had no report at all on 2026-12-12.

**Report verification.** Check that a blank problem description keeps the draft open,
that a report needs no optional notes or logs, and that two earlier logs can be selected
without the latest session. Reports label installed versions separately from versions
in the selected logs. The Android model tests exercise these cases without submitting a report.

- **Build machine:** the key in `~/.oneios-tracker-key` (one line, `chmod 600`). `oneios-tool release`
  passes it to Gradle and checks that the key's string is in the APK's dex. The key is optional: any other
  machine (a fork, a contributor) builds an APK without it, with a warning. Only on the owner's release machines
  (hostname `rogstrixlaptop` or `Akshays-MacBook-Air`) does it refuse to build the APK without one, unless
  `ONEIOS_ALLOW_NO_TRACKER_KEY=1`.
- **CI:** the secret `ONEIOS_TRACKER_KEY` of akshaynexus/OneiOS; without it the run warns and the APK cannot send.
- **Make one:** in the iOSOnAnd checkout, `TRACKER_URL=https://hackios.appaiproxy.com node cli.mjs keys-create --name
  "OneOS app" --scopes report:write` (or the profile's API keys page). The key ships inside a public APK, so it can only
  file reports and telemetry; the tracker's proof-of-work challenge and per-device, per-IP and per-key quotas bound
  what it can do. Revoke and replace it there if it is abused.

## The debug key

The OneiOS manager uses the previous Android release signing key, `secrets/oneios-debug.keystore`. It was made on the Linux
build machine on 2026-11-22 and copied to the Mac's checkout (the build host now) on 2026-11-23, certificate checked
with `keytool -list -v`. CI: until fork `2ef79b6` (2026-11-23) the fork's runs did not sign with it (0.5.51 and 0.5.52
had keys of their own), the fork's `docs/oneios.md` "CI".
- **The key:** PKCS12, RSA 2048, valid for 10,000 days; alias `androiddebugkey`, store and key password `android`,
  as Android's own debug keys. Certificate SHA-256
  `8b3be966893342e8ca63cbb9b2097e038cfb30c7bccb1296c2baa25654217599`.
- **Where it lives:**
  - `secrets/` is git-ignored, so the key is never committed.
  - The same bytes, base64, are the secret `ONEIOS_DEBUG_KEYSTORE_B64` of akshaynexus/OneiOS and akshaynexus/OneOS.
  - CI writes the secret to `~/.android/debug.keystore`. `oneios-tool release` passes the file to Gradle
    (`-Pandroid.injected.signing.*`). Since fork `bc837b4` every debug build in this checkout (`./gradlew assembleFullDebug`,
    `oneios-tool app build`, `cycle`) signs with it too: the fork's `app/build.gradle.kts` takes the file when it is there.
- **What it gives:** an APK from CI and one from the build machine install over each other.
- **The first APK signed with it** has to replace one signed with an older key by uninstalling it. That applies to
  v0.1.13's 0.5.47 and every earlier release, each signed with a run's own key.
- **Keep a copy:** GitHub does not give a secret back. If `secrets/oneios-debug.keystore` is lost, the next key
  means one more uninstall. To set the secret again from the file (for example after making a new key):

```sh
for r in akshaynexus/OneiOS akshaynexus/OneOS; do base64 -w0 secrets/oneios-debug.keystore | gh secret set ONEIOS_DEBUG_KEYSTORE_B64 -R "$r"; done
```

## Device test graphics evidence

For [Galaxy S25 FE #624](https://github.com/akshaynexus/OneiOS/issues/624), the Android form
shows direct Vulkan scanout evidence from the latest session and keeps the user's selection.
Older tools omit this evidence. The reported SM-S731B log from runtime 0.1.121 recorded
`first frame queued directly from Vulkan` and `first flip committed`. Host replay confirmed the
new summary field. Refresh rate, memory policy and thermal safeguards are unchanged.
