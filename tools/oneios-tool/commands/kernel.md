# Kernel build internals

[CLI reference](../README.md)

Use this reference to troubleshoot the kernel build and compare generated outputs.

- [kernel](#kernel)
- [The comparison](#the-comparison)
- [The goldens](#the-goldens)
- [The Mac](#the-mac)
- [The kernel's and the prelink's small scripts (group 2 of the Python retirement, 2026-11-13)](#the-kernels-and-the-prelinks-small-scripts-group-2-of-the-python-retirement-2026-11-13)
- [The kernel build's last Python (2026-11-21)](#the-kernel-builds-last-python-2026-11-21)

## kernel

`oneios-tool kernel`: the kernel build's own steps (crate `crates/oneios-kernel`). Each was a Python script,
**retired on 2026-11-13** after the comparison below; each module has its script's name and description, takes what
the script took and writes the same files. `kernel/build-hosted.sh`, `kernel/build-linux.sh` and
`kernel/build-macos.sh` run nothing else for these steps: they need Rust, and build the binary when it is missing or
stale (`stage_tool` in `kernel/lib/stage.sh`; `ONEIOS_TOOL=PATH` for another binary).

| Command | Was (Python) | Module | State |
|---|---|---|---|
| `kernel gen board` | `kernel/device/scripts/build-oneios-board.py` | `build_oneios_board.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel gen storage` | `kernel/patches/oneios-hosted/storage/build-oneios-hosted-storage.py` | `build_oneios_hosted_storage.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel gen aes` | `.../aes/build-oneios-aes.py` | `build_oneios_aes.rs`, `class_record.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel gen keystore` | `.../keystore/build-oneios-keystore.py` | `build_oneios_keystore.rs` | **retired 2026-11-13**. The Rust generator stages hosted selectors, including migration queries 34 and 93, and forwards method arguments to the rate-limited logger. The staging edits are tested in `tests/kernelgen/golden/`. |
| `kernel gen net` | `.../net/build-oneios-net.py` | `build_oneios_net.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel gen hid` | `.../hid/build-oneios-hid.py` | `build_oneios_hid.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel gen audio` | `.../audio/build-oneios-audio.py` | `build_oneios_audio.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel gen codec` | none: written in Rust (hevc-guest, 2026-11-15) | `build_oneios_codec.rs`, `staged/codec.rs`, `staged/codec_decode.rs` (2026-11-24) | the video encoder's archive `liboneioscodec.a` (below); its staged file's hash and its line are in `tests/kernelgen/golden/` |
| `kernel gen gpu` | `.../gpu/build-oneios-gpu.py` | `build_oneios_gpu.rs`, `class_record.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel gen display` | `.../display/build-oneios-display.py` | `build_oneios_display.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel build-record finish --host linux\|macos --work DIR --config NAME --out OUT [--repo CHECKOUT]`, `kernel build-record --self-test` | `kernel/build-record.py` | `build_record.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` (the frozen record gained `"linked"` on 2026-11-21, below) |
| `kernel build-record finish --host linux\|macos --work DIR --config NAME --kernel FILE [--post-link hosted-fixup\|seal]... [--repo CHECKOUT]` | new (2026-11-21) | `build_record.rs` | the hosted kernel's record (`kernel/build-hosted.sh`'s last step): of FILE, the build's final `xnu.macho`, written next to it as `FILE.build.json` and `series.txt`; `hosted: true`, `post_link` (also in the build id). Every record now counts its restricted sources in the kernel: `linked.XNU_SOURCE_CORECRYPTO14` = the corecrypto-2023 archive's global symbols (`object`'s archive reader) found among the kernel's external symbols; restricted when any is, or when the archive is missing. Checked: 878 of 1191 for a source kernel and 0 for `ONEIOS_CRYPTO=original`, as `llvm-nm -g` gives; a kernel's own local with an archive name (XNU's static `_d`, ed25519's global `_d`) is not counted. Tests: `--self-test` and `tests/golden.rs` `the_hosted_record_is_of_the_final_file` |
| `kernel layout hid\|net [--kernelcache KC] [--prelink-report JSON] [--out FILE] [--repo CHECKOUT]` | `.../hid/layout.py`, `.../net/layout.py` | `hid_layout.rs`, `net_layout.rs`, `layout.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel port-legacy-display [--kernelcache KC] [--fixture JSON] [--classes JSON] [--out FILE] [--repo CHECKOUT]` | `.../display/port-legacy-display.py` | `port_legacy_display.rs` | **retired 2026-11-13**: deleted, its output frozen in `tests/kernelgen/golden/` |
| `kernel compile-command RECORD SOURCE OBJECT [--repo CHECKOUT]` | new | `drivers_build.rs` | prints the compile command the archives are built with (it was the check of this crate's copy against `drivers/build.py`, which is retired: `drivers_build.rs` is the port now) |
| `kernel hosted-series BOARD SERIES` | the first inline `python3` block of `kernel/build-hosted.sh` | `hosted_device.rs` | **retired 2026-11-21** (below, "The kernel build's last Python"): SERIES as the last entry of the device copy's `[kernel] patch_series` |
| `kernel hosted-archives BOARD DEFCONFIG ENTRY...` | its second block | `hosted_device.rs` | **retired 2026-11-21**: the ENTRYs in place of the board's own archive entry; the hosted defconfig's six force-loads and `CONFIG_XNU_NATIVE_LEGACY_DISPLAY=y` |
| `kernel host-cc SETUP_TOOLCHAIN CLT CLANG` | the inline `python3` block of `kernel/linux/unixnu-layout.sh` (it imported UniXNU's `scripts/linux/setup-toolchain.py`) | `host_cc.rs` | **retired 2026-11-21**: `xnu-host-cc`, `unixnu-host-prefix.h` and `copyfile.h` from that file's text (read, never run) |
| `kernel display-capture --session DIR [--out PREFIX] [--seconds N] [--every S]` | `kernel/patches/oneios-hosted/display/display-capture.py` | `display_capture.rs` | **retired 2026-11-21**: the PC viewer of xnuhost's `display.sock` (Linux); also reads half-float frames, which the script refused |

`kernel gen audio`'s edit list (`staged/audio.rs`) gained the Speaker's hardware volume control on 2026-11-22
(fix-audio-volume-haptics, `docs/hardware.md` section 6, "Volume"): `synthetic/audio.in` has three more raw anchors and
`audio.out` the result (`cargo test -p oneios-kernel`, 14 of 14), and `staged.sha256` the staged `DroidVMAudio.cpp` of
`HOSTED_OUT=audio` (`9feea520...`, 37,706 bytes). That build's `stdout.txt` and the rest of `staged.sha256` were not
re-recorded (its log paths are the main checkout's through the worktree's `out` link, and its net line counts 7 slots
of IO80211Interface against the golden's 6: not this change).

On 2026-11-25 (fix/audio-volume-rt) the edit list gained the block "fix-audio-curve" (UniXNU-sheng's volume curve behind
`oneios-audio-curve`, `docs/hardware.md` section 6, "The volume curve"): its anchors are text of the earlier blocks, so
`synthetic/audio.in` is unchanged and `audio.out` has the result; `staged::audio::tests::the_volume_curve_is_shengs`
recomputes the two staged tables from the formula. `staged.sha256` has the staged `DroidVMAudio.cpp` of
`HOSTED_OUT=audiovol` (only that line re-recorded).

Shared: `gen.rs` (where a generator runs, Python's file and process calls as the scripts used them, the steps every
script repeated), `drivers_build.rs` (`drivers/build.py`: `record`, `command`, and since 2026-11-13 the whole script), `macho_object.rs` (a compiled
object's symbols and the signed entries of a vtable), `staged/` (the edit lists of the staged sources).

Since 2026-11-13 (hang) `kernel gen gpu` also compiles a staged copy of UniXNU-droidvm's `DroidVMVirtioGpu3D.cpp`
(`build/oneios-gpu/staged/`, edit list `staged/gpu.rs` `GPU3D`: three weak hooks that hand each blob's creation, deferred
close and release to `OneiOSAdreno.cpp`'s GPU memory report, `docs/gpu.md` 5.1; since the widgets work of the same day
five more: each IOSurface use a command buffer names and its end, each CPU lock of a surface, each submission, and the
physical segments of each blob of the caller's own pages, for the report's surface trail, `docs/gpu.md` 5.1 "Where a
surface's pixels go", and a sixth for the test switch `oneios-gpu-read-wait`). This list has no Python original:
its made-up source and the expected result are written by hand (`tests/kernelgen/golden/synthetic/gpu3d.in`, `.out`),
checked by `the_edit_lists_write_what_the_python_functions_wrote`. Run on the Linux PC: `cargo test -p oneios-kernel
-p oneios-tool --release --test golden`, 6 of 10 pass, the edit lists among them; the 4 others read
`tests/kernelgen/golden/build/`, which the repository's `.gitignore` (`build/`) keeps out of git, so they fail in any
fresh checkout (not caused by this change). `cargo test -p oneios-kernel` alone does not compile: `oneios-prelink`'s
`toml` needs the `serde` feature, which only the whole workspace turns on.

Since 2026-11-24 (a56-gpu, the Galaxy A56's Metal accelerator; `docs/a56-gpu.md` 5) `kernel gen gpu` also stages:
- NativeAdreno's `NativeAdrenoAccelerator.cpp`, with the new edit list `staged/gpu.rs` `ACCELERATOR`: the A56
  accelerator's open types and its CPU-composition filter in `copyProperty` and a new `serializeProperties`;
  `staged_accelerator_text`, with the made-up `synthetic/accelerator.in`/`.out`;
- two more edits of `GPU`: the Metal plug-in's names come from `OneiOSAdreno.cpp`;
- two more edits of `GPU3D`: each DRM context made is reported to `OneiOSAdreno.cpp`.

The archive's sources gain `gpu/OneiOSGpuChoice.h`. `the_gpu_edits_fit_the_pinned_sources` applies the three lists to
the real pinned files, when `external/` has them. Run in this worktree on the build laptop: `cargo test -q --test
golden` in `crates/oneios-kernel`, 15 of 15.

**`kernel gen codec`** (hevc-guest, 2026-11-15; the tenth archive, after `audio` in `kernel/build-hosted.sh`) builds
`build/oneios-codec/liboneioscodec.a`, the hosted kernel's video encoder: UniXNU-droidvm's virtio-media transport
(`DroidVMVirtioMedia.c`, the Mach record, `-DDROIDVM_DEVICE_DYNAMIC=1`; staged since 2026-11-25 with the edit of
`staged/codec_transport.rs`, 7: the event queue on the device's interrupt, `-I` the codec folder for
`OneiOSCodecWait.h`; checked by `the_transport_edit_fits_the_pinned_source`), its
`AppleVideoToolboxParavirtualizationDriver` (`DroidVMVTParavirt.cpp`, the IOKit record; the late object without
`__mod_init_func`, `__GLOBAL__sub_I_DroidVMVTParavirt.cpp` global), the sessions behind it (`DroidVMVTHost.cpp`,
staged into the archive's folder with the edits of `staged/codec.rs`, the encoder's 1 to 5 (the hvcC's profile,
tier and level bytes without the SPS's emulation prevention bytes, the tile session, 10-bit pictures), and
`staged/codec_decode.rs`, the decoder's 6 (2026-11-24: VP9 and AV1, `dcap`, `dcan`, the surfaces' kernel mappings
kept, the decode counters; `kernel/patches/oneios-hosted/codec/README.md` "The decoder")) and `kernel/patches/oneios-hosted/codec/OneiOSCodec.c`. It requires
eight definitions (the start, the transport, the registration and its initializer, and the four calls between the
three files) and that neither C++ object has a static initializer left, and writes `objects.json`. It reads no
record of the kernelcache and writes no bindings: the archive subclasses nothing of Apple's.
`ONEIOS_CODEC_RECORDS=DIR ONEIOS_CODEC_OUT=DIR` run it against a finished build's compile records, without a kernel
build (how it was first tried: the records of another agent's tree, four objects, no warning). No Python original;
its checks: `the_codec_edit_writes_its_frozen_text_and_fits_the_pinned_source` in `tests/golden.rs` (the edit list on
`tests/kernelgen/golden/synthetic/codec.in` against `codec.out`, written by hand, twice applied an error, and on the
real file where `external/` has it), and `tests/kernelgen/compare-golden.sh` after a build (the staged
`oneios-codec/DroidVMVTHost.cpp`'s hash in `staged.sha256`, the generator's line in `stdout.txt`). What it builds
and why: `kernel/patches/oneios-hosted/codec/README.md`. Run on the Linux PC, 2026-11-15: `cargo test -p
oneios-kernel -p oneios-tool --release --test golden`, 13 of 13 (the goldens under `tests/kernelgen/golden/build/`
are in git since the `.gitignore` exception); the hosted build `HOSTED_OUT=hevc` ran the step as
`archive-13-oneios-tool` (`build-oneios-codec: TREE/build/oneios-codec/liboneioscodec.a (4 objects: ...)`), and
`compare-golden.sh WORK` on its tree: 17 of 17 generated files the same, the 11 staged hashes and the ten generators'
output the same after `UPDATE=1` recorded two new lines (the codec's staged file and its output line) and one that
had gone stale on main (`native-legacy-display/LegacyDisplayProbe.cpp`, 44,290 bytes now: the display's edit list
grew after the goldens were taken). `UPDATE=1` used to remove the whole `golden/` folder first, `synthetic/` with
it (the made-up sources of `cargo test`, which the script does not record); it removes only what it writes now.

**`kernel gen NAME`** builds one board archive. UniXNU's driver runs it between the two kernel passes, in the build
tree, with `UNIXNU_DEVICE` set (and `ONEIOS_REPO`, which `kernel/build-hosted.sh` exports): an entry of
`board.toml`'s `[kernel] archives` that is not a `.py` or `.sh` script is run as a command, so the entries read
`"oneios-tool kernel gen aes"` and the build scripts put the binary on `PATH` under that name
(`$KERNEL_OUT/bin/oneios-tool`, a link to `ONEIOS_TOOL`; built first when missing or stale,
`scripts/lib/oneios-tool.sh`). The step's log is `logs/archive-NN-oneios-tool.log` (was
`archive-NN-build-oneios-NAME.log`). A failure ends as the scripts' did: the message on stderr, status 1.

What still runs Python, and why:
- (`drivers/build.py` ran here until 2026-11-13: `kernel gen board` builds `drivers/` in-process now, with
  `drivers_build.rs`, which is the script's port and no longer a copy of two of its functions: the group 2 section.)
- Other projects' own scripts, run as they are: UniXNU's `scripts/prepare-storage-headers.py` (`gen storage`; the
  script imported it and called `prepare`, the command runs it as a program and reads the `headers.json` it writes,
  the same report) and Droid-VM's `build-droidvm-gpu.py`, cut before its accelerator step (`gen gpu`).
- (`kernel/prelink/classes.py` ran here until 2026-11-13: `kernel layout` calls `oneios-prelink`'s `classes.rs` now.)
- (`kernel/patches/oneios-hosted/display/display-capture.py`, the PC boot's viewer, was kept until 2026-11-21: it is
  `kernel display-capture` now, below.)

Kept from the scripts on purpose: the generated files still say "Generated by build-oneios-NAME.py" (the bytes are
the scripts'; the module of that name is `build_oneios_NAME.rs`), and so do the comments in the patch folders'
sources and in three patches, which were not touched (a changed source or patch changes the build's inputs).
One line is not the scripts': `objects.json` of `audio` and of `net` listed the script itself (its copy in the build
tree) as the last source, so that a changed edit list changed the record; the command lists the staged source
there (`DroidVMAudio.cpp`, `DroidVMVirtioNet.c`: the upstream file with the edit list applied).

### The comparison

`tests/kernelgen/compare-python.sh WORK ENVFILE [NAME...]` (run at commit `a5b2d95`, the last with every script;
deleted on 2026-11-21 with the last of the Python): in the tree of a finished hosted build, each generator ran twice in the same place, the Python
script and then the command, in the environment UniXNU's driver gave the archive step (`tests/kernelgen/save-env.sh`
saves it from `/proc/PID/environ` while a build runs) and under the same `/usr/bin` shims. Every file either one
writes is compared (`diff -r`: objects, archives, staged sources, generated sources, logs, JSON records, links), and
so are stdout, stderr and the exit status. Result on Linux x86_64, 2026-11-13, clang 23.1.4, the tree of
`HOSTED_OUT=kgen` at `ea06d46` (a loaded box: the times are the compiler's, not the generators'):

| Generator | Same | Files | Python | Rust |
|---|---|---|---|---|
| `board` (`liboneiosdrivers.a`, `liboneiosboard.a`) | yes | 21 | 5.2 s | 3.6 s |
| `storage` | yes | 32 | 1.8 s | 1.4 s |
| `aes` | yes | 12 | 3.4 s | 0.7 s |
| `keystore` | yes | 8 | 0.9 s | 0.8 s |
| `net` | yes, but the one line of `objects.json` above | 40 | 2.4 s | 1.9 s |
| `hid` | yes | 22 | 2.3 s | 3.1 s |
| `audio` | yes, but the one line of `objects.json` above | 10 | 1.0 s | 0.8 s |
| `gpu` | yes | 95 | 3.9 s | 4.0 s |
| `display` | yes | 21 | 4.1 s | 3.4 s |
| `build-record` (`--self-test`; `finish` on that build: the record of 147 patches and 59 board sources, `series.txt`, the kernel, the link, stdout) | yes | 8 | - | - |
| `compile-command` (6 commands: a C and a C++ source with each of the three records) | yes | - | - | - |
| `layout hid`, `layout net`, `port-legacy-display` (on the kernelcache `349c4692...`) | yes, and each record is the committed one | 1 each | 4.2 s, 1.9 s, 0.7 s | 2.9 s, 2.8 s, 0.4 s |

The files of every rerun are also the ones the build itself had written (261 files), so the reruns stand for the
build.

**The kernel.** `kernel/build-hosted.sh` (`HOSTED_OUT=kgen XNU_FILESET_REFERENCE=1`, from an empty tree, the same
tree each time, the box loaded) with the Python generators, with the commands beside the scripts, and after the
retirement:

| | `xnu.macho` (24,728,008 bytes) | `reference.macho` | Time |
|---|---|---|---|
| Python generators (`ea06d46`) | `5da980a23d26cf14f30272b100533fbf8441c6222211db0f8c610ed41b24d771` | `815ca46e986a5661...` | 1253 s |
| `oneios-tool kernel gen` (`KERNELGEN_IMPL=rust` at `a5b2d95`) | `effea0af3597279d01be685e93bc7a6b50a37d6713fe444754ad8e00737c21a6` | `a51d90d1f28c63ba...` | 1011 s |
| The retired state (the scripts deleted, `stage_tool` builds the binary) | `4a5b8868df0776a77520bb2514e62c19e319faa878091c8420fcb17a4fff1c8b` | `a84207f4a13cd9c1...` | 1032 s (the tool's own build included) |

**The SHA-256 are not equal, and no two builds of this kernel are**: the file carries the time of its build.
`oneios-tool debug kernel-diff A B` (was `tests/kernelgen/kernel-diff.py`) names the place of every differing byte. Of the 2,074 that differ between the
first two kernels, 20 are the time in XNU's version string (`Thu Nov 12 23:53:46 IST 2026` and `Fri Nov 13 00:31:02 IST
2026`, twice in `__TEXT,__const`), 16 are the link's `LC_UUID`, and 2,038 are the values of the symbol table's
`N_OSO` entries (each object file's modification time); **nothing else differs**: every byte of code and data is the
same. The RELEASE reference, which has no board archive in it, differs between the two builds in the same three
ways (76 bytes), so this is the build, not the generators. And what the generators hand to the link is the same:
the ten archive folders of the build with the commands are, file for file, the ones of the Python build (261 files;
the one line of the two `objects.json` aside). The third build, of the retired state, differs from the Python build
in the same three ways and nothing else (2,074 bytes), and its archive folders are the same files again.

The Linux build in the main checkout (`out/kernel/current-hosted-pc`, `13ed0b70...`) is from an older source and
another tree, so it is no reference for this.

**The VM kernel.** `kernel/build-linux.sh` in the retired state (Linux, 482 s from an empty tree with UniXNU's source
cache): the committed `board.toml`'s entry ran as the command (`logs/archive-06-oneios-tool.log`; the repository
found from the device directory, as the script did without `ONEIOS_REPO`), and the record `kernel build-record`
wrote at the end (build id `xnu-12377.121.6-ios-27.0.1-24A446-0196b7c45972`, 94 patches, 17 board sources) is, with
`series.txt`, the kernel and the link, byte for byte what the retired `build-record.py` (put back for this check)
writes for the same build.

### The goldens

`tests/kernelgen/golden/` is the Python scripts' output, frozen before they were deleted:

| What | Frozen as | Checked by |
|---|---|---|
| The generated files that are this project's own text (17: the bindings `*.S` of aes, gpu, display, hid and net, `OriginalLegacyFramebufferABI.h`, the two probe sources, the crumbs header, hid's and net's `report.json`, the GPU's `status.json`), from the Python build above | whole, `golden/build/` | `tests/kernelgen/compare-golden.sh WORK` after a build; the ones made from a record alone (aes, gpu, the display's header, the probes) also by `cargo test` |
| The staged copies of other projects' sources and of Apple's `IOBlockStorageDevice.cpp` (11: since hevc-guest, 2026-11-15, also `oneios-codec/DroidVMVTHost.cpp`) | SHA-256, size and name, `golden/staged.sha256` | `compare-golden.sh WORK` |
| What the ten generators print (nine that were Python scripts, and `kernel gen codec`) | `golden/stdout.txt`, the tree's and the checkout's paths taken out | `compare-golden.sh WORK` |
| Each edit list applied to a made-up source by the script's own staging function (8 lists; the Contact Identifier change of 2026-11-12 is in `hid_transport`) | `golden/synthetic/NAME.in` and `NAME.out` | `cargo test` |
| The codec archive's edit lists (`staged/codec.rs`, hevc-guest 2026-11-15; `staged/codec_decode.rs`, 2026-11-24; no Python original), on a made-up source and on the pinned `external/UniXNU-droidvm/package/DroidVMVTHost.cpp` | `golden/synthetic/codec.in` and `codec.out` (written by hand; the decoder's anchors and output added from the edit list, 2026-11-24), and its results in the test | `cargo test` (`the_codec_edit_writes_its_frozen_text_and_fits_the_pinned_source`; the real file is skipped with a line when `external/` is not there) |
| The pen's edit list (`staged/hid_pen.rs`, spen 2026-11-15; no Python original), applied after `hid`'s to the pinned `external/NativeHidInput/NativeHidInput.cpp` | its anchors and results, in the test | `cargo test` (`the_pen_edits_fit_the_pinned_source`; skipped without `external/`) |
| `drivers/build.py`'s command for a made-up record, C and C++ | `golden/synthetic/command.*.json` | `cargo test` |
| `build-record.py`'s record of a made-up build (run from a made-up checkout; without the machine's part and the checkouts' commits) | `golden/synthetic/build-record.json`, `.series.txt` | `cargo test` |

No file of Apple's and no source of another project is in the goldens. Not frozen: objects and archives (they carry
the tree's path and the compiler's version), compiler logs, `objects.json` and `build-report.json` (the SHA-256 of
every source). `cargo test -p oneios-kernel -p oneios-tool`: 12 tests pass (Linux). `compare-golden.sh` on the tree
built with the commands: 17 of 17 generated files, the 10 hashes and the output the same.

The goldens follow the sources: a change of a record, of a header, of an edit list, of `OneiOSSideKeys.inc` or
`OneiOSTouchTime.inc`, of a call of an original function, or of an external pin changes them. Then run
`UPDATE=1 tests/kernelgen/compare-golden.sh WORK` after a build, in the same commit, and say why. The three
kernelcache records have no golden of their own: each command writes the committed record (the comparison above).

### The Mac

The commands use nothing of Linux alone (`std`, the `object`, `which` and `wait-timeout` crates; links are made
with `std::os::unix`), and take the same tools the scripts took (`llvm-ar`, `llvm-nm`, `llvm-objcopy`,
`llvm-objdump` from `PATH`, the storage generator's `/opt/homebrew/opt/llvm/bin/llvm-objcopy` when there is none,
`xcrun` for the SDK's `TargetConditionals.h`). **Checked on Linux only**: the comparison, the kernel builds with the
commands (`build-hosted.sh` three times, `build-linux.sh` once), `compare-golden.sh`, `cargo test`. Not run on a Mac: the build of this crate, `kernel/build-hosted.sh` with
the commands (Xcode 27.2), `kernel/build-macos.sh` with `kernel build-record`. `save-env.sh` is a Linux script
(`/proc`).

## The kernel's and the prelink's small scripts (group 2 of the Python retirement, 2026-11-13)

Eleven more scripts are commands now, each a module named for its script, with the script's description as the
module's header, the script's arguments, and its output byte for byte. All eleven are **retired** (deleted; their
output frozen under `tests/kernelpy/golden` and `tests/prelinkpy/golden`), and the callers run the commands.

| Command | Was (Python) | Module | Called by | Same output |
|---|---|---|---|---|
| `kernel hosted-fixup KERNEL` | `kernel/hosted-fixup.py` | `oneios-kernel/src/hosted_fixup.rs` | `kernel/build-hosted.sh` | yes: 3 frozen cases; the real kernel of a build (24,744,392 bytes, 7 sites): the same file and line |
| `kernel kdk-headers [--url URL] [--dmg FILE] [--apple-kernel-h] OUTPUT` | `kernel/kdk-headers.py` | `kdk_headers.rs` | `kernel/build-macos.sh` (`KDK_HEADERS=1`) | yes on a made-up package: 4 frozen cases (the tree of headers, our `Kernel.h`, the stamp, `--apple-kernel-h` with its early stop, a package that is no xar). **Not run on a real Kernel Debug Kit, and not on a Mac** (hdiutil, the HEAD request) |
| `kernel iig-fix PATH` | `kernel/linux/iig-fix.py` | `iig_fix.rs` | `kernel/linux/unixnu-layout.sh` | yes: 2 frozen cases; the Linux toolchain's real `iig`: the same file, and `unixnu-layout.sh` with the command gives the `iig` of the layout the script made |
| `kernel series-check [--repo CHECKOUT]` | `kernel/tests/series-check.py` | `series_check.rs` | `kernel/tests/host.sh` | yes: 7 frozen cases (this checkout, and one thing broken per case: every message of the script but two); this checkout with `external/` beside it |
| `kernel drivers [--records DIR] [--out DIR] [--check] [--repo CHECKOUT]` | `drivers/build.py` | `drivers_build.rs` (the generators' `record` and `command` were a copy of the script's: now the only one) | `kernel gen board` (in-process), `drivers/tests/host.sh`, the other agents after a driver change | yes: 4 frozen cases with a stand-in compiler; in a real kernel tree with the real compiler: `--check` and the whole build, all 16 objects byte for byte, `objects.json`, the archive's members, stdout, and the objects are the ones the kernel build itself made |
| `prelink classes --xnuprelink DIR --kernelcache KC [--prelink-report JSON] --out FILE CLASS...` | `kernel/prelink/classes.py` | `oneios-prelink/src/classes.rs` | by hand; `kernel layout hid\|net` (in-process: it ran the script) | yes: 2 frozen cases on the real kernelcache, and the record of the eleven classes is the committed `kernel/prelink/classes-24A446-v54.json` byte for byte |
| `prelink stubs-check KERNEL.KC` | `kernel/prelink/stubs-check.py` | `stubs_check.rs` | `oneios-tool cycle`, `tests/prelink/compare-golden.sh`, by hand | yes: 2 frozen cases on made-up collections (666 good; 660 good and 14 bad with the first ten listed); the two real collections `ffbe95f7` and `cdd98e7e`: `stubs: 666 good, 0 bad`, status 0 |
| `prelink unmapped ...` | `kernel/prelink/unmapped.py` | `unmapped.rs` | by hand, after a stub panic | yes: 3 frozen cases on the real kernelcache (three original functions with `--target`; eight return addresses in a kext, as original and as linked addresses); with the disassembly's text too on this machine (llvm-mc 23.1.4) |
| `prelink port-fixture ...` | `kernel/prelink/port-fixture.py` | `port_fixture.rs` | by hand, when XnuPrelink's fixture changes | yes: 3 frozen cases (50 of 154 functions carried over, 6 ambiguous; again on its own output; a reviewed file for another kernelcache) |
| `prelink lead-between A B [--add [NOTE]] [--repo CHECKOUT]` | `kernel/prelink/lead/between.py` | `lead_between.rs`, `lead.rs` | by hand | yes: 3 frozen cases on the `pc` kernel's collection (a paired block; `--add` where the counts differ; `--add` that adds one record) |
| `prelink lead-imports [--add] [--kext ID] [--repo CHECKOUT]` | `kernel/prelink/lead/imports.py` | `lead_imports.rs`, `lead.rs` | by hand | yes: 4 frozen cases on the `pc` kernel's collection (375 lines for every kext; one kext; `--add`: 2 records written, the same file; again after it) |

```sh
tools/oneios-tool/tests/kernelpy/compare-golden.sh                       # 20 cases: made-up inputs, no Apple file
tools/oneios-tool/tests/prelinkpy/compare-golden.sh                      # 10 cases: the kernelcache alone
tools/oneios-tool/tests/prelinkpy/compare-golden.sh PRELINK_OUT KERNEL   # + 8 cases: the lead tools, on a kernel's collection
#   UPDATE=1: write the goldens from this run
```

**How the goldens were frozen**: at the last state with both implementations, `IMPL=python UPDATE=1` wrote each
golden from the Python scripts, and the same script then ran the commands against it. Result on Linux x86_64,
2026-11-13: `kernelpy` **20 of 20** cases the same, `prelinkpy` **18 of 18** (10 on the kernelcache `349c4692...`,
8 on the collection `ffbe95f7...` of the kernel `13ed0b70...`), and 18 of 18 again with `FULL=1` (llvm-mc's
disassembly lines compared too, into a scratch golden). A case is the command's stdout, its stderr, its status and
the SHA-256 of every file it wrote. `tests/kernelpy/compare-python.sh WORK ENVFILE` ran both side by side on the
real inputs before the retirement (the drivers in a kernel tree, the fixup on a real kernel, the toolchain's `iig`,
this checkout's series): **10 of 10** the same. The `IMPL=python` switch of the compare-golden scripts and
`compare-python.sh` were deleted on 2026-11-21 (no Python is left to run).

What the goldens hold: `kernelpy/golden/cases.txt` is made from made-up inputs only (`oneios-tool debug fixture
hosted-kernel|kdk-pkg`, `tests/kernelpy/fixtures/`: a made-up `iig`, the drivers' list as it was). The `prelinkpy`
goldens are made from Apple's kernelcache and keep **names, addresses, sizes and SHA-256 only**: long outputs are
hashed, `unmapped`'s disassembly is counted, and the code words `lead-between` prints for an unpaired function are
taken out.

Differences that are on purpose:
- A wrong command line ends with clap's message and status 2 (the scripts: their docstring or a traceback, status
  1 or 2). A failure the scripts met with a traceback (a missing file, a name that is paired with nothing, a
  package shorter than a xar header) ends with one line and status 1.
- `drivers`: the list of sources is `drivers/sources.txt` (`UNIVERSE PATH` per line), not a list in the tool: it
  stays with the drivers, and a new driver is one line there. The generators' check that the checkout has
  `drivers/build.py` is a check for `drivers/sources.txt` now.
- `lead-imports`, `lead-between`: `--repo CHECKOUT` names the checkout whose files are read (the scripts took the
  one they lay in). A pair of the matcher without a name (47 data pairs of `ffbe95f7`) is no name; where such a
  target sits in a kext's import table, `lead-imports` stops with a message (the script: a TypeError).
- `series-check` lists the patches that are not in the series by name (the script: in the folder's order).
- `oneios-tool cycle` runs `prelink stubs-check` of its own binary; when stubs are bad its message is the count
  line and the first three bad stubs (it was the output's last four lines, which had lost the count).

**The kernel build with the commands** (`kernel/build-hosted.sh`, `HOSTED_OUT=pyp XNU_FILESET_REFERENCE=1`, from an
empty tree both times, the same tree, Linux):

| | `xnu.macho` (24,744,392 bytes) | `reference.macho` | Time |
|---|---|---|---|
| main `c1223f8` (`hosted-fixup.py`, `drivers/build.py` run by `kernel gen board`) | `fb290c4eddb0a19be0837773ec930a2b22d5d957aa8cea25247a240dd0d93992` | `6e58861659d31353...` | 985 s |
| this branch (the commands; the five kernel scripts deleted) | `0608178d5a727008b2527257a0a6206d3292371ef4f7fa7f59702aafebd6fac4` | `aa0b6dee25949f5f...` | 1168 s |

No two builds of this kernel have one SHA-256 (README "kernel", above). `oneios-tool debug kernel-diff` on the two:
**2,037 bytes differ: 8 in the build's time in XNU's version string, 16 in the link's `LC_UUID`, 2,013 in the values
of the symbol table's `N_OSO` entries; nothing else.** The same for the kernel before the fixup (2,037 bytes) and
for the RELEASE reference (64 bytes: 8, 16 and 40). The ten archive folders are the same files in both builds (183
files, `sha256sum`: 0 differ, `liboneiosdrivers.a`'s 16 objects among them), the build's step logs have the same
names, and `hosted-fixup` printed the same line both times (7 sites, the same addresses). The Linux toolchain's
layout was not rebuilt by these builds (it is shared on the box): `kernel/linux/unixnu-layout.sh` was run apart
into a prefix of its own, and its `iig` is the shared layout's, which `iig-fix.py` had fixed.

Checked on Linux only: everything above. Not run on a Mac: the crate's new modules, `kernel/build-hosted.sh` with
`kernel hosted-fixup`, `kernel/build-macos.sh` with `kernel kdk-headers` (hdiutil and the HEAD request are the
macOS path; ureq follows the redirect as urllib did, not tried), `kernel/prelink/build.sh` (unchanged by this
group: it ran none of these scripts). Nothing Linux-only is used: `std`, `flate2`, `roxmltree`, `lzma-rs`, `ureq`
(rustls), `regex`, `toml`; `llvm-nm` and `llvm-mc` come from `PATH` with Homebrew's keg-only LLVM added, as the
scripts did. `tests/kernelpy/compare-golden.sh` takes its `kdk-headers` cases from the golden on macOS (hdiutil
attaches no made-up image there).

Python the kernel build still runs: other projects' scripts only, run as they are (the list below, "The kernel
build's last Python"). The two inline `python3` blocks of `kernel/build-hosted.sh` that edited its copy of
`board.toml` and the defconfig were ported on 2026-11-21 (below).

### The kernel build's last Python (2026-11-21)

Python is retired from this repository (the owner, 2026-11-21). The kernel's and the runtime's scripts had five
inline `python3` blocks and one script left; each is a command or plain shell now, and the block or script is gone:

| Was | Now | Tests |
|---|---|---|
| `kernel/build-hosted.sh`: the block that put the hosted series last in the device copy's `[kernel] patch_series` | `oneios-tool kernel hosted-series BOARD SERIES` (`hosted_device.rs`) | unit tests that pin the edited text (a multi-line list, a one-line list, the first list only, an empty list as Python wrote it) and the refusal `build-hosted: board.toml has no [kernel] patch_series` |
| its block that put the nine archives in place of the board's own entry and added the defconfig's force-loads and `CONFIG_XNU_NATIVE_LEGACY_DISPLAY=y` | `oneios-tool kernel hosted-archives BOARD DEFCONFIG ENTRY...` (`hosted_device.rs`) | unit tests of both edits and the three refusals; nothing is written when either file is refused (the block wrote `board.toml` before it read the defconfig); a CRLF file is read as Python's text mode read it. `kernel/tests/host.sh` runs both commands on copies of the committed files |
| `kernel/linux/unixnu-layout.sh`: the block that imported UniXNU's `scripts/linux/setup-toolchain.py` for `HOST_PREFIX_H`, `COPYFILE_H` and `HOST_CC` | `oneios-tool kernel host-cc SETUP_TOOLCHAIN CLT CLANG` (`host_cc.rs`): the three constants are read from the file's text (Python's string literals, `''' """ ' "`, `r`/`u`, the escapes), `HOST_CC` is filled in as `str.format` did, `{arch_defs}` from uname's machine as `platform.machine()`; a constant that is not one literal, or is assigned twice, is refused | unit tests on a stand-in file (escapes, a line continuation, `{{}}`, the paths as `pathlib` printed them, x86_64 and aarch64) and on what is refused |
| `kernel/hosted-dev.sh patch`: the block that set the patch's `sha256` in `xnu-inputs.json` | `oneios-tool json set FILE "patches[path=$PATCH].sha256" "\"$sum\""` (the sum: `kernel/lib/host.sh` `sha256`); a patch that is in no record yet is left, as the block left it | - |
| `kernel/patches/oneios-hosted/display/display-capture.py` | `oneios-tool kernel display-capture` (`display_capture.rs`, Linux): the same lines; also reads half-float frames (`display-format=rgba16f`, written to the PNG as sRGB, clamped), which the script refused | unit tests of the hello and flush messages, the PNG (read back: signature, CRCs, IHDR, the rows), the colour sample, half floats; a session against a stand-in xnuhost (a `SOCK_SEQPACKET` socket, the hello with a memfd, two flushes, the close) |
| `runtime/package/test.sh`: the manifest check, the stand-in Mach-O, the build record, the kernel's entry | POSIX shell and `oneios-tool json get\|lines\|set` (the Mach-O header with `printf`) | the 24 tests of `test.sh` |

Compared with the Python on the same inputs before the blocks were deleted (each block run once from `git show`):
the device copy's `board.toml` and `oneios_hosted_defconfig` (the committed files, this checkout's series) **byte for
byte the same**; `host-cc`'s three files on the pinned UniXNU (`62d0b11`) **the same** (also for a CLT path with
`//` and `/./`, which `pathlib` normalised) and the same as `out/toolchain/unixnu`'s, which the block made; `json
set` on a real `xnu-inputs.json` with a stale sum **the same file** as the block's. `display-capture` was not run
beside a boot (no PC boot in this change).

Python that the kernel build still runs, other projects' and pinned (not ours, so not ported): UniXNU's
`./unixnu` driver (`kernel/lib/stage.sh` `unixnu()`) and the scripts it runs from the build tree
(`prepare-xnu-source.py`, which fetches DriverKit headers from GitHub; `build-corecrypto-14.py`,
`build-libpthread-kernel.py`: `kernel/device/board.toml`'s archives), its seal `scripts/seal-source-crypto-kernel.py`
(`kernel/build-hosted.sh`), Droid-VM's `build-droidvm-gpu.py` (`kernel gen gpu`), UniXNU's
`scripts/prepare-storage-headers.py` (`kernel gen storage`), and xnu-linux-toolchain's `iig`. (XnuPrelink's
`emit_prelink.py`, which the OS profile names for UniXNU's own prelink, does not run: the build stops before the
prelink, `--skip-prelink`, and `kernel/prelink/build.sh` is `oneios-tool prelink`.) So `python3` stays a host package of the kernel build (`kernel/build-linux.sh`'s
check, `kernel/linux/setup-toolchain.sh`).
