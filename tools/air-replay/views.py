"""Check carried NaN observer relations on the structural view.

The two arms of each comparison differ only in the order of the two
operands of add. The observer is a private, inspection-only meaning.
"""
from direct import case
from inputs import raw
from records import Operation, Region, exchange, number, port, same, tensor
from storage import add

VECTOR = port(tensor('f32', 4))
FLAG = port(tensor('bool'))


def observe(g, value, nested):
    m = same().value.copy()
    m[2], m[9] = 'observe_copy', ['observes']
    op = Operation(m, same().body)
    if nested:
        callee = Region([VECTOR])
        callee.finish(callee.row(op, callee.params, [VECTOR]))
        return g.row('call', [value], [VECTOR], children=[callee])
    return g.row(op, [value], [VECTOR])


def subject(kind, reverse):
    scan = kind == 'scanobs'
    loop = kind in ('loopobs', 'nestobs', 'resploop')
    carried = [VECTOR, VECTOR]
    args = carried + [VECTOR, VECTOR, FLAG] if loop else carried + [VECTOR] * 3 if scan else [VECTOR] * 2
    body = Region(args, strict=loop)
    xs = body.params[3:5] if scan else body.params[2:4] if loop else body.params
    total, = body.row(add(), list(reversed(xs)) if reverse else xs, [VECTOR])
    if kind in ('sum', 'resploop'):
        seen = [body.params[0]] if loop else [total]
    else:
        seen = observe(body, body.params[0] if loop or scan else total, kind in ('nestobs', 'callobs'))
    if scan:
        body.finish([total, *seen])
        g = Region(carried + [port(tensor('f32', 2, 4)), VECTOR, VECTOR])
        settings = [number('u64', 2), number('u64', 1), number('u8', 0), number('bool', 0)]
        return g.finish(g.row('scan', g.params, carried, settings, [body]))
    if loop:
        body.finish([total, *seen] + body.params[2:])
        test = Region(args, strict=True)
        test.finish(test.params[-1:])
        g = Region(args, strict=True, stop=True)
        settings = [number('u64', len(args)), number('u64', 2)]
        return g.finish(g.row('while', g.params, args, settings, [test, body], strict=True))
    return body.finish(seen)


def checks():
    for kind in ('sum', 'obs', 'callobs', 'loopobs', 'scanobs', 'nestobs', 'resploop'):
        fwd, rev = (subject(kind, reverse) for reverse in (False, True))
        assert fwd.root != rev.root
        assert (fwd.view == rev.view) == (kind in ('sum', 'resploop'))
        for suffix, g in [('fwd', fwd), ('rev', rev)]:
            data = raw('exchange', exchange(g))
            case(kind + '-' + suffix, 'graph', g.root, g.view, data)
            case(kind + '-' + suffix + '-use', 'program', 'exchange',
                 'accept' if kind in ('sum', 'resploop') else 'Unsupported/operation', data)


if __name__ == '__main__':
    checks()
