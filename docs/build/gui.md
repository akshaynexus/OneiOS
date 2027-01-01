# OneiOS Studio

[Build guide](../building.md)

Use the [desktop guide](../../tools/oneios-gui/README.md) for installation and the CLI for individual stages.

- [11. Desktop GUI (`tools/oneios-gui`)](#11-desktop-gui-toolsoneios-gui)
- [Radeon compiler cache inputs](#radeon-compiler-cache-inputs)

## 11. Desktop GUI (`tools/oneios-gui`)

`tools/oneios-gui` (**OneiOS Studio**) is a standalone desktop companion for `oneios-tool` and OneiOS's host scripts,
built on Rune (`rune`, `rune-kit`, `rune-theme-opencode` from `github.com/anomalyco/rune` at rev
`45e2375524e64ba4b45ea3f1800056c8a6774f91`, the rev `anomalyco/opencode-rune` pins) with OpenCode Desktop's tokens,
components and shell adapted from `anomalyco/opencode-rune` (MIT; credits in its README). It is its own Cargo
workspace, kept out of `tools/oneios-tool/Cargo.toml`, and carries Rune's required `[patch.crates-io]` entries.

It has five pages (`mod+1`..`mod+5`, `mod` = Ctrl on Linux and Windows, Cmd on macOS): **Home** (the connected phone's
mode, classified as Treble Boot (iOS), Samsung / OneOS, Treble / Android One or Fastboot, one sentence on what to do
next and that action as the prominent button), **Samsung / OneOS** (switch, return, status, staging, the OneiOS manager,
the `xnuhost.conf` switch table), **Treble / Android One** (live card, `phone gsi probe`, iOS 27.3 `24C69` iKernel
staging, standalone `build gsi image`, Fastboot/Fastbootd flashing and slot `_b` management behind an arm switch, live
iKernel standalone launcher, and optional legacy non-PAC `a64-patch-table.bin`), **Build** (the targets including
`build all --profile 24C69 --with-ikernel`, `build ikernel`, and `build gsi image`, a non-default `HOSTED_OUT`
required for kernel builds, and the fast host tests without QEMU) and **Logs** (live
on-phone logs from `logs/` and `session/`, pulls, saved sessions, analyzers, a virtualized viewer, copy and Markdown
bug reports). `mod+k` opens the command palette, `mod+b` the sidebar, `mod+j` the console drawer, `mod+r` rescans,
`mod+shift+t` switches dark and light. Device scans, file reads, pulls and snapshots run on worker threads; live log
lines are classified off the UI thread and the filtered view is updated incrementally
([tools/oneios-gui/README.md](../../tools/oneios-gui/README.md)).

```sh
cargo test   --manifest-path tools/oneios-gui/Cargo.toml
cargo clippy --manifest-path tools/oneios-gui/Cargo.toml --all-targets -- -D warnings
cargo build  --manifest-path tools/oneios-gui/Cargo.toml
cargo run    --manifest-path tools/oneios-gui/Cargo.toml
```

### Radeon compiler cache inputs

The existing Radeon add-on build enables the Mesa shader cache. Its build ID is stable across restaging and changes with the Mesa pin, patch set or iOS toolchain inputs. An existing build directory configured without the cache is reconfigured on its next Radeon build. See [the Radeon cache notes](../gpu-native.md#radeon-air-shader-reuse-and-persistent-cache) for the runtime cache location, rollback switches and hardware validation.
