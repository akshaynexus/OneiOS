#!/usr/bin/env bash
# Offline fixture: validate candidate metadata and output checks, not guest binaries.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
script="$here/../build-test-candidate.sh"
bash -n "$script"
xclipse_patch="$here/../patches/mesa/0008-amdgpu-xclipse530-drm-342.patch"
git apply --numstat "$xclipse_patch" >/dev/null
grep -Fq 'device_info.family == FAMILY_XCLIPSE ? 42' "$xclipse_patch"
grep -Fq 'info->is_virtio ? 49 : 54' "$xclipse_patch"
grep -Fq 'AMDGPU_INFO_DEV_INFO' "$xclipse_patch"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
mkdir OneiOSRadeonMetal.bundle OneiOSRadeonGL.bundle
printf 'kind=test-only\nguest=iPhone10,3 20F66\ncommit=1111111111111111111111111111111111111111\narch=arm64\n' > SOURCE.txt
for name in OneiOSRadeonMetal OneiOSRadeonGL; do
  printf 'iPhone10,3 20F66\n' > "$name.bundle/oneios-target"
  printf 'fixture\n' > "$name.bundle/Info.plist"
  printf 'fixture\n' > "$name.bundle/$name"
  printf 'fixture\n' > "$name.check.txt"
done
for file in OneiOSRadeonMetal.bundle/libOneiOSRadeonAir.dylib OneiOSRadeonMetal.gpuaddon OneiOSRadeonMetal.gpuaddon.cdhashes; do
  printf 'fixture\n' > "$file"
done
if command -v sha256sum >/dev/null 2>&1; then sums=sha256sum; else sums='shasum -a 256'; fi
$sums SOURCE.txt \
  OneiOSRadeonMetal.bundle/Info.plist OneiOSRadeonMetal.bundle/oneios-target \
  OneiOSRadeonMetal.bundle/OneiOSRadeonMetal OneiOSRadeonMetal.bundle/libOneiOSRadeonAir.dylib \
  OneiOSRadeonGL.bundle/Info.plist OneiOSRadeonGL.bundle/oneios-target OneiOSRadeonGL.bundle/OneiOSRadeonGL \
  OneiOSRadeonMetal.gpuaddon OneiOSRadeonMetal.gpuaddon.cdhashes \
  OneiOSRadeonMetal.check.txt OneiOSRadeonGL.check.txt > SHA256SUMS
bash "$script" verify "$tmp"
reject() { if bash "$script" verify "$tmp"; then printf '%s\n' "unexpectedly accepted: $1" >&2; exit 1; fi; }
printf 'iPhone18,2 24B156\n' > OneiOSRadeonGL.bundle/oneios-target
reject wrong-target
printf 'iPhone10,3 20F66\n' > OneiOSRadeonGL.bundle/oneios-target
printf 'tampering\n' >> OneiOSRadeonMetal.gpuaddon
reject changed-payload
printf 'fixture\n' > OneiOSRadeonMetal.gpuaddon
rm OneiOSRadeonMetal.gpuaddon.cdhashes
reject missing-sidecar
echo 'Xclipse candidate verification: target, checksums, and refusal cases passed'
