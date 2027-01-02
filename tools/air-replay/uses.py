"""Rebuild the split and unused-result matrix from the independent fixtures."""
from direct import case, rows
from inputs import raw
from records import KEY, REGISTERED, SCHEMA, Region, port, tensor
from wire import digest, frame, u64


def split(r):
    name = f"split-{r['site']}-{r['requested']}-{r['declared']}"
    k = port(KEY)
    assert r['operand'] == r['result'] == k
    assert r['setting'] == ['number', [['u64'], '0x' + u64(r['requested']).hex()]]
    args = [r['site'], r['declared'], raw('setting', r['setting']), raw('port', k)]
    if r['site'] == 'record':
        g = Region([k])
        param = raw('parameter', g.params[0].value)
        parts = [bytes.fromhex(x) if x else None for x in r['fields']]
        assert parts[0].hex() == SCHEMA[2:]
        assert parts[1].hex() == REGISTERED['core.key/rng_split@1'][2:]
        assert parts[2] is None
        assert parts[3].hex() == raw('attributes', [[r['setting']], None])
        assert parts[4] == u64(0)
        assert parts[5].hex() == raw('list(reference, ports)', [g.params[0].ref])
        assert bytes.fromhex(r['prefix']) == u64(r['declared'])
        assert bytes.fromhex(r['repeat']) == u64(len(bytes.fromhex(args[3]))) + bytes.fromhex(args[3])
        parts[2] = bytes.fromhex(r['prefix']) + bytes.fromhex(r['repeat']) * r['declared']
        node = frame(parts)
        if 'hex' in r:
            assert node.hex() == r['hex']
        # Reference port zero even when no results exist. Repeat-count
        # validation must precede a use of the unavailable port.
        g.finish(g.params)
        g.value[7][0][1] = [['node'], '0x' + digest(node, 'w1 air-se/3 node').hex(), 0]
        args += [param, raw('region', g.value), r['prefix'], r['repeat'], *[p.hex() for p in parts[3:]]]
    case(name, 'local', 'split', r['expected'], *args)


def matrix():
    for r in rows('scenarios'):
        if r['family'] == 'split':
            split(r)
        if r['family'] == 'rotate_left':
            label = 'rotate-' + '-'.join(r['operands'])
            operands = [raw('port', port(tensor(t))) for t in r['operands']]
            results = [raw('port', port(tensor(t))) for t in r['try_results']]
            mask = ''.join('1' if t in r['expected'] else '0' for t in r['try_results'])
            case(label, 'local', 'rotate', mask, *operands, *results)


if __name__ == '__main__':
    matrix()
