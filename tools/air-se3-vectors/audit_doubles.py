"""Recheck single and combined fixture inputs before publishing any vectors.

These are small readers for the cases exercised here. They report every
failed condition in schema order, continuing past the first one to expose
masked errors. They never consult an expected error to decide what to read.
"""
from struct import error as StructError
from typing import NamedTuple

from audit_air import exchange, state_region
from audit_storage import InvalidNumber, stored_checks, worked_reference
from audit_stages import graph, staged
from verify import R, split, tag
from schema_data import SPEC, digest


def integer(data):
    return int.from_bytes(data,'little')


def wire_checks(typ,b):
    if typ=='exchange':
        yield from exchange(b)
    elif typ=='region':
        yield from state_region(b)
    elif typ=='dim':
        kind = tag(b)
        if kind not in {int(x.split()[0]) for x in SPEC['type']['dim']['cases']}:
            yield R.tag
        if integer(b[4:12])>(len(b)-12)//8:
            yield R.short
        elif kind==2:
            args = split(b[4:])
            assert len(args)==2
            for a in args:
                if tag(a) not in (0,1):
                    yield R.tag
                    return
                assert len(split(a[4:]))==1
            if any(len(split(a[4:])[0])!=8 for a in args):
                yield R.field_length
            if all(tag(a)==1 for a in args):
                yield R.spelling
    else:
        assert typ in ('pair','list(u8, axes)','set(u64, axes)')
        assert len(b)>=8
        count = integer(b[:8])
        if typ!='pair' and count>SPEC['limit']['axes']:
            yield R.count_limit
        short = count>(len(b)-8)//8
        if short:
            yield R.short
        if typ=='pair' and count!=2:
            yield R.field_count
        if not short:
            parts = split(b)
            width = 8 if typ.startswith('set') else 1
            if any(len(item)!=width for item in parts):
                yield R.field_length
            if typ.startswith('set'):
                if len(set(parts))!=len(parts):
                    yield R.duplicate
                if parts!=sorted(parts):
                    yield R.order


def layout_checks(row):
    data = bytes.fromhex(row['hex'])
    stored = bytes.fromhex(row['stored'])
    # §19. The only supported input is three unsigned trits, with
    # bounds 0..1 or 0..2. Check both sign bytes and both lengths.
    prefix = b'\x12mf-packed-layout/1\x01w\x0b\x01\x00\x00\x00\x01'
    if len(data)!=len(prefix)+74 or not data.startswith(prefix):
        yield 'record',R.layout_record
        return
    upper,rank,size,kind,base,count,word,first,start,sign = data[-74:-64]
    if (rank,size,kind,count,word,first,start,sign)!=(1,3,1,2,11,0,0,0) or upper not in (1,2):
        yield 'record',R.layout_record
        return
    if base<2 or base**count>256:
        yield 'record',R.layout_record
        base = 3  # restore the fixture's radix for the remaining checks
    if len(stored)!=(size+count-1)//count:
        yield 'size',R.layout_size
    if digest(stored)!=data[-64:-32]:
        yield 'stored',R.layout_digest
    if any(b>=base**count for b in stored):
        yield 'word',R.layout_word
    digits = bytes((b//base**i)%base for b in stored for i in range(count))
    if any(digits[size:]):
        yield 'filling',R.layout_filling
    if any(d>upper for d in digits[:size]):
        yield 'range',R.layout_range
    if digest(digits[:size])!=data[-32:]:
        yield 'logical',R.layout_digest


def trace(row,pool,reference):
    stage = row.get('stage')
    if 'input' in row:
        return list(staged(stage,row['input']))
    if 'edges' in row:
        rules = graph(row['nodes'],row['edges'],row['root'],stage=='after ID validation')
    elif stage=='packed_layout':
        return list(layout_checks(row))
    elif 'type' in row:
        rules = wire_checks(row['type'],bytes.fromhex(row['hex']))
    else:
        try:
            return stored_checks(row,pool,reference)
        except InvalidNumber:
            return [('number',R.number)]
    return [(None,r) for r in rules]


class Result(NamedTuple):
    first: tuple | None
    failures: list


def validate(row,pool,reference):
    """The reader gives one answer. Retain the trace to check isolation."""
    hits = trace(row,pool,reference)
    answers = [(place,r.schema,r.phase,r.name,r.reason) for place,r in hits]
    return Result(answers[0] if answers else None,answers)


def audit(files):
    if not __debug__:
        raise RuntimeError("Run the fixture validator without -O")
    rows = {r['id']:r for r in files['refusals']}
    pool = {o['id']:(o['kind'],bytes.fromhex(o['hex'])) for o in files['objects']}
    assert len(rows)==len(files['refusals']) and len(pool)==len(files['objects'])
    reference = worked_reference(pool) if any('stored' in r and 'hex' not in r for r in rows.values()) else {}
    failures = []
    count = 0

    def check(row,result):
        expected = (row['schema'],row.get('phase'),row['name'],row['reason'])
        if result.first is None or result.first[1:]!=expected:
            raise ValueError(f"{row['id']} expected {expected}, found {result.first or 'valid'}")
        if 'defects' in row and [f[0] for f in result.failures]!=row['defects']:
            raise ValueError(f"{row['id']} has different failing locations: {result.failures}")
        return result.failures

    for row in rows.values():
        if 'also' not in row:
            continue
        count += 1
        try:
            a,b = (rows[key] for key in row['controls'])
            cases = (a,b,row)
            assert all('also' not in c and c.get('stage')==row.get('stage')
                       and c.get('type')==row.get('type') for c in (a,b))
            replay = [validate(case,pool,reference) for case in cases]
            first,second,combined = [check(case,hits) for case,hits in zip(cases,replay)]
            if (len(first)!=1 or len(second)!=1 or combined!=first+second
                    or row['also']!=b['name']+'/'+b['reason']):
                raise ValueError(f'controls {first}, {second}, combined {combined}')
        except (ValueError,AssertionError,IndexError,KeyError,TypeError,StructError) as exc:
            detail = str(exc) or 'input outside the supported fixture shapes'
            failures.append(f"{row['id']}: {detail}")
    if failures:
        raise ValueError(f'{len(failures)} of {count} doubles failed replay\n'+'\n'.join(failures))
    return count


if __name__=='__main__':
    import json
    from schema_data import AIR

    files = {name:[json.loads(line) for line in (AIR/'vectors'/f'{name}.jsonl').read_bytes().splitlines()]
             for name in ('refusals','objects')}
    total = audit(files)
    controls = {c for row in files['refusals'] for c in row.get('controls',[])}
    cases = [r for r in files['refusals'] if 'also' in r or r['id'] in controls]
    staged_count = sum('input' in r for r in cases)
    print(f'{total} doubles and {len(controls)} distinct controls checked, including {staged_count} staged inputs')
