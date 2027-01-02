"""Change one value at a time, repairing the enclosing lengths."""
from copy import deepcopy
import struct

from examples import encode
from schema import FIELDS, KINDS, LITERALS, PIN_REQUESTS, version, cases, frame, parquet_id


def walk(t, v, path='', site=None):
    yield t, v, path, site
    if t[0] in '*+%':
        for i, item in enumerate(v):
            yield from walk(t[1:], item, path + '.' + str(i), site)
    elif t.startswith('?'):
        if v is not None:
            yield from walk(t[1:], v, path + '.Present', site)
    elif KINDS.get(t) == 'sum':
        if len(v) == 2:
            yield from walk(dict(FIELDS[t])[v[0]], v[1], path + '.' + v[0], (t, v[0]))
    elif t in FIELDS:
        for key, kind in FIELDS[t]:
            yield from walk(kind, v[key], path + '.' + key, (t, key))


def defects(t, v, path):
    if KINDS.get(t) == 'record':
        header = version(t)
        parts = [header] + [encode(kind, v[key]) for key, kind in FIELDS[t]]
        yield 'version', 'version', frame([header[:-1] + b'2', *parts[1:]])
        if t == 'QuarantineShard':
            yield 'table_name', 'version', frame([b'QuarantineShard@1', *parts[1:]])
        if t in ('PreviewRecord', 'ConsentRecord'):
            yield 'table_name', 'version', frame([(t + '@1').encode(), *parts[1:]])
            yield 'unversioned', 'version', frame(parts[1:])
            yield 'wrapped', 'field count', frame([header, frame(parts[1:])])
        if not path:
            raw = frame(parts)
            yield 'missing', 'field count', frame(parts[:-1])
            yield 'extra', 'field count', frame(parts + [b''])
            yield 'short_length', 'short length', raw[:-len(parts[-1]) - 1]
            yield 'count', 'excessive count', b'\xff' * 8 + raw[8:]
            yield 'length', 'impossible length', raw[:8] + b'\xff' * 8 + raw[16:]
            yield 'trailing', 'trailing byte', raw + b'\x00'
    elif t == 'DataSource':
        parts = [encode(kind, v[key]) for key, kind in FIELDS[t] if key != 'split']
        yield 'split.missing', 'field count', frame(parts)
    elif t == 'Quarantine':
        shard = encode('digest', v['shard'])
        yield 'extra', 'field count', frame([shard, bytes(32)])
        yield 'short', 'width', frame([shard[:-1]])
    elif t.startswith('?') or KINDS.get(t) == 'sum':
        raw = encode(t, v)
        yield 'tag', 'unknown tag', struct.pack('<I', len(cases(t))) + frame([])
        empty = len(raw) == 12
        yield ('bare' if empty else 'payload'), 'payload count', raw[:4] + frame([b''] if empty else [])
    elif t.startswith('%') and v:
        a, b = [encode(t[1:], item) for item in v[:2]]
        yield 'duplicate', 'duplicate', frame([a, a])
        yield 'descending', 'descending', frame([b, a])
    elif t == '*ComparisonParameter' and len(v) >= 2:
        a, b, *rest = v
        yield 'duplicate', 'population order', encode(t, [a, dict(b, key=a['key']), *rest])
        yield 'descending', 'population order', encode(t, [b, a, *rest])
    elif t.startswith('+'):
        yield 'empty', 'empty required list', frame([])
        if t == '+ComparisonCase' and len(v) == 3:
            a, b, c = v
            yield 'duplicate', 'case order', encode(t, [a, b, dict(c, case=b['case'], repeat=b['repeat'])])
            yield 'case_order', 'case order', encode(t, [a, b, dict(c, case=254, repeat=257)])
            yield 'repeat_order', 'case order', encode(t, [b, a, c])
    elif t in ('digest', 'handle', 'uuid', 'u64', 'i64', 'u32', 'f64', 'bool', 'false'):
        raw = encode(t, v)
        yield 'short', 'width', raw[:-1]
        yield 'long', 'width', raw + b'\x00'
        if t in ('bool', 'false'):
            yield 'invalid', 'bool', b'\x02' if t == 'bool' else b'\x01'
        if t == 'f64':
            for name in ('nan', 'inf', '-inf'):
                yield name, 'finite', struct.pack('<d', float(name))
    elif t == 'text':
        yield 'utf8', 'utf8', b'\xc0\x80'
    elif t in LITERALS:
        changed = v.upper() if v.upper() != v else v.lower()
        if changed != v:
            yield 'literal', 'literal', changed.encode()
        # Mutate a numeric setting or version suffix without changing its width.
        if v[-1:].isdecimal():
            digit = int(v[-1])
            other = digit - 1 if digit > 4 else digit + 1
            yield 'digit', 'literal', (v[:-1] + str(other)).encode()


def local(t, obj):
    yield from recipe_defects(t, obj)
    if t == 'ComparisonRequest':
        yield 'generator_zero', 'zero generator version', dict(obj, generator_version=0)
    if t == 'CutManifest':
        for name, start, end in [('first', 1, 3), ('empty', 0, 0), ('gap', 4, 7),
                                 ('overlap', 2, 7), ('reverse', 3, 2)]:
            v = deepcopy(obj)
            v['ranges'][int(name not in ('first', 'empty'))] = dict(start=start, end=end)
            yield name, 'range', v
    if t == 'Capture':
        for end in (2, 1):
            v = deepcopy(obj)
            v['inputs'][0]['end'] = end
            yield 'end' + str(end), 'slice', v
    if t == 'DataManifest':
        for name, reason, change in [
            ('sum', 'total', dict(framed=11)),
            ('overflow', 'total', dict(framed=2, accepted=2**64 - 1)),
            ('wrong_totals', 'disposition', dict(rejected=2, quarantined=1)),
            ('absent', 'quarantine', dict(quarantine=None)),
            ('zero', 'fraction', dict(tolerance=dict(numerator=0, denominator=0))),
            ('above', 'fraction', dict(tolerance=dict(numerator=2, denominator=1))),
        ]:
            v = deepcopy(obj)
            v['validation'].update(change)
            yield name, reason, v
        v = deepcopy(obj)
        reasons = v['validation']['reasons']
        reasons.insert(1, dict(reasons[0], count=2))
        v['validation'].update(framed=12, rejected=3)
        yield 'reason_key', 'repeated reason', v


def refusals(t, positives):
    if t == 'DataManifest':
        row = positives[1]
        obj = deepcopy(row['value'])
        obj['shards'].append(dict(obj['shards'][0], elements=0, spans=[]))
        yield dict(id=t + '.local.no_spans', record=t, source=row['id'], path=t + '.shards.1',
                   reason='ShardWithoutSpans', hex=encode(t, obj).hex())
    if t == 'ShardPlan':
        for index, name, reason, change in [
            (0, 'zero', 'ZeroShardLimit', dict(max_elements=0)),
            (0, 'u16_profile', 'UnexpectedParquetProfile', dict(parquet_profile=parquet_id())),
            (1, 'u32_profile', 'UnexpectedParquetProfile', dict(parquet_profile=parquet_id())),
            (2, 'missing_profile', 'MissingParquetProfile', dict(parquet_profile=None)),
            (2, 'wrong_profile', 'WrongParquetProfile', dict(parquet_profile='0x' + '00' * 32)),
        ]:
            row = positives[index]
            yield dict(id=t + '.local.' + name, record=t, source=row['id'], path=t + '.' + next(iter(change)),
                       reason=reason, hex=encode(t, dict(row['value'], **change)).hex())
    seen = set()
    for row in sorted(positives, key=lambda r: len(r['hex'])):
        value = row['value']
        for kind, item, path, site in walk(t, value):
            by_field = (kind[0] in '?%+'
                        or (t in PIN_REQUESTS and site is not None)
                        or site in (('DataSource', 'split'), ('ComparisonWorkload', 'population'))
                        or (site and site[0] == 'ParquetProfile'))
            target = '.'.join(site) if by_field else kind
            for case, reason, bad in defects(kind, item, path):
                label = target + '.' + case
                if label not in seen:
                    seen.add(label)
                    yield dict(id=t + '.' + label, record=t, source=row['id'], path=t + path,
                               reason=reason, hex=encode(t, value, replace=(path, bad)).hex())
    for label, reason, value in local(t, positives[0]['value']):
        yield dict(id=t + '.local.' + label, record=t, source=positives[0]['id'],
                   path=t, reason=reason, hex=encode(t, value).hex())


def recipe_defects(t, obj):
    if t == 'Purpose':
        yield 'unknown_text', 'unknown purpose text', dict(obj, text='Training')
        yield 'unknown_id', 'unknown purpose id', dict(obj, id=3)
        yield 'mismatch', 'purpose mismatch', dict(obj, id=2)
    if t == 'Normalization':
        yield 'unknown', 'unknown normalization', dict(transform='trim')
    if t == 'ManifestSpec':
        for name, n, d in [('zero', 0, 0), ('above', 2, 1)]:
            yield name, 'fraction', dict(obj, tolerance=dict(numerator=n, denominator=d))
    if t == 'DedupStats':
        yield 'total', 'dedup total', dict(obj, accepted=6)
        yield 'overflow', 'dedup total', dict(obj, accepted=1, unique=2**64 - 1)
    if t == 'SuppliedOrder':
        a, b = obj['occurrences']
        yield 'duplicate', 'duplicate occurrence', dict(occurrences=[a, b, a])
    if t == 'ValidationReport':
        yield 'sum', 'total', dict(obj, framed=9)
        yield 'overflow', 'total', dict(obj, accepted=2**64 - 1, framed=8)
        yield 'reasons', 'disposition', dict(obj, rejected=3, quarantined=6)
        first, *rest = obj['reasons']
        reasons = [first, dict(first, count=2), *rest]
        yield 'reason_key', 'repeated reason', dict(obj, framed=12, rejected=6, reasons=reasons)
        for name, index, reason in [('unknown', 0, 'other'), ('wrong_rejection', 0, 'invalid_utf8'),
                                    ('wrong_quarantine', -1, 'shape')]:
            reasons = deepcopy(obj['reasons'])
            reasons[index]['reason'] = reason
            reasons.sort(key=lambda v: encode('ReasonCount', v))
            yield name, 'reason pair', dict(obj, reasons=reasons)
    if t == 'QuarantineShard':
        a, b = obj['rows']
        for name, reason, change in [
            ('span', 'raw span', dict(raw_end=3)),
            ('reverse', 'raw span', dict(raw_start=3)),
            ('reason', 'quarantine reason', dict(reason='dtype')),
            ('rejected', 'quarantine disposition', dict(reason='field_count', disposition=['Rejected'])),
        ]:
            yield name, reason, dict(rows=[dict(a, **change), b])
