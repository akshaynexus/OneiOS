# xnuhost invocation and inputs

[Boot guide](booter.md) · [Engine selection](architecture.md#engine-selection) · [Runtime settings](switches.md)

The supervisor invokes `xnuhost` inside the session. Use
[phone commands](../CLAUDE.md#existing-phone-installations) to manage a device.
This reference documents the underlying process arguments, image files and diagnostic switches.
Check the selected profile and staged version before applying a default from a dated example.

Command line (the first line is what the OneOS fork runs, `oneos/interface.md` section 4):

```sh
xnuhost --session-abi 1 --mode takeover --runtime DIR --image DIR --data DIR --session DIR
        [--kernel FILE] [--cpus N] [--ram SIZE|auto] [--boot-args TEXT] [--display shm|drm|none]
        [--width W --height H] [--hz N] [--scale 2|3] [--no-input] [--input-script FILE] [--no-tasks]
        [--hw-backend samsung|treble|auto] [--hw-backend-BRIDGE samsung|treble|auto] [--hw-backend-fallback 0|1]
        [--host-device auto|none|NAME] [--host-props FILE] [--host-root DIR]
        [--config FILE] [--set KEY=VALUE] [-v]
xnuhost --selftest            # on the phone: page size, address bits, PAC keys across fork, memfd, seccomp
```

## Image and configuration

| Input | Default | What |
| --- | --- | --- |
| `--image DIR` | required | the image set (`docs/image-format.md`) |
| `--kernel FILE` | `DIR/kernel.kc`, else `DIR/kernel.macho` | the kernel collection: `MH_FILESET`, or an `MH_EXECUTE` kernel |
| `FILE.trustcache`, `.vroot`, `.gpuaddon`, `.ramdisk`, `.adt` | optional | DarwinBoot's sidecars beside the kernel, same formats and checks. `.gpuaddon` is the boot addon the kernel writes into the Data store: the Metal plug-in (`addons/`) and, since hosted 0090, the capture plug-in (`camera/`); `oneios-tool ios addon` makes it, `phone addon` stages it (the manifest need not list it). Without one, the runtime's `kernel/<build>/gpuaddon` or `kernel/gpuaddon` with its `.cdhashes` (in the 24B156-default release layout: `kernel/gpuaddon` for 24B156 and `kernel/24A446/gpuaddon` for 24A446; older releases used the reverse layout), when its plug-ins' `oneios-target` names the set's build (`addon.rs`; its CDHashes join the trust caches sidecar; issue #86) |
| `DIR/identity.adt` | optional | the device's own decoded device tree: model, target-type, board name and `/product` are taken from it. Without it the root has model iPhone18,2 and target-type V54 (since fix-ios-compressor: iOS names its jetsam properties by it, section 2.2). No script writes one (2026-11-13: `scripts/image/build.sh` does not, and the PC's set `out/image-pc/24A446` has none), so `/product` is only `product-name`, `artwork-scale-factor` and `model`: none of the iPhone's own `/product` (`artwork-display-gamut P3`, `oled-display`, `graphics-featureset-class APPLE10`, `ui-background-quality 100`, ...), which MobileGestalt answers from. Since 2026-11-22 (fix-artwork-traits) the no-identity `/product` also has the artwork and GPU feature-set values CoreUI needs (`artwork-device-idiom` phone, `artwork-device-subtype` 2868, `artwork-display-gamut` sRGB, `artwork-dynamic-displaymode` 0, `graphics-featureset-class` APPLE10 and its fallbacks without APPLE2 and MTL2,2 when xnuhost's `astc=0`, with them at its default `astc=1` since 2026-11-25 (`Machine::astc`, `set_featuresets`; MobileGestalt then answers DeviceSupportsASTC); [userland.md](userland.md) "The artwork answers"). `--set identity=out/kernel-inputs/24B156/devicetree.bin` (the matching build's decoded tree as it is) gives them for one run (`kernel/patches/oneios-hosted/display/README.md`, "What iOS reads about the panel") |
| `DIR/xnuhost.conf`, `DIR/overlay/userland/xnuhost.conf`, `<stage>/config/xnuhost.conf` | optional | `key=value` lines: `boot-args`, `boot-args-add`, `disk`, `disk-rw`, `data-store`, `scale`, `scale-fixup`, `ios16-fixup`, `text-fixup`, `ram`, `ram-percent`, `ram-host-floor`, `host-mem-log`, `ram-giveback`, `ram-ondemand`, `ram-prefault`, `ram-lock`, `ram-session-reserve`, `ram-unlock-below`, `ram-huge`, `ram-gpu-reserve`, `ram-pagetable-percent`, `ram-hold-percent`, `ram-tasks`, `ram-task-cost`, `ram-tasks-awake`, `ram-task-idle-cost`, `task-trim`, `task-trim-idle`, `ram-fit-terms`, the switches of docs/switches.md (`uclamp-rule`, `gpu-down`, `gpu-blob-entries`, `wifi-ring-wait`, `wifi-send-wait`, `wifi-buffers`, `wifi-joined-scan`, `encoder-10bit`, `encoder-warmup`, `decoder`, `decoder-codecs`, `display-post`, `display-present`, `stop-loop`, `takeover-reclaim`, `takeover-swappiness`, `memory-class`, `brightness-hold-off`, `haptic-min-intensity`), `ready-content-wait`, `bridges`, `wifi`, `bluetooth`, `haptics`, `pen`, `encoder` (and the others of this table that say so). Precedence (lowest to highest, 2026-11-29): host table < `DIR/xnuhost.conf` < `DIR/overlay/userland/xnuhost.conf` (roottweak image defaults / legacy fallback) < `<stage>/config/xnuhost.conf` (separate mutable user config outside `image/` and `manifest.json`; on the phone `/data/config/xnuhost.conf`, host `/data/local/tmp/oneios/config/xnuhost.conf`) < `ONEIOS_CONFIG` / CLI (`--config`, `--set`, flags). Unknown keys and malformed lines (missing `=`, empty key, whitespace in key) in session `xnuhost.conf` files log a `config: warning:` line and are skipped instead of refusing to boot; known keys with invalid values still fail fast. Until 2026-11-21 `bridges=`, `wifi=`, `bluetooth=` and `haptics=` here were read and then ignored |
| `boot-args-add=WORDS` (`--set`, or `xnuhost.conf`; 2026-11-22) | none | boot arguments added to the guest's, whichever gave those (`--boot-args`, `xnuhost.conf`'s `boot-args`, or the built-in default), each unless they name it already (`NAME` or `NAME=...`): what `boot-args` says wins, and a profile adds one argument (`oneios-disable-jobs=...`, a debugging switch such as `oneios-ubt=`) without repeating the defaults. A `boot-args=` line that replaced the defaults was the cause of logo-only stalls in the S25 Ultra forks ([s25.md](s25.md)). The command line's `boot-args-add` wins over `xnuhost.conf`'s; a result over 4095 bytes is refused (exit 2; 1023 until 2026-12-08). A kernel without hosted 0130 takes only 1023: xnuhost then drops labels from the end of the last `oneios-disable-jobs-add=` list until the line fits, logs them (`boot-args: this kernel takes 1023 bytes ... these jobs stay on: ...`), and refuses to boot when it still does not fit; a 0130 kernel logs `boot-args: N bytes; the kernel takes 4095 (hosted 0130)`. Ported from `YumikoHayamato/OneiOS` (440abb2). A runtime older than this key refuses it as a bad setting and does not start: stage the runtime before a config that uses it |
| Config checks and repairs | | `oneios-tool conf lint FILE` reports line numbers and separates errors from warnings. A bare `native-cellular` is skipped by the session reader and rejected by strict `--config`. Both suggest `native-cellular=1` or `native-cellular=0`. An empty `native-cellular=` still fails startup. `oneios-tool conf fix FILE native-cellular=1` repairs an unambiguous broken line with that explicit choice, rechecks the whole file and keeps `FILE.bak`. Use `phone conf show\|push\|set\|unset\|clear` for the separate staged config. See [the command reference](../tools/oneios-tool/README.md). Host tests verified both readers and that pasted text on a malformed line without `=` stays out of the warning. This behavior has not been booted. |
| `DIR/os.img`, `systemos.img`, `app.img` | as present | read-only disks, in this order |
| `--data DIR` | none | `data.img`: the Data store, sparse, created on the first start; `unique-chip-id` |
| `DIR/data.seed` | as present | a tar seed is served as the last read-only disk (the guest makes the Data volume and unpacks it); an APFS seed image is copied into a new store |
| `--session DIR` | none | `xnuhost.pid`, `ready`, `return.request`, `display.sock` |

## Display and input

| Input | Default | What |
| --- | --- | --- |
| `display-resolution=auto` in iKernel | profile | The S25 Ultra selects a 1179×2556 logical iOS canvas. Use `native` for its physical panel geometry. S24 Ultra keeps native geometry and Mi A3 keeps its single 720×1560 @2 setting. |
| `--display-format bgrx\|rgba16f` (`display-format=`) | `bgrx` | the frame's pixels (section 2.8): 8-bit sRGB, or half floats that keep wide colour and EDR |
| `--width W --height H`, `--hz N` (or `width=`, `height=`, `hz=` in the image set's `xnuhost.conf`) | the display helper's report of the panel | the guest's display mode (section 2.8); for a PC run or another panel |
| `--set panel-fallback=WxH[@HZ]` (or `panel-fallback=` in `xnuhost.conf`) | 1440x3120@120 | the mode assumed only where the panel cannot be read (no helper report in time, no DRM panel; a bench run): section 2.8 step 4. For a phone whose panel is not the S24 Ultra's: the Galaxy S25, A56 and A55 are 1080x2340@120 (`docs/s25.md`, `docs/a56.md`, `docs/a55.md`). A read panel still wins |
| `--set panel-rotate=auto\|0\|90\|270` (or `panel-rotate=` in `xnuhost.conf`; 2026-12-19, issue 396) | `auto` (the host phone's; `270` on `galaxy-fold5`) | the clockwise turn of iOS's picture on a panel whose KMS mode is wider than tall (`docs/gpu.md`): a sideways foldable inner screen (the Fold5's 2176x1812 panel upright at 1812x2176) gets `270` (90 degrees counter-clockwise); a portrait mode (the cover screen, every slab phone) is never turned. `auto` takes the host phone's row, else no turn. xnuhost gives iOS the turned size (touch, pen and reports follow) and starts `ikernel-gpuhost --scanout-turn N`, which sets Reims' `rvg_android_set_panel_turn` before it creates the device. Fold5 default pending a phone boot |
| `--set touch-rotate=0\|90\|180\|270` (or `touch-rotate=` in `xnuhost.conf`; issue #520) | `0` | clockwise rotation in degrees applied to iKernel iOS touchscreen coordinates before rim-snap (`runtime/xnuhost/src/ikernel_host/touch.rs`) for foldables or panels whose digitizer axes are rotated relative to the iOS display. `0` is a no-op (host-tested only) |
| `--set display-direct=0` (or `display-direct=0` in `xnuhost.conf`) | 1 | 0: xnuhost copies every frame into the memfd, even for a helper that can copy from guest RAM (section 2.8, direct frames) |
| `--set display-post=apart\|serial` (or in `xnuhost.conf`) | apart | serial: the display helper reads no frame until it has posted the last, the one loop before 2026-11-24 (section 2.8, docs/switches.md) |
| `--set display-present=ahb\|window` (or in `xnuhost.conf`) | ahb | ahb: the display helper posts into write-only AHardwareBuffers on a child of its layer (no CPU cache maintenance of the whole buffer at each lock and post; it falls back to the window by itself when they cannot be had); window: it locks and posts the layer's window as before 2026-11-25 (section 2.8, docs/switches.md) |
| `--scale 2\|3` (`--set scale=2`) | the image set's, else 3 | the UI scale: pixels per point |
| `--set corner-radius=N`, `artwork-subtype=N` (also in `xnuhost.conf`) | `0`, `0` | `/product display-corner-radius` in points (0..200; 0 writes nothing; 34 on `galaxy-s25`, 39 on `galaxy-s26`) and `/product artwork-device-subtype` (0..10000; 0 picks 2340 on 1080x2340 panels, else 2868; 2556 on `galaxy-s26`; ported from `NoNameBuilder/OneiOS` `120df342`, `2a021be7`) |

## CPU and memory

| Input | Default | What |
| --- | --- | --- |
| `--cpus` | the host's cores, at most 8 | 1 to 8 |
| `--ram SIZE` or `--ram auto` (`ram=`) | `auto` | the guest's RAM: a multiple of 2 MiB, 256 MiB to 64 GiB. `auto`: the least of `ram-percent` of the host's `MemTotal`, `MemTotal` less `ram-host-floor`, and what fits beside the session's needs (section 2.2, "What fits"), rounded down to 256 MiB (below). A size given by hand that is more than fits is used, with an error line saying so |
| `--set ram-fit=0\|1` | 1 | 1: `ram=auto` takes no more than what fits (2026-11-14); 0: as before (share and floor only) |
| `--set ram-gpu-reserve=SIZE` | 256M | what fits leaves this for KGSL's own memory and the helpers (the GPU's blobs are in the guest's RAM: section 2.2, "The terms of 2026-11-23") |
| `--set ram-tasks=N` | 400 | what fits is sized for this many iOS tasks at once, 0 to 4096 (2026-11-23) |
| `--set ram-task-cost=SIZE` | 4M | the host's memory for one iOS task outside the guest: its page tables and kernel memory (2026-11-23) |
| `--set ram-tasks-awake=N` | 150 | with `task-trim=1`, what fits counts this many of `ram-tasks` at `ram-task-cost` and the rest at `ram-task-idle-cost`, 0 to 4096 (section 2.2, "The trim"; an estimate until a session's `tasks: trim:` lines measure it) |
| `--set ram-task-idle-cost=SIZE` | 1M | the host's memory for one trimmed iOS task (its threads, its stub region, its mm; an estimate) |
| `--set task-trim=0\|1` | 1 | 1: an iOS task with no thread released for `task-trim-idle` seconds has its host mappings dropped, its page tables and VMAs given back (section 2.6, "The trim"); 0: every task keeps them, and what fits counts every task at `ram-task-cost` |
| `--set task-trim-idle=SECONDS` | 30 | the idle time before a task is trimmed, 1 to 86400; 10 s while host MemAvailable is under the headroom (`ram-session-reserve`) |
| `--set ram-fit-terms=tasks\|old` | tasks | old: ram=auto with the terms before 3b8742a (headroom 768 MiB locked, 1 GiB unlocked; page tables 8 %; no task cost; no hold share); a key of those given still wins (docs/switches.md) |
| `--set uclamp-rule=work\|all` \| `--set gpu-down=governor\|bottom` \| `--set gpu-blob-entries=N` | work, governor, 65532 | the switches of docs/switches.md for the vCPU clamps (section 2.6e), the GPU level's way down (docs/gpu.md), the 3D blob size limit; each value other than the default is the behaviour before that change |
| `--set memory-class=off\|auto\|0\|1\|2\|3\|4\|6\|8\|9\|12\|15\|16` (`memory-class=`, also in `xnuhost.conf`) | `off` | opt-in `/product device-perf-memory-class` for CoreUI cache sizing (section 2.1, docs/switches.md); explicit `ONEIOS_MEMORY_CLASS` in the environment still wins |
| `--set ram-hold-percent=N` | 7 | what holding the guest's RAM costs the host beyond its bytes, % of it, 0 to 50 (2026-11-23) |
| `--set ram-pagetable-percent=N` | 0 (8 before 2026-11-23) | page tables as a share of the guest's RAM on top of `ram-task-cost`, 0 to 50 |
| `--set ram-huge=0\|1` | 1 | 1: 2 MiB host pages for xnuhost's window of the RAM where the host allows them (shmem THP by `MADV_HUGEPAGE`; only with the RAM held fixed); section 2.2, "2 MiB pages" |
| `--set ram-heap=0\|1` | 0 (1 on the Galaxy A55's row) | 1: the RAM is dma-bufs of `/dev/dma_heap/system`, 4 MiB each (not a memfd), because the phone's amdgpu calls `dma_buf->ops->get_flags` on an import and a udmabuf has no such op ([a55.md](a55.md), "the sgpu panic and route B"); 4 MiB chunks bound the system heap's mmap walk (one chunk's list per map), and 1024 of them cap the RAM file at 4 GiB. Their pages are allocated at once and never reclaimed, so `ram-prefault`, `ram-lock`, `ram-ondemand`, `ram-giveback` and `ram-huge` are off, and `ram=auto`'s refresh cannot grow them. The 3D renderer imports each chunk once per context, at the guest pages' offsets in it |
| `--set ram-percent=N` | 90 | `ram=auto`'s share of `MemTotal`, 10 to 100 |
| `--set ram-host-floor=SIZE` | 1.5G | what `ram=auto` always leaves the host |
| `--set host-mem-log=SECONDS` | 30 | a `memory: host MemAvailable` line every so often; 0 = only at the start and the stop |

## Memory policy

| Input | Default | What |
| --- | --- | --- |
| `--set ram-meminfo=FILE` | `/proc/meminfo` | where `ram=auto` reads `MemTotal` and `MemAvailable` (tests) |
| `--set ram-giveback=0\|1` | **0** (since fix-ram-locked, 2026-11-15) | 0: the RAM is **held fixed and locked for the session** (section 2.2, "Fixed RAM": prefaulted, `mlock`ed, no free pages given back; the owner's rule: iOS's RAM is never swapped). 1: 0058's way again (faulted in as used, free pages given back, the host may swap it); one setting flips it back |
| `--set ram-ondemand=0\|1` (also in `xnuhost.conf`; takeover-ram, 2026-11-23) | **0** | **Option C, for the owner to choose; against the rule that iOS's RAM is fixed (2026-11-15).** 1: the RAM is not prefaulted; each page is locked as iOS first touches it (`mlock2` `MLOCK_ONFAULT`: the host never swaps a page it holds), iOS's free pages are given back (`ram-giveback=1`'s way, kernel 0058), the valve and the locked headroom stay. With `ram=SIZE` above what fits the top is backed only while iOS uses it; when iOS fills it the valve opens (the host may swap it from there) or the kernel's OOM killer ends xnuhost (section 2.2, "On demand") |
| `--set ram-prefault=0\|1`, `ram-lock=0\|1` | 1, 1 (with `ram-giveback=0`) | prefault the whole memfd on a nice-19 thread, `mlock`ing it as it goes; at the first `mlock` that fails the prefault stops and what is locked stays locked (where it fails at the first step, EPERM or an RLIMIT_MEMLOCK under 16 MiB, nothing is prefaulted); nothing is prefaulted unlocked unless `ram-lock=0`; neither if the RAM is more than fits |
| `--set ram-session-reserve=SIZE` | 1536M where the lock can work (CAP_IPC_LOCK, or no RLIMIT_MEMLOCK), else 1792M (768M and 1G before 2026-11-23) | the headroom: MemAvailable what fits leaves the host at the session's peak, and the level of the pressure line (section 2.2, "What fits"); with the lock never less than `ram-unlock-below` + 256 MiB; the lock is tried only if the RAM is within what fits. **SIZE needs a unit**: this key, `ram-host-floor`, `ram-gpu-reserve` and `ram-unlock-below` take 0 or at least 1 MiB (2026-12-06), so a bare `2048` (bytes) is refused with a warning and the default stays; it had been taken as 2 KiB, raised to 512 MiB, and Boot 15 locked 6656 MiB until the host swapped and xnuhost was killed. Write `2048M` or `2G` |
| `--set ram-view=SIZE\|auto\|off` (also in `xnuhost.conf`) | **off** (until a phone boot proves it) | the memory view (section 2.2, "The memory view"): iOS is told SIZE of DRAM (`auto` = 12 GiB, an iPhone18,2's) over the same locked RAM: `hw.memsize_physical`, an iPhone18,2's per-process limits scaled to SIZE, and room in iOS's compressor for SIZE (`kern.compressor_pool_multiplier`). The RAM itself stays `ram=` (with `ram=auto`, the most that fits locked) |
| `--set ram-unlock-below=SIZE` | 256M | with the RAM locked, the valve: the host's `MemAvailable` under this (read once a second by the main loop, and before each prefault step) unlocks it once for the rest of the session; with the lock at least 128M (0 or less is raised to 128M, with a line) |

## Profiles and bridges

| Input | Default | What |
| --- | --- | --- |
| `--hw-backend samsung\|treble\|auto` (`hw-backend=`, also in `xnuhost.conf`) | `samsung` (or the host phone's entry's, [hardware.md](hardware.md) 7h; none sets one yet) | which form of the phone's hardware every bridge uses: today's Samsung paths, the vendor-neutral Treble interfaces (VINTF/AIDL HALs through servicemanager, evdev by capabilities, multi-SoC thermal/power_supply/backlight/DRM/Wi-Fi discovery by named paths), or `auto` (resolves to `samsung` on matched host-table / Samsung devices and `treble` on unknown non-Samsung Android devices; unset stays `samsung`, leaving S24 Ultra defaults unchanged). One line per bridge says which and why (`hw: battery: backend treble (hw-backend=treble)`). [treble.md](treble.md) and [hardware.md](hardware.md) 7e have the design and audit table |
| `--hw-backend-BRIDGE samsung\|treble\|auto` (`hw-backend-backlight=`, `-battery`, `-thermal`, `-haptics`, `-touch`, `-keys`, `-audio`, `-camera`, `-wifi`, `-bluetooth`, `-display`, `-encoder`) | unset (`hw-backend`'s) | one bridge's backend, over `hw-backend`; an unknown bridge name is refused |
| `--hw-backend-fallback 0\|1` (`hw-backend-fallback=`) | 0 | a treble bridge whose primary interface is missing: 0 the bridge stays off, 1 it falls back (Samsung nodes on Samsung hosts; generic Treble sysfs on non-Samsung hosts for thermal and battery); either way one line says what was missing |
| `--set camera-vm=hide\|show` (`camera-vm=`, also in `xnuhost.conf`; 2026-11-23) | `hide` | `hide`: when the camera helper lists a camera, xnuhost adds `cameracaptured` to the first `owner-hide-vmm=` word of the boot arguments (or makes the word), so the kernel answers `kern.hv_vmm_present` 0 to cameracaptured alone: 24A446's CMCapture drops every back stream in a VM ([hardware.md](hardware.md) 7). One line: `camera: cameracaptured is not told of the VM (owner-hide-vmm gets it\|has it): ...`; an error line when the boot arguments or the kernel's 127 characters for the list have no room. `show`: cameracaptured sees the VM (the back cameras dropped), as before 2026-11-23 |
| `--set camera-model=NAME` (`camera-model=`, also in `xnuhost.conf`; 2026-11-23) | `ONEIOSV54AP` | `/product unique-model` when the camera helper lists a camera (MobileGestalt's `HWModelDescriptionForCamera`; CMCapture's per-model folder is NAME less "AP"). 3-15 letters and digits ending in "AP", else refused. The default `ONEIOSV54AP` is in no table of AVFCapture's AVGestalt, so VirtualAudio starts, and hosted 0088 shows `CMCapture.framework/ONEIOSV54` as a link to the sealed `V54`; `V54AP` (the iPhone's, the name from 2026-11-22) makes VirtualAudio's webcam subport stop all audio, for an A/B boot only ([hardware.md](hardware.md) 7, "The model name stopped all audio"). `OneiOSAP` (the default from 2026-11-23 to 2026-12-10) is in no table either, but `CommCenter`'s `TelephonyUtilParseHardwareModel` needs a letter, digits and a suffix read from the end of the string, and it has no digit: on 24B156 it aborted the native radio ([hardware.md](hardware.md) 7, "The model name and CommCenter"; [cellular.md](cellular.md)). The new default is not A/B booted yet. A change makes MobileGestalt's cache again once (the identity, hosted 0084). One line: `camera: unique-model NAME (camera-model=): ...` |
| `--set haptics-native-impacts=0\|1` (`haptics-native-impacts=`, also in `xnuhost.conf`) | unset | iOS's short taps as the vibrator HAL's own presets (TICK, CLICK, HEAVY_CLICK) instead of 20 ms motor starts, both halves with one setting: 1 asks the haptics bridge for them and adds `oneios_native_impacts=1` after the boot arguments (kept whole); refused (exit 2) without `hw-backend-haptics=treble`, with `hw-backend-fallback=1`, with `haptics=off\|sim` or the bridges off, or when the boot arguments say `oneios_native_impacts=` otherwise. 0: off, whatever the environment says. Unset: `ONEIOS_HAPTIC_NATIVE_IMPACTS=1` in xnuhost's environment decides, as before (the OneOS fork passes none). [hardware.md](hardware.md) 5, "Native impacts". Default off on every phone; host-tested only |
| `--set keystore-tee-alias=ALIAS` (also in `xnuhost.conf`) | `off` | Experimental hosted KeyMint wrapping. Requires `bridges=1`, `vm-backend=xnuhost`, a kernel collection with the hosted KeyMint path and an already-provisioned alias. xnuhost supplies the guest boot argument and requires helper readiness before opening writable Data. Use a disposable test store. See [keystore-tee.md](keystore-tee.md) for build and validation status. |
| `--set identity-serial=S`, `identity-mlb=M`, `identity-imei=N`, `identity-model=P`, `identity-ecid=HEX`, `identity-udid-version=2` (also in `xnuhost.conf`; the session config via `oneios-tool phone identity`; 2026-12-05) | unset (`off`) | the device-identity profile ([userland.md](userland.md) 4c; rules in `runtime/switches/src/identity.rs`): the root's `serial-number` (8-20 A-Z 0-9, NUL-padded to 32 bytes, replaces the iOS 16 one) and `mlb-serial-number` (12-20), `/baseband device-imei` (15 digits, Luhn-checked; the node has nothing else), the root's `model-number` (6-15, starts `M` ends `/A`; MobileGestalt's ModelNumber/RegionInfo, About's "Model Number"), `/chosen unique-chip-id` instead of `DATA/unique-chip-id` (the file stays), `/product udid-version` (MobileGestalt's UDID `00008150-ECID`). Unset: the tree as before. A bad value in the session config is a warning and left out. Line each boot: `identity: profile serial ******XXXX, mlb ..., imei ..., model ..., ecid ..., udid-version ...` (masked to the last four characters) |
| `--host-device auto\|none\|NAME` (also in `xnuhost.conf`) | `auto` | [Host phone detection](hardware.md#7h-the-host-device-host-device-2026-11-21) selects a named row first. An unlisted model and codename select an untested iKernel profile with mandatory hardware Metal. Only incomplete identities use the chipset fallbacks. `none` disables detection and `NAME` forces a known row. The OneOS automatic trial requires `auto`. |
| `--host-props FILE`, `--host-root DIR` (`host-props=`, `host-root=`) | the property area, `/` | a getprop dump read instead of the property area (`[key]: [value]` or `key=value` lines; an unreadable file is refused), and a folder for `/` of the sysfs and proc fallbacks: host tests, or a PC replaying a phone's `adb shell getprop` |

## Session controls

| Input | Default | What |
| --- | --- | --- |
| `--set stop-loop=wait\|poll` | wait | read by the fork's stop loop (poll: no `--prop-wait`); xnuhost checks the word only |
| `--set session-mode=hosted\|takeover` (`session-mode=`, also in `xnuhost.conf`; 2026-11-23, default updated 2026-12-06) | `takeover` on S23/S24/S25/S26 Snapdragon Galaxy flagships and required on automatic profiles, `hosted` elsewhere | `takeover`: the Android takeover (section 2.9d): only with `mode=takeover` and `input=1`, else exit 2. It runs on every phone. The rows with `takeover: true` (`galaxy-s24-ultra`, `galaxy-s25-ultra`, `galaxy-s25`, `galaxy-s25-plus`, `galaxy-s26-ultra`, `galaxy-s26`, `galaxy-s23`) are the tested phones. On any other phone the session logs a `warning: session-mode=takeover is not tested on this phone` line (2026-12-18); it grabs the native touchscreen alone (`touch-exclusive` on unless given), the side keys read and never grabbed. Bench and `--no-input` runs stay `hosted` unless `session-mode=takeover` is explicitly requested. `hosted`: iOS runs beside One UI (explicit `session-mode=hosted` overrides the device default cleanly) |
| `--host-info` | - | prints `host-info: device=NAME takeover=yes\|untested[ clocks-top=oneui] (why)` (`untested` since 2026-12-18; older runtimes print `no`) for this phone and exits (`clocks-top=oneui` when xnuhost.conf or the row sets it: the switch then keeps One UI's CPU caps, 2026-12-08) (section 2.9d); no image needed. The OneOS switch's preflight reads it |
| `--set takeover-stops=default\|none\|NAME,...` (`takeover-stops=`, also in `xnuhost.conf`; 2026-11-23) | `default` | the Android services the OneOS switch stops in `session-mode=takeover` (section 2.9d): each NAME one of `cameraserver`, `mediaextractor`, `mediametrics`, `media.tuner`, `perfmond`, `wificond`, `netd`, `media`, once; anything else is a bad setting (exit 2). xnuhost only checks it and names it in the takeover line; the switch reads it from the image's `xnuhost.conf` and does the stops. Accepted and unused in `hosted` |
| `--set takeover-reclaim=0\|1`, `takeover-swappiness=N\|keep` (also in `xnuhost.conf`; takeover-ram, 2026-11-23) | `1`, `keep` | the OneOS switch's memory steps in `session-mode=takeover`, after its stops and before xnuhost (section 2.9d, "More RAM in the takeover"): `takeover-reclaim=1` drops the caches (`sync`, `drop_caches` 3) and compacts each zram device; `takeover-swappiness=N` (0-200) sets `vm.swappiness` for the session, One UI's value saved first and written back by every return. xnuhost only checks the words (anything else is a bad setting, exit 2) and names a value that is not the default in the takeover line. Accepted and unused in `hosted` |
| `--volume-hold TOKEN DEVICE...` | - | OneOS backup volume-key reader. Seven held samples at 500 ms spacing return 42. One missed sample is tolerated. Other exits retain the shell fallback. Runs outside the guest. |
| `--prop-wait SECONDS NAME=VALUE...` (first argument only) | - | waits until one of Android's properties NAME has VALUE (prints each such NAME, exit 0), or SECONDS (0 to 3600) pass (exit 1); 2 for a bad command line or a build without Android's property area (section 2.9d). The OneOS stop loop's wait; nothing of a session runs |
| `--ro-bind PATH...` (first argument only) | - | remounts existing bind mounts read-only via `mount(2)` (`MS_BIND \| MS_REMOUNT \| MS_RDONLY`) directly (KernelSU BusyBox 1.36 on S25/S26 cannot match single-file bind mounts in `/proc/mounts`; ported from `burugou05-wq/OneiOS` `e85405f1`) |
| `--set usb-log=SECONDS` | 3 | how often the phone's USB gadget is read for its `usb:` line (section 2.9a), which is logged at the start, on every change and at the stop; 0 = off |
| `--set ready-content-wait=SECONDS` | 120 | `session/ready` comes at the guest's first frame of its own that is not all black, or this long after its first frame of its own when all were black; 0 = at its first frame (the rule before 2026-11-15); 0 to 480 (section 2.8, "the ready rule") |

## Graphics and media

| Input | Default | What |
| --- | --- | --- |
| `--set encoder-10bit=main10\|8bit\|nv12` \| `encoder-warmup=0\|1` | main10, 1 | the video encoder's switches (docs/switches.md, docs/hardware.md 7g) |
| `--set decoder=auto\|off` \| `decoder-codecs=h264,hevc,vp9,av1` | auto, all four | the video decoder (2026-11-24): the same device decodes for iOS's paravirtualized VideoToolbox decoder (MediaCodec in the helper; the stand-in on a PC boot); needs `encoder=auto` or `sim` (docs/switches.md, docs/hardware.md 7g "The video decoder") |
| `--set decoder-av1-seq=0\|1` | 1 on `galaxy-s25-ultra`, 0 elsewhere | When both the container and the stream supply AV1 sequence headers, keep the stream's header for MediaCodec and for reuse after a drain. Set `0` to pass both through. |
| `--set gpu-level=deadline\|hold\|governor` (`gpu-level=`) | `deadline` | the GPU's level (`docs/gpu.md` 2.2b): smooth 3-tier `Governor <-> Interactive Mid (~63% clock via KGSL min_pwrlevel + L3 boost, uclamp 384, touch-down pre-boost + 500 ms hysteresis + touch_wake) <-> Top (PWR_MAX, uclamp 640)` only on sustained Mid budget miss (falls back to 2-tier when `min_pwrlevel` is unavailable); `hold`: every render-server frame at the top to 150 ms after it; `governor`: KGSL's governor alone. Passed to the renderer as `ONEIOS_GPU_LEVEL` |
| `--set gpu-priority=0\|1` (`gpu-priority=`) | 1 | 1: each GPU context's KGSL priority from its owner's class (render server and front 4, default and background 8), background contexts at KGSL's lowest level at a still screen while no other context has GPU work queued (`docs/gpu.md` 2.2b); 0: the guest's queue priority, as upstream, and no lowest level (`ONEIOS_GPU_PRIORITY=off`) |
| `--set boot-args-add=oneios-pool-cut=0` (guest boot argument, 2026-11-23) | on | 0: the Metal plug-in's runtime keeps every command buffer a spare command pool made, as before; on: a pool holding more than 8 command buffers past its last 10 s of use is released at its give-back (`docs/gpu.md`, "The command pools held the render server's small blobs"). Read by the plug-in from `kern.bootargs` at its load (`METAL2VULKAN_POOL_USE_WINDOW_S=0`); needs the add-on of 2026-11-23 or later |
| `--set boot-args-add=oneios-idle-spares=0` \| `oneios-bo-cache-idle=0` (guest boot arguments, 2026-11-23) | on, on | idle-spares=0: the Metal plug-in's runtime ages its parked images and buffers and its spare dedicated image blocks only as another is parked, taken or returned, as before (`METAL2VULKAN_IDLE_SPARES=0`); on: its 2 s idle trim frees those past their 1 s and 10 s. bo-cache-idle=0: no idle trim of Turnip's BO cache; on: every 60 s the BOs cached 30 s unasked go back (`docs/gpu.md`, "The idle memory"). Both read by the plug-in from `kern.bootargs` at its load; need the add-on of 2026-11-23 23:00 or later |
| `--set gpu-anim-hold-ms=MILLISECONDS` (`gpu-anim-hold-ms=`, also in `xnuhost.conf`; also `ONEIOS_GPU_ANIM_HOLD_MS`; 2026-12-03) | `0` (off) | opt-in animation-window GPU residency floor (`0..=10000`; `docs/gpu.md`, `gpu3d_kgsl/policy.rs`): holds `Level::Top` and the 120 Hz `8333 us` budget across touch gestures and foreground app launches (`Class::Front`) so launch-fault stalls (`interval_us > 35 ms`) past the 500 ms touch hold do not relax the budget to `16667 us` and step `Top -> Mid -> Governor` mid-animation (`addon24446`: `up +87/down +85`, `over budget +257`). `1500` ms is the starting point for an A/B; the startup `gpu: level:` line adds `anim hold N ms (gpu-anim-hold-ms)` when set |
| `--gpu auto\|3d\|2d` (`gpu=`, also in `xnuhost.conf` since 2026-11-21) | `auto` (also the A56's entry since 2026-11-24; the A55 profile defaults to `2d`) | the GPU ([gpu.md](gpu.md) 2): `auto` 3D when KGSL opens; on a host without `/dev/kgsl-3d0` but with an amdgpu render node (the Galaxy A56), the amdgpu renderer when the kernel's gpuaddon carries the `OneiOSRadeonMetal` plug-in for the image set's build and its self-test passes at the start, `oneios-gpu-amd=1` then added to the boot arguments ([a56-gpu.md](a56-gpu.md) 2; `gpu: 3D on amdgpu (NODE): ...`, else `gpu: 2D only: WHY`); when the same gpuaddon also carries `OneiOSRadeonGL.bundle` (the A56's OpenGL ES, [a56-gpu.md](a56-gpu.md) 4a; since 2026-11-25), `oneios-gpu-amd-gl=1` too (`gpu: OpenGL ES: the gpuaddon's OneiOSRadeonGL (...)`, else `gpu: OpenGL ES: WHY: Metal alone, CPU composition`; a conf's `oneios-gpu-amd-gl=0` is kept); `3d` that renderer (or KGSL's) or do not start (`gpu: no 3D: WHY`), `2d` the scanout only and no GPU pool. Before 2026-11-21 an image set's `gpu=` was read and dropped |
| `--set gpu-node=PATH` (`gpu-node=`, also in `xnuhost.conf`; 2026-11-24) | `/dev/dri/renderD128` | the amdgpu render node the amdgpu renderer and its self-test open ([a56-gpu.md](a56-gpu.md) 2); taken only when its DRM driver says `amdgpu` (or `sgpu`, a guess). The command line's wins over the image set's |

## Connectivity and feedback

| Input | Default | What |
| --- | --- | --- |
| `--set native-cellular-apn=APN` | unset | Fallback for an eligible native modem session with no attach APN. The switch catalog and xnuhost enforce the same limit of 100 bytes total and 63 bytes per dot-separated ASCII label. Internal hyphens are allowed. |
| `--set wifi-ring-wait=0\|1` \| `wifi-send-wait=0\|1` \| `wifi-buffers=0\|1` \| `wifi-joined-scan=cache\|low\|plain` | 1, 1, 1, cache | the Wi-Fi bridge's switches (docs/switches.md, docs/hardware.md 3) |
| `--set brightness-hold-off=0\|1` (`brightness-hold-off=`, also in `xnuhost.conf`) | `0` | opt-in: hold non-zero brightness writes while iOS's display is off and apply them on wake (docs/switches.md, docs/hardware.md); explicit `ONEIOS_BRIGHTNESS_HOLD_OFF` in the environment still wins |
| `--set haptic-min-intensity=0..1000` (`haptic-min-intensity=`, also in `xnuhost.conf`) | `0` | opt-in: drop vibration requests weaker than N of 1000 (docs/switches.md, docs/hardware.md 5); explicit `ONEIOS_HAPTIC_MIN_INTENSITY` in the environment still wins |
| `--set wifi=auto\|off\|tap\|cell\|sim` | `auto` | `cell` gives iOS a made-up joined open network (`OneiOS uplink`) routed over the tap + `oneios-net.sh` NAT so iOS uses any phone uplink (mobile data included; `NoNameBuilder/OneiOS` `2c7ca0ef`) |
| `--set wifi-cell-if-no-wifi=0\|1` | unset (`ONEIOS_WIFI_CELL_IF_NO_WIFI`, off on the S24 Ultra) | 1: `wifi=auto` becomes `wifi=cell` when the phone had a mobile (`rmnet*`/`ccmni*`) IPv4 address and no `wlan*` one at the start; 0/unset: the Wi-Fi chip, with a `wifi: One UI had no Wi-Fi connection but mobile data on ...` line ([cellular.md](cellular.md) 4) |
| `--set cell-iradio=0\|1` | unset (`ONEIOS_CELL_IRADIO`, off) | 1: in `wifi=cell`, xnuhost is rild's `IRadio*` v2 client on the slot whose SIM is READY in `gsm.sim.state` (`ONEIOS_CELL_SLOT=1\|2` over it) and logs `cell: iradio SIMn: ...`; detached at the stop |

## Thermals and compatibility

| Input | Default | What |
| --- | --- | --- |
| `--set thermal-cap=0\|1` (also in `xnuhost.conf`) | `1` | 1: narrow vCPUs at critical cell temperature (default on `main`, S24 Ultra unchanged); 0: keep every core while still reporting thermal levels to iOS (`NoNameBuilder/OneiOS` `23cb7469`) |
| `--set thermal-cap-dwell-ms=MILLISECONDS` (`thermal-cap-dwell-ms=`, also in `xnuhost.conf`; also `ONEIOS_THERMAL_CAP_DWELL_MS`; 2026-12-03, `GIVEN_KEYS` merge fixed 2026-12-06) | `0` (off) | once the thermal step stands, a lower one applies only after this long (0 to 600000; a raise applies at once; runtime/bridges/thermal `dwell_cap`); the levels iOS sees are unchanged. Stops the S24 Ultra's ride of its 48-50 C case threshold under a load that does not end: the step in at 50.0 C, out under 48.0 C, the workload crowded back in 30-60 s (2026-12-03 sessions: 15 in, 12 out, periods of 60-90 s, each toggle re-placing every vCPU). 120000-180000 (4-6 polls) is the starting point for an A/B; the open line says `the cap's dwell N ms` when set |
| `thermal-cap-uclamp-max=N` in `xnuhost.conf` or with `--set` (environment fallback: `ONEIOS_THERMAL_CAP_UCLAMP_MAX`) | unset (0: the cores step) | 1..1023: the thermal step keeps every vCPU on its cores and sets uclamp.max N (and atomically clamps uclamp.min <= N across `thermal_step`, `cpu::own_uclamp`/`own_uclamp_active`, and `task.rs` release/ui-hold, keeping idle vCPUs at 0 and avoiding `EINVAL` thrash; `xh_core::thread::spawn` also detaches inherited vCPU single-core pin and `uclamp.min` on lazily spawned host helper threads such as `xh-blk-flush`, `encoder-link`, `xh-binder-loop`, and `xh-bt-caller`) on the vCPU threads and the iOS threads instead of narrowing them to `0x63` (section 2.5a: the cores step all but stopped iOS for each 30 s step on 2026-12-05). Booted on S24 Ultra (boot11–13 at 448; kept UI responsive during `sleeping` 50 C) |
| `--set non-pac-emu=auto\|0\|1` (`non-pac-emu=`, also in `xnuhost.conf`) | `auto` | ARMv8.0 software `SIGILL` emulation (`runtime/xnuhost/src/arm64_emu.rs`) for ARMv8.3 PAC (software-no-PAC mode), ARMv8.1 LSE atomics (`CAS`/`CASP`/`SWP`/`LDADD`..`LDUMIN`), ARMv8.3 RCpc `LDAPR`, scalar FP16 + `FJCVTZS` in the task stub (`stub/src/fp16.rs`), and A13-class ISA fallbacks (`arm64_emu_a13.rs`: `FCMA`, `FHM`, `DotProd`, `RDM`, `SHA3`, `AdvSIMD FP16`, `RCpc2`, `DIT`/`SB`) in kernel (`sysreg.rs`) and user (`task.rs`) traps. `auto`: active only when the host lacks hardware PAC (`XH_FEATURE_PAC == 0`, e.g. SM6125; inactive with zero overhead on Galaxy S24 Ultra). `1`: force software emulation and allow `arm64e` kernels on non-PAC hosts (otherwise unlowered `arm64e` kernels are refused on non-PAC hosts). `0`: disabled even on non-PAC hosts. Logs `non-pac-emu: on (...)` at boot when active and periodic/stop `non-pac-emu:` trap counts when any trap was emulated. The 60 s line also carries `+N stub-fast (+P pac, +L lse, +R rcpc, +F fp16; sample pc .. insn ..; by last pc +A fips, +B dsc, +C exec header, +D other)`, the traps the task stub's `SIGILL` handler answered itself (banked from exited threads too; the sample is the `pc`/word of the thread with the most traps that minute; `by last pc` splits the live threads' traps of the minute by where each thread last trapped: libcorecrypto's FIPS `__TEXT`, the shared cache, a standalone image's exec-hashed header range, anything else, `arm64_emu::stub_pc_region`), and `+D dsc-header pages lowered`, the dyld shared-cache dylib page 0s (`MH_DYLIB` + `MH_DYLIB_IN_CACHE`) whose code past `32 + sizeofcmds` was lowered while the header and load commands stay byte for byte (`insn::dsc_dylib_header_end_word`; table edits below that word refuse the whole page). Standalone Mach-O header pages and FIPS dylibs are still kept (2026-12-01, host-tested only: [laurel-sprout.md](laurel-sprout.md) 7). A standalone image keeps Apple's words only in the bytes exec hashes again, `round_page(32 + sizeofcmds)` in 4 KiB kernel pages (`insn::macho_signed_header_bytes`); until 2026-12-01 it was rounded to 16 KiB and pages 1..3 of most executables' `__text` trapped (laurel-sprout.md 7, host-tested only) |
| `--set a64-table=PATH` (`a64-table=`, also in `xnuhost.conf`) | `""` (auto-discover) | Precomputed `A64T` v1 runtime page-patch sidecar (`oneios-tool a64 lower --runtime-table FILE`, loaded read-only via `mmap` in `arm64_emu_table.rs`): lowers userland LSE/FP16/bucket-race sites and populates zero-slack trampoline pages in RAM at `user_text_fixup`/`on_user_task_map` without modifying sealed APFS images or weakening AMFI. When empty and `non-pac-emu` is active, auto-discovers `<stage>/config/a64-patch-table.bin` then `<image>/a64-patch-table.bin`. Ignored when `non-pac-emu` is inactive |

## Hosted memory measurements

In a session One UI's apps and system_server are gone, but the host still needs memory beside the guest: the guest gets
`min(ram-percent% of MemTotal, MemTotal - ram-host-floor, what fits)`, rounded down to 256 MiB, where what fits
(2026-11-14, section 2.2) is what MemAvailable at the start holds beside the session's needs outside the guest. On the
phone (MemTotal 11,084 MiB) the first two gave 9,472 MiB, and Linux swapped 2,126 MiB of it out (section 2.2, "What
fits"). A host where that leaves the guest less than 1 GiB is refused (exit 2, "give --ram SIZE"); a host
with no `/proc/meminfo` gets the old 4 GiB. By default (since fix-ram-locked, 2026-11-15) the RAM is held fixed and
locked for the session (section 2.2, "Fixed RAM"); with `ram-giveback=1` it is a memfd that is never populated or
locked: the host gives it pages only as the guest touches them (`ram_discard` gives them back). The log says what was
chosen, and then what the host has left:

```text
memory: ram=auto: host MemTotal M MiB, MemAvailable A MiB; the guest gets G MiB: the least of 90% (.. MiB), MemTotal less the host's floor of 1536 MiB (.. MiB) and what fits beside the session's needs: F MiB (MemAvailable A MiB less 1024 MiB headroom, 256 MiB for the GPU and 8% of the guest for page tables), in 256 MiB steps (what fits decides)
memory: host MemAvailable A MiB of M MiB; the guest's RAM holds H of G MiB; given back N MiB of free pages in C calls (F failed, T ms)
memory: the guest's RAM: R MiB in the host's RAM, W MiB swapped out by the host; host swap S of Z MiB used, page tables P MiB
                                                                                     every host-mem-log seconds, and at the stop
```

The second line (2026-11-13): `R` is the memfd's pages in the host's RAM (`mincore` over xnuhost's mapping,
`discard::ram_resident` in `src/discard.rs`, 64 MiB per call; since fix-ram-locked only over the part that is not locked: the
locked part is resident while the process's `VmLck` covers it, so with the whole RAM locked there is no `mincore` at
all), `W` = `H` - `R`: pages the guest touched that Linux swapped
out (zram on the phone; `st_blocks` counts them as held). A guest page that is swapped out costs a fault and a
decompression in whichever vCPU or task touches it next. `S`, `Z` and `P` are `/proc/meminfo`'s SwapTotal - SwapFree,
SwapTotal and PageTables (every iOS task is a Linux process with its own page tables over the memfd). First seen on the
PC (2026-11-13, 4 GiB guest, the box under other agents' load): `2989 MiB in the host's RAM, 1058 MiB swapped out by the
host; host swap 3670 of 15871 MiB used, page tables 332 MiB`.

`H` is the memfd's resident pages (what the guest has touched and not given back); `N` what the kernel gave back
with `ram_discard` since the start (section 2.2, "Free pages back to the host"), in `C` host calls that took `T` ms. xnuhost never changes its own
OOM score (the way back to One UI, section 2.9): if the host runs out and its low-memory killer ends xnuhost, the
watcher returns to One UI, the safe failure. The GPU's host allocations (KGSL, the renderer) come out of the floor
too: if `host MemAvailable` runs low in a session, lower `ram-percent` or raise `ram-host-floor` in the image set's
`xnuhost.conf` (no new runtime needed).

## Session logs

Log: standard error (the switch appends it to `session/xnuhost.log`). Lines `xnuhost I/E/D` are the host's,
`guest` lines are the kernel's console, `xnuhost !!` lines come from signal context.

**How xnuhost ended, always in the log (2026-11-23).** On the phone at 19:06 that day xnuhost ended with no line at
all: no `stopping:`, no panic, no `xnuhost !!` (`out/session-logs/2026-11-23-mac-s1904/`). Two lasting lines now
say how it ended, whatever it was:
- **xnuhost's last words (the runtime after v0.1.19, `cpu.rs` `last_words`, `xh_core::log::fatal_line`).** A signal whose
  default action ends the process and that xnuhost takes nowhere else (SIGABRT: bionic's abort, Rust's
  `panic=abort`, the allocator; SIGSYS; SIGUSR1, SIGUSR2, SIGALRM, SIGVTALRM, SIGPROF, SIGXCPU, SIGXFSZ, SIGSTKFLT,
  SIGIO, SIGPWR; each only where it still has its default action) goes through the vCPU signal entry (the host's
  TPIDR_EL0 and x18 first) to a handler that writes, async-signal-safe (fixed buffers, `write(2)`, no lock):
  `xnuhost !! fatal signal 6 (SIGABRT) on thread 'NAME' (tid T): code C, sent by pid P uid U` (si_code <= 0: a
  process sent it; for abort() that is xnuhost's own pid) or `..., address 0x...` (one the kernel raised), then
  `xnuhost !!   pc, sp`, `  x30, esr`, and xnuhost's own frame records (`  host frame: fp, lr`, 16 at most; on a vCPU
  in kernel code `  in the kernel: cpu, pc` instead). The faults on a host thread or in a host call (`fault on a host
  thread: signal, address`, `fault inside a host call: ...`) write the same `fatal signal` line and frames after
  their own three. Then xnuhost dies of the signal itself (its default action, the signal unblocked, raised on that
  thread): the inner shell below sees the signal, not an exit code (the faults ended with `_exit(5)` before, because
  the raise stayed blocked in the handler). SIGKILL cannot be caught: for it there is only the line below.
- **The inner shell's record (the OneOS app after 0.5.80; `oneos/interface.md` 4).** The switch's inner shell waits for
  xnuhost and writes `oneios inner: DATE TIME xnuhost PID ended: exit N` or `... ended: killed by signal 9 (SIGKILL)`
  as the log's last line, and `session/xnuhost.exit`. The watcher copies the record into `return.log` with what the
  host saw right after (the OOM killer's and lmkd's lines that name xnuhost or ikernel-gpuhost,
  xnuhost's own logcat lines, the memory
  pressure, the session cgroup's `memory.events`), lines `watcher: after xnuhost's end: ...`. `oneios-tool log
  summary` prints the record as its row `how xnuhost ended`, and its `the end` row is the head line of the last
  `xnuhost !!` group (the `fatal signal` line), not its last indented line.

## Shutdown and exit codes

Stop: `SIGTERM`, `SIGINT` or `SIGHUP`: tasks are killed, the Data store is synced, exit 0.

The return (graceful shutdown): a stop signal is how the fork returns to One UI (its `oneios_return.sh` sends
`SIGTERM`, then `SIGKILL` after 20 s). With `return-graceful-ms` > 0 (**default 0 = the immediate kill as before**, because the guest
half is not yet tested end to end; set it to e.g. 10000 to turn the wait on) and iOS up (a first frame has been
shown), the first stop signal **asks iOS to shut itself down** first, so
it saves what a clean power-off saves (SpringBoard's teardown persists its boot overlay for the next boot; without
this, every session ends as a crash from iOS's view, and a boot on a charger plays the "plugged in" chime — see
[hardware.md](hardware.md) 7c). xnuhost sends the ask on the bridge (`OB_CTL_SHUTDOWN`, the guest's bridge driver
hands it to `oneios_power_request()`), keeps the vCPUs running, and waits up to `return-graceful-ms` (an absolute
deadline). The wait ends at once on any of: iOS halting itself (its PSCI SYSTEM_OFF / halt — a restart in the window
is taken as the return, not a re-exec), the deadline, a **second** return signal (the chord pressed again, which the
fork turns into another `SIGTERM`), or a panic (it sets the stop directly). Then the stop runs exactly as before.
The way back never depends on the guest acting: the deadline is ours and the fork's `SIGKILL` is the backstop under
everything; a guest with no shutdown helper (or any image before this) simply reaches the deadline and is killed.
Log: `return: graceful shutdown asked; iOS has up to N ms`, then `return: iOS shut down in N ms` or
`return: graceful shutdown timed out after N ms; stopping`. State machine: `runtime/xnuhost/src/ret.rs`
(unit-tested). Since 2026-11-24 (hosted 0106, from the other A56 fork) the kernel's `oneios_power_request()` sends logd
`SIGTERM` (line `oneios-power: return asked: SIGTERM to logd (N process(es))`), so iOS's unified log reaches the Data
store before the kill; iOS does not halt, so the wait runs to its deadline. Only the galaxy-a56 host row turns the
window on (`return-graceful-ms=4000`, [hardware.md](hardware.md) 7h); the S24 Ultra's default stays 0. **The rest of the guest half is the Mac's to build:** a guest helper that `oneios_power_request()` reaches which
runs iOS's clean power-off (a halt, so xnuhost exits and the return completes, not a reboot). The host half above
works and is tested without it; the end-to-end (iOS saving its overlay) is not yet verified. The kernel's own
shutdown path does nothing to the host: a guest halt or PSCI SYSTEM_OFF/RESET only sets `xh_stop` (no `reboot(2)`,
nothing under `/sys/power`; section 2.9), which the return completes.

| Exit code | Meaning |
| --- | --- |
| 0 | the guest shut down (halt, PSCI SYSTEM_OFF), a stop signal, or a return asked from inside (then `session/return.request` exists) |
| 2 | bad arguments or a failed setup (no kernel, bad image, no memory) |
| 3 | the guest asked for a restart (PSCI SYSTEM_RESET, `XH_HALT_RESTART`) and xnuhost could not start it again: it restarts in place (`exec` of itself, same pid; `XNUHOST_RUNNER` names an emulator in front on a PC) and gives up after 8 restarts in a row with no `ready` |
| 4 | kernel panic, or a kernel fault the kernel did not take |
| 5 | a fault in xnuhost's own code (it re-raises the signal) |
