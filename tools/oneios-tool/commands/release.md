# Local release builds and previews

[CLI reference](../README.md)

Use `release-notes` to check the public text without a build. Keep `--build-only` for local validation.

- [Local releases](#local-releases)
- [Preview release notes](#preview-release-notes)

## Local releases

Run the host tests separately before releasing. `oneios-tool release VERSION --skip-tests --build-only`
builds and verifies the runtime, OneiOS APK and SAPD kit. It writes `notes.md` and, for the kit, `kit-notes.md`
in `out/release-local/VERSION/`. The APK lane checks the full application ID `com.akshaynexus.oneios` and produces
`OneiOS-<app-version>-debug.apk` with its SHA-256 checksum. The runtime lane compares all four shared compatibility libraries and `oneios-anisetted` and `oneios-fairplayd`
in every runtime add-on against the archive-verified kit. A mismatch stops publication even if both
copies pass their individual signature checks. The runtime includes Hosted
XNU, iKernel, Gunyah host files, the pinned kernels and guest plug-ins by default. Add `--gunyah-guest-kit`
for the optional guest seed. Omit `--build-only` to
[publish from a build machine](../../../docs/releases.md#releasing-from-a-build-machine).
The terminal shows live per-lane progress. Each lane also writes a log.

Use `oneios-tool release VERSION --skip-tests --apk-only --no-kit` to publish just the Android app
and checksum. Publishing the draft preserves the latest runtime release for existing clients.

## Preview release notes

`oneios-tool release-notes` prints Markdown to stdout without building or publishing. The first command
previews the main release with an APK. The second previews just the SAPD kit.

```sh
oneios-tool release-notes 0.1.121 --apk-version 0.5.259 --apk-code 388
oneios-tool release-notes 0.1.121 --kit
```

The main release reads `docs/changelogs/v<VERSION>.md`. The `--kit` option reads
`docs/changelogs/sapd-kit-<VERSION>.md` for kit changes alone. A missing file triggers a short summary
grouped into fixes and updates. The CLI adds a comparison link to the main notes and a link back to
them from the kit. Use `--no-kit` to omit the companion link. Supply `--apk-version` and `--apk-code` together
only for a release with an APK. In this example the CLI adds one line containing
`versionName **0.5.259**, versionCode **388**` for the Android updater.

GitHub supplies the title. Follow the [release notes example](../../../docs/building.md#public-release-notes)
for migration warnings, sentence case `##` headings and short bullets linking changes to PRs or commits.
Keep host and device evidence in PRs, technical docs and handoffs.
