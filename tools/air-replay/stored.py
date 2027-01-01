"""Supply exact object sets, including objects served under the wrong ID."""
from direct import rows


def storage():
    for r in rows('widths'):
        if r['type'] == 'n':
            if 'value' in r:
                print('number', r['value'], r['hex'])
                print('number', r['answer'], r['longer'])
            else:
                print('number', r['answer'], r['invalid'])
    for r in rows('stored-fields'):
        assert r['answer'] == 'object ID must differ'
        for name, data in r['mutations'].items():
            print('change', r['kind'], name, r['hex'], data)
    for r in rows('cuts'):
        print('cuts', r['kind'], r['deciders'], *r['ends'])
    for r in rows('layouts'):
        print('layout', r['id'], 'accept', r['hex'], r['stored'])
    for r in rows('refusals'):
        if r.get('stage') == 'packed_layout':
            print('layout', r['id'], r['name'] + '/' + r['reason'], r['hex'], r['stored'])
        if r.get('stage') == 'record auxiliary':
            print('aux', r['id'], r['name'] + '/' + r['reason'], r['hex'])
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
