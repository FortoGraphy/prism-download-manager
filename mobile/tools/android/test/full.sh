#!/bin/bash
# full.sh: a disk that fills up while ffmpeg writes. yt-dlp has to say so, keep what it downloaded
# and leave nothing half made. After test/stop.py, with the same variables; only on an emulator
# whose adb may be root, for a small disk of its own.
set -euo pipefail
export MSYS_NO_PATHCONV=1
to=/data/local/tmp/prism-tools-${ABI:-x86_64}
adb() { "${ADB:-adb}" -s "${SERIAL:?the device, see adb devices}" "$@"; }

adb root >/dev/null; sleep 3; adb wait-for-device
out=$(adb shell "mkdir -p /mnt/small && mount -t tmpfs -o size=900k,mode=777 tmpfs /mnt/small && cd $to/home || exit
  for what in '140 -x --audio-format wav' '134+140 --merge-output-format mp4'; do
    HOME=$to/home TMPDIR=$to/home/tmp $to/lib/libytdlp.so --ignore-config --load-info-json page.json \
      -P /mnt/small -o '%(format_id)s.%(ext)s' -f \$what 2>&1 | grep -a ^ERROR
    ls /mnt/small; rm -f /mnt/small/*
  done
  umount /mnt/small; rmdir /mnt/small; chown -R shell:shell $to/home" | tr -d '\r')
adb unroot >/dev/null; sleep 2; adb wait-for-device
echo "$out"
[ "$out" = 'ERROR: Postprocessing: audio conversion failed: No space left on device
140.m4a
ERROR: Postprocessing: No space left on device
134+140.f134.mp4
134+140.f140.m4a' ] && echo 'all good' || { echo BAD; exit 1; }
