"""Check settings and table instructions independently of registration."""
from direct import case, rows
from inputs import raw
from records import number, port, same, signature, tensor
from stages import types


def checks():
    meanings = {r['id']: r['hex'] for r in rows('meanings')}
    for i, r in enumerate(rows('scenarios'), 1):
        family = r['family']
        want = r['expected']
        key = f'{family}-{i}'
        if family == 'migration':
            assert want == ['axes', [j for j in range(64) if r['mask'] & (1 << j)]]
            case(key, 'local', 'axes-list', 'accept', r['mask'], raw('setting', want))
        elif family == 'weight-setting':
            op, field = r['test'].split('.')
            slots = [r['bits']]
            if (op, field) == ('digits', 'base'):
                slots += [number('u64', 1), number('bool', 0), number('bool', 0)]
            else:
                assert (op, field) == ('group_dequantize', 'group')
            answer = 'accept' if want == 'within setting bounds' else want
            case(key, 'local', 'setting', answer, meanings[f'core.weights/{op}@1'],
                 raw('attributes', [slots, None]))
        elif family in ('view', 'scalar'):
            if family == 'view':
                size, = r['operand_shape']
                ((digit,),) = r['groups']
                extent, step = digit
                assert (extent - 1) * step == r['largest_index']
                term = ['digit', ['int', extent], ['int', step]]
                group = ['list', ['digit'], [term]]
                arg = ['view', 0, ['list', ['list', ['digit']], [group]]]
                bit = 0
                answer = want
            else:
                size = len(r['operand'])
                arg = ['scalar', ['u32'], ['sub', ['int', 0], ['int', r['shift']]]]
                bit = r['bit']
                answer = 'accept'
            # This call checks table expansion only. The scalar case asks
            # for the strict bit, without executing the subsequent body.
            ty = tensor('f32', size)
            m = same().value.copy()
            m[4] = signature([port(ty)], [port(ty)])
            m[6] = ['table', [2, [['gives', ['shape', 0]], ['emit', None, [arg]]]]]
            case(key, 'local', 'instructions', answer, raw('meaning', m),
                 types([ty]), types([ty]), bit)


if __name__ == '__main__':
    checks()
