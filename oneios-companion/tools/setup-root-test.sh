#!/bin/sh
# Runs the setup against the real root script on a PC, in a throwaway root of its own (unshare: no real root, nothing outside it
# changes). The runtime and its tool are stand-ins. Never run it on a phone.
# Usage: sh tools/setup-root-test.sh <core classpath> <oneios_root.sh>
set -eu
[ $# -eq 2 ] || { echo "usage: $0 <core classpath> <oneios_root.sh>" >&2; exit 2; }
if [ -z "${SETUP_TEST_INSIDE:-}" ]; then exec env SETUP_TEST_INSIDE=1 unshare -rmpf sh "$0" "$@"; fi
root=$(mktemp -d)
mount -t tmpfs tmpfs "$root"
for d in usr etc home; do mkdir "$root/$d"; mount --rbind "/$d" "$root/$d"; done
for l in bin sbin lib lib64; do ln -s "usr/$l" "$root/$l"; done
mkdir -p "$root/dev" "$root/proc" "$root/tmp" "$root/data/local/tmp" "$root/system/bin" "$root/w/bin" "$root/w/kernel/24C69" "$root/w/lib/kb/24C69" "$root/w/scripts"
mount --rbind /dev "$root/dev"
mount -t proc proc "$root/proc"
ln -s /bin/sh "$root/system/bin/sh"
cp "$2" "$root/tmp/oneios_root.sh"
cd "$root/w"
printf '#!/bin/sh\nexit 0\n' > bin/xnuhost
head -c 3000000 /dev/urandom > kernel/24C69/xnu.macho
echo '{"build_id":"xnu-9.9.9"}' > kernel/24C69/xnu.macho.build.json
echo '{"kernelcache_sha256":"'"$(printf x | sha256sum | cut -d' ' -f1)"'"}' > lib/kb/24C69/kb.json
for s in oneios_switch.sh oneios_return.sh; do printf '#!/bin/sh\necho "@@REFUSED stand-in"\nexit 1\n' > scripts/$s; done
# The tool's part: reads the request, fills image.new and its lists, answers, and ends when its input closes.
cat > bin/oneios-tool <<'T'
#!/bin/sh
[ "$1" = serve ] || exit 1
S=$3
echo '{"ev":"hello","proto":1,"cmds":["make-image"]}'
read -r r
case "$r" in *'"cmd":"make-image"'*"$S/runtime/kernel/24C69/xnu.macho"*) ;; *) echo '{"ev":"failed","id":"1","code":"usage","text":"bad request"}'; exit ;; esac
echo '{"ev":"step","id":"1","step":"download","text":"Getting iOS"}'
echo '{"format":1,"name":"oneios-image","version":"27.3","build":"24C69"}' > "$S/image.new/manifest.json"
head -c 1000 /dev/zero > "$S/image.new/os.img"
for f in manifest.json os.img; do
    echo "$(sha256sum "$S/image.new/$f" | cut -d' ' -f1)  $f" >> "$S/image.new.sha256"
    echo "$(stat -c '%d:%i:%s:%Y' "$S/image.new/$f") $f" >> "$S/image.new.ids"
done
echo '{"ev":"ok","id":"1","files":2,"format":1,"version":"27.3","build":"24C69"}'
cat > /dev/null
echo '{"ev":"bye"}'
T
chmod 0755 bin/*
{
    printf '{"format":1,"name":"oneios-runtime","version":"9.9.9","arch":"arm64","session_abi":1,"xnuhost":"bin/xnuhost","image_formats":[1],"files":['
    c=
    for f in $(find . -type f ! -name runtime.json | sed 's|^\./||' | sort); do
        case "$f" in bin/*|scripts/*) m=0755 ;; *) m=0644 ;; esac
        printf '%s{"path":"%s","size":%s,"sha256":"%s","mode":"%s"}' "$c" "$f" "$(stat -c %s "$f")" "$(sha256sum "$f" | cut -d' ' -f1)" "$m"
        c=,
    done
    printf ']}'
} > runtime.json
tar cf ../tmp/runtime.tar runtime.json bin kernel lib scripts
cd /
exec chroot "$root" /usr/bin/env -u SETUP_TEST_INSIDE java -cp "$1" org.oneios.companion.core.SetupRootTestKt /tmp/oneios_root.sh /tmp/runtime.tar
