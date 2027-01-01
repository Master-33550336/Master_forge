"""Check refusal references before either partitioning or replaying cases."""


def case_id(row):
    if not isinstance(row,dict) or type(row.get('id')) is not str:
        raise ValueError('Give each refusal case a string ID')
    return row['id']


def check_case(row):
    key = case_id(row)
    if row.get('schema')=='air' and type(row.get('phase')) is not int:
        raise ValueError(f'{key} needs an integer AIR phase')
    if 'also' in row:
        ids = row.get('controls')
        if (type(ids) is not list or len(ids)!=2 or
                any(type(c) is not str for c in ids) or ids[0]==ids[1]):
            raise ValueError(f'{key} controls must be a list of two distinct string IDs in fault order')
    elif 'controls' in row:
        raise ValueError(f'Remove controls from single-fault case {key}')
    return key


def index_cases(cases):
    rows = {}
    for row in cases:
        key = check_case(row)
        if key in rows:
            raise ValueError(f'Give duplicate refusal {key} a unique ID')
        rows[key] = row
    return rows
