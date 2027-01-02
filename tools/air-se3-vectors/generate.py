"""Rebuild and compare the frozen corpus. Run without -O."""
import argparse
from collections import defaultdict
from hashlib import sha256
from itertools import permutations
import json
from random import Random

from records import (DTYPES, KEY, ORDER, STRICT, REGISTERED, SCHEMA, Region, builtin,
                     exchange, identity, length, number, port, tensor, worked)
from rules import R
from storage import Store, add, chain, cuts
from verify import pack, stored_fields, varint
from wire import (AIR, STORE, SPEC, STORAGE, TYPES, digest, encode, fields, frame,
                  freeze, hexed, n, sample, sequence, u64, unhex, variants)

OUT = AIR / 'vectors'
SEED = 0xA173
COUNT = 10000


def raw(typ, value):
    data = encode(typ, value)
    assert data == pack(typ, value), typ
    return data


def value(typ, v):
    ans = dict(type=typ, value=v, hex=raw(typ, v).hex())
    if typ in ORDER or typ in ('view_region','view_node'):
        ans['digest'] = identity(typ, v)
    return ans


def label(typ, case):
    return typ + ('.' + case if case else '')


def constructors(files):
    for typ, case in variants():
        v = sample(typ, case)
        name = label(typ, case)
        files['constructors'].append(dict(id=name, **value(typ, v)))
        tag, layout = fields(typ, case)
        args = v[1:] if tag else v
        parts = [raw(t, x) for (_, t), x in zip(layout, args)]
        # A tuple has no field names on the wire. Equal-width swaps may
        # decode perfectly. In that case require different bytes, not denial.
        if parts:
            for action, changed in [('missing',parts[:-1]), ('repeated',parts + parts[-1:])]:
                files['structure'].append(dict(id=name+'.'+action, type=typ,
                    hex=(tag + frame(changed)).hex(), answer=R.field_count))
        files['structure'].append(dict(id=name+'.extra', type=typ,
            hex=(tag+frame(parts+[b''])).hex(), answer=R.field_count))
        if len(parts) >= 2:
            if parts[0] == parts[1]:
                args = list(args)
                args[1] = alternate(layout[1][1], args[1])
                parts[1] = raw(layout[1][1], args[1])
            assert parts[0] != parts[1]
            files['structure'].append(dict(id=name+'.swap', type=typ,
                original=(tag+frame(parts)).hex(),
                hex=(tag+frame([parts[1],parts[0],*parts[2:]])).hex(), answer='different bytes'))
        for field, field_type in layout:
            for path, kind in collections(field_type, name+'.'+field):
                elem, limit = sequence(kind)
                cap = SPEC['limit'][limit]
                for k in (0,1,cap,cap+1):
                    row = dict(id=path+'.'+str(k), type=kind, count=k, prefix=u64(k).hex(),
                               answer=R.count_limit if k>cap else 'within count limit')
                    if k <= cap:
                        if kind.startswith('set('):
                            row['entries'] = 'divisible(length(0), i+1) in unsigned byte order for 0 <= i < count'
                        else:
                            row['item'] = raw(elem, sample(elem)).hex()
                    files['counts'].append(row)


def collections(typ, path):
    if typ.startswith('option('):
        yield from collections(typ[7:-1], path+'.some')
    elif typ.startswith(('list(', 'set(')):
        yield path, typ
        yield from collections(sequence(typ)[0], path+'[]')


def alternate(typ, before):
    if typ.startswith('option('):
        return sample(typ[7:-1]) if before is None else None
    if typ.startswith(('list(', 'set(')):
        return [sample(sequence(typ)[0])] if not before else []
    if typ == 'bool':
        return not before
    if typ in TYPES:
        if TYPES[typ]['kind'] == 'tuple':
            out = list(before)
            out[0] = alternate(fields(typ, None)[1][0][1], before[0])
            return out
        cases = [s.split()[1].rstrip(':') for s in TYPES[typ]['cases']]
        if len(cases) > 1:
            return sample(typ, cases[1] if before[0] == cases[0] else cases[0])
        raise ValueError('Singleton enum has no second tag')
    if typ.startswith('text'):
        return before+'!'
    if typ == 'digest' or typ.startswith('bytes('):
        return hexed(bytes([unhex(before)[0]^1])+unhex(before)[1:])
    return before ^ 1


def storage_counts(files):
    # These are independent checks. A dictionary can have at most as many
    # entries as uses. Even that many may exceed the object byte budget.
    a,s,c = SPEC['limit'],STORAGE['limit'],STORAGE['cut']
    page = c['rows_high']
    for path,cap,check in [
        ('air-region.parameter_count',a['ports'],'ports'),
        ('air-region.expanded_parameters',a['ports'],'sum of parameter leaf counts'),
        ('air-region.row_count',s['rows'],'rows'),
        ('air-region.shared_count',s['rows'],'at most row_count'),
        ('air-parameters.types',page,'at most one type per parameter'),
        ('air-parameters.entries',page,'parameter cut'),
        ('air-list.entries',c['list_high'],'list cut'),
        ('air-rows.operations',page,'one operation per row'),
        ('air-rows.results',page*a['results'],'at most rows times results, before byte budget'),
        ('air-rows.children',page,'one child list per row'),
        ('air-rows.operands',page,'one operand list per row'),
        ('air-rows.rows',page,'row cut'),
        ('air-rows.row.results',a['results'],'results including strict'),
        ('air-gaps.gaps',c['gaps_high'],'gap cut'),
        ('air-meaning.dependencies',a['dependencies'],'same count as meaning'),
        ('children.children',a['children'],'node children'),
        ('operands.links',a['ports'],'node inputs before elision'),
        ('exits.links',a['ports'],'yields before elision'),
        ('summary.channels',a['ports'],'at most one per yield including strict'),
        ('manifest.parents',s['parents'],'parents'),
        ('manifest.attachments',s['attachments'],'attachments'),
        ('packed_layout.shape',a['axes'],'logical tensor rank')]:
        for k in (0,1,cap,cap+1):
            assert n(k)==varint(k)
            files['counts'].append(dict(id=path+'.'+str(k),type='storage',count=k,check=check,
                prefix=None if path in ('air-gaps.gaps','air-region.expanded_parameters') else n(k).hex(),
                within_upper_bound=k<=cap))
    # Isolate size before interpreting contents. No allocation of a large
    # dictionary, nor an assumption that one result per row is the maximum.
    for kind in STORAGE['object']['types']:
        for size in (0,1,s['object_bytes'],s['object_bytes']+1):
            files['counts'].append(dict(id=kind+'.bytes.'+str(size),type='object size',
                kind=kind,repeat='00',count=size,within_upper_bound=size<=s['object_bytes']))


def depths(files):
    x = length(0)
    for typ,base,wrap in [
        ('type',tensor('i32'),lambda v:['tuple',[v]]),
        ('dim',x,lambda v:['scale',1,v]),
        ('constraint',['divisible',x,2],lambda v:['conditioned',x,['literal',1],[v]]),
        ('expr',['equal',['int',0],['int',1]],lambda v:['not',v]),
        ('expr_type',['int'],lambda v:['list',v])]:
        v = base
        # §13.4 counts the dimension in divisible and the integers in equal.
        for depth in range(3 if typ in ('expr','constraint') else 2,66):
            v = wrap(v)
            if depth>=64:
                files['depth'].append(dict(depth=depth,**value(typ,v),
                    expected='accept' if depth==64 else R.count_limit))


def limits(files):
    for typ in ['u8','u32','u64','i64','bool','digest']:
        endpoints = {'i64':[-2**63,-1,0,2**63-1], 'bool':[False,True],
                     'digest':[hexed(bytes(32)),hexed(b'\xff'*32)]}
        for v in endpoints[typ] if typ in endpoints else [0,2**int(typ[1:])-1]:
            files['widths'].append(dict(**value(typ,v), longer=raw(typ,v).hex()+'00',
                                        answer=R.field_length))
    for i in sorted({0,2**64-1} | {2**b+x for b in range(7,64,7) for x in (-1,0,1)}):
        data = n(i)
        assert data == varint(i)
        files['widths'].append(dict(type='n', value=i, hex=data.hex(),
            longer=(data[:-1]+bytes([data[-1]|128,0])).hex(), answer=R.number))
    for i in [0,1,-1,2**64-1,-2**64,2**130+3]:
        magnitude = abs(i).to_bytes((abs(i).bit_length()+7)//8, 'little')
        data = frame([bytes([i<0]),magnitude])
        assert data == pack('list(bytes(literal_bytes), axes)',[hexed(bytes([i<0])),hexed(magnitude)])
        files['widths'].append(dict(type='whole',value=str(i),hex=data.hex(),
                                    longer=frame([bytes([i<0]),magnitude+b'\0']).hex(),
                                    answer='nonminimal magnitude'))
    for typ in DTYPES[4:13]:
        width = 1 if typ == 'bool' else int(typ[1:])
        lo = -2**(width-1) if typ.startswith('i') else 0
        hi = 2**width + lo - 1
        for i in sorted({lo,hi,0,1}):
            item = number(typ,i)
            bits = (i % 2**width).to_bytes(max(1,width//8),'little')
            assert item[1][1] == hexed(bits)
            files['elements'].append(dict(element=typ, integer=i, **value('setting',item),
                longer=raw('setting',['number',[[typ],hexed(bits+b'\0')]]).hex(),
                answer=R.setting))
    for typ, width, nan in [('f64',64,0x7ff8000000000000),('f32',32,0x7fc00000),
                            ('bf16',16,0x7fc0),('f16',16,0x7e00)]:
        for word in [0,1<<(width-1),nan+1,nan+2,(1<<(width-1))|nan|3]:
            data = hexed(word.to_bytes(width//8,'little'))
            files['elements'].append(dict(element=typ, bits=word,
                **value('setting',['number',[[typ],data]]),
                longer=raw('setting',['number',[[typ],data+'00']]).hex(),answer=R.setting))
    # §13.4. Each site checks the numeric boundary independently.
    rule_checks = {
        'rule_items':[('encoded',R.count_limit),('definition',R.definition_limit),
                      ('row step 5',R.rule_limit),('row step 11',R.rule_limit)],
        'proof_steps':[('definition',R.proof_limit)],
        'rule_operations':[('row step 11',R.rule_limit)],
        'rule_visits':[('row step 11',R.rule_limit)],
        'rule_live_bytes':[('row step 11',R.rule_limit)],
    }
    for schema, spec in [('air',SPEC),('storage',STORAGE)]:
        for name, cap in spec['limit'].items():
            for i in [cap-1,cap,cap+1]:
                ok = i>=cap if name=='minimum_delay' else i<=cap
                assert n(i)==varint(i) and raw('u64',i)==u64(i)
                row = dict(schema=schema, limit=name, value=i,
                           hex=(n(i) if schema=='storage' else u64(i)).hex(), within_limit=ok)
                if schema=='air' and not ok and name in rule_checks:
                    row['refusals'] = [dict(site=site,phase=r.phase,name=r.name,reason=r.reason)
                                       for site,r in rule_checks[name]]
                files['limits'].append(row)
    storage_counts(files)
    depths(files)
    for data,answer in [('ff'*9+'02',R.number),('ff'*10+'00',R.number),('80',R.object_short)]:
        files['widths'].append(dict(type='n',invalid=data,answer=answer))
    for a in DTYPES[:4]+DTYPES[13:]:
        for b in DTYPES[:4]+DTYPES[13:]:
            def covers(x,y):
                return x==y or x=='f64' or (x=='f32' and y!='f64') or (
                    x in ('f16','bf16') and y.startswith('f8'))
            files['floors'].append(dict(asked=a, floor=b,
                held=a if covers(a,b) else b if covers(b,a) else 'f32',
                **value('type',tensor(a,floor=b))))


def graphs():
    yield 'emit-first', worked(True)
    yield 'emit-last', worked(False)
    fp = port(tensor('f32', 4))
    x = port(fp[0], 'input')
    weight = port(fp[0], ['parameter',3,0])
    g = Region([x,weight,x])
    a, = g.row(add(), g.params[:2], [fp])
    g.finish(g.row(add(), [a,g.params[1]], [fp]), [port(fp[0],'output')])
    yield 'sdk-weight-unread-parameter',g
    for twice in [False, True]:
        g = Region([fp,fp], strict=True)
        s, = g.row(add(), g.params, [fp])
        u = g.row(add(), g.params, [fp])[0] if twice else s
        yield 'twice' if twice else 'again',g.finish(g.row(add(), [s,u], [fp]))
    for rev in [False,True]:
        g = Region([x,x])
        args = list(reversed(g.params)) if rev else g.params
        yield 'operand-order-'+str(int(rev)),g.finish(g.row(add(),args,[fp]))
    for instance in [None,0]:
        c = Region([fp])
        c.finish(c.params)
        g = Region([x])
        yield 'instance-'+str(instance),g.finish(g.row('call',g.params,[fp],children=[c],instance=instance))
    for op in ('map','scan'):
        c = Region([fp])
        c.finish(c.params)
        p = port(tensor('f32',4,0))
        g = Region([port(p[0],'input')])
        settings = [number('u64',1),number('u8',1)]
        if op == 'scan':
            settings = [number('u64',0),*settings,number('bool',1)]
        yield op+'-empty-axis-one',g.finish(g.row(op,g.params,[p],settings,[c]))
    # A conservative NaN declaration is allowed on a match definition.
    # Force the loop to choose ordered child digests even for the while test.
    from records import Operation, same
    observer = same().value.copy()
    observer[2],observer[9] = 'observe_copy',['observes']
    op = Operation(observer,same().body)
    c = Region([fp])
    c.finish(c.row(op,c.params,[fp]))
    seq = port(tensor('f32',2,4))
    g = Region([seq])
    settings = [number('u64',0),number('u64',1),number('u8',0),number('bool',0)]
    yield 'scan-observes',g.finish(g.row('scan',g.params,[seq],settings,[c]))
    carries = [fp,port(tensor('bool'))]
    test = Region(carries,strict=True)
    test.finish(test.params[1:])
    body = Region(carries,strict=True)
    body.finish(body.row(op,body.params[:1],[fp])+body.params[1:])
    g = Region(carries,strict=True,stop=True)
    settings = [number('u64',2),number('u64',3)]
    yield 'while-observes',g.finish(g.row('while',g.params,carries,settings,[test,body],strict=True))
    for op in ['switch','while']:
        b = port(tensor('bool'))
        c = Region([b], strict=True)
        c.finish(c.params)
        if op == 'while':
            params, settings = [b],[number('u64',1),number('u64',2)]
        else:
            params, settings = [port(tensor('i32')),b],[]
        g = Region(params,strict=True,stop=True)
        yield op,g.finish(g.row(op,g.params,[b],settings,[c,c],strict=True))
    st = ['state',['tuple',[tensor('i32'),['tuple',[KEY,tensor('f32',floor='f32')]]]]]
    state = port(st,['state',['recurrent'],1])
    g = Region([state])
    parts = g.row('state_read',g.params,[port(tensor('i32')),port(KEY),port(tensor('f32',floor='f32'))])
    yield 'nested-key-state',g.finish(g.row('state_out',g.params+parts,[state]),
        states=[[0,0]],starts=[['given']],resets=[['never']],ports=[state])
    for start, reset in [(['given'],['zeros']),(['zeros'],['start']),
                         (['literal','0x00000080'],['literal','0x0000803f'])]:
        p = port(['state',tensor('f32',floor='f32')],['state',['recurrent'],2])
        g = Region([p])
        yield 'state-'+start[0],g.finish(g.params,[p],[[0,0]],[start],[reset])
    for k in [0,3]:
        g = Region([])
        p = port(tensor('i64',k))
        yield 'result-'+str(k),g.finish(g.row('positions',[],[p]))
        g = Region([])
        yield 'setting-'+str(k),g.finish(g.row('extent',[],[port(tensor('i64'))],[['length',['literal',k]]]))
    for where in ['range','constraint','entry','together']:
        p = port(tensor('i32',length(0)))
        count = 4 if where=='together' else 2
        g = Region([p],count)
        if where in ('range','together'):
            g.scope[0][0][1] = [['literal',0],length(1)]
        if where in ('constraint','together'):
            g.scope[1].append(['divisible',length(2 if count==4 else 1),2])
        entry = [['divisible',length(count-1),3]] if where in ('entry','together') else []
        yield 'only-in-'+where,g.finish(g.params,entry=entry)
    for size in range(7):
        g = Region([fp],size)
        def spelling(indices):
            return sorted([['divisible',length(j),i+1] for i,j in enumerate(indices)],
                          key=lambda c: raw('constraint',c))
        candidates = [spelling(v) for v in permutations(range(size))]
        g.scope[1] = min(candidates,key=lambda cs: raw('scope',[g.scope[0],cs]))
        yield 'ties-'+str(size),g.finish(g.params)
    # The unobserved integer addition still contributes its strict token.
    quantity = port(tensor('i32'))
    for count in (1,2):
        g = Region([quantity],strict=True,stop=True)
        for _ in range(count):
            g.row('add',g.params*2,[quantity],strict=True)
        yield 'mandatory-'+str(count),g.finish(g.params)
    # Conditioned products allow the open expression but keep the shape check.
    d,h,w = map(length,range(3))
    prod = ['product',h,w]
    g = Region([port(tensor('f32',dim)) for dim in [d,h,w,prod]],3,True,True)
    g.scope[1] = [['conditioned',d,prod,[]]]
    yield 'residual-product',g.finish(g.row(add(),[g.params[0],g.params[3]],
                                           [port(tensor('f32',d))],strict=True))
    for k, fan in [(16,0),(300,0),(300,6),(300,7),(300,8)]:
        yield f'chain-{k}-{fan}',chain(k,fan)


def positives(files):
    gs = dict(graphs())
    objects = {}
    for name,g in gs.items():
        store = Store()
        key = store.region(g)
        use = 'program'
        if name in ('again','twice'):
            use = 'switch child'
        if name.startswith(('only-in-','ties-')):
            use = 'region before program checks'
        data = dict(id=name, use=use, root=g.root, view=g.view, stored=key.hex(), rows=len(g.rows),
                    objects=sorted(store.objects), ends=store.ends)
        if name in ('scan-observes','while-observes'):
            # The observer is a fixture outside the registered meanings.
            data.update(expected=R.operation,phase=R.operation.phase)
            files['definition-tests'].append(dict(id=name,source='graphs',expected='accept'))
        if len(g.rows)<=16:
            x = exchange(g)
            data.update(exchange=raw('exchange',x).hex(),entries=len(x[-1]))
        else:
            data.update(recipe=['chain',*map(int,name.split('-')[1:])])
        files['graphs'].append(data)
        objects.update(store.objects)
        if name in ('emit-first','sdk-weight-unread-parameter'):
            parent = store.manifest(key,g.root)
            child = store.manifest(key,g.root,[parent],1,b'fixture',names=b'y')
            files['revisions'].append(dict(id=name,parent=parent.hex(),child=child.hex(),root=g.root))
            objects.update(store.objects)
    assert gs['again'].root==gs['twice'].root
    assert gs['operand-order-0'].view==gs['operand-order-1'].view
    for name in ('residual-product','instance-None','nested-key-state','sdk-weight-unread-parameter'):
        g = gs[name]
        state = name=='nested-key-state'
        v = ['air-se/3', SCHEMA, ['state' if state else 'signature'],
             g.scope, [] if state else [p for p in g.value[1] if p!=STRICT],
             [p for p in g.exits if p!=STRICT]]
        files['boundary'].append(dict(id=name, **value('boundary_signature',v)))
    for p in SPEC['primitive']:
        op = builtin(p['name']+'@'+str(p['version']))
        files['meanings'].append(dict(id=op.value[6][1], **value('meaning',op.value)))
    for kind in ('rows','gaps','list'):
        m, cap, backup = (8,64,4) if kind=='list' else (16,256,16)
        for count, changes in [(cap+1,{m:backup,m+1:0}), (cap+1,{m:backup,cap-1:backup}),
                               (cap+1,{m-1:0}), (cap,{m:backup}), (cap+1,{cap:0}),
                               (cap+1,{}), (cap*2+3,{j:0 for j in range(1,cap*2+4)})]:
            octets = bytes(changes.get(i+1,1) for i in range(count))
            files['cuts'].append(dict(kind=kind,deciders=octets.hex(),ends=cuts(octets,kind=='list')))
    return gs, objects


def pairs(files,gs):
    # Find a short path through the type graph from an actual hash domain
    # to each nested constructor. These are preimage tests, before admission.
    from collections import deque
    queue = deque((typ,typ,[]) for typ in ORDER + ['view_node','view_region'])
    routes = {}
    while queue:
        typ, domain, path = queue.popleft()
        if typ in routes or typ not in TYPES:
            continue
        routes[typ] = domain,path
        for parent,case in variants():
            if parent!=typ:
                continue
            for i,(_,child) in enumerate(fields(typ,case)[1]):
                depth = 0
                while child.startswith(('list(','set(','option(')):
                    if child.startswith('option('):
                        child = child[7:-1]
                    else:
                        child = sequence(child)[0]
                        depth += 1
                queue.append((child,domain,[(typ,case,i,depth),*path]))

    def wrap(domain,path,v):
        for t,case,i,depth in path:
            for _ in range(depth):
                v = [v]
            base = sample(t,case)
            base[i+int(case is not None)] = v
            v = base
        if domain in ORDER+['view_node','view_region'] and path:
            v[0] = SCHEMA
        return v

    for typ,case in variants():
        domain,path = routes.get(typ,(typ,[]))
        for i,(field,child) in enumerate(fields(typ,case)[1]):
            left = sample(typ,case)
            if typ in ORDER+['view_node','view_region']:
                left[0] = SCHEMA
            right = list(left)
            pos = i+int(case is not None)
            if child=='guard':
                # Only one tag. Mutate it on the wire instead of inventing another.
                files['structure'].append(dict(id='guard.unknown',type='guard',
                    hex='01000000'+'00'*8,answer=R.tag))
                continue
            right[pos] = alternate(child,left[pos])
            xs = [wrap(domain,path,v) for v in (left,right)]
            hashes = [identity(domain,x) if typ in routes else hexed(digest(raw(domain,x))) for x in xs]
            assert hashes[0]!=hashes[1]
            files['pairs'].append(dict(id=label(typ,case)+'.'+field,domain=domain,
                inputs=xs,digests=hashes,answer='digest must differ',
                mode='identity' if typ in routes else 'plain byte checksum'))
    for a,b,eq in [('mandatory-1','mandatory-2',False),('again','twice',True),('instance-None','instance-0',False),
                   ('operand-order-0','operand-order-1',False),('emit-first','emit-last',False),
                   ('result-0','result-3',False),('setting-0','setting-3',False)]:
        assert (gs[a].root==gs[b].root)==eq
        files['pairs'].append(dict(id='mandatory-failing-occurrence' if a=='mandatory-1' else a+'-vs-'+b,
            graphs=[a,b],domain='region',
            digests=[gs[a].root,gs[b].root],answer='must be equal' if eq else 'digest must differ'))
    for field in ['display name','length label','comment','layout','evidence','contract','value range',
                  'runtime weights','first state','packing','derivative','cost','lowering','learning','unused total pure row','local alpha-renaming']:
        g = gs['sdk-weight-unread-parameter']
        files['pairs'].append(dict(id='external-'+field,graph='sdk-weight-unread-parameter',
            external={field:['A','B']},domain='region',digests=[g.root,g.root],answer='must be equal'))


def generated(files):
    rng = Random(SEED)
    constructors = list(variants())
    stream = bytearray()
    for index in range(COUNT):
        if index%len(constructors)==0:
            rng.shuffle(constructors)
        typ,case = constructors[index%len(constructors)]
        v = sample(typ,case,rng)
        data = raw(typ,v)
        stream.extend(frame([typ.encode(),data]))
        if index<100:
            files['generated'].append(dict(index=index,**value(typ,v)))
    return dict(seed=SEED,count=COUNT,blake3=digest(bytes(stream)).hex())


def lines(rows):
    return b''.join((json.dumps(row,sort_keys=True,separators=(',',':'))+'\n').encode()
                    for row in rows)


def build_outputs():
    from audit_doubles import audit
    from pending import separate
    from layout import layouts
    from refusals import language,stored
    from weights import weights
    from scenarios import scenarios,semantic_pairs
    files = defaultdict(list)
    constructors(files)
    limits(files)
    gs,objects = positives(files)
    for name, op in weights():
        assert op.m == REGISTERED[name]
        files['meanings'].append(dict(id=name,**value('meaning',op.value)))
        files['bodies'].append(dict(id=name,root=op.body.root,
                               exchange=raw('exchange',exchange(op.body)).hex()))
    stored_fields(files,objects)
    layouts(files)
    language(files,gs)
    stored(files,gs,objects)
    scenarios(files,objects)
    files['objects'] = [dict(id=h,kind=k,hex=b) for h,(k,b) in sorted(objects.items())]
    separate(files,SEED)
    pairs(files,gs)
    semantic_pairs(files,gs)
    run = generated(files)
    # Replay the exact JSON Lines bytes used for both the manifest and disk.
    outputs = {name+'.jsonl':lines(rows) for name,rows in files.items()}
    audit({name:[json.loads(line) for line in outputs[name+'.jsonl'].splitlines()]
           for name in ('refusals','J-pending')})
    manifest = dict(language=SCHEMA,storage=hexed(freeze(STORE)),generated=run,
        files={name+'.jsonl':dict(count=len(rows),sha256=sha256(outputs[name+'.jsonl']).hexdigest())
               for name,rows in sorted(files.items())})
    return files,manifest,outputs


def build():
    files,manifest,_ = build_outputs()
    return files,manifest


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--write',action='store_true',help='replace generated fixture files')
    args = parser.parse_args()
    if not __debug__:
        raise SystemExit('Run without -O to check both encodings.')
    _,manifest,outputs = build_outputs()
    outputs['manifest.json'] = (json.dumps(manifest,indent=2,sort_keys=True)+'\n').encode()
    for name,data in outputs.items():
        dest = OUT/name
        if args.write:
            dest.write_bytes(data)
        if dest.read_bytes()!=data:
            raise SystemExit(f'{name} differs. Inspect the inputs before regenerating.')
    print(len(outputs),'files checked, manifest SHA-256',sha256(outputs['manifest.json']).hexdigest())


if __name__=='__main__':
    main()
