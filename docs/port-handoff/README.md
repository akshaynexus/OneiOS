# iKernel port records

Use the table to find the subsystem and its evidence. The entries describe the original
[port](https://github.com/akshaynexus/OneiOS/pull/275) and subsequent updates. Check the
[active runtime](../native-runtime.md) before relying on a dated result.

[Port conventions](AGENT-BRIEF.md) · [Upstream audit](idroid-1a7bdada.md) · [Earlier ledger](idroid-40914818.md) · [GPU patch replay](gpu-patches.md)

Follow the [current project rules](../../CLAUDE.md) for branches, commits and validation.
Record what changed, remaining work, failing checks and the exact test commands.

## Parts

| Part | Paths owned | Handoff note | State |
|---|---|---|---|
| Base: shared contract, trap entry, small core files (`main`, `build.rs`, `entry.S`, `global`, `sys`, `lock`, `log`, `path`, `macho`, `commpage`, `identity`, `isa_compat`) | `runtime/ikernel/` contract files (AGENT-BRIEF.md) | `base.md` | Done (`3bf37771`) |
| Driver bridge: `xnuhost --mode ikernel`, full resources, realtime, zero-copy scanout, GPU `--driver` | `runtime/xnuhost/src/ikernel_host/`, `display.rs`, `docs/booter.md`, `docs/architecture.md`, `docs/native-runtime.md`, `oneos/interface.md` | `bridge.md` | Done (host-tested) |
| Build and phone tooling | `tools/oneios-tool/` (not `crates/oneios-fwprep`), `docs/building.md`, `docs/references.md`, `.gitmodules`, `external/ikernel-oneios` (`3bf37771`) | `tooling.md` | Done (host-tested) |
| GPU host port (`gpu/host`) + zero-copy presentation | `runtime/ikernel-gpuhost/` | `gpuhost.md` | Ported at `3bf37771`, [GPU update and S24 Ultra test](gpu-patches.md#s24-ultra-validation) at `c5efe1f5` |
| fwprep port (Go -> Rust) | `tools/oneios-tool/crates/oneios-fwprep/` | `fwprep.md` | Done (`3bf37771`) |
| G1 BSD core | `bsd.rs`, `bsd_lock.rs`, `bsd_fd.rs`, `bsd_sysctl.rs`, `bsd_proc.rs`, `bsd_misc.rs` | `g1.md` | Done (`3bf37771`) |
| G2 BSD fs/net | `bsd_fs.rs`, `bsd_net.rs`, `bsd_if.rs` | `g2.md` | Done (`3bf37771`) |
| G3 Mach IPC | `ipc.rs`, `mach.rs`, `mig.rs` | `g3.md` | Done (`3bf37771`) |
| G4 memory/process | `memobj.rs`, `shm.rs`, `proc.rs`, `vm.rs` | `g4.md` | Done (`3bf37771`) |
| G5 events/threads/host link | `kevent.rs`, `threads.rs`, `hostlink.rs` | `g5.md` | Done (`3bf37771`) |
| G6 IOKit/graphics/devices | `iokit.rs`, `iosurface.rs`, `gpu.rs`, `battery.rs`, `torch.rs` | `g6.md` | Done (`3bf37771`) |
| G7 image/traps/signals | `loader.rs`, `darwin.rs`, `trap.rs`, `signals.rs`, `codesign.rs` | `g7.md` | Done (`3bf37771`) |

G1-G7 paths are under `runtime/ikernel/src/`. Not ported to Rust on purpose: reims-vgpu, metal2vulkan, Mesa (pinned
source plus iDroid's pinned GPU series, built by oneios-tool); iDroid's Android app (replaced by the xnuhost bridge);
iDroid's iOS-side helpers in `guest/` (run inside iOS, built as they are).

## Proof

Nothing here is booted yet. The phone proof is `oneios-tool phone ikernel diff` (the C++ reference and the Rust port
give the same log on the same program), then a launchd boot, then SpringBoard at 1440x3120 @120 Hz with confirmed KMS
flips, then the matched A/B against hosted XNU.

## Who runs what (2026-12-13)

Antigravity's Claude-model quota ran out minutes after ten agents started (5-hour limit). The parts were restarted:

- Claude Opus 5.5 medium: base, bridge, G3, G4, G5, G6 (gpu, iosurface, iokit), G7, GPU host.
- Codex GPT-6.2 Sol medium, one or two files each: `bsd.rs`; `bsd_sysctl.rs` + `bsd_misc.rs`; `bsd_fs.rs`; `bsd_net.rs`;
  `bsd_if.rs`; `commpage.rs` + `identity.rs`; `isa_compat.rs` (done, 0ef35b8a); `battery.rs` + `torch.rs`; oneios-tool
  compile fix and `build ikernel`; fwprep in four slices (A aea + small files and `lib.rs`, B cache + registry, C macos,
  D launchd + image + install + data + camera).
- Codex GPT-6.2 Astra low: `guest.md` (done), `coverage.md` (done: 85 of 898 C++ functions had a Rust function at
  05af5cea), `gpu-patches.md`.

Uncommitted edits of the stopped Antigravity runs are archived in `out/session-logs/agents-wip-20261213/antigravity-quota/`.
