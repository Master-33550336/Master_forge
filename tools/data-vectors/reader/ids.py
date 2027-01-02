"""Blob IDs and counted tuples for the four order records."""
import ctypes
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[3]


def load():
    home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo'))
    packages = tomllib.loads((ROOT / 'Cargo.lock').read_text())['package']
    version, = [p['version'] for p in packages if p['name'] == 'blake3']
    src = next((home / 'registry/src').glob(f'*/blake3-{version}/c'))
    with tempfile.TemporaryDirectory() as tmp:
        lib = Path(tmp) / 'hash.so'
        shim = Path(tmp) / 'hash.c'
        shim.write_text("""
#include "blake3.h"
void sum32(const void *b, size_t n, unsigned char *out) {
    blake3_hasher state;
    blake3_hasher_init(&state);
    blake3_hasher_update(&state, b, n);
    blake3_hasher_finalize(&state, out, 32);
}
""")
        subprocess.run(['cc', '-shared', '-fPIC', '-I.', '-DBLAKE3_NO_SSE2',
                        '-DBLAKE3_NO_SSE41', '-DBLAKE3_NO_AVX2', '-DBLAKE3_NO_AVX512',
                        '-DBLAKE3_USE_NEON=0', 'blake3.c', 'blake3_dispatch.c',
                        'blake3_portable.c', str(shim), '-o', str(lib)], cwd=src, check=True)
        fn = ctypes.CDLL(str(lib)).sum32
        fn.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.c_void_p]
        fn.restype = None
        return fn


hash32 = load()
raw = bytes.fromhex


def word(x):
    return x.to_bytes(8, 'little')


def frame(b):
    return word(len(b)) + b


def blob(b):
    data = frame(b'mf-object/1 blob') + frame(b)
    out = ctypes.create_string_buffer(32)
    hash32(data, len(data), out)
    return out.raw.hex()


def fixture(value):
    # External objects in these examples are opaque test bytes.
    return blob(json.dumps(value, sort_keys=True, separators=(',', ':')).encode())


def fields(*parts):
    return word(len(parts)) + b''.join(map(frame, parts))


def array(items, encode=word):
    return fields(*map(encode, items))


def tag(n, *args):
    return n.to_bytes(4, 'little') + fields(*args)


def option(ref):
    return tag(0) if ref is None else tag(1, raw(ref))


def program(p):
    w = p['window']
    unit = tag(1)
    if w:
        tail = tag(0) if w['pad'] is None else tag(1, word(w['pad']))
        unit = tag(0, fields(word(w['length']), word(w['stride']), word(w['context']),
                             word(w['horizon']), word(w['alignment']), array(w['scored']), tail))
    return fields(b'OrderProgram@1', array(p['manifests'], raw), unit, tag(0),
                  tag(int(p['permutation'] == 'shuffled')),
                  fields(word(p['max_weight']), word(p['max_units']), word(p['max_sort_bytes'])),
                  word(p['planned_updates']))


def mixture(s, stop):
    comps = array(s['components'], lambda c: fields(raw(c['identity']), raw(c['index_table']),
                                                   word(c['units'])))
    stages = array([t for t in s['stages'] if t['start'] < stop],
                   lambda t: fields(word(t['start']), word(min(stop, t['end'])),
                                    word(t['batch']), array(t['weights'])))
    return word(s['boundary']), comps, stages


def realized(chain, k):
    return fields(*(fields(*mixture(s, min(k, nxt['boundary'])))
                    for s, nxt in zip(chain, chain[1:] + [dict(boundary=k)]) if s['boundary'] < k))


def segment(s):
    return fields(b'Segment@1', raw(s['program']), word(s['index']), option(s['predecessor']),
                  word(s['plan_revision']), option(s['decision']), word(s['branch']),
                  option(s['predecessor_cut']), *mixture(s, s['stages'][-1]['end']),
                  array(s['counters'], array))


def curriculum(c):
    return fields(b'Curriculum@1', raw(c['order']), array(c['segments'], raw), array(c['rules'], raw))


def cursor(c):
    boundary = tag(0) if c['boundary'] == 'zero' else tag(2, raw(c['boundary']))
    return fields(b'OrderCursor@1', raw(c['program']), array(c['chain'], raw), word(c['seed']),
                  boundary, word(c['k']), word(c['i']), array(c['counters'], array),
                  word(c['world']), tag(0))
