# Wi-Fi performance and startup investigations

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

These dated investigations trace packet drops, late network interfaces and missing scan results. Use [Wi-Fi and local networking](hardware-wifi.md) to identify the session path before applying any findings.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## The uplink's full send buffer, and scans while joined from the cache (2026-11-23 19:40)

The session of 2026-11-23 19:40-19:44 (the Wi-Fi fix cbf97ea; `out/session-logs/2026-11-23-mac-wifi/xnuhost.log`)
joined, got its lease, posted `RSSI_CHANGED` at the join and on each change (`signal records 4`, then 8), and moved
`to iOS 421751 frames (605.3 MiB ...)` in a minute. Three faults were left in its lines:

- **The uplink dropped frames**: `from iOS: 70 send failed, last errno 11`, then 1624 (88416.6), then 112. Errno 11
  is `EAGAIN`: the AF_PACKET socket's send buffer was full (the frames wlan0's driver has not sent yet count against
  it; the default, `wmem_default`, is about 200 KiB, about 100 frames [I: 1-2 KiB of the kernel's memory each, an ACK
  too]), and the bridge dropped the frame at once. Most were TCP ACKs and requests: downloads stalled and sent again.
- **`13 receive errors, last errno 22`** in the first minute (`EINVAL`). The kernel could not write a
  `virtio_net_hdr` for a coalesced frame, and the frame is lost: One UI's 6.1 kernel writes one only for TCP
  (`virtio_net_hdr_from_skb`; UDP_L4 came in Linux 6.2). GRO is off on wlan0 and no TCP frame came coalesced in that
  session (`0 cut from coalesced` in every line), so these are UDP frames that the driver itself joined [I:
  Qualcomm's FISA, the driver's own UDP aggregation, which ethtool's GRO switch does not turn off; iOS's QUIC]. Not
  fixed: the frame is gone before the bridge sees it, and AF_PACKET on 6.1 cannot say a UDP frame's segment size.
  They are counted, and few (13 in 4 minutes). A kernel of 6.2 or later describes such a frame (UDP_L4) and the
  bridge cuts it into datagrams since 2026-11-29 (section "Coalesced UDP" below); not One UI 6.1.
- **Scans while joined**: `wifi: scans while joined: flags 0x0`: this phone's driver takes neither low-priority
  flag, so each of wifid's scans (about every 35 s while joined) takes the radio off the network's channel for about
  5 s.

Changed (runtime only):

1. **A frame that finds the send buffer full waits** (`wifi/uplink.rs`). It goes on a list, in order; the guest's
   next frames wait behind it, so the radio still sends them in the guest's order. The frames thread watches the
   socket's `POLLOUT` while any frame waits (an eventfd wakes it for the first one; poll(2), not a loop) and sends
   them then. A frame that waited 20 ms (the receive ring's bound for a data frame) is dropped; 256 frames wait at
   most. The guest's vCPU never waits on the socket: it sends, or puts the frame on the list; its next frame first
   sends the waiting ones as far as the socket takes them (the frames thread may be in the receive ring's wait for
   the guest's buffers; while the buffer stays full this costs the one refused send a frame cost before).
2. **A larger send buffer**: 1 MiB asked with `SO_SNDBUFFORCE` (as root; `SO_SNDBUF`, capped by `wmem_max`,
   otherwise); the kernel doubles it. The start logs what the kernel gave (expected: `wifi: wlan0's AF_PACKET
   socket: receive buffer 8192 KiB, send buffer 2048 KiB (4096 KiB and 1024 KiB asked; the kernel doubles them)`).
3. **The traffic line counts the waits**: `...; from iOS: none; ring full and waited 9 (longest wait that got a buffer
   1500 us); send buffer full and waited 12 (9 sent, longest wait that sent 850 us)`; its drops from iOS add `N
   dropped after a 20 ms wait` and `N dropped with 256 waiting`, and `send failed` is now another error (`ENOBUFS`:
   the interface's queue full). The stop's `wifi: closed (...)` line has the totals.
4. **Scans while joined from the cache**: while joined, a scan iOS asks within 120 s of the end of the last good
   scan is answered from that scan's networks (`station.rs`, `Radio::joined_scan_reuse`; only the phone's radio
   reuses, the stand-in `wifi=sim` scans each time): the radio stays on its channel. A real driver answers a scan
   soon after the last one from its cache. Chosen over a scan of the current channel only: that scan still costs the
   driver a dwell, and its result would lose every network of the other channels from the list iOS shows; with the
   cache the list stays whole and at most 2 minutes old, and one scan of every channel comes about every 140 s
   instead of every 35 s. The answer does not make the kept networks younger; a failed scan is not kept. The traffic
   line: `; 4 scans while joined (3 answered from the last scan's networks, 1 on the radio with scan flags 0x0)`.
5. **The frames thread reads a socket error** (`POLLERR` without `POLLIN`, for example `ENETDOWN` when wlan0 went
   down) as a receive error: before, poll answered at once again and again until a frame came.

Host tests (`cargo test -p onebridges`, in `runtime/host-tests.sh`): `wifi::uplink` `eagain_then_pollout` (held in
order, sent on POLLOUT, the counts and the longest wait), `eagain_to_the_bound` (dropped at 20 ms, the list full,
ENOBUFS while flushing), `the_next_frame_sends_the_held_ones_first` (room before POLLOUT: the held frames go with
the guest's next one, in order; one past its bound is dropped, not sent late), `a_real_socket` (a datagram socket
pair with the smallest send buffer: a real `EAGAIN`, then poll's `POLLOUT` once the peer reads, then the held
frames in order); `wifi::station` `cached_answer_rules` and
`a_scan_while_joined_from_the_cache`; `wifi::traffic` `the_line`. `wifi::wonder` `wonder_session` now looks only
for its own error lines (`E wonder:`): the log capture holds every thread's lines, and another test's error line (the
station test logs `join failed`) made it fail once on the build laptop.

Proof lines on the phone (expected, not yet seen): `wifi: wlan0's AF_PACKET socket: ... send buffer 2048 KiB`; in
the `wifi: 60 s:` lines during a download, `send failed` near 0, `send buffer full and waited N (M sent, ...)` with
M close to N, few or no `dropped after a 20 ms wait`; `N scans while joined (M answered from the last scan's
networks, ...)` with most of them answered. Not tested on the phone: whether 2 MiB is enough for this driver, how
long a wait for `POLLOUT` takes on it (the line's longest wait says), and whether wifid accepts an answer this quick
while joined (the guest's driver already answers within 8 s of a scan from its own copy, `reused` in its line).

### Coalesced UDP (UDP_L4) cut into datagrams, the drops to iOS by kind (2026-11-29)

Ported from YumikoHayamato/OneiOS `01a98305` (take18, `wifi/frames.c` `br_wifi_segment_udp`, `br_wifi_drop_kind`;
their take17 session lost 15 % of the frames for iOS: QUIC aggregated past the link's size, which QUIC answers by
sending slower). For other phones and kernels: on a kernel of 6.2 or later, `virtio_net_hdr_from_skb` describes a
coalesced UDP frame (GSO type `VIRTIO_NET_HDR_GSO_UDP_L4`, 5: UDP GRO, or a Wi-Fi driver's own flow aggregation such
as Qualcomm's), and the frame reaches the bridge, up to 64 KiB. **No change on the S24 Ultra**: One UI's 6.1 kernel
cannot describe such a frame and `recv` gives `EINVAL` before the bridge sees it (the `receive errors` above), so
the new path never runs there; no default changed.

1. **`frames::segment_udp`** (`wifi/frames.rs`): a UDP_L4 frame (the ECN bit masked) is cut into datagrams of
   `gso_size` payload bytes, the last one the rest, IPv4 or IPv6: each one's UDP length and checksum over the
   pseudo-header made again (a sum of 0 is sent as `0xffff`), its IP length (IPv4: total length, the identifier
   counted on from the first one's, the header checksum; IPv6: the payload length). Always cut, also when the whole
   fits the link: two datagrams handed on as one are one bad datagram. A datagram cannot be made smaller, so a
   datagram that does not fit the link, a frame that is not UDP, an IPv4 fragment, a bad IHL, or IPv6 with extension
   headers is dropped (one datagram under a `gso_size` past the link's still fits and goes). TCP GSO is cut by
   `frames::segment` as before.
2. **The drops to iOS by kind** (`frames::RxDrop`, `wifi/traffic.rs`): the `wifi: 60 s:` line's `too long` is now
   split into `UDP aggregated not cut` (UDP_L4 that `segment_udp` refused), `other aggregated not cut` (another GSO
   type, or a TCP one that could not be parsed), `too long UDP`, `too long IP`, `too long not IP`; the cut count says
   `N cut from coalesced, M of them UDP` when any UDP frame was cut. The stop's `wifi: closed (...)` line has the
   totals (`N cut from coalesced frames (M of them UDP); dropped: ..., not handed on: 0 UDP aggregated not cut, ...`).
3. **The first 8 frames for iOS not handed on** in a session each get a line (for example `wifi: a frame for iOS not handed on
   (1 of the first 8): 3742 bytes, UDP aggregated not cut (ethertype 0800, protocol 17), gso type 5 size 1480, flags
   0x1`). A lasting line, 8 at most.

Host tests (`cargo test -p onebridges`): `wifi::frames` `udp_l4_segments_ipv4` (3700 bytes at 1252: 1252, 1252 and
the short 1196; lengths, identifiers, checksums, payload order, ports; two datagrams that fit the link together
stay two; an exact multiple; the identifier wrapping), `udp_l4_segments_ipv6`, `udp_l4_checksum_zero_is_sent_as_ffff`
(IPv4 and IPv6), `udp_l4_malformed_and_oversized` (a datagram past the link, size 0, headers only, cut short, TCP,
an IPv4 fragment, an IPv6 extension header, a bad IHL; one datagram under a large `gso_size`; the drop kinds, a
VLAN tag), `tcp_gso_unchanged`; `wifi::traffic` `drops_by_kind_and_udp_cut`; `wifi::wlan`
`numbers_match_the_c_headers` checks `VIRTIO_NET_HDR_GSO_UDP_L4` and `VIRTIO_NET_HDR_GSO_ECN` against
`linux/virtio_net.h`. Not booted: the S24 Ultra never takes this path; a phone on a 6.2+ kernel (a fork's) shows
it with `M of them UDP` in its `wifi: 60 s:` lines and few `UDP aggregated not cut`.
### en0 late: two minutes before iOS turns Wi-Fi on (fix-wifi-late, 2026-11-13)

On the phone (boot of 2026-11-12 23:45, main ea06d46, kernel.kc through 0058, the Data store kept) xnuhost had wlan0
from +0.1 s, but `ONEIOS WIFI: the interface is enabled (en0 is up)` came at +130 s (+162 s the boot before, 261 s
after the driver's start in prelink's session 2), while the join and DHCP took 2 s. What it waited for, read in 24A446
and configd's source (configd's `Plugins/InterfaceNamer`, apple-oss-distributions):

1. **configd's InterfaceNamer names a new interface only once IOKit is quiet** (`copyUnitForEstablishedInterface`:
   `waiting for quiet`). An interface is not new when its naming database (`NetworkInterfaces.plist`) has its prefix
   and hardware address, or when the IORegistry reserves a unit for it: `network-interface-unit-en` on the interface
   or a parent. 24A446's `WaitQuietTimeout` is 240 s and `WaitStackTimeout` 300 s (configd's `__data`; the bundle's
   Info.plist sets neither).
2. **en0 was always new.** Its address is wlan0's, a random one while One UI is not joined, so it changes between
   sessions and the database did not match it ([I]: the phone's `NetworkInterfaces.plist` was not read; the
   database is also written only once IOKit is quiet, so a session that ended earlier left none). The iPhone's own Wi-Fi node reserves the unit (24A446's device tree:
   `/arm-io/apcie/pci-bridge0/centauri-alpha`, `network-interface-unit-en = <0>`); our nub `oneios-wlan` did not.
3. **IOKit is quiet only after driverkitd.** The only busy service is the service root, `oneios,xnuhost` (class
   `IOPlatformExpertDevice`; 0042's `oneios-iobusy:` lines on the PC at 30, 60, 120, 240 s and on the earlier PC boot
   until between 240 and 480 s): `StartIOKitMatching` holds one busy count on it until the IOKit daemon (driverkitd
   on iOS) has sent its dexts' personalities (`IOService::iokitDaemonLaunched`; the kernel then logs `KextLog:
   driverkitd is active`). So en0's name, and with it wifid's attach and the `enable` of en0, waited for driverkitd,
   which on the phone runs in the first two busy minutes (lsd, backboardd, iconservicesagent). [I] That driverkitd's
   time is the +130 s: the phone's log of that boot was not read here; the lines to read are below.

**Fix (merged in #8; on the phone on 2026-11-13 it did not make Wi-Fi earlier, below):** the nub has `network-interface-unit-en = <0>` (32 bits), as the
iPhone's node, so InterfaceNamer names en0 as soon as the interface appears (`OneiOSWifi.cpp`, `net/README.md`, "en0's
name"). InterfaceNamer still refuses the unit when its database has en0 at another registry path (`builtinAvailable`;
configd then says `has reserved unit 0, but it's not available`). No XNU source changed, so no numbered patch.

**New lines** (the driver): `ONEIOS WIFI: first naming (en0 attached to the network stack): by configd[PID], +S s
after the driver's start, IOKit busy N`, and the same `first ...` line for `enable (IFF_UP)`, the first `Apple80211
request`, `power on`, `scan request`, `join request` (who, when, IOKit's busy count).

**On the PC** (qemu-aarch64 under a load of 12-24 on 4 CPUs, `--set wifi=sim`, so every time is many times the
phone's), the image set `out/image-pc/24A446`, a Data store with no naming database (no earlier boot on it got as
far as naming):
- With the fix (`kernel.kc` `ee5a85d7`, from this branch; times after the driver's start): launchd +769 s, configd
  spawned +834 s, `KextLog: driverkitd is active` +872 s, `first naming ...: by configd[34], +1009.874 s ..., IOKit busy
  0`, `first Apple80211 request: by configd[34], +1142 s`, `first enable (IFF_UP): by configd[34], +1144.6 s` (so
  IPConfiguration in configd brings en0 up, not wifid), wifid's first request +1350 s (its attach: 12, 19, 106, 254,
  207, 103, `sets 564` ...), `first scan request: by wifid[40], +1775 s`, `scan done: 2 networks` (the made-up
  radio). configd's own log (read from the running boot's `data.img` with `oneios-tool ioslog show ... --proc
  configd`): `copyUnitForEstablishedInterface: <SCNetworkInterface ... address = 02:d7:36:0c:64:80, builtin = TRUE, path
  = IOService:/IOResources/oneios-wlan/OneiOSWifiController/IO80211Interface ...> has reserved unit 0`, then `Known
  interface named unit = 0`, and `*QUIET*` only after that: **the reserved-unit path is taken**. On the PC driverkitd
  was done before configd's InterfaceNamer started (configd's plugins load slowly under qemu), so this boot cannot show
  the time the fix saves; the phone's order is the open question (below).
- Without it (`kernel.kc` `ee88c1b1`: the same `first ...` lines, no reserved unit): the boot was stopped by its
  4200 s `timeout` with configd running for about 1300 s, driverkitd not yet active, and no naming. Consistent with
  `waiting for quiet`, not proven: configd's log of that boot was not on the volume after the kill.
- driverkitd on 24A446 does not ask LaunchServices on this hardware (`Hardware does not support third party
  drivers`, `Using cached application list`, in its log of both PC boots), so lsd is not what it waits for.

**On the phone (2026-11-13 ~10:50, main c1223f8 with the fix, runtime 0.1.9-dev, `kernel.kc` `4b9a91ae`): the fix
did not make Wi-Fi earlier.** Guest seconds: the driver's start 787.6, launchd 809.9, first frame 832.3; `first naming
...: by configd[34], +111.079 s ..., IOKit busy 0` (898.7, launchd + 89 s), `first Apple80211 request: by configd[34],
+129.3 s`, `first enable (IFF_UP): by configd[34], +131.1 s` (918.8), `first scan request: by wifid[40], +200.8 s`
(988.5), then scans of 20 to 39 networks (host error 0). The 0.1.8 boot had en0 up at +128 s. IOKit was already quiet
at the naming, so in this boot InterfaceNamer did not wait for driverkitd: the wait is elsewhere in configd, before
InterfaceNamer names en0 (configd's open source, `plugin_support.c` and `ifnamer.c` at its main branch, not 24A446's build: the plugin thread first loads every plugin
bundle, dlopen()ing the ones that are not built in (IPConfiguration, EAPOLController and the others outside configd's
binary), then calls the `load()` functions in its allow-list order, InterfaceNamer's first; that starts the
`InterfaceNamer thread`, which reads `NetworkInterfaces.plist` (`*START*`), opens IONetworkStack (`*STACK*`), and names
the interfaces that have arrived, while PreferencesMonitor's `load()` runs `__SCNetworkConfigurationUpgrade` on the
plugin thread; the two share the SCPreferences locks). The PC shows the same shape, many times slower: configd spawned +834 s, named +1010 s, `IFF_UP` +1145 s,
wifid's first request +1350 s, first scan +1775 s. What holds configd for those 89 s on the phone is not known yet [U];
the next boot's lines below say it. No join came by +275 s; whether a known network was in range is open (the owner
was asked; 35 networks against the hotel's 64).

**Where configd was, on the PC** (2026-11-13, `kernel.kc` `84d3304c` with 0061, `oneios-ubt=configd
oneios-ubt-at=850 oneios-ubt-every=45 oneios-ubt-count=6`, a fresh Data store; six reports, then `oneios-ubt: 6
reports, the last (oneios-ubt-count)`). configd was spawned about 625 s after the driver's start and named en0 at
+1568 s; its two threads, named with `oneios-tool sym` (slide `0xbb54000`):
- reports 1 and 2 (+850, +895 s): the main thread in `_os_state_add_handler` -> `__os_trace_init_slow` ->
  `_firehose_client_reconnect` -> `_firehose_send_register` -> `mach_msg`: **waiting for logd** to register its log
  buffer (logd's first lines came after configd's in that boot);
- reports 3 to 6 (+940 to +1075 s): the main thread **loading the plugin bundles**: `CFBundleLoadExecutableAndReturnError`
  -> dyld `dlopen_from` -> `notifyLoad` -> libobjc `map_images_nolock`, mostly in state 0x9 (an uninterruptible wait;
  [I] page-ins of the bundle's pages), and the second thread, configd's server (`_dispatch_mach_mig_demux`), waiting
  in `objc_lookUpImpOrForward` for the Objective-C runtime lock the load holds: **configd's server does not answer
  its clients** (wifid, IPConfiguration's own clients) while a plugin bundle loads.
[I] The phone's 89 s are the same two waits (logd, the bundles' load under the first minutes' CPU and storage load);
the next boot's reports say. The PC cannot rank them for the phone.

**wifid's `sets 25` -> 102** is `APPLE80211_IOC_HOST_AP_MODE` (24A446's table; the PC's iOS log names it: `IOCTL
type 25/'APPLE80211_IOC_HOST_AP_MODE', len[0] return -1`, the framework's `-3903`). 102 is `EOPNOTSUPP`: the driver
refuses the access point modes on purpose (`kRefusedSets`, bit 25), and wifid goes on with its attach and scans after
it (PC and phone). Right as it is.

**Who brings en0 up and what starts a join** [F 24A446, PC boot]: configd's IPConfiguration sets `IFF_UP` (the
`first enable` line names configd) after its first Apple80211 requests (`gets 12` CARD_CAPABILITIES, `gets 1` SSID),
not wifid. wifid joins only by its auto-join: a network of its known-networks store
(`/private/var/preferences/com.apple.wifi.known-networks.plist` on the Data volume) that the last scan has; with none
in range it scans and does not join, which is iOS's normal behaviour. Its log says which (`AUTO-JOIN:` lines; the
PC's first auto-join was `trigger=power_on`, then `Cancelled active auto-join request` with no known network). wifid
also has an auto-join deferral (`AJDeferralTimer`, `in autojoin deferral period`, `Auto-join deferral is active, will
not continue auto-join`) and first-unlock rules (`enabling autojoin before first unlock`): its log tells those apart.

**For the next phone boot**, in the image's `xnuhost.conf` boot arguments: `oneios-ubt=configd,wifid,logd oneios-ubt-at=20
oneios-ubt-every=10 oneios-ubt-count=18` (hosted 0061: a report of every configd and wifid thread every 10 s from +20 s
to +190 s after bsd_init, each headed `oneios-ubt: report K at +S s`), and `oneios-sysfail=configd` (0034: its failing
path calls). Then:
- `oneios-tool sym` on the `oneios-ubt: configd[34] thread ...` lines of the reports before `first naming`: the thread
  named `InterfaceNamer thread` and configd's plugin thread show where they wait (an SCPreferences lock, a plugin's
  `load()`, an IOKit call, a Mach message to another daemon); the same for wifid between `first enable` and `first
  scan request`.
- `xnuhost.log`: `first naming`, `first Apple80211 request`, `first enable`, `first scan request` against launchd's
  start and the `oneios-ubt: report` times; `KextLog: driverkitd is active`; `wifi: join` / `ONEIOS WIFI: join:` if a
  join comes.

**Searches in iOS's own log** (`oneios-tool ioslog show data.img --boot last --sort ...`; the times of configd's
`addTimestamp:` lines are its own clock, `CFAbsoluteTime`):
- `--proc configd --grep 'addPlugin|loading |adding |load failed|InterfaceNamer|addTimestamp|STACK|QUIET|COMPLETE|reserved unit|Known interface|waiting for quiet|Assigned unit|lock held|lock delayed|Hardware model changed|Network configuration|currentSetExists'`:
  when configd started, when InterfaceNamer started (`*START*`), when it had the stack (`*STACK*`), when en0 was named,
  and which SCPreferences lock was held for how long.
- `--proc configd --grep 'IPConfiguration|en0|DHCP|link'`: when IPConfiguration started the en0 service and brought
  it up.
- `--proc wifid --grep 'Now attempting to add AirPort Interface|WiFi network interface added|AUTO-JOIN|deferral|Deferral|first unlock|First unlock|known network|KnownNetwork|power|Power|scan'`:
  when wifid took en0, why its first scan came 70 s after `IFF_UP`, and what its auto-join found (a known network in
  range or none).
- `--proc wifid --type error,fault` and `--proc airportd`: anything that failed.
- The known networks themselves: copy `/private/var/preferences/com.apple.wifi.known-networks.plist` out of the Data
  volume (`oneios-tool image apfs-copy --volume 2 --newest data.img /preferences/com.apple.wifi.known-networks.plist DIR`:
  the Data volume is `/private/var`) and compare its SSIDs with the scan.
Not checked without the phone: everything in this list; whether the phone's configd waits on the same thing the PC's
does.

### Wi-Fi "off" for three minutes: en0 up only when configd's plugins have started (fix-wifi-late-enable, 2026-11-15)

**The phone** (main 8644ae9, 2026-11-15; Mac: `out/session-logs/2026-11-15/main-8644ae9`): Settings shows Wi-Fi off
and its switch does nothing for about three minutes, then Wi-Fi comes on by itself. `addPlugin: InterfaceNamer` at
10:35:31.07, `first naming (en0 attached ...): by configd[34], +125.535 s after the driver's start`, `*QUIET&NAMED*`
at 10:35:32.62, then `first enable (IFF_UP): by configd[34], +174.342 s`: **49 s after the naming**. Before that wifid
already had en0 and scanned (`60 s: events 10x24; scans asked 24 (started 5, reused 19, ...)`, POWER read 10 times as
on, no `sets 19` even at the owner's taps). One of those 49 s: `SCPreferences(InterfaceNamer:writeInterfaceList:
NetworkInterfaces.plist) lock held for 6.427 seconds`. wifid's first power set: `first power on: by wifid[40],
+376.703 s`, at the owner's toggle.

**Who sets IFF_UP, read in the open source** (apple-oss-distributions `bootp-534.120.2`, `configd-1405.120.5`; nothing
of Apple's binaries disassembled for this):
- Only IPConfiguration, as configd's plugin: `IFState_service_add()` -> `inet_attach_interface(if_name(if_p), TRUE)`
  -> `interface_set_flags(s, ifname, IFF_UP, 0)` (`IPConfiguration.bproj/ipconfigd.c` and `ifutil.c`), when it adds the
  interface's network service from the `Setup:` keys; `DisableUntilNeededProcess` is the only other caller
  (`interface_up_down`). IPConfiguration's `start()` (its first line, `IPConfiguration: IPv6 linklocal modifier
  expires`, from `CGAInit`) and `prime()` (`start_initialization`) run on configd's plugin thread, after the `load()`
  of every plugin, then every `start()` in order (`configd.tproj/plugin_support.c`); so en0 is up only once all of
  configd's plugins have loaded and IPConfiguration's turn has come.
- PreferencesMonitor creates a default configuration only when InterfaceNamer posts `*QUIET*` (or a timeout), and only
  when there is no current set (`prefsmon.c` `storeCallback`, `establishNewPreferences`); InterfaceNamer posts
  `*COMPLETE*` (iOS only) once the previous boot's interfaces are named and `*QUIET*` when IOKit's busy state goes to 0
  (`ifnamer.c` `quietCallback`, `updateInterfaces`); `SCNetworkInterfaceCopyAll()` blocks until one of the three
  (`SCNetworkInterface.c` `__wait_for_IOKit_to_quiesce`).
- On the PC (`wifi=sim`, this branch's first two boots, configd's own `addTimestamp:` CFAbsoluteTimes): a fresh Data
  store: `*COMPLETE*` 816414947.4, en0 named 968.5, `*QUIET*` 982.5, `*QUIET&NAMED*` 988.2 and IPConfiguration's first
  line right after; `first naming` +919.4 s and `first enable` +1007.8 s after the driver's start (88 s). A kept store
  (en0 in `NetworkInterfaces.plist`): en0 named 790.98, `*COMPLETE*` 863.1, `*QUIET*` 863.8, IPConfiguration right
  after; `first naming` +316.0 s, `first enable` +440.1 s (124 s). In both, `IOKit busy 0` at the naming
  (`KextLog: driverkitd is active` before it), and the IFF_UP came 3 s after configd's `Apple80211BindToInterfaceWithService`
  and `_getIfListCopy`, once IPConfiguration had the service (`IPMonitor prime 6 keys (... /Network/Service/<id>/IPv4 ...)`).
- So nothing of our interface is what configd waits for: it names en0 at once (the reserved unit, or the database),
  and en0 is up when configd's plugin start-up reaches IPConfiguration's service. On the phone that took 49 s; why
  configd's plugins themselves start only +125 s after our driver (launchd's order, the boot's CPU and disk load) is
  [U]: the Mac's session folder has the lines, this box (load 18-36 from other agents' builds on 2026-11-15) could not
  run a PC boot to the naming in the time it had.

**Fixed: the driver brings en0 up itself when it is attached** (`OneiOSWifi.cpp`: `IO80211Interface::
attachToDataLinkLayer` after the family's, then 50 ms later on a thread call `ifnet_set_flags(IFF_UP)` and
`ifnet_ioctl(SIOCSIFFLAGS)`, which makes the family's `syncSIOCSIFFLAGS` enable the controller as the socket ioctl
does). IFF_UP is only the administrative flag: IPConfiguration still attaches IPv4 and IPv6 and runs DHCP when its turn
comes (and sets IFF_UP again, a no-op). [I] That wifid shows Wi-Fi on and takes the switch once en0 is up (its
auto-join lists `Interface not up` among its reasons to hold, and Wi-Fi came on by itself at the IFF_UP on the phone).
`oneios-wifi-up=0` leaves it to configd. Line: `ONEIOS WIFI: en0 brought up by the driver when attached, +S s after the
driver's start -> 0 (...)`; `first enable (IFF_UP)` then names `kernel_task` at about the naming's time.

**A lasting disk line** (xnuhost `blk.rs`): every 30 s per disk with requests, `disk data: 30 s: reads N (M MiB), writes N
(M MiB), flushes N in T ms (max X ms)`, at the stop the same `since the start`, and the first 16 flushes of 500 ms or
more as they happen (`disk data: a flush took N ms (fdatasync; the guest's other requests to this disk waited)`). A
guest flush is an `fdatasync` of the whole `data.img`; on a kernel that takes `VIRTIO_BLK_F_LATE_FLUSH`
(main's "Disks" in `docs/booter.md`) the flush thread serves it off the vCPU, otherwise inside the guest's notify
while the guest's disk driver holds its one gate, so every other request of the guest to that disk waits behind it;
whether the phone's 6.4 s plist
lock was a flush is what this line says next session. [F, PC, a write-and-flush test on this box's btrfs SSD] a flush
of 20 to 200 MiB written since the last took 40 to 350 ms, and starting the host's writeback early
(`sync_file_range`) did not shorten it, so that was not added.

**Phone proof**: `ONEIOS WIFI: en0 brought up by the driver when attached` within a second of `first naming`,
`first enable (IFF_UP): by kernel_task[0] +N s` with N the naming's; Settings' switch answering at once (a `sets 19` at
the owner's tap); the `disk data:` lines and any `a flush took` around configd's `lock held for` lines.

### Wi-Fi does not join: every scan result filtered out (fix-wifi-join, 2026-11-13; partly done)

**The phone** (c1223f8 session, iOS's own log): wifid knows 2 networks (`Fetched 2 known networks from the cache`),
auto-join scans (`AUTO-JOIN: Discovering known networks (maxScanCycles=1, maxScanChannelCount=3, maxScanSSIDCount=9,
minRSSI=-80)`), and CoreWiFi drops every result: `CWFFilteredScanResults ... All scan results are filtered out.
mutableScanResults count: 0, scanResults count: 1..7` (32 times), `AUTO-JOIN: Scan Results (0)` (21) and `Scan Cache
Results (0)` (12); also `Could not read APPLE80211_IOC_CHANNELS_INFO err=-3903` (13) and 17 wifid entries of the fault
type (their messages were not read here).

**Read in 24A446** (the dyld cache, with `ipsw dyld disass/xref/str` and `ipsw class-dump`; nothing of Apple's kept):
- `_CWFFilteredScanResults` (CoreWiFi) drops a result for, in this order: `age` above the filter's `maximumAge` (when no
  `minimumTimestamp`), `timestamp` below `minimumTimestamp`, `RSSI` below `minimumRSSI`, a channel (number and band) not
  in `channels`, a FILS discovery frame, not in `includeScanResults`, a background scan result, a hidden network, BSS
  type, SSID, short SSID, network-name prefix, the predicate, duplicates and the merge policy. Each reason has its own
  line (`[corewifi] Filtering based on maxAge (...)` and so on) at the info level, so the phone's log, which keeps the
  default level, does not have them.
- `-[CWFScanResult timestamp]` is the scan record's `TIMESTAMP`; `-[CWFScanResult age]` is
  `(clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW) - timestamp) / 1000000` (ms).
- IO80211.framework's `__addScanResultToList` reads `AGE` (32 bits) at 0x84 and **`TIMESTAMP` (64 bits) at 0x8d0** of the
  2280-byte record (this doc called it "an address" before), plus a byte at 0x8d8 and 32 bits at 0x8dc when a
  property of its own is set. Our driver leaves 0x8d0 zero, so every result's `age` is the phone's uptime.
- Auto-join (`-[CWFAutoJoinManager __performScanWithChannelList:SSIDList:passive:dwellTime:maxCacheAge:cacheOnly:...]`)
  calls `setMaximumAge:` on its filter twice right before `_CWFFilteredScanResults`.
- So [I, strong; the info-level reason line would prove it]: **every result fails the `maxAge` filter because its
  `TIMESTAMP` is 0**. The Settings list does not filter by age, which is why networks showed there.
- `APPLE80211_IOC_CHANNELS_INFO` (207, refused by our driver): IO80211's `Apple80211GetWithIOCTL` reads a 10016-byte
  record: the count (16 bits) at 0x0c, then per channel i (at most 400) the number at 0x32e+i, indoor-only 0x4be+i, DFS
  0x64e+i, passive 0x7de+i, 40 MHz 0x96e+i, 80 MHz 0xafe+i (bytes), a 32-bit bitmap at 0x12d0+4i, a 6 GHz byte at
  0x1aa0+i (`CHANNELINFO_BAND_NUM`: 1 with it, else 0 below channel 15 and 3 above). wifid reads CH_NUM, DFS,
  BAND_NUM, 40MHZ and 80MHZ, and retries 6 times, 0.5 s apart, on EBUSY, ECONNREFUSED or -3905.
- wifid's `sets 25 -> 102` is `APPLE80211_IOC_HOST_AP_MODE`, refused on purpose (see "en0 late").

**Done here (host-tested, in the runtime):** the bridge sends the radio's channel list to the guest after `OW_HELLO`
(`OW_CHANNELS`, `drivers/net/oneios_wifi_proto.h`): on the phone from nl80211 (a split `NL80211_CMD_GET_WIPHY` dump for
wlan0, `nl_bands` in `frames.rs`: each channel that is not disabled, with passive, radar, indoor-only, no-40
and no-80 MHz flags), with `wifi=sim` a fixed list (38 channels). Log line: `wifi: N channels of the radio for the guest
(F MHz to L MHz)`. The guest drivers of main ignore the message (an unknown type), so it is harmless until the driver
below is in. `test_wifi`: 162 checks (the band parser on a constructed attribute tree, cut and split cases; the sim's
channel message).

**The guest driver's half** is in `OneiOSWifi.cpp` since the hand-over of 2026-11-13: it was kept as a diff until
then, applied in the integration tree of that day and **compiled** in its kernel (`HOSTED_OUT=integ`, the prelink
audit 0 failures, `stubs-check` 666 good); **not booted yet**. It: stamps each BSS with the continuous-clock time the radio saw it
(`mach_continuous_time` in ns minus the host's `age_ms`) and writes it at 0x8d0 of every 2280-byte `SCAN_RESULT`
(and "now" for `CURRENT_NETWORK`); answers `CHANNELS_INFO` from the host's list (built-in list until one came);
builds `SUPPORTED_CHANNELS` from the same list (active unless passive, DFS flag 0x100 on radar channels); logs
`the host's channels: N, F MHz to L MHz`, `channels info: N channels (the host's|the built-in list)` and once per boot
`scan record 1 (...): channel, flags, RSSI, noise, SNR, capability, beacon, BSSID, name length, rates, age, TIMESTAMP ..
(.. ms before now), element bytes`; the log line buffer grows to 384 bytes.

**Next, in order:**
1. Boot the PC with `--set wifi=sim` (a kernel built from `main`; the archive is `oneios-tool kernel gen net`):
   `scan record 1` must show
   a TIMESTAMP a few ms before now, `channels info: 38 channels (the host's list)`, and wifid's log (`ioslog --proc wifid`)
   `APPLE80211_IOC_CHANNELS_INFO returned 38 channels in list` instead of `Could not read`.
2. On the phone: a join to a known network in range. Lines: `ONEIOS WIFI: scan record 1`, `wifi: N channels of the
   radio`, `ONEIOS WIFI: join: ...`; in iOS's log `AUTO-JOIN: Scan Results (N)` with N > 0 and `Found matching network`.
   If results are still filtered: turn on CoreWiFi's info level for the session (or read `oneios-tool ioslog show
   --type info`, if the store keeps it) for the `Filtering based on ...` reason.
3. The 17 fault entries of wifid: `ioslog show --proc wifid --type fault` (their messages); not looked at yet.
4. configd's 22 s between `*STACK*` and en0's name (InterfaceNamer): the next boot's `oneios-ubt` reports of configd
   (0061) name where its InterfaceNamer thread is in those seconds.


**On the phone with the driver's half (main 9f6dc38, 2026-11-14): Wi-Fi still "just keeps scanning".** The driver's
side works: `scan record 1 (2280 bytes asked): channel 6 flags 0xa, RSSI -65, noise -95, SNR 30, capability 0x1431,
beacon 100 TU, ..., age 2328 ms, TIMESTAMP 16830238088697 ns (3951 ms before now), 302 element bytes`, `channels info:
63 channels (the host's list)`, 20 `scan done` of 7 to 25 networks (host error 0); `first naming` +96.5 s, `first
enable` +134.0 s, `first scan request` +248.1 s after the driver's start. Still no `sets 20` (join).

**Read for it (fix-wifi-join-2, 24A446's dyld cache):**
- The record's numbers agree: age 2328 ms is the host's (nl80211's) at the moment the guest got it, TIMESTAMP is that
  moment minus the age, and the record was asked for 1.6 s later (3951 ms). The clock: `TIMESTAMP` is
  `mach_continuous_time` in ns (kernel), `-[CWFScanResult age]` is `clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)` minus
  it, and CLOCK_MONOTONIC_RAW is `mach_continuous_time` scaled by `mach_timebase_info`, which is the kernel's
  `rtclock_timebase_const`, set from the same frequency as `absolutetime_to_nanoseconds` (`osfmk/arm/rtclock.c`); at the
  time of that trace the guest's timebase was unscaled (19.2 MHz), and since 2026-11-28 xnuhost scales it to 24 MHz via
  `droidvm-timebase-hz=24000000` + the `xs_handler` stub fast-path (`docs/booter.md` 2.4).
  [I] So the age CoreWiFi computes is the right one; not seen in a log.
- Auto-join's filter (`__performScanWithChannelList:...`) is the scan's own `CWFScanParameters`: BSS type, PHY mode,
  include-hidden, `addScanDurationToMaxAge`, the channels (the known networks' recent ones), the SSID list, dwell time,
  scan flags and type, acceptable cache age; then `maximumAge` = the `maxCacheAge` argument, plus the scan's duration
  in ms (CLOCK_UPTIME_RAW) when `addScanDurationToMaxAge`. The value of `maxScanCacheAge` comes from wifid's
  auto-join parameters and was not found statically. A result seen during the scan is younger than the scan.
- `_CWFFilteredScanResults` reads of each result: `age`, `timestamp`, `RSSI`, `channel` (number and band: CoreWiFi's
  `channelWithNumber:band:width:` with width 0, the band from the channel flags; 0xa is 20 MHz and 2.4 GHz, right),
  `scanFlags`-dependent background and FILS checks, `BSSType` (`isESS`/`isIBSS`: IO80211 makes `AP_MODE` 2 from the
  capability's ESS bit, so 0x1431 is ESS), `SSID`, `shortSSID`, `networkName`, `isPasspoint`. Not the security, the
  PHY mode or the known network's state: those come later, in auto-join's own candidate checks.
- **Fixed here: `PHY_MODE` at 0x8e0** of the record (IO80211 reads 32 bits there after `AP_MODE`) was zero (no mode).
  The driver now gives the modes the network's band, rates and elements show (`APPLE80211_MODE_11A` 0x2, 11B 0x4,
  11G 0x8, 11N 0x10 with HT Capabilities, 11AC 0x80 with VHT Capabilities, 11AX 0x100 with the HE extension element),
  in `SCAN_RESULT` and `CURRENT_NETWORK`, and `AGE` (0x84) is now the age as of the answer (now minus TIMESTAMP), not
  the host's at arrival. `scan record 1` says `PHY 0x..` (the line is shorter since: `scan record 1 (2280 B): ch .. flags .. RSSI .. noise .. SNR .. cap .. beacon .. BSSID .. name .. B .. rates age .. ms TIMESTAMP .. ns (.. ms ago) PHY 0x.. IEs .. B`; the console cut the longer one at about 250 characters). [I] Whether PHY mode 0 was what auto-join refused: not
  known (it is not one of the filter's checks; auto-join's scan sets a PHY mode of its own). On the PC: `scan record 1 (2280 bytes asked): channel 6 flags 0xa, RSSI -48, ..., age 34 ms, TIMESTAMP .. (34 ms before now), PHY mode 0xc` for the made-up 2.4 GHz network (11b and 11g; the line of that build was cut by the console after it).
- **Fixed here: the reason becomes visible.** CoreWiFi's reason lines are at the info level, which the store does not
  keep. Hosted 0070 (`oneios-log-persist=com.apple.WiFiManager`, off by default) writes the Data volume's logging
  override before launchd so that info-level messages of that subsystem are kept (`kernel/patches/oneios-hosted/README.md`,
  0070). On the PC it works: with `oneios-log-persist=com.apple.WiFiManager` iOS's log kept wifid's info-level `[corewifi]` lines (14 in the first minutes of a `wifi=sim` boot, none expected without it: the system has no preference of its own for that subsystem).

**For the next phone boot:** `oneios-log-persist=com.apple.WiFiManager` in the image's `xnuhost.conf` (with 0061's
`oneios-ubt=configd,wifid,logd oneios-ubt-at=20 oneios-ubt-every=10 oneios-ubt-count=18`). In `xnuhost.log`:
`oneios-logpersist: com.apple.WiFiManager: info kept (...)`, `ONEIOS WIFI: scan record 1 ... PHY 0x..`. The Mac's
manual tap of a network tests the join path apart from auto-join (`ONEIOS WIFI: wifid[..] sets 20` and `join: layout
656 ...`).

**Searches after the return** (`oneios-tool ioslog show data.img --boot last --sort`, plus):
- `--proc wifid --grep 'Filtering based on|Filtering BG|Filtering FILS|Filtering hidden|Filtering duplicate|All scan results are filtered out'`:
  the reason for each dropped result (needs 0070's file; otherwise add `--type info` and see whether the store kept any).
- `--proc wifid --grep 'AUTO-JOIN: (Discovering|Scanning|Scan Channels|Scan Hidden|Scan .*Results|-- |Found matching|Skipping)'`:
  what auto-join scanned for (the channels and hidden SSIDs it asked), what came back, and why a candidate was skipped.
- `--proc wifid --grep 'age=[0-9]+ms'`: CoreWiFi's own description of a result (`age=%lums (%llu)`, the age and the
  timestamp it computed); an age of hours would be a clock mismatch after all.
- `--proc wifid --grep 'known networks|KnownNetwork|disabled|lastJoined|autoJoin'`: the 2 known networks and whether
  either is disabled for auto-join.
- `--proc wifid --grep 'ASSOCIATE|Apple80211Associate|join'` and xnuhost.log's `sets 20`: the join path, for the manual
  tap.
- `--proc wifid --type fault`: the 17 fault entries' messages.
- The known networks: `oneios-tool image apfs-copy --volume 2 --newest data.img /preferences/com.apple.wifi.known-networks.plist DIR`
  (the Data volume is `/private/var`), then compare their SSIDs and channels with the networks in range (the last
  `wifi:` scan lines, or `wifictl scan` in One UI).

**iOS's own log of the same session: auto-join is off by the user's setting** (`AUTO-JOIN: Auto-join aborted (...
error=(1 'Auto-join is disabled by user (and not in priority link setup)'), reason=DisabledByUser)` 19 times,
`WiFiManagerGetUserAutoJoinState: user auto join state 0` 18 times and `... state 1` 19 times, `WiFiManagerIsAlwaysOnWiFiEnabled:
user auto-join disabled.` 14 times; `CWFFilteredScanResults` no longer among the top lines). Read in 24A446's wifid
(`/usr/sbin/wifid`, `llvm-objdump` and its strings): `WiFiManagerSetUserAutoJoinState(manager, state, trigger)` has 10
callers. All but two set it to 1, each with its own log line: trigger 1 and 6 and 8 (enabling paths), 2 `Forcing
auto-join to be enabled for network %@`, 3 `reseting user auto join due to restart` and `... after first unlock due to
device restart`, 4 `enabling user auto join due to motion state`, 5 `enabling user auto join due to time (date: %@)`.
**Only trigger 0, a client's request over XPC, sets it to 0**, logged as `Set user auto join enabled requested by "%@"
enabled %d` (the client's name in the quotes; Control Center's Wi-Fi button is such a client: its strings `Control
Center`, `Control Center/3rd Party Client`, `Control Center Widget`, `ControlCenterToggled: state:%d`). The state is
kept in wifid's plist with the place and date of the disabling (`UserAutoJoinState`, `UserAutoJoinDisabledLoc`,
`UserAutoJoinDisableTimestamp`), so it survives the session in the kept Data store; wifid turns it back on by itself by
time, by motion or by a new location (location needs location services: [I] ours may never give one). Nothing of
ours sets it: no driver request or event reaches that setter. [I] The 0 came from a tap of Control Center's Wi-Fi
button (which on iOS means "disconnect, no auto-join until tomorrow") in this or an earlier session; the client's line
says it.

**`maxScanChannelCount=-1`** (3 before #22): -1 is "no limit": with the channel list from `CHANNELS_INFO` (63) auto-join
may scan all of them. [I] Right; it was limited to 3 while wifid had no channel information.

**For the Mac, after the return** (`oneios-tool ioslog show data.img --boot last --sort --proc wifid`, plus):
- `--grep 'Set user auto join enabled requested by|user auto join state [01] trigger|ControlCenterToggled|control center state changed'`:
  who turned user auto-join off and when, and each change with its trigger number (0 a client, 1-8 the enabling paths
  above).
- `--grep 'date to enable user auto join|disabled location for user auto join|enabling user auto join due to'`: when
  wifid will turn it on again by itself.
- To turn it on now: in iOS, tap Control Center's Wi-Fi button once more, or turn Wi-Fi off and on in Settings, or tap
  a network in Settings (a manual join does not need auto-join).
- **Is a known network in range** (without sending the names anywhere): copy the store's
  `/preferences/com.apple.wifi.known-networks.plist` (`oneios-tool image apfs-copy --volume 2 --newest data.img
  /preferences/com.apple.wifi.known-networks.plist DIR`) and read it on the Mac (`plutil -p`). For each of the 2 entries
  (`wifi.network.ssid.NAME`): its `SSID`, its security (`SupportedSecurityTypes` or the profile's security keys), its
  `BSSList` channels, `AddedAt`, `JoinedBySystemAt`, `JoinedByUserAt`, and any `Disabled`, `AutoJoinDisabled` or
  `__OSSpecific__` auto-join keys. Compare the SSIDs with the networks One UI sees at the same place (`wifictl scan` on
  the phone in One UI prints each network's name and security) or with iOS's Settings list. What the answers mean: no
  known SSID in the scan: nothing to join, iOS behaves as designed. A known SSID in range but `AutoJoinDisabled` or
  `Disabled` set: iOS will not join it by itself (a per-network setting). A known SSID in range, enabled, and user
  auto-join back at 1, but still no `sets 20`: a fault on our side; then the `Filtering based on` lines (0070) and the
  `AUTO-JOIN: Skipping` lines say why.

### Settings uses a full core while the password sheet is open (fix-settings-wifi-cpu, 2026-11-15)

**Superseded (fix-hapticd, 2026-11-15):** the 8644ae9 sessions had #37's scan reuse and Preferences stayed at
102-110 %, in every text field, not only this sheet: the load is each key's Core Haptics call waiting for a server that
gave up at its start (section 5, "Core Haptics' server gave up"; hosted 0078). The scan findings below stand as Wi-Fi
fixes.

**The phone** (main 3233fed, 2026-11-15): `oneios-cpu: 10 s: Preferences[181] 106-111%` for minutes (kernel share 20-25 %),
backboardd 30-50 %, kbd 18 %, typing lags; touch is not it (`706 HID events queued ... 0 dropped`, 0.4-0.7 ms).
Preferences' top messages in iOS's log: 724 pairs of `ProcessSignpostStart/End [com.apple.UIKit:TableView]`, 493
`Create send gesture actions`, 17 `Error __WiFiManagerClientAddDevice: for device ... using server port`, 8 `WiFi
Sharing functionality not available from Sharing`; 63 `AUTO-JOIN: Scan SUCCEEDED` in the session; `ONEIOS WIFI: event
10 for en0` among the driver's first 24 events.

**What our side sends, read in the code and in 24A446 (proven unless marked):**
- **Event 10 is `APPLE80211_M_SCAN_DONE`** (1 POWER_CHANGED, 2 SSID_CHANGED, 3 BSSID_CHANGED, 4 LINK_CHANGED, 9
  ASSOC_DONE). The driver posts it once per scan of the host's, and only for a scan a client asked for (`SCAN_REQ` 10 or
  `SCAN_REQ_MULTIPLE` 86); a request while a scan runs gets that scan's one event. On the PC with main's driver
  (`wifi=sim`, 2026-11-14) wifid asked for 33 scans in 102 s, in pairs 0.1 s apart every 6.1 s, and got 33 SCAN_DONE: the
  event rate is wifid's request rate, one for one. On the phone the 63 auto-join scans match. No BSSID, RSSI or link
  event is posted outside a join or a leave (SSID_CHANGED, BSSID_CHANGED and LINK_CHANGED only when the link was up,
  ASSOC_DONE once per join), and the host's 2-second `OW_STATE` while joined posts nothing.
- **Who asks: locationd, two scans every 6 s, for ever** [F, the PC boot of this branch, iOS's own log]: every scan
  request in the boot was wifid's `Async scan requested by "locationd" for 1 iterations with maxage=0` (116 of 116 in
  the first minutes of scanning), a 2.4 GHz scan of channels 1, 6, 11 and then one of 2 to 13 0.1 s later
  (`WiFiDeviceManagerIs5GScanRequest: 2GHz Scan request because channel 1|2 is requested`). locationd's Wi-Fi
  positioning gets no fix (`@WifiAps, lookiter, ..., notindb`, `@WifiFlow, outcome, nofix`, `wifi fix is insufficient as
  it is invalid`: its access point database has none of them and there is no network to ask) and no GNSS to fall back
  on, so it sets the next scan 6 s on (`@WifiTimer, set, locreq, 6`, `WifiTimer, nextscan, ..., haveLoc, 0, codepath,
  Unassociated`), with location services off system-wide (`location disabled system-wide, denying executable ...`,
  `BigSwitch 0`); its Wi-Fi provider was started by its own location controller (`WlpReg, 1, loccontroller`,
  `@ClxProvider, start, wifi, desiredAccuracy, 100.0`; which client holds it is private in the log). Each answer goes
  through wifid's whole scan path (`{SCAN+} Attempting Apple80211ScanAsync`, `WiFiScanObserver ingestScanResults`,
  `WiFiSettlementObserver _handleScanResults`, `Locationd scan done.`). The rate line of that boot, every minute for 8
  minutes: `events 10x20; scans asked 20 (started 20, joined 0, refused 0), done 20 (2 networks), ...; records 40; power
  sets 0 (changed 0); by wifid 20/40`. [I] On the phone, where a radio scan takes seconds, that is a radio that scans back
  to back, and auto-join's, Settings' and a join's commands wait in wifid's queue behind them.
- **Fixed: a scan request within 8 s of the end of the last good scan gets that scan's records again** (their own
  ages and TIMESTAMPs, so an age filter sees how old they are), its SCAN_DONE 20 ms later (IO80211 marks the async scan
  pending around the ioctl), and no radio scan. The rate line counts them as `reused`. A scan that timed out or failed,
  and power off, end the reuse. The events stay one per request (wifid asked for each): what goes is the radio time.
  The PC boot with it (`wifi=sim`, kernel.kc d846437d), 5 minutes of rate lines: `events 10x20; scans asked 20 (started
  5, reused 15, joined 0, refused 0), done 20 (2 networks), timed out 0; records 40; ...; by wifid 20/40` (18 and 19 in
  two of them): 5 radio scans a minute instead of 20, and every request still ended in wifid (`Async scan requested by
  "locationd"` 49, `Completed Apple80211ScanAsync` 48 with the 49th running, no `Thread mismatch` or `scan loop
  unexpected exit`), each reused answer read in full (2 records and the EIO).
- **Rates, before and after, on the PC** (`wifi=sim`, SCAN_DONE and radio scans per minute): main's driver 19.5 and
  19.5 (2026-11-14: 33 in 102 s); the first commit (per-reader cursor, power and no-radio fixes) 20 and 20; with the
  reuse 20 and 5. POWER sets: none in any PC boot (nobody turned Wi-Fi off and on). Not run on the phone.
- **On the phone, the lines that prove it**: `ONEIOS WIFI: 60 s: ... scans asked N (started S, reused R, ...)` with S
  about one per 8 s at most while locationd scans, `events 10xN` equal to `scans asked` minus `refused`, power events
  only with `(changed N)` and `power 1 (as it was: no event)` for a set that changed nothing; in iOS's log
  (`ioslog --proc wifid --grep 'Async scan requested by'`) who asks, and `--proc locationd --grep 'WifiTimer, set'` its
  interval. [I] Whether Preferences' load falls with it is for that session's `oneios-cpu:` lines.
- What a SCAN_DONE does in a client [F, IO80211.framework `_eventRead`]: a client with an asynchronous scan of its own
  pending reads the records (`_getAsyncScanResults`: `SCAN_RESULT` until `EIO`, which is the expected end); any other
  client that monitors the event gets its callback with code 10 and no data. The event goes to every client's event
  socket (wifid, wifip2pd, ...).
- **Fixed: one `SCAN_RESULT` cursor for every reader.** Two loops that ran together split the list between them, and a
  loop that stopped early made the next one start in the middle, so a reader could get a different part of the same
  scan each time. Now each reading thread has its own cursor (eight slots, freed at its `EIO`, the least recently used
  taken when all are in use), reset when a new scan finishes. [I] On the PC only wifid read records; whether two readers
  ever overlapped on the phone is not in its log.
- **Fixed: `POWER_CHANGED` at every `POWER` set**, also a set to the state the driver already had. wifid reads the power
  on that event and tells its clients (Settings' switch, Control Center), which redraw. Now the event (and `OW_POWER` to
  the host) only when the state changes; the first four sets that change nothing say `power 1 (as it was: no event)`.
  [I] How often wifid set it on the phone is not in the lines we have.
- **Fixed: a scan with no radio got an empty SCAN_DONE at once** (power off, or the host not answered yet): an event for
  a scan that never ran, which a daemon that scans again on an empty list answers at once. Now the request is refused
  (`ENETDOWN`) and nothing is posted.
- **A lasting rate line**: `ONEIOS WIFI: 60 s: events 10x6 4x1; scans asked 6 (started 3, reused 3, joined 0, refused 0), done 6
  (2 networks), timed out 0; records 18; power sets 0 (changed 0); by wifid 6/18` (scans asked / records read per
  process), one a minute while anything happened. It says on the next phone boot whether iOS asks again and again and
  who.
- **`__WiFiManagerClientAddDevice` error** [F, MobileWiFi]: the client logs it when it is told a device is attached
  that its own device table already has (`CFDictionaryContainsKey` on the interface name, then `.cold.3`); the calls
  come from `WiFiManagerClientDispatchAttachmentEvent` (wifid's attach notice) and from the reconnect in
  `__WiFiManagerClientGetOrReconnectServerPort` (after wifid's port died, the client copies the device list and adds
  each again). Our interface is attached once (`attachInterface` at the controller's start, no detach) and the driver
  has no path that publishes it again. On the PC boot of this branch the error came once to three times in each
  process that has a Wi-Fi client (UserEventAgent 1, rapportd 1, apsd 2, locationd 3), with en0 attached once and
  wifid not restarted: one per client object that starts while wifid has the device (the device list it copies and
  the attach notice name the same en0), not an interface that comes and goes. [I] Preferences' 17 are 17 such client
  objects (one per Wi-Fi view it opens); harmless.
- [I] **Preferences' own load is not shown to come from Wi-Fi events.** 724 TableView signposts over the session are
  about 60 list reloads of about 12 cells, close to the 63 scans (the Wi-Fi list redraws per scan, as on an iPhone);
  `Create send gesture actions` is UIKit's `_UIGestureRecognizerSendActions` signpost (one per gesture action: the
  typing). WiFiKit's own lines (`UI scan results updated: N networks`, `partial scan results`, `scanning did finish`)
  were not among the top messages. The password sheet's Sharing query (`SFClient wifiPasswordSharingAvailability`, 8
  answers "not available") is iOS's and not a loop at 8.

**Auto-join "disabled by user"** (`UserAutoJoinState` 0): set only by a client's XPC request (#34). Settings' Wi-Fi page
says so in words when it is: `New Wi‑Fi network connections have been turned off from Control Center.`
(WiFiKitUI's `kWFLocUserAutoJoinDisabledWarning`). Nothing of ours reports Wi-Fi off: `POWER` answers on unless a client
set it off, `STATE` follows the station, no power event is posted without a change (since this fix), and a link event
is posted only around a join. A Control Center Wi-Fi button that shows off is turned on by a tap, which sets auto-join
on, not off; the 0 comes from a tap on a button that showed on (Wi-Fi on, not joined: "disconnect until tomorrow").
**To turn it on again: open Control Center and tap the Wi-Fi button once** (it turns blue; wifid logs `Set user auto
join enabled requested by "..." enabled 1`). The Settings switch off and on, or a tap on a network, also works.

### Missing, unknown

- Seen in a session (2026-11-12): wifid takes en0, scans, lists the networks, joins an open network through the
  vendor's supplicant; frames cross both ways; the give-back at the return. [U] still: what `ASSOCIATE` carries for
  a secured network on iOS 27 (a passphrase, or the 32-byte key: the driver's log line says which), DHCP by
  configd (the bridge logs it now), the internet, a wrong password, a WPA3 network.
- [U] What the vendor stack does when system_server stops: whether the supplicant stays up with wlan0 (the bridge
  handles both: it takes the interface, or adds it), whether the Wi-Fi HAL or wificond take wlan0 down.
- [U] Whether the supplicant's callbacks reach our process (binder calls from `hal_wifi_supplicant_default` into
  `ksu`; KernelSU allows binder calls into its domain [I]). `registerCallback` fails with a line naming SELinux if
  the supplicant cannot ask our object for its descriptor.
- [U] One UI joining its network again after the return without help.
- wlan0's address is a random one when One UI is not joined, so iOS's en0 can have another address in the next
  session (a new DHCP lease). The factory address is not set by the bridge (the framework sets wlan0's address
  through the Wi-Fi HAL; the bridge does not use that HAL).
- A WPA3-only network when iOS gives the 32-byte key instead of the password: not joinable (logged).
- Enterprise (802.1X) networks, WEP, hotspot (iOS's Personal Hotspot), AWDL/AirDrop: not in the first version.
- The fork's return does not run `wifictl restore` after a kill yet (`oneos/interface.md` section 6).
- Mobile data (rmnet) as the uplink: not with this design (no NAT); not planned.
