# Install or build the Android manager

[Build guide](../building.md)

For an existing install, check `oneios-tool app version` and `oneios-tool app doctor` before replacing anything.

- [7. The OneOS fork app](#7-the-oneos-fork-app)
- [Install the OneiOS Android manager](#install-the-oneios-android-manager)
- [The checkout: the submodule `app/`](#the-checkout-the-submodule-app)

## 7. The OneOS fork app

### Install the OneiOS Android manager

The first move from OneOS to OneiOS is a **manual, side-by-side install**. Android treats
`com.akshaynexus.oneios` as a separate app. Keep `com.fahadali.oneos` installed during migration.
Stop iOS and close OneOS before opening OneiOS. Grant the new package root access separately.
Both apps share the existing stage. The [settings import](https://github.com/akshaynexus/OneOS/blob/oneios/docs/ios-migration.md)
requires the same Android user and matching signers. Android component names still use the
`com.fahadali.oneos` namespace, for example `com.akshaynexus.oneios/com.fahadali.oneos.ui.MainActivity`.

With One UI running and the guest stopped, install the APK from a OneiOS release by its **full tag**.
This command needs `gh` and `adb` and works without the app checkout.

```sh
oneios-tool app install --release v0.1.121
```

The CLI downloads exactly one `OneiOS-<app-version>-debug.apk` and checks its matching `.sha256`
before contacting the phone. The Android app version can differ from the release tag.
Use `--repo OWNER/REPO` to override `akshaynexus/OneiOS` and `--dir DIR` to change the download folder
from `out/app`. A bare app version such as `--release 0.4.86` requests the historical
`oneios-0.4.86` prerelease from `akshaynexus/OneOS` and targets the legacy package.
An update must match the signing certificate of the package being updated. The CLI never uninstalls either app.

### The checkout: the submodule `app/`

The fork (`https://github.com/akshaynexus/OneOS`, branch `oneios`) is the submodule `app/` of this repository
(`.gitmodules`: `branch = oneios`). Clone both at once, or add it to a checkout you have:

```sh
git clone --recurse-submodules https://github.com/akshaynexus/OneiOS     # app/ at the commit OneiOS recorded
git submodule update --init app            # an existing checkout: the same
git submodule update --remote app          # app/ at the head of the fork's branch oneios (what CI builds)
git -C app switch oneios                   # to work on the fork in app/: a branch instead of a detached head
```

`--remote` moves only your `app/`; `git status` then shows `app` as modified. The commit OneiOS records for
`app/` moves forward only in a commit made to pin it (`git commit -m "app: pin the fork at <sha>" --
app`). Recorded now: `bd4bbf2` (2026-11-23, after v0.1.19: the switch's inner shell waits for xnuhost and records how it ended,
`exit N` or `killed by signal S`, in its log and `session/xnuhost.exit`; the watcher copies it into `return.log` with what the
host saw right after (dmesg, lmkd, logcat, the memory pressure); the app's log view names it (`killed by SIGKILL`); Gradle
tests on the build laptop (`./gradlew test`): 719, 0 failures) on `6e3e387` (2026-11-23, for v0.1.19: the switch reads system_server's watchdog nodes with one `ls -l`
per process, not one `readlink` per fd (`6437eef`: 1522 fds took 48 s on the phone, past the watcher's 60 s), and root's
switch verb hands the app's versionCode to xnuhost's `versions:` line (`ONEIOS_APP_VERSION_CODE`); app 0.5.80 (209);
Gradle tests on the build laptop (`./gradlew test`): 717, 0 failures) on `4416d6f` (issue 75: Make iOS image names
its profile) on `ff2e4a6` (2026-11-23: fork branch `sm8850-support` on `5568231`, for `oneios`: the tribalfs packages from their three GitHub Packages registries with the environment's token first, JitPack never asked for them (YMGPwcca/OneOS `ab28274`, `590b4a6`); an early return writes the shmem THP mode back too, which the switch now writes only under its stop lock (part of their `403d8b4`); the Galaxy S26 Ultra warned with what is known, not refused (their refusal not taken: `docs/s26.md`); Gradle tests on the build laptop (:core:model:test :core:safety:test :core:root:testDebugUnitTest): 706, 0 failures) on `5568231` (2026-11-23: fork branch `s928w-support` on `726b66a`, for `oneios`: every S24 Ultra model number, the Canadian SM-S928W with its US bootloader and vendor model too, gets the SM-S928B's iOS 27 card, gate and switch, host-tested in `OneiosTest`, `ProfilesTest` and `OneiosScriptTest`; Gradle tests on the build laptop (:core:model:test :core:safety:test :core:root:testDebugUnitTest): 703, 0 failures) on `726b66a` (2026-11-23: fork `oneios` with `0cd45ad`, the boot screen's bar, and `2ef79b6`, CI signs with the shared key, merged into the upstream merge; the merged tree's Gradle tests on the build laptop: 701, 0 failures) on `6abbf5b` (2026-11-22: upstream OneOS 0.5.32 to 0.5.35 merged, `925a978`, version 0.5.65 (194); the core:root tests take `head -c 0` on a Mac; before it `43fc1b3`: upstream OneOS 0.5.31 merged; Update the kernel fetches Apple's kernelcache on the phone; Make iOS image builds the whole set on a fresh phone;
the pairing files without Python, kb format 2, 2026-11-22; the shared debug key; a quick status that names its steps and stops after 20 s without root, the setup steps on iOS 27's page, clearer runtime and image choices, live hardware-check output; a check blocked by another job waits visibly). CI does not use the recorded commit: every build takes the head of `oneios` (`git submodule update --init
--remote app`, [releases.md](../releases.md) "CI and releases"). Nothing of OneiOS walks into `app/`:
`git ls-files` (the CI checks, the host-test loop, `check-tracked-files.sh`) lists it as one entry, the runtime
package takes `runtime/`, `kernel/` and `LICENSE` only, and the runtime job never checks it out.

Use these commands to inspect or build the manager from the fork.

```sh
T=tools/oneios-tool/target/release/oneios-tool
$T app version           # applicationId, versionName, versionCode, the commit; with a phone: the installed version and certificate
$T app doctor            # JDK 21, an Android SDK with platform 37, the GitHub Packages login (a token is never printed)
$T app build             # cd app-android && ./gradlew test assembleFullDebug (--no-test); then the APK's path, size, sha256, version
$T app install           # adb install -r of that APK; refuses another signing certificate (never uninstall: that wipes the app's data)
$T app install --release v0.1.121    # OneiOS manager from this release, through gh
$T app stage-scripts     # the fork's oneios_switch.sh, oneios_return.sh, oneios_root.sh into the stage, sha256 before and after
$T app kb 24B156         # iOS 27.2.1's pairing files into the fork's assets/kb-24B156/ from this checkout (--check: compare only)
```

The checkout is the first of: `--oneos DIR`; `ONEOS_DIR`; the current folder when it is a checkout; `app/` of the
OneiOS checkout (the submodule: the default); `app/` of the OneiOS main checkout when the command runs in a worktree;
`OneOS` beside the OneiOS main checkout (the clone from before the submodule). A checkout named by hand comes before
`app/`, and a named folder that is no checkout is an error, not a reason to take `app/`. A checkout is a folder with
`app-android/app/build.gradle.kts` and `app-android/app/src/full/assets/root/oneios_root.sh`, whatever its name.
For an empty `app/` the tool prints `git submodule update --init --remote app`
and looks further; with nothing found it ends with status 1 and lists the places. Each command's first line says
which checkout and how it was found; `$T app dir` prints the path alone. `cycle` (section 6) uses the same lookup.
By hand, and what the tool runs:

Repo `akshaynexus/OneOS`, branch `oneios`. OneiOS APK jobs build the head of that branch
(`./gradlew test assembleFullDebug`, and `./gradlew test` on macOS, see [releases.md](../releases.md)).
For CI's Maven Central fallback locally, pass `--init-script /absolute/path/to/OneiOS/.github/scripts/gradle-central.gradle`
to Gradle for both `:guest:assembleDebug` and the host build. The fork historically published
`oneios-<version>` prereleases. Current APKs ship with [OneiOS releases](https://github.com/akshaynexus/OneiOS/releases).
For a local build, use a `read:packages` token in `~/.config/twidget/github.properties`
(`ghUsername`, `ghAccessToken`), then `cd app-android && ./gradlew test assembleFullDebug`.

**oneios-tool in the app (fork branch `app-oneios-tool`, PR akshaynexus/OneOS#10; not run on the phone yet).** The app
runs the staged runtime's `bin/oneios-tool serve` as root, one process per flow (`oneios_root.sh tool work|read`, the
fork's `docs/oneios.md` "oneios-tool in the app"): **Make iOS image** (Set up iOS 27's image step, and Tools on iOS
27's page: the tool's `fetch` of the IPSW's members, then `make-image` and `tweaks`, which the tool still refuses),
**Check every file** (Tools), **CPU, clocks and threads** (Hardware checks), and in Session logs **Analyse the last
session**, **iOS's own log: boots** and **last boot**. The screen shows the tool's steps, progress, time left, space,
pauses and refusals as the tool sends them (`tools/oneios-tool/README.md`, "serve"), with **Pause**/**Resume** when the
tool takes them, "No network" while Android has none (the app then pauses the request and resumes it when the
network is back), and "Resume: <flow>" after OneiOS was ended in the middle of a flow. On a PC the tests run the app's
side against a stand-in `serve` and the real one (`OneiosToolSessionTest`, `OneiosToolScriptTest`,
`OneiosToolRealTest`).

**Phone test plan.** Start with One UI running and no iOS session. Grant OneiOS root in KernelSU after installing it.
Save each step's screen (`adb exec-out screencap -p > step.png`) and what it says.

1. *The APK and the runtime.* [Install the manager from a release](#install-the-oneios-android-manager) or run
   `oneios-tool app build && oneios-tool app install` for a local build. The runtime of this branch with
   `bin/oneios-tool` and `lib/profiles/`:
   `oneios-tool build package 0.1.10-dev`, then in the app iOS 27 → Set up iOS 27 → Get the runtime → I have the file
   (the `.tar.zst` pushed with `adb push out/release/oneios-runtime-0.1.10-dev-arm64.tar.zst /sdcard/Download/`).
   Expect: the runtime step done, "every file checked". `oneios-tool phone sums` lists `bin/oneios-tool`.
2. *The notification permission.* Opening Set up iOS 27 the first time asks for notifications (Android 13+): allow it.
3. *Check every file* (iOS 27 → Tools). Expect: Starting oneios-tool, then two `sums` requests, each with its steps
   (Reading the list, Checking the files), progress and time left, and at the end Done with "N files, ... all as
   listed". With no image set staged the second is refused `not-found` and the screen says so in the tool's words.
   While it runs: `adb shell su -c 'ps -A -o PID,NI,CMD | grep oneios-tool'` shows one process at NI 10; after Done,
   none.
4. *CPU* (Hardware checks → With oneios-tool → CPU, clocks and threads): the tool's lines and its eight `cpu` rows.
5. *Session logs* → With oneios-tool: Analyse the last session (`log-list`, then the xnuhost log's last 4000 lines),
   iOS's own log: boots and last boot (`ioslog-*` on `data/data.img`; refused `not-found` before a first session).
6. *Make iOS image* (Tools → Make iOS image; about 10.6 GiB from Apple's server into `/data/local/tmp/oneios/make/
   inputs`: check `df -h /data` first). Expect: `fetch`'s steps (Reading the IPSW's directory, Downloading and checking
   the members), its `space` (need and free), progress with speed and time left.
   - *Pause, then Resume* after a minute: the progress stops and the line says Paused (or the tool's words); Resume
     goes on from the same byte count, not from 0. (Needs the tool of `tool-download-resume`; a tool without `pause`
     shows no Pause button.)
   - *Airplane mode* on in the middle: the line says No network (and the tool's `net` words with its next try);
     airplane mode off: it goes on by itself, without Resume. Airplane on, Pause, airplane off: it stays paused until
     Resume.
   - *OneiOS ended in the middle*: `adb shell am force-stop com.akshaynexus.oneios` while it downloads. Expect: within
     10 s no `oneios-tool` process (`ps` as above; the tool ends at the end of its input, or root's `untool` ends
     it), the `.part` files kept under `make/inputs`. Open OneiOS → iOS 27 → Tools → Make iOS image: the screen offers
     "Resume: Make iOS image"; tapped, `fetch` says the members already done are "already complete" and the rest go
     on from their parts.
   - At the end of `fetch`: "Not done, as the tool says" with `make-image: unknown: ...` and `tweaks: not-ported:
     The root tweaks are not in this tool yet ...`. Nothing is staged (`image/` unchanged). (That was the tool
     before 2026-11-21. Since then `tweaks` is in the tool, and the app's `tweaks` without keys is refused `usage`
     (`"data" is missing`): `make-image` runs the tweaks itself; oneos/interface.md.)
7. *Stop*: start Check every file, Stop: "Stopped: what it made for this was removed", no `oneios-tool` process.
8. *No runtime*: Remove the iOS files (Manage), then Tools' rows are gone; Set up iOS 27 → Make iOS image says
   "oneios-tool did not start" with root's reason; the app does not crash.
9. Afterwards: `adb shell su -c 'rm -rf /data/local/tmp/oneios/make'` frees the 10.6 GiB (Apple's files: never copy
   them off the phone into git or a release).

The times of each request on the phone, without the app (`--request`: standard input's end would cancel a request),
as root with the runtime of this branch staged. The requests go in a small script that is pushed, so that no shell
between the Mac and the tool takes the JSON's quotes (the CLI has no command for this yet):

```sh
cat > /tmp/oneios-measure.sh <<'EOF'
S=/data/local/tmp/oneios; T=$S/runtime/bin/oneios-tool
for r in \
  '{"id":"1","cmd":"sums","dir":"/data/local/tmp/oneios/runtime","list":"/data/local/tmp/oneios/runtime.sha256","strict":true}' \
  '{"id":"2","cmd":"sums","dir":"/data/local/tmp/oneios/image","list":"/data/local/tmp/oneios/image.sha256","strict":true}' \
  '{"id":"3","cmd":"cpu"}' \
  '{"id":"4","cmd":"log-list"}' \
  '{"id":"5","cmd":"log","file":"xnuhost","tail":4000}' \
  '{"id":"6","cmd":"ioslog-boots","source":"/data/local/tmp/oneios/data/data.img"}' \
  '{"id":"7","cmd":"fetch","profile":"/data/local/tmp/oneios/runtime/lib/profiles/ios-27.0.1-iPhone18-2.toml","indir":"/data/local/tmp/oneios/make/inputs","only":["trust-system"],"resume":true}'; do
  echo "== $r"; time "$T" serve --stage "$S" --request "$r" | grep -E '"ev":"(ok|refused|failed)"'
done
EOF
adb push /tmp/oneios-measure.sh /data/local/tmp/oneios-measure.sh
adb shell su -c 'sh /data/local/tmp/oneios-measure.sh' 2>&1 | tee oneios-measure.txt
adb shell su -c 'rm /data/local/tmp/oneios-measure.sh'
```

Request 7 fetches one member of 3,191 bytes from Apple's server (on the Linux PC: 0.5 s, and "already complete" the
second time).
