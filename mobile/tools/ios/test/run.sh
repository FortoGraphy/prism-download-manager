#!/usr/bin/env bash
# Tries the tools of the iPhone app on this computer: the same code, built as a program with
#   TARGETS=linux build.sh codecs ffmpeg python crypto tools resources
#
#   run.sh            ffmpeg, then yt-dlp with a web site of its own; no network
#   run.sh internet   real sites: YouTube, a playlist, others
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
W=${PRISM_IOS_WORK:-/root/ios-tools}
toolbox=${TOOLBOX:-$W/build/linux/toolbox}
t=$(mktemp -d); trap 'exec 3>&-; rm -rf "$t"' EXIT
# glibc keeps a heap for every thread there ever was at once; with few of them the resident memory
# says something about this code and not about the order the threads ran in.
export MALLOC_ARENA_MAX=2
failed=0
export PRISM_RESOURCES=$W/resources PRISM_CACHE=$t/cache
mkdir "$t/files" "$t/cache"

if [ "${1:-}" != internet ]; then
  "$toolbox" suite ffmpeg "$t/files" || failed=1
  "$toolbox" ffmpeg -v error -i "$t/files/tone.m4a" -t 6 -c copy "$t/files/part.ts"
  . "$here/site.sh"
  PYTHON=$W/host-python/python site "$t" "$t/files"
  "$toolbox" suite yt-dlp "$t/files" || failed=1
  exit $failed
fi

# ---- real sites ----
run() { # what options-for-toolbox... : its output goes to $t/out and $t/err
  local what=$1 start=$EPOCHREALTIME code=0; shift
  "$toolbox" "$@" > "$t/out" 2> "$t/err" || code=$?
  printf '%s  %s (%.1f s)\n' "$([ $code = 0 ] && echo 'ok  ' || echo FAIL)" "$what" \
    "$(awk "BEGIN { print $EPOCHREALTIME - $start }")"
  [ $code = 0 ] || { failed=1; tail -5 "$t/err"; }
}
holds() { # what text file
  if grep -q -- "$2" "$3"; then echo "ok    $1"; else echo "FAIL  $1"; failed=1; tail -8 "$3" | cut -c1-300; fi
}
yt=(yt-dlp --ignore-config --ffmpeg-location prism-in-app)
video='https://www.youtube.com/watch?v=aqz-KE-bpKQ' # Big Buck Bunny, Creative Commons

run "YouTube, the first time" "${yt[@]}" -v -J --no-playlist -- "$video"
holds "with formats that need the JavaScript challenge" '"format_id": "137"\|"format_id": "299"' "$t/out"
holds "solved by the app's own engine" 'Solving JS challenges using prism' "$t/err"
! grep -i 'warning.*javascript\|challenge solving failed' "$t/err" || failed=1
run "YouTube, with the player in the cache" "${yt[@]}" -J --no-playlist -- "$video"
run "YouTube playlist" "${yt[@]}" -J --flat-playlist --yes-playlist -- 'https://www.youtube.com/playlist?list=PL6B3937A5D230E335'
holds "with its videos" '"_type": "playlist"' "$t/out"
run "download and merge of two streams" "${yt[@]}" -f '160+139' --merge-output-format mp4 --embed-metadata \
  --write-subs --sub-langs en --embed-thumbnail --convert-thumbnails jpg --newline -N 4 -o "$t/files/%(id)s.%(ext)s" -- "$video"
run "the file is right" ffprobe -v error -show_entries stream=codec_name,duration -of csv "$t/files/aqz-KE-bpKQ.mp4"
sed 's/^/        /' "$t/out"
run "another site: media.ccc.de" "${yt[@]}" -J -- 'https://media.ccc.de/v/30C3_-_5443_-_en_-_saal_g_-_201312281830_-_introduction_to_processor_design_-_byterazor'
run "another site: archive.org" "${yt[@]}" -J -- 'https://archive.org/details/BigBuckBunny_124'
# With nothing prepared: each of them would need the memory for the player, some 240 MB.
rm -rf "$PRISM_CACHE/yt-dlp"
run "three videos at once" --quiet --stats --parallel 3 "${yt[@]}" -J --no-playlist -- "$video"
sed 's/^/        /' "$t/out"
awk '/^at most/ && $3 < 450 { good = 1 } END { exit !good }' "$t/out" || { echo "FAIL  the memory it takes"; failed=1; }
"$toolbox" --quiet --cancel 1500 "${yt[@]}" -J --no-playlist -- "$video" > "$t/out" 2>&1 || true
holds "a cancel in the middle of it" '^code 255' "$t/out"
sed 's/^/        /' "$t/out"
exit $failed
