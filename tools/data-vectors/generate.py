"""Run python3 -I tools/data-vectors/generate.py to regenerate the three files."""

from collections import Counter
import json
import math
from pathlib import Path
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from wire import ROOT, blob, digest, pack, u64, variant

FIX = ROOT / 'workers/data/tests/fixtures'
OUT = FIX.parent / 'independent'


def lines(data):
    start = 0
    while start < len(data):
        lf = data.find(b'\n', start)
        if lf < 0:
            yield start, len(data), data[start:]
            break
        yield start, lf + 1, data[start:lf].removesuffix(b'\r')
        start = lf + 1


def text(raw):
    # Framing has already removed the CR in each CRLF delimiter.
    if b'\r' in raw:
        return None, 'lone_cr'
    try:
        raw.decode('utf-8')
    except UnicodeDecodeError:
        return None, 'invalid_utf8'
    return raw, None


def numeric(data):
    if len(data) != 16 or not all(map(math.isfinite, struct.unpack('<4f', data))):
        return None
    # Retain the original words, including the sign bit of zero.
    return pack([b'numeric/1', b'f32', pack([u64(2), u64(2)]), data])


def fields(data, schema, ref):
    if ref != blob(schema):
        return None, 'schema_reference'
    parts = data.split(b'\t')
    if len(parts) != len(schema.removesuffix(b'\n').split(b'\t')):
        return None, 'field_count'
    payload = [variant(0) if p == b'-' else variant(1, p) for p in parts]
    return pack([b'fields/1', ref, pack(payload)]), None


def records():
    rows, counts = [], {}
    schema = (FIX / 'schema').read_bytes()
    for source, names in [('text', ['text.0', 'text.1']), ('numbers', ['numbers.0', 'numbers.1']),
                          ('short.f32', ['short.f32']), ('fields', ['fields'])]:
        data = b''.join((FIX / name).read_bytes() for name in names)
        revision = blob(data).hex()
        frames = lines(data)
        tail = None
        if source in ('numbers', 'short.f32'):
            stop = len(data) // 16 * 16
            frames = ((i, i + 16, data[i:i + 16]) for i in range(0, stop, 16))
            if stop < len(data):
                tail = [stop, len(data)]
        outcomes, reasons = Counter(), Counter()
        for ordinal, (start, end, raw) in enumerate(frames):
            reason = None
            row = dict(source=source, revision=revision, split='train', ordinal=ordinal,
                       start=start, end=end)
            if source == 'text':
                encoded, reason = text(raw)
            elif source == 'fields':
                encoded, reason = fields(raw, schema, blob(schema))
                if ordinal == 0:
                    names_rev = reversed(schema.removesuffix(b'\n').split(b'\t'))
                    ref = blob(b'\t'.join(names_rev) + b'\n')
                    attempt, error = fields(raw, schema, ref)
                    if attempt is not None:
                        raise AssertionError('Reversed schema accepted')
                    row['schema_probe'] = dict(schema_ref=ref.hex(), disposition='refused',
                                               reason=error, object_id=None)
            else:
                encoded = numeric(raw)
                if encoded is None:
                    reason = 'non_finite'
            state = 'quarantined' if reason else 'accepted'
            outcomes[state] += 1
            if reason:
                reasons[reason] += 1
            value = encoded.hex() if encoded is not None else None
            row.update(normalized=value, encoded=value, disposition=state, reason=reason,
                       duplicate_key=digest(encoded).hex() if encoded is not None else None,
                       object_id=blob(encoded).hex() if encoded is not None else None)
            rows.append(row)
        counts[source] = dict(files=names, revision=revision, framed=outcomes.total(),
                              accepted=outcomes['accepted'], rejected=outcomes['rejected'],
                              quarantined=outcomes['quarantined'], reason_counts=dict(reasons),
                              complete=tail is None, tail=tail)
    return rows, counts


def build():
    import orders
    return *records(), orders.cases()


def files(rows, counts, cases):
    def jsonl(items):
        return ''.join(json.dumps(item, ensure_ascii=False, separators=(',', ':')) + '\n'
                       for item in items).encode()
    return {'records.jsonl': jsonl(rows), 'counts.json': (json.dumps(counts, indent=2) + '\n').encode(),
            'order-records.jsonl': jsonl(cases)}


if __name__ == '__main__':
    OUT.mkdir(exist_ok=True)
    for name, content in files(*build()).items():
        (OUT / name).write_bytes(content)
