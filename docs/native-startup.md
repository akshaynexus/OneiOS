# Native session startup

[Native iKernel runtime](native-runtime.md)

- [First deliverable and cutover gates](#first-deliverable-and-cutover-gates)
- [Existing phone baseline](#existing-phone-baseline)
- [Graphics first and the motion bridge](#graphics-first-and-the-motion-bridge)
- [`xnuhost --mode ikernel`: supervisor, driver bridge, and zero-copy scanout](#xnuhost---mode-ikernel-supervisor-driver-bridge-and-zero-copy-scanout)

## First deliverable and cutover gates

1. Pin the upstream source and record this boundary. This commit is that
   step; there is no native launch command yet.
2. Give the Rust runtime a supervised, fail-closed startup with a versioned
   bridge handshake, then boot the latest supported iOS image (**iOS 27.2.1
   `24B156`**) to `launchd` on the designated S24 Ultra. No capability or
   existing security policy is silently disabled to make a boot succeed. Use
   OneiOS's Rust CLI (`oneios-tool build ikernel`) for build and staging.
3. Reuse bridges individually. Prove readiness, guest failure cleanup, uncapped
   on-demand memory (all available RAM with zero reserved RAM pool in `ikernel`
   mode), and the existing return to One UI before adding the next hardware
   capability. Validate permission and resource boundaries before giving the
   native backend access to real devices.
4. Compare hosted and Rust runs on the same hardware, image, resolution,
   refresh rate, workload, charging state, and matched temperatures. Count
   confirmed KMS flips, input response, app open and close timings, case and
   SoC temperatures, and resource pressure. Use the supplied 120 FPS and
   Wi-Fi targets as acceptance goals, not promises. Prove safe return both
   normally and after a runtime failure. Remove the hosted execution core
   only after the native runtime meets the cutover criteria; retain the
   hardware support code. Do not flip an existing device profile untested.

## Existing phone baseline

These are confirmed KMS presentations in the S24 Ultra app-cycle workload.
The percentile columns are the worst reported windows, not global percentiles.

| Run | KMS FPS | Worst-window p95 / p99 | Case / SoC peak |
|---|---:|---:|---:|
| ab-perf7-1 | 31.99 | 100.7 / 183.1 ms | 48.6 / 95.3 °C |
| ab-perf7-2 | 32.09 | 117.4 / 199.8 ms | 50.1 / 97.0 °C |
| ab-perf9-1 | 32.90 | 117.4 / 199.7 ms | 47.2 / 94.6 °C |

The `versions:` lines identify OneiOS 0.1.83 and **iOS 27.2.1 (24B156)** in all
three logs. Because `24B156` is the latest supported iOS build and the target
for the `ikernel` boot and A/B test, re-run a matched hosted/native pair on the
same `24B156` image under identical starting temperatures, charging state, and
workload before comparing results. The draft #274 public A/B (25.29 and 29.60
FPS) used different starting temperatures and is not a matched baseline. No
staged image or default profile changes follow from these historical numbers.

## Graphics first and the motion bridge

After a confined launchd boot, prioritize backboardd and SpringBoard with
GPU-accelerated composition, touch and display presentation. Compare the
existing Metal capabilities on Adreno 750 and target sustained confirmed
presentations at native 1440×3120 and 120 Hz. Record intervals against the
8.33 ms refresh period, missed refreshes, and the p95 and p99 frame times
during sustained motion. A compositor flush or panel mode alone cannot
establish graphical parity. Bring up other hardware services after this path.

The Qualcomm motion adapter owns the SSC source and drains one latest
sample per channel over a private stream. The GPL engine has a matching
snapshot client. Each frame preserves the physical units and the clock
domain. The host sensor worker stays independent of protocol I/O, and
hosted XNU continues to use its virtio input adapter.

## `xnuhost --mode ikernel`: supervisor, driver bridge, and zero-copy scanout

### Ordering DNS answers

When libinfo compares destination addresses, iKernel answers
[`com.apple.netsrc` queries](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/net/netsrc.c)
on the connected Darwin control socket. The reply includes the selected source,
interface and address preference. Version 2 reports an unreachable candidate
with its routable flag clear. Version 1 returns `EHOSTUNREACH`. Physical
interface information is reused for up to 20 ms per thread during a burst of
comparisons. Guest tunnel routes are checked for each destination.

Run `bash runtime/ikernel/test-host.sh netsrc` on Linux. The socket test
reproduces the former error 57 on the first send after a successful connect.
On the S24 Ultra running 24C69, the affected YouTube launch logged
`si_destination_compare` with `send failed: Socket is not connected` 32 times.
On the same phone after the update, the decoded YouTube launch had no such
errors. The player initially showed 0 KB of activity and 0.00 seconds buffered.
All 29 early `FigVideoQueueGMStats` entries reported zero frames enqueued.
After about seven minutes the hardware decoder opened AV1 at 1280×720.
The first attempt ended with an error. On retry the active queue displayed
360 frames in six seconds with zero drops, then YouTube set the playback
rate to zero at 65.110 seconds and showed an error again. Neither the long
startup nor the interruption has an established cause.

### Network Extension tunnel support

iKernel implements the Darwin netagent control socket and NECP policy-session
actions. Applied policies are shared across guest processes and evaluated on
socket connection and sends. Unsupported policy conditions and results are
rejected so that an unenforced policy cannot silently pass traffic.
The last local descriptor or fileport releases that process's policy
reference. A duplicate inherited across fork keeps the policy active.
Guest task teardown releases remaining references, including after a kill,
and the last release withdraws the policy and invalidates cached results.
Socket domain attributes are shared by socket cookie across descriptor aliases.
The utun control supports binding a unit before connecting it, with interface
creation deferred until connect.

Changing guest routes or a tunnel's addresses, flags or MTU requires a
guest effective UID of zero. The check runs on each mutation, including
requests through an inherited descriptor. Interface queries remain available.

For connected Unix sockets, `LOCAL_PEERPID` and `LOCAL_PEEREPID` report the
guest PID corresponding to Linux's peer credentials. This lets services such
as mDNSResponder identify clients of ordinary new Unix connections instead of
receiving zero. Linux records those credentials at connection or socketpair
creation; a later descriptor transfer or effective socket delegation is not yet
reflected in these results. Unknown host PIDs are rejected, not exposed to iOS.

The guest utun control socket is backed by a nonpersistent Linux TUN and a
packet-framing proxy. The tunnel uses libc's target-specific `TUNSETIFF` request
type on both the Linux test host and Android. Connecting the control socket preserves nonblocking mode
and directs existing kqueue read and write filters to the connected packet socket.
The netagent control performs the same handoff for its datagram socket,
including filters registered with `EV_CLEAR` before connect.
Policy-selected sockets bind to that interface. Separate
IPv4 and IPv6 routing tables and output-interface rules keep Android's default
routes unchanged. Guest route socket updates also select the tunnel by longest
destination prefix, with more-specific physical routes retained as exceptions.
An `RTM_CHANGE` that selects a new interface replaces the matching route instead
of leaving a stale tunnel route at the same prefix.
A socket scoped by `IP_BOUND_IF` or `IPV6_BOUND_IF` installs its private
table before sending, even when no guest route or policy is published.
IPv4-mapped IPv6 destinations use the IPv4 tunnel table.
The connected socket also takes `recvmsg_x` and `sendmsg_x`: NetworkExtension reads a
tunnel only with `recvmsg_x`, and packets it cannot read keep the socket readable, so
`identityservicesd` spins on its read event.

On 2026-12-28, a Galaxy S25 Ultra (SM-S938B) running iOS 27.2.1 and Happ
loaded `apple.com` and `example.com` in Safari with the tunnel active. The
previous repeating `identityservicesd` high-rate events were absent during
the check. The two tunnel batch regression tests passed on Android ARM64.
This was a short device check; extended stability was not measured.

An explicit NECP `utun` scope follows the tunnel's configured address families.
NECP `COPY_INTERFACE` returns the live tunnel's name, index, MTU, delegate,
multicast capability and scoped default routes. Unbound remote endpoint
queries use the same longest-prefix tunnel selection as guest sockets.
Wi-Fi-scoped NECP flows also follow that selection when the destination
routes through the tunnel. The tunnel provider itself keeps its physical
route so its upstream connection cannot loop back into the tunnel.
NECP policy sessions support account and XNU's generic or named entitlement
conditions for socket flows. Socket evaluation uses the registered client's
account and domain along with the actual socket endpoints. A session is still
rejected if it contains an unsupported result or condition.
Bound-interface conditions evaluate Darwin interface flags, extended flags and
extra flags using XNU's per-word overlap rules, including negated conditions.
Delegated socket policies distinguish the effective process from the process
using the socket and evaluate the delegate platform-binary condition.
IP tunnel results read the interface name after the four-byte secondary result.
This keeps sockets already bound to the tunnel, including the system resolver's
UDP sockets, on the interface named by the VPN policy.
On 2026-12-29, a Galaxy S25 Ultra (SM-S938B) with Happ connected showed
`utun1` as the primary interface. A live UDP DNS query sourced from
`198.18.0.1` received two answers, and Safari loaded example.org and
wikipedia.org. The owner also confirmed YouTube worked. This check does not
establish long-term stability.
On 2026-12-29, the owner confirmed Safari loaded with Happ connected on a
Galaxy S25 Ultra (SM-S938B), after the iKernel update. Telegram had remained
usable during the failure. Long-term stability was not measured in this check.
When a tunnel changes, each Wi-Fi-scoped TCP stream and connected UDP flow
(including QUIC) gets its own NECP update even if Wi-Fi and DNS stay the same.
Reading one flow's result leaves the others pending.
NECP reports tunnel policy parameters and delegated interfaces separately.
Connected IPv4 flow viability checks the tunnel's current source address.
For global IPv6 destinations, `sendto`, `sendmsg` and `sendmsg_x` select
the guest route before testing host reachability. This allows an IPv6
tunnel over a physical IPv4-only uplink.
The netagent control socket supports token count and low-water queries and
low-water configuration. Token storage and consumption are not yet implemented.
A restarted agent can register its UUID once the last alias of its old
control socket closes. Retiring the old registration clears its interface
associations and client assertions before the UUID can be reused.
`connectx` accepts the same tunnel interface and installs its routing table before
connecting. A tunnel-scoped IPv6 connection uses its own routing table for
reachability.
The interface supports the privileged `SIOCSIFISVPN` flag, reports it through
`SIOCGIFXFLAGS`, and reports its delegated interface through `SIOCGIFDELEGATE`.
To use the provider path, a live extension must have `tunnel` in its bundle
name and declare `packet-tunnel-provider` in its Network Extension entitlement.
The software guest reads the executable's entitlement data. This check alone
does not authenticate its publisher. The extension and its children retain
physical connectivity to the VPN server. The proxy core
(Xray and friends) usually runs from a data-container path without `.appex`, so
the check also walks up to eight guest parents for a tunnel-extension ancestor.
Sockets explicitly delegated to the extension
also use the physical uplink. Delegation is checked against the process lifetime
and requires the socket delegation privilege. On the SM-S938B, mDNSResponder
identified the tunnel provider and delegated its upstream DNS socket after the
Unix peer PID fix.
Other applications' DNS remains subject to the guest routes. Loopback proxy connections remain local,
and the provider's own transport sockets select the physical uplink before
guest tunnel policies are evaluated. The proxy removes its rules when the control socket closes,
and the supervisor removes matching orphan rules after a session stops.
If the process hosting the packet pump dies, its reaper also retires the
interface and its guest routes, invalidates the route cache and removes
that tunnel's host rules. A late exit cannot retire another owner's unit.
The packet bridge keeps one pending packet per direction when a write would
block, and waits for write readiness before retrying. End of input or a
permanent read error stops the proxy. Interrupted or temporarily unavailable
reads return to the readiness wait. This bounds buffering
while applying backpressure to the sender.
The worker must start successfully before connect replaces the control
descriptor. A guest fork closes the child's copies of the private TUN
and proxy endpoints while preserving guest-facing descriptors.
See [userland.md](userland.md#vpn-consent-on-the-software-guest) for consent
handling and [building.md](building.md) for staging commands.

On 2026-12-26 the SM-S938B running iKernel and iOS 27.2.1 (24B156) passed
the VPN flag, Unix peer PID and route replacement tests. With Happ on a
manually selected server and Xray TUN enabled, the guest reached an IPv4
HTTPS server through the tunnel and a named HTTPS server through Happ's
local SOCKS proxy (both HTTP 200). Happ recorded `[tun >> proxy]` for the
first connection. Before the NECP interface fix, Safari still stalled.
mDNSResponder received valid UDP responses but marked the VPN DNS service
unusable, and Network.framework reported the required utun4 path unsatisfied.

After the NECP interface, socket viability and netagent token-count changes,
the SM-S938B booted the updated iKernel. The owner confirmed Safari loaded
with Happ connected. The live interface reported the VPN agent active
(flags 0x3), and Happ's access log recorded DNS and TCP HTTPS traffic from
198.18.0.1 with the `[tun >> proxy]` route. The test used the manually
selected Lithuania profile with Xray's internal TUN enabled.

`xnuhost --mode ikernel` (`engine=ikernel` in `xnuhost.conf`, implemented in `runtime/xnuhost/src/ikernel_host/` and
`runtime/xnuhost/src/display.rs`, detailed in [booter.md](booter.md) 2.10) is the MIT host-side supervisor and hardware
driver bridge for the separate GPL `ikernel` and `ikernel-gpuhost` executables. Hosted XNU (`engine=xnu`) remains the
shipping default until phone validation passes.

### First switch and loader check

In [issue #299](https://github.com/akshaynexus/OneiOS/issues/299) the SM-S938B
passed the 0.1.84 image checks and started the GPU host. The first exec failed
on the missing `System/Cryptexes/OS/System/Library/Caches/com.apple.dyld`
directory under the native root. The launcher exited 134, the supervisor returned
4 and One UI recovered. The raw hosted volumes alone could pass preflight.

The [first switch](building.md#first-ikernel-switch-on-iphone182-24b156) now builds
the missing default root and its sibling disk in private staging. The loader's
`--check-root` follows guest paths for launchd, dyld and the shared cache. It checks
the arm64 Mach-O headers, cache mappings, and the presence and UUID of each
declared subcache without mapping the cache or starting launchd. A failed check
leaves any existing root intact. A successful install publishes the root last.

**Host validation only.** A Linux replay extracted the original 24B156 volumes,
checked the resulting root, rejected a missing `.01` subcache and accepted it
again after restoration. An upgrade replay installed all five bundled service files,
kept AirPlay preferences, the stock job backup and service overrides byte-identical,
and skipped reinstallation on the next check. The test substituted the disk signature for the
Android-only guest formatter. No S25 Ultra boot was performed. On the phone,
verify `iKernel root prepared` followed by a new `Preflight passed`, launchd
survival, first scanout and a successful return to One UI. The next switch
must reuse the root without extracting the image again.

### Android boot and SELinux labels

On the SM-S918B in [#681](https://github.com/akshaynexus/OneiOS/issues/681),
Android's `post-fs-data` step spent over two minutes walking `/data` before
zygote started. During [iKernel preparation](building.md#android-boot-after-ikernel-installation),
the phone tool runs Android's `/system/bin/restorecon -R` separately on the verified
default V54 root and verified copies in private firmware slots. This lets each
tree finish independently of errors elsewhere under `/data`.
[Android's SELinux library](https://android.googlesource.com/platform/external/selinux/+/refs/heads/main/libselinux/src/android/android_device.c)
records a `security.sehash` digest of the matching file context rules. A matching
digest lets `init` skip the directory and its descendants even if it still scans
the rest of `/data`. A policy change can require a new scan.

OneiOS keeps a separate `.oneios-restorecon` retry record beside each root.
Only Android writes `security.sehash` and checks whether it still matches.
The next switch, even without a hosted image, checks a root again if its record
is missing, its digest was lost, the Android build fingerprint changed or the
guest stamp changed. It skips roots already covered. After a failure each root
gets one automatic retry.

Each saved root uses its own guest stamp. The active root tracks the selected
guest payload, camera tool and installer. An unrelated host runtime change no
longer invalidates the guest installation. Full installation integrity checks
still apply when replacing the payload.

Host-tested only. The preparation log reports `security.sehash present`
when the command succeeds and the directory has a 20-byte digest. The message
alone cannot confirm a match. On failure the tool reports the command status
and recognized system errors without logging guest filenames. On successive
Android boots, look for a shorter
`restorecon --recursive --skip-ce /data` step and no further `Could not stat`
lines beneath `ikernel-root`. Android may also log `Skipping restorecon on directory`
for the root or one of its parents.
