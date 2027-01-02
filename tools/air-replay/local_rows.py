"""Materialize local row comparisons, keeping separate checks separate.

An unregistered test definition cannot be used by a v1 program. Exercise
each reachable function with both faults where it owns both. Where two
different functions own the faults, report two independent answers here.
orders.py checks their order on compatible operations in a single exchange.
"""
from direct import rows, case
from audit_stages import staged
from inputs import raw
from records import length, number, port, same, signature, tensor
from stages import types

GROUPS = {
    'lookup': ('operation',),
    'setting': ('settings required 3', 'slot 0 required length', 'slot 1 length number of 3',
                'instance without children', 'slot 2 axes'),
    'counts': ('children required 0', 'operands required 2', 'results required 2'),
    'reference': ('operand 0 reference port of 1',),
    'result-role': ('result 0 role',),
    'binding': ('operand 0 numeric element', 'result 0 bound to f32',
                'operand 1 unit required s', 'result 1 unit required s',
                'operand 0 floor required f32', 'result 0 floor required f32',
                'operand 1 constructor', 'result 1 required rank 1',
                'result 1 axis 0 required 4', 'constraint range after substitution'),
    'instructions': ('need 0 axis on vector', 'next expression factors'),
    'sources': ('result M source count',),
}


def row_types(v):
    low, _ = v['constraint range after substitution']
    a = tensor(v['operand 0 numeric element'], low, floor=v['operand 0 floor required f32'])
    b = tensor('f32', 4, unit=v['operand 1 unit required s'])
    if v['operand 1 constructor'] == 'State':
        b = ['state', b]
    x = tensor(v['result 0 bound to f32'], floor=v['result 0 floor required f32'])
    dims = [v['result 1 axis 0 required 4']] + [1] * (v['result 1 required rank 1'] - 1)
    y = tensor('f32', *dims, unit=v['result 1 unit required s'])
    return [a, b], [x, y]


def row_settings(v):
    slot = ['length', length(0)] if v['slot 0 required length'] == 'length' else number('u8', 1)
    slots = [slot, ['length', length(v['slot 1 length number of 3'])], ['axes', v['slot 2 axes']]]
    return slots + [slot] * (v['settings required 3'] - 3)


def binding(v):
    _, high = v['constraint range after substitution']
    formal = port(tensor('f32', 4, unit='s'))
    arg = port(tensor('f32', length(0), floor='f32'))
    result = port(tensor('f32', floor='f32'))
    sig = signature([arg, formal], [result, formal], lengths=[[['operand', 0, [0]]]])
    sig[5] = [['within', ['literal', 1], [length(0), ['literal', high]]]]
    operands, results = row_types(v)
    return raw('signature', sig), types(operands), types(results)


def materialize(group, v):
    m = same().value.copy()
    p = port(tensor('f32'))
    m[4] = signature([p, p], [p, p], settings=[['length', 0], ['length', 1], ['axes']])
    m[5] = [['required']] * 3
    if group == 'setting':
        attrs = [row_settings(v), v['instance without children']]
        return raw('meaning', m), raw('attributes', attrs)
    if group == 'counts':
        return raw('meaning', m), *(v[k] for k in GROUPS[group])
    if group == 'binding':
        return binding(v)
    if group == 'instructions':
        a, b = v['next expression factors']
        axis = v['need 0 axis on vector']
        m[6] = ['table', [2, [
            ['need', ['less', ['int', axis], ['count', ['shape', 1]]], ['AxisMissing']],
            ['let', ['mul', ['int', a], ['int', b]]],
            ['gives', ['shape', 0]], ['emit', None, []]]]]
        return raw('meaning', m), types([p[0], tensor('f32', 4)]), types([p[0], p[0]])
    if group == 'result-role':
        return (raw('port', port(p[0], v['result 0 role'])),)
    if group == 'reference':
        return raw('port', p), v['operand 0 reference port of 1']
    return tuple(v[k] for k in GROUPS[group])


def checks():
    owner = {key: group for group, names in GROUPS.items() for key in names}
    for r in rows('J-pending'):
        c = r['case']
        if c.get('stage') != 'row':
            continue
        v = c['input']
        assert set(v) == set(owner) | {'operand 0 domain'} and v['operand 0 domain'] == ['f32']
        faults = list(staged('row', v))
        assert [key for key, _ in faults] == c['defects']
        seen = set()
        for i, (key, rule) in enumerate(faults):
            group = owner[key]
            if group not in seen:
                suffix = '' if not i else '-second'
                case(c['id'] + suffix, 'local', group, str(rule), *materialize(group, v))
                seen.add(group)


if __name__ == '__main__':
    checks()
