"""Definition checks at the boundary before and after source availability."""
from audit_stages import staged
from direct import case, rows
from inputs import raw
from records import Operation, Region, exchange, length, port, same, signature, tensor


def subject(v):
    low, high = v['fresh Q range']
    bounds = [['literal', low], ['literal', high]]
    fresh = ['builtin', 'count', [0], bounds, ['within_range'], ['ShapeMismatch'], 0]
    n, m, q = map(length, range(3))
    quotient = ['quotient', n, v['operand 0 axis 0 divisor']]
    arg = port(tensor('f32', quotient, n, m))
    results = [port(tensor('f32', *v['result 0 shape'])), port(tensor('i32', q))]
    lengths = [[['operand', 0, [1]]], [['operand', 0, [2]]] * v['sources for M'], [['fresh', fresh]]]
    sig = signature([arg], results, lengths=lengths)
    sig[5] = [['divisible', n, v['constraint divisible N divisor']]]
    slot = v['table local index with one local']
    record = same().value.copy()
    record[2] = 'fresh_range'
    record[4] = sig
    record[5] = [['required']] * v['defaults for zero settings']
    record[6] = ['table', [1, [['let', ['int', 1]], ['gives', ['list', ['int'], [['local', slot]]]],
                              ['emit', None, []]]]]
    record[7] = ['derived']
    op = Operation(record, same().body)
    g = Region([port(tensor('f32', 2, 2, 2))])
    out = g.row(op, g.params, [port(tensor('f32', 2, 2)), port(tensor('i32', 1))])
    return exchange(g.finish(out)), record, bounds, sig[5], slot


def checks():
    for row in rows('J-pending'):
        c = row['case']
        if c.get('stage') != 'definition':
            continue
        v = c['input']
        graph, m, bounds, constraints, slot = subject(v)
        faults = list(staged('definition', v))
        assert [k for k, _ in faults] == c['defects']
        # A fresh source is unavailable in v1. Earlier failures still win.
        groups = {'defaults for zero settings': 'definition', 'operand 0 axis 0 divisor': 'definition',
                  'result 0 shape': 'definition', 'sources for M': 'definition',
                  'fresh Q range': 'scope', 'constraint divisible N divisor': 'scope',
                  'table local index with one local': 'local-slot'}
        earlier = groups[faults[0][0]] == 'definition'
        first = str(faults[0][1]) if earlier else 'ShapeMismatch/unbound length'
        case(c['id'] + '-bytes', 'program', 'exchange', first, raw('exchange', graph))
        seen = set()
        for i, (key, rule) in enumerate(faults):
            mode = groups[key]
            if mode in seen:
                continue
            seen.add(mode)
            if mode == 'scope':
                scope = [[['open', None], ['open', None], ['fresh', bounds]], constraints]
                args = raw('scope', scope), raw('interface', [[], []])
            elif mode == 'local-slot':
                args = (slot,)
            else:
                args = (raw('meaning', m),)
            case(c['id'] + ('-second' if i else ''), 'local', mode, str(rule), *args)


if __name__ == '__main__':
    checks()
