"""Replay the small storage doubles from their bytes, in packing 05 §15 order.

The record fixtures here have fewer than the minimum cut size, no shared
rows, and at most one list level. Refuse other shapes in this check.
"""
from rules import R
from verify import split, tag, split_object, pack
from wire import SPEC, STORAGE, digest, freeze, AIR, hexed


class Cursor:
    def __init__(self,data):
        self.data = data
        self.pos = 0

    def read(self,n):
        self.pos += n
        assert self.pos<=len(self.data)
        return self.data[self.pos-n:self.pos]

    def number(self):
        value = 0
        for shift in range(0,70,7):
            b = self.read(1)[0]
            value |= (b&127)<<shift
            if b<128:
                return value
        raise ValueError('Invalid count in storage control')

    def block(self):
        return self.read(self.number())

    def key(self):
        return self.read(32).hex()

    def many(self,read):
        return [read() for _ in range(self.number())]

    def remaining(self):
        return len(self.data)-self.pos


def object_id(kind,data):
    name = ('mf-object/1 '+kind).encode()
    return digest(len(name).to_bytes(8,'little')+name+len(data).to_bytes(8,'little')+data).hex()


PROFILE = object_id('blob',pack('storage_profile',['air-core/3','air-se/3',hexed(freeze(AIR))]))


def stored_checks(row,pool,roots):
    errors = []
    def report(place,rule):
        errors.append((place,rule))

    def read(key):
        kind,data = pool[key]
        if key in row.get('replace',{}):
            data = bytes.fromhex(row['replace'][key])
        if key not in row['objects']:
            report('open',R.missing_object)
        elif object_id(kind,data)!=key:
            report('ID',R.object_digest)
        return Cursor(data)

    def finish(cursor,place):
        if cursor.remaining():
            report(place,R.object_surplus)

    def auxiliary(key,kind):
        c = read(key)
        envelope,profile,code = c.block(),c.key(),c.number()
        if envelope!=b'mf-air-aux/03' or profile!=PROFILE:
            report('envelope',R.header)
        if code!=kind:
            report('kind',R.kind)
        payload = Cursor(c.block())
        if kind==6 and any(b>1 for b in payload.data[-2:]):
            report('summary byte',R.flag)
        finish(c,'auxiliary end')
        return payload

    if 'manifest' in row:
        c = read(row['manifest'])
        parts = split_object('manifest',c.data)
        if parts[5].hex()!=PROFILE:
            report('manifest profile',R.header)
        parents = Cursor(parts[1])
        generations = [Cursor(split_object('manifest',pool[p][1])[2]).number()
                       for p in parents.many(parents.key)]
        if Cursor(parts[2]).number()!=max(generations,default=-1)+1:
            report('generation',R.manifest)
        attachments = Cursor(parts[-1])
        pairs = attachments.many(lambda:(attachments.number(),attachments.key()))
        if pairs!=sorted(set(pairs)):
            report('attachment order',R.manifest)
        read(PROFILE)
        return errors

    head = read(row['stored'])
    if head.read(7)!=b'MF-AIR\x05':
        report('head',R.header)
    if head.key()!=PROFILE:
        report('profile ID',R.header)
    boundary = split(head.block())
    yields = split(boundary[-1])

    def tree():
        count = head.number()
        if not count:
            assert head.number()==0
            return count,None,None,None
        return count,head.number(),head.key(),head.number()

    params = tree()
    if params[0]>SPEC['limit']['ports']:
        report('parameter count',R.storage_limit)
    exits_id = head.key()
    rows = tree()
    assert tree()[0]==0
    if head.remaining()<32:
        report('head end',R.object_short)
        return errors
    summary_id = head.key()
    finish(head,'head end')
    read(PROFILE)
    if params[0]>SPEC['limit']['ports']:
        return errors

    def pages(spec):
        count,height,key,total = spec
        if not count:
            return []
        assert height<=1 and count<STORAGE['cut']['rows_low']
        if not height:
            return [read(key)]
        c = read(key)
        return [read(h) for h,_ in c.many(lambda:(c.key(),c.number()))]

    param_pages = pages(params)
    types = []
    for c in param_pages:
        dictionary = c.many(c.block)
        for _ in range(c.number()):
            types.append(dictionary[c.number()])
            c.block()
            c.block()
        finish(c,'parameter page end')
        if len(set(dictionary))!=len(dictionary):
            report('parameter types',R.dictionary)

    def links(key,kind):
        c = auxiliary(key,kind)
        def link():
            value = c.number()
            index = c.number() if value&1 else 0
            return (value>>1)&3,value>>3,index,c.block()
        return c.many(link)

    exits = links(exits_id,3)
    row_pages = pages(rows)
    records = []
    child_summaries = []
    visited = set()
    for c in row_pages:
        ops = c.many(c.key)
        ports = c.many(c.block)
        children = c.many(c.key)
        args = c.many(c.key)
        for _ in range(c.number()):
            op = c.number()
            results = [ports[i] for i in c.many(c.number)]
            attrs = split(c.block())
            instance = c.number()
            if instance:
                c.number()
            child,inputs = children[c.number()],args[c.number()]
            if instance!=tag(attrs[1]):
                report('instance',R.instance)
            records.append((op&1,results,inputs))
        finish(c,'row page end')
        if len(set(ops))!=len(ops):
            report('operations',R.dictionary)
        for op in ops:
            if op in visited:
                continue
            visited.add(op)
            target = auxiliary(op,0)
            assert target.number()==0
            m = read(target.key())
            meaning = split(m.block())
            form = m.number()
            deps = m.many(lambda:(m.number(),m.key()))
            finish(m,'meaning end')
            if form!=tag(meaning[6]):
                report('form',R.meaning)
            if [k for k,_ in deps]!=[tag(split(d)[0]) for d in split(meaning[-1])]:
                report('dependencies',R.meaning)
        for group in children:
            child_list = auxiliary(group,1)
            for component in child_list.many(child_list.key):
                ref = auxiliary(component,0)
                assert ref.number()==1
                child = split_object('air-region',read(ref.key()).data)
                # The two worked branches are a stopping roll and an
                # empty passthrough, respectively.
                stops = bool(Cursor(child[6]).number())
                child_summaries.append((auxiliary(child[-1].hex(),6).data[-2],stops))
    inputs = [links(key,2) for _,_,key in records]
    summary = auxiliary(summary_id,6)
    if any(flag!=stops for flag,stops in child_summaries):
        report('child summary',R.summary)

    # The visible exits leave out the strict yield. Compare their typed
    # sources, then walk operand references in order (§10.1).
    strict = bool(records and records[-1][0])
    if strict and len(exits)==len(yields):
        report('strict exit',R.strict_storage)
    bad_link = False
    order = []
    def visit(i):
        if i in order:
            return
        for kind,dist,_,_ in inputs[i]:
            if kind==1:
                visit(i-dist)
        if records[i][0]:
            earlier = [j for j in range(i) if records[j][0]]
            if earlier:
                visit(earlier[-1])
        order.append(i)

    for kind,distance,index,port in exits[:len(yields)-int(strict)]:
        if kind:
            i = len(records)-distance
            if kind!=1 or records[i][1][index]!=port:
                bad_link = True
            visit(i)
        elif split(port)[0]!=types[distance]:
            bad_link = True
    if bad_link:
        report('exit link',R.link)
    if strict:
        visit(len(records)-1)
    if order!=list(range(len(records))):
        report('row order',R.row_order)
    for name,spec,leaves,actual in [('parameter',params,param_pages,len(types)),
                                    ('row',rows,row_pages,len(records))]:
        if len(leaves)>1:
            report(name+' cut',R.cut)
        if actual and (spec[0]!=actual or spec[-1]!=actual):
            report(name+' total',R.tree)
    for typ in types:
        if tag(typ)==0:
            for axis in split(split(typ[4:])[1]):
                dim = split(axis)[0]
                if tag(dim)==1 and int.from_bytes(split(dim[4:])[0],'little',signed=True)<0:
                    report('parameter length',R.shape)
    if summary.data[-2]<=1 and summary.data[-2]!=any(stops for _,stops in child_summaries):
        report('summary',R.summary)
    if 'base' in row:
        root = roots[row['base']]
    else:
        # The remaining controls are one-parameter passthroughs.
        from records import Region, port, tensor
        typ, = types
        dim = split(split(split(typ[4:])[1])[0])[0]
        n = int.from_bytes(split(dim[4:])[0],'little',signed=True)
        assert typ==pack('type',tensor('f32',n))
        g = Region([port(tensor('f32',n))])
        root = g.finish(g.params).root
    if row['root']!=root:
        report('asked root',R.root)
    return errors
