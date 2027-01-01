"""Supply exact object sets, including objects served under the wrong ID."""
import tomllib
from direct import V, rows


def limits():
    with (V.parent / 'v1.toml').open('rb') as f:
        air = tomllib.load(f)['limit']
    with (V.parents[1] / 'air-storage/v1.toml').open('rb') as f:
        storage = tomllib.load(f)
    limit, cut = storage['limit'], storage['cut']
    for r in rows('limits'):
        if r['schema'] == 'storage':
            print('bound', r['limit'], limit[r['limit']], r['value'], r['hex'], int(r['within_limit']))
    # Isolated upper bounds only (vectors README, Storage counts).
    counts = {
        'air-region.parameter_count': air['ports'],
        'air-region.expanded_parameters': air['ports'],
        'air-region.row_count': limit['rows'],
        'air-region.shared_count': limit['rows'],
        'air-parameters.types': cut['rows_high'],
        'air-parameters.entries': cut['rows_high'],
        'air-list.entries': cut['list_high'],
        'air-rows.operations': cut['rows_high'],
        'air-rows.results': cut['rows_high'] * air['results'],
        'air-rows.children': cut['rows_high'],
        'air-rows.operands': cut['rows_high'],
        'air-rows.rows': cut['rows_high'],
        'air-rows.row.results': air['results'],
        'air-gaps.gaps': cut['gaps_high'],
        'air-meaning.dependencies': air['dependencies'],
        'children.children': air['children'],
        'operands.links': air['ports'],
        'exits.links': air['ports'],
        'summary.channels': air['ports'],
        'manifest.parents': limit['parents'],
        'manifest.attachments': limit['attachments'],
        'packed_layout.shape': air['axes'],
    }
    for r in rows('counts'):
        if r['type'] == 'storage':
            field = r['id'].rsplit('.', 1)[0]
            print('bound', field, counts[field], r['count'], r['prefix'], int(r['within_upper_bound']))
        elif r['type'] == 'object size':
            print('size', r['kind'], r['count'], r['repeat'], int(r['within_upper_bound']))



def storage():
    limits()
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
    records = {r['id']: r['stored'] for r in rows('graphs') if 'stored' in r}
    for r in rows('revisions'):
        print('revision', r['parent'], r['child'], records[r['id']], r['root'].removeprefix('0x'))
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
