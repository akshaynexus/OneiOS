# Packages, archive inputs and image hooks

[CLI reference](../README.md)

Keep Apple inputs and derived files outside Git and release packages.

- [package: the runtime package's Apple-file check (group 3 of the Python retirement, 2026-11-13)](#package-the-runtime-packages-apple-file-check-group-3-of-the-python-retirement-2026-11-13)
- [image and remotezip: the IPSW, the AEA header and the archive (group 3, 2026-11-13)](#image-and-remotezip-the-ipsw-the-aea-header-and-the-archive-group-3-2026-11-13)
- [image tweaks: the root tweaks and the userland hook (group 4 of the Python retirement, 2026-11-21)](#image-tweaks-the-root-tweaks-and-the-userland-hook-group-4-of-the-python-retirement-2026-11-21)
- [The comparison](#the-comparison)

## package: the runtime package's Apple-file check (group 3 of the Python retirement, 2026-11-13)

`oneios-tool package check|manifest|archive` (crate `crates/oneios-package`, module `pack.rs`): what
`runtime/package/pack.py` did for `runtime/package.sh`, with the script's three commands and arguments. **The
script is retired** (deleted; its output frozen in `tests/packagepy/golden/cases.txt`), `runtime/package.sh` runs
the command (it finds or builds the binary: `scripts/lib/oneios-tool.sh`), and CI builds the tool before the host
tests and the package (`.github/scripts/setup-build.sh`: a current stable Rust, then `cargo build --release`; both
workflows run that script).

| Command | Does | Exit status |
|---|---|---|
| `package check STAGE` | refuses Apple files and anything the OneOS fork's unpacker rejects | 3 with `package: refused: ...` on stderr; 1 for a file that cannot be read |
| `package manifest STAGE VERSION GIT_COMMIT GIT_DIRTY MIN_FORK PLACEHOLDER` | the same check, then `STAGE/runtime.json` (every file's size, SHA-256 and mode, set to 0755 or 0644) | 3 also without an executable `bin/xnuhost` |
| `package archive STAGE MEMBERS MTIME OUT.tar` | the ustar archive of the listed files, owner 0:0, one time (where `tar` is not GNU tar) | 3 for a member that is no regular file |

**It refuses exactly what the script refused.** Every rule, in the script's order, with the script's message:

- By path: a link or special file; a path segment outside `[A-Za-z0-9_][A-Za-z0-9._+-]*`. These are found for the
  whole stage before any name or content is looked at; a folder's own entries come before its folders (`os.walk`
  with sorted names).
- By content, whatever the name: every Mach-O magic (thin and fat, both widths, both byte orders); an Image4
  container (a DER sequence with `IM4P`, `IMG4`, `IM4M` or `IM4R` in its first 24 bytes); `AEA1`; a UDIF trailer
  (`koly` 512 bytes before the end, or at the start); `dyld`, and `NXSB` at offset 0 or 32.
- A Mach-O is accepted only as the kernel that `kernel/` built: 64-bit little-endian, arm64, `MH_EXECUTE`, with
  `NAME.build.json` beside it that says `builder` `oneios-kernel`, the file's SHA-256, `kernelcache_kexts_added`
  and `prelinked` both `false` (the JSON value, nothing else), `apple_binary_inputs` and `restricted_sources` both
  `[]`, and a `build_id`. A kernel collection (`MH_FILESET`) is refused with or without a record; a second kernel
  is refused.
- Under `lib/guest/` (since 2026-11-24, not a rule of the script): a Mach-O is accepted only as our own iOS plug-in,
  a thin arm64 `MH_DYLIB` or `MH_BUNDLE`, signed ad hoc for iOS (`oneios-tweaks`' macho reader) with an identifier
  that is not `com.apple.*`; a file of `NAME.bundle/` must have the CDHash `NAME.build.json` beside the bundle
  lists for it under `files`. `lib/guest/NativeAdrenoMetal.bundle` must hold `NativeAdrenoMetal` and `oneios-target`,
  with `lib/guest/NativeAdrenoMetal.build.json` of the same `target`; `lib/guest/camera/H9ISP.mediacapture` only with
  that bundle. `package manifest` names them in runtime.json as `metal` and `camera` (null without them). Another iOS
  build's plug-ins in `lib/guest/<build>/` (named after the bundle's build, only beside the default's) are listed with the
  default's in `metals` and `cameras` (2026-11-25). Another build's kernel at `kernel/<build>/xnu.macho` (the build its
  record's `profile` names, only beside `kernel/xnu.macho`, one per profile) is listed with the default in `kernels`, each
  entry `kernel`'s plus `build`; `kernel` stays the default's. The current release defaults to 24B156 at `kernel/` and `lib/guest/`;
  24A446 remains available under their `24A446/` subdirectories. Read `runtime.json` rather than assuming
  the same default for an older archive. Tests: `pack_tests.rs`
  `another_builds_kernel_is_listed_in_kernels`, `a_second_target_is_listed_beside_the_default`.
- By name (lower case, 19 patterns): `kernelcache*`, `*cryptex*`, `*.ipsw`, `*.dmg`, `*.aea`, `*.img`, `*.simg`,
  `*.erofs`, `*.im4p`, `*.img4`, `*.im4m`, `*.kc`, `*.trustcache`, `buildmanifest.plist`, `restore.plist`, `*.shsh*`,
  `dyld_shared_cache*`, `*.kext`, `*.dext`.

```sh
tools/oneios-tool/tests/packagepy/compare-golden.sh     # 91 cases against pack.py's frozen output (made-up stages)
runtime/package/test.sh                                 # 29 tests of the whole runtime/package.sh (needs the NDK; part 5, METAL_DIR and CAMERA_DIR, needs external/metal2vulkan and mesa-droidvm for the licence texts)
cargo test -p oneios-package                            # 9 tests: every rule and its message (3 of them lib/guest/'s, on debug fixture's signed Mach-Os)
```

Result on Linux x86_64, 2026-11-13: the golden was written with `IMPL=python UPDATE=1` from `pack.py`, then the
command ran against it: **91 of 91 cases the same** (80 with status 3, 11 with status 0): 24 names, 14
contents, 29 Mach-O and kernel-record cases, 10 paths, links and a pipe, 4 orders of two refusals, 6 manifests (the bytes of
`runtime.json` three times, the modes it sets) and 4 archives (the tar's bytes: Python's `tarfile` in
`USTAR_FORMAT`, a name of 126 bytes split into the prefix field). `runtime/package/test.sh` before and after: **19
of 19, the same output** line for line (its lines carry each refusal's message).

Differences that are on purpose: where the script ended with a Python traceback and status 1 (a file that is a
Mach-O magic and under 16 bytes; a record that is JSON but no object), the command refuses with a message and
status 3: no package either way. The text after `unreadable build record:` is this parser's, not Python's. A wrong
command line: clap's message and status 2 (the script: its docstring, status 1).

`pack.rs` uses `oneios-common`'s `json` (serde_json: `runtime.json` with an indent of 2), `pyrepr` (the values in
the messages) and the `tar` crate's `Builder` (ustar; a name too long for ustar as a GNU long name; since 2026-11-21:
the archive is no longer Python tarfile's bytes, so the 4 archive cases of the comparison above are history). Checked on Linux
only; nothing Linux-only is used (`std::os::unix` for modes and links, as macOS has them). On macOS
`runtime/package.sh` takes `package archive` instead of GNU tar: that path was compared with `pack.py archive` here
(the 4 archive cases), not run on a Mac.

## image and remotezip: the IPSW, the AEA header and the archive (group 3, 2026-11-13)

The six subcommands that `oneios-tool image` still handed to `scripts/image/imagetool.py` are its own now, and
`scripts/fetch/remotezip.py` is `oneios-tool remotezip`. **No script calls `imagetool.py` any more**:
`oneios-tool build image`, `oneios-tool image verify`, `kernel-inputs.sh` and `oneios-tool build fetch` run
the Rust implementation directly (`IMAGETOOL_IMPL` is gone; the old image and APFS shell builders are retired). `imagetool.py`,
`remotezip.py` (which it imported) and `scripts/image/tests/` (its own tests) were left in place, unused, until the
owner decided: **deleted on 2026-11-21** (no Python of ours in the repository), with the comparisons that ran them
(`tests/imagepy/compare-python.sh`, `tests/image/parity.py`, `tests/image/compare-python.sh`). The commands and
results below are the record of that comparison.

| Command | Was | Module (`crates/oneios-image/src`) | Same output |
|---|---|---|---|
| `remotezip ls\|cat\|get\|head SOURCE ...` | `scripts/fetch/remotezip.py` | `remotezip.rs` | yes: 9 cases on a stand-in IPSW; 3 unit tests (the list and the fetch, a resumed fetch, a chunk marked done that is not: `test_image.py`'s `RemoteZipTest`) |
| `image check-ipsw PROFILE [--source S]` | `imagetool.py check-ipsw` | `ipsw.rs` | yes: 7 cases; **the real IPSW over HTTP** (12.7 GB, a ZIP64 directory): the same 16 lines |
| `image fetch PROFILE INDIR [-j N] [--only ROLES] [--source S]` | `imagetool.py fetch` | `ipsw.rs` | yes: 6 cases (`inputs.json` and every fetched file the same); four small members of the real IPSW over HTTP: the same output, files and `inputs.json` |
| `image record-plain INDIR ROLE PLAIN` | `imagetool.py record-plain` | `ipsw.rs` | yes: 1 case |
| `image aea-info FILE` | `imagetool.py aea-info` | `aea.rs` | yes: 2 cases |
| `image pack SETDIR OUT.tar.zst` | `imagetool.py pack` | `archive.rs` | yes until 2026-11-21: the archive of a stand-in set was the Python tool's byte for byte; since then the `tar` crate's `Builder` writes it (same members and order, ustar headers, two zero blocks at the end) |
| `image verify SET.tar.zst` | `imagetool.py verify` of an archive | `archive.rs` | yes: the good archive, and 8 refusals with imagetool.py's message each |

What ran (deleted since): `tests/imagepy/compare-python.sh` (25 cases, both tools side by side on one stand-in
IPSW), `cargo test -p oneios-image` (33 tests; `archive_tests.rs` ran imagetool.py beside the port where it was
there), `tests/image/parity.py` (the nine older subcommands: 138 cases), `scripts/image/tests/run.sh`
(imagetool.py's own tests, 23, build.sh among them).

Result on Linux x86_64, 2026-11-13: `compare-python.sh` **25 of 25** (stdout, the last line of stderr, the status and
every file left, per case); `cargo test -p oneios-image` 33 pass, where the port's archive and each of `verify`'s
refusals (a sidecar hash of another archive, a first file that is not the manifest, a file twice, files missing, a
file that is not listed, a changed file, an empty tar, a file that is no zstd stream) are compared with
`imagetool.py`'s on the same files; `parity.py` 138 of 138; `scripts/image/tests/run.sh` 23 of 23 with `build.sh`
on the CLI; `scripts/image/kernel-inputs.sh` on the real members: the same `kernelcache.macho` (`349c4692...`),
`devicetree.bin` and `SHA256SUMS` as before. **Not rerun: a full `scripts/image/build.sh` on the real inputs** (the
nine subcommands it uses were compared byte for byte on the real set and in two full builds in the earlier rounds,
"image" above; `pack` of the real 17 GB set was not run with either tool here).

`remotezip`'s connection rule is the script's: each address of the host gets at most 5 s, and an address family
that failed is tried last from then on (ureq's resolver hook tries the addresses and hands over the one that
answered). On this box (no IPv6 route; Apple's CDN answers AAAA first) the first request waits 10 s on two IPv6
addresses, as the script does, and every later one goes to IPv4 at once: `check-ipsw` 10 s (Python 12 s). The
script gave the last address the whole request timeout; here it gets 5 s too.

Differences that are on purpose: where the scripts ended with a traceback (a file that is no ZIP, `record-plain`
of a role that was not fetched, a wrong command line of `remotezip`), the commands end with one line and status 1.
The ZIP directory is read by 70 lines of our own (the end record, its ZIP64 form, the entries: two range
requests), not by the `zip` crate: the members' own headers are read only for the members that are fetched.
Libraries: `ureq`, `flate2`, `crc32fast`, `regex`, `plist` (the BuildManifest), `tar` (reading the archive), the
`zstd` program for the archive as in the script. `HTTP(S)_PROXY` is not read (urllib did).

Checked on Linux only. Not run on a Mac: these modules, `oneios-tool build fetch` and `oneios-tool build image`
(the macOS APFS seed path needs macOS and root; its Linux refusal is tested).

**`scripts/serve/rangeserve.py` is `oneios-tool rangeserve DIR PORT`** (`rangeserve.rs`; retired, `scripts/serve/serve-image.sh`
starts the command): `tests/servepy/compare-golden.sh` asks 31 requests of the server with curl (whole files, a HEAD,
ranges of every form, ranges a file does not have, the names that are not served) and compares the status, the
headers that matter and the body's SHA-256 with the script's frozen answers: **31 of 31** the same; 2 unit tests. Not
compared: the `Server` and `Date` headers and the page of a 404 (Python's own). One difference: a `bytes=-N` range of an
empty file is 416 (the script answered 206 with no bytes). Not run through a tunnel, and not on a Mac.

**Not ported in this round** (group 3's rest): `scripts/ios/{ios-sign,macho-check,make-tbds}.py`. Ported on
2026-11-21 as `oneios-tool ios` and deleted ("ios", above).

## image tweaks: the root tweaks and the userland hook (group 4 of the Python retirement, 2026-11-21)

The owner agreed to the port on 2026-11-21 (the phone must make the whole image itself). Crate `crates/oneios-tweaks`,
the port of `userland/roottweak` (1643 lines) and `userland/image-hook`. The Python stayed in place as the frozen
original until the comparison below was done; **the owner retired it on 2026-11-21** (no Python of ours in the
repository): `userland/roottweak`, `userland/tweak`, `userland/image-hook`, `userland/tests/test_roottweak.py` and
`fakeroot.py`, build.sh's `--python-hook` and `tests/tweakspy/compare-python.sh` are deleted.

```sh
oneios-tool image tweaks apply --root OS_TREE --data DATA --out OUT [--layout sealed|rw] [roottweak apply's options]
oneios-tool image tweaks apply --root-image os.img [--root-volume N|NAME] --data DATA --out OUT ...   # no mount (sealed only)
oneios-tool image tweaks hook [--repo DIR] [--config DIR]    # hook API 1 from ONEIOS_* (docs/image-format.md 6)
oneios-tool image tweaks daemons [--group NAME] [--no-group NAME] [--keep LABEL] [--config DIR]
oneios-tool image tweaks cdhash FILE...
oneios-tool image tweaks boot-check --data DATA_VOLUME [--root OS_TREE] [--ignore-owner]
```

`image tweaks cdhash` reads `platform` and `minos` from `LC_BUILD_VERSION`.
For older iOS binaries, `LC_VERSION_MIN_IPHONEOS` supplies the deployment
target. A modern build command takes precedence in either order.

`apply`'s options are `roottweak apply`'s (`--group`, `--no-group`, `--keep`, `--disable`, `--scale 2|3`, `--build`,
`--any-version`, `--helpers`, `--metal-plugin`, `--metal-plugin-unchecked`, `--metal-client`, `--camera-plugin`,
`--camera-most-compatible`, `--appos`, `--no-setup|migration|watchdogs|awake|coreanimation`, `--lighter-visuals`, `--plain-keybag`,
`--keep-recover-on-crash`, `--config`), a later one over an earlier one as argparse has it. `hook` reads what
`image-hook` reads (`ONEIOS_HOOK_API` 1, `ONEIOS_OS_ROOT`, `ONEIOS_DATA`, `ONEIOS_OVERLAY`, `ONEIOS_OWNERS`,
`ONEIOS_INFO`, `ONEIOS_BUILD`, `ONEIOS_SCALE`, `ONEIOS_HELPERS`, `ONEIOS_METAL_PLUGIN`, `ONEIOS_CAMERA_PLUGIN`,
`ONEIOS_ROOTTWEAK_ARGS` split as `shlex.split` does), and one more: `ONEIOS_OS_IMAGE`, the OS volume's raw image
instead of a mount. `--repo DIR` gives image-hook's defaults (`DIR/out/userland/{helpers,NativeAdrenoMetal.bundle,camera}`)
and `DIR/userland/config`; without it the three config files built into the binary are read (the phone has no
checkout). `scripts/image/build.sh` runs `hook --repo ROOT` by default since 2026-11-21 (`--python-hook`, which ran
`userland/image-hook` instead, went with it the same day).

The library (`serve`'s `tweaks`, the image build on the phone): `oneios_tweaks::run_hook(&Hook) -> anyhow::Result<HookDone>`
(`src/hook.rs`: the fields are the hook's variables; `HookDone` has the summary that becomes the manifest's
`tweaks.info`), `oneios_tweaks::apply(&Apply)`, `bootcheck::check`, `macho::describe`. An error that is a wrong input
is `oneios_tweaks::Refused` (roottweak's `TreeError` and `ConfigError`); a stop of the request is `job::Stop`.

**The files.** Until 2026-11-21 every file was the Python's byte for byte (plistlib's writers by hand, Python's
JSON layout); the owner let that go on 2026-11-21:

- the property lists are read and written by the `plist` crate (`src/plist.rs` converts to and from its `Value`):
  binary (`bplist00`, which Apple's CoreFoundation and launchd read) or XML, whichever the file was; a dictionary's
  keys sorted when written, so the same value gives the same bytes; an XML date cut to the second (Apple's XML date
  has no fraction). The reader keeps the file's key order (the launchd cache's first job of a label wins). What
  went: plistlib's object order and scalar sharing, `repr(float)` in `<real>`, its base64 lines, and the refusal of
  a binary list that shares a container (it was there only because plistlib would write such a container once).
- the JSON by serde_json (oneios-common's `json`: an indent of 2 where it was 2, compact where it had no indent),
  the report's words as tweaks.py's.
- written as `NAME.part` and renamed (the trees' files too); a stop leaves no part (`job::temp`).

**On the phone.** No program is started (no `git`, no mount: `os_image` reads the OS volume in place), every tree
write asks `job::check()` and counts its bytes (`job::count`); as root the owners are set on the files as well.
Only the OS volume is read: the Python never reads SystemOS or App either.

### The comparison

`tests/tweakspy/compare-python.sh` (deleted with the Python on 2026-11-21) ran both sides on copies of the same stand-in inputs (the Python tests' `fakeroot.py`: a root, signed stand-in Mach-Os,
a Metal bundle with its build record, a camera plug-in, an App cryptex, a staged app): the status, standard
output, standard error's last line without the tool's name, every file of the trees, OUT, the owners and the
summary (type, mode, link target, SHA-256). **33 of 33 the same** (2026-11-21, Linux): the sealed layout with
every option, a second run, property lists of every type already in the Data tree (dates to the microsecond and
in 1601 and 4001, data, big and negative integers, text outside ASCII, nested and empty containers; binary and
XML), the rw layout, 20F66's xnuhost.conf, eight refusals, the hook five ways (with oneios-seed, the plug-in and its
record, a record that does not match, no bundle, API 2), `daemons`, `cdhash`, `boot-check` three ways. The script
was checked to see a difference (an extra option on one side: 4 lines).

On the real 24A446 inputs (2026-11-21, Linux; inputs/24A446, the Metal bundle of out/userland placed, no helpers,
no camera): `scripts/image/build.sh --no-pack --python-hook` against `scripts/image/build.sh --no-pack`:

| File | Python hook | Rust hook |
|---|---|---|
| `data.seed` (1,267,793,920 bytes) | `27ec4e10d773d4e68ee0007a50e31430dc67b79e84b793a37b48e5f469242ac8` | the same |
| `overlay/userland/boot-contract.json` | `b1b3b85f0f90ff3447ec7119f7824f9873ed96a79a329e7e0efb866b64da82e5` | the same |
| `overlay/userland/owner-trust.json` | `2e2823c28531d9675b51ebedb28db7210a0af9b9220803fc5d1ebf7f0a74b986` | the same |
| `overlay/userland/report.json` | `9cd5fe42acda832a569c67f31a098107b06c9c95e7653239dc7c19fc1dafb74d` | the same |
| `overlay/userland/report.txt` | `7d0d621c9210f5be7477f1634858bb1cb9c6b1e2c77079d67f0266a5264dcb4a` | the same |
| `overlay/userland/tweaks.manifest.json` | `a62d5d802a47acb36b260354680086fbcf4132bd38470999c2c699237bab5a90` | the same |
| `overlay/userland/xnuhost.conf` | `f916ca688219e3240fdf9aee0ab4140b32aa628665a43a3bd30ac90dd99c3200` | the same |
| `manifest.json` | `b60fa9f8...` | `bdb1cca6...`: differs only in the hook's record, by design: `tweaks.hook` (`oneios-tool image tweaks`), `hook_sha256` (the tool's binary), `dirty`, `info.tool` |

The images, the trust files and `kernel.kc` are the inputs, the same on both sides. 142 jobs disabled, the plug-in
placed (2 CDHashes). The OS volume read from `os.img` (`ONEIOS_OS_IMAGE`) instead of apfs-fuse's mount: the same
seed (`27ec4e10...` again), owner rules, summary, report and overlay.

**build.sh's record of the hook without Python** (2026-11-21). build.sh wrote the manifest's `tweaks` record
(`hook`, `hook_sha256`, `commit`, `dirty`, `info`) with an inline Python block; it is `oneios-tool json set` and
shell now (`relpath` for a `--hook FILE`, `sha256sum` or `shasum`), and `--seed apfs`'s edit of `seed.json` is
`json set --string ... format apfs-raw`. The two writers on the same inputs: 10 of 10 records the same (the built-in
hook, a hook in the checkout, one outside it, a path with `..`, each with an empty and a full summary). On 24A446's
real inputs with one binary (HEAD's, built in a clean worktree): HEAD's build.sh (the Python block) against this
one: all 21 files the same, `data.seed` `27ec4e10...`, the overlay as in the table, and `manifest.json` the same
but for `tweaks.commit` (another agent committed between the two runs; each run records `git rev-parse HEAD`).
The binary of the shared checkout at that time, which had another agent's uncommitted changes of `oneios-image`,
`oneios-tweaks` and `oneios-common` in it, gave another seed (`5406d527...`, 1,265,063,424 bytes) and another
`tweaks.manifest.json` (`deacce95...`): those changes (the `tar` and `plist` crates in place of the Python-byte writers, the owner's decision: todo_rust.md section 11), not build.sh's.

Tests: `cargo test -p oneios-tweaks`: the 38 cases of `userland/tests/test_roottweak.py` (deleted 2026-11-21;
`tests/roottweak.rs`, each named after the case it ports, on a Rust port of `fakeroot.py`) and 3 unit tests (property lists written and read back, Apple's binary `.GlobalPreferences.plist` among them; shlex); `tests/serve.rs` `tweaks_writes_what_the_hook_command_writes` (the request's files are the command's, byte for byte;
its refusals; `bye`'s children 0).

Different by design: the messages start with `oneios-tool image tweaks:` instead of `roottweak:`; an input Python
ends with a traceback for (a non-string `CFBundleExecutable`, a dictionary key that is not a string) is refused
with a message; a wrong command line ends with clap's usage (status 2, as argparse's).

Not done: **a run on the phone** (as root under `serve`); the Mac (nothing was built or run there).
