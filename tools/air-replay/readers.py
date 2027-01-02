"""Full phase-order inputs, including cross-phase faults and their controls."""
from copy import deepcopy
from direct import rows, case
from inputs import raw
from audit_stages import staged
from records import (KEY, REGISTERED, SCHEMA, Operation, Region, definition,
                     exchange, identity, length, port, same, signature, tensor)
from verify import table_check


def claim(name, choices, count):
    m = deepcopy(same().value)
    m[2] = name
    m[4][0][0][0] = [['f64'], ['f32']][:choices]
    m[14] = [True] * count
    return Operation(m, same().body)


def definition_table(v):
    p = port(tensor('f64', 1))
    g = Region([p])
    a = claim('first', 1, v['M[0] promise entries for one choice'])
    # Keep the order under unsigned digest comparison, even after rehashing.
    for i in range(100):
        b = claim('second' + str(i), 1, 1)
        if v['M[1] rule for region semantics'] == 'worker':
            m = b.value.copy()
            m[6] = ['worker', '0x' + '00' * 32]
            b = Operation(m, b.body)
        if a.m < b.m:
            break
    assert a.m < b.m
    return exchange(g.finish(g.row(a, g.params, [p]) + g.row(b, g.params, [p])))


def early(v, include_claim):
    p = port(tensor('f32', 1))
    child = Region([port(tensor('f32', v['child parameter 0 length']))])
    child.finish(child.params)
    g = Region([p])
    n = v['parent call operands required 1']
    results = g.row('call', g.params[:n], [p], children=[child])
    if include_claim:
        m = claim('reader', 2, v['promise entries for two choices'])
        results += g.row(m, g.params, [p])
    graph = exchange(g.finish(results))
    for i in v['unreachable parameter indices']:
        param = [SCHEMA, i, p]
        graph[3].append([['parameter'], identity('parameter', param), '0x' + raw('parameter', param)])
        graph[3].sort(key=lambda x: (['meaning', 'parameter', 'node', 'region'].index(x[0][0]), x[1]))
    return graph


def late(v):
    # Supply P/D/R preimages. The test binary adds the published M records
    # and their bodies via assemble. Only the granting of key access varies.
    records = []

    def ref(kind, value):
        records.append(kind + '=' + raw(kind, value))
        return [[kind], identity(kind, value), 0]

    key = port(KEY)
    word = port(tensor('u32'))
    ps = [key, word] + [key] * v['direct key_open rows in program']
    args = [ref('parameter', [SCHEMA, i, p]) for i, p in enumerate(ps)]

    def node(op, result, inputs):
        d = [SCHEMA, REGISTERED[op], [result], [[], None], [], inputs]
        return [result, ref('node', d)]

    def region(params, yields):
        interface = [[['completion']] * len(yields), []]
        return ref('region', [SCHEMA, params, [[], []], [], [], [], interface, yields])[1]

    child = region([key], [[key, args[0]]])
    d = [SCHEMA, REGISTERED['core.ctrl/call@1'], [key], [[], None], [child],
         args[:v['parent call operands required 1']]]
    out = [node('core.key/fold_in@1', key, [ref('node', d), args[1]])]
    if len(args) == 3:
        out.append(node('core.key/key_open@1', port(tensor('u32', 2)), args[2:]))
    root = region(ps, out)
    return int(v['key_open wrapper approval']), root[2:], *records


def checks():
    for r in rows('J-pending'):
        c = r['case']
        site = c.get('stage')
        if site not in ('reader', 'definition-table'):
            continue
        v = c['input']
        faults = list(staged(site, v))
        assert [k for k, _ in faults] == c['defects']
        answer = str(faults[0][1])
        if site == 'definition-table':
            data = definition_table(v)
        elif not v['key_open wrapper approval'] or v['direct key_open rows in program']:
            case(c['id'], 'local', 'wrapper', answer, *late(v))
            continue
        else:
            data = early(v, v['promise entries for two choices'] != 2)
        encoded = raw('exchange', data)
        table = table_check(bytes.fromhex(encoded))
        assert (str(table) if table else None) == ('Surplus/entry' if v.get('unreachable parameter indices') else None)
        case(c['id'], 'program', 'exchange', answer, encoded)


if __name__ == '__main__':
    checks()
