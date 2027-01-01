"""Supply stored records and their independent exchange encodings."""
from direct import rows
from inputs import raw
from records import Region, exchange, length, port, tensor
from storage import Store, chain


def retry_table():
    table = {}
    for r in rows('retries'):
        # Rebuild the child's use through a call. The checked bytes must
        # match the published child digest and stored head.
        p = port(tensor('f32'))
        results = [port(tensor('i32')), port(tensor('i32' if r['fresh'] == 'accept' else 'f64'))]
        child = Region([p], strict=True, stop=True)
        x, = child.row('cast', child.params, results[:1], strict=True)
        child.finish([x, x], results)
        assert child.root == r['child']
        root = child
        if r['mode'] == 'stored':
            root = Region([p], strict=True, stop=True)
            root.finish(root.row('call', root.params, results, children=[child], strict=True))
            store = Store()
            assert store.region(root).hex() == r['stored']
            assert sorted(store.objects) == r['objects']
        data = raw('exchange', exchange(root))
        assert root.root == r['root'] and data == r.get('exchange', data)
        table[r['root']] = (r, data)
    return table


def retries():
    table = retry_table()
    for i, scenario in enumerate(rows('scenarios')):
        if scenario['family'] != 'reader' or 'requests' not in scenario:
            continue
        print('reset')
        for j, (request, answer) in enumerate(zip(scenario['requests'], scenario['expected'], strict=True)):
            r, data = table[request['root']]
            assert request['mode'] == r['mode'] and request['child'] == r['child']
            assert answer == r['fresh'] == request['fresh']
            key = f'retry-{i}-{j}'
            if request['mode'] == 'direct':
                print('direct', key, answer, data, sep='\t')
            else:
                emit(dict(r, id=key), data, answer, 'program')


def range_retries(pool):
    # The same two generic children occur at every width. A range 2..N
    # in the second arm must be checked even when the first is chosen.
    p = port(tensor('f32', length(0)))
    plain = Region([p], 1)
    bounded = Region([p], 1)
    bounded.scope[1] = [['within', length(0), [['literal', 2], length(0)]]]
    children = [plain.finish(plain.params), bounded.finish(bounded.params)]
    table = {}
    for n in (0, 1, 2, 3):
        arg = port(tensor('f32', n))
        for extra in (False, True):
            g = Region([port(tensor('bool')), arg])
            y = g.row('cond', g.params, [arg], children=children)
            g.finish(y + (g.params[1:] if extra else []))
            store = Store()
            head = store.region(g).hex()
            for key, obj in store.objects.items():
                if key not in pool:
                    print('object', key, *obj, sep='\t')
                    pool[key] = obj
                assert pool[key] == obj
            r = dict(root=g.root, stored=head, objects=sorted(store.objects))
            table[n, extra] = r, raw('exchange', exchange(g))
    sequences = [(r['N'], r['expected']) for r in rows('scenarios')
                 if r['family'] == 'reader' and 'N' in r]
    assert len(sequences) == 4
    for n in (0, 1):
        for middle in ([], [2]):
            ns = [n, *middle, n]
            sequences.append((ns, ['ShapeMismatch/empty range' if x < 2 else 'accept' for x in ns]))
    for i, (widths, answers) in enumerate(sequences):
        for distinct in (False, True):
            print('reset')
            for j, (n, answer) in enumerate(zip(widths, answers, strict=True)):
                r, data = table[n, distinct and j > 0]
                emit(dict(r, id=f'retry-range-{i}-{int(distinct)}-{j}'), data, answer, 'program')


def switch_context(name, data):
    # These children have a passthrough strict token only because their
    # parent asks for it. Preserve that context even on a cold reload.
    from generate import graphs
    child = next(g for k, g in graphs() if k == name)
    assert raw('exchange', exchange(child)) == data
    p = port(tensor('f32', 4))
    root = Region([port(tensor('i32')), p, p], strict=True, stop=True)
    root.finish(root.row('switch', root.params, [p], children=[child, child], strict=True))
    return raw('exchange', exchange(root))


def emit(r, data, answer, check, context="-"):
    print('check', r['id'], answer, check, r['stored'], r['root'], data, context, *r['objects'], sep='\t')


def regions():
    pool = {}
    for obj in rows('objects'):
        print('object', obj['id'], obj['kind'], obj['hex'], sep='\t')
        pool[obj['id']] = [obj['kind'], obj['hex']]
    for r in rows('graphs'):
        if 'stored' not in r:
            continue
        key = r['id']
        if key in ('emit-first', 'emit-last', 'scan-observes', 'while-observes'):
            continue
        data = r.get('exchange')
        if data is None:
            data = raw('exchange', exchange(chain(*r['recipe'][1:])))
        context = switch_context(key, data) if r['use'] == 'switch child' else '-'
        emit(r, data, 'accept', 'program' if r['use'] == 'program' else 'region', context)
    for item in rows('J-pending'):
        r = item['case']
        if 'stored' in r and 'base' not in r and 'manifest' not in r:
            n = -1 if 'language' in r['id'] else 1
            control = Region([port(tensor('f32', n))])
            control.finish(control.params)
            assert control.root == r['root']
            emit(r, raw('exchange', exchange(control)), r['name'] + '/' + r['reason'], 'region')

    retries()
    range_retries(pool)


def side():
    graphs = {r['id']: r for r in rows('graphs')}
    for fanout in (7, 8):
        r = graphs[f'chain-300-{fanout}']
        g = chain(*r['recipe'][1:])
        assert g.root == r['root']
        print(r['id'], r['stored'], raw('exchange', exchange(g)))


if __name__ == '__main__':
    import sys
    if sys.argv[1:] == ['side']:
        side()
    else:
        assert not sys.argv[1:]
        regions()
