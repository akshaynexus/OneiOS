#!/bin/sh
# Runs the scripts the core module generates against a FAKE stage in /data/local/tmp/oneios (sandbox/PC only: never on a phone
# that has a real stage). Usage: sh tools/shell-test.sh <scripts-dir>   (scripts-dir from: java -cp core.jar ...SelfTestKt <dir>)
set -u
D=${1:?scripts dir}; S=/data/local/tmp/oneios; fail=0
[ -e "$S" ] && { echo "refusing: $S exists"; exit 2; }
mkdir -p "$S/bin" "$S/data/.cache/mesa_shader_cache" "$S/data/.cache/reims-vgpu-rt" "$S/data/guest/oneios" /tmp/ct
trap 'rm -rf "$S" /tmp/ct' EXIT
printf 'noise\n=== OneOS app switch 2026-12-17 versionCode 4041 ok\n=== OneOS app switch 2026-12-17 versionCode 4042 ok\n' > "$S/switch.log"
cat > "$S/bin/oneios_root.sh" <<'EOF'
#!/bin/sh
echo "ARGS: $*"; [ -t 0 ] || { echo "STDIN:"; cat; }
EOF
echo cache1 > "$S/data/.cache/mesa_shader_cache/a"; echo cache2 > "$S/data/.cache/reims-vgpu-rt/pipelines-x"
echo ipa > /tmp/ct/src.ipa
t() { if eval "$2"; then echo "ok:   $1"; else echo "FAIL: $1"; fail=$((fail+1)); fi; }
for f in "$D"/*.sh; do t "sh -n $(basename "$f")" "sh -n '$f'"; done
out=$(sh "$D/switch.sh" 2>&1); t "switch uses LAST versionCode and the user's args" "echo \"\$out\" | grep -q 'ARGS: switch 4042 1 takeover ikernel'"
mv "$S/switch.log" "$S/switch.log.bak"; : > "$S/switch.log"
out=$(sh "$D/switch.sh" 2>&1); t "switch with no OneOS app and an empty log falls back to the app's own number (never refuses)" "echo \"\$out\" | grep -q 'ARGS: switch 9001 1 takeover ikernel' && echo \"\$out\" | grep -q '@@RESULT versionCode 9001 companion'"
mkdir -p /tmp/ct/fakebin; printf '#!/bin/sh\necho "    versionCode=311 minSdk=31 targetSdk=36"\n' > /tmp/ct/fakebin/dumpsys; chmod +x /tmp/ct/fakebin/dumpsys
out=$(PATH=/tmp/ct/fakebin:$PATH sh "$D/switch.sh" 2>&1); t "switch prefers the installed OneOS app's versionCode" "echo \"\$out\" | grep -q 'ARGS: switch 311 1 takeover ikernel' && echo \"\$out\" | grep -q 'versionCode 311 oneos-app'"
mv "$S/switch.log.bak" "$S/switch.log"
# --- the root script install (the stage here is a fake: oneios_root.sh is the echo stub above)
out=$(sh "$D/check.sh" 2>&1); t "check sees the staged root script" "echo \"\$out\" | grep -q '@@RESULT rootscript present '"
printf '#!/bin/sh\necho NEW-ROOT-SCRIPT\n' > /tmp/ct/newroot.sh; H=$(sha256sum /tmp/ct/newroot.sh | cut -d' ' -f1)
sed "s/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/$H/g" "$D/install.sh" > /tmp/ct/install-ok.sh
out=$(sh /tmp/ct/install-ok.sh 2>&1); t "install puts the new script in place, 0700, checksum equal, no .part left" "echo \"\$out\" | grep -q '@@RESULT rootscript installed' && [ \"\$(sha256sum $S/bin/oneios_root.sh | cut -d' ' -f1)\" = $H ] && [ \"\$(stat -c %a $S/bin/oneios_root.sh)\" = 700 ] && [ ! -e $S/bin/oneios_root.sh.part ]"
out=$(sh "$D/install.sh" 2>&1); rc=$?; t "install refuses a checksum that does not match (rc 3, script untouched)" "[ $rc = 3 ] && echo \"\$out\" | grep -q '@@REFUSED the copy in the app does not match' && [ \"\$(sha256sum $S/bin/oneios_root.sh | cut -d' ' -f1)\" = $H ]"
mkdir -p "$S/control"; cat /proc/sys/kernel/random/boot_id > "$S/control/boot"; echo running > "$S/control/state"
echo old > "$S/bin/oneios_root.sh"; out=$(sh /tmp/ct/install-ok.sh 2>&1); rc=$?; t "install refuses while a session of this boot is open (script untouched)" "[ $rc = 3 ] && echo \"\$out\" | grep -q '@@REFUSED an iOS session is open' && [ \"\$(cat $S/bin/oneios_root.sh)\" = old ]"
echo returning > "$S/control/state"; echo stale > "$S/control/boot"; out=$(sh /tmp/ct/install-ok.sh 2>&1); t "install ignores a session state left over from an earlier boot" "echo \"\$out\" | grep -q '@@RESULT rootscript installed'"
rm -rf "$S/control"
printf '#!/bin/sh\necho "ARGS: $*"; [ -t 0 ] || { echo "STDIN:"; cat; }\n' > "$S/bin/oneios_root.sh"
out=$(sh "$D/set.sh" 2>&1); t "conf set: stdin lines delivered literally (quotes and \$ intact)" "echo \"\$out\" | grep -q 'ARGS: conf set' && echo \"\$out\" | grep -qF \"boot-args-add=a=1 b='2' \\\$X\" && echo \"\$out\" | grep -q '^display=drm'"
sh "$D/stage.sh"; t "stage: .ipa + .opts, no .part left" "[ -f $S/ipa-inbox/app.ipa ] && grep -q strip-encrypted-plugins $S/ipa-inbox/app.opts && [ ! -e $S/ipa-inbox/app.ipa.part ]"
sh "$D/deliver.sh"; t "deliver: moved into guest ipa-inbox, staging emptied" "[ -f $S/data/guest/oneios/ipa-inbox/app.ipa ] && [ -f $S/data/guest/oneios/ipa-inbox/app.opts ] && [ ! -e $S/ipa-inbox/app.ipa ]"
out=$(sh "$D/status.sh" 2>&1); t "cache status lists both caches" "echo \"\$out\" | grep -q '@@CACHE .*mesa_shader_cache' && echo \"\$out\" | grep -q '@@CACHE .*reims-vgpu-rt'"
sh "$D/backup.sh" >/dev/null 2>&1; t "backup copies both caches" "[ -f $S/gpu-cache-backup/t1/mesa_shader_cache/a ] && [ -f $S/gpu-cache-backup/t1/reims-vgpu-rt/pipelines-x ]"
echo changed > "$S/data/.cache/mesa_shader_cache/a"
sh "$D/restore.sh" >/dev/null 2>&1; t "restore puts the backup back" "[ \"\$(cat $S/data/.cache/mesa_shader_cache/a)\" = cache1 ]"
t "restore parks (does not delete) the replaced cache" "ls $S/gpu-cache-backup | grep -q 't1.replaced-'"
sh "$D/backup.sh" 2>&1 | grep -q '@@REFUSED backup t1 exists'; t "backup refuses to overwrite" "[ \$? = 0 ]"
# --- fingerprint: a cache is only put back into the build it was made for
t "backup wrote a fingerprint" "[ -f $S/gpu-cache-backup/t1/fingerprint.txt ]"
out=$(sh "$D/status.sh" 2>&1); t "status: fingerprint matches" "echo \"\$out\" | grep -q '@@BACKUPFP t1 match'"
mkdir -p "$S/runtime/lib" "$S/runtime/bin"; echo drvA > "$S/runtime/lib/libvulkan_freedreno.so"; echo hostA > "$S/runtime/bin/gpu-host"
out=$(sh "$D/status.sh" 2>&1); t "status: a new driver file changes the verdict" "echo \"\$out\" | grep -q '@@BACKUPFP t1 mismatch'"
echo cacheX > "$S/data/.cache/mesa_shader_cache/a"
out=$(sh "$D/restore.sh" 2>&1); rc=$?; t "restore refuses another build (rc 3, cache untouched)" "[ \$rc = 3 ] && echo \"\$out\" | grep -q '@@REFUSED the caches in t1 are for another' && [ \"\$(cat $S/data/.cache/mesa_shader_cache/a)\" = cacheX ]"
out=$(sh "$D/restore-force.sh" 2>&1); t "forced restore works and says so" "echo \"\$out\" | grep -q '@@NOTE restoring without a fingerprint match' && [ \"\$(cat $S/data/.cache/mesa_shader_cache/a)\" = cache1 ]"
rm -rf "$S/gpu-cache-backup/t1"; sh "$D/backup.sh" >/dev/null 2>&1; rm -f "$S/gpu-cache-backup/t1/fingerprint.txt"
out=$(sh "$D/restore.sh" 2>&1); t "restore refuses a backup with no fingerprint" "echo \"\$out\" | grep -q '@@REFUSED backup t1 has no fingerprint'"
mkdir -p "$S/control"; cat /proc/sys/kernel/random/boot_id > "$S/control/boot"; echo running > "$S/control/state"
out=$(sh "$D/delete.sh" 2>&1); rc=$?; t "delete refuses while a session is open" "[ $rc = 3 ] && [ -d $S/gpu-cache-backup/t1 ]"
echo returned > "$S/control/state"
out=$(sh -c "$(cat "$D/delete.sh")" 2>&1); t "delete removes that backup alone, also when run as one sh -c argument" "echo \"\$out\" | grep -q '@@RESULT deleted t1' && [ ! -e $S/gpu-cache-backup/t1 ] && [ -d $S/gpu-cache-backup ] && ls $S/gpu-cache-backup | grep -q replaced"
out=$(sh "$D/guest.sh" 2>&1); t "guest folder: silent when missing" "[ -z \"\$out\" ]"
mkdir -p "$S/ikernel-root/private/var/oneios"; out=$(sh "$D/guest.sh" 2>&1); t "guest folder: found" "[ \"\$out\" = '@@RESULT guest $S/ikernel-root/private/var/oneios' ]"
[ $fail = 0 ] && echo "SHELL TESTS PASSED" || { echo "$fail FAILED"; exit 1; }
