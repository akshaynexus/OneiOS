# Graphics and display

Check the [installed engine](architecture.md#engine-selection) and [device profile](../README.md#devices)
before comparing graphics results. A Vulkan version or GPU device node alone cannot prove
that a guest can draw and present frames.

## Automatic profile graphics

An automatic profile requires native iKernel with hardware Metal. A confirmed
`ONEIOS_GPU_UNSUPPORTED` result means the GPU and driver cannot meet the profile's requirements.
See [device checks](gpu-paths.md#automatic-profile-graphics) and the [Mali tracker](https://github.com/akshaynexus/OneiOS/issues/549).
A missing helper or timeout requires its own diagnosis.

For Reims, look for these events in the same session.

| Evidence | What it establishes |
| --- | --- |
| `reims-vgpu: hardware Metal via Vulkan on` | The renderer selected hardware Vulkan. |
| `gpu-host: hardware Metal ready on @oneios-ikernel-gpu` | The GPU host reported readiness. |
| `ikernel: scanout: first flip committed` | The display accepted a frame. Check the screen for visible content and test interaction separately. |

For a requested screenshot, use `oneios-tool phone screenshot --out PATH`. The native
Reims snapshot captures the compositor output before panel calibration. See the
[snapshot protocol](../runtime/ikernel-gpuhost/PROTOCOL.md#one-shot-screen-snapshot).

## Hosted XNU graphics

The hosted path routes guest work through virtio GPU to the host renderer.
Check the [installed Metal bundle](gpu-paths.md#hosted-xnu-graphics), [host memory path](gpu-host.md)
and [guest driver](gpu-kernel.md) in that order. Historical plug-in tests use different
bundles and cannot establish the current release default.

## Choose a reference

| Task | Guide |
| --- | --- |
| Identify the engine, bundle or device restriction | [Graphics engines and requirements](gpu-paths.md) |
| Trace native startup, queues or release fences | [Native GPU host and scanout](gpu-native.md) and [protocol](../runtime/ikernel-gpuhost/PROTOCOL.md) |
| Investigate hosted memory imports or KGSL errors | [Host renderer and memory](gpu-host.md) |
| Distinguish display refresh from delivered frames | [Frame pacing](gpu-pacing.md) and [display helper](../runtime/display/README.md) |
| Compare phone measurements and regressions | [Device tests](gpu-measurements.md) |
| Review hosted kernel integration or past probes | [Host tests and guest kernel](gpu-kernel.md) |
| Trace a historical Metal build or shader change | [Plug-in history](gpu-metal.md) |
| Check the Gunyah guest kit | [Gunyah plug-in](gpu-paths.md#gunyah-guest-plug-in) and [VM setup](gunyah.md) |

## Compare performance

Match the phone, engine, build, workload and sampling interval. Compare guest submissions,
compositor activity and panel flips alongside temperatures. Record stalls and dropped frames.
Use the [S24 Ultra release check](../CLAUDE.md#verification) before changing shipping defaults.
Follow the [phone workflow](../CLAUDE.md#existing-phone-installations) for an authorized update.

## Section directory

These links preserve the earlier section numbers and cited device tests.

### Graphics engines and device requirements

- <a id="gunyah-guest-plug-in"></a>[Gunyah guest plug-in](gpu-paths.md#gunyah-guest-plug-in)

### Hosted XNU rendering and memory

- <a id="1-the-path"></a>[1. The path](gpu-host.md#1-the-path)
- <a id="2-host-side-runtimexnuhost"></a>[2. Host side](gpu-host.md#2-host-side-runtimexnuhost)

### Frame pacing and display timing

- <a id="s24-ultra-frame-pacing-during-the-24b156-upgrade-2026-12-04"></a>[S24 Ultra frame pacing during the 24B156 upgrade](gpu-pacing.md#s24-ultra-frame-pacing-during-the-24b156-upgrade-2026-12-04)

### Hosted GPU tests and guest kernel

- <a id="3-tests-on-the-pc"></a>[3. Tests on the PC](gpu-kernel.md#3-tests-on-the-pc)
- <a id="4-gpuctl-the-check-on-the-phone"></a>[4. gpuctl: the check on the phone](gpu-kernel.md#4-gpuctl-the-check-on-the-phone)
- <a id="5-guest-kernel-kernelpatchesoneios-hosted"></a>[5. Guest kernel](gpu-kernel.md#5-guest-kernel-kernelpatchesoneios-hosted)
- <a id="6-not-done"></a>[6. Original bring-up gaps](gpu-kernel.md#6-original-bring-up-gaps)

### Metal plug-in build and integration history

- <a id="7-the-metal-plug-in-userlandmetal"></a>[7. The Metal plug-in](gpu-metal.md#7-the-metal-plug-in-userlandmetal)

### Native GPU host and scanout

- <a id="native-ikernel-kgsl-idle-boost"></a>[Native ikernel KGSL idle boost](gpu-native.md#native-ikernel-kgsl-idle-boost)
- <a id="native-aod-input-and-wake-latency"></a>[Native AOD input and wake latency](gpu-native.md#native-aod-input-and-wake-latency)
- <a id="radeon-air-shader-reuse-and-persistent-cache"></a>[Radeon AIR shader reuse and persistent cache](gpu-native.md#radeon-air-shader-reuse-and-persistent-cache)
- <a id="native-guest-graphics-backports"></a>[Native guest graphics backports](gpu-native.md#native-guest-graphics-backports)

### Device graphics tests and regressions

- <a id="native-android-gpu-port-15-december-2026"></a>[Native Android GPU port, 15 December 2026](gpu-measurements.md#s24-ultra-release-check-on-15-december-2026)
- <a id="s24-ultra-swap-pacing"></a>[S24 Ultra swap pacing](gpu-measurements.md#s24-ultra-swap-pacing)
- <a id="s24-ultra-release-check-on-15-december-2026"></a>[S24 Ultra release check on 15 December 2026](gpu-measurements.md#s24-ultra-release-check-on-15-december-2026)
- <a id="upright-display-on-a-sideways-panel-galaxy-z-fold5-inner-screen-issue-396"></a>[Upright display on a sideways panel](gpu-measurements.md#upright-display-on-a-sideways-panel-galaxy-z-fold5-inner-screen-issue-396)
- <a id="ikernel-maps-rendering-464-and-468"></a>[iKernel Maps rendering](gpu-measurements.md#ikernel-maps-rendering-464-and-468)
