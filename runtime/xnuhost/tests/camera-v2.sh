#!/bin/sh
# SPDX-License-Identifier: MIT
# Exercise the guest production mapper/decoder; the Rust host suite exercises the production sender.
set -eu
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
dir=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
"${CC:-cc}" -std=c11 -O2 -Wall -Wextra -Werror "$dir/../../../userland/ikernel-camera/shared_transport_test.c" -o "$tmp/camera-v2"
"$tmp/camera-v2"
