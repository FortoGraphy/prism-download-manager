"""Imports every module that ships and checks the ones made of C. Run by test/python.sh."""
import importlib
import os
import sys
import traceback
import warnings
import zipfile

import prism_ytdlp

prism_ytdlp.load()

LIB = prism_ytdlp.LIB
bad = []
warnings.simplefilter('ignore')


def check(name, test):
    try:
        assert test() is not False
    except BaseException:
        bad.append(name)
        print('BAD', name)
        traceback.print_exc()


# --- every module
other_systems = ('winreg', 'winsound', '_winapi', 'msvcrt', 'nt', '_scproxy', 'jnius')
missing = {}
count = 0
for part in ('std', 'app'):
    for file in zipfile.ZipFile(f'{LIB}/libpy{part}.so').namelist():
        if not file.endswith('.pyc') or 'test' in file:
            continue
        name = file[:-4].replace('/', '.').removesuffix('.__init__')
        if name in ('antigravity', 'this', 'prism_ytdlp') or name.endswith('__main__'):
            continue
        count += 1
        try:
            importlib.import_module(name)
        except ImportError as e:
            missing.setdefault(str(e), []).append(name)
        except Exception as e:
            missing.setdefault(repr(e), []).append(name)
print(count, 'modules')
for why, names in sorted(missing.items()):
    print('  not importable:', why, '<-', *names)
for name in sorted(prism_ytdlp.Extensions.names):
    check(name, lambda: importlib.import_module(name))
print(len(prism_ytdlp.Extensions.names), 'C modules')

# --- what they do
import brotli
import ctypes
import decimal
import hashlib
import ssl
import unicodedata
import zlib

text = os.urandom(1000) + bytes(5000)
check('brotli', lambda: brotli.decompress(brotli.compress(text)) == text)
check('zlib', lambda: zlib.decompress(zlib.compress(text)) == text)
check('sha', lambda: hashlib.sha256(b'abc').hexdigest().startswith('ba7816bf'))
check('ssl', lambda: ssl.create_default_context())
check('decimal', lambda: decimal.Decimal('0.1') + decimal.Decimal('0.2') == decimal.Decimal('0.3'))
check('unicodedata', lambda: unicodedata.normalize('NFKD', 'ř')[0] == 'r')
check('ctypes', lambda: ctypes.CDLL('libc.so').getpid() == os.getpid())
check('no bytecode written', lambda: not [f for f in os.listdir(LIB) if 'pycache' in f])

# Cryptodome's own tests, when they were pushed next to this file.
tests = os.path.join(os.path.dirname(os.path.abspath(sys.argv[0])), 'SelfTest')
if os.path.isdir(tests):
    import Cryptodome
    Cryptodome.__path__.append(os.path.dirname(tests))
    sys.path.append(os.path.dirname(tests))  # unittest doesn't ship
    import unittest
    from Cryptodome import SelfTest
    suite = unittest.TestSuite(SelfTest.get_tests({'slow_tests': False}))
    result = unittest.TextTestRunner(verbosity=0, stream=sys.stdout).run(suite)
    if not result.wasSuccessful():
        bad.append('Cryptodome')

print('BAD: ' + ', '.join(bad) if bad else 'all good')
sys.exit(bool(bad))
