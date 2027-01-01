# Hosted XNU patches

Hosted XNU runs in [xnuhost](../../../runtime/RUST.md) and uses the
[host-call ABI](../../../runtime/xnuhost/include/xnuhost/hostcall.h). Native iKernel
has a [separate implementation](../../../docs/native-runtime.md).

## Build and run

1. Check the device, selected engine and iOS build. Follow the [kernel guide](../../../docs/build/kernel.md)
   to build and prelink the matching collection.
2. Use [the series](series) to check patch order. Keep each change in a separate numbered
   patch guarded by `#if XNU_HOSTED`. Verify application against the pinned base.
3. Run `kernel/tests/host.sh`. For an authorized phone test, [back up the kernel pair](../../../CLAUDE.md#existing-phone-installations)
   and stage only the verified replacement files. Keep the existing image and user data.

## How far it boots

See [device results](../../../README.md#devices) for phone evidence. The initial QEMU
milestones and test-kernel logs below describe individual experiments. Check the build
and date before relying on a result. Run QEMU only on explicit request.

The [original monolithic patch notes](https://github.com/akshaynexus/OneiOS/blob/06aefb0ae31653b13d43756cb82443c01aa40c97/kernel/patches/oneios-hosted/README.md)
preserve the original section URLs and line numbering.

## Find a reference

| Topic | What it covers |
| --- | --- |
| [Early boot and machine layer](notes-boot.md) | Initial build, host calls, boot progress and A56 userland. |
| [Early system services and CPU patches](notes-initial.md) | Service startup, TLB behavior, fault handling and early integration gaps. |
| [Interrupts, drivers and memory](notes-drivers.md) | Timer interrupts, device drivers, real-time audio and free page reporting. |
| [Launch and scheduling records](notes-startup.md) | Launch state, diagnostics, memory, CPU migration and audio timing. |
| [Guest services and device integration](notes-services.md) | Input, camera, Bluetooth, shared regions, network, display and haptics. |
| [Job policy and resource costs](notes-overhead.md) | Job scheduling, memory pressure, diagnostics and unmapping. |
| [Device and firmware compatibility](notes-compatibility.md) | Galaxy A56, GPU and display behavior, CPU frequency and storage. |
| [Later patch records](notes-later.md) | Patch records from 0118 onward. Check the series for exact scope. |
