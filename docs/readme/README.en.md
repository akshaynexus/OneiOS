**English** · [Русский](README.ru.md) · [Українська](README.uk.md) · [Deutsch](README.de.md)

# Julfys-iOS

Run **iOS 27** on the **Samsung Galaxy S23** (Snapdragon 8 Gen 2 / `SM8550`) without flashing anything. The iOS image lives in a folder on the phone, and Android's Linux kernel keeps running underneath.

![Device](https://img.shields.io/badge/Device-Galaxy%20S23%20%7C%20SM8550-555555?style=flat-square)
![iOS](https://img.shields.io/badge/iOS-27-007AFF?style=flat-square&logo=apple&logoColor=white)
![Status](https://img.shields.io/badge/Status-experimental-orange?style=flat-square)
![License](https://img.shields.io/badge/License-MIT-blue?style=flat-square)

> **Status: experimental.** iOS boots on the S23 with GPU acceleration, touch, buttons, audio and haptics. Graphics are still laggy and Wi-Fi is buggy.
> Any Galaxy S23 works, as long as you have root access (see [Requirements](#requirements)).

[How it works](#how-it-works) · [Status](#status) · [Requirements](#requirements) · [Install](#install) · [Build from source](#build-from-source) · [Returning to One UI](#returning-to-one-ui) · [Known issues](#known-issues) · [Repository layout](#repository-layout) · [Credits](#credits) · [License](#license)

---

## How it works

iOS userland needs Apple's XNU kernel, so Julfys-iOS runs a source-built XNU as a userspace process on top of One UI's Linux kernel. Android is never replaced.

- **Nothing is flashed.** The iOS image set sits in its own directory. One UI's kernel and partitions stay untouched.
- **Hardware is bridged, not emulated from scratch.** The runtime exposes a `virtio-mmio` machine backed by the host: GPU (Adreno 740 through Vulkan), display, touch, audio, Wi-Fi, Bluetooth and haptics.
- **Safe exit.** Hold **Volume Up + Volume Down** to go back to One UI. The runtime never grabs the side keys exclusively and never writes to `/sys/power`.

Julfys-iOS is built on top of [OneiOS](https://github.com/akshaynexus/OneiOS), retargeted and tuned for the S23.

---

## Status

| Area | State | Notes |
|---|---|---|
| Boot | ✅ | iOS boots on hardware |
| GPU (Metal → Vulkan on Adreno 740) | 🟡 | Works, but with heavy lag |
| Touch + hardware buttons | ✅ | |
| Audio output | ✅ | |
| Haptics | ✅ | |
| Wi-Fi | 🟡 | Works, with bugs |
| Return to One UI | ✅ | Via the button combo, or from a PC/laptop over ADB |
| Display / refresh rate | ❓ | |
| Bluetooth | ❓ | |
| Camera, cellular, sensors | Not started | |

Legend: ✅ works · 🟡 partial · ❌ broken · ❓ untested

**Out of scope:** Face ID, Apple Wallet / Apple Pay, native cellular calls and SMS.

---

## Requirements

| | |
|---|---|
| **Phone** | Any Galaxy S23 |
| **Root access** | Any one of: root (KernelSU / Magisk), a root exploit, or a flashed device |
| **Free storage** | <!-- UPDATE: e.g. 20 GB --> |
| **Host PC (optional)** | Linux x86_64 or macOS, for building and for returning to One UI over ADB |

---

## Install

1. Download the latest package from [Releases](https://github.com/julfy-0/Julfys-iOS/releases/latest).
2. Install the companion app or push the runtime package to the phone. <!-- UPDATE: exact steps for your release format -->
3. Let the tooling fetch the required Apple IPSW pieces **directly from Apple's CDN** on first run.
4. Start iOS from the app or from a root shell. <!-- UPDATE: exact command -->

**No Apple binaries are distributed in this repository or its releases.**

---

## Build from source

```sh
git clone --recursive --branch s23-perf-on-main https://github.com/julfy-0/Julfys-iOS
cd Julfys-iOS

# UPDATE: replace with your real build entry point
./build.sh all
```

Prerequisites: Rust (with the `aarch64-linux-android` target), Android NDK, and a Linux or macOS host. Full notes live in [`docs/building.md`](docs/building.md). <!-- UPDATE: create or remove this link -->

---

## Returning to One UI

There are two ways back:

- **On the phone:** hold **Volume Up + Volume Down**.
- **From a PC/laptop:** connect over ADB and stop the runtime from a root shell. <!-- UPDATE: exact command -->

Your One UI install and data are not modified either way.

---

## Known issues

| Area | Status |
|---|---|
| **GPU performance** | Acceleration works, but frame pacing is poor and the UI lags heavily |
| **Wi-Fi** | Connects and works, but with bugs |
| Camera | Not implemented |
| Cellular / SMS / calls | Not planned |
| Sensors | Not implemented |
| Thermals under load | Untested |

---

## Repository layout

| Path | Contents |
|---|---|
| `runtime/` | Userspace XNU host and hardware bridges |
| `kernel/` | XNU patch series and S23 device profile |
| `drivers/` | iOS-side drivers for the host bridges |
| `userland/` | iOS userland tweaks and graphics plug-ins |
| `tools/` | Build and device helper tooling |
| `profiles/` | S23 host profile and pinned IPSW manifests |
| `docs/` | Architecture, building and hardware notes |

<!-- UPDATE: match this table to the real tree -->

---

## Contributing

- **No Apple files in git or releases.** IPSWs, kernelcaches, kexts and generated images stay in git-ignored folders.
- **Docs travel with code.** Update the matching doc in the same commit.
- Bug reports should include the device model, the iOS build, and the runtime log.

---

## Credits

Julfys-iOS stands on the work of these projects:

| Project | Contribution |
|---|---|
| [OneiOS](https://github.com/akshaynexus/OneiOS) | Hosted-XNU runtime, kernel patch series and tooling this port is based on |
| [OneOS](https://github.com/fahadalijaved/OneOS) & [OneLineage](https://github.com/WeWaffles/OneLineage) | Container hot-switch model |
| [UniXNU](https://github.com/UniXNU/UniXNU) & [Droid-VM](https://github.com/Droid-VM) | XNU on non-Apple ARM64, `drm2kgsl`, virtio guest drivers |
| [metal2vulkan](https://github.com/steelbrain/metal2vulkan) & [Mesa / Turnip](https://gitlab.freedesktop.org/mesa/mesa) | Metal-to-Vulkan runtime and Adreno Vulkan driver |
| [Darling](https://github.com/darlinghq/darling) | Mach and XNU-on-Linux inspiration |

---

## License

Julfys-iOS's own code is licensed under the **MIT License** ([LICENSE](LICENSE)). Third-party and upstream components, including XNU patches under APSL-2.0, keep their original licenses.

*Julfys-iOS is an independent open-source project and is not affiliated with Apple Inc. or Samsung Electronics.*
