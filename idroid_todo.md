# Native iKernel port from iDroid

**January 2, 2027 · Synced on `port/idroid-6f3c0a6f` against `main` (`f154627e`) at iDroid `3d85d8fe`.**
All three blockers from the January 1 checkpoint are resolved, `origin/main`
(including `#708` and `#725`) is merged, the iDroid pin is advanced to
[`3d85d8fe`](https://github.com/tiann/iDroid/commit/3d85d8fed41edc7f99511dcf7dd9962d912ae1be),
and the native Rust kernel, Rust GPU host, firmware preparation crate, guest
patcher, and GPU overlays are synced to that pin. **Not booted.** Keep the
installed phone, live GPU session, image and rollback files untouched. No
device, release or merge steps are part of this checkpoint.

## Closed blockers

- [x] **Matched the Rust GPU host to the Reims `54088c08` ABI.**
  Updated [the wire generator](runtime/ikernel-gpuhost/gen/wire_layout.cpp)
  (`RgfxSharedEventNames.hpp`, removed `RGFX_FEATURE_CONSUMED_DOORBELL` /
  `RGFX_QUEUE_CONSUMED_DOORBELL` / `RGFX_CMD_HEAP_OVER_PAGES` /
  `RGFX_CMD_BUFFER_MANAGED_AT_OFFSET` / `RGFX_RESOURCE_ID_CHUNK`, replaced
  `kRgfxKextFeatureSharedEvents` with `kRgfxKextFeatureSharedEventTokens`,
  synced `RvgGraphicsCallbacks` and `RvgGraphicsDeviceConfig`), regenerated
  [wire.rs](runtime/ikernel-gpuhost/src/wire.rs), and updated
  [rvg.rs](runtime/ikernel-gpuhost/src/rvg.rs),
  [rgfx.rs](runtime/ikernel-gpuhost/src/rgfx.rs), and
  [host.rs](runtime/ikernel-gpuhost/src/host.rs) (including
  `memory_map_is_partial = 1` when `ram_size != 0`). Ported `e689ddd8`
  sustained slow-idle ADPF boost suppression to
  [frame_hint.rs](runtime/ikernel-gpuhost/src/frame_hint.rs). Verified with
  `REIMS_VGPU_SRC=... cargo test --locked --manifest-path runtime/ikernel-gpuhost/Cargo.toml --test wire -- --ignored`
  (1/1 pass), full `ikernel-gpuhost` tests (142 lib + 15 bin + 2 metal pass),
  and `cargo clippy --all-targets -- -D warnings`.
- [x] **Built the recorder without touching the upstream checkout.**
  Adapted `build_record` in
  [build_ikernel_gpu.rs](tools/oneios-tool/crates/oneios-tool/src/build_ikernel_gpu.rs)
  via `adapt_record_device_source()` to strip the removed `c.doorbell_pages = 1;`
  assignment on the build copy in `host_cache/record-device.c`, added unit test
  `adapt_record_device_drops_removed_doorbell_pages_assignment`, and ran
  `oneios-tool build ikernel gpu --gpu-parts lib,host,record` (produced
  `libreims_vgpu.so`, `reims-vgpu-compile`, `gpu-host`, and `record-device`).
- [x] **Reconciled the camera control protocol and DNS/audio/installer guest builders.**
  Updated [build_ikernel_guest.rs](tools/oneios-tool/crates/oneios-tool/src/build_ikernel_guest.rs)
  for upstream `9ff6d1fb` while preserving OneiOS v3 lens selection, torch,
  zoom, AF/AE controls, and `d0236c4a` `EINTR` retries; reconciled `e5342d98`
  and `8563a4d1` AAAA / IPv6-only lease handling in
  [userland/ikernel-dns](userland/ikernel-dns/lease.inc); verified `551bfbc1` /
  `f9f2c6fd` audio and `6d5d55f0` installer anchors; updated guest test lists
  and installer headers. Verified with `build_ikernel_guest` (22/22 pass),
  `build_ikernel` CLI tests (55/55 pass after committing the `3d85d8fe`
  gitlink), and `clang -std=c11 -Wall -Wextra -Werror userland/ikernel-camera/raw_test.c -lm`.

## Upstream range

- [x] Confirmed the previous gitlink and `IDROID_COMMIT` at
  [1a7bdada05131e92e64c99215f5cbeb6381c6528](https://github.com/tiann/iDroid/commit/1a7bdada05131e92e64c99215f5cbeb6381c6528).
  Keep the [previous audit](docs/port-handoff/idroid-1a7bdada.md) as history.
- [x] Advanced through the January 1 checkpoint
  [6f3c0a6fb2c441aaaad75e03e4f7aa39dda46127](https://github.com/tiann/iDroid/commit/6f3c0a6fb2c441aaaad75e03e4f7aa39dda46127)
  (497 commits past `1a7bdada`) to the latest `tiann/iDroid` `main` commit
  [3d85d8fed41edc7f99511dcf7dd9962d912ae1be](https://github.com/tiann/iDroid/commit/3d85d8fed41edc7f99511dcf7dd9962d912ae1be)
  (78 additional commits past `6f3c0a6f`, 575 total past `1a7bdada`).
- [x] Audited every kernel, firmware preparation, guest helper, GPU host, and
  GPU manifest commit across `1a7bdada..3d85d8fe`, keeping app-only packaging
  and hosted XNU work separate.

```sh
git ls-remote --symref https://github.com/tiann/iDroid.git HEAD refs/heads/main
git -C external/ikernel-oneios log --reverse --oneline 1a7bdada..3d85d8fe
git -C external/ikernel-oneios log --reverse --name-only --format='%h %s' 1a7bdada..3d85d8fe
```

## Implemented on this branch

| Done | iDroid | OneiOS change and regression coverage |
| --- | --- | --- |
| [x] | `ea1ddcdb` | `0bb33197` checks empty and asymmetric send and receive vectors in `mach_msg2`. |
| [x] | `a14d462b` | `25fa988b` validates Mach context destinations and rejects malformed and complex payloads. |
| [x] | `05713b12` | `528660d4` checks the kernel object kind on Mach task and VM requests. |
| [x] | `01191c22` and task-name support | `9400c2fc` limits PID-based control to self or guest root, restricts name rights to basic info and tests task slot reuse. |
| [x] | `353e1584` | `348369df` reports a pending port-destroyed notification and tests recovery independently of no-senders. |
| [x] | `f9f2c6fd` | `83df320c` handles microphone hot-plug, stale FIFO endpoints and input clocks while preserving gain and stereo PCM. |
| [x] | GPU manifests (`3d85d8fe`) + `#708` rebase | Replayed 213 upstream and 88 separate local patches (including `#708` memory-pressure, wide-region, writeback, and idle-aging overlays rebased onto Reims `54088c08` and Metal2Vulkan `9d1c797c`, plus iDroid's `bundle-name-the-tensors-error-domain-by-its-string.patch`). Updated bundle units, GL cache key, compiler package, blit padding, and recorder adaptation. |
| [x] | `2a548238`, `8f5943ed`, `fe5454d0`, `98d6e2f2` | Ported foreign-space `mach_port_set_attributes`, timer destruction and notification ordering, Mach watches across check-in, and clearing old hooks on exec in `runtime/ikernel/src/**` with regression tests. |
| [x] | `067936d2`, `f1b74b02`, `2478e71b`, `36f0b99c`, `a242786e`, `31348ff7`, `39168d72`, `461f1b23`, `474dcc76`, `c9b2c384`, `d3653392` | Ported CPU ticks/load averages, executable UUID, spawn/credentials/descriptors/fileports/sockets/cancellation/signal/deadlines/SysV IPC/VM fixes; confirmed `0e999f0a`, `0d4f0b1f`, and `9a46060d` already covered. |
| [x] | 30 kernel commits in `6f3c0a6f..3d85d8fe` + Reims `54088c08` shared event tokens | Ported `ca32bf59`..`3d85d8fe` kernel fixes (including positioned write `RWF_NOAPPEND` fallback using portable `set_errno`, DNS/network/IPC/VM/torch/FairPlay/signal/proc/kqueue updates) and IOSurface-token shared event selectors 28/29 in `runtime/ikernel/src/{gpu,iosurface,iokit}.rs`; fixed `torch::tests::recv_request_coalesces_burst_and_applies_off_before_eof` fork-FD flake. |
| [x] | 52 `tools/fwprep/` commits in `1a7bdada..3d85d8fe` + `551bfbc1` | Ported cache flushing (`bd5541f4`), ownership/permissions (`212924b6`, `perms.rs`), audio staging (`551bfbc1`, `audio.rs`), HFS/APFS fixes, copy fallback (`586baafd`), on-demand services (`ef5fc48d`, `929b028c`), camera/ISP/DNS/locale/launchd updates into `tools/oneios-tool/crates/oneios-fwprep`. Confirmed `a022d584` (UDIF LZMA dict cap) is N/A because `oneios-image/src/udif.rs` refuses LZMA chunks. |
| [x] | `9ff6d1fb`, `e5342d98`, `8563a4d1`, `e689ddd8` | Reconciled camera provider v3 controls, DNS AAAA/IPv6-only lease handling, and sustained slow-idle ADPF boost suppression in `ikernel-gpuhost/src/frame_hint.rs`. |

The [five source trees and replay procedure](docs/port-handoff/gpu-patches.md#january-2-sync-at-idroid-3d85d8fe)
and the [Reims](runtime/ikernel-gpuhost/patches/reims-vgpu/README.md) and
[Metal2Vulkan](runtime/ikernel-gpuhost/patches/metal2vulkan-base/README.md)
maps identify retired and narrowed patches. Keep each remaining overlay
separate. Preserve explicit device options, hardware selection, CPU and RAM
policy, thermal return and the One UI return guard.

## Deferred / follow-up items

- [ ] **Asynchronous `ShmRpc` GPU IPC (`2c626225`, `9528080b`).** Deferred to a
  focused follow-up because it changes the guest-to-`ikernel-gpuhost` transport
  framing and surface lifetime contract across both `runtime/ikernel` and
  `runtime/ikernel-gpuhost`; current synchronous `gpulink` + Reims `54088c08`
  token shared events remain cohesive and tested.
- [ ] **Darwin/macOS guest & bundle builds and hardware verification.**
  `--gpu-parts bundle` and signed guest helpers (`--guest-parts ...`) require
  the macOS / xtool iOS SDK build lane (covered by CI `metal-plugin.yml`).
  Segmented encoding, XR capture, and live S24 Ultra boot/return checks
  (`frame:`, `touch:`, `thermal:`) remain **not booted** and unverified on
  device.

## Validation

- [x] **GPU source replay (`3d85d8fe`)**: `oneios-tool build ikernel gpu --gpu-parts sources`
  replayed all 5 repositories cleanly (213 manifest + 88 local = 301 commits;
  tree hashes recorded in [gpu-patches.md](docs/port-handoff/gpu-patches.md#january-2-sync-at-idroid-3d85d8fe)).
- [x] **Rebased GPU overlay unit tests (Linux x86-64)**:
  - `metal2vulkan-runtime`: 3/3 passed (`android_ages_a_single_oversized_idle_allocation`,
    `android_ages_only_excess_idle_bytes_and_rechecks_after_reuse`,
    `pressure_requests_skip_busy_pending_and_stopped_pools`).
  - `reims-vgpu` / `reims-vgpu-c` / `reims-vgpu-vulkan`: 8/8 passed (wide region,
    pressure purge, speculation limit, writeback merge, compute writable slots).
- [x] **Android arm64 GPU & Rust artifacts**:
  - `oneios-tool build ikernel gpu --gpu-parts lib,host,record`: built
    `libreims_vgpu.so`, `reims-vgpu-compile`, `gpu-host`, and `record-device`.
  - `oneios-tool build ikernel rust gpuhost fwprep`: built Android arm64
    `out/ikernel/bin/ikernel`, `out/ikernel/bin/ikernel-gpuhost`,
    `out/ikernel/bin/fwprep`, and host `out/ikernel/host/fwprep`.
- [x] **Rust GPU host (`runtime/ikernel-gpuhost`)**:
  - `REIMS_VGPU_SRC="$PWD/out/ikernel-cache/gpu/src/reims-vgpu" cargo test --locked --manifest-path runtime/ikernel-gpuhost/Cargo.toml --test wire -- --ignored`: 1/1 passed.
  - `cargo test --locked --manifest-path runtime/ikernel-gpuhost/Cargo.toml`: 142 lib + 15 bin + 2 metal passed (1 ignored `wire`).
  - `cargo clippy --locked --manifest-path runtime/ikernel-gpuhost/Cargo.toml --all-targets -- -D warnings`: 0 warnings.
- [x] **Native iKernel (`runtime/ikernel`)**:
  - `RUSTFLAGS=-Dwarnings cargo check --locked --manifest-path runtime/ikernel/Cargo.toml --all-targets`: passed.
  - `runtime/ikernel/test-host.sh`: 1,066 passed, 10 ignored, 1 sandbox-only
    failure (`path::tests::extended_calls_check_the_filesec_and_a_clone_keeps_its_mode`
    calls `unshare(CLONE_FS)`, which returns `EPERM` inside the Linux sandbox);
    `--test check_root`: 6/6 passed; `bsd::` unit tests re-verified 37/37 passed
    after the Android `set_errno` fix; `torch` flake test passed 10/10 runs.
- [x] **Firmware preparation & CLI (`tools/oneios-tool`)**:
  - `cargo test --locked --manifest-path tools/oneios-tool/Cargo.toml -p oneios-fwprep`:
    278 passed, 0 failed, 1 ignored; `cargo clippy --no-deps --locked -p oneios-fwprep --all-targets -- -D warnings`: passed.
  - `cargo test --locked --manifest-path tools/oneios-tool/Cargo.toml -p oneios-tool --bin oneios-tool build_ikernel`:
    55/55 passed (after committing the `3d85d8fe` submodule gitlink; `build_ikernel_guest`: 22/22 passed).
  - `clang -std=c11 -Wall -Wextra -Werror userland/ikernel-camera/raw_test.c -lm`: passed.
- [x] **Formatting & runtime host suite**:
  - `cargo fmt --all --check` passed across `tools/oneios-tool`, `runtime`,
    `runtime/ikernel`, and `runtime/ikernel-gpuhost`.
  - `QEMU=0 runtime/host-tests.sh` passed `return-chord`, `pdn`, `workspace`
    (including `onebridges::audio::aaudio_helper::speaker_handoff::tests::switch_scope_and_hard_return_restore_model`),
    `ikernel-boot`, `lint`, `lint-android`, `port`, `net-script`,
    `return-failsafes`, `display-link-policy`, `links`, and `package` (43/43).
    `thermal-cap` and `gunyah-engine` failed in the unprivileged sandbox on
    untouched `runtime/scripts/` assertions.
- [ ] **Not booted**: on-device S24 Ultra boot, return, `frame:`, `touch:`,
  `thermal:`, and macOS/xtool guest bundle builds remain for CI / authorized
  device testing.
