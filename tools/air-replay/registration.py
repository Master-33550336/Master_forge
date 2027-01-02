"""Operation lookup is by digest, before checking settings on the row."""
from copy import deepcopy
from direct import case, rows
from inputs import raw
from local_rows import row_settings, row_types
from records import Operation, Region, builtin, exchange, port, same, tensor
from stages import rights_inputs
from verify import table_check


def check(name, g, expected):
    data = raw('exchange', exchange(g))
    assert table_check(bytes.fromhex(data)) is None
    case(name, 'program', 'exchange', expected, data)


def checks():
    p = port(tensor('f32'))
    add = builtin('add')
    changed = deepcopy(add.value)
    changed[12][0] += ' '
    edited = Operation(changed)
    assert edited.m != add.m and edited.value[1:4] == add.value[1:4]
    for op, label, answer in [(add, 'stock', 'accept'), (edited, 'same-name', 'Unsupported/operation')]:
        g = Region([p])
        check(label, g.finish(g.row(op, g.params * 2, [p])), answer)

    original, _, promises = rights_inputs()
    [renamed] = [data for data in promises.values() if data != original]
    case('renamed-promise', 'program', 'exchange', 'Unsupported/operation', renamed)

    # The fixture has no v1 registration. Put each staged input behind
    # the lookup, without claiming that it reaches the later checks here.
    # The specific later faults are checked separately in local_rows.py.
    for row in rows('J-pending'):
        c = row['case']
        if c.get('stage') != 'row':
            continue
        v = c['input']
        meaning = deepcopy(same().value)
        meaning[2] = v['operation']
        op = Operation(meaning, same().body)
        operands, results = row_types(v)
        g = Region([port(t) for t in operands], 3)
        child = Region([p])
        kids = [child.finish(child.params)] * v['children required 0']
        g.params[0].ref[2] = v['operand 0 reference port of 1']
        ins = g.params + [g.params[1]] * (v['operands required 2'] - 2)
        outs = [port(results[0], v['result 0 role']), port(results[1])]
        outs += [p] * (v['results required 2'] - 2)
        yields = g.row(op, ins, outs, row_settings(v), kids, v['instance without children'])
        check(c['id'] + '-bytes', g.finish(yields), 'Unsupported/operation')


if __name__ == '__main__':
    checks()
