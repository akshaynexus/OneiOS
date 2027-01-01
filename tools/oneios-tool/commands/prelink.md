# Kernel collection and prelink

[CLI reference](../README.md)

Use `build kernel` for the normal integrated build. These subcommands expose individual prelink steps.

- [prelink](#prelink)
- [prelink build, and the threads (2026-11-15)](#prelink-build-and-the-threads-2026-11-15)

## prelink

`oneios-tool prelink STEP ARGS...`: the steps of `kernel/prelink/build.sh`. They replaced the Python steps
(`kernel/prelink/STEP.py` and XnuPrelink's matcher and emitter), which were **retired on 2026-11-12** after the
comparison below; each step takes the arguments its Python original took and writes the same files, and each
module's header keeps that script's description. `build.sh` runs nothing else (no `PRELINK_IMPL` any more) and
builds the binary when it is missing or stale (`scripts/lib/oneios-tool.sh`).

| Step | Was (Python, retired) | Module |
|---|---|---|
| `roots KERNELCACHE OUT.json [PROFILE.toml]` | `roots.py` | `roots.rs` |
| `hosted KERNELCACHE OUT REPORT.json [--closure FILE] [--x18]` | `hosted.py` | `hosted.rs` (`--x18` starts `llvm-mc`, as Python does; not compared) |
| `native-input IN OUT REPORT.json` | `native-input.py` | `native_input.rs` |
| `merge-reviewed --reviewed F --native K --out F EXTRA...` | `merge-reviewed.py` | `merge_reviewed.rs` (reads the kernel's symbol table itself: no `llvm-nm`) |
| `match KERNELCACHE NATIVE --out MAP [--reference-kernel K] --xnuprelink DIR` | XnuPrelink's `fileset_match.py` (matcher version 8, pin `9b950f2`) | `matcher.rs` over `image.rs` (`kc_image.py`, `fileset_shape.py`) |
| `align`, `kclasses`, `structors`, `vtables` (the Python steps' options) | `align.py`, `kclasses.py`, `structors.py`, `vtables.py` | `align.rs` (+ `pyset.rs`), `kclasses.rs`, `structors.rs`, `vtables.rs` |
| `emit` (emit.py's options) | `emit.py` over XnuPrelink's `fileset_emit.py`, `fileset_layout.py`, `fileset_segmented.py` | `emit.rs`, `layout.rs`, `prelink_xml.rs` |
| `audit` (audit.py's options, `--against` and `--draft` too; exit 1 on a failure) | `audit.py` | `audit.rs` |
| `record --work DIR ... [--repo CHECKOUT] [--no-git] [--oneios-commit C] [--xnuprelink-commit C]` | `record.py` | `record.rs` (the three last options, 2026-11-15: the record's two commits given, or null, without starting `git`: the phone has none) |
| `pin PROFILE` | the `tomllib` one-liner of `build.sh` | prints `[kernel.prelink] kernelcache_sha256` |
| `port --from KC --to KC [--map OUT] [--report OUT] [--record IN=OUT]... [--fields KEY]... [--fields-loose] [--strict]` | new (2026-11-25, ios272) | `port.rs`: carries the address-keyed records (pairs, stubs, the reviewed files, the class layouts, the display record) from one kernelcache build to another (24A446 to 24B156), every check read again from TO's bytes; header of the file and kernel/prelink/README.md "Another build". Since 2026-11-25 also a data object named by its content (the one TO object that points to the same C string at the same offset: the `vnop_*_desc` objects). Not a step of `build.sh`: run by hand once per new build |
| `build --kernel K --kernelcache C --profile P --reviewed F [--more-reviewed F]... --pairs F --stubs F --xnuprelink DIR [--reference K] --out DIR [--repo DIR] [--no-git] [--remove-work]` | the whole of `kernel/prelink/build.sh` (new, 2026-11-15) | `build.rs`: every step in this process, for the phone and `serve` ("prelink build", below) |

`prelink classes` refuses a class argument with a space in it (2026-11-25): a list passed as one word (zsh does not
split an unquoted `$LIST`) was looked up as one name and recorded as "no static initializer" under the first class.

What the Rust steps still read from the matcher folder (`--xnuprelink`: `external/XnuPrelink`, or the OneOS app's
`kb/match`): its reviewed fixtures (`fixtures/fileset-*-symbols.json`), nothing else; a folder without one is refused
(`not-found`). The matcher signature is the SHA-256 of `oneios-prelink matcher <MATCHER_VERSION>`, a NUL, then
each fixture's file name, a NUL and its bytes, in name order. It is written into `match.map.json` and checked by
`emit`: it says which matcher rules and fixtures a map follows. Until 2026-11-22 it was XnuPrelink's own
signature, over its Python sources (`fileset_match.py`, `kc_image.py`, `fileset_shape.py`) too, which only kept it
equal to Python's; the app shipped those three files for that alone. The change moves only the signature: the same
kernel, kernelcache and fixtures give the same `kernel.kc` (checked 2026-11-22, below).
`matcher.rs` and `emit.rs` are ports of the pin `9b950f2`; when the pin moves, the port must follow, and the
comparison below shows a drift.

Hand-written here, and why (the library rule): the Mach-O reader (`image.rs`: the chains' walk order, the kernel
collection pointer formats 7 and 8 and fileset file offsets; `object` and `goblin` read none of the three),
CPython's `set` order and `random.sample` (`pyset.rs`: kept on 2026-11-21, when Python's bytes were let go
elsewhere, because the order is the matcher's and align's rule, not a layout: `pair_metaclass_vtables` takes the first
qualifying site in that order, and `align`'s holdout sample is drawn from a list made by iterating a set; another order
gives other pairs; no library has them; the generator is the `rand_mt` crate), and the prelink information's XML
writer (`prelink_xml.rs`: the kernel's `OSUnserializeXML` knows `&lt;`, `&gt;` and `&amp;` only, and the `plist`
crate's writer also writes `&quot;` and `&apos;`, which 24A446's strings need; reading is the `plist` crate). Libraries: `indexmap` (Python's dict order), `md-5`, `sha2`, `hmac` (the FIPS seals), `rand_mt`,
`plist`, `toml`, `base64`, `memchr`, `rayon` (the per-function scan, the audit's per-kext scan).

The comparison today is with a recorded run of the Rust chain (`tests/prelink/golden/`: per kernel, the name,
size and SHA-256 of every file a step writes and the SHA-256 of every step's stdout; no Apple bytes):

```sh
scripts/image/kernel-inputs.sh 'profiles/ios-27.0.1-iPhone18,2.toml'      # out/kernel-inputs/24A446/kernelcache.macho
KERNEL=<runtime 0.1.13>/kernel/xnu.macho XNUPRELINK=external/Droid-VM-UniXNU/kits/XnuPrelink \
  tools/oneios-tool/tests/prelink/compare-golden.sh     # 35 hashes; without KERNEL: roots and hosted only, 10 hashes
```

A golden exists for the kernelcache alone (`kernelcache.txt`) and for the released kernel (`326e2144...`, the
`kernel/xnu.macho` of the runtime package v0.1.13, from the release `kernel-xnu-...-703a6b34e73f`, no reference;
`kernel.kc` `276aadac...`, `c961e687...` since 2026-11-25: `prelink roots` leaves com.apple.driver.AppleSPU and the four
kexts that link it out, which changed select, the binds, the draft, emit, audit, record and `kernel.kc`, not the
pairing steps' files; recorded again then, 35 of 35 the same on a second run. `kernelcache.txt` is not in git:
the `.gitignore` rule `kernelcache*`, which keeps Apple's files out, takes it too, so each checkout records its own
with `UPDATE=1` and no KERNEL: 10 of 10 the same on a second run, 2026-11-25); for any other kernel the script says there is none and exits 3 (`UPDATE=1` records
that run instead). In the JSON records and the stdout the work folder, the commit of `kernel.kc.build.json` and
the folders of absolute input paths are taken out before hashing; the matcher folder's commit stays, so the
golden's `XNUPRELINK` is the kit at `b74ed7c` (another folder changes `kernel.kc.build.json` only). Both were
recorded on 2026-11-22 with the fixtures-only matcher signature: 35 of 35 and 10 of 10 the same on a second run,
and the binary before that change gives the same 10 for the kernelcache alone. Until then the goldens were the
Python chain's frozen output for two Linux-built kernels (`13ed0b70...`, `399f50fa...`; 40 of 40 each on
2026-11-12, after the Python steps were deleted); those kernels are gone and the goldens held Python's matcher
signature, so they were removed.

The signature change itself (2026-11-22), checked with `prelink build` on that kernel and the kernelcache, the binary
before it with the kit (Python sources and fixtures) and the binary after it with a folder of the fixtures alone:
`kernel.kc` the same (96,206,848 bytes, `276aadac...`), audit 0 failures both times, and every other file the same
once the out folder is taken out, but for `matcher_signature` (`b4a694e2...` before, `a3552ce4...` after) and
`match.key` (which also holds the binary's own SHA-256). The binary before refuses the fixtures-only folder.

**The comparison that froze them** (`tests/prelink/compare-python.sh` at commit `306b0a4`, the last with both
implementations):

Both chains run side by side, each step with the same arguments into the side's own folder, each side reading its
own earlier outputs; stdout, the exit status and every file written are compared with `cmp` (in the three records
that carry their folder's path, the path is taken out first). Result on Linux x86_64, 2026-11-12, kernelcache
`349c4692...`, the Linux-built kernel `13ed0b70...` with its reference `ac72f98d...` ("pc"); the box had a load of
7 from another agent's qemu boot (4 CPUs), so the times are loaded times:

| Step | Same | Python | Rust |
|---|---|---|---|
| `roots` with the profile, and without | yes (2) | 0.85 s, 0.33 s | 0.12 s, 0.11 s |
| `hosted --closure`, and over every kext | yes (2) | 6.1 s, 6.9 s | 1.4 s, 1.3 s |
| `native-input` of the kernel, and of the reference | yes (2) | 0.28 s, 0.21 s | 0.05 s, 0.02 s |
| `merge-reviewed` (161 records added) | yes | 0.30 s | 0.02 s |
| `match` with the reference (`match.map.json`: 11,458 of 21,793 functions, 540 data) | yes | 102.0 s | 5.4 s |
| `align` by the kernel's own order (480 pairs), by the reference's (24) | yes (2) | 18.5 s, 10.0 s | 1.8 s, 1.0 s |
| `kclasses` (157 classes), `structors` (233 pairs), `vtables` (587) | yes (3) | 4.6 s, 1.0 s, 2.2 s | 0.6 s, 0.7 s, 0.5 s |
| `emit` (`kernel.kc`, `kernel.kc.prelink.json`) | yes | 24.7 s | 2.2 s |
| `audit` (2,711 paired, 93 on the stub, 9 data unpaired, 0 failures), and with `--against` and `--draft` | yes (2) | 6.7 s, 8.8 s | 1.2 s, 1.9 s |
| `record` | yes | 0.78 s | 0.98 s |
| the chain | `kernel.kc` `ffbe95f7...` from both; `stubs-check.py`: 666 good | 194 s | 19 s |

The same on the second tree ("pc2", kernel `399f50fa...`, the pc tree's reference): every step the same,
`kernel.kc` `cdd98e7e...` from both, 666 good stubs; Python 159 s, Rust 17 s.
`PRELINK_IMPL=rust kernel/prelink/build.sh` on the pc kernel: 14 s (Python, on the less loaded box: 125 s); its
`kernel.kc`, `kernel.kc.hashes`, `kernel.kc.binds.json` and `kernel.kc.prelink.json` are the Python build's bytes,
and `kernel.kc.build.json` differs in the commit it records (`tools.oneios`) and nothing else.

Not compared: `hosted --x18` (minutes in Python), `align --explain` (a debugging print), an audit with failures
(none exists: both lists agree with both kernels), a Mac-built kernel (the Mac's `eae11352`: not on this box).

The rules now live in the Rust modules only (`roots.rs`: the hardware provider classes and the kexts left out by
hand; `matcher.rs`, `emit.rs`, `layout.rs`: XnuPrelink's at pin `9b950f2`). A change of a rule changes the outputs
and so the goldens: regenerate them with `UPDATE=1` in the same commit and say why.

### prelink build, and the threads (2026-11-15)

`oneios-tool prelink build` is `kernel/prelink/build.sh` in one process: the phone has no bash, and `oneios-tool
serve` starts no program (its `prelink` request is this). The steps, their arguments and their files are
build.sh's; `stubs-check` is added before `kernel.kc` is put in place, and `X18=1` is left out (it starts
`llvm-mc`). `OUT/work` holds the steps' files as build.sh leaves them (`--remove-work` removes it at the end; `serve`
does unless the request says `keep_work`), and `OUT` gets `kernel.kc`, `kernel.kc.hashes`, `kernel.kc.build.json`,
`kernel.kc.prelink.json` and `kernel.kc.binds.json` only after the audit and the stub check passed. `build.sh` itself
is unchanged and still runs one step after the other.

```sh
oneios-tool prelink build --kernel out/kernel/current-hosted/xnu.macho --kernelcache out/kernel-inputs/24A446/kernelcache.macho \
  --profile kernel/unixnu/profiles/os/ios-27.0.1-24A446/profile.toml --reviewed kernel/prelink/reviewed-24A446-v54.json \
  --more-reviewed kernel/prelink/lead/reviewed-lead-24A446-v54.json ... --pairs kernel/prelink/pairs-24A446.json \
  --stubs kernel/prelink/stubs-24A446.json --xnuprelink external/XnuPrelink [--reference REFERENCE] --out out/kernel/24A446
KERNEL=out/kernel/current-hosted-pc/xnu.macho REFERENCE=out/kernel/current-hosted-pc/reference.macho \
  tools/oneios-tool/tests/prelink/compare-build.sh        # build.sh, `prelink build` (one thread and all) and serve's `prelink`: every file
```

What runs in threads:
- **Steps that wait for nothing of each other run at the same time** (`prelink build` only): `native-input` and
  `merge-reviewed` beside `roots` and `hosted`; the two `align` beside `kclasses` and `structors`; `audit`,
  `stubs-check`, `record` and the hash list. `match`, `vtables` and `emit` run alone. Each step is still its own
  command with its own files, so the files are build.sh's; the steps' one-line reports may come in another order.
- **The per-kext work** of two steps (in `build.sh` too): `hosted` reads each kext's code for its rewrites and
  privileged instructions in every thread, then writes the rewrites in the kexts' order (the loop that did both
  one kext after the other is still there: it runs for `--x18`, and when two kexts share code or a rewrite falls
  on a load command, which is checked); `emit` searches each kext's code for its inline data pools and scans it
  for its branches and address pairs in every thread, then rebinds kext by kext in the kernelcache's order, as
  before (the rebinding allocates stubs and counts as it goes: its order is the output's).
- Between steps, and between the kexts of `hosted` and `emit`, a request of `serve` can be stopped.

Measured on the Linux PC (4 CPUs; other agents' builds were running, so each run had a CPU weight of its own),
kernelcache `349c4692...`, the Linux-built kernel `13ed0b70...` with its reference:

| Way | Wall | CPU | `kernel.kc` |
|---|---|---|---|
| the fifteen steps and `stubs-check` one after the other, the binary before this change | 13.17 s | | `ffbe95f7...` |
| the same, this binary (the kexts' scans of `hosted` and `emit` in threads) | 12.77 s | | the same; `hosted` 0.98 s before, 0.83 s after |
| `kernel/prelink/build.sh`, this binary (with the hash list; best of 3) | 13.71 s | 102% | the same |
| `prelink build --jobs 1` (best of 3) | 14.84 s | 96% | the same |
| **`prelink build`** (4 threads; best of 3) | **11.65 s** | 122% | the same |
| `serve`'s `prelink` request (4 threads; best of 3) | 11.23 s | 124% | the same |

`prelink build` with one thread is a second slower than build.sh: it hashes its inputs for the pairing's key with
the tool's own SHA-256 (this binary alone is 93 MB; build.sh uses `sha256sum`, which is nearly twice as fast on
that CPU) and adds `stubs-check`. With its independent steps at the same time it is 1.2 times as fast as build.sh
and 1.3 times as fast as itself with one thread.

**The same output:** `kernel.kc` is `ffbe95f7...` every way (the binary before this change, build.sh with this
one, `prelink build` with one thread and with all, and `serve`'s request); `compare-build.sh` compares
24 files of each way with build.sh's (`kernel.kc`, its hash list, the three records, and the 19 work files), byte
for byte: `ALL THE SAME` (in the four records that carry their folder's path the path is taken out first; the
record's two commits are null in `serve`, which starts no `git`). The work folder of the binary before this change
and of this one, step after step: 19 files the same (`kernelcache.hosted.macho` `6b1a938f...`, `hosted.json`,
`kernel.kc.prelink.json` and `kernel.kc.binds.json` among them).
`tests/prelink/compare-golden.sh` (every step against the frozen output of the Python steps) gives the same with
the binary before this change and with this one: 37 of 40 hashes are the golden's, and three files of the same
sizes are not (`match.map.json`, `kernel.kc.prelink.json`, `kernel.kc.build.json`: the three that carry the
matcher signature). The box's XnuPrelink checkout is at commit `b74ed7c7`, not at the pin the golden was frozen
with; **that this is the cause is a guess, not checked** (the checkout the golden was made with is gone from the
box).

**Where the time is.** The steps' CPU time, one after the other: `match` 3.9 s, `emit` 2.0 s, `align` 1.2 s and
0.9 s, `audit` 1.2 s, `record` 0.9 s, `hosted` 0.7 s, `kclasses`, `structors` and `vtables` 0.4 to 0.5 s each
(13.2 s wall for the fifteen runs). The kexts' scans are a small part of `hosted` and of `emit` (`hosted`: 0.98 s
before, 0.83 s after; `emit`: no change), so the threads gain little there; most of each step is serial work on
the whole kernelcache, which each step reads and parses again. What is left: [todo_rust.md](../todo_rust.md) section 9.
**Not run on the phone.**
