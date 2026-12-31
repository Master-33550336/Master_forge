"""Independent, schema-driven fixture writer. No product imports."""
import ctypes
import os
import re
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


def u64(i):
    return i.to_bytes(8, 'little')


def frame(items):
    parts = list(items)
    return u64(len(parts)) + b''.join(u64(len(b)) + b for b in parts)


def freeze(path):
    ctx = 'w1 air-se/3 schema' if path == AIR else 'w1 air-storage/1 schema'
    return digest(frame((path / f).read_bytes() for f in ('v1.toml', 'README.md')), ctx)


def n(i):
    if not 0 <= i < 2**64:
        raise ValueError('Use an unsigned 64-bit integer')
    result = bytearray()
    while i >= 128:
        result.append(128 | (i & 127))
        i >>= 7
    return bytes(result) + bytes([i])


def hexed(b):
    return '0x' + b.hex()


def unhex(s):
    assert s.startswith('0x')
    return bytes.fromhex(s[2:])


def variants():
    for typ, spec in TYPES.items():
        if spec['kind'] == 'tuple':
            yield typ, None
        else:
            for entry in spec['cases']:
                yield typ, entry.split(':')[0].split()[1]


@cache
def fields(typ, case):
    spec = TYPES[typ]
    if case is None:
        return b'', [s.split(': ') for s in spec['fields']]
    for entry in spec['cases']:
        label, _, rest = entry.partition(': ')
        number, name = label.split()
        if name == case:
            items = re.split(r', (?=[a-z_]+: )', rest) if rest else []
            return int(number).to_bytes(4, 'little'), [s.split(': ') for s in items]
    raise ValueError((typ, case))


def sequence(typ):
    return typ[typ.index('(')+1:-1].rsplit(', ', 1)


def encode(typ, value):
    if typ in TYPES:
        case = None if TYPES[typ]['kind'] == 'tuple' else value[0]
        tag, layout = fields(typ, case)
        args = value if not tag else value[1:]
        return tag + frame(encode(t, v) for (_, t), v in zip(layout, args, strict=True))
    if typ.startswith('option('):
        if value is None:
            return bytes(12)
        return b'\1\0\0\0' + frame([encode(typ[7:-1], value)])
    if typ.startswith(('list(', 'set(')):
        elem, _ = sequence(typ)
        parts = [encode(elem, v) for v in value]
        return frame(sorted(parts) if typ.startswith('set(') else parts)
    if typ.startswith('text('):
        return value.encode()
    if typ == 'digest' or typ.startswith('bytes('):
        return unhex(value)
    if typ == 'bool':
        return bytes([int(value)])
    return value.to_bytes(int(typ[1:]) // 8, 'little', signed=typ == 'i64')


def sample(typ, case=None, rng=None, depth=0):
    """Bound the fixture size by choosing terminating cases below depth two."""
    def child(t):
        return sample(t, rng=rng, depth=depth+1)
    if typ in TYPES:
        spec = TYPES[typ]
        if spec['kind'] != 'tuple' and case is None:
            choices = spec['cases']
            entry = rng.choice(choices) if rng and depth < 2 else choices[0]
            case = entry.split(':')[0].split()[1]
        tag, layout = fields(typ, case)
        return ([case] if tag else []) + [child(t) for _, t in layout]
    if typ.startswith('option('):
        return child(typ[7:-1]) if rng and depth < 3 and rng.randrange(2) else None
    if typ.startswith(('list(', 'set(')):
        return [child(sequence(typ)[0])] if rng and depth < 3 and rng.randrange(2) else []
    if typ == 'digest':
        return hexed(rng.randbytes(32) if rng else bytes(range(32)))
    if typ.startswith('bytes('):
        return hexed(rng.randbytes(5) if rng else b'\x80')
    if typ.startswith('text('):
        return rng.choice(['x', 'é', 'e\u0301', '🌕']) if rng else 'x'
    if typ == 'bool':
        return bool(rng and rng.randrange(2))
    return (rng.getrandbits(int(typ[1:])) - (2**63 if typ == 'i64' else 0)) if rng else 1
