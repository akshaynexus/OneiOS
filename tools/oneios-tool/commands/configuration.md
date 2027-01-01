# Libraries, catalogs and settings

[CLI reference](../README.md)

Use `phone conf` for an installed session and `conf` for offline image settings.

- [The rule for libraries](#the-rule-for-libraries)
- [json: a JSON file read or changed from a shell script (2026-11-21)](#json-a-json-file-read-or-changed-from-a-shell-script-2026-11-21)
- [devices: the supported OneiOS host phones (2026-12-03)](#devices-the-supported-oneios-host-phones-2026-12-03)
- [checks: hardware-check catalog and classifier (2026-12-07)](#checks-hardware-check-catalog-and-classifier-2026-12-07)
- [switches and conf: xnuhost's switches and an image's xnuhost.conf (2026-11-25)](#switches-and-conf-xnuhosts-switches-and-an-images-xnuhostconf-2026-11-25)

## The rule for libraries

Use a maintained library for every format and every generic job. A part stays hand-written only where no library
exists or where ours is measured to be faster; each such part says why in its module comment.

| Crate | Used for |
|---|---|
| `macos-unifiedlogs` 0.8.0 (Mandiant, Apache-2.0; git commit `3d5b27a`, pinned in `Cargo.lock`) | all decoding of the unified log: tracev3, timesync, uuidtext, shared-cache strings, message formatting. crates.io has 0.7.0 only, whose API has no lazy messages and no loading of string files by UUID, so the dependency names the commit |
| `clap` 4 (derive) | every tool's command line. Each crate defines its arguments (`Cli` or `Command`); `crates/oneios-tool/src/main.rs` puts them under one command, so `oneios-tool --help` and `oneios-tool TOOL --help` list everything |
| `csv`, `serde_json`, `chrono`, `uuid`, `regex` | `ioslog`'s CSV and JSON lines (the same crates `unifiedlog_iterator` writes them with), times, `--grep` |
| `tracing-subscriber` | `ioslog -v`: the decoder's warnings on stderr |
| `simple_asn1`, `lzfse_rust`, `lzvn-core` 0.1.3 (Apache-2.0) | `image im4p`: the IM4P container (DER) and its LZFSE payload; the LZFSE and LZVN kinds of compressed APFS files. `lzvn-core` stops at the raw LZVN end opcode and accepts APFS's trailing block padding |
| `aes` 0.8, `ctr` 0.9, `hkdf` 0.12, `hmac` 0.12 (RustCrypto, on `sha2` 0.10 with its `asm`) | `image aea-decrypt`: the AEA archive's key schedule (HKDF-SHA256), its MACs (HMAC-SHA256) and AES-256-CTR |
| `hpke` 0.12 (rozbb/rust-hpke, features `alloc`, `p256`), `p256` 0.13 (`pkcs8`, `pem`) | `image aea-decrypt`: the archive key out of Apple's key service's answer (RFC 9180 base mode, DHKEM(P-256, HKDF-SHA256), AES-256-GCM), the service's PKCS#8 PEM key. 0.12, not 0.15: the same RustCrypto generation as the crates above (one AES, SHA-2 and HMAC in the binary, not two) |
| `plist` | `image tweaks`: every property list the root tweaks read and write, binary and XML (`oneios-tweaks/src/plist.rs`: the crate's reader and writers, since 2026-11-21); `prelink roots` and `emit`: reading the kernelcache's `__PRELINK_INFO` (written back by hand: below) |
| `toml` | the kernel profile; `image profile`: the build profile |
| `indexmap`, `md-5`, `hmac`, `rand_mt`, `memchr` | `prelink`: Python's dict order, the matcher's function digests, the collection's FIPS seals, `random.Random`'s generator for `align`, the search for the kexts' inline pools |
| `tar` 0.4 (`Builder`, `Header`, `Archive`) | every tar the tools write and read: `data.seed`'s headers (`Builder` into a buffer: ustar, a pax extended header for an entry's xattrs, GNU long names; the files' contents are written at their offsets in parallel, `seed.rs`), the image archive (`image pack`) and the runtime package's tar (`package`), since 2026-11-21 |
| `serde_json`, `serde` | every JSON file the tools read and write: `oneios-common/src/json.rs` is serde_json's parser and its pretty (an indent of N spaces) or compact writer, since 2026-11-21 |
| `base64`, `percent-encoding` | the seed's xattr values and their pax keys (`base64.b64encode`, `urllib.parse.quote`) |
| `flate2` (`zlib-rs`) | `phone pull-data`, `phone sparse-write --gunzip`: the gzip stream of the phone's busybox; the zlib kinds of compressed APFS files. The backend is `zlib-rs` (pure Rust), the fastest of the three on the Data store's stream ("The sparse copy") |
| `zbitmap` 0.1 (MIT, github.com/valentinogrande/zbitmap) | LZBITMAP, the compression of most files of iOS 27's OS volumes (decmpfs kinds 13 and 14). A young crate: its output is checked against apfs-fuse on every compressed file of the two images |
| `apk-info-zip` 1.1 (Apache-2.0, github.com/delvinru/apk-info) | `app`: an APK's signing certificates (schemes v1 to v3.x) |
| `sha2` (`asm`), `rayon`, `memmap2`, `libc`, `anyhow` | hashing (the hash lists are `sha2` and `std::io::Write`), parallel work, file maps, `copy_file_range` (`image`, `sym`, `log`) |
| `object` 0.37 | `sym kernel`: all Mach-O reading. The collection's header and load commands (`LC_FILESET_ENTRY`, each member's `LC_SEGMENT_64`s and `LC_SYMTAB`, read at the member's offset with `MachHeader64::parse` and `load_commands`: the crate has no fileset type of its own), `xnu.macho`'s symbols, sections and UUID, its debug map (`ObjectMap`: the `N_OSO` and `N_FUN` stabs), archives of object files |
| `addr2line` 0.25 with its `loader` (on `gimli` 0.32; `cpp_demangle`, `rustc-demangle`) | `sym kernel`: all DWARF reading. `Loader::find_frames` gives function, file, line and the inlined frames of an address, from `xnu.macho`'s own DWARF, a dSYM, or the object files of the debug map; C++ names are demangled by `cpp_demangle` |

Hand-written, and why:

| Part | Why |
|---|---|
| The APFS reader (`crates/oneios-image/src/apfs.rs`, `apfs/files.rs`) | no maintained Rust crate reads iOS's sealed volumes, or any volume of a container but the first (`apfs` 0.4.1: neither; `apfs-core`: stubs; checked 2026-11-12, [todo_rust.md](../todo_rust.md)). apfs-fuse is GPL, Linux only in practice, and needs FUSE: it is an optional second backend (`--apfs fuse`), run as a program. The decoders of compressed files are all libraries |
| `ioslog`'s choice of files, filters, text output, checks (`crates/oneios-ioslog`, 950 lines) | this project's own; everything that decodes a log file is the library's |
| `oneios-common/src/json.rs`: the value type | an object keeps the order its keys were set or read in (records and reports read in a fixed order) without serde_json's `preserve_order` feature, which must stay off (below). It is serde_json's `Serialize` and `Deserialize` of that tree; nothing of the text is written by hand |
| The prelink information's XML (`oneios-prelink/src/prelink_xml.rs`, 70 lines) | the kernel reads `__PRELINK_INFO` with `OSUnserializeXML`, which knows `&lt;`, `&gt;` and `&amp;` only; the `plist` crate writes `"` and `'` as `&quot;` and `&apos;` (quick-xml's `escape`), and 24A446's own prelink information has such strings (`<string>"Copyright ...`): the kernel would refuse the whole list. Reading is the `plist` crate |
| `oneios-image`: Python's `repr` and messages (`py.rs`, `oneios-common/src/pyrepr.rs`) | the words of the messages, which tests and the app's logs match; no file is written with them |
| `oneios-image/src/hashes.rs` | one read pass feeds the whole-file SHA-256 and the chunk hashes (1.9 to 2.9 times Python on the Mac); the list itself is a 32-byte header and the digests, written with `std::io::Write` |
| `oneios-sym`'s index | the project's own on-disk index: answers in 3 to 10 ms where `dsc.py` takes 0.03 to 53 s |
| `oneios-log` | xnuhost's own log format |
| `oneios-ksym`: the index (`index.rs`), the walk that fills it (`dwarf.rs`: which addresses, in how many threads, the runs of equal answers), the panic block's reader (`panic.rs`), the search for the member and segment of an address | the project's own on-disk index, as `sym`'s: a later call takes 4 to 10 ms and reads none of the 93 MB collection, the kernel or its 1,070 object files, and stays right when a kernel build replaces them. Everything the index holds is read by `object` and `addr2line`. Three things the libraries leave open are done by hand, each in a few lines: an object file's time is compared with its `N_OSO` stab's (`addr2line`'s loader reads a rebuilt file as it is), instruction sections are found by their flags (`object` knows `__TEXT,__text` only), and `_block_invoke` names are demangled as LLVM writes them |

`serde_json`'s `preserve_order` feature must not be enabled by any crate of this workspace: Cargo gives one set of
features to the whole binary, and with it macos-unifiedlogs writes the keys of a decoded state dump in insertion
order where its own `unifiedlog_iterator` writes them sorted (found by `tests/ioslog/compare.sh`: one line of 1,012,281
differed).

## json: a JSON file read or changed from a shell script (2026-11-21)

`oneios-tool json` (crate `crates/oneios-json`) is what the shell scripts use where they had an inline
`python3 -c 'import json ...'` (Python is retired from this repository: CLAUDE.md).

```sh
oneios-tool json get [--json] [--default TEXT] FILE|- PATH   # the value(s): a string as it is, else compact JSON; exit 1 when none
oneios-tool json lines [--missing TEXT] FILE|- PATH FIELD... # per element of the array at PATH: the fields, tab-separated
oneios-tool json len FILE|- PATH                             # elements, keys or bytes
oneios-tool json set [--string] FILE PATH VALUE              # set (or add the last key); the file is written again
oneios-tool json check FILE|-...                             # exit 1 when one is not JSON
# PATH: segments joined by '.': a key, an index (0, 1, ...), or KEY[FIELD=TEXT] (the elements of the array KEY
# whose FIELD is TEXT). '' or '.' is the whole document. e.g.
oneios-tool json get runtime.json kernel.build_id
oneios-tool json set out/k/xnu-inputs.json "patches[path=$PATCH].sha256" "\"$sum\""
```

An edited file keeps its keys' order and is written as Python's `json.dump(..., indent=2)` wrote it (two spaces,
non-ASCII as `\uXXXX`, a newline at the end), so a file the scripts edited before reads the same. Tests: 4 unit
tests (paths, selectors, the written bytes against `json.dumps`' for the same edits).

## devices: the supported OneiOS host phones (2026-12-03)

`oneios-tool phone status` reports `host: automatic (untested), engine=ikernel metal=required`
when the model and codename are known but have no matching row. This reports the required
session mode. Verify actual acceleration in the session log. Automatic profiles do not appear
in `devices --json` and never inherit another phone's tested status from a shared SoC.

The named `galaxy-s22` (SCG13) and `redmagic-11-pro-plus` (NX809J) rows
require iKernel and hardware Metal. Their `tested` and `takeover` flags
remain false pending boots of the named profiles. Their `images` lists contain
only `24C69` and `24B156`. See the
[S22](../../../docs/s22.md) and [REDMAGIC](../../../docs/redmagic.md) reports.

`oneios-tool devices` (crate `crates/oneios-phone`, `devices.rs`) prints the OneiOS host table — the phones xnuhost
knows, from `runtime/bridges/hw/host_device.rs` (the source of truth; `crates/oneios-phone/src/host.rs` mirrors it and
`table_matches_the_bridges` keeps them in sync) — so the OneOS app's device-support check can read the host-device list
instead of a hardcoded app list. `runtime/package.sh` writes it as a runtime package's `lib/devices.json` (step 1e),
beside `lib/switches.json`; a phone added to the host table is in the manifest with no other change.

```
oneios-tool devices [--json] [--runtime DIR]   # --json the manifest ({devices: [...]}), else a human table
```

`devices --json` is `{"devices": [{"name", "label", "models": [...], "devices": [...], "socs": [...], "platforms": [...],
"takeover", "tested", "note", "images": [...]}], "images": [...]}`, one object per host row plus the image-build catalog.
For the two native profiles, `exact_models` replaces the prefix list and
`requires_metal` is true. An empty `models` list keeps older apps on automatic detection.
OneOS reads the manifest with `OneiosSystem.hostDevicesOf`. For exact matches it checks
the model, device, SoC, board platform and any required `soc_manufacturer` (QTI for NX809J).
See `the_manifest_lists_every_host_row` in `devices.rs`.

## checks: hardware-check catalog and classifier (2026-12-07)

`oneios-tool checks` (crate `crates/oneios-phone`, `checks.rs`) owns the 14 hardware-check definitions and their
tool-specific stdout classifier (`bridgectl`, `gpuctl`, `displayctl`, `brightctl`, `camctl`), so OneOS does not
duplicate tool output parsers in Kotlin.

```sh
oneios-tool checks --json                                     # catalog written to lib/checks.json
oneios-tool checks classify <id> --exit N [--kv] < tool.log   # outcome/line/hint (JSON or key=value)
oneios-tool checks classify <id> --timeout S [--kv] < tool.log
oneios-tool checks classify <id> --missing TOOL [--kv]
```

`oneios-tool log summary <LOG> --json` and `oneios-tool serve`'s `log-summary` command (`crates/oneios-log`,
`app_summary.rs`) provide the structured session-log summary (`stage`, `stages`, `panic`, `deaths`, `end`,
`summary_lines`) for the OneOS app, and `oneios-serve` (`plain.rs`) attaches `plain_title` and `plain_line` to
`refused`/`failed` events.
The `vulkan_frame` field records direct Vulkan scanout in the latest boot. A missing or false field
leaves the renderer unknown, including on iKernel sessions with a hosted `gpu=2d` profile.

**The committed copy at the repo root** (2026-12-03): `devices.json` is the same manifest, committed at the repo root
so the OneOS app can fetch it from
`https://raw.githubusercontent.com/akshaynexus/OneiOS/main/devices.json` before any runtime is staged (its resolution
order: this fetch, the app's last-good cached copy, the staged runtime's `lib/devices.json`, the built-in app list).
It is generated, never edited by hand: `devices.rs`'s
`the_committed_devices_json_matches_the_table` (`cargo test -p oneios-phone`) fails with the refresh command when the
host table moved and the commit was not refreshed —

```
cargo run --release --manifest-path tools/oneios-tool/Cargo.toml -- devices --json > devices.json
```

— and the refreshed file is committed in the same commit as the host-table change. `runtime/package.sh` still writes
`lib/devices.json` from the tree's own tool (step 1e), so a runtime package always carries its own tree's table; the
committed copy is for the app's fetch alone.

## switches and conf: xnuhost's switches and an image's xnuhost.conf (2026-11-25)

`oneios-tool switches` and `oneios-tool conf` (crate `crates/oneios-conf`) are what the OneOS app's Switches screen
runs as root from the staged runtime's `bin/oneios-tool`. The editor matches line findings to the exact draft
and uses the staged catalog for repair choices. The tool checks the complete file before a normal save.

**One source:** the catalog is `runtime/switches` (crate `oneios-switches`, a member of `runtime/`'s workspace and a
path dependency here): every switch of [docs/switches.md](../../../docs/switches.md) with its rule, default, off value,
group, title, help and phone state, and every other key of xnuhost.conf with its rule. xnuhost's own `switches:` line
is made from the same table, and `runtime/xnuhost/src/config/tests.rs` `the_catalog` fails when they disagree: a key
xnuhost's parser takes that the catalog lacks (or the other way), a switch whose rule takes another value than the
parser does, a key whose rule takes a value the parser refuses, a choice whose words are not its type's, the
catalog's number readers against xh-core's. A new switch is a row there, in the commit that adds it.

```sh
oneios-tool switches [--json] [--runtime DIR]        # the catalog (DIR/lib/switches.json with --runtime)
oneios-tool conf show FILE [--json] [--runtime DIR]  # the file as xnuhost reads it
oneios-tool conf check FILE [--json] [--runtime DIR] # its errors and unknown keys; exit 1 with an error
oneios-tool conf lint FILE [--json] [--runtime DIR]  # alias for check
oneios-tool conf fix FILE NAME=VALUE... [--json] [--runtime DIR]
oneios-tool conf set FILE NAME=VALUE... [--json] [--runtime DIR]
oneios-tool conf unset FILE NAME... [--json] [--runtime DIR]
oneios-tool conf write FILE [--force] [--json] [--runtime DIR] < NEW-TEXT
oneios-tool conf restore FILE [--json] [--runtime DIR]
```

Exit status: 0 done; 1 refused, the file untouched (with `--json` a JSON `{"error": "..."}` on standard output;
`conf write` and a failed final check in `conf fix` add the `errors`, `unknown` and `warnings` of the candidate text); 2 a wrong command line (clap's; also a `set`
word without `=`). With `--json` all output is UTF-8 JSON on one line; without it, short text lines.

**`switches --json`:** `{"version": 1, "switches": [...], "keys": [...], "key_prefixes": ["hw-backend"]}`. A
switch's fields (always all of them, `null` where one does not apply):

| Field | What |
|---|---|
| `name` | the key (a conf line's key, or a boot argument's name) |
| `where` | `conf` (its own `key=value` line) or `boot-arg` (a word of the file's `boot-args-add=` line: a kernel or plug-in switch) |
| `kind` | `bool`, `choice`, `int` or `text` |
| `values` | a choice's words, else null |
| `min`, `max` | an int's range, else null |
| `default` | the value when the file does not name it (main's behaviour; for a boot-arg the kernel's or the plug-in's) |
| `off` | the value that turns the change back (the behaviour before it); null for an option whose default is already off, or a setting with no "before" |
| `group` | Session, Memory, CPU, GPU, Wi-Fi, Video, Display, Sensors, Audio, Camera, iOS |
| `title`, `help` | a list row's name (40 bytes at most); one or two plain sentences: what it does, what off does |
| `phone` | `tested`, `not booted` or `broken` (docs/switches.md's column "Phone", for the default) |
| `warning` | text or null (`oneios-motion`: a kernel collection that still has AppleSPU panics with it; `ram-ondemand`: against the fixed-RAM rule) |
| `restart` | `session` for every switch: each is read once at a session's start. None needs Update the kernel; a boot-arg one needs a kernel or plug-in that has it (the current release's do) |
| `also` | words taken besides the kind's (`auto`, `keep`, or `0` for a range that starts above it) |
| `items`, `unique`, `trim` | a comma list (kind `text`): the items it takes, whether each only once, whether blanks around an item are taken; else null |
| `max_len` | a plain `text`'s limit in bytes (0: none); else null |
| `word` | null, or what any other one word means (`oneios-disable-allowed`: a product type) |
| `part` | who reads it: `xnuhost`, `fork` (the app's switch), `kernel`, `metal` (the Metal plug-in), `camera`, `display` |
| `auto` | null, or when xnuhost chooses another value itself with the switch not written (`oneios-als-spu`) |
| `line` | whether xnuhost's `switches:` line has it (`takeover-stops` not) |

A bool takes `1`/`yes`/`true`/`0`/`no`/`false` as a conf line, `0` or `1` as a boot-arg (the app writes `1` and
`0`). `keys`: `{"name", "kind" (also "size"), "values", "min", "max", "items", "unique", "trim", "max_len", "also",
"many"}` for every other key xnuhost reads (`pen`, `encoder`, `ram`, `boot-args`, ...; `many`: each line adds one, as
`text-fixup`). A key that starts with one of `key_prefixes` (`hw-backend-*`) is taken with any value. `--runtime DIR`
prints that runtime's `lib/switches.json` (in the runtime package since 2026-11-25, `runtime/package.sh` step 1d;
exit 1 when it has none: leave `--runtime` out), so the screen describes the xnuhost the phone has staged; `conf
--runtime DIR` checks with it. One entry:

```json
{"name":"display-present","where":"conf","kind":"choice","values":["ahb","window"],"min":null,"max":null,"default":"ahb","off":"window","group":"Display","title":"Present in hardware buffers","help":"ahb: the display helper posts frames in write-only hardware buffers, with no CPU cache work per frame (falls back by itself where the phone lacks them). window: through the layer's window, as before.","phone":"not booted","warning":null,"restart":"session","also":[],"items":null,"unique":null,"trim":null,"max_len":null,"word":null,"part":"display","auto":null,"line":true}
```

**`conf show FILE --json`:** `{"path", "text" (the whole file), "set" ({key: value}: every key xnuhost reads but
boot-args-add, the last line's value), "boot_args_add" ({word: value} of the boot-args-add= line xnuhost uses, its
last; `""` for a word without `=`, as `-v`), "unknown" ([keys xnuhost does not read, lines that are not KEY=VALUE]),
"errors" ([{"line": N, "message"}]), "warnings" ([{"line", "message"}]), "exists" (bool), "backup" (FILE.bak is
there)}`. A missing FILE is an empty file (exit 0). An **error** blocks a normal save. The editor flags missing
`=` signs and unknown keys even when the runtime skips those lines with a warning. Known keys with invalid
values can prevent startup. The checks also catch misplaced kernel switches, invalid values for known boot
arguments and a `boot-args-add` value over the catalog limit (currently 4095 bytes).
**Warnings** include a key given again (the last wins), a boot-args-add= word given again (the first wins), a word
`boot-args=` names already (boot-args-add's is not used), a conf key written into boot-args-add=, a switch with a
`warning` set off its default. `host-device`, `panel-fallback`, `text-fixup`, `camera-model`, `clusters` and the
disks are checked for their length only. For example:

```sh
$ printf '# the S24 Ultra session\npen=auto\nencoder=auto\nboot-args-add=-v oneios-pool-cut=0\n# gpu-down=bottom\ndisplay-present=window\n' > xnuhost.conf
$ oneios-tool conf show xnuhost.conf --json
{"path":"xnuhost.conf","text":"# the S24 Ultra session\npen=auto\nencoder=auto\nboot-args-add=-v oneios-pool-cut=0\n# gpu-down=bottom\ndisplay-present=window\n","set":{"pen":"auto","encoder":"auto","display-present":"window"},"boot_args_add":{"-v":"","oneios-pool-cut":"0"},"unknown":[],"errors":[],"warnings":[],"exists":true,"backup":false}
$ oneios-tool conf set xnuhost.conf gpu-down=top --json        # exit 1, the file untouched
{"error":"gpu-down=top: gpu-down takes one of governor, bottom"}
$ printf 'gpu-down=top\nnot a line\n' | oneios-tool conf write xnuhost.conf --json   # exit 1
{"error":"Nothing saved. Fix line 1 and check again.","errors":[{"line":1,"message":"gpu-down has an invalid value. Set gpu-down to one of governor, bottom."},{"line":2,"message":"Use KEY=VALUE for a setting or start a comment with #."}],"unknown":["not a line"],"warnings":[]}
```

**Repair a missing value.** Run `oneios-tool conf lint xnuhost.conf` to get line numbers. For a bare
`native-cellular` or empty `native-cellular=`, choose `oneios-tool conf fix xnuhost.conf native-cellular=1`
to turn it on or use `native-cellular=0` to turn it off. The tool never guesses the value. Pass multiple
repairs together if needed. Each must name a single broken top-level setting. Review repeated keys, lines
with extra text, identity settings and boot arguments manually. The tool checks the full draft before
replacing the file, keeps comments, whitespace and final newline style, and leaves the original and
backup untouched on validation failure. Use `oneios-tool conf restore xnuhost.conf` to undo a successful fix.
With `--runtime DIR`, both commands use the installed runtime's catalog. Review JSON before sharing it
because `unknown` may include the full text of a malformed line.

**`conf set FILE NAME=VALUE...`, `conf unset FILE NAME...`:** NAME is a catalog switch (or another key of `keys`, but
`boot-args-add` and the `many` ones, which `conf write` changes). A `conf` switch is its own `NAME=VALUE` line: the
last line of that key is changed in its place (a Windows line keeps its `\r`), its other lines removed, else the line
is added at the end. A bare key counts as its own line, so setting it replaces the incomplete line in place.
A `boot-arg` switch is a word of the last `boot-args-add=` line, kept one line: the other words
first in their order, then the switches' words in the catalog's order (the same line whatever order they were set
in); the line is added at the end when there is none, and removed when no word is left. Comments, blank lines and
unknown lines stay as they are. A value its rule does not take, an unknown NAME or a boot-args-add= over 4095 bytes is
refused (exit 1) and nothing is written; the pairs of one command are changed together or not at all. `unset` returns
a switch to its default (its line or word removed). A file that is not UTF-8 is refused (edit it whole). Nothing is
written when the text does not change. `conf set xnuhost.conf gpu-down=bottom oneios-m2v-shader-fix=0` on the file
above leaves `boot-args-add=-v oneios-pool-cut=0 oneios-m2v-shader-fix=0` and adds `gpu-down=bottom` at the end (the
comment `# gpu-down=bottom` kept).

**`conf write FILE`:** the whole new text on standard input (the app's own editor), checked as `check` does and
written only when it has no error (exit 1 with them otherwise); `--force` writes it anyway (the app asks the user
first). **`conf restore FILE`:** FILE.bak goes back, and the text it replaces becomes FILE.bak (a second restore
undoes the first); exit 1 when there is no FILE.bak.

**Every write** (`fix`, `set`, `unset`, `write`, `restore`) uses a temporary file in FILE's folder, given FILE's mode, owner (as
root) and SELinux label (where it can be read and set), written and synced, then renamed over FILE (a reader sees the
old text or the new, never half); a link is followed (the file it names is replaced, the link kept). The text it
replaces is kept as `FILE.bak` (one backup; a new file is 0644 and makes none). `--json` then prints the new `conf
show`.

Tests: `cargo test -p oneios-conf` (7: the JSON read back to the same rules; a file read as xnuhost reads it, its
errors and warnings; set and unset keeping every other line; the boot-args-add= merge and its stable order; the
refusals, all or nothing; the atomic write with its mode and one backup, restore twice, a link); `cargo test -p
oneios-switches` in `runtime/` (every switch's default and off pass its rule, the rules, the numbers); xnuhost's
`config::tests::the_catalog`; `runtime/package/test.sh` (`lib/switches.json` packed, in runtime.json, version 1,
read back by `switches --runtime` as this tree's catalog).
