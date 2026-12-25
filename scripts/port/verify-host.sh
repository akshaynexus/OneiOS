#!/bin/sh
# Read-only host check for OneiOS porting (run on the phone as root beside One UI).
# Exits 0 when model, device and SoC are one of the phones this tree has a record for; 2 otherwise.
# Prints the GPU, udmabuf and CPU facts a port needs; changes nothing.
#   SM-S928* e3q  SM8650   Galaxy S24 Ultra (home)                       Adreno 750, KGSL
#   SM-S938* pa3q SM8750   Galaxy S25 Ultra (docs/s25.md)                Adreno 830, KGSL
#   SM-S931* pa1q SM8750   Galaxy S25 (docs/s25.md)                      Adreno 830, KGSL
#   SM-S936* pa2q SM8750   Galaxy S25+ (docs/s25.md)                     Adreno 830, KGSL
#   SM-S948* m3q  SM8850   Galaxy S26 Ultra (docs/s26.md)            Adreno 840, KGSL
#   SM-F741* b6q SM8650   Galaxy Z Flip6 (docs/flip6.md)                Adreno 750, KGSL
#   SM-S911* dm1q SM8550   Galaxy S23 (docs/s23.md, issue #111)    Adreno 740, KGSL
#   SM-S918* dm3q SM8550   Galaxy S23 Ultra (docs/s23.md, issue #531) Adreno 740, KGSL
#   SM-S906* g0q  SM8450   Galaxy S22+ (docs/s22.md)                Adreno 730, KGSL (kernel 5.10, no udmabuf)
#   SM-S921B e1s s5e9945   Galaxy S24 Exynos (docs/s24-exynos.md)        Xclipse 940, sgpu/amdgpu (iKernel)
#   SM-A566* a56x s5e8855  Galaxy A56 (docs/a56.md)                      Xclipse 540, amdgpu
#   SM-A356B a35x s5e8835 Galaxy A35 5G (docs/a35.md)                   Mali-G68 (2D)
#   SM-A556* a55x s5e8845  Galaxy A55 (docs/a55.md)                      Xclipse 530, sgpu/amdgpu (gpu=auto)
#   Mi A3    laurel_sprout SM6125/trinket Xiaomi Mi A3 (docs/laurel-sprout.md) Adreno 610, KGSL (4.14 often lacks udmabuf -> 2D)
#   Pixel 6 Pro raven gs101     Google Pixel 6 Pro (docs/pixel6pro.md)           Mali-G78 (2D)
#   SM-A075* a07  MT6789[V/CD]  Galaxy A07 4G (docs/a07-4g.md)                    Mali-G57 (2D), MediaTek
# Stand-in (host tests, scripts/port/test-verify-host.sh): VERIFY_HOST_GETPROP names the getprop to run,
# VERIFY_HOST_ROOT is prefixed to every /sys and /dev path.

set -eu

GETPROP=${VERIFY_HOST_GETPROP:-getprop}
R=${VERIFY_HOST_ROOT:-}
MODEL=$("$GETPROP" ro.product.model 2>/dev/null || true)
DEVICE=$("$GETPROP" ro.product.device 2>/dev/null || true)
SOC=$("$GETPROP" ro.soc.model 2>/dev/null || true)
BOARD=$("$GETPROP" ro.board.platform 2>/dev/null || true)

echo "host: model=$MODEL device=$DEVICE soc=$SOC board=$BOARD"

case "$MODEL" in
  SM-S928*) HOST=s24-ultra WANT_DEVICE=e3q WANT_SOC=SM8650 ;;
  SM-S938*) HOST=s25-ultra WANT_DEVICE=pa3q WANT_SOC=SM8750 ;;
  SM-S931*) HOST=s25 WANT_DEVICE=pa1q WANT_SOC=SM8750 ;;
  SM-S936*) HOST=s25-plus WANT_DEVICE=pa2q WANT_SOC=SM8750 ;;
  SM-S948*) HOST=s26-ultra WANT_DEVICE=m3q WANT_SOC=SM8850 ;;
  SM-F741*) HOST=flip6 WANT_DEVICE=b6q WANT_SOC=SM8650 ;;
  SM-S911*) HOST=s23 WANT_DEVICE=dm1q WANT_SOC=SM8550 ;;
  SM-S918*) HOST=s23-ultra WANT_DEVICE=dm3q WANT_SOC=SM8550 ;;
  SM-S906*) HOST=s22-plus WANT_DEVICE=g0q WANT_SOC=SM8450 ;;
  SM-S942*|SM-S941*)
    case "$DEVICE:$SOC" in
      m1s:*|*:s5e9965) HOST=s26-exynos WANT_DEVICE=m1s WANT_SOC=s5e9965 ;;
      *) HOST=s26 WANT_DEVICE=m1q WANT_SOC=SM8850 ;;
    esac
    ;;
  SC-51G*|SCG36*) HOST=s26 WANT_DEVICE=m1q WANT_SOC=SM8850 ;;
  SM-S921B) HOST=s24-exynos WANT_DEVICE=e1s WANT_SOC=s5e9945 ;;
  SM-A566*) HOST=a56 WANT_DEVICE=a56x WANT_SOC=s5e8855 ;;
  SM-A356B) HOST=a35 WANT_DEVICE=a35x WANT_SOC=s5e8835 ;;
  SM-A556*) HOST=a55 WANT_DEVICE=a55x WANT_SOC=s5e8845 ;;
  "Pixel 6 Pro") HOST=pixel-6-pro WANT_DEVICE=raven WANT_SOC=Tensor ;;
  "Mi A3"*) HOST=xiaomi-mi-a3 WANT_DEVICE=laurel_sprout WANT_SOC=SM6125 ;;
  SM-A075*) HOST=a07 WANT_DEVICE=a07 WANT_SOC=MT6789 ;;
  *) echo "verify-host: unsupported model (need SM-S928, SM-S938, SM-S931, SM-S936, SM-S948, SM-F741, SM-S911, SM-S918, SM-S906, SM-S942/SM-S941/SC-51G/SCG36, SM-S921B, SM-A566, SM-A556, SM-A356B, SM-A075, Mi A3 or Pixel 6 Pro)" >&2; exit 2 ;;
esac
if [ "$HOST" = xiaomi-mi-a3 ]; then
  case "$SOC:$BOARD" in
    SM6125:*|Trinket:*|trinket:*|:trinket) ;;
    *) echo "verify-host: $MODEL but soc=$SOC board=$BOARD (expected SM6125/Trinket or board=trinket)" >&2; exit 2 ;;
  esac
elif [ "$HOST" = a07 ]; then
  # MediaTek names the same SoC "MT6789" or "MT6789V/CD" (ro.soc.model) on ro.board.platform mt6789.
  case "$SOC" in
    MT6789|MT6789V/CD|MT6789V|"") ;;
    *) echo "verify-host: $MODEL but soc=$SOC (expected MT6789 or MT6789V/CD)" >&2; exit 2 ;;
  esac
  case "$BOARD" in
    mt6789|MT6789|"") ;;
    *) echo "verify-host: $MODEL but board=$BOARD (expected mt6789)" >&2; exit 2 ;;
  esac
  if [ -z "$SOC" ] && [ -z "$BOARD" ]; then
    echo "verify-host: $MODEL but no soc and no board (need MT6789 or mt6789)" >&2; exit 2
  fi
else
  [ "$SOC" = "$WANT_SOC" ] || { echo "verify-host: $MODEL but soc=$SOC (expected $WANT_SOC)" >&2; exit 2; }
fi
[ "$DEVICE" = "$WANT_DEVICE" ] || { echo "verify-host: $WANT_SOC but device=$DEVICE (expected $WANT_DEVICE)" >&2; exit 2; }

echo "verify-host: profile ok ($HOST)"

if [ -r "$R/sys/class/kgsl/kgsl-3d0/device/chipid" ]; then
  printf 'kgsl chipid: '
  cat "$R/sys/class/kgsl/kgsl-3d0/device/chipid" 2>/dev/null || true
elif [ "$HOST" = a56 ] || [ "$HOST" = a55 ] || [ "$HOST" = s24-exynos ]; then
  # Xclipse (sgpu, the amdgpu UAPI): the render node the A56's fork opened and xnuhost's gpu3d_amdgpu serves when
  # the session asks for 3D. The A55 tries it with gpu=auto on dma-heap RAM (ram-heap=1, docs/a55.md).
  if [ -e "$R/dev/dri/renderD128" ]; then
    echo "amdgpu render node: /dev/dri/renderD128"
    drv=$(sed -n 's/^DRIVER=//p' "$R/sys/class/drm/renderD128/device/uevent" 2>/dev/null)
    if [ -n "$drv" ]; then echo "drm driver: $drv"; fi
  else echo "amdgpu render node: none at /dev/dri/renderD128"; fi
elif [ "$HOST" = a07 ]; then
  # ARM Mali on MediaTek: the proprietary kbase driver behind /dev/mali0, not KGSL and not a DRM render node, so no
  # 3D backend in this tree can use it and the session is 2D (docs/a07-4g.md).
  if [ -e "$R/dev/mali0" ]; then
    echo "mali node: /dev/mali0 (kbase; no KGSL, no amdgpu: xnuhost runs 2D)"
  else
    echo "mali node: none at /dev/mali0 (xnuhost runs 2D)"
  fi
  if [ -e "$R/dev/dri/renderD128" ]; then
    echo "note: /dev/dri/renderD128 exists; the A07 profile still runs 2D (no radeonsi/Turnip for Mali)"
  fi
else
  echo "kgsl chipid: none ($R/sys/class/kgsl/kgsl-3d0 missing: xnuhost will run 2D)"
fi
if [ -r "$R/sys/module/udmabuf/parameters/size_limit_mb" ]; then
  printf 'udmabuf size_limit_mb: '
  cat "$R/sys/module/udmabuf/parameters/size_limit_mb"
  printf 'udmabuf list_limit: '
  cat "$R/sys/module/udmabuf/parameters/list_limit"
fi

ncpu=$(ls -d "$R"/sys/devices/system/cpu/cpu[0-9]* 2>/dev/null | wc -l | tr -d ' ')
echo "cpus: $ncpu"

exit 0
