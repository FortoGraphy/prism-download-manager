# Everything Prism asks of the tools, inside an app and with real pages: LIMIT=900 test/run.sh
# test/tools.sh. Says "all good" at the end, or BAD and what. Needs the internet. Asks YouTube for two
# pages only, one at the start and one at the end: a test that asks more often is taken for a robot,
# and then everybody in the house has to wait.
cd "$(dirname "$0")"; F=$PWD
echo "Android $(getprop ro.build.version.release), $(uname -m), $(id | sed 's/.*context=//')"
mkdir -p bin cache out
# Through links with the usual names, by their full paths, as Prism calls them. (An emulator can't
# find a phone's programs, ABI=arm64-v8a, in any other way.)
for p in ffmpeg:ffmpeg ffprobe:ffprobe yt-dlp:ytdlp qjs:qjs; do
  ln -sf "$LIB/lib${p#*:}.so" "bin/${p%%:*}"; alias "${p%%:*}=$F/bin/${p%%:*}"
done
export PYTHONUTF8=1 PYTHONIOENCODING=utf-8

now() { date +%s%N | cut -c1-13; }
ok() { echo "ok  $*"; }
# In a file: behind a `|` a variable would be set in another shell and lost.
bad() { echo "BAD $*" | tee -a bad.txt; }
# is WHAT WANTED: the standard input has to have the words WANTED, in this order.
is() { local got; got=$(cat); case $got in *$2*) ok "$1: $(echo "$got" | tail -1 | cut -c1-150)" ;; *) bad "$1: $(echo "$got" | tail -5)" ;; esac; }
streams() { ffprobe -v error -show_entries stream=codec_name -of csv=p=0 "$1" 2>&1 | tr -d ',\r' | tr '\n' ' '; }
frames() { ffprobe -v error -select_streams v:0 -count_packets -show_entries stream=nb_read_packets -of csv=p=0 "$1" 2>&1 | tr -d ',\r'; }

PAGE=https://www.youtube.com/watch?v=jNQXAC9IVRw
G="--ignore-config --ffmpeg-location $F/bin --js-runtimes quickjs:$F/bin/qjs --cache-dir $F/cache"
# read PAGE [yt-dlp's options]: into page.json
read_page() { local url=$1 a; shift; a=$(now); yt-dlp $G -J --no-warnings --flat-playlist "$@" -- "$url" >page.json 2>page.err; echo "exit $? in $(($(now) - a)) ms, $(wc -c <page.json) B $(cat page.err)"; }
# get NAME OPTIONS…: a download of the page that was read; prints what is in the file
get() {
  local name=$1; shift
  yt-dlp $G --load-info-json zoo.json -N 8 --newline --no-mtime --windows-filenames --no-playlist --downloader native \
    --print after_move:"FILE|%(filepath)s" -P "$F/out" -o "$name.%(ext)s" "$@" >get.txt 2>&1 || { tail -4 get.txt; return; }
  streams "$(sed -n 's/^FILE|//p' get.txt)"
}

yt-dlp --version | is 'yt-dlp starts' 20
ffmpeg -version | head -1 | is 'ffmpeg starts' 'ffmpeg version'
# (Android 10 gives an app no temporary folder, and without one its shell can't do <<.)
echo "import('qjs:os').then(() => console.log('BAD'), () => console.log('no os'))
  .then(() => import('qjs:std')).then(() => console.log('BAD'), () => console.log('no std'))
  .then(() => import('./file.js')).then(() => console.log('BAD'), () => console.log('no file'))
  .then(() => console.log(typeof std, typeof os, [1, 2].map(x => x * 2).join()))" >web.js
echo "console.log('BAD')" >file.js
qjs --script web.js | tr '\n' ' ' | is 'a web script can only compute' 'no os no std no file undefined undefined 2,4'

read_page $PAGE --no-playlist | is 'YouTube, a new player' 'exit 0'
cp page.json zoo.json
yt-dlp --prism-wait </dev/null; echo "exit $?" | is 'a waiting start that is not needed' 'exit 0'
read_page https://archive.org/details/BigBuckBunny_124 | is 'another site' 'exit 0'
read_page https://archive.org/details/Election_Ads --yes-playlist | is 'a playlist' 'exit 0'
grep -o '"_type": "[a-z]*"' page.json | head -1 | is 'which is one' playlist
read_page https://archive.org/details/prism-test-nothing-is-here | is "a page that isn't there" 'exit 1*ERROR: '

E='--embed-metadata --embed-chapters --embed-thumbnail --convert-thumbnails jpg'
get mp4 -f '134+140/bv*[height<=360]+ba/b' --merge-output-format mp4 --remux-video mp4 --sub-langs en,de --write-subs --embed-subs $E |
  is 'MP4 with subtitles and a cover' 'h264 aac mov_text mov_text mjpeg'
get mkv -f '243+251/bv*+ba' --merge-output-format mkv --remux-video mkv --embed-metadata | is 'MKV' 'opus'
get mp3 -f 251/ba/b -x --audio-format mp3 --audio-quality 192K $E | is 'MP3 with a cover' 'mp3 mjpeg'
for x in m4a:aac opus:opus flac:flac wav:pcm_s16le; do
  get "${x%:*}" -f 140/ba/b -x --audio-format "${x%:*}" --audio-quality 0 --embed-metadata | is "${x%:*}" "${x#*:}"
done

# The phone's encoder may refuse an attempt (Prism has four), but never lose pictures.
want=$(ffprobe -v error -select_streams v:0 -count_packets -read_intervals %+4 -show_entries stream=nb_read_packets -of csv=p=0 out/mkv.mkv | tr -d ',\r'); works=
for x in '-profile:v high' '' '-bitrate_mode:v cbr' '-codec_name:v c2.android.avc.encoder' '-codec_name:v OMX.google.h264.encoder'; do
  if ffmpeg -nostdin -y -v error -i out/mkv.mkv -t 4 -map 0:v:0 -c:v h264_mediacodec $x -b:v 800k -g:v 120 -fpsmax:v 60 -pix_fmt:v nv12 -movflags +faststart h.mp4 2>err.txt; then
    n=$(frames h.mp4); works=1; [ "$n" = "$want" ] && ok "H.264 [$x]: $n of $want pictures" || bad "H.264 [$x]: $n of $want pictures"
  else echo "    H.264 [$x]: refused, exit $?"; fi
done
[ "$works" ] || bad "H.264: no encoder works"
for x in mjpeg h264_mediacodec; do ffmpeg -nostdin -y -v error -ss 3.3 -i out/mkv.mkv -t 5 -map 0:v:0 -c:v $x -strict unofficial -b:v 800k $([ $x = mjpeg ] || echo '-pix_fmt nv12') $x.mp4; done
want=$(frames mjpeg.mp4) n=$(frames h264_mediacodec.mp4)
[ "$n" -gt 0 ] && [ "$n" = "$want" ] && ok "an exact cut: $n pictures" || bad "an exact cut: $n of $want pictures"

mkfifo line; { yt-dlp --prism-wait <line >page.json 2>page.err; echo "exit $? $(now)" >wait.txt; } & exec 5>line; sleep 4; a=$(now)
echo "[\"$(echo "$G" | sed 's/ /","/g')\",\"-J\",\"--no-warnings\",\"--no-playlist\",\"--\",\"$PAGE\"]" >&5; exec 5>&-; wait
read -r _ code end <wait.txt; echo "exit $code in $((end - a)) ms, $(wc -c <page.json) B $(cat page.err)" | is 'YouTube, a known player and a waiting start' 'exit 0'

{ if [ "$TMPDIR" ]; then ls -A "$TMPDIR"; else ls cache | grep '^tmp'; fi; } | grep . && bad 'left in the temporary folder'
ls "$LIB" | grep -v '^lib.*\.so$' && bad 'written next to the libraries'
for p in /proc/[0-9]*; do readlink $p/exe; done 2>/dev/null | grep "^$LIB/" && bad 'still running'
[ -e bad.txt ] && { echo BAD; exit 1; }
echo 'all good'
