"""Read the frozen TOML and provide the locked BLAKE3 primitive."""
import ctypes
import os
import subprocess
import tempfile
import tomllib
from functools import cache
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
AIR = ROOT / 'schemas/air-se3'
STORE = ROOT / 'schemas/air-storage'
SPEC = tomllib.loads((AIR / 'v1.toml').read_text())
STORAGE = tomllib.loads((STORE / 'v1.toml').read_text())
TYPES = SPEC['type']


@cache
def library():
    # Use the portable C implementation in the already locked BLAKE3 package.
    home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo'))
    lock = tomllib.loads((ROOT / 'Cargo.lock').read_text())
    version, = [p['version'] for p in lock['package'] if p['name'] == 'blake3']
    src = next((home / 'registry/src').glob(f'*/blake3-{version}/c'), None)
    if not src:
        raise RuntimeError('Run in a checkout with the locked blake3 crate cached.')
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / 'hash.so'
        shim = Path(tmp) / 'hash.c'
        shim.write_text("""
#include "blake3.h"
void hash_bytes(const char *context, const void *data, size_t len, uint8_t *out) {
    blake3_hasher h;
    if (context) blake3_hasher_init_derive_key(&h, context);
    else blake3_hasher_init(&h);
    blake3_hasher_update(&h, data, len);
    blake3_hasher_finalize(&h, out, 32);
}
""")
        subprocess.run(['cc', '-O2', '-fPIC', '-shared',
                        *['-DBLAKE3_NO_' + x for x in ('SSE2','SSE41','AVX2','AVX512')],
                        '-DBLAKE3_USE_NEON=0', 'blake3.c', 'blake3_portable.c',
                        'blake3_dispatch.c', '-I.', shim, '-o', out], cwd=src, check=True)
        lib = ctypes.CDLL(str(out))
        lib.hash_bytes.restype = None
        return lib


def digest(data, context=None):
    lib = library()
    out = ctypes.create_string_buffer(32)
    lib.hash_bytes(context.encode() if context else None, data, ctypes.c_size_t(len(data)), out)
    return out.raw
