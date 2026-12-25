#!/system/bin/sh
# Run on the phone as root, with iOS stopped:  sh s25.sh VERB [ARCHIVE]
#   status | cellular-on | cellular-off | jailbreak-on ARCHIVE | jailbreak-off | ios-log
# It changes only native-cellular and ikernel-jailbreak in xnuhost.conf, /var/jb of iOS, and what OneiOS's own
# "repair iKernel" changes. A failed change puts xnuhost.conf back.
D=${ONEIOS_STAGE:-/data/local/tmp/oneios}
CONF=$D/config/xnuhost.conf
ROOT=$D/ikernel-root
TOOL=$D/runtime/bin/oneios-tool
JB=$ROOT/private/var/jb
OK=0
# Folders made here must be readable for iOS apps, whatever the root shell uses.
umask 022

say() { echo "$*"; }
die() { echo "STOPPED: $*"; exit 1; }

version() { sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$D/runtime/runtime.json" 2>/dev/null | head -n 1; }

running() {
    p=$(cat "$D/session/xnuhost.pid" 2>/dev/null) || return 1
    [ -n "$p" ] && [ -r "/proc/$p/cmdline" ] && tr '\0' '\n' < "/proc/$p/cmdline" | grep -q 'xnuhost$'
}

ready() {
    [ "$(id -u)" = 0 ] || die "this needs root: KernelSU > Superuser > Shell > allow"
    [ -f "$CONF" ] && [ -d "$ROOT/private/var" ] || die "no prepared iKernel iOS on this phone"
    running && die "iOS is running. Return to One UI first."
    case "$(version)" in
        0.1.114-s25.[2-9]*) ;;
        *) die "the installed runtime is '$(version)'. Install oneios-runtime-0.1.114-s25.2 in the OneOS app first." ;;
    esac
}

value() { sed -n "s/^ *$1=//p" "$CONF" | tail -n 1; }

# set_conf KEY VALUE: every other line stays, with the file's owner and mode.
set_conf() {
    grep -v "^ *$1=" "$CONF" > "$CONF.s25-new"
    [ -s "$CONF.s25-new" ] || die "could not read $CONF"
    # A file without a final newline would join the last line with ours.
    [ -z "$(tail -c 1 "$CONF.s25-new")" ] || echo >> "$CONF.s25-new"
    echo "$1=$2" >> "$CONF.s25-new"
    cat "$CONF.s25-new" > "$CONF" && rm -f "$CONF.s25-new" || die "could not write $CONF"
}

restore() {
    [ "$OK" = 1 ] || { cat "$CONF.s25-before" > "$CONF"; say "xnuhost.conf is back as it was."; }
    rm -f "$CONF.s25-before" "$CONF.s25-new"
}

change() {
    cat "$CONF" > "$CONF.s25-before" || die "no space for a copy of xnuhost.conf"
    trap restore EXIT
    set_conf "$1" "$2"
    say "$1=$2. Updating the iOS files (can take a few minutes)..."
    "$TOOL" phone ikernel prepare-v54 --local "$D" --repair < /dev/null || die "the iOS files could not be updated"
    last=$("$TOOL" phone ikernel prepare-v54 --local "$D" --check < /dev/null 2>&1 | tail -n 1)
    [ "$last" = "iKernel root ready" ] || die "the check says: $last"
    OK=1
}

busybox_path() {
    for b in /data/adb/ksu/bin/busybox /data/adb/magisk/busybox /data/adb/ap/bin/busybox; do
        [ -x "$b" ] && { echo "$b"; return; }
    done
}

jailbreak_on() {
    [ -f "$1" ] || die "no archive at $1"
    b=$(busybox_path)
    new=$ROOT/private/var/.jb-bootstrap-new
    [ ! -L "$JB" ] || die "/var/jb is a link. Not touching it."
    [ ! -e "$JB" ] || [ -f "$JB/.oneios_jb_enabled" ] || die "/var/jb exists and is not from OneiOS"
    say "Unpacking..."
    rm -rf "$new"
    mkdir "$new" || die "cannot write to the iOS files"
    $b tar -xpzf "$1" -C "$new" || { rm -rf "$new"; die "the archive is damaged or the phone is full"; }
    for f in usr/bin/dpkg usr/bin/apt-get usr/bin/ldid usr/bin/uicache usr/bin/oneios-ipa \
        Applications/Sileo.app/Sileo Applications/OneInstaller.app/TrollStoreLite; do
        [ -x "$new/$f" ] || { rm -rf "$new"; die "the archive has no $f"; }
    done
    chown -R 0:0 "$new"
    if [ -x "$JB/usr/bin/dpkg" ]; then
        # Installed packages and their database stay. Only our own files are replaced.
        for a in Sileo OneInstaller; do
            rm -rf "$JB/Applications/$a.app"
            $b cp -a "$new/Applications/$a.app" "$JB/Applications/$a.app" || die "could not copy $a"
        done
        for t in oneios-ipa uicache; do $b cp -a "$new/usr/bin/$t" "$JB/usr/bin/$t" || die "could not copy $t"; done
        rm -rf "$new"
    else
        rm -rf "$JB"
        mv "$new" "$JB" || die "could not put /var/jb in place"
    fi
    rm -rf "$JB/Applications/TrollStoreLite.app"
    echo 1 > "$JB/.oneios_jb_enabled"
    # If the next step fails, the copy that is put back must say 0: the marker alone would turn it on.
    [ -n "$(value ikernel-jailbreak)" ] || set_conf ikernel-jailbreak 0
    change ikernel-jailbreak 1
    say "DONE. Start iOS. Sileo and OneInstaller appear a little after the first lock screen."
}

status() {
    say "runtime: $(version)"
    running && say "iOS: running" || say "iOS: stopped"
    say "native-cellular: $(value native-cellular)"
    say "ikernel-jailbreak: $(value ikernel-jailbreak)"
    say "/var/jb: $([ -x "$JB/usr/bin/dpkg" ] && echo complete || echo "not installed")"
    say "modem version for iOS: $(sed -n 's/^baseband_version=//p' "$ROOT/System/Library/Caches/idroid/identity" 2>/dev/null)"
    say "modem version now: $(getprop gsm.version.baseband 2>/dev/null)"
    say "data SIM and state: $(getprop gsm.sim.state 2>/dev/null) / $(getprop gsm.network.type 2>/dev/null)"
    [ -f "$ROOT/private/var/tmp/oneios-uicache.log" ] && { say "-- uicache"; tail -n 20 "$ROOT/private/var/tmp/oneios-uicache.log"; }
}

# iOS's own log of the last session, only the parts about AirDrop and the always-on display.
ios_log() {
    cache=$ROOT/private/preboot/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e
    show() { "$TOOL" ioslog show "$ROOT/private/var" --boot last ${dsc:+--dyld-cache "$dsc"} "$@" 2>&1; }
    dsc=; [ -f "$cache" ] && dsc=$cache
    say "== sharingd and wifip2pd"
    show --proc sharingd --proc wifip2pd | tail -n 12000
    say "== others about AirDrop"
    show --proc bluetoothd --proc mDNSResponder --proc SpringBoard --proc wifid --grep '(?i)airdrop|awdl' | tail -n 6000
    say "== always-on display"
    show --proc SpringBoard --proc backboardd --grep '(?i)alwayson|always.on|flipbook|\baot\b' | tail -n 3000
}

case "${1:-}" in
    status) status ;;
    ios-log) ios_log ;;
    cellular-on) ready; change native-cellular 1; say "DONE. Start iOS, wait a minute, then turn Wi-Fi off in iOS and open a page." ;;
    cellular-off) ready; change native-cellular 0; say "DONE. Mobile data in iOS is off again." ;;
    jailbreak-on) ready; jailbreak_on "${2:-}" ;;
    jailbreak-off) ready; change ikernel-jailbreak 0; say "DONE. Sileo and its packages stay on the phone but no longer load." ;;
    *) die "say what to do: status, cellular-on, cellular-off, jailbreak-on ARCHIVE, jailbreak-off, ios-log" ;;
esac
