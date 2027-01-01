# Choose build components

[Build the CLI](../building.md#build-from-one-cli) · [Prerequisites](host.md) · [Command reference](../../tools/oneios-tool/README.md)

## Build from one CLI

Use [a single target](../building.md#build-from-one-cli) for an individual component.
For a complete local build with a new image, run `oneios-tool build all --profile 24B156`.
[The orchestrator](../../tools/oneios-tool/crates/oneios-tool/src/build_all.rs) fetches
once, runs independent builders in parallel, packages the Android runtime once and
assembles the image from their outputs. The default version is `0.0.0-dev`.
[Run tests separately](runtime.md).

| `build all` option | Effect |
| --- | --- |
| `--no-fetch` | Use prepared IPSW members. Other dependencies and missing kernel inputs may still need network access. |
| `--no-image` or `--no-pack` | Skip image assembly entirely or keep the unpacked image without its archive. |
| `--no-package` | Write the standalone runtime to `out/runtime/VERSION/`. |
| `--no-camera`, `--no-fairplay`, `--no-anisette` | Omit the selected default component. |
| `--no-kit` or `--no-sapd` | Skip just the SAPD archive or both the kit and image service. |
| `--with-ikernel` | Add the [native stack](ikernel.md) with Reims and NativeMetal. Incompatible with Metal fallbacks. |
| `--with-gunyah-guest-kit` | Add [VM host, loaders and kernel seed](../gunyah.md#on-phone-setup-with-the-guest-kit). |
| `--with-radeon` | Add the experimental iOS 16.5 [Radeon build](guest.md). |

### Check outputs

- Expect [hosted kernel and collection](kernel.md), `out/guest-24B156/`, core
  helpers under `out/userland/helpers/` and [the image set](image.md).
  Check `oneios-target` and the Metal runtime marker before using a cached bundle.
  Hosted builds default to UniXNU/NativeMetal (`NativeAdrenoMetalV2`).
- `oneios-tool build guest compat` writes three signed shims (Apple ID,
  activation and location) **plus** the FairPlay companion to `out/compat/`.
  [The four build specs](../../tools/oneios-tool/crates/oneios-tool/src/build_sapd.rs)
  include the companion even when CLI help counts only the shims. `build guest all`
  reuses the SAPD build when enabled. `--no-compat` on that command omits them.
  Releases [check the actual add-on CDHashes](../release-package.md#hosted-xnu-and-gpu-plug-ins).
- For failures, read the failed phase and exit status before reusing earlier
  results. Fix the input and rebuild the affected component. Keep the previous
  verified files for rollback. Building alone never authorizes a phone update.

### Jobs and cache reuse

Pass `--jobs N` to limit workers per lane. Android divides its budget between
static and dynamic builds. Camera sources compile independently. Fetch uses
parallel ranges per member. Decryption processes one image at a time so the
key cache and input records have a single writer.

Follow [job rules](../agent-workflows.md#long-jobs) and
[progress output](../../tools/oneios-tool/commands/progress.md). With tmux,
`scripts/bg.sh NAME COMMAND` saves `logs/NAME.log` and `logs/NAME.exit`.
Check that the server passes through the required environment.

Keep [Git line endings](../../.gitattributes) intact. Scripts, wrappers, patches
and Dockerfiles use LF. The edk2 virtio patch preserves CRLF source context.
