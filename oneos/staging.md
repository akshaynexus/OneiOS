# Package and staging contract

[Android manager and session ABI 1](interface.md)

- [1. Runtime package (release-kernel packs it, booter's xnuhost is in it)](#1-runtime-package-release-kernel-packs-it-booters-xnuhost-is-in-it)
- [2. Image set (image-build)](#2-image-set-image-build)
- [3. Stage on the phone](#3-stage-on-the-phone)

## 1. Runtime package (release-kernel packs it, booter's xnuhost is in it)

- Starting in v0.1.121, the full manager is `com.akshaynexus.oneios` and its launcher is
  `com.akshaynexus.oneios/com.fahadali.oneos.ui.MainActivity`. The probe has the suffix `.probe`.
  Android guest packages are independent. Install the first full APK alongside the previous
  `com.fahadali.oneos`. The new manager can import supported preferences from a matching signer in
  the same Android user. Both managers use the same root-owned iOS stage. Stop iOS and close the
  other manager before migrating or changing files.

- Release asset of `akshaynexus/OneiOS`: `oneios-runtime-<version>-arm64.tar.zst`, and next to it
  `oneios-runtime-<version>-arm64.tar.zst.sha256` holding one `sha256sum` line (`<64 hex>  <file name>`).
  `<version>` is `[0-9A-Za-z][0-9A-Za-z._-]*`. The app takes the latest release, or a pinned tag.
  The app can also import the same `.tar.zst` from a file ("I have the file"), for builds before a release.
- The same release also carries the fork's APK, `OneiOS-<versionName>-debug.apk` and its `.sha256`, built from
  the head of `oneios` by the same run (from 2026-11-15; `docs/releases.md`). Their names match no runtime pattern,
  so the app's runtime download ignores them. A release built "apk only" has no runtime and is never marked latest:
  the latest release always has the runtime asset. The notes name the fork commit and the APK's versionName and
  versionCode. From app 0.5.271 the Systems banner and iOS page prioritize an available APK.
  Automatic runtime updates wait for the check and resume after installation or **Later**.
  A failed check without an APK offer still allows a previously discovered runtime update.
- zstd frame, window at most 2^27 (`zstd -19 --long=27` is fine), at most 512 MiB packed, 2 GiB unpacked.
- Plain ustar/pax/GNU tar, regular files and directories only (no links, no devices), relative paths without
  `..`, either at the top level or under one top folder. Paths match `[A-Za-z0-9_][A-Za-z0-9._+-]*` per segment.
- `runtime.json` at the top (first member if possible: the app then needs one pass):

```json
{
  "format": 1,
  "name": "oneios-runtime",
  "version": "0.1.0",
  "arch": "arm64",
  "session_abi": 1,
  "image_formats": [1],
  "xnuhost": "bin/xnuhost",
  "files": [
    { "path": "bin/xnuhost", "size": 1234567, "sha256": "<64 hex>", "mode": "0755" },
    { "path": "bin/stub", "size": 4096, "sha256": "<64 hex>", "mode": "0755" }
  ]
}
```

  `files` lists every file of the package except `runtime.json` itself. `mode` is `0755` or `0644`
  (default `0644`). A file not in the list, a listed file missing, a wrong size or SHA-256: the app refuses
  the whole package. `xnuhost` must be one of `files` with mode `0755`. `image_formats` are the image-set
  `format` values this runtime boots; the switch refuses an image set whose format is not listed.
- Only OneiOS's own code. Nothing of Apple's: the kernel collection with Apple's kexts is part of the image set.
- Optional, since 2026-11-24: `lib/guest/` holds our iOS plug-ins (the Metal plug-in `NativeAdrenoMetal.bundle` with
  its build record, the capture plug-in `camera/H9ISP.mediacapture`, their `NOTICE`), and `runtime.json` names them
  as `"metal": {"bundle", "record", "target", "cdhashes"}` and `"camera": {"path", "cdhash"}` (null without them).
  The app reads neither: `oneios-tool serve make-image` takes them from the staged runtime (OneiOS's
  `docs/image-format.md`, "The Metal plug-in of an image made on the phone"). They are ordinary `files` entries, so
  the app's unpacker and the switch's `runtime.sha256` check cover them; the switch hashes about 36 MB more.
- Optional, since 2026-11-25 (iOS 27.2.1 beside 27.0.1): another iOS build's kernel at `kernel/<build>/xnu.macho`
  (24B156: `kernel/24B156/xnu.macho` with its record), and `runtime.json` `"kernels"`: every kernel, the default's first,
  each `{"path", "build_id", "sha256", "xnu", "profile", "record", "build"}` (the `kernel` object plus the Apple build it
  pairs; an empty list without a kernel). `"kernel"` stays the default's (24A446), so an app before it reads the same.
  Another build's plug-ins at `lib/guest/<build>/` (the same three files), and `"metals"` and `"cameras"` list every
  target's, the default's first (`"metals"`: the `metal` objects; `"cameras"`: the `camera` objects plus the `target` of
  the Metal bundle beside them). `make-image` takes the kernel, the pairing files (`<stage>/kb-<build>/`) and the
  plug-ins of the image's build when the request names none; the app names `xnu` and `kb` for 24B156 itself.
- Optional, `--with-ikernel` / `WITH_IKERNEL=1` (native runtime, section 4b): `bin/ikernel` (GPL-3.0-or-later,
  `LICENSE.ikernel`) and `bin/ikernel-gpuhost` (mode `0755`), plus the optional patched iKernel GPU stack when built
  (`oneios-tool build ikernel gpu`): `lib/libreims_vgpu.so` (patched `reims-vgpu` + `metal2vulkan`),
  `bin/reims-vgpu-compile`, `bin/libidroid_vulkan.so` and its `libadrenotools` hooks (`bin/lib*_hook.so`),
  `lib/libvulkan_freedreno.so` (Mesa Turnip), `lib/guest/reims-graphics.bundle` (with `reims-graphics.build.json`
  when it carries a Mach-O), and `lib/LICENSES.ikernel-gpu.txt` (referenced by `NOTICE`). All are ordinary verified
  `files` entries in `runtime.json`.

### Phone checks in the package

`bin/gpuctl`, `bin/bridgectl`, `bin/brightctl`, `bin/displayctl` and `bin/camctl` are tools the fork's Hardware
checks screen runs as root beside One UI, never in a session (`oneios_root.sh check <id>`; the fork's
`docs/oneios.md`, "Hardware checks", has the command and the time limit of each). What the fork relies on, so
change these only together with the fork's `OneiosChecks.kt`:

- the file names above, and `bin/oneios-audio` as `bridgectl audio`'s argument, `bin/oneios-display` beside
  `displayctl`;
- exit code 0 for a pass; and the last line `ok` (bridgectl, gpuctl), `displayctl: ok`, `brightctl: ok`;
  `FAILED at: ...` (gpuctl; run with no argument it now also does `routes` and `large`, which add lines before the
  last one, `PASS`/`FAIL` per memory route among them, and pin about 100 MiB for a few seconds: same exit code and
  last line); `brightctl info`'s `panel: ...` line and `levels`' `restored N`; camctl's
  `back end: NAME, N cameras`, `frames: N read, M missed`, `picture: ...`, `wrote FILE.png`, and the failure
  lines of its README's table;
- `displayctl` makes its folder under `$TMPDIR`; `camctl --out FILE.png`;
- SIGTERM ends a tool (brightctl and displayctl put back what they changed on it). At its time limit the fork
  sends SIGTERM, 2 s later SIGKILL, and then writes the backlight level and the light sensor's `enable` back itself.

A tool the package lacks is shown as "Not in this runtime", not as a failure.

## 2. Image set (image-build)

- One `.tar.zst` the owner builds locally and imports in the app. Never downloaded. Same tar rules as above,
  window at most 2^27 (`zstd -T0 -19 --long=27`: the app decompresses on the phone and keeps the window in
  memory), any size that fits the phone; one file at most 16 GiB.
- `manifest.json` at the top (first member if possible):

```json
{
  "format": 1,
  "name": "oneios-image",
  "os": "iOS",
  "version": "27.0.1",
  "build": "24A...",
  "device": "iPhone18,2",
  "files": [
    { "path": "os.img", "size": 9876543210, "sha256": "<64 hex>" }
  ]
}
```

  `files` lists every verified file except `manifest.json` and mutable session config (`xnuhost.conf`,
  `overlay/userland/xnuhost.conf`; separated 2026-11-29 so editing session config never breaks image verification).
  The app checks `format`, every size and SHA-256 while it unpacks; root checks each file again as it writes it.
  Sub-folders are allowed (`overlay/...`). Keys the app does not know are ignored, so image-build may add its own.
- If `docs/image-format.md` says otherwise for any of these keys, tell oneos: the verifier follows that file.

## 3. Stage on the phone

`/data/local/tmp/oneios`, root:root, mode 0700. Separate from OneOS's Android stage (`/data/local/tmp/oneos`).

| Path | What | Written by |
|---|---|---|
| `bin/oneios_root.sh` | the app's root script (pinned by SHA-256) | app |
| `oneios_switch.sh`, `oneios_return.sh` | session scripts (pinned) | app |
| `runtime/` | the unpacked runtime package, `runtime.json` included; read-only in a session | app, as root |
| `runtime.sha256` | `sha256sum` list of `runtime/` | root at staging |
| `image/` | the unpacked image set, `manifest.json` included; read-only in a session | app, as root |
| `image.sha256`, `image.ids` | `sha256sum` list of `image/`; `dev:inode:size:mtime` of each file | root at staging |
| `config/xnuhost.conf` | optional mutable user/session config, outside `image/` and `manifest.json` (2026-11-29); overrides `image/xnuhost.conf` and `image/overlay/userland/xnuhost.conf`, survives image/runtime restaging. Visible to xnuhost as `/data/config/xnuhost.conf` | `oneios-tool phone conf` (and follow-up app `do_conf`) |
| `data/` | the guest's writable state (Data store, anything xnuhost keeps). Survives a new runtime or image | xnuhost |
| `session/` | this session: `xnuhost.pid`, `xnuhost.log`, `xnuhost.exit` (how xnuhost ended, the inner shell's record, section 4), `ready`, `return.request`, `tmp/`, the baseline | switch, xnuhost |
| `logs/` | earlier sessions' `xnuhost-<epoch>.log` (the last 5; the next switch moves `session/xnuhost.log` there, so the epoch is that switch's time and the file's own time is its session's last line) | switch |
| `switch.log`, `return.log`, `return.outcome`, `control/display.log`, `control/watchdog_feeder.log`, `control/usb.log` | the fork's own logs: the switch, the return with the watcher and the key readers, how the last return ended, the display helper's output, the watchdog feeder, the session's USB watcher (section 6a) | switch, return |
| `tool/` | `TMPDIR` of `runtime/bin/oneios-tool serve` (section 9) | root's `tool` |
| `kb/` | the kernel update's pairing files and Apple's decoded `kernelcache.macho` with `kernelcache.sha256` (fetched from Apple by the phone itself, kept for later updates; not under `runtime/` or `image/`) | root's `kbinput`, `kbcache` |
| `make-kernel/` | Update the kernel's work folder: `inputs/` (the fetched IM4P, removed after the decode), `kernelcache.macho` (the decode), `out/` (the built kernel.kc until `finish kernel`); removed by root's `kbclean` after a stop that cannot resume | oneios-tool, root |
| `make/` | Make iOS image's work folder (the tool's `make-image` `work`): `make/inputs/` the fetched IPSW members and `inputs.json` (kept: a later run resumes or reuses them; the set's images are hard links to them, so they cost no room twice), `make/build/` the build's own files (the copied `/private/var`, the seed, the decoded kernelcache, the prelink's work), removed by the tool at the end, on a cancel and on a failure (since 2026-11-21; before, this row said the whole `make/` went) | oneios-tool |

**What OneiOS's CLI writes there during a session** (`oneios-tool phone display-restart`, from the PC over adb;
`tools/oneios-tool/README.md`, "The session's own commands"; stand-in tested, not run on the phone): it ends the
display helper that `control/display.pid` names and starts another with the switch's own command line, in init's
mount namespace, so `control/display.pid` then names the new one and `control/display.log` goes on with its
lines; the return needs nothing new (it ends the helper by that pid file, and the helper is in the cgroup
`oneios_session`). With `--lib` or `--dex` it replaces `runtime/bin/liboneios-display.so` or
`runtime/lib/oneios-display.dex` and writes their lines in `runtime.sha256` and `runtime.ids` again, so the next
preflight's `check_list runtime full` passes with the new files. The fork has no mode for the restart
(`oneios_switch.sh`, `oneios_root.sh` at `3876dd5`); if it gets one (`oneios_switch.sh --display-restart`), the
tool should call it instead of keeping its copy of the start line.
