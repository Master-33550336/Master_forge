"""Supply exact object sets, including objects served under the wrong ID."""
from direct import rows


def storage():
    for obj in rows('objects'):
        print('object', obj['id'], obj['kind'], obj['hex'])
    # Replay the unmodified records with the same fixture before checking faults.
    for r in rows('graphs'):
        if r['id'] in ('emit-first', 'emit-last', 'chain-300-7'):
            emit(r, 'accept')
    for r in [*rows('refusals'), *(x['case'] for x in rows('J-pending'))]:
        if 'objects' in r and ('base' in r or 'manifest' in r):
            emit(r, r['name'] + '/' + r['reason'])


def emit(r, answer):
    target = r.get('manifest', r.get('stored'))
    root = r.get('root', '-').removeprefix('0x')
    changes = [k + '=' + v for k, v in r.get('replace', {}).items()]
    print('check', r['id'], answer, target, root, *r['objects'], *changes)


if __name__ == '__main__':
    storage()
