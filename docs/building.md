# Building and testing OneiOS

Use the smallest build that produces the artifact you need. Building does not install it.
If you only need to start an [existing installation](#6-on-the-phone), skip the build.

## 0. Prerequisites

- Use Linux x86_64 for the full build. Apple Silicon macOS supports runtime builds and
  host tests in an ARM64 Linux container.
- Install Rust 1.95 or newer for the CLI and a C compiler. For Android runtime work,
  install NDK 28.2 and the `aarch64-linux-android` and `aarch64-unknown-none` Rust targets.
- Check [dependencies by component](build/host.md) before fetching large inputs. Check
  free space on the target volume. Keep Apple inputs and derivatives in ignored
  `inputs/` and `out/` directories. Never commit or publish them.

## Build from one CLI

From the repository root, build the host tool and inspect its available targets.

```sh
cargo build --locked --release --manifest-path tools/oneios-tool/Cargo.toml -p oneios-tool
T=tools/oneios-tool/target/release/oneios-tool
"$T" build --help
```

If you configured another Cargo target directory, adjust `T`. The examples below
use profile `24B156`. Match the profile to the installed build before staging.

| Desired output | Run one command |
| --- | --- |
| Hosted XNU and matching kernel collection | `"$T" build kernel --profile 24B156 --out cli` |
| Android runtime in a local staging directory | `"$T" build runtime out/stage-24B156` |
| Native iKernel and GPU host | `"$T" build ikernel` |
| Guest components | `"$T" build guest all --build 24B156` |
| Local development package | `"$T" build package 0.0.0-dev` |
| Complete build including a new image | `"$T" build all --profile 24B156` |

Use [build options](build/options.md) for custom components, cache reuse, local inputs
and progress. Builds check their outputs. Run tests separately.

## 1. The iOS 27 image set

[Prepare a new image](build/image.md) when the task requires one. A kernel patch,
runtime update or settings change normally reuses the installed image.

## 2. The kernel

Use [the hosted kernel guide](build/kernel.md) for platform toolchains, pinned sources
and outputs. Native iKernel has a [different build](build/ikernel.md).

## 3. The kernel collection (`kernel.kc`)

The hosted kernel build prints the collection path. Keep `kernel.kc` and
`kernel.kc.hashes` together. See [prelink outputs](build/kernel.md#3-the-kernel-collection-kernelkc)
and the [prelink guide](../kernel/prelink/README.md).

## 4. The runtime (xnuhost, helpers, phone tools)

Run `"$T" build runtime --test` for the host suite. See [runtime checks](build/runtime.md),
[linkage and macOS testing](build/runtime-tests.md) and the [Rust crate map](../runtime/RUST.md).

### Native iKernel host tests

Use the [native smoke test](build/runtime.md#native-ikernel-host-tests) to check registry
initialization. The first frame still requires device evidence.

### Native runtime (`build ikernel` and `phone ikernel`)

Choose [native build targets](build/ikernel.md) for a new binary or a guest component.
Use the [stopped-root update guide](build/v54.md#update-a-stopped-native-v54-root) to stage a change.

## 5. Booting on the PC (qemu-aarch64)

[QEMU boot tests](build/qemu.md) are optional. Agents run them only on explicit request.

## 6. On the phone

Select the authorized device. From One UI, inspect the installed runtime and check
its current selection without switching.

```sh
adb devices -l
"$T" phone status
"$T" phone sums
"$T" phone preflight
```

Stop writes if the target, profile or hashes disagree. Preserve the rollback files.
Use the [component update table](../CLAUDE.md#existing-phone-installations) before staging.
A failed check does not authorize a restore, flash or factory reset.

For a requested boot, run `"$T" phone switch` after preflight passes. Verify the first frame
and behavior under test in `"$T" phone log --follow`. Use `"$T" phone return` to return to
One UI and verify recovery. For [settings](switches.md), [session checks](build/session.md)
or [hardware reports](build/hardware.md), choose just the relevant procedure.

### Restart native iOS while One UI stays stopped

[Restart a running guest or try a temporary executable](build/phone.md#restart-native-ios-while-one-ui-stays-stopped).
Session mounts disappear on return.

### First iKernel switch on iPhone18,2 24B156

[First-time setup](build/phone.md#first-ikernel-switch-on-iphone182-24b156) applies to a new native root.

#### Android boot after iKernel installation

[Check labels and Android startup](build/phone.md#android-boot-after-ikernel-installation).

#### Native iOS storage

[Inspect and adjust guest capacity](build/phone.md#native-ios-storage).

### Stage a native 27.3 upgrade

[Stage a separate firmware upgrade](build/v54.md#stage-a-native-273-upgrade) only when requested.

### Update a stopped native V54 root

[Update the selected files and retain rollback data](build/v54.md#update-a-stopped-native-v54-root).

### Updating native V54 camera support

[Match camera binaries to the guest and host](build/v54.md#updating-native-v54-camera-support).

### Native phone validation

[Check a live session](build/diagnostics.md#native-phone-validation) and collect evidence for the target phone.

### Native companion icon

[Verify the icon and companion installation](build/diagnostics.md#native-companion-icon).

### OneInstaller and SSH on the running guest

[Use guest management tools](build/session.md#oneinstaller-and-ssh-on-the-running-guest).

### System apps after an iOS upgrade

[Check app registration](build/session.md#system-apps-after-an-ios-upgrade) before considering recovery.

## 7. The OneOS fork app

### Install the OneiOS Android manager

[Install the manager or build the app submodule](build/app.md#install-the-oneios-android-manager).

## 8. Releases

Run host tests before packaging. For an unpublished build use
`"$T" release VERSION --skip-tests --build-only`. See [packaging and publication](build/release.md).

### Public release notes

Preview the [main and kit notes](build/release.md#public-release-notes) separately with
`"$T" release-notes VERSION` and `"$T" release-notes VERSION --kit`. Replace `VERSION`
with the release number. Include APK fields when applicable.

## 9. iOS user-space code (executables, dylibs, bundles): Xcode on macOS, a cross toolchain on Linux

[Prepare the guest toolchain and plug-ins](build/guest.md).

## 10. Rust tools (`oneios-tool`)

See the [CLI reference](../tools/oneios-tool/README.md) for syntax and
[tool integration](build/tools.md) for device and build examples.

## 11. Desktop GUI (`tools/oneios-gui`)

[Run OneiOS Studio](build/gui.md) with the same CLI and cache as the command line.
