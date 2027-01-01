# Symbolize application and kernel traces

[CLI reference](../README.md)

Match binaries, UUIDs and build IDs to the captured trace before interpreting addresses.

- [sym](#sym)
- [sym macho](#sym-macho)
- [sym kernel](#sym-kernel)
- [The comparison](#the-comparison)

## sym

`oneios-tool sym [--slide HEX] ADDR...` names user addresses of a boot log in the image's dyld shared cache, as
`scripts/debug/dsc.py` did (the Python symbolizer it replaced; deleted on 2026-11-12, its output frozen as
hashes), from an index it builds once (`out/dsc-index/<cache UUID>/`, 1.07 GiB).
`ONEIOS_DSC_DIR` is the folder with `dyld_shared_cache_arm64e`. **No mount is needed** since the APFS reader
decodes compressed files: `oneios-tool image apfs-copy out/image/24A446/systemos.img
System/Library/Caches/com.apple.dyld out/dsc` copies the cache out of the image (82 files, 7,312,005,844 bytes,
24 s; `.symbols` and `.dyldlinkedit` are kept compressed in the image and come out plain). The index built from
that copy (18.6 s) is byte for byte the index built through an apfs-fuse mount (26.4 s): `meta.bin`, `syms.bin`,
`names.bin`, `calls.bin` compared with `cmp`. A mount still works (`apfs-fuse -o ro IMAGE out/dsc`; the folder is
`out/dsc/root/System/Library/Caches/com.apple.dyld`), but there every open of `.symbols` decompresses it again
(2.5 s for its first 16 bytes), which is why `dsc.py` is so slow through it.

**`sym find` and `sym callers` (2026-11-24, fix/a56-ios16-faults):** the other way round, for reading a crash's
neighbourhood without IDA.

```sh
oneios-tool sym find [--slide HEX] NAME...       # every kept symbol whose name holds NAME: address, image, name
oneios-tool sym callers [--slide HEX] ADDR...    # every b and bl of the cache's images that reaches ADDR, named
```

`find` answers from the index (the names `sym` would give: one per address of an image's `__TEXT`, local symbols
included); an `_objc_msgSend$SELECTOR` stub names an image that sends SELECTOR, which is how a selector's callers are
found (then `callers` of the stub). A NAME nothing holds is said, status 1. `callers` reads the cache itself (it needs
`ONEIOS_DSC_DIR`): each image's `__TEXT` is scanned for `b`/`bl` whose target is ADDR (parallel; 0.5 s over 20F66's
3.3 GB cache); a target nothing reaches is said too (an Objective-C method is reached through `objc_msgSend`, not by
a branch). With `--slide` the addresses are given and printed slid. Used on 20F66 (`ONEIOS_DSC_DIR=out/ios16-cache`,
the shared region's slide 0x2db08000) to follow SpringBoard's pc-0 crash from `CI::GLContext::init` back to
`+[CIContext internalGLContextWithOptions:]` (docs/gpu.md 5.2). Tests: `tests/synthetic.rs` `find_names_and_callers`.

**`sym dis`, `sym find --no-index` and partial copies (2026-11-25, ios272):** for re-finding the Metal plug-in's
QuartzCore addresses in another build (docs/gpu.md section 7, iOS 27.2.1) without blacktop's `ipsw`.

```sh
oneios-tool sym dis [--slide HEX] ADDR [COUNT]   # COUNT instructions (hex, default 0x40) from ADDR, as llvm-mc reads them,
                                                 # with each branch's, adrp's and adrp+add/load/store's address and its name
oneios-tool sym find --no-index NAME...          # every symbol whose name holds NAME, read from the cache itself: data too
```

`dis` reads the cache (`ONEIOS_DSC_DIR`) and needs `llvm-mc` (`LLVM_MC=PATH`); names come from the index, which keeps
code only. `find --no-index` reads each image's own symbol table and the `.symbols` file's local symbols. A partial
copy of a cache (the main file, `.01`, `.25.dylddata`, `.26.dyldreadonly`, `.symbols`, `.81.dyldlinkedit`: what
24B156's hooks needed) is read as far as it goes; the index says how many subcache files are not there and those
images get no names.

**`sym cstr`, `sym ptrs`, `sym refs`, `sym dis` (2026-11-25, fix/s24-fps-heat-camera):** reading the cache's data and
code, for answering "does iOS 27 still have this name, and who uses it" without IDA. All four read the cache itself
(`ONEIOS_DSC_DIR`) and name addresses from the index. The branch had its own `dis ADDR LEN` (llvm-objdump); the merge
into main (2026-11-25) kept main's `dis ADDR [COUNT]` (llvm-mc, docs/gpu.md section 7) and gave it the branch's naming
of strings and pointers.

```sh
oneios-tool sym cstr TEXT...                     # every address where TEXT stands as a whole C string (a selector, a class, a key)
oneios-tool sym ptrs [--slide HEX] ADDR...       # every 8-byte word that points at ADDR (its low 36 bits): selrefs, class refs, CFStrings
oneios-tool sym refs [--slide HEX] ADDR...       # every adrp + add/ldr/str pair in an image's __TEXT that forms ADDR, named
oneios-tool sym dis [--slide HEX] ADDR [COUNT]   # the dis above (llvm-mc): an adrp + add/ldr address with no symbol is named by
                                                 # the C string there, or the string or symbol a pointer there points at
```

A TEXT `cstr` does not find is said (status 1); `ptrs` and `refs` say each address nothing points at or forms. The
scans run on every core (`cstr` over 24A446's 7.3 GB cache: 12 s). Used on 24A446 (`ONEIOS_DSC_DIR=out/ios27-cache`)
to find that the capture stream's output names (`PrimaryScaler`, `SecondaryScaler`, `StillImage`, `VideoOutputHandlers`,
`PixelBufferHandler`, `BufferPool`) are iOS 27's too (CMCaptureCore), that the in-process animation manager is
AnimationKit's (`docs/s24-fps-heat-camera.md`), and that `+[XBApplicationSnapshotManifestImpl _outputFormatForSnapshot:]`
is still a class method. Tests: `tests/synthetic.rs` `strings_pointers_and_page_pairs`.

**`sym imm`, `sym stub`, stub names in `dis`, real names over `<redacted>` (2026-12-06, the camera's graph -16401):**
for finding which CMCapture function a `Fig assert ... (BWGraph.m:1395)` line comes from, and following an Objective-C
call chain on iOS 27, without IDA.

```sh
oneios-tool sym imm [--image NAME] VALUE...      # every movz/movn (and its movks) that loads VALUE (decimal, 0x hex, negative): an assert's line, a FourCC
oneios-tool sym stub SELECTOR...                 # every objc_msgSend$SELECTOR stub (iOS 27 keeps them past the images)
oneios-tool sym callers STUB                     # then: every send of SELECTOR, named
```

`imm` scans every image's `__TEXT` (or only the images whose file name `--image` gives, repeatable) for `mov wN|xN,
#VALUE` (movz, or movn for a negative value; a 32-bit register matches the low 32 bits), alone or completed by the
`movk`s to the same register in the 6 words after it (reported at the movz: a FourCC such as `bxc8`, `0x62786338`, is
built so; since 2026-12-06, found `FigCapturePixelFormatEquivalentRegroupedLayoutPixelFormat` and
`BWCompressedShotBufferNode` in 33 ms); a value nothing loads is said, status 1. Fig's asserts pass the line in `w7` to a cold function next to a reference to the file name, so `imm
--image CMCapture 1395` plus `refs` of `cstr BWGraph.m` gives the assert, and `callers` of that cold function the
method that failed. On 24B156 (7.0 GB cache, 20 cores): 20 ms for CMCapture alone, 0.3 s for the whole cache.
`stub` finds a selector's text (`cstr`) and scans the cache's executable mappings for `adrp x1` + `add x1, x1` + `b`
stubs that form it (0.2 s, the `cstr` before it 0.9 s); `refs` and `callers` scan images only and never reached them.
`dis` names a `bl` to such a stub `objc_msgSend$SELECTOR` (the `add x1` and the `ldr x1` selector-reference forms).
Index format 3: at one address the cache's `<redacted>` placeholder no longer replaces a real name (it sorted after
`-[` and `+[`, so every Objective-C method was `<redacted>` in `sym`, `callers` and `dis` answers); an older index is
rebuilt by itself on the first call (1.5 s on 24B156). Used on 24B156 (`ONEIOS_DSC_DIR=out/dsc-24B156`) to trace the
camera's -16401 to `-[BWGraph commitConfigurationWithID:error:]` -> `_resolveFormats:` -> `-[BWNodeConnection
resolveCommonBufferFormat]` (userland/camera/README.md). Tests: `tests/synthetic.rs` `immediates_and_objc_stubs`.

```sh
ONEIOS_DSC_DIR=<cache folder> tools/oneios-tool/tests/sym/compare-golden.sh
```

The script writes two stand-in logs from the cache (`oneios-tool debug sym-make-log`, fixed seeds: the addresses
`tests/sym/make-log.py` drew, which it replaced on 2026-11-21; the run after that: 18 of 18 again), takes its 18 address
sets from them, and compares `sym`'s stdout and exit status with `tests/sym/golden/24A446.txt`: per set, the
SHA-256 of the arguments, of `dsc.py`'s stdout, and its status, taken from the last run of both tools. Result
after `dsc.py` was deleted (2026-11-12, the cache copied out of the image with `apfs-copy`): 18 of 18 the same.
With another cache the sets are other addresses and the script says "other arguments".

**The comparison that froze them** (`tests/sym/compare-python.sh`, in git up to commit `06a9222`):

Result on Linux x86_64 (2026-11-12): **18 of 18 address sets byte for byte the same as `dsc.py`**, exit status
included. The box has no log from the phone, so the sets come from two stand-in logs that `make-log.py` wrote from
the real 24A446 cache (return addresses after real `bl` instructions, slides `0xedb4000` and `0x124d8000`; the
frames are drawn at random, not real call chains). The cache was read through apfs-fuse, where `.symbols` is
decompressed on every read: that is why `dsc.py` is far slower here than on the Mac.

| Case | Same | `dsc.py` | `oneios-tool sym` |
|---|---|---|---|
| a1-a4: whole thread backtraces (12-14 addresses), no `--slide` | yes (4) | 35-63 s | 0.16-0.25 s |
| a5, a6: crash backtraces (6 addresses), no `--slide` | yes (2) | 15-80 s | 0.19-0.85 s |
| b: the same six with `--slide` | yes (6) | 5-20 s | 0.002-0.44 s |
| c1, c2: addresses outside the cache | yes (2) | 4-6 s | 0.03-0.19 s |
| d1, d2: 2 addresses and 1 address ("NOT reliable") | yes (2) | 35-55 s | 0.10-0.19 s |
| e1: 4000 addresses with `--slide` | yes | 94 s | 14.4 s |
| e2: the same 4000, no `--slide` | yes | 649 s | 1.7 s |

**The 14.4 s of e1 was not apfs-fuse and not the tool** (settled in the third round): with `--slide` given, `sym`
never opens the cache (the same 0.03 s with no cache folder, with a local copy and through a fresh apfs-fuse
mount, the index warm; the same output each time). The time is the index's own pages coming from the disk: with
the four index files dropped from the page cache the same command takes 1.7-1.8 s, and in the comparison run it
was the first use of a just-built 1.07 GiB index on a disk that other jobs were writing. Nothing was changed.

The index: built in 26.4 s (1068.8 MiB; 4,696 images, 11,365,799 symbols kept). The Mac's run of the first round
(18 of 18 on sets from four real logs; `dsc.py` 0.03-53 s, `sym` 3-170 ms) is in [todo_rust.md](../todo_rust.md).
Not compared on Linux: address sets from real phone logs (none on the box).

## sym macho

`oneios-tool sym macho` inspects standalone 64-bit arm64/arm64e Mach-O binaries (including fat/universal archives,
selecting the arm64e slice first, then arm64) without invoking external `llvm-objdump` or `llvm-mc` processes. It
uses `object` for Mach-O/fat/segment/section/symbol/indirect-symbol parsing and `yaxpeax-arm` (`yaxpeax-arch`) for
pure-Rust AArch64/arm64e disassembly (including PAC instructions such as `pacibsp`, `autibsp`, `blraa`, `braa`, and
`retab`), layered with Apple-specific arm64e dyld chained-fixup, `__objc_stubs`, and `__cfstring` resolution.

```sh
oneios-tool sym macho sections FILE                    # segments and sections with VMA, size, file offset, protections
oneios-tool sym macho strings FILE [--grep PAT] [--limit N]   # __cstring, __oslogstring, and C-string literal sections with CFString links
oneios-tool sym macho imports FILE [--grep PAT] [--all]       # __auth_stubs / __stubs VMA -> imported symbol (--all adds __objc_stubs and GOT)
oneios-tool sym macho xref FILE TARGET [--limit N]     # single-pass __text scan (adrp+add/ldr/str, adr, b/bl, cond branches, __cfstring)
oneios-tool sym macho dis FILE VMA [COUNT]             # bounded pure-Rust disassembly (default 40, max 4096) with stub/symbol/string notes
oneios-tool sym macho read FILE VMA [COUNT] [--width 4|8]     # dump u32/u64 words with PAC/chained-pointer decoding and vtable/CFString notes
```

`xref` accepts a hex VMA (`0x...`), a symbol/stub name, or a string substring, automatically expanding any matched C
string to its `__cfstring` entry and reporting xrefs to both. `sym dis` also uses `yaxpeax-arm` directly with no
external `llvm-mc` dependency. Host-tested via synthetic arm64e/fat Mach-O fixtures in `crates/oneios-sym/src/macho.rs`.

## sym kernel

`oneios-tool sym kernel` names the kernel addresses of an xnuhost panic: the member and segment of the kernel
collection (`kernel.kc`) each one is in, the function + offset, and for the kernel itself file:line and the
inlined frames from the unprelinked kernel (`xnu.macho`). `sym` names user addresses only (the dyld shared cache);
the frames of the phone's panic of 2026-11-12 23:15 were named by hand with `atos` on the Mac. Crate
`crates/oneios-ksym`; added 2026-11-13 on Linux.

```sh
oneios-tool sym kernel LOG                          # every panic block of an xnuhost session log (`-`: standard input)
oneios-tool sym kernel 0xfffffff00b54c094 ...       # addresses by hand (hex): of the collection, or running ones with --slide
oneios-tool sym kernel --symbol tcp_input           # where a function is: in the collection, in xnu.macho, running
oneios-tool sym kernel --xnu 0xfffffff007789b78     # an address of xnu.macho, as atos and llvm-symbolizer take them
oneios-tool sym kernel index [--force]              # build the index now; prints every kernel segment's move
oneios-tool log panic LOG                           # the same panic blocks, from the log tool
oneios-tool log stacks LOG                          # ends with them when the log has a panic
#   --kc PATH/kernel.kc  --kernel PATH/xnu.macho  --dsym PATH  --no-kernel  --slide HEX  --index DIR
#   -f text|json  --full-paths  --return  --no-call-sites  --stdin  --rehash  -j N
```

**The files.** `--kc` and `--kernel`, else `ONEIOS_KC` and `ONEIOS_KERNEL`, else the newest
`out/kernel/*/kernel.kc` and the `xnu.macho` that its prelink record names (`kernel.kc.build.json` beside it:
`inputs.kernel.path` or any `out/kernel/current-hosted*/xnu.macho` with `inputs.kernel.sha256`), else the newest
`out/kernel/current-hosted*/xnu.macho`. In a git worktree under `.claude/worktrees/` the checkout's own `out/` is
searched too. The output starts with the two paths and their SHA-256 (kept in `out/ksym-index/hashes.json` with the
size and time they were taken at, so a later call does not hash 93 MB again; `--rehash` does), where the DWARF came
from, and whether the two belong together: a `WARNING` when the record names another kernel, when a kernel segment
has another size in the two files, or when the symbols the collection keeps for the kernel (70,579 here) are not
all where this kernel's symbols land.

**Addresses.** Four kinds, told apart by where they lie:

| Address | From | Rule |
|---|---|---|
| in the collection | `panic(cpu N caller 0x...)` (also a head whose first letters the console lost: `anic(cpu 0 caller 0x...)`, the phone's panic of 2026-11-23; `oneios_common::panic_head` takes `anic`, `nic`, `ic`, `c` or none before `(cpu N caller 0x` at the start of a guest line, and `panic(cpu ` anywhere. `log summary`, `log timeline`, `phone log --panic` and the cycle's panic marker use the same rule), the `frame 0x...` lines (`hosted_panic` prints them `- vm_kernel_slide`) | the fileset's `LC_FILESET_ENTRY` members and each member's `LC_SEGMENT_64`s are read; the smallest segment that holds the address gives member and segment (every kext lists the shared `__LINKEDIT`: the first member has it) |
| in `com.apple.kernel` | the same | **xnu.macho address = address - (the segment's vmaddr in the collection - the same segment's vmaddr in xnu.macho), per segment.** The prelink places each segment on its own: here `__TEXT` moves by `0x180000`, `__DATA_CONST` by `0xc24000`, `__TEXT_EXEC` and `__KLD` by `0x386c000`, `__DATA` by `0x3a28000` (`sym kernel index` prints all ten). A symbol moves with the segment of its section (`n_sect`), not of its address: an end label sits on the next segment's first address, and `__LAST` has no size |
| of the running kernel (the "physical aperture") | the fault's `pc` and `lr`, in the panic's text and in its register dump | **collection address = running address - slide** (modulo 2^64), **slide = RAM - link base**. xnuhost maps the guest's RAM once, at `0x2000000000 + (link base mod 2 MiB)` (`runtime/xnuhost/src/mem.rs`, retried 16 GiB higher), copies every segment of the collection to `RAM + (vmaddr - link base)` (`runtime/loader/src/boot.rs`; link base = the lowest vmaddr of the collection's own segments, `macho.rs`) and runs it there with physical = virtual (`docs/booter.md` 2.2). The log has all three numbers: `kernel: ... link base 0xfffffff007004000` and `memory: N MiB at 0x2000004000, physical = virtual (slide 0x2ff9000000)`. So `pc 0x200454c094` is `0xfffffff00b54c094`, the panic's first `frame` line, and `lr 0x2003ff1038` is `0xfffffff00aff1038`, `0x7138` bytes after the `tcp_input` frame. `--slide HEX` gives the slide for addresses by hand or a log cut before its `memory:` line; the tool warns when the log's slide is not RAM - link base or its link base is not this collection's |
| anything else | | said in the line (`not in the collection (A to B); as an address of the running kernel (slide S) it is X: not in it either`), never dropped |

**Names.** Function + offset is the nearest symbol at or below the address in the same member and segment: for
the kernel from `xnu.macho`'s symbol table (C++ demangled; of two names of one address the one the DWARF gives
the function, else the last external one, so `_start` and not the `LowResetVectorEnd` label before it), for
another member from its own symbol table in the collection. **This collection keeps no symbols of its 134 kexts**,
so a kext frame is `member segment  __TEXT_EXEC+0xOFFSET`; kexts are at the kernelcache's addresses, so the
address is the one a disassembler of `kernelcache.macho` shows. `--no-kernel` (or no `xnu.macho`) names the kernel
from the symbols the collection keeps for it, without file:line.

**DWARF** is read by `addr2line` (on `gimli`) from where it is, in this order: `--dsym PATH`; `xnu.macho`'s own
`__DWARF` sections; a `.dSYM` in `xnu.macho`'s folder with its UUID; the kernel's **debug map**. The Linux build
has the last: `xnu.macho` carries no DWARF and no dSYM (`mach.development.bcm2837.dSYM` in the build tree is
empty), its 1,070 `N_OSO` stabs name the object files and archive members of the build tree
(`out/kernel-hosted-*/...`), which hold the DWARF. An object file whose time is not the one its stab recorded was
rebuilt since the link: its functions get no lines and the head says how many (lines of another build would be
wrong ones). `llvm-symbolizer` and `llvm-addr2line` do not read a debug map: on `xnu.macho` they give function
names only.

**The index** (`out/ksym-index/<kernel.kc SHA-256>/<xnu.macho SHA-256>/`, `kc-only` without a kernel;
`ONEIOS_KSYM_INDEX` or `--index` for another folder) is built by the first call for a pair of files: the members
and segments, every symbol at its collection address, and file, line and inlined frames of **every instruction of
the kernel** (2,471,575 addresses asked of `addr2line`, 761,328 runs of equal answers). `index.bin` 23.2 MiB,
`meta.json` 0.1 MiB. After that a call reads neither the collection nor the kernel nor an object file, so the
index stays right when the next kernel build replaces the object files. The threads (`-j N`, default: the CPUs)
each take a share of the addresses; `index.bin` is the same file for 1, 3 and 4 threads. Times on the Linux PC (4
CPUs; other agents' builds were running, load 3 to 12): **the first call for a pair 2.2 to 4.4 s** (the index
1.3 to 3.7 s with 4 threads; with `-j2` 1.7 to 2.8 s at load 3 and 6 to 9 s at load 8 to 12; hashing the two files
once is about 0.7 s), **later calls 4 to 10 ms** for a panic block of 19 addresses, the process from start to end
(0.18 s in one call; a guess: the index was no longer in memory. Not looked into).

**Output.** One line per address, `ADDRESS  member segment  function+offset  (file:line)`; in a panic block the
line starts with what the address is (`caller`, `pc`, `lr`, `frame`). The file:line is the place in the function
itself; the functions inlined there follow, each indented under the one it was inlined into, the last one being
where the address is. `caller`, `lr` and `frame` are return addresses: when the call (4 bytes before) is on
another line or in another function, a line `the call, at ADDRESS: ...` says where (`--no-call-sites` leaves it
out; a call that never returns can be the last instruction of its function, and then the return address is the
next function's first). `-f json` has every field (the address as given, `space`, `kc_address`,
`kernel_address`, `member`, `segment`, `symbol`, `raw_symbol`, `offset`, `frames` with whole paths and mangled
names, `call_site`, `note`). From the stand-in log of this box's kernel:

```
panic at xnuhost.log line 6 (cpu 4): Unexpected fault in kernel physical aperture at pc 0x00000020044edcd8, lr 0x0000002003ffe0cc (saved state: ...)
  running address = collection address + slide 0x2ff9000000 (RAM 0x2000004000 - link base 0xfffffff007004000)
  caller 0xfffffff00b4e80a4  com.apple.kernel __TEXT_EXEC  sleh_synchronous_sp1+0x54  (sleh.c:689)
             the call, at 0xfffffff00b4e80a0: sleh_synchronous_sp1+0x50  (sleh.c:681)
  pc     0x20044edcd8 (running; 0xfffffff00b4edcd8 in the collection)  com.apple.kernel __TEXT_EXEC  __ubsan_handle_mul_overflow_minimal+0x0  (ubsan_minimal.c:165)
  lr     0x2003ffe0cc (running; 0xfffffff00affe0cc in the collection)  com.apple.kernel __TEXT_EXEC  compute_iaj+0x1ec  (tcp_input.c:453)
               inlined compute_iaj_meat  (tcp_input.c:0)
             the call, at 0xfffffff00affe0c8: compute_iaj+0x1e8  (tcp_input.c:453)
                 inlined compute_iaj_meat  (tcp_input.c:439)
  frame  0xfffffff00adcbc30  com.apple.kernel __TEXT_EXEC  sleh_synchronous+0xc18  (sleh.c:999)
               inlined handle_abort  (sleh.c:1572)
                 inlined handle_kernel_abort  (sleh.c:2717)
  frame  0xfffffff00add05b4  com.apple.kernel __TEXT_EXEC  hosted_exception_upcall_entry+0x18
  frame  0xfffffff00aff70b4  com.apple.kernel __TEXT_EXEC  tcp_input+0x153c  (tcp_input.c:3723)
             the call, at 0xfffffff00aff70b0: tcp_input+0x1538  (tcp_input.c:3721)
```

### The comparison

```sh
tools/oneios-tool/tests/ksym/compare.sh                    # the pair `sym kernel` finds under out/kernel
tools/oneios-tool/tests/ksym/compare.sh KC KERNEL [LOG]    # these files; LOG: a real xnuhost session log
#   DSYM=PATH (the kernel's dSYM, when its object files are not on this machine)  SAMPLE=N  KEEP=1
```

The reference is `llvm-symbolizer --inlining --no-demangle` (LLVM 23.1.4) on a dSYM that `dsymutil` makes from the
same `xnu.macho` (5.6 s): LLVM's DWARF linker and reader against `addr2line` reading the object files through the
debug map. The Mac's log and kernel of the 2026-11-12 panic are not on this box (and a Linux-built kernel has
other addresses), so without `LOG` the script's log is a stand-in that `oneios-tool debug ksym-make-log` writes from the
two files: the panic's 17 functions in order, for each a return address after its `bl` to the function above it
in the backtrace (else after the middle one of its calls), the pc on the first frame, the lr after
`compute_iaj`'s call of the handler, both as running addresses with slide `0x2ff9000000`. The collection addresses
come from the test's own reader (`oneios-tool debug kcmap`, crate `oneios-testkit`: byte reads over a map, no Mach-O library), not from the
tool. `handle_kernel_abort` is not a symbol of the Linux build (inlined into `sleh_synchronous`): 16 frame lines.

Result on Linux x86_64 (2026-11-13), three pairs: `kernel.kc` `ffbe95f7` with `xnu.macho` `13ed0b70` (`pc`),
`cdd98e7e` with `399f50fa` (`pc2`), `ff87a7ee` with `be249267` (`fpr2`, the tool's own choice). **Every check the
same on all three:**

| Check | Result |
|---|---|
| the log's 19 addresses (caller, pc, lr, 16 frames): function, file:line and every inlined frame against `llvm-symbolizer` | 19 of 19 the same, per pair (17 with file:line; `hosted_exception_upcall_entry` and `Call_continuation` are assembly: function + offset on both sides) |
| the running pc and lr: collection address + slide = the log's address; the pc is the first frame's address | the same |
| the kernel address and the function `debug ksym-make-log` wrote each address for | 19 of 19 |
| each of the 17 functions' collection address three ways: the tool (`--symbol`), `debug kcmap` with the segment's move, the collection's own symbol table | 17 of 17 |
| every instruction of those 17 functions (11,605) and 20,000 more addresses of `__TEXT_EXEC` | 31,605 of 31,605 the same; 31,062 to 31,065 with file:line, 9,542 to 9,682 of them in inlined code. With `SAMPLE=300000` on `pc`: 311,605 of 311,605 (91,504 in inlined code) |
| the same again with the tool reading the dSYM (`--dsym`) instead of the debug map | the same numbers |
| the collection alone (`--no-kernel`): function + offset from the symbols it keeps | 19 of 19 |

At 16 to 21 of the 31,605 addresses (271 of 311,605) the two tools print different names of one address:
`llvm-symbolizer` takes the outermost function's name from the symbol table and of two names the last
(`inet_arp_handle_input`), the tool the one the DWARF has (`arp_ip_handle_input`). Both are symbols of that
address; the script counts these as the same and prints how many. Names are compared mangled, so the two
demanglers' spellings do not count (`cpp_demangle` writes an inherited constructor
`OSSharedPtr<OSArray>::intrusive_shared_ptr(...)`, LLVM `OSSharedPtr<OSArray>::OSSharedPtr(...)`).

**`compute_iaj` at `tcp_input.c:3723`** (the Mac's `atos -i` showed no inlined frame there). In this box's
kernel (the same source line): `compute_iaj` is **not** inlined into `tcp_input`. Of `tcp_input`'s 6,070
instructions none has `compute_iaj` or `compute_iaj_meat` as an inlined frame; `tcp_input+0x1538` is `bl
compute_iaj` on line 3721 (`compute_iaj(tp);`) and the instruction after it, the return address, is line 3723 (the
next statement), which is what the Mac's frame shows. `compute_iaj_meat` **is** inlined into `compute_iaj` (163 of
its 174 instructions), so the fault's lr in `compute_iaj` names `compute_iaj_meat` as an inlined frame (above).
For the Mac's kernel itself this is not checked: its `xnu.macho` is not here.

**Not run:** the Mac's log (`out/session-logs/2026-11-12/boot-0.1.7b/xnuhost.log`) and its kernel (`kernel.kc`
`8e7f4fdc`): not on this box. With them: `compare.sh PATH/kernel.kc PATH/xnu.macho PATH/xnuhost.log`, and
`DSYM=PATH/xnu.macho.dSYM` (or the Mac's build tree's dSYM) because a Mac-built kernel's debug map names the Mac's
object files; without any DWARF the script compares function names only and says so. Not run on a Mac at all (the
script needs `llvm-symbolizer`, which Xcode does not install). A real panic log from the phone: none on the box;
the block's format is `hosted_panic`'s source and XNU's `panic_with_thread_kernel_state` text.

Unit tests (`crates/oneios-ksym`, no Apple file): 13. A fileset-shaped Mach-O made in the test (two members, the
kernel's `__TEXT` moved by `0x180000` and `__TEXT_EXEC` by `0x3870000` as in the Mac build, a segment of no size,
an end label, two names of one address), the physical-aperture rule on the Mac log's numbers, the index with lines
given by hand, a panic block end to end (text and JSON), the pairing warnings, a debug map whose object files
changed or are gone, the collection alone, a plain kernel in place of a collection. `oneios-log`: 1 more (8).
`cargo test --release` for the whole workspace on Linux (2026-11-13): 73 tests pass (`oneios-common` 3,
`oneios-image` 31 + 1, `oneios-ioslog` 4, `oneios-ksym` 4 + 9, `oneios-log` 8, `oneios-phone` 3, `oneios-prelink`
3, `oneios-sym` 7). Run again after the change, because `sym`'s command line and `log stacks` were touched:
`tests/sym/compare-golden.sh` (18 of 18 sets the same as `dsc.py`'s frozen output) and `tests/log/run.sh` on the
two stand-in logs (33 commands, all status 0, two runs equal). `tests/compare-all.sh` (`compare-python.sh` until 2026-11-21) has the part `ksym`.

Limits:
- Kext frames have no function names (above). The pairing records of the prelink are not used for them.
- No end of a symbol is checked: an address after the last function of a segment gets that function with a large
  offset.
- `hosted_panic` prints at most 24 frames and stops at another stack; the register dump is cut at 1,024 bytes of
  message. A `frame` line joined with another record (text after the address) is not taken as an address.
- The index holds what the object files said when it was built. Built while some were stale, it has no lines for
  their functions until `sym kernel index --force` with the files back (or `--dsym`).
- `xnu.macho`'s own `__DWARF` sections (source 2) were not met in a real file; a dSYM (sources 1 and 3 share the
  reader) and the debug map were.

**`log thermal` (2026-12-03): the thermal bridge's side.** Five tables from the bridge's own lines: the level changes
(`level`, `was`, `by` which rule, and the case/SoC/zone/battery readings), the host's cap steps (`step`, the level,
the mask the P vCPUs sit on), the load line (host CPU %, sys/user/irq, swap in/out, xnuhost %, battery C and state
with the charging current, case C, SoC C and its zone), the clocks line (one row per cpufreq policy: `busy%`,
`mean_mhz`, `top_mhz`, `at_top%`, `under_half%`), and a per-level span summary (changes, total/max seconds, the share
of the boot). The notes end with the bounce count: a level A that returns inside 150 s of leaving (`A -> B -> A`), the
shape of the case rule riding its SLEEPING threshold when the phone runs hot — one cap toggle each (thermal_step
re-places every vCPU). Built from the 2026-12-03 S24 Ultra sessions, where the case rode 47-50 C: 15 SLEEPING-in,
12 out. Tested: `cargo test -p oneios-log` (`synthetic.rs` `thermal_report`).
