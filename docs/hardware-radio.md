# Cellular data and positioning

[Hardware bridges](hardware.md) · [Device coverage](../README.md#devices)

Check the [active data slot](#identifying-the-mobile-data-slot) before interpreting subscription or registration failures. Review [GNSS availability](#native-gnss-availability) separately. See the [cellular guide](cellular.md) for modem evidence.

Dated commands and results apply to the stated build. For an existing phone use the [current workflow](../CLAUDE.md#existing-phone-installations).

## Native iKernel baseband notifications

On the S24 Ultra, [Boot #26](cellular.md#2-what-ios-27-needs-24a446--24b156-f-unless-marked)
queued platform callbacks but exchanged no QMUX frames before CommCenter was killed. The host-tested
fix starts QMUX1 on power-on and waits for a QRTR Network Access Service endpoint before publishing
transport readiness. Cellular registration and calls remain unverified.
[Shared eUICC discovery](cellular.md#native-ikernel-euicc-boundary-takeover)
is a host-only diagnostic. Native iOS has no independently assigned eUICC.

The [native firmware handoff](cellular.md#host-managed-modem-startup) requires a
live serving-system reply before using Android firmware. The bootstrap client
is released before guest traffic. Missing or ambiguous SIMs leave the data slot
unassigned. Boot 37 on the S24 Ultra recorded bidirectional guest QMUX1 traffic and
1,697 reset requests. One online request triggered 1,693 private NAS exchanges because PCI
closes also tore down discovery. [Separating power from channel lifetime](port-handoff/qmux-lifetime.md)
retains the watcher across closes. Real NAS loss still invalidates the saved state. Both SIM slots
reported absent on return. Carrier registration remains unverified.

On iKernel, `session-mode=takeover` alone leaves the modem bridge off. The
`--baseband-socket` argument names a path even when no listener starts. Check for
`ikernel: baseband: listening` and then for bidirectional guest QMUX traffic.
On V54AP iOS 27 guests, a missing socket also gates the
[radio manager job](userland.md#native-cellular-call-services). This addresses
the repeated missing-driver failure reported in [#319](https://github.com/akshaynexus/OneiOS/issues/319).
On the S24 Ultra running 24C69 a listener was present, but CommCenter reported
a missing Mav25 directory under a zero boot digest. The
[native Preboot manifest](cellular.md#native-preboot-across-ios-27-updates)
now follows the guest build. On the next 24C69 boot, CommCenter marked
firmware health as passing and both QMUX channels exchanged messages.
Both SIM slots reported absent. Network service remains unverified.
The separate 24A446 BBUpdater transport error remains unverified.

### S25 Ultra and S26 Ultra data handoff

The [native packet data fallback](cellular.md#native-packet-data-on-s25-ultra-and-s26-ultra)
accepts a matched SM-S938 / pa3q / SM8750 or SM-S948B / m3q / SM8850.
On the REDMAGIC NX809J (canoe, SM8850, QTI) with named or automatic detection, explicit `native-cellular=1`
also enables the bearer. Report #642 recorded `primary=cellular nameservers=0`.
Verify a live PDN, nonzero nameservers and a page load with Wi-Fi off on the phone.
Use `ONEIOS_S25_PDN=0` to restore the previous bearer selection.
The S25 Ultra profile enables native cellular by default for takeover. A saved
`native-cellular=0` still wins. S26 Ultra retains its separate opt-in.
Each session owns its network changes and preserves pre-existing Android routes,
rules, addresses and link settings. The contributor reported Safari over cellular
on an earlier S25 Ultra build; the revised cleanup and Android connectivity after
return still need an S25 Ultra test. On S26 Ultra with iOS 27.3, the host bearer
and DNS publication were observed across Wi-Fi transitions; Safari page loads,
calls and SMS remain unverified. On the S24 Ultra (SM-S928* / e3q / SM8650),
iKernel enables [the packet-data fallback](cellular.md#s24-ultra-packet-data-in-ikernel)
only with `native-cellular=1`. The S24 Ultra change has passed host tests only.

### S26 Ultra baseband experiment

The SM-S948B can explicitly request the native modem bridge under the
[cellular experiment](cellular.md#opt-in-native-radio-on-the-galaxy-s26-ultra).
The S26 Ultra host PDN and DNS publication have been observed on iOS 27.3;
successful page loads, calls and SMS are not established by that observation.
Other hardware retains its own cellular path.

### Base S26 mobile data in iKernel Takeover

The base S26 (`galaxy-s26` row, `cell-iradio=1`) without the native modem bridge now
brings up the host's own data bearer through `rild`'s `IRadio` client, gives the
`rmnet_data*` interface its address and has the takeover uplink route iOS's traffic
over it ([cellular.md](cellular.md#base-galaxy-s26-mobile-data-in-ikernel-takeover),
report 68 / issue #474). Host-tested only; `ONEIOS_CELL_DATA=0` or `cell-iradio=0`
turns it off.

## Native GNSS availability

The [iKernel GPS daemon](userland.md#native-gps-daemon-selection) can serve CoreGPS
requests before the Android GNSS HAL is available. Device discovery still checks
for `gnss.sock`. When opening `/dev/gnss` fails, the daemon returns
`COREGPS_RESULT_UNAVAILABLE` and waits for another request. A later `START`
can use the socket if it becomes available. No location data is synthesized.
The [subscription lifecycle](port-handoff/idroid-gnss-fork.md) scopes cached
fixes to an open descriptor and retires pending callbacks on the final
disconnect or HAL death. Only active clients receive fixes.
[Accuracy hints](https://github.com/tiann/iDroid/commit/d9030f39) combine
the strongest active requirement and the shortest interval. A request
of 100 m or coarser may permit low-power operation. Precise, emergency,
unknown and unobservable demand retain the best setting. A phone check
must verify `position mode interval=... low_power=...`, the first PVTM
and `HAL closed`. Vendors may ignore the low-power hint.

### Identifying the mobile data slot

The cellular parser requires a unique connected data slot. Without a
telephony registry it can use a single READY SIM. If the route points
to a modem but the slot is ambiguous or absent, the snapshot labels
the data SIM unconfirmed. It no longer attributes the route to SIM1.
Use `oneios-tool phone hw --out logs/phone-hw` in One UI for the list
of Binder and HIDL interfaces and the declared telephony features.
GNSS positioning alone does not imply satellite communications.

The SM-S928B on One UI declared `android.hardware.telephony.satellite`
and resolved `android.telephony.satellite.SatelliteService` to
`com.android.phone/com.android.internal.telephony.SamsungSatelliteService`
on 2026-12-14. The inventory lists two IRadioNetwork slots. The package
depends on Android's phone process, which is unavailable during native
takeover. No standalone satellite Binder endpoint was identified.
This does not verify an NTN subscription or a native satellite transport.
In One UI after Boot 31, Samsung telephony reported `SUPPORT_SATELLITE` and
`SUPPORT_SATELLITE_WRITE_MESSAGE` false for both slots, with zero active subscriptions.
These are observations for that configuration. They do not establish availability with a different carrier.

## Native call routing on REDMAGIC

For [#642](https://github.com/akshaynexus/OneiOS/issues/642), the physical iKernel
[baseband bridge](../runtime/bridges/baseband/README.md#native-call-notifications)
subscribes to call notifications on each VOICE connection. It also uses fresh call
snapshots to route audio. The NX809J uses Android call mode directly so refusal
of Samsung-specific parameters cannot block routing. Incoming setup leaves ringing to iOS. The original NX809J
log showed a prepared AudioRecord with capture stopped. Incoming calls, microphone
samples and two-way speech still need a phone test.

All four submitted sessions logged `the server took no frames in 300 ms` on
exclusive MMAP playback. The [NX809J profile](redmagic.md) starts on the
shared mixer that recovered playback. The [au Galaxy S22](s22.md) matches
SCG13 model and device on taro with SM8450 and keeps
Samsung bridges and Treble haptics. Both profiles require iKernel and hardware Metal.
