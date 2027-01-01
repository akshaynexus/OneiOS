# Native iKernel port from iDroid

**January 1, 2027 · Draft on `port/idroid-6f3c0a6f` against `main`.** Start with
the three blockers below. Keep this checklist in the branch and record which
test closes each item. The new source pin supplies build inputs. Native Rust
parity is still in progress. **Not booted.** Keep the installed phone, live GPU
session, image and rollback files untouched. No device, release or merge steps
are part of this checkpoint.

## Resume here

- [ ] **Match the Rust GPU host to the new Reims ABI before running the pair.**
  [The wire generator](runtime/ikernel-gpuhost/gen/wire_layout.cpp) includes
  the removed `RgfxSharedEventPorts.hpp`. Compare the new submit gate, event
  handling and wire layouts against the [Rust bindings](runtime/ikernel-gpuhost/src/rvg.rs)
  and iDroid GPU host. `RvgGraphicsDeviceConfig` lost `doorbell_pages` and gained
  `loads_snapshot`, `guest_cpu_emulated` and `memory_map_is_partial`. Check all
  offsets, initialization and ownership. Keep header comparison enabled.
- [ ] **Build the recorder.** The pinned `gpu/record/record-device.c:52`
  assigns the removed `c.doorbell_pages`. Adapt the build copy in
  [oneios-tool](tools/oneios-tool/crates/oneios-tool/src/build_ikernel_gpu.rs),
  test the adaptation and rerun `--gpu-parts lib,host,record`. Leave the
  upstream checkout clean.
- [ ] **Reconcile the camera control protocol.** Upstream `9ff6d1fb` changed
  the `set() controls and TorchLevel` anchor. The [guest patcher](tools/oneios-tool/crates/oneios-tool/src/build_ikernel_guest.rs)
  fails its multilens test. Preserve OneiOS v3 lens selection, torch, zoom
  and control messages. Check ISP metadata (`b9053ea4`), failed starts
  (`cf78b0ff`), queue draining (`d8e1ef47`) and the shared encoder deadline
  and header (`cd7bce34`). Run the camera tests and build the signed guest.

Use the [checkout CLI and native prerequisites](docs/build/ikernel.md).
Run each check separately so a failure is visible. The last three commands
reproduce the affected checks at this checkpoint.

```sh
oneios-tool build ikernel gpu --gpu-parts sources
REIMS_VGPU_SRC="$PWD/out/ikernel-cache/gpu/src/reims-vgpu" \
  cargo test --locked --manifest-path runtime/ikernel-gpuhost/Cargo.toml --test wire -- --ignored
oneios-tool build ikernel gpu --gpu-parts lib,host,record
cargo test --locked --manifest-path tools/oneios-tool/Cargo.toml -p oneios-tool --bin oneios-tool build_ikernel
```

## Upstream range

- [x] Confirmed the previous gitlink and `IDROID_COMMIT` at
  [1a7bdada05131e92e64c99215f5cbeb6381c6528](https://github.com/tiann/iDroid/commit/1a7bdada05131e92e64c99215f5cbeb6381c6528).
  Keep the [previous audit](docs/port-handoff/idroid-1a7bdada.md) as history.
- [x] Verified the default branch of `tiann/iDroid` and advanced both pins to
  [6f3c0a6fb2c441aaaad75e03e4f7aa39dda46127](https://github.com/tiann/iDroid/commit/6f3c0a6fb2c441aaaad75e03e4f7aa39dda46127).
  Surveyed subjects and paths across [497 intervening commits](https://github.com/tiann/iDroid/compare/1a7bdada05131e92e64c99215f5cbeb6381c6528...6f3c0a6fb2c441aaaad75e03e4f7aa39dda46127).
  Path counts overlap, including 180 kernel and 42 firmware changes.
- [x] Rechecked `HEAD` and `refs/heads/main` at 08:53 UTC on January 1.
  [bf683c6f58ce4b7fe62a65829abcb2a648db1f7b](https://github.com/tiann/iDroid/commit/bf683c6f58ce4b7fe62a65829abcb2a648db1f7b)
  only updates `KNOWN-ISSUES.md`. Keep the tested code pin.
- [ ] Refresh upstream before extending the range. Review outstanding diffs
  individually and record the Rust equivalent, superseding change or reason
  for exclusion. Keep app-only packaging and hosted XNU work separate.

```sh
git ls-remote --symref https://github.com/tiann/iDroid.git HEAD refs/heads/main
git -C external/ikernel-oneios log --reverse --oneline 1a7bdada..6f3c0a6f
git -C external/ikernel-oneios log --reverse --name-only --format='%h %s' 1a7bdada..6f3c0a6f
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
| [x] | GPU manifests | Replayed 212 upstream and 80 separate local patches. Updated bundle units, GL cache key, compiler package and blit padding. Explicit replay includes PanVK without changing the selected driver. |

The [five source trees and replay procedure](docs/port-handoff/gpu-patches.md#january-1-checkpoint-at-idroid-6f3c0a6f)
and the [Reims](runtime/ikernel-gpuhost/patches/reims-vgpu/README.md) and
[Metal2Vulkan](runtime/ikernel-gpuhost/patches/metal2vulkan-base/README.md)
maps identify retired and narrowed patches. Keep each remaining overlay
separate. Preserve explicit device options, hardware selection, CPU and RAM
policy, thermal return and the One UI return guard.

## Remaining port review

- [ ] Test foreign-space `mach_port_set_attributes` (`2a548238`) with equal
  names in different tasks and stale task slots. Check timer destruction and
  notification order (`8f5943ed`), Mach watches across check-in (`fe5454d0`)
  and clearing old hooks on exec (`98d6e2f2`).
- [ ] Compare CPU ticks and load averages (`067936d2`). Confirm existing
  calendar clock (`0e999f0a`) and executable UUID (`f1b74b02`) coverage
  before adding code. Review spawn, credentials, descriptors, fileports,
  sockets, cancellation, signal delivery, deadlines, SysV IPC and VM changes.
- [ ] Audit asynchronous GPU IPC and surface lifetime (`2c626225`, `9528080b`),
  sensor paths and guest helpers. Preserve local display, queue and return
  behavior. Check segmented encoding and XR capture on a supported host.
- [ ] Compare Rust firmware preparation with cache flushing (`bd5541f4`),
  ownership (`212924b6`), HFS names (`1a4ad816`, `77cfb5e7`), copy fallback
  (`586baafd`), sparse bands (`543aed88`), dictionary limits (`a022d584`)
  and on-demand services (`ef5fc48d`, `929b028c`). Use synthetic fixtures.

## Validation

- [x] Native [host tests](runtime/ikernel/test-host.sh) passed 1,047 tests
  with 10 ignored, plus six boot-file checks. No phone or emulator was used.
- [x] A second clean replay reproduced all manifest and final trees and
  commit counts. Four patches needed fresh context to work without old blobs.
  All 14 GPU builder tests passed. Six translation tests and 22 selected
  Vulkan tests passed on Linux with llvmpipe, including ordered and dynamic
  feedback, buffer reads and render constants.
- [x] Built the Android arm64 C++ reference, Reims library, compiler and
  C++ GPU host. Built signed guest audio and the arm64e graphics bundle.
- [ ] Close the three blockers above. The filtered CLI run passed 52 tests
  and failed one camera test. The recorder and wire comparison also failed.
- [ ] Run the full Rust GPU host, firmware and CLI suites, then
  `QEMU=0 runtime/host-tests.sh`. Build `oneios-tool build ikernel rust gpuhost fwprep`
  and the matching guest and GPU set. Verify each artifact and repeat the
  [source replay](docs/port-handoff/gpu-patches.md#replay-and-verify) after
  patch changes. Hardware behavior and macOS builds remain unverified.
