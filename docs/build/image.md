# Prepare a fresh image

[Build guide](../building.md)

Use this procedure only when a new image is in scope. To modify an installed guest, use the [phone guide](phone.md#6-on-the-phone).

- [1. The iOS 27 image set](#1-the-ios-27-image-set)
- [The iOS 16.5 (20F66) image set for the Galaxy A56 and A55 (2026-11-23)](#the-ios-165-20f66-image-set-for-the-galaxy-a56-and-a55-2026-11-23)

## 1. The iOS 27 image set

For a fresh 24A446 or 24B156 image on which HEIC/HEVC Camera capture is not usable, add
`--tweak-arg --camera-most-compatible` to the normal `oneios-tool build image` command. The camera plug-in
and tweaks must be enabled. This seeds JPEG/H.264 only if Camera has no saved format; it neither disables the
hardware encoder nor repairs preview. See [the userland tweak](../userland.md#1-how-to-run-it).

```sh
# The default hosted target; use ios-27.0.1-iPhone18,2.toml explicitly for 24A446.
P='profiles/ios-27.2.1-iPhone18,2.toml'
oneios-tool build fetch --list "$P"                  # optional: compare the profile with Apple's IPSW (about 1 MiB)
scripts/bg.sh fetch oneios-tool build fetch "$P"     # 10.91 GiB of the IPSW's members from Apple, into inputs/24B156/
                                                    # (the OS and SystemOS images are decrypted by
                                                    # `oneios-tool image aea-decrypt`, the key from Apple's
                                                    # key service: no `ipsw` program since 2026-11-21)
scripts/image/kernel-inputs.sh "$P"                 # Apple's kernelcache and device tree -> out/kernel-inputs/24B156/
                                                    # (without inputs/24B156/ it fetches only those members)
```

`kernel-inputs.sh` decodes the two IM4P members (the kernelcache's payload is LZFSE) with `oneios-tool image im4p` (since
2026-11-13 always; before, `imagetool.py im4p` when the
`lzfse` program is on `PATH`, and otherwise with `oneios-tool image im4p` (LZFSE by the `lzfse_rust` crate, no other
program; build it with `cargo build --release --manifest-path tools/oneios-tool/Cargo.toml`, section 10).
`IM4P_TOOL=PATH` names a `oneios-tool` binary and makes it the decoder in either case. Whichever ran, the script then
checks `kernelcache.macho` against the SHA-256 the kernel profile pins (`kernel/unixnu/profiles/os/ios-27.2.1-24B156/
profile.toml`, `kernelcache_sha256`) and stops when it differs. On the Linux PC on 2026-11-12, for 24A446 without `lzfse`:
78135296 bytes, sha256 `349c4692...0c57e3`, the pinned one (which was made with the `lzfse` program on the Mac), in
0.7 s. Not compared: the two decoders run side by side on one host (no `lzfse` program on the PC).

The set is built after `kernel.kc` exists (step 3), so that it carries the kernel:

```sh
scripts/bg.sh image oneios-tool build image "$P" --repo . --no-fetch --pack --kernel-kc out/kernel/24B156/kernel.kc
# -> out/image/24B156/ and out/image/OneiOS_iOS27.2.1_24B156_iPhone18-2.tar.zst (+ .sha256)
oneios-tool image verify out/image/OneiOS_iOS27.2.1_24B156_iPhone18-2.tar.zst
```

`--no-kernel` builds a set without one (for work on the images only). `--vm-backend xnuhost|auto|kvm|gunyah` (default
`xnuhost`, byte-for-byte unchanged when omitted; `--help` prints all options) selects the target VM backend for unlocked
Android devices running the opt-in native-EL1 virtio XNU + Project Treble path ([gunyah.md](../gunyah.md); **host-tested
only — not yet booted on a phone**):

```sh
# Native VM examples use the separate 24A446 native kernel and matching image profile.
P_VM='profiles/ios-27.0.1-iPhone18,2.toml'
# Primary unlocked generic path (/dev/kvm + Project Treble hw-backend=auto; no Gunyah needed)
scripts/bg.sh image oneios-tool build image "$P_VM" --repo . --no-fetch --vm-backend kvm --kernel-kc out/kernel-native-vm/24A446/kernel.kc
# Or auto-detect (KVM, then Gunyah, else xnuhost) / Snapdragon unlocked Gunyah workaround:
scripts/bg.sh image oneios-tool build image "$P_VM" --repo . --no-fetch --vm-backend auto --kernel-kc out/kernel-native-vm/24A446/kernel.kc
scripts/bg.sh image oneios-tool build image "$P_VM" --repo . --no-fetch --vm-backend gunyah --kernel-kc out/kernel-native-vm/24A446/kernel.kc
```

**The FairPlay kit (`--patch-fairplay`, 2026-12-03; default on in this branch).** Use `--no-fairplay` to leave
it out. The Rust builder verifies the local materials are present
(`inputs/corefp` or `out/corefp`, git-ignored; `COREFP_SRC=APK|DIR` names another source — nothing is
downloaded at patch time) and hands them to the guest as `overlay/userland/corefp` plus the Data
seed's `/private/var/oneios/corefp` (`scripts/image/corefp-stage.sh` → `oneios-tool image
fairplay-patch`). The actual FairPlay piece is the kernel-side **FairPlayIOKit bridge** (kernel
series 0118, `oneios-tool kernel gen fairplay`, on by default in this branch — `oneios-fairplay=0` disables; build the kernel
with the archive and pass it as `--kernel-kc`). What it is and its honest limits:
[userland.md](../userland.md) 4a. On an **already-built** set the same patch runs in place:
`oneios-tool image fairplay-patch out/image/24B156 --kernel /path/kernel.kc` (section 10 "corefp").

**On the phone, from the installed Apple Music (2026-12-10).** A set already staged on the phone takes the same
kit from the phone's own Apple Music, no PC and no download, through `oneios-tool image corefp-place --stage
STAGE --out DIR` (`--apk FILE`... for the package's APKs, or `--libs DIR` for an extracted set; `--stage` is the
stage holding `image/`, `--out` an empty folder the tool writes into). Its inputs are the installed package (the
app reads its base APK) and the staged set's `manifest.json`; its output is `DIR/overlay/userland/corefp/...`
(the `.so` set, `corefp.json`, `STAGED.txt`) and `DIR/manifest.json` (the set's manifest with one entry per new
file). It prints one `@@COREFP file: PATH SHA256 BYTES` per file and `@@COREFP placed: N files; manifest.json SHA
BYTES; CoreFP SHA`; a readable package with no `libCoreFP.so` is `@@COREFP none:` (status 0), a broken one is
`@@COREFP error:` (status 1). The OneOS app's iOS 27 menu → *Put Apple Music's FairPlay kit into the image* runs
root's `corefp-place APK`, which checks every line and moves the files into `image/`, rewriting `image.sha256`,
`image.ids` and `manifest.json` atomically. [corefp.md](../corefp.md) has it, and what the boot must show. Host-tested
(not phone-booted).

**When Apple Music is not installed (2026-12-11).** `oneios-tool corefp fetch --out DIR` downloads Apple
Music's APKs from APKPure into an empty DIR, for `corefp-place --apk` above: the newest build of
`com.apple.android.music` (then `com.apple.android.music.india`) holding `lib/arm64-v8a/libCoreFP.so` (an
`.apk`, or an `.xapk` bundle when APKPure splits the build; `corefp-place --apk` reads either). The protocol
is EFF apkeep's APKPure backend (`external/Apkeep` at the pin in `scripts/setup/get-references.sh`, MIT),
re-implemented with plain streaming GETs — APKPure's CDN answers HEAD with 405, so the resumable downloader
cannot be used. It prints one `@@APKFET file: NAME SHA256 BYTES` line, then `@@APKFET fetched: ...`;
`@@APKFET none:` (exit 0, DIR left empty) when no package has an arm64 build with the library. The fetched
APKs are never installed or trusted: `corefp-place` only extracts the library, whose CDHash the set's
`owner-trust.json` then pins. Host-tested (not phone-booted).

For `auto`, `kvm`, or `gunyah`, the builder inspects the sibling kernel build record (`xnu.macho.build.json` /
`${kernel%.kc}.build.json`) and refuses a hosted `oneios_hosted_defconfig` (`CONFIG_XNU_HOSTED=y`) kernel unless
`--allow-hosted-kernel` is passed, and writes `vm-backend=<val>` and `hw-backend=auto` into
`overlay/userland/xnuhost.conf` (excluded from manifest hashing and still overridable by
`/data/local/tmp/oneios/config/xnuhost.conf`). Fast host test (no Apple files, no IPSW):
`bash scripts/image/test-vm-backend.sh`. The userland hook runs by default: since
2026-11-21 the Rust one, `oneios-tool image tweaks hook` (the same seed and overlay byte for byte as the Python
`userland/image-hook`, deleted the same day with the old builder's `--python-hook`; `--no-hook` builds without the root
tweaks; `tools/oneios-tool/README.md` "image tweaks"). The Rust builder writes the hook and APFS seed records
directly, with no Python or nested image tool. Format: [image-format.md](../image-format.md).

**The same in one process, without bash, apfs-fuse or Python: `oneios-tool image build`** (2026-11-21; it is what
the OneOS app's Make iOS image runs on the phone, `serve`'s `make-image`). It fetches the members (unless
`--no-fetch`), reads `/private/var` with the tool's own APFS reader, prelinks a hosted `xnu.macho` with Apple's
kernelcache (or takes `--kernel-kc FILE`), writes the manifest and checks the set:

```sh
oneios-tool image build "$P" --indir inputs/24B156 --out out/image/24B156-rust \
  --xnu RUNTIME/kernel/xnu.macho --repo . --kernelcache -        # RUNTIME: an unpacked runtime package (v0.1.12 has the kernel)
```

The root tweaks run in it (oneios-tweaks; `--repo` gives image-hook's defaults, `--no-tweaks` leaves them out). On the
phone (`serve make-image`) the Metal plug-in and the capture plug-in are the staged runtime's `lib/guest/` ones when the
request gives none and the bundle is for the image; the build says which in its `Metal plug-in: ...` line
([image-format.md](../image-format.md), "The Metal plug-in of an image made on the phone"). It
decrypts the AEA images itself since 2026-11-21 (`image aea-decrypt`'s library, the key from Apple's key service
kept in INDIR/.aea-keys/, the plain SHA-256 the profile's pin), when INDIR does not hold them decrypted already.
Compared on the Linux PC: without tweaks the set is build.sh's `--no-hook` set, every file's SHA-256
and `manifest.json` byte for byte; with them every file but `manifest.json` is the set of build.sh with the Python
hook (`data.seed` `27ec4e10...`), the manifest differing only in the hook's own record; `kernel.kc` is the
prelink's; 19 to 21 s from inputs that are there, 30 s with the fetch's check against Apple's IPSW, 1.07 GB peak
memory ([tools/oneios-tool/README.md](../../tools/oneios-tool/README.md) "image build"). Since 2026-11-21 the tools no
longer write Python's bytes (serde_json, the `tar` and `plist` crates): the same inputs now give `data.seed`
`5406d527...` (the same entries; [image-format.md](../image-format.md) section 5), `kernel.kc` `276aadac...` as before.

**On macOS** the commands are the same and need no `sudo`. The fetch decrypts with `oneios-tool image aea-decrypt` (the macOS `ipsw` release until 2026-11-21). The
image build attaches the three images with `hdiutil` (read-only, owners ignored) and reads the owners of
`/private/var` from the OS image's own APFS records (image-format.md section 8). Tools: Homebrew's `zstd`, and
`uv pip install --python "$(command -v python3)" pyyaml mako meson` for section 9. Run on the Mac on 2026-11-12:
the fetch took 62 minutes (10.6 GiB at about 3 MB/s, then both decryptions), the image build 2 minutes with the
archive (11.15 GB). The three images and the trust files are byte for byte the Linux PC's (the phone's manifest).

### The iOS 16.5 (20F66) image set for the Galaxy A56 and A55 (2026-11-23)

The set is iOS 16.5's own (docs/a56.md, docs/a55.md): every file from Apple's iPhone X restore file, except `kernel.kc`,
which is the 24A446 one (section 3; `HOSTED_OUT=a56` below is the same series as the release kernel). One profile and
one built set serve both phones (the host phone does not enter the set). Selecting 20F66 in `serve`
continues to select the 24A446 kernel and pairing files, even when 24B156 is the runtime archive
default. The commands as
run on the Linux PC (20 cores; the OS image is a UDIF disk image, which `image build` converts: docs/image-format.md):

```sh
T=tools/oneios-tool/target/release/oneios-tool
P=profiles/ios-16.5-a56.toml
$T image check-ipsw "$P"                              # 11 members, 5.43 GiB; "ok: ... matches" Apple's file
$T image fetch "$P" inputs/20F66 -j 8                 # 186 s from Apple's CDN
$T image build "$P" --indir inputs/20F66 --out out/image/20F66 --work out/image/.work-20F66 --no-fetch \
  --kernel-kc out/kernel/a56-24A446/kernel.kc         # 10 s: the UDIF to raw APFS (6 s alone), the seed, the
                                                      # root tweaks, the manifest, verify with the compressed files
```

Result: 22 files, 8,979,698,218 bytes, `manifest.json` `9ef3423d...`; `os.img` `9f430a58...` (5,628,755,968 bytes),
165,519 of its 179,361 files kept compressed and all readable (`image apfs-check`). On a phone the OneOS app's Make
iOS image runs the same build with the runtime's `lib/profiles/ios-16.5-a56.toml` and its own prelink of the
24A446 kernel (the app fetches Apple's 24A446 kernelcache first, as Update the kernel does). **Not booted**: there is
no A56 or A55 here. The Galaxy A55 takes the same set with its `galaxy-a55` host row (2D first; docs/a55.md).
