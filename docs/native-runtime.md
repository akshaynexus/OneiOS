# Native iKernel runtime

In a native session, `xnuhost` supervises iKernel and the GPU host. iKernel runs iOS
processes on Linux. Hosted XNU uses a separate kernel collection. Check [engine selection](architecture.md#engine-selection)
before choosing a procedure.

## Check the current session

1. Confirm the target and installed build with `oneios-tool phone status` and
   `oneios-tool phone ikernel status`.
2. For a failure, collect the [native trace](agent-workflows.md#phone-commands) and identify
   the last successful stage. Compare evidence from the same device and firmware.
3. For a requested binary change, follow the [component update and rollback guide](../CLAUDE.md#existing-phone-installations).
   Preserve the existing root, settings and data.
4. Verify the change in the relevant process. Check first frame, input and return separately.

Use the [port ledger](port-handoff/README.md) for upstream comparisons. The [build guide](build/ikernel.md)
covers staging and testing.

## Find a reference

| Topic | What it covers |
| --- | --- |
| [iKernel implementation and ownership](native-implementation.md) | Process loading, upstream pins, licensing and timer costs. |
| [Native storage and software updates](native-storage.md) | Capacity reporting, passcode state, firmware selection and update results. |
| [Native session startup](native-startup.md) | Cutover milestones, prerequisites, launch and Android integration. |
| [Process supervision and display](native-supervision.md) | Scheduling, teardown, hardware adapters, SpringBoard, app startup and scanout. |
| [Native runtime validation records](native-validation.md) | Dated device evidence, backports and S24 Ultra measurements. |
| [Native process and network services](native-services.md) | Process identifiers, Settings, Bluetooth, event delivery and networking. |

## Section links

Use these links to open individual topics in the full reference.

- <a id="always-on-display-on-existing-v54-and-v68-registries"></a>[Always-On Display on existing V54 and V68 registries](native-supervision.md#always-on-display-on-existing-v54-and-v68-registries)
- <a id="android-boot-and-selinux-labels"></a>[Android boot and SELinux labels](native-startup.md#android-boot-and-selinux-labels)
- <a id="call-services-and-backboard-startup"></a>[Call services and BackBoard startup](native-supervision.md#call-services-and-backboard-startup)
- <a id="chrono-startup-on-native-iphones"></a>[Chrono startup on native iPhones](native-supervision.md#chrono-startup-on-native-iphones)
- <a id="executable-uuids-in-native-process-queries"></a>[Executable UUIDs in native process queries](native-services.md#executable-uuids-in-native-process-queries)
- <a id="first-switch-and-loader-check"></a>[First switch and loader check](native-startup.md#first-switch-and-loader-check)
- <a id="idroid-backports"></a>[iDroid backports](native-validation.md#idroid-backports)
- <a id="lock-screen-frame-info-on-24b156"></a>[Lock-screen frame info on 24B156](native-supervision.md#lock-screen-frame-info-on-24b156)
- <a id="native-iphone-passcode-state"></a>[Native iPhone passcode state](native-storage.md#native-iphone-passcode-state)
- <a id="native-iphone-software-update"></a>[Native iPhone Software Update](native-storage.md#native-iphone-software-update)
- <a id="native-iphone-storage-reporting"></a>[Native iPhone storage reporting](native-storage.md#native-iphone-storage-reporting)
- <a id="s25-fe-springboard-startup"></a>[S25 FE SpringBoard startup](native-supervision.md#s25-fe-springboard-startup)
- <a id="settings-and-bluetooth-power-changes-on-24c69"></a>[Settings and Bluetooth power changes on 24C69](native-services.md#settings-and-bluetooth-power-changes-on-24c69)
- <a id="staged-native-273-upgrade"></a>[Staged native 27.3 upgrade](native-storage.md#staged-native-273-upgrade)
- <a id="timer-and-message-costs"></a>[Timer and message costs](native-implementation.md#timer-and-message-costs)
