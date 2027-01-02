"""Exercise the table evaluator at its local expansion boundary."""
from direct import case
from inputs import raw
from records import AIR, expression, length, port, same, signature, tensor
from stages import types


def expand(name, inputs, result, instructions, expected):
    m = same().value.copy()
    m[4] = signature([port(t) for t in inputs], [port(result)])
    m[6] = ['table', [2, instructions]]
    answer = expected if isinstance(expected, str) else 'accept'
    bit = [] if isinstance(expected, str) else [expected]
    case(name, 'local', 'instructions', answer, raw('meaning', m),
         types(inputs), types([result]), *bit)


def checks():
    bad = 'DefinitionInvalid/rule'
    shape = 'ShapeMismatch/shape'
    # Use the published where instructions, including the actual condition.
    text = (AIR / 'definitions-v1.txt').read_text().split('definition core.tensor/where@1\n')[1]
    lines = text.split('rule table\n')[1].split('flow tokenwise')[0].splitlines()
    rule = []
    for line in lines:
        op, args = line.split(' ', 1)
        if op == 'emit':
            rule.append([op, None, expression(args.removeprefix('none '))])
        else:
            rule.append([op, *[expression(part) for part in args.split(' else ')]])
    for axis in (0, 1):
        a, b = [length(0), 2], [length(1), 3]
        if axis == 0:
            a.reverse()
            b.reverse()
        first = tensor('f32', *a)
        expand(f'where-axis-{axis}', [tensor('bool'), first, tensor('f32', *b)], first, rule, shape)

    def run(name, want, *lets, need=None, size=1):
        x, y = tensor('f32', size), tensor('f32', length(0))
        steps = [['let', expression(e)] for e in lets]
        if need:
            steps.append(['need', expression(need), ['ShapeMismatch']])
        steps += [['gives', ['shape', 0]], ['emit', None, []]]
        expand(name, [x, y], x, steps, want)

    run('negative-power', bad, 'power(int(2), int(-1))')
    run('negative-bit', bad, 'bits(int(1), int(-1), int(1))')
    run('past-axis', bad, 'stride(list(int, [int(2)]), int(1))')
    for index in range(3):
        factors = ['int(4294967296)', 'int(4294967296)']
        factors.insert(index, 'int(0)')
        run(f'zero-at-{index}', 'ProductTooLarge/i64', f'product(list(int, [{", ".join(factors)}]))')
    x = 'at(shape(0), int(0))'
    y = 'at(shape(1), int(0))'
    equal = f'equal({x}, {y})'
    one = f'equal({x}, int(1))'
    run('unknown-or-true', 0, need=f'or({equal}, {one})')
    run('true-or-unknown', 0, need=f'or({one}, {equal})')
    # An invalid index would fail if evaluation reached the skipped operand.
    run('skip-invalid-axis', 0, need=f'or({one}, equal(at(shape(1), int(1)), int(0)))')
    d = f'add({y}, int(0))'
    same_local = 'equal(local(0), local(0))'
    cond = f'or(not({same_local}), equal({x}, int(2)))'
    run('local-false', shape, d, need=cond)
    run('local-true', 0, d, need=cond, size=2)
    run('same-local', 0, d, need=same_local)
    run('distinct-locals', 1, d, f'add({y}, int(1))', need='equal(local(0), local(1))')


if __name__ == '__main__':
    checks()
