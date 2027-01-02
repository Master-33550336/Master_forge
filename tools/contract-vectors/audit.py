"""Read back complete records and audit the cases the bytes actually reach."""
import json
import math
import struct
import sys
from pathlib import Path

if __name__ == '__main__' and sys.flags.isolated:
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from schema import BASE, FIELDS, KINDS, LITERALS, PIN_REQUESTS, version, cases, parquet_id


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def fields(raw):
    require(len(raw) >= 8, 'short count')
    count, = struct.unpack_from('<Q', raw)
    require(count <= (len(raw) - 8) // 8, 'excessive count')
    offset = 8
    parts = []
    for _ in range(count):
        require(offset + 8 <= len(raw), 'short length')
        size, = struct.unpack_from('<Q', raw, offset)
        offset += 8
        require(size <= len(raw) - offset, 'impossible length')
        parts.append(raw[offset:offset + size])
        offset += size
    require(offset == len(raw), 'trailing byte')
    return parts


REASONS = {
    'Rejected': {'schema_reference', 'field_count', 'dtype', 'shape'},
    'Quarantined': {'invalid_utf8', 'lone_cr', 'field_count', 'invalid_layout', 'invalid_decimal', 'non_finite'},
}


def check_cuts(manifest):
    layout = manifest['shard_plan']
    limit = layout['max_elements']
    previous = None
    seen = set()
    for i, shard in enumerate(manifest['shards']):
        require(shard['representation'] == layout['representation'], 'ShardRepresentationMismatch')
        require(shard['spans'], 'ShardWithoutSpans')
        cursor = 0
        for span in shard['spans']:
            row = span['occurrence']
            key = (row['revision'], row['split'], row['ordinal'])
            bounds = span['raw_start'], span['raw_end']
            require(bounds[0] <= bounds[1], 'WrongRawRange')
            length = span['length']
            if key != previous:
                require(key not in seen, 'RepeatedRow')
                seen.add(key)
                previous, raw_range, offset = key, bounds, 0
            else:
                require(bounds == raw_range, 'WrongRawRange')
                require(offset and length, 'EmptyRowSplit')
                require(cursor == 0, 'WrongShardCut')
            require(span['shard_offset'] == cursor and cursor + length < 2**64, 'ShardOffsetMismatch')
            require(span['record_offset'] == offset and offset + length < 2**64, 'RecordOffsetMismatch')
            require(cursor < limit and cursor + length <= limit, 'WrongShardCut')
            cursor += length
            offset += length
        require(cursor == shard['elements'], 'ShardSizeMismatch')
        require(cursor == limit or i + 1 == len(manifest['shards']), 'WrongShardCut')
    require(len(seen) == manifest['validation']['accepted'], 'AcceptedCountMismatch')


def local_checks(t, v):
    if t == 'ShardPlan':
        require(v['max_elements'], 'ZeroShardLimit')
        profile = v['parquet_profile']
        if v['representation'] == ['Parquet']:
            require(profile is not None, 'MissingParquetProfile')
            require(profile == parquet_id(), 'WrongParquetProfile')
        else:
            require(profile is None, 'UnexpectedParquetProfile')
    if t == 'DataManifest':
        check_cuts(v)
    if t == 'Purpose':
        registry = {'training': 1, 'evaluation': 2}
        require(v['text'] in registry, 'unknown purpose text')
        require(v['id'] in registry.values(), 'unknown purpose id')
        require(registry[v['text']] == v['id'], 'purpose mismatch')
    if t == 'Normalization':
        require(v['transform'] == 'identity', 'unknown normalization')
    if t == 'DedupStats':
        require(v['unique'] + v['repeats'] == v['accepted'], 'dedup total')
    if t == 'SuppliedOrder':
        rows = v['occurrences']
        require(len({(r['revision'], r['split'], r['ordinal']) for r in rows}) == len(rows),
                'duplicate occurrence')
    if t == 'QuarantineRow':
        require(v['disposition'] == ['Quarantined'], 'quarantine disposition')
        require(v['reason'] in REASONS['Quarantined'], 'quarantine reason')
        require(v['raw_end'] - v['raw_start'] == len(bytes.fromhex(v['raw'][2:])), 'raw span')
    if t == 'ComparisonRequest':
        require(v['generator_version'] != 0, 'zero generator version')
        pairs = [(c['case'], c['repeat']) for c in v['cases']]
        require(pairs == sorted(set(pairs)), 'case order')
    if t == 'ComparisonWorkload':
        keys = [item['key'].encode() for item in v['population']]
        require(keys == sorted(set(keys)), 'population order')
    if t == 'CutManifest':
        end = 0
        for span in v['ranges']:
            require(span['start'] == end and span['end'] > end, 'range')
            end = span['end']
    if t == 'InputSlice':
        require(v['start'] < v['end'], 'slice')
    if t in ('Validation', 'ValidationReport'):
        require(v['accepted'] + v['rejected'] + v['quarantined'] == v['framed'], 'total')
        seen = set()
        totals = {'Rejected': 0, 'Quarantined': 0}
        for item in v['reasons']:
            disposition, = item['disposition']
            if t == 'ValidationReport':
                require(item['reason'] in REASONS[disposition], 'reason pair')
            key = disposition, item['reason']
            require(key not in seen, 'repeated reason')
            seen.add(key)
            totals[disposition] += item['count']
        for name, count in totals.items():
            require(count == v[name.lower()], 'disposition')
    if t == 'Validation':
        require(not v['quarantined'] or v['quarantine'] is not None, 'quarantine')
    if t in ('ManifestSpec', 'Validation'):
        f = v['tolerance']
        require(0 < f['denominator'] and f['numerator'] <= f['denominator'], 'fraction')


def read(t, raw, coverage, site):
    def child(kind, data, location=site):
        return read(kind, data, coverage, location)

    if t[0] in '*+%':
        items = fields(raw)
        require(items or t[0] != '+', 'empty required list')
        values = [child(t[1:], item) for item in items]
        if t[0] == '%':
            for a, b in zip(items, items[1:]):
                require(a != b, 'duplicate')
                require(a < b, 'descending')
        coverage.add((site, bool(items)))
        return values
    if t.startswith('?') or KINDS.get(t) == 'sum':
        require(len(raw) >= 4, 'short tag')
        tag, = struct.unpack_from('<I', raw)
        arms = cases(t)
        require(tag < len(arms), 'unknown tag')
        name, target = arms[tag]
        payload = fields(raw[4:])
        require(len(payload) == bool(target), 'payload count')
        if t.startswith('?'):
            coverage.add((site, bool(tag)))
            return child(target, payload[0]) if tag else None
        coverage.add((t, name))
        return [name, child(target, payload[0], (t, name))] if target else [name]
    if KINDS.get(t) in ('record', 'tuple'):
        parts = fields(raw)
        if KINDS[t] == 'record':
            require(parts and parts.pop(0) == version(t), 'version')
        require(len(parts) == len(FIELDS[t]), 'field count')
        obj = {k: child(kind, part, (t, k)) for (k, kind), part in zip(FIELDS[t], parts)}
        local_checks(t, obj)
        return obj
    if t in LITERALS:
        require(raw == LITERALS[t].encode(), 'literal')
        return LITERALS[t]
    if t == 'text':
        try:
            return raw.decode()
        except UnicodeDecodeError:
            raise ValueError('utf8') from None
    if t == 'bytes':
        return '0x' + raw.hex()
    width = dict(handle=16, uuid=16, digest=32, u32=4, bool=1, false=1).get(t, 8)
    require(len(raw) == width, 'width')
    if t in ('digest', 'uuid', 'handle'):
        return '0x' + raw.hex()
    if t in ('false', 'bool'):
        require(raw[0] <= int(t == 'bool'), 'bool')
        return bool(raw[0])
    value, = struct.unpack({'u32': '<I', 'u64': '<Q', 'i64': '<q', 'f64': '<d'}[t], raw)
    require(math.isfinite(value), 'finite')
    return value


def audit(positive, negative, encode):
    required = set()
    for t, entries in FIELDS.items():
        for name, kind in entries:
            if KINDS[t] == 'sum':
                required.add((t, name))
            if kind.startswith(('?', '*', '%', '+')):
                required.add(((t, name), True))
                if not kind.startswith('+'):
                    required.add(((t, name), False))
    coverage = set()
    for row in positive:
        t = row['record']
        raw = bytes.fromhex(row['hex'])
        actual = read(t, raw, coverage, t)
        require(encode(t, actual) == raw, row['id'])
        # Numeric equality alone would accept +0.0 for -0.0 and 1 for true.
        require(json.dumps(actual) == json.dumps(row['value']), row['id'])
    # Only a bare Shard tuple can carry an empty list of spans.
    empty, = [r for r in negative if r['id'] == 'DataManifest.local.no_spans']
    raw = fields(fields(bytes.fromhex(empty['hex']))[3])[-1]
    shard = read('Shard', raw, coverage, 'Shard')
    require(not shard['spans'] and encode('Shard', shard) == raw, 'empty span list')
    require(required <= coverage, f'uncovered fields or cases {required - coverage}')
    for row in negative:
        try:
            read(row['record'], bytes.fromhex(row['hex']), set(), row['record'])
        except ValueError as error:
            require(str(error) == row['reason'], f"{row['id']} rejected for {error}")
        else:
            raise ValueError(f"accepted {row['id']}")


def check_refusals(negative):
    labels = {row['id'] for row in negative}
    required = {'DataManifest.Quarantine.extra', 'DataManifest.Quarantine.short',
                'DataManifest.DataSource.split.utf8', 'DataManifest.DataSource.split.missing'}
    # Check each setting independently, including repeated literals and flags.
    for name, kind in FIELDS['ParquetProfile']:
        prefix = f'ParquetProfile.ParquetProfile.{name}.'
        if kind == 'false':
            required.update(prefix + error for error in ('short', 'long', 'invalid'))
        else:
            value = LITERALS[kind]
            if any(c.isalpha() for c in value):
                required.add(prefix + 'literal')
            if any(c.isdigit() for c in value):
                required.add(prefix + 'digit')
    required.update('ComparisonRequest.' + label for label in (
        'local.generator_zero', 'ComparisonRequest.cases.duplicate',
        'ComparisonRequest.cases.case_order', 'ComparisonRequest.cases.repeat_order',
        'ComparisonWorkload.population.duplicate', 'ComparisonWorkload.population.descending'))
    targets = set()
    for t, kind in KINDS.items():
        if kind == 'record':
            for error in ('version', 'missing', 'extra', 'short_length', 'count', 'length', 'trailing'):
                required.add(f'{t}.{t}.{error}')
        if kind == 'sum':
            targets.add((t, 'tag'))
            targets.update((t, 'payload' if k else 'bare') for _, k in FIELDS[t])
        for name, k in FIELDS.get(t, []):
            if t in PIN_REQUESTS:
                required.update(f'{t}.{t}.{name}.{error}' for error in ('short', 'long'))
            for error in {'%': ['duplicate', 'descending'], '?': ['tag', 'bare', 'payload'],
                          '+': ['empty']}.get(k[:1], []):
                targets.add((t + '.' + name, error))
    require(required <= labels, f'missing refusal tests {required - labels}')
    actual = {label.split('.', 1)[1] for label in labels}
    missing = {t + '.' + error for t, error in targets} - actual
    require(not missing, f'missing rejection tests {missing}')


if __name__ == '__main__':
    from examples import encode

    def rows(name):
        path = BASE / 'vectors' / (name + '.jsonl')
        return [json.loads(line) for line in path.read_bytes().splitlines()]

    positive, negative = rows('positive'), rows('negative')
    audit(positive, negative, encode)
    check_refusals(negative)
    print(f'{len(positive)} positive, {len(negative)} negative')
