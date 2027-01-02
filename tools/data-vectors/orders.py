"""Order record examples, boundary values and malformed inputs.

Input arrays are in field order. Sums use [tag] or [tag, payload]. Byte strings
are hex. For malformed wire data, input is null and encoded is the test input.
Accepted means decodable. Only linked_* and link_* also test admission. Each
link_* case replaces one linked_* record or its context, keeping the other inputs.
Blocked records retain their identity. Refused encodings have none.
"""

from copy import deepcopy

from wire import blob, pack, u64, variant

PROGRAM, SEGMENT, CURSOR, CURRICULUM = 'OrderProgram@1', 'Segment@1', 'OrderCursor@1', 'Curriculum@1'
MAX = 2**64 - 1


def d(byte):
    return f'{byte:02x}' * 32


def replace(row, index, value):
    return [*row[:index], value, *row[index + 1:]]


def examples():
    window = [22, 22, 2, 1, 1, list(range(22)), [0]]
    program = [PROGRAM, [d(1), d(2)], [0, window], [0], [1], [2**62 - 1, 1000, 40000], 32]
    a, b, c = [[d(n), d(n + 1), units] for n, units in [(0xa0, 7), (0xb0, 5), (0xc0, 3)]]
    first = [SEGMENT, d(16), 0, [0], 1, [0], 0, [0], 0, [a, b], [[0, 32, 4, [5, 3]]], []]
    segment = [SEGMENT, d(16), 1, [1, d(32)], 2, [1, d(0x64)], 1, [1, d(0x58)], 16,
               [b, c, a], [[16, 32, 4, [1, 1, 2]]], [[0, 40], [1, 24]]]
    cursor = [CURSOR, d(16), [d(32), d(33)], 313, [2, d(0x58)], 24, 96,
              [[0, 8, 0], [1, 6, 2], [2, 2, 2]], 1, [0]]
    curriculum = [CURRICULUM, d(16), [d(32)], [d(0x88)]]
    return program, segment, first, cursor, curriculum


def case(name, kind, value, *, raw=None, error=None, field=None):
    data = encode(kind, value) if raw is None else raw
    return dict(case=name, kind=kind, field=field, input=value, encoded=data.hex(),
                object_id=None if error else blob(data).hex(),
                disposition='refused' if error else 'accepted', reason=error)


def vectors():
    p, s, first, cur, curriculum = examples()
    yield case('program', PROGRAM, p)
    yield case('program_bad', PROGRAM, replace(p, 1, p[1][::-1]), error='set_order')
    yield case('segment', SEGMENT, s)
    repeat = deepcopy(s)
    repeat[9][2][0] = repeat[9][0][0]
    yield case('segment_bad', SEGMENT, repeat, error='repeated_component')
    yield case('segment_zero', SEGMENT, first)
    yield case('cursor', CURSOR, cur)
    fields = unpack(encode(CURSOR, cur))
    yield case('cursor_bad', CURSOR, None, raw=pack(replace(fields, 4, b'\3' + fields[4][1:])),
               error='unknown_tag')
    yield case('curriculum', CURRICULUM, curriculum)
    yield case('curriculum_bad', CURRICULUM, replace(curriculum, 2, []), error='empty_list')


def boundaries():
    p, s, first, cur, curriculum = examples()
    yield case('whole', PROGRAM, [PROGRAM, [d(1)], [1], [0], [0], [1, 1, 40], 1])
    yield case('carried', PROGRAM, [PROGRAM, [d(1)], [2, MAX], [1], [1], [1, 1, MAX], MAX])
    yield case('pad', PROGRAM, replace(p, 2, [0, [257, 1, 0, 0, 1, [255, 256], [1, MAX]]]))
    yield case('zero', CURSOR, [CURSOR, d(16), [d(32)], MAX, [0], 0, 0, [], 1, [0]])
    yield case('installed', CURSOR, replace(replace(cur, 4, [1, d(99)]), 9, [1, d(5)]))
    yield case('no_rules', CURRICULUM, replace(curriculum, 3, []))
    yield case('two_rules', CURRICULUM, replace(curriculum, 3, [d(127), d(128)]))
    zero = deepcopy(first)
    zero[9][0][2], zero[9][1][2] = 3, 0
    zero[10][0][3] = [1, 0]
    yield case('zero_units', SEGMENT, zero)
    yield case('weighted_empty', SEGMENT, replace(zero, 10, [[0, 32, 4, [1, 1]]]), error='empty_component')
    yield case('two_stages', SEGMENT, replace(first, 10, [[0, 1, 4, [5, 3]], [1, 32, 4, [1, 1]]]))
    # These scalar types have no unrestricted field in the four records.
    for i in [0, -1, 255, 256]:
        yield case(f'int_{i}', 'int', i)
    yield case('utf8', 'text', 'e\u0301λ')
    for name, data in [('negative_zero', b'\1'), ('leading_zero', b'\0\1\0'), ('sign', b'\2\1')]:
        yield case(name, 'int', None, raw=data, error='nonminimal_integer')
    yield case('malformed_utf8', 'text', None, raw=b'\xff', error='invalid_utf8')


def mutations():
    p, s, first, cur, curriculum = examples()
    for row in [p, s, cur, curriculum]:
        kind = row[0]
        fields = unpack(encode(kind, row))
        for i, original in enumerate(fields):
            if i == 0:
                change, error = original[:-1] + b'2', 'version'
            elif isinstance(row[i], list):
                change, error = original[:-1], 'truncated'
            else:
                change, error = original[:-1], 'width'
            yield case(f'mutate_{kind}_{i}', kind, None, raw=pack(replace(fields, i, change)),
                       field=i, error=error)
    # Shorten one nested field, preserving correct lengths on all enclosing tuples.
    for row, index in [(p, 2), (p, 5), (s, 9), (s, 10), (s, 11), (cur, 7)]:
        kind = row[0]
        fields = unpack(encode(kind, row))
        window = kind == PROGRAM and index == 2
        wrapper = unpack(fields[index][4:] if window else fields[index])
        inner = wrapper if index == 5 else unpack(wrapper[0])
        for j, part in enumerate(inner):
            bad = pack(replace(inner, j, part[:-1]))
            if window:
                bad = variant(0, bad)
            elif index != 5:
                bad = pack(replace(wrapper, 0, bad))
            error = 'width' if len(part) in (8, 32) else 'truncated'
            yield case(f'nested_{kind}_{index}_{j}', kind, None, field=index,
                       raw=pack(replace(fields, index, bad)), error=error)
    for name, row, i, value, error in [
        ('empty_manifests', p, 1, [], 'empty_list'),
        ('duplicate_manifest', p, 1, [d(1)] * 2, 'set_order'),
        ('chunk', p, 2, [2, 0], 'chunk'),
        ('weight_zero', p, 5, [0, 1, 40], 'max_weight'),
        ('weight_high', p, 5, [2**62, 1, 40], 'max_weight'),
        ('units_zero', p, 5, [1, 0, 40], 'max_units'),
        ('sort_small', p, 5, [1, 1, 39], 'sort_bytes'),
        ('sort_overflow', p, 5, [1, MAX, MAX], 'sort_bytes'),
        ('updates_zero', p, 6, 0, 'planned_updates'),
        ('missing_predecessor', s, 3, [0], 'predecessor'),
        ('missing_decision', s, 5, [0], 'decision'),
        ('missing_cut', s, 7, [0], 'predecessor_cut'),
        ('early_predecessor', first, 3, [1, d(1)], 'predecessor'),
        ('early_decision', first, 5, [1, d(1)], 'decision'),
        ('early_cut', first, 7, [1, d(1)], 'predecessor_cut'),
        ('early_branch', first, 6, 1, 'branch'),
        ('zero_boundary', s, 8, 0, 'boundary'),
        ('early_boundary', first, 8, 1, 'boundary'),
        ('no_components', s, 9, [], 'empty_list'),
        ('no_stages', s, 10, [], 'empty_list'),
        ('start', first, 10, [[1, 32, 4, [5, 3]]], 'adjacency'),
        ('gap', first, 10, [[0, 2, 4, [1, 1]], [3, 32, 4, [1, 1]]], 'adjacency'),
        ('empty_stage', first, 10, [[0, 0, 4, [1, 1]]], 'stage_range'),
        ('batch', first, 10, [[0, 32, 0, [1, 1]]], 'batch'),
        ('weight_count', first, 10, [[0, 32, 4, [1]]], 'weight_count'),
        ('no_weight', first, 10, [[0, 32, 4, [0, 0]]], 'zero_weights'),
        ('early_counter', first, 11, [[0, 0]], 'initial_counters'),
        ('empty_chain', cur, 2, [], 'empty_list'),
        ('world_zero', cur, 8, 0, 'world'),
        ('repeat_rule', curriculum, 3, [d(1), d(1)], 'set_order'),
        ('reversed_rules', curriculum, 3, [d(2), d(1)], 'set_order'),
    ]:
        yield case(name, row[0], replace(row, i, value), field=i, error=error)
    for name, i, value, error in [('length', 0, 0, 'length'), ('stride', 1, 0, 'stride'),
                                  ('alignment', 4, 0, 'alignment'), ('empty_scored', 5, [], 'empty_list'),
                                  ('score_range', 5, [22], 'score_range'),
                                  ('score_repeat', 5, [1, 1], 'score_order'),
                                  ('score_reverse', 5, [1, 0], 'score_order')]:
        changed = replace(p[2][1], i, value)
        yield case(name, PROGRAM, replace(p, 2, [0, changed]), error=error, field=2)
    fields = unpack(encode(PROGRAM, p))
    for name, raw, error in [
        ('short_tuple', pack(fields[:-1]), 'field_count'),
        ('extra_byte', pack(fields) + b'\0', 'trailing'),
        ('long_length', u64(1) + u64(MAX), 'truncated'),
        ('huge_count', u64(MAX), 'truncated'),
        ('unexpected_payload', pack(replace(fields, 3, variant(0, b''))), 'field_count'),
        ('absent_payload', pack(replace(fields, 2, variant(0))), 'field_count'),
        ('short_tag', pack(replace(fields, 3, b'\1')), 'truncated'),
    ]:
        yield case(name, PROGRAM, None, raw=raw, error=error)


# A tuple describes fields, a one-item list describes a list, a dict maps sum tags
# to payload types. A sum value is [tag] or [tag, payload].
U, D = 'u64', 'digest'
OPTION = {0: None, 1: D}
FLAG = {0: None, 1: None}
WINDOW = (U, U, U, U, U, [U], {0: None, 1: U})
SCHEMA = {
    PROGRAM: ('text', [D], {0: WINDOW, 1: None, 2: U}, FLAG, FLAG, (U, U, U), U),
    SEGMENT: ('text', D, U, OPTION, U, OPTION, U, OPTION, U,
              [(D, D, U)], [(U, U, U, [U])], [(U, U)]),
    CURSOR: ('text', D, [D], U, {0: None, 1: D, 2: D}, U, U, [(U, U, U)], U, OPTION),
    CURRICULUM: ('text', D, [D], [D]),
}


def encode(kind, value):
    if isinstance(kind, str) and kind in SCHEMA:
        kind = SCHEMA[kind]
    if isinstance(kind, tuple):
        return pack([encode(t, v) for t, v in zip(kind, value, strict=True)])
    if isinstance(kind, list):
        return pack([encode(kind[0], v) for v in value])
    if isinstance(kind, dict):
        tag, *args = value
        return variant(tag, *(encode(kind[tag], v) for v in args))
    if kind == U:
        return u64(value)
    if kind == D:
        return bytes.fromhex(value)
    if kind == 'text':
        return value.encode('utf-8')
    if kind == 'int':
        return bytes([value < 0]) + abs(value).to_bytes((value.bit_length() + 7) // 8, 'little')
    raise AssertionError(kind)


class Refusal(Exception):
    pass


def require(ok, reason):
    if not ok:
        raise Refusal(reason)


def unpack(data):
    offset = 0

    def take(n):
        nonlocal offset
        require(n <= len(data) - offset, 'truncated')
        offset += n
        return data[offset - n:offset]

    count = int.from_bytes(take(8), 'little')
    parts = [take(int.from_bytes(take(8), 'little')) for _ in range(count)]
    require(offset == len(data), 'trailing')
    return parts


def read(kind, data):
    if isinstance(kind, tuple):
        fields = unpack(data)
        require(len(fields) == len(kind), 'field_count')
        return [read(t, v) for t, v in zip(kind, fields, strict=True)]
    if isinstance(kind, list):
        return [read(kind[0], v) for v in unpack(data)]
    if isinstance(kind, dict):
        require(len(data) >= 4, 'truncated')
        tag = int.from_bytes(data[:4], 'little')
        require(tag in kind, 'unknown_tag')
        payload = () if kind[tag] is None else (kind[tag],)
        return [tag, *read(payload, data[4:])]
    if kind == 'int':
        require(data == b'\0' or (len(data) > 1 and data[0] < 2 and data[-1] != 0),
                'nonminimal_integer')
        return (-1 if data[0] else 1) * int.from_bytes(data[1:], 'little')
    if kind == 'text':
        try:
            return data.decode('utf-8')
        except UnicodeDecodeError:
            raise Refusal('invalid_utf8') from None
    require(len(data) == (8 if kind == U else 32), 'width')
    return int.from_bytes(data, 'little') if kind == U else data.hex()


def ascending(items):
    return all(a < b for a, b in zip(items, items[1:]))


def validate(kind, row):
    require(row[0] == kind, 'version')
    if kind == PROGRAM:
        _, manifests, unit, _, _, (weight, units, space), updates = row
        require(manifests, 'empty_list')
        require(ascending(manifests), 'set_order')
        if unit[0] == 0:
            length, stride, _, _, alignment, scores, _ = unit[1]
            require(length, 'length')
            require(stride, 'stride')
            require(alignment, 'alignment')
            require(scores, 'empty_list')
            require(ascending(scores), 'score_order')
            require(max(scores) < length, 'score_range')
        if unit[0] == 2:
            require(unit[1], 'chunk')
        require(1 <= weight < 2**62, 'max_weight')
        require(units, 'max_units')
        require(space >= 40 * units, 'sort_bytes')
        require(updates, 'planned_updates')
    elif kind == SEGMENT:
        initial = row[2] == 0
        for index, name in [(3, 'predecessor'), (5, 'decision'), (7, 'predecessor_cut')]:
            require((row[index] == [0]) == initial, name)
        require(not initial or row[6] == 0, 'branch')
        require((row[8] == 0) == initial, 'boundary')
        components, stages, counters = row[9:]
        require(components and stages, 'empty_list')
        require(len({c[0] for c in components}) == len(components), 'repeated_component')
        edge = row[8]
        for start, end, batch, weights in stages:
            require(start == edge, 'adjacency')
            require(start < end, 'stage_range')
            require(batch, 'batch')
            require(len(weights) == len(components), 'weight_count')
            require(any(weights), 'zero_weights')
            for weight, component in zip(weights, components, strict=True):
                require(not weight or component[2], 'empty_component')
            edge = end
        require(not initial or not counters, 'initial_counters')
    elif kind == CURSOR:
        require(row[2], 'empty_list')
        require(row[8], 'world')
    elif kind == CURRICULUM:
        require(row[2], 'empty_list')
        require(ascending(row[3]), 'set_order')


def reason(kind, data):
    try:
        row = read(SCHEMA.get(kind, kind), data)
        if kind in SCHEMA:
            validate(kind, row)
        assert encode(kind, row) == data
    except Refusal as error:
        return str(error)
    return None


def linked():
    """Use actual blob IDs for links. External inputs are opaque byte strings."""
    p, s, first, cur, curriculum = examples()
    external = {}

    def resolve(item):
        if isinstance(item, list):
            return [resolve(v) for v in item]
        if isinstance(item, str) and len(item) == 64:
            key = blob(bytes.fromhex(item)).hex()
            external[key] = item
            return key
        return item

    p = resolve(p)
    p[1].sort()
    program = case('linked_program', PROGRAM, p)
    order = program['object_id']
    first[1] = s[1] = cur[1] = curriculum[1] = order
    first[9] = resolve(first[9])
    initial = case('linked_first', SEGMENT, first)
    prev = initial['object_id']
    s[3] = [1, prev]
    for i in (5, 7, 9):
        s[i] = resolve(s[i])
    segment = case('linked_segment', SEGMENT, s)
    cur[2] = [prev, segment['object_id']]
    cur[4] = [2, s[7][1]]
    curriculum[2] = [prev]
    curriculum[3] = resolve(curriculum[3])
    other = resolve(d(0x59))
    context = dict(order=order, segments=[prev], alternatives=curriculum[3], seed=313,
                   step_order=order, previous_cut=s[7][1], current_cut=other)
    program.update(external=external, context=context)
    yield program
    yield initial
    yield segment
    yield case('linked_curriculum', CURRICULUM, curriculum)
    yield case('linked_cursor', CURSOR, cur)
    for error, row, i, value in [
        ('curriculum_order', curriculum, 1, other),
        ('curriculum_segments', curriculum, 2, [other]),
        ('rule', curriculum, 3, [other]),
        ('segment_order', s, 1, other),
        ('cursor_order', cur, 1, other),
        ('index', s, 2, 2),
        ('predecessor', s, 3, [1, other]),
        ('prefix', cur, 2, cur[2][::-1]),
        ('self_cut', cur, 4, [2, other]),
        ('zero_cut', cur, 4, [0]),
        ('position', cur, 6, 95),
        ('slot', cur, 7, [[0, 8, 7], *cur[7][1:]]),
        ('seed', cur, 3, 314),
        ('segment_numbers', s, 11, [[1, 24]]),
        ('cursor_numbers', cur, 7, cur[7][:-1]),
        ('stage_end', s, 10, [[16, 31, 4, [1, 1, 2]]]),
        ('max_weight', s, 10, [[16, 32, 4, [1, 1, 2**62]]]),
    ]:
        item = case('link_' + error, row[0], replace(row, i, value), field=i)
        item.update(disposition='blocked', reason=error)
        yield item
    item = case('link_step_order', PROGRAM, p)
    item.update(context=dict(context, step_order=other), disposition='blocked', reason='step_order')
    yield item


def cases():
    return [*vectors(), *boundaries(), *mutations(), *linked()]
