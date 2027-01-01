"""pack.py std|app OUT FOLDER… [--own FILE…]: makes the ZIP of compiled modules that libpystd.so
(the standard library and Prism's own files) or libpyapp.so (yt-dlp and its packages) carries.

Runs with the same Python version as the phone's (the format of .pyc files); the same files give
the same ZIP.
"""
import ast
import importlib._bootstrap_external as ext
import os
import ssl
import sys
import zipfile

# Not for a phone, or without the C module they need.
STD_DROP = {
    '__hello__', '__phello__', '_aix_support', '_apple_support', '_ios_support', '_osx_support',
    '_pyio', '_pyrepl', 'antigravity', 'asyncio/__main__', 'bdb', 'cProfile', 'cmd', 'code',
    'compileall', 'concurrent/futures/process', 'curses', 'dbm', 'doctest', 'ensurepip', 'idlelib',
    'imaplib', 'lib-dynload', 'mailbox', 'modulefinder', 'multiprocessing', 'nturl2path', 'pdb',
    'pickletools', 'poplib', 'profile', 'profiling', 'pstats', 'pyclbr', 'pydoc', 'pydoc_data',
    'readline', 'rlcompleter', 'sched', 'site-packages', 'smtplib', 'sqlite3', 'symtable',
    'tabnanny', 'test', 'this', 'timeit', 'tkinter', 'tomllib', 'trace', 'tracemalloc', 'turtle',
    'turtledemo', 'unittest', 'venv', 'webbrowser', 'wsgiref', 'xmlrpc', 'zipapp',
}
APP_DROP = {'yt_dlp/__pyinstaller', 'yt_dlp/__main__', 'certifi/tests', 'Cryptodome/SelfTest'}
DATA = ('.js', '.json', '.pem')


def compiled(path, name):
    with open(path, 'rb') as f:
        source = f.read()
    code = compile(source, name, 'exec', dont_inherit=True, optimize=0)
    # "Unchecked": Python takes it as it is, there is no source to compare it with.
    return ext._code_to_hash_pyc(code, b'\0' * 8, False)


def tree(root, drop):
    for folder, dirs, files in os.walk(root):
        dirs.sort()
        rel = os.path.relpath(folder, root).replace(os.sep, '/')
        rel = '' if rel == '.' else rel + '/'
        dirs[:] = [d for d in dirs if d != '__pycache__' and rel + d not in drop
                   and not d.endswith(('.dist-info', '.data', '.egg-info'))
                   and not d.startswith('config-')]
        for f in sorted(files):
            stem, suffix = os.path.splitext(f)
            if rel + stem in drop:
                continue
            if suffix == '.py' or suffix in DATA and rel:
                yield os.path.join(folder, f), rel + f


def needs_dropped(path):
    """The left-out module this one can't be imported without, if any."""
    with open(path, 'rb') as f:
        body = ast.parse(f.read()).body
    for node in body:
        names = [a.name for a in node.names] if isinstance(node, ast.Import) else (
            [node.module or ''] if isinstance(node, ast.ImportFrom) and not node.level else [])
        for name in names:
            if {name.split('.')[0], name.replace('.', '/')} & STD_DROP:
                return name


def certificates(pem):
    end = '-----END CERTIFICATE-----'
    found = [p[p.index('-----BEGIN CERTIFICATE-----'):] + end for p in pem.split(end)[:-1]]
    return b''.join(map(ssl.PEM_cert_to_DER_cert, found))


def write(out, files):
    done = set()
    with zipfile.ZipFile(out, 'w') as z:
        for path, name in files:
            if name in done:
                sys.exit(f'{name} is there twice')
            done.add(name)
            if name.endswith('.py'):
                if missing := needs_dropped(path):
                    sys.exit(f'{name} needs {missing}, which STD_DROP leaves out')
                data, name = compiled(path, name), name + 'c'
            else:
                with open(path, 'rb') as f:
                    data = f.read()
            if name.endswith('.pem'):
                # Read by every run: without the text form (see prism_ytdlp.py).
                data, name = certificates(data.decode()), name[:-4] + '.der'
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.external_attr = 0o644 << 16
            # Not packed: Python starts faster, and the APK packs it anyway.
            info.compress_type = zipfile.ZIP_STORED
            z.writestr(info, data)
    print(f'{out}: {len(done)} files, {os.path.getsize(out)} bytes')


def main():
    kind, out, *roots = sys.argv[1:]
    own = []
    if '--own' in roots:
        i = roots.index('--own')
        roots, own = roots[:i], roots[i + 1:]
    files = [f for root in roots for f in tree(root, STD_DROP if kind == 'std' else APP_DROP)]
    write(out, files + [(p, os.path.basename(p)) for p in own])


main()
