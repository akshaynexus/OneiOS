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
| Base: shared contract, trap entry, small core files (`main`, `build.rs`, `entry.S`, `global`, `sys`, `lock`, `log`, `path`, `macho`, `commpage`, `identity`, `isa_compat`) | `runtime/ikernel/` contract files (AGENT-BRIEF.md) | [base.md](base.md) | Done (`3bf37771`) |
| Driver bridge: `xnuhost --mode ikernel`, full resources, realtime, zero-copy scanout, GPU `--driver` | `runtime/xnuhost/src/ikernel_host/`, `display.rs`, `docs/booter.md`, `docs/architecture.md`, `docs/native-runtime.md`, `oneos/interface.md` | [bridge.md](bridge.md) | Done (host-tested) |
| Build and phone tooling | `tools/oneios-tool/` (not `crates/oneios-fwprep`), `docs/building.md`, `docs/references.md`, `.gitmodules`, `external/ikernel-oneios` (`3bf37771`) | [tooling.md](tooling.md) | Done (host-tested) |
| GPU host port (`gpu/host`) + zero-copy presentation | `runtime/ikernel-gpuhost/` | [gpuhost.md](gpuhost.md) | Ported at `3bf37771`, [GPU update and S24 Ultra test](gpu-patches.md#s24-ultra-validation) at `c5efe1f5` |
| fwprep port (Go -> Rust) | `tools/oneios-tool/crates/oneios-fwprep/` | [fwprep.md](fwprep.md) | Done (`3bf37771`) |
| G1 BSD core | `bsd.rs`, `bsd_lock.rs`, `bsd_fd.rs`, `bsd_sysctl.rs`, `bsd_proc.rs`, `bsd_misc.rs` | [g1.md](g1.md) | Done (`3bf37771`) |
| G2 BSD fs/net | `bsd_fs.rs`, `bsd_net.rs`, `bsd_if.rs` | [g2.md](g2.md) | Done (`3bf37771`) |
| G3 Mach IPC | `ipc.rs`, `mach.rs`, `mig.rs` | [g3.md](g3.md) | Done (`3bf37771`) |
| G4 memory/process | `memobj.rs`, `shm.rs`, `proc.rs`, `vm.rs` | [g4.md](g4.md) | Done (`3bf37771`) |
| G5 events/threads/host link | `kevent.rs`, `threads.rs`, `hostlink.rs` | [g5.md](g5.md) | Done (`3bf37771`) |
| G6 IOKit/graphics/devices | `iokit.rs`, `iosurface.rs`, `gpu.rs`, `battery.rs`, `torch.rs` | [g6.md](g6.md) | Done (`3bf37771`) |
| G7 image/traps/signals | `loader.rs`, `darwin.rs`, `trap.rs`, `signals.rs`, `codesign.rs` | [g7.md](g7.md) | Done (`3bf37771`) |

G1-G7 paths are under `runtime/ikernel/src/`. Not ported to Rust on purpose: reims-vgpu, metal2vulkan, Mesa (pinned
source plus iDroid's pinned GPU series, built by oneios-tool); iDroid's Android app (replaced by the xnuhost bridge);
iDroid's iOS-side helpers in `guest/` (run inside iOS, built as they are).

## Proof

Treat each entry as a dated result. Use `oneios-tool phone ikernel diff` to compare
matching reference and Rust runs. Distinguish a matching trace from a successful launchd
boot, a responsive SpringBoard, confirmed KMS flips and a clean return. For performance
comparisons, keep device, build, resolution and refresh rate fixed.

[Original assignments and validation targets](https://github.com/akshaynexus/OneiOS/blob/06aefb0ae31653b13d43756cb82443c01aa40c97/docs/port-handoff/README.md#who-runs-what-2026-12-13)

## Related investigations

| Area | Records |
| --- | --- |
| Build and test | [Function coverage](coverage.md), [host tests](host-tests.md), [lint](runtime-lint.md), [small ports](small-ports.md) |
| Device services | [Guest helpers](guest.md), [battery and torch](g6-battery-torch.md), [double-tap wake](boot39-tap.md) |
| Startup | [Spotlight indexing](boot41-index.md), [WebKit memory](boot42-webkit.md) |
| Network | [AirPlay timeout](airplay-timeout.md), [WebKit sockets and DNS](boot42-quic.md) |
