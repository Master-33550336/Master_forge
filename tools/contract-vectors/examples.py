"""Build typed examples bottom up, cycling short columns in a product."""
from copy import deepcopy
from hashlib import sha256
from itertools import cycle
import struct

from policy import DEFINITIONS
from schema import FAMILY, FIELDS, KINDS, LITERALS, PIN_REQUESTS, blob_id, version, cases, digest, frame, parquet_id


def encode(t, value, path='', replace=None):
    if replace and replace[0] == path:
        return replace[1]

    def part(kind, v, name):
        return encode(kind, v, path + '.' + str(name), replace)

    if t[0] in '*+%':
        items = [part(t[1:], v, i) for i, v in enumerate(value)]
        # A mutation inside an element may change its place in the set.
        return frame(sorted(items) if replace and t.startswith('%') else items)
    kind = KINDS.get(t)
    if t.startswith('?') or kind == 'sum':
        if t.startswith('?'):
            tag = int(value is not None)
            args = [value] if tag else []
        else:
            name, *args = value
            tag = [k for k, _ in FIELDS[t]].index(name)
        label, target = cases(t)[tag]
        return struct.pack('<I', tag) + frame(part(target, v, label) for v in args)
    if kind in ('tuple', 'record'):
        header = [version(t)] if kind == 'record' else []
        return frame(header + [part(k, value[n], n) for n, k in FIELDS[t]])
    if t in ('digest', 'handle', 'uuid', 'bytes'):
        return bytes.fromhex(value.removeprefix('0x'))
    if t == 'text' or t in LITERALS:
        return value.encode()
    return struct.pack({'u64': '<Q', 'u32': '<I', 'i64': '<q', 'f64': '<d',
                        'bool': '<?', 'false': '<?'}[t], value)


def identity(t, value, hashes):
    return digest('w1 ' + t.lower() + '/1', hashes[FAMILY[t]], encode(t, value)).hex()


def scalar(t, path):
    # Deterministic, distinct opaque bytes make field swaps visible.
    seed = sha256(path.encode()).digest()
    if t in ('digest', 'handle', 'uuid'):
        return ['0x' + seed[:32 if t == 'digest' else 16].hex()]
    if t in LITERALS:
        return [LITERALS[t]]
    return {
        'u64': [int.from_bytes(seed[:8], 'little')], 'u32': [0x01234567],
        'i64': [-0x0102030405060708, 1], 'bool': [True, False], 'false': [False],
        'text': [path.rsplit('.', 1)[-1] + '-e\u0301'], 'bytes': ['0x00ff80', '0x'],
        'f64': [1.25, -0.0],
    }[t]


def comparison_requests(hashes):
    programs = samples('Program', hashes, 'Program')

    def ref(i):
        program = programs[i]
        return dict(schedule_id=program['schedule_id'],
                    program_id='0x' + identity('Program', program, hashes))

    population = [
        dict(key='aa', value=['Number', -0.0]),
        dict(key='b', value=['Bounds', [1.25, -2.5]]),
        dict(key='c', value=['Categories', ['z', 'a']]),
        dict(key='d', value=['Bounds', []]),
        dict(key='é', value=['Categories', []]),
    ]
    workload = dict(id='w', op='mul', t=2, d=3, c=4, dtype='f64', device='cpu',
                    implementation='scalar', population=population)
    run = dict(subject='candidate', attempt=1, epoch=2, input='input', reference='reference',
               carry='carry', provenance='origin', evaluator='judge')
    first = dict(case=255, repeat=255, workload=workload, run=run)
    base = dict(candidate=ref(0), reference=ref(1), policy='0x' + DEFINITIONS[0],
                generator_version=1, seed=0x0102030405060708, cases=[first])
    # Cross a byte boundary in both numeric components, then reset repeat.
    last = dict(case=256, repeat=0, workload=dict(workload, id='other', population=[]), run=run)
    return [base, dict(base, candidate=ref(-1)), dict(base, reference=ref(2)),
            dict(base, policy='0x' + DEFINITIONS[1]), dict(base, generator_version=2),
            dict(base, seed=base['seed'] + 1),
            dict(base, cases=[first, dict(first, repeat=256), last])]


def pin_requests(t):
    # All three baselines name the same pin.
    campaign = 0x00112233445566778899aabbccddeeff
    base = dict(project=0x0102030405060708, campaign='0x' + campaign.to_bytes(16, 'little').hex())
    if t == 'MakePinRequest':
        base.update(cell=42, expected_object='0x' + blob_id(b'current'), expected_generation=7)
    rows = [base, dict(base, project=base['project'] + 1),
            dict(base, campaign='0x' + (campaign - 1).to_bytes(16, 'little').hex())]
    if t == 'MakePinRequest':
        rows.extend([dict(base, cell=43), dict(base, expected_object='0x' + blob_id(b'prior')),
                     dict(base, expected_generation=6)])
    return rows


def plan(kind, limit):
    return dict(representation=[kind], max_elements=limit,
                parquet_profile=parquet_id() if kind == 'Parquet' else None)


def samples(t, hashes, path):
    if t in PIN_REQUESTS:
        return pin_requests(t)
    if t == 'ShardPlan':
        return [plan('U16', 4), plan('U32', 7), plan('Parquet', 7)]
    if FAMILY.get(t) == 'recipe.toml':
        special = recipe_samples(t, path)
        if special is not None:
            return special
    if t == 'ComparisonRequest':
        return comparison_requests(hashes)
    if t == 'Arithmetic':
        path = t
    if t == 'DirectoryIdentity':
        # Only the platform tag differs, including for high-bit file IDs.
        return [dict(platform=[platform], device=0xf1234567, file=0xfedcba9889abcdef)
                for platform in ('Unix', 'Windows')]
    if t == 'Codec':
        return [{'name': r + '@1', 'schema': '0x' + hashes[FAMILY[r]].hex()}
                for r in ('WorkerEffect', 'WorkerContinuation')]
    if t == 'InputSlice':
        return [dict(manifest=scalar('digest', path)[0], record=1, start=2, end=5)]
    if t == '*RowRange':
        return [[dict(start=0, end=3), dict(start=3, end=7)], []]
    if t == '%ReasonCount':
        return [[dict(disposition=[d], reason='sample', count=n)
                 for n, d in enumerate(('Rejected', 'Quarantined'), 1)], []]
    if t[0] == '?':
        return samples(t[1:], hashes, path) + [None]
    if t[0] in '*+%':
        item = t[1:]
        values = samples(item, hashes, path + '.0')
        if t[0] == '%':
            if item == 'text':
                values = ['aa', 'z']  # Order differs from sorting length-prefixed entries.
            elif item == 'u64':
                values = [1, 256]
            elif len(values) == 1:
                values += samples(item, hashes, path + '.1')
            return [sorted(values, key=lambda v: encode(item, v)), []]
        # Include a multi-element list in a deliberate order.
        other = samples(item, hashes, path + '.1')[0]
        rows = [[v] for v in values]
        rows[0].append(other)
        return rows + ([[]] if t[0] == '*' else [])
    if KINDS.get(t) == 'sum':
        rows = []
        for name, kind in FIELDS[t]:
            if kind:
                rows.extend([name, v] for v in samples(kind, hashes, path + '.' + name))
            else:
                rows.append([name])
        return rows
    if t not in FIELDS:
        return scalar(t, path)
    columns = {name: samples(kind, hashes, path + '.' + name) for name, kind in FIELDS[t]}
    length = max(map(len, columns.values()))
    streams = {name: cycle(values) for name, values in columns.items()}
    rows = []
    for _ in range(length):
        obj = {name: next(stream) for name, stream in streams.items()}
        if t == 'DataManifest':
            # Seven single-element rows, or the empty input for decoding only.
            layout = obj['shard_plan']
            source = obj['sources'][0]
            width = 4 if layout['representation'] == ['U32'] else 2
            n = 0
            for shard in obj['shards']:
                count = min(layout['max_elements'], 7 - n)
                spans = []
                for offset in range(count):
                    occurrence = dict(revision=source['revision'], split=source['split'], ordinal=n)
                    spans.append(dict(occurrence=occurrence, raw_start=n * width, raw_end=(n + 1) * width,
                                      record_offset=0, shard_offset=offset, length=1))
                    n += 1
                shard.update(representation=layout['representation'], elements=count, spans=spans)
            if not obj['shards']:
                obj['validation'] = dict(obj['validation'], accepted=0, framed=0)
        if t == 'ManifestSpec':
            obj['tolerance'] = dict(numerator=0, denominator=1)
            for source in obj['sources']:
                if source['purposes']:
                    source['purposes'] = ['evaluation', 'training']
            for transform in obj['transforms']:
                transform['version'] = 'csv→numeric/1'
        if t == 'Validation':
            dirty = bool(obj['reasons'])
            obj.update(framed=10 if dirty else 7, accepted=7, rejected=int(dirty),
                       quarantined=2 if dirty else 0, tolerance=dict(numerator=1, denominator=3))
        if t == 'Program':
            obj['schedule_id'] = '0x' + identity('Arithmetic', obj['arithmetic'], hashes)
        rows.append(obj)
    if t == 'Program':
        for key in ('placement', 'maps'):
            copy = deepcopy(rows[0])
            copy[key]['target' if key == 'placement' else 'entry'] = '0x' + 'ab' * 32
            rows.append(copy)
    return rows


def recipe_samples(t, path):
    if t == 'Purpose':
        return [dict(text='training', id=1), dict(text='evaluation', id=2)]
    if t == 'Normalization':
        return [dict(transform='identity')]
    if t == 'NumericLayout':
        return [dict(dtype='f64', shape=shape) for shape in ([2, 3], [])]
    if t == 'DedupStats':
        return [dict(accepted=7, unique=5, repeats=2)]
    if t == 'ValidationReport':
        schema = scalar('digest', path)[0]
        reasons = [dict(disposition=[d], reason=r, count=1)
                   for d, names in [('Rejected', 'schema_reference field_count dtype shape'),
                                    ('Quarantined', 'invalid_utf8 field_count invalid_layout invalid_decimal non_finite')]
                   for r in names.split()]
        return [dict(ordered_schema=schema, framed=10, accepted=1, rejected=4, quarantined=5,
                     reasons=sorted(reasons, key=lambda v: encode('ReasonCount', v)), input_complete=True),
                dict(ordered_schema=schema, framed=1, accepted=1, rejected=0, quarantined=0,
                     reasons=[], input_complete=False)]
    if t == 'QuarantineShard':
        rows = []
        for n, raw in enumerate((b'\xff\n', b'\xc0\n')):
            occurrence = dict(revision=scalar('digest', path)[0], split='train', ordinal=n)
            rows.append(dict(occurrence=occurrence, raw_start=n * 2, raw_end=n * 2 + 2,
                             raw='0x' + raw.hex(), reason='invalid_utf8', disposition=['Quarantined']))
        return [dict(rows=rows), dict(rows=[])]
