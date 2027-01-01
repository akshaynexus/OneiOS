# Release CI and kernel packaging

[Release guide](releases.md) · [Release checklist](agent-workflows.md#releases) · [Public notes](building.md#public-release-notes)

Use this reference to investigate a failed job. Check the workflow at the release
commit and the job summary before applying a workaround from a previous version.
For a local build, use the [build machine guide](release-local.md).

[Workflow](#ci-and-releases) · [Kernel packaging](#the-kernel-in-a-release)

## CI and releases

The [OneMacOS setup failure on the S26 Ultra](https://github.com/akshaynexus/OneiOS/issues/644)
also affects other phones using v0.1.123. The published runtime lacks `lib/guest-mac/`.
For runtime releases, including manual dry runs, the `macos-guest` job builds the signed guest
with Xcode and uploads `ci-ikernel-guest-mac`. The Linux packaging job consumes it even on an iOS
guest cache hit and runs `.github/scripts/check-mac-guest.sh` with `ONEIOS_REQUIRE_MAC_GUEST=1`.
On Linux, `oneios-tool release` cross-compiles the guest with the SDK in `out/macos-sdk/`
or `MACOS_SDK`. It checks for a full SDK or a complete prebuilt guest before building
and checks the extracted archive before publishing. See [building](building.md) for local staging.

The hosted guest seed is [v0.1.125](https://github.com/akshaynexus/OneiOS/releases/tag/v0.1.125)
from [b269eeb8](https://github.com/akshaynexus/OneiOS/commit/b269eeb897e6b9f3349a8d9006e8006ba5cc41b2).
The host release used `oneios-tool release 0.1.125 --skip-tests --gunyah-host-dir out/gunyah/host`
after separate host tests. The Gunyah firmware, modules and crosvm matched v0.1.124.
The downloaded runtime matched the local SHA-256 and recorded a clean build. CI staging verified
the three pinned kernels and extracted the hosted boot add-ons for 24A446, 24B156 and 24C69.
The runtime passed the required auth add-on checks. This release was not booted on a phone.

The iKernel release inventory requires the signed `vpn-auth`, `boot-guard`, `status-bar` and `camera-zoom`
libraries. The local release and CI guest builders include all four. A cached guest manifest
must cover `usr/libexec/idroid-status-bar.dylib`, and the runtime archive check refuses a
partial kit. Preparation compares the installed VPN, [split status bar](userland.md#split-status-bar)
and startup helpers with their runtime copies on iOS 27.2.1 and 27.3 even on a restored
root whose install stamp still matches. Camera zoom keeps its existing device
and build restrictions. Host tests cover the archive and restored-root paths.
The VPN consent flow still needs a phone test.

The "build and release" workflow, `.github/workflows/release.yml`, builds the runtime and app. It calls
`.github/workflows/metal-plugin.yml` for the native Reims guest. Manual runs of that workflow still build
the hosted Metal plug-in for a selected target.

```
plan ──┬── checks       ubuntu-24.04   submodule guard, tracked-files, invariants, bash -n, shellcheck, cargo fmt --check (~20s)
       ├── host-test-shards ubuntu-24.04 tool/iKernel tests, ELF and host scripts, runtime units/lint/ARM64 → host-tests
       ├── reims        ubuntu/xcode   tries xcode-27 (30s acquire timeout), else falls back to Linux iOS cross-compile
       ├── macos-guest  xcode-27       OneMacOS graphics, audio, DNS and input for runtime releases
       ├── runtime      ubuntu-24.04   runtime/package/test.sh, oneios-tool build package, drm2kgsl/elf/members/phone-tool checks
       ├── apk          ubuntu-24.04   the OneOS app (submodule app/) and its checks (skipped unless app/ changed or release)
       ├── apk-script-tests ubuntu-24.04 all StageScriptTest and OneiosScriptTest cases across ten lanes
       ├── apk-macos    xcode-27       optional manual compatibility tests
       └─────────────── release        needs checks, host-tests, runtime and apk; a tag or a dispatch only
```

`checks`, `host-test-shards`, `reims`, `apk-build`, and `apk-script-tests` can start in parallel after `plan`.
The `apk` verdict requires both the verified build and every shell-test shard.
`runtime` requires either a successful `reims` job or verified guest files from the main cache. APK-only and docs-only runs skip both.
The Reims Mac job restores compiled Cargo inputs for its `oneios-tool` builder. On a runtime CI push to `main`,
an exact hit can also reuse the signed Reims bundle and guest helpers from a previous main run.
`.github/scripts/reims-guest-cache.sh` hashes the guest producer and its source and signing inputs, including the
shared Rust CLI and the pinned iKernel source. Unrelated Android host runtime edits do not change the key.
Only a fresh build whose Xcode, iPhoneOS SDK and Rust build IDs match the script's pin can seed the cache. If the
runner image updates, verify the new toolchain in a fresh build before updating the pin. The Linux
cache job verifies both SHA-256 manifests before forwarding the files as an artifact in the current run. Runtime
packaging verifies the manifests again and still runs all package checks. A miss or unusable cache falls back to
Xcode. Pull requests, release tags and manual release runs still require freshly built guest files.

| Trigger | Builds | Releases |
|---|---|---|
| a pull request, a push to `main` | `checks` always; `host-tests` + `runtime` when non-app/non-doc paths change; `apk` and its Linux jobs only when `app/` (or APK CI scripts) change; docs-only changes run `checks` only | nothing (the runtime package and APK are Actions artifacts) |
| a tag `vN.N.N` or `vN.N.N-suffix` on `main` | all build jobs (skipped if `release.sh` already published that tag) | the runtime and the APK on the release of the tag |
| a dispatch on `main` (Actions, "build and release", Run workflow; inputs `version` and `both` / `runtime only` / `apk only`) | `checks` plus runtime (`host-tests` + `runtime`) and/or `apk` as selected (optionally run `apk-macos`) | the release `v<version>`, its tag made at the dispatched commit when missing |
| a dispatch of `metal-plugin` (Actions; input `target`, default `iPhone18,2 24B156`) | the selected Metal plug-in on `xcode-27` | no release; a separate Actions artifact |

- **plan**: decides whether the run releases, the version (`0.0.0-ci` when not), what it builds, `refs_key` (the
  pinned `virglrenderer` + `XnuPrelink` commits for reference caching), and the per-pool runner split (`fast_runner`,
  `shard_a_runner`, `shard_b_runner`, `linux_runner`, `heavy_runner`, `reims_runner`) via
  `.github/scripts/select-linux-runner.sh`. GitHub-hosted `ubuntu-24.04` slots are used first while open headroom
  exists (below `ONEIOS_GH_CONCURRENCY_LIMIT`, default `16`, and `ONEIOS_GH_QUEUED_THRESHOLD`, default `4`); once
  GitHub is busy, pools are balanced proportionally across GitHub-hosted (`ONEIOS_GH_CAPACITY`, default `20`) and the
  self-hosted ARC scale set (`vars.ONEIOS_LINUX_IOS_RUNNER`, `ONEIOS_ARC_CAPACITY`, default `8`) so neither pool sits
  idle while the other builds a backlog (owner `reims` uses ARC for instant 30s `xcode-27` -> Linux `clang-23`/`ld64`
  fallback; `ONEIOS_PREFER_ARC=true` routes all owner pools except Docker-requiring `gunyah-host` to ARC; external/fork
  PRs always stay 100% on `ubuntu-24.04`). If the ARC scale set appears unresponsive (queued ARC jobs waiting at least
  `ARC_STALE_QUEUE_SECONDS`, default `300`, with zero running ARC jobs, or recent ARC jobs cancelled unstarted after
  waiting that long with no newer ARC pickup within `ARC_COOLDOWN_SECONDS`, default `1800`), all Linux jobs including
  `reims` fall back to `ubuntu-24.04` until ARC picks up jobs again or the cooldown elapses. For a pull
  request or a branch push, it
  path-filters both directions: docs-only (`docs/` and top-level `*.md`) skips both runtime and APK; runtime/kernel/tools
  changes skip APK jobs; `app/`-only changes skip `host-tests` and `runtime`. A release's version must be
  `N.N.N[-suffix]` and its commit on `main`. A tag whose GitHub release already exists (published from a build machine by
  `oneios-tool release`, "Releasing from a build machine" below) skips the redundant duplicate tag build.
- **checks**: lightweight ~20s gate on every run: `app/` must be an empty submodule folder; no firmware and no Python in
  git (`check-tracked-files.sh`); key runtime, kernel, Metal, and release invariants (`.github/scripts/check-invariants.sh`);
  `bash -n` and `shellcheck -S error`; and `cargo fmt --all --check` across `runtime`, `tools/oneios-tool`,
  `tools/oneios-gui`, and `tools/sapd`.
- **reims** dispatches `metal-plugin` (`reims_only: true`) on `xcode-27` via `.github/scripts/reims-xcode-dispatch.sh`
  with a 30-second runner-acquisition timeout. If `xcode-27` acquires the job within 30 seconds and succeeds, the Rust
  builder uses Xcode to compile the native guest and signs the Mach-O ad hoc; the job checks `CFBundleExecutable`,
  arm64e and the wire marker, runs `codesign --verify` on a standalone copy, and forwards `ikernel-reims` and
  `ikernel-guest` (plus `guest_toolchain` for main cache seeding). On `main`, both the `xcode-27` job and
  trusted Linux `reims` fallback runs seed `iPhoneOS*.sdk` (with the CoreAudio HAL headers) into private GitHub Actions
  cache (`ci-ios-sdk-v2-<sdk_build>` using the OS-independent `.ci-ios-sdk` path and `enableCrossOsArchive: true`) and
  seed `ci-ios-toolchain-ld64-v2-*` so subsequent runs (including approved fork PRs on `ubuntu-24.04`) can fall back to
  Linux cross-compilation without ever committing SDK files to git, uploading them as workflow artifacts, or shipping
  them in releases.
  If `xcode-27` does not acquire the job within 30 seconds and a Linux iPhoneOS SDK is available (from the private
  `ci-ios-sdk-v2-*` Actions cache, `xtool` on a self-hosted Linux runner, `vars.ONEIOS_IOS_SDK_DIR`, or private
  `secrets.ONEIOS_IOS_SDK_URL`), the queued macOS run is cancelled immediately and `reims` falls back directly on Linux
  (if no SDK is cached or configured yet, it waits for `xcode-27` once to seed the cache). Fork and non-owner PRs never
  schedule onto a self-hosted `ONEIOS_LINUX_IOS_RUNNER` (they stay on GitHub-hosted `ubuntu-24.04`). On Linux it reuses
  `linux-tool`'s `oneios-tool`, uses a preinstalled `IOS_LD` or caches Apple `ld64` + `libtapi` from
  `scripts/setup/ios-toolchain.sh --ld`, and cross-compiles and ad-hoc signs the same `arm64e` Reims bundle and V54
  guest helpers, verifying `arm64e` Mach-O linkage via `oneios-tool ios macho-check --sdk`.
  Ubuntu verifies those hashes after download and again in the unpacked runtime. The native packager restricts the
  five guest paths and verifies the Mach-O types, ad hoc signing identities and service markers. The pinned hosted
  seed excludes Reims.
- **metal-plugin** on manual dispatch uses `xcode-27`. It fetches the pinned public sources, builds
  `NativeAdrenoMetal.bundle` and its `.gpuaddon` sidecar for the selected target, and uploads the bundle, build record,
  check report and build log as a separate artifact. It has no guest image-set input, so it accepts the absence of the
  image-specific linker stubs and uses Xcode's SDK stubs; missing Xcode SDK or linker requirements fail before the build.
  The target must have a checked-in hooks file before any toolchain fetch; a successful run verifies the target marker,
  arm64e binaries, Mach-O check, build record and sidecar, and uploads a SHA-256 manifest. Missing build outputs fail the
  job. It does not publish a release or feed the runtime job.
- A repository-owner PR with equivalent guest inputs reuses verified signed guest outputs from main on Linux when the
  cache is populated, and falls back to `reims` on a cache miss instead of failing immediately. It still runs the full
  package and runtime checks. Fork PRs and releases retain fresh guest builds.
- See [CI compile caches](ci-cache.md) for the package target paths, cache keys, and timing checks.
- **host-tests** is the existing verdict check. On a runtime run, all six `host-test-shards` jobs must succeed;
  a failed or skipped matrix does not pass the gate. The shards run the same focused tools and native iKernel tests,
  ELF and kernel checks, and discover other tracked `*/tests/host.sh` scripts as before. The hosted runtime runs its
  safety scripts and complete Rust workspace unit suite, host and Android Clippy/format checks, and ARM64 smoke/link
  checks on separate runners. Only the ARM64 shard installs QEMU. Running `runtime/tests/host.sh` without arguments
  still runs everything in its original order. The ELF, kernel and other shell checks use a locally built debug host
  `oneios-tool`; the runtime release/Android build profile is unchanged. The CLI tests still validate the three pinned
  XnuPrelink fixtures, phone benchmarks, [KB pairing](port-handoff/kb-fixtures.md) and native upgrades. The iKernel
  shard covers [native IOKit startup](building.md#native-ikernel-host-tests) in its full suite with
  [eight test threads](port-handoff/awdl-test-isolation.md) and retains the separate
  [1,024-descriptor fileport run](port-handoff/fileport-limits.md). Host shards restore separate Cargo caches and only
  trusted main pushes save them. A cold run does not establish the warm timing.
- **runtime** uses the pinned NDK (`28.2.13676358`), Rust and pinned reference caches. The Ubuntu 24.04 jobs resolve
  QEMU and Turnip tools from Ubuntu's package sources so unrelated mirrors cannot block those installs.
  `linux-tool` compiles the non-LTO Linux builder once. The package jobs, Hosted XNU and the Android CLI producer use the
  same-run artifact after checking its checksum and commit. The Android CLI producer cross-compiles with the normal
  release profile as soon as that builder is ready, independently of the Reims Mac job. Runtime packaging verifies
  the Android artifact's checksum, commit and requested version, then applies its usual strip and ELF checks. The
  package test lane still builds its own non-LTO throwaway Android fixtures. The host Rust test and Mac builds still
  compile for their own profiles or platforms.
  The parallel `package-tests` job runs `runtime/package/test.sh`; the `runtime-package` job fetches the kernel
  archives from every pin in `kernel/release-kernel.txt` plus the SHA-256-pinned guest plug-ins defined in
  `.github/release-guest-pin.txt`, verifies the same-run Hosted XNU stage and Android GPU components [as described here](building.md#native-runtime-build-ikernel-and-phone-ikernel),
  built in parallel, and the same-run Galaxy S25 Gunyah host files of the `gunyah-host` job (`oneios-tool build gunyah
  host`: crosvm, the edk2 firmware, the GKI 6.6 host modules and gh-hugepage-reserve; a main build caches them by their
  inputs), then packages with `IKERNEL_DIR="$PWD/out/ikernel" GUNYAH_HOST_DIR=... oneios-tool build package --with-ikernel --with-gunyah <version>`, verifies `drm2kgsl`,
  `runtime/package/elf-check.sh`, archive members, and `.github/scripts/check-phone-tool.sh <version>`, and uploads the
  `oneios-runtime` artifact (`.tar.zst`, `.sha256`, `.runtime.json`, `oneios-tool-<version>-android-arm64`).
  Both the runtime job and publish job reject missing kernels, Adreno/camera bundles, GPU addons, A56 Metal/GL, and
  the Gunyah runtime (`bin/oneios-gunyah`, `"gunyah_runner"`, `lib/gunyah`'s crosvm, firmware and host modules).
  Both also check every native file in `scripts/release/ikernel-members.txt` against the manifest size and SHA-256.
  The local release script checks the same member list after extraction, including the empty wire marker.
  A new release is uploaded as a draft, then published after remote asset digests have been checked.
  The `runtime` verdict still requires both jobs. A workflow edit can change their cache keys, so a cold build is
  not a speed comparison if no compatible fallback is available.
  Dispatch with `publish=false` to verify a versioned build without creating a tag or release.
  For publication the `linux-tool` job also runs on APK-only releases. The release job verifies
  that CLI's digest and commit before rendering the [same Markdown as local releases](building.md#public-release-notes).
- The **Linux APK jobs** run when `app/`, APK CI scripts or the release workflow change, or for an APK release.
  Ubuntu uses the runner's Android SDK platform 37 and build-tools 37.0.0, installing missing components with
  `sdkmanager`. This avoids extracting a cache over directories owned by the runner image. Both jobs install
  `.github/scripts/gradle-central.gradle` in Gradle's `init.d` before building the guest. For the guest and host,
  the script maps versioned `org.jetbrains.kotlin.jvm` requests directly to `org.jetbrains.kotlin:kotlin-gradle-plugin`
  at the version requested by OneOS. This skips the plugin marker POM that
  [failed to resolve in the APK job](https://github.com/akshaynexus/OneiOS/actions/runs/49223084237/job/151429234884).
  [The next APK run](https://github.com/akshaynexus/OneiOS/actions/runs/49225626698/job/151437516672)
  failed on the implementation itself. Its log gives no HTTP status. A [repository transport failure](https://docs.gradle.org/current/userguide/graph_resolution.html#sec:repository-disabling)
  can stop Gradle before it tries a later mirror. Both jobs now put Google's HTTPS mirror of Maven Central
  first for Kotlin and other Central dependencies, including the plugin classpath. OneOS's repositories
  still handle missing modules. Android plugins and AndroidX go to Google Maven first. The mirror, Google
  Maven and Maven Central exclude tribalfs and SESL. Only the configured GitHub Packages repositories
  receive package credentials.
  Both jobs pass `--parallel --build-cache` plus `maxParallelForks` (via
  `.github/scripts/gradle-test-events.gradle`) so JUnit test classes run across all runner cores. `git submodule update --init
  --remote app` (the head of the branch `.gitmodules` names, `oneios`; the commit recorded in OneiOS is printed beside
  it); the token for tribalfs' packages (below); JDK 21 (Temurin); Gradle (`setup-gradle`, its open-source `basic`
  cache); Android SDK platform 37 and build-tools 37.0.0; the debug key of the secret `ONEIOS_DEBUG_KEYSTORE_B64`
  (set since 2026-11-22: the key of `secrets/oneios-debug.keystore`, "The debug key" below; without the secret a key
  of the run's own); `app/scripts/build-guest-manager.sh --debug`; mksh;
  `./gradlew test assembleFullDebug` in `app/app-android` with one worker per CPU, plain per-test start/end logs
  and a 35-minute process-group timeout (the step is capped at 40 minutes); the
  APK's versionName and versionCode from `aapt2 dump badging` (the versionCode must be `app/build.gradle.kts`'s);
  `check-apk.sh` (above). Artifact `oneos-apk`: `OneiOS-<versionName>-debug.apk` and its `.sha256`.
  Both the local release command and CI require the exact full application ID `com.akshaynexus.oneios`
  from `aapt2 dump badging`. This excludes the old manager and the probe. Install the first new APK manually.
  [OneOS `34c5c271`](https://github.com/akshaynexus/OneOS/commit/34c5c271dec8ccef18cbb06a3cdc0de9f7f53fa6)
  tests missing and mismatched native executables with both paths from the root script. Linux host validation
  for [PR #275](https://github.com/akshaynexus/OneiOS/pull/275) passed `:guest:assembleDebug`,
  `test assembleFullDebug` (765 tests, 83 skipped) and `check-apk.sh`. No phone boot.

  **Historical APK checks (November 2026)**
  The commit recorded for `app/` was `ff2e4a6` (2026-11-23: fork branch `sm8850-support` on `5568231`, for `oneios`: the tribalfs packages from their three GitHub Packages registries with the environment's token first, JitPack never asked for them (YMGPwcca/OneOS `ab28274`, `590b4a6`); an early return writes the shmem THP mode back too, which the switch now writes only under its stop lock (part of their `403d8b4`); the Galaxy S26 Ultra warned with what is known, not refused (their refusal not taken: `docs/s26.md`); Gradle tests on the build laptop (:core:model:test :core:safety:test :core:root:testDebugUnitTest): 706, 0 failures) on `5568231` (2026-11-23: fork branch `s928w-support` on `726b66a`, for `oneios`: every S24 Ultra model number, the Canadian SM-S928W with its US bootloader and vendor model too, gets the SM-S928B's iOS 27 card, gate and switch, host-tested in `OneiosTest`, `ProfilesTest` and `OneiosScriptTest`; Gradle tests on the build laptop (:core:model:test :core:safety:test :core:root:testDebugUnitTest): 703, 0 failures) on `726b66a` (2026-11-23: fork `oneios` with `0cd45ad`, the boot screen's bar, and `2ef79b6`, CI signs with the shared key, merged into the upstream merge; the merged tree's Gradle tests on the build laptop: 701, 0 failures) on `6abbf5b` (2026-11-22: upstream OneOS 0.5.32 to 0.5.35 merged into `oneios` (`925a978`: Debloat, PixelOS 17, the Z Fold8's One UI 9.5 files, Bring apps search, Wireless debugging paired in a guest; no iOS script, root verb, stage path or session ABI changed), then the core:root tests' `head` stand-in for `head -c 0` on a Mac (`6abbf5b`); version 0.5.65 (194); on the Mac `./gradlew test assembleFullDebug` built 0.5.64 (193) at `925a978`, 700 tests, 1 failure (that `head`), then `:core:root` 320 tests, 0 failures, 6 skipped; not run on the phone; before it `43fc1b3`: a check that another job blocks waits visibly and starts by itself, the button spins only while a job runs; before it `bc837b4`: status quick by the files' ids, its steps and seconds shown, 20 s without an answer from su is "Root didn't answer", the setup steps on iOS 27's page, clearer runtime and image choices, live hardware-check output, debug builds signed with the shared key; 689 tests, 0 failures, 76 skipped; before it `5ffc71c`, the CI doc on the key, and `84b0ba5`: the pairing files without XnuPrelink's Python sources, kb
  format 2, 688 tests, 0 failures, 76 skipped; before it `7e34fa4`, 2026-11-21: Make iOS image with `make-image` on a
  fresh phone, 688 tests, 0 failures, 74 skipped, an end-to-end test against the real tool; before that `53abb04`): upstream OneOS 0.5.14 to 0.5.31 merged into `oneios`
  (`2d2f26b`, `728db89`), the on-phone kernel update (`133b64a`) and Update the kernel fetching Apple's kernelcache
  on the phone (`53abb04`). Tested on the Linux PC: `./gradlew test` 679 tests, 0 failures, 75 skipped (the shell-script
  suites, which need dash, busybox or mksh, and one test gated on a real tool) and `assembleFullDebug`; not run on the
  phone.
- **apk-script-tests**: the planner resolves one exact OneOS commit for all APK jobs. Ten Linux jobs run the
  two slow root-script test classes; each checks Gradle's results for exactly its assigned tests, failing
  on missing, repeated, failed or unexpectedly skipped cases. The same three fixture-gated integrations may
  skip when their real tool or firmware profile is absent. The main Linux APK build still runs every other unit test,
  builds and verifies the APK, and publishes only if the combined APK verdict passes. Each shard installs any missing
  `mksh`, `busybox` or `nodejs` (the shard list and verify step run under Node) so it also runs on the ARC image.
- **apk-macos**: select `macos_apk_tests` when manually dispatching an APK build to investigate host
  compatibility. It is not part of normal PR/push CI and does not change the Reims Mac build.

- **release**: needs runtime and apk (each a success, or skipped because the dispatch asked for the other only).
  Checks the commit is on `main` and that the tag, when it exists, is at the built commit (a tag is never moved);
  downloads the artifacts, checks their `.sha256` (the runtime's and the phone tool's; and that the APK is the file
  the apk job checked), and creates a draft. A version suffix marks a prerelease. APK-only releases
  use `--latest=false`. Actions calls `oneios-tool release-notes VERSION --no-kit` with the APK version
  and code when present. A rerun preserves the existing body. Adding an APK to a runtime-only tag
  adds the missing updater line once, after the remote asset checks. An existing file with the same
  SHA-256 is left in place. A digest mismatch stops publication.
- Nothing of Apple's is downloaded. Actions are pinned by commit. A rerun needs Actions write, which the agents'
  token may not have; a push starts a new run.

**Cold APK dependency check.** From the repo root with JDK 21, copy the OneOS root build and catalog into
a disposable project. Give it an unreachable Central origin in both sets of repositories. The fresh Gradle
home isolates dependency resolution and leaves existing caches alone. No SDK or package credentials are needed.

```sh
mkdir -p out
d=$(mktemp -d "$PWD/out/apk-deps.XXXXXXXX") || exit 1
mkdir -p "$d/gradle" "$d/user/init.d"
cp .github/scripts/gradle-central.gradle "$d/user/init.d/"
cp app/app-android/build.gradle.kts "$d/"
cp app/app-android/gradle/libs.versions.toml "$d/gradle/"
cat > "$d/settings.gradle.kts" <<'EOF'
pluginManagement {
    repositories {
        google()
        maven { name = "MavenRepo"; url = uri("https://127.0.0.1:1/maven2/") }
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        maven { name = "MavenRepo"; url = uri("https://127.0.0.1:1/maven2/") }
    }
}
EOF
cat >> "$d/build.gradle.kts" <<'EOF'
val probe by configurations.creating
dependencies { probe(libs.junit) }
tasks.register("verifyClasspath") {
    val jars = probe
    doLast { println(jars.files) }
}
EOF
GRADLE_USER_HOME="$d/user" app/app-android/gradlew -p "$d" --no-daemon --no-build-cache --info verifyClasspath
```

On Linux with Gradle 9.8.0 and OneOS `34c5c271`, the old order reproduced the Kotlin plugin error. The
new order downloaded the 2.4.21 POM, module metadata, Gradle 9.6 variant JAR and JUnit from
`maven-central.storage-download.googleapis.com` and both Android 9.4.1 plugins from `dl.google.com`.
The Kotlin plugin JAR matched the SHA-256 from a separate cold Maven Central download. This checks
dependency resolution only. The two CI jobs still run the guest build and host tests.

**tribalfs' packages.** The SESL9 and oneui-design libraries come from GitHub Packages
(`maven.pkg.github.com/tribalfs`), whose Maven registry wants a login even for public packages.
`.github/scripts/packages-token.sh` (the fork's first step, shared by apk and apk-macos) tries the run's own
`GITHUB_TOKEN` (`permissions: packages: read`) on one pom, prints GitHub's answer when it is a refusal, and then
tries the optional repository secret `GH_PACKAGES_TOKEN` (a token with `read:packages`; `GH_PACKAGES_USER` with it,
else the owner's login). The fork's runs read them with their `GITHUB_TOKEN` (HTTP 200, run 43149217074,
2026-11-12). **OneiOS's own `GITHUB_TOKEN` reads them too**: HTTP 200 for the probe pom in the first runs of
this workflow (2026-11-15, runs 43705081715 and 43705167315, both the ubuntu and the macOS job), and the Gradle
builds resolved every tribalfs dependency with it. GitHub lets any repository's `GITHUB_TOKEN` read public
packages; tribalfs' are public. The secret path stays in case GitHub changes that or the packages become private;
no secret is needed today.

**macOS: the fork's unit tests** (the goal: `./gradlew test` passes on the owner's Mac, so that `oneios-tool cycle
--force app` runs there without `--no-test`). Every run of 2026-11-15 passed ubuntu's `./gradlew test
assembleFullDebug` for every fork commit below. On `macos-15` (macOS 15.8.2, Homebrew off `PATH`) every other
module's tests passed, and `:core:root:testDebugUnitTest` gave:

| Run | Fork commit | `:core:root:testDebugUnitTest` on macOS |
|---|---|---|
| 43705081715 (#43) | `820253b`, the head of `oneios` | `theLogVerbsListTheSessionLogsAndReadThemInWholeLines`, `aCheckRunsTheStagedToolAndReportsItsOutputAndExitCode` and `aProcessThatEndsLateAfterSigkillIsWaitedForAtGateA` (`OneiosScriptTest`) failed, then the task hung until the job's 60 minutes |
| 43705167315 (#44, test only) | `479d474`, `fix-macos-tests-2` (OneOS PR #7) | hung until the job's 60 minutes (no test events in the log yet) |
| 43710905603 (#43), 43710921989 (#44) | `820253b`; `479d474` | with the test events and the watchdog: PR #7 fixes the first two failures (431 passed); `aProcessThatEndsLate...AtGateA` fails on both; both hang in `aHungToolIsEndedAtTheLimitAndWhatItChangedIsPutBack`. The watchdog's process list and `jstack`: `oneios_root.sh check levels` and its stand-in `brightctl levels` still running after 25 minutes, the test reading their output |
| 43714546247 (#44) | `8c6fae1`, `fix-macos-tests-3` (OneOS PR #9: #7 and a third round: `now` without `date +%N`, a `cat` stand-in for `/proc/PID/cmdline`) | no hang: the task ran to its end, 270 tests, 4 failed (`aProcessThatEndsLate...AtGateA`, `theReturnsLogSaysWhoReturnedAndHow`, `aChatteringHoldOfTheRockerStillReturns`, `StageScriptTest.removeSystemDeletesOnlyTheSystemSetUpNow`), 2 skipped |
| 43717760387 (#44) | `406f008`, `fix-macos-tests-3` (a fourth round for those four) | 270 tests, 1 failed: `theReturnsLogSaysWhoReturnedAndHow` (the return log's lines twice); Gate A, the chatter and the `find` test pass |
| 43720242712 (#44) | `433cb0c`, `fix-macos-tests-3` (the return log) | **passes**: `./gradlew test` BUILD SUCCESSFUL on macOS, core:root's 270 tests with the 2 skipped as before. The same run's ubuntu job failed one test, `aReadyGuestIsLeftRunningPastTheDeadline` (a race of the test at its wakelock line, passed in every run before; fixed in `200263f`) |

The causes and the fixes are in OneOS PR #9 and the fork's `docs/oneios.md` ("The third round", "The fourth
round"): the tests' stand-ins and timing on a Mac, and one line of `oneios_return.sh` that is read only with a test
root (`ONEIOS_TEST_OUT_IS_LOG`, set by the test where there is no `/proc`: the return log written once); on the
phone the script is as before. The head of `oneios` stays red on
macOS until #9 (or #7 and #9) is merged; the job is no release gate.
On the owner's Mac (2026-11-22, not CI; JDK 21, dash, Homebrew's GNU tools on `PATH`), the fork at its upstream 0.5.35
merge (`925a978`): `./gradlew test assembleFullDebug` 700 tests, 1 failure, `StageScriptTest.debloatWritesTheListOrNothing`
(BSD's `head` refuses `head -c 0`, which upstream's debloat verb sends for an empty list); with the tests' `head`
stand-in (`6abbf5b`) `:core:root:testDebugUnitTest` 320 tests, 0 failures, 6 skipped.

**The 3D GPU in a release.** The runtime job fetches Droid-VM's virglrenderer (`scripts/setup/get-references.sh virglrenderer`) before the host tests and the package, on every build, and refuses a package whose `xnuhost` or `gpuctl` was built without drm2kgsl. Without that checkout both build 2D-only and only say so at run time: runtime 0.1.1 was published that way and its GPU check failed on the phone with "this build has no drm2kgsl". 0.1.3 is the first release with the check (0.1.2's run failed to link: a stale 2D-only `gpu3d.o` from the host tests beside the real drm2kgsl; the fetch now runs before the host tests and `gpu3d.o` rebuilds when the drm2kgsl setting changes). Before 2026-11-15 only the tag's run fetched it; pull requests built 2D-only.

**oneios-tool for the phone (from 2026-11-15, branch `app-oneios-tool`; no tagged release has it yet).**
`.github/scripts/check-phone-tool.sh VERSION` checks `oneios-tool-VERSION-android-arm64`: its `.sha256` line names it
and matches; it is byte for byte the package's `bin/oneios-tool`, which `runtime.json` lists with that SHA-256 and mode
0755; it is an AArch64 PIE for `/system/bin/linker64` with no `.symtab` and no DWARF section (Rust's allocated `.debug_gdb_scripts` stays). **Why in the runtime
package and not in the APK** (as `lib/arm64-v8a/liboneios-tool.so`):
- *Root's exec and SELinux:* the fork's root script already runs the staged runtime's `bin/` files as root, and only
  the one whose SHA-256 it recorded at staging (`check`: the phone checks; `tool`: this one). The same rule covers the
  tool with no new path. An APK's native folder (`/data/app/~~.../lib/arm64`, `apk_data_file`) is a second place root
  would exec from, with a label of its own and a path that changes with every install; not proven on the phone.
- *Updates apart from the app:* the tool's code lives in OneiOS and changes with the runtime and the kernel (its
  `prelink`, `image` and `ioslog` follow them); in the package it updates with each runtime release, without a new APK,
  and the version the app talks to is the one beside the xnuhost it serves.
- *Size:* 14,756,048 bytes stripped, and the `0.0.0-ci` package with it 5,709,276 bytes (CI run 43721746429 of `aad064f`, with `serve`; v0.1.9 without the tool: 805,244);
  in the APK every user would carry it, also those who never set up iOS.
- *What it costs:* no tool before a runtime is staged. The flows need a staged runtime anyway (the Make iOS image step
  starts with the runtime download), and the runtime's own import keeps root's shell checks, so no step needs the
  tool before it is there.

## The kernel in a release

Apple's kernelcache is in no release, runtime or APK. The fork's Update the kernel downloads each phone's own copy
from Apple's server with the runtime's `oneios-tool` (`fetch` of the profile's `kernelcache` member, about 23 MB,
checked against the profile's size, CRC-32 and SHA-384) and decodes it on the phone (`im4p`; the result's SHA-256
must be the fork's `kb/kb.json` `kernelcache_sha256`), then prelinks the package's `kernel/xnu.macho` into
`kernel.kc` there (`oneos/interface.md`, "Update the kernel"). So the runtime package must keep shipping
`lib/profiles/ios-27.0.1-iPhone18-2.toml`, a `bin/oneios-tool` with `fetch`, `im4p` and `prelink`, and a releasable
kernel. Measured on the Linux PC 2026-11-21: fetch 12.4 s, im4p 0.1 s, prelink 2.8 s and 698 MB; not run on a phone.

Make iOS image on the phone (fork `7e34fa4`) needs a runtime release whose `bin/oneios-tool` is built from OneiOS main at
or after `b70fa16` (`make-image` with the AEA decryption) and whose `runtime.json` has `kernel`. v0.1.12's tool has no
`make-image`, so with it the app stages the latest release and, when that is still v0.1.12, says "This runtime can't
make the image yet" (v0.1.13 is the first release with it). The app compares the release asset's version (`oneios-runtime-<version>-arm64.tar.zst`) with
`runtime.json`'s `version`; they must be the same text, or the app downloads the runtime again on every run. The APK
carries only the pairing files in `assets/kb/`, nothing of Apple's; the phone fetches the IPSW members and the AEA keys
from Apple. On the Linux PC the whole set from nothing (`oneios-tool image build`, empty inputs, the v0.1.12 kernel)
took 322 s with the download, peak 1,032 MiB, 37.1 GB asked (docs/agents.md, 2026-11-21).

The pairing files' format (2026-11-22): the fork's `assets/kb/` is format 2 (`kb.json` `"kb": 2`: `match/` holds the
reviewed fixtures alone; format 1 also carried XnuPrelink's three Python sources, which the matcher signature of the
tools up to v0.1.13 was over). A runtime's `bin/oneios-tool` reads format 2 when its `serve` hello has `"kb": 2`
(OneiOS main at or after `de6b429`; v0.1.13 and older have no `kb` and refuse a `match/`
without `fileset_match.py`). So an APK of format 2 goes with a runtime release after v0.1.13: with an older staged
runtime, Update the kernel stops with "get the latest OneiOS runtime" and Make iOS image stages the newest one.
Since 2026-11-25 the fork's pairing folders are written by `oneios-tool app kb BUILD` from this checkout's records
(`assets/kb/` for 24A446, `assets/kb-24B156/` for iOS 27.2.1); `app kb BUILD --check` before a release says whether the
fork's copy is the records' (tools/oneios-tool/README.md, "app").

Make iOS image and the packed profiles (issue 75, 2026-11-23): a runtime packs every file of `profiles/` in
`lib/profiles/` (v0.1.13 ... v0.1.15: four, v0.1.16: five, two of them host records). The app's `make-image` up to fork
`ff2e4a6` (APK 0.5.68 of v0.1.16 and the CI prereleases up to 0.5.74) named no `profile`, and the tools up to v0.1.16
take a default only from a folder of one file: every Make iOS image was refused `usage` ("holds 5 profiles: give
\"profile\"") before its download, which the app says as "OneOS and the runtime don't agree". The fork names the
profile since `62a2383`, so an APK with it works with the v0.1.16 runtime as it is; the tool after v0.1.16 also
chooses it itself (the staged kernel's iOS for iPhone18,2; `tools/oneios-tool/README.md` `make-image`). The same
screen showed "oneios-tool 0.1.0 · 8 threads": `hello`'s `tool` was the crate's version in every release up to
v0.1.16. `oneios-tool build package` now builds the phone's tool with `ONEIOS_VERSION=VERSION`, and its hello says the
release's version.

The kernel is not built in CI. A build machine builds it (`kernel/README.md`), and:

1. `kernel/publish.sh` packs a kernel folder (`xnu.macho`, its build record `xnu.macho.build.json`, the series
   report `series.txt`) as `<build id>.tar.zst` (`xnu-12377.121.6-ios-27.2.1-24B156-<12 hex>.tar.zst` for the default profile) in
   `out/kernel/publish/`, prints its SHA-256 and the line for step 2, and with `--upload` uploads it to the release
   `kernel-<build id>` of this repository. It runs the runtime package's own check first (`oneios-tool package
   check`: a record of this builder, of these bytes, not prelinked, no kernelcache kext, no restricted source).
   Which folder: `kernel/publish.sh --hosted NAME` is `out/kernel/current-hosted-NAME` (`kernel/build-hosted.sh
   HOSTED_OUT=NAME`; `--hosted lead` is `out/kernel/current-hosted`); `KERNEL_DIR=DIR` any folder; neither:
   `out/kernel/current` (the VM kernel of `kernel/build-linux.sh`, which xnuhost does not run). Before 2026-11-21
   the script still called the deleted `runtime/package/pack.py`, so it could not pack anything.
2. `kernel/release-kernel.txt` gets one line, `kernel-<build id> <sha256 of the archive>`, in a commit. Since 2026-11-25
   each line after the first is another iOS build's kernel (currently iOS 27.0.1: `kernel-xnu-12377.121.6-ios-27.0.1-24A446-...`):
   `oneios-tool release` downloads and checks each and packs it as `kernel/<build>/` (`KERNEL_MORE_DIRS`), and
   builds the Metal plug-in for every target of its `METAL_TARGETS` (`lib/guest/<build>/`). The CI runtime staging also reads every pinned kernel and requires matching guest files from its verified seed.
3. The runtime job (of every build, not only a release) downloads that archive (from the release of that tag in the
   repository the workflow runs in; a fork whose CI keeps our `kernel/release-kernel.txt` and has no such release takes it
   from akshaynexus/OneiOS, where `kernel/publish.sh` uploads it: since 2026-11-25, ported from
   orumanayurpanjayat-ux/OneiOS `79cf4fb`/`d5018d0`, CREDITS.md; not yet run in a fork's CI), checks the SHA-256, and `oneios-tool build package` checks the build record
   again before the kernel goes into the package as `kernel/xnu.macho` and `kernel/xnu.macho.build.json`;
   `runtime.json`'s `"kernel"` is then `{"path": "kernel/xnu.macho", "build_id", "sha256", "xnu", "profile",
   "record": "kernel/xnu.macho.build.json"}`, taken from the record.

Without `kernel/release-kernel.txt` the runtime package has no kernel (`"kernel": null`).

**The kernel to release is the hosted one, built with `ONEIOS_CRYPTO=original`** (the owner's call of 2026-11-21):
the OneOS app's update pulls the runtime package, pairs its `kernel/xnu.macho` with the phone's own Apple
kernelcache (`oneios-tool serve prelink`) and boots the `kernel.kc` it made. The default hosted kernel
(`ONEIOS_CRYPTO=source`) links UniXNU's source corecrypto (corecrypto-2023, Apple's Internal Use License): its
record lists it in `restricted_sources`, says `"releasable": false`, and both `kernel/publish.sh` and
`oneios-tool build package` refuses it. The steps for a release kernel:

```sh
scripts/bg.sh kernel-release env HOSTED_OUT=release ONEIOS_CRYPTO=original kernel/build-hosted.sh
#   -> out/kernel/current-hosted-release/{xnu.macho, xnu.macho.build.json, series.txt}; the build fails when the
#      record is not "releasable": true
scripts/bg.sh prelink-release env KERNEL=out/kernel/current-hosted-release/xnu.macho OUT=out/kernel/24B156-release kernel/prelink/build.sh
#   audit and stubs-check must pass; then stage out/kernel/24B156-release/kernel.kc for a phone boot (building.md section 6)
kernel/publish.sh --hosted release          # pack and check; --upload only for the build to release
```

The hosted build record (`oneios-tool kernel build-record finish --kernel FILE --post-link STEP...`, written by
`kernel/build-hosted.sh` since 2026-11-21) is the record of the file the build leaves, after `kernel hosted-fixup`
and (source only) the seal: its `sha256`, `bytes` and `macho` are that file's; `patches` are the board series and
`kernel/patches/oneios-hosted/series` in order (plus `optional/original-corecrypto-only.patch` for original);
`profile` is the OS profile (`ios-27.2.1-24B156` by default); `defconfig` `oneios_hosted_defconfig`; `hosted: true` and
`post_link` (`["hosted-fixup"]` for original, `["seal", "hosted-fixup", "seal"]` for source) are its own fields, and
the post-link steps are part of the build id. Whether the source corecrypto is linked is counted, not assumed:
`linked.XNU_SOURCE_CORECRYPTO14` gives how many of the archive's global symbols
(`tree/build/corecrypto-2023/libcorecrypto_kernel_noasm-namespaced.a`, 1191) are external symbols of the kernel
(`in_kernel`): 878 for a source kernel, 0 for original. A configuration that builds the archive is restricted when
`in_kernel` is not 0 or the archive cannot be read. The 18 `cc*` symbols an original kernel still has are XNU's own
APSL `osfmk/corecrypto` (`ccsha256_di`, `ccdrbg_*`), not the archive's.

The first release candidate (2026-11-21, not uploaded; the lead publishes it after review): build
`xnu-12377.121.6-ios-27.0.1-24A446-703a6b34e73f`, `xnu.macho` 24,488,792 bytes, SHA-256
`326e2144d512d78990d6c0cd0e2c7ffdf2696b0fdb03cb05827a2be59b5a040c`, 166 patches, `"releasable": true`; archive
`out/kernel/publish/xnu-12377.121.6-ios-27.0.1-24A446-703a6b34e73f.tar.zst`, line
`kernel-xnu-12377.121.6-ios-27.0.1-24A446-703a6b34e73f 4cf558f572443d2f6e9f14d629ab4705fa596ec52b595861735a46b1fa61d980`.
CI's step was replayed with it (the archive unpacked, `REQUIRE_KERNEL=1 KERNEL_DIR=... oneios-tool build package
0.0.0-kcheck`): `runtime.json`'s `"kernel"` names that build id and SHA-256. An earlier build of the same day
(`...-5f699bc0f23e`) is not a candidate: it has the old hosted 0068 and dies at launchd. What was proven for it: kernel/README.md "Releases and licences".

The kernel of v0.1.16 (2026-11-23, built on the build laptop, uploaded): `xnu-12377.121.6-ios-27.0.1-24A446-776f6c56613a`,
`xnu.macho` 24,626,200 bytes, SHA-256 `b074db5e18603205d547d2ed083f7ea9be2a5dffb8f9278ef8e4ebe70035be06`, hosted patches
to 0087 (0084 MobileGestalt cache, 0085 Edge spill, 0086 Actuator chain, 0087 bluetoothd's HCI transport),
`"releasable": true`; archive 6,439,987 bytes, SHA-256 `e841b035...`, release `kernel-xnu-...-776f6c56613a`. Its prelink
(`out/kernel/24A446-release/kernel.kc`, SHA-256 `f499f3ae...`): audit 2711 paired, 93 on the stub, 0 failures;
`prelink stubs-check` 666 good, 0 bad; `kernel/tests/host.sh` 8 of 8. Not booted on the phone before the release.

The kernel of v0.1.18 (2026-11-23, built on the build laptop in the `t3/enable-jobs-0092` worktree, uploaded from the
main checkout with `kernel/publish.sh --hosted jobs --upload`): `xnu-12377.121.6-ios-27.0.1-24A446-c889b14b24f3`,
`xnu.macho` 24,608,768 bytes, SHA-256 `72b67dff4838e9677bcd65747cadff8fa89fb04ae8fc10a9c70242884b91aa88`, `main`'s hosted
series to 0092 (after v0.1.16's: 0088 the camera's model name `OneiOSAP`, the fix for no sound; 0089 the scheduler's
completion step; 0090 the boot add-on; 0091 no pull-back of spilled threads; 0092 the jobs policy), original
corecrypto, `"releasable": true`. Its `series.txt` checked against `main` before the upload: the 174 tracked patches
and the 3 generated ones (equal to v0.1.16's) all match. Archive 6,438,794 bytes, SHA-256 `60b86a55...`, release
`kernel-xnu-...-c889b14b24f3`. Its prelink (`out/kernel/jobs-24A446/kernel.kc`, SHA-256 `aef14856...`): audit 0
failures, `kernel/tests/host.sh` 8 of 8. **Booted on the phone before the release** (2026-11-23 13:45, `boot-jobs`:
0092's 134 jobs, the wallpaper gallery loads; that session ended in xnuhost's GPU renderer, the fault v0.1.18's
runtime fixes, not in the kernel).

The kernel of v0.1.22 (2026-11-24, built on the build laptop in the `release-kernel-a56` worktree and branch:
`096f1e76`, the commit that pinned c889b14b24f3, plus main's 0004 (`a59eb64`) and 0012 (`54f47be`), uploaded from
there with `kernel/publish.sh --hosted release-a56 --upload`): `xnu-12377.121.6-ios-27.0.1-24A446-7d540ae9e518`,
`xnu.macho` 24,656,672 bytes, SHA-256 `0a37d06ed64d61b7e66d13f97fd90ca97348ff57c66f0f983685d1b83d8dbdf4`, the same
hosted series to 0092 as v0.1.18's kernel, with one change: hosted 0004 runs `newfs_apfs` again without `-x` when it
exits 64 (usage). iOS 16.5's `newfs_apfs` has no `-x`, and the Galaxy A56's first boot of our image panicked with
"offline scratch Data mount failed: 5" (issue 73, [a56.md](a56.md)). 0012's hunk is moved onto that loop. Main's later
patches (0093 to 0101) are left out on purpose: the S24 Ultra keeps the kernel it booted. Original corecrypto,
`"releasable": true`, 177 patches. Archive 6,460,689 bytes, SHA-256 `4ffa3f609ff15f35c3de47d19561197629ad752c36a4c50b5819c65230cf3e64`,
release `kernel-xnu-...-7d540ae9e518`. Its prelink (`out/kernel/24A446-release-a56/kernel.kc`, SHA-256
`f5ddb36983d81c60...`): audit 2711 paired, 93 on the stub, 0 failures. **Not booted** on any phone before the release
(the owner's 2026-11-24 rule: no qemu boot; the A56 user's boot is the test).

The kernel pinned after v0.1.23 (2026-11-24, `port/a56-full`; for the next release; v0.1.23 has v0.1.22's kernel): built on the build laptop in the
`release-kernel-a56` worktree and branch (`82fa3b0`: v0.1.22's kernel, 096f1e76's series to 0092 with main's 0004 and
0012, plus the new hosted 0102-0107), `HOSTED_OUT=release-a56c ONEIOS_CRYPTO=original kernel/build-hosted.sh`, uploaded
from there with `kernel/publish.sh --hosted release-a56c --upload`: `xnu-12377.121.6-ios-27.0.1-24A446-16bd44f9d737`,
`xnu.macho` 24,675,504 bytes, SHA-256 `03a777fd9767e2c3bc89d1d84f6987c238b6fa265c5f956c346e4c25863cf5a7`, 183 patches,
`"releasable": true`. Archive 6,449,789 bytes, SHA-256
`6c198b67494ee366290bb126184a1c7d04b406d55784349ae58c05fd08736ba7` (downloaded again from the release and checked),
release `kernel-xnu-...-16bd44f9d737`. What it adds: the other Galaxy A56 fork's iOS 16.5 kernel fixes (touch 0103,
configd's IONetworkStack entitlement 0104, LaunchServices' keep 0105, logd's flush at a graceful return 0106, the
queue-head dump 0102) and 0107, iOS 27's port policy left off for an iOS 16 userland (the EXC_GUARD kills of
SpringBoard and the daemons in the A56 logs of 2026-11-24 20:05 and 20:31; [a56.md](a56.md) "The second port"). Each
is off for iOS 27: 0103-0105 act on boot arguments xnuhost adds only for a 20F66 image set, 0107 on 0068's
`oneios-legacy-registered-ports=1`, which only a 20F66 image passes, 0106 only on a graceful return (the galaxy-a56
row), so the S24 Ultra runs v0.1.22's kernel code. Main's 0093-0101 are still left out. Its prelink
(`out/kernel/24A446-release-a56c/kernel.kc`, SHA-256 `cb7d7e30287f3be5...`): audit 2711 paired, 93 on the stub, 0
failures. `kernel/tests/host.sh` 12 of 12 (with 0103's conversion test). **Not booted** on any phone. (A first build
without 0107, `...-8b2943c5003a`, was uploaded an hour before and deleted when 0107 came; nothing had pinned it.)

The kernel pinned after v0.1.24 (2026-11-24, fix/a56-ios16-faults; for the next release; v0.1.24 has `16bd44f9d737`):
built on the build laptop in the `a56-ios16-relk` worktree, branch `a56ios16/release-kernel-a56`, pushed as
`release-kernel-a56` (`0888d97`): `16bd44f9d737`'s branch (`82fa3b0`) plus main's 0108 (`b5e706a` cherry-picked as
`2786c3d`: the A56's GPU accelerator, the kernel part the a56-gpu work had prepared on `a56gpu/release-kernel-a56` as
`f8def7dad866` and not published; this kernel carries it, so there is one A56 kernel) and hosted 0109 (an iOS 16
userland's fat binaries run their arm64 slice: webbookmarksd's crash loop, [a56.md](a56.md) "The faults of the v0.1.24
boot"). `GH_TOKEN=$(gh auth token) HOSTED_OUT=a56ios16-rel ONEIOS_CRYPTO=original kernel/build-hosted.sh` (325 s; the
token because the DriverKit headers' GitHub API fetch had hit the anonymous rate limit), uploaded from there with
`kernel/publish.sh --hosted a56ios16-rel --upload`: `xnu-12377.121.6-ios-27.0.1-24A446-181d8bf2d60a`, `xnu.macho`
24,676,528 bytes, SHA-256 `3a57807cd4ec5a9e9ac93bbed620ac3bb97d23cfb921efd1623310bded645814`, 185 patches,
`"releasable": true`. Archive 6,481,558 bytes, SHA-256 `e5ec24121664951a7f6f1c71a2a49996b5244519062642fc6b864f91be5122b0`
(downloaded again from the release and checked), release `kernel-xnu-...-181d8bf2d60a`. Both new patches are off for
iOS 27: 0108 acts only with `oneios-gpu-amd=1` on an AMDGPU capset, 0109 only with 0068's
`oneios-legacy-registered-ports=1`, which only a 20F66 image passes. Its prelink
(`out/kernel/24A446-a56ios16-rel/kernel.kc`, 96,288,768 bytes, SHA-256 `0dc78acf9d5df493...`): audit 2711 paired, 93 on
the stub, 0 failures. `kernel/tests/host.sh` there 9 of 9. **Not booted** on any phone (no A56 here, no qemu boot).
The runtime half of the same fixes (the CoreImage text fixup, the iOS 16.5 product-id and serial number) is xnuhost's,
on main: the next runtime release carries both.


The A56 kernel built after v0.1.25 (2026-11-25, the a56-gpu work; **uploaded and pinned** 2026-11-25 from the build
laptop: the earlier upload attempts were refused by a session's permission check). In the `out/a56gl-relwt` worktree, branch
`a56gl/release-kernel-a56`, pushed as `release-kernel-a56` (`4140abe`, a fast-forward on `0888d97`): `181d8bf2d60a`'s
branch plus the kernel part of main's `dde7daa` (the A56's OpenGL ES for CoreAnimation: with `oneios-gpu-amd-gl=1` the
A56 accelerator names `IOGLESBundleName` `OneiOSRadeonGL`, and the `oneios-gpu-amd-cpu` processes see that key while the
Metal keys stay hidden; [a56-gpu.md](a56-gpu.md) 4a). `GH_TOKEN=$(gh auth token) HOSTED_OUT=a56gl-rel
ONEIOS_CRYPTO=original kernel/build-hosted.sh` (360 s): `xnu-12377.121.6-ios-27.0.1-24A446-5966e71ce2aa`, `xnu.macho`
24,656,856 bytes, SHA-256 `ce002f1cf41e9ebd01b9ad14188d0d2d684ba6d58a35e7ac1b557c0d68847d03`, 185 patches,
releasable. `kernel/publish.sh --hosted a56gl-rel` packed `out/a56gl-relwt/out/kernel/publish/xnu-12377.121.6-ios-27.0.1-24A446-5966e71ce2aa.tar.zst`,
SHA-256 `e64762251fb8c00a291b6295a4c13d18ee3ae817590482dc1e996350fc365a18`. Its prelink
(`out/kernel/24A446-a56gl-rel/kernel.kc`, 96,272,384 bytes, SHA-256 `f9bf8f7a82ef1d05...`): audit 2711 paired, 93 on the
stub, 0 failures. `kernel/tests/host.sh` there 9 of 9, the golden test 15 of 15. The new switch is off for iOS 27 and
for an A56 without the GL bundle (xnuhost adds `oneios-gpu-amd-gl=1` only when the gpuaddon carries it). Published on the build
laptop with `cd out/a56gl-relwt && kernel/publish.sh --hosted a56gl-rel --upload`: release
[`kernel-xnu-12377.121.6-ios-27.0.1-24A446-5966e71ce2aa`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-5966e71ce2aa)
(prerelease), archive 6,448,542 bytes, downloaded again with `gh release download` and checked: SHA-256
`e64762251fb8c00a291b6295a4c13d18ee3ae817590482dc1e996350fc365a18` (GitHub's asset digest agrees). `kernel/release-kernel.txt`
pins it in place of `181d8bf2d60a` (which had the Metal half, 0108, but not this GL key), so the next release's runtime
names it and Update the kernel builds the A56's kernel.kc from it. **Not booted** on any phone.

The **iOS 27.2.1 (24B156) kernel** (2026-11-25, [ios-27.2.1.md](ios-27.2.1.md); **uploaded and pinned** 2026-11-25 from the
build laptop as the second line of `kernel/release-kernel.txt`): `ONEIOS_OS_PROFILE=ios-27.2.1-24B156
ONEIOS_CRYPTO=original HOSTED_OUT=ios272 kernel/build-hosted.sh` on main's series (the same series as `5966e71ce2aa`),
`xnu-12377.121.6-ios-27.2.1-24B156-23df94f24c01`; its collection `09df2833` (prelink audit 0 failures, stubs 666 good).
`kernel/publish.sh --hosted ios272 --upload`:
[`kernel-xnu-12377.121.6-ios-27.2.1-24B156-23df94f24c01`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-23df94f24c01)
(prerelease), archive 6,463,279 bytes, SHA-256 `4d429519e9e56fb84f512fa805c7b4d0bbcf1bda51fed8ce6deb0fbfe5a20564` (downloaded
back; GitHub's digest agrees). An earlier pack of the same folder had `28a57a37…`: packing again stamps new file times in the
archive; its three files (`xnu.macho` `3439037c…`, the record, `series.txt`) are byte for byte the same. **Not booted.**

The **release kernels of main `0f4ad03`** (2026-11-25; **uploaded and pinned** from the build laptop; both lines of
`kernel/release-kernel.txt` replaced): main with fix/audio-volume-rt (`oneios-audio-rt`, `oneios-audio-curve`),
fix/codec-irq (`oneios-codec-irq`, edit 7 of the codec archive), fix/s24-fps-heat-camera (`sheng-vsync-min=60`) and
fix/sensors-als (the HID archive's SPU motion devices and light sensor) merged on the owner's word **without a phone boot
and with the merged tree's tests skipped**. `HOSTED_OUT=rel24a ONEIOS_CRYPTO=original kernel/build-hosted.sh` (314 s, 193
patches, releasable): `xnu-12377.121.6-ios-27.0.1-24A446-ec527eee8e69`, `xnu.macho` `f7ed2b9a…`, collection `4944456b…`
(`kernel/prelink/build.sh`: 2711 paired, 93 on the stub, 0 failures); `HOSTED_OUT=rel272 ONEIOS_OS_PROFILE=ios-27.2.1-24B156`:
`xnu-12377.121.6-ios-27.2.1-24B156-1ff040fc5c9b`, `xnu.macho` `e5129d1e…`, collection `4ef7fbd5…` (2710 paired, 0 failures).
`kernel/publish.sh --hosted rel24a --upload` and `--hosted rel272 --upload`:
[`kernel-…-24A446-ec527eee8e69`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-ec527eee8e69)
SHA-256 `16979b9e53977782e54d8e7f5ccb205492750f040e65d469a9655abff6611967` and
[`kernel-…-24B156-1ff040fc5c9b`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-1ff040fc5c9b)
SHA-256 `96d7b2e6ad2f263d31ac39efead6700501623c8428e28b892cf966efa36278cb` (both downloaded back: the SHA-256, GitHub's
digest and `xnu.macho` agree). The app's pairing files match these records (`oneios-tool app kb 24A446 --check`, `24B156
--check`: none changed). On the way: the toolchain layout's links now name `out/toolchain`'s real path (`598f7ce`) and
`kernel/prelink/build.sh` removes a stale `aligned-reference.json` before its weak list (`2b715ce`). **Not booted.**

The **release kernels of the motion fix** (2026-11-25; **uploaded and pinned** from the build laptop; both lines of
`kernel/release-kernel.txt` replaced; merged into main as `ccd0c1e` on the owner's word **without a phone boot**):
fix/motion-spu-clash `caf5b6a`, the fix of v0.1.29's panic ("class AppleSPUHIDDevice is a duplicate"): IOKit loads the
kext of every matching personality before it starts the best one, and `com.apple.driver.AppleSPU`'s gesture driver
matches the motion devices' `{0xff0c,3}` on the SPU transport; AppleSPU and the four kexts that link it
(AppleALSColorSensor, AppleEmbeddedLightSensor, AOPTouchKext, AppleHIDTransportSCMCommon) are left out of both
collections (`prelink roots`: 130 to 125 roots), the HID archive refuses its motion classes when AppleSPU is in the
collection, and xnuhost gives the motion device only when `kernel.kc` has no AppleSPU entry. `HOSTED_OUT=motion24a`:
`xnu-12377.121.6-ios-27.0.1-24A446-abc62d7cd36e` (`xnu.macho` `37792182…`, collection `ca2d9187…`, audit 0 failures, 82 on
the stub); `HOSTED_OUT=motion272`: `xnu-12377.121.6-ios-27.2.1-24B156-e90fb6a59da6` (`xnu.macho` `a10fe0a4…`, collection
`08f46a72…`, audit 0 failures). `kernel/publish.sh --hosted motion24a --upload`, `--hosted motion272 --upload`:
[`kernel-…-24A446-abc62d7cd36e`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-abc62d7cd36e)
SHA-256 `07d667cf74a0825fc6845c534df8e49ae800e25f3a2c8af7bc3d743521485650`,
[`kernel-…-24B156-e90fb6a59da6`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-e90fb6a59da6)
SHA-256 `e8a8b434eb08a6ac83bb6e4594102a57667ffc016c803c02c98ba4a89b27d8cf` (downloaded back: the SHA-256, GitHub's digest and
`xnu.macho` agree; both releasable). The app's pairing files do not change (`app kb --check`). **Not booted.**

The **release kernels of main `82e1d4bc`** (2026-12-07; **uploaded and pinned** from the build laptop; both lines of
`kernel/release-kernel.txt` replaced): replaces the Dec 1 `v0.1.55` kernels (`f0de0d88fa28` / `7a5d4b40cdfd`, which
stopped at patch `0115` and still advertised `{0xff0c, 3}` Wake Gesture in `DroidVMMotionHid.inc`, causing a
`CMWakeGestureManager` 3× `SIGABRT` → `launchd` `initproc exited` crash loop once `v0.1.58` turned on `product-id=auto`).
Brings hosted patches `0116`–`0126` (including `0119` `backboardd` shader-graph hotfix, `0118` FairPlayIOKit, `0121`/`0124`
sapd/oslog, `0117` malloc-reclaim, `0126` reusable-keep) and `6cc8538f` (strips `{0xff0c, 3}` and registers exact SPU
`IOHIDEventDriver` personalities). Built with `oneios-tool build kernel --profile 24A446|24B156 --out rel-20261207 --crypto original`
(210 patches, 0 source corecrypto symbols, releasable; 0 hits of `06 0c ff 09 03 a1 01 c0` in both `xnu.macho` and `kernel.kc`):
- `24A446`: [`kernel-xnu-12377.121.6-ios-27.0.1-24A446-f3dd0cfa15c2`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-f3dd0cfa15c2),
  `xnu.macho` `2a276d2e…` (25,058,200 B), collection `89ea762a…` (`audit: 2707 paired, 82 on the stub, 9 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive 6,567,017 B, SHA-256 `5e298633ca40103ac10c8e34dea2303b2f2a25a7c06c5a7d50b55c508bf1f1b3` (GitHub digest verified). **Host-tested / prelink-audited only.**
- `24B156`: [`kernel-xnu-12377.121.6-ios-27.2.1-24B156-099ef5dbcf66`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-099ef5dbcf66),
  `xnu.macho` `7fce3162…` (25,058,200 B), collection `5fc978bd…` (`audit: 2708 paired, 82 on the stub, 8 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive 6,565,714 B, SHA-256 `b0d9861ec9eedd1de0e9585b463b1dfb280d272a513ee11ec2be70b0034c0607` (GitHub digest verified). Same kernel series & `6cc8538f` fix phone-booted on S24 Ultra in Boot 15k/15l (source-crypto); original-crypto build **host-tested / prelink-audited only**. Note: `app`'s `kb-24B156` assets still predate `afa7da0b` (IOSurface metaClass pairing) until the next `OneOS` app update.

The **release kernels of main `402ce695`** (2026-12-07; **uploaded and pinned** from the build laptop for `v0.1.62`; both
lines of `kernel/release-kernel.txt` replaced): brings PRs #135/#136/#137 (AWDL fixes, Apple ID/activation/location
shims, AKS selectors, `0127` Data VFS protection, `0128`), concurrent Control Center torch in `drivers/camera/`
(`oneios_camera_session_torch` + non-locking selector 0 `INFO` and standalone `ONEIOS_CAMERA_TORCH`), Wonder 1.6+
`OneiOSAwdl` updates (silent `EOPNOTSUPP` for companion Skywalk ioctl 293), and opt-in
`0129-container-map-and-dataprotect.patch` (`oneios-container-fix=0` by default). Built with
`oneios-tool build kernel --profile 24A446|24B156 --out rel-20261207-v0162 --crypto original` (213 patches, 0 source
corecrypto symbols, releasable):
- `24A446`: [`kernel-xnu-12377.121.6-ios-27.0.1-24A446-c8f4f683cafd`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-c8f4f683cafd),
  `xnu.macho` `73c204c6…` (25,074,520 B), collection `852e0ce0…` (`audit: 2709 paired, 82 on the stub, 7 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `d2ebf742830f598a3e006ff30612d7fb7442a97bf0c172cbe1435f59e9dddee4`. **Host-tested / prelink-audited only (not phone-booted).**
- `24B156`: [`kernel-xnu-12377.121.6-ios-27.2.1-24B156-21578d7331e6`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-21578d7331e6),
  `xnu.macho` `aa78f3b7…` (25,074,520 B), collection `e682d86c…` (`audit: 2708 paired, 82 on the stub, 8 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `d0c4de18fcd3564c1f23363c779cfc4cdcb661970d0605ca054eadcf0f44f8ae`. **Host-tested / prelink-audited only (not phone-booted).**

The **release kernels of main `4a395318`** (2026-12-08; **uploaded and pinned** from the build laptop for `v0.1.66`;
both lines of `kernel/release-kernel.txt` replaced): bring hosted patch `0130` (a 4096-byte boot-args line and the
exported `_oneios_boot_line_length`, [PR #144](https://github.com/akshaynexus/OneiOS/pull/144),
[`e3978fb6`](https://github.com/akshaynexus/OneiOS/commit/e3978fb6)), which gives the S25 Ultra's row room for
`com.apple.biomed` and `com.apple.modelcatalogd`. Built with `oneios-tool build kernel --profile 24A446|24B156 --out
rel-20261208-v0166 --crypto original` (releasable; `_oneios_boot_line_length` in both `xnu.macho` and `kernel.kc`):
- `24A446`: [`kernel-xnu-12377.121.6-ios-27.0.1-24A446-ecf0102bbee5`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-ecf0102bbee5),
  `xnu.macho` `fae648fa…` (25,074,600 B), collection `ac8cae88…` (`audit: 2709 paired, 82 on the stub, 7 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive 6,577,068 B, SHA-256 `6f844f171d3105f1a1a8970fef6fa0acd715af4f9ce30c65f458e590f76a4178` (GitHub digest verified).
- `24B156`: [`kernel-xnu-12377.121.6-ios-27.2.1-24B156-7822f14e94f2`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-7822f14e94f2),
  `xnu.macho` `1332fe7b…` (25,074,600 B), collection `f4bbfcac…` (`audit: 2708 paired, 82 on the stub, 8 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive 6,575,246 B, SHA-256 `f53a07346d34fd8ec820238593074531d15bfaadbaeb7b723b395ff854a48b3b` (GitHub digest verified).
**Host-tested / prelink-audited only (not phone-booted).** A runtime from before v0.1.66 writes the 1024-byte
boot_args to this kernel, which now reads `bootFlags`/`memSizeActual` at 0x1070/0x1078: the app's Update the kernel builds `kernel.kc`
from the runtime package's own `kernel/xnu.macho`, so only a hand-staged `kernel.kc` could pair it with an older runtime.

The **release kernels of main `552de23a`** (2026-12-11; **uploaded and pinned** from the build laptop for `v0.1.76`;
both lines of `kernel/release-kernel.txt` replaced): bring the FairPlay user-space relay & `section_64` offset fix
([PR #221](https://github.com/akshaynexus/OneiOS/pull/221), [`7b76d95c`](https://github.com/akshaynexus/OneiOS/commit/7b76d95c)),
the `ONEIOSV54AP` camera-model name ([PR #219](https://github.com/akshaynexus/OneiOS/pull/219),
[`15c317c1`](https://github.com/akshaynexus/OneiOS/commit/15c317c1)), and the `24B156` Apple ID shim shapes / selector 21
diagnostics ([PR #217](https://github.com/akshaynexus/OneiOS/pull/217), [`6cbd5ffc`](https://github.com/akshaynexus/OneiOS/commit/6cbd5ffc)).
Built with `oneios-tool build kernel --profile 24B156|24A446 --out rel-20261211 --crypto original` (217 patches, 0 source
corecrypto symbols, releasable):
- `24B156` (default): [`kernel-xnu-12377.121.6-ios-27.2.1-24B156-2df0ba7348bb`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-2df0ba7348bb),
  `xnu.macho` `9bbfc73e…` (25,175,976 B), collection `b35a37e2…` (`audit: 2708 paired, 82 functions on the stub, 8 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `07a212b26ea066175e2f3dc01dbf4cbabdf7d7b4eeb36e159ba11d2d0e4563a2`. **Host-tested / prelink-audited only (not phone-booted).**
- `24A446`: [`kernel-xnu-12377.121.6-ios-27.0.1-24A446-b60344d42270`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-b60344d42270),
  `xnu.macho` `aeded70e…` (25,175,976 B), collection `4e106532…` (`audit: 2709 paired, 82 functions on the stub, 7 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `f0bf414affe4995829cec122cc59548bd374a71d3320160a25283814c51298d2`. **Host-tested / prelink-audited only (not phone-booted).**

The **release kernels of main `1e0831cc`** (2026-12-11; **uploaded and pinned** from the build laptop for `v0.1.79`;
both lines of `kernel/release-kernel.txt` replaced): PR #241's parallel DRM tile hashing + active-motion bypass,
`24B156` `gpsd` SIGABRT-loop suppression on matched S24/S25 Ultras, and the FairPlay relay served through the
Protobox-allowed `FairPlayIOKitUserClient` class ([PR #241](https://github.com/akshaynexus/OneiOS/pull/241),
[`1e0831cc`](https://github.com/akshaynexus/OneiOS/commit/1e0831cc)). Built with
`oneios-tool build kernel --profile 24B156|24A446 --out rel-20261211-v0179 --crypto original` (217 patches, 0 source
corecrypto symbols, releasable):
- `24B156` (default): [`kernel-xnu-12377.121.6-ios-27.2.1-24B156-529782de4370`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-529782de4370),
  `xnu.macho` `7c67a0b9…` (25,180,264 B), collection `9591878f…` (`audit: 2708 paired, 82 functions on the stub, 8 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `c4e8b04554f14724e15ea5ae27c64e5b93424fe21ded4166726c2ac40f97d74b`. **Host-tested / prelink-audited only (not phone-booted).**
- `24A446`: [`kernel-xnu-12377.121.6-ios-27.0.1-24A446-0fe44627f0ba`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-0fe44627f0ba),
  `xnu.macho` `e77ca292…` (25,180,264 B), collection `c5f87342…` (`audit: 2709 paired, 82 functions on the stub, 7 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `c424144d41b408437443ee52be5a874181d661c133e29246cb6ad478cddb4f80`. **Host-tested / prelink-audited only (not phone-booted).**

The **release kernels of main `e02dcd50`** (2026-12-11; **uploaded and pinned** from the build laptop for `v0.1.78`;
both lines of `kernel/release-kernel.txt` replaced): bring the 256-entry virtio-net RX/TX rings, mid-loop 32-frame RX
refill, NAPI `VIRTQ_AVAIL_F_NO_INTERRUPT` suppression, normal-priority `droidvm_net_worker`, and batched
`OneiOSWifi::inputPacket(..., kInputOptionQueuePacket)` + `flushInputQueue()` ([PR #239](https://github.com/akshaynexus/OneiOS/pull/239),
[`e02dcd50`](https://github.com/akshaynexus/OneiOS/commit/e02dcd50)). Built with
`oneios-tool build kernel --profile 24B156|24A446 --out rel-20261211-v0178 --crypto original` (217 patches, 0 source
corecrypto symbols, releasable):
- `24B156` (default): [`kernel-xnu-12377.121.6-ios-27.2.1-24B156-02f0226a4a73`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.2.1-24B156-02f0226a4a73),
  `xnu.macho` `6c41db9f…` (25,183,384 B), collection `faabc790…` (`audit: 2708 paired, 82 functions on the stub, 8 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `2e3bae9ffb842c74c5b377e52f596dfde30c963304b8e5943dff79fb8992a28f`. **Host-tested / prelink-audited only (not phone-booted).**
- `24A446`: [`kernel-xnu-12377.121.6-ios-27.0.1-24A446-f325dc2711b8`](https://github.com/akshaynexus/OneiOS/releases/tag/kernel-xnu-12377.121.6-ios-27.0.1-24A446-f325dc2711b8),
  `xnu.macho` `816b2ebd…` (25,183,384 B), collection `52b47e2a…` (`audit: 2709 paired, 82 functions on the stub, 7 data unpaired; 0 failures`,
  `stubs: 666 good, 0 bad`), archive SHA-256 `82a7809fece4d712032603ea1435138d751ba226272d19ea68ab8ff8b2957cf6`. **Host-tested / prelink-audited only (not phone-booted).**
