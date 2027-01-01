# iKernel port conventions

Use the [subsystem table](README.md#parts) to find the relevant source and handoff.
Follow [current project rules](../../CLAUDE.md) for scope, verification and commits.

- Compare against the pinned revision. The initial port used iDroid `2340844`.
- Preserve behavior, constants, structure layouts, error paths and log text. Use Rust naming
  and compare runs with `oneios-tool phone ikernel diff`.
- Keep incomplete paths explicit. Document remaining work and failing checks in the handoff.
- Check static Android ARM64 builds with `panic = "abort"`. Review unsafe memory access,
  syscall boundaries and shared memory against the original implementation.

[Original port brief](https://github.com/akshaynexus/OneiOS/blob/fc54c1327ac95f0788e7f32b2cb172c034771bf0/docs/port-handoff/AGENT-BRIEF.md)
