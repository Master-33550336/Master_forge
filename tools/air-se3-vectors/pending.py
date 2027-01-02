"""Keep proposals for integration separate from independently replayed evidence."""
from functools import cache
import tomllib

from fixture_index import index_cases
from schema_data import AIR, STORE

# Primary section for counting. Include the applicable ordering rule as well.
SITES = {
    'scope':('5.2','232-258,773'),
    'constraint':('5.2','232-258,773'),
    'entry':('5.2','232-258,773'),
    'premise':('5.2','232-258,773'),
    'declarations':('5.2','232-258,773'),
    'setting':('6.2','142-150,336-350,667,779'),
    'map':('7.2','623-626,797'),
    'scan':('7.2','623-626,797'),
    'envelope':('13.1','763-764'),
    'table':('13.1','764-765'),
    'reader':('13.1','765-769'),
    'definition':('13.1','264-275,324,766,771,773'),
    'definition-table':('13.1','366-375,545-551,766'),
    'rights':('6.13','561-568,768'),
    'program':('5.6','295-297,769'),
    'port':('4.7','126-150,162-185,324,771'),
    'region-fields':('13.1','767,771,773,775-788'),
    'region':('13.1','767'),
    'row':('13.1','126,136,185,683,771,775-789'),
    'switch':('7.2','610-633,788-789'),
    'arms':('7.2','610-633,796,805'),
    'while':('7.2','610-633,798'),
    'state-read':('4.10','203-211,799'),
    'state-out':('4.10','203-211,800'),
    'index':('13.1','801'),
    'stack':('13.1','802'),
    'child':('8.3','669-671,805'),
    'child-entry':('5.2','258,324,805'),
    'writer-rows':('13.1','781-786,807'),
    'writer-children':('13.1','771,781-786,807'),
}


@cache
def lines(schema):
    # Point to the complete TOML refusal table entry, not just its name.
    path = (AIR if schema=='air' else STORE)/'v1.toml'
    text = path.read_text()
    starts = [i for i,s in enumerate(text.splitlines(),1) if s=='[[refusal]]']
    result = {}
    for start,item in zip(starts,tomllib.loads(text)['refusal'],strict=True):
        key = item['name'],item['reason'],item.get('phase')
        assert key not in result
        result[key] = f'{path.parent.name}/v1.toml:{start}-{start+len(item)}'
    return result


def expectation(row):
    name,reason,phase = row['name'],row['reason'],row.get('phase')
    schema = row['schema']
    return dict(name=name,reason=reason,phase=phase,schema=schema,
                source=lines(schema)[name,reason,phase])


# Storage §15 fixes order. Individual field definitions fix the defects.
STORAGE_LINES = {
    'object':'15,102', 'root':'25,110', 'header':'19,25,83,106',
    'kind':'83-88', 'short':'9-11,25', 'flag':'9,83-87', 'limit':'9,25',
    'surplus':'9-11,25,39-41,79,83', 'dictionary':'27-29,39-41',
    'tree':'33-35', 'instance':'41', 'cut':'61-71', 'link':'45-55',
    'order':'94', 'strict':'96-98', 'summary':'87', 'meaning':'79',
    'manifest':'106-113',
}


def section(row,expected):
    if 'objects' in row:
        ranges = [STORAGE_LINES[e['reason']] for e in expected if e['schema']=='storage']
        if 'manifest' in row:
            ranges.append('106-113')
        ranges.append('119-133')
        refs = ['air-storage/README.md:'+','.join(dict.fromkeys(ranges))]
        if any(e['schema']=='air' for e in expected):
            refs.append('air-se3/README.md:150,767,771')
        return 'air-storage §15',refs
    if 'input' in row:
        number,refs = SITES[row['stage']]
    elif row['id']=='two-fresh':
        number,refs = '5.5','285-293,788'
    elif 'pad_to' in row:
        number,refs = '13.1','763'
    else:
        assert row['id'].startswith('inventory-')
        number,refs = '7.7','657,777'
    return 'air-se3 §'+number,['air-se3/README.md:'+refs]


def separate(files,seed):
    rows = index_cases(files['refusals'])
    storage = {r['id'] for r in rows.values() if 'also' in r and 'objects' in r}
    storage.update(c for k in list(storage) for c in rows[k]['controls'])
    kept = []
    for key,row in rows.items():
        staged = 'input' in row and row['stage']!='writer' and not (
            row['stage']=='child-entry' and 'constraint' in row['input'])
        recipe = 'pad_to' in row or ('submitted' in row and 'stage' not in row)
        if not staged and not recipe and key not in storage:
            kept.append(row)
            continue
        expected = [expectation(row)]
        if 'also' in row:
            a,b = [rows[c] for c in row['controls']]
            assert expectation(a)==expected[0] and b['name']+'/'+b['reason']==row['also']
            expected.append(expectation(b))
        group,refs = section(row,expected)
        files['J-pending'].append(dict(id=key,status='not yet validated',section=group,
            readme=refs,expected=expected,case=row,
            generator='python3 tools/air-se3-vectors/generate.py --write',seed=seed))
    files['refusals'] = kept
