"""Run with python3 -I tools/data-vectors/check.py after generating the files."""

import hashlib
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate as g
import orders


def check_rows(rows, counts, digest):
    assert digest(b'').hex() == 'af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262'
    expected = {
        'text': ([0, 4, 9, 10, 15, 17, 21], {'invalid_utf8': 1, 'lone_cr': 1}),
        'numbers': ([0, 16], {}),
        'short.f32': ([0], {}),
        'fields': ([0, 4, 8, 12, 15, 17], {'field_count': 1}),
    }
    assert set(counts) == set(expected)
    blob = lambda b: digest(b'\x10' + bytes(7) + b'mf-object/1 blob' +
                            len(b).to_bytes(8, 'little') + b).hex()
    assert len(rows) == 12
    for source, (edges, reasons) in expected.items():
        c = counts[source]
        group = [r for r in rows if r['source'] == source]
        assert [(r['start'], r['end']) for r in group] == list(zip(edges, edges[1:]))
        assert c['framed'] == len(group) == c['accepted'] + c['rejected'] + c['quarantined']
        assert c['rejected'] == 0 and c['quarantined'] == sum(reasons.values())
        assert c['reason_counts'] == reasons and c['complete'] == (source != 'short.f32')
        assert c['tail'] == ([0, 15] if source == 'short.f32' else None)
        raw = b''.join((g.FIX / name).read_bytes() for name in c['files'])
        assert c['revision'] == blob(raw)
        for i, r in enumerate(group):
            assert (r['revision'], r['split'], r['ordinal']) == (blob(raw), 'train', i)
            if r['reason']:
                assert r['reason'] in reasons and r['disposition'] == 'quarantined'
                assert all(r[k] is None for k in ('encoded', 'object_id', 'normalized', 'duplicate_key'))
            else:
                assert r['disposition'] == 'accepted'
                data = bytes.fromhex(r['normalized'])
                assert r['encoded'] == data.hex() and r['object_id'] == blob(data)
                assert r['duplicate_key'] == digest(data).hex()
    assert [r['normalized'] for r in rows[:6]] == ['616263', '616263', '', 'cebb5a', None, None]
    assert rows[4]['reason'] == 'invalid_utf8' and rows[-1]['reason'] == 'field_count'
    assert rows[5]['reason'] == 'lone_cr'
    assert [g.text(raw) for _, _, raw in g.lines(b'a\rb\nok\r\nend\r')] == [
        (None, 'lone_cr'), (b'ok', None), (None, 'lone_cr')]
    assert g.numeric(bytes(15)) is None
    assert g.numeric(bytes.fromhex('0000807f') + bytes(12)) is None
    assert g.numeric(bytes.fromhex('0000c07f') + bytes(12)) is None
    words = bytes.fromhex('00000000000000800000803f000020c0')
    assert orders.unpack(bytes.fromhex(rows[6]['encoded'])) == [
        b'numeric/1', b'f32', g.pack([g.u64(2), g.u64(2)]), words]
    schema = bytes.fromhex(blob(b'left\tright\n'))
    for row, values in zip(rows[7:11], [(b'a', b'b'), (b'a', None), (None, None), (b'a', b'')]):
        v, ref, body = orders.unpack(bytes.fromhex(row['encoded']))
        assert v == b'fields/1' and ref == schema
        assert orders.unpack(body) == [bytes(12) if x is None else b'\1\0\0\0' + g.pack([x])
                                       for x in values]
    assert len({r['duplicate_key'] for r in rows[7:11]}) == 4
    probe = rows[7]['schema_probe']
    assert probe['schema_ref'] == blob(b'right\tleft\n') and probe['reason'] == 'schema_reference'
    assert probe['disposition'] == 'refused' and probe['object_id'] is None


def admission(item, by_name):
    """Check one replacement in the linked example against its immediate inputs."""
    base = by_name['linked_program']
    context = item.get('context', base['context'])
    p = base['input']
    order = base['object_id']
    first = by_name['linked_first']
    prev = first['object_id']
    row = item['input']
    check = orders.require
    if item['kind'] == orders.PROGRAM:
        check(context['step_order'] == order, 'step_order')
    if item['kind'] == orders.CURRICULUM:
        check(row[1] == context['order'], 'curriculum_order')
        check(row[2] == context['segments'], 'curriculum_segments')
        check(set(row[3]) <= set(context['alternatives']), 'rule')
    if item['kind'] == orders.SEGMENT:
        check(row[1] == order, 'segment_order')
        check(row[10][-1][1] == p[6], 'stage_end')
        check(all(max(stage[3]) <= p[5][0] for stage in row[10]), 'max_weight')
        if item != first:
            check(row[2] == 1, 'index')
            check(row[3] == [1, prev], 'predecessor')
            check(row[8] > first['input'][8], 'boundary_order')
            check([r[0] for r in row[11]] == list(range(len(first['input'][9]))), 'segment_numbers')
    if item['kind'] == orders.CURSOR:
        segment = by_name['linked_segment']
        check(row[1] == order, 'cursor_order')
        check(row[2][:len(context['segments'])] == context['segments'], 'prefix')
        check(row[2] == [prev, segment['object_id']], 'chain')
        check(row[3] == context['seed'], 'seed')
        check(row[4] != [2, context['current_cut']], 'self_cut')
        check(row[4] == [2, context['previous_cut']], 'zero_cut')
        units, position = {}, 0
        for seg, limit in [(first['input'], segment['input'][8]), (segment['input'], row[5])]:
            for identity, _, size in seg[9]:
                units[identity] = size
            for start, end, batch, _ in seg[10]:
                position += max(0, min(limit, end, row[5]) - start) * batch
        check(row[6] == position, 'position')
        check([r[0] for r in row[7]] == list(range(len(units))), 'cursor_numbers')
        for (_, passes, slot), size in zip(row[7], units.values(), strict=True):
            check(slot < size if size else (passes, slot) == (0, 0), 'slot')


def check_links(by_name):
    base = by_name['linked_program']
    for ref, raw in base['external'].items():
        assert ref == g.blob(bytes.fromhex(raw)).hex()
    assert base['object_id'] == base['context']['order']
    assert by_name['linked_first']['object_id'] == base['context']['segments'][0]
    for name, item in by_name.items():
        if name.startswith(('linked_', 'link_')):
            try:
                admission(item, by_name)
            except orders.Refusal as error:
                assert item['disposition'] == 'blocked' and str(error) == item['reason'], name
            else:
                assert item['disposition'] == 'accepted', name


def check_orders(cases):
    # Pin blob identities for good examples and SHA-256 checksums for malformed bytes.
    expected = [
        '405a9f552fcb24fbc6dbd9d53dfe70100832620998dc952210b48b563f64b282',
        '21355c7f74001d5765160db115ecfef63e8a437d618ff057f67cb33971ce9569',
        '4d48c469140ed2add385b6e8a6756a5797d9f1f162cab40b34216c290be52d91',
        'cacaa519adaf355b0972bb92eed116dc25e41a67790007d9330fd17f1d90a8f8',
        '672c51c6b2ca3021e7c8cca25bc26eece00f1e55595941e30cf2e0ad13b6fc24',
        '9f10a04e6c724397edfb31122a3c8bfe31f9ce67f65a8cab0f7e0a69eb12fd3c',
        '34e3930e9e95cc123b32a39f2aa6dc53b84643e5ac1cf98da00113abed16c325',
        '14650c0b659107e74ef435645ad19189dd1d449cff9976ba24f4c881b599dd5a',
        '0b2c6ddf463b722379e6496e3c723d50626fefcb37caecfd5cc1f84b938c11ae',
    ]
    assert [c['object_id'] or hashlib.sha256(bytes.fromhex(c['encoded'])).hexdigest()
            for c in cases[:9]] == expected
    by_name = {c['case']: c for c in cases}
    assert len(by_name) == len(cases)
    check_links(by_name)
    for name, size, reason in [
        ('program', 750, None), ('program_bad', 750, 'set_order'),
        ('segment', 917, None), ('segment_bad', 917, 'repeated_component'),
        ('segment_zero', 573, None), ('cursor', 517, None),
        ('cursor_bad', 517, 'unknown_tag'), ('curriculum', 180, None),
        ('curriculum_bad', 140, 'empty_list'),
    ]:
        c = by_name[name]
        assert len(c['encoded']) == 2 * size and c['reason'] == reason
    for kind, n in [('OrderProgram@1', 7), ('Segment@1', 12), ('OrderCursor@1', 10), ('Curriculum@1', 4)]:
        assert {c['field'] for c in cases if c['kind'] == kind and c['case'].startswith('mutate_')} == set(range(n))
    assert len([name for name in by_name if name.startswith('nested_')]) == 7 + 3 + 3 + 4 + 2 + 3
    for name, h in [('int_0', '00'), ('int_-1', '0101'), ('int_255', '00ff'),
                    ('int_256', '000001'), ('utf8', '65cc81cebb')]:
        assert by_name[name]['encoded'] == h
    for c in cases:
        data = bytes.fromhex(c['encoded'])
        reason = orders.reason(c['kind'], data)
        if c['disposition'] == 'refused':
            assert reason and reason == c['reason'] and c['object_id'] is None, c['case']
        else:
            assert reason is None and c['object_id'] == g.blob(data).hex(), c['case']
            assert orders.encode(c['kind'], c['input']) == data
    assert by_name['linked_cursor']['disposition'] == 'accepted'
    assert sum(c['disposition'] == 'blocked' for c in cases) >= 13


if __name__ == '__main__':
    if not __debug__:
        raise RuntimeError('Run without optimization so all assertions are enabled.')
    rows, counts, cases = g.build()
    check_rows(rows, counts, g.digest)
    check_orders(cases)
    for name, content in g.files(rows, counts, cases).items():
        assert (g.OUT / name).read_bytes() == content, f'Regenerate {name} and compare the change.'
    print(f'{len(rows)} rows, {len(counts)} source reads, {len(cases)} order and scalar cases passed.')
