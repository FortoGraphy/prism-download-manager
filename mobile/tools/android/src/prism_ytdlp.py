"""Starts yt-dlp inside Prism's Android app. libytdlp.so (ytdlp.c) runs main().

* C modules are lib*.so files next to the program: Extensions finds them.
* The JavaScript for YouTube runs in the QuickJS next to the program, nothing else is tried. What
  it makes of YouTube's player is kept in the cache: the next video needs a second instead of ten.
* `--prism-wait` gets everything ready, then waits for the arguments: one line on the standard
  input, a JSON array. A video then opens without the seconds Python needs to start.
"""
import gc
import os
import sys

import _frozen_importlib as _bootstrap
import _frozen_importlib_external as _files

LIB = os.path.dirname(sys.executable)
# YouTube uses a few at a time, a new one every few days.
PLAYERS = 3


class Extensions:
    """`_ssl` is libpy-_ssl.so."""
    names = {f[6:-3] for f in os.listdir(LIB) if f.startswith('libpy-') and f.endswith('.so')}

    @classmethod
    def find_spec(cls, name, path=None, target=None):
        if name not in cls.names:
            return None
        file = f'{LIB}/libpy-{name}.so'
        return _files.spec_from_file_location(
            name, file, loader=_files.ExtensionFileLoader(name, file))


def folders(args):
    """Python and yt-dlp want a temporary and a home folder.

    Newer Androids name an app's temporary folder, older ones (10) none; yt-dlp's cache folder is
    as good. A home folder no app has.
    """
    env = os.environ
    if not env.get('TMPDIR'):
        for option, value in zip(args, args[1:]):
            if option == '--cache-dir':
                try:
                    os.makedirs(value, exist_ok=True)
                except OSError:
                    break  # yt-dlp says what is wrong with it.
                env['TMPDIR'] = value
    if env.get('HOME', '/') in ('', '/') and env.get('TMPDIR'):
        env['HOME'] = env['TMPDIR']
        env.setdefault('XDG_CACHE_HOME', os.path.join(env['HOME'], 'cache'))


def load():
    """Imports yt-dlp and fits it to the phone."""
    # Plugins would be code from outside of the app.
    os.environ['YTDLP_NO_PLUGINS'] = '1'
    import certifi
    import certifi.core

    # certifi would copy its file out of the ZIP for each run; yt-dlp only asks if it's there.
    certifi.where = certifi.core.where = lambda: f'{LIB}/libpyapp.so'

    import yt_dlp
    from yt_dlp.networking import _helper

    system_certificates = _helper.ssl_load_certs

    def ssl_load_certs(context, use_certifi=True):
        if use_certifi:
            context.load_verify_locations(
                cadata=certifi.__loader__.get_data('certifi/cacert.der'))
        else:
            system_certificates(context, use_certifi)

    _helper.ssl_load_certs = ssl_load_certs
    only_whole_files()
    # yt-dlp imports YouTube's part only for a video from there.
    sys.meta_path.insert(0, AfterImport)
    return yt_dlp


def only_whole_files():
    """A file ffmpeg makes gets its name once it is whole.

    yt-dlp takes a file that is there for finished. After a conversion that was stopped, or had no
    room left, the next try would save a song that ends in the middle, and say nothing.
    A full disk is named: yt-dlp only passes on ffmpeg's last words, "Conversion failed!".
    """
    from yt_dlp.postprocessor.ffmpeg import FFmpegPostProcessor, FFmpegPostProcessorError
    from yt_dlp.utils import prepend_extension

    run = FFmpegPostProcessor.real_run_ffmpeg

    def real_run_ffmpeg(self, inputs, outputs, **options):
        # None and "-" are no files.
        made = {path: prepend_extension(path, 'temp') for path, _ in outputs
                if path and os.path.splitext(path)[1]}
        try:
            said = run(self, inputs, [(made.get(p, p), opts) for p, opts in outputs], **options)
            for path, whole in made.items():
                os.replace(whole, path)
            return said
        except BaseException as e:
            full = isinstance(e, FFmpegPostProcessorError) and any(map(no_room, made.values()))
            for part in made.values():
                try:
                    os.remove(part)
                except OSError:
                    pass
            if full:
                raise FFmpegPostProcessorError('No space left on device') from e
            raise

    def no_room(part):
        try:
            disk = os.statvfs(os.path.dirname(part) or '.')
        except OSError:
            return False
        return disk.f_bavail * disk.f_frsize < 1 << 20

    FFmpegPostProcessor.real_run_ffmpeg = real_run_ffmpeg


def load_youtube():
    """Imports everything a YouTube video needs, for a start that waits."""
    import _strptime  # noqa: F401
    import yt_dlp.extractor.extractors
    import yt_dlp.extractor.youtube  # noqa: F401
    import yt_dlp_ejs.yt.solver  # noqa: F401


class AfterImport:
    """Calls keep_players() once YouTube's part of yt-dlp is imported."""
    NAME = 'yt_dlp.extractor.youtube'

    @classmethod
    def find_spec(cls, name, path=None, target=None):
        if name != cls.NAME:
            return None
        sys.meta_path.remove(cls)
        spec = _bootstrap._find_spec(name, path)
        run = spec.loader.exec_module

        class Loader:
            def create_module(self, spec):
                return None

            def exec_module(self, module):
                run(module)
                keep_players()

            def __getattr__(self, name, loader=spec.loader):
                return getattr(loader, name)

        spec.loader = Loader()
        return spec


def keep_players():
    """Switches on yt-dlp's own cache of YouTube's prepared players.

    It is off there only because nothing removes the old ones (4 MB each). The number the player is
    known by is kept too, so a player that was seen before isn't downloaded either.
    """
    import re
    import tempfile
    import time

    import yt_dlp_ejs
    from yt_dlp.extractor.youtube import YoutubeIE
    from yt_dlp.extractor.youtube.jsc._builtin.ejs import EJSBaseJCP

    # A new solver may want its players prepared in another way.
    name = 'challenge-solver'
    section = f'{name}-{yt_dlp_ejs.version}'
    EJSBaseJCP._CACHE_SECTION = section
    EJSBaseJCP._ENABLE_PREPROCESSED_PLAYER_CACHE = True
    solve = EJSBaseJCP._real_bulk_solve

    def _real_bulk_solve(self, requests):
        cache = self.ie.cache
        if not cache.enabled:
            yield from solve(self, requests)
            return
        files = {cache._get_cache_fn(section, f'player:{r.input.player_url}', 'json')
                 for r in requests}
        kept = [f for f in files if os.path.exists(f)]
        try:
            answers = list(solve(self, requests))
        except Exception:
            if not kept:
                raise
            answers = None
        if kept and (answers is None or any(a.error for a in answers)):
            # Perhaps only the kept player is bad: once more from the start.
            for file in kept:
                remove(file)
            answers = list(solve(self, requests))
        yield from answers
        sweep(cache._get_root_dir(), files)

    def sweep(root, used):
        # Scripts a killed run left behind (yt-dlp writes each to a file of 4 MB for QuickJS).
        try:
            for file in os.scandir(tempfile.gettempdir()):
                if (re.fullmatch(r'tmp[a-z0-9_]{8}\.js', file.name)
                        and file.stat().st_mtime < time.time() - 3600):
                    remove(file.path)
        except OSError:
            pass
        try:
            for folder in os.listdir(root):
                if folder.startswith(name) and folder != section:
                    for file in os.scandir(os.path.join(root, folder)):
                        remove(file.path)
                    os.rmdir(os.path.join(root, folder))
            for file in used:
                if os.path.exists(file):
                    os.utime(file)
            players = sorted(os.scandir(os.path.join(root, section)),
                             key=lambda f: f.stat().st_mtime, reverse=True)
            for file in players[PLAYERS:]:
                remove(file.path)
        except OSError:
            pass  # Another run is tidying up too.

    def remove(file):
        try:
            os.remove(file)
        except OSError:
            pass

    EJSBaseJCP._real_bulk_solve = _real_bulk_solve

    read, store = YoutubeIE._load_player_data_from_cache, YoutubeIE._store_player_data_to_cache

    def _load_player_data_from_cache(self, name, *args, use_disk_cache=False):
        return read(self, name, *args, use_disk_cache=use_disk_cache or name == 'sts')

    def _store_player_data_to_cache(self, data, name, *args, use_disk_cache=False):
        return store(self, data, name, *args, use_disk_cache=use_disk_cache or name == 'sts')

    YoutubeIE._load_player_data_from_cache = _load_player_data_from_cache
    YoutubeIE._store_player_data_to_cache = _store_player_data_to_cache


def tool(name):
    """A program next to this one (`libqjs.so`), or next to the link it was started by (`qjs`)."""
    for path in (f'{LIB}/{name}', f'{LIB}/lib{name}.so'):
        if os.path.exists(path):
            return path
    return None


def with_tools(args):
    """The arguments, with the tools of the app where they name none."""
    end = args.index('--') if '--' in args else len(args)

    def given(option):
        return any(a == option or a.startswith(option + '=') for a in args[:end])

    # Only the runtimes named here: yt-dlp would also look for a Deno.
    extra = ['--no-js-runtimes']
    if not given('--js-runtimes') and (qjs := tool('qjs')):
        extra += ['--js-runtimes', f'quickjs:{qjs}']
    if not given('--ffmpeg-location') and (ffmpeg := tool('ffmpeg')):
        extra += ['--ffmpeg-location', ffmpeg]
    return extra + args


def waited_arguments():
    """The first line of the standard input, or None when it closed without one."""
    line = b''
    while b'\n' not in line:
        part = os.read(0, 1 << 16)
        if not part:
            break
        line += part
    line = line.partition(b'\n')[0]
    # From here on like a normal start: nothing on the standard input.
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.close(null)
    if not line.strip():
        return None
    import json
    args = json.loads(line)
    if not isinstance(args, list) or not all(isinstance(a, str) for a in args):
        raise ValueError('the arguments must be a JSON array of strings')
    return args


def main():
    # Everything imported stays: looking for garbage in it only costs time.
    gc.disable()
    sys.meta_path.append(Extensions)
    yt_dlp = load()
    args = sys.argv[1:]
    if args == ['--prism-wait']:
        load_youtube()
        try:
            args = waited_arguments()
        except ValueError as e:
            sys.exit(f'--prism-wait: {e}')
        if args is None:
            sys.exit(0)
    folders(args)
    sys.argv[:] = ['yt-dlp', *with_tools(args)]
    gc.freeze()
    gc.enable()
    yt_dlp.main()
