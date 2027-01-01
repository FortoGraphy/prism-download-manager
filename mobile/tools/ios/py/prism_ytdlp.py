"""yt-dlp inside Prism's iPhone app.

python_host.c calls set_up() once, load() before the first run, main() for every run on a thread
of its own, stop() after a run was cancelled and tidy() after each run.

Runs go side by side in one Python. Each has its own context (contextvars), which the threads it
starts inherit; what the program prints, its waits, its connections and the ffmpeg it starts are
found through it. A cancelled run ends at one of these places with KeyboardInterrupt. Nothing is
thrown into a running thread from outside: that could leave a lock of another run closed.
"""
import contextlib
import contextvars
import errno
import gc
import io
import mmap
import os
import socket
import subprocess
import sys
import threading
import time
import traceback
import weakref

import _prism

_current = contextvars.ContextVar('prism_run')
_runs = set()
_loaded = threading.Event()
_failure = None
_folder = _cache = None

CANCELLED = 255
# How many of YouTube's players stay prepared in the cache; each has some megabytes.
PLAYERS_KEPT = 3
# iOS ends an app that takes too much memory. A page of a site is this big at most, also one that
# was sent packed, and a bigger piece of a video isn't read into memory as a whole.
PAGE_LIMIT = 32 << 20
BIG_PIECE = 32 << 20
SECRET_LIMIT = 256 << 20  # for a piece that has to be decrypted, which only works in memory


class Run:
    def __init__(self, handle):
        self.handle = handle
        self.wake = threading.Event()
        self.sockets = weakref.WeakSet()

    @property
    def stopped(self):
        return _prism.stopped(self.handle)

    def check(self):
        if _prism.stopped(self.handle):
            raise KeyboardInterrupt


# --- What a program has once per process and a run needs for itself ------------------------------

class _Bytes:
    """The binary side of sys.stdout or sys.stderr."""
    mode = 'wb'
    closed = False

    def __init__(self, stream):
        self._stream = stream

    def write(self, data):
        run = _current.get(None)
        if run is not None:
            run.check()
            _prism.write(run.handle, self._stream, data)
        return len(data)

    def writable(self):
        return True

    def isatty(self):
        return False

    def flush(self):
        pass

    close = flush


class _Text(io.TextIOBase):
    encoding = 'utf-8'
    errors = 'replace'

    def __init__(self, stream):
        self.buffer = _Bytes(stream)

    def write(self, text):
        self.buffer.write(text.encode('utf-8', 'replace'))
        return len(text)

    def writable(self):
        return True


_sleep = time.sleep


def sleep(seconds):
    run = _current.get(None)
    if run is None:
        _sleep(seconds)
    elif run.wake.wait(seconds) or run.stopped:
        raise KeyboardInterrupt


class Socket(socket.socket):
    """Knows its run, so that a cancelled run doesn't wait for a slow server."""
    __slots__ = ()

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        run = _current.get(None)
        if run is not None:
            run.sockets.add(self)
            if run.stopped:
                self.close()
                raise KeyboardInterrupt


class Popen:
    """subprocess.Popen for the two programs that are part of the app: they run inside of it."""

    def __init__(self, args, bufsize=-1, executable=None, stdin=None, stdout=None, stderr=None,
                 *_, shell=False, text=None, encoding=None, errors=None, universal_newlines=None,
                 **__):
        self.args = args
        self.pid = 0
        self.returncode = None
        words = [args] if isinstance(args, (str, bytes, os.PathLike)) else list(args)
        words = [os.fsdecode(w) for w in words]
        program = os.path.basename(executable or words[0]) if words else ''
        if shell or program not in ('ffmpeg', 'ffprobe'):
            raise FileNotFoundError(
                errno.ENOENT, 'An app cannot start other programs', program)
        self._run = _current.get()
        self._run.check()
        self._text = (encoding or 'utf-8', errors or 'strict') if (
            text or encoding or errors or universal_newlines) else None
        self._wants = {1: stdout, 2: stderr}
        self._stop = bytearray(4)
        self._done = threading.Event()
        self._out = self._err = b''
        self.stdin = None
        if stdin == subprocess.PIPE:
            # Nobody reads it: ffmpeg in an app has no standard input.
            self.stdin = io.StringIO() if self._text else io.BytesIO()
        threading.Thread(target=self._work, args=(program, words[1:]), daemon=True).start()

    def _work(self, program, arguments):
        keep = sum(stream for stream, wants in self._wants.items() if wants is not None)
        code = 1
        try:
            code, self._out, self._err = _prism.tool(
                self._run.handle, program, arguments, keep, self._stop)
        finally:
            if self._wants[2] == subprocess.STDOUT:
                self._out, self._err = self._out + self._err, b''
            self._code = code
            self._done.set()

    def _result(self, stream, data):
        if self._wants[stream] != subprocess.PIPE:
            return None
        if not self._text:
            return data
        return data.decode(*self._text).replace('\r\n', '\n').replace('\r', '\n')

    def _file(self, stream):
        if self._wants[stream] != subprocess.PIPE:
            return None
        self.wait()
        data = self._result(stream, self._out if stream == 1 else self._err)
        return io.StringIO(data) if self._text else io.BytesIO(data)

    @property
    def stdout(self):
        return self._file(1)

    @property
    def stderr(self):
        return self._file(2)

    def poll(self):
        if self._done.is_set():
            self.returncode = self._code
        return self.returncode

    def wait(self, timeout=None):
        if not self._done.wait(timeout):
            raise subprocess.TimeoutExpired(self.args, timeout)
        self._run.check()
        return self.poll()

    def communicate(self, input=None, timeout=None):
        self.wait(timeout)
        return self._result(1, self._out), self._result(2, self._err)

    def kill(self):
        self._stop[0] = 1

    terminate = kill

    def send_signal(self, _):
        self.kill()

    def __enter__(self):
        return self

    def __exit__(self, kind, *_):
        if kind is not None:
            self.kill()
        self._done.wait()
        self.poll()


def _not_in_app(name):
    def refuse(*_, **__):
        raise OSError(errno.ENOTSUP, f'{name}() is not possible in an app')
    return refuse


def _system():
    """Tells the module platform what it runs on. It would ask UIKit, through the Objective-C
    runtime and from a thread that isn't the main one, and when that fails yt-dlp can't even be
    imported."""
    import platform

    about = platform.IOSVersionInfo(
        'iOS', _prism.version() or os.uname().release, os.uname().machine,
        sys.implementation._multiarch.endswith('simulator'))
    platform.ios_ver = lambda *_, **__: about


def set_up(folder, cache):
    """Fits Python to a program that is only a part of an app. Before anything else is imported."""
    global _folder, _cache
    _folder, _cache = folder, cache
    sys.stdout, sys.stderr = _Text(1), _Text(2)
    sys.__stdout__, sys.__stderr__ = sys.stdout, sys.stderr
    sys.stdin = sys.__stdin__ = io.TextIOWrapper(io.BytesIO(), encoding='utf-8')
    sys.argv = ['yt-dlp']
    threading.stack_size(4 << 20)

    time.sleep = sleep
    socket.socket = Socket
    subprocess.Popen = Popen
    # These would end the app, or change it for everybody in it.
    for name in ('_exit', 'abort', 'kill', 'killpg', 'fork', 'forkpty', 'system', 'popen',
                 'posix_spawn', 'posix_spawnp', 'execv', 'execve', 'execvp', 'execvpe', 'execl',
                 'execle', 'execlp', 'execlpe', 'chdir', 'fchdir', 'chroot'):
        if hasattr(os, name):
            setattr(os, name, _not_in_app(f'os.{name}'))
    os.umask = lambda mask: 0o022
    # os.environ is Python's own from now on. Changing the app's while another thread of it reads
    # there can end the app.
    os.putenv = os.unsetenv = lambda *_: None

    # Plugins would be code from outside of the app.
    os.environ['YTDLP_NO_PLUGINS'] = '1'
    os.environ.setdefault('HOME', cache)
    os.environ['XDG_CACHE_HOME'] = os.environ['XDG_CONFIG_HOME'] = cache
    if sys.platform == 'ios':
        _system()


# --- yt-dlp and its packages -----------------------------------------------------------------------

def _cryptodome():
    """pycryptodomex, with its C code from the app's own library instead of files."""
    import ctypes
    import re

    class Function(ctypes._CFuncPtr):
        _flags_ = ctypes._FUNCFLAG_CDECL
        _restype_ = ctypes.c_int

    class PythonFunction(ctypes._CFuncPtr):
        _flags_ = ctypes._FUNCFLAG_CDECL | ctypes._FUNCFLAG_PYTHONAPI
        _restype_ = ctypes.c_int

    class Library:
        kind = Function

        def __getattr__(self, name):
            address = _prism.symbol(name)
            if not address:
                raise AttributeError(name)
            function = self.kind(address)
            setattr(self, name, function)
            return function

    class Python(Library):
        kind = PythonFunction

    ctypes.pythonapi = Python()

    import Cryptodome.Util._raw_api as raw

    def load(name, declarations):
        first = re.search(r'(\w+)\s*\(', declarations)
        if not first or not _prism.symbol(first[1]):
            raise OSError(f'Cannot load native module {name!r}')
        return Library()

    raw.load_pycryptodome_raw_lib = load


_solver = threading.Lock()
_solving = None


@contextlib.contextmanager
def _alone(run):
    """One run at a time takes YouTube's player apart: that needs some 240 MB for a moment, and the
    next run finds what the first one prepared."""
    global _solving
    while not (mine := _solver.acquire(timeout=0.1)):
        run.check()
        if (other := _solving) and other.stopped:
            break  # it may never come back, see prism_abort() in runs.c
    if mine:
        _solving = run
    try:
        yield
    finally:
        if mine:
            _solving = None
            _solver.release()


def _javascript():
    """Solves YouTube's challenges with yt-dlp's own scripts in the app's JavaScript engine."""
    from yt_dlp.extractor.youtube.jsc._builtin.ejs import EJSBaseJCP
    from yt_dlp.extractor.youtube.jsc.provider import (
        JsChallengeProviderError,
        register_preference,
        register_provider,
    )
    from yt_dlp.extractor.youtube.pot._provider import BuiltinIEContentProvider

    @register_provider
    class PrismJCP(EJSBaseJCP, BuiltinIEContentProvider):
        PROVIDER_NAME = 'prism'
        JS_RUNTIME_NAME = 'prism'
        # A phone needs seconds to take a player apart, and most videos use the same one.
        # tidy() keeps the cache small, which is why yt-dlp itself leaves this off.
        _ENABLE_PREPROCESSED_PLAYER_CACHE = True

        def is_available(self, /):
            return self._available

        def _real_bulk_solve(self, /, requests):
            with _alone(_current.get()):
                yield from super()._real_bulk_solve(requests)

        def _run_js_runtime(self, stdin, /):
            run = _current.get()
            try:
                return _prism.js(run.handle, stdin)
            except _prism.ScriptError as e:
                run.check()
                raise JsChallengeProviderError(f'Error in the script: {e}') from None

    @register_preference(PrismJCP)
    def preference(provider, requests):
        return 1000


def _no_network_for_ffmpeg():
    """The app's ffmpeg only has files. yt-dlp would give it addresses for parts of videos, live
    streams and a few old protocols; Prism asks for whole videos and cuts them itself."""
    from yt_dlp.downloader import hls
    from yt_dlp.downloader.external import FFmpegFD

    def refuse(self, tmpfilename, info_dict):
        self.report_error('This can only be downloaded by ffmpeg, and an app has ffmpeg without a network')
        return 1

    FFmpegFD._call_downloader = refuse
    # So that yt-dlp decrypts pieces by itself also when _cryptodome() failed.
    hls.FFmpegFD = type('FFmpegFD', (FFmpegFD,), {'available': classmethod(lambda cls, path=None: False)})


def _little_memory():
    """Keeps an endless page, or a video in one huge piece, from using up the app's memory."""
    import requests
    import urllib3
    from yt_dlp.downloader.fragment import FragmentFD
    from yt_dlp.networking._requests import RequestsResponseAdapter
    from yt_dlp.networking.exceptions import TransportError
    from yt_dlp.utils import DownloadError

    read = RequestsResponseAdapter._real_read
    read_piece = FragmentFD._read_fragment
    decrypter = FragmentFD.decrypter

    def limited_read(self, amt=None):
        if amt is not None:
            return read(self, amt)
        parts, size = [], 0
        while part := read(self, 1 << 20):
            size += len(part)
            if size > PAGE_LIMIT:
                self.close()
                raise TransportError('The page is too big')
            parts.append(part)
        return b''.join(parts)

    def redirect_text(self):
        # requests reads what comes with a redirect only to use the connection again. Nobody else
        # asks for this. What is left when requests closes the answer ends the connection.
        if self._content is False:
            try:
                self._content = self.raw.read(1 << 16, decode_content=True)
            except urllib3.exceptions.HTTPError:
                self._content = b''
        return self._content

    def mapped_piece(self, ctx):
        name = ctx.get('fragment_filename_sanitized')
        try:
            if name and os.path.getsize(name) > BIG_PIECE:
                with open(name, 'rb') as f:
                    return memoryview(mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ))
        except FileNotFoundError:
            pass
        return read_piece(self, ctx)

    def limited_decrypter(self, info_dict):
        decrypt = decrypter(self, info_dict)

        def decrypt_piece(fragment, content):
            secret = (fragment.get('decrypt_info') or {}).get('METHOD') == 'AES-128'
            if content and secret and len(content) > SECRET_LIMIT:
                problem = 'A piece of the video is too big to be decrypted in an app'
                self.report_error(problem)
                raise DownloadError(problem)
            return decrypt(fragment, content)
        return decrypt_piece

    RequestsResponseAdapter._real_read = limited_read
    requests.models.Response.content = property(redirect_text)
    FragmentFD._read_fragment = mapped_piece
    FragmentFD.decrypter = limited_decrypter


def load():
    """Imports yt-dlp with all it needs for YouTube. Only the first call does something."""
    global _failure
    if _loaded.is_set():
        return
    # Everything imported stays: looking for garbage in it only costs time.
    gc.disable()
    try:
        import certifi
        import certifi.core
        certifi.where = certifi.core.where = lambda: os.path.join(_folder, 'cacert.pem')
        try:
            _cryptodome()
        except Exception:
            # Only encrypted streams need it, and for those yt-dlp has code of its own, which is very
            # slow. yt-dlp -v then doesn't list it, which is how the tests notice.
            sys.modules['Cryptodome'] = None

        import yt_dlp
        yt_dlp.setproctitle = lambda title: None
        _javascript()
        _no_network_for_ffmpeg()
        _little_memory()
        # yt-dlp itself imports these only with its first address, and the first video would wait a
        # second longer. All before any run starts: two threads that import modules of one package
        # at once can get half of one.
        import _strptime  # noqa: F401

        import yt_dlp.extractor.extractors
        import yt_dlp.extractor.generic
        import yt_dlp.extractor.youtube  # noqa: F401
    except BaseException:
        _failure = traceback.format_exc()
    finally:
        gc.collect()
        gc.freeze()
        gc.enable()
        _loaded.set()


def _arguments(args):
    """The arguments with what the app decides: its own ffmpeg, cache and JavaScript."""
    end = args.index('--') if '--' in args else len(args)
    own, rest = args[:end], args[end:]
    kept = []
    words = iter(own)
    for word in words:
        if word == '--ffmpeg-location':
            next(words, None)
        elif not word.startswith('--ffmpeg-location='):
            kept.append(word)
    first = ['--no-js-runtimes']
    if '--no-cache-dir' not in kept:
        first += ['--cache-dir', os.path.join(_cache, 'yt-dlp')]
    return first + kept + rest


def _main(handle, args):
    run = Run(handle)
    _current.set(run)
    _runs.add(run)
    try:
        while not _loaded.wait(0.05):
            run.check()
        run.check()
        if _failure:
            sys.stderr.write(f'ERROR: yt-dlp could not start\n{_failure}')
            return 1
        import yt_dlp
        try:
            yt_dlp.main(_arguments(args))
        except SystemExit as e:
            if e.code is None or isinstance(e.code, int):
                return e.code or 0
            sys.stderr.write(f'{e.code}\n')
            return 1
        return 0
    except BaseException:
        if run.stopped:
            return CANCELLED
        sys.stderr.write(traceback.format_exc())
        return 1
    finally:
        _runs.discard(run)
        run.sockets.clear()


def main(handle, args):
    return contextvars.Context().run(_main, handle, args)


def stop(_=None):
    """Wakes the runs that were cancelled: ends their waits and connections."""
    for run in list(_runs):
        if run.stopped:
            run.wake.set()
            for sock in list(run.sockets):
                try:
                    # Of the plain socket: SSLSocket would first change what its reader uses.
                    socket.SocketType.shutdown(sock, socket.SHUT_RDWR)
                except OSError:
                    pass


def tidy():
    """After a run: frees its memory, and keeps only the newest prepared players."""
    gc.collect()
    folder = os.path.join(_cache, 'yt-dlp', 'challenge-solver')
    try:
        players = sorted(
            (e for e in os.scandir(folder) if e.is_file() and e.name.startswith('player')),
            key=lambda e: e.stat().st_mtime, reverse=True)
        for old in players[PLAYERS_KEPT:]:
            os.unlink(old.path)
    except OSError:
        pass
