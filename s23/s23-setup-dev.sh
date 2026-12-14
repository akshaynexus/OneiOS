#!/system/bin/sh
# s23/s23-setup-dev.sh — runs AS ROOT ON THE PHONE. Called by setup-s23.sh:
#   s23-setup-dev.sh ACTION FA THERMAL RESERVE
#   ACTION=install|uninstall  FA=0|1  THERMAL=0|1  RESERVE=<e.g. 1280M> or "-"
ACTION=$1; FA=$2; THERMAL=$3; RESERVE=$4
MODID=udmabuf-s23
: "${MODROOT:=/data/adb/modules}"
: "${CONF:=/data/local/tmp/oneios/config/xnuhost.conf}"
: "${SRC:=/data/local/tmp/udmabuf-setup}"
: "${LIVEKO:=/data/local/tmp/udmabuf.ko}"
: "${SKIP_LOAD:=0}"
D=$MODROOT/$MODID

backup_conf() {
  mkdir -p "$(dirname "$CONF")"
  [ -f "$CONF" ] || : > "$CONF"
  cp "$CONF" "$CONF.bak-setup-$(date +%Y%m%d%H%M%S)"
}
delkey() { grep -v "^$1" "$CONF" > "$CONF.tmp"; cat "$CONF.tmp" > "$CONF"; rm -f "$CONF.tmp"; }
setkey() { delkey "$1="; echo "$1=$2" >> "$CONF"; }

if [ "$ACTION" = uninstall ]; then
  rm -rf "$D"
  if [ -f "$CONF" ]; then
    backup_conf
    delkey "thermal-cap-uclamp-max="
    delkey "thermal-cap-dwell-ms="
    delkey "boot-args-add=oneios-fault-around="
  fi
  echo "UNINSTALLED (module removed, setup-managed config lines removed; /dev/udmabuf stays until reboot)"
  exit 0
fi

[ -d "$MODROOT" ] || { echo "ERR: $MODROOT missing (is KernelSU/Magisk installed?)"; exit 3; }
KO=$SRC/udmabuf.ko
[ -f "$KO" ] || KO=$LIVEKO
[ -f "$KO" ] || { echo "ERR: no udmabuf.ko"; exit 5; }

mkdir -p "$D"
cp "$SRC/module.prop" "$D/module.prop" || exit 6
cp "$SRC/service.sh" "$D/service.sh" || exit 6
cp "$KO" "$D/udmabuf.ko" || exit 6
[ "$KO" = "$LIVEKO" ] || cp "$KO" "$LIVEKO"
chmod 755 "$D/service.sh"
chmod 644 "$D/module.prop" "$D/udmabuf.ko"

if [ "$SKIP_LOAD" != 1 ]; then
  [ -e /dev/udmabuf ] || insmod "$D/udmabuf.ko" 2>/dev/null
  sleep 1
  [ -e /dev/udmabuf ] || { echo "ERR: insmod failed, /dev/udmabuf missing"; exit 4; }
fi

backup_conf
if [ "$FA" = 1 ]; then
  grep -q "oneios-fault-around=" "$CONF" || echo "boot-args-add=oneios-fault-around=8" >> "$CONF"
fi
if [ "$THERMAL" = 1 ]; then
  setkey thermal-cap-uclamp-max 448
  setkey thermal-cap-dwell-ms 120000
fi
if [ "$RESERVE" != "-" ] && [ -n "$RESERVE" ]; then
  setkey ram-session-reserve "$RESERVE"
fi
echo "OK"
echo "--- $CONF"
cat "$CONF"
