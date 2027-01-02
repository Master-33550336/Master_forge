"""Element variables in first-use order, including digest-specific promises."""
from copy import deepcopy
from itertools import product
from direct import case, rows
from inputs import raw
from records import Region, definition, exchange, length, port, signature, tensor
from stages import types


def convert(variables, bits):
    inside, outside = variables
    source, target = (port(tensor(k)) for k in variables)
    body = Region([source], strict=True, stop=True)
    body.finish(body.row('cast', body.params, [target], strict=True))
    x, y = (port(tensor(k, length(0))) for k in (inside, outside))
    sig = signature([x], [y], ('f64', 'i32'), lengths=[[['operand', 0, [0]]]])
    sig[0] *= 2
    return definition('mf.test/convert', body, sig, ['elementwise'], promise=bits)


def swapped():
    # The table may reverse the arguments passed to the body. Promises
    # keep the signature order. Stopping operations use the body's order.
    for reverse, op in product((False, True), ('cast', 'add')):
        x, y = [port(tensor(k)) for k in (0, 1)]
        body = Region([x, y], strict=True, stop=True)
        source, target = (1, 0) if reverse else (0, 1)
        operands = [body.params[source]] * (2 if op == 'add' else 1)
        slot = source if op == 'add' else target
        body.finish(body.row(op, operands, [[x, y][slot]], strict=True))
        sig = signature([x, y], [x if op == 'add' else y], ('f64', 'i32'))
        sig[0] *= 2
        arguments = [['view', i, ['list', ['list', ['digit']], []]] for i in (source, target)]
        rule = ['table', [2, [['gives', ['list', ['int'], []]], ['emit', None, arguments]]]]
        bits = [True, False, True, True] if op == 'cast' else None
        m = definition('mf.test/table_' + op, body, sig, rule, promise=bits)
        for a, b in product(('f64', 'i32'), repeat=2):
            out = a if op == 'add' else b
            strict = (a == 'i32') if op == 'add' else (a, b) == ('f64', 'i32')
            case(f'table-{op}-{reverse}-{a}-{b}', 'local', 'promise-bit', str(int(strict)),
                 raw('meaning', m.value), raw('exchange', exchange(body)),
                 types([tensor(a), tensor(b)]), types([tensor(out)]))


def checks():
    for i, r in enumerate(rows('scenarios')):
        if r['family'] != 'binders':
            continue
        if 'choice' not in r:
            # Each site has the same local domain check. The surrounding
            # site cannot grant a right to use an unregistered definition.
            p = port(tensor(0, length(0)))
            sig = signature([p], [p], ('f64', 'i32'), lengths=[[['operand', 0, [0]]]])
            for n in r['lengths']:
                args = types([tensor(r['dtype'], n)])
                case(f"domain-{i}-{n}-{r['site']}", 'local', 'binding', r['expected'],
                     raw('signature', sig), args, args)
            continue
        assert r['first_use'] == ['In', 'Out']
        a, b = r['choice']
        promise = list(map(bool, r['promises']))
        transposed = [promise[j] for j in (0, 2, 1, 3)]
        op, wrong = (convert((0, 1), bits) for bits in (promise, transposed))
        assert op.m != wrong.m
        body = raw('exchange', exchange(op.body))
        for n in (0, 1, 3):
            case(f"cast-{a}-{b}-{n}", 'local', 'promise-bit', str(r['expected']),
                 raw('meaning', op.value), body, types([tensor(a, n)]), types([tensor(b, n)]))
        if a == b == 'f64':
            for k, bits in enumerate((promise, transposed)):
                m = convert((1, 0), bits)
                case(f'numbering-{k}', 'local', 'definition', r['wrong_numbering'], raw('meaning', m.value))
            for domain in ([], [['i32'], ['f64']], [['i32'], ['i32']]):
                m = deepcopy(op.value)
                m[4][0][0][0] = domain
                case(f'domain-{domain}', 'local', 'definition', r['wrong_numbering'], raw('meaning', m))
            for meaning, expected in ((op, 'accept'), (wrong, r['transposed'])):
                case('order-' + meaning.m, 'local', 'promise-right', expected,
                     raw('meaning', meaning.value), body, op.m[2:])


if __name__ == '__main__':
    checks()
    swapped()
