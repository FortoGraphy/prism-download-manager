"""pack.py std|app OUT FOLDER [FILE...]: puts compiled Python modules into one ZIP.

std is the standard library without what a phone app has no use for, app is yt-dlp with its
packages and Prism's own files. Runs with the same Python version as the phone's, because .pyc
files belong to one version. The same input gives the same file.
"""
import ast
import importlib._bootstrap_external as external
import os
import sys
import zipfile

# Not for an app, or without the C module they need.
STD_DROP = {
    '__hello__', '__phello__', '_aix_support', '_android_support', '_osx_support', '_pyio',
    '_pyrepl', 'antigravity', 'asyncio/__main__', 'bdb', 'cProfile', 'cmd', 'code', 'compileall',
    'concurrent/futures/process', 'curses', 'dbm', 'doctest', 'ensurepip', 'idlelib', 'imaplib',
    'lib-dynload', 'mailbox', 'modulefinder', 'multiprocessing', 'nturl2path', 'pdb',
    'pickletools', 'poplib', 'profile', 'profiling', 'pstats', 'pyclbr', 'pydoc', 'pydoc_data',
    'readline', 'rlcompleter', 'sched', 'site-packages', 'smtplib', 'sqlite3', 'symtable',
    'tabnanny', 'test', 'this', 'timeit', 'tkinter', 'trace', 'tracemalloc', 'turtle',
    'turtledemo', 'unittest', 'venv', 'webbrowser', 'wsgiref', 'xmlrpc', 'zipapp',
}
APP_DROP = {'yt_dlp/__pyinstaller', 'yt_dlp/__main__', 'certifi/tests', 'Cryptodome/SelfTest'}


def tree(root, drop):
    for folder, dirs, files in os.walk(root):
        dirs.sort()
        rel = os.path.relpath(folder, root).replace(os.sep, '/')
        rel = '' if rel == '.' else rel + '/'
        dirs[:] = [d for d in dirs if d != '__pycache__' and rel + d not in drop
                   and not d.endswith(('.dist-info', '.data', '.egg-info'))
                   and not d.startswith('config-')]
        for name in sorted(files):
            stem, suffix = os.path.splitext(name)
            if rel + stem not in drop and (suffix == '.py' or suffix in ('.js', '.json') and rel):
                yield os.path.join(folder, name), rel + name


def compiled(source, name):
    code = compile(source, name, 'exec', dont_inherit=True, optimize=0)
    # "Unchecked": Python takes it as it is, there is no source to compare it with.
    return external._code_to_hash_pyc(code, b'\0' * 8, False)


def check_imports(source, name):
    """Fails when a module can't be imported because STD_DROP leaves something out."""
    for node in ast.parse(source).body:
        names = []
        if isinstance(node, ast.Import):
            names = [alias.name for alias in node.names]
        elif isinstance(node, ast.ImportFrom) and not node.level:
            names = [node.module]
        for wanted in names:
            if {wanted.split('.')[0], wanted.replace('.', '/')} & STD_DROP:
                sys.exit(f'{name} needs {wanted}, which STD_DROP leaves out')


def main():
    kind, out, root, *own = sys.argv[1:]
    files = [*tree(root, STD_DROP if kind == 'std' else APP_DROP),
             *((path, os.path.basename(path)) for path in own)]
    # Not packed any smaller: the app itself is a ZIP, and reading is faster this way.
    with zipfile.ZipFile(out, 'w', zipfile.ZIP_STORED) as z:
        for path, name in files:
            with open(path, 'rb') as f:
                data = f.read()
            if name.endswith('.py'):
                check_imports(data, name)
                data, name = compiled(data, name), name + 'c'
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.external_attr = 0o644 << 16
            z.writestr(info, data)
    print(f'{os.path.basename(out)}: {len(files)} files, {os.path.getsize(out)} bytes')


main()
