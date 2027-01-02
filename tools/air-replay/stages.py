"""Materialize the local comparison inputs at their specified check boundaries."""
from copy import deepcopy
from direct import case, rows
from inputs import raw
from records import Operation, Region, builtin, exchange, length, port, same, tensor
from verify import split, tag, table_check
from audit_stages import staged

N = length(0)
OPEN = ['open', None]


def scope(site, v):
    lengths = [OPEN] * 3
    constraints = v.get('constraints', [])
    if site == 'scope':
        lengths[0] = ['open', v['range']]
        lengths.append(['fresh', [['literal', 0], None]])
    if site == 'declarations' and 'constraints' not in v:
        a, b = v['declaration 0 range']
        lengths = [['open', [['literal', a], ['literal', b]]],
                   ['open', [length(v['declaration 1 lower length number of 2']), None]]]
        constraints = [['divisible', N, v['first constraint divisible N divisor']]]
    entry = site == 'entry'
    return ('scope', raw('scope', [lengths, [] if entry else constraints]),
            raw('interface', [[], constraints if entry else []]))


def parameter(v):
    a, b = v['axis 2 scale factors']
    dims = [length(v['axis 0 length number of 3']),
            ['quotient', N, v['axis 1 quotient divisor']],
            ['scale', a, ['scale', b, N]],
            v['axis 3 without conditioned equality'], v['axis 4 literal']]
    if v['parameter constructor'] == 'shaped':
        dims = ['*']
    t = tensor('i32', *dims, floor=v['i32 floor'])
    return 'port', raw('port', port(t, v['parameter role']))


def settings(v):
    m = builtin('extent').value.copy()
    if v['operation'] == 'fixture':
        m[4] = m[4].copy()
        m[4][3] = [['length', 0], ['length', 1]]
        m[5] = [['required'], ['required']]
    return 'setting', raw('meaning', m), raw('attributes', [v['settings'], v['instance']])


def types(ts):
    # Use the boundary's port list to transfer exact types, with no assignments.
    return raw('region_boundary', [[[], []], [], [], [], [[], []], [port(t) for t in ts]])


def loop(site, v):
    args = [tensor('f32', *a) for a in v['operands']]
    results = [tensor('f32', *a) for a in v['results']]
    carries = v.get('carries', 0)
    count = v.get('sliced', v.get('sequences'))
    assert v['slices'] == v['operands'][carries:carries + count]
    # The child always has the expected slice type, including for a bad axis.
    head = [tensor('f32', 3)] if site == 'scan' else []
    child = head + [tensor('f32', 1)] * (v['child_parameters'] - len(head))
    return (site, types(args), types(results), types(child), types(head + [tensor('f32', 1)]),
            carries, count, v['axis'])


def control(site, v):
    f = tensor('f32', 4)
    if site == 'arms':
        a = tensor('f32', v['arm 0 result length required 4'])
        b = [f] * v['arm 1 parameters required 1']
        return site, types([tensor('bool'), f]), types([f]), types([f]), types([a]), types(b), types([f])
    result = tensor('f32', *([4] * v['carry 0 result rank required 1']))
    outputs = [result, f][:v['results for two carries']]
    test = tensor(v['test yield element'], unit=v['test yield unit'])
    body = [f] * v['body yields for two carries']
    return site, types([f, f]), types(outputs), types([f, f]), types([test]), types([f, f]), types(body)


def special(site, v):
    t = tensor('f32', 1)
    if site == 'index':
        args = [tensor('f32', *([1] * v['operand rank required 2']))]
        outputs = [tensor('f32', *([1] * v['result rank required 1']))]
    elif site == 'stack':
        args = [t, ['state', t] if v['operand 1 constructor'] == 'State' else t]
        outputs = [tensor('f32', v['new axis length for two operands'], 1)]
    elif site == 'state-read':
        a = tensor('f32', 1)
        a[2][0][1] = ['time']
        first = ['state', ['tuple', [a, t]]] if v['first operand constructor'] == 'State' else t
        args = [first, t][:v['operands required 1']]
        b = tensor('f32', 1)
        b[2][0][1] = [v['part 0 required axis role time']]
        outputs = [b, ['state', t] if v['part 1 constructor'] == 'State' else t]
    else:
        args = [['state', t] if v['first operand constructor'] == 'State' else t,
                tensor('f32', v['part 0 required length 1'])]
        out = ['state', t] if v['result constructor'] == 'State' else t
        outputs = [out] * v['results required 1']
    return site.replace('-', '_'), types(args), types(outputs)


def child(site, v):
    f = tensor('f32', 4)
    args, results = [f, f], [f, f]
    params, yields = [f, f], [f, f]
    lengths, constraints, entry = [], [], []
    if site == 'switch':
        supplied = bool(v['child length M bindings'])
        lengths = [OPEN]
        if supplied:
            params[0] = tensor('f32', N)
        args.insert(0, tensor('i32'))
        index = v['const index of two arms']
    elif site == 'child':
        index = 0
        low, high = v['declared range after substitution']
        a, b = v['entry factors after substitution']
        lengths = [OPEN, OPEN, OPEN, OPEN, ['open', [length(1), length(2)]]]
        args = [tensor('f32', v['N for constraint divisible by 2'], low, high), tensor('f32', b, 1)]
        p = tensor('f32', N, length(1), length(2))
        if v['parameter 0 constructor'] == 'State':
            p = ['state', p]
        params = [p, tensor('f32', length(3), length(4)), f][:v['parameters required 2']]
        rank = v['yield 0 rank required 1']
        yields = [tensor('f32', *([4] * rank)), f][:v['yields required 2']]
        entry = [['divisible', ['scale', a, length(3)], 1]]
        constraints = [['divisible', N, 2]]
    else:
        index = 0
        a, b = v['premise 0 product factors']
        low, high = v['premise 1 range after substitution']
        left, right = v['outer comparison sides']
        lengths = [OPEN] * 3
        args = [tensor('f32', b), tensor('f32', low, high)]
        params = [tensor('f32', N), tensor('f32', length(1), length(2))]
        one = ['literal', 1]
        premises = [['equal', one, ['scale', a, N]], ['within', one, [length(1), length(2)]]]
        entry = [['conditioned', ['literal', left], ['literal', right], premises]]
    return (site, types(args), types(results), types(params), types(yields),
            raw('scope', [lengths, constraints]), raw('interface', [[], entry]), index)


def writer(site, v):
    if site == 'writer-rows':
        return (site, v['submitted row 0 required result rank 1'], v['submitted row 1 sub operands'])
    return (site, v['unused child 0 roll axis on vector'], v['unselected child 1 axis literal'],
            v['parent operands required 2'])


def materialize(site, v):
    if site == 'region' and v['scan 2 constant type'] == 'log token':
        from records import KEY, LOG
        return ('uses', v['uses of Key parameter 2'], v['uses of token parameter 3'],
                types([tensor('i32', 2), LOG[0], KEY, LOG[0]]), types([tensor('i32'), LOG[0]]))
    if site in ('child', 'child-entry', 'switch'):
        return child(site, v)
    if site in ('writer-rows', 'writer-children'):
        return writer(site, v)
    if site in ('scope', 'declarations', 'premise', 'entry', 'constraint'):
        return scope(site, v)
    if site == 'port':
        return parameter(v)
    if site == 'setting':
        return settings(v)
    if site in ('map', 'scan'):
        return loop(site, v)
    if site in ('while', 'arms'):
        return control(site, v)
    if site in ('state-read', 'state-out', 'index', 'stack'):
        return special(site, v)


def private_id(data):
    entries = split(split(bytes.fromhex(data))[3])
    [digest] = [h for k, h, m in map(split, entries) if tag(k) == 0 and split(m)[1] == b'mf.test']
    return digest


def rights_inputs():
    # Section 13.1 visits meanings by digest. Preserve the original exchanges
    # and vary just the private promise name to exercise the opposite order.
    rights = {r['id']: r['hex'] for r in rows('refusals') if r['id'] in ('unapproved-promise', 'key-right')}
    original, key = rights['unapproved-promise'], rights['key-right']
    key_id = private_id(key)
    promises = {}
    for i in range(100):
        m = deepcopy(same().value)
        m[2] = 'copy_fixture' + (str(i) if i else '')
        m[14] = [True] * 13
        op = Operation(m, same().body)
        g = Region([port(tensor('f32', 3))])
        g.finish(g.row(op, g.params, [g.params[0].port]))
        data = raw('exchange', exchange(g))
        assert i or data == original
        assert table_check(bytes.fromhex(data)) is None
        promises.setdefault(private_id(data) < key_id, data)
        if len(promises) == 2:
            return original, key, promises
    raise AssertionError('expected both meaning orders')


def checks():
    original, key, promises = rights_inputs()
    tests = {r['id']: r['expected'] for r in rows('definition-tests')}
    for r in rows('graphs'):
        if r['id'] in tests:
            case(r['id'], 'local', 'observer', tests[r['id']], r['exchange'], r['view'][2:])
    for name, a, b, answer in [('unapproved-promise', 0, 1, tests['unapproved-promise']),
                               ('key-right', 1, 0, tests['key-right']),
                               ('approved-both', 1, 1, 'accept')]:
        case(name, 'local', 'rights', answer, original, key, a, b, int(original == promises[True]))
    case('key-before-promise', 'local', 'rights', tests['key-right'], promises[False], key, 0, 0, 0)
    for i, r in enumerate(rows('elements')):
        for field, answer in [('hex', 'accept'), ('longer', r['answer'])]:
            case(f'element-{i}-{field}', 'local', 'number', answer, r[field])
    for r in rows('J-pending'):
        c = r['case']
        if 'input' not in c:
            continue
        result = materialize(c['stage'], c['input'])
        if c['stage'] == 'rights':
            v = c['input']
            result = ('rights', promises[True], key,
                      int(v['M[0] promise approval']), int(v['M[1] key_open approval']), 1)
        if result:
            hits = list(staged(c['stage'], c['input']))
            assert [place for place, _ in hits] == c['defects']
            assert [str(rule) for _, rule in hits] == [e['name'] + '/' + e['reason'] for e in r['expected']]
            case(c['id'], 'local', result[0], str(hits[0][1]), *result[1:])


if __name__ == '__main__':
    checks()
