"""Graph and writer checks. Other staged helpers are partial test diagnostics."""
from schema_data import SPEC
from verify import R, pack


def graph(nodes,edges,root,stored):
    # Table references precede cycles. A store opens each link as it walks.
    assert len(set(nodes))==len(nodes) and root in nodes
    links = {n:[] for n in nodes}
    for a,b in edges:
        links[a].append(b)
    if not stored and any(b not in links for _,b in edges):
        yield R.missing_digest
    work = [(root,False)]
    done,path = set(),set()
    while work:
        key,end = work.pop()
        if end:
            done.add(key)
            path.remove(key)
        elif key in path:
            yield R.object_cycle if stored else R.cycle
        elif key not in links:
            if stored:
                yield R.missing_object
        elif key not in done:
            path.add(key)
            work.append((key,True))
            work.extend((child,False) for child in reversed(links[key]))
    if not stored and done!=set(nodes):
        yield R.surplus


def dimensions(values,declaration=False,limit=4):
    """§4.4, §5.7 and §13.1. All declared lengths here are unbounded."""
    flags = set()
    def inspect(dim):
        kind,*args = dim
        if kind=='length':
            i, = args
            if i>=limit:
                flags.add('length number')
            elif i==3 and declaration:
                flags.add('fresh bound')
            return True,1
        if kind=='literal':
            n, = args
            return False,max(1,abs(n))
        if kind=='quotient':
            a,k = args
            if k<1:
                flags.add('divisor')
            return inspect(a)[0],1
        if kind=='scale':
            k,b = args
            a = ['literal',k]
        else:
            assert kind=='product'
            a,b = args
        x,m = inspect(a)
        y,n = inspect(b)
        if m*n>=2**63:
            flags.add('product size')
        if not (x or y):
            flags.add('spelling')
        if x and y:
            flags.add('open product')
        return x or y,m*n
    for d in values:
        pack('dim',d)
        inspect(d)
        if d[0]=='literal' and d[1]<0:
            flags.add('negative literal')
    for label,rule in [('spelling',R.spelling),('length number',R.dangling),('fresh bound',R.row_unbound),
                       ('divisor',R.shape),('product size',R.product),
                       ('open product',R.shape),('negative literal',R.shape)]:
        if label in flags:
            yield label,rule


def bounds(pair):
    lo,hi = pair
    if lo[0]==hi[0]=='literal' and lo[1]>hi[1]:
        yield 'range',R.use_empty


def constraints(entries):
    keys = [pack('constraint',x) for x in entries]
    assert keys==sorted(set(keys))
    for kind,x,*rest in entries:
        if kind=='conditioned':
            y,premises = rest
            assert pack('dim',x)<=pack('dim',y)
            yield from constraints(premises)
            yield from dimensions([x,y])
            if not premises and 'product' not in (x[0],y[0]):
                yield 'empty premises',R.scope_spelling
        elif kind=='within':
            (lo,hi), = rest
            assert lo!=hi
            yield from dimensions([x,lo,hi])
            yield from bounds([lo,hi])
            if x[0]==lo[0]==hi[0]=='literal' and not lo[1]<=x[1]<=hi[1]:
                yield 'literal membership',R.shape
        else:
            assert kind=='divisible'
            k, = rest
            yield from dimensions([x])
            if k<1:
                yield 'divisor',R.shape
            elif x[0]=='literal' and x[1]%k:
                yield 'literal divisibility',R.shape


def settings(v):
    if v['operation']=='extent':
        assert set(v)=={'operation','settings','instance'} and len(v['settings'])==1
    else:
        assert set(v)=={'operation','settings','instance','signature'}
        assert v['operation']=='fixture' and v['signature']==['length']*2 and len(v['settings'])==2
    for i,(kind,arg) in enumerate(v['settings']):
        if kind=='length':
            for problem,rule in dimensions([arg]):
                yield f'setting {i} {problem}',rule
        else:
            assert [kind,arg]==['number',[['u8'],'0x01']]
            yield f'setting {i} type',R.setting
    if v['instance'] is not None:
        yield 'instance',R.setting


def loop(site,v):
    assert v['operation']==site
    scan = site=='scan'
    assert set(v)=={'operation','axis','operands','results','slices','child_parameters'} | (
        {'carries','sequences'} if scan else {'sliced'})
    start = v.get('carries',0)
    count = v['sequences' if scan else 'sliced']
    axis = v['axis']
    ins,outs = v['operands'],v['results']
    assert 0<=axis<=255 and min(start,count,v['child_parameters'])>=0
    assert all(len(shape)<=SPEC['limit']['axes'] and all(0<=n<2**63 for n in shape)
               for shape in ins+outs)
    if not count:
        yield 'zero group',R.setting
    if start>len(outs) or len(ins)-start<count:
        yield 'group count',R.count
    sliced = ins[start:start+count]
    assert v['slices']==sliced
    length = sliced[0][axis] if sliced and axis<len(sliced[0]) else None
    for group,items in [('slice',sliced),('stacked',outs[start:])]:
        for j,shape in enumerate(items):
            if len(shape)<=axis:
                yield f'{group} {j} axis',R.axis
            elif length is not None and shape[axis]!=length:
                yield f'{group} {j} length',R.shape
    for i in range(min(len(ins),len(outs),start)):
        if outs[i]!=ins[i]:
            yield f'carry {i}',R.shape
    if v['child_parameters']!=len(ins):
        yield 'child arity',R.count


def writer(v):
    assert set(v)=={'child0_axis','child1_rank','equal','sub_operands'}
    dim = v['child0_axis']
    pack('dim',dim)
    if dim[0]=='add' and dim[1][0]==dim[2][0]=='literal':
        yield 'spelling',R.spelling
    else:
        assert dim==['literal',3]
    seen = set()
    for op,x,y in v['equal']:
        assert op=='equal'
        key = frozenset([pack('dim',x),pack('dim',y)])
        if key in seen:
            yield 'duplicate',R.duplicate
        seen.add(key)
    if v['child1_rank']>SPEC['limit']['axes']:
        yield 'limit',R.count_limit
    if v['sub_operands']!=2:
        yield 'row',R.count


def staged(site,v):
    if 'constraints' in v:
        assert site in ('constraint','entry','premise','declarations') and set(v)=={'constraints'}
        yield from constraints(v['constraints'])
    elif site=='scope':
        assert set(v)=={'range'}
        yield from dimensions(v['range'],True)
        yield from bounds(v['range'])
    elif site=='setting':
        yield from settings(v)
    elif site in ('map','scan'):
        yield from loop(site,v)
    elif site=='writer':
        yield from writer(v)
    else:
        from stage_checks import local_checks
        yield from local_checks(site,v)
