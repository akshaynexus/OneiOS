# Android runtime and host checks

[Build guide](../building.md)

Build with `oneios-tool build runtime out/stage-24B156`. Run the host suite separately with `oneios-tool build runtime --test`. Neither command boots the phone.

- [4. The runtime (xnuhost, helpers, phone tools)](#4-the-runtime-xnuhost-helpers-phone-tools)
- [Native iKernel host tests](#native-ikernel-host-tests)

## 4. The runtime (xnuhost, helpers, phone tools)

The experimental KeyMint helper has a separate Cargo manifest and build. See [keystore-tee.md](../keystore-tee.md) for the build, host checks, and prerequisites for enabling the transport.

The Rust port replaced the old C host. See the [crate map and original validation results](../../runtime/RUST.md).

Build hosts: a Linux x86_64 PC, or a Mac (Apple Silicon; macOS 27 tested). Needs rustup's stable toolchain with the
targets `aarch64-linux-android` and `aarch64-unknown-none`, and `rustfmt` and `clippy` for the lint (section 0). Cargo
links `aarch64-linux-android` with `runtime/ndk-cc` (`runtime/.cargo/config.toml`), the NDK's
`aarch64-linux-android30-clang`, found as every runtime script finds the NDK: `$NDK`, else `$ANDROID_NDK_ROOT`, else
`$ANDROID_NDK_HOME`, else the SDK's `ndk/28.2.13676358` (`$HOME/Android/Sdk` on Linux, `$HOME/Library/Android/sdk` on
macOS; the prebuilt tools of `linux-x86_64` or `darwin-x86_64` by `uname -s`). The scripts use no GNU-only tool: sizes
with `wc -c`, CPUs with `getconf _NPROCESSORS_ONLN`, checksums with `sha256sum` or `shasum -a 256`.

```sh
runtime/build.sh STAGE            # -> STAGE/bin/xnuhost (static, the task stub inside it), the bridges' helpers, the
                                  #    display helper, and the phone checks (gpuctl, bridgectl, wifictl, brightctl,
                                  #    batteryctl, thermalctl, sensorctl: `sensorctl qrtr` is read only, 2026-11-25, displayctl, camctl, encctl: its `encctl decode FILE` tests the decoder, 2026-11-24); then the NEEDED and symbol
                                  #    check of the stage (runtime/package/elf-check.sh, below)
runtime/build.sh --with-gunyah STAGE  # same as above, requiring static bin/oneios-gunyah (also built automatically when
                                  #    runtime/gunyah/Cargo.toml is present, or WITH_GUNYAH=1; docs/gunyah.md)
runtime/build.sh gunyah [OUT]     # build only static bin/oneios-gunyah into OUT/bin/oneios-gunyah (default out/gunyah)
oneios-tool build gunyah all       # the Galaxy S25 Gunyah runtime's host side, firmware, verified root and boot disk
                                  #    in out/gunyah; `build gunyah stage` pushes the images and the disk (docs/gunyah.md section 9)
oneios-tool build package 0.1.0-dev      # -> out/release/oneios-runtime-0.1.0-dev-arm64.tar.zst + .sha256 + runtime.json,
                                  #    with bin/oneios-tool (below), and oneios-tool-0.1.0-dev-android-arm64 + .sha256;
                                  #    --with-gunyah (or WITH_GUNYAH=1, optional GUNYAH_BIN=PATH) requires bin/oneios-gunyah
                                  #    and lib/gunyah's crosvm, firmware and host modules (oneios-tool build gunyah host),
                                  #    and emits "gunyah_runner": "bin/oneios-gunyah" in runtime.json (omitted when absent);
                                  #    CI and oneios-tool release package with --with-gunyah by default;
                                  #    OUT_DIR=DIR KERNEL_DIR=DIR for another output and kernel (relative: from the current folder)
                                  #    METAL_DIR=DIR (userland/metal/build.sh's output) CAMERA_DIR=DIR (userland/camera/build.sh's):
                                  #    the iOS plug-ins as lib/guest/, which the phone's Make iOS image seeds (releases.md)
                                  #    METAL_BOOT_ADDON=1 (release.sh sets it): each Metal folder's NativeAdrenoMetal.gpuaddon
                                  #    also as kernel/gpuaddon, kernel/<build>/gpuaddon: xnuhost's boot addon for an older
                                  #    image of that build (gpu.md, issue #86)
# CI can pass ONEIOS_HOSTED_RUNTIME_STAGE=DIR from the verified same-checkout
# build runtime job; use IKERNEL_DIR too when packaging both runtimes.
runtime/package/elf-check.sh DIR  # can Android load every library and dynamic helper under DIR? (a stage, or one file)
runtime/host-tests.sh             # every host test of the runtime, one summary line per part (below)
runtime/build.sh --test           # the same as runtime/host-tests.sh
runtime/tests/host.sh             # what CI runs for the runtime: cargo test, fmt, clippy, check-arm64.sh smoke check
```

`runtime/build.sh STAGE` runs `cargo build --release --locked --target aarch64-linux-android` twice: the static programs
(`crt-static`; target dir `runtime/target/android-static`: `xnuhost` and `gpuctl` of the `xnuhost` crate; `bridgectl`,
`wifictl`, `brightctl`, `batteryctl`, `thermalctl`, `sensorctl` of `onebridges`) and the dynamic ones that call Android's libraries
(`runtime/target/android`: `oneios-audio` of `onebridges`, `oneios-camera` and `camctl` of `onecamera`,
`oneios-encoder` and `encctl` of `oneencoder`), then `oneios-tool build runtime display` (`oneios-display`,
`displayctl`, `liboneios-display.so`, `oneios-display.dex`) and copies `runtime/bridges/net/oneios-net.sh`; every
program is stripped with the NDK's `llvm-strip` into `STAGE/bin`. The two target dirs keep the two builds from
rebuilding each other. `xnuhost`'s Rust build script builds the task stub and links its
flat blob in; `drm2kgsl-sys`'s `build.rs` compiles the patched renderer from `external/virglrenderer` (below).

For work on one crate (`cd runtime` first):

```sh
cargo test -p xh-core                           # one crate's tests (xnuloader, onebridges, onecamera, oneencoder,
                                                #   oneios-display, xnuhost, drm2kgsl-sys, xnuhost-abi, ...)
cargo test -p onebridges thermal                # the tests whose names contain "thermal"
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
cargo run -p onebridges --bin thermalctl -- report    # a phone check on this machine (Linux; reads its sysfs)
cargo build --release --target aarch64-linux-android -p onebridges --bin brightctl \
  --config 'target.aarch64-linux-android.rustflags=["-C","target-feature=+crt-static"]'   # one static phone program
runtime/xnuhost/check-arm64.sh smoke check      # the static xnuhost under qemu-aarch64: the vCPU machinery, then the
                                                #   test kernel's three boots (more below)
```

Several people building at once give each their own `CARGO_TARGET_DIR` (e.g. `runtime/target/NAME`), so cargo's lock
never makes one wait for another.

**`bin/oneios-tool`, the Rust tools for the phone** (2026-11-15). `oneios-tool build package` builds `tools/oneios-tool` for
`aarch64-linux-android` with Cargo. Install the target with `rustup target add aarch64-linux-android`. The package
builder uses the NDK's `aarch64-linux-android30-clang` and `llvm-ar` for the build, then strips the binary with
`llvm-strip --strip-all`, checks that it is a PIE for `/system/bin/linker64` with no `.symtab` and no DWARF section (`.debug_info`, `.debug_line`, ...; Rust's small allocated `.debug_gdb_scripts` stays),
and puts it in the package as `bin/oneios-tool` (it then goes through the package's elf-check and the Apple-file check
like every other file) and beside it as `out/release/oneios-tool-VERSION-android-arm64` with its `.sha256` (the same
bytes). `ONEIOS_TOOL_ANDROID=PATH` takes a binary built elsewhere; `CARGO_TARGET_DIR` is honoured. The OneOS app runs
it as root from the staged runtime (`oneios_root.sh tool`, [oneos/interface.md](../../oneos/interface.md) section 9).
The first build of the Android target took 23 min on this 4-CPU PC with `-j 2` (the Mac: 26 s); later package runs
reuse cargo's build. `runtime/package/test.sh` checks that the package lists `bin/oneios-tool` with mode 0755 and that
the file beside it is the same; `.github/scripts/check-phone-tool.sh VERSION` does the same in CI and the release.

`external/virglrenderer` (`scripts/setup/get-references.sh virglrenderer`) must be there before a build that goes to
the phone: without it xnuhost and gpuctl build with the 2D GPU only and say so at run time ([releases.md](../releases.md)).
Since 2026-11-22 `runtime/build.sh STAGE` (and so `oneios-tool build package`) **refuses** to build a stage without it (`build:
no GPU renderer: .../external/virglrenderer/src/drm/drm2kgsl is missing`, exit 1; when `external` is a link whose target
is gone it says so); `XNUHOST_2D_ONLY=1` builds the 2D-only xnuhost on purpose, `VIRGL=DIR` names another checkout.
Ported from `YumikoHayamato/OneiOS` (b7efdea): there `external` was a link into a tmpfs that a reboot emptied, a
runtime came out 2D-only without a word, and an S25 Ultra session drew iOS on the CPU. Without the checkout
`drm2kgsl-sys` builds without the renderer and says so with a cargo warning (`drm2kgsl_sys::AVAILABLE` is false); its
`build.rs` applies `runtime/xnuhost/drm2kgsl/patches` in name order to a copy of the renderer's sources in cargo's
`OUT_DIR` (the checkout is never changed). `runtime/package/elf-check-test.sh` checks the refusal; it and
`runtime/package/test.sh` build 2D-only in a tree without the checkout (a fresh worktree), so their link and package
checks still run there.

`runtime/host-tests.sh` runs, and prints one line each for (`runtime/host-tests.sh`'s header has the details):

| Part | What |
|---|---|
| `workspace` | `cd runtime && cargo test --workspace --locked`: every crate's tests. drm2kgsl's and the stand-in KGSL scenarios when `external/virglrenderer` is there (the memory ones need `/dev/udmabuf`); the binder tests on a binderfs in a user namespace (`runtime/bridges/hal/binderfs.rs`; they print "skipped" where the kernel has none); the encoder's stand-in streams decoded by `ffmpeg` when it is there |
| `ikernel-boot` | Runs native iKernel's IOKit startup against a synthetic `registry.bin` in an isolated child with a timeout. Runs by default on Linux, including the Mac's Linux container, without firmware, an NDK or QEMU. |
| `lint` | `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| `boot` | only with `QEMU=1` (skipped by default since 2026-11-24: the phone is the test, CLAUDE.md): `env -u QEMU runtime/xnuhost/check-arm64.sh smoke check` (when the NDK is there; `QEMU` there is a qemu binary and is used only when executable, so `QEMU=1` never reaches it as one): the vCPU machinery alone, then the static Android xnuhost booting the Rust test kernel three times, under qemu-aarch64 on an x86_64 PC, as it is on an arm64 host |
| `port` | `sh scripts/port/test-verify-host.sh` (the read-only phone preflight against stand-in phones) |
| `metal-amd` | only with `METAL_AMD=1`, on Linux (a Mesa build of several minutes): `userland/metal-amd/host-test.sh`, the A56's guest Mesa (section 9, "The A56's guest Mesa"); then `metal-amd-air` (`userland/metal-amd/air/host-test.sh`) and `metal-amd-gl` (`userland/metal-amd/gl/host-test.sh`, the A56's OpenGL ES: section 9). It is not a `tests/host.sh`, so CI does not run it |
| `links` | `runtime/package/elf-check-test.sh`, the link rule and the check of the next section (needs the NDK) |
| `package` | `runtime/package/test.sh` (needs the NDK) |

`runtime/package/test.sh` runs two complete builds to check reproducibility, then stages one Android runtime
for package validation cases. Each case copies that raw stage before generating or validating package contents.
The reuse path is tested against the full package checksum and rejects release versions; Gunyah still uses the
full build path.

The ARM64 machine smoke and synthetic test-kernel checks default to a 1 TiB guest address reservation
under QEMU user-mode (`QEMU_RESERVED_VA=0x10000000000`). This reserves addresses, not RAM, and confines the
task stub’s inherited-address cleanup. The test-kernel checks also set a nonzero default
host base (`QEMU_GUEST_BASE=0x100000000000`) so re-reserving unmapped guest address zero does not hit Linux’s
minimum mapping address. The idle-trim fixture touches sparse virtual aliases of one page
to exceed the small page-table cutoff without relying on QEMU’s own mappings. Its trim and refault
assertions still run. Explicit overrides, native ARM64 launch settings, and the phone runtime are unchanged.

A part that ends with exit 0 but skipped something shows the first "skipped" line. The exit code is 1 when a part
failed. `runtime/tests/host.sh` is the shorter set CI runs (CI runs every executable `*/tests/host.sh`): the
`workspace` and `lint` parts and `check-arm64.sh smoke check` when the NDK and `qemu-aarch64` are there (skipped with a
line otherwise). Other host tests: `userland/tests/host.sh` (the guest helpers' C, built for this machine).
`scripts/image/tests/run.sh` (the Python image tool's tests) was deleted with that tool on 2026-11-21.

### Native iKernel host tests

To rerun just the native boot smoke test on Linux, use
`bash runtime/ikernel/test-host.sh --bin ikernel iokit::tests::boot_smoke_loads_native_registry -- --exact --test-threads=1`.
The `ikernel` CI shard runs it in the full native suite for runtime pull requests and pushes to `main`.
This checks registry initialization. A phone boot is still needed to verify the first frame.

On Linux, run the native tests with eight workers to exercise [AWDL and baseband
isolation](../port-handoff/awdl-test-isolation.md). The second command also checks
[fileport startup and table exhaustion](../port-handoff/fileport-limits.md) with a
hard limit of 1,024 descriptors. The limit applies to that command alone.
CI uses `bash runtime/ikernel/test-host.sh -- --test-threads=8` for the first
command to print the limits inherited from the runner.

```sh
cargo test --locked --manifest-path runtime/ikernel/Cargo.toml -- --test-threads=8
prlimit --nofile=1024:1024 -- cargo test --locked --manifest-path runtime/ikernel/Cargo.toml fileport -- --test-threads=8
```
