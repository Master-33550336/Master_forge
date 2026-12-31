"""Packing 05 §15 diagnostics for tests of pending cases. No admission decision.

The record fixtures here have fewer than the minimum cut size, no shared
rows, and at most one list level. Refuse other shapes in this check.
"""
import re
from audit_air import SCHEMA, identity, passthrough, vector
from verify import R, split, tag, pack, varint
from schema_data import SPEC, STORAGE, STORE, digest


class InvalidNumber(ValueError):
    pass


class Cursor:
    def __init__(self,data):
        self.data = data
        self.pos = 0

    def read(self,n):
        self.pos += n
        assert self.pos<=len(self.data)
        return self.data[self.pos-n:self.pos]

    def number(self):
        start = self.pos
        value = 0
        for shift in range(0,70,7):
            b = self.read(1)[0]
            value |= (b&127)<<shift
            if b<128:
                if value>=2**64 or self.data[start:self.pos]!=varint(value):
                    raise InvalidNumber
                return value
        raise InvalidNumber

    def block(self):
        return self.read(self.number())

    def key(self):
        return self.read(32).hex()

    def many(self,read):
        count = self.number()
        assert count<=self.remaining()
        return [read() for _ in range(count)]

    def remaining(self):
        return len(self.data)-self.pos


def object_id(kind,data):
    name = ('mf-object/1 '+kind).encode()
    return digest(len(name).to_bytes(8,'little')+name+len(data).to_bytes(8,'little')+data).hex()


PROFILE = object_id('blob',pack('storage_profile',['air-core/3','air-se/3',SCHEMA]))
# The first worked record is independently pinned by the frozen example.
# Trust bytes in the pool only after checking every ID down from this head.
HEAD,ROOT = re.search(r'^record (\w+) root (\w+)',(STORE/'examples-v1.txt').read_text(),re.M).groups()


def parse(kind,c,report):
    """Read one complete object before following its ordered references."""
    refs = []
    def link(target):
        key = c.key()
        refs.append((key,target))
        return key

    def finish():
        if c.remaining():
            report(f'{kind} end',R.object_surplus)

    def tree(leaf):
        count,level = c.number(),c.number()
        if count>SPEC['limit']['ports' if leaf=='air-parameters' else 'rows']:
            report('count',R.storage_limit)
            # This field has failed. Continue with the worked record's
            # actual count so the failed count alone cannot imply a bad tree.
            assert leaf=='air-parameters'
            count = 4
        if not count:
            assert level==0
            return 0,None,0
        assert level<=1
        return count,link(('list',leaf) if level else leaf),c.number()

    if kind=='profile':
        assert object_id('blob',c.data)==PROFILE
        return None,refs
    if kind=='air-region':
        if c.read(7)!=b'MF-AIR\x05':
            report('head',R.header)
        if c.key()!=PROFILE:
            report('profile ID',R.header)
        refs.append((PROFILE,'profile'))
        boundary = c.block()
        params = tree('air-parameters')
        exits = link(3)
        rows = tree('air-rows')
        assert tree('air-gaps')==(0,None,0)
        if c.remaining()<32:
            report('head end',R.object_short)
            return None,refs
        value = boundary,params,exits,rows,link(6)
    elif isinstance(kind,tuple):
        value = c.many(lambda:(link(kind[1]),c.number()))
        assert len(value)==2
    elif kind=='air-meaning':
        value = c.block()
        form = c.number()
        deps = c.many(lambda:(c.number(),link(0)))
        finish()
        meaning = split(value)
        if form!=tag(meaning[6]):
            report('form',R.meaning)
        if [k for k,_ in deps]!=[tag(split(d)[0]) for d in split(meaning[-1])]:
            report('dependencies',R.meaning)
        return (value,deps),refs
    elif kind in ('air-parameters','air-rows'):
        # Expand every dictionary reference, checking first-use order separately.
        tables = [c.many(c.block)] if kind=='air-parameters' else [
            c.many(lambda:link(0)),c.many(c.block),c.many(lambda:link(1)),c.many(lambda:link(2))]
        used = [[] for _ in tables]
        def item(i,index):
            v = tables[i][index]
            if v not in used[i]:
                used[i].append(v)
            return v
        def entry():
            if kind=='air-parameters':
                return item(0,c.number()),c.block(),c.block()
            op = c.number()
            results = c.many(lambda:item(1,c.number()))
            attrs = c.block()
            option = c.number()
            assert option in (0,1)
            instance = c.number() if option else None
            children,inputs = item(2,c.number()),item(3,c.number())
            if split(attrs)[1]!=pack('option(u64)',instance):
                report('instance',R.instance)
            return item(0,op>>1),op&1,results,attrs,children,inputs
        value = c.many(entry)
        finish()
        if used!=tables:
            report(kind+' dictionary',R.dictionary)
        return value,refs
    elif kind=='manifest':
        assert c.read(7)==b'MF-REV\x01'
        parents = c.many(c.key)
        generation,record,root = c.number(),c.key(),c.key()
        if c.key()!=PROFILE:
            report('manifest profile',R.header)
        refs.extend([(PROFILE,'profile'),(record,'air-region')])
        lock = c.key()
        assert c.number()==0
        pairs = c.many(lambda:(c.number(),c.key()))
        finish()
        # Only revisions with a single first-generation parent occur here.
        if len(parents)==1 and generation!=1:
            report('generation',R.manifest)
        if len(set(parents))!=len(parents) or pairs!=sorted(set(pairs)) or sum(i==1 for i,h in pairs)!=1:
            report('attachments or parents',R.manifest)
        return (parents,generation,record,root,lock,pairs),refs
    else:
        assert kind in (0,1,2,3,6)
        if (c.block(),c.key())!=(b'mf-air-aux/03',PROFILE):
            report('envelope',R.header)
        if c.number()!=kind:
            report('kind',R.kind)
        payload = Cursor(c.block())
        if kind==0:
            target = payload.number()
            assert target in (0,1)
            key = payload.key()
            refs.append((key,('air-meaning','air-region')[target]))
            value = target,key
        elif kind==1:
            value = payload.many(payload.key)
            refs.extend((key,0) for key in value)
        elif kind==6:
            channels = payload.many(payload.block)
            stop,random = payload.read(2)
            if max(stop,random)>1:
                report('summary byte',R.flag)
            value = channels,stop,random
        else:
            def source():
                word = payload.number()
                index = payload.number() if word&1 else None
                return (word>>1)&3,word>>3,index,payload.block()
            value = payload.many(source)
        assert not payload.remaining()
    finish()
    return value,refs


def walk(pool,key,kind,report,row=None):
    parsed,active = {},set()
    stack = [(key,kind,False)]
    available = set(row['objects']) if row else pool.keys()
    replacements = row.get('replace',{}) if row else {}
    while stack:
        key,kind,finish = stack.pop()
        if finish:
            active.remove(key)
            continue
        if key in active:
            report('cycle',R.object_cycle)
            continue
        if key in parsed:
            assert parsed[key][0]==kind
            continue
        if key not in available:
            report('open',R.missing_object)
        actual,data = pool[key]
        if key in replacements:
            data = bytes.fromhex(replacements[key])
        if object_id(actual,data)!=key:
            report('ID',R.object_digest)
            if kind=='profile':
                data = pool[PROFILE][1]
        expected = ('air-list' if isinstance(kind,tuple) else
                    'blob' if kind=='profile' or isinstance(kind,int) else kind)
        assert actual==expected
        value,refs = parse(kind,Cursor(data),report)
        parsed[key] = kind,value
        active.add(key)
        stack.append((key,kind,True))
        stack.extend((h,k,False) for h,k in reversed(refs))
    assert replacements.keys()<=parsed.keys()
    return parsed


def expand(objects,tree):
    count,key,total = tree
    if not count:
        return [],False,False
    kind,entries = objects[key]
    leaves = entries if isinstance(kind,tuple) else [(key,total)]
    values = [v for page,_ in leaves for v in objects[page][1]]
    assert len(values)<STORAGE['cut']['rows_low']
    mismatch = count!=len(values) or total!=len(values) or any(
        len(objects[page][1])!=n for page,n in leaves)
    return values,len(leaves)>1,mismatch


def worked_reference(pool):
    def unexpected(place,rule):
        raise ValueError(f'Invalid worked record at {place}: {rule}')
    return walk(pool,HEAD,'air-region',unexpected)


def compare_record(actual,stored,reference,report):
    """Match the decoded record to the pinned example, including subtrees.

    Equal IDs already prove equality of every byte after the two walks.
    For different IDs follow the changed edges down to the affected field.
    Reject changes outside the small supported family.
    """
    def same(key,expected):
        if key==expected:
            return
        kind,a = actual[key]
        typ,b = reference[expected]
        assert kind==typ
        if kind==0:
            assert a[0]==b[0]
            same(a[1],b[1])
        elif kind==1:
            for child,original in zip(a,b,strict=True):
                same(child,original)
        elif kind=='air-meaning':
            # A missing dependency was reported at the end of the object.
            assert a[0]==b[0] and (not a[1] or a[1]==b[1])
        elif kind=='air-region':
            assert a[:-1]==b[:-1]
            compare_summary(a[-1],b[-1],'child summary')
        else:
            raise ValueError(f'Unexpected change in {kind}')

    def compare_summary(key,expected,place):
        channels,stop,random = actual[key][1]
        wanted,flag,rng = reference[expected][1]
        assert channels==wanted and random==rng
        if stop<=1 and stop!=flag:
            report(place,R.summary)

    boundary,params,exits,rows,summary = actual[stored][1]
    original,parameters,outputs,operations,flags = reference[HEAD][1]
    assert boundary==original
    ports,pcut,ptree = expand(actual,params)
    assert ports==expand(reference,parameters)[0]
    records,cut,tree = expand(actual,rows)
    canonical = expand(reference,operations)[0]
    # The first two rows are identical computations. Trace the uses to
    # tell which one was visited first, even when their identities agree.
    for a,b in zip(records,canonical,strict=True):
        assert a[1:4]==b[1:4]
        same(a[0],b[0])
        same(a[4],b[4])
    links = actual[exits][1]
    correct = reference[outputs][1]
    if len(links)==len(correct)+1:
        report('strict exit',R.strict_storage)
        strict = records[-1][2]
        correct = correct+[(1,1,len(strict)-1,strict[-1])]
    if links!=correct:
        report('exit link',R.link)
    for a,b in zip(links,correct,strict=True):
        assert a[1:3]==b[1:3] and a[0] in (b[0],3)
        if a[3]!=b[3]:
            scalar = [['tensor',[['concrete',['i32']],None,None],[]],['value'],None]
            assert a[3]==pack('port',scalar)
    # Operand link targets are compared under a single consistent
    # permutation. Reject any other difference in kind, port or source.
    positions = {}
    for i,(a,b) in enumerate(zip(records,canonical)):
        for x,y in zip(actual[a[5]][1],reference[b[5]][1],strict=True):
            if y[0]!=1:
                assert x==y
                continue
            assert x[0]==1 and x[2:]==y[2:] and 1<=x[1]<=i
            assert positions.setdefault(i-y[1],i-x[1])==i-x[1]
    if any(i!=j for i,j in positions.items()):
        assert positions[0]==1 and positions[1]==0
        report('row order',R.row_order)
    for failed,place,rule in [(pcut,'parameter cut',R.cut),(ptree,'parameter total',R.tree),
                              (cut,'row cut',R.cut),(tree,'row total',R.tree)]:
        if failed:
            report(place,rule)
    compare_summary(summary,flags,'summary')
    return '0x'+ROOT


def simple_record(actual,stored,report):
    boundary,params,exits,rows,summary = actual[stored][1]
    ports,cut,tree = expand(actual,params)
    assert not cut and rows==(0,None,0)
    if tree:
        report('parameter total',R.tree)
    (typ,role,name), = ports
    dim = split(split(split(typ[4:])[1])[0])[0]
    n = int.from_bytes(split(dim[4:])[0],'little',signed=True)
    assert n in (-1,1)
    p = vector([n])
    region = passthrough(p,[[],[]])
    assert (typ,role,name)==(pack('type',p[0]),pack('role',p[1]),pack('option(text(text))',None))
    assert boundary==pack('region_boundary',region[2:7]+[[p]])
    assert actual[exits][1]==[(0,0,None,pack('port',p))]
    if n<0:
        report('parameter length',R.shape)
    channels,stop,random = actual[summary][1]
    assert not channels and not random
    if stop==1:
        report('summary',R.summary)
    return identity('region',region)


def stored_checks(row,pool,reference):
    errors = []
    def report(place,rule):
        errors.append((place,rule))

    if 'manifest' in row:
        actual = walk(pool,row['manifest'],'manifest',report,row)
        parents,_,stored,root,lock,pairs = actual[row['manifest']][1]
        parent, = parents
        # The parent is a first revision. Its generation is supplied by
        # the fixture, outside the profile and record walk (§15).
        kind,data = pool[parent]
        assert kind=='manifest' and object_id(kind,data)==parent
        ancestor,_ = parse(kind,Cursor(data),report)
        assert ancestor==([],0,HEAD,ROOT,lock,sorted(pairs))
        assert stored==HEAD and root==ROOT
        return errors

    key = row['stored']
    actual = walk(pool,key,'air-region',report,row)
    if actual[key][1] is None:
        # Only the last byte of the summary ID may be missing.
        short = pool[key][1]
        assert short[7:]==pool[HEAD][1][7:-1]
        return errors
    if 'base' in row:
        assert row['base']=='emit-first', 'Base label differs from the worked record'
        root = compare_record(actual,key,reference,report)
    else:
        root = simple_record(actual,key,report)
    if row['root']!=root:
        report('asked root',R.root)
    return errors
