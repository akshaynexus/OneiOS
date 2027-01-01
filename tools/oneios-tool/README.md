# oneios-tool

Use `oneios-tool --help` for command groups and `oneios-tool GROUP COMMAND --help`
for individual arguments. Check the [command index](../../docs/agent-workflows.md#command-index)
for the complete list. Each example below is independent.

## Build and tests

From the repository root, build the CLI and run the workspace tests.

```sh
cargo build --locked --release --manifest-path tools/oneios-tool/Cargo.toml -p oneios-tool
cargo test --locked --release --manifest-path tools/oneios-tool/Cargo.toml
T=tools/oneios-tool/target/release/oneios-tool
"$T" --help
```

Adjust `T` for a custom Cargo target directory. See [host requirements](../../docs/building.md#0-prerequisites),
[test fixtures and comparisons](commands/tests.md) and [Rust migration evidence](commands/migration.md).

## The command line

Choose a component with `"$T" build --help`. A full `build all` also prepares an image.
For existing installations, follow the [component update table](../../CLAUDE.md#existing-phone-installations).
Use UTF-8 paths. See [global options and exit codes](commands/tests.md#the-command-line)
and [progress output](commands/progress.md).

| Goal | Open the reference |
| --- | --- |
| Build a local artifact | [Build guide](../../docs/building.md#build-from-one-cli) · [Native targets](commands/ikernel.md) · [Source selection](commands/sources.md) |
| Work with a live phone | [Phone commands](commands/phone.md) · [Session controls](commands/session.md) · [Native updates](commands/native.md) |
| Inspect settings and supported devices | [Catalogs, JSON and configuration](commands/configuration.md) |
| Diagnose an issue | [Host traces](commands/log.md) · [iOS logs](commands/ioslog.md) · [Symbols](commands/symbols.md) |
| Build a guest component | [Toolchain](commands/ios.md) · [Guest and kit targets](commands/components.md) |
| Inspect kernel outputs | [Kernel](commands/kernel.md) · [Prelink](commands/prelink.md) |
| Manage image inputs | [Image tools](commands/image.md) · [Archive and package checks](commands/package.md) |
| Integrate another client | [Android app protocol](commands/serve.md) · [MCP](commands/mcp.md) |
| Prepare a release | [Local build and note previews](commands/release.md) · [Release checks](../../docs/agent-workflows.md#releases) |

## phone

Use `"$T" phone status` to identify the current session. With iOS stopped,
`"$T" phone preflight` runs full checks without starting a session. Specify
`phone --serial SERIAL` when several devices are connected.

- [Update native files](commands/native.md) or [stage a hosted component](commands/phone.md).
- [Inspect processes, display and input](commands/session.md).
- [Transfer a full data store](commands/transfer.md) only when the store itself is needed.
  For logs, use `"$T" phone pull-log DIR`.

## cycle

`"$T" cycle --dry-run` previews an end-to-end test. A [full cycle](commands/cycle.md)
can build, stage, boot, return and collect logs. For a single operation use `phone`.

## app

Inspect the Android manager with `"$T" app version` and `"$T" app doctor`.
See [app build, installation and scripts](commands/cycle.md#app).

## log

For a saved `xnuhost.log`, run `"$T" log summary FILE`.
Use [host log analysis](commands/log.md#log) for stacks, performance and display issues.

## ioslog: iOS's unified log from the phone's Data store

Use `phone ioslog` for live output and [ioslog](commands/ioslog.md) for saved iOS evidence.

## sym kernel

[Match a panic to the kernel build](commands/symbols.md#sym-kernel) before symbolizing.

## kernel

Use `build kernel` for the normal build. [Kernel commands](commands/kernel.md) expose internal stages.

## prelink

See [collection assembly and validation](commands/prelink.md) for individual steps.

## image

Use [image tools](commands/image.md) for local artifacts. Image preparation and phone staging
are separate tasks.

## Platform-specific references

- [Treble GSI](commands/gsi.md) for dedicated GSI targets. Never flash for a routine guest boot.
- [ARM64 compatibility](commands/a64.md) for non-PAC devices.
- [CoreFP reference](commands/corefp.md) for the original companion tooling.
