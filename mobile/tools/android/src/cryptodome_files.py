"""Prism's stand-in for Cryptodome/Util/_file_system.py: all the C code is in one library."""
import os
import sys


def pycryptodome_filename(dir_comps, filename):
    if dir_comps[0] != 'Cryptodome':
        raise ValueError("Only available for modules under 'Cryptodome'")
    return os.path.join(os.path.dirname(sys.executable), 'libpycrypto.so')
