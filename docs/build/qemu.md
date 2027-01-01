# Optional QEMU boot tests

[Build guide](../building.md)

Run these only on explicit request. The default validation path uses [host checks](runtime.md#4-the-runtime-xnuhost-helpers-phone-tools) and an authorized phone when required.

## 5. Booting on the PC (qemu-aarch64)

The Android binary runs on the PC under qemu's user-mode emulator; its system calls go to the PC's Linux kernel.
The iOS boots recorded in this section were of the C xnuhost; the Rust xnuhost has booted the test kernel under qemu
(section 4, `check-arm64.sh`), and no iOS boot of it, on the PC or the phone, is recorded yet.

```sh
mkdir -p out/run/data out/run/session
timeout -s TERM -k 5 3600 qemu-aarch64 -cpu cortex-a710 STAGE/bin/xnuhost --mode bench \
  --image out/image/24A446 --kernel out/kernel/24A446/kernel.kc \
  --data out/run/data --session out/run/session --cpus 8 --ram 4G --display none --no-input \
  --set clusters=EEPPPPPP \
  --boot-args "debug=0x14e serial=3 -v kt_fixed_zones=120 -no_slto_panic ml-timeout-lock-panic-scale=40 tlto_us=0 \
armcpu-self-ipi=1 armcpu-spi-ipi=1 use_contiguous_hint=0 interrupt-masked-debug-mode=0 \
sched_preemption_disable_debug_mode=0 wdt=-1 sheng-smp=1 oneios-data-wait=3000" 2>&1 | tee out/run/boot.log
```

- `-cpu cortex-a710`, never qemu's default `max`: its 512-byte `DC ZVA` breaks XNU's `bzero`.
- `--ram 4G`: without it xnuhost takes `ram=auto` (90% of the PC's MemTotal or all but 1.5 GiB: 13.75 GiB
  of this 15 GiB box, which leaves too little for qemu and the build). It boots (2026-11-12: 14,080 MiB, to SpringBoard
  in 420 s). Before hosted 0058 the memfd filled with pages XNU had freed (12 GiB held after 16.5 min with 9 GiB free
  in XNU; the PC's MemAvailable fell under 1 GiB); with 0058 it holds about what XNU uses (5 GiB at 16.5 min).
  `--ram 9728M` is the phone's size ([booter.md](../booter.md) 1).
- What XNU sees of its memory: `oneios-mem:` lines every 30 s (free, given back to the host, in use, memorystatus
  available); `oneios-free-report=0` turns 0058's free-page reporting off for a comparison
  ([kernel/patches/oneios-hosted/README.md](../../kernel/patches/oneios-hosted/README.md), 0058). Since 0066 a fourth line
  splits the give-back's time (`give-back time T ms: lock waits ..., host calls ...; on a CPU U ms; per MiB ...`);
  `oneios-free-report-run=1 oneios-free-report-batch=64` gives back the way 0058 did, and
  `oneios-free-report-stress=1 oneios-free-report-hysteresis=1` makes a PC boot give back all the time (how 0066 was
  measured). xnuhost's second `memory:` line says how much of the guest's RAM the PC itself swapped out. Since fix-ram-locked (2026-11-15) the RAM is held fixed and locked by default ([booter.md](../booter.md) 2.2, "Fixed RAM": prefaulted on a thread, `mlock`ed, no give-back); on this PC the `mlock` fails at the first step with ENOMEM (RLIMIT_MEMLOCK 8 MiB, not root), so nothing is prefaulted and the RAM is faulted in as iOS uses it, which the log says (`not locked (mlock: Out of memory), so not prefaulted`); free pages are still not given back. `--set ram-giveback=1` is 0058's way (free pages given back, as before 2026-11-15).
- `oneios-data-wait=3000`: under qemu the first boot spends minutes re-deriving the shared cache's 4 KiB code
  hashes (emulated SHA); the committed default (300 s) is for the phone.
- `hosted_mapcheck=1` (boot argument, debugging only): the kernel records every page it maps into and unmaps
  from a task's Linux process and reports, as `hosted check:` lines, a page mapped over another with no
  flush between, a page the VM frees while a task still has it mapped, and (every 1024 returns to user
  mode and at a task's `brk`) a mapping the task's page table no longer allows. Costs memory and time.
- `guest` lines in the log are the kernel's console. `kill -QUIT <xnuhost pid>` (the pid in `SESSION/xnuhost.pid`,
  not `pkill`: the task factory has the same command line and dies of the signal) logs every vCPU and every iOS
  thread, with the thread's return addresses up its frame pointers where the host can read the task's memory (on
  the phone; under qemu-user it cannot, and only pc and lr are shown). Seen on the Linux PC on 2026-11-13 (qemu-aarch64
  11.1.3, a boot 30 minutes in, the pid from `xnuhost.pid`): `qemu: uncaught target signal 3 (Quit) - core dumped` and the
  boot ended, so there it costs the boot (cause not looked into; another such boot left a 470 MB `qemu_xnuhost_*.core` in the working directory, exit 131); `oneios-ubt=` is the safe way. `qemu-aarch64 -g PORT` plus gdb (`set architecture aarch64`, `target remote :PORT`) debugs the kernel.
- A user process that dies: the kernel logs its registers and a backtrace (`sheng-exc`, `sheng-ubt` lines) for the
  processes named in the boot argument `sheng-exc-name=SpringBoard,backboardd,...` (default: backboardd, chronod,
  liveactivitiesd; launchd always). `oneios-tool sym ADDR...` names those addresses in the image set's dyld
  shared cache (it finds the slide from a whole backtrace; `ONEIOS_DSC_DIR` or `--dsc` names the cache folder, and
  after the first call the index in `out/dsc-index` is enough: section 10, `tools/oneios-tool/README.md` "sym").
- Wi-Fi on the PC: add `--set wifi=sim`: a made-up radio with two networks for the guest's Wi-Fi driver and wifid
  (`ONEIOS WIFI:` lines; [hardware.md](../hardware.md) section 3). Not possible in the Mac's container: its Linux has no
  pointer authentication (`xnuhost E an arm64e kernel needs pointer authentication ...; this host has none`). The limit
  is the container's only: on the Linux PC qemu-aarch64's `-cpu cortex-a710` has it (`host: ... PAC yes`), and
  `wifi=sim` boots there (2026-11-13: en0 named, enabled by configd, wifid's attach; [hardware.md](../hardware.md) 3, "en0
  late"). On that 4-CPU PC under other agents' load configd reached the naming 13-26 minutes into the boot, so give
  such a boot `timeout` 4000 s or more; iOS's own log can be read from the running boot's `data.img`
  (`oneios-tool ioslog show ... --proc configd`), not always after a `timeout` kill.
- Bluetooth on the PC: add `--set bluetooth=sim`: a stand-in controller (`runtime/bridges/bt/hci_sim.rs`) behind the
  bridge channel, with the bridges off; `/bluetooth` gets transport-encoding 1 as with the phone's HAL. xnuhost logs
  `bluetooth: on: a stand-in controller (bluetooth=sim)`, then `bluetooth: sim: the stand-in controller is on` when
  bluetoothd connects, and with `-v` each command (`bluetooth: sim: command 0x0c03, ...`). The guest's lines start
  with `ONEIOS BT:`; the IOKit lookups of bluetoothd and BlueTool are `oneios-iokit:` lines (hosted 0062, on by default
  for those two; `oneios-iokit=NAME,...` for others). bluetoothd's own lines are in iOS's log after the run:
  `oneios-tool ioslog show out/run/data/data.img --proc bluetoothd` (section 10). A first boot on the 4-CPU PC
  reached bluetoothd about 30 minutes in (2026-11-13).
- Haptics on the PC: add `--set haptics=sim`: a stand-in actuator behind the bridge channel (the PC has no
  vibrator), with the bridges off. The guest then publishes the Actuator audio device and `/product/haptics`
  (`ONEIOS HAPTIC: on: host actuator ...`, `DroidVMAudio: published ... Actuator=1`), and logs who opens it
  (`ONEIOS HAPTIC: Actuator: user client N opened by audiomxd`) and `ONEIOS HAPTIC: counters: ...` every 30 s while
  a figure moves; xnuhost logs what came over the bridge (`haptics: effect N played on the stand-in actuator`,
  `haptics: counters: ...`). VirtualAudio's own lines: `oneios-tool ioslog show out/run/data/data.img --proc
  audiomxd` (`actuator port`, `Actuator`). [hardware.md](../hardware.md) section 5, "Haptics do nothing".
- The video encoder on the PC: add `--set encoder=auto`. With the bridges off (`--mode bench`) xnuhost runs the
  stand-in encoder itself (the PC has no MediaCodec and cannot run the Android helper): `encoder: on: stand-in
  backend, media pool 48 MiB at 0x... (4 sessions)`, `decoder: on: stand-in backend, H.264, HEVC, VP9, AV1 (decoder-codecs=)` (the stand-in decoder: no decoding, a picture per frame; 2026-11-24) and `encoder: the stand-in encoder (encoder=auto with the
  bridges off: no phone): ...`. The guest then says `ONEIOS CODEC: 1 virtio-media device(s), 1 up; VideoToolbox
  paravirtualization registered (stage 2)`, 3 s later `ONEIOS CODEC: device 0: oneios-encoder caps 0x4004000 out:
  NV12 cap: HEVC H264`, and `ONEIOS CODEC: counters: ...` every 30 s while a process uses the service
  (`kernel/patches/oneios-hosted/codec/README.md`). Without `encoder=auto` (or with a kernel that has no codec
  archive) nothing changes: `ONEIOS CODEC: 0 virtio-media device(s), 0 up; VideoToolbox paravirtualization not
  published (stage 1)`. [hardware.md](../hardware.md) section 7g.
- Touch and keys on the PC: add `--input-script runtime/xnuhost/tools/input-demo.script` (keep `--no-input`: the
  evdev reader would open the PC's own devices). The script gives xnuhost's input device a panel's axes and, once
  the guest's driver runs it, repeats a tap, a swipe up from the bottom edge and the three side keys
  ([booter.md](../booter.md) 2.8). The kernel's `oneios-hid:` lines say what attached and what arrived
  ([the HID archive's README](../../kernel/patches/oneios-hosted/hid/README.md)). The script also has a pen (a hover, two
  strokes, the side button), left out unless `--set pen=auto` is added: then the guest gets the pen device
  `/arm-io/input-1` and `oneios-pen=1`, and the `pen:` and `oneios-hid: pen:` lines follow it ([hardware.md](../hardware.md) 7f).
- Typing on the PC: `--input-script runtime/xnuhost/tools/keyboard-typing.script` waits 7 minutes for SpringBoard,
  then unlocks, opens Spotlight's search field (a swipe down on the Home Screen raises the keyboard) and taps 40 keys
  0.5 s apart, every 80 s or so. With `--set haptics=sim` each key is a Core Haptics transient: count
  `Initial XPC call to server timed out` in iOS's log, the `haptics: effect N played` lines and Preferences', Spotlight's
  or SpringBoard's `oneios-cpu:` ([hardware.md](../hardware.md) 5, "Core Haptics' server gave up"). Since 2026-11-15 a PC
  boot has `oneios-cpu:` lines (the GPU report thread runs without a Metal accelerator too).
  An app load for memory checks: `--input-script runtime/xnuhost/tools/input-apps.script` (after 18 min, a tap on each
  place of the Home Screen's first page and the dock, 40 s for the app, then Home; again and again), the same load for a
  before and an after run ([booter.md](../booter.md) 2.2, "iOS's own compressor and the memory view"). On a loaded PC give
  the first wait more (a copy with `wait 2400000`).
- What user space did, after the run has stopped: the Data volume is in `--data`'s `data.img` and launchd keeps
  its own log on it (every job spawned or refused, every exit with its reason).
  `apfs-fuse -o ro,vol=2 out/run/data/data.img MNT`, then `MNT/root/log/com.apple.xpc.launchd/launchd.log`, and
  `oneios-tool image tweaks boot-check --data MNT/root` says whether launchd applied the daemon policy
  ([userland.md](../userland.md) section 10); `fusermount3 -u MNT` before the next run.
- The display: the guest's framebuffer driver starts about ten seconds in (`oneios-display:` lines in the log: stage
  10 is a started framebuffer; then who opened it, the first swaps and frames). To see the picture, boot with
  `--display shm` instead of `none` and run, beside it,
  `oneios-tool kernel display-capture --session out/run/session --out out/run/frame` (Linux): it prints a
  line when the picture changed and writes `out/run/frame-NNN.png`. `out/run/session/ready` appears at the first
  frame of the guest's own that is not all black (never a frame of the boot console; with every frame black, `ready-content-wait` seconds, 120, after the first: [booter.md](../booter.md) 2.8, "the ready rule"); the log's `display: the guest's first frame of its own: all black` line is where the rule before 2026-11-15 was ready. Boot argument `oneios-display=0` leaves the display out. The frame is
  1440x3120 at 120 Hz and @3x unless told otherwise: `--width W --height H`, `--hz N`, `--set scale=2`
  ([booter.md](../booter.md) 2.8; `--set panel-fallback=1080x2340@120` changes only the size assumed where no panel is read,
  for a Galaxy S25 or A56 session); the log's `display: shm, guest frame ...` line and the capture's `hello` say what it is.
  The frame's pixels: `display: the frame's pixels: B,G,R,X 8-bit sRGB, 4 bytes a pixel` (the default);
  `--set display-format=rgba16f` makes them half floats and passes the guest `oneios-display-wide=1`, which
  `display-capture` writes as sRGB, clamped to 0..1 (its `hello` line then says `(half floats)`). What iOS's render server swapped and what the display
  service publishes: the kernel's `oneios-display: the compositor swaps format ...` and `oneios-display: properties:`
  lines (`kernel/patches/oneios-hosted/display/README.md`, "Colour, depth and the panel"). `--set
  identity=out/kernel-inputs/24B156/devicetree.bin` gives the guest the iPhone's own `/product` ([booter.md](../booter.md) 1).
- Metal's kernel side: add `oneios-gpu-metal=1 oneios-adreno-selftest=1` to the boot arguments (the accelerator is
  not published on a host without 3D unless asked). About ten seconds in: `droidvm-gpu: Metal accelerator stage 5
  status 0` and two `oneios-adreno: selftest:` lines (IOKit's match, the plug-in's open and one call;
  [gpu.md](../gpu.md) 5.1). No 3D call can run here: qemu has no KGSL.
- Typing on the PC: `--input-script runtime/xnuhost/tools/input-typing.script` (keep `--no-input`) goes Home after
  18 minutes, opens Search with a swipe down (its keyboard comes up) and taps 100 keys in 70 s, again and again. Who the
  kernel's time goes to while it types: the `oneios-top:` lines every oneios-perf period (hosted `0080`, `oneios-top=N`,
  default 6): per process its CPU (`cpu C%`, which the PC's log otherwise lacks), its traps, faults to vm_fault, fills,
  host unmaps and most used calls, and its vm_protects of the shared region; `oneios-srprot:` lines name the first 24
  shared-region protects with where they came from (`oneios-tool sym`).
- A user process that neither dies nor does its job: boot arguments `oneios-ubt=NAME[,NAME...]`
  (`oneios-ubt-at=SECONDS`, default 420; `oneios-ubt-every=SECONDS` to repeat; `oneios-ubt-count=N` to stop after N
  reports, each headed `oneios-ubt: report K at +S s`, `0061`) make the kernel print where every
  thread of those processes is (`oneios-ubt:` lines: scheduler state, saved pc and lr, the return addresses up the
  frame pointers; `0026`). Give a long line's addresses to `oneios-tool sym` for the slide, then name the rest
  with `--slide`.
- Who opens the GPU, and whether the Metal plug-in's folder was mounted: `oneios-gpu-addon:` and `oneios-gpu-open:` lines,
  always on (`docs/gpu.md` 5.1).
- IOKit calls of a process: `oneios-iouc=NAME[,NAME...]` logs which user client methods those processes call and
  what they return (`oneios-iouc: backboardd[53] IOMobileFramebufferUserClient selector 5 -> 0x0 (call 1)`: the
  first call of each class and selector, each change of status, and calls 16, 64, 256, ...; `0029`).
- File system calls that fail: `oneios-sysfail=NAME[,NAME...]` (`*` for every process) prints each failing call
  that takes a path, with the path and the errno (`oneios-sysfail: installd[99] mkdir(...) -> errno 13`); `ENOENT`
  only with `oneios-sysfail-enoent=1`; `0034`.
- The display backend's counters: `oneios-display-report=SECONDS` prints, every so often, the vsync tick, swaps
  validated, accepted and refused, the backend's kick statistics, the power state the family's swap path tests
  (`display +7180`), the power manager's calls, and the last swaps' timeline (`0030`).
- What the PC cannot show: seccomp (qemu-user has none; a marked trap instruction stands in), real timing, the
  phone's GPU, panel, HALs, SELinux and KernelSU.
