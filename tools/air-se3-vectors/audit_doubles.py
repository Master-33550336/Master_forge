"""Recheck single and combined fixture inputs before publishing any vectors.

These are small readers for the cases exercised here. They report every
failed condition in schema order, continuing past the first one to expose
masked errors. They never consult an expected error to decide what to read.
"""
from math import prod

from precedence import (constraint_checks, graph_checks, loop_checks, scope_checks,
                        setting_checks, writer_checks)
from rules import R
from stage_checks import local_checks
from verify import split, table_check, tag
from wire import SPEC, digest


def integer(data):
    return int.from_bytes(data,'little')


def literal(data):
    assert tag(data)==1
    return int.from_bytes(split(data[4:])[0],'little',signed=True)


def definition(m):
    sig = split(m[4])
    op = tag(m[6])
    if tag(m[13])==2 and op not in (1,2,3):
        yield R.form
    sizes = []
    for variable in split(sig[0]):
        domain = list(map(tag,split(split(variable)[0])))
        sizes.append(len(domain))
        if not domain or domain!=sorted(set(domain)):
            yield R.binders
    if len(split(m[5]))!=len(split(sig[3])):
        yield R.defaults
    counts = [len(split(slot)) for slot in split(sig[4])]
    if 0 in counts:
        yield R.signature_unbound
    if any(n>1 for n in counts):
        yield R.signature_multiple
    for c in split(sig[5]):
        if tag(c)==2:
            lo,high = split(split(c[4:])[1])
            if tag(high)==1 and literal(lo)>literal(split(high[4:])[0]):
                yield R.signature_empty
    if op==3:
        table, = split(m[6][4:])
        if not split(split(table)[1]):
            yield R.rule
    if tag(m[13])==2 and not split(m[16]):
        yield R.dependencies
    if tag(m[14])==1:
        entries, = split(m[14][4:])
        if len(split(entries))!=prod(sizes):
            yield R.claim


def exchange(data):
    early = table_check(data)
    if early:
        yield early
        return
    _,_,root,table = split(data)
    records = {(tag(k),h):split(b) for k,h,b in map(split,split(table))}
    for (kind,_),m in records.items():
        if kind==0:
            yield from definition(m)
    # The child fixtures have one call. Finish the child before inspecting
    # the number of operands on the parent.
    for (kind,h),child in records.items():
        if kind!=3 or h==root:
            continue
        for c in split(split(child[2])[1]):
            if tag(c)==1:
                dim,k = split(c[4:])
                if literal(dim)%integer(k):
                    yield R.shape
    for (kind,_),node in records.items():
        if kind==2:
            for child in split(node[4]):
                if len(split(records[3,child][1]))!=len(split(node[5])):
                    yield R.count


def wire_checks(typ,b):
    if typ=='exchange':
        yield from exchange(b)
    elif typ=='region':
        region = split(b)
        if integer(region[7][:8])>(len(region[7])-8)//8:
            yield R.short
        if any(tag(s)==tag(r)==1 for s,r in zip(split(region[4]),split(region[5]))):
            yield R.spelling
    elif typ=='dim':
        kind = tag(b)
        if kind>=len(SPEC['type']['dim']['cases']):
            yield R.tag
        if integer(b[4:12])>(len(b)-12)//8:
            yield R.short
        elif kind==2:
            args = split(b[4:])
            if any(len(split(a[4:])[0])!=8 for a in args):
                yield R.field_length
            if all(tag(a)==1 for a in args):
                yield R.spelling
    else:
        assert typ in ('pair','list(u8, axes)','set(u64, axes)')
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
    upper,rank,size,kind,base,count,word,first,start,sign = data[-74:-64]
    assert (rank,kind,count,word,first,start,sign)==(1,1,2,11,0,0,0)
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


def evaluate(row,pool,roots):
    stage = row.get('stage')
    if 'input' in row:
        fields = row['input']
        if 'constraints' in fields:
            return list(constraint_checks(fields))
        checks = {'setting':setting_checks,'scope':scope_checks,'map':loop_checks,
                  'scan':loop_checks,'writer':writer_checks}
        if stage in checks:
            return list(checks[stage](fields))
        return local_checks(stage,fields)
    if 'edges' in row:
        rules = graph_checks(row['nodes'],row['edges'],row['root'],stage=='after ID validation')
    elif stage=='packed_layout':
        return list(layout_checks(row))
    elif 'type' in row:
        rules = wire_checks(row['type'],bytes.fromhex(row['hex']))
    else:
        from audit_storage import stored_checks
        return stored_checks(row,pool,roots)
    return [(None,r) for r in rules]


def audit(files):
    rows = {r['id']:r for r in files['refusals']}
    pool = {o['id']:(o['kind'],bytes.fromhex(o['hex'])) for o in files['objects']}
    roots = {g['id']:g['root'] for g in files['graphs']}
    failures = []
    count = 0

    def check(row,hits):
        actual = [(r.schema,r.phase,r.name,r.reason) for _,r in hits]
        expected = (row['schema'],row.get('phase'),row['name'],row['reason'])
        if not hits or actual[0]!=expected:
            raise ValueError(f"{row['id']} expected {expected}, found {actual}")
        if 'defects' in row and [place for place,_ in hits]!=row['defects']:
            raise ValueError(f"{row['id']} has different failing locations: {hits}")
        return [(place,*answer) for (place,_),answer in zip(hits,actual)]

    for row in rows.values():
        if 'also' not in row:
            continue
        count += 1
        try:
            a,b = (rows[key] for key in row['controls'])
            cases = (a,b,row)
            replay = [evaluate(case,pool,roots) for case in cases]
            first,second,combined = [check(case,hits) for case,hits in zip(cases,replay)]
            if (len(first)!=1 or len(second)!=1 or combined!=first+second
                    or row['also']!=b['name']+'/'+b['reason']):
                raise ValueError(f'controls {first}, {second}, combined {combined}')
        except (ValueError,AssertionError,IndexError,KeyError) as exc:
            failures.append(f"{row['id']}: {exc}")
    if failures:
        raise ValueError(f'{len(failures)} of {count} doubles failed replay\n'+'\n'.join(failures))
    return count
