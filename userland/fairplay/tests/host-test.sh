#!/bin/sh
# userland/fairplay/tests/host-test.sh — offline host tests for oneios-fairplayd's
# vendored iOSStore FairPlay engine, pickle/dependency auth parse, offline decrypt
# of a synthetic IPA, and the daemon compile check. No network, no Apple inputs.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
FP=$(cd "$HERE/.." && pwd)
ROOT=$(cd "$FP/../.." && pwd)
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

if command -v clang++ >/dev/null 2>&1; then
  CXX=clang++
else
  CXX=g++
fi
COMMON="-std=c++20 -O1 -Wall -Wextra -Wno-unused-function -Wno-unused-parameter -Wno-missing-field-initializers"

echo "== oneios-fairplayd host-test ($CXX) =="

echo "--- 1. build vendored engine (fairplay/ + core subset) ---"
OBJ="$WORK/obj"
mkdir -p "$OBJ"
# shellcheck disable=SC2044
for f in $(cd "$FP" && find fairplay core -name '*.cpp' | sort); do
  o="$OBJ/$(echo "$f" | tr '/' '_').o"
  # shellcheck disable=SC2086
  "$CXX" $COMMON -I "$FP" -c "$FP/$f" -o "$o" &
done
wait

echo "--- 2. test_fairplay (Authorization::parse, credential import/unwrap, offline decrypt) ---"
# shellcheck disable=SC2086
"$CXX" $COMMON -I "$FP" "$HERE/test_fairplay.cpp" "$OBJ"/*.o -lz -lpthread -o "$WORK/t_fairplay"
(cd "$FP" && "$WORK/t_fairplay")

echo "--- 3. compile-check oneios_fairplayd.mm (macOS Foundation) ---"
if [ "$(uname -s)" = Darwin ] && command -v clang++ >/dev/null 2>&1; then
  # shellcheck disable=SC2086
  clang++ -std=c++20 -fobjc-arc -fsyntax-only $COMMON -Wno-deprecated-declarations -I "$FP" "$FP/oneios_fairplayd.mm"
  echo "PASS: oneios_fairplayd.mm syntax check"
else
  echo "SKIP: oneios_fairplayd.mm syntax check (needs macOS Foundation)"
fi

echo "== oneios-fairplayd host-test: PASS =="
