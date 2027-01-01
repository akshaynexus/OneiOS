# Image and filesystem tools

[CLI reference](../README.md)

Inspect local artifacts with `image`. Building a new image does not authorize deploying it to a phone.

- [image](#image)
- [apfs-check: compressed files as iOS reads them (2026-11-23)](#apfs-check-compressed-files-as-ios-reads-them-2026-11-23)
- [udif-raw: iOS 16's OS image (2026-11-23)](#udif-raw-ios-16s-os-image-2026-11-23)
- [aea-decrypt: the IPSW's AEA images, without an outside program (2026-11-21)](#aea-decrypt-the-ipsws-aea-images-without-an-outside-program-2026-11-21)
- [seed-pack: where the time goes](#seed-pack-where-the-time-goes)
- [image build: the whole set in one process (2026-11-21)](#image-build-the-whole-set-in-one-process-2026-11-21)
- [The image set without Python's bytes (2026-11-21)](#the-image-set-without-pythons-bytes-2026-11-21)

## image

`oneios-tool image CMD ...`: the commands, options, output and exit status of `scripts/image/imagetool.py`
(`docs/image-format.md`). In Rust: `profile`, `apfs-info`, `apfs-owners`, `hashes`, `tree-copy`, `seed-pack`,
`manifest`, `verify` of a set folder, and `im4p`. `check-ipsw`, `fetch`, `record-plain`, `aea-info`, `pack` and
`verify` of a `.tar.zst` start the Python tool (`IMAGETOOL_PY` names it). Only here:

```sh
oneios-tool image apfs-ls IMAGE [PATH] [--volume N|NAME] [--newest] [--apfs own|fuse|auto]      # a folder's entries: mode, owner, size, name
oneios-tool image apfs-copy IMAGE SRC DST [--volume N|NAME] [--newest] [--apfs own|fuse|auto]   # a file or a folder out of the image, no mount;
                                                                                                # compressed files come out plain
# both: --newest reads the newest checkpoint that passes the checks, --checkpoint XID that one (a used store; said on stderr)
oneios-tool image apfs-checkpoints IMAGE     # a used store's checkpoints: at each, does the container pass, does each volume ("The APFS reader")
oneios-tool image aea-decrypt IN OUT [...]   # an AEA image of the IPSW to its plain file, the key from Apple's key service ("aea-decrypt" below)
oneios-tool image apfs-check IMAGE [PATH] [-v]   # every compressed file read as iOS reads it; exit 1 names the ones iOS cannot read ("apfs-check" below)
oneios-tool image udif-raw IN OUT [--sha256 HEX] # a UDIF .dmg's Apple_APFS partition as raw APFS (iOS 16's OS image; "udif-raw" below)
```

**`apfs-copy` in threads (2026-11-15).** Our reader's copy lists the folders and reads the files' sizes in every
thread of the pool, makes the folders in order, then reads, decodes and writes the files in every thread (one
file is one thread's; at most 1 GiB of file contents is held in memory over all threads, and a larger file is
copied alone), then makes the links. Before, one entry was copied after the other. The result is the same: the
same files, bytes, links, counts and messages (a message about a compressed file that could not be decoded comes
at the end, in the old order). `ONEIOS_APFS_COPY=serial` runs the old path, as does a volume that names one path
twice. `ONEIOS_IMAGE_TIMING=1` prints the scan's and the files' time. Measured on the Linux PC (4 CPUs, other
agents' builds running: each run had a CPU weight of its own, best of 2 or 3 runs), 24A446's `os.img`:

| Copy | Before (one by one) | `--jobs 1` | `--jobs 2` | `--jobs 4` | The same output |
|---|---|---|---|---|---|
| `/usr/libexec` onto tmpfs (644 files, 486,030,196 bytes, 637 kept compressed) | 1.45 s, 98% CPU | 1.39 s | 0.75 s, 184% | **0.59 s, 248%** (2.5 times) | yes: `diff -r` of each tree against the one the binary before gives; the SHA-256 over every file's SHA-256 `c6450f46...` both |
| `/usr` onto the disk (2,658 files, 1,208,652,431 bytes, 2,505 kept compressed; SATA SSD, btrfs) | 3.15 s, 76% CPU | 2.83 s | 2.23 s | 2.65 s | yes: the same check, `20142944...` both |

On that PC's disk the copy waits for the disk to take the bytes (its kernel lets 256 MiB wait to be written), so
more threads gain little there; on tmpfs the threads are what counts. **Not measured on the phone.**
`tests/image/apfs-read.sh` (the copy against apfs-fuse, an independent reader) and
`crates/oneios-image/tests/apfs_copy.rs` (the threads' copy against the one-by-one copy on a made image, with 1, 2
and 8 threads, parts of a volume, and a stop) check it.

`im4p IN OUT` decodes the LZFSE payload with `lzfse_rust` (imagetool.py starts the `lzfse` program). On
`kernelcache.release.v54` of 24A446: 78,135,296 bytes, sha256 `349c4692...0c57e3`, which is the hash the kernel
profile pins (made with the `lzfse` program on the Mac), in 0.7 s. Not done: the two decoders side by side on one
host (the Linux box has no `lzfse` program).

### apfs-check: compressed files as iOS reads them (2026-11-23)

```sh
oneios-tool image apfs-check IMAGE [PATH] [--volume N|NAME] [--newest] [-v]
# IMAGE: 258055 files, 228550 kept compressed, all readable                       exit 0
# imagetool: IMAGE: 45044 files, 40179 kept compressed, 8340 that iOS cannot read:  exit 1, then the first 20:
#   /usr/lib/dyld: kind 4: invalid resource map: the map (50 bytes) is not Apple's: 6 bytes differ, from byte 2 (...)
# -v: each compressed file's layout on stderr (kind, sizes, the resource fork's header and map, or its chunk table)
```

Every compressed (decmpfs) file below PATH, in every thread: its layout as iOS's reader (AppleFSCompression) needs it,
then the whole decode to its plain size (`ApfsTree::compressed_problem`, `apfs/decmpfs.rs` `check_layout`). Our
decoder reads only the place of a resource fork's data, so a file can decode here and not on iOS. The layout check:
a kind 4 (zlib) fork's header, its data inside the fork, Apple's 50-byte resource map **byte for byte**, cmpf's chunk
count for the plain size and each chunk inside cmpf; the other fork kinds' chunk table (first offset just after it,
rising, not past the fork). `image verify` of a set folder runs it on each read-only volume (below).

**Why (OneiOS issue 73).** An A56 user's first start ended with `ChunkCompression.cpp:415: /usr/lib/dyld: invalid
resource map`, then `newfs_apfs did not run: 13` and the panic `offline scratch Data mount failed: 13`. The image was
the other A56 fork's (`Musicalista/OneiOS-A56` v1.0.0, `ios16.5-a56-image.tar.gz.part00/01`), whose `os.img` (2.47 GB,
an unsealed volume `System`) and `systemos.img` (12.5 MB) its own APFS writer made. Read on the Linux PC, 2026-11-23:

| Image | Compressed files | iOS cannot read | Time (20 CPUs) |
|---|---|---|---|
| 24A446 `os.img` (Apple's) | 228,550 of 258,055 | 0 | 3.2 s |
| 24A446 `systemos.img`, `app.img` (Apple's) | 1,980, 930 | 0 | |
| 20F66 `os.img` (Apple's, after `udif-raw`) | 165,519 of 179,361 | 0 | 3 s |
| the other fork's `os.img` | 40,179 of 45,044 | **8,340** (all kind 4, `dyld` among them) | |
| the other fork's `systemos.img` | 1,397 of 1,412 | **272** | |
| the other fork's `app.img` (20F66's AppOS as Apple made it) | 608 of 884 | 0 | |

Every one of the 8,612 differs from Apple's map in the same place: the map's first 16 bytes, which Apple's writer
leaves zero, hold a copy of the fork's header (as the classic Resource Manager writes it). The rest of the fork is
sound: our decoder decodes all of them. Apple's 20F66 `dyld` and theirs have the same plain size (922,912 bytes) and
different forks (325,570 and 318,163 bytes): theirs was compressed again by their writer. That iOS refuses a file for
those 16 bytes is inferred from this (the message names the map; no other difference was found), not read in Apple's
code; a boot of a set that passes the check on an A56 would prove it.

### udif-raw: iOS 16's OS image (2026-11-23)

```sh
oneios-tool image udif-raw IN OUT [--sha256 HEX]     # stdout: SHA256  BYTES  OUT
```

iOS 16's IPSWs ship the OS image as a UDIF disk image (20F66's `096-04088-077.dmg`, 4,728,546,953 bytes: a `koly`
trailer, a GPT disk of six partitions, LZFSE and stored chunks); 24A446's are raw APFS already. `udif-raw` writes the
one `Apple_APFS` partition as a raw image (`src/udif.rs`): its chunks decoded in every thread and written in place
(zeros and ignored chunks left as holes), then the file read once for the partition table's CRC-32 and its SHA-256,
against `--sha256` when given; `OUT.part` is renamed last, and a failure leaves nothing. Chunk types: zeros, ignored,
stored, zlib, LZFSE; ADC, bzip2 and LZMA are refused. **The CRC-32 leaves out the ignored chunks (type 2)**: 20F66's
table says `3abcd8a4`, which is the CRC-32 over its stored and LZFSE chunks; with its 609,648 ignored sectors counted
as zeros it is `60176318` (the first version of the converter checked that, and refused Apple's image).
20F66 on the Linux PC: 6 s, 5,628,755,968 bytes, SHA-256 `9f430a58...` (the profile's `plain_sha256`), volume
`SydneyF20F66.D22D221OS`. A profile marks such a member `udif = true` (docs/image-format.md section 2): `image build`
and `make-image` convert it in their `decrypt` step, record the raw image in `inputs.json` as an AEA member's plain
image is, and remove the `.dmg`. Tests: `udif::tests` (every chunk kind on a made image, a wrong pin, a wrong CRC-32,
no APFS inside, no trailer).

### aea-decrypt: the IPSW's AEA images, without an outside program (2026-11-21)

The OS image and the SystemOS cryptex of the IPSW are Apple Encrypted Archives (`043-69487-662.dmg.aea`,
`043-70037-715.dmg.aea` in 24A446). `image aea-decrypt` makes the plain image of one, here and on the phone (the
`aea` request of `serve`); the `ipsw` CLI did this on the PC before (`oneios-tool build fetch` uses this command
now; since 2026-11-21 no script needs `ipsw` at all: `ios tbds` makes the stubs it made).

```sh
oneios-tool image aea-decrypt IN OUT [--key-cache DIR] [--key-file PEM | --key base64:..|hex:..]
                                     [--sha256 HEX | --profile PROFILE] [--resume] [-j N]
# e.g. the SystemOS image, checked against the profile's plain_sha256, the key kept for the OS image:
oneios-tool image aea-decrypt inputs/24A446/043-70037-715.dmg.aea inputs/24A446/043-70037-715.dmg \
    --profile 'profiles/ios-27.0.1-iPhone18,2.toml' --key-cache inputs/24A446/.aea-keys
# stdout: SHA256  BYTES  OUT; stderr: the key's origin, the archive's layout and the time
```

- **The key.** The archive's auth data names Apple's key service: `com.apple.wkms.fcs-key-url` serves a P-256
  private key (PKCS#8 PEM, 241 bytes), and `com.apple.wkms.fcs-response` holds the archive key sealed to it by HPKE
  (base mode, DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, AES-256-GCM, no info, no AAD), as blacktop/ipsw's
  `pkg/aea` reads it. The key is fetched with the tool's own HTTP client (`transfer`: its tries, waits and give-up
  time; https only, or 127.0.0.1 for tests), and kept only where `--key-cache DIR` says (file mode 0600, named by
  the key's id; both images of 24A446 name the same key, so the second one needs no request). A cached key that does
  not open the archive is fetched again. `--key-file` takes the PEM from a file, `--key` the archive key itself.
  No key is in git or in the tool.
- **Authenticated.** Profile 1 only (symmetric, unsigned: the IPSW's). Every byte is checked before it is used: the
  root header's HMAC (over the auth data, the salt and the profile word through the main key: a wrong key, or any
  changed byte of the header, fails here), each cluster header's HMAC (chained from the cluster before), each
  segment's HMAC over its encrypted bytes, the padding's HMAC, then AES-256-CTR, the segment's decompression
  (LZFSE in 24A446; LZVN, LZBITMAP, zlib and stored too) with its exact length, and its checksum (SHA-256 in 24A446).
  The archive's size must be the root header's. A refusal names the place (`segment 107 of cluster 9 (at byte
  999501932) does not authenticate: the file was changed`) and leaves no file.
- **Bounded memory, in threads.** One reader walks the cluster headers, `-j N` workers (default: the online CPUs,
  at most 8; `serve`: the request's) each read, check, decrypt and decompress one 1 MiB segment, one writer puts them
  in order into `OUT.part` and one more thread hashes the plain stream. Buffers go round a fixed pool (at most 64 MiB),
  whatever the archive's size. Every loop asks `job::check()`; the writer counts the bytes (`job::count`).
- **The output.** `OUT.part`, renamed to `OUT` last, after the plain SHA-256 matched `--sha256` or the profile's
  `plain_sha256` (of the member with IN's file name) when one is given (else the part is removed). An `OUT` that is
  there is refused, unless it has the SHA-256 asked for (then nothing is done). The room (the plain size, less what a
  resumed part holds) is checked before the first byte (`serve`: the `space` event and refusal).
- **Resume.** Without `--resume`, a stop, an error or a panic removes the part. With it, the part and
  `OUT.part.state` (the archive's id, the SHA-256 of its header, and the plain bytes in the part, written after an
  fdatasync every 512 MiB) stay, and the next run hashes the part's bytes again and goes on from the next segment
  (the cluster headers before it are still authenticated). A state of another archive starts over.

The library function (for `serve` and the image build in one request): `oneios_image::aea_decrypt::aea_decrypt(input:
&str, out: &str, opts: &AeaOptions) -> Result<AeaDone, Fail>`, with `AeaOptions { key: AeaKey::Service { cache:
Option<PathBuf> } | AeaKey::Pem(PathBuf) | AeaKey::Raw([u8; 32]), jobs: usize (0: job::jobs()), resume: bool,
plain_sha256: Option<String>, log: &dyn Fn(String) + Sync, embedded: bool }` (`embedded`: a step of a larger request,
`make-image`: it says no steps and asks for no room of its own, only the caller's `decrypt` progress); `AeaDone` has `out`, `bytes`, `sha256`, `encrypted`,
`resumed_from`, `key_from` (`service`, `cache`, `archive`, `pem`, `given`, `none`), `compression`, `checksum`,
`segment_size`, `segments_per_cluster`, `clusters`, `already`. Steps it says: `key`, `check` (a resume), `decrypt`
(progress in plain bytes), `place`.

Proof on the Linux PC (2026-11-21; i9-12900H, 20 CPUs with SHA-NI, NVMe with btrfs at 96% full; other agents' jobs
ran): both members fetched again from Apple (`image fetch --only os,systemos`, 3 minutes, CRC-32 and the SHA-256s of
inputs.json as before) and decrypted with the key from Apple's key service:

| Image | Plain bytes | Plain SHA-256 (= inputs.json, = the `ipsw`-made file) | Time, CPU | Peak RSS |
|---|---|---|---|---|
| SystemOS, onto the disk | 6,157,238,272 | `a41d72a6...ba11a4b` | 17.6 s (the disk) | 56 MB |
| SystemOS, onto tmpfs, 8 workers | | same | **3.1 s, 515%** (6.7 s with the box busy) | 53 MB |
| SystemOS, onto tmpfs, `-j 1` | | same | 25.1 s, 101% | 19 MB |
| OS, onto the disk | 10,359,930,880 | `bba6accc...3522ed4` (and `cmp` with inputs/24A446's file: the same) | 17.8 s, 150% (the disk) | 54 MB |
| SystemOS by `serve` (`aea` request, key fetched, cached under the stage) | | same | 12.8 s | 57 MB |

Refusals on the real file: a wrong `--key` (the root header), and one byte flipped at offset 1,000,000,000 of the
SystemOS archive (`segment 107 of cluster 9 ... does not authenticate`; flipped back after, the file's SHA-256 the
pin again); neither left a file. The profile now pins both members' `sha256` (the fetch checks it) and
`plain_sha256` (`--profile` and the manifest check it). Tests (`cargo test --release`): 14 in
`crates/oneios-image/src/aea_tests.rs` on archives made by a small encoder in the crate (`aea_decrypt::testkit`, no
Apple data): stored and LZFSE segments, three checksums, short and empty files, 1 and 4 workers; a wrong key; a
changed byte in each part of the archive (the scrypt byte, the auth data, the salt, the root header, the first
cluster's MAC, a segment header, a segment MAC, a segment, a later cluster, the padding), one byte less and more,
another profile; the plain pin, an `OUT` that is there; resume from a part, a state of another archive, a part
changed since; the HPKE unwrap with the right and a wrong P-256 key; the key from a PEM file, from a local HTTP
server and from the cache (mode 0600); and a failure at the first of many segments with 1, 2 and 8 workers (it
hung before the fix: the reader waited on a full queue of workers that had ended). `tests/serve.rs` has the `aea`
request (the key over HTTP, the cache, the `exists`, `mismatch`, `auth` and `usage` refusals). **Not run on the
phone.**

Comparison with the Python tool:

The two comparisons below, `tests/image/parity.py` (stand-in files: 138 cases, all the same) and
`tests/image/compare-python.sh` (the real set), ran the Python `imagetool.py` beside the tool; both were deleted
with it on 2026-11-21. Their results stay as they were.

Result on Linux x86_64 (2026-11-12; the set built here from the fetched IPSW with `scripts/image/build.sh --no-kernel
--no-hook --no-pack`, 13 files, 17,766,460,758 bytes; `FULL_BUILD=1 BUILD_ARGS=--no-hook`, nothing skipped; run
again in the third round after the seed's writer, the JSON writer and the encoders moved to libraries, with the
same result: 35 the same, the full builds' sets among them, Python 253 s and Rust 152 s): **35
items the same** (stdout, stderr, exit status and every file written, with `cmp`), and one that differs as
documented: `apfs-info kernel.kc`, because this set has no `kernel.kc` (no kernel was built on the box), so both
tools met a missing file, where Python ends with a traceback and the Rust tool prints one line (both exit 1; on a
file that is there and is not APFS, the kernelcache, the two are the same to the byte).

| Item | Same | Python | Rust |
|---|---|---|---|
| `profile` (JSON, `--shell`, `--members`) | yes (3) | 0.07-0.10 s | 0.00-0.02 s |
| `hashes os.img` (10.4 GB), `systemos.img` (6.2 GB) | yes (2) | 63.2 s, 35.2 s | 45.7 s, 28.4 s |
| `hashes app.img`, `app.img --chunk 4096` | yes (2) | 0.16-0.21 s | 0.09-0.10 s |
| `apfs-info` of os, systemos, app | yes (3) | 0.07-0.10 s | 0.00 s |
| `apfs-info kernel.kc` | the file is not in this set (above) | | |
| `apfs-owners os.img private/var`, systemos, app, a folder that is not there | yes (4) | 0.08-12.96 s | 0.00-0.59 s |
| `apfs-owners os.img` (the whole volume) | yes | 385.1 s | 2.7 s |
| `tree-copy private/var` (meta and tree), and into a folder that is not empty | yes (2) | 11.4 s | 3.0 s |
| `seed-pack` (copied tree; changed tree with owner rules; a bad owner rule) | yes (3) | 4.8 s, 7.7 s | 4.0 s, 3.6 s (while the comparison's other jobs ran; "seed-pack" below has the clean numbers) |
| `manifest` (also the set's own `manifest.json`; a set with a stray file) | yes (3) | 83.9 s | 50.5 s |
| `verify`, `verify --quick`, and 9 sets with one thing wrong each | yes (11) | 99.8 s | 50.3 s |
| **`build.sh --no-pack` with each tool: every file of the two sets** | **yes** | 207.9 s | 131.3 s |

The whole-volume `apfs-owners` and the two full builds were the open points of the first round (skipped, and
stopped part way): both are the same. The box's disk and CPUs were shared with other jobs; the hashing commands gain less
here (1.2 to 2.0 times) than on the Mac (1.9 to 2.9 times).
`IMAGETOOL_IMPL=rust scripts/image/build.sh ...` uses the Rust tool; the default stays `python`.

### seed-pack: where the time goes

`data.seed` (24A446: 20,798 entries, 6,002 files, 1.2 GB; 243 files of 1 MiB or more hold 1.0 GB) is written in
five steps, timed with `ONEIOS_IMAGE_TIMING=1`. Since the third Linux round the tar's members are written **in
parallel, each at its own offset**: every member's place is known once the headers are made, so there is no single
writer. A file of 1 MiB or more goes straight into its place with `copy_file_range` (Linux; `read` + `pwrite`
where the kernel or the file system refuses, and on macOS); the headers and the smaller files are gathered in
runs of about 4 MiB (one reused buffer per thread, one `pwrite` each). The padding of big files and the end of the
archive are never written: the file is new, and its length is set first. The headers sit in one buffer (no copy
per member), and the meta file is read while the tree is listed.

The floor on this box (Linux x86_64, 4 CPUs, btrfs with `compress=zstd:3` on a SATA SSD, `vm.dirty_bytes` 256 MB;
2026-11-12, the box idle, three runs each, the numbers are the three runs' range):

| What | tmpfs (`/tmp`) | the disk |
|---|---|---|
| `cat` of the tree's 6,002 files to `/dev/null`, warm cache | 0.19 s | |
| the same, cold cache (the tree's pages dropped with `posix_fadvise`) | | 5.9-6.4 s (4 and 16 readers at once: 5.9-6.0 s) |
| `cp --reflink=never` of the finished 1.2 GB seed, warm | 0.35 s | 2.4-3.0 s (earlier, with other jobs on the disk: 3.9-11.8 s) |

| `seed-pack`, warm cache | tmpfs | the disk |
|---|---|---|
| Python (`imagetool.py`) | 1.84-1.86 s | 3.8-4.3 s |
| Rust before (`8cc763e`: one reader thread, one writer) | 0.53-0.56 s | 2.4-3.5 s |
| **Rust now** | **0.43-0.45 s** | **2.5-2.7 s** |
| Rust now, `ONEIOS_SEED_SINK=map` | 0.28-0.29 s | 2.3-3.7 s |

Laps, warm, tmpfs: before `meta 0.031, list 0.032, lstat 0.009, headers 0.044, write 0.404-0.421 s`; now `meta +
list + lstat 0.054, headers 0.025, write 0.335-0.349 s` (`map`: `write 0.195-0.201 s`).

What the numbers say:
- **On the disk every tool is at the disk's own speed**: writing 1.2 GB there takes what `cp` takes (the kernel
  holds a writer back once 256 MB are waiting to be written). Python is 1.3 s above that, both Rust versions are
  within the noise of `cp`. The "5.0-6.0 s against 8.8-9.2 s" of the round before was this disk under other
  agents' jobs or with a cold cache, not the tool.
- **With a cold cache every tool is at the disk's read speed** (about 6 s for the tree, the same with 1, 4 or 16
  readers): Python 8.2-9.7 s, Rust before and now 5.8-6.0 s to tmpfs.
- **Where the disk does not hold it back (tmpfs)**: 4.2 times Python, 1.25 times the Rust before, and 0.08 s above
  `cp` of the finished file. Positioned writes do not run side by side on Linux: a buffered write holds the output
  file's lock while it copies (seen on btrfs and tmpfs: four writers were no faster than one), so the gain is the kernel-side copy and the
  smaller fixed parts, not four writers.
- `ONEIOS_SEED_SINK=map` maps the output and reads every file straight into its pages, which does run side by
  side: 0.28 s on tmpfs, below `cp`. It is **not the default**: on the disk it is no faster (and less even), and
  a full file system ends the process with SIGBUS instead of an error message. `ONEIOS_SEED_SINK=plain` is the
  path without `copy_file_range` (what macOS takes). The three write the same bytes (a unit test, and the real
  tree: sha256 `d9a7c0ae...` from each and from Python).
- Not measured: macOS (APFS has no 256 MB hold-back; the Mac's numbers of the first round were 1.4-1.5 s Python
  against 0.56-0.98 s Rust).

### image build: the whole set in one process (2026-11-21)

`oneios-tool image build` runs the retired `scripts/image/build.sh`'s steps in one process, as `prelink build` is `kernel/prelink/build.sh`:
the phone has no bash, no apfs-fuse and no Python, and `serve` starts no program. `serve`'s `make-image` request is
this (crate `crates/oneios-imagebuild`). The steps, in build.sh's order and with its checks:

| Step | What | build.sh's |
|---|---|---|
| `check` | the profile (`image profile --shell`, `--members`), the inputs that are there, the kernel's inputs, the set folder (absent or empty), and **one** room check for everything the build writes (`serve`: one `space` event). What the tool cannot do is refused here, before anything is fetched or written (`not-ported`: nothing since 2026-11-21, the AEA decryption and the root tweaks are in it) | the tool and input checks at its top |
| `directory`, `download` | `image fetch` of the profile's members into INDIR (resumable; a member that is there and whole is not fetched again; an AEA whose decrypted image `record-plain` recorded is not fetched) | `oneios-tool build fetch` before it |
| `decrypt` | the AEA images into their plain images (`aea_decrypt` of oneios-image, since 2026-11-21: the key from Apple's key service kept in INDIR/.aea-keys/, the profile's `plain_sha256`, resumable; only this step's progress, no steps or room of its own), then `record-plain` and the `.aea` removed; a UDIF member (`udif = true`, iOS 16's OS image, since 2026-11-23) into its raw APFS image the same way (`udif-raw`: `<member>.raw`, the table's CRC-32 and `plain_sha256` checked), then `record-plain` and the `.dmg` removed | `oneios-tool image aea-decrypt` in fetch.sh (`ipsw fw aea` before 2026-11-21) |
| `place` | the images and trust files into the set: hard links where the folder allows, else copies (`put`); each volume must pass `apfs-info` | `put`, `apfs-info` |
| `data` | the OS volume's `/private/var` copied out with **our APFS reader** (`src/data.rs`), with tree-copy's meta file: the same folders (0700), files (0600, both times the source's whole seconds), links and meta entries, in tree-copy's order; the three xattrs that only say how APFS stores a file are left out, as tree-copy leaves them out | apfs-fuse (hdiutil on a Mac) and `tree-copy` |
| `tweaks` | the root tweaks into the tree, the overlay and the owner rules: `oneios_tweaks::run_hook` ("image tweaks"), the OS volume read from `os.img` with our APFS reader; its record (`hook` `oneios-tool image tweaks`, `hook_sha256` of the tool's binary, `info`; no git) goes into the manifest. `--no-tweaks` (`"tweaks": false`) builds without them | the userland hook |
| `seed` | `seed-pack` into `data.seed`; the overlay into `overlay/` | `seed-pack`, `cp -R` |
| `kernelcache` | Apple's kernelcache member decoded (`im4p`), unless one is given (`--kernelcache`, the stage's `kb/kernelcache.macho`) | `kernel-inputs.sh` |
| `kernel-check` ... `kernel-place` | `prelink build` of the runtime's `kernel/xnu.macho` with it: its sixteen steps, the audit and `stubs-check` before `kernel.kc` is taken (`audit` refuses); unless a `kernel.kc` is given (`--kernel-kc`) | `kernel/prelink/build.sh`, then `--kernel FILE` |
| `manifest`, `verify` | `manifest` (the hash lists too) and `verify` of the set, every chunk, and every compressed file of the three volumes as iOS reads it (since 2026-11-23, "apfs-check") | the same |
| `lists` | the stage's lists of the set (`SHA256  PATH` and `DEV:INODE:SIZE:MTIME PATH`, sorted, `manifest.json` included: what root's `receive` writes for an import), then the set into its folder | replacing `out/image/BUILD` |

The image tool's commands run **in the process** (`oneios_image::run`, the standard output and error read back
through a temporary file for the call: `src/cmd.rs`), so the files are the commands' own. A stop (a cancel, the heat
and battery limits, the end of `serve`) or a failure removes what the build wrote: `WORK/build`, the set's files and
the lists' new lines; the fetched members and the fetch's parts in INDIR stay (they are what a later run resumes).
A `pause` holds the fetch's transfer at once and the build between any two steps.

```sh
oneios-tool image build PROFILE --indir DIR --out SET [--work DIR] [--no-fetch] [--source URL|FILE] [--resume] [--no-tweaks] \
  (--kernel-kc FILE | --no-kernel | --xnu XNU (--kb KB | --repo CHECKOUT) [--kernelcache FILE|-]) [--sums-list F] [--ids-list F] [--keep-work] [-j N]
# the PC: the v0.1.12 runtime's kernel, the pairing files as kernel/prelink/build.sh takes them, Apple's kernelcache decoded here
oneios-tool image build 'profiles/ios-27.0.1-iPhone18,2.toml' --indir inputs/24A446 --out out/image/24A446-rust \
  --no-tweaks --xnu RUNTIME/kernel/xnu.macho --repo . --kernelcache -
```

`--repo DIR` takes the pairing files of a OneiOS checkout (`kernel/unixnu/profiles/os/*-BUILD/profile.toml`,
`kernel/prelink/reviewed-BUILD-v54.json`, `lead/` and `user/`, `pairs-BUILD.json`, `stubs-BUILD.json`, XnuPrelink as
build.sh finds it); `--kb DIR` the stage's `kb/` as the OneOS app writes it (`profile.toml`, `reviewed.json`,
`lead.json`, `user.json`, `pairs.json`, `stubs.json`, `match/`). Exit status: 0 done, 1 failed, 2 refused (the line
says the code), 3 a wrong command line. The last lines say the set's files, bytes, the SHA-256 of `manifest.json`,
`kernel.kc` and `data.seed`, the time and the peak memory (getrusage).

**Compared (Linux PC, 2026-11-21; 20 CPUs, 30 GB RAM, NVMe, the images in the page cache).** Inputs: a hard-linked
copy of `inputs/24A446` (the PC's own decrypted images: AEA is not in the tool yet), the v0.1.12 runtime package's
`kernel/xnu.macho` (`326e2144...`), no root tweaks on both sides.

| Way | Time | Peak memory | The set |
|---|---|---|---|
| `kernel/prelink/build.sh` (KERNEL= that xnu.macho), then `scripts/image/build.sh --kernel ... --no-hook --no-pack` | 15.0 s (the set; the prelink before it ~14 s) | not measured (no `time -v` on the box) | the reference |
| `image build --no-fetch` (decodes the kernelcache, prelinks, builds) | 19.2 s, 53 s CPU | 1,066 MiB | **all 16 files the same SHA-256, `manifest.json` byte for byte, `kernel.kc` `276aadac...` = the prelink's** |
| `image build` with the fetch from Apple's URL (the members there: the directory read and every member's CRC checked) | 29.8 s | 1,065 MiB | the same 16 files; `inputs.json` unchanged |
| `serve` `make-image` with the app's keys and `"tweaks": false`, on a stand-in stage (the v0.1.12 runtime, the APK's `assets/kb/`, the members in `make/inputs`) | 37.6 s | | the same 15 files; `manifest.json` differs in one line, `profile.file`: the runtime package names the profile `ios-27.0.1-iPhone18-2.toml` (a package path has no comma), its SHA-256 is the same. One `space` event (need 3,202,307,260 bytes), the lists as `sums` reads them, `bye`: 1 thread, 0 children |
| with the root tweaks: `scripts/image/build.sh --python-hook` (the frozen Python hook) against `image build --repo .` (the Rust tweaks via `oneios_tweaks::run_hook`, the OS volume read from `os.img`; image-hook's defaults from the checkout) | 25.2 s against 21.3 s | 1,061 MiB | **all 21 files but `manifest.json` the same SHA-256** (`data.seed` `27ec4e10...`, the five overlay files, `kernel.kc`); `manifest.json` differs only in the `tweaks` record: `hook` `oneios-tool image tweaks` and the binary's SHA-256 for `userland/image-hook` and its SHA-256, no `commit` and `dirty` (no git), `info.tool` |

Disk: the images are hard links (no room); the set's own new files are `data.seed` (1,231,912,960 bytes),
`kernel.kc` (96,206,848) and the hash lists; the work folder holds the copied tree (1.2 GB, removed after the seed),
the seed, the decoded kernelcache (78 MB) and the prelink's work while they run. The room asked: 3.2 GB.
**Not run on the phone.** The AEA decryption is `make-image`'s `decrypt` step since 2026-11-21 (the runs above had the
PC's decrypted images). **From the encrypted
members** (2026-11-21, the Linux PC): `image build PROFILE --indir DIR --no-fetch --no-tweaks --kernel-kc
out/kernel/24A446/kernel.kc`, DIR holding the two `.aea` members fetched from Apple that day and the other members:
the key fetched from Apple's key service for the OS image and taken from `DIR/.aea-keys/` for SystemOS, both
decrypted to their pins, `verify` ok, 51.6 s, peak memory 1,041 MiB (the APFS copy's, not the decryption's);
`os.img`, `systemos.img`, `app.img` (their chunk hash lists) and the trust files the same as `out/image/24A446`'s.
On a stand-in IPSW whose OS and SystemOS members are AEA archives: `make_image_decrypts_the_aea_members_with_the_key_services_key`
(with the fetch, and with `fetch` false and only the encrypted members there, which `--no-fetch` refused as
missing inputs before).

Tests: `tests/serve.rs` `make_image_*` (four, on a stand-in IPSW served by `rangeserve`: every refusal and that it
writes nothing; one `space` event and the refusal when the room is short; pause, resume and cancel through the
fetch, the next request going on from the part, and a failed step removing everything it wrote while the fetched
members stay; the AEA members decrypted with a local key service's key, one `space` event, the decryption's progress
under `decrypt` and no steps of its own); `oneios-imagebuild`'s unit tests (the prelink's step names, the shell values, base64, the times).

### The image set without Python's bytes (2026-11-21)

The owner let byte parity with the retired Python go on 2026-11-21: the JSON is serde_json's, the tars the `tar`
crate's, the root tweaks' property lists the `plist` crate's ([todo_rust.md](../todo_rust.md) section 11 has every
replacement and what was kept). Built on the Linux PC from `inputs/24A446` with the v0.1.12 runtime's
`kernel/xnu.macho` (`326e2144...`), the root tweaks on, by the tool before the change (`e5cb74a`) and after it:

```sh
oneios-tool image build 'profiles/ios-27.0.1-iPhone18,2.toml' --indir inputs/24A446 --out SET --work WORK \
  --no-fetch --xnu RUNTIME/kernel/xnu.macho --repo . --kernelcache -
oneios-tool image verify SET
```

| | before (`e5cb74a`) | after |
|---|---|---|
| time, peak memory | 20.1 s, 1,019 MiB | 17.5 s, 1,018 MiB |
| `data.seed` | `27ec4e10...`, 1,267,793,920 bytes | `5406d527...`, 1,265,063,424 bytes |
| `kernel.kc` | `276aadac...` | `276aadac...` (its records the same but for the work folder's name) |
| `manifest.json` | `f8320c5d...` | `a4c8bbd1...`: the seed's size and SHA-256, `tweaks.manifest.json`'s SHA-256 and the tool's own (`hook_sha256`) |
| `overlay/userland/tweaks.manifest.json` | `a62d5d80...` | `deacce95...`: the SHA-256 of the three property lists below |
| the other 18 files (the images, the hash lists, the trust files, `boot-contract.json`, `report.json`, `report.txt`, `owner-trust.json`, `xnuhost.conf`) | | the same SHA-256 |
| `image verify` | ok, 22 files | ok, 22 files |

The two seeds hold the same tree: GNU tar lists the same 20,851 entries in both (names, modes, numeric owners, sizes,
times, link targets), no entry has xattrs, and unpacked the files are the same except the three binary property lists
the tweaks write (`mobile/Library/Preferences/.GlobalPreferences.plist`, `com.apple.springboard.plist`,
`com.apple.migration.plist`): other bytes from the `plist` crate's writer (same size), the same values (read back with
the `plist` crate, a dictionary's order not counted). No property list of the seed or the overlay holds `&quot;` or
`&apos;`. The seed of the unit test (`seed::tests::build`: a name that is not ASCII, one of 127 bytes, xattrs, a link)
unpacks with `oneios-seed` built for the PC (`cc userland/helpers/oneios-seed.c`) to the same tree.

**A set built before still works.** Nothing re-derives a manifest or a seed and compares bytes: `image verify`,
`phone image-check`, the fork's verifier and xnuhost parse `manifest.json` and compare values; the phone's Data store
is matched by the seed's SHA-256 in the manifest of the set that is staged. With the new tool `image verify
out/image/24A446` (the set of 2026-11-11, from the Python chain: 20 files, 17,859,859,715 bytes) and `image verify`
of the "before" set both say ok. A new set's seed has another SHA-256, so the first boot of a newly staged set starts
the phone's Data store over (docs/image-format.md section 5); restaging the old set keeps its store.

**The PC boot of the new set** (docs/building.md section 5's command: `qemu-aarch64 -cpu cortex-a710` of the v0.1.12
runtime's `bin/xnuhost --mode bench --image SET --kernel SET/kernel.kc`, a new Data store, `--cpus 8 --ram 4G`, under
`timeout 900`; the box had a load of 7 to 22 from other agents' jobs): `OneiOS Data: seed verified: 6032 files
(1252792964 bytes), 14818 folders, 1 links, 0 extended attributes` at +158 s (the 20,851 entries; oneios-seed read the
new headers), SpringBoard running at +257 s, `guest ready: first frame
(it has content)` at +372 s and `session/ready` written (the boot of the old set on 2026-11-21, release3: SpringBoard
+217 s, ready +314 s, a box less loaded). No panic in the 900 s (`timeout` ended it: xnuhost `exit 0` on the signal), no jetsam kill; at the end lsd and
rapportd were the busy processes (rapportd's busy loop is the open item of the release-kernel entry in
docs/agents.md, seen with the old set too).
