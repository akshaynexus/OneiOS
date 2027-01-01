# Runtime linkage and platform tests

[Build guide](../building.md)

Use this reference for shared-library checks, macOS containers and historical performance results. Only run QEMU boots when explicitly requested.

- [Shared objects: the link rule and the NEEDED check](#shared-objects-the-link-rule-and-the-needed-check)
- [The host tests from a Mac](#the-host-tests-from-a-mac)
- [The test kernel's boots: `runtime/xnuhost/check-arm64.sh`](#the-test-kernels-boots-runtimexnuhostcheck-arm64sh)

## Shared objects: the link rule and the NEEDED check

A shared object links with symbols left undefined; Android's linker refuses it when it is loaded. That reached the
phone on 2026-11-14: `liboneios-display.so` of `1f7dd1f` called `ANativeWindow_getBuffersDataSpace` and
`ANativeWindow_setBuffersDataSpace`, which the NDK has in `libnativewindow.so`, and linked `-landroid -lm` only. The
build passed, `app_process` said `dlopen failed: cannot locate symbol "ANativeWindow_getBuffersDataSpace" referenced
by liboneios-display.so`, and the panel stayed on the OneOS splash (`f7bb1c3` linked `-lnativewindow`). Two things
now stop such a file on the build machine:

1. **The link rule.** Every shared object of the runtime is linked by a `cargo rustc ... --crate-type cdylib`
   line in a runtime script that passes `-C link-arg=-Wl,-z,defs`: a symbol that no library named on the line has is
   a link error (`ld.lld: error: undefined symbol: ...`). This covers `liboneios-display.so`
   (`oneios-tool build runtime display`) and the separately built ikernel Vulkan shim
   (which sets the flag in its own `build.rs`). The test requires the flag in both places and rejects any other
   Cargo manifest declaring a `cdylib` outside the Rust builder. Executables need no flag: lld
   fails on an undefined symbol in an executable by default, a static one (xnuhost, the phone checks) and a dynamic
   one (`oneios-audio`, `oneios-camera`, `camctl`) alike. The test links one of each with a missing symbol and expects
   the failure.
2. **The check**, `runtime/package/elf-check.sh [--api N] PATH...` (POSIX shell; the NDK's `llvm-readelf` and
   `llvm-nm`; `PATH` is a stage or one file). For every arm64 ELF file with a dynamic section:
   - each NEEDED library must be a stub of the NDK for API 30
     (`toolchains/llvm/prebuilt/<host>/sysroot/usr/lib/aarch64-linux-android/30/*.so`: the libraries every Android
     of that level has; 30 is the level the runtime links for, `runtime/ndk-cc`) or a library that is in the stage itself
     (by its SONAME, or by its file name when that ends in `.so`);
   - each undefined dynamic symbol must be defined by one of the file's own NEEDED libraries, a versioned reference
     (`fopen@LIBC`) with that version. Weak references are not checked (Android loads a file with one unresolved).

   A failure is one line on stderr and exit 1 (2: a wrong command line, or no NDK), for example:

   ```
   bin/liboneios-display.so: symbol ANativeWindow_getBuffersDataSpace is in none of its NEEDED libraries (NEEDED: libandroid.so, libm.so, libdl.so, libc.so); it is in libnativewindow.so
   libuser.so: NEEDED library libonefixture.so is not an API 30 stub of the NDK and not a library the runtime ships
   ```

   The end of the first line names every stub (and shipped library) that has the symbol, or says that none has.
   A good file is one line on stdout (`elf-check: bin/oneios-audio: NEEDED libaaudio.so, libdl.so, libc.so; 67
   undefined symbols, each defined by one of them`), and the last line counts the files. It runs at the end of
   `runtime/build.sh STAGE` (the build fails), in `oneios-tool build package` on the package's content (the package is
   refused, exit 3: [releases.md](../releases.md)) and in the release workflow on the archive. It reads only what the
   file says of itself: it does not load anything, and a library that the phone's Android lacks although the NDK
   lists it for API 30 is not found by it.

`runtime/package/elf-check-test.sh` (the `links` part of `runtime/host-tests.sh`, and a step of CI) tests both, in a
temporary folder: that every cdylib link in the runtime's scripts passes `-Wl,-z,defs` and no Cargo.toml declares a
cdylib; the display helper's
library as `oneios-tool build runtime display` builds it (`-z defs`, needs `libnativewindow.so`, the check passes);
`runtime/package/elf-fault.rs`, a test input that makes `1f7dd1f`'s two calls, built with rustc and the NDK's clang as
cargo links the runtime: with `libandroid` only and `-z defs` the link fails, without `-z defs` it links and the check
fails and names `libnativewindow.so`, with `libnativewindow` both pass; the executables (a dynamic and a static one
with a missing symbol fail to link); a NEEDED library that is no stub (refused alone, accepted when the stage ships it)
and a symbol that nothing has; the refusal of a stage without `external/virglrenderer`; and a stage of
`runtime/build.sh`, as built and with the faulty library in the display helper's place. `runtime/package/test.sh` adds
the package's side: the two runs of the check in the log of a good package, and the refusal of a package with the
faulty library.

The records below (2026-11-12 to 2026-11-15) are of the **C runtime** (its Makefiles, `make test`, `test-binder`,
LeakSanitizer); their counts are checks of the C test programs, not of today's cargo tests. No such table has been
written for the Rust workspace yet: what has run is in this section's first paragraphs.

Checked on 2026-11-14 (the C runtime) on the Linux PC of the next table (NDK 28.2.13676358), in a tree without
`external/virglrenderer` (xnuhost and gpuctl 2D-only, which changes nothing for this check: both are static). Not
run on a Mac, and nothing of it has been on the phone (the phone's part is `f7bb1c3`'s library, loaded there by hand).

| Part | Result |
|---|---|
| `runtime/build.sh out/stage-links` (a new stage) | 15 files: 14 in `bin/` (13 arm64 ELF and `oneios-net.sh`) and `lib/oneios-display.dex`. The check: 4 dynamic ELF files, 9 static, 0 failures. `bin/liboneios-display.so` needs libandroid, libnativewindow, libm, libdl, libc (46 undefined symbols); `bin/oneios-audio` libaaudio, libdl, libc (67); `bin/oneios-camera` and `bin/camctl` libcamera2ndk, libmediandk, libbinder_ndk, libnativewindow, libdl, libm, libc (126 and 152) |
| `runtime/package/elf-check-test.sh` (`links`) | 13 tests passed. With `1f7dd1f`'s libraries the rule's link fails (`ld.lld: error: undefined symbol: ANativeWindow_getBuffersDataSpace`, and `_setBuffersDataSpace`); `1f7dd1f`'s own link passes and the check prints the line above for both symbols, exit 1; the library as the Makefile links it passes both |
| `runtime/package/test.sh` (`package`) | 22 tests passed (19 before: the check's two runs in a good package's log, the refusal of the faulty library with exit 3 and no package, and the symbol and `libnativewindow.so` named in it) |
| `runtime/host-tests.sh`, the other parts | loader 160 checks; xnuhost 13840, display mode 0 failed, image set 37, `check-arm64` `TESTKERNEL: all passed` and the restart test (not run: drm2kgsl and its leak test, which a tree without `external/virglrenderer` does not build, and the udmabuf import: no access to `/dev/udmabuf`, as on 2026-11-12); display 111 and mode choice 10; bridges 289, wifi 162, `test-binder` 38 and 35, brightness 74, battery 65, thermal 64, audio helper 11105 (some timing checks not checked: the box had a load of 14-18 from other builds), Android build ok; camera 131, Android build ok. 0 failed in each. The first run here failed in `check-arm64` (the test kernel's timer and task checks, under qemu-aarch64 at that load, while the suite compiled its tests beside it); `check-arm64` alone and the whole suite again passed |

Checked on 2026-11-12 (the C runtime), Linux x86_64 CachyOS (kernel 7.3.1-1-cachyos with binderfs built in, 4 CPUs, 15 GiB; GCC
16.2.1, clang 23.1.4, GNU make 4.4.1, Python 3.14, NDK 28.2.13676358, build-tools 35.0.0, Temurin JDK 17,
qemu-aarch64 11.1.3 user mode, no binfmt), `runtime/host-tests.sh` on a clean tree, then again after the changes
below (the same counts):

| Part | Result |
|---|---|
| `runtime/build.sh out/stage-linux` (clean tree) | 15 files: 14 in `bin/` (13 arm64 ELF and `oneios-net.sh`) and `lib/oneios-display.dex`; xnuhost 4,198,048 bytes, with drm2kgsl (3.4 MB of it is `task.c`'s state `T` in `.data`: it has initialisers, so it is not `.bss`) |
| loader | 160 checks, 0 failed |
| xnuhost | 13263 checks, 0 failed (13782 on 2026-11-13 with the fixed RAM's tests, fix-fixed-memory; `check-arm64`'s second boot now runs with `ram-giveback=0`; 13885 on 2026-11-15, fix-ram-locked, the second boot with the new defaults and the clean fallback); display mode 5 scenarios, 0 failed; image set 37 checks, 0 failed; `check-arm64` under qemu-aarch64 `TESTKERNEL: all passed` and the restart test (8 restarts, then exit 3). **Not run here:** drm2kgsl, the leak test and test_xnuhost's udmabuf import ("no /dev/udmabuf here (Permission denied)"): the box's `/dev/udmabuf` is `root:kvm 0660` with an ACL for the seat's user only (`sddm`); LeakSanitizer itself works here. Giving the user access (the `kvm` group, or the seat) is a root step |
| display | 72 checks, 0 failed; mode choice 5 checks, 0 failed |
| bridges | 204 checks, 0 failed; wifi 132 checks, 0 failed; `test-binder` 38 checks (the Bluetooth HAL client) and 35 (the Wi-Fi supplicant client), 0 failed; brightness 74 checks, 0 failures; battery 57 checks, 0 failures; thermal 56 checks, 0 failed (79 on 2026-11-15, fix-ram-locked); audio helper 4051 checks, 0 failed; Android build ok |
| camera | 131 checks, 0 failed; Android build ok |
| package | 19 tests passed |
| `scripts/image/tests/run.sh` | 23 tests, OK |

Since 2026-11-13 (fix-audio-latency): bridges 281 checks (with virtio-snd's periods-in-flight check) and the audio
helper 11,101 checks (about 50 s; it prints `stage:` lines, the latency per stage, `docs/hardware.md`
section 6). Its timing checks (no underrun, the slips, the level, the latency bounds) need the host to run the test's
own threads on time: when they ran more than 4 ms late (other builds on the same CPUs) each such check is skipped
with a line `the host ran this test's threads up to N ms late: ... not checked`, and the count is lower (the run of 11,101 had 9 skipped, at a
load of 17-22 on the 4-CPU PC: the box was never idle that day).

The C build's `make -C runtime/xnuhost bench-arm64` (today `runtime/xnuhost/check-arm64.sh bench`) also ran here,
under qemu-aarch64 (about 2 s): its times are qemu's (null system call 19.8 us mean, `task_unmap` 16.6 us; about ten
times the Mac's container) and the task layer has no seccomp filter under qemu-user (`svc #0x80` is rewritten by
`text_fixup`), so they say only how a change moves a cost on the same box. The test kernel's histogram has steps of
`hz / 24 MHz` ticks on a counter faster than 24 MHz (qemu's is 1 GHz): before, every p50/p90/p99 under qemu read
4095 ns, the table's last tick.

## The host tests from a Mac

The host tests are Linux tests (binderfs, udmabuf, user namespaces, glibc): `runtime/tests/host.sh` refuses to start
on macOS and names `runtime/host-tests.sh`. On a Mac that script:

1. builds the Android parts with the Mac's NDK (part `android-build`): the static xnuhost (`cargo build --release
   --target aarch64-linux-android -p xnuhost --bin xnuhost`, crt-static, `runtime/target/host-tests-static`), the
   test kernel (`runtime/xnuhost/testkernel/build.sh`) and its image (`cargo run -p xnuloader --bin mkkernel`), into
   `out/host-tests/xnuhost` and `out/host-tests/testimage`, so the container needs no NDK;
2. runs `runtime/host-tests.sh --suite` (with `STRICT=1 PREBUILT=1`, `CARGO_TARGET_DIR=runtime/target/host-tests-linux`)
   in an arm64 Ubuntu 24.04 container of Apple's `container` tool (each container is its own small VM on
   Virtualization.framework). The image `oneios-hosttests:4` is built with `container build` from the Containerfile
   inside the script the first time (build-essential, clang, lld, OpenJDK 17, zstd, patch, ffmpeg, rustup's stable
   Rust with rustfmt and clippy, and the kernel build's bc, bison, flex, libelf-dev, libssl-dev; `:4` added Rust on
   2026-11-23, `:3` had the C toolchain only, `:2` also `python3`). The checkout is mounted at its own path
   (`-v ROOT:ROOT`); nothing else of the Mac is. On arm64 the Android xnuhost runs as it is (static, bionic), so the
   `boot` part runs `check-arm64.sh check` with `XNUHOST=` and `IMAGE=` set to the Mac's binaries, without qemu, and
   builds nothing; a missing pre-built binary is a FAIL that names it. The links and package parts say "skipped (the
   Mac runs them)" there;
3. runs `runtime/package/elf-check-test.sh` (the `links` part) and `runtime/package/test.sh` on the Mac (both need the
   NDK).

The Rust form of this path has not been run on a Mac yet (written 2026-11-23); the C form was (the record below).

**The container's kernel.** The default kernel of `container` (6.18.56) has no binderfs, no udmabuf and no modules
(`# CONFIG_ANDROID_BINDER_IPC is not set`, `# CONFIG_UDMABUF is not set`, `# CONFIG_MODULES is not set`), so the
binder tests, drm2kgsl's memory scenarios and the udmabuf checks could not run with it. The first run of
`runtime/host-tests.sh` (or `runtime/host-tests.sh --kernel`, to make it again) builds one, in a container, about 15
minutes on an M4 with 10 CPUs:

- the source: Linux 6.18.56 from cdn.kernel.org, SHA-256 checked (`4633bbda...efbf89`), kept in `out/host-tests/`;
- the configuration: the default kernel's own (`/proc/config.gz`, saved as `out/host-tests/config.default`) plus
  `ANDROID_BINDER_IPC=y`, `ANDROID_BINDERFS=y`, `ANDROID_BINDER_DEVICES=""` and `UDMABUF=y`
  (`out/host-tests/config.oneios`);
- the result: `out/host-tests/vmlinux-6.18.56-oneios` (arm64 `Image`, 25 MB). Only the suite's container boots it
  (`container run --kernel`); `container system kernel set` is not used, and the default kernel of other containers
  does not change. `KERNEL=FILE` names another kernel.

On this path (`STRICT=1`) a binder test skipped for want of a binderfs, or a missing `/dev/udmabuf`, is a FAIL, not a
skip (the lines the harness-less binder tests print; a library test's skip line is captured by cargo).

**Capabilities.** `--cap-drop ALL --cap-add SETFCAP`, nothing else, no privileged mode (`container` has none).
The binder tests re-run themselves in a user namespace (`runtime/bridges/hal/binderfs.rs`) that maps uid 0, and Linux
allows that only with `CAP_SETFCAP` (with all capabilities dropped the C tests' `unshare -Urm` said `unshare: write
failed /proc/self/uid_map: Operation not permitted`). The binderfs mount in that namespace needs nothing more; the
container has no seccomp filter.

Once per Mac:

```sh
brew install container
container system start --enable-kernel-install      # the services and the default kernel
runtime/host-tests.sh                                # first run: the image (a few minutes) and the kernel (about 15)
```

`IMAGE=`, `KERNEL=`, `JOBS=` (the container's CPUs; default: the Mac's), `MEMORY=` (default 8G) and `CARGO_TARGET_DIR`
override the image, the kernel, the CPUs, the memory and cargo's target dir. The project uses neither docker nor colima
any more.

Checked on 2026-11-12 with the **C runtime**, Mac (M4, 10 CPUs, macOS 27, Xcode 27.2, NDK 28.2.13676358, Homebrew JDK
17, `container` 1.7.1 with the kernel above, 10 CPUs and 8 GiB, 4 KiB pages). The counts are the same as the first run
on colima's VM (Ubuntu kernel 6.8.0-117 with binder_linux):

| Part | Result |
|---|---|
| `runtime/build.sh STAGE` (clean tree) | 13 files: the 12 `bin/` files, all arm64 ELF, and `lib/oneios-display.dex`; xnuhost 1,371,200 bytes, with drm2kgsl |
| loader | 160 checks, 0 failed |
| xnuhost | 13248 checks, 0 failed (udmabuf checked, blobs past its limits split); display mode 5 scenarios, 0 failed; drm2kgsl 3 + 23 checks, 0 failed; leak scenarios 956 checks, 0 failed, LeakSanitizer no leaks; image set 37 checks, 0 failed; `check-arm64` `TESTKERNEL: all passed` and the restart test (8 restarts, then exit 3) |
| display | 72 checks, 0 failed; mode choice 5 checks, 0 failed |
| bridges | 204 checks, 0 failed; wifi 132 checks, 0 failed; `test-binder` 38 checks (the Bluetooth HAL client) and 35 (the Wi-Fi supplicant client), 0 failed; brightness 74 checks, 0 failures; battery 57 checks, 0 failures; thermal 56 checks, 0 failed (2026-11-12, after the Wi-Fi bridge) |
| camera | 131 checks, 0 failed |
| package (on the Mac) | 19 tests passed (the Apple-file refusals among them) |

What the C runtime's move to the Mac changed, and why (2026-11-12; none of it changed a phone binary: every staged
file had the same SHA-256 before and after; the file names are the C tree's):

- On an arm64 Linux host, `__aarch64__` code that the x86_64 PC never compiled is compiled for the tests.
  `tests/test_xnuhost.c` is built with `-DXH_HOST_TEST`, so `cpu.c` and `task.c` take the stand-ins they had on
  x86_64 (the real vCPU and task code needs the Android binary's assembly). `imageset.c`'s SHA-256 instructions are
  tested on the host: GCC needs `target("+sha2")`, clang (the NDK's) takes `target("sha2")`.
- Ubuntu's GCC turns on `_FORTIFY_SOURCE`: `tests/test_xnuhost.c` checks the result of `freopen`.
- Ubuntu's kernel and the container's kernel above build binderfs with no default devices: `test_hidl_binder` asks
  `binder-control` for `hwbinder`.
- `test_hidl_binder` started each scenario's fake HAL right after killing the last one. Linux frees a dead process's
  context manager in deferred work, so on 6.18 in the container the next HAL's `BINDER_SET_CONTEXT_MGR` failed with
  `EBUSY` ("fake hal: Device or resource busy", then `FAIL tests/test_hidl_binder.c:497`). A race in the test, not in
  the HAL client: the fake HAL now retries `EBUSY` for up to 2 s. Five runs in a row passed.
- `check-arm64` runs the Android binary without qemu on an arm64 Linux host.
- macOS's `tar` is bsdtar (no `--mtime`): `oneios-tool build package` writes the archive with `oneios-tool package archive`
  (`pack.py archive` until 2026-11-13), so GNU tar is not needed. For the same files it is byte-identical to GNU tar 1.35's `--format=ustar` archive (checked).
- macOS's `wc -l` pads its count: `runtime/package/test.sh` strips it.

## The test kernel's boots: `runtime/xnuhost/check-arm64.sh`

`runtime/xnuhost/check-arm64.sh [smoke|check|bench|parallel|rpc|ab|all]...` (no argument: `check`) boots xnuhost under
qemu-aarch64 on a PC, natively on an arm64 Linux host. It replaced the C Makefile's `check-arm64`, `bench-arm64`,
`parallel-arm64` and `rpc-arm64` targets. Unless given one it builds the static xnuhost (`cargo build --release
--target aarch64-linux-android -p xnuhost`, crt-static, target dir `runtime/target/machine-static`), the test kernel
(`runtime/xnuhost/testkernel/build.sh`, a `no_std` program for `aarch64-unknown-none`) and its image (`cargo run -p
xnuloader --bin mkkernel -- testkernel.elf kernel.kc os.img`); logs and the data store go to `WORK`
(`runtime/target/machine-check`).

| Mode | What |
|---|---|
| `smoke` | The vCPU machinery alone, no kernel image, no session (`runtime/xnuhost/examples/machine_smoke.rs`): a few instructions of hand-written "kernel" on one vCPU through every seam (a trapped `mrs`, host calls, a UART store, an interrupt on a host call's return, a timer signal diverted through frame_resume; then the task layer: the factory, a task, a thread, a page of user code run to a system call, a fault filled by task_map and a brk); prints `machine-smoke: passed`. Seconds |
| `check` | The five boots of `runtime/xnuhost/testkernel/check-arm64.sh XNUHOST IMAGE WORK`: the normal boot (3 vCPUs, 256 MiB: `TESTKERNEL: all passed`), `ram=auto` with a made-up meminfo (4 GiB, 3.5 GiB available, `ram-tasks=64`: 1024 or 1280 MiB, held and prefaulted, or the clean `mlock` fallback), the restart loop (exit 3 after 9 `TESTKERNEL: restart`), the last words (a SIGUSR1 from outside: the `fatal signal` line, status 138), the task trim (`--set task-trim-idle=1`, boot argument `testkernel-trim`: an idle task's host mappings dropped, its next run faults at its pc and at its data page and reads the page again once filled; `TESTKERNEL: all passed` and xnuhost's `tasks: trim: the first` line) |
| `bench` | The trap path's costs (boot argument `testkernel-bench`), printed with xnuhost's `perf:` report; `BENCH_SET="--set cpu-pin=0 --set map-defer=0"` measures other settings, `BENCH_SCALE=2` doubles the loops ([booter.md](../booter.md) 2.6a has the numbers) |
| `parallel` | N threads of one task, one per vCPU: the speed-up for 1, 2, 4 and 8 threads (`PAR_CPUS=8`, `PAR_SCALE`, `PAR_SET`; booter.md 2.6b) |
| `rpc` | The round trip of a synchronous Mach message between two tasks as the hosted kernel makes it (two user stays, two IPIs, two wakes of an idle vCPU), once per interrupt path: `RPC_MODES="0 1 2"` = ArmCpu's trapped GIC registers (the kernel before hosted 0081), host calls (0081), one vCPU without an IPI (the floor); each mode its own run, with xnuhost's `perf:` lines and `emulated:` counts at the stop; `RPC_SET="--set cpu-pin=2"` pins, `RPC_SCALE=2` doubles the 4,000 round trips (booter.md 2.6d). On the phone: the same command line, as the parallel test's (2.6c step 2) |
| `ab` | Two binaries compared: the bench and rpc boots of `XNUHOST` (default the Rust one it builds) and `XNUHOST_B=FILE` in turn, `AB_ROUNDS` rounds (default 4), all on the same host CPUs (`PIN=CPUS`, `taskset -c`; default one thread of each fastest core), then a table of each BENCH line's mean over the rounds for both and B's difference in % (logs in `WORK/ab`). `XNUHOST_B` is required (no default): e.g. a build of another commit |
| `all` | smoke, check, bench, parallel, rpc |

`XNUHOST=FILE` and `IMAGE=DIR` boot another binary and image (for numbers on the same host and load), `QEMU=FILE`
another qemu, `PIN=CPUS` pins any mode. Single runs are no comparison: on the i9-12900H laptop a boot's numbers moved
10-30% with the cores they landed on (P or E) and the load, while alternated rounds on the same P cores agree within
about 3%.

Run with the Rust xnuhost under qemu-aarch64 on the PC (2026-11-23): `smoke` passed; `check`'s three boots passed
(`TESTKERNEL: all passed` with 3 vCPUs, 256 MiB, PAC yes; `ram=auto` 1024 MiB held with the `mlock` fallback; the
restart loop, 9 starts, exit 3); `ab` against the C build, pinned to the same six P cores, 6 rounds: level on every
BENCH line before 8c56fa5, and after it (the stub copies the trap's registers by 8-byte words) the null system call
9.95 us (C) against 6.48 (Rust), the rest in booter.md 2.6a. The bench and parallel modes are not part of the host
tests.
