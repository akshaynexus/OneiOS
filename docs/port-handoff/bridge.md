# Handoff: the driver bridge (`xnuhost --mode ikernel`)

Owner paths: `runtime/xnuhost/src/ikernel_host/`, the hooks in `runtime/xnuhost/src/{lib.rs,main.rs,config.rs,
config/tests.rs,session.rs,session/bridges.rs}`, `runtime/native/`, `docs/booter.md` (2.10), `docs/architecture.md`,
`docs/native-runtime.md`, and the realtime rule in `CLAUDE.md` and `oneos/interface.md`.

## Done

1. Mode switch and settings: `engine=xnu|ikernel` (`--mode ikernel` sets it, `mode=takeover` kept), the `ikernel-*`
   keys (`ikernel_host/options.rs`), `finish_ikernel` (no kernel, disks or RAM sizing; display=drm), ikernel's command
   line, the `ikernel: cpus=...` resources line. Wire codecs of every ikernel host link (`ikernel_host/wire.rs`).

## In progress / next

- Supervisor (spawn ikernel as a child, subreaper, stop signals, teardown) and the realtime policy.
- Adapters: panel (frames via `display::scanout_write` with a parallel copy pool), touch and keys, sensors, battery,
  torch, audio + volume, the GPU host's scanout link (receiving side).

## Test commands

```sh
cd runtime
cargo fmt --all --check
cargo test -p xnuhost --lib ikernel
cargo clippy -p xnuhost
```
