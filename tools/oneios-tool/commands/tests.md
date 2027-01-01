# Build, test and inspect CLI behavior

[CLI reference](../README.md)

Run the workspace tests on the host. Phone harnesses below are separate device tests and can write to the device.

- [Build and tests](#build-and-tests)
- [The command line](#the-command-line)

## Build and tests

```sh
cargo build --release --manifest-path tools/oneios-tool/Cargo.toml     # -> tools/oneios-tool/target/release/oneios-tool
cargo test  --release --manifest-path tools/oneios-tool/Cargo.toml     # unit tests: synthetic data only, no Apple file
tools/oneios-tool/tests/compare-all.sh [PART...]                       # every comparison below whose inputs are named (its header)
```

Rust 1.95 or newer (apk-info-zip 1.1.1 needs 1.95, macos-unifiedlogs 1.88; built with 1.98.0, and 1.99.1 on the Mac). Linux x86_64 (2026-11-12): clean build 1 min 20 s
with two jobs, 51 unit tests pass (`oneios-common` 3, `oneios-image` 29 + 1, `oneios-ioslog` 4, `oneios-log` 7, `oneios-sym` 7),
`parity.py` (the image tool against the Python `imagetool.py`; both deleted on 2026-11-21): 138 cases, all the same. macOS arm64: the three first tools were built and compared there on 2026-11-12
(the numbers in [todo_rust.md](../todo_rust.md)). On 2026-11-16 the complete release workspace built on macOS arm64,
`oneios-common` passed 16 tests, `prelink` audited a phone kernel, and `image apfs-copy` read the real SystemOS image there.
One portability fix was needed: Linux/Android's `sched_getscheduler`/`sched_setscheduler` is guarded out of other hosts;
`set_nice` still sets the nice value everywhere.

2026-11-15, Linux x86_64, with `serve` (branch `tool-app-progress`): `cargo test --release`, **175 tests pass, none
fail** (`oneios-common` 15, of them `job` 8; `oneios-image` 34 and its `tests/` 5 + 1 + 1, the new one
`apfs_copy.rs`; `oneios-ioslog` 4; `oneios-kernel` 5 + 12; `oneios-ksym` 4 + 9; `oneios-log` 8; `oneios-package` 6;
`oneios-phone` 29, of them the local forms 3; `oneios-prelink` 3; `oneios-serve` 8; `oneios-sym` 7;
`oneios-testkit` 2; `oneios-tool` 1 + `tests/serve.rs` 21). The box ran other agents' builds: a build took 10 to
22 minutes.

**For the phone itself (Android arm64, 2026-11-15; the first step of `docs/TODO.md`, "Make the iOS image on the
phone").** With the NDK's clang as the linker (API 30), from the Mac:

```sh
N=$ANDROID_NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin      # linux-x86_64 on Linux
rustup target add aarch64-linux-android
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$N/aarch64-linux-android30-clang \
CC_aarch64_linux_android=$N/aarch64-linux-android30-clang AR_aarch64_linux_android=$N/llvm-ar \
  cargo build --release --target aarch64-linux-android -p oneios-tool --manifest-path tools/oneios-tool/Cargo.toml
$N/llvm-strip -o oneios-tool-android tools/oneios-tool/target/aarch64-linux-android/release/oneios-tool
```

It built in 26 s on the Mac (13.9 MB stripped, a PIE for `/system/bin/linker64`). One change was needed:
`oneios-image`'s in-kernel copy calls the `copy_file_range` system call itself, because the libc crate has no wrapper
for Android. Run as root on the S24 Ultra, on the staged files of `/data/local/tmp/oneios` (One UI up, no session):
`ioslog boots data/data.img` 3.1 s, `ioslog show data/data.img --boot last -o FILE` 4.0 s (540,553 entries),
`image apfs-ls image/os.img /` 0.07 s. Not run on the phone yet: `prelink`, `remotezip`, `image apfs-copy`, the
`package` check. **In the runtime package** (branch `app-oneios-tool`): `runtime/package.sh` builds it this way
(API 30 linker, `llvm-strip --strip-all`) into `bin/oneios-tool` and beside the package as
`oneios-tool-VERSION-android-arm64` with its `.sha256`, in CI and in the release (`docs/releases.md`, "oneios-tool for
the phone"); the OneOS app runs that file as root, one `serve` per flow (`oneos/interface.md` section 9). On the
4-CPU Linux PC the first Android build took 23 min with `-j 2`.

With `serve` (2026-11-15, "serve" below) the same lines build on the Linux PC (NDK r28c, `linux-x86_64`, API 30;
`rustup target add aarch64-linux-android`): **14,556,592 bytes stripped** (13.9 MB before), a PIE for
`/system/bin/linker64`; 12 to 22 min on that PC while other agents' builds ran (270 to 480 s of CPU). One change was needed:
bionic calls the time-sharing class `SCHED_NORMAL` (the libc crate for Android has no `SCHED_OTHER`). **This build
was not run**: no phone on that box. On Android the tool puts itself at nice 10 (every command; `--nice` 10 to 19).
The measurement to run on the phone, as root with One UI up and no session:

```sh
adb push oneios-tool-android /data/local/tmp/oneios-tool && adb shell chmod 755 /data/local/tmp/oneios-tool
adb push tools/oneios-tool/tests/phone/serve-on-phone.sh /data/local/tmp/serve-on-phone.sh
adb shell su -c 'sh /data/local/tmp/serve-on-phone.sh' 2>&1 | tee serve-on-phone.txt     # the readings, sums, hashes, verify, apfs-copy, ioslog, a SIGTERM
adb shell su -c 'sh /data/local/tmp/serve-on-phone.sh prelink' 2>&1 | tee serve-on-phone-prelink.txt   # after its inputs were pushed (the script's header)
adb shell su -c "sh /data/local/tmp/serve-on-phone.sh fetch 'https://updates.cdn-apple.com/.../iPhone18,2_27.0.1_24A446_Restore.ipsw'"   # the profile's url
```

Each request runs with one thread, with all, and with one again (the first run also reads the files into the page
cache), under the shell's `time`; the script prints each request's last event and its `bye` line (`threads` 1,
`children` 0), compares the hash list with the staged one and the two copies with each other, and removes
`/data/local/tmp/oneios/work` at the end. A dry run of it on the PC, on a stand-in stage of the real set, is where
the PC's numbers in "serve" come from.

No Apple file is in the repository: the tests make their own stand-in caches, images and logs, and the comparison
scripts read Apple's files in place (`inputs/`, `out/`, both git-ignored).

## The command line

Check the subcommand help before scripting. Invalid invocations of `image` and `sym` exit 1.
Missing subcommands for `log` and `prelink` exit 2, while invalid arguments exit 1.
The top-level parser and `ioslog` use 2. Compatibility behavior includes the following cases.

- `image`: arguments after the ones a command reads are taken and ignored, and an option given twice counts
  the first time, as in imagetool.py (it reads its arguments by position and its options by name).
- `sym`: an address may be negative (`dsc.py`'s `int()` takes `-0x20`), so its words may start with a hyphen;
  clap then hands an option that follows a word over as a word, and `sym` reads it as the option it is.
- `log`: every subcommand takes every option (one it has no use for is ignored).
The help text is clap's now (`--help`); `image`'s old usage text is still what a wrong `image` command prints.

**`--jobs N` and `--nice N` (2026-11-15), before the tool's name:** `oneios-tool --jobs 4 --nice 15 image apfs-copy ...`.
- `--jobs N` (1 to 8) is the number of threads of the work that splits: the hash lists and the set's `verify`, the
  APFS copy, the prelink (the kexts' scans, and the steps of `prelink build` that run at the same time), and the
  range requests of `image fetch` and `remotezip get` when they name no `-j`. Without it a command that runs alone
  keeps the threads it always had (rayon's default: every CPU; 8 range requests), so the builds on a PC do not
  change. `oneios-tool serve` has its own `--jobs`, whose default is the online CPUs, at most 8.
- `--nice N` (10 to 19) puts the process at that nice value before its first thread starts (on Linux a nice value is
  a thread's, and a new thread takes its maker's) and out of a realtime class if it was started in one. **On
  Android the tool does this without the option, at nice 10;** `serve` does it everywhere. It never raises its
  priority and never asks for a realtime class.
- A wrong value is said on standard error, with exit status 2 (`--jobs 0`, `--jobs 9`, `--nice 5`).

The code is `oneios-common/src/job.rs`: the thread count, the nice value, and what a request of `serve` adds (its
stop, its progress, its temporary files, the heat and battery limits). A command that runs alone sees none of the
latter: every check is one atomic load.
