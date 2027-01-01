# Hosted XNU and the kernel collection

[Build guide](../building.md)

Use `oneios-tool build kernel --profile 24B156 --out cli` for the example profile. This builds and prelinks the collection. The sections below explain the individual build stages.

- [2. The kernel](#2-the-kernel)
- [3. The kernel collection (`kernel.kc`)](#3-the-kernel-collection-kernelkc)

## 2. The kernel

The underlying build script detects the host with `uname -s`. The following example shows its output layout.

```sh
scripts/bg.sh kernel-hosted env HOSTED_OUT=me kernel/build-hosted.sh
# -> out/kernel/current-hosted-me/xnu.macho (the hosted kernel: board series + kernel/patches/oneios-hosted/series),
#    xnu.macho.build.json (its build record) and series.txt
```

- **Linux** (x86_64 or arm64): stock clang plus xnu-linux-toolchain's ld64, mig and iig, set up by the script into
  `out/toolchain` (no root; host shims on the local toolchain PATH). Packages: [kernel/README.md](../../kernel/README.md).
  For Linux iOS user-space builds, the default compiler is the first of `/usr/bin/clang` or `clang` on PATH
  that accepts `-fno-objc-msgsend-selector-stubs` for arm64e iOS. Set `IOS_CLANG` to override it.
- **macOS 27**: Xcode's clang and iphoneos SDK at `/Applications/Xcode.app` (`XCODE_APP=` for another place) and
  Homebrew's `cmake ninja unifdef llvm lld` (installed when missing). The pin is Xcode 27.2 (the Mac build host since 2026-11-12); `ALLOW_XCODE=1` builds
  with another. No container, no Linux toolchain.
- One machine, one builder (the Mac of 2026-11-12): the default tree is then yours too. The command used there:
  `scripts/bg.sh kernel-hosted env HOSTED_OUT=lead ALLOW_XCODE=1 XNU_FILESET_REFERENCE=1 kernel/build-hosted.sh`
  (`HOSTED_OUT=lead` is the default tree, `out/kernel/current-hosted/`). On an M4 (10 cores, Xcode 27.2): 270 s from an
  empty tree with UniXNU's source cache (`out/kernel-hosted/unixnu/feeds`) present, the RELEASE reference included;
  the first run also fetches that cache (about 170 MB from GitHub: 14 min on the link of 2026-11-12). An incremental
  rebuild: 30-100 s.
- On the Linux PC (x86_64, 4 CPUs, clang 23.1.4, 2026-11-12):
  `scripts/bg.sh k env HOSTED_OUT=pc XNU_FILESET_REFERENCE=1 kernel/build-hosted.sh` took 683 s from an empty tree,
  the toolchain's first setup (`out/toolchain`), UniXNU's source cache and the RELEASE reference included. The log shows
  one `ld: symbol(s) not found` early on: that is the "bootstrap pass for the compile records" (XNU linked before the
  board's archives exist), and the build goes on. The prelink of a Linux-built kernel needs the pair list's
  toolchain entries ([kernel/prelink/README.md](../../kernel/prelink/README.md), "A Linux-built kernel against the list").

- The kernel is built from the checkout whose `kernel/build-hosted.sh` you run: its `drivers/` and
  `kernel/patches/oneios-hosted/*` (the script exports `ONEIOS_REPO`). Before 2026-11-11 the archive scripts
  found the repository from the build directory's resolved path, so a worktree whose `out/` is a link into
  another checkout built **that** checkout's sources (the first testing image's kernel had the shared checkout's
  older `drivers/`: `oneios_drivers_start` without the HID start, no touch). A quick check of a built kernel:
  `llvm-objdump -d --disassemble-symbols=_oneios_drivers_start xnu.macho | grep oneios_hid_input_start`.
- `HOSTED_OUT=<name>` gives you your own tree and output; without it the build uses the default tree
  (`out/kernel-hosted`, `out/kernel/current-hosted/`), which belongs to the lead.
- The build compiles UniXNU's sources from `external/` (`scripts/setup/get-references.sh`): among them
  `NativeHidInput` at 24f1f3f for the touch screen and buttons; a checkout from before 2026-11-11 is older and the
  build says so (remove `external/NativeHidInput` and fetch again).
- Incremental work on one patch: `kernel/hosted-dev.sh` (see [kernel/patches/oneios-hosted/README.md](../../kernel/patches/oneios-hosted/README.md)).
- The reference for the prelink (optional, worth thousands of paired functions; rebuild only when the source
  changes): `XNU_FILESET_REFERENCE=1` in the build's command. It lands next to the kernel as
  `out/kernel/current-hosted-me/reference.macho` (see [kernel/prelink/README.md](../../kernel/prelink/README.md)).
- The build also makes the hosted board's archives from `kernel/patches/oneios-hosted/`, each by `oneios-tool kernel gen NAME`
  (section 10; the script builds the tool first when it is missing or stale, so the kernel build needs Rust): the disks (`storage`), the
  virtio GPU (`gpu`), software AES (`aes`), the speaker and microphone (`audio`: UniXNU-droidvm's virtio-snd and
  IOAudio2Devices from `external/UniXNU-droidvm`), the video encoder (`codec`: UniXNU-droidvm's virtio-media transport
  and VideoToolbox paravirtualization driver, from the same checkout) and the display (`display`: needs `external/NativeMobileDisplay` and
  `external/UniXNU-droidvm` from `scripts/setup/get-references.sh`; its input for another kernelcache is remade with
  `oneios-tool kernel port-legacy-display`).
- The VM kernel (non-hosted, native-EL1 virtio XNU, `oneios_defconfig` without `CONFIG_XNU_HOSTED=y`, not used by
  `xnuhost`): `scripts/bg.sh kernel kernel/build-linux.sh` (or `kernel/build-macos.sh` on a Mac), or the isolated
  native VM wrapper for unlocked `/dev/kvm` (primary) and `/dev/gunyah` (Snapdragon workaround) hosts:

  ```sh
  kernel/build-native-vm.sh --check                         # dry-run preflight (host tools, defconfig, Gunyah compat)
  scripts/bg.sh kernel-native-vm kernel/build-native-vm.sh  # -> out/kernel-native-vm/current/xnu.macho (isolated from out/kernel and out/kernel-hosted*)
  ```

  `kernel/build-native-vm.sh` never touches `kernel/build-hosted.sh` or `oneios_hosted_defconfig` (**host-tested only —
  not yet booted on a phone**; see [gunyah.md](../gunyah.md) and [kernel/README.md](../../kernel/README.md)).

- The build record (since 2026-11-21): the last step, `oneios-tool kernel build-record finish --kernel
  out/kernel/current-hosted-me/xnu.macho --post-link ...`, writes `xnu.macho.build.json` and `series.txt` next to the
  kernel, for the file as the build leaves it (after `kernel hosted-fixup` and the seal). It prints the build id, the
  SHA-256, the patches, how many of the source corecrypto archive's symbols the kernel holds and whether the kernel
  may be released. `kernel/publish.sh --hosted me` packs that folder (section 8, [releases.md](../releases.md)).

The default kernel links Apple's `corecrypto` (UniXNU's source, corecrypto-2023) under its Internal Use License: it is
built locally and never released (its record says `"releasable": false`).

`ONEIOS_CRYPTO=original` builds a kernel without it (default `source`); **this is the kernel a release carries**:

```sh
scripts/bg.sh kernel-release env HOSTED_OUT=release ONEIOS_CRYPTO=original kernel/build-hosted.sh
scripts/bg.sh prelink-release env KERNEL=out/kernel/current-hosted-release/xnu.macho OUT=out/kernel/24B156-release kernel/prelink/build.sh
kernel/publish.sh --hosted release      # the archive for a release and its line for kernel/release-kernel.txt
```

iOS 27.2.1 (24B156) has its own kernel (the board archives bind each build's original classes: kernel/prelink/README.md
"Another build"). `ONEIOS_OS_PROFILE` picks the OS profile (default `ios-27.2.1-24B156` since 2026-12-04: the build
the S24 Ultra boots; `ios-27.0.1-24A446` for iOS 27.0.1), `BUILD` the prelink's kernelcache and records (default
`24B156`). The native VM kernel's default (`kernel/lib/stage.sh`, with the committed `kernel/device/board.toml`) stays
`ios-27.0.1-24A446`.

```sh
scripts/bg.sh k272 env HOSTED_OUT=ios272 ONEIOS_OS_PROFILE=ios-27.2.1-24B156 ONEIOS_CRYPTO=original kernel/build-hosted.sh
scripts/bg.sh p272 env BUILD=24B156 KERNEL=out/kernel/current-hosted-ios272/xnu.macho OUT=out/kernel/24B156-ios272 kernel/prelink/build.sh
```

The kernel then uses the kernel collection's own `com.apple.kec.corecrypto` (which the source-mode bootstrap already
starts early) and has no source fallback (`kernel/patches/oneios-hosted/optional/original-corecrypto-only.patch`,
added to this build's series only). Nothing is sealed (`kernel/patches/unixnu/0003-skip-source-seal.patch`), and the
build fails if a global symbol of the source corecrypto archive is in the kernel, or if its build record is not
`"releasable": true`. Ported from the A56 fork (docs/a56.md), where it booted iOS 16.5 to the lock screen on the
Galaxy A56. On this tree (2026-11-21, Linux PC, 20 cores): built in 336 s, prelinked (audit and stubs-check pass)
and PC-booted ([kernel/prelink/README.md](../../kernel/prelink/README.md), "Original corecrypto"); not yet booted on the
S24 Ultra. The owner decided on 2026-11-21 that such a kernel is the one to release (`kernel/README.md` "Releases and
licences").

## 3. The kernel collection (`kernel.kc`)

```sh
scripts/bg.sh prelink env KERNEL=out/kernel/current-hosted-me/xnu.macho REFERENCE=out/kernel/current-hosted-me/reference.macho kernel/prelink/build.sh
# -> out/kernel/24B156/kernel.kc, kernel.kc.hashes, kernel.kc.build.json, kernel.kc.prelink.json,
#    kernel.kc.binds.json
```

Linux and macOS. The steps are `oneios-tool prelink` (section 10); the script builds the binary when it is missing or
older than its sources, so Rust is a prerequisite (section 0). No `python3` or `llvm-nm` is needed; LLVM's `llvm-mc`
only with `X18=1` (on a Mac Homebrew's keg-only `llvm`, which the script puts on `PATH`). The default input is `out/kernel-inputs/24B156/kernelcache.macho` (section 1:
`scripts/image/kernel-inputs.sh`). It also writes `kernel.kc.hashes` (the 1 MiB chunk list of
[image-format.md](../image-format.md)). Historical 24A446 measurement on the M4: 46 s cold, 19 s with the pairing reused; 94,109,696 bytes, 92
original functions on the stub and 9 data unpaired (with the reference).

**The build fails** when the audit step (`oneios-tool prelink audit`) finds a kext import that is not bound as
`kernel/prelink/pairs-24B156.json` says, or that is on the stub without a reason in `kernel/prelink/stubs-24B156.json`
(it prints each one). A kernel that renames or drops a listed function, or a new root kext, needs its pairs reviewed
into those lists first (kernel/prelink/README.md, "Known-good pairs").

A new kernel needs a new `kernel.kc`: every native address in it is that kernel's. The records list each kext left out
and why, and the original functions still on the panic stub. Details: [kernel/prelink/README.md](../../kernel/prelink/README.md).
