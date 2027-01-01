"""Stopped at any moment, the way Prism does it (the whole process group is killed), the tools leave
no process behind and the next run works. Run by test/python.sh. Needs the internet; asks YouTube for
a page twice with a pause between, which takes a program that asks too often for a robot."""
import os
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time

LIB = os.path.dirname(sys.executable)
HOME, TMP = os.environ['HOME'], os.environ['TMPDIR']
FFMPEG = f'{LIB}/libffmpeg.so'
TOOLS = {'libytdlp.so', 'libqjs.so', 'libffmpeg.so', 'libffprobe.so'}
PAGE = 'https://www.youtube.com/watch?v=jNQXAC9IVRw'
YTDLP = [f'{LIB}/libytdlp.so', '--ignore-config', '--cache-dir', f'{HOME}/cache', '--no-playlist',
         '-P', f'{HOME}/out', '-o', '%(format_id)s.%(ext)s']
READ = [*YTDLP, '-J', '--', PAGE]
GET = [*YTDLP, '--load-info-json', f'{HOME}/page.json', '--print', 'after_move:filepath']
VIDEO = ['-f', '134+140', '--merge-output-format', 'mp4']
SOUND = ['-f', '140', '-x', '--audio-format', 'mp3']
H264 = ['-map', '0:v:0', '-c:v', 'h264_mediacodec', '-b:v', '1M', '-pix_fmt', 'nv12']
bad = 0


def fail(*why):
    global bad
    bad += 1
    print('BAD', *why)


def running(group=None):
    """The tools that run now (in this process group)."""
    found = []
    for pid in filter(str.isdigit, os.listdir('/proc')):
        try:
            name = os.path.basename(os.readlink(f'/proc/{pid}/exe'))
            with open(f'/proc/{pid}/stat') as f:
                state, _, pgid = f.read().rsplit(')', 1)[1].split()[:3]
        except OSError:
            continue
        if name in TOOLS and state != 'Z' and group in (None, int(pgid)):
            found.append(name)
    return found


def stop(what, args, tool, after, limit=60):
    """Kills `args` once `tool` has run for `after` seconds."""
    err = tempfile.TemporaryFile()
    p = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=err,
                         start_new_session=True)
    end, since = time.time() + limit, None
    while p.poll() is None and time.time() < end:
        if tool in running(p.pid):
            since = since or time.time()
            if time.time() - since >= after:
                break
        else:
            since = None
        time.sleep(.02)
    before = running(p.pid)
    if tool not in before:
        err.seek(0)
        fail(what, 'was never there to stop:', before, p.poll(), err.read()[-300:])
        if p.poll() is not None:
            return
    os.killpg(p.pid, signal.SIGKILL)
    p.wait()
    time.sleep(.3)
    if running():
        fail(what, 'left', running())
    else:
        print('ok ', what, '-', *before, 'stopped')


def run(what, args, wanted):
    r = subprocess.run(args, stdin=subprocess.DEVNULL, capture_output=True, text=True)
    if r.returncode or wanted not in r.stdout:
        fail(what, r.returncode, r.stdout[-300:], r.stderr[-300:])
    else:
        print('ok ', what, '-', r.stdout.strip()[-70:])
    return r.stdout


def nothing_half(name):
    """yt-dlp takes a file that is there for finished: a cut one would be saved without an error."""
    if os.path.exists(f'{HOME}/out/{name}'):
        fail('a half made', name, 'looks finished')


def whole(name):
    made = subprocess.run([f'{LIB}/libffprobe.so', '-v', 'error', '-show_entries', 'packet=pts_time', '-of',
                           'csv=p=0', f'{HOME}/out/{name}'], capture_output=True, text=True).stdout.split()
    if not made or float(made[-1].strip(',')) < 18.9:
        fail(name, 'ends at', made[-1:])


for folder in ('cache', 'out'):
    shutil.rmtree(f'{HOME}/{folder}', ignore_errors=True)
stop('starting', READ, 'libytdlp.so', .2)
stop('reading a page', [*YTDLP, '-J', '--', 'https://archive.org/details/BigBuckBunny_124'], 'libytdlp.so', 1)
stop('the script of a new player', READ, 'libqjs.so', .2)  # it needs less than a second

# A killed run leaves the script it gave to QuickJS; a later one throws it away after an hour.
scripts = [f for f in os.listdir(TMP) if f.endswith('.js')]
for file in scripts:
    os.utime(f'{TMP}/{file}', (0, 0))
time.sleep(45)
page = run('the page', READ, 'zoo')
left = [f for f in os.listdir(TMP) if f in scripts]
print('ok ', len(scripts), 'old scripts removed') if scripts and not left else fail('old scripts', scripts, left)
with open(f'{HOME}/page.json', 'w') as f:
    f.write(page)

stop('a download', [*GET, *VIDEO, '--limit-rate', '20K'], 'libytdlp.so', 6)
run('the same download goes on', [*GET, *VIDEO], '134+140.mp4')
# At half speed, or it is over before anything can stop it.
stop('ffmpeg inside of yt-dlp', [*GET, *SOUND, '--postprocessor-args',
                                 'ExtractAudio+ffmpeg_i:-readrate 0.5'], 'libffmpeg.so', 1)
nothing_half('140.mp3')
run('the same sound once more', [*GET, *SOUND], '140.mp3')
whole('140.mp3')
wav = shlex.join([*GET, *SOUND[:-1], 'wav'])
r = subprocess.run(['sh', '-c', f'ulimit -f 1024; exec {wav}'], stdin=subprocess.DEVNULL, capture_output=True)
print('ok ', 'no room for the sound - exit', r.returncode) if r.returncode else fail('no room, but no error')
nothing_half('140.wav')
run('with room again', shlex.split(wav), '140.wav')
whole('140.wav')
video, made = f'{HOME}/out/134+140.mp4', f'{HOME}/out/made.mp4'
ffmpeg = [FFMPEG, '-nostdin', '-y', '-v', 'error']
stop("the phone's encoder", [*ffmpeg, '-stream_loop', '100', '-i', video, *H264, made], 'libffmpeg.so', 1.5)
run("the phone's encoder is free again", [*ffmpeg, '-i', video, *H264, made], '')
counts = [subprocess.run([f'{LIB}/libffprobe.so', '-v', 'error', '-select_streams', 'v:0', '-count_packets',
                          '-show_entries', 'stream=nb_read_packets', '-of', 'csv=p=0', f],
                         capture_output=True, text=True).stdout.strip() for f in (video, made)]
print(*counts, 'pictures before and after') if counts[0] == counts[1] != '' else fail('pictures', counts)
print('BAD' if bad else 'all good')
sys.exit(bool(bad))
