"""Build complete raw numeric recipes and freeze the objects they reference."""
from itertools import groupby

import ids
from audit import read
from examples import encode
from recipe import wire
from schema import blake3


def make(spec):
    spec.update(blobs={}, families=ids.FAMILIES, manifests=[], manifest_specs=[], manifest_ids=[])
    # Raw numeric framing has one fixed shape. Preserve record order by
    # starting a new manifest at each change of shape.
    for length, group in groupby(enumerate(spec['lengths']), key=lambda item: item[1]):
        records = [b''.join((100*i+j+1).to_bytes(spec['width'], 'little') for j in range(length))
                   for i, _ in group]
        document(spec, records, length)


def document(spec, records, length):
    def put(record, **fields):
        return ids.contract(spec, record, fields)

    width, limit = spec['width'], spec['shard_limit']
    representation = 'U16' if width == 2 else 'U32'
    dtype = representation.lower()
    kind = ['Numeric', dict(dtype=dtype, shape=[length])]
    schema = put('OrderedSchema', kind=kind)
    norm = put('Normalization', transform='identity')
    source = b''.join(records)
    revision = ids.store(spec, source)
    licence = ids.store(spec, b'synthetic licence')
    origin = dict(revision=revision, split='train', content=revision, licence=licence,
                  purposes=['training'], locality=ids.store(spec, b'local'))
    count = len(records)
    rows = [dict(revision=revision, split='train', ordinal=i) for i in range(count)]
    plan = dict(representation=[representation], max_elements=limit, parquet_profile=None)
    tolerance = dict(numerator=0, denominator=1)
    common = dict(sources=[origin], transforms=[], framing=put('Framing', kind=kind),
                  ordered_schema=schema, normalization=norm, shard_plan=plan,
                  supplied_order=put('SuppliedOrder', occurrences=rows))
    request = put('ManifestSpec', **common, tolerance=tolerance)
    spec['manifest_specs'].append(request[2:])

    counts = dict(framed=count, accepted=count, rejected=0, quarantined=0, reasons=[])
    report = put('ValidationReport', ordered_schema=schema, input_complete=True, **counts)
    validation = dict(**counts, quarantine=None, completeness=['Complete'],
                      tolerance=tolerance, report=report)
    normalized = [ids.fields(b'numeric/1', dtype.encode(), wire('*u64', [length]), data)
                  for data in records]
    keys = ['0x' + blake3(row).hex() for row in normalized]
    unique = len(set(normalized))
    dedup = dict(parameters=put('DedupParams', normalization=norm, ordered_schema=schema),
                 normalized_keys=put('DuplicateKeys', keys=keys),
                 statistics=put('DedupStats', accepted=count, unique=unique, repeats=count-unique))

    shards = []
    fault = spec.get('fault') if not spec['manifests'] else None
    # Leave the plan intact and cut the first shard one token early.
    size_limit = limit-1 if fault == 'span_length' else limit
    for start in range(0, length*count, size_limit):
        end = min(start+size_limit, length*count)
        spans = []
        pos = start
        while pos < end:
            i, offset = divmod(pos, length)
            size = min(end-pos, length-offset)
            spans.append(dict(occurrence=rows[i], raw_start=i*length*width,
                              raw_end=(i+1)*length*width, record_offset=offset,
                              shard_offset=pos-start, length=size))
            pos += size
        shards.append(dict(content=ids.store(spec, source[start*width:end*width]),
                           representation=[representation], elements=end-start, spans=spans))
    doc = dict(**common, shards=shards, licence_set=[licence], validation=validation,
               dedup=dedup, bytes_per_unit=None, scored_bytes=None)
    if fault == 'span_gap':
        shards[1]['spans'][0]['record_offset'] += 1
    if fault in ('span_gap', 'span_length'):
        # Preserve malformed wire bytes without passing them through admission.
        ref = ids.store(spec, encode('DataManifest', doc))
    else:
        ref = put('DataManifest', **doc)
    spec['manifests'].append(doc)
    spec['manifest_ids'].append(ref[2:])


def population_id(spec, units):
    def key_of(row):
        return row['revision'], row['split'], row['ordinal']

    # Only accepted occurrences have spans. Read each once in supplied order.
    records = []
    for key, manifest in zip(spec['manifest_ids'], spec['manifests'], strict=True):
        accepted = {key_of(span['occurrence'])
                    for shard in manifest['shards'] for span in shard['spans']}
        raw = bytes.fromhex(spec['blobs'][manifest['supplied_order'][2:]])
        order = read('SuppliedOrder', raw, set(), 'SuppliedOrder')
        for row in order['occurrences']:
            if key_of(row) in accepted:
                records.append(dict(manifest='0x' + key, occurrence=row))
    entries = [dict(records[u['record']], start=u['start']) for u in units]
    return ids.contract(spec, '*PopulationEntry', entries)[2:]


def component(spec, table):
    key = ids.contract(spec, '*u64', table)
    identity = ids.contract(spec, 'ComponentIds',
                            dict(population='0x'+spec['population_id'], index_table=key))
    return dict(identity=identity[2:], index_table=key[2:], units=len(table))
