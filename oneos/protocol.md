# App protocol and log messages

[Android manager and session ABI 1](interface.md)

- [7. Overlay mode](#7-overlay-mode)
- [8. Log lines the fork reads (Session logs, fork 0.4.76)](#8-log-lines-the-fork-reads-session-logs-fork-0476)
- [9. oneios-tool in the app (fork branch `app-oneios-tool`, 2026-11-15; not run on the phone yet)](#9-oneios-tool-in-the-app-fork-branch-app-oneios-tool-2026-11-15-not-run-on-the-phone-yet)
- [Native iOS restart and preflight](#native-ios-restart-and-preflight)

## 7. Overlay mode

Not part of this interface. The fork only does the takeover session.

## 8. Log lines the fork reads (Session logs, fork 0.4.76)

The fork's **Session logs** screen (its `docs/oneios.md`, "Session logs"; `OneiosLogs.kt`, `oneios_root.sh logs` and
`logfile`, both read only) shows `session/xnuhost.log` and `logs/xnuhost-*.log` and puts a summary above each: how
far the boot got, the kernel panic, the processes that died, how the session ended. Its *Collect logs* takes the
same files, redacted. It reads these lines and nothing else, so change one only together with the fork's
`OneiosLogs.kt` and `OneiosLogsTest`. A line it does not find is simply not in the summary.

- **The framing** of xnuhost's log (`runtime/core/src/log.rs`, xh-core): `[seconds.millis] xnuhost I|E|D text`, `[seconds.millis] guest
  text` (the tag is `guest` padded to nine characters), and `xnuhost !! text 0x<16 hex> 0x<16 hex>` with no time.
  Its chips are E (`xnuhost E`), !! (`xnuhost !!`), guest, and the word `panic`.
- **Stages**, in this order, the furthest one seen being "how far the boot got":
  `xnuhost I xnuhost: session ABI` (also the start of a new boot after a restart in place);
  `xnuhost I cpu0: entering the kernel at`; console `Darwin Kernel Version`; console `BSD root: `;
  console `load_init_program: attempting to load`; console `com.apple.xpc.launchd|`; the first console line with
  `backboardd[`; the first with `SpringBoard[` or `crashed: SpringBoard.`; `xnuhost I guest ready: first frame`.
- **The boot screen's twelve steps** (the switch's feeder, `oneios_switch.sh` `log_scan`, 2026-11-22; change one of
  these only together with it and its `OneiosScriptTest`): 1 the switch itself (One UI stops); 2 the first
  `oneios inner: ` line or `xnuhost I xnuhost: session ABI`; 3 `xnuhost I memory: the guest's RAM is held for the
  session`; 4 `xnuhost I memory: the guest's RAM is held: `, `xnuhost I cpu0: entering the kernel at`, console
  `Darwin Kernel Version` or `BSD root: `; 5 console `OneiOS Data: first start`; 6 console `OneiOS Data: unpacking
  the seed` (5 and 6 on a first start only); 7 console `load_init_program: attempting to load`; 8 console
  `com.apple.xpc.launchd|`; 9 the first console line with `SpringBoard[` or `crashed: SpringBoard.`; 10 the first
  with `backboardd[`; 11 `xnuhost I display: the guest's first frame of its own`; 12 `xnuhost I guest ready: first
  frame`.
- **Panic:** console `panic(cpu N caller 0x...): TEXT`.
- **Processes that died:** console `sheng-exit: NAME[PID] status 0xS reason ns N code 0xC` (the signal is S's low
  7 bits), `Process[PID] crashed: NAME.`, `[NAME: killed] exiting with signal N`.
- **The end:** `xnuhost I stopping: WHY (reason R, code C)` with WHY one of `signal N`, `the guest halted on cpuN`,
  `PSCI SYSTEM_OFF`, `PSCI SYSTEM_RESET`, `kernel fault` (any other WHY is shown as it is) and R one of
  `XH_HALT_*`; `xnuhost I exit N` with the exit codes of `docs/booter.md`; `xnuhost I the guest asked for a
  restart: starting again`; `xnuhost E the guest restarted N times without getting ready`;
  `xnuhost !! fault inside a host call: signal, address` and `fault on a host thread: signal, address` (the first
  value is the signal); `xnuhost !! kernel fault with no exception upcall`; `xnuhost !! fatal signal N (NAME) on
  thread 'T' (tid N): code C, sent by pid P uid U` or `..., address 0x...` (the runtime after v0.1.19: an abort, a bad
  system call, a timer or another process's signal, and after the two fault lines above; `docs/booter.md`, "Log");
  the inner shell's `oneios inner: DATE TIME xnuhost PID ended: exit N | killed by signal S (NAME)` (section 4),
  the last line of every log from the OneOS app after 0.5.80.

An exit with code 2 (setup) has no line of its own: the fork shows the last `xnuhost E` line of a log that never
entered the kernel. A line that said so (`exit 2`) would be better, and the fork would read it as it is.

### Current switch progress

The OneOS launcher keeps `@@OK switch` as a dispatch acknowledgement. Immediately before this
reply it sends `@@RESULT switch-attempt EPOCH.PID OFFSET`, where the decimal byte offset precedes
the new header in `switch.log`. A separate read-only `switchlog OFFSET` request follows only that
file after verifying its type and links. After `@@OK switchlog`, every complete line starts with
`| ` and is log data. The app waits for the matching `=== OneOS switch attempt EPOCH.PID ===`
and stops interpreting records on a new switch, a refusal, a recognized failure or launch.
The follower is independently limited to five minutes and 1 MiB. Closing it cannot stop the session.

The app recognizes `CHECKING:`, `PREFLIGHT REFUSED:`, the five session stages and the V54
installer's `step` and `progress BYTES FILES` records. File counts restart per volume.
The live dialog copies or shares only filtered, bounded details. The full file remains opt-in.
Do not issue a second automatic `status` after a successful dispatch. Even the read-only
`prepare-v54 --check` takes the same exclusive lock as the detached preparation.
Host tests and an S24 Ultra log replay passed. The new app screen has not been phone-tested.

## 9. oneios-tool in the app (fork branch `app-oneios-tool`, 2026-11-15; not run on the phone yet)

**Performance sharing.** The engine and version in a `telemetry-sessions` preview can be
null when the end of a large log lacks the boot records. Keep the entry in order and send
its ID and fingerprint to `report-attest` in performance mode. Check any known preview
values against the full log's attested metrics and send the metrics bytes unchanged.
Never fill in a missing engine from the current settings.

**Configuration checks and recovery (host-tested).** The editor correlates
`conf check` results with the exact draft that produced them. A refused write
can include a separate `show` reply for the unchanged saved file. The editor
keeps the draft in that case. It reads both `switches` and `keys` from the
version 1 catalog, so a config-only entry such as `native-cellular` can offer
on and off choices. Choosing a value edits one line in memory and requests a
new check. Only an explicit save writes through the existing root contract.
Warnings are advisory. Missing rules and ambiguous lines require review.
This works with the 0.1.88 catalog and does not require a new root verb.
The independent CLI commands `conf lint` and `conf fix` are described in
[the command reference](../tools/oneios-tool/README.md).

**Failure details.** Keep the failed step and available refusal or error code
with the suggested remedy. The app filters the diagnostic before display and
copy. A configuration error uses line and rule information instead of quoting
the draft. Copying neither restarts the job nor sends a report.

The runtime package carries the Rust tools for the phone as `bin/oneios-tool` (`docs/releases.md`, "oneios-tool for
the phone": why there and not in the APK). The fork runs it for one flow at a time, as root, with One UI up:

- `oneios_root.sh tool work|read`: refuses without a stage or a staged runtime, when the runtime has no
  `bin/oneios-tool` ("get a newer runtime"), when that file is not the one whose SHA-256 root recorded in
  `runtime.sha256` at staging, and (`work` only) during a session. Then it prints `@@OK tool <mode>` and
  `exec`s `nice -n 10 runtime/bin/oneios-tool serve --stage /data/local/tmp/oneios` with `TMPDIR=<stage>/tool`, on
  the app's pipe. From there the lines are the tool's protocol (`tools/oneios-tool/README.md`, "serve": protocol 1,
  one JSON object a line; the fork's `OneiosTool.kt` reads them). The fork reads `hello`'s `proto` and refuses
  another one. `hello`'s `tool` is the release's version (runtime/package.sh builds with `ONEIOS_VERSION`; up to
  v0.1.16 every release said the crate's `0.1.0`, which the app shows as "0.1.0 · 8 threads": issue 75); the fork
  only shows it. `hello`'s `kb` (2 since 2026-11-22; absent in runtimes up to 0.1.13, which read 1) is the format of
  the pairing files the tool's prelink reads, the fork's `kb.json` `kb`: format 2 is `match/` with the reviewed
  fixtures alone, format 1 also had XnuPrelink's three Python sources. With a tool below the app's format, Update
  the kernel stops before any request ("get the latest OneiOS runtime") and Make iOS image counts the tool as one
  without `make-image` (the newest runtime is staged once).
- The app writes requests and `{"cmd":"cancel","id":...}`, and ends the flow by closing the pipe; the tool cancels
  what runs, removes what it wrote, says `bye` and exits. When it has not ended 10 s after the pipe closed, the app
  runs `oneios_root.sh untool`: every process whose command line holds `<stage>/runtime/bin/oneios-tool serve`, and
  their children four levels down, get SIGTERM, then SIGKILL after 2 s; then it ends its `su`.
- What the fork sends (`OneiosToolJob.kt`): `sums` of `runtime/` and `image/` against `runtime.sha256` and
  `image.sha256` (`strict`), `cpu`, `log-list` and `log` (`file` `xnuhost`), `ioslog-boots` and `ioslog-show`
  (`source` `<stage>/data/data.img`, `boot` `last`), and for Make iOS image root's `begin image`, then
  `make-image` with `profile` `<stage>/runtime/lib/profiles/ios-27.0.1-iPhone18-2.toml`, `out` `<stage>/image.new`,
  `sums_list` `<stage>/image.new.sha256`, `ids_list` `<stage>/image.new.ids` and `work` `<stage>/make`, then root's `finish image <files> <format> <version> <build>`
  with those four fields of `make-image`'s `ok`.
  **`make-image` is in the tool since 2026-11-21** (`tools/oneios-tool/README.md`, "serve" (the commands) and
  "image build"): the request the app sends is taken as it is, no key of it changed. It fetches the profile's
  members itself (resumable, `resume` defaults to true; the app's `fetch` before it is then only a quicker first
  pass and may stay), decrypts, copies `/private/var` with the tool's own APFS reader, packs the seed, prelinks the
  staged runtime's `kernel/xnu.macho` (`runtime.json` `kernel.path`) with Apple's kernelcache and the pairing files
  in `<stage>/kb/` (the audit and `stubs-check` decide), writes `manifest.json`, checks the set (`verify`) and writes
  `image.new.sha256` and `image.new.ids` whole (sorted, `manifest.json` included, the lines root's `receive` writes).
  Events: the steps of `start` (`check`, `directory`, `download`, `decrypt`, `place`, `data`, `tweaks`, `seed`,
  `kernelcache`, `kernel-check` ... `kernel-place`, `manifest`, `verify`, `lists`), **one `space` event** at `check`
  (`refused` `space` before anything is fetched or written), `progress` with bytes, `paused`/`resumed` (it is
  pausable). `ok`: `files`, `format`, `version`, `build` (root's four), and `out`, `bytes`, `manifest_sha256`,
  `seed_sha256`, `kernel_sha256`. A cancel or a failure leaves `image.new` empty and both lists empty, removes
  `make/build/`, keeps `make/inputs/`.
  **What the app has to do for it:** (1) write the pairing files into `kb/` (root's `kbinput` ×9, as Update the
  kernel does) before `make-image`, or it is refused `not-found` naming them; (2) stage a runtime with a kernel
  (v0.1.12 or newer), or it is refused `not-found` ("the staged runtime has no kernel"). The root tweaks run in its
  `tweaks` step (oneios-tweaks, the OS volume read from its image; the manifest's `tweaks` record is
  `{"hook": "oneios-tool image tweaks", "hook_sha256": <the tool's binary>, "info": ...}`, no `commit`). The AEA decryption
  is in it since 2026-11-21 (`decrypt`: the key from Apple's key service, kept in `<indir>/.aea-keys/`, every byte
  authenticated, the plain image checked against the profile's `plain_sha256`, resumable; a wrong key or a changed
  byte: `refused` `auth`). The same decryption alone is the request `aea` (`in`, `out`, `sha256`, `key_cache`,
  `key_file`, `resume`; steps `key`, `check`, `decrypt`, `place`; `ok` with `out`, `bytes`, `sha256`, `key`): the fork
  need not send it, `make-image` runs it.
  `"tweaks": false` makes a set without the root tweaks (as `build.sh --no-hook`; whether such a set boots was not
  tried, the tweaks turn off launchd jobs the guest is known to need off): for tests only, the app should not send
  it. `profile`: the app sends `<stage>/runtime/lib/profiles/ios-27.0.1-iPhone18-2.toml` (fork `62a2383`, 2026-11-23:
  issue 75). Without it, a tool up to v0.1.16 takes a default only from a `lib/profiles/` of one file, and every
  released runtime packs four or more (v0.1.16: five), so it refused `usage` ("holds 5 profiles: give \"profile\"") and the app said
  "OneOS and the runtime don't agree"; the tool after v0.1.16 takes, of the IPSW profiles there (host profiles are
  not), the staged kernel's iOS build (`runtime.json` `kernel.profile`) for iPhone18,2. Optional keys the app need
  not send:
  `xnu`, `kb`, `kernelcache`, `kc`, `no_kernel`, `fetch`, `source`, `keep_work`, and the tweaks' `helpers`,
  `metal_plugin`, `camera_plugin`, `scale`, `tweaks_config`, `tweak_args`.
- Make iOS image (fork `7e34fa4`, not run on a phone; no PC needed): root's `status`; when the staged runtime has no
  kernel (or is a placeholder), the latest release's runtime is staged first (as Get the runtime; nothing is
  downloaded when the latest is the staged version); root's `kbinput` ×9; `begin image`; `tool work`. When `hello`'s
  `cmds` lack `make-image`, the tool is closed, the latest runtime staged once and the tool opened again. Then one
  `make-image` with `indir` `<stage>/make/inputs`, `out` `<stage>/image.new`, `sums_list` `<stage>/image.new.sha256`,
  `ids_list` `<stage>/image.new.ids`, `work` `<stage>/make`, `resume` true, `profile`
  `<stage>/runtime/lib/profiles/ios-27.0.1-iPhone18-2.toml` (since fork `62a2383`; before, none: issue 75), and nothing
  else (`xnu`, `kb` and `tweaks` are the tool's defaults), then root's `finish image <files> <format> <version> <build>` with those four
  fields of its `ok`. No `fetch` before it (it would download about 11 GB before `make-image`'s room check) and no
  `tweaks` after it. The fork relies on: those keys; the `start` step list; one `space` event with `need` and `free`;
  the refusal codes `space`, `auth`, `mismatch`, `audit`, `not-ported`, `not-found`, `usage`, `exists`; `ok`'s
  `files`, `format`, `version`, `build`, `bytes`, `manifest_sha256`; and `make/inputs` being kept after a stop. Change
  these only together with the fork's `OneiosTool.makeImageRequest` and `OneiosMakeImage`.
- `tweaks` (in the tool since 2026-11-21; `tools/oneios-tool/README.md` "serve" (the commands) and "image
  tweaks"): the root tweaks and the image build's userland hook in the tool, no Python, the OS volume read from its
  image (`os_image`) without a mount. Keys: `data` (the copied Data tree), `overlay`, `os_root` or `os_image`
  (`os_volume`), and optionally `build`, `helpers`, `metal_plugin`, `camera_plugin`, `scale` (2 or 3), `config`,
  `args` (a list of more `apply` options), `owners`, `info`. Steps `tweaks`, `place`; one `space` event. `ok`:
  `out`, `build`, `disabled_jobs`, `owner_cdhashes`, `first_start_unpacker`, `off`, `not_found`. A wrong input:
  `refused` `input`. It no longer answers `not-ported`. In the Make iOS image flow `make-image` runs the tweaks
  itself (its `tweaks` step), so the app does not need to send `tweaks` on its own: the keyless `tweaks` that
  Make iOS image sends after `make-image` (fork `OneiosToolJob.kt`, "Drop it when make-image comes") is now
  refused `usage` (`tweaks: "data" is missing`) instead of `not-ported`; the fork no longer sends it (`7e34fa4`).
- Update the kernel (fork `53abb04`, not run on a phone; no PC needed): root's `status` and `kbinput` ×9, then in one
  `tool work` session, unless `kb/kernelcache.macho` is the pin of the fork's `kb/kb.json`: `fetch` with `profile`
  `<stage>/runtime/lib/profiles/ios-27.0.1-iPhone18-2.toml`, `indir` `<stage>/make-kernel/inputs`, `only`
  `["kernelcache"]`, `resume`; `im4p` with `in` `<stage>/make-kernel/inputs/kernelcache.release.v54`, `out`
  `<stage>/make-kernel/kernelcache.macho`; root's `kbcache <bytes> <sha256>`. Then `prelink` (`out`
  `<stage>/make-kernel/out`) and, on the user's Activate, root's `finish kernel` (the old set kept as `kernel.prev`,
  every hash and list rewritten). The fork relies on: `fetch` taking `only` as a list of roles, the profile's role
  `kernelcache` and member `kernelcache.release.v54`, `im4p`'s `ok` carrying `bytes` and `sha256`, and the runtime
  package's `kernel/xnu.macho` (`runtime.json` `kernel`). Change these only together with the fork's
  `OneiosTool.kernelcacheFetchRequest` and `kernelcacheDecodeRequest`. Measured on the Linux PC: fetch 12.4 s, im4p
  0.1 s, 78,135,296 bytes, sha256 `349c4692...` (the pin).
- Pause and Resume: the fork sends `{"cmd":"pause","id":...}` and `{"cmd":"resume","id":...}` (the user's buttons;
  and Android's default network lost and back) and shows `paused`, `resumed` and `net` (`state` `waiting`|`resumed`,
  `next`, `text`; an `error` with the id and a code), only when `hello`'s `cmds` lists `pause` and `resume`. These follow
  the tool's README of branch `tool-download-resume` ("Downloads on a mobile network"). A flow the
  app was ended in is started again with the same requests; the tool goes on from what `resume` kept.

### Native iOS 27.3 update

OneOS reads the installed iKernel build separately from the hosted image.
If retained, the hosted manifest stays on 24B156 after a native upgrade. For a stopped,
standard V54 installation, `status` runs the verified runtime tool's
`phone ikernel update-v54 --local STAGE --check`. The optional
`@@RESULT native` record carries one of these values.

| Value | OneOS behavior |
| --- | --- |
| `24B156` | Offer **Update to iOS 27.3** for an eligible native installation. |
| `24C69` | Report iOS 27.3 as installed when iKernel is selected. |
| `runtime` | The tool lacks this command. Check for a newer runtime and repeat detection before downloading firmware. |

An absent or unrecognized result gives no permission to upgrade. The
`update-ikernel` root verb accepts no arguments. It checks the selected engine,
session, staged image and runtime tools, then invokes
`phone ikernel update-v54 --local STAGE`. The installer uses the pinned
iPhone18,2 profile and the same locked preparation and selection as the
[host-assisted upgrade](../docs/building.md#stage-a-native-273-upgrade).
It copies iOS data into the candidate root, verifies the selected root and
disk, and retains the previous pair in the slot. Later writes to one
installation do not propagate to the other.

The app displays `@@STEP` progress. The `iKernel: checking copied iOS data`
step compares the independent copy with both stopped guest volumes. The
installer checks the signed OneiOS companion before downloading and verifies
its installed files against the runtime before selecting the new root.
Success requires a zero exit, a
`@@RESULT native 24C69` record and `@@OK update-ikernel`. Refresh status
before offering to boot. The update itself never starts a session. **Later**
leaves One UI running. A user-requested switch uses the usual switch checks.
OneOS explains that first boot may require setup and warns that removing iOS
deletes both installations and their data.

### Native iPhone storage

The OneOS storage editor uses the verified phone tool through the root script's
`ikernel-storage` verb. The local command is
`oneios-tool phone ikernel storage --local STAGE --json [--gib N | --auto]`.
The single `@@RESULT storage` JSON record has `used_bytes` (the sum of `system_bytes`,
`data_bytes` and `update_bytes`), `available_bytes`,
`capacity_bytes`, `max_bytes`, `host_available_bytes`, `reserve_bytes`, `limit_bytes`
(zero selects automatic sizing) and `live`. Changes require One UI, the standard
24B156 root and the preparation lock. Refuse out-of-range totals without modifying
the previous setting. The value covers the OS and its data together. Automatic
leaves 2 GiB of shared storage for Android. The next launch applies the reported
capacity without allocating a partition. See [storage reporting](../docs/native-runtime.md#native-iphone-storage-reporting).

### What iOS uses on the phone

`oneios_root.sh storage show` answers `@@RESULT storage-item <id> <KiB>` per part (`image`, `runtime`, `other`, `gunyah`,
`old-ios`, `kernel-backup`, `downloads`) and `@@RESULT storage-free <KiB>`. A file linked into two places counts once, in
the part that uses it. `storage clean <downloads|kernel-backup>...` deletes those two only. The old iOS copy goes with
`remove-old-ios`, the Gunyah guest with `gunyah-reset`. All of them refuse during a session.

### iKernel firmware repair

The companion app may run `oneios-tool phone ikernel prepare-v54 --local STAGE --repair`
as root while One UI is running. A missing or empty root needs normal first-time
preparation. For an existing standard 24B156 root with a missing or
invalid dyld cache, it verifies the original staged OS image, restores only
the firmware cryptex, and checks the result. It leaves `private/var` and
`disks` alone, keeps replaced firmware in `.ikernel-cryptex-repair/OS`,
and restores the old layout if the check fails. Allow 10 GiB of free space
for the cryptex repair. A missing /sbin/launchd in an otherwise recognizable
standard 24B156 installation is restored from the hash-verified staged System
image. That repair needs 1 GiB free, never overwrites an existing path, and
rolls back the added file if the full root check still fails.

A custom path, different installed build, unrelated failing check, or previous
repair backup is not overwritten. Show the exact refusal and keep Hosted XNU
available; do not clear data automatically. After the command exits, run
`prepare-v54 --local STAGE --check` and claim readiness only on
`iKernel root ready`. Repair never starts iOS.
Preparation releases the stage lock on every return, so a follow-up check
does not need a delay. Concurrent operations still fail with a busy message.

## Native iOS restart and preflight

The session owner advertises restart support with `control/restart-v1`.
After readiness, exit 3 requests a native relaunch. A host-requested clean
exit 0 requires a matching `control/restart.PID/ready`. Only the host writes
this directory. The inner shell mounts replacements read-only in the private
namespace. A missing child after the bounded handoff triggers normal recovery.
Preflight batches metadata and SHA-256 checks and requires complete results.
During return, a stopped SurfaceFlinger needs no old-process grace period.
Audio startup can overlap display registration. Both readiness checks still apply.
