# OneiOS documentation

Check [your device](../README.md#devices) and installed engine before choosing a procedure.
For an existing installation, keep the current image and data unless the task explicitly calls for replacement.

For contributors, [AGENTS.md](../AGENTS.md) links to the [shared instructions](../CLAUDE.md).

## Start here

| Goal | Read first | Details |
| --- | --- | --- |
| Install a release | [On-device setup](../README.md#using-a-release-on-device) | [Known issues](../README.md#known-issues) |
| Boot or update an installed phone | [Select a component](../CLAUDE.md#existing-phone-installations) | [Phone commands](building.md#6-on-the-phone) |
| Build from source | [Host requirements](building.md#0-prerequisites) | [Build one component](building.md#build-from-one-cli) |
| Investigate a failure | [Collect logs](agent-workflows.md#phone-diagnostics) | [Host log analysis](../tools/oneios-tool/README.md#log) |
| Change a setting | [Runtime settings](switches.md) | [Engine selection](architecture.md#engine-selection) |
| Port a device | [Device checklist](porting.md) | [Hardware](hardware.md) and [forks](forks.md) |
| Submit changes | [Contributing](../CONTRIBUTING.md) | [Model attribution](../CLAUDE.md#commit-and-pr-attribution) and [documentation checklist](agent-workflows.md#documentation) |
| Publish a release | [Release checklist](agent-workflows.md#releases) | [Package requirements](releases.md#what-a-release-is) |

## Find the implementation

- **Runtime**. Start with [architecture](architecture.md) and the [Rust crate map](../runtime/RUST.md).
  Follow [native iKernel](native-runtime.md), [hosted XNU](booter.md) or [Gunyah](gunyah.md)
  according to the session.
- **Kernel and guest**. Follow the [kernel build](../kernel/README.md), [hosted patches](../kernel/patches/oneios-hosted/README.md),
  [prelink](../kernel/prelink/README.md), [image format](image-format.md) and [userland](userland.md).
- **Hardware**. Pair [guest drivers](../drivers/README.md) with [host bridges](../runtime/bridges/README.md).
  For graphics, see [GPU](gpu.md), [native GPU protocol](../runtime/ikernel-gpuhost/PROTOCOL.md)
  and [display](../runtime/display/README.md).
- **Tools**. Use the [command index](agent-workflows.md#command-index), [CLI reference](../tools/oneios-tool/README.md),
  [desktop GUI](../tools/oneios-gui/README.md) or [app interface](../oneos/interface.md).

## Look up a symptom

| Symptom | Start with |
| --- | --- |
| No first frame | [Session checks](booter.md) and [graphics](gpu.md) |
| No touch, pen or backlight | [Input and panel](hardware-input.md) |
| Stutter or heat | [Frame pacing](gpu-pacing.md) and [power](hardware-power.md) |
| Camera or video problems | [Camera](hardware-camera.md) and [video](hardware-video.md) |
| Audio or microphone problems | [Output](hardware-audio.md) and [capture](hardware-audio-capture.md) |
| Wi-Fi, Bluetooth or cellular | [Wi-Fi](hardware-wifi.md), [Bluetooth](hardware-bluetooth.md) and [cellular](cellular.md) |
| App launch or guest startup | [Guest apps](guest-apps.md), [startup](guest-startup.md) and [native supervision](native-supervision.md) |
| Return to One UI fails | [Recovery contract](../oneos/recovery.md) |

## Evidence and history

Use the [reference directory](directory.md) for device reports, component notes and earlier investigations.

[Release notes](changelogs/) describe shipped changes. [Port records](port-handoff/README.md)
and [research notes](research/) capture individual experiments. Check each record's date,
build and device before using it as evidence. For current work see [TODO](TODO.md) and
[open issues](https://github.com/akshaynexus/OneiOS/issues).
