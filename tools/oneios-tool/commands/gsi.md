# Project Treble and GSI

[CLI reference](../README.md)

These commands apply to GSI installations. Flashing, deleting partitions and changing slots require explicit authorization. For an ordinary boot use [phone controls](native.md#phone).

## Project Treble iKernel GSI builder & flasher (`build gsi`, `phone gsi`)

Initial V54 preparation from host firmware includes any regular `.key` file
beside each selected volume in the private transfer to the phone. These
files stay out of the GSI and repository.

OneiOS's Project Treble GSI system targets **iOS 27.3 (`24C69`)** with the native **iKernel** runtime (full CPU/RAM/GPU
resources, zero Gunyah virtualization) over unmodified `/vendor` Treble HALs, replacing the retired
`scripts/treble/build-gsi.sh` and `scripts/phone/treble-standalone.sh` shell scripts:

- `oneios-tool build gsi transform <ROOTFS_DIR>` — strips Android UI, `lmkd.rc`, and `com.android.virt` (Gunyah),
  patches `init.rc`, installs FBE-safe `oneios-treble.rc` + `oneios-treble-init` for iKernel 27.3, and sets
  `build.prop` idempotently.
- `oneios-tool build gsi image --base <BASE_GSI.img> --out <OUT.img> [--raw] [--size-mib N] [--stage-runtime DIR]` —
  builds a flashable sparse (or raw) ext4 GSI from any base sparse/raw ext4 or EROFS GSI on Linux without root
  (refusing any Apple files via `oneios-package` checks), emitting `.sha256` and `.json` metadata.
  Install `fakeroot` and `e2fsdroid` for root ownership and Android file context labeling.
- `oneios-tool build gsi assets --out <DIR>` — renders `oneios-treble.rc` and `oneios-treble-init` for inspection.
- `oneios-tool phone gsi probe [--json]` — inspects ADB or Fastboot/Fastbootd devices (slots, dynamic `super`, FBE,
  GPU class, DRM, VINTF HALs, staged iKernel 27.3 root).
- `oneios-tool phone gsi stage --runtime DIR [--profile 24C69] [--firmware DIR | --image DIR] [--config FILE]` —
  stages the iKernel runtime with verified `runtime.sha256`, prepares a direct first-time 24C69 `ikernel-root` +
  `disks/disk0s1` (no hosted XNU image or prior 24B156 root required), and configures `hw-backend=auto`.
- `oneios-tool phone gsi flash --image IMG [--slot b|a|current] [--vbmeta IMG --disable-verity] [--delete-product] [--allow-slot-a] [--reboot] [--dry-run]` —
  flashes over Fastboot / userspace Fastbootd (dynamic `super` or static A/B, keeping slot `_a` protected by default).
- `oneios-tool phone gsi install-slot-b [--reboot]` — safe on-device A/B slot `_b` clone + transform (legacy static A/B).
- `oneios-tool phone gsi switch-ios [--reboot]`, `switch-android [--reboot]`, `mark-good`, `export-img <OUT.img> [--raw]`.
- `oneios-tool phone gsi service <start|stop|status>` controls Android init's `oneios_treble` service on a booted
  OneiOS GSI. Start and stop requests are asynchronous. Status reports the init state, slot, uptime and boot reasons.
  No command in this group changes the boot slot or its successful flag.
- The Mi A3 GSI defaults to iDroid's uncompressed Turnip and a conventional notch.
  Use `ikernel-turnip-uncompressed=0` or `ikernel-dynamic-island=1` for rollback.
  `oneios-tool phone gsi service start --turnip-sysmem-once` requests iDroid's
  `sysmem,noubwc` preset on a stopped Mi A3 iKernel GSI on B. Requires a matching
  runtime, staged Turnip and no explicit `TU_DEBUG`. Verify the GPU host log.
  To measure automatic tile selection for a single launch under those same
  conditions, use `oneios-tool phone gsi service start --turnip-auto-once`.
  Expect `TU_DEBUG=noubwc`. The two one-shot options are mutually exclusive.
- `oneios-tool phone -s SERIAL gsi recover --slot b [--pstore FILE]` waits once for root ADB
  and requests a service stop on the expected slot only. It requires an active OneiOS GSI service
  definition and checks its init rc entry if the standalone property is still missing at early boot.
  A connected device is handled immediately. Confirm the stop using `gsi service status`.
  The optional previous console capture writes up to 4 MiB to a new private host file.
- After a `GSI held after TZ-xpu-uio reset` message, `oneios-tool phone pull-log OUT --native --stopped`
  uses the previous native launch window from Treble init. It refuses missing or inconsistent
  launch records. Pull the logs before starting the service again.
- `oneios-tool phone gsi stacks HOST_PID` lists thread waits when available and requests a guest stack
  dump in `xnuhost.log`. Use the host Linux PID of launchd or its direct iKernel child. The command
  checks the active GSI session, executable paths, parentage, start ticks and caught SIGPWR before
  signaling. Keep the dump private.
- `oneios-tool phone gsi standalone <start|stop|status> [--engine ikernel|xnu]` — live ADB standalone Treble Boot.
