# Credits

Julfys-iOS is a port of iOS 27 to the Samsung Galaxy S23, built on [OneiOS](https://github.com/akshaynexus/OneiOS). It stands on the work of many people. This file names them, says what each contributed, and gives the license of the borrowed code.

Everything below that reached this repository through OneiOS is credited the way OneiOS credits it. For the commit-by-commit record (fork commit hashes, port dates, files), see OneiOS's [CREDITS.md](https://github.com/akshaynexus/OneiOS/blob/main/CREDITS.md) and [docs/references.md](https://github.com/akshaynexus/OneiOS/blob/main/docs/references.md).

> If a project below is not actually in your tree, delete its row. If you add code from a new source, add it here in the same commit, with its license.

## Julfys-iOS

| Author | Work |
|---|---|
| **julfy-0** | Galaxy S23 (`SM8550`) port, and performance work on the `s23-perf-on-main` branch <!-- UPDATE: list what you changed (profile, GPU/frame-pacing fixes, Wi-Fi, etc.) --> |

## Foundation

| Project | Authors | License | Contribution |
|---|---|---|---|
| [OneiOS](https://github.com/akshaynexus/OneiOS) | akshaynexus and contributors | MIT | The hosted-XNU runtime, kernel patch series, tooling and hardware bridges this port is based on |
| [OneOS](https://github.com/fahadalijaved/OneOS) and [OneLineage](https://github.com/WeWaffles/OneLineage) | fahadalijaved, WeWaffles | | Container hot-switch model and Android-side app foundation |
| [UniXNU](https://github.com/UniXNU/UniXNU) and [Droid-VM](https://github.com/Droid-VM) | UniXNU and Droid-VM teams (including lateautumn233, HuJK) | BSD-2-Clause-Patent | XNU on non-Apple ARM64, `drm2kgsl`, virtio guest drivers, codec completion interrupts |
| [metal2vulkan](https://github.com/steelbrain/metal2vulkan) and [Mesa / Turnip](https://gitlab.freedesktop.org/mesa/mesa) | steelbrain, Mesa and Turnip contributors | | Metal-to-Vulkan runtime and the Adreno Vulkan driver |
| [Darling](https://github.com/darlinghq/darling) | Darling contributors | | Mach and XNU-on-Linux architectural inspiration |
| [iDroid](https://github.com/tiann/iDroid) | tiann and contributors | | Inspired the idle display-worker wake coalescing and the render-pass blur test (OneiOS's implementations are independent); [suiyuan (FollowVocal)'s compressed texture fix](https://github.com/tiann/iDroid/pull/374) informed the Metal RT render-target patch |

## Fork contributions (via OneiOS)

These forks of OneiOS had their changes ported upstream, and so reached Julfys-iOS.

| Fork | Authors | What it brought |
|---|---|---|
| [YumikoHayamato/OneiOS](https://github.com/YumikoHayamato/OneiOS) | YumikoHayamato | Galaxy S25 Ultra bringup; the 3-buffer AHardwareBuffer display presenter (`display-present=ahb`); instant power key (`LockKeyDelay=0`); opt-in haptic minimum intensity; storage/GPU telemetry line |
| [YMGPwcca/OneiOS](https://github.com/YMGPwcca/OneiOS) | Nguyễn Tuấn Nghĩa (YMGPwcca) | Futex ACK, empty-flush and timer-disarm fixes; scalar ARM64 `ldp`/`stp` trap copy; contiguous multi-row GPU flush; clean-checkout UniXNU bootstrap; opt-in diagnostic patches |
| [NoNameBuilder/OneiOS](https://github.com/NoNameBuilder/OneiOS) | NoNameBuilder | AAudio MMAP stall recovery; `ISupplicant` v3 support and opt-in `wifi=cell`; display corner radius; panel-derived artwork subtype; thermal fixes; Metal build fixes |
| [orumanayurpanjayat-ux/OneiOS](https://github.com/orumanayurpanjayat-ux/OneiOS) | leusernamealadeen, orumanayurpanjayat-ux | Native refresh-rate takeover; Adreno shader fix switch; CI kernel fallback; Bash 3.2 Metal build fixes |
| [burugou05-wq/OneiOS](https://github.com/burugou05-wq/OneiOS) | burugou05-wq | Galaxy S26 base models (`m1q` SM8850, `m1s` Exynos 2600); KernelSU `--ro-bind` mount helper |

## Code from other iOS-on-Android ports

Code or numbers taken from these projects, with their licenses.

| Source | Authors | License | What was taken |
|---|---|---|---|
| [ios-on-switch-lmao](https://github.com/brunostjohn/ios-on-switch-lmao) | brunostjohn | MIT | NECP `SIGNING_IDENTIFIER` retry, AWDL TX-done constant, jumbo `0x88b5` frames, Bluetooth coex LE scan shaping, lifecycle hardening |
| [ios-redfin](https://github.com/DenialOfGravity/ios-redfin) | dipa-studio | MIT | Apple ID sign-in and App Store hooks (FairPlay SAP signing, User-Agent, storefront handling, download path); Qualcomm SEE sensor client; auto-brightness and ambient light behavior |
| [UniXNU-droidvm](https://github.com/Droid-VM/UniXNU-droidvm) | lateautumn233, HuJK (Droid-VM) | BSD-2-Clause-Patent | virtio-media completion interrupts instead of polling; motion sensors as SPU HID devices |
| [UniXNU-sheng](https://github.com/UniXNU/UniXNU-sheng) | UniXNU | BSD-2-Clause-Patent | The speaker volume curve (`kMinDb`, `toDb`) |
| [ShengHidInput](https://github.com/UniXNU/ShengHidInput) | UniXNU | BSD-2-Clause-Patent | Event driver vtable copy (dispatch wrapping and slot checks) |
| [Jesvi-iOS](https://github.com/jesvi-eulah/Jesvi-iOS) | jesvi-eulah (HakiOS) | MIT (`userland/`) | What CoreBrightness checks on an ambient light sensor service |
| [asoft-hosted](https://github.com/alpersamur3/asoft-hosted/tree/f3af69576aff59c8b54058586c95236e7c290244) | ASoftware (alpersamur3) | MIT | Experimental native-cellular transport and Messages migration (adapted; the copied sources keep their notices) |
| [libqmi](https://gitlab.freedesktop.org/mobile-broadband/libqmi) | libqmi contributors | | QMI message and TLV descriptions |

## Licenses

Julfys-iOS's own code is under the **MIT License** ([LICENSE](LICENSE)). Third-party and upstream components keep their original licenses, including XNU patches under APSL-2.0 and the BSD-2-Clause-Patent and MIT code listed above. Where copied files carry their own copyright notice, the notice stays in the file.

*Julfys-iOS is an independent open-source project and is not affiliated with Apple Inc. or Samsung Electronics.*