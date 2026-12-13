#!/bin/sh
# Host test of the Android takeover's strip list (takeover-stops=strip, 2026-12-11; made safer after zm100):
# oneios_switch.sh against a fake phone (ONEIOS_TEST_ROOT: getprop/setprop stand-ins over a folder of properties, .rc
# files, /proc/meminfo).
#   - no list names a service strip_never keeps (USB, adb, the managers the return's gates require: installd, vold,
#     keystore2, the service managers, logd, lmkd; ueventd, apexd, zygote, thermal, power, the watchdogs): zm100 and zm102
#     ended in the return's failsafe because the strip list had installd, which Gate A requires running;
#   - the return starts the strip list before Gate A's daemon checks;
#   - the S25 Ultra row names strip again (zm104, zm105), it alone; the preflight (--mode-check) takes a row's word from xnuhost --host-info
#     when no xnuhost.conf names one (a stand-in row here), and a conf's word over the row's;
#   - the stops (--takeover-stops) stop the default list, the strip list and the modem's part (kept with wifi=cell),
#     skip a critical service, one with reboot_on_failure, one the phone does not run, and any name strip_never keeps
#     whatever list names it;
#   - the stop loop is not given the strip names, and the return's list is the switch's;
#   - USB never drops (the owner, 2026-12-11): a gadget with diag keeps the diag router and one that tethers the IPA's
#     services; an .rc trigger on a listed service's state that reboots or touches USB keeps it; a stop that ends adbd
#     or unbinds the gadget starts every stopped service again at once;
#   - the return's failsafe reasons are a fixed list of real breakage (a new one fails here until it is added with its
#     cause): the strip list, the takeover's stops but netd, the CPU cap and shmem_enabled are lines, never a reboot.
# Run by runtime/host-tests.sh (part scripts) and by hand: sh runtime/scripts/test-takeover-strip.sh
set -u
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
SW="$ROOT/runtime/scripts/oneios_switch.sh"
RET="$ROOT/runtime/scripts/oneios_return.sh"
pass=0
ok() { pass=$((pass + 1)); echo "ok $pass: $*"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
[ "$(id -u)" != 0 ] || { echo "skipped (not as root: the switch refuses ONEIOS_TEST_ROOT as root)"; exit 0; }

list() { sed -n "s/^$1=\"\(.*\)\"$/\1/p" "$2"; }
STRIP=$(list TAKEOVER_STRIP "$SW")
RIL=$(list TAKEOVER_STRIP_RIL "$SW")
DEFAULT=$(list TAKEOVER_DEFAULT "$SW")
STOPPABLE=$(list TAKEOVER_STOPPABLE "$SW")
[ -n "$STRIP" ] && [ -n "$RIL" ] && [ -n "$DEFAULT" ] && [ -n "$STOPPABLE" ] || fail "the switch's lists are not found"
[ "$(list TAKEOVER_STRIP "$RET")" = "$STRIP" ] || fail "oneios_return.sh's TAKEOVER_STRIP is not the switch's"
[ "$(list TAKEOVER_STRIP_RIL "$RET")" = "$RIL" ] || fail "oneios_return.sh's TAKEOVER_STRIP_RIL is not the switch's"
[ "$(list TAKEOVER_STRIP_OLD "$RET")" = installd ] || fail "the return no longer starts installd an older switch stopped"
ok "the return's strip lists are the switch's (and it still starts installd, which a switch before the fix stopped)"
# The return starts the strip list before Gate A's daemon checks (installd), and waits for it after Gate B.
early=$(grep -n '^stripped=$(takeover_stripped)$' "$RET" | head -n 1 | cut -d: -f1)
gate=$(grep -n '^for svc in vold keystore2 servicemanager hwservicemanager logd lmkd installd; do$' "$RET" | cut -d: -f1)
[ -n "$early" ] && [ -n "$gate" ] && [ "$early" -lt "$gate" ] ||
    fail "the return does not start the strip list before Gate A's installd check (lines ${early:-none} and ${gate:-none})"
ok "the return starts the strip list before Gate A's checks (zm100, zm102: Gate A's failsafe on installd)"
for keep in surfaceflinger vendor.qti.hardware.display.composer vendor.qti.hardware.display.allocator \
    sec-camera-provider vendor.camera.provider-ext logd lmkd vold adbd servicemanager vndservicemanager keystore2 \
    audioserver vendor.audio-hal-aidl wpa_supplicant vendor.bluetooth-aidl-qti vendor.sensors-hal-multihal \
    sec-vibrator-aidl vendor.samsung.hardware.thermal-default vendor-qti-media-c2-hal-1-0 mediametrics \
    vendor.cdsprpcd vendor.adsprpcd ueventd zygote installd hwservicemanager; do
    case " $STRIP $RIL " in *" $keep "*) fail "the strip list names $keep, which a session or the way back uses" ;; esac
done
ok "the strip list leaves the display, the camera provider, the bridges' services, the managers and installd"

# strip_never: every USB, adb, manager, thermal, power and watchdog service is kept; no list names one.
eval "$(sed -n '/^strip_never() {/,/^}/p' "$SW")"
command -v strip_never >/dev/null 2>&1 || fail "the switch has no strip_never"
for keep in vendor.usb-hal-1-0 vendor.usb_hal usbd adbd mtpd vendor.samsung.hardware.usb-default vold vold_prepare \
    keystore2 installd servicemanager hwservicemanager vndservicemanager logd lmkd ueventd apexd init zygote \
    zygote_secondary vendor.samsung.hardware.thermal-default vendor.thermal-engine watchdogd vendor.qti.hardware.health \
    vendor.samsung.hardware.health-default vendor.power-hal-aidl; do
    [ -n "$(strip_never "$keep")" ] || fail "strip_never would let $keep be stopped"
done
for s in $DEFAULT $STRIP $RIL $STOPPABLE; do
    [ -z "$(strip_never "$s")" ] || fail "a stop list names $s, which strip_never keeps ($(strip_never "$s"))"
done
grep -q 'nv=$(strip_never "$s")' "$SW" || fail "takeover_stops no longer asks strip_never"
ok "strip_never keeps USB, adb, the managers the return's gates require (installd among them), thermal, power and the watchdogs; no list names one"

t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir -p "$t/bin" "$t/props" "$t/proc" "$t/system/etc/init" "$t/vendor/etc/init/hw" "$t/data/local/tmp/oneios/image" \
    "$t/data/local/tmp/oneios/config" "$t/data/local/tmp/oneios/control/base"
cat > "$t/bin/getprop" <<EOF
#!/bin/sh
if [ \$# = 0 ]; then for f in "$t/props"/*; do [ -f "\$f" ] && echo "[\${f##*/}]: [\$(cat "\$f")]"; done; exit 0; fi
cat "$t/props/\$1" 2>/dev/null || true
EOF
cat > "$t/bin/setprop" <<EOF
#!/bin/sh
echo "\$1 \$2" >> "$t/setprop.log"
case "\$1" in ctl.stop) echo stopped > "$t/props/init.svc.\$2" ;; ctl.start) echo running > "$t/props/init.svc.\$2" ;; esac
# A stand-in service whose stop takes adbd or the gadget with it (the USB undo's check).
[ "\$1" = ctl.stop ] && [ "\$2" = "\$(cat "$t/stop-kills-adbd" 2>/dev/null)" ] && echo stopped > "$t/props/init.svc.adbd"
[ "\$1" = ctl.stop ] && [ "\$2" = "\$(cat "$t/stop-unbinds-udc" 2>/dev/null)" ] && : > "$t/config/usb_gadget/g1/UDC"
exit 0
EOF
printf '#!/bin/sh\nexit 0\n' > "$t/bin/sleep"
printf '#!/bin/sh\nexit 0\n' > "$t/bin/kill"
chmod +x "$t/bin/"*
printf 'MemTotal: 11380000 kB\nMemAvailable: 9000000 kB\n' > "$t/proc/meminfo"
# Every name runs and has an .rc (traced_probes's in a hw/ folder), but statsd is critical there, incidentd has
# reboot_on_failure, and storaged does not run on this phone. A USB HAL runs too, for a conf that would name it.
for s in $DEFAULT $STRIP $RIL; do
    echo running > "$t/props/init.svc.$s"
    [ "$s" = traced_probes ] && continue
    printf 'service %s /system/bin/%s\n    class main\n' "$s" "$s" >> "$t/system/etc/init/fake.rc"
done
printf 'service traced_probes /system/bin/traced_probes\n    class late_start\n' > "$t/vendor/etc/init/hw/init.fake.rc"
awk '{ print } $1 == "service" && $2 == "statsd" { print "    critical" }
    $1 == "service" && $2 == "incidentd" { print "    reboot_on_failure reboot,incidentd-failed" }' \
    "$t/system/etc/init/fake.rc" > "$t/x" && mv "$t/x" "$t/system/etc/init/fake.rc"
rm -f "$t/props/init.svc.storaged"
echo running > "$t/props/init.svc.vendor.usb-hal-1-0"
printf 'service vendor.usb-hal-1-0 /vendor/bin/hw/usb\n    class hal\n' >> "$t/system/etc/init/fake.rc"
# The two HALs system_server leaves spinning (zm135), each in its vendor .rc, running.
printf 'service vendor.sensors-hal-multihal /vendor/bin/hw/android.hardware.sensors-service.multihal\n    class hal\nservice vendor.audio-hal-aidl /vendor/bin/hw/audiohalservice.qti\n    class hal\n' > "$t/vendor/etc/init/hals.rc"
for s in vendor.sensors-hal-multihal vendor.audio-hal-aidl; do echo running > "$t/props/init.svc.$s"; done
CONF="$t/data/local/tmp/oneios/config/xnuhost.conf"
XH="$t/xnuhost"
cat > "$XH" <<'EOF'
#!/bin/sh
case " $* " in *" --config "*) conf=$(cat $(echo "$*" | sed 's/.*--config //') 2>/dev/null | sed -n 's/^takeover-stops=//p' | tail -n 1) ;; esac
echo "host-info: device=galaxy-s25-ultra takeover=yes clocks-top=oneui takeover-stops=${conf:-${ROW:-default}} (matched by ro.product.model=SM-S938B)"
EOF
chmod +x "$XH"
mkdir -p "$t/sys/devices/system/cpu/cpufreq/policy0" "$t/sys/class/power_supply/battery"
echo 3000000 > "$t/sys/devices/system/cpu/cpufreq/policy0/cpuinfo_max_freq"
echo 3000000 > "$t/sys/devices/system/cpu/cpufreq/policy0/scaling_max_freq"
echo 300 > "$t/sys/class/power_supply/battery/temp"
ROW=default
run() { ROW=$ROW ONEIOS_TEST_ROOT="$t" ONEIOS_TEST_XNUHOST="$XH" sh "$SW" "$@" 2>&1; }

# The S25 Ultra row names strip again (2026-12-11: zm104 and zm105 returned in place with USB up), it alone, in the
# row and its mirror in oneios-phone; a row without the word stops nothing more in a hosted session.
for f in "$ROOT/runtime/bridges/hw/host_device.rs" "$ROOT/tools/oneios-tool/crates/oneios-phone/src/host.rs"; do
    [ "$(grep -c '^ *"takeover-stops=strip",' "$f")" = 1 ] ||
        fail "$f: one host row names takeover-stops=strip (the S25 Ultra's), not $(grep -c '^ *"takeover-stops=strip",' "$f")"
    awk '/name: "galaxy-s25-ultra"/ { row = 1 } row && /"takeover-stops=strip",/ { found = 1 } row && /^    },/ { exit }
        END { exit !found }' "$f" || fail "$f: the S25 Ultra row does not name takeover-stops=strip"
done
printf 'wifi=auto\n' > "$CONF"
out=$(run --mode-check)
echo "$out" | grep -q "MODE OK hosted strip=0" && ! echo "$out" | grep -q "^Android strip (" ||
    fail "hosted mode-check with the row's default ran the strip: $out"
ok "the S25 Ultra row (and only it) names strip; a row without it: a hosted session stops nothing more"

# The preflight with a stand-in row's strip: taken when no conf names a list; a conf's default over it.
echo "session-mode=takeover" > "$CONF"
out=$(ROW=strip run --mode-check)
case "$out" in *"MODE OK takeover"*) ;; *) fail "mode-check: $out" ;; esac
echo "$out" | grep -q "stopped for the session: $DEFAULT statsd .* (from the phone's host row (takeover-stops=strip, xnuhost --host-info))" ||
    fail "mode-check did not take the row's strip: $out"
ok "the preflight takes a host row's takeover-stops=strip from --host-info"
printf 'session-mode=takeover\ntakeover-stops=default\n' > "$CONF"
out=$(ROW=strip run --mode-check)
echo "$out" | grep -q "stopped for the session: $DEFAULT (from the image's xnuhost.conf (takeover-stops=default))" ||
    fail "mode-check: a conf's default did not win: $out"
ok "a session config's takeover-stops=default wins over the row (the rollback)"

# A hosted session: a row's or a conf's strip runs there too; default turns it off.
printf 'wifi=auto\n' > "$CONF"
out=$(ROW=strip run --mode-check)
echo "$out" | grep -q "^Android strip (a hosted session; .*takeover-stops=strip.*from the phone's host row" &&
    echo "$out" | grep -q "MODE OK hosted strip=1" || fail "hosted mode-check did not take the row's strip: $out"
printf 'takeover-stops=strip\n' > "$CONF"
out=$(run --mode-check)
echo "$out" | grep -q "MODE OK hosted strip=1" || fail "hosted mode-check did not take the conf's strip: $out"
printf 'takeover-stops=default\n' > "$CONF"
out=$(ROW=strip run --mode-check)
echo "$out" | grep -q "MODE OK hosted strip=0" && ! echo "$out" | grep -q "^Android strip (" ||
    fail "hosted mode-check: takeover-stops=default did not turn the strip off: $out"
ok "a hosted session takes a row's or a conf's strip (its stops and memory steps), and a conf's default turns it off"

# The stops: strip from a conf.
printf 'session-mode=takeover\ntakeover-stops=strip\n' > "$CONF"
out=$(run --takeover-stops)
echo "$out" | grep -q "^Android takeover: stopped .*traced_probes.*ril-daemon.*; not stopped: .*statsd(critical in its .rc).*incidentd(reboot_on_failure in its .rc).*storaged(no such service)" ||
    fail "stops: $out"
for s in $DEFAULT $STRIP $RIL; do
    case "$s" in statsd|incidentd|storaged) continue ;; esac
    grep -qx "ctl.stop $s" "$t/setprop.log" || fail "stops: $s was not stopped ($out)"
    grep -qx "$s" "$t/data/local/tmp/oneios/control/base/stopped" || fail "stops: $s is not in control/base/stopped"
done
for s in statsd incidentd storaged; do grep -qx "ctl.stop $s" "$t/setprop.log" && fail "stops: $s was stopped"; done
ok "takeover-stops=strip stops the default list, the strip list and the modem's part (an .rc in a hw/ folder too); skips critical, reboot_on_failure and absent ones"
for s in vendor.sensors-hal-multihal vendor.audio-hal-aidl; do grep -qx "ctl.restart $s" "$t/setprop.log" || fail "HAL restart: $s was not restarted ($out)"; done
echo "$out" | grep -q "^Android takeover: HALs restarted with system_server gone .*: vendor.audio-hal-aidl vendor.sensors-hal-multihal$" ||
    fail "HAL restart line: $out"
printf 'session-mode=takeover\ntakeover-stops=strip\ntakeover-hal-restart=0\n' > "$CONF"
: > "$t/setprop.log"
out=$(run --takeover-stops)
grep -q "ctl.restart" "$t/setprop.log" && fail "takeover-hal-restart=0 restarted a HAL: $out"
echo "$out" | grep -q "not restarted (takeover-hal-restart=0)" || fail "takeover-hal-restart=0 line: $out"
printf 'session-mode=takeover\ntakeover-stops=default\n' > "$CONF"
: > "$t/setprop.log"
out=$(run --takeover-stops)
grep -q "ctl.restart" "$t/setprop.log" && fail "takeover-stops=default restarted a HAL: $out"
ok "with the strip the HALs system_server used (the sensors multihal, the audio HAL) are restarted once; takeover-hal-restart=0 and takeover-stops=default keep them"

# wifi=cell keeps the modem's part.
for s in $DEFAULT $STRIP $RIL; do echo running > "$t/props/init.svc.$s"; done
rm -f "$t/props/init.svc.storaged" "$t/setprop.log"
printf 'session-mode=takeover\ntakeover-stops=strip\nwifi=cell\n' > "$CONF"
out=$(run --takeover-stops)
grep -q "ctl.stop ril-daemon" "$t/setprop.log" && fail "wifi=cell: ril-daemon was stopped ($out)"
grep -q "ctl.stop traced" "$t/setprop.log" || fail "wifi=cell: traced was not stopped ($out)"
ok "with wifi=cell the modem's services are kept"

# Whatever list names a service strip_never keeps (here a stand-in list with the USB HAL), the stop keeps it.
sed 's/^TAKEOVER_DEFAULT="\(.*\)"$/TAKEOVER_DEFAULT="\1 vendor.usb-hal-1-0"/' "$SW" > "$t/switch.sh"
grep -q '^TAKEOVER_DEFAULT=".* vendor.usb-hal-1-0"$' "$t/switch.sh" || fail "the stand-in switch was not made"
for s in $DEFAULT; do echo running > "$t/props/init.svc.$s"; done
rm -f "$t/setprop.log"
printf 'session-mode=takeover\n' > "$CONF"
out=$(ROW=$ROW ONEIOS_TEST_ROOT="$t" ONEIOS_TEST_XNUHOST="$XH" sh "$t/switch.sh" --takeover-stops 2>&1)
echo "$out" | grep -q "vendor.usb-hal-1-0(never stopped: USB or adb)" && ! grep -q "ctl.stop vendor.usb-hal-1-0" "$t/setprop.log" ||
    fail "a USB service named in a list was stopped: $out"
grep -qx "ctl.stop cameraserver" "$t/setprop.log" || fail "the rest of the list was not stopped: $out"
ok "a USB service in any list is kept at the stop (strip_never), the rest stopped"

# The stop loop watches only the restart list (zygote's): never the strip names (--prop-wait takes 32 names).
grep -q 'case " $TAKEOVER_STOPPABLE " in \*" $s "\*) names="$names $s" ;; esac' "$SW" ||
    fail "the stop loop's names are no longer TAKEOVER_STOPPABLE's"
ok "the stop loop keeps only zygote's restart list (TAKEOVER_STOPPABLE) stopped"
grep -A3 -Fx 'elif [ "${HSTRIP:-0}" = 1 ]; then' "$SW" | grep -qFx "    takeover_stops" &&
    grep -qFx 'if [ "$SMODE" = hosted ]; then hosted_strip_check "$X"; else takeover_checks "$X"; fi' "$SW" ||
    fail "the switch's hosted path no longer checks and runs the strip"
ok "the switch's hosted path checks the strip in its preflight and runs its stops before xnuhost"

# USB never drops (the owner, 2026-12-11). 1. One UI's gadget with diag keeps the diag router; one that tethers keeps
# the IPA's services; the same names are stopped when the gadget has neither (check 9 above).
STRIP_USB="diag,serial_cdev,rmnet,adb,,diag,serial_cdev,rmnet,adb"
for s in vendor.diag-router vendor.ipacm vendor.ipacm-diag vendor.dataadpl; do
    [ -n "$(strip_never "$s")" ] || fail "strip_never would stop $s with a diag and rmnet gadget"
done
STRIP_USB="sec_charging,adb,,sec_charging,adb"
for s in vendor.diag-router vendor.ipacm vendor.dataadpl; do
    [ -z "$(strip_never "$s")" ] || fail "strip_never keeps $s with no diag nor tethering on the gadget"
done
unset STRIP_USB
for s in $DEFAULT $STRIP $RIL; do echo running > "$t/props/init.svc.$s"; done
rm -f "$t/props/init.svc.storaged" "$t/setprop.log"
echo "diag,serial_cdev,rmnet,adb" > "$t/props/sys.usb.config"
printf 'session-mode=takeover\ntakeover-stops=strip\n' > "$CONF"
out=$(run --takeover-stops)
for s in vendor.diag-router vendor.ipacm vendor.dataadpl; do
    grep -qx "ctl.stop $s" "$t/setprop.log" && fail "a diag and rmnet gadget: $s was stopped ($out)"
done
echo "$out" | grep -q "vendor.diag-router(never stopped: USB: One UI's gadget has diag" || fail "the line does not say why the diag router was kept: $out"
grep -qx "ctl.stop traced" "$t/setprop.log" || fail "a diag gadget: the rest of the list was not stopped ($out)"
echo "sec_charging,adb" > "$t/props/sys.usb.config"
ok "a gadget with diag keeps the diag router, one that tethers the IPA's services (read at the stop)"

# 2. An .rc trigger on a listed service's state that reboots or touches USB keeps it (any value of init.svc.NAME, any
# folder); one with other commands does not.
for s in $DEFAULT $STRIP $RIL; do echo running > "$t/props/init.svc.$s"; done
rm -f "$t/props/init.svc.storaged" "$t/setprop.log"
mkdir -p "$t/odm/etc/init"
printf 'on property:init.svc.vendor.qwesd=stopped\n    setprop sys.usb.config none\n' > "$t/vendor/etc/init/trig.rc"
printf 'on property:sys.boot_completed=1 && property:init.svc.hermesd=running\n    setprop sys.powerctl reboot\n' > "$t/odm/etc/init/trig.rc"
printf 'on property:init.svc.cass=stopped\n    # usb in a comment only\n    start pageboostd\n' > "$t/system/etc/init/trig.rc"
out=$(run --takeover-stops)
for s in vendor.qwesd hermesd; do
    grep -qx "ctl.stop $s" "$t/setprop.log" && fail "an .rc trigger on $s's state touches USB or reboots, and it was stopped ($out)"
    echo "$out" | grep -q "$s(an .rc trigger on its state reboots or touches USB)" || fail "the line does not name $s's trigger: $out"
done
grep -qx "ctl.stop cass" "$t/setprop.log" || fail "a trigger with other commands kept cass ($out)"
rm -f "$t/vendor/etc/init/trig.rc" "$t/odm/etc/init/trig.rc" "$t/system/etc/init/trig.rc"
ok "a service whose state an .rc trigger watches to reboot or touch USB is kept; other triggers are not a reason"

# 3. A stop that takes adbd or the gadget with it: every stopped service is started again at once, the record removed.
for s in $DEFAULT $STRIP $RIL; do echo running > "$t/props/init.svc.$s"; done
rm -f "$t/props/init.svc.storaged" "$t/setprop.log"
echo running > "$t/props/init.svc.adbd"
mkdir -p "$t/config/usb_gadget/g1"
echo a600000.dwc3 > "$t/config/usb_gadget/g1/UDC"
echo pageboostd > "$t/stop-kills-adbd"
out=$(run --takeover-stops)
echo "$out" | grep -q "^Android takeover: USB changed after the stops (adbd running -> stopped" || fail "adbd's end after the stops was not seen: $out"
grep -qx "ctl.start adbd" "$t/setprop.log" || fail "adbd was not started again ($out)"
for s in traced pageboostd cameraserver; do grep -qx "ctl.start $s" "$t/setprop.log" || fail "$s was not started again after adbd ended ($out)"; done
[ ! -e "$t/data/local/tmp/oneios/control/base/stopped" ] || fail "control/base/stopped is still there after the undo"
echo "$out" | grep -q "^Android takeover: stopped nothing " || fail "the stop line does not say that nothing stays stopped: $out"
rm -f "$t/stop-kills-adbd"
echo running > "$t/props/init.svc.adbd"
echo pageboostd > "$t/stop-unbinds-udc"
for s in $DEFAULT $STRIP $RIL; do echo running > "$t/props/init.svc.$s"; done
rm -f "$t/props/init.svc.storaged" "$t/setprop.log"
out=$(run --takeover-stops)
echo "$out" | grep -q "UDC 'a600000.dwc3' -> ''): every service stopped here started again" || fail "the gadget's unbind after the stops was not undone: $out"
rm -f "$t/stop-unbinds-udc"
echo a600000.dwc3 > "$t/config/usb_gadget/g1/UDC"
ok "a stop that ends adbd or unbinds the gadget starts every stopped service again at once (and adbd)"

# 4. The return's failsafe is for real breakage only: each reason it can give is one of this list (a new reason must
# be added here, with why One UI cannot come back in place without it). A stripped service, a takeover stop other
# than netd, the CPU cap and shmem_enabled are lines, never the restart.
reasons=$(grep -o 'failsafe "[^"]*' "$RET" | sed 's/^failsafe "//; s/\$[^ ]*//g; s/  */ /g; s/^ *//; s/ *$//' | sort -u)
# (Each reason as its text, its $... parts left out; "stopped for the session, and it does not run again" is netd's only.)
allowed="init's mount namespace is not readable
is init.svc. was running at the switch
is not registered
mounts added on One UI's partitions during the session:
no baseline of the switch (
no display composer service found
One UI's audioserver did not register
One UI's is running} now, was at the switch
One UI's surfaceflinger did not register
One UI's surfaceflinger did not restart (pid ' was '
One UI's system_server did not start in 60 s
One UI's system_server died after (now system_server 2>/dev/null || echo none))
One UI's zygote did not start ( init.svc.zygote))
One UI's zygote or system_server started before the return was ready
processes of the session appeared again:
processes still in the session's namespace or cgroup:
SELinux is 2>/dev/null), was
the Android takeover stopped for the session, and it does not run again (init.svc. '
the baseline is another boot's
the display composer did not come back
the display composer did not restart (pid still '
the display composer (HIDL) did not come back
the session's state cannot be read ( and One UI's framework is not running
the session's stop loop is still running
the stage is still mounted (mount table, mount point):
user 0 not unlocked within 180 s
zygote is init.svc.zygote)"
echo "$reasons" | while IFS= read -r r; do
    [ -n "$r" ] || continue
    printf '%s\n' "$allowed" | grep -qxF "$r" || { echo "FAIL: the return has a failsafe reason this test does not allow: '$r'" >&2; exit 1; }
done || exit 1
grep -q "^shmem_restore say$" "$RET" || fail "shmem_enabled's write back is a failsafe again"
grep -q '^        \[ "\$1" != netd \] || failsafe "the Android takeover stopped' "$RET" || fail "a takeover stop other than netd is a failsafe again"
! grep -q "failsafe.*CPU cap" "$RET" || fail "the CPU cap is a failsafe again"
! grep 'failsafe "' "$RET" | grep -v '^ *say ' | grep -q 'stripped\|TAKEOVER_STRIP' || fail "a stripped service is a reason for the failsafe"
ok "the return's failsafe reasons are all real breakage (27 allowed); the strip list, takeover stops but netd, the CPU cap and shmem_enabled are lines"
echo "takeover strip: $pass checks passed"
