"""Collect broken rules in the negative examples without stopping at the first one."""
from collections import Counter

import ids


def failures(spec, walk):
    broken = []

    def check(ok, reason):
        if not ok:
            broken.append(reason)

    for doc in spec['manifests']:
        offsets = Counter()
        limit = doc['shard_plan']['max_elements']
        for index, shard in enumerate(doc['shards']):
            pos = 0
            for span in shard['spans']:
                row = span['occurrence']['ordinal']
                check(span['record_offset'] == offsets[row], 'span_gap')
                check(span['shard_offset'] == pos, 'span_gap')
                pos += span['length']
                offsets[row] += span['length']
            check(pos == shard['elements'], 'span_length')
            check(pos <= limit, 'span_length')
            if index + 1 < len(doc['shards']):
                check(pos == limit, 'span_length')
            raw = spec['blobs'][shard['content'][2:]]
            check(len(raw) == 2 * spec['width'] * shard['elements'], 'span_length')
        source = spec['blobs'][doc['sources'][0]['content'][2:]]
        check(sum(offsets.values()) * spec['width'] * 2 == len(source), 'span_length')

    chain = spec['chain']
    end = spec['planned_updates']
    check(end >= 1, 'planned_updates')
    p = spec.get('program')
    if p:
        assert p['planned_updates'] == end and 1 <= p['max_weight'] < 2**62
        assert p['max_units'] >= 1 and p['max_sort_bytes'] >= 40*p['max_units']
    positions = 0
    for seg, nxt in zip(chain, chain[1:] + [dict(boundary=end)]):
        tables = [tuple(spec['tables'][name]) for name in seg['names']]
        check(len(tables) == len(set(tables)), 'repeated_component')
        if p:
            for table in tables:
                check(len(table) <= p['max_units'], 'sort_budget')
                check(40*len(table) <= p['max_sort_bytes'], 'sort_budget')
        edge = seg['boundary']
        for stage in seg['stages']:
            a, b, batch = stage['start'], stage['end'], stage['batch']
            check(a == edge, 'adjacency')
            check(a < b, 'empty_stage')
            check(batch > 0, 'empty_stage')
            edge = b
            weights = stage['weights']
            check(any(w > 0 for w in weights), 'zero_weights')
            for w, table in zip(weights, tables, strict=True):
                check(w >= 0, 'negative_weight')
                check(w <= (p['max_weight'] if p else 2**62-1), 'weight_bound')
                check(w <= 0 or table, 'empty_component')
            check((b-a)*batch < 2**64, 'position_overflow')
            positions += max(0, min(b, nxt['boundary'])-a)*batch
        check(edge == end, 'stage_end')
    check(positions < 2**64, 'position_overflow')

    if 'target' in spec:
        # Each example here has just one eligible, full-length window.
        length, = spec['lengths']
        assert spec['tables'] == {'a': [0]}
        for n, seg in enumerate(chain):
            current = max(spec['current'], seg['boundary'])
            tokens = 0
            reachable = False
            for k in range(1, end+1):
                active = max((s for s in chain[:n+1] if s['boundary'] < k),
                             key=lambda s: s['boundary'])
                batch, = [t['batch'] for t in active['stages'] if t['start'] < k <= t['end']]
                tokens += length*batch
                if k >= current and tokens == spec['target'] and k in spec['permitted']:
                    reachable |= k == current or k in spec['writable']
            check(reachable, 'exact_end')

    if 'candidate' in spec:
        check_links(spec, walk, check)
    if 'batch' in spec:
        batch = spec['batch']
        fetched, planned = batch['fetched'], batch['planned']
        for row in fetched:
            check(len(row['data']) == 2*spec['width']*row['span'], 'payload_length')
        check(ids.fixture(fetched) == batch['reference'], 'prefetch_reference')
        check(fetched == planned, 'delivery')
        check(ids.fixture(planned) == batch['receipt'], 'receipt')
    return broken


def check_links(spec, walk, check):
    t, cur = spec['trajectory'], spec['curriculum']
    c, stored = spec['candidate'], spec['stored']
    order = ids.blob(ids.program(spec['program']))
    assert t['order'] == order
    assert ids.blob(ids.curriculum(cur)) == cur['id']
    assert set(cur['rules']) <= set(t['alternatives'])
    check(t['order'] == cur['order'], 'trajectory_order')
    check(t['segments'] == cur['segments'], 'trajectory_chain')
    check(spec['step_order'] == t['order'], 'step_order')
    chain = spec['chain']
    counts, sizes, refs = [], [], []
    cuts = spec.get('cuts', range(1, c['k']+1))
    previous = 'zero'
    zero = spec['cursor']
    assert zero['program'] == order and zero['chain'] == t['segments']
    assert zero['seed'] == t['seed'] and zero['boundary'] == previous
    assert ids.blob(ids.cursor(zero)) == zero['id']
    for n, seg in enumerate(chain):
        check(seg['program'] == t['order'], 'segment_order')
        check(seg['index'] == n, 'segment_index')
        check(seg['predecessor'] == (refs[-1] if n else None), 'predecessor')
        assert all((seg[key] is None) == (n == 0)
                   for key in ('predecessor', 'decision', 'predecessor_cut'))
        assert seg['boundary'] > chain[n-1]['boundary'] if n else seg['boundary'] == 0
        if n:
            check(seg['predecessor_cut'] == previous, 'cut_reference')
        assert ids.blob(ids.segment(seg)) == seg['id']
        refs.append(seg['id'])
        check([row[0] for row in seg['counters']] == list(range(len(counts))), 'segment_counts')
        for number, consumed in seg['counters']:
            check(consumed == counts[number], 'segment_counts')
        for number, name in zip(seg['numbers'], seg['names'], strict=True):
            if number == len(sizes):
                sizes.append(len(spec['tables'][name]))
                counts.append(0)
        stop = chain[n+1]['boundary'] if n+1 < len(chain) else c['k']
        for stage in seg['stages']:
            weights = [0]*len(counts)
            for number, weight in zip(seg['numbers'], stage['weights'], strict=True):
                weights[number] = weight
            length = (min(stop, stage['end'])-stage['start'])*stage['batch']
            for offset, (number, _) in enumerate(walk(weights, length), 1):
                counts[number] += 1
                k = stage['start'] + offset//stage['batch']
                if offset % stage['batch'] == 0 and k in cuts and k < c['k']:
                    counters = [[j, *divmod(x, sizes[j])] for j, x in enumerate(counts)]
                    cursor = dict(zero, chain=refs, boundary=previous, k=k,
                                  i=sum(counts), counters=counters)
                    previous = ids.fixture([ids.blob(ids.cursor(cursor)), k])

    check(c['program'] == t['order'], 'cursor_order')
    check(c['chain'][:len(t['segments'])] == t['segments'], 'cursor_chain')
    check(c['chain'] == refs, 'cursor_chain')
    check(c['chain'] == stored['chain'], 'cursor_chain')
    check(c['seed'] == t['seed'], 'cursor_seed')
    check(c['i'] == sum(counts), 'cursor_position')
    check([row[0] for row in c['counters']] == list(range(len(counts))), 'cursor_counter')
    for number, lap, slot in c['counters']:
        check(slot < sizes[number], 'cursor_counter')
        check((lap, slot) == divmod(counts[number], sizes[number]), 'cursor_counter')
    check(c['boundary'] == stored['boundary'], 'cut_reference')
    check(c['boundary'] == previous, 'cut_reference')
    check(c['id'] == stored['id'], 'cursor_digest')
    for cursor in (c, stored):
        check(ids.blob(ids.cursor(cursor)) == cursor['id'], 'cursor_digest')
        check(ids.fixture([cursor['id'], cursor['k']]) == cursor['cut'], 'cut_reference')
