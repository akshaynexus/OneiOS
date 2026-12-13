#!/bin/bash
# Host tests of the capture plug-in on a Mac (macOS 27: CoreMedia's derived objects and CMCapture's capture classes are
# there, as on iOS 27). tests/test_jpeg_mac.m: the Live Photo's intermediate JPEGs on lanes, with macOS's own
# BWIntermediateJPEGCompressor. tests/test_device_mac.m: the device (macOS's BWFigCaptureDeviceVendor makes it with our
# create function). Elsewhere it says so and passes. The plug-in's own lines go to stderr here.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
if [ "$(uname -s)" != Darwin ] || [ ! -e /System/Library/PrivateFrameworks/CMCapture.framework ]; then
  echo "camera device (Mac): not a Mac with CMCapture: skipped"; exit 0
fi
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
sources="OneiOSCamera.c OneiOSCaptureDevice.c oneios_camera_formats.c oneios_camera_pool.c oneios_camera_lanes.c oneios_camera_scale.c oneios_camera_reader.c oneios_camera_m2m.c oneios_camera_m2m_objc.c OneiOSInference.c"
build() {
  # shellcheck disable=SC2086
  clang -fobjc-arc -fblocks -O1 -Wall -Wextra -Werror -Wno-unused-parameter -fsanitize=address,undefined -I. -I../../drivers/camera -DONEIOS_CAMERA_SAY_STDERR \
    "-DONEIOS_CAMERA_NODE_PATH=getenv(\"ONEIOS_TEST_NODE\")" "-DONEIOS_CAMERA_SESSION_PLIST=getenv(\"ONEIOS_TEST_PLIST\")" \
    $sources "$1" \
    -framework Foundation -framework CoreMedia -framework CoreVideo -framework IOSurface -framework ImageIO -framework CoreGraphics -o "$2"
}
build tests/test_jpeg_mac.m "$dir/jpeg"
build tests/test_device_mac.m "$dir/test"
"$dir/jpeg"
ONEIOS_TEST_NODE=$dir/node ONEIOS_TEST_PLIST=$dir/AVCaptureSession.plist "$dir/test"
