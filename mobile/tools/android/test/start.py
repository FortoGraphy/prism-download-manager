"""A start that waits (`--prism-wait`) must do the same as a normal one. Run by test/python.sh."""
import json
import os
import signal
import subprocess
import sys
import time

YTDLP = os.path.join(os.path.dirname(sys.executable), 'libytdlp.so')
# Nothing answers there: the same error every time, without the internet.
DEAD = 'http://127.0.0.1:9/video.mp4'
RUNS = [
    ['--version'],
    ['--help'],
    ['--nonsense'],
    [],
    ['-J', '--no-warnings', '--retries', '0', '--', DEAD],
    ['--ignore-config', '--proxy', 'http://127.0.0.1:9', '-J', '--', 'https://example.com/ž'],
    ['--list-extractors'],
    ['--color', 'never', '--print', '%(title)s', '--load-info-json', '/nonexistent.json'],
]
bad = 0


def fail(*why):
    global bad
    bad += 1
    print('BAD', *why)


def wait():
    p = subprocess.Popen([YTDLP, '--prism-wait'], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, start_new_session=True)
    return p


for args in RUNS:
    a = subprocess.run([YTDLP, *args], stdin=subprocess.DEVNULL, capture_output=True)
    p = wait()
    out, err = p.communicate(json.dumps(args).encode() + b'\n')
    if (p.returncode, out, err) != (a.returncode, a.stdout, a.stderr):
        fail('different', args, (p.returncode, out[-300:], err[-300:]), a.returncode, a.stdout[-300:], a.stderr[-300:])
    else:
        print('same', args[:2], 'exit', a.returncode, len(out), len(err), 'bytes')

# Without a line it ends quietly.
p = wait()
out, err = p.communicate(b'')
if (p.returncode, out, err) != (0, b'', b''):
    fail('closed without a line', p.returncode, out, err)
# While it waits it says nothing, and it can be stopped.
p = wait()
time.sleep(4)
if p.poll() is not None:
    fail('did not wait')
os.set_blocking(p.stdout.fileno(), False)
os.set_blocking(p.stderr.fileno(), False)
if p.stdout.read() or p.stderr.read():
    fail('said something while waiting')
os.killpg(p.pid, signal.SIGKILL)
if p.wait() != -signal.SIGKILL:
    fail('not killed', p.returncode)
for line in (b'not json\n', b'{"a": 1}\n', b'[1]\n'):
    p = wait()
    out, err = p.communicate(line)
    if p.returncode != 1 or out or not err.startswith(b'--prism-wait: '):
        fail('wrong line', line, p.returncode, out, err)
print('BAD' if bad else 'all good')
sys.exit(bool(bad))
