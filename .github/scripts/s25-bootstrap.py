#!/usr/bin/env python3
"""Add ldid (with what it needs) and OneInstaller to jb.tar.gz, and pack everything as root.

  s25-bootstrap.py jb.tar.gz OneInstaller.app OUT.tar.gz
"""
import gzip, hashlib, os, re, shutil, subprocess, sys, tarfile, tempfile, urllib.request

REPO = "https://apt.procurs.us/"
INDEX = REPO + "dists/1900/main/binary-iphoneos-arm64/Packages"


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
    with urllib.request.urlopen(request, timeout=120) as r:
        return r.read()


def stanzas(text):
    for block in re.split(r"\n\s*\n", text.strip()):
        fields = {}
        for line in block.splitlines():
            if line[:1] not in " \t" and ":" in line:
                key, value = line.split(":", 1)
                fields[key] = value.strip()
        if "Package" in fields:
            yield fields


def names(value):
    """Each requirement as the list of packages that meet it."""
    return [[re.split(r"[\s(:]", a.strip())[0] for a in need.split("|")] for need in value.split(",") if need.strip()]


def main():
    source, app, out = sys.argv[1:]
    work = tempfile.mkdtemp()
    jb = f"{work}/jb"
    os.mkdir(jb)
    subprocess.run(["tar", "-xzf", source, "-C", jb], check=True)
    status = f"{jb}/Library/dpkg/status"
    have = set()
    for s in stanzas(open(status, encoding="utf-8").read()):
        if "installed" in s.get("Status", "").split():
            have.add(s["Package"])
            have.update(p for need in names(s.get("Provides", "")) for p in need)
    print(f"::notice::bootstrap: {len(have)} packages and names, dpkg {'dpkg' in have}, apt {'apt' in have}, ldid {'ldid' in have}")
    assert {"dpkg", "apt"} <= have
    index = {}
    for s in stanzas(fetch(INDEX).decode("utf-8")):
        index[s["Package"]] = s  # the last entry is the newest
    todo, added = ["ldid"], []
    while todo:
        name = todo.pop()
        if name in have:
            continue
        s = index[name]
        have.add(name)
        have.update(p for need in names(s.get("Provides", "")) for p in need)
        added.append(name)
        for field in ("Pre-Depends", "Depends"):
            for need in names(s.get(field, "")):
                if not have & set(need):
                    todo.append(next(n for n in need if n in index))
    for name in added:
        s = index[name]
        body = fetch(REPO + s["Filename"])
        assert hashlib.sha256(body).hexdigest() == s["SHA256"], name
        deb, tree = f"{work}/{name}.deb", f"{work}/{name}"
        open(deb, "wb").write(body)
        subprocess.run(["dpkg-deb", "-x", deb, tree], check=True)
        assert os.listdir(tree) == ["var"] and os.listdir(f"{tree}/var") == ["jb"], name
        subprocess.run(["cp", "-a", f"{tree}/var/jb/.", jb], check=True)
        control = subprocess.run(["dpkg-deb", "-f", deb], check=True, stdout=subprocess.PIPE, text=True).stdout.strip()
        lines = control.splitlines()
        with open(status, "a", encoding="utf-8") as f:
            f.write("\n" + "\n".join([lines[0], "Status: install ok installed", *lines[1:]]) + "\n")
        listing = ["/."]
        for root, dirs, files in os.walk(tree):
            listing += [f"{root}/{n}".removeprefix(tree) for n in sorted(dirs + files)]
        open(f"{jb}/Library/dpkg/info/{name}.list", "w").write("\n".join(listing) + "\n")
        print(f"::notice::added {name} {s['Version']}")
    applications = f"{jb}/Applications"
    shutil.rmtree(f"{applications}/OneInstaller.app", ignore_errors=True)
    shutil.copytree(app, f"{applications}/OneInstaller.app", symlinks=True)
    for need in ("usr/bin/dpkg", "usr/bin/apt-get", "usr/bin/ldid", "usr/bin/oneios-ipa", "usr/bin/uicache",
                 "Applications/Sileo.app/Sileo", "Applications/OneInstaller.app/TrollStoreLite",
                 "Applications/OneInstaller.app/trollstorehelper"):
        path = f"{jb}/{need}"
        assert os.path.isfile(path) and os.access(path, os.X_OK), need
    assert os.path.exists(f"{jb}/bin/sh") or os.path.islink(f"{jb}/bin/sh"), "bin/sh"

    def root(member):
        member.uid = member.gid = 0
        member.uname = member.gname = "root"
        if member.isfile() or member.isdir():
            member.mode &= 0o1777
        return member

    with gzip.GzipFile(out, "wb", 9, mtime=0) as z, tarfile.open(fileobj=z, mode="w", format=tarfile.GNU_FORMAT) as tar:
        for name in sorted(os.listdir(jb)):
            tar.add(f"{jb}/{name}", f"./{name}", filter=root)
    digest = hashlib.sha256(open(out, "rb").read()).hexdigest()
    print(f"::notice::{os.path.basename(out)} {os.path.getsize(out)} bytes, sha256 {digest}")


main()
