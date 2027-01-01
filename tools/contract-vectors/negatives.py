"""Change one value at a time, repairing the enclosing lengths."""
from copy import deepcopy
import struct

from examples import encode
from schema import FIELDS, KINDS, LITERALS, version, cases, frame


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
        yield 'literal', 'literal', v.upper().encode()


def local(t, obj):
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
    seen = set()
    for row in sorted(positives, key=lambda r: len(r['hex'])):
        value = row['value']
        for kind, item, path, site in walk(t, value):
            by_field = kind[0] in '?%+' or site in (('DataSource', 'split'),
                                                   ('ComparisonWorkload', 'population'))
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
