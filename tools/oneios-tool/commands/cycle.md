# Test cycles and the Android app

[CLI reference](../README.md)

Preview with `oneios-tool cycle --dry-run`. Do not use the whole cycle to perform a single boot.

- [cycle](#cycle)
- [app](#app)

## cycle

`oneios-tool cycle [options]`: one test cycle on the phone, eight steps in this order: `build`, `tests`, `stage`,
`switch`, `watch`, `hold`, `return`, `collect`. `docs/building.md` section 6 has the table of what each does.
Host-tested with a stand-in checkout and phone (`tools/oneios-tool/tests/cycle/run.sh`). The suite supplies
stand-in outputs for the Rust kernel and runtime package builders and runs the real `prelink stubs-check`
against a synthetic collection. The Rust build cycle still needs a phone run.

```sh
oneios-tool cycle --dry-run [...]                 # what each step would do; nothing is started, no adb call
oneios-tool cycle --kernel-out NAME --runtime-version V --tests --hold 120 --name NAME
oneios-tool cycle --skip build,tests [--image DIR] [--runtime DIR] [--stay] [--ready-timeout 300] [--pull-data]
oneios-tool cycle --only return,collect --name NAME
```

- `--only A,B` / `--skip A,B` choose the steps; a word that is no step is refused.
- With `--kernel-out NAME`, compile the 24B156 hosted kernel with `build kernel --reference --no-prelink`.
  The prelink step checks and stages the collection from `out/kernel/24B156-NAME/kernel.kc`.
- The checkout is `ONEIOS_ROOT`, else the folder at or above the current one with `scripts/bg.sh` and
  `oneos/interface.md`. Long builds are `scripts/bg.sh cycle-NAME ...` (tmux); the cycle waits for
  `logs/cycle-NAME.exit` and stops on anything but 0, with the log's last lines. Ctrl-C while it waits ends the
  job's tmux session.
- **The app's checkout** in the `build` step is the one `oneios-tool app` finds ("app" below: `--oneos DIR`,
  `ONEOS_DIR`, the current folder, `app/` of the checkout, `app/` of the main checkout, `OneOS` beside it). The
  step says the source's version and where it is
  (`app: the source is 0.4.86 (versionCode 115) in DIR/app (app/ of the OneiOS checkout); ...`; `summary.md` has
  the same after `app source:`). With no checkout it says `app: no source to compare (...)`, with the places
  looked in (an empty `app/`: with `git submodule update --init --remote app`), and goes on. `--force app` builds
  and installs that checkout (`app build`, `app install`); **with no checkout `--force app` ends the cycle**
  (`--force app: no OneOS checkout ...`, status 1, before the phone is touched; until 2026-11-15 it said the
  line above and went on to the phone without the build that was asked for).
- **Safety.** One phone lock for the whole cycle (`out/phone.lock` of the main checkout, `flock`; a second cycle
  is refused and told who holds it). Before the switch: root, no open session, the three scripts staged, no
  import in progress, the root script's preflight `ready 1`. From the switch on, whatever happens (a panic, no
  first frame in time, the session ending by itself, Ctrl-C, an error while watching), the return is made and
  waited for, unless `--stay` was given and Ctrl-C came in the hold. A failed build, a failed audit, stubs that
  are not all good or failing host tests end the cycle before the phone is touched.
- The exit status is 0 only when every step that ran ended well and the boot reached its first frame (when
  `watch` ran). A `collect` that failed (a log that could not be copied, `--pull-data`'s copy or its `ioslog`)
  fails the cycle too: status 1, `oneios-tool cycle: collect: ...`.
- **`ioslog-health.txt`** (2026-11-15): `collect` writes iOS's own counts of the last boot (hangs, watchdog
  kills, XPC timeouts, jetsam kills, crashes, stuck idle demotions, encode failures: `ioslog health`, "health"
  above) into the session's folder, prints `--- ioslog health SOURCE`, the report's head and one line per kind,
  and `summary.md` gets them as its last section (`## iOS's log: hangs, kills and timeouts`); the file also has
  each kind's texts, every process and example lines. The source is the folder's `data.img`: this run's
  `--pull-data` copy (after `ioslog boots` and `checks`), or the copy an earlier run of the same `--name` left
  there; without one, an `ioslog.txt` in the folder (iOS's log as text: `oneios-tool ioslog show SOURCE --boot
  last -o FOLDER/ioslog.txt`). A folder with neither gets one line that says so, and the step is ok; a `data.img`
  that cannot be read fails the step (`collect: ioslog health: REASON`). A `summary.md` written again later keeps
  the section as long as `ioslog-health.txt` is in the folder (the store's copy may be deleted). **So the numbers
  need the Data store's copy (`--pull-data`) or the log as text**; `collect` does not run the tool on the phone
  (the Android build is not staged with the runtime yet: on the phone itself the command is `oneios-tool ioslog
  health`).
- `summary.md` is written by `collect` also for a cycle that failed: the result, each step's time and result, the
  markers, the panics, the way back. **The result line is made from the same step results as the Steps table**:
  `every step that ran ended well` only when no step of the table failed; otherwise `**stopped**: REASON` (what
  ended the phone steps) and `**failed step**: STEP (REASON)` for each failed step. A boot that did not reach its
  first frame is a failed `watch` in the table.
- **The markers of a run that did not watch.** The times of the Markers section (seconds after the switch) are
  the watch step's. A run without it (`--only return,collect` after an earlier `--only stage,switch,watch` of the
  same `--name`) reads the markers from the session's saved log instead: `xnuhost.log` in the session's folder
  (the collect step's copy), else the phone's `session/xnuhost.log` by its name. The section then says that the
  watch did not run in this run and which of the two it read, and lists each marker with the log's own stamp; the
  panics are taken from the same log.

Result of `tests/cycle/run.sh`, Linux x86_64, 2026-11-12: 90 checks, all ok, three runs. Among them: a whole
cycle (the stand-in kernel built with `XNU_FILESET_REFERENCE=1`, the collection with the reference, the stubs
check, the runtime package unpacked, the host tests, only the differing files staged, the fork's own
`begin`/`receive`/`finish` and `status` under its test root, switch, the nine markers, the hold, the restore
line, the folder); a second cycle that builds and stages nothing; a newer patch that rebuilds; a panic; a boot
that never gets ready; Ctrl-C in the hold with and without `--stay`; the lock; the three build failures; the
three refused switches. What it cannot show: the real builds' times and outputs, the real switch and return,
adb while One UI's framework stops.

`phone log --follow` and the switch (2026-11-13; the phone's fault of 2026-11-12 above): the suite has 95 checks
now (four for this, and the last check, that no stand-in session is left running). A follow started right after
a switch while the last session's log is still there (the stand-in session replaces it 3 s in,
`.fake/log-delay`; the phone takes about 40 s) says so and waits (1), and prints none of its lines (2); then adb
drops (`FAKE_CUT`) while this session's log is read, and the follow carries on with no line twice (3); a drop
that comes back to a new file with the same first line (`FAKE_DROP_NEW`) reads it from its start (4). The
binary from before the fix, on the same suite: 1 to 3 fail as on the phone (the last session's log printed,
then after the drop "is a new file" and 15 lines printed twice); 4 passes there too (that new file had fewer
lines than were read). Results by mode below (`modes.sh`).

`summary.md` (2026-11-13; two faults of a cycle on the phone): its head said "every step that ran ended well"
while its Steps table had `collect | failed: ioslog boots ended with status 1`, and the summary of
`cycle --only return,collect` said "Markers: none seen" after the boot had been watched by an earlier
`cycle --only stage,switch,watch` of the same `--name`. The head took the phone steps' result and never looked at
`collect`'s; the markers were the ones this run's own watch had seen. Both are fixed as the two bullets above
say. The suite has 103 checks now, eight for this: a cycle with `--pull-data` on the stand-in phone, whose
`data.img` is no APFS store, so `ioslog boots` ends with status 1 (the cycle ends with status 1 after the return;
the head is `**failed step**: collect (ioslog boots ended with status 1)` and has no "ended well"; the steps
before it are ok and the logs and the store's copy are in the folder); the panic case's `watch` is failed in the
table and named in the head; and a split run, `--only stage,switch,watch` then `--only return,collect` with the
same name (the first leaves the session open and writes no summary; the second's summary says that the watch did
not run in this run, that the markers were read from the folder's `xnuhost.log`, and lists the markers `phone log
--markers` prints for that log, each stage once). The binary from before the fix fails five of the eight (the
three it passes: the cycle's first half of the split run, the folder's files, the return of the second half).
`modes.sh phone cycle`, Linux x86_64, 2026-11-13: `host` mode phone 76 and cycle 103 checks, `stand-in` mode the
same counts, all ok, no stand-in session left. The reading of the phone's own `session/xnuhost.log` when the
folder has no copy is not covered by a check (the stand-in's collect always copies one).

The app's checkout (2026-11-15, the fork as the submodule `app/`): the suite has 117 checks now, fourteen for this,
all dry runs but the last three: a checkout named with `ONEOS_DIR`; none found (said, the cycle goes on; with
`--force app` refused); `app/` empty (said with the submodule command; with `--force app` refused with it);
`app/` present (its version and `in DIR/app (app/ of the OneiOS checkout)`; `--force app` names it); `--oneos` and
`ONEOS_DIR` before a present `app/`, with the note; no gradlew started by a dry run; and one real
`cycle --only build --force app`, whose `app/app-android/gradlew` (a stand-in that fails) is what ran, with
`test assembleFullDebug`, and whose failure ended the cycle before any adb call. Not covered: a `--force app` that
builds and installs (the stand-in gradlew of this suite builds nothing; `tests/app` covers `build` and `install`
by themselves).

## app

`oneios-tool app [--oneos DIR] [--serial S] CMD` manages the Android app built from
`akshaynexus/OneOS` branch `oneios`. The new manager (`com.akshaynexus.oneios`) requires a
[manual install alongside legacy OneOS](../../../docs/building.md#install-the-oneios-android-manager)
(`com.fahadali.oneos`). Keep the old app and grant root to OneiOS separately. The Android classes
remain in the `com.fahadali.oneos` namespace. Host-tested with fake `adb` and `gh` only.

```sh
oneios-tool app version [--no-phone]     # applicationId, versionName, versionCode, the commit; the installed app's version and certificate
#   versionName/versionCode as Gradle computes them: literal, or (the fork since 0.5.14) `143 + commitsSinceBase` and
#   `"0.5." + (14 + commitsSinceBase)` with commitsSinceBase = `git rev-list --count <versionBase>..HEAD` (0 when git
#   cannot tell). Until 2026-11-21 it read only the literal form: on the fork at 7e34fa4 `app version`, and the app and
#   cycle checks that use it, failed (5 checks).
oneios-tool app doctor                   # JDK 21, an Android SDK with platform 37, the GitHub Packages login
oneios-tool app build [--no-test]        # cd app-android && ./gradlew test assembleFullDebug; then the APK's path, size, sha256, version
oneios-tool app install [APK]            # adb install -r of the build output (or APK)
oneios-tool app install --release v0.1.121 [--repo akshaynexus/OneiOS] [--dir out/app]
oneios-tool app install --release 0.4.86 [--repo akshaynexus/OneOS]   # historical OneOS prerelease
oneios-tool app stage-scripts            # the fork's oneios_switch.sh, oneios_return.sh and oneios_root.sh into the stage
oneios-tool app dir                      # the checkout's path alone (for scripts; the suites' fork_dir)
oneios-tool app kb 24B156 [--check] [--repo .]   # one build's pairing files (assets/kb/ for 24A446, assets/kb-24B156/) from this checkout's records
```

- **The checkout** (the fork becomes the submodule `app/` of OneiOS, 2026-11-15; in a checkout from before it
  there is no `app/`, nothing is said about it and the lookup goes on) is the first of:
  1. `--oneos DIR`;
  2. `ONEOS_DIR`;
  3. the current folder, when it is a checkout;
  4. `app/` of the OneiOS checkout the command runs in (`ONEIOS_ROOT`, else the folder at or above the current
     one with `scripts/bg.sh` and `oneos/interface.md`): the submodule, the default;
  5. `app/` of the OneiOS main checkout, when the command runs in a worktree (found through
     `git rev-parse --git-common-dir`): a new worktree's `app/` is empty;
  6. `OneOS` beside the OneiOS main checkout: the clone from before the submodule.

  Why this order: the owner's order is `app/` first, and among the places the tool finds by itself it is. A
  checkout **named by hand** (1 and 2; 3 is the folder the user stands in) still comes before it, as before the
  submodule, so that a named checkout is never silently replaced by the default. For the same reason a named folder that
  is no checkout is an error and the lookup does not go on to `app/`; and when `ONEOS_DIR` (easy to forget in a
  shell) takes the place of an `app/` that is a checkout, a `note:` line on stderr says so.
  - **A checkout is told by what it holds**, not by its name: `app-android/app/build.gradle.kts` (the version is
    read from it) and `app-android/app/src/full/assets/root/oneios_root.sh`.
  - **An `app/` that is an empty folder is not a checkout**: the submodule is not initialised (a clone without
    `--recurse-submodules`, a new worktree). It is passed over, with
    `note: DIR/app is empty: the app submodule is not initialised (in DIR: git submodule update --init --remote app)`
    on stderr when a later place is a checkout; when none is, that line is in the error, which lists every place
    looked in and why it was not taken (`is not there`, `is empty`, `is not the fork's checkout (no FILE)`) and
    exits with status 1. An `app/` that holds other files is passed over the same way.
  - The first line of every command says which checkout and how it was found, for example
    `OneOS checkout: /x/OneiOS/app (app/ of the OneiOS checkout)`. `cycle` and the suites' `fork_dir`
    (`tests/phone/lib.sh`, through `app dir`) use this same lookup.
- `version` reads `app-android/app/build.gradle.kts` (`applicationId`, `versionName`, `versionCode`; the `full`
  flavour's `-<oneos.series>` suffix when `gradle.properties` sets one; the `probe` flavour's `.probe` and
  `-probe`), the commit, the branch and whether the tree is dirty. With a phone on adb it adds the installed
  manager's application ID, version and certificate SHA-256. It prefers OneiOS and falls back to legacy OneOS.
  With no phone it says why it did not ask. On the real clone (2026-11-12): `com.fahadali.oneos`, `0.4.86`, `115`, `f964d6e`
  (branch `oneios`), clean.
- **The certificate** of an APK is read with the `apk-info-zip` crate (the APK Signing Block, schemes v3.x, v3,
  v2, else the v1 JAR signature). For the installed app the APK is the one file `pm path` names, copied with
  `adb exec-out cat`.
- `doctor` prints `ok`, `MISSING` (the build needs it; exit status 1) or `absent` (only `install` needs it) per
  line: `gradlew`; a JDK 21 (`JAVA_HOME`'s `java`, else the one on `PATH`); an Android SDK (`ANDROID_HOME`,
  `ANDROID_SDK_ROOT`, `local.properties`' `sdk.dir`, `~/Library/Android/sdk`, `~/Android/Sdk`) with
  `platforms/android-37*`; the GitHub Packages login as `settings.gradle.kts` reads it
  (`~/.config/twidget/github.properties` `ghUsername` and `ghAccessToken`, else `GH_PACKAGES_USER` and
  `GH_PACKAGES_TOKEN`); `adb`; `gh`. **A token is never printed**, nor the user name: only where it was found,
  its kind by its prefix (`ghp_`: classic; `github_pat_`: fine-grained, which cannot read GitHub Packages and is
  reported as missing) and its length. Not checked: that the token really has `read:packages`.
- `install` prints the APK's size, SHA-256, target package and certificate. It requires root and a closed session.
  It checks for a matching signing certificate **only on the target package** and never uninstalls either manager.
  A local build uses the checkout's application ID. An explicit APK path targets OneiOS.
- `install --release v0.1.121` uses the exact tag in `akshaynexus/OneiOS`. It requires one
  `OneiOS-<app-version>-debug.apk` because the Android app version and the OneiOS tag are independent.
  Bare `--release 0.4.86` instead targets legacy OneOS and downloads `OneOS-oneios-0.4.86-debug.apk`
  from `akshaynexus/OneOS` tag `oneios-0.4.86`. Both forms accept `--repo OWNER/REPO` and use
  `gh release download` (`GH` overrides the executable). Each download needs a fresh matching `.sha256`.
  The verified pair goes in `out/app` or `--dir DIR`. Missing or ambiguous APKs and checksum failures stop
  the command before adb runs.
- `kb BUILD` (2026-11-25, ios272) writes one iOS build's pairing files into the fork (`assets/kb/` for 24A446,
  `assets/kb-<BUILD>/` for another: 24B156) from this checkout: the OS profile `ios-*-BUILD/profile.toml`,
  `reviewed-BUILD-v54.json`, the lead's and user's reviewed files, `pairs-BUILD.json`, `stubs-BUILD.json`,
  XnuPrelink's `fixtures/fileset-*-symbols.json` (`match/fixtures/`, the folder kernel/prelink/build.sh takes) and
  `kb.json` (format 2: the build, the device, the profile's kernelcache SHA-256, each file's). `--check` writes nothing
  and fails on a file that differs or one that is not a pairing file. On the fork's `assets/kb/` of `38dc4f1`:
  `app kb 24A446 --check` says "none changed" (the folder was copied by hand until then).
  The [`kb::tests` fixtures](../../../docs/port-handoff/kb-fixtures.md) cover all three filesets
  independently of local checkouts. Run `scripts/setup/get-references.sh XnuPrelink` before
  packaging to get the pinned engine and the separate 26C5035r fixture.
- `stage-scripts` is for sessions started without the app (`docs/newtodo.md` step 4): each of the three files is
  pushed, copied to `NAME.part` in the stage as root (`root:root`, mode 0700) and moved into place, so what was
  there is replaced and never written through; the SHA-256 of each staged file is printed before and after and
  must be the fork's file's. The app pins these three by SHA-256: staging other versions than the installed
  app's makes the app's own checks refuse them until it stages its own again.

```sh
tools/oneios-tool/tests/app/run.sh            # 103 checks; ALL OK
```

On the Mac (2026-11-22) it runs with GNU coreutils and sed first on `PATH` (the suite says so when they are not)
under macOS's own `/bin/bash` 3.2: 103 checks, ALL OK, on the fork at its upstream 0.5.35 merge. Before that day
5 checks failed there (the two "refused while a session is open" and the three `stage-scripts` per file): bash 3.2
cannot parse a `case` pattern without its opening `(` inside `$(...)`, so `tests/phone/lib.sh`'s `file_entries`
wrote no JSON for the stand-in stage's manifest. The pattern is `(bin/*)` now.

The stand-ins: a OneOS checkout whose `gradlew` is a script that records its arguments and "builds" an APK; APKs
made by `oneios-tool debug mkapk` (`tests/app/mkapk.py` until 2026-11-21; a zip with an APK Signing Block v2 around a certificate made with `openssl`; the
signature is filler, the tool reads the certificate and does not verify the APK); a `gh` that serves a release's
two files; the stand-in phone of `tests/phone/`. Result, Linux x86_64, 2026-11-12: 65 checks, all ok. What they
cannot show: a real Gradle build, real APKs signed by `apksigner` or Gradle (v2 and v3 blocks as Android writes
them), `adb install` on Android, `gh` against GitHub.

The lookup with the submodule (2026-11-15): 103 checks, 38 more, in stand-in OneiOS checkouts (their own git
checkouts with `scripts/bg.sh` and `oneos/interface.md`): `app/` present (first, before `OneOS` beside; from a
folder inside the checkout; with `ONEIOS_ROOT` from outside; `app dir`; `app build` runs gradlew in
`app/app-android`); `app/` empty (alone: status 1 with the command; with `OneOS` beside: that one, the note on
stderr only); `app/` with other files, and with the build file but without `oneios_switch.sh` (passed over, said);
`--oneos` and `ONEOS_DIR` before a present and an empty `app/`; a named folder that is empty or no checkout (an
error, `app/` is not taken instead); the current folder; `OneOS` beside the checkout from a worktree; a worktree
with no `app/`, an empty one and its own; none found, in a checkout and outside every checkout. Seven of them use a
**real git submodule** (`git submodule add -b oneios` of the stand-in fork into a stand-in OneiOS checkout, then
`git clone` without `--recurse-submodules`): the clone's `app/` is an empty folder and the tool says so with the
command; after `git submodule update --init --remote app` it is the checkout, with the submodule's version; a new
worktree's `app/` is empty and the main checkout's is taken. The crate's own tests (`cargo test -p oneios-phone`,
`app::tests`, nine) check the order on made-up folders. `modes.sh`, Linux x86_64, 2026-11-15: `host` and
`stand-in` mode each phone 222, app 103, cycle 117 checks, all ok, no stand-in session left; `cargo test
--release`: 134 passed, 0 failed. **Not tested:** OneiOS's own `app/` submodule (it is added on another branch;
in this checkout there is no `app/`, and every suite here found the fork as `OneOS` beside the main checkout, the
sixth place), CI, macOS, a real build or install from `app/`.
