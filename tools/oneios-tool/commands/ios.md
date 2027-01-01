# Guest toolchain and test helpers

[CLI reference](../README.md)

Use `ios` for guest artifacts and `debug` for test fixtures and comparisons.

- [ios: the iOS user-space toolchain's steps (2026-11-21)](#ios-the-ios-user-space-toolchains-steps-2026-11-21)
- [debug: the tests' helpers](#debug-the-tests-helpers)

## ios: the iOS user-space toolchain's steps (2026-11-21)

`oneios-tool ios` (crate `crates/oneios-ios`) is what `scripts/ios/{ios-sign,macho-check,make-tbds}.py`,
`userland/metal/shim/codesign` and the three inline Python blocks of `userland/metal/build.sh` did, until 2026-11-21
(the owner retired Python from the repository). The toolchain itself (clang, ld64, the SDK) is docs/building.md
section 9. `ios tbds` defaults to `out/image/24B156/systemos.img` when it must extract a cache;
it reuses `out/ios27-cache` if present and keeps existing stubs in `out/ios27-tbd`. For another guest
build, supply its own `--cache` and a separate `--out` directory, then select it with `IOS_TBD`.
Changing `--image` alone does not replace an existing cache or stub tree.

```sh
oneios-tool ios sign [--identifier ID] [--entitlements PLIST] [--json] FILE...   # ad hoc, in place; CDHASH ARCH pages=4096 ID FILE
oneios-tool ios macho-check [--tbd DIR | --sdk] [--local DYLIB]... [--arch A] FILE...  # will it load in the guest? exit 1 if not
oneios-tool ios tbds [--cache DIR] [--image systemos.img] [--out DIR] [NAME...]   # the guest's .tbd stubs (out/ios27-tbd; an arm64 cache, iOS 16.5's, gives arm64-ios stubs)
oneios-tool ios tbd-diff [--a-listed] [--show N] A B                            # two stub trees, by what the linker reads
oneios-tool ios codesign ARGS...                         # `codesign` for the Metal build's scripts (shim/codesign runs it)
oneios-tool ios metal-stage-edit ROOT HOOKS JOBS KNOWS [--rt]   # userland/metal/build.sh stage: the staged copy's changes (since 2026-11-23 also: m2v-spare-command-pools.patch and m2v-idle-memory.patch in the bridge's list; since 2026-11-25 the shader fixes 90101, 90102 and their switch 90110 after them, on unless oneios-m2v-shader-fix=0 (since 2026-11-25), then m2v-compile-deadline.patch; turnip-idle-bo-cache.patch and turnip-submit-split.patch in the Mesa list; the camera edits of the frontend (since 2026-11-25 also NativeMetal 3c46b5e: the rebuilt compute function kept until the reflection is read); the command pool and GPU memory rows' calls in the plug-in; with --rt, METAL_RUNTIME=rt: the plug-in script links userland/metal/rt's bridge and does not build the old one)
oneios-tool ios metal-record ROOT BUNDLE RECORD HOOKS TARGET   # build.sh finish: NativeAdrenoMetal.build.json
oneios-tool ios bundle-record ROOT BUNDLE RECORD TARGET [NAME[=COMMIT]...]   # package.sh 3c: an A56 bundle's build record (CDHashes, pins)
oneios-tool image a56-gpu-place --stage STAGE --out DIR   # the app at Update the kernel: an iOS 16.5 set's kernel.kc.gpuaddon, owner-trust.json, manifest.json
oneios-tool image patches [--stage DIR]   # the app's status screen: whether the FairPlay / Apple ID / SAPD pieces are
                                            #  applied to the staged set (default stage /data/local/tmp/oneios): one
                                            #  `@@PATCH <id> <applied|missing|unknown> <detail>` line per item (kernel,
                                            #  kernel-fairplay, kernel-service-addon, kernel-sapd-inject,
                                            #  kernel-appleid-compat, addon, shim-appleid, shim-activation, shim-location,
                                            #  shim-fairplay, sapd-service, sapd-mescal, sapd-assets, corefp-kit, conf,
                                            #  boot), then `@@PATCHES done: N items, A applied, M missing, U unknown`;
                                            #  `@@PATCHES error: WHY` (exit 1) for an unreadable stage, exit 3 for a wrong
                                            #  command line. Reads only: the kernel image in 1 MiB chunks, the add-on in
                                            #  play (image/kernel.kc.gpuaddon, else the runtime's), the set's manifest and
                                            #  owner trust, the three config files xnuhost reads (image/xnuhost.conf,
                                            #  image/overlay/userland/xnuhost.conf, config/xnuhost.conf, in that order;
                                            #  the `conf` item names the file a kill-switch came from) and the newest
                                            #  session log. The same row also flags sheng-gpu-addon=0 and an image
                                            #  sidecar or overlay prepared with --disable-sapd.
oneios-tool image addon-merge --stage STAGE --out DIR [--replace]   # the app, on the phone: the staged runtime's boot add-on
                                            #  (runtime/kernel/<build>/gpuaddon, else runtime/kernel/gpuaddon) reaches an
                                            #  image set that already has its own kernel.kc.gpuaddon: every member the
                                            #  sidecar lacks is added, a member both hold differently is refused by name
                                            #  (--replace takes the runtime's newer members instead: a runtime update's
                                            #  plug-ins win over the sidecar's stale ones);
                                            #  DIR/kernel.kc.gpuaddon, DIR/owner-trust.json, DIR/manifest.json, then
                                            #  `@@ADDON placed: kernel.kc.gpuaddon SHA BYTES; owner-trust.json SHA;
                                            #  manifest.json SHA`; `@@ADDON none: WHY` (exit 0, DIR empty);
                                            #  `@@ADDON error: WHY` (exit 1); usage exit 3
oneios-tool image sapd-place --stage STAGE --out DIR --kit KITDIR
                                            #  the app, on the phone: the SAPD service add-on from an out/sapd-shaped
                                            #  KITDIR (sapd-ios, the four Apple asset files, the six dylibs, the signed
                                            #  arm64e oneios-init), built by oneios-sapd's own verification and add-on
                                            #  builder, with addons/libhakios-store.dylib added to its addons/. A set
                                            #  with its own kernel.kc.gpuaddon keeps it as the base; a set without one
                                            #  starts from the staged runtime's add-on (runtime/kernel/<build>/gpuaddon,
                                            #  else runtime/kernel/gpuaddon, xnuhost's oneios-target rule), so the
                                            #  runtime's plug-ins keep reaching the guest; the same
                                            #  three files in DIR and `@@SAPD placed: ...` / `@@SAPD none: WHY` (exit 0) /
                                            #  `@@SAPD error: WHY` (exit 1, also for a staged runtime add-on that cannot
                                            #  be read); usage exit 3
oneios-tool ios gpuaddon BUNDLE OUTPUT [--gl GLBUNDLE]   # build.sh addon: the kernel.kc.gpuaddon sidecar (NGPUADD2); addons/NativeAdrenoMetal.bundle, or addons/OneiOSRadeonMetal.bundle for a folder of that name (the A56, userland/metal-amd); --gl: the A56's OneiOSRadeonGL.bundle beside it (userland/metal-amd/gl)
oneios-tool ios addon OUTPUT [--metal BUNDLE] [--camera DIR] [--gl GLBUNDLE] [--compat DIR]   # the boot addon with the Metal and/or the capture plug-in, the A56's OpenGL ES, and/or the signed compatibility companions (`build guest compat`), plus OUTPUT.cdhashes (hosted 0031, 0090)
oneios-tool ios addon OUTPUT --merge STAGED.gpuaddon --camera DIR --replace   # rebuild one component of a staged addon: the files given replace the same paths (--camera: all of camera/), the rest (Metal, compat shims, sapd, inject dylibs, services) is kept; without --replace a duplicate path is refused (2026-12-06)
# Local SAPD preflight rejects incomplete kits; public release validation does not install SAPD.
oneios-tool ios check-release-addons STAGE --source REPO  # read-only archive, CDHash and kernel provenance verification
oneios-tool build guest compat [--out DIR]   # compile and sign the four in-tree compatibility companions (Apple ID, activation, location, and the FairPlay fallback) into DIR (default: `out/compat`) with `ios sign` (fallback `ldid -S`) and verify each arm64e Mach-O + CDHash
```

| Command | Was | Needs | Compared with the script (Linux PC, 2026-11-21) |
|---|---|---|---|
| `sign` | `scripts/ios/ios-sign.py` | cctools' `codesign_allocate` (as before: it makes the room) | 96 of 96 byte for byte: 24 made-up files (an executable, a dylib, a bundle, a 300 KB file; three identifier lengths; with and without entitlements), each signed and signed again, their `--json` records and lines; `userland/helpers/build.sh`'s five helpers byte for byte |
| `macho-check` | `scripts/ios/macho-check.py` | nothing (the script ran `llvm-nm`, `llvm-objdump` and needed PyYAML) | 11 of 11 reports line for line (with `--local`, `--sdk`, an unsigned file, a missing stub, the Metal bundle's two binaries); the one changed text: an unsigned file's hint names `oneios-tool ios sign`. 0.3 s for all 11 |
| `tbds` | `scripts/ios/make-tbds.py` over `ipsw dyld tbd` | nothing: the cache with oneios-sym's reader, each image's export trie read here, the cache's folder copied out of `systemos.img` with the APFS reader of `image apfs-copy` when `out/ios27-cache` is missing | 24A446 (4696 images): 4723 stubs in 4.5 s (about 6 minutes before). `tbd-diff --a-listed out/ios27-tbd NEW`: every exported name of every file the same; 4705 files equal in full, 18 differ only in that the documents of re-exported libraries copied into a file now list their own re-exported libraries (as those libraries' own stubs do). Without `--a-listed`: `ipsw` also listed 1,338,142 Objective-C classes and ivars that the images do not export (from their metadata; nothing can bind to them). Versions are `LC_ID_DYLIB`'s (CoreFoundation 5027.0.69; `ipsw` wrote 5027). `hello` and a bundle linked against each set bind the same symbols to the same libraries; `macho-check` gives the same 11 reports with either set |
| `codesign` | `userland/metal/shim/codesign` (Python) | `sign` | the four forms the base's scripts use; `--display` reads what `image tweaks cdhash` reads (the shim read it with roottweak's `macho.py`) |
| `metal-stage-edit` | build.sh `stage`'s inline Python | nothing | on copies of the pinned Droid-VM-UniXNU and NativeMetal trees, with and without the clang-23 warning: the same staged tree (`diff -r`) and the same lines; a hooks file of another revision is refused with the same message |
| `metal-record` | build.sh `finish`'s inline Python | scripts/ios/env.sh's variables | the same record and lines on the bundle in `out/userland`, but for its `check` text (`ios macho-check`) |
| `gpuaddon` | build.sh `addon`'s inline Python | nothing | the same sidecar byte for byte (12,286,344 bytes, 5 files: flate2's zlib-rs writes zlib's level 9 stream). Since 2026-11-24 a bundle folder named `OneiOSRadeonMetal.bundle` (the Galaxy A56's plug-in, `userland/metal-amd`) keeps its name: `addons/OneiOSRadeonMetal.bundle/...` and `addons/OneiOSRadeonMetal.publish`; any other folder is `NativeAdrenoMetal` as before (unit test `the_a56_bundle_keeps_its_name_in_the_sidecar`). Since 2026-11-25 `--gl OneiOSRadeonGL.bundle` (also `ios addon --gl`) adds the A56's OpenGL ES after it: `addons/OneiOSRadeonGL.bundle/...`, no marker; a GL bundle given as the Metal one, or another folder as `--gl`, is refused (unit test `the_a56_gl_bundle_goes_beside_the_metal_plugin`) |
| `addon` | nothing (new, 2026-11-23) | `image tweaks cdhash`'s Mach-O reader (oneios-tweaks) | new: its Metal part is `gpuaddon`'s byte for byte (unit test); the capture plug-in goes to `camera/MediaCapture/H9ISP.mediacapture`, which hosted 0090 mounts; `--compat DIR` (since 2026-12-07) packs the required three signed compatibility companions and the FairPlay fallback when available from `build guest compat` (`addons/liboneios-{appleid,activation,location}.dylib`, mode `0755`, each verified signed via `oneios-tweaks::macho::describe`, refusing missing or unsigned files); `OUTPUT.cdhashes` has one `CDHASH NAME` line for each Mach-O file in it, for `phone addon` and release `kernel/gpuaddon.cdhashes`. `userland/camera/build.sh` makes `H9ISP.gpuaddon` with it |

`tbds` writes TBD v4 as the 24A446 stubs were laid out (one item per line); weak definitions and thread-local
variables in their own lists (the `ipsw` stubs had them in `symbols`), an Objective-C class in `objc-classes` when
both its class and metaclass are exported. `macho-check` reads TBD v4 with its own reader of the YAML part TBD uses
(`tbd.rs`: the 705 stubs of the iPhoneOS 26.5 SDK and every stub `tbds` writes); a TBD v5 (JSON) is refused.
Tests: 13 unit tests (DER integers and lengths as Python wrote them, the entitlements' DER, the TBD reader on an
SDK-shaped file, the writer's layout, the export trie, the links, versions, the Metal address replacement, a sidecar
read back) and 3 integration tests: `tests/synthetic.rs` (the signature of a made-up executable, without and with
entitlements, is the SHA-256 and CDHash `ios-sign.py`'s `signature()` gave for the same file; `macho-check` against
stubs written by the writer: bound, weak, local, flat, unexported and unstubbed symbols) and `tests/tbds.rs` (a
made-up split cache: the whole file of an image that re-exports another, the link, the record, an existing stub
kept, a name that is not there). Not run on a Mac (the Python ran there on 2026-11-12: docs/building.md section 9).

## debug: the tests' helpers

`oneios-tool debug NAME` (crate `crates/oneios-testkit`): what the comparison scripts under `tests/` need beside
the tool itself. Five of them were Python scripts beside their tests until 2026-11-13 (CLAUDE.md: no new Python);
each module has the script's name and description, takes what it took and prints what it printed.

| Command | Was | Used by | The same as the script |
|---|---|---|---|
| `debug kcmap members\|forward\|own ...` | `tests/ksym/kcmap.py` | `ksym-make-log`, `ksym-compare` (the test's own reader of a collection, apart from the tool's) | stdout and status of the three subcommands on the `pc` and `pc2` pairs, and of a wrong command line: 7 of 7 |
| `debug ksym-make-log KC KERNEL [--expect FILE]` | `tests/ksym/make-log.py` | `tests/ksym/compare.sh` | the log and the expect list, byte for byte, on both pairs: 4 of 4 |
| `debug ksym-compare --tool ... --kc ... --kernel ... --log ... --ref ... --index ...` | `tests/ksym/compare.py` | `tests/ksym/compare.sh` | `compare.sh` on the `pc` pair before and after: the same output line for line (the scratch folder's name and the times aside), 57 `same` lines, 31,605 of 31,605 addresses twice, `PASS` |
| `debug kernel-diff A.macho B.macho` | `tests/kernelgen/kernel-diff.py` | the check of two kernel builds ("kernel", below) | stdout and status on three pairs (two kernels of other sources, a kernel with itself, two sizes): 3 of 3 |
| `debug mkstream KIND [MIB DATA]` | `tests/phone/mkstream.py` | `tests/phone/sparse-compare.sh` | the SHA-256 of every stream (`runs`, `tail`, `zero`, `empty`, `lastbyte`, `dense`, `phone 64 8`, `phone 300 40`, `phone 4096 280`) and the status of a wrong kind: 10 of 10; `sparse-compare.sh` before and after: 35 `ok` lines, the same output |
| `debug stub-kc OUT GOOD BAD [NOTE]` | new | `tests/cycle/run.sh`, `tests/prelinkpy` | a made-up kernel collection for `prelink stubs-check` |
| `debug mkapfs OUT.img NAME=FOLDER... [--stale-block0]` | `tests/ioslog/mkapfs.py` (2026-11-21) | `tests/ioslog/compare.sh`; the code, `tests/support/mkapfs.rs`, is included by the tests of `oneios-image` (`apfs_files`, `apfs_copy`, `apfs_checkpoints`) and `oneios-tool` (`ioslog_checkpoints`), which ran the script | the image byte for byte, the line and the status: 6 of 6 cases (one volume of 1,003 files, two links and a file in two extents; three volumes with an empty one and `--stale-block0` twice; an empty volume; a non-ASCII name refused, status 1); a wrong command line ends with status 1 and another usage text; apfs-fuse reads the Rust image as its folder (`diff -r`) |
| `debug mkapk OUT.apk CERT.der [TEXT]` | `tests/app/mkapk.py` (2026-11-21) | `tests/app/run.sh` | 3 of 3 the same bytes but the 8 of the zip's DOS time stamp (the script wrote the time it ran, the command 1980-01-01, so two runs are the same) |
| `debug ioslog-filters TOOL SOURCE REF.csv WORK` | `tests/ioslog/filters.py` (2026-11-21) | `tests/ioslog/compare.sh` step 8 | stdout and status on a made-up 400-row reference (quoted commas, a message over two lines, text outside ASCII, two boots) with a stand-in tool, twice (with and without a failing `--grep`): 14 of 14 lines and the status the same. Not run on Mandiant's archives (not on this box) |
| `debug sym-make-log DSC_DIR OUT.log [--slide HEX] [--stacks N] [--seed N]`, `debug sym-cases WORK LOG...` | `tests/sym/make-log.py` and the address-set block of `tests/sym/compare-golden.sh` (2026-11-21) | `tests/sym/compare-golden.sh` | on the 24A446 cache: 4 of 4 logs the same after the version line (which names the command now), the same stdout and status, both errors status 1; the 12 set files the same; `compare-golden.sh` with them: **18 of 18** sets the same as the frozen golden (so the argument hashes, and the addresses drawn, are the script's) |
| `debug mktar [--format pax\|gnu] OUT < SPEC` | new (2026-11-21): the tar `userland/tests/test_helpers.py`'s `seed()` wrote with Python's tarfile | `userland/tests/host.sh` (the oneios-seed cases) | 16 of 16 archives byte for byte with `seed()` (8 cases, pax and GNU: long names, modes, owners, xattrs, `..`, `/abs`, a file under a link, a hard link, a cut archive) |
| `debug holes FILE [--map]` | new (2026-11-21): an inline block of `tests/phone/sparse-compare.sh` | `tests/phone/sparse-compare.sh` | the length, the blocks after an fsync, the SEEK_DATA/SEEK_HOLE regions; a unit test |
| `debug fixture guest-bundle\|guest-dylib\|guest-execute\|apple-dylib OUT` | new (2026-11-24) | `runtime/package/test.sh` part 5; `signed_macho` in `crates/oneios-testkit/src/fixture.rs` is the fixture of `oneios-package`'s lib/guest/ tests | made-up signed arm64e Mach-Os for iOS 27 (ad hoc bundle, library, executable; one library not ad hoc and `com.apple.*`): what the runtime package takes under `lib/guest/` and what it refuses. `oneios-tweaks`' macho reader reads their CDHash back (the tests) |

The sample of `ksym-compare` and the streams of `mkstream` are the ones the Python helpers drew: `pyrandom.rs` is
CPython's `random.Random` on the `rand_mt` crate's MT19937 (`random`, `getrandbits(32)`, `randrange`, `choice`,
`choices`, `randbytes`; a unit test holds six values of CPython 3.14). The strings that named the scripts name the
commands now (`3. ksym-make-log's list`, `kcmap with the segment's move`, the stand-in log's version line), so a
stand-in log is not byte for byte the one `make-log.py` wrote; the 24 comparisons above were made before that change.

No Python is left under `tests/` of the image, phone, app, cycle, ioslog, log and sym areas since 2026-11-21: the
helpers above, `tests/phone/sparsewrite.py` (the frozen original of `phone sparse-write`; `sparse-compare.sh` now
checks the copies against the stream itself and GNU `cp --sparse=always`'s copy, and reads the file system with
`debug holes`), `tests/image/parity.py`, `tests/image/compare-python.sh`, `tests/imagepy/` and
`tests/tweakspy/compare-python.sh` (the comparisons with the deleted Python tools; their results stay below) are
gone, and the inline `python3` of `tests/phone/lib.sh`, `run.sh`, `tests/cycle/run.sh` and `tests/log/run.sh` is
`oneios-tool json` and shell. `tests/compare-python.sh` is `tests/compare-all.sh` (its two Python parts, `parity`
and `image`, are gone).
