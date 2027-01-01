# Wi-Fi and local networking

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

For native iKernel, check association, the DHCP lease and local discovery separately. Use the [AirDrop guide](airdrop.md) for native discovery. Hosted XNU uses its own station and guest interface. Start with the [native join results](#native-wi-fi-join-results) or [Control Center](#control-center-and-wi-fi-settings).

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 3. Wi-Fi and network

The native guest [pins each reader's scan results](../runtime/ikernel/PORTING.md#wi-fi-scan-generations)
through the terminating `EIO`. A new scan or current-network lookup can refresh
the cache while another client finishes the previous list. Host tested only.

For native iKernel, see [known-network discovery](port-handoff/wifi-autojoin.md) for guest clock
conversion and scan cache aging. [Native access point selection](port-handoff/boot41-bssid.md)
keeps a specific guest choice and favors a strong 5 GHz radio on eligible automatic joins.
The [native AWDL scheduler](port-handoff/boot42-awdl.md) also spaces out wildcard
visits while a transfer is using that radio. The [S24 Ultra transfer test](port-handoff/boot43-awdl.md)
compares the same local download across takeovers and One UI. The
[Wonder bridge](port-handoff/boot44-wonder.md) distinguishes advertised
hopping support from successful setup. Explicit services keep their normal cadence.
The [AWDL interface tests](port-handoff/awdl-test-isolation.md) use a fixed cellular
roster so a concurrent mock modem cannot move the AWDL records between reads.
Boot 42 joined at 5220 MHz and released the selection before DHCP. The [Bonjour and AirPlay checks](airdrop.md) cover interface indices
and multicast after DHCP. [VideoToolbox streaming](port-handoff/airplay-codec.md) covers the separate
encoder path. The S24 Ultra reached 498×1080 and 1920×886 H.264 on 24C69.
The first receiver test froze after the initial picture. The encoder helper now waits
for an actual picture when the codec returns its parameter sets separately.

On Boot 36 the first Wi-Fi configuration had no address. The next attempt obtained a lease
15.12 seconds later. App Store started during the gap. Native takeover now retries early
address failures after 500 ms, doubling the interval up to 15 seconds without repeating the
Wi-Fi join. The [resolver file](port-handoff/native-dns.md) changes with the primary network.
The host no longer treats the gateway as a DNS server without an advertised DNS address.
Host tests cover delayed DHCP, retry bounds, cellular failover and offline DNS.
On the phone, check the time from `join done` to `DHCP lease` when the first attempt fails,
then confirm `phone ikernel status` shows an address, gateway and DNS servers.

### Native Wi-Fi join results

The S24 Ultra reports [#643](https://github.com/akshaynexus/OneiOS/issues/643)
on 24B156 and [#645](https://github.com/akshaynexus/OneiOS/issues/645) on 24C69
show 13 and 7 successful scans respectively with native runtime 0.1.123. Both
delivered a 2,280-byte scan result. Neither recorded a join request or a rejected
association. The captures lack the guest Wi-Fi daemon's reason for stopping there.

Those two sessions and [#646](https://github.com/akshaynexus/OneiOS/issues/646)
on 24C69 all logged `unhandled APPLE80211 req=29 set=0` after receiving scan
records. The native bridge only handled the write side of DEAUTH. A read
now returns a versioned record with a zero reason and peer before the first
join, or the reported reason and former peer after an involuntary disconnect.
The record is independent of the current AP and clears on power-off or a new
join. Reading it never disconnects the radio or advances a scan.

The host socket replay now reads request 29 between a scan result and a
simulated association. The native control tests also cover link loss and
reset. Phone not booted. The captures do not establish whether this error
alone stopped the guest from attempting to join.

The native host also lost a directed probe when a general scan was already
queued, running or about to return cached results. The worker now preserves
the latest requested SSID and waits for a scan that includes its probe before
sending scan completion. Clearing the cache during delayed reuse forces a
fresh scan. Repeated requests for the same target share a radio operation.
The host regression covers both races. The reports do not record the target
of each probe, so this is still unverified on the S24 Ultra. Look for
`first JOIN request`, `join done: associated` and `DHCP lease` in sequence.

On both builds, [the guest scan reader](../runtime/ikernel/PORTING.md#wi-fi-scan-generations)
now forwards the first usable SSID in a request 10 list when the inline name
is empty. After another client turns Wi-Fi on, the reader checks a cached
off state again before ending the scan. The host replay reaches a simulated
5 GHz WPA2 join. The original captures do not show the requested SSID fields.

A host test found a scan mismatch with two WPA2 networks whose 32-byte names
differed by one non-UTF-8 byte. Converting the names to text made them identical
and the bridge could no longer match the selected network. The native bridge now
preserves the exact SSID bytes from the radio through AP selection and DHCP.
The reports omit the network names, so the cause of those alerts remains open.
Host tested only. With matching `xnuhost` and `ikernel` on the phone, check
`first JOIN request`, `join done: associated` and `DHCP lease` after selecting
a test network in Settings. Keep network names and keys out of reports.

On the [S26 Ultra running 24C69](port-handoff/wifi-autojoin.md#s26-ultra-on-24c69),
iOS requests a background scan batch before its first live scan. Native iKernel
returns the end of an empty batch without consuming any live results. The live
scan and current network records now hold up to 2,048 bytes of whole information
elements, so the old 1,024-byte cutoff cannot split a security field. Both the
BSD and IO80211 paths passed host tests. On-device association remains unverified.

The Wi-Fi control socket and the Apple80211 event socket deliver messages independently.
In a host replay a fresh `ASSOC_DONE` could leave Settings reading 0 (still running)
from a 250 ms state cache. The native guest now reads the current `ASSOCIATE_RESULT`
for both ioctl and IO80211 selector 0. Pending authentication and association snapshots
are never reused. Stable reads still share a snapshot. Host tests with a local control
socket cover completion, a rejected key and a successful retry. Phone not booted.

The S24 Ultra in session 63 completed its WPA2 handshake at 90035.145 s,
but the host reported the join at 90036.935 s with no address. DHCP succeeded
at 90038.485 s. In sessions 65 and 66 (one S23 Ultra recording), the handshake
finished at 7540.495 s and the host reported the join at 7543.382 s.
Both devices connected. Neither capture contains the reported failed manual
join, so they show the delay but cannot establish the cause of the alert.

The native radio worker used to wait for the entire address configuration
before reporting a successful association. DHCP alone can spend six seconds
waiting for a reply. It now sends the link and `ASSOC_DONE` events when the
supplicant reports `COMPLETED`, with the chosen AP and band from the callback
or the matching scan entry. `KEV_INET_NEW_ADDR` follows separately once the
address is configured. A delayed lease cannot complete a newer pending join.

In the local control-socket test the guest received no event while DHCP was
blocked before this change. It now sees the joined AP with no IPv4, gateway
or DNS until DHCP completes, then receives one address event. On a phone,
check that `wifi: supplicant: completed: joined` is followed promptly by
`wifi control: join done: associated`, then check for an acknowledged lease,
working DNS and traffic. Also test a rejected password and a correct retry.

In a host test, a rejection queued behind a second join to the same network
returned 21 (bad key) for the new password. The supplicant bridge now tags
each queued result with the selection that produced it. The worker ignores
older results, including a late success. State callbacks with a different
network ID cannot update the new AP or complete its handshake. Host tests
cover both retry orders and duplicate completion callbacks.

One more host replay admitted the retry after the worker removed the
original result from its queue. A failure already in progress could still
return 21 for the new attempt. The worker now checks again when it updates
the result and sends the event. An old success cannot start DHCP for a
replacement join. The regression tests both directions of this race.

The native host also matches the credential type when iOS asks for a
network by name. In a synthetic scan the strongest access point was
SAE-only at 6 GHz. The guest supplied a WPA2 key usable on a second
radio with the same name. The old join plan rejected it locally with
`EINVAL` before the supplicant could try the compatible radio. The worker
now looks for a fresh protected RSN entry advertising PSK and CCMP or
GCMP, excluding WPA1, TKIP, enterprise and OWE entries. Android still
chooses the AP. It receives the original key once. An explicit AP request,
a password for SAE, or an SAE-only network keeps its existing policy.

Additional native Wi-Fi join, scan, and capability fixes (host-tested only,
not yet phone-booted):

- `IOC_CARD_CAPABILITIES` in `runtime/ikernel/src/wifi.rs` now replies with
  `Answer::Bytes` so 0-length size probes succeed and `rq.req_len` is updated
  to 12 bytes, matching `OneiOSWifi.cpp`.
- `channel_of()` in `runtime/ikernel/src/wifi.rs` maps 6 GHz channel 2
  (`5935 MHz`) safely without integer underflow.
- `parse_associate()` accepts 64-byte ASCII hex PSKs (decoded into a 32-byte
  `KEY_PMK`, with temporary key buffers wiped) and rate-limits concise
  non-secret rejection logs (request length, version, auth flags, key length,
  cipher; never SSID or key bytes) for the first 8 rejected `IOC_ASSOCIATE`
  requests.
- `IOC_SCAN_REQ` forwards directed SSIDs from `apple80211_scan_data` v1 into
  `CTL_OP_SCAN` for hidden-network discovery (`"Other..."`), while keeping
  `IOC_SCAN_REQ_MULTIPLE` and invalid inputs as wildcard probes.
- `plan_join()` in `runtime/bridges/wifi/supplicant.rs` sets `set_pmf = true`
  and `require_pmf = true` whenever the scanned BSS advertises mandatory PMF
  (`pmf_required`), fixing 4-way handshake failures on WPA2-PSK-SHA256 and
  transition networks with mandatory PMF.
- `nl80211_dump_scan()` in `runtime/xnuhost/src/ikernel_host/net_uplink.rs`
  falls back to `NL80211_BSS_BEACON_IES` when `NL80211_BSS_INFORMATION_ELEMENTS`
  is empty or omits an SSID element, and `scan done:` logs a compact PII-free
  band and security summary (`2.4G`/`5G`/`6G`, `open`/`wpa2`/`wpa3`/`trans`/`pmf`).

### Control Center and Wi-Fi Settings

[Control Center disconnects from a network](https://support.apple.com/en-us/102412)
while the Wi-Fi switch in Settings controls power. The host used to
acknowledge a disconnect and wait for its worker to finish DHCP before
clearing the association. A second control socket still read link 5,
result 1 and the old network name. The host now clears the AP, address,
gateway, DNS and successful result before replying. Subscribers receive
one link-down sequence. The scan list and radio stay available. Powering
off also clears discovery and cancels old scans and joins. The
[guest state queries](port-handoff/wifi-control-center.md) distinguish
an AP in discovery from the one currently associated.
Each client drops unfinished scans when the radio turns off. A power-cycle
counter in the state reply also covers a client that sees only the final
on state. Its first scan after power-on starts with the new list.
During the short interval before Linux removes the old address, guest
interface queries already show en0 as idle with no routes to that AP.
Cellular and AWDL keep their addresses.

The radio worker can interrupt a DHCP exchange as soon as the user leaves
or retries. A disconnect or supplicant death ends the exchange only for
the matching radio selection. An old callback cannot cancel the next join.

The host regression uses separate command sockets and a third socket
for events. It covers a disconnect during delayed address configuration,
another disconnect, a full power cycle, rejoining and a final leave with
a lease. A socket pair exercises an interrupted receive and the next
successful read. All 24 network-control tests passed in 48 runs. Phone not booted.
Check that one tap removes the checkmark and a second client sees the
same association after reconnecting.

**Switches (2026-11-23, docs/switches.md):** `wifi-ring-wait=0` (a frame for iOS on a full ring is dropped at once),
`wifi-send-wait=0` (EAGAIN fails the frame), `wifi-buffers=0` (the kernel's socket buffers), `wifi-joined-scan=low|plain`
(no cached answer; plain: no scan flags) and the kernel's `oneios-wifi-rssi=0` (no RSSI_CHANGED) each turn one change of
cbf97ea or b704922 back. The defaults are those changes.

Design of 2026-11-12 (owner): **no NAT**. Wi-Fi works the way a Treble GSI gets it: in a session iOS is the only OS
that uses the radio, and it drives the vendor's own Wi-Fi stack. The tap, the private subnet and `oneios-net.sh` are
the old route; xnuhost runs them only with `wifi=tap`.

Native iKernel forwards regular lookups to Android's DNS service. A connected service's negative result
ends the lookup. During takeover the resolver settings published for iOS take priority. A valid negative
reply from that path also ends the lookup, avoiding a retry through the Android resolver. Host tests and
the Android arm64 compile check cover this behavior. The change still needs a phone check.

### AirPlay on native iKernel

An opted-in [CarPlay receiver](carplay.md#receiver-touch) now has a separate
display-bound touchscreen for up to five contacts. Its independent controls
service handles dials, buttons, hats and joystick directions. The ordinary phone retains its own digitizer and
edge gestures throughout receiver connection and removal. Host tests cover
the guest IOKit route. A physical receiver has not been tested.

The [screen sender](port-handoff/airplay-mirroring.md) uses the same
VideoToolbox service and [MediaCodec helper](../runtime/bridges/encoder/README.md)
as Camera. On Android 16 the helper checks NV12 stream support at open and
prefers hardware that accepts the requested dimensions and rates. It retains
the ordinary codec choice if the framework cannot confirm another encoder
or configuration fails. Devices that supply the parameter sets only at format change now
provide the AVC or HEVC stream description with the first picture. On the
phone, verify a receiver can decode the first picture and that the saved
[ReplayKit recording](userland.md#screen-recording) plays through the end.
The format changes are host-tested only.

Bonjour sockets can bind to a guest interface and read back that binding with
`IP_BOUND_IF` or `IPV6_BOUND_IF`. Setting interface zero clears the binding after a Wi-Fi
change. iKernel now does all three through the Linux socket and returns an error if the
kernel refuses the operation. The host regression uses UDP sockets for both address
families, including loopback and an unknown interface.
[XNU interface binding](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/netinet/in_pcb.c#L3027)

The native Wi-Fi worker rejects queued association requests after power-off and cancels
delayed scan completions. It discards the scan cache at power-off, so a queued scan after
the next power-on requests fresh results. iOS still chooses which network to join.

On the S24 Ultra, Boot 40 joined Wi-Fi before input, acquired a DHCP lease and found both
test receivers through the guest's Bonjour service. The owner reported 490 Mbps in Safari
on Fast.com. The [phone measurements](port-handoff/boot39-throughput.md#boot-40-on-the-s24-ultra)
cover the combined build. Two later leave requests still need investigation.
See the [native AWDL scheduler](port-handoff/boot39-awdl.md) and
[AirPlay connection path](port-handoff/airplay-connect.md) for the scope of these fixes.
Check audio playback and reconnection separately from discovery.

On 24C69 the owner heard Safari YouTube Music over AirPlay after a long
startup delay. The second [mirroring test](port-handoff/airplay-codec.md)
produced a moving but corrupted image. The next run cleared the corruption
but remained very slow. See the
[clock service investigation](port-handoff/boot42-clock.md#native-24c69-clock-daemon)
for the separate delay when routing Safari media.

### The phone [F, read on the owner's phone 2026-11-12 unless marked]

- Chip: Qualcomm WCN785x / FastConnect 7800 ("kiwi"): DT node `compatible = "qcom,cnss-kiwi"`, `supported-ids =
  <0x1107>` (`samsung/e3q_eur_openx_w00_r09.dts` line 17994); modules `qca_cld3_kiwi_v2` + `cnss2` (`ethtool -i
  wlan0`: driver `cnss_pci`); firmware `vendor/firmware/kiwi/` ([android_device_samsung_e3q@fb2ba30](https://github.com/samsung-sm8650/android_device_samsung_e3q/blob/fb2ba3010d59c0f38ddf81aef7fd9c78e2172860/proprietary-files.txt)).
- Android 17 (SDK 37) with the vendor image's HALs. `wlan0`: ifindex 44, MTU 1500. Offloads (`ethtool -k`): GRO on
  (can be changed), TSO and TX scatter-gather on and fixed, RX checksum on and fixed, LRO off and fixed. While One UI
  is not joined to a network, `disable_ipv6` is 1 on wlan0 and the interface has no address. **wlan0's address is a
  random one while One UI is not joined** (`06:e3:b9:7d:95:16` at 09:30, `8e:f6:ae:01:7e:c9` after a return restarted
  the framework): the address iOS's en0 gets is the one wlan0 has at the switch.
- **HALs (all AIDL, none HIDL)**, from `service list`, `lshal` and `/vendor/etc/vintf/manifest/`:

  | Service | Interface, version | Process (domain) |
  |---|---|---|
  | `android.hardware.wifi.IWifi/default` | AIDL `android.hardware.wifi` V1 (no version tag in the manifest; `android.hardware.wifi-V1-ndk.so`) | `android.hardware.wifi-service` (`hal_wifi_default`) |
  | `android.hardware.wifi.supplicant.ISupplicant/default` | AIDL `android.hardware.wifi.supplicant` **V2**: `getInterfaceHash` answers `5e5c6d9e5565999f73fa7f797f5b94616174745b`, the hash of AOSP's frozen `aidl_api/.../2` | `/vendor/bin/hw/wpa_supplicant` (init service `wpa_supplicant`, `disabled oneshot`, `interface aidl`: started on the first lookup; uid wifi) |
  | `vendor.samsung.hardware.wifi.ISehWifi/default`, `vendor.samsung.hardware.wifi.nan.IWifiVendorNan/default` | Samsung's AIDL extensions (`vendor.samsung.hardware.wifi-V1-ndk.so`, `...wifi.supplicant-V1-ndk.so`) | `vendor.samsung.hardware.wifi-service` |
  | `wifinl80211` (`android.net.wifi.nl80211.IWificond`) | the platform's nl80211 client (scans, station info) | `wificond` |

  The framework scans through wificond (nl80211), not through the supplicant: ISupplicant has no scan call.
- The supplicant's **control socket is closed to root** on this user build: `/data/vendor/wifi/wpa/sockets/wlan0`
  and `@android:wpa_wlan0` exist, but every `wpa_cli` command from KernelSU's `ksu` domain (PING, STATUS,
  LIST_NETWORKS, SCAN_RESULTS) timed out after 10 s; the client socket was created with the right owner (wifi:wifi,
  0660). Cause [I]: AOSP lets the supplicant send to a client socket only of the `su` domain and only on userdebug
  and eng builds (`hal_wifi_supplicant.te`, `userdebug_or_eng(unix_socket_send(hal_wifi_supplicant, wpa, su))`), so
  its replies to `ksu` are refused. Not used.
- On the [Galaxy S23 FE SM-S711B](https://github.com/akshaynexus/OneiOS/issues/641), scanning succeeded but
  the AIDL service lookup returned ENOENT four times. Join sessions now try the vendor HIDL station in
  that case. The fallback supports open and WPA/WPA2 personal networks. SAE and OWE require newer setters than HIDL 1.0.
  The [Snapdragon S22 Ultra](s22-ultra.md) uses HIDL 1.4 callbacks and can use a HIDL camera provider when AIDL is absent.
  Host tests cover parcel decoding and security selection. Check `vendor HIDL station ready`,
  `completed: joined`, a DHCP lease and Android connectivity after return on the phone.
- The supplicant's **AIDL service answers root**, and so does nl80211 (both run with our own client on 2026-11-12,
  One UI running, SELinux Enforcing, no policy change; "On the phone" below).
- No SIM in the phone on 2026-11-12 (`gsm.sim.state` ABSENT), mobile data off. One UI's Wi-Fi was on and joined to no
  network (its last network, a phone hotspot, left on 2026-11-11 15:36).

### The design: iOS drives the vendor stack

```
 iOS: wifid, Settings, configd (DHCP, ARP, IPv6, DNS)
   |  Apple80211 ioctls (SIOCGA80211/SIOCSA80211) on en0, IEEE 802.11 kernel events
 guest kernel: OneiOSWifi.cpp: IO80211Controller/IO80211Interface (the classes wifid knows) under the collection's
               IOEthernetController/IOEthernetInterface, a station that asks the host, UniXNU-droidvm's virtio-net transport
   |  one virtio-net device (/arm-io/net): frames, and the station's messages as frames of their own type
 xnuhost: runtime/bridges/wifi
   joins: ISupplicant V2 (AIDL over /dev/binder): getStaInterface(wlan0), addNetwork, set*, select, disconnect,
          removeNetwork; one callback object for state changes, disconnects, rejections
   scans and signal: nl80211 on wlan0 (TRIGGER_SCAN, GET_SCAN, GET_STATION, GET_INTERFACE), as wificond does
   frames: AF_PACKET on wlan0 (ETH_P_ALL, PACKET_IGNORE_OUTGOING), the guest's MAC = wlan0's
 One UI's kernel: cfg80211 + qca_cld3, the vendor's wpa_supplicant (keys, 4-way handshake, rekeys)
```

1. **Control.** The supplicant keeps doing what only it can do on this chip (WPA2/WPA3 handshakes, PMF, rekeys,
   roaming inside an ESS). The bridge is its only client in a session, as the framework is in One UI:
   - join: `addNetwork`, then on the network `setSsid`, `setKeyMgmt`, `setProto`, `setPairwiseCipher`,
     `setGroupCipher`, the secret, `select`. What to set comes from the key iOS gave and from the network's RSN and
     WPA elements in the last scan (`supplicant::plan_join`):

     | The network offers | iOS gave | Supplicant network |
     |---|---|---|
     | no RSN or WPA element | no key | `NONE` |
     | OWE only | no key | `OWE`, PMF required |
     | PSK (also beside SAE: a transition network) | a passphrase | `WPA_PSK | WPA_PSK_SHA256`, `setPskPassphrase`; WPA and TKIP allowed too when the network has a WPA element or TKIP |
     | PSK | a 32-byte key (iOS's own PBKDF2 of the passphrase) | the same with `setPsk` |
     | SAE only | a passphrase | `SAE`, `setSaePassword`, PMF required, `setSaeH2eMode(optional)` |
     | SAE only | a 32-byte key | refused before the supplicant is asked: WPA3 needs the password itself |
     | not in the last scan | either | as PSK or open, with `setScanSsid(true)` (a probe for the name) |

     The outcome comes from the callback: `onStateChanged` or `onSupplicantStateChanged` to COMPLETED is the join;
     `onAssociationRejected` (not timed out) fails it with the access point's status; a disconnect or an
     authentication timeout after the 4-way handshake began, with a key, is a refused key; two `onNetworkNotFound`
     are a network that is not there; nothing in 25 s is a timeout. After any failure the network is removed, so the
     supplicant does not try again by itself.
   - leave: `disconnect`, `removeNetwork`.
   - the link drops (`onDisconnected` while joined): the network is removed and iOS is told (`OW_STATE`, link down
     with the 802.11 reason). **iOS decides when to join again**, not the supplicant.
   - scan: nl80211 `TRIGGER_SCAN` on wlan0 with one wildcard SSID (an active scan, as wificond's; while joined a
     low-priority one: section "After the join") and `GET_SCAN`
     after `NEW_SCAN_RESULTS` (or after 8 s without the event): BSSID, frequency, signal (mBm), capability, beacon
     interval, and the information elements as they are, cut to whole elements within the 1024 bytes of iOS's scan
     record. A busy radio (`EBUSY`: the supplicant's own scan) is not an error: its results are taken.
   - signal: nl80211 `GET_STATION` (signal, transmit rate) and `GET_INTERFACE` (the channel), every 2 s while joined.
   - iOS keeps its own known networks (wifid's store in the Data volume); the supplicant holds only the one network
     iOS is joining or joined to.
   - At the start of a session the bridge disconnects the supplicant and removes the networks in it, so the
     supplicant does not rejoin One UI's network on its own; One UI's framework adds its networks again when it
     starts (it does that after every framework restart).
   - The supplicant is a lazy service: when it is not running (its client, One UI's framework, is gone) the
     lookup starts it (waited for up to 8 s), and it then has no station interface: the bridge adds `wlan0`
     (`addStaInterface`) and removes it again at the stop (`removeInterface`). When it is running with `wlan0`, the
     bridge takes that interface and leaves it at the stop.
2. **Data.** One IP stack on the link: iOS's. The bridge opens `AF_PACKET`/`SOCK_RAW`/`ETH_P_ALL` bound to wlan0,
   with `PACKET_IGNORE_OUTGOING` and `PACKET_VNET_HDR`. The guest's en0 has wlan0's MAC (a station can send only
   with its own address; iOS's private addresses are refused by the driver: `setHardwareAddress` is not supported).
   Frames from the guest with that source address go out as they are; frames to wlan0's MAC, broadcast and
   multicast come in (the socket asks for every multicast group, `PACKET_MR_ALLMULTI`: iOS's IPv6 solicited-node group and
   mDNS are groups Linux has not joined on wlan0; the membership ends with the socket). EAPOL (0x888e) is not
   passed either way: it is the supplicant's. GRO is turned off on wlan0
   for the session (`ETHTOOL_SGRO`); a coalesced TCP frame that still arrives (its `virtio_net_hdr` says GSO or
   "needs checksum") is cut back into MTU-sized segments with fresh IPv4/TCP checksums, and a coalesced UDP frame
   (GSO type UDP_L4, a 6.2+ kernel only) into its datagrams (section "Coalesced UDP" below). The Linux side keeps quiet
   on wlan0: its IPv4 addresses are removed (`ip -4 addr flush dev wlan0`) and `disable_ipv6` is 1. `ip_forward`
   stays as it is (0 on the phone: a frame for iOS's address is dropped by Linux, not forwarded or answered), and
   with no address on wlan0 Linux answers no ARP request for iOS. netd, which keeps running, is not asked for
   anything.
3. **Return.** xnuhost's stop (`wifi::wlan::close`): `disconnect` and `removeNetwork` for its network, `removeInterface`
   if it added `wlan0`, the binder closed (the supplicant drops a dead client's callback), then GRO and
   `disable_ipv6` back to the values in `/data/session/wifi.state` (written before anything was changed), wlan0 left
   with no address. One UI's framework then sets wlan0 up itself when it starts: IpClient enables IPv6 and runs
   DHCP, the framework adds its saved networks and joins (to be checked on the phone: "One UI's Wi-Fi joins again by
   itself").
   **After a SIGKILL** of xnuhost nothing of xnuhost runs, and what is left is: GRO off and `disable_ipv6` 1 on
   wlan0, and the supplicant with iOS's network in it (unless it ended with its client [I: AOSP's AIDL supplicant
   ends itself when a client that registered a callback dies; not seen on this phone yet]). Neither setting breaks
   One UI's Wi-Fi: `disable_ipv6` 1 is how the framework itself leaves wlan0 between networks (IpClient turns IPv6 on
   when it joins), GRO off only costs receive speed, and the framework removes the supplicant's networks before it
   joins one. That is why the bridge does **not** set `arp_ignore` (the first design did): left at 8 after a kill it
   would stop One UI answering ARP on wlan0. `bin/wifictl restore /data/local/tmp/oneios/session/wifi.state` puts
   both settings back; the fork's return can run it after its SIGKILL step (`oneos/interface.md` section 6; not in
   the fork yet).
4. **Wi-Fi off in One UI at the switch** [U]: then the chip is stopped and wlan0 does not exist. The bridge says
   `wifi: off: no wlan0 (One UI's Wi-Fi was off at the switch?)` and iOS gets no network device. Starting the chip
   itself (IWifi `start`, `createStaIface`) is not written.

### The guest's side (`kernel/patches/oneios-hosted/net`, in the hosted kernel since 2026-11-12)

Before 2026-11-12 the hosted kernel had **no network driver at all** (UniXNU-droidvm's network sources are built only
by its own script), so iOS had no en0 in any boot. Now `build-hosted.sh` builds one more archive,
`liboneiosnet.a` (`kernel/patches/oneios-hosted/net/README.md`):

- `OneiOSWifi.cpp`: `IO80211Controller` and `IO80211Interface` (the class names configd and wifid know a Wi-Fi
  interface by; Apple's IO80211Family is not in the collection) as subclasses of **the collection's own**
  `IOEthernetController` and `IOEthernetInterface`. Apple's `com.apple.iokit.IONetworkingFamily` is a root of the
  collection and 25 of the 130 roots link it, so it cannot be replaced by a copy compiled into the kernel (what
  Droid-VM does). The classes are compiled against IONetworkingFamily-188's headers (APSL; fetched into
  `out/sources/IONetworkingFamily`), and the build checks those headers against the kernelcache's classes
  (`IONetworking-24A446-v54.json`, made by `oneios-tool kernel layout net`): 250 and 221 vtable slots, every slot's
  pointer-authentication discriminator, and whether its function is the family's or the kernel's. 159 original
  functions are bound at their addresses in the collection through `.original` stubs (`prelink stubs-check`: good).
- The Apple80211 requests and events of DroidVMWifi.inc (below), with its made-up station replaced: `SCAN_REQ` sends
  `OW_SCAN` and the records come back as `OW_BSS`; `ASSOCIATE` sends `OW_JOIN` and `ASSOCIATE_RESULT` follows
  `OW_JOIN_RESULT`; `DISASSOCIATE` sends `OW_LEAVE`; `OW_STATE` carries the link, the signal, the rate and the joined
  network's record. The link status configd's DHCP waits for (`setLinkStatus`) is active only while joined. Frames
  pass only while joined.
- The messages (`drivers/net/oneios_wifi_proto.h`) travel on the virtio-net queues as Ethernet frames of type 0x88b5
  (IEEE 802 local experimental) to and from the address `02:4f:57:49:46:49`: the bridge never sends such a frame to
  the radio, the driver never gives one to iOS's network stack.
- `DroidVMVirtioNet.c` (UniXNU-droidvm f9121cd, the transport), staged with one change: its receive filter passes
  multicast too (IPv6 neighbour discovery, mDNS).
- Boot argument `oneios-wifi=0` leaves it out. Log lines: `ONEIOS WIFI: classes registered below the collection's
  IOEthernetController and IOEthernetInterface`, `ONEIOS WIFI: on: the phone's Wi-Fi, address ...`, `the host has
  the phone's radio`, `wifid gets|sets N: ...` (each request for the first 150, then a type's first), `scan done: N
  networks`, `join: ...`, `join done: joined` or `join failed`.

### What wifid needs from the interface (Apple80211)

From DroidVMWifi.inc (UniXNU-droidvm f9121cd, written for iPadOS 27 24A446 and shown in Settings by Droid-VM on
2026-11-02 with `droidvm-wifi-ssid=`), UniXNU-sheng's `package/WifiNet.cpp` (6bc0ce1: a driver that joins real
networks on 24A446, so its join details are the ones used) and iOSPlus10's 20H392 trace (`patches/xnu/README-wifi.md`,
"How wifid uses Apple80211"; iOS 16, so what only it says is [I] until seen):

- **IO80211.framework lists an interface as Wi-Fi by its media** [F, 24A446's `__getIfListCopy`, disassembled from
  the image's shared cache]: it sends `SIOCGIFMEDIA` and takes the interface when the current medium's type is IEEE
  802.11 (`(ifm_current & 0xe0) == 0x80`); only when that request fails does it ask `SIOCGIFTYPE` for `IFT_ETHER`
  with `IFNET_SUBFAMILY_WIFI`. IONetworkingFamily answers `SIOCGIFMEDIA` from the controller's selected and active
  medium, and `IFM_NONE` when neither is set. The driver set a medium only while joined (as DroidVMWifi.inc, which
  Droid-VM showed in Settings with a joined made-up network), so on the phone on 2026-11-12 wifid never took en0:
  no scan request in the whole session, Settings' Wi-Fi page searching for ever. Fixed: the controller selects its
  IEEE 802.11 medium at the start and keeps it the active medium while the link is down.
- Found as Wi-Fi only if: the controller's class is `IO80211Controller` (configd), the interface is `IFT_ETHER` with
  `IFNET_SUBFAMILY_WIFI` (IO80211.framework), it has the property `IOInterfaceName` (wifid matches on it), and the
  device tree has `/arm-io/wlan` (wifid's launchd plist has `_LimitLoadToDeviceTree=wlan`; MobileGestalt's `wifi`
  reads it too; booter's tree has the node). A refused `APPLE80211_IOC_FILTER_MONITOR_EVENTS` makes wifid give up
  the device: accept it.
- The request numbers' names on 24A446 are in IO80211.framework (`_convertApple80211IOCTLToString`'s table of 607
  entries). Seen from clients that are not wifid's own attach: 96 VIRTUAL_IF_ROLE and 97 VIRTUAL_IF_PARENT (refused:
  no virtual interfaces), 560 PROTOCOL_CLEANUP_COMPLETE (a set of 4 bytes, accepted), 103 CURRENT_NETWORK asked with
  a 2280-byte buffer.
- **The scan record is 2280 bytes on 24A446** [F, IO80211.framework's `__addScanResultToList`]: the 1164-byte
  record's fields at the same offsets (channel flags 0x0c, RSSI 0x16, capability 0x1a, rate count 0x22, SSID length
  0x60, SSID 0x61, flags 0x88, element length 0x8a, elements from 0x8c), a longer element area, and a tail the
  framework also reads (the BSS's TIMESTAMP at 0x8d0, 64-bit ns of the continuous clock: "Wi-Fi does not join" below; a flag at 0x8d8, two 32-bit values at 0x8dc and 0x8e0, three bytes at
  0x8e4 to 0x8e6; their meaning is not known). The driver gives a caller whose buffer is that large the whole
  record with a zero tail (SCAN_RESULT and CURRENT_NETWORK); a smaller buffer gets the 1164 bytes.
- **The framework first tries a user client** [F, `Apple80211BindToInterfaceWithService`]: `IOServiceOpen` of type 0
  on the interface's service, and with it every request goes through `IOConnectCallStructMethod`; when the open is
  refused it uses the socket requests (`SIOCGA80211`/`SIOCSA80211`) this driver answers. The family's
  `IONetworkInterface` refuses type 0 [I: IONetworkingFamily-188's source; the driver logs the first eight opens
  and their results].
- Requests (type numbers): 1 SSID, 2 AUTH_TYPE, 4 CHANNEL, 5 POWERSAVE, 8 RATE, 9 BSSID, 10 SCAN_REQ, 11 SCAN_RESULT
  (1164-byte records, 2280 on 24A446; EIO after the last), 12 CARD_CAPABILITIES, 13 STATE, 14 PHY_MODE, 15 OP_MODE, 16 RSSI, 17 NOISE,
  19 POWER, 20 ASSOCIATE (**656 bytes on 24A446**: version 1, mode, 32-bit lower and upper authentication, then the
  network at 0x10: SSID, BSSID, key length, key cipher, key; the older layout is 592 bytes with 16-bit authentication
  fields and the network at 0x0c. The driver takes either by its length and refuses any other. Key cipher 6 is the
  32-byte pairwise master key the daemon derived, 10 the passphrase itself), 21 ASSOCIATE_RESULT (0 while the join
  runs, 1 success, 2 failed, 9 timed out, 21 wrong key; polled every 20 ms for 8 s), 22 DISASSOCIATE, 27/254 SUPPORTED_CHANNELS, 51 COUNTRY_CODE, 86
  SCAN_REQ_MULTIPLE, 103 CURRENT_NETWORK, 106 RSSI_BOUNDS, 207 CHANNELS_INFO.
- Sets: a set of settings or notes is accepted with no effect (383 SET_PROPERTY, 365 DISPLAY_STATE, 564
  FILTER_MONITOR_EVENTS, which Droid-VM saw the daemon give the device up over when refused, 560
  PROTOCOL_CLEANUP_COMPLETE). A set the driver cannot carry out and that names another way of doing a thing is
  **refused**, so the daemon falls back to the plain requests instead of waiting for an answer that never comes: 287
  request numbers of 24A446's table (every WCL_*, AWDL_*, NAN*, P2P_*, VIRTUAL_IF_*, OFFLOAD_*, GAS_*, SOFTAP_* and
  ranging request, the access point modes, ROAM, REASSOCIATE, PRIVATE_MAC and SET_MAC_ADDRESS, RESET_CHIP and a few
  more; `kRefusedSets` in `OneiOSWifi.cpp`). UniXNU-sheng's driver refuses every set it does not know and joins with
  the plain ASSOCIATE (20). [I: which of the two rules wifid needs for each request is not seen yet.]
- A leave while a join runs ends the join for the daemon too (ASSOC_DONE with a failure), as UniXNU-sheng's.
- Events (kernel event class 6, subclass 1, the interface name first): 1 POWER_CHANGED, 2 SSID_CHANGED, 3
  BSSID_CHANGED, 4 LINK_CHANGED (32 bytes: down, RSSI, SNR, noise, reason), 9 ASSOC_DONE (**on 24A446 with 540
  bytes**: ten 52-byte access point records, then the result at 0x214 and a flag that it is valid at 0x218; the
  daemon's `_dispatchAsyncAssocEvent` reads them, so an empty event is not safe), 10 SCAN_DONE, 39 RSSI_CHANGED (the
  592-byte link quality record: section "After the join" below); and the link state on
  the IOKit side (`setLinkStatus`, which configd's DHCP waits for). A join that worked sends, in this order: the
  IOKit link, ASSOC_DONE, SSID_CHANGED, BSSID_CHANGED, LINK_CHANGED, RSSI_CHANGED.
- The regulatory country (51 COUNTRY_CODE) is the Country element of the strongest network of the last scan that
  has one (the host's station finds it and sends it in `OW_STATE`); "XX" until a scan.

### Measuring the speed: `oneios-tool phone wifi speed` (2026-12-12, key map not calibrated)

`oneios-tool phone wifi speed OUT [--seconds 45]` opens fast.com in iOS's Safari by taps (Home, the Safari icon at
`--safari X Y`, default 38 92 percent, the address bar, the keyboard's letters, Go), then reads wlan0's
`statistics/rx_bytes` and `tx_bytes` on the phone once a second. `OUT/speed.tsv` has each second's Mbit/s each way,
`summary.txt` the peak and the mean over the busy seconds (above a tenth of the peak), `wifi.log` xnuhost's `wifi:` lines
written during the run (drops, ring waits) and `fast.png` the screen at the end. `--no-open` only measures (fast.com
already open). The keyboard's tap positions in `crates/oneios-phone/src/speed.rs` are estimates not yet checked on the
phone: check `fast.png` and the typed address before trusting a run. Not run on the phone yet.

### The host bridge (`runtime/bridges/wifi`)

| File | What |
|---|---|
| `frames.rs` | which frames cross (above), the cut of a coalesced TCP frame and of a coalesced UDP (UDP_L4) frame into datagrams, what a dropped frame was (`RxDrop`) |
| `traffic.rs` | the counts of frames and bytes each way, the drops and why, the waits for the send buffer, and the `wifi: 60 s:` line (section "After the join") |
| `uplink.rs` | the guest's frames that find the AF_PACKET socket's send buffer full: they wait in order for `POLLOUT`, 20 ms at most (section "The uplink's full send buffer") |
| `station.rs` | the station the guest's driver talks to: its messages become calls on a radio back end, the radio's reports become messages; while joined, a scan soon after the last one is answered from its networks |
| `wlan.rs` | the back end on the phone: the AF_PACKET socket (an 8 MiB receive buffer, a 4 MiB send buffer; both doubled by the kernel; `PACKET_QDISC_BYPASS` on TX), nl80211 (low-priority scans while joined), wlan0's settings kept and given back. Three threads: frames, nl80211 events, control. The guest's vCPU only sends a frame or queues a message; netlink, binder and the join's timeouts are the control thread's. The frames thread drains up to 8 `recvmmsg` batches of up to 64 packets per poll turn (retrying `EINVAL` FISA UDP errors instead of aborting the turn), checking stop and flushing queued sends lock-free between batches so outgoing ACKs never starve. Each batch runs inside `virtio_net::RxBatch`, pushing frames quietly (`push_quiet`) and raising queue 0's interrupt once per batch (or before sleeping on a full ring). The guest transport (`DroidVMVirtioNet.c` + `OneiOSWifi.cpp`) uses 256-entry RX/TX rings, mid-loop 32-frame refill + `flushInputQueue()` batching, NAPI `VIRTQ_AVAIL_F_NO_INTERRUPT` suppression while draining, and normal worker priority. |
| `sim.rs` | a made-up radio (`wifi=sim`) |
| `p2p.rs`, `wonder.rs` | what the radio offers for a peer-to-peer link (interface types and combinations, action frames, NAN, vendor commands, every interface), for `wifictl p2p` (section 4a) |
| `supplicant.rs` | the supplicant's client: the lookup, the interface, the callback object, the join's plan and its outcome |
| `runtime/bridges/hal/aidl.rs`, `binder.rs` | stable AIDL over `/dev/binder` with no Android library (xnuhost is static): the interface token (strict mode word, work source, `SYST`), `String` as UTF-16, `byte[]`, binder objects with the stability word (VINTF 0x3f), the status header of a reply; the kernel's binder protocol, one looper thread for the calls into our callback, death notifications |
| `runtime/bridges/tools/wifictl.rs` | the bridge without xnuhost: `status`, `scan`, `join`, `restore`, `p2p`, `wonder` (`runtime/bridges/README.md`) |

xnuhost: `wifi=auto` (the default; `xnuhost.conf` or `--set wifi=...`) takes wlan0 when the bridges are on, `wifi=off`
makes no network device, `wifi=tap` is the old route, `wifi=sim` is `sim.rs`: a made-up radio with two networks
("OneiOS open", and "OneiOS WPA2" with the passphrase `password`) for a boot on a PC, where the guest's side can be
run and read in the log; no frame goes anywhere (unit-tested; not yet run in a boot). Log lines: `wifi: wlan0 is iOS's for the session: ...`, `wifi:
on: wlan0 (..) is the guest's en0`, `wifi: the vendor's supplicant is ready for joins`, `wifi: the guest's driver is up`,
`wifi: join: network N in the supplicant, WPA2 (passphrase): selected`, `wifi: supplicant: <state>`, `wifi: join done`
or `join failed (status S, code C)`, `wifi: link down (reason R)`, `wifi: 60 s: to iOS ...` (the traffic line, section "After
the join" below), `wifi: scans while joined: flags 0x...`, `wifi: wlan0's AF_PACKET socket: receive buffer N KiB, send buffer N KiB (...)`, `wifi: closed (...)`, `wifi: wlan0 given back`.

Tap / cell route (`wifi=tap` and `wifi=cell`): `runtime/bridges/net/net.rs` + `kind.rs` (tap `oneios0`, DHCP answered
in the bridge: `192.168.77.2/24`, opt-in `DnsRelay` over xnuhost's own socket asking the uplink gateway first, IPv4/L4
checksum repair on tap RX, and `net: 60 s:` frame/ICMP/DNS counters) and `runtime/bridges/net/oneios-net.sh` (selector-safe
policy rules at priorities `16010`/`16020` never touching netd's `16000`, `gateway:` output for `DnsRelay`, `ONEIOS_NET_UPLINK`,
and stateless `follow` run each minute by xnuhost to track Wi-Fi <-> mobile-data uplink changes; `wifi-cell-if-no-wifi=1`
in `xnuhost.conf` (`phone conf set`; else the host row's `ONEIOS_WIFI_CELL_IF_NO_WIFI=1`) opts into falling back from
`wifi=auto` to `wifi=cell` when One UI has mobile data and no Wi-Fi, off by default on the S24 Ultra; without it xnuhost
logs `wifi: One UI had no Wi-Fi connection but mobile data on rmnet_dataN: iOS gets the Wi-Fi chip ...`;
[cellular.md](cellular.md) 4).

### Tested

- Host (arm64 Linux container, `runtime/host-tests.sh`; the C tree's counts, every case now a Rust test beside its module and `tests/test_aidl_binder.rs`): `test_wifi` 162 checks (frame rules; the netlink group reader; the nl80211 band reader (`OW_CHANNELS`); the DHCP reader, with the REQUEST forms
  SELECTING, INIT-REBOOT, RENEWING and REBINDING, iOS's and another station's, and the log line of each; a 4000-byte coalesced
  IPv4 frame and a 3000-byte IPv6 one cut into three with right lengths, sequence numbers and checksums; the station
  against a fake radio; the AIDL parcels byte for byte; the join's plan for WPA2, WPA3, transition, WPA with TKIP,
  open, OWE and a network not seen; the supplicant's callbacks decoded); `test_aidl_binder` 35 checks: the client
  against a fake service manager and supplicant in another process on a real binder driver (a lazy service found on
  the third lookup, the interface added and removed, the callback's descriptor and version asked for inside
  `registerCallback`, a join, a wrong key, a network not found, a rejection, a link that drops, a look without a
  callback, a supplicant that dies). Both ends of that test use `hal::aidl`.
- **Third session (2026-11-12, about 14:00, with `04ab894`)**: the networks show in Settings (`scan done: 64
  networks`, `event 10 for en0, 0 bytes -> 0`, `wifid[41] gets 11: len 2280 -> 0` for each). The owner joined an
  open network: `join: layout 656, authentication lower 0x1 upper 0x0, key of 0 bytes of kind 0`, xnuhost `join:
  network 0 in the supplicant, open: selected`, `supplicant: scanning`, 2.9 s later `associating`, `associated`,
  `completed: joined`, `join done (status 0, code 0)`, the guest `join done: joined`. At the return: `wifi: wlan0
  given back: IPv6 off, GRO on` and `wifi: closed (96 frames to the guest, 45 from it, 0 cut, 0 dropped, 0 refused)`:
  **the join through the vendor's supplicant, frames both ways and the give-back work.** Not working, fixed after it:
  - **ASSOC_DONE was not posted**: `event 9 for en0, 540 bytes -> 40` (`EMSGSIZE`): a kernel event must fit one
    mbuf. Settings stayed at "connecting". Hosted patch `0049-wifi-association-event.patch` lets an IEEE 802.11
    event of Apple's fill an mbuf cluster (UniXNU-sheng's patch for the same event).
  - **Two scans ended by the guest's 10 s timeout** (`scan: no end from the host in 10000 ms`): a scan's records
    and its end are up to 65 frames in one burst, the guest's receive ring has 64 buffers, and the frame that found
    no buffer was dropped: the end. The virtio-net device now holds a frame of the station's own type (0x88b5) for
    up to 50 ms until the guest has a buffer; and in the guest a state message that says "up" for the network a
    join waits for completes that join, so a lost result costs at most the 2 s to the next state.
  - Whether iOS got an address is not in that log. The bridge now logs iOS's DHCP as it crosses (`wifi: DHCP: iOS
    sends DISCOVER for 0.0.0.0`, `wifi: DHCP: OFFER of a.b.c.d from e.f.g.h`, `iOS sends REQUEST SELECTING for
    a.b.c.d`, `ACK of a.b.c.d from e.f.g.h`; a REQUEST's state as RFC 2131 4.3.2 tells them apart: SELECTING,
    INIT-REBOOT, RENEWING, REBINDING) and, 10 s after a join, `wifi: 10 s after the join: N frames from iOS, M to it;
    K DHCP messages of other stations`.
  - **`DHCP: REQUEST of 0.0.0.0 from 0.0.0.0`, repeated** (the boot before 2026-11-12 23:45, after the join and the
    ACK of 172.16.235.71): not iOS's renewals and not a wrong offset. The decoder read the BOOTP header right; the line
    was the one for a message **from the radio** (iOS's own were logged as `iOS sends ...`), and it printed yiaddr and
    option 54, which a REQUEST never has (yiaddr) or has only in the SELECTING state (option 54). So each such line was
    an INIT-REBOOT or REBINDING REQUEST broadcast by another station on the network (a RENEWING one is unicast to the
    server and does not reach iOS): proven for the decoder by `test_wifi`'s DHCP checks (the three forms, built as
    clients send them, all decode with yiaddr 0.0.0.0 and no server); that they were other stations' is [I] (their
    client address was not logged). They also used up the 16 lines a join gets, so iOS's own later messages were not
    logged. Since 2026-11-13 a message whose client (chaddr) is not en0's address is counted, only the first after a
    join is logged (`wifi: DHCP: another station's REQUEST INIT-REBOOT for a.b.c.d (client 3c:22:fb:..) (passed to iOS
    as any broadcast; ...)`), and the count is in the 10-second line; iOS's own message back from the radio would say
    `iOS's own REQUEST ... came back from the radio`.
- **Second session (the diagnostic session of 2026-11-12 11:53, `kernel.kc` 8eff915f from `bd7c1fb`, with the
  medium fix)**: wifid takes en0 (`the interface is enabled (en0 is up)`, its whole attach: CARD_CAPABILITIES, POWER,
  RSSI_BOUNDS, HW_SUPPORTED_CHANNELS, `sets 564` FILTER_MONITOR_EVENTS with 33 bytes, STATE, PHY_MODE, OP_MODE ...)
  and scans: `wifid[41] sets 10: len 5528 -> 0`, and 8 s later `scan done: 45 networks (host error 0)`. But it never
  fetched the results (no `gets 11`), twice. Two causes, both fixed after it:
  - **No IEEE 802.11 event of the driver was ever posted.** The driver (as DroidVMWifi.inc) posted with
    `kev_msg_post`, the function for kernel extensions, which refuses every vendor code that is not a registered
    third party's: `KEV_VENDOR_APPLE` gets `EINVAL`. The kernel's own `kev_post_msg` is the one (UniXNU-sheng's
    driver uses it). So SCAN_DONE never reached IO80211.framework's event reader (`_eventRead`: the event's first 16
    bytes must be the interface's name, its code must be one the client monitors; for SCAN_DONE it then fetches
    SCAN_RESULT records of 2280 bytes until `EIO`). The driver now logs the first events with their outcome.
  - **The bridge listened to the wrong nl80211 group**, so each scan ended by the 8 s timeout and not by the
    radio's event: the kernel writes a multicast group's id before its name, and the reader kept "the last name
    seen", which gave it the id of the group after `scan` (`regulatory`). Fixed and unit-tested
    (`frames::nl_group`).
- **First session with it (prelink's session 2, 2026-11-12 10:28, `kernel.kc` 66faa3e8 and runtime 0.1.8-dev from
  `924a0d9`)**: worked: `ONEIOS WIFI: classes registered ...`, `on: the phone's Wi-Fi, address a6:a4:20:b8:00:0c`,
  `the host has the phone's radio`; xnuhost: `the vendor's supplicant is ready for joins`,
  `the guest's driver is up; it gets the radio` (so the binder client, the callback registration and the station's
  messages on the virtio-net queues work in a session). Did not work: no scan. 41 requests reached the driver in 20
  minutes, the first 261 s after the driver's start (en0 is named that late: for the owner of the boot), none of
  them a scan or wifid's attach sequence. Cause: the media rule above. Not seen yet with the fix.
- **On the phone, beside One UI (2026-11-12, SELinux Enforcing, no policy change)**: `wifictl status`: the service
  manager's lookup, `getStaInterface("wlan0")`, `getMacAddress` (wlan0's own address), `listNetworks` (0) all
  answered by Android 17's servicemanager and the vendor's supplicant; `wifictl scan`: 53 networks with their
  security from nl80211 in 6 s.

### After the join: traffic, scans while joined, the signal (2026-11-23)

The session of 2026-11-23 18:24 (runtime 0.1.18, `kernel.kc` aef14856 = main + 0092; `out/session-logs/2026-11-23-mac-s1824/`)
joined (`supplicant: completed: joined`, `join done (status 0, code 0)`) and got its lease (DHCP DISCOVER, OFFER,
REQUEST, ACK of 192.168.2.192 from 192.168.2.1), and then web pages did not load or loaded very slowly. What the log
has, and what was missing:

- **No line said anything about the traffic after DHCP.** The only counts were virtio's 60 s line: `net#0 q0 +430 q1
  +452` to `q0 +759 q1 +785`, about 7 to 13 frames a second each way, while the owner tried to load pages. Nothing
  said whether frames were dropped, where, or why.
- **iOS itself was slow to answer**: 11 s from the join to iOS's DISCOVER, and 2.6 s from the OFFER to its REQUEST,
  with every guest CPU busy (`oneios-cpu: ... (all 800%)`: the poster extensions, osanalyticshelper) and the host at
  700-735% of 800 (section 7, the daemon policy's `telemetry` group in `docs/userland.md`). [I: a large part of the
  slowness is iOS's CPU, not the radio.]
- **A frame that found the guest's receive ring full was dropped at once** (`devices/virtio_net.rs`). The ring has
  64 buffers and the guest's worker gives them back in a batch; with iOS's CPUs busy a TCP burst from the radio
  could fill it, and each loss costs TCP a retransmit.
- **A frame the kernel could not describe was lost silently**: `recv` on the AF_PACKET socket answered with an error
  (for example `EINVAL` when a coalesced frame's GSO type is not TCP) and the loop went on without a count.
- **wifid scans every channel about every 35 s while joined** (`wifid[48] sets 10: len 5528`, then `event 10` 5.2-5.4 s
  later with 20-29 networks): each scan takes the radio off the joined network's channel channel by channel.
- **The bars kept the join's signal** (fault 2 of that session): the host sends the RSSI every 2 s (`OW_STATE`) and
  the driver kept it for the RSSI request (16), but posted only the join's LINK_CHANGED. wifid follows the signal by
  APPLE80211_M_RSSI_CHANGED (39) [F: 24A446's `/usr/sbin/wifid` logs `monitoring APPLE80211_M_RSSI_CHANGED failed`
  when it cannot watch it, and `Initializing lqm value: rawRssi %d, scaledRssi %f, noise %ld, snr %ld` once at the
  join; it does not watch LINK_QUALITY (17)].

Changed (runtime and the Wi-Fi archive of the hosted kernel):

1. **The traffic line** (`wifi/traffic.rs`, on the control thread's 2 s wake), once a minute while anything moved:
   `wifi: 60 s: to iOS 1200 frames (1.5 MiB, 3 cut from coalesced), from iOS 400 frames (39.1 KiB); dropped to iOS: 2
   the guest's ring full; from iOS: none; ring full and waited 9 (longest wait that got a buffer 1500 us); 2 scans
   while joined (scan flags 0x1)`. The drops to iOS: `the guest's ring full` (the wait below ran out), `too long`
   (longer than the link and not TCP; since 2026-11-29 split by kind, section "Coalesced UDP" below), `receive
   errors` (with `last errno N`); from iOS: `refused` (not a frame the
   radio may send), `send failed` (with the errno: `ENOBUFS`/`EAGAIN` is wlan0's queue full). The stop's `wifi:
   closed (...)` line has the same totals with bytes. Since the 19:40 session an `EAGAIN` waits instead and the line
   counts the waits (section "The uplink's full send buffer" below).
2. **The receive ring waits instead of dropping** (`devices/virtio_net.rs`): a data frame that finds no buffer waits
   for the guest's kick of the receive queue (a condition variable, not a poll) up to 20 ms, a frame of the station's
   own type up to 50 ms (it polled every millisecond before). The bridge's receive thread blocks meanwhile and the
   AF_PACKET socket's buffer, now 4 MiB (`SO_RCVBUFFORCE`, as root; about 200 KiB before), holds what comes from
   wlan0, as a NIC's ring and its host's queue would. A frame made on the guest's own transmit (the tap backend's
   DHCP answer, on the vCPU) never waits. The receive function now says whether the guest took the frame.
3. **Receive errors are counted** (above), with the errno.
4. **Scans while joined are low priority**: nl80211 `TRIGGER_SCAN` with `NL80211_ATTR_SCAN_FLAGS` low priority and
   low span (0x101), low priority (0x1) when the driver refuses that (cfg80211 answers a flag the wiphy does not offer
   with `EOPNOTSUPP`, an older kernel `EINVAL`), none after that; the flags the driver took are kept for the next
   scan and logged once: `wifi: scans while joined: flags 0x1 (...)`. A low-priority scan is one the driver may pause
   or cut short for the link's traffic. The phone's driver takes neither (19:40 session: `flags 0x0`): such scans are
   answered from the cache since (section "The uplink's full send buffer" below).
5. **The signal** (`kernel/patches/oneios-hosted/net/OneiOSWifi.cpp`, net/README.md "The signal"): the driver posts
   RSSI_CHANGED (39) with the 592-byte link quality record at the join and whenever the host's 2 s state moves the
   RSSI by 3 dB or more, or the transmit rate by a quarter. The record's layout is the one 24A446's CoreWiFi reads
   (`CWFLinkQualityMetric`: RSSI valid at 0x00, RSSI int32 at 0x04, noise valid at 0x0e, noise int16 at 0x10, CCA at
   0x12/0x13, transmit and receive rate in kb/s at 0x90 and 0x98; an event 39 shorter than 0x250 bytes is refused
   with `Unexpected event payload length`). The event buffer holds 608 bytes (16 + 592); 0049 lets an IEEE 802.11
   event fill an mbuf cluster.

Proof lines on the phone: `wifi: 60 s: to iOS ...` every minute while browsing, with its drops (none or few expected
with the wait); `wifi: scans while joined: flags 0x...`; `ONEIOS WIFI: signal: -56 dBm, noise -95, 433 Mb/s:
RSSI_CHANGED record posted (592 B)` at the join and when walking away from the access point; the guest's `ONEIOS
WIFI: 60 s: events ... 15+xN ...; signal records N (last ... dBm, ... Mb/s)`; the status bar's bars changing with the
distance.

Not done or not known (2026-11-23): not booted on the phone yet; host-tested only. iOS's own log of that session
could not be read (`phone pull-log` wrote 20 bytes: an empty text), so DNS, the captive check and iOS's TCP
retransmits are not seen. The guest's transport (UniXNU-droidvm's `DroidVMVirtioNet.c`) passes only broadcast and
frames to its own address: multicast is dropped there (its comment says so), so iOS gets no IPv6 router
advertisement and no mDNS; IPv4 is not affected. [I: not a cause of the slow pages.]
