#!/system/bin/sh
MODDIR=${0%/*}
LOG=/data/local/tmp/udmabuf-autoload.log
while [ "$(getprop sys.boot_completed)" != 1 ]; do sleep 2; done
for i in 1 2 3 4 5; do
  [ -e /dev/udmabuf ] && { echo "ok /dev/udmabuf (try $i)" >> $LOG; exit 0; }
  insmod "$MODDIR/udmabuf.ko" >> $LOG 2>&1 || insmod /data/local/tmp/udmabuf.ko >> $LOG 2>&1
  sleep 2
done
[ -e /dev/udmabuf ] && echo "ok" >> $LOG || echo "FAIL" >> $LOG
