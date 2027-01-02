"""Bare shard objects, eligibility, component identity and decoded payloads."""
from copy import deepcopy
from struct import pack

from audit import read, require
from recipe import blob, case, occurrence, wire
from schema import LITERALS, frame


def objects():
    # Supplied order is deliberately different from ordinal order.
    a, b = blob(b'manifest A'), blob(b'manifest B')
    first = dict(manifest=a, occurrence=occurrence(3), start=0)
    second = dict(first, start=256)
    third = dict(first, occurrence=occurrence(0))
    last = dict(first, manifest=b, occurrence=occurrence(1))
    entries = [first, second, third, last]
    population_ids = set()
    for name, population in [('empty', []), ('one', [first]), ('several', entries),
                             ('other_order', [last, first, second, third])]:
        raw = wire('*PopulationEntry', population)
        require(blob(raw) not in population_ids, name)
        population_ids.add(blob(raw))
        yield case('population_' + name, 'population', dict(entries=population),
                   'Accepted', population_hex=raw.hex(), population_id=blob(raw))

    # Check against frozen whole-record order, separate from encoding a list.
    order = [dict(occurrence=occurrence(n), disposition=d) for n, d in
             [(3, 'Accepted'), (1, 'Rejected'), (2, 'Quarantined'), (0, 'Accepted')]]
    for name, population in [('supplied', [first, third]), ('sorted', [third, first]),
                             ('rejected', [first, dict(first, occurrence=occurrence(1)), third]),
                             ('quarantined', [first, dict(first, occurrence=occurrence(2)), third]),
                             ('nonzero_start', [second, third])]:
        inputs = dict(manifest=a, order=order, population_hex=wire('*PopulationEntry', population).hex())
        yield case('whole_' + name, 'whole_records', inputs, 'Accepted' if name == 'supplied' else 'Refused')

    baseline = None
    for name, population, indices in [('base', entries, [0, 2]),
                                      ('population', [first, dict(second, start=257), third, last], [0, 2]),
                                      ('table', entries, [0, 3])]:
        pop = wire('*PopulationEntry', population)
        table = wire('*u64', indices)
        ids = dict(population=blob(pop), index_table=blob(table))
        raw = wire('ComponentIds', ids)
        require(raw == frame([bytes.fromhex(ids[k][2:]) for k in ('population', 'index_table')]), name)
        expected = dict(population_hex=pop.hex(), population_id=ids['population'], table_hex=table.hex(),
                        table_id=ids['index_table'], component_hex=raw.hex(), component_id=blob(raw))
        if baseline is None:
            baseline = expected
        else:
            require({k for k in expected if expected[k] != baseline[k]} ==
                    {name + '_hex', name + '_id', 'component_hex', 'component_id'}, name)
        yield case('component_' + name, 'component', dict(entries=population, indices=indices),
                   'Accepted', **expected)

    # Wrong framing of bare objects cannot be repaired by an outer version or list.
    entry = wire('PopulationEntry', first)
    for name, kind, data, reason in [
        ('wrapped', '*PopulationEntry', frame([wire('*PopulationEntry', entries)]), 'field count'),
        ('short_start', '*PopulationEntry', frame([frame([bytes.fromhex(a[2:]),
            wire('Occurrence', first['occurrence']), bytes(7)])]), 'width'),
        ('short_index', '*u64', frame([bytes(4)]), 'width'),
        ('versioned', 'ComponentIds', frame([b'ComponentIds@1', bytes(32), bytes(32)]), 'field count'),
        ('short_digest', 'ComponentIds', frame([bytes(31), bytes(32)]), 'width'),
        ('trailing', '*PopulationEntry', frame([entry]) + b'\0', 'trailing byte'),
    ]:
        try:
            read(kind, data, set(), kind)
        except ValueError as error:
            require(str(error) == reason, name)
        else:
            raise ValueError(name)
        yield case('bare_' + name, 'decode', dict(type=kind, hex=data.hex()), 'Refused', reason=reason)


def tables():
    for name, size, indices, weight, result in [
        ('one', 1, [0], 1, 'Accepted'),
        ('numeric_order', 257, [0, 1, 255, 256], 1, 'Accepted'),
        ('equal', 4, [0, 2, 2], 1, 'IndexOutOfOrder'),
        ('decreasing', 257, [256, 255], 1, 'IndexOutOfOrder'),
        ('at_end', 4, [0, 4], 1, 'IndexOutsidePopulation'),
        ('above_end', 4, [2**64 - 1], 1, 'IndexOutsidePopulation'),
        ('empty_zero', 4, [], 0, 'Accepted'),
        ('empty_positive', 4, [], 1, 'Refused'),
    ]:
        raw = wire('*u64', indices)
        require(raw == frame(pack('<Q', n) for n in indices), name)
        actual = 'Accepted'
        if any(n >= size for n in indices):
            actual = 'IndexOutsidePopulation'
        elif any(a >= b for a, b in zip(indices, indices[1:])):
            actual = 'IndexOutOfOrder'
        elif not indices and weight:
            actual = 'Refused'
        require(actual == result, name)
        inputs = dict(population_size=size, indices=indices, weight=weight, table_hex=raw.hex())
        yield case('table_' + name, 'table', inputs, result, table_id=blob(raw))


def span(n, start, end, record_offset, shard_offset, length):
    return dict(occurrence=occurrence(n), raw_start=start, raw_end=end, record_offset=record_offset,
                shard_offset=shard_offset, length=length)


def check_spans(records, shards):
    """Walk the decoded column and accepted records independently of the cuts."""
    group_rows = int(LITERALS['ParquetGroupRows'])
    n = offset = 0
    for shard in shards:
        cursor = 0
        groups = shard['groups']
        for index, group in enumerate(groups):
            count = len(group['spans'])
            if not 0 < count <= group_rows or (index + 1 < len(groups) and count != group_rows):
                return False
            if len(group['fragment_hex']) != count:
                return False
            for value, item in zip(group['fragment_hex'], group['spans']):
                if n >= len(records):
                    return False
                row = records[n]
                data = bytes.fromhex(row['normalized_hex'])
                part = bytes.fromhex(value)
                if item != span(n, row['raw_start'], row['raw_end'], offset, cursor, len(part)):
                    return False
                if part != data[offset:offset + len(part)] or (data and not part):
                    return False
                cursor += len(part)
                offset += len(part)
                if offset == len(data):
                    n += 1
                    offset = 0
        if cursor != shard['elements']:
            return False
    return n == len(records) and offset == 0


def small():
    # CRLF, an empty row, and an unterminated row. The first row contains
    # three characters but four bytes. The two shards split that row.
    source = 'éab\r\n\nz'.encode()
    records = [dict(occurrence=occurrence(n), raw_start=i, raw_end=j, normalized_hex=payload.hex())
               for n, (i, j, payload) in enumerate([(0, 6, 'éab'.encode()), (6, 7, b''), (7, 8, b'z')])]
    for row in records:
        raw = source[row['raw_start']:row['raw_end']]
        require(raw.rstrip(b'\r\n').hex() == row['normalized_hex'], 'text fixture')

    def shard(elements, fragments, spans):
        wire('*RecordSpan', spans)
        return dict(elements=elements, groups=[dict(fragment_hex=fragments, spans=spans)])

    empty = span(1, 6, 7, 0, 4, 0)
    final = span(2, 7, 8, 0, 4, 1)
    whole = [shard(5, ['c3a96162', '', '7a'], [span(0, 0, 6, 0, 0, 4), empty, final])]
    split = [shard(2, ['c3a9'], [span(0, 0, 6, 0, 0, 2)]),
             shard(3, ['6162', '', '7a'], [span(0, 0, 6, 2, 0, 2),
                                          dict(empty, shard_offset=2), dict(final, shard_offset=2)])]
    for name, cuts, shards in [('whole', [[4, 0, 1]], whole), ('split', [[2], [2, 0, 1]], split)]:
        inputs = dict(source_hex=source.hex(), records=records, lengths_by_shard=cuts)
        require(check_spans(records, shards), name)
        yield case('parquet_' + name, 'parquet', inputs, 'Accepted', shards=shards)

    for name, index, field, value in [
        ('gap', 2, 'shard_offset', 3), ('overlap', 2, 'shard_offset', 1),
        ('record_reset', 0, 'record_offset', 0), ('shard_carry', 0, 'shard_offset', 2),
        ('length', 0, 'length', 1), ('overflow', 0, 'length', 2**64 - 1),
        ('raw_range', 0, 'raw_end', 4), ('occurrence', 0, 'occurrence', occurrence(1)),
        ('elements', 0, None, 4), ('value', 0, None, '6163'), ('missing_empty', 1, None, None),
    ]:
        candidate = deepcopy(split)
        group = candidate[1]['groups'][0]
        if field:
            group['spans'][index][field] = value
        elif name == 'elements':
            candidate[1]['elements'] = value
        elif name == 'value':
            group['fragment_hex'][index] = value
        else:
            del group['spans'][index], group['fragment_hex'][index]
        require(not check_spans(records, candidate), name)
        yield case('span_' + name, 'validate_spans', dict(records=records, shards=candidate), 'Refused')

    # Only the last group may be short. Keep every value and span intact.
    group, = whole[0]['groups']
    groups = [{key: values[:1] for key, values in group.items()},
              {key: values[1:] for key, values in group.items()}]
    require([len(g['spans']) for g in groups] == [1, 2], 'short non-final group')
    candidate = [dict(whole[0], groups=groups)]
    require(not check_spans(records, candidate), 'short non-final group')
    yield case('span_short_nonfinal_group', 'validate_spans', dict(records=records, shards=candidate), 'Refused')


def boundaries():
    # One long record. The last fragment is a single byte in either case.
    for count, sizes in [(65536, [65536]), (65537, [65536, 1])]:
        elements = 2 * (count - 1) + 1
        inputs = dict(occurrence=occurrence(0), repeat=count - 1, fragment_hex='c3a9',
                      last_hex='21', delimiter_hex='0d0a')
        groups = []
        first = 0

        def at(i):
            return span(0, 0, elements + 2, 2 * i, 2 * i, 1 if i == count - 1 else 2)

        for size in sizes:
            groups.append(dict(count=size, first=at(first), last=at(first + size - 1)))
            first += size
        require(first == count and groups[-1]['last']['shard_offset'] + 1 == elements, count)
        yield case(f'parquet_{count}', 'groups', inputs, 'Accepted', elements=elements, groups=groups)


def tokens():
    for kind, fmt, words in [('U16', 'H', [256, 65535, 7]), ('U32', 'I', [65536, 2**32 - 1, 7])]:
        raw = pack('<3' + fmt, *words)
        spans = [span(0, 0, 5, 0, 0, 2), span(1, 5, 7, 0, 2, 1)]
        shard = dict(content=blob(raw), representation=[kind], elements=3, spans=spans)
        inputs = dict(tokens=[words[:2], words[2:]], raw_ranges=[[0, 5], [5, 7]])
        yield case(kind, 'tokens', inputs, 'Accepted', payload_hex=raw.hex(), shard=shard,
                   shard_hex=wire('Shard', shard).hex())
        for name, elements in [('bytes', len(raw)), ('overflow', 2**64 // (len(raw) // 3) + 3)]:
            candidate = dict(shard, elements=elements)
            yield case(f'{kind}_{name}', 'token_count', dict(payload_hex=raw.hex(),
                       shard_hex=wire('Shard', candidate).hex()), 'Refused')


def shards():
    yield from objects()
    yield from tables()
    yield from small()
    yield from boundaries()
    yield from tokens()
