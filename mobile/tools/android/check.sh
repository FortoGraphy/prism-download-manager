#!/usr/bin/env bash
# Checks what build.sh made: check.sh LIBRARIES NDK-BIN [WORK]. Every file must be for its
# processor, work with 16 KB pages, need only Android's libraries or ones shipped with it, and hold
# no paths of this computer to look for libraries in, nor the folder WORK it was built in.
set -euo pipefail
out=$1 bin=$2 work=${3:-}
bad=0
fail() { echo "BAD $*" >&2; bad=1; }
# Libraries every Android 10 has, and lets an app use.
system=" libc.so libm.so libdl.so liblog.so libz.so libandroid.so libmediandk.so "

for abi in arm64-v8a x86_64; do
  dir=$out/$abi
  [ -d "$dir" ] || continue
  n=0
  for f in "$dir"/*.so; do
    name=$(basename "$f")
    h=$("$bin/llvm-readelf" -hWld "$f" 2>/dev/null) || { fail "$abi/$name isn't an ELF file"; continue; }
    case $abi in arm64-v8a) machine=AArch64 ;; *) machine=X86-64 ;; esac
    grep -q "Machine:.*$machine" <<<"$h" || fail "$abi/$name is for another processor"
    grep -q 'Type:.*DYN' <<<"$h" || fail "$abi/$name can't be loaded anywhere (no PIE)"
    grep -E '^ *LOAD' <<<"$h" | awk '{print $NF}' | grep -qv '^0x4000$' && fail "$abi/$name isn't aligned to 16 KB"
    grep -q 'TEXTREL' <<<"$h" && fail "$abi/$name changes its own code"
    grep -E '^ *LOAD' <<<"$h" | grep -q 'RWE' && fail "$abi/$name has code that can be written to"
    path=$(grep -oE '(RUNPATH|RPATH).*\[.*\]' <<<"$h" | sed 's/.*\[\(.*\)\]/\1/' || true)
    [ -z "$path" ] || [ "$path" = '$ORIGIN' ] || fail "$abi/$name looks for libraries in $path"
    for need in $(sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' <<<"$h"); do
      [ -e "$dir/$need" ] || [[ $system == *" $need "* ]] || fail "$abi/$name needs $need"
    done
    case $name in libffmpeg.so|libffprobe.so|libytdlp.so|libqjs.so)
      grep -q 'interpreter: /system/bin/linker64' <<<"$h" || fail "$abi/$name isn't a program" ;;
    esac
    [ -z "$work" ] || ! grep -qF "$work/" "$f" || fail "$abi/$name names the folder it was built in"
    n=$((n + 1))
  done
  for name in libffmpeg libffprobe libytdlp libqjs libpystd libpyapp; do
    [ -e "$dir/$name.so" ] || fail "$abi/$name.so is missing"
  done
  for name in libavcodec libavfilter libavformat libavutil libswresample libswscale; do
    grep -qaE 'license: LGPL version 2\.1 or later' "$dir/$name.so" &&
      ! grep -qaE 'license: GPL|version 3 or later|nonfree' "$dir/$name.so" ||
      fail "$abi/$name.so: FFmpeg isn't under the LGPL 2.1"
  done
  # The same number as in BUILD-INFO.txt: these are the files it describes, all from one build.
  echo "$abi: $n files checked, sha256 of all: $(cat "$dir"/*.so | sha256sum | cut -d' ' -f1)"
done
exit $bad
