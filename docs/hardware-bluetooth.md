# Bluetooth controller and pairing

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Start with [native pairing](#native-ikernel-accessory-pairing). Match the controller and build before using the hosted transport notes. Advertising, discovering a peer and completing a connection are separate checks.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 4. Bluetooth

### Native iKernel accessory pairing

Boot 23 initialized the S24 Ultra's Bluetooth controller and received BLE advertisements.
The capture contains no completed accessory pairing or Bluetooth audio stream. Pair
AirPods through Settings > Bluetooth, then verify reconnect and media output separately.
Cloud pairing and the hearing service are pruned in the native firmware policy. These
services are separate from manual pairing.

The native and hosted Bluetooth paths retire connection handles when the controller
acknowledges a successful HCI reset. The Bluetooth bridge also clears its LE scan and
advertising state on successful reset. A rejected reset preserves live connections and
deferred advertising changes. In iKernel, the guest Skywalk receive filter now also
keeps accepting data on live connections until reset succeeds. Both guest H4 paths
preserve the request for repeated BLE advertisements across a rejected reset.
Host-tested only; this does not add the AirPods setup card or prove reconnection.
[Switch Bluetooth reference](https://github.com/brunostjohn/ios-on-switch-lmao/commit/ef11d78)

The [native Skywalk rings](https://github.com/tiann/iDroid/commit/93ea84aa)
publish completed packets when a later transmit slot fails. After repair
the retry starts at the failed slot. Twenty host tests covered partial
errors and delivery order. Bluetooth audio on a phone remains unverified.

### Native Bluetooth H4 callback on 24C69

The native Skywalk channel belongs to the control that opened it, even if
Android reuses a file descriptor during a power cycle. A disconnect marks
the channel inactive before waking readers. Host tests cover an old open
finishing after replacement and a disconnect before registration.
The host also [cancels interrupted initialization](native-runtime.md#settings-and-bluetooth-power-changes-on-24c69)
and ends the session if the HAL rejects a command so the next client can reconnect.

The S24 Ultra in [#646](https://github.com/akshaynexus/OneiOS/issues/646) recorded 17
`bluetoothd` null calls with link register `0x100318218`. The same fault appears in
[#645](https://github.com/akshaynexus/OneiOS/issues/645). The transport dispatcher
called an empty H4 callback after controller startup. iKernel now includes H4 in
the dispatcher's existing skip list for this one callback. The loader checks
the H4 table in the selected slice and preserves normal shutdown. If the
optional callback is implemented, the dispatcher stays unchanged. Other HCI traffic and
the hardware HAL stay on their usual path.

Host-tested against the local 24C69 executable, phone not booted. From
`runtime/ikernel`, run `ONEIOS_TEST_BLUETOOTHD_24C69=/path/to/bluetoothd cargo test --locked h4_callback`
to verify the table entry and exact dispatcher match. Stage the updated iKernel,
look for `bt: guarded absent H4 callback (24C69)` and `bt: sk init ok`, toggle
Bluetooth in Control Center and reopen Settings. Confirm discovery works and the
null call and repeated HAL restarts are gone. Settings responsiveness is unverified.

### Native Bluetooth startup without host flow control

On [the S25 FE report](https://github.com/akshaynexus/OneiOS/issues/621), twelve controller sessions
each completed 22 commands through LE Set Default Subrate (`0x207d`), then disconnected. iOS 27.3
checks Host Buffer Size next. The recording lacks the command mask, so it cannot establish why
Bluetooth disconnected or whether Bluetooth delayed SpringBoard.

When the controller advertises neither Host Buffer Size nor Set Controller To Host Flow Control,
iKernel acknowledges buffer sizing and disabling flow control locally. Enabling it returns Unsupported
Feature (`0x11`). The guest can continue without relying on unimplemented packet credits. A controller
advertising either command retains its original path. A successful reset clears the local response mode.

Host-tested with simulated controllers, not booted. Stage the updated runtime and check for `0c33*`,
`0c31*` on the local path, `bt: sk init ok`, working discovery and no repeated disconnects at command 22.

### Native Bluetooth startup and Settings on SM-S918U1

In [#469](https://github.com/akshaynexus/OneiOS/issues/469) on 24C69, Settings waited
on a CoreBluetooth XPC barrier while entering the background. RunningBoard terminated
Preferences after a 105-second exit watchdog. Before that launch, 41 Bluetooth sessions
had disconnected after 25 forwarded commands each. The recorded command list stopped
earlier, so it does not establish the last controller response or prove causality.

One command at this point in startup is Write Default Erroneous Data Reporting
(`0x0c5b`). If the controller advertises it but rejects a valid 0 or 1 with status
`0x01`, `0x11` or `0x12`, iKernel now handles the setting locally, as it does when
the controller lacks the command. A read returns the last accepted value until a
successful HCI reset. Working controllers still receive real commands. Malformed
requests, hardware faults and transient failures remain errors.

Host-tested with a simulated rejecting controller, not booted. Stage the updated
runtime and open, background and reopen Settings. Check for `bt: sk init ok` and
`bt: init ok` past command 25, and `0x0c5b rejected` only on a rejecting controller.
Verify Bluetooth discovery, no repeating `guest-cmds 25` disconnects, no Preferences
`WatchdogEvent: process-exit` and a working return to One UI.

### Native BLE duplicate-filter bypass in `APPLE_VIRTUAL` mode

In `ikernel` sessions, `bluetoothd` sees `kern.hv_vmm_present -> 1` and selects the
`APPLE_VIRTUAL` profile (`chipset 6000`) with an empty vendor-specific command table.
Hardware scan-filter offload calls (`addScanFilterByUUID` for `0xFE25`/`0xFEAA`,
`Failed to add rule`, `ADV Buffers: NO (0 buffers)`) return unsupported locally inside
`bluetoothd` without sending HCI VSCs, and `bluetoothd` falls back to unfiltered passive
LE scanning with software filtering.

Because `APPLE_VIRTUAL` has no Broadcom VSCs, `bluetoothd` never sends `0xfce2` sub-op
`0x1e` (`_BCM_OlympicAdvDuplicateFilterBypassConfig`) or per-RPA duplicate-cache eviction
VSCs, so `HciShim::dup_bypass` stayed false and `LE Set [Extended] Scan Enable`
(`0x200c`/`0x2042`) always forwarded `Filter_Duplicates = 1` to WCN785x. Strict
Bluetooth 5.x controllers deduplicate strictly by `(BD_ADDR, AdvEventType)` without
checking AD payload changes: once a nearby Apple device's `NearbyInfo`/`AirPlayTarget`
beacon was cached on an RPA, subsequent Continuity AirDrop (`0x05`) wake beacons on that
same RPA were dropped by the controller, causing `sharingd` to drop `AirDrop Bonjour Server`
with `Lost BLE device`, and Find My (`0x004C` type `0x12`) updates were similarly suppressed.

`runtime/ikernel/src/bt.rs` now clears `Filter_Duplicates` on `0x200c`/`0x2042` scan-enable
commands whenever `vsc_empty` (BTVC/VM mode) or legacy `dup_bypass` is active, letting
`bluetoothd` handle payload-aware deduplication in software. Both `runtime/ikernel/src/bt.rs`
(`SkShared::push_rx`) and `runtime/xnuhost/src/ikernel_host/bt_link.rs` (`push_rx_bounded`)
also drop LE advertising reports (`0x3e` subevents `0x02`/`0x0b`/`0x0d`) first when their
512-frame RX queues fill so advertising bursts cannot evict HCI command completions,
connection events, or ACL frames.

Host-tested only (`bt` and `bt_link` unit tests), not yet booted on the phone. Stage updated
`ikernel` and `xnuhost`, verify `bluetoothd` receives continuous AirDrop (`0x05`) and Find My
(`0x12`) advertisements across scan restarts without `Lost BLE device`, and verify AirDrop
discovery under Contacts Only and Everyone alongside `awdl0`.

### The phone [F]

- Controller: Qualcomm WCN785x, SoC name `hamilton`; DT node `bt_kiwi`, `compatible = "qcom,kiwi"` with reset and
  sw-ctrl GPIOs and five supplies (`e3q_eur_openx_w00_r09.dts` line 17875). Address: `/mnt/vendor/efs/bluetooth/bt_addr`.
- HAL: **HIDL** `android.hardware.bluetooth@1.1::IBluetoothHci/default`, init service `vendor.bluetooth-1-1-qti`
  (`vendor/bin/hw/android.hardware.bluetooth@1.1-service-qti`,
  [android_device_samsung_sm8650-common@48c66f6](https://github.com/samsung-sm8650/android_device_samsung_sm8650-common/blob/48c66f6543b31784fce4e7d23ea855897f18ce6e/proprietary-files.txt)
  line 126; running on the owner's phone). Not the AIDL HAL. It owns power, the UART and the firmware download.
- Its only client is Android's Bluetooth app, a zygote child: gone in a session, so the HAL is free [I: the HAL
  closes the controller when its client dies].
- Checked on the phone 2026-11-12: `lshal` lists `android.hardware.bluetooth@1.0::IBluetoothHci/default` and
  `@1.1::IBluetoothHci/default` (pid 1746) and `vendor.samsung.hardware.bluetooth@2.0::ISehBluetooth/default`;
  `service list` has no AIDL `android.hardware.bluetooth.IBluetoothHci`. `bt_addr` is 18 bytes of text
  (`system:bluetooth 0660`, `bluetooth_efs_file`), readable by root in init's namespace; in bringup's session of
  2026-11-12 xnuhost found the HAL 1.1 but logged `made up: /mnt/vendor/efs/bluetooth/bt_addr not read`. Cause [F]:
  the file is the 17 characters of the address and a NUL (`od -c`), and `br_bt_address` (C) took the NUL for a
  character that is not part of an address. Fixed 2026-11-12 (`hci.c`, now `hci.rs` `bt_address`: the text ends at the first NUL; a test with
  the phone's layout); not yet run on the phone.
- **Galaxy A56 (SM-A566E, Android 17, Exynos s5e8855) [F: the A56 fork's session of 2026-11-21 and our session of
  issue 73]:** the HAL is the stable **AIDL** `android.hardware.bluetooth.IBluetoothHci/default` (process
  `android.hardware.bluetooth-service.default`; `vendor.samsung.hardware.bluetooth.ISehBluetooth/default` beside it),
  registered with servicemanager on `/dev/binder`. hwservicemanager has no Bluetooth HIDL service: before the AIDL
  client, our session logged `bluetooth: no android.hardware.bluetooth@1.x::IBluetoothHci/default from
  hwservicemanager: Broken pipe` and iOS got no controller. The AIDL client of "The bridge" below is for it.

### iOS side (`drivers/bluetooth`, port of iOSPlus10 `patches/laurel/xnu/2600-laurel-bluetooth-wcn3990.patch`)

- bluetoothd's POSIX transport: kernel control `com.apple.uart.bluetooth` (`oneios_bt_ctl.c`, as is) or
  `/dev/uart.bluetooth`, `/dev/cu.bluetooth`, `/dev/btwake` (`oneios_bt_dev.c`, as is); raw H4 bytes both ways.
- `oneios_bt_h4.c` (as is): H4 framing and the answers given on the controller's behalf. bluetoothd was written for
  Broadcom chips; its vendor commands (OGF 0x3f) mean other things on a Qualcomm chip (0xfc48 baud rate, 0xfc00
  firmware download, 0xfc14 address), so each gets a Command Complete in the kernel and never reaches the WCN785x.
  The same family as the Mi A3's WCN3950, which is why the table applies unchanged [I].
- `oneios_bt_ios.c`: the transport core with its seam changed: packets go to and come from the host
  (`OB_CH_HCI`; the message type is the H4 indicator) instead of a UART. No in-band sleep bytes, no firmware, no
  rails, no speed change: the HAL does those. Power follows the client: the first client sends `OB_HCI_OPEN`, the
  host answers `OB_HCI_STATE` (ready with the address, or failed).
- `OneiOSBluetooth.cpp`: writes the address in use into the device tree's `bluetooth` nub; hides the nub when
  Bluetooth is off, so bluetoothd sees no Bluetooth instead of a transport that fails.

### The bridge (`runtime/bridges/bt`)

- `hci_hidl.rs`: a HIDL client with **no Android library** (xnuhost is static): `/dev/hwbinder` through the kernel's
  binder UAPI, `IServiceManager::get`, `initialize_1_1(callbacks)` (or `initialize` on a 1.0 service),
  `sendHciCommand/AclData/ScoData/IsoData`, and a callback object the HAL calls (events, ACL, SCO, ISO,
  `initializationComplete`, and the base methods `interfaceChain`, `interfaceDescriptor`, `ping`, ...). A death
  notification turns the state to failed. Two threads: the looper only answers the HAL's calls into us; the caller
  makes our calls (get, initialize, the sends, close) in order from a queue of up to 512 packets, so the guest's
  vCPU, which holds the bridge device's lock, never waits on a binder call, and a HAL that sends an event before its
  `sendHciCommand` returns is answered at once. No `initializationComplete` within 15 s
  (`ONEIOS_BT_INIT_TIMEOUT_MS`) is a failure with a line naming SELinux. `hci_hidl::probe()` asks for the
  service once at xnuhost's start. `ONEIOS_HWBINDER` names another binder device (the PC test).
- AIDL mode (same file, 2026-11-24; ported from the A56 fork's `bt/hci_hidl.c`, Musicalista/OneiOS-A56 `26a2276`):
  only when hwservicemanager has no HIDL HAL (the probe of the S24 Ultra, which has one, returns 11 before
  `/dev/binder` is opened, and its open and parcels are the HIDL ones as before), `probe()` asks servicemanager on
  `/dev/binder` (`ONEIOS_BINDER` names another device) with `IServiceManager.getService` (code 1) for
  `android.hardware.bluetooth.IBluetoothHci/default`, checks its descriptor (`INTERFACE_TRANSACTION`) and asks its
  version, and returns 20; `open_hidl` then speaks AIDL on the same two threads. The codes are
  FIRST_CALL_TRANSACTION + the declaration order of AOSP's `IBluetoothHci.aidl` and `IBluetoothHciCallbacks.aidl`
  (frozen version 1, `aidl_api/android.hardware.bluetooth/1`, checked against AOSP main 2026-11-24): `close` 1,
  `initialize` 2, `sendAclData` 3, `sendHciCommand` 4, `sendIsoData` 5, `sendScoData` 6; callbacks
  `aclDataReceived` 1, `hciEventReceived` 2, `initializationComplete` 3 (`Status`, an int: 0 = SUCCESS),
  `isoDataReceived` 4, `scoDataReceived` 5. Our callback object (`aidl::Parcel::put_local`: VINTF stability 0x3f, as
  a VINTF HAL requires) also answers the descriptor, ping, `getInterfaceVersion` (1) and `getInterfaceHash`
  (`f0eb2eb6...`, version 1's). The token's header is `SYST` (a stable-AIDL HAL on libbinder_ndk runs the system
  libbinder, an LLNDK library); a HAL that refuses it (BAD_TYPE or PERMISSION_DENIED) gets `initialize` once more
  with `VNDR`, and every later call uses the header it took. A send parcel may be 64 KiB (`aidl::Parcel::set_limit`;
  a byte[] is in the parcel, not a scatter buffer). Parcels: `bt/aidl_parcel.rs`. The fork's version and hash codes
  (0x00fffffe, 0x00fffffd) were off by one; ours are libbinder's (0x00ffffff, 0x00fffffe). Log lines:
  `bluetooth: the AIDL HAL android.hardware.bluetooth.IBluetoothHci/default (version N) on servicemanager: no HIDL
  HAL on hwservicemanager (WHY)` at the probe, xnuhost's `bluetooth: on: the phone's controller through its HAL
  (AIDL), address ...`, then at bluetoothd's open `bluetooth: HAL AIDL (version N, token header SYST) found,
  initialising ...` and `bluetooth: HAL initialisation complete: the controller is on (status 0)`. With neither HAL:
  one line naming both, `bluetooth: no Bluetooth HAL: no android.hardware.bluetooth@1.x::IBluetoothHci/default from
  hwservicemanager (WHY), no android.hardware.bluetooth.IBluetoothHci/default from servicemanager (WHY)`.
  `bluetooth=hidl` (no probe) always opens the HIDL HAL: on an A56 use the default `bluetooth=auto`. Host-tested
  (`test_hidl_binder`'s AIDL scenarios, below); not run on an A56.
- AIDL takeover of a HAL that still holds Android's client (same file, 2026-11-29; ported from SuperManzDev/OneiOS
  `63272210`, `bt/hci_hidl.c`; AIDL only: the S24 Ultra's HIDL 1.1 path is not changed). The AIDL HAL serves one
  HCI client; at the switch Android's Bluetooth process is gone (zygote stopped) before the HAL may have handled its
  binder death, and then answers our `initialize` with `initializationComplete(ALREADY_INITIALIZED)` (Status 1).
  Two parts: (1) every open calls `close()` first (idempotent in the stable AIDL HAL), with the `SYST` header, then
  `VNDR` when the HAL refuses that token; the header it took is the one `initialize` and every later call use (a
  close that fails otherwise is logged, `bluetooth: AIDL ownership: close before initialize failed: WHY (initialising
  anyway)`, and the open goes on; `initialize`'s own `SYST`-then-`VNDR` try stays for that case). Line: `bluetooth:
  AIDL ownership: any previous client's session closed (token header SYST)`. (2) An `ALREADY_INITIALIZED` that was
  waited for is answered first (the HAL waits for that reply), then one more `close` and open are queued for the
  caller thread: `bluetooth: HAL still had the previous AIDL client (status 1, ALREADY_INITIALIZED): closing it and
  initialising once more`. One retry per open of the guest's: a second `ALREADY_INITIALIZED` fails the controller
  (`bluetooth: HAL initialisation failed (status 1)`), never a loop; bluetoothd's next open gets its one retry
  again. Host-tested (`test_hidl_binder`'s AIDL `Stale` and `Busy` scenarios, and `bt::hci_hidl`
  `already_initialized_retried_once`); not run on an AIDL phone.
- `devices/bridge_dev.rs`: an `OB_HCI_OPEN` while the controller is failed (the HAL died or never finished) closes it and
  opens it again, so a new bluetoothd client starts over.
- `hidl_parcel.rs` (on `hal/hidl.rs`, `hal/binder.rs`): the parcels (interface token, `hidl_string`, `hidl_vec<uint8_t>` as scatter-gather buffer
  objects, strong binders). Unit-tested byte for byte; the transaction codes are the HIDL order of the methods.
- `hci.rs`: packet length checks both ways, the state, the address file. It logs `bluetooth: the controller hears
  devices: N report(s) so far (LE advertising|inquiry result)` for the first report and for each power of two after
  it: a scan of bluetoothd's that finds devices can be read in xnuhost's log (2026-11-12; not yet seen on the phone).

### First session with the HAL bridge on (prelink's session 2, 2026-11-12) and what 24A446's bluetoothd opens

- xnuhost: `bluetooth: on: the phone's controller through its HAL 1.1, address a4:a4:90:4a:53:2f`: the real address
  (the fix of `81c4e5d` works). Guest: `ONEIOS BT: on: ...`. bluetoothd ran. **Nothing opened the transport**: no
  `ONEIOS BT: ios: client ... connected` line, so the HAL was never opened either.
- **Why [F, 24A446's `/usr/sbin/bluetoothd`, disassembled]:** this bluetoothd does not read and write a serial node.
  Its transports by `transport-encoding`: 0 USB, 1 H4, 2 H4DS, 3 H4BC, 4 H5, 5 BCSP (refused), 6 APPLEBT, 7 PCIE
  Skywalk, 8 PCIE SRS, 9 APPLE PCIE, 10 virtual (the boot argument `bt-transport-override` replaces it). Its UART
  transport opens `/dev/btwake`, then the **kernel control `com.apple.uart.sk.bluetooth`** (`CTLIOCGINFO`,
  `connect`), sets a channel specification and asks for a channel UUID through it (`IOAOSSKYSETCHANNELSPEC`,
  `IOAOSSKYGETCHANNELUUID`), and moves the bytes over a **Skywalk channel** (`os_channel_create`, `os_channel_sync`;
  its lines say `BM3UART`). `/dev/cu.bluetooth` and `/dev/uart.bluetooth` are only looked at in `main` (do they
  exist: "is there Bluetooth on this device"), and that look is skipped in a virtual machine. The driver here offers
  the transports of iOS 16 (the control `com.apple.uart.bluetooth` and the two serial nodes), which this bluetoothd
  never opens. UniXNU's port of the same OS build carries H4 to bluetoothd through that Skywalk pipe ("UART.SK",
  [UniXNU/QcaBluetooth](https://github.com/UniXNU/QcaBluetooth) `qbt_transport`), with `transport-encoding` 1.
- So Bluetooth needs the Skywalk UART pipe in the guest, with the host bridge under it as it is. **Written
  2026-11-12, not yet run**: `drivers/bluetooth/oneios_bt_sk.c`, after UniXNU/QcaBluetooth `986d631`
  `src/qbt_transport.c` (APSL-2.0), which carries H4 to this same bluetoothd: the kernel control
  `com.apple.uart.sk.bluetooth` (options `IOAOSSKYSETCHANNELSPEC` 0x800c5414, the spec 0x400c5413, the channel UUID
  0x40105412, the 64-bit termios 0x80487414 and 0x40487413), a kernel pipe nexus bound to the client's pid, and the
  two sync callbacks: bluetoothd's packets go into an 8 KiB FIFO that the core's pump thread hands to the H4 core
  (framing, the answers on the controller's behalf, the bridge to the host), and the core's queued bytes fill the
  receive ring. Connecting the control is the core's "client connected": the host opens the HAL then.
  `transport-encoding` is 1 now (plain H4, what UniXNU gives this bluetoothd over the pipe; bluetoothd's boot
  argument `bt-transport-override=3` tries H4BC).
- **What is not known [U]:** how far the unchanged bluetoothd goes on a Qualcomm controller. UniXNU does not run
  it unchanged: its adapter (`native-ios27.md`) patches this very binary so that every product gets the plain
  controller type with no vendor operations, the virtual machine check says no, scans use the extended commands
  (0x2041, 0x2042: the WCN7850 refuses the legacy ones once extended advertising was used), and capabilities follow
  the controller's own reports. Here the kernel answers the vendor commands bluetoothd sends (the table of
  `oneios_bt_h4.c`, made for iOS 16) and `/defaults/vmm-present` makes bluetoothd skip its chip initialisation. The
  first boot's `ONEIOS BT: bluetoothd: command 0x....` lines say which command it stops at.
- Expected lines, in order, when Bluetooth is turned on in iOS (since 2026-11-13 after `ONEIOS BT: transport up N ms
  after the start: ...` at the root mount, and bluetoothd's `oneios-iokit:` lookups of 0062): `ONEIOS BT: dev:
  bluetoothd[N] opens /dev/btwake: 0`, `oneios-iokit: bluetoothd[N] kernel control "com.apple.uart.sk.bluetooth" -> id
  N`, `sk: bluetoothd[N] connects to com.apple.uart.sk.bluetooth: 0`, `ios: client Skywalk pipe connected`, xnuhost
  `bluetooth: HAL 1.1 found, initialising`, `bluetooth: HAL initialisation complete`, `ONEIOS BT: host: controller
  ready, address ..`, `sk: channel of 2048-byte buffers, N/N slots for pid N: 0`, `sk: bluetoothd's channel is
  connected`, `bluetoothd: command 0x0c03` (HCI Reset), `controller: Command Complete for 0x0c03, status 0x00`, and
  with a scan xnuhost's `bluetooth: the controller hears devices: N report(s)`.
- The driver now logs who opens which node and how it went (`ONEIOS BT: dev: NAME[PID] opens /dev/...: error`), the
  first 40 commands of a client with the ones it answers itself (`bluetoothd: command 0x....`), and the controller's
  first 40 events (`controller: Command Complete for 0x...., status ..`).

### bluetoothd finds our transport and never powers the stack (fixbt, 2026-11-13)

- **The phone (2026-11-12 23:45, main ea06d46, and the Mac session of 2026-11-13 10:5x, main c1223f8):** only the
  `on` lines of xnuhost and the guest; no `ONEIOS BT: dev:`, `sk:` or `ios:` line, so bluetoothd never opened even
  `/dev/btwake`, the first step of its UART transport's open; Settings' Bluetooth switch does not turn on.
- **On the PC with a stand-in controller (`bluetooth=sim`, hosted 0062, 2026-11-13, proven):** bluetoothd finds
  our node and picks our transport. Kernel (`oneios-iokit:`): `match {IONameMatch=bluetooth ...} -> IOPlatformDevice
  "bluetooth"`, `property "local-mac-address" (IODeviceTree, recursive) ... -> found`, later `property
  "transport-encoding" (IODeviceTree, recursive) of IOPlatformDevice "bluetooth" -> found`, the key store and
  `IOPMrootDomain` opened, `/product` read (`boot-ios-diagnostics`, `product-id`: not found). iOS's log
  (`oneios-tool ioslog show data.img --proc bluetoothd`): `marconi-bt: Unable to match bluetooth service in device
  tree` (it asks for `marconi-bt` first, then `bluetooth`), `Bluetooth is running inside a Virtual Machine, so
  skipping check for Bluetooth available`, `DeviceTree transport = 0x00000001`, `HCI Transport is set to H4`,
  `Warning: BT driver=0x...`. So the device-tree side is right: H4 is the transport whose driver ("POSIX" in its
  strings) opens `/dev/btwake` and `com.apple.uart.sk.bluetooth` (`oneios_bt_sk.c`).
- **What does not happen (PC, proven; phone, the same lines missing):** bluetoothd opens its transport only when it
  starts its stack at power on; its log lines for that are `Beginning asynchronous power init`, `Default power state
  : N`, `Beginning asynchronous power on`, `Bluetooth is running inside a Virtual Machine, so skipping chip
  initialization`, `Starting up StackManager`, `Starting bluetooth core stack`. None of them came in 13 minutes of
  bluetoothd on the PC (nor in the PC boot of 2026-11-12, Bluetooth off), and its own line says `fStackStarted:0`
  (and on a fresh Data store `BuddyHasNotCompleted:1`). [I] bluetoothd's power manager is never started, so nothing
  reaches the transport; what starts it is not known yet. Not the transport, the node or the HAL: those are found or
  never asked for.
- iPhone18,2's own device tree (`devicetree.bin` of the kernel inputs): `/arm-io/bluetooth` with
  `transport-encoding` 9 (APPLE PCIE) and `local-mac-address` from syscfg; ours is `/bluetooth`, encoding 1, which
  bluetoothd reads as above.
- **PC stall, not fixed (corrected 2026-11-13 afternoon):** some qemu boots never get their root device: APFS's start
  waits for the `IOBSD` resource while `IOResources` stays busy (AppleImage4, AMFI and AppleLockdownMode wait in their
  starts for services that come later: `IOAESAccelerator`, `sep-endpoint,scrd`/`AppleCredentialManager`,
  `AppleSEPManager`), with `/defaults` and the APFS media busy in the `oneios-iobusy:` lines; seen with
  `hosted_dump_threads=1`. With the Bluetooth driver on: 3 stalls in 3 boots before the change below, then 1 boot that
  mounted, then the same day 1 stall and, in a retry loop, 1 that mounted. With `oneios_bt=0` or no bridge: 2 of 2
  booted. So the driver's transport now starting after the root mount (`ONEIOS BT: transport up N ms after the start:
  ...`) is kept (nothing needs it earlier), but it did not remove the stall; [I] a timing race in the kernel's
  early matching that the driver start's timing makes likelier. The phone never showed it. For a PC test: boot again
  when `Waiting on <dict ...BBA627F7...>` is not followed by `BSD root` within about 90 s.

### The phone's iOS log (Mac session 2026-11-13 10:5x, main c1223f8) and what is next

- bluetoothd, in this order: `marconi-bt: Not a valid MAC address (all 00s)`, `marconi-bt: Unable to match bluetooth
  service in device tree`, `DeviceTree transport = 0x00000001`, `HCI Transport is set to H4`, `Warning: BT driver=...`,
  **`Beginning asynchronous power init`**, `Bluetooth is running inside a Virtual Machine, so skipping chip
  initialization`, then 32 times `Power state changed. PowerState:3 managerState:2` and 55 times `Returning bluetooth
  power state: FFFFFFFFDEADBEEF`. SpringBoard's and Preferences' sessions: `is turning power on for module Bluetooth`,
  `GetControllerInfo: BlSt PoweredOff, Chip APPLE_VIRTUAL, HCIT UART`, `fStackStarted:0`. No `/dev/btwake` open, no
  StackManager line. On the phone power init begins (it did not in the PC boots, which never got that far: the PC's
  SpringBoard did not ask within the runs) and never finishes.
- **The all-zero MAC is not ours [F]:** bluetoothd asks for a service named `marconi-bt` first (an Apple chip's node we
  do not have), logs zeros for it, then asks for `bluetooth`. On the PC the same two `marconi-bt:` lines come, and
  0062 shows `property "local-mac-address" (IODeviceTree, recursive) of IOPlatformDevice "bluetooth" -> found`, with no
  `bluetooth: Not a valid MAC address` line. The phone's next boot's `oneios-iokit:` lines confirm it.
- **Power init fails on the virtual-machine path [F since 2026-11-15, read in 24A446's bluetoothd: next section]:**
  with `vmm-present` bluetoothd takes chip `APPLE_VIRTUAL`, and its chip initialisation in a VM succeeds only when the
  transport is 10; with H4 (1) it fails and power init sets PowerState 3, the line above.
- **Tried and dropped (2026-11-14): hiding the VM from bluetoothd** with `owner-hide-vmm=bluetoothd,BlueTool` (the
  kernel's per-process `kern.hv_vmm_present` switch of Droid-VM-UniXNU's `zzyd-owner-hide-vmm.patch`). bluetoothd then
  leaves the virtual-controller path and **crashes at its start, in a loop** [F]: on the phone (main 9f6dc38) 18 pids in
  one boot, then launchd's 1200 s throttle; on the PC (`bluetooth=sim`) the same, a new pid every few seconds, each one
  right after its first device-tree reads. Without the hide (c1223f8, and every PC boot before) it runs as one pid.
  The non-VM path expects Apple's own Bluetooth chip and its bring-up (UniXNU runs this bluetoothd only with a patched
  binary and its own library, `native-ios27.md`); the project does not change Apple's binaries, so **the VM path stays**
  and its power init is what to fix. Never put bluetoothd in `owner-hide-vmm`: no default does, and xnuhost now says
  so in its log when the boot arguments do (`boot arguments: owner-hide-vmm names bluetoothd: ...`).
- **Tried on the phone (main 3233fed, 2026-11-15) and a dead end: the VM path's own transport**,
  `bt-transport-override=10`. The virtual transport is a simulated controller inside bluetoothd's own process, not a
  service to publish: next section. Do not use it; xnuhost now says so in its log when the boot arguments carry it.
- **0062 now also says how a process saw the VM:** `oneios-iokit: bluetoothd[N] sysctl kern.hv_vmm_present -> 1 (a
  virtual machine)` or `-> 0 (the virtual machine hidden by owner-hide-vmm)` (kernel.kc bc81badb, built, not yet in a
  boot).
- **What the next phone boot must check:** in xnuhost.log the `oneios-iokit: bluetoothd[...]` and `oneios-iokit:
  BlueTool[...]` lines (what it looks up, whether a `kernel control "com.apple.uart.sk.bluetooth"` lookup ever comes);
  in iOS's log `oneios-tool ioslog show data.img --proc bluetoothd --grep "power|Power|chip|Chip|Virtual|BlueTool|OLYHAL|HWIdentifiers|StackManager|core stack|transport|MAC"`
  and `--proc BlueTool`.

### The virtual transport is bluetoothd's own (fix-bt-virtual, 2026-11-15)

The phone session of main 3233fed (2026-11-15) had `bt-transport-override=10` and no `owner-hide-vmm`: no crash loop,
but Bluetooth never powered on. bluetoothd[73] `exited due to exit(1), ran for 56223ms`, then pids 168, 190, 245; 42
`Returning bluetooth power state: FFFFFFFFFFFFFFFF`, 17 `... FFFFFFFFCAFEBABE`, 51 `manager state not powered on`; 128
`BTVirtual transport send packet type: 0x00000001`, 128 `-[BTVCPacketControl didSendPacket:error:] no completion
function`, 116 `send HCI event to virtual transport size 6`; no `.ips`. Read in 24A446's `/usr/sbin/bluetoothd` on the
PC (`oneios-tool image apfs-copy` from `os.img`, `llvm-objdump -d`, the `adrp`/`add` pairs matched to its strings; the
addresses are the binary's, unslid):

- **Transport 10 never leaves bluetoothd's process [F].** `BTVirtualTransportRegisterCBs` (0x1003c42a0) stores five
  callbacks, and `BTVirtual transport init` (0x1003c4384) creates its HCI, ACL and LMP transports through them. Its
  only caller (0x100899d78, logged `registerCallbacks`) hands it bluetoothd's own `TransportCreate`, `TransportFree`
  and `TransportWrite` (0x100899e00 on); `TransportWrite` (0x10089a3d4) sends the packet, by `objc_msgSend`, to a
  `BTVCHciManager` that bluetoothd allocates itself (0x100899d2c): `-[BTVCHciManager
  transportWriteCmd:length:amountWritten:dtor:]`. That object is a simulated LE controller ("BTVC", sources
  `MobileBluetooth_base/Server/Platforms/Darwin/VirtualController/`): `handleHciCmd: opCode 0x%04X`,
  `handleHciResetCmd`, `handleHciReadLocalVerInfoCmd`, ... `handleHciLeExtendedCreateConnectionCmd`, and its events go
  back with `%s send HCI event to virtual transport size %d`. Its "radio" is Bonjour (`_btvc._tcp`,
  `BTVCBonjourService`) to other virtual devices. So there is no IOKit service, kernel control or XPC service to publish:
  the 128 commands and the 6-byte events (a Command Complete with only a status: Reset, Set Event Mask, LE Set Event
  Mask, the filter accept list, ...) are bluetoothd talking to itself, and nothing reaches `drivers/bluetooth`, the
  bridge or the phone's controller. A boot with it has no `oneios-iokit: bluetoothd[...] kernel control
  "com.apple.uart.sk.bluetooth"` line and no `ONEIOS BT: dev:`, `sk:` or `ios:` line.
- **"no completion function" is not a missing answer [F].** `-[BTVCPacketControl didSendPacket:error:]` (0x1006f08xx)
  logs `%s completion function` and calls the block when the packet was queued with one, and `%s no completion
  function` when it was queued with none: BTVC's own pacing of its own packets. Nothing outside is asked for a
  completion, a credit or a Number of Completed Packets.
- **In a VM only transport 10 powers on [F].** The chip initialisation of power init (0x10062941c) asks whether it runs
  in a VM; if so it logs `Bluetooth is running inside a Virtual Machine, so skipping chip initialization` and returns
  `transport == 10` (0x1006294b4: the transport is the device tree's `transport-encoding`, or the boot argument's,
  kept at 0x100c1ce28 by 0x10030901c). Power init (0x100628730) sets PowerState 3 when that is false. So with
  `/defaults/vmm-present` and H4 (1), power init always fails before any transport is opened: the c1223f8 session's
  `PowerState:3 managerState:2` and no `/dev/btwake` open. The VM answer is `kern.hv_vmm_present`, read once and kept
  (0x10056a164); four places use it: `main`'s check for `/dev/cu.bluetooth` (skipped), the chip factory (chip
  `APPLE_VIRTUAL`), this chip initialisation, and CloudPairing.
- **So an unchanged 24A446 bluetoothd cannot reach the phone's controller while it sees a VM**: transport 10 is its own
  simulation, every other transport fails power init. With the VM hidden (`owner-hide-vmm`) it crashes at its start
  (above). [I, from the code and the crash's address] The chip factory (0x10050a08c) picks the chip by the environment
  (`BT_CHIP=ACI BT`: chip 2000), by transport 9 (APPLE PCIE: chip 3000), by the VM (chip 6000, `APPLE_VIRTUAL`), or by
  the product's type (`MGIsDeviceOneOfType`, a table of products); none matches transport 1 on iPhone18,2 (whose own
  tree says transport 9, so it is not in the table), the factory logs the fault `Unknown platform 0x%08x detected` and
  leaves the chip null, and the chip's field at 0x350 (read right after `getChip()`, 0x1000071f0, in many places) is
  the `SIGSEGV at 0x350` of the 9f6dc38 session. The fault line in that session's iOS log would prove it.
- **The exit(1) [F for the paths, U for which one].** bluetoothd calls `_exit(1)` in two places: its fatal-error path,
  which first logs `Bluetooth error - restarting { build=release, reason=%d, context="%s" }`, and the chip
  initialisation's restart (`timed out booting the chip, restarting`, `hardware is unhealthy, restarting`, `Unknown
  platform/chipset/manufacturer combination, restarting`). Fatal errors with BTVC's code among their callers: `Filter
  Accept List add error`, `... remove error`, `... clear error`, `Policy enforcement timeout`, `BT VSC init failed`.
  Which one ended pid 73 after 56 s is in 3233fed's iOS log: `oneios-tool ioslog show data.img --proc bluetoothd
  --grep "Bluetooth error - restarting|restarting|Filter Accept List|Policy enforcement|VSC init|Unknown platform"`.
  It does not matter for the controller: transport 10 is not a way to it.
- **Nothing of ours stays busy for the next bluetoothd [F, from the code].** In a transport-10 boot nothing of ours is
  opened (no control, no node; the HAL stays closed). With H4 a client's disconnect (`sk_ctl_disconnect`,
  `ctl_disconnect`, the nodes' close) frees the core's client slot, destroys the Skywalk pipe and closes the HAL
  (`obt_ios_release`); a new pid connects to a free slot, and a failed controller is opened again by the bridge.
- **Fixed in our code:** (1) `oneios_bt_ios.c`'s pump thread woke every 20 ms from the root mount to the end of the
  session with no client and nothing queued (50 wakeups a second of a vCPU, in every session, and with the VM
  visible bluetoothd never connects). It now sleeps until it is kicked (a packet for the client, bluetoothd's bytes in
  the Skywalk FIFO, `ctl_rcvd`'s room again, which kicks it now) and looks every 20 ms only while bytes wait for the
  client. (2) xnuhost logs `boot arguments: bt-transport-override=10 gives bluetoothd its own simulated controller, in
  its own process: nothing reaches the phone's controller (docs/hardware.md 4); take it out` (read as bluetoothd reads
  it: any word that contains the name, the value after its `=`, under 13, the last word wins; host-tested).
- **PC boot (2026-11-15, kernel.kc 7261a00b from xnu.macho 948bb412 with both fixes; `--set bluetooth=sim`,
  `bt-transport-override=10`; stopped after 27 minutes):** xnuhost logged the new `boot arguments:
  bt-transport-override=10 ...` error line; the root mounted on the first try; `ONEIOS BT: on: ...` and `ONEIOS BT:
  transport up 2620 ms after the start: ...` as before. bluetoothd[75] (one pid for the whole run): `transport override
  from boot-arg: 10`, `HCI Transport is set to virtual`, `fStackStarted:0`; its `oneios-iokit:` lines are the device
  tree (`marconi-bt`, `bluetooth`, `local-mac-address`, `transport-encoding`), the key store, `IOPMrootDomain`,
  `/product` and `kern.hv_vmm_present -> 1`, with **no kernel control lookup** and no `ONEIOS BT: dev:`, `sk:` or
  `ios:` line. As in every PC boot so far nothing asked bluetoothd to power on (no `Beginning asynchronous power init`),
  so neither a power-on nor the phone's exit(1) can be seen on the PC; a power on would run BTVC, not the stand-in
  controller.
- **What would reach the controller (2026-11-15) [superseded 2026-11-23]:** a chip for transport 1 outside the VM
  (`BT_CHIP=ACI BT` with the VM hidden, or transport 9). Not needed: the next section keeps the VM and transport 10 for
  the power init and moves only the HCI transport, by bluetoothd's own `BT_HCI_TRANSPORT`.
- **The next phone session (2026-11-15):** take `bt-transport-override=10` out of `xnuhost.conf` (done; the
  2026-11-22 sessions have none) and keep `owner-hide-vmm` without bluetoothd.

### Bluetooth powers on: transport 10 for the power init, `BT_HCI_TRANSPORT` for the HCI (fix-ios-bluetooth-power, 2026-11-23)

The owner's request (2026-11-22): Bluetooth must work in iOS sessions; it is also the first thing AirDrop needs
(section 4a). **Fixed in our code; host-tested and built, not yet booted on the phone.**

**What the sessions of 2026-11-22 show [F]** (iOS's logs `out/session-logs/2026-11-22/s8-ioslog/ioslog.txt` and
`s9b-ioslog/ioslog.txt`, xnuhost's `kbd-debug/xnuhost-s9.log`):

- The host side works. xnuhost: `bluetooth: on: the phone's controller through its HAL 1.1, address
  a4:a4:90:4a:53:2f` (the HAL is the HIDL 1.1 one of section 4, so the AIDL client ported from the A56 fork on
  2026-11-24 is never reached on this phone). Guest: `ONEIOS BRIDGE: on: ... channels 0x77 (... 4 Bluetooth)`, `ONEIOS BT: on: ...`, `ONEIOS BT:
  transport up 300 ms after the start: control com.apple.uart.sk.bluetooth ...`.
- bluetoothd never opens it. bluetoothd[75]: `DeviceTree transport = 0x00000001`, `HCI Transport is set to H4`,
  `Beginning asynchronous power init`, `Bluetooth is running inside a Virtual Machine, so skipping chip
  initialization`, then 11 times `Power state changed. PowerState:3 managerState:2` (34 times in s9b) and
  `GetControllerInfo: BlSt PoweredOff, ... Chip APPLE_VIRTUAL, ... HCIT UART`, `fStackStarted:0`. Its 0062 lines end
  at `kern.hv_vmm_present -> 1` and `transport-encoding -> found`: no `kernel control "com.apple.uart.sk.bluetooth"`
  lookup, no `ONEIOS BT: ios:`, `sk:` or `dev:` line. sharingd: `AirDrop not ready: wifi=..., bluetooth=...`.
- That is the failure the section above explains: in a VM the chip initialisation returns `transport == 10`, so with
  H4 (1) power init sets PowerState 3 before any transport is opened.

**The way out, read in 24A446's `/usr/sbin/bluetoothd` [F]** (`oneios-tool image apfs-copy out/image/24A446/os.img
/usr/sbin/bluetoothd`, `llvm-objdump -d`, `ipsw macho dump` and `ipsw class-dump --re`; unslid addresses):

- The transport number (0x100c1ce28, read through 0x1000aa348) is compared with 10 in two places only: the chip
  initialisation of power init (0x1006294b8) and the HCI transport choice (0x10036f9ac, a switch: 1 H4, 2 H4DS, 3
  H4BC, ..., 10 virtual). Its other readers test 3, 6, 7, 8 or 9, or report it (`setHciTransportType:`, the
  controller info's `HCIT`).
- The HCI transport choice (0x10036f8ac) first calls `getenv("BT_HCI_TRANSPORT")`. When it is set, it is split at
  `:` (`strtok`): the first name is looked up in the transport table (0x100ba7c28: `USB`, `H4DS`, `H4BC`, `H4`, `H5`,
  `APPLEBT`, `VIRT`, `PCIE`, `PCIESW`, `PCIESUN`, `APPLEPCIE`), the second in the driver table (0x100ba7c90: `USB`,
  `POSIX`, `APPLEBT`, `VIRT`, `PCIE`, `PCIESW`, `PCIESUN`, `APPLEPCIE`; with no second name the first is looked up
  there), a third is kept as the driver's device path (`strdup`). The number is not read on that path.
  `H4:POSIX` gives exactly the pair the device tree's 1 gives (transport `H4` 0x100c1c460, driver `POSIX`
  0x100c1c360, no device path): the driver that opens `/dev/btwake` and the kernel control
  `com.apple.uart.sk.bluetooth`. A name it does not know logs `FATAL ERROR - HCI Transport %s could not be matched`.
- bluetoothd reads four environment variables: `BT_HCI_TRANSPORT`, `BT_CHIP`, `BT_BAUDRATE`, `BT_DEVICE_ADDRESS`
  (and `HOME`). Its launchd job (in the sealed root's `System/Library/xpc/launchd.plist`) sets only
  `OS_ACTIVITY_ENABLE_DYNAMIC`, so the variable has to come from the kernel.
- So bluetoothd keeps chip `APPLE_VIRTUAL` (the VM) and transport number 10 (power init passes), and talks H4 to our
  transport. What `APPLE_VIRTUAL` sends after that was written against BTVC, bluetoothd's own virtual controller
  (`-[BTVCHciManager handleHciCommand:params:length:]` 0x100467418): BTVC handles the standard commands one by one,
  0xfc06 (Write BD_ADDR) and three Apple vendor commands (0xfeb0, 0xfeff, 0xffc7: filter accept list, LE IRK, its
  test), and answers **every other command, vendor commands included, with Command Complete, status 0, no return
  parameters** (`handleHciCmdDefault:` 0x1004676f4 -> `_sendHciCommandCompleteEvent:status:params:length:` with 0, 0,
  0). Vendor commands never reach the phone's Qualcomm controller (`oneios_bt_h4.c`), so in this mode the kernel answers
  them as BTVC does.

**The fix (kernel only; xnuhost still publishes 1, the loader is unchanged):**

- `drivers/bluetooth/oneios_bt.c` (`hci_env`), when the host serves a controller: the nub's `transport-encoding` 1 ->
  10 (`OneiOSBluetooth.cpp` `oneios_bt_adt_transport`), `oneios_bluetoothd_env` = `BT_HCI_TRANSPORT=H4:POSIX`
  (`oneios_bt_env.h`, which checks a value against bluetoothd's two tables), and every new client's answers in the
  BTVC mode (`obt_shim.vsc_empty`: each vendor command Command Complete, status 0, no parameters). One line:
  `ONEIOS BT: bluetoothd: transport-encoding 1 -> 10 (its power init in a VM) and BT_HCI_TRANSPORT=H4:POSIX at its
  start (...)`.
- `kernel/patches/oneios-hosted/0087-bluetoothd-hci-transport.patch` (`kern_exec.c`): at each exec of
  `/usr/sbin/bluetoothd` the variable is added to its environment, unless its environment names `BT_HCI_TRANSPORT`
  already (then that one is kept and said). One line per exec: `oneios-bt: bluetoothd gets BT_HCI_TRANSPORT=H4:POSIX`.
- Boot argument `oneios-bt-hci`: `0` is the old way (transport-encoding as published, no variable, the iOS 16 answer
  table); `TRANSPORT:DRIVER[:/dev/...]` tries another pair of bluetoothd's (for example `H4BC:POSIX`); a value it would
  not match is replaced by the default and said so.
- xnuhost: `bt-transport-override=N` with N other than 10 now gets the error line (power init fails), 10 an
  information line (it is what the driver gives already).
- Kept as they were: the HAL bridge, the Skywalk pipe, `/defaults/vmm-present`, `owner-hide-vmm` without
  bluetoothd. A kernel with 0087 and an older runtime work together (xnuhost's tree is not changed); a kernel without
  0087 is the state before.

**Tested:** `drivers/tests/host.sh` (new `bluetooth/test_bt_env.c`: the variable for each boot-argument value, the
names bluetoothd would refuse, the longest value; the vendor answers in both modes); the kernel build and prelink
(`kernel/patches/oneios-hosted/README.md`, "0087": `out/kernel/bt-24A446/kernel.kc`, sha256 `68b6317f2bc96f56...`, audit 0
failures, stubs-check 666 good); `runtime/host-tests.sh` (xnuhost's warning). Not booted on the phone or the PC yet.

**What is not known [U]:** how far bluetoothd's stack gets on the real controller after power on. The first boot's
`ONEIOS BT: bluetoothd: command 0x....` lines (the first 40 of a client, `answered here` for the vendor ones) and
iOS's log say where it stops; `Bluetooth error - restarting { ... reason=%d ... }` would be a fatal error of the
stack (for example `Filter Accept List add error`, `BT VSC init failed`).

**The phone check** (stage `kernel.kc` and `kernel.kc.hashes`; nothing else changes):

1. `xnuhost.log`, in this order: `ONEIOS BT: on: ...`, `ONEIOS BT: bluetoothd: transport-encoding 1 -> 10 ... and
   BT_HCI_TRANSPORT=H4:POSIX ...`, `oneios-bt: bluetoothd gets BT_HCI_TRANSPORT=H4:POSIX`, `oneios-iokit:
   bluetoothd[N] kernel control "com.apple.uart.sk.bluetooth" -> id N`, `ONEIOS BT: ios: client Skywalk pipe
   connected`, xnuhost `bluetooth: HAL 1.1 found, initialising` and `bluetooth: HAL initialisation complete`,
   `ONEIOS BT: bluetoothd: command 0x0c03` (Reset), and with a scan `bluetooth: the controller hears devices: N
   report(s)`.
2. `oneios-tool phone pull-log DIR`, then `oneios-tool ioslog show DIR/... --proc bluetoothd --grep
   "Searching for|HCI Transport|power|Power|StackManager|core stack|BlSt|restarting|FATAL"`: `Searching for transport:
   "H4"`, `Searching for driver: "POSIX"`, no `PowerState:3`, `Starting up StackManager`, `Starting bluetooth core
   stack`, `GetControllerInfo: BlSt PoweredOn`, `fStackStarted:1`; a BLE scan (`LeDeviceManager` scan lines, devices
   found).
3. Settings > Bluetooth shows on and lists devices nearby; Control Center's AirDrop toggle switches (sharingd's `AirDrop
   not ready` no longer for Bluetooth; AirDrop itself still needs `awdl0`, section 4a).

### iOS 16.5's bluetoothd on the Galaxy A56: no chip without a product (fix/a56-ios16-faults, 2026-11-24)

**The fault [F]** (OneiOS issue 73, the A56's boot of 2026-11-24 21:47, v0.1.24): 29 bluetoothd crashes, one every
~10 s. Each start: `oneios-bt: bluetoothd gets BT_HCI_TRANSPORT=H4:POSIX`, `match {IONameMatch=marconi-bt ...} -> none`
(an Apple chip's node; bluetoothd then asks for `bluetooth` and finds ours), `local-mac-address -> found`, `property
"product-id" ... of IOPlatformDevice "product" -> not found`, then `trap ... far 0x260 esr 0x92000005 ... pc
0x100...cf0 lr 0x100...cf0` and `Process[N] crashed: bluetoothd`. The host side was up (`bluetooth: on: the phone's
controller through its HAL (AIDL)`).

**The cause [F, read in 20F66's `/usr/sbin/bluetoothd` on the build laptop: `oneios-tool image apfs-copy`,
`llvm-objdump`, `ipsw macho disass`; unslid addresses]:** the crash is `ldr w23, [x0, #0x260]` at 0x100274cf0 (the only
instruction at a page offset 0xcf0 that reads 0x260 off a register, right after a call, so lr = pc), on the result of
the chip singleton's getter (0x10029a9d4). Its `dispatch_once` block (0x10029aa14) is the chip factory: `BT_CHIP`
(only `ACI BT`: chip 2000), then dozens of `MGIsDeviceOneOfType` lists; nothing else (16.5's factory has no VM chip,
unlike 24A446's `APPLE_VIRTUAL`). MobileGestalt knew no product: 16.5 finds it by `/product product-id`, which our tree
did not have (docs/userland.md, "The iOS 16.5 identity"). So the factory logged "Unknown platform", the chip stayed
null and the first reader of `[chip + 0x260]` died. The `marconi-bt` miss is not it: bluetoothd falls back to
`bluetooth`, as 24A446's does.

**The fix:** xnuhost gives a 20F66 image set the iPhone X's `product-id` (the runtime alone). With it the factory makes
the iPhone X's chip (15: the list at 0x10029b110 holds that id).

**What comes next is not known [U]:** chip 15 is a Broadcom chip, and 16.5's power init has no VM path: it asks
BlueTool (`com.apple.BlueTool`, XPC `RunBuiltinScript`) to boot the chip with its Broadcom script, over the transport
bluetoothd chose. Our transport answers Broadcom vendor commands in the kernel (`oneios_bt_h4.c`, and in 0087's
default mode `vsc_empty`), so the script may pass; if it does not, bluetoothd logs `BlueTool failed to run %s script
with result %ld` and restarts (its `HWRepair` / `BlueToolBTResult` setting overrides the result, read at 0x100271eb0,
only behind a check not followed here). 0087's `transport-encoding` 1 -> 10 (written for 24A446's VM path) is what 16.5
reads too; `oneios-bt-hci=0` gives it 1 and the iOS 16 answer table instead (the A/B switch). The owner's iOSPlus10
(iOS 16.7) ran bluetoothd with a BlueTool stand-in that answers `result 0` (its `docs/bluetooth-plan.md` 4.1): the
next step here if the A56's log shows BlueTool failing. **The proof lines** (the A56's next boot): `property
"product-id" ... -> found`, no `trap ... far 0x260`, then `oneios-iokit: bluetoothd[N] kernel control
"com.apple.uart.sk.bluetooth" -> id N` and `ONEIOS BT: ios: client ...` if it opens the transport, and in iOS's log
(`oneios-tool phone pull-log`, `ioslog show ... --proc bluetoothd --grep "BlueTool|Unknown platform|HCI Transport|
PowerState|restarting"`) which of the two it was.

### WCN785x LE extended advertising `STATUS 718` (`0x12`) loop and unsolicited handle-`0x0000` ACL packets (2026-12-06)

- **The faults [F]** (boot10 `ioslog.txt` and boot11 `xnuhost.log`, S24 Ultra WCN785x, iOS 27 `24B156`):
  1. `bluetoothd[91]` emitted **1,092,652** log lines (8,274 retries at ~18 Hz over 16 minutes) and burned **9–11% permanent idle CPU** (`~2,690 os_channel_sync / 30 s`) repeating `StartAdvertising tech=1 handle=0` -> `multipleAdvStartCb Could not start advertising : STATUS 718` (HCI `0x12` Invalid HCI Command Parameters) -> 125-line `Stack.UNKNOWN` dump -> `LE_GAP_StopAdvertising Force stop` until the 978 s `PrivateAddressTimer` fired (`04:54:28`), after which advertising succeeded 5/5 times (`Started advertising successfully status=0`).
  2. `bluetoothd[91]` logged **12,447** `connection handle 0x0000000000000000 is invalid, ignoring ACL packet` errors (Qualcomm WCN785x HAL emits unsolicited firmware diagnostic ACL packets on handle `0x0000` immediately after HAL init, before `HCI_Reset`).
  3. (Also noted: `addScanFilterByUUID failed 0xFE25` / `0xFCA0` appeared 146 times total — `0xFE25` and `0xFCA0` are 16-bit BLE Service UUIDs, not HCI errors; in VM mode `chipset=6000` registers the generic stub VSC table and falls back to software UUID filtering on normal LE Extended Scan reports.)
- **The causes [F, read in `24B156` `/usr/sbin/bluetoothd`]:**
  1. During init (`_refreshLeAddressHelper`), `bluetoothd` sends `LE_Set_Advertising_Set_Random_Address` (`0x2035`) for handle 0 *before* `LE_Set_Extended_Advertising_Parameters` (`0x2036`) creates that advertising set, immediately caches the address in `gLastSetAdvAddr[0]`, and ignores `0x2035`'s HCI status. Strict Bluetooth 5.3 controllers (WCN785x) reject `0x2035` for an unconfigured handle with `0x42` (Unknown Advertising Identifier, Core Spec 7.8.52). When `sharingd` starts advertising, `bluetoothd` sends `0x2036` (`Own_Address_Type=1`) and `0x2037`, skips `0x2035` because `gLastSetAdvAddr[0]` already matches, and calls `LE_Set_Extended_Advertising_Enable` (`0x2039`), which WCN785x rejects with `0x12` (Core Spec 7.8.56) because handle 0 has no random address set.
  2. `runtime/bridges/bt/hci.rs` forwarded all valid-length H4 ACL frames directly to the guest, including WCN785x's unsolicited handle-`0x0000` diagnostic ACL packets.
- **The fixes (host-tested only, not yet phone-booted):**
  1. `runtime/bridges/bt/le_adv.rs` (wired into `runtime/bridges/bt/hci.rs`) caches the last `0x2035` random address per advertising handle and tracks whether the controller accepted it (`status == 0x00`). Whenever `0x2036` (or `0x207f` v2) succeeds for a random-address set whose cached address was rejected earlier, the bridge replays `0x2035` immediately (before forwarding the `0x2036` Command Complete to the guest) and swallows the replayed Command Complete; as a second guard, `0x2039` enable prepends `0x2035` if still unapplied.
  2. `runtime/bridges/bt/hci.rs` tracks active ACL/LE connection handles from `0x03`, `0x05`, and `0x3e` (`0x01`/`0x0a`/`0x29`) events (cleared on `0x0c03` / `close()`) and drops unsolicited handle-`0x0000` ACL packets when `0x0000` is not an active connection handle.

### Missing, unknown

- [U] **SELinux**: hwservicemanager checks `find` for the caller's context, and the HAL's domain must be allowed to
  call back into ours (`binder { call transfer }`). KernelSU's domain is allowed most things; if the callback is
  denied, a `ksud sepolicy` rule is needed. `bridgectl bt` shows which step fails.
- [U] the transaction codes and the callback handshake against the real libhwbinder and the QTI HAL. Tested on the PC
  (the C's `make -C runtime/bridges test-binder`, 2026-11-11; now `cargo test -p onebridges --test test_hidl_binder`): a fake hwservicemanager and IBluetoothHci 1.1 and 1.0 on a
  real binder driver (binderfs in a user namespace) that read every parcel with libhwbinder's checks (tokens,
  `readBuffer`/`readEmbeddedBuffer` parent links), call back two-way from their own thread, `interfaceChain` on our
  callback, Reset and Read BD_ADDR answered, ACL echoed, close; no HAL registered; no `initializationComplete`; a
  HAL that dies. First phone test: `bridgectl bt` must print two Command Complete events (`runtime/bridges/README.md`).
- [U] the AIDL mode (the A56) against a real libbinder_ndk and the A56's HAL: not run. Tested on the PC (2026-11-24,
  `test_hidl_binder`'s AIDL scenarios): no context manager on the hwbinder (the A56's `Broken pipe`), a fake
  servicemanager and IBluetoothHci on a second device of the same binderfs (`ONEIOS_BINDER`, served with
  `hal::aidl`): the probe line, initialize with our callback object, its descriptor and version asked from the HAL's
  own thread, initializationComplete, Reset and Read BD_ADDR answered through hciEventReceived before they return,
  ACL (8 bytes and 5000, past the 4 KiB parcel), ISO and SCO echoed, close; a HAL that refuses the `SYST` header
  (the `VNDR` retry, since 2026-11-29 found by the close before initialize); neither HAL (the line naming both, the
  HIDL error returned); an AIDL HAL that dies (the state turns failed). Since 2026-11-29: the close before every
  initialize, in the order of the HAL's calls; a HAL whose first initialize answers `ALREADY_INITIALIZED` (`Stale`:
  close, open again, on, Reset answered, no error line); one that always does (`Busy`: one retry, then failed; two
  opens of the guest's make exactly four initializes, never more). The parcels' bytes against libbinder's layout: `bt::aidl_parcel`'s unit tests. SELinux on
  `/dev/binder` (the HAL calling back into our domain) is [U] as for HIDL; the A56 fork's session found the HAL, so
  the lookup is allowed there [F]. On an A56, `bridgectl bt` prints `HAL AIDL (android.hardware.bluetooth.IBluetoothHci/default) registered`
  and must print the same two Command Complete events.
- booter: the tree's node. `runtime/loader/src/machine.rs` publishes `/bluetooth` with `transport-encoding` 10 (the
  virtual transport of Apple's VMs) or, with the HAL (`bluetooth=hidl`, or `auto` when the HAL is registered, the
  default since 2026-11-11), `transport-encoding` 1 (H4; it was 3, H4BC, until 2026-11-12), `transport-speed` 3000000 and the phone's
  `local-mac-address`; `/defaults/vmm-present` 1 either way. What 24A446's `/usr/sbin/bluetoothd` contains (strings,
  read from `os.img` on the PC): `HCI Transport is set to H4BC`, `No valid serial port found (tried cu.bluetooth and
  uart.bluetooth)`, `Bluetooth is running inside a Virtual Machine, so skipping chip initialization` and `... skipping
  check for Bluetooth available` (`kern.hv_vmm_present`). So with `vmm-present` it should take the H4BC transport on
  our `/dev/cu.bluetooth` and run no BlueTool firmware step [I: from the strings, not run].
- The session of 2026-11-11 14:33 had none of this: xnuhost's default was `bluetooth=virtual`, so the bridge offered
  no HCI channel (`channels 0x33`), the guest said `ONEIOS BT: off: the host serves no Bluetooth controller` and hid
  the nub; xnuhost logged nothing about it. The key store answers `aks_wrap_key`/`aks_unwrap_key` (10/11; the same log
  has `selector 10 from securityd: 0x0` and `selector 11 ...: 0x0`), the fix Droid-VM needed (PROGRESS 11-02) for
  bluetoothd to store its LE identity root; bluetoothd ran once (pid 74) with no restart loop.
- userland: the bluetoothd job is on (it ran); BlueTool's firmware step should be skipped by `vmm-present` (above);
  `BTAudioHALPlugin.driver` kept in HAL and bluetoothd's iAP PTY made non-blocking (iOSPlus10
  `docs/laurel_sprout/bluetooth.md`, last section) are not done: they matter for headsets.
- SCO audio goes through the HAL as HCI; A2DP is iOS's own stack over ACL. LE Audio (ISO) only with a 1.1 HAL.
- UniXNU QcaBluetooth is a radio driver for a bare-metal WCN7850: not needed here.
- **Native iKernel Spatial Audio & Smart Routing (2026-12-30, 24C69):**
  - `runtime/ikernel/src/loader.rs` `guard_spatial_audio_support`: 24C69 `/usr/sbin/bluetoothd` checks `isPhone()` then
    rejects `ControllerChipset` outside `[12, 2000)`, `[3000, 4000)`, and `[5000, 6000)` for Spatial Audio (feature 1);
    virtual HCI mode (`vsc_empty`) selects `APPLE_VIRTUAL` (`6000`), making `SpatialSupport`/`SpatialAllowed`/CloudKit
    Spatial Profile load and `BTAccessoryManagerGetSpatialAudioPlatformSupport` return unsupported (error 108) for AirPods
    Max. The SHA-256-verified 6-instruction guard NOPs that chipset branch for 24C69 `bluetoothd` when `bt::is_available()`,
    enabling Spatial Audio, Personalized Spatial Audio, Head Tracking, and Dolby Atmos over AirPods (alongside the
    already-active 16-channel `SpatializationManager` path for built-in speakers).
  - `runtime/ikernel/src/loader.rs` `guard_smart_routing_support`: 24C69 `/usr/libexec/audioaccessoryd` gates Phase 3 Smart
    Routing (`SmartRoutingEnabledPhase3` and `srCapable` sent to `bluetoothd`) on `_totalCloudDeviceCount > 1` in addition
    to `_isHSA2Account` and `_pairedDeviceSupportsSmartRouting`; without hardware NAC for IDS device enumeration,
    `_totalCloudDeviceCount` stays at 1 even when AirPods TiPi AACP sees both the Mac and phone connected. The SHA-256-verified
    guard relaxes both `cmp x8, #1` checks to `cmp x8, #0` while preserving the `>= 1` cloud device, HSA2, and paired-device
    checks.
  - Host tests: `spatial_audio_support_requires_exact_check` and `smart_routing_support_requires_exact_checks` pass against
    the real 24C69 `bluetoothd` and `audioaccessoryd` binaries. Phone-verified on Galaxy S24 Ultra (SM-S928B, iOS 27.3
    `24C69`, 2026-12-30): `BTAudioCloudSyncMonitor: fetched Spatial Profile:Error: (null)`,
    `StackManager Get Spatial Mode with Bundle ID: global=>1,1`, `AccessibilityHeadtracking: headTrackStatus:3, newHT:1`,
    and `Sending CK XPC message: (smartRoutingCapable)`.

## S24 Ultra Boot 32 Bluetooth and idle load

Two bluetoothd threads together occupied most of a core. A one-second simpleperf sample
recorded 20,607 context switches. The level-triggered epoll registration included Skywalk
channel 14. The kqueue event counter on fd 17 passed four million while LE traffic was
sparse. Direct reads can advance the mapped ring head without an explicit receive sync.
The native read filter now drains a stale wake byte when the guest has consumed the ring,
with no queued packets and no disconnect. The host regression exercises a direct read
followed by another HCI response. Check Bluetooth CPU and LE reports together on the phone.

The independent recovery watchers measured 63.5 percent of one core on Boot 31 and
13.7 percent in a Boot 32 sample. The sample windows differ. The native key reader was
active on both volume devices on Boot 32. Recovery to One UI and the physical chord
should be checked separately.

Boot 32 returned to One UI in 72 seconds with SELinux enforcing. The physical chord
remains unverified. On the S24 Ultra, one-second simpleperf samples of bluetoothd
went from 808.84 ms of CPU time and 20,607 context switches on Boot 32 to 0.621 ms
and six switches on Boot 33. A two-second repeat used 1.125 ms. LE reports continued.
Pairing was not exercised. Short AOD samples of the guest and runtime helpers from
`oneios-tool phone procs` fell from 126.3% to 20.5% of one core across those boots.
The windows differ and exclude recovery watchers.

Boot 33 sampled SoC temperatures of 59.4, 52.1 and 49.8 °C before lock. After
75 seconds in AOD the reported SoC was 39.3 °C (cpuss-0) and case 35.6 °C.
Sensors and workload varied. These readings do not predict sustained gaming or UI load.

### S24 Ultra controller and subscription checks, Boot 33

With the revised `oneios-tool phone ikernel diag`, the SDE controller showed
119.7 FPS while active. Two AOD readings both showed zero new frames in the
one-second sample, with the same last frame retirement timestamp. Wake returned
to 119.9 FPS. The Samsung panel still reported VRR mode `120 1`, ALPM zero and
an allowed 1–120 Hz normal LFD range. The lowest exposed 1440p KMS mode was
10 Hz. None of these fields measures the panel's internal self-refresh rate.
The dim state lasted 30.234 seconds on this repeat lock.

After the 69-second in-place return to One UI, `oneios-tool phone sim status`
reported the radio on, both slots absent, no active subscriptions and mobile
data off. Stored profiles do not imply an active line. No subscription or
mobile data settings were changed.

Boot 34's dimming step requested linear levels 19148 and 1575 a millisecond
apart. The native brightness worker now coalesces instantaneous nonzero linear
levels on an active AOD-capable panel for up to 8 ms. The regression replays
that pair and checks for a single panel write. Power and thermal caps remain
immediate. Sixteen bridge and four native brightness tests passed.
