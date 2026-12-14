#!/usr/bin/env bash
# s23/setup-s23.sh — one-shot setup of a rooted Galaxy S23 (dm1q) for Julfys-iOS.
# Installs the udmabuf autoload module (KernelSU/Magisk), loads it now, and
# optionally writes tuning lines to xnuhost.conf. Safe to re-run.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MODSRC="$HERE/udmabuf-autoload"
DEVSH="$HERE/s23-setup-dev.sh"
STAGE=/data/local/tmp/udmabuf-setup
ACTION=install; SERIAL=""; KO=""; FA=0; THERMAL=0; RESERVE="-"; FORCE=0; DRY=0

usage() {
cat <<'USAGE'
Usage: setup-s23.sh [options]
  -s SERIAL         adb serial (required if several devices are connected)
  --ko FILE         udmabuf.ko built for the phone's exact kernel
                    (default: udmabuf-autoload/udmabuf.ko, else /data/local/tmp/udmabuf.ko on the phone)
  --fault-around    add boot-args-add=oneios-fault-around=8
                    (measured: ~35% fewer page faults per frame; FPS gain not proven)
  --thermal-s24     thermal-cap-uclamp-max=448, thermal-cap-dwell-ms=120000 (S24 Ultra values;
                    stricter cap, NOT verified on S23)
  --reserve SIZE    ram-session-reserve=SIZE (e.g. 1280M); default: leave the profile default
  --uninstall       remove the module and the config lines this script manages
  --force           skip the device/kernel mismatch checks
  --dry-run         run the checks only, change nothing
Thermal protection is never disabled by this script.
USAGE
}
die() { echo "ERROR: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    -s) SERIAL="${2:?-s needs a serial}"; shift 2;;
    --ko) KO="${2:?--ko needs a file}"; shift 2;;
    --fault-around) FA=1; shift;;
    --thermal-s24) THERMAL=1; shift;;
    --reserve) RESERVE="${2:?--reserve needs a size}"; shift 2;;
    --uninstall) ACTION=uninstall; shift;;
    --force) FORCE=1; shift;;
    --dry-run) DRY=1; shift;;
    -h|--help) usage; exit 0;;
    *) echo "unknown option: $1" >&2; usage; exit 2;;
  esac
done

if grep -qi microsoft /proc/version 2>/dev/null && command -v adb.exe >/dev/null 2>&1; then ADB=adb.exe
elif command -v adb >/dev/null 2>&1; then ADB=adb
elif command -v adb.exe >/dev/null 2>&1; then ADB=adb.exe
else die "adb not found"; fi

if [ -z "$SERIAL" ]; then
  mapfile -t DEVS < <("$ADB" devices | tr -d '\r' | awk 'NR>1 && $2=="device"{print $1}')
  [ "${#DEVS[@]}" -ge 1 ] || die "no device in 'device' state (USB debugging on and authorized?)"
  [ "${#DEVS[@]}" -eq 1 ] || die "several devices connected, use -s SERIAL: ${DEVS[*]}"
  SERIAL="${DEVS[0]}"
fi
A()   { "$ADB" -s "$SERIAL" "$@"; }
rsh() { A shell "$@" | tr -d '\r'; }
hostpath() { if [[ "$ADB" == *.exe ]] && command -v wslpath >/dev/null 2>&1; then wslpath -w "$1"; else printf '%s' "$1"; fi; }
push() { A push "$(hostpath "$1")" "$2" >/dev/null; }

echo "== device $SERIAL"
DEVICE="$(rsh getprop ro.product.device)"; MODEL="$(rsh getprop ro.product.model)"; KR="$(rsh uname -r)"
echo "   model=$MODEL device=$DEVICE kernel=$KR"
if [ "$DEVICE" != dm1q ] && [ "$FORCE" != 1 ]; then die "this script is for the Galaxy S23 (dm1q), found '$DEVICE' (--force to override)"; fi
rsh "su -c id" | grep -q 'uid=0' || die "no root: 'su -c id' did not return uid=0"
echo "   root: ok; SELinux: $(rsh getenforce || true)"

if [ "$ACTION" = uninstall ]; then
  echo "== uninstall"
  [ "$DRY" = 1 ] && { echo "   (dry run) would remove the module and managed config lines"; exit 0; }
  A shell "mkdir -p $STAGE" >/dev/null
  push "$DEVSH" "$STAGE/s23-setup-dev.sh"
  rsh "su -c 'sh $STAGE/s23-setup-dev.sh uninstall 0 0 -'"
  exit 0
fi

[ -f "$MODSRC/module.prop" ] && [ -f "$MODSRC/service.sh" ] || die "missing $MODSRC/{module.prop,service.sh}"
[ -f "$DEVSH" ] || die "missing $DEVSH"

if [ -z "$KO" ] && [ -f "$MODSRC/udmabuf.ko" ]; then KO="$MODSRC/udmabuf.ko"; fi
if [ -n "$KO" ]; then
  [ -f "$KO" ] || die "no such file: $KO"
  VM="$(grep -a -o 'vermagic=[^[:cntrl:] ]*' "$KO" | head -1 | cut -d= -f2 || true)"
  echo "   module vermagic: ${VM:-unknown}"
  if [ "$VM" != "$KR" ] && [ "$FORCE" != 1 ]; then
    die "udmabuf.ko was built for '${VM:-?}', the phone runs '$KR'. Build it for this kernel (the module is kernel-specific) or use --force"
  fi
elif [ "$(rsh '[ -f /data/local/tmp/udmabuf.ko ] && echo yes || echo no')" = yes ]; then
  echo "   WARNING: no udmabuf.ko given; using /data/local/tmp/udmabuf.ko already on the phone (kernel match not checked)"
else
  die "no udmabuf.ko: pass --ko FILE or put it in $MODSRC/ (it must be built for kernel $KR)"
fi

echo "== plan: module udmabuf-s23 + autoload at boot; fault-around=$FA thermal-s24=$THERMAL reserve=$RESERVE"
[ "$DRY" = 1 ] && { echo "   (dry run) checks passed, nothing changed"; exit 0; }

A shell "rm -rf $STAGE; mkdir -p $STAGE" >/dev/null
push "$MODSRC/module.prop" "$STAGE/module.prop"
push "$MODSRC/service.sh"  "$STAGE/service.sh"
push "$DEVSH"              "$STAGE/s23-setup-dev.sh"
[ -n "$KO" ] && push "$KO" "$STAGE/udmabuf.ko"

echo "== installing"
OUT="$(rsh "su -c 'sh $STAGE/s23-setup-dev.sh install $FA $THERMAL $RESERVE'")" || true
echo "$OUT"
echo "$OUT" | grep -q '^OK' || die "setup failed on the phone (see output above)"
echo "== check: $(rsh 'ls /dev/udmabuf')"
echo "Done. The config applies from the next iOS session start; the module also loads itself after every reboot."
