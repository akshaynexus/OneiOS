# Boot and session guide

The [Rust host](../runtime/RUST.md) can run hosted XNU or supervise native iKernel.
Start with the installed profile, engine and build. Use [engine selection](architecture.md#engine-selection)
to interpret the configuration. Keep the existing image and data when testing a patch.

<a id="1-use"></a>

## Boot or diagnose an existing installation

| Goal | Action |
| --- | --- |
| Identify the target | Check `adb devices -l`, `oneios-tool phone status` and `oneios-tool phone sums`. For native sessions also check `oneios-tool phone ikernel status`. |
| Patch an installed component | Follow the [component and rollback table](../CLAUDE.md#existing-phone-installations). Save the affected files before staging. |
| Boot an existing installation | Run `oneios-tool phone preflight`. For hosted images run `oneios-tool phone image-check`. If the checks pass and a boot was requested, use `oneios-tool phone switch`. |
| Investigate a failed boot | Save the [session logs](agent-workflows.md#phone-diagnostics). Compare the last completed stage with the [session health reference](booter-takeover.md). Keep the current image. |
| Return to Android | Run `oneios-tool phone return` or hold both volume keys for three seconds. Confirm One UI is usable. |

A successful switch request only confirms that the phone accepted the request.
Check first-frame evidence, the behavior under test and the return to Android separately.

## Native restart

After the first frame, native iOS can request a restart. The shell waits for teardown, clears
readiness and starts the new child in the same namespace and cgroup. The watcher validates
the parent, namespace and process name before adopting its PID. Return requests take priority.
Use [session-only patches](building.md#restart-native-ios-while-one-ui-stays-stopped) for temporary tests.
The companion skips incomplete leading log lines after bursts or rotation.

<a id="2-architecture"></a>

## Architecture

| Path | Execution | Read next |
| --- | --- | --- |
| Hosted XNU | The host loads XNU into a Linux process. Host threads run vCPUs and emulate guest devices. | [Arguments and inputs](booter-options.md), [machine and loader](booter-machine.md), [virtual devices](booter-devices.md) |
| Native iKernel | The supervisor launches iKernel as a separate child and bridges hardware services. | [Session model](booter-native.md#session-model), [native runtime](native-runtime.md) |

Protect the [return to One UI](../CLAUDE.md#protect-the-return-to-one-ui) in both paths.
See [Android takeover](booter-takeover.md) for input ownership and blocked calls.
Check [shutdown and exit codes](booter-options.md#shutdown-and-exit-codes) when the session ends unexpectedly.

<a id="210-ikernel-mode-engineikernel---mode-ikernel"></a>

### Native iKernel supervisor

Check the startup line for `return-reserve=NMiB` and `realtime=on|off`.
The reserve protects the return path. Native processes use Linux memory allocation.
Hosted RAM sizing and prefault settings do not apply. See [supervisor details](booter-native.md).

### Native camera stream changes

The host validates a stream before replacing the active one. Use the
[camera protocol and fallback records](booter-native.md#native-camera-stream-changes)
to check acknowledgement, zoom and RAW16 handling.

### Native thermal and network reporting

Check the model before interpreting temperature or network counters.
The [reporting notes](booter-native.md#native-thermal-and-network-reporting) distinguish
enclosure warnings from aggregate pressure and explain the sampling interval.

### Native direct scanout on SM-S928

Check [allocator, swap pacing and queue overrides](booter-native.md#native-direct-scanout-on-sm-s928)
alongside the [frame handoff](idroid-frame-handoff.md). Home grid settings change layout only.

### iDroid features

Use the [feature table](booter-native.md#idroid-features) to interpret `ikernel-features`.
For repeated names the final setting wins.

### Opt-in iKernel pipeline warmup

Recording and replay are off by default. The [warmup procedure](booter-native.md#opt-in-ikernel-pipeline-warmup)
requires a private journal for the exact GPU, driver and guest combination.

<a id="6-tests-and-what-they-prove"></a>

## Tests and what they prove

Run the checks relevant to your change from the repository root.

```sh
(cd runtime && cargo test -p xnuloader -p xnuhost)
runtime/host-tests.sh
```

Use [the runtime build guide](building.md#4-the-runtime-xnuhost-helpers-phone-tools)
for host requirements. Unit tests cover the loader and host logic. They cannot establish
device boot, display, thermal behavior or recovery. Report untested phone changes as **not booted**.

For older measurements, see [trap costs and test coverage](booter-measurements.md).
Use [current device results](../README.md#devices) for supported configurations.
