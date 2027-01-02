"""Run python3 -I check.py to compare the checked-in vectors with both readers."""
from fractions import Fraction
from hashlib import sha256
from itertools import product
from pathlib import Path
from collections import Counter
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import reader as r
import generate
import recovery
import shards
import refusals


def walk(weights, length):
    # Merge only the next ticket of each active component. The odd numerators
    # continue beyond one cycle, translating every ticket by the same integer.
    counts = [0] * len(weights)
    for _ in range(length):
        _, winner = min((Fraction(2 * counts[c] + 1, 2 * w), c)
                        for c, w in enumerate(weights) if w)
        yield winner, counts.copy()
        counts[winner] += 1


def check_tickets():
    for weights in product(range(5), repeat=3):
        if not any(weights):
            continue
        for n, (winner, counts) in enumerate(walk(weights, 2 * sum(weights) + 1)):
            assert r.prefix(weights, n) == counts
            assert r.ticket(weights, n) == winner
    huge = (10**12 + 1, 10**12)
    assert r.ticket(huge, 0) == r.ticket(huge, sum(huge) - 1) == 0
    assert r.prefix(huge, 10**12) == [5 * 10**11, 5 * 10**11]
    assert r.ticket([2**62 - 2, 2**62 - 1], 0) == 1


def independent_units(spec):
    # Construct logical values directly, without reading shard spans or padding.
    w, width = spec['window'], spec['width']
    units, excluded = [], []
    for record, size in enumerate(spec['lengths']):
        for start in range(size):
            if (not w and start) or (w and start % w['stride']):
                continue
            end = start + w['context'] + w['length'] + w['horizon'] if w else size
            targets = []
            if w:
                base = start + w['context'] + w['horizon']
                targets = [p for p in range(base, size) if p-base in w['scored']]
                if end > size and (not targets or w['pad'] is None):
                    excluded.append([record, start])
                    continue
            valid = [p < size for p in range(start, end)]
            values = [100*record+p+1 if p < size else w['pad'] for p in range(start, end)]
            data = b''.join(v.to_bytes(width, 'little') for v in values)
            units.append(dict(record=record, start=start, span=len(values), valid=valid,
                              real=sum(valid), targets=targets, reset=True, data=data.hex()))
    return units, excluded


def independent_walk(spec, out):
    units, excluded = independent_units(spec)
    assert excluded == out['excluded']
    rows, seen, consumed = [], [], []
    for seg, nxt in zip(spec['chain'], spec['chain'][1:] + [dict(boundary=spec['planned_updates'])]):
        assert seg['counters'] == [[j, x] for j, x in enumerate(consumed)]
        for name in seg['names']:
            if name not in seen:
                seen.append(name)
                consumed.append(0)
        numbers = [seen.index(name) for name in seg['names']]
        assert numbers == seg['numbers']
        for stage in seg['stages']:
            end = min(stage['end'], nxt['boundary'])
            batch = stage['batch']
            weights = [0]*len(seen)
            for c, w in zip(numbers, stage['weights'], strict=True):
                weights[c] = w
            for offset, (c, _) in enumerate(walk(weights, (end-stage['start'])*batch)):
                table = spec['tables'][seen[c]]
                lap, slot = divmod(consumed[c], len(table))
                if spec['permutation'] == 'shuffled' and not spec.get('collision'):
                    def key(j):
                        data = b'mf/order/1\0' + b''.join(x.to_bytes(8, 'little')
                                                         for x in (spec['seed'], c, lap, j))
                        return sha256(data).hexdigest()
                    index = table[sorted(range(len(table)), key=key)[slot]]
                else:
                    index = table[slot]
                i = len(rows)
                k = stage['start'] + offset//batch
                rows.append(dict(i=i, rank=i % spec['world'], component=c, update=k, slot=slot,
                                 eligible_index=index, **{'pass': lap}, **units[index]))
                consumed[c] += 1
                if (offset+1) % batch == 0:
                    cursor = out['cursors'][k]
                    assert cursor['i'] == len(rows) and cursor['k'] == k+1
                    for j, n in enumerate(consumed):
                        size = len(spec['tables'][seen[j]])
                        assert cursor['counters'][j] == [j, *(divmod(n, size) if size else (0, 0))]
    assert out['by_rank'] == [list(range(rank, len(rows), spec['world'])) for rank in range(spec['world'])]
    assert consumed == out['preview']
    assert rows == out['positions'], spec['case']


def check_special(spec, out):
    name = spec['case']
    if name in ('exact', 'reuse'):
        assert out['exact_end'] == dict(k=10, tokens=1000, advance=(name == 'exact'))
    if name == 'scenario':
        at24 = out['cursors'][23]
        assert at24['i'] == 96 and at24['counters'] == [[0,8,0],[1,6,2],[2,2,2]]
    if name == 'first_cut':
        assert spec['cursor']['boundary'] == 'zero'
        first, last = [c for c in out['cursors'] if 'cut' in c]
        assert first['k'] == 8 and first['boundary'] == 'zero'
        assert last['boundary'] == first['cut']
    if name == 'return':
        assert [s['numbers'] for s in spec['chain']] == [[0,1],[1,2,0],[1,2],[1,2,0]]
        for event in out['recovery']:
            assert len(event['after_install']) == len(event['before_install']) + 1
            assert event['after_install'] == event['repeated_decision']
    if name == 'empty_zero':
        assert all(cursor['counters'][1] == [1,0,0] for cursor in out['cursors'])
    if name in ('pad', 'drop'):
        assert {p['start'] for p in out['positions']} == ({0,3,6} if name == 'pad' else {0,3})
    if name == 'huge':
        assert out['preview'] == [1, 0]
    if 'locks' in out:
        assert [x['refused'] for x in out['locks']] == {
            'branch_31':[None, 'realized_mixture'], 'arm_11':['curriculum'], 'live':['non_replayable']
        }[name]


def reopen(spec, out, stats):
    records = shards.read(spec, r.require)
    units, _ = shards.population(spec, records)
    tables, blocks = r.resolve(spec, spec['program'], units)
    rows, previous = out['positions'], 'zero'
    for saved in [spec['cursor'], *out['cursors']]:
        assert saved['boundary'] == previous
        r.admit(spec, tables, blocks, saved, saved)
        live = saved
        if 'cut' in saved:
            live = r.restore(saved, saved['cut'])
            previous = saved['cut']
            assert live['boundary'] == previous
        # Non-cut boundaries exercise the counter calculation only.
        suffix = list(r.deliver(spec, tables, units, blocks, live, saved['world']))
        assert suffix == rows[saved['i']:]
        for rank in range(saved['world']):
            first = saved['i'] + (rank-saved['i']) % saved['world']
            assert [x for x in suffix if x['rank'] == rank] == rows[first::saved['world']]
            stats['rank_suffixes'] += 1
        stats['restarts'] += 1
        if saved['k'] == spec.get('reshard_at'):
            world = out['reshard']['world']
            changed = list(r.deliver(spec, tables, units, blocks, live, world))
            assert changed == [dict(x, rank=x['i'] % world) for x in suffix]
            assert out['reshard']['ranks'] == [x['rank'] for x in changed]


def check_manifests(spec):
    """Rebuild population from the supplied order and independently computed starts."""
    from audit import read
    from recipe import blob, wire
    from schema import blake3
    import ids

    def resolve(ref):
        key = ref.removeprefix('0x')
        assert key in spec['blobs'], f'Unresolved blob {key}'
        raw = bytes.fromhex(spec['blobs'][key])
        assert blob(raw)[2:] == key
        return raw

    def decode(kind, ref):
        return read(kind, resolve(ref), set(), kind)

    def linked(kind, value):
        raw = wire(kind, value)
        key = blob(raw)
        assert resolve(key) == raw
        return key

    if 'program' in spec:
        assert spec['program']['manifests'] == sorted(spec['manifest_ids'])
    for key in spec['blobs']:
        resolve(key)
    order = []
    for ref, doc, request in zip(spec['manifest_ids'], spec['manifests'],
                                 spec['manifest_specs'], strict=True):
        if ref == spec['manifest_ids'][0] and spec['case'] in ('span_gap', 'span_length'):
            from examples import encode
            assert resolve(ref) == encode('DataManifest', doc)
            try:
                decode('DataManifest', ref)
            except ValueError as exc:
                assert str(exc) == {'span_gap': 'RecordOffsetMismatch',
                                    'span_length': 'WrongShardCut'}[spec['case']]
            else:
                raise AssertionError('Malformed manifest decoded')
        else:
            assert linked('DataManifest', doc) == '0x' + ref
        layout = doc['shard_plan']
        proposed = decode('ManifestSpec', request)
        for key, val in proposed.items():
            assert val == (doc['validation'] if key == 'tolerance' else doc)[key]
        schema = decode('OrderedSchema', doc['ordered_schema'])
        assert schema == decode('Framing', doc['framing'])
        assert decode('Normalization', doc['normalization']) == dict(transform='identity')
        dtype = 'u16' if spec['width'] == 2 else 'u32'
        assert layout == dict(representation=[dtype.upper()], max_elements=spec['shard_limit'],
                              parquet_profile=None)
        n, = schema['kind'][1]['shape']
        assert schema['kind'] == ['Numeric', dict(dtype=dtype, shape=[n])]
        source, = doc['sources']
        assert source['licence'] in doc['licence_set']
        for field in ('revision', 'licence', 'locality'):
            resolve(source[field])
        content = resolve(source['content'])
        assert b''.join(resolve(shard['content']) for shard in doc['shards']) == content
        occ = decode('SuppliedOrder', doc['supplied_order'])['occurrences']
        assert len(occ) == doc['validation']['accepted'] and len(content) == n*spec['width']*len(occ)
        keys = []
        for i, row in enumerate(occ):
            assert row == dict(revision=source['revision'], split=source['split'], ordinal=i)
            if 'population_id' in spec:
                assert spec['lengths'][len(order)] == n
            order.append((ref, row))
            size = n*spec['width']
            data = content[i*size:(i+1)*size]
            normalized = ids.fields(b'numeric/1', dtype.encode(), ids.array([n]), data)
            keys.append('0x' + blake3(normalized).hex())
        dedup = doc['dedup']
        assert decode('DuplicateKeys', dedup['normalized_keys'])['keys'] == keys
        assert decode('DedupParams', dedup['parameters']) == dict(
            normalization=doc['normalization'], ordered_schema=doc['ordered_schema'])
        assert decode('DedupStats', dedup['statistics']) == dict(
            accepted=len(keys), unique=len(set(keys)), repeats=len(keys)-len(set(keys)))
        report = decode('ValidationReport', doc['validation']['report'])
        assert report['input_complete'] and report['ordered_schema'] == doc['ordered_schema']
        for key in ('accepted', 'rejected', 'quarantined', 'framed', 'reasons'):
            assert report[key] == doc['validation'][key]
    if 'population_id' not in spec:
        assert spec['case'] in ('span_gap', 'span_length')
        return
    assert len(order) == len(spec['lengths'])
    units, _ = independent_units(spec)
    entries = [dict(manifest='0x'+order[u['record']][0], occurrence=order[u['record']][1],
                    start=u['start']) for u in units]
    population = linked('*PopulationEntry', entries)
    assert population[2:] == spec['population_id']
    assert resolve(population) == ids.fields(*(
        ids.fields(bytes.fromhex(e['manifest'][2:]), wire('Occurrence', e['occurrence']),
                   ids.word(e['start'])) for e in entries))
    for seg in spec['chain']:
        if 'components' not in seg:
            assert spec['case'] in ('duplicate', 'duplicate_zero')
            continue
        for name, component in zip(seg['names'], seg['components'], strict=True):
            table = spec['tables'][name]
            table_id = linked('*u64', table)
            identity = linked('ComponentIds', dict(population=population, index_table=table_id))
            assert resolve(table_id) == ids.array(table)
            assert resolve(identity) == ids.fields(bytes.fromhex(population[2:]), bytes.fromhex(table_id[2:]))
            assert component == dict(identity=identity[2:], index_table=table_id[2:], units=len(table))


def check_indices():
    for table, reason in [([0, 3], 'IndexOutsidePopulation'), ([1, 1], 'IndexOutOfOrder'),
                          ([2, 0], 'IndexOutOfOrder')]:
        original = table.copy()
        try:
            r.check_indices(table, 3)
        except r.Refused as exc:
            assert str(exc) == reason and table == original
        else:
            raise AssertionError(table)
    r.check_indices([0, 1, 255, 256], 257)


def main():
    check_tickets()
    import ids
    pinned = (ids.ROOT / 'schemas/contracts/digests.txt').read_text().splitlines()
    for name, digest in ids.FAMILIES.items():
        assert [digest, name] in [line.split() for line in pinned]
    stats = Counter()
    with generate.OUT.open() as file:
        for vector, line in zip(generate.vectors(), file, strict=True):
            assert generate.line(vector) == line, vector['case']
            spec, out = vector['inputs'], vector['expected']
            stats['cases'] += 1
            check_manifests(spec)
            stats['manifests'] += len(spec['manifests'])
            if 'refused' in out:
                stats['refusals'] += 1
                broken = refusals.failures(spec, walk)
                assert broken == [out['refused']], (spec['case'], spec['world'], broken)
                if spec['case'] == 'skipped':
                    assert spec['checking_segment'] == 1
                continue
            independent_walk(spec, out)
            check_special(spec, out)
            reopen(spec, out, stats)
            if spec.get("recovery"):
                recovery.exercise(spec, out, stats)
            stats['positions'] += len(out['positions'])
    check_indices()
    assert stats['refusals'] == 90
    print(dict(stats))


if __name__ == '__main__':
    if not __debug__:
        raise RuntimeError('Run without optimization to enable the checks.')
    main()
