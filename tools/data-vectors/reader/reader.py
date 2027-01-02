"""Independent position reader for small, explicit order fixtures."""
from copy import deepcopy
from hashlib import sha256
from math import gcd
from struct import pack
from functools import lru_cache

import ids
import shards
import manifests

MAX = (1 << 64) - 1


class Refused(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise Refused(reason)


def prefix(weights, n):
    """Count tickets strictly before position n without building a cycle."""
    cycles, stop = divmod(n, sum(weights))
    counts = []
    for c, w in enumerate(weights):
        lo, hi = 0, w
        while lo < hi:
            j = (lo + hi) // 2
            # Count odd numerators in each other sequence below (2j+1)/w.
            # Include equality only for lower component numbers.
            rank = sum(((2*j + 1)*v + w - (d >= c)) // (2*w)
                       for d, v in enumerate(weights))
            if rank < stop:
                lo = j + 1
            else:
                hi = j
        counts.append(cycles*w + lo)
    return counts


def ticket(weights, n):
    before = prefix(weights, n)
    after = prefix(weights, n + 1)
    winner, = [i for i, (a, b) in enumerate(zip(before, after)) if a != b]
    return winner


@lru_cache(maxsize=128)
def permutation(seed, number, lap, size, collision):
    def key(j):
        words = pack('<4Q', seed, number, lap, j)
        digest = bytes(32) if collision else sha256(b'mf/order/1\0' + words).digest()
        return digest, j
    return sorted(range(size), key=key)


def check_indices(table, size):
    require(all(0 <= i < size for i in table), 'IndexOutsidePopulation')
    require(all(a < b for a, b in zip(table, table[1:])), 'IndexOutOfOrder')


def resolve(spec, p, units):
    """Resolve identity before reducing weights or ordering ties."""
    spec['population_id'] = manifests.population_id(spec, units)
    components, tables, blocks = [], [], []
    chain = spec['chain']
    for index, seg in enumerate(chain):
        numbers = []
        for name in seg['names']:
            table = spec['tables'][name]
            check_indices(table, len(units))
            if table not in tables:
                tables.append(table)
                components.append(manifests.component(spec, table))
            number = tables.index(table)
            if number in numbers:
                seg['repeated_entries'] = [numbers.index(number), len(numbers)]
                raise Refused('repeated_component')
            numbers.append(number)
        seg['numbers'] = numbers
        seg['components'] = [components[n] for n in numbers]
        stop = chain[index+1]['boundary'] if index+1 < len(chain) else p['planned_updates']
        edge = seg['boundary']
        for t in seg['stages']:
            require(edge == t['start'] < t['end'] and t['batch'] > 0, 'empty_stage')
            edge = t['end']
            w = t['weights']
            require(len(w) == len(numbers), 'weight_count')
            require(min(w) >= 0, 'negative_weight')
            require(max(w) <= p['max_weight'], 'weight_bound')
            require(any(w), 'zero_weights')
            reduced = [0]*len(tables)
            factor = gcd(*w)
            for n, weight in zip(numbers, w):
                require(not weight or tables[n], 'empty_component')
                require(len(tables[n]) <= p['max_units'] and
                        len(tables[n])*40 <= p['max_sort_bytes'], 'sort_budget')
                reduced[n] = weight//factor
            end = min(edge, stop)
            if t['start'] < end:
                blocks.append((t['start'], end, t['batch'], reduced))
        require(edge == p['planned_updates'], 'stage_end')
    require(sum((end-start)*batch for start, end, batch, _ in blocks) <= MAX, 'position_overflow')
    return tables, blocks


def totals(blocks, k, size):
    counts = [0]*size
    for start, end, batch, weights in blocks:
        if k <= start:
            break
        for c, count in enumerate(prefix(weights, (min(end, k)-start)*batch)):
            counts[c] += count
    return counts


def counters(counts, tables):
    return [[c, *(divmod(n, len(tables[c])) if tables[c] else (0, 0))]
            for c, n in enumerate(counts)]


def deliver(spec, tables, units, blocks, cursor, world):
    """Continue from the supplied counters, preserving global position."""
    counts = [0]*len(tables)
    for c, lap, slot in cursor['counters']:
        counts[c] = lap*len(tables[c]) + slot
    i = cursor['i']
    for start, end, batch, weights in blocks:
        for k in range(max(start, cursor['k']), end):
            for j in range(batch):
                c = ticket(weights, (k-start)*batch + j)
                table = tables[c]
                lap, slot = divmod(counts[c], len(table))
                position = slot
                if spec['permutation'] == 'shuffled':
                    position = permutation(cursor['seed'], c, lap, len(table),
                                           spec.get('collision', False))[slot]
                index = table[position]
                yield dict(i=i, rank=i % world, update=k, component=c, slot=slot,
                           eligible_index=index, **{'pass': lap}, **units[index])
                counts[c] += 1
                i += 1


def exact_end(spec, tables, units, blocks, cursor):
    tokens = 0
    ends = {0: 0}
    for row in deliver(spec, tables, units, blocks, cursor, 1):
        tokens += row['real']
        ends[row['update']+1] = tokens
    current = spec['current']
    for k in spec['permitted']:
        if (k >= current and ends.get(k) == spec['target'] and
                (k == current or k in spec['writable'])):
            return dict(k=k, tokens=ends[k], advance=k > current)
    raise Refused('exact_end')


def make_chain(spec, p, tables, blocks):
    """Build stored cursors. Install a new segment after committing its input cut."""
    order = ids.blob(ids.program(p))
    chain = spec['chain']
    cuts = spec.get('cuts', range(1, p['planned_updates']+1))
    previous = None
    refs, cursors = [], []
    count = 0
    for k in range(p['planned_updates']+1):
        counts = totals(blocks, k, len(tables))
        if k:
            cursor = dict(program=order, chain=refs.copy(), seed=spec['seed'],
                          boundary=previous or 'zero', k=k, i=sum(counts),
                          counters=counters(counts[:count], tables), world=spec['world'], carry=None)
            cursor['id'] = ids.blob(ids.cursor(cursor))
            if k in cuts:
                # Toy cuts hold the stored cursor ID and the update as opaque fixture bytes.
                previous = ids.fixture([cursor['id'], k])
                cursor['cut'] = previous
            cursors.append(cursor)
        n = len(refs)
        if n < len(chain) and k == chain[n]['boundary']:
            seg = chain[n]
            seg.update(index=n, program=order, predecessor=refs[-1] if n else None,
                       plan_revision=n+1, branch=seg.get('branch', int(n != 0)), predecessor_cut=previous,
                       decision=ids.fixture(['decision', k, seg['stages']]) if n else None,
                       counters=[[c, v] for c, v in enumerate(counts[:count])])
            count = max(count, max(seg['numbers'])+1)
            seg['id'] = ids.blob(ids.segment(seg))
            refs.append(seg['id'])
    zero = dict(program=order, chain=refs[:1], seed=spec['seed'], k=0, i=0, boundary='zero',
                counters=counters([0]*len(chain[0]['numbers']), tables), world=spec['world'], carry=None)
    zero['id'] = ids.blob(ids.cursor(zero))
    rules = [ids.fixture('allowed rule')] if len(chain) > 1 else []
    curriculum = dict(order=order, segments=refs[:1], rules=rules)
    curriculum['id'] = ids.blob(ids.curriculum(curriculum))
    spec.update(program=p, cursor=zero, curriculum=curriculum, step_order=order,
                trajectory=dict(order=order, segments=refs[:1], seed=spec['seed'], alternatives=rules))
    return [zero, *cursors]


def admit(spec, tables, blocks, candidate, stored, previous_cut=None):
    t, cur = spec['trajectory'], spec['curriculum']
    order = ids.blob(ids.program(spec['program']))
    require(t['order'] == cur['order'] == order, 'trajectory_order')
    require(t['segments'] == cur['segments'], 'trajectory_chain')
    require(set(cur['rules']) <= set(t['alternatives']), 'rule')
    require(spec['step_order'] == order, 'step_order')
    prev, size = None, 0
    refs = []
    for n, seg in enumerate(spec['chain']):
        require(seg['program'] == order, 'segment_order')
        require(seg['index'] == n, 'segment_index')
        require(seg['predecessor'] == prev, 'predecessor')
        k = seg['boundary']
        require(k == 0 if not n else k > spec['chain'][n-1]['boundary'], 'segment_boundary')
        counts = totals(blocks, k, len(tables))
        require(seg['counters'] == [[c, x] for c, x in enumerate(counts[:size])], 'segment_counts')
        size = max(size, max(seg['numbers'])+1)
        prev = ids.blob(ids.segment(seg))
        require(prev == seg['id'], 'segment_digest')
        refs.append(prev)
    require(candidate['program'] == order, 'cursor_order')
    require(candidate['chain'][:len(t['segments'])] == t['segments'] and
            candidate['chain'] == stored['chain'] == refs[:len(stored['chain'])], 'cursor_chain')
    require(candidate['seed'] == t['seed'], 'cursor_seed')
    require(candidate['boundary'] == stored['boundary'], 'cut_reference')
    if previous_cut is not None:
        require(candidate['boundary'] == previous_cut, 'cut_reference')
    count = max(max(s['numbers']) for s in spec['chain'][:len(candidate['chain'])])+1
    counts = totals(blocks, candidate['k'], len(tables))
    require(candidate['i'] == sum(counts), 'cursor_position')
    require(candidate['counters'] == counters(counts[:count], tables), 'cursor_counter')
    require(ids.blob(ids.cursor(candidate)) == stored['id'], 'cursor_digest')


def restore(stored, cut):
    require(ids.blob(ids.cursor(stored)) == stored['id'], 'cursor_digest')
    require(ids.fixture([stored['id'], stored['k']]) == cut, 'cut_reference')
    return dict(stored, boundary=cut)


def verify_batch(planned, fetched, receipt, reference):
    require(ids.fixture(fetched) == reference, 'prefetch_reference')
    require(fetched == planned, 'delivery')
    require(receipt == ids.fixture(planned), 'receipt')


def edit_proposal(spec, candidate, other):
    """Change one semantic field, then rebuild its enclosing objects and cut."""
    fault = spec['fault']
    cur = spec['curriculum']
    last = spec['chain'][-1]
    if fault == 'trajectory_order':
        alternate = dict(spec['program'], permutation='sequential')
        cur['order'] = ids.store(spec, ids.program(alternate))[2:]
    elif fault == 'trajectory_chain':
        alternate = dict(spec['chain'][0], plan_revision=3)
        cur['segments'] = [ids.store(spec, ids.segment(alternate))[2:]]
    elif fault == 'step_order':
        spec['step_order'] = other
    elif fault == 'segment_order':
        last['program'] = other
    elif fault == 'segment_index':
        last['index'] = 2
    elif fault == 'predecessor':
        last['predecessor'] = other
    elif fault == 'segment_counts':
        last['counters'][0][1] += 1
    elif fault == 'cursor_order':
        candidate['program'] = other
    elif fault == 'cursor_chain':
        # Preserve the approved initial segment. The proposed chain has a
        # different first revision, with identical weights and counters.
        ids.store(spec, ids.segment(last))
        last['plan_revision'] += 1
    elif fault == 'cursor_seed':
        candidate['seed'] = 0
    elif fault == 'cursor_position':
        candidate['i'] += 1
    elif fault == 'cursor_counter':
        candidate['counters'][0][1] += 1
    elif fault == 'cut_reference':
        candidate['boundary'] = other

    cur['id'] = ids.blob(ids.curriculum(cur))
    last['id'] = ids.blob(ids.segment(last))
    candidate['chain'][-1] = last['id']
    candidate['id'] = ids.blob(ids.cursor(candidate))
    candidate['cut'] = ids.fixture([candidate['id'], candidate['k']])


def run(spec):
    fault = spec.get('fault')
    manifests.make(spec)
    units, excluded = shards.population(spec, shards.read(spec, require))
    limit = spec.get('max_units', 1000)
    p = dict(manifests=sorted(spec['manifest_ids']), window=spec['window'], reset='per_unit',
             permutation=spec['permutation'], max_weight=2**62-1, max_units=limit,
             max_sort_bytes=spec.get('max_sort_bytes', 40*limit),
             planned_updates=spec['planned_updates'])
    spec['program'] = p
    tables, blocks = resolve(spec, p, units)
    saved = make_chain(spec, p, tables, blocks)
    if 'target' in spec:
        for n in range(1, len(spec['chain'])+1):
            proposal = dict(spec, chain=spec['chain'][:n])
            _, proposed = resolve(proposal, p, units)
            if n > 1:
                proposal['current'] = proposal['chain'][-1]['boundary']
            spec['checking_segment'] = n-1
            endpoint = exact_end(proposal, tables, units, proposed, saved[0])
    other = ids.fixture('other')
    if fault:
        candidate = deepcopy(saved[-1])
        previous = next((c['cut'] for c in reversed(saved[:-1]) if 'cut' in c), 'zero')
        edit_proposal(spec, candidate, other)
        stored = deepcopy(candidate)
        spec.update(stored=stored, candidate=candidate)
        admit(spec, tables, blocks, candidate, stored, previous)
    else:
        admit(spec, tables, blocks, saved[0], saved[0])
    rows = list(deliver(spec, tables, units, blocks, saved[0], spec['world']))
    for left, right in zip(saved, saved[1:]):
        planned = rows[left['i']:right['i']]
        fetched = deepcopy(planned)
        if fault == 'delivery':
            payload = bytearray.fromhex(fetched[0]['data'])
            payload[0] ^= 1
            fetched[0]['data'] = payload.hex()
        reference = other if fault == 'prefetch_reference' else ids.fixture(fetched)
        receipt = other if fault == 'receipt' else ids.fixture(planned)
        if fault:
            spec['batch'] = dict(planned=planned, fetched=fetched, reference=reference, receipt=receipt)
        verify_batch(planned, fetched, receipt, reference)
    result = dict(positions=rows, excluded=excluded, cursors=saved[1:],
                  preview=totals(blocks, p['planned_updates'], len(tables)),
                  replayable=spec.get('snapshot', True))
    result['by_rank'] = [[] for _ in range(spec['world'])]
    for row in rows:
        result['by_rank'][row['rank']].append(row['i'])
    if 'target' in spec:
        result['exact_end'] = endpoint
    if not result['replayable']:
        result['exact_lock'] = 'refused'
    if 'reshard_at' in spec:
        k = spec['reshard_at']
        world = spec['world'] % 3 + 1
        suffix = deliver(spec, tables, units, blocks, saved[k], world)
        result['reshard'] = dict(world=world, status='ContinuedResharded', exact=False,
                                 ranks=[row['rank'] for row in suffix])
    return result


def compare(left, right, k, exact=False):
    if exact:
        require(left.get('snapshot', True) and right.get('snapshot', True), 'non_replayable')
        require(left['seed'] == right['seed'], 'seed')
    require(min(left['planned_updates'], right['planned_updates']) >= k, 'coverage')
    require(left['curriculum']['id'] == right['curriculum']['id'], 'curriculum')
    require(ids.realized(left['chain'], k) == ids.realized(right['chain'], k), 'realized_mixture')
    if exact:
        require([s['id'] for s in left['chain'] if s['boundary'] < k] ==
                [s['id'] for s in right['chain'] if s['boundary'] < k], 'exact_chain')


def install(refs, proposal, cut):
    """Replaying an already installed proposal leaves its chain unchanged."""
    require(ids.blob(ids.segment(proposal)) == proposal['id'], 'segment_digest')
    require(proposal['predecessor_cut'] == cut, 'cut_reference')
    index = proposal['index']
    if index < len(refs):
        require(refs[index] == proposal['id'], 'predecessor')
        return refs
    require(index == len(refs) and refs[-1] == proposal['predecessor'], 'predecessor')
    return [*refs, proposal['id']]
