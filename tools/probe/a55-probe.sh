#!/system/bin/sh
# a55-probe.sh: read-only inventory for OneiOS hosted-XNU bring-up on Galaxy A55.
# Run from a root terminal or:
#   adb push tools/probe/a55-probe.sh /data/local/tmp/
#   adb shell su -c 'sh /data/local/tmp/a55-probe.sh'
#
# Writes only a new /data/local/tmp/oneios-a55-probe-* folder and its archive.
# It never changes boot settings, mounts, SELinux, frequencies, display settings or services.
# It does not collect serial numbers, IMEIs, Android IDs, phone numbers, MAC addresses,
# subscriber information, full logcat or unrestricted getprop output.

STAMP=$(date +%Y%m%d-%H%M%S 2>/dev/null || echo now)
BASE=/data/local/tmp
OUT=$BASE/oneios-a55-probe-$STAMP
n=0
while ! mkdir "$OUT" 2>/dev/null; do
  n=$((n + 1))
  OUT=$BASE/oneios-a55-probe-$STAMP-$n
done

TIMEOUT=
command -v timeout >/dev/null 2>&1 && TIMEOUT=timeout

run() {
  name=$1
  shift
  {
    printf '# command:'
    for arg in "$@"; do printf ' %s' "$arg"; done
    printf '\n'
    if [ -n "$TIMEOUT" ]; then
      timeout 20 "$@"
    else
      "$@"
    fi
    result=$?
    printf '# exit: %s\n' "$result"
  } > "$OUT/$name.txt" 2>&1
}

# These facts are deliberately selected; never dump every Android property.
{
  for key in \
    ro.product.model ro.product.device ro.product.name ro.product.board \
    ro.board.platform ro.soc.model ro.soc.manufacturer ro.hardware \
    ro.build.version.release ro.build.version.sdk ro.build.version.security_patch \
    ro.build.version.oneui ro.build.version.sem_platform_int \
    ro.build.version.sem_platform_minor ro.build.PDA ro.build.AP \
    ro.kernel.version ro.bootloader ro.boot.hardware.revision \
    ro.boot.verifiedbootstate ro.boot.flash.locked ro.boot.vbmeta.device_state \
    ro.boot.warranty_bit ro.boot.kg ro.boot.kg_state ro.boot.rmm ro.boot.rmm_state \
    ro.boot.secureboot ro.oem_unlock_supported sys.oem_unlock_allowed \
    ro.product.cpu.abilist ro.zygote ro.vendor.api_level ro.product.first_api_level \
    ro.sf.lcd_density; do
    printf '%s=%s\n' "$key" "$(getprop "$key" 2>/dev/null)"
  done
  echo "uname: $(uname -a 2>&1)"
  echo "uid: $(id 2>&1)"
  echo "SELinux: $(getenforce 2>&1)"
  echo "SELinux context: $(id -Z 2>&1)"
  echo "page size: $(getconf PAGESIZE 2>&1)"
  echo "su path: $(command -v su 2>/dev/null)"
  echo "root check: $(su -c id 2>&1)"
} > "$OUT/identity-root.txt" 2>&1

run kernel_version cat /proc/version
run kernel_cmdline cat /proc/cmdline
run kernel_meminfo sh -c 'grep -E "^(MemTotal|MemFree|MemAvailable|SwapTotal|SwapFree|CmaTotal|CmaFree|HugePages_Total|Hugepagesize):" /proc/meminfo'
run kernel_vm sh -c 'for f in /proc/sys/vm/overcommit_memory /proc/sys/vm/max_map_count /proc/sys/vm/swappiness; do echo "$f: $(cat "$f" 2>&1)"; done'
run kernel_config sh -c '
  if [ -r /proc/config.gz ]; then
    (zcat /proc/config.gz 2>/dev/null || gzip -dc /proc/config.gz 2>/dev/null) |
      grep -E "^(# )?CONFIG_(ARM64_(4K|16K|64K)_PAGES|ARM64_VA_BITS|ARM64_PTR_AUTH|KVM|VIRTUALIZATION|DRM|DRM_AMDGPU|DRM_VIRTIO_GPU|UDMABUF|DMABUF_HEAPS|DMA_HEAPS|ANDROID_BINDER_IPC|ANDROID_BINDERFS|SECCOMP|SECCOMP_FILTER|MODULES|MODULE_SIG|CGROUPS|MEMCG|SECURITY_SELINUX|TRANSPARENT_HUGEPAGE|HZ|HZ_[0-9]+)[= ]"
  else
    echo "no readable /proc/config.gz"
  fi'
run cpuinfo cat /proc/cpuinfo
{
  for cpu in 0 1 2 3 4 5 6 7; do
    dir=/sys/devices/system/cpu/cpu$cpu
    [ -d "$dir" ] || continue
    echo "== cpu$cpu =="
    for rel in cpu_capacity topology/core_id topology/cluster_id \
      regs/identification/midr_el1 regs/identification/revidr_el1 \
      cpufreq/cpuinfo_max_freq cpufreq/cpuinfo_min_freq cpufreq/scaling_governor \
      cpufreq/related_cpus; do
      file=$dir/$rel
      [ -r "$file" ] && printf '%s: %s\n' "$rel" "$(head -c 300 "$file" 2>&1 | tr '\n' ' ')"
    done
  done
  for file in /sys/devices/system/cpu/online /sys/devices/system/cpu/present; do
    [ -r "$file" ] && printf '%s: %s\n' "$file" "$(cat "$file" 2>&1)"
  done
} > "$OUT/cpu-topology.txt" 2>&1

# Xclipse 530 / Samsung sgpu / DMA-BUF path. Named nodes only; no sysfs tree walk.
run gpu_nodes sh -c 'ls -lZ /dev/dri /dev/dri/renderD128 /dev/udmabuf /dev/dma_heap /dev/dma_heap/system 2>&1'
run gpu_drm sh -c '
  for file in /sys/class/drm/version /sys/class/drm/card0/device/uevent \
    /sys/class/drm/card0/device/vendor /sys/class/drm/card0/device/device \
    /sys/class/drm/card0/device/revision /sys/class/drm/card0/device/driver/module/version \
    /sys/class/drm/renderD128/device/uevent; do
    [ -r "$file" ] && { echo "== $file"; head -c 2000 "$file"; echo; }
  done
  for file in /sys/class/drm/card0-DSI-1/status /sys/class/drm/card0-DSI-1/modes; do
    [ -r "$file" ] && { echo "== $file"; cat "$file"; }
  done'
run gpu_modules sh -c 'grep -iE "^(sgpu|amdgpu|drm|udmabuf|dma_heap|dma_buf)" /proc/modules 2>&1'
run dma_heap sh -c '
  for file in /sys/kernel/dma_heap/system/available /sys/module/udmabuf/parameters/size_limit /sys/module/udmabuf/parameters/list_limit; do
    [ -r "$file" ] && { echo "== $file"; head -c 1200 "$file"; echo; }
  done
  for file in /sys/kernel/dma_heap/system/total_bytes /sys/kernel/dma_heap/system/total_allocated_bytes; do
    [ -r "$file" ] && echo "$file: $(cat "$file" 2>&1)"
  done'

run display_size sh -c 'wm size; wm density'
run display_modes sh -c 'dumpsys display 2>&1 | grep -E "DisplayDeviceInfo|supportedModes|mActiveModeId|defaultModeId|renderFrameRate" | cut -c1-1200 | head -20'
run display_backlight sh -c '
  for dir in /sys/class/backlight/panel /sys/class/backlight/panel0-backlight /sys/class/backlight/backlight; do
    [ -d "$dir" ] || continue
    echo "== $dir"
    for file in max_brightness brightness actual_brightness bl_power type; do
      [ -r "$dir/$file" ] && echo "$file: $(cat "$dir/$file" 2>&1)"
    done
  done'
run input_devices cat /proc/bus/input/devices
run input_capabilities sh -c 'getevent -p 2>&1 | head -220'
run haptics sh -c 'grep -i -B1 -A8 -E "vib|haptic|force.feedback|gpio_keys|sec_touchscreen" /proc/bus/input/devices | head -100'

run treble_services sh -c '
  service list 2>&1 | grep -iE "battery|health|thermal|wifi|wlan|bluetooth|audio|camera|sensor|power" | head -100
  echo "--- selected VINTF manifest paths ---"
  for file in /vendor/etc/vintf/manifest.xml /odm/etc/vintf/manifest.xml \
    /vendor/etc/vintf/manifest/manifest.xml; do
    [ -r "$file" ] && grep -iE -B2 -A8 "health|thermal|wifi|bluetooth|audio|camera|sensors|power" "$file"
  done'
run hal_inventory sh -c '
  for dir in /vendor/lib64/hw /odm/lib64/hw /vendor/bin/hw /odm/bin/hw; do
    [ -d "$dir" ] || continue
    echo "== $dir"
    ls "$dir" 2>&1 | grep -iE "health|thermal|wifi|wlan|bluetooth|audio|camera|sensor|power" | head -80
  done'
run wifi_state sh -c 'cmd wifi status 2>&1; getprop | grep -iE "wifi.*(interface|hal)|wlan.*(driver|firmware)" | head -40'
run bluetooth_state sh -c 'service list 2>&1 | grep -i bluetooth; getprop | grep -iE "bluetooth.*(hal|stack|hci)" | head -40'
run audio_state sh -c 'dumpsys audio 2>&1 | grep -E "Devices:|Audio routes|mMode|Communication|AUDIO_DEVICE_OUT|AUDIO_DEVICE_IN" | head -100'
run camera_inventory sh -c 'dumpsys media.camera 2>&1 | grep -E "Number of camera|Camera ID|Device version|Facing|CameraDevice" | head -80'
run codec_inventory sh -c '
  for file in /vendor/etc/media_codecs.xml /vendor/etc/media_codecs_performance.xml \
    /odm/etc/media_codecs.xml; do
    [ -r "$file" ] || continue
    echo "== $file"
    grep -iE "OMX|c2\\.|encoder|decoder|avc|hevc|vp9|av1" "$file" | head -100
  done'

run sensor_inventory sh -c '
  service list 2>&1 | grep -i sensor
  dumpsys sensorservice 2>&1 | grep -iE "sensor|light|accelerometer|gyroscope|proximity|barometer" | head -120'
run battery_inventory sh -c '
  for dir in /sys/class/power_supply/battery /sys/class/power_supply/usb \
    /sys/class/power_supply/ac /sys/class/power_supply/wireless; do
    [ -d "$dir" ] || continue
    echo "== $dir"
    for file in type status health present capacity voltage_now current_now temp technology; do
      [ -r "$dir/$file" ] && echo "$file: $(cat "$dir/$file" 2>&1)"
    done
  done'
run thermal_inventory sh -c '
  for n in 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23; do
    dir=/sys/class/thermal/thermal_zone$n
    [ -d "$dir" ] || continue
    printf "%s: %s temp=%s\n" "$dir" "$(cat "$dir/type" 2>&1)" "$(cat "$dir/temp" 2>&1)"
  done'
# Do not dump dmesg or logcat: they may contain unrelated process names and user activity.

# Existing install check is only an inventory; it does not start or repair a session.
run existing_oneios sh -c '
  for path in /data/local/tmp/oneios /data/local/tmp/oneios/bin /data/local/tmp/oneios/image; do
    [ -e "$path" ] && ls -ldZ "$path"
  done
  for file in /data/local/tmp/oneios/oneios_switch.sh /data/local/tmp/oneios/oneios_return.sh; do
    [ -f "$file" ] && ls -lZ "$file"
  done'

ARCHIVE=$BASE/oneios-a55-probe-$STAMP.tar.gz
if tar -czf "$ARCHIVE" -C "$BASE" "$(basename "$OUT")" 2>/dev/null; then
  copied=
  for dir in /storage/emulated/0/Download /sdcard/Download; do
    [ -d "$dir" ] || continue
    if cp "$ARCHIVE" "$dir/" 2>/dev/null; then
      copied=$dir/$(basename "$ARCHIVE")
      break
    fi
  done
  [ -n "$copied" ] && echo "copy: $copied"
  echo "A55 probe complete: $ARCHIVE ($(ls "$OUT" | wc -l | tr -d ' ') files)"
else
  echo "A55 probe complete; tar failed. Send files from: $OUT"
fi
