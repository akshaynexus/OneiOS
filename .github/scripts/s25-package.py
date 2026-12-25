#!/usr/bin/env python3
"""Put rebuilt xnuhost, ikernel and oneios-tool into the official runtime package. Every other file stays byte for byte.

  s25-package.py OFFICIAL.tar.zst NEW_DIR VERSION COMMIT OUT.tar.zst
"""
import hashlib, io, json, re, subprocess, sys, tarfile

OFFICIAL = "d5797992c9aa7a29d539399d9c077cb360b8f2e81b4ff7c1af5313caa30431b6"  # v0.1.114
SWAP = ("bin/xnuhost", "bin/ikernel", "bin/oneios-tool")


def unpack(path):
    data = subprocess.run(["zstd", "-dc", "--long=27", path], check=True, stdout=subprocess.PIPE).stdout
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        return [(m, tar.extractfile(m).read() if m.isfile() else None) for m in tar.getmembers()]


def check(members):
    files = {m.name: (m, body) for m, body in members if body is not None}
    manifest = json.loads(files["runtime.json"][1])
    listed = {f["path"]: f for f in manifest["files"]}
    assert set(listed) == set(files) - {"runtime.json"}, "file list differs"
    for path, f in listed.items():
        member, body = files[path]
        assert (len(body), hashlib.sha256(body).hexdigest()) == (f["size"], f["sha256"]), path
        assert member.mode == int(f.get("mode", "0644"), 8), path
    return manifest, files


def words(body):
    return set(re.findall(rb"[A-Za-z_][A-Za-z0-9_./-]{9,60}", body))


def main():
    source, new_dir, version, commit, out = sys.argv[1:]
    with open(source, "rb") as f:
        assert hashlib.file_digest(f, "sha256").hexdigest() == OFFICIAL, "not the official package"
    members = unpack(source)
    manifest, old = check(members)
    fresh = {}
    for path in SWAP:
        body = open(f"{new_dir}/{path.rsplit('/', 1)[1]}", "rb").read()
        before = old[path][1]
        # The same kind of program for the same CPU, and about the same size: a build without a part would shrink.
        assert body[:20] == before[:20], f"{path}: another ELF kind"
        assert 0.9 < len(body) / len(before) < 1.1, f"{path}: {len(before)} -> {len(body)} bytes"
        print(f"::notice::{path} {len(before)} -> {len(body)} bytes {hashlib.sha256(body).hexdigest()}")
        # What the official program names and this one does not. Paths of the compiler and crates differ by build.
        # Mangled Rust symbols (Nt, INt) differ by crate hash.
        gone = sorted(w.decode() for w in words(before) if w not in body and not re.search(rb"rust|cargo|/src/|\.rs|Nt|_ZN|Cs[a-z0-9]", w))
        print(f"::notice::{path}: {len(words(before))} words, {len(gone)} not in the new one: {' '.join(gone)[:3000]}")
        fresh[path] = body
    for f in manifest["files"]:
        if f["path"] in fresh:
            body = fresh[f["path"]]
            f["size"], f["sha256"] = len(body), hashlib.sha256(body).hexdigest()
    manifest["version"] = version
    manifest["git"] = {"commit": commit, "dirty": False}
    fresh["runtime.json"] = (json.dumps(manifest, indent=2) + "\n").encode()
    packed = io.BytesIO()
    with tarfile.open(fileobj=packed, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for member, body in members:
            body = fresh.get(member.name, body)
            if body is not None:
                member.size = len(body)
            tar.addfile(member, None if body is None else io.BytesIO(body))
    subprocess.run(["zstd", "-q", "-f", "-19", "--long=27", "-T0", "-o", out], input=packed.getvalue(), check=True)
    result, files = check(unpack(out))
    changed = sorted(p for p in files if files[p][1] != old[p][1])
    assert changed == sorted([*SWAP, "runtime.json"]) and len(files) == len(old), changed
    digest = hashlib.sha256(open(out, "rb").read()).hexdigest()
    print(f"::notice::{out.rsplit('/', 1)[-1]} {result['version']}: {len(files)} files, changed {changed}, sha256 {digest}")


main()
