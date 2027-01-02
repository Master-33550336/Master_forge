"""Load contract tables and hash their transitive dependencies."""
import ctypes
import os
import subprocess
import tempfile
import tomllib
from functools import cache
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BASE = ROOT / 'schemas/contracts'
FILES = {p.name: p.read_bytes() for p in sorted(BASE.glob('*.toml'))}
KINDS, FIELDS, FAMILY, LITERALS = {}, {}, {}, {}
for filename, data in FILES.items():
    tables = tomllib.loads(data.decode())
    if tables.pop('version') != 1:
        raise ValueError(filename)
    for kind, table in tables.items():
        for name, spec in table.items():
            if name in FAMILY:
                raise ValueError(name)
            FAMILY[name] = filename
            KINDS[name] = kind
            if kind == 'literal':
                LITERALS[name] = spec
            else:
                FIELDS[name] = [part.partition(':')[::2] for part in spec.split()]


PIN_REQUESTS = ('MakePinRequest', 'ShowPinRequest', 'InvalidatePinRequest')


def version(t):
    aliases = {'PreviewRecord': 'Preview', 'ConsentRecord': 'Consent',
               'QuarantineShard': 'Quarantine'}
    return (aliases.get(t, t) + '@1').encode()


def cases(t):
    return [('Absent', ''), ('Present', t[1:])] if t.startswith('?') else FIELDS[t]


def frame(parts):
    parts = list(parts)
    return len(parts).to_bytes(8, 'little') + b''.join(
        len(p).to_bytes(8, 'little') + p for p in parts)


@cache
def primitive():
    home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo'))
    lock = tomllib.loads((ROOT / 'Cargo.lock').read_text())
    version, = [p['version'] for p in lock['package'] if p['name'] == 'blake3']
    src = next((home / 'registry/src').glob(f'*/blake3-{version}/c'), None)
    if not src:
        raise RuntimeError('Use a checkout with the locked blake3 crate cached.')
    with tempfile.TemporaryDirectory() as temp:
        lib = Path(temp) / 'hash.so'
        wrapper = """
#include "blake3.h"
void hash_bytes(const char *ctx, const void *data, size_t len, uint8_t *out) {
    blake3_hasher h;
    if (ctx) blake3_hasher_init_derive_key(&h, ctx);
    else blake3_hasher_init(&h);
    blake3_hasher_update(&h, data, len);
    blake3_hasher_finalize(&h, out, 32);
}
"""
        flags = ['-DBLAKE3_NO_' + x for x in ('SSE2', 'SSE41', 'AVX2', 'AVX512')]
        subprocess.run(['cc', '-fPIC', '-shared', *flags, '-DBLAKE3_USE_NEON=0',
                        'blake3.c', 'blake3_portable.c', 'blake3_dispatch.c',
                        '-x', 'c', '-', '-o', lib], input=wrapper.encode(), cwd=src, check=True)
        hash_bytes = ctypes.CDLL(str(lib)).hash_bytes
        hash_bytes.argtypes = [ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p]
        hash_bytes.restype = None
        return hash_bytes


def blake3(data, context=None):
    out = ctypes.create_string_buffer(32)
    primitive()(context, data, len(data), out)
    return out.raw


def digest(context, *parts):
    return blake3(frame(parts), context.encode())


def blob_id(raw):
    # Plain BLAKE3 over two length-prefixed strings, without a tuple count.
    domain = b'mf-object/1 blob'
    return blake3(len(domain).to_bytes(8, 'little') + domain +
                  len(raw).to_bytes(8, 'little') + raw).hex()


@cache
def parquet_id():
    # Hash the required literal bytes in field order, with every flag off.
    settings = [bytes(1) if t == 'false' else LITERALS[t].encode()
                for _, t in FIELDS['ParquetProfile']]
    return '0x' + blob_id(frame([version('ParquetProfile'), *settings]))


def fingerprints():
    result = {}
    for file in FILES:
        # Follow only the referenced types in other families.
        todo = [t for t in FAMILY if FAMILY[t] == file]
        reached = set()
        while todo:
            t = todo.pop()
            if t not in reached and t in FAMILY:
                reached.add(t)
                todo.extend(k.lstrip('?*+%') for _, k in FIELDS.get(t, []))
        dependencies = {FAMILY[t] for t in reached} - {file}
        order = [file, *sorted(dependencies)]
        result[file] = digest('w1 contracts/1 schema', (BASE / 'README.md').read_bytes(),
                              *(FILES[f] for f in order))
    return result
