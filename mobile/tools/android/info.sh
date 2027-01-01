#!/usr/bin/env bash
# Writes BUILD-INFO.txt (versions, licences, FFmpeg's configuration, sizes) and licences/ (the
# texts) for the app's page about licences. info.sh WORK LIBRARIES (build.sh runs it)
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$1 out=$2
abi=arm64-v8a
[ -e "$work/build/$abi/ffmpeg-args.txt" ] || abi=x86_64
b=$work/build/$abi

{
  echo "What build.sh made for the Android app, and from what."
  echo
  echo "Programs and libraries (all unchanged but for the patches in patches/, licences in licences/):"
  echo
  tr -d '\r' < "$here/sources.txt" | while read -r name sha url licence; do
    case $name in ''|'#'*|*x86_64*) continue ;; esac
    case $name in Python-*) url="$url (only used to compile the modules)" ;; esac
    printf '%-46s %-24s %s\n' "$name" "$licence" "$url"
    [ -z "$sha" ] || printf '    sha256 %s\n' "$sha"
  done
  echo
  echo "Inside of Python's official build for Android:"
  openssl=$(strings -n 8 "$b/python/prefix/lib/libcrypto_python.so" | sed -n 's/^\(OpenSSL 3[0-9.]*\) .*20[0-9][0-9]$/\1/p' | sort -u)
  printf '    %s (Apache-2.0), libffi (MIT), bzip2 (bzip2-1.0.6), liblzma from XZ Utils (0BSD),\n' "$openssl"
  printf '    mpdecimal (BSD-2-Clause), Expat (MIT), HACL* (MIT)\n'
  echo
  echo "Built with the Android NDK $(sed -n 's/Pkg.Revision *= *//p' "$NDK/source.properties"), for Android 10 (API 29) and newer."
  echo
  echo "FFmpeg is a separate program and separate libraries (libffmpeg.so, libffprobe.so, libav*.so,"
  echo "libsw*.so) under the LGPL 2.1 or later, without any GPL, version 3 or non-free part. Its"
  echo "configuration for $abi (x86_64: --arch=x86_64 and --x86asmexe=nasm):"
  echo
  sed 's/^/    /' "$b/ffmpeg-args.txt"
  echo
  echo "    $(sed -n 's/^#define FFMPEG_LICENSE "\(.*\)"/License of this build, as FFmpeg says it: \1/p' "$b/ffmpeg/config.h")"
  echo
  echo "Files:"
  for a in arm64-v8a x86_64; do
    [ -d "$out/$a" ] || continue
    echo
    echo "$a ($(cat "$out/$a"/*.so | wc -c) bytes; the Python modules libpy-*.so together)"
    echo "    sha256 of all, in the order of their names: $(cat "$out/$a"/*.so | sha256sum | cut -d' ' -f1)"
    (cd "$out/$a" && for f in $(ls | grep -v '^libpy-'); do printf '    %10d  %s\n' "$(stat -c %s "$f")" "$f"; done
      printf '    %10d  %s\n' "$(cat libpy-*.so | wc -c)" 'libpy-*.so')
  done
} > "$here/BUILD-INFO.txt"

mkdir -p "$here/licences"
text() { # name file…
  local name=$1; shift
  { local f first=1
    for f in "$@"; do
      [ -n "$first" ] || printf '\n%s\n\n' "----------------------------------------------------------------"
      tr -d '\r' < "$f"
      first=
    done; } > "$here/licences/$name.txt"
}
d=$b/app
notices=$(python3 -I "$here/src/notices.py" "$work"/build/*/ffmpeg)
text ffmpeg "$b/ffmpeg/COPYING.LGPLv2.1" <(echo "$notices")
text lame "$b/lame/COPYING"
text dav1d "$b/dav1d/COPYING"
text libvpx "$b/vpx/LICENSE" "$b/vpx/PATENTS"
text opus "$b/opus/COPYING"
text libwebp "$b/webp/COPYING" "$b/webp/PATENTS"
# With the licence of Unicode's data, from which its tables are made.
text quickjs-ng "$b/qjs/LICENSE" <(sed -n '/^UNICODE LICENSE/,/^\*\//p' "$b/qjs/libunicode-table.h" | sed '$d')
# The second one has OpenSSL, libffi, Expat, mpdecimal and Unicode; bzip2 and XZ ask for no notice.
text python "$work/host-python/LICENSE" "$work/host-python/Doc/license.rst" \
  <(echo 'HACL*'; sed '/^ \*\//q' "$work/host-python/Modules/_hacl/Hacl_Hash_SHA2.c")
text yt-dlp "$d"/yt_dlp-*.dist-info/licenses/LICENSE
# With the licences of the two parsers inside of it, which stand at the start of the script.
text yt-dlp-ejs "$d"/yt_dlp_ejs-*.dist-info/licenses/LICENSE <(sed '/^ \*\//q' "$d/yt_dlp_ejs/yt/solver/lib.min.js")
text certifi "$d"/certifi-*.dist-info/licenses/LICENSE
text requests "$d"/requests-*.dist-info/licenses/{LICENSE,NOTICE}
text urllib3 "$d"/urllib3-*.dist-info/licenses/LICENSE.txt
text idna "$d"/idna-*.dist-info/licenses/LICENSE.md
text charset-normalizer "$d"/charset_normalizer-*.dist-info/licenses/LICENSE
text websockets "$d"/websockets-*.dist-info/licenses/LICENSE
text pycryptodomex "$b/pcd/LICENSE.rst"
text brotli "$b/brotli/LICENSE"
echo "wrote $here/BUILD-INFO.txt and $(ls "$here/licences" | wc -l) licences"
