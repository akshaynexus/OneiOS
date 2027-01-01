# Build flags and outputs

[Build guide](../building.md)

These examples are independent. Start with the smallest component that covers your change.

## Build from one CLI

Git keeps shell scripts, compiler wrappers, patch series and Dockerfiles at LF even
when a shared checkout has `core.autocrlf=true`. The edk2 virtio patch keeps the
original CRLF context required by its target. Leave its line endings intact.

Build the CLI from the repository root. Choose a component before starting a full build.

```sh
cargo build --release --manifest-path tools/oneios-tool/Cargo.toml
T=tools/oneios-tool/target/release/oneios-tool
$T build --help
```

For a complete 24B156 build including the image, run `$T build all --profile 24B156`.

`build all` fetches once, runs the kernel, guest, and core-helper lanes concurrently with the full available CPU
allowance, packages the Android runtime once, then builds and packs the image. It reuses verified artifacts and
existing build caches. Camera, sapd, FairPlay, helpers, and `UniXNU/NativeMetal` (`NativeAdrenoMetalV2`) are on by
default; test suites stay skipped.
The package version defaults to the local-only `0.0.0-dev`. Choose individual examples below. Brackets indicate optional flags and a vertical bar separates alternatives.

```sh
$T build kernel --profile 24B156 --out cli
$T build runtime out/stage-24B156
$T build guest all --build 24B156
$T build guest nativemetal test                      # UniXNU/NativeMetal Rust workspace + xnuhost VirtGpuChannel tests
$T build guest compat [--out DIR]                     # 4 signed compatibility dylibs, incl. the FairPlay companion (default: out/compat)
$T build guest anisette [--out FILE]                 # on-device Anisette/ADI provider oneios-anisetted + fpdec (default: out/anisette/oneios-anisetted)
$T build guest fairplayd [--out FILE]                # on-device offline FairPlay IPA decrypt daemon oneios-fairplayd (:6968, userland/fairplay) (default: out/fairplayd/oneios-fairplayd)
$T build guest sapd --flavor macos|android           # sapd signer + assets (default: macos with AOSKit NAC; android for arm64-v8a fp-engines)
$T build helpers core
$T build ikernel                                   # native runtime binaries (rust + gpuhost)
$T build all --profile 24B156 --with-ikernel        # also build the native stack and paired TCP benchmark
$T build package 0.0.0-dev
$T build image --help
$T build all --no-fetch --no-package --no-pack        # standalone runtime instead of a package; no image archive
$T build all --no-camera --no-sapd --no-fairplay --no-anisette  # explicitly omit those default components
$T build guest all --no-compat                        # explicitly omit the 4 compatibility dylibs from build guest all
$T build guest metal --metal-rt                      # fallback: metal2vulkan-rt + Turnip
$T build guest metal --no-metal-rt                   # legacy 624bab3 bridge (missing some current frontend ABI exports)
```

Run the runtime host suite explicitly with `$T build runtime --test`. The kernel command prints the path to pass as
`--kernel-kc`. The guest command produces the Metal bundle, camera plugin, and the 4 signed compatibility dylibs
(`liboneios-appleid.dylib`, `liboneios-activation.dylib`, `liboneios-location.dylib`, and the FairPlay companion
`liboneios-fairplay.dylib` from `tools/sapd/fairplay_serve.c`, reusing the sapd build when sapd is enabled), and packs
them into the combined boot addon (`kernel.kc.gpuaddon` + `.cdhashes`). `build compat` compiles and signs all four;
a hand-made addon may still omit the FairPlay companion, but a normal release must carry all four — the release gate
(`oneios-tool ios check-release-addons`; [`docs/releases.md`](../releases.md)) recomputes each one's CDHash from the
addon's bytes.

The CLI prints build phases, completed work, speed, and the estimated time left for phases with a measurable
total. Interactive `build all` defaults to `--progress bars`: one live bar per lane with phase, amount, speed,
ETA, and elapsed time. `--progress text` selects plain lines, `--progress json` emits the same updates as JSON
records prefixed with `@@BUILD_PROGRESS ` for the GUI and other clients, and `--progress off` hides progress
while retaining tool output and errors. Non-terminal and agent (`T3CODE_THREAD_ID`) sessions avoid ANSI cursor
redraws, report stages and ETA to AK Code (`T3CODE_PROGRESS_URL` / `AKCODE_PROGRESS_URL`) or OSC 9;4 terminals,
and emit throttled `[oneios progress]` milestone lines on `stderr` (disabled by `--quiet`, `--json`,
`--progress off`, `--progress json`, or `AKCODE_PROGRESS=0`).
`scripts/bg.sh NAME "$T" build …` saves the output to `logs/NAME.log` for `tail -f`.

Kernel and Android compilation use the CPUs available to the process. Android shares its job budget between
the static and dynamic builds. Camera sources compile independently before linking. IPSW fetch uses parallel
HTTP range requests, up to the available job budget per member. Decryption uses the CPU budget, one image at a time, so the key
cache and input records have one writer.

For a 24B156 image using local IPSW inputs:

```sh
$T build image profiles/ios-27.2.1-iPhone18,2.toml \
  --indir inputs/24B156 --no-fetch --out out/image/24B156-cli --repo . \
  --kernel-kc out/kernel/24B156-cli/kernel.kc \
  --metal-plugin out/guest-24B156/NativeAdrenoMetal.bundle \
  --camera-plugin out/guest-24B156/camera/H9ISP.mediacapture \
  --patch-fairplay inputs/corefp --patch-sapd out/sapd
```

Camera, FairPlay, and sapd are included by default; use `--no-camera`, `--no-fairplay`, or `--no-sapd` to leave
one out. The FairPlay bridge must be compiled into the supplied kernel and is enabled by default in this branch
(`oneios-fairplay=0` disables it). The sapd kit is included by default in the new Data seed. It leaves the stock
OS launchd cache intact and does not migrate an existing Data store.
