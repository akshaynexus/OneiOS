# Guest platform differences

[iOS userland](userland.md)

- [5. iPadOS to iOS: what differs from UniXNU and droidvm](#5-ipados-to-ios-what-differs-from-unixnu-and-droidvm)
- [Split status bar](#split-status-bar)
- [S25 FE startup recovery](#s25-fe-startup-recovery)
- [Import a saved Wi-Fi network](#import-a-saved-wi-fi-network)
- [VPN consent on the software guest](#vpn-consent-on-the-software-guest)

## 5. iPadOS to iOS: what differs from UniXNU and droidvm

Everything they publish at 27.0.1 is iPad17,3 (J820AP). Checked against the iPhone18,2 device tree of the
owner's IPSW (`out/kernel-inputs/24A446/devicetree.bin`, read locally, never committed):

| Piece | iPad (droidvm) | iPhone18,2 here |
|---|---|---|
| model, target-type, compatible | iPad17,3, J820, J820AP | iPhone18,2, V54, `V54AP iPhone18,2 AppleARM` [F] |
| chip-id, board-id | 0x8142, 12 | 0x8150, 0x0E [F] |
| `/product` idiom, subtype, scale | pad, 2732, 2 | phone, 2868, and the UI scale (3, or 2) [F] |
| Display | 2048x2732 @2x landscape handling | the host panel's native mode, 1440x3120 portrait at 120 Hz, every pixel rendered by the guest; @3x (480x1040 points) or @2x (720x1560 points). Section 5.1 |
| Scale fixup | two instructions of the iPad cache so a virtual display is not forced to an iPad mini layout | QuartzCore's rule read in this build's cache (it is the iPad's code at the same offset): @2x is its own answer, @3x takes two text fixups xnuhost adds. Not verified in a running guest. Section 5.1 |
| Buttons | hold, voldown, volup, home-button-type 2 | the same three; the tree also has `ringeren` (Action button), no host key for it |
| Baseband | none (Wi-Fi iPad) | the tree has `/baseband` (`baseband,n41`): the booter must leave it out |
| `/filesystems/fstab` | not in their trees either (UniXNU's boots log the same APFS line) | the tree has it; the booter must leave it out (section 10) |
| Telephony daemons | CommCenter disabled | kept and idled (section 4) |
| fairplayd | `fairplayd.A2` | `fairplayd.H2` |
| Setup panes | iPad set | the same flags cover SIM and Face ID panes [I] |
| Hardware daemons | - | nfcd, seld, seserviced, nearbyd (UWB), softposreaderd, aned disabled; biometrickitd, cameracaptured idle |
| Trackpad, Pencil, pointer fixes, `BKForceMirroredOrientation`, iPad wallpaper overlay, windowed apps | present | dropped: none applies to a phone. The kernel's wallpaper bind mounts name iPad files and must go |
| Metal clients | `*` on 27 | the named list (`WidgetRenderer_Default`, `*Poster*`, `iconservicesagent`, `SBRendererService`); backboardd always has it |
| Addon visible-check | `AGXMetalG17G.bundle` | the iPhone's AGX bundle name [U] |
| Dynamic Island, always-on | - | follow the identity (`island-notch-location`, `oled-display` are in `/product`) [U] |
| `/product` as the guest gets it | - | [F, 2026-11-13] not the profile's `[adt.product]` and not the IPSW tree's: xnuhost copies `/product` only from `<image>/identity.adt`, which no script writes (none in the PC's set; a `kernel.kc.adt` sidecar could carry one, none does), so the guest has `product-name`, `artwork-scale-factor` and `model` only (until 2026-11-22; since then the loader's no-identity branch also writes 24A446 V54's `artwork-device-idiom` phone, `artwork-device-subtype` 2868, `artwork-dynamic-displaymode` 0, `graphics-featureset-class` APPLE10 and its fallbacks without APPLE2, and `artwork-display-gamut` sRGB: "The artwork answers" below) (no `artwork-device-idiom`, `artwork-display-gamut`, `oled-display`, `island-notch-location`, ...). The profile says `artwork-display-gamut "sRGB"`, xnuhost's machine tree `P3` when an identity is given. `--set identity=out/kernel-inputs/24A446/devicetree.bin` is the A/B test (`kernel/patches/oneios-hosted/display/README.md`, "Colour, depth and the panel") |

### 5.1 The screen: native resolution, 120 Hz, UI scale 3 or 2

The guest does not present the iPhone 17 Pro Max's own 1320x2868 frame. It renders the Galaxy S24 Ultra's panel at
its native mode, **1440x3120 at 120 Hz**, and the display helper shows that frame 1:1 (`runtime/display/README.md`).
The UI scale is a setting, at full resolution either way:

| Scale | Points | Against the Pro Max's 440x956 | Physical size of a point (505 ppi) |
|---|---|---|---|
| 3 (default) | 480x1040 | 9 % more points each way | 1/168 inch (the iPhone's: 1/153): everything 9 % smaller; a 44-point target is 6.6 mm (7.3 mm on the iPhone) |
| 2 | 720x1560 | 64 % more points each way | 1/253 inch: everything 61 % of the iPhone's size; a 44-point target is 4.4 mm |

**Setting it.** One value, in every place that states it:

```sh
oneios-tool build image PROFILE --repo . --scale 2 --kernel-kc KERNEL   # the image: roottweak apply --scale 2
xnuhost ... --set scale=2                              # one run, over the image's value (bench)
```

| Place | Written by | Read by |
|---|---|---|
| `boot-contract.json` `display.scale`, `display.points`, `adt.chosen.display-scale`, `adt.product.artwork-scale-factor` | roottweak (`config.device(scale=)`) | people, the booter |
| `identity.expect` on the Data seed: `main-screen-scale`, `main-screen-width`, `main-screen-height` | roottweak | `oneios-mg` in the guest |
| `overlay/userland/xnuhost.conf` `scale=N` | roottweak | xnuhost |
| `/chosen display-scale`, `/product artwork-scale-factor`, `/chosen/xnuhost display-*`, boot argument `offline-legacy-unit-scale=N` | xnuhost (`docs/booter.md` 2.8) | MobileGestalt, the framebuffer driver |
| `/chosen text-fixups` (scale 3, build 24A446, 24B156 or 24C69) | xnuhost | the kernel, for QuartzCore |

By default, the iKernel iOS launch renders at the host panel's native geometry (`--panel 1440x3120@505`, 480x1040 points
at `@3x` on the Galaxy S24 Ultra), matching the hosted engine above. When `display-resolution=balanced` is explicitly
selected, xnuhost passes `--phone-display 1179x2556@3` (393x852 points) independently of the physical KMS scanout mode.
`phone ikernel sync-v54` applies the matching 24B156 `CADisplayMode preferredScale` patch. The macOS iKernel launch does
not receive an iOS phone display layout.

Width and height are not a setting: xnuhost takes them from the panel, and the profile's `[display]` (1440x3120,
120 Hz) is what it finds on this phone. An image built before this change has `main-screen-width=1320` in its
seed's `identity.expect`: rebuild the image set, or `oneios-mg` reports the difference. `out/image/24A446` has
not been rebuilt.

**What iOS 27 reads** (24A446; [F] read in the cache or a reference, [I] inferred, [U] unknown):

- `main-screen-scale`: MobileGestalt answers it from `/chosen display-scale` [F: UniXNU
  `docs/guide/mobilegestalt.md`]. `main-screen-width`/`height`: [I] from the framebuffer's mode
  (MobileGestaltHelper opens the framebuffer in every boot), not from the device tree, which has no such
  property; not confirmed in the cache.
- The render server's scale: `-[CADisplayMode preferredScale]`, QuartzCore, `dyld_shared_cache_arm64e.01` at
  file offset 0x40b1758 [F: disassembled here; the instruction Droid-VM patches for the iPad, `cmp x8, #1080`,
  is at the same offset 0x40b17b8, so the phone and the iPad have one QuartzCore]. In order: the mode's own
  preferred scale if it has one (a real iPhone's panel driver supplies 3); else, in a virtual device, 2, or the
  mode's native-scale field when that is more; else 2 for a mode taller than 1080 pixels and 1 otherwise.
  `display-scale` is not read. This framebuffer's modes carry no preferred scale, so **the unchanged answer is
  2**. For 3, xnuhost adds two fixups (`mov w9, #2` -> `#3` at 0x40b17a8; `mov w8, #1; cinc` -> `mov w8, #3;
  nop` at 0x40b17bc). iOS 27.2.1 (24B156) has the same function, the same 32 instructions, at 0x3f9d6f4 (found by its bytes, one match in .01, and checked by its selector, entry 11 of the same method list): its two fixups are at 0x3f9d744 and 0x3f9d758 with the same bytes; iOS 27.3 (24C69) has it at 0x3fd8e44 with fixups at 0x3fd8e94 and 0x3fd8ea8 (`runtime/xnuhost/src/config.rs` `SCALE_FIXUPS_3X`, per build; a build not there gets none). Which of the two paths this guest takes ([U]: the byte tested is a global set once, taken
  to be "virtual device") does not matter, both are changed.
- The refresh rate: the framebuffer's refresh attributes and `IOMFBDisplayRefresh` (minimum interval 1/120 s,
  maximum 1/24 s), as a ProMotion panel reports them (`kernel/patches/oneios-hosted/display/README.md`). No
  MobileGestalt answer is written for it; [U] whether anything consults one.
- `ArtworkDeviceSubType` stays 2868 and `artwork-device-idiom` phone: the subtype names the Pro Max's set of
  artwork and its layout metrics, and nothing in an iPhone's OS image is made for a 3120 subtype [I].

**The artwork answers (fix-artwork-traits, 2026-11-22).** CoreUI picks each image of an asset catalog (`Assets.car`) by
the device's artwork traits, which it asks MobileGestalt for (`ArtworkTraits`: `ArtworkDeviceIdiom`,
`ArtworkDeviceSubType`, `ArtworkDisplayGamut`, `ArtworkGraphicsFeatureSetClass`, `ArtworkDeviceScaleFactor`), and
MobileGestalt reads them from `/product`. Without an identity tree the guest's `/product` had only `product-name`,
`artwork-scale-factor` and `model`, so the answer was `{ArtworkDeviceScaleFactor = 3}`:

- [F] iOS's log (the 2026-11-22 20:28 session): `CUICatalog: couldn't get 'kMGArtworkDeviceIdiom' from MGCopyAnswer got
  '{ArtworkDeviceScaleFactor = 3;}'` (and the same for `kMGArtworkDisplayGamut`, `kMGArtworkGraphicsFeatureSetClass`),
  117 lines, from SpringBoard, iconservicesagent, Preferences and the apps.
- **Not the cause of the `faccessat` storm** (checked on the phone): Spotlight's 171000-179000 `faccessat` calls each 30 s
  (105% of a core; MobileNotes 74000; WebSheet about 6000 a second), which the stack samples put in UIKit's
  `__UIImageCollectImagePathsForPath`, went on with this fix on a fresh Data store (172846 in one 30 s period), while
  the CoreUI lines went from 117 to 0. The storm, and the keyboard that waits for Spotlight's busy main thread, are
  still open (the next boot names the files with `oneios-sysfail-enoent=1`).

The loader (`runtime/loader/src/machine.rs`, `Machine::tree`; `machine.c`'s `xl_machine_tree` when this was written) now writes, without an identity, the values of 24A446's
V54 device tree (`out/kernel-inputs/24A446/devicetree.bin`, read with `xnuloader-inspect adt`): `artwork-device-idiom`
"phone", `artwork-device-subtype` 2868 (or 2340 on a 1080x2340 panel, the iPhone 12/13 mini 360x780-point grid; `artwork-subtype=N` overrides either; ported from `NoNameBuilder/OneiOS` `2a021be7`), `display-corner-radius` when `corner-radius=N` is non-zero (two little-endian u32s, radius and 1; 34 on `galaxy-s25`, `120df342`), `artwork-dynamic-displaymode` "0", `graphics-featureset-class` "APPLE10",
`graphics-featureset-fallbacks` "APPLE9:APPLE8:APPLE7:APPLE6:APPLE5:APPLE4:APPLE3:APPLE3v1:APPLE1:GLES2,0" (APPLE2
taken out, as with an identity; since 2026-11-25 only with xnuhost's `astc=0`: at the default `astc=1` APPLE2 and MTL2,2 stay, MobileGestalt
answers DeviceSupportsASTC, and SpringBoard's snapshots are kept JPEG or PNG by the Metal plug-in's `SnapshotFormat.inc`, which
is what the blank app-switcher cards below came from; docs/switches.md `astc`), and `artwork-display-gamut` "sRGB" (the device tree has P3; the display helper tags the
frames sRGB). Test: `runtime/loader/tests/test_loader.c` (177 checks, the C loader; its cases are in `runtime/loader/tests/loader.rs` since the Rust port). On the phone (2026-11-22 21:28, a fresh Data store from the seed): 0 `couldn't get 'kMGArtwork...'` lines in iOS's log (117 the session before). MobileGestalt's cache
(`containers/Shared/SystemGroup/systemgroup.com.apple.mobilegestaltcache/Library/Caches/com.apple.MobileGestalt.plist`,
`CacheVersion` 24A446) pulled at 21:22, before that boot, held `ArtworkTraits = {ArtworkDeviceScaleFactor = 3}` (key
`oPeik/9e8lQWMszEjbPzng`): the answers of the tree of its own boot. **Correction (2026-11-22, enable-camera-app):** an
existing store did not keep an old cache. Until hosted 0084 the kernel removed the cache at every boot (the base's
`native_gestalt_cache_drop`, `bsd/kern/kern_exec.c`), and MobileGestaltHelper made it again from that boot's tree
(below).

**MobileGestalt's cache follows the tree (hosted 0084, 2026-11-22).** MobileGestalt reads the device tree and keeps the
answers (strings in `CacheExtra`, booleans such as `still-camera` in `CacheData`); it builds the file again only for
another OS build. With the cache removed at every boot, each boot ran its first seconds without one: iOS's log of the
phone's boot of 2026-11-22 17:01 has `Could not open .../com.apple.MobileGestalt.plist: No such file or directory` from
144 processes between 17:01:39.6 and 17:01:47.6 (271 in 21 s at 16:30, 48 on the fresh store at 15:59), one line each
process; each then worked out its answers itself [I: IOKit lookups and XPC to MobileGestaltHelper, whose `platform fast
path elided` lines number 189]. Now xnuhost's loader writes `/chosen oneios-identity`, a hash of what MobileGestalt can
read that stays the same from boot to boot (`machine::identity` in `runtime/loader/src/machine.rs`, C: `xl_machine_identity`; [booter.md](booter.md), the loader), and the kernel,
before launchd, compares it with the marker `/private/var/oneios/mobilegestalt-identity` (16 hex digits). When they
differ, or there is no marker (every store from before 0084), it removes the cache and writes the marker: the next
answers are worked out from this tree, so a device-tree change (the camera nodes of `docs/hardware.md` 7) reaches an
existing Data store once. When they are the same the cache stays. One line in `xnuhost.log`: `oneios-mg-cache:
identity 1a2b... (marker none): cache removed (0), marker written (0)`, or `... (marker the same): cache kept`. Boot
argument `oneios-mg-cache=2`: removed at every boot (the old way, the A/B switch); `=0`: never removed. A tree with no
`oneios-identity` (an older xnuhost): removed at every boot, as before. What proves it on the phone: the second boot
after a change has `cache kept` and no `Could not open .../com.apple.MobileGestalt.plist` line in iOS's log. Not run
on the phone yet. A new Data seed carries no cache (the root tweaks remove it) and no marker.

**The iOS 16.5 identity (fix/a56-ios16-faults, 2026-11-24; the Galaxy A56, OneiOS issue 73).** iOS 16.5's
MobileGestalt (20F66, read in `libMobileGestalt.dylib` of its cache on the build laptop) does not take the product
from the root's `model`: `MGGetProductType` and `MGIsDeviceOfType` copy `IODeviceTree:/product product-id` (a 20-byte
value) and look it up in a table of 363 products (20 bytes, flags, the product type). The tree xnuhost made for
iOS 27 had no `product-id` (it was thought 24A446 did not read it; 24A446 and 24B156 do: below), so on 20F66 the product type was -1:

- bluetoothd (`/usr/sbin/bluetoothd` of 20F66) picks its chip in one function (0x10029aa14) by `getenv("BT_CHIP")`
  (only `ACI BT`) and then dozens of `MGIsDeviceOneOfType` lists of these ids; none matched, it logged "Unknown
  platform", left the chip null, and its caller read `[chip + 0x260]` (`ldr w23, [x0, #0x260]` at 0x100274cf0): `trap
  ... far 0x260 ... pc ...cf0 lr ...cf0` and `Process[N] crashed: bluetoothd` every 10 s, 29 times. Its xnuhost log
  had the lookup: `oneios-iokit: bluetoothd[N] property "product-id" (no plane) of IOPlatformDevice "product" -> not
  found`. The iPhone X's id is in one of the factory's lists (at 0x10029b110, chip 15) and in two other functions' (0x1002dcafc, 0x1002fbe74): with it the factory makes chip 15.
- Settings > General > About had no Model Name. [I] MobileGestalt reads the marketing name from `/product
  product-name` (and `product-description`), but only once it knows the product.
- The Serial Number was N/A: MobileGestalt answers it from `IOPlatformExpertDevice`'s `IOPlatformSerialNumber`, which
  XNU publishes from the root's `serial-number` (`IOPlatformExpert::publishPlatformUUIDAndSerial`). Our tree had
  none, for iOS 27 too.

What xnuhost gives a 20F66 image set now (the runtime alone, no image remake; `runtime/xnuhost/src/config.rs`
`IOS16_PRODUCT_ID`, `IOS16_SERIAL`, the loader's `Machine::product_id` and `serial_number`, docs/booter.md):
`/product product-id` = the iPhone X's (`fd079b298144a7deb4d7c87fef3eb474d8f0e7eb`, from `DeviceTree.d22ap` of the
same restore file, `oneios-tool remotezip get` + `image im4p` + `xnuloader-inspect adt`; entry 36 of the table),
`/product product-description` = `product-name` = "OneiOS guest" (ours), and the root's `serial-number` for the
made-up serial `ONEIOS16A56` (never an Apple serial; the default, and what the A56 shows; the Galaxy A55's host row
sets `ios16-serial=ONEIOS16A55`, so its About shows that; 8 to 20 characters of A-Z and 0-9, the plain text NUL-padded to
32 bytes as ARM XNU's `IOPlatformExpertDevice::configureDefaults` reads it: the Mac layout written before showed
`A56`, section 4c). The root's `model` (iPhone18,2) and `target-type` (V54) stay as they are, so the jetsam
properties and every per-board table follow what they followed before; whether 16.5 wants D22's there too is open.
The tree changes, so `/chosen oneios-identity` changes and MobileGestalt's cache is made again once (hosted 0084).
iOS 27 (any other build) without an identity tree: since 2026-12-06 the iPhone18,2's `product-id`
(`198f22780020de24b092bead6616e6f88085e33c`, `IOS27_PRODUCT_ID`, from 24B156's `DeviceTree.v54ap`) and the same
`product-description`, no `serial-number` (`product-id=auto`; `off` gives the tree before). iOS 27's `MGIsDeviceOfType`
compares it too, and CoreMotion finds its platform (and so its accelerometer and gyroscope) only that way: without it
`No accelerometer; not detecting orientation!` (docs/hardware.md 7i).
**The proof on the A56** (not booted here): xnuhost's `ios16: /product product-id fd079b29... serial-number
ONEIOS16A56`; `oneios-iokit: bluetoothd[N] property "product-id" ... -> found`; no `trap ... far 0x260` and no
`crashed: bluetoothd`; About shows a Model Name and Serial Number `ONEIOS16A56`. What bluetoothd does after the chip
(its BlueTool chip boot, the transport) is docs/hardware.md section 4.

**Layout risks for hosted XNU.** The native guest has separate measurements.
On the S24 Ultra, 24C69 reports `480x1040@3x 120Hz sRGB SDR`. The first
Home icon center moved from about 69 points on 24B156 to 89 points on
24C69. The [native grid correction](../userland/ultra-island/README.md#home-screen-grid)
uses the observed pitch and symmetric margins. Guest preparation preserves
the existing icon arrangement and any manually installed Ultra Island.

Both scales:

- 480x1040 and 720x1560 are not the point size of any iPhone. Apps and SpringBoard that lay out from the
  screen's bounds fill it; code that looks the device up in a table of known sizes (keyboard metrics, the
  status bar and Dynamic Island geometry, SpringBoard's icon grid, wallpaper and Lock Screen layouts keyed by
  the artwork subtype) gets the Pro Max's 2868 entry for a screen that is 40 points wider and 84 taller (at 3),
  or misses.
- Apps built against old SDKs, or without a launch storyboard, run in a compatibility size iOS picks from the
  device classes it knows: letterboxed, at a size [U] for this screen.
- The safe-area insets, corner radius and the island's place are the Pro Max's (from the subtype). The S24
  Ultra has a centred punch-hole camera near the top edge and nearly square corners: the island is drawn around
  where the hole is, roughly; rounded-corner masks cut a little picture off. [I]
- If MobileGestalt's scale and QuartzCore's differ (the fixups not applied at 3, or `--set scale-fixup=0`),
  UIKit lays out for one and the render server draws for the other: a UI that fills a quarter more or less of
  the screen than it should. The first SpringBoard frame at each scale shows which.
- 19 % more pixels than the iPhone frame per frame, and twice the frames: the helper's copy, the CPU-copy
  path of the framebuffer and the GPU's fill rate all scale with it.

Only at 3:

- It depends on the two text fixups, which exist for builds 24A446, 24B156 and 24C69 only. Without
  them QuartzCore runs the display at 2.
- The least risk to layouts: iPhone assets, fonts and metrics are all made for 3; only the point size is new.

Only at 2:

- It is QuartzCore's own answer (no fixup), and the path Droid-VM runs on the iPad.
- No current iPhone is @2x. The OS image of an iPhone18,2 carries @3x phone artwork; @2x lookups fall back to
  other variants or scale them [I]: softer or wrongly sized glyphs and icons are possible, and
  `artwork-scale-factor` 2 with subtype 2868 names a set that does not exist.
- 720 points is wider than any iPhone and nearly an iPad mini's 744. UIKit takes size classes from the idiom
  and the window, so a phone stays compact in portrait [I], but apps that switch layout on width (two columns
  past some width) will; SpringBoard's grid has room for more columns than its phone layouts define ([U] what
  it does with it).
- Touch targets are 4.4 mm; text is 61 % of its size on an iPhone. Dynamic Type or Display Zoom in Settings
  are the guest's own remedies.

Whether 3 is "more correct" than another value: 3 is the only scale an iPhone identity is built for, and
480x1040 is the closest a whole-number scale gets to the Pro Max's 440x956 at this panel's size; a fractional
scale (3.27 would give 440 points) is not something UIKit has. So 3 stays the default.

## Split status bar

Only SpringBoard on a phone configured for a conventional notch and 2× display scale can
load `/usr/libexec/idroid-status-bar.dylib`. When UIKit has no matching fixed layout, the
helper positions the clock and battery on either side of the notch. Native islands, other
scales and explicit `DYLD_INSERT_LIBRARIES` keep their existing layout. The Ultra and
startup helpers take priority. Older kits without this library still use the stock layout.
The profile selection has host coverage. The visual result needs a phone boot.

## S25 FE startup recovery

Build the signed SpringBoard guard with `oneios-tool build ikernel guest --guest-parts boot-guard`.
An updated runtime stages `/usr/local/lib/liboneios-boot-guard.dylib` during native preparation.
Only the first SpringBoard on the Galaxy S25 FE profile with iOS 27.3 loads it. The
[startup check](native-runtime.md#s25-fe-springboard-startup) uses Darwin notifications and a main-queue
callback. It never triggers solely because the display is static.

## Import a saved Wi-Fi network

In the packaged UIKit OneiOS app, tap **Import Saved Wi-Fi (Opt-In)**, approve reading
the saved network names and choose one. For a personal network, enter its password
in the secure field. Confirm **Save** to let iOS add the configuration and try to
join if it is nearby. Check the connection in Settings. A successful save alone
does not prove association or DHCP.

This requires matching switch scripts, xnuhost and the signed companion. The switch
prepares a private host list before takeover. The guest receives names only on request. It handles
UTF-8 SSIDs in the primary Android user's readable Wi-Fi XML stores for open and
WPA personal networks, including hidden networks. Unreadable stores, non-UTF-8
names and unsupported security types are skipped. Android passwords are never
copied to the guest. The app uses the public NetworkExtension hotspot configuration
API. No configuration is applied at startup or when the picker is cancelled.

[Galaxy S23 report #647](https://github.com/akshaynexus/OneiOS/issues/647) reached
the old host's unconditional refusal. Host tests cover request handling, deduplication,
XML escapes, hex names, malformed data and filtering. The app cross-built and signed
on Linux. Network selection, saving and association still need a phone boot.

## VPN consent on the software guest

The signed `vpn-auth` guest helper is inserted into `nehelper` when present.
For device-owner policy preflight, it reports `LAErrorPasscodeNotSet` only when
AppleKeyStore explicitly reports the guest has no passcode and is unlocked
since boot. All other evaluations retain the system implementation. The helper
does not authorize a VPN or satisfy protected authentication requests.

Build it with `oneios-tool build ikernel guest --guest-parts vpn-auth`.
For a stopped iKernel session, stage it with
`oneios-tool phone ikernel update --vpn-auth PATH`, together with the matching
iKernel binary if the installed runtime lacks the insertion rule. VPN consent
and tunnel activation need verification on the guest.
