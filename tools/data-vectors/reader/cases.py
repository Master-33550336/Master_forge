"""Small plans. Each segment supplies its complete proposed suffix."""
from copy import deepcopy

FULL = dict(length=4, stride=3, context=2, horizon=1, alignment=1, scored=[0, 1, 2, 3], pad=None)
TRAIN = dict(length=22, stride=22, context=2, horizon=1, alignment=1,
             scored=list(range(22)), pad=None)


def segment(names, *stages):
    return dict(names=list(names), boundary=stages[0][0],
                stages=[dict(start=a, end=b, batch=size, weights=w) for a, b, size, w in stages])


def plan(name, sizes, chain, **extra):
    tables = {chr(97+i): list(range(size)) for i, size in enumerate(sizes)}
    args = dict(case=name, lengths=[1] * max(sizes), tables=tables, seed=313,
                permutation='shuffled', window=None, width=2, shard_limit=5, chain=chain,
                planned_updates=chain[0]['stages'][-1]['end'])
    args.update(extra)
    return args


def simple(name, sizes, weights, updates=4, batch=2, **extra):
    names = 'abcd'[:len(sizes)]
    return plan(name, sizes, [segment(names, (0, updates, batch, weights))], **extra)


def examples():
    yield simple('fixed', [5, 3], [10, 6], 8, 4, lengths=[2, 6, 1, 8, 3])
    yield simple('drop', [2], [1], lengths=[10], window=FULL, permutation='sequential')
    yield simple('pad', [3], [1], lengths=[10], window=dict(FULL, pad=65535),
                 permutation='sequential')
    yield simple('unequal', [6], [1], lengths=[2, 10, 7, 4], width=4, window=dict(FULL, pad=7))
    yield plan('stages', [1, 4, 3], [segment('abc', (0, 1, 3, [5, 3, 1]),
                                           (1, 3, 2, [0, 2, 4]), (3, 6, 1, [1, 1, 0]))])
    yield simple('huge', [1, 2], [10**12+1, 10**12], 1, 1)
    yield simple('empty_zero', [3, 0], [1, 0], 24, 1)
    yield simple('subset', [10], [1], 6, 2, tables={'a': [3, 7, 9]})
    yield simple('collision', [10], [1], 3, 2, tables={'a': [3, 7, 9]}, collision=True)
    yield simple('combined', [3, 2], [2, 1])
    yield plan('return', [3, 2, 4], [
        segment('ab', (0, 3, 1, [5, 3]), (3, 9, 2, [1, 1])),
        segment('bca', (2, 9, 2, [1, 1, 1])),
        segment('bc', (4, 9, 1, [1, 1])),
        segment('bca', (5, 9, 3, [1, 1, 1]))], recovery=True)
    yield plan('scenario', [7, 5, 3], [
        segment('ab', (0, 32, 4, [5, 3])), segment('bca', (16, 32, 4, [1, 1, 2]))],
        lengths=[25]*7, window=TRAIN, shard_limit=32, cuts=[8, 16, 24, 32])
    yield simple('first_cut', [3], [1], 10, 2, cuts=[8, 10], recovery=True)
    yield simple('live', [2], [1], snapshot=False)
    yield simple('reshard', [3, 2], [1, 2], 5, 2, reshard_at=1)
    for name, initial, suffix in [('arm_53', [5, 3], None), ('arm_11', [1, 1], None),
                                  ('branch_11', [5, 3], [1, 1]), ('branch_31', [5, 3], [3, 1])]:
        chain = [segment('ab', (0, 24, 1, initial))]
        if suffix:
            chain.append(dict(segment('ab', (16, 24, 1, suffix)), branch=1 if suffix[0] == 1 else 2))
        yield plan(name, [3, 2], chain)
    token = dict(lengths=[25], window=TRAIN, shard_limit=16, target=1000,
                 permitted=[10, 12], current=0, writable=[10, 12])
    yield simple('exact', [1], [1], 10, 4, **dict(token, permitted=[10], writable=[10]))
    yield simple('reuse', [1], [1], 10, 4, **dict(token, current=10, permitted=[10], writable=[]))
    yield simple('not_permitted', [1], [1], 12, 4, **dict(token, permitted=[8, 12]))
    yield plan('skipped', [1], [segment('a', (0, 12, 4, [1])),
                                segment('a', (8, 12, 3, [1]))], **token)
    yield simple('empty_positive', [3, 0], [1, 1])
    yield simple('all_zero', [3, 0], [0, 0])
    yield simple('negative', [3, 2], [-1, 2])
    yield simple('wide_weight', [3, 2], [2**62, 1])
    yield simple('zero_batch', [2], [1], batch=0)
    yield plan('zero_range', [2], [segment('a', (0, 0, 2, [1]), (0, 1, 2, [1]))])
    # Each stage and each component fits. Only the global position overflows.
    yield plan('overflow', [2, 1], [segment('ab', (0, 1, 2**63, [1, 1]),
                                            (1, 2, 2**63, [1, 1]))])
    yield simple('sort_budget', [3], [1], max_units=2, max_sort_bytes=120)
    yield simple('duplicate', [2, 1], [1, 1], tables={'a':[0, 1], 'b':[0, 1]})
    yield plan('duplicate_zero', [2], [segment('aa', (0, 4, 1, [1, 0]))])
    for fault in ('trajectory_order', 'trajectory_chain', 'step_order', 'segment_order',
                  'cursor_order', 'segment_index', 'predecessor', 'cursor_chain', 'cursor_seed',
                  'cursor_position', 'cursor_counter', 'cut_reference', 'prefetch_reference',
                  'delivery', 'receipt', 'span_gap', 'span_length', 'segment_counts'):
        chain = [segment('ab', (0, 4, 2, [5, 3]))]
        if fault != 'cursor_chain':
            chain.append(segment('ba', (2, 4, 2, [1, 1])))
        args = {'cuts': [4]} if fault == 'cursor_chain' else {}
        # The first cut after an edited segment must be the one under test.
        if fault in ('segment_order', 'segment_index', 'predecessor', 'segment_counts', 'cut_reference'):
            args = {'cuts': [2, 4]}
        yield plan(fault, [3, 2], chain, lengths=[7, 2, 3], fault=fault, **args)


REFUSALS = {
    'empty_positive': 'empty_component', 'negative': 'negative_weight', 'all_zero': 'zero_weights',
    'wide_weight': 'weight_bound', 'zero_batch': 'empty_stage', 'zero_range': 'empty_stage',
    'overflow': 'position_overflow', 'sort_budget': 'sort_budget', 'duplicate': 'repeated_component',
    'duplicate_zero': 'repeated_component', 'not_permitted': 'exact_end', 'skipped': 'exact_end',
}


def cases():
    for spec in examples():
        for world in range(1, 4):
            yield dict(deepcopy(spec), world=world), REFUSALS.get(spec['case'], spec.get('fault'))
