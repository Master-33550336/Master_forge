"""Counted tuples and blob identities for the independent data vectors."""

import ctypes
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]


def load_hash():
    packages = tomllib.loads((ROOT / 'Cargo.lock').read_text())['package']
    version, = [p['version'] for p in packages if p['name'] == 'blake3']
    home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo'))
    src = next((home / 'registry/src').glob(f'*/blake3-{version}/c'), None)
    if src is None:
        raise RuntimeError('Use a checkout with the locked blake3 source cached.')
    with tempfile.TemporaryDirectory() as tmp:
        shim = Path(tmp) / 'hash.c'
        lib = Path(tmp) / 'hash.so'
        shim.write_text("""
#include "blake3.h"
void hash_bytes(const void *p, size_t n, unsigned char *out) {
    blake3_hasher h;
    blake3_hasher_init(&h);
    blake3_hasher_update(&h, p, n);
    blake3_hasher_finalize(&h, out, 32);
}
""")
        subprocess.run(['cc', '-shared', '-fPIC', '-I', str(src), '-o', str(lib),
                        '-DBLAKE3_NO_SSE2', '-DBLAKE3_NO_SSE41', '-DBLAKE3_NO_AVX2',
                        '-DBLAKE3_NO_AVX512', '-DBLAKE3_USE_NEON=0', str(shim),
                        'blake3.c', 'blake3_dispatch.c', 'blake3_portable.c'], cwd=src, check=True)
        fn = ctypes.CDLL(str(lib)).hash_bytes
        fn.restype = None
        fn.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_void_p]
        return fn


_hash = load_hash()


def digest(data):
    out = ctypes.create_string_buffer(32)
    _hash(data, len(data), out)
    return out.raw


def u64(n):
    return n.to_bytes(8, 'little')


def framed(data):
    return u64(len(data)) + data


def pack(fields):
    return u64(len(fields)) + b''.join(map(framed, fields))


def variant(tag, *payload):
    return tag.to_bytes(4, 'little') + pack(payload)


def blob(data):
    return digest(framed(b'mf-object/1 blob') + framed(data))
