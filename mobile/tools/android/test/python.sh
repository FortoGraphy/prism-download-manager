#!/bin/bash
# python.sh SCRIPT [FILE…]: runs a Python script on a device with exactly the Python the app has.
# Needs adb and what build.sh made. SERIAL: the device, ABI: x86_64 or arm64-v8a, PYTEST: the test
# program build.sh leaves in its work folder (build/<abi>/pytest).
set -euo pipefail
export MSYS_NO_PATHCONV=1
here=$(cd "$(dirname "$0")" && { pwd -W 2>/dev/null || pwd; })
ABI=${ABI:-x86_64}
libs=${LIBS:-$here/../../../android/app/src/main/jniLibs}
to=/data/local/tmp/prism-tools-$ABI
adb() { "${ADB:-adb}" -s "${SERIAL:?the device, see adb devices}" "$@"; }

adb shell "mkdir -p $to/lib $to/home/tmp $to/test"
adb push --sync "$libs/$ABI/." "$to/lib/" | tail -1
adb push "${PYTEST:?}" "$to/lib/pytest.so" >/dev/null
adb push "$@" "$to/test/" >/dev/null
adb shell "cd $to/test && chmod 755 ../lib/*.so && HOME=$to/home TMPDIR=$to/home/tmp ../lib/pytest.so $to/test/$(basename "$1")"
