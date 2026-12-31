"""Recheck single and combined fixture inputs before publishing any vectors.

These are small readers for the cases exercised here. They report every
failed condition in schema order, continuing past the first one to expose
masked errors. They never consult an expected error to decide what to read.
"""
from struct import error as StructError
from typing import NamedTuple

from audit_air import exchange_trace, state_region
from supported import locations
from verify import R, split, tag
from schema_data import SPEC, digest


def integer(data):
    return int.from_bytes(data,'little')


def wire_checks(typ,b):
    if typ=='region':
        yield from state_region(b)
    elif typ=='dim':
        kind = tag(b)
        assert len(b)>=12
        if kind in (0,0xffffffff):
            assert integer(b[4:12])==1
            if kind!=0:
                yield R.tag
            if len(b)==12:
                yield R.short
            else:
                assert split(b[4:])==[bytes(8)]
        else:
            assert kind==2
            a,b = split(b[4:])
            assert tag(a) in (0,1) and tag(b)==1
            assert split(a[4:])==[tag(a).to_bytes(8,'little')]
            arg, = split(b[4:])
            assert arg in (bytes(7),(2).to_bytes(8,'little'))
            if len(arg)!=8:
                yield R.field_length
            if tag(a)==1:
                yield R.spelling
    else:
        assert typ in ('pair','list(u8, axes)','set(u64, axes)')
        assert len(b)>=8
        count = integer(b[:8])
        if typ!='pair' and count>SPEC['limit']['axes']:
            yield R.count_limit
        short = count>(len(b)-8)//8
        if short:
            assert len(b)==8
            yield R.short
        if typ=='pair' and count!=2:
            yield R.field_count
        if not short:
            parts = split(b)
            width = 8 if typ.startswith('set') else 1
            for index,item in enumerate(parts):
                if len(item)!=width:
                    # These controls damage the first field of a pair or
                    # the last set entry. A different slot is another fault.
                    assert ((typ=='pair' and index==0 and item==b'xx') or
                            (typ.startswith('set') and index==len(parts)-1 and item==b'x'))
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
    assert len(data)==len(prefix)+74
    if data[23]>1:
        yield 'lower bound sign',R.layout_record
        return
    assert data.startswith(prefix)
    upper,rank,size,kind,base,count,word,first,start,sign = data[-74:-64]
    assert (rank,size,kind,count,word,first,start,sign)==(1,3,1,2,11,0,0,0)
    assert base in (1,3) and upper in (1,2)
    assert len(stored) in (2,3) and stored[0] in (0,9) and stored[1] in (2,5)
    assert not any(stored[2:])
    assert data[-64:-32] in (digest(stored),digest(b''))
    assert data[-32:] in (digest(bytes(3)),digest(bytes([0,0,2])))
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


def trace(row):
    # No fallback for pending records, partial stages or unsupported headers.
    stage = row.get('stage')
    meta = {'id','name','reason','schema'}
    if row['schema']=='air':
        meta.add('phase')
    if 'also' in row:
        meta.update(('also','controls'))
    if stage is not None:
        fields = {'packed_layout':{'hex','stored'},'after ID validation':{'edges','nodes','root'},
                  'after digest validation':{'edges','nodes','root'},
                  'record auxiliary':{'hex'},'definition result count':{'submitted'},
                  'writer':{'input'},'child-entry':{'input'}}
        if stage not in fields or set(row)!=meta|fields[stage]|{'stage','defects'}:
            raise ValueError(f'Unsupported stage or incomplete evidence for {stage}')
        hits = list(layout_checks(row) if stage=='packed_layout' else locations(row))
        if any(label=='lower bound sign' for label,_ in hits):
            raise ValueError('Only unsigned trit layouts are supported')
        if [label for label,_ in hits]!=row['defects']:
            raise ValueError(f"Expected failing fields {row['defects']}, found {hits}")
        return hits
    if set(row)!=meta|{'type','hex'}:
        raise ValueError('No complete reader for this input shape')
    data = bytes.fromhex(row['hex'])
    if row['type']=='exchange':
        return list(exchange_trace(data))
    return [(row['type'],rule) for rule in wire_checks(row['type'],data)]


class Result(NamedTuple):
    first: tuple | None
    failures: list


def validate(row):
    """The reader gives one answer. Retain the trace to check isolation."""
    if not __debug__:
        raise RuntimeError("Run the fixture validator without -O")
    try:
        hits = trace(row)
    except (AssertionError,IndexError,KeyError,TypeError,StructError,StopIteration) as exc:
        raise ValueError('Input outside the supported fixture shapes') from exc
    answers = [(place,r.schema,r.phase,r.name,r.reason) for place,r in hits]
    return Result(answers[0] if answers else None,answers)


def audit(files):
    if not __debug__:
        raise RuntimeError("Run the fixture validator without -O")
    rows = {r['id']:r for r in files['refusals']}
    assert len(rows)==len(files['refusals'])
    pending = {r['id'] for r in files.get('J-pending',[])}
    if pending.intersection(rows):
        raise ValueError('A pending case cannot count as evidence')
    controls = {c for row in rows.values() for c in row.get('controls',[])}
    failures = []
    count = 0

    def check(row,result):
        expected = (row['schema'],row.get('phase'),row['name'],row['reason'])
        if result.first is None or result.first[1:]!=expected:
            raise ValueError(f"{row['id']} expected {expected}, found {result.first or 'valid'}")
        return result.failures

    for row in rows.values():
        try:
            if 'also' not in row:
                assert 'controls' not in row
                if row['id'] not in controls:
                    # Only ordinary byte and object singles lie outside this replay.
                    plain = ('type' in row and 'hex' in row) or 'objects' in row
                    if not plain or any(k in row for k in (
                            'stage','input','submitted','edges','pad_to','defects')):
                        assert len(check(row,validate(row)))==1
                continue
            count += 1
            a,b = (rows[key] for key in row['controls'])
            cases = (a,b,row)
            assert all('also' not in c and c.get('stage')==row.get('stage')
                       and c.get('type')==row.get('type') for c in (a,b))
            replay = [validate(case) for case in cases]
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
             for name in ('refusals','J-pending')}
    total = audit(files)
    controls = {c for row in files['refusals'] for c in row.get('controls',[])}
    cases = files['refusals']
    staged_count = sum('stage' in r for r in cases)
    print(f'{total} doubles and {len(controls)} distinct controls checked. '
          f'{staged_count} staged rows checked including doubles and controls. '
          f"{len(files['J-pending'])} proposals excluded.")
