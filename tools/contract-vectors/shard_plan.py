"""Check shard plans against declared types, ordered rows and proposed cuts."""
from copy import deepcopy
from math import prod

from audit import read, require
from examples import encode, plan
from recipe import IDENTITY, TEXT, blob, case, numeric, occurrence, schema_bytes, wire
from schema import parquet_id
from shards import span


def profiles(negative):
    # Reuse the existing one-field changes, including both uses of the group size.
    for row in negative:
        if row['record'] != 'ParquetProfile' or not row['id'].endswith(('.literal', '.digit', '.invalid')):
            continue
        changed = blob(bytes.fromhex(row['hex']))
        require(changed != parquet_id(), row['id'])
        layout = dict(plan('Parquet', 7), parquet_profile=changed)
        raw = encode('ShardPlan', layout)
        try:
            read('ShardPlan', raw, set(), 'ShardPlan')
        except ValueError as error:
            require(str(error) == 'WrongParquetProfile', row['id'])
        else:
            raise ValueError(row['id'])
        yield case('profile_' + row['id'].split('.', 2)[2], 'profile',
                   dict(profile_source=row['id'], plan_hex=raw.hex()), 'WrongParquetProfile')


def records(lengths, width=None):
    """Accepted rows in supplied order. Text ranges include the LF."""
    rows = []
    start = 0
    for n, length in enumerate(lengths):
        end = start + (length * width if width else length + 1)
        rows.append(dict(occurrence=occurrence(n), raw_start=start, raw_end=end, length=length))
        start = end
    return rows


def proposed(layout, rows, cuts):
    # Each pair names a row and how much of it to take. Keep these choices
    # separate from the reader that checks the cuts against max_elements.
    shards = []
    offsets = [0] * len(rows)
    for fragments in cuts:
        items = []
        cursor = 0
        for index, length in fragments:
            row = rows[index]
            items.append(span(row['occurrence']['ordinal'], row['raw_start'], row['raw_end'],
                              offsets[index], cursor, length))
            offsets[index] += length
            cursor += length
        shards.append(dict(content=blob(b'opaque shard ' + encode('*RecordSpan', items)),
                           representation=layout['representation'], elements=cursor, spans=items))
    return shards


def documents(layout, schema, rows, shards):
    source = dict(revision=occurrence(0)['revision'], split='train', content=blob(b'source'),
                  licence=blob(b'licence'), purposes=['training'], locality=blob(b'local'))
    order = wire('SuppliedOrder', dict(occurrences=[r['occurrence'] for r in rows]))
    schema_id = blob(schema_bytes(schema))
    framing = TEXT if schema[0] == 'Text' else schema
    common = dict(sources=[source], transforms=[], framing=blob(wire('Framing', dict(kind=framing))),
                  ordered_schema=schema_id, normalization=blob(IDENTITY),
                  supplied_order=blob(order), shard_plan=layout)
    tolerance = dict(numerator=0, denominator=1)
    validation = dict(framed=len(rows), accepted=len(rows), rejected=0, quarantined=0, reasons=[],
                      quarantine=None, completeness=['Complete'], tolerance=tolerance, report=blob(b'report'))
    dedup = dict(parameters=blob(b'parameters'), normalized_keys=blob(b'keys'), statistics=blob(b'stats'))
    manifest = dict(common, shards=shards, licence_set=[source['licence']], validation=validation,
                    dedup=dedup, bytes_per_unit=None, scored_bytes=None)
    return dict(common, tolerance=tolerance), manifest


def admit(spec, manifest, schema, rows):
    layout = spec['shard_plan']
    require(encode('ShardPlan', layout) == encode('ShardPlan', manifest['shard_plan']), 'ShardPlanMismatch')
    kind, = layout['representation']
    if kind != 'Parquet':
        require(schema[0] == 'Numeric', 'RecordNeedsParquet')
        require(schema[1]['dtype'] == kind.lower(), 'TokenDtypeMismatch')
        require(all(r['length'] == prod(schema[1]['shape']) for r in rows), 'TokenCountMismatch')
    actual = []
    for shard in manifest['shards']:
        for item in shard['spans']:
            if item['record_offset'] == 0:
                actual.append({k: item[k] for k in ('occurrence', 'raw_start', 'raw_end', 'length')})
            else:
                actual[-1]['length'] += item['length']
    require(len(actual) == len(rows), 'WrongRowOrder')
    for a, b in zip(actual, rows):
        require(a['occurrence'] == b['occurrence'], 'WrongRowOrder')
        require((a['raw_start'], a['raw_end']) == (b['raw_start'], b['raw_end']), 'WrongRawRange')
        require(a['length'] == b['length'], 'RowLengthMismatch')


def example(name, result, spec, manifest, schema, rows):
    inputs = dict(spec_hex=encode('ManifestSpec', spec).hex(), manifest_hex=encode('DataManifest', manifest).hex(),
                  ordered_schema_hex=schema_bytes(schema).hex(), rows=rows)
    stage = 'decode'
    try:
        left = read('ManifestSpec', bytes.fromhex(inputs['spec_hex']), set(), 'ManifestSpec')
        right = read('DataManifest', bytes.fromhex(inputs['manifest_hex']), set(), 'DataManifest')
        stage = 'admission'
        admit(left, right, schema, rows)
    except ValueError as error:
        require(str(error) == result, f'{name}: expected {result}, got {error}')
    else:
        require(result == 'Accepted', 'accepted ' + name)
    return case(name, 'shard_plan', inputs, result, stage=stage)


def comparisons():
    for kind, schema, width, changes in [
        ('U16', numeric(2, 'u16'), 2, [
            ('equal', {}, 'Accepted'),
            ('limit', dict(max_elements=3), 'ShardPlanMismatch'),
            ('representation', dict(representation=['U32']), 'ShardPlanMismatch'),
            ('unexpected_profile', dict(parquet_profile=parquet_id()), 'UnexpectedParquetProfile'),
        ]),
        ('Parquet', ['Text'], None, [
            ('wrong_profile', dict(parquet_profile=blob(b'other')), 'WrongParquetProfile'),
            ('missing_profile', dict(parquet_profile=None), 'MissingParquetProfile'),
        ]),
    ]:
        layout = plan(kind, 4)
        rows = records([2], width)
        spec, manifest = documents(layout, schema, rows, proposed(layout, rows, [[(0, 2)]]))
        for name, change, result in changes:
            other = dict(layout, **change)
            require({k for k in layout if layout[k] != other[k]} == set(change), name)
            yield example('compare_' + name, result, dict(spec, shard_plan=other), manifest, schema, rows)


def cuts():
    text = ['Text']
    for name, kind, limit, schema, lengths, parts, outcome in [
        ('at_end', 'U32', 2, numeric(2, 'u32'), [2, 2], [[(0, 2)], [(1, 2)]], 'Accepted'),
        ('inside', 'Parquet', 3, text, [2, 3], [[(0, 2), (1, 1)], [(1, 2)]], 'Accepted'),
        ('one', 'U16', 1, numeric(3, 'u16'), [3], [[(0, 1)], [(0, 1)], [(0, 1)]], 'Accepted'),
        ('wrong_dtype', 'U16', 4, numeric(2, 'u32'), [2], [[(0, 2)]], 'TokenDtypeMismatch'),
        ('wrong_count', 'U32', 4, numeric(3, 'u32'), [2], [[(0, 2)]], 'TokenCountMismatch'),
        ('text_u16', 'U16', 4, text, [2], [[(0, 2)]], 'RecordNeedsParquet'),
        ('text_u32', 'U32', 4, text, [2], [[(0, 2)]], 'RecordNeedsParquet'),
        ('empty_after_full', 'Parquet', 2, text, [2, 0], [[(0, 2)], [(1, 0)]], 'Accepted'),
        ('empty_kept', 'Parquet', 2, text, [2, 0], [[(0, 2), (1, 0)]], 'WrongShardCut'),
        ('full_last', 'Parquet', 2, text, [2], [[(0, 2)]], 'Accepted'),
        ('extra_shard', 'Parquet', 2, text, [2], [[(0, 2)], []], 'ShardWithoutSpans'),
        ('leading_empty', 'Parquet', 2, text, [0, 0, 1], [[(0, 0), (1, 0), (2, 1)]], 'Accepted'),
        ('only_empty', 'Parquet', 2, text, [0], [[(0, 0)]], 'Accepted'),
        ('no_spans', 'Parquet', 2, text, [0], [[]], 'ShardWithoutSpans'),
        ('early', 'Parquet', 3, text, [4], [[(0, 2)], [(0, 2)]], 'WrongShardCut'),
        ('past_limit', 'Parquet', 3, text, [4], [[(0, 4)]], 'WrongShardCut'),
        ('split_in_shard', 'Parquet', 3, text, [2], [[(0, 1), (0, 1)]], 'WrongShardCut'),
    ]:
        layout = plan(kind, limit)
        width = {'u16': 2, 'u32': 4}[schema[1]['dtype']] if schema[0] == 'Numeric' else None
        rows = records(lengths, width)
        shards = proposed(layout, rows, parts)
        spec, manifest = documents(layout, schema, rows, shards)
        yield example(name, outcome, spec, manifest, schema, rows)


def span_changes():
    layout = plan('Parquet', 3)
    schema = ['Text']
    rows = records([3, 2])[::-1]
    shards = proposed(layout, rows, [[(0, 2), (1, 1)], [(1, 2)]])
    spec, manifest = documents(layout, schema, rows, shards)
    yield example('supplied_order', 'Accepted', spec, manifest, schema, rows)
    for name, reason, target, change in [
        ('representation', 'ShardRepresentationMismatch', 'shard', dict(representation=['U16'])),
        ('reported_size', 'ShardSizeMismatch', 'shard', dict(elements=1)),
        ('shard_gap', 'ShardOffsetMismatch', 'span', dict(shard_offset=1)),
        ('record_overlap', 'RecordOffsetMismatch', 'span', dict(record_offset=0)),
        ('range_across_cut', 'WrongRawRange', 'span', dict(raw_end=3)),
        ('accepted_count', 'AcceptedCountMismatch', 'validation', dict(accepted=3, framed=3)),
    ]:
        candidate = deepcopy(manifest)
        last = candidate['shards'][-1]
        targets = dict(shard=last, span=last['spans'][0], validation=candidate['validation'])
        targets[target].update(change)
        yield example(name, reason, spec, candidate, schema, rows)

    # A valid set of cuts can still describe the wrong rows.
    for name, reason, proposed_rows in [
        ('sorted_by_ordinal', 'WrongRowOrder', rows[::-1]),
        ('other_range', 'WrongRawRange', [dict(rows[0], raw_end=6), rows[1]]),
        ('other_length', 'RowLengthMismatch', [dict(rows[0], length=1), rows[1]]),
    ]:
        yield example(name, reason, spec, manifest, schema, proposed_rows)

    for name, parts, lengths, reason in [
        ('repeated', [(0, 1), (1, 1), (0, 1)], [2, 1], 'RepeatedRow'),
        ('empty_split', [(0, 0), (0, 0)], [0], 'EmptyRowSplit'),
    ]:
        rows = records(lengths)
        shards = proposed(layout, rows, [parts])
        spec, manifest = documents(layout, schema, rows, shards)
        yield example(name, reason, spec, manifest, schema, rows)


def shard_plans(negative):
    empty, = proposed(plan('Parquet', 2), [], [[]])
    yield case('bare_empty_shard', 'bare_shard', dict(shard_hex=wire('Shard', empty).hex()),
               'Accepted', shard=empty)
    yield from profiles(negative)
    yield from comparisons()
    yield from cuts()
    yield from span_changes()
