# OneiOS releases

[Download a published release](https://github.com/akshaynexus/OneiOS/releases)
or follow the [on-device setup guide](../README.md#using-a-release-on-device).
For older builds, read the [release records](release-history.md) and match the exact
tag, device, engine and app revision.

## What a release is

| Asset | Purpose |
| --- | --- |
| `oneios-runtime-<version>-arm64.tar.zst` | Runtime, helpers and build-specific guest components. Inspect `runtime.json` for compatibility. |
| `oneios-tool-<version>-android-arm64` | Standalone copy of the Android CLI from the runtime. |
| `OneiOS-<versionName>-debug.apk` | Android manager. Installing it alone leaves the guest unchanged. |
| `sapd-kit-<VERSION>.tar.zst` | Companion kit with a separate tag. |

Check the matching SHA-256 file for each asset. An APK-only release must leave
`releases/latest` pointing to a release with the runtime. The app checks its own version
through the public notes.

## Cutting a release

1. Confirm the requested version and artifacts, the source commit, the app revision and
   the kernel pin. Resolve dirty files, existing tags or stale prelink pairing files first.
2. Follow the [release checklist](agent-workflows.md#releases). Run the host tests
   separately, including the runtime and kernel suites. Confirm [hardware validation](../CLAUDE.md#verification)
   for any S24 Ultra default change.
3. Write the main changes in `docs/changelogs/v<VERSION>.md` and companion changes in
   `docs/changelogs/sapd-kit-<VERSION>.md`. [Preview the notes](building.md#public-release-notes)
   with `oneios-tool release-notes VERSION` before publishing.
4. Choose the [local](#releasing-from-a-build-machine) or [CI](#ci-and-releases) path for the
   requested release. Check the actual assets, checksums and published revisions.
5. After publication, [review open issues](agent-workflows.md#issues) against the shipped
   artifacts. Report host and phone results separately in the handoff.

### Releasing from a build machine

Use a clean, committed tree. Replace `VERSION` with the target version.
This command builds and checks the artifacts locally.

```sh
oneios-tool release VERSION --skip-tests --build-only
```

For an authorized publication from `origin/main`, omit `--build-only`.
The `--skip-tests` option skips the separate tests lane and Gradle unit tests.
Package validation and APK signing checks still run. If publication fails, inspect
existing drafts before retrying. Use a new version for a replacement asset.

See [local build options](release-local.md) for platform-specific settings, source pins,
signing checks and lane logs.

## CI and releases

Confirm which artifacts the workflow will publish before dispatching it. Compare the job
summary with the requested revisions, especially the app and pinned hosted guest files.
Use the [CI reference](release-pipeline.md) for guest transfers, caching and packaging failures.

## What is never in a release

Keep Apple firmware, kernelcaches, cryptexes, trust caches, kexts, image sets and
prelinked kernel collections outside Git and release assets. See the
[package exclusions](release-package.md#what-is-never-in-a-release) and
[kernel packaging reference](release-pipeline.md#the-kernel-in-a-release).

## The SAPD kit

Use the [companion packaging rules](release-package.md#the-sapd-kit) to verify the
separate tag and checksum. Keep the native runtime executables aligned and private
session files out of the release stage.

## Built-in setup

Local APK releases build the [Sileo bootstrap](jailbreak.md) before assembling the full app.
Set `ONEIOS_SKIP_JAILBREAK=1` to omit it. In CI the iOS guest producer supplies the archive
and manifest to combined runtime and app builds. APK-only CI builds and standalone Android
checkouts without the archive offer computer setup. Probe builds never include it.

Gradle checks the size and SHA-256 against `out/ikernel-cache/jailbreak/manifest.txt`.
Only `assets/oneios/jb.tgz` may carry that archive. The APK audit checks its digest again.
The runtime ships the updated OneiOS app and signed `usr/libexec/idroid-installd`.
Installing the APK alone leaves the guest unchanged. The Android setup and recovery changes
adapt [#631](https://github.com/akshaynexus/OneiOS/pull/631) in the existing app.
