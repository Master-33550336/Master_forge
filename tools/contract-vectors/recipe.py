"""Independent examples for the checks after decoding a data recipe."""
from copy import deepcopy
from fractions import Fraction
import struct

from audit import read, require
from examples import encode, plan
from schema import blake3, frame


def wire(t, value):
    data = encode(t, value)
    require(read(t, data, set(), t) == value, t)
    return data


def blob(data):
    # Two length-prefixed byte strings, without a tuple count.
    tag = b'mf-object/1 blob'
    return '0x' + blake3(struct.pack('<Q', len(tag)) + tag + struct.pack('<Q', len(data)) + data).hex()


def case(name, check, inputs, disposition, **expected):
    return dict(case=name, check=check, inputs=inputs, disposition=disposition, expected=expected)


def numeric(size, dtype='f64'):
    return ['Numeric', dict(dtype=dtype, shape=[size])]


HEADER = ('"fixed acidity";"volatile acidity";"citric acid";"residual sugar";"chlorides";'
          '"free sulfur dioxide";"total sulfur dioxide";"density";"pH";"sulphates";"alcohol";"quality"')
CELLS = HEADER.split(';')
CSV = 'csv→numeric/1'
TEXT = ['TextLines', None]
FIELDS = ['Fields', ['line', 'note']]
IDENTITY = wire('Normalization', dict(transform='identity'))
REVISION = blob(b'revision A')


def occurrence(n):
    return dict(revision=REVISION, split='train', ordinal=n)


def schema_bytes(kind):
    return wire('OrderedSchema', dict(kind=kind))


def recipe_inputs(framing, transform, schema):
    return dict(framing_hex=wire('Framing', dict(kind=framing)).hex(), transform=transform,
                ordered_schema_hex=schema_bytes(schema).hex(), normalization_hex=IDENTITY.hex())


def pairs():
    structured = ['Structured', blob(schema_bytes(FIELDS))]
    for label, framing, plain, csv in [
        ('lines', TEXT, 'Text', None),
        ('header', ['TextLines', CELLS], None, 'Numeric'),
        ('raw', numeric(12), 'Numeric', None),
        ('structured', structured, 'Fields', None),
    ]:
        for transform, allowed in [(None, plain), (CSV, csv)]:
            for schema in (['Text'], numeric(12), FIELDS):
                name = '_'.join([label, 'csv' if transform else 'plain', schema[0]])
                yield case(name, 'pair', recipe_inputs(framing, transform, schema),
                           'Accepted' if allowed == schema[0] else 'Refused')
    for label, other in [('dtype', numeric(12, 'f32')), ('shape', numeric(11))]:
        yield case('raw_wrong_' + label, 'pair', recipe_inputs(numeric(12), None, other), 'Refused')


def orders():
    rows = [occurrence(n) for n in (2, 0, 1)]
    a, b, c = rows
    for name, items in [
        ('complete', rows), ('gap', [a, b]), ('unknown_split', [a, b, dict(c, split='test')]),
        ('unknown_source', [a, b, dict(c, revision=blob(b'other'))]), ('unframed', [a, b, c, occurrence(3)]),
    ]:
        raw = wire('SuppliedOrder', dict(occurrences=items))
        inputs = dict(revision=REVISION, split='train', framed=3, supplied_order_hex=raw.hex())
        valid = {r['ordinal'] for r in items} == set(range(3)) and all(
            r['revision'] == REVISION and r['split'] == 'train' for r in items)
        require(valid == (name == 'complete'), name)
        yield case('order_' + name, 'order', inputs, 'Accepted' if valid else 'Refused')


def tolerance():
    # The two large products in the second case differ by just one.
    total = 2**64 - 2
    q = total - 1
    for name, framed, quarantined, num, den, usable in [
        ('equal', total, q, q, total, True), ('over', total, q, q - 1, q, False),
        ('default_clean', 1, 0, 0, 1, True), ('default_dirty', 2, 1, 0, 1, False),
    ]:
        left, right = quarantined * den, num * framed
        require((left <= right) == usable and max(left, right) < 2**128, name)
        require(name != 'over' or left == right + 1, name)
        inputs = dict(framed=framed, quarantined=quarantined, numerator=num, denominator=den)
        yield case('tolerance_' + name, 'tolerance', inputs, 'Usable' if usable else 'Unusable',
                   left=left, right=right)


def structured_row(line, note):
    return frame([b'fields/1', bytes.fromhex(blob(schema_bytes(FIELDS))[2:]),
                  wire('*?bytes', [line, note])])


def evidence(note):
    raw = structured_row('0x41', note)
    schema = blob(schema_bytes(FIELDS))
    framing = wire('Framing', dict(kind=['Structured', schema]))
    order = wire('SuppliedOrder', dict(occurrences=[occurrence(0)]))
    licence = blob(b'synthetic licence')
    source = dict(revision=REVISION, split='train', content=blob(raw), licence=licence,
                  purposes=['training'], locality=blob(b'local'))
    common = dict(sources=[source], transforms=[], framing=blob(framing), ordered_schema=schema,
                  normalization=blob(IDENTITY), supplied_order=blob(order))
    default = dict(numerator=0, denominator=1)
    spec = dict(common, tolerance=default, shard_plan=plan('Parquet', 256))
    params = wire('DedupParams', dict(normalization=blob(IDENTITY), ordered_schema=schema))
    key = blake3(raw).hex()
    keys = wire('DuplicateKeys', dict(keys=['0x' + key]))
    stats = wire('DedupStats', dict(accepted=1, unique=1, repeats=0))
    counts = dict(framed=1, accepted=1, rejected=0, quarantined=0, reasons=[])
    report = wire('ValidationReport', dict(counts, ordered_schema=schema, input_complete=True))
    validation = dict(counts, quarantine=None, completeness=['Complete'], tolerance=default, report=blob(report))
    dedup = dict(parameters=blob(params), normalized_keys=blob(keys), statistics=blob(stats))
    span = dict(occurrence=occurrence(0), raw_start=0, raw_end=len(raw), record_offset=0,
                shard_offset=0, length=len(raw))
    shard = dict(content=blob(b'opaque shard ' + raw), representation=['Parquet'], elements=len(raw), spans=[span])
    manifest = dict(common, shards=[shard], licence_set=[licence], dedup=dedup, validation=validation,
                    shard_plan=spec['shard_plan'],
                    bytes_per_unit=None, scored_bytes=None)
    encoded = wire('DataManifest', manifest)
    return spec, manifest, dict(normalized_hex=raw.hex(), duplicate_key=key, duplicate_keys_hex=keys.hex(),
                               manifest_hex=encoded.hex(), manifest_id=blob(encoded)[2:])


def manifests():
    spec, baseline, original = evidence(None)
    for name, note, outside in [('outside', None, 'blue'), ('inside', '0x', 'red')]:
        _, _, result = evidence(note)
        for field in ('duplicate_key', 'manifest_id'):
            require((original[field] == result[field]) == (name == 'outside'), name)
        inputs = dict(ordered_schema_hex=schema_bytes(FIELDS).hex(), line='0x41',
                      before=dict(note=None, color='red'),
                      after=dict(note=note, color=outside))
        yield case('metadata_' + name, 'metadata', inputs, 'Unchanged' if name == 'outside' else 'Changed',
                   before=original, after=result)
    duplicate = dict(spec, sources=spec['sources'] * 2)
    yield case('duplicate_source', 'sources', dict(spec_hex=wire('ManifestSpec', duplicate).hex()), 'Refused')
    # Plan differences have their own cases with named errors.
    for field in [None, *(k for k in spec if k != 'shard_plan')]:
        manifest = deepcopy(baseline)
        if field == 'tolerance':
            manifest['validation']['tolerance'] = dict(numerator=0, denominator=2)
        elif field == 'sources':
            manifest['sources'][0]['split'] = 'test'
        elif field == 'transforms':
            manifest[field] = [dict(version=CSV, implementation=blob(b'csv'), settings=blob(b'settings'),
                                    tokenizer_or_encoder=None)]
        elif field:
            manifest[field] = blob(b'different reference')
        actual = dict(manifest, tolerance=manifest['validation']['tolerance'])
        require([k for k in spec if spec[k] != actual[k]] == ([field] if field else []), field)
        inputs = dict(spec_hex=wire('ManifestSpec', spec).hex(), manifest_hex=wire('DataManifest', manifest).hex())
        yield case('manifest_' + (field or 'match'), 'manifest', inputs, 'Refused' if field else 'Accepted',
                   mismatch=field)


def source(name, framing, transform, schema, rows, header=b'', tail=b''):
    """Rows give exact raw spans, including delimiters, and their expected results."""
    inputs = recipe_inputs(framing, transform, schema)
    inputs.update(revision=REVISION, split='train')
    data = header + b''.join(row[0] for row in rows) + tail
    inputs.update(source_hex=data.hex())
    expected, restricted, keys, skipped = [], [], [], []
    reasons = {}
    offset = len(header)
    for n, (raw, outcome, reason, normalized) in enumerate(rows):
        end = offset + len(raw)
        require(data[offset:end] == raw, name)
        result = dict(ordinal=n, raw_start=offset, raw_end=end, disposition=outcome)
        if normalized is not None:
            result['normalized_hex'] = normalized.hex()
        if outcome == 'Accepted':
            keys.append('0x' + blake3(normalized).hex())
        else:
            result['reason'] = reason
            skipped.append(n)
            reasons[outcome, reason] = reasons.get((outcome, reason), 0) + 1
            if outcome == 'Quarantined':
                restricted.append(dict(occurrence=occurrence(n), raw_start=offset, raw_end=end,
                                       raw='0x' + raw.hex(), disposition=[outcome], reason=reason))
        expected.append(result)
        offset = end
    counts = [dict(disposition=[d], reason=r, count=c) for (d, r), c in reasons.items()]
    report = dict(ordered_schema=blob(schema_bytes(schema)), framed=len(rows), accepted=len(keys),
                  quarantined=len(restricted), rejected=len(skipped) - len(restricted),
                  reasons=sorted(counts, key=lambda r: encode('ReasonCount', r)), input_complete=not tail)
    order = dict(occurrences=[occurrence(n) for n in range(len(rows))])
    evidence = dict(content=blob(data), rows=expected, skipped=skipped,
                    supplied_order_hex=wire('SuppliedOrder', order).hex(),
                    duplicate_keys_hex=wire('DuplicateKeys', dict(keys=keys)).hex(),
                    report_hex=wire('ValidationReport', report).hex())
    if restricted:
        evidence['quarantine_hex'] = wire('QuarantineShard', dict(rows=restricted)).hex()
    return case(name, 'source', inputs, 'Incomplete' if tail else 'Complete', **evidence)


def text_rows():
    for name, spans in [
        ('crlf', [(b'one\r\n', b'one')]),
        ('final_delimiter', [(b'one\n', b'one')]),
        ('two_delimiters', [(b'one\n', b'one'), (b'\n', b'')]),
        ('unterminated', [(b'one', b'one')]),
        ('tinyshakespeare_identity', [(b'GARDENER:\n', b'GARDENER:'), (b'We sow.\n', b'We sow.'),
                                      (b'\n', b''), (b'We sow.', b'We sow.')]),
    ]:
        rows = [(raw, 'Accepted', None, normalized) for raw, normalized in spans]
        yield source(name, TEXT, None, ['Text'], rows)
    yield source('lone_cr_mid_row', TEXT, None, ['Text'],
                 [(b'one\rtwo\n', 'Quarantined', 'lone_cr', None),
                  (b'next\n', 'Accepted', None, b'next')])
    yield source('lone_cr_end_of_input', TEXT, None, ['Text'],
                 [(b'one\r', 'Quarantined', 'lone_cr', None)])
    yield source('malformed_utf8', TEXT, None, ['Text'],
                 [(b'\xff\n', 'Quarantined', 'invalid_utf8', None),
                  (b'next\n', 'Accepted', None, b'next')])


# The fourth and tenth cells are exact halfway decimals, with opposite tie directions.
WINE = ('7.1;0.3;0.2;1.00000000000000011102230246251565404236316680908203125;-0;10;32;'
        '0.995;3.4;1.00000000000000033306690738754696212708950042724609375;12.25;6')
BITS = ('401c666666666666 3fd3333333333333 3fc999999999999a 3ff0000000000000 '
        '8000000000000000 4024000000000000 4040000000000000 3fefd70a3d70a3d7 '
        '400b333333333333 3ff0000000000002 4028800000000000 4018000000000000').split()


def numeric_row(bits):
    words = b''.join(bytes.fromhex(word)[::-1] for word in bits)
    return frame([b'numeric/1', b'f64', wire('*u64', [len(bits)]), words])


def wine_rows():
    for i, (cell, word) in enumerate(zip(WINE.split(';'), BITS, strict=True)):
        require(struct.pack('>d', float(cell)).hex() == word, cell)
        if i in (3, 9):
            require(Fraction(cell) == 1 + Fraction(1 if i == 3 else 3, 2**53), cell)
    framing = ['TextLines', CELLS]
    header = (HEADER + '\n').encode()
    row = (WINE + '\n').encode()
    for name, prefix in [('wrong', header.replace(b'pH', b'PH')), ('missing', b''),
                         ('unquoted', header.replace(b'"', b''))]:
        inputs = recipe_inputs(framing, CSV, numeric(12))
        inputs['source_hex'] = (prefix + row).hex()
        require(inputs['source_hex'] != (header + row).hex(), name)
        yield case('wine_header_' + name, 'source', inputs, 'Refused')
    good = (row, 'Accepted', None, numeric_row(BITS))
    yield source('wine_header_quoted', framing, CSV, numeric(12), [good], header)
    # Keep the decoded f64[12] row fixed. Check dtype before shape.
    for name, schema, reason in [
        ('wine_dtype', numeric(12, 'f32'), 'dtype'),
        ('wine_dtype_and_shape', numeric(11, 'f32'), 'dtype'),
        ('wine_declared_shape', numeric(11), 'shape'),
    ]:
        yield source(name, framing, CSV, schema, [(row, 'Rejected', reason, numeric_row(BITS))], header)
    short = (WINE.rsplit(';', 1)[0] + '\n').encode()
    for name, raw, reason in [
        ('quoted_cell', row.replace(b'7.1', b'"7.1"'), 'invalid_decimal'),
        ('empty', row.replace(b'7.1', b''), 'invalid_decimal'),
        ('malformed', row.replace(b'7.1', b'bad'), 'invalid_decimal'),
        ('non_finite', row.replace(b'7.1', b'NaN'), 'non_finite'),
        ('short_csv', short, 'field_count'),
    ]:
        yield source('wine_' + name, framing, CSV, numeric(12),
                     [(raw, 'Quarantined', reason, None)], header)
    # Eleven cells under eleven declared names decode. The schema still expects twelve.
    small = ['TextLines', CELLS[:-1]]
    prefix = (';'.join(CELLS[:-1]) + '\n').encode()
    bad_shape = (short, 'Rejected', 'shape', numeric_row(BITS[:-1]))
    yield source('wine_shape', small, CSV, numeric(12), [bad_shape], prefix)
    yield source('wine_mixed', small, CSV, numeric(12),
                 [(short.replace(b'7.1', b'bad'), 'Quarantined', 'invalid_decimal', None),
                  bad_shape], prefix)
    for width, outcome in [(12, 'Accepted'), (11, 'Rejected')]:
        inputs = dict(ordered_schema_hex=schema_bytes(numeric(12)).hex(),
                      numeric_hex=numeric_row(BITS[:width]).hex())
        yield case(f'wine_f64_{width}', 'decoded', inputs, outcome, f64_bits=BITS[:width],
                   reason='shape' if width == 11 else None)


def recipes():
    yield from pairs()
    yield from orders()
    yield from tolerance()
    yield from manifests()
    yield from text_rows()
    yield from wine_rows()
    signed = struct.pack('<Q', 1 << 63)
    yield source('partial_numeric', numeric(1), None, numeric(1),
                 [(signed, 'Accepted', None, numeric_row([BITS[4]]))], tail=signed[:-1])
    raw = structured_row('0x41', None)
    yield source('partial_structured', ['Structured', blob(schema_bytes(FIELDS))], None, FIELDS,
                 [(raw, 'Accepted', None, raw)], tail=raw[:-1])
