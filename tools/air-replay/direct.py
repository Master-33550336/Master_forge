"""First pass on the original byte strings. Uses only the standard library."""
import json
from pathlib import Path

V = Path(__file__).resolve().parents[2] / 'schemas/air-se3/vectors'


def rows(kind):
    with (V / (kind + '.jsonl')).open(encoding='utf8') as f:
        yield from map(json.loads, f)


def case(key, mode, typ, expect, data, *args):
    print(key, mode, typ, expect, data, *args, sep='\t')


def program_answer(r):
    if r['id'].startswith('emit-'):
        return 'Unsupported/operation'
    return r.get('expected', 'accept')


def inspections():
    return {r['id'] for r in rows('definition-tests') if r.get('inspect') == 'accept'}


def direct():
    inspect = inspections()
    for r in rows('refusals'):
        if r['schema'] == 'air' and 'hex' in r:
            if 'inspect' in r or r['id'] in inspect:
                case(r['id'] + '-inspection', 'inspect', 'exchange', 'accept', r['hex'])
            mode = 'program' if r['type'] == 'exchange' else 'value'
            case(r['id'], mode, r['type'], r['name'] + '/' + r['reason'], r['hex'])
    for r in rows('graphs'):
        if 'exchange' in r:
            case(r['id'], 'graph', r['root'], r['view'], r['exchange'])
            if r['use'] == 'program':
                case(r['id'], 'program', 'exchange', program_answer(r), r['exchange'])
    for r in rows('meanings'):
        case(r['id'], 'registered', r['id'], 'accept', r['hex'])


if __name__ == '__main__':
    direct()
