# Transfer and verify phone data

[CLI reference](../README.md)

Pull the full store only when required. Use `phone pull-log DIR` for logs. Sparse writes can change the target.

- [The copy that goes on (`pull-data`)](#the-copy-that-goes-on-pull-data)
- [The sparse copy (`sparse-write`, `pull-data`)](#the-sparse-copy-sparse-write-pull-data)

## The copy that goes on (`pull-data`)

`crates/oneios-phone/src/pull.rs`. **Not run on the phone**: written and tested against the stand-in phone only.

The fault it answers (the Mac, wireless adb, 2026-11-13): the first port sent one `busybox gzip -1 -c data.img`
stream. It broke twice with `reading the stream: incomplete deflate stream`, after 1.6 of 32.0 GiB (871 s, about
1.8 MB/s) and after 0.6 GiB (213 s), with adb still connected, and each time the copy began at zero again.

What it does now:
- **Chunks.** The store is copied in chunks of `--chunk` MiB (default 256: 128 chunks for 32 GiB). Each chunk is
  one `adb exec-out` stream: `su -c 'busybox dd if=.../data/data.img bs=1M skip=N count=M 2>/dev/null | busybox
  gzip -1 -c'`. dd seeks to the range (`skip=` of a file), so a chunk costs its own bytes; its statistics go to
  `/dev/null` (on an adb that joins stdout and stderr they would follow the gzip stream). The stream is unpacked
  and written at its offset into `OUT.part`, which has the store's length from the start; a block of zeros is
  not written (`sparse::copy_at`). Not a byte past the range is written, and a stream of more or fewer bytes
  than the range, or whose gzip end (CRC, length) is missing, is an error.
- **Sums.** The phone's SHA-256 of a chunk is one more read of the same range of the same file (`... dd ... |
  busybox sha256sum`). It is compared with the SHA-256 of the range read back from `OUT.part` after it was
  written out (`fdatasync`); holes are hashed as zeros without being read (`SEEK_DATA`, `SEEK_HOLE`). If the
  two differ, the range is read back once more with every byte read, in case the file system's map of holes is
  wrong (then the map is not used again in that run).
  - `--verify chunk` (the default) asks for the sum **before** the chunk is copied. A chunk whose sum is that of
    zeros is a hole and is not copied at all: one read on the phone instead of two, and no stream. A chunk
    whose copy does not have the phone's sum is cleared and copied again at once.
  - `--verify end` copies every chunk, then asks for every sum; a chunk that differs is copied again then.
  - **Picked: `chunk`**, by the count of what the phone does, not by a measurement over wireless adb (there was
    no phone on the box, and the stand-in's times were not taken): both ways read and hash every chunk once on
    the phone; `chunk` saves the second read, the gzip and the stream of every chunk of zeros (most of a 32 GiB
    store with a few GiB of data), asks for the sum while the range is the phone's most recent read, and a
    stopped copy holds verified chunks only. `--verify end` is there to measure against on the phone.
- **The progress file**, `OUT.part.progress`: text, a head (the file's path on the phone, its size, its
  modification time, the chunk size), then a line appended per event and written out before the next step:
  `copied INDEX LENGTH SHA256 BYTES-WRITTEN BYTES-OVER-ADB` (the sum as read back) and `verified INDEX SHA256`.
  A line cut off by a kill does not count. A run that finds `OUT.part` and its progress file goes on at the
  first chunk that is not done, with the chunk size the copy began with; chunks copied under `--verify end` and
  not verified yet are verified, not copied again. `--restart` throws both away. A `.part` without a progress
  file (the first port's) is begun again; a progress file that is not this tool's is refused. Only one run
  writes a copy (`flock` on the progress file).
- **Retries.** A chunk whose stream breaks, comes short or long, stands still for `--stall` seconds (120; 0:
  never; it must be longer than the phone needs to hash one chunk), or whose sum differs is cleared (a hole is
  punched over its range, or zeros are written where the file system punches none: what the broken attempt
  wrote must not stay where the store has zeros) and copied again from its start, `--retries` times (5) with a
  pause of `--backoff` seconds (2) that doubles, at most 30 s. Then the command ends with status 1 and says
  which chunk failed, why, and that the same command goes on from there.
- **Ctrl-C or SIGTERM** ends the chunk that is being copied and says how to go on; a SIGKILL leaves the same
  state without the message.
- **The store must not change.** Its size and modification time (`stat -c '%s %Y'`, one named file) are read
  at the start, after every failed attempt and at the end. If they changed the command says so and stops,
  `OUT.part` stays and is not renamed. A later run refuses to go on from a copy of a store that has another
  size or time (`--restart`). A session that is open is refused before anything is read, as before.
- **Speed.** Each chunk prints one line: its bytes, the bytes written, the bytes over adb, its time and MB/s
  (of the store, and over adb), then the run so far. A retry prints the chunk, the error and the offset the
  chunk starts again at. While a chunk is copied a line every 2 s. The last line (stdout):
  `OUT: SIZE bytes, N of them written, M bytes over adb (T s, X MB/s, Y MB/s over adb); K chunk(s) of C MiB: A
  copied, B of zeros not copied, R retried, every chunk's sha256 is the phone's`. `M` counts the streams that
  broke too.

```sh
tools/oneios-tool/tests/phone/pull-resume.sh                 # the stand-in test; FAKE_PROC=stand-in for the Mac's mode
SPEED=4096:280 tools/oneios-tool/tests/phone/pull-resume.sh   # also times a 4096 MiB store: one stream, --verify chunk, --verify end
cargo test --manifest-path tools/oneios-tool/Cargo.toml -p oneios-phone pull   # 3 tests: the progress file's parser, the ranges
```

The test (`tests/phone/pull-resume.sh`, the stand-in phone with a busybox that breaks what the test asks for; a
store of 40 MiB and 12345 bytes in 11 chunks of 4 MiB, 7 with data): a plain copy; `--chunk 1`, `64` and the
default; a stream that breaks once, three times (also with adb ending with status 1), and more often than
`--retries` (the command gives up, the next run goes on and does not read the chunks that were done); a whole
stream of too few bytes; a run killed with SIGKILL, SIGTERM and SIGINT in the middle of a chunk and run again;
a second run beside the first (refused); a stream that stalls; a chunk whose first byte is not the phone's
(copied again; the byte the bad copy wrote where the store has a zero is gone), also under `--verify end`; a
copy begun with `--verify end` and finished with `--verify chunk`; the store growing and the store's content
changing during the copy; `--restart`; a `.part` without a progress file; a foreign progress file; the refusal
while a session is open. After every copy that ends well: `cmp` with the phone's file, not more bytes on disk
than the phone's file holds (`st_blocks`), no `.part` and no progress file left. Result, Linux x86_64 on btrfs,
2026-11-13: 105 checks, `ALL OK`, with the host's `/proc` and with the stand-in's own (`FAKE_PROC=stand-in`).
The same day: `tests/phone/modes.sh` phone 76, app 65, cycle 103 in both modes, `sparse-compare.sh` 35 checks
`ALL SAME`, `cargo test -p oneios-phone` 11 passed. `modes.sh` does not run it (it runs `tests/phone/run.sh`, whose two checks of the first port's
command are now of the ranged one). **Not measured:** the `SPEED=` run of the stand-in; the per-chunk lines of
the 40 MiB test store say nothing about a phone.

**To check on the phone, over wireless adb** (nothing of this is known):
1. That KernelSU's busybox has `dd` with `bs=1M skip= count=` and `sha256sum`, and how fast its `sha256sum` is
   (128 sums of 256 MiB; Android's own `sha256sum` may be faster: a guess).
2. `oneios-tool phone pull-data data.img`, then the same with `--verify end`: the last line's time and MB/s of
   each say which is faster there; whether 256 MiB is a good chunk (a break costs at most one chunk: about
   2 min at 1.8 MB/s of a chunk that is all data).
3. Break it on purpose (turn Wi-Fi off for some seconds; Ctrl-C) and run it again: it must go on.
4. On the Mac's APFS: that `SEEK_DATA` after `F_FULLFSYNC` is what the file reads as (if not, the tool says so
   once and reads every byte back), and the holes (`sparse.rs`'s macOS branch, still not run).

## The sparse copy (`sparse-write`, `pull-data`)

`crates/oneios-phone/src/sparse.rs` replaces the Mac's `sparsewrite.py` (kept as `tests/phone/sparsewrite.py`, the
comparison's reference, until 2026-11-21; since then `sparse-compare.sh` checks the copies against the stream and
against GNU `cp --reflink=never --sparse=always`'s copy: 28 of 28, every copy as few blocks as cp's). The stream is read 256 KiB at a time. A block that
holds only zeros is not written (`memcmp` against zeros: 10 to 25 GB/s here, a byte loop 1.1 to 1.4); the other
blocks are written as runs, each at its offset; the length is set at the end. A block is the file system's:
`statvfs`'s `f_frsize` (4096 on tmpfs, btrfs, ext4, f2fs and APFS), on macOS not less than a page (16 KiB on
Apple silicon, where a write allocates whole pages). The script's unit is its 4 MiB read.

What the file systems keep of it (Linux 7.3 x86_64, 2026-11-13). The data regions are `lseek`'s `SEEK_DATA` and
`SEEK_HOLE` after an `fsync`, the blocks `st_blocks`:

| File system | How | What it keeps |
|---|---|---|
| tmpfs (`/tmp`) | the unit test | every block that was not written is a hole: the data regions are exactly the blocks that hold data, `st_blocks` is their size |
| btrfs, `compress=zstd:3` (`/home`) | the unit test, `sparse-compare.sh` | the same. `st_blocks`, `SEEK_DATA` and `btrfs filesystem du` count an extent's size before compression, so zeros that are written (the script's, inside its 4 MiB reads) count as data: they are compressed extents of 128 KiB (`filefrag -v`: `encoded`), not holes. A block that was not written has no extent |
| ext4 | **not through the kernel** (a mount needs root; `udisksctl loop-setup`: "Not authorized"). `mkfs.ext4 -b 4096 -d` of a folder with the copy, then `debugfs` | `dump_extents`: 14 extents, the copy's 13 data regions (one in two parts); `Blockcount` is the data and one extent block; `dump` gives the stream's bytes. This shows ext4's format holding these holes and e2fsprogs reading them out of the copy (it finds them with `SEEK_DATA`), not the kernel's driver writing them |
| f2fs | **not tested** (a mount needs root; `sload.f2fs` writes every block of a file, so it shows nothing) | |
| APFS | **not run** (no Mac on the box) | below |

The `runs` stream of the comparison (154 MB; zero runs from 100 bytes to 70 MiB) on btrfs, the script's copy and
`sparse-write`'s:

```
the script   : 50331648 bytes held, 5 data regions   0x0..0x1400000 0x1800000..0x2800000 0x3000000..0x3400000 0x4400000..0x4800000 0x8c00000..0x9000000
sparse-write : 19181568 bytes held, 13 data regions  0x0..0x9000 0xc000..0x11000 0x14000..0x15000 0x1f000..0x31000 0x130000..0x231000 0x330000..0x331000
               0x730000..0xb31000 0xf30000..0x1331000 0x1b31000..0x2432000 0x3331000..0x3333000 0x4732000..0x4751000 0x8d50000..0x8d53000 0x8d55000..0x8d56000
```

**APFS.** Nothing of this ran on a Mac; the macOS branch is written from Apple's manual pages and from what
others measured, and the two tests below must run there.
- The format holds a hole of any whole number of its 4096-byte blocks: a file extent record with no block
  (`j_file_extent_val_t`; the inode's `INODE_IS_SPARSE`). Our reader returns zeros for it
  (`crates/oneios-image/src/apfs/files.rs`).
- Apple's driver is not documented and its source is not public. Measured by others (Howard Oakley,
  eclecticlight.co, "Sparse files are common in APFS", 2021: a threshold of 16 MB on an M1 Mac mini; pull
  requests of four other projects that corrected tests on macOS 26 and 27 with `SEEK_HOLE` and `st_blocks`,
  listed in this change's pull request): a write behind a hole shorter than about 16 MiB makes APFS fill the
  hole with zero blocks it allocates, whatever the order of the writes and whenever the length is set; a hole
  of 17 MiB or more stays; a 4 KiB write allocates 16 KiB on Apple silicon. That is why the first port's
  unit test failed on the Mac (a 9 MiB file with zero runs of 4 and 2 MiB: no hole at all, `sparse.rs:92`), and
  it means the script's copy there kept only the zero runs of 16 MiB and more.
- `fcntl(F_PUNCHHOLE)` gives blocks back (fcntl(2): "Deallocate a region and replace it with a hole ... Holes
  must be aligned to file system block boundaries"; `EINVAL` when the offset or the length is not a multiple of
  the block size). On macOS `sparse.rs` punches the hole in front of each write after the write, and the hole
  at the end after the length is set (holes of up to 64 MiB; a longer one was never seen filled). A punch that
  fails is said once on stderr and not tried again: the bytes are right either way. `ONEIOS_SPARSE_PUNCH=0`
  turns the punch off (the copy then holds what the script's did, or less); `=1` turns it on on Linux, where it
  is `fallocate`'s punch and changes nothing.
- **Guesses**, for the Mac to check: that a punched hole shorter than 16 MiB stays a hole while later writes
  follow it, and that a punch is cheap (the unit test prints the time of 1000; here 1.3 ms on tmpfs, 11 to 19 ms
  on btrfs).

```sh
cargo test --manifest-path tools/oneios-tool/Cargo.toml -p oneios-phone sparse -- --nocapture   # 4 tests; prints what the file system kept
ONEIOS_SPARSE_TEST_DIRS=/tmp:$PWD/out/t cargo test ... sparse -- --nocapture                     # in these folders (one per file system) instead of the temporary folder
tools/oneios-tool/tests/phone/sparse-compare.sh              # against the stream and cp --sparse: 28 checks; ALL SAME (MAP=1: every file's data regions)
SPEED=4096:280 tools/oneios-tool/tests/phone/sparse-compare.sh   # also the times on a 4096 MiB stream with about 280 MiB of data (6 more checks; 32768:2100 is the store's size)
```

- The unit tests: (1) seven streams (zero runs shorter than a block, of one block, of 3, 15, 18 and 60 MiB; data
  across the edge of two reads; a tail inside a block, with and without data; only zeros; one zero byte;
  nothing; no zeros) into a file, with the punch off and on. The file is the stream; the data regions the file
  system reports are exactly the blocks that hold data; `st_blocks` is at most their size plus 16 blocks and
  1 %. On macOS without the punch only the holes of more than 32 MiB must have stayed. A file system without
  holes (a 64 MiB file of only a length is not empty) gets the byte check alone. Each file's regions and blocks
  are printed. (2) The same streams through the writer against a model of APFS as described above: without the
  punch the short holes are allocated (23.1 MB for 3.4 MB of data in the first stream), with it exactly the
  pages that hold data are, and no punch is off a block's edge or past the file's end. (3) The zero check.
  (4) An error of the stream and one of the file. `cargo test -p oneios-phone` as a whole: 11 passed (three of them `pull.rs`'s).
- `sparse-compare.sh`: seven streams of `oneios-tool debug mkstream` (was `tests/phone/mkstream.py`; `runs`: zero runs and data runs shorter than
  4 KiB, between 4 KiB and 4 MiB, and longer; `tail`: ends inside a block; `zero`; `empty`; `lastbyte`: a data
  byte at the very end; `dense`; `phone`: 64 MiB shaped like the store) through the script, through
  `sparse-write`, and through `gzip -1` and `sparse-write --gunzip --expect-size`. Result, Linux x86_64 on btrfs,
  2026-11-13: 35 checks, `ALL SAME`: the script's copy is the stream, `sparse-write`'s two copies are the
  script's (`cmp`: bytes and length), both say the stream's length, and `sparse-write`'s copies never hold more
  blocks than the script's. The same on a stream of 32 GiB with 2.18 GB of data (`SPEED=32768:2100`, 41
  checks): the script's copy holds 4.52 GB in 459 regions, `sparse-write`'s 2.18 GB in 3648.

Speed (the same machine: i5-7500, 4 cores; other agents' builds ran most of the time, load 1 to 10, so wall times
of one command moved by a third and more from run to run; CPU times did not). Two streams of `debug mkstream
phone`: 32 GiB with 2.18 GB of data in 3648 runs (1.22 GB packed with `gzip -1`), and 4 GiB with 302 MiB of data
(165 MB packed).

| Reader | Fed the packed stream: wall, MB/s of the stream | CPU of the reader | Behind `debug mkstream \| gzip -1 -c`: wall |
|---|---|---|---|
| 32 GiB: the source alone (`> /dev/null`) | | | 4 rounds: 49.6, 62.6, 52.6, 53.3 s |
| 32 GiB: `gunzip -c \| sparsewrite.py` | 39.6 s, 868 MB/s | gunzip 11.5 s + python 10.6 s | 60.0, 72.7, 66.7, 66.3 s |
| 32 GiB: `sparse-write --gunzip` | 10.7 s, 3218 MB/s | 5.0 s | 52.5, 80.9, 59.0, 60.0 s |
| 4 GiB: the source alone | | | 5 rounds: 6.7 to 9.4 s, median 7.9 s |
| 4 GiB: `gunzip -c \| sparsewrite.py` | 2.6 s and 2.9 s, 1633 and 1486 MB/s | gunzip 1.4 s + python 1.3 s | 6.9 to 11.1 s, median 8.1 s |
| 4 GiB: `sparse-write --gunzip` | 1.1 s and 0.6 s, 3803 and 7469 MB/s | 0.6 s | 7.0 to 8.6 s, median 7.5 s |

Without gzip, from the stream as a sparse file: `sparsewrite.py < FILE` 41.8 s (16.1 s of CPU), `sparse-write <
FILE` 36.4 s (12.6 s); 4 GiB, two runs: 3.6 and 1.7 s against 2.0 and 1.2 s.

Behind `gzip -1` (the phone's side of the real copy) both readers wait for it, so the pipe is about as fast as
`gzip -1`. `sparse-write`'s pipe was the faster in three of the four 32 GiB rounds, by 10 to 12 % (the last two,
the quietest: 59.0 and 60.0 s against 66.7 and 66.3 s, 582 against 517 MB/s of the stream), and in 4 of the 5
rounds at 4 GiB; in the second round, the one with the most load, it was the slower. Its CPU is a quarter of
gunzip's and the script's (the whole pipe: 62 s of CPU against 80 s, of which the source is 56 s).
Fed a packed stream as fast as it can read, it is 2.4 to 4.8 times as
fast. (Feeding the pipe from the sparse file, `gzip -1 -c FILE |`, was tried first and says nothing about the
readers: reading 32 GiB of holes fills the page cache with zeros, and `gzip -1 -c FILE > /dev/null` alone took
68 to 123 s; in five such rounds the script's pipe took 75 to 103 s and `sparse-write`'s 80 to 107 s.) What was
measured to get there:
- the unpacker (the 4 GiB stream, `flate2`'s `MultiGzDecoder` into a 1 MiB buffer, CPU): `zlib-rs` 0.48 s,
  `zlib-ng` 1.48 s (it also needs cmake to build), `miniz_oxide` (flate2's default) 1.74 s; `zlib-rs` without
  flate2's default features (no choice of AVX2 code at run time) 1.9 s; GNU gzip 1.15's `gunzip -c` 0.9 s;
- the read: 64 KiB 0.58 s, 256 KiB 0.56 s, 1 MiB 0.58 to 0.63 s, 4 MiB (the first port's) 1.11 s of CPU for the
  whole copy;
- a second thread for the scan and the writes: 0.72 to 0.86 s of CPU against 0.54 s, the same wall time. So
  there is one thread.
