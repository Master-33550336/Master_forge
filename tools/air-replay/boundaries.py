"""Cases supplied after digest checks or before canonical writer ordering."""
from copy import deepcopy

from direct import case, rows
from inputs import raw
from records import ORDER, SCHEMA, Region, builtin, length, port, signature, tensor
from stages import OPEN, types
from supported import locations


def closure(r):
    # The fixture explicitly starts with validated keys. Use separate tokens
    # for them so that even a cyclic table can reach the real closure check.
    ids = {k: '0x' + f'{ord(k):02x}' * 32 for k in 'MDRPQ'}
    f = port(tensor('f32'))
    g = Region([f])
    g.finish(g.row(builtin('sqrt'), g.params, [f]))
    m = deepcopy(builtin('sqrt').value)
    d = g.rows[0].value
    d[1] = ids['M']
    d[5][0][1] = ids['P']
    g.value[7][0][1][1] = ids['D']
    if ['M', 'R'] in r['edges']:
        m[16] = [[['region'], ids['R']]]
    assert r['edges'] == [['R', 'D'], ['D', 'M'], ['D', 'P']] + ([['M', 'R']] if m[16] else [])
    nodes = {'M': ('meaning', m), 'D': ('node', d), 'R': ('region', g.value),
             'P': ('parameter', g.params[0].value), 'Q': ('parameter', [SCHEMA, 1, f])}
    table = [[[tag], ids[key], '0x' + raw(tag, data)] for key, (tag, data) in nodes.items() if key in r['nodes']]
    table.sort(key=lambda e: (ORDER.index(e[0][0]), e[1]))
    return raw('exchange', ['air-se/3', SCHEMA, ids[r['root']], table])


def data(r):
    stage = r['stage']
    if stage == 'after digest validation':
        return 'closure', closure(r)
    if stage == 'definition result count':
        v = r['submitted']
        sig = signature([], [])
        sig[2] = [v['result']]
        return 'counted', raw('signature', sig), raw('expr', v['emit'])
    v = r['input']
    if stage == 'child-entry':
        x, n = v['bindings']
        arg = tensor('f32', length(0) if x is None else x, n)
        f = tensor('f32')
        return ('child-within', types([arg]), types([f]), types([tensor('f32', length(0), length(1))]),
                types([f]), raw('scope', [[OPEN, OPEN], [v['constraint']]]), raw('interface', [[], []]), 0)
    assert stage == 'writer'
    assert v['child0_axis'] in (['literal', 3], ['add', ['literal', 1], ['literal', 2]])
    return ('writer', int(v['child0_axis'][0] == 'add'), v['child1_rank'],
            len(v['equal']), v['sub_operands'])


def checks():
    for r in rows('refusals'):
        if r.get('stage') not in ('after digest validation', 'definition result count', 'child-entry', 'writer'):
            continue
        faults = list(locations(r))
        assert [k for k, _ in faults] == r['defects']
        stage, *args = data(r)
        case(r['id'], 'local', stage, r['name'] + '/' + r['reason'], *args)
    case("writer-clean", "local", "writer", "accept", 0, 1, 1, 2)
    clean = dict(nodes=list('MDRP'), root='R', edges=[['R', 'D'], ['D', 'M'], ['D', 'P']])
    case('closure-clean', 'local', 'closure', 'accept', closure(clean))


if __name__ == '__main__':
    checks()
