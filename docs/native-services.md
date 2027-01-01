# Native process and network services

[Native iKernel runtime](native-runtime.md)

- [Executable UUIDs in native process queries](#executable-uuids-in-native-process-queries)
- [Settings and Bluetooth power changes on 24C69](#settings-and-bluetooth-power-changes-on-24c69)
- [Skywalk nexus controller syscalls and user-pipe channels](#skywalk-nexus-controller-syscalls-and-user-pipe-channels)
- [Native kevent delivery rates](#native-kevent-delivery-rates)
- [IPv4-mapped Network.framework connections](#ipv4-mapped-networkframework-connections)

## Executable UUIDs in native process queries

The S24 Ultra 24B156 native sign-in trace included `akd` and `adid` messages
with an all-zero UUIDText lookup. iKernel had left the main executable UUID
empty in both `PROC_PIDUNIQIDENTIFIERINFO` and `PROC_PIDT_BSDINFOWITHUNIQID`.
The loader now reads `LC_UUID` from the selected Mach-O slice. A fork inherits
that value. An exec publishes the new path and UUID together before notifying
observers, with zero for an image that lacks a valid UUID command.

## Settings and Bluetooth power changes on 24C69

On the Galaxy S24 Ultra in [#646](https://github.com/akshaynexus/OneiOS/issues/646),
RunningBoard recorded four 105-second `Preferences` process-exit watchdogs. One
main thread was waiting for a synchronous CoreBluetooth reply while
`BTSDevicesController` created the shared pairing agent. The other three were
waiting in `CBXpcConnection _sendBarrier` as Settings entered the background.
The same session recorded 17 `bluetoothd` null calls with LR `0x100318218`
after HCI initialization. These stacks identify a Bluetooth dependency in the
captured hangs. They do not establish the cause of every blank Settings screen.

The [24C69 H4 guard](hardware.md#native-bluetooth-h4-callback-on-24c69) handles
the optional callback during power-off. The loader checks the selected Mach-O
slice for an empty H4 slot at `+0x60`, a populated close slot at `+0x20` and
the exact dispatcher before changing its private mapping. The following
transport close still runs. Settings, CoreBluetooth and the watchdog keep their
normal behavior.

Each Skywalk control owns one channel reservation. A late open cannot publish
over a replacement control. On host disconnect, iKernel clears `CSM_ACTIVE`
before waking the UART reader. The mapping survives until channel close so the
reader can drain the last events. The host observes client hangup while waiting
for HAL initialization or the opening HCI Reset. A pending Reset gets the
existing 250 ms close window to complete without a duplicate command. If the
HAL refuses to queue a command, the host ends that session so the guest can
reconnect.

Run the host checks from the repository root. The H4 guard notes describe how
to include a local 24C69 executable in the loader test.

```sh
(cd runtime/ikernel && cargo test --locked --bin ikernel -- bt:: h4_callback)
(cd runtime && cargo test --locked -p xnuhost --lib ikernel_host::bt_link::)
```

Host-tested only, phone not booted. Stage both `bin/ikernel` and `bin/xnuhost`.
Check for `bt: guarded absent H4 callback (24C69)`, `bt: sk init ok` and
`bt: guest client connected; controller ready`. Toggle Bluetooth in Control
Center, confirm discovery, open and background Settings repeatedly and return
to One UI. Check for a clean `HAL closed` at disconnect, no recurring null
calls or restart loop and no further `Preferences` watchdogs.

## Skywalk nexus controller syscalls and user-pipe channels

On iOS 27.2.1 (`24B156`), `bluetoothd` creates a Skywalk user-pipe nexus when
pairing accessories such as AirPods (`_os_nexus_controller_alloc_provider_instance`
in `libsystem_kernel.dylib`). Previously iKernel did not dispatch syscalls
503..509 (`__nexus_open`, `__nexus_register`, `__nexus_deregister`,
`__nexus_create`, `__nexus_destroy`, `__nexus_get_opt`, `__nexus_set_opt`),
causing `bluetoothd` to dereference a null controller pointer and crash
repeatedly during pairing (issue #444).

`runtime/ikernel/src/skywalk_nexus.rs` implements the XNU 12377 Skywalk nexus
controller ABI for syscalls 503..509 (guarded controller fd with
`guarded_close_np` validation, provider registration, instance creation and
teardown, and option get/set) and backs `NEXUS_TYPE_USER_PIPE` channels
(both direct and user-packet-pool modes, bidirectional TX-to-RX delivery with
socketpair poll wakeups, and `nxp_reject_on_close`) through the existing
channel syscalls 510..514. Host-tested only; not yet phone-booted.

Host tests cover command bounds, both query layouts, short buffers, exec and
process slot reuse. The S24 Ultra v24 log resolved the names and executable
messages of `akd`, `adid` and `spaceattributiond`. Existing traces retain their old
UUIDs. This change supplies executable metadata only and leaves Apple Account
verification unchanged.

## Native kevent delivery rates

The native collector synchronizes a delivered knote once, when it finishes
the busy operation. This also handles a knote deleted while delivery released
the queue lock. Synchronizing it before and after that step repeated the
readiness bookkeeping on every delivery.

For sustained rates above 4096 deliveries per second, iKernel reports the
guest PID, sampled filter, last identifier and flags in `xnuhost.log` as
`ikernel: kevent high rate:`. Reports are limited to one per process per
30 seconds. The identifier belongs to the last delivery and may differ from
the most common sampled filter. This diagnostic does not establish that a
high rate is erroneous.

## IPv4-mapped Network.framework connections

Network.framework can set `SO_NECP_CLIENTUUID` before `connectx` on both
IPv4 and IPv6 TCP and UDP sockets. The registration records socket ownership.
Assignment still requires a connected socket. iKernel normalizes IPv4-mapped
endpoints before checking the selected interface and publishing the flow.
For native IPv6 flows, iKernel publishes 28-byte Darwin `sockaddr_in6`
endpoints. On Wi-Fi, the local address must still belong to `en0` and have a
routable IPv6 path. NECP's `COPY_INTERFACE` reads the Wi-Fi MTU and IPv6
route from one interface snapshot. The host tests check the exact Wi-Fi flags
both with and without an IPv6 route, so they also run on dual-stack hosts.

Run `bash runtime/ikernel/test-host.sh necp_` on Linux. The dual-stack tests
register the socket, connect to an IPv4 loopback peer and read back the
assigned endpoints. Before the fix, registration failed with Darwin error 42.
The tests also cover refused connections, recycled descriptors, fileports
and pending updates after a short read.
