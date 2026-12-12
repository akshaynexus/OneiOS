#!/system/bin/sh
# Read-only Galaxy A37 hardware inventory for OneiOS porting.
# Safe to run from Termux or an Android shell. Does not require root.
# Reads public Android properties and selected sysfs/procfs nodes only.
# It does not write files, change settings, run benchmarks, open GPU devices,
# allocate DMA buffers, or start an iOS guest.

set -u

section() { printf '\n=== %s ===\n' "$1"; }
read_file() {
  if [ -r "$1" ]; then
    printf '%s: ' "$1"
    tr '\n' ' ' < "$1"
    printf '\n'
  else
    printf '%s: [not readable or absent]\n' "$1"
  fi
}

section "Device identity"
for p in ro.product.model ro.product.device ro.product.vendor.device ro.soc.model ro.soc.manufacturer ro.board.platform ro.build.version.release ro.build.version.sdk; do
  v=$(getprop "$p" 2>/dev/null || true)
  printf '%s=%s\n' "$p" "$v"
done

section "CPU topology and frequency policy (read-only)"
for c in /sys/devices/system/cpu/cpu[0-9]*; do
  [ -d "$c" ] || continue
  n=${c##*cpu}
  printf 'cpu%s: ' "$n"
  if [ -r "$c/regs/identification/midr_el1" ]; then
    tr '\n' ' ' < "$c/regs/identification/midr_el1"
  elif [ -r "$c/regs/identification/midr" ]; then
    tr '\n' ' ' < "$c/regs/identification/midr"
  else
    printf 'MIDR unavailable'
  fi
  printf '\n'
done
for p in /sys/devices/system/cpu/cpufreq/policy[0-9]*; do
  [ -d "$p" ] || continue
  printf '\n%s\n' "${p##*/}"
  for f in related_cpus affected_cpus cpuinfo_min_freq cpuinfo_max_freq scaling_min_freq scaling_max_freq scaling_cur_freq scaling_available_frequencies; do
    [ -r "$p/$f" ] && read_file "$p/$f"
  done
done

section "GPU / DRM identity (no GPU device opened)"
for f in /sys/class/drm/renderD128/device/uevent /sys/class/drm/renderD128/device/vendor /sys/class/drm/renderD128/device/device /sys/class/drm/renderD128/device/revision; do
  read_file "$f"
done
if [ -e /sys/class/drm/renderD128/device/driver ]; then
  printf 'driver_link='
  readlink /sys/class/drm/renderD128/device/driver 2>/dev/null || echo '[unavailable]'
else
  echo 'driver_link=[not exposed]'
fi
for f in /sys/module/sgpu/version /sys/module/amdgpu/version /sys/module/udmabuf/parameters/size_limit_mb /sys/module/udmabuf/parameters/list_limit; do
  read_file "$f"
done

section "DMA heap inventory (names only; no allocations)"
if [ -d /dev/dma_heap ]; then
  for h in /dev/dma_heap/*; do
    [ -e "$h" ] && echo "${h##*/}"
  done
else
  echo '/dev/dma_heap unavailable'
fi
for f in /dev/udmabuf /dev/dma_heap/system; do
  if [ -e "$f" ]; then echo "$f: present"; else echo "$f: absent"; fi
done

section "Display modes exposed by DRM"
found=0
for f in /sys/class/drm/*/modes; do
  [ -r "$f" ] || continue
  found=1
  printf '%s\n' "$f"
  sed -n '1,20p' "$f"
done
[ "$found" -eq 1 ] || echo 'No readable DRM connector mode files found'

section "Input device names (read-only)"
if [ -r /proc/bus/input/devices ]; then
  awk '/^I: Bus=/{print} /^N: Name=/{print} /^H: Handlers=/{print; print ""}' /proc/bus/input/devices
else
  echo '/proc/bus/input/devices unavailable'
fi

section "Memory totals"
for f in MemTotal MemAvailable SwapTotal; do
  awk -v k="$f" '$1 == k ":" {print}' /proc/meminfo 2>/dev/null
done

section "End"
echo 'Read-only inventory complete. Missing fields mean unavailable through these paths, not that the hardware is absent.'
