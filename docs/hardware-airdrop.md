# AirDrop transport and AWDL

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Start with [native AWDL](#native-ikernel-awdl) or the [transfer checklist](airdrop.md). Confirm discovery and completed transfers separately. The Wonder experiments below document earlier transport choices.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## 4a. AirDrop and AWDL

**Native iKernel (2026-12-14).** S24 Ultra Boot 23 (`boot23-ipappender/hands-on.log`) showed the Wi-Fi
control and event sockets, `bluetoothd` opening the Skywalk channel and 128 LE advertising reports.
These reports do not identify an AirDrop peer. Native sockets now translate IPv6 link-local and multicast
address scopes between Darwin and Linux, matching Bonjour's packet info and multicast memberships
(host-tested only). Boot 24 reached Wonder radio discovery, native `awdl0` TAP creation and
`wifip2pd` startup. It recorded a guest Wi-Fi leave 111 seconds after association and a rejoin
to the same AP. It did not show active AWDL, a file transfer or a mirroring stream. See
[native Wi-Fi, AirDrop and AirPlay](airdrop.md) for DHCP renewal, AirLink peer recovery,
VideoToolbox streaming and phone validation steps. Those fixes are host-tested only.

### Historical investigation

The owner's request (2026-11-22): AirDrop does not work in iOS, and its Control Center toggle does not switch; "check
how Android works with AirDrop and port it over". **Result: AirDrop cannot work in a session yet. Bluetooth was off in
sessions, so the toggle could not switch (fixed 2026-11-23, not yet booted: section 4), and the guest has no `awdl0`. The radio path exists on this phone: One UI's own
Wi-Fi driver has Google's "Wonder" raw 802.11 path, and its source is open.** What was built: `wifictl p2p`, a lasting
read-only report of every radio's peer-to-peer paths and of Google's Wonder radio, and `wifictl wonder`, a session on
Wonder's raw path beside `wlan0` that counts AWDL's frames and closes everything after it (2026-11-23; both below,
with `oneios-tool phone wifi p2p|wonder`; not run on the phone yet).

**Correction (2026-11-23).** The first version of this section said that Google's code is closed and that nothing
open runs AWDL on a Qualcomm chip. The owner disagreed. The owner is right for the kernel and radio half; only the
AWDL engine in user space is closed. What the first version got wrong:

1. "The code is not public: no AOSP source". Google's kernel driver (Wonder, GPL-2.0), Qualcomm's provider in
   qcacld-3.0 (ISC) and Samsung's copy of both for this phone (GPL release `S928BXXU5DZDP`) are public. Only
   `mosey_server`, its library, the Quick Share Extension app and the firmware are closed.
2. "Nothing open runs AWDL on a Qualcomm chip". Open drivers run AWDL on a Xiaomi 14 (SM8650, the same `kiwi_v2`
   radio as ours) with the S24 Ultra's own firmware, both ways with an iPhone on iOS 27.0.1.
3. "qcacld's monitor is a whole-driver mode, so OWL's way cannot work beside the station". That is true for
   `con_mode=4`, but Wonder's PASSTHRU vdev is a raw 802.11 path in the normal driver mode, beside `wlan0`.
4. "AWDL's 16 TU timing cannot be kept from user space". Google's design keeps AWDL in user space. The firmware
   only holds the channel (Wonder 1.4 and 1.5) or follows a TSF channel schedule (Wonder 1.6 and later).
5. "nl80211 vendor commands (Qualcomm OUI 00:13:74)". The commands are under Google's OUI `00:1a:11`, on Wonder's own
   wiphy, not on `wlan0`'s.
6. `thelok1s/mosey-extended` lists the Snapdragon S24 as "virtual phy only". Samsung's source shows otherwise.

### How Android does it: open and closed parts

The chain on a Pixel and on One UI 8.5 or later [F: the sources below; I: no part of it was read on our phone yet]:

```
GMS Quick Share -> com.google.android.mosey (Quick Share Extension app)
  -> IMoseyService (binder) -> mosey_server -> libmosey_daemon_ffi.so   (Rust: AWDL and AirDrop in user space)
  -> nl80211 vendor commands, OUI 00:1a:11, and radiotap frames on Wonder's interface
  -> wonder.ko (a mac80211 soft-MAC) -> wondertap provider in the Wi-Fi driver -> wondertap0 (PASSTHRU vdev)
  -> Wi-Fi firmware
```

| Part | Open? | Where |
|---|---|---|
| Wonder, the kernel driver ("Google Wonder WiFi Virtual Soft-MAC Driver") | **Yes, GPL-2.0** | [`android.googlesource.com/kernel/common-modules/wonder`](https://android.googlesource.com/kernel/common-modules/wonder): branches `android14-6.1` (head `71026f6`, 2026-06-06), `android15-6.6`, `android16-6.12`, `android17-6.18` (head `f70b3a4`, 2026-11-02). Also in Pixel kernel trees (`google-modules/wlan/wonder`) |
| The provider API | **Yes, GPL-2.0** | `include/wondertap.h` there: `struct wondertap_ops` (`init`, `deinit`, `set_freq`, `set_filter`, `set_fixed_tx_rate`, `set_tx_rate_mask`, `get_capabilities`, `channel_schedule_request`, `get_mac_tsf`, `get_channel_status_report`, `set_station_info`) and capability bits (`sta_coexist`, `channel_hopping`, `nss`, ...) |
| Providers in Wi-Fi drivers | **Yes** | Broadcom `bcmdhd4390` (Pixel 9 and 10); Intel `iwlmld` (commit `2ece331`, 2026-07-20); Qualcomm qcacld-3.0 `core/hdd/src/wlan_hdd_wondertap.c` (ISC; CodeLinaro tag `WLAN.LA.2.0.r3-10800-kaanapali.0`, mirrored in `LineageOS/android_kernel_qcom_sm8850-modules` `lineage-24.0`); MediaTek gen4m `gl_wondertap.h` (seen in `liudaoziwa/mainline-mt6991`) |
| **This phone's copy** | **Yes** | Samsung's GPL release for SM-S928B `S928BXXU5DZDP`, mirrored in [`samsung-sm8650/opensource`](https://github.com/samsung-sm8650/opensource) commit `6be2ff6f6c27`: `vendor/qcom/opensource/wlan/wonder/` (Wonder 1.5), `.../qcacld-3.0/core/hdd/src/wlan_hdd_wondertap.c` (provider 1.4.1), `.../qcacld-3.0/configs/pineapple_gki_kiwi-v2_defconfig` with `CONFIG_DRIVER_PASSTHRU_MODE=y`. The releases before it (`S928BXXS5CZB2` and older) have no `wonder/` directory |
| `mosey_server`, `libmosey_daemon_ffi.so` (the AWDL engine, Rust; embedded path `vendor/google/services/QuickShareExtension/src/`) | **No** | Google's binaries. One UI 9 ships them in `system_ext` [F per `ha0xin/houji-airdrop`, which unpacked `S928BXXU6EZIF`] |
| `com.google.android.mosey`, GMS Quick Share | **No** | Google-signed APKs |
| Wi-Fi firmware with the PASSTHRU service (`amss20.bin`) | **No** | `S928BXXS6DZF2` `vendor/firmware/kiwi/amss20.bin` ([`samsung-sm8650/proprietary_vendor_samsung_e3q`](https://github.com/samsung-sm8650/proprietary_vendor_samsung_e3q) `f749124168e9`) |
| [`google/nearby`](https://github.com/google/nearby) (Apache-2.0) | Yes, but not this | Its AWDL "medium" (`connections/implementation/mediums/awdl`, since `8acf9249344e`, 2025-03-28) is for Apple hosts only: it uses Network.framework's peer-to-peer mode (`initWithPeerToPeer:YES`). It has no AirDrop or AWDL code for Android |

**How the radio path works** [F: read in the Wonder and Samsung sources]:

- **Wonder** registers its own mac80211 wiphy (interface types monitor, ad hoc, station, NAN) and the vendor commands
  under `OUI_GOOGLE 0x001A11`: subcommand 1 `SET_FREQUENCY` (frequency in MHz, bandwidth), 2 `SET_FILTER` (BSSID or
  frame type), 3 `SET_FIXED_TX_RATE`, 4 `SET_REGULATORY` (country code), 5 `GET_IF_MAC_ADDR`. Google's newer
  branches add 6 `SET_CHANNEL_SCHEDULE_REQ`, 7 `GET_MAC_TSF`, 8 `GET_CAP`, 9 `GET_CHANNEL_STATUS_REPORT`,
  0xA `SET_STATION_INFO`, 0xB `SET_FEATURES`, 0xF `SET_TX_RATE_TEST`. **Samsung's `S928BXXU5DZDP` copy has 1 to 5 only:
  one channel, no hopping.**
- **Start.** Wonder's mac80211 `start` (an interface up on its wiphy) calls the provider's `init`. qcacld then opens
  an adapter in `QDF_PASSTHRU_MODE` named `wondertap%d`, a firmware vdev beside `wlan0`. The policy manager counts it
  as a session (STA and PASSTHRU on one channel, or MCC). `init` fails with `-EBUSY` while a connection or a link
  switch is in progress.
- **Frames.** Wonder registers an `rx_handler` on `wondertap0`, which carries radiotap frames. It sends 802.11 frames
  to it with `dev_queue_xmit`. The AWDL engine reads and writes frames on Wonder's monitor interface.
- **Binding.** Samsung's Wonder 1.5 is a platform driver (`google,wonder-drv-v1`, a device-tree `wondertap-provider`
  phandle, module parameter `physical_name`). It binds to cnss2's component (`qcom,cnss-vendor-wlan-wonder`), which
  qcacld fills with `pld_set_vendor_wonder_priv_data()` -> `cnss_set_vendor_wonder_priv_data()`. Google's 3.x branches
  use the auxiliary bus (`bcmdhd4390.wondertap`, `iwlmld.wondertap`).
- **Our phone's build.** The phone runs `S928BXXU6EZIF` (One UI 9, kernel `6.1.162-android14-11-34343818-abS928BXXU6EZIF`,
  `docs/agents.md`). `ha0xin/houji-airdrop` read that build's `qca_cld3_kiwi_v2.ko`: it imports
  `cnss_set_vendor_wonder_priv_data` [F per that project, not read by us]. Which Wonder version that build has, and
  whether `wonder.ko` loads at boot or only for Quick Share, is not known [U: the phone check below].

**Ports to other phones, all with open Wonder and qcacld sources:**

- [`YoWenhow/Xiaomi14-PixelOS-Airdrop`](https://github.com/YoWenhow/Xiaomi14-PixelOS-Airdrop) (GPL-2.0, v0.5.1-preview.1,
  2026-10-26): Xiaomi 14 (`houji`, SM8650, `kiwi_v2`) on PixelOS. It runs Google's `mosey_server` on a qcacld-3.0
  with a 115-file PASSTHRU overlay, a bridge module (the Xiaomi kernel's cnss2 lacks Samsung's Wonder symbols) and
  **Samsung's `kiwi_v2` PASSTHRU firmware** (`docs/BUILD-zh.md`). Its validation: two-way transfers with an iPhone on
  iOS 27.0.1. Normal Wi-Fi stops during a share.
- [`ha0xin/houji-airdrop`](https://github.com/ha0xin/houji-airdrop) (2026-11): the same phone; its
  `docs/airdrop/01-architecture.md` names the firmware: `S928BXXS6DZF2` `amss20.bin`. It runs on channel 6 (2437 MHz),
  HT20, one spatial stream, with the station off (`pt_exclusive=1`). It also runs Xiaomi's AWDL engine `libxos.so`,
  which it reads as derived from OWL (`OWL_mDNS` symbols) [I per that project].
- [`midori01/XiaomiGlobalAirDrop`](https://github.com/midori01/XiaomiGlobalAirDrop): Xiaomi 17 Ultra (`peach_v2`), AWDL
  on 5745 MHz while `wlan0` stays connected. Lessons for us: Mosey drops received frames without radiotap TSFT
  (`Ignoring management frame without required radiotap fields`), and Mosey disconnects Wi-Fi when the station is on
  5 or 6 GHz ("STA and mosey are running on the same band").
- Others with `wondertap` providers: `Weverses/OPAirDrop` (OnePlus), `AdenXie/pandora-airdrop` (Xiaomi 17),
  `Anton7444/MT6991-Airdrop` (MediaTek).
- [`uamind/quickshare_airdrop`](https://github.com/uamind/quickshare_airdrop) (Galaxy S23 Ultra, One UI 9): One UI's
  Quick Share calls this "Protocol X". On the S23 the `Mosey` service is missing, and a plain monitor interface
  cannot change channel (`cfg80211_set_monitor_channel` returns `-EBUSY` while `wlan0` exists). That fits a driver
  without PASSTHRU [I: the S23's driver source was not read].

**The protocols** (unchanged): AWDL ([Stute et al., MobiCom'18](https://ar5iv.labs.arxiv.org/html/1808.03156)) uses
vendor action frames (category 127, Apple's OUI 00:17:f2) for sync and service discovery, 16 TU availability windows,
an elected master, and data frames with Apple's LLC/SNAP header (IPv6 link-local only). Apple's devices meet on
channel 6 and channel 149 (44 too). [OWL](https://github.com/seemoo-lab/owl) (GPL-3.0, archived 2026-10-12) is an open
AWDL engine in user space; it needs a monitor interface with frame injection on one of those channels, and Wonder's
interface gives that. [OpenDrop](https://github.com/seemoo-lab/opendrop) is AirDrop's protocol over `awdl0` (Bonjour,
HTTPS, the BLE advertisement type 0x05); Everyone mode only. Google's interop also works with an iPhone in "Everyone
for 10 minutes" only ([Google](https://blog.google/security/android-quick-share-support-for-airdrop-security/)).
Wi-Fi Aware (NAN) is not AirDrop's link [I].

### What iOS 27 needs (24A446, read in the image's binaries and the 2026-11-22 boot)

Read with `oneios-tool image apfs-copy out/image/24A446/os.img /usr/libexec/sharingd|wifip2pd`, `llvm-objdump -d`,
and `ipsw dyld disass|dump` on `out/dsc-24A446-full`; the boot's logs are `out/session-logs/2026-11-22/s8-ioslog/ioslog.txt`
and `kbd-debug/xnuhost-s8.log`.

1. **sharingd's "ready" test [F, sharingd 0x1001ccac4]**: it logs `AirDrop not ready: wifi=%d, bluetooth=%d,
   carplay=%d, receivingEnabled=%d, isVirtualMachine=%d isMulticastAdvertisementsDisabled=%d` and is ready only when
   `wifi && bluetooth && receivingEnabled && !carplay && !multicastDisabled` (and one more flag, not logged). The
   VM flag is logged only, and `SFDeviceIsVirtualMachine` (Sharing.framework) is true only on an Apple-internal build
   (`IsAppleInternalBuild()`), so `/defaults/vmm-present` does not block AirDrop. Control Center's toggle asks
   sharingd, which logs `Turning on AirDrop, turning on WLAN=%d, Bluetooth=%d` and powers both on first [I: the
   toggle's path is read from the strings, not traced].
2. **Bluetooth is off in every session [F]**: the 2026-11-22 boot has bluetoothd `PowerState:3 managerState:2`,
   `Chip APPLE_VIRTUAL`, `BlSt PoweredOff` (section 4: on the VM path an unchanged bluetoothd powers on only its own
   simulated controller). **This is why the toggle does not switch** [I: the cause from the code above and this
   fact; no sharingd line of the tap was persisted in the log]. BLE is also AirDrop's discovery (the type 0x05
   advertisement), so Bluetooth power is the first thing AirDrop needs, before any Wi-Fi work. **Fixed 2026-11-23, not
   yet booted** (section 4, "Bluetooth powers on": transport-encoding 10 and `BT_HCI_TRANSPORT=H4:POSIX`).
3. **No `awdl0` [F]**: wifip2pd (AWDL's daemon since iOS 15) asks the guest's en0 once, at +163 s:
   `gets 97: -> 102` (`APPLE80211_IOC_VIRTUAL_IF_PARENT`, EOPNOTSUPP) and `sets 389: -> 102`
   (`APPLE80211_IOC_USERSPACE_P2P_OPTIONS`); then `gets 19` POWER, `9` BSSID, `51` COUNTRY_CODE, `sets 566`
   (`HAS_BATTERY`, accepted). It makes `awdl0`, `llw0` and `nan0` itself on a parent interface with
   `VIRTUAL_IF_CREATE` (94) when a client wants AWDL (`No AWDL interface found. Creating AWDL interface`, `Cannot
   create %s interface because the parent interface %s is missing`), then programs it with about 100 `AWDL_*`
   requests (115 to 262: sync, election, channel sequence, service parameters, peer database, keys). The guest's
   driver refuses every one of them (`kRefusedSets` in `kernel/patches/oneios-hosted/net/OneiOSWifi.cpp`), on
   purpose: no AWDL engine is behind it yet (the port plan below). The refusals cost nothing (wifip2pd asked once, 3% of a CPU for 10 s at its
   start).
   The names of the request numbers are 24A446's table (`_convertApple80211IOCTLToString`, 607 pointers at
   0x2d01b32f8 in IO80211.framework); the strings in order are not the numbers (they drift by up to 11).

### The port plan

iOS's AWDL is in Apple's driver and chip firmware: wifip2pd sends parameters (about 100 `AWDL_*` requests), and the
firmware does the frames and the timing. Our radio has no such firmware. So our side must run the AWDL engine in
software, over Wonder's raw interface, the way Google's `mosey_server` does. Google's engine is closed, so we cannot
reuse it in the guest's path. OWL's engine is open.

| Step | What | Feasible? |
|---|---|---|
| 1 | **Bluetooth powered in iOS** (section 4): bluetoothd on the phone's controller. AirDrop's discovery (BLE) and sharingd's "ready" need it. | Fixed 2026-11-23 in the kernel (section 4, "Bluetooth powers on"); not yet booted: the phone check there |
| 2 | **The radio, from the host** (`runtime/bridges/wifi`, root, beside One UI): find the Wonder wiphy (the one with vendor commands under `00:1a:11`); add a monitor interface on it (`NL80211_CMD_NEW_INTERFACE`) and bring it up (Wonder's `start` -> qcacld's `init` -> `wondertap0`); send `SET_REGULATORY` (4), `SET_FREQUENCY` (1: 2437 or 5745 MHz, 20 MHz), `GET_IF_MAC_ADDR` (5), `SET_FIXED_TX_RATE` (3); then send and receive radiotap frames with `AF_PACKET` on the monitor interface. On the way back: interface down, then delete it (Wonder's `stop` -> the provider's `deinit`). | Yes by the source [I: not run on our phone]. Limits: one channel (no hopping in 1.4.1/1.5); a 5 GHz station on the other channel means MCC; `init` refuses while a connection is in progress; One UI's Quick Share must not hold Wonder at the same time |
| 3 | **The AWDL engine**: OWL (C, GPL-3.0) in the host bridge on that interface: sync, election, availability windows, action frames, data frames. Map wifip2pd's `AWDL_*` requests (service parameters, peers, keys) onto it, and convert Bonjour on `awdl0` to AWDL's service TLVs and back [I: houji's `libxos.so` does this conversion]. | Plausible; the largest work. OWL's GPL-3.0 must fit the runtime's licence [U] |
| 4 | **Guest `awdl0`**: `VIRTUAL_IF_CREATE` (94) and the `AWDL_*` requests in `OneiOSWifi.cpp`, a second `IO80211Interface` whose Ethernet frames go to the host's engine (a second virtio-net device; the requests as OW messages on `en0`'s link: "How iOS's `awdl0` maps onto Wonder" below). | After steps 2 and 3 |
| 5 | **The data**: AirDrop itself (Bonjour on `awdl0`, TLS on IPv6 link-local) is iOS's own. | Yes, given steps 1 to 4 |

What cannot be done: Google's `mosey_server` cannot be the engine for iOS, because it is closed and it speaks to
Google's app and not to wifip2pd. A guest `awdl0` with no engine behind it would make wifip2pd and sharingd wait for
peers that never come (no fix, only a probe), so it is not written.

**The next step.** Steps 1 and 3 of the list of 2026-11-22 are built (2026-11-23, below): `wifictl p2p` dumps every
radio and names Wonder, and `wifictl wonder` opens and closes a Wonder session beside `wlan0`. What is left is the
phone check ("The phone checks" below), then the engine's choice (the owner's) and "How iOS's `awdl0` maps onto
Wonder".

### `wifictl p2p` (runtime/bridges/wifi/p2p.rs, built 2026-11-22, every radio since 2026-11-23)

Read only, safe beside One UI and in a session: a split `NL80211_CMD_GET_WIPHY` dump with no interface named (every
wiphy: cfg80211 writes `NL80211_ATTR_WIPHY` first in each message, so each message goes to its own radio, also
when the dump interleaves them) and a `GET_INTERFACE` dump of every interface (those with no network device too),
then the network devices, modules and processes whose names hint at AWDL or NAN (`awdl`, `aware`, `nan`, `wonder`,
`mosey`, `p2p`, `quickshare`, `nearby`, `llw`: [I] hints only). For each radio it prints the interface types, each
interface combination (`combination N: up to M interfaces on C channel(s): 1 of {station}; ...`), which interface
types may send and receive action frames, off-channel sends and remain-on-channel, every vendor command and event
by OUI, and `(wlan0's radio)` or `(Google's Wonder radio)`; then every interface (`(on Wonder's radio)`, `(the Wi-Fi
driver's PASSTHRU vdev for Wonder)` for a `wondertap*`).

**Which radio is Wonder:** the wiphy named `wonder...` (Wonder registers its mac80211 hardware with the name
`wonder`, `ieee80211_alloc_hw_nm(..., DRV_NAME)`), else one with vendor commands under `00:1a:11` that offers
monitor mode and no access point (a Broadcom driver's own wiphy has commands under Google's OUI too, and it offers an
access point). Then the `p2p: Wonder:` lines:

```
p2p: Wonder: wiphy 1 (wonder), interface types ad-hoc, station, monitor, nan
p2p: Wonder: vendor subcommands under 00:1a:11: 1 SET_FREQUENCY 2 SET_FILTER 3 SET_FIXED_TX_RATE 4 SET_REGULATORY 5 GET_IF_MAC_ADDR
p2p: Wonder: version 1.4 or 1.5 (subcommands 1 to 5 only: one channel, no hopping; Samsung's S928BXXU5DZDP source)
p2p: Wonder: idle (no interface on it, no wondertap vdev)
```

(`version 1.6 or later` with subcommand 6 or more; `in use: NAME (TYPE)` for each interface on Wonder's wiphy;
`the PASSTHRU vdev wondertap0 (index N, wiphy M) is up on F MHz`; `no Wonder radio (...)` when there is none.) The
`p2p:` verdicts are for `wlan0`'s radio (`wifictl p2p IFACE` for another): monitor mode (and whether beside the
station), AWDL's action frames on the station, NAN through nl80211, Wi-Fi Direct, vendor commands under Apple's OUI,
and for AirDrop `Wonder's raw 802.11 path is offered (wiphy N)` or, without Wonder, the older verdicts. Last, one
`wonder: PATH: present|none` line for each of `/sys/module/wonder`, its `parameters/physical_name` (with its value),
`/sys/bus/platform/drivers/wonder`, `/vendor_dlkm/lib/modules/wonder.ko`, `/vendor/lib/modules/wonder.ko`,
`/system_ext/bin/mosey_server`, `/vendor/bin/mosey_server` (named paths only).

Host-tested (2026-11-23, in the container: `test_wifi` 301 checks, 0 failed, with ASan and UBSan; `test_radios`:
two wiphys with Wonder's dump between phy0's two messages, Wonder 1.5 and 1.6, Wonder by its commands and not by
its name, a Broadcom-like wiphy that is not Wonder, Wonder in use, a `wondertap0` without a Wonder radio, more
wiphys than kept, none, a cut report); **not run on the phone**.

### `wifictl wonder` (runtime/bridges/wifi/wonder.rs, built 2026-11-23)

A session on Wonder's raw 802.11 path beside `wlan0`, as root with One UI running:
`wifictl wonder [--seconds N] [--freq 2437|5220|5745] [--country CC]` (default 30 s on 2437 MHz). The order is
Samsung's Wonder 1.5 (`vendor/qcom/opensource/wlan/wonder` in `S928BXXU5DZDP`) [F: read in that source]: Wonder
caches the frequency, the TX rate, the BSSID and the country, and its `wondertap_init` fails with `Missing cached
settings` unless all four came before the interface's up; the up (mac80211's `start`) calls the provider's `init`,
which refuses with `-EBUSY` while a connection is in progress, **sets the driver's country to the one given**
(`hdd_reg_set_country`), and opens `wondertap0`; `GET_IF_MAC_ADDR` answers only when Wonder is up (the vdev's
address is random, `eth_random_addr`); the down calls `deinit`, which closes the vdev. All five commands need the
interface (`WIPHY_VENDOR_CMD_NEED_NETDEV`), not its being up. The steps, each one a `wonder:` line with its result:

1. `wlan0`'s link before (nl80211 `GET_STATION`: its access point, signal, rate; `GET_INTERFACE`: its channel).
2. Every radio; **refused** (nothing made) when there is no Wonder radio, when it lacks `SET_FREQUENCY`,
   `SET_REGULATORY` or `GET_IF_MAC_ADDR`, when Wonder is in use (another interface on its wiphy, or a `wondertap*`
   up: One UI's Quick Share holds it), when there is no `wlan0`, when the driver's country (`GET_REG` for `wlan0`'s
   wiphy) is not known (`00`) and no `--country` was given, or when `--country` is another than the driver's (it
   would change the phone's country). A `wonder0` left on Wonder's wiphy by a killed session is removed first.
3. `wonder0`, a monitor interface on Wonder's wiphy (`NL80211_CMD_NEW_INTERFACE`).
4. `SET_REGULATORY` (the driver's own country, `"GB\0"`), `SET_FREQUENCY` (the frequency, 20 MHz),
   `SET_FIXED_TX_RATE` (HT, MCS 0, one stream, 20 MHz, 0.8 us), `SET_FILTER` (BSSID, AWDL's `00:25:00:ff:94:73`);
   the last two only when the radio lists them. A line says when `wlan0` is on another channel (the radio then
   shares its time: MCC).
5. `wonder0` up (`SIOCSIFFLAGS`): Wonder's start, the provider's init, `wondertap0`. Then `GET_IF_MAC_ADDR` and
   the interfaces on Wonder's wiphy and `wondertap*` with their channel.
6. `AF_PACKET` on `wonder0`: N s of frames counted (a 500 ms `poll`, no busy loop). Each frame's radiotap
   (TSFT, flags with FCS and bad FCS, signal) and 802.11 header are read: AWDL's action frames (category 127,
   Apple's OUI, type 8) by subtype (0 PSF, 3 MIF, others), AWDL's data frames (addr3 AWDL's BSSID, no DS bits), the
   peers (up to 16) with their counts and best signal, and the frames without the radiotap TSFT (Mosey drops
   those, and an engine needs it for the sync).
7. In reverse, also after any failed step and after Ctrl-C, `SIGTERM` or `SIGHUP` (they end the count; `SIGPIPE` is
   ignored, so a dropped adb never stops the teardown): the socket closed, `wonder0` down (deinit: `wondertap0`
   closes), `wonder0` removed (`NL80211_CMD_DEL_INTERFACE`).
8. `wlan0`'s link after, against the link before: asked again each second for up to 10 s while it is down; the end
   is `-ENOLINK` and `wlan0 lost its link` when it was associated before and is not again; `a roam` when its access
   point changed.

The last lines: `wonder: done: N frames, M AWDL action frames from P peer(s); wlan0 associated as before`, then
`ok`; or the step's error, then `failed`. Host-tested (2026-11-23, `test_wifi` 301 checks, 0 failed: `test_awdl_frames`
(radiotap with and without TSFT, a second present word, FCS at the end, a bad FCS, AWDL's PSF, MIF and other
subtypes, Apple's vendor action that is not AWDL, a public action, AWDL's data frame and others, an ACK, cut and
broken headers, more peers than kept); `test_wonder_vendor` (each command's attributes byte for byte, the MAC reply);
`test_wonder_session` (a stand-in nl80211: the order of every call, the refusals, a leftover removed, a failed
create, a refused frequency, a refused up (`-EBUSY`), a failed socket, a receive error, a refused removal, a Wonder
without `SET_FILTER` and `SET_FIXED_TX_RATE`, a signal, `wlan0` back after 3 s, lost, and not associated before)).
**Not run on the phone.**

### Ported AWDL / AirDrop stack (2026-11-28; backport audits 2026-11-29 & 2026-12-07 from `brunostjohn/ios-on-switch-lmao` `fdf962b832`)

The hosted Wonder bridge reserves a command slot for a validated AWDL disable request
when the ordinary queue is full. It services earlier accepted work before that request.
Bridge shutdown remains higher priority. Native iKernel still needs its own AWDL interface,
control path, and Wonder lifecycle integration.

Instead of GPL-3.0 OWL, OneiOS ports the clean-room `BSD-2-Clause-Patent` AWDL stack and AirDrop kernel/Bluetooth fixes
from `brunostjohn/ios-on-switch-lmao` (audited through `main` `fdf962b832`: `0150b66424`, `fcb9e9c885`, `0b26efb5b8`,
`d2895be2d8`, `689af8c5a9`, `9e92dc2526`, `b215cb3f18`, `f9dfdec090`, `a841150da5`; per-file `BSD-2-Clause-Patent`
SPDX headers verified, no `GPL-2.0-only` files copied) into the hosted kernel and bridges its raw 802.11 action and
data frames onto Samsung / Google Wonder 1.5/1.6 (`wonder0` / `wondertap0`) in `xnuhost`:

```
 iOS 27: sharingd (BLE type 0x05 + HTTPS/Bonjour) <-> wifip2pd (awdl0 ioctls + 64 KiB event ring)
   -> bsd/net/necp.{h,c} (hosted 0113)                SIGNING_IDENTIFIER outside APP_ID + DROP flag 0x08 session retry
   -> OneiOSAwdl.cpp + OneiOSAwdlNeighbor.c          awdl0 ifnet (IFEF_AWDL/ND6ALT, MTU 1560 / 1420 fallback), AirLink IOService + IOUserClient
   -> drivers/net/awdl/*.c (C11, BSD-2-Clause-Patent) sync, election, channel schedule, A-MSDU/LLC data, D2D services, Apple80211 facade
   -> OneiOSWifi.cpp (en0) + staged DroidVMVirtioNet  capability bit 32, VIRTUAL_IF_CREATE/DELETE/STATE, OW_AWDL_* (jumbo 1638 B 0x88b5)
   -> runtime/bridges/wifi/awdl.rs + wonder.rs        non-blocking poll worker -> Wonder 1.5 (wonder0 / wondertap0 PASSTHRU vdev)
```

- **XNU NECP local-network policy retry (`kernel/patches/oneios-hosted/0113-necp-signing-identifier-retry.patch`, from
  `0150b66424`)**: iOS 27's `networkd` creates local-network NECP socket policies carrying
  `NECP_KERNEL_CONDITION_SIGNING_IDENTIFIER` *without* `NECP_KERNEL_CONDITION_APP_ID`, paired with `DROP` policies
  carrying drop flag `0x08` (`NECP_POLICY_DROP_FLAG_RETRY_SIGNING_IDENTIFIER`). Stock `xnu-12377.121.6` evaluates
  `SIGNING_IDENTIFIER` only inside the `APP_ID` branch, drops it in `necp_kernel_socket_policy_is_unnecessary()`, and
  ignores drop flag `0x08`, silently dropping `sharingd` / AirDrop local-network connections. Under `#if XNU_HOSTED`,
  `0113` evaluates `SIGNING_IDENTIFIER` outside `APP_ID`, defers standalone `SIGNING_IDENTIFIER` rules until a matching
  `DROP` with flag `0x08` restores the session snapshot and rewinds the session with `check_signing_id = true`.
- **Wire protocol & jumbo AWDL transport (`drivers/net/oneios_wifi_proto.h`, `runtime/bridges/wifi/proto.rs`,
  `runtime/bridges/devices/virtio_net.rs`, `runtime/bridges/wifi/wlan.rs`, `staged/net_transport.rs`, from `0b26efb5b8`
  and `fcb9e9c885`)**:
  - Extends the in-band `0x88b5` control channel with `OW_AWDL_ENABLE` (6), `OW_AWDL_CHANNEL` (7), `OW_AWDL_TX` (8)
    guest->host and `OW_AWDL_CAPS` (21), `OW_AWDL_STATE` (22), `OW_AWDL_RX` (23), `OW_AWDL_TX_DONE` (24) host->guest.
  - Raises `OW_AWDL_MAX_FRAME` to `1600` bytes (matching `AWDL_MAX_FRAME`, so full-MTU 1524–1600 B macOS/iPhone AirDrop
    TCP segments and RFC 1042 LLC/SNAP frames are never truncated or dropped), with `OW_AWDL_MAX_PAYLOAD = 1616` and
    `OW_AWDL_FRAME_MAX = 1638` fitting inside `DroidVMVirtioNet.c`'s existing `2048`-byte (`2036` B payload) DMA buffers.
    Regular non-control Ethernet frames stay strictly `<= 1514` bytes across `virtio_net.rs`, `wlan.rs`,
    `OneiOSWifi.cpp`, and `DroidVMVirtioNet.c`.
  - `Wlan::send()` routes `OW_AWDL_*` directly to the dedicated `oneios-awdl` worker thread so AWDL TX is never blocked
    behind `wlan0` scans.
- **Unicast AWDL TX completion (`OW_AWDL_TX_DONE`, from `fcb9e9c885`)**: `awdl_data.c` marks every unicast data frame
  `in_flight` upon `host.tx()` and blocks subsequent unicast frames to that peer for `1.2 s` (`SWITCH_AWDL_REPORT_US`)
  until `switch_awdl_core_tx_done()` is called. `awdl.rs` now extracts the unicast AWDL sequence token (`awdl_data_token`,
  matching `switch_awdl_data_token`), maps `Ok(()) -> OW_AWDL_TX_ACKED`, transient backpressure
  (`-EAGAIN`/`-ENOBUFS`/`-EBUSY`/`-ETIMEDOUT`) `-> OW_AWDL_TX_EXPIRED` (clean requeue), and hard errors `->
  OW_AWDL_TX_FAILED`, and delivers `OW_AWDL_TX_DONE` with the last observed radio TSF. `OneiOSWifi.cpp` dispatches it to
  `oneios_awdl_host_tx_done()`, which calls `switch_awdl_core_tx_done()` + `switch_awdl_core_tx_ready()` + `rearm()`.
- **Portable C11 AWDL core (`drivers/net/awdl/`)**: `awdl_core.c`, `awdl_wire.c`, `awdl_data.c`, `awdl_schedule.c`,
  `awdl_services.c`, `awdl_tx.c`, `awdl_radio.c`, `awdl_apple80211.c` compiled into `liboneiosnet.a` by
  `oneios-tool kernel gen net` (`tools/oneios-tool/crates/oneios-kernel/src/build_oneios_net.rs`) with
  `-DONEIOS_AWDL_IOS27=1`. Broadcom-only firmware hooks (`awdl_bcm.*` / `awdl_native_*`) are omitted.
  - Throughput (2026-12-04, host-tested, not yet booted): `SWITCH_AWDL_DATA_BURST` 4→2 and
    `SWITCH_AWDL_DATA_HOLD_US` 2 s→4 s — the 2026-12-04 session (`out/session-logs/2026-12-04-owner-new`) flipped
    "data active"/"data idle" every ~2.2 s mid-transfer (each dip to 2 of 16 AWDL slots deafens for most of a second;
    peers hit "lost (timeout)"), and with the longer hold every flowing mark refreshes it, so the engaged 4/16-slot
    sequence survives until 4 s of quiet.
  - Coex, log-noise, and offload updates (2026-12-07, from `f9dfdec090` & `a841150da5`, host-tested only, not yet
    booted on phone):
    - Wildcard `A80211_IOC_AWDL_PEER_TRAFFIC_REGISTRATION` (`00:00:00:00:00:00`, e.g. `catspolicy`) is tracked
      separately from `peer_traffic_registrations` in `awdl_apple80211.{h,c}`, keeping AWDL active without escalating
      off-channel airtime to the peer-traffic slot mask.
    - `ONEIOS_A80211_AWDL_CLIENT_PROCESS` grants `"wifip2pd,wifid"` on `OneiOSAwdlInterface` / `OneiOSAwdlUserClient`.
    - `awdl_run_election()` and `switch_awdl_core_fw_role()` in `awdl_core.c` log only on role transitions (`root`
      <-> `follower`), eliminating repeated log lines on parent/root MAC rotation.
    - Per-packet TCP trace logging in `awdl_data.c` is compile-gated behind `SWITCH_AWDL_TCP_TRACE` (off by default in
      kernel builds, eliminating per-packet TCP header parsing and 800-line trace spam).
    - `switch_awdl_pack_service_responses()` (`awdl_services.c`) and `switch_awdl_core_pack_fullmac()` (`awdl_tx.c`)
      pack service responses by priority tier (AirDrop `0xc0 0x07/0x08/0x09` > `_asquic` > others; PTR/SRV/TXT within
      each tier) into bounded buffers without dropping already-packed records, alongside clean-room `offload_af` /
      `offload_data` firmware-offload peer/role/TX-retry/FIFO support (`switch_awdl_core_fw_peer`,
      `switch_awdl_core_fw_role`, 3x `SWITCH_AWDL_TX_UNACKED` retries with 802.11 Retry bit `0x08`).
- **Guest `awdl0` (`kernel/patches/oneios-hosted/net/OneiOSAwdl.{h,cpp}`, `OneiOSAwdlNeighbor.{h,c}`,
  `OneiOSAwdlPresence.h`, `OneiOSAwdlInput.h`)**:
  - `OneiOSWifi.cpp` advertises Apple80211 capability bit 32 (`A80211_CAP_AWDL`) once xnuhost answers `OW_HELLO` with
    `OW_AWDL_CAPS { capable: 1 }`, and handles `VIRTUAL_IF_CREATE` (94), `VIRTUAL_IF_DELETE` (95), and
    `VIRTUAL_IF_STATE` (503) on `en0`. Boot-arg `oneios-awdl=0` disables AWDL and falls back to a down-only `awdl0`.
  - `awdl0` uses `IFEF_AWDL` (`ND6ALT`, peers installed via `ifnet_notice_node_presence` / verified via `nd6_lookup` in
    `OneiOSAwdlNeighbor.c`), MTU `1560` — 40 B `awdl_data_encap` + 1560 = 1600 B, exactly the `OW_AWDL_CAPS.max_frame`
    the bridge advertises — (falling back to `1420` against older
    xnuhost builds), and registers `OneiOSAwdlInterface` (`IO80211InterfaceRole="AirLink"`) + `OneiOSAwdlUserClient`
    (64 KiB read-only event ring type 1, 4 KiB state page type 2, selectors 0-5 and 7).
  - Hardening (2026-11-29 & 2026-12-07): `oneios_awdl_host_caps` guards `initCoreLocked()` with `gCoreInitialized` so
    duplicate `OW_AWDL_CAPS` only refreshes channels instead of wiping a running core; explicit disable in
    `awdlRequest()` clears `gHostError` and `gStartPending`; Wonder MAC updates in `oneios_awdl_host_state()` flush
    stale `gInputHead` mbufs and refresh the facade; `oneios_awdl_active()` and `oneios_awdl_infra_freq()` expose
    lock-free atomics (with `oneios_awdl_set_infra()` updating the atomic frequency even before `gLock` exists or when
    `oneios-awdl=0`) for 3-mode Bluetooth coexistence.
  - Subclasses only kernel-builtin `IOService` / `IOUserClient` (not `IONetworkingFamily`), keeping `OneiOSWifi.late.o`
    vtable bindings untouched.
- **Host Wonder 1.5/1.6 bridge (`runtime/bridges/wifi/awdl.rs`, `wonder.rs`, `wlan.rs`)**:
  - `OW_HELLO` triggers a read-only `probe()` (`OW_AWDL_CAPS`); Wonder is never opened until `wifip2pd` sends
    `OW_AWDL_ENABLE { enable: 1 }`.
  - On enable, `AwdlSession` opens `wonder0`, applies Samsung Wonder's required order (`SET_REGULATORY` with
    `wlan0`'s own country — falling back from per-wiphy `"00"` to global `GET_REG` before defaulting to `"US"` —
    `SET_FREQUENCY`, `SET_FIXED_TX_RATE` HT MCS 0, `SET_FILTER` `00:25:00:ff:94:73`), logs optional `GET_CAP` (subcmd
    8), enables `SET_FEATURES(CH_HOPPING=1)` (subcmd 11, feature 0) on Wonder 1.6+, brings `wonder0` up (`wondertap0`),
    reads `GET_IF_MAC_ADDR`, and replies `OW_AWDL_STATE`.
  - **S24 Ultra One UI 8 STA MCC `-EINVAL` (`-22`) fix (2026-12-03):** On SM-S928B (`qca_cld3_kiwi_v2.ko` +
    `wonder.ko` 1.6.4), live Batch 9a boots showed every `OW_AWDL_ENABLE` on 5745 MHz failing after 2.5–3.15 s with
    `ONEIOS AWDL: Wonder stopped (error -22)` while `wlan0` was associated on 5220 MHz. Disassembly of
    `qca_cld3_kiwi_v2.ko` (`__wlan_hdd_start_wondertap_intf`) and `wonder.ko` (`wonder_start` / `wondertap_init`)
    proved the cause: `wonder_mac80211_init` defaults `ch_hopping` to 0, and `qca_cld3_kiwi_v2.ko` rejects same-band
    STA MCC (`policy_mgr_will_freq_lead_to_mcc(5745) == true && !(features & BIT(3))`) with `"STA MCC, CH hopping
    disabled, dont allow connection"` -> `-22` across 6 retries (`msleep(400)`). Both `AwdlSession::open_wonder()` and
    `wonder::run()` (`wifictl wonder`) now send `SET_FEATURES(0 /* CH_HOPPING */, 1)` when subcmd 11 is advertised, and
    `AwdlSession::open_wonder()` also falls back across non-MCC AWDL social channels (`sta.freq_mhz` if AWDL-valid for
    SCC, then `2437` DBS, `5220`, `5745`) if `set_up(true)` still returns `-EINVAL` (e.g. Wonder 1.5 or countries
    disallowing ch 149), with step-level `xnuhost E awdl:` error logging. Verified live in Batch 10b on S24 Ultra
    (`Wonder wonder0 up on 5745 MHz (sta 5220 MHz, country IN, vdev 16:f3:6c:36:fa:f2)`, 208 AWDL Action Frames and
    incoming AirDrop TCP SYNs received over the air from a Mac).
  - **S24 Ultra live AirDrop peer-freeze & IPv6 link-local fixes (2026-12-03, host-tested, pending kernel+runtime phone
    boot):** Batch 10b (`ioslog.txt`) exposed two guest-kernel bugs after Wonder came up:
    1. **Foreign hardware TSF epoch teleport (`OneiOSAwdl.cpp`, `drivers/net/awdl/awdl_radio.{h,c}`):** `awdl_core`
       started on guest `mach_absolute_time()` (`~103,131 s`), then `oneios_awdl_host_rx()` anchored `gClock` directly
       to WCN7851's smaller hardware radiotap `TSFT` on the first received frame, teleporting `gClock` backwards by
       hours (`awdl_handle_af()` dropped all 208 peer frames on `last_observation - m->tsf > 5 s`, and `armTimer()`
       slept for hours). `oneios_awdl_host_tx_done()` also re-anchored `gClock` to a stale `done->tsf_us`. Fix:
       `oneios_awdl_tsf_map_sample()` maps host radiotap TSFT smoothly into `gClock`'s epoch via a modular offset (and
       re-bases on `>50 ms` discontinuities), and `oneios_awdl_host_tx_done()` uses `nowTsf()` directly.
    2. **Stale `awdl0` IPv6 link-local after adopting Wonder's `vdev_mac` (`OneiOSAwdl.cpp`, `OneiOSAwdlNeighbor.{h,c}`):**
       `awdl0` was created with initial MAC `fe:b4:a9:89:bc:d8` (`fe80::fcb4:a9ff:fe89:bcd8`), then `oneios_awdl_host_state()`
       changed `awdl0`'s MAC to Wonder's `vdev_mac` (`16:f3:6c:36:fa:f2`) via `ifnet_set_lladdr()` without updating
       IPv6. The Mac discovered the phone over AWDL and sent 9 AirDrop TCP SYNs to `fe80:7::14f3:6cff:fe36:faf2:8770`,
       all dropped by XNU (`ip6_input_check_interface: no interface match ... received via awdl0`). Fix:
       `oneios_awdl_refresh_linklocal()` purges stale link-local IPv6 addresses (`in6_purgeaddr`) and re-attaches the
       new EUI-64 link-local (`in6_ifattach_aliasreq`, immediately non-tentative on `IFEF_IPV6_ND6ALT` and posting
       `RTM_NEWADDR`/`KEV_INET6_NEW_LL_ADDR`), and `OneiOSAwdl` updates `OneiOSAwdlInterface`'s `IOMACAddress` property.
  - The `oneios-awdl` worker sleeps on `poll([wake_pipe, rx_fd], -1)` (no polling loops or `sleep`), filters incoming
    radiotap frames via `wonder::radiotap_rx` (stripping FCS, dropping bad-FCS, non-AWDL, and self-echoed frames
    matching either Wonder's `vdev_mac` or the guest's `guest_awdl_mac`), forwards AWDL action & data frames as
    `OW_AWDL_RX` with TSFT/RSSI/frequency metadata, wraps outbound guest MPDUs with `wonder::radiotap_tx` (rate-limit
    logging channel-retune errors), emits `OW_AWDL_TX_DONE` for unicast AWDL data frames, and logs a 60 s `awdl:`
    TX/RX/retune summary while Wonder is active.
  - On `OW_AWDL_ENABLE { enable: 0 }`, `VIRTUAL_IF_DELETE`, or `Wlan::close_session()` / `Drop`, `AwdlSession::disable()`
    closes `AF_PACKET`, brings `wonder0` down (closing `wondertap0`), and deletes `wonder0` so One UI's Wi-Fi and
    Quick Share remain clean.
- **Bluetooth BLE AirDrop discovery & 3-mode 5 GHz / 2.4 GHz coexistence (`drivers/bluetooth/oneios_bt_coex.h`,
  `oneios_bt_h4.c`, `oneios_bt.h`, `oneios_bt_ios.c`, from `fcb9e9c885`, `f9dfdec090`, `a841150da5`)**:
  - `bluetoothd` sends Broadcom VSC `0xfce2` sub-op `0x1e` (duplicate-filter bypass) so repeated AirDrop/Continuity BLE
    adverts reach `sharingd`. `obt_local_answer` tracks `s->dup_bypass` (cleared on `HCI Reset` `0x0c03`) and
    `obt_fix_command` clears `Filter_Duplicates` on `LE Set Scan Enable` (`0x200c`) and `LE Set Extended Scan Enable`
    (`0x2042`) while bypass is active.
  - `obt_fix_command` computes the clamp mode via `oneios_bt_coex_le_scan_clamp_mode(awdl_active, infra_freq)` using
    lock-free `oneios_awdl_active()` and `oneios_awdl_infra_freq()` and shapes `LE Set Scan Parameters` (`0x200b`) and
    multi-PHY `LE Set Extended Scan Parameters` (`0x2041`) via `oneios_bt_coex_le_scan_shape_mode()` across three modes
    (preserving lower requested duty cycles proportionally and capping windows to `<=10 ms` / `16` slots):
    - `ONEIOS_COEX_LE_CLAMP_NONE` (0): 5 GHz/6 GHz or unassociated Wi-Fi infra with AWDL inactive -> untouched.
    - `ONEIOS_COEX_LE_CLAMP_AWDL_5G` (1): 5 GHz/6 GHz or unassociated infra with AWDL active -> `<=25%` passive
      (`div = 4`) / `<=33%` active (`div = 3`), avoiding over-clamping BLE discovery when 5 GHz infra has its own RF chain.
    - `ONEIOS_COEX_LE_CLAMP_2G` (2): 2.4 GHz Wi-Fi infra (`2412..2484` MHz, whether AWDL is active or not) -> `<=10%`
      passive (`div = 10`) / `<=20%` active (`div = 5`).
- **Tested (host only; not yet booted on phone)**:
  - `drivers/net/awdl/test/run_tests.sh` (ASan + UBSan): AWDL core, OWL frame/sync/election/iOS 26 capture interop,
    shared-radio scheduler, D2D service discovery, AirDrop/`_asquic` priority service packing (`switch_awdl_core_pack_fullmac`),
    wildcard vs peer traffic registration coex, `offload_af` / `offload_data` schedule/TX-retry/FIFO/bypass, role-only
    election logging, radio backpressure/recovery (`switch_awdl_core_tx_done`), RFC 1042 >1500 B frame unwrap,
    election/channel maps.
  - `kernel/tests/host.sh` + `git apply --check` on patched XNU `bsd/net/{necp.h,necp.c}`: `0113` NECP patch applies
    cleanly and satisfies all static hook/invariant checks.
  - `cd runtime && cargo test -p onebridges -p xnuhost-abi`: `wifi::proto` C header layout parity (`OW_AWDL_TX_DONE`,
    `OW_AWDL_MAX_FRAME = 1600`, `OW_AWDL_FRAME_MAX = 1638`), `wifi::wonder` radiotap & session tests, `wifi::awdl`
    unicast `OW_AWDL_TX_DONE` (`ACKED`/`EXPIRED`/`FAILED`), 1550–1600 B jumbo RX/TX, `guest_awdl_mac` echo drop, and
    `devices::test_devices::net_device` (jumbo `0x88b5` control frames TX/RX up to 1638 B vs oversized drops).
  - `cd tools/oneios-tool && cargo test -p oneios-kernel`: `net_transport` synthetic + pinned `DroidVMVirtioNet.c`
    jumbo `0x88b5` TX staging test.
  - `drivers/tests/host.sh` (`drivers/bluetooth/test_bt_env.c`): `0xfce2` sub-op `0x1e` dup-bypass, `0x0c03` reset
    clearing dup-bypass, and all three BT LE coex clamp modes (`NONE`, `AWDL_5G`, `2G`), band/interval/window
    boundaries, multi-PHY `0x2041`, and mode transitions.
- **Phone proof lines (after rebuilding `kernel.kc` with `0113` + `liboneiosnet.a` + `liboneiosdrivers.a` and rebuilding `xnuhost`, then booting on SM-S928B)**:
  - Host (`xnuhost.log`): `awdl: Wonder wiphy ... available for AirDrop/AWDL (channels 6/44/149, max 1600 B)`,
    `awdl: Wonder wonder0 up on 5745 MHz`, `awdl: Wonder wonder0 closed (...)` on disable / return to One UI.
  - Guest (`xnuhost.log` / `ioslog`): `ONEIOS AWDL: available via Wonder (channels mask 0x7, max frame 1600 B, MTU 1560)`,
    `ONEIOS AWDL: awdl0 created (..., MTU 1560)`, `ONEIOS AWDL: enabling Wonder on 5745 MHz`,
    `ONEIOS AWDL: Wonder active on 5745 MHz`, and AirDrop discovery + transfer completing without NECP drops in `ioslog`
    (`sharingd` / `wifip2pd`).

### The phone checks (for `wifictl p2p` and `wifictl wonder`; not run yet)

`oneios-tool phone wifi p2p|wonder` runs the staged `wifictl` as root (`wonder`'s lines as they come, through `adb
exec-out`; its arguments checked before they reach root's shell); tested against a stand-in `wifictl`
(`tools/oneios-tool/tests/phone/wifi.sh`, 24 checks, ALL OK on the Mac 2026-11-23).

Stage a runtime that has the new `wifictl` (`runtime/build.sh`, then `oneios-tool phone stage runtime-asis DIR`). One
UI running, no session, Wi-Fi on and associated, Bluetooth on:

```sh
T=tools/oneios-tool/target/release/oneios-tool
$T phone wifi p2p --save p2p-idle.txt              # (a) One UI idle
$T phone wifi p2p --save p2p-share.txt             # (b) during a Quick Share "Share with Apple devices" send to an iPhone
diff p2p-idle.txt p2p-share.txt
$T phone wifi wonder --seconds 30 --freq 5745 --save wonder-5745.txt   # (c) an iPhone near in AirDrop "Everyone for 10 minutes"
$T phone wifi wonder --seconds 30 --freq 2437 --save wonder-2437.txt   #     and on channel 6
```

What proves each:

- **(a)** `p2p: Wonder: wiphy N (wonder), ...` (Wonder's radio is registered at boot), its `vendor subcommands`
  line and `version 1.4 or 1.5` or `1.6 or later` (which Wonder One UI 9 ships), `p2p: Wonder: idle`, and
  `wonder: /sys/module/wonder: present`, `.../physical_name: present: wondertap0`, `/system_ext/bin/mosey_server:
  present`. `p2p: Wonder: no Wonder radio` with `/sys/module/wonder: none` means that Wonder loads only for Quick
  Share: then (b) shows it.
- **(b)** started while the share sheet looks for the iPhone: `p2p: Wonder: in use: ...` (Mosey's interface on
  Wonder's wiphy and its type), `the PASSTHRU vdev wondertap0 (index N, wiphy M) is up on F MHz` (the channel
  Google's engine chose: 2437 or 5745), `process: ... mosey_server`. The diff with (a) is One UI's AWDL path.
- **(c)** `wonder: wonder0 up (...): ok`, `the PASSTHRU vdev's address ...`, `up: wondertap0 (...) 5745 MHz`,
  then `AWDL: N action frames (P PSF, M MIF, ...) ... from K peer(s)` with N > 0 and an `AWDL peer:` line (the iPhone's
  AWDL address, random) prove that Wonder receives AWDL on this phone; no `radiotap: ... frames without the TSFT`
  line proves the TSFT an engine needs; `wonder0 removed (...): ok` and `wlan0: the same link as before` (or
  `a roam`) prove that the way back works. `refused: Wonder is in use` means that Quick Share still holds it (close
  its sheet); `up (...): Device or resource busy` means a connection in progress (try again);
  `AWDL: no frame at all` means Wonder's receive path gave nothing (the firmware or the filter); `no AWDL frame`
  with other frames means no AWDL on that channel (try the other one, the iPhone's share sheet open).

### Native iKernel AWDL

With a usable Wonder radio and Linux TAP support, xnuhost creates a session-owned `awdl0`
before launching the guest and serves its Apple80211 control requests through `awdl.sock`.
The shared AWDL core handles availability windows, frame conversion, and link-local address
translation between the TAP and the Wonder radio. iKernel exposes the TAP's MAC and scoped
IPv6 address to Darwin sockets. Its incoming TCP gate accepts link-local peers on that interface.
The AirLink IOKit service publishes sync, peer presence and service action events through a
shared ring with Mach notifications. The host installs the peer's IPv6 neighbor before publishing
presence and removes it when the peer disappears. On Wonder-capable sessions, the Bluetooth bridge
uses the hosted scan-window limits to share radio time with active AWDL and 2.4 GHz Wi-Fi.
The station remains on `en0` and `awdl0` carries no IPv4 or default route. Wi-Fi power-off
stops Wonder. Returning to One UI stops the worker and closes the TAP. An unavailable Wonder
radio or TAP leaves AWDL capability unadvertised.

The [split discovery schedule](airdrop.md#listening-on-the-station-channel) alternates the
station and AWDL windows on channels 44 and 149. It covers both halves of the shared
channel during one sweep without adding away visits. Host-tested with simulated timings.

The shared protocol tests, AirLink ring tests and Linux TAP neighbor lifecycle test passed.
On the phone, `ikernel: native awdl: awdl0 TAP` and `awdl: Wonder wonder0 up` report interface
setup and radio activation. Discovery and transfers still need testing on a second device in both directions.
Use a stock Apple peer first, then a Pixel 10 or Galaxy with Quick Share's AirDrop feature enabled.
Use the temporary Everyone visibility for reception, accept the transfer on the receiving device,
and verify matching checksums. Stock Android Quick Share can also offer a QR flow on devices
without direct AirDrop support. [Google Quick Share support](https://support.google.com/googleplay/answer/9286773)

### How iOS's `awdl0` maps onto Wonder (historical design, 2026-11-23)

The parts and who does what. The AWDL engine is not chosen yet (the owner's decision): OWL (C, GPL-3.0; the runtime
is MIT, so a separate helper process with its own licence is the plain way [I: no legal reading]) or our own.

**1. The guest's driver (`kernel/patches/oneios-hosted/net/OneiOSWifi.cpp`).** wifip2pd asks `en0` for
`VIRTUAL_IF_PARENT` (97) and `USERSPACE_P2P_OPTIONS` (389) and makes `awdl0` with `VIRTUAL_IF_CREATE` (94) on it.
The driver answers 97 with `en0`, makes a second interface (an `IO80211` virtual interface with its own address,
the role AWDL) for 94 with the AWDL role, and goes on refusing `llw0` and `nan0` (no engine for them). Then each
`AWDL_*` request (115 to 262 in 24A446's table) is passed to the host's engine as a control message and the answer
is the engine's. 24A446's shared cache names 82 `APPLE80211_IOC_AWDL_*` requests (read with `grep -ao` on
`out/dsc-24A446-full`: strings only, not yet mapped to their numbers [U]). Grouped by what the engine must do with
them:

| Group | The requests (24A446 names, `APPLE80211_IOC_AWDL_` left out) | The engine |
|---|---|---|
| On, off, the role | `CONFIG`, `CTL`, `OPER_MODE`, `STRATEGY`, `PRESENCE_MODE`, `QUIET`, `BLOCK_SET_COMMANDS`, `MAC_ADDRESS_IN_USE`, `BSSID`, `OUI`, `DEVICE_CAPABILITIES`, `RSDB_CAPS` | starts and stops the Wonder session (`wonder.rs`'s steps, kept open), the address of `awdl0` as the vdev's own, AWDL's BSSID, what we can do (one channel, HT20, one stream) |
| Synchronization | `SYNC_ENABLED`, `SYNC_PARAMS`, `SYNC_STATE`, `SYNC_FRAME_TEMPLATE`, `SYNC_FRAME_AP_BEACON_ALIGNMENT`, `PERIODIC_SYNC_FRAME_PACKET_LIFETIME`, `MASTER_MODE_SYNC_FRAME_PERIOD`, `NON_ELECTION_MASTER_MODE_SYNC_FRAME_PERIOD`, `GUARD_TIME`, `AVAILABILITY_WINDOW_AP_ALIGNMENT`, `EXTENSION_STATE_MACHINE_PARAMETERS`, `EXPLICIT_AVAILABILITY_WINDOW_EXTENSION_OPT_OUT`, `MAX_NO_MASTER_PERIODS`, `MAX_TREE_DEPTH`, `TOP_MASTER` | the availability windows: 16 TU (16.384 ms) each, counted against the master's TSF from its PSF and MIF (the radiotap TSFT of each received frame), our own PSF (about every 110 ms) and MIF (each window we are in), the window extensions, the sync tree |
| Election | `ELECTION_ALGORITHM_ENABLED`, `ELECTION_ID`, `PRIVATE_ELECTION_ID`, `ELECTION_METRIC`, `ELECTION_PARAMS`, `ELECTION_MASTER_COUNTS`, `ELECTION_RSSI_THRESHOLDS`, `GET_AWDL_MASTER_DATABASE` | the master election (metrics, counters, the top master), a slave beside an iPhone, the master alone |
| Channels | `SYNCHRONIZATION_CHANNEL_SEQUENCE`, `MASTER_CHANNEL`, `SECONDARY_MASTER_CHANNEL`, `COMMON_CHANNEL`, `PREFERRED_CHANNELS`, `SOCIAL_TIME_SLOTS`, `SCAN_RESERVED_TIME`, `PIGGYBACK_SCAN_REQ`, `DFSP_CONFIG`, `DFSP_UCSA_CONFIG`, `ENABLE_ROAMING`, `FORCED_ROAM_CONFIG` | the channel sequence it advertises: with Wonder 1.5 one channel only (every slot on 149, or on 6: `SET_FREQUENCY` once; [I] iPhones accept a sequence of one channel, as OWL runs on one); with 1.6 or later the schedule through `SET_CHANNEL_SCHEDULE_REQ` |
| Services and peers | `SERVICE_PARAMS`, `UPDATE_SERVICE_COUNT`, `PEER_SERVICE_REQUEST`, `PEER_DATABASE`, `PEERS_INFO`, `PEER_TRAFFIC_REGISTRATION`, `AWDL_ADVERTISERS`, `OOB_REQUEST`, `OOB_AUTO_REQUEST`, `OOB_SEC_PAYLOAD_REQUEST`, `AF_SECONDARY_PAYLOAD_CAPABILITIES`, `AF_TX_MODE`, `MI_BITMAP`, `UMI_TX_PEER`, `RSSI_MEASUREMENT_REQUEST` | the service parameters TLV of our frames (the Bonjour hashes wifip2pd gives), the peer table (each peer's address, its TLVs, last seen, signal) for wifip2pd's reads, and the driver's events when a peer comes and goes |
| Keys | `AES_KEY`, `ENCRYPTION_KEYS`, `ENCRYPTION_TYPE` | [U] what AWDL encrypts at layer 2 (AirDrop itself is TLS); answered "none" until known |
| Bluetooth and coexistence | `BTLE_ENABLE_SYNC_WITH_PARAMS`, `BTLE_PEER_INDICATION`, `BTLE_STATE_PARAMS`, `BT_COEX_AGREEMENT`, `BT_COEX_AGREEMENT_ENABLED`, `BT_COEX_AW_PROTECTED_PERIOD_LENGTH`, `CCA`, `TXCAL_PERIOD`, `MIN_RATE`, `BATTERY_LEVEL` | accepted with no effect (the host's radio does its own coexistence) |
| Statistics and logs | `STATISTICS`, `DEV_STATS`, `AIRPLAY_STATISTICS`, `LOW_LATENCY_STATISTICS`, `RTG_PEER_STATS_CONFIG`, `SIDECAR_DIAGNOSTICS`, `NEARBY_LOG_TRIGGER` | the engine's counters, else zeros |

**2. The engine on the host.** It owns the Wonder session for the length of a session (opened when wifip2pd turns
AWDL on, closed when it turns it off and always at the return: the way back). It reads radiotap frames from
`wonder0`'s `AF_PACKET` socket and writes radiotap-headed 802.11 frames to it (mac80211's monitor TX, then
Wonder's `tx`, then `dev_queue_xmit` on `wondertap0`). What it must do:

1. **Synchronization**: keep its availability-window counter in step with the master's (the sync parameters TLV:
   the window's sequence number, the TSF of the PSF or MIF, the TX delay), with the received frames' TSFT.
2. **The window schedule**: which channel each window is on, when it may send (in its own and the peer's windows),
   the extended windows while data flows.
3. **Election**: the master election and the sync tree; a slave beside an iPhone, the master when it is alone.
4. **Its frames**: PSF and MIF with the TLVs (sync parameters, election parameters, the channel sequence, the
   service parameters, the data path state, the host name, the version, HT capabilities), each in its window.
5. **The peer table**: from the peers' frames; it answers wifip2pd's peer requests and sends the driver's events.
6. **The data path**: Ethernet frames of `awdl0` to 802.11 data frames to AWDL's BSSID (Apple's LLC/SNAP header,
   OUI `00:17:f2`, then AWDL's data header and the frame's ethertype) and back, queued to the next window both sides
   are in. IPv6 link-local only; the neighbour addresses come from the peers' MACs.
7. **Bonjour** stays iOS's own: mDNSResponder sends mDNS on `awdl0` as multicast data frames; the service
   parameters TLV carries the hashes wifip2pd gives [I: from OWL and Stute et al., not read in wifip2pd].

The load is small for the host: a PSF every 110 ms and a MIF a window per peer, about 100 frames a second and their
syscalls (70 us each on this phone: under 1% of a core), plus the data. The windows' 16 TU timing is the engine's
own clock from the TSFT; the firmware holds the channel (Wonder 1.5) [I: OWL does the same on one channel].

**3. The frame path between the guest's `awdl0` and Wonder:**

```
send:    sharingd, mDNSResponder (iOS) -> awdl0 (OneiOSWifi's virtual interface)
         -> virtio-net: a second net device of xnuhost for awdl0, or an OW message on en0's link
         -> the AWDL engine (host): Ethernet -> 802.11 data + LLC/SNAP + AWDL header, held to the next window
         -> AF_PACKET on wonder0 (a radiotap TX header) -> mac80211 -> Wonder tx -> wondertap0 -> firmware
receive: firmware -> wondertap0 -> Wonder rx_handler -> mac80211 monitor -> AF_PACKET (radiotap with TSFT)
         -> the engine: action frames to the sync, election and peers; data frames to Ethernet
         -> virtio-net -> awdl0
```

The control path (the `AWDL_*` requests and their answers, the peer events) goes as new OW message types on
`en0`'s control link (`drivers/net/oneios_wifi_proto.h`), as the station's messages do. For the data, a **second
virtio-net device** for `awdl0` (xnuhost's `runtime/bridges/devices/virtio_net.rs`, a second entry in the device tree,
its own queues and address) is the better choice [I]: no encapsulation, no shared queue with `en0`, and iOS's own
interface statistics; an OW message type on `en0` is the smaller change if a second device costs more than it
seems.

**4. The limits on this phone** [F: Samsung's source; I: not run]: one channel (no hopping in 1.5); MCC with `wlan0`
when it is on another channel of the same radio (Google's Mosey disconnects a 5 or 6 GHz station for that, per
`midori01/XiaomiGlobalAirDrop`); the provider's init refuses during a connection or a roam; One UI's Quick Share and
ours cannot hold Wonder at the same time (`wifictl wonder` refuses then); the init sets the driver's country, so the
engine must give the driver's own.

**The order of the work:** (1) the phone checks above; (2) the owner chooses the engine; (3) one PSF sent and an
iPhone's PSF or MIF that names us as a peer received (the first TX test: `wifictl wonder` with a send step); (4) the
guest's `awdl0` and the control messages; (5) the data path; (6) AirDrop with Bluetooth on (section 4).
