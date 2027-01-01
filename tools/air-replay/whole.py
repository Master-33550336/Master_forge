"""Build complete exchanges for check boundaries which can be reached on bytes."""
from copy import deepcopy
from direct import case, rows
from inputs import raw
from audit_stages import staged
from records import REGISTERED, definition, signature, KEY, Region, SCHEMA, exchange, length, number, port, roll, tensor
from wire import encode, frame, digest, SPEC
from verify import table_check


def tensor_sub():
    scalar = port(tensor(0))
    body = Region([scalar, scalar], strict=True, stop=True)
    body.finish(body.row('sub', body.params, [scalar], strict=True))
    vector = port(tensor(0, length(0)))
    mapped = Region([vector, vector], 1, True, True)
    settings = [number('u64', 2), number('u8', 0)]
    mapped.finish(mapped.row('map', mapped.params, [vector], settings, [body], strict=True))
    shaped = port(tensor(0, '*'))
    domain = 'f64 f32 bf16 f16 i64 i32 i16 i8 u64 u32 u16 u8'.split()
    sig = signature([shaped, shaped], [shaped], domain, 0)
    op = definition('core.tensor/sub', mapped, sig, ['elementwise'])
    assert op.m == REGISTERED['core.tensor/sub@1'], op.m
    return op


def fields(v):
    f = port(tensor('f32', 4))
    first = port(f[0], v['parameter 0 role'])
    second = port(tensor('f32', '*' if v['parameter 1 constructor'] == 'shaped' else 4))
    state = ['state', ['recurrent'], 1]
    a = port(['state', tensor('i32')], state)
    b = port(['state', KEY], state)
    g = Region([first, second, a, b, port(tensor('f32', length(0)))], 1)
    g.scope[0][0][1] = [['literal', n] for n in v['scope declaration 0 range']]
    x, y, s, t, _ = g.params
    settings = [number('u8', v['row 0 roll axis on vector']), number('i32', 1)]
    z, = g.row(roll(), [x], [f], settings)
    out, = g.row(tensor_sub(), [z, y][:v['row 1 sub operands']], [f])
    links = [[2, v['state 0 yield index of 3']], [3, 2]]
    starts = [['literal', '0x' + '01' * v['state 0 i32 scalar start byte count']], ['given']]
    resets = [['never'], [v['state 1 Key reset']]]
    entry = [['divisible', length(v['entry length number of 1']), 2]]
    yields = [port(tensor('f32', v['yield 0 length from f32[4]'])), a, b]
    source = [s, t][v['state 0 source at linked yield']]
    return exchange(g.finish([out, source, t], yields, links, starts, resets, entry))


def table(v):
    # Select valid ports for which P0 < P1 < P2 by digest.
    for n in range(128):
        g = Region([port(tensor('f32', n)), port(tensor('i32', n)), port(tensor('u32', 2)),
                    port(tensor('i64'))])
        take = 3 + v['references to absent parameter 3']
        graph = exchange(g.finish(g.params[:take]))
        ps = [e for e in graph[3] if e[0] == ['parameter']]
        if [x.ref[1] for x in g.params[:3]] == [e[1] for e in ps if e[1] != g.params[3].ref[1]]:
            break
    else:
        raise AssertionError('no ordered example')
    ps = [e for e in ps if e[1] != g.params[3].ref[1]]
    param = deepcopy(g.params[2].value)
    param[2] = port(tensor('u32', v['last preimage literal at digest of 2']))
    ps[2][2] = '0x' + raw('parameter', param)
    ps = [ps[i] for i in v['first two parameter indices in digest order']] + ps[2:]
    for i in v['unreachable parameter indices']:
        data = encode('parameter', [SCHEMA, i, port(tensor('f32'))])
        key = digest(data, 'w1 air-se/3 parameter')
        ps.append([['parameter'], '0x' + key.hex(), '0x' + data.hex()])
        ps.sort(key=lambda p: p[1])
    graph[3] = ps + [e for e in graph[3] if e[0] == ['region']]
    return graph


def region(v):
    # The subject contains one declared State, one Key and one named token.
    # Make each constant a separate parameter, even if its type repeats.
    from records import LOG
    scalar = port(tensor('i32'))
    state = port(['state', scalar[0]], ['state', ['recurrent'], 1])
    vector = port(tensor('i32', 2))
    key = port(KEY)
    first = v['first length number']
    numbered = port(tensor('i32', length(first), length(1 - first)))
    names = ['map 0 constant type', 'map 1 constant type', 'scan 2 constant type']
    types = {'i32': scalar, 'State': port(state[0]), 'Key': key, 'log token': LOG}
    constants = [types[v[name]] for name in names]
    empty = not v['element choices left']
    e = port(tensor(0 if empty else 'i64'))
    strict = bool(v['strict links for one stopping row'])
    g = Region([state, scalar, key, LOG, vector, numbered, e, *constants], 2, strict, True)
    s, i, k, log, x, _, t, *cs = g.params
    out = [g.params[v['state 0 source at linked yield']]]
    for j, (c, p) in enumerate(zip(cs, constants, strict=True)):
        child = Region([scalar, p])
        child.finish(child.params[:1])
        settings = [number('u64', 1), number('u8', 0)]
        if j == 2:
            settings = [number('u64', 0), *settings, number('bool', 0)]
        out += g.row('map' if j != 2 else 'scan', [x, c], [vector], settings, [child])
    out += [k] * v['uses of Key parameter 2'] + [log] * v['uses of token parameter 3']
    if empty:
        # sqrt is floating only, mod is integer only. There is no common E.
        out += g.row('sqrt', [t], [e])
    out += g.row('mod', [t, t], [e], strict=strict)
    leaf = Region([scalar])
    leaf.finish(leaf.params)
    for _ in range(1, v['level']):
        parent = Region([scalar])
        leaf = parent.finish(parent.row('call', parent.params, [scalar], children=[leaf]))
    out += g.row('call', [i], [scalar], children=[leaf])
    ports = [state] + [port(o.port[0]) for o in out[1:]]
    return exchange(g.finish(out, ports, [[0, 0]], [['given']], [['never']]))


def checks():
    for r in rows('J-pending'):
        c = r['case']
        site = c.get('stage')
        if c['id'] == 'envelope-size':
            assert c['pad_to'] == SPEC['limit']['exchange_bytes'] + 1
            case(c['id'], 'padded', 'exchange', c['name']+'/'+c['reason'], c['prefix'], c['pad_to'])
            continue
        if c['id'].startswith('inventory-'):
            op = c['submitted']
            assert op.endswith('@1') and op[:-2] + ': refused, Unsupported' in SPEC['inventory']['map']
            case(c['id'], 'submission', op, c['name']+'/'+c['reason'], '')
            continue
        if site not in ('region-fields', 'table', 'envelope', 'program', 'region'):
            continue
        v = c['input']
        answer = c['name'] + '/' + c['reason']
        if site == 'region':
            if c['id'] == 'control-region-0-a':
                clean = v | {'state 0 source at linked yield': 0}
                assert not list(staged(site, clean))
                case('region-pass', 'program', 'exchange', 'accept', raw('exchange', region(clean)))
            if v['scan 2 constant type'] != 'log token':
                case(c['id'], 'program', 'exchange', answer, raw('exchange', region(v)))
            continue
        if site == 'program':
            params = [port(tensor('i32', length(0)))] * v['sources of positions result N']
            key = v['direct key_open rows']
            g = Region(params + [port(KEY)] * key, 1)
            outputs = g.row('positions', [], [port(tensor('i64', length(0)))])
            if key:
                outputs += g.row('key_open', g.params[-1:], [port(tensor('u32', 2))])
            case(c['id'], 'program', 'exchange', answer, raw('exchange', exchange(g.finish(outputs))))
            continue
        if site == 'envelope':
            schema = SCHEMA[2:] if v['schema digest'] == 'current' else v['schema digest']
            data = frame([v['profile'].encode(), bytes.fromhex(schema), bytes(32), bytes(8)])
            if not v['root field bytes left of 32']:
                data = data[:-48]
            # A truncated root is at the actual end of input. Otherwise pad to the size boundary.
            size = v['exchange byte count'] if v['root field bytes left of 32'] else len(data)
            case(c['id'], 'padded', 'exchange', answer, data.hex(), size)
            continue
        if c['id'] == 'control-region-fields-0-a':
            baseline = v | {'parameter 0 role': 'value'}
            assert not list(staged(site, baseline))
            case('region-control', 'roll', 'exchange', 'accept', raw('exchange', fields(baseline)))
        data = raw('exchange', fields(v) if site == 'region-fields' else table(v))
        answer = c['name'] + '/' + c['reason']
        faults = list(staged(site, v))
        assert [k for k, _ in faults] == c['defects']
        check = table_check(bytes.fromhex(data))
        if site == 'table':
            assert str(check) == answer
        else:
            assert check is None
        case(c['id'], 'roll' if site == 'region-fields' else 'program', 'exchange', answer, data)


if __name__ == '__main__':
    checks()
