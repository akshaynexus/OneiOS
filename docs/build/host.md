# Host dependencies and build caches

[Build guide](../building.md) · [Kernel setup](../../kernel/README.md) · [Guest toolchain](guest.md)

## 0. Prerequisites

Start with Git, curl, patch, zstd and a recent C compiler. For the CLI use Rust 1.95 or newer.
Install only the extra tools required by the selected build.

| Component | Requirements |
| --- | --- |
| Android runtime | Android NDK 28.2.13676358, SDK build-tools with `d8`, JDK with `javac` and the Rust targets below |
| Hosted kernel on Linux | Clang, libdispatch, BlocksRuntime, CMake, make, flex, bison, autoconf, automake and pkg-config. The kernel scripts set up ld64. |
| Image preparation | Read-only apfs-fuse on Linux or `hdiutil` on macOS |
| iOS guest | Xcode 27 with the iOS platform on macOS, or xtool with a compatible Xcode archive on Linux |
| Guest Metal | Rust 1.98 with `rust-src`, Meson, Ninja, glslang, glslc, spirv-val, bison, flex and LLVM tools including `llvm-as`, `llvm-objcopy` and `llvm-ar` |
| Runtime checks on macOS | Apple's `container` tool with the service running |
| Optional host checks | mksh and dash for shell tests. QEMU user mode for [requested emulated boots](qemu.md) on non-ARM64 hosts. |
| Persistent jobs and releases | tmux for `scripts/bg.sh` and GitHub CLI for release work |

Pinned upstream kernel and graphics projects may need Python 3, PyYAML and Mako internally.
OneiOS build orchestration stays in Rust.

### Prepare the Android runtime toolchain

```sh
rustup target add aarch64-linux-android aarch64-unknown-none
rustup component add rustfmt clippy
```

Use `NDK` or `ANDROID_NDK_HOME` for a custom NDK location. The conventional SDK roots are
`$HOME/Android/Sdk` on Linux and `$HOME/Library/Android/sdk` on macOS. The build looks
for `ndk/28.2.13676358` and `build-tools/*/d8` under the SDK.

### Check sources and free space

Run `scripts/setup/get-references.sh -l` to inspect the [reference checkouts](../references.md).
`scripts/setup/get-references.sh` fetches the main set into ignored `external/`.
`kernel/fetch.sh` fetches kernel sources at the revisions in `kernel/pins.sh`.

Preview cleanup with `./clean.sh`. It lists the paths and sizes without removing anything.
Choose `build`, `kernel`, `tests`, `release` or `logs` to limit the preview. The `all` category
excludes `images` and `worktrees`. Removing files requires `--yes`.

Keep active jobs, rollback files and uncommitted work. Use `./clean.sh worktrees` to inspect
worktrees before cleanup. Eligible worktrees must be inactive for two days with clean tracked
files and recoverable commits on the remote. The script archives untracked files under
`out/worktree-archive-DATE/` before removal.
