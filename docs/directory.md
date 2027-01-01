# Engineering reference directory

For installation, builds and troubleshooting, start with the [task index](README.md).
Use these records to check a specific device, implementation or experiment. A plan or a
successful host test does not establish that a feature works on the phone.

## Device reports and measurements

| Target | Evidence and next checks |
| --- | --- |
| S24 Ultra | [Frame timing](phone-benchmark.md), [standby](phone-standby.md), [heat and camera](s24-fps-heat-camera.md), [validation plan](s24-ultra-performance-validation.md) |
| S25 family | [Device variants](s25.md), [performance backport](s25-ultra-performance-backport.md), [UI geometry](../userland/s25u-ui/README.md), [Gunyah patches](../kernel/native-vm/gunyah/README.md) |
| S26 family | [Profiles](s26.md), [backport audit](s26-ultra-backport-audit.md) |
| Galaxy A series | [A56 hosted port](a56.md), [app proposal](a56-oneos-fork.md), [Xclipse test candidate](xclipse-test-candidate.md) |
| Other phones | [Model list](../README.md#devices), [Treble](treble.md), [foldables](foldables.md), [fork surveys](forks.md) |

## Implementation notes

| Area | References |
| --- | --- |
| Kernel | [iPhone profile](../kernel/profiles/iphone18-2-ios27.md), [patch series](../kernel/patches/oneios-hosted/README.md), [prelink](../kernel/prelink/README.md) |
| Early patches | [0002 user mode](../kernel/patches/oneios-hosted/0002-README.md), [0004 root mount](../kernel/patches/oneios-hosted/0004-README.md), [0025 text fixup](../kernel/patches/oneios-hosted/0025-README.md) |
| Hosted devices | [Display](../kernel/patches/oneios-hosted/display/README.md), [Wi-Fi](../kernel/patches/oneios-hosted/net/README.md), [baseband](../kernel/patches/oneios-hosted/baseband/README.md) |
| Resources | [Thermal driver](../drivers/thermal/README.md), [native memory](../runtime/native/memory/README.md), [host power management](hardware-power.md) |
| Guest | [Helpers](../userland/helpers/README.md), [Metal](../userland/metal/README.md), [iKernel overlays](../userland/metal/ikernel-patches/metal2vulkan/README.md) |
| Port validation | [Subsystem records](port-handoff/README.md), [build timings](rust-build-benchmark.md), [Rust CLI migration](../tools/oneios-tool/todo_rust.md) |

## Historical records

- [Original plan](plan.md), [first boot investigation](newtodo.md) and [project board](agents.md)
- [23 November handoff](HANDOFF-2026-11-23.md) and [25 November handoff](HANDOFF-2026-11-25.md)
- [Apple Music plan](apple-music-attestation-plan.md) and [research records](research/)
- [Release history](release-history.md) and [published note sources](changelogs/)

Use the [current project rules](../CLAUDE.md) for active work. Older records can refer to
retired scripts, different defaults or superseded work assignments.
