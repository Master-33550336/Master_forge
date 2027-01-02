"""First refusals across checks in one exchange, with both single-fault controls."""
from copy import deepcopy

from direct import rows
from records import REGISTERED, Operation, Region, length, number, port, tensor
from registration import check
from weights import table_op


def reduction(pair, a, b):
    op = table_op('reduce_max')
    assert op.m == REGISTERED['core.tensor/reduce_max@1']
    x = port(tensor('f32', 3), 'input')
    g = Region([x])
    axes = [0]
    children = []
    if pair == 'precedence-definition-5':
        # Phase 4 checks the definition before any attempted row lookup.
        m = deepcopy(op.value)
        if a:
            m[4][5] = [['divisible', ['literal', 3], 0]]
        if b:
            m[6][1][1].insert(1, ['let', ['local', 8]])
        op = Operation(m, op.body)
    else:
        if a:
            axes.append(0)
        if b:
            child = Region([port(x[0])])
            children.append(child.finish(child.params))
    return g.finish(g.row(op, g.params, [port(tensor('f32'))], [['axes', axes]], children))


def reshape(pair, a, b):
    op = table_op('reshape')
    assert op.m == REGISTERED['core.tensor/reshape@1']
    if pair == 'precedence-row-0':
        if a:
            m = deepcopy(op.value)
            m[12][0] += ' '
            op = Operation(m, op.body)
            assert op.m not in REGISTERED.values()
        p = port(tensor('f32', 1))
        g = Region([p])
        return g.finish(g.row(op, g.params, [p], [number('u8', 0)] if b else []))

    shape = [2**32, 2**32] if a else [1]
    g = Region([port(tensor('f32', *shape))], int(b))
    if b:
        g.scope[0][0] = ['fresh', [['literal', 0], None]]
    result = port(tensor('f32', length(0) if b else 1))
    return g.finish(g.row(op, g.params, [result]))


def sqrt(pair, a, b):
    count, dangling, role, element = {
        'precedence-row-8': (a, b, False, False),
        'precedence-row-9': (False, a, b, False),
        'precedence-row-10': (False, False, a, b),
    }[pair]
    # sqrt accepts bf16. Use i32 to exercise its element-domain check.
    g = Region([port(tensor('i32' if element else 'f32'), 'input')])
    if dangling:
        g.params[0].ref[2] = 99
    result = port(tensor('f32'), 'input' if role else 'value')
    return g.finish(g.row('sqrt', g.params, [result] * (2 if count else 1)))


def checks():
    vectors = {r['case']['id']: r for r in rows('J-pending')}
    for pair, build in [('precedence-definition-5', reduction), ('precedence-row-5', reduction),
                        ('precedence-row-0', reshape), ('precedence-row-22', reshape),
                        ('precedence-row-8', sqrt), ('precedence-row-9', sqrt),
                        ('precedence-row-10', sqrt)]:
        vector = vectors[pair]
        first, second = (r['name'] + '/' + r['reason'] for r in vector['expected'])
        # Without either defect reduce_max reaches the phase 6 promise check.
        baseline = 'NotApproved/promise' if build is reduction else 'accept'
        for a, b, answer in [(False, False, baseline), (True, False, first),
                             (False, True, second), (True, True, first)]:
            key = pair + f'-exchange-{int(a)}{int(b)}'
            check(key, build(pair, a, b), answer)


if __name__ == '__main__':
    checks()
